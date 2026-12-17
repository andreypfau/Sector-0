use bevy::ecs::system::SystemParam;
use bevy::math::DVec3;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use mcrs_minecraft_block::block_keys::Block;
use mcrs_minecraft_block::definition::{BlockDefinitions, BlockStateFlags, Blocks};
use mcrs_minecraft_block::fluid_keys::Fluid;
use mcrs_minecraft_client_world::attack_input::AttackInput;
use mcrs_minecraft_client_world::block_prediction::BlockPredictions;
use mcrs_minecraft_client_world::block_target::{EntityBox, Reach, Target, target as raycast_target};
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::frame_target::{FrameTarget, Targets};
use mcrs_minecraft_client_world::local_motion::{self, LocalMotion};
use mcrs_minecraft_client_world::player::{Player, look_direction};
use mcrs_minecraft_client_world::screen::Screen;
use mcrs_minecraft_client_world::section::AIR;
use mcrs_minecraft_engine_item::{Selected, Slots};
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_entity::entity_type_keys::EntityType;
use mcrs_minecraft_entity_visual::{HostEntity, dimensions};
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_gui_screen::ScreenStack;
use mcrs_minecraft_inventory_client::HandInput;
use mcrs_minecraft_item_component::CustomData;
use mcrs_minecraft_network::client::ClientConnection;
use mcrs_minecraft_network::event::Received;
use mcrs_minecraft_player_holders::HandAction;
use mcrs_minecraft_protocol::{VarInt, WritePacket};
use mcrs_minecraft_protocol_game::clientbound::ClientboundLevelEvent;
use mcrs_minecraft_protocol_game::player::PlayerAction;
use mcrs_minecraft_protocol_game::serverbound::{
    ServerboundAttack, ServerboundPlayerAction, ServerboundPunch, ServerboundUseItemOn,
};
use mcrs_minecraft_protocol_game::{Direction, Hand};
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, BlockStateId};
use sector0_protocol::messages::{
    ClientMessage, MOVEMENT_EVENT_MINE_BLOCK, MOVEMENT_EVENT_PUNCH_AIR, MOVEMENT_EVENT_PUNCH_HIT,
    PlayerMovementEventMsg,
};

use crate::audio::{PlaySoundRequest, SpatialSound};
use crate::infantry::control::active_weapon_state;
use crate::infantry::state::InfantryControlState;
use crate::protocol_bridge::{Sector0ClientWorldState, send_sector0_client_message};
use crate::render::vfx_pass::{BlockChipParticle, Sector0VfxPool};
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
    pub(crate) latched_attack_presses: u32,
    pub(crate) latched_attack_down: bool,
    pub(crate) latched_screen_open: bool,
    pub(crate) last_local_break: Option<(BlockPos, f32)>,
    pub(crate) punch_sound_seq: usize,
}

/// Verified Sector-0 melee punch clip (`hit_{1..3}` on entity impact, `air_{1..3}` on whiff).
#[must_use]
pub(crate) fn melee_punch_clip(hit: bool, variant: usize) -> &'static str {
    const HIT_CLIPS: [&str; 3] = [
        "player/melee_punch_hit_1.ogg",
        "player/melee_punch_hit_2.ogg",
        "player/melee_punch_hit_3.ogg",
    ];
    const AIR_CLIPS: [&str; 3] = [
        "player/melee_punch_air_1.ogg",
        "player/melee_punch_air_2.ogg",
        "player/melee_punch_air_3.ogg",
    ];
    if hit {
        HIT_CLIPS[variant % HIT_CLIPS.len()]
    } else {
        AIR_CLIPS[variant % AIR_CLIPS.len()]
    }
}

pub(crate) fn reach_for_mode(mode: GameMode) -> Reach {
    match mode {
        GameMode::Creative => Reach {
            block: 5.0,
            entity: 5.0,
        },
        _ => Reach {
            block: 4.5,
            entity: 3.0,
        },
    }
}

fn broken_state(blocks: &BlockDefinitions, old: BlockStateId) -> BlockStateId {
    match blocks.state(old).fluid {
        Some(fluid) if fluid.fluid == Fluid::Water.id() => {
            blocks.default_state_of(Block::Water.id())
        }
        _ => AIR,
    }
}

