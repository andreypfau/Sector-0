use glam::{Quat, Vec3};
use sector0_protocol::messages::{BODY_FLAG_ROLL_PRONE, BODY_FLAG_ROLLING, PlayerBodyAnimSyncMsg};

/// One timed movement, in the coordinate system of its starting view.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Roll {
    pub world: Vec3,
    pub prone: bool,
    pub elapsed: f32,
    pub side: f32,
    pub forward: f32,
}

impl Roll {
    pub const DURATION: f32 = 0.55;

    pub fn from_input(facing: Vec3, mut side: f32, mut forward: f32, prone: bool) -> Self {
        if prone {
            side = if side < 0. { -1. } else { 1. };
            forward = 0.;
        } else if side == 0. && forward == 0. {
            side = 0.35;
            forward = 1.;
        }
        let world = (facing * forward + facing.cross(Vec3::Y) * side).normalize_or_zero();
        Self {
            world,
            prone,
            elapsed: 0.,
            side,
            forward,
        }
    }

    pub fn receive(slot: &mut Option<Self>, msg: &PlayerBodyAnimSyncMsg, facing: Vec3) {
        if msg.locomotion_flags & BODY_FLAG_ROLLING == 0 {
            return;
        }
        let world = Vec3::new(f32::from(msg.roll_dir_x_q), 0., f32::from(msg.roll_dir_z_q))
            .normalize_or_zero();
        let elapsed = f32::from(msg.roll_progress_q) / 255. * Self::DURATION;
        if let Some(active) = slot {
            // Heartbeats are sparse. Do not rewind the pose or replay its impulse.
            active.elapsed = active.elapsed.max(elapsed);
        } else {
            let mut r = Self::from_input(
                facing,
                world.dot(facing.cross(Vec3::Y)),
                world.dot(facing),
                msg.locomotion_flags & BODY_FLAG_ROLL_PRONE != 0,
            );
            r.elapsed = elapsed;
            *slot = Some(r);
        }
    }

    pub fn advance(slot: &mut Option<Self>, dt: f32) {
        if let Some(r) = slot {
            r.elapsed += dt;
            if r.elapsed >= Self::DURATION {
                *slot = None;
            }
        }
    }

    pub fn progress(self) -> f32 {
        (self.elapsed / Self::DURATION).clamp(0., 1.)
    }
    pub fn lateral(self) -> bool {
        self.prone || self.side.abs() > self.forward.abs() * 1.25
    }
    pub fn turn(self) -> sector0_medical::body_pose::locomotion::Turn {
        sector0_medical::body_pose::locomotion::Turn::from_local(
            self.progress(),
            self.prone,
            self.side,
            self.forward,
        )
    }

    pub fn arch(self) -> f32 {
        (std::f32::consts::PI * self.progress()).sin()
    }
    pub fn camera(self, crouching: bool) -> (Quat, f32) {
        let (pitch, bank, dip) = sector0_medical::body_pose::locomotion::roll_view_directed(
            self.progress(),
            self.prone,
            crouching,
            self.lateral(),
            self.forward,
            self.side,
        );
        (
            Quat::from_rotation_x(pitch) * Quat::from_rotation_z(bank),
            dip,
        )
    }
    pub fn velocity(self) -> Option<Vec3> {
        let speed = sector0_medical::body_pose::locomotion::roll_speed(self.elapsed, self.prone)?;
        Some(self.world * (speed / 20.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prone_caps_lock_uses_only_strafe_and_defaults_right() {
        for forward in [Vec3::Z, Vec3::NEG_X] {
            for lateral in [0., 1., -1.] {
                let r = Roll::from_input(forward, lateral, 1., true);
                assert!(r.world.abs_diff_eq(
                    forward.cross(Vec3::Y) * if lateral < 0. { -1. } else { 1. },
                    0.0001
                ));
                assert!(r.lateral());
                assert_eq!(r.world.y, 0.);
            }
            assert!(Roll::from_input(forward, 0., 0., false).world.dot(forward) > 0.92);
            assert!(Roll::from_input(forward, 0., -1., false).world.dot(forward) < -0.99);
        }
    }

    #[test]
    fn camera_spins_360_with_opposite_signs_for_forward_backward_and_left_right() {
        let mut fwd = Roll::from_input(Vec3::NEG_Z, 0.0, 1.0, false);
        let mut bwd = Roll::from_input(Vec3::NEG_Z, 0.0, -1.0, false);
        fwd.elapsed = Roll::DURATION * 0.25;
        bwd.elapsed = Roll::DURATION * 0.25;
        let (q_fwd_25, _) = fwd.camera(false);
        let (q_bwd_25, _) = bwd.camera(false);
        // Forward roll pitches nose down (-Y); backward roll pitches nose up (+Y).
        let fwd_look_y = (q_fwd_25 * Vec3::NEG_Z).y;
        let bwd_look_y = (q_bwd_25 * Vec3::NEG_Z).y;
        assert!(
            fwd_look_y < -0.5 && bwd_look_y > 0.5,
            "opposite pitch signs expected: fwd={fwd_look_y}, bwd={bwd_look_y}"
        );
        // Both pass cleanly through full 180-degree inversion at midpoint and return upright at end.
        fwd.elapsed = Roll::DURATION * 0.50;
        bwd.elapsed = Roll::DURATION * 0.50;
        assert!((fwd.camera(false).0 * Vec3::Y).y < -0.9);
        assert!((bwd.camera(false).0 * Vec3::Y).y < -0.9);
        fwd.elapsed = Roll::DURATION;
        bwd.elapsed = Roll::DURATION;
        assert!((fwd.camera(false).0 * Vec3::Y).y > 0.99);
        assert!((bwd.camera(false).0 * Vec3::Y).y > 0.99);

        // Lateral standing and prone rolls spin 360 degrees with opposite bank signs for left vs right.
        for prone in [false, true] {
            let mut left = Roll::from_input(Vec3::NEG_Z, -1.0, 0.0, prone);
            let mut right = Roll::from_input(Vec3::NEG_Z, 1.0, 0.0, prone);
            left.elapsed = Roll::DURATION * 0.25;
            right.elapsed = Roll::DURATION * 0.25;
            let left_right_y = (left.camera(false).0 * Vec3::X).y;
            let right_right_y = (right.camera(false).0 * Vec3::X).y;
            assert!(
                left_right_y > 0.5 && right_right_y < -0.5,
                "prone={prone}: opposite bank signs expected: left={left_right_y}, right={right_right_y}"
            );
            left.elapsed = Roll::DURATION * 0.50;
            right.elapsed = Roll::DURATION * 0.50;
            assert!((left.camera(false).0 * Vec3::Y).y < -0.9);
            assert!((right.camera(false).0 * Vec3::Y).y < -0.9);
            left.elapsed = Roll::DURATION;
            right.elapsed = Roll::DURATION;
            assert!((left.camera(false).0 * Vec3::Y).y > 0.99);
            assert!((right.camera(false).0 * Vec3::Y).y > 0.99);
        }
    }
}
