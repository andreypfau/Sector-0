use glam::DVec3;
use sector0_data::ammo::{GuidanceMode, ShellDef};

/// Standard gravitational acceleration (`m/s^2`).
pub const GRAVITY_MPS2: f64 = 9.81;

/// Canonical fixed-timestep integration step (`20 Hz`) shared by solver and flight.
pub const CANONICAL_DT_S: f32 = 0.05;

/// Active flight guidance stage mirrored over `ProjectileUpdateEntry::flight_phase`.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuidanceFlightPhase {
    Boost = 0,
    Midcourse = 1,
    TerminalDive = 2,
}

/// Runtime 3-phase proportional-navigation guidance state attached to a projectile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveGuidance {
    pub mode: GuidanceMode,
    pub target_pos: DVec3,
    pub cep_bias: DVec3,
    pub nav_constant: f32,
    pub max_lat_accel_mps2: f32,
    pub midcourse_lat_accel_mps2: f32,
    pub terminal_dive_angle_deg: f32,
    pub terminal_gate_height_m: f32,
    pub laser_capture_radius_m: f32,
    pub expected_flight_time_s: f32,
    pub phase: GuidanceFlightPhase,
    pub gate_passed: bool,
}

/// Simulated projectile state in world space (meters, m/s).
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectileState {
    pub pos: DVec3,
    pub prev_pos: DVec3,
    pub vel: DVec3,
    pub drag_coeff: f32,
    pub age_s: f32,
    pub alive: bool,
    pub motor_remaining_s: f32,
    pub motor_accel_mps2: f32,
    pub guidance: Option<ActiveGuidance>,
}

impl ProjectileState {
    /// Creates a projectile from explicit position, velocity, and quadratic drag coefficient (`1/m`).
    pub fn new(pos: DVec3, vel: DVec3, drag_coeff: f32) -> Self {
        let valid = pos.is_finite() && vel.is_finite();
        let safe_pos = if pos.is_finite() { pos } else { DVec3::ZERO };
        let safe_vel = if vel.is_finite() { vel } else { DVec3::ZERO };
        let safe_drag = sanitize_non_negative(drag_coeff);
        Self {
            pos: safe_pos,
            prev_pos: safe_pos,
            vel: safe_vel,
            drag_coeff: safe_drag,
            age_s: 0.0,
            alive: valid,
            motor_remaining_s: 0.0,
            motor_accel_mps2: 0.0,
            guidance: None,
        }
    }

    /// Spawns a projectile from a [`ShellDef`] at `origin` aiming along `dir`.
    pub fn from_shell(origin: DVec3, dir: DVec3, shell: &ShellDef) -> Self {
        let launch_speed = shell
            .rocket_motor
            .as_ref()
            .map(|m| m.exit_velocity_mps)
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(shell.muzzle_velocity_mps);
        if !origin.is_finite()
            || !dir.is_finite()
            || dir.length_squared() <= 1e-12
            || !launch_speed.is_finite()
            || launch_speed <= 0.0
        {
            let safe_origin = if origin.is_finite() {
                origin
            } else {
                DVec3::ZERO
            };
            return Self {
                pos: safe_origin,
                prev_pos: safe_origin,
                vel: DVec3::ZERO,
                drag_coeff: 0.0,
                age_s: 0.0,
                alive: false,
                motor_remaining_s: 0.0,
                motor_accel_mps2: 0.0,
                guidance: None,
            };
        }
        let vel = dir.normalize() * f64::from(launch_speed);
        let mut proj = Self::new(origin, vel, shell.drag_coeff);
        if let Some(motor) = shell.rocket_motor.as_ref() {
            proj = proj.with_rocket_motor(motor.burn_time_s, motor.thrust_accel_mps2);
        }
        proj
    }

    /// Attaches a solid-rocket boost motor burning along the velocity axis.
    pub fn with_rocket_motor(mut self, burn_time_s: f32, accel_mps2: f32) -> Self {
        self.motor_remaining_s = sanitize_non_negative(burn_time_s);
        self.motor_accel_mps2 = sanitize_non_negative(accel_mps2);
        self
    }

    /// Attaches 3-phase midcourse/terminal guidance parameters.
    pub fn with_guidance(mut self, guidance: ActiveGuidance) -> Self {
        self.guidance = Some(guidance);
        self
    }
}

