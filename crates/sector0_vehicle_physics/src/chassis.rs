use glam::{DVec3, EulerRot, Quat, Vec3};
use sector0_data::vehicle::{
    ChassisKind, EngineKind, TrackSideDef, VehicleSpec, WheelSide, WheeledChassisDef,
};

use crate::suspension::{
    SideSuspensionOutput, VoxelSolidQuery, resync_side_wheel_offsets, smoothstep_f32,
    solve_side_suspension,
};
use crate::wheeled::{WheeledRuntimeModifiers, step_wheeled_chassis};

pub(crate) const CG_HEIGHT_M: f32 = 1.15;
const SHIFT_DURATION_S: f32 = 0.18;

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
    pub turbine_spool: f32,
    pub shift_timer_s: f32,
    pub left_wheel_offsets: Vec<f32>,
    pub right_wheel_offsets: Vec<f32>,
    pub left_track_distance: f32,
    pub right_track_distance: f32,
    pub left_slip: f32,
    pub right_slip: f32,
    /// Current front-axle Ackermann steering angle in radians (`+` right, `-` left); `0.0` for tracked hulls.
    pub steer_angle_rad: f32,
}

impl Default for VehicleChassisState {
    fn default() -> Self {
        Self {
            pos: DVec3::ZERO,
            vel: DVec3::ZERO,
            yaw_rad: 0.0,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            angular_vel: Vec3::ZERO,
            gear: 0,
            rpm: 750.0,
            turbine_spool: 0.0,
            shift_timer_s: 0.0,
            left_wheel_offsets: Vec::new(),
            right_wheel_offsets: Vec::new(),
            left_track_distance: 0.0,
            right_track_distance: 0.0,
            left_slip: 0.0,
            right_slip: 0.0,
            steer_angle_rad: 0.0,
        }
    }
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
            turbine_spool: 0.0,
            shift_timer_s: 0.0,
            left_wheel_offsets: vec![
                0.0;
                side_wheel_count(
                    spec.tracks_left.as_ref(),
                    spec.wheeled.as_ref(),
                    WheelSide::Left
                )
            ],
            right_wheel_offsets: vec![
                0.0;
                side_wheel_count(
                    spec.tracks_right.as_ref(),
                    spec.wheeled.as_ref(),
                    WheelSide::Right
                )
            ],
            left_track_distance: 0.0,
            right_track_distance: 0.0,
            left_slip: 0.0,
            right_slip: 0.0,
            steer_angle_rad: 0.0,
        }
    }

    /// World orientation quaternion (`YXZ`: yaw around Y, pitch around X, roll around Z).
    pub fn rotation(&self) -> Quat {
        Quat::from_euler(EulerRot::YXZ, self.yaw_rad, self.pitch_rad, self.roll_rad)
    }
}

pub(crate) struct HullInertia {
    pub mass: f32,
    pub half_w: f32,
    pub half_h: f32,
    pub half_l: f32,
    pub inertia_local: Vec3,
    pub inv_inertia_local: Vec3,
}

fn compute_hull_inertia(spec: &VehicleSpec, u_per_m: f32) -> HullInertia {
    let mass = finite_or(spec.mobility.mass_tons, 50.0).max(0.5);
    let half_ext = Vec3::from_array(spec.mobility.hull_half_extents_u) / u_per_m;
    let half_w = half_ext.x.abs().max(0.5);
    let half_h = half_ext.y.abs().max(0.3);
    let half_l = half_ext.z.abs().max(1.0);
    // Box rigid-body diagonal inertia in metric tons * m^2.
    let i_xx = ((mass / 12.0) * (4.0 * half_h * half_h + 4.0 * half_l * half_l)).max(1.0);
    let i_yy = ((mass / 12.0) * (4.0 * half_w * half_w + 4.0 * half_l * half_l)).max(1.0);
    let i_zz = ((mass / 12.0) * (4.0 * half_w * half_w + 4.0 * half_h * half_h)).max(1.0);
    HullInertia {
        mass,
        half_w,
        half_h,
        half_l,
        inertia_local: Vec3::new(i_xx, i_yy, i_zz),
        inv_inertia_local: Vec3::new(1.0 / i_xx, 1.0 / i_yy, 1.0 / i_zz),
    }
}

/// Applies a weapon firing recoil impulse (`impulse_kn_s`, in kN·s = metric-ton·m/s) along `-fire_dir`
/// through `muzzle_world`, rocking the hull backward (or rolling sideways when firing broadside).
pub fn apply_recoil_impulse(
    state: &mut VehicleChassisState,
    spec: &VehicleSpec,
    muzzle_world: DVec3,
    fire_dir: Vec3,
    impulse_kn_s: f32,
) {
    if !muzzle_world.is_finite()
        || !fire_dir.is_finite()
        || !impulse_kn_s.is_finite()
        || impulse_kn_s <= 0.0
    {
        return;
    }
    let dir = fire_dir.normalize_or_zero();
    if dir.length_squared() < 1e-6 {
        return;
    }
    sanitize_state(state, spec);

    let u_per_m = safe_units_per_meter(spec);
    let hull = compute_hull_inertia(spec, u_per_m);
    let rot = state.rotation();
    let j_world = -dir * impulse_kn_s;

    state.vel += (j_world / hull.mass).as_dvec3();

    // Heavy tank lower hull & running gear put real CG around ~0.98 m above ground.
    let cg_world = state.pos + (rot * Vec3::new(0.0, CG_HEIGHT_M * 0.85, 0.0)).as_dvec3();
    let r_world = (muzzle_world - cg_world).as_vec3();
    let angular_impulse_local = rot.inverse() * r_world.cross(j_world);
    let delta_ang_local = angular_impulse_local * hull.inv_inertia_local;
    state.angular_vel += rot * delta_ang_local;
}

/// Advances chassis dynamics, suspension, drivetrain, steering, and full OBB-vs-voxel collision
/// by `dt` seconds split into `>= substeps` iterations, using default wheeled/deploy modifiers.
pub fn step_chassis(
    state: &mut VehicleChassisState,
    input: &DriveInput,
    spec: &VehicleSpec,
    world: &impl VoxelSolidQuery,
    dt: f32,
    substeps: u8,
    mobility: MobilityModifiers,
) {
    step_chassis_with_modifiers(
        state,
        input,
        spec,
        world,
        dt,
        substeps,
        mobility,
        WheeledRuntimeModifiers::default(),
    );
}

