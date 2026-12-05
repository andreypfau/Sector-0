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

const TURRET_CONTACT_CLEARANCE_M: f64 = 0.4;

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

/// Integrates gravity, air drag, tumbling rotation, and terrain/wall bounce until rest.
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

    state.linear_vel.y -= 9.81 * dt;
    let drag = (1.0 - 0.15 * dt).clamp(0.0, 1.0);
    state.linear_vel *= drag;
    state.pos += state.linear_vel.as_dvec3() * f64::from(dt);

    let rot = state.rotation();
    let delta_q = Quat::from_scaled_axis(state.angular_vel * dt);
    let (yaw, pitch, roll) = (delta_q * rot).normalize().to_euler(EulerRot::YXZ);
    state.yaw_rad = if yaw.is_finite() { yaw } else { 0.0 };
    state.pitch_rad = if pitch.is_finite() { pitch } else { 0.0 };
    state.roll_rad = if roll.is_finite() { roll } else { 0.0 };

    // Resolve vertical ground support BEFORE horizontal wall bounce so landing never reflects off floor voxels.
    let ground_y = world
        .surface_height_below(state.pos.x, state.pos.y + 1.5, state.pos.z, 3.5)
        .filter(|y| y.is_finite());

    if let Some(gy) = ground_y {
        let min_y = gy + TURRET_CONTACT_CLEARANCE_M;
        if state.pos.y <= min_y {
            state.pos.y = min_y;
            if state.linear_vel.y < 0.0 {
                if state.linear_vel.y.abs() < 0.85 {
                    state.linear_vel.y = 0.0;
                } else {
                    state.linear_vel.y = -state.linear_vel.y * 0.22;
                }
            }
            let friction = (1.0 - 6.0 * dt).clamp(0.0, 1.0);
            state.linear_vel.x *= friction;
            state.linear_vel.z *= friction;
            state.angular_vel *= (1.0 - 7.5 * dt).clamp(0.0, 1.0);

            if state.linear_vel.length_squared() < 0.04 && state.angular_vel.length_squared() < 0.04
            {
                state.linear_vel = Vec3::ZERO;
                state.angular_vel = Vec3::ZERO;
                state.resting = true;
            }
        }
    }

    // Horizontal wall bounce strictly above ground surface.
    let bx = state.pos.x.floor() as i32;
    let by = (state.pos.y + 0.3).floor() as i32;
    let bz = state.pos.z.floor() as i32;
    if ground_y.is_none_or(|gy| f64::from(by) >= gy) && world.is_solid(bx, by, bz) {
        state.linear_vel.x *= -0.35;
        state.linear_vel.z *= -0.35;
        state.pos +=
            Vec3::new(state.linear_vel.x, 0.0, state.linear_vel.z).as_dvec3() * f64::from(dt);
    }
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