/// Integrates external ballistics (quadratic aerodynamic drag and gravity) by `dt` seconds.
pub fn step_projectile(proj: &mut ProjectileState, dt: f32) {
    let _ = step_guided_projectile(proj, dt, None);
}

/// Canonical single integrator for unguided shells, solid-rocket boosted MLRS rounds, and
/// 3-phase GPS/laser guided projectiles. Returns `(prev_pos, new_pos)`.
pub fn step_guided_projectile(
    state: &mut ProjectileState,
    dt: f32,
    active_laser_spot: Option<DVec3>,
) -> (DVec3, DVec3) {
    if !state.alive || !dt.is_finite() || dt <= 0.0 {
        return (state.prev_pos, state.pos);
    }
    if !state.pos.is_finite() || !state.vel.is_finite() {
        state.pos = DVec3::ZERO;
        state.prev_pos = DVec3::ZERO;
        state.vel = DVec3::ZERO;
        state.alive = false;
        return (DVec3::ZERO, DVec3::ZERO);
    }

    let dt_f64 = f64::from(dt);
    let drag = f64::from(sanitize_non_negative(state.drag_coeff));
    let prev_vel = state.vel;
    let speed = prev_vel.length();

    let motor_burning = state.motor_remaining_s.is_finite() && state.motor_remaining_s > 0.0;
    let thrust_dv = if motor_burning {
        let burn_dt = f64::from(dt.min(state.motor_remaining_s));
        state.motor_remaining_s = (state.motor_remaining_s - dt).max(0.0);
        let accel = f64::from(sanitize_non_negative(state.motor_accel_mps2));
        if accel > 0.0 && speed > 1e-6 {
            (prev_vel / speed) * (accel * burn_dt)
        } else {
            DVec3::ZERO
        }
    } else {
        if !state.motor_remaining_s.is_finite() || state.motor_remaining_s < 0.0 {
            state.motor_remaining_s = 0.0;
        }
        DVec3::ZERO
    };

    let guidance_accel = compute_guidance_accel(state, speed, motor_burning, active_laser_spot);

    let drag_factor = 1.0 / (1.0 + drag * speed * dt_f64);
    state.vel = (prev_vel + thrust_dv) * drag_factor + guidance_accel * dt_f64;
    state.vel.y -= GRAVITY_MPS2 * dt_f64;

    state.prev_pos = state.pos;
    state.pos += (prev_vel + state.vel) * 0.5 * dt_f64;
    state.age_s += dt;
    (state.prev_pos, state.pos)
}

