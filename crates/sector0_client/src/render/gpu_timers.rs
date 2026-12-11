use bevy::prelude::*;
use serde::Serialize;

/// Per-pass GPU timing snapshot (EMA milliseconds) exposed to QA metrics.
#[derive(Resource, Clone, Copy, Debug, Default, Serialize)]
pub struct GpuPassTimings {
    pub timestamp_period_ns: f32,
    pub total_frame_ms: f32,
}

/// Converts a pair of raw `wgpu` timestamp query ticks into non-negative milliseconds,
/// safely handling zero period, wraparound (`end < start`), and non-finite inputs.
#[must_use]
pub fn ticks_to_ms(start_ticks: u64, end_ticks: u64, period_ns: f32) -> f32 {
    if !period_ns.is_finite() || period_ns <= 0.0 || end_ticks <= start_ticks {
        return 0.0;
    }
    let delta = (end_ticks - start_ticks) as f64;
    let ms = (delta * f64::from(period_ns)) / 1_000_000.0;
    if ms.is_finite() && (0.0..1000.0).contains(&ms) {
        ms as f32
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ticks_to_ms_handles_normal_wraparound_and_bad_period() {
        // 1_000_000 ticks at 1.0 ns/tick = 1.0 ms
        assert!((ticks_to_ms(100, 1_000_100, 1.0) - 1.0).abs() < 1e-4);
        // Wraparound / inverted ticks -> 0.0
        assert_eq!(ticks_to_ms(500, 100, 1.0), 0.0);
        // Invalid period -> 0.0
        assert_eq!(ticks_to_ms(0, 1000, f32::NAN), 0.0);
        assert_eq!(ticks_to_ms(0, 1000, -1.0), 0.0);
    }
}
