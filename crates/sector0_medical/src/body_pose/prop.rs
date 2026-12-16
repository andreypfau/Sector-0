//! Shared timing and local two-hand contacts. Camera geometry and the
//! third person skeleton sample the same object and spoon path.
use super::{BaseMotion, Frames, limb, supported_limb};
use glam::{EulerRot, Mat4, Quat, Vec3};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provision {
    Meal,
    Water,
    Syringe,
    Bottle,
    Drink,
    Bar,
    Can,
}

impl Provision {
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "mre_ration" => Some(Self::Meal),
            "canteen_water" => Some(Self::Water),
            "morphine_syringe" => Some(Self::Syringe),
            "water_bottle" => Some(Self::Bottle),
            "energy_drink" => Some(Self::Drink),
            "ration_bar" => Some(Self::Bar),
            "tushonka_can" => Some(Self::Can),
            _ => None,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Meal => "mre_ration",
            Self::Water => "canteen_water",
            Self::Syringe => "morphine_syringe",
            Self::Bottle => "water_bottle",
            Self::Drink => "energy_drink",
            Self::Bar => "ration_bar",
            Self::Can => "tushonka_can",
        }
    }
    pub fn duration(self) -> f32 {
        match self {
            Self::Meal => 4.12,
            Self::Water => 2.15,
            Self::Syringe => 1.9,
            Self::Bottle => 2.05,
            Self::Drink => 1.78,
            Self::Bar => 2.72,
            Self::Can => 4.24,
        }
    }
    pub fn contact(self) -> f32 {
        match self {
            Self::Meal => 2.08,
            Self::Water => 1.09,
            Self::Syringe => 1.04,
            Self::Bottle => 1.00,
            Self::Drink => 0.93,
            Self::Bar => 1.86,
            Self::Can => 2.20,
        }
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

// Local geometry is baked in metres, X already mirrored. Each prop and its
// hand share the same transform, including the hinges and the loose sleeve.
const UNITS: f32 = 32.;
const PORTION: Vec3 = Vec3::new(0., 1.28, 0.);
fn ramp(x: f32, a: f32, b: f32) -> f32 {
    smooth((x - a) / (b - a))
}
fn pivot(at: Vec3, q: Quat) -> Mat4 {
    Mat4::from_rotation_translation(q, (at - q * at) / UNITS)
}
pub struct Serving {
    pub seal: Mat4,
    pub tab: Mat4,
    pub spoon: Mat4,
    pub food: Mat4,
    pub level: Mat4,
    hand: Vec3,
    lift: f32,
}
impl Provision {
    pub fn serving(self, t: f32) -> Serving {
        let can = self == Self::Can;
        let r = |a, b| ramp(t, a, b);
        let rim = if can { 2.87 } else { 5.2 };
        let tab_anchor = Vec3::new(0., 3.04, -0.61);
        let seal = if can {
            pivot(
                Vec3::new(0., 2.90, -1.44),
                Quat::from_rotation_x(-1.96 * r(0.44, 0.94)),
            )
        } else {
            // The top folds away around the far seam and stays there.
            pivot(
                Vec3::new(0., 5.2, -0.62),
                Quat::from_rotation_x(-2.87 * r(0.34, 0.83)),
            )
        };
        let tab = seal
            * pivot(
                tab_anchor,
                Quat::from_rotation_x(-1.13 * r(0.23, 0.51) + 0.96 * r(0.62, 0.96)),
            );
        let finger = if can {
            tab.transform_point3(Vec3::new(0.968, 3.15, 0.44) / UNITS)
        } else {
            seal.transform_point3(Vec3::new(2.56, 5.81, 0.) / UNITS)
        };
        let delay = if can { 0.12 } else { 0. };
        let time = t - delay;
        let start = 0.94;
        let out = ramp(time, start, start + 0.27);
        let ready = Vec3::new(0.24, rim + 1.46, 0.);
        let pocket = Vec3::new(5.1, rim + 1.79, 1.94);
        let mut bowl = pocket.lerp(ready, out);
        let (original, handle) = if can {
            (Vec3::new(0., 0.79, 1.81), Vec3::new(0., 2.85, 1.8))
        } else {
            (Vec3::new(0.62, 2.29, -0.05), Vec3::new(0.62, 4.61, -0.03))
        };
        let mut carry = 0.;
        let mut tilt = 0.;
        let mut amount = 0.;
        let mut used = 0.;
        for (index, contact) in [self.contact(), self.contact() + 1.42]
            .into_iter()
            .enumerate()
        {
            let pulse = |a: f32, b: f32, c: f32, d: f32| {
                r(a + contact, b + contact) * (1. - r(c + contact, d + contact))
            };
            let dip = pulse(-0.88, -0.68, -0.60, -0.35);
            let taste = pulse(-0.36, -0.015, 0.14, 0.526);
            let arc = pulse(-0.407, -0.142, 0.176, 0.526);
            let spin = pulse(-0.371, -0.07, 0.149, 0.51);
            let depth = if can {
                2.08 - 0.44 * index as f32
            } else {
                2.48
            };
            bowl.y -= (ready.y - depth) * dip;
            bowl.x += if index == 0 { -0.41 * dip } else { 0.14 * dip };
            let lip = if can {
                Vec3::new(2.40, 5.46, 8.34)
            } else {
                Vec3::new(2.33, 6.51, 8.42)
            };
            bowl += (lip - ready) * taste + Vec3::new(0.52, 0.84, 0.) * (arc - taste);
            carry += taste;
            tilt += spin;
            amount += pulse(-0.68, -0.55, 0., 0.108);
            used += r(contact - 0.63, contact - 0.43);
        }
        let exit = r(self.duration() - 0.45, self.duration() - 0.1);
        bowl += Vec3::new(3.76, 0.28, 1.21) * exit;
        // The narrow edge travels through the opening first. Rotate the
        // utensil flat only above the rim, keeping the handle outside the face.
        let display = 1. - out + exit;
        let rot = Quat::from_rotation_y(0.66 * tilt)
            * Quat::from_rotation_z(-0.427 - 1.183 * tilt - 0.432 * display)
            * Quat::from_rotation_y(1.36 * tilt);
        let scale = Vec3::new(1.32, if can { 2.10 } else { 1.94 }, 1.22);
        let spoon = Mat4::from_scale_rotation_translation(scale, rot, bowl / UNITS)
            * Mat4::from_translation(-original / UNITS);
        let hand = spoon.transform_point3(handle / UNITS);
        let food = if amount > 0.001 {
            let at = bowl + Vec3::Y * (0.39 + 0.075 * tilt);
            Mat4::from_scale_rotation_translation(
                Vec3::new(0.39, 0.49, 0.71) * amount,
                Quat::from_rotation_y(-0.7 * tilt),
                at / UNITS,
            ) * Mat4::from_translation(-PORTION / UNITS)
        } else {
            Mat4::ZERO
        };
        let a = ramp(time, 0.68, 0.96);
        let lead = Vec3::new(0.112, 0.052, 0.075) * (1. - r(0.04, 0.34));
        let swing = Vec3::new(0.018, 0.054, 0.044) * (4. * a * (1. - a));
        let wrist = (finger + lead).lerp(hand, a) + swing;
        // Reveal from the grasp, never from the middle of the package.
        let reveal = ramp(time, 0.96, 1.047);
        let shown = if reveal <= 0.0001 {
            Mat4::ZERO
        } else {
            Mat4::from_translation(hand)
                * Mat4::from_scale(Vec3::splat(reveal))
                * Mat4::from_translation(-hand)
                * spoon
        };
        let height = 1. - 0.242 * used;
        let level = Mat4::from_translation(Vec3::Y * (0.28 * (1. - height) / UNITS))
            * Mat4::from_scale(Vec3::new(1., height, 1.));
        Serving {
            seal,
            tab,
            spoon: shown,
            food,
            level,
            hand: wrist,
            lift: carry,
        }
    }
    fn meal_pose(self, t: f32, eye: Vec3, first: bool) -> (Mat4, Vec3, Vec3) {
        let s = self.serving(t);
        let can = self == Self::Can;
        let lift = ramp(t, 0., 0.34) * (1. - ramp(t, self.duration() - 0.44, self.duration()));
        let tip = ramp(t, 0.25, 0.69) * (1. - ramp(t, 0.73, 1.15));
        let scale = if first { 1.22 } else { 1.49 };
        let q = Quat::from_rotation_z(0.07 * tip - 0.048 * s.lift)
            * Quat::from_rotation_x(0.08 - 0.095 * tip - 0.06 * s.lift);
        let rest = if first {
            Vec3::new(-0.089, if can { -0.243 } else { -0.303 }, -0.448)
        } else {
            Vec3::new(-0.11, if can { -0.403 } else { -0.467 }, -0.49)
        };
        let lip = if first {
            Vec3::new(0.006, -0.080, -0.108)
        } else {
            Vec3::new(0.004, -0.081, -0.245)
        };
        let local = if can {
            Vec3::new(2.40, 5.46, 8.34)
        } else {
            Vec3::new(2.33, 6.51, 8.42)
        };
        let anchor = lip - q * local * (scale / UNITS);
        let base = eye + rest.lerp(anchor, s.lift)
            - Vec3::Y * ((1. - lift) * if first { 0.44 } else { 0.24 });
        let p = Mat4::from_scale_rotation_translation(Vec3::splat(scale), q, base);
        let left = if can {
            Vec3::new(-2.16, 1.1, 0.28)
        } else {
            Vec3::new(-2.6, 2.19, 0.39)
        };
        (
            p,
            p.transform_point3(s.hand),
            p.transform_point3(left / UNITS),
        )
    }

    pub fn wrapper(self, t: f32) -> (Mat4, Mat4) {
        let loosen = ramp(t, 0.29, 0.61);
        let slide = ramp(t, 0.49, 1.03);
        let free = ramp(t, 0.99, 1.46);
        let rotate = Quat::from_rotation_x(-0.10 * loosen + 0.08 * slide)
            * Quat::from_rotation_z(-0.5 * free);
        let shift = Vec3::new(
            -0.030 * free,
            -0.003 * loosen - 0.172 * free,
            -0.006 * loosen - 0.06 * slide - 0.035 * free,
        );
        let tab = Vec3::new(0., 0.29, -2.14) / UNITS;
        let grip = rotate * tab + shift;
        let crumple = 1. - ramp(t, 1.10, 1.46);
        let cap = Mat4::from_scale_rotation_translation(Vec3::splat(crumple), rotate, grip)
            * Mat4::from_translation(-tab);
        let eaten = ramp(t, self.contact(), self.contact() + 0.16);
        let break_at = Vec3::new(0., 0.39, -0.06) / UNITS;
        let piece = Mat4::from_translation(break_at)
            * Mat4::from_scale(Vec3::new(1., 1., 1. - 0.98 * eaten))
            * Mat4::from_translation(-break_at);
        (cap, piece)
    }
    fn bar_pose(self, t: f32, eye: Vec3, first: bool) -> (Mat4, Vec3, Vec3) {
        let r = |a, b| ramp(t, a, b);
        let unseal = r(0.29, 0.61) * (1. - r(0.73, 1.05));
        let lift = r(1.46, self.contact()) * (1. - r(self.contact() + 0.20, 2.47));
        let reach = r(0., 0.36) * (1. - r(2.28, self.duration()));
        // Local -Z is the exposed chocolate end. Point it at the player.
        let q = Quat::from_rotation_y(1.38 + 0.96 * lift)
            * Quat::from_rotation_x(0.30 + 0.32 * lift)
            * Quat::from_rotation_z(0.091 - 0.14 * unseal);
        let size = if first { 1.45 } else { 1.74 };
        let rest = if first {
            Vec3::new(0.068, -0.182, -0.39)
        } else {
            Vec3::new(0.078, -0.32, -0.453)
        };
        let lip = if first {
            Vec3::new(0., -0.078, -0.111)
        } else {
            Vec3::new(0., -0.084, -0.247)
        };
        let bite = lip - q * Vec3::new(0., 0.38, -1.56) * (size / UNITS);
        let pos = rest.lerp(bite, lift) + Vec3::new(0.012, 0.008, 0.) * unseal
            - Vec3::Y * (1. - reach) * 0.45;
        let p = Mat4::from_scale_rotation_translation(Vec3::splat(size), q, eye + pos);
        let right = p.transform_point3(Vec3::new(-0.13, 0.15, 1.83) / UNITS);
        let (cap, _) = self.wrapper(t);
        let hand = (p * cap).transform_point3(Vec3::new(0., 0.29, -2.14) / UNITS);
        let pocket = if first {
            Vec3::new(-0.20, -0.54, -0.23)
        } else {
            Vec3::new(-0.32, -0.78, -0.31)
        };
        let grip = Quat::from_rotation_x(-0.02)
            * Quat::from_rotation_z(-0.5)
            * (Vec3::new(0., 0.29, -2.14) / UNITS)
            + Vec3::new(-0.03, -0.175, -0.101);
        let stowed = rest
            + Quat::from_rotation_y(1.38)
                * Quat::from_rotation_x(0.30)
                * Quat::from_rotation_z(0.091)
                * grip
                * size;
        let left = if t < 1.46 {
            hand
        } else {
            eye + stowed.lerp(pocket, r(1.46, 1.76))
        };
        (p, right, left)
    }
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
            Provision::Meal | Provision::Can => return self.meal_pose(t, eye, first_person),
            Provision::Bar => return self.bar_pose(t, eye, first_person),
            Provision::Water | Provision::Drink | Provision::Bottle => {
                return self.snack(t, eye, first_person);
            }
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

impl Provision {
    fn snack(self, t: f32, eye: Vec3, first: bool) -> (Mat4, Vec3, Vec3) {
        let ramp = |a: f32, b: f32| smooth((t - a) / (b - a));
        let duration = self.duration();
        let lift = ramp(0., 0.36) * (1. - ramp(duration - 0.4, duration));
        let contact = self.contact();
        let sip = ramp(contact - 0.54, contact) * (1. - ramp(contact + 0.21, duration - 0.24));
        let loose = 1. - lift;
        let size = if first { 1.25 } else { 1.43 };
        let lower = Vec3::new(0.057, -0.325, 0.108) * loose;
        let (height, tilt, twist, offset, release) = match self {
            Self::Drink => (0.152, 1.14, 0.15, -0.03, 0.34),
            Self::Bottle => (0.183, 1.32, -0.16, 0.035, 0.44),
            _ => (0.146, 1.19, 0.18, 0.0, 0.52),
        };
        let pull = ramp(0.14, release) * (1. - ramp(0.49, 0.73));
        let finish = ramp(contact + 0.35, duration - 0.15);
        let neck = Vec3::Y * height;
        let idle = Vec3::new(
            0.072 + offset,
            if first { -0.27 } else { -0.50 },
            if first { -0.444 } else { -0.514 },
        );
        let mouth = Vec3::new(
            0.026,
            if first { -0.065 } else { -0.095 },
            if first { -0.227 } else { -0.292 },
        );
        let q = Quat::from_rotation_y(twist * (1. - 0.65 * sip))
            * Quat::from_rotation_z(0.074 + twist * pull - 0.14 * sip)
            * Quat::from_rotation_x(tilt * sip - 0.08 + 0.06 * (t * 15.).sin() * sip);
        let root = eye
            + lower
            + idle.lerp(mouth - q * (neck * size), sip)
            + Vec3::new(-0.039 * pull, 0.013 * pull, -0.034 * finish);
        let p = Mat4::from_scale_rotation_translation(Vec3::splat(size), q, root);
        let right = Vec3::new(if self == Self::Water { 0.066 } else { 0.045 }, 0.058, 0.02);
        let grasp = Vec3::new(-0.046, 0.056, 0.012);
        let free = 1. - ramp(0.47, 0.84) + finish;
        let open = neck + Vec3::new(-0.027 - 0.043 * pull, 0.008 + 0.02 * pull, 0.01);
        let left = p.transform_point3(grasp.lerp(open, free.clamp(0., 1.)));
        let away = if self == Self::Drink {
            smooth((t - 0.36) / 0.42) * (1. - ramp(duration - 0.4, duration))
        } else {
            0.
        };
        (
            p,
            p.transform_point3(right),
            left.lerp(eye + Vec3::new(-0.226, -0.505, -0.314), away),
        )
    }
}

#[cfg(test)]
mod presentation_tests {
    use super::*;
    #[test]
    fn provision_ids_reach_a_unique_contact_in_both_views() {
        let mut signatures = Vec::new();
        for id in [
            "canteen_water",
            "water_bottle",
            "mre_ration",
            "energy_drink",
            "tushonka_can",
            "ration_bar",
        ] {
            let item = Provision::from_id(id).expect(id);
            assert_eq!(item.id(), id);
            assert!(
                item.contact() > 0.4
                    && item.duration() > item.contact() + 0.3
                    && item.contact() < 3.
                    && item.duration() <= 4.25
            );
            let mut key = Vec::new();
            for first in [true, false] {
                let mut prev = None;
                for i in 0..=180 {
                    let t = item.duration() * i as f32 / 180.;
                    let (p, r, l) = item.pose(t, Vec3::ZERO, first);
                    assert!(p.is_finite() && r.is_finite() && l.is_finite());
                    if let Some((a, b)) = prev {
                        assert!(r.distance(a) < 0.092 && l.distance(b) < 0.092, "{id} {t}");
                    }
                    prev = Some((r, l));
                    if i % 30 == 0 {
                        key.push((p.w_axis.z * 1000.).round() as i32);
                    }
                }
            }
            assert!(!signatures.contains(&key), "{id}");
            signatures.push(key);
        }
    }
}
