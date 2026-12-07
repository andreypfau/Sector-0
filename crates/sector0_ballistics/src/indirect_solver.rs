use std::f32::consts::{FRAC_PI_2, PI, TAU};

use glam::DVec3;
use sector0_data::ammo::{RocketMotorDef, ShellDef};
use sector0_data::vehicle::{DeployKind, VehicleSpec};

use crate::projectile::{CANONICAL_DT_S, ProjectileState, step_guided_projectile};

const GOLDEN_INV_PHI: f32 = 0.618_034;
const GOLDEN_ITERS: usize = 16;
const ROOT_MAX_ITERS: usize = 20;
const ROOT_TOL_M: f32 = 0.05;
const OBSTACLE_SAMPLE_STRIDE_TICKS: usize = 5;
const TERMINAL_FINE_SAMPLE_WINDOW_S: f64 = 1.5;
const TERMINAL_FINE_SAMPLE_HORIZ_M: f64 = 45.0;
const MUZZLE_CLEARANCE_M: f64 = 3.0;
const TARGET_SURFACE_CLEARANCE_M: f64 = 3.0;
const CRATER_RIM_CLEARANCE_HORIZ_M: f64 = 16.0;
const CRATER_RIM_CLEARANCE_HEIGHT_M: f64 = 6.5;
const DR_DTHETA_STEP_RAD: f32 = 0.002;
const JACK_DISABLED_DISP_MULT: f32 = 1.8;
const MRSI_SETTLE_MARGIN_S: f32 = 0.35;

/// Indirect fire trajectory branch.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndirectArc {
    Low = 0,
    High = 1,
}

/// Reason an indirect ballistic fire solution is infeasible or obstructed.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndirectRejectReason {
    None = 0,
    OutOfRange = 1,
    TooClose = 2,
    ObstacleBlocked = 3,
    YawLimit = 4,
    CabHazard = 5,
    FccDisabled = 6,
    NotDeployed = 7,
}

/// 2D trajectory summary returned by [`simulate_ballistic_2d`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ballistic2DSample {
    pub range_m: f32,
    pub flight_time_s: f32,
    pub apex_y: f32,
    pub impact_angle_rad: f32,
}

/// Inputs to [`solve_indirect_ballistics`] and [`plan_mrsi_sequence`].
#[derive(Debug, Clone, PartialEq)]
pub struct IndirectSolveInput {
    pub origin: DVec3,
    pub target: DVec3,
    pub hull_yaw_rad: f32,
    pub arc: IndirectArc,
    pub charge_index: Option<u8>,
    pub is_deployed: bool,
    pub jack_disabled: bool,
    pub fcc_disabled: bool,
    pub aim_bloom: f32,
}

/// Complete indirect ballistic firing solution and dispersion ellipse.
#[derive(Debug, Clone, PartialEq)]
pub struct IndirectSolveResult {
    pub feasible: bool,
    pub reject_reason: IndirectRejectReason,
    pub resolved_charge: u8,
    pub target_world_yaw_rad: f32,
    pub target_hull_yaw_rad: f32,
    pub target_pitch_rad: f32,
    pub flight_time_s: f32,
    pub apex_y: f32,
    pub disp_long_m: f32,
    pub disp_lat_m: f32,
    pub obstacle_hit: Option<DVec3>,
}

/// Single scheduled shot in an MRSI (Multiple Rounds Simultaneous Impact) salvo.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MrsiShotPlan {
    pub charge_idx: u8,
    pub arc: IndirectArc,
    pub pitch_rad: f32,
    pub fire_delay_s: f32,
    pub flight_time_s: f32,
}

/// Unit world-space launch direction for Sector-0 axes (`-Z` forward, `+X` right, `+Y` up).
pub fn aim_dir_from_yaw_pitch(world_yaw_rad: f32, pitch_rad: f32) -> DVec3 {
    if !world_yaw_rad.is_finite() || !pitch_rad.is_finite() {
        return DVec3::NEG_Z;
    }
    let yaw = f64::from(world_yaw_rad);
    let pitch = f64::from(pitch_rad);
    let cos_p = pitch.cos();
    DVec3::new(-yaw.sin() * cos_p, pitch.sin(), -yaw.cos() * cos_p)
}

/// Scales a rocket motor's exit speed and thrust proportionally to the selected propellant/loft stage `v0`.
pub fn scaled_rocket_motor(shell: &ShellDef, v0: f32) -> Option<RocketMotorDef> {
    let motor = shell.rocket_motor.as_ref()?;
    let base_v0 = if motor.exit_velocity_mps.is_finite() && motor.exit_velocity_mps > 0.0 {
        motor.exit_velocity_mps
    } else if shell.muzzle_velocity_mps.is_finite() && shell.muzzle_velocity_mps > 0.0 {
        shell.muzzle_velocity_mps
    } else {
        return Some(motor.clone());
    };
    let scale = if v0.is_finite() && v0 > 0.0 {
        (v0 / base_v0).clamp(0.12, 2.0)
    } else {
        1.0
    };
    let sqrt_scale = scale.sqrt();
    let mut scaled = motor.clone();
    scaled.exit_velocity_mps = base_v0 * scale;
    scaled.burn_time_s = motor.burn_time_s * sqrt_scale;
    scaled.thrust_accel_mps2 = motor.thrust_accel_mps2 * sqrt_scale;
    Some(scaled)
}

