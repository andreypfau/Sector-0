use std::collections::{HashMap, HashSet};
use bevy::prelude::*;
use glam::Vec3;
use sector0_medical::zones::WeaponHandlingModifiers;
use sector0_protocol::messages::{
    BodyZone, LifeStateKind, MedicalStateMsg, RELOAD_PHASE_CYCLIC_CANCEL,
    RELOAD_PHASE_CYCLIC_EMPTY_START, RELOAD_PHASE_CYCLIC_END, RELOAD_PHASE_CYCLIC_LOOP,
    RELOAD_PHASE_CYCLIC_START, RELOAD_PHASE_DRY, RELOAD_PHASE_IDLE, WeaponStateSyncMsg,
    ZoneHealthEntry, reload_state_cycle, reload_state_phase,
};
use sector0_weapons::{
    EffectiveWeaponStats, MOUNTED_SWAY_MULT, ObstructionPose, PlayerStance, RecoilSolverState,
    TacticalMode, WeaponClass, classify_obstruction, sprint_out_duration_s,
};

use crate::infantry::anim::{ActiveWeaponClip, WeaponAnimPlayback};
use crate::infantry::catalog::ClientWeaponCatalog;

mod aim_impulse;

/// Distinguishes infantry tactical flashlight from vehicle headlights in ShadowAtlas exclusion.
pub const LOCAL_PLAYER_CASTER_ID: u32 = 0xFFFF_FFFE;

#[cfg(test)]
pub(crate) use sector0_medical::body_pose::gait::{CRAWL_PHASE, RUN_PHASE};

pub use sector0_protocol::parkour::Move as ParkourActionKind;

pub(crate) use sector0_medical::body_pose::footwork::palm_center;

/// Project the world-space contact into the independently rendered 70 degree
/// arm layer, also returning camera-space Z (`< 0` in front of the camera).
pub(crate) fn project_palm_with_z(
    at: glam::DVec3,
    eye: glam::DVec3,
    rotation: glam::Quat,
    fov: f32,
) -> Option<(Vec3, f32)> {
    let v = rotation.inverse() * (at - eye).as_vec3();
    if v.z >= -0.05 || !v.is_finite() {
        return None;
    }
    let scale = 35_f32.to_radians().tan() / (0.5 * fov.to_radians()).tan();
    let xy = (v.truncate() * (scale / -v.z)).clamp(glam::Vec2::splat(-1.6), glam::Vec2::splat(1.6));
    Some((xy.extend(-1.) * 0.43, v.z))
}

#[cfg(test)]
pub(crate) fn project_palm(
    at: glam::DVec3,
    eye: glam::DVec3,
    rotation: glam::Quat,
    fov: f32,
) -> Option<Vec3> {
    project_palm_with_z(at, eye, rotation, fov).map(|(p, _)| p)
}

#[test]
fn projected_hand_follows_the_block_in_camera_space() {
    let eye = glam::DVec3::new(1_000_000.0, 65.3, 1_000_000.0);
    let target = eye + glam::DVec3::new(0.2, -0.23, -0.63);
    for angle in [0., 0.22, -0.31] {
        let view = glam::Quat::from_rotation_z(angle);
        let point = project_palm(target, eye, view, 90.).unwrap();
        let scene = view.inverse() * (target - eye).as_vec3();
        let ndc = point.truncate() / (-point.z * 35_f32.to_radians().tan());
        assert!(ndc.abs_diff_eq(scene.truncate() / (-scene.z), 0.0001));
    }
    assert!(project_palm(eye + glam::DVec3::Z, eye, glam::Quat::IDENTITY, 70.).is_none());
}

#[derive(Clone, Debug)]
pub struct ActiveParkourAction {
    pub kind: ParkourActionKind,
    pub elapsed_s: f32,
    pub duration_s: f32,
    pub ledge: Option<(f64, Vec3)>,
    pub palms: [glam::DVec3; 2],
    pub confirmed: bool,
}

impl ActiveParkourAction {
    pub fn progress_01(&self) -> f32 {
        (self.elapsed_s / self.duration_s.max(0.05)).clamp(0.0, 1.0)
    }

    /// One clock for palms, camera and the remote rig. Crossing the lip is
    /// a reason to release contact, never to play the rest of the clip at 3x.
    pub fn advance(&mut self, _feet: Option<glam::DVec3>, dt: f32) -> bool {
        if dt.is_finite() && dt > 0. {
            self.elapsed_s += dt;
        }
        self.elapsed_s < self.duration_s
    }

