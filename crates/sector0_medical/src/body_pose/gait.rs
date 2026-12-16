//! Shared stride timing for the view, body pose, footsteps and snow contacts.
use glam::{DVec3, Vec3};
use std::f32::consts::{PI, TAU};

// Distances between opposite contacts. A 0.75-block leg cannot cover
// the old 1.57-block walking step, even with both knees straight.
const WALK_STEP: f32 = 1.06;
const RUN_STEP: f32 = 1.32;
pub const WALK_PHASE: f32 = 4.3 * PI / WALK_STEP;
pub const RUN_PHASE: f32 = 5.61 * PI / RUN_STEP;
pub const CRAWL_PHASE: f32 = 2.90;
pub const HALF_STANCE: f32 = 0.13;
pub(super) const HALF_SOLE: f32 = 0.125;

pub fn radians_per_block(sprint: f32) -> f32 {
    PI / (WALK_STEP + (RUN_STEP - WALK_STEP) * sprint.clamp(0., 1.))
}

/// Lead angle from heel strike to mid-stance. A walk always has
/// support. Running has a shorter contact and an airborne interval.
pub fn touchdown(sprint: f32) -> f32 {
    PI * (0.50 - 0.17 * sprint.clamp(0., 1.))
}

/// Vertical distance travelled by the centre of the sole around its toe
/// pivot. Keep a little extra knee clearance while blending into a run.
pub(super) fn toe_lift(sprint: f32) -> f32 {
    0.112 - 0.029 * sprint.clamp(0., 1.).powi(2)
}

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
    // The local view has no packet cadence. Infer the stride from the
    // continuous ground speed, capped for exceptional movement.
    let sprint = ((speed - 4.3) / (5.61 - 4.3)).clamp(0., 1.);
    let upright = (speed * radians_per_block(sprint)).min(RUN_PHASE);
    let weight = prone.clamp(0., 1.);
    upright * (1. - weight) + (speed * 2.5).min(CRAWL_PHASE) * weight
}

/// Vertical eye travel in blocks and orientation in degrees, on the same
/// continuous stride phase as the player's feet.
pub fn stride_view(phase: f32, moving: f32, run: f32) -> (f32, f32, f32) {
    if !phase.is_finite() || !moving.is_finite() || !run.is_finite() {
        return (0., 0., 0.);
    }
    const VIEW_BOB_SCALE: f32 = 0.60;
    let dy = -(2. * phase).cos() * (0.011 + 0.013 * run) * moving * VIEW_BOB_SCALE;
    let pitch = (2. * phase - 0.25).sin() * (0.11 + 0.18 * run) * moving * VIEW_BOB_SCALE;
    let roll = phase.sin() * (0.30 + 0.44 * run) * moving * VIEW_BOB_SCALE;
    (dy, pitch, roll)
}

/// Empty right hand in the first-person torso frame. The shoulder travels
/// with the body. The forearm follows most of the eye dip instead of rising
/// against it and doubling the impact on screen. Retreat before the elbow
/// reaches full extension, leaving room for a turn or a landing.
pub fn free_wrist_offset(phase: f32, moving: f32, run: f32) -> Vec3 {
    let rest = Vec3::new(0.285, -0.212, -0.350);
    if !phase.is_finite() || !moving.is_finite() || !run.is_finite() {
        return rest;
    }
    let moving = moving.clamp(0., 1.);
    let run = run.clamp(0., 1.);
    let drive = (phase - 0.10).sin() * moving;
    let recovery = (phase - 0.46).sin() * moving;
    let (dip, _, _) = stride_view(phase - 0.08, moving, run);
    let walk = rest + Vec3::new(0.008 * recovery, 0.010 * recovery, -0.013 * drive);
    let sprint = Vec3::new(
        0.321 - 0.009 * recovery,
        -0.226 + 0.023 * recovery,
        -0.499 - 0.027 * drive,
    );
    walk.lerp(sprint, run) + Vec3::Y * (0.73 * dip)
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
    sprint: f32,
}

impl Stride {
    pub fn phase(&self) -> f32 {
        self.phase
    }