/// Replays the exact canonical `step_guided_projectile` semi-implicit drag + gravity + rocket
/// boost loop in the vertical launch plane, interpolating the descending crossing of `target_y`.
#[allow(clippy::too_many_arguments)]
pub fn simulate_ballistic_2d(
    v0: f32,
    pitch_rad: f32,
    drag_coeff: f32,
    motor: Option<&RocketMotorDef>,
    start_y: f32,
    target_y: f32,
    max_time_s: f32,
    dt: f32,
) -> Option<Ballistic2DSample> {
    if !v0.is_finite()
        || v0 <= 0.0
        || !pitch_rad.is_finite()
        || pitch_rad.abs() > FRAC_PI_2
        || !drag_coeff.is_finite()
        || drag_coeff < 0.0
        || !start_y.is_finite()
        || !target_y.is_finite()
        || !max_time_s.is_finite()
        || max_time_s <= 0.0
        || !dt.is_finite()
        || dt <= 0.0
    {
        return None;
    }

    let p = f64::from(pitch_rad);
    let speed0 = f64::from(v0);
    let mut state = ProjectileState::new(
        DVec3::new(0.0, f64::from(start_y), 0.0),
        DVec3::new(0.0, speed0 * p.sin(), -speed0 * p.cos()),
        drag_coeff,
    );
    if let Some(m) = motor {
        state = state.with_rocket_motor(m.burn_time_s, m.thrust_accel_mps2);
    }

    let target_y_f64 = f64::from(target_y);
    let mut apex_y = f64::from(start_y);
    let max_steps = (f64::from(max_time_s) / f64::from(dt))
        .ceil()
        .clamp(1.0, 20_000.0) as usize;

    for _ in 0..max_steps {
        let t_prev = f64::from(state.age_s);
        let (prev, cur) = step_guided_projectile(&mut state, dt, None);
        if cur.y > apex_y {
            apex_y = cur.y;
        }
        if state.vel.y <= 0.0 && prev.y >= target_y_f64 && cur.y <= target_y_f64 && prev.y > cur.y {
            let alpha = ((prev.y - target_y_f64) / (prev.y - cur.y)).clamp(0.0, 1.0);
            let r_prev = -prev.z;
            let r_cur = -cur.z;
            let range_m = r_prev + alpha * (r_cur - r_prev);
            let flight_time_s = t_prev + alpha * f64::from(dt);
            let impact_angle_rad = (-state.vel.y).atan2((-state.vel.z).max(1e-9));
            return Some(Ballistic2DSample {
                range_m: range_m as f32,
                flight_time_s: flight_time_s as f32,
                apex_y: apex_y as f32,
                impact_angle_rad: impact_angle_rad as f32,
            });
        }
    }
    None
}

/// Computes ground impact dispersion ellipse semi-axes `(disp_long_m, disp_lat_m)` using
/// finite-difference `|dR/dtheta|` and vehicle dispersion modifiers.
#[allow(clippy::too_many_arguments)]
pub fn compute_dispersion_ellipse(
    spec: &VehicleSpec,
    shell: &ShellDef,
    v0: f32,
    pitch_rad: f32,
    range_m: f32,
    start_y: f32,
    target_y: f32,
    is_deployed: bool,
    jack_disabled: bool,
    aim_bloom: f32,
) -> (f32, f32) {
    let [az_mrad, el_mrad] = spec
        .indirect_fire
        .as_ref()
        .map_or([4.0, 4.0], |i| i.base_dispersion_mrad);
    let sigma_az = if az_mrad.is_finite() && az_mrad > 0.0 {
        az_mrad * 1e-3
    } else {
        0.004
    };
    let sigma_el = if el_mrad.is_finite() && el_mrad > 0.0 {
        el_mrad * 1e-3
    } else {
        0.004
    };

    let min_pitch = effective_min_pitch_rad(spec, is_deployed);
    let min_pitch = if min_pitch.is_finite() {
        min_pitch
    } else {
        0.0
    };
    let max_pitch = spec.turret.max_pitch_deg.to_radians().max(min_pitch);
    let max_time = effective_max_time_s(shell);
    let motor = scaled_rocket_motor(shell, v0);
    let p_plus = (pitch_rad + DR_DTHETA_STEP_RAD).min(max_pitch);
    let p_minus = (pitch_rad - DR_DTHETA_STEP_RAD).max(min_pitch);

    let r_plus = simulate_ballistic_2d(
        v0,
        p_plus,
        shell.drag_coeff,
        motor.as_ref(),
        start_y,
        target_y,
        max_time,
        CANONICAL_DT_S,
    )
    .map(|s| s.range_m);
    let r_minus = simulate_ballistic_2d(
        v0,
        p_minus,
        shell.drag_coeff,
        motor.as_ref(),
        start_y,
        target_y,
        max_time,
        CANONICAL_DT_S,
    )
    .map(|s| s.range_m);

    let dr_dtheta = match (r_plus, r_minus) {
        (Some(rp), Some(rm)) if (p_plus - p_minus).abs() > 1e-6 => {
            ((rp - rm) / (p_plus - p_minus)).abs()
        }
        (Some(rp), None) if (p_plus - pitch_rad).abs() > 1e-6 => {
            ((rp - range_m) / (p_plus - pitch_rad)).abs()
        }
        (None, Some(rm)) if (pitch_rad - p_minus).abs() > 1e-6 => {
            ((range_m - rm) / (pitch_rad - p_minus)).abs()
        }
        _ => range_m.max(0.0),
    };

    let bloom = if aim_bloom.is_finite() && aim_bloom > 0.0 {
        aim_bloom
    } else {
        1.0
    };
    let undeploy_mult = if !is_deployed {
        spec.deploy
            .as_ref()
            .map(|d| d.undeployed_dispersion_mult)
            .filter(|m| m.is_finite() && *m > 0.0)
            .unwrap_or(1.0)
    } else {
        1.0
    };
    let jack_mult = if jack_disabled {
        JACK_DISABLED_DISP_MULT
    } else {
        1.0
    };
    let mult = bloom * undeploy_mult * jack_mult;

    let safe_range = if range_m.is_finite() && range_m > 0.0 {
        range_m
    } else {
        0.0
    };
    // Keep a small floor near theta_opt where dR/dtheta passes through zero.
    let raw_long = (dr_dtheta * sigma_el).max(0.25 * safe_range * sigma_el);
    let raw_lat = safe_range * sigma_az;
    (raw_long * mult, raw_lat * mult)
}

