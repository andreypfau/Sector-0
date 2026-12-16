use glam::{DVec3, Quat, Vec3};
use sector0_data::vehicle::TrackSideDef;

/// Ground material traction & rolling-resistance classification for wheeled running gear.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SurfaceGripClass {
    Paved,
    #[default]
    Dirt,
    Soft,
    MudCrater,
    Ice,
}

impl SurfaceGripClass {
    /// Returns `(longitudinal_grip, lateral_grip, rolling_resistance)` per Sector-0 surface table.
    pub const fn grip_params(self) -> (f32, f32, f32) {
        match self {
            Self::Paved => (1.0, 1.0, 0.018),
            Self::Dirt => (0.80, 0.75, 0.045),
            Self::Soft => (0.62, 0.58, 0.080),
            Self::MudCrater => (0.42, 0.45, 0.135),
            Self::Ice => (0.22, 0.18, 0.010),
        }
    }
}

/// Terrain and solid-block query interface implemented by servers and tests.
pub trait VoxelSolidQuery {
    /// Returns the highest solid surface Y at `(x, z)` at or below `y_start` within `max_drop`.
    fn surface_height_below(&self, x: f64, y_start: f64, z: f64, max_drop: f64) -> Option<f64>;

    /// Returns whether voxel cell `(bx, by, bz)` is solid.
    fn is_solid(&self, bx: i32, by: i32, bz: i32) -> bool;

    /// Returns the traction/rolling-resistance class of voxel cell `(x, y, z)`.
    fn surface_grip(&self, _x: i32, _y: i32, _z: i32) -> SurfaceGripClass {
        SurfaceGripClass::Dirt
    }

    /// Returns the top Y of a liquid (water/lava) column containing or directly above `(x, y_start, z)`.
    fn water_surface_y(&self, _x: f64, _y_start: f64, _z: f64) -> Option<f64> {
        None
    }
}

/// Aggregated force and torque output from one track side's roadwheel springs.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SideSuspensionOutput {
    pub force_world_kn: Vec3,
    pub torque_world_kn_m: Vec3,
    pub grounded_count: usize,
    pub grounded_weight: f32,
    pub sum_mu_long: f32,
    pub sum_mu_lat: f32,
    pub sum_c_roll: f32,
}

/// Smooth cubic Hermite ramp (`0` at `edge0`, `1` at `edge1`; works for both ascending and descending edges).
pub(crate) fn smoothstep_f32(edge0: f32, edge1: f32, x: f32) -> f32 {
    let span = edge1 - edge0;
    if !span.is_finite() || span.abs() < 1e-6 || !x.is_finite() {
        return 0.0;
    }
    let t = ((x - edge0) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Maximum downward roadwheel extension rate (`u/s`) over gaps/drops so unsupported wheels
/// droop with weighty damping rather than snapping to full extension in a single tick.
const MAX_DROOP_RATE_U_PER_S: f32 = 40.0;
/// Maximum upward roadwheel compression rate (`u/s`) fast enough to track the circular rim
/// envelope without clipping while preventing single-tick full-travel visual snaps.
const MAX_COMPRESS_RATE_U_PER_S: f32 = 102.0;
/// Compression damping multiplier (`zeta >= 0.90` on heavy MBTs) to absorb landings & step climbs.
const COMPRESSION_DAMPING_MULT: f32 = 1.45;
/// Rebound damping multiplier (1.0 preserves natural 120mm recoil rock & steep-ramp climb lift).
const REBOUND_DAMPING_MULT: f32 = 1.0;
/// Probe ceiling above wheel rest height (1.45 m with smooth 1.20..1.45 m taper) so full 1-block
/// steps/curbs are tracked cleanly even when pitched nose-down without catching 2-block walls/bridges.
const STEP_PROBE_M: f64 = 1.45;
/// Smoothstep ceiling taper width (`1.20..1.45 m`).
const STEP_PROBE_TAPER_M: f32 = 0.25;
/// 7-point normalized longitudinal rim offsets (`dz / R`) for the circular wheel-envelope MAX.
const CIRCULAR_ENVELOPE_Z_FRACS: [f32; 7] = [-1.0, -0.75, -0.4, 0.0, 0.4, 0.75, 1.0];
/// Span bridging fractions between adjacent roadwheels / end drums (2-point 0.33/0.67 + midpoint 0.50).
const SPAN_BRIDGE_FRACS: [f32; 3] = [0.33, 0.50, 0.67];
/// Fraction of span penetration applied to lift grounded bounding roadwheels over sharp step corners.
const SPAN_LIFT_FACTOR: f32 = 0.90;

/// Returns the local rest-pose Y (in model units `u`) of the outer bottom track pad directly
/// beneath a roadwheel at `center_y_u` (`±0.60 u` = `±3.75 cm` across the tracked fleet).
pub(crate) fn wheel_rest_bottom_u(side: &TrackSideDef, center_y_u: f32) -> f32 {
    let link_t_u = if side.link.size[1].is_finite() {
        side.link.size[1].max(0.0)
    } else {
        0.0
    };
    let rw_r_u = if side.roadwheel_radius.is_finite() {
        side.roadwheel_radius.max(0.5)
    } else {
        0.5
    };
    if center_y_u.is_finite() {
        center_y_u - (rw_r_u + link_t_u)
    } else {
        0.0
    }
}

/// Per-wheel geometry and suspension spring-damper inputs for [`solve_single_wheel`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct SingleWheelParams {
    pub local_x: f32,
    pub local_y_rest: f32,
    pub local_z: f32,
    pub wheel_radius_m: f32,
    pub lateral_sample_dx: f32,
    pub travel_up_u: f32,
    pub travel_down_u: f32,
    pub u_per_m: f32,
    pub stiffness_kn_m: f32,
    pub damping_kn_s_m: f32,
    pub preload_kn: f32,
    pub dt_sub: f32,
}

/// Contact, compression, and force/torque output from one wheel's 7-point circular envelope probe.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SingleWheelResult {
    pub grounded: bool,
    pub engage: f32,
    pub offset_u: f32,
    pub force_world_kn: Vec3,
    pub torque_world_kn_m: Vec3,
    pub contact_ground_xz: [f64; 2],
    pub ground_y: f64,
}

