use glam::DVec3;

use crate::{EwJamMode, PlacementMode};

pub const RADIO_JAM_POWER_P: f32 = 12.0;
/// Upward vertical reach multiplier relative to horizontal ground radius (tall sky-ward EW dome).
pub const JAMMER_UPWARD_REACH_MULT: f32 = 3.0;

impl EwJamMode {
    pub const fn half_bandwidth_khz(self) -> u16 {
        match self {
            Self::UavOnly => 0,
            Self::RadioNarrow => 500,
            Self::RadioWide => 12_000,
        }
    }

    pub const fn effective_radius_m(self, placement: PlacementMode) -> f32 {
        match (self, placement) {
            (Self::UavOnly, PlacementMode::Carried) => 28.0,
            (Self::UavOnly, PlacementMode::GroundDeployed) => 38.5,
            (Self::UavOnly, PlacementMode::VehicleMounted) => 45.5,
            (Self::RadioNarrow, PlacementMode::Carried) => 98.0,
            (Self::RadioNarrow, PlacementMode::GroundDeployed) => 140.0,
            (Self::RadioNarrow, PlacementMode::VehicleMounted) => 196.0,
            (Self::RadioWide, PlacementMode::Carried) => 38.5,
            (Self::RadioWide, PlacementMode::GroundDeployed) => 56.0,
            (Self::RadioWide, PlacementMode::VehicleMounted) => 77.0,
        }
    }
}

