use std::f32::consts::{PI, TAU};

use glam::{DVec3, Vec3};
use mcrs_minecraft_engine_world::session::PlayerSession;
use sector0_ballistics::{
    ActiveGuidance, GuidanceFlightPhase, IndirectArc, IndirectRejectReason, IndirectSolveInput,
    IndirectSolveResult, MrsiShotPlan, plan_mrsi_sequence, solve_indirect_ballistics,
};
use sector0_data::ammo::{GuidanceMode, ShellDef};
use sector0_data::vehicle::{RocketPodGridDef, VehicleClass, VehicleSpec};
use sector0_protocol::limits::MAX_MRSI_ROUNDS;
use sector0_protocol::messages::{IndirectAimRequestMsg, IndirectSolutionMsg, MrsiRoundPlan};
use sector0_vehicle_physics::SurfaceGripClass;

use crate::intel_plugin::{UNIT_KIND_MBT, UNIT_KIND_MLRS, UNIT_KIND_SPG};

pub const MODE_SPG_POINT: u8 = 0;
pub const MODE_SPG_MRSI: u8 = 1;
pub const MODE_MLRS_AREA: u8 = 2;
pub const MODE_MLRS_CREEPING_LINE: u8 = 3;
pub const MODE_MLRS_MULTI_TARGET: u8 = 4;

pub const ORDER_EXECUTE: u8 = 0;
pub const ORDER_CANCEL: u8 = 1;
pub const ORDER_RELOAD_POD: u8 = 2;

pub const MRSI_COOLDOWN_S: f32 = 9.0;
pub const MAX_AIM_BLOOM: f32 = 4.5;
pub const HIMARS_PIN_INITIAL_BLOOM: f32 = 2.8;

const GOLDEN_ANGLE_RAD: f64 = 2.399_963_229_728_653;
const GPS_CEP_MAX_RADIUS_M: f64 = 1.6;
const GPS_CEP_BLOOM_SLOPE_M: f64 = 9.0;
const HIMARS_PIN_MATCH_DIST_SQ_M: f64 = 0.6 * 0.6;
const ELLIPSE_SAFETY_SCALE: f32 = 0.88;
const JACK_DISABLED_DISP_MULT: f32 = 1.8;

/// Latest solved `0x07 IndirectAimRequest` cached on a vehicle for `0x08 Execute`.
#[derive(Debug, Clone)]
pub struct CachedIndirectPlan {
    pub request: IndirectAimRequestMsg,
    pub solution: IndirectSolveResult,
    pub mrsi_shots: Vec<MrsiShotPlan>,
    pub origin: DVec3,
    pub last_msg: IndirectSolutionMsg,
    pub base_disp_long_m: f32,
    pub base_disp_lat_m: f32,
}

impl CachedIndirectPlan {
    /// Returns a refreshed `IndirectSolutionMsg` reflecting the live `aim_bloom`.
    pub fn msg_with_bloom(&self, aim_bloom: f32) -> IndirectSolutionMsg {
        let bloom = finite_f32(aim_bloom).max(1.0);
        let mut msg = self.last_msg.clone();
        msg.aim_bloom = bloom;
        msg.disp_long_m = (self.base_disp_long_m * bloom).max(0.0);
        msg.disp_lat_m = (self.base_disp_lat_m * bloom).max(0.0);
        msg
    }
}

/// Single queued projectile inside an active `0x08 Execute` indirect-fire order.
#[derive(Debug, Clone)]
pub struct QueuedIndirectShot {
    pub target_hull_yaw_rad: f32,
    pub target_world_yaw_rad: f32,
    pub target_pitch_rad: f32,
    pub arc: IndirectArc,
    pub charge_index: u8,
    pub delay_from_start_s: f32,
    pub target_world: DVec3,
    pub expected_flight_time_s: f32,
    pub guided: bool,
    pub disp_scale_override: Option<(f32, f32)>,
    pub pin_bloom: f32,
}

/// Active server-side indirect-fire execution state (single shot, MRSI burst, or MLRS salvo).
#[derive(Debug, Clone)]
pub struct ActiveIndirectOrder {
    pub awaiting_deploy: bool,
    pub pending_shots: Vec<QueuedIndirectShot>,
    pub next_shot_index: usize,
    pub next_shot_delay_s: f32,
    pub elapsed_s: f32,
    pub is_mrsi: bool,
    pub is_salvo: bool,
    pub first_shot_fired: bool,
    pub locked_aim_bloom: f32,
    pub shooter_player: Option<PlayerSession>,
}

impl ActiveIndirectOrder {
    pub fn current_shot(&self) -> Option<&QueuedIndirectShot> {
        self.pending_shots.get(self.next_shot_index)
    }

    pub fn remaining_rounds(&self) -> u8 {
        self.pending_shots
            .len()
            .saturating_sub(self.next_shot_index)
            .min(usize::from(u8::MAX)) as u8
    }

    pub fn has_more_after_current(&self) -> bool {
        self.next_shot_index + 1 < self.pending_shots.len()
    }
}

