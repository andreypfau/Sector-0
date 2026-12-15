use bevy::ecs::system::SystemParam;
use bevy::math::DVec3;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_block::fluid_keys::Fluid;
use mcrs_minecraft_client_world::block_prediction::BlockPredictions;
use mcrs_minecraft_client_world::block_target::Target;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::frame_target::FrameTarget;
use mcrs_minecraft_client_world::local_motion::{self, LocalMotion};
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_client_world::screen::Screen;
use mcrs_minecraft_engine_item::{Selected, Slots};
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_gui_screen::ScreenStack;
use mcrs_minecraft_item_component::CustomData;
use mcrs_minecraft_network::client::ClientConnection;
use mcrs_minecraft_protocol::{VarInt, WritePacket};
use mcrs_minecraft_protocol_game::player::PlayerAction;
use mcrs_minecraft_protocol_game::serverbound::{ServerboundPlayerAction, ServerboundUseItemOn};
use mcrs_minecraft_protocol_game::{Direction, Hand};
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use sector0_protocol::messages::{
    ClientMessage, MOVEMENT_EVENT_MINE_BLOCK, MOVEMENT_EVENT_PUNCH_AIR, MOVEMENT_EVENT_PUNCH_HIT,
    PlayerMovementEventMsg,
};

use crate::audio::PlaySoundRequest;
use crate::infantry::control::active_weapon_state;
use crate::infantry::state::InfantryControlState;
use crate::protocol_bridge::{Sector0ClientWorldState, send_sector0_client_message};
use crate::tactical::artillery::ArtilleryMapState;
use crate::tactical::gear_ui::GearUiState;
use crate::tactical::radio_ew::RadioEwState;
use crate::tactical::uav::UavControlState;
use crate::vehicle::control::VehicleControlState;

pub(crate) const PUNCH_SWING_DUR_S: f32 = 0.26;
const USE_REPEAT_INTERVAL_S: f32 = 0.20;
const DIG_BREAK_COOLDOWN_TICKS: u8 = 5;

#[derive(Resource, Default, Debug)]
pub(crate) struct WorldInteractState {
    pub(crate) use_repeat_s: f32,
    pub(crate) dig_active: Option<(BlockPos, Direction)>,
    pub(crate) dig_progress: f32,
    pub(crate) dig_cooldown_ticks: u8,
    pub(crate) dig_swing_ticks: u8,
}

#[derive(SystemParam)]
pub(crate) struct InteractUiGuard<'w, 's> {
    screens: Option<Res<'w, ScreenStack>>,
    screen_state: Option<Res<'w, Screen>>,
    window_q: Query<'w, 's, &'static CursorOptions, With<PrimaryWindow>>,
    vehicle_ctrl: Res<'w, VehicleControlState>,
    uav: Res<'w, UavControlState>,
    arty: Res<'w, ArtilleryMapState>,
    radio: Res<'w, RadioEwState>,
    gear_ui: Res<'w, GearUiState>,
    slots: Query<'w, 's, (&'static Slots, &'static Selected), With<Player>>,
    custom_data: Query<'w, 's, &'static CustomData>,
}

impl InteractUiGuard<'_, '_> {
    fn cursor_ready(&self, inf: &InfantryControlState) -> bool {
        let grabbed = self
            .window_q
            .iter()
            .next()
            .is_some_and(|c| c.grab_mode != CursorGrabMode::None);
        let screen_open = self.screens.as_ref().is_some_and(|s| !s.is_empty())
            || self
                .screen_state
                .as_deref()
                .is_some_and(|s| *s != Screen::None);
        grabbed
            && !screen_open
            && !self.vehicle_ctrl.is_seated()
            && !self.uav.is_live_feed()
            && !self.uav.tablet_open
            && !self.uav.launcher_panel_open
            && !self.arty.open
            && !self.radio.radio_panel_open
            && !self.radio.ew_panel_open
            && !self.gear_ui.is_open()
            && !inf.med_inspect_open
    }

    fn held_sector0_item_id(&self) -> Option<&str> {
        let (slots, sel) = self.slots.iter().next()?;
        let ent = slots.get(usize::from(sel.0))?;
        self.custom_data.get(ent).ok()?.0.get_string("sector0_item_id")
    }
}

