use glam::{DVec3, EulerRot, Quat, Vec3};
use sector0_data::vehicle::{TrackSideDef, VehicleSpec};

use crate::suspension::{VoxelSolidQuery, solve_side_suspension};

/// Driver control inputs (sanitized internally against NaN/Inf).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DriveInput {
    /// Longitudinal drive request in `[-1.0, 1.0]` (`+1.0` forward, `-1.0` reverse).
    pub throttle: f32,
    /// Steering request in `[-1.0, 1.0]` (`+1.0` right / clockwise, `-1.0` left / counter-clockwise).
    pub steer: f32,
    /// Full track braking requested.
    pub brake: bool,
}

/// Damage/condition multipliers from module states (`engine`, `transmission`, tracks).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MobilityModifiers {
    pub engine_power_mult: f32,
    pub max_speed_mult: f32,
    pub left_track_intact: bool,
    pub right_track_intact: bool,
}

impl Default for MobilityModifiers {
    fn default() -> Self {
        Self {
            engine_power_mult: 1.0,
            max_speed_mult: 1.0,
            left_track_intact: true,
            right_track_intact: true,
        }
    }
}

/// Simulated rigid-body + suspension + drivetrain state of a tracked vehicle.
///
/// World position (`pos`) and velocity (`vel`) are in meters (`1 block = 1 m`);
/// `left_wheel_offsets`, `right_wheel_offsets`, `left_track_distance`, and `right_track_distance`
/// are stored in model units (`16 u = 1 m`) for direct consumption by `solve_track_links`.
#[derive(Debug, Clone, PartialEq)]
pub struct VehicleChassisState {
    pub pos: DVec3,
    pub vel: DVec3,
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub roll_rad: f32,
    pub angular_vel: Vec3,
    pub gear: i8,
    pub rpm: f32,
    pub left_wheel_offsets: Vec<f32>,
    pub right_wheel_offsets: Vec<f32>,
    pub left_track_distance: f32,
    pub right_track_distance: f32,
    pub left_slip: f32,
    pub right_slip: f32,
}

impl VehicleChassisState {
    /// Creates an upright, stationary chassis state sized to `spec`'s roadwheel counts.
    pub fn new(spec: &VehicleSpec, pos: DVec3, yaw_rad: f32) -> Self {
        let safe_pos = if pos.is_finite() { pos } else { DVec3::ZERO };
        let safe_yaw = if yaw_rad.is_finite() { yaw_rad } else { 0.0 };
        Self {
            pos: safe_pos,
            vel: DVec3::ZERO,
            yaw_rad: safe_yaw,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            angular_vel: Vec3::ZERO,
            gear: 0,
            rpm: 750.0,
            left_wheel_offsets: vec![0.0; spec.tracks_left.roadwheel_centers.len()],
            right_wheel_offsets: vec![0.0; spec.tracks_right.roadwheel_centers.len()],
            left_track_distance: 0.0,
            right_track_distance: 0.0,
            left_slip: 0.0,
            right_slip: 0.0,
        }
    }

    /// World orientation quaternion (`YXZ`: yaw around Y, pitch around X, roll around Z).
    pub fn rotation(&self) -> Quat {
        Quat::from_euler(EulerRot::YXZ, self.yaw_rad, self.pitch_rad, self.roll_rad)
    }
}

