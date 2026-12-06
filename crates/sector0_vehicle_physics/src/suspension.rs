use glam::{DVec3, Quat, Vec3};
use sector0_data::vehicle::TrackSideDef;

/// Terrain and solid-block query interface implemented by servers and tests.
pub trait VoxelSolidQuery {
    /// Returns the highest solid surface Y at `(x, z)` at or below `y_start` within `max_drop`.
    fn surface_height_below(&self, x: f64, y_start: f64, z: f64, max_drop: f64) -> Option<f64>;

    /// Returns whether voxel cell `(bx, by, bz)` is solid.
    fn is_solid(&self, bx: i32, by: i32, bz: i32) -> bool;
}

/// Aggregated force and torque output from one track side's roadwheel springs.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SideSuspensionOutput {
    pub force_world_kn: Vec3,
    pub torque_world_kn_m: Vec3,
    pub grounded_count: usize,
}

/// Maximum downward roadwheel extension rate (`u/s`) over gaps/drops so unsupported wheels
/// droop with weighty damping rather than snapping to full extension in a single tick.
const MAX_DROOP_RATE_U_PER_S: f32 = 45.0;

/// Evaluates swept raycast torsion-bar spring-damper forces (preloaded around static ride height),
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
    let travel_up_m = travel_up_u / u_per_m;
    let travel_down_m = travel_down_u / u_per_m;
    let max_droop_step_u = MAX_DROOP_RATE_U_PER_S * dt_sub.max(0.0);
    let wheel_radius_m = (side.roadwheel_radius.max(0.5) / u_per_m).min(0.6);

    // Start probes slightly above 1 block (1.25 m) so 1-block terrain steps are detected cleanly
    // without catching overhead bridges >= 2 m above the tracks.
    let step_probe_m = 1.25_f64;
    let max_drop_m = step_probe_m + f64::from(travel_down_m) + 0.35;

    let k = if stiffness_kn_m.is_finite() {
        stiffness_kn_m.max(0.0)
    } else {
        0.0
    };
    let c = if damping_kn_s_m.is_finite() {
        damping_kn_s_m.max(0.0)
    } else {
        0.0
    };
    let preload_kn = if static_load_kn.is_finite() {
        static_load_kn.max(0.0)
    } else {
        0.0
    };
    // Progressive bump-stop cap <= 2.2x static wheel load kills the 10G stone-bump trampoline.
    let max_wheel_kn = (preload_kn * 2.2).max(1.0);
    let knee_kn = preload_kn * 1.65;
    let headroom_kn = (max_wheel_kn - knee_kn).max(1e-3);

    let mut out = SideSuspensionOutput::default();
    let sweep_offsets = [
        (-wheel_radius_m * 0.5, 0.25_f64),
        (0.0_f32, 0.50_f64),
        (wheel_radius_m * 0.5, 0.25_f64),
    ];

    for (wheel_idx, center) in side.roadwheel_centers.iter().enumerate() {
        let prev_u = offsets_out[wheel_idx];
        let prev_u = if prev_u.is_finite() {
            prev_u.clamp(-travel_down_u, travel_up_u)
        } else {
            0.0
        };
        let step_wheel_offset = |target_u: f32| -> f32 {
            let clamped = target_u.clamp(-travel_down_u, travel_up_u);
            if clamped < prev_u {
                (prev_u - max_droop_step_u).max(clamped)
            } else {
                clamped
            }
        };

        // Bedrock `.geo.json` mirrors X (left at +X, right at -X); negate to right-handed world space (-X left, +X right).
        let local_x = -center[0] / u_per_m;
        let local_z = center[2] / u_per_m;
        if !local_x.is_finite() || !local_z.is_finite() {
            offsets_out[wheel_idx] = 0.0;
            continue;
        }

        let r_world = chassis_rot * Vec3::new(local_x, 0.0, local_z);
        let contact_rest_world = chassis_pos + r_world.as_dvec3();

        // Swept 3-sample wheel footprint produces a smooth ramp transition across 1-block step edges.
        let mut h_weighted = 0.0_f64;
        let mut w_sum = 0.0_f64;
        for (dz, weight) in sweep_offsets {
            let sample_r = chassis_rot * Vec3::new(local_x, 0.0, local_z + dz);
            let sample_world = chassis_pos + sample_r.as_dvec3();
            if let Some(gy) = world
                .surface_height_below(
                    sample_world.x,
                    sample_world.y + step_probe_m,
                    sample_world.z,
                    max_drop_m,
                )
                .filter(|y| y.is_finite())
            {
                h_weighted += gy * weight;
                w_sum += weight;
            }
        }

        if w_sum <= 0.0 {
            offsets_out[wheel_idx] = step_wheel_offset(-travel_down_u);
            continue;
        }
        let ground_y = h_weighted / w_sum;

        let raw_comp_m = (ground_y - contact_rest_world.y) as f32;
        if !raw_comp_m.is_finite() || raw_comp_m < -travel_down_m {
            offsets_out[wheel_idx] = step_wheel_offset(-travel_down_u);
            continue;
        }

        out.grounded_count += 1;
        offsets_out[wheel_idx] = step_wheel_offset(raw_comp_m * u_per_m);

        let overshoot = (raw_comp_m - travel_up_m).max(0.0);
        let raw_spring = (preload_kn + k * raw_comp_m).max(0.0) + (k * 1.5) * overshoot;
        let spring_kn = if raw_spring <= knee_kn {
            raw_spring
        } else {
            let excess = raw_spring - knee_kn;
            knee_kn + headroom_kn * (excess / (excess + headroom_kn))
        };

        let v_point = linear_vel + angular_vel.cross(r_world);
        let damping_eff = if overshoot > 0.0 { c * 1.6 } else { c };
        let fn_kn = (spring_kn - damping_eff * v_point.y).clamp(0.0, max_wheel_kn);

        let f_world = Vec3::new(0.0, fn_kn, 0.0);
        out.force_world_kn += f_world;
        out.torque_world_kn_m += r_world.cross(f_world);
    }

    // Virtual front idler & rear sprocket climb probes lift the nose/tail onto 1-block steps
    // BEFORE roadwheel #1 or #7 hits a vertical block edge.
    for (roller_center, roller_radius) in [
        (side.idler_center, side.idler_radius),
        (side.sprocket_center, side.sprocket_radius),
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

    // Elevated bevel clearance keeps end rollers inactive on flat ground and engages on steps/ramps.
    let bevel_y_m = ((roller_center_u[1] - roller_radius_u.max(0.0)).max(0.0) / u_per_m).min(0.42);
    let r_world = chassis_rot * Vec3::new(local_x, 0.0, local_z);
    let base_world = chassis_pos + r_world.as_dvec3();

    let Some(ground_y) = world
        .surface_height_below(
            base_world.x,
            base_world.y + step_probe_m,
            base_world.z,
            max_drop_m,
        )
        .filter(|y| y.is_finite())
    else {
        return;
    };

    let pen_m = (ground_y - (base_world.y + f64::from(bevel_y_m))) as f32;
    if !pen_m.is_finite() || pen_m <= 0.0 {
        return;
    }

    let max_roller_kn = (preload_kn * 1.5).max(1.0);
    let raw_lift = k * 0.85 * pen_m;
    let lift_kn = max_roller_kn * (raw_lift / (raw_lift + max_roller_kn));
    let v_point = linear_vel + angular_vel.cross(r_world);
    let fn_kn = (lift_kn - c * v_point.y).clamp(0.0, max_roller_kn);
    if fn_kn > 0.0 {
        out.grounded_count += 1;
        let f_world = Vec3::new(0.0, fn_kn, 0.0);
        out.force_world_kn += f_world;
        out.torque_world_kn_m += r_world.cross(f_world);
    }
}