/// Projects damper velocity smoothly onto chassis up when cruising along a ramp at speed
/// (eliminating false uphill squat and downhill launch), while preserving full world vertical
/// damping during slow cliff/pit drops and hard vertical landings.
#[inline]
fn suspension_damper_vel(v_point: Vec3, linear_vel: Vec3, chassis_rot: Quat) -> f32 {
    let v_up = v_point.dot(chassis_rot * Vec3::Y);
    let horiz_spd = linear_vel.x.hypot(linear_vel.z);
    let total_spd = linear_vel.length().max(0.5);
    let ramp_w = smoothstep_f32(3.5, 6.5, horiz_spd)
        * smoothstep_f32(0.55, 0.20, (v_up.abs() / total_spd).min(1.0));
    v_point.y + (v_up - v_point.y) * ramp_w
}

struct WheelGroundProbe {
    r_world: Vec3,
    raw_comp_m: f32,
    grounded: bool,
    ground_y: f64,
    best_ground_xz: [f64; 2],
}

/// Evaluates the 7-point circular wheel-rim envelope + extended lateral probes (`0.50` / `0.85 * half_w`)
/// with `step_probe_m = 1.45` (smooth taper `1.20..1.45`) and slope normal projection `/ up_y`.
#[allow(clippy::too_many_arguments)]
fn probe_wheel_ground(
    local_x: f32,
    local_y_rest: f32,
    local_z: f32,
    wheel_radius_m: f32,
    lateral_sample_dx: f32,
    travel_down_m: f32,
    chassis_pos: DVec3,
    chassis_rot: Quat,
    world: &impl VoxelSolidQuery,
) -> WheelGroundProbe {
    let step_probe_m = STEP_PROBE_M;
    let max_drop_m = step_probe_m + f64::from(travel_down_m) + 0.35;

    let r_world = chassis_rot * Vec3::new(local_x, local_y_rest, local_z);
    let contact_rest_world = chassis_pos + r_world.as_dvec3();
    let roof_clamp_y = contact_rest_world.y + step_probe_m;
    let base_y = contact_rest_world.y - f64::from(travel_down_m);

    // 7-point circular wheel-rim envelope MAX (+ extended lateral rim probes at dz = 0):
    // rim_lift(dz) = R - sqrt(max(0, R^2 - dz^2)), tapered smoothly over the top 1.20..1.45 m band.
    let mut max_eff_ground_y = f64::NEG_INFINITY;
    let mut best_ground_xz = [contact_rest_world.x, contact_rest_world.z];
    for frac in CIRCULAR_ENVELOPE_Z_FRACS {
        let dz = wheel_radius_m * frac;
        let rim_lift =
            f64::from(wheel_radius_m - (wheel_radius_m * wheel_radius_m - dz * dz).max(0.0).sqrt());
        let sample_r = chassis_rot * Vec3::new(local_x, local_y_rest, local_z + dz);
        let sample_world = chassis_pos + sample_r.as_dvec3();
        let probe_top = (sample_world.y + step_probe_m).min(roof_clamp_y);
        if let Some(gy) = world
            .surface_height_below(sample_world.x, probe_top, sample_world.z, max_drop_m)
            .filter(|y| y.is_finite() && *y <= probe_top + 1e-4)
        {
            let roof_w = smoothstep_f32(0.0, STEP_PROBE_TAPER_M, (probe_top - gy) as f32);
            let eff_gy = gy - rim_lift;
            let tapered_y = if eff_gy > base_y {
                base_y + (eff_gy - base_y) * f64::from(roof_w)
            } else {
                eff_gy
            };
            if tapered_y > max_eff_ground_y {
                max_eff_ground_y = tapered_y;
                best_ground_xz = [sample_world.x, sample_world.z];
            }
        }
    }
    let center_eff_ground_y = max_eff_ground_y;
    if lateral_sample_dx > 0.02 {
        for (frac, chamfer_slope, chamfer_cap, blend_w) in [
            (0.50_f32, 0.12_f32, 0.03_f32, 0.90_f64),
            (0.85_f32, 0.18_f32, 0.05_f32, 0.72_f64),
        ] {
            let abs_dx = lateral_sample_dx * frac;
            let lat_chamfer =
                f64::from((abs_dx * chamfer_slope).min(chamfer_cap).min(wheel_radius_m * 0.35));
            for sign in [-1.0_f32, 1.0_f32] {
                let dx = sign * abs_dx;
                let sample_r = chassis_rot * Vec3::new(local_x + dx, local_y_rest, local_z);
                let sample_world = chassis_pos + sample_r.as_dvec3();
                let probe_top = (sample_world.y + step_probe_m).min(roof_clamp_y);
                if let Some(gy) = world
                    .surface_height_below(sample_world.x, probe_top, sample_world.z, max_drop_m)
                    .filter(|y| y.is_finite() && *y <= probe_top + 1e-4)
                {
                    let roof_w = smoothstep_f32(0.0, STEP_PROBE_TAPER_M, (probe_top - gy) as f32);
                    let eff_gy = gy - lat_chamfer;
                    let tapered_y = if eff_gy > base_y {
                        base_y + (eff_gy - base_y) * f64::from(roof_w)
                    } else {
                        eff_gy
                    };
                    let weighted_y =
                        if center_eff_ground_y.is_finite() && tapered_y > center_eff_ground_y {
                            center_eff_ground_y + (tapered_y - center_eff_ground_y) * blend_w
                        } else {
                            tapered_y
                        };
                    if weighted_y > max_eff_ground_y {
                        max_eff_ground_y = weighted_y;
                        best_ground_xz = [sample_world.x, sample_world.z];
                    }
                }
            }
        }
    }

    if !max_eff_ground_y.is_finite() {
        return WheelGroundProbe {
            r_world,
            raw_comp_m: f32::NEG_INFINITY,
            grounded: false,
            ground_y: f64::NEG_INFINITY,
            best_ground_xz,
        };
    }
    let ground_y = max_eff_ground_y;
    let up_y = (chassis_rot * Vec3::Y).y.max(0.45);
    let raw_comp_m = ((ground_y - contact_rest_world.y) as f32) / up_y;
    let ungrounded = !raw_comp_m.is_finite()
        || raw_comp_m < -travel_down_m
        || (travel_down_m > 1e-4 && raw_comp_m <= -travel_down_m + 1e-5);
    WheelGroundProbe {
        r_world,
        raw_comp_m,
        grounded: !ungrounded,
        ground_y,
        best_ground_xz,
    }
}

