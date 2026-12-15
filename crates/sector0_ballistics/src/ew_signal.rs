//! Electronic Warfare (EW) RF signal quality, terrain/building occlusion,
//! operator armor Faraday attenuation, and fiber-optic immunity model for UAVs.

use sector0_data::uav::{UavClass, UavSpec};

/// Background noise floor `N_0` used in the UAV SINR equation.
pub const UAV_RF_NOISE_FLOOR: f32 = 0.045;
/// Jammer coupling weight in the SINR denominator (`0.48 * J_eff`).
pub const UAV_JAMMER_COUPLING: f32 = 0.48;
/// Faraday cage signal multiplier when the UAV operator is inside enclosed armor (`-45%`).
pub const OPERATOR_ENCLOSED_SIGNAL_MULT: f32 = 0.55;
/// Exponential smoothing time constant (`s`) for link quality transitions.
pub const LINK_SMOOTH_TAU_S: f32 = 0.55;
/// Default EW susceptibility for `LoiteringHeavy` specs that omit `ew_susceptibility`.
pub const LOITERING_HEAVY_DEFAULT_EW_SUSCEPTIBILITY: f32 = 0.45;
/// Default command-link range (`m`) for `LoiteringHeavy` specs that omit `radio_range_m`.
pub const LOITERING_HEAVY_DEFAULT_RADIO_RANGE_M: f32 = 9000.0;

/// Inputs required to evaluate authoritative RF/fiber link quality for one UAV.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UavLinkQuery {
    /// 3D distance (`m`) from the UAV operator to the UAV.
    pub operator_distance_m: f32,
    /// Nominal RF control-link range (`m`) from [`UavSpec::radio_range_m`].
    pub radio_range_m: f32,
    /// UAV susceptibility multiplier in `[0, 1]` from [`effective_ew_susceptibility`].
    pub ew_susceptibility: f32,
    /// Number of solid occluding voxels on the operator-to-UAV line of sight.
    pub n_occ_op: u32,
    /// Whether the operator is seated inside enclosed vehicle armor (`×0.55` signal).
    pub operator_enclosed_in_armor: bool,
    /// Whether a fiber-optic spool module is installed on this UAV.
    pub fiber_optic: bool,
    /// Whether the fiber-optic filament has snapped (`fiber_optic && fiber_snapped` -> `0.0`).
    pub fiber_snapped: bool,
    /// Raw UAV-band jamming scalar returned by `sector0_radio::jamming::compute_uav_jamming`
    /// / `EwJammerRegistry::query_uav_jamming`.
    pub j_total: f32,
}

impl UavLinkQuery {
    /// Builds a [`UavLinkQuery`] directly from a [`UavSpec`] and runtime link/jammer inputs.
    pub fn from_spec(
        spec: &UavSpec,
        operator_distance_m: f32,
        n_occ_op: u32,
        operator_enclosed_in_armor: bool,
        fiber_optic: bool,
        fiber_snapped: bool,
        j_total: f32,
    ) -> Self {
        Self {
            operator_distance_m,
            radio_range_m: effective_radio_range_m(spec),
            ew_susceptibility: effective_ew_susceptibility(spec),
            n_occ_op,
            operator_enclosed_in_armor,
            fiber_optic,
            fiber_snapped,
            j_total,
        }
    }
}

/// Evaluated RF/fiber link quality, normalized jammer intensity for shaders, and degradation tier.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UavLinkResult {
    /// Link quality in `[0.0, 1.0]`.
    pub link_q: f32,
    /// Normalized EW jammer strength in `[0.0, 1.0]` fed to `s0_uav_signal.fsh`.
    pub jammer_intensity_01: f32,
    /// Five-tier signal quality grade (`1` = clean, `2` = light, `3` = heavy, `4` = sync loss, `5` = link lost).
    pub signal_tier: u8,
}

/// Returns the effective EW susceptibility `[0, 1]` for `spec`, defaulting to `0.45` for
/// [`UavClass::LoiteringHeavy`] when `spec.ew_susceptibility <= 0.0` (e.g. `shahed_136.uav.json`).
pub fn effective_ew_susceptibility(spec: &UavSpec) -> f32 {
    if spec.ew_susceptibility.is_finite() && spec.ew_susceptibility > 0.0 {
        spec.ew_susceptibility.clamp(0.0, 1.0)
    } else if spec.class == UavClass::LoiteringHeavy {
        LOITERING_HEAVY_DEFAULT_EW_SUSCEPTIBILITY
    } else {
        0.0
    }
}

/// Returns the effective RF link range (`m`) for `spec`, defaulting to `9000.0 m` for
/// [`UavClass::LoiteringHeavy`] when `spec.radio_range_m <= 0.0`.
pub fn effective_radio_range_m(spec: &UavSpec) -> f32 {
    if spec.radio_range_m.is_finite() && spec.radio_range_m > 0.0 {
        spec.radio_range_m
    } else if spec.class == UavClass::LoiteringHeavy {
        LOITERING_HEAVY_DEFAULT_RADIO_RANGE_M
    } else {
        0.0
    }
}