/// Advances chassis dynamics, 7+7 roadwheel suspension, drivetrain, neutral steer, and
/// solid-wall collision by `dt` seconds split into at least `substeps` sub-iterations.
pub fn step_chassis(
    state: &mut VehicleChassisState,
    input: &DriveInput,
    spec: &VehicleSpec,
    world: &impl VoxelSolidQuery,
    dt: f32,
    substeps: u8,
    mobility: MobilityModifiers,
) {
    if !dt.is_finite() || dt <= 0.0 {
        return;
    }
    sanitize_state(state, spec);

    let throttle = finite_or(input.throttle, 0.0).clamp(-1.0, 1.0);
    let steer = finite_or(input.steer, 0.0).clamp(-1.0, 1.0);
    let power_mult = finite_or(mobility.engine_power_mult, 1.0).clamp(0.0, 1.0);
    let speed_mult = finite_or(mobility.max_speed_mult, 1.0).clamp(0.0, 1.0);

    let u_per_m = if spec.units_per_meter.is_finite() && spec.units_per_meter > 0.0 {
        spec.units_per_meter
    } else {
        16.0
    };
    let mass = finite_or(spec.mobility.mass_tons, 50.0).max(0.5);
    let power_kw = finite_or(spec.mobility.engine_power_hp, 1000.0).max(0.0) * 0.7457 * power_mult;
    let max_fwd = finite_or(spec.mobility.max_forward_speed_mps, 15.0).max(0.5) * speed_mult;
    let max_rev = finite_or(spec.mobility.max_reverse_speed_mps, 6.0).max(0.5) * speed_mult;
    let neutral_steer_rad_s = finite_or(spec.mobility.neutral_steer_deg_per_sec, 30.0)
        .max(0.0)
        .to_radians();

    let half_ext = Vec3::from_array(spec.mobility.hull_half_extents_u) / u_per_m;
    let half_w = half_ext.x.abs().max(0.5);
    let half_h = half_ext.y.abs().max(0.3);
    let half_l = half_ext.z.abs().max(1.0);
    // Box rigid-body diagonal inertia in metric tons * m^2.
    let i_xx = (mass / 12.0) * (4.0 * half_h * half_h + 4.0 * half_l * half_l);
    let i_yy = (mass / 12.0) * (4.0 * half_w * half_w + 4.0 * half_l * half_l);
    let i_zz = (mass / 12.0) * (4.0 * half_w * half_w + 4.0 * half_h * half_h);
    let inv_inertia_local = Vec3::new(
        1.0 / i_xx.max(1.0),
        1.0 / i_yy.max(1.0),
        1.0 / i_zz.max(1.0),
    );

    let half_gauge_m = compute_track_half_gauge(&spec.tracks_left, &spec.tracks_right, u_per_m);
    let total_wheels = (spec.tracks_left.roadwheel_centers.len()
        + spec.tracks_right.roadwheel_centers.len())
    .max(1);
    let travel_up_m = (spec
        .tracks_left
        .suspension_travel_up
        .max(spec.tracks_right.suspension_travel_up)
        .max(0.0))
        / u_per_m;

    // Guarantee sub-step <= 0.02 s so high spring frequencies remain rock-solid stable.
    let min_substeps = ((dt / 0.02).ceil() as u32).clamp(1, 32) as u8;
    let n_sub = substeps.max(min_substeps);
    let dt_sub = dt / f32::from(n_sub);

    for _ in 0..n_sub {
        let rot = state.rotation();
        let fwd = rot * Vec3::NEG_Z;
        let right = rot * Vec3::X;
        let up = rot * Vec3::Y;

        let susp_l = solve_side_suspension(
            &spec.tracks_left,
            u_per_m,
            state.pos,
            rot,
            state.vel.as_vec3(),
            state.angular_vel,
            spec.mobility.suspension_stiffness,
            spec.mobility.suspension_damping,
            world,
            &mut state.left_wheel_offsets,
        );
        let susp_r = solve_side_suspension(
            &spec.tracks_right,
            u_per_m,
            state.pos,
            rot,
            state.vel.as_vec3(),
            state.angular_vel,
            spec.mobility.suspension_stiffness,
            spec.mobility.suspension_damping,
            world,
            &mut state.right_wheel_offsets,
        );

        let grounded_total = susp_l.grounded_count + susp_r.grounded_count;
        let grounded_frac = (grounded_total as f32 / total_wheels as f32).clamp(0.0, 1.0);
        let both_tracks_intact = mobility.left_track_intact && mobility.right_track_intact;
        let any_track_intact = mobility.left_track_intact || mobility.right_track_intact;

        let vel_vec = state.vel.as_vec3();
        let v_fwd = vel_vec.dot(fwd);
        let v_lat = vel_vec.dot(right);

        // Longitudinal traction force (kN).
        let mut force_world = susp_l.force_world_kn + susp_r.force_world_kn;
        force_world.y -= mass * 9.81;

        let mut f_long_kn = 0.0_f32;
        if grounded_frac > 0.0 {
            if input.brake {
                let stop_force = (v_fwd.abs() * mass / dt_sub).min(mass * 14.0);
                f_long_kn -= v_fwd.signum() * stop_force * grounded_frac;
            } else if throttle.abs() > 0.01
                && any_track_intact
                && power_mult > 0.0
                && speed_mult > 0.0
            {
                let track_mult = if both_tracks_intact { 1.0 } else { 0.45 };
                let max_spd = if throttle >= 0.0 { max_fwd } else { max_rev }.max(0.1);
                if throttle * v_fwd < -0.4 {
                    f_long_kn += throttle * mass * 11.0 * grounded_frac;
                } else {
                    let ratio = (v_fwd.abs() / max_spd).clamp(0.0, 1.15);
                    let taper = (1.0 - ratio).max(0.0);
                    let peak_kn = (power_kw / v_fwd.abs().max(2.6)).min(mass * 7.0);
                    f_long_kn += throttle * peak_kn * taper * track_mult * grounded_frac;
                }
            } else if v_fwd.abs() < 0.35 && steer.abs() < 0.05 {
                // Static parking / slope hold friction when idle at very low speed.
                let hold_force = (v_fwd.abs() * mass / dt_sub).min(mass * 5.0);
                f_long_kn -= v_fwd.signum() * hold_force * grounded_frac;
            }
            // Rolling + aero resistance.
            f_long_kn -= v_fwd * mass * 0.32 * grounded_frac;
        }

        // Lateral track grip (prevents lateral sliding on flat ground and sloped turns).
        let f_lat_kn = if grounded_frac > 0.0 {
            let max_lat_stop = v_lat.abs() * mass / dt_sub;
            -v_lat.signum() * max_lat_stop.min(mass * 16.0 * grounded_frac)
        } else {
            0.0
        };

        force_world += fwd * f_long_kn + right * f_lat_kn;

        // Differential steering & neutral steer yaw torque.
        let mut torque_world = susp_l.torque_world_kn_m + susp_r.torque_world_kn_m;
        let current_yaw_rate = state.angular_vel.dot(up);
        let mut target_yaw_rate = 0.0_f32;
        if grounded_frac > 0.0 && !input.brake && power_mult > 0.0 && speed_mult > 0.0 {
            if !both_tracks_intact && any_track_intact && throttle.abs() > 0.05 {
                // Broken single track pulls yaw toward the damaged track.
                let broken_dir = if mobility.left_track_intact {
                    1.0
                } else {
                    -1.0
                };
                target_yaw_rate = -broken_dir * neutral_steer_rad_s * 0.65 * throttle.signum();
            } else if both_tracks_intact && steer.abs() > 0.01 {
                let speed_factor = if throttle.abs() < 0.05 { 1.0 } else { 0.85 };
                target_yaw_rate =
                    -steer * neutral_steer_rad_s * speed_factor * power_mult.sqrt() * speed_mult;
            }
        }

        // Track yaw torque driving actual_yaw_rate -> target_yaw_rate cleanly.
        let yaw_err = target_yaw_rate - current_yaw_rate;
        let yaw_gain = if grounded_frac > 0.0 {
            i_yy * 14.0 * grounded_frac
        } else {
            0.0
        };
        torque_world += up * (yaw_err * yaw_gain);

        // Passive pitch/roll damping + mild air/ground angular stabilization.
        let ang_local = rot.inverse() * state.angular_vel;
        let damp_local = Vec3::new(-ang_local.x * i_xx * 0.65, 0.0, -ang_local.z * i_zz * 0.65);
        torque_world += rot * damp_local;

        // Semi-implicit Euler integration.
        let lin_acc = force_world / mass;
        let new_vel = vel_vec + lin_acc * dt_sub;
        state.vel = new_vel.as_dvec3();
        state.pos += state.vel * f64::from(dt_sub);

        let torque_local = rot.inverse() * torque_world;
        let ang_acc_local = torque_local * inv_inertia_local;
        let new_ang_vel = state.angular_vel + (rot * ang_acc_local) * dt_sub;
        state.angular_vel = new_ang_vel;

        let delta_q = Quat::from_scaled_axis(state.angular_vel * dt_sub);
        let q_next = (delta_q * rot).normalize();
        let (yaw_next, pitch_next, roll_next) = q_next.to_euler(EulerRot::YXZ);
        state.yaw_rad = yaw_next;
        state.pitch_rad = pitch_next.clamp(-1.15, 1.15);
        state.roll_rad = roll_next.clamp(-1.15, 1.15);

        // Belly floor clamp & solid wall collision (above 1-block step climb clearance).
        resolve_hull_terrain_constraints(state, half_w, half_h, half_l, travel_up_m, world);

        // Track belt advancement in model units `u` and slip telemetry.
        let post_rot = state.rotation();
        let post_fwd = post_rot * Vec3::NEG_Z;
        let post_up = post_rot * Vec3::Y;
        let post_v_fwd = state.vel.as_vec3().dot(post_fwd);
        let post_yaw_rate = state.angular_vel.dot(post_up);

        let mut v_left = if mobility.left_track_intact {
            post_v_fwd - post_yaw_rate * half_gauge_m
        } else {
            0.0
        };
        let mut v_right = if mobility.right_track_intact {
            post_v_fwd + post_yaw_rate * half_gauge_m
        } else {
            0.0
        };

        // Neutral steer explicitly keeps tracks counter-rotating cleanly even on tick 1.
        if throttle.abs() < 0.05 && steer.abs() > 0.01 && both_tracks_intact && grounded_frac > 0.0
        {
            let pivot_v = -post_yaw_rate * half_gauge_m;
            if pivot_v.abs() > 1e-4 {
                v_left = post_v_fwd + pivot_v;
                v_right = post_v_fwd - pivot_v;
            }
        }

        state.left_track_distance += v_left * u_per_m * dt_sub;
        state.right_track_distance += v_right * u_per_m * dt_sub;

        let lat_scrub = (v_lat.abs() / 3.0).min(0.8);
        let turn_scrub = (post_yaw_rate.abs() * half_gauge_m / 1.8).min(0.75);
        let accel_slip = if throttle.abs() > 0.2 && post_v_fwd.abs() < 2.0 {
            0.25 * throttle.abs()
        } else {
            0.0
        };
        state.left_slip = if mobility.left_track_intact {
            (lat_scrub + turn_scrub + accel_slip).clamp(0.0, 1.0)
        } else {
            1.0
        };
        state.right_slip = if mobility.right_track_intact {
            (lat_scrub + turn_scrub + accel_slip).clamp(0.0, 1.0)
        } else {
            1.0
        };
    }

    update_gear_and_rpm(state, throttle, steer, power_mult, max_fwd, max_rev);
}

