use glam::DVec3;

use crate::spec::WeaponClass;
use crate::stance::PlayerStance;

/// 1 MOA half-angle cone conversion (`pi / (180 * 60 * 2)` radians per MOA).
pub const MOA_TO_HALF_SIGMA_RAD: f32 = 0.000_145_4;

/// Default player Gaussian dispersion clamp in standard deviations (`±2.4σ`).
pub const PLAYER_DISPERSION_CLAMP_SIGMA: f32 = 2.4;

/// Hard upper clamp on evaluated player 1-sigma dispersion (`rad`).
pub const MAX_DISPERSION_SIGMA_RAD: f32 = 0.16;

/// Explicit hipfire spread tightening multiplier when a tactical laser is active.
pub const LASER_HIPFIRE_SPREAD_MULT: f32 = 0.72;

/// Duration (`s`) over which landing shock dispersion decays from `1.0` to `0.0`.
pub const LANDING_SHOCK_DECAY_S: f32 = 0.35;

/// Decay rate (`1/s`) for rapid-fire bloom between shots.
pub const RAPID_BLOOM_DECAY_PER_S: f32 = 1.6;

/// All runtime firearm, stance, locomotion, and medical inputs to `WeaponDispersionModel`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeaponDispersionInput {
    pub weapon_class: WeaponClass,
    /// Barrel mechanical accuracy in MOA (`<= 0.0` falls back to `default_base_moa(weapon_class)`).
    pub base_moa: f32,
    pub heat_01: f32,
    /// Continuous hipfire (`0.0`) to full ADS (`1.0`) blend.
    pub ads_01: f32,
    pub speed_mps: f32,
    pub stance: PlayerStance,
    pub mounted: bool,
    /// Consecutive ticks with stable ground contact (`< 2` is treated as airborne/jumping).
    pub steady_ground_ticks: u8,
    pub sprint_out_remaining_s: f32,
    pub landing_shock_01: f32,
    pub rapid_bloom_01: f32,
    /// Combined attachment hipfire multiplier from `EffectiveWeaponStats`.
    pub hipfire_spread_mult: f32,
    /// True when the weapon's tactical laser emitter (`LaserVis | LaserIr | FlashlightLaser`) is on.
    pub laser_active: bool,
    /// Medical arm-injury multiplier (`1.0` healthy, `> 1.0` injured).
    pub arm_injury_mult: f32,
    /// Normalized arm stamina (`0.0` exhausted .. `1.0` fresh).
    pub stamina_01: f32,
}

impl Default for WeaponDispersionInput {
    fn default() -> Self {
        Self {
            weapon_class: WeaponClass::Rifle,
            base_moa: default_base_moa(WeaponClass::Rifle),
            heat_01: 0.0,
            ads_01: 0.0,
            speed_mps: 0.0,
            stance: PlayerStance::Standing,
            mounted: false,
            steady_ground_ticks: 2,
            sprint_out_remaining_s: 0.0,
            landing_shock_01: 0.0,
            rapid_bloom_01: 0.0,
            hipfire_spread_mult: 1.0,
            laser_active: false,
            arm_injury_mult: 1.0,
            stamina_01: 1.0,
        }
    }
}

/// Output of `WeaponDispersionModel::evaluate` shared by server ballistics and client ADS wobble.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeaponDispersionOutput {
    /// Final 1-sigma cone half-angle (`rad`), clamped to `[mech_moa_rad, MAX_DISPERSION_SIGMA_RAD]`.
    pub sigma_rad: f32,
    /// Mechanical barrel dispersion floor (`rad`) including thermal heat expansion.
    pub mech_moa_rad: f32,
    /// Normalized visual ADS sight wobble drive (`0.0..=1.0`) for client viewmodel/camera feedback.
    pub ads_wobble_01: f32,
}

/// Pure deterministic soft-tactical weapon dispersion model (Tarkov/Insurgency hybrid).
pub struct WeaponDispersionModel;

