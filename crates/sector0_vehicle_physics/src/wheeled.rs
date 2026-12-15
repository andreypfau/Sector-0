use glam::{EulerRot, Quat, Vec3};
use sector0_data::vehicle::{EngineKind, VehicleSpec, WheelSide, WheeledChassisDef};

use crate::chassis::{
    CG_HEIGHT_M, DriveInput, HullInertia, MobilityModifiers, VehicleChassisState, finite_or,
    resolve_hull_terrain_constraints, update_gear_and_rpm, wrap_track_distance,
};
use crate::suspension::{
    SingleWheelParams, SurfaceGripClass, VoxelSolidQuery, smoothstep_f32, solve_single_wheel,
};

const BLOWN_TIRE_SAG_U: f32 = 2.2;
const BLOWN_TIRE_ROLL_DRAG: f32 = 0.045;
const STANDSTILL_SPEED_EPS_MPS: f32 = 0.05;

/// Runtime wheeled/deployment physics modifiers passed into [`crate::step_chassis_with_modifiers`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WheeledRuntimeModifiers {
    /// Bitmask of intact wheels where bit `i` corresponds to `spec.wheeled.wheels[i]`.
    pub intact_wheel_mask: u8,
    /// Additional steering pull (radians; `+` pulls right, `-` pulls left) from damaged tires.
    /// When `0.0`, asymmetric pull is derived automatically from `intact_wheel_mask`.
    pub steer_pull_rad: f32,
    /// Multiplier applied to pitch/roll (and wheeled suspension) damping (`2.5` when deployed).
    pub deploy_damping_mult: f32,
    /// Locks throttle/steer to zero and forces parking brake (`true` during deploy phases).
    pub movement_locked: bool,
}

impl Default for WheeledRuntimeModifiers {
    fn default() -> Self {
        Self {
            intact_wheel_mask: 0xFF,
            steer_pull_rad: 0.0,
            deploy_damping_mult: 1.0,
            movement_locked: false,
        }
    }
}

/// Computes asymmetric steering pull (radians; `+` right, `-` left) from blown tires in `intact_wheel_mask`.
pub fn compute_blown_tire_steer_pull_rad(
    wheeled: &WheeledChassisDef,
    intact_wheel_mask: u8,
) -> f32 {
    let mut pull_deg = 0.0_f32;
    for (i, wheel) in wheeled.wheels.iter().enumerate() {
        if !is_wheel_intact(intact_wheel_mask, i) {
            let side_sign = match wheel.side {
                WheelSide::Left => -1.0_f32,
                WheelSide::Right => 1.0_f32,
            };
            let mag_deg = if wheel.axle_index == 0 || wheel.steerable {
                4.5
            } else {
                2.0
            };
            pull_deg += side_sign * mag_deg;
        }
    }
    pull_deg.to_radians()
}