/// Computes the operator's useful RF control signal strength `S_ctrl` accounting for
/// voxel terrain/building occlusion (`exp(-0.22 * min(n_occ, 14))`), enclosed armor Faraday
/// attenuation (`×0.55`), and range rolloff beyond `0.85 * R_ctrl`.
pub fn compute_operator_signal_strength(
    operator_distance_m: f32,
    radio_range_m: f32,
    n_occ_op: u32,
    operator_enclosed_in_armor: bool,
) -> f32 {
    if !operator_distance_m.is_finite()
        || operator_distance_m < 0.0
        || !radio_range_m.is_finite()
        || radio_range_m <= 0.0
    {
        return 0.0;
    }

    let n_occ = n_occ_op.min(14) as f32;
    let armor_mult = if operator_enclosed_in_armor {
        OPERATOR_ENCLOSED_SIGNAL_MULT
    } else {
        1.0
    };
    let l_occ = (-0.22 * n_occ).exp() * armor_mult;

    let d_ratio = operator_distance_m / (0.42 * radio_range_m);
    // Smooth range taper starting at 55% of radio range prevents a flat 100% plateau followed by
    // an abrupt cliff when crossing terrain or chunk boundaries near max range.
    let range_taper = (1.0
        - ((operator_distance_m - 0.55 * radio_range_m).max(0.0) / (0.45 * radio_range_m))
            .powf(1.45))
    .clamp(0.0, 1.0);
    let s_ctrl = (l_occ / (1.0 + d_ratio * d_ratio)) * range_taper;
    if s_ctrl.is_finite() {
        s_ctrl.max(0.0)
    } else {
        0.0
    }
}

/// Maps a `[0, 1]` link quality scalar to its discrete degradation tier (`1..=5`).
pub fn classify_signal_tier(link_q: f32) -> u8 {
    if !link_q.is_finite() || link_q < 0.05 {
        5
    } else if link_q < 0.25 {
        4
    } else if link_q < 0.50 {
        3
    } else if link_q < 0.75 {
        2
    } else {
        1
    }
}

/// Computes authoritative UAV RF/fiber link quality, jammer intensity, and degradation tier.
///
/// Intact fiber-optic links (`fiber_optic && !fiber_snapped`) bypass RF attenuation and EW jamming
/// completely, returning `(link_q: 1.0, jammer_intensity_01: 0.0, signal_tier: 1)`.
pub fn compute_uav_link_quality(input: &UavLinkQuery) -> UavLinkResult {
    if input.fiber_optic {
        if !input.fiber_snapped {
            return UavLinkResult {
                link_q: 1.0,
                jammer_intensity_01: 0.0,
                signal_tier: 1,
            };
        }
        return UavLinkResult {
            link_q: 0.0,
            jammer_intensity_01: 0.0,
            signal_tier: 5,
        };
    }

    let s_ctrl = compute_operator_signal_strength(
        input.operator_distance_m,
        input.radio_range_m,
        input.n_occ_op,
        input.operator_enclosed_in_armor,
    );

    let susc = if input.ew_susceptibility.is_finite() {
        input.ew_susceptibility.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let raw_j = if input.j_total.is_finite() {
        input.j_total.max(0.0)
    } else {
        0.0
    };
    let j_eff = raw_j * susc;

    let denom = UAV_RF_NOISE_FLOOR + UAV_JAMMER_COUPLING * j_eff;
    let sinr = if denom > 1e-6 { s_ctrl / denom } else { 0.0 };
    let link_q = if sinr.is_finite() {
        ((sinr / (sinr + 1.0)) * 1.06).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let jammer_intensity_01 = if j_eff.is_finite() {
        (j_eff / (j_eff + 1.25)).clamp(0.0, 1.0)
    } else {
        0.0
    };

    UavLinkResult {
        link_q,
        jammer_intensity_01,
        signal_tier: classify_signal_tier(link_q),
    }
}

/// Applies first-order exponential smoothing (`tau = 0.18 s`) to `raw_link_q`.
pub fn smooth_link_quality(prev_link_q: f32, raw_link_q: f32, dt_s: f32) -> f32 {
    if !raw_link_q.is_finite() {
        return prev_link_q.clamp(0.0, 1.0);
    }
    if !prev_link_q.is_finite() || !dt_s.is_finite() || dt_s <= 0.0 {
        return raw_link_q.clamp(0.0, 1.0);
    }
    let alpha = (1.0 - (-dt_s / LINK_SMOOTH_TAU_S).exp()).clamp(0.0, 1.0);
    (prev_link_q + alpha * (raw_link_q - prev_link_q)).clamp(0.0, 1.0)
}