fn resolve_hull_terrain_constraints(
    state: &mut VehicleChassisState,
    half_w: f32,
    half_h: f32,
    half_l: f32,
    travel_up_m: f32,
    world: &impl VoxelSolidQuery,
) {
    // Prevent chassis belly from sinking below center terrain support on sharp steps.
    if let Some(center_ground_y) =
        world.surface_height_below(state.pos.x, state.pos.y + 1.25, state.pos.z, 2.2)
    {
        let min_y = center_ground_y - f64::from(travel_up_m);
        if state.pos.y < min_y {
            state.pos.y = min_y;
            if state.vel.y < 0.0 {
                state.vel.y = 0.0;
            }
        }
    }

    // Check horizontal solid blocks at upper hull height (>= 1.25 m above local track bottom)
    // in the rotated hull frame so 1-block steps and ramps are climbed cleanly while tall walls
    // (>= 2 blocks) stop the chassis.
    let rot = state.rotation();
    let probe_y_local = 1.25_f32.min(half_h * 1.7);
    let samples = [
        Vec3::new(0.0, probe_y_local, -half_l),
        Vec3::new(-half_w * 0.85, probe_y_local, -half_l * 0.85),
        Vec3::new(half_w * 0.85, probe_y_local, -half_l * 0.85),
        Vec3::new(0.0, probe_y_local, half_l),
        Vec3::new(-half_w * 0.85, probe_y_local, half_l * 0.85),
        Vec3::new(half_w * 0.85, probe_y_local, half_l * 0.85),
    ];

    for local in samples {
        let offset = rot * local;
        let wx = state.pos.x + f64::from(offset.x);
        let wy = state.pos.y + f64::from(offset.y);
        let wz = state.pos.z + f64::from(offset.z);
        let bx = wx.floor() as i32;
        let by = wy.floor() as i32;
        let bz = wz.floor() as i32;
        if world.is_solid(bx, by, bz) {
            // If a climbable surface lies below the hull probe (e.g. 1-block step or smooth ramp),
            // do not treat the integer voxel cell as a vertical wall.
            let climbable = world
                .surface_height_below(wx, wy + 0.25, wz, 1.0)
                .is_some_and(|surf_y| surf_y <= wy + 0.1);
            if climbable {
                continue;
            }
            let horiz = Vec3::new(offset.x, 0.0, offset.z);
            let len = horiz.length();
            if len > 1e-4 {
                let n = horiz / len;
                state.pos.x -= f64::from(n.x) * 0.05;
                state.pos.z -= f64::from(n.z) * 0.05;
                let v_h = Vec3::new(state.vel.x as f32, 0.0, state.vel.z as f32);
                let into = v_h.dot(n);
                if into > 0.0 {
                    state.vel.x -= f64::from(n.x * into);
                    state.vel.z -= f64::from(n.z * into);
                }
            }
        }
    }
}