/// Solves inverse indirect-fire ballistics (Low/High arc, AutoCharge, yaw/cab/deploy/FCC checks,
/// 3D trajectory obstacle raycast, and ground dispersion ellipse).
pub fn solve_indirect_ballistics<F>(
    spec: &VehicleSpec,
    shell: &ShellDef,
    input: &IndirectSolveInput,
    mut obstacle_check: F,
) -> IndirectSolveResult
where
    F: FnMut(DVec3, DVec3) -> Option<DVec3>,
{
    solve_indirect_inner(spec, shell, input, true, &mut obstacle_check)
}

fn solve_indirect_inner<F>(
    spec: &VehicleSpec,
    shell: &ShellDef,
    input: &IndirectSolveInput,
    allow_high_fallback: bool,
    obstacle_check: &mut F,
) -> IndirectSolveResult
where
    F: FnMut(DVec3, DVec3) -> Option<DVec3>,
{
    if !input.origin.is_finite()
        || !input.target.is_finite()
        || !input.hull_yaw_rad.is_finite()
        || !input.aim_bloom.is_finite()
    {
        return rejected(IndirectRejectReason::OutOfRange, 0.0, 0.0);
    }

    let delta = input.target - input.origin;
    let horiz_dist = delta.x.hypot(delta.z);
    let world_yaw = if horiz_dist > 1e-6 {
        (-delta.x).atan2(-delta.z) as f32
    } else {
        input.hull_yaw_rad
    };
    let hull_yaw = wrap_angle_pi(world_yaw - input.hull_yaw_rad);

    if input.fcc_disabled {
        return rejected(IndirectRejectReason::FccDisabled, world_yaw, hull_yaw);
    }
    if !input.is_deployed
        && let Some(deploy) = spec.deploy.as_ref()
        && !deploy.can_fire_undeployed
    {
        return rejected(IndirectRejectReason::NotDeployed, world_yaw, hull_yaw);
    }
    if let Some(min_yaw_deg) = spec.turret.min_yaw_deg
        && min_yaw_deg.is_finite()
        && hull_yaw < min_yaw_deg.to_radians()
    {
        return rejected(IndirectRejectReason::YawLimit, world_yaw, hull_yaw);
    }
    if let Some(max_yaw_deg) = spec.turret.max_yaw_deg
        && max_yaw_deg.is_finite()
        && hull_yaw > max_yaw_deg.to_radians()
    {
        return rejected(IndirectRejectReason::YawLimit, world_yaw, hull_yaw);
    }
    if horiz_dist < 1.0 {
        return rejected(IndirectRejectReason::TooClose, world_yaw, hull_yaw);
    }

    let candidates = collect_charge_candidates(shell, input.charge_index);
    if candidates.is_empty() {
        return rejected(IndirectRejectReason::OutOfRange, world_yaw, hull_yaw);
    }

    let min_pitch = effective_min_pitch_rad(spec, input.is_deployed);
    let max_pitch = spec.turret.max_pitch_deg.to_radians();
    if !min_pitch.is_finite() || !max_pitch.is_finite() || max_pitch <= min_pitch {
        return rejected(IndirectRejectReason::OutOfRange, world_yaw, hull_yaw);
    }

    let target_range = horiz_dist as f32;
    let start_y = input.origin.y as f32;
    let target_y = input.target.y as f32;
    let max_time = effective_max_time_s(shell);

    let low_fallback = match solve_candidates_for_arc(
        spec,
        shell,
        input,
        &candidates,
        input.arc,
        world_yaw,
        hull_yaw,
        min_pitch,
        max_pitch,
        target_range,
        start_y,
        target_y,
        max_time,
        obstacle_check,
    ) {
        Ok(sol) => return sol,
        Err(fallback) => fallback,
    };

    if allow_high_fallback
        && input.arc == IndirectArc::Low
        && spec
            .indirect_fire
            .as_ref()
            .is_none_or(|i| i.allow_high_angle)
        && low_fallback
            .as_ref()
            .is_some_and(|f| f.reject_reason == IndirectRejectReason::ObstacleBlocked)
        && let Ok(high_sol) = solve_candidates_for_arc(
            spec,
            shell,
            input,
            &candidates,
            IndirectArc::High,
            world_yaw,
            hull_yaw,
            min_pitch,
            max_pitch,
            target_range,
            start_y,
            target_y,
            max_time,
            obstacle_check,
        )
    {
        return high_sol;
    }

    low_fallback.unwrap_or_else(|| rejected(IndirectRejectReason::OutOfRange, world_yaw, hull_yaw))
}