/// Evaluates one wheel (tracked roadwheel or independent wheeled hub) using the 7-point circular
/// rim envelope, optional lateral rim probes, rate-limited droop/compression, and progressive
/// bump-stop spring-damper forces.
#[allow(clippy::too_many_arguments)]
pub(crate) fn solve_single_wheel(
    params: &SingleWheelParams,
    prev_offset_u: f32,
    chassis_pos: DVec3,
    chassis_rot: Quat,
    linear_vel: Vec3,
    angular_vel: Vec3,
    world: &impl VoxelSolidQuery,
) -> SingleWheelResult {
    solve_single_wheel_inner(
        params,
        prev_offset_u,
        0.0,
        chassis_pos,
        chassis_rot,
        linear_vel,
        angular_vel,
        world,
    )
}

#[allow(clippy::too_many_arguments)]
fn solve_single_wheel_inner(
    params: &SingleWheelParams,
    prev_offset_u: f32,
    visual_rest_bot_u: f32,
    chassis_pos: DVec3,
    chassis_rot: Quat,
    linear_vel: Vec3,
    angular_vel: Vec3,
    world: &impl VoxelSolidQuery,
) -> SingleWheelResult {
    let travel_up_u = params.travel_up_u.max(0.0);
    let travel_down_u = params.travel_down_u.max(0.0);
    let u_per_m = params.u_per_m;
    let travel_up_m = travel_up_u / u_per_m;
    let travel_down_m = travel_down_u / u_per_m;
    let safe_dt = params.dt_sub.max(0.0);
    let max_droop_step_u = MAX_DROOP_RATE_U_PER_S * safe_dt;
    let max_comp_step_u = MAX_COMPRESS_RATE_U_PER_S * safe_dt;

    let prev_u = if prev_offset_u.is_finite() {
        prev_offset_u.clamp(-travel_down_u, travel_up_u)
    } else {
        0.0
    };
    let step_wheel_offset = |target_u: f32| -> f32 {
        let clamped = target_u.clamp(-travel_down_u, travel_up_u);
        if clamped < prev_u {
            (prev_u - max_droop_step_u).max(clamped)
        } else {
            (prev_u + max_comp_step_u).min(clamped)
        }
    };

    if !params.local_x.is_finite()
        || !params.local_y_rest.is_finite()
        || !params.local_z.is_finite()
    {
        return SingleWheelResult {
            grounded: false,
            engage: 0.0,
            offset_u: 0.0,
            force_world_kn: Vec3::ZERO,
            torque_world_kn_m: Vec3::ZERO,
            contact_ground_xz: [chassis_pos.x, chassis_pos.z],
            ground_y: f64::NEG_INFINITY,
        };
    }

    let probe = probe_wheel_ground(
        params.local_x,
        params.local_y_rest,
        params.local_z,
        params.wheel_radius_m,
        params.lateral_sample_dx,
        travel_down_m,
        chassis_pos,
        chassis_rot,
        world,
    );
    if !probe.grounded {
        return SingleWheelResult {
            grounded: false,
            engage: 0.0,
            offset_u: step_wheel_offset(-travel_down_u),
            force_world_kn: Vec3::ZERO,
            torque_world_kn_m: Vec3::ZERO,
            contact_ground_xz: probe.best_ground_xz,
            ground_y: probe.ground_y,
        };
    }

    let r_world = probe.r_world;
    let raw_comp_m = probe.raw_comp_m;
    let ground_y = probe.ground_y;
    let best_ground_xz = probe.best_ground_xz;

    // Smooth bottom engagement ramp makes touchdown/lift-off C0 continuous for spring & damper
    // while staying 1.0 at static ride height (raw_comp_m == 0).
    let engage_band = travel_down_m.clamp(1e-4, 0.06);
    let engage = ((raw_comp_m + travel_down_m) / engage_band).clamp(0.0, 1.0);
    // Compensate model rest-pad offset (`±3.75 cm`) in visual wheel offset so track pads sit flush
    // on flat blocks while spring equilibrium stays strictly at `raw_comp_m == 0` (`pos.y == 64.0`).
    let offset_u = step_wheel_offset(raw_comp_m * u_per_m - visual_rest_bot_u);

    let k = if params.stiffness_kn_m.is_finite() {
        params.stiffness_kn_m.max(0.0)
    } else {
        0.0
    };
    let c = if params.damping_kn_s_m.is_finite() {
        params.damping_kn_s_m.max(0.0)
    } else {
        0.0
    };
    let preload_kn = if params.preload_kn.is_finite() {
        params.preload_kn.max(0.0)
    } else {
        0.0
    };
    // Progressive bump-stop cap <= 2.1x static wheel load keeps climbs planted without hopping.
    let max_wheel_kn = (preload_kn * 2.1).max(1.0);
    let knee_kn = preload_kn * 1.60;
    let headroom_kn = (max_wheel_kn - knee_kn).max(1e-3);

    let overshoot = (raw_comp_m - travel_up_m).max(0.0);
    let raw_spring = (preload_kn + k * raw_comp_m).max(0.0) + (k * 1.45) * overshoot;
    let spring_kn = if raw_spring <= knee_kn {
        raw_spring
    } else {
        let excess = raw_spring - knee_kn;
        knee_kn + headroom_kn * (excess / (excess + headroom_kn))
    };

    let v_point = linear_vel + angular_vel.cross(r_world);
    let v_susp = suspension_damper_vel(v_point, linear_vel, chassis_rot);
    // Progressive high-speed compression valving: gentle flat-ground recoil uses base damping
    // while step impacts, landings, and pit climbs engage full 1.45x compression damping (zeta >= 0.90).
    let base_c = if v_susp < 0.0 {
        let speed_t = ((-v_susp - 0.25) / 0.45).clamp(0.0, 1.0);
        let depth_t = ((raw_comp_m - 0.05) / 0.12).clamp(0.0, 1.0);
        let comp_t = speed_t.max(depth_t);
        c * (1.0 + (COMPRESSION_DAMPING_MULT - 1.0) * comp_t)
    } else {
        c * REBOUND_DAMPING_MULT
    };
    let damping_eff = if overshoot > 0.0 {
        base_c.max(c * 1.65)
    } else {
        base_c
    };
    let fn_kn = (spring_kn - damping_eff * v_susp).clamp(0.0, max_wheel_kn) * engage;
    let force_world_kn = Vec3::new(0.0, fn_kn, 0.0);

    SingleWheelResult {
        grounded: true,
        engage,
        offset_u,
        force_world_kn,
        torque_world_kn_m: r_world.cross(force_world_kn),
        contact_ground_xz: best_ground_xz,
        ground_y,
    }
}

