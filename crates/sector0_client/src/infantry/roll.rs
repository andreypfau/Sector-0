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

    pub fn rotation(self) -> Quat {
        self.turn().rotation
    }
    pub fn arch(self) -> f32 {
        (std::f32::consts::PI * self.progress()).sin()
    }
    pub fn camera(self, crouching: bool) -> (Quat, f32) {
        let arch = self.arch();
        let tilt = if self.lateral() {
            Quat::from_rotation_x(-arch * if self.prone { 0.096 } else { 0.244 })
        } else {
            Quat::from_rotation_z(arch * if self.side < 0. { 0.384 } else { -0.384 })
        };
        (
            self.rotation() * tilt,
            arch * if self.prone {
                0.09
            } else if crouching {
                -0.56
            } else {
                -0.84
            },
        )
    }
    pub fn velocity(self) -> Option<Vec3> {
        let t = self.elapsed / 0.34;
        if t >= 1. {
            return None;
        }
        let speed = if self.prone { 4.5 } else { 5.4 };
        Some(self.world * (speed / 20.) * (0.35 + 0.65 * (t * std::f32::consts::PI).sin()))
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
}