#[allow(clippy::too_many_arguments)]
fn solve_candidates_for_arc<F>(
    spec: &VehicleSpec,
    shell: &ShellDef,
    input: &IndirectSolveInput,
    candidates: &[(u8, f32)],
    arc: IndirectArc,
    world_yaw: f32,
    hull_yaw: f32,
    min_pitch: f32,
    max_pitch: f32,
    target_range: f32,
    start_y: f32,
    target_y: f32,
    max_time: f32,
    obstacle_check: &mut F,
) -> Result<IndirectSolveResult, Option<IndirectSolveResult>>
where
    F: FnMut(DVec3, DVec3) -> Option<DVec3>,
{
    let mut best_fallback: Option<IndirectSolveResult> = None;
    let ordered: Vec<(u8, f32)> = if shell.rocket_motor.is_some()
        && arc == IndirectArc::Low
        && input.charge_index.is_none()
    {
        // Low-arc MLRS rockets always fly on the full-boost stage (strictly ascending -> last).
        candidates.last().copied().into_iter().collect()
    } else {
        candidates.to_vec()
    };

    for (charge_idx, v0) in ordered {
        let motor = scaled_rocket_motor(shell, v0);
        let solved = solve_pitch_for_charge(
            v0,
            shell.drag_coeff,
            motor.as_ref(),
            min_pitch,
            max_pitch,
            start_y,
            target_y,
            target_range,
            arc,
            max_time,
        );

        let (pitch_rad, sample) = match solved {
            Ok(pair) => pair,
            Err(reason) => {
                update_fallback(
                    &mut best_fallback,
                    IndirectSolveResult {
                        feasible: false,
                        reject_reason: reason,
                        resolved_charge: charge_idx,
                        target_world_yaw_rad: world_yaw,
                        target_hull_yaw_rad: hull_yaw,
                        target_pitch_rad: 0.0,
                        flight_time_s: 0.0,
                        apex_y: start_y,
                        disp_long_m: 0.0,
                        disp_lat_m: 0.0,
                        obstacle_hit: None,
                    },
                );
                continue;
            }
        };

        let (disp_long_m, disp_lat_m) = compute_dispersion_ellipse(
            spec,
            shell,
            v0,
            pitch_rad,
            target_range,
            start_y,
            target_y,
            input.is_deployed,
            input.jack_disabled,
            input.aim_bloom,
        );

        if is_cab_hazard(spec, hull_yaw, pitch_rad) {
            update_fallback(
                &mut best_fallback,
                IndirectSolveResult {
                    feasible: false,
                    reject_reason: IndirectRejectReason::CabHazard,
                    resolved_charge: charge_idx,
                    target_world_yaw_rad: world_yaw,
                    target_hull_yaw_rad: hull_yaw,
                    target_pitch_rad: pitch_rad,
                    flight_time_s: sample.flight_time_s,
                    apex_y: sample.apex_y,
                    disp_long_m,
                    disp_lat_m,
                    obstacle_hit: None,
                },
            );
            continue;
        }

        let obstacle_hit = trace_trajectory_obstacles(
            input.origin,
            input.target,
            world_yaw,
            pitch_rad,
            v0,
            shell,
            sample.flight_time_s,
            obstacle_check,
        );
        if let Some(hit) = obstacle_hit {
            update_fallback(
                &mut best_fallback,
                IndirectSolveResult {
                    feasible: false,
                    reject_reason: IndirectRejectReason::ObstacleBlocked,
                    resolved_charge: charge_idx,
                    target_world_yaw_rad: world_yaw,
                    target_hull_yaw_rad: hull_yaw,
                    target_pitch_rad: pitch_rad,
                    flight_time_s: sample.flight_time_s,
                    apex_y: sample.apex_y,
                    disp_long_m,
                    disp_lat_m,
                    obstacle_hit: Some(hit),
                },
            );
            continue;
        }

        return Ok(IndirectSolveResult {
            feasible: true,
            reject_reason: IndirectRejectReason::None,
            resolved_charge: charge_idx,
            target_world_yaw_rad: world_yaw,
            target_hull_yaw_rad: hull_yaw,
            target_pitch_rad: pitch_rad,
            flight_time_s: sample.flight_time_s,
            apex_y: sample.apex_y,
            disp_long_m,
            disp_lat_m,
            obstacle_hit: None,
        });
    }

    Err(best_fallback)
}

