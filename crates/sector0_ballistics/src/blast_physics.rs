//! Pure-simulation blast overpressure, muzzle blast TNT equivalence,
//! acoustic shockwave arrival timing, and Weber-Fechner shell-shock intensity.

/// Standard speed of sound in air at 20 deg C, 1 atm (`m/s`).
pub const SPEED_OF_SOUND_MPS: f32 = 343.0;
/// Minimum peak overpressure (`kPa`) that triggers first-stage mild concussion / tinnitus onset.
pub const CONCUSSION_MILD_ONSET_MIN_KPA: f32 = 0.85;
/// Minimum peak overpressure (`kPa`, ~163 dB SPL) that triggers sensory concussion.
pub const CONCUSSION_MIN_OVERPRESSURE_KPA: f32 = 2.8;
/// Peak overpressure (`kPa`, ~188 dB SPL) at which concussion intensity saturates at `1.0`.
pub const CONCUSSION_MAX_OVERPRESSURE_KPA: f32 = 52.0;

const MIN_BLAST_DIST_M: f32 = 0.5;
const SMALL_CHARGE_REF_KG: f32 = 0.85;
const SMALL_CHARGE_GURNEY_EXP: f32 = 0.15;

/// Computes peak incident blast overpressure (`kPa`) using Hopkinson-Cranz cube-root scaling
/// ($Z = R / W^{1/3}$) and the Sadovsky formula ($\Delta P = 95/Z + 390/Z^2 + 1300/Z^3$),
/// attenuated for small charges (`W < 0.85 kg`) per Gurney-Bowen scaling and by `los_mult`.
pub fn compute_overpressure_kpa(tnt_eq_kg: f32, dist_m: f32, los_mult: f32) -> f32 {
    if !tnt_eq_kg.is_finite()
        || tnt_eq_kg <= 0.0
        || !dist_m.is_finite()
        || dist_m < 0.0
        || !los_mult.is_finite()
        || los_mult <= 0.0
    {
        return 0.0;
    }
    let w_cbrt = tnt_eq_kg.cbrt();
    if !w_cbrt.is_finite() || w_cbrt <= 1e-6 {
        return 0.0;
    }
    let r = dist_m.max(MIN_BLAST_DIST_M);
    let z = r / w_cbrt;
    if !z.is_finite() || z <= 1e-6 {
        return 0.0;
    }
    let z2 = z * z;
    let z3 = z2 * z;
    let sadovsky = 95.0 / z + 390.0 / z2 + 1300.0 / z3;
    let small_charge_scale = if tnt_eq_kg < SMALL_CHARGE_REF_KG {
        (tnt_eq_kg / SMALL_CHARGE_REF_KG).powf(SMALL_CHARGE_GURNEY_EXP)
    } else {
        1.0
    };
    let result = sadovsky * small_charge_scale * los_mult.clamp(0.0, 2.0);
    if result.is_finite() && result > 0.0 {
        result
    } else {
        0.0
    }
}

/// Estimates equivalent TNT charge mass (`kg`) for main cannon muzzle blast (`>= 100 mm`):
/// smoothbore `120/125 mm` -> `~0.16 kg`, howitzer `152/155 mm` with muzzle brake -> `~0.42 kg`.
pub fn muzzle_blast_tnt_eq_kg(caliber_mm: f32, has_muzzle_brake: bool) -> f32 {
    if !caliber_mm.is_finite() || caliber_mm < 100.0 {
        return 0.0;
    }
    let ratio = caliber_mm / 122.5;
    let base = 0.16 * ratio * ratio * ratio;
    let brake_mult = if has_muzzle_brake { 1.33 } else { 1.0 };
    let eq = base * brake_mult;
    if eq.is_finite() && eq > 0.0 { eq } else { 0.0 }
}

/// Computes directional blast gain for a source aimed along `dir` toward a listener along
/// `to_listener`. Returns `1.0` when `directivity <= 0.0` (omnidirectional explosion);
/// for `directivity = 0.65` (cannon muzzle) yields `0.35` behind, `~0.70` abeam, `1.25` ahead.
pub fn directional_factor(dir: [f32; 3], to_listener: [f32; 3], directivity: f32) -> f32 {
    if !directivity.is_finite() || directivity <= 0.0 {
        return 1.0;
    }
    let Some(d) = normalize3(dir) else {
        return 1.0;
    };
    let Some(l) = normalize3(to_listener) else {
        return 1.0;
    };
    let k = directivity.clamp(0.0, 1.0);
    let cos_theta = (d[0] * l[0] + d[1] * l[1] + d[2] * l[2]).clamp(-1.0, 1.0);
    let front_lobe = (0.5 * (1.0 + cos_theta)).powf(1.35);
    let gain = (1.0 - k) + 1.385 * k * front_lobe;
    if gain.is_finite() && gain > 0.0 {
        gain
    } else {
        1.0
    }
}

