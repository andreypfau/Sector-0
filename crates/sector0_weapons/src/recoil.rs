use std::f32::consts::TAU;

use sector0_medical::zones::WeaponHandlingModifiers;

use crate::spec::{VisualRecoilProfile, WeaponDef};
use crate::stance::PlayerStance;

/// Fraction of vertical camera kick that auto-recovers after firing pauses (`55%`).
pub const CAMERA_RECOVERY_FRACTION: f32 = 0.55;

/// Duration (`s`) over which the `55%` vertical camera kick recovers.
pub const CAMERA_RECOVERY_DURATION_S: f32 = 0.22;

/// Recoil multiplier when the rifle handguard is braced on waist-high cover (Spec §5.3).
pub const MOUNTED_RECOIL_MULT: f32 = 0.38;

/// Aim-sway multiplier when braced on cover.
pub const MOUNTED_SWAY_MULT: f32 = 0.32;

/// Natural frequency (`rad/s`) bounds for the crisp CoD MW 2nd-order weapon spring-damper (`36..42`).
pub const SPRING_OMEGA_MIN: f32 = 36.0;
pub const SPRING_OMEGA_MAX: f32 = 42.0;

/// Damping ratio `ζ` for dry punchy CoD MW shoulder recoil settle (`0.72`).
pub const SPRING_DAMPING_ZETA: f32 = 0.72;

/// Passive barrel heat cooling rate (`1/s`) in dry air (~67 s full cooldown so sustained fire warms realistically).
pub const HEAT_COOL_RATE_PER_S: f32 = 0.015;
pub const HEAT_COOL_RAIN_MULT: f32 = 1.35;
pub const HEAT_COOL_WATER_MULT: f32 = 3.0;

/// Maximum breath-hold duration (`s`) while holding `LCtrl` in ADS.
pub const HOLD_BREATH_MAX_S: f32 = 5.5;
pub const HOLD_BREATH_EXHAUST_S: f32 = 4.0;
pub const HOLD_BREATH_DAMPING_MULT: f32 = 0.18;

const BURST_RESET_IDLE_S: f32 = 0.35;
const MAX_SPRING_SUBSTEP_S: f32 = 0.008;

/// Instantaneous camera and physical weapon kick produced by a single fired shot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecoilImpulse {
    pub pitch_kick_deg: f32,
    pub yaw_kick_deg: f32,
    pub spring_z_kick_m: f32,
    pub spring_pitch_kick_deg: f32,
    pub spring_roll_kick_deg: f32,
    pub fov_punch_deg: f32,
    pub camera_shock_roll_deg: f32,
}

/// 3-layer procedural recoil, spring-damper kick, breath sway, and barrel heat solver.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecoilSolverState {
    pub camera_pitch_deg: f32,
    pub camera_yaw_deg: f32,
    pub pending_recovery_deg: f32,
    pub recovery_remaining_s: f32,
    pub burst_count: u32,
    pub time_since_shot_s: f32,
    pub spring_z_m: f32,
    pub spring_z_vel: f32,
    pub spring_pitch_deg: f32,
    pub spring_pitch_vel: f32,
    pub spring_roll_deg: f32,
    pub spring_roll_vel: f32,
    pub spring_yaw_deg: f32,
    pub spring_yaw_vel: f32,
    pub spring_x_m: f32,
    pub spring_x_vel: f32,
    pub camera_shock_roll_deg: f32,
    pub camera_shock_roll_vel: f32,
    pub bolt_vibe_amp: f32,
    pub bolt_vibe_phase_s: f32,
    pub spring_omega_n: f32,
    pub spring_zeta: f32,
    pub breath_phase_s: f32,
    pub hold_breath_used_s: f32,
    pub breath_exhausted_s: f32,
    pub breath_sway_deg: [f32; 2],
    pub heat_01: f32,
    /// Optional shaped heavy-impulse envelope state (active only for profiles with `visual_recoil: Some`).
    pub shaped_profile: Option<VisualRecoilProfile>,
    pub shaped_elapsed_s: f32,
    /// `(z_m, pitch_deg, yaw_deg, roll_deg, x_m)` peak target of the current shaped impulse.
    pub shaped_peak: [f32; 5],
    /// Starting displacement when a follow-up shot triggers mid-recovery (prevents 1-frame snap).
    pub shaped_base: [f32; 5],
    /// Low-pass lagged hand displacement `(z_m, pitch_deg)` decoupled from weapon body kick.
    pub hand_lag_z_m: f32,
    pub hand_lag_pitch_deg: f32,
}