impl WeaponDispersionModel {
    pub fn evaluate(input: &WeaponDispersionInput) -> WeaponDispersionOutput {
        let base_moa = if input.base_moa.is_finite() && input.base_moa > 0.0 {
            input.base_moa.clamp(0.1, 30.0)
        } else {
            default_base_moa(input.weapon_class)
        };
        let heat_01 = sanitize_unit(input.heat_01, 0.0);
        let heat_moa_mult = 1.0 + 0.65 * heat_01 * heat_01;
        let mech_moa_rad = base_moa * MOA_TO_HALF_SIGMA_RAD * heat_moa_mult;

        let ads_01 = sanitize_unit(input.ads_01, 0.0);
        let smooth_ads = ads_01 * ads_01 * (3.0 - 2.0 * ads_01);

        let speed_mps = sanitize_range(input.speed_mps, 0.0, 20.0, 0.0);
        let v_norm = (speed_mps / 4.3).clamp(0.0, 1.5);
        let move_curve = v_norm.powf(1.55);

        let ads_move = ads_move_coeff(input.weapon_class) * move_curve;

        let hip_mult_raw = sanitize_range(input.hipfire_spread_mult, 0.3, 2.5, 1.0);
        let hip_mult = if input.laser_active && hip_mult_raw > 0.99 {
            hip_mult_raw * LASER_HIPFIRE_SPREAD_MULT
        } else {
            hip_mult_raw
        };
        let hip_total = (hip_base_rad(input.weapon_class) + 0.014 * move_curve) * hip_mult;

        let core = lerp(hip_total, mech_moa_rad + ads_move, smooth_ads);
        let core_non_mech = (core - mech_moa_rad).max(0.0);

        let sprint_rem = sanitize_range(input.sprint_out_remaining_s, 0.0, 2.0, 0.0);
        let sprint_out_01 = (sprint_rem / 0.28).clamp(0.0, 1.0);
        let sprint_out = 0.032 * sprint_out_01;

        let airborne = if input.steady_ground_ticks < 2 {
            lerp(0.055, 0.028, smooth_ads)
        } else {
            0.0
        };

        let landing_01 = sanitize_unit(input.landing_shock_01, 0.0);
        let landing = 0.022 * landing_01;

        let bloom_01 = sanitize_unit(input.rapid_bloom_01, 0.0);
        let bloom = bloom_01 * lerp(0.018, 0.0075, smooth_ads);

        let stance_mult = if input.mounted {
            0.35
        } else {
            match input.stance {
                PlayerStance::Prone => 0.55,
                PlayerStance::Crouching => 0.78,
                PlayerStance::Standing => 1.0,
            }
        };

        let arm_injury = sanitize_range(input.arm_injury_mult, 1.0, 2.5, 1.0);
        let stamina_01 = sanitize_unit(input.stamina_01, 1.0);
        let stamina_deficit = 1.0 - stamina_01;
        let fatigue_mult = arm_injury * (1.0 + 0.35 * stamina_deficit * stamina_deficit);

        let dynamic_spread =
            (core_non_mech + sprint_out + airborne + landing + bloom) * stance_mult * fatigue_mult;
        let sigma_rad = (mech_moa_rad + dynamic_spread)
            .clamp(mech_moa_rad, MAX_DISPERSION_SIGMA_RAD.max(mech_moa_rad));

        let raw_wobble = (ads_move / 0.010) * 0.45
            + sprint_out_01 * 0.65
            + if input.steady_ground_ticks < 2 {
                0.85
            } else {
                0.0
            }
            + landing_01 * 0.55
            + bloom_01 * 0.30
            + stamina_deficit * stamina_deficit * 0.35
            + (arm_injury - 1.0) * 0.35;
        let ads_wobble_01 = (raw_wobble * stance_mult).clamp(0.0, 1.0);

        WeaponDispersionOutput {
            sigma_rad,
            mech_moa_rad,
            ads_wobble_01,
        }
    }
}

/// Default mechanical barrel MOA by firearm class when not explicitly configured.
pub const fn default_base_moa(class: WeaponClass) -> f32 {
    match class {
        WeaponClass::Sniper => 0.8,
        WeaponClass::Rifle => 2.0,
        WeaponClass::Pistol => 4.0,
        WeaponClass::Shotgun => 4.5,
    }
}

/// Sprint-to-fire dispersion readiness window (`s`) by firearm class.
pub const fn sprint_out_duration_s(class: WeaponClass) -> f32 {
    match class {
        WeaponClass::Pistol => 0.24,
        WeaponClass::Rifle | WeaponClass::Shotgun => 0.28,
        WeaponClass::Sniper => 0.32,
    }
}

const fn ads_move_coeff(class: WeaponClass) -> f32 {
    match class {
        WeaponClass::Rifle => 0.0045,
        WeaponClass::Pistol => 0.0030,
        WeaponClass::Sniper => 0.0085,
        WeaponClass::Shotgun => 0.0050,
    }
}

const fn hip_base_rad(class: WeaponClass) -> f32 {
    match class {
        WeaponClass::Rifle => 0.022,
        WeaponClass::Pistol => 0.018,
        WeaponClass::Sniper => 0.036,
        WeaponClass::Shotgun => 0.016,
    }
}