    /// Procedural camera `(pitch_deg, roll_deg)` matching `ParkourController.java`.
    pub fn camera_angles_deg(&self) -> (f32, f32) {
        let p = self.progress_01();
        let s = (p * std::f32::consts::PI).sin();
        match self.kind {
            ParkourActionKind::Vault1B => (7.5 * s, 13.0 * s),
            ParkourActionKind::Mantle1B => {
                (6.5 * s - 2.5 * (p * std::f32::consts::TAU).sin(), -3.8 * s)
            }
            ParkourActionKind::Climb2B => (9.0 * s, -4.5 * (p * std::f32::consts::TAU).sin()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ToastKind {
    #[default]
    Info,
    Mode,
    Warning,
    Danger,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ToastIcon {
    #[default]
    None,
    Ammo,
    FireMode,
    Nvg,
    Bipod,
    Medical,
    Radio,
    Warning,
}

#[derive(Clone, Debug)]
pub struct DiegeticToast {
    pub text: String,
    pub color: [f32; 4],
    pub kind: ToastKind,
    pub icon: ToastIcon,
    pub remaining_s: f32,
    pub duration_s: f32,
    pub age_s: f32,
    pub repeat_count: u16,
    pub pulse_t: f32,
}

/// Shared DPI-aware layout for the medical inspection modal (`` ` ``), used identically by
/// `infantry/control.rs` (mouse hit-testing) and `render/hud_2d.rs` (rendering).
#[derive(Clone, Copy, Debug)]
pub struct MedInspectLayout {
    pub scale: f32,
    pub panel: [f32; 4],              // [x, y, w, h]
    pub pip: [f32; 4],                // 3D mannequin PiP rect
    pub zone_rows: [[f32; 4]; 7],     // 7 clickable zone cards
    pub pip_zone_rects: [[f32; 4]; 7], // 7 clickable limb boxes on 3D mannequin
    pub vitals: [f32; 4],             // vitals strip under mannequin
    pub held_strip: [f32; 4],         // bottom held med-item bar
}

#[must_use]
pub fn compute_med_inspect_layout(w: f32, h: f32) -> MedInspectLayout {
    let vw = if w.is_finite() { w.max(16.0) } else { 1280.0 };
    let vh = if h.is_finite() { h.max(16.0) } else { 720.0 };
    let base_w = 576.0_f32;
    let base_h = 376.0_f32;
    let margin = (vh * 0.02).clamp(4.0, 12.0);
    let hotbar_reserve = (vh * 0.115).clamp(24.0, 88.0).min((vh - 24.0).max(0.0));
    let avail_w = (vw - margin * 2.0).max(16.0);
    let avail_h = (vh - hotbar_reserve - margin * 2.0).max(16.0);
    let dpi = (vh / 720.0).clamp(0.70, 1.55);
    let fit = (avail_w / base_w).min(avail_h / base_h);
    let scale = dpi.min(fit).max(0.05);

    let pw = (base_w * scale).min(avail_w).max(16.0);
    let ph = (base_h * scale).min(avail_h).max(16.0);
    let px = ((vw - pw) * 0.5).clamp(0.0, (vw - pw).max(0.0));
    let py = (margin + (avail_h - ph) * 0.5).clamp(0.0, (vh - ph).max(0.0));
    let panel = [px, py, pw, ph];

    let pad = (12.0 * scale).min(pw * 0.08).min(ph * 0.08);
    let header_h = (34.0 * scale).min(ph * 0.18);
    let held_h = (44.0 * scale).min(ph * 0.18);
    let held_strip = [
        px + pad,
        (py + ph - pad - held_h).max(py + pad),
        (pw - pad * 2.0).max(1.0),
        held_h.max(1.0),
    ];

    let body_y = py + header_h + 4.0 * scale;
    let body_bot = (held_strip[1] - 8.0 * scale).max(body_y + 14.0);
    let body_h = (body_bot - body_y).max(14.0);
    let inner_w = (pw - pad * 2.0).max(16.0);
    let col_gap = (10.0 * scale).min(inner_w * 0.06);
    let left_w = ((inner_w - col_gap) * 0.61).max(8.0);
    let right_x = px + pad + left_w + col_gap;
    let right_w = (inner_w - left_w - col_gap).max(8.0);

    let row_gap = (4.0 * scale).min(body_h * 0.025);
    let row_h = ((body_h - row_gap * 6.0) / 7.0).max(1.0);
    let zone_rows = std::array::from_fn(|i| {
        [
            px + pad,
            body_y + i as f32 * (row_h + row_gap),
            left_w,
            row_h,
        ]
    });

    let vitals_gap = (6.0 * scale).min(body_h * 0.05);
    let vitals_h = (body_h * 0.25).clamp(14.0 * scale, 74.0 * scale).min(body_h * 0.35);
    let pip_avail_h = (body_h - vitals_h - vitals_gap).max(4.0);
    let pip_aspect = 128.0_f32 / 184.0_f32;
    let pip_h = pip_avail_h.min(right_w / pip_aspect).max(4.0);
    let pip_w = (pip_h * pip_aspect).min(right_w).max(4.0);
    let pip_x = right_x + (right_w - pip_w) * 0.5;
    let pip_y = body_y + (pip_avail_h - pip_h) * 0.5;
    let pip = [pip_x, pip_y, pip_w, pip_h];

    // Normalized [u0, v0, uw, vh] boxes matching xray_pip.rs 7-zone 128x184 orthographic projection.
    const NORM_LIMBS: [[f32; 4]; 7] = [
        [0.34, 0.05, 0.32, 0.22], // 0: Head
        [0.33, 0.27, 0.34, 0.19], // 1: Thorax
        [0.33, 0.46, 0.34, 0.14], // 2: Stomach
        [0.14, 0.27, 0.19, 0.33], // 3: LeftArm
        [0.67, 0.27, 0.19, 0.33], // 4: RightArm
        [0.32, 0.60, 0.18, 0.34], // 5: LeftLeg
        [0.50, 0.60, 0.18, 0.34], // 6: RightLeg
    ];
    let pip_zone_rects = std::array::from_fn(|i| {
        let [u0, v0, uw, vh_n] = NORM_LIMBS[i];
        [
            pip_x + u0 * pip_w,
            pip_y + v0 * pip_h,
            (uw * pip_w).max(1.0),
            (vh_n * pip_h).max(1.0),
        ]
    });

    let vitals = [
        right_x,
        (body_y + pip_avail_h + vitals_gap).min(body_bot - 1.0),
        right_w,
        vitals_h.max(1.0),
    ];

    MedInspectLayout {
        scale,
        panel,
        pip,
        zone_rows,
        pip_zone_rects,
        vitals,
        held_strip,
    }
}

/// Target camera-space framing `(pos_m, rot_deg)` for each of the 5 weapon customization rails.
#[must_use]
pub fn customize_slot_target_pose(slot: u8) -> (Vec3, Vec3) {
    match slot {
        0 => (Vec3::new(-0.03, -0.12, -0.46), Vec3::new(-4.0, 40.0, -4.0)),
        1 => (Vec3::new(0.08, -0.09, -0.52), Vec3::new(2.0, 34.0, -5.0)),
        2 => (Vec3::new(0.04, -0.05, -0.49), Vec3::new(10.0, 42.0, -14.0)),
        3 => (Vec3::new(0.05, -0.09, -0.49), Vec3::new(3.0, 52.0, -6.0)),
        4 => (Vec3::new(-0.02, -0.04, -0.46), Vec3::new(9.0, 46.0, -12.0)),
        _ => (Vec3::new(-0.04, -0.10, -0.48), Vec3::new(4.0, 44.0, -7.0)),
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ViewmodelPose {
    /// Camera-space translation in meters (+X right, +Y up, -Z forward).
    pub pos_m: Vec3,
    /// Local Euler angles in degrees `(pitch_x, yaw_y, roll_z)`.
    pub rot_deg: Vec3,
    /// Muzzle flash intensity `[0, 1]` for HDR glow & pixel-atlas quads.
    pub muzzle_flash_01: f32,
    /// Shot sequence index for rotating 2x2 muzzle-flash pixel atlas cells.
    pub flash_variant: u32,
    /// Bolt rearward kick in meters (for visual reciprocating bolt/slide).
    pub bolt_kick_m: f32,
    /// Reload dip `[0, 1]`.
    pub reload_dip_01: f32,
    /// Active reload progress `[0, 1]` (`0` when not reloading).
    pub reload_progress_01: f32,
    /// True during empty reload (triggers bolt-rack hand tracking).
    pub reload_is_empty: bool,
    /// ADS blend `[0, 1]`.
    pub ads_t: f32,
    /// Blend out the clip's global camera motion once the eye reaches the sight.
    pub eye_lock: f32,
    /// Recoil shoulder pushback along `+Z` (meters) for 1P arm compression.
    pub recoil_z_m: f32,
    /// Decoupled hand-lag delta along Z (meters) for heavy shotgun recoil.
    pub hand_lag_z_m: f32,
    /// Decoupled hand-lag pitch delta (degrees) for heavy shotgun recoil.
    pub hand_lag_pitch_deg: f32,
    /// Active cyclic reload repeat index (`0..=31`).
    pub reload_cycle_index: u8,
    /// Active Bedrock `.animation.json` playback state.
    pub anim: WeaponAnimPlayback,
    pub(crate) traversal: super::traversal::Gesture,
    pub(crate) check_elapsed: Option<f32>,
    /// Resolved against the active mesh in the render pass, after clip blending.
    pub(crate) mag_sample: Option<super::mag_inspect::Sample>,
    pub palms: Option<[Vec3; 2]>,
    /// Closest camera-space Z (`< 0` in front of the eye) of the two parkour palm contacts,
    /// used to smoothstep-release 1P hands before the near clip plane instead of snapping.
    pub palm_cam_z: Option<f32>,
    /// Viewmodel-space plane through the actual supporting palm.
    pub left_surface: Option<(Vec3, Vec3)>,
}

/// 1-frame ephemeral tactical laser beam state shared between infantry simulation and VFX pass.
#[derive(Clone, Debug)]
pub struct ActiveLaserBeam {
    pub origin: [f64; 3],
    pub end: [f64; 3],
    pub hit_surface: bool,
    pub is_ir: bool,
    pub ambient_light_01: f32,
    pub max_range_m: f32,
}

/// Synchronizes 1P put-away stow duration with weapon equip speed multiplier so draw/stow cadences match.
#[must_use]
pub(crate) fn weapon_stow_duration_s(equip_speed_mult: f32) -> f32 {
    let mult = if equip_speed_mult.is_finite() {
        equip_speed_mult.max(0.1)
    } else {
        1.0
    };
    (0.19 / mult).clamp(0.08, 0.48)
}

#[derive(Clone, Debug, Default)]
pub struct QaInfantryPreview {
    /// Optional QA preview weapon when testing 1P viewmodel without spawning an item in inventory.
    pub weapon_override: Option<WeaponStateSyncMsg>,
    /// Optional QA preview medical state for testing 7-zone Tarkov HUD.
    pub medical_override: Option<MedicalStateMsg>,
    /// Local post-processing preview. Never sent to the server.
    pub medical_fx: Option<[[f32; 4]; 2]>,
    pub force_ads: Option<bool>,
    pub force_tactical_mode: Option<u8>,
    pub force_stance: Option<PlayerStance>,
    pub force_walk: bool,
    pub force_sprint: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScheduledFoleyCue {
    pub start_s: f32,
    pub relative_path: String,
    pub event: String,
    pub from_profile: bool,
    pub fired: bool,
}

#[derive(Resource, Debug)]
pub struct InfantryControlState {
    pub(crate) using: Option<super::item_use::Use>,
    pub stance: PlayerStance,
    /// Smooth camera eye offset relative to standing `1.62 m` (`0.0` stand, `-0.35` crouch, `-1.20` prone).
    pub smooth_eye_offset_m: f32,
    pub parkour: Option<ActiveParkourAction>,
    pub(crate) last_ground: Option<glam::DVec3>,
    pub(crate) roll: Option<super::roll::Roll>,
    pub(crate) roll_facing: Option<Vec3>,
    pub roll_cooldown_s: f32,
    pub ads_held: bool,
    pub ads_progress_01: f32,
    pub hold_breath_active: bool,
    pub hold_breath_s: f32,
    pub hold_breath_exhaust_s: f32,
    pub mounted: bool,
    pub bipod: sector0_protocol::arsenal::BipodState,
    pub bipod_confirmed: bool,
    pub bipod_reload_queued: bool,
    /// Last live world-space camera origin while mounted on a deployed bipod (keeps aim convergence locked to view).
    /// Current smoothed player look pitch in degrees (drives locomotion weapon look-tilt).
    pub look_pitch_deg: f32,
    pub bipod_eye_world: Option<glam::DVec3>,
    pub obstruction_01: f32,
    pub infantry_nvg_active: bool,
    pub tactical_mode: TacticalMode,
    /// Current frame's ephemeral tactical laser beam (recomputed every frame, never persistent).
    pub active_laser: Option<ActiveLaserBeam>,
    pub shot_seq: u32,
    pub fire_cooldown_s: f32,
    pub dry_fire_latched: bool,
    pub stow_remaining_s: f32,
    pub customize_open: bool,
    pub customize_blend_01: f32,
    pub customize_slot: u8,
    pub customize_pose_pos: Vec3,
    pub customize_pose_pos_vel: Vec3,
    pub customize_pose_rot: Vec3,
    pub customize_pose_rot_vel: Vec3,
    pub customize_orbit_yaw_deg: f32,
    pub customize_orbit_pitch_deg: f32,
    pub customize_cursor_parallax: Vec2,
    pub customize_kick_01: f32,
    pub customize_preview: Option<(u8, String)>,
    pub customize_saved_slot: Option<u8>,
    pub recoil: RecoilSolverState,
    pub(crate) aim_impulse: aim_impulse::Rise,
    pub applied_recoil_pitch_deg: f32,
    pub applied_recoil_yaw_deg: f32,
    pub recoil_look_delta_deg: [f32; 2],
    pub tactical_optimistic_s: f32,
    pub muzzle_flash_s: f32,
    pub muzzle_flash_dur_s: f32,
    pub fov_punch_deg: f32,
    pub shot_zoom_drive: f32,
    pub draw_elapsed_s: f32,
    pub fire_anim_s: f32,
    pub fire_anim_is_last_round: bool,
    pub fire_ready: f32,
    pub sprint_trigger_s: f32,
    pub reload_foley_queue: Vec<ScheduledFoleyCue>,
    pub action_foley_queue: Vec<ScheduledFoleyCue>,
    pub foley_rr_counters: HashMap<(u32, String, String), usize>,
    pub missing_foley_warned: HashSet<String>,
    pub pending_bolt_cycle_delay_s: f32,
    pub bolt_cycle_elapsed_s: Option<f32>,
    pub pending_bolt_casing_eject: bool,
    pub land_anim_s: Option<(bool, f32)>,
    pub reload_elapsed_s: f32,
    pub(crate) reload_playback_rate: f32,
    pub reload_is_empty: bool,
    pub walk_bob_strength: f32,
    pub sprint_blend_01: f32,
    /// Upper body only. Hand actions may interrupt the carry without stopping the legs.
    pub carry_sprint: f32,
    pub strafe_lean_deg: f32,
    pub vertical_lag_m: f32,
    pub stance_grace_s: f32,
    pub was_on_ground: bool,
    /// Seconds elapsed since raw `on_ground` dropped (`0.10 s` coyote hysteresis).
    pub air_coyote_s: f32,
    pub air_blend_01: f32,
    pub vy_mps: f32,
    pub peak_air_fall_mps: f32,
    pub air_time_s: f32,
    pub landing_dip_m: f32,
    pub landing_dip_vel: f32,
    pub cam_pitch_kick_deg: f32,
    pub cam_pitch_kick_vel: f32,
    pub landing_body_comp_01: f32,
    pub landing_body_comp_vel: f32,
    pub landing_sound_cd_s: f32,
    pub landing_pulse_01: f32,
    pub inspect_elapsed_s: Option<f32>,
    pub melee_elapsed_s: Option<f32>,
    pub punch_swing_s: f32,
    pub sway_lag_yaw_deg: f32,
    pub sway_lag_pitch_deg: f32,
    pub sway_lag_roll_deg: f32,
    pub reset_sway: bool,
    pub walk_bob_phase: f32,
    pub breath_phase_s: f32,
    pub respiration_load: f32,
    pub respiration_phase: f32,
    pub breath_settle: f32,
    pub flinch_pitch_deg: f32,
    pub flinch_roll_deg: f32,
    pub flinch_yaw_deg: f32,
    /// Visual ADS sight wobble amplitude (`0.0..=1.0`) driven by `WeaponDispersionModel`.
    pub ads_wobble_01: f32,
    pub sync_accum_s: f32,
    pub(crate) last_synced_lean_nibble: u8,
    pub(crate) last_synced_ads_q: u8,
    pub was_space_pressed: bool,
    pub air_space_released: bool,
    pub(crate) free_hands_takeoff: bool,
    pub active_fov_deg: f32,
    pub viewmodel_pose: ViewmodelPose,
    pub toasts: Vec<DiegeticToast>,
    pub med_inspect_open: bool,
    /// (target kind, network id) persists while waiting for the server.
    pub med_inspect_target: Option<(u8, u32)>,
    pub med_selected_zone: usize,
    pub med_zone_explicit: bool,
    pub med_hovered_zone: Option<usize>,
    pub med_cursor_px: Option<Vec2>,
    pub med_panel_open_t: f32,
    pub syringe_held_id: Option<String>,
    /// Selected syringe injection dose in hundredths of ml (`25 | 50 | 75 | 100`, default `50`).
    pub syringe_dose_units: u8,
    pub grenade_pin_pulled: bool,
    pub grenade_cooking: bool,
    pub grenade_underhand: bool,
    pub grenade_held_id: Option<String>,
    pub grenade_slot: Option<u8>,
    pub grenade_cook_elapsed_s: f32,
    pub grenade_throw_anim_s: f32,
    /// Pending `(grenade_id, underhand)` throw dispatched at the exact release frame (`u >= 0.44`).
    pub grenade_pending_throw: Option<(String, bool)>,
    pub last_weapon_id: String,
    pub last_weapon_slot: Option<u8>,
    /// Full mesh identity committed by the hand animation clock. Network
    /// selection may already point at the next (or a skipped) slot.
    pub(crate) displayed_weapon: Option<WeaponStateSyncMsg>,
    pub dive_fire_lockout_s: f32,
    pub last_reload_state: u8,
    /// Decaying residual reload cant envelope when a reload is interrupted mid-clip (prevents 1-frame jump).
    pub reload_exit_dip_01: f32,
    /// Subtle damped camera reaction (pitch, yaw, roll in degrees) sampled from authored reload `"camera"` tracks.
    pub reload_cam_rot_deg: Vec3,
    /// True while infantry intentionally hides the vanilla center `+` crosshair (not user F1 hide).
    pub crosshair_hidden_by_infantry: bool,
    pub med_aim_sway_mult: f32,
    pub med_eff_pain_01: f32,
    pub med_impaired_arm_flags: u8,
    pub med_limp_mode: u8,
    pub med_pk_suppressed: bool,
    pub med_pain_wince_deg: f32,
    /// Tarkov-style left-shoulder weapon carry toggle (`F`) and per-weapon handoff playback.
    pub left_shoulder: bool,
    pub left_shoulder_t: f32,
    pub shoulder_swap_elapsed_s: Option<f32>,
    pub shoulder_swap_to_left: bool,
    pub shoulder_swap_duration_s: f32,
    /// Signed tactical lean spring state (`-1.0` = left `Q`, `+1.0` = right `E`).
    pub lean_01: f32,
    pub lean_vel: f32,
    /// Wall-clamped effective tactical lean (`-1.0..=+1.0`) for 3P body & C2S protocol sync.
    pub eff_lean_01: f32,
    /// Wall-clamped world-space lateral camera offset from tactical `Q`/`E` lean.
    pub lean_offset_world: [f32; 3],
    /// Camera roll in degrees from tactical `Q`/`E` lean (`±9°`).
    pub lean_roll_deg: f32,
    /// Visual-only vertical eye-shock in degrees from heavy recoil (never alters aim pitch).
    pub camera_shock_pitch_deg: f32,
    /// Smooth FOV zoom delta in degrees while holding breath in ADS (`0.0` -> `-2.5°`).
    pub hold_breath_fov_delta_deg: f32,
    /// Aggregated sway multiplier from active weapon attachments.
    pub attach_sway_mult: f32,
    /// Authoritative/optimistic bolt hold-open state after last round on BHO weapons.
    pub bolt_locked_open: bool,
    pub bolt_lock_optimistic_s: f32,
    /// Linear XY viewmodel turn-drag from `LookLag::linear_offset()` (meters).
    pub sway_lag_linear_m: [f32; 2],
    /// Longitudinal movement start/stop/strafe-reversal viewmodel inertia spring.
    pub move_inertia_z_m: f32,
    pub move_inertia_z_vel: f32,
    pub move_inertia_pitch_deg: f32,
    pub move_inertia_pitch_vel: f32,
    pub prev_horiz_speed_mps: f32,
    pub prev_strafe_input: f32,
    pub was_sprinting: bool,
    /// Springy stock-to-shoulder ADS settle pulse when `ads_progress_01` finishes seating.
    pub ads_settle_01: f32,
    pub ads_settle_vel: f32,
    pub ads_rustle_cd_s: f32,
    /// Two-stage physical wall-obstruction pose & smooth damped blend weights.
    pub obstruction_pose: ObstructionPose,
    pub obstruction_stage2_01: f32,
    pub obstruction_side_tuck_01: f32,
    pub barrel_bump_cd_s: f32,
    /// Remaining class-based sprint-out transition timer (`s`).
    pub sprint_out_remaining_s: f32,
    /// 60 ms crisp micro-jerk timer on empty trigger pull.
    pub dry_fire_anim_s: Option<f32>,
    /// Smoothly damped fire-selector lever blend (`0.0` = semi, `1.0` = auto).
    pub fire_selector_t: f32,
    pub fire_selector_target: f32,
    pub fire_selector_optimistic_s: f32,
    pub fire_selector_roll_deg: f32,
    pub fire_selector_roll_vel: f32,
    /// Procedural receiver tilt timer for mag-check (`J`, ~`0.90 s`).
    pub mag_check_elapsed_s: Option<f32>,
    pub(crate) hand_return: Option<HandReturn>,
    /// Cooldown preventing spam of `weapon/rest_touch.ogg` on cover edge jitter.
    pub mount_sound_cd_s: f32,
    /// Cooldown between hot-barrel cooling ticks / rain sizzle during firing pauses.
    pub hot_barrel_tick_cd_s: f32,
    /// Local delayed dry 1P cues (e.g. `25–40 ms` delayed bolt clack & bolt lock).
    pub delayed_cues: Vec<(f32, crate::audio::InterfaceCue)>,
    /// Local delayed `PlaySoundRequest` clips (e.g. post-stow draw foley).
    pub delayed_sound_requests: Vec<(f32, String)>,
    pub qa: QaInfantryPreview,
}

impl Default for InfantryControlState {
    fn default() -> Self {
        Self {
            using: None,
            stance: PlayerStance::Standing,
            smooth_eye_offset_m: 0.0,
            parkour: None,
            last_ground: None,
            roll: None,
            roll_facing: None,
            roll_cooldown_s: 0.0,
            ads_held: false,
            ads_progress_01: 0.0,
            hold_breath_active: false,
            hold_breath_s: 0.0,
            hold_breath_exhaust_s: 0.0,
            mounted: false,
            bipod: Default::default(),
            bipod_confirmed: false,
            bipod_reload_queued: false,
            look_pitch_deg: 0.0,
            bipod_eye_world: None,
            obstruction_01: 0.0,
            infantry_nvg_active: false,
            tactical_mode: TacticalMode::Off,
            active_laser: None,
            shot_seq: 0,
            fire_cooldown_s: 0.0,
            dry_fire_latched: false,
            stow_remaining_s: 0.0,
            customize_open: false,
            customize_blend_01: 0.0,
            customize_slot: 0,
            customize_pose_pos: Vec3::ZERO,
            customize_pose_pos_vel: Vec3::ZERO,
            customize_pose_rot: Vec3::ZERO,
            customize_pose_rot_vel: Vec3::ZERO,
            customize_orbit_yaw_deg: 0.0,
            customize_orbit_pitch_deg: 0.0,
            customize_cursor_parallax: Vec2::ZERO,
            customize_kick_01: 0.0,
            customize_preview: None,
            customize_saved_slot: None,
            recoil: RecoilSolverState::default(),
            aim_impulse: Default::default(),
            applied_recoil_pitch_deg: 0.0,
            applied_recoil_yaw_deg: 0.0,
            recoil_look_delta_deg: [0.0, 0.0],
            tactical_optimistic_s: 0.0,
            muzzle_flash_s: 0.0,
            muzzle_flash_dur_s: 0.112,
            fov_punch_deg: 0.0,
            shot_zoom_drive: 0.,
            draw_elapsed_s: 1.0,
            fire_anim_s: 5.0,
            fire_anim_is_last_round: false,
            fire_ready: 0.,
            sprint_trigger_s: 0.,
            reload_foley_queue: Vec::new(),
            action_foley_queue: Vec::new(),
            foley_rr_counters: HashMap::new(),
            missing_foley_warned: HashSet::new(),
            pending_bolt_cycle_delay_s: 0.0,
            bolt_cycle_elapsed_s: None,
            pending_bolt_casing_eject: false,
            land_anim_s: None,
            reload_elapsed_s: 0.0,
            reload_playback_rate: 1.0,
            reload_is_empty: false,
            walk_bob_strength: 0.0,
            sprint_blend_01: 0.0,
            carry_sprint: 0.0,
            strafe_lean_deg: 0.0,
            vertical_lag_m: 0.0,
            stance_grace_s: 0.0,
            was_on_ground: true,
            air_coyote_s: 0.0,
            air_blend_01: 0.0,
            vy_mps: 0.0,
            peak_air_fall_mps: 0.0,
            air_time_s: 0.0,
            landing_dip_m: 0.0,
            landing_dip_vel: 0.0,
            cam_pitch_kick_deg: 0.0,
            cam_pitch_kick_vel: 0.0,
            landing_body_comp_01: 0.0,
            landing_body_comp_vel: 0.0,
            landing_sound_cd_s: 0.0,
            landing_pulse_01: 0.0,
            inspect_elapsed_s: None,
            melee_elapsed_s: None,
            punch_swing_s: 0.0,
            sway_lag_yaw_deg: 0.0,
            sway_lag_pitch_deg: 0.0,
            sway_lag_roll_deg: 0.,
            reset_sway: false,
            walk_bob_phase: 0.0,
            breath_phase_s: 0.0,
            respiration_load: 0.,
            respiration_phase: 0.,
            breath_settle: 0.,
            flinch_pitch_deg: 0.0,
            flinch_roll_deg: 0.0,
            flinch_yaw_deg: 0.0,
            ads_wobble_01: 0.0,
            sync_accum_s: 0.0,
            last_synced_lean_nibble: 0,
            last_synced_ads_q: 0,
            was_space_pressed: false,
            air_space_released: false,
            free_hands_takeoff: false,
            active_fov_deg: 70.0,
            viewmodel_pose: ViewmodelPose::default(),
            toasts: Vec::new(),
            med_inspect_open: false,
            med_inspect_target: None,
            med_selected_zone: 1,
            med_zone_explicit: false,
            med_hovered_zone: None,
            med_cursor_px: None,
            med_panel_open_t: 0.0,
            syringe_held_id: None,
            syringe_dose_units: 50,
            grenade_pin_pulled: false,
            grenade_cooking: false,
            grenade_underhand: false,
            grenade_held_id: None,
            grenade_slot: None,
            grenade_cook_elapsed_s: 0.0,
            grenade_throw_anim_s: 0.0,
            grenade_pending_throw: None,
            last_weapon_id: String::new(),
            last_weapon_slot: None,
            displayed_weapon: None,
            dive_fire_lockout_s: 0.0,
            last_reload_state: 0,
            reload_exit_dip_01: 0.0,
            reload_cam_rot_deg: Vec3::ZERO,
            crosshair_hidden_by_infantry: false,
            med_aim_sway_mult: 1.0,
            med_eff_pain_01: 0.0,
            med_impaired_arm_flags: 0,
            med_limp_mode: 0,
            med_pk_suppressed: false,
            med_pain_wince_deg: 0.0,
            left_shoulder: false,
            left_shoulder_t: 0.0,
            shoulder_swap_elapsed_s: None,
            shoulder_swap_to_left: false,
            shoulder_swap_duration_s: 0.56,
            lean_01: 0.0,
            lean_vel: 0.0,
            eff_lean_01: 0.0,
            lean_offset_world: [0.0; 3],
            lean_roll_deg: 0.0,
            camera_shock_pitch_deg: 0.0,
            hold_breath_fov_delta_deg: 0.0,
            attach_sway_mult: 1.0,
            bolt_locked_open: false,
            bolt_lock_optimistic_s: 0.0,
            sway_lag_linear_m: [0.0, 0.0],
            move_inertia_z_m: 0.0,
            move_inertia_z_vel: 0.0,
            move_inertia_pitch_deg: 0.0,
            move_inertia_pitch_vel: 0.0,
            prev_horiz_speed_mps: 0.0,
            prev_strafe_input: 0.0,
            was_sprinting: false,
            ads_settle_01: 0.0,
            ads_settle_vel: 0.0,
            ads_rustle_cd_s: 0.0,
            obstruction_pose: ObstructionPose::Clear,
            obstruction_stage2_01: 0.0,
            obstruction_side_tuck_01: 0.0,
            barrel_bump_cd_s: 0.0,
            sprint_out_remaining_s: 0.0,
            dry_fire_anim_s: None,
            fire_selector_t: 1.0,
            fire_selector_target: 1.0,
            fire_selector_optimistic_s: 0.0,
            fire_selector_roll_deg: 0.0,
            fire_selector_roll_vel: 0.0,
            mag_check_elapsed_s: None,
            hand_return: None,
            mount_sound_cd_s: 0.0,
            hot_barrel_tick_cd_s: 0.0,
            delayed_cues: Vec::new(),
            delayed_sound_requests: Vec::new(),
            qa: QaInfantryPreview::default(),
        }
    }
}

/// Short visual follow-through after an interrupted gesture. Never carries
/// input, ammo or cooldowns into the next item.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HandReturn {
    pub from: ReturnPose,
    pub age: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum ReturnPose {
    Check(f32),
    Inspect(f32),
    Reload { phase: f32, empty: bool, stage: u8 },
}

impl HandReturn {
    pub(crate) fn weight(self) -> f32 {
        1. - super::traversal::smooth(self.age / 0.145)
    }
}

impl InfantryControlState {
    pub(crate) fn release_gesture(&mut self) {
        let pose = self
            .mag_check_elapsed_s
            .take()
            .map(ReturnPose::Check)
            .or_else(|| self.inspect_elapsed_s.take().map(ReturnPose::Inspect));
        if let Some(from) = pose {
            self.hand_return = Some(HandReturn { from, age: 0. });
        }
    }

    pub(crate) fn check_pose_time(&self) -> Option<f32> {
        self.mag_check_elapsed_s.or_else(|| {
            let release = self.hand_return?;
            let ReturnPose::Check(t) = release.from else {
                return None;
            };
            Some(super::mag_inspect::travel(Some(t)) * release.weight())
        })
    }

    pub(crate) fn preview_speed(&self) -> Option<f32> {
        if self.qa.force_sprint {
            Some(5.6)
        } else if self.qa.force_walk {
            Some(if self.stance == PlayerStance::Prone {
                2.4
            } else {
                4.3
            })
        } else {
            None
        }
    }

    /// Class-based sprint-out carry blend driven by `sprint_out_duration_s(class)` so pistols
    /// snap out faster and heavy rifles/snipers settle out with tangible weight instead of a 20 ms snap.
    pub(super) fn blend_carry_for_class(
        &mut self,
        action: bool,
        dt: f32,
        transition_mult: f32,
        class: WeaponClass,
    ) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let carry = if action { 0.0 } else { self.sprint_blend_01 };
        let scale = if transition_mult.is_finite() {
            transition_mult.clamp(0.4, 2.5)
        } else {
            1.0
        };
        let dur = (sprint_out_duration_s(class) / scale).clamp(0.10, 0.75);
        // Reaching ~95% settle (`e^-3`) over `dur` on exit; slightly brisker on active fire/ADS interrupt.
        let rate = if carry < self.carry_sprint {
            if action { 3.8 / dur } else { 3.0 / dur }
        } else {
            2.6 / dur
        };
        self.carry_sprint = (self.carry_sprint
            + (carry - self.carry_sprint) * (1.0 - (-rate * dt).exp()))
        .clamp(0.0, 1.0);
    }

    /// Steps two-stage physical wall obstruction (`Retracted -> HighReady / SideTuck`) with
    /// `dt`-independent damping. Returns `true` when first bumping into a wall threshold.
    pub fn step_obstruction(
        &mut self,
        target_obstruction_01: f32,
        up_clearance_m: f32,
        is_compact: bool,
        dt: f32,
    ) -> bool {
        if !dt.is_finite() || dt <= 0.0 {
            return false;
        }
        let target = if target_obstruction_01.is_finite() {
            target_obstruction_01.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.barrel_bump_cd_s = (self.barrel_bump_cd_s - dt).max(0.0);
        self.obstruction_01 = (self.obstruction_01
            + (target - self.obstruction_01) * (1.0 - (-16.0 * dt).exp()))
        .clamp(0.0, 1.0);
        let eff_up = if is_compact {
            0.0
        } else if up_clearance_m.is_finite() {
            up_clearance_m.max(0.0)
        } else {
            1.0
        };
        let prev_pose = self.obstruction_pose;
        let next_pose = classify_obstruction(self.obstruction_01, eff_up);
        self.obstruction_pose = next_pose;
        let bumped = prev_pose == ObstructionPose::Clear
            && next_pose != ObstructionPose::Clear
            && self.barrel_bump_cd_s <= 0.0;
        if bumped {
            self.barrel_bump_cd_s = 0.45;
        }
        let stage2_target = if matches!(
            next_pose,
            ObstructionPose::HighReady | ObstructionPose::SideTuck
        ) {
            1.0
        } else {
            0.0
        };
        let side_tuck_target = if next_pose == ObstructionPose::SideTuck {
            1.0
        } else {
            0.0
        };
        self.obstruction_stage2_01 = (self.obstruction_stage2_01
            + (stage2_target - self.obstruction_stage2_01) * (1.0 - (-8.5 * dt).exp()))
        .clamp(0.0, 1.0);
        self.obstruction_side_tuck_01 = (self.obstruction_side_tuck_01
            + (side_tuck_target - self.obstruction_side_tuck_01) * (1.0 - (-14.0 * dt).exp()))
        .clamp(0.0, 1.0);
        bumped
    }

    /// Substepped damped spring for smooth tactical `Q`/`E` lean (`-1.0` left .. `+1.0` right).
    pub fn step_lean_spring(&mut self, target_lean: f32, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let target = if target_lean.is_finite() {
            target_lean.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let mut rem = dt.min(0.1);
        let omega = 15.5_f32;
        let zeta = 0.78_f32;
        while rem > 0.0 {
            let sub = rem.min(0.01);
            let acc = -(omega * omega) * (self.lean_01 - target) - 2.0 * zeta * omega * self.lean_vel;
            self.lean_vel += acc * sub;
            self.lean_01 = (self.lean_01 + self.lean_vel * sub).clamp(-1.05, 1.05);
            if !self.lean_01.is_finite() || !self.lean_vel.is_finite() {
                self.lean_01 = 0.0;
                self.lean_vel = 0.0;
                break;
            }
            rem -= sub;
        }
        self.lean_01 = self.lean_01.clamp(-1.0, 1.0);
        if target == 0.0 && self.lean_01.abs() < 1e-4 && self.lean_vel.abs() < 1e-3 {
            self.lean_01 = 0.0;
            self.lean_vel = 0.0;
        }
    }

    pub fn queue_delayed_cue(&mut self, delay_s: f32, cue: crate::audio::InterfaceCue) {
        if !delay_s.is_finite() {
            return;
        }
        if self.delayed_cues.len() >= 32 {
            self.delayed_cues.remove(0);
        }
        self.delayed_cues.push((delay_s.max(0.0), cue));
    }

    pub fn queue_delayed_sound(&mut self, delay_s: f32, relative_path: impl Into<String>) {
        if !delay_s.is_finite() {
            return;
        }
        if self.delayed_sound_requests.len() >= 32 {
            self.delayed_sound_requests.remove(0);
        }
        self.delayed_sound_requests
            .push((delay_s.max(0.0), relative_path.into()));
    }

    #[cfg(test)]
    pub(super) fn blend_carry(&mut self, action: bool, dt: f32) {
        let carry = if action { 0. } else { self.sprint_blend_01 };
        let rate = if action { 46. } else { 10. };
        self.carry_sprint += (carry - self.carry_sprint) * (1. - (-rate * dt).exp());
    }

    /// Schedules all `sound_effects` cues for `clip_name`, computing exact start offsets from
    /// `weapon_foley_bank.json` (`baseline_peak_ms - variant.peak_window_ms`) and round-robin
    /// selecting takes separately per `(character_id, weapon_id, event)`.
    pub(crate) fn schedule_clip_foley(
        &mut self,
        character_id: u32,
        weapon_id: &str,
        clip_name: &str,
        catalog: &ClientWeaponCatalog,
        target_reload: bool,
    ) -> bool {
        let cues = catalog.clip_cues(weapon_id, clip_name);
        let queue = if target_reload {
            &mut self.reload_foley_queue
        } else {
            &mut self.action_foley_queue
        };
        queue.clear();
        if cues.is_empty() {
            return false;
        }
        let pistol = catalog.is_pistol(weapon_id);
        let bolt_action = catalog.is_bolt_action(weapon_id);
        let is_awm = weapon_id.contains("awm");
        let is_svds = weapon_id.contains("svd");
        let mut scheduled_any = false;
        for (cue_t, event) in cues {
            if !cue_t.is_finite() {
                continue;
            }
            if let Some(bank) = catalog.foley_event_bank(weapon_id, event) {
                let key = (character_id, weapon_id.to_owned(), event.clone());
                let counter = self.foley_rr_counters.entry(key).or_insert(0);
                let idx = *counter % bank.variants.len();
                *counter = counter.wrapping_add(1);
                let variant = &bank.variants[idx];
                let delta_s = (bank.baseline_peak_ms - variant.peak_window_ms) * 0.001;
                let start_s = (*cue_t + delta_s).max(0.0);
                queue.push(ScheduledFoleyCue {
                    start_s,
                    relative_path: variant.file.clone(),
                    event: event.clone(),
                    from_profile: true,
                    fired: false,
                });
                scheduled_any = true;
                continue;
            }
            let fallback = match event.as_str() {
                "mag_release" | "reload_end" | "reload_cancel" => Some("weapon/selector_click.ogg"),
                "reload_start" => Some("weapon/tarkov_m4_draw.ogg"),
                "shell_in" | "shell_insert" => Some("weapon/mag_load_click.ogg"),
                "shell_drop" | "shell_eject" => Some("weapon/casing_556_bounce_1.ogg"),
                "pump_back" => Some("weapon/awm_bolt_back.ogg"),
                "pump_forward" | "pump_close" => Some("weapon/awm_bolt_close.ogg"),
                "mag_out" if pistol => Some("weapon/pistol_mag_out.ogg"),
                "mag_out" if is_awm => Some("weapon/awm_mag_out.ogg"),
                "mag_out" if is_svds => Some("weapon/svds_mag_out.ogg"),
                "mag_out" => Some("weapon/mag_out.ogg"),
                "mag_in" if pistol => Some("weapon/pistol_mag_in.ogg"),
                "mag_in" if is_awm => Some("weapon/awm_mag_in.ogg"),
                "mag_in" if is_svds => Some("weapon/svds_mag_in.ogg"),
                "mag_in" => Some("weapon/mag_in.ogg"),
                "mag_slap" if pistol => Some("weapon/pistol_mag_slap.ogg"),
                "mag_slap" if is_awm => Some("weapon/awm_mag_slap.ogg"),
                "mag_slap" => Some("weapon/mag_load_click.ogg"),
                "bolt_release" => Some("weapon/m4_bolt_release.ogg"),
                "bolt_back" if pistol => Some("weapon/pistol_slide_pull.ogg"),
                "bolt_forward" | "bolt_close" if pistol => Some("weapon/pistol_slide_release.ogg"),
                "bolt_back" if bolt_action => Some("weapon/awm_bolt_back.ogg"),
                "bolt_forward" | "bolt_close" if bolt_action => Some("weapon/awm_bolt_close.ogg"),
                "bolt_back" if is_svds => Some("weapon/svds_charge.ogg"),
                "bolt_back" => Some("weapon/ak_bolt_rack.ogg"),
                "bolt_forward" | "bolt_close" => Some("weapon/bolt_clack.ogg"),
                _ => None,
            };
            if let Some(path) = fallback {
                queue.push(ScheduledFoleyCue {
                    start_s: (*cue_t).max(0.0),
                    relative_path: path.to_owned(),
                    event: event.clone(),
                    from_profile: false,
                    fired: false,
                });
                scheduled_any = true;
            }
        }
        queue.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
        scheduled_any
    }

    /// Collects due scheduled foley clip paths at `clip_time_s`, marking them fired once.
    /// Missing files on disk log a single warning and are skipped (no synthesized fallback).
    pub(crate) fn collect_due_foley(
        &mut self,
        clip_time_s: f32,
        target_reload: bool,
        sounds_root: &std::path::Path,
        check_disk: bool,
    ) -> Vec<String> {
        let mut due = Vec::new();
        let queue = if target_reload {
            &mut self.reload_foley_queue
        } else {
            &mut self.action_foley_queue
        };
        for cue in queue.iter_mut() {
            if cue.fired || clip_time_s < cue.start_s {
                continue;
            }
            cue.fired = true;
            if check_disk && !sounds_root.join(&cue.relative_path).is_file() {
                if self.missing_foley_warned.insert(cue.relative_path.clone()) {
                    tracing::warn!(
                        path = %cue.relative_path,
                        event = %cue.event,
                        "missing weapon foley audio asset; skipping event"
                    );
                }
                continue;
            }
            due.push(cue.relative_path.clone());
        }
        due
    }

    pub fn trigger_customize_kick(&mut self) {
        self.customize_kick_01 = 1.0;
    }

    /// Advances the 2nd-order spring (`omega = 13.0, zeta = 0.88`) for live 3D weapon
    /// customization framing, subtle cursor parallax (`±2.5 deg`), RMB-drag inspection orbit
    /// (`±22 deg` yaw / `±14 deg` pitch with smooth return), and tactile equip recoil kick.
    pub fn step_customize_inspection(
        &mut self,
        dt: f32,
        active: bool,
        cursor_ndc: Option<Vec2>,
        rmb_held: bool,
        mouse_delta_px: Vec2,
    ) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let target_blend = if active { 1.0 } else { 0.0 };
        let blend_alpha = 1.0 - (-dt * 10.0).exp();
        let next_blend = self.customize_blend_01 + (target_blend - self.customize_blend_01) * blend_alpha;
        self.customize_blend_01 = if next_blend.is_finite() {
            if !active && next_blend < 1e-4 {
                0.0
            } else {
                next_blend.clamp(0.0, 1.0)
            }
        } else {
            0.0
        };

        if self.customize_blend_01 <= 1e-4 && !active {
            self.customize_pose_pos = Vec3::ZERO;
            self.customize_pose_pos_vel = Vec3::ZERO;
            self.customize_pose_rot = Vec3::ZERO;
            self.customize_pose_rot_vel = Vec3::ZERO;
            self.customize_orbit_yaw_deg = 0.0;
            self.customize_orbit_pitch_deg = 0.0;
            self.customize_cursor_parallax = Vec2::ZERO;
            self.customize_kick_01 = 0.0;
            self.customize_preview = None;
            return;
        }

        let (target_pos, target_rot) = customize_slot_target_pose(self.customize_slot);
        if self.customize_pose_pos == Vec3::ZERO && self.customize_pose_rot == Vec3::ZERO {
            self.customize_pose_pos = target_pos;
            self.customize_pose_rot = target_rot;
            self.customize_pose_pos_vel = Vec3::ZERO;
            self.customize_pose_rot_vel = Vec3::ZERO;
        } else {
            const OMEGA: f32 = 13.0;
            const ZETA: f32 = 0.88;
            let k = OMEGA * OMEGA;
            let c = 2.0 * ZETA * OMEGA;
            let mut rem = dt.min(0.1);
            while rem > 0.0 {
                let sub = rem.min(0.01);
                let acc_p =
                    -k * (self.customize_pose_pos - target_pos) - c * self.customize_pose_pos_vel;
                self.customize_pose_pos_vel += acc_p * sub;
                self.customize_pose_pos += self.customize_pose_pos_vel * sub;

                let acc_r =
                    -k * (self.customize_pose_rot - target_rot) - c * self.customize_pose_rot_vel;
                self.customize_pose_rot_vel += acc_r * sub;
                self.customize_pose_rot += self.customize_pose_rot_vel * sub;

                if !self.customize_pose_pos.is_finite()
                    || !self.customize_pose_pos_vel.is_finite()
                    || !self.customize_pose_rot.is_finite()
                    || !self.customize_pose_rot_vel.is_finite()
                {
                    self.customize_pose_pos = target_pos;
                    self.customize_pose_pos_vel = Vec3::ZERO;
                    self.customize_pose_rot = target_rot;
                    self.customize_pose_rot_vel = Vec3::ZERO;
                    break;
                }
                rem -= sub;
            }
        }

        let target_parallax = if active {
            cursor_ndc.map_or(Vec2::ZERO, |ndc| {
                let x = if ndc.x.is_finite() {
                    ndc.x.clamp(-1.0, 1.0) * 2.5
                } else {
                    0.0
                };
                let y = if ndc.y.is_finite() {
                    -ndc.y.clamp(-1.0, 1.0) * 2.5
                } else {
                    0.0
                };
                Vec2::new(x, y)
            })
        } else {
            Vec2::ZERO
        };
        let par_alpha = 1.0 - (-10.0 * dt).exp();
        self.customize_cursor_parallax = self
            .customize_cursor_parallax
            .lerp(target_parallax, par_alpha)
            .clamp(Vec2::splat(-2.5), Vec2::splat(2.5));
        if !self.customize_cursor_parallax.is_finite() {
            self.customize_cursor_parallax = Vec2::ZERO;
        }

        if active && rmb_held {
            let dx = if mouse_delta_px.x.is_finite() {
                mouse_delta_px.x
            } else {
                0.0
            };
            let dy = if mouse_delta_px.y.is_finite() {
                mouse_delta_px.y
            } else {
                0.0
            };
            self.customize_orbit_yaw_deg =
                (self.customize_orbit_yaw_deg + dx * 0.16).clamp(-22.0, 22.0);
            self.customize_orbit_pitch_deg =
                (self.customize_orbit_pitch_deg + dy * 0.12).clamp(-14.0, 14.0);
        } else {
            let decay = (-9.0 * dt).exp();
            self.customize_orbit_yaw_deg *= decay;
            self.customize_orbit_pitch_deg *= decay;
            if !self.customize_orbit_yaw_deg.is_finite()
                || self.customize_orbit_yaw_deg.abs() < 1e-3
            {
                self.customize_orbit_yaw_deg = 0.0;
            }
            if !self.customize_orbit_pitch_deg.is_finite()
                || self.customize_orbit_pitch_deg.abs() < 1e-3
            {
                self.customize_orbit_pitch_deg = 0.0;
            }
        }

        if self.customize_kick_01.is_finite() && self.customize_kick_01 > 0.0 {
            self.customize_kick_01 =
                (self.customize_kick_01 * (-11.0 * dt).exp() - dt * 0.35).max(0.0);
            if self.customize_kick_01 < 1e-4 {
                self.customize_kick_01 = 0.0;
            }
        } else {
            self.customize_kick_01 = 0.0;
        }
    }

    pub fn push_toast(
        &mut self,
        text: impl Into<String>,
        color: [f32; 4],
        kind: ToastKind,
        icon: ToastIcon,
    ) {
        let text = text.into();
        if text.is_empty() {
            return;
        }
        const DURATION_S: f32 = 2.4;
        if let Some(pos) = self.toasts.iter().position(|t| t.text == text) {
            let mut existing = self.toasts.remove(pos);
            existing.color = color;
            existing.kind = kind;
            existing.icon = icon;
            existing.repeat_count = existing.repeat_count.saturating_add(1);
            existing.remaining_s = existing.duration_s.max(DURATION_S);
            existing.pulse_t = 1.0;
            self.toasts.push(existing);
            return;
        }
        self.toasts.push(DiegeticToast {
            text,
            color,
            kind,
            icon,
            remaining_s: DURATION_S,
            duration_s: DURATION_S,
            age_s: 0.0,
            repeat_count: 1,
            pulse_t: 0.0,
        });
        while self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
    }

    pub fn show_toast(&mut self, text: impl Into<String>, color: [f32; 4]) {
        let text = text.into();
        let upper = text.to_uppercase();
        let kind = if color[0] >= 0.90 && color[1] <= 0.45 && color[2] <= 0.35 {
            ToastKind::Danger
        } else if color[0] >= 0.88 && color[1] >= 0.65 && color[2] <= 0.50 {
            ToastKind::Warning
        } else if upper.contains("РЕЖИМ")
            || upper.contains("ПНВ")
            || upper.contains("ЛАЗЕР")
            || upper.contains("ФОНАРЬ")
            || upper.contains("ТАКТ")
            || upper.contains("ПОДСВЕТ")
            || upper.contains("NVG")
            || upper.contains("MODE")
        {
            ToastKind::Mode
        } else {
            ToastKind::Info
        };
        let icon = if upper.contains("ПНВ") || upper.contains("NVG") {
            ToastIcon::Nvg
        } else if upper.contains("РЕЖИМ") || upper.contains("MODE") {
            ToastIcon::FireMode
        } else if upper.contains("УПОР") || upper.contains("СОШК") {
            ToastIcon::Bipod
        } else if upper.contains("РАЦ") || upper.contains("РЭБ") || upper.contains("ЧАСТОТ") {
            ToastIcon::Radio
        } else if upper.contains("МАГАЗИН")
            || upper.contains("ПАТРОН")
            || upper.contains("ПАЧК")
            || upper.contains("ПУСТ")
            || upper.contains("ПОЛОН")
            || upper.contains("ПОЛОВИН")
            || upper.contains("КАЛИБР")
            || upper.contains("ЩЕЛЧ")
            || upper.contains("ПЕРЕЗАР")
        {
            ToastIcon::Ammo
        } else if upper.contains("МЕД")
            || upper.contains("ЛЕЧ")
            || upper.contains("ЗОН")
            || upper.contains("ЦЕЛЬ")
            || upper.contains("ЦЕЛИ")
            || upper.contains("ВОЗРОЖД")
        {
            ToastIcon::Medical
        } else if matches!(kind, ToastKind::Warning | ToastKind::Danger) {
            ToastIcon::Warning
        } else {
            ToastIcon::None
        };
        self.push_toast(text, color, kind, icon);
    }

    pub fn stance_eye_offset_target_m(&self) -> f32 {
        match self.stance {
            PlayerStance::Standing => 0.0,
            PlayerStance::Crouching => -0.35,
            PlayerStance::Prone => -1.20,
        }
    }

    pub fn stance_as_str(&self) -> &'static str {
        match self.stance {
            PlayerStance::Standing => "stand",
            PlayerStance::Crouching => "crouch",
            PlayerStance::Prone => "prone",
        }
    }

    pub fn trigger_recoil_kick(
        &mut self,
        weapon_id: &str,
        catalog: &ClientWeaponCatalog,
        med_recoil_mult: f32,
    ) {
        self.trigger_recoil_kick_ex(weapon_id, catalog, med_recoil_mult, false);
    }

    pub fn trigger_recoil_kick_ex(
        &mut self,
        weapon_id: &str,
        catalog: &ClientWeaponCatalog,
        med_recoil_mult: f32,
        suppressed: bool,
    ) {
        let stats = EffectiveWeaponStats {
            barrel_len_m: catalog
                .weapon_def(weapon_id)
                .map_or(0.80, |w| w.base_barrel_len_m),
            ergo: catalog.weapon_def(weapon_id).map_or(50.0, |w| w.base_ergo),
            recoil_v_mult: 1.0,
            recoil_h_mult: 1.0,
            vel_mult: 1.0,
            ads_time_mult: 1.0,
            sway_mult: 1.0,
            hipfire_spread_mult: 1.0,
            heat_mult: 1.0,
            reload_time_mult: 1.0,
            flash_mult: if suppressed { 0.1 } else { 1.0 },
            suppressed,
        };
        self.trigger_recoil_kick_with_stats(weapon_id, catalog, med_recoil_mult, &stats);
    }

    /// Triggers a shot recoil kick using real aggregated attachment stats from `ClientWeaponCatalog`.
    pub fn trigger_recoil_kick_with_stats(
        &mut self,
        weapon_id: &str,
        catalog: &ClientWeaponCatalog,
        med_recoil_mult: f32,
        stats: &EffectiveWeaponStats,
    ) {
        let med = WeaponHandlingModifiers {
            recoil_mult: med_recoil_mult.clamp(0.5, 4.0),
            ..WeaponHandlingModifiers::default()
        };
        let rng = ((self.shot_seq.wrapping_mul(2654435761) >> 24) as f32 / 127.5) - 1.0;
        let av = if stats.recoil_v_mult.is_finite() {
            stats.recoil_v_mult.clamp(0.25, 2.5)
        } else {
            1.0
        };
        let ah = if stats.recoil_h_mult.is_finite() {
            stats.recoil_h_mult.clamp(0.25, 2.5)
        } else {
            1.0
        };
        if let Some(def) = catalog.weapon_def(weapon_id) {
            let before = Vec2::new(self.recoil.camera_pitch_deg, self.recoil.camera_yaw_deg);
            let shot = |state: &mut RecoilSolverState, weapon: &sector0_weapons::WeaponDef| {
                state.on_shot(weapon, av, ah, self.stance, self.mounted, &med, rng)
            };
            let imp = if let Some(profile) = studio_impulse(catalog, def) {
                // The shaped solver adds lateral model torque to camera yaw.
                // Preserve the actual aim kick, including attachment and stance modifiers.
                let mut aim = self.recoil;
                let ordinary = shot(&mut aim, def);
                let mut visual = def.clone();
                visual.visual_recoil = Some(profile);
                shot(&mut self.recoil, &visual);
                ordinary
            } else {
                shot(&mut self.recoil, def)
            };
            if catalog
                .imported_motion
                .get(weapon_id)
                .is_some_and(|m| m.studio())
            {
                let kick = Vec2::new(imp.pitch_kick_deg, imp.yaw_kick_deg);
                let horizontal = ah * med.recoil_mult * self.stance.recoil_mult();
                self.aim_impulse
                    .push(def, self.recoil.burst_count, self.mounted, kick, horizontal);
                // Keep the solver's finite recovery budget. The climb itself
                // is applied over the next frames, after this bullet left.
                self.recoil.camera_pitch_deg = before.x;
                self.recoil.camera_yaw_deg = before.y;
            }
            self.shot_zoom_drive = (self.shot_zoom_drive + imp.fov_punch_deg.clamp(0.4, 2.2)).min(3.);
        } else {
            self.recoil.spring_z_m = (self.recoil.spring_z_m + 0.048 * av).min(0.11);
            self.recoil.spring_pitch_deg += 2.2 * av;
            self.shot_zoom_drive = (self.shot_zoom_drive + 1.2).min(3.);
        }
        self.camera_shock_pitch_deg = if self.recoil.camera_shock_pitch_deg.is_finite() {
            self.recoil.camera_shock_pitch_deg.clamp(-6.0, 6.0)
        } else {
            0.0
        };
        let flash_dur = if stats.suppressed { 0.052 } else { 0.112 };
        self.muzzle_flash_dur_s = flash_dur;
        self.muzzle_flash_s = flash_dur;
        self.fire_anim_s = 0.0;
    }
}

/// Older definitions deliver the whole spring displacement on the trigger frame.
/// Use the same continuous solver as the newer studio clips for these six rigs.
fn studio_impulse(
    catalog: &ClientWeaponCatalog,
    def: &sector0_weapons::WeaponDef,
) -> Option<sector0_weapons::VisualRecoilProfile> {
    if def.visual_recoil.is_some() || !catalog.imported_motion.get(&def.id)?.studio() {
        return None;
    }
    // Seconds to crest / recover / settle, then unscaled rear travel, lift and cant.
    // The solver applies recoil_profile_scale, posture and attachments exactly once.
    let (peak, recovery, residual, travel, pitch, roll, hand_lag) = match def.id.as_str() {
        "ak12_2023" => (0.056, 0.132, 0.056, 0.046, 3.85, 2.05, 0.012),
        "m4a1_block2" => (0.036, 0.105, 0.048, 0.046, 4.20, 1.90, 0.010),
        "svds" => (0.054, 0.230, 0.095, 0.068, 6.20, 2.35, 0.024),
        "awm_338" => (0.068, 0.310, 0.125, 0.082, 7.60, 2.40, 0.034),
        "glock17" => (0.032, 0.118, 0.042, 0.038, 7.80, 3.10, 0.0),
        "deagle_50" => (0.058, 0.235, 0.090, 0.046, 8.60, 2.75, 0.014),
        _ => return None,
    };
    Some(sector0_weapons::VisualRecoilProfile {
        peak_time_s: peak,
        main_return_s: recovery,
        residual_settle_s: residual,
        model_kick_z_m: travel,
        model_kick_pitch_deg: pitch,
        model_kick_yaw_deg: 1.75,
        model_kick_roll_deg: roll,
        asymmetry_bias: 0.24,
        camera_pitch_mult: if def.weapon_class == WeaponClass::Sniper {
            1.10
        } else {
            1.0
        },
        camera_recovery_fraction: if def.weapon_class == WeaponClass::Sniper {
            0.50
        } else {
            sector0_weapons::CAMERA_RECOVERY_FRACTION
        },
        camera_recovery_s: sector0_weapons::CAMERA_RECOVERY_DURATION_S,
        camera_vibration_mult: if def.weapon_class == WeaponClass::Sniper {
            0.32
        } else {
            0.14
        },
        hand_lag_s: hand_lag,
        suppress_clip_recoil: true,
    })
}

/// Computes aggregated `EffectiveWeaponStats` across the base weapon and all 5 equipped attachment slots.
#[must_use]
pub fn compute_effective_weapon_stats(
    weapon_id: &str,
    equipped_attachments: &[String; 5],
    tactical_mode: TacticalMode,
    catalog: &ClientWeaponCatalog,
) -> EffectiveWeaponStats {
    let base_ergo = catalog.weapon_def(weapon_id).map_or(50.0, |w| w.base_ergo);
    let base_barrel = catalog
        .weapon_def(weapon_id)
        .map_or(0.80, |w| w.base_barrel_len_m);

    let mut ergo = base_ergo;
    let mut muzzle_delta_len = 0.0_f32;
    let mut recoil_v_mult = 1.0_f32;
    let mut recoil_h_mult = 1.0_f32;
    let mut vel_mult = 1.0_f32;
    let mut ads_time_mult = 1.0_f32;
    let mut sway_mult = 1.0_f32;
    let mut hipfire_spread_mult = 1.0_f32;
    let mut heat_mult = 1.0_f32;
    let mut reload_time_mult = 1.0_f32;
    let mut flash_mult = 1.0_f32;

    for (slot_idx, att_id) in equipped_attachments.iter().enumerate() {
        if let Some(att) = catalog.attachment_def(att_id) {
            if att.ergo_delta.is_finite() {
                ergo += att.ergo_delta;
            }
            if att.recoil_v_mult.is_finite() {
                recoil_v_mult *= att.recoil_v_mult;
            }
            if att.recoil_h_mult.is_finite() {
                recoil_h_mult *= att.recoil_h_mult;
            }
            if att.vel_mult.is_finite() {
                vel_mult *= att.vel_mult;
            }
            if att.ads_time_mult.is_finite() {
                ads_time_mult *= att.ads_time_mult;
            }
            if att.sway_mult.is_finite() {
                sway_mult *= att.sway_mult;
            }
            if (slot_idx != 3 || tactical_mode.has_laser()) && att.hipfire_spread_mult.is_finite() {
                hipfire_spread_mult *= att.hipfire_spread_mult;
            }
            if att.heat_mult.is_finite() {
                heat_mult *= att.heat_mult;
            }
            if att.reload_time_mult.is_finite() {
                reload_time_mult *= att.reload_time_mult;
            }
            if slot_idx == 1 {
                if att.flash_mult.is_finite() {
                    flash_mult = att.flash_mult;
                }
                if att.delta_length_m.is_finite() {
                    muzzle_delta_len = att.delta_length_m;
                }
            }
        }
    }

    let sanitize = |v: f32, lo: f32, hi: f32| if v.is_finite() { v.clamp(lo, hi) } else { 1.0 };
    let barrel_raw = base_barrel + muzzle_delta_len;
    let flash_clamped = if flash_mult.is_finite() {
        flash_mult.clamp(0.0, 2.0)
    } else {
        1.0
    };
    EffectiveWeaponStats {
        barrel_len_m: if barrel_raw.is_finite() {
            barrel_raw.max(0.20)
        } else {
            0.80
        },
        ergo: if ergo.is_finite() {
            ergo.clamp(0.0, 100.0)
        } else {
            50.0
        },
        recoil_v_mult: sanitize(recoil_v_mult, 0.25, 2.5),
        recoil_h_mult: sanitize(recoil_h_mult, 0.25, 2.5),
        vel_mult: sanitize(vel_mult, 0.5, 1.5),
        ads_time_mult: sanitize(ads_time_mult, 0.4, 2.5),
        sway_mult: sanitize(sway_mult, 0.3, 2.5),
        hipfire_spread_mult: sanitize(hipfire_spread_mult, 0.3, 2.5),
        heat_mult: sanitize(heat_mult, 0.5, 3.0),
        reload_time_mult: sanitize(reload_time_mult, 0.5, 2.5),
        flash_mult: flash_clamped,
        suppressed: flash_clamped < 0.30,
    }
}

/// Computes effective ADS transition duration (seconds) incorporating optic/grip `ads_time_mult`,
/// attachment `ergo_delta`, limb-injury speed multiplier, and weapon handling feel.
#[must_use]
pub fn compute_ads_duration_s(
    weapon_id: &str,
    stats: &EffectiveWeaponStats,
    catalog: &ClientWeaponCatalog,
    arm_ads_mult: f32,
    pose_transition_mult: f32,
) -> f32 {
    let base_ergo = catalog.weapon_def(weapon_id).map_or(50.0, |w| w.base_ergo);
    let ergo_delta = if stats.ergo.is_finite() {
        stats.ergo - base_ergo
    } else {
        0.0
    };
    let ergo_ads_mult = (1.0 - ergo_delta * 0.008).clamp(0.70, 1.45);
    let ads_mult = if stats.ads_time_mult.is_finite() {
        stats.ads_time_mult.clamp(0.4, 2.5)
    } else {
        1.0
    };
    let arm = if arm_ads_mult.is_finite() {
        arm_ads_mult.clamp(0.35, 1.0)
    } else {
        1.0
    };
    let feel = if pose_transition_mult.is_finite() {
        pose_transition_mult.clamp(0.4, 2.5)
    } else {
        1.0
    };
    ((0.22 * ads_mult * ergo_ads_mult).clamp(0.10, 0.75) / (arm * feel)).clamp(0.08, 1.25)
}

/// Verbal Tarkov-style mag-check description (no exact round count).
#[must_use]
pub fn verbal_mag_fullness(mag_count: u8, mag_cap: u8, chamber_loaded: bool) -> &'static str {
    if mag_cap == 0 || mag_count == 0 {
        return if chamber_loaded {
            "МАГАЗИН ПУСТ (1 В ПАТРОННИКЕ)"
        } else {
            "МАГАЗИН ПУСТ"
        };
    }
    let ratio = f32::from(mag_count) / f32::from(mag_cap);
    if ratio >= 0.95 {
        "МАГАЗИН ПОЛОН"
    } else if ratio >= 0.65 {
        "БОЛЬШЕ ПОЛОВИНЫ"
    } else if ratio >= 0.40 {
        "ОКОЛО ПОЛОВИНЫ"
    } else if ratio >= 0.15 {
        "МЕНЬШЕ ПОЛОВИНЫ"
    } else {
        "ПОЧТИ ПУСТ"
    }
}

#[must_use]
pub fn tactical_mode_from_u8(v: u8) -> TacticalMode {
    match v {
        1 => TacticalMode::LaserVis,
        2 => TacticalMode::LaserIr,
        3 => TacticalMode::Flashlight,
        4 => TacticalMode::FlashlightLaser,
        5 => TacticalMode::IrFlood,
        _ => TacticalMode::Off,
    }
}

#[must_use]
pub fn tactical_mode_to_u8(m: TacticalMode) -> u8 {
    match m {
        TacticalMode::Off => 0,
        TacticalMode::LaserVis => 1,
        TacticalMode::LaserIr => 2,
        TacticalMode::Flashlight => 3,
        TacticalMode::FlashlightLaser => 4,
        TacticalMode::IrFlood => 5,
    }
}

#[must_use]
pub fn tactical_mode_label(m: TacticalMode) -> &'static str {
    match m {
        TacticalMode::Off => "TAC: OFF",
        TacticalMode::LaserVis => "TAC: LASER VIS",
        TacticalMode::LaserIr => "TAC: IR LASER",
        TacticalMode::Flashlight => "TAC: FLASHLIGHT",
        TacticalMode::FlashlightLaser => "TAC: LIGHT+LASER",
        TacticalMode::IrFlood => "TAC: IR FLOOD",
    }
}

#[must_use]
pub fn tactical_has_flashlight(m: TacticalMode) -> bool {
    matches!(
        m,
        TacticalMode::Flashlight | TacticalMode::FlashlightLaser | TacticalMode::IrFlood
    )
}

#[must_use]
pub fn weapon_1p_scale(weapon_id: &str, catalog: &ClientWeaponCatalog) -> f32 {
    if catalog.is_pistol(weapon_id) {
        1.18
    } else {
        1.28
    }
}

pub(crate) const COUNT_GESTURE_S: f32 = sector0_protocol::parkour::MAG_CHECK_DURATION_S;
pub(crate) const MELEE_BASH_DURATION_S: f32 = 0.48;

pub(crate) fn count_gesture_alpha(elapsed: Option<f32>) -> f32 {
    use super::traversal::smooth;
    smooth(super::mag_inspect::travel(elapsed) / 0.375)
}

pub(crate) fn count_gesture(elapsed: Option<f32>, ads: f32) -> (Vec3, Vec3) {
    use super::traversal::smooth;
    let t = super::mag_inspect::travel(elapsed);
    if t <= 0. {
        return (Vec3::ZERO, Vec3::ZERO);
    }
    let envelope = count_gesture_alpha(elapsed) * (1. - ads * 0.75);
    let settle = smooth((t - 0.435) / 0.394);
    let follow = (envelope * (1. - envelope)) * 4.;
    (
        (Vec3::new(0.026, 0.097, -0.061) + Vec3::new(0.024, -0.019, -0.022) * settle) * envelope
            + Vec3::new(-0.007, -0.009, -0.012) * follow,
        (Vec3::new(9., 10., -31.) + Vec3::new(-3., -5., 4.) * settle) * envelope,
    )
}

/// Evaluates 1P camera-space viewmodel pose matching `WeaponWorldRenderer.java` + 3-layer procedural physics.
#[must_use]
pub fn compute_viewmodel_pose(
    weapon_id: &str,
    optic_id: &str,
    reload_state: u8,
    ctrl: &InfantryControlState,
    catalog: &ClientWeaponCatalog,
) -> ViewmodelPose {
    let class = catalog
        .weapon_def(weapon_id)
        .map(|w| w.weapon_class)
        .unwrap_or(WeaponClass::Rifle);
    let shouldered = !matches!(class, WeaponClass::Pistol);
    let feel = catalog.handling_feel(weapon_id);

    let (mut hip_pos, mut hip_rot) = match class {
        WeaponClass::Pistol => (Vec3::new(0.145, -0.158, -0.465), Vec3::new(1.0, 2.0, -1.5)),
        WeaponClass::Sniper => (Vec3::new(0.205, -0.204, -0.390), Vec3::new(0.35, 0.5, -2.0)),
        WeaponClass::Shotgun => (Vec3::new(0.188, -0.202, -0.378), Vec3::new(0.45, 0.65, -2.4)),
        WeaponClass::Rifle => (Vec3::new(0.195, -0.196, -0.365), Vec3::new(0.35, 0.55, -2.0)),
    };

    if let Some(spec) = catalog.render_spec(weapon_id) {
        let offset = Vec3::from_array(spec.view_offset_m);
        let rotation = Vec3::from_array(spec.view_rotation_deg);
        if offset.is_finite() && rotation.is_finite() {
            hip_pos += offset;
            hip_rot += rotation;
        }
    }
    let scale = weapon_1p_scale(weapon_id, catalog);
    let inv_u = scale
        / catalog
            .render_spec(weapon_id)
            .map_or(32., |s| s.units_per_meter.max(1.));
    let mut ads_eye_z_local = 0.0_f32;
    let optic_def = catalog.attachment_def(optic_id);
    let magnified_optic = optic_def.is_some_and(|o| o.magnification > 1.5);
    // Subtle inward shoulder cant aligns the buttstock toward the right shoulder pocket while
    // compensating `eye_local` so iron sights & 1x optics stay pixel-centered on the firing ray.
    let ads_cant_z_deg = if shouldered && !magnified_optic {
        3.0_f32
    } else {
        0.0_f32
    };
    let ads_cant_q = glam::Quat::from_rotation_z(ads_cant_z_deg.to_radians());
    let ads_pos = if let Some(rs) = catalog.render_spec(weapon_id) {
        if let Some(opt) = optic_def {
            let base_relief = if opt.ads_eye_relief_z_m.is_finite() {
                opt.ads_eye_relief_z_m
            } else {
                0.18
            };
            let relief = if shouldered && !magnified_optic {
                (base_relief + 0.070).clamp(0.16, 0.45)
            } else {
                base_relief.clamp(0.06, 0.45)
            };
            let anchor = catalog
                .optic_eye_anchor(optic_id)
                .unwrap_or([0.0, 1.05, 0.0]);
            // Exact Bedrock `eye_anchor` bone pivot mounted onto `slot_optic` in mirrored view space.
            let eye_local = Vec3::new(
                -(rs.anchors.slot_optic[0] + anchor[0]) * inv_u,
                (rs.anchors.slot_optic[1] + anchor[1]) * inv_u,
                (rs.anchors.slot_optic[2] + anchor[2]) * inv_u,
            );
            // The EXPS window center sits above its exported pivot.
            let center_y = if optic_id == "optic_eotech_exps3" {
                0.25 * inv_u
            } else {
                0.
            };
            let aimed_local = ads_cant_q * Vec3::new(eye_local.x, eye_local.y + center_y, eye_local.z);
            ads_eye_z_local = aimed_local.z;
            Vec3::new(-aimed_local.x, -aimed_local.y, -relief - aimed_local.z)
        } else {
            let base_relief = if rs.ads_iron_eye_relief_m.is_finite() {
                rs.ads_iron_eye_relief_m
            } else {
                0.24
            };
            let relief = if shouldered {
                (base_relief + 0.090).clamp(0.26, 0.45)
            } else {
                base_relief.clamp(0.14, 0.52)
            };
            let iron_u = catalog
                .iron_eye_anchor(weapon_id)
                .unwrap_or(rs.ads_iron_eye_offset_u);
            let eye_local = Vec3::new(-iron_u[0] * inv_u, iron_u[1] * inv_u, iron_u[2] * inv_u);
            let aimed_local = ads_cant_q * eye_local;
            ads_eye_z_local = aimed_local.z;
            Vec3::new(-aimed_local.x, -aimed_local.y, -relief - aimed_local.z)
        }
    } else {
        Vec3::new(0.0, -0.125, -0.28)
    };

    let t = if ctrl.ads_progress_01.is_finite() {
        ctrl.ads_progress_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let ads_t = t * t * (3.0 - 2.0 * t);
    let ads_arc = (ads_t * std::f32::consts::PI).sin();

    // Shouldered long guns brace forward/down along the right shoulder pocket instead of pulling into the forehead.
    let (pos_arc, rot_arc) = if shouldered {
        (Vec3::new(0.014, -0.015, -0.020), Vec3::new(-0.7, 0.5, -2.8))
    } else {
        (Vec3::new(-0.009, -0.014, 0.012), Vec3::new(-1.4, 1.8, -5.5))
    };
    let ads_rot = Vec3::new(0.0, 0.0, ads_cant_z_deg);
    let mut pos = hip_pos.lerp(ads_pos, ads_t) + pos_arc * ads_arc;
    let mut rot = hip_rot.lerp(ads_rot, ads_t) + rot_arc * ads_arc;

    // Layer 2: Lissajous breathing + physiological arm-injury/pain tremor + mouse sway lag + living walk/run/ADS bob.
    // Match Java WeaponWorldRenderer: ADS damps locomotion smoothly without freezing the weapon dead
    // while moving, because LiveScopeProjection pixel-locks the 3D scope eyepiece & reticle every frame.
    let sway_inj = ctrl.med_aim_sway_mult.clamp(1.0, 4.0);
    let attach_sway = if ctrl.attach_sway_mult.is_finite() {
        ctrl.attach_sway_mult.clamp(0.3, 2.5)
    } else {
        1.0
    };
    let mount_sway = if ctrl.mounted { MOUNTED_SWAY_MULT } else { 1.0 };
    let breath_mult = if ctrl.hold_breath_active { 0.18 } else { 1.0 }
        * (1.0 - ads_t * if magnified_optic { 0.86 } else { 0.72 })
        * sway_inj
        * attach_sway
        * mount_sway;
    let bx = (ctrl.breath_phase_s * std::f32::consts::TAU * 0.22).sin() * 0.0032 * breath_mult;
    let by = (ctrl.breath_phase_s * std::f32::consts::TAU * 0.11).cos() * 0.0042 * breath_mult;
    pos.x += bx;
    pos.y += by;
    // Wire RecoilSolverState's Lissajous breath_sway_deg into ADS sight sway (automatically
    // damped to 0.18x while holding breath and amplified to 1.65x when exhausted).
    let breath_x = if ctrl.recoil.breath_sway_deg[0].is_finite() {
        ctrl.recoil.breath_sway_deg[0].clamp(-1.5, 1.5)
    } else {
        0.0
    };
    let breath_y = if ctrl.recoil.breath_sway_deg[1].is_finite() {
        ctrl.recoil.breath_sway_deg[1].clamp(-1.5, 1.5)
    } else {
        0.0
    };
    if ads_t > 0.01 && (breath_x.abs() > 1e-5 || breath_y.abs() > 1e-5) {
        let ads_breath_scale =
            ads_t * sway_inj * attach_sway * mount_sway * if magnified_optic { 0.85 } else { 1.0 };
        rot.y += breath_x * ads_breath_scale;
        rot.x += breath_y * ads_breath_scale;
    }

    // Broken/blacked-out arm sag, cant, and unmistakable unsteady tremor.
    let arm_count = ctrl.med_impaired_arm_flags.count_ones() as f32;
    let pain_tremor = if ctrl.med_pk_suppressed {
        0.0
    } else {
        ((ctrl.med_eff_pain_01 - 0.15) / 0.85).clamp(0.0, 1.0)
    };
    if arm_count > 0.0 || pain_tremor > 0.01 {
        let t = ctrl.breath_phase_s;
        let hold_damp = if ctrl.hold_breath_active { 0.55 } else { 1.0 };
        let ads_tremor_scale = (1.0 - ads_t * 0.25) * hold_damp;
        let tremor = (pain_tremor * 0.75 + arm_count * 1.15).min(2.6) * ads_tremor_scale;
        let hi_x = (t * 28.0).sin() * 0.6 + (t * 39.0 + 1.1).cos() * 0.4;
        let hi_y = (t * 24.0 + 0.7).cos() * 0.6 + (t * 43.0).sin() * 0.4;
        let drift_x = (t * 2.1).sin() * 0.7 + (t * 3.7 + 0.5).cos() * 0.3;
        let drift_y = (t * 1.8 + 0.9).cos() * 0.7 + (t * 3.1).sin() * 0.3;
        pos.x += (hi_x * 0.0042 + drift_x * 0.0065) * tremor;
        pos.y += (hi_y * 0.0038 + drift_y * 0.0060) * tremor - arm_count * 0.011 * (1.0 - ads_t * 0.72);
        rot.x += (hi_y * 1.25 + drift_y * 1.45) * tremor - arm_count * 1.35 * (1.0 - ads_t * 0.55);
        rot.y += (hi_x * 1.35 + drift_x * 1.55) * tremor;
        let cant_sign = if (ctrl.med_impaired_arm_flags & 0x02) != 0 {
            -1.0
        } else {
            1.0
        };
        rot.z += cant_sign * (4.2 * arm_count) * (1.0 - ads_t * 0.50) + hi_x * 1.6 * tremor;
    }

    let sway_ads_keep = if magnified_optic { 0.45 } else { 0.68 };
    let sway_scale = (1.0 - ads_t * (1.0 - sway_ads_keep))
        * (1.0 + (sway_inj - 1.0) * 0.35)
        * attach_sway
        * mount_sway;
    // Minecraft yaw/pitch are right/down positive. The camera-space
    // mesh faces -Z, so convert both axes before applying the lag.
    rot.y -= ctrl.sway_lag_yaw_deg * sway_scale;
    rot.x -= ctrl.sway_lag_pitch_deg * sway_scale;
    rot.z += ctrl.sway_lag_roll_deg * sway_scale * (1.0 - ads_t * 0.35);
    // Linear XY turn-drag from `LookLag::linear_offset()`, attenuated gently in ADS.
    let lin_ads_keep = if magnified_optic { 0.22 } else { 0.42 };
    let lin_scale = (1.0 - ads_t * (1.0 - lin_ads_keep)) * attach_sway * mount_sway;
    let lin_x = if ctrl.sway_lag_linear_m[0].is_finite() {
        ctrl.sway_lag_linear_m[0].clamp(-0.04, 0.04)
    } else {
        0.0
    };
    let lin_y = if ctrl.sway_lag_linear_m[1].is_finite() {
        ctrl.sway_lag_linear_m[1].clamp(-0.04, 0.04)
    } else {
        0.0
    };
    pos.x += lin_x * lin_scale;
    pos.y += lin_y * lin_scale;
    // Longitudinal Z/pitch start/stop sprint & strafe-reversal movement inertia.
    let move_inertia_keep = 1.0 - ads_t * if magnified_optic { 0.72 } else { 0.48 };
    if ctrl.move_inertia_z_m.is_finite() && ctrl.move_inertia_z_m.abs() > 1e-5 {
        pos.z += ctrl.move_inertia_z_m.clamp(-0.028, 0.028) * move_inertia_keep;
    }
    if ctrl.move_inertia_pitch_deg.is_finite() && ctrl.move_inertia_pitch_deg.abs() > 1e-4 {
        rot.x += ctrl.move_inertia_pitch_deg.clamp(-2.8, 2.8) * move_inertia_keep;
    }
    // Springy ADS shoulder-seating settle pulse when stock seats into the shoulder pocket.
    if ctrl.ads_settle_01.is_finite() && ctrl.ads_settle_01.abs() > 1e-4 {
        let settle = ctrl.ads_settle_01.clamp(-0.6, 1.0);
        pos.z += settle * 0.0085;
        pos.y -= settle * 0.0025;
        rot.x -= settle * 0.55;
        rot.z += settle * 0.75;
    }
    // Strafe roll lean + weighty jump/fall/landing lag (retained cleanly in ADS!).
    let strafe_keep = 1.0 - ads_t * if magnified_optic { 0.58 } else { 0.35 };
    let vert_keep = 1.0 - ads_t * if magnified_optic { 0.62 } else { 0.52 };
    let land_mult = feel.landing_dip_mult.clamp(0.4, 2.5);
    let clamped_land_dip = (ctrl.landing_dip_m * land_mult).clamp(-0.135, 0.06);
    let inertia_lean = feel.turn_inertia_mult.clamp(0.4, 2.5);
    pos.x -= (ctrl.strafe_lean_deg / 2.8)
        * inertia_lean
        * (0.018 * (1.0 - ads_t) + 0.0065 * ads_t)
        * if magnified_optic && ads_t > 0.5 {
            0.65
        } else {
            1.0
        };
    rot.z += ctrl.strafe_lean_deg * 1.35 * inertia_lean * strafe_keep;
    pos.y += (ctrl.vertical_lag_m * land_mult + clamped_land_dip * 0.85) * vert_keep;
    rot.x += (-ctrl.vertical_lag_m * 48.0 * land_mult + clamped_land_dip * 52.0) * vert_keep;

    // Living figure-8 stride cadence across hipfire walk, sprint, AND ADS walk/run!
    let sprint_b = ctrl.carry_sprint.clamp(0.0, 1.0) * (1.0 - ads_t);
    let sprint_ads = ctrl.sprint_blend_01.clamp(0.0, 1.0);
    let walk_s = ctrl.walk_bob_strength.clamp(0.0, 1.0);
    // Decouple 1P weapon bob cadence (0.58x) from 3P snow-footprint stride rate.
    let ph = ctrl.walk_bob_phase * 0.58;
    let crawl = ((-ctrl.smooth_eye_offset_m - 0.35) / 0.85).clamp(0., 1.);
    let lerp = |a: f32, b: f32, f: f32| a + (b - a) * f;
    let walk_m = feel.walk_bob_mult.clamp(0.65, 1.20);
    let sprint_m = feel.sprint_motion_mult.clamp(0.65, 1.20);
    let wobble = if ctrl.ads_wobble_01.is_finite() {
        ctrl.ads_wobble_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let wobble_scale = 1.0 + wobble * if magnified_optic { 0.45 } else { 0.85 };
    let ads_x = if magnified_optic {
        0.0022 * walk_m + 0.0018 * sprint_m * sprint_ads
    } else {
        0.0040 * walk_m + 0.0030 * sprint_m * sprint_ads
    } * wobble_scale;
    let ads_y = if magnified_optic {
        0.0020 * walk_m + 0.0017 * sprint_m * sprint_ads
    } else {
        0.0035 * walk_m + 0.0028 * sprint_m * sprint_ads
    } * wobble_scale;
    let ads_z = if magnified_optic {
        0.0012 * walk_m + 0.0009 * sprint_m * sprint_ads
    } else {
        0.0015 * walk_m + 0.0011 * sprint_m * sprint_ads
    };
    let ads_roll = if magnified_optic {
        0.42 * walk_m + 0.36 * sprint_m * sprint_ads
    } else {
        0.60 * walk_m + 0.48 * sprint_m * sprint_ads
    } * wobble_scale;
    let ads_pitch = if magnified_optic {
        0.25 * walk_m + 0.21 * sprint_m * sprint_ads
    } else {
        0.35 * walk_m + 0.28 * sprint_m * sprint_ads
    } * wobble_scale;
    let ads_yaw = if magnified_optic {
        0.16 * walk_m + 0.13 * sprint_m * sprint_ads
    } else {
        0.25 * walk_m + 0.20 * sprint_m * sprint_ads
    } * wobble_scale;
    let amp_x = lerp(0.0075 * walk_m + 0.013 * sprint_m * sprint_b, ads_x, ads_t);
    let amp_y = lerp(0.0065 * walk_m + 0.009 * sprint_m * sprint_b, ads_y, ads_t);
    let amp_z = lerp(0.0030 * walk_m + 0.0045 * sprint_m * sprint_b, ads_z, ads_t);
    let amp_roll = lerp(1.10 * walk_m + 2.4 * sprint_m * sprint_b, ads_roll, ads_t);
    let amp_pitch = lerp(0.65 * walk_m + 1.2 * sprint_m * sprint_b, ads_pitch, ads_t);
    let amp_yaw = lerp(0.55 * walk_m + 1.8 * sprint_m * sprint_b, ads_yaw, ads_t);
    pos.x += (ph.sin() * amp_x + crawl * (ph - 0.35).sin() * 0.015 * (1.0 - ads_t * 0.7)) * walk_s;
    // Two smooth contacts per stride. abs(cos(2p)) doubled the frequency
    // and introduced a sharp cusp on every quarter turn.
    pos.y -= (0.5 + 0.5 * (ph * 2.0).cos()) * amp_y * walk_s;
    pos.z += (ph * 2.0).sin() * (amp_z + 0.011 * crawl * (1.0 - ads_t * 0.7)) * walk_s;
    rot.z += (ph.sin() * amp_roll + crawl * (ph - 0.3).sin() * 1.25 * (1.0 - ads_t * 0.7)) * walk_s;
    rot.x += (ph * 2.0).cos() * amp_pitch * walk_s;
    rot.y += ph.cos() * amp_yaw * walk_s;
    // Honest 3D ADS sight sway during movement, jumps, landings, and fatigue (`WeaponDispersionModel`).
    if wobble > 0.005 && ads_t > 0.05 {
        let wt = ctrl.breath_phase_s;
        let w_amp = wobble * ads_t * if magnified_optic { 0.55 } else { 1.0 };
        let wx = (wt * 6.8).sin() * 0.65 + (wt * 11.3 + 0.9).cos() * 0.35;
        let wy = (wt * 5.4 + 0.5).cos() * 0.65 + (wt * 9.7).sin() * 0.35;
        pos.x += wx * 0.0055 * w_amp;
        pos.y += wy * 0.0048 * w_amp;
        rot.z += wx * 1.45 * w_amp;
        rot.x += wy * 0.95 * w_amp;
        rot.y += wx * 0.80 * w_amp;
    }

    // Cross-chest low-ready sprint pose matching Java WeaponWorldRenderer (positive roll & forward Z
    // clearance so the rifle stock never crosses the camera near plane during sprint bob/landing).
    if sprint_b > 0.005 {
        let s = sprint_b * sprint_b * (3.0 - 2.0 * sprint_b);
        let sprint_pose_scale = 0.75 + 0.25 * sprint_m;
        pos += Vec3::new(-0.044, -0.056, -0.036) * (s * sprint_pose_scale);
        rot += Vec3::new(-9.5, 32.0, 12.5) * (s * sprint_pose_scale);
    }

    // Stowed-to-ready procedural draw fallback only for weapons without an authored `draw` clip.
    let draw = catalog.draw_timing(weapon_id);
    let draw_dur = draw.duration_s;
    if ctrl.draw_elapsed_s < draw_dur && !catalog.has_authored_draw(weapon_id) {
        let p = (ctrl.draw_elapsed_s / draw_dur).clamp(0.0, 1.0);
        let ease = 1.0 - (1.0 - p).powi(3);
        let inv = 1.0 - ease;
        pos += Vec3::new(0.04, -0.22, 0.06) * inv;
        rot += Vec3::new(-32.0, -14.0, 18.0) * inv;
    }

    let traversal = ctrl
        .parkour
        .as_ref()
        .map_or_else(Default::default, |action| {
            super::traversal::Carry::from_item(catalog, weapon_id)
                .sample(action.kind, action.progress_01())
        });

    // Two-stage physical wall obstruction (`Retracted -> HighReady / SideTuck`) with smooth damping.
    if ctrl.obstruction_01 > 0.005 || ctrl.obstruction_stage2_01 > 0.005 {
        let raw = ctrl.obstruction_01.clamp(0.0, 1.0);
        let carry = 1. - traversal.weight;
        let ob = raw * raw * (3.0 - 2.0 * raw) * carry;
        pos.z += ob * 0.13;
        rot.x += ob * 3.5;
        rot.z -= ob * 3.0;

        let s2_raw = ctrl.obstruction_stage2_01.clamp(0.0, 1.0);
        if s2_raw > 0.001 {
            let s2 = s2_raw * s2_raw * (3.0 - 2.0 * s2_raw) * carry;
            let tuck = ctrl.obstruction_side_tuck_01.clamp(0.0, 1.0);
            let high_pos = Vec3::new(0.037, 0.00, 0.031);
            let high_rot = Vec3::new(41.0, -2.0, -14.0);
            let side_pos = Vec3::new(-0.075, -0.048, 0.055);
            let side_rot = Vec3::new(-12.0, 44.0, 24.0);
            pos += high_pos.lerp(side_pos, tuck) * s2;
            rot += high_rot.lerp(side_rot, tuck) * s2;
        }
    }

    // Tactical `Q`/`E` lean counter-cant (keeps weapon level & tucked into corner peeks).
    if ctrl.eff_lean_01.is_finite() && ctrl.eff_lean_01.abs() > 1e-4 {
        let lean = ctrl.eff_lean_01.clamp(-1.0, 1.0);
        let ads_cant = if magnified_optic { 1.2 } else { 2.5 };
        let cant_deg = 5.5 * (1.0 - ads_t) + ads_cant * ads_t;
        rot.z += lean * cant_deg;
        pos.x += lean * 0.015 * (1.0 - ads_t * 0.72);
        pos.y -= lean.abs() * 0.008 * (1.0 - ads_t * 0.75);
    }

    // Tactile micro-animations: dry-fire 60 ms jerk & fire-selector counter-roll impulse.
    if let Some(df) = ctrl.dry_fire_anim_s
        && df.is_finite()
        && (0.0..0.060).contains(&df)
    {
        let env = ((df / 0.060).clamp(0.0, 1.0) * std::f32::consts::PI).sin();
        let keep = 1.0 - ads_t * 0.45;
        pos.z += 0.0045 * env * keep;
        rot.x -= 0.75 * env * keep;
        rot.z += 1.15 * env * (1.0 - ads_t * 0.40);
    }
    if ctrl.fire_selector_roll_deg.is_finite() && ctrl.fire_selector_roll_deg.abs() > 1e-4 {
        rot.z += ctrl.fire_selector_roll_deg.clamp(-4.5, 4.5) * (1.0 - ads_t * 0.50);
    }

    // Layer 3: Live 3D recoil spring kickback into shoulder + lively horizontal yaw/roll/chatter.
    // Driven directly by `RecoilSolverState` (no muting `shot_follow_through` floor clamp) so recoil
    // kick and underdamped shoulder return breathe naturally.
    let shaped_recoil = ctrl.recoil.suppresses_clip_recoil() || catalog.suppresses_clip_recoil(weapon_id);
    let spring_z = (ctrl.recoil.spring_z_m + ctrl.recoil.bolt_vibe_z_m()).clamp(-0.025, 0.145);
    let z_ads_keep = if magnified_optic { 0.34 } else { 0.76 };
    let pitch_ads_keep = if magnified_optic { 0.30 } else { 0.42 };
    let lat_ads_keep = if magnified_optic { 0.30 } else { 0.62 };
    pos.z += spring_z * (1.0 - ads_t * (1.0 - z_ads_keep));
    pos.x += ctrl.recoil.spring_x_m * (1.0 - ads_t * (1.0 - lat_ads_keep));
    pos.y += spring_z * 0.11 * (1.0 - ads_t * 0.45);
    let pitch_lift = ctrl.recoil.spring_pitch_deg;
    rot.x += pitch_lift * (1.0 - ads_t * (1.0 - pitch_ads_keep));
    rot.y += (ctrl.recoil.spring_yaw_deg + ctrl.recoil.bolt_vibe_yaw_deg())
        * (1.0 - ads_t * (1.0 - lat_ads_keep));
    rot.z += ctrl.recoil.spring_roll_deg * 1.45 * (1.0 - ads_t * 0.32);

    let reload_phase = reload_state_phase(reload_state);
    let reload_cycle = reload_state_cycle(reload_state);
    let reloading_active = reload_phase != RELOAD_PHASE_IDLE;

    // Live 3D weapon customization pose: smooth 2nd-order spring framing + parallax + RMB orbit + kick.
    let cust_raw = if ctrl.customize_blend_01.is_finite() {
        ctrl.customize_blend_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if cust_raw > 1e-4 && !reloading_active {
        let cust_t = cust_raw * cust_raw * (3.0 - 2.0 * cust_raw);
        let fallback = customize_slot_target_pose(ctrl.customize_slot);
        let (base_pos, base_rot) =
            if ctrl.customize_pose_pos == Vec3::ZERO && ctrl.customize_pose_rot == Vec3::ZERO {
                fallback
            } else {
                (
                    if ctrl.customize_pose_pos.is_finite() {
                        ctrl.customize_pose_pos
                    } else {
                        fallback.0
                    },
                    if ctrl.customize_pose_rot.is_finite() {
                        ctrl.customize_pose_rot
                    } else {
                        fallback.1
                    },
                )
            };
        let par = if ctrl.customize_cursor_parallax.is_finite() {
            ctrl.customize_cursor_parallax
                .clamp(Vec2::splat(-2.5), Vec2::splat(2.5))
        } else {
            Vec2::ZERO
        };
        let orb_yaw = if ctrl.customize_orbit_yaw_deg.is_finite() {
            ctrl.customize_orbit_yaw_deg.clamp(-22.0, 22.0)
        } else {
            0.0
        };
        let orb_pitch = if ctrl.customize_orbit_pitch_deg.is_finite() {
            ctrl.customize_orbit_pitch_deg.clamp(-14.0, 14.0)
        } else {
            0.0
        };
        let kick = if ctrl.customize_kick_01.is_finite() {
            ctrl.customize_kick_01.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let kick_sin = (kick * std::f32::consts::PI).sin();
        let cust_pos = base_pos + Vec3::new(-0.004 * kick_sin, 0.008 * kick_sin, 0.016 * kick_sin);
        let cust_rot = base_rot
            + Vec3::new(
                par.y + orb_pitch + 2.8 * kick_sin,
                par.x + orb_yaw - 1.6 * kick_sin,
                -3.2 * kick_sin,
            );
        pos = pos.lerp(cust_pos, cust_t);
        rot = rot.lerp(cust_rot, cust_t);
    }

    // Active reload & inspect/melee clip selection (driven by real Bedrock .animation.json & catalog timings!).
    let reload_dip_01 = if reloading_active { 1.0 } else { 0.0 };
    let reload_dur = if reloading_active {
        catalog.reload_stage_duration(weapon_id, reload_phase)
    } else {
        catalog.reload_duration(weapon_id, ctrl.reload_is_empty)
    };
    let reload_progress_01 = if reloading_active {
        (ctrl.reload_elapsed_s / reload_dur).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let reload_env = if reloading_active {
        match reload_phase {
            RELOAD_PHASE_CYCLIC_START | RELOAD_PHASE_CYCLIC_EMPTY_START => {
                let u = reload_progress_01;
                u * u * (3.0 - 2.0 * u)
            }
            RELOAD_PHASE_CYCLIC_LOOP => 1.0,
            RELOAD_PHASE_CYCLIC_END | RELOAD_PHASE_CYCLIC_CANCEL => {
                let u = 1.0 - reload_progress_01;
                u * u * (3.0 - 2.0 * u)
            }
            _ => (reload_progress_01 * std::f32::consts::PI).sin().powi(2),
        }
    } else {
        ctrl.reload_exit_dip_01.clamp(0.0, 1.0)
    };
    if reload_env > 1e-4 {
        // Smooth cant envelope so magazine well tilts naturally toward camera during mag swap.
        // The clip already turns the model. Pull it into view without
        // adding a second competing rotation or a singular end tangent.
        pos += Vec3::new(-0.025, 0.035, 0.032) * reload_env;
    }
    let inspection = ctrl.inspect_elapsed_s.map(|t| (t, 1.)).or_else(|| {
        let release = ctrl.hand_return?;
        let ReturnPose::Inspect(t) = release.from else {
            return None;
        };
        Some((t, release.weight()))
    });
    if let Some((ins, weight)) = inspection
        && !catalog.authored_inspections.contains_key(weapon_id)
    {
        let s = ((ins / 1.8).clamp(0.0, 1.0) * std::f32::consts::PI).sin() * weight;
        pos += Vec3::new(-0.04, 0.03, 0.05) * s;
        rot += Vec3::new(14.0, 34.0, -18.0) * s;
    }
    if let Some(melee) = ctrl.melee_elapsed_s {
        let s = ((melee / 0.38).clamp(0.0, 1.0) * std::f32::consts::PI).sin();
        pos += Vec3::new(-0.08, 0.02, -0.18) * s;
        rot += Vec3::new(-10.0, 26.0, -28.0) * s;
    }
    if !reloading_active {
        let (shift, turn) = count_gesture(ctrl.check_pose_time(), ads_t);
        pos += shift;
        rot += turn;
    }

    // Near-plane safety clamp so receiver and rear optic eyepiece never clip near plane (-0.03 m)
    // or explode across the screen during heavy magnified-scope recoil kickback.
    let min_clearance = 0.115 * (1.0 - ads_t) + 0.084 * ads_t;
    let min_eye_z = if magnified_optic { 0.064 } else { 0.048 };
    let max_pos_z = (-min_clearance).min(-min_eye_z - ads_eye_z_local * ads_t);
    if pos.z > max_pos_z {
        pos.z = max_pos_z;
    }

    // Select active Bedrock .animation.json clip with strict priority order.
    let is_bolt_action = catalog.is_bolt_action(weapon_id);
    let (clip, anim_time_s) = if reloading_active {
        let rclip = match reload_phase {
            RELOAD_PHASE_DRY => ActiveWeaponClip::ReloadEmpty,
            RELOAD_PHASE_CYCLIC_START => ActiveWeaponClip::ReloadStart,
            RELOAD_PHASE_CYCLIC_EMPTY_START => ActiveWeaponClip::ReloadEmptyStart,
            RELOAD_PHASE_CYCLIC_LOOP => ActiveWeaponClip::ReloadLoop,
            RELOAD_PHASE_CYCLIC_END => ActiveWeaponClip::ReloadEnd,
            RELOAD_PHASE_CYCLIC_CANCEL => ActiveWeaponClip::ReloadCancel,
            _ if ctrl.reload_is_empty => ActiveWeaponClip::ReloadEmpty,
            _ => ActiveWeaponClip::ReloadTactical,
        };
        (rclip, ctrl.reload_elapsed_s)
    } else if let Some(melee_t) = ctrl.melee_elapsed_s {
        (ActiveWeaponClip::MeleeBash, melee_t)
    } else if let Some(ins_t) = ctrl.inspect_elapsed_s {
        (ActiveWeaponClip::Inspect, ins_t)
    } else if ctrl.draw_elapsed_s < draw_dur {
        (
            ActiveWeaponClip::Draw,
            ctrl.draw_elapsed_s * draw.playback_rate,
        )
    } else if let Some(bolt_t) = ctrl.bolt_cycle_elapsed_s {
        (ActiveWeaponClip::BoltCycle, bolt_t)
    } else if ctrl.fire_anim_s < 0.36 {
        if ctrl.fire_anim_is_last_round && catalog.has_clip(weapon_id, "fire_last_round") {
            (ActiveWeaponClip::FireLastRound, ctrl.fire_anim_s)
        } else if ads_t > 0.5 {
            (ActiveWeaponClip::FireAds, ctrl.fire_anim_s)
        } else {
            (ActiveWeaponClip::Fire, ctrl.fire_anim_s)
        }
    } else if let Some((heavy, lt)) = ctrl.land_anim_s {
        (
            if heavy {
                ActiveWeaponClip::LandHeavy
            } else {
                ActiveWeaponClip::LandSoft
            },
            lt,
        )
    } else {
        (ActiveWeaponClip::Idle, ctrl.breath_phase_s)
    };

    // Stabilize only lateral X/Y aperture alignment on magnified scopes; keep Z kick & iron/1x recoil alive!
    // Relax eye_lock smoothly during manual bolt_cycle so the rifle cant & bolt pull remain clearly visible.
    let bolt_relax = if clip == ActiveWeaponClip::BoltCycle {
        let dur = catalog.bolt_cycle_duration(weapon_id);
        let p = (anim_time_s / dur).clamp(0.0, 1.0);
        let up = (p / 0.14).clamp(0.0, 1.0);
        let down = ((1.0 - p) / 0.18).clamp(0.0, 1.0);
        let s = |v: f32| v * v * (3.0 - 2.0 * v);
        s(up) * s(down)
    } else {
        0.0
    };
    let eye_lock = if magnified_optic {
        let lock = ((ads_t - 0.58) / 0.38).clamp(0., 1.);
        lock * lock * (3. - 2. * lock) * (1.0 - bolt_relax * 0.90)
    } else {
        0.0
    };

    // Crisp bolt & charging handle blowback (+2.9 u = 0.0906 m peak, snappy return over 0.09 s).
    // Manual bolt-action rifles (AWM-338) NEVER auto-reciprocate on trigger pull — bolt_cycle drives their bolt!
    // Weapons with bolt hold-open keep the bolt carrier / slide locked rearward (0.088 m) while empty.
    let has_bolt_hold_open = catalog
        .weapon_def(weapon_id)
        .is_some_and(|w| w.has_bolt_hold_open);
    let bolt_kick_m = if is_bolt_action {
        0.0
    } else {
        let bolt_pulse = if ctrl.fire_anim_s < 0.095 {
            let f = (ctrl.fire_anim_s / 0.095).clamp(0.0, 1.0);
            if f < 0.28 {
                f / 0.28
            } else {
                1.0 - (f - 0.28) / 0.72
            }
        } else {
            0.0
        };
        let cycle_kick = ((2.9 / 32.0) * bolt_pulse).max((spring_z * 0.72).clamp(0.0, 0.085));
        if ctrl.bolt_locked_open && has_bolt_hold_open && !reloading_active {
            cycle_kick.max(0.088)
        } else {
            cycle_kick
        }
    };

    if let Some(roll) = ctrl.roll {
        let p = roll.progress();
        let ramp_in = (p / 0.15).clamp(0.0, 1.0);
        let ramp_out = ((1.0 - p) / 0.15).clamp(0.0, 1.0);
        let envelope = ramp_in.min(ramp_out);
        let w = envelope * envelope * (3.0 - 2.0 * envelope);
        // Tuck the firearm low and close across the chest across the 0.15..0.85 roll peak
        // so the barrel stays clear of the camera centerline throughout the 360° flip.
        let arch_dip = 0.03 * roll.arch();
        pos = pos.lerp(Vec3::new(0.145, -0.34 - arch_dip, -0.38), w);
        rot = rot.lerp(Vec3::new(-26.0, 58.0, -18.0), w);
    }
    pos += traversal.shift;
    rot += traversal.turn;
    // The effect belongs to the raised pose. Fade it in over the last part
    // of the arm swing without delaying input or changing simulation state.
    let up = ((0.30 - sprint_b) / 0.16).clamp(0., 1.);
    let flash = (ctrl.muzzle_flash_s / ctrl.muzzle_flash_dur_s.max(0.01)).clamp(0., 1.);
    ViewmodelPose {
        traversal,
        check_elapsed: if reloading_active || ctrl.parkour.is_some() || ctrl.roll.is_some() {
            None
        } else {
            ctrl.check_pose_time()
        },
        mag_sample: None,
        palms: None,
        palm_cam_z: None,
        left_surface: None,
        pos_m: pos,
        rot_deg: rot,
        muzzle_flash_01: flash * up * up * (3. - 2. * up),
        flash_variant: ctrl.shot_seq,
        bolt_kick_m,
        reload_dip_01,
        reload_progress_01,
        reload_is_empty: ctrl.reload_is_empty
            || matches!(
                reload_phase,
                RELOAD_PHASE_DRY | RELOAD_PHASE_CYCLIC_EMPTY_START
            ),
        ads_t,
        eye_lock,
        recoil_z_m: spring_z.max(0.0) * (1.0 - ads_t * 0.55),
        hand_lag_z_m: ctrl.recoil.hand_lag_delta_z_m() * (1.0 - ads_t * 0.45),
        hand_lag_pitch_deg: ctrl.recoil.hand_lag_delta_pitch_deg() * (1.0 - ads_t * 0.45),
        reload_cycle_index: reload_cycle,
        anim: WeaponAnimPlayback {
            clip,
            time_s: anim_time_s,
            bolt_kick_m,
            fire_mode_auto: true,
            fire_selector_t: Some(ctrl.fire_selector_t.clamp(0.0, 1.0)),
            has_optic: !optic_id.is_empty(),
            reload_cycle_index: reload_cycle,
            loop_variation_amp: catalog.loop_variation_amp(weapon_id),
            suppress_clip_recoil: shaped_recoil,
        },
    }
}

/// Checks whether a `MedicalStateMsg` represents any injury/debuff warranting the top-left HUD.
#[must_use]
pub fn medical_state_should_show_hud(med: &MedicalStateMsg) -> bool {
    if med.life_state != LifeStateKind::Alive {
        return true;
    }
    med.zones
        .iter()
        .any(|z| z.bleeding || z.fractured || z.hp + 0.5 < z.max_hp)
}

/// Builds a deterministic test/preview injured Tarkov 7-zone state for QA visual verification.
#[must_use]
pub fn sample_injured_medical_state() -> MedicalStateMsg {
    MedicalStateMsg {
        entity_id: 1,
        life_state: LifeStateKind::Alive,
        bleedout_s: 0.0,
        movement_speed_mult: 0.68,
        aim_sway_mult: 1.45,
        zones: [
            ZoneHealthEntry {
                zone: BodyZone::Head,
                hp: 35.0,
                max_hp: 35.0,
                fractured: false,
                bleeding: false,
            },
            ZoneHealthEntry {
                zone: BodyZone::Thorax,
                hp: 62.0,
                max_hp: 85.0,
                fractured: false,
                bleeding: true,
            },
            ZoneHealthEntry {
                zone: BodyZone::Stomach,
                hp: 70.0,
                max_hp: 70.0,
                fractured: false,
                bleeding: false,
            },
            ZoneHealthEntry {
                zone: BodyZone::LeftArm,
                hp: 24.0,
                max_hp: 60.0,
                fractured: true,
                bleeding: false,
            },
            ZoneHealthEntry {
                zone: BodyZone::RightArm,
                hp: 60.0,
                max_hp: 60.0,
                fractured: false,
                bleeding: false,
            },
            ZoneHealthEntry {
                zone: BodyZone::LeftLeg,
                hp: 0.0,
                max_hp: 65.0,
                fractured: true,
                bleeding: true,
            },
            ZoneHealthEntry {
                zone: BodyZone::RightLeg,
                hp: 48.0,
                max_hp: 65.0,
                fractured: false,
                bleeding: false,
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vehicle::catalog::default_assets_root;

    #[test]
    fn visual_motion_leaves_time_to_brace_before_crossing_a_ledge() {
        let mantle = ParkourActionKind::Mantle1B.duration_s();
        let vault = ParkourActionKind::Vault1B.duration_s();
        let climb = ParkourActionKind::Climb2B.duration_s();
        assert!(vault >= 1.0 && mantle > vault && climb > mantle + 0.4);
    }

    #[test]
    fn visual_motion_zoomed_frame_bobs_naturally_within_eyebox_during_a_step() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        for (id, optic, min_pos, max_pos, max_rot) in [
            ("ak12_2023", "optic_1p87", 0.005, 0.024, 5.2),
            ("awm_338", "optic_pm2_8x", 0.003, 0.018, 3.8),
        ] {
            let mut ctrl = InfantryControlState {
                ads_progress_01: 1.,
                ..Default::default()
            };
            let still = compute_viewmodel_pose(id, optic, 0, &ctrl, &cat);
            ctrl.walk_bob_strength = 1.;
            ctrl.strafe_lean_deg = 2.8;
            ctrl.sway_lag_yaw_deg = 4.;
            ctrl.sway_lag_roll_deg = 0.82;
            ctrl.vertical_lag_m = 0.032;
            let mut max_d = 0.0_f32;
            for frame in 0..=48 {
                ctrl.walk_bob_phase = frame as f32 * std::f32::consts::TAU / 48.;
                let moving = compute_viewmodel_pose(id, optic, 0, &ctrl, &cat);
                let d = moving.pos_m.distance(still.pos_m);
                max_d = max_d.max(d);
                assert!(d < max_pos, "{id} at {frame}: pos delta {d}");
                assert!(
                    moving.rot_deg.distance(still.rot_deg) < max_rot,
                    "{id} at {frame}: rot delta {}",
                    moving.rot_deg.distance(still.rot_deg)
                );
            }
            assert!(
                max_d >= min_pos,
                "{id} ADS step bob was too static: max_d={max_d} < {min_pos}"
            );
        }
    }

    #[test]
    fn awm_bolt_cycle_selects_clip_and_suppresses_auto_blowback() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        let mut ctrl = InfantryControlState {
            ads_progress_01: 1.0,
            ..Default::default()
        };
        ctrl.trigger_recoil_kick_ex("awm_338", &cat, 1.0, false);
        let shot = compute_viewmodel_pose("awm_338", "optic_pm2_8x", 0, &ctrl, &cat);
        assert_eq!(shot.bolt_kick_m, 0.0, "AWM must not auto-kick bolt on trigger pull");
        ctrl.fire_anim_s = 0.25;
        ctrl.bolt_cycle_elapsed_s = Some(0.54);
        let cycle = compute_viewmodel_pose("awm_338", "optic_pm2_8x", 0, &ctrl, &cat);
        assert_eq!(cycle.anim.clip, ActiveWeaponClip::BoltCycle);
        assert!((cycle.anim.time_s - 0.54).abs() < 1e-4);
        assert!(cycle.eye_lock < 0.25, "eye_lock should relax during bolt cycle");
    }

    #[test]
    fn studio_impulse_starts_each_shot_at_the_visible_pose_and_keeps_aim() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        let body = |s: RecoilSolverState| {
            [
                s.spring_z_m,
                s.spring_pitch_deg,
                s.spring_yaw_deg,
                s.spring_roll_deg,
                s.spring_x_m,
            ]
        };
        for id in [
            "ak12_2023",
            "m4a1_block2",
            "svds",
            "awm_338",
            "glock17",
            "deagle_50",
        ] {
            let def = cat.weapon_def(id).unwrap();
            let mut ctrl = InfantryControlState::default();
            let profile = studio_impulse(&cat, def).unwrap();
            for seq in 1_u32..=3 {
                let prev = ctrl.recoil;
                ctrl.shot_seq = seq;
                ctrl.trigger_recoil_kick(id, &cat, 1.);
                assert_eq!(body(ctrl.recoil), body(prev), "{id} snapped on shot {seq}");
                assert_eq!(ctrl.recoil.camera_pitch_deg, prev.camera_pitch_deg);
                assert_eq!(ctrl.recoil.camera_yaw_deg, prev.camera_yaw_deg);
                assert_eq!(ctrl.recoil.burst_count, seq);
                for _ in 0..4 {
                    ctrl.step_weapon_recoil(profile.peak_time_s / 4., false, false, false, false);
                }
                assert!(ctrl.recoil.camera_pitch_deg > prev.camera_pitch_deg);
                assert!(ctrl.recoil.spring_z_m > 0.02, "{id} has no rear travel");
                assert!(ctrl.recoil.spring_pitch_deg > 2., "{id} has no lift");
                ctrl.step_weapon_recoil(0.032, false, false, false, false);
            }
            for _ in 0..60 {
                ctrl.step_weapon_recoil(0.016, false, false, false, false);
            }
            assert_eq!(body(ctrl.recoil), [0.; 5], "{id} did not settle");
        }
        assert!(studio_impulse(&cat, cat.weapon_def("s0_rift").unwrap()).is_none());
    }

    #[test]
    fn ads_firing_retains_living_recoil_kick_and_pitch() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        for optic in ["", "optic_1p87", "optic_pm2_8x"] {
            let still = compute_viewmodel_pose(
                "ak12_2023",
                optic,
                0,
                &InfantryControlState {
                    ads_progress_01: 1.0,
                    ..Default::default()
                },
                &cat,
            );
            let mut firing_ctrl = InfantryControlState {
                ads_progress_01: 1.0,
                ..Default::default()
            };
            firing_ctrl.trigger_recoil_kick_ex("ak12_2023", &cat, 1.0, false);
            // Measure the model at its crest, after the continuous rise.
            for _ in 0..4 {
                firing_ctrl.step_weapon_recoil(0.014, true, false, false, false);
                firing_ctrl.fire_anim_s += 0.014;
            }
            let firing = compute_viewmodel_pose("ak12_2023", optic, 0, &firing_ctrl, &cat);
            assert!(
                firing.pos_m.z > still.pos_m.z + 0.012,
                "expected living ADS Z blowback for optic={optic}: still={} firing={}",
                still.pos_m.z,
                firing.pos_m.z
            );
            assert!(
                firing.rot_deg.x > still.rot_deg.x + 0.8,
                "expected living ADS pitch kick for optic={optic}: still={} firing={}",
                still.rot_deg.x,
                firing.rot_deg.x
            );
        }
    }

    #[test]
    fn visual_motion_action_supersedes_the_sprint_carry_pose() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        let mut ctrl = InfantryControlState {
            sprint_blend_01: 1.,
            carry_sprint: 1.,
            fire_anim_s: 0.04,
            muzzle_flash_s: 0.07,
            ..Default::default()
        };
        let initial = compute_viewmodel_pose("ak12_2023", "", 0, &ctrl, &cat);
        assert_eq!(initial.muzzle_flash_01, 0.);
        for _ in 0..6 {
            ctrl.blend_carry(true, 1. / 144.);
        }
        assert_eq!(ctrl.sprint_blend_01, 1.);
        let active = compute_viewmodel_pose("ak12_2023", "", 0, &ctrl, &cat);
        assert!(active.muzzle_flash_01 > 0.4);
        assert!(active.rot_deg.y.abs() < 7., "{:?}", active.rot_deg);
    }

    #[test]
    fn ak12_reload_hand_tracks_exit_and_return_without_a_jump() {
        let assets = default_assets_root();
        let cat = ClientWeaponCatalog::load_from_assets(&assets);
        let mut tac_body_sigs = Vec::new();
        for id in ["ak12_2023", "m4a1_block2", "svds", "awm_338"] {
            let set = crate::infantry::anim::load_weapon_animation_set(&assets, id);
            for (name, clip_kind) in [
                ("reload_tactical", ActiveWeaponClip::ReloadTactical),
                ("reload_empty", ActiveWeaponClip::ReloadEmpty),
            ] {
                assert!(
                    set.drives_left_wrist(clip_kind),
                    "{id}.{name} must drive left wrist via authored hand_left_ik"
                );
                let clip = &set.clips[name];
                assert_eq!(
                    clip.length_s,
                    cat.reload_duration(id, name == "reload_empty"),
                    "{id}.{name} length parity"
                );
                let hand = &clip.bones["hand_left_ik"].position;
                assert!(hand.len() >= 12, "{id}.{name}");
                assert!(hand.iter().any(|k| k.value.y < -10.), "{id}.{name}");
                assert_eq!(hand.first().unwrap().value, Vec3::ZERO, "{id}.{name}");
                assert_eq!(hand.last().unwrap().value, Vec3::ZERO, "{id}.{name}");
                assert_eq!(hand.last().unwrap().time_s, clip.length_s, "{id}.{name}");
                assert!(hand.windows(2).all(|p| p[0].time_s < p[1].time_s));

                let right = &clip.bones["hand_right_ik"].position;
                assert!(right.len() >= 6, "{id}.{name} hand_right_ik");
                assert_eq!(right.first().unwrap().value, Vec3::ZERO, "{id}.{name}");
                assert_eq!(right.last().unwrap().value, Vec3::ZERO, "{id}.{name}");
                assert_eq!(right.last().unwrap().time_s, clip.length_s, "{id}.{name}");

                let cam_mid = set.sample_camera_rot_deg(name, clip.length_s * 0.28);
                assert!(cam_mid.is_finite() && cam_mid.length() > 0.1, "{id}.{name} camera");

                if id == "ak12_2023" && name == "reload_empty" {
                    let mut late = hand
                        .iter()
                        .filter(|k| (0.60..0.85).contains(&(k.time_s / clip.length_s)))
                        .peekable();
                    assert!(late.peek().is_some(), "{id}.{name} has no late hand keys");
                    assert!(late.all(|k| k.value.length() > 2.), "{id}.{name}");
                }
                if matches!(id, "svds" | "awm_338") && name == "reload_empty" {
                    // Right hand performs bolt/charging handle cycle while left supports forend.
                    assert!(
                        right.iter().any(|k| k.value.y > 3.0 && k.value.x < -1.5),
                        "{id}.reload_empty right hand must reach bolt/charging handle"
                    );
                }
            }
            // Capture normalized weapon_body peak to guarantee distinct curves per rifle.
            let body = &set.clips["reload_tactical"].bones["weapon_body"].rotation;
            let sig = body
                .iter()
                .map(|k| ((k.value.x * 10.).round() as i32, (k.value.z * 10.).round() as i32))
                .collect::<Vec<_>>();
            assert!(
                !tac_body_sigs.contains(&sig),
                "{id} must have unique reload_tactical weapon_body curve"
            );
            tac_body_sigs.push(sig);
        }
    }

    #[test]
    fn authored_inspection_uses_mesh_hands_and_one_motion_source() {
        let assets = default_assets_root();
        let cat = ClientWeaponCatalog::load_from_assets(&assets);
        for id in [
            "ak12_2023",
            "m4a1_block2",
            "svds",
            "awm_338",
            "glock17",
            "deagle_50",
        ] {
            let mut ctrl = InfantryControlState::default();
            let pose = |c: &InfantryControlState| compute_viewmodel_pose(id, "", 0, c, &cat);
            let idle = pose(&ctrl);
            ctrl.inspect_elapsed_s = Some(0.9);
            let ins = pose(&ctrl);
            assert_eq!(ins.anim.clip, ActiveWeaponClip::Inspect);
            assert_eq!(ins.rot_deg, idle.rot_deg, "{id}: duplicate procedural spin");
            let set = crate::infantry::anim::load_weapon_animation_set(&assets, id);
            let clip = &set.clips["inspect"];
            assert_eq!(
                cat.authored_inspections.get(id),
                Some(&clip.length_s),
                "{id}"
            );
            assert!(clip.length_s > 3.);
            let geo = std::fs::read_to_string(
                assets
                    .join("weapons")
                    .join(id)
                    .join(format!("{id}.geo.json")),
            )
            .unwrap();
            let model = sector0_data::geo::parse_geo_json(&geo).unwrap();
            assert!(model.bones.iter().any(|b| b.poly_mesh.is_some()), "{id}");
            let baked = crate::geo_mesh::bake_geo_model(&model, 32.0);
            for bone in ["hand_left_ik", "hand_right_ik", "weapon_body"] {
                assert!(baked.bone_by_name.contains_key(bone), "{id}/{bone}");
                let keys = &clip.bones[bone].position;
                assert!(keys.len() >= 4);
                assert_eq!(keys.last().unwrap().value, Vec3::ZERO, "{id}/{bone}");
            }
            for i in 0..=32 {
                let mut playback = ins.anim;
                playback.time_s = clip.length_s * i as f32 / 32.0;
                let matrices = crate::infantry::anim::evaluate_weapon_bones(&baked, &set, playback);
                assert!(matrices.iter().all(|m| m.is_finite()), "{id} sample {i}");
            }
        }
    }

    #[test]
    fn verbal_mag_fullness_brackets_match_tarkov_bands() {
        assert_eq!(verbal_mag_fullness(30, 30, true), "МАГАЗИН ПОЛОН");
        assert_eq!(verbal_mag_fullness(22, 30, true), "БОЛЬШЕ ПОЛОВИНЫ");
        assert_eq!(verbal_mag_fullness(15, 30, true), "ОКОЛО ПОЛОВИНЫ");
        assert_eq!(verbal_mag_fullness(8, 30, true), "МЕНЬШЕ ПОЛОВИНЫ");
        assert_eq!(verbal_mag_fullness(2, 30, true), "ПОЧТИ ПУСТ");
        assert_eq!(
            verbal_mag_fullness(0, 30, true),
            "МАГАЗИН ПУСТ (1 В ПАТРОННИКЕ)"
        );
        assert_eq!(verbal_mag_fullness(0, 30, false), "МАГАЗИН ПУСТ");
    }

    #[test]
    fn model_recovering_after_first_frame_returns_to_rest() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        let mut ctrl = InfantryControlState::default();
        let pose = |c: &InfantryControlState| compute_viewmodel_pose("ak12_2023", "", 0, c, &cat);
        let idle = pose(&ctrl);
        ctrl.trigger_recoil_kick("ak12_2023", &cat, 1.0);
        ctrl.step_weapon_recoil(0.016, false, false, false, false);
        ctrl.fire_anim_s = 0.016;
        let lift = pose(&ctrl);
        assert!(lift.rot_deg.x - idle.rot_deg.x > 1.5);
        assert!(lift.pos_m.z - idle.pos_m.z > 0.015);
        for _ in 0..45 {
            ctrl.step_weapon_recoil(0.016, false, false, false, false);
        }
        ctrl.fire_anim_s = 0.75;
        let settled = pose(&ctrl);
        assert!(
            settled.rot_deg.distance(idle.rot_deg) < 0.05,
            "spring should settle back to rest: settled={:?} idle={:?}",
            settled.rot_deg,
            idle.rot_deg
        );
        assert!(
            settled.pos_m.distance(idle.pos_m) < 0.002,
            "position should settle back to rest: settled={:?} idle={:?}",
            settled.pos_m,
            idle.pos_m
        );
    }

    #[test]
    fn viewmodel_pose_centers_on_ads_and_recoil_kicks_rearward() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        let mut ctrl = InfantryControlState::default();
        let hip = compute_viewmodel_pose("ak12_2023", "", 0, &ctrl, &cat);
        assert!(hip.pos_m.x > 0.15);

        ctrl.ads_progress_01 = 1.0;
        let ads = compute_viewmodel_pose("ak12_2023", "optic_1p87", 0, &ctrl, &cat);
        assert!(
            ads.pos_m.x.abs() < 0.02,
            "ADS should align optic horizontally: {:?}",
            ads.pos_m
        );

        ctrl.trigger_recoil_kick("ak12_2023", &cat, 1.0);
        ctrl.step_weapon_recoil(0.016, true, false, false, false);
        let kicked = compute_viewmodel_pose("ak12_2023", "optic_1p87", 0, &ctrl, &cat);
        assert!(kicked.pos_m.z >= ads.pos_m.z);
        assert!(kicked.muzzle_flash_01 > 0.9);
    }

    #[test]
    fn medical_hud_visibility_triggers_only_when_injured() {
        let injured = sample_injured_medical_state();
        assert!(medical_state_should_show_hud(&injured));
        let mut healthy = injured;
        for z in &mut healthy.zones {
            z.hp = z.max_hp;
            z.bleeding = false;
            z.fractured = false;
        }
        assert!(!medical_state_should_show_hud(&healthy));
    }

    #[test]
    fn shotgun_client_handling_cyclic_reload_and_recoil_decoupling() {
        use sector0_protocol::messages::pack_reload_state;
        use sector0_weapons::WeaponCatalog;

        let sg_catalog = WeaponCatalog::load_from_json(include_str!(
            "../../../../assets/weapons/shotgun_test_profile.json"
        ))
        .expect("shotgun test profile");
        let mut cat = ClientWeaponCatalog::default();
        cat.catalog = Some(sg_catalog);
        assert!(cat.is_shotgun("shotgun_compact_test"));
        assert!(cat.is_shotgun("shotgun_heavy_test"));
        assert!(cat.suppresses_clip_recoil("shotgun_heavy_test"));

        // 1) Compact vs heavy shotgun weight feel produces distinct walk/sprint/landing/draw/inertia motion.
        let mut ctrl = InfantryControlState {
            walk_bob_strength: 1.0,
            walk_bob_phase: std::f32::consts::FRAC_PI_2,
            carry_sprint: 0.75,
            sprint_blend_01: 0.75,
            strafe_lean_deg: 2.5,
            landing_dip_m: -0.055,
            draw_elapsed_s: 0.35,
            ..Default::default()
        };
        let idle_c = compute_viewmodel_pose(
            "shotgun_compact_test",
            "",
            0,
            &InfantryControlState::default(),
            &cat,
        );
        let idle_h = compute_viewmodel_pose(
            "shotgun_heavy_test",
            "",
            0,
            &InfantryControlState::default(),
            &cat,
        );
        let move_c = compute_viewmodel_pose("shotgun_compact_test", "", 0, &ctrl, &cat);
        let move_h = compute_viewmodel_pose("shotgun_heavy_test", "", 0, &ctrl, &cat);
        let delta_c = move_c.pos_m.distance(idle_c.pos_m);
        let delta_h = move_h.pos_m.distance(idle_h.pos_m);
        assert!(
            delta_h > delta_c + 0.008,
            "heavy shotgun must carry noticeably more walk/sprint/landing/draw inertia than compact: heavy={delta_h:.4}, compact={delta_c:.4}"
        );

        // Turn inertia in LookLag: heavy shotgun swings wider than compact shotgun.
        let mut lag_c = crate::infantry::sway::LookLag::default();
        let mut lag_h = crate::infantry::sway::LookLag::default();
        let feel_c = cat.handling_feel("shotgun_compact_test");
        let feel_h = cat.handling_feel("shotgun_heavy_test");
        lag_c.update_with_inertia(Some([0.0, 0.0]), 0.016, feel_c.turn_inertia_mult);
        lag_h.update_with_inertia(Some([0.0, 0.0]), 0.016, feel_h.turn_inertia_mult);
        let mut peak_c = 0.0_f32;
        let mut peak_h = 0.0_f32;
        for step in 1..=20 {
            let yaw = step as f32 * 4.0;
            let [yc, _] =
                lag_c.update_with_inertia(Some([yaw, 0.0]), 0.016, feel_c.turn_inertia_mult);
            let [yh, _] =
                lag_h.update_with_inertia(Some([yaw, 0.0]), 0.016, feel_h.turn_inertia_mult);
            peak_c = peak_c.max(yc.abs());
            peak_h = peak_h.max(yh.abs());
        }
        assert!(
            peak_h > peak_c * 1.15,
            "heavy shotgun turn inertia ({peak_h:.3}) must exceed compact ({peak_c:.3})"
        );

        // 2) Cyclic reload clips map cleanly from packed reload_state & loop variation is zero at boundaries.
        ctrl.reload_elapsed_s = 0.25;
        let p_start = compute_viewmodel_pose(
            "shotgun_heavy_test",
            "",
            pack_reload_state(RELOAD_PHASE_CYCLIC_START, 0),
            &ctrl,
            &cat,
        );
        let p_empty = compute_viewmodel_pose(
            "shotgun_heavy_test",
            "",
            pack_reload_state(RELOAD_PHASE_CYCLIC_EMPTY_START, 0),
            &ctrl,
            &cat,
        );
        let p_loop = compute_viewmodel_pose(
            "shotgun_heavy_test",
            "",
            pack_reload_state(RELOAD_PHASE_CYCLIC_LOOP, 3),
            &ctrl,
            &cat,
        );
        let p_end = compute_viewmodel_pose(
            "shotgun_heavy_test",
            "",
            pack_reload_state(RELOAD_PHASE_CYCLIC_END, 3),
            &ctrl,
            &cat,
        );
        let p_cancel = compute_viewmodel_pose(
            "shotgun_heavy_test",
            "",
            pack_reload_state(RELOAD_PHASE_CYCLIC_CANCEL, 3),
            &ctrl,
            &cat,
        );
        assert_eq!(p_start.anim.clip, ActiveWeaponClip::ReloadStart);
        assert_eq!(p_empty.anim.clip, ActiveWeaponClip::ReloadEmptyStart);
        assert_eq!(p_loop.anim.clip, ActiveWeaponClip::ReloadLoop);
        assert_eq!(p_loop.reload_cycle_index, 3);
        assert_eq!(p_end.anim.clip, ActiveWeaponClip::ReloadEnd);
        assert_eq!(p_cancel.anim.clip, ActiveWeaponClip::ReloadCancel);

        // Evaluate actual bone matrices for ReloadLoop variation & suppress_clip_recoil using AK-12 rig.
        let root = default_assets_root();
        let geo_raw =
            std::fs::read_to_string(root.join("weapons/ak12_2023/ak12_2023.geo.json")).unwrap();
        let baked = crate::geo_mesh::bake_geo_model(
            &sector0_data::geo::parse_geo_json(&geo_raw).unwrap(),
            32.0,
        );
        let mut anims = crate::infantry::anim::load_weapon_animation_set(&root, "ak12_2023");
        anims.clips.insert(
            "reload_loop".to_owned(),
            crate::infantry::anim::WeaponAnimClip {
                length_s: 0.50,
                looped: false,
                ..Default::default()
            },
        );
        let wb_idx = baked.bone_by_name["weapon_body"];
        // Boundary continuity: at t=0 and t=0.50 (end of loop) variation is strictly zero!
        let b_loop0_t0 = crate::infantry::anim::evaluate_weapon_bones(
            &baked,
            &anims,
            WeaponAnimPlayback {
                clip: ActiveWeaponClip::ReloadLoop,
                time_s: 0.0,
                reload_cycle_index: 0,
                loop_variation_amp: 0.16,
                ..Default::default()
            },
        );
        let b_loop2_t0 = crate::infantry::anim::evaluate_weapon_bones(
            &baked,
            &anims,
            WeaponAnimPlayback {
                clip: ActiveWeaponClip::ReloadLoop,
                time_s: 0.0,
                reload_cycle_index: 2,
                loop_variation_amp: 0.16,
                ..Default::default()
            },
        );
        let b_loop2_end = crate::infantry::anim::evaluate_weapon_bones(
            &baked,
            &anims,
            WeaponAnimPlayback {
                clip: ActiveWeaponClip::ReloadLoop,
                time_s: 0.50,
                reload_cycle_index: 2,
                loop_variation_amp: 0.16,
                ..Default::default()
            },
        );
        assert_eq!(b_loop0_t0[wb_idx], b_loop2_t0[wb_idx]);
        assert!(b_loop2_t0[wb_idx].abs_diff_eq(b_loop2_end[wb_idx], 1e-5));
        // Mid-loop (t=0.25): repeat 0 and repeat 2 have subtle distinct variation.
        let b_loop0_mid = crate::infantry::anim::evaluate_weapon_bones(
            &baked,
            &anims,
            WeaponAnimPlayback {
                clip: ActiveWeaponClip::ReloadLoop,
                time_s: 0.25,
                reload_cycle_index: 0,
                loop_variation_amp: 0.16,
                ..Default::default()
            },
        );
        let b_loop2_mid = crate::infantry::anim::evaluate_weapon_bones(
            &baked,
            &anims,
            WeaponAnimPlayback {
                clip: ActiveWeaponClip::ReloadLoop,
                time_s: 0.25,
                reload_cycle_index: 2,
                loop_variation_amp: 0.16,
                ..Default::default()
            },
        );
        assert_ne!(b_loop0_mid[wb_idx], b_loop2_mid[wb_idx]);

        // 3) No double recoil: suppress_clip_recoil keeps weapon_body at IDENTITY during Fire clip
        // while RecoilSolverState drives decoupled model/camera/hand-lag kick smoothly (including low FPS dt=0.05 s).
        let fire_suppressed = crate::infantry::anim::evaluate_weapon_bones(
            &baked,
            &anims,
            WeaponAnimPlayback {
                clip: ActiveWeaponClip::Fire,
                time_s: 0.04,
                suppress_clip_recoil: true,
                ..Default::default()
            },
        );
        assert_eq!(fire_suppressed[wb_idx], glam::Mat4::IDENTITY);

        let mut shot_ctrl = InfantryControlState::default();
        shot_ctrl.trigger_recoil_kick("shotgun_heavy_test", &cat, 1.0);
        // Low-FPS 20 Hz step stability check (dt = 0.05 s)
        shot_ctrl.recoil.step(0.05, false, false, false, false);
        let kicked = compute_viewmodel_pose("shotgun_heavy_test", "", 0, &shot_ctrl, &cat);
        assert!(kicked.pos_m.is_finite() && kicked.rot_deg.is_finite());
        assert!(kicked.anim.suppress_clip_recoil);
        assert!(
            kicked.hand_lag_z_m < -0.001 && kicked.hand_lag_pitch_deg < -0.05,
            "shotgun recoil must decouple hand lag behind initial kick: z={}, pitch={}",
            kicked.hand_lag_z_m,
            kicked.hand_lag_pitch_deg
        );
    }

    #[test]
    fn art09_all_nine_collection_models_rigs_clips_and_tarkov_foley() {
        let assets = default_assets_root();
        let cat = ClientWeaponCatalog::load_from_assets(&assets);
        let art_ids = [
            "s0_nocturne",
            "s0_taiga",
            "s0_rift",
            "s0_storm",
            "s0_cinder",
            "s0_slate",
            "s0_ember",
            "s0_dune",
            "s0_ochre",
        ];

        // 1) All 9 s0_* models: s0_art_v3 marker, required bones, authored inspect (single motion source),
        //    pixel_round hidden outside reload on cyclic models, and panel rigs without duplicate motion.
        for id in art_ids {
            assert!(cat.weapon_def(id).is_some(), "missing catalog def for {id}");
            assert!(cat.render_spec(id).is_some(), "missing render spec for {id}");
            let geo_raw = std::fs::read_to_string(
                assets.join(format!("weapons/{id}/{id}.geo.json")),
            )
            .unwrap();
            let model = sector0_data::geo::parse_geo_json(&geo_raw).unwrap();
            let baked = crate::geo_mesh::bake_geo_model(&model, 32.0);
            assert!(baked.bone_by_name.contains_key("s0_art_v3"), "{id} missing s0_art_v3");
            for b in ["weapon_body", "hand_left_ik", "hand_right_ik", "handguard", "pistol_grip"] {
                assert!(baked.bone_by_name.contains_key(b), "{id} missing {b}");
            }
            let set = crate::infantry::anim::load_weapon_animation_set(&assets, id);
            assert!(cat.authored_inspections.contains_key(id), "{id} missing authored inspect");
            let mut ctrl = InfantryControlState::default();
            let idle = compute_viewmodel_pose(id, "", 0, &ctrl, &cat);
            ctrl.inspect_elapsed_s = Some(1.0);
            let ins = compute_viewmodel_pose(id, "", 0, &ctrl, &cat);
            assert_eq!(ins.anim.clip, ActiveWeaponClip::Inspect);
            assert_eq!(ins.rot_deg, idle.rot_deg, "{id} inspect duplicate procedural spin");

            if matches!(id, "s0_nocturne" | "s0_taiga" | "s0_rift") {
                assert!(cat.is_shotgun(id), "{id} must be shotgun");
                let px_idx = baked.bone_by_name["pixel_round"];
                let idle_bones = crate::infantry::anim::evaluate_weapon_bones(
                    &baked,
                    &set,
                    WeaponAnimPlayback::default(),
                );
                assert!(
                    idle_bones[px_idx].x_axis.truncate().length() < 0.001,
                    "{id} pixel_round must be hidden in idle"
                );
                // Cyclic stage seams: end of reload_start == start of reload_loop == end of reload_loop
                let start_clip = &set.clips["reload_start"];
                let loop_clip = &set.clips["reload_loop"];
                let b_start_end = crate::infantry::anim::evaluate_weapon_bones(
                    &baked,
                    &set,
                    WeaponAnimPlayback {
                        clip: ActiveWeaponClip::ReloadStart,
                        time_s: start_clip.length_s,
                        ..Default::default()
                    },
                );
                let b_loop_0 = crate::infantry::anim::evaluate_weapon_bones(
                    &baked,
                    &set,
                    WeaponAnimPlayback {
                        clip: ActiveWeaponClip::ReloadLoop,
                        time_s: 0.0,
                        ..Default::default()
                    },
                );
                let b_loop_end = crate::infantry::anim::evaluate_weapon_bones(
                    &baked,
                    &set,
                    WeaponAnimPlayback {
                        clip: ActiveWeaponClip::ReloadLoop,
                        time_s: loop_clip.length_s,
                        ..Default::default()
                    },
                );
                let hl = baked.bone_by_name["hand_left_ik"];
                assert!(
                    (b_start_end[hl].w_axis - b_loop_0[hl].w_axis).length() < 1e-3,
                    "{id} reload_start -> reload_loop seam mismatch"
                );
                assert!(
                    (b_loop_0[hl].w_axis - b_loop_end[hl].w_axis).length() < 1e-3,
                    "{id} reload_loop seam mismatch"
                );
            }
        }

        // 2) s0_rift fire / fire_ads / fire_last_round clip selection & rift_a / rift_b Tarkov cues.
        let mut rift_ctrl = InfantryControlState::default();
        rift_ctrl.fire_anim_s = 0.05;
        rift_ctrl.fire_anim_is_last_round = true;
        let last_pose = compute_viewmodel_pose("s0_rift", "", 0, &rift_ctrl, &cat);
        assert_eq!(last_pose.anim.clip, ActiveWeaponClip::FireLastRound);
        assert!(rift_ctrl.schedule_clip_foley(7, "s0_rift", "fire_last_round", &cat, false));
        assert_eq!(rift_ctrl.action_foley_queue.len(), 2);
        assert_eq!(rift_ctrl.action_foley_queue[0].event, "rift_a");
        assert_eq!(rift_ctrl.action_foley_queue[1].event, "rift_b");
        assert!(rift_ctrl.action_foley_queue[0].from_profile);

        // 3) Peak-window timing math + per-(actor, weapon, event) round-robin + cancel + missing file warn-once.
        let mut foley_ctrl = InfantryControlState::default();
        assert!(foley_ctrl.schedule_clip_foley(1, "ak12_2023", "reload_tactical", &cat, true));
        let first_mag_out = foley_ctrl
            .reload_foley_queue
            .iter()
            .find(|c| c.event == "mag_out")
            .unwrap()
            .clone();
        let ak_bank = cat.foley_event_bank("ak12_2023", "mag_out").unwrap();
        let cue_t = cat
            .clip_cues("ak12_2023", "reload_tactical")
            .iter()
            .find(|(_, e)| e == "mag_out")
            .unwrap()
            .0;
        let expected_start = (cue_t - ak_bank.variants[0].peak_window_ms * 0.001).max(0.0);
        assert!(
            (first_mag_out.start_s - expected_start).abs() < 1e-4,
            "legacy peak offset mismatch: got={} expected={}",
            first_mag_out.start_s,
            expected_start
        );

        // Repeat on same actor -> alternates to variant 1; different actor starts independently at variant 0.
        assert!(foley_ctrl.schedule_clip_foley(1, "ak12_2023", "reload_tactical", &cat, true));
        let second_mag_out = foley_ctrl
            .reload_foley_queue
            .iter()
            .find(|c| c.event == "mag_out")
            .unwrap()
            .relative_path
            .clone();
        assert_ne!(first_mag_out.relative_path, second_mag_out);

        assert!(foley_ctrl.schedule_clip_foley(2, "ak12_2023", "reload_tactical", &cat, true));
        let other_actor_mag_out = foley_ctrl
            .reload_foley_queue
            .iter()
            .find(|c| c.event == "mag_out")
            .unwrap()
            .relative_path
            .clone();
        assert_eq!(first_mag_out.relative_path, other_actor_mag_out);

        // All referenced Tarkov audio files in weapon_foley_bank.json exist on disk!
        for (wid, evs) in &cat.foley_bank.weapons {
            for (ev, bank) in evs {
                for v in &bank.variants {
                    assert!(
                        cat.sounds_root.join(&v.file).is_file(),
                        "missing Tarkov audio file for {wid}.{ev}: {}",
                        v.file
                    );
                }
            }
        }

        // Cancel drops remaining unplayed cues; missing file warns once and skips without panicking.
        foley_ctrl.reload_foley_queue.clear();
        foley_ctrl.reload_foley_queue.push(ScheduledFoleyCue {
            start_s: 0.1,
            relative_path: "weapon/tarkov_art09/does_not_exist.ogg".to_owned(),
            event: "mag_out".to_owned(),
            from_profile: true,
            fired: false,
        });
        let due_missing = foley_ctrl.collect_due_foley(0.5, true, &cat.sounds_root, true);
        assert!(due_missing.is_empty());
        assert!(foley_ctrl
            .missing_foley_warned
            .contains("weapon/tarkov_art09/does_not_exist.ogg"));
    }

    #[test]
    fn ads_wobble_keeps_stationary_sight_steady_and_sways_proportionally_when_unstable() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        let still_ctrl = InfantryControlState {
            ads_progress_01: 1.0,
            breath_phase_s: 0.42,
            ads_wobble_01: 0.0,
            ..Default::default()
        };
        let still_pose = compute_viewmodel_pose("ak12_2023", "optic_1p87", 0, &still_ctrl, &cat);

        // Jumping / moving dispersion model produces non-zero `ads_wobble_01` -> visible 3D sight sway.
        let disp = sector0_weapons::WeaponDispersionModel::evaluate(
            &sector0_weapons::WeaponDispersionInput {
                ads_01: 1.0,
                speed_mps: 4.3,
                steady_ground_ticks: 0,
                ..Default::default()
            },
        );
        assert!(disp.ads_wobble_01 > 0.5);
        let wobble_ctrl = InfantryControlState {
            ads_progress_01: 1.0,
            breath_phase_s: 0.42,
            ads_wobble_01: disp.ads_wobble_01,
            ..Default::default()
        };
        let wobble_pose = compute_viewmodel_pose("ak12_2023", "optic_1p87", 0, &wobble_ctrl, &cat);
        assert!(wobble_pose.pos_m.is_finite() && wobble_pose.rot_deg.is_finite());
        assert!(
            wobble_pose.rot_deg.distance(still_pose.rot_deg) > 0.4,
            "expected visible ADS sight wobble: still={:?} wobble={:?}",
            still_pose.rot_deg,
            wobble_pose.rot_deg
        );
    }

    #[test]
    fn shouldered_rifle_ads_braces_forward_of_near_plane_and_centers_sight() {
        let assets = default_assets_root();
        let cat = ClientWeaponCatalog::load_from_assets(&assets);
        let ads_ctrl = InfantryControlState {
            ads_progress_01: 1.0,
            ..Default::default()
        };
        for id in ["s0_cinder", "s0_slate", "s0_ember", "s0_dune", "s0_ochre"] {
            let rs = cat.render_spec(id).unwrap();
            let scale = weapon_1p_scale(id, &cat);
            let inv_u = scale / rs.units_per_meter.max(1.0);
            let iron_pose = compute_viewmodel_pose(id, "", 0, &ads_ctrl, &cat);
            assert!(iron_pose.pos_m.is_finite() && iron_pose.rot_deg.is_finite());

            let iron_u = cat.iron_eye_anchor(id).unwrap_or(rs.ads_iron_eye_offset_u);
            let iron_rot = glam::Quat::from_euler(
                glam::EulerRot::YXZ,
                iron_pose.rot_deg.y.to_radians(),
                iron_pose.rot_deg.x.to_radians(),
                iron_pose.rot_deg.z.to_radians(),
            );
            let iron_cam = iron_pose.pos_m
                + iron_rot * Vec3::new(-iron_u[0] * inv_u, iron_u[1] * inv_u, iron_u[2] * inv_u);
            assert!(
                iron_cam.x.abs() < 0.002 && iron_cam.y.abs() < 0.002,
                "{id} iron sight line must stay centered on firing ray: {iron_cam:?}"
            );

            let geo_raw =
                std::fs::read_to_string(assets.join(format!("weapons/{id}/{id}.geo.json")))
                    .unwrap();
            let baked = crate::geo_mesh::bake_geo_model(
                &sector0_data::geo::parse_geo_json(&geo_raw).unwrap(),
                32.0,
            );
            for bone in ["stock", "receiver"] {
                let bone_idx = baked.bone_by_name[bone] as u32;
                let max_z_m = baked
                    .vertices
                    .iter()
                    .filter(|v| v.bone_idx == bone_idx)
                    .map(|v| v.pos[2])
                    .fold(f32::NEG_INFINITY, f32::max);
                let rear_cam_z = iron_pose.pos_m.z + max_z_m * scale;
                assert!(
                    rear_cam_z < -0.03,
                    "{id} {bone} rear clips camera near plane in ADS: rear_cam_z={rear_cam_z:.4}"
                );
            }

            // 1x optic stays centered and keeps receiver well forward of near plane.
            let optic_pose = compute_viewmodel_pose(id, "optic_1p87", 0, &ads_ctrl, &cat);
            let opt_anchor = cat.optic_eye_anchor("optic_1p87").unwrap();
            let opt_rot = glam::Quat::from_euler(
                glam::EulerRot::YXZ,
                optic_pose.rot_deg.y.to_radians(),
                optic_pose.rot_deg.x.to_radians(),
                optic_pose.rot_deg.z.to_radians(),
            );
            let opt_cam = optic_pose.pos_m
                + opt_rot
                    * Vec3::new(
                        -(rs.anchors.slot_optic[0] + opt_anchor[0]) * inv_u,
                        (rs.anchors.slot_optic[1] + opt_anchor[1]) * inv_u,
                        (rs.anchors.slot_optic[2] + opt_anchor[2]) * inv_u,
                    );
            assert!(
                opt_cam.x.abs() < 0.002 && opt_cam.y.abs() < 0.002,
                "{id} 1x optic sight line must stay centered: {opt_cam:?}"
            );
            let recv_idx = baked.bone_by_name["receiver"] as u32;
            let recv_max_z = baked
                .vertices
                .iter()
                .filter(|v| v.bone_idx == recv_idx)
                .map(|v| v.pos[2])
                .fold(f32::NEG_INFINITY, f32::max);
            assert!(
                optic_pose.pos_m.z + recv_max_z * scale < -0.03,
                "{id} receiver clips near plane with 1x optic"
            );
        }
    }

    #[test]
    fn s0_rifles_align_iron_sights_and_control_first_shot_recoil() {
        let assets = default_assets_root();
        let cat = ClientWeaponCatalog::load_from_assets(&assets);
        for id in ["s0_cinder", "s0_slate", "s0_ember", "s0_dune", "s0_ochre"] {
            let iron_u = cat.iron_eye_anchor(id).unwrap();
            let rs = cat.render_spec(id).unwrap();
            assert!(
                iron_u[1] <= 4.32 && iron_u[1] >= 4.20,
                "{id} sight_iron_aim Y must align with front sight post (<= 4.32 u): {}",
                iron_u[1]
            );
            assert!(
                (iron_u[1] - rs.ads_iron_eye_offset_u[1]).abs() < 1e-4,
                "{id} sector0 ads_iron_eye_offset_u must match geo sight_iron_aim"
            );

            let mut ctrl = InfantryControlState {
                ads_progress_01: 1.0,
                ..Default::default()
            };
            let rest = compute_viewmodel_pose(id, "", 0, &ctrl, &cat);
            ctrl.trigger_recoil_kick_ex(id, &cat, 1.0, false);
            let peak_t = cat
                .weapon_def(id)
                .and_then(|d| d.visual_recoil)
                .map_or(0.045, |vr| vr.peak_time_s);
            ctrl.step_weapon_recoil(peak_t, true, false, false, false);
            assert!(
                ctrl.recoil.camera_pitch_deg > 0.5 && ctrl.recoil.camera_pitch_deg < 1.6,
                "{id} first-shot camera climb out of rifle band: {}",
                ctrl.recoil.camera_pitch_deg
            );
            let peak = compute_viewmodel_pose(id, "", 0, &ctrl, &cat);
            let pitch_delta = peak.rot_deg.x - rest.rot_deg.x;
            assert!(
                pitch_delta > 0.4 && pitch_delta < 1.8,
                "{id} ADS first-shot barrel pitch lift must track aim point: {pitch_delta:.3} deg"
            );
            assert!(
                peak.pos_m.z > rest.pos_m.z + 0.015,
                "{id} ADS recoil must drive cleanly rearward into shoulder"
            );
        }
    }

    #[test]
    fn customize_blend_transitions_continuously_without_snap_and_frames_slots() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        let idle = compute_viewmodel_pose("s0_ochre", "", 0, &InfantryControlState::default(), &cat);
        let mut prev = compute_viewmodel_pose(
            "s0_ochre",
            "",
            0,
            &InfantryControlState {
                customize_open: true,
                customize_blend_01: 0.0,
                customize_slot: 0,
                ..Default::default()
            },
            &cat,
        );
        assert_eq!(prev.pos_m, idle.pos_m);
        assert_eq!(prev.rot_deg, idle.rot_deg);

        for step in 1..=20 {
            let ctrl = InfantryControlState {
                customize_open: true,
                customize_blend_01: step as f32 / 20.0,
                customize_slot: 0,
                ..Default::default()
            };
            let next = compute_viewmodel_pose("s0_ochre", "", 0, &ctrl, &cat);
            assert!(next.pos_m.is_finite() && next.rot_deg.is_finite());
            assert!(
                next.pos_m.distance(prev.pos_m) < 0.04,
                "customize position jump at step {step}: {}",
                next.pos_m.distance(prev.pos_m)
            );
            assert!(
                next.rot_deg.distance(prev.rot_deg) < 5.0,
                "customize rotation jump at step {step}: {}",
                next.rot_deg.distance(prev.rot_deg)
            );
            prev = next;
        }
        assert!(prev.rot_deg.y > 30.0, "expected side-presented customize pose: {:?}", prev.rot_deg);

        let slot_poses: Vec<(Vec3, Vec3)> = (0..=4)
            .map(|slot| {
                let p = compute_viewmodel_pose(
                    "s0_ochre",
                    "",
                    0,
                    &InfantryControlState {
                        customize_open: true,
                        customize_blend_01: 1.0,
                        customize_slot: slot,
                        ..Default::default()
                    },
                    &cat,
                );
                assert!(p.pos_m.is_finite() && p.rot_deg.is_finite());
                (p.pos_m, p.rot_deg)
            })
            .collect();
        for i in 0..slot_poses.len() {
            for j in (i + 1)..slot_poses.len() {
                assert_ne!(slot_poses[i], slot_poses[j], "slots {i} and {j} must frame distinctly");
            }
        }
    }

    #[test]
    fn attachment_stats_propagate_into_recoil_and_ads_duration() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        let bare = [String::new(), String::new(), String::new(), String::new(), String::new()];
        let modded = [
            "optic_acog_ta31".to_owned(),
            "muzzle_ak12_suppressor".to_owned(),
            String::new(),
            String::new(),
            String::new(),
        ];
        let bare_stats = compute_effective_weapon_stats("ak12_2023", &bare, TacticalMode::Off, &cat);
        let mod_stats =
            compute_effective_weapon_stats("ak12_2023", &modded, TacticalMode::Off, &cat);
        assert!(mod_stats.recoil_v_mult < bare_stats.recoil_v_mult);
        assert!(mod_stats.ergo < bare_stats.ergo);
        assert!(mod_stats.suppressed && !bare_stats.suppressed);

        let ads_bare = compute_ads_duration_s("ak12_2023", &bare_stats, &cat, 1.0, 1.0);
        let ads_mod = compute_ads_duration_s("ak12_2023", &mod_stats, &cat, 1.0, 1.0);
        assert!(
            ads_mod > ads_bare + 0.04,
            "ACOG + suppressor ergo penalty must slow ADS duration: bare={ads_bare:.3} mod={ads_mod:.3}"
        );

        let mut c_bare = InfantryControlState::default();
        let mut c_mod = InfantryControlState::default();
        c_bare.trigger_recoil_kick_with_stats("ak12_2023", &cat, 1.0, &bare_stats);
        c_mod.trigger_recoil_kick_with_stats("ak12_2023", &cat, 1.0, &mod_stats);
        c_bare.step_weapon_recoil(0.042, false, false, false, false);
        c_mod.step_weapon_recoil(0.042, false, false, false, false);
        assert!(
            c_mod.recoil.camera_pitch_deg < c_bare.recoil.camera_pitch_deg * 0.95,
            "suppressor recoil_v_mult must reduce shot kick: bare={} mod={}",
            c_bare.recoil.camera_pitch_deg,
            c_mod.recoil.camera_pitch_deg
        );
    }

    #[test]
    fn bolt_kick_holds_open_when_bolt_locked_open_on_bho_rifles() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        let mut m4 = InfantryControlState {
            bolt_locked_open: true,
            fire_anim_s: 1.0,
            ..Default::default()
        };
        let locked_pose = compute_viewmodel_pose("m4a1_block2", "", 0, &m4, &cat);
        assert!(
            locked_pose.bolt_kick_m >= 0.088 && locked_pose.anim.bolt_kick_m >= 0.088,
            "M4A1 with has_bolt_hold_open must hold bolt rearward at 0.088 m: {}",
            locked_pose.bolt_kick_m
        );
        // During dry reload, reload clip owns bolt motion.
        let reload_pose = compute_viewmodel_pose("m4a1_block2", "", RELOAD_PHASE_DRY, &m4, &cat);
        assert!(reload_pose.bolt_kick_m < 0.01);

        // AK-12 (`has_bolt_hold_open == false`) does not hold bolt open when empty.
        let ak_pose = compute_viewmodel_pose("ak12_2023", "", 0, &m4, &cat);
        assert_eq!(ak_pose.bolt_kick_m, 0.0);

        m4.bolt_locked_open = false;
        let closed_pose = compute_viewmodel_pose("m4a1_block2", "", 0, &m4, &cat);
        assert_eq!(closed_pose.bolt_kick_m, 0.0);
    }

    #[test]
    fn two_stage_obstruction_transitions_high_ready_and_side_tuck_smoothly() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        let idle_rifle =
            compute_viewmodel_pose("ak12_2023", "", 0, &InfantryControlState::default(), &cat);

        // Stage 1: Retracted (obstruction <= 0.40) bumps once and retracts without entering Stage 2.
        let mut rifle = InfantryControlState::default();
        let mut bumps = 0u32;
        for _ in 0..20 {
            if rifle.step_obstruction(0.32, 1.2, false, 0.016) {
                bumps += 1;
            }
        }
        assert_eq!(bumps, 1, "barrel bump must trigger once on initial wall touch");
        assert_eq!(rifle.obstruction_pose, ObstructionPose::Retracted);
        assert!(rifle.obstruction_stage2_01 < 0.05);

        // Stage 2 (HighReady): obstruction > 0.40 with >= 0.45 m overhead clearance raises barrel sharply.
        for _ in 0..35 {
            rifle.step_obstruction(0.85, 1.2, false, 0.016);
        }
        assert_eq!(rifle.obstruction_pose, ObstructionPose::HighReady);
        assert!(rifle.obstruction_stage2_01 > 0.85);
        assert!(rifle.obstruction_side_tuck_01 < 0.15);
        let high_ready = compute_viewmodel_pose("ak12_2023", "", 0, &rifle, &cat);
        assert!(
            high_ready.rot_deg.x > idle_rifle.rot_deg.x + 25.0,
            "HighReady must raise muzzle pitch: {:?}",
            high_ready.rot_deg
        );

        // Stage 2 (SideTuck): compact/pistol or low ceiling tucks weapon sideways.
        let mut pistol = InfantryControlState::default();
        let idle_pistol = compute_viewmodel_pose("glock17", "", 0, &pistol, &cat);
        for _ in 0..35 {
            pistol.step_obstruction(0.85, 1.2, true, 0.016);
        }
        assert_eq!(pistol.obstruction_pose, ObstructionPose::SideTuck);
        assert!(pistol.obstruction_stage2_01 > 0.85);
        assert!(pistol.obstruction_side_tuck_01 > 0.85);
        let side_tuck = compute_viewmodel_pose("glock17", "", 0, &pistol, &cat);
        assert!(
            side_tuck.rot_deg.y > idle_pistol.rot_deg.y + 25.0,
            "SideTuck must yaw weapon sideways: {:?}",
            side_tuck.rot_deg
        );
    }

    #[test]
    fn lean_spring_and_viewmodel_counter_cant_are_symmetric_and_smooth() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        let mut left = InfantryControlState::default();
        let mut right = InfantryControlState::default();
        for _ in 0..30 {
            left.step_lean_spring(-1.0, 0.016);
            right.step_lean_spring(1.0, 0.016);
        }
        assert!(left.lean_01 < -0.85 && right.lean_01 > 0.85);
        assert!((left.lean_01 + right.lean_01).abs() < 1e-4);

        let idle = compute_viewmodel_pose("ak12_2023", "", 0, &InfantryControlState::default(), &cat);
        // The lean spring still runs at a wall, but the camera can be fully blocked.
        let blocked = compute_viewmodel_pose("ak12_2023", "", 0, &right, &cat);
        assert!(blocked.pos_m.distance(idle.pos_m) < 1e-5);
        assert!(blocked.rot_deg.distance(idle.rot_deg) < 1e-5);
        left.eff_lean_01 = left.lean_01;
        right.eff_lean_01 = right.lean_01;
        let p_left = compute_viewmodel_pose("ak12_2023", "", 0, &left, &cat);
        let p_right = compute_viewmodel_pose("ak12_2023", "", 0, &right, &cat);
        assert!(p_right.rot_deg.z > idle.rot_deg.z + 3.0);
        assert!(p_left.rot_deg.z < idle.rot_deg.z - 3.0);
        assert!(((p_right.rot_deg.z - idle.rot_deg.z) + (p_left.rot_deg.z - idle.rot_deg.z)).abs() < 0.05);
    }

