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

/// Evaluates raycast spring-damper forces and roadwheel compressions (in model units `u`) for one track side.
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
    world: &impl VoxelSolidQuery,
    offsets_out: &mut Vec<f32>,
) -> SideSuspensionOutput {
    offsets_out.clear();
    let n = side.roadwheel_centers.len();
    if n == 0 || !units_per_meter.is_finite() || units_per_meter <= 0.0 {
        return SideSuspensionOutput::default();
    }
    offsets_out.reserve(n);

    let u_per_m = units_per_meter;
    let travel_up_u = side.suspension_travel_up.max(0.0);
    let travel_down_u = side.suspension_travel_down.max(0.0);
    let travel_up_m = travel_up_u / u_per_m;
    let travel_down_m = travel_down_u / u_per_m;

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

    let mut out = SideSuspensionOutput::default();
    for center in &side.roadwheel_centers {
        // Bedrock `.geo.json` mirrors X (left at +X, right at -X); negate to right-handed world space (-X left, +X right).
        let local_x = -center[0] / u_per_m;
        let local_z = center[2] / u_per_m;
        if !local_x.is_finite() || !local_z.is_finite() {
            offsets_out.push(0.0);
            continue;
        }

        let r_world = chassis_rot * Vec3::new(local_x, 0.0, local_z);
        let contact_rest_world = chassis_pos + r_world.as_dvec3();

        let hit_y = world.surface_height_below(
            contact_rest_world.x,
            contact_rest_world.y + step_probe_m,
            contact_rest_world.z,
            max_drop_m,
        );

        let Some(ground_y) = hit_y.filter(|y| y.is_finite()) else {
            offsets_out.push(-travel_down_u);
            continue;
        };

        let raw_comp_m = (ground_y - contact_rest_world.y) as f32;
        if !raw_comp_m.is_finite() || raw_comp_m < -travel_down_m {
            offsets_out.push(-travel_down_u);
            continue;
        }

        out.grounded_count += 1;
        let offset_u = (raw_comp_m * u_per_m).clamp(-travel_down_u, travel_up_u);
        offsets_out.push(offset_u);

        let compression = raw_comp_m.max(0.0);
        let overshoot = (raw_comp_m - travel_up_m).max(0.0);
        let v_point = linear_vel + angular_vel.cross(r_world);

        let damping_eff = if overshoot > 0.0 { c * 3.0 } else { c };
        let spring_kn = k * compression + (k * 8.0) * overshoot;
        let fn_kn = (spring_kn - damping_eff * v_point.y).max(0.0);

        let f_world = Vec3::new(0.0, fn_kn, 0.0);
        out.force_world_kn += f_world;
        out.torque_world_kn_m += r_world.cross(f_world);
    }

    out
}