/// Deterministic 2D centered Gaussian sample via 3-sample Irwin-Hall per axis (`mean 0, std 1`),
/// clamped to `[-clamp_sigma, +clamp_sigma]`.
pub fn irwin_hall_gaussian_clamped(seed: u64, clamp_sigma: f32) -> (f32, f32) {
    let limit = if clamp_sigma.is_finite() && clamp_sigma > 0.0 {
        clamp_sigma.min(3.0)
    } else {
        0.0
    };
    if limit <= 0.0 {
        return (0.0, 0.0);
    }
    let mut state = seed ^ 0xD6E8_FEB8_6659_FD93;
    let gx = ((next_unit_f32(&mut state)
        + next_unit_f32(&mut state)
        + next_unit_f32(&mut state)
        - 1.5)
        * 2.0)
        .clamp(-limit, limit);
    let gy = ((next_unit_f32(&mut state)
        + next_unit_f32(&mut state)
        + next_unit_f32(&mut state)
        - 1.5)
        * 2.0)
        .clamp(-limit, limit);
    (gx, gy)
}

/// Offsets `aim_dir` within an orthonormal tangent plane using a clamped 2D Irwin-Hall Gaussian
/// (`±2.4σ`) of 1-sigma half-angle `sigma_rad`, returning a normalized direction vector.
pub fn apply_dispersion_cone(aim_dir: [f64; 3], sigma_rad: f32, seed: u64) -> [f64; 3] {
    let raw = DVec3::from_array(aim_dir);
    if !raw.is_finite() || raw.length_squared() <= 1e-12 {
        return [0.0, 0.0, -1.0];
    }
    let fwd = raw.normalize();
    if !sigma_rad.is_finite() || sigma_rad <= 0.0 {
        return fwd.to_array();
    }
    let clamped_sigma = f64::from(sigma_rad.clamp(0.0, 0.50));
    let up_ref = if fwd.y.abs() > 0.92 {
        DVec3::X
    } else {
        DVec3::Y
    };
    let right = fwd.cross(up_ref).normalize_or(DVec3::X);
    let up = right.cross(fwd).normalize_or(DVec3::Y);

    let (gx, gy) = irwin_hall_gaussian_clamped(seed, PLAYER_DISPERSION_CLAMP_SIGMA);
    let offset = right * (f64::from(gx) * clamped_sigma) + up * (f64::from(gy) * clamped_sigma);
    (fwd + offset).normalize_or(fwd).to_array()
}

/// Advances dynamic dispersion runtime fields by `dt_s` and detects sprint-exit and landing shocks.
#[allow(clippy::too_many_arguments)]
pub fn step_dispersion_dynamics(
    sprint_out_remaining_s: &mut f32,
    landing_shock_01: &mut f32,
    rapid_bloom_01: &mut f32,
    was_sprinting: &mut bool,
    was_airborne: &mut bool,
    sprinting_now: bool,
    airborne_now: bool,
    weapon_class: WeaponClass,
    dt_s: f32,
) {
    let dt = if dt_s.is_finite() && dt_s > 0.0 {
        dt_s.min(0.5)
    } else {
        0.0
    };
    let sprint_dur = sprint_out_duration_s(weapon_class);
    let cur_sprint = sanitize_range(*sprint_out_remaining_s, 0.0, 2.0, 0.0);
    if sprinting_now || *was_sprinting {
        // Keep sprint-out armed during active sprint and for one readiness window after stopping.
        *sprint_out_remaining_s = cur_sprint.max(sprint_dur);
    } else {
        *sprint_out_remaining_s = (cur_sprint - dt).max(0.0);
    }

    let cur_land = sanitize_unit(*landing_shock_01, 0.0);
    if *was_airborne && !airborne_now {
        *landing_shock_01 = 1.0;
    } else {
        *landing_shock_01 = (cur_land - dt / LANDING_SHOCK_DECAY_S).max(0.0);
    }

    let cur_bloom = sanitize_unit(*rapid_bloom_01, 0.0);
    *rapid_bloom_01 = (cur_bloom - dt * RAPID_BLOOM_DECAY_PER_S).max(0.0);

    *was_sprinting = sprinting_now;
    *was_airborne = airborne_now;
}

/// Adds a single-shot rapid-fire bloom impulse clamped to `[0.0, 1.0]`.
pub fn bump_rapid_bloom(rapid_bloom_01: &mut f32, weapon_class: WeaponClass) {
    let step = match weapon_class {
        WeaponClass::Rifle => 0.26,
        WeaponClass::Pistol => 0.28,
        WeaponClass::Sniper => 0.35,
        WeaponClass::Shotgun => 0.32,
    };
    let cur = sanitize_unit(*rapid_bloom_01, 0.0);
    *rapid_bloom_01 = (cur + step).clamp(0.0, 1.0);
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn sanitize_unit(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        fallback
    }
}