/// Evaluates 7-point circular wheel-rim envelope torsion-bar spring-damper forces (preloaded
/// around static ride height), track-belt span clearance between adjacent wheels/end rollers,
/// virtual front idler / rear sprocket climb probes, and roadwheel compressions (in model units `u`)
/// for one track side.
#[allow(clippy::too_many_arguments)]
pub(crate) fn solve_side_suspension(
    side: &TrackSideDef,
    units_per_meter: f32,
    chassis_pos: DVec3,
    chassis_rot: Quat,
    linear_vel: Vec3,
    angular_vel: Vec3,
    stiffness_kn_m: f32,
    damping_kn_s_m: f32,
    static_load_kn: f32,
    wheel_preloads_kn: &[f32],
    inertia_z: f32,
    dt_sub: f32,
    world: &impl VoxelSolidQuery,
    offsets_out: &mut Vec<f32>,
) -> SideSuspensionOutput {
    let n = side.roadwheel_centers.len();
    if n == 0 || !units_per_meter.is_finite() || units_per_meter <= 0.0 {
        offsets_out.clear();
        return SideSuspensionOutput::default();
    }
    offsets_out.resize(n, 0.0);

    let u_per_m = units_per_meter;
    let travel_up_u = side.suspension_travel_up.max(0.0);
    let travel_down_u = side.suspension_travel_down.max(0.0);
    let travel_down_m = travel_down_u / u_per_m;
    let safe_dt = dt_sub.max(0.0);
    let max_comp_step_u = MAX_COMPRESS_RATE_U_PER_S * safe_dt;
    let link_half_t_u = if side.link.size[1].is_finite() {
        side.link.size[1].max(0.0) * 0.5
    } else {
        0.0
    };
    let wheel_radius_m =
        ((side.roadwheel_radius.max(0.5) + link_half_t_u) / u_per_m).clamp(0.05, 0.65);
    let track_half_w_m = if side.link.size[0].is_finite() {
        (side.link.size[0].max(0.0) * 0.5 / u_per_m).min(0.5)
    } else {
        0.0
    };
    let lateral_sample_dx = track_half_w_m;

    // Probe 1.45 m above rest height with smooth 1.20..1.45 m taper so full 1-block steps/curbs
    // are tracked cleanly without catching 2-block walls or overhead bridges >= 2 m above tracks.
    let step_probe_m = STEP_PROBE_M;
    let max_drop_m = step_probe_m + f64::from(travel_down_m) + 0.35;

    let k = if stiffness_kn_m.is_finite() {
        stiffness_kn_m.max(0.0)
    } else {
        0.0
    };
    let raw_c = if damping_kn_s_m.is_finite() {
        damping_kn_s_m.max(0.0)
    } else {
        0.0
    };
    let mut sum_x2 = 0.0_f32;
    for center in &side.roadwheel_centers {
        let lx = -center[0] / u_per_m;
        if lx.is_finite() {
            sum_x2 += lx * lx;
        }
    }
    // Cap per-wheel damping so explicit Euler roll stability `(c_roll_eff / I_zz) * dt_sub <= 0.45`
    // holds across both track sides even under peak overshoot valving and deploy_damping_mult = 2.5.
    let c = if inertia_z.is_finite() && inertia_z > 0.0 && safe_dt > 1e-6 && sum_x2 > 1e-4 {
        let max_c = (0.45 * inertia_z) / (2.0 * 1.65 * sum_x2 * safe_dt);
        raw_c.min(max_c)
    } else {
        raw_c
    };
    let preload_kn = if static_load_kn.is_finite() {
        static_load_kn.max(0.0)
    } else {
        0.0
    };

    let mut out = SideSuspensionOutput::default();
    let n_stack = n.min(16);
    let mut prev_offsets_u = [0.0_f32; 16];
    let mut wheel_rest_bot_u = [0.0_f32; 16];
    let mut wheel_grounded = [false; 16];
    let mut wheel_local_xz: [(usize, f32, f32); 16] = [(0, 0.0, 0.0); 16];
    let mut local_xz_len = 0usize;

    for (wheel_idx, center) in side.roadwheel_centers.iter().take(n_stack).enumerate() {
        let prev_u = offsets_out[wheel_idx];
        let prev_u = if prev_u.is_finite() {
            prev_u.clamp(-travel_down_u, travel_up_u)
        } else {
            0.0
        };
        prev_offsets_u[wheel_idx] = prev_u;
        let rest_bot = wheel_rest_bottom_u(side, center[1]);
        wheel_rest_bot_u[wheel_idx] = rest_bot;

        // Bedrock `.geo.json` mirrors X (left at +X, right at -X); negate to right-handed world space (-X left, +X right).
        let local_x = -center[0] / u_per_m;
        let local_z = center[2] / u_per_m;
        if !local_x.is_finite() || !local_z.is_finite() {
            offsets_out[wheel_idx] = 0.0;
            continue;
        }
        wheel_local_xz[local_xz_len] = (wheel_idx, local_x, local_z);
        local_xz_len += 1;

        let wheel_preload = wheel_preloads_kn
            .get(wheel_idx)
            .copied()
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(preload_kn);

        let res = solve_single_wheel_inner(
            &SingleWheelParams {
                local_x,
                local_y_rest: 0.0,
                local_z,
                wheel_radius_m,
                lateral_sample_dx,
                travel_up_u,
                travel_down_u,
                u_per_m,
                stiffness_kn_m: k,
                damping_kn_s_m: c,
                preload_kn: wheel_preload,
                dt_sub,
            },
            prev_u,
            rest_bot,
            chassis_pos,
            chassis_rot,
            linear_vel,
            angular_vel,
            world,
        );
        offsets_out[wheel_idx] = res.offset_u;
        wheel_grounded[wheel_idx] = res.grounded;
        if res.grounded {
            out.grounded_count += 1;
            out.grounded_weight += res.engage;
            out.force_world_kn += res.force_world_kn;
            out.torque_world_kn_m += res.torque_world_kn_m;
            let bx = res.contact_ground_xz[0].floor() as i32;
            let by = (res.ground_y - 1e-3).floor() as i32;
            let bz = res.contact_ground_xz[1].floor() as i32;
            let (mu_l, mu_lat, c_r) = world.surface_grip(bx, by, bz).grip_params();
            out.sum_mu_long += mu_l;
            out.sum_mu_lat += mu_lat;
            out.sum_c_roll += c_r;
        }
    }

    // Track-belt 2-point (+ midpoint) span bridging (`0.33 / 0.50 / 0.67`) between adjacent
    // roadwheels and end drums prevents sharp step corners from cutting through track chords
    // without yanking ungrounded/drooped pit wheels upward into empty air.
    let wheel_xz_slice = &mut wheel_local_xz[..local_xz_len];
    wheel_xz_slice.sort_by(|a, b| a.2.total_cmp(&b.2));
    for pair in wheel_xz_slice.windows(2) {
        let (idx_a, x_a, z_a) = pair[0];
        let (idx_b, x_b, z_b) = pair[1];
        let pad_a_m = (offsets_out[idx_a] + wheel_rest_bot_u[idx_a]) / u_per_m;
        let pad_b_m = (offsets_out[idx_b] + wheel_rest_bot_u[idx_b]) / u_per_m;
        if let Some((pen_m, r_mid, mid_y)) = probe_span_peak_penetration(
            x_a,
            pad_a_m,
            z_a,
            x_b,
            pad_b_m,
            z_b,
            chassis_pos,
            chassis_rot,
            step_probe_m,
            max_drop_m,
            world,
        ) {
            apply_track_span_force(
                pen_m,
                r_mid,
                chassis_rot,
                linear_vel,
                angular_vel,
                k,
                c,
                preload_kn,
                &mut out,
            );
            let lift_u = pen_m * u_per_m * SPAN_LIFT_FACTOR;
            for (idx, wx, wz) in [(idx_a, x_a, z_a), (idx_b, x_b, z_b)] {
                if wheel_grounded[idx] {
                    let cap_u = span_wheel_cap_u(
                        wx,
                        wz,
                        wheel_rest_bot_u[idx],
                        mid_y,
                        chassis_pos,
                        chassis_rot,
                        u_per_m,
                        travel_down_u,
                        travel_up_u,
                    );
                    let target = (offsets_out[idx] + lift_u)
                        .min(cap_u)
                        .clamp(-travel_down_u, travel_up_u);
                    let max_allowed = (prev_offsets_u[idx] + max_comp_step_u).min(travel_up_u);
                    offsets_out[idx] = offsets_out[idx].max(target.min(max_allowed));
                }
            }
        }
    }

    let link_t_u = 2.0 * link_half_t_u;
    // Order end drums by Z (-Z front, +Z rear) to match tracks.rs for front-sprocket hulls (e.g. PzH 2000).
    let (front_drum_center, front_drum_radius, rear_drum_center, rear_drum_radius) =
        if side.idler_center[2] <= side.sprocket_center[2] {
            (
                side.idler_center,
                side.idler_radius,
                side.sprocket_center,
                side.sprocket_radius,
            )
        } else {
            (
                side.sprocket_center,
                side.sprocket_radius,
                side.idler_center,
                side.idler_radius,
            )
        };
    if let Some(&(first_idx, first_x, first_z)) = wheel_xz_slice.first() {
        let fz = front_drum_center[2] / u_per_m;
        if fz.is_finite() && front_drum_center[1].is_finite() {
            let front_y_m = ((front_drum_center[1] - (front_drum_radius.max(0.0) + link_t_u))
                .max(0.0)
                / u_per_m)
                .min(0.48);
            let first_pad_m = (offsets_out[first_idx] + wheel_rest_bot_u[first_idx]) / u_per_m;
            if let Some((pen_m, r_mid, mid_y)) = probe_span_peak_penetration(
                first_x,
                front_y_m,
                fz,
                first_x,
                first_pad_m,
                first_z,
                chassis_pos,
                chassis_rot,
                step_probe_m,
                max_drop_m,
                world,
            ) {
                apply_track_span_force(
                    pen_m,
                    r_mid,
                    chassis_rot,
                    linear_vel,
                    angular_vel,
                    k,
                    c,
                    preload_kn,
                    &mut out,
                );
                if wheel_grounded[first_idx] {
                    let cap_u = span_wheel_cap_u(
                        first_x,
                        first_z,
                        wheel_rest_bot_u[first_idx],
                        mid_y,
                        chassis_pos,
                        chassis_rot,
                        u_per_m,
                        travel_down_u,
                        travel_up_u,
                    );
                    let target = (offsets_out[first_idx] + pen_m * u_per_m * SPAN_LIFT_FACTOR)
                        .min(cap_u)
                        .clamp(-travel_down_u, travel_up_u);
                    let max_allowed =
                        (prev_offsets_u[first_idx] + max_comp_step_u).min(travel_up_u);
                    offsets_out[first_idx] = offsets_out[first_idx].max(target.min(max_allowed));
                }
            }
        }
    }
    if let Some(&(last_idx, last_x, last_z)) = wheel_xz_slice.last() {
        let rz = rear_drum_center[2] / u_per_m;
        if rz.is_finite() && rear_drum_center[1].is_finite() {
            let rear_y_m = ((rear_drum_center[1] - (rear_drum_radius.max(0.0) + link_t_u))
                .max(0.0)
                / u_per_m)
                .min(0.48);
            let last_pad_m = (offsets_out[last_idx] + wheel_rest_bot_u[last_idx]) / u_per_m;
            if let Some((pen_m, r_mid, mid_y)) = probe_span_peak_penetration(
                last_x,
                last_pad_m,
                last_z,
                last_x,
                rear_y_m,
                rz,
                chassis_pos,
                chassis_rot,
                step_probe_m,
                max_drop_m,
                world,
            ) {
                apply_track_span_force(
                    pen_m,
                    r_mid,
                    chassis_rot,
                    linear_vel,
                    angular_vel,
                    k,
                    c,
                    preload_kn,
                    &mut out,
                );
                if wheel_grounded[last_idx] {
                    let cap_u = span_wheel_cap_u(
                        last_x,
                        last_z,
                        wheel_rest_bot_u[last_idx],
                        mid_y,
                        chassis_pos,
                        chassis_rot,
                        u_per_m,
                        travel_down_u,
                        travel_up_u,
                    );
                    let target = (offsets_out[last_idx] + pen_m * u_per_m * SPAN_LIFT_FACTOR)
                        .min(cap_u)
                        .clamp(-travel_down_u, travel_up_u);
                    let max_allowed = (prev_offsets_u[last_idx] + max_comp_step_u).min(travel_up_u);
                    offsets_out[last_idx] = offsets_out[last_idx].max(target.min(max_allowed));
                }
            }
        }
    }

    // Virtual front/rear end-drum climb probes lift the nose/tail onto 1-block steps
    // BEFORE roadwheel #1 or #N hits a vertical block edge.
    for (roller_center, roller_radius) in [
        (front_drum_center, front_drum_radius),
        (rear_drum_center, rear_drum_radius),
    ] {
        eval_end_roller_probe(
            roller_center,
            roller_radius,
            u_per_m,
            chassis_pos,
            chassis_rot,
            linear_vel,
            angular_vel,
            k,
            c,
            preload_kn,
            step_probe_m,
            max_drop_m,
            world,
            &mut out,
        );
    }

    out
}