/// Schedules up to `max_rounds.min(mrsi_max_rounds)` distinct `(charge_idx, arc)` shots whose
/// staggered launch times converge simultaneously on target.
pub fn plan_mrsi_sequence<F>(
    spec: &VehicleSpec,
    shell: &ShellDef,
    input: &IndirectSolveInput,
    max_rounds: u8,
    mut obstacle_check: F,
) -> Vec<MrsiShotPlan>
where
    F: FnMut(DVec3, DVec3) -> Option<DVec3>,
{
    let Some(indirect) = spec.indirect_fire.as_ref() else {
        return Vec::new();
    };
    let cap = usize::from(max_rounds.min(indirect.mrsi_max_rounds));
    if cap == 0 {
        return Vec::new();
    }

    let charge_count = if shell.propellant_charges.is_empty() {
        1usize
    } else {
        shell.propellant_charges.len().min(usize::from(u8::MAX))
    };

    let mut candidates: Vec<MrsiShotPlan> = Vec::new();
    for charge_idx in 0..charge_count {
        for arc in [IndirectArc::High, IndirectArc::Low] {
            let mut cand_input = input.clone();
            cand_input.arc = arc;
            cand_input.charge_index = Some(charge_idx as u8);
            let sol = solve_indirect_inner(spec, shell, &cand_input, false, &mut obstacle_check);
            if sol.feasible
                && sol.reject_reason == IndirectRejectReason::None
                && sol.obstacle_hit.is_none()
            {
                candidates.push(MrsiShotPlan {
                    charge_idx: charge_idx as u8,
                    arc,
                    pitch_rad: sol.target_pitch_rad,
                    fire_delay_s: 0.0,
                    flight_time_s: sol.flight_time_s,
                });
            }
        }
    }

    candidates.sort_by(|a, b| b.flight_time_s.total_cmp(&a.flight_time_s));

    let elev_rate_rad_s = spec.turret.max_elevation_deg_per_sec.max(1.0).to_radians();
    let burst_reload_s = if indirect.mrsi_burst_reload_s.is_finite() {
        indirect.mrsi_burst_reload_s.max(0.0)
    } else {
        0.0
    };

    let mut selected: Vec<MrsiShotPlan> = Vec::with_capacity(cap);
    for cand in candidates {
        if selected.len() >= cap {
            break;
        }
        if let Some(prev) = selected.last() {
            let slew_s = (prev.pitch_rad - cand.pitch_rad).abs() / elev_rate_rad_s;
            // Elevation drive slews in parallel while the autoloader cycles the next modular charge.
            let min_gap_s = burst_reload_s.max(slew_s) + MRSI_SETTLE_MARGIN_S;
            if prev.flight_time_s - cand.flight_time_s < min_gap_s {
                continue;
            }
        }
        selected.push(cand);
    }

    if let Some(first_t) = selected.first().map(|s| s.flight_time_s) {
        for shot in &mut selected {
            shot.fire_delay_s = (first_t - shot.flight_time_s).max(0.0);
        }
    }
    selected
}