/// Items whose RMB belongs to Sector-0 tactical/UAV/grenade/consumable handlers
/// rather than vanilla block placement or block interaction.
#[must_use]
pub(crate) fn sector0_owns_rmb(held_item_id: Option<&str>, active_weapon: bool) -> bool {
    if active_weapon {
        return true;
    }
    let Some(id) = held_item_id else {
        return false;
    };
    if super::item_use::Kind::from_id(id).is_some() {
        return true;
    }
    matches!(
        id,
        "mavic_3t"
            | "fpv_quad_10"
            | "rq20_puma"
            | "shahed_launcher_rail"
            | "lancet_3_catapult"
            | "m67_frag_grenade"
            | "f1_frag_grenade"
            | "smoke_grenade_m18"
            | "ew_jammer_dome"
            | "tactical_radio"
            | "uav_tablet"
            | "artillery_tablet"
            | "laser_rangefinder"
            | "binoculars"
            | "bandage_field"
            | "tourniquet_cat"
            | "hemostatic_gauze"
            | "ifak_kit"
            | "splint_sam"
            | "cms_kit"
            | "painkiller_tabs"
            | "tushonka_can"
            | "ration_bar"
            | "water_bottle"
            | "energy_drink"
    )
}

/// Vanilla / `mcrs_minecraft_block_break` survival hand-dig progress per 50 ms tick.
#[must_use]
pub(crate) fn survival_dig_rate_per_tick(
    hardness: f32,
    requires_correct_tool: bool,
    on_ground: bool,
    eyes_in_water: bool,
) -> f32 {
    if !hardness.is_finite() || hardness < 0.0 {
        return 0.0;
    }
    if hardness == 0.0 {
        return 1.0;
    }
    let mut speed = 1.0_f32;
    if eyes_in_water {
        speed *= 0.2;
    }
    if !on_ground {
        speed *= 0.2;
    }
    let denom = if requires_correct_tool { 100.0 } else { 30.0 };
    (speed / hardness / denom).max(0.0)
}