impl Default for RecoilSolverState {
    fn default() -> Self {
        Self::new()
    }
}

impl RecoilSolverState {
    pub const fn new() -> Self {
        Self {
            camera_pitch_deg: 0.0,
            camera_yaw_deg: 0.0,
            pending_recovery_deg: 0.0,
            recovery_remaining_s: 0.0,
            burst_count: 0,
            time_since_shot_s: 10.0,
            spring_z_m: 0.0,
            spring_z_vel: 0.0,
            spring_pitch_deg: 0.0,
            spring_pitch_vel: 0.0,
            spring_roll_deg: 0.0,
            spring_roll_vel: 0.0,
            spring_yaw_deg: 0.0,
            spring_yaw_vel: 0.0,
            spring_x_m: 0.0,
            spring_x_vel: 0.0,
            camera_shock_roll_deg: 0.0,
            camera_shock_roll_vel: 0.0,
            bolt_vibe_amp: 0.0,
            bolt_vibe_phase_s: 0.0,
            spring_omega_n: 39.0,
            spring_zeta: SPRING_DAMPING_ZETA,
            breath_phase_s: 0.0,
            hold_breath_used_s: 0.0,
            breath_exhausted_s: 0.0,
            breath_sway_deg: [0.0, 0.0],
            heat_01: 0.0,
            shaped_profile: None,
            shaped_elapsed_s: 0.0,
            shaped_peak: [0.0; 5],
            shaped_base: [0.0; 5],
            hand_lag_z_m: 0.0,
            hand_lag_pitch_deg: 0.0,
        }
    }