fn compute_guidance_accel(
    state: &mut ProjectileState,
    speed: f64,
    motor_burning: bool,
    active_laser_spot: Option<DVec3>,
) -> DVec3 {
    let pos = state.pos;
    let vel = state.vel;
    let age_s = state.age_s;
    let Some(g) = state.guidance.as_mut() else {
        return DVec3::ZERO;
    };

    if motor_burning {
        g.phase = GuidanceFlightPhase::Boost;
        return DVec3::ZERO;
    }

    if speed <= 1.0 || !g.target_pos.is_finite() {
        return DVec3::ZERO;
    }

    let (aim_pt, is_laser_locked) = match g.mode {
        GuidanceMode::None => return DVec3::ZERO,
        GuidanceMode::GpsTerminalPn => {
            let bias = if g.cep_bias.is_finite() {
                g.cep_bias
            } else {
                DVec3::ZERO
            };
            (g.target_pos + bias, false)
        }
        GuidanceMode::LaserDesignatorPn => {
            if g.phase == GuidanceFlightPhase::Boost {
                g.phase = GuidanceFlightPhase::Midcourse;
            }
            let min_age = 0.55 * sanitize_non_negative(g.expected_flight_time_s);
            let capture_r = f64::from(sanitize_non_negative(g.laser_capture_radius_m));
            if age_s < min_age || capture_r <= 0.0 {
                return DVec3::ZERO;
            }
            let Some(spot) = active_laser_spot.filter(|p| p.is_finite()) else {
                return DVec3::ZERO;
            };
            let horiz_err = (spot.x - g.target_pos.x).hypot(spot.z - g.target_pos.z);
            if horiz_err > capture_r {
                return DVec3::ZERO;
            }
            (spot, true)
        }
    };

    let nav_n = f64::from(sanitize_non_negative(g.nav_constant));
    let a_max = f64::from(sanitize_non_negative(g.max_lat_accel_mps2));
    let a_mid = f64::from(sanitize_non_negative(g.midcourse_lat_accel_mps2));
    if nav_n <= 0.0 || (a_max <= 0.0 && a_mid <= 0.0) {
        return DVec3::ZERO;
    }

    let dive_deg = if g.terminal_dive_angle_deg.is_finite() {
        f64::from(g.terminal_dive_angle_deg.clamp(15.0, 88.0))
    } else {
        75.0
    };
    let gate_h = f64::from(sanitize_non_negative(g.terminal_gate_height_m));
    let gate_trigger_h = gate_h / dive_deg.to_radians().tan().max(0.1);

    let to_aim = aim_pt - pos;
    let dh = to_aim.x.hypot(to_aim.z);
    let h_rel = pos.y - aim_pt.y;
    let v_hat = vel / speed;

    if g.phase == GuidanceFlightPhase::Boost {
        g.phase = GuidanceFlightPhase::Midcourse;
    }

    if g.phase == GuidanceFlightPhase::Midcourse {
        // Horizontal pitch-over radius needed to curve a high-lofted rocket cleanly into a vertical dive.
        let turn_horiz = (speed * speed / (a_max + GRAVITY_MPS2)) * (1.0 + v_hat.y);
        let loft_pitchover = h_rel > gate_h * 2.0 && h_rel >= dh * 1.15 && dh <= turn_horiz;
        let enter_terminal = is_laser_locked
            || dh <= gate_trigger_h
            || (vel.y <= 0.0 && dh <= (1.6 * gate_h).max(30.0))
            || loft_pitchover;
        if enter_terminal {
            g.phase = GuidanceFlightPhase::TerminalDive;
        }
    }

    match g.phase {
        GuidanceFlightPhase::Boost => DVec3::ZERO,
        GuidanceFlightPhase::Midcourse => {
            if a_mid <= 0.0 || dh <= 1.0 {
                return DVec3::ZERO;
            }
            let vh = vel.x.hypot(vel.z);
            if vh <= 1.0 {
                return DVec3::ZERO;
            }
            let h_los = DVec3::new(to_aim.x / dh, 0.0, to_aim.z / dh);
            let h_vel = DVec3::new(vel.x / vh, 0.0, vel.z / vh);
            let lat_h = h_los - h_vel * h_los.dot(h_vel);
            let raw = lat_h * (nav_n * vh * vh / dh.max(1.0));
            let perp = raw - v_hat * raw.dot(v_hat);
            clamp_vec_len(perp, a_mid)
        }
        GuidanceFlightPhase::TerminalDive => {
            if a_max <= 0.0 {
                return DVec3::ZERO;
            }
            let los_down_deg = h_rel.atan2(dh.max(0.1)).to_degrees();
            let turn_vert = (speed * speed) / a_max.max(1.0);
            let gate_switch_h = (gate_h * 1.9).max(turn_vert * 0.50);
            if is_laser_locked
                || h_rel <= gate_switch_h
                || dh <= gate_trigger_h * 1.5
                || los_down_deg >= dive_deg - 4.0
            {
                g.gate_passed = true;
            }
            let steer_target = if g.gate_passed {
                aim_pt
            } else {
                aim_pt + DVec3::Y * gate_h
            };

            let r = steer_target - pos;
            let r2 = r.length_squared().max(1.0);
            let v_dot_r = vel.dot(r);
            // 3D Pure Proportional Navigation: N * (Omega x v) = N * (v^2 * r - (v.r) * v) / |r|^2
            let pn = (r * (speed * speed) - vel * v_dot_r) * (nav_n / r2);
            // Cancel gravity component perpendicular to velocity so PN tracks the dive line tightly.
            let g_comp = (DVec3::Y - v_hat * v_hat.y) * GRAVITY_MPS2;
            clamp_vec_len(pn + g_comp, a_max)
        }
    }
}

fn sanitize_non_negative(value: f32) -> f32 {
    if value.is_finite() && value >= 0.0 {
        value
    } else {
        0.0
    }
}

fn clamp_vec_len(v: DVec3, max_len: f64) -> DVec3 {
    if !v.is_finite() || !max_len.is_finite() || max_len <= 0.0 {
        return DVec3::ZERO;
    }
    let len_sq = v.length_squared();
    if len_sq <= max_len * max_len {
        v
    } else {
        let len = len_sq.sqrt();
        if len > 1e-12 {
            v * (max_len / len)
        } else {
            DVec3::ZERO
        }
    }
}