    /// Heading in radians from +Z towards +X. Interpolate the actual contact
    /// inside the tick. Repeated samples and corrections never catch up in bursts.
    pub fn advance(&mut self, pos: DVec3, yaw: f32, dt: f32) -> Option<Contact> {
        self.sample(pos, yaw, dt, None)
    }

    /// The authoritative pose already accounts for sprint blending and
    /// batched position updates. Reuse its phase instead of estimating
    /// sprint from a single tick of travel.
    pub fn sample(
        &mut self,
        pos: DVec3,
        yaw: f32,
        dt: f32,
        clock: Option<(f32, f32)>,
    ) -> Option<Contact> {
        if !pos.is_finite() || !yaw.is_finite() || !dt.is_finite() || dt <= 0. {
            *self = Self::default();
            return None;
        }
        let anchor = *self.anchor.get_or_insert(pos);
        let before = self.phase;
        let old_lead = touchdown(self.sprint);
        if let Some((phase, sprint)) = clock {
            self.phase = phase;
            self.sprint = sprint;
        }
        let last = self.last.replace(pos)?;
        let delta = pos - last;
        let horizontal = delta.with_y(0.);
        let dist = horizontal.length() as f32;
        let speed = dist / dt;
        if delta.length_squared() > 1.44 || speed >= 20. {
            self.anchor = Some(pos);
            if clock.is_none() {
                self.phase = 0.;
            }
            return None;
        }
        if speed < 0.08 {
            return None;
        }
        if clock.is_none() {
            self.sprint = 0.;
            self.phase = (before + dist * radians_per_block(0.)).rem_euclid(TAU);
        }
        let lead = touchdown(self.sprint);
        let increment = (self.phase - before).rem_euclid(TAU) + lead - old_lead;
        let until = PI - (before + old_lead).rem_euclid(PI);
        if increment >= PI || until > increment {
            return None;
        }
        let right = (before + until + old_lead).cos() > 0.;
        let yaw = yaw.sin().atan2(yaw.cos());
        let side = DVec3::new(-f64::from(yaw.cos()), 0., f64::from(yaw.sin()));
        let root = last.lerp(pos, f64::from(until / increment));
        let reach = lead / radians_per_block(self.sprint);
        // Compare interpolated strike positions, not the end of the
        // latest packet. Jitter inside a single stance cannot stamp again.
        if (root - anchor).with_y(0.).length_squared() < f64::from(0.9 * reach).powi(2) {
            return None;
        }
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
    fn stride_view_is_softened_by_forty_percent_while_stride_rate_stays_intact() {
        assert!((stride_rate(4.3, 0.) - WALK_PHASE).abs() < 1e-4);
        assert!((stride_rate(5.61, 0.) - RUN_PHASE).abs() < 1e-4);
        assert!((stride_rate(2.0, 1.) - CRAWL_PHASE).abs() < 1e-4);

        let (walk_dy, _, _) = stride_view(0., 1., 0.);
        let (_, _, walk_roll) = stride_view(std::f32::consts::FRAC_PI_2, 1., 0.);
        let (_, walk_pitch, _) = stride_view(0.125 + std::f32::consts::FRAC_PI_4, 1., 0.);
        assert!((walk_dy.abs() - 0.011 * 0.60).abs() < 1e-5, "walk_dy={walk_dy}");
        assert!((walk_pitch.abs() - 0.11 * 0.60).abs() < 1e-5, "walk_pitch={walk_pitch}");
        assert!((walk_roll.abs() - 0.30 * 0.60).abs() < 1e-5, "walk_roll={walk_roll}");

        let (run_dy, _, _) = stride_view(0., 1., 1.);
        let (_, _, run_roll) = stride_view(std::f32::consts::FRAC_PI_2, 1., 1.);
        let (_, run_pitch, _) = stride_view(0.125 + std::f32::consts::FRAC_PI_4, 1., 1.);
        assert!((run_dy.abs() - 0.024 * 0.60).abs() < 1e-5, "run_dy={run_dy}");
        assert!((run_pitch.abs() - 0.29 * 0.60).abs() < 1e-5, "run_pitch={run_pitch}");
        assert!((run_roll.abs() - 0.74 * 0.60).abs() < 1e-5, "run_roll={run_roll}");

        assert_eq!(stride_view(f32::NAN, 1., 0.), (0., 0., 0.));
    }

    #[test]
    fn free_wrist_stays_readable_without_double_bob_or_elbow_snap() {
        use crate::body_pose::{BaseMotion, footwork::stride_at, locomotion::articulate};
        use glam::{Quat, Vec2};
        for slim in [false, true] {
            for run in [0., 0.5, 1.] {
                let rear = 0.39 + 0.07 * run;
                let mut lo = Vec2::splat(f32::INFINITY);
                let mut hi = -lo;
                let mut elbow = Vec3::ZERO;
                let mut velocity = Vec3::ZERO;
                let mut spike = 0_f32;
                for i in 0..=122 {
                    let phase = i as f32 * TAU / 120.;
                    let pose = BaseMotion {
                        slim,
                        moving: 1.,
                        sprint: run,
                        phase,
                        steps: stride_at(phase, run, Vec3::NEG_Z),
                        free_hand: Some(
                            Vec3::new(0., 1.62, -rear) + free_wrist_offset(phase, 1., run),
                        ),
                        ..Default::default()
                    };
                    let bones = articulate(pose, None, None);
                    let (dy, pitch, roll) = stride_view(phase, 1., run);
                    let eye = Quat::from_rotation_x(-pitch.to_radians())
                        * Quat::from_rotation_z(roll.to_radians());
                    let wrist = eye.inverse()
                        * (bones[7].w_axis.truncate() - Vec3::new(0., 1.62 + dy, -rear));
                    assert!(wrist.z < -0.26);
                    let screen = wrist.truncate() / (-wrist.z * 35_f32.to_radians().tan());
                    lo = lo.min(screen);
                    hi = hi.max(screen);
                    let arm = bones[6].w_axis.truncate();
                    if i >= 2 {
                        spike = spike.max((arm - elbow - velocity).length());
                    }
                    velocity = arm - elbow;
                    elbow = arm;
                }
                let span = hi - lo;
                assert!(
                    span.y > 0.035 && span.max_element() < 0.24,
                    "run={run} {span}"
                );
                if run == 0. {
                    assert!(span.x < 0.05, "walk sway {span}");
                }
                assert!(spike < 0.005, "run={run} elbow {spike}");
            }
        }
    }

    #[test]
    fn observer_wrist_eases_across_the_change_of_support() {
        use crate::body_pose::{BaseMotion, footwork::stride_at};
        for run in [0., 0.5, 1.] {
            for dir in [Vec3::NEG_Z, Vec3::Z] {
                let mut last = Vec3::ZERO;
                let mut velocity = Vec3::ZERO;
                let mut peak = 0_f32;
                for i in 0..=122 {
                    let phase = i as f32 * TAU / 120.;
                    let pose = BaseMotion {
                        moving: 1.,
                        sprint: run,
                        phase,
                        steps: stride_at(phase, run, dir),
                        ..Default::default()
                    };
                    let wrist = pose.solve(None)[7].w_axis.truncate();
                    if i >= 2 {
                        peak = peak.max((wrist - last - velocity).length());
                    }
                    velocity = wrist - last;
                    last = wrist;
                }
                assert!(peak < 0.0045, "run={run} {dir} spike={peak}");
            }
        }
    }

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
        assert_eq!(slow.len(), 16);
        assert!(
            slow.windows(2)
                .all(|p| ((p[1].sole.z - p[0].sole.z) - 1.06).abs() < 0.001)
        );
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
    fn snow_marks_follow_the_same_boot_as_the_sprint_pose() {
        let mut stride = Stride::default();
        let mut marks = Vec::new();
        let mut distance = 0_f32;
        for i in 0..=96 {
            let at = DVec3::Z * f64::from(distance);
            let phase = (distance * radians_per_block(1.)).rem_euclid(TAU);
            if let Some(contact) = stride.sample(at, 0., 0.05, Some((phase, 1.))) {
                marks.push(contact);
            }
            distance += [0.28, 0., 0.56][i % 3];
        }
        assert_eq!(marks.len(), 20);
        for (i, foot) in marks.into_iter().enumerate() {
            let z = (i + 1) as f64 * 1.32;
            assert_eq!(foot.right, i % 2 == 1);
            assert!(
                (foot.sole.z - z).abs() < 0.001,
                "{} expected {z}",
                foot.sole
            );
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