/// Raycasts blocks and non-host world entities, excluding `HostEntity` (notably `LocalPlayerBody`,
/// whose bounding box encloses the local player's eye at `t = 0.0` in upstream `mcrs`).
#[must_use]
pub(crate) fn pick_non_host_target(
    transform: &PhysicsTransform,
    motion: Option<&LocalMotion>,
    reach: Reach,
    blocks: &BlockDefinitions,
    store: &ColumnStore,
    targets: &Query<Targets, (Without<Player>, Without<HostEntity>)>,
) -> Option<Target> {
    let eye = transform.translation + DVec3::Y * f64::from(local_motion::eye_height(motion));
    let rotation = transform.rotation;
    let direction = look_direction(rotation.yaw(), rotation.pitch())
        .as_dvec3()
        .normalize();
    let boxes = targets.iter().filter_map(|(entity, client, m, data)| {
        if matches!(client.kind, EntityType::Item | EntityType::ExperienceOrb) || data.is_dying() {
            return None;
        }
        let size = dimensions(client, data)?;
        let half_w = f64::from(size.width) * 0.5;
        let p = m.current.position;
        Some(EntityBox {
            entity,
            min: DVec3::new(p.x - half_w, p.y, p.z - half_w),
            max: DVec3::new(p.x + half_w, p.y + f64::from(size.height), p.z + half_w),
        })
    });
    raycast_target(
        eye,
        direction,
        reach,
        |pos| {
            let state = store.block(pos).unwrap_or(AIR);
            blocks.shape(blocks.state(state).selection_shape)
        },
        boxes,
    )
}

/// Recomputes `Player`'s `FrameTarget` after `mcrs`'s `FrameTargetSystems`, excluding `HostEntity`
/// so `LocalPlayerBody` never hijacks block breaking, block placement, door interaction, or punches.
pub(crate) fn recompute_frame_target_without_hosts(
    mut player_q: Query<
        (
            &PhysicsTransform,
            Option<&LocalMotion>,
            Option<&PlayerGameMode>,
            &mut FrameTarget,
        ),
        With<Player>,
    >,
    blocks: Option<Res<Blocks>>,
    store: Option<Res<ColumnStore>>,
    targets: Query<Targets, (Without<Player>, Without<HostEntity>)>,
) {
    let Ok((transform, motion, mode, mut frame)) = player_q.single_mut() else {
        return;
    };
    let next = match (blocks, store) {
        (Some(blocks), Some(store)) => {
            let reach = reach_for_mode(mode.map_or(GameMode::Survival, |m| m.0));
            pick_non_host_target(transform, motion, reach, &blocks.0, &store, &targets)
        }
        _ => None,
    };
    frame.set_if_neq(FrameTarget(next));
}