    /// Applies one shot's 3-layer recoil impulse (camera kick + 55% recovery queue + 2nd-order
    /// weapon spring kick + barrel heat increment).
    #[allow(clippy::too_many_arguments)]
    pub fn on_shot(
        &mut self,
        weapon: &WeaponDef,
        attach_v_mult: f32,
        attach_h_mult: f32,
        stance: PlayerStance,
        mounted: bool,
        med: &WeaponHandlingModifiers,
        rng_signed: f32,
    ) -> RecoilImpulse {
        let av = sanitize_clamped(attach_v_mult, 0.25, 2.5, 1.0);
        let ah = sanitize_clamped(attach_h_mult, 0.25, 2.5, 1.0);
        let med_recoil = sanitize_clamped(med.recoil_mult, 0.5, 4.0, 1.0);
        let r = sanitize_clamped(rng_signed, -1.0, 1.0, 0.0);

        let posture_mult = if mounted {
            stance.recoil_mult().min(MOUNTED_RECOIL_MULT)
        } else {
            stance.recoil_mult()
        };

        let first = sanitize_clamped(weapon.first_shot_mult, 0.5, 3.0, 1.35);
        let sustained = sanitize_clamped(weapon.sustained_mult, 0.3, 2.0, 0.78);
        let phase_mult = match self.burst_count {
            0 => first,
            1 => first + (1.0 - first) * 0.45,
            2 => 1.0,
            3 => 1.0 + (sustained - 1.0) * 0.60,
            _ => sustained,
        };

        let base_v = sanitize_clamped(weapon.base_recoil_v, 0.0, 15.0, 1.2);
        let base_h = sanitize_clamped(weapon.base_recoil_h, 0.0, 15.0, 0.4);
        let yaw_bias = sanitize_clamped(weapon.recoil_yaw_bias_deg, -5.0, 5.0, 0.0);
        let profile = sanitize_clamped(weapon.recoil_profile_scale, 0.4, 2.0, 1.0);

        let pitch_kick_deg = base_v * posture_mult * av * med_recoil * phase_mult;
        // Blend signed randomness with an alternating lateral cadence so full-auto weaves
        // organically left & right instead of climbing a rigid vertical rail.
        let alt = if self.burst_count.is_multiple_of(2) {
            1.0
        } else {
            -1.0
        };
        let h_sign = if self.burst_count >= 1 && r.abs() > 0.06 {
            (0.68 * r + 0.32 * alt).clamp(-1.0, 1.0)
        } else {
            r
        };
        let yaw_kick_deg = (yaw_bias + h_sign * base_h * 1.45) * posture_mult * ah * med_recoil;

        if let Some(vr) = weapon.visual_recoil {
            let cam_pitch = pitch_kick_deg * sanitize_clamped(vr.camera_pitch_mult, 0.1, 4.0, 1.0);
            let asym = (sanitize_clamped(vr.asymmetry_bias, -1.0, 1.0, 0.35) + r * 0.45)
                .clamp(-1.0, 1.0);
            let cam_yaw = yaw_kick_deg + asym * 0.35 * posture_mult * ah * med_recoil;
            let rec_frac = sanitize_clamped(vr.camera_recovery_fraction, 0.0, 1.0, 0.62);
            let rec_s = sanitize_clamped(vr.camera_recovery_s, 0.05, 1.50, 0.34);
            let vibe_mult = sanitize_clamped(vr.camera_vibration_mult, 0.0, 2.0, 0.18);

            self.camera_pitch_deg += cam_pitch;
            self.camera_yaw_deg += cam_yaw;
            self.pending_recovery_deg += cam_pitch * rec_frac;
            self.recovery_remaining_s = rec_s;
            self.burst_count = self.burst_count.saturating_add(1);
            self.time_since_shot_s = 0.0;

            let impulse_scale = (posture_mult * av * med_recoil * profile).clamp(0.35, 2.2);
            let peak_z = (sanitize_clamped(vr.model_kick_z_m, 0.0, 0.25, 0.088) * impulse_scale)
                .clamp(0.015, 0.145);
            let peak_pitch =
                (sanitize_clamped(vr.model_kick_pitch_deg, 0.0, 35.0, 11.5) * impulse_scale)
                    .clamp(1.5, 22.0);
            let peak_yaw =
                (sanitize_clamped(vr.model_kick_yaw_deg, 0.0, 20.0, 2.6) * asym * impulse_scale)
                    .clamp(-10.0, 10.0);
            let peak_roll =
                (sanitize_clamped(vr.model_kick_roll_deg, 0.0, 25.0, 4.2) * asym * impulse_scale)
                    .clamp(-14.0, 14.0);
            let peak_x = (asym * 0.012 * impulse_scale).clamp(-0.025, 0.025);

            // Preserve current displacement as smooth base if fired mid-recovery (no 1-frame snap).
            self.shaped_base = [
                self.spring_z_m,
                self.spring_pitch_deg,
                self.spring_yaw_deg,
                self.spring_roll_deg,
                self.spring_x_m,
            ];
            self.shaped_peak = [
                (self.spring_z_m * 0.35 + peak_z).min(0.155),
                (self.spring_pitch_deg * 0.35 + peak_pitch).min(24.0),
                (self.spring_yaw_deg * 0.30 + peak_yaw).clamp(-12.0, 12.0),
                (self.spring_roll_deg * 0.30 + peak_roll).clamp(-16.0, 16.0),
                (self.spring_x_m * 0.30 + peak_x).clamp(-0.028, 0.028),
            ];
            self.shaped_profile = Some(vr);
            self.shaped_elapsed_s = 0.0;
            // Zero legacy spring velocities so shaped envelope owns model motion exclusively.
            self.spring_z_vel = 0.0;
            self.spring_pitch_vel = 0.0;
            self.spring_roll_vel = 0.0;
            self.spring_yaw_vel = 0.0;
            self.spring_x_vel = 0.0;

            let fov_punch_deg = (1.15 + 0.55 * (impulse_scale - 0.5).clamp(0.0, 1.0)).clamp(0.85, 1.80);
            let camera_shock_roll_deg =
                (asym * 0.45 * vibe_mult * impulse_scale.clamp(0.5, 1.3)).clamp(-0.55, 0.55);
            self.camera_shock_roll_deg =
                (self.camera_shock_roll_deg + camera_shock_roll_deg).clamp(-0.85, 0.85);
            self.camera_shock_roll_vel += camera_shock_roll_deg * 12.0;
            self.bolt_vibe_amp = (self.bolt_vibe_amp + 0.35 * vibe_mult * impulse_scale).min(0.5);

            let heat_add = sanitize_clamped(weapon.heat_per_shot, 0.0, 0.25, 0.018);
            self.heat_01 = (self.heat_01 + heat_add).clamp(0.0, 1.0);

            return RecoilImpulse {
                pitch_kick_deg: cam_pitch,
                yaw_kick_deg: cam_yaw,
                spring_z_kick_m: peak_z,
                spring_pitch_kick_deg: peak_pitch,
                spring_roll_kick_deg: peak_roll,
                fov_punch_deg,
                camera_shock_roll_deg,
            };
        }

        // Standard 2nd-order spring path for rifles, snipers, and pistols (unchanged).
        self.shaped_profile = None;
        self.camera_pitch_deg += pitch_kick_deg;
        self.camera_yaw_deg += yaw_kick_deg;
        self.pending_recovery_deg += pitch_kick_deg * CAMERA_RECOVERY_FRACTION;
        self.recovery_remaining_s = CAMERA_RECOVERY_DURATION_S;
        self.burst_count = self.burst_count.saturating_add(1);
        self.time_since_shot_s = 0.0;

        let ergo_01 = sanitize_clamped(weapon.base_ergo, 0.0, 100.0, 60.0) / 100.0;
        self.spring_omega_n = SPRING_OMEGA_MIN + (SPRING_OMEGA_MAX - SPRING_OMEGA_MIN) * ergo_01;
        self.spring_zeta = SPRING_DAMPING_ZETA;

        let spring_scale = (posture_mult * av * med_recoil * profile).clamp(0.25, 2.5);
        let spring_z_kick_m = (0.044 * spring_scale).clamp(0.018, 0.056);
        let spring_pitch_kick_deg = (4.4 * spring_scale).clamp(1.6, 5.8);
        let spring_roll_kick_deg = (r * 1.6 * spring_scale).clamp(-1.6, 1.6);
        let spring_yaw_kick_deg = (h_sign * 2.15 * spring_scale).clamp(-3.2, 3.2);
        let spring_x_kick_m = (h_sign * 0.0085 * spring_scale).clamp(-0.014, 0.014);
        let fov_punch_deg = (0.85 + 0.55 * (spring_scale - 0.5).clamp(0.0, 1.0)).clamp(0.80, 1.40);
        let camera_shock_roll_deg = (r * 0.45 * spring_scale.clamp(0.5, 1.2)).clamp(-0.45, 0.45);

        self.spring_z_m = (self.spring_z_m + spring_z_kick_m).min(0.085);
        self.spring_z_vel += spring_z_kick_m * 14.0;
        self.spring_pitch_deg = (self.spring_pitch_deg + spring_pitch_kick_deg).min(15.0);
        self.spring_pitch_vel += spring_pitch_kick_deg * 10.5;
        self.spring_roll_deg = (self.spring_roll_deg + spring_roll_kick_deg * 1.25).clamp(-7.5, 7.5);
        self.spring_roll_vel += spring_roll_kick_deg * 16.0;
        self.spring_yaw_deg = (self.spring_yaw_deg + spring_yaw_kick_deg).clamp(-6.5, 6.5);
        self.spring_yaw_vel += spring_yaw_kick_deg * 15.0;
        self.spring_x_m = (self.spring_x_m + spring_x_kick_m).clamp(-0.022, 0.022);
        self.spring_x_vel += spring_x_kick_m * 14.0;
        self.camera_shock_roll_deg =
            (self.camera_shock_roll_deg + camera_shock_roll_deg).clamp(-1.4, 1.4);
        self.camera_shock_roll_vel += camera_shock_roll_deg * 18.0;
        self.bolt_vibe_amp = (self.bolt_vibe_amp + 0.85 * spring_scale).min(1.5);

        let heat_add = sanitize_clamped(weapon.heat_per_shot, 0.0, 0.25, 0.0115);
        self.heat_01 = (self.heat_01 + heat_add).clamp(0.0, 1.0);

        RecoilImpulse {
            pitch_kick_deg,
            yaw_kick_deg,
            spring_z_kick_m,
            spring_pitch_kick_deg,
            spring_roll_kick_deg,
            fov_punch_deg,
            camera_shock_roll_deg,
        }
    }