fn update_gear_and_rpm(
    state: &mut VehicleChassisState,
    throttle: f32,
    steer: f32,
    power_mult: f32,
    max_fwd: f32,
    max_rev: f32,
) {
    let fwd = state.rotation() * Vec3::NEG_Z;
    let v_fwd = state.vel.as_vec3().dot(fwd);

    if power_mult <= 0.01 {
        state.gear = 0;
        state.rpm = (state.rpm * 0.85).max(0.0);
        return;
    }

    if v_fwd < -0.25 || (throttle < -0.05 && v_fwd < 0.5) {
        let ratio = (v_fwd.abs() / max_rev.max(0.5)).clamp(0.0, 1.0);
        state.gear = if ratio > 0.45 { -2 } else { -1 };
        state.rpm = (900.0 + ratio * 1800.0 + throttle.abs() * 250.0).clamp(750.0, 3000.0);
    } else if throttle.abs() < 0.05 && v_fwd.abs() < 0.25 && steer.abs() < 0.05 {
        state.gear = 0;
        state.rpm = 750.0;
    } else if steer.abs() > 0.05 && v_fwd.abs() < 0.3 {
        state.gear = 1;
        state.rpm = (1200.0 + steer.abs() * 1100.0).clamp(750.0, 3000.0);
    } else {
        let ratio = (v_fwd.abs() / max_fwd.max(0.5)).clamp(0.0, 1.0);
        let gear = (1.0 + ratio * 5.0).floor().clamp(1.0, 6.0) as i8;
        state.gear = gear;
        let gear_band = (ratio * 6.0).fract();
        state.rpm = (950.0 + gear_band * 1450.0 + throttle.abs() * 450.0 + ratio * 300.0)
            .clamp(750.0, 3000.0);
    }
}

