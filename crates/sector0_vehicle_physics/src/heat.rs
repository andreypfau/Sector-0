/// Weapon barrel thermal state normalized to `[0.0, 1.0]` with overheat lockout hysteresis.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BarrelHeatState {
    pub heat: f32,
    pub overheated: bool,
}

const OVERHEAT_CLEAR_THRESHOLD: f32 = 0.35;

impl BarrelHeatState {
    /// Returns `true` when the barrel is not locked out by overheating.
    pub fn can_fire(&self) -> bool {
        !self.overheated
    }
}

/// Adds per-shot heat clamped to `[0.0, 1.0]` and latches `overheated` at `1.0`.
pub fn add_shot_heat(state: &mut BarrelHeatState, heat_per_shot: f32) {
    if !state.heat.is_finite() {
        state.heat = 0.0;
    }
    if !heat_per_shot.is_finite() || heat_per_shot <= 0.0 {
        return;
    }
    state.heat = (state.heat + heat_per_shot).clamp(0.0, 1.0);
    if state.heat >= 1.0 {
        state.overheated = true;
    }
}

/// Cools the barrel over `dt` seconds and clears `overheated` below the hysteresis threshold.
pub fn step_heat(state: &mut BarrelHeatState, cool_rate_per_sec: f32, dt: f32) {
    if !state.heat.is_finite() {
        state.heat = 0.0;
        state.overheated = false;
    }
    if !dt.is_finite() || dt <= 0.0 || !cool_rate_per_sec.is_finite() || cool_rate_per_sec <= 0.0 {
        return;
    }
    state.heat = (state.heat - cool_rate_per_sec * dt).clamp(0.0, 1.0);
    if state.overheated && state.heat <= OVERHEAT_CLEAR_THRESHOLD {
        state.overheated = false;
    }
}