    /// Advances camera recovery, 2nd-order weapon spring-damper, Lissajous breath sway, and barrel cooling.
    pub fn step(&mut self, dt: f32, ads: bool, hold_breath: bool, in_rain: bool, in_water: bool) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }

        self.time_since_shot_s += dt;
        if self.time_since_shot_s >= BURST_RESET_IDLE_S {
            self.burst_count = 0;
        }

        // Layer 1: smooth 55% vertical camera kick recovery over 0.22 s.
        if self.pending_recovery_deg > 0.0 && self.recovery_remaining_s > 0.0 {
            let step_dt = dt.min(self.recovery_remaining_s);
            let frac = (step_dt / self.recovery_remaining_s).clamp(0.0, 1.0);
            let recovered = self.pending_recovery_deg * frac;
            self.pending_recovery_deg = (self.pending_recovery_deg - recovered).max(0.0);
            self.recovery_remaining_s = (self.recovery_remaining_s - step_dt).max(0.0);
            self.camera_pitch_deg -= recovered;
        }

        // Layer 2: shaped 3-phase heavy impulse (shotguns) OR substepped 2nd-order rifle spring-damper.
        if let Some(vr) = self.shaped_profile {
            self.shaped_elapsed_s += dt;
            let tp = sanitize_clamped(vr.peak_time_s, 0.015, 0.30, 0.075);
            let tr = sanitize_clamped(vr.main_return_s, 0.08, 1.50, 0.42);
            let td = sanitize_clamped(vr.residual_settle_s, 0.02, 0.80, 0.125);
            let total = tp + tr + td;
            let t = self.shaped_elapsed_s;
            let (base_w, peak_w) = shaped_impulse_weights(t, tp, tr, td);
            self.spring_z_m = self.shaped_base[0] * base_w + self.shaped_peak[0] * peak_w;
            self.spring_pitch_deg = self.shaped_base[1] * base_w + self.shaped_peak[1] * peak_w;
            self.spring_yaw_deg = self.shaped_base[2] * base_w + self.shaped_peak[2] * peak_w;
            self.spring_roll_deg = self.shaped_base[3] * base_w + self.shaped_peak[3] * peak_w;
            self.spring_x_m = self.shaped_base[4] * base_w + self.shaped_peak[4] * peak_w;

            // Decoupled hand lag behind heavy weapon body recoil.
            let lag_tau = sanitize_clamped(vr.hand_lag_s, 0.0, 0.20, 0.042);
            if lag_tau <= 1e-4 {
                self.hand_lag_z_m = self.spring_z_m;
                self.hand_lag_pitch_deg = self.spring_pitch_deg;
            } else {
                let a = 1.0 - (-dt / lag_tau).exp();
                self.hand_lag_z_m += (self.spring_z_m - self.hand_lag_z_m) * a;
                self.hand_lag_pitch_deg += (self.spring_pitch_deg - self.hand_lag_pitch_deg) * a;
            }
            if t >= total {
                self.spring_z_m = 0.0;
                self.spring_pitch_deg = 0.0;
                self.spring_yaw_deg = 0.0;
                self.spring_roll_deg = 0.0;
                self.spring_x_m = 0.0;
                if self.hand_lag_z_m.abs() < 1e-4 && self.hand_lag_pitch_deg.abs() < 1e-3 {
                    self.hand_lag_z_m = 0.0;
                    self.hand_lag_pitch_deg = 0.0;
                    self.shaped_profile = None;
                }
            }
            let mut remaining = dt;
            while remaining > 0.0 {
                let sub = remaining.min(MAX_SPRING_SUBSTEP_S);
                step_spring(
                    &mut self.camera_shock_roll_deg,
                    &mut self.camera_shock_roll_vel,
                    24.0,
                    0.82,
                    sub,
                );
                remaining -= sub;
            }
        } else {
            let omega = self
                .spring_omega_n
                .clamp(SPRING_OMEGA_MIN, SPRING_OMEGA_MAX);
            let zeta = self.spring_zeta.clamp(0.2, 2.0);
            let mut remaining = dt;
            while remaining > 0.0 {
                let sub = remaining.min(MAX_SPRING_SUBSTEP_S);
                step_spring(
                    &mut self.spring_z_m,
                    &mut self.spring_z_vel,
                    omega,
                    zeta,
                    sub,
                );
                step_spring(
                    &mut self.spring_pitch_deg,
                    &mut self.spring_pitch_vel,
                    omega,
                    zeta,
                    sub,
                );
                step_spring(
                    &mut self.spring_roll_deg,
                    &mut self.spring_roll_vel,
                    (omega * 0.68).max(24.0),
                    0.66,
                    sub,
                );
                step_spring(
                    &mut self.spring_yaw_deg,
                    &mut self.spring_yaw_vel,
                    (omega * 0.64).max(23.0),
                    0.66,
                    sub,
                );
                step_spring(
                    &mut self.spring_x_m,
                    &mut self.spring_x_vel,
                    (omega * 0.72).max(26.0),
                    0.70,
                    sub,
                );
                step_spring(
                    &mut self.camera_shock_roll_deg,
                    &mut self.camera_shock_roll_vel,
                    30.0,
                    0.68,
                    sub,
                );
                remaining -= sub;
            }
            // Decay any leftover hand lag smoothly when switching off a shaped-recoil firearm.
            let a = 1.0 - (-dt * 24.0).exp();
            self.hand_lag_z_m += (self.spring_z_m - self.hand_lag_z_m) * a;
            self.hand_lag_pitch_deg += (self.spring_pitch_deg - self.hand_lag_pitch_deg) * a;
        }
        self.bolt_vibe_phase_s = (self.bolt_vibe_phase_s + dt) % 10.0;
        self.bolt_vibe_amp *= (-dt * 18.0).exp();
        if self.bolt_vibe_amp < 1e-4 {
            self.bolt_vibe_amp = 0.0;
        }

        // Layer 3: Lissajous breath sway + LCtrl hold-breath stamina & exhaustion.
        self.breath_phase_s = (self.breath_phase_s + dt) % 1000.0;
        let sway_scale = if self.breath_exhausted_s > 0.0 {
            self.breath_exhausted_s = (self.breath_exhausted_s - dt).max(0.0);
            self.hold_breath_used_s = (self.hold_breath_used_s - dt).max(0.0);
            1.65
        } else if ads && hold_breath && self.hold_breath_used_s < HOLD_BREATH_MAX_S {
            self.hold_breath_used_s += dt;
            if self.hold_breath_used_s >= HOLD_BREATH_MAX_S {
                self.breath_exhausted_s = HOLD_BREATH_EXHAUST_S;
            }
            HOLD_BREATH_DAMPING_MULT
        } else {
            self.hold_breath_used_s = (self.hold_breath_used_s - dt * 1.2).max(0.0);
            1.0
        };

        let base_amp_deg = if ads { 0.14 } else { 0.24 };
        self.breath_sway_deg = [
            (TAU * 0.11 * self.breath_phase_s).sin() * base_amp_deg * sway_scale,
            (TAU * 0.22 * self.breath_phase_s).sin() * base_amp_deg * sway_scale,
        ];

        // Layer 4: passive barrel cooling (`-0.015/s`, `1.35×` rain, `3.0×` water).
        self.heat_01 = cool_barrel_heat(self.heat_01, dt, in_rain, in_water);
    }

    /// High-frequency mechanical bolt/carrier vibration along Z (meters).
    pub fn bolt_vibe_z_m(&self) -> f32 {
        (TAU * 55.0 * self.bolt_vibe_phase_s).sin() * 0.0038 * self.bolt_vibe_amp
    }

    /// High-frequency mechanical horizontal micro-chatter (degrees).
    pub fn bolt_vibe_yaw_deg(&self) -> f32 {
        (TAU * 48.0 * self.bolt_vibe_phase_s + 1.1).sin() * 0.42 * self.bolt_vibe_amp
    }

    /// Lagging Z offset of hands relative to the weapon body during shaped heavy recoil (meters).
    /// Zero for standard rifle spring recoil so rifles are unaffected.
    pub fn hand_lag_delta_z_m(&self) -> f32 {
        if self.shaped_profile.is_some() {
            (self.hand_lag_z_m - self.spring_z_m).clamp(-0.045, 0.045)
        } else {
            0.0
        }
    }

    /// Lagging pitch offset of hands relative to the weapon body during shaped heavy recoil (degrees).
    pub fn hand_lag_delta_pitch_deg(&self) -> f32 {
        if self.shaped_profile.is_some() {
            (self.hand_lag_pitch_deg - self.spring_pitch_deg).clamp(-6.0, 6.0)
        } else {
            0.0
        }
    }

    /// True while a shaped recoil profile with `suppress_clip_recoil` is actively driving the weapon.
    pub fn suppresses_clip_recoil(&self) -> bool {
        self.shaped_profile
            .is_some_and(|vr| vr.suppress_clip_recoil)
    }

    /// Barrel heat dispersion degradation (`1.0` until `heat_01 > 0.72`, up to `1.45×` at `1.0`).
    pub fn heat_moa_mult(&self) -> f32 {
        if !self.heat_01.is_finite() || self.heat_01 <= 0.72 {
            1.0
        } else {
            1.0 + 0.45 * ((self.heat_01 - 0.72) / 0.28).clamp(0.0, 1.0)
        }
    }
}

