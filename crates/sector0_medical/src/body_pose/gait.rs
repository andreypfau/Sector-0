//! Shared stride timing for the view, body pose, footsteps and snow contacts.
use glam::DVec3;
use std::f32::consts::{PI, TAU};

pub const WALK_PHASE: f32 = 8.6;
const PHASE_PER_BLOCK: f32 = WALK_PHASE / 4.3;
pub const RUN_PHASE: f32 = 11.6;
pub const CRAWL_PHASE: f32 = 2.90;
pub const TOUCHDOWN: f32 = 0.44;
pub const HALF_STANCE: f32 = 0.13;

/// Motion intensity for the shared rig and the predicted first-person camera.
/// A player at full crawl speed still transfers weight between both arms.
pub fn strength(speed: f32, prone: f32) -> f32 {
    if !speed.is_finite() || !prone.is_finite() {
        return 0.;
    }
    (speed / (3.15 - prone.clamp(0., 1.) * 2.45)).clamp(0., 1.)
}

pub fn stride_rate(speed: f32, prone: f32) -> f32 {
    if !speed.is_finite() || speed <= 0. || !prone.is_finite() {
        return 0.;
    }
    let upright = (speed * PHASE_PER_BLOCK).min(RUN_PHASE);
    upright + ((speed * 2.5).min(CRAWL_PHASE) - upright) * prone.clamp(0., 1.)
}

#[derive(Clone, Copy, Debug)]
pub struct Contact {
    pub sole: DVec3,
    pub yaw: f32,
    pub right: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Stride {
    last: Option<DVec3>,
    anchor: Option<DVec3>,
    phase: f32,
}

impl Stride {
    pub fn phase(&self) -> f32 {
        self.phase
    }

    /// Heading in radians from +Z towards +X. Interpolate the actual contact
    /// inside the tick. Repeated samples and corrections never catch up in bursts.
    pub fn advance(&mut self, pos: DVec3, yaw: f32, dt: f32) -> Option<Contact> {
        if !pos.is_finite() || !yaw.is_finite() || !dt.is_finite() || dt <= 0. {
            *self = Self::default();
            return None;
        }
        let anchor = *self.anchor.get_or_insert(pos);
        let last = self.last.replace(pos)?;
        let delta = pos - last;
        let horizontal = delta.with_y(0.);
        let dist = horizontal.length() as f32;
        let speed = dist / dt;
        if delta.length_squared() > 1.44 || speed >= 20. {
            self.anchor = Some(pos);
            self.phase = 0.;
            return None;
        }
        if speed < 0.08 {
            return None;
        }
        let before = self.phase;
        // A server tick can contain two movement packets followed by an
        // empty tick. The display's instantaneous speed limit would discard
        // some of that distance. Integrate the completed path instead.
        let increment = dist * PHASE_PER_BLOCK;
        self.phase = (before + increment).rem_euclid(TAU);
        let until = PI - (before + TOUCHDOWN).rem_euclid(PI);
        if until > increment || (pos - anchor).with_y(0.).length_squared() < 0.16 {
            return None;
        }
        let right = (before + until + TOUCHDOWN).cos() > 0.;
        let yaw = yaw.sin().atan2(yaw.cos());
        let side = DVec3::new(-f64::from(yaw.cos()), 0., f64::from(yaw.sin()));
        let root = last.lerp(pos, f64::from(until / increment));
        let reach = TOUCHDOWN / PHASE_PER_BLOCK;
        let offset = horizontal.normalize_or_zero() * f64::from(reach);
        let sole = root + offset + side * f64::from(if right { HALF_STANCE } else { -HALF_STANCE });
        self.anchor = Some(root);
        Some(Contact { sole, yaw, right })
    }
}

/// Highest collision surface directly under the sample. Empty parts of a
/// tread must not inherit the height of a box on the other side of the block.
pub fn sole_height(x: f32, z: f32, boxes: impl IntoIterator<Item = ([f32; 3], [f32; 3])>) -> f32 {
    boxes
        .into_iter()
        .filter_map(|([min_x, _, min_z], [max_x, top, max_z])| {
            (x >= min_x && x < max_x && z >= min_z && z < max_z && top.is_finite()).then_some(top)
        })
        .fold(0., f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec3;

    #[test]
    fn exact_sole_rejects_empty_half_and_selects_the_tread_below_it() {
        let full = ([0., 0., 0.], [1., 0.5, 1.]);
        let back = ([0., 0.5, 0.5], [1., 1., 1.]);
        assert_eq!(sole_height(0.5, 0.45, [full, back]), 0.5);
        assert_eq!(sole_height(0.5, 0.55, [full, back]), 1.);
        assert_eq!(sole_height(0.5, 0.4, [back]), 0.);
    }
    #[test]
    fn same_touchdowns_at_different_sampling_rates() {
        let run = |fps: usize| {
            let mut w = Stride::default();
            let dt = 1. / fps as f64;
            (0..=4 * fps)
                .filter_map(|i| w.advance(DVec3::new(1.5, 3., 4.3 * i as f64 * dt), 0., dt as f32))
                .collect::<Vec<_>>()
        };
        let slow = run(20);
        assert_eq!(slow.len(), 11);
        assert!(slow.windows(2).all(|p| p[0].right != p[1].right));
        for fps in [30, 60, 144] {
            let fast = run(fps);
            assert_eq!(slow.len(), fast.len());
            for (a, b) in slow.iter().zip(fast) {
                assert_eq!(a.right, b.right);
                assert!(a.sole.distance(b.sole) < 0.001);
                assert!(((a.sole.x - 1.5).abs() - 0.13).abs() < 0.001);
            }
        }
    }

    #[test]
    fn packet_coalescing_does_not_stretch_the_distance_between_steps() {
        let run = |batch: bool| {
            let mut stride = Stride::default();
            (0..=80)
                .filter_map(|i| {
                    let received = if batch && i % 4 == 1 { i - 1 } else { i };
                    stride.advance(DVec3::Z * (f64::from(received) * 0.215), 0., 0.05)
                })
                .collect::<Vec<_>>()
        };
        let single = run(false);
        let coalesced = run(true);
        assert_eq!(single.len(), coalesced.len());
        for (a, b) in single.iter().zip(coalesced) {
            assert!(a.sole.distance(b.sole) < 0.001);
            assert_eq!(a.right, b.right);
        }
    }

    #[test]
    fn teleport_foot_jitter_and_invalid_pose_leave_no_stamps() {
        let mut w = Stride::default();
        for i in 0..200 {
            let x = if i % 2 == 0 { 0.02 } else { -0.02 };
            assert!(w.advance(DVec3::X * x, 0., 0.05).is_none());
        }
        assert!(w.advance(DVec3::X * 33., 0., 0.05).is_none());
        assert!(w.advance(DVec3::NAN, 0., 0.05).is_none());
        assert!(w.advance(DVec3::X * -20., 0., 0.05).is_none());
    }
}