#[inline]
fn sanitize_range(v: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        fallback
    }
}

#[inline]
fn splitmix64_next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[inline]
fn next_unit_f32(state: &mut u64) -> f32 {
    ((splitmix64_next(state) >> 40) as f32) / ((1u32 << 24) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stationary_ads_equals_pure_mechanical_moa() {
        let out = WeaponDispersionModel::evaluate(&WeaponDispersionInput {
            weapon_class: WeaponClass::Rifle,
            base_moa: 2.0,
            ads_01: 1.0,
            speed_mps: 0.0,
            stance: PlayerStance::Standing,
            steady_ground_ticks: 4,
            ..Default::default()
        });
        let expected = 2.0 * MOA_TO_HALF_SIGMA_RAD;
        assert!((out.mech_moa_rad - expected).abs() < 1e-7);
        assert!((out.sigma_rad - expected).abs() < 1e-7);
        assert_eq!(out.ads_wobble_01, 0.0);

        // Hot barrel widens mechanical MOA cleanly via 1 + 0.65 * heat^2.
        let hot = WeaponDispersionModel::evaluate(&WeaponDispersionInput {
            weapon_class: WeaponClass::Rifle,
            base_moa: 2.0,
            heat_01: 1.0,
            ads_01: 1.0,
            steady_ground_ticks: 4,
            ..Default::default()
        });
        assert!((hot.mech_moa_rad - expected * 1.65).abs() < 1e-7);
        assert!((hot.sigma_rad - hot.mech_moa_rad).abs() < 1e-7);
    }

    #[test]
    fn movement_jump_sprint_out_and_laser_behave_monotonically() {
        let ads_still = WeaponDispersionModel::evaluate(&WeaponDispersionInput {
            ads_01: 1.0,
            ..Default::default()
        });
        let ads_walk = WeaponDispersionModel::evaluate(&WeaponDispersionInput {
            ads_01: 1.0,
            speed_mps: 4.3,
            ..Default::default()
        });
        let ads_sniper_walk = WeaponDispersionModel::evaluate(&WeaponDispersionInput {
            weapon_class: WeaponClass::Sniper,
            base_moa: 0.8,
            ads_01: 1.0,
            speed_mps: 4.3,
            ..Default::default()
        });
        assert!(ads_walk.sigma_rad > ads_still.sigma_rad * 10.0);
        assert!(ads_sniper_walk.sigma_rad > ads_walk.sigma_rad);
        assert!(ads_walk.ads_wobble_01 > 0.15);

        let hip_no_laser = WeaponDispersionModel::evaluate(&WeaponDispersionInput {
            ads_01: 0.0,
            hipfire_spread_mult: 1.0,
            laser_active: false,
            ..Default::default()
        });
        let hip_laser = WeaponDispersionModel::evaluate(&WeaponDispersionInput {
            ads_01: 0.0,
            hipfire_spread_mult: 1.0,
            laser_active: true,
            ..Default::default()
        });
        assert!(hip_laser.sigma_rad < hip_no_laser.sigma_rad * 0.76);

        let hip_jump = WeaponDispersionModel::evaluate(&WeaponDispersionInput {
            ads_01: 0.0,
            steady_ground_ticks: 0,
            ..Default::default()
        });
        let hip_sprint_out = WeaponDispersionModel::evaluate(&WeaponDispersionInput {
            ads_01: 0.0,
            sprint_out_remaining_s: 0.28,
            ..Default::default()
        });
        assert!(hip_jump.sigma_rad > hip_no_laser.sigma_rad + 0.05);
        assert!(hip_sprint_out.sigma_rad > hip_no_laser.sigma_rad + 0.03);
        assert!(hip_jump.ads_wobble_01 >= 0.80);

        // Mounted stance tightens hipfire without ever dropping below mech_moa_rad.
        let mounted_hip = WeaponDispersionModel::evaluate(&WeaponDispersionInput {
            ads_01: 0.0,
            mounted: true,
            ..Default::default()
        });
        assert!(mounted_hip.sigma_rad < hip_no_laser.sigma_rad * 0.45);
        assert!(mounted_hip.sigma_rad >= mounted_hip.mech_moa_rad);
    }

    #[test]
    fn irwin_hall_gaussian_is_centered_unit_variance_and_clamped() {
        let n = 10_000_u64;
        let mut sum_x = 0.0_f64;
        let mut sum_y = 0.0_f64;
        let mut sum_x2 = 0.0_f64;
        let mut max_abs = 0.0_f32;
        for seed in 0..n {
            let (gx, gy) = irwin_hall_gaussian_clamped(seed, PLAYER_DISPERSION_CLAMP_SIGMA);
            max_abs = max_abs.max(gx.abs()).max(gy.abs());
            sum_x += f64::from(gx);
            sum_y += f64::from(gy);
            sum_x2 += f64::from(gx) * f64::from(gx);
        }
        let mean_x = sum_x / n as f64;
        let mean_y = sum_y / n as f64;
        let std_x = (sum_x2 / n as f64 - mean_x * mean_x).sqrt();
        assert!(mean_x.abs() < 0.03, "mean_x={mean_x}");
        assert!(mean_y.abs() < 0.03, "mean_y={mean_y}");
        assert!((0.92..=1.05).contains(&std_x), "std_x={std_x}");
        assert!(max_abs <= PLAYER_DISPERSION_CLAMP_SIGMA + 1e-6);
    }

    #[test]
    fn dispersion_cone_handles_vertical_aim_and_non_finite_inputs() {
        let up = apply_dispersion_cone([0.0, 1.0, 0.0], 0.02, 42);
        let len = DVec3::from_array(up).length();
        assert!((len - 1.0).abs() < 1e-9);
        assert!(up[1] > 0.90);

        let safe = apply_dispersion_cone([f64::NAN, 0.0, -1.0], f32::NAN, 7);
        assert_eq!(safe, [0.0, 0.0, -1.0]);

        let nan_out = WeaponDispersionModel::evaluate(&WeaponDispersionInput {
            base_moa: f32::NAN,
            heat_01: f32::INFINITY,
            ads_01: f32::NAN,
            speed_mps: f32::NEG_INFINITY,
            sprint_out_remaining_s: f32::NAN,
            landing_shock_01: f32::NAN,
            rapid_bloom_01: f32::NAN,
            hipfire_spread_mult: f32::NAN,
            arm_injury_mult: f32::NAN,
            stamina_01: f32::NAN,
            ..Default::default()
        });
        assert!(nan_out.sigma_rad.is_finite());
        assert!(nan_out.mech_moa_rad.is_finite());
        assert!(nan_out.ads_wobble_01.is_finite());
    }

    #[test]
    fn step_dispersion_dynamics_tracks_sprint_out_landing_and_bloom() {
        let mut sprint_out = 0.0;
        let mut landing = 0.0;
        let mut bloom = 0.0;
        let mut was_sprint = false;
        let mut was_air = false;

        // Sprinting arms sprint-out window.
        step_dispersion_dynamics(
            &mut sprint_out,
            &mut landing,
            &mut bloom,
            &mut was_sprint,
            &mut was_air,
            true,
            false,
            WeaponClass::Rifle,
            0.05,
        );
        assert!((sprint_out - 0.28).abs() < 1e-6);

        // Stopping sprint starts sprint-out decay on subsequent ticks.
        step_dispersion_dynamics(
            &mut sprint_out,
            &mut landing,
            &mut bloom,
            &mut was_sprint,
            &mut was_air,
            false,
            true,
            WeaponClass::Rifle,
            0.05,
        );
        assert!((sprint_out - 0.28).abs() < 1e-6);

        // Touching down from airborne triggers landing_shock_01 = 1.0 and sprint_out decays.
        step_dispersion_dynamics(
            &mut sprint_out,
            &mut landing,
            &mut bloom,
            &mut was_sprint,
            &mut was_air,
            false,
            false,
            WeaponClass::Rifle,
            0.05,
        );
        assert!((landing - 1.0).abs() < 1e-6);
        assert!(sprint_out < 0.24);

        // Decays completely over 0.35 s.
        for _ in 0..8 {
            step_dispersion_dynamics(
                &mut sprint_out,
                &mut landing,
                &mut bloom,
                &mut was_sprint,
                &mut was_air,
                false,
                false,
                WeaponClass::Rifle,
                0.05,
            );
        }
        assert_eq!(landing, 0.0);
        assert_eq!(sprint_out, 0.0);

        // Rapid fire bloom accumulates on burst and clears cleanly.
        bump_rapid_bloom(&mut bloom, WeaponClass::Rifle);
        bump_rapid_bloom(&mut bloom, WeaponClass::Rifle);
        assert!(bloom > 0.45);
        for _ in 0..10 {
            step_dispersion_dynamics(
                &mut sprint_out,
                &mut landing,
                &mut bloom,
                &mut was_sprint,
                &mut was_air,
                false,
                false,
                WeaponClass::Rifle,
                0.05,
            );
        }
        assert_eq!(bloom, 0.0);
    }
}