/// Computes cooled barrel `heat_01` after `dt` seconds in dry air, rain (`1.35×`), or water (`3.0×`).
pub fn cool_barrel_heat(heat_01: f32, dt: f32, in_rain: bool, in_water: bool) -> f32 {
    if !heat_01.is_finite() {
        return 0.0;
    }
    let clamped = heat_01.clamp(0.0, 1.0);
    if !dt.is_finite() || dt <= 0.0 {
        return clamped;
    }
    let env_mult = if in_water {
        HEAT_COOL_WATER_MULT
    } else if in_rain {
        HEAT_COOL_RAIN_MULT
    } else {
        1.0
    };
    (clamped - HEAT_COOL_RATE_PER_S * env_mult * dt).clamp(0.0, 1.0)
}

/// 3-phase heavy impulse curve: sharp ease-out rise (`0..tp`), heavy smooth return into subtle
/// residual dip (`tp..tp+tr`), and damped residual decay back to rest (`tp+tr..tp+tr+td`).
fn shaped_impulse_weights(t: f32, tp: f32, tr: f32, td: f32) -> (f32, f32) {
    const RESIDUAL_DIP: f32 = 0.08;
    if t <= 0.0 {
        return (1.0, 0.0);
    }
    if t <= tp {
        let u = (t / tp).clamp(0.0, 1.0);
        let rise = 1.0 - (1.0 - u).powi(3);
        (1.0 - rise, rise)
    } else if t <= tp + tr {
        let u = ((t - tp) / tr).clamp(0.0, 1.0);
        let s = u * u * (3.0 - 2.0 * u);
        (0.0, 1.0 - (1.0 + RESIDUAL_DIP) * s)
    } else if t <= tp + tr + td {
        let u = ((t - tp - tr) / td).clamp(0.0, 1.0);
        let s = u * u * (3.0 - 2.0 * u);
        (0.0, -RESIDUAL_DIP * (1.0 - s))
    } else {
        (0.0, 0.0)
    }
}

fn step_spring(x: &mut f32, v: &mut f32, omega_n: f32, zeta: f32, dt: f32) {
    let acc = -(omega_n * omega_n) * *x - 2.0 * zeta * omega_n * *v;
    *v += acc * dt;
    *x += *v * dt;
    if !x.is_finite() || !v.is_finite() {
        *x = 0.0;
        *v = 0.0;
    }
}

fn sanitize_clamped(v: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        fallback
    }
}