/// First-person `free_hand` punch / place / mine arc offset in camera space.
#[must_use]
pub(crate) fn punch_swing_offset(remaining_s: f32) -> glam::Vec3 {
    if remaining_s <= 0.0 {
        return glam::Vec3::ZERO;
    }
    let u = (1.0 - remaining_s / PUNCH_SWING_DUR_S).clamp(0.0, 1.0);
    let strike = (u * std::f32::consts::PI).sin().powf(0.75);
    let dip = (u * std::f32::consts::TAU).sin();
    glam::Vec3::new(
        -0.145 * strike,
        0.055 * dip - 0.075 * strike,
        -0.235 * strike,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn poll_world_block_interact(
    time: Res<Time>,
    buttons: Res<ButtonInput<MouseButton>>,
    guard: InteractUiGuard<'_, '_>,
    world_state: Res<Sector0ClientWorldState>,
    mut inf: ResMut<InfantryControlState>,
    mut state: ResMut<WorldInteractState>,
    mut predictions: Option<ResMut<BlockPredictions>>,
    target_q: Query<&FrameTarget, With<Player>>,
    mut connections: Query<&mut ClientConnection>,
    mut sound_requests: MessageWriter<PlaySoundRequest>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.25);
    state.use_repeat_s = (state.use_repeat_s - dt).max(0.0);

    if !guard.cursor_ready(&inf) {
        return;
    }
    let active_weapon = active_weapon_state(&world_state, &inf).is_some();
    let held_item_id = guard.held_sector0_item_id();
    let target = target_q.iter().next().and_then(|t| t.0);

    let holding_grenade = matches!(held_item_id, Some("m67_frag_grenade" | "f1_frag_grenade"));

    // 1. Unarmed / non-firearm LMB punch / swing animation (1P + 3P broadcast).
    if !active_weapon && !holding_grenade && buttons.just_pressed(MouseButton::Left) {
        inf.punch_swing_s = PUNCH_SWING_DUR_S;
        let event_kind = match target {
            Some(Target::Entity(_)) => MOVEMENT_EVENT_PUNCH_HIT,
            Some(Target::Block(_)) => MOVEMENT_EVENT_MINE_BLOCK,
            None => MOVEMENT_EVENT_PUNCH_AIR,
        };
        if matches!(event_kind, MOVEMENT_EVENT_PUNCH_AIR | MOVEMENT_EVENT_PUNCH_HIT) {
            sound_requests.write(PlaySoundRequest {
                relative_path: "player/melee_punch_air_1.ogg".to_owned(),
            });
        }
        if let Some(mut conn) = connections.iter_mut().next() {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
                    movement_flags: 0,
                    event_kind,
                    roll_dir_x_q: 0,
                    roll_dir_z_q: 0,
                }),
            );
        }
    }

    // 2. RMB block placement & interactive block use (doors, levers, buttons, blocks).
    if !sector0_owns_rmb(held_item_id, active_weapon) {
        let want_use = buttons.just_pressed(MouseButton::Right)
            || (buttons.pressed(MouseButton::Right) && state.use_repeat_s <= 0.0);
        if want_use
            && let Some(Target::Block(hit)) = target
            && let Some(mut conn) = connections.iter_mut().next()
        {
            state.use_repeat_s = USE_REPEAT_INTERVAL_S;
            let seq = predictions
                .as_deref_mut()
                .map_or(0, BlockPredictions::next_sequence);
            let cursor = (hit.point
                - DVec3::new(
                    f64::from(hit.pos.x),
                    f64::from(hit.pos.y),
                    f64::from(hit.pos.z),
                ))
            .clamp(DVec3::ZERO, DVec3::ONE);
            let _ = conn.write_packet_fallible(&ServerboundUseItemOn {
                hand: Hand::Main,
                block_pos: hit.pos,
                face: hit.face,
                cursor_x: cursor.x as f32,
                cursor_y: cursor.y as f32,
                cursor_z: cursor.z as f32,
                inside_block: false,
                world_border_hit: false,
                sequence: VarInt(seq),
            });
            inf.punch_swing_s = PUNCH_SWING_DUR_S;
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
                    movement_flags: 0,
                    event_kind: MOVEMENT_EVENT_MINE_BLOCK,
                    roll_dir_x_q: 0,
                    roll_dir_z_q: 0,
                }),
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn tick_survival_block_breaking(
    buttons: Res<ButtonInput<MouseButton>>,
    guard: InteractUiGuard<'_, '_>,
    world_state: Res<Sector0ClientWorldState>,
    mut inf: ResMut<InfantryControlState>,
    mut state: ResMut<WorldInteractState>,
    blocks: Option<Res<Blocks>>,
    store: Option<Res<ColumnStore>>,
    mut predictions: Option<ResMut<BlockPredictions>>,
    player_q: Query<
        (
            &PhysicsTransform,
            Option<&LocalMotion>,
            &PlayerGameMode,
            &FrameTarget,
        ),
        With<Player>,
    >,
    mut connections: Query<&mut ClientConnection>,
) {
    state.dig_cooldown_ticks = state.dig_cooldown_ticks.saturating_sub(1);
    let Ok((tf, motion, mode, target)) = player_q.single() else {
        state.dig_active = None;
        state.dig_progress = 0.0;
        return;
    };

    let active_weapon = active_weapon_state(&world_state, &inf).is_some();
    let can_dig = mode.0 == GameMode::Survival
        && guard.cursor_ready(&inf)
        && !active_weapon
        && buttons.pressed(MouseButton::Left);

    let abort_active = |state: &mut WorldInteractState,
                        connections: &mut Query<&mut ClientConnection>| {
        if let Some((pos, face)) = state.dig_active.take() {
            state.dig_progress = 0.0;
            state.dig_swing_ticks = 0;
            if let Some(mut conn) = connections.iter_mut().next() {
                let _ = conn.write_packet_fallible(&ServerboundPlayerAction {
                    action: PlayerAction::AbortDestroyBlock,
                    pos,
                    direction: face,
                    sequence: VarInt(0),
                });
            }
        }
    };

    if !can_dig {
        abort_active(&mut state, &mut connections);
        return;
    }

    let (Some(Target::Block(hit)), Some(blocks), Some(store)) = (target.0, blocks, store) else {
        abort_active(&mut state, &mut connections);
        return;
    };

    let Ok(block_state) = store.block(hit.pos) else {
        abort_active(&mut state, &mut connections);
        return;
    };
    let data = blocks.0.state(block_state);
    if data.flags.contains(BlockStateFlags::IS_AIR) || data.hardness < 0.0 {
        abort_active(&mut state, &mut connections);
        return;
    }

    if state.dig_active.is_some_and(|(p, _)| p != hit.pos) {
        abort_active(&mut state, &mut connections);
    }

    if state.dig_active.is_none() {
        if state.dig_cooldown_ticks > 0 {
            return;
        }
        let seq = predictions
            .as_deref_mut()
            .map_or(0, BlockPredictions::next_sequence);
        if let Some(mut conn) = connections.iter_mut().next() {
            let _ = conn.write_packet_fallible(&ServerboundPlayerAction {
                action: PlayerAction::StartDestroyBlock,
                pos: hit.pos,
                direction: hit.face,
                sequence: VarInt(seq),
            });
        }
        state.dig_active = Some((hit.pos, hit.face));
        state.dig_progress = 0.0;
        state.dig_swing_ticks = 0;
    }

    let eye = tf.translation + DVec3::Y * f64::from(local_motion::eye_height(motion));
    let on_ground = motion.is_none_or(|m| m.0.body.flags.on_ground);
    let eyes_in_water = store.block(BlockPos::from(eye)).is_ok_and(|s| {
        blocks
            .0
            .state(s)
            .fluid
            .is_some_and(|f| f.fluid == Fluid::Water.id())
    });
    let requires_tool = data
        .flags
        .contains(BlockStateFlags::REQUIRES_CORRECT_TOOL_FOR_DROPS);
    let rate = survival_dig_rate_per_tick(data.hardness, requires_tool, on_ground, eyes_in_water);
    state.dig_progress += rate;

    if state.dig_swing_ticks.is_multiple_of(5) {
        inf.punch_swing_s = PUNCH_SWING_DUR_S;
        if let Some(mut conn) = connections.iter_mut().next() {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
                    movement_flags: 0,
                    event_kind: MOVEMENT_EVENT_MINE_BLOCK,
                    roll_dir_x_q: 0,
                    roll_dir_z_q: 0,
                }),
            );
        }
    }
    state.dig_swing_ticks = state.dig_swing_ticks.wrapping_add(1);

    if state.dig_progress >= 1.0 {
        let seq = predictions
            .as_deref_mut()
            .map_or(0, BlockPredictions::next_sequence);
        if let Some(mut conn) = connections.iter_mut().next() {
            let _ = conn.write_packet_fallible(&ServerboundPlayerAction {
                action: PlayerAction::StopDestroyBlock,
                pos: hit.pos,
                direction: hit.face,
                sequence: VarInt(seq),
            });
        }
        state.dig_active = None;
        state.dig_progress = 0.0;
        state.dig_swing_ticks = 0;
        state.dig_cooldown_ticks = DIG_BREAK_COOLDOWN_TICKS;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rmb_ownership_passes_vanilla_blocks_and_empty_hand_to_world_interact() {
        assert!(!sector0_owns_rmb(None, false));
        assert!(!sector0_owns_rmb(Some("stone"), false));
        assert!(sector0_owns_rmb(None, true));
        assert!(sector0_owns_rmb(Some("mavic_3t"), false));
        assert!(sector0_owns_rmb(Some("shahed_launcher_rail"), false));
        assert!(sector0_owns_rmb(Some("m67_frag_grenade"), false));
        assert!(sector0_owns_rmb(Some("bandage_field"), false));
        assert!(sector0_owns_rmb(Some("tactical_radio"), false));
    }

    #[test]
    fn survival_dig_rate_matches_vanilla_timing_rules() {
        assert_eq!(survival_dig_rate_per_tick(0.0, false, true, false), 1.0);
        assert_eq!(survival_dig_rate_per_tick(-1.0, false, true, false), 0.0);
        let dirt = survival_dig_rate_per_tick(0.5, false, true, false);
        assert!((dirt - 1.0 / 15.0).abs() < 1e-5);
        let airborne = survival_dig_rate_per_tick(0.5, false, false, false);
        assert!((airborne - dirt * 0.2).abs() < 1e-5);
        let stone = survival_dig_rate_per_tick(1.5, true, true, false);
        assert!((stone - 1.0 / 150.0).abs() < 1e-5);
    }

    #[test]
    fn punch_swing_offset_reaches_forward_and_returns_to_zero() {
        assert_eq!(punch_swing_offset(0.0), glam::Vec3::ZERO);
        let mid = punch_swing_offset(PUNCH_SWING_DUR_S * 0.5);
        assert!(mid.z < -0.18, "expected forward thrust, got {mid:?}");
        assert!(mid.x < -0.10, "expected inward swing, got {mid:?}");
    }
}
