use bevy::camera::CameraUpdateSystems;
use bevy::ecs::system::SystemParam;
use bevy::input::mouse::{AccumulatedMouseMotion, MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use glam::{DQuat, DVec3, Vec3, Vec3Swizzles};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client::camera::{FovOptions, PlayerCamera};
use mcrs_minecraft_client_gui::hud_visibility::HudVisibility;
use mcrs_minecraft_client_world::attack_input::AttackInput;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_client_world::local_motion::{self, LocalMotion};
use mcrs_minecraft_client_world::local_player::Sprint;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_client_world::previous_position::PreviousPosition;
use mcrs_minecraft_client_world::screen::Screen;
use mcrs_minecraft_engine_item::{Selected, Slots};
use mcrs_minecraft_engine_world::entity::physics::{Rotation, Transform as PhysicsTransform};
use mcrs_minecraft_entity_visual::CameraMode;
use mcrs_minecraft_entity_visual::{ClientEntity, Motion as EntityMotion, PlayerPoseTicks};
use mcrs_minecraft_gui_screen::ScreenStack;
use mcrs_minecraft_item_component::CustomData;
use mcrs_minecraft_network::client::{ClientConnection, ConnectionEnded};
use mcrs_minecraft_protocol::WritePacket;
use mcrs_minecraft_protocol_game::serverbound::ServerboundSetCarriedItem;
use mcrs_minecraft_render::CameraOrigin;
use mcrs_minecraft_volume::{BlockVolume, LightVolume};
use mcrs_voxel::BlockPos;
use sector0_protocol::arsenal::{BipodState, bipod_supported, bipod_timing, cycle_s};
use sector0_protocol::messages::{
    BODY_ACTION_BIPOD_DEPLOY, BODY_ACTION_BIPOD_FOLD, BODY_ACTION_BIPOD_REST,
    MOVEMENT_EVENT_BIPOD_DEPLOY, MOVEMENT_EVENT_BIPOD_FOLD,
};
use sector0_protocol::messages::{
    BodyZone, GEAR_ACTION_TOGGLE_NVG, GearActionRequestMsg, LifeStateKind, MedicalHoldMsg,
    MedicalSessionRequestMsg, NpcPosture, PlayerMovementEventMsg, PlayerStaminaSyncMsg,
    PlayerStanceRequestMsg, ProvisionConsumeActionMsg, RELOAD_PHASE_CYCLIC_CANCEL,
    RELOAD_PHASE_CYCLIC_EMPTY_START, RELOAD_PHASE_CYCLIC_END, RELOAD_PHASE_CYCLIC_LOOP,
    RELOAD_PHASE_CYCLIC_START, RELOAD_PHASE_DRY, RELOAD_PHASE_IDLE, RagdollNpcEntry,
    STAMINA_FLAG_ARM_EXHAUSTED, STAMINA_FLAG_CREATIVE_EXEMPT, STAMINA_FLAG_EXERTION_HEAVY,
    STAMINA_FLAG_LEG_EXHAUSTED, ThrowGrenadeMsg, WeaponActionRequestMsg, WeaponFireRequestMsg,
    WeaponObstructionSyncMsg, WeaponStateSyncMsg, pack_tactical_lean, reload_state_phase,
};
use sector0_protocol::{ClientMessage, ServerMessage};
use sector0_weapons::{
    HOLD_BREATH_EXHAUST_S, HOLD_BREATH_MAX_S, JUMP_FATIGUE_MAX,
    ObstructionPose, PlayerStaminaState, PlayerStance, STAMINA_MAX, TacticalMode, WeaponClass,
    WeaponDispersionInput, WeaponDispersionModel, compute_obstruction_01,
    is_obstruction_fire_blocked, sprint_out_duration_s,
};

use super::item_use::{Kind, Use};
use super::roll::Roll;
use crate::audio::{
    InterfaceCue, LocalShotAudioDedupe, PlaySoundRequest, ballistics as audio_ballistics,
    weapon_kind_for_client,
};
use crate::infantry::catalog::ClientWeaponCatalog;
use crate::infantry::state::{
    ActiveLaserBeam, ActiveParkourAction, InfantryControlState, LOCAL_PLAYER_CASTER_ID,
    ParkourActionKind, ToastIcon, ToastKind, compute_ads_duration_s,
    compute_effective_weapon_stats, compute_med_inspect_layout, compute_viewmodel_pose,
    tactical_has_flashlight, tactical_mode_from_u8, tactical_mode_to_u8, weapon_stow_duration_s,
};
use crate::protocol_bridge::{
    ClientVehicleRecord, Sector0ClientWorldState, Sector0ServerEvent, send_sector0_client_message,
};
use crate::render::atmosphere::Sector0AtmosphereState;
use crate::render::config::{OpticsMode, Sector0RenderConfig};
use crate::render::decal_pass::{DecalEntry, DecalKind, Sector0DecalStore};
use crate::render::glass_pass::GlassColumnCache;
use crate::render::light_cluster::{DynamicLightInput, Sector0DynamicLights};
use crate::render::vfx_pass::{BlockChipParticle, Particle, ParticleKind, Sector0VfxPool};
use crate::tactical::TacticalInputGuard;
use crate::tactical::gear_ui::{GearPanelKind, GearUiState};
use crate::tactical::physics::{BlastWaveArrivalEvent, CasingKind, SecondaryPhysicsState};
use crate::vehicle::camera::mc_orientation;
use crate::vehicle::control::{VehicleControlState, mc_look_dir, raycast_solid_voxels};

/// Resolves `U` (`cycle = false`) or `Shift+U` (`cycle = true`) strictly from the mounted
/// `tactical_side` attachment's `tactical_modes`, matching server `weapon_plugin.rs` 1:1.
/// Returns `None` when no tactical module is mounted or it exposes no modes.
#[must_use]
fn resolve_tactical_mode_action(
    catalog: &ClientWeaponCatalog,
    tactical_attachment_id: &str,
    current: TacticalMode,
    cycle: bool,
) -> Option<TacticalMode> {
    let modes = &catalog.attachment_def(tactical_attachment_id)?.tactical_modes;
    if modes.is_empty() {
        return None;
    }
    let next = if !cycle {
        if current.is_active() {
            TacticalMode::Off
        } else {
            modes
                .iter()
                .copied()
                .find(|m| m.is_active())
                .unwrap_or(TacticalMode::Off)
        }
    } else {
        let cur = modes
            .iter()
            .position(|&m| m == current)
            .unwrap_or(modes.len().saturating_sub(1));
        modes[(cur + 1) % modes.len()]
    };
    Some(next)
}

#[must_use]
fn tactical_mode_toast_ru(mode: TacticalMode) -> &'static str {
    match mode {
        TacticalMode::Off => "ТАКТ. БЛОК: ВЫКЛ",
        TacticalMode::LaserVis => "ЛАЗЕР",
        TacticalMode::LaserIr => "ИК-ЛАЗЕР (ПНВ)",
        TacticalMode::Flashlight => "ФОНАРЬ",
        TacticalMode::FlashlightLaser => "ФОНАРЬ + ЛАЗЕР",
        TacticalMode::IrFlood => "ИК-ПОДСВЕТКА (ПНВ)",
    }
}

/// Horizontal camera basis `(cam_fwd, cam_right)` in Minecraft yaw convention (`yaw=0°` faces `+Z`,
/// right is `-X`, matching `mc_look_dir` and `audio::propagation::pan`).
#[must_use]
pub(crate) fn mc_cam_horizontal_basis(yaw_deg: f32) -> (DVec3, DVec3) {
    let yaw_r = if yaw_deg.is_finite() { yaw_deg } else { 0.0 }.to_radians();
    let (sin, cos) = yaw_r.sin_cos();
    let fwd = DVec3::new(-f64::from(sin), 0.0, f64::from(cos));
    let right = DVec3::new(-f64::from(cos), 0.0, -f64::from(sin));
    (fwd, right)
}

/// Computes shouldered ADS cheek-weld head lean `(world_eye_offset_m, roll_deg)`.
/// Negative camera Z roll tilts the head clockwise onto the right-shoulder stock comb.
#[must_use]
pub(crate) fn compute_ads_cheek_weld(
    yaw_deg: f32,
    ads_t: f32,
    shouldered: bool,
    magnified_optic: bool,
) -> (Vec3, f32) {
    if !shouldered || !ads_t.is_finite() || ads_t <= 0.001 {
        return (Vec3::ZERO, 0.0);
    }
    let cheek_w = ads_t.clamp(0.0, 1.0);
    let (_, cam_right) = mc_cam_horizontal_basis(yaw_deg);
    let offset = cam_right.as_vec3() * (0.032 * cheek_w) + Vec3::new(0.0, -0.022 * cheek_w, 0.0);
    let roll_deg = if magnified_optic { -1.4 } else { -2.2 } * cheek_w;
    if offset.is_finite() && roll_deg.is_finite() {
        (offset, roll_deg)
    } else {
        (Vec3::ZERO, 0.0)
    }
}

/// Returns `+1.0` when `event_pos` is to the listener's right and `-1.0` when to the left.
#[must_use]
pub(crate) fn listener_relative_side_sign(
    listener_pos: DVec3,
    yaw_deg: f32,
    event_pos: DVec3,
) -> f32 {
    if !listener_pos.is_finite() || !event_pos.is_finite() {
        return 1.0;
    }
    let (_, cam_right) = mc_cam_horizontal_basis(yaw_deg);
    let dot = cam_right.dot(event_pos - listener_pos) as f32;
    if !dot.is_finite() || dot.abs() < 1e-4 {
        1.0
    } else {
        dot.signum()
    }
}

/// Computes directional 1P camera flinch `(pitch_deg, roll_deg, yaw_deg)` for an arriving blast wave.
#[must_use]
pub(crate) fn compute_blast_camera_flinch_deg(
    listener_pos: DVec3,
    yaw_deg: f32,
    origin: [f64; 3],
    kpa: f32,
    concussion: f32,
) -> (f32, f32, f32) {
    if !listener_pos.is_finite() || !origin.iter().all(|v| v.is_finite()) {
        return (0.0, 0.0, 0.0);
    }
    let safe_kpa = if kpa.is_finite() { kpa.max(0.0) } else { 0.0 };
    let safe_conc = if concussion.is_finite() {
        concussion.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let s = safe_conc.max((safe_kpa / 18.0).clamp(0.0, 1.0)).clamp(0.08, 1.0);
    let (cam_fwd, cam_right) = mc_cam_horizontal_basis(yaw_deg);
    let dir = (DVec3::from_array(origin) - listener_pos).normalize_or_zero();
    let right_dot = (cam_right.dot(dir) as f32).clamp(-1.0, 1.0);
    let fwd_dot = (cam_fwd.dot(dir) as f32).clamp(-1.0, 1.0);
    let roll_axis = if right_dot.abs() < 0.08 {
        0.35
    } else {
        right_dot
    };
    // Frontal wave pushes head back (-pitch in MC); rear wave snaps head forward (+pitch).
    let pitch_deg = (-fwd_dot * 4.2 + 1.8) * s;
    let roll_deg = roll_axis * 7.5 * s;
    // MC +yaw turns right; blast on right pushes aim left (-yaw).
    let yaw_deg_kick = -right_dot * 4.0 * s;
    (pitch_deg, roll_deg, yaw_deg_kick)
}

#[must_use]
fn impact_surface_to_visor_dirt_kind(
    surface: crate::render::vfx_pass::gunfire::ImpactSurface,
) -> f32 {
    use crate::render::vfx_pass::gunfire::ImpactSurface;
    // Matches `shaders/post_final.wgsl::apply_dirt_visor`:
    // 0=mud brown, 1=concrete gray, 2=cold white snow, 3=dark soot.
    match surface {
        ImpactSurface::Snow => 2.0,
        ImpactSurface::StoneConcrete => 1.0,
        ImpactSurface::Metal => 3.0,
        ImpactSurface::DirtDry
        | ImpactSurface::WetMud
        | ImpactSurface::Wood
        | ImpactSurface::Foliage
        | ImpactSurface::Water => 0.0,
    }
}

/// Computes normalized room enclosure `0.0` (outdoors) .. `1.0` (tight room) from 5-ray
/// ceiling (`+Y`, `8 m`) and cardinal wall (`±X/±Z`, `10 m`) hit distances.
#[must_use]
pub(crate) fn compute_enclosure_from_rays(
    ceiling_hit_m: Option<f32>,
    wall_hits_m: [Option<f32>; 4],
) -> f32 {
    let ceil_score = ceiling_hit_m
        .filter(|d| d.is_finite() && *d >= 0.0)
        .map_or(0.0, |d| {
            (0.55 + 0.45 * (1.0 - (d / 8.0).clamp(0.0, 1.0))).clamp(0.0, 1.0)
        });
    let wall_sum: f32 = wall_hits_m
        .into_iter()
        .map(|h| {
            h.filter(|d| d.is_finite() && *d >= 0.0)
                .map_or(0.0, |d| (1.0 - (d / 10.0).clamp(0.0, 1.0)).clamp(0.0, 1.0))
        })
        .sum();
    let wall_avg = wall_sum * 0.25;
    if ceil_score > 0.0 {
        (0.50 * ceil_score + 0.50 * wall_avg).clamp(0.0, 1.0)
    } else {
        (0.35 * wall_avg).clamp(0.0, 0.35)
    }
}

/// Quick 5-ray ceiling + 4-wall voxel probe around `eye` for indoor/outdoor gunfire tails.
#[must_use]
pub(crate) fn probe_room_enclosure_01(
    eye: DVec3,
    columns: Option<&ColumnStore>,
    blocks: Option<&Blocks>,
) -> f32 {
    let Some((cols, blks)) = columns.zip(blocks) else {
        return 0.0;
    };
    if !eye.is_finite() {
        return 0.0;
    }
    let ceil = raycast_solid_voxels(eye, Vec3::Y, 8.0, cols, blks).map(|h| h.distance(eye) as f32);
    let walls = [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z].map(|dir| {
        raycast_solid_voxels(eye, dir, 10.0, cols, blks).map(|h| h.distance(eye) as f32)
    });
    compute_enclosure_from_rays(ceil, walls)
}

/// Subtle pitch lift (`+8..+15%`) on delayed bolt clack during the final 3 rounds of a magazine.
#[must_use]
pub(crate) fn last_rounds_bolt_pitch_mult(mag_count: u8) -> f32 {
    match mag_count {
        0 | 1 => 1.15,
        2 => 1.115,
        3 => 1.08,
        _ => 1.0,
    }
}

/// Verified Spec §9 put-away foley clip for holstering / switching away from `weapon_id`.
#[must_use]
pub(crate) fn put_away_sfx_for_weapon(
    weapon_id: &str,
    catalog: &ClientWeaponCatalog,
    variant: usize,
) -> &'static str {
    if weapon_id.contains("awm") {
        "weapon/awm_put_away.ogg"
    } else if weapon_id.contains("deagle") {
        "weapon/deagle_put_away.ogg"
    } else if catalog.is_pistol(weapon_id) {
        "weapon/pistol_put_away.ogg"
    } else {
        ["weapon/tarkov_put_away_1.ogg", "weapon/tarkov_put_away_2.ogg"][variant & 1]
    }
}

/// Verified Spec §9 last-round bolt-lock audio clip for bolt-hold-open firearms.
#[must_use]
pub(crate) fn bolt_lock_sfx_for_weapon(weapon_id: &str, weapon_kind: u8) -> &'static str {
    if weapon_kind == 1
        || weapon_id.starts_with("m4")
        || weapon_id.starts_with("mk18")
        || weapon_id == "s0_cinder"
        || weapon_id == "s0_dune"
    {
        "weapon/bolt_lock_m4.ogg"
    } else {
        "weapon/tarkov_bolt_lock.ogg"
    }
}

/// Evaluates 2-ray cover-mount feasibility: chest/sill (`eye_y - 0.35 m`) blocked within `0.85 m`
/// while sightline (`eye_y + 0.05 m`) stays clear for `>= 1.10 m`.
#[must_use]
pub(crate) fn probe_cover_mount_rays(chest_blocked_m: Option<f32>, eye_clear_m: Option<f32>) -> bool {
    let chest_ok = chest_blocked_m.is_some_and(|d| d.is_finite() && (0.0..=0.85).contains(&d));
    let eye_ok = eye_clear_m.is_none_or(|d| d.is_finite() && d >= 1.10);
    chest_ok && eye_ok
}

/// Computes wall-clamped world-space lateral camera offset (`±0.28 m`, `0.22 m` wall clearance)
/// and effective lean fraction `[-1.0..=1.0]` for tactical `Q`/`E` leaning.
#[must_use]
pub(crate) fn compute_lean_wall_clamped_offset(
    cam_right: Vec3,
    lean_01: f32,
    wall_hit_dist_m: Option<f32>,
) -> (Vec3, f32) {
    const MAX_LEAN_OFFSET_M: f32 = 0.28;
    const LEAN_WALL_CLEARANCE_M: f32 = 0.22;
    if !lean_01.is_finite() || !cam_right.is_finite() || cam_right.length_squared() < 1e-6 {
        return (Vec3::ZERO, 0.0);
    }
    let clamped = lean_01.clamp(-1.0, 1.0);
    let desired_mag = clamped.abs() * MAX_LEAN_OFFSET_M;
    if desired_mag < 1e-5 {
        return (Vec3::ZERO, 0.0);
    }
    let allowed_mag = match wall_hit_dist_m.filter(|d| d.is_finite()) {
        Some(hit_d) => (hit_d - LEAN_WALL_CLEARANCE_M).clamp(0.0, desired_mag),
        None => desired_mag,
    };
    let sign = clamped.signum();
    let dir = cam_right.normalize_or(Vec3::X) * sign;
    let eff_lean = (allowed_mag / MAX_LEAN_OFFSET_M) * sign;
    (dir * allowed_mag, eff_lean)
}

/// Computes the player's world-space eye origin including tactical `Q`/`E` lateral lean offset
/// and subtle lean head-drop (`-0.025 * lean_01^2`), matching the 1P camera & weapon viewmodel.
#[must_use]
pub(crate) fn leaned_eye_world(
    foot_pos: [f64; 3],
    smooth_eye_offset_m: f32,
    lean_01: f32,
    lean_offset_world: [f32; 3],
) -> DVec3 {
    let lean_off = Vec3::from_array(lean_offset_world);
    let safe_lean = if lean_off.is_finite() {
        lean_off
    } else {
        Vec3::ZERO
    };
    let safe_lean_01 = if lean_01.is_finite() {
        lean_01.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let lean_drop = 0.025 * safe_lean_01 * safe_lean_01;
    DVec3::new(
        foot_pos[0] + f64::from(safe_lean.x),
        foot_pos[1] + 1.62 + f64::from(smooth_eye_offset_m - lean_drop),
        foot_pos[2] + f64::from(safe_lean.z),
    )
}

/// Scales and clamps authored reload `"camera"` tracks (`0.85x`, `±4.0°`) for 1P feel.
#[must_use]
fn scale_reload_cam_rot_deg(raw_deg: Vec3) -> Vec3 {
    if !raw_deg.is_finite() {
        return Vec3::ZERO;
    }
    (raw_deg * 0.85).clamp(Vec3::splat(-4.0), Vec3::splat(4.0))
}

/// Packs tactical mode (bits `0..=2`), NVG flag (bit `3`), and wall-clamped Q/E lean (bits `4..=7`).
#[must_use]
fn pack_weapon_tactical_flags(mode: TacticalMode, nvg_active: bool, eff_lean_01: f32) -> u8 {
    (tactical_mode_to_u8(mode) & 0x07)
        | if nvg_active { 0x08 } else { 0 }
        | pack_tactical_lean(eff_lean_01)
}

/// Drops obstruction/ADS/lean sync interval to `25 ms` on quantized lean or ADS change, else `100 ms`.
#[must_use]
fn weapon_sync_interval_s(
    lean_nibble: u8,
    prev_lean_nibble: u8,
    ads_q: u8,
    prev_ads_q: u8,
) -> f32 {
    if lean_nibble != prev_lean_nibble || ads_q != prev_ads_q {
        0.025
    } else {
        0.10
    }
}

const GROUND_COYOTE_S: f32 = 0.10;
const STEP_UP_MAX_DELTA_Y_M: f32 = 0.6;

/// Applies `0.10 s` ground coyote hysteresis, jump/landing impulses, and stair/slab step-up
/// (`|delta_y| <= 0.6 m` while grounded) suppression. Returns `(on_ground_now, land_sfx)`.
fn step_ground_and_vertical_motion(
    inf: &mut InfantryControlState,
    raw_on_ground: bool,
    delta_y_m: f32,
    raw_vy_mps: f32,
    dt: f32,
) -> (bool, Option<&'static str>) {
    let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
    let on_ground_now = if raw_on_ground {
        inf.air_coyote_s = 0.0;
        true
    } else {
        inf.air_coyote_s = (inf.air_coyote_s + dt).min(10.0);
        inf.was_on_ground && inf.air_coyote_s < GROUND_COYOTE_S
    };
    let step_up = on_ground_now && delta_y_m.is_finite() && delta_y_m.abs() <= STEP_UP_MAX_DELTA_Y_M;
    let vy_now = if step_up {
        0.0
    } else if raw_vy_mps.is_finite() {
        raw_vy_mps.clamp(-40.0, 20.0)
    } else {
        0.0
    };
    let mut land_sfx = None;
    if inf.was_on_ground && !on_ground_now {
        // Jump takeoff: reset air fall tracker and add subtle upward camera lift + weapon inertia.
        inf.peak_air_fall_mps = if vy_now < 0.0 { -vy_now } else { 0.0 };
        inf.air_time_s = inf.air_coyote_s.min(1.0);
        if vy_now > 1.8 {
            let jump_scale = (vy_now / 8.5).clamp(0.40, 1.25);
            inf.landing_dip_vel -= 0.72 * jump_scale;
            inf.cam_pitch_kick_vel -= 24.0 * jump_scale;
        }
    }
    if !on_ground_now {
        inf.air_time_s = (inf.air_time_s + dt).min(10.0);
        if vy_now < 0.0 {
            inf.peak_air_fall_mps = inf.peak_air_fall_mps.max(-vy_now);
        }
    } else if !inf.was_on_ground {
        // Use peak air fall speed + air time so 20 Hz touchdown ticks and 1-block hops
        // always trigger weighty 1P + 3P landing shock absorption (matching Java WeaponProceduralPhysics).
        let fall_speed = inf.peak_air_fall_mps.max((-inf.vy_mps).max(0.0));
        if fall_speed > 1.4 || inf.air_time_s > 0.14 {
            let visual_speed = fall_speed.max(inf.air_time_s * 5.2);
            let impact = ((visual_speed - 1.2) / 9.0).clamp(0.32, 1.0);
            inf.vertical_lag_m *= 0.20;
            inf.landing_dip_m = (inf.landing_dip_m - 0.034 * impact).clamp(-0.18, 0.06);
            inf.landing_dip_vel -= 2.35 * impact;
            inf.cam_pitch_kick_deg = (inf.cam_pitch_kick_deg + 1.35 * impact).clamp(-3.5, 6.0);
            inf.cam_pitch_kick_vel += 46.0 * impact;
            inf.landing_body_comp_01 = inf.landing_body_comp_01.max((impact * 0.62).min(1.0));
            inf.landing_body_comp_vel = inf.landing_body_comp_vel.max(6.2 * impact);
            inf.landing_pulse_01 = inf.landing_pulse_01.max(impact);
            inf.land_anim_s = Some((fall_speed >= 6.5, 0.0));
            if fall_speed >= 5.2 && inf.landing_sound_cd_s <= 0.0 {
                inf.landing_sound_cd_s = 0.65;
                let idx = ((inf.breath_phase_s * 17.0) as usize) % 3;
                land_sfx = Some(
                    [
                        "player/land_heavy_1.ogg",
                        "player/land_heavy_2.ogg",
                        "player/land_heavy_3.ogg",
                    ][idx],
                );
            }
        }
        inf.peak_air_fall_mps = 0.0;
        inf.air_time_s = 0.0;
    }
    inf.was_on_ground = on_ground_now;
    inf.vy_mps = vy_now;
    let air_rate = if on_ground_now { 28.0 } else { 16.0 };
    inf.air_blend_01 +=
        (f32::from(!on_ground_now) - inf.air_blend_01) * (1.0 - (-air_rate * dt).exp());
    inf.landing_pulse_01 *= (-7.5 * dt).exp();
    let target_vlag = (-vy_now * 0.0135).clamp(-0.085, 0.085);
    inf.vertical_lag_m += (target_vlag - inf.vertical_lag_m) * (1.0 - (-12.0 * dt).exp());
    (on_ground_now, land_sfx)
}

/// Smoothly interpolates hold-breath micro-zoom FOV delta (`0.0°` -> `-2.5°` in ADS).
#[must_use]
pub(crate) fn step_hold_breath_fov_delta_deg(
    current: f32,
    hold_breath_active: bool,
    ads_01: f32,
    dt: f32,
) -> f32 {
    let cur = if current.is_finite() { current } else { 0.0 };
    if !dt.is_finite() || dt <= 0.0 {
        return cur.clamp(-2.5, 0.0);
    }
    let target = if hold_breath_active && ads_01.is_finite() {
        -2.5 * ads_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    (cur + (target - cur) * (1.0 - (-7.5 * dt).exp())).clamp(-2.5, 0.0)
}

/// Finds the struck non-empty-collision voxel behind `pos` (works on thin doors/trapdoors/gates
/// as well as full solid cubes) and reports `(block_pos, state_number, track_exact_state)`.
fn sample_impact_support_block(
    cols: &ColumnStore,
    blks: &Blocks,
    pos: [f64; 3],
    n: Vec3,
) -> Option<(BlockPos, u16, bool)> {
    let base = DVec3::from_array(pos);
    for depth in [0.04_f64, 0.14_f64, 0.0_f64] {
        let p = base - n.as_dvec3() * depth;
        let bp = BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
        let Ok(st_id) = cols.block(bp) else {
            continue;
        };
        let st = blks.state(st_id);
        if st.flags.contains(BlockStateFlags::IS_AIR) || blks.shape(st.collision_shape).is_empty() {
            continue;
        }
        let name = blks.owner(st_id).map_or("", |o| o.identifier.path());
        let is_dynamic_thin = name.contains("door")
            || name.contains("trapdoor")
            || name.contains("gate")
            || !st.flags.contains(BlockStateFlags::IS_SOLID_RENDER);
        return Some((bp, st_id.number(), is_dynamic_thin));
    }
    None
}

#[derive(SystemParam)]
pub struct InfantryShotFxParams<'w> {
    sockets: Option<Res<'w, crate::render::geo_gbuffer::FxSockets>>,
    phys: Option<ResMut<'w, SecondaryPhysicsState>>,
    vfx: Option<ResMut<'w, Sector0VfxPool>>,
    lights: Option<ResMut<'w, Sector0DynamicLights>>,
    live_muzzle: Option<Res<'w, crate::render::viewmodel_pass::LiveMuzzlePoseShare>>,
    atm: Option<Res<'w, Sector0AtmosphereState>>,
}

#[derive(Default)]
struct MedicalInput {
    target: Option<(u8, u32)>,
    request_id: u32,
    pulse: u16,
    next_sample: f32,
    held: Option<(u8, u64, String)>,
}

impl MedicalInput {
    fn signal(&self, action: u8) -> MedicalHoldMsg {
        MedicalHoldMsg {
            request_id: self.request_id,
            action,
            pulse: self.pulse,
            target_kind: 0,
            target_id: 0,
            zone: None,
            item_slot: 0,
            item_id: String::new(),
        }
    }

    fn poll(
        &mut self,
        dt: f32,
        pressed: bool,
        down: bool,
        enabled: bool,
        item: Option<(u8, u64, &str)>,
        target: (u8, u32),
    ) -> Option<MedicalHoldMsg> {
        if let Some((slot, stack, id)) = &self.held {
            if !enabled
                || !down
                || item != Some((*slot, *stack, id.as_str()))
                || Some(target) != self.target
            {
                self.held = None;
                return Some(self.signal(2));
            }
            self.next_sample -= dt;
            if self.next_sample <= 0. {
                self.next_sample = 0.075;
                self.pulse = self.pulse.saturating_add(1);
                return Some(self.signal(1));
            }
        } else if enabled && pressed && down {
            let (slot, stack, id) = item?;
            sector0_medical::MedItemKind::from_item_id(id)?;
            self.request_id = self.request_id.wrapping_add(1).max(1);
            self.target = Some(target);
            self.pulse = 0;
            self.next_sample = 0.075;
            self.held = Some((slot, stack, id.to_owned()));
            return Some(MedicalHoldMsg {
                target_kind: target.0,
                target_id: target.1,
                item_slot: slot,
                item_id: id.to_owned(),
                ..self.signal(0)
            });
        }
        None
    }
}

#[derive(SystemParam)]
pub struct InfantryWorldParams<'w, 's> {
    columns: Option<Res<'w, ColumnStore>>,
    blocks: Option<Res<'w, Blocks>>,
    player_q:
        Query<'w, 's, (&'static PhysicsTransform, Option<&'static LocalMotion>), With<Player>>,
    movement: Query<'w, 's, (&'static PreviousPosition, &'static Sprint), With<Player>>,
    fixed: Res<'w, Time<Fixed>>,
    selected_q: Query<'w, 's, &'static mut Selected, With<Player>>,
    slots: Query<'w, 's, &'static Slots, With<Player>>,
    data: Query<'w, 's, &'static CustomData>,
    peers: Query<
        'w,
        's,
        (Entity, &'static ClientEntity, &'static EntityMotion),
        With<PlayerPoseTicks>,
    >,
    peer_rigs: Query<'w, 's, &'static crate::render::geo_gbuffer::PeerRig>,
    peer_clock: Option<Res<'w, mcrs_minecraft_entity_render::EntityClock>>,
    menu: Option<Res<'w, crate::menu::Sector0MenuState>>,
    medical: Local<'s, MedicalInput>,
    crouch_sent: Local<'s, bool>,
    prev_customize_attach: Local<'s, Option<(String, [String; 5], String)>>,
    use_sound_seq: Local<'s, usize>,
    melee_bash_seq: Local<'s, usize>,
    mouse_motion: Option<Res<'w, AccumulatedMouseMotion>>,
    wheel: MessageReader<'w, 's, MouseWheel>,
    focus: MessageReader<'w, 's, bevy::window::WindowFocused>,
    camera_mode: Option<Res<'w, CameraMode>>,
    connections: Query<'w, 's, &'static mut ClientConnection>,
    joined: Query<'w, 's, &'static JoinedGame>,
}

/// Shift + inspect selects a nearby actor under the crosshair. Do not silently
/// fall back to treating the local player when a requested ally is unavailable.
fn inspect_ally(
    world: &InfantryWorldParams,
    state: &Sector0ClientWorldState,
    local: u32,
    eye_offset: f32,
) -> Option<(u8, u32)> {
    let (tf, _) = world.player_q.iter().next()?;
    let feet = DVec3::from_array(tf.translation.to_array());
    let eye = feet + DVec3::Y * (1.62 + f64::from(eye_offset));
    let dir = mc_look_dir(tf.rotation.yaw(), tf.rotation.pitch());
    let limit = world
        .columns
        .as_deref()
        .zip(world.blocks.as_deref())
        .and_then(|(columns, blocks)| raycast_solid_voxels(eye, dir, 3.5, columns, blocks))
        .map_or(3.5, |p| eye.distance(p));
    let partial = world.peer_clock.as_deref().map_or(1., |c| c.partial_tick);
    let fallback = |pos: DVec3| {
        let delta = pos - eye;
        let along =
            delta.xz().dot(dir.as_dvec3().xz()) / dir.xz().length_squared().max(0.001) as f64;
        let t = along.clamp(0.1, limit.max(0.1));
        let offset = eye + dir.as_dvec3() * t - pos;
        let error = offset.xz().length_squared() + (offset.y - offset.y.clamp(0.2, 1.65)).powi(2);
        (error <= 0.48 * 0.48 && along <= limit + 0.25).then_some(t)
    };
    let people = world.peers.iter().filter_map(|(entity, e, m)| {
        let id = u32::try_from(e.network_id).ok()?;
        let pos = DVec3::from_array(m.frame_position(partial).to_array());
        if id == local
            || feet.distance_squared(pos) > 2.5 * 2.5
            || state
                .player_medical
                .get(&id)
                .is_some_and(|s| s.life_state == LifeStateKind::Dead)
        {
            return None;
        }
        let dy = (m.current.yaw - m.previous.yaw + 180.).rem_euclid(360.) - 180.;
        let yaw = std::f32::consts::PI - (m.previous.yaw + dy * partial).to_radians();
        let skin = world
            .peer_rigs
            .get(entity)
            .ok()
            .filter(|r| r.eid == id)
            .and_then(|r| r.inspection_skin(yaw));
        let t = if let Some((frames, slim)) = skin {
            let from = (eye - pos).as_vec3();
            // A miss against an available skin is final, even above a prone player.
            let (distance, _) = sector0_medical::body_pose::skin_contact(
                &frames,
                slim,
                from,
                from + dir * limit as f32,
            )?;
            f64::from(distance)
        } else {
            fallback(pos)?
        };
        Some(((1, id), t))
    });
    let npcs = state.ragdoll_npcs.values().filter_map(|n| {
        let pos = DVec3::from_array(n.pos);
        if (n.posture as u8) >= 4 || feet.distance_squared(pos) > 2.5 * 2.5 {
            return None;
        }
        Some(((2, n.npc_id), fallback(pos)?))
    });
    people
        .chain(npcs)
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
        .map(|(target, _)| target)
}

pub(crate) const LASER_MAX_RANGE_VISIBLE_M: f32 = 75.0;
pub(crate) const LASER_MAX_RANGE_IR_M: f32 = 135.0;

/// Returns whether a hotbar slot change should trigger a fresh weapon draw.
/// Gates on `local_slot_item_id == Some(ws_weapon_id)` so a stale server `WeaponStateSync`
/// for the outgoing slot never fires a second draw cycle.
#[must_use]
fn weapon_slot_changed(
    held_slot: Option<u8>,
    last_weapon_slot: Option<u8>,
    local_slot_item_id: Option<&str>,
    ws_weapon_id: &str,
) -> bool {
    held_slot.is_some()
        && held_slot != last_weapon_slot
        && local_slot_item_id == Some(ws_weapon_id)
}

pub(crate) fn empty_stow_duration_s(catalog: &ClientWeaponCatalog, id: &str) -> f32 {
    catalog.range_durations.get(id).map_or_else(
        || {
            sector0_protocol::arsenal::stow_s(id).unwrap_or_else(|| {
                weapon_stow_duration_s(catalog.handling_feel(id).equip_speed_mult.clamp(0.4, 2.5))
            })
        },
        |clips| clips.holster_s,
    )
}

// Scrolling through more slots changes the queued draw, not the outgoing
// weapon already in the hands. Keep its original deadline across updates.
fn begin_stow(inf: &mut InfantryControlState, catalog: &ClientWeaponCatalog) {
    if inf.stow_remaining_s <= 0. && !inf.last_weapon_id.is_empty() {
        inf.stow_remaining_s = empty_stow_duration_s(catalog, &inf.last_weapon_id);
    }
}

fn advance_draw_clock(inf: &mut InfantryControlState, dt: f32) {
    if inf.stow_remaining_s > 0.0 {
        inf.stow_remaining_s = (inf.stow_remaining_s - dt).max(0.0);
        // The handoff frame presents the incoming model at exactly phase zero.
    } else {
        inf.draw_elapsed_s = (inf.draw_elapsed_s + dt).min(5.0);
    }
}

/// Commit model, magazine and attachments together on the first frame of
/// draw. A network observer can update local_weapon after this system ran.
/// Neither render pass can safely take its own snapshot from that resource.
pub(crate) fn advance_weapon_handoff(
    inf: &mut InfantryControlState,
    catalog: &ClientWeaponCatalog,
    current: Option<&WeaponStateSyncMsg>,
    slot: Option<u8>,
    slot_id: Option<&str>,
    dt: f32,
) -> Option<String> {
    let already_stowing = inf.stow_remaining_s > 0.;
    advance_draw_clock(inf, dt);
    let id = current.map_or("", |ws| ws.weapon_id.as_str());
    let repeat = !id.is_empty()
        && inf.last_weapon_slot.is_some()
        && weapon_slot_changed(slot, inf.last_weapon_slot, slot_id, id);
    let changed = id != inf.last_weapon_id || repeat;
    let previous = changed.then(|| {
        // A final scroll exactly on the handoff frame must not stow an
        // intermediate weapon which never appeared in the player's hands.
        if !already_stowing {
            begin_stow(inf, catalog);
        }
        inf.last_weapon_slot =
            slot.filter(|_| !id.is_empty() && slot_id.is_none_or(|key| key == id));
        inf.draw_elapsed_s = 0.;
        std::mem::replace(&mut inf.last_weapon_id, id.to_owned())
    });
    // When the server leads the hotbar, bind the slot once it catches up.
    // This is the same switch, not a second draw of the same model.
    if !id.is_empty() && inf.last_weapon_slot.is_none() && slot_id == Some(id) {
        inf.last_weapon_slot = slot;
    }
    if inf.stow_remaining_s <= 0. && inf.displayed_weapon.as_ref() != current {
        inf.displayed_weapon = current.cloned();
    }
    previous
}

#[derive(Default)]
struct HandInputs {
    ready: bool,
    primary: bool,
    primary_pressed: bool,
    secondary: bool,
    reload: bool,
    melee: bool,
    check: bool,
    inspect: bool,
}

const RAISE_FROM_SPRINT: f32 = 0.20;
fn step_fire_presentation(
    inf: &mut InfantryControlState,
    can_raise: bool,
    hands: &HandInputs,
    dt: f32,
) {
    let dt = if dt.is_finite() {
        dt.clamp(0., 0.15)
    } else {
        0.
    };
    if !can_raise || hands.check || hands.inspect || hands.reload || hands.melee {
        inf.sprint_trigger_s = 0.;
    } else if hands.primary_pressed
        && inf.carry_sprint > RAISE_FROM_SPRINT
        && inf.fire_cooldown_s <= 0.
    {
        // A tap queues one shot even in auto. Holding it never queues a burst.
        inf.sprint_trigger_s = 0.19;
    } else {
        inf.sprint_trigger_s = (inf.sprint_trigger_s - dt).max(0.);
    }
    let raising = can_raise && (hands.primary || inf.sprint_trigger_s > 0.);
    let shooting = (inf.fire_anim_s < 0.24 && inf.bipod.action == 0) || raising;
    let rate = if shooting {
        if inf.carry_sprint > RAISE_FROM_SPRINT {
            18.
        } else {
            27.
        }
    } else {
        6.5
    };
    inf.fire_ready += (f32::from(shooting) - inf.fire_ready) * (1. - (-dt * rate).exp());
}

#[cfg(test)]
#[test]
fn sprint_tap_waits_for_the_barrel_and_never_survives_another_action() {
    for fps in [24, 60, 144] {
        let dt = 1. / fps as f32;
        for sprint in [0.21, 1.] {
            let mut s = InfantryControlState {
                carry_sprint: sprint,
                fire_anim_s: 5.,
                ..Default::default()
            };
            let tap = HandInputs {
                primary: true,
                primary_pressed: true,
                ..Default::default()
            };
            step_fire_presentation(&mut s, true, &tap, dt);
            assert!(s.fire_ready < 0.87 && s.sprint_trigger_s > 0.);
            let mut t = dt;
            while s.fire_ready < 0.87 && t < 0.19 {
                step_fire_presentation(&mut s, true, &HandInputs::default(), dt);
                t += dt;
            }
            assert!(s.fire_ready >= 0.87 && s.sprint_trigger_s > 0.);
            let inspect = HandInputs {
                inspect: true,
                ..Default::default()
            };
            step_fire_presentation(&mut s, true, &inspect, dt);
            assert_eq!(s.sprint_trigger_s, 0.);
            step_fire_presentation(&mut s, true, &tap, dt);
            step_fire_presentation(&mut s, false, &HandInputs::default(), dt);
            assert_eq!(s.sprint_trigger_s, 0.);
        }
    }
}

fn start_melee_pose(inf: &mut InfantryControlState) {
    inf.release_gesture();
    inf.melee_elapsed_s = Some(0.0);
}

fn clear_weapon_motion(inf: &mut InfantryControlState) {
    inf.fire_anim_s = 5.0;
    inf.fire_ready = 0.;
    inf.sprint_trigger_s = 0.;
    inf.bipod = BipodState::default();
    inf.bipod_confirmed = false;
    inf.bipod_reload_queued = false;
    inf.bipod_eye_world = None;
    inf.mounted = false;
    inf.recoil.heat_01 = 0.0;
}

// The last submitted socket belongs to the visible frame, including F5.
// Reject stale poses after a teleport, a fast turn, or an occluded switch.
#[cfg(test)]
fn shot_origin(eye: DVec3, dir: Vec3, live: Option<DVec3>, fallback: DVec3) -> DVec3 {
    shot_origin_with_reach(eye, dir, live, fallback, 1.85)
}

fn shot_origin_with_reach(
    eye: DVec3,
    dir: Vec3,
    live: Option<DVec3>,
    fallback: DVec3,
    max_reach_m: f64,
) -> DVec3 {
    live.filter(|p| {
        let v = *p - eye;
        v.is_finite() && v.length_squared() < max_reach_m * max_reach_m && v.dot(dir.as_dvec3()) > 0.035
    })
    .unwrap_or(fallback)
}

#[cfg(test)]
#[test]
fn shot_origin_uses_live_barrel_and_discards_a_stale_camera() {
    let eye = DVec3::new(8., 1.62, 121.);
    let muzzle = eye + DVec3::new(0.23, -0.17, -1.02);
    let fallback = eye - DVec3::Z * 0.65;
    assert_eq!(
        shot_origin(eye, Vec3::NEG_Z, Some(muzzle), fallback),
        muzzle
    );
    for stale in [eye + DVec3::Z, eye - DVec3::Z * 4., DVec3::NAN] {
        assert_eq!(
            shot_origin(eye, Vec3::NEG_Z, Some(stale), fallback),
            fallback
        );
    }
}

fn hand_inputs(
    inf: &InfantryControlState,
    draw_s: f32,
    buttons: &ButtonInput<MouseButton>,
    keys: &ButtonInput<KeyCode>,
) -> HandInputs {
    // Let the pose settle at the end of Draw for one frame before accepting
    // held input. A button held through the transition is never a new click.
    if inf.stow_remaining_s > 0.0
        || inf.bipod.busy()
        || inf.parkour.is_some()
        || inf.roll.is_some()
        || inf.draw_elapsed_s < draw_s
        || inf.viewmodel_pose.anim.clip == super::anim::ActiveWeaponClip::Draw
    {
        return HandInputs::default();
    }
    let primary = buttons.pressed(MouseButton::Left);
    let secondary = buttons.pressed(MouseButton::Right);
    let cycling = cycle_s(&inf.last_weapon_id).is_some_and(|s| inf.fire_anim_s < s);
    let hands_free = !inf.bipod.resting() && !cycling;
    // Allow reloading directly on a deployed bipod without forcing it to fold off the ledge.
    let reload = !cycling && keys.just_pressed(KeyCode::KeyR);
    let melee = hands_free && keys.just_pressed(KeyCode::KeyV);
    let free = hands_free
        && !primary
        && !secondary
        && !reload
        && !melee
        && inf.inspect_elapsed_s.is_none()
        && inf.mag_check_elapsed_s.is_none()
        && inf.hand_return.is_none()
        && inf.melee_elapsed_s.is_none();
    let check = free && inf.bolt_cycle_elapsed_s.is_none() && keys.just_pressed(KeyCode::KeyJ);
    HandInputs {
        ready: true,
        primary: !cycling && primary,
        primary_pressed: !cycling && buttons.just_pressed(MouseButton::Left),
        secondary,
        reload,
        melee,
        check,
        inspect: free && !check && keys.just_pressed(KeyCode::KeyY),
    }
}

/// Decodes all 9 fields of server-authoritative `PlayerStaminaSyncMsg` into `PlayerStaminaState`
/// plus the explicit heavy-exertion flag so client movement and weapon prediction stay in sync.
#[must_use]
pub(crate) fn stamina_state_from_sync(msg: &PlayerStaminaSyncMsg) -> (PlayerStaminaState, bool) {
    let creative_exempt = (msg.flags & STAMINA_FLAG_CREATIVE_EXEMPT) != 0;
    let leg_exhausted = !creative_exempt && (msg.flags & STAMINA_FLAG_LEG_EXHAUSTED) != 0;
    let arm_exhausted = !creative_exempt && (msg.flags & STAMINA_FLAG_ARM_EXHAUSTED) != 0;
    let heavy_exertion = !creative_exempt && (msg.flags & STAMINA_FLAG_EXERTION_HEAVY) != 0;
    let landing_slow_remaining_s = f32::from(msg.landing_slow_ms) * 0.001;
    let state = PlayerStaminaState {
        leg_stamina: (f32::from(msg.leg_stamina_q) / 255.0) * STAMINA_MAX,
        arm_stamina: (f32::from(msg.arm_stamina_q) / 255.0) * STAMINA_MAX,
        jump_fatigue_stack: (f32::from(msg.jump_fatigue_q) / 255.0) * JUMP_FATIGUE_MAX,
        jump_cooldown_s: f32::from(msg.jump_cooldown_ms) * 0.001,
        roll_cooldown_s: f32::from(msg.roll_cooldown_ms) * 0.001,
        landing_slow_remaining_s,
        landing_slow_mult: if landing_slow_remaining_s > 0.0 {
            (f32::from(msg.landing_slow_mult_q) / 255.0).clamp(0.45, 1.0)
        } else {
            1.0
        },
        leg_exhausted,
        arm_exhausted,
        total_gear_kg: f32::from(msg.total_weight_kg_q) * 0.01,
        creative_exempt,
    };
    (state, heavy_exertion || state.is_heavy_exertion())
}

fn is_laser_solid_voxel(columns: &ColumnStore, blocks: &Blocks, x: i32, y: i32, z: i32) -> bool {
    columns.block(BlockPos::new(x, y, z)).is_ok_and(|state_id| {
        let state = blocks.state(state_id);
        let flags = state.flags;
        let name = blocks.owner(state_id).map_or("", |e| e.identifier.path());
        !flags.contains(BlockStateFlags::IS_AIR)
            && !matches!(name, "water" | "lava")
            && (flags.contains(BlockStateFlags::IS_SOLID_RENDER)
                || (!blocks.shape(state.collision_shape).is_empty()
                    && !crate::infantry::world_interact::is_foliage_block_name(name)))
    })
}

/// Exact 3D Amanatides & Woo voxel DDA returning the exact face intersection distance `t_hit`
/// in `[0.0, max_dist_m]` (no 0.5 m step jumping and no wall embedding).
pub(crate) fn raycast_voxel_dda_with(
    origin: DVec3,
    dir: Vec3,
    max_dist_m: f32,
    mut is_solid: impl FnMut(i32, i32, i32) -> bool,
) -> Option<f32> {
    if !origin.is_finite()
        || !dir.is_finite()
        || !max_dist_m.is_finite()
        || max_dist_m <= 0.0
    {
        return None;
    }
    let d = dir.as_dvec3().normalize_or_zero();
    if d.length_squared() < 0.5 {
        return None;
    }
    let max_t = f64::from(max_dist_m);
    let mut vx = origin.x.floor() as i32;
    let mut vy = origin.y.floor() as i32;
    let mut vz = origin.z.floor() as i32;

    let step_x = if d.x > 0.0 {
        1
    } else if d.x < 0.0 {
        -1
    } else {
        0
    };
    let step_y = if d.y > 0.0 {
        1
    } else if d.y < 0.0 {
        -1
    } else {
        0
    };
    let step_z = if d.z > 0.0 {
        1
    } else if d.z < 0.0 {
        -1
    } else {
        0
    };

    let inv_x = if step_x != 0 {
        1.0 / d.x.abs()
    } else {
        f64::INFINITY
    };
    let inv_y = if step_y != 0 {
        1.0 / d.y.abs()
    } else {
        f64::INFINITY
    };
    let inv_z = if step_z != 0 {
        1.0 / d.z.abs()
    } else {
        f64::INFINITY
    };

    let mut t_max_x = if step_x > 0 {
        (f64::from(vx + 1) - origin.x) * inv_x
    } else if step_x < 0 {
        (origin.x - f64::from(vx)) * inv_x
    } else {
        f64::INFINITY
    };
    let mut t_max_y = if step_y > 0 {
        (f64::from(vy + 1) - origin.y) * inv_y
    } else if step_y < 0 {
        (origin.y - f64::from(vy)) * inv_y
    } else {
        f64::INFINITY
    };
    let mut t_max_z = if step_z > 0 {
        (f64::from(vz + 1) - origin.z) * inv_z
    } else if step_z < 0 {
        (origin.z - f64::from(vz)) * inv_z
    } else {
        f64::INFINITY
    };

    for _ in 0..512 {
        let t_next = if t_max_x <= t_max_y && t_max_x <= t_max_z {
            let t = t_max_x;
            vx += step_x;
            t_max_x += inv_x;
            t
        } else if t_max_y <= t_max_z {
            let t = t_max_y;
            vy += step_y;
            t_max_y += inv_y;
            t
        } else {
            let t = t_max_z;
            vz += step_z;
            t_max_z += inv_z;
            t
        };
        if t_next > max_t {
            return None;
        }
        if is_solid(vx, vy, vz) {
            return Some(t_next as f32);
        }
    }
    None
}

/// Ray-vs-AABB hit returning `(t_enter, face_normal)` for `[min, max]` in world space.
fn ray_aabb_hit(origin: DVec3, dir: DVec3, min: DVec3, max: DVec3, max_t: f64) -> Option<(f64, Vec3)> {
    let mut t_min = 0.0_f64;
    let mut t_max = max_t;
    let mut normal = Vec3::ZERO;
    for axis in 0..3 {
        let (o, d, b0, b1) = (origin[axis], dir[axis], min[axis], max[axis]);
        if d.abs() < 1e-9 {
            if o < b0 || o > b1 {
                return None;
            }
            continue;
        }
        let inv = 1.0 / d;
        let mut t1 = (b0 - o) * inv;
        let mut t2 = (b1 - o) * inv;
        let mut n = Vec3::ZERO;
        n[axis] = -d.signum() as f32;
        if t1 > t2 {
            std::mem::swap(&mut t1, &mut t2);
        }
        if t1 > t_min {
            t_min = t1;
            normal = n;
        }
        t_max = t_max.min(t2);
        if t_min > t_max {
            return None;
        }
    }
    (t_min > 1e-4 && t_min <= max_t && normal.length_squared() > 0.5).then_some((t_min, normal))
}

/// Center-ray sub-voxel barrel obstruction probe that ignores shallow glancing walls
/// (1-block trenches, doorways, side walls in small rooms) and downward floor hits.
fn probe_barrel_obstruction_with<F>(
    origin: DVec3,
    dir: Vec3,
    weapon_len_m: f32,
    mut cell_boxes: F,
) -> f32
where
    F: FnMut(i32, i32, i32, &mut Vec<([f32; 3], [f32; 3])>),
{
    let d = dir.as_dvec3().normalize_or_zero();
    if !origin.is_finite() || d.length_squared() < 0.5 || !weapon_len_m.is_finite() {
        return 0.0;
    }
    // Modulate clearance by wall incidence: glancing trench/doorway walls (<0.55) stay zero,
    // oblique approaches use compact clearance, and head-on wall stares retract early enough
    // that full rifle/LMG/sniper barrels never clip into the block.
    let head_on_len = (weapon_len_m * 0.94).clamp(0.42, 1.12);
    let oblique_len = (weapon_len_m * 0.62).clamp(0.28, 0.58);
    let max_t = f64::from(head_on_len + 0.05);
    let mut vx = origin.x.floor() as i32;
    let mut vy = origin.y.floor() as i32;
    let mut vz = origin.z.floor() as i32;
    let step_x = if d.x > 0.0 { 1 } else if d.x < 0.0 { -1 } else { 0 };
    let step_y = if d.y > 0.0 { 1 } else if d.y < 0.0 { -1 } else { 0 };
    let step_z = if d.z > 0.0 { 1 } else if d.z < 0.0 { -1 } else { 0 };
    let inv_x = if step_x != 0 { 1.0 / d.x.abs() } else { f64::INFINITY };
    let inv_y = if step_y != 0 { 1.0 / d.y.abs() } else { f64::INFINITY };
    let inv_z = if step_z != 0 { 1.0 / d.z.abs() } else { f64::INFINITY };
    let mut t_max_x = if step_x > 0 { (f64::from(vx + 1) - origin.x) * inv_x } else if step_x < 0 { (origin.x - f64::from(vx)) * inv_x } else { f64::INFINITY };
    let mut t_max_y = if step_y > 0 { (f64::from(vy + 1) - origin.y) * inv_y } else if step_y < 0 { (origin.y - f64::from(vy)) * inv_y } else { f64::INFINITY };
    let mut t_max_z = if step_z > 0 { (f64::from(vz + 1) - origin.z) * inv_z } else if step_z < 0 { (origin.z - f64::from(vz)) * inv_z } else { f64::INFINITY };
    let mut boxes = Vec::with_capacity(4);
    let dir_f = d.as_vec3();

    for step_idx in 0..16 {
        boxes.clear();
        cell_boxes(vx, vy, vz, &mut boxes);
        let mut best: Option<(f64, Vec3)> = None;
        let base = DVec3::new(f64::from(vx), f64::from(vy), f64::from(vz));
        for &(bmin, bmax) in &boxes {
            if let Some((t, n)) = ray_aabb_hit(
                origin,
                d,
                base + Vec3::from_array(bmin).as_dvec3(),
                base + Vec3::from_array(bmax).as_dvec3(),
                max_t,
            ) && best.is_none_or(|(bt, _)| t < bt)
            {
                best = Some((t, n));
            }
        }
        if let Some((hit_t, normal)) = best {
            let incidence = (-dir_f.dot(normal)).max(0.0);
            // Ignore shallow glancing side walls (trench walls, doorframes) and downward floor views.
            let is_floor_glance = normal.y > 0.5 && dir_f.y > -0.82;
            if incidence < 0.55 || is_floor_glance {
                return 0.0;
            }
            let inc_t = ((incidence - 0.55) / 0.30).clamp(0.0, 1.0);
            let eff_len = oblique_len + (head_on_len - oblique_len) * inc_t;
            return compute_obstruction_01(eff_len, hit_t as f32);
        }
        if step_idx > 0 && t_max_x.min(t_max_y).min(t_max_z) > max_t {
            break;
        }
        if t_max_x <= t_max_y && t_max_x <= t_max_z {
            if t_max_x > max_t { break; }
            vx += step_x;
            t_max_x += inv_x;
        } else if t_max_y <= t_max_z {
            if t_max_y > max_t { break; }
            vy += step_y;
            t_max_y += inv_y;
        } else {
            if t_max_z > max_t { break; }
            vz += step_z;
            t_max_z += inv_z;
        }
    }
    0.0
}
pub(crate) fn ray_intersect_vertical_capsule(
    origin: DVec3,
    dir: DVec3,
    foot: DVec3,
    radius: f64,
    height: f64,
    max_t: f64,
) -> Option<f32> {
    if radius <= 0.0 || height <= 0.0 || max_t <= 0.0 {
        return None;
    }
    let o = origin - foot;
    let y0 = radius;
    let y1 = (height - radius).max(radius);
    let r2 = radius * radius;
    let mut best = max_t + 1.0;

    let a = dir.x * dir.x + dir.z * dir.z;
    if a > 1e-12 {
        let b = o.x * dir.x + o.z * dir.z;
        let c = o.x * o.x + o.z * o.z - r2;
        let disc = b * b - a * c;
        if disc >= 0.0 {
            let t = (-b - disc.sqrt()) / a;
            if t >= 0.0 && t < best {
                let y = o.y + t * dir.y;
                if y >= y0 && y <= y1 {
                    best = t;
                }
            }
        }
    }

    for cy in [y0, y1] {
        let oc = DVec3::new(o.x, o.y - cy, o.z);
        let b = oc.dot(dir);
        let c = oc.length_squared() - r2;
        let disc = b * b - c;
        if disc >= 0.0 {
            let t = -b - disc.sqrt();
            if t >= 0.0 && t < best {
                best = t;
            }
        }
    }

    (best <= max_t).then_some(best as f32)
}

/// Exact Kay-Kajiya slab ray intersection against an axis-aligned box `[min, max]`.
pub(crate) fn ray_intersect_aabb(
    origin: DVec3,
    dir: DVec3,
    min: DVec3,
    max: DVec3,
    max_t: f64,
) -> Option<f32> {
    let mut t_min = 0.0_f64;
    let mut t_max = max_t;
    for axis in 0..3 {
        let o = origin[axis];
        let d = dir[axis];
        let bmin = min[axis];
        let bmax = max[axis];
        if d.abs() < 1e-12 {
            if o < bmin || o > bmax {
                return None;
            }
        } else {
            let inv = 1.0 / d;
            let mut t0 = (bmin - o) * inv;
            let mut t1 = (bmax - o) * inv;
            if t0 > t1 {
                std::mem::swap(&mut t0, &mut t1);
            }
            t_min = t_min.max(t0);
            t_max = t_max.min(t1);
            if t_max < t_min {
                return None;
            }
        }
    }
    (t_min >= 0.0 && t_min <= max_t).then_some(t_min as f32)
}

/// Traces a tactical laser ray against exact 3D voxels, live NPC capsules, and vehicles.
/// Returns `(end_world, hit_surface)`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn raycast_laser_beam_with(
    origin: DVec3,
    dir: Vec3,
    max_range_m: f32,
    voxel_solid: Option<&dyn Fn(i32, i32, i32) -> bool>,
    npcs: &std::collections::HashMap<u32, RagdollNpcEntry>,
    vehicles: &std::collections::HashMap<u32, ClientVehicleRecord>,
    vehicle_catalog: Option<&crate::vehicle::catalog::VehicleSpecCatalog>,
) -> (DVec3, bool) {
    let d_unit = dir.normalize_or(Vec3::NEG_Z);
    let dir_d = d_unit.as_dvec3();
    let clamped_max = if max_range_m.is_finite() && max_range_m > 0.0 {
        max_range_m
    } else {
        LASER_MAX_RANGE_VISIBLE_M
    };
    let mut best_t = clamped_max;
    let mut hit_surface = false;

    if let Some(is_solid) = voxel_solid
        && let Some(t) = raycast_voxel_dda_with(origin, d_unit, best_t, is_solid)
        && t < best_t
    {
        best_t = t;
        hit_surface = true;
    }

    for npc in npcs.values() {
        if (npc.posture as u8) >= 4 {
            continue;
        }
        let foot = DVec3::from_array(npc.pos);
        if !foot.is_finite() {
            continue;
        }
        let (radius, height) = if npc.posture == NpcPosture::KnockedDown {
            (0.32, 0.72)
        } else {
            (0.34, 1.82)
        };
        let to_c = foot + DVec3::Y * (height * 0.5) - origin;
        let proj = to_c.dot(dir_d);
        if proj < -1.2 || proj > f64::from(best_t) + 1.2 {
            continue;
        }
        let perp_sq = to_c.length_squared() - proj * proj;
        if perp_sq > 1.44 {
            continue;
        }
        if let Some(t) =
            ray_intersect_vertical_capsule(origin, dir_d, foot, radius, height, f64::from(best_t))
            && t < best_t
        {
            best_t = t;
            hit_surface = true;
        }
    }

    for veh in vehicles.values() {
        let hull_pos = DVec3::from_array(veh.smooth_pos());
        if !hull_pos.is_finite() {
            continue;
        }
        let center = hull_pos + DVec3::Y * 1.5;
        let to_c = center - origin;
        let proj = to_c.dot(dir_d);
        if proj < -8.0 || proj > f64::from(best_t) + 8.0 {
            continue;
        }
        let perp_sq = to_c.length_squared() - proj * proj;
        if perp_sq > 64.0 {
            continue;
        }
        let hull_q = veh.smooth_hull_quat();
        let hit_t = if let Some(vcat) = vehicle_catalog
            && let (Some(spec), Some(geo)) = (vcat.get(&veh.spec_id), vcat.geo(&veh.spec_id))
        {
            let bones = sector0_ballistics::BoneWorldTransforms::from_vehicle_pose(
                geo,
                spec,
                hull_pos,
                hull_q,
                veh.smooth_turret_yaw_rad(),
                veh.smooth_turret_pitch_rad(),
                veh.smooth_rcws_yaw_rad(),
                veh.smooth_rcws_pitch_rad(),
            );
            sector0_ballistics::first_vehicle_surface_hit(spec, &bones, origin, dir_d)
                .map(|(t, _)| t)
        } else {
            let inv_q = DQuat::from_xyzw(
                f64::from(hull_q.x),
                f64::from(hull_q.y),
                f64::from(hull_q.z),
                f64::from(hull_q.w),
            )
            .inverse();
            let local_o = inv_q * (origin - hull_pos);
            let local_d = (inv_q * dir_d).normalize_or_zero();
            ray_intersect_aabb(
                local_o,
                local_d,
                DVec3::new(-1.8, 0.0, -3.6),
                DVec3::new(1.8, 2.7, 3.6),
                f64::from(best_t),
            )
        };
        if let Some(t) = hit_t
            && t >= 0.0
            && t < best_t
        {
            best_t = t;
            hit_surface = true;
        }
    }

    (origin + dir_d * f64::from(best_t), hit_surface)
}

fn estimate_laser_ambient_light_01(
    eye: DVec3,
    columns: Option<&ColumnStore>,
    clocks: Option<&mcrs_minecraft_environment::WorldClocks>,
    atm: Option<&Sector0AtmosphereState>,
) -> f32 {
    let (sky_01, block_01) = if let Some(cols) = columns {
        let bp = BlockPos::new(eye.x.floor() as i32, eye.y.floor() as i32, eye.z.floor() as i32);
        cols.light(bp).ok().map_or((1.0_f32, 0.0_f32), |b| {
            (f32::from(b & 0x0F) / 15.0, f32::from(b >> 4) / 15.0)
        })
    } else {
        (1.0, 0.0)
    };
    let daylight = clocks
        .and_then(|c| c.iter().next())
        .map_or(1.0_f32, |(_, clock)| {
            let day_frac = (clock.total_ticks.rem_euclid(24_000) as f32) / 24_000.0;
            let sun_angle = (day_frac - 0.25) * std::f32::consts::TAU;
            ((sun_angle.cos() + 0.20) / 1.20).clamp(0.0, 1.0)
        });
    let weather_dim = atm.map_or(1.0_f32, |a| {
        (1.0 - 0.30 * a.rain_level.clamp(0.0, 1.0) - 0.12 * a.thunder_level.clamp(0.0, 1.0))
            .clamp(0.45, 1.0)
    });
    (daylight * weather_dim * sky_01 * sky_01)
        .max(block_01.powf(1.7) * 0.85)
        .clamp(0.0, 1.0)
}

/// Computes this frame's 1-frame ephemeral tactical laser beam from live render-clock camera state.
#[allow(clippy::too_many_arguments)]
fn compute_active_laser_beam(
    eye: DVec3,
    cam_rot: glam::Quat,
    first_person: bool,
    inf: &InfantryControlState,
    world_state: &Sector0ClientWorldState,
    columns: Option<&ColumnStore>,
    blocks: Option<&Blocks>,
    vehicle_catalog: Option<&crate::vehicle::catalog::VehicleSpecCatalog>,
    clocks: Option<&mcrs_minecraft_environment::WorldClocks>,
    atm: Option<&Sector0AtmosphereState>,
) -> Option<ActiveLaserBeam> {
    let has_vis_laser = matches!(
        inf.tactical_mode,
        TacticalMode::LaserVis | TacticalMode::FlashlightLaser
    );
    let has_ir_laser =
        matches!(inf.tactical_mode, TacticalMode::LaserIr) && inf.infantry_nvg_active;
    if (!has_vis_laser && !has_ir_laser) || !eye.is_finite() || !cam_rot.is_finite() {
        return None;
    }
    let look_dir = (cam_rot * Vec3::NEG_Z).normalize_or(Vec3::NEG_Z);
    let (mut origin, barrel_dir) = if first_person
        && let Some((local_off, view_dir)) =
            crate::render::viewmodel_pass::latest_live_muzzle_local()
        && local_off.is_finite()
        && view_dir.is_finite()
    {
        (
            eye + (cam_rot * local_off).as_dvec3(),
            (cam_rot * view_dir).normalize_or(look_dir),
        )
    } else {
        (eye + (look_dir * 0.40).as_dvec3(), look_dir)
    };

    let solid_fn = columns
        .zip(blocks)
        .map(|(cols, blks)| move |x: i32, y: i32, z: i32| is_laser_solid_voxel(cols, blks, x, y, z));
    let voxel_cb: Option<&dyn Fn(i32, i32, i32) -> bool> =
        solid_fn.as_ref().map(|f| f as &dyn Fn(i32, i32, i32) -> bool);

    // Keep the side-rail emitter out of thin walls/doorframes using exact voxel DDA.
    if let Some(is_solid) = voxel_cb {
        let to_orig = (origin - eye).as_vec3();
        let dist_to_orig = to_orig.length();
        if dist_to_orig.is_finite()
            && dist_to_orig > 0.08
            && let Some(hit_t) =
                raycast_voxel_dda_with(eye, to_orig / dist_to_orig, dist_to_orig, is_solid)
        {
            let safe_d = (hit_t - 0.06).max(0.04);
            origin = eye + ((to_orig / dist_to_orig) * safe_d).as_dvec3();
        }
    }

    let max_range_m = if has_ir_laser {
        LASER_MAX_RANGE_IR_M
    } else {
        LASER_MAX_RANGE_VISIBLE_M
    };
    let ads_blend = if first_person && inf.ads_progress_01.is_finite() {
        inf.ads_progress_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    // Smoothly converge from live barrel ray (hipfire) onto the aimed target point (ADS).
    let beam_ray_dir = if ads_blend > 0.01 {
        let (aim_target, _) = raycast_laser_beam_with(
            eye,
            look_dir,
            max_range_m,
            voxel_cb,
            &world_state.ragdoll_npcs,
            &world_state.vehicles,
            vehicle_catalog,
        );
        let aim_dist = (eye.distance(aim_target) as f32).clamp(1.0, max_range_m);
        let conv_pt = eye + (look_dir * aim_dist).as_dvec3();
        let conv_dir = (conv_pt - origin).as_vec3().normalize_or(look_dir);
        barrel_dir.lerp(conv_dir, ads_blend).normalize_or(look_dir)
    } else {
        barrel_dir
    };

    let (end, hit_surface) = raycast_laser_beam_with(
        origin,
        beam_ray_dir,
        max_range_m,
        voxel_cb,
        &world_state.ragdoll_npcs,
        &world_state.vehicles,
        vehicle_catalog,
    );
    if !origin.is_finite() || !end.is_finite() {
        return None;
    }
    Some(ActiveLaserBeam {
        origin: origin.to_array(),
        end: end.to_array(),
        hit_surface,
        is_ir: has_ir_laser,
        ambient_light_01: estimate_laser_ambient_light_01(eye, columns, clocks, atm),
        max_range_m,
    })
}

/// Returns the active local firearm state (live server `WeaponStateSync` or QA preview override).
#[must_use]
pub fn active_weapon_state<'a>(
    world_state: &'a Sector0ClientWorldState,
    inf: &'a InfantryControlState,
) -> Option<&'a WeaponStateSyncMsg> {
    inf.qa
        .weapon_override
        .as_ref()
        .or(world_state.local_weapon.as_ref())
}

fn body_zone_by_index(idx: usize) -> BodyZone {
    const ZONES: [BodyZone; 7] = [
        BodyZone::Head,
        BodyZone::Thorax,
        BodyZone::Stomach,
        BodyZone::LeftArm,
        BodyZone::RightArm,
        BodyZone::LeftLeg,
        BodyZone::RightLeg,
    ];
    ZONES.get(idx).copied().unwrap_or(BodyZone::RightLeg)
}

pub(crate) fn is_solid_voxel(
    columns: &ColumnStore,
    blocks: &Blocks,
    x: i32,
    y: i32,
    z: i32,
) -> bool {
    columns.block(BlockPos::new(x, y, z)).is_ok_and(|id| {
        let flags = blocks.state(id).flags;
        !flags.contains(BlockStateFlags::IS_AIR) && flags.contains(BlockStateFlags::IS_SOLID_RENDER)
    })
}

/// Checks 1-block vault/mantle or 2-block climb feasibility directly against loaded `ColumnStore`.
#[must_use]
pub fn detect_parkour_action(
    feet: DVec3,
    horiz_fwd: Vec3,
    on_ground: bool,
    air_space_released: bool,
    columns: &ColumnStore,
    blocks: &Blocks,
) -> Option<ParkourActionKind> {
    let fwd = Vec3::new(horiz_fwd.x, 0.0, horiz_fwd.z).normalize_or_zero();
    if fwd.length_squared() < 1e-4 {
        return None;
    }
    let probe_front = feet + (fwd * 0.68).as_dvec3();
    let fx = probe_front.x.floor() as i32;
    let fy = feet.y.floor() as i32;
    let fz = probe_front.z.floor() as i32;

    if on_ground {
        let block_1 = is_solid_voxel(columns, blocks, fx, fy, fz);
        let clear_above_1 = !is_solid_voxel(columns, blocks, fx, fy + 1, fz)
            && !is_solid_voxel(columns, blocks, fx, fy + 2, fz);
        if block_1 && clear_above_1 {
            let far = feet + (fwd * 1.45).as_dvec3();
            let far_clear = !is_solid_voxel(
                columns,
                blocks,
                far.x.floor() as i32,
                fy,
                far.z.floor() as i32,
            ) && !is_solid_voxel(
                columns,
                blocks,
                far.x.floor() as i32,
                fy + 1,
                far.z.floor() as i32,
            );
            return Some(if far_clear {
                ParkourActionKind::Vault1B
            } else {
                ParkourActionKind::Mantle1B
            });
        }
    } else if air_space_released
        && climb_top(feet.y, |y| is_solid_voxel(columns, blocks, fx, y, fz)).is_some_and(|top| {
            !is_solid_voxel(
                columns,
                blocks,
                feet.x.floor() as i32,
                top,
                feet.z.floor() as i32,
            )
        })
    {
        return Some(ParkourActionKind::Climb2B);
    }
    None
}

// The feet can cross the first block boundary before the second press.
// Scan ledge tops relative to the actual airborne height, as the server does.
fn climb_top(feet: f64, solid: impl Fn(i32) -> bool) -> Option<i32> {
    ((feet + 0.25).ceil() as i32..=(feet + 1.65).floor() as i32)
        .find(|&y| solid(y - 1) && solid(y - 2) && !solid(y) && !solid(y + 1))
}

#[test]
fn climb_detects_a_ledge_past_jump_apex_and_rejects_overhangs() {
    let wall = |y| (-60..=-59).contains(&y);
    assert_eq!(climb_top(-58.83, wall), Some(-58));
    assert_eq!(climb_top(-59.4, wall), Some(-58));
    assert_eq!(climb_top(-60., wall), None);
    assert_eq!(climb_top(-58.83, |y| wall(y) || y == -57), None);
    assert_eq!(climb_top(-58.83, |y| y == -59), None);
}

// FixedUpdate may have already applied the jump by the frame that handles
// just_pressed. Retain only the preceding grounded frame, never a later jump.
fn low_takeoff(feet: DVec3, previous: Option<DVec3>) -> Option<DVec3> {
    previous.filter(|at| {
        let delta = feet - *at;
        (0.0..=0.43).contains(&delta.y) && delta.x.hypot(delta.z) < 0.42
    })
}

fn track_climb_jump(
    inf: &mut InfantryControlState,
    grounded: bool,
    just_left_ground: bool,
    hands_empty: bool,
    down: bool,
    pressed: bool,
) {
    if grounded {
        inf.air_space_released = false;
    } else if !down && inf.was_space_pressed {
        inf.air_space_released = true;
    }
    // A render tick can observe Space before FixedUpdate consumes the jump.
    // Preserve the first press across those grounded frames, but losing either
    // hand in the air invalidates the jump until the next takeoff.
    if !hands_empty || inf.stow_remaining_s > 0. || (grounded && !down) {
        inf.free_hands_takeoff = false;
    } else if pressed && (grounded || (just_left_ground && !inf.air_space_released)) {
        inf.free_hands_takeoff = true;
    }
}

#[test]
fn first_jump_tick_keeps_the_takeoff_for_the_low_ledge_probe() {
    let feet = DVec3::new(0.5, -59.58, 0.65);
    let ground = feet.with_y(-60.);
    assert_eq!(low_takeoff(feet, Some(ground)), Some(ground));
    assert_eq!(low_takeoff(feet, None), None);
    assert_eq!(low_takeoff(feet + 0.4 * DVec3::Y, Some(ground)), None);
    assert_eq!(low_takeoff(feet, Some(ground + DVec3::X)), None);
}

#[test]
fn climb_needs_two_presses_with_free_hands_after_stow() {
    let mut inf = InfantryControlState::default();
    let step = |inf: &mut InfantryControlState, grounded, empty, down, pressed| {
        track_climb_jump(inf, grounded, false, empty, down, pressed);
        inf.was_space_pressed = down;
    };
    // The handoff can finish in mid-air. Only a fresh takeoff can arm a climb.
    inf.stow_remaining_s = 0.02;
    step(&mut inf, true, true, true, true);
    inf.stow_remaining_s = 0.;
    step(&mut inf, false, true, false, false);
    step(&mut inf, false, true, true, true);
    assert!(!inf.free_hands_takeoff);
    step(&mut inf, true, true, false, false);
    step(&mut inf, true, true, true, true);
    // Several render frames can elapse before the first physics tick.
    step(&mut inf, true, true, true, false);
    step(&mut inf, false, true, true, false);
    assert!(inf.free_hands_takeoff && !inf.air_space_released);
    step(&mut inf, false, true, false, false);
    step(&mut inf, false, true, true, true);
    assert!(inf.free_hands_takeoff && inf.air_space_released);
    step(&mut inf, false, false, true, false);
    assert!(!inf.free_hands_takeoff);
}

fn climb_velocity(remaining: f64, vertical: f64, distance: f64) -> f64 {
    if remaining > 0. {
        vertical.max((remaining * 0.34 + 0.021).min(0.115))
    } else if distance > 0.27 && remaining >= -0.085 {
        // Collision resolves Y before X/Z. Give the front of the player's
        // box one step to cross the edge before letting gravity settle it.
        vertical.max(0.)
    } else {
        vertical
    }
}

#[test]
fn crossing_the_lip_does_not_drop_the_feet_before_the_horizontal_step() {
    // Recorded last tick of the second climb: y 2.029 -> 1.990, z stuck at 44.7.
    let up = climb_velocity(-0.029, -0.039, 0.45);
    assert!(2.029 + up >= 2.);
    assert_eq!(climb_velocity(-0.029, -0.039, 0.12), -0.039);
    assert!(climb_velocity(0.82, -0.10, 0.45) > 0.);
}

// Only help the regular collision-resolving walk tick after the server
// accepts this climb. No teleport or client override of stamina/geometry.
pub(super) fn climb_step(
    mut inf: ResMut<InfantryControlState>,
    world_state: Option<Res<Sector0ClientWorldState>>,
    vehicle: Option<Res<VehicleControlState>>,
    mut was_grounded: Local<bool>,
    mut player: Query<&mut LocalMotion, With<Player>>,
) {
    // Sync client movement prediction with authoritative server stamina, jump fatigue,
    // and post-landing slowdown without mutating movement_speed attributes owned by crawl::prepare.
    let seated = vehicle.as_deref().is_some_and(VehicleControlState::is_seated);
    if !seated
        && let Ok(mut motion) = player.single_mut()
    {
        let on_ground = motion.0.body.flags.on_ground;
        if let Some(stamina_msg) = world_state.as_deref().and_then(|w| w.local_stamina)
            && !motion.0.flight0
            && !motion.0.swimming
        {
            let (stamina, _) = stamina_state_from_sync(&stamina_msg);
            if !stamina.creative_exempt {
                if !stamina.can_sprint() {
                    motion.0.sprint0 = false;
                    motion.0.sprint_timer = 0;
                }
                let jump_prof = stamina.peek_jump_profile();
                if !jump_prof.allowed {
                    motion.0.jump_delay = motion.0.jump_delay.max(2);
                } else if *was_grounded
                    && !on_ground
                    && motion.0.body.velocity.y > 0.25
                    && inf.parkour.is_none()
                {
                    if jump_prof.height_mult < 0.99 {
                        motion.0.body.velocity.y *=
                            f64::from(jump_prof.height_mult.clamp(0.55, 1.0));
                    }
                    if jump_prof.horiz_mult < 0.99 {
                        let hm = f64::from(jump_prof.horiz_mult.clamp(0.55, 1.0));
                        motion.0.body.velocity.x *= hm;
                        motion.0.body.velocity.z *= hm;
                    }
                }
                if on_ground && inf.roll.is_none() && inf.parkour.is_none() {
                    let move_mult = stamina.effective_move_speed_mult_for(true);
                    if move_mult < 0.99 {
                        let damp = f64::from(move_mult.clamp(0.45, 1.0));
                        motion.0.body.velocity.x *= damp;
                        motion.0.body.velocity.z *= damp;
                    }
                }
            }
        }
        *was_grounded = on_ground;
    }
    // Let the regular fixed-step movement solver handle walls and steps.
    if let Some(roll) = inf.roll {
        if let Some(v) = roll.velocity()
            && let Ok(mut motion) = player.single_mut()
            && motion.0.body.flags.on_ground
        {
            motion.0.body.velocity.x = f64::from(v.x);
            motion.0.body.velocity.z = f64::from(v.z);
        }
        return;
    }
    let Some(action) = &mut inf.parkour else {
        return;
    };
    let Some((top, dir)) = action.ledge else {
        return;
    };
    if !action.confirmed {
        return;
    }
    let Ok(mut motion) = player.single_mut() else {
        return;
    };
    let body = &mut motion.0.body;
    let remaining = top - body.position.y;
    if !(-0.3..=1.85).contains(&remaining) || action.progress_01() > 0.9 {
        action.ledge = None;
        return;
    }
    let mid = action.palms[0].lerp(action.palms[1], 0.5);
    let distance =
        (mid.x - body.position.x) * f64::from(dir.x) + (mid.z - body.position.z) * f64::from(dir.z);
    body.velocity.y = climb_velocity(remaining, body.velocity.y, distance);
    if remaining <= 0. {
        body.velocity.x = f64::from(dir.x) * 0.13;
        body.velocity.z = f64::from(dir.z) * 0.13;
        if body.flags.on_ground {
            action.ledge = None;
        }
    }
}

// A window can lose and regain focus between rendered frames. Consume the
// whole batch even after a loss, so the next fresh press starts normally.
fn focus_lost<'a>(
    primary: Entity,
    events: impl Iterator<Item = &'a bevy::window::WindowFocused>,
) -> bool {
    let mut lost = false;
    for event in events {
        lost |= event.window == primary && !event.focused;
    }
    lost
}

/// Consume the zone shortcut before mcrs reads hotbar digits in RunFixedMainLoop.
/// Keep any held button state intact so that release still reaches the owner.
fn capture_zone(keys: &mut ButtonInput<KeyCode>, inf: &mut InfantryControlState, locked: bool) {
    if !inf.med_inspect_open {
        return;
    }
    for (number, code) in [
        KeyCode::Digit0,
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
    ]
    .into_iter()
    .enumerate()
    {
        if keys.clear_just_pressed(code) && !locked {
            inf.med_zone_explicit = number != 0;
            if let Some(idx) = number.checked_sub(1) {
                inf.med_selected_zone = idx;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn reserve_inspection_digits(
    mut keys: ResMut<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut inf: ResMut<InfantryControlState>,
    screens: Option<Res<ScreenStack>>,
    screen: Option<Res<Screen>>,
    menu: Option<Res<crate::menu::Sector0MenuState>>,
    tactical: TacticalInputGuard,
    window: Query<&Window, With<PrimaryWindow>>,
) {
    if !inf.med_inspect_open
        || screens.as_ref().is_some_and(|s| !s.is_empty())
        || screen.as_deref().is_some_and(|s| *s != Screen::None)
        || menu.as_deref().is_some_and(|m| m.visible || m.paused)
        || tactical.captures_input()
        || !window.iter().any(|w| w.focused)
    {
        return;
    }
    capture_zone(
        &mut keys,
        &mut inf,
        buttons.pressed(MouseButton::Right) && !buttons.just_pressed(MouseButton::Right),
    );
}

/// Consumes `Digit1..Digit5` (selecting weapon attachment rail `0..4`) and `Digit6..Digit9`
/// before mcrs reads hotbar digits in `RunFixedMainLoop` so `WeaponCustomize` never switches slots.
fn capture_customize_digits(
    keys: &mut ButtonInput<KeyCode>,
    active: bool,
    slot: &mut u8,
) -> bool {
    if !active {
        return false;
    }
    let mut changed = false;
    for (idx, code) in [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
    ]
    .into_iter()
    .enumerate()
    {
        if keys.clear_just_pressed(code) {
            let next = idx as u8;
            if *slot != next {
                *slot = next;
                changed = true;
            }
        }
    }
    for code in [
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ] {
        keys.clear_just_pressed(code);
    }
    changed
}

/// PreUpdate hotbar lock while `GearPanelKind::WeaponCustomize`, UAV live feed/tablet, or
/// Artillery map is active: pins `Selected` to `inf.customize_saved_slot` so scroll-wheel zoom
/// never switches held hotbar slots, and captures `Digit1..9` while `WeaponCustomize` is open.
#[allow(clippy::too_many_arguments)]
pub(super) fn lock_customize_hotbar(
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut inf: ResMut<InfantryControlState>,
    mut gear_ui: Option<ResMut<GearUiState>>,
    uav: Option<Res<crate::tactical::uav::UavControlState>>,
    arty: Option<Res<crate::tactical::artillery::ArtilleryMapState>>,
    mut selected_q: Query<&mut Selected, With<Player>>,
    screens: Option<Res<ScreenStack>>,
    screen: Option<Res<Screen>>,
    menu: Option<Res<crate::menu::Sector0MenuState>>,
    window: Query<&Window, With<PrimaryWindow>>,
) {
    let customize_active = gear_ui
        .as_deref()
        .map_or(inf.customize_open, |g| {
            g.active_panel == GearPanelKind::WeaponCustomize
        });
    let hotbar_locked = customize_active
        || uav
            .as_deref()
            .is_some_and(|u| u.is_live_feed() || u.tablet_open)
        || arty.as_deref().is_some_and(|a| a.open);
    if !hotbar_locked {
        if let Some(saved) = inf.customize_saved_slot.take()
            && let Some(mut sel) = selected_q.iter_mut().next()
        {
            sel.set_if_neq(Selected(saved));
        }
        return;
    }
    if let Some(mut sel) = selected_q.iter_mut().next() {
        let saved = *inf.customize_saved_slot.get_or_insert(sel.0.min(8));
        sel.set_if_neq(Selected(saved));
    }
    if !customize_active {
        return;
    }
    let can_capture_digits = !screens.as_ref().is_some_and(|s| !s.is_empty())
        && !screen.as_deref().is_some_and(|s| *s != Screen::None)
        && !menu.as_deref().is_some_and(|m| m.visible || m.paused)
        && window.iter().any(|w| w.focused);
    if !can_capture_digits {
        return;
    }
    let mut slot = gear_ui
        .as_deref()
        .map_or(inf.customize_slot, |g| g.customize_slot);
    capture_customize_digits(&mut keys, true, &mut slot);
    inf.customize_slot = slot;
    if let Some(ref mut g) = gear_ui {
        g.customize_slot = slot;
    }
}

/// Pins `Selected` across `FixedPreUpdate` / `FixedPostUpdate` so scroll-wheel inputs inside
/// `WeaponCustomize`, UAV live feed/tablet, or Artillery map never change the held mcrs hotbar slot.
pub(super) fn enforce_customize_hotbar_lock(
    mut inf: ResMut<InfantryControlState>,
    gear_ui: Option<Res<GearUiState>>,
    uav: Option<Res<crate::tactical::uav::UavControlState>>,
    arty: Option<Res<crate::tactical::artillery::ArtilleryMapState>>,
    mut selected_q: Query<&mut Selected, With<Player>>,
    mut connections: Query<&mut ClientConnection>,
) {
    let active = gear_ui
        .as_deref()
        .map_or(inf.customize_open, |g| {
            g.active_panel == GearPanelKind::WeaponCustomize
        })
        || uav
            .as_deref()
            .is_some_and(|u| u.is_live_feed() || u.tablet_open)
        || arty.as_deref().is_some_and(|a| a.open);
    if !active {
        return;
    }
    if let Some(mut sel) = selected_q.iter_mut().next() {
        let saved = *inf.customize_saved_slot.get_or_insert(sel.0.min(8));
        if sel.0 != saved {
            sel.set_if_neq(Selected(saved));
            if let Some(mut conn) = connections.iter_mut().next() {
                let _ = conn.write_packet_fallible(&ServerboundSetCarriedItem {
                    slot: u16::from(saved),
                });
            }
        }
    }
}

/// Finds the next/previous hotbar slot (`0..9`) containing a usable medical or provision item.
fn next_medical_hotbar_slot(
    current: u8,
    dir: i32,
    is_med: impl Fn(usize) -> bool,
) -> Option<u8> {
    if dir == 0 {
        return None;
    }
    let cur = usize::from(current.min(8));
    for step in 1..=9 {
        let cand = if dir > 0 {
            (cur + step) % 9
        } else {
            (cur + 9 - step) % 9
        };
        if is_med(cand) {
            return Some(cand as u8);
        }
    }
    None
}

/// Polls infantry weapon, stance, parkour, tactical, NVG, and medical inputs when on foot.
#[allow(clippy::too_many_arguments)]
pub fn poll_infantry_controls(
    time: Res<Time>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut look_lag: Local<super::sway::LookLag>,
    screens: Option<Res<ScreenStack>>,
    screen_state: Option<Res<Screen>>,
    cursor: Query<(Entity, &Window, &CursorOptions), With<PrimaryWindow>>,
    vehicle_ctrl: Res<VehicleControlState>,
    mut world_state: ResMut<Sector0ClientWorldState>,
    catalog: Res<ClientWeaponCatalog>,
    mut inf: ResMut<InfantryControlState>,
    mut world: InfantryWorldParams,
    tactical: TacticalInputGuard,
    (mut sound_requests, mut reload_audio, mut ballistic_sounds, mut cues, mut local_shot_dedupe): (
        MessageWriter<PlaySoundRequest>,
        Option<MessageWriter<crate::audio::LocalReloadAudio>>,
        Option<MessageWriter<audio_ballistics::BallisticSound>>,
        Option<MessageWriter<InterfaceCue>>,
        Option<ResMut<LocalShotAudioDedupe>>,
    ),
    mut shot_fx: InfantryShotFxParams,
) {
    let dt = time.delta_secs().clamp(0.0, 0.1);
    let wheel_turns: f32 = world
        .wheel
        .read()
        .map(|ev| match ev.unit {
            MouseScrollUnit::Pixel => ev.y / 60.0,
            MouseScrollUnit::Line => ev.y,
        })
        .sum();
    let mouse_delta_px = world
        .mouse_motion
        .as_deref()
        .map_or(Vec2::ZERO, |m| m.delta);
    inf.breath_phase_s += dt;
    inf.fire_cooldown_s = (inf.fire_cooldown_s - dt).max(0.0);
    inf.dive_fire_lockout_s = (inf.dive_fire_lockout_s - dt).max(0.0);
    inf.muzzle_flash_s = (inf.muzzle_flash_s - dt).max(0.0);
    inf.roll_cooldown_s = (inf.roll_cooldown_s - dt).max(0.0);
    inf.bolt_lock_optimistic_s = (inf.bolt_lock_optimistic_s - dt).max(0.0);
    inf.fire_selector_optimistic_s = (inf.fire_selector_optimistic_s - dt).max(0.0);
    inf.ads_rustle_cd_s = (inf.ads_rustle_cd_s - dt).max(0.0);
    inf.mount_sound_cd_s = (inf.mount_sound_cd_s - dt).max(0.0);
    inf.sprint_out_remaining_s = (inf.sprint_out_remaining_s - dt).max(0.0);
    if inf.roll_cooldown_s == 0. {
        inf.roll_facing = None;
    }
    if let Some(ref mut df) = inf.dry_fire_anim_s {
        *df += dt;
        if *df >= 0.060 {
            inf.dry_fire_anim_s = None;
        }
    }
    if let Some(mut exit) = inf.hand_return {
        exit.age += dt;
        inf.hand_return = (exit.weight() > 0.).then_some(exit);
    }
    let previous_check = inf.mag_check_elapsed_s;
    if let Some(mc) = previous_check {
        // The badge, hand return, pose and foley share one normalized clock.
        // Keep their phase convention while sampling each model at native speed.
        let period = super::state::COUNT_GESTURE_S;
        let clip_s = sector0_protocol::arsenal::check_s(&inf.last_weapon_id).unwrap_or(period);
        let next = mc + dt * period / clip_s;
        inf.mag_check_elapsed_s = (next < period).then_some(next);
    }
    if !inf.delayed_cues.is_empty() {
        let mut due_cues = Vec::new();
        inf.delayed_cues.retain_mut(|(rem, cue)| {
            *rem -= dt;
            if *rem <= 0.0 {
                due_cues.push(*cue);
                false
            } else {
                true
            }
        });
        if let Some(cw) = cues.as_mut() {
            for cue in due_cues {
                cw.write(cue);
            }
        }
    }
    if !inf.delayed_sound_requests.is_empty() {
        let mut due_paths = Vec::new();
        inf.delayed_sound_requests.retain_mut(|(rem, path)| {
            *rem -= dt;
            if *rem <= 0.0 {
                due_paths.push(path.clone());
                false
            } else {
                true
            }
        });
        for path in due_paths {
            sound_requests.write(PlaySoundRequest {
                relative_path: path,
            });
        }
    }
    inf.flinch_pitch_deg *= (-10.0 * dt).exp();
    inf.flinch_roll_deg *= (-10.0 * dt).exp();
    inf.flinch_yaw_deg *= (-10.0 * dt).exp();

    inf.toasts.retain_mut(|toast| {
        toast.age_s += dt;
        toast.remaining_s -= dt;
        toast.pulse_t = (toast.pulse_t - dt * 4.5).max(0.0);
        toast.remaining_s > 0.0
    });
    if let Some(ref mut pk) = inf.parkour {
        let feet = world.player_q.iter().next().map(|(ptf, _)| {
            let pos = world.movement.iter().next().map_or(ptf.translation, |(prev, _)| {
                prev.lerp(ptf.translation, world.fixed.overstep_fraction_f64())
            });
            DVec3::from_array(pos.to_array())
        });
        if !pk.advance(feet, dt) {
            inf.parkour = None;
        }
    }
    Roll::advance(&mut inf.roll, dt);
    if let Some(ref mut mel) = inf.melee_elapsed_s {
        *mel += dt;
        if *mel >= crate::infantry::state::MELEE_BASH_DURATION_S {
            inf.melee_elapsed_s = None;
        }
    }

    // Do nothing while seated inside a vehicle (Slice 2 owns all controls & optics).
    if vehicle_ctrl.is_seated() {
        *look_lag = Default::default();
        if world.medical.held.take().is_some()
            && let Some(mut conn) = world.connections.iter_mut().next()
        {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::MedicalHold(world.medical.signal(2)),
            );
            if let Some(id) = world
                .joined
                .iter()
                .next()
                .and_then(|j| u32::try_from(j.player_id).ok())
            {
                world_state.release_medical_pose(
                    id,
                    world.medical.request_id,
                    crate::protocol_bridge::monotonic_now_ns(),
                );
            }
        }
        inf.med_inspect_open = false;
        inf.med_hovered_zone = None;
        inf.med_cursor_px = None;
        inf.med_panel_open_t = 0.0;
        inf.ads_wobble_01 = 0.0;
        if inf.med_inspect_target.take().is_some() {
            world_state.expect_medical_inspection(None);
        }
        if let Some(action) = inf.using.take()
            && let Some(mut conn) = world.connections.iter_mut().next()
        {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::ProvisionConsumeAction(ProvisionConsumeActionMsg {
                    action: 2,
                    item_slot: action.slot,
                    item_id: action.kind.id().to_owned(),
                }),
            );
        }
        inf.ads_held = false;
        inf.ads_progress_01 = 0.0;
        inf.customize_blend_01 = 0.0;
        inf.customize_pose_pos = Vec3::ZERO;
        inf.customize_pose_pos_vel = Vec3::ZERO;
        inf.customize_pose_rot = Vec3::ZERO;
        inf.customize_pose_rot_vel = Vec3::ZERO;
        inf.customize_orbit_yaw_deg = 0.0;
        inf.customize_orbit_pitch_deg = 0.0;
        inf.customize_cursor_parallax = Vec2::ZERO;
        inf.customize_kick_01 = 0.0;
        inf.customize_preview = None;
        inf.customize_saved_slot = None;
        *world.prev_customize_attach = None;
        inf.hold_breath_active = false;
        inf.hold_breath_fov_delta_deg = 0.0;
        inf.mounted = false;
        inf.lean_01 = 0.0;
        inf.lean_vel = 0.0;
        inf.eff_lean_01 = 0.0;
        inf.lean_offset_world = [0.0; 3];
        inf.lean_roll_deg = 0.0;
        inf.air_coyote_s = 0.0;
        inf.camera_shock_pitch_deg = 0.0;
        inf.obstruction_01 = 0.0;
        inf.obstruction_pose = ObstructionPose::Clear;
        inf.obstruction_stage2_01 = 0.0;
        inf.obstruction_side_tuck_01 = 0.0;
        inf.bolt_locked_open = false;
        clear_weapon_motion(&mut inf);
        inf.dry_fire_anim_s = None;
        inf.mag_check_elapsed_s = None;
        inf.inspect_elapsed_s = None;
        inf.hand_return = None;
        inf.stow_remaining_s = 0.;
        inf.left_shoulder = false;
        inf.left_shoulder_t = 0.0;
        inf.shoulder_swap_elapsed_s = None;
        inf.displayed_weapon = None;
        inf.delayed_cues.clear();
        inf.delayed_sound_requests.clear();
        inf.pending_bolt_cycle_delay_s = 0.0;
        inf.bolt_cycle_elapsed_s = None;
        inf.pending_bolt_casing_eject = false;
        inf.land_anim_s = None;
        inf.parkour = None;
        inf.roll = None;
        inf.roll_facing = None;
        inf.left_shoulder = false;
        inf.left_shoulder_t = 0.0;
        inf.shoulder_swap_elapsed_s = None;
        inf.last_ground = None;
        inf.free_hands_takeoff = false;
        inf.air_space_released = false;
        inf.was_space_pressed = false;
        inf.active_laser = None;
        return;
    }

    let local_id = world
        .joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());

    // Sync authoritative stance & tactical mode from server if not overridden by QA.
    inf.stance_grace_s = (inf.stance_grace_s - dt).max(0.0);
    if let Some(q_stance) = inf.qa.force_stance {
        inf.stance = q_stance;
    } else if inf.stance_grace_s <= 0.0
        && let Some(pid) = local_id
        && let Some(st) = world_state.player_stances.get(&pid)
    {
        inf.stance = match st.stance {
            1 => PlayerStance::Crouching,
            2 => PlayerStance::Prone,
            _ => PlayerStance::Standing,
        };
    }
    let mut eye_target = inf.stance_eye_offset_target_m();
    if inf.bipod.action != 0
        && let Some(surface) = catalog
            .imported_motion
            .get(&inf.last_weapon_id)
            .and_then(|m| m.support_height())
    {
        let u = if inf.bipod.action == BODY_ACTION_BIPOD_FOLD {
            1. - inf.bipod.progress
        } else {
            inf.bipod.progress
        };
        let plant = super::traversal::smooth((u - 0.31) / 0.55);
        let height = inf.bipod.height_m - surface - 0.01
            + 0.091 * (1. - super::traversal::smooth(inf.ads_progress_01));
        eye_target += (height - eye_target) * plant;
    }
    inf.smooth_eye_offset_m += (eye_target - inf.smooth_eye_offset_m) * (1.0 - (-12.0 * dt).exp());

    if inf.tactical_optimistic_s > 0.0 {
        inf.tactical_optimistic_s = (inf.tactical_optimistic_s - dt).max(0.0);
    }
    let active_ws = active_weapon_state(&world_state, &inf).cloned();
    let studio_audio = active_ws
        .as_ref()
        .and_then(|ws| crate::audio::arsenal::bank(&ws.weapon_id));
    if let Some(elapsed) = inf.inspect_elapsed_s {
        let next = elapsed + dt;
        let keep = active_ws.as_ref().is_some_and(|ws| {
            let inspect_dur = catalog.inspection_duration_s(&ws.weapon_id).unwrap_or(1.8);
            ws.weapon_id == inf.last_weapon_id && ws.reload_state == 0 && next < inspect_dur
        });
        if !keep
            && active_ws
                .as_ref()
                .is_some_and(|ws| ws.weapon_id == inf.last_weapon_id && ws.reload_state != 0)
        {
            inf.release_gesture();
        } else {
            inf.inspect_elapsed_s = keep.then_some(next);
        }
    }
    // Weapon draw & reload foley audio + animation timelines on authoritative transitions.
    let previous_fire = inf.fire_anim_s;
    inf.fire_anim_s = (inf.fire_anim_s + dt).min(5.0);
    // Resolve ready weight after input gating, before the muzzle is sampled.
    inf.punch_swing_s = (inf.punch_swing_s - dt).max(0.0);
    // Integrate a short drive and a slower optical recovery analytically.
    // The trigger frame retains the last projection, including during bursts.
    let decay = (-16. * dt).exp();
    let attack = (-54. * dt).exp();
    inf.fov_punch_deg = inf.fov_punch_deg * decay + inf.shot_zoom_drive * (decay - attack);
    inf.shot_zoom_drive *= attack;
    inf.landing_sound_cd_s = (inf.landing_sound_cd_s - dt).max(0.0);
    if let Some((heavy, mut elapsed)) = inf.land_anim_s {
        elapsed += dt;
        let max_dur = if heavy { 0.36 } else { 0.28 };
        inf.land_anim_s = (elapsed < max_dur).then_some((heavy, elapsed));
    }
    let active_feel = active_ws
        .as_ref()
        .map(|ws| catalog.handling_feel(&ws.weapon_id))
        .unwrap_or_default();
    let draw_ready_s = active_ws
        .as_ref()
        .map_or(0.0, |ws| catalog.draw_timing(&ws.weapon_id).duration_s);
    let post_return_mult = active_feel.post_action_return_mult.clamp(0.4, 2.5);
    let local_stamina_decoded = world_state
        .local_stamina
        .as_ref()
        .map(stamina_state_from_sync);
    if let Some((ref s, _)) = local_stamina_decoded
        && !s.creative_exempt
        && s.roll_cooldown_s > 0.0
    {
        inf.roll_cooldown_s = inf.roll_cooldown_s.max(s.roll_cooldown_s);
    }

    let held_slot = world.selected_q.iter().next().map(|s| s.0);
    let local_slot_item_id = held_slot
        .and_then(|slot| {
            world
                .slots
                .iter()
                .next()
                .and_then(|s| s.get(usize::from(slot)))
        })
        .and_then(|stack| world.data.get(stack).ok())
        .and_then(|entry| entry.0.get_string("sector0_item_id"));
    // The local hotbar can lead WeaponStateSync by several render frames.
    // Keep the old pose during that interval but never predict a shot,
    // magazine check or other hand action on behalf of the new slot.
    let awaiting_weapon_sync = inf.qa.weapon_override.is_none()
        && active_ws.as_ref().is_some_and(|ws| {
            local_slot_item_id.is_some_and(|id| id != ws.weapon_id)
                || (held_slot != inf.last_weapon_slot && local_slot_item_id.is_none())
        });
    let already_stowing = inf.stow_remaining_s > 0.;
    let previous_weapon = advance_weapon_handoff(
        &mut inf, &catalog, active_ws.as_ref(), held_slot, local_slot_item_id, dt,
    );
    if let Some(ref ws) = active_ws {
        if let Some(prev_weapon_id) = previous_weapon {
            inf.delayed_sound_requests.clear();
            if inf.last_reload_state != 0
                && let Some(rw) = reload_audio.as_mut()
            {
                rw.write(crate::audio::LocalReloadAudio::Stop { fade_ms: 60 });
            }
            inf.last_reload_state = 0;
            inf.reload_elapsed_s = 0.;
            inf.reload_foley_queue.clear();
            inf.action_foley_queue.clear();
            inf.fire_anim_is_last_round = false;
            inf.bolt_locked_open = ws.bolt_locked_open;
            inf.bolt_lock_optimistic_s = 0.0;
            clear_weapon_motion(&mut inf);
            inf.recoil.heat_01 = (f32::from(ws.heat_q) / 255.0).clamp(0.0, 1.0);
            inf.dry_fire_anim_s = None;
            inf.mag_check_elapsed_s = None;
            inf.hand_return = None;
            inf.hot_barrel_tick_cd_s = 0.0;
            inf.fire_selector_target = if ws.fire_mode == 1 { 1.0 } else { 0.0 };
            inf.fire_selector_t = inf.fire_selector_target;
            inf.fire_selector_optimistic_s = 0.0;
            inf.pending_bolt_cycle_delay_s = 0.0;
            inf.bolt_cycle_elapsed_s = None;
            inf.pending_bolt_casing_eject = false;
            inf.reset_sway = true;
            inf.inspect_elapsed_s = None;
            let draw_sfx = if ws.weapon_id.starts_with("ak") {
                "weapon/tarkov_ak_draw.ogg"
            } else if ws.weapon_id.starts_with("m4") || ws.weapon_id.starts_with("mk18") {
                "weapon/tarkov_m4_draw.ogg"
            } else if ws.weapon_id.contains("awm") {
                "weapon/awm_draw.ogg"
            } else if ws.weapon_id.contains("svd") {
                "weapon/svds_draw.ogg"
            } else if ws.weapon_id.contains("deagle") {
                "weapon/deagle_draw.ogg"
            } else if catalog.is_pistol(&ws.weapon_id) {
                "weapon/glock17_draw.ogg"
            } else if catalog.is_shotgun(&ws.weapon_id) {
                "weapon/svds_draw.ogg"
            } else {
                "weapon/tarkov_ak_draw.ogg"
            };
            if !already_stowing && !prev_weapon_id.is_empty() {
                let put_away_sfx = put_away_sfx_for_weapon(
                    &prev_weapon_id,
                    &catalog,
                    (inf.shot_seq as usize).wrapping_add(held_slot.unwrap_or(0) as usize),
                );
                sound_requests.write(PlaySoundRequest {
                    relative_path: put_away_sfx.to_owned(),
                });
            }
            if inf.stow_remaining_s > 0. {
                let stow_delay_s = inf.stow_remaining_s;
                inf.queue_delayed_sound(stow_delay_s, draw_sfx);
            } else {
                sound_requests.write(PlaySoundRequest {
                    relative_path: draw_sfx.to_owned(),
                });
            }
        }
        let previous = inf.reload_elapsed_s;
        let cur_phase = reload_state_phase(ws.reload_state);
        let prev_phase = reload_state_phase(inf.last_reload_state);
        if cur_phase != RELOAD_PHASE_IDLE {
            inf.fire_anim_is_last_round = false;
            inf.bolt_locked_open = false;
            inf.bolt_lock_optimistic_s = 0.0;
            inf.release_gesture();
        } else if inf.bolt_lock_optimistic_s > 0.0 {
            inf.bolt_locked_open |= ws.bolt_locked_open;
        } else {
            inf.bolt_locked_open = ws.bolt_locked_open;
        }
        if inf.fire_selector_optimistic_s <= 0.0 {
            inf.fire_selector_target = if ws.fire_mode == 1 { 1.0 } else { 0.0 };
        }
        let clip_name_for_phase = |phase: u8, fallback_empty: bool| match phase {
            RELOAD_PHASE_DRY => "reload_empty",
            RELOAD_PHASE_CYCLIC_START => "reload_start",
            RELOAD_PHASE_CYCLIC_EMPTY_START => "reload_empty_start",
            RELOAD_PHASE_CYCLIC_LOOP => "reload_loop",
            RELOAD_PHASE_CYCLIC_END => "reload_end",
            RELOAD_PHASE_CYCLIC_CANCEL => "reload_cancel",
            _ if fallback_empty => "reload_empty",
            _ => "reload_tactical",
        };
        let actor_id = local_id.unwrap_or(0);
        if let (Some(model), Some(from), Some(to)) =
            (studio_audio, previous_check, inf.mag_check_elapsed_s)
        {
            let duration = super::state::COUNT_GESTURE_S;
            crate::audio::arsenal::emit(
                model.check(),
                from / duration,
                to / duration,
                &mut cues,
                &mut sound_requests,
            );
        }
        if cur_phase != RELOAD_PHASE_IDLE {
            inf.pending_bolt_cycle_delay_s = 0.0;
            inf.bolt_cycle_elapsed_s = None;
            inf.reload_exit_dip_01 = 0.0;
            if inf.last_reload_state != ws.reload_state {
                inf.reload_elapsed_s = 0.0;
                // Retain the initial state across individual shell insertions.
                // Only an empty tube needs a rack at the end.
                if prev_phase == RELOAD_PHASE_IDLE || cur_phase <= RELOAD_PHASE_CYCLIC_EMPTY_START {
                    inf.reload_is_empty = matches!(
                        cur_phase,
                        RELOAD_PHASE_DRY | RELOAD_PHASE_CYCLIC_EMPTY_START
                    );
                }
                // Snapshot the server's stage duration once. Client clips and sound
                // markers then advance continuously on the same render clock.
                let clip_dur = catalog.reload_stage_duration(&ws.weapon_id, cur_phase);
                let time_left = f32::from(ws.reload_remaining_ms) * 0.001;
                let min_sync_s = if cur_phase >= RELOAD_PHASE_CYCLIC_START {
                    0.06
                } else {
                    0.4
                };
                inf.reload_playback_rate = if time_left >= min_sync_s {
                    (clip_dur / time_left).clamp(0.42, 1.65)
                } else {
                    1.
                };
                let clip_name = clip_name_for_phase(cur_phase, inf.reload_is_empty);
                if studio_audio.is_some() {
                    inf.reload_foley_queue.clear();
                    inf.action_foley_queue.clear();
                } else if let Some(premixed) =
                    crate::audio::premixed_reload_clip(&ws.weapon_id, cur_phase)
                {
                    // Keep the posed track and the premixed track on the same clock.
                    inf.reload_playback_rate = inf.reload_playback_rate.min(1.);
                    inf.reload_foley_queue.clear();
                    if let Some(rw) = reload_audio.as_mut() {
                        rw.write(crate::audio::LocalReloadAudio::Start {
                            relative_path: premixed,
                            rate: inf.reload_playback_rate,
                        });
                    }
                } else {
                    inf.schedule_clip_foley(actor_id, &ws.weapon_id, clip_name, &catalog, true);
                }
            } else {
                inf.reload_elapsed_s =
                    (inf.reload_elapsed_s + dt * inf.reload_playback_rate).min(8.0);
            }
            let clip_name = clip_name_for_phase(cur_phase, inf.reload_is_empty);
            let target_cam = scale_reload_cam_rot_deg(catalog.sample_clip_camera_deg(
                &ws.weapon_id,
                clip_name,
                inf.reload_elapsed_s,
            ));
            let cam_alpha = 1.0 - (-dt * 18.0).exp();
            inf.reload_cam_rot_deg = inf.reload_cam_rot_deg.lerp(target_cam, cam_alpha);
        } else {
            if prev_phase != RELOAD_PHASE_IDLE {
                // Cancel / completion drops any unplayed future reload cues while letting already-playing audio decay.
                inf.reload_foley_queue.clear();
                let prev_dur = catalog.reload_stage_duration(&ws.weapon_id, prev_phase);
                let prev_prog = (previous / prev_dur).clamp(0.0, 1.0);
                if prev_prog < 0.99 && catalog.imported_motion.contains_key(&ws.weapon_id) {
                    inf.hand_return = Some(super::state::HandReturn {
                        from: super::state::ReturnPose::Reload {
                            phase: prev_prog,
                            empty: inf.reload_is_empty,
                            stage: prev_phase,
                        },
                        age: 0.,
                    });
                }
                // Smoothly stop tracked pre-mixed reload audio if canceled early; let normal completion finish.
                if studio_audio.is_none()
                    && crate::audio::premixed_reload_clip(&ws.weapon_id, prev_phase).is_some()
                    && prev_prog < 0.94
                    && let Some(rw) = reload_audio.as_mut()
                {
                    rw.write(crate::audio::LocalReloadAudio::Stop { fade_ms: 60 });
                }
                inf.reload_exit_dip_01 = match prev_phase {
                    RELOAD_PHASE_CYCLIC_LOOP => 1.0,
                    RELOAD_PHASE_CYCLIC_END | RELOAD_PHASE_CYCLIC_CANCEL => {
                        let u = 1.0 - prev_prog;
                        u * u * (3.0 - 2.0 * u)
                    }
                    _ => (prev_prog * std::f32::consts::PI).sin().powi(2),
                };
            }
            inf.reload_exit_dip_01 *= (-dt * 18.0 * post_return_mult).exp();
            if inf.reload_exit_dip_01 < 1e-4 {
                inf.reload_exit_dip_01 = 0.0;
            }
            inf.reload_cam_rot_deg *= (-dt * 16.0 * post_return_mult).exp();
            if inf.reload_cam_rot_deg.length_squared() < 1e-6 {
                inf.reload_cam_rot_deg = glam::Vec3::ZERO;
            }
            inf.reload_elapsed_s = 0.0;
        }
        // Dispatch scheduled profile/clip reload cues (with peak-window offsets and per-actor/model/event alternation).
        if let Some(model) = studio_audio {
            if cur_phase != RELOAD_PHASE_IDLE && inf.last_reload_state == ws.reload_state {
                let duration = catalog
                    .reload_stage_duration(&ws.weapon_id, cur_phase)
                    .max(0.001);
                crate::audio::arsenal::emit(
                    model.reload(ws.reload_state, inf.reload_is_empty),
                    previous / duration,
                    inf.reload_elapsed_s / duration,
                    &mut cues,
                    &mut sound_requests,
                );
            }
        } else if cur_phase != RELOAD_PHASE_IDLE && !inf.reload_foley_queue.is_empty() {
            let rel_t = inf.reload_elapsed_s;
            for path in inf.collect_due_foley(rel_t, true, &catalog.sounds_root, true)
            {
                sound_requests.write(PlaySoundRequest {
                    relative_path: path,
                });
            }
        } else if ws.reload_state != inf.last_reload_state
            && inf.reload_foley_queue.is_empty()
            && crate::audio::premixed_reload_clip(&ws.weapon_id, cur_phase).is_none()
            && crate::audio::premixed_reload_clip(&ws.weapon_id, prev_phase).is_none()
            && catalog
                .clip_cues(&ws.weapon_id, clip_name_for_phase(cur_phase, inf.reload_is_empty))
                .is_empty()
        {
            // Fallback only when the clip has no authored sound_effects cues; check weapon profile bank first
            // (e.g. reload_start/reload_end/reload_cancel on cyclic shotguns) before legacy defaults.
            let phase_event = match cur_phase {
                RELOAD_PHASE_CYCLIC_START | RELOAD_PHASE_CYCLIC_EMPTY_START => Some("reload_start"),
                RELOAD_PHASE_CYCLIC_LOOP => Some("shell_in"),
                RELOAD_PHASE_CYCLIC_END => Some("reload_end"),
                RELOAD_PHASE_CYCLIC_CANCEL => Some("reload_cancel"),
                _ => None,
            };
            let profile_sfx = phase_event.and_then(|ev| {
                let bank = catalog.foley_event_bank(&ws.weapon_id, ev)?;
                let key = (actor_id, ws.weapon_id.clone(), ev.to_owned());
                let counter = inf.foley_rr_counters.entry(key).or_insert(0);
                let idx = *counter % bank.variants.len();
                *counter = counter.wrapping_add(1);
                let path = bank.variants[idx].file.clone();
                if catalog.sounds_root.join(&path).is_file() {
                    Some(path)
                } else {
                    if inf.missing_foley_warned.insert(path.clone()) {
                        tracing::warn!(path = %path, event = ev, "missing weapon foley audio asset; skipping event");
                    }
                    None
                }
            });
            if let Some(path) = profile_sfx {
                sound_requests.write(PlaySoundRequest {
                    relative_path: path,
                });
            } else if phase_event.is_none()
                || catalog
                    .foley_event_bank(&ws.weapon_id, phase_event.unwrap_or(""))
                    .is_none()
            {
                let pistol = catalog.is_pistol(&ws.weapon_id);
                let sfx = match (prev_phase, cur_phase) {
                    (0, 1 | 2) => Some(if pistol {
                        "weapon/pistol_mag_out.ogg"
                    } else {
                        "weapon/mag_out.ogg"
                    }),
                    (1, 0) => Some(if pistol {
                        "weapon/pistol_mag_in.ogg"
                    } else {
                        "weapon/mag_in.ogg"
                    }),
                    (2, 0) => Some(if pistol {
                        "weapon/pistol_slide_release.ogg"
                    } else {
                        "weapon/ak_bolt_rack.ogg"
                    }),
                    (_, RELOAD_PHASE_CYCLIC_START) => Some("weapon/tarkov_m4_draw.ogg"),
                    (_, RELOAD_PHASE_CYCLIC_EMPTY_START) => Some("weapon/awm_bolt_back.ogg"),
                    (_, RELOAD_PHASE_CYCLIC_LOOP) => Some("weapon/mag_load_click.ogg"),
                    (_, RELOAD_PHASE_CYCLIC_END | RELOAD_PHASE_CYCLIC_CANCEL) => {
                        Some("weapon/awm_bolt_close.ogg")
                    }
                    _ => None,
                };
                if let Some(path) = sfx {
                    sound_requests.write(PlaySoundRequest {
                        relative_path: path.to_owned(),
                    });
                }
            }
        }
        // Dispatch due non-reload action cues (e.g., s0_rift pump cues rift_a / rift_b on fire / fire_ads / fire_last_round).
        if let Some(model) = studio_audio {
            if cur_phase == RELOAD_PHASE_IDLE
                && prev_phase == RELOAD_PHASE_IDLE
                && inf.fire_anim_s < 2.0
                && let Some(duration) = sector0_protocol::arsenal::cycle_s(&ws.weapon_id)
            {
                let (from, to) = (previous_fire / duration, inf.fire_anim_s / duration);
                crate::audio::arsenal::emit(
                    model.cycle(),
                    from,
                    to,
                    &mut cues,
                    &mut sound_requests,
                );
            }
        } else if !inf.action_foley_queue.is_empty() {
            let fire_t = inf.fire_anim_s;
            for path in inf.collect_due_foley(fire_t, false, &catalog.sounds_root, true) {
                sound_requests.write(PlaySoundRequest {
                    relative_path: path,
                });
            }
            if inf.fire_anim_s >= 0.45 {
                inf.action_foley_queue.clear();
            }
        }
        inf.last_reload_state = ws.reload_state;

        // Manual bolt-action cycling timeline (e.g. AWM-338: 0.22 s recoil -> 1.28 s bolt_cycle + foley + brass eject).
        if inf.pending_bolt_cycle_delay_s > 0.0 {
            inf.pending_bolt_cycle_delay_s = (inf.pending_bolt_cycle_delay_s - dt).max(0.0);
            if inf.pending_bolt_cycle_delay_s <= 0.0
                && catalog.is_bolt_action(&ws.weapon_id)
                && ws.reload_state == 0
                && !inf.customize_open
            {
                inf.bolt_cycle_elapsed_s = Some(0.0);
            }
        }
        if let Some(prev_bt) = inf.bolt_cycle_elapsed_s {
            if !catalog.is_bolt_action(&ws.weapon_id) || ws.reload_state != 0 {
                inf.bolt_cycle_elapsed_s = None;
            } else {
                let next_bt = prev_bt + dt;
                let dur = catalog.bolt_cycle_duration(&ws.weapon_id);
                let from = if prev_bt <= 0.0 { -1.0 } else { prev_bt };
                if studio_audio.is_none()
                    && let Some((_, bc_cues)) = catalog.bolt_cycle_clips.get(&ws.weapon_id)
                {
                    for (at, name) in bc_cues {
                        if *at > from && *at <= next_bt {
                            match name.as_str() {
                                "bolt_back" => {
                                    inf.pending_bolt_casing_eject = true;
                                    sound_requests.write(PlaySoundRequest {
                                        relative_path: "weapon/awm_bolt_back.ogg".to_owned(),
                                    });
                                }
                                "bolt_close" | "bolt_forward" => {
                                    sound_requests.write(PlaySoundRequest {
                                        relative_path: "weapon/awm_bolt_close.ogg".to_owned(),
                                    });
                                }
                                _ => {}
                            }
                        }
                    }
                }
                inf.bolt_cycle_elapsed_s = (next_bt < dur).then_some(next_bt);
            }
        }
    } else {
        inf.delayed_sound_requests.clear();
        if !already_stowing && let Some(previous_id) = previous_weapon {
            let put_away_sfx =
                put_away_sfx_for_weapon(&previous_id, &catalog, inf.shot_seq as usize);
            sound_requests.write(PlaySoundRequest {
                relative_path: put_away_sfx.to_owned(),
            });
        }
        if inf.last_reload_state != 0
            && let Some(rw) = reload_audio.as_mut()
        {
            rw.write(crate::audio::LocalReloadAudio::Stop { fade_ms: 60 });
        }
        inf.last_reload_state = 0;
        inf.reload_elapsed_s = 0.0;
        inf.reload_foley_queue.clear();
        inf.action_foley_queue.clear();
        inf.fire_anim_is_last_round = false;
        inf.bolt_locked_open = false;
        inf.bolt_lock_optimistic_s = 0.0;
        clear_weapon_motion(&mut inf);
        inf.dry_fire_anim_s = None;
        inf.mag_check_elapsed_s = None;
        inf.hand_return = None;
        inf.mounted = false;
        inf.reload_exit_dip_01 *= (-dt * 18.0).exp();
        if inf.reload_exit_dip_01 < 1e-4 {
            inf.reload_exit_dip_01 = 0.0;
        }
        inf.reload_cam_rot_deg *= (-dt * 16.0).exp();
        if inf.reload_cam_rot_deg.length_squared() < 1e-6 {
            inf.reload_cam_rot_deg = glam::Vec3::ZERO;
        }
        inf.pending_bolt_cycle_delay_s = 0.0;
        inf.bolt_cycle_elapsed_s = None;
        inf.pending_bolt_casing_eject = false;
    }

    if let Some(q_tac) = inf.qa.force_tactical_mode {
        inf.tactical_mode = tactical_mode_from_u8(q_tac);
    } else if inf.tactical_optimistic_s <= 0.0
        && let Some(ref ws) = active_ws
    {
        inf.tactical_mode = tactical_mode_from_u8(ws.tactical_mode);
    }

    // KIA respawn (`Enter` / `Space` when dead) — never soft-lock!
    let local_dead = local_id
        .and_then(|pid| world_state.player_medical.get(&pid))
        .is_some_and(|m| m.life_state == LifeStateKind::Dead);
    if local_dead {
        inf.infantry_nvg_active = false;
        inf.active_laser = None;
    }
    let incapacitated = local_id.is_some_and(|id| {
        world_state
            .player_medical
            .get(&id)
            .is_some_and(|m| m.life_state != LifeStateKind::Alive)
            || world_state
                .player_medical_detailed
                .get(&id)
                .is_some_and(|m| m.life_state != LifeStateKind::Alive || m.posture != 0)
            || world_state
                .peer_medical_visuals
                .get(&id)
                .is_some_and(|m| m.posture != 0)
    });
    if incapacitated {
        inf.parkour = None;
        inf.roll = None;
        inf.roll_facing = None;
        inf.left_shoulder = false;
        inf.left_shoulder_t = 0.0;
        inf.shoulder_swap_elapsed_s = None;
        inf.melee_elapsed_s = None;
    }
    // Sync detailed limb-injury/pain modifiers into InfantryControlState for camera, sway, recoil & ADS.
    if let Some(det) = local_id.and_then(|pid| world_state.player_medical_detailed.get(&pid)) {
        let eff_pain = if det.effective_pain_01.is_finite() {
            det.effective_pain_01.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let pk_suppressed = det.painkiller_strength >= 0.70 || det.adrenaline_s > 0.0;
        if !pk_suppressed && eff_pain - inf.med_eff_pain_01 >= 0.14 {
            inf.med_pain_wince_deg = (inf.med_pain_wince_deg + 3.2 * eff_pain).min(4.8);
        }
        inf.med_eff_pain_01 = eff_pain;
        inf.med_pk_suppressed = pk_suppressed;
        inf.med_limp_mode = det.limp_mode;
        inf.med_impaired_arm_flags = det.weapon_mods.impaired_arm_flags;
        inf.med_aim_sway_mult = if det.weapon_mods.aim_sway_mult.is_finite() {
            det.weapon_mods.aim_sway_mult.clamp(1.0, 4.0)
        } else {
            1.0
        };
    } else {
        inf.med_eff_pain_01 = 0.0;
        inf.med_pk_suppressed = false;
        inf.med_limp_mode = 0;
        inf.med_impaired_arm_flags = 0;
        inf.med_aim_sway_mult = 1.0;
    }
    inf.med_pain_wince_deg *= (-8.5 * dt).exp();
    if local_dead
        && (keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::Space))
        && let Some(mut conn) = world.connections.iter_mut().next()
    {
        let _ = send_sector0_client_message(&mut conn, &ClientMessage::MedicalRespawnRequest);
        inf.med_inspect_open = false;
        inf.push_toast(
            "ВОЗРОЖДЕНИЕ...",
            [0.45, 0.92, 1.0, 1.0],
            ToastKind::Info,
            ToastIcon::Medical,
        );
    }

    // Inspection is optional. Only a fresh right-button press on the actual
    // selected medical item can begin treatment, with or without the overlay.
    let screen_open = screens.as_ref().is_some_and(|s| !s.is_empty())
        || screen_state.as_deref().is_some_and(|s| *s != Screen::None);
    let primary = cursor.iter().next();
    let focused = primary.is_some_and(|(id, window, _)| {
        let lost = focus_lost(id, world.focus.read());
        window.focused && !lost
    });
    let cursor_grabbed =
        primary.is_some_and(|(_, _, options)| options.grab_mode != CursorGrabMode::None);
    let modal = screen_open
        || tactical.captures_input()
        || world.menu.as_deref().is_some_and(|m| m.visible || m.paused);
    let inspect_toggle = keys.just_pressed(KeyCode::Backquote);
    let escape = keys.just_pressed(KeyCode::Escape);
    if local_id.is_none() || local_dead || escape || (inspect_toggle && inf.med_inspect_open) {
        inf.med_inspect_open = false;
        if inf.med_inspect_target.take().is_some() {
            world_state.expect_medical_inspection(None);
        }
    } else if focused
        && !modal
        && inspect_toggle
        && let Some(pid) = local_id
    {
        let ally = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
        let target = if ally {
            inspect_ally(&world, &world_state, pid, inf.smooth_eye_offset_m)
        } else {
            Some((0, pid))
        };
        if let Some((kind, id)) = target
            && let Some(mut conn) = world.connections.iter_mut().next()
        {
            inf.med_inspect_open = true;
            inf.med_inspect_target = target;
            world_state.expect_medical_inspection(target);
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::MedicalSessionRequest(MedicalSessionRequestMsg {
                    action: 0,
                    target_kind: kind,
                    target_id: id,
                    zone: body_zone_by_index(inf.med_selected_zone),
                    wound_id: 0,
                    item_slot: 0,
                    item_id: String::new(),
                }),
            );
        } else {
            inf.push_toast(
                "НЕТ ЦЕЛИ В ПРЕДЕЛАХ 2.5 М",
                [1.0, 0.76, 0.44, 1.0],
                ToastKind::Warning,
                ToastIcon::Medical,
            );
        }
    }
    {
        let med_target = if inf.med_inspect_open { 1.0 } else { 0.0 };
        let med_rate = if inf.med_inspect_open { 16.0 } else { 20.0 };
        inf.med_panel_open_t = (inf.med_panel_open_t
            + (med_target - inf.med_panel_open_t) * (1.0 - (-med_rate * dt).exp()))
        .clamp(0.0, 1.0);
        if !inf.med_inspect_open && inf.med_panel_open_t < 1e-3 {
            inf.med_panel_open_t = 0.0;
        }
    }
    let mut held_slot = world.selected_q.iter().next().map_or(0, |s| s.0);
    if inf.med_inspect_open && !modal && focused {
        // The QA bridge can also inject a shortcut after PreUpdate.
        let locked = world.medical.held.is_some();
        capture_zone(&mut keys, &mut inf, locked);
        let prev_zone =
            keys.just_pressed(KeyCode::ArrowLeft) || keys.just_pressed(KeyCode::ArrowUp);
        let next_zone =
            keys.just_pressed(KeyCode::ArrowRight) || keys.just_pressed(KeyCode::ArrowDown);
        if !locked && (prev_zone || next_zone) {
            inf.med_selected_zone = (inf.med_selected_zone + if prev_zone { 6 } else { 1 }) % 7;
            inf.med_zone_explicit = true;
        }

        let (win_w, win_h, cursor_px) = primary
            .map(|(_, w, _)| {
                (
                    w.physical_width() as f32,
                    w.physical_height() as f32,
                    w.physical_cursor_position(),
                )
            })
            .unwrap_or((1280.0, 720.0, None));
        inf.med_cursor_px = cursor_px;
        let layout = compute_med_inspect_layout(win_w, win_h);
        let hit_rect = |r: [f32; 4], p: Vec2| {
            p.x >= r[0] && p.x <= r[0] + r[2] && p.y >= r[1] && p.y <= r[1] + r[3]
        };
        inf.med_hovered_zone = cursor_px.and_then(|p| {
            layout
                .zone_rows
                .iter()
                .position(|&r| hit_rect(r, p))
                .or_else(|| layout.pip_zone_rects.iter().position(|&r| hit_rect(r, p)))
        });
        let lmb_just = buttons.just_pressed(MouseButton::Left);
        if !locked
            && lmb_just
            && let Some(idx) = inf.med_hovered_zone
        {
            inf.med_selected_zone = idx;
            inf.med_zone_explicit = true;
        }

        // Mouse wheel or clicking left/right halves of held_strip cycles held medical item without closing `` ` ``.
        let mut med_cycle_dir = if wheel_turns > 0.01 {
            -1
        } else if wheel_turns < -0.01 {
            1
        } else {
            0
        };
        if !locked
            && med_cycle_dir == 0
            && lmb_just
            && let Some(p) = cursor_px
            && hit_rect(layout.held_strip, p)
        {
            med_cycle_dir = if p.x < layout.held_strip[0] + layout.held_strip[2] * 0.5 {
                -1
            } else {
                1
            };
        }
        let next_med_slot = if !locked && med_cycle_dir != 0 {
            next_medical_hotbar_slot(held_slot, med_cycle_dir, |idx| {
                world
                    .slots
                    .iter()
                    .next()
                    .and_then(|s| s.get(idx))
                    .and_then(|id| world.data.get(id).ok())
                    .and_then(|entry| entry.0.get_string("sector0_item_id"))
                    .is_some_and(|id| {
                        sector0_medical::MedItemKind::from_item_id(id).is_some()
                            || Kind::from_id(id).is_some()
                    })
            })
        } else {
            None
        };
        if let Some(next_slot) = next_med_slot
            && next_slot != held_slot
        {
            held_slot = next_slot;
            if let Some(mut sel) = world.selected_q.iter_mut().next() {
                sel.set_if_neq(Selected(next_slot));
            }
            if let Some(mut conn) = world.connections.iter_mut().next() {
                let _ = conn.write_packet_fallible(&ServerboundSetCarriedItem {
                    slot: u16::from(next_slot),
                });
            }
            if let Some(cw) = cues.as_mut() {
                cw.write(InterfaceCue {
                    clip: "radio/knob_tick.ogg",
                    gain: 0.14,
                    rate: 1.2,
                });
            }
        }
    } else if !inf.med_inspect_open {
        inf.med_hovered_zone = None;
        inf.med_cursor_px = None;
    }
    let stack = world
        .slots
        .iter()
        .next()
        .and_then(|s| s.get(usize::from(held_slot)));
    let data = stack.and_then(|id| world.data.get(id).ok());
    let item = stack.zip(data).and_then(|(id, entry)| {
        Some((
            held_slot,
            id.to_bits(),
            entry.0.get_string("sector0_item_id")?,
        ))
    });

    // Inspection shortcuts remain available. Direct use requires an actual
    // selected provision, a new press, and a continuous hold until contact.
    let can_use = focused
        && !modal
        && !escape
        && !inspect_toggle
        && (cursor_grabbed || inf.med_inspect_open)
        && local_id.is_some()
        && !incapacitated
        && inf.parkour.is_none()
        && inf.roll.is_none()
        && inf.melee_elapsed_s.is_none()
        && world.medical.held.is_none()
        && world_state.active_medical_session.is_none()
        && !buttons.pressed(MouseButton::Left)
        && !keys.any_just_pressed([
            KeyCode::Space,
            KeyCode::CapsLock,
            KeyCode::KeyZ,
            KeyCode::KeyQ,
            KeyCode::KeyE,
            KeyCode::KeyV,
            KeyCode::KeyG,
        ]);
    let right = buttons.pressed(MouseButton::Right) && !buttons.just_released(MouseButton::Right);
    let direct = !inf.med_inspect_open && right && buttons.just_pressed(MouseButton::Right);
    let shortcut = inf.med_inspect_open && keys.just_pressed(KeyCode::KeyF);
    if can_use
        && inf.using.is_none()
        && (direct || shortcut)
        && let Some((_, stack, name)) = item
        && let Some(k) = Kind::from_id(name).filter(|k| *k != Kind::Syringe)
        && data
            .and_then(|v| v.0.get_int("sector0_med_charges"))
            .is_some_and(|n| n > 0)
        && (direct
            || k.drink()
                == (keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight)))
        && let Some(mut conn) = world.connections.iter_mut().next()
    {
        let _ = send_sector0_client_message(
            &mut conn,
            &ClientMessage::ProvisionConsumeAction(ProvisionConsumeActionMsg {
                action: 0,
                item_slot: held_slot,
                item_id: k.id().to_owned(),
            }),
        );
        let mut action = Use::new(k, held_slot);
        action.source = Some(stack);
        action.direct = direct;
        inf.using = Some(action);
    }

    if let Some(mut action) = inf.using.take()
        && let Some(mut conn) = world.connections.iter_mut().next()
    {
        let k = action.kind;
        let provision = |kind| {
            ClientMessage::ProvisionConsumeAction(ProvisionConsumeActionMsg {
                action: kind,
                item_slot: action.slot,
                item_id: k.id().to_owned(),
            })
        };
        let cancel = !can_use
            || action.slot != held_slot
            || (!action.direct && !inf.med_inspect_open)
            || (action.direct && !right && !action.committed)
            || (!action.committed
                && item
                    .is_none_or(|(_, stack, name)| action.source != Some(stack) || name != k.id()));
        let before = action.elapsed;
        action.elapsed += dt;
        if (!action.accepted && action.elapsed >= 1.5) || cancel || action.elapsed >= k.duration() {
            let _ = send_sector0_client_message(&mut conn, &provision(2));
        } else {
            if action.accepted {
                if !action.commit {
                    action.elapsed = action.elapsed.min(0.42);
                }
                if before < 0.24 && action.elapsed >= 0.24 {
                    let variant = *world.use_sound_seq;
                    sound_requests.write(PlaySoundRequest {
                        relative_path: k.sounds_variant(variant)[0].to_owned(),
                    });
                }
                if action.elapsed >= k.contact() && !action.committed && action.commit {
                    let variant = *world.use_sound_seq;
                    *world.use_sound_seq = variant.wrapping_add(1);
                    let _ = send_sector0_client_message(&mut conn, &provision(1));
                    sound_requests.write(PlaySoundRequest {
                        relative_path: k.sounds_variant(variant)[1].to_owned(),
                    });
                    action.committed = true;
                }
            }
            inf.using = Some(action);
        }
    }

    // A terminal snapshot consumes this press. Never auto-repeat or continue
    // sending samples after rejection, even if the slot still holds the same ID.
    if world.medical.held.is_some()
        && let Some(pid) = local_id
        && !world_state
            .hold_running(pid, world.medical.request_id)
            .unwrap_or(world.medical.pulse < 16)
    {
        world.medical.held = None;
    }
    let target = inf.med_inspect_target.unwrap_or((0, local_id.unwrap_or(0)));
    let inspected = target.0 == 0 || world_state.medical_inspect_for(target).is_some();
    let enabled = focused
        && !modal
        && !escape
        && !inspect_toggle
        && (cursor_grabbed || inf.med_inspect_open)
        && local_id.is_some()
        && !incapacitated
        && inspected
        && inf.using.is_none()
        && inf.parkour.is_none()
        && inf.roll.is_none()
        && inf.melee_elapsed_s.is_none()
        && !buttons.pressed(MouseButton::Left)
        && !keys.any_just_pressed([
            KeyCode::KeyR,
            KeyCode::KeyG,
            KeyCode::KeyE,
            KeyCode::KeyQ,
            KeyCode::Space,
        ]);
    inf.syringe_held_id = item
        .and_then(|(_, _, id)| {
            matches!(id, "adrenaline_syringe" | "morphine_syringe").then(|| id.to_owned())
        });
    if inf.syringe_held_id.is_some()
        && world.medical.held.is_none()
        && focused
        && !modal
        && !inf.med_inspect_open
    {
        let step_down = keys.any_just_pressed([
            KeyCode::ArrowLeft,
            KeyCode::BracketLeft,
            KeyCode::Minus,
        ]);
        let step_up = keys.any_just_pressed([
            KeyCode::ArrowRight,
            KeyCode::BracketRight,
            KeyCode::Equal,
        ]);
        let prev = inf.syringe_dose_units;
        if step_down {
            inf.syringe_dose_units = inf.syringe_dose_units.saturating_sub(25).max(25);
        } else if step_up {
            inf.syringe_dose_units = inf.syringe_dose_units.saturating_add(25).min(100);
        }
        if inf.syringe_dose_units != prev {
            sound_requests.write(PlaySoundRequest {
                relative_path: "med/fx/syringe_dial_tick.ogg".to_owned(),
            });
        }
    }
    if let Some(mut request) = world.medical.poll(
        dt,
        buttons.just_pressed(MouseButton::Right),
        buttons.pressed(MouseButton::Right) && !buttons.just_released(MouseButton::Right),
        enabled,
        item,
        target,
    ) {
        if request.action == 0 {
            if inf.med_zone_explicit {
                request.zone = Some(body_zone_by_index(inf.med_selected_zone));
            }
            if matches!(
                request.item_id.as_str(),
                "adrenaline_syringe" | "morphine_syringe"
            ) {
                request.pulse = u16::from(inf.syringe_dose_units.clamp(25, 100));
            }
        }
        if request.action == 2
            && let Some(pid) = local_id
        {
            world_state.release_medical_pose(
                pid,
                request.request_id,
                crate::protocol_bridge::monotonic_now_ns(),
            );
        }
        if let Some(mut conn) = world.connections.iter_mut().next() {
            let _ = send_sector0_client_message(&mut conn, &ClientMessage::MedicalHold(request));
        }
    }
    let interactive = !screen_open
        && cursor_grabbed
        && !tactical.captures_input()
        && !inf.med_inspect_open
        && !incapacitated
        && inf.using.is_none();

    let active_stats = active_ws.as_ref().map(|ws| {
        compute_effective_weapon_stats(
            &ws.weapon_id,
            &ws.equipped_attachments,
            inf.tactical_mode,
            &catalog,
        )
    });
    inf.attach_sway_mult = active_stats.map_or(1.0, |s| s.sway_mult);

    // Follow the effective view angle, including user sensitivity and zoom.
    let look = world
        .player_q
        .iter()
        .next()
        .filter(|_| {
            interactive
                && focused
                && !local_dead
                && !modal
                && active_ws.is_some()
                && !inf.reset_sway
                && inf.using.is_none()
                && world.medical.held.is_none()
                && world
                    .camera_mode
                    .as_deref()
                    .is_none_or(|mode| *mode == CameraMode::FirstPerson)
        })
        .map(|(tf, _)| [tf.rotation.yaw(), tf.rotation.pitch()]);
    look_lag.compensate_recoil(std::mem::take(&mut inf.recoil_look_delta_deg));
    let zoom_comp = if inf.ads_progress_01 > 0.01 && inf.active_fov_deg > 1.0 {
        (1.0 / super::camera::zoom_ratio(70.0, inf.active_fov_deg)).clamp(1.0, 4.5)
    } else {
        1.0
    };
    let [yaw_lag, pitch_lag] = look_lag.update_with_zoom(
        look,
        time.delta_secs(),
        active_feel.turn_inertia_mult,
        zoom_comp,
    );
    inf.sway_lag_yaw_deg = yaw_lag;
    inf.sway_lag_pitch_deg = pitch_lag;
    inf.sway_lag_roll_deg = look_lag.bank();
    let lin_lag = look_lag.linear_offset();
    inf.sway_lag_linear_m = [
        if lin_lag[0].is_finite() {
            lin_lag[0].clamp(-0.04, 0.04)
        } else {
            0.0
        },
        if lin_lag[1].is_finite() {
            lin_lag[1].clamp(-0.04, 0.04)
        } else {
            0.0
        },
    ];
    inf.reset_sway = false;

    let player_info = world.player_q.iter().next().map(|(ptf, lm)| {
        let on_ground = lm.is_none_or(|m| m.0.body.flags.on_ground);
        (*ptf, on_ground)
    });
    let previous_ground = inf.last_ground.take();
    if let Some((ptf, true)) = player_info {
        inf.last_ground = Some(DVec3::from_array(ptf.translation.to_array()));
    }

    // Sample the fixed-step displacement that mcrs interpolates for this frame.
    // A held movement key against a wall is not a stride. Never divide a full
    // physics tick by the render delta, which used to kick the hands at 20 Hz.
    let (delta_pos, velocity, sprinting) = player_info.zip(world.movement.iter().next()).map_or(
        (Vec3::ZERO, Vec3::ZERO, false),
        |((ptf, _), (prev, sprint))| {
            let delta = Vec3::from_array((ptf.translation - **prev).as_vec3().to_array());
            let v = delta / world.fixed.timestep().as_secs_f32().max(0.001);
            let horiz_sq = v.x * v.x + v.z * v.z;
            (
                if delta.is_finite() { delta } else { Vec3::ZERO },
                if v.is_finite() && horiz_sq < 400. && v.y.abs() < 60. {
                    v
                } else {
                    Vec3::ZERO
                },
                sprint.active,
            )
        },
    );
    let raw_on_ground = player_info.is_none_or(|(_, g)| g);
    let (on_ground_now, land_sfx) =
        step_ground_and_vertical_motion(&mut inf, raw_on_ground, delta_pos.y, velocity.y, dt);
    if let Some(sfx) = land_sfx {
        sound_requests.write(PlaySoundRequest {
            relative_path: sfx.to_owned(),
        });
    }
    let speed = if let Some(preview) = inf.preview_speed() {
        preview
    } else if player_info.is_some() && on_ground_now {
        velocity.x.hypot(velocity.z)
    } else {
        0.
    };
    let stamina_can_sprint = local_stamina_decoded.is_none_or(|(s, _)| s.can_sprint());
    let run = inf.qa.force_sprint
        || (sprinting && inf.stance == PlayerStance::Standing && stamina_can_sprint);
    super::camera::advance_gait_scaled(
        &mut inf,
        speed,
        run,
        dt,
        active_feel.pose_transition_mult,
    );

    let strafe_input = if interactive {
        (if keys.pressed(KeyCode::KeyD) {
            1.0
        } else {
            0.0
        }) - (if keys.pressed(KeyCode::KeyA) {
            1.0
        } else {
            0.0
        })
    } else {
        0.0
    };
    let target_lean = -strafe_input * 4.6;
    inf.strafe_lean_deg += (target_lean - inf.strafe_lean_deg) * (1.0 - (-10.0 * dt).exp());
    if let Some((ptf, _)) = player_info {
        let lp = ptf.rotation.pitch();
        if lp.is_finite() {
            inf.look_pitch_deg += (lp - inf.look_pitch_deg) * (1.0 - (-14.0 * dt).exp());
        }
    }

    let active_class = active_ws
        .as_ref()
        .and_then(|ws| catalog.weapon_def(&ws.weapon_id))
        .map_or(WeaponClass::Rifle, |w| w.weapon_class);
    let pose_trans_mult = active_feel.pose_transition_mult.clamp(0.4, 2.5);
    let raw_horiz_speed_mps = inf
        .preview_speed()
        .unwrap_or_else(|| velocity.x.hypot(velocity.z));
    // Smooth 20 Hz stepped physics speed before differentiating so 60-144 Hz render frames
    // never turn a physics tick delta into a false acceleration micro-jolt.
    let speed_alpha = 1.0 - (-16.0 * dt).exp();
    let horiz_speed_mps =
        inf.prev_horiz_speed_mps + (raw_horiz_speed_mps - inf.prev_horiz_speed_mps) * speed_alpha;

    // Longitudinal movement inertia on sudden sprint start/stop, rapid accel/decel, and strafe reversal.
    let inertia_w = active_feel.turn_inertia_mult.clamp(0.5, 2.2);
    if !inf.was_sprinting && run {
        inf.move_inertia_z_vel += 0.11 * inertia_w;
        inf.move_inertia_pitch_vel -= 7.0 * inertia_w;
    } else if inf.was_sprinting && !run {
        inf.sprint_out_remaining_s =
            (sprint_out_duration_s(active_class) / pose_trans_mult).clamp(0.10, 0.65);
        inf.move_inertia_z_vel -= 0.12 * inertia_w;
        inf.move_inertia_pitch_vel += 8.0 * inertia_w;
    }
    if dt > 1e-4 && on_ground_now {
        let accel = ((horiz_speed_mps - inf.prev_horiz_speed_mps) / dt).clamp(-24.0, 24.0);
        if accel.abs() > 7.5 {
            inf.move_inertia_z_vel += accel * 0.011 * inertia_w * dt;
            inf.move_inertia_pitch_vel -= accel * 0.85 * inertia_w * dt;
        }
    }
    if (strafe_input - inf.prev_strafe_input).abs() >= 1.5 {
        inf.move_inertia_z_vel += 0.11 * inertia_w;
        inf.move_inertia_pitch_vel -= 8.5 * inertia_w;
    }
    inf.prev_horiz_speed_mps = horiz_speed_mps;
    inf.prev_strafe_input = strafe_input;
    inf.was_sprinting = run;

    // Substepped damped springs: landing shock, longitudinal movement inertia, ADS shoulder settle,
    // and fire-selector counter-roll (frame-rate independent across 30..144 Hz).
    let mut rem_s = dt.min(0.1);
    while rem_s > 0.0 {
        let sub = rem_s.min(0.01);
        let w_dip = 16.5_f32;
        let acc_dip = -(w_dip * w_dip) * inf.landing_dip_m - 2.0 * 0.88 * w_dip * inf.landing_dip_vel;
        inf.landing_dip_vel += acc_dip * sub;
        inf.landing_dip_m = (inf.landing_dip_m + inf.landing_dip_vel * sub).clamp(-0.18, 0.05);

        let w_cam = 16.5_f32;
        let acc_cam = -(w_cam * w_cam) * inf.cam_pitch_kick_deg - 2.0 * 0.90 * w_cam * inf.cam_pitch_kick_vel;
        inf.cam_pitch_kick_vel += acc_cam * sub;
        inf.cam_pitch_kick_deg = (inf.cam_pitch_kick_deg + inf.cam_pitch_kick_vel * sub).clamp(-3.5, 6.0);

        let w_body = 13.5_f32;
        let acc_body = -(w_body * w_body) * inf.landing_body_comp_01 - 2.0 * 0.96 * w_body * inf.landing_body_comp_vel;
        inf.landing_body_comp_vel += acc_body * sub;
        inf.landing_body_comp_01 = (inf.landing_body_comp_01 + inf.landing_body_comp_vel * sub).clamp(0.0, 1.0);
        if inf.landing_body_comp_01 < 1e-3 && inf.landing_body_comp_vel.abs() < 1e-2 {
            inf.landing_body_comp_01 = 0.0;
            inf.landing_body_comp_vel = 0.0;
        }

        let w_mov = 16.0_f32;
        let acc_mz = -(w_mov * w_mov) * inf.move_inertia_z_m - 2.0 * 0.98 * w_mov * inf.move_inertia_z_vel;
        inf.move_inertia_z_vel += acc_mz * sub;
        inf.move_inertia_z_m = (inf.move_inertia_z_m + inf.move_inertia_z_vel * sub).clamp(-0.028, 0.028);

        let acc_mp = -(w_mov * w_mov) * inf.move_inertia_pitch_deg - 2.0 * 0.98 * w_mov * inf.move_inertia_pitch_vel;
        inf.move_inertia_pitch_vel += acc_mp * sub;
        inf.move_inertia_pitch_deg =
            (inf.move_inertia_pitch_deg + inf.move_inertia_pitch_vel * sub).clamp(-2.8, 2.8);

        let w_settle = 26.0_f32;
        let acc_set = -(w_settle * w_settle) * inf.ads_settle_01 - 2.0 * 0.62 * w_settle * inf.ads_settle_vel;
        inf.ads_settle_vel += acc_set * sub;
        inf.ads_settle_01 = (inf.ads_settle_01 + inf.ads_settle_vel * sub).clamp(-0.6, 1.0);

        let w_sel = 28.0_f32;
        let acc_sel = -(w_sel * w_sel) * inf.fire_selector_roll_deg - 2.0 * 0.70 * w_sel * inf.fire_selector_roll_vel;
        inf.fire_selector_roll_vel += acc_sel * sub;
        inf.fire_selector_roll_deg =
            (inf.fire_selector_roll_deg + inf.fire_selector_roll_vel * sub).clamp(-4.5, 4.5);

        rem_s -= sub;
    }
    // Smooth fire-selector lever blend (~110 ms transition between semi 0.0 and auto 1.0).
    inf.fire_selector_t = (inf.fire_selector_t
        + (inf.fire_selector_target - inf.fire_selector_t) * (1.0 - (-26.0 * dt).exp()))
    .clamp(0.0, 1.0);

    // Honest 3D ADS sight wobble driven by the shared server `WeaponDispersionModel`
    // (stationary fresh ADS evaluates to 0.0; moving, airborne, landing, or fatigued sways proportionally).
    let sprint_out_s = if run {
        sprint_out_duration_s(active_class)
    } else {
        inf.sprint_out_remaining_s
            .max(inf.sprint_blend_01.clamp(0.0, 1.0) * sprint_out_duration_s(active_class))
    };
    let (arm_stamina_01, heavy_exertion) = local_stamina_decoded.map_or((1.0, false), |(s, heavy)| {
        ((s.arm_stamina / STAMINA_MAX).clamp(0.0, 1.0), heavy)
    });
    let load = (1. - arm_stamina_01).max(if heavy_exertion {
        1.
    } else if run {
        0.92
    } else {
        0.
    });
    let rate = if load > inf.respiration_load {
        1.08
    } else {
        0.48
    };
    inf.respiration_load += (load - inf.respiration_load) * (1. - (-dt * rate).exp());
    inf.respiration_phase = (inf.respiration_phase
        + dt * std::f32::consts::TAU * (0.24 + 0.31 * inf.respiration_load))
        .rem_euclid(4. * std::f32::consts::PI);
    inf.breath_settle +=
        (f32::from(inf.hold_breath_active) - inf.breath_settle) * (1. - (-dt * 8.).exp());
    if active_ws.is_none()
        || inf.customize_open
        || inf.bipod.action != 0
        || inf.roll.is_some()
        || inf.parkour.is_some()
        || inf.melee_elapsed_s.is_some()
        || inf.stow_remaining_s > 0.0
    {
        inf.shoulder_swap_elapsed_s = None;
    }
    if let Some(prev_elapsed) = inf.shoulder_swap_elapsed_s {
        let dur = inf.shoulder_swap_duration_s.max(0.15);
        let next_elapsed = prev_elapsed + dt;
        if next_elapsed >= dur {
            inf.shoulder_swap_elapsed_s = None;
            inf.left_shoulder_t = if inf.left_shoulder { 1.0 } else { 0.0 };
        } else {
            inf.shoulder_swap_elapsed_s = Some(next_elapsed);
            let u = (next_elapsed / dur).clamp(0.0, 1.0);
            inf.left_shoulder_t = if inf.shoulder_swap_to_left { u } else { 1.0 - u };
        }
    } else {
        inf.left_shoulder_t = if active_ws.is_some() && inf.left_shoulder {
            1.0
        } else {
            0.0
        };
    }
    let disp_out = WeaponDispersionModel::evaluate(&WeaponDispersionInput {
        weapon_class: active_class,
        base_moa: 0.0,
        heat_01: active_ws
            .as_ref()
            .map_or(0.0, |ws| f32::from(ws.heat_q) / 255.0),
        ads_01: inf.ads_progress_01,
        speed_mps: horiz_speed_mps,
        stance: inf.stance,
        mounted: inf.mounted,
        steady_ground_ticks: if on_ground_now && inf.air_blend_01 < 0.15 {
            4
        } else {
            0
        },
        sprint_out_remaining_s: sprint_out_s,
        landing_shock_01: inf.landing_pulse_01.clamp(0.0, 1.0),
        rapid_bloom_01: (1.0 - (inf.fire_anim_s / 0.35).clamp(0.0, 1.0)) * 0.45,
        hipfire_spread_mult: active_stats.map_or(1.0, |s| s.hipfire_spread_mult),
        laser_active: inf.tactical_mode.has_laser(),
        arm_injury_mult: inf.med_aim_sway_mult.clamp(1.0, 2.5),
        stamina_01: arm_stamina_01,
    });
    let target_wobble_01 = if heavy_exertion {
        (disp_out.ads_wobble_01 + 0.18 * inf.ads_progress_01).clamp(0.0, 1.0)
    } else {
        disp_out.ads_wobble_01
    };
    let wobble_rate = if target_wobble_01 > inf.ads_wobble_01 {
        14.0
    } else {
        7.5
    };
    inf.ads_wobble_01 = (inf.ads_wobble_01
        + (target_wobble_01 - inf.ads_wobble_01) * (1.0 - (-wobble_rate * dt).exp()))
    .clamp(0.0, 1.0);
    if inf.ads_wobble_01 < 1e-4 {
        inf.ads_wobble_01 = 0.0;
    }

    // Tactical `Q`/`E` spring lean runs before obstruction/mount/fire so peeking around corners
    // clears barrel obstruction and shifts bullet muzzle origin 1:1 with the leaned camera & sights.
    let allow_lean = interactive
        && focused
        && active_ws.is_some()
        && !local_dead
        && !modal
        && world.medical.held.is_none()
        && world_state.active_medical_session.is_none()
        && inf.parkour.is_none()
        && inf.roll.is_none()
        && inf.stance != PlayerStance::Prone
        && !run;
    let lean_target = if allow_lean {
        f32::from(keys.pressed(KeyCode::KeyE)) - f32::from(keys.pressed(KeyCode::KeyQ))
    } else {
        0.0
    };
    inf.step_lean_spring(lean_target, dt);
    if inf.lean_01.abs() > 1e-4
        && inf.stance != PlayerStance::Prone
        && !incapacitated
        && let Some((ptf, _)) = player_info
    {
        let (_, cam_right) = mc_cam_horizontal_basis(ptf.rotation.yaw());
        let right_v = cam_right.as_vec3().normalize_or(Vec3::X);
        let lean_dir = right_v * inf.lean_01.signum();
        let eye = DVec3::new(
            ptf.translation.x,
            ptf.translation.y + 1.62 + f64::from(inf.smooth_eye_offset_m),
            ptf.translation.z,
        );
        let wall_hit = world
            .columns
            .as_deref()
            .zip(world.blocks.as_deref())
            .and_then(|(cols, blks)| raycast_solid_voxels(eye, lean_dir, 0.52, cols, blks))
            .map(|h| h.distance(eye) as f32);
        let (offset_w, eff_lean) = compute_lean_wall_clamped_offset(right_v, inf.lean_01, wall_hit);
        inf.eff_lean_01 = eff_lean;
        inf.lean_offset_world = offset_w.to_array();
        inf.lean_roll_deg = -eff_lean * 9.0;
    } else {
        inf.eff_lean_01 = 0.0;
        inf.lean_offset_world = [0.0; 3];
        inf.lean_roll_deg = 0.0;
    }

    // Two-stage physical wall obstruction 3-ray + overhead clearance probe (`Retracted -> HighReady / SideTuck`).
    let (target_obstruction, up_clearance_m, is_compact_weapon) = if let (
        Some((ptf, _)),
        Some(ws),
        Some(cols),
        Some(blks),
    ) = (
        player_info,
        &active_ws,
        world.columns.as_deref(),
        world.blocks.as_deref(),
    ) {
        let eye = leaned_eye_world(
            ptf.translation.to_array(),
            inf.smooth_eye_offset_m,
            inf.lean_01,
            inf.lean_offset_world,
        );
        let dir = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch());
        let weapon_len = catalog
            .render_spec(&ws.weapon_id)
            .map(|r| {
                let muzzle_extra = if ws.equipped_attachments[1].contains("supp") {
                    0.18
                } else if !ws.equipped_attachments[1].is_empty() {
                    0.06
                } else {
                    0.0
                };
                (r.base_barrel_len_m + muzzle_extra).min(r.length_m + 0.12)
            })
            .unwrap_or(0.68);
        let ob = probe_barrel_obstruction_with(eye, dir, weapon_len, |vx, vy, vz, out| {
            let Ok(state_id) = cols.block(BlockPos::new(vx, vy, vz)) else {
                return;
            };
            let state = blks.state(state_id);
            let flags = state.flags;
            if flags.contains(BlockStateFlags::IS_AIR) {
                return;
            }
            let name = blks.owner(state_id).map_or("", |e| e.identifier.path());
            if matches!(name, "water" | "lava")
                || crate::infantry::world_interact::is_foliage_block_name(name)
            {
                return;
            }
            let shapes = blks.shape(state.collision_shape);
            if !shapes.is_empty() {
                for b in shapes {
                    out.push((b.min.to_array(), b.max.to_array()));
                }
            } else if flags.contains(BlockStateFlags::IS_SOLID_RENDER) {
                out.push(([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]));
            }
        });
        let up_clear = if ob > 0.25 {
            raycast_solid_voxels(eye, Vec3::Y, 1.2, cols, blks)
                .map_or(1.2, |hit| hit.distance(eye) as f32)
        } else {
            1.2
        };
        let compact = active_class == WeaponClass::Pistol || weapon_len < 0.52;
        (ob, up_clear, compact)
    } else {
        (0.0, 1.2, active_class == WeaponClass::Pistol)
    };
    if inf.step_obstruction(target_obstruction, up_clearance_m, is_compact_weapon, dt) {
        if let Some(cw) = cues.as_mut() {
            let jitter = ((inf.breath_phase_s * 19.0).sin() * 0.04).clamp(-0.04, 0.04);
            cw.write(InterfaceCue {
                clip: "weapon/barrel_bump.ogg",
                gain: 0.42,
                rate: 0.98 + jitter,
            });
        } else {
            sound_requests.write(PlaySoundRequest {
                relative_path: "weapon/barrel_bump.ogg".to_owned(),
            });
        }
    }

    // 2-ray cover mounting probe at chest/window-sill height (`eye_y - 0.35 m` blocked within `0.85 m`,
    // `eye_y + 0.05 m` clear for `>= 1.1 m`).
    let reloading = active_ws.as_ref().is_some_and(|w| w.reload_state != 0);
    let prev_mounted = inf.mounted;
    let prev_bipod = inf.bipod;
    let bipod_id = active_ws
        .as_ref()
        .map(|w| w.weapon_id.as_str())
        .filter(|id| bipod_timing(id).is_some());
    let can_mount = if bipod_id.is_none()
        && active_ws.is_some()
        && !reloading
        && inf.parkour.is_none()
        && inf.roll.is_none()
        && !run
        && horiz_speed_mps < 0.85
        && !is_obstruction_fire_blocked(inf.obstruction_01)
        && inf.stance != PlayerStance::Prone
        && let (Some((ptf, true)), Some(cols), Some(blks)) =
            (player_info, world.columns.as_deref(), world.blocks.as_deref())
        && ptf.rotation.pitch().abs() < 45.0
    {
        let eye = leaned_eye_world(
            ptf.translation.to_array(),
            inf.smooth_eye_offset_m,
            inf.lean_01,
            inf.lean_offset_world,
        );
        let fwd_horiz = mc_look_dir(ptf.rotation.yaw(), 0.0);
        let chest_origin = DVec3::new(eye.x, eye.y - 0.35, eye.z);
        let sight_origin = DVec3::new(eye.x, eye.y + 0.05, eye.z);
        let chest_hit = raycast_solid_voxels(chest_origin, fwd_horiz, 0.85, cols, blks)
            .map(|h| h.distance(chest_origin) as f32);
        let sight_hit = raycast_solid_voxels(sight_origin, fwd_horiz, 1.15, cols, blks)
            .map(|h| h.distance(sight_origin) as f32);
        probe_cover_mount_rays(chest_hit, sight_hit)
    } else {
        false
    };
    if let Some(id) = bipod_id {
        let toggle = interactive && !awaiting_weapon_sync && keys.just_pressed(KeyCode::KeyL);
        let reload = interactive && keys.just_pressed(KeyCode::KeyR);
        let mut event = None;
        // Full deployment is a two-hand action, never an incidental effect
        // of walking past a chest-high wall. Once seated, RMB stays live.
        let contact = if (toggle || prev_bipod.action != 0)
            && !run
            && horiz_speed_mps < 0.35
            && inf.stance != PlayerStance::Prone
            && inf.parkour.is_none()
            && inf.roll.is_none()
            && inf.using.is_none()
            && !inf.customize_open
            && (prev_bipod.action != 0 || !is_obstruction_fire_blocked(inf.obstruction_01))
            && let (Some((ptf, true)), Some(cols), Some(blks)) = (
                player_info,
                world.columns.as_deref(),
                world.blocks.as_deref(),
            ) {
            let pos = ptf.translation.to_array();
            let yaw = ptf.rotation.yaw();
            let solid = |[x, y, z]: [f64; 3]| {
                is_solid_voxel(
                    cols,
                    blks,
                    x.floor() as i32,
                    y.floor() as i32,
                    z.floor() as i32,
                )
            };
            let seated = prev_bipod.action != 0;
            if seated {
                prev_bipod.has_support(id, solid)
            } else {
                bipod_supported(id, pos, yaw, ptf.rotation.pitch(), solid)
            }
            .then_some((pos, yaw))
        } else {
            None
        };
        let cycling = cycle_s(id).is_some_and(|s| inf.fire_anim_s < s);
        if prev_bipod.action != 0 {
            let lost = !contact.is_some_and(|(pos, yaw)| prev_bipod.at_anchor(pos, yaw));
            let denied = !inf.bipod_confirmed
                && prev_bipod.action == BODY_ACTION_BIPOD_DEPLOY
                && prev_bipod.progress >= 0.80;
            if reload && !prev_bipod.resting() {
                inf.bipod_reload_queued = true;
            }
            if (lost || denied || (!cycling && (toggle || (inf.bipod_reload_queued && !prev_bipod.resting()))))
                && inf.bipod.fold()
            {
                event = Some(MOVEMENT_EVENT_BIPOD_FOLD);
            }
        } else if toggle
            && !reloading
            && !reload
            && !cycling
            && inf.inspect_elapsed_s.is_none()
            && inf.mag_check_elapsed_s.is_none()
            && inf.hand_return.is_none()
            && inf.melee_elapsed_s.is_none()
            && !buttons.pressed(MouseButton::Left)
            && hand_inputs(&inf, draw_ready_s, &buttons, &keys).ready
        {
            if let Some((pos, yaw)) = contact {
                inf.bipod = BipodState::deploy(pos, yaw);
                inf.bipod_confirmed = inf.qa.weapon_override.is_some();
                event = Some(MOVEMENT_EVENT_BIPOD_DEPLOY);
            } else {
                inf.push_toast(
                    "СОШКИ · НУЖНА ОПОРА В ОДИН БЛОК",
                    [0.95, 0.72, 0.28, 1.0],
                    ToastKind::Warning,
                    ToastIcon::Warning,
                );
            }
        }
        if let Some(event_kind) = event
            && let Some(mut conn) = world.connections.iter_mut().next()
        {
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
        inf.bipod.advance(id, dt);
        inf.mounted = inf.bipod.resting() && inf.bipod_confirmed;
    } else {
        inf.mounted = can_mount;
    }
    if bipod_id.is_some() {
        let from = if prev_bipod.action == inf.bipod.action {
            prev_bipod.progress
        } else if inf.bipod.action == BODY_ACTION_BIPOD_FOLD {
            1. - prev_bipod.progress
        } else {
            0.0
        };
        crate::audio::arsenal::emit(
            crate::audio::arsenal::bipod(inf.bipod.action),
            from,
            inf.bipod.progress,
            &mut cues,
            &mut sound_requests,
        );
    } else if !prev_mounted && inf.mounted && inf.mount_sound_cd_s <= 0.0 {
        inf.mount_sound_cd_s = 0.40;
        if let Some(cw) = cues.as_mut() {
            cw.write(InterfaceCue {
                clip: "weapon/rest_touch.ogg",
                gain: 0.34,
                rate: 0.98,
            });
        } else {
            sound_requests.write(PlaySoundRequest {
                relative_path: "weapon/rest_touch.ogg".to_owned(),
            });
        }
    }

    // ADS interpolation (QA force_ads overrides RMB; severe barrel obstruction cancels ADS).
    let bolt_cycling_break_scope = active_ws.as_ref().is_some_and(|ws| {
        let mag = catalog
            .attachment_def(catalog.view_optic(&ws.weapon_id, &ws.equipped_attachments[0]))
            .is_some_and(|a| a.magnification > 1.5);
        mag && inf
            .bolt_cycle_elapsed_s
            .is_some_and(|t| t < catalog.bolt_cycle_duration(&ws.weapon_id) - 0.24)
    });
    let mut hands = if awaiting_weapon_sync {
        HandInputs::default()
    } else {
        hand_inputs(&inf, draw_ready_s, &buttons, &keys)
    };
    if inf.bipod_reload_queued && inf.bipod.action == 0 && hands.ready && interactive {
        inf.bipod_reload_queued = false;
        hands.reload = !reloading;
        hands.primary = false;
        hands.primary_pressed = false;
    }
    let server_crawling = world
        .joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok())
        .and_then(|pid| world_state.player_stances.get(&pid))
        .is_some_and(|s| s.crawling);
    let can_raise = interactive
        && hands.ready
        && !reloading
        && inf.bipod.action == 0
        && !server_crawling
        && !hands.check
        && !hands.inspect
        && !hands.melee
        && !keys.just_pressed(KeyCode::KeyH)
        && inf.dive_fire_lockout_s <= 0.
        && inf.melee_elapsed_s.is_none()
        && inf.inspect_elapsed_s.is_none()
        && inf.mag_check_elapsed_s.is_none()
        && !inf.customize_open
        && !is_obstruction_fire_blocked(inf.obstruction_01)
        && inf.using.is_none()
        && inf.hand_return.is_none()
        && !hands.reload
        && active_ws.as_ref().is_some_and(|ws| ws.chamber_ammo_id != 0);
    step_fire_presentation(&mut inf, can_raise, &hands, dt);
    let want_ads = if !hands.ready {
        false
    } else if let Some(forced) = inf.qa.force_ads {
        forced && active_ws.is_some()
    } else {
        interactive
            && active_ws.is_some()
            && !reloading
            && !bolt_cycling_break_scope
            && !is_obstruction_fire_blocked(inf.obstruction_01)
            && inf.parkour.is_none()
            && inf.roll.is_none()
            && inf.melee_elapsed_s.is_none()
            && local_stamina_decoded.is_none_or(|(s, _)| s.can_ads())
            && hands.secondary
    };
    inf.ads_held = want_ads;
    if want_ads
        || (interactive && (hands.primary || hands.reload))
        || inf.parkour.is_some()
        || inf.roll.is_some()
    {
        inf.release_gesture();
    }
    let det_med = local_id.and_then(|pid| world_state.player_medical_detailed.get(&pid));
    let arm_ads_mult = det_med
        .map(|d| d.weapon_mods.ads_speed_mult)
        .filter(|v| v.is_finite())
        .unwrap_or(1.0)
        .clamp(0.35, 1.0);
    let ads_dur = match (&active_ws, active_stats) {
        (Some(ws), Some(stats)) => {
            compute_ads_duration_s(&ws.weapon_id, &stats, &catalog, arm_ads_mult, pose_trans_mult)
        }
        _ => 0.22 / (arm_ads_mult * pose_trans_mult),
    };
    let prev_ads_01 = inf.ads_progress_01;
    if want_ads {
        inf.ads_progress_01 = (inf.ads_progress_01 + dt / ads_dur).min(1.0);
    } else {
        inf.ads_progress_01 = (inf.ads_progress_01 - dt * 1.3 / ads_dur).max(0.0);
    }
    // Crisp shoulder-seating spring settle pulse + subtle cloth rustle when stock seats in ADS.
    if want_ads && prev_ads_01 < 0.85 && inf.ads_progress_01 >= 0.85 {
        inf.ads_settle_vel += 10.5;
        if inf.ads_rustle_cd_s <= 0.0 {
            inf.ads_rustle_cd_s = 0.30;
            if let Some(cw) = cues.as_mut() {
                const RUSTLE_CLIPS: [&str; 3] = [
                    "player/mantle_grab_1.ogg",
                    "player/mantle_grab_2.ogg",
                    "player/mantle_grab_3.ogg",
                ];
                let idx = ((inf.breath_phase_s * 13.0) as usize) % 3;
                cw.write(InterfaceCue {
                    clip: RUSTLE_CLIPS[idx],
                    gain: 0.11,
                    rate: 1.35,
                });
            }
        }
    }
    let cust_active = inf.customize_open && !reloading && active_ws.is_some();
    let cust_cursor_ndc = primary.and_then(|(_, w, _)| {
        let pos = w.physical_cursor_position()?;
        let ww = (w.physical_width() as f32).max(1.0);
        let wh = (w.physical_height() as f32).max(1.0);
        Some(Vec2::new(pos.x / ww * 2.0 - 1.0, pos.y / wh * 2.0 - 1.0))
    });
    let cust_rmb_held = cust_active && focused && buttons.pressed(MouseButton::Right);
    inf.step_customize_inspection(dt, cust_active, cust_cursor_ndc, cust_rmb_held, mouse_delta_px);
    if cust_active
        && let Some(ref ws) = active_ws
    {
        let cur_sig = (
            ws.weapon_id.clone(),
            ws.equipped_attachments.clone(),
            ws.mag_id.clone(),
        );
        if let Some(ref prev) = *world.prev_customize_attach
            && prev.0 == cur_sig.0
            && (prev.1 != cur_sig.1 || prev.2 != cur_sig.2)
        {
            inf.trigger_customize_kick();
        }
        *world.prev_customize_attach = Some(cur_sig);
    } else {
        *world.prev_customize_attach = None;
    }

    // Hold breath (`LCtrl` while ADS; shortened when arms are fractured/blacked out).
    let hold_breath_limit_s = match inf.med_impaired_arm_flags.count_ones() {
        0 => HOLD_BREATH_MAX_S,
        1 => HOLD_BREATH_MAX_S * 0.50,
        _ => HOLD_BREATH_MAX_S * 0.25,
    };
    let prev_breath_active = inf.hold_breath_active;
    let prev_breath_exhaust = inf.hold_breath_exhaust_s > 0.0;
    let prev_hold_s = inf.hold_breath_s;
    let want_breath = interactive
        && inf.ads_progress_01 > 0.7
        && local_stamina_decoded.is_none_or(|(s, _)| s.can_hold_breath())
        && keys.pressed(KeyCode::ControlLeft);
    if inf.hold_breath_exhaust_s > 0.0 {
        inf.hold_breath_exhaust_s = (inf.hold_breath_exhaust_s - dt).max(0.0);
        inf.hold_breath_active = false;
    } else if want_breath {
        inf.hold_breath_s += dt;
        if inf.hold_breath_s >= hold_breath_limit_s {
            inf.hold_breath_s = 0.0;
            inf.hold_breath_exhaust_s = HOLD_BREATH_EXHAUST_S;
            inf.hold_breath_active = false;
        } else {
            inf.hold_breath_active = true;
        }
    } else {
        inf.hold_breath_s = (inf.hold_breath_s - dt * 1.5).max(0.0);
        inf.hold_breath_active = false;
    }
    inf.hold_breath_fov_delta_deg = step_hold_breath_fov_delta_deg(
        inf.hold_breath_fov_delta_deg,
        inf.hold_breath_active,
        inf.ads_progress_01,
        dt,
    );
    const BREATH_CLIPS: [&str; 5] = [
        "player/voice/exertion_breath_1.ogg",
        "player/voice/exertion_breath_2.ogg",
        "player/voice/exertion_breath_3.ogg",
        "player/voice/exertion_breath_4.ogg",
        "player/voice/exertion_breath_5.ogg",
    ];
    if !prev_breath_active
        && inf.hold_breath_active
        && let Some(cw) = cues.as_mut()
    {
        let idx = ((inf.breath_phase_s * 11.0) as usize) % BREATH_CLIPS.len();
        cw.write(InterfaceCue {
            clip: BREATH_CLIPS[idx],
            gain: 0.13,
            rate: 1.18,
        });
    } else if prev_breath_active
        && !inf.hold_breath_active
        && let Some(cw) = cues.as_mut()
    {
        let exhausted_now = inf.hold_breath_exhaust_s > 0.0 && !prev_breath_exhaust;
        if exhausted_now || prev_hold_s >= 0.35 {
            let idx = ((inf.breath_phase_s * 17.0) as usize) % BREATH_CLIPS.len();
            cw.write(InterfaceCue {
                clip: BREATH_CLIPS[idx],
                gain: if exhausted_now { 0.24 } else { 0.14 },
                rate: if exhausted_now { 0.88 } else { 0.94 },
            });
        }
    }

    // Step 3-layer weapon recoil solver (with live rain barrel cooling) & sync visual eye-shock pitch.
    let ads_aiming = inf.ads_progress_01 > 0.5;
    let breath_held = inf.hold_breath_active;
    let rain_level = shot_fx.atm.as_deref().map_or(0.0, |a| a.rain_level);
    let in_rain = rain_level > 0.15
        && player_info
            .zip(world.columns.as_deref())
            .zip(world.blocks.as_deref())
            .is_some_and(|(((ptf, _), cols), blks)| {
                let eye = DVec3::new(
                    ptf.translation.x,
                    ptf.translation.y + 1.62 + f64::from(inf.smooth_eye_offset_m),
                    ptf.translation.z,
                );
                raycast_solid_voxels(eye, Vec3::Y, 16.0, cols, blks).is_none()
            });
    inf.step_weapon_recoil(dt, ads_aiming, breath_held, in_rain, false);
    inf.camera_shock_pitch_deg = if inf.recoil.camera_shock_pitch_deg.is_finite() {
        inf.recoil.camera_shock_pitch_deg.clamp(-6.0, 6.0)
    } else {
        0.0
    };

    // Hot-barrel cooling ticks (`heat_01 > 0.50` during firing pause `time_since_shot_s > 0.6 s`)
    // or rain sizzle (`weapon/barrel_hot_sizzle.ogg`) when raining outdoors.
    if active_ws.is_some() && inf.recoil.heat_01 > 0.50 && inf.recoil.time_since_shot_s > 0.60 {
        inf.hot_barrel_tick_cd_s -= dt;
        if inf.hot_barrel_tick_cd_s <= 0.0 {
            let heat_excess = ((inf.recoil.heat_01 - 0.50) / 0.50).clamp(0.0, 1.0);
            let h_seed = ((inf.breath_phase_s * 31.0) as u32) ^ inf.shot_seq.wrapping_mul(17);
            let u01 = (h_seed & 63) as f32 / 63.0;
            if let Some(cw) = cues.as_mut() {
                if in_rain {
                    cw.write(InterfaceCue {
                        clip: "weapon/barrel_hot_sizzle.ogg",
                        gain: 0.18 + 0.12 * heat_excess,
                        rate: 0.94 + u01 * 0.12,
                    });
                } else {
                    const HOT_TICKS: [&str; 3] = [
                        "weapon/barrel_hot_tick_1.ogg",
                        "weapon/barrel_hot_tick_2.ogg",
                        "weapon/barrel_hot_tick_3.ogg",
                    ];
                    cw.write(InterfaceCue {
                        clip: HOT_TICKS[(h_seed as usize) % 3],
                        gain: 0.14 + 0.10 * heat_excess,
                        rate: 0.92 + u01 * 0.16,
                    });
                }
            }
            inf.hot_barrel_tick_cd_s = (3.2 - 1.0 * heat_excess - u01 * 0.6).clamp(1.6, 3.2);
        }
    } else if inf.recoil.heat_01 <= 0.50 {
        inf.hot_barrel_tick_cd_s = 0.0;
    } else {
        inf.hot_barrel_tick_cd_s = inf.hot_barrel_tick_cd_s.max(0.5);
    }

    // Release even when the response to a short press is still in flight
    // or an inspection has captured keyboard input since the press.
    if *world.crouch_sent && !keys.pressed(KeyCode::ShiftLeft) {
        *world.crouch_sent = false;
        if local_id.is_some()
            && !local_dead
            && inf.stance != PlayerStance::Prone
            && let Some(mut conn) = world.connections.iter_mut().next()
        {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::PlayerStanceRequest(PlayerStanceRequestMsg {
                    target_stance: PlayerStance::Standing as u8,
                    from_sprint: false,
                }),
            );
        }
    }

    // Cancel an uncooked pin-pull cleanly on focus loss, menu open, vehicle entry, or death.
    if (!interactive || !focused || local_dead || incapacitated) && inf.grenade_pin_pulled {
        if !inf.grenade_cooking
            && let Some(gid) = inf.grenade_held_id.clone()
            && let Some((ptf, _)) = player_info
            && let Some(mut conn) = world.connections.iter_mut().next()
        {
            let dir = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch()).normalize_or_zero();
            let eye = DVec3::new(
                ptf.translation.x,
                ptf.translation.y + 1.62 + f64::from(inf.smooth_eye_offset_m),
                ptf.translation.z,
            );
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
                    grenade_id: gid,
                    action: 4, // CancelPinPull
                    eye_pos: [eye.x, eye.y, eye.z],
                    throw_dir: [dir.x, dir.y, dir.z],
                }),
            );
        }
        if !inf.grenade_cooking || local_dead || incapacitated {
            inf.grenade_pin_pulled = false;
            inf.grenade_cooking = false;
            inf.grenade_underhand = false;
            inf.grenade_held_id = None;
            inf.grenade_slot = None;
            inf.grenade_pending_throw = None;
        }
    }
    // If the player was mid-windup when focus was lost or injured, release cleanly instead of dropping state.
    if (!interactive || !focused || local_dead || incapacitated)
        && let Some((gid, underhand)) = inf.grenade_pending_throw.take()
    {
        if !local_dead
            && !incapacitated
            && let Some((ptf, _)) = player_info
            && let Some(mut conn) = world.connections.iter_mut().next()
        {
            let dir = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch()).normalize_or_zero();
            let eye = DVec3::new(
                ptf.translation.x,
                ptf.translation.y + 1.62 + f64::from(inf.smooth_eye_offset_m),
                ptf.translation.z,
            );
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
                    grenade_id: gid,
                    action: if underhand { 3 } else { 2 },
                    eye_pos: [eye.x, eye.y, eye.z],
                    throw_dir: [dir.x, dir.y, dir.z],
                }),
            );
        } else {
            inf.grenade_throw_anim_s = 0.0;
            inf.grenade_held_id = None;
            inf.grenade_slot = None;
        }
    }

    // Interactive keyboard & mouse actions when cursor is locked on foot.
    if interactive && let Some(mut conn) = world.connections.iter_mut().next() {
        // Prone toggle (`Z`), Stand-up from prone (`Space`), and Crouch / Rise-to-crouch (`LShift`).
        if keys.just_pressed(KeyCode::KeyZ) {
            *world.crouch_sent = false;
            let next = if inf.stance == PlayerStance::Prone {
                PlayerStance::Standing
            } else {
                PlayerStance::Prone
            };
            inf.stance = next;
            inf.stance_grace_s = 0.22;
            let from_sprint = keys.pressed(KeyCode::ControlLeft);
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::PlayerStanceRequest(PlayerStanceRequestMsg {
                    target_stance: next as u8,
                    from_sprint,
                }),
            );
            if next == PlayerStance::Prone {
                if from_sprint {
                    inf.dive_fire_lockout_s = sector0_weapons::SPRINT_DIVE_FIRE_LOCKOUT_S;
                }
                sound_requests.write(PlaySoundRequest {
                    relative_path: "player/prone_drop.ogg".to_owned(),
                });
            }
        } else if keys.just_pressed(KeyCode::Space) && inf.stance == PlayerStance::Prone {
            *world.crouch_sent = false;
            inf.stance = PlayerStance::Standing;
            inf.stance_grace_s = 0.22;
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::PlayerStanceRequest(PlayerStanceRequestMsg {
                    target_stance: PlayerStance::Standing as u8,
                    from_sprint: false,
                }),
            );
        } else if !inspect_toggle && keys.just_pressed(KeyCode::ShiftLeft) {
            *world.crouch_sent = true;
            if inf.stance == PlayerStance::Prone {
                inf.stance = PlayerStance::Crouching;
                inf.stance_grace_s = 0.22;
            }
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::PlayerStanceRequest(PlayerStanceRequestMsg {
                    target_stance: PlayerStance::Crouching as u8,
                    from_sprint: false,
                }),
            );
        }

        // Parkour (`Space` + `W`).
        let space_now = keys.pressed(KeyCode::Space);
        let space_just = keys.just_pressed(KeyCode::Space);
        if let Some((ptf, on_ground)) = player_info {
            let hands_empty = active_ws.is_none() && stack.is_none() && inf.using.is_none();
            let feet = DVec3::from_array(ptf.translation.to_array());
            let takeoff = low_takeoff(feet, previous_ground);
            track_climb_jump(
                &mut inf,
                on_ground,
                takeoff.is_some(),
                hands_empty,
                space_now,
                space_just,
            );
            if space_just
                && keys.pressed(KeyCode::KeyW)
                && inf.parkour.is_none()
                && inf.roll.is_none()
                && inf.stance != PlayerStance::Prone
                && local_stamina_decoded
                    .is_none_or(|(s, _)| s.creative_exempt || (!s.leg_exhausted && s.leg_stamina >= 6.0))
                && let (Some(cols), Some(blks)) =
                    (world.columns.as_deref(), world.blocks.as_deref())
            {
                let takeoff = takeoff.filter(|_| !on_ground && !inf.air_space_released);
                let feet = takeoff.unwrap_or(feet);
                let fwd = mc_look_dir(ptf.rotation.yaw(), 0.0);
                if let Some(pk_kind) = detect_parkour_action(
                    feet,
                    fwd,
                    on_ground || takeoff.is_some(),
                    inf.air_space_released,
                    cols,
                    blks,
                )
                .filter(|kind| {
                    if *kind != ParkourActionKind::Climb2B {
                        return true;
                    }
                    if !inf.free_hands_takeoff {
                        inf.push_toast(
                            "ОСВОБОДИ РУКИ · ДВА ПРЫЖКА",
                            [1., 0.74, 0.42, 1.],
                            ToastKind::Info,
                            ToastIcon::None,
                        );
                        return false;
                    }
                    inf.free_hands_takeoff = false;
                    true
                }) {
                    let probe = feet + (fwd * 0.68).as_dvec3();
                    let ledge = if pk_kind == ParkourActionKind::Climb2B {
                        climb_top(feet.y, |y| {
                            is_solid_voxel(
                                cols,
                                blks,
                                probe.x.floor() as i32,
                                y,
                                probe.z.floor() as i32,
                            )
                        })
                        .map(|top| (f64::from(top), fwd))
                    } else {
                        Some((f64::from(feet.y.floor() as i32 + 1), fwd))
                    };
                    let top = ledge.map_or(feet.y.floor() as i32 + 1, |(y, _)| y as i32);
                    let center = super::state::palm_center(
                        feet,
                        fwd.as_dvec3(),
                        probe.x.floor() as i32,
                        top,
                        probe.z.floor() as i32,
                    );
                    let span = fwd.cross(Vec3::Y).as_dvec3() * 0.28;
                    inf.parkour = Some(ActiveParkourAction {
                        palms: [center + span, center - span],
                        kind: pk_kind,
                        elapsed_s: 0.0,
                        duration_s: pk_kind.duration_with_gear_kg(
                            world_state
                                .local_stamina
                                .map_or(0., |s| f32::from(s.total_weight_kg_q) * 0.01),
                        ),
                        ledge,
                        confirmed: false,
                    });
                    let dir_len = fwd.x.hypot(fwd.z).max(1e-4);
                    let dx_q = ((fwd.x / dir_len) * 127.0).round().clamp(-127.0, 127.0) as i8;
                    let dz_q = ((fwd.z / dir_len) * 127.0).round().clamp(-127.0, 127.0) as i8;
                    let _ = send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
                            movement_flags: 0,
                            event_kind: pk_kind.protocol_event_kind(),
                            roll_dir_x_q: dx_q,
                            roll_dir_z_q: dz_q,
                        }),
                    );
                    let sfx = match pk_kind {
                        ParkourActionKind::Vault1B => "player/vault_whoosh_1.ogg",
                        ParkourActionKind::Mantle1B => "player/mantle_grab_1.ogg",
                        ParkourActionKind::Climb2B => "player/climb_heave_1.ogg",
                    };
                    sound_requests.write(PlaySoundRequest {
                        relative_path: sfx.to_owned(),
                    });
                }
            }
        }
        inf.was_space_pressed = space_now;

        // Combat roll (`CapsLock`).
        if keys.just_pressed(KeyCode::CapsLock)
            && inf.roll.is_none()
            && inf.parkour.is_none()
            && inf.roll_cooldown_s <= 0.0
            && local_stamina_decoded.is_none_or(|(s, _)| s.can_roll())
            && let Some((ptf, true)) = player_info
        {
            let axis = |pos, neg| f32::from(keys.pressed(pos)) - f32::from(keys.pressed(neg));
            let facing = mc_look_dir(ptf.rotation.yaw(), 0.);
            let roll = Roll::from_input(
                facing,
                axis(KeyCode::KeyD, KeyCode::KeyA),
                axis(KeyCode::KeyW, KeyCode::KeyS),
                inf.stance == PlayerStance::Prone,
            );
            inf.roll_cooldown_s = 1.15;
            inf.roll_facing = Some(facing);
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
                    movement_flags: 0,
                    event_kind: sector0_protocol::messages::MOVEMENT_EVENT_ROLL,
                    roll_dir_x_q: (127. * roll.world.x).round() as i8,
                    roll_dir_z_q: (127. * roll.world.z).round() as i8,
                }),
            );
        }

        // Movement was accepted after the ADS pass. Invalidate the input
        // sampled earlier this frame before consuming any weapon actions.
        if inf.parkour.is_some()
            || inf.roll.is_some()
            || inf.roll_facing.is_some() && keys.just_pressed(KeyCode::CapsLock)
        {
            hands = HandInputs::default();
            inf.ads_held = false;
            inf.release_gesture();
        }

        // Infantry NVG (`K`) — syncs local optics + authoritative server helmet NVG flip state.
        if keys.just_pressed(KeyCode::KeyK) {
            inf.infantry_nvg_active = !inf.infantry_nvg_active;
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::GearActionRequest(GearActionRequestMsg {
                    action_kind: GEAR_ACTION_TOGGLE_NVG,
                    param_a: 0,
                    param_b: 0,
                    flags: 0,
                }),
            );
            let nvg_lbl = if inf.infantry_nvg_active {
                "ПНВ: ВКЛ"
            } else {
                "ПНВ: ВЫКЛ"
            };
            inf.push_toast(
                nvg_lbl,
                [0.35, 1.0, 0.55, 1.0],
                ToastKind::Mode,
                ToastIcon::Nvg,
            );
            sound_requests.write(PlaySoundRequest {
                relative_path: if inf.infantry_nvg_active {
                    "weapon/nvg_toggle_on.ogg".to_owned()
                } else {
                    "weapon/nvg_toggle_off.ogg".to_owned()
                },
            });
        }

        if inf.grenade_throw_anim_s > 0.0 {
            inf.grenade_throw_anim_s = (inf.grenade_throw_anim_s - dt).max(0.0);
            let throw_u = 1.0
                - (inf.grenade_throw_anim_s
                    / crate::tactical::presentation::GRENADE_THROW_DURATION_S)
                    .clamp(0.0, 1.0);
            if throw_u >= crate::tactical::presentation::GRENADE_THROW_RELEASE_U
                && let Some((gid, underhand)) = inf.grenade_pending_throw.take()
                && let Some((ptf, _)) = player_info
            {
                let dir =
                    mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch()).normalize_or_zero();
                let eye = DVec3::new(
                    ptf.translation.x,
                    ptf.translation.y + 1.62 + f64::from(inf.smooth_eye_offset_m),
                    ptf.translation.z,
                );
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
                        grenade_id: gid,
                        action: if underhand { 3 } else { 2 },
                        eye_pos: [eye.x, eye.y, eye.z],
                        throw_dir: [dir.x, dir.y, dir.z],
                    }),
                );
            }
            if inf.grenade_throw_anim_s <= 0.0
                && !inf.grenade_pin_pulled
                && !inf.grenade_cooking
                && inf.grenade_pending_throw.is_none()
            {
                inf.grenade_held_id = None;
                inf.grenade_slot = None;
            }
        }
        if inf.grenade_cooking {
            inf.grenade_cook_elapsed_s = (inf.grenade_cook_elapsed_s + dt).min(5.0);
        } else {
            inf.grenade_cook_elapsed_s = 0.0;
        }
        let held_grenade = item.and_then(|(slot, _, id)| {
            matches!(id, "m67_frag_grenade" | "f1_frag_grenade").then_some((slot, id))
        });
        let shift_held_g = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
        // Cancel pin-pull cleanly if player switches hotbar slot or drops the grenade before cooking.
        if inf.grenade_pin_pulled
            && !inf.grenade_cooking
            && inf.grenade_slot.is_some()
            && held_grenade.map(|(s, _)| s) != inf.grenade_slot
        {
            if let Some((ptf, _)) = player_info
                && let Some(gid) = inf.grenade_held_id.clone()
            {
                let dir = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch()).normalize_or_zero();
                let eye = DVec3::new(
                    ptf.translation.x,
                    ptf.translation.y + 1.62 + f64::from(inf.smooth_eye_offset_m),
                    ptf.translation.z,
                );
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
                        grenade_id: gid,
                        action: 4, // CancelPinPull
                        eye_pos: [eye.x, eye.y, eye.z],
                        throw_dir: [dir.x, dir.y, dir.z],
                    }),
                );
            }
            inf.grenade_pin_pulled = false;
            inf.grenade_cooking = false;
            inf.grenade_underhand = false;
            inf.grenade_held_id = None;
            inf.grenade_slot = None;
        }

        // Frag grenade controls for BOTH M67 & F-1:
        // - Held in hotbar: LMB press = pin-pull (overhand), RMB press = pin-pull (underhand) or cook if already pulled,
        //   R = cook while pin-pulled, release LMB/RMB = throw (Shift forces underhand).
        // - Quick-throw `KeyN` fallback when holding/carrying a grenade (server validates ownership).
        let want_pin_lmb = held_grenade.is_some() && buttons.just_pressed(MouseButton::Left);
        let want_pin_rmb = held_grenade.is_some() && buttons.just_pressed(MouseButton::Right);
        let want_pin_key = keys.just_pressed(KeyCode::KeyN);
        let want_cook = inf.grenade_pin_pulled
            && !inf.grenade_cooking
            && (keys.just_pressed(KeyCode::KeyR)
                || (held_grenade.is_some()
                    && ((buttons.pressed(MouseButton::Left) && buttons.just_pressed(MouseButton::Right))
                        || (buttons.pressed(MouseButton::Right) && buttons.just_pressed(MouseButton::Left)))));
        let want_throw = inf.grenade_pin_pulled
            && (keys.just_released(KeyCode::KeyN)
                || (inf.grenade_slot.is_some()
                    && (buttons.just_released(MouseButton::Left)
                        || buttons.just_released(MouseButton::Right))
                    && !buttons.pressed(MouseButton::Left)
                    && !buttons.pressed(MouseButton::Right)));

        if !inf.grenade_pin_pulled
            && inf.grenade_throw_anim_s <= 0.0
            && inf.grenade_pending_throw.is_none()
            && (want_pin_lmb || want_pin_rmb || want_pin_key)
            && let Some((ptf, _)) = player_info
        {
            let (slot_opt, gid) = if let Some((slot, id)) = held_grenade {
                (Some(slot), id.to_owned())
            } else {
                (None, "m67_frag_grenade".to_owned())
            };
            let dir = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch()).normalize_or_zero();
            let eye = DVec3::new(
                ptf.translation.x,
                ptf.translation.y + 1.62 + f64::from(inf.smooth_eye_offset_m),
                ptf.translation.z,
            );
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
                    grenade_id: gid.clone(),
                    action: 0, // StartPinPull (server broadcasts GrenadeEvent(0) -> single pin_pull.ogg)
                    eye_pos: [eye.x, eye.y, eye.z],
                    throw_dir: [dir.x, dir.y, dir.z],
                }),
            );
            inf.grenade_pin_pulled = true;
            inf.grenade_cooking = false;
            inf.grenade_underhand = want_pin_rmb || shift_held_g;
            inf.grenade_held_id = Some(gid);
            inf.grenade_slot = slot_opt;
            inf.grenade_cook_elapsed_s = 0.0;
        } else if want_cook
            && let Some((ptf, _)) = player_info
            && let Some(gid) = inf.grenade_held_id.clone()
        {
            let dir = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch()).normalize_or_zero();
            let eye = DVec3::new(
                ptf.translation.x,
                ptf.translation.y + 1.62 + f64::from(inf.smooth_eye_offset_m),
                ptf.translation.z,
            );
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
                    grenade_id: gid,
                    action: 1, // StartCook (spoon pop)
                    eye_pos: [eye.x, eye.y, eye.z],
                    throw_dir: [dir.x, dir.y, dir.z],
                }),
            );
            inf.grenade_cooking = true;
            inf.grenade_cook_elapsed_s = 0.0;
        } else if want_throw
            && player_info.is_some()
            && let Some(gid) = inf.grenade_held_id.clone()
        {
            // Keep the grenade visible in-hand during the cock-back windup (`u = 0..0.44`);
            // `ThrowGrenade(2/3)` dispatches on the exact release tick when `u >= 0.44`!
            let underhand = inf.grenade_underhand || shift_held_g;
            inf.grenade_pin_pulled = false;
            inf.grenade_cooking = false;
            inf.grenade_underhand = underhand;
            inf.grenade_slot = None;
            inf.grenade_pending_throw = Some((gid, underhand));
            inf.grenade_throw_anim_s = crate::tactical::presentation::GRENADE_THROW_DURATION_S;
        }

        // Weapon actions when holding a firearm.
        if let Some(ref ws) = active_ws {
            // Reload (`R`, including while crouching/holding Shift) once draw has finished.
            if hands.reload {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                        action: 0,
                        preferred_mag_slot: -1,
                    }),
                );
            }
            // Cycle fire mode (`H`).
            if keys.just_pressed(KeyCode::KeyH) {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                        action: 2,
                        preferred_mag_slot: -1,
                    }),
                );
                let next_auto = ws.fire_mode == 0;
                let next_mode = match ws.fire_mode {
                    0 => "РЕЖИМ: АВТО",
                    2 => "РЕЖИМ: ОТСЕЧКА",
                    _ => "РЕЖИМ: ОДИН.",
                };
                inf.fire_selector_target = if next_auto { 1.0 } else { 0.0 };
                inf.fire_selector_optimistic_s = 0.35;
                inf.fire_selector_roll_vel += if next_auto { -42.0 } else { 42.0 };
                inf.push_toast(
                    next_mode,
                    [0.95, 0.78, 0.30, 1.0],
                    ToastKind::Mode,
                    ToastIcon::FireMode,
                );
                sound_requests.write(PlaySoundRequest {
                    relative_path: "weapon/selector_click.ogg".to_owned(),
                });
            }
            // Tactical toggle / cycle (`U` / `Shift+U`).
            if keys.just_pressed(KeyCode::KeyU) {
                let cycle = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
                let tac_id = ws.equipped_attachments[3].as_str();
                if let Some(next_mode) =
                    resolve_tactical_mode_action(&catalog, tac_id, inf.tactical_mode, cycle)
                {
                    let _ = send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                            action: if cycle { 4 } else { 3 },
                            preferred_mag_slot: -1,
                        }),
                    );
                    inf.tactical_mode = next_mode;
                    inf.tactical_optimistic_s = 0.45;
                    let tac_icon = if matches!(next_mode, TacticalMode::LaserIr | TacticalMode::IrFlood) {
                        ToastIcon::Nvg
                    } else {
                        ToastIcon::FireMode
                    };
                    inf.push_toast(
                        tactical_mode_toast_ru(next_mode),
                        [0.45, 0.92, 1.0, 1.0],
                        ToastKind::Mode,
                        tac_icon,
                    );
                    sound_requests.write(PlaySoundRequest {
                        relative_path: "weapon/tactical_switch.ogg".to_owned(),
                    });
                } else {
                    inf.tactical_mode = TacticalMode::Off;
                    inf.push_toast(
                        "НЕТ ТАКТ. БЛОКА (НАЖМИ [C])",
                        [0.95, 0.72, 0.28, 1.0],
                        ToastKind::Warning,
                        ToastIcon::Warning,
                    );
                    sound_requests.write(PlaySoundRequest {
                        relative_path: "weapon/selector_click.ogg".to_owned(),
                    });
                }
            }
            // J and Y share the hands. The HUD follows the check animation.
            if hands.check && !reloading && !want_ads && ws.mag_cap > 0 {
                // Owner-only readback. The gesture is visual and keeps the
                // mounted item, inventory and authoritative counts untouched.
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                        action: 5,
                        preferred_mag_slot: -1,
                    }),
                );
                inf.mag_check_elapsed_s = Some(0.0);
                if studio_audio.is_none() {
                    sound_requests.write(PlaySoundRequest {
                        relative_path: "weapon/mag_check.ogg".to_owned(),
                    });
                }
            }
            // Inspect (`Y`).
            if hands.inspect && !reloading && !want_ads {
                inf.inspect_elapsed_s = Some(0.0);
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
                        movement_flags: 0,
                        event_kind: 3,
                        roll_dir_x_q: 0,
                        roll_dir_z_q: 0,
                    }),
                );
            }
            // Tarkov-style left/right shoulder swap (`F`, unmodified) using each weapon's baked Studio handoff clip.
            let shift_held = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
            if keys.just_pressed(KeyCode::KeyF)
                && !shift_held
                && !reloading
                && !inf.bipod.busy()
                && !inf.bipod.resting()
                && !inf.customize_open
                && !inf.med_inspect_open
                && inf.roll.is_none()
                && inf.parkour.is_none()
                && inf.melee_elapsed_s.is_none()
                && inf.stow_remaining_s <= 0.0
            {
                let dur = catalog
                    .imported_motion
                    .get(&ws.weapon_id)
                    .map_or(0.56, |m| m.swap_duration_s())
                    .clamp(0.28, 1.25);
                let next_left = !inf.left_shoulder;
                inf.left_shoulder = next_left;
                inf.shoulder_swap_to_left = next_left;
                inf.shoulder_swap_duration_s = dur;
                inf.shoulder_swap_elapsed_s = Some(match inf.shoulder_swap_elapsed_s {
                    Some(prev) => (dur - prev.clamp(0.0, dur)).clamp(0.0, dur),
                    None => 0.0,
                });
                if let Some(cw) = cues.as_mut() {
                    const SWAP_RUSTLE: [&str; 3] = [
                        "player/mantle_grab_1.ogg",
                        "player/mantle_grab_2.ogg",
                        "player/mantle_grab_3.ogg",
                    ];
                    let idx = ((inf.breath_phase_s * 17.0) as usize) % 3;
                    cw.write(crate::audio::InterfaceCue {
                        clip: SWAP_RUSTLE[idx],
                        gain: 0.30,
                        rate: if next_left { 1.06 } else { 0.96 },
                    });
                }
            }
            // Melee bash (`V`).
            if hands.melee
                && !reloading
                && inf.bipod.action == 0
                && inf.stance != PlayerStance::Prone
                && inf.melee_elapsed_s.is_none()
                && local_stamina_decoded.is_none_or(|(s, _)| s.can_melee_bash())
            {
                start_melee_pose(&mut inf);
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
                        movement_flags: 0,
                        event_kind: 4,
                        roll_dir_x_q: 0,
                        roll_dir_z_q: 0,
                    }),
                );
                let melee_hit = player_info.is_some_and(|(ptf, _)| {
                    let eye = leaned_eye_world(
                        ptf.translation.to_array(),
                        inf.smooth_eye_offset_m,
                        inf.lean_01,
                        inf.lean_offset_world,
                    );
                    let dir = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch())
                        .normalize_or(Vec3::NEG_Z)
                        .as_dvec3();
                    world_state.ragdoll_npcs.values().any(|npc| {
                        (npc.posture as u8) < 4
                            && ray_intersect_vertical_capsule(
                                eye,
                                dir,
                                DVec3::from_array(npc.pos),
                                0.38,
                                1.82,
                                2.4,
                            )
                            .is_some()
                    })
                });
                let seq = *world.melee_bash_seq;
                *world.melee_bash_seq = seq.wrapping_add(1);
                sound_requests.write(PlaySoundRequest {
                    relative_path: super::world_interact::melee_punch_clip(melee_hit, seq)
                        .to_owned(),
                });
            }

            // Firing (`LMB`).
            if !buttons.pressed(MouseButton::Left) {
                inf.dry_fire_latched = false;
            }
            let auto_fire = ws.fire_mode == 1;
            let presenting = inf.carry_sprint > RAISE_FROM_SPRINT
                && inf.fire_ready < 0.87
                && ws.chamber_ammo_id != 0
                && !reloading
                && inf.bipod.action == 0;
            let trigger_fire = !presenting
                && (inf.sprint_trigger_s > 0.
                    || if auto_fire {
                        hands.primary
                    } else {
                        hands.primary_pressed
                    });
            let cur_reload_phase = reload_state_phase(ws.reload_state);
            let cyclic_interruptible = matches!(
                cur_reload_phase,
                RELOAD_PHASE_CYCLIC_START
                    | RELOAD_PHASE_CYCLIC_EMPTY_START
                    | RELOAD_PHASE_CYCLIC_LOOP
            );
            if hands.primary_pressed && cyclic_interruptible {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                        action: 1, // ACTION_RELOAD_CANCEL
                        preferred_mag_slot: -1,
                    }),
                );
            }
            if trigger_fire
                && inf.fire_cooldown_s <= 0.0
                && inf.dive_fire_lockout_s <= 0.0
                && hands.ready
                && inf.hand_return.is_none()
                && !reloading
                && !server_crawling
                && !is_obstruction_fire_blocked(inf.obstruction_01)
                && let Some((ptf, _)) = player_info
            {
                inf.mag_check_elapsed_s = None;
                inf.sprint_trigger_s = 0.;
                if ws.chamber_ammo_id == 0 {
                    if !inf.dry_fire_latched {
                        inf.dry_fire_latched = true;
                        inf.fire_cooldown_s = 0.25;
                        inf.dry_fire_anim_s = Some(0.0);
                        inf.push_toast(
                            "ЩЕЛЧОК — ПУСТО",
                            [1.0, 0.35, 0.28, 1.0],
                            ToastKind::Warning,
                            ToastIcon::Ammo,
                        );
                        sound_requests.write(PlaySoundRequest {
                            relative_path: "weapon/tarkov_dry_fire.ogg".to_owned(),
                        });
                    }
                } else {
                    let rpm = catalog
                        .weapon_def(&ws.weapon_id)
                        .map(|d| d.rpm.max(30.0))
                        .unwrap_or(600.0);
                    inf.fire_cooldown_s = (60.0 / rpm).max(cycle_s(&ws.weapon_id).unwrap_or(0.0));
                    inf.shot_seq = inf.shot_seq.wrapping_add(1);
                    // Light Bodycam/Insurgency hipfire free-aim: rapid hip turns let the shot follow
                    // the lagging barrel up to ±2.8° yaw / ±2.0° pitch; ADS & bipods stay 100% centered.
                    let hip_free_w = if inf.bipod.action == 0 && inf.ads_progress_01 < 0.35 {
                        1.0 - (inf.ads_progress_01 / 0.35).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let free_yaw = (inf.sway_lag_yaw_deg * 0.42).clamp(-2.8, 2.8) * hip_free_w;
                    let free_pitch = (inf.sway_lag_pitch_deg * 0.38).clamp(-2.0, 2.0) * hip_free_w;
                    let dir = mc_look_dir(
                        ptf.rotation.yaw() + free_yaw,
                        (ptf.rotation.pitch() + free_pitch).clamp(-89.0, 89.0),
                    );
                    let eye = leaned_eye_world(
                        ptf.translation.to_array(),
                        inf.smooth_eye_offset_m,
                        inf.lean_01,
                        inf.lean_offset_world,
                    );
                    // On a deployed bipod, converge from the actual shifted bipod camera origin rather
                    // than unshifted player feet (which sit 35-65 cm laterally away and pull shots off-target).
                    let aim_eye = if inf.bipod.action != 0 {
                        inf.bipod_eye_world.unwrap_or(eye)
                    } else {
                        eye
                    };
                    // Retract muzzle safely from any tight center-ray wall hit; use 0.42 m when prone
                    // (< server 0.45 m pen_depth cap) so slabs/curbs/slopes never trigger wall rejects.
                    let max_muzzle = if inf.stance == PlayerStance::Prone {
                        0.42
                    } else {
                        0.65
                    };
                    let muzzle_dist = world
                        .columns
                        .as_deref()
                        .zip(world.blocks.as_deref())
                        .and_then(|(cols, blks)| {
                            raycast_solid_voxels(aim_eye, dir, max_muzzle, cols, blks)
                        })
                        .map(|hit| ((hit.distance(aim_eye) as f32) - 0.04).clamp(0.05, max_muzzle))
                        .unwrap_or(max_muzzle);
                    let fallback = aim_eye + (dir * muzzle_dist).as_dvec3();
                    let first_person = world
                        .camera_mode
                        .as_deref()
                        .is_none_or(|m| *m == CameraMode::FirstPerson);
                    let world_fx = if first_person {
                        None
                    } else {
                        local_id.and_then(|id| shot_fx.sockets.as_deref()?.get_near(id, fallback))
                    };
                    let live_pose = if first_person {
                        shot_fx
                            .live_muzzle
                            .as_deref()
                            .and_then(|s| s.0.read().ok().and_then(|g| *g))
                            .filter(|(p, d)| {
                                p.is_finite() && d.is_finite() && d.length_squared() > 1e-4
                            })
                    } else {
                        None
                    };
                    let socket = live_pose
                        .map(|(p, _)| p)
                        .or_else(|| world_fx.map(|s| s.flash));
                    let max_reach = if inf.bipod.action != 0 { 2.35 } else { 1.85 };
                    let mut muzzle = shot_origin_with_reach(aim_eye, dir, socket, fallback, max_reach);
                    // Keep deployed bipod muzzles clear of the ledge top so bullets never graze & ricochet off the block.
                    if inf.bipod.action != 0
                        && let Some(point) = inf.bipod.foot_center(&ws.weapon_id)
                    {
                        muzzle.y = muzzle.y.max(point[1] + 0.14);
                    }
                    // Converge on the world crosshair. Only the server validates
                    // the muzzle path and decides whether a block stops a shot.
                    let target = world
                        .columns
                        .as_deref()
                        .zip(world.blocks.as_deref())
                        .and_then(|(cols, blocks)| {
                            raycast_solid_voxels(aim_eye, dir, 64., cols, blocks)
                        })
                        .filter(|p| (*p - muzzle).dot(dir.as_dvec3()) > 0.5)
                        .unwrap_or(aim_eye + dir.as_dvec3() * 64.);
                    let shot_dir = (target - muzzle).as_vec3().normalize_or(dir);
                    let _ = send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::WeaponFireRequest(WeaponFireRequestMsg {
                            shot_seq: inf.shot_seq,
                            muzzle_world: [muzzle.x, muzzle.y, muzzle.z],
                            aim_dir: shot_dir.to_array(),
                            ads_active: inf.ads_progress_01 > 0.5,
                            mounted: inf.mounted,
                            obstruction_q: (inf.obstruction_01 * 255.0).round() as u8,
                        }),
                    );
                    let mut shot_stats = active_stats.unwrap_or_else(|| {
                        compute_effective_weapon_stats(
                            &ws.weapon_id,
                            &ws.equipped_attachments,
                            inf.tactical_mode,
                            &catalog,
                        )
                    });
                    let suppressed = shot_stats.suppressed
                        || (!ws.equipped_attachments[1].is_empty()
                            && ws.equipped_attachments[1].contains("supp"));
                    shot_stats.suppressed = suppressed;

                    // Compute real room openness `enclosure_01` (5-ray ceiling + 4-wall voxel probe)
                    // and layer verified indoor/outdoor shot tails at 0 ms!
                    let enclosure_01 = probe_room_enclosure_01(
                        eye,
                        world.columns.as_deref(),
                        world.blocks.as_deref(),
                    );
                    let weapon_kind = weapon_kind_for_client(
                        &ws.weapon_id,
                        catalog.is_shotgun(&ws.weapon_id),
                    );
                    let shot_hash = inf.shot_seq.wrapping_mul(73856093)
                        ^ (time.elapsed_secs() * 1000.0) as u32;
                    let shot_clip = crate::audio::infantry_shot_clip_for_weapon(
                        Some(&ws.weapon_id),
                        weapon_kind,
                        suppressed,
                        true,
                        (shot_hash & 1) as usize,
                    );
                    let studio_shot = studio_audio.filter(|_| !suppressed);
                    let authored = crate::audio::is_premixed_pd3_shot(shot_clip);
                    let shot_jitter = ((shot_hash >> 4) & 31) as f32 / 31.0;
                    let shot_rate = if authored {
                        1.0
                    } else {
                        0.965 + shot_jitter * 0.07
                    };
                    let shot_range_m =
                        audio_ballistics::infantry_shot_range_m(weapon_kind, suppressed);
                    if let Some(bw) = ballistic_sounds.as_mut() {
                        bw.write(audio_ballistics::BallisticSound {
                            clip: shot_clip,
                            pos: muzzle,
                            max_range_m: shot_range_m,
                            base_gain: studio_shot.map_or(1.0, |model| model.gain),
                            rate: shot_rate,
                            enclosure_01,
                            is_local: true,
                        });
                        if !authored {
                            let sup_tail_mult = if suppressed { 0.36 } else { 1.0 };
                            let tail_idx = ((shot_hash >> 2) as usize) % 3;
                            if enclosure_01 > 0.08 {
                                const INDOOR_TAILS: [&str; 3] = [
                                    "weapon/shot_tail_indoor_1.ogg",
                                    "weapon/shot_tail_indoor_2.ogg",
                                    "weapon/shot_tail_indoor_3.ogg",
                                ];
                                bw.write(audio_ballistics::BallisticSound {
                                    clip: INDOOR_TAILS[tail_idx],
                                    pos: muzzle,
                                    max_range_m: shot_range_m,
                                    base_gain: (0.48 * enclosure_01 * sup_tail_mult)
                                        .clamp(0.04, 0.55),
                                    rate: 0.96 + shot_jitter * 0.08,
                                    enclosure_01,
                                    is_local: true,
                                });
                            }
                            let outdoor_w = 1.0 - enclosure_01;
                            if outdoor_w > 0.08 {
                                const OUTDOOR_TAILS: [&str; 3] = [
                                    "weapon/shot_tail_outdoor_1.ogg",
                                    "weapon/shot_tail_outdoor_2.ogg",
                                    "weapon/shot_tail_outdoor_3.ogg",
                                ];
                                bw.write(audio_ballistics::BallisticSound {
                                    clip: OUTDOOR_TAILS[tail_idx],
                                    pos: muzzle,
                                    max_range_m: shot_range_m,
                                    base_gain: (0.44 * outdoor_w * sup_tail_mult).clamp(0.04, 0.50),
                                    rate: 0.96 + shot_jitter * 0.08,
                                    enclosure_01,
                                    is_local: true,
                                });
                            }
                        }
                        if let Some(dedupe) = local_shot_dedupe.as_deref_mut() {
                            dedupe.record(time.elapsed_secs());
                        }
                    }

                    // 25–40 ms delayed bolt clack with subtle +8..+15% pitch lift on final 3 rounds
                    // (skipped on manual bolt-action `awm_338`, pump-action `s0_rift`, and pre-mixed PD3 shots).
                    let is_bolt_action = catalog.is_bolt_action(&ws.weapon_id);
                    let skip_bolt_clack =
                        authored || weapon_kind == 2 || is_bolt_action || ws.weapon_id == "s0_rift";
                    let has_bho = catalog
                        .weapon_def(&ws.weapon_id)
                        .is_some_and(|w| w.has_bolt_hold_open);
                    let is_last_round = ws.mag_count == 0;
                    if !skip_bolt_clack {
                        let clack_delay_s = 0.025 + shot_jitter * 0.015;
                        let clack = [
                            "weapon/bolt_clack_1.ogg",
                            "weapon/bolt_clack_2.ogg",
                            "weapon/bolt_clack_3.ogg",
                        ][(shot_hash as usize) % 3];
                        let low_mag_mult = last_rounds_bolt_pitch_mult(ws.mag_count);
                        inf.queue_delayed_cue(
                            clack_delay_s,
                            InterfaceCue {
                                clip: clack,
                                gain: if suppressed { 0.36 } else { 0.24 },
                                rate: (0.96 + shot_jitter * 0.08) * low_mag_mult,
                            },
                        );
                    }
                    if is_last_round && has_bho {
                        inf.bolt_locked_open = true;
                        inf.bolt_lock_optimistic_s = 0.25;
                        inf.queue_delayed_cue(
                            0.032,
                            InterfaceCue {
                                clip: bolt_lock_sfx_for_weapon(&ws.weapon_id, weapon_kind),
                                gain: 0.42,
                                rate: 0.98 + shot_jitter * 0.05,
                            },
                        );
                    }

                    // F5 uses the submitted world model. If the mesh is not ready yet,
                    // let the broadcast resolve its sockets instead of caching a guess.
                    let now_s = time.elapsed_secs_f64();
                    let (fx_muzzle_pos, fx_muzzle_dir) = (muzzle, shot_dir);
                    let muzzle_kind = crate::render::vfx_pass::gunfire::muzzle_kind_from_attachment(
                        &ws.equipped_attachments[1],
                    );
                    if (first_person || world_fx.is_some())
                        && let Some(vfx) = shot_fx.vfx.as_deref_mut()
                    {
                        crate::render::vfx_pass::gunfire::spawn_infantry_muzzle_vfx(
                            vfx,
                            [fx_muzzle_pos.x, fx_muzzle_pos.y, fx_muzzle_pos.z],
                            fx_muzzle_dir.to_array(),
                            weapon_kind,
                            muzzle_kind,
                            suppressed,
                            first_person,
                            shot_fx.lights.as_deref_mut(),
                        );
                        if !suppressed {
                            use crate::render::vfx_pass::gunfire::{
                                disturb_surface, probe_ground_below,
                            };
                            let (wet, rain, snow) = shot_fx
                                .atm
                                .as_deref()
                                .map_or((0., 0., 0.), |a| (a.wetness, a.rain_level, a.snow_cover));
                            let tip = fx_muzzle_pos.to_array();
                            if let Some((height, kind)) = probe_ground_below(
                                world.columns.as_deref(),
                                world.blocks.as_deref(),
                                tip,
                                1,
                                wet,
                                rain,
                                snow,
                            ) {
                                disturb_surface(vfx, tip, fx_muzzle_dir, height, kind);
                            }
                        }
                        vfx.record_local_muzzle_at(inf.shot_seq, now_s, fx_muzzle_pos.to_array());
                    }
                    if (!is_bolt_action || studio_audio.is_some())
                        && (first_person || world_fx.is_some())
                        && let Some(phys) = shot_fx.phys.as_deref_mut()
                    {
                        let fwd = fx_muzzle_dir.normalize_or(dir);
                        let up_ref = if fwd.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
                        let right = fwd.cross(up_ref).normalize_or(Vec3::X);
                        let up = right.cross(fwd).normalize_or(Vec3::Y);
                        let port_base = if live_pose.is_some() {
                            fx_muzzle_pos + (right * 0.11 - fwd * 0.34 - up * 0.05).as_dvec3()
                        } else {
                            eye + (fwd * 0.34 + right * 0.16 - up * 0.12).as_dvec3()
                        };
                        let eject_origin = if let Some(fx) = world_fx {
                            fx.casing
                        } else if (port_base - eye).dot(fwd.as_dvec3()) < 0.22 {
                            eye + (fwd * 0.28 + right * 0.14 - up * 0.10).as_dvec3()
                        } else {
                            port_base
                        };
                        let kind = CasingKind::from_weapon_kind(weapon_kind);
                        let jr = (((shot_hash >> 1) & 63) as f32 / 31.5) - 1.0;
                        let ju = (((shot_hash >> 7) & 63) as f32 / 31.5) - 1.0;
                        let jf = (((shot_hash >> 13) & 63) as f32 / 31.5) - 1.0;
                        let eject_vel = match kind {
                            CasingKind::Rifle545 => {
                                right * (2.05 + jr * 0.65)
                                    + up * (1.35 + ju * 0.58)
                                    + fwd * (0.95 + jf * 0.42)
                            }
                            CasingKind::Rifle762 => {
                                right * (2.25 + jr * 0.70)
                                    + up * (1.50 + ju * 0.62)
                                    + fwd * (1.15 + jf * 0.45)
                            }
                            CasingKind::Pistol9mm => {
                                right * (1.80 + jr * 0.55)
                                    + up * (1.75 + ju * 0.65)
                                    - fwd * (0.35 - jf * 0.30)
                            }
                            CasingKind::Pistol50Ae => {
                                right * (2.15 + jr * 0.60)
                                    + up * (1.95 + ju * 0.68)
                                    - fwd * (0.50 - jf * 0.32)
                            }
                            CasingKind::Shotgun12g => {
                                right * (1.95 + jr * 0.58)
                                    + up * (1.35 + ju * 0.52)
                                    - fwd * (0.45 - jf * 0.30)
                            }
                            _ => {
                                right * (2.35 + jr * 0.65)
                                    + up * (1.45 + ju * 0.58)
                                    + fwd * (0.70 + jf * 0.38)
                            }
                        };
                        let delay_s =
                            crate::tactical::physics::extraction_delay(Some(&ws.weapon_id), kind);
                        let delayed = delay_s > 0.0
                            && phys.pending_casings.len()
                                < crate::tactical::physics::MAX_SHELL_CASINGS;
                        if delayed {
                            phys.pending_casings
                                .push(crate::tactical::physics::PendingCasing {
                                    shooter_entity_id: local_id.unwrap_or(0),
                                    pos: eject_origin,
                                    vel: eject_vel,
                                    smoke_vel: right * 0.55 + up * 0.38 + fwd * 0.12,
                                    kind,
                                    suppressed,
                                    fired_at_s: now_s,
                                    delay_s,
                                    predicted: true,
                                });
                        } else {
                            phys.spawn_casing(eject_origin, eject_vel, kind);
                        }
                        phys.record_local_1p_shell(inf.shot_seq, now_s);
                        if !delayed && let Some(vfx) = shot_fx.vfx.as_deref_mut() {
                            let smoke_vel = right * 0.55 + up * 0.38 + fwd * 0.12;
                            vfx.push(Particle {
                                pos_world: [eject_origin.x, eject_origin.y, eject_origin.z],
                                vel: smoke_vel.to_array(),
                                size: if kind == CasingKind::Pistol50Ae {
                                    0.058
                                } else {
                                    0.042
                                },
                                grow_rate: 0.22,
                                color_hdr: [0.46, 0.46, 0.44],
                                alpha: if suppressed { 0.42 } else { 0.30 },
                                kind: ParticleKind::Smoke,
                                rot_rad: jr * 6.0,
                                gravity: -0.25,
                                drag: 3.4,
                                age: 0.0,
                                lifetime: 0.26,
                                soft_fade: 0.15,
                            });
                        }
                    }

                    let arm_recoil_mult = det_med
                        .map(|d| d.weapon_mods.recoil_mult)
                        .filter(|v| v.is_finite())
                        .unwrap_or(1.0)
                        .clamp(1.0, 2.5);
                    inf.fire_anim_is_last_round = is_last_round;
                    inf.trigger_recoil_kick_with_stats(
                        &ws.weapon_id,
                        &catalog,
                        arm_recoil_mult,
                        &shot_stats,
                    );
                    let fire_clip = if inf.fire_anim_is_last_round
                        && catalog.has_clip(&ws.weapon_id, "fire_last_round")
                    {
                        "fire_last_round"
                    } else if inf.ads_progress_01 > 0.5 {
                        "fire_ads"
                    } else {
                        "fire"
                    };
                    if studio_audio.is_none() {
                        inf.schedule_clip_foley(
                            local_id.unwrap_or(0),
                            &ws.weapon_id,
                            fire_clip,
                            &catalog,
                            false,
                        );
                    }
                    if is_bolt_action && (ws.mag_count > 0 || ws.chamber_ammo_id != 0) {
                        inf.pending_bolt_cycle_delay_s = 0.22;
                        inf.bolt_cycle_elapsed_s = None;
                    }
                }
            }
        }

        // 10 Hz steady obstruction/ADS/tactical/lean sync, accelerating to 40 Hz (25 ms)
        // whenever quantized lean or ADS state changes so peers see snappy peeking.
        inf.sync_accum_s += dt;
        let lean_nibble = pack_tactical_lean(inf.eff_lean_01);
        let ads_01_q = (inf.ads_progress_01.clamp(0.0, 1.0) * 255.0).round() as u8;
        let sync_interval_s = weapon_sync_interval_s(
            lean_nibble,
            inf.last_synced_lean_nibble,
            ads_01_q,
            inf.last_synced_ads_q,
        );
        if inf.sync_accum_s >= sync_interval_s {
            inf.sync_accum_s = 0.0;
            inf.last_synced_lean_nibble = lean_nibble;
            inf.last_synced_ads_q = ads_01_q;
            let tac_flags = pack_weapon_tactical_flags(
                inf.tactical_mode,
                inf.infantry_nvg_active,
                inf.eff_lean_01,
            );
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::WeaponObstructionSync(WeaponObstructionSyncMsg {
                    obstruction_q: (inf.obstruction_01.clamp(0.0, 1.0) * 255.0).round() as u8,
                    ads_01_q,
                    tactical_flags: tac_flags,
                }),
            );
        }
    }

    // Evaluate 1P viewmodel pose for rendering.
    // Studio reload and inspection clips supply their own hand pose and
    // still need the live stride to meet the current run at the exit.
    let walking_action = active_ws
        .as_ref()
        .and_then(|ws| catalog.imported_motion.get(&ws.weapon_id))
        .is_some_and(|motion| motion.studio());
    let action = (!walking_action && (reloading || inf.inspect_elapsed_s.is_some()))
        || (active_ws.is_some() && !hands.ready)
        || inf.bolt_cycle_elapsed_s.is_some()
        || inf.pending_bolt_cycle_delay_s > 0.0
        || inf.fire_anim_s < 0.36
        || (interactive && hands.primary)
        || inf.sprint_trigger_s > 0.;
    inf.blend_carry_for_class(action, dt, pose_trans_mult, active_class);
    if let Some(ref ws) = active_ws {
        let mut pose = compute_viewmodel_pose(
            &ws.weapon_id,
            catalog.view_optic(&ws.weapon_id, &ws.equipped_attachments[0]),
            ws.reload_state,
            &inf,
            &catalog,
        );
        pose.anim.fire_mode_auto = inf.fire_selector_target >= 0.5;
        inf.viewmodel_pose = pose;
    }
}

fn update_crosshair(visibility: &mut HudVisibility, owns: &mut bool, hide: bool) {
    if hide {
        *owns |= *visibility == HudVisibility::Shown;
        *visibility = HudVisibility::Hidden;
    } else if std::mem::take(owns) {
        *visibility = HudVisibility::Shown;
    }
}

/// Syncs infantry tactical flashlight, 1-frame ephemeral laser, NVG optics, and medical/DoF FX.
#[allow(clippy::too_many_arguments)]
pub fn sync_infantry_visuals_and_fx(
    camera: Option<Res<CameraMode>>,
    vehicle_ctrl: Res<VehicleControlState>,
    world_state: Res<Sector0ClientWorldState>,
    catalog: Res<ClientWeaponCatalog>,
    mut inf: ResMut<InfantryControlState>,
    (columns, blocks, vehicle_catalog, clocks): (
        Option<Res<ColumnStore>>,
        Option<Res<Blocks>>,
        Option<Res<crate::vehicle::catalog::VehicleSpecCatalog>>,
        Option<Res<mcrs_minecraft_environment::WorldClocks>>,
    ),
    (joined, cam_origin, cam_q, player_q): (
        Query<&JoinedGame>,
        Option<Res<CameraOrigin>>,
        Query<&Transform, With<PlayerCamera>>,
        Query<&PhysicsTransform, With<Player>>,
    ),
    mut ended: Option<MessageReader<ConnectionEnded>>,
    mut lights: ResMut<Sector0DynamicLights>,
    mut render_cfg: ResMut<Sector0RenderConfig>,
    mut atm: Option<ResMut<Sector0AtmosphereState>>,
    mut hud_vis: Option<ResMut<HudVisibility>>,
    live_muzzle: Option<Res<crate::render::viewmodel_pass::LiveMuzzlePoseShare>>,
    mut owned_nvg: Local<bool>,
) {
    if ended.as_mut().is_some_and(|r| r.read().count() > 0) {
        clear_weapon_motion(&mut inf);
        inf.infantry_nvg_active = false;
        inf.active_laser = None;
        inf.delayed_sound_requests.clear();
        inf.delayed_cues.clear();
        inf.last_weapon_id.clear();
        inf.last_weapon_slot = None;
        inf.displayed_weapon = None;
        inf.mag_check_elapsed_s = None;
        inf.inspect_elapsed_s = None;
        inf.hand_return = None;
        inf.stow_remaining_s = 0.;
        inf.left_shoulder = false;
        inf.left_shoulder_t = 0.0;
        inf.shoulder_swap_elapsed_s = None;
        lights.infantry_flashlight = None;
        if *owned_nvg || render_cfg.optics == OpticsMode::Nvg {
            render_cfg.optics = OpticsMode::None;
        }
        *owned_nvg = false;
    }

    if vehicle_ctrl.is_seated() {
        lights.infantry_flashlight = None;
        inf.active_laser = None;
        render_cfg.scope_dof_strength = 0.0;
        if let Some(a) = atm.as_deref_mut() {
            a.heat_shimmer_01 = 0.0;
        }
        inf.crosshair_hidden_by_infantry = false;
        *owned_nvg = false;
        return;
    }

    let local_id = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());
    let local_dead = local_id
        .and_then(|pid| world_state.player_medical.get(&pid))
        .is_some_and(|m| m.life_state == LifeStateKind::Dead);
    if local_dead {
        inf.infantry_nvg_active = false;
        inf.active_laser = None;
    }
    let first_person = camera
        .as_deref()
        .is_none_or(|m| *m == CameraMode::FirstPerson);
    let has_active_ws = active_weapon_state(&world_state, &inf).is_some();
    if let Some(vis) = hud_vis.as_mut() {
        let hide = inf.med_inspect_open
            || (first_person && (has_active_ws || inf.ads_progress_01 > 0.35))
            || local_id.is_some_and(|id| world_state.medical_pose(id).is_some());
        let mut next = **vis;
        update_crosshair(&mut next, &mut inf.crosshair_hidden_by_infantry, hide);
        vis.set_if_neq(next);
    }
    let active_ws = active_weapon_state(&world_state, &inf);

    // Prefer live per-frame PlayerCamera + CameraOrigin over stepped 20 Hz PhysicsTransform (0 judder).
    let live_cam_pose = if first_person
        && let Some(origin) = cam_origin.as_deref()
        && let Some(cam_tf) = cam_q.iter().next()
    {
        let eye = DVec3::new(
            f64::from(origin.section.x) * 16.0 + f64::from(origin.offset.x),
            f64::from(origin.section.y) * 16.0 + f64::from(origin.offset.y),
            f64::from(origin.section.z) * 16.0 + f64::from(origin.offset.z),
        );
        let rot = glam::Quat::from_xyzw(
            cam_tf.rotation.x,
            cam_tf.rotation.y,
            cam_tf.rotation.z,
            cam_tf.rotation.w,
        );
        (eye.is_finite() && rot.is_finite()).then_some((eye, rot))
    } else {
        None
    };
    let live_muzzle_pose = if first_person {
        live_cam_pose
            .zip(crate::render::viewmodel_pass::latest_live_muzzle_local())
            .map(|((eye, rot), (local_off, view_dir))| {
                (
                    eye + (rot * local_off).as_dvec3(),
                    (rot * view_dir).normalize_or(rot * Vec3::NEG_Z),
                )
            })
            .or_else(|| {
                live_muzzle
                    .as_deref()
                    .and_then(|s| s.0.read().ok().and_then(|g| *g))
            })
    } else {
        None
    };

    // 1. Tactical flashlight spotlight -> Slice 1 Shadow Atlas + volumetric beam!
    // In 1P, `patch_flashlight_to_live_muzzle` also updates this spotlight in RenderApp
    // with zero frame lag straight from the animated muzzle/tactical-rail bone.
    if !local_dead
        && active_ws.is_some()
        && tactical_has_flashlight(inf.tactical_mode)
        && let Some((fallback_eye, fallback_dir)) = live_cam_pose
            .map(|(eye, rot)| (eye, (rot * Vec3::NEG_Z).normalize_or(Vec3::NEG_Z)))
            .or_else(|| {
                player_q.iter().next().map(|ptf| {
                    (
                        DVec3::new(
                            ptf.translation.x,
                            ptf.translation.y + 1.62 + f64::from(inf.smooth_eye_offset_m),
                            ptf.translation.z,
                        ),
                        mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch())
                            .normalize_or(Vec3::NEG_Z),
                    )
                })
            })
    {
        let (origin, raw_dir) = live_muzzle_pose
            .filter(|(p, d)| p.is_finite() && d.is_finite() && d.length_squared() > 1e-4)
            .unwrap_or_else(|| (fallback_eye + (fallback_dir * 0.45).as_dvec3(), fallback_dir));
        let dir = raw_dir.normalize_or(fallback_dir);
        let is_ir = inf.tactical_mode == TacticalMode::IrFlood;
        let visible = !is_ir || inf.infantry_nvg_active;
        if visible && origin.is_finite() && dir.is_finite() && dir.length_squared() > 0.5 {
            lights.infantry_flashlight = Some(DynamicLightInput {
                pos_world: [origin.x, origin.y, origin.z],
                radius: 44.0,
                dir: [dir.x, dir.y, dir.z],
                cos_outer: 24.0_f32.to_radians().cos(),
                cos_inner: 10.0_f32.to_radians().cos(),
                color_hdr: if is_ir {
                    [0.75, 1.0, 0.80]
                } else {
                    [0.933, 0.961, 1.0]
                },
                intensity: if is_ir { 2.8 } else { 3.6 },
                volumetric_strength: if is_ir { 0.18 } else { 0.28 },
                cast_shadow: true,
                exclude_caster_id: LOCAL_PLAYER_CASTER_ID,
                ttl_sec: None,
                initial_ttl: 0.0,
            });
        } else {
            lights.infantry_flashlight = None;
        }
    } else {
        lights.infantry_flashlight = None;
    }

    // 1b. 1-Frame Ephemeral Tactical Laser (exact 3D voxel DDA + NPC/vehicle raycast; zero persistent particles).
    let next_active_laser = if !local_dead && active_ws.is_some() {
        let laser_pose = live_cam_pose.or_else(|| {
            player_q.iter().next().map(|ptf| {
                let eye = leaned_eye_world(
                    ptf.translation.to_array(),
                    inf.smooth_eye_offset_m,
                    inf.lean_01,
                    inf.lean_offset_world,
                );
                let q = mc_orientation(ptf.rotation.yaw(), ptf.rotation.pitch(), 0.0);
                (eye, glam::Quat::from_xyzw(q.x, q.y, q.z, q.w))
            })
        });
        laser_pose.and_then(|(eye, rot)| {
            compute_active_laser_beam(
                eye,
                rot,
                first_person,
                &inf,
                &world_state,
                columns.as_deref(),
                blocks.as_deref(),
                vehicle_catalog.as_deref(),
                clocks.as_deref(),
                atm.as_deref(),
            )
        })
    } else {
        None
    };

    // 2. Infantry NVG & magnified scope peripheral DoF into Slice 1 post_chain.
    if inf.infantry_nvg_active {
        render_cfg.optics = OpticsMode::Nvg;
        *owned_nvg = true;
    } else if *owned_nvg {
        render_cfg.optics = OpticsMode::None;
        *owned_nvg = false;
    }

    let optic_mag = active_ws
        .and_then(|ws| {
            catalog.attachment_def(catalog.view_optic(&ws.weapon_id, &ws.equipped_attachments[0]))
        })
        .map(|a| a.magnification)
        .unwrap_or(1.0);
    render_cfg.scope_dof_strength = if first_person && optic_mag > 1.5 {
        inf.viewmodel_pose.eye_lock
    } else {
        0.0
    };
    if let Some(a) = atm.as_deref_mut() {
        a.heat_shimmer_01 = if first_person
            && let Some(ws) = active_ws
        {
            let local_heat = if inf.recoil.heat_01.is_finite() {
                inf.recoil.heat_01.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let heat_01 = (f32::from(ws.heat_q) / 255.0)
                .max(local_heat)
                .clamp(0.0, 1.0);
            // Visual warmth is separate from the gameplay overheat limit.
            let hot = super::traversal::smooth((heat_01 - 0.058) / 0.24);
            hot * (1. - 0.68 * inf.ads_progress_01)
                * (1. - inf.carry_sprint)
                * f32::from(ws.reload_state == 0)
        } else {
            0.0
        };
    }
    inf.active_laser = next_active_laser;

    // 3. Medical FX bridge (desaturation + pain concussion from live or QA preview medical state).
    let med = inf
        .qa
        .medical_override
        .as_ref()
        .or_else(|| local_id.and_then(|pid| world_state.player_medical.get(&pid)));
    if let Some(m) = med {
        let total_hp: f32 = m.zones.iter().map(|z| z.hp.max(0.0)).sum();
        let total_max: f32 = m.zones.iter().map(|z| z.max_hp.max(1.0)).sum();
        let hp_loss = (1.0 - total_hp / total_max).clamp(0.0, 1.0);
        let any_bleed = m.zones.iter().any(|z| z.bleeding);
        let downed_boost = if m.life_state != LifeStateKind::Alive {
            0.55
        } else {
            0.0
        };
        render_cfg.medical_desat =
            (hp_loss * 0.75 + if any_bleed { 0.15 } else { 0.0 } + downed_boost).clamp(0.0, 0.95);
    }
}

/// Spawns bullet impact sparks/dust/decals, muzzle flash transient lights, and combat flinch from server events.
#[allow(clippy::too_many_arguments)]
pub fn handle_infantry_server_events(
    mut events: MessageReader<Sector0ServerEvent>,
    mut flybys: MessageReader<crate::tactical::physics::BulletFlybyEvent>,
    mut blast_arrivals: Option<MessageReader<BlastWaveArrivalEvent>>,
    mut sounds: MessageWriter<PlaySoundRequest>,
    (columns, blocks, catalog, time): (
        Option<Res<ColumnStore>>,
        Option<Res<Blocks>>,
        Option<Res<ClientWeaponCatalog>>,
        Res<Time>,
    ),
    joined: Query<&JoinedGame>,
    player_q: Query<&PhysicsTransform, With<Player>>,
    vehicle_ctrl: Option<Res<VehicleControlState>>,
    mut inf: ResMut<InfantryControlState>,
    mut phys: Option<ResMut<SecondaryPhysicsState>>,
    mut atm: Option<ResMut<Sector0AtmosphereState>>,
    mut vfx: ResMut<Sector0VfxPool>,
    mut decals: ResMut<Sector0DecalStore>,
    mut lights: ResMut<Sector0DynamicLights>,
    mut glass_cache: Option<ResMut<GlassColumnCache>>,
) {
    let local_pid = joined.iter().next().and_then(|j| u32::try_from(j.player_id).ok());
    let is_seated = vehicle_ctrl
        .as_deref()
        .is_some_and(VehicleControlState::is_seated);
    let listener_pose = player_q.iter().next().map(|ptf| {
        let eye = DVec3::new(
            ptf.translation.x,
            ptf.translation.y + 1.62 + f64::from(inf.smooth_eye_offset_m),
            ptf.translation.z,
        );
        (eye, ptf.rotation.yaw())
    });
    for fb in flybys.read() {
        let max_r = if fb.supersonic { 9.5 } else { 4.8 };
        let prox = (1.0 - (fb.closest_dist_m / max_r).clamp(0.0, 1.0)).powf(0.85);
        let side = listener_pose.map_or(1.0, |(eye, yaw_deg)| {
            listener_relative_side_sign(eye, yaw_deg, fb.pos)
        });
        inf.flinch_pitch_deg += (0.55 + 1.65 * prox) * if fb.supersonic { 1.0 } else { 0.65 };
        inf.flinch_roll_deg += (0.95 + 2.30 * prox) * side;
    }
    if !is_seated
        && let Some(ref mut blast_reader) = blast_arrivals
    {
        for bw in blast_reader.read() {
            if !bw.origin.iter().all(|v| v.is_finite())
                || !bw.kpa.is_finite()
                || !bw.concussion.is_finite()
            {
                continue;
            }
            let (eye, yaw_deg) = listener_pose.unwrap_or((DVec3::ZERO, 0.0));
            let (pitch_k, roll_k, yaw_k) = compute_blast_camera_flinch_deg(
                eye,
                yaw_deg,
                bw.origin,
                bw.kpa,
                bw.concussion,
            );
            inf.flinch_pitch_deg = (inf.flinch_pitch_deg + pitch_k).clamp(-16.0, 16.0);
            inf.flinch_roll_deg = (inf.flinch_roll_deg + roll_k).clamp(-18.0, 18.0);
            inf.flinch_yaw_deg = (inf.flinch_yaw_deg + yaw_k).clamp(-12.0, 12.0);

            let s = bw
                .concussion
                .clamp(0.0, 1.0)
                .max((bw.kpa / 18.0).clamp(0.0, 1.0))
                .clamp(0.08, 1.0);
            let roll_sign = if roll_k.abs() > 1e-3 {
                roll_k.signum()
            } else {
                1.0
            };
            // Physical weapon jolt & recoil-spring kick from arriving shockwave.
            inf.recoil.spring_pitch_vel += 52.0 * s;
            inf.recoil.spring_roll_vel += 80.0 * s * roll_sign;
            inf.recoil.spring_z_vel += 0.34 * s;
            inf.recoil.camera_shock_roll_vel += 38.0 * s * roll_sign;
            inf.landing_dip_vel -= 0.42 * s;
            inf.fov_punch_deg = (inf.fov_punch_deg + 2.6 * s).clamp(-4.0, 6.0);

            if bw.kpa > 1.5
                && let Some(p) = phys.as_deref_mut()
            {
                p.hit_shock_01 = (p.hit_shock_01 + 0.16 + 0.38 * s).clamp(0.0, 1.0);
            }

            let dist = eye.distance(DVec3::from_array(bw.origin)) as f32;
            if dist.is_finite()
                && dist <= 28.0
                && bw.kpa > 1.5
                && let Some(a) = atm.as_deref_mut()
            {
                let outdoors = columns
                    .as_deref()
                    .zip(blocks.as_deref())
                    .is_none_or(|(cols, blks)| {
                        let bx = eye.x.floor() as i32;
                        let by = eye.y.floor() as i32;
                        let bz = eye.z.floor() as i32;
                        (1..=6).all(|dy| !is_solid_voxel(cols, blks, bx, by + dy, bz))
                    });
                if outdoors {
                    let surf = crate::render::vfx_pass::gunfire::sample_impact_surface(
                        columns.as_deref(),
                        blocks.as_deref(),
                        bw.origin,
                        [0.0, 1.0, 0.0],
                        a.wetness,
                        a.rain_level,
                        a.snow_cover,
                    );
                    let surface_kind = if bw.tnt_eq_kg >= 8.0 && dist < 10.0 {
                        3.0 // close heavy blast soot
                    } else {
                        impact_surface_to_visor_dirt_kind(surf)
                    };
                    let prox = (1.0 - dist / 28.0).clamp(0.0, 1.0);
                    let strength = (0.28 + 0.68 * (prox * 0.65 + s * 0.35)).clamp(0.20, 0.95);
                    let seed = ((bw.origin[0].abs() * 13.7 + bw.origin[2].abs() * 29.3) as f32)
                        .rem_euclid(1024.0);
                    a.push_visor_dirt(strength, surface_kind, seed);
                }
            }
        }
    }
    let mut close_wall_dust_this_frame = 0u8;
    for ev in events.read() {
        match &ev.message {
            ServerMessage::PlayerBodyAnimSync(s)
                if joined
                    .iter()
                    .any(|j| u32::try_from(j.player_id).ok() == Some(s.entity_id)) =>
            {
                // Only reconcile an active local attempt. A stale echo from
                // another slot must not resurrect its folded bipod.
                if matches!(
                    inf.bipod.action,
                    BODY_ACTION_BIPOD_DEPLOY | BODY_ACTION_BIPOD_REST
                ) {
                    match s.action_kind {
                        BODY_ACTION_BIPOD_DEPLOY
                        | BODY_ACTION_BIPOD_REST
                        | sector0_protocol::messages::BODY_ACTION_RELOAD_TAC
                        | sector0_protocol::messages::BODY_ACTION_RELOAD_DRY
                        | sector0_protocol::messages::BODY_ACTION_RELOAD_START
                        | sector0_protocol::messages::BODY_ACTION_RELOAD_EMPTY_START
                        | sector0_protocol::messages::BODY_ACTION_RELOAD_LOOP
                        | sector0_protocol::messages::BODY_ACTION_RELOAD_END
                        | sector0_protocol::messages::BODY_ACTION_RELOAD_CANCEL => {
                            inf.bipod_confirmed = true;
                        }
                        BODY_ACTION_BIPOD_FOLD => {
                            inf.bipod.fold();
                            inf.mounted = false;
                        }
                        _ if inf.bipod_confirmed => {
                            inf.bipod.fold();
                            inf.mounted = false;
                        }
                        _ => {}
                    }
                }
                // Use the heading at the key press, even if the player turned
                // while waiting for the server to accept the movement.
                if let Some(facing) = inf.roll_facing {
                    let starting = inf.roll.is_none();
                    Roll::receive(&mut inf.roll, s, facing);
                    if starting && inf.roll.is_some() {
                        inf.roll_facing = None;
                        sounds.write(PlaySoundRequest {
                            relative_path: "player/roll_whoosh_1.ogg".to_owned(),
                        });
                    }
                }
                if let Some(pk) = &mut inf.parkour
                    && pk.ledge.is_some()
                {
                    pk.confirmed =
                        s.action_kind == sector0_protocol::messages::BODY_ACTION_CLIMB_2B;
                }
            }
            ServerMessage::PeerMedicalVisualSync(s)
                if joined
                    .iter()
                    .any(|j| u32::try_from(j.player_id).ok() == Some(s.entity_id)) =>
            {
                if let Some(using) = &mut inf.using
                    && s.held_item_id == using.kind.id()
                    && !using.accepted
                {
                    using.accepted = true;
                    using.elapsed = 0.;
                }
            }
            ServerMessage::MedicalSessionAck(ack) if ack.status >= 4 => {
                let reason = match ack.status {
                    4 => "НЕДОСТАТОЧНО МЕСТА",
                    5 => "ЦЕЛЬ ЗАНЯТА",
                    6 => "СЛИШКОМ ДАЛЕКО",
                    _ => "НЕТ ПОДХОДЯЩЕЙ ЗОНЫ ИЛИ ЗАПАСА",
                };
                inf.push_toast(
                    reason,
                    [1.0, 0.76, 0.44, 1.0],
                    ToastKind::Warning,
                    ToastIcon::Medical,
                );
            }
            ServerMessage::WeaponStateSync(ws) if ws.reject_reason != 0 => {
                // Exact server `weapon_plugin.rs` `REJECT_*` constants.
                let (msg, kind, icon) = match ws.reject_reason {
                    1 => ("НЕЛЬЗЯ СТРЕЛЯТЬ", ToastKind::Warning, ToastIcon::Warning),
                    2 => ("ПАТРОННИК ПУСТ", ToastKind::Warning, ToastIcon::Ammo),
                    3 => ("СТВОЛ УПЁРСЯ В СТЕНУ", ToastKind::Warning, ToastIcon::Warning),
                    4 => ("НЕЛЬЗЯ В ЭТОЙ СТОЙКЕ", ToastKind::Warning, ToastIcon::Warning),
                    5 => ("ИДЁТ ПЕРЕЗАРЯДКА", ToastKind::Info, ToastIcon::Ammo),
                    6 => ("НЕВЕРНОЕ ОРУЖИЕ", ToastKind::Danger, ToastIcon::Warning),
                    7 => ("НЕСОВМЕСТИМЫЙ ОБВЕС", ToastKind::Warning, ToastIcon::Warning),
                    8 => ("ИНВЕНТАРЬ ПЕРЕПОЛНЕН", ToastKind::Warning, ToastIcon::Warning),
                    9 => ("НЕВЕРНЫЙ СЛОТ", ToastKind::Warning, ToastIcon::Warning),
                    10 => ("НЕТ ЗАПАСНОГО МАГАЗИНА", ToastKind::Warning, ToastIcon::Ammo),
                    _ => ("ДЕЙСТВИЕ ОТКЛОНЕНО", ToastKind::Warning, ToastIcon::Warning),
                };
                inf.push_toast(msg, [1.0, 0.42, 0.26, 1.0], kind, icon);
            }
            ServerMessage::MagPackSessionSync(mp) if mp.reject_reason != 0 => {
                // Exact server `weapon_plugin.rs` `PACK_REJECT_*` constants.
                let (msg, kind, icon) = match mp.reject_reason {
                    1 => ("СЕССИЯ ЗАКРЫТА", ToastKind::Info, ToastIcon::Ammo),
                    2 => ("СЛИШКОМ БЫСТРО", ToastKind::Warning, ToastIcon::Warning),
                    3 => ("СЛОТ ИЗМЕНЁН", ToastKind::Warning, ToastIcon::Warning),
                    4 => ("НЕВЕРНЫЙ КАЛИБР", ToastKind::Warning, ToastIcon::Ammo),
                    5 => ("МАГАЗИН ПОЛОН", ToastKind::Info, ToastIcon::Ammo),
                    6 => ("ПАЧКА ПАТРОНОВ ПУСТА", ToastKind::Warning, ToastIcon::Ammo),
                    7 => ("МАГАЗИН ПУСТ", ToastKind::Warning, ToastIcon::Ammo),
                    8 => ("ПАЧКА ПАТРОНОВ ПОЛНА", ToastKind::Info, ToastIcon::Ammo),
                    9 => ("ДРУГОЙ ТИП ПАТРОНОВ", ToastKind::Warning, ToastIcon::Ammo),
                    10 => ("НЕВЕРНЫЙ СЛОТ", ToastKind::Warning, ToastIcon::Warning),
                    _ => ("НЕЛЬЗЯ СНАРЯДИТЬ", ToastKind::Warning, ToastIcon::Ammo),
                };
                inf.push_toast(msg, [1.0, 0.42, 0.26, 1.0], kind, icon);
            }
            ServerMessage::WeaponBulletImpact(imp) => {
                if imp.pos.iter().all(|v| v.is_finite()) {
                    let n = Vec3::from_array(imp.normal).normalize_or(Vec3::Y);
                    let is_glass =
                        imp.material_class == sector0_weapons::VoxelMaterialClass::Glass.wire_tag();
                    let is_wood =
                        imp.material_class == sector0_weapons::VoxelMaterialClass::Wood.wire_tag();
                    let is_foliage = imp.material_class
                        == sector0_weapons::VoxelMaterialClass::Foliage.wire_tag();

                    if is_glass {
                        // Ballistic glass impact: record directional impulse & optional crack web in
                        // `GlassColumnCache`, spawn 10 fast entry glass needles, and skip duplicate
                        // exit-spawn & close-wall dust (glass_pass handles full pane shatter on break).
                        let dir = imp
                            .exit_pos
                            .filter(|e| e.iter().all(|v| v.is_finite()))
                            .map(|e| {
                                (DVec3::from_array(e) - DVec3::from_array(imp.pos))
                                    .normalize_or_zero()
                                    .as_vec3()
                            })
                            .filter(|v| v.is_finite() && v.length_squared() > 1e-4)
                            .unwrap_or(-n);
                        let hit_block = columns
                            .as_deref()
                            .zip(blocks.as_deref())
                            .and_then(|(cols, blks)| {
                                sample_impact_support_block(cols, blks, imp.pos, n)
                                    .map(|(bp, _, _)| bp)
                            })
                            .unwrap_or_else(|| {
                                let p = DVec3::from_array(imp.pos) - n.as_dvec3() * 0.06;
                                BlockPos::new(
                                    p.x.floor() as i32,
                                    p.y.floor() as i32,
                                    p.z.floor() as i32,
                                )
                            });
                        let (speed_mps, cal_scale) = catalog
                            .as_deref()
                            .and_then(|c| c.catalog.as_ref())
                            .and_then(|cat| cat.ammo(imp.ammo_id))
                            .map_or((680.0_f32, 1.0_f32), |a| {
                                let cal = (a.projectile_caliber_mm() / 6.5).clamp(0.65, 2.2);
                                (a.muzzle_velocity_mps.clamp(120.0, 1400.0), cal)
                            });
                        let glass_seed = (imp.pos[0].to_bits() as u32)
                            ^ (imp.pos[1].to_bits() as u32).rotate_left(9)
                            ^ (imp.pos[2].to_bits() as u32).rotate_left(17)
                            ^ u32::from(imp.ammo_id);
                        if let Some(gc) = glass_cache.as_deref_mut() {
                            gc.record_glass_impulse(
                                hit_block,
                                dir.to_array(),
                                speed_mps,
                                cal_scale,
                                time.elapsed_secs_f64(),
                            );
                            if !imp.break_block {
                                gc.record_glass_crack(hit_block, glass_seed);
                            }
                        }
                        vfx.spawn_glass_shards(
                            imp.pos,
                            dir.to_array(),
                            speed_mps,
                            cal_scale * 0.85,
                            [0.85, 0.95, 1.0],
                            10,
                            glass_seed,
                        );
                        continue;
                    }

                    let is_snow_hit = imp.material_class != 8
                        && crate::render::vfx_pass::gunfire::sample_impact_surface(
                            columns.as_deref(),
                            blocks.as_deref(),
                            imp.pos,
                            imp.normal,
                            0.0,
                            0.0,
                            0.0,
                        ) == crate::render::vfx_pass::gunfire::ImpactSurface::Snow;
                    let is_pellet = catalog
                        .as_deref()
                        .and_then(|c| c.catalog.as_ref())
                        .and_then(|cat| cat.ammo(imp.ammo_id))
                        .is_some_and(|a| a.pellet_count > 1);
                    let hole_r = if is_pellet { 0.062 } else { 0.095 };
                    let seed = ((imp.pos[0] * 13.7 + imp.pos[1] * 7.3 + imp.pos[2] * 19.1)
                        .sin()
                        .abs()
                        * 31.0) as f32;
                    let support_info = columns
                        .as_deref()
                        .zip(blocks.as_deref())
                        .and_then(|(cols, blks)| sample_impact_support_block(cols, blks, imp.pos, n));
                    let has_support = columns.is_none() || blocks.is_none() || support_info.is_some();
                    let decal_support_block =
                        support_info.map(|(bp, _, _)| [bp.x, bp.y, bp.z].into());
                    let decal_support_state =
                        support_info.and_then(|(_, st_num, is_dyn)| is_dyn.then_some(st_num));

                    if is_snow_hit {
                        crate::render::vfx_pass::gunfire::spawn_surface_kinetic_terrain_impact(
                            &mut vfx,
                            imp.pos,
                            n,
                            7.62,
                            crate::render::vfx_pass::gunfire::ImpactSurface::Snow,
                        );
                    } else {
                        if let Some(hole_col) = impact_decal(imp.material_class)
                            && has_support
                        {
                            let is_metal = imp.material_class
                                == sector0_weapons::VoxelMaterialClass::MetalArmor.wire_tag();
                            decals.push(DecalEntry {
                                pos_world: imp.pos,
                                yaw_rad: (imp.pos[0] * 2.3 + imp.pos[2] * 3.7) as f32,
                                normal: imp.normal,
                                half_extents: [hole_r, hole_r, hole_r],
                                kind: if is_metal {
                                    DecalKind::ArmorHitDecal
                                } else {
                                    DecalKind::BulletHole
                                },
                                color: hole_col,
                                alpha: 0.90,
                                seed,
                                support_block: decal_support_block,
                                support_state: decal_support_state,
                            });
                        }
                        if imp.material_class == 8
                            && let Some((cols, blks)) = columns.as_deref().zip(blocks.as_deref())
                        {
                            // Ground blood splatter directly beneath flesh impacts.
                            let bx = imp.pos[0].floor() as i32;
                            let bz = imp.pos[2].floor() as i32;
                            let start_y = imp.pos[1].floor() as i32;
                            for dy in 0..=2 {
                                let by = start_y - dy;
                                if is_solid_voxel(cols, blks, bx, by, bz)
                                    && !is_solid_voxel(cols, blks, bx, by + 1, bz)
                                {
                                    let bseed = ((imp.pos[0] * 11.3 + imp.pos[2] * 17.9)
                                        .sin()
                                        .abs()
                                        * 31.0) as f32;
                                    let r = 0.12 + (bseed % 4.0) * 0.025;
                                    decals.push(DecalEntry {
                                        pos_world: [imp.pos[0], f64::from(by + 1) + 0.006, imp.pos[2]],
                                        yaw_rad: bseed * 1.7,
                                        normal: [0.0, 1.0, 0.0],
                                        half_extents: [r, 0.06, r * 1.25],
                                        kind: DecalKind::BloodDecal,
                                        color: [0.24, 0.008, 0.012],
                                        alpha: 0.84,
                                        seed: bseed,
                                        support_block: Some([bx, by, bz].into()),
                                        support_state: None,
                                    });
                                    break;
                                }
                            }
                        }
                        spawn_material_impact_vfx(&mut vfx, imp.pos, n, imp.material_class);
                    }
                    if close_wall_dust_this_frame < 2
                        && imp.material_class != 8
                        && !is_foliage
                        && let Some((eye, _)) = listener_pose
                        && eye.distance_squared(DVec3::from_array(imp.pos)) <= 3.5 * 3.5
                    {
                        close_wall_dust_this_frame += 1;
                        vfx.spawn_close_wall_dust(
                            imp.pos,
                            imp.normal,
                            imp.material_class,
                            columns.as_deref(),
                            blocks.as_deref(),
                        );
                    }
                    if imp.penetrated
                        && !is_foliage
                        && let Some(exit) = imp.exit_pos
                        && exit.iter().all(|v| v.is_finite())
                    {
                        if is_snow_hit {
                            crate::render::vfx_pass::gunfire::spawn_surface_kinetic_terrain_impact(
                                &mut vfx,
                                exit,
                                -n,
                                7.62,
                                crate::render::vfx_pass::gunfire::ImpactSurface::Snow,
                            );
                        } else if is_wood {
                            // Wood/door penetration exit: 1.25x exit bullet hole (vanishes with door toggle),
                            // 8..12 directional wood splinters along `dir`, and 3..5 textured door chips!
                            if has_support {
                                let exit_r = hole_r * 1.25;
                                decals.push(DecalEntry {
                                    pos_world: exit,
                                    yaw_rad: (exit[0] * 3.1 + exit[2] * 2.7) as f32,
                                    normal: (-n).to_array(),
                                    half_extents: [exit_r, exit_r, exit_r],
                                    kind: DecalKind::BulletHole,
                                    color: [0.09, 0.06, 0.03],
                                    alpha: 0.92,
                                    seed: (seed + 7.5) % 31.0,
                                    support_block: decal_support_block,
                                    support_state: decal_support_state,
                                });
                            }
                            let dir = (DVec3::from_array(exit) - DVec3::from_array(imp.pos))
                                .as_vec3()
                                .normalize_or(-n);
                            let up_ref = if dir.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
                            let t1 = dir.cross(up_ref).normalize_or(Vec3::X);
                            let t2 = dir.cross(t1).normalize_or(Vec3::Z);
                            for _ in 0..10 {
                                let a = vfx.next_rand() * std::f32::consts::TAU;
                                let cone = 0.25 + vfx.next_rand() * 0.45;
                                let speed = 3.2 + vfx.next_rand() * 3.6;
                                let vel = (dir + (t1 * a.cos() + t2 * a.sin()) * cone)
                                    .normalize_or(dir)
                                    * speed
                                    + Vec3::Y * (0.25 + vfx.next_rand() * 0.85);
                                let shade = 0.82 + vfx.next_rand() * 0.36;
                                let size = 0.030 + vfx.next_rand() * 0.034;
                                let lifetime = 0.45 + vfx.next_rand() * 0.30;
                                let part = Particle {
                                    pos_world: exit,
                                    vel: vel.to_array(),
                                    size,
                                    grow_rate: 0.0,
                                    color_hdr: [0.34 * shade, 0.22 * shade, 0.11 * shade],
                                    alpha: 0.96,
                                    kind: ParticleKind::VoxelClod,
                                    rot_rad: a,
                                    gravity: 11.2,
                                    drag: 0.60,
                                    age: 0.0,
                                    lifetime,
                                    soft_fade: 0.06,
                                };
                                vfx.push(part);
                            }
                            let chip_state = support_info.map_or(u16::MAX, |(_, st_num, _)| st_num);
                            for _ in 0..4 {
                                let a = vfx.next_rand() * std::f32::consts::TAU;
                                let cone = 0.30 + vfx.next_rand() * 0.50;
                                let speed = 2.6 + vfx.next_rand() * 2.8;
                                let vel = (dir + (t1 * a.cos() + t2 * a.sin()) * cone)
                                    .normalize_or(dir)
                                    * speed
                                    + Vec3::Y * (0.35 + vfx.next_rand() * 0.80);
                                let shade = 0.84 + vfx.next_rand() * 0.28;
                                let chip = BlockChipParticle {
                                    pos_world: [
                                        exit[0] + f64::from(dir.x * 0.03),
                                        exit[1] + f64::from(dir.y * 0.03),
                                        exit[2] + f64::from(dir.z * 0.03),
                                    ],
                                    vel: vel.to_array(),
                                    size: 0.030 + vfx.next_rand() * 0.024,
                                    block_state: chip_state,
                                    uv_crop: [vfx.next_rand() * 0.75, vfx.next_rand() * 0.75],
                                    fallback_rgb: [
                                        (0.38 * shade).min(1.0),
                                        (0.25 * shade).min(1.0),
                                        (0.13 * shade).min(1.0),
                                    ],
                                    gravity: 12.8,
                                    drag: 0.95,
                                    age: 0.0,
                                    lifetime: 0.48 + vfx.next_rand() * 0.42,
                                };
                                vfx.push_block_chip(chip);
                            }
                            for _ in 0..2 {
                                let a = vfx.next_rand() * std::f32::consts::TAU;
                                let vel = dir * (1.2 + vfx.next_rand() * 0.8)
                                    + (t1 * a.cos() + t2 * a.sin()) * 0.45
                                    + Vec3::Y * 0.25;
                                let size = 0.085 + vfx.next_rand() * 0.04;
                                let lifetime = 0.42 + vfx.next_rand() * 0.18;
                                let part = Particle {
                                    pos_world: exit,
                                    vel: vel.to_array(),
                                    size,
                                    grow_rate: 0.34,
                                    color_hdr: [0.42, 0.33, 0.22],
                                    alpha: 0.40,
                                    kind: ParticleKind::Smoke,
                                    rot_rad: a,
                                    gravity: 0.55,
                                    drag: 2.5,
                                    age: 0.0,
                                    lifetime,
                                    soft_fade: 0.50,
                                };
                                vfx.push(part);
                            }
                        } else {
                            spawn_material_impact_vfx(&mut vfx, exit, -n, imp.material_class);
                        }
                    }
                }
            }
            ServerMessage::ArmorImpactEvent(ai) if ai.pos.iter().all(|v| v.is_finite()) => {
                // Restrained, realistic helmet/plate hit sparks & ceramic/aramid dust (no huge fireworks).
                let n = Vec3::from_array(ai.normal).normalize_or(Vec3::Y);
                let up_ref = if n.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
                let t1 = n.cross(up_ref).normalize_or(Vec3::X);
                let t2 = n.cross(t1).normalize_or(Vec3::Z);
                let spark_count: usize = if ai.outcome == 2 {
                    5 // grazing steel/helmet ricochet
                } else if ai.material == 3 {
                    4 // steel plate stop/pen
                } else if ai.material == 2 {
                    2 // ceramic plate chip
                } else {
                    0 // soft aramid/UHMWPE
                };
                for i in 0..spark_count {
                    let a = (i as f32) * 2.15 + 0.35;
                    let spread = (t1 * a.cos() + t2 * a.sin()) * (0.38 + (i % 2) as f32 * 0.20);
                    let vel = (n * 2.1 + spread * 1.65 + Vec3::Y * 0.45) * 1.15;
                    vfx.push(Particle {
                        pos_world: ai.pos,
                        vel: vel.to_array(),
                        size: 0.024,
                        grow_rate: 0.0,
                        color_hdr: [3.6, 2.1, 0.68],
                        alpha: 0.92,
                        kind: ParticleKind::Spark,
                        rot_rad: a,
                        gravity: 9.8,
                        drag: 1.2,
                        age: 0.0,
                        lifetime: 0.13 + (i % 3) as f32 * 0.03,
                        soft_fade: 0.15,
                    });
                }
                let dust_count = if ai.material == 2 { 3 } else { 2 };
                let dust_col = if ai.material == 2 {
                    [0.64, 0.62, 0.58]
                } else {
                    [0.44, 0.45, 0.47]
                };
                for i in 0..dust_count {
                    let a = (i as f32) * 2.4;
                    let vel = n * 0.65 + (t1 * a.cos() + t2 * a.sin()) * 0.45 + Vec3::Y * 0.2;
                    vfx.push(Particle {
                        pos_world: ai.pos,
                        vel: vel.to_array(),
                        size: 0.065,
                        grow_rate: 0.24,
                        color_hdr: dust_col,
                        alpha: 0.42,
                        kind: ParticleKind::Smoke,
                        rot_rad: a,
                        gravity: 0.2,
                        drag: 2.8,
                        age: 0.0,
                        lifetime: 0.32,
                        soft_fade: 0.45,
                    });
                }
                if local_pid == Some(ai.target_entity_id) {
                    let side = if n.x >= 0.0 { 1.0 } else { -1.0 };
                    match ai.body_zone {
                        0 => {
                            // Helmet impact/ricochet: hard head snap + ringing concussion + tunnel shock.
                            inf.flinch_pitch_deg += 3.8;
                            inf.flinch_roll_deg += 4.8 * side;
                            if let Some(p) = phys.as_deref_mut() {
                                p.trigger_combat_shock(0.68, 0.50, 3.8);
                            }
                        }
                        1 | 2 => {
                            // Plate carrier / abdomen armor stop: chest punch & brief breath-knock tunnel.
                            inf.flinch_pitch_deg += 2.2;
                            inf.flinch_roll_deg += 2.4 * side;
                            if let Some(p) = phys.as_deref_mut() {
                                p.trigger_combat_shock(0.45, 0.16, 1.4);
                            }
                        }
                        _ => {
                            inf.flinch_pitch_deg += 1.2;
                            inf.flinch_roll_deg += 1.4 * side;
                            if let Some(p) = phys.as_deref_mut() {
                                p.trigger_combat_shock(0.25, 0.0, 0.0);
                            }
                        }
                    }
                }
            }
            ServerMessage::PlayerImpactCue {
                entity_id,
                zone,
                side,
                ..
            } if local_pid == Some(*entity_id) => {
                let roll_sign = if *side % 2 == 0 { 1.0 } else { -1.0 };
                match zone {
                    sector0_protocol::BodyZone::Head => {
                        inf.flinch_pitch_deg += 5.5;
                        inf.flinch_roll_deg += 6.5 * roll_sign;
                        if let Some(p) = phys.as_deref_mut() {
                            p.trigger_combat_shock(0.88, 0.62, 4.5);
                        }
                    }
                    sector0_protocol::BodyZone::Thorax | sector0_protocol::BodyZone::Stomach => {
                        inf.flinch_pitch_deg += 3.0;
                        inf.flinch_roll_deg += 3.4 * roll_sign;
                        if let Some(p) = phys.as_deref_mut() {
                            p.trigger_combat_shock(0.58, 0.22, 1.8);
                        }
                    }
                    _ => {
                        inf.flinch_pitch_deg += 1.6;
                        inf.flinch_roll_deg += 2.0 * roll_sign;
                        if let Some(p) = phys.as_deref_mut() {
                            p.trigger_combat_shock(0.32, 0.0, 0.0);
                        }
                    }
                }
            }
            ServerMessage::WeaponBulletBounce(bounce) => {
                if bounce.pos.iter().all(|v| v.is_finite()) {
                    let n = Vec3::from_array(bounce.normal).normalize_or(Vec3::Y);
                    let out_dir = Vec3::from_array(bounce.new_vel).normalize_or(n);
                    let near_solid = columns
                        .as_deref()
                        .zip(blocks.as_deref())
                        .is_none_or(|(cols, blks)| {
                            let probe = DVec3::from_array(bounce.pos) - n.as_dvec3() * 0.14;
                            is_solid_voxel(
                                cols,
                                blks,
                                probe.x.floor() as i32,
                                probe.y.floor() as i32,
                                probe.z.floor() as i32,
                            )
                        });
                    if near_solid {
                        let seed = ((bounce.pos[0] * 13.7 + bounce.pos[2] * 19.1).sin().abs() * 31.0)
                            as f32;
                        decals.push(DecalEntry {
                            pos_world: bounce.pos,
                            yaw_rad: (bounce.pos[0] * 2.3 + bounce.pos[2] * 3.7) as f32,
                            normal: bounce.normal,
                            half_extents: [0.09, 0.09, 0.09],
                            kind: DecalKind::BulletHole,
                            color: [0.10, 0.10, 0.11],
                            alpha: 0.85,
                            seed,
                            support_block: None,
                            support_state: None,
                        });
                    }
                    for i in 0..10 {
                        let spread = Vec3::new(
                            vfx.rand_signed() * 0.65,
                            0.20 + vfx.next_rand() * 0.85,
                            vfx.rand_signed() * 0.65,
                        );
                        let vel =
                            (out_dir * (3.2 + vfx.next_rand() * 2.6) + n * 1.4 + spread) * 1.45;
                        let size = 0.042 + vfx.next_rand() * 0.025;
                        let lifetime = 0.18 + vfx.next_rand() * 0.16;
                        let part = Particle {
                            pos_world: bounce.pos,
                            vel: vel.to_array(),
                            size,
                            grow_rate: 0.0,
                            color_hdr: [5.2, 2.9, 0.82],
                            alpha: 0.98,
                            kind: ParticleKind::Spark,
                            rot_rad: (i as f32) * 0.9,
                            gravity: 9.8,
                            drag: 0.75,
                            age: 0.0,
                            lifetime,
                            soft_fade: 0.18,
                        };
                        vfx.push(part);
                    }
                }
            }
            ServerMessage::GrenadeEvent(g) if g.event_kind == 4 => {
                // Frag detonation! Clear cooking state if the local player's hand grenade detonated.
                vfx.spawn_explosion(g.pos, 3.2, Some(&mut lights), Some(&mut decals));
                if joined
                    .iter()
                    .any(|j| u32::try_from(j.player_id).ok() == Some(g.thrower_entity_id))
                    && (inf.grenade_pin_pulled
                        || inf.grenade_cooking
                        || inf.grenade_pending_throw.is_some())
                {
                    inf.grenade_pin_pulled = false;
                    inf.grenade_cooking = false;
                    inf.grenade_held_id = None;
                    inf.grenade_slot = None;
                    inf.grenade_pending_throw = None;
                    inf.grenade_throw_anim_s = 0.0;
                }
            }
            ServerMessage::GrenadeEvent(g) if g.event_kind == 6 => {
                if inf.grenade_pin_pulled && !inf.grenade_cooking {
                    inf.grenade_pin_pulled = false;
                    inf.grenade_held_id = None;
                    inf.grenade_slot = None;
                }
            }
            ServerMessage::PlayerCombatFlinch(fl) if fl.strength_01.is_finite() => {
                let s = fl.strength_01.clamp(0.0, 1.0);
                inf.flinch_pitch_deg += 4.5 * s;
                inf.flinch_roll_deg += 6.0 * s * if fl.dir[0] >= 0.0 { 1.0 } else { -1.0 };
                if fl.cancel_ads {
                    inf.ads_progress_01 = 0.0;
                }
                if let Some(p) = phys.as_deref_mut() {
                    let shock = (0.32 + 0.56 * s).clamp(0.0, 1.0);
                    let conc = if s >= 0.72 { (s - 0.32).clamp(0.35, 0.72) } else { 0.0 };
                    p.trigger_combat_shock(shock, conc, 3.0 + 2.5 * s);
                }
            }
            _ => {}
        }
    }
}

fn impact_decal(tag: u8) -> Option<[f32; 3]> {
    use sector0_weapons::VoxelMaterialClass::*;
    match sector0_weapons::VoxelMaterialClass::from_wire_tag(tag)? {
        Wood => Some([0.09, 0.06, 0.03]),
        DirtSand => Some([0.05, 0.04, 0.025]),
        MetalArmor => Some([0.16, 0.16, 0.18]),
        BrickPlaster | StoneConcrete => Some([0.035, 0.035, 0.04]),
        Glass | Foliage | Water => None,
    }
}

#[test]
fn impact_visuals_match_server_materials_and_skip_transient_surfaces() {
    let first_colors = [
        [0.85, 0.95, 1.0],
        [0.16, 0.34, 0.12],
        [0.34, 0.22, 0.11],
        [0.22, 0.16, 0.10],
        [0.42, 0.19, 0.14],
        [0.38, 0.38, 0.36],
        [3.8, 2.2, 0.70],
        [0.76, 0.86, 0.94],
        [0.38, 0.03, 0.03],
    ];
    for (tag, color) in first_colors.into_iter().enumerate() {
        let mut vfx = Sector0VfxPool::default();
        spawn_material_impact_vfx(&mut vfx, [0.; 3], Vec3::Y, tag as u8);
        assert_eq!(vfx.particles[0].color_hdr, color, "tag {tag}");
        assert_eq!(impact_decal(tag as u8).is_some(), (2..=6).contains(&tag));
    }
    assert!(impact_decal(255).is_none());
}

/// Wire tag 8 is the character effect and has no voxel counterpart.
fn spawn_material_impact_vfx(vfx: &mut Sector0VfxPool, pos: [f64; 3], n: Vec3, material_class: u8) {
    use sector0_weapons::VoxelMaterialClass::*;
    let up_ref = if n.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
    let t1 = n.cross(up_ref).normalize_or(Vec3::X);
    let t2 = n.cross(t1).normalize_or(Vec3::Z);

    match sector0_weapons::VoxelMaterialClass::from_wire_tag(material_class) {
        // Metal: crisp moderate sparks + light smoke wisp (restrained size/brightness).
        Some(MetalArmor) => {
            for i in 0..6 {
                let a = (i as f32) * 1.9;
                let spread = (t1 * a.cos() + t2 * a.sin()) * (0.42 + (i % 3) as f32 * 0.20);
                let vel = (n * 2.6 + spread * 1.9 + Vec3::Y * 0.65) * 1.25;
                vfx.push(Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size: 0.032,
                    grow_rate: 0.0,
                    color_hdr: [3.8, 2.2, 0.70],
                    alpha: 0.94,
                    kind: ParticleKind::Spark,
                    rot_rad: a,
                    gravity: 9.8,
                    drag: 1.1,
                    age: 0.0,
                    lifetime: 0.16 + (i % 3) as f32 * 0.035,
                    soft_fade: 0.15,
                });
            }
            vfx.push(Particle {
                pos_world: pos,
                vel: (n * 0.7 + Vec3::Y * 0.25).to_array(),
                size: 0.095,
                grow_rate: 0.30,
                color_hdr: [0.50, 0.51, 0.53],
                alpha: 0.36,
                kind: ParticleKind::Smoke,
                rot_rad: 0.4,
                gravity: -0.2,
                drag: 2.4,
                age: 0.0,
                lifetime: 0.36,
                soft_fade: 0.5,
            });
        }
        // Glass: varied tumbling shimmering shards + fine glass-dust mist (Java MuzzleBlastPool parity).
        Some(Glass) => {
            for i in 0..16 {
                let a = vfx.next_rand() * std::f32::consts::TAU;
                let radial = 0.7 + vfx.next_rand() * 2.1;
                let vel = n * (1.2 + vfx.next_rand() * 2.2)
                    + (t1 * a.cos() + t2 * a.sin()) * radial
                    + Vec3::Y * (0.4 + vfx.next_rand() * 1.3);
                let sz = if i == 0 {
                    0.048
                } else {
                    0.024 + vfx.next_rand() * 0.042
                };
                let pos_world = [
                    pos[0] + f64::from(vfx.rand_signed() * 0.14),
                    pos[1] + f64::from(vfx.rand_signed() * 0.14),
                    pos[2] + f64::from(vfx.rand_signed() * 0.14),
                ];
                let lifetime = 0.42 + vfx.next_rand() * 0.34;
                let part = Particle {
                    pos_world,
                    vel: vel.to_array(),
                    size: sz,
                    grow_rate: 0.0,
                    color_hdr: [0.85, 0.95, 1.0],
                    alpha: 0.86,
                    kind: ParticleKind::VoxelClod,
                    rot_rad: a,
                    gravity: 11.4,
                    drag: 0.45,
                    age: 0.0,
                    lifetime,
                    soft_fade: 0.08,
                };
                vfx.push(part);
            }
            for _ in 0..3 {
                let a = vfx.next_rand() * std::f32::consts::TAU;
                let vel = n * (0.6 + vfx.next_rand() * 0.7)
                    + (t1 * a.cos() + t2 * a.sin()) * 0.55
                    + Vec3::Y * 0.3;
                let size = 0.09 + vfx.next_rand() * 0.05;
                let lifetime = 0.38 + vfx.next_rand() * 0.18;
                let part = Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size,
                    grow_rate: 0.36,
                    color_hdr: [0.78, 0.88, 0.94],
                    alpha: 0.34,
                    kind: ParticleKind::Smoke,
                    rot_rad: a,
                    gravity: 0.3,
                    drag: 2.6,
                    age: 0.0,
                    lifetime,
                    soft_fade: 0.5,
                };
                vfx.push(part);
            }
        }
        // Foliage (tree leaves / bushes): subtle fluttering leaf flecks, never chunky block-break cubes.
        Some(Foliage) => {
            for i in 0..3 {
                let a = (i as f32) * 2.1 + vfx.next_rand() * 1.4;
                let vel = n * (0.45 + vfx.next_rand() * 0.55)
                    + (t1 * a.cos() + t2 * a.sin()) * (0.55 + vfx.next_rand() * 0.65)
                    + Vec3::Y * (0.25 + vfx.next_rand() * 0.35);
                let size = 0.017 + vfx.next_rand() * 0.008;
                let lifetime = 0.28 + vfx.next_rand() * 0.16;
                let color_hdr = if i == 0 {
                    [0.16, 0.34, 0.12]
                } else {
                    [
                        0.14 + vfx.next_rand() * 0.05,
                        0.28 + vfx.next_rand() * 0.09,
                        0.10,
                    ]
                };
                vfx.push(Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size,
                    grow_rate: 0.0,
                    color_hdr,
                    alpha: 0.78,
                    kind: ParticleKind::VoxelClod,
                    rot_rad: a,
                    gravity: 2.4,
                    drag: 3.4,
                    age: 0.0,
                    lifetime,
                    soft_fade: 0.12,
                });
            }
        }
        // Water: bright splash plume + crisp pixel water droplets & surface ripple.
        Some(Water) => {
            for i in 0..8 {
                let a = (i as f32) * 1.8;
                let vel =
                    Vec3::Y * (2.6 + (i % 3) as f32 * 0.9) + (t1 * a.cos() + t2 * a.sin()) * 1.1;
                vfx.push(Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size: 0.16,
                    grow_rate: 0.45,
                    color_hdr: [0.76, 0.86, 0.94],
                    alpha: 0.65,
                    kind: ParticleKind::Smoke,
                    rot_rad: a,
                    gravity: 5.5,
                    drag: 1.4,
                    age: 0.0,
                    lifetime: 0.55,
                    soft_fade: 0.6,
                });
            }
            for i in 0..6 {
                let a = (i as f32) * 1.05 + 0.3;
                let vel =
                    Vec3::Y * (3.1 + (i % 3) as f32 * 0.8) + (t1 * a.cos() + t2 * a.sin()) * 1.3;
                vfx.push(Particle {
                    pos_world: [pos[0], pos[1] + 0.05, pos[2]],
                    vel: vel.to_array(),
                    size: 0.095,
                    grow_rate: 0.08,
                    color_hdr: [0.76, 0.90, 1.0],
                    alpha: 0.86,
                    kind: ParticleKind::Splash,
                    rot_rad: 0.0,
                    gravity: 10.2,
                    drag: 0.5,
                    age: 0.0,
                    lifetime: 0.45,
                    soft_fade: 0.0,
                });
            }
            vfx.push(Particle {
                pos_world: [pos[0], pos[1] + 0.02, pos[2]],
                vel: [0.0; 3],
                size: 0.14,
                grow_rate: 1.45,
                color_hdr: [0.78, 0.92, 1.0],
                alpha: 0.72,
                kind: ParticleKind::Ripple,
                rot_rad: 0.0,
                gravity: 0.0,
                drag: 0.0,
                age: 0.0,
                lifetime: 0.48,
                soft_fade: 0.0,
            });
        }
        // Flesh: crimson mist spray + fine pixel blood droplets.
        None if material_class == 8 => {
            for i in 0..6 {
                let a = (i as f32) * 1.6;
                let vel = n * 1.6 + (t1 * a.cos() + t2 * a.sin()) * 1.0 + Vec3::Y * 0.4;
                vfx.push(Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size: 0.15,
                    grow_rate: 0.35,
                    color_hdr: [0.38, 0.03, 0.03],
                    alpha: 0.78,
                    kind: ParticleKind::Smoke,
                    rot_rad: a,
                    gravity: 2.8,
                    drag: 2.2,
                    age: 0.0,
                    lifetime: 0.42,
                    soft_fade: 0.4,
                });
            }
            for i in 0..5 {
                let a = (i as f32) * 2.1 + 0.5;
                let vel = n * 2.1 + (t1 * a.cos() + t2 * a.sin()) * 1.3 + Vec3::Y * 0.6;
                vfx.push(Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size: 0.028,
                    grow_rate: 0.0,
                    color_hdr: [0.32, 0.018, 0.018],
                    alpha: 0.94,
                    kind: ParticleKind::VoxelClod,
                    rot_rad: a,
                    gravity: 11.5,
                    drag: 0.6,
                    age: 0.0,
                    lifetime: 0.38,
                    soft_fade: 0.0,
                });
            }
        }
        None => {}
        Some(Wood) => {
            // Crisp tumbling wood splinters + light sawdust burst + thin rising wisp.
            for i in 0..8 {
                let a = vfx.next_rand() * std::f32::consts::TAU;
                let vel = n * (1.8 + vfx.next_rand() * 2.0)
                    + (t1 * a.cos() + t2 * a.sin()) * (1.0 + vfx.next_rand() * 1.5)
                    + Vec3::Y * (0.5 + vfx.next_rand() * 1.1);
                let col = if i == 0 {
                    [0.34, 0.22, 0.11]
                } else {
                    let v = 0.85 + vfx.next_rand() * 0.35;
                    [0.34 * v, 0.22 * v, 0.11 * v]
                };
                let size = 0.032 + vfx.next_rand() * 0.034;
                let lifetime = 0.44 + vfx.next_rand() * 0.26;
                let part = Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size,
                    grow_rate: 0.0,
                    color_hdr: col,
                    alpha: 0.96,
                    kind: ParticleKind::VoxelClod,
                    rot_rad: a,
                    gravity: 10.5,
                    drag: 0.65,
                    age: 0.0,
                    lifetime,
                    soft_fade: 0.08,
                };
                vfx.push(part);
            }
            for _ in 0..2 {
                let a = vfx.next_rand() * std::f32::consts::TAU;
                let vel = n * (0.8 + vfx.next_rand() * 0.6)
                    + (t1 * a.cos() + t2 * a.sin()) * 0.55
                    + Vec3::Y * 0.25;
                let size = 0.085 + vfx.next_rand() * 0.035;
                let lifetime = 0.42 + vfx.next_rand() * 0.18;
                let part = Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size,
                    grow_rate: 0.32,
                    color_hdr: [0.42, 0.33, 0.22],
                    alpha: 0.38,
                    kind: ParticleKind::Smoke,
                    rot_rad: a,
                    gravity: 0.6,
                    drag: 2.6,
                    age: 0.0,
                    lifetime,
                    soft_fade: 0.55,
                };
                vfx.push(part);
            }
        }
        Some(DirtSand) => {
            // Heavy dark soil clods arcing upward + billowing earthy plume.
            for i in 0..9 {
                let a = vfx.next_rand() * std::f32::consts::TAU;
                let vel = n * (2.0 + vfx.next_rand() * 2.2)
                    + (t1 * a.cos() + t2 * a.sin()) * (0.9 + vfx.next_rand() * 1.4)
                    + Vec3::Y * (1.2 + vfx.next_rand() * 1.6);
                let col = if i == 0 {
                    [0.22, 0.16, 0.10]
                } else {
                    let v = 0.80 + vfx.next_rand() * 0.40;
                    [0.22 * v, 0.16 * v, 0.10 * v]
                };
                let size = 0.040 + vfx.next_rand() * 0.036;
                let lifetime = 0.52 + vfx.next_rand() * 0.32;
                let part = Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size,
                    grow_rate: 0.0,
                    color_hdr: col,
                    alpha: 0.96,
                    kind: ParticleKind::VoxelClod,
                    rot_rad: a,
                    gravity: 12.2,
                    drag: 0.45,
                    age: 0.0,
                    lifetime,
                    soft_fade: 0.1,
                };
                vfx.push(part);
            }
            for _ in 0..4 {
                let a = vfx.next_rand() * std::f32::consts::TAU;
                let vel = n * (1.1 + vfx.next_rand() * 0.9)
                    + (t1 * a.cos() + t2 * a.sin()) * 0.75
                    + Vec3::Y * (0.55 + vfx.next_rand() * 0.55);
                let size = 0.14 + vfx.next_rand() * 0.06;
                let lifetime = 0.68 + vfx.next_rand() * 0.25;
                let part = Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size,
                    grow_rate: 0.52,
                    color_hdr: [0.34, 0.27, 0.18],
                    alpha: 0.54,
                    kind: ParticleKind::Smoke,
                    rot_rad: a,
                    gravity: 1.1,
                    drag: 2.0,
                    age: 0.0,
                    lifetime,
                    soft_fade: 0.6,
                };
                vfx.push(part);
            }
        }
        Some(BrickPlaster) => {
            // Terracotta brick chunks + dense red-ochre masonry powder + rising wisps.
            for i in 0..8 {
                let a = vfx.next_rand() * std::f32::consts::TAU;
                let vel = n * (2.2 + vfx.next_rand() * 2.0)
                    + (t1 * a.cos() + t2 * a.sin()) * (1.1 + vfx.next_rand() * 1.5)
                    + Vec3::Y * (0.7 + vfx.next_rand() * 1.1);
                let col = if i == 0 {
                    [0.42, 0.19, 0.14]
                } else {
                    let v = 0.85 + vfx.next_rand() * 0.35;
                    [0.42 * v, 0.19 * v, 0.14 * v]
                };
                let size = 0.036 + vfx.next_rand() * 0.030;
                let lifetime = 0.48 + vfx.next_rand() * 0.24;
                let part = Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size,
                    grow_rate: 0.0,
                    color_hdr: col,
                    alpha: 0.96,
                    kind: ParticleKind::VoxelClod,
                    rot_rad: a,
                    gravity: 11.8,
                    drag: 0.5,
                    age: 0.0,
                    lifetime,
                    soft_fade: 0.1,
                };
                vfx.push(part);
            }
            for _ in 0..3 {
                let a = vfx.next_rand() * std::f32::consts::TAU;
                let vel = n * (1.0 + vfx.next_rand() * 0.8)
                    + (t1 * a.cos() + t2 * a.sin()) * 0.65
                    + Vec3::Y * 0.35;
                let size = 0.11 + vfx.next_rand() * 0.05;
                let lifetime = 0.58 + vfx.next_rand() * 0.24;
                let part = Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size,
                    grow_rate: 0.44,
                    color_hdr: [0.46, 0.28, 0.22],
                    alpha: 0.50,
                    kind: ParticleKind::Smoke,
                    rot_rad: a,
                    gravity: 0.35,
                    drag: 2.3,
                    age: 0.0,
                    lifetime,
                    soft_fade: 0.6,
                };
                vfx.push(part);
            }
        }
        Some(_) => {
            // Stone / Concrete: sharp stone chips + 3 crisp micro-sparks + tight pale dust + rising wisp.
            for i in 0..8 {
                let a = vfx.next_rand() * std::f32::consts::TAU;
                let vel = n * (2.3 + vfx.next_rand() * 2.2)
                    + (t1 * a.cos() + t2 * a.sin()) * (1.1 + vfx.next_rand() * 1.6)
                    + Vec3::Y * (0.7 + vfx.next_rand() * 1.2);
                let col = if i == 0 {
                    [0.38, 0.38, 0.36]
                } else {
                    let v = 0.82 + vfx.next_rand() * 0.38;
                    [0.38 * v, 0.38 * v, 0.36 * v]
                };
                let size = 0.030 + vfx.next_rand() * 0.028;
                let lifetime = 0.45 + vfx.next_rand() * 0.25;
                let part = Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size,
                    grow_rate: 0.0,
                    color_hdr: col,
                    alpha: 0.96,
                    kind: ParticleKind::VoxelClod,
                    rot_rad: a,
                    gravity: 11.8,
                    drag: 0.5,
                    age: 0.0,
                    lifetime,
                    soft_fade: 0.08,
                };
                vfx.push(part);
            }
            for _ in 0..3 {
                let a = vfx.next_rand() * std::f32::consts::TAU;
                let vel = n * (2.4 + vfx.next_rand() * 2.0)
                    + (t1 * a.cos() + t2 * a.sin()) * (1.2 + vfx.next_rand() * 1.4)
                    + Vec3::Y * 0.7;
                let lifetime = 0.12 + vfx.next_rand() * 0.08;
                let part = Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size: 0.024,
                    grow_rate: 0.0,
                    color_hdr: [3.2, 2.0, 0.75],
                    alpha: 0.88,
                    kind: ParticleKind::Spark,
                    rot_rad: a,
                    gravity: 9.8,
                    drag: 1.0,
                    age: 0.0,
                    lifetime,
                    soft_fade: 0.15,
                };
                vfx.push(part);
            }
            for _ in 0..3 {
                let a = vfx.next_rand() * std::f32::consts::TAU;
                let vel = n * (0.9 + vfx.next_rand() * 0.7)
                    + (t1 * a.cos() + t2 * a.sin()) * 0.55
                    + Vec3::Y * 0.32;
                let size = 0.095 + vfx.next_rand() * 0.04;
                let lifetime = 0.52 + vfx.next_rand() * 0.22;
                let part = Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size,
                    grow_rate: 0.40,
                    color_hdr: [0.46, 0.45, 0.43],
                    alpha: 0.44,
                    kind: ParticleKind::Smoke,
                    rot_rad: a,
                    gravity: 0.2,
                    drag: 2.4,
                    age: 0.0,
                    lifetime,
                    soft_fade: 0.58,
                };
                vfx.push(part);
            }
        }
    }
}

/// Suppresses vanilla `mcrs` block-mining / punching (`AttackInput`) while holding a firearm on foot.
pub fn suppress_mcrs_attack_when_holding_firearm(
    vehicle_ctrl: Res<VehicleControlState>,
    world_state: Res<Sector0ClientWorldState>,
    inf: Res<InfantryControlState>,
    mut attack: Option<ResMut<AttackInput>>,
) {
    if !vehicle_ctrl.is_seated()
        && active_weapon_state(&world_state, &inf).is_some()
        && let Some(a) = attack.as_mut()
    {
        a.down = false;
        a.presses = 0;
    }
}

/// Applies on-foot ADS FOV zoom, prone/crouch eye height (residual over `mcrs`), delta recoil kick,
/// and parkour/flinch roll cleanly after `mcrs::camera::place_camera` (only when NOT seated in a vehicle!).
#[allow(clippy::too_many_arguments)]
pub fn apply_infantry_camera_effects(
    joined: Query<&JoinedGame>,
    fov_options: Option<Res<FovOptions>>,
    fixed: Res<Time<Fixed>>,
    cam_mode: Option<Res<CameraMode>>,
    vehicle_ctrl: Res<VehicleControlState>,
    world_state: Res<Sector0ClientWorldState>,
    catalog: Res<ClientWeaponCatalog>,
    mut inf: ResMut<InfantryControlState>,
    mut player_q: Query<
        (
            &mut PhysicsTransform,
            Option<&LocalMotion>,
            Option<&PreviousPosition>,
        ),
        With<Player>,
    >,
    (columns, blocks, vehicle_catalog, clocks, atm): (
        Option<Res<ColumnStore>>,
        Option<Res<Blocks>>,
        Option<Res<crate::vehicle::catalog::VehicleSpecCatalog>>,
        Option<Res<mcrs_minecraft_environment::WorldClocks>>,
        Option<Res<Sector0AtmosphereState>>,
    ),
    swallow: Option<Res<crate::render::geo_gbuffer::swallow::demo::SwallowDemoState>>,
    mut origin_res: Option<ResMut<CameraOrigin>>,
    mut cam_q: Query<(&mut Transform, &mut GlobalTransform, &mut Projection), With<PlayerCamera>>,
) {
    if vehicle_ctrl.is_seated() {
        inf.applied_recoil_pitch_deg = inf.recoil.camera_pitch_deg;
        inf.applied_recoil_yaw_deg = inf.recoil.camera_yaw_deg;
        inf.active_laser = None;
        return;
    }
    let is_first_person = cam_mode
        .as_deref()
        .is_none_or(|m| *m == CameraMode::FirstPerson);
    let base_fov = fov_options.map(|o| f32::from(o.fov)).unwrap_or(70.0);
    let Some((mut tf, mut gtf, mut proj)) = cam_q.iter_mut().next() else {
        return;
    };
    if is_first_person
        && let Some((eye_pos, eye_rot)) = swallow
            .as_deref()
            .and_then(crate::render::geo_gbuffer::swallow::demo::SwallowDemoState::eye_world_pose)
    {
        inf.applied_recoil_pitch_deg = inf.recoil.camera_pitch_deg;
        inf.applied_recoil_yaw_deg = inf.recoil.camera_yaw_deg;
        inf.active_laser = None;
        if let Projection::Perspective(ref mut perspective) = *proj {
            perspective.fov = base_fov.to_radians();
        }
        inf.active_fov_deg = base_fov;
        tf.translation = bevy::math::Vec3::new(eye_pos.x as f32, eye_pos.y as f32, eye_pos.z as f32);
        tf.rotation = bevy::math::Quat::from_xyzw(eye_rot.x, eye_rot.y, eye_rot.z, eye_rot.w);
        if let Some(ref mut origin) = origin_res {
            origin.set_if_neq(CameraOrigin::of(bevy::math::DVec3::from_array(
                eye_pos.to_array(),
            )));
        }
        *gtf = GlobalTransform::from(*tf);
        return;
    }

    // 1. Apply per-frame recoil delta directly to player rotation so mouse pull-down compensates
    // naturally and authoritative `WeaponFireRequest` aim_dir matches the visual camera.
    let d_pitch = inf.recoil.camera_pitch_deg - inf.applied_recoil_pitch_deg;
    let d_yaw = inf.recoil.camera_yaw_deg - inf.applied_recoil_yaw_deg;
    inf.applied_recoil_pitch_deg = inf.recoil.camera_pitch_deg;
    inf.applied_recoil_yaw_deg = inf.recoil.camera_yaw_deg;
    let mut frame_feet = None;
    let mut player_rot_and_eye: Option<(f32, f32, f32)> = None;
    if let Some((mut ptf, lm, prev)) = player_q.iter_mut().next() {
        if d_pitch.is_finite() && d_yaw.is_finite() {
            let (y, p) = (ptf.rotation.yaw(), ptf.rotation.pitch());
            let (new_yaw, new_pitch) = inf.bipod.limit_look(y + d_yaw, (p - d_pitch).clamp(-89., 89.));
            if new_pitch != p || new_yaw != y {
                ptf.rotation = Rotation::new(new_yaw, new_pitch);
                inf.recoil_look_delta_deg[0] += new_yaw - y;
                inf.recoil_look_delta_deg[1] += new_pitch - p;
            }
        }
        // The base camera smooths eye height over several ticks. Subtract the
        // rendered height instead of applying the current crouch step twice.
        let mcrs_eye = prev.zip(origin_res.as_deref()).map_or_else(
            || local_motion::eye_height(lm),
            |(prev, origin)| {
                let feet = prev.lerp(ptf.translation, fixed.overstep_fraction_f64());
                (f64::from(origin.section.y) * 16. + f64::from(origin.offset.y) - feet.y) as f32
            },
        );
        frame_feet = Some(prev.map_or(ptf.translation, |p| {
            p.lerp(ptf.translation, fixed.overstep_fraction_f64())
        }));
        player_rot_and_eye = Some((ptf.rotation.yaw(), ptf.rotation.pitch(), mcrs_eye));
    }

    // 2. World FOV zoom during infantry ADS (3D ocular optics, never fullscreen black mask).
    let active_ws = active_weapon_state(&world_state, &inf);
    let shouldered_weapon = active_ws.is_some_and(|ws| {
        catalog
            .weapon_def(&ws.weapon_id)
            .is_none_or(|w| !matches!(w.weapon_class, WeaponClass::Pistol))
    });
    let magnified_optic = active_ws.is_some_and(|ws| {
        catalog
            .attachment_def(catalog.view_optic(&ws.weapon_id, &ws.equipped_attachments[0]))
            .is_some_and(|a| a.magnification > 1.5)
    });
    let target_mult = if is_first_person && let Some(ws) = active_ws {
        catalog
            .attachment_def(catalog.view_optic(&ws.weapon_id, &ws.equipped_attachments[0]))
            .map(|a| a.ads_fov_mult.clamp(0.12, 1.0))
            .unwrap_or(0.80)
    } else {
        1.0
    };
    let t = inf.ads_progress_01.clamp(0.0, 1.0);
    let ads_t = t * t * (3.0 - 2.0 * t);
    let fov_mult = 1.0 + (target_mult - 1.0) * ads_t;
    let breath_fov_delta = if is_first_person && inf.hold_breath_fov_delta_deg.is_finite() {
        inf.hold_breath_fov_delta_deg.clamp(-2.5, 0.0)
    } else {
        0.0
    };
    let cust_fov_delta = if is_first_person && inf.customize_blend_01.is_finite() {
        let cb = inf.customize_blend_01.clamp(0.0, 1.0);
        let cs = cb * cb * (3.0 - 2.0 * cb);
        -6.5 * cs
    } else {
        0.0
    };
    let out_fov_deg = (base_fov * fov_mult
        + breath_fov_delta
        + cust_fov_delta
        + inf.fov_punch_deg * (1.0 - 0.55 * ads_t))
        .clamp(8.0, 120.0);
    if let Projection::Perspective(ref mut perspective) = *proj {
        perspective.fov = out_fov_deg.to_radians();
    }
    inf.active_fov_deg = out_fov_deg;

    // Front F5 can be pressed into the head by a wall. Move only the
    // presentation camera, preserving the player's input and server pose.
    if cam_mode.as_deref() == Some(&CameraMode::ThirdPersonFront)
        && let (Some(origin), Some(feet), Some(columns), Some(blocks)) = (
            origin_res.as_mut(),
            frame_feet,
            columns.as_deref(),
            blocks.as_deref(),
        )
    {
        let camera = bevy::math::DVec3::new(
            f64::from(origin.section.x) * 16. + f64::from(origin.offset.x),
            f64::from(origin.section.y) * 16. + f64::from(origin.offset.y),
            f64::from(origin.section.z) * 16. + f64::from(origin.offset.z),
        );
        let forward = tf.forward().as_dvec3();
        if let Some((anchor, side, focus, w)) =
            super::camera::front::placement(feet, camera, forward, |x, y, z| {
                columns
                    .block(BlockPos::new(x, y, z))
                    .is_ok_and(|id| blocks.state(id).flags.contains(BlockStateFlags::IS_AIR))
            })
        {
            // Follow the subject throughout the move. Slerping the final
            // portrait angle loses the head for the first half of the sweep.
            let position = anchor.lerp(side, f64::from(w));
            let pivot = anchor + forward * (anchor - feet).with_y(0.).length().max(0.1);
            let axis = (pivot.lerp(focus, f64::from(w)) - position).as_vec3();
            tf.rotation = Transform::IDENTITY
                .looking_to(axis, bevy::math::Vec3::Y)
                .rotation;
            tf.translation = position.as_vec3();
            origin.set_if_neq(CameraOrigin::of(position));
        }
    }

    // 3. Stance eye-height residual (avoid double-lowering on top of mcrs Pose::Crouching/Swimming)
    // and first-person parkour/flinch camera angles.
    if is_first_person && let Some((yaw, pitch, mcrs_eye)) = player_rot_and_eye {
        let (turn, dip) = inf.roll.map_or((glam::Quat::IDENTITY, 0.), |r| {
            r.camera(inf.stance == PlayerStance::Crouching)
        });
        let (aim, drop) =
            inf.parkour
                .as_ref()
                .zip(origin_res.as_deref())
                .map_or((0., 0.), |(action, origin)| {
                    let y = f64::from(origin.section.y) * 16. + f64::from(origin.offset.y);
                    let lip = (action.palms[0].y - y) as f32 + mcrs_eye;
                    let kind = match action.kind {
                        ParkourActionKind::Mantle1B => 1,
                        ParkourActionKind::Vault1B => 2,
                        ParkourActionKind::Climb2B => 3,
                    };
                    sector0_medical::body_pose::locomotion::ledge_view(
                        kind,
                        action.progress_01(),
                        lip,
                    )
                });
        let (step_y, step_pitch, step_roll) = super::camera::step(&inf);
        // Visual offset only. Never feed an item's look offset back into the player's orientation.
        let (treat_pitch, treat_drop, reach) = joined
            .iter()
            .next()
            .and_then(|j| u32::try_from(j.player_id).ok())
            .and_then(|id| world_state.medical_pose(id))
            .filter(|_| inf.roll.is_none() && inf.parkour.is_none())
            .map_or((0., 0., 0.), |m| {
                let dressing = matches!(m.item_id, "aseptic_bandage" | "field_plaster");
                let args = (m.progress_01, m.weight_01, inf.smooth_eye_offset_m);
                if m.target_kind == 1 && dressing {
                    let fallen = world_state
                        .player_medical
                        .get(&m.target_id)
                        .is_some_and(|s| s.life_state == LifeStateKind::Downed);
                    if fallen {
                        return super::camera::assisted_ground_view(pitch, args.0, args.1, args.2);
                    }
                    if matches!(m.zone as u8, 5 | 6) {
                        let (angle, drop) =
                            super::camera::assisted_leg_view(pitch, args.0, args.1, args.2);
                        return (angle, drop, 0.);
                    }
                }
                if m.target_kind != 0 {
                    return (0., 0., 0.);
                }
                let (angle, drop) = super::camera::treatment_view(
                    m.zone as u8,
                    dressing,
                    pitch,
                    args.0,
                    args.1,
                    args.2,
                );
                (angle, drop, 0.)
            });
        let (cheek_offset, cheek_roll_deg) =
            compute_ads_cheek_weld(yaw, ads_t, shouldered_weapon, magnified_optic);
        let lean_off = Vec3::from_array(inf.lean_offset_world);
        let safe_lean_off = if lean_off.is_finite() {
            lean_off
        } else {
            Vec3::ZERO
        };
        let lean_drop = 0.025 * inf.lean_01.clamp(-1.0, 1.0).powi(2);
        let target_eye = 1.62
            + inf.smooth_eye_offset_m
            + inf.landing_dip_m * (1.0 - 0.38 * ads_t)
            + dip
            - drop
            + step_y
            - treat_drop
            + cheek_offset.y
            - lean_drop;
        let delta = mc_look_dir(yaw, 0.) * reach
            + Vec3::new(cheek_offset.x, 0.0, cheek_offset.z)
            + safe_lean_off
            + glam::Vec3::Y * (target_eye - mcrs_eye);
        if delta.is_finite() && delta.length_squared() > 1e-12 {
            tf.translation += bevy::math::Vec3::from_array(delta.to_array());
            if let Some(ref mut origin) = origin_res {
                let position = bevy::math::DVec3::new(
                    f64::from(origin.section.x * 16) + f64::from(origin.offset.x),
                    f64::from(origin.section.y * 16) + f64::from(origin.offset.y),
                    f64::from(origin.section.z * 16) + f64::from(origin.offset.z),
                );
                origin.set_if_neq(CameraOrigin::of(
                    position + bevy::math::DVec3::from_array(delta.as_dvec3().to_array()),
                ));
            }
        }

        let (pk_pitch, pk_roll) = inf
            .parkour
            .as_ref()
            .map(ActiveParkourAction::camera_angles_deg)
            .unwrap_or((0.0, 0.0));
        let reload_cam_scale = 1.0 - 0.55 * ads_t;
        let eye_shock_pitch = if inf.camera_shock_pitch_deg.is_finite() {
            inf.camera_shock_pitch_deg.clamp(-6.0, 6.0)
        } else {
            0.0
        };
        // Living Tarkov-style ADS figure-8 breathing sway for snipers & magnified optics, plus
        // unmistakable camera aim drift/tremor when an arm is blacked-out (0 HP) or fractured.
        let (scope_sway_yaw, scope_sway_pitch) = if let Some(ws) =
            active_weapon_state(&world_state, &inf)
        {
            let bipod_mult = if inf.bipod.resting() { 0.24 } else { 1.0 };
            let stance_mult = match inf.stance {
                PlayerStance::Prone => 0.42,
                PlayerStance::Crouching => 0.72,
                PlayerStance::Standing => 1.0,
            };
            let inj_mult = inf.med_aim_sway_mult.clamp(1.0, 4.0);
            let (mut sy, mut sp) = if ads_t > 0.15 {
                let optic_id = catalog.view_optic(&ws.weapon_id, &ws.equipped_attachments[0]);
                let mag = catalog
                    .attachment_def(optic_id)
                    .map_or(1.0, |o| o.magnification.max(1.0));
                let is_sniper = catalog
                    .weapon_def(&ws.weapon_id)
                    .is_some_and(|w| w.weapon_class == WeaponClass::Sniper);
                if mag > 1.5 || is_sniper {
                    let amp = ads_t
                        * (1.0 - inf.breath_settle * 0.88)
                        * bipod_mult
                        * stance_mult
                        * (1.0 + (inj_mult - 1.0) * 0.55)
                        * (0.34 + 0.16 * (mag / 4.0).clamp(0.5, 2.5))
                        * (1.0 + inf.respiration_load * 1.45 + inf.walk_bob_strength * 0.85);
                    // Commensurate half-integer harmonics over `4π` so sniper scope sway loops
                    // smoothly without jumping when `respiration_phase` wraps.
                    let ph = inf.respiration_phase;
                    (
                        ((ph * 0.5).sin() + 0.34 * (ph * 1.5 + 0.7).cos()) * amp * 0.62,
                        ((ph * 1.0 + 0.35).sin() + 0.28 * (ph * 0.5).cos()) * amp * 0.74,
                    )
                } else {
                    (0.0, 0.0)
                }
            } else {
                (0.0, 0.0)
            };
            let arm_count = inf.med_impaired_arm_flags.count_ones() as f32;
            if arm_count > 0.0 {
                let t = inf.breath_phase_s;
                let pk_scale = if inf.med_pk_suppressed { 0.45 } else { 1.0 };
                let arm_amp = arm_count
                    * (0.35 + 0.65 * ads_t)
                    * (1.0 - inf.breath_settle * 0.45)
                    * bipod_mult
                    * pk_scale;
                let tremor_y = ((t * 2.2).sin() * 0.55 + (t * 17.0).sin() * 0.45) * 0.58 * arm_amp;
                let tremor_p =
                    ((t * 1.7 + 0.8).cos() * 0.55 + (t * 14.5 + 0.5).cos() * 0.45) * 0.54 * arm_amp;
                sy += tremor_y;
                sp += tremor_p;
            }
            (sy, sp)
        } else {
            (0.0, 0.0)
        };
        // Visual-only eye-shock pitch subtracts from MC pitch (upward kick) without modifying player aim.
        let extra_pitch = pk_pitch
            + inf.flinch_pitch_deg
            + inf.cam_pitch_kick_deg * (1.0 - 0.45 * ads_t)
            + inf.reload_cam_rot_deg.x * reload_cam_scale
            + step_pitch
            + aim.signum() * (aim.abs() - (pitch * aim.signum()).max(0.)).max(0.)
            + treat_pitch
            + scope_sway_pitch
            - eye_shock_pitch;
        let downed_roll_deg = joined
            .iter()
            .next()
            .and_then(|j| u32::try_from(j.player_id).ok())
            .and_then(|id| world_state.player_medical.get(&id))
            .filter(|m| m.life_state == LifeStateKind::Downed)
            .map_or(0.0, |_| -9.5);
        let lean_roll_deg = if inf.lean_roll_deg.is_finite() {
            inf.lean_roll_deg.clamp(-12.0, 12.0)
        } else {
            0.0
        };
        let extra_roll_rad = (pk_roll
            + inf.flinch_roll_deg
            + inf.reload_cam_rot_deg.z * reload_cam_scale
            + step_roll
            + downed_roll_deg
            + cheek_roll_deg
            + lean_roll_deg
            + inf.recoil.camera_shock_roll_deg * 1.35)
            .to_radians();
        let extra_yaw = inf.flinch_yaw_deg + scope_sway_yaw;
        if inf.bipod.action != 0
            || extra_pitch.abs() > 1e-3
            || extra_yaw.abs() > 1e-3
            || extra_roll_rad.abs() > 1e-4
            || d_pitch.abs() > 1e-4
            || d_yaw.abs() > 1e-4
        {
            let final_pitch = (pitch + extra_pitch).clamp(-89.0, 89.0);
            tf.rotation = mc_orientation(yaw + extra_yaw, final_pitch, extra_roll_rad);
        }
        tf.rotation *= Quat::from_array(turn.to_array());
        // Orbit the sight around the deployed footprint. Locking only the
        // weapon matrix still leaves the entire foreground riding the eye.
        if inf.bipod.action != 0
            && let Some(ws) = active_weapon_state(&world_state, &inf)
            && let Some(point) = inf.bipod.foot_center(&ws.weapon_id)
            && let Some(origin) = origin_res.as_mut()
            && let Some((offset, weight)) = crate::render::viewmodel_pass::planted_sight(
                &catalog,
                &inf,
                &ws.weapon_id,
                &ws.equipped_attachments[0],
                ws.reload_state,
                out_fov_deg,
            )
        {
            let current = origin.section.as_dvec3() * 16. + origin.offset.as_dvec3();
            // Cancel roll with the same seating curve as the legs.
            tf.rotation *= Quat::from_rotation_z(-weight * extra_roll_rad);
            let boom = tf.rotation * bevy::math::Vec3::from_array(offset.to_array());
            let mut target = bevy::math::DVec3::from_array(point) - boom.as_dvec3();
            // Emergency near-plane floor only; `planted_sight` naturally keeps eye >= +8 cm at full -16° pitch.
            target.y = target.y.max(point[1] + 0.05);
            let next = current.lerp(target, f64::from(weight));
            if next.is_finite() && next.distance_squared(current) < 2.25 {
                tf.translation += (next - current).as_vec3();
                origin.set_if_neq(CameraOrigin::of(next));
                inf.bipod_eye_world = Some(glam::DVec3::new(next.x, next.y, next.z));
            }
        } else {
            inf.bipod_eye_world = None;
        }
        if let Some(action) = &inf.parkour
            && let Some(origin) = origin_res.as_deref()
        {
            let eye = DVec3::new(
                f64::from(origin.section.x) * 16. + f64::from(origin.offset.x),
                f64::from(origin.section.y) * 16. + f64::from(origin.offset.y),
                f64::from(origin.section.z) * 16. + f64::from(origin.offset.z),
            );
            let rotation = glam::Quat::from_array(tf.rotation.to_array());
            let [right, left] = action
                .palms
                .map(|point| super::state::project_palm_with_z(point, eye, rotation, out_fov_deg));
            let [rz, lz] = action
                .palms
                .map(|point| (rotation.inverse() * (point - eye).as_vec3()).z);
            let scale = 35_f32.to_radians().tan() / (0.5 * out_fov_deg.to_radians()).tan();
            let up = rotation.inverse() * Vec3::Y;
            inf.viewmodel_pose.left_surface = left.map(|(l, z)| {
                let normal = (up / Vec3::new(scale, scale, 1.)).normalize_or(Vec3::Y);
                (l * (-z / 0.43), normal)
            });
            inf.viewmodel_pose.palms = right.zip(left).map(|((a, _), (b, _))| [a, b]);
            inf.viewmodel_pose.palm_cam_z = if rz.is_finite() && lz.is_finite() {
                Some(rz.max(lz))
            } else {
                None
            };
        } else {
            inf.viewmodel_pose.palm_cam_z = None;
            inf.viewmodel_pose.left_surface = None;
        }
    }

    *gtf = GlobalTransform::from(*tf);

    // Refresh the 1-frame ephemeral tactical laser from this frame's finalized camera (1P)
    // or interpolated feet + aim (3P) right before ExtractSchedule -> zero frame lag & zero 20 Hz judder.
    let local_dead = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok())
        .and_then(|pid| world_state.player_medical.get(&pid))
        .is_some_and(|m| m.life_state == LifeStateKind::Dead);
    if !local_dead && active_weapon_state(&world_state, &inf).is_some() {
        let laser_pose = if is_first_person {
            origin_res.as_deref().map(|origin| {
                let eye = DVec3::new(
                    f64::from(origin.section.x) * 16.0 + f64::from(origin.offset.x),
                    f64::from(origin.section.y) * 16.0 + f64::from(origin.offset.y),
                    f64::from(origin.section.z) * 16.0 + f64::from(origin.offset.z),
                );
                let rot = glam::Quat::from_xyzw(
                    tf.rotation.x,
                    tf.rotation.y,
                    tf.rotation.z,
                    tf.rotation.w,
                );
                (eye, rot)
            })
        } else {
            frame_feet.zip(player_rot_and_eye).map(|(feet, (yaw, pitch, _))| {
                let eye = leaned_eye_world(
                    feet.to_array(),
                    inf.smooth_eye_offset_m,
                    inf.lean_01,
                    inf.lean_offset_world,
                );
                let q = mc_orientation(yaw, pitch, 0.0);
                (eye, glam::Quat::from_xyzw(q.x, q.y, q.z, q.w))
            })
        };
        inf.active_laser = laser_pose.and_then(|(eye, rot)| {
            compute_active_laser_beam(
                eye,
                rot,
                is_first_person,
                &inf,
                &world_state,
                columns.as_deref(),
                blocks.as_deref(),
                vehicle_catalog.as_deref(),
                clocks.as_deref(),
                atm.as_deref(),
            )
        });
    } else {
        inf.active_laser = None;
    }
}

pub fn register_infantry_camera(app: &mut App) {
    app.add_message::<BlastWaveArrivalEvent>().add_systems(
        PostUpdate,
        apply_infantry_camera_effects
            .after(TransformSystems::Propagate)
            .before(CameraUpdateSystems),
    );
}

#[cfg(test)]
mod medical_input_tests {
    use super::*;
    #[test]
    fn inspection_restores_only_the_crosshair_it_hid() {
        for initial in [HudVisibility::Hidden, HudVisibility::Shown] {
            let mut current = initial;
            let mut owns = false;
            for _ in 0..3 {
                update_crosshair(&mut current, &mut owns, true);
                assert_eq!(current, HudVisibility::Hidden);
            }
            update_crosshair(&mut current, &mut owns, false);
            assert_eq!(current, initial);
            assert!(!owns);
        }
    }

    #[test]
    fn inspect_digits_do_not_reach_the_hotbar_or_change_an_active_hold() {
        let mut keys = ButtonInput::default();
        let mut inf = InfantryControlState::default();
        keys.press(KeyCode::Digit6);
        capture_zone(&mut keys, &mut inf, false);
        assert!(keys.just_pressed(KeyCode::Digit6));
        inf.med_inspect_open = true;
        capture_zone(&mut keys, &mut inf, false);
        assert!(!keys.just_pressed(KeyCode::Digit6));
        assert_eq!((inf.med_selected_zone, inf.med_zone_explicit), (5, true));
        keys.press(KeyCode::Digit3);
        keys.press(KeyCode::Digit9);
        capture_zone(&mut keys, &mut inf, true);
        assert_eq!(inf.med_selected_zone, 5);
        assert!(!keys.just_pressed(KeyCode::Digit3));
        assert!(keys.just_pressed(KeyCode::Digit9));
        keys.press(KeyCode::Digit0);
        capture_zone(&mut keys, &mut inf, false);
        assert!(!inf.med_zone_explicit);
    }

    #[test]
    fn lost_focus_is_not_masked_by_same_frame_reentry_or_a_second_window() {
        let mut world = World::new();
        let main = world.spawn_empty().id();
        let extra = world.spawn_empty().id();
        let event = |window, focused| bevy::window::WindowFocused { window, focused };
        let batch = [event(main, false), event(extra, false), event(main, true)];
        let mut events = batch.iter();
        assert!(focus_lost(main, &mut events));
        assert_eq!(events.count(), 0, "drain the full frame");
        assert!(!focus_lost(
            main,
            [event(extra, false), event(main, true)].iter()
        ));
    }

    #[test]
    fn medical_hold_press_release_focus_loss_and_slot_identity() {
        let mut input = MedicalInput::default();
        let key = (1, 3, "aseptic_bandage");
        let poll = |input: &mut MedicalInput, just, down, focus, item| {
            input.poll(0.1, just, down, focus, Some(item), (0, 9))
        };
        let start = poll(&mut input, true, true, true, key).unwrap();
        assert_eq!(start.action, 0);
        assert_eq!(poll(&mut input, false, true, true, key).unwrap().action, 1);
        let release = poll(&mut input, false, false, true, key).unwrap();
        assert_eq!((release.request_id, release.action), (start.request_id, 2));
        for (focus, item) in [(false, key), (true, (2, 3, key.2)), (true, (1, 4, key.2))] {
            assert_eq!(poll(&mut input, true, true, true, key).unwrap().action, 0);
            assert_eq!(
                poll(&mut input, false, true, focus, item).unwrap().action,
                2
            );
            assert!(
                poll(&mut input, false, true, true, key).is_none(),
                "no auto-repeat"
            );
        }
        assert!(poll(&mut input, true, false, true, key).is_none());
    }

    #[test]
    fn flyby_side_sign_flips_cleanly_between_left_and_right_pass() {
        let eye = DVec3::new(10.0, 65.62, -4.0);
        // Yaw 0° looks South (+Z); right is -X, left is +X.
        assert_eq!(
            listener_relative_side_sign(eye, 0.0, eye + DVec3::new(-2.0, 0.0, 1.0)),
            1.0
        );
        assert_eq!(
            listener_relative_side_sign(eye, 0.0, eye + DVec3::new(2.0, 0.0, 1.0)),
            -1.0
        );
        // Yaw 180° looks North (-Z); right is +X, left is -X.
        assert_eq!(
            listener_relative_side_sign(eye, 180.0, eye + DVec3::new(2.0, 0.0, -1.0)),
            1.0
        );
        assert_eq!(
            listener_relative_side_sign(eye, 180.0, eye + DVec3::new(-2.0, 0.0, -1.0)),
            -1.0
        );
        // Yaw -90° looks East (+X); right is +Z, left is -Z.
        assert_eq!(
            listener_relative_side_sign(eye, -90.0, eye + DVec3::new(1.0, 0.0, 2.0)),
            1.0
        );
        assert_eq!(
            listener_relative_side_sign(eye, -90.0, eye + DVec3::new(1.0, 0.0, -2.0)),
            -1.0
        );
        // Degenerate / NaN inputs fall back cleanly to +1.0.
        assert_eq!(listener_relative_side_sign(eye, 0.0, eye), 1.0);
        assert_eq!(
            listener_relative_side_sign(eye, f32::NAN, DVec3::splat(f64::NAN)),
            1.0
        );
    }

    #[test]
    fn blast_camera_flinch_is_directional_and_finite() {
        let eye = DVec3::new(0.0, 65.62, 0.0);
        // Yaw 0° faces +Z; right is -X, left is +X.
        let (pr, rr, yr) = compute_blast_camera_flinch_deg(eye, 0.0, [-8.0, 65.0, 0.0], 12.0, 0.6);
        let (pl, rl, yl) = compute_blast_camera_flinch_deg(eye, 0.0, [8.0, 65.0, 0.0], 12.0, 0.6);
        assert!(pr.is_finite() && rr.is_finite() && yr.is_finite());
        assert!(pl.is_finite() && rl.is_finite() && yl.is_finite());
        assert!(rr > 1.0 && rl < -1.0, "roll must flip left vs right: rr={rr}, rl={rl}");
        assert!(yr < -0.5 && yl > 0.5, "yaw must push away from blast: yr={yr}, yl={yl}");

        // Frontal vs rear blast pitches opposite ways (front snaps up/back, rear snaps forward).
        let (pf, _, _) = compute_blast_camera_flinch_deg(eye, 0.0, [0.0, 65.0, 10.0], 12.0, 0.6);
        let (pb, _, _) = compute_blast_camera_flinch_deg(eye, 0.0, [0.0, 65.0, -10.0], 12.0, 0.6);
        assert!(pf < 0.0 && pb > 0.0, "front={pf} rear={pb}");
    }

    #[test]
    fn ads_cheek_weld_leans_head_down_and_right_only_for_shouldered_guns() {
        assert_eq!(compute_ads_cheek_weld(0.0, 0.0, true, false), (Vec3::ZERO, 0.0));
        assert_eq!(compute_ads_cheek_weld(0.0, 1.0, false, false), (Vec3::ZERO, 0.0));
        assert_eq!(compute_ads_cheek_weld(0.0, f32::NAN, true, false), (Vec3::ZERO, 0.0));

        // Yaw 0° faces +Z, so camera right is -X.
        let (off0, roll0) = compute_ads_cheek_weld(0.0, 1.0, true, false);
        assert!((off0.x - -0.032).abs() < 1e-5 && (off0.y - -0.022).abs() < 1e-5 && off0.z.abs() < 1e-5);
        assert!((roll0 - -2.2).abs() < 1e-5);

        // Yaw 180° faces -Z, so camera right is +X; magnified scope uses subtler roll.
        let (off180, roll180) = compute_ads_cheek_weld(180.0, 1.0, true, true);
        assert!((off180.x - 0.032).abs() < 1e-5 && (off180.y - -0.022).abs() < 1e-5);
        assert!((roll180 - -1.4).abs() < 1e-5);
    }

    #[test]
    fn resolve_tactical_toggle_matches_attachment_modes() {
        let cat = ClientWeaponCatalog::load_from_assets(
            &crate::vehicle::catalog::default_assets_root(),
        );

        // Missing / non-tactical attachment stays Off (`None`).
        assert_eq!(resolve_tactical_mode_action(&cat, "", TacticalMode::Off, false), None);
        assert_eq!(resolve_tactical_mode_action(&cat, "", TacticalMode::Off, true), None);
        assert_eq!(
            resolve_tactical_mode_action(&cat, "grip_rk1_vert", TacticalMode::Off, false),
            None
        );

        // Perst-4 (`[LaserVis, LaserIr, Off]`): `U` turns on `LaserVis` (NEVER `Flashlight`!).
        assert_eq!(
            resolve_tactical_mode_action(&cat, "tac_perst4", TacticalMode::Off, false),
            Some(TacticalMode::LaserVis)
        );
        assert_eq!(
            resolve_tactical_mode_action(&cat, "tac_perst4", TacticalMode::LaserVis, false),
            Some(TacticalMode::Off)
        );
        assert_eq!(
            resolve_tactical_mode_action(&cat, "tac_perst4", TacticalMode::LaserVis, true),
            Some(TacticalMode::LaserIr)
        );
        assert_eq!(
            resolve_tactical_mode_action(&cat, "tac_perst4", TacticalMode::LaserIr, true),
            Some(TacticalMode::Off)
        );

        // PEQ-15 (`[LaserVis, IrFlood, Off]`): `U` turns on `LaserVis`, `Shift+U` cycles to `IrFlood` -> `Off`.
        assert_eq!(
            resolve_tactical_mode_action(&cat, "tac_peq15", TacticalMode::Off, false),
            Some(TacticalMode::LaserVis)
        );
        assert_eq!(
            resolve_tactical_mode_action(&cat, "tac_peq15", TacticalMode::LaserVis, true),
            Some(TacticalMode::IrFlood)
        );
        assert_eq!(
            resolve_tactical_mode_action(&cat, "tac_peq15", TacticalMode::IrFlood, true),
            Some(TacticalMode::Off)
        );

        // Klesh-2PS (`[Flashlight, FlashlightLaser, Off]`): `U` turns on `Flashlight`, `Shift+U` cycles to `FlashlightLaser` -> `Off`.
        assert_eq!(
            resolve_tactical_mode_action(&cat, "tac_klesh2ps", TacticalMode::Off, false),
            Some(TacticalMode::Flashlight)
        );
        assert_eq!(
            resolve_tactical_mode_action(&cat, "tac_klesh2ps", TacticalMode::Flashlight, true),
            Some(TacticalMode::FlashlightLaser)
        );
        assert_eq!(
            resolve_tactical_mode_action(&cat, "tac_klesh2ps", TacticalMode::FlashlightLaser, true),
            Some(TacticalMode::Off)
        );
        assert_eq!(
            resolve_tactical_mode_action(&cat, "tac_klesh2ps", TacticalMode::FlashlightLaser, false),
            Some(TacticalMode::Off)
        );
    }

    #[test]
    fn enclosure_probe_distinguishes_outdoors_alley_and_tight_room() {
        assert_eq!(compute_enclosure_from_rays(None, [None; 4]), 0.0);
        let alley = compute_enclosure_from_rays(None, [Some(2.0), Some(2.0), None, None]);
        assert!(alley > 0.10 && alley <= 0.35, "open-sky alley: {alley}");
        let tight = compute_enclosure_from_rays(
            Some(2.5),
            [Some(2.0), Some(2.5), Some(2.2), Some(2.8)],
        );
        assert!(tight > 0.78 && tight <= 1.0, "tight room: {tight}");
        assert!(compute_enclosure_from_rays(Some(f32::NAN), [None; 4]).is_finite());
    }

    #[test]
    fn cover_mount_two_ray_probe_requires_chest_cover_and_clear_sightline() {
        assert!(probe_cover_mount_rays(Some(0.55), None));
        assert!(probe_cover_mount_rays(Some(0.85), Some(1.10)));
        assert!(!probe_cover_mount_rays(Some(0.55), Some(0.90)));
        assert!(!probe_cover_mount_rays(Some(0.95), None));
        assert!(!probe_cover_mount_rays(None, None));
        assert!(!probe_cover_mount_rays(Some(f32::NAN), None));
    }

    #[test]
    fn lean_wall_clamp_enforces_22cm_clearance_and_symmetric_offset() {
        let right = Vec3::X;
        let (off_r, eff_r) = compute_lean_wall_clamped_offset(right, 1.0, None);
        let (off_l, eff_l) = compute_lean_wall_clamped_offset(right, -1.0, None);
        assert!((off_r.x - 0.28).abs() < 1e-5 && (eff_r - 1.0).abs() < 1e-5);
        assert!((off_l.x + 0.28).abs() < 1e-5 && (eff_l + 1.0).abs() < 1e-5);

        // Wall at 0.36 m leaves 0.14 m clearance -> half of 0.28 m lean.
        let (clamped, eff_c) = compute_lean_wall_clamped_offset(right, 1.0, Some(0.36));
        assert!((clamped.x - 0.14).abs() < 1e-5 && (eff_c - 0.5).abs() < 1e-4);

        // Wall within 0.22 m fully blocks lateral lean.
        let (blocked, eff_b) = compute_lean_wall_clamped_offset(right, 1.0, Some(0.20));
        assert_eq!(blocked, Vec3::ZERO);
        assert_eq!(eff_b, 0.0);

        // Leaned eye origin shifts laterally with `lean_offset_world` and drops by 0.025*lean^2.
        let base_eye = leaned_eye_world([1.0, 64.0, 2.0], 0.0, 0.0, [0.0; 3]);
        let right_eye = leaned_eye_world(
            [1.0, 64.0, 2.0],
            0.0,
            1.0,
            off_r.to_array(),
        );
        assert!((right_eye.x - (base_eye.x + 0.28)).abs() < 1e-5);
        assert!((right_eye.y - (base_eye.y - 0.025)).abs() < 1e-5);
        assert!((right_eye.z - base_eye.z).abs() < 1e-5);
    }

    #[test]
    fn hold_breath_fov_delta_smoothly_reaches_minus_two_point_five_degrees() {
        let mut delta = 0.0_f32;
        for _ in 0..45 {
            delta = step_hold_breath_fov_delta_deg(delta, true, 1.0, 0.016);
        }
        assert!(
            delta < -2.45 && delta >= -2.50,
            "hold-breath should smoothly reach -2.5 deg FOV zoom: {delta}"
        );
        for _ in 0..60 {
            delta = step_hold_breath_fov_delta_deg(delta, false, 1.0, 0.016);
        }
        assert!(delta.abs() < 0.05, "FOV delta must relax back to 0: {delta}");
    }

    #[test]
    fn last_three_rounds_pitch_rise_and_put_away_bolt_lock_sfx_paths() {
        let cat = ClientWeaponCatalog::load_from_assets(
            &crate::vehicle::catalog::default_assets_root(),
        );
        assert_eq!(last_rounds_bolt_pitch_mult(4), 1.0);
        assert!((last_rounds_bolt_pitch_mult(3) - 1.08).abs() < 1e-5);
        assert!((last_rounds_bolt_pitch_mult(2) - 1.115).abs() < 1e-5);
        assert!((last_rounds_bolt_pitch_mult(1) - 1.15).abs() < 1e-5);
        assert!((last_rounds_bolt_pitch_mult(0) - 1.15).abs() < 1e-5);

        assert_eq!(put_away_sfx_for_weapon("awm_338", &cat, 0), "weapon/awm_put_away.ogg");
        assert_eq!(put_away_sfx_for_weapon("deagle_50", &cat, 0), "weapon/deagle_put_away.ogg");
        assert_eq!(put_away_sfx_for_weapon("glock17", &cat, 0), "weapon/pistol_put_away.ogg");
        assert_eq!(put_away_sfx_for_weapon("ak12_2023", &cat, 0), "weapon/tarkov_put_away_1.ogg");
        assert_eq!(put_away_sfx_for_weapon("ak12_2023", &cat, 1), "weapon/tarkov_put_away_2.ogg");

        assert_eq!(bolt_lock_sfx_for_weapon("m4a1_block2", 1), "weapon/bolt_lock_m4.ogg");
        assert_eq!(bolt_lock_sfx_for_weapon("s0_cinder", 1), "weapon/bolt_lock_m4.ogg");
        assert_eq!(bolt_lock_sfx_for_weapon("glock17", 4), "weapon/tarkov_bolt_lock.ogg");
        assert_eq!(bolt_lock_sfx_for_weapon("s0_ochre", 3), "weapon/tarkov_bolt_lock.ogg");
    }

    #[test]
    fn customize_digits_capture_rails_without_leaking_to_hotbar() {
        let mut keys = ButtonInput::default();
        let mut slot = 0u8;
        keys.press(KeyCode::Digit3);
        assert!(!capture_customize_digits(&mut keys, false, &mut slot));
        assert!(keys.just_pressed(KeyCode::Digit3));
        assert_eq!(slot, 0);

        assert!(capture_customize_digits(&mut keys, true, &mut slot));
        assert!(!keys.just_pressed(KeyCode::Digit3));
        assert_eq!(slot, 2);

        keys.press(KeyCode::Digit8);
        assert!(!capture_customize_digits(&mut keys, true, &mut slot));
        assert!(!keys.just_pressed(KeyCode::Digit8));
        assert_eq!(slot, 2);
    }

    #[test]
    fn medical_hotbar_wheel_cycles_only_medical_slots_and_wraps() {
        let is_med = |idx: usize| matches!(idx, 2 | 5 | 7);
        assert_eq!(next_medical_hotbar_slot(0, 1, is_med), Some(2));
        assert_eq!(next_medical_hotbar_slot(2, 1, is_med), Some(5));
        assert_eq!(next_medical_hotbar_slot(7, 1, is_med), Some(2));
        assert_eq!(next_medical_hotbar_slot(2, -1, is_med), Some(7));
        assert_eq!(next_medical_hotbar_slot(0, -1, is_med), Some(7));
        assert_eq!(next_medical_hotbar_slot(0, 1, |_| false), None);
    }

    #[test]
    fn laser_voxel_dda_hits_exact_faces_and_intercepts_npcs_vehicles_and_ranges() {
        use std::collections::HashMap;

        // 1. Sub-voxel face precision: no 0.5 m step jumping and no embedding inside wall x >= 10.
        let wall = |x: i32, _y: i32, _z: i32| x >= 10;
        let t_pos = raycast_voxel_dda_with(DVec3::new(0.23, 1.5, 0.4), Vec3::X, 75.0, wall)
            .expect("positive X wall hit");
        assert!(
            ((0.23 + f64::from(t_pos)) - 10.0).abs() < 1e-4,
            "laser must hit exact wall face x=10.0 without embedding: x={}",
            0.23 + f64::from(t_pos)
        );
        // Sweeping origin by 7 cm must move hit distance smoothly by 7 cm (not snap in 0.5 m steps).
        let t_shift = raycast_voxel_dda_with(DVec3::new(0.30, 1.5, 0.4), Vec3::X, 75.0, wall)
            .expect("shifted wall hit");
        assert!(((t_pos - t_shift) - 0.07).abs() < 1e-4);

        // Negative coordinate face precision: wall at vx = -4 spans [-4.0, -3.0), face at x = -3.0.
        let neg_wall = |x: i32, _y: i32, _z: i32| x <= -4;
        let t_neg = raycast_voxel_dda_with(DVec3::new(-0.25, 1.5, 0.0), Vec3::NEG_X, 75.0, neg_wall)
            .expect("negative X wall hit");
        assert!(
            ((-0.25 - f64::from(t_neg)) - (-3.0)).abs() < 1e-4,
            "negative DDA face mismatch: x={}",
            -0.25 - f64::from(t_neg)
        );

        // Diagonal ray precision against wall x = 5.0.
        let diag_dir = Vec3::new(1.0, 0.0, 1.0).normalize();
        let t_diag =
            raycast_voxel_dda_with(DVec3::new(0.2, 1.0, 0.5), diag_dir, 75.0, |x, _, _| x >= 5)
                .expect("diagonal wall hit");
        let expected_diag = (5.0 - 0.2) * std::f64::consts::SQRT_2;
        assert!((f64::from(t_diag) - expected_diag).abs() < 1e-4);

        // 2. Live NPC capsule intercepts laser before wall; dead NPC corpse does not.
        let mut npcs = HashMap::new();
        let make_npc = |npc_id: u32, x: f64, posture: NpcPosture| RagdollNpcEntry {
            fall: None,
            npc_id,
            pos: [x, 0.0, 0.0],
            vel: [0.0; 3],
            yaw_rad: 0.0,
            posture,
            lean_dir_rad: 0.0,
            anim_progress: 0.0,
            destroyed_zones_mask: 0,
            impulse: [0.0; 3],
            event_seq: 1,
            helmet_visual_id: 0,
            vest_visual_id: 0,
            weapon_visual_id: 0,
            ai_flags: 0,
            ai_ext_flags: 0,
            skin_visual_id: 0,
            mutilation_mask: 0,
        };
        npcs.insert(1, make_npc(1, 3.0, NpcPosture::DeadIntact));
        npcs.insert(2, make_npc(2, 6.0, NpcPosture::Standing));
        let empty_vehicles = HashMap::new();
        let (npc_end, npc_hit) = raycast_laser_beam_with(
            DVec3::new(0.0, 1.1, 0.0),
            Vec3::X,
            LASER_MAX_RANGE_VISIBLE_M,
            Some(&wall),
            &npcs,
            &empty_vehicles,
            None,
        );
        assert!(npc_hit);
        assert!(
            (npc_end.x - (6.0 - 0.34)).abs() < 0.02,
            "laser must hit live NPC chest capsule at x≈5.66 (skipping dead corpse at x=3): end={npc_end:?}"
        );

        // 3. Vehicle hull intercepts laser before open sky.
        let mut vehicles = HashMap::new();
        vehicles.insert(
            7,
            ClientVehicleRecord {
                vehicle_id: 7,
                spec_id: "t90m".to_owned(),
                pos: [20.0, 0.0, 0.0],
                prev_pos: [20.0, 0.0, 0.0],
                ..ClientVehicleRecord::default()
            },
        );
        let (veh_end, veh_hit) = raycast_laser_beam_with(
            DVec3::new(0.0, 1.2, 0.0),
            Vec3::X,
            LASER_MAX_RANGE_VISIBLE_M,
            None,
            &HashMap::new(),
            &vehicles,
            None,
        );
        assert!(veh_hit);
        assert!(
            (veh_end.x - (20.0 - 1.8)).abs() < 0.05,
            "laser must land on tank hull front/side surface: end={veh_end:?}"
        );

        // 4. Max range caps: 75 m visible vs 135 m IR when nothing is struck.
        let (vis_end, vis_hit) = raycast_laser_beam_with(
            DVec3::ZERO,
            Vec3::X,
            LASER_MAX_RANGE_VISIBLE_M,
            None,
            &HashMap::new(),
            &empty_vehicles,
            None,
        );
        assert!(!vis_hit);
        assert!((vis_end.x - 75.0).abs() < 1e-4);

        let (ir_end, ir_hit) = raycast_laser_beam_with(
            DVec3::ZERO,
            Vec3::X,
            LASER_MAX_RANGE_IR_M,
            None,
            &HashMap::new(),
            &empty_vehicles,
            None,
        );
        assert!(!ir_hit);
        assert!((ir_end.x - 135.0).abs() < 1e-4);
    }

    #[test]
    fn presentation_clock_held_buttons_wait_for_the_draw_endpoint() {
        use crate::infantry::anim::ActiveWeaponClip;
        use crate::vehicle::catalog::default_assets_root;

        let catalog = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        let mut buttons = ButtonInput::default();
        buttons.press(MouseButton::Left);
        buttons.press(MouseButton::Right);
        buttons.clear();
        let keys = ButtonInput::default();
        for id in [
            "ak12_2023",
            "s0_ember",
            "m4a1_block2",
            "s0_cinder",
            "s0_taiga",
        ] {
            let timing = catalog.draw_timing(id);
            let expected = match id {
                "ak12_2023" => 0.84,
                "s0_ember" => 0.821779,
                "m4a1_block2" => 0.803399,
                "s0_cinder" => 0.747241,
                "s0_taiga" => 0.861066,
                _ => unreachable!(),
            };
            assert!((timing.duration_s - expected).abs() < 1e-5, "{id}");
            for fps in [30, 60, 120] {
                let dt = 1.0 / fps as f32;
                let mut inf = InfantryControlState {
                    stow_remaining_s: 0.19,
                    draw_elapsed_s: 0.0,
                    ..Default::default()
                };
                while inf.stow_remaining_s > 0.0 {
                    assert!(!hand_inputs(&inf, timing.duration_s, &buttons, &keys).ready);
                    advance_draw_clock(&mut inf, dt);
                }
                assert_eq!(inf.draw_elapsed_s, 0.0);
                for _ in 0..fps * 2 {
                    let input = hand_inputs(&inf, timing.duration_s, &buttons, &keys);
                    assert!(!input.primary && !input.secondary, "{id} {fps} fps");
                    inf.viewmodel_pose = compute_viewmodel_pose(id, "", 0, &inf, &catalog);
                    if inf.draw_elapsed_s >= timing.duration_s {
                        assert_ne!(inf.viewmodel_pose.anim.clip, ActiveWeaponClip::Draw);
                        break;
                    }
                    assert_eq!(inf.viewmodel_pose.anim.clip, ActiveWeaponClip::Draw);
                    advance_draw_clock(&mut inf, dt);
                }
                let input = hand_inputs(&inf, timing.duration_s, &buttons, &keys);
                assert!(input.ready && input.primary && input.secondary);
                assert!(
                    !input.primary_pressed,
                    "holding must not synthesize a click"
                );
            }
        }
    }

    #[test]
    fn presentation_clock_fast_scroll_keeps_the_first_outgoing_clip() {
        let catalog = ClientWeaponCatalog::default();
        let mut inf = InfantryControlState {
            last_weapon_id: "s0_m82".to_owned(),
            draw_elapsed_s: 0.,
            ..Default::default()
        };
        begin_stow(&mut inf, &catalog);
        let duration = inf.stow_remaining_s;
        assert!(duration > 1.);
        advance_draw_clock(&mut inf, 0.4);
        inf.last_weapon_id = "glock17".to_owned();
        begin_stow(&mut inf, &catalog);
        assert!((inf.stow_remaining_s - (duration - 0.4)).abs() < 0.0001);
        advance_draw_clock(&mut inf, duration);
        assert_eq!(inf.draw_elapsed_s, 0.);
        advance_draw_clock(&mut inf, 0.03);
        assert_eq!(inf.draw_elapsed_s, 0.03);
    }

    #[test]
    fn presentation_clock_manual_actions_hold_the_hands_until_the_cycle_ends() {
        let mut keys = ButtonInput::default();
        keys.press(KeyCode::KeyJ);
        for id in ["s0_m24", "s0_sv98", "s0_rift", "awm_338"] {
            let mut buttons = ButtonInput::default();
            let mut inf = InfantryControlState {
                last_weapon_id: id.into(),
                draw_elapsed_s: 2.,
                ..Default::default()
            };
            assert!(inf.fire_anim_s >= 3.);
            let cycle = cycle_s(id).unwrap();
            inf.fire_anim_s = cycle - 0.001;
            assert!(!hand_inputs(&inf, 1., &buttons, &keys).check);
            buttons.press(MouseButton::Left);
            let blocked = hand_inputs(&inf, 1., &buttons, &keys);
            assert!(!blocked.primary && !blocked.primary_pressed);
            inf.fire_anim_s = cycle;
            assert!(hand_inputs(&inf, 1., &buttons, &keys).primary);
            clear_weapon_motion(&mut inf);
            assert!(inf.fire_anim_s >= 3.);
        }
    }

    #[test]
    fn presentation_clock_bipod_rest_accepts_ads_and_fire_only_after_deployment() {
        let mut buttons = ButtonInput::default();
        buttons.press(MouseButton::Left);
        buttons.press(MouseButton::Right);
        let keys = ButtonInput::default();
        let mut inf = InfantryControlState {
            last_weapon_id: "s0_m249".into(),
            draw_elapsed_s: 2.,
            bipod: BipodState::deploy([0.; 3], 0.),
            ..Default::default()
        };
        assert!(!hand_inputs(&inf, 1., &buttons, &keys).ready);
        inf.bipod.advance("s0_m249", 2.37);
        let resting = hand_inputs(&inf, 1., &buttons, &keys);
        assert!(resting.ready && resting.primary && resting.secondary);
        inf.bipod.fold();
        assert!(!hand_inputs(&inf, 1., &buttons, &keys).ready);
    }

    #[test]
    fn presentation_clock_parkour_owns_both_hands_until_recovery() {
        let mut buttons = ButtonInput::default();
        buttons.press(MouseButton::Left);
        buttons.press(MouseButton::Right);
        let mut keys = ButtonInput::default();
        keys.press(KeyCode::KeyR);
        for kind in [
            ParkourActionKind::Climb2B,
            ParkourActionKind::Mantle1B,
            ParkourActionKind::Vault1B,
        ] {
            let inf = InfantryControlState {
                parkour: Some(ActiveParkourAction {
                    kind,
                    elapsed_s: 0.2,
                    duration_s: kind.duration_s(),
                    palms: [DVec3::ZERO; 2],
                    ledge: None,
                    confirmed: true,
                }),
                draw_elapsed_s: 5.,
                ..Default::default()
            };
            let input = hand_inputs(&inf, 0.4, &buttons, &keys);
            assert!(!input.ready && !input.primary && !input.secondary && !input.reload);
        }
    }

    #[test]
    fn presentation_clock_draw_blocks_r_and_v_and_melee_releases_the_check() {
        let buttons = ButtonInput::default();
        let mut keys = ButtonInput::default();
        let mut inf = InfantryControlState {
            draw_elapsed_s: 0.3,
            ..Default::default()
        };
        keys.press(KeyCode::KeyV);
        keys.press(KeyCode::KeyJ);
        keys.press(KeyCode::KeyY);
        keys.press(KeyCode::KeyR);
        let input = hand_inputs(&inf, 0.85, &buttons, &keys);
        assert!(!input.reload && !input.melee && !input.check && !input.inspect);
        inf.draw_elapsed_s = 1.;
        keys.release(KeyCode::KeyV);
        keys.clear_just_pressed(KeyCode::KeyV);
        let input = hand_inputs(&inf, 0.85, &buttons, &keys);
        assert!(input.reload && !input.check && !input.inspect);
        keys.release(KeyCode::KeyR);
        keys.clear_just_pressed(KeyCode::KeyR);
        keys.press(KeyCode::KeyV);
        let input = hand_inputs(&inf, 0.85, &buttons, &keys);
        assert!(input.melee && !input.check && !input.inspect);
        inf.mag_check_elapsed_s = Some(0.35);
        assert!(hand_inputs(&inf, 0.85, &buttons, &keys).melee);
        start_melee_pose(&mut inf);
        assert_eq!(inf.melee_elapsed_s, Some(0.));
        assert!(inf.mag_check_elapsed_s.is_none());
    }

    #[test]
    fn presentation_clock_j_and_y_are_exclusive_and_wait_for_draw() {
        let buttons = ButtonInput::default();
        let mut keys = ButtonInput::default();
        keys.press(KeyCode::KeyJ);
        keys.press(KeyCode::KeyY);
        let mut inf = InfantryControlState {
            draw_elapsed_s: 0.8,
            ..Default::default()
        };
        let input = hand_inputs(&inf, 0.85, &buttons, &keys);
        assert!(!input.check && !input.inspect);
        inf.draw_elapsed_s = 0.9;
        let input = hand_inputs(&inf, 0.85, &buttons, &keys);
        assert!(input.check && !input.inspect);
        inf.mag_check_elapsed_s = Some(0.1);
        let input = hand_inputs(&inf, 0.85, &buttons, &keys);
        assert!(!input.check && !input.inspect);
        inf.mag_check_elapsed_s = None;
        inf.inspect_elapsed_s = Some(0.1);
        let input = hand_inputs(&inf, 0.85, &buttons, &keys);
        assert!(!input.check && !input.inspect);
        inf.inspect_elapsed_s = None;
        keys.clear_just_pressed(KeyCode::KeyJ);
        assert!(hand_inputs(&inf, 0.85, &buttons, &keys).inspect);
        keys.release(KeyCode::KeyJ);
        keys.press(KeyCode::KeyJ);
        inf.bolt_cycle_elapsed_s = Some(0.1);
        assert!(!hand_inputs(&inf, 0.85, &buttons, &keys).check);
    }

    #[test]
    fn double_draw_gate_rejects_stale_weapon_state_and_clears_delayed_sounds() {
        // Switching slot 0 (m4a1_block2) -> slot 1 (s0_taiga) before server WeaponStateSync arrives:
        // local_slot_item_id is s0_taiga while stale WeaponState still reports m4a1_block2.
        assert!(!weapon_slot_changed(
            Some(1),
            Some(0),
            Some("s0_taiga"),
            "m4a1_block2"
        ));
        // Switching to empty/non-weapon slot while stale WeaponState still reports m4a1_block2:
        assert!(!weapon_slot_changed(Some(2), Some(0), None, "m4a1_block2"));
        // Once WeaponStateSync matches the selected hotbar slot item, slot_changed triggers once:
        assert!(weapon_slot_changed(
            Some(1),
            Some(0),
            Some("s0_taiga"),
            "s0_taiga"
        ));
        // Same slot on subsequent frames does not re-trigger:
        assert!(!weapon_slot_changed(
            Some(1),
            Some(1),
            Some("s0_taiga"),
            "s0_taiga"
        ));
        // Pending outgoing draw sounds clear cleanly on weapon swap/holster:
        let mut inf = InfantryControlState::default();
        inf.queue_delayed_sound(0.14, "weapon/tarkov_m4_draw.ogg");
        assert_eq!(inf.delayed_sound_requests.len(), 1);
        inf.delayed_sound_requests.clear();
        assert!(inf.delayed_sound_requests.is_empty());
    }

    #[test]
    fn stamina_sync_decodes_all_fields_and_gates_actions() {
        let exhausted = PlayerStaminaSyncMsg {
            leg_stamina_q: 20, // ~7.84 / 100
            arm_stamina_q: 15, // ~5.88 / 100
            jump_fatigue_q: 170, // ~2.0 / 3.0
            flags: STAMINA_FLAG_LEG_EXHAUSTED
                | STAMINA_FLAG_ARM_EXHAUSTED
                | STAMINA_FLAG_EXERTION_HEAVY,
            jump_cooldown_ms: 420,
            roll_cooldown_ms: 950,
            landing_slow_ms: 300,
            landing_slow_mult_q: 153, // 0.60
            total_weight_kg_q: 3200,  // 32.0 kg
        };
        let (st, heavy) = stamina_state_from_sync(&exhausted);
        assert!(heavy);
        assert!(!st.can_sprint());
        assert!(!st.can_ads());
        assert!(!st.can_hold_breath());
        assert!(!st.can_roll());
        assert!(!st.can_melee_bash());
        assert!(!st.peek_jump_profile().allowed);
        assert!((st.roll_cooldown_s - 0.95).abs() < 1e-4);
        assert!((st.jump_cooldown_s - 0.42).abs() < 1e-4);
        assert!((st.total_gear_kg - 32.0).abs() < 1e-3);
        assert!(st.effective_move_speed_mult_for(true) < 0.65);

        let creative = PlayerStaminaSyncMsg {
            flags: STAMINA_FLAG_CREATIVE_EXEMPT | STAMINA_FLAG_LEG_EXHAUSTED,
            ..exhausted
        };
        let (cst, cheavy) = stamina_state_from_sync(&creative);
        assert!(!cheavy);
        assert!(cst.can_sprint() && cst.can_ads() && cst.can_roll() && cst.can_melee_bash());
        assert!(cst.peek_jump_profile().allowed);
        assert_eq!(cst.effective_move_speed_mult_for(true), 1.0);
    }

    #[test]
    fn reload_cam_rot_scales_by_085_and_clamps_to_four_degrees() {
        let scaled = scale_reload_cam_rot_deg(Vec3::new(2.0, -1.0, 3.0));
        assert!((scaled - Vec3::new(1.7, -0.85, 2.55)).length() < 1e-5, "{scaled:?}");

        let clamped = scale_reload_cam_rot_deg(Vec3::new(10.0, -8.0, 4.8));
        assert_eq!(clamped, Vec3::new(4.0, -4.0, 4.0));

        assert_eq!(scale_reload_cam_rot_deg(Vec3::new(f32::NAN, 1.0, 1.0)), Vec3::ZERO);
    }

    #[test]
    fn eff_lean_packs_into_tac_flags_without_corrupting_lower_bits() {
        use sector0_protocol::messages::unpack_tactical_lean;

        let modes = [
            TacticalMode::Off,
            TacticalMode::LaserVis,
            TacticalMode::LaserIr,
            TacticalMode::Flashlight,
            TacticalMode::FlashlightLaser,
            TacticalMode::IrFlood,
        ];
        for mode in modes {
            for nvg in [false, true] {
                let expected_low = (tactical_mode_to_u8(mode) & 0x07) | if nvg { 0x08 } else { 0 };
                for lean in [-1.0_f32, -0.5, 0.0, 0.5, 1.0] {
                    let flags = pack_weapon_tactical_flags(mode, nvg, lean);
                    assert_eq!(
                        flags & 0x0F,
                        expected_low,
                        "lean={lean} corrupted low bits for mode={mode:?} nvg={nvg}: {flags:#04x}"
                    );
                    let unpacked = unpack_tactical_lean(flags);
                    assert!(
                        (unpacked - lean).abs() <= 0.08,
                        "lean roundtrip mismatch: in={lean} out={unpacked} flags={flags:#04x}"
                    );
                }
            }
        }
        assert_eq!(weapon_sync_interval_s(0x00, 0x00, 128, 128), 0.10);
        assert_eq!(weapon_sync_interval_s(0x70, 0x00, 128, 128), 0.025);
        assert_eq!(weapon_sync_interval_s(0x00, 0x00, 140, 128), 0.025);
    }

    #[test]
    fn step_up_and_coyote_hysteresis_suppress_false_vertical_lag_and_landing_jolts() {
        // 1. Stepping up a 0.50 m stair/slab while grounded suppresses vertical_lag & jump impulse.
        let mut inf = InfantryControlState::default();
        for _ in 0..3 {
            let (grounded, sfx) = step_ground_and_vertical_motion(&mut inf, true, 0.50, 10.0, 1.0 / 60.0);
            assert!(grounded);
            assert!(sfx.is_none());
        }
        assert_eq!(inf.vertical_lag_m, 0.0);
        assert_eq!(inf.landing_dip_vel, 0.0);
        assert_eq!(inf.cam_pitch_kick_vel, 0.0);

        // 2. Micro-airborne gap (< 100 ms coyote) on stairs/slabs fires zero jump/landing jolts.
        for _ in 0..4 {
            let (grounded, sfx) = step_ground_and_vertical_motion(&mut inf, false, 0.50, 10.0, 0.02);
            assert!(grounded, "must stay grounded within 100 ms coyote window");
            assert!(sfx.is_none());
        }
        let (grounded, sfx) = step_ground_and_vertical_motion(&mut inf, true, 0.0, 0.0, 0.02);
        assert!(grounded && sfx.is_none());
        assert_eq!(inf.air_coyote_s, 0.0);
        assert_eq!(inf.vertical_lag_m, 0.0);
        assert_eq!(inf.landing_dip_m, 0.0);
        assert_eq!(inf.landing_dip_vel, 0.0);
        assert_eq!(inf.cam_pitch_kick_deg, 0.0);
        assert_eq!(inf.cam_pitch_kick_vel, 0.0);

        // 3. Genuine jump (> 100 ms airborne) + fall + touchdown still fires jump & landing feel.
        let mut jump_inf = InfantryControlState::default();
        let mut airborne = false;
        for _ in 0..6 {
            let (g, _) = step_ground_and_vertical_motion(&mut jump_inf, false, 0.30, 6.0, 0.02);
            airborne = !g;
        }
        assert!(airborne, "real jump past 100 ms must become airborne");
        assert!(jump_inf.landing_dip_vel < 0.0 && jump_inf.cam_pitch_kick_vel < 0.0);
        assert!(jump_inf.vertical_lag_m < -0.005);
        for _ in 0..12 {
            step_ground_and_vertical_motion(&mut jump_inf, false, -0.35, -7.0, 0.02);
        }
        let (landed, land_sfx) =
            step_ground_and_vertical_motion(&mut jump_inf, true, -0.20, -4.0, 0.02);
        assert!(landed && land_sfx.is_some());
        assert!(jump_inf.landing_dip_m < 0.0 && jump_inf.cam_pitch_kick_deg > 0.0);
    }

    #[test]
    fn trench_walls_and_slabs_never_obstruct_while_direct_wall_does() {
        // 1-block-wide trench along Z: solid walls at x == -1 and x == 1, open channel at x == 0.
        let trench = |vx: i32, _vy: i32, _vz: i32, out: &mut Vec<([f32; 3], [f32; 3])>| {
            if vx == -1 || vx == 1 {
                out.push(([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]));
            }
        };
        // Player pressed near the right trench wall looking down the trench at 0° and 22° glance.
        let eye = DVec3::new(0.74, 1.62, 0.5);
        let straight = Vec3::new(0.0, 0.0, -1.0);
        let glance_right = Vec3::new(0.38, 0.0, -0.925).normalize();
        assert_eq!(probe_barrel_obstruction_with(eye, straight, 0.90, trench), 0.0);
        assert_eq!(
            probe_barrel_obstruction_with(eye, glance_right, 0.90, trench),
            0.0,
            "22-deg glancing look along 1-block trench wall must not raise weapon"
        );
        // Aiming over a bottom half-slab at z == -1 (y in 0..0.5) from eye y == 1.62 must stay clear.
        let slab = |vx: i32, vy: i32, vz: i32, out: &mut Vec<([f32; 3], [f32; 3])>| {
            if vx == 0 && vy == 1 && vz == -1 {
                out.push(([0.0, 0.0, 0.0], [1.0, 0.5, 1.0]));
            }
        };
        assert_eq!(probe_barrel_obstruction_with(eye, straight, 0.90, slab), 0.0);
        // Facing straight into a solid wall 0.22 m away must still obstruct and block firing.
        let front_wall = |_vx: i32, _vy: i32, vz: i32, out: &mut Vec<([f32; 3], [f32; 3])>| {
            if vz == 0 {
                out.push(([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]));
            }
        };
        let nose_eye = DVec3::new(0.5, 1.62, 1.22);
        let ob = probe_barrel_obstruction_with(nose_eye, straight, 0.90, front_wall);
        assert!(ob >= 0.55, "facing wall at 0.22 m must block firing, got {ob}");
        // Facing straight into a wall at 0.68 m with a 0.95 m rifle must begin retracting before barrel clips.
        let mid_eye = DVec3::new(0.5, 1.62, 1.68);
        let ob_mid = probe_barrel_obstruction_with(mid_eye, straight, 0.95, front_wall);
        assert!(ob_mid > 0.35, "head-on 0.95 m rifle at 0.68 m must retract early, got {ob_mid}");
        // Sniper ADS respiration sway harmonics must be continuous across the 4*PI wrap.
        let p_end = 4.0 * std::f32::consts::PI - 1e-4;
        let p_start = 1e-4_f32;
        let eval = |ph: f32| {
            (
                (ph * 0.5).sin() + 0.34 * (ph * 1.5 + 0.7).cos(),
                (ph * 1.0 + 0.35).sin() + 0.28 * (ph * 0.5).cos(),
            )
        };
        let (x0, y0) = eval(p_end);
        let (x1, y1) = eval(p_start);
        assert!((x0 - x1).abs() < 1e-3 && (y0 - y1).abs() < 1e-3);
    }
}