/// Anisotropic dome distance: horizontal (`XZ`) uses full scale (`1.0`), while upward altitude
/// (`+Y`, `dy > 0`) is scaled by `1 / JAMMER_UPWARD_REACH_MULT` so the jammer projects a tall sky-ward
/// dome without spilling as far horizontally around the ground.
pub fn jammer_dome_distance(target_pos: DVec3, jammer_pos: DVec3) -> f32 {
    let dx = target_pos.x - jammer_pos.x;
    let dz = target_pos.z - jammer_pos.z;
    let dy = target_pos.y - jammer_pos.y;
    let eff_dy = if dy > 0.0 {
        dy / f64::from(JAMMER_UPWARD_REACH_MULT)
    } else {
        dy
    };
    (dx * dx + dz * dz + eff_dy * eff_dy).sqrt() as f32
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JammerEmitter {
    pub id: u32,
    pub team_id: u8,
    pub pos: DVec3,
    pub active: bool,
    pub mode: EwJamMode,
    pub placement: PlacementMode,
    pub center_freq_khz: u32,
    pub half_bw_khz: u16,
}

/// Spectral overlap `[0, 1]` between receiver frequency and a jammer band with 300 kHz rolloff skirts.
pub fn band_overlap(rx_freq_khz: u32, center_freq_khz: u32, half_bw_khz: u16) -> f32 {
    if half_bw_khz == 0 {
        return 0.0;
    }
    let df = rx_freq_khz.abs_diff(center_freq_khz);
    let hb = half_bw_khz as u32;
    if df <= hb {
        1.0
    } else if df < hb + 300 {
        1.0 - ((df - hb) as f32 / 300.0)
    } else {
        0.0
    }
}

/// Total RF jamming power on a receiver frequency (team-agnostic friendly fire).
pub fn compute_radio_jamming(
    rx_pos: DVec3,
    rx_freq_khz: u32,
    jammers: &[JammerEmitter],
    occ_fn: impl Fn(DVec3, DVec3) -> u32,
) -> f32 {
    if !rx_pos.is_finite() {
        return 0.0;
    }
    let mut total = 0.0_f32;
    for j in jammers {
        if !j.active || !j.pos.is_finite() {
            continue;
        }
        match j.mode {
            EwJamMode::UavOnly => {
                let raw_d = rx_pos.distance(j.pos) as f32;
                if raw_d.is_finite() && raw_d < 6.0 {
                    total += 0.25 * (1.0 - raw_d / 6.0);
                }
            }
            EwJamMode::RadioNarrow | EwJamMode::RadioWide => {
                let overlap = band_overlap(rx_freq_khz, j.center_freq_khz, j.half_bw_khz);
                if overlap <= 0.0 {
                    continue;
                }
                let d = jammer_dome_distance(rx_pos, j.pos);
                if !d.is_finite() {
                    continue;
                }
                let r_jam = j.mode.effective_radius_m(j.placement);
                let max_d = 2.2 * r_jam;
                if d >= max_d {
                    continue;
                }
                let n_occ = occ_fn(rx_pos, j.pos).min(10) as f32;
                let l_occ = (-0.16 * n_occ).exp();
                let dist_term = (r_jam / d.max(5.0)).powf(2.4);
                let taper = (1.0 - (d / max_d).powi(4)).clamp(0.0, 1.0);
                total += overlap * RADIO_JAM_POWER_P * l_occ * dist_term * taper;
            }
        }
    }
    if total.is_finite() {
        total.max(0.0)
    } else {
        0.0
    }
}

/// Computes `(signal_q, jammer_01)` from signal strength, detune gain, and total jamming power.
pub fn compute_link_quality(signal_s: f32, tune_gain: f32, j_total: f32) -> (f32, f32) {
    if !signal_s.is_finite() || !tune_gain.is_finite() || !j_total.is_finite() {
        return (0.0, 0.0);
    }
    let s = signal_s.max(0.0);
    let g = tune_gain.clamp(0.0, 1.0);
    let j = j_total.max(0.0);
    let sinr = (s * g) / (0.04 + 0.85 * j);
    let signal_q = ((sinr / (sinr + 0.85)) * 1.15).clamp(0.0, 1.0);
    let jammer_01 = (j / (j + 2.4)).clamp(0.0, 1.0);
    (signal_q, jammer_01)
}

/// Total UAV-band jamming at `uav_pos` from active `UavOnly` emitters (`0.35x` friendly mult).
pub fn compute_uav_jamming(
    uav_pos: DVec3,
    uav_team: u8,
    jammers: &[JammerEmitter],
    occ_fn: impl Fn(DVec3, DVec3) -> u32,
) -> f32 {
    if !uav_pos.is_finite() {
        return 0.0;
    }
    let mut total = 0.0_f32;
    for j in jammers {
        if !j.active || j.mode != EwJamMode::UavOnly || !j.pos.is_finite() {
            continue;
        }
        let d = jammer_dome_distance(uav_pos, j.pos);
        if !d.is_finite() {
            continue;
        }
        let r_eff = j.mode.effective_radius_m(j.placement);
        let p_jam = match j.placement {
            PlacementMode::Carried => 1.00_f32,
            PlacementMode::GroundDeployed => 1.89_f32,
            PlacementMode::VehicleMounted => 2.64_f32,
        };
        let team_mult = if j.team_id == uav_team { 0.35 } else { 1.0 };
        let n_occ = occ_fn(uav_pos, j.pos).min(10) as f32;
        let l_occ = (-0.18 * n_occ).exp();
        total += team_mult * p_jam * l_occ * (r_eff / d.max(4.0)).powf(2.15);
    }
    if total.is_finite() {
        total.max(0.0)
    } else {
        0.0
    }
}

/// Normalizes raw UAV-band jamming power from [`compute_uav_jamming`] into `[0.0, 1.0]`,
/// matching the `j_eff / (j_eff + 1.25)` saturation curve used by UAV link quality.
pub fn normalize_uav_jammer_intensity_01(raw_jammer_int: f32, ew_susceptibility: f32) -> f32 {
    if !raw_jammer_int.is_finite()
        || !ew_susceptibility.is_finite()
        || raw_jammer_int <= 0.0
        || ew_susceptibility <= 0.0
    {
        return 0.0;
    }
    let j_eff = raw_jammer_int * ew_susceptibility.clamp(0.0, 1.0);
    if !j_eff.is_finite() || j_eff <= 0.0 {
        return 0.0;
    }
    (j_eff / (j_eff + 1.25)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_uav_jammer_intensity_rejects_zero_negative_and_non_finite() {
        assert_eq!(normalize_uav_jammer_intensity_01(0.0, 1.0), 0.0);
        assert_eq!(normalize_uav_jammer_intensity_01(5.0, 0.0), 0.0);
        assert_eq!(normalize_uav_jammer_intensity_01(-3.0, 0.8), 0.0);
        assert_eq!(normalize_uav_jammer_intensity_01(3.0, -0.5), 0.0);
        assert_eq!(normalize_uav_jammer_intensity_01(f32::NAN, 1.0), 0.0);
        assert_eq!(normalize_uav_jammer_intensity_01(1.0, f32::NAN), 0.0);
        assert_eq!(normalize_uav_jammer_intensity_01(f32::INFINITY, 1.0), 0.0);
        assert_eq!(
            normalize_uav_jammer_intensity_01(f32::NEG_INFINITY, 1.0),
            0.0
        );
        assert_eq!(normalize_uav_jammer_intensity_01(1.0, f32::INFINITY), 0.0);
        assert_eq!(
            normalize_uav_jammer_intensity_01(1.0, f32::NEG_INFINITY),
            0.0
        );
    }

    #[test]
    fn normalize_uav_jammer_intensity_scales_with_susceptibility_and_clamps_01() {
        let half = normalize_uav_jammer_intensity_01(1.25, 1.0);
        assert!((half - 0.5).abs() < 1e-6, "expected 0.5, got {half}");

        let low = normalize_uav_jammer_intensity_01(2.5, 0.45);
        let high = normalize_uav_jammer_intensity_01(2.5, 0.85);
        assert!(
            low > 0.0 && low < high && high < 1.0,
            "expected 0 < low ({low}) < high ({high}) < 1"
        );

        let clamped_susc = normalize_uav_jammer_intensity_01(2.5, 1.5);
        let unit_susc = normalize_uav_jammer_intensity_01(2.5, 1.0);
        assert!((clamped_susc - unit_susc).abs() < 1e-6);

        let huge = normalize_uav_jammer_intensity_01(10_000.0, 1.0);
        assert!(huge > 0.99 && huge <= 1.0, "expected (0.99, 1.0], got {huge}");

        let max_val = normalize_uav_jammer_intensity_01(f32::MAX, 1.0);
        assert!(
            max_val.is_finite() && (0.0..=1.0).contains(&max_val),
            "f32::MAX must remain finite in [0, 1], got {max_val}"
        );
    }
}
