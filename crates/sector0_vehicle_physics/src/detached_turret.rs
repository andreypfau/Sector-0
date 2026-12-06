use glam::{DVec3, EulerRot, Quat, Vec3};

use crate::suspension::VoxelSolidQuery;

/// Rigid-body ballistic state of a turret blown off by catastrophic ammunition detonation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetachedTurretState {
    pub pos: DVec3,
    pub linear_vel: Vec3,
    pub angular_vel: Vec3,
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub roll_rad: f32,
    pub resting: bool,
}

impl DetachedTurretState {
    /// World orientation quaternion (`YXZ`).
    pub fn rotation(&self) -> Quat {
        Quat::from_euler(EulerRot::YXZ, self.yaw_rad, self.pitch_rad, self.roll_rad)
    }
}

const TURRET_MASS_TONS: f32 = 20.0;
const TURRET_OBB_CENTER: Vec3 = Vec3::new(0.0, 0.55, 0.35);
const TURRET_OBB_HALF: Vec3 = Vec3::new(1.45, 0.55, 2.10);

/// Local-space collision sample points: 8 turret-hull OBB corners + 2 barrel sample points.
pub const DETACHED_TURRET_LOCAL_POINTS: [Vec3; 10] = [
    Vec3::new(
        TURRET_OBB_CENTER.x - TURRET_OBB_HALF.x,
        TURRET_OBB_CENTER.y - TURRET_OBB_HALF.y,
        TURRET_OBB_CENTER.z - TURRET_OBB_HALF.z,
    ),
    Vec3::new(
        TURRET_OBB_CENTER.x + TURRET_OBB_HALF.x,
        TURRET_OBB_CENTER.y - TURRET_OBB_HALF.y,
        TURRET_OBB_CENTER.z - TURRET_OBB_HALF.z,
    ),
    Vec3::new(
        TURRET_OBB_CENTER.x - TURRET_OBB_HALF.x,
        TURRET_OBB_CENTER.y + TURRET_OBB_HALF.y,
        TURRET_OBB_CENTER.z - TURRET_OBB_HALF.z,
    ),
    Vec3::new(
        TURRET_OBB_CENTER.x + TURRET_OBB_HALF.x,
        TURRET_OBB_CENTER.y + TURRET_OBB_HALF.y,
        TURRET_OBB_CENTER.z - TURRET_OBB_HALF.z,
    ),
    Vec3::new(
        TURRET_OBB_CENTER.x - TURRET_OBB_HALF.x,
        TURRET_OBB_CENTER.y - TURRET_OBB_HALF.y,
        TURRET_OBB_CENTER.z + TURRET_OBB_HALF.z,
    ),
    Vec3::new(
        TURRET_OBB_CENTER.x + TURRET_OBB_HALF.x,
        TURRET_OBB_CENTER.y - TURRET_OBB_HALF.y,
        TURRET_OBB_CENTER.z + TURRET_OBB_HALF.z,
    ),
    Vec3::new(
        TURRET_OBB_CENTER.x - TURRET_OBB_HALF.x,
        TURRET_OBB_CENTER.y + TURRET_OBB_HALF.y,
        TURRET_OBB_CENTER.z + TURRET_OBB_HALF.z,
    ),
    Vec3::new(
        TURRET_OBB_CENTER.x + TURRET_OBB_HALF.x,
        TURRET_OBB_CENTER.y + TURRET_OBB_HALF.y,
        TURRET_OBB_CENTER.z + TURRET_OBB_HALF.z,
    ),
    Vec3::new(0.0, 0.60, -3.2),
    Vec3::new(0.0, 0.60, -5.2),
];

fn inv_inertia_local() -> Vec3 {
    let hx = TURRET_OBB_HALF.x;
    let hy = TURRET_OBB_HALF.y;
    let hz = TURRET_OBB_HALF.z;
    let factor = TURRET_MASS_TONS / 12.0;
    Vec3::new(
        1.0 / (factor * (4.0 * hy * hy + 4.0 * hz * hz)),
        1.0 / (factor * (4.0 * hx * hx + 4.0 * hz * hz)),
        1.0 / (factor * (4.0 * hx * hx + 4.0 * hy * hy)),
    )
}

