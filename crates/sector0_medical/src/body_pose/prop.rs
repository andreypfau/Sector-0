//! Shared timing and local two-hand contacts. Camera geometry and the
//! third person skeleton sample the same object and spoon path.
use super::{BaseMotion, Frames, limb, supported_limb};
use glam::{EulerRot, Mat4, Quat, Vec3};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provision {
    Meal,
    Water,
    Syringe,
}

impl Provision {
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "mre_ration" => Some(Self::Meal),
            "canteen_water" => Some(Self::Water),
            "morphine_syringe" => Some(Self::Syringe),
            _ => None,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Meal => "mre_ration",
            Self::Water => "canteen_water",
            Self::Syringe => "morphine_syringe",
        }
    }
    pub fn duration(self) -> f32 {
        match self {
            Self::Meal => 2.7,
            Self::Water => 2.15,
            Self::Syringe => 1.9,
        }
    }
    pub fn contact(self) -> f32 {
        match self {
            Self::Meal => 1.51,
            Self::Water => 1.09,
            Self::Syringe => 1.04,
        }
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

// Coordinates in the baked ration model (Bedrock X already mirrored).
// The mouth of the pouch spans x = ±1.96 and z = ±0.54 at y = 5.2.
const BOWL: Vec3 = Vec3::new(0.62, 2.29, -0.05);
const HANDLE: Vec3 = Vec3::new(0.62, 4.61, -0.03);
const PORTION: Vec3 = Vec3::new(0., 1.28, 0.);
const UNITS: f32 = 32.;

pub struct Scoop {
    pub spoon: Mat4,
    pub food: Mat4,
    hand: Vec3,
}

pub fn scoop(t: f32) -> Scoop {
    let ramp = |a: f32, b: f32| smooth((t - a) / (b - a));
    let grasp = ramp(0.54, 0.81);
    let dip = ramp(0.80, 0.95);
    let up = ramp(0.97, 1.26);
    let turn = ramp(1.235, 1.48);
    let bite = ramp(1.26, 1.55);
    let return_hand = ramp(1.63, 2.19);
    let unfold = ramp(0.51, 0.77);
    let bowl = Vec3::new(
        0.34 - 0.45 * dip,
        2.32 + 0.50 * unfold - 0.88 * dip + 4.62 * up,
        0.,
    ) + Vec3::new(1.93, -0.10, 5.1) * bite
        + Vec3::new(2.92, -2.57, -3.92) * return_hand;
    // Approach the rim from the side so the forearm doesn't hide the spoon.
    let angle = -0.42 * unfold - 0.75 * ramp(1.075, 1.255) - 0.36 * turn - 0.34 * return_hand;
    let rotation = Quat::from_rotation_z(angle) * Quat::from_rotation_x(0.22 * turn);
    let scale = Vec3::new(1.34, 1.02 + 0.96 * unfold, 1.32);
    let spoon = Mat4::from_scale_rotation_translation(scale, rotation, bowl / UNITS)
        * Mat4::from_translation(-BOWL / UNITS);
    let held = spoon.transform_point3(HANDLE / UNITS);
    let hand = Vec3::new(3.43, 5.05, 0.58).lerp(held * UNITS, grasp) / UNITS;
    // Keep the portion small enough to fit inside the pouch, then carry
    // it on the spoon until the bite. Never rewind it through a side wall.
    let amount = ramp(0.83, 0.96) * (1. - ramp(Provision::Meal.contact(), 1.65));
    let food = if amount > 0.001 {
        Mat4::from_scale_rotation_translation(
            Vec3::new(0.44, 0.53, 0.78) * amount,
            Quat::from_rotation_z(-0.15 * turn),
            (bowl + Vec3::new(-0.20 * turn, 0.78, 0.)) / UNITS,
        ) * Mat4::from_translation(-PORTION / UNITS)
    } else {
        Mat4::ZERO
    };
    Scoop { spoon, food, hand }
}

impl Provision {
    // Position, orientation and wrist contacts in camera or player coordinates.
    pub fn pose(self, t: f32, eye: Vec3, first_person: bool) -> (Mat4, Vec3, Vec3) {
        let hold = smooth(t / 0.32) * smooth((self.duration() - t) / 0.38);
        let lift =
            smooth((t - self.contact() + 0.63) / 0.55) * smooth((self.contact() + 0.62 - t) / 0.54);
        let rest = if first_person {
            Vec3::new(0.113, -0.216, -0.465)
        } else {
            Vec3::new(0.18, -0.485, -0.465)
        };
        let lower = Vec3::Y * (1. - hold) * if first_person { 0.44 } else { 0.28 };
        let (target, angles, r, l) = match self {
            Provision::Meal => {
                let scale = if first_person { 1.16 } else { 1.48 };
                let pos = if first_person {
                    Vec3::new(-0.089, -0.302, -0.476)
                } else {
                    Vec3::new(-0.10, -0.423, -0.553)
                };
                let tilt = Quat::from_rotation_x(0.12 - 0.13 * lift);
                let center = eye + pos + Vec3::Y * (0.017 * lift) - lower;
                let root = Mat4::from_scale_rotation_translation(Vec3::splat(scale), tilt, center);
                let right = root.transform_point3(scoop(t).hand);
                let left = root.transform_point3(Vec3::new(-2.61, 2.37, 0.23) / UNITS);
                return (root, right, left);
            }
            Provision::Water => (
                if first_person {
                    Vec3::new(0.048, -0.072, -0.422)
                } else {
                    Vec3::new(0.04, -0.09, -0.41)
                },
                Vec3::new(0.06 * lift, 0., 0.12),
                Vec3::new(0.088, 0.024, 0.038 * lift),
                Vec3::new(-0.096, 0.035, 0.051 * lift),
            ),
            Provision::Syringe => (
                if first_person {
                    Vec3::new(0.026, -0.147, -0.427)
                } else {
                    Vec3::new(0.04, -0.355, -0.48)
                },
                Vec3::new(-0.18, 1.30, 0.08),
                Vec3::new(0., 0., 0.074),
                Vec3::new(0., -0.034, -0.155),
            ),
        };
        let center = eye + rest.lerp(target, lift) - lower;
        let rot = Quat::from_euler(EulerRot::YXZ, angles.y, angles.x, angles.z);
        (
            Mat4::from_scale_rotation_translation(
                Vec3::splat(if first_person { 1.12 } else { 1.45 }),
                rot,
                center,
            ),
            center + rot * r,
            center + rot * l,
        )
    }
}

impl Provision {
    /// Authoritative skin for ordinary item use. The prop and both palms
    /// share a single shift when either arm reaches its limit.
    pub fn solve(self, time: f32, motion: BaseMotion) -> (Frames, Mat4) {
        let mut body = motion.core();
        let [_, head, neck, ..] = body;
        let eye = head.w_axis.truncate() + Vec3::Y * 0.19;
        let (mut prop, right, left) = self.pose(time, eye, false);
        let half = if motion.slim { 0.33 } else { 0.37 };
        let mut offset = Vec3::ZERO;
        let grips = [(1_f32, right, 5), (-1., left, 8)].map(|(side, wrist, index)| {
            let at = neck.w_axis.truncate() + Vec3::X * side * half;
            let grip = wrist + Vec3::new(side * 0.048, -0.065, 0.025);
            (side, at, grip, index)
        });
        // Project the whole prop into the intersection of the two reach
        // spheres. Ground clearance matters during the transition to prone.
        for _ in 0..4 {
            for (_, shoulder, grip, _) in grips {
                let v = grip + offset - shoulder;
                offset += v.clamp_length_max(0.744) - v;
                offset.y = offset.y.max(0.143 - grip.y);
            }
        }
        for (side, shoulder, grip, index) in grips {
            let pole = shoulder + Vec3::new(side * 0.47, -1., 0.04);
            let arm = supported_limb(shoulder, grip + offset, pole, 0.142);
            if let Some(dst) = body.get_mut(index..index + 3) {
                dst.copy_from_slice(&limb(shoulder, arm.mid, arm.tip));
            }
        }
        motion.space.constrain(&mut body, motion.prone);
        let [_, _, shifted, ..] = body;
        prop.w_axis += (offset + shifted.w_axis.truncate() - neck.w_axis.truncate()).extend(0.);
        let rot = Mat4::from_rotation_y(motion.yaw);
        for m in &mut body {
            *m = rot * *m;
        }
        (body, rot * prop)
    }
}