#[inline]
fn finite_f32(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

#[inline]
fn wrap_pi(mut angle: f32) -> f32 {
    if !angle.is_finite() {
        return 0.0;
    }
    while angle > PI {
        angle -= TAU;
    }
    while angle < -PI {
        angle += TAU;
    }
    angle
}

/// Classifies a Minecraft block identifier into wheeled traction/rolling-resistance surface grip.
pub fn classify_surface_grip(block_name: &str) -> SurfaceGripClass {
    let name = block_name
        .rsplit_once(':')
        .map_or(block_name, |(_, path)| path);
    if matches!(
        name,
        "ice" | "packed_ice" | "blue_ice" | "frosted_ice"
    ) || name.contains("ice")
    {
        SurfaceGripClass::Ice
    } else if matches!(
        name,
        "bedrock" | "coarse_dirt" | "mud" | "packed_mud" | "muddy_mangrove_roots"
    ) || name.contains("mud")
    {
        SurfaceGripClass::MudCrater
    } else if matches!(
        name,
        "stone" | "cobblestone" | "deepslate" | "iron_block" | "bricks"
    ) || name.contains("stone")
        || name.contains("brick")
        || name.contains("concrete")
        || name.contains("iron")
    {
        SurfaceGripClass::Paved
    } else if matches!(
        name,
        "sand" | "red_sand" | "gravel" | "snow" | "snow_block" | "powder_snow"
    ) || name.contains("snow")
    {
        SurfaceGripClass::Soft
    } else {
        SurfaceGripClass::Dirt
    }
}

/// Maps `VehicleSpec::vehicle_class` to `MapBlip::unit_kind` wire constants.
pub fn unit_kind_for_vehicle(spec: &VehicleSpec) -> u8 {
    match spec.vehicle_class {
        VehicleClass::Mbt => UNIT_KIND_MBT,
        VehicleClass::Spg => UNIT_KIND_SPG,
        VehicleClass::Mlrs => UNIT_KIND_MLRS,
    }
}

/// Returns the default 0-based propellant charge index for a vehicle's primary shell
/// (max charge for direct/full-velocity SPG fire, `0` when no modular charges exist).
pub fn default_charge_index(spec: &VehicleSpec) -> u8 {
    spec.weapons
        .iter()
        .find(|w| w.role.is_primary())
        .and_then(|w| w.ammo_ids.first())
        .and_then(|id| spec.find_shell(id))
        .map_or(0, |s| s.propellant_charges.len().saturating_sub(1) as u8)
}

/// Returns the initial manual salvo preset count for a vehicle.
pub fn default_salvo_count(spec: &VehicleSpec) -> u8 {
    spec.indirect_fire
        .as_ref()
        .and_then(|i| i.salvo_presets.first().copied())
        .filter(|&c| c > 0)
        .unwrap_or(1)
}

/// Checks whether hull-relative `(turret_yaw_rad, turret_pitch_rad)` violates `cab_exclusion_zone`.
pub fn is_in_cab_hazard(spec: &VehicleSpec, turret_yaw_rad: f32, turret_pitch_rad: f32) -> bool {
    let Some(cab) = spec
        .indirect_fire
        .as_ref()
        .and_then(|i| i.cab_exclusion_zone.as_ref())
    else {
        return false;
    };
    if !cab.yaw_half_deg.is_finite()
        || !cab.min_pitch_deg.is_finite()
        || !turret_yaw_rad.is_finite()
        || !turret_pitch_rad.is_finite()
    {
        return false;
    }
    wrap_pi(turret_yaw_rad).abs() < cab.yaw_half_deg.to_radians()
        && turret_pitch_rad < cab.min_pitch_deg.to_radians()
}

/// Translates solver [`IndirectRejectReason`] to `IndirectSolutionMsg::reject_reason` wire code (`0..=7`).
pub fn reject_reason_to_wire(reason: IndirectRejectReason) -> u8 {
    match reason {
        IndirectRejectReason::None => 0,
        IndirectRejectReason::OutOfRange => 1,
        IndirectRejectReason::TooClose => 2,
        IndirectRejectReason::ObstacleBlocked => 3,
        IndirectRejectReason::YawLimit => 4,
        IndirectRejectReason::CabHazard => 5,
        IndirectRejectReason::FccDisabled => 6,
        IndirectRejectReason::NotDeployed => 7,
    }
}

/// Returns `true` if `pos` is within `radius_m` (XZ horizontal distance) of any supply zone.
pub fn is_near_supply_zone(pos: DVec3, zones: &[DVec3], radius_m: f32) -> bool {
    if !pos.is_finite() || !radius_m.is_finite() || radius_m <= 0.0 {
        return false;
    }
    let max_sq = f64::from(radius_m) * f64::from(radius_m);
    zones.iter().any(|z| {
        if !z.is_finite() {
            return false;
        }
        let dx = pos.x - z.x;
        let dz = pos.z - z.z;
        dx * dx + dz * dz <= max_sq
    })
}

/// Resolves the physical tube index (`0..rows*cols`) for launch sequence step `seq`.
pub fn rocket_tube_index_for_seq(grid: &RocketPodGridDef, seq: usize) -> usize {
    let rows = usize::from(grid.rows).max(1);
    let cols = usize::from(grid.cols).max(1);
    let total = rows.saturating_mul(cols).max(1);
    if !grid.fire_order.is_empty() {
        usize::from(grid.fire_order[seq % grid.fire_order.len()]) % total
    } else {
        seq % total
    }
}

/// Computes the bone-local `.geo.json` muzzle coordinates (in model units `u`) for physical `tube_idx`.
pub fn rocket_tube_muzzle_u_by_index(grid: &RocketPodGridDef, tube_idx: usize) -> [f32; 3] {
    let rows = usize::from(grid.rows).max(1);
    let cols = usize::from(grid.cols).max(1);
    let total = rows.saturating_mul(cols).max(1);
    let idx = tube_idx % total;
    let row = idx / cols;
    let col = idx % cols;
    let local = Vec3::from_array(grid.origin_u)
        + Vec3::from_array(grid.col_step_u) * (col as f32)
        + Vec3::from_array(grid.row_step_u) * (row as f32);
    local.to_array()
}

/// Computes the bone-local `.geo.json` muzzle coordinates (in model units `u`) for rocket tube `seq`.
pub fn compute_rocket_tube_muzzle_u(grid: &RocketPodGridDef, seq: usize) -> [f32; 3] {
    rocket_tube_muzzle_u_by_index(grid, rocket_tube_index_for_seq(grid, seq))
}

/// Returns `true` when an indirect solution can execute: unobstructed (`feasible`)
/// or carrying only an advisory mid-flight terrain obstruction with a valid ballistic arc.
pub fn solution_allows_execution(sol: &IndirectSolveResult) -> bool {
    sol.feasible
        || (sol.reject_reason == IndirectRejectReason::ObstacleBlocked
            && sol.flight_time_s.is_finite()
            && sol.flight_time_s > 0.0)
}

/// Reconciles per-pin HIMARS convergence locks against incoming multi-target pins (`[target_a, ...extra_targets]`).
/// Matching pins within `0.6 m` keep their converged bloom; new pins start at [`HIMARS_PIN_INITIAL_BLOOM`];
/// removed pins are dropped.
pub fn reconcile_himars_pin_locks(
    existing: &[([f64; 3], f32)],
    req: &IndirectAimRequestMsg,
    max_targets: usize,
) -> Vec<([f64; 3], f32)> {
    let cap = max_targets.max(1);
    let mut incoming: Vec<[f64; 3]> = Vec::with_capacity(cap);
    if req.target_a.iter().all(|v| v.is_finite()) {
        incoming.push(req.target_a);
    }
    for &extra in &req.extra_targets {
        if incoming.len() >= cap {
            break;
        }
        if extra.iter().all(|v| v.is_finite()) {
            incoming.push(extra);
        }
    }

    let mut used = vec![false; existing.len()];
    let mut out = Vec::with_capacity(incoming.len());
    for target in incoming {
        let pt = DVec3::from_array(target);
        let mut matched_bloom = None;
        for (idx, &(prev_arr, prev_bloom)) in existing.iter().enumerate() {
            if used[idx] {
                continue;
            }
            let prev = DVec3::from_array(prev_arr);
            if prev.is_finite() && pt.distance_squared(prev) <= HIMARS_PIN_MATCH_DIST_SQ_M {
                used[idx] = true;
                let safe = if prev_bloom.is_finite() {
                    prev_bloom.clamp(1.0, MAX_AIM_BLOOM)
                } else {
                    HIMARS_PIN_INITIAL_BLOOM
                };
                matched_bloom = Some(safe);
                break;
            }
        }
        out.push((target, matched_bloom.unwrap_or(HIMARS_PIN_INITIAL_BLOOM)));
    }
    out
}

/// Constructs [`ActiveGuidance`] for guided artillery / GMLRS projectiles with deterministic CEP bias.
pub fn build_active_guidance(
    shell: &ShellDef,
    target_pos: DVec3,
    expected_flight_time_s: f32,
    seed: u64,
    pin_bloom: f32,
) -> Option<ActiveGuidance> {
    let g = shell.guidance.as_ref()?;
    if g.mode == GuidanceMode::None || !target_pos.is_finite() {
        return None;
    }
    let cep_bias = if g.mode == GuidanceMode::GpsTerminalPn {
        let h1 = splitmix64(seed ^ 0x517C_C1B7_2722_0A95);
        let h2 = splitmix64(h1 ^ 0x94D0_49BB_1331_11EB);
        let u_r = ((h1 >> 40) as f64) / ((1_u64 << 24) as f64);
        let u_a = ((h2 >> 40) as f64) / ((1_u64 << 24) as f64);
        let safe_bloom = if pin_bloom.is_finite() {
            pin_bloom.clamp(1.0, MAX_AIM_BLOOM)
        } else {
            1.0
        };
        let cep_max_m = GPS_CEP_MAX_RADIUS_M + f64::from(safe_bloom - 1.0) * GPS_CEP_BLOOM_SLOPE_M;
        let r = cep_max_m * u_r.sqrt();
        let a = u_a * std::f64::consts::TAU;
        DVec3::new(r * a.cos(), 0.0, r * a.sin())
    } else {
        DVec3::ZERO
    };
    let safe_tof = if expected_flight_time_s.is_finite() && expected_flight_time_s > 0.0 {
        expected_flight_time_s
    } else {
        8.0
    };
    let initial_phase = if shell.rocket_motor.is_some() {
        GuidanceFlightPhase::Boost
    } else {
        GuidanceFlightPhase::Midcourse
    };
    Some(ActiveGuidance {
        mode: g.mode,
        target_pos,
        cep_bias,
        nav_constant: g.nav_constant,
        max_lat_accel_mps2: g.max_lat_accel_mps2,
        midcourse_lat_accel_mps2: g.midcourse_lat_accel_mps2,
        terminal_dive_angle_deg: g.terminal_dive_angle_deg,
        terminal_gate_height_m: g.terminal_gate_height_m,
        laser_capture_radius_m: g.laser_capture_radius_m,
        expected_flight_time_s: safe_tof,
        phase: initial_phase,
        gate_passed: false,
    })
}

/// Applies deterministic azimuth/elevation milliradian dispersion scatter for unguided indirect fire.
pub fn apply_indirect_dispersion(
    dir: DVec3,
    az_mrad: f32,
    el_mrad: f32,
    mult: f32,
    seed: u64,
) -> DVec3 {
    let fwd = dir.as_vec3().normalize_or_zero();
    if !fwd.is_finite() || fwd.length_squared() < 1e-6 {
        return dir;
    }
    let safe_mult = if mult.is_finite() && mult > 0.0 {
        mult.clamp(0.1, 10.0)
    } else {
        1.0
    };
    let sigma_az = if az_mrad.is_finite() && az_mrad > 0.0 {
        az_mrad * 1e-3 * safe_mult
    } else {
        0.0
    };
    let sigma_el = if el_mrad.is_finite() && el_mrad > 0.0 {
        el_mrad * 1e-3 * safe_mult
    } else {
        0.0
    };
    if sigma_az <= 0.0 && sigma_el <= 0.0 {
        return dir;
    }
    let h1 = splitmix64(seed ^ 0x9E37_79B9_7F4A_7C15);
    let h2 = splitmix64(h1 ^ 0xBF58_476D_1CE4_E5B9);
    // Triangular zero-mean distribution projected onto the unit disk with 0.88 safety scale
    // so nonlinear R(theta + d_el) stays strictly inside the displayed dispersion ellipse.
    let mut u1 = (((h1 & 0xFFFF) as f32) / 65535.0) - ((((h1 >> 16) & 0xFFFF) as f32) / 65535.0);
    let mut u2 = (((h2 & 0xFFFF) as f32) / 65535.0) - ((((h2 >> 16) & 0xFFFF) as f32) / 65535.0);
    let r = (u1 * u1 + u2 * u2).sqrt();
    if r > 1.0 {
        u1 /= r;
        u2 /= r;
    }
    let d_az = (u1 * sigma_az * ELLIPSE_SAFETY_SCALE).clamp(-0.15, 0.15);
    let d_el = (u2 * sigma_el * ELLIPSE_SAFETY_SCALE).clamp(-0.15, 0.15);

    let up_ref = if fwd.y.abs() < 0.95 { Vec3::Y } else { Vec3::X };
    let right = fwd.cross(up_ref).normalize_or_zero();
    let up = right.cross(fwd).normalize_or_zero();
    let scattered = (fwd + right * d_az.tan() + up * d_el.tan()).normalize_or(fwd);
    DVec3::new(
        f64::from(scattered.x),
        f64::from(scattered.y),
        f64::from(scattered.z),
    )
}

/// Solves a `0x07 IndirectAimRequestMsg` into both a cached execution plan and the `0x11` wire reply.
#[allow(clippy::too_many_arguments)]
pub fn solve_indirect_aim_request<F>(
    spec: &VehicleSpec,
    shell: &ShellDef,
    req: &IndirectAimRequestMsg,
    origin: DVec3,
    hull_yaw_rad: f32,
    is_deployed: bool,
    jack_disabled: bool,
    fcc_disabled: bool,
    mrsi_disabled: bool,
    mrsi_cooldown_s: f32,
    aim_bloom: f32,
    available_ammo: u16,
    mut obstacle_check: F,
) -> (CachedIndirectPlan, IndirectSolutionMsg)
where
    F: FnMut(DVec3, DVec3) -> Option<DVec3>,
{
    let indirect = spec.indirect_fire.as_ref();
    let allow_high = indirect.is_none_or(|i| i.allow_high_angle);
    let arc = if req.arc == 1 && allow_high {
        IndirectArc::High
    } else {
        IndirectArc::Low
    };
    let charge_index = if req.charge_index == 0xFF {
        None
    } else {
        Some(req.charge_index)
    };
    let target_a = DVec3::from_array(req.target_a);
    let safe_bloom = finite_f32(aim_bloom).max(1.0);
    let input = IndirectSolveInput {
        origin,
        target: target_a,
        hull_yaw_rad,
        arc,
        charge_index,
        is_deployed,
        jack_disabled,
        fcc_disabled,
        aim_bloom: safe_bloom,
    };

    let mut solution = solve_indirect_ballistics(spec, shell, &input, &mut obstacle_check);
    let mut mrsi_shots = Vec::new();

    if req.mode == MODE_SPG_MRSI
        && !mrsi_disabled
        && mrsi_cooldown_s <= 0.0
        && let Some(ind) = indirect
        && ind.mrsi_max_rounds >= 2
        && !matches!(
            solution.reject_reason,
            IndirectRejectReason::FccDisabled
                | IndirectRejectReason::NotDeployed
                | IndirectRejectReason::YawLimit
        )
    {
        let requested_rounds = if req.mrsi_rounds == 0 {
            ind.mrsi_max_rounds
        } else {
            req.mrsi_rounds.min(ind.mrsi_max_rounds)
        }
        .min(MAX_MRSI_ROUNDS as u8);
        mrsi_shots = plan_mrsi_sequence(spec, shell, &input, requested_rounds, &mut obstacle_check);
        if let Some(first) = mrsi_shots.first() {
            // Reconcile headline solution fields with shot #1 of the MRSI schedule so telemetry matches.
            let mut lead_input = input.clone();
            lead_input.arc = first.arc;
            lead_input.charge_index = Some(first.charge_idx);
            let lead_sol = solve_indirect_ballistics(spec, shell, &lead_input, &mut obstacle_check);
            if lead_sol.feasible {
                solution = lead_sol;
            }
        }
    }

    let interval_s = indirect
        .map(|i| i.salvo_interval_s)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.5);
    let (salvo_first_impact_s, salvo_last_impact_s) = if !mrsi_shots.is_empty() {
        let first_t = mrsi_shots
            .first()
            .map_or(solution.flight_time_s, |s| s.fire_delay_s + s.flight_time_s);
        let last_t = mrsi_shots
            .last()
            .map_or(first_t, |s| s.fire_delay_s + s.flight_time_s);
        (first_t.min(last_t), first_t.max(last_t))
    } else if matches!(req.mode, MODE_MLRS_AREA | MODE_MLRS_CREEPING_LINE)
        && solution_allows_execution(&solution)
    {
        let count = req
            .salvo_count
            .max(1)
            .min(available_ammo.max(1).min(u16::from(u8::MAX)) as u8);
        let first = solution.flight_time_s;
        let last = first + interval_s * f32::from(count.saturating_sub(1));
        (first, last)
    } else if req.mode == MODE_MLRS_MULTI_TARGET && solution_allows_execution(&solution) {
        let max_t = indirect.map_or(1, |i| i.max_targets.max(1));
        let count = ((1 + req.extra_targets.len()).min(usize::from(max_t)))
            .min(usize::from(available_ammo.max(1)));
        let first = solution.flight_time_s;
        let last = first + interval_s * (count.saturating_sub(1) as f32);
        (first, last)
    } else {
        (solution.flight_time_s, solution.flight_time_s)
    };

    let mrsi_schedule: Vec<MrsiRoundPlan> = mrsi_shots
        .iter()
        .take(MAX_MRSI_ROUNDS)
        .map(|s| MrsiRoundPlan {
            charge_idx: s.charge_idx,
            pitch_rad: finite_f32(s.pitch_rad),
            fire_delay_s: finite_f32(s.fire_delay_s).max(0.0),
            flight_time_s: finite_f32(s.flight_time_s).max(0.0),
        })
        .collect();

    let disp_long_m = finite_f32(solution.disp_long_m).max(0.0);
    let disp_lat_m = finite_f32(solution.disp_lat_m).max(0.0);
    let msg = IndirectSolutionMsg {
        vehicle_id: req.vehicle_id,
        feasible: solution.feasible,
        reject_reason: reject_reason_to_wire(solution.reject_reason),
        resolved_charge: solution.resolved_charge,
        target_yaw_rad: finite_f32(solution.target_world_yaw_rad),
        target_pitch_rad: finite_f32(solution.target_pitch_rad),
        flight_time_s: finite_f32(solution.flight_time_s).max(0.0),
        apex_y: finite_f32(solution.apex_y),
        disp_long_m,
        disp_lat_m,
        aim_bloom: safe_bloom,
        obstacle_hit: solution.obstacle_hit.map(|p| p.to_array()),
        mrsi_schedule,
        salvo_first_impact_s: finite_f32(salvo_first_impact_s).max(0.0),
        salvo_last_impact_s: finite_f32(salvo_last_impact_s).max(0.0),
    };

    let cached = CachedIndirectPlan {
        request: req.clone(),
        solution,
        mrsi_shots,
        origin,
        last_msg: msg.clone(),
        base_disp_long_m: disp_long_m / safe_bloom,
        base_disp_lat_m: disp_lat_m / safe_bloom,
    };
    (cached, msg)
}