fn compute_track_half_gauge(left: &TrackSideDef, right: &TrackSideDef, u_per_m: f32) -> f32 {
    let lx = left
        .roadwheel_centers
        .first()
        .map(|c| c[0].abs())
        .unwrap_or_else(|| left.idler_center[0].abs());
    let rx = right
        .roadwheel_centers
        .first()
        .map(|c| c[0].abs())
        .unwrap_or_else(|| right.idler_center[0].abs());
    let avg_u = (lx + rx) * 0.5;
    if avg_u.is_finite() && avg_u > 1.0 {
        avg_u / u_per_m
    } else {
        1.35
    }
}

fn sanitize_state(state: &mut VehicleChassisState, spec: &VehicleSpec) {
    if !state.pos.is_finite() {
        state.pos = DVec3::ZERO;
    }
    if !state.vel.is_finite() {
        state.vel = DVec3::ZERO;
    }
    if !state.angular_vel.is_finite() {
        state.angular_vel = Vec3::ZERO;
    }
    state.yaw_rad = finite_or(state.yaw_rad, 0.0);
    state.pitch_rad = finite_or(state.pitch_rad, 0.0).clamp(-1.15, 1.15);
    state.roll_rad = finite_or(state.roll_rad, 0.0).clamp(-1.15, 1.15);
    state.left_track_distance = finite_or(state.left_track_distance, 0.0);
    state.right_track_distance = finite_or(state.right_track_distance, 0.0);
    state.rpm = finite_or(state.rpm, 750.0).clamp(0.0, 4000.0);
    state
        .left_wheel_offsets
        .resize(spec.tracks_left.roadwheel_centers.len(), 0.0);
    state
        .right_wheel_offsets
        .resize(spec.tracks_right.roadwheel_centers.len(), 0.0);
}

fn finite_or(val: f32, fallback: f32) -> f32 {
    if val.is_finite() { val } else { fallback }
}
