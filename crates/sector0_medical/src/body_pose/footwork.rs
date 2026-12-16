//! The same distance-driven boot contacts run on the server and on
//! clients without a motion channel, and accept a first-person preview phase.
use super::{BaseMotion, gait::stride_rate};

/// Shape of one stride at a given distance from mid-stance. The
/// longitudinal axis points behind the walker, before yaw is applied.
#[derive(Clone, Copy)]
struct Tread {
    along: f32,
    lift: f32,
    roll: f32,
    planted: bool,
}

impl Tread {
    fn sample(phase: f32, sprint: f32, i: usize) -> Self {
        use super::gait::{HALF_SOLE, radians_per_block, touchdown};
        use std::f32::consts::{PI, TAU};
        let a = (phase + PI * (i as f32 + 1.)).rem_euclid(TAU) - PI;
        let rate = radians_per_block(sprint);
        let limit = touchdown(sprint);
        let reach = limit / rate;
        let q = a.abs().min(limit) / rate;
        // Hold the sole flat through the centre. Either edge can be the
        // pivot: moving the centre in an arc keeps that edge stationary.
        let t = ((q - 0.22) / (reach - 0.22)).clamp(0., 1.);
        let y = super::gait::toe_lift(sprint) * t * t * (3. - 2. * t);
        let shift = HALF_SOLE - (HALF_SOLE * HALF_SOLE - y * y).sqrt();
        // Leave the ground at the velocity of the plant, decelerate
        // briefly, then recover with continuous velocity at phase wrap.
        let u = (a.abs() - limit).max(0.) / (PI - limit);
        let recovery = u * u * (3. - 2. * u);
        // Brake the lifted foot before it pulls the hips, shoulders and
        // elbows down to the length limit of the trailing leg.
        let stop = (PI - limit) / rate * u * (1. - u).powi(9);
        let offset = (q - shift) * (u * PI * 0.5).cos() + stop;
        let lift = y
            + (0.044 + 0.103 * sprint) * recovery
            + (0.029 + 0.043 * sprint) * (u * PI).sin().powi(2);
        Self {
            along: offset * a.signum() + 0.075 * sprint * recovery,
            lift,
            roll: shift * a.signum(),
            planted: a.abs() <= limit,
        }
    }

    fn target(self, direction: glam::Vec3) -> glam::Vec3 {
        (-direction * self.along).with_y(self.lift)
    }
}

/// Resample the arc between authoritative packets. Blending the two foot
/// positions directly lifts planted heels where a packet spans toe-off.
pub fn stride_at(phase: f32, sprint: f32, direction: glam::Vec3) -> [glam::Vec3; 2] {
    [0, 1].map(|i| {
        let mut step = Tread::sample(phase, sprint, i).target(direction);
        step.x = step.x.clamp(-0.145, 0.145);
        step
    })
}

/// Decouples torso yaw from instantaneous look yaw (Java `ArticulatedPlayerRenderer` style):
/// small head glances turn only the neck; exceeding the stance deadzone smoothly turns the
/// body at a bounded angular rate (`340 deg/s` upright, `150 deg/s` prone) instead of sliding.
#[derive(Debug, Clone, Copy, Default)]
pub struct BodyYawState {
    pub body_yaw: f32,
    pub turn_shuffle_01: f32,
    initialized: bool,
}

impl BodyYawState {
    pub fn yaw_or(&self, fallback: f32) -> f32 {
        if self.initialized && self.body_yaw.is_finite() {
            self.body_yaw
        } else {
            fallback
        }
    }