    #[test]
    fn breath_sway_deg_drives_ads_sway_and_damps_on_hold_breath() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        let mut free = InfantryControlState {
            ads_progress_01: 1.0,
            ..Default::default()
        };
        let mut held = InfantryControlState {
            ads_progress_01: 1.0,
            hold_breath_active: true,
            ..Default::default()
        };
        let rest = compute_viewmodel_pose("awm_338", "optic_pm2_8x", 0, &free, &cat);
        for _ in 0..60 {
            free.recoil.step(0.02, true, false, false, false);
            held.recoil.step(0.02, true, true, false, false);
        }
        assert!(free.recoil.breath_sway_deg[0].abs() > 0.05);
        let p_free = compute_viewmodel_pose("awm_338", "optic_pm2_8x", 0, &free, &cat);
        let p_held = compute_viewmodel_pose("awm_338", "optic_pm2_8x", 0, &held, &cat);
        let delta_free = (p_free.rot_deg - rest.rot_deg).length();
        let delta_held = (p_held.rot_deg - rest.rot_deg).length();
        assert!(
            delta_free > 0.05 && delta_held < delta_free * 0.35,
            "hold-breath must strongly damp breath_sway_deg in ADS: free={delta_free:.4} held={delta_held:.4}"
        );
    }

    #[test]
    fn tactile_micro_animations_and_class_sprint_out_behave_distinctly() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        let idle = compute_viewmodel_pose("ak12_2023", "", 0, &InfantryControlState::default(), &cat);

        // Dry-fire micro-jerk + selector lever blend + mag-check receiver tilt.
        let dry = InfantryControlState {
            dry_fire_anim_s: Some(0.03),
            fire_selector_t: 0.42,
            ..Default::default()
        };
        let p_dry = compute_viewmodel_pose("ak12_2023", "", 0, &dry, &cat);
        assert!(p_dry.rot_deg.distance(idle.rot_deg) > 0.5);
        assert_eq!(p_dry.anim.fire_selector_t, Some(0.42));

        let mc = InfantryControlState {
            mag_check_elapsed_s: Some(0.40),
            ..Default::default()
        };
        let p_mc = compute_viewmodel_pose("ak12_2023", "", 0, &mc, &cat);
        assert!(p_mc.rot_deg.z < idle.rot_deg.z - 20.0);

        // Class-based sprint-out: pistol exits sprint carry noticeably faster than sniper.
        let mut pistol = InfantryControlState {
            sprint_blend_01: 0.0,
            carry_sprint: 1.0,
            ..Default::default()
        };
        let mut sniper = InfantryControlState {
            sprint_blend_01: 0.0,
            carry_sprint: 1.0,
            ..Default::default()
        };
        for _ in 0..8 {
            pistol.blend_carry_for_class(false, 0.016, 1.0, WeaponClass::Pistol);
            sniper.blend_carry_for_class(false, 0.016, 1.0, WeaponClass::Sniper);
        }
        assert!(
            pistol.carry_sprint < sniper.carry_sprint - 0.05,
            "pistol must exit sprint carry faster than sniper: pistol={} sniper={}",
            pistol.carry_sprint,
            sniper.carry_sprint
        );
    }

    #[test]
    fn toast_stack_deduplicates_and_caps_at_three() {
        let mut inf = InfantryControlState::default();
        inf.push_toast("ЩЕЛЧОК — ПУСТО", [1.0, 0.35, 0.28, 1.0], ToastKind::Warning, ToastIcon::Ammo);
        assert_eq!(inf.toasts.len(), 1);
        assert_eq!(inf.toasts[0].repeat_count, 1);
        assert_eq!(inf.toasts[0].pulse_t, 0.0);

        inf.push_toast("ЩЕЛЧОК — ПУСТО", [1.0, 0.35, 0.28, 1.0], ToastKind::Warning, ToastIcon::Ammo);
        assert_eq!(inf.toasts.len(), 1);
        assert_eq!(inf.toasts[0].repeat_count, 2);
        assert_eq!(inf.toasts[0].pulse_t, 1.0);

        inf.show_toast("ПНВ: ВКЛ", [0.35, 1.0, 0.55, 1.0]);
        assert_eq!(inf.toasts.last().unwrap().kind, ToastKind::Mode);
        assert_eq!(inf.toasts.last().unwrap().icon, ToastIcon::Nvg);

        inf.push_toast("РЕЖИМ: АВТО", [0.95, 0.78, 0.30, 1.0], ToastKind::Mode, ToastIcon::FireMode);
        inf.push_toast("МАГАЗИН ПОЛОН", [0.92, 0.96, 0.90, 1.0], ToastKind::Info, ToastIcon::Ammo);
        assert_eq!(inf.toasts.len(), 3);
        assert_eq!(inf.toasts[0].text, "ПНВ: ВКЛ");
        assert_eq!(inf.toasts[2].text, "МАГАЗИН ПОЛОН");
    }

    #[test]
    fn med_inspect_layout_fits_in_bounds_across_resolutions() {
        let check_rect = |r: [f32; 4], w: f32, h: f32, label: &str| {
            assert!(r.iter().all(|v| v.is_finite()), "{label} non-finite at {w}x{h}: {r:?}");
            assert!(
                r[2] > 0.0 && r[3] > 0.0,
                "{label} degenerate at {w}x{h}: {r:?}"
            );
            assert!(
                r[0] >= -0.01 && r[1] >= -0.01 && r[0] + r[2] <= w + 0.01 && r[1] + r[3] <= h + 0.01,
                "{label} out of bounds at {w}x{h}: {r:?}"
            );
        };
        for (w, h) in [
            (320.0, 240.0),
            (640.0, 360.0),
            (1280.0, 720.0),
            (1920.0, 1080.0),
            (2520.0, 1080.0),
        ] {
            let l = compute_med_inspect_layout(w, h);
            assert!(l.scale.is_finite() && l.scale > 0.0);
            check_rect(l.panel, w, h, "panel");
            check_rect(l.pip, w, h, "pip");
            check_rect(l.vitals, w, h, "vitals");
            check_rect(l.held_strip, w, h, "held_strip");
            for (i, r) in l.zone_rows.iter().enumerate() {
                check_rect(*r, w, h, &format!("zone_row[{i}]"));
            }
            for (i, r) in l.pip_zone_rects.iter().enumerate() {
                check_rect(*r, w, h, &format!("pip_zone[{i}]"));
            }
        }
    }

    #[test]
    fn customize_inspection_spring_orbit_parallax_and_kick_converge() {
        let mut inf = InfantryControlState::default();
        inf.customize_open = true;
        inf.customize_slot = 0;
        inf.step_customize_inspection(0.016, true, Some(Vec2::new(1.0, -1.0)), true, Vec2::new(500.0, -500.0));
        assert!((inf.customize_orbit_yaw_deg - 22.0).abs() < 1e-4);
        assert!((inf.customize_orbit_pitch_deg + 14.0).abs() < 1e-4);

        inf.customize_slot = 3;
        inf.trigger_customize_kick();
        assert_eq!(inf.customize_kick_01, 1.0);
        let (target_pos, target_rot) = customize_slot_target_pose(3);
        for _ in 0..90 {
            inf.step_customize_inspection(0.016, true, Some(Vec2::new(1.0, 0.0)), false, Vec2::ZERO);
        }
        assert!(inf.customize_pose_pos.distance(target_pos) < 0.002);
        assert!(inf.customize_pose_rot.distance(target_rot) < 0.15);
        assert!(inf.customize_orbit_yaw_deg.abs() < 0.05);
        assert!(inf.customize_orbit_pitch_deg.abs() < 0.05);
        assert!(inf.customize_cursor_parallax.x > 2.2);
        assert_eq!(inf.customize_kick_01, 0.0);
    }

    #[test]
    fn traversal_actions_do_not_share_a_single_drop_and_recover_exactly() {
        let catalog = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        for id in ["s0_taiga", "svds", "m4a1_block2", "ak12_2023", "glock17"] {
            let ctrl = InfantryControlState::default();
            let rest = compute_viewmodel_pose(id, "", 0, &ctrl, &catalog);
            let at = |kind: ParkourActionKind, f: f32| {
                let mut ctrl = InfantryControlState::default();
                ctrl.parkour = Some(ActiveParkourAction {
                    kind,
                    elapsed_s: f * kind.duration_s(),
                    duration_s: kind.duration_s(),
                    ledge: None,
                    palms: [glam::DVec3::ZERO; 2],
                    confirmed: true,
                });
                compute_viewmodel_pose(id, "", 0, &ctrl, &catalog)
            };
            let lift = at(ParkourActionKind::Vault1B, 0.4);
            let low = at(ParkourActionKind::Mantle1B, 0.4);
            let high = at(ParkourActionKind::Climb2B, 0.4);
            assert!(
                low.pos_m.y > high.pos_m.y + 0.2 && lift.rot_deg.x > low.rot_deg.x + 5.,
                "{id}"
            );
            for kind in [
                ParkourActionKind::Vault1B,
                ParkourActionKind::Mantle1B,
                ParkourActionKind::Climb2B,
            ] {
                for f in [0., 1.] {
                    let end = at(kind, f);
                    assert!(
                        end.pos_m.abs_diff_eq(rest.pos_m, 0.0001)
                            && end.rot_deg.abs_diff_eq(rest.rot_deg, 0.0001)
                    );
                }
            }
        }
    }

    #[test]
    fn parkour_advance_paces_climb_and_vault_when_feet_cross_past_lip() {
        let mid = glam::DVec3::new(0.5, 2.0, -13.15);
        let span = glam::DVec3::new(0.28, 0.0, 0.0); // facing -Z
        let mut climb = ActiveParkourAction {
            kind: ParkourActionKind::Climb2B,
            elapsed_s: 0.50,
            duration_s: ParkourActionKind::Climb2B.duration_s(),
            ledge: None,
            palms: [mid + span, mid - span],
            confirmed: true,
        };
        // Still climbing below the lip -> normal 1x step.
        assert!(climb.advance(Some(glam::DVec3::new(0.5, 1.5, -12.7)), 0.05));
        assert!((climb.elapsed_s - 0.55).abs() < 1e-4);
        // Even when the feet reach the roof early, the palms release at the same pace.
        assert!(climb.advance(Some(glam::DVec3::new(0.5, 2.0, -13.65)), 0.05));
        assert!((climb.elapsed_s - 0.60).abs() < 1e-4);

        let mut vault = ActiveParkourAction {
            kind: ParkourActionKind::Vault1B,
            elapsed_s: 0.35,
            duration_s: ParkourActionKind::Vault1B.duration_s(),
            ledge: None,
            palms: [
                glam::DVec3::new(0.78, 1.0, -13.15),
                glam::DVec3::new(0.22, 1.0, -13.15),
            ],
            confirmed: false,
        };
        // Sprinting past the barrier cannot skip the whole landing.
        assert!(vault.advance(Some(glam::DVec3::new(0.5, 0.0, -14.80)), 0.05));
        assert!((vault.elapsed_s - 0.40).abs() < 1e-4);
    }

    #[test]
    fn roll_peak_tucks_firearm_low_to_chest_and_stow_duration_scales_cleanly() {
        let catalog = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        let idle = InfantryControlState {
            draw_elapsed_s: 2.0,
            fire_anim_s: 2.0,
            ..Default::default()
        };
        let rest_pose = compute_viewmodel_pose("m4a1_block2", "", 0, &idle, &catalog);

        let mut roll = super::super::roll::Roll::from_input(Vec3::NEG_Z, 0.0, 1.0, false);
        for frac in [0.15_f32, 0.50, 0.85] {
            roll.elapsed = super::super::roll::Roll::DURATION * frac;
            let rolling = InfantryControlState {
                roll: Some(roll),
                draw_elapsed_s: 2.0,
                fire_anim_s: 2.0,
                ..Default::default()
            };
            let tucked = compute_viewmodel_pose("m4a1_block2", "", 0, &rolling, &catalog);
            assert!(
                tucked.pos_m.y < rest_pose.pos_m.y - 0.10,
                "roll frac {frac} should tuck rifle below chest: tucked={} rest={}",
                tucked.pos_m.y,
                rest_pose.pos_m.y
            );
            assert!(
                tucked.rot_deg.x < -15.0,
                "roll frac {frac} should pitch muzzle downward away from camera center: rot={:?}",
                tucked.rot_deg
            );
        }

        assert!((weapon_stow_duration_s(1.0) - 0.19).abs() < 1e-5);
        assert_eq!(weapon_stow_duration_s(10.0), 0.08);
        assert_eq!(weapon_stow_duration_s(0.1), 0.48);
        assert!((weapon_stow_duration_s(f32::NAN) - 0.19).abs() < 1e-5);
    }

    #[test]
    fn calm_1p_walk_and_sprint_bob_stays_within_tight_bounds_and_wraps_continuously() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        let idle = compute_viewmodel_pose("ak12_2023", "", 0, &InfantryControlState::default(), &cat);
        let mut walk_pos = Vec3::ZERO;
        let mut walk_rot = Vec3::ZERO;
        for step in 0..=96 {
            let ctrl = InfantryControlState {
                walk_bob_strength: 1.0,
                walk_bob_phase: step as f32 * (2.0 * std::f32::consts::TAU) / 96.0,
                ..Default::default()
            };
            let pose = compute_viewmodel_pose("ak12_2023", "", 0, &ctrl, &cat);
            walk_pos = walk_pos.max((pose.pos_m - idle.pos_m).abs());
            walk_rot = walk_rot.max((pose.rot_deg - idle.rot_deg).abs());
        }
        assert!(
            walk_pos.x > 0.0070 && walk_pos.x <= 0.0076
                && walk_pos.y > 0.0060 && walk_pos.y <= 0.0066
                && walk_pos.z > 0.0028 && walk_pos.z <= 0.0031,
            "1P walk pos bob out of calm bounds: {walk_pos:?}"
        );
        assert!(
            walk_rot.z > 1.05 && walk_rot.z <= 1.11
                && walk_rot.x > 0.60 && walk_rot.x <= 0.66
                && walk_rot.y > 0.50 && walk_rot.y <= 0.56,
            "1P walk rot bob out of calm bounds: {walk_rot:?}"
        );

        let sprint_base = compute_viewmodel_pose(
            "ak12_2023",
            "",
            0,
            &InfantryControlState {
                carry_sprint: 1.0,
                sprint_blend_01: 1.0,
                ..Default::default()
            },
            &cat,
        );
        let mut sprint_pos = Vec3::ZERO;
        let mut sprint_rot = Vec3::ZERO;
        for step in 0..=96 {
            let ctrl = InfantryControlState {
                walk_bob_strength: 1.0,
                carry_sprint: 1.0,
                sprint_blend_01: 1.0,
                walk_bob_phase: step as f32 * (2.0 * std::f32::consts::TAU) / 96.0,
                ..Default::default()
            };
            let pose = compute_viewmodel_pose("ak12_2023", "", 0, &ctrl, &cat);
            sprint_pos = sprint_pos.max((pose.pos_m - sprint_base.pos_m).abs());
            sprint_rot = sprint_rot.max((pose.rot_deg - sprint_base.rot_deg).abs());
        }
        assert!(
            sprint_pos.x > 0.0195 && sprint_pos.x <= 0.0206
                && sprint_pos.y > 0.0145 && sprint_pos.y <= 0.0156
                && sprint_pos.z > 0.0070 && sprint_pos.z <= 0.0076,
            "1P sprint pos bob out of calm bounds: {sprint_pos:?}"
        );
        assert!(
            sprint_rot.z > 3.40 && sprint_rot.z <= 3.51
                && sprint_rot.x > 1.75 && sprint_rot.x <= 1.86
                && sprint_rot.y > 2.25 && sprint_rot.y <= 2.36,
            "1P sprint rot bob out of calm bounds: {sprint_rot:?}"
        );

        // Heavy shotgun walk_bob_mult (1.32) is clamped to 1.20 so no weapon swings violently.
        let taiga_idle =
            compute_viewmodel_pose("s0_taiga", "", 0, &InfantryControlState::default(), &cat);
        let mut taiga_max_x = 0.0_f32;
        for step in 0..=96 {
            let ctrl = InfantryControlState {
                walk_bob_strength: 1.0,
                walk_bob_phase: step as f32 * (2.0 * std::f32::consts::TAU) / 96.0,
                ..Default::default()
            };
            let pose = compute_viewmodel_pose("s0_taiga", "", 0, &ctrl, &cat);
            taiga_max_x = taiga_max_x.max((pose.pos_m.x - taiga_idle.pos_m.x).abs());
        }
        assert!(
            taiga_max_x <= 0.0075 * 1.20 + 1e-4,
            "heavy weapon walk_m clamp failed: taiga_max_x={taiga_max_x:.5}"
        );

        // 0.58x phase wraps smoothly at 50*TAU (50 * 0.58 = 29 exact cycles) with zero snap.
        let before = compute_viewmodel_pose(
            "ak12_2023",
            "",
            0,
            &InfantryControlState {
                walk_bob_strength: 1.0,
                walk_bob_phase: 50.0 * std::f32::consts::TAU - 1e-4,
                ..Default::default()
            },
            &cat,
        );
        let after = compute_viewmodel_pose(
            "ak12_2023",
            "",
            0,
            &InfantryControlState {
                walk_bob_strength: 1.0,
                walk_bob_phase: 1e-4,
                ..Default::default()
            },
            &cat,
        );
        assert!(before.pos_m.distance(after.pos_m) < 1e-4);
        assert!(before.rot_deg.distance(after.rot_deg) < 1e-2);
    }
}