/// Advances chassis dynamics for tracked or wheeled running gear with runtime tire-damage,
/// deploy-damping, and movement-lock modifiers.
#[allow(clippy::too_many_arguments)]
pub fn step_chassis_with_modifiers(
    state: &mut VehicleChassisState,
    input: &DriveInput,
    spec: &VehicleSpec,
    world: &impl VoxelSolidQuery,
    dt: f32,
    substeps: u8,
    mobility: MobilityModifiers,
    modifiers: WheeledRuntimeModifiers,
) {
    if !dt.is_finite() || dt <= 0.0 {
        return;
    }
    sanitize_state(state, spec);

    let u_per_m = safe_units_per_meter(spec);
    let hull = compute_hull_inertia(spec, u_per_m);

    if spec.chassis_kind == ChassisKind::Wheeled {
        step_wheeled_chassis(
            state, input, spec, world, dt, substeps, mobility, modifiers, u_per_m, &hull,
        );
        return;
    }

    let deploy_damping_mult = finite_or(modifiers.deploy_damping_mult, 1.0).clamp(0.25, 10.0);
    let throttle = if modifiers.movement_locked {
        0.0
    } else {
        finite_or(input.throttle, 0.0).clamp(-1.0, 1.0)
    };
    let steer = if modifiers.movement_locked {
        0.0
    } else {
        finite_or(input.steer, 0.0).clamp(-1.0, 1.0)
    };
    let brake = modifiers.movement_locked || input.brake;
    let power_mult = finite_or(mobility.engine_power_mult, 1.0).clamp(0.0, 1.0);
    let speed_mult = finite_or(mobility.max_speed_mult, 1.0).clamp(0.0, 1.0);

    let mass = hull.mass;
    let power_kw = finite_or(spec.mobility.engine_power_hp, 1000.0).max(0.0) * 0.7457 * power_mult;
    let max_fwd = finite_or(spec.mobility.max_forward_speed_mps, 15.0).max(0.5) * speed_mult;
    let max_rev = finite_or(spec.mobility.max_reverse_speed_mps, 6.0).max(0.5) * speed_mult;
    let neutral_steer_rad_s = finite_or(spec.mobility.neutral_steer_deg_per_sec, 30.0)
        .max(0.0)
        .to_radians();

    let left_track = spec.tracks_left.as_ref();
    let right_track = spec.tracks_right.as_ref();

    let half_gauge_m = compute_track_half_gauge(left_track, right_track, u_per_m);
    let (front_wheel_z, rear_wheel_z) = compute_wheel_z_span(left_track, u_per_m, hull.half_l);
    let total_wheels = (left_track.map_or(0, |t| t.roadwheel_centers.len())
        + right_track.map_or(0, |t| t.roadwheel_centers.len()))
    .max(1);
    let static_load_kn = (mass * 9.81) / (total_wheels as f32);
    let side_weight_kn = mass * 9.81 * 0.5;
    let left_preloads = compute_tracked_side_preloads(left_track, side_weight_kn, u_per_m);
    let right_preloads = compute_tracked_side_preloads(right_track, side_weight_kn, u_per_m);
    let travel_up_m = (left_track
        .map_or(0.0, |t| t.suspension_travel_up)
        .max(right_track.map_or(0.0, |t| t.suspension_travel_up))
        .max(0.0))
        / u_per_m;

    // Guarantee sub-step <= 0.02 s so torsion-bar spring frequencies remain rock-solid stable.
    let min_substeps = ((dt / 0.02).ceil() as u32).clamp(1, 32) as u8;
    let n_sub = substeps.max(min_substeps);
    let dt_sub = dt / f32::from(n_sub);
    let mut prev_constraint = HullConstraintOutcome::default();

    for _ in 0..n_sub {
        // Update engine spool & active gear-shift torque dip timer.
        // Diesel engines respond crisply without turbine spin-up lag.
        let is_diesel = spec.mobility.engine_kind == EngineKind::Diesel;
        let spool_target = if power_mult > 0.01 && !brake {
            throttle.abs().max(steer.abs() * 0.45)
        } else {
            0.0
        };
        let (spool_up_rate, spool_down_rate) = if is_diesel { (9.0, 3.5) } else { (2.4, 1.2) };
        if spool_target > state.turbine_spool {
            state.turbine_spool = (state.turbine_spool + spool_up_rate * dt_sub).min(spool_target);
        } else {
            state.turbine_spool =
                (state.turbine_spool - spool_down_rate * dt_sub).max(spool_target);
        }
        state.shift_timer_s = (state.shift_timer_s - dt_sub).max(0.0);

        let rot = state.rotation();
        let fwd = rot * Vec3::NEG_Z;
        let right = rot * Vec3::X;
        let up = rot * Vec3::Y;

        let susp_l = match left_track {
            Some(side) => solve_side_suspension(
                side,
                u_per_m,
                state.pos,
                rot,
                state.vel.as_vec3(),
                state.angular_vel,
                spec.mobility.suspension_stiffness,
                spec.mobility.suspension_damping * deploy_damping_mult.min(2.5),
                static_load_kn,
                &left_preloads,
                hull.inertia_local.z,
                dt_sub,
                world,
                &mut state.left_wheel_offsets,
            ),
            None => {
                state.left_wheel_offsets.clear();
                SideSuspensionOutput::default()
            }
        };
        let susp_r = match right_track {
            Some(side) => solve_side_suspension(
                side,
                u_per_m,
                state.pos,
                rot,
                state.vel.as_vec3(),
                state.angular_vel,
                spec.mobility.suspension_stiffness,
                spec.mobility.suspension_damping * deploy_damping_mult.min(2.5),
                static_load_kn,
                &right_preloads,
                hull.inertia_local.z,
                dt_sub,
                world,
                &mut state.right_wheel_offsets,
            ),
            None => {
                state.right_wheel_offsets.clear();
                SideSuspensionOutput::default()
            }
        };

        let grounded_total = susp_l.grounded_count + susp_r.grounded_count;
        let (avg_mu_long, avg_mu_lat) = if grounded_total > 0 {
            let inv = 1.0 / (grounded_total as f32);
            (
                (susp_l.sum_mu_long + susp_r.sum_mu_long) * inv,
                (susp_l.sum_mu_lat + susp_r.sum_mu_lat) * inv,
            )
        } else {
            let (ml, mlat, _) = crate::suspension::SurfaceGripClass::Dirt.grip_params();
            (ml, mlat)
        };
        // Tracked running gear keeps strong off-road traction (Dirt 0.80 -> 1.00 baseline)
        // while reacting to Paved (+5%), Mud (-15%), and Ice (noticeably slick).
        let surface_long_mult = (0.48 + 0.65 * avg_mu_long).clamp(0.42, 1.05);
        let surface_lat_mult = (0.20 + 1.067 * avg_mu_lat).clamp(0.32, 1.08);
        let total_grounded_w = susp_l.grounded_weight + susp_r.grounded_weight;
        let grounded_frac = (total_grounded_w / total_wheels as f32).clamp(0.0, 1.0);
        let min_side_w = susp_l.grounded_weight.min(susp_r.grounded_weight);
        let both_sides_t = min_side_w.clamp(0.0, 1.0);
        // Track weight concentrates onto whichever roadwheels have contact, blending smoothly by
        // min-side grounded ratio so losing one wheel never snaps traction or roll damping.
        let roll_abs = state.roll_rad.abs();
        let roll_grip_both = (1.0 - (roll_abs - 0.55).max(0.0) / 0.40).clamp(0.35, 1.0);
        let roll_grip_single = (1.0 - (roll_abs - 0.18).max(0.0) / 0.30).clamp(0.05, 1.0);
        let grip_both = (total_grounded_w / 2.0).clamp(0.0, 1.0) * roll_grip_both;
        let grip_single = (0.25 + 0.10 * (total_grounded_w - 1.0).clamp(0.0, 1.0))
            * total_grounded_w.clamp(0.0, 1.0)
            * roll_grip_single;
        let traction_grip = grip_single + (grip_both - grip_single) * both_sides_t;
        let both_tracks_intact = mobility.left_track_intact && mobility.right_track_intact;
        let any_track_intact = mobility.left_track_intact || mobility.right_track_intact;

        let vel_vec = state.vel.as_vec3();
        let v_fwd = vel_vec.dot(fwd);
        // Project lateral track grip onto the horizontal ground plane so rolled hulls never convert
        // downward gravity (`vel.y`) into upward anti-gravity lift or self-reinforcing overturning torque!
        let right_horiz = Vec3::new(right.x, 0.0, right.z).normalize_or_zero();
        let v_lat = vel_vec.dot(right_horiz);

        // Longitudinal traction force (kN).
        let mut force_world = susp_l.force_world_kn + susp_r.force_world_kn;
        force_world.y -= mass * 9.81;

        let mut f_long_kn = 0.0_f32;
        if grounded_frac > 0.0 {
            if brake {
                // Heavy MBT braking (~0.80 G) pitches the nose visibly instead of instant arcade stop.
                let stop_force =
                    (v_fwd.abs() * mass / dt_sub).min(mass * 8.0 * surface_long_mult);
                f_long_kn -= v_fwd.signum() * stop_force * traction_grip;
            } else if throttle.abs() > 0.01
                && any_track_intact
                && power_mult > 0.0
                && speed_mult > 0.0
            {
                // Single severed track pins that side into the ground: near-zero straight drive, pivots around the dead track.
                let track_mult = if both_tracks_intact { 1.0 } else { 0.08 };
                let max_spd = if throttle >= 0.0 { max_fwd } else { max_rev }.max(0.1);
                if throttle * v_fwd < -0.4 {
                    f_long_kn += throttle * mass * 7.8 * surface_long_mult * traction_grip;
                } else {
                    let gov_band = (0.22 * max_spd).max(0.6);
                    let governor = ((max_spd - v_fwd.abs()) / gov_band).clamp(0.0, 1.0);
                    let spool_mult = if is_diesel {
                        0.94 + 0.06 * state.turbine_spool
                    } else {
                        0.72 + 0.28 * state.turbine_spool
                    };
                    let shift_mult = if state.shift_timer_s > 0.0 { 0.25 } else { 1.0 };
                    // Low-gear torque-converter multiplication gives authentic ~0.55 G breakaway
                    // torque for climbing stepped ramps/crests while keeping 4s flat launch realistic.
                    let low_gear_t = (1.0 - (v_fwd.abs() / 3.2).clamp(0.0, 1.0)).powi(2);
                    let base_kn = (power_kw / v_fwd.abs().max(7.2)).min(mass * 2.45);
                    let peak_kn = (base_kn * (1.0 + 1.35 * low_gear_t)).min(mass * 5.6);
                    f_long_kn += throttle
                        * peak_kn
                        * governor
                        * spool_mult
                        * shift_mult
                        * track_mult
                        * surface_long_mult
                        * traction_grip;
                }
            } else if v_fwd.abs() < 0.45 && steer.abs() < 0.08 {
                // Static parking / slope hold friction smoothly ramped at very low idle speed.
                let hold_w = (1.0 - smoothstep_f32(0.15, 0.45, v_fwd.abs()))
                    * (1.0 - smoothstep_f32(0.02, 0.08, steer.abs()));
                let hold_force = (v_fwd.abs() * mass / dt_sub).min(mass * 5.0);
                f_long_kn -= v_fwd.signum() * hold_force * hold_w * traction_grip;
            }

            // Physical tangential gravity along slopes: adds authentic hill weight when climbing
            // and natural downhill roll when coasting in neutral (engine braking holds slow
            // controlled downhill descents steady).
            if fwd.y.abs() > 0.02
                && !brake
                && !(v_fwd.abs() < 0.25 && throttle.abs() < 0.01)
            {
                let downhill_throttle = throttle.abs() > 0.05 && (throttle * fwd.y) < 0.0;
                if !downhill_throttle {
                    f_long_kn -= mass * 9.81 * fwd.y * 0.25 * grounded_frac;
                }
            }

            // Track-scrub speed bleed in hard turns.
            if steer.abs() > 0.15 && v_fwd.abs() > 0.5 {
                let speed_frac = (v_fwd.abs() / max_fwd.max(1.0)).clamp(0.2, 1.0);
                f_long_kn -=
                    v_fwd.signum() * mass * 0.95 * steer.abs() * speed_frac * traction_grip;
            }

            // Rolling + aerodynamic drag calibrated to let the Abrams cruise near max_fwd.
            // A severed track drags heavily across the ground, arresting forward momentum like War Thunder.
            let drag_coeff = if both_tracks_intact { 0.042 } else { 1.85 };
            f_long_kn -= v_fwd * mass * drag_coeff * traction_grip;
        }

        // Lateral track grip with softened proportional gain (prevents violent pit-edge roll whip).
        let f_lat_kn = if grounded_frac > 0.0 {
            let lat_gain = (mass * 18.0 * surface_lat_mult).min(mass / dt_sub);
            let max_lat = mass * 14.0 * surface_lat_mult * traction_grip;
            (-v_lat * lat_gain).clamp(-max_lat, max_lat)
        } else {
            0.0
        };

        // Hydrodynamic water drag when wading/submerged in rivers or lakes.
        if let Some(water_y) = world.water_surface_y(state.pos.x, state.pos.y + 1.4, state.pos.z) {
            let depth = (water_y - state.pos.y) as f32;
            if depth > 0.15 {
                let sub = ((depth - 0.15) / 1.4).clamp(0.0, 1.0);
                let spd = vel_vec.length();
                if spd > 0.05 {
                    let drag = (mass * (0.65 + 0.18 * spd) * sub).min(spd * mass / dt_sub);
                    force_world -= (vel_vec / spd) * drag;
                }
            }
        }

        // Keep traction parallel to chassis when climbing, smoothly flatten vertical component
        // when driving downhill over drop-off lips or pushing directly into an unclimbable wall.
        let drive_flatten = if throttle.abs() > 0.01 && f_long_kn * throttle >= 0.0 {
            let drive_dir_y = throttle.signum() * fwd.y;
            let throttle_w = ((throttle.abs() - 0.01) / 0.04).clamp(0.0, 1.0);
            smoothstep_f32(0.0, -0.25, drive_dir_y) * throttle_w
        } else {
            0.0
        };
        let pushing_into_wall = prev_constraint.wall_contact
            && (prev_constraint.wedged
                || (fwd.x * prev_constraint.wall_normal_xz.x
                    + fwd.z * prev_constraint.wall_normal_xz.z)
                    * f_long_kn
                    < 0.0);
        let traction_fwd = if pushing_into_wall {
            Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero()
        } else if drive_flatten > 0.0 {
            Vec3::new(fwd.x, fwd.y * (1.0 - 0.75 * drive_flatten), fwd.z).normalize_or_zero()
        } else {
            fwd
        };
        let f_traction_world = traction_fwd * f_long_kn + right_horiz * f_lat_kn;
        force_world += f_traction_world;

        // Differential steering & neutral steer yaw torque + CG lever-arm pitch/roll weight transfer.
        // Attenuate CG-offset torque while pressed/wedged against walls so full throttle never
        // winds up nose-rocking or catapulting inside pits.
        let mut torque_world = susp_l.torque_world_kn_m + susp_r.torque_world_kn_m;
        let mut cg_torque_world = Vec3::ZERO;
        if grounded_frac > 0.0 {
            let mut lever_scale = if modifiers.movement_locked {
                1.0 / deploy_damping_mult.max(1.0)
            } else {
                1.0
            };
            if prev_constraint.wall_contact {
                lever_scale *= if prev_constraint.wedged { 0.08 } else { 0.15 };
            }
            let f_lat_for_torque = f_lat_kn.clamp(-mass * 4.0, mass * 4.0);
            let f_traction_for_torque = traction_fwd * f_long_kn + right_horiz * f_lat_for_torque;
            cg_torque_world = (-up * (CG_HEIGHT_M * lever_scale)).cross(f_traction_for_torque);
            torque_world += cg_torque_world;
        }

        let current_yaw_rate = state.angular_vel.dot(up);
        let mut target_yaw_rate = 0.0_f32;
        if grounded_frac > 0.0 && !brake && power_mult > 0.0 && speed_mult > 0.0 {
            if !both_tracks_intact && any_track_intact && throttle.abs() > 0.05 {
                // Broken single track pulls yaw toward the damaged track.
                let broken_dir = if mobility.left_track_intact {
                    1.0
                } else {
                    -1.0
                };
                target_yaw_rate = -broken_dir * neutral_steer_rad_s * 0.65 * throttle.signum();
            } else if both_tracks_intact && steer.abs() > 0.01 {
                let can_pivot = spec.mobility.can_neutral_steer;
                let stationary_no_throttle = throttle.abs() < 0.05 && v_fwd.abs() < 0.35;
                if can_pivot || !stationary_no_throttle {
                    let speed_denom = if v_fwd < 0.0 { max_rev } else { max_fwd }.max(0.5);
                    let speed_t = (v_fwd.abs() / speed_denom).clamp(0.0, 1.0);
                    let steer_taper = 1.0 + (0.45 - 1.0) * speed_t;
                    // Non-neutral-steer tanks (clutch-brake) require forward/reverse motion to turn
                    // rather than pivoting in place when pinned against a wall at v_fwd == 0.
                    let non_pivot_scale = if can_pivot {
                        1.0
                    } else {
                        (v_fwd.abs() / 1.8).clamp(0.0, 1.0)
                    };
                    // Match wheeled Ackermann reverse convention: S+D swings the rear right.
                    let rev_sign = if v_fwd < -0.25 || (throttle < -0.05 && v_fwd <= 0.15) {
                        -1.0
                    } else {
                        1.0
                    };
                    target_yaw_rate = -steer
                        * rev_sign
                        * neutral_steer_rad_s
                        * steer_taper
                        * non_pivot_scale
                        * surface_lat_mult.clamp(0.45, 1.0)
                        * power_mult.sqrt()
                        * speed_mult;
                }
            }
        }

        // Heavy yaw inertia response (`i_yy * 5.0`) avoids twitchy arcade pivoting.
        let yaw_err = target_yaw_rate - current_yaw_rate;
        let yaw_gain = if grounded_frac > 0.0 {
            hull.inertia_local.y * 5.0 * grounded_frac
        } else {
            0.0
        };
        torque_world += up * (yaw_err * yaw_gain);

        // Passive pitch/roll damping + physical gravity righting moment blended smoothly by
        // min-side grounded ratio so single-wheel lift-off never snaps damping or righting torque.
        let ang_local = rot.inverse() * state.angular_vel;
        let grounded_presence = total_grounded_w.clamp(0.0, 1.0);
        let single_side_t = 1.0 - both_sides_t;
        let excess_single = (roll_abs - 0.12).max(0.0);
        let torque_single = -state.roll_rad.signum()
            * excess_single
            * hull.inertia_local.z
            * (4.2 + excess_single * 7.5);
        let excess_both = (roll_abs - 0.42).max(0.0);
        let torque_both = -state.roll_rad.signum() * excess_both * hull.inertia_local.z * 6.5;
        let righting_roll_torque =
            grounded_presence * (torque_both + (torque_single - torque_both) * single_side_t);

        let high_roll_t = smoothstep_f32(0.15, 0.25, roll_abs);
        let roll_damp_mult = 0.65 + (2.4 - 0.65) * single_side_t * high_roll_t;
        let pitch_damp_rate = (0.65 * deploy_damping_mult).min(0.45 / dt_sub.max(1e-4));
        let roll_damp_rate = (roll_damp_mult * deploy_damping_mult).min(0.45 / dt_sub.max(1e-4));
        let damp_local = Vec3::new(
            -ang_local.x * hull.inertia_local.x * pitch_damp_rate,
            0.0,
            -ang_local.z * hull.inertia_local.z * roll_damp_rate + righting_roll_torque,
        );
        torque_world += rot * damp_local;

        // Semi-implicit Euler integration with bounded upward launch gain (<= 0.35 m/s per 0.05s tick)
        // so step climbs & pit exits stay heavy and planted without hopping.
        let lin_acc = force_world / mass;
        let mut new_vel = vel_vec + lin_acc * dt_sub;
        let max_up_vel_y = vel_vec.y.max(0.0) + 7.0 * dt_sub;
        if new_vel.y > max_up_vel_y {
            new_vel.y = max_up_vel_y;
        }
        state.vel = new_vel.as_dvec3();
        state.pos += state.vel * f64::from(dt_sub);

        let torque_local = rot.inverse() * torque_world;
        let mut delta_ang_local = (torque_local * hull.inv_inertia_local) * dt_sub;
        let max_pr_dv = 2.5 * dt_sub;
        delta_ang_local.x = delta_ang_local.x.clamp(-max_pr_dv, max_pr_dv);
        delta_ang_local.z = delta_ang_local.z.clamp(-max_pr_dv, max_pr_dv);
        state.angular_vel += rot * delta_ang_local;
        let cg_delta_local = ((rot.inverse() * cg_torque_world) * hull.inv_inertia_local) * dt_sub;
        let cg_delta_world = rot
            * Vec3::new(
                cg_delta_local.x.clamp(-max_pr_dv, max_pr_dv),
                0.0,
                cg_delta_local.z.clamp(-max_pr_dv, max_pr_dv),
            );

        let delta_q = Quat::from_scaled_axis(state.angular_vel * dt_sub);
        let q_next = (delta_q * rot).normalize();
        let (yaw_next, pitch_next, roll_next) = q_next.to_euler(EulerRot::YXZ);
        state.yaw_rad = yaw_next;
        let clamped_pitch = pitch_next.clamp(-1.15, 1.15);
        // Cap lateral roll below self-sustaining 1-track balance (~39 deg) so ledge drops settle flat onto both tracks.
        let clamped_roll = roll_next.clamp(-0.68, 0.68);
        if (clamped_pitch - pitch_next).abs() > 1e-4 || (clamped_roll - roll_next).abs() > 1e-4 {
            let mut local_w = q_next.inverse() * state.angular_vel;
            if (clamped_pitch - pitch_next).abs() > 1e-4 && local_w.x * pitch_next.signum() > 0.0 {
                local_w.x = 0.0;
            }
            if (clamped_roll - roll_next).abs() > 1e-4 && local_w.z * roll_next.signum() > 0.0 {
                local_w.z = 0.0;
            }
            state.angular_vel = q_next * local_w;
        }
        state.pitch_rad = clamped_pitch;
        state.roll_rad = clamped_roll;

        // Full perimeter + underside + upper-hull OBB-vs-voxel separation.
        let constraint = resolve_hull_terrain_constraints_inner(
            state,
            &hull,
            half_gauge_m,
            front_wheel_z,
            rear_wheel_z,
            travel_up_m,
            dt_sub,
            false,
            prev_constraint.wall_contact,
            world,
        );
        if constraint.wall_contact && !prev_constraint.wall_contact {
            // Cancel 85% of the surviving (post-0.72 damping) first-substep CG-offset torque on wall hit.
            state.angular_vel -= cg_delta_world * (0.85 * 0.72);
        }
        prev_constraint = constraint;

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
        if spec.mobility.can_neutral_steer
            && throttle.abs() < 0.05
            && steer.abs() > 0.01
            && both_tracks_intact
            && grounded_frac > 0.0
        {
            let pivot_v = -post_yaw_rate * half_gauge_m;
            if pivot_v.abs() > 1e-4 {
                v_left = post_v_fwd + pivot_v;
                v_right = post_v_fwd - pivot_v;
            }
        }

        let lat_scrub = (v_lat.abs() / 3.0).min(0.8);
        let turn_scrub = (post_yaw_rate.abs() * half_gauge_m / 1.8).min(0.75);
        let accel_slip = if throttle.abs() > 0.2 && post_v_fwd.abs() < 2.0 {
            0.25 * throttle.abs()
        } else {
            0.0
        };
        // Steep-slope & low-contact wheelspin ("буксование") when clawing up steep ramps or pits.
        let slope_slip = if throttle.abs() > 0.35
            && !brake
            && grounded_total > 0
            && power_mult > 0.01
            && speed_mult > 0.01
            && any_track_intact
        {
            let climb_sin = throttle.signum() * post_fwd.y;
            let slope_t = ((climb_sin - 0.16) / 0.24).clamp(0.0, 1.0);
            let sparse_t = if grounded_total < 4 {
                ((4 - grounded_total) as f32 / 3.0).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let terrain_load = slope_t.max(sparse_t * 0.85);
            if terrain_load > 0.0 {
                let low_speed_t = (1.0 - (post_v_fwd.abs() / 6.0).clamp(0.0, 1.0)).clamp(0.25, 1.0);
                ((0.45 + 0.50 * terrain_load * low_speed_t) * throttle.abs()).clamp(0.0, 0.95)
            } else {
                0.0
            }
        } else {
            0.0
        };

        let target_left_slip = if mobility.left_track_intact {
            (lat_scrub + turn_scrub + accel_slip)
                .max(slope_slip)
                .clamp(0.0, 1.0)
        } else {
            1.0
        };
        let target_right_slip = if mobility.right_track_intact {
            (lat_scrub + turn_scrub + accel_slip)
                .max(slope_slip)
                .clamp(0.0, 1.0)
        } else {
            1.0
        };
        let slip_alpha = (10.0 * dt_sub).clamp(0.0, 1.0);
        state.left_slip += (target_left_slip - state.left_slip) * slip_alpha;
        state.right_slip += (target_right_slip - state.right_slip) * slip_alpha;

        if slope_slip > 0.05 {
            if mobility.left_track_intact {
                v_left += throttle.signum() * state.left_slip * 3.8;
            }
            if mobility.right_track_intact {
                v_right += throttle.signum() * state.right_slip * 3.8;
            }
        }

        state.left_track_distance = wrap_track_distance(state.left_track_distance + v_left * u_per_m * dt_sub);
        state.right_track_distance = wrap_track_distance(state.right_track_distance + v_right * u_per_m * dt_sub);
    }

    // Post-constraint visual wheel offset resync against the final constrained chassis pose so
    // roadwheels and conforming track links never sink into or float above blocks.
    let final_rot = state.rotation();
    if let Some(side) = left_track {
        resync_side_wheel_offsets(
            side,
            u_per_m,
            state.pos,
            final_rot,
            world,
            &mut state.left_wheel_offsets,
        );
    }
    if let Some(side) = right_track {
        resync_side_wheel_offsets(
            side,
            u_per_m,
            state.pos,
            final_rot,
            world,
            &mut state.right_wheel_offsets,
        );
    }

    update_gear_and_rpm(state, throttle, steer, power_mult, max_fwd, max_rev);
}

fn underside_bevel_y(lz: f32, front_wheel_z: f32, rear_wheel_z: f32, half_l: f32) -> f32 {
    if lz < front_wheel_z {
        let span = (front_wheel_z - (-half_l)).max(0.25);
        let t = ((front_wheel_z - lz) / span).clamp(0.0, 1.0);
        t * 0.85
    } else if lz > rear_wheel_z {
        let span = (half_l - rear_wheel_z).max(0.25);
        let t = ((lz - rear_wheel_z) / span).clamp(0.0, 1.0);
        t * 0.80
    } else {
        0.0
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct HullConstraintOutcome {
    wall_contact: bool,
    wedged: bool,
    wall_normal_xz: Vec3,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_hull_terrain_constraints(
    state: &mut VehicleChassisState,
    hull: &HullInertia,
    half_gauge_m: f32,
    front_wheel_z: f32,
    rear_wheel_z: f32,
    travel_up_m: f32,
    dt_sub: f32,
    allow_rollover: bool,
    world: &impl VoxelSolidQuery,
) {
    let _ = resolve_hull_terrain_constraints_inner(
        state,
        hull,
        half_gauge_m,
        front_wheel_z,
        rear_wheel_z,
        travel_up_m,
        dt_sub,
        allow_rollover,
        false,
        world,
    );
}

#[allow(clippy::too_many_arguments)]
fn resolve_hull_terrain_constraints_inner(
    state: &mut VehicleChassisState,
    hull: &HullInertia,
    half_gauge_m: f32,
    front_wheel_z: f32,
    rear_wheel_z: f32,
    travel_up_m: f32,
    dt_sub: f32,
    allow_rollover: bool,
    prev_wall_contact: bool,
    world: &impl VoxelSolidQuery,
) -> HullConstraintOutcome {
    let half_w = hull.half_w;
    let half_h = hull.half_h;
    let half_l = hull.half_l;
    let max_roll_rad = if allow_rollover { 1.62_f32 } else { 0.68_f32 };
    let prev_vel_y = state.vel.y;

    // 1) Underside track + belly grid prevents either track or lower hull from sinking into steps,
    // using penetration-weighted average support lever so symmetric steps produce zero spurious roll
    // and smoothly tapering penetration across the top 0.25 m ceiling band [y + 1.00 .. y + 1.25].
    let rot = state.rotation();
    let outer_x = half_w * 0.92;
    let track_x = half_gauge_m.min(outer_x);
    let x_lanes = [-outer_x, -track_x, 0.0, track_x, outer_x];
    let z_steps: usize = 11;
    let z_span = half_l * 0.92;

    let mut max_pen_y = 0.0_f64;
    let mut sum_pen = 0.0_f64;
    let mut sum_pen_r = DVec3::ZERO;

    for &lx in &x_lanes {
        let allowed_comp = if lx.abs() < 0.1 {
            travel_up_m * 0.85
        } else {
            travel_up_m
        };
        for zi in 0..z_steps {
            let frac = (zi as f32) / ((z_steps - 1) as f32);
            let lz = -z_span + frac * (2.0 * z_span);
            let bevel_y = underside_bevel_y(lz, front_wheel_z, rear_wheel_z, half_l);
            let r_world = rot * Vec3::new(lx, bevel_y, lz);
            let p_world = state.pos + r_world.as_dvec3();
            let tread_world_y = state.pos.y + f64::from((rot * Vec3::new(lx, 0.0, lz)).y);
            let probe_y = (p_world.y + 1.25).min(tread_world_y + 1.25);
            let Some(ground_y) =
                world.surface_height_below(p_world.x, probe_y, p_world.z, 2.0)
            else {
                continue;
            };
            let min_y = ground_y - f64::from(allowed_comp);
            let raw_pen = min_y - p_world.y;
            if raw_pen > 0.0 {
                let ceiling_taper = f64::from(smoothstep_f32(
                    1.25,
                    1.00,
                    (ground_y - tread_world_y) as f32,
                ));
                let pen = raw_pen * ceiling_taper;
                if pen > 0.0 {
                    max_pen_y = max_pen_y.max(pen);
                    sum_pen += pen;
                    sum_pen_r += r_world.as_dvec3() * pen;
                }
            }
        }
    }

    // When a rollover-capable wheeled vehicle tilts heavily onto its flank, support the side-wall
    // and upper cab/launcher edge against terrain so the fallen truck rests solidly on the ground.
    if allow_rollover && state.roll_rad.abs() > 0.45 {
        let side_sign = -state.roll_rad.signum(); // +roll dips -X left side, -roll dips +X right side
        let side_x = side_sign * half_w;
        let side_y_levels = [0.35_f32, half_h, (half_h * 2.15).max(1.85)];
        for &ly in &side_y_levels {
            for zi in 0..5 {
                let frac = (zi as f32) / 4.0;
                let lz = -z_span + frac * (2.0 * z_span);
                let r_world = rot * Vec3::new(side_x, ly, lz);
                let p_world = state.pos + r_world.as_dvec3();
                let Some(ground_y) =
                    world.surface_height_below(p_world.x, p_world.y + 1.25, p_world.z, 2.0)
                else {
                    continue;
                };
                let raw_pen = ground_y - p_world.y;
                if raw_pen > 0.0 {
                    let ceiling_taper =
                        f64::from(smoothstep_f32(1.25, 1.00, (ground_y - p_world.y) as f32));
                    let pen = raw_pen * ceiling_taper;
                    if pen > 0.0 {
                        max_pen_y = max_pen_y.max(pen);
                        sum_pen += pen;
                        sum_pen_r += r_world.as_dvec3() * pen;
                    }
                }
            }
        }
    }

    if max_pen_y > 0.0 && sum_pen > 1e-9 {
        // Bound per-substep positional lift for gentle step climbs while escalating ONLY on real
        // falling velocities so static compression when wedged in a pit never triggers hard lift.
        let avg_r = (sum_pen_r / sum_pen).as_vec3();
        let v_c = state.vel.as_vec3() + state.angular_vel.cross(avg_r);
        let hard_impact = state.vel.y < -3.5 || (max_pen_y > 0.65 && state.vel.y < -1.5);
        let max_lift = if hard_impact { 0.28 } else { 0.035 };
        let lift_gain = if hard_impact { 0.65 } else { 0.35 };
        let clamped_pen = (max_pen_y * lift_gain).min(max_lift) as f32;
        let inv_m = 1.0 / hull.mass;
        let r_cross_up = avg_r.cross(Vec3::Y);
        let inv_i_r_up = rot * ((rot.inverse() * r_cross_up) * hull.inv_inertia_local);
        let inv_m_eff = inv_m + r_cross_up.dot(inv_i_r_up);
        if inv_m_eff > 1e-6 {
            let pos_share = inv_m / inv_m_eff;
            state.pos.y += f64::from(clamped_pen * pos_share);
            let mut delta_angle = inv_i_r_up * (clamped_pen / inv_m_eff);
            // Clamp angular correction to <= 0.04 rad per 0.05 s tick to eliminate pit snap-rock.
            let max_ang = (0.04_f32 * (dt_sub / 0.05).min(1.0)).max(0.01);
            let ang_len = delta_angle.length();
            if ang_len > max_ang {
                delta_angle *= max_ang / ang_len;
            }
            let q_corr = (Quat::from_scaled_axis(delta_angle) * rot).normalize();
            let (yaw_c, pitch_c, roll_c) = q_corr.to_euler(EulerRot::YXZ);
            state.yaw_rad = yaw_c;
            state.pitch_rad = pitch_c.clamp(-1.15, 1.15);
            state.roll_rad = roll_c.clamp(-max_roll_rad, max_roll_rad);

            // Damp downward velocity smoothly without letting offset pitch/roll rock pump vel.y upward.
            if v_c.y < 0.0 {
                let arrest_g = if hard_impact { 60.0 } else { 10.5 };
                let max_j = hull.mass * arrest_g * dt_sub;
                let j = (-v_c.y / inv_m_eff).min(max_j);
                state.vel.y = (state.vel.y + f64::from(j * inv_m)).min(prev_vel_y.max(0.0));
                let mut delta_w_local = rot.inverse() * (inv_i_r_up * j);
                let max_pr_dv = 2.5 * dt_sub;
                delta_w_local.x = delta_w_local.x.clamp(-max_pr_dv, max_pr_dv);
                delta_w_local.z = delta_w_local.z.clamp(-max_pr_dv, max_pr_dv);
                state.angular_vel += rot * delta_w_local;
            }
        }
    }

    // Fail-safe center belly floor recovery + anti-tunnel solid-ground recovery for high falls.
    if let Some(center_ground_y) =
        world.surface_height_below(state.pos.x, state.pos.y + 1.25, state.pos.z, 2.2)
    {
        let min_y = center_ground_y - f64::from(travel_up_m);
        let raw_pen = min_y - state.pos.y;
        if raw_pen > 0.0 {
            let hard_impact = state.vel.y < -3.5 || (raw_pen > 0.65 && state.vel.y < -1.5);
            let ceiling_taper = if hard_impact {
                1.0
            } else {
                f64::from(smoothstep_f32(
                    1.25,
                    1.00,
                    (center_ground_y - state.pos.y) as f32,
                ))
            };
            let pen = raw_pen * ceiling_taper;
            if pen > 0.0 {
                let max_lift = if hard_impact { 0.35 } else { 0.035 };
                state.pos.y += pen.min(max_lift);
                if state.vel.y < 0.0 {
                    let arrest_g = if hard_impact { 60.0 } else { 10.5 };
                    let dv_max = f64::from(arrest_g * dt_sub);
                    state.vel.y = (state.vel.y + dv_max).min(0.0);
                }
            }
        }
    } else if state.vel.y < -3.0 {
        // Strictly gated to real downward falls (`vel.y < -3.0`) so resting/wedged pit hulls
        // never get pushed upward onto pit walls while high-speed drops still recover cleanly.
        let cbx = state.pos.x.floor() as i32;
        let cby = state.pos.y.floor() as i32;
        let cbz = state.pos.z.floor() as i32;
        if world.is_solid(cbx, cby, cbz) {
            let mut top_by = cby + 1;
            while top_by < cby + 7 && world.is_solid(cbx, top_by, cbz) {
                top_by += 1;
            }
            if !world.is_solid(cbx, top_by, cbz) && !world.is_solid(cbx, top_by + 1, cbz) {
                let surface_y = world
                    .surface_height_below(state.pos.x, f64::from(top_by) + 0.5, state.pos.z, 1.5)
                    .unwrap_or(f64::from(top_by));
                state.pos.y = surface_y - f64::from(travel_up_m);
                state.vel.y = 0.0;
            }
        }
    }

    // 2) Full perimeter (front, rear, left, right every ~0.85 m) + upper-hull OBB-vs-voxel MTV separation.
    let rot = state.rotation();
    let y_mid = 1.25_f32.min(half_h * 1.6);
    let y_top = (half_h * 1.9).max(y_mid + 0.4);
    let y_levels = [y_mid, y_top];

    let side_count = ((2.0 * half_l / 0.85).ceil() as usize).clamp(4, 14);
    let end_count = ((2.0 * half_w / 0.85).ceil() as usize).clamp(3, 8);
    // Hysteresis prevents 1-tick flip-flopping between "climbable step" and "solid wall" on 2-block ledges.
    let climb_margin = if prev_wall_contact { 1.20_f64 } else { 1.28_f64 };

    let mut push_pos_x = 0.0_f64;
    let mut push_neg_x = 0.0_f64;
    let mut push_pos_z = 0.0_f64;
    let mut push_neg_z = 0.0_f64;

    let mut sample_perimeter = |local: Vec3, outward_local: Vec3| {
        let offset = rot * local;
        let wx = state.pos.x + f64::from(offset.x);
        let wy = state.pos.y + f64::from(offset.y);
        let wz = state.pos.z + f64::from(offset.z);
        let bx = wx.floor() as i32;
        let by = wy.floor() as i32;
        let bz = wz.floor() as i32;
        if !world.is_solid(bx, by, bz) {
            return;
        }
        // Allow flat ground beneath a nose-down drop AND 1-block climbable terrain steps
        // anchored to actual approach terrain support so pitching nose-up in empty air inside a
        // 2-block pit never flips a 2-block wall into a climbable column.
        let tread_y = state.pos.y + f64::from((rot * Vec3::new(local.x, 0.0, local.z)).y);
        let to_hull = Vec3::new((state.pos.x - wx) as f32, 0.0, (state.pos.z - wz) as f32)
            .normalize_or_zero();
        let approach_x = wx + f64::from(to_hull.x) * 0.75;
        let approach_z = wz + f64::from(to_hull.z) * 0.75;
        let approach_ground = world.surface_height_below(
            approach_x,
            tread_y.max(state.pos.y) + 0.6,
            approach_z,
            2.5,
        );
        let tread_clamped = match approach_ground {
            Some(ag) => tread_y.min(ag + 0.30),
            None => state.pos.y,
        };
        let step_ref_y = state.pos.y.max(tread_clamped);
        let mut col_top_by = by + 1;
        while col_top_by < by + 4 && world.is_solid(bx, col_top_by, bz) {
            col_top_by += 1;
        }
        let climbable_column = !world.is_solid(bx, col_top_by, bz)
            && f64::from(col_top_by) <= step_ref_y + climb_margin;
        let smooth_ramp = world
            .surface_height_below(wx, wy + 0.25, wz, 1.25)
            .is_some_and(|surf_y| surf_y <= wy + 0.25 && surf_y <= step_ref_y + climb_margin);
        if climbable_column || smooth_ramp {
            return;
        }

        let outward_world = rot * outward_local;
        let fallback_push = Vec3::new(-outward_world.x, 0.0, -outward_world.z).normalize_or_zero();
        if let Some((px, pz)) = voxel_horiz_mtv(world, bx, by, bz, wx, wz, fallback_push) {
            if px > 0.0 {
                push_pos_x = push_pos_x.max(px);
            } else {
                push_neg_x = push_neg_x.max(-px);
            }
            if pz > 0.0 {
                push_pos_z = push_pos_z.max(pz);
            } else {
                push_neg_z = push_neg_z.max(-pz);
            }
        }
    };

    for &ly in &y_levels {
        // Left & right sides (use diagonal corner normals at ends so yawed rear/front corners
        // never emit spurious opposing longitudinal pushes).
        for i in 0..=side_count {
            let lz = -half_l + (i as f32 / side_count as f32) * (2.0 * half_l);
            let corner_z = if i == 0 {
                -1.0
            } else if i == side_count {
                1.0
            } else {
                0.0
            };
            sample_perimeter(
                Vec3::new(-half_w, ly, lz),
                Vec3::new(-1.0, 0.0, corner_z).normalize(),
            );
            sample_perimeter(
                Vec3::new(half_w, ly, lz),
                Vec3::new(1.0, 0.0, corner_z).normalize(),
            );
        }
        // Front & rear full faces.
        for i in 0..=end_count {
            let lx = -half_w + (i as f32 / end_count as f32) * (2.0 * half_w);
            sample_perimeter(Vec3::new(lx, ly, -half_l), Vec3::NEG_Z);
            sample_perimeter(Vec3::new(lx, ly, half_l), Vec3::Z);
        }
    }

    let wedged_x = push_pos_x > 1e-4 && push_neg_x > 1e-4;
    let wedged_z = push_pos_z > 1e-4 && push_neg_z > 1e-4;
    let raw_net_x = push_pos_x - push_neg_x;
    let raw_net_z = push_pos_z - push_neg_z;
    let mut push_x = raw_net_x;
    let mut push_z = raw_net_z;
    // Attenuate opposing-wall push when tightly balanced between two walls to prevent ping-pong,
    // without stalling genuine asymmetric separation out of a ramp/ledge overlap.
    if wedged_x && raw_net_x.abs() < 0.08 {
        push_x *= 0.25;
    }
    if wedged_z && raw_net_z.abs() < 0.08 {
        push_z *= 0.25;
    }
    let raw_len = push_x.hypot(push_z);
    if raw_len > 0.18 {
        let scale = 0.18 / raw_len;
        push_x *= scale;
        push_z *= scale;
    }
    let push_len = raw_len.min(0.18);
    let wall_contact = push_len > 1e-6 || wedged_x || wedged_z;
    let mut wall_normal_xz = Vec3::ZERO;
    if push_len > 1e-6 {
        state.pos.x += push_x;
        state.pos.z += push_z;
        let nx = push_x / push_len;
        let nz = push_z / push_len;
        wall_normal_xz = Vec3::new(nx as f32, 0.0, nz as f32);
        let into = -(state.vel.x * nx + state.vel.z * nz);
        if into > 0.0 {
            state.vel.x += nx * into;
            state.vel.z += nz * into;
        }
    }
    let wedge_damp = (-14.0 * f64::from(dt_sub)).exp();
    if wedged_x && (raw_net_x.abs() < 0.015 || state.vel.x * raw_net_x <= 0.0) {
        state.vel.x *= wedge_damp;
    }
    if wedged_z && (raw_net_z.abs() < 0.015 || state.vel.z * raw_net_z <= 0.0) {
        state.vel.z *= wedge_damp;
    }
    if wall_contact {
        // 3-axis angular damping kills pitch/roll/yaw rocking against walls and inside tight pits.
        state.angular_vel *= 0.72;
    }
    // Guarantee constraint pass never pumps upward vertical CG velocity above pre-constraint max(0).
    let max_allowed_vy = prev_vel_y.max(0.0);
    if state.vel.y > max_allowed_vy {
        state.vel.y = max_allowed_vy;
    }

    HullConstraintOutcome {
        wall_contact,
        wedged: wedged_x || wedged_z,
        wall_normal_xz,
    }
}

fn voxel_horiz_mtv(
    world: &impl VoxelSolidQuery,
    bx: i32,
    by: i32,
    bz: i32,
    wx: f64,
    wz: f64,
    fallback_push: Vec3,
) -> Option<(f64, f64)> {
    const EPS: f64 = 0.002;
    let candidates = [
        (
            !world.is_solid(bx - 1, by, bz),
            -((wx - f64::from(bx)) + EPS),
            0.0,
            -1.0_f32,
            0.0_f32,
        ),
        (
            !world.is_solid(bx + 1, by, bz),
            (f64::from(bx + 1) - wx) + EPS,
            0.0,
            1.0_f32,
            0.0_f32,
        ),
        (
            !world.is_solid(bx, by, bz - 1),
            0.0,
            -((wz - f64::from(bz)) + EPS),
            0.0_f32,
            -1.0_f32,
        ),
        (
            !world.is_solid(bx, by, bz + 1),
            0.0,
            (f64::from(bz + 1) - wz) + EPS,
            0.0_f32,
            1.0_f32,
        ),
    ];

    let mut best_aligned: Option<(f64, f64, f64)> = None;
    let mut best_glancing: Option<(f64, f64, f64)> = None;
    let mut best_any: Option<(f64, f64, f64)> = None;
    let has_fallback = fallback_push.length_squared() > 1e-6;
    for (open, px, pz, nx, nz) in candidates {
        if !open {
            continue;
        }
        let depth = px.abs().max(pz.abs());
        if best_any.is_none_or(|(bd, _, _)| depth < bd) {
            best_any = Some((depth, px, pz));
        }
        if has_fallback {
            let dot = nx * fallback_push.x + nz * fallback_push.z;
            if dot > 0.35 && best_aligned.is_none_or(|(bd, _, _)| depth < bd) {
                best_aligned = Some((depth, px, pz));
            } else if dot > 0.05 && best_glancing.is_none_or(|(bd, _, _)| depth < bd) {
                best_glancing = Some((depth, px, pz));
            }
        }
    }
    if let Some((_, px, pz)) = best_aligned {
        return Some((px, pz));
    }
    if let Some((_, px, pz)) = best_glancing {
        return Some((px, pz));
    }
    if !has_fallback && let Some((_, px, pz)) = best_any {
        return Some((px, pz));
    }
    if best_any.is_none() && has_fallback {
        return Some((
            f64::from(fallback_push.x) * 0.15,
            f64::from(fallback_push.z) * 0.15,
        ));
    }
    None
}

pub(crate) fn update_gear_and_rpm(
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

    let prev_gear = state.gear;
    let new_gear = if throttle < -0.05 && v_fwd < 0.5 {
        let ratio = (v_fwd.abs() / max_rev.max(0.5)).clamp(0.0, 1.0);
        match prev_gear {
            -2 if ratio >= 0.38 => -2,
            -1 if ratio > 0.50 => -2,
            _ if ratio > 0.50 => -2,
            _ => -1,
        }
    } else if throttle > 0.05 {
        let ratio = (v_fwd.max(0.0) / max_fwd.max(0.5)).clamp(0.0, 1.0);
        const UPSHIFT: [f32; 5] = [0.16, 0.32, 0.50, 0.68, 0.85];
        const DOWNSHIFT: [f32; 5] = [0.11, 0.25, 0.42, 0.59, 0.76];
        let mut g = prev_gear.clamp(1, 6);
        while g < 6 && ratio > UPSHIFT[(g - 1) as usize] {
            g += 1;
        }
        while g > 1 && ratio < DOWNSHIFT[(g - 2) as usize] {
            g -= 1;
        }
        g
    } else if v_fwd < -0.25 {
        let ratio = (v_fwd.abs() / max_rev.max(0.5)).clamp(0.0, 1.0);
        if ratio > 0.50 { -2 } else { -1 }
    } else if v_fwd.abs() < 0.25 && steer.abs() < 0.05 {
        0
    } else if steer.abs() > 0.05 && v_fwd.abs() < 0.3 {
        1
    } else {
        let ratio = (v_fwd.abs() / max_fwd.max(0.5)).clamp(0.0, 1.0);
        const UPSHIFT: [f32; 5] = [0.16, 0.32, 0.50, 0.68, 0.85];
        const DOWNSHIFT: [f32; 5] = [0.11, 0.25, 0.42, 0.59, 0.76];
        let mut g = prev_gear.clamp(1, 6);
        while g < 6 && ratio > UPSHIFT[(g - 1) as usize] {
            g += 1;
        }
        while g > 1 && ratio < DOWNSHIFT[(g - 2) as usize] {
            g -= 1;
        }
        g
    };

    if prev_gear != 0
        && new_gear != 0
        && prev_gear.signum() == new_gear.signum()
        && new_gear != prev_gear
    {
        state.shift_timer_s = SHIFT_DURATION_S;
    }
    state.gear = new_gear;

    if new_gear == 0 {
        state.rpm = 750.0 + state.turbine_spool * 250.0;
    } else if new_gear < 0 {
        let ratio = (v_fwd.abs() / max_rev.max(0.5)).clamp(0.0, 1.0);
        state.rpm = (900.0 + ratio * 1700.0 + state.turbine_spool * 350.0).clamp(750.0, 3000.0);
    } else if steer.abs() > 0.05 && v_fwd.abs() < 0.3 {
        state.rpm =
            (1150.0 + steer.abs() * 1050.0 + state.turbine_spool * 200.0).clamp(750.0, 3000.0);
    } else {
        let ratio = (v_fwd.abs() / max_fwd.max(0.5)).clamp(0.0, 1.0);
        let gear_idx = f32::from(new_gear - 1);
        let band_start = gear_idx / 6.0;
        let band_pos = ((ratio - band_start) * 6.0).clamp(0.0, 1.2);
        state.rpm = (950.0 + band_pos * 1350.0 + state.turbine_spool * 500.0 + ratio * 250.0)
            .clamp(750.0, 3000.0);
    }
}

fn side_wheel_count(
    track: Option<&TrackSideDef>,
    wheeled: Option<&WheeledChassisDef>,
    side: WheelSide,
) -> usize {
    if let Some(t) = track {
        return t.roadwheel_centers.len();
    }
    wheeled.map_or(0, |w| w.wheels.iter().filter(|wh| wh.side == side).count())
}

fn compute_track_half_gauge(
    left: Option<&TrackSideDef>,
    right: Option<&TrackSideDef>,
    u_per_m: f32,
) -> f32 {
    let side_x = |s: Option<&TrackSideDef>| {
        s.and_then(|t| {
            let x = t
                .roadwheel_centers
                .first()
                .map(|c| c[0].abs())
                .unwrap_or_else(|| t.idler_center[0].abs());
            (x.is_finite() && x > 1.0).then_some(x)
        })
    };
    let avg_u = match (side_x(left), side_x(right)) {
        (Some(lx), Some(rx)) => (lx + rx) * 0.5,
        (Some(x), None) | (None, Some(x)) => x,
        (None, None) => return 1.35,
    };
    if avg_u.is_finite() && avg_u > 1.0 {
        avg_u / u_per_m
    } else {
        1.35
    }
}

fn compute_wheel_z_span(side: Option<&TrackSideDef>, u_per_m: f32, half_l: f32) -> (f32, f32) {
    let Some(side) = side else {
        return (-half_l * 0.65, half_l * 0.65);
    };
    let mut min_z = f32::INFINITY;
    let mut max_z = f32::NEG_INFINITY;
    for c in &side.roadwheel_centers {
        let z = c[2] / u_per_m;
        if z.is_finite() {
            min_z = min_z.min(z);
            max_z = max_z.max(z);
        }
    }
    if min_z.is_finite() && max_z.is_finite() && min_z < max_z {
        (min_z, max_z)
    } else {
        (-half_l * 0.65, half_l * 0.65)
    }
}

fn safe_units_per_meter(spec: &VehicleSpec) -> f32 {
    if spec.units_per_meter.is_finite() && spec.units_per_meter > 0.0 {
        spec.units_per_meter
    } else {
        16.0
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
    state.roll_rad =
        finite_or(state.roll_rad, 0.0).clamp(-std::f32::consts::PI, std::f32::consts::PI);
    state.left_track_distance = wrap_track_distance(finite_or(state.left_track_distance, 0.0));
    state.right_track_distance = wrap_track_distance(finite_or(state.right_track_distance, 0.0));
    state.left_slip = finite_or(state.left_slip, 0.0).clamp(0.0, 1.0);
    state.right_slip = finite_or(state.right_slip, 0.0).clamp(0.0, 1.0);
    state.rpm = finite_or(state.rpm, 750.0).clamp(0.0, 4000.0);
    state.turbine_spool = finite_or(state.turbine_spool, 0.0).clamp(0.0, 1.0);
    state.shift_timer_s = finite_or(state.shift_timer_s, 0.0).clamp(0.0, 1.0);
    state.steer_angle_rad = finite_or(state.steer_angle_rad, 0.0).clamp(-1.2, 1.2);
    state.left_wheel_offsets.resize(
        side_wheel_count(
            spec.tracks_left.as_ref(),
            spec.wheeled.as_ref(),
            WheelSide::Left,
        ),
        0.0,
    );
    state.right_wheel_offsets.resize(
        side_wheel_count(
            spec.tracks_right.as_ref(),
            spec.wheeled.as_ref(),
            WheelSide::Right,
        ),
        0.0,
    );
    for off in &mut state.left_wheel_offsets {
        *off = finite_or(*off, 0.0);
    }
    for off in &mut state.right_wheel_offsets {
        *off = finite_or(*off, 0.0);
    }
}

/// Keeps accumulated track/wheel travel in a high-precision f32 band over multi-hour sessions.
pub(crate) fn wrap_track_distance(dist: f32) -> f32 {
    const WRAP_LIMIT_U: f32 = 500_000.0;
    if !dist.is_finite() {
        0.0
    } else if dist.abs() > WRAP_LIMIT_U {
        dist.rem_euclid(WRAP_LIMIT_U)
    } else {
        dist
    }
}

/// Computes statically pitch-balanced per-roadwheel preloads for one track side so asymmetric
/// layouts (e.g. T-55AM forward gap, Leopard 2A7V) sit level on flat ground instead of tilting.
fn compute_tracked_side_preloads(
    side: Option<&TrackSideDef>,
    side_weight_kn: f32,
    u_per_m: f32,
) -> [f32; 16] {
    let mut out = [0.0_f32; 16];
    let Some(side) = side else {
        return out;
    };
    let n = side.roadwheel_centers.len().min(16);
    if n == 0 {
        return out;
    }
    let avg = side_weight_kn / (n as f32);
    let mut zs = [0.0_f32; 16];
    let mut z_sum = 0.0_f32;
    for (i, c) in side.roadwheel_centers.iter().take(n).enumerate() {
        let z = finite_or(c[2] / u_per_m, 0.0);
        zs[i] = z;
        z_sum += z;
    }
    let z_mean = z_sum / (n as f32);
    let mut s_zz = 0.0_f32;
    for &z in &zs[..n] {
        let dz = z - z_mean;
        s_zz += dz * dz;
    }
    if s_zz <= 1e-4 {
        for p in &mut out[..n] {
            *p = avg;
        }
        return out;
    }
    let mut sum = 0.0_f32;
    for i in 0..n {
        let factor = 1.0 - (z_mean * (zs[i] - z_mean)) / (s_zz / n as f32);
        let p = (avg * factor).clamp(avg * 0.35, avg * 2.0);
        out[i] = p;
        sum += p;
    }
    if sum > 1e-4 {
        let scale = side_weight_kn / sum;
        for p in &mut out[..n] {
            *p *= scale;
        }
    }
    out
}

pub(crate) fn finite_or(val: f32, fallback: f32) -> f32 {
    if val.is_finite() { val } else { fallback }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector0_data::vehicle::parse_vehicle_spec;

    struct FlatGround(f64);

    impl VoxelSolidQuery for FlatGround {
        fn surface_height_below(
            &self,
            _x: f64,
            y_start: f64,
            _z: f64,
            max_drop: f64,
        ) -> Option<f64> {
            (self.0 <= y_start && self.0 >= y_start - max_drop).then_some(self.0)
        }

        fn is_solid(&self, _bx: i32, by: i32, _bz: i32) -> bool {
            f64::from(by + 1) <= self.0
        }
    }

    #[test]
    fn wheeled_and_trackless_specs_step_without_panicking() {
        let himars_json =
            include_str!("../../../assets/vehicles/m142_himars/m142_himars.sector0.json");
        let spec = parse_vehicle_spec(himars_json).expect("valid himars spec");
        assert!(spec.tracks_left.is_none() && spec.tracks_right.is_none());

        let ground = FlatGround(64.0);
        let mut state = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, 0.0), 0.0);
        assert_eq!(state.left_wheel_offsets.len(), 3);
        assert_eq!(state.right_wheel_offsets.len(), 3);
        for _ in 0..20 {
            step_chassis(
                &mut state,
                &DriveInput::default(),
                &spec,
                &ground,
                0.05,
                4,
                MobilityModifiers::default(),
            );
        }
        assert!(state.pos.is_finite() && (state.pos.y - 64.0).abs() < 0.35);
        assert!(state.left_wheel_offsets.iter().all(|v| v.is_finite()));

        // Degenerate spec with neither tracks nor wheeled running gear must not panic.
        let mut bare = spec;
        bare.wheeled = None;
        let mut bare_state = VehicleChassisState::new(&bare, DVec3::new(0.0, 64.0, 0.0), 0.0);
        step_chassis(
            &mut bare_state,
            &DriveInput::default(),
            &bare,
            &ground,
            0.05,
            2,
            MobilityModifiers::default(),
        );
        assert!(bare_state.pos.is_finite());
        assert!(bare_state.left_wheel_offsets.is_empty());
        assert!(bare_state.right_wheel_offsets.is_empty());
    }
}
