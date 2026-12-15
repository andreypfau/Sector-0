//! The same distance-driven boot contacts run on the server and on
//! clients without a motion channel, and accept a first-person preview phase.
use super::{BaseMotion, gait::stride_rate};
// Cache planted feet in absolute coordinates. Use the same interpolated root
// as extraction, so a render frame between server ticks doesn't drag a boot.
#[derive(Debug, Clone, Default)]
pub struct Footwork {
    last: Option<glam::DVec3>,
    contact: [Option<glam::DVec3>; 2],
    travel: glam::Vec3,
    travel_speed: f32,
}

impl Footwork {
    pub fn last(&self) -> Option<glam::DVec3> {
        self.last
    }
    pub fn step(
        &mut self,
        p: &mut BaseMotion,
        pos: glam::DVec3,
        yaw: f32,
        speed: f32,
        dt: f32,
        phase: Option<f32>,
    ) {
        use std::f32::consts::{PI, TAU};
        let last = self.last.replace(pos).unwrap_or(pos);
        let delta = (pos - last).as_vec3();
        // A position correction can span many short render frames. Reject
        // the tick displacement even when each visual delta looks plausible.
        let correction = phase.is_none() && speed >= 20.;
        if correction || !delta.is_finite() || delta.length_squared() > 1.44 {
            // Rebase on the first normal tick, which can still contain the
            // remaining fraction of the interpolation from a correction.
            self.last = None;
            self.contact = [None; 2];
            self.travel = glam::Vec3::ZERO;
            self.travel_speed = 0.;
            p.steps = [glam::Vec3::ZERO; 2];
            return;
        }
        let flat = delta.with_y(0.);
        let facing = glam::Quat::from_rotation_y(yaw);
        // A remote root moves across render frames even when the last pair
        // of packets reported no delta. Count the distance exactly once and
        // smooth only the speed used to cap cadence on fast strides.
        let speed = if phase.is_none() {
            let measured = (flat.length() / dt.max(0.0001)).min(12.);
            self.travel_speed += (measured - self.travel_speed) * (1. - (-dt * 10.).exp());
            self.travel_speed
        } else {
            speed
        };
        let cadence_speed = speed.max(0.2);
        let rate = stride_rate(cadence_speed, p.prone);
        if let Some(dir) = flat.try_normalize() {
            self.travel = self.travel.lerp(dir, 1. - (-16. * dt).exp());
        }
        // A reversal must pass through zero. Normalising a near-zero vector
        // used to move the swinging boot across its entire arc in one frame.
        let dir = facing.inverse() * self.travel;
        let radians_per_metre = rate / cadence_speed;
        p.phase = phase
            .unwrap_or(p.phase + flat.length() * radians_per_metre)
            .rem_euclid(TAU);
        // Keep a short, truly planted interval. Then transfer weight
        // through a heel/toe roll before lifting the returning boot.
        let running = p.sprint * (1. - p.crouch);
        let reach = (0.22 + 0.025 * running - 0.060 * p.crouch) * p.moving;
        let limit = reach * radians_per_metre;
        let extend = (0.045 + 0.047 * running) * p.moving;
        let braking = 2. * extend * radians_per_metre;
        for (i, foot) in p.steps.iter_mut().enumerate() {
            let a = (p.phase + PI * (i as f32 + 1.)).rem_euclid(TAU) - PI;
            let side = if i == 0 { 1. } else { -1. };
            let hip = glam::Vec3::X * (0.13 * side);
            let elapsed = (a.abs() - limit).max(0.);
            let extent = if elapsed < braking {
                let t = elapsed / braking;
                reach + extend * t * (2. - t)
            } else {
                let t = ((elapsed - braking) / (PI - limit - braking)).clamp(0., 1.);
                (reach + extend) * (t * PI * 0.5).cos()
            };
            // Walking includes double support. Sprinting has a short
            // flight, with the heel recovering just behind the knee.
            let lift = 1.68 - 0.57 * running;
            let t = ((a.abs() - lift) / (PI - lift)).clamp(0., 1.);
            let recovery = (t * PI * 0.5).sin().powi(2);
            let roll = (elapsed / 0.48).min(1.);
            let toe = (0.014 + 0.004 * running) * roll * roll * (3. - 2. * roll);
            let trailing = 0.094 * running * recovery * p.moving;
            let travel = -(a.signum() * extent + trailing) * dir;
            let mut target = travel.with_y((toe + recovery * (0.073 + 0.114 * running)) * p.moving);
            let Some(contact) = self.contact.get_mut(i) else {
                continue;
            };
            if a.abs() <= limit && speed > 0.1 && p.prone < 0.1 && delta.y.abs() < 0.05 {
                let at = hip - dir * (a / radians_per_metre.max(0.01));
                let anchor = contact.get_or_insert_with(|| pos + (facing * at).as_dvec3());
                target = (facing.inverse() * (*anchor - pos).as_vec3() - hip).with_y(0.);
                if target.length() > 0.42 {
                    *contact = None;
                    target = travel;
                }
            } else {
                *contact = None;
            }
            // Settle a stopped foot without snapping it to the opposite end
            // of its arc; narrow lateral steps so the boots cannot cross.
            target.x = target.x.clamp(-0.094, 0.094);
            *foot = if speed <= 0.1 {
                *foot * (-15. * dt).exp()
            } else {
                *foot + (target - *foot).clamp_length_max(10. * dt)
            };
        }
    }
}

/// A block supports the complete palm pair, even when approaching a corner.
pub fn palm_center(
    feet: glam::DVec3,
    forward: glam::DVec3,
    x: i32,
    top: i32,
    z: i32,
) -> glam::DVec3 {
    let edge = |from: f64, cell: i32, side: f64| {
        let inset = 0.15 + 0.28 * side.abs().min(1.);
        from.clamp(f64::from(cell) + inset, f64::from(cell) + 1. - inset)
    };
    glam::DVec3::new(
        edge(feet.x, x, forward.z),
        f64::from(top),
        edge(feet.z, z, forward.x),
    )
}
