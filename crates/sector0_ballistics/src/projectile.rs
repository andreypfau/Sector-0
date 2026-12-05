use glam::DVec3;
use sector0_data::ammo::ShellDef;

const GRAVITY_MPS2: f64 = 9.81;

/// Simulated projectile state in world space (meters, m/s).
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectileState {
    pub pos: DVec3,
    pub prev_pos: DVec3,
    pub vel: DVec3,
    pub drag_coeff: f32,
    pub age_s: f32,
    pub alive: bool,
}

impl ProjectileState {
    /// Creates a projectile from explicit position, velocity, and quadratic drag coefficient (`1/m`).
    pub fn new(pos: DVec3, vel: DVec3, drag_coeff: f32) -> Self {
        let valid = pos.is_finite() && vel.is_finite();
        let safe_pos = if pos.is_finite() { pos } else { DVec3::ZERO };
        let safe_vel = if vel.is_finite() { vel } else { DVec3::ZERO };
        let safe_drag = if drag_coeff.is_finite() && drag_coeff >= 0.0 {
            drag_coeff
        } else {
            0.0
        };
        Self {
            pos: safe_pos,
            prev_pos: safe_pos,
            vel: safe_vel,
            drag_coeff: safe_drag,
            age_s: 0.0,
            alive: valid,
        }
    }

    /// Spawns a projectile from a [`ShellDef`] at `origin` aiming along `dir`.
    pub fn from_shell(origin: DVec3, dir: DVec3, shell: &ShellDef) -> Self {
        if !origin.is_finite()
            || !dir.is_finite()
            || dir.length_squared() <= 1e-12
            || !shell.muzzle_velocity_mps.is_finite()
            || shell.muzzle_velocity_mps <= 0.0
        {
            return Self {
                pos: if origin.is_finite() {
                    origin
                } else {
                    DVec3::ZERO
                },
                prev_pos: if origin.is_finite() {
                    origin
                } else {
                    DVec3::ZERO
                },
                vel: DVec3::ZERO,
                drag_coeff: 0.0,
                age_s: 0.0,
                alive: false,
            };
        }
        let vel = dir.normalize() * f64::from(shell.muzzle_velocity_mps);
        Self::new(origin, vel, shell.drag_coeff)
    }
}

/// Integrates external ballistics (quadratic aerodynamic drag and gravity) by `dt` seconds.
pub fn step_projectile(proj: &mut ProjectileState, dt: f32) {
    if !proj.alive || !dt.is_finite() || dt <= 0.0 {
        return;
    }
    if !proj.pos.is_finite() || !proj.vel.is_finite() {
        proj.pos = DVec3::ZERO;
        proj.prev_pos = DVec3::ZERO;
        proj.vel = DVec3::ZERO;
        proj.alive = false;
        return;
    }

    let dt_f64 = f64::from(dt);
    let drag = if proj.drag_coeff.is_finite() && proj.drag_coeff >= 0.0 {
        f64::from(proj.drag_coeff)
    } else {
        0.0
    };

    let prev_vel = proj.vel;
    let speed = prev_vel.length();
    let drag_factor = 1.0 / (1.0 + drag * speed * dt_f64);
    proj.vel = prev_vel * drag_factor;
    proj.vel.y -= GRAVITY_MPS2 * dt_f64;

    proj.prev_pos = proj.pos;
    proj.pos += (prev_vel + proj.vel) * 0.5 * dt_f64;
    proj.age_s += dt;
}