#[allow(clippy::too_many_arguments)]
fn solve_pitch_for_charge(
    v0: f32,
    drag_coeff: f32,
    motor: Option<&RocketMotorDef>,
    min_pitch: f32,
    max_pitch: f32,
    start_y: f32,
    target_y: f32,
    target_range: f32,
    arc: IndirectArc,
    max_time: f32,
) -> Result<(f32, Ballistic2DSample), IndirectRejectReason> {
    let eval = |pitch: f32| {
        simulate_ballistic_2d(
            v0,
            pitch,
            drag_coeff,
            motor,
            start_y,
            target_y,
            max_time,
            CANONICAL_DT_S,
        )
    };

    // Golden-section maximization of range over [min_pitch, max_pitch].
    let mut g_lo = min_pitch;
    let mut g_hi = max_pitch;
    let mut c = g_hi - GOLDEN_INV_PHI * (g_hi - g_lo);
    let mut d = g_lo + GOLDEN_INV_PHI * (g_hi - g_lo);
    let mut fc = eval(c).map_or(-1.0, |s| s.range_m);
    let mut fd = eval(d).map_or(-1.0, |s| s.range_m);

    for _ in 0..GOLDEN_ITERS {
        if fc < 0.0 && fd < 0.0 {
            // Neither point climbed high enough for target_y; move toward steeper pitch.
            g_lo = c;
            c = d;
            fc = fd;
            d = g_lo + GOLDEN_INV_PHI * (g_hi - g_lo);
            fd = eval(d).map_or(-1.0, |s| s.range_m);
        } else if fc > fd {
            g_hi = d;
            d = c;
            fd = fc;
            c = g_hi - GOLDEN_INV_PHI * (g_hi - g_lo);
            fc = eval(c).map_or(-1.0, |s| s.range_m);
        } else {
            g_lo = c;
            c = d;
            fc = fd;
            d = g_lo + GOLDEN_INV_PHI * (g_hi - g_lo);
            fd = eval(d).map_or(-1.0, |s| s.range_m);
        }
    }

    let theta_opt = 0.5 * (g_lo + g_hi);
    let opt_sample = eval(theta_opt).ok_or(IndirectRejectReason::OutOfRange)?;
    if target_range > opt_sample.range_m + ROOT_TOL_M {
        return Err(IndirectRejectReason::OutOfRange);
    }
    if (opt_sample.range_m - target_range).abs() <= ROOT_TOL_M {
        return Ok((theta_opt, opt_sample));
    }

    let (mut a, mut b, mut ra, mut rb, increasing) = match arc {
        IndirectArc::Low => {
            let min_sample = eval(min_pitch);
            if let Some(s) = min_sample {
                if target_range < s.range_m - ROOT_TOL_M {
                    return Err(IndirectRejectReason::TooClose);
                }
                if (s.range_m - target_range).abs() <= ROOT_TOL_M {
                    return Ok((min_pitch, s));
                }
            }
            (
                min_pitch,
                theta_opt,
                min_sample.map(|s| s.range_m),
                Some(opt_sample.range_m),
                true,
            )
        }
        IndirectArc::High => {
            let max_sample = eval(max_pitch).ok_or(IndirectRejectReason::OutOfRange)?;
            if target_range < max_sample.range_m - ROOT_TOL_M {
                return Err(IndirectRejectReason::TooClose);
            }
            if (max_sample.range_m - target_range).abs() <= ROOT_TOL_M {
                return Ok((max_pitch, max_sample));
            }
            (
                theta_opt,
                max_pitch,
                Some(opt_sample.range_m),
                Some(max_sample.range_m),
                false,
            )
        }
    };

    let mut best: Option<(f32, Ballistic2DSample, f32)> = None;
    for _ in 0..ROOT_MAX_ITERS {
        let mid = match (ra, rb) {
            (Some(va), Some(vb)) if (vb - va).abs() > 1e-4 => {
                let secant = a + (b - a) * (target_range - va) / (vb - va);
                let margin = 0.1 * (b - a);
                if secant > a + margin && secant < b - margin {
                    secant
                } else {
                    0.5 * (a + b)
                }
            }
            _ => 0.5 * (a + b),
        };

        let sample = eval(mid);
        if let Some(s) = sample {
            let err = (s.range_m - target_range).abs();
            if best.is_none_or(|(_, _, prev_err)| err < prev_err) {
                best = Some((mid, s, err));
            }
            if err <= ROOT_TOL_M {
                return Ok((mid, s));
            }
            let too_short = s.range_m < target_range;
            if (increasing && too_short) || (!increasing && !too_short) {
                a = mid;
                ra = Some(s.range_m);
            } else {
                b = mid;
                rb = Some(s.range_m);
            }
        } else if increasing {
            // Low-arc pitch below target_y grazing angle needs higher pitch.
            a = mid;
            ra = None;
        } else {
            b = mid;
            rb = None;
        }
    }

    match best {
        Some((pitch, s, err)) if err <= 1.0 => Ok((pitch, s)),
        Some((_, s, _)) if s.range_m > target_range => Err(IndirectRejectReason::TooClose),
        _ => Err(IndirectRejectReason::OutOfRange),
    }
}

#[allow(clippy::too_many_arguments)]
fn trace_trajectory_obstacles<F>(
    origin: DVec3,
    target: DVec3,
    world_yaw_rad: f32,
    pitch_rad: f32,
    v0: f32,
    shell: &ShellDef,
    flight_time_s: f32,
    obstacle_check: &mut F,
) -> Option<DVec3>
where
    F: FnMut(DVec3, DVec3) -> Option<DVec3>,
{
    if !flight_time_s.is_finite() || flight_time_s <= 0.0 {
        return None;
    }
    let dir = aim_dir_from_yaw_pitch(world_yaw_rad, pitch_rad);
    let mut proj = ProjectileState::new(origin, dir * f64::from(v0), shell.drag_coeff);
    if let Some(motor) = scaled_rocket_motor(shell, v0) {
        proj = proj.with_rocket_motor(motor.burn_time_s, motor.thrust_accel_mps2);
    }

    let total_steps = (f64::from(flight_time_s) / f64::from(CANONICAL_DT_S))
        .ceil()
        .clamp(1.0, 20_000.0) as usize;
    let mut seg_start = origin;

    for step in 1..=total_steps {
        let (_, cur) = step_guided_projectile(&mut proj, CANONICAL_DT_S, None);
        let remaining_s = f64::from(flight_time_s) - f64::from(proj.age_s);
        let horiz_to_target = (cur.x - target.x).hypot(cur.z - target.z);
        let fine_terminal = remaining_s <= TERMINAL_FINE_SAMPLE_WINDOW_S
            || horiz_to_target <= TERMINAL_FINE_SAMPLE_HORIZ_M;
        if fine_terminal || step % OBSTACLE_SAMPLE_STRIDE_TICKS == 0 || step == total_steps {
            let seg_end = cur;
            let dist_end = (seg_end - origin).length();
            if dist_end > MUZZLE_CLEARANCE_M {
                let clipped_start = if (seg_start - origin).length() < MUZZLE_CLEARANCE_M {
                    let seg_vec = seg_end - seg_start;
                    let seg_len = seg_vec.length();
                    if seg_len > 1e-6 {
                        let start_d = (seg_start - origin).length();
                        let frac = ((MUZZLE_CLEARANCE_M - start_d) / seg_len).clamp(0.0, 1.0);
                        seg_start + seg_vec * frac
                    } else {
                        seg_start
                    }
                } else {
                    seg_start
                };
                if let Some(hit) = obstacle_check(clipped_start, seg_end)
                    && hit.is_finite()
                {
                    let near_target_surface = (hit - target).length() <= TARGET_SURFACE_CLEARANCE_M;
                    let hit_horiz_to_target = (hit.x - target.x).hypot(hit.z - target.z);
                    let near_crater_rim = proj.vel.y < 0.0
                        && hit_horiz_to_target <= CRATER_RIM_CLEARANCE_HORIZ_M
                        && hit.y <= target.y + CRATER_RIM_CLEARANCE_HEIGHT_M;
                    if !near_target_surface && !near_crater_rim {
                        return Some(hit);
                    }
                }
            }
            seg_start = seg_end;
        }
    }
    None
}

