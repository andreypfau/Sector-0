use bevy::prelude::*;
use glam::Vec3;
use sector0_medical::zones::WeaponHandlingModifiers;
use sector0_protocol::messages::{
    BodyZone, LifeStateKind, MedicalStateMsg, WeaponStateSyncMsg, ZoneHealthEntry,
};
use sector0_weapons::{PlayerStance, RecoilSolverState, TacticalMode, WeaponClass};

use crate::infantry::anim::{ActiveWeaponClip, WeaponAnimPlayback};
use crate::infantry::catalog::ClientWeaponCatalog;

/// Distinguishes infantry tactical flashlight from vehicle headlights in ShadowAtlas exclusion.
pub const LOCAL_PLAYER_CASTER_ID: u32 = 0xFFFF_FFFE;

#[cfg(test)]
pub(crate) use sector0_medical::body_pose::gait::{CRAWL_PHASE, RUN_PHASE};

// A presentation-only follow-through. The simulation spring is very short,
// so the first-person model otherwise looks idle between two captured frames.
fn shot_follow_through(age: f32) -> f32 {
    let t = ((age - 0.036) / 0.206).clamp(0., 1.);
    1. - t * t * (3. - 2. * t)
}

pub use sector0_protocol::parkour::Move as ParkourActionKind;

pub(crate) use sector0_medical::body_pose::footwork::palm_center;

/// Project the world-space contact into the independently rendered 70 degree
/// arm layer. Keep the division in camera space after subtracting the origin.
pub(crate) fn project_palm(
    at: glam::DVec3,
    eye: glam::DVec3,
    rotation: glam::Quat,
    fov: f32,
) -> Option<Vec3> {
    let v = rotation.inverse() * (at - eye).as_vec3();
    if v.z >= -0.05 || !v.is_finite() {
        return None;
    }
    let scale = 35_f32.to_radians().tan() / (0.5 * fov.to_radians()).tan();
    let xy = (v.truncate() * (scale / -v.z)).clamp(glam::Vec2::splat(-1.6), glam::Vec2::splat(1.6));
    Some(xy.extend(-1.) * 0.43)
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

#[derive(Clone, Debug)]
pub struct DiegeticToast {
    pub text: String,
    pub color: [f32; 4],
    pub remaining_s: f32,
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
    /// Active Bedrock `.animation.json` playback state.
    pub anim: WeaponAnimPlayback,
    pub parkour: Option<f32>,
    pub palms: Option<[Vec3; 2]>,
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
    pub obstruction_01: f32,
    pub infantry_nvg_active: bool,
    pub tactical_mode: TacticalMode,
    pub shot_seq: u32,
    pub fire_cooldown_s: f32,
    pub dry_fire_latched: bool,
    pub stow_remaining_s: f32,
    pub customize_open: bool,
    pub recoil: RecoilSolverState,
    pub applied_recoil_pitch_deg: f32,
    pub applied_recoil_yaw_deg: f32,
    pub recoil_look_delta_deg: [f32; 2],
    pub tactical_optimistic_s: f32,
    pub muzzle_flash_s: f32,
    pub muzzle_flash_dur_s: f32,
    pub fov_punch_deg: f32,
    pub draw_elapsed_s: f32,
    pub fire_anim_s: f32,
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
    pub flinch_pitch_deg: f32,
    pub flinch_roll_deg: f32,
    pub sync_accum_s: f32,
    pub was_space_pressed: bool,
    pub air_space_released: bool,
    pub active_fov_deg: f32,
    pub viewmodel_pose: ViewmodelPose,
    pub toast: Option<DiegeticToast>,
    pub med_inspect_open: bool,
    /// (target kind, network id) persists while waiting for the server.
    pub med_inspect_target: Option<(u8, u32)>,
    pub med_selected_zone: usize,
    pub med_zone_explicit: bool,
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
    pub last_weapon_id: String,
    pub last_reload_state: u8,
    /// True while infantry intentionally hides the vanilla center `+` crosshair (not user F1 hide).
    pub crosshair_hidden_by_infantry: bool,
    pub med_aim_sway_mult: f32,
    pub med_eff_pain_01: f32,
    pub med_impaired_arm_flags: u8,
    pub med_limp_mode: u8,
    pub med_pk_suppressed: bool,
    pub med_pain_wince_deg: f32,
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
            obstruction_01: 0.0,
            infantry_nvg_active: false,
            tactical_mode: TacticalMode::Off,
            shot_seq: 0,
            fire_cooldown_s: 0.0,
            dry_fire_latched: false,
            stow_remaining_s: 0.0,
            customize_open: false,
            recoil: RecoilSolverState::default(),
            applied_recoil_pitch_deg: 0.0,
            applied_recoil_yaw_deg: 0.0,
            recoil_look_delta_deg: [0.0, 0.0],
            tactical_optimistic_s: 0.0,
            muzzle_flash_s: 0.0,
            muzzle_flash_dur_s: 0.112,
            fov_punch_deg: 0.0,
            draw_elapsed_s: 1.0,
            fire_anim_s: 1.0,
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
            flinch_pitch_deg: 0.0,
            flinch_roll_deg: 0.0,
            sync_accum_s: 0.0,
            was_space_pressed: false,
            air_space_released: false,
            active_fov_deg: 70.0,
            viewmodel_pose: ViewmodelPose::default(),
            toast: None,
            med_inspect_open: false,
            med_inspect_target: None,
            med_selected_zone: 1,
            med_zone_explicit: false,
            syringe_held_id: None,
            syringe_dose_units: 50,
            grenade_pin_pulled: false,
            grenade_cooking: false,
            grenade_underhand: false,
            grenade_held_id: None,
            grenade_slot: None,
            grenade_cook_elapsed_s: 0.0,
            grenade_throw_anim_s: 0.0,
            last_weapon_id: String::new(),
            last_reload_state: 0,
            crosshair_hidden_by_infantry: false,
            med_aim_sway_mult: 1.0,
            med_eff_pain_01: 0.0,
            med_impaired_arm_flags: 0,
            med_limp_mode: 0,
            med_pk_suppressed: false,
            med_pain_wince_deg: 0.0,
            qa: QaInfantryPreview::default(),
        }
    }
}