/// Launches a detached turret upward from the hull with deterministic blast scatter and tumble.
pub fn spawn_detached_turret(
    chassis_pos: DVec3,
    chassis_rot: Quat,
    chassis_vel: Vec3,
    turret_yaw_rad: f32,
    turret_local_offset_m: Vec3,
    seed: u64,
) -> DetachedTurretState {
    let safe_pos = if chassis_pos.is_finite() {
        chassis_pos
    } else {
        DVec3::ZERO
    };
    let safe_rot = if chassis_rot.is_finite() && chassis_rot.length_squared() > 1e-8 {
        chassis_rot.normalize()
    } else {
        Quat::IDENTITY
    };
    let safe_vel = if chassis_vel.is_finite() {
        chassis_vel
    } else {
        Vec3::ZERO
    };
    let safe_yaw = if turret_yaw_rad.is_finite() {
        turret_yaw_rad
    } else {
        0.0
    };
    let safe_offset = if turret_local_offset_m.is_finite() {
        turret_local_offset_m
    } else {
        Vec3::ZERO
    };

    let mut rng = seed ^ 0x9E37_79B9_7F4A_7C15;
    let r_up = next_unit_f32(&mut rng);
    let r_x = next_signed_f32(&mut rng);
    let r_z = next_signed_f32(&mut rng);
    let r_ax = next_signed_f32(&mut rng);
    let r_ay = next_signed_f32(&mut rng);
    let r_az = next_signed_f32(&mut rng);

    let launch_vel = Vec3::new(r_x * 2.2, 11.5 + r_up * 4.5, r_z * 2.2);
    let sx = if r_ax >= 0.0 { 1.0 } else { -1.0 };
    let sz = if r_az >= 0.0 { 1.0 } else { -1.0 };
    let angular_vel = Vec3::new(
        sx * (2.2 + r_ax.abs() * 2.5),
        r_ay * 2.8,
        sz * (2.0 + r_az.abs() * 2.5),
    );

    let world_rot = safe_rot * Quat::from_rotation_y(safe_yaw);
    let (yaw_rad, pitch_rad, roll_rad) = world_rot.to_euler(EulerRot::YXZ);

    DetachedTurretState {
        pos: safe_pos + (safe_rot * safe_offset).as_dvec3(),
        linear_vel: safe_vel + launch_vel,
        angular_vel,
        yaw_rad,
        pitch_rad,
        roll_rad,
        resting: false,
    }
}