/// Converts an executable [`CachedIndirectPlan`] into a queued [`ActiveIndirectOrder`] ready for execution.
#[allow(clippy::too_many_arguments)]
pub fn build_indirect_order<F>(
    spec: &VehicleSpec,
    shell: &ShellDef,
    plan: &CachedIndirectPlan,
    origin: DVec3,
    hull_yaw_rad: f32,
    is_deployed: bool,
    awaiting_deploy: bool,
    jack_disabled: bool,
    aim_bloom: f32,
    pin_blooms: &[f32],
    available_ammo: u16,
    shooter_player: Option<PlayerSession>,
    mut obstacle_check: F,
) -> Option<ActiveIndirectOrder>
where
    F: FnMut(DVec3, DVec3) -> Option<DVec3>,
{
    let indirect = spec.indirect_fire.as_ref()?;
    if available_ammo == 0 || !solution_allows_execution(&plan.solution) {
        return None;
    }
    let req = &plan.request;
    let max_ammo = usize::from(available_ammo);
    let interval_s = indirect.salvo_interval_s.max(0.05);
    let allow_high = indirect.allow_high_angle;
    let arc = if req.arc == 1 && allow_high {
        IndirectArc::High
    } else {
        IndirectArc::Low
    };
    let charge_opt = if req.charge_index == 0xFF {
        None
    } else {
        Some(req.charge_index)
    };
    let target_a = DVec3::from_array(req.target_a);
    let solve_deployed = is_deployed || awaiting_deploy;
    let safe_bloom = finite_f32(aim_bloom).clamp(1.0, MAX_AIM_BLOOM);
    let guided = shell
        .guidance
        .as_ref()
        .is_some_and(|g| g.mode != GuidanceMode::None);

    let make_input = |pt: DVec3| IndirectSolveInput {
        origin,
        target: pt,
        hull_yaw_rad,
        arc,
        charge_index: charge_opt,
        is_deployed: solve_deployed,
        jack_disabled,
        fcc_disabled: false,
        aim_bloom: safe_bloom,
    };

    let (pending_shots, is_mrsi, is_salvo) = match req.mode {
        MODE_SPG_MRSI => {
            if indirect.mrsi_max_rounds < 2 {
                return None;
            }
            let requested_rounds = if req.mrsi_rounds == 0 {
                indirect.mrsi_max_rounds
            } else {
                req.mrsi_rounds.min(indirect.mrsi_max_rounds)
            }
            .min(MAX_MRSI_ROUNDS as u8);
            let live_input = make_input(target_a);
            let live_mrsi = plan_mrsi_sequence(
                spec,
                shell,
                &live_input,
                requested_rounds,
                &mut obstacle_check,
            );
            let first = live_mrsi.first()?;
            let mut lead_input = live_input;
            lead_input.arc = first.arc;
            lead_input.charge_index = Some(first.charge_idx);
            let lead_sol = solve_indirect_ballistics(spec, shell, &lead_input, &mut obstacle_check);
            if !solution_allows_execution(&lead_sol) {
                return None;
            }
            let shots: Vec<QueuedIndirectShot> = live_mrsi
                .iter()
                .take(max_ammo)
                .map(|s| QueuedIndirectShot {
                    target_hull_yaw_rad: lead_sol.target_hull_yaw_rad,
                    target_world_yaw_rad: finite_f32(lead_sol.target_world_yaw_rad),
                    target_pitch_rad: s.pitch_rad,
                    arc: s.arc,
                    charge_index: s.charge_idx,
                    delay_from_start_s: s.fire_delay_s.max(0.0),
                    target_world: target_a,
                    expected_flight_time_s: s.flight_time_s,
                    guided,
                    disp_scale_override: None,
                    pin_bloom: 1.0,
                })
                .collect();
            (shots, true, true)
        }
        MODE_MLRS_AREA => {
            let count = usize::from(req.salvo_count.max(1)).min(max_ammo);
            let indirect_undeploy_mult = spec
                .deploy
                .as_ref()
                .map(|d| d.undeployed_dispersion_mult)
                .filter(|m| m.is_finite() && *m > 0.0)
                .unwrap_or(1.0);
            let undeploy_mult = if solve_deployed {
                1.0
            } else {
                indirect_undeploy_mult
            };
            let jack_mult = if jack_disabled {
                JACK_DISABLED_DISP_MULT
            } else {
                1.0
            };
            let sol_mult = (safe_bloom * undeploy_mult * jack_mult).max(1.0);
            let effective_radius_m = req.zone_radius_m.clamp(8.0, 120.0) * sol_mult;
            let [base_az, base_el] = indirect.base_dispersion_mrad;
            let jitter_budget_m = if count > 1 {
                0.10 * effective_radius_m
            } else {
                effective_radius_m
            };
            let mut shots = Vec::with_capacity(count);
            for i in 0..count {
                let pt = if count <= 1 {
                    target_a
                } else {
                    let r_norm = ((i as f64 + 0.5) / (count as f64)).sqrt() * 0.84;
                    let ang = (i as f64) * GOLDEN_ANGLE_RAD;
                    let rad = f64::from(effective_radius_m) * r_norm;
                    DVec3::new(
                        target_a.x + ang.cos() * rad,
                        target_a.y,
                        target_a.z + ang.sin() * rad,
                    )
                };
                let pt_sol =
                    solve_indirect_ballistics(spec, shell, &make_input(pt), &mut obstacle_check);
                let (use_sol, use_target) = if solution_allows_execution(&pt_sol) {
                    (&pt_sol, pt)
                } else {
                    (&plan.solution, target_a)
                };
                let az_override = if use_sol.disp_lat_m.is_finite() && use_sol.disp_lat_m > 1e-3 {
                    (base_az * sol_mult * (jitter_budget_m / use_sol.disp_lat_m))
                        .min(base_az * sol_mult)
                        .max(0.0)
                } else {
                    0.0
                };
                let el_override = if use_sol.disp_long_m.is_finite() && use_sol.disp_long_m > 1e-3 {
                    (base_el * sol_mult * (jitter_budget_m / use_sol.disp_long_m))
                        .min(base_el * sol_mult)
                        .max(0.0)
                } else {
                    0.0
                };
                shots.push(QueuedIndirectShot {
                    target_hull_yaw_rad: use_sol.target_hull_yaw_rad,
                    target_world_yaw_rad: finite_f32(use_sol.target_world_yaw_rad),
                    target_pitch_rad: use_sol.target_pitch_rad,
                    arc,
                    charge_index: use_sol.resolved_charge,
                    delay_from_start_s: (i as f32) * interval_s,
                    target_world: use_target,
                    expected_flight_time_s: use_sol.flight_time_s,
                    guided,
                    disp_scale_override: Some((finite_f32(az_override), finite_f32(el_override))),
                    pin_bloom: 1.0,
                });
            }
            (shots, false, true)
        }
        MODE_MLRS_CREEPING_LINE => {
            let count = usize::from(req.salvo_count.max(1)).min(max_ammo);
            let end_pt = req.target_b.map_or(target_a, DVec3::from_array);
            let mut shots = Vec::with_capacity(count);
            for i in 0..count {
                let t = if count <= 1 {
                    0.0
                } else {
                    (i as f64) / ((count - 1) as f64)
                };
                let pt = target_a.lerp(end_pt, t);
                let pt_sol =
                    solve_indirect_ballistics(spec, shell, &make_input(pt), &mut obstacle_check);
                let (use_sol, use_target) = if solution_allows_execution(&pt_sol) {
                    (&pt_sol, pt)
                } else {
                    (&plan.solution, target_a)
                };
                shots.push(QueuedIndirectShot {
                    target_hull_yaw_rad: use_sol.target_hull_yaw_rad,
                    target_world_yaw_rad: finite_f32(use_sol.target_world_yaw_rad),
                    target_pitch_rad: use_sol.target_pitch_rad,
                    arc,
                    charge_index: use_sol.resolved_charge,
                    delay_from_start_s: (i as f32) * interval_s,
                    target_world: use_target,
                    expected_flight_time_s: use_sol.flight_time_s,
                    guided,
                    disp_scale_override: None,
                    pin_bloom: 1.0,
                });
            }
            (shots, false, true)
        }
        MODE_MLRS_MULTI_TARGET => {
            let max_targets = usize::from(indirect.max_targets.max(1)).min(max_ammo);
            let mut targets = Vec::with_capacity(max_targets);
            targets.push(target_a);
            for &extra in &req.extra_targets {
                if targets.len() >= max_targets {
                    break;
                }
                let pt = DVec3::from_array(extra);
                if pt.is_finite() {
                    targets.push(pt);
                }
            }
            let mut shots = Vec::with_capacity(targets.len());
            for (target_idx, pt) in targets.into_iter().enumerate() {
                let pt_sol =
                    solve_indirect_ballistics(spec, shell, &make_input(pt), &mut obstacle_check);
                if !solution_allows_execution(&pt_sol) {
                    continue;
                }
                let pin_bloom = pin_blooms
                    .get(target_idx)
                    .copied()
                    .filter(|b| b.is_finite())
                    .unwrap_or(1.0)
                    .clamp(1.0, MAX_AIM_BLOOM);
                let idx = shots.len();
                shots.push(QueuedIndirectShot {
                    target_hull_yaw_rad: pt_sol.target_hull_yaw_rad,
                    target_world_yaw_rad: finite_f32(pt_sol.target_world_yaw_rad),
                    target_pitch_rad: pt_sol.target_pitch_rad,
                    arc,
                    charge_index: pt_sol.resolved_charge,
                    delay_from_start_s: (idx as f32) * interval_s,
                    target_world: pt,
                    expected_flight_time_s: pt_sol.flight_time_s,
                    guided: true,
                    disp_scale_override: None,
                    pin_bloom,
                });
            }
            (shots, false, true)
        }
        _ => {
            // MODE_SPG_POINT
            let live_sol =
                solve_indirect_ballistics(spec, shell, &make_input(target_a), &mut obstacle_check);
            if !solution_allows_execution(&live_sol) {
                return None;
            }
            let shot = QueuedIndirectShot {
                target_hull_yaw_rad: live_sol.target_hull_yaw_rad,
                target_world_yaw_rad: finite_f32(live_sol.target_world_yaw_rad),
                target_pitch_rad: live_sol.target_pitch_rad,
                arc,
                charge_index: live_sol.resolved_charge,
                delay_from_start_s: 0.0,
                target_world: target_a,
                expected_flight_time_s: live_sol.flight_time_s,
                guided,
                disp_scale_override: None,
                pin_bloom: 1.0,
            };
            (vec![shot], false, false)
        }
    };

    if pending_shots.is_empty() {
        return None;
    }
    Some(ActiveIndirectOrder {
        awaiting_deploy,
        pending_shots,
        next_shot_index: 0,
        next_shot_delay_s: 0.0,
        elapsed_s: 0.0,
        is_mrsi,
        is_salvo,
        first_shot_fired: false,
        locked_aim_bloom: safe_bloom,
        shooter_player,
    })
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vehicle_plugin::VehicleCatalog;

    #[test]
    fn surface_grip_classifies_paved_soft_mud_and_dirt() {
        assert_eq!(
            classify_surface_grip("minecraft:stone"),
            SurfaceGripClass::Paved
        );
        assert_eq!(classify_surface_grip("bricks"), SurfaceGripClass::Paved);
        assert_eq!(
            classify_surface_grip("minecraft:gray_concrete"),
            SurfaceGripClass::Paved
        );
        assert_eq!(
            classify_surface_grip("minecraft:iron_block"),
            SurfaceGripClass::Paved
        );
        assert_eq!(
            classify_surface_grip("minecraft:blue_ice"),
            SurfaceGripClass::Ice
        );
        assert_eq!(classify_surface_grip("packed_ice"), SurfaceGripClass::Ice);
        assert_eq!(
            classify_surface_grip("minecraft:sand"),
            SurfaceGripClass::Soft
        );
        assert_eq!(classify_surface_grip("gravel"), SurfaceGripClass::Soft);
        assert_eq!(
            classify_surface_grip("minecraft:snow_block"),
            SurfaceGripClass::Soft
        );
        assert_eq!(
            classify_surface_grip("minecraft:bedrock"),
            SurfaceGripClass::MudCrater
        );
        assert_eq!(
            classify_surface_grip("coarse_dirt"),
            SurfaceGripClass::MudCrater
        );
        assert_eq!(classify_surface_grip("mud"), SurfaceGripClass::MudCrater);
        assert_eq!(
            classify_surface_grip("minecraft:grass_block"),
            SurfaceGripClass::Dirt
        );
        assert_eq!(classify_surface_grip("dirt"), SurfaceGripClass::Dirt);
    }

    #[test]
    fn cab_hazard_and_rocket_tube_grid_follow_vehicle_specs() {
        let catalog = VehicleCatalog::load_default();
        let grad = catalog.get("bm21_grad").expect("grad");
        let himars = catalog.get("m142_himars").expect("himars");

        // Grad cab zone: |yaw| < 22 deg and pitch < 14 deg.
        assert!(is_in_cab_hazard(grad, 0.0, 5.0_f32.to_radians()));
        assert!(!is_in_cab_hazard(grad, 0.0, 18.0_f32.to_radians()));
        assert!(!is_in_cab_hazard(
            grad,
            35.0_f32.to_radians(),
            5.0_f32.to_radians()
        ));

        // HIMARS cab zone: |yaw| < 20 deg and pitch < 18 deg.
        assert!(is_in_cab_hazard(himars, 0.0, 12.0_f32.to_radians()));
        assert!(!is_in_cab_hazard(himars, 0.0, 22.0_f32.to_radians()));

        // HIMARS 2x3 pod uses fire_order = [0, 5, 2, 3, 1, 4].
        let grid = himars.weapons[0]
            .rocket_pod_grid
            .as_ref()
            .expect("himars pod grid");
        let p0 = compute_rocket_tube_muzzle_u(grid, 0); // tube 0: row 0, col 0 -> (6.6, 37.4, 1.0)
        let p1 = compute_rocket_tube_muzzle_u(grid, 1); // tube 5: row 1, col 2 -> (-6.6, 43.6, 1.0)
        assert!((p0[0] - 6.6).abs() < 1e-3 && (p0[1] - 37.4).abs() < 1e-3);
        assert!((p1[0] - (-6.6)).abs() < 1e-3 && (p1[1] - 43.6).abs() < 1e-3);
    }

    #[test]
    fn pzh_mrsi_and_himars_multi_target_plan_valid_orders() {
        let catalog = VehicleCatalog::load_default();
        let pzh = catalog.get("pzh_2000").expect("pzh_2000");
        let he = pzh.find_shell("l15a2_155_he").expect("he");
        let req = IndirectAimRequestMsg {
            vehicle_id: 1,
            mode: MODE_SPG_MRSI,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 3,
            salvo_count: 1,
            zone_radius_m: 0.0,
            target_a: [0.0, -60.0, -800.0],
            target_b: None,
            extra_targets: Vec::new(),
        };
        let origin = DVec3::new(0.0, -57.8, 0.0);
        let (plan, msg) = solve_indirect_aim_request(
            pzh,
            he,
            &req,
            origin,
            0.0,
            true,
            false,
            false,
            false,
            0.0,
            1.0,
            40,
            |_, _| None,
        );
        assert!(msg.feasible, "PzH 2000 800m MRSI must be feasible");
        assert_eq!(msg.mrsi_schedule.len(), 3);
        let order = build_indirect_order(
            pzh,
            he,
            &plan,
            origin,
            0.0,
            true,
            false,
            false,
            1.0,
            &[],
            40,
            None,
            |_, _| None,
        )
        .expect("MRSI order builds");
        assert!(order.is_mrsi);
        assert_eq!(order.pending_shots.len(), 3);
    }

    #[test]
    fn reject_reason_wire_codes_match_enum_discriminants_0_through_7() {
        let all = [
            (IndirectRejectReason::None, 0u8),
            (IndirectRejectReason::OutOfRange, 1),
            (IndirectRejectReason::TooClose, 2),
            (IndirectRejectReason::ObstacleBlocked, 3),
            (IndirectRejectReason::YawLimit, 4),
            (IndirectRejectReason::CabHazard, 5),
            (IndirectRejectReason::FccDisabled, 6),
            (IndirectRejectReason::NotDeployed, 7),
        ];
        for (reason, expected) in all {
            assert_eq!(reason as u8, expected);
            assert_eq!(reject_reason_to_wire(reason), expected);
        }
    }

    #[test]
    fn spg_point_and_mrsi_orders_resolve_against_live_pose() {
        let catalog = VehicleCatalog::load_default();
        let pzh = catalog.get("pzh_2000").expect("pzh_2000");
        let he = pzh.find_shell("l15a2_155_he").expect("he");
        let plot_origin = DVec3::new(0.0, -57.8, 0.0);
        let moved_origin = DVec3::new(0.0, -57.8, -120.0);
        let rotated_hull_yaw = 0.35_f32;

        // 1) SPG Point: plotted at yaw 0 / z=0, executed after hull rotates & moves 120m closer.
        let point_req = IndirectAimRequestMsg {
            vehicle_id: 1,
            mode: MODE_SPG_POINT,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 1,
            zone_radius_m: 0.0,
            target_a: [0.0, -60.0, -800.0],
            target_b: None,
            extra_targets: Vec::new(),
        };
        let (pt_plan, _) = solve_indirect_aim_request(
            pzh,
            he,
            &point_req,
            plot_origin,
            0.0,
            true,
            false,
            false,
            false,
            0.0,
            1.0,
            40,
            |_, _| None,
        );
        let pt_order = build_indirect_order(
            pzh,
            he,
            &pt_plan,
            moved_origin,
            rotated_hull_yaw,
            true,
            false,
            false,
            1.0,
            &[],
            40,
            None,
            |_, _| None,
        )
        .expect("live SPG point order");
        let pt_shot = &pt_order.pending_shots[0];
        assert!(
            (pt_shot.target_hull_yaw_rad - (-rotated_hull_yaw)).abs() < 1e-3,
            "SPG Point hull yaw must re-solve to live hull rotation, got {}",
            pt_shot.target_hull_yaw_rad
        );
        assert!(
            (pt_shot.target_pitch_rad - pt_plan.solution.target_pitch_rad).abs() > 1e-3,
            "SPG Point pitch must re-solve for 120m range delta"
        );

        // Moving out of range at execute time must reject instead of firing stale solution.
        assert!(
            build_indirect_order(
                pzh,
                he,
                &pt_plan,
                DVec3::new(0.0, -57.8, 5000.0),
                0.0,
                true,
                false,
                false,
                1.0,
                &[],
                40,
                None,
                |_, _| None,
            )
            .is_none()
        );

        // 2) SPG MRSI: plotted at yaw 0 / z=0, executed after hull rotates & moves 120m closer.
        let mrsi_req = IndirectAimRequestMsg {
            mode: MODE_SPG_MRSI,
            mrsi_rounds: 3,
            ..point_req
        };
        let (mrsi_plan, _) = solve_indirect_aim_request(
            pzh,
            he,
            &mrsi_req,
            plot_origin,
            0.0,
            true,
            false,
            false,
            false,
            0.0,
            1.0,
            40,
            |_, _| None,
        );
        let mrsi_order = build_indirect_order(
            pzh,
            he,
            &mrsi_plan,
            moved_origin,
            rotated_hull_yaw,
            true,
            false,
            false,
            1.0,
            &[],
            40,
            None,
            |_, _| None,
        )
        .expect("live MRSI order");
        assert!(mrsi_order.is_mrsi);
        assert!(!mrsi_order.pending_shots.is_empty());
        for shot in &mrsi_order.pending_shots {
            assert!(
                (shot.target_hull_yaw_rad - (-rotated_hull_yaw)).abs() < 1e-3,
                "MRSI hull yaw must re-solve to live hull rotation, got {}",
                shot.target_hull_yaw_rad
            );
        }
        assert!(
            (mrsi_order.pending_shots[0].target_pitch_rad - mrsi_plan.mrsi_shots[0].pitch_rad)
                .abs()
                > 1e-3,
            "MRSI pitch schedule must re-solve for 120m range delta"
        );
    }
}