impl InfantryControlState {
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

    pub(super) fn blend_carry(&mut self, action: bool, dt: f32) {
        let carry = if action { 0. } else { self.sprint_blend_01 };
        let rate = if action { 46. } else { 10. };
        self.carry_sprint += (carry - self.carry_sprint) * (1. - (-rate * dt).exp());
    }

    pub fn show_toast(&mut self, text: impl Into<String>, color: [f32; 4]) {
        self.toast = Some(DiegeticToast {
            text: text.into(),
            color,
            remaining_s: 2.2,
        });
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
        let med = WeaponHandlingModifiers {
            recoil_mult: med_recoil_mult.clamp(0.5, 4.0),
            ..WeaponHandlingModifiers::default()
        };
        let rng = ((self.shot_seq.wrapping_mul(2654435761) >> 24) as f32 / 127.5) - 1.0;
        if let Some(def) = catalog.weapon_def(weapon_id) {
            let imp = self
                .recoil
                .on_shot(def, 1.0, 1.0, self.stance, self.mounted, &med, rng);
            self.fov_punch_deg = (self.fov_punch_deg + imp.fov_punch_deg.clamp(0.4, 2.2)).min(3.0);
        } else {
            self.recoil.spring_z_m = (self.recoil.spring_z_m + 0.048).min(0.11);
            self.recoil.spring_pitch_deg += 2.2;
            self.fov_punch_deg = (self.fov_punch_deg + 1.2).min(3.0);
        }
        let flash_dur = if suppressed { 0.052 } else { 0.112 };
        self.muzzle_flash_dur_s = flash_dur;
        self.muzzle_flash_s = flash_dur;
        self.fire_anim_s = 0.0;
    }
}

