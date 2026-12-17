//! LocalPlayerBody is a frame-posed host entity. Its network id is a sentinel,
//! and its current position has already been interpolated by the camera.
#[path = "gear_gesture.rs"]
pub(super) mod gear_gesture;
use super::peer::{Footwork, Pose, Skin, StowSource, approach};
use super::peer_draw::PeerDraw;
use super::{
    EntityMotion, JoinedGame, Sector0ClientWorldState, UavControlState, VehicleControlState,
};
use crate::infantry::{
    anim::ActiveWeaponClip,
    catalog::ClientWeaponCatalog,
    control::empty_stow_duration_s,
    state::{InfantryControlState, ParkourActionKind},
};
use crate::tactical::gear_ui::{GearUiState, active_local_gear};
use bevy::prelude::*;
use glam::{DVec3, Quat, Vec3};
use mcrs_minecraft_client::local_player_body::LocalPlayerBody;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_entity_render::{
    EntityAssets, EntitySlot, EntityViews, PlayerModel, PlayerSkin, SlotArena,
};
use mcrs_minecraft_entity_visual::{CameraMode, Equipment, SyncedData};
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_protocol_game::entity::EquipmentSlot;
use sector0_protocol::messages::{
    BODY_ACTION_CLIMB_2B, BODY_ACTION_INSPECT, BODY_ACTION_MANTLE_1B, BODY_ACTION_MELEE_BASH,
    BODY_ACTION_NONE, BODY_ACTION_RELOAD_CANCEL, BODY_ACTION_RELOAD_DRY,
    BODY_ACTION_RELOAD_EMPTY_START, BODY_ACTION_RELOAD_END, BODY_ACTION_RELOAD_LOOP,
    BODY_ACTION_RELOAD_START, BODY_ACTION_RELOAD_TAC, BODY_ACTION_VAULT_1B,
};
use sector0_weapons::PlayerStance;

#[derive(Resource, Default)]
pub(crate) struct Body {
    skin: Option<(Entity, u32, Skin)>,
    stow_source: Option<StowSource>,
    active: Option<u32>,
    pos: DVec3,
    yaw: f32,
    yaw_state: sector0_medical::body_pose::footwork::BodyYawState,
    vest: f32,
    gear_clock: gear_gesture::Clock,
    pose: Pose,
    local_steps: [Vec3; 2],
    local_sprint: f32,
    feet: Footwork,
    stumble: super::fall::Stumble,
}

impl Body {
    pub(super) fn active_id(&self) -> Option<u32> {
        self.active
    }

    // The local host has a sentinel entity ID. Capture the previous frame
    // before animate clears the active pose on the first frame of death.
    pub(super) fn fall_pose(&self, id: u32) -> Option<(Pose, f32, Skin)> {
        if self.active != Some(id) {
            return None;
        }
        Some((self.pose, self.yaw, self.skin.as_ref()?.2.clone()))
    }

    pub(crate) fn current_skin(&self) -> Option<(String, std::sync::Arc<[u8]>, bool)> {
        let (_, _, skin) = self.skin.as_ref()?;
        Some((skin.key.clone(), std::sync::Arc::clone(&skin.pixels), skin.slim))
    }

    pub(crate) fn owns_action_arms(&self) -> bool {
        self.active.is_some()
            && (self.pose.treatment.is_some() || self.pose.gear_gesture.is_some())
    }

    pub(crate) fn first_person_prone(&self) -> Option<f32> {
        self.active?;
        self.pose
            .prone
            .is_finite()
            .then(|| self.pose.prone.clamp(0.0, 1.0))
    }