/// Returns acoustic shockwave arrival delay (`s`) at distance `dist_m` (`dist_m / 343.0`).
pub fn shockwave_arrival_time_s(dist_m: f32) -> f32 {
    if !dist_m.is_finite() || dist_m <= 0.0 {
        return 0.0;
    }
    let t = dist_m / SPEED_OF_SOUND_MPS;
    if t.is_finite() && t > 0.0 { t } else { 0.0 }
}

/// Maps peak blast overpressure (`kPa`) across the mild onset band `[0.85, 2.8] kPa` into `[0.0, 1.0]`.
pub fn concussion_mild_onset_01(overpressure_kpa: f32) -> f32 {
    if !overpressure_kpa.is_finite() || overpressure_kpa <= CONCUSSION_MILD_ONSET_MIN_KPA {
        return 0.0;
    }
    if overpressure_kpa >= CONCUSSION_MIN_OVERPRESSURE_KPA {
        return 1.0;
    }
    ((overpressure_kpa - CONCUSSION_MILD_ONSET_MIN_KPA)
        / (CONCUSSION_MIN_OVERPRESSURE_KPA - CONCUSSION_MILD_ONSET_MIN_KPA))
        .clamp(0.0, 1.0)
}

/// Maps peak blast overpressure (`kPa`) to normalized shell-shock concussion intensity in `[0, 1]`
/// via Weber-Fechner logarithmic scaling (`0.0` at `<= 2.8 kPa`, `1.0` at `>= 52.0 kPa`).
pub fn concussion_intensity_01(overpressure_kpa: f32) -> f32 {
    if !overpressure_kpa.is_finite() || overpressure_kpa <= CONCUSSION_MIN_OVERPRESSURE_KPA {
        return 0.0;
    }
    if overpressure_kpa >= CONCUSSION_MAX_OVERPRESSURE_KPA {
        return 1.0;
    }
    let num = (overpressure_kpa / CONCUSSION_MIN_OVERPRESSURE_KPA).ln();
    let den = (CONCUSSION_MAX_OVERPRESSURE_KPA / CONCUSSION_MIN_OVERPRESSURE_KPA).ln();
    let val = num / den;
    if val.is_finite() {
        val.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Computes broadcast radius (`m`) for an omnidirectional explosion blast wave (`[35, 260] m`).
pub fn explosion_blast_max_radius_m(tnt_eq_kg: f32) -> f32 {
    if !tnt_eq_kg.is_finite() || tnt_eq_kg <= 0.0 {
        return 35.0;
    }
    (tnt_eq_kg.cbrt() * 55.0).clamp(35.0, 260.0)
}

fn normalize3(v: [f32; 3]) -> Option<[f32; 3]> {
    if !v[0].is_finite() || !v[1].is_finite() || !v[2].is_finite() {
        return None;
    }
    let len_sq = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if !len_sq.is_finite() || len_sq <= 1e-12 {
        return None;
    }
    let inv = 1.0 / len_sq.sqrt();
    Some([v[0] * inv, v[1] * inv, v[2] * inv])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concussion_mild_onset_band_maps_0_85_to_2_8_kpa() {
        assert!((CONCUSSION_MILD_ONSET_MIN_KPA - 0.85).abs() < 1e-6);
        assert_eq!(concussion_mild_onset_01(f32::NAN), 0.0);
        assert_eq!(concussion_mild_onset_01(0.84), 0.0);
        assert_eq!(concussion_mild_onset_01(0.85), 0.0);
        let mid = concussion_mild_onset_01(1.825);
        assert!(
            (0.45..=0.55).contains(&mid),
            "1.825 kPa midpoint must map near 0.5, got {mid}"
        );
        assert_eq!(concussion_mild_onset_01(2.8), 1.0);
        assert_eq!(concussion_mild_onset_01(12.0), 1.0);
    }
}