/// Verbal Tarkov-style mag-check description (no exact round count).
#[must_use]
pub fn verbal_mag_fullness(mag_count: u8, mag_cap: u8, chamber_loaded: bool) -> &'static str {
    if mag_cap == 0 || mag_count == 0 {
        return if chamber_loaded {
            "MAG EMPTY (1 IN CHAMBER)"
        } else {
            "EMPTY"
        };
    }
    let ratio = f32::from(mag_count) / f32::from(mag_cap);
    if ratio >= 0.95 {
        "MAG FULL"
    } else if ratio >= 0.65 {
        "MORE THAN HALF"
    } else if ratio >= 0.40 {
        "ABOUT HALF"
    } else if ratio >= 0.15 {
        "LESS THAN HALF"
    } else {
        "ALMOST EMPTY"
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

    let (mut hip_pos, mut hip_rot) = match class {
        WeaponClass::Pistol => (Vec3::new(0.145, -0.158, -0.465), Vec3::new(1.0, 2.0, -1.5)),
        WeaponClass::Sniper => (Vec3::new(0.205, -0.204, -0.390), Vec3::new(1.2, 1.8, -2.0)),
        WeaponClass::Rifle => (Vec3::new(0.195, -0.196, -0.365), Vec3::new(1.2, 2.1, -2.0)),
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
    let ads_pos = if let Some(rs) = catalog.render_spec(weapon_id) {
        if let Some(opt) = optic_def {
            let relief = opt.ads_eye_relief_z_m.clamp(0.06, 0.45);
            let anchor = catalog
                .optic_eye_anchor(optic_id)
                .unwrap_or([0.0, 1.05, 0.0]);
            // Exact Bedrock `eye_anchor` bone pivot mounted onto `slot_optic` in mirrored view space.
            let eye_local = Vec3::new(
                -(rs.anchors.slot_optic[0] + anchor[0]) * inv_u,
                (rs.anchors.slot_optic[1] + anchor[1]) * inv_u,
                (rs.anchors.slot_optic[2] + anchor[2]) * inv_u,
            );
            ads_eye_z_local = eye_local.z;
            // The EXPS window center sits above its exported pivot.
            let center_y = if optic_id == "optic_eotech_exps3" {
                0.25 * inv_u
            } else {
                0.
            };
            Vec3::new(-eye_local.x, -eye_local.y - center_y, -relief - eye_local.z)
        } else {
            let relief = rs.ads_iron_eye_relief_m.clamp(0.14, 0.52);
            let iron_u = catalog
                .iron_eye_anchor(weapon_id)
                .unwrap_or(rs.ads_iron_eye_offset_u);
            let eye_local = Vec3::new(-iron_u[0] * inv_u, iron_u[1] * inv_u, iron_u[2] * inv_u);
            ads_eye_z_local = eye_local.z;
            Vec3::new(-eye_local.x, -eye_local.y, -relief - eye_local.z)
        }
    } else {
        Vec3::new(0.0, -0.125, -0.28)
    };

    let t = ctrl.ads_progress_01.clamp(0.0, 1.0);
    let ads_t = t * t * (3.0 - 2.0 * t);
    let ads_arc = (ads_t * std::f32::consts::PI).sin();

    let mut pos = hip_pos.lerp(ads_pos, ads_t) + Vec3::new(-0.009, -0.014, 0.012) * ads_arc;
    let mut rot = hip_rot.lerp(Vec3::ZERO, ads_t) + Vec3::new(-1.4, 1.8, -5.5) * ads_arc;

    // Layer 2: Lissajous breathing + physiological arm-injury/pain tremor + mouse sway lag + living walk/run/ADS bob.
    // Match Java WeaponWorldRenderer: ADS damps locomotion smoothly without freezing the weapon dead
    // while moving, because LiveScopeProjection pixel-locks the 3D scope eyepiece & reticle every frame.
    let sway_inj = ctrl.med_aim_sway_mult.clamp(1.0, 4.0);
    let breath_mult = if ctrl.hold_breath_active { 0.18 } else { 1.0 }
        * (1.0 - ads_t * if magnified_optic { 0.86 } else { 0.72 })
        * sway_inj;
    let bx = (ctrl.breath_phase_s * std::f32::consts::TAU * 0.22).sin() * 0.0032 * breath_mult;
    let by = (ctrl.breath_phase_s * std::f32::consts::TAU * 0.11).cos() * 0.0042 * breath_mult;
    pos.x += bx;
    pos.y += by;

    // Broken/blacked-out arm sag, cant, and pain tremor (matching Java WeaponProceduralPhysics.stepPhysioAim).
    let arm_count = ctrl.med_impaired_arm_flags.count_ones() as f32;
    let pain_tremor = if ctrl.med_pk_suppressed {
        0.0
    } else {
        ((ctrl.med_eff_pain_01 - 0.15) / 0.85).clamp(0.0, 1.0)
    };
    if arm_count > 0.0 || pain_tremor > 0.01 {
        let t = ctrl.breath_phase_s;
        let hold_damp = if ctrl.hold_breath_active { 0.45 } else { 1.0 };
        let ads_tremor_scale = (1.0 - ads_t * 0.45) * hold_damp;
        let tremor = (pain_tremor * 0.65 + arm_count * 0.55).min(1.6) * ads_tremor_scale;
        let hi_x = (t * 36.0).sin() * 0.6 + (t * 47.0 + 1.1).cos() * 0.4;
        let hi_y = (t * 31.0 + 0.7).cos() * 0.6 + (t * 53.0).sin() * 0.4;
        pos.x += hi_x * 0.0022 * tremor;
        pos.y += hi_y * 0.0020 * tremor - arm_count * 0.007 * (1.0 - ads_t * 0.75);
        rot.x += hi_y * 0.65 * tremor - arm_count * 0.9 * (1.0 - ads_t * 0.6);
        rot.y += hi_x * 0.72 * tremor;
        let cant_sign = if (ctrl.med_impaired_arm_flags & 0x02) != 0 {
            -1.0
        } else {
            1.0
        };
        rot.z += cant_sign * (2.6 * arm_count) * (1.0 - ads_t * 0.62) + hi_x * 0.9 * tremor;
    }

    let sway_ads_keep = if magnified_optic { 0.24 } else { 0.34 };
    let sway_scale = (1.0 - ads_t * (1.0 - sway_ads_keep)) * (1.0 + (sway_inj - 1.0) * 0.35);
    // Minecraft yaw/pitch are right/down positive. The camera-space
    // mesh faces -Z, so convert both axes before applying the lag.
    rot.y -= ctrl.sway_lag_yaw_deg * sway_scale;
    rot.x -= ctrl.sway_lag_pitch_deg * sway_scale;
    rot.z += ctrl.sway_lag_roll_deg * sway_scale;
    // Strafe roll lean + weighty jump/fall/landing lag (retained cleanly in ADS!).
    let strafe_keep = 1.0 - ads_t * if magnified_optic { 0.58 } else { 0.35 };
    let vert_keep = 1.0 - ads_t * if magnified_optic { 0.62 } else { 0.52 };
    let clamped_land_dip = ctrl.landing_dip_m.clamp(-0.095, 0.05);
    pos.x -= (ctrl.strafe_lean_deg / 2.8) * (0.018 * (1.0 - ads_t) + 0.0065 * ads_t) * if magnified_optic && ads_t > 0.5 { 0.65 } else { 1.0 };
    rot.z += ctrl.strafe_lean_deg * 1.35 * strafe_keep;
    pos.y += (ctrl.vertical_lag_m + clamped_land_dip * 0.85) * vert_keep;
    rot.x += (-ctrl.vertical_lag_m * 48.0 + clamped_land_dip * 52.0) * vert_keep;

    // Living figure-8 stride cadence across hipfire walk, sprint, AND ADS walk/run!
    let sprint_b = ctrl.carry_sprint.clamp(0.0, 1.0) * (1.0 - ads_t);
    let sprint_ads = ctrl.sprint_blend_01.clamp(0.0, 1.0);
    let walk_s = ctrl.walk_bob_strength.clamp(0.0, 1.0);
    let ph = ctrl.walk_bob_phase;
    let crawl = ((-ctrl.smooth_eye_offset_m - 0.35) / 0.85).clamp(0., 1.);
    let lerp = |a: f32, b: f32, f: f32| a + (b - a) * f;
    let ads_x = if magnified_optic { 0.0046 + 0.0040 * sprint_ads } else { 0.0086 + 0.0065 * sprint_ads };
    let ads_y = if magnified_optic { 0.0044 + 0.0038 * sprint_ads } else { 0.0076 + 0.0060 * sprint_ads };
    let ads_z = if magnified_optic { 0.0026 + 0.0020 * sprint_ads } else { 0.0032 + 0.0025 * sprint_ads };
    let ads_roll = if magnified_optic { 0.95 + 0.85 * sprint_ads } else { 1.35 + 1.10 * sprint_ads };
    let ads_pitch = if magnified_optic { 0.56 + 0.48 * sprint_ads } else { 0.78 + 0.65 * sprint_ads };
    let ads_yaw = if magnified_optic { 0.36 + 0.30 * sprint_ads } else { 0.58 + 0.45 * sprint_ads };
    let amp_x = lerp(0.0165 + 0.026 * sprint_b, ads_x, ads_t);
    let amp_y = lerp(0.0145 + 0.018 * sprint_b, ads_y, ads_t);
    let amp_z = lerp(0.0068 + 0.010 * sprint_b, ads_z, ads_t);
    let amp_roll = lerp(2.85 + 5.8 * sprint_b, ads_roll, ads_t);
    let amp_pitch = lerp(1.65 + 3.0 * sprint_b, ads_pitch, ads_t);
    let amp_yaw = lerp(1.45 + 4.5 * sprint_b, ads_yaw, ads_t);
    pos.x += (ph.sin() * amp_x + crawl * (ph - 0.35).sin() * 0.015 * (1.0 - ads_t * 0.7)) * walk_s;
    // Two smooth contacts per stride. abs(cos(2p)) doubled the frequency
    // and introduced a sharp cusp on every quarter turn.
    pos.y -= (0.5 + 0.5 * (ph * 2.0).cos()) * amp_y * walk_s;
    pos.z += (ph * 2.0).sin() * (amp_z + 0.011 * crawl * (1.0 - ads_t * 0.7)) * walk_s;
    rot.z += (ph.sin() * amp_roll + crawl * (ph - 0.3).sin() * 1.25 * (1.0 - ads_t * 0.7)) * walk_s;
    rot.x += (ph * 2.0).cos() * amp_pitch * walk_s;
    rot.y += ph.cos() * amp_yaw * walk_s;

    // Cross-chest low-ready sprint pose matching Java WeaponWorldRenderer (positive roll & forward Z
    // clearance so the rifle stock never crosses the camera near plane during sprint bob/landing).
    if sprint_b > 0.005 {
        let s = sprint_b * sprint_b * (3.0 - 2.0 * sprint_b);
        pos += Vec3::new(-0.044, -0.056, -0.036) * s;
        rot += Vec3::new(-9.5, 32.0, 12.5) * s;
    }

    // Stowed-to-ready procedural draw fallback only for weapons without an authored `draw` clip.
    if ctrl.draw_elapsed_s < 0.70 && !catalog.has_authored_draw(weapon_id) {
        let p = (ctrl.draw_elapsed_s / 0.70).clamp(0.0, 1.0);
        let ease = 1.0 - (1.0 - p).powi(3);
        let inv = 1.0 - ease;
        pos += Vec3::new(0.04, -0.22, 0.06) * inv;
        rot += Vec3::new(-32.0, -14.0, 18.0) * inv;
    }

    if let Some(action) = &ctrl.parkour {
        let t = action.progress_01();
        let lower = (t * 6.).min(1.).min((1. - t) * 4.);
        let amount = lower * lower * (3. - 2. * lower);
        pos += Vec3::new(0.08, -0.46, -0.04) * amount;
        rot += Vec3::new(-35., -14., 14.) * amount;
    }

    // Wall obstruction smooth Z-retraction matching Java WeaponWorldRenderer.
    if ctrl.obstruction_01 > 0.005 {
        let raw = ctrl.obstruction_01.clamp(0.0, 1.0);
        let ob = raw * raw * (3.0 - 2.0 * raw);
        pos.z += ob * 0.16;
        rot.x += ob * 4.0;
        rot.z -= ob * 3.5;
    }

    // Layer 3: Live 3D recoil spring kickback into shoulder + lively horizontal yaw/roll/chatter.
    // Applied AFTER locomotion damping so firing in ADS stays visceral and never climbs a flat vertical rail.
    let follow = shot_follow_through(ctrl.fire_anim_s);
    let spring_z = (ctrl.recoil.spring_z_m + ctrl.recoil.bolt_vibe_z_m())
        .clamp(0.0, 0.105)
        .max(0.036 * follow);
    let z_ads_keep = if magnified_optic { 0.34 } else { 0.76 };
    let pitch_ads_keep = if magnified_optic { 0.36 } else { 0.56 };
    let lat_ads_keep = if magnified_optic { 0.30 } else { 0.62 };
    pos.z += spring_z * (1.0 - ads_t * (1.0 - z_ads_keep));
    pos.x += ctrl.recoil.spring_x_m * (1.0 - ads_t * (1.0 - lat_ads_keep));
    pos.y += spring_z * 0.11 * (1.0 - ads_t * 0.45);
    let pitch_lift = ctrl.recoil.spring_pitch_deg.max(2.3 * follow);
    rot.x += pitch_lift * (1.0 - ads_t * (1.0 - pitch_ads_keep));
    rot.y += (ctrl.recoil.spring_yaw_deg + ctrl.recoil.bolt_vibe_yaw_deg())
        * (1.0 - ads_t * (1.0 - lat_ads_keep));
    rot.z += ctrl.recoil.spring_roll_deg * 1.45 * (1.0 - ads_t * 0.32);

    // Live 3D weapon customization pose (Java WeaponCustomizeScreen style: side-presented rifle).
    if ctrl.customize_open && reload_state == 0 {
        pos = Vec3::new(-0.04, -0.10, -0.48);
        rot = Vec3::new(4.0, 44.0, -7.0);
    }

    // Active reload & inspect/melee clip selection (driven by real Bedrock .animation.json & catalog timings!).
    let reload_dip_01 = if reload_state != 0 { 1.0 } else { 0.0 };
    let reload_dur = catalog.reload_duration(weapon_id, ctrl.reload_is_empty || reload_state == 2);
    let reload_progress_01 = if reload_state != 0 {
        (ctrl.reload_elapsed_s / reload_dur).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if reload_dip_01 > 0.0 {
        // Smooth cant envelope so magazine well tilts naturally toward camera during mag swap.
        // The clip already turns the model. Pull it into view without
        // adding a second competing rotation or a singular end tangent.
        let env = (reload_progress_01 * std::f32::consts::PI).sin().powi(2);
        pos += Vec3::new(-0.025, 0.035, 0.032) * env;
    }
    if let Some(ins) = ctrl.inspect_elapsed_s
        && !catalog.authored_inspections.contains_key(weapon_id)
    {
        let s = ((ins / 1.8).clamp(0.0, 1.0) * std::f32::consts::PI).sin();
        pos += Vec3::new(-0.04, 0.03, 0.05) * s;
        rot += Vec3::new(14.0, 34.0, -18.0) * s;
    }
    if let Some(melee) = ctrl.melee_elapsed_s {
        let s = ((melee / 0.38).clamp(0.0, 1.0) * std::f32::consts::PI).sin();
        pos += Vec3::new(-0.08, 0.02, -0.18) * s;
        rot += Vec3::new(-10.0, 26.0, -28.0) * s;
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
    let (clip, anim_time_s) = if reload_state != 0 {
        if ctrl.reload_is_empty || reload_state == 2 {
            (ActiveWeaponClip::ReloadEmpty, ctrl.reload_elapsed_s)
        } else {
            (ActiveWeaponClip::ReloadTactical, ctrl.reload_elapsed_s)
        }
    } else if let Some(melee_t) = ctrl.melee_elapsed_s {
        (ActiveWeaponClip::MeleeBash, melee_t)
    } else if let Some(ins_t) = ctrl.inspect_elapsed_s {
        (ActiveWeaponClip::Inspect, ins_t)
    } else if ctrl.draw_elapsed_s < 0.70 {
        (ActiveWeaponClip::Draw, ctrl.draw_elapsed_s)
    } else if let Some(bolt_t) = ctrl.bolt_cycle_elapsed_s {
        (ActiveWeaponClip::BoltCycle, bolt_t)
    } else if ctrl.fire_anim_s < 0.36 {
        if ads_t > 0.5 {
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
        ((2.9 / 32.0) * bolt_pulse).max((spring_z * 0.72).clamp(0.0, 0.085))
    };

    if let Some(roll) = ctrl.roll {
        let tuck = (roll.arch() * 1.45).clamp(0., 1.);
        let w = tuck * tuck * (3. - 2. * tuck);
        pos = pos.lerp(Vec3::new(0.115, -0.197, -0.44), w);
        rot = rot.lerp(Vec3::new(1.0, 53., -14.), w);
    }
    // The effect belongs to the raised pose. Fade it in over the last part
    // of the arm swing without delaying input or changing simulation state.
    let up = ((0.30 - sprint_b) / 0.16).clamp(0., 1.);
    let flash = (ctrl.muzzle_flash_s / ctrl.muzzle_flash_dur_s.max(0.01)).clamp(0., 1.);
    ViewmodelPose {
        parkour: ctrl.parkour.as_ref().map(ActiveParkourAction::progress_01),
        palms: None,
        pos_m: pos,
        rot_deg: rot,
        muzzle_flash_01: flash * up * up * (3. - 2. * up),
        flash_variant: ctrl.shot_seq,
        bolt_kick_m,
        reload_dip_01,
        reload_progress_01,
        reload_is_empty: ctrl.reload_is_empty || reload_state == 2,
        ads_t,
        eye_lock,
        recoil_z_m: spring_z * (1.0 - ads_t * 0.55),
        anim: WeaponAnimPlayback {
            clip,
            time_s: anim_time_s,
            bolt_kick_m,
            fire_mode_auto: true,
            has_optic: !optic_id.is_empty(),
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
        assert!(mantle >= 0.6 && vault > mantle && climb > vault + 0.4);
    }

    #[test]
    fn visual_motion_zoomed_frame_bobs_naturally_within_eyebox_during_a_step() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        for (id, optic, min_pos, max_pos, max_rot) in [
            ("ak12_2023", "optic_1p87", 0.006, 0.032, 6.0),
            ("awm_338", "optic_pm2_8x", 0.0035, 0.022, 4.5),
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
        let set = crate::infantry::anim::load_weapon_animation_set(&assets, "ak12_2023");
        for name in ["reload_tactical", "reload_empty"] {
            let clip = &set.clips[name];
            let hand = &clip.bones["hand_left_ik"].position;
            assert!(hand.len() >= 8);
            assert!(hand.iter().any(|k| k.value.y < -10.));
            assert_eq!(hand.first().unwrap().value, Vec3::ZERO);
            assert_eq!(hand.last().unwrap().value, Vec3::ZERO);
            assert_eq!(hand.last().unwrap().time_s, clip.length_s);
            assert!(hand.windows(2).all(|p| p[0].time_s < p[1].time_s));
            if name == "reload_empty" {
                assert!(
                    hand.iter()
                        .filter(|k| (1.55..2.2).contains(&k.time_s))
                        .all(|k| k.value.length() > 2.)
                );
            }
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
        assert_eq!(verbal_mag_fullness(30, 30, true), "MAG FULL");
        assert_eq!(verbal_mag_fullness(22, 30, true), "MORE THAN HALF");
        assert_eq!(verbal_mag_fullness(15, 30, true), "ABOUT HALF");
        assert_eq!(verbal_mag_fullness(8, 30, true), "LESS THAN HALF");
        assert_eq!(verbal_mag_fullness(2, 30, true), "ALMOST EMPTY");
        assert_eq!(verbal_mag_fullness(0, 30, true), "MAG EMPTY (1 IN CHAMBER)");
        assert_eq!(verbal_mag_fullness(0, 30, false), "EMPTY");
    }

    #[test]
    fn model_recovering_after_first_frame_returns_to_rest() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        let mut ctrl = InfantryControlState::default();
        let pose = |c: &InfantryControlState| compute_viewmodel_pose("ak12_2023", "", 0, c, &cat);
        let idle = pose(&ctrl);
        ctrl.fire_anim_s = 0.11;
        let lift = pose(&ctrl);
        assert!(lift.rot_deg.x - idle.rot_deg.x > 1.5);
        assert!(lift.pos_m.z - idle.pos_m.z > 0.015);
        ctrl.fire_anim_s = 0.28;
        assert_eq!(pose(&ctrl).rot_deg, idle.rot_deg);
        assert_eq!(pose(&ctrl).pos_m, idle.pos_m);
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
        ctrl.recoil.step(0.016, true, false, false, false);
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
}