fn is_wheel_intact(mask: u8, idx: usize) -> bool {
    idx >= 8 || ((mask & (1u8 << idx)) != 0)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn step_wheeled_chassis(
    state: &mut VehicleChassisState,
    input: &DriveInput,
    spec: &VehicleSpec,
    world: &impl VoxelSolidQuery,
    dt: f32,
    substeps: u8,
    mobility: MobilityModifiers,
    modifiers: WheeledRuntimeModifiers,
    u_per_m: f32,
    hull: &HullInertia,
) {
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

    let min_substeps = ((dt / 0.02).ceil() as u32).clamp(1, 32) as u8;
    let n_sub = substeps.max(min_substeps);
    let dt_sub = dt / f32::from(n_sub);

    let Some(wheeled) = spec.wheeled.as_ref().filter(|w| !w.wheels.is_empty()) else {
        state.left_wheel_offsets.clear();
        state.right_wheel_offsets.clear();
        step_bare_hull(state, hull, dt_sub, n_sub, deploy_damping_mult, world);
        update_gear_and_rpm(state, 0.0, 0.0, 0.0, 1.0, 1.0);
        return;
    };

    let mut left_indices = [0usize; 16];
    let mut left_len = 0usize;
    let mut right_indices = [0usize; 16];
    let mut right_len = 0usize;
    for (i, w) in wheeled.wheels.iter().take(16).enumerate() {
        match w.side {
            WheelSide::Left if left_len < 16 => {
                left_indices[left_len] = i;
                left_len += 1;
            }
            WheelSide::Right if right_len < 16 => {
                right_indices[right_len] = i;
                right_len += 1;
            }
            _ => {}
        }
    }
    let sort_by_axle = |a: &usize, b: &usize| match (wheeled.wheels.get(*a), wheeled.wheels.get(*b))
    {
        (Some(wa), Some(wb)) => wa
            .axle_index
            .cmp(&wb.axle_index)
            .then_with(|| wa.center[2].total_cmp(&wb.center[2])),
        _ => a.cmp(b),
    };
    left_indices[..left_len].sort_by(sort_by_axle);
    right_indices[..right_len].sort_by(sort_by_axle);

    state.left_wheel_offsets.resize(left_len, 0.0);
    state.right_wheel_offsets.resize(right_len, 0.0);

    // Map each wheel index to its packed (side, slot) on the stack with zero heap allocations.
    let mut wheel_slots: [(WheelSide, usize); 16] = [(WheelSide::Left, 0); 16];
    for (slot, &idx) in left_indices[..left_len].iter().enumerate() {
        wheel_slots[idx] = (WheelSide::Left, slot);
    }
    for (slot, &idx) in right_indices[..right_len].iter().enumerate() {
        wheel_slots[idx] = (WheelSide::Right, slot);
    }

    let total_wheels = wheeled.wheels.len();
    let mut intact_count = 0usize;
    let mut front_total = 0usize;
    let mut front_intact = 0usize;
    let mut driven_total = 0usize;
    for (i, w) in wheeled.wheels.iter().enumerate() {
        let intact = is_wheel_intact(modifiers.intact_wheel_mask, i);
        if intact {
            intact_count += 1;
        }
        if w.axle_index == 0 || w.steerable {
            front_total += 1;
            if intact {
                front_intact += 1;
            }
        }
        if w.driven {
            driven_total += 1;
        }
    }
    let blown_count = total_wheels.saturating_sub(intact_count);
    let both_front_blown = front_total > 0 && front_intact == 0;
    let can_drive =
        intact_count >= usize::from(wheeled.min_intact_wheels_to_drive) && !both_front_blown;
    let (tire_speed_mult, tire_power_mult) = if !can_drive {
        (0.0_f32, 0.0_f32)
    } else {
        match blown_count {
            0 => (1.0, 1.0),
            1 => (0.85, 0.85),
            2 => (0.65, 0.65),
            _ => (0.50, 0.50),
        }
    };
    // Each blown tire carries 1/N of static load and adds +0.045 rolling resistance at its patch.
    let blown_roll_drag = (BLOWN_TIRE_ROLL_DRAG * blown_count as f32) / (total_wheels as f32);
    let raw_pull = finite_or(modifiers.steer_pull_rad, 0.0);
    let effective_pull_rad = if raw_pull.abs() > 1e-6 {
        raw_pull
    } else {
        compute_blown_tire_steer_pull_rad(wheeled, modifiers.intact_wheel_mask)
    }
    .clamp(-0.6, 0.6);

    let (wheelbase_m, half_gauge_m, front_wheel_z, rear_wheel_z, travel_up_m) =
        compute_wheeled_geometry(wheeled, u_per_m, hull.half_l);

    let mass = hull.mass;
    let power_mult = finite_or(mobility.engine_power_mult, 1.0).clamp(0.0, 1.0);
    let speed_mult = finite_or(mobility.max_speed_mult, 1.0).clamp(0.0, 1.0);
    let power_kw = finite_or(spec.mobility.engine_power_hp, 240.0).max(0.0) * 0.7457 * power_mult;
    let max_fwd_nom = finite_or(spec.mobility.max_forward_speed_mps, 20.0).max(0.5) * speed_mult;
    let max_rev_nom = finite_or(spec.mobility.max_reverse_speed_mps, 4.0).max(0.5) * speed_mult;
    let max_fwd_eff = max_fwd_nom * tire_speed_mult;
    let max_rev_eff = max_rev_nom * tire_speed_mult;
    let max_steer_0 = finite_or(wheeled.max_steer_deg, 32.0)
        .clamp(1.0, 60.0)
        .to_radians();
    let steer_rate = finite_or(wheeled.steer_rate_deg_per_sec, 55.0)
        .clamp(1.0, 360.0)
        .to_radians();
    let wheel_preloads_kn = compute_wheel_static_preloads(wheeled, mass, u_per_m);
    let susp_k = finite_or(spec.mobility.suspension_stiffness, 120.0).max(0.0);
    let raw_susp_c =
        finite_or(spec.mobility.suspension_damping, 24.0).max(0.0) * deploy_damping_mult.min(2.5);
    // Cap per-wheel damping for explicit-Euler roll stability even when deployed (`deploy_damping_mult = 2.5`).
    let mut sum_x2_all = 0.0_f32;
    for w in wheeled.wheels.iter().take(16) {
        let lx = -w.center[0] / u_per_m;
        if lx.is_finite() {
            sum_x2_all += lx * lx;
        }
    }
    let susp_c = if hull.inertia_local.z.is_finite()
        && hull.inertia_local.z > 0.0
        && dt_sub > 1e-6
        && sum_x2_all > 1e-4
    {
        let max_c = (0.45 * hull.inertia_local.z) / (1.65 * sum_x2_all * dt_sub);
        raw_susp_c.min(max_c)
    } else {
        raw_susp_c
    };
    let is_diesel = spec.mobility.engine_kind == EngineKind::Diesel;
    let effective_brake = brake || !can_drive;

    for _ in 0..n_sub {
        let spool_target = if power_mult > 0.01 && can_drive && !effective_brake {
            throttle.abs()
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
        let vel_vec = state.vel.as_vec3();

        let mut force_world = Vec3::new(0.0, -mass * 9.81, 0.0);
        let mut torque_world = Vec3::ZERO;
        let mut grounded_total = 0usize;
        let mut left_grounded = 0usize;
        let mut right_grounded = 0usize;
        let mut sum_mu_long = 0.0_f32;
        let mut sum_mu_lat = 0.0_f32;
        let mut sum_c_roll = 0.0_f32;
        let mut driven_traction_sum = 0.0_f32;

        for (i, w) in wheeled.wheels.iter().enumerate() {
            let (side, slot) = wheel_slots.get(i).copied().unwrap_or((w.side, 0));
            let prev_u = match side {
                WheelSide::Left => state.left_wheel_offsets.get(slot).copied().unwrap_or(0.0),
                WheelSide::Right => state.right_wheel_offsets.get(slot).copied().unwrap_or(0.0),
            };
            let intact = is_wheel_intact(modifiers.intact_wheel_mask, i);
            let raw_radius_u = finite_or(w.radius_u, 8.0).max(0.5);
            let deflation_u = if intact {
                0.0
            } else {
                BLOWN_TIRE_SAG_U.min(raw_radius_u * 0.35)
            };
            let wheel_radius_m = ((raw_radius_u - deflation_u) / u_per_m).clamp(0.05, 0.85);
            let lateral_sample_dx =
                (finite_or(w.width_u, 0.0).max(0.0) * 0.5 / u_per_m).min(0.5) * 0.4;
            // Bedrock `.geo.json` mirrors X (left at +X, right at -X); negate to world space.
            let local_x = -w.center[0] / u_per_m;
            let local_z = w.center[2] / u_per_m;
            let preload_kn = wheel_preloads_kn
                .get(i)
                .copied()
                .unwrap_or((mass * 9.81) / (total_wheels as f32));

            let res = solve_single_wheel(
                &SingleWheelParams {
                    local_x,
                    local_y_rest: deflation_u / u_per_m,
                    local_z,
                    wheel_radius_m,
                    lateral_sample_dx,
                    travel_up_u: finite_or(w.suspension_travel_up, 4.0).max(0.0),
                    travel_down_u: finite_or(w.suspension_travel_down, 3.0).max(0.0),
                    u_per_m,
                    stiffness_kn_m: susp_k,
                    damping_kn_s_m: susp_c,
                    preload_kn,
                    dt_sub,
                },
                prev_u,
                state.pos,
                rot,
                vel_vec,
                state.angular_vel,
                world,
            );
            match side {
                WheelSide::Left => {
                    if let Some(out) = state.left_wheel_offsets.get_mut(slot) {
                        *out = res.offset_u;
                    }
                }
                WheelSide::Right => {
                    if let Some(out) = state.right_wheel_offsets.get_mut(slot) {
                        *out = res.offset_u;
                    }
                }
            }

            if res.grounded {
                grounded_total += 1;
                match side {
                    WheelSide::Left => left_grounded += 1,
                    WheelSide::Right => right_grounded += 1,
                }
                force_world += res.force_world_kn;
                torque_world += res.torque_world_kn_m;

                let bx = res.contact_ground_xz[0].floor() as i32;
                let by = (res.ground_y - 1e-3).floor() as i32;
                let bz = res.contact_ground_xz[1].floor() as i32;
                let (mu_l, mu_lat, c_r) = world.surface_grip(bx, by, bz).grip_params();
                sum_mu_long += mu_l;
                sum_mu_lat += mu_lat;
                sum_c_roll += c_r;

                if w.driven {
                    driven_traction_sum += if intact { 1.0 } else { 0.25 };
                }
            }
        }

        let (avg_mu_long, avg_mu_lat, avg_c_roll) = if grounded_total > 0 {
            let inv = 1.0 / (grounded_total as f32);
            (sum_mu_long * inv, sum_mu_lat * inv, sum_c_roll * inv)
        } else {
            SurfaceGripClass::Dirt.grip_params()
        };

        let grounded_frac = (grounded_total as f32 / total_wheels as f32).clamp(0.0, 1.0);
        let both_sides_grounded = left_grounded >= 1 && right_grounded >= 1;
        let roll_abs = state.roll_rad.abs();
        let roll_grip_penalty = if both_sides_grounded {
            (1.0 - (roll_abs - 0.55).max(0.0) / 0.40).clamp(0.35, 1.0)
        } else {
            (1.0 - (roll_abs - 0.18).max(0.0) / 0.30).clamp(0.05, 1.0)
        };
        let base_traction_grip = if grounded_total == 0 {
            0.0
        } else if both_sides_grounded {
            (grounded_total as f32 / 3.0).clamp(0.75, 1.0)
        } else if grounded_total >= 2 {
            0.35 * roll_grip_penalty
        } else {
            0.25 * roll_grip_penalty
        };
        let traction_grip = base_traction_grip
            * if both_sides_grounded {
                roll_grip_penalty
            } else {
                1.0
            };
        let driven_traction_frac = if driven_total > 0 {
            (driven_traction_sum / driven_total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let is_tipped = roll_abs > 1.05;
        let v_fwd = vel_vec.dot(fwd);
        let right_horiz = Vec3::new(right.x, 0.0, right.z).normalize_or_zero();
        let v_lat = vel_vec.dot(right_horiz);

        // Ackermann steering angle with high-speed falloff; updates even at standstill so front wheels turn visibly.
        let speed_ratio = (v_fwd.abs() / max_fwd_nom.max(0.5)).clamp(0.0, 1.0);
        let max_steer_v = max_steer_0 * (1.0 - 0.58 * speed_ratio);
        let target_steer = if is_tipped { 0.0 } else { steer * max_steer_v };
        let max_steer_step = steer_rate * dt_sub;
        let steer_delta =
            (target_steer - state.steer_angle_rad).clamp(-max_steer_step, max_steer_step);
        state.steer_angle_rad =
            (state.steer_angle_rad + steer_delta).clamp(-max_steer_0, max_steer_0);

        let mut f_long_kn = 0.0_f32;
        if grounded_total > 0 && !is_tipped {
            if effective_brake {
                let brake_decel = if !can_drive || modifiers.movement_locked {
                    10.0
                } else {
                    8.0 * avg_mu_long.max(0.5)
                };
                let stop_force = (v_fwd.abs() * mass / dt_sub).min(mass * brake_decel);
                f_long_kn -= v_fwd.signum() * stop_force * traction_grip;
            } else if throttle.abs() > 0.01
                && can_drive
                && power_mult > 0.0
                && speed_mult > 0.0
                && driven_traction_frac > 0.0
            {
                let max_spd = if throttle >= 0.0 {
                    max_fwd_eff
                } else {
                    max_rev_eff
                }
                .max(0.1);
                if throttle * v_fwd < -0.4 {
                    f_long_kn += throttle * mass * 7.2 * avg_mu_long * traction_grip;
                } else {
                    let ratio = (v_fwd.abs() / max_spd).clamp(0.0, 1.15);
                    let governor = ((1.0 - ratio) / 0.18).clamp(0.0, 1.0);
                    let spool_mult = if is_diesel {
                        0.94 + 0.06 * state.turbine_spool
                    } else {
                        0.72 + 0.28 * state.turbine_spool
                    };
                    let shift_mult = if state.shift_timer_s > 0.0 { 0.35 } else { 1.0 };
                    let wheel_power_kw = power_kw * tire_power_mult * 0.85;
                    let raw_drive_kn = (wheel_power_kw / v_fwd.abs().max(3.2))
                        .min(avg_mu_long * mass * 9.81 * 0.55);
                    f_long_kn += throttle
                        * raw_drive_kn
                        * governor
                        * spool_mult
                        * shift_mult
                        * driven_traction_frac
                        * traction_grip;
                }
            } else if v_fwd.abs() < 0.35 && throttle.abs() < 0.01 {
                let hold_force = (v_fwd.abs() * mass / dt_sub).min(mass * 4.5);
                f_long_kn -= v_fwd.signum() * hold_force * traction_grip;
            }

            // Physical tangential gravity along slopes (matching tracked chassis).
            if fwd.y.abs() > 0.02
                && !effective_brake
                && !(v_fwd.abs() < 0.25 && throttle.abs() < 0.01)
            {
                f_long_kn -= mass * 9.81 * fwd.y * 0.45 * grounded_frac;
            }

            // Surface-dependent rolling resistance + blown-tire drag + aerodynamic drag.
            if v_fwd.abs() > 1e-4 {
                let c_roll_total = avg_c_roll + blown_roll_drag;
                let f_roll_mag =
                    mass * 9.81 * c_roll_total * (1.0 + 0.02 * v_fwd.abs()) * traction_grip;
                let f_aero_mag = 0.0035 * v_fwd * v_fwd;
                let drag_mag = (f_roll_mag + f_aero_mag).min(v_fwd.abs() * mass / dt_sub);
                f_long_kn -= v_fwd.signum() * drag_mag;
            }
        }

        // Progressive lateral tire grip: crisp tracking at low slip, real rear-skid slide at high slip.
        let mu_lat_eff = if v_lat.abs() > 1.8 {
            avg_mu_lat * (0.72 + 0.28 * (1.8 / v_lat.abs()).min(1.0))
        } else {
            avg_mu_lat
        };
        let brake_skid_drop = if effective_brake && steer.abs() > 0.35 && v_fwd.abs() > 7.0 {
            0.78
        } else {
            1.0
        };
        // Lateral grip keeps full normal weight transfer onto the outer wheels while rolling on one side
        // (until tipped onto the hull flank), whereas engine drive traction stays attenuated.
        let lat_tire_grip = if grounded_total == 0 || is_tipped {
            0.0
        } else if both_sides_grounded {
            (grounded_total as f32 / 3.0).clamp(0.75, 1.0)
        } else {
            (grounded_total as f32 / 3.0).clamp(0.75, 1.0) * state.roll_rad.cos().clamp(0.35, 1.0)
        };
        let f_lat_kn = if grounded_total > 0 && !is_tipped {
            let max_lat_cap = mass * 9.81 * mu_lat_eff * brake_skid_drop * lat_tire_grip;
            let raw_lat = if v_lat.abs() < 0.35 {
                v_lat.abs() * mass / dt_sub
            } else {
                v_lat.abs() * mass * 5.2
            };
            -v_lat.signum() * raw_lat.min(max_lat_cap)
        } else {
            0.0
        };

        // Smoothly flatten vertical drive component only when driving downhill (forward nose-down
        // or reverse tail-down), preserving full braking and uphill reverse climbing.
        let drive_flatten = if throttle.abs() > 0.01 && f_long_kn * throttle >= 0.0 {
            let drive_dir_y = throttle.signum() * fwd.y;
            let throttle_w = ((throttle.abs() - 0.01) / 0.04).clamp(0.0, 1.0);
            smoothstep_f32(0.0, -0.25, drive_dir_y) * throttle_w
        } else {
            0.0
        };
        let traction_fwd = if drive_flatten > 0.0 {
            Vec3::new(fwd.x, fwd.y * (1.0 - 0.75 * drive_flatten), fwd.z).normalize_or_zero()
        } else {
            fwd
        };
        let f_traction_world = traction_fwd * f_long_kn + right_horiz * f_lat_kn;
        force_world += f_traction_world;

        // Hydrodynamic water drag when wading/submerged in water.
        if let Some(water_y) = world.water_surface_y(state.pos.x, state.pos.y + 1.4, state.pos.z) {
            let depth = (water_y - state.pos.y) as f32;
            if depth > 0.15 {
                let sub = ((depth - 0.15) / 1.4).clamp(0.0, 1.0);
                let spd = vel_vec.length();
                if spd > 0.05 {
                    let drag = (mass * (0.75 + 0.22 * spd) * sub).min(spd * mass / dt_sub);
                    force_world -= (vel_vec / spd) * drag;
                }
            }
        }

        // Tipped-over side-hull sliding friction so a rolled truck skids smoothly to a halt on its side.
        if is_tipped {
            let horiz_vel = Vec3::new(vel_vec.x, 0.0, vel_vec.z);
            let h_spd = horiz_vel.length();
            if h_spd > 1e-4 {
                let stop_mag = (h_spd * mass / dt_sub).min(mass * 9.81 * 0.58);
                force_world -= (horiz_vel / h_spd) * stop_mag;
            }
        }

        if grounded_total > 0 && !is_tipped {
            let lever_scale = if modifiers.movement_locked {
                1.0 / deploy_damping_mult.max(1.0)
            } else {
                1.0
            };
            // Real MLRS roll physics: stable on normal turns (|v_lat| <= 2.0 m/s), while a deep
            // sideways skid / Scandinavian flick trips the tall launcher over its outer tires even on grass/dirt.
            let f_long_world = traction_fwd * f_long_kn;
            let f_lat_world = right_horiz * f_lat_kn;
            let trip_extra = ((v_lat.abs() - 2.0) / 2.2).clamp(0.0, 1.0);
            let f_trip_world = if trip_extra > 0.0 {
                -right_horiz * (v_lat.signum() * mass * 9.81 * lat_tire_grip * 0.62 * trip_extra)
            } else {
                Vec3::ZERO
            };
            torque_world += (-up * (CG_HEIGHT_M * lever_scale)).cross(f_long_world)
                + (-up * (1.10 * lever_scale)).cross(f_lat_world)
                + (-up * (1.55 * lever_scale)).cross(f_trip_world);
        }

        // Ackermann yaw response — strictly NO neutral steer at |v_fwd| < 0.05 m/s; allows rear-axle
        // oversteer / drift breakaway when pushed hard above lateral grip at high speed or under braking.
        let current_yaw_rate = state.angular_vel.dot(up);
        let at_standstill = v_fwd.abs() < STANDSTILL_SPEED_EPS_MPS;
        let target_yaw_rate =
            if grounded_total > 0 && !modifiers.movement_locked && !at_standstill && !is_tipped {
                let eff_steer = (state.steer_angle_rad + effective_pull_rad)
                    .clamp(-max_steer_0 * 1.25, max_steer_0 * 1.25);
                let lat_grip_scale = (avg_mu_lat / 0.75).clamp(0.45, 1.0);
                let raw_omega = -(v_fwd / wheelbase_m) * eff_steer.tan() * lat_grip_scale;
                let base_lat_omega = (avg_mu_lat * 9.81) / v_fwd.abs().max(0.5);
                let oversteer_mult = if effective_brake && steer.abs() > 0.35 && v_fwd.abs() > 7.0 {
                    1.45
                } else if (v_fwd * raw_omega).abs() > avg_mu_lat * 9.81 * 1.05 && v_fwd.abs() > 11.0
                {
                    1.28
                } else {
                    1.0
                };
                let max_lat_omega = base_lat_omega * oversteer_mult;
                raw_omega.clamp(-max_lat_omega, max_lat_omega)
            } else {
                0.0
            };

        let yaw_gain = if grounded_total > 0 && !is_tipped {
            let gain_mult = if at_standstill { 12.0 } else { 6.5 };
            hull.inertia_local.y * gain_mult * grounded_frac
        } else if is_tipped {
            hull.inertia_local.y * 2.5
        } else {
            0.0
        };
        torque_world += up * ((target_yaw_rate - current_yaw_rate) * yaw_gain);

        // Passive pitch/roll damping + realistic sway-bar stability below tipping angle (~32 deg)
        // transitioning to real overturning gravity moment past the CG balance point (~35 deg).
        let ang_local = rot.inverse() * state.angular_vel;
        let mut roll_stability_torque = 0.0_f32;
        if grounded_total > 0 && !is_tipped && roll_abs <= 0.56 {
            if !both_sides_grounded && roll_abs > 0.14 {
                let excess_roll = roll_abs - 0.14;
                let sway_k = hull.inertia_local.z * 2.4;
                roll_stability_torque = -state.roll_rad.signum() * excess_roll * sway_k;
            }
        } else if roll_abs > 0.60 && roll_abs < 1.50 {
            // Past CG-over-wheel tipping point: gravity pulls the tall MLRS smoothly over onto its side.
            let over_frac = ((roll_abs - 0.60) / 0.90).clamp(0.0, 1.0);
            let grav_overturn = mass * 9.81 * 0.52 * roll_abs.sin() * (0.35 + 0.65 * over_frac);
            roll_stability_torque = state.roll_rad.signum() * grav_overturn;
        }
        let roll_damp_mult = if is_tipped {
            3.6
        } else if !both_sides_grounded && roll_abs > 0.22 {
            1.35
        } else {
            0.75
        };
        let pitch_damp_rate = ((if is_tipped { 2.4 } else { 0.75 }) * deploy_damping_mult)
            .min(0.45 / dt_sub.max(1e-4));
        let roll_damp_rate =
            (roll_damp_mult * deploy_damping_mult).min(0.45 / dt_sub.max(1e-4));
        let damp_local = Vec3::new(
            -ang_local.x * hull.inertia_local.x * pitch_damp_rate,
            0.0,
            -ang_local.z * hull.inertia_local.z * roll_damp_rate + roll_stability_torque,
        );
        torque_world += rot * damp_local;

        // Semi-implicit Euler integration with bounded upward launch gain.
        let lin_acc = force_world / mass;
        let mut new_vel = vel_vec + lin_acc * dt_sub;
        let max_up_vel_y = vel_vec.y.max(0.0) + 7.0 * dt_sub;
        if new_vel.y > max_up_vel_y {
            new_vel.y = max_up_vel_y;
        }
        state.vel = new_vel.as_dvec3();
        state.pos += state.vel * f64::from(dt_sub);

        let torque_local = rot.inverse() * torque_world;
        let ang_acc_local = torque_local * hull.inv_inertia_local;
        let mut new_ang_vel = state.angular_vel + (rot * ang_acc_local) * dt_sub;
        if grounded_total > 0 && at_standstill {
            // Eliminate any residual yaw creep at standstill so neutral steer is strictly zero.
            let yaw_comp = new_ang_vel.dot(up);
            if yaw_comp.abs() < 0.05 {
                new_ang_vel -= up * yaw_comp;
            }
        }
        state.angular_vel = new_ang_vel;

        let delta_q = Quat::from_scaled_axis(state.angular_vel * dt_sub);
        let q_next = (delta_q * rot).normalize();
        let (yaw_next, pitch_next, roll_next) = q_next.to_euler(EulerRot::YXZ);
        state.yaw_rad = yaw_next;
        state.pitch_rad = pitch_next.clamp(-1.15, 1.15);
        let clamped_roll = roll_next.clamp(-1.60, 1.60);
        if (clamped_roll - roll_next).abs() > 1e-4 {
            let mut local_w = q_next.inverse() * state.angular_vel;
            if local_w.z * roll_next.signum() > 0.0 {
                local_w.z = 0.0;
                state.angular_vel = q_next * local_w;
            }
        }
        state.roll_rad = clamped_roll;

        resolve_hull_terrain_constraints(
            state,
            hull,
            half_gauge_m,
            front_wheel_z,
            rear_wheel_z,
            travel_up_m,
            dt_sub,
            true,
            world,
        );

        // Pack left/right wheel roll distances into left_track_distance / right_track_distance.
        let post_rot = state.rotation();
        let post_fwd = post_rot * Vec3::NEG_Z;
        let post_up = post_rot * Vec3::Y;
        let post_v_fwd = state.vel.as_vec3().dot(post_fwd);
        let post_yaw_rate = state.angular_vel.dot(post_up);

        let v_left = post_v_fwd - post_yaw_rate * half_gauge_m;
        let v_right = post_v_fwd + post_yaw_rate * half_gauge_m;
        state.left_track_distance = wrap_track_distance(state.left_track_distance + v_left * u_per_m * dt_sub);
        state.right_track_distance = wrap_track_distance(state.right_track_distance + v_right * u_per_m * dt_sub);

        // Tire slip telemetry (lateral scrub + soft/mud low-grip wheelspin).
        let lat_scrub = (v_lat.abs() / 3.0).min(0.8);
        let mud_spin =
            if throttle.abs() > 0.25 && can_drive && !effective_brake && grounded_total > 0 {
                ((1.0 - avg_mu_long).max(0.0) * throttle.abs()).min(0.85)
            } else {
                0.0
            };
        let target_slip = (lat_scrub + mud_spin).clamp(0.0, 1.0);
        let slip_alpha = (10.0 * dt_sub).clamp(0.0, 1.0);
        state.left_slip += (target_slip - state.left_slip) * slip_alpha;
        state.right_slip += (target_slip - state.right_slip) * slip_alpha;
    }

    // Pass 0.0 steer into gear/RPM so stationary steering does not trigger tracked neutral-steer revving.
    update_gear_and_rpm(
        state,
        if can_drive && !effective_brake {
            throttle
        } else {
            0.0
        },
        0.0,
        if can_drive { power_mult } else { 0.0 },
        max_fwd_nom,
        max_rev_nom,
    );
}

fn step_bare_hull(
    state: &mut VehicleChassisState,
    hull: &HullInertia,
    dt_sub: f32,
    n_sub: u8,
    deploy_damping_mult: f32,
    world: &impl VoxelSolidQuery,
) {
    for _ in 0..n_sub {
        state.vel.y -= f64::from(9.81 * dt_sub);
        state.pos += state.vel * f64::from(dt_sub);
        let damp = (1.0 - 2.0 * deploy_damping_mult * dt_sub).clamp(0.0, 1.0);
        state.angular_vel *= damp;
        resolve_hull_terrain_constraints(
            state,
            hull,
            hull.half_w * 0.7,
            -hull.half_l * 0.65,
            hull.half_l * 0.65,
            0.0,
            dt_sub,
            true,
            world,
        );
    }
}

/// Distributes static vehicle weight `mass * g` across wheels so total vertical force equals
/// `mass * g` and net static pitch moment around `z = 0` is zero (prevents 6x6 tandem-rear nose dive).
fn compute_wheel_static_preloads(
    wheeled: &WheeledChassisDef,
    mass_tons: f32,
    u_per_m: f32,
) -> [f32; 16] {
    let mut preloads = [0.0_f32; 16];
    let n = wheeled.wheels.len().min(16);
    let total_w = mass_tons * 9.81;
    if n == 0 {
        return preloads;
    }
    let avg = total_w / (n as f32);
    let mut zs = [0.0_f32; 16];
    let mut z_sum = 0.0_f32;
    for (i, w) in wheeled.wheels.iter().take(n).enumerate() {
        let z = finite_or(w.center[2] / u_per_m, 0.0);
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
        for p in &mut preloads[..n] {
            *p = avg;
        }
        return preloads;
    }
    let mut sum = 0.0_f32;
    for i in 0..n {
        let factor = 1.0 - (z_mean * (zs[i] - z_mean)) / (s_zz / n as f32);
        let p = (avg * factor).clamp(avg * 0.25, avg * 2.5);
        preloads[i] = p;
        sum += p;
    }
    if sum > 1e-4 {
        let scale = total_w / sum;
        for p in &mut preloads[..n] {
            *p *= scale;
        }
    }
    preloads
}

fn compute_wheeled_geometry(
    wheeled: &WheeledChassisDef,
    u_per_m: f32,
    half_l: f32,
) -> (f32, f32, f32, f32, f32) {
    let mut front_z_sum = 0.0_f32;
    let mut front_z_n = 0usize;
    let mut rear_z_sum = 0.0_f32;
    let mut rear_z_n = 0usize;
    let mut abs_x_sum = 0.0_f32;
    let mut abs_x_n = 0usize;
    let mut min_z = f32::INFINITY;
    let mut max_z = f32::NEG_INFINITY;
    let mut max_travel_up = 0.0_f32;

    for w in &wheeled.wheels {
        let z = w.center[2] / u_per_m;
        if z.is_finite() {
            min_z = min_z.min(z);
            max_z = max_z.max(z);
            if w.axle_index == 0 || w.steerable {
                front_z_sum += z;
                front_z_n += 1;
            } else {
                rear_z_sum += z;
                rear_z_n += 1;
            }
        }
        let ax = w.center[0].abs() / u_per_m;
        if ax.is_finite() && ax > 0.1 {
            abs_x_sum += ax;
            abs_x_n += 1;
        }
        let up = finite_or(w.suspension_travel_up, 0.0).max(0.0);
        max_travel_up = max_travel_up.max(up);
    }

    let z_front = if front_z_n > 0 {
        front_z_sum / front_z_n as f32
    } else if min_z.is_finite() {
        min_z
    } else {
        -half_l * 0.65
    };
    let z_rear = if rear_z_n > 0 {
        rear_z_sum / rear_z_n as f32
    } else if max_z.is_finite() {
        max_z
    } else {
        half_l * 0.65
    };
    let wheelbase_m = (z_rear - z_front).abs().max(1.5);
    let half_gauge_m = if abs_x_n > 0 {
        abs_x_sum / abs_x_n as f32
    } else {
        1.0
    };
    let (front_wheel_z, rear_wheel_z) = if min_z.is_finite() && max_z.is_finite() && min_z < max_z {
        (min_z, max_z)
    } else {
        (-half_l * 0.65, half_l * 0.65)
    };
    (
        wheelbase_m,
        half_gauge_m,
        front_wheel_z,
        rear_wheel_z,
        max_travel_up / u_per_m,
    )
}
