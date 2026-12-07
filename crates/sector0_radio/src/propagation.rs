use glam::DVec3;

use crate::ReceiverKind;

pub const HANDHELD_BASE_RANGE_M: f32 = 750.0;
pub const VEHICLE_RX_GAIN: f32 = 1.55;
pub const HANDHELD_RX_GAIN: f32 = 1.0;

/// Analog detune response `(detune_01, tune_gain)` for `rx_khz` vs `tx_khz`.
pub fn detune_response(rx_khz: u32, tx_khz: u32) -> (f32, f32) {
    let df = rx_khz.abs_diff(tx_khz) as f32;
    if df <= 40.0 {
        (0.0, 1.0)
    } else if df <= 240.0 {
        let offset = df - 40.0;
        let detune_01 = offset / 200.0;
        let tune_gain = (-(offset / 95.0).powi(2)).exp();
        (detune_01, tune_gain)
    } else {
        (1.0, 0.0)
    }
}

/// Computes voice signal strength at the receiver including terrain occlusion and Faraday enclosure.
pub fn compute_voice_signal(
    tx_pos: DVec3,
    rx_pos: DVec3,
    rx_kind: ReceiverKind,
    enclosure_mult: f32,
    solid_voxels: u32,
) -> f32 {
    if !tx_pos.is_finite() || !rx_pos.is_finite() || !enclosure_mult.is_finite() {
        return 0.0;
    }
    let rx_gain = match rx_kind {
        ReceiverKind::VehicleCab => VEHICLE_RX_GAIN,
        ReceiverKind::OwnHandheld | ReceiverKind::PeerHandheld => HANDHELD_RX_GAIN,
    };
    let r_eff = HANDHELD_BASE_RANGE_M * rx_gain;
    let l_occ = (-0.20 * (solid_voxels.min(16) as f32)).exp();
    let d = tx_pos.distance(rx_pos) as f32;
    if !d.is_finite() {
        return 0.0;
    }
    let taper = (1.0 - ((d - 0.85 * r_eff).max(0.0) / (0.25 * r_eff))).clamp(0.0, 1.0);
    let signal =
        (l_occ * enclosure_mult.clamp(0.0, 1.0)) / (1.0 + (d / (0.45 * r_eff)).powf(2.1)) * taper;
    if signal.is_finite() {
        signal.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Computes map-wide 88.0 MHz station signal strength attenuated by overhead concrete/terrain cover.
pub fn compute_station_signal(overhead_voxels: u32) -> f32 {
    0.88 * (-0.08 * (overhead_voxels.min(5) as f32)).exp()
}