/// Captures `mcrs` `AttackInput` into `WorldInteractState` and clears `AttackInput` before
/// `mcrs_minecraft_client_world::block_breaking::attack` runs (whose missing `Without<HostEntity>`
/// filter causes it to attack `LocalPlayerBody` at `i32::MIN` instead of breaking blocks).
pub(crate) fn latch_and_clear_mcrs_attack_input(
    mut state: ResMut<WorldInteractState>,
    mut attack: Option<ResMut<AttackInput>>,
) {
    if let Some(a) = attack.as_mut() {
        state.latched_attack_presses = state.latched_attack_presses.saturating_add(a.presses);
        state.latched_attack_down = a.down;
        state.latched_screen_open = a.screen_open;
        a.presses = 0;
        a.down = false;
    } else {
        state.latched_attack_down = false;
    }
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

/// Returns true for non-solid / shoot-through foliage blocks so client weapon obstruction and
/// vehicle aim rays match server `McrsSmallArmsVoxelQuery` foliage exemptions.
#[must_use]
pub(crate) fn is_foliage_block_name(path: &str) -> bool {
    path.ends_with("_leaves")
        || path == "mangrove_roots"
        || path.contains("vine")
        || path.contains("grass")
        || path.contains("fern")
        || path.contains("bush")
        || path.contains("flower")
        || path.contains("sapling")
        || path.contains("azalea")
        || path == "moss_carpet"
        || path == "lily_pad"
        || path == "bamboo"
        || path == "sugar_cane"
        || path == "wheat"
        || path == "carrots"
        || path == "potatoes"
        || path == "beetroots"
        || path == "cobweb"
}

/// Interactive world blocks that toggle on `E` (even while holding a firearm) or single-click RMB.
#[must_use]
pub(crate) fn is_interactive_block_name(path: &str) -> bool {
    (path.ends_with("_door") && path != "iron_door")
        || (path.ends_with("_trapdoor") && path != "iron_trapdoor")
        || path.ends_with("_fence_gate")
        || path == "lever"
        || path.ends_with("_button")
        || path == "repeater"
        || path == "comparator"
        || path == "daylight_detector"
        || path == "note_block"
        || path.ends_with("copper_bulb")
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

fn block_debris_color(block_name: &str) -> [f32; 3] {
    if block_name.contains("glass") || block_name.contains("ice") {
        [0.78, 0.88, 0.94]
    } else if block_name.contains("grass") || block_name.contains("leaves") || block_name.contains("moss") {
        [0.34, 0.52, 0.22]
    } else if block_name.contains("dirt") || block_name.contains("mud") || block_name.contains("podzol") {
        [0.44, 0.31, 0.20]
    } else if block_name.contains("sand") && !block_name.contains("sandstone") {
        [0.82, 0.76, 0.56]
    } else if block_name.contains("snow") {
        [0.90, 0.93, 0.96]
    } else if block_name.contains("brick") {
        [0.58, 0.27, 0.22]
    } else if block_name.contains("wood")
        || block_name.contains("planks")
        || block_name.contains("log")
        || block_name.contains("oak")
        || block_name.contains("spruce")
        || block_name.contains("birch")
    {
        [0.56, 0.42, 0.25]
    } else if block_name.contains("iron") || block_name.contains("metal") || block_name.contains("copper") {
        [0.64, 0.66, 0.70]
    } else {
        [0.50, 0.51, 0.53]
    }
}

fn spawn_block_break_particles(
    vfx: &mut Sector0VfxPool,
    pos: BlockPos,
    block_state: BlockStateId,
    block_name: &str,
    count: usize,
    seed: u32,
) {
    let base_col = block_debris_color(block_name);
    let state_num = block_state.number() as u16;
    let center = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ];
    for i in 0..count {
        let mut h = seed
            .wrapping_add((i as u32).wrapping_mul(0x9E37_79B9))
            .wrapping_mul(0x85EB_CA6B);
        h ^= h >> 13;
        let rx = ((h & 0xFF) as f32 / 255.0) - 0.5;
        let ry = (((h >> 8) & 0xFF) as f32 / 255.0) - 0.5;
        let rz = (((h >> 16) & 0xFF) as f32 / 255.0) - 0.5;
        let u0 = (((h >> 24) & 0x0F) as f32 / 15.0) * 0.75;
        let v0 = (((h >> 28) & 0x0F) as f32 / 15.0) * 0.75;
        let shade = 0.85 + (((h >> 20) & 0x1F) as f32 / 31.0) * 0.25;
        vfx.push_block_chip(BlockChipParticle {
            pos_world: [
                center[0] + f64::from(rx * 0.78),
                center[1] + f64::from(ry * 0.78),
                center[2] + f64::from(rz * 0.78),
            ],
            vel: [rx * 3.1, 1.35 + (ry + 0.5) * 2.2, rz * 3.1],
            size: 0.055 + (((h >> 12) & 0xF) as f32 / 15.0) * 0.045,
            block_state: state_num,
            uv_crop: [u0, v0],
            fallback_rgb: [
                (base_col[0] * shade).min(1.0),
                (base_col[1] * shade).min(1.0),
                (base_col[2] * shade).min(1.0),
            ],
            gravity: 12.0,
            drag: 1.5,
            age: 0.0,
            lifetime: 0.36 + (((h >> 16) & 0xF) as f32 / 15.0) * 0.32,
        });
    }
}

/// Handles vanilla Minecraft `ClientboundLevelEvent` packets for door/trapdoor/gate/lever/button
/// interaction sounds (`1000..=1037`) and remote/server block-break texture particles (`2001`).
pub(crate) fn observe_level_events(
    event: On<Received<ClientboundLevelEvent>>,
    time: Res<Time>,
    state: Res<WorldInteractState>,
    blocks: Option<Res<Blocks>>,
    mut vfx: ResMut<Sector0VfxPool>,
    mut spatial: MessageWriter<SpatialSound>,
) {
    let Some(ev) = event.event().packet() else {
        return;
    };
    let world_pos = glam::DVec3::new(
        f64::from(ev.pos.x) + 0.5,
        f64::from(ev.pos.y) + 0.5,
        f64::from(ev.pos.z) + 0.5,
    );
    match ev.effect {
        // Wood/copper door open/close
        1006 | 1012 => {
            spatial.write(SpatialSound {
                npc_fall: None,
                clip: ("player/feedback/fall_wood.ogg").into(),
                pos: world_pos,
                gain: 0.74,
                rate: if ev.effect == 1006 { 1.18 } else { 0.86 },
            });
        }
        // Iron door open/close
        1005 | 1011 => {
            spatial.write(SpatialSound {
                npc_fall: None,
                clip: ("abrams/hatch_clank.ogg").into(),
                pos: world_pos,
                gain: 0.80,
                rate: if ev.effect == 1005 { 1.14 } else { 0.88 },
            });
        }
        // Wood trapdoor open/close
        1007 | 1013 => {
            spatial.write(SpatialSound {
                npc_fall: None,
                clip: ("player/steps/wood_2.ogg").into(),
                pos: world_pos,
                gain: 0.78,
                rate: if ev.effect == 1007 { 1.24 } else { 0.90 },
            });
        }
        // Iron trapdoor open/close
        1037 | 1036 => {
            spatial.write(SpatialSound {
                npc_fall: None,
                clip: ("abrams/hatch_clank.ogg").into(),
                pos: world_pos,
                gain: 0.74,
                rate: if ev.effect == 1037 { 1.26 } else { 0.96 },
            });
        }
        // Fence gate open/close
        1008 | 1014 => {
            spatial.write(SpatialSound {
                npc_fall: None,
                clip: ("player/steps/wood_3.ogg").into(),
                pos: world_pos,
                gain: 0.72,
                rate: if ev.effect == 1008 { 1.12 } else { 0.84 },
            });
        }
        // Lever / button / repeater / comparator / copper bulb toggle
        1000 | 1001 => {
            spatial.write(SpatialSound {
                npc_fall: None,
                clip: ("weapon/selector_click.ogg").into(),
                pos: world_pos,
                gain: 0.76,
                rate: if ev.effect == 1000 { 1.12 } else { 0.84 },
            });
        }
        // Vanilla block break particles + sound (skip duplicate for our own locally predicted break)
        2001 => {
            let now = time.elapsed_secs();
            if state
                .last_local_break
                .is_some_and(|(p, t)| p == ev.pos && (now - t).abs() < 0.35)
            {
                return;
            }
            let Ok(raw_id) = u16::try_from(ev.effect_data) else {
                return;
            };
            let Some(b) = blocks.as_deref() else {
                return;
            };
            let Some(bstate) = BlockStateId::checked(raw_id, b.0.state_count()) else {
                return;
            };
            let bname = b.0.owner(bstate).map_or("stone", |o| o.identifier.path());
            let seed = (ev.pos.x as u32).wrapping_mul(73856093)
                ^ (ev.pos.y as u32).wrapping_mul(19349663)
                ^ (ev.pos.z as u32).wrapping_mul(83492791);
            spawn_block_break_particles(&mut vfx, ev.pos, bstate, bname, 16, seed);
            spatial.write(SpatialSound {
                npc_fall: None,
                clip: crate::audio::steps::block_sound_clip(bname, seed).into(),
                pos: world_pos,
                gain: 0.68,
                rate: 0.90,
            });
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn poll_world_block_interact(
    time: Res<Time>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    guard: InteractUiGuard<'_, '_>,
    blocks: Option<Res<Blocks>>,
    columns: Option<Res<ColumnStore>>,
    world_state: Res<Sector0ClientWorldState>,
    mut inf: ResMut<InfantryControlState>,
    mut state: ResMut<WorldInteractState>,
    mut predictions: Option<ResMut<BlockPredictions>>,
    target_q: Query<&FrameTarget, With<Player>>,
    mut connections: Query<&mut ClientConnection>,
    mut sound_requests: MessageWriter<PlaySoundRequest>,
    mut spatial: MessageWriter<SpatialSound>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.25);
    state.use_repeat_s = (state.use_repeat_s - dt).max(0.0);

    if !guard.cursor_ready(&inf) {
        return;
    }
    let active_weapon = active_weapon_state(&world_state, &inf).is_some();
    let held_item_id = guard.held_sector0_item_id();
    let target = target_q.iter().next().and_then(|t| t.0);
    let target_is_interactive = matches!(target, Some(Target::Block(hit)) if {
        columns
            .as_deref()
            .zip(blocks.as_deref())
            .and_then(|(cols, blks)| {
                let st = cols.block(hit.pos).ok()?;
                Some(is_interactive_block_name(
                    blks.owner(st)?.identifier.path(),
                ))
            })
            .unwrap_or(false)
    });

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
            let clip = melee_punch_clip(
                event_kind == MOVEMENT_EVENT_PUNCH_HIT,
                state.punch_sound_seq,
            );
            state.punch_sound_seq = state.punch_sound_seq.wrapping_add(1);
            sound_requests.write(PlaySoundRequest {
                relative_path: clip.to_owned(),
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

    // 2a. `E` (Cyrillic `У`) interacts with targeted doors/trapdoors/gates/levers/buttons even
    // while holding a firearm or Sector-0 gear, suppressing native inventory opening.
    if target_is_interactive
        && keys.just_pressed(KeyCode::KeyE)
        && let Some(Target::Block(hit)) = target
        && let Some(mut conn) = connections.iter_mut().next()
    {
        keys.clear_just_pressed(KeyCode::KeyE);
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
        if !active_weapon {
            inf.punch_swing_s = PUNCH_SWING_DUR_S;
        }
        return;
    }

    // 2a-bis. Suppress native inventory (`E`) while holding an active firearm so tactical `E` lean
    // never opens the inventory screen (`Q` item-drop is disabled globally and rebound to `Backspace`).
    // Preserve `E` when aiming at a UAV launcher or landed UAV so `poll_uav_controls` can consume it.
    if active_weapon
        && guard.uav.aimed_launcher.is_none()
        && guard.uav.aimed_landed_uav.is_none()
    {
        keys.clear_just_pressed(KeyCode::KeyE);
    }

    // 2b. RMB block placement & single-click interactive block use (never auto-repeat toggles).
    if !sector0_owns_rmb(held_item_id, active_weapon) {
        let want_use = if target_is_interactive {
            buttons.just_pressed(MouseButton::Right)
        } else {
            buttons.just_pressed(MouseButton::Right)
                || (buttons.pressed(MouseButton::Right) && state.use_repeat_s <= 0.0)
        };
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
            if !target_is_interactive {
                let block_name = columns
                    .as_deref()
                    .zip(blocks.as_deref())
                    .and_then(|(cols, blks)| {
                        let st = cols.block(hit.pos).ok()?;
                        Some(blks.owner(st)?.identifier.path())
                    })
                    .unwrap_or("stone");
                let seed = time.elapsed().subsec_nanos();
                spatial.write(SpatialSound {
                    npc_fall: None,
                    clip: crate::audio::steps::block_sound_clip(block_name, seed).into(),
                    pos: glam::DVec3::new(hit.point.x, hit.point.y, hit.point.z),
                    gain: 0.56,
                    rate: 0.92,
                });
            }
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
pub(crate) fn tick_world_block_breaking(
    time: Res<Time>,
    buttons: Res<ButtonInput<MouseButton>>,
    guard: InteractUiGuard<'_, '_>,
    world_state: Res<Sector0ClientWorldState>,
    mut inf: ResMut<InfantryControlState>,
    mut state: ResMut<WorldInteractState>,
    blocks: Option<Res<Blocks>>,
    store: Option<ResMut<ColumnStore>>,
    mut predictions: Option<ResMut<BlockPredictions>>,
    player_q: Query<(&PhysicsTransform, Option<&LocalMotion>, &PlayerGameMode), With<Player>>,
    targets: Query<Targets, (Without<Player>, Without<HostEntity>)>,
    mut connections: Query<&mut ClientConnection>,
    mut vfx: ResMut<Sector0VfxPool>,
    mut spatial: MessageWriter<SpatialSound>,
) {
    state.dig_cooldown_ticks = state.dig_cooldown_ticks.saturating_sub(1);
    let presses = std::mem::take(&mut state.latched_attack_presses);
    let lmb_down = state.latched_attack_down || buttons.pressed(MouseButton::Left);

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

    let Ok((tf, motion, mode)) = player_q.single() else {
        state.dig_active = None;
        state.dig_progress = 0.0;
        return;
    };

    let active_weapon = active_weapon_state(&world_state, &inf).is_some();
    let holding_grenade = matches!(
        guard.held_sector0_item_id(),
        Some("m67_frag_grenade" | "f1_frag_grenade" | "smoke_grenade_m18")
    );
    let can_interact = !state.latched_screen_open
        && guard.cursor_ready(&inf)
        && !active_weapon
        && !holding_grenade
        && mode.0 != GameMode::Spectator;

    if !can_interact || (!lmb_down && presses == 0) {
        abort_active(&mut state, &mut connections);
        return;
    }

    let (Some(blocks), Some(mut store)) = (blocks, store) else {
        abort_active(&mut state, &mut connections);
        return;
    };

    let target = pick_non_host_target(
        tf,
        motion,
        reach_for_mode(mode.0),
        &blocks.0,
        &store,
        &targets,
    );

    // Real non-host entity melee attack on LMB click.
    if presses > 0
        && let Some(Target::Entity(hit)) = target
    {
        abort_active(&mut state, &mut connections);
        if let Ok((_, client, _, _)) = targets.get(hit.entity)
            && let Some(mut conn) = connections.iter_mut().next()
        {
            let _ = conn.write_packet_fallible(&ServerboundAttack {
                entity_id: VarInt(client.network_id),
            });
            let _ = conn.write_packet_fallible(&ServerboundPunch);
        }
        return;
    }

    let Some(Target::Block(hit)) = target else {
        abort_active(&mut state, &mut connections);
        return;
    };

    let Ok(block_state) = store.block(hit.pos) else {
        abort_active(&mut state, &mut connections);
        return;
    };
    let data = blocks.0.state(block_state);
    if data.flags.contains(BlockStateFlags::IS_AIR) {
        abort_active(&mut state, &mut connections);
        return;
    }

    // Creative mode: instant break on click OR held LMB (5-tick vanilla repeat cooldown),
    // with immediate client prediction + BlockPredictions record + StartDestroyBlock.
    if mode.0 == GameMode::Creative {
        abort_active(&mut state, &mut connections);
        let fire_break = presses > 0 || (lmb_down && state.dig_cooldown_ticks == 0);
        if !fire_break {
            return;
        }
        let broken_name = blocks
            .0
            .owner(block_state)
            .map_or("stone", |o| o.identifier.path());
        let seq = predictions
            .as_deref_mut()
            .map_or(0, BlockPredictions::next_sequence);
        let replacement = broken_state(&blocks.0, block_state);
        if let Some(replaced) = store.set_block(hit.pos, replacement)
            && let Some(pred) = predictions.as_deref_mut()
        {
            pred.record(seq, hit.pos, replaced);
        }
        let seed = (hit.pos.x as u32)
            .wrapping_mul(73856093)
            ^ (hit.pos.y as u32).wrapping_mul(19349663)
            ^ (hit.pos.z as u32).wrapping_mul(83492791);
        spawn_block_break_particles(&mut vfx, hit.pos, block_state, broken_name, 16, seed);
        state.last_local_break = Some((hit.pos, time.elapsed_secs()));
        spatial.write(SpatialSound {
            npc_fall: None,
            clip: crate::audio::steps::block_sound_clip(broken_name, seed).into(),
            pos: glam::DVec3::new(
                f64::from(hit.pos.x) + 0.5,
                f64::from(hit.pos.y) + 0.5,
                f64::from(hit.pos.z) + 0.5,
            ),
            gain: 0.72,
            rate: 0.88,
        });
        if let Some(mut conn) = connections.iter_mut().next() {
            let _ = conn.write_packet_fallible(&ServerboundPlayerAction {
                action: PlayerAction::StartDestroyBlock,
                pos: hit.pos,
                direction: hit.face,
                sequence: VarInt(seq),
            });
            let _ = conn.write_packet_fallible(&ServerboundPunch);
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
        inf.punch_swing_s = PUNCH_SWING_DUR_S;
        state.dig_cooldown_ticks = DIG_BREAK_COOLDOWN_TICKS;
        return;
    }

    if mode.0 != GameMode::Survival || data.hardness < 0.0 {
        abort_active(&mut state, &mut connections);
        return;
    }

    if state.dig_active.is_some_and(|(p, _)| p != hit.pos) {
        abort_active(&mut state, &mut connections);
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

    let started_this_tick = state.dig_active.is_none();
    if started_this_tick {
        if state.dig_cooldown_ticks > 0 && presses == 0 {
            return;
        }
        let seq = predictions
            .as_deref_mut()
            .map_or(0, BlockPredictions::next_sequence);
        if rate >= 1.0 {
            // Instant-break survival block (grass, flowers, torches, etc.): predict immediately
            // and send StartDestroyBlock only (matching vanilla server instant break).
            let replacement = broken_state(&blocks.0, block_state);
            if let Some(replaced) = store.set_block(hit.pos, replacement)
                && let Some(pred) = predictions.as_deref_mut()
            {
                pred.record(seq, hit.pos, replaced);
            }
        }
        if let Some(mut conn) = connections.iter_mut().next() {
            let _ = conn.write_packet_fallible(&ServerboundPlayerAction {
                action: PlayerAction::StartDestroyBlock,
                pos: hit.pos,
                direction: hit.face,
                sequence: VarInt(seq),
            });
            let _ = conn.write_packet_fallible(&ServerboundPunch);
        }
        let broken_name = blocks
            .0
            .owner(block_state)
            .map_or("stone", |o| o.identifier.path());
        if rate >= 1.0 {
            let seed = (hit.pos.x as u32).wrapping_mul(73856093) ^ (hit.pos.z as u32).wrapping_mul(83492791);
            spawn_block_break_particles(&mut vfx, hit.pos, block_state, broken_name, 14, seed);
            state.last_local_break = Some((hit.pos, time.elapsed_secs()));
            spatial.write(SpatialSound {
                npc_fall: None,
                clip: crate::audio::steps::block_sound_clip(broken_name, seed).into(),
                pos: glam::DVec3::new(
                    f64::from(hit.pos.x) + 0.5,
                    f64::from(hit.pos.y) + 0.5,
                    f64::from(hit.pos.z) + 0.5,
                ),
                gain: 0.68,
                rate: 0.90,
            });
            inf.punch_swing_s = PUNCH_SWING_DUR_S;
            state.dig_active = None;
            state.dig_progress = 0.0;
            state.dig_swing_ticks = 0;
            state.dig_cooldown_ticks = DIG_BREAK_COOLDOWN_TICKS;
            return;
        }
        state.dig_active = Some((hit.pos, hit.face));
        state.dig_progress = 0.0;
        state.dig_swing_ticks = 0;
    }

    state.dig_progress += rate;
    let mining_name = blocks
        .0
        .owner(block_state)
        .map_or("stone", |o| o.identifier.path());

    if state.dig_swing_ticks.is_multiple_of(5) {
        inf.punch_swing_s = PUNCH_SWING_DUR_S;
        let seed = u32::from(state.dig_swing_ticks).wrapping_mul(2654435761) ^ (hit.pos.x as u32);
        spawn_block_break_particles(&mut vfx, hit.pos, block_state, mining_name, 4, seed);
        spatial.write(SpatialSound {
            npc_fall: None,
            clip: crate::audio::steps::block_sound_clip(mining_name, seed).into(),
            pos: glam::DVec3::new(hit.point.x, hit.point.y, hit.point.z),
            gain: 0.34,
            rate: 1.08,
        });
        if let Some(mut conn) = connections.iter_mut().next() {
            let _ = conn.write_packet_fallible(&ServerboundPunch);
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
        let replacement = broken_state(&blocks.0, block_state);
        if let Some(replaced) = store.set_block(hit.pos, replacement)
            && let Some(pred) = predictions.as_deref_mut()
        {
            pred.record(seq, hit.pos, replaced);
        }
        let seed = (hit.pos.x as u32).wrapping_mul(73856093) ^ (hit.pos.y as u32).wrapping_mul(19349663);
        spawn_block_break_particles(&mut vfx, hit.pos, block_state, mining_name, 16, seed);
        state.last_local_break = Some((hit.pos, time.elapsed_secs()));
        spatial.write(SpatialSound {
            npc_fall: None,
            clip: crate::audio::steps::block_sound_clip(mining_name, seed).into(),
            pos: glam::DVec3::new(
                f64::from(hit.pos.x) + 0.5,
                f64::from(hit.pos.y) + 0.5,
                f64::from(hit.pos.z) + 0.5,
            ),
            gain: 0.72,
            rate: 0.88,
        });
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

/// Resolves Sector-0 in-world hand key actions (`Backspace` / `Ctrl+Backspace` to drop, `F` to swap
/// offhand). `Q` is intentionally unbound from item drop so tactical `Q`/`E` lean never drops weapons.
pub(crate) fn sector0_hand_actions_for_keys(keys: &ButtonInput<KeyCode>) -> Vec<HandAction> {
    let mut actions = Vec::new();
    if keys.just_pressed(KeyCode::Backspace) {
        let drop_all = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
        actions.push(if drop_all {
            HandAction::DropStack
        } else {
            HandAction::DropOne
        });
    }
    if keys.just_pressed(KeyCode::KeyF) {
        actions.push(HandAction::SwapHands);
    }
    actions
}

/// Replaces vanilla `HandKeysPlugin::read_hand_keys` so `Q` leans cleanly without dropping weapons
/// and `Backspace` (`Ctrl+Backspace` for stack) drops the held item during normal on-foot gameplay.
pub(crate) fn read_sector0_hand_keys(
    keys: Res<ButtonInput<KeyCode>>,
    guard: InteractUiGuard,
    inf: Res<InfantryControlState>,
    player: Query<(Entity, Option<&PhysicsTransform>), With<Player>>,
    world_state: Option<Res<Sector0ClientWorldState>>,
    catalog: Option<Res<crate::vehicle::catalog::VehicleSpecCatalog>>,
    mut inputs: MessageWriter<HandInput>,
) {
    if !guard.cursor_ready(&inf) {
        return;
    }
    let Some((viewer, ptf)) = player.iter().next() else {
        return;
    };
    let near_cab_door = ptf
        .zip(world_state.as_deref())
        .zip(catalog.as_deref())
        .is_some_and(|((tf, ws), cat)| {
            crate::vehicle::control::find_nearest_cab_door(
                glam::DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z),
                ws,
                cat,
            )
            .is_some()
        });
    let holding_firearm = inf.displayed_weapon.is_some();
    for action in sector0_hand_actions_for_keys(&keys) {
        if (near_cab_door || holding_firearm) && action == HandAction::SwapHands {
            continue;
        }
        inputs.write(HandInput { viewer, action });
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

    #[test]
    fn sector0_hand_keys_rebind_drop_to_backspace_and_never_drop_on_q() {
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::KeyQ);
        assert!(
            sector0_hand_actions_for_keys(&keys).is_empty(),
            "Q must never trigger item/weapon drop"
        );

        let mut drop_one = ButtonInput::<KeyCode>::default();
        drop_one.press(KeyCode::Backspace);
        assert_eq!(
            sector0_hand_actions_for_keys(&drop_one),
            vec![HandAction::DropOne]
        );

        let mut drop_stack = ButtonInput::<KeyCode>::default();
        drop_stack.press(KeyCode::ControlLeft);
        drop_stack.press(KeyCode::Backspace);
        assert_eq!(
            sector0_hand_actions_for_keys(&drop_stack),
            vec![HandAction::DropStack]
        );

        let mut swap = ButtonInput::<KeyCode>::default();
        swap.press(KeyCode::KeyF);
        assert_eq!(
            sector0_hand_actions_for_keys(&swap),
            vec![HandAction::SwapHands]
        );
    }

    #[test]
    fn melee_punch_clips_split_hit_and_air_and_exist_on_disk() {
        let sounds_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../client/src/main/resources/assets/sector0/sounds");
        let hits: Vec<&str> = (0..3).map(|i| melee_punch_clip(true, i)).collect();
        let airs: Vec<&str> = (0..3).map(|i| melee_punch_clip(false, i)).collect();
        assert_eq!(
            hits,
            vec![
                "player/melee_punch_hit_1.ogg",
                "player/melee_punch_hit_2.ogg",
                "player/melee_punch_hit_3.ogg",
            ]
        );
        assert_eq!(
            airs,
            vec![
                "player/melee_punch_air_1.ogg",
                "player/melee_punch_air_2.ogg",
                "player/melee_punch_air_3.ogg",
            ]
        );
        for clip in hits.into_iter().chain(airs) {
            assert!(
                sounds_root.join(clip).is_file(),
                "missing melee punch sound on disk: {clip}"
            );
        }
    }
}