    pub fn update(
        &mut self,
        look_yaw: f32,
        moving: f32,
        ads: f32,
        prone: f32,
        dt: f32,
    ) -> (f32, f32, f32) {
        use std::f32::consts::{PI, TAU};
        if !look_yaw.is_finite() {
            return (self.body_yaw, 0.0, 0.0);
        }
        if !self.initialized || dt <= 0.0 || dt > 0.5 {
            self.body_yaw = look_yaw;
            self.turn_shuffle_01 = 0.0;
            self.initialized = true;
            return (look_yaw, 0.0, 0.0);
        }
        let wrap = |a: f32| (a + PI).rem_euclid(TAU) - PI;
        let delta = wrap(look_yaw - self.body_yaw);
        let ads_w = if ads.is_finite() {
            ads.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let prone_w = if prone.is_finite() {
            prone.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let idle_deg = 38.0 * (1.0 - prone_w) + 25.0 * prone_w;
        let deadzone_deg: f32 = if moving > 0.20 {
            8.0
        } else {
            idle_deg + (4.0 - idle_deg) * ads_w
        };
        let deadzone = deadzone_deg.to_radians();
        let max_rate = (340.0_f32 * (1.0 - prone_w) + 150.0 * prone_w).to_radians();
        let mut turning = 0.0_f32;
        if moving > 0.20 {
            // While moving, smoothly align torso to look/travel heading without snapping.
            let step = (delta * (1.0 - (-11.0 * dt).exp())).clamp(-max_rate * dt, max_rate * dt);
            self.body_yaw = wrap(self.body_yaw + step);
        } else if delta.abs() > deadzone {
            let excess = delta - delta.signum() * deadzone;
            let step = (excess * (1.0 - (-14.0 * dt).exp()))
                .clamp(-max_rate * dt, max_rate * dt);
            let min_step = excess.signum() * (max_rate * 0.45 * dt).min(excess.abs());
            let applied = if step.abs() < min_step.abs() { min_step } else { step };
            self.body_yaw = wrap(self.body_yaw + applied);
            turning = (delta.abs() / (75.0_f32).to_radians()).clamp(0.25, 1.0);
        }
        self.turn_shuffle_01 += (turning - self.turn_shuffle_01) * (1.0 - (-12.0 * dt).exp());
        let head_yaw_rel = wrap(look_yaw - self.body_yaw).clamp(-1.15, 1.15);
        (self.body_yaw, head_yaw_rel, self.turn_shuffle_01)
    }
}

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
        use std::f32::consts::TAU;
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
        // smooth only the speed used for stopping and crawling.
        let speed = if phase.is_none() {
            let measured = (flat.length() / dt.max(0.0001)).min(12.);
            self.travel_speed += (measured - self.travel_speed) * (1. - (-dt * 10.).exp());
            self.travel_speed
        } else {
            speed
        };
        let cadence_speed = speed.max(0.2);
        if let Some(dir) = flat.try_normalize() {
            let blend = 1. - (-16. * dt).exp();
            if self.travel.length_squared() > 0.04 && self.travel.dot(dir) > -0.65 {
                // Keep curved turns on the horizontal circle at the smoothed magnitude
                // so starting from rest never snaps while curved running turns never stall.
                let cur_len = self.travel.length();
                let next_len = cur_len + (1.0 - cur_len) * blend;
                let next = self.travel.lerp(dir, blend);
                self.travel = next.try_normalize().unwrap_or(dir) * next_len;
            } else {
                // Pure 180-deg reversal still passes smoothly through zero without snapping boots.
                self.travel = self.travel.lerp(dir, blend);
            }
        }
        // A reversal must pass through zero. Normalising a near-zero vector
        // used to move the swinging boot across its entire arc in one frame.
        let dir = facing.inverse() * self.travel;
        // Smooth the visual direction through reversals, never the path
        // length. Two movements coalesced into a tick are still two movements.
        let running = p.sprint * (1. - p.crouch);
        let per_block = super::gait::radians_per_block(running);
        let crawl = stride_rate(cadence_speed, 1.) / cadence_speed;
        let radians_per_metre = per_block + (crawl - per_block) * p.prone;
        p.phase = phase
            .unwrap_or(p.phase + flat.length() * radians_per_metre)
            .rem_euclid(TAU);
        for (i, foot) in p.steps.iter_mut().enumerate() {
            let boot = Tread::sample(p.phase, running, i);
            let scale = p.moving * (1. - p.crouch * 0.28);
            let mut target = boot.target(dir) * scale;
            let hip = glam::Vec3::X * (0.13 * if i == 0 { 1. } else { -1. });
            let contact = &mut self.contact[i];
            if boot.planted && speed > 0.1 && p.prone < 0.1 && delta.y.abs() < 0.05 {
                let pivot = dir * (boot.roll * scale);
                let at = hip + (target - pivot).with_y(0.);
                let anchor = contact.get_or_insert_with(|| pos + (facing * at).as_dvec3());
                let locked = facing.inverse() * (*anchor - pos).as_vec3() - hip + pivot;
                // A turn or change of gait can move the anchor out of reach.
                if (locked - target).with_y(0.).length_squared() < 0.045_f32.powi(2)
                    && locked.with_y(0.).length() < 0.485
                {
                    target = locked.with_y(target.y);
                } else {
                    *contact = None;
                }
            } else {
                *contact = None;
            }
            // Settle a stopped foot without snapping it to the opposite end
            // of its arc; keep lateral steps inside hip width without locking curved runs.
            target.x = target.x.clamp(-0.145, 0.145);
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

#[cfg(test)]
mod yaw_and_turn_tests {
    use super::*;

    #[test]
    fn body_yaw_deadzone_prevents_sliding_and_caps_spin_speed() {
        let mut st = BodyYawState::default();
        let (b0, h0, _) = st.update(0.0, 0.0, 0.0, 0.0, 0.016);
        assert_eq!((b0, h0), (0.0, 0.0));
        // Small 20 deg glance stays in head-only deadzone (torso does NOT slide).
        let (b1, h1, s1) = st.update(20.0_f32.to_radians(), 0.0, 0.0, 0.0, 0.016);
        assert!(b1.abs() < 1e-4, "body slid on 20 deg glance: {b1}");
        assert!((h1 - 20.0_f32.to_radians()).abs() < 1e-3);
        assert!(s1 < 0.01);
        // Sudden 180 deg flick in prone cannot teleport torso in 1 frame.
        let (b2, _, _) = st.update(std::f32::consts::PI, 0.0, 0.0, 1.0, 0.05);
        assert!(b2.abs() < 20.0_f32.to_radians(), "prone spun too fast: {b2}");
    }

    #[test]
    fn ads_tightens_yaw_deadzone_smoothly_to_four_degrees() {
        let mut st = BodyYawState::default();
        st.update(0.0, 0.0, 1.0, 0.0, 0.016);
        // 3 deg glance stays inside the 4 deg ADS deadzone (head-only, torso still).
        let (b_small, h_small, s_small) = st.update(3.0_f32.to_radians(), 0.0, 1.0, 0.0, 0.016);
        assert!(b_small.abs() < 1e-4, "body slid on 3 deg ADS glance: {b_small}");
        assert!((h_small - 3.0_f32.to_radians()).abs() < 1e-3);
        assert!(s_small < 0.01);

        // 10 deg glance exceeds the 4 deg ADS deadzone and smoothly turns body into alignment.
        let target = 10.0_f32.to_radians();
        let (b_step, _, _) = st.update(target, 0.0, 1.0, 0.0, 0.016);
        assert!(b_step > 0.001, "body failed to track 10 deg ADS aim: {b_step}");
        assert!(b_step < target, "body snapped past target in 1 frame: {b_step}");
        for _ in 0..40 {
            st.update(target, 0.0, 1.0, 0.0, 0.016);
        }
        let residual = (target - st.body_yaw).abs().to_degrees();
        assert!(
            (residual - 4.0).abs() < 0.25,
            "ADS body yaw should settle at 4 deg deadzone edge, got {residual:.3} deg"
        );

        // Entering ADS from a 20 deg hipfire glance tightens smoothly with zero 1-frame snap.
        let mut blend = BodyYawState::default();
        blend.update(0.0, 0.0, 0.0, 0.0, 0.016);
        let glance = 20.0_f32.to_radians();
        let (b_hip, _, _) = blend.update(glance, 0.0, 0.0, 0.0, 0.016);
        assert!(b_hip.abs() < 1e-4);
        let mut prev = b_hip;
        for step in 1..=20 {
            let ads = (step as f32 / 12.0).min(1.0);
            let (cur, _, _) = blend.update(glance, 0.0, ads, 0.0, 0.016);
            assert!(
                (cur - prev).abs() <= (340.0_f32 * 0.016).to_radians() + 1e-4,
                "ADS entry snapped at step={step}: {prev} -> {cur}"
            );
            prev = cur;
        }
        assert!(
            (glance - blend.body_yaw).abs().to_degrees() < 6.0,
            "body failed to tighten during ADS entry: remaining={:.2} deg",
            (glance - blend.body_yaw).abs().to_degrees()
        );
    }
}