/// Resyncs visual roadwheel offsets (in model units `u`) against the final post-constraint
/// chassis pose (`pos` / `rot`) so wheels and track links never sink into or float above blocks.
/// Ungrounded wheels preserve their rate-limited suspension droop.
pub(crate) fn resync_side_wheel_offsets(
    side: &TrackSideDef,
    units_per_meter: f32,
    chassis_pos: DVec3,
    chassis_rot: Quat,
    world: &impl VoxelSolidQuery,
    offsets_out: &mut Vec<f32>,
) {
    let n = side.roadwheel_centers.len();
    if n == 0 || !units_per_meter.is_finite() || units_per_meter <= 0.0 {
        return;
    }
    offsets_out.resize(n, 0.0);

    let u_per_m = units_per_meter;
    let travel_up_u = side.suspension_travel_up.max(0.0);
    let travel_down_u = side.suspension_travel_down.max(0.0);
    let travel_down_m = travel_down_u / u_per_m;
    let link_half_t_u = if side.link.size[1].is_finite() {
        side.link.size[1].max(0.0) * 0.5
    } else {
        0.0
    };
    let wheel_radius_m =
        ((side.roadwheel_radius.max(0.5) + link_half_t_u) / u_per_m).clamp(0.05, 0.65);
    let track_half_w_m = if side.link.size[0].is_finite() {
        (side.link.size[0].max(0.0) * 0.5 / u_per_m).min(0.5)
    } else {
        0.0
    };
    let lateral_sample_dx = track_half_w_m;
    let step_probe_m = STEP_PROBE_M;
    let max_drop_m = step_probe_m + f64::from(travel_down_m) + 0.35;

    let n_stack = n.min(16);
    let mut wheel_rest_bot_u = [0.0_f32; 16];
    let mut wheel_grounded = [false; 16];
    let mut wheel_local_xz: [(usize, f32, f32); 16] = [(0, 0.0, 0.0); 16];
    let mut local_xz_len = 0usize;

    for (wheel_idx, center) in side.roadwheel_centers.iter().take(n_stack).enumerate() {
        let rest_bot = wheel_rest_bottom_u(side, center[1]);
        wheel_rest_bot_u[wheel_idx] = rest_bot;
        let local_x = -center[0] / u_per_m;
        let local_z = center[2] / u_per_m;
        if !local_x.is_finite() || !local_z.is_finite() {
            continue;
        }
        wheel_local_xz[local_xz_len] = (wheel_idx, local_x, local_z);
        local_xz_len += 1;

        let probe = probe_wheel_ground(
            local_x,
            0.0,
            local_z,
            wheel_radius_m,
            lateral_sample_dx,
            travel_down_m,
            chassis_pos,
            chassis_rot,
            world,
        );
        if probe.grounded {
            wheel_grounded[wheel_idx] = true;
            offsets_out[wheel_idx] =
                (probe.raw_comp_m * u_per_m - rest_bot).clamp(-travel_down_u, travel_up_u);
        }
    }

    let wheel_xz_slice = &mut wheel_local_xz[..local_xz_len];
    wheel_xz_slice.sort_by(|a, b| a.2.total_cmp(&b.2));
    for pair in wheel_xz_slice.windows(2) {
        let (idx_a, x_a, z_a) = pair[0];
        let (idx_b, x_b, z_b) = pair[1];
        let pad_a_m = (offsets_out[idx_a] + wheel_rest_bot_u[idx_a]) / u_per_m;
        let pad_b_m = (offsets_out[idx_b] + wheel_rest_bot_u[idx_b]) / u_per_m;
        if let Some((pen_m, _, mid_y)) = probe_span_peak_penetration(
            x_a,
            pad_a_m,
            z_a,
            x_b,
            pad_b_m,
            z_b,
            chassis_pos,
            chassis_rot,
            step_probe_m,
            max_drop_m,
            world,
        ) {
            let lift_u = pen_m * u_per_m * SPAN_LIFT_FACTOR;
            for (idx, wx, wz) in [(idx_a, x_a, z_a), (idx_b, x_b, z_b)] {
                if wheel_grounded[idx] {
                    let cap_u = span_wheel_cap_u(
                        wx,
                        wz,
                        wheel_rest_bot_u[idx],
                        mid_y,
                        chassis_pos,
                        chassis_rot,
                        u_per_m,
                        travel_down_u,
                        travel_up_u,
                    );
                    let target = (offsets_out[idx] + lift_u)
                        .min(cap_u)
                        .clamp(-travel_down_u, travel_up_u);
                    offsets_out[idx] = offsets_out[idx].max(target);
                }
            }
        }
    }

    let link_t_u = 2.0 * link_half_t_u;
    let (front_drum_center, front_drum_radius, rear_drum_center, rear_drum_radius) =
        if side.idler_center[2] <= side.sprocket_center[2] {
            (
                side.idler_center,
                side.idler_radius,
                side.sprocket_center,
                side.sprocket_radius,
            )
        } else {
            (
                side.sprocket_center,
                side.sprocket_radius,
                side.idler_center,
                side.idler_radius,
            )
        };
    if let Some(&(first_idx, first_x, first_z)) = wheel_xz_slice.first() {
        let fz = front_drum_center[2] / u_per_m;
        if fz.is_finite() && front_drum_center[1].is_finite() && wheel_grounded[first_idx] {
            let front_y_m = ((front_drum_center[1] - (front_drum_radius.max(0.0) + link_t_u))
                .max(0.0)
                / u_per_m)
                .min(0.48);
            let first_pad_m = (offsets_out[first_idx] + wheel_rest_bot_u[first_idx]) / u_per_m;
            if let Some((pen_m, _, mid_y)) = probe_span_peak_penetration(
                first_x,
                front_y_m,
                fz,
                first_x,
                first_pad_m,
                first_z,
                chassis_pos,
                chassis_rot,
                step_probe_m,
                max_drop_m,
                world,
            ) {
                let cap_u = span_wheel_cap_u(
                    first_x,
                    first_z,
                    wheel_rest_bot_u[first_idx],
                    mid_y,
                    chassis_pos,
                    chassis_rot,
                    u_per_m,
                    travel_down_u,
                    travel_up_u,
                );
                let target = (offsets_out[first_idx] + pen_m * u_per_m * SPAN_LIFT_FACTOR)
                    .min(cap_u)
                    .clamp(-travel_down_u, travel_up_u);
                offsets_out[first_idx] = offsets_out[first_idx].max(target);
            }
        }
    }
    if let Some(&(last_idx, last_x, last_z)) = wheel_xz_slice.last() {
        let rz = rear_drum_center[2] / u_per_m;
        if rz.is_finite() && rear_drum_center[1].is_finite() && wheel_grounded[last_idx] {
            let rear_y_m = ((rear_drum_center[1] - (rear_drum_radius.max(0.0) + link_t_u))
                .max(0.0)
                / u_per_m)
                .min(0.48);
            let last_pad_m = (offsets_out[last_idx] + wheel_rest_bot_u[last_idx]) / u_per_m;
            if let Some((pen_m, _, mid_y)) = probe_span_peak_penetration(
                last_x,
                last_pad_m,
                last_z,
                last_x,
                rear_y_m,
                rz,
                chassis_pos,
                chassis_rot,
                step_probe_m,
                max_drop_m,
                world,
            ) {
                let cap_u = span_wheel_cap_u(
                    last_x,
                    last_z,
                    wheel_rest_bot_u[last_idx],
                    mid_y,
                    chassis_pos,
                    chassis_rot,
                    u_per_m,
                    travel_down_u,
                    travel_up_u,
                );
                let target = (offsets_out[last_idx] + pen_m * u_per_m * SPAN_LIFT_FACTOR)
                    .min(cap_u)
                    .clamp(-travel_down_u, travel_up_u);
                offsets_out[last_idx] = offsets_out[last_idx].max(target);
            }
        }
    }
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn span_wheel_cap_u(
    local_x: f32,
    local_z: f32,
    rest_bot_u: f32,
    mid_y: f64,
    chassis_pos: DVec3,
    chassis_rot: Quat,
    u_per_m: f32,
    travel_down_u: f32,
    travel_up_u: f32,
) -> f32 {
    let up_y = (chassis_rot * Vec3::Y).y.max(0.45);
    let rest_y = chassis_pos.y + f64::from((chassis_rot * Vec3::new(local_x, 0.0, local_z)).y);
    ((((mid_y - rest_y) as f32) / up_y) * u_per_m - rest_bot_u).clamp(-travel_down_u, travel_up_u)
}

#[allow(clippy::too_many_arguments)]
fn probe_span_peak_penetration(
    x_a: f32,
    y_a: f32,
    z_a: f32,
    x_b: f32,
    y_b: f32,
    z_b: f32,
    chassis_pos: DVec3,
    chassis_rot: Quat,
    step_probe_m: f64,
    max_drop_m: f64,
    world: &impl VoxelSolidQuery,
) -> Option<(f32, Vec3, f64)> {
    let up_y = (chassis_rot * Vec3::Y).y.max(0.45);
    let mut best_pen = 0.0_f32;
    let mut best_r = Vec3::ZERO;
    let mut best_mid_y = f64::NEG_INFINITY;
    for frac in SPAN_BRIDGE_FRACS {
        let lx = x_a + (x_b - x_a) * frac;
        let ly = y_a + (y_b - y_a) * frac;
        let lz = z_a + (z_b - z_a) * frac;
        let rest_r = chassis_rot * Vec3::new(lx, 0.0, lz);
        let rest_world = chassis_pos + rest_r.as_dvec3();
        let roof_clamp_y = rest_world.y + step_probe_m;
        let r_mid = chassis_rot * Vec3::new(lx, ly, lz);
        let mid_world = chassis_pos + r_mid.as_dvec3();

        let Some(mid_y) = world
            .surface_height_below(mid_world.x, roof_clamp_y, mid_world.z, max_drop_m)
            .filter(|y| y.is_finite() && *y <= roof_clamp_y + 1e-4)
        else {
            continue;
        };

        let roof_w = smoothstep_f32(0.0, STEP_PROBE_TAPER_M, (roof_clamp_y - mid_y) as f32);
        let pen_m = (((mid_y - mid_world.y) as f32) / up_y) * roof_w;
        if pen_m.is_finite() && pen_m > best_pen {
            best_pen = pen_m;
            best_r = r_mid;
            best_mid_y = mid_y;
        }
    }
    (best_pen > 0.01).then_some((best_pen, best_r, best_mid_y))
}

#[allow(clippy::too_many_arguments)]
fn apply_track_span_force(
    pen_m: f32,
    r_mid: Vec3,
    chassis_rot: Quat,
    linear_vel: Vec3,
    angular_vel: Vec3,
    k: f32,
    c: f32,
    preload_kn: f32,
    out: &mut SideSuspensionOutput,
) {
    let max_span_kn = (preload_kn * 1.35 * 0.35).max(0.5);
    let raw_lift = k * 0.75 * 0.35 * pen_m;
    let lift_kn = max_span_kn * (raw_lift / (raw_lift + max_span_kn));
    let v_point = linear_vel + angular_vel.cross(r_mid);
    let v_susp = suspension_damper_vel(v_point, linear_vel, chassis_rot);
    let c_eff = (if v_susp < 0.0 {
        c * COMPRESSION_DAMPING_MULT
    } else {
        c * REBOUND_DAMPING_MULT
    }) * 0.35;
    let engage = ((pen_m - 0.01) / 0.05).clamp(0.0, 1.0);
    let fn_kn = (lift_kn - c_eff * v_susp).clamp(0.0, max_span_kn) * engage;
    if fn_kn > 0.0 {
        let f_world = Vec3::new(0.0, fn_kn, 0.0);
        out.force_world_kn += f_world;
        out.torque_world_kn_m += r_mid.cross(f_world);
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_end_roller_probe(
    roller_center_u: [f32; 3],
    roller_radius_u: f32,
    u_per_m: f32,
    chassis_pos: DVec3,
    chassis_rot: Quat,
    linear_vel: Vec3,
    angular_vel: Vec3,
    k: f32,
    c: f32,
    preload_kn: f32,
    step_probe_m: f64,
    max_drop_m: f64,
    world: &impl VoxelSolidQuery,
    out: &mut SideSuspensionOutput,
) {
    let local_x = -roller_center_u[0] / u_per_m;
    let local_z = roller_center_u[2] / u_per_m;
    if !local_x.is_finite() || !local_z.is_finite() || !roller_center_u[1].is_finite() {
        return;
    }

    // Elevated bevel clearance with 3-point circular rim ramp keeps end rollers inactive on flat
    // ground and smoothly lifts the nose/tail onto steps without faking roadwheel traction.
    let roller_radius_m = (roller_radius_u.max(0.5) / u_per_m).clamp(0.05, 0.65);
    let bevel_y_m = ((roller_center_u[1] - roller_radius_u.max(0.0)).max(0.0) / u_per_m).min(0.42);
    let r_world = chassis_rot * Vec3::new(local_x, 0.0, local_z);
    let base_world = chassis_pos + r_world.as_dvec3();
    let roof_clamp_y = base_world.y + step_probe_m;
    let clear_y = base_world.y + f64::from(bevel_y_m);

    let up_y = (chassis_rot * Vec3::Y).y.max(0.45);
    let mut max_pen_m = 0.0_f32;
    for frac in [-0.75_f32, 0.0_f32, 0.75_f32] {
        let dz = roller_radius_m * frac;
        let rim_lift = f64::from(
            roller_radius_m
                - (roller_radius_m * roller_radius_m - dz * dz)
                    .max(0.0)
                    .sqrt(),
        );
        let sample_r = chassis_rot * Vec3::new(local_x, 0.0, local_z + dz);
        let sample_world = chassis_pos + sample_r.as_dvec3();
        let probe_top = (sample_world.y + step_probe_m).min(roof_clamp_y);
        if let Some(gy) = world
            .surface_height_below(sample_world.x, probe_top, sample_world.z, max_drop_m)
            .filter(|y| y.is_finite() && *y <= probe_top + 1e-4)
        {
            let roof_w = smoothstep_f32(0.0, STEP_PROBE_TAPER_M, (probe_top - gy) as f32);
            let raw_pen = (((gy - rim_lift) - clear_y) as f32) / up_y;
            if raw_pen.is_finite() && raw_pen > 0.0 {
                max_pen_m = max_pen_m.max(raw_pen * roof_w);
            }
        }
    }

    if !max_pen_m.is_finite() || max_pen_m <= 0.0 {
        return;
    }

    let max_roller_kn = (preload_kn * 1.35).max(1.0);
    let raw_lift = k * 0.85 * max_pen_m;
    let lift_kn = max_roller_kn * (raw_lift / (raw_lift + max_roller_kn));
    let v_point = linear_vel + angular_vel.cross(r_world);
    let v_susp = suspension_damper_vel(v_point, linear_vel, chassis_rot);
    let c_eff = if v_susp < 0.0 {
        c * COMPRESSION_DAMPING_MULT
    } else {
        c * REBOUND_DAMPING_MULT
    };
    let engage = (max_pen_m / 0.06).clamp(0.0, 1.0);
    let fn_kn = (lift_kn - c_eff * v_susp).clamp(0.0, max_roller_kn) * engage;
    if fn_kn > 0.0 {
        let f_world = Vec3::new(0.0, fn_kn, 0.0);
        out.force_world_kn += f_world;
        out.torque_world_kn_m += r_world.cross(f_world);
    }
}