fn collect_charge_candidates(shell: &ShellDef, charge_index: Option<u8>) -> Vec<(u8, f32)> {
    if !shell.propellant_charges.is_empty() {
        if let Some(idx) = charge_index {
            return shell
                .propellant_charges
                .get(usize::from(idx))
                .filter(|c| c.muzzle_velocity_mps.is_finite() && c.muzzle_velocity_mps > 0.0)
                .map(|c| vec![(idx, c.muzzle_velocity_mps)])
                .unwrap_or_default();
        }
        return shell
            .propellant_charges
            .iter()
            .enumerate()
            .take(usize::from(u8::MAX))
            .filter(|(_, c)| c.muzzle_velocity_mps.is_finite() && c.muzzle_velocity_mps > 0.0)
            .map(|(i, c)| (i as u8, c.muzzle_velocity_mps))
            .collect();
    }

    let v0 = shell
        .rocket_motor
        .as_ref()
        .map(|m| m.exit_velocity_mps)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(shell.muzzle_velocity_mps);
    if v0.is_finite() && v0 > 0.0 && charge_index.is_none_or(|i| i == 0) {
        vec![(0, v0)]
    } else {
        Vec::new()
    }
}

fn is_cab_hazard(spec: &VehicleSpec, hull_yaw_rad: f32, pitch_rad: f32) -> bool {
    let Some(cab) = spec
        .indirect_fire
        .as_ref()
        .and_then(|i| i.cab_exclusion_zone.as_ref())
    else {
        return false;
    };
    if !cab.yaw_half_deg.is_finite() || !cab.min_pitch_deg.is_finite() {
        return false;
    }
    hull_yaw_rad.abs() < cab.yaw_half_deg.to_radians() && pitch_rad < cab.min_pitch_deg.to_radians()
}

fn effective_min_pitch_rad(spec: &VehicleSpec, is_deployed: bool) -> f32 {
    if !spec.turret.min_pitch_deg.is_finite() {
        return f32::NAN;
    }
    let mut min_pitch_deg = spec.turret.min_pitch_deg;
    if let Some(deploy) = spec.deploy.as_ref().filter(|d| d.kind != DeployKind::None)
        && (is_deployed || !deploy.can_fire_undeployed)
    {
        for anim in &deploy.animated_bones {
            if anim.bone == spec.turret.pitch_bone
                && anim.deployed_rotation_deg[0].is_finite()
                && anim.deployed_rotation_deg[0] > 0.0
            {
                min_pitch_deg = min_pitch_deg.max(anim.deployed_rotation_deg[0]);
            }
        }
    }
    min_pitch_deg.to_radians()
}

fn effective_max_time_s(shell: &ShellDef) -> f32 {
    if shell.max_flight_time_s.is_finite() && shell.max_flight_time_s > 0.0 {
        shell.max_flight_time_s
    } else {
        45.0
    }
}

fn reject_priority(reason: IndirectRejectReason) -> u8 {
    match reason {
        IndirectRejectReason::ObstacleBlocked => 4,
        IndirectRejectReason::CabHazard => 3,
        IndirectRejectReason::TooClose => 2,
        IndirectRejectReason::OutOfRange => 1,
        _ => 0,
    }
}

fn update_fallback(slot: &mut Option<IndirectSolveResult>, cand: IndirectSolveResult) {
    let replace = match slot {
        None => true,
        Some(existing) => {
            reject_priority(cand.reject_reason) > reject_priority(existing.reject_reason)
        }
    };
    if replace {
        *slot = Some(cand);
    }
}

fn rejected(reason: IndirectRejectReason, world_yaw: f32, hull_yaw: f32) -> IndirectSolveResult {
    IndirectSolveResult {
        feasible: false,
        reject_reason: reason,
        resolved_charge: 0,
        target_world_yaw_rad: world_yaw,
        target_hull_yaw_rad: hull_yaw,
        target_pitch_rad: 0.0,
        flight_time_s: 0.0,
        apex_y: 0.0,
        disp_long_m: 0.0,
        disp_lat_m: 0.0,
        obstacle_hit: None,
    }
}

