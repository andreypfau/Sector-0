use serde::{Deserialize, Serialize};

/// Distance range (`m`) over which barrel penetration into a wall ramps obstruction `0.0 -> 1.0`.
pub const OBSTRUCTION_SPAN_M: f32 = 0.42;

/// Obstruction fraction above which the rifle transitions from `Retracted` to `HighReady`/`SideTuck`.
pub const OBSTRUCTION_HIGH_READY_THRESHOLD: f32 = 0.40;

/// Obstruction fraction at or above which ADS is cancelled and firing is blocked.
pub const OBSTRUCTION_FIRE_BLOCK_THRESHOLD: f32 = 0.55;

/// Minimum overhead clearance (`m`) required to raise the barrel into `HighReady` instead of `SideTuck`.
pub const OBSTRUCTION_HIGH_READY_UP_CLEARANCE_M: f32 = 0.45;

/// Two-stage physical wall-obstruction weapon pose (Spec §5.2).
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ObstructionPose {
    #[default]
    Clear = 0,
    Retracted = 1,
    HighReady = 2,
    SideTuck = 3,
}

/// Computes normalized barrel obstruction `((L_eff - d) / 0.42).clamp(0.0, 1.0)`.
///
/// Non-finite distances (including `f32::INFINITY` for no obstacle hit) return `0.0`.
pub fn compute_obstruction_01(effective_barrel_len_m: f32, nearest_hit_dist_m: f32) -> f32 {
    if !effective_barrel_len_m.is_finite()
        || effective_barrel_len_m <= 0.0
        || !nearest_hit_dist_m.is_finite()
    {
        return 0.0;
    }
    let dist = nearest_hit_dist_m.max(0.0);
    ((effective_barrel_len_m - dist) / OBSTRUCTION_SPAN_M).clamp(0.0, 1.0)
}

/// Classifies the physical 1P/3P weapon pose from `obstruction_01` and overhead clearance `up_clearance_m`.
pub fn classify_obstruction(obstruction_01: f32, up_clearance_m: f32) -> ObstructionPose {
    if !obstruction_01.is_finite() || obstruction_01 <= 0.0 {
        return ObstructionPose::Clear;
    }
    if obstruction_01 <= OBSTRUCTION_HIGH_READY_THRESHOLD {
        return ObstructionPose::Retracted;
    }
    if up_clearance_m.is_finite() && up_clearance_m >= OBSTRUCTION_HIGH_READY_UP_CLEARANCE_M {
        ObstructionPose::HighReady
    } else {
        ObstructionPose::SideTuck
    }
}

/// Returns `true` when barrel obstruction is severe enough (`>= 0.55`) to block ADS and firing.
pub fn is_obstruction_fire_blocked(obstruction_01: f32) -> bool {
    !obstruction_01.is_finite() || obstruction_01 >= OBSTRUCTION_FIRE_BLOCK_THRESHOLD
}

/// Server-side anti-wall-clip check on the `eye_pos -> muzzle_world` segment.
///
/// Any solid hit strictly before the muzzle (`0.0 <= t < 1.0`), or non-finite `t`, blocks the shot.
pub fn is_muzzle_shot_blocked(eye_to_muzzle_hit_t: Option<f32>) -> bool {
    match eye_to_muzzle_hit_t {
        None => false,
        Some(t) => !t.is_finite() || (0.0..1.0).contains(&t),
    }
}