    /// Computes live 1P torso shoulder sockets (`[right, left]`) projected into camera view space,
    /// matching the exact rearward 1P body shift used by `local::extract` (zero 1-frame lag).
    pub(crate) fn first_person_shoulders_cam(
        &self,
        eye_world: DVec3,
        cam_rot: Quat,
    ) -> Option<[Vec3; 2]> {
        self.active?;
        if self.pose.treatment.is_some() || self.pose.roll.is_some() || self.pose.ledge.is_some() {
            return None;
        }
        let slim = self.skin.as_ref().is_some_and(|(_, _, s)| s.slim);
        let mut p = self.pose;
        p.operator = Default::default();
        p.item = None;
        p.free_hand = None;
        // Strip server-clock unarmed arm-swing twist so firearm/prop shoulders stay smoothly
        // locked to the local torso without opposing beat-frequency oscillation during sprint.
        p.moving = 0.0;
        p.steps = [Vec3::ZERO; 2];
        p.sprint = self.local_sprint;
        let rear = 0.39 + 0.14 * self.local_sprint + 0.36 * p.prone + 0.065 * self.vest;
        let body_rot = Quat::from_rotation_y(self.yaw);
        let body_world = self.pos + (body_rot * Vec3::Z * rear).as_dvec3();
        let skeleton = super::pose::unarmed(p, slim);
        let inv_cam = cam_rot.inverse();
        let to_cam = |local_pt: Vec3| -> Vec3 {
            let world_pt = body_world + (body_rot * local_pt).as_dvec3();
            inv_cam * (world_pt - eye_world).as_vec3()
        };
        let r_cam = to_cam(skeleton[5].w_axis.truncate());
        let l_cam = to_cam(skeleton[8].w_axis.truncate());
        (r_cam.is_finite() && l_cam.is_finite()).then_some([r_cam, l_cam])
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum View {
    World,
    Shadow,
    First { arms: bool },
}

#[derive(Clone)]
pub(super) struct Appearance {
    pub view: View,
    pub gear: [String; 3],
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn animate(
    time: Res<Time>,
    mut body: ResMut<Body>,
    mut arena: ResMut<SlotArena>,
    assets: Option<Res<EntityAssets>>,
    world: Res<Sector0ClientWorldState>,
    columns: Option<Res<mcrs_minecraft_client_world::column_store::ColumnStore>>,
    blocks: Option<Res<mcrs_minecraft_block::definition::Blocks>>,
    inf: Res<InfantryControlState>,
    catalog: Res<ClientWeaponCatalog>,
    vehicle: Option<Res<VehicleControlState>>,
    gear: Option<Res<GearUiState>>,
    uav: Option<Res<UavControlState>>,
    (camera, swallow): (
        Option<Res<CameraMode>>,
        Option<Res<super::swallow::demo::SwallowDemoState>>,
    ),
    joined: Query<&JoinedGame>,
    players: Query<(&SyncedData, Option<&PlayerGameMode>), With<Player>>,
    hosts: Query<
        (
            Entity,
            &EntityMotion,
            Option<Ref<PlayerSkin>>,
            Option<&PlayerModel>,
            Option<&EntitySlot>,
            &EntityViews,
            Option<&Equipment>,
        ),
        With<LocalPlayerBody>,
    >,
) {
    let Ok((host, motion, skin, model, slot, views, equipment)) = hosts.single() else {
        *body = Body::default();
        return;
    };
    // Only change the host's world bit. Restore it on fallback, even if mcrs
    // skipped writing this unchanged host this frame. Inventory figures have
    // a separate entity and never pass the LocalPlayerBody filter.
    let mut mask_native = |replace: bool| {
        if let Some(slot) = slot
            && let Some(mut cull) = arena.cull(slot.slot).copied()
        {
            let bit = EntityViews::WORLD.cull_flags();
            cull.flags &= !bit;
            if !replace {
                cull.flags |= views.cull_flags() & bit;
            }
            arena.write_cull(slot.slot, cull);
        }
    };
    let id = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());
    let (Some(id), Some(assets), Ok((data, mode))) = (id, assets, players.single()) else {
        *body = Body::default();
        mask_native(false);
        return;
    };
    let dead = super::fall::dead(&world, id);
    let held = inf.displayed_weapon.as_ref();
    let stowing = inf.stow_remaining_s > 0. && held.is_some();
    let puma_u = uav
        .as_deref()
        .map_or(0.0, UavControlState::puma_launch_progress_01);
    let resting_device = uav
        .as_deref()
        .and_then(|u| u.held_display)
        .or_else(|| {
            if inf.grenade_pin_pulled || inf.grenade_cooking || inf.grenade_throw_anim_s > 0.0 {
                inf.grenade_held_id
                    .as_deref()
                    .and_then(crate::tactical::presentation::Device::for_id)
            } else {
                None
            }
        });
    let device = if puma_u > 0.0 {
        Some(crate::tactical::presentation::Device::Puma)
    } else {
        resting_device
    };
    let treatment_ns = crate::protocol_bridge::monotonic_now_ns();
    let treatment = super::medicine::for_entity(&world, id, treatment_ns);
    let balance = super::fall::Stumble::state(&world, id);
    let impaired = balance.0 != 0 || body.stumble.active();
    let swallow_active = swallow
        .as_deref()
        .is_some_and(super::swallow::demo::SwallowDemoState::is_active);
    let first_person = camera
        .as_deref()
        .is_none_or(|m| *m == CameraMode::FirstPerson);
    let active_gear = gear
        .as_deref()
        .and_then(|ui| active_local_gear(&world, ui, Some(id)))
        .or_else(|| world.player_gear.get(&id));
    // A synchronized helmet can also occupy the vanilla head slot. Treat
    // only matching armor slots as mirrors, keeping all other native items.
    let wearable = |device: crate::tactical::presentation::Device| {
        device.folder() == "gear" && !device.id().starts_with("plate_")
    };
    let native_equipment = equipment.is_some_and(|e| {
        EquipmentSlot::ALL.into_iter().any(|slot| {
            e.get(slot).is_some()
                && !active_gear.is_some_and(|g| match slot {
                    EquipmentSlot::MainHand => device.is_some_and(wearable),
                    EquipmentSlot::Head => !g.helmet_id.is_empty(),
                    EquipmentSlot::Chest => !g.vest_id.is_empty(),
                    _ => false,
                })
        })
    });
    let gear_panel_open = gear
        .as_deref()
        .is_some_and(|ui| ui.active_panel == crate::tactical::gear_ui::GearPanelKind::Backpack);
    let gear_ids = active_gear.map(|g| {
        [
            g.helmet_id.as_str(),
            g.vest_id.as_str(),
            g.backpack_id.as_str(),
        ]
    });
    // Only fall back to mcrs's native body in 3P when holding vanilla Minecraft items;
    // in 1P keep the player's real hand/arm active so vanilla items & block interactions still show & swing the hand!
    // Keep our articulated body active when a gear equip/backpack gesture is playing or starting.
    let native_item = !swallow_active
        && !first_person
        && !impaired
        && treatment.is_none()
        && !body.gear_clock.wants_body(gear_ids, gear_panel_open)
        && native_equipment
        && held.is_none()
        && !stowing
        && device.is_none()
        && inf.using.is_none();
    let frame = motion.current;
    let seated_vehicle = vehicle
        .as_deref()
        .is_some_and(VehicleControlState::is_seated);
    if dead
        || data.is_dying()
        || data.is_invisible()
        || (data.is_swimming() && !impaired)
        || data.is_fall_flying()
        || mode.is_some_and(|mode| mode.0 == GameMode::Spectator)
        || seated_vehicle
        || native_item
        || !frame.position.is_finite()
        || !frame.yaw.is_finite()
        || !frame.pitch.is_finite()
    {
        body.active = None;
        body.stumble = Default::default();
        // Mask mcrs's 20 Hz native player body when seated inside a vehicle (cab::animate
        // renders visible crew for wheeled cabs; enclosed tanks must never show a lagging ghost).
        mask_native(dead || seated_vehicle);
        return;
    }
    let model_slim = matches!(model, Some(PlayerModel::Slim));
    let slim = swallow
        .as_deref()
        .filter(|d| d.is_active())
        .map_or(model_slim, |d| d.effective_slim(model_slim));
    let same_host = body
        .skin
        .as_ref()
        .is_some_and(|(entity, _, _)| *entity == host);
    if body.active != Some(id) || !same_host {
        let gear_clock = if same_host {
            std::mem::take(&mut body.gear_clock)
        } else {
            Default::default()
        };
        *body = Body {
            gear_clock,
            ..Body::default()
        };
    }
    if body.skin.as_ref().is_none_or(|(_, generation, current)| {
        *generation != assets.generation || slim != current.slim
    }) || skin.as_ref().is_some_and(|s| s.is_changed())
    {
        let Some(resolved) = Skin::resolve(&assets, skin.as_deref(), slim) else {
            body.active = None;
            mask_native(false);
            return;
        };
        body.skin = Some((host, assets.generation, resolved));
    }
    mask_native(true);
    let dt = time.delta_secs().min(0.1);
    let body = &mut *body;
    body.active = Some(id);
    if stowing {
        if body.stow_source.is_none()
            && let Some(old) = held
        {
            body.stow_source = Some(StowSource::capture(body.pose, &old.weapon_id, &catalog));
        }
    } else {
        body.stow_source = None;
    }
    body.pos = DVec3::from_array(frame.position.to_array());
    let look_yaw = std::f32::consts::PI - frame.yaw.to_radians();
    let yaw_move_drive = if inf.parkour.is_some() {
        1.0
    } else {
        inf.walk_bob_strength
    };
    let (follow_yaw, head_yaw_rel, _) = body.yaw_state.update(
        look_yaw,
        yaw_move_drive,
        inf.ads_progress_01,
        body.pose.prone,
        dt,
    );
    let first_person = camera.as_deref().is_none_or(|m| *m == CameraMode::FirstPerson);
    body.yaw = if first_person { look_yaw } else { follow_yaw };
    body.pose.head_yaw_rel = if first_person { 0.0 } else { head_yaw_rel };
    body.pose.airborne = inf.air_blend_01;
    body.pose.vy_mps = inf.vy_mps;
    body.pose.landing_01 = inf.landing_body_comp_01.max(inf.landing_pulse_01);
    let has_vest = active_gear.is_some_and(|g| !g.vest_id.is_empty());
    approach(&mut body.vest, f32::from(has_vest), dt, 18.);
    let p = &mut body.pose;
    approach(
        &mut p.prone,
        f32::from(inf.stance == PlayerStance::Prone),
        dt,
        6.7,
    );
    // During a shared action use the same stance snapshot as the observer.
    let crouching = if treatment.is_some() {
        world
            .player_stances
            .get(&id)
            .map_or(inf.stance == PlayerStance::Crouching, |s| {
                s.stance == PlayerStance::Crouching.wire_tag()
            })
    } else {
        inf.stance == PlayerStance::Crouching
    };
    approach(
        &mut p.crouch,
        f32::from(crouching),
        dt,
        super::medicine::crouch_rate(treatment),
    );
    let target_pitch = -frame.pitch.to_radians();
    if first_person {
        p.pitch = target_pitch;
    } else {
        approach(&mut p.pitch, target_pitch, dt, 30.);
    }
    approach(&mut p.blocked, inf.obstruction_01, dt, 18.);
    super::pose::nearby_wall(
        p,
        held.and_then(|w| catalog.render_spec(&w.weapon_id))
            .map(|w| w.length_m),
        body.pos,
        body.yaw,
        columns.as_deref().zip(blocks.as_deref()),
        dt,
    );
    p.sprint = inf.sprint_blend_01;
    p.carry_sprint = Some(inf.carry_sprint);
    p.moving = inf.walk_bob_strength;
    let eff_lean = if inf.eff_lean_01.is_finite() {
        inf.eff_lean_01.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    p.lean_lat = eff_lean * (1.0 - p.prone);
    body.feet.local(
        p,
        body.pos,
        body.yaw,
        dt,
        inf.walk_bob_phase,
        inf.preview_speed(),
    );
    body.local_steps = p.steps;
    body.local_sprint = inf.sprint_blend_01;
    p.operator
        .advance_carrier(device, world.peer_uav_visuals.get(&id), dt);
    p.operator.sync_puma_launch(puma_u, resting_device);
    p.operator.grenade_pin = inf.grenade_pin_pulled;
    p.operator.grenade_cook = inf.grenade_cooking;
    p.operator.grenade_underhand = inf.grenade_underhand;
    p.operator.grenade_throw =
        (inf.grenade_throw_anim_s / crate::tactical::presentation::GRENADE_THROW_DURATION_S)
            .clamp(0.0, 1.0);
    p.operator.grenade_cook_t = inf.grenade_cook_elapsed_s;
    p.operator.advance_grenade_blends(dt);
    if let Some((_, progress)) = uav.as_deref().and_then(|u| u.camera_press) {
        p.operator.press = progress;
    }
    p.device_time = time.elapsed_secs();
    p.item = inf.using.filter(|u| u.accepted);
    p.treatment = treatment;
    p.treatment_ns = treatment_ns;
    (p.treatment_wall, p.space) = super::medicine::body_space(
        body.pos,
        body.yaw,
        columns.as_deref().zip(blocks.as_deref()),
        treatment.is_some(),
    );
    p.dressings = super::medicine::dressings(&world, id);
    p.roll = inf.roll;
    let vm = inf.viewmodel_pose;
    p.ads = if held.is_some() && inf.ads_progress_01.is_finite() {
        inf.ads_progress_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let draw_ready_s = weapon_draw_ready_s(&catalog, held.map(|w| w.weapon_id.as_str()));
    p.lower = (1. - inf.draw_elapsed_s / draw_ready_s).clamp(0., 1.).powi(3);
    p.kick = (vm.bolt_kick_m / 0.09).clamp(0., 1.);
    p.shot_age = Some(inf.fire_anim_s);
    p.belt_remaining = held.map(|ws| ws.mag_count);
    p.last_round = inf.bolt_locked_open || (inf.fire_anim_is_last_round && inf.fire_anim_s < 0.17);
    p.empty_feed = vm.reload_is_empty;
    p.bolt_cycle_t = if let Some(t) = inf.bolt_cycle_elapsed_s
        && let Some(w) = held
        && catalog.is_bolt_action(&w.weapon_id)
    {
        (t / catalog.bolt_cycle_duration(&w.weapon_id).max(0.1)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.ready = inf.fire_ready;
    p.left_shoulder = held.is_some() && inf.left_shoulder && !inf.customize_open && inf.bipod.action == 0;
    p.shoulder_swap = held.and(inf.shoulder_swap_elapsed_s).map(|t| {
        (
            (t / inf.shoulder_swap_duration_s.max(0.1)).clamp(0.0, 1.0),
            inf.shoulder_swap_to_left,
        )
    });
    p.hand_return = inf.hand_return;
    p.check_elapsed = if held.is_some() && inf.parkour.is_none() && inf.roll.is_none() {
        inf.check_pose_time()
    } else {
        None
    };
    p.ledge = None;
    p.palm_side = None;
    p.reload_cycle = vm.reload_cycle_index;
    (p.action, p.progress) = if let Some(action) = &inf.parkour {
        let [right, left] = action.palms;
        let inv = Quat::from_rotation_y(-body.yaw);
        p.ledge = Some(inv * ((right + left) * 0.5 - body.pos).as_vec3());
        p.palm_side = Some(inv * (right - left).as_vec3().normalize_or_zero());
        p.operator.held = None;
        p.operator.puma_launch = 0.0;
        let kind = match action.kind {
            ParkourActionKind::Climb2B => BODY_ACTION_CLIMB_2B,
            ParkourActionKind::Vault1B => BODY_ACTION_VAULT_1B,
            ParkourActionKind::Mantle1B => BODY_ACTION_MANTLE_1B,
        };
        (kind, action.progress_01())
    } else if inf.bipod.action != 0 {
        (inf.bipod.action, inf.bipod.progress)
    } else {
        match vm.anim.clip {
            ActiveWeaponClip::ReloadTactical => (BODY_ACTION_RELOAD_TAC, vm.reload_progress_01),
            ActiveWeaponClip::ReloadEmpty => (BODY_ACTION_RELOAD_DRY, vm.reload_progress_01),
            ActiveWeaponClip::ReloadStart => (BODY_ACTION_RELOAD_START, vm.reload_progress_01),
            ActiveWeaponClip::ReloadEmptyStart => {
                (BODY_ACTION_RELOAD_EMPTY_START, vm.reload_progress_01)
            }
            ActiveWeaponClip::ReloadLoop => (BODY_ACTION_RELOAD_LOOP, vm.reload_progress_01),
            ActiveWeaponClip::ReloadEnd => (BODY_ACTION_RELOAD_END, vm.reload_progress_01),
            ActiveWeaponClip::ReloadCancel => (BODY_ACTION_RELOAD_CANCEL, vm.reload_progress_01),
            ActiveWeaponClip::Inspect => {
                let duration = held
                    .and_then(|w| catalog.inspection_duration_s(&w.weapon_id))
                    .unwrap_or(1.8);
                (
                    BODY_ACTION_INSPECT,
                    (vm.anim.time_s / duration.max(0.1)).clamp(0., 1.),
                )
            }
            ActiveWeaponClip::MeleeBash => (
                BODY_ACTION_MELEE_BASH,
                (vm.anim.time_s / crate::infantry::state::MELEE_BASH_DURATION_S).clamp(0., 1.),
            ),
            _ => (BODY_ACTION_NONE, 0.),
        }
    };
    let sample = world
        .motion_pose(id, treatment_ns)
        .filter(|_| !impaired && inf.preview_speed().is_none() && inf.qa.force_stance.is_none());
    p.playback(sample, body.pos, body.yaw, true);
    // Observe the state after playback has resolved both local prediction
    // and authoritative actions. Allow gear gestures while holding an idle weapon,
    // radio, or block, crouched, walking, or hovering in Creative; cancel on
    // active combat, sprint, prone, roll, parkour, medical, or swallow.
    let weapon_busy = held.is_some()
        && (inf.bipod.action != BODY_ACTION_NONE
            || inf.ads_held
            || p.check_elapsed.is_some()
            || inf.melee_elapsed_s.is_some()
            || inf.ads_progress_01 >= 0.05
            || inf.lean_01.abs() > 0.05
            || inf.fire_anim_s < 0.36
            || matches!(
                vm.anim.clip,
                ActiveWeaponClip::ReloadTactical
                    | ActiveWeaponClip::ReloadEmpty
                    | ActiveWeaponClip::ReloadStart
                    | ActiveWeaponClip::ReloadEmptyStart
                    | ActiveWeaponClip::ReloadLoop
                    | ActiveWeaponClip::ReloadEnd
                    | ActiveWeaponClip::ReloadCancel
                    | ActiveWeaponClip::Inspect
            ));
    let combat_busy = weapon_busy
        || stowing
        || inf.punch_swing_s > 0.
        || inf.grenade_pin_pulled
        || inf.grenade_cooking
        || inf.grenade_throw_anim_s > 0.
        || p.operator.puma_launch > 0.;
    let idle = !swallow_active
        && !impaired
        && !combat_busy
        && p.treatment.is_none()
        && p.item.is_none()
        && p.roll.is_none()
        && p.ledge.is_none()
        && inf.using.is_none()
        && inf.roll.is_none()
        && inf.parkour.is_none()
        && !uav.as_deref().is_some_and(UavControlState::is_live_feed)
        && p.prone < 0.15
        && p.sprint < 0.25;
    p.gear_gesture = body.gear_clock.tick(gear_ids, gear_panel_open, idle, dt);
    if p.gear_gesture.is_some() {
        // Temporarily stow any held prop while both hands handle the gear item.
        p.operator.held = None;
        p.operator.puma_launch = 0.0;
    }
    body.stumble.advance(
        balance,
        *p,
        slim,
        body.pos,
        body.yaw,
        dt,
        columns.as_deref().zip(blocks.as_deref()),
    );
}

pub(super) fn weapon_draw_ready_s(catalog: &ClientWeaponCatalog, weapon_id: Option<&str>) -> f32 {
    catalog
        .draw_timing(weapon_id.unwrap_or_default())
        .duration_s
}

pub(super) fn gear_keys(gear: &sector0_protocol::messages::PlayerGearSyncMsg) -> [String; 3] {
    [&gear.helmet_id, &gear.vest_id, &gear.backpack_id].map(|key| {
        if key.is_empty() {
            String::new()
        } else {
            format!("gear:{key}")
        }
    })
}

pub(super) fn extract(
    main: &World,
    world: &Sector0ClientWorldState,
    id: u32,
    owns_arms: bool,
    out: &mut Vec<PeerDraw>,
) {
    let Some(body) = main.get_resource::<Body>().filter(|b| b.active == Some(id)) else {
        return;
    };
    let Some((_, _, skin)) = &body.skin else {
        return;
    };
    let camera = main
        .get_resource::<CameraMode>()
        .copied()
        .unwrap_or_default();
    let first = camera.is_first_person()
        && !main
            .get_resource::<UavControlState>()
            .is_some_and(UavControlState::is_live_feed)
        && !main
            .get_resource::<crate::tactical::artillery::ArtilleryMapState>()
            .is_some_and(|map| map.open);
    let mut pose = body.pose;
    pose.stow = None;
    let mut attachments = Default::default();
    let mut length = 0.;
    let weapon = if let Some(action) = pose.treatment {
        format!("medicine:{}", action.id())
    } else if let Some(item) = pose.item {
        format!("item:{}", item.kind.id())
    } else if pose.gear_gesture.is_some() {
        String::new()
    } else if let Some(device) = pose.operator.held {
        format!("{}:{}", device.geo_prefix(), device.id())
    } else if let Some(inf) = main.get_resource::<InfantryControlState>()
        && let Some(catalog) = main.get_resource::<ClientWeaponCatalog>()
        && let Some(held) = inf.displayed_weapon.as_ref()
        && let Some(spec) = catalog.render_spec(&held.weapon_id)
    {
        if inf.stow_remaining_s.is_finite() && inf.stow_remaining_s > 0. {
            let duration = empty_stow_duration_s(catalog, &held.weapon_id).max(0.01);
            let t = (1. - inf.stow_remaining_s / duration).clamp(0., 1.);
            body.stow_source.unwrap_or_default().apply(&mut pose, t, duration);
        }
        length = spec.length_m;
        pose.carry_profile = crate::infantry::traversal::Carry::from_item(catalog, &held.weapon_id);
        let mut keys = held.equipped_attachments.clone();
        if !held.mag_id.is_empty()
            && inf.qa.weapon_override.is_none()
            && let Some(slot) = keys.last_mut()
        {
            slot.clone_from(&held.mag_id);
        }
        attachments = keys.map(|s| {
            if s.is_empty() {
                s
            } else {
                format!("attach:{s}")
            }
        });
        format!("weapon:{}", held.weapon_id)
    } else {
        String::new()
    };
    let gear = main
        .get_resource::<GearUiState>()
        .and_then(|ui| active_local_gear(world, ui, Some(id)))
        .or_else(|| world.player_gear.get(&id))
        .map(gear_keys)
        .unwrap_or_default();
    if !weapon.is_empty() || (first && owns_arms) {
        pose.gear_gesture = None;
    }
    let (block, sky) = super::sample_voxel_light(main.get_resource(), body.pos.to_array());
    let bodies = main.get_resource::<super::fall::Bodies>();
    let flinch = bodies.and_then(|b| b.flinch(id));
    let mut draw_skin = skin.clone();
    if let Some(b) = bodies {
        b.apply_wounds(id, world, &mut draw_skin);
    }
    let mut draw = PeerDraw {
        local: Some(Box::new(Appearance {
            view: if first { View::Shadow } else { View::World },
            gear,
        })),
        flinch,
        fallen: None,
        skin: draw_skin,
        pose,
        entity: id,
        pos: body.pos.to_array(),
        yaw: body.yaw,
        weapon,
        attachments,
        light: [block, sky],
        length,
        destroyed_mask: 0,
        mutilation_mask: 0,
        crushed: false,
    };
    if let Some((origin, yaw, bones, _slim)) = main
        .get_resource::<super::swallow::demo::SwallowDemoState>()
        .and_then(super::swallow::demo::SwallowDemoState::body_draw_pose)
    {
        draw.pos = origin.to_array();
        draw.yaw = yaw;
        draw.fallen = Some(Box::new(bones));
        draw.weapon.clear();
        draw.attachments = Default::default();
        draw.flinch = None;
        draw.pose.treatment = None;
        draw.pose.operator = Default::default();
        draw.pose.item = None;
        draw.pose.gear_gesture = None;
        draw.pose.dressings = [0; 7];
        if let Some(local) = &mut draw.local {
            local.gear = Default::default();
        }
        if first {
            // Keep full-body shadow caster in shadow map only (`View::Shadow`, skipped by camera pass).
            out.push(draw.clone());
            if let Some(local) = &mut draw.local {
                local.view = View::First { arms: true };
            }
            // Hide only the head for 1P; Pose.eye already agrees with Pose.body without `rear = 0.39`.
            draw.skin.key.push_str(":arms");
        }
        out.push(draw);
        return;
    }
    if let Some(bones) = body.stumble.palette(body.yaw, skin.slim) {
        draw.fallen = Some(bones);
        draw.yaw = 0.;
        draw.weapon.clear();
        draw.pose.treatment = None;
        out.push(draw);
        return;
    }
    if first {
        // Keep the unshifted, complete avatar for the sun and spotlights.
        // The eye pass draws only skin not already covered by the viewmodel.
        out.push(draw.clone());
        if let Some(local) = &mut draw.local {
            local.view = View::First {
                arms: !owns_arms || pose.treatment.is_some(),
            };
            let [helmet, _, pack] = &mut local.gear;
            let slot = pose.gear_gesture.map(gear_gesture::Playback::slot);
            if slot != Some(0) {
                helmet.clear();
            }
            if slot != Some(2) {
                pack.clear();
            }
        }
        if pose.gear_gesture.is_some() {
            // Gesture::sample already moves the body and gear as a group.
            draw.skin.key.push_str(":arms");
            out.push(draw);
            return;
        }
        if let Some(action) = pose.treatment {
            // The same mesh and prop are visible to the observer. Only omit
            // the head and keep the near plane clear during the forward bend.
            draw.skin.key.push_str(":arms");
            let offset = action.eye_offset(pose, draw.skin.slim);
            draw.pos =
                (body.pos + (Quat::from_rotation_y(body.yaw) * offset).as_dvec3()).to_array();
            out.push(draw);
            return;
        }
        draw.skin
            .key
            .push_str(if owns_arms { ":legs" } else { ":arms" });
        draw.weapon.clear();
        draw.pose.operator = Default::default();
        draw.pose.item = None;
        draw.flinch = None;
        // Motion packets and the local footsteps arrive on different clocks.
        // On an ordinary stride, move the free wrist with the predicted
        // camera between packets. Keep the world pose and its shadow intact.
        let free = !owns_arms && pose.roll.is_none() && pose.ledge.is_none();
        if free
            && pose
                .stamp
                .is_some_and(|s| s.action == sector0_protocol::motion::IDLE)
            && pose.prone < 0.01
            && let Some(input) = main.get_resource::<InfantryControlState>()
        {
            draw.pose.phase = input.walk_bob_phase;
            draw.pose.steps = body.local_steps;
            draw.pose.moving = input.walk_bob_strength;
            draw.pose.sprint = input.sprint_blend_01;
        }
        let pose = draw.pose;
        // Keep the near plane ahead of the chest as the shoulders roll forward.
        // Move only the visible skin, never the camera or the collision box.
        let mut rear = 0.39 + 0.14 * pose.sprint + 0.36 * pose.prone + 0.065 * body.vest;
        if !owns_arms {
            // As the shoulders settle on the floor the near plane clears
            // the chest earlier. Bring the full skin forward together, so
            // the extended hand is visible without lengthening either arm.
            let run = pose.sprint * (1. - pose.prone);
            rear -= 0.07 * run;
            let low = ((pose.prone - 0.7) / 0.3).clamp(0., 1.);
            rear += (0.48 + 0.065 * body.vest - rear) * low * low * (3. - 2. * low);
            // The same upper arm, elbow and wrist remain connected to the
            // shoulder. Leave the opposite arm free to counter the stride.
            let eye = main
                .get_resource::<InfantryControlState>()
                .map_or(1.62, |inf| 1.62 + inf.smooth_eye_offset_m);
            let (punch, air_hand, swinging) = main
                .get_resource::<InfantryControlState>()
                .map_or((Vec3::ZERO, Vec3::ZERO, false), |inf| {
                    let p = crate::infantry::world_interact::punch_swing_offset(inf.punch_swing_s);
                    let fall_lift = ((-inf.vy_mps - 1.0) / 12.0).clamp(0.0, 1.0) * inf.air_blend_01;
                    let sway_x = (-inf.sway_lag_yaw_deg * 0.0068).clamp(-0.065, 0.065);
                    let sway_y = (inf.sway_lag_pitch_deg * 0.0056).clamp(-0.055, 0.055);
                    let a = Vec3::new(
                        sway_x + 0.042 * fall_lift,
                        sway_y
                            + inf.vertical_lag_m * 1.25
                            + inf.landing_dip_m * 1.15
                            + 0.105 * fall_lift,
                        -0.045 * fall_lift,
                    );
                    (p, a, inf.punch_swing_s > 0.0)
                });
            let rest =
                sector0_medical::body_pose::gait::free_wrist_offset(pose.phase, pose.moving, run)
                    + Vec3::Z * (0.022 * run * body.vest)
                    + punch
                    + air_hand;
            let hand_pitch = if swinging {
                pose.pitch.clamp(-1.05, 1.05)
            } else {
                pose.pitch.clamp(-0.4, 0.6)
            };
            draw.pose.free_hand = Some(
                Vec3::new(0., eye, -rear) + Quat::from_rotation_x(hand_pitch) * rest,
            );
            draw.pose.free_hand_force_raise = swinging;
            if !free {
                // eye_motion moves only the body behind the near plane.
                // Preserve world-space contacts in the avatar's own frame.
                rear = 0.;
            }
        }
        if pose.ledge.is_some() || pose.roll.is_some() {
            // Never pull the torso backward into blocks during armed 1P parkour/rolls;
            // eye_motion handles near-plane clearance for both armed and unarmed 1P views.
            rear = 0.;
        }
        draw.pos =
            (body.pos + (Quat::from_rotation_y(body.yaw) * Vec3::Z * rear).as_dvec3()).to_array();
    }
    out.push(draw);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tactical::presentation::Device;

    #[test]
    fn host_is_already_interpolated_and_native_slot_recovers_on_fallback() {
        use mcrs_minecraft_entity_render::{CULL_VALID, CullRecord, SkinImage};
        use mcrs_minecraft_entity_visual::Placement;
        let mut app = App::new();
        let mut arena = SlotArena::default();
        let slot = arena.allocate();
        let flags = CULL_VALID | EntityViews::WORLD.cull_flags() | EntityViews::FIGURE.cull_flags();
        arena.write_cull(
            slot,
            CullRecord {
                flags,
                ..Default::default()
            },
        );
        app.insert_resource(arena)
            .init_resource::<Time>()
            .init_resource::<EntityAssets>()
            .init_resource::<Sector0ClientWorldState>()
            .init_resource::<ClientWeaponCatalog>()
            .init_resource::<InfantryControlState>()
            .init_resource::<Body>()
            .add_systems(PostUpdate, animate);
        let world = app.world_mut();
        world.spawn(JoinedGame {
            player_id: 57,
            dimensions: vec![],
        });
        world.spawn((Player, SyncedData::default()));
        let mut motion = EntityMotion::new(Placement::default(), Default::default());
        let pos = DVec3::new(300_000.037, 64., -210.203);
        motion.current.position = pos.to_array().into();
        motion.current.yaw = 90.;
        let skin = SkinImage::from_rgba(64, 64, vec![255; 64 * 64 * 4]).unwrap();
        world.spawn((
            LocalPlayerBody,
            motion,
            PlayerSkin(skin),
            PlayerModel::Slim,
            EntitySlot {
                slot,
                definition: 0,
            },
            EntityViews::WORLD,
        ));
        world.resource_mut::<InfantryControlState>().walk_bob_phase = 1.22;
        app.update();
        let body = app.world().resource::<Body>();
        assert_eq!(body.active, Some(57));
        assert_eq!(body.pos, pos);
        assert_eq!(body.pose.phase, 1.22);
        let (pose, _, skin) = body.fall_pose(57).unwrap();
        assert_eq!(pose.phase, 1.22);
        assert!(skin.slim);
        assert!(body.fall_pose(56).is_none());
        assert!((body.yaw - std::f32::consts::FRAC_PI_2).abs() < 0.001);
        assert!(body.skin.as_ref().unwrap().2.slim);
        let host_flags = |app: &App| {
            app.world()
                .resource::<SlotArena>()
                .cull(slot)
                .unwrap()
                .flags
        };
        assert_eq!(host_flags(&app), flags & !EntityViews::WORLD.cull_flags());
        app.world_mut().remove_resource::<EntityAssets>();
        app.update();
        assert_eq!(host_flags(&app), flags);
        assert_eq!(app.world().resource::<Body>().active, None);
    }

    fn equipped_state() -> Sector0ClientWorldState {
        use sector0_protocol::messages::WeaponStateSyncMsg;
        Sector0ClientWorldState {
            local_weapon: Some(WeaponStateSyncMsg {
                weapon_id: "ak12_2023".into(),
                mag_id: "current".into(),
                equipped_attachments: ["optic", "", "", "", "old"].map(String::from),
                chamber_ammo_id: 1,
                mag_count: 15,
                mag_cap: 30,
                fire_mode: 1,
                tactical_mode: 0,
                bolt_locked_open: false,
                heat_q: 0,
                reload_state: 0,
                reload_remaining_ms: 0,
                reject_reason: 0,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn first_person_particle_origins_follow_camera_bob_across_sections() {
        use mcrs_minecraft_client::camera::PlayerCamera;
        use mcrs_minecraft_render::CameraOrigin;
        let mut world = world_with_body();
        world.insert_resource(ClientWeaponCatalog::load_from_assets(
            &crate::vehicle::catalog::default_assets_root(),
        ));
        world.spawn((
            PlayerCamera,
            Transform::from_rotation(bevy::math::Quat::from_rotation_x(0.27)),
        ));
        let state = equipped_state();
        let eye = bevy::math::DVec3::new(1_000_000.1, 63.99, -34.34);
        world.insert_resource(CameraOrigin::of(eye));
        let cam_rot = Some(bevy::math::Quat::from_rotation_x(0.27));
        let before = super::super::fx::local(&world, &state, cam_rot).unwrap();
        world.insert_resource(CameraOrigin::of(eye + bevy::math::DVec3::Y * 0.02));
        let after = super::super::fx::local(&world, &state, cam_rot).unwrap();
        assert!((after.flash - before.flash).abs_diff_eq(DVec3::Y * 0.02, 0.000002));
        assert!((after.casing - before.casing).abs_diff_eq(DVec3::Y * 0.02, 0.000002));
        world.insert_resource(CameraMode::ThirdPersonBack);
        assert!(super::super::fx::local(&world, &state, cam_rot).is_none());
    }

    #[test]
    fn f5_uses_local_assets_and_current_magazine_even_without_a_peer() {
        let mut world = world_with_body();
        world.insert_resource(CameraMode::ThirdPersonBack);
        world.insert_resource(ClientWeaponCatalog::load_from_assets(
            &crate::vehicle::catalog::default_assets_root(),
        ));
        let state = equipped_state();
        world.resource_mut::<InfantryControlState>().displayed_weapon = state.local_weapon.clone();
        let mut out = vec![];
        extract(&world, &state, 23, false, &mut out);
        assert_eq!(out.len(), 1);
        let actor = &out[0];
        assert_eq!(actor.weapon, "weapon:ak12_2023");
        assert_eq!(actor.attachments[0], "attach:optic");
        assert_eq!(actor.attachments[4], "attach:current");
        assert!(actor.length > 0.);
    }

    #[test]
    fn weapon_handoff_keeps_the_outgoing_mesh_across_early_sync_and_fast_scroll() {
        use crate::infantry::control::advance_weapon_handoff;
        use sector0_protocol::ServerMessage;
        let mut world = world_with_body();
        world.insert_resource(CameraMode::ThirdPersonBack);
        let catalog =
            ClientWeaponCatalog::load_from_assets(&crate::vehicle::catalog::default_assets_root());
        let mut state = equipped_state();
        let old = state.local_weapon.clone().unwrap();
        let duration = empty_stow_duration_s(&catalog, &old.weapon_id);
        world.insert_resource(catalog);
        let tick = |world: &mut World, state: &Sector0ClientWorldState, slot, id: &str, dt| {
            world.resource_scope(|world, mut inf: Mut<InfantryControlState>| {
                advance_weapon_handoff(
                    &mut inf, world.resource::<ClientWeaponCatalog>(),
                    state.local_weapon.as_ref(), Some(slot), Some(id), dt,
                )
            })
        };
        let visible = |world: &World, state: &Sector0ClientWorldState| {
            let mut out = vec![];
            extract(world, state, 23, false, &mut out);
            out.remove(0)
        };
        tick(&mut world, &state, 0, "ak12_2023", 0.);
        tick(&mut world, &state, 0, "ak12_2023", 2.);
        let mut other = old.clone();
        other.weapon_id = "s0_m82".into();
        other.mag_id = "skipped".into();
        state.apply_server_message(&ServerMessage::WeaponStateSync(other));
        // Packet delivered after input but before extraction. No timer yet!
        let actor = visible(&world, &state);
        assert_eq!(actor.weapon, "weapon:ak12_2023");
        assert_eq!(actor.attachments[4], "attach:current");
        assert!(actor.pose.stow.is_none());
        tick(&mut world, &state, 0, "ak12_2023", 0.016);
        tick(&mut world, &state, 1, "s0_m82", duration * 0.4);
        let mut fresh = old.clone();
        fresh.mag_id = "fresh".into();
        fresh.equipped_attachments[0].clear();
        state.apply_server_message(&ServerMessage::WeaponStateSync(fresh));
        tick(&mut world, &state, 2, "ak12_2023", duration * 0.5);
        let actor = visible(&world, &state);
        assert!((actor.pose.stow.unwrap() - 0.9).abs() < 1e-4);
        assert_eq!(actor.attachments[4], "attach:current");
        assert_eq!(actor.attachments[0], "attach:optic");
        tick(&mut world, &state, 2, "ak12_2023", duration * 0.1 + 0.001);
        let actor = visible(&world, &state);
        assert!(actor.pose.stow.is_none());
        assert_eq!(actor.attachments[4], "attach:fresh");
        assert_eq!(world.resource::<InfantryControlState>().draw_elapsed_s, 0.);
        // Two separate slots contain the same model.
        state.apply_server_message(&ServerMessage::WeaponStateSync(old));
        assert_eq!(visible(&world, &state).attachments[4], "attach:fresh");
        tick(&mut world, &state, 0, "ak12_2023", 0.016);
        assert_eq!(visible(&world, &state).attachments[4], "attach:fresh");
        tick(&mut world, &state, 0, "ak12_2023", duration + 0.01);
        assert_eq!(visible(&world, &state).attachments[4], "attach:current");
    }

    #[test]
    fn f5_stow_to_empty_keeps_the_same_item_until_the_timer_expires() {
        let mut world = world_with_body();
        world.insert_resource(CameraMode::ThirdPersonBack);
        let catalog =
            ClientWeaponCatalog::load_from_assets(&crate::vehicle::catalog::default_assets_root());
        let mut state = equipped_state();
        let held = state.local_weapon.take().unwrap();
        let duration = empty_stow_duration_s(&catalog, &held.weapon_id);
        world.insert_resource(catalog);
        world.resource_mut::<Body>().pose.check_elapsed = Some(0.95);
        for phase in [0., 0.49, 0.998, 1.] {
            world.resource_mut::<InfantryControlState>().displayed_weapon =
                (phase < 1.).then(|| held.clone());
            world
                .resource_mut::<InfantryControlState>()
                .stow_remaining_s = duration * (1. - phase);
            let mut draws = vec![];
            extract(&world, &state, 23, false, &mut draws);
            let actor = &draws[0];
            if phase == 1. {
                assert!(actor.weapon.is_empty() && actor.pose.stow.is_none());
                assert!(actor.attachments.iter().all(String::is_empty));
            } else {
                assert_eq!(actor.weapon, "weapon:ak12_2023");
                assert_eq!(actor.attachments[4], "attach:current");
                assert!(actor.pose.check_elapsed.is_none());
                assert!((actor.pose.stow.unwrap() - phase).abs() < 1e-5);
            }
        }
        // A second instance of the same model keeps the outgoing magazine
        // and optic until the old hands and weapon actually leave the view.
        world.resource_mut::<InfantryControlState>().displayed_weapon = Some(held);
        world
            .resource_mut::<InfantryControlState>()
            .stow_remaining_s = duration * 0.5;
        world.resource_mut::<Body>().pose.check_elapsed = None;
        let mut next = equipped_state();
        let live = next.local_weapon.as_mut().unwrap();
        live.mag_id = "fresh".into();
        live.equipped_attachments[0].clear();
        let mut draws = vec![];
        extract(&world, &next, 23, false, &mut draws);
        assert_eq!(draws[0].pose.stow, Some(0.5));
        assert_eq!(draws[0].attachments[4], "attach:current");
        assert_eq!(draws[0].attachments[0], "attach:optic");
        world
            .resource_mut::<InfantryControlState>()
            .stow_remaining_s = 0.;
        draws.clear();
        world.resource_mut::<InfantryControlState>().displayed_weapon = next.local_weapon.clone();
        extract(&world, &next, 23, false, &mut draws);
        let actor = &draws[0];
        assert!(actor.pose.stow.is_none());
        assert_eq!(actor.attachments[4], "attach:fresh");
        assert!(actor.attachments[0].is_empty());
    }

    fn world_with_body() -> World {
        let mut world = World::new();
        let host = world.spawn(LocalPlayerBody).id();
        world.insert_resource(Body {
            active: Some(23),
            skin: Some((
                host,
                0,
                Skin {
                    slim: false,
                    key: "skin:wide".into(),
                    pixels: vec![255; 64 * 64 * 4].into(),
                },
            )),
            pos: DVec3::new(1_000_000.1, 62., -34.34),
            ..Default::default()
        });
        world.insert_resource(InfantryControlState::default());
        world.insert_resource(ClientWeaponCatalog::default());
        world
    }

    #[test]
    fn both_f5_modes_render_the_held_device_without_network_echo() {
        let mut world = world_with_body();
        world.resource_mut::<Body>().pose.operator.held = Some(Device::Tablet);
        for mode in [CameraMode::ThirdPersonFront, CameraMode::ThirdPersonBack] {
            world.insert_resource(mode);
            let mut out = vec![];
            extract(
                &world,
                &Sector0ClientWorldState::default(),
                23,
                false,
                &mut out,
            );
            assert_eq!(out.len(), 1);
            let actor = &out[0];
            assert_eq!(actor.weapon, "equip:uav_tablet");
            assert_eq!(actor.pos, world.resource::<Body>().pos.to_array());
            assert_eq!(actor.local.as_ref().unwrap().view, View::World);
        }
    }

    #[test]
    fn empty_hand_enters_the_bottom_right_of_the_level_view_and_relaxes_on_look_down() {
        let mut world = world_with_body();
        let state = Sector0ClientWorldState::default();
        for slim in [false, true] {
            for frame in 0..=24 {
                let phase = frame as f32 * std::f32::consts::TAU / 24.;
                let p = Pose {
                    moving: 1.,
                    phase,
                    ..Default::default()
                };
                world.resource_mut::<Body>().pose = p;
                let mut out = vec![];
                extract(&world, &state, 23, false, &mut out);
                let rear = (out[1].pos[2] - out[0].pos[2]) as f32;
                let bones = super::super::pose::unarmed(out[1].pose, slim);
                let wrist = bones[7].w_axis.truncate() + Vec3::new(0., -1.62, rear);
                let screen = wrist.truncate() / (-wrist.z * 35_f32.to_radians().tan());
                assert!(
                    wrist.z < -0.27
                        && (0.76..1.55).contains(&screen.x)
                        && (-1.25..-0.53).contains(&screen.y),
                    "phase={phase} wrist={wrist:?} screen={screen:?}"
                );
                assert!(bones[6].w_axis.distance(bones[7].w_axis) < 0.39);
                assert_eq!(&bones[8..], &super::super::pose::unarmed(p, slim)[8..]);
            }
        }
        let p = Pose {
            pitch: -1.49,
            ..Default::default()
        };
        world.resource_mut::<Body>().pose = p;
        let mut out = vec![];
        extract(&world, &state, 23, false, &mut out);
        assert_eq!(
            super::super::pose::unarmed(out[1].pose, false),
            super::super::pose::unarmed(p, false)
        );
    }

    #[test]
    fn free_wrist_uses_camera_time_between_network_updates_only_in_first_person() {
        let mut world = world_with_body();
        let state = Sector0ClientWorldState::default();
        let packet = Pose {
            phase: 6.03,
            moving: 0.9,
            sprint: 0.45,
            stamp: Some(super::super::movement::Stamp {
                from: 341,
                tick: 342,
                blend: 0.1,
                action: sector0_protocol::motion::IDLE,
                remote: None,
            }),
            ..Default::default()
        };
        world.resource_mut::<Body>().pose = packet;
        let mut hand = None;
        for phase in [0.2, 0.56, 0.92] {
            let mut input = world.resource_mut::<InfantryControlState>();
            input.sprint_blend_01 = 0.99;
            input.walk_bob_strength = 1.;
            input.walk_bob_phase = phase;
            let mut out = vec![];
            extract(&world, &state, 23, false, &mut out);
            assert_eq!(out[0].pose.phase, packet.phase);
            assert_eq!(out[0].pose.sprint, packet.sprint);
            let arm = out[1].pose;
            assert_eq!(arm.phase, phase);
            assert_eq!(arm.sprint, 0.99);
            assert_eq!(arm.moving, 1.);
            assert_ne!(arm.free_hand, hand);
            hand = arm.free_hand;
        }
        let mut out = vec![];
        extract(&world, &state, 23, true, &mut out);
        assert!(out[1].pose.free_hand.is_none());
        assert_eq!(out[1].pose.phase, packet.phase);
        assert_eq!(out[1].pose.sprint, packet.sprint);
        world.insert_resource(CameraMode::ThirdPersonFront);
        out.clear();
        extract(&world, &state, 23, false, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].pose.phase, packet.phase);
        assert_eq!(out[0].pose.sprint, packet.sprint);
    }

    #[test]
    fn sprint_swings_the_whole_forearm_into_view_without_stretching_or_moving_the_shadow() {
        let mut world = world_with_body();
        let state = Sector0ClientWorldState::default();
        for slim in [false, true] {
            let mut range = (f32::MAX, f32::MIN);
            for i in 0..=48 {
                let pose = Pose {
                    moving: 1.,
                    sprint: 1.,
                    phase: i as f32 * std::f32::consts::TAU / 48.,
                    ..Default::default()
                };
                world.resource_mut::<Body>().pose = pose;
                let mut out = vec![];
                extract(&world, &state, 23, false, &mut out);
                assert!(out[0].pose.free_hand.is_none());
                let rear = (out[1].pos[2] - out[0].pos[2]) as f32;
                let bones = super::super::pose::unarmed(out[1].pose, slim);
                let wrist = bones[7].w_axis.truncate() + Vec3::new(0., -1.62, rear);
                let screen = wrist.truncate() / (-wrist.z * 35_f32.to_radians().tan());
                assert!(
                    wrist.z < -0.40
                        && (0.50..1.35).contains(&screen.x)
                        && (-0.86..-0.31).contains(&screen.y),
                    "slim={slim} frame={i} wrist={wrist:?} screen={screen:?}"
                );
                range.0 = range.0.min(wrist.z);
                range.1 = range.1.max(wrist.z);
                for k in [5, 6] {
                    let len = bones[k].w_axis.distance(bones[k + 1].w_axis);
                    assert!(
                        (len - 0.375).abs() < 0.001,
                        "slim={slim} frame={i} length={len}"
                    );
                }
            }
            assert!(range.1 - range.0 > 0.045, "{range:?}");
        }
    }

    #[test]
    fn sprint_preserves_a_bent_elbow_and_a_visible_forearm_even_at_peak_extension() {
        let mut world = world_with_body();
        let state = Sector0ClientWorldState::default();
        for slim in [false, true] {
            for i in 0..=48 {
                let pose = Pose {
                    moving: 1.,
                    sprint: 1.,
                    phase: i as f32 * std::f32::consts::TAU / 48.,
                    ..Default::default()
                };
                world.resource_mut::<Body>().pose = pose;
                let mut out = vec![];
                extract(&world, &state, 23, false, &mut out);
                let eye = super::super::pose::unarmed(out[1].pose, slim);
                let shadow = super::super::pose::unarmed(out[0].pose, slim);
                let at = |i: usize| eye[i].w_axis.truncate();
                let reach = at(5).distance(at(7));
                assert!(
                    (0.55..0.725).contains(&reach),
                    "slim={slim} frame={i} reach={reach}"
                );
                let collar = at(5) - at(2);
                assert!(collar.z < -0.09 && collar.z > -0.174);
                assert!((collar.length() - if slim { 0.344 } else { 0.375 }).abs() < 0.001);
                assert_eq!(&eye[8..], &shadow[8..]);
                assert_eq!(&eye[..5], &shadow[..5]);
            }
        }
        let pose = Pose {
            moving: 1.,
            sprint: 1.,
            pitch: -1.32,
            ..Default::default()
        };
        world.resource_mut::<Body>().pose = pose;
        let mut out = vec![];
        extract(&world, &state, 23, false, &mut out);
        assert_eq!(
            super::super::pose::unarmed(out[1].pose, false),
            super::super::pose::unarmed(pose, false)
        );
    }

    #[test]
    fn prone_camera_keeps_the_leading_palm_in_view_without_moving_the_shadow() {
        let mut world = world_with_body();
        world.insert_resource(CameraMode::FirstPerson);
        world
            .resource_mut::<InfantryControlState>()
            .smooth_eye_offset_m = -1.20;
        let state = Sector0ClientWorldState::default();
        for slim in [false, true] {
            let mesh = super::super::avatar::visible_skin(slim, Some(true));
            for i in 0..=48 {
                let pose = Pose {
                    moving: if i == 0 { 0. } else { 1. },
                    phase: i as f32 * std::f32::consts::TAU / 48.,
                    prone: 1.,
                    ..Default::default()
                };
                world.resource_mut::<Body>().pose = pose;
                let mut out = vec![];
                extract(&world, &state, 23, false, &mut out);
                assert!(out[0].pose.free_hand.is_none());
                let rear = (out[1].pos[2] - out[0].pos[2]) as f32;
                let bones = super::super::pose::unarmed(out[1].pose, slim);
                let eye = Vec3::new(0., 0.42, -rear);
                for tip in [7, 10] {
                    let pull = if tip == 7 { 1. } else { -1. } * pose.moving * pose.phase.cos();
                    if pull > 0.02 {
                        continue;
                    }
                    // Straight ahead, 70-degree vertical FOV. A useful corner
                    // must be inside both axes with a margin, not just at z<0.
                    let has_palm = mesh.vertices.iter().filter(|v| v.bone_idx == tip).any(|v| {
                        let at = bones[tip as usize].transform_point3(v.pos.into()) - eye;
                        let half = -at.z * 35_f32.to_radians().tan();
                        half > 0.05 && at.x.abs() < half * 1.55 && at.y.abs() < half * 0.84
                    });
                    assert!(has_palm, "slim={slim} frame={i} tip={tip} rear={rear}");
                }
            }
        }
    }

    #[test]
    fn first_person_camera_clears_the_chest_during_stance_changes() {
        let mut world = world_with_body();
        let state = Sector0ClientWorldState::default();
        let mesh = super::super::avatar::visible_skin(false, Some(true));
        for i in 0..=32 {
            for sprint in [0., 1.] {
                let p = Pose {
                    moving: 1.,
                    phase: i as f32 * 0.41,
                    prone: i as f32 / 32.,
                    sprint,
                    ..Default::default()
                };
                world.resource_mut::<Body>().pose = p;
                let mut out = vec![];
                extract(&world, &state, 23, false, &mut out);
                let rear = (out[1].pos[2] - out[0].pos[2]) as f32;
                let bones = super::super::pose::unarmed(p, false);
                for v in mesh
                    .vertices
                    .iter()
                    .filter(|v| (2..=4).contains(&v.bone_idx))
                {
                    let at = bones[v.bone_idx as usize].transform_point3(v.pos.into());
                    assert!(
                        at.is_finite() && at.z + rear >= 0.05,
                        "p={i} sprint={sprint} z={}",
                        at.z + rear
                    );
                }
            }
        }
    }

    #[test]
    fn viewmodel_takes_over_only_the_arms_and_keeps_a_whole_shadow() {
        let mut world = world_with_body();
        world.insert_resource(CameraMode::FirstPerson);
        for overlay in [true, false] {
            let mut out = vec![];
            extract(
                &world,
                &Sector0ClientWorldState::default(),
                23,
                overlay,
                &mut out,
            );
            assert_eq!(out.len(), 2);
            let [shadow, body] = [&out[0], &out[1]];
            assert_eq!(shadow.local.as_ref().unwrap().view, View::Shadow);
            assert_eq!(
                body.local.as_ref().unwrap().view,
                View::First { arms: !overlay }
            );
            assert!(body.weapon.is_empty());
            assert_eq!(body.pose.free_hand.is_some(), !overlay);
            assert!(shadow.pose.free_hand.is_none());
            assert_ne!(body.skin.key, shadow.skin.key);
            assert_eq!(body.pos[1], shadow.pos[1]);
            assert!(body.pos[2] > shadow.pos[2]);
        }
        let mut out = vec![];
        extract(
            &world,
            &Sector0ClientWorldState::default(),
            24,
            false,
            &mut out,
        );
        assert!(out.is_empty());
    }

    #[test]
    fn active_gear_gesture_stows_carried_firearm_in_both_1p_and_f5() {
        let mut world = world_with_body();
        world.insert_resource(ClientWeaponCatalog::load_from_assets(
            &crate::vehicle::catalog::default_assets_root(),
        ));
        let mut clock = gear_gesture::Clock::default();
        let pack = ["", "", "backpack_assault_small"];
        clock.tick(Some(pack), false, true, 0.);
        let play = clock.tick(Some(pack), true, true, 0.016).unwrap();
        world.resource_mut::<Body>().pose.gear_gesture = Some(play);
        let state = equipped_state();
        world.resource_mut::<InfantryControlState>().displayed_weapon = state.local_weapon.clone();
        for mode in [CameraMode::FirstPerson, CameraMode::ThirdPersonBack] {
            world.insert_resource(mode);
            let mut out = vec![];
            extract(&world, &state, 23, false, &mut out);
            assert!(out.iter().all(|d| d.weapon.is_empty()));
            assert!(out.iter().all(|d| d.pose.gear_gesture.is_some()));
        }
    }

    #[test]
    fn presentation_clock_uses_full_draw_and_inspect_clips_in_third_person() {
        use crate::infantry::range_asset::{RangeClip, load_range10_weapon};
        use crate::render::geo_gbuffer::pose::solve_range10;

        let root = crate::vehicle::catalog::default_assets_root();
        let catalog = ClientWeaponCatalog::load_from_assets(&root);
        for id in ["ak12_2023", "s0_ember"] {
            let loaded = load_range10_weapon(&root, id).unwrap();
            let draw = loaded.motion.clip(RangeClip::Draw).duration_s;
            assert_eq!(weapon_draw_ready_s(&catalog, Some(id)), draw);
            assert_eq!(
                catalog.inspection_duration_s(id),
                Some(loaded.motion.clip(RangeClip::Inspect).duration_s)
            );
            // A nearly completed draw still has visible arm motion. Check the
            // rendered elbow at the old 0.02 cutoff, not just the input clocks.
            let elbow = |phase: f32| {
                let pose = Pose {
                    lower: (1.0 - phase).powi(3),
                    ..Default::default()
                };
                solve_range10(pose, false, &loaded.baked, &loaded.motion).body[6]
                    .w_axis
                    .truncate()
            };
            let cutoff = 1.0 - 0.02_f32.cbrt();
            assert!(elbow(cutoff - 0.0001).distance(elbow(cutoff + 0.0001)) < 0.002);
            assert!(elbow(0.9999).distance(elbow(1.0)) < 0.002);
        }
    }

    #[test]
    fn armed_and_unarmed_parkour_zero_rear_offset_and_draw_scales_by_draw_ready_s() {
        let mut world = world_with_body();
        world.insert_resource(CameraMode::FirstPerson);
        world.resource_mut::<Body>().pose.ledge = Some(Vec3::new(0.0, 1.0, -0.55));
        world.resource_mut::<Body>().pose.action = BODY_ACTION_MANTLE_1B;
        world.resource_mut::<Body>().pose.progress = 0.4;
        let state = equipped_state();
        world.resource_mut::<InfantryControlState>().displayed_weapon = state.local_weapon.clone();
        for owns_arms in [true, false] {
            let mut out = vec![];
            extract(&world, &state, 23, owns_arms, &mut out);
            assert_eq!(out.len(), 2);
            let rear = (out[1].pos[2] - out[0].pos[2]).abs();
            assert!(
                rear < 1e-6,
                "owns_arms={owns_arms} parkour must have rear == 0.0, got {rear}"
            );
        }

        // Arms, server gate and the draw timeline must agree down to the last frame.
        let catalog =
            ClientWeaponCatalog::load_from_assets(&crate::vehicle::catalog::default_assets_root());
        let default_ready = weapon_draw_ready_s(&catalog, None);
        assert!((default_ready - 0.70).abs() < 1e-5);
        let fast_ready = weapon_draw_ready_s(&catalog, Some("s0_cinder"));
        let slow_ready = weapon_draw_ready_s(&catalog, Some("s0_taiga"));
        assert!(
            (fast_ready - sector0_protocol::arsenal::draw_s("s0_cinder").unwrap()).abs() < 1e-4,
            "s0_cinder draw mismatch, got {fast_ready}"
        );
        assert!(
            (slow_ready - sector0_protocol::arsenal::draw_s("s0_taiga").unwrap()).abs() < 1e-4,
            "s0_taiga draw mismatch, got {slow_ready}"
        );
        assert!(fast_ready < slow_ready);
        // At the last frame of the fast draw the slower one is still raising.
        let lower =
            |elapsed: f32, duration: f32| (1.0 - elapsed / duration).clamp(0.0, 1.0).powi(3);
        let fast_lower = lower(fast_ready, fast_ready);
        let slow_lower = lower(fast_ready, slow_ready);
        assert_eq!(fast_lower, 0.0);
        assert!(slow_lower > 0.);
    }

    #[test]
    fn first_person_crouch_walk_pitch_sync_and_third_person_ads_lean_wiring() {
        use mcrs_minecraft_entity_render::{CULL_VALID, CullRecord, SkinImage};
        use mcrs_minecraft_entity_visual::Placement;
        use sector0_protocol::messages::PlayerGearSyncMsg;

        // 1. Crouch-walking in unarmed 1P must stay on the local predicted gait stream
        //    rather than reverting to the lagging server motion packet.
        let mut world = world_with_body();
        let state = Sector0ClientWorldState::default();
        let packet = Pose {
            phase: 5.10,
            moving: 0.40,
            sprint: 0.0,
            crouch: 1.0,
            stamp: Some(super::super::movement::Stamp {
                from: 100,
                tick: 101,
                blend: 0.25,
                action: sector0_protocol::motion::IDLE,
                remote: None,
            }),
            ..Default::default()
        };
        world.resource_mut::<Body>().pose = packet;
        {
            let mut input = world.resource_mut::<InfantryControlState>();
            input.walk_bob_phase = 1.75;
            input.walk_bob_strength = 0.85;
            input.sprint_blend_01 = 0.0;
        }
        let mut out = vec![];
        extract(&world, &state, 23, false, &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].pose.phase, packet.phase);
        assert_eq!(out[1].pose.phase, 1.75);
        assert_eq!(out[1].pose.moving, 0.85);

        // 2. Verify animate(): 1P pitch syncs directly (zero lag), F5 3P ADS tracks
        //    `inf.ads_progress_01` directly when armed, `lean_lat` tracks `eff_lean_01`
        //    (suppressed when prone), and `lean_01.abs() > 0.05` marks `weapon_busy`.
        let mut app = App::new();
        let mut arena = SlotArena::default();
        let slot = arena.allocate();
        arena.write_cull(
            slot,
            CullRecord {
                flags: CULL_VALID | EntityViews::WORLD.cull_flags(),
                ..Default::default()
            },
        );
        let mut world_state = equipped_state();
        world_state.player_gear.insert(
            57,
            PlayerGearSyncMsg {
                entity_id: 57,
                helmet_id: String::new(),
                helmet_dur_q: 0,
                vest_id: String::new(),
                vest_dur_q: 0,
                front_plate_id: String::new(),
                front_plate_dur_q: 0,
                back_plate_id: String::new(),
                back_plate_dur_q: 0,
                backpack_id: "backpack_assault_small".into(),
                gear_flags: 0,
                active_action_kind: 0,
                active_action_progress_q: 0,
                total_gear_kg_q: 0,
            },
        );
        let displayed_weapon = world_state.local_weapon.clone();
        app.insert_resource(arena)
            .init_resource::<Time>()
            .init_resource::<EntityAssets>()
            .insert_resource(world_state)
            .init_resource::<ClientWeaponCatalog>()
            .insert_resource(InfantryControlState {
                displayed_weapon,
                ..Default::default()
            })
            .init_resource::<GearUiState>()
            .insert_resource(CameraMode::FirstPerson)
            .init_resource::<Body>()
            .add_systems(PostUpdate, animate);
        let w = app.world_mut();
        w.spawn(JoinedGame {
            player_id: 57,
            dimensions: vec![],
        });
        w.spawn((Player, SyncedData::default()));
        let mut motion = EntityMotion::new(Placement::default(), Default::default());
        motion.current.pitch = 28.0;
        let skin = SkinImage::from_rgba(64, 64, vec![255; 64 * 64 * 4]).unwrap();
        w.spawn((
            LocalPlayerBody,
            motion,
            PlayerSkin(skin),
            PlayerModel::Wide,
            EntitySlot {
                slot,
                definition: 0,
            },
            EntityViews::WORLD,
        ));
        w.resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        app.update();
        let expected_pitch = -28.0_f32.to_radians();
        assert!(
            (app.world().resource::<Body>().pose.pitch - expected_pitch).abs() < 1e-5,
            "1P pitch must sync directly without lag"
        );

        // Switch to F5 ThirdPersonBack with Q/E lean ONLY (ads_progress_01 == 0) + backpack open
        // to prove `lean_01.abs() > 0.05` independently marks `weapon_busy` and blocks gear gestures.
        app.world_mut()
            .insert_resource(CameraMode::ThirdPersonBack);
        {
            let mut inf = app.world_mut().resource_mut::<InfantryControlState>();
            inf.ads_progress_01 = 0.0;
            inf.viewmodel_pose.ads_t = 0.0;
            inf.lean_01 = 0.85;
            inf.eff_lean_01 = 0.72;
        }
        app.world_mut()
            .resource_mut::<GearUiState>()
            .active_panel = crate::tactical::gear_ui::GearPanelKind::Backpack;
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        app.update();
        {
            let body = app.world().resource::<Body>();
            assert!((body.pose.lean_lat - 0.72).abs() < 1e-5);
            assert!(
                body.pose.gear_gesture.is_none(),
                "Q/E lean must independently mark weapon_busy and prevent gear gestures in F5"
            );
        }

        // Now verify F5 3P ADS tracks `inf.ads_progress_01` directly even when `viewmodel_pose.ads_t == 0.0`.
        app.world_mut()
            .resource_mut::<InfantryControlState>()
            .ads_progress_01 = 0.82;
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        app.update();
        assert!((app.world().resource::<Body>().pose.ads - 0.82).abs() < 1e-5);

        // Going prone suppresses lean_lat smoothly toward 0.0.
        app.world_mut()
            .resource_mut::<InfantryControlState>()
            .stance = PlayerStance::Prone;
        for frame in 0..90 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(16));
            app.update();
            if frame == 0 {
                let body = app.world().resource::<Body>();
                assert!(body.pose.prone > 0.0 && body.pose.prone < 1.0);
                assert_eq!(body.first_person_prone(), Some(body.pose.prone));
            }
        }
        assert!(
            app.world().resource::<Body>().pose.lean_lat.abs() < 0.01,
            "prone stance must suppress local lean_lat, got {}",
            app.world().resource::<Body>().pose.lean_lat
        );
    }
}