fn wrap_angle_pi(angle: f32) -> f32 {
    if !angle.is_finite() {
        return 0.0;
    }
    let mut a = (angle + PI).rem_euclid(TAU) - PI;
    if a <= -PI {
        a += TAU;
    }
    a
}

#[cfg(test)]
mod tests {
    use sector0_data::vehicle::parse_vehicle_spec;

    use super::*;

    const MSTA_S_JSON: &str =
        include_str!("../../../assets/vehicles/msta_s_2s19m2/msta_s_2s19m2.sector0.json");

    fn wall_intersection_z(a: DVec3, b: DVec3, wall_z: f64, wall_top_y: f64) -> Option<DVec3> {
        if (a.z >= wall_z && b.z <= wall_z) || (b.z >= wall_z && a.z <= wall_z) {
            let dz = b.z - a.z;
            if dz.abs() <= 1e-9 {
                return None;
            }
            let t = ((wall_z - a.z) / dz).clamp(0.0, 1.0);
            let hit = a.lerp(b, t);
            if hit.y <= wall_top_y {
                return Some(hit);
            }
        }
        None
    }

    #[test]
    fn descending_shot_into_crater_clears_shallow_rim() {
        let msta = parse_vehicle_spec(MSTA_S_JSON).expect("msta_s spec");
        let shell = msta.find_shell("3of45_152_he").expect("3of45_152_he");
        let origin = DVec3::new(0.0, 64.0, 0.0);
        // 4m-deep crater floor at y=60, shallow rim 8m short of target at y=64 (target.y + 4.0).
        let target = DVec3::new(0.0, 60.0, -700.0);
        let input = IndirectSolveInput {
            origin,
            target,
            hull_yaw_rad: 0.0,
            arc: IndirectArc::Low,
            charge_index: None,
            is_deployed: true,
            jack_disabled: false,
            fcc_disabled: false,
            aim_bloom: 1.0,
        };

        let mut saw_rim_contact = false;
        let res = solve_indirect_ballistics(&msta, shell, &input, |a, b| {
            let hit = wall_intersection_z(a, b, target.z + 8.0, target.y + 4.0);
            if hit.is_some() {
                saw_rim_contact = true;
            }
            hit
        });

        assert!(
            saw_rim_contact,
            "low trajectory should graze the 4m crater rim"
        );
        assert!(res.feasible, "crater rim should not block shot: {res:?}");
        assert_eq!(res.reject_reason, IndirectRejectReason::None);
        assert_eq!(res.obstacle_hit, None);
    }

    #[test]
    fn tall_midflight_wall_blocks_low_only_and_auto_switches_to_high_arc() {
        let msta = parse_vehicle_spec(MSTA_S_JSON).expect("msta_s spec");
        let shell = msta.find_shell("3of45_152_he").expect("3of45_152_he");
        let origin = DVec3::new(0.0, 64.0, 0.0);
        // At 1200m only CHG 3 reaches: its Low arc clips a 20m wall 50m short of target,
        // while High arc clears it cleanly.
        let target = DVec3::new(0.0, 64.0, -1200.0);
        let wall_z = target.z + 50.0;
        let wall_top_y = target.y + 20.0;
        let input = IndirectSolveInput {
            origin,
            target,
            hull_yaw_rad: 0.0,
            arc: IndirectArc::Low,
            charge_index: None,
            is_deployed: true,
            jack_disabled: false,
            fcc_disabled: false,
            aim_bloom: 1.0,
        };

        // Vehicle without high-angle capability reports ObstacleBlocked with the wall hit.
        let mut low_only = msta.clone();
        if let Some(ind) = low_only.indirect_fire.as_mut() {
            ind.allow_high_angle = false;
        }
        let blocked = solve_indirect_ballistics(&low_only, shell, &input, |a, b| {
            wall_intersection_z(a, b, wall_z, wall_top_y)
        });
        assert!(!blocked.feasible);
        assert_eq!(blocked.reject_reason, IndirectRejectReason::ObstacleBlocked);
        assert!(
            blocked.obstacle_hit.is_some(),
            "20m wall 50m short of target must still report obstacle_hit"
        );

        // High-angle-capable Msta-S automatically falls back from Low to clear High arc.
        let auto_high = solve_indirect_ballistics(&msta, shell, &input, |a, b| {
            wall_intersection_z(a, b, wall_z, wall_top_y)
        });
        assert!(
            auto_high.feasible,
            "Msta-S should auto-switch to clear High arc over 20m wall: {auto_high:?}"
        );
        assert_eq!(auto_high.reject_reason, IndirectRejectReason::None);
        assert_eq!(auto_high.obstacle_hit, None);
        assert!(
            auto_high.target_pitch_rad > 45.0_f32.to_radians(),
            "auto-fallback solution should use steep High arc, got {:.1} deg",
            auto_high.target_pitch_rad.to_degrees()
        );
    }
}