/// Integrates gravity, air drag, tumbling rotation, and 3D 10-point OBB+barrel ground/wall
/// collision with contact angular impulses until rest.
pub fn step_detached_turret(
    state: &mut DetachedTurretState,
    world: &impl VoxelSolidQuery,
    dt: f32,
) {
    if !dt.is_finite() || dt <= 0.0 || state.resting {
        return;
    }
    if !state.pos.is_finite() || !state.linear_vel.is_finite() || !state.angular_vel.is_finite() {
        state.linear_vel = Vec3::ZERO;
        state.angular_vel = Vec3::ZERO;
        state.resting = true;
        return;
    }

    let substeps = ((dt / 0.025).ceil() as u32).clamp(1, 8);
    let dt_sub = dt / substeps as f32;
    let inv_m = 1.0 / TURRET_MASS_TONS;
    let inv_i = inv_inertia_local();

    for _ in 0..substeps {
        if state.resting {
            break;
        }
        state.linear_vel.y -= 9.81 * dt_sub;
        let drag = (1.0 - 0.15 * dt_sub).clamp(0.0, 1.0);
        state.linear_vel *= drag;
        state.pos += state.linear_vel.as_dvec3() * f64::from(dt_sub);

        let rot = state.rotation();
        let delta_q = Quat::from_scaled_axis(state.angular_vel * dt_sub);
        let q_next = (delta_q * rot).normalize();
        let (yaw, pitch, roll) = q_next.to_euler(EulerRot::YXZ);
        state.yaw_rad = if yaw.is_finite() { yaw } else { 0.0 };
        state.pitch_rad = if pitch.is_finite() { pitch } else { 0.0 };
        state.roll_rad = if roll.is_finite() { roll } else { 0.0 };

        let rot = state.rotation();

        // 1) Resolve deepest vertical ground penetration across all 8 OBB corners + 2 barrel points.
        let mut max_ground_pen = 0.0_f64;
        let mut ground_hits: [(Vec3, f64); 10] = [(Vec3::ZERO, 0.0); 10];
        let mut ground_hit_count = 0_usize;

        for &lp in &DETACHED_TURRET_LOCAL_POINTS {
            let r_world = rot * lp;
            let p_world = state.pos + r_world.as_dvec3();
            let Some(gy) = world
                .surface_height_below(p_world.x, p_world.y + 1.5, p_world.z, 3.5)
                .filter(|y| y.is_finite())
            else {
                continue;
            };
            let pen = gy - p_world.y;
            if pen > 0.0 {
                max_ground_pen = max_ground_pen.max(pen);
                ground_hits[ground_hit_count] = (r_world, pen);
                ground_hit_count += 1;
            }
        }

        if max_ground_pen > 0.0 {
            state.pos.y += max_ground_pen;

            // Apply contact normal + angular impulses across all contacting points so multi-corner
            // support settles flat without endless seesaw rocking.
            let mut max_impact_vy = 0.0_f32;
            for &(r_world, pen) in &ground_hits[..ground_hit_count] {
                if pen + 0.04 < max_ground_pen {
                    continue;
                }
                let r_cg = r_world - rot * TURRET_OBB_CENTER;
                let v_c = state.linear_vel + state.angular_vel.cross(r_cg);
                if v_c.y < 0.0 {
                    max_impact_vy = max_impact_vy.max(-v_c.y);
                    let e = if -v_c.y < 1.1 { 0.0 } else { 0.22 };
                    apply_contact_impulse(
                        &mut state.linear_vel,
                        &mut state.angular_vel,
                        rot,
                        inv_m,
                        inv_i,
                        r_cg,
                        Vec3::Y,
                        v_c.y,
                        e,
                    );
                }
            }

            let friction = (1.0 - 5.0 * dt_sub).clamp(0.0, 1.0);
            state.linear_vel.x *= friction;
            state.linear_vel.z *= friction;
            let ang_damp = if max_impact_vy < 1.2 {
                (1.0 - 9.0 * dt_sub).clamp(0.0, 1.0)
            } else {
                (1.0 - 4.5 * dt_sub).clamp(0.0, 1.0)
            };
            state.angular_vel *= ang_damp;

            if state.linear_vel.length_squared() < 0.05 && state.angular_vel.length_squared() < 0.08
            {
                state.linear_vel = Vec3::ZERO;
                state.angular_vel = Vec3::ZERO;
                state.resting = true;
                break;
            }
        }

        // 2) Resolve horizontal wall overlap across all 10 rotated sample points with exact MTV.
        let mut deepest_wall: Option<(f64, Vec3, Vec3)> = None;
        for &lp in &DETACHED_TURRET_LOCAL_POINTS {
            let r_world = rot * lp;
            let p_world = state.pos + r_world.as_dvec3();
            let bx = p_world.x.floor() as i32;
            let by = (p_world.y + 0.02).floor() as i32;
            let bz = p_world.z.floor() as i32;
            if !world.is_solid(bx, by, bz) {
                continue;
            }
            // Ignore floor blocks whose top surface is below or flush with p_world.y.
            if !world.is_solid(bx, by + 1, bz) && f64::from(by) + 1.0 <= p_world.y + 0.04 {
                continue;
            }
            let r_cg = r_world - rot * TURRET_OBB_CENTER;
            let fallback = Vec3::new(-r_cg.x, 0.0, -r_cg.z).normalize_or_zero();
            if let Some((push_dir, depth)) =
                wall_mtv(world, bx, by, bz, p_world.x, p_world.z, fallback)
                && deepest_wall.is_none_or(|(d, _, _)| depth > d)
            {
                deepest_wall = Some((depth, push_dir, r_cg));
            }
        }

        if let Some((depth, push_dir, r_cg)) = deepest_wall {
            let clamped_depth = depth.min(0.6);
            state.pos += push_dir.as_dvec3() * clamped_depth;
            let v_c = state.linear_vel + state.angular_vel.cross(r_cg);
            let v_n = v_c.dot(push_dir);
            if v_n < 0.0 {
                apply_contact_impulse(
                    &mut state.linear_vel,
                    &mut state.angular_vel,
                    rot,
                    inv_m,
                    inv_i,
                    r_cg,
                    push_dir,
                    v_n,
                    0.30,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_contact_impulse(
    linear_vel: &mut Vec3,
    angular_vel: &mut Vec3,
    rot: Quat,
    inv_m: f32,
    inv_i_local: Vec3,
    r_cg: Vec3,
    normal: Vec3,
    v_n: f32,
    restitution: f32,
) {
    let r_cross_n = r_cg.cross(normal);
    let inv_i_rn = rot * ((rot.inverse() * r_cross_n) * inv_i_local);
    let denom = inv_m + r_cross_n.dot(inv_i_rn);
    if denom <= 1e-6 {
        return;
    }
    let j = -(1.0 + restitution) * v_n / denom;
    *linear_vel += normal * (j * inv_m);
    *angular_vel += inv_i_rn * j;
}

fn wall_mtv(
    world: &impl VoxelSolidQuery,
    bx: i32,
    by: i32,
    bz: i32,
    wx: f64,
    wz: f64,
    fallback: Vec3,
) -> Option<(Vec3, f64)> {
    const EPS: f64 = 0.004;
    let candidates = [
        (
            !world.is_solid(bx - 1, by, bz),
            Vec3::NEG_X,
            (wx - f64::from(bx)) + EPS,
        ),
        (
            !world.is_solid(bx + 1, by, bz),
            Vec3::X,
            (f64::from(bx + 1) - wx) + EPS,
        ),
        (
            !world.is_solid(bx, by, bz - 1),
            Vec3::NEG_Z,
            (wz - f64::from(bz)) + EPS,
        ),
        (
            !world.is_solid(bx, by, bz + 1),
            Vec3::Z,
            (f64::from(bz + 1) - wz) + EPS,
        ),
    ];
    let mut best: Option<(Vec3, f64)> = None;
    for (open, dir, depth) in candidates {
        if !open {
            continue;
        }
        if best.is_none_or(|(_, bd)| depth < bd) {
            best = Some((dir, depth));
        }
    }
    if best.is_some() {
        return best;
    }
    if fallback.length_squared() > 1e-6 {
        return Some((fallback, 0.15));
    }
    None
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn next_unit_f32(state: &mut u64) -> f32 {
    let bits = (splitmix64(state) >> 40) as u32;
    bits as f32 / ((1_u32 << 24) as f32)
}

fn next_signed_f32(state: &mut u64) -> f32 {
    next_unit_f32(state) * 2.0 - 1.0
}
