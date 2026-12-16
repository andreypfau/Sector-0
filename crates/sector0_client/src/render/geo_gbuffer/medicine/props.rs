//! The pocket or blister stays in one hand. Loose parts transfer to the
//! opposite hand only during the work interval, after the eye pass has fitted it.
use super::{Action, BodyZone, MedItemKind, Pose, avatar};
use crate::geo_mesh::BakedGeoMesh;
use glam::{Mat4, Quat, Vec3};
use std::f32::consts::{FRAC_PI_2, PI};

fn ramp(t: f32, a: f32, b: f32) -> f32 {
    let x = ((t - a) / (b - a)).clamp(0., 1.);
    x * x * (3. - 2. * x)
}
fn pulse(t: f32, a: f32, b: f32, c: f32, d: f32) -> f32 {
    ramp(t, a, b) * (1. - ramp(t, c, d))
}
fn hinge(p: Vec3, q: Quat) -> Mat4 {
    Mat4::from_rotation_translation(q, p - q * p)
}
fn transfer(from: Vec3, to: Vec3, turn: Quat, amount: f32) -> Mat4 {
    let rot = Quat::IDENTITY.slerp(turn, amount);
    Mat4::from_rotation_translation(rot, from.lerp(to, amount) - rot * from)
}
fn hand_to(body: &mut avatar::Palette, index: usize, target: Vec3, w: f32) {
    if w <= 0. {
        return;
    }
    let shoulder = body[index].w_axis.truncate();
    let old = body[index + 2].w_axis.truncate();
    let wrist = shoulder + (old.lerp(target, w) - shoulder).clamp_length_max(0.745);
    let side = if index == 5 { 1. } else { -1. };
    let pole = body[index + 1]
        .w_axis
        .truncate()
        .lerp(shoulder + Vec3::new(side * 0.52, -0.87, 0.24), w);
    let elbow =
        crate::render::viewmodel_pass::solve_two_bone_ik(shoulder, wrist, pole, 0.375, 0.375);
    body[index..index + 3].copy_from_slice(&avatar::limb(shoulder, elbow, wrist));
}

impl Action {
    fn kit(self) -> (f32, f32, f32) {
        let t = self.motion.progress;
        let open = pulse(t, 0.15, 0.32, 0.77, 0.89);
        if self.motion.item == MedItemKind::IfakMedkit {
            return (open, pulse(t, 0.31, 0.46, 0.67, 0.78), 0.);
        }
        let short = (self.duration * 20.).round() as u16 == 11 + 5 * u16::from(self.steps);
        let work = pulse(t, 0.31, 0.45, 0.65, 0.77);
        if short {
            (open, 0., work)
        } else if self.steps == 1 {
            (open, work, 0.)
        } else {
            (
                open,
                pulse(t, 0.30, 0.385, 0.435, 0.515),
                pulse(t, 0.535, 0.62, 0.70, 0.78),
            )
        }
    }
    fn swallow(self) -> f32 {
        let t = self.motion.progress;
        if self.motion.item == MedItemKind::AnalginBlister {
            pulse(t, 0.36, 0.57, 0.635, 0.815)
        } else {
            pulse(t, 0.39, 0.60, 0.66, 0.835)
        }
    }
    pub(super) fn work_hands(self, body: &mut avatar::Palette, p: Pose, slim: bool) {
        use MedItemKind::*;
        let m = self.motion;
        if m.other
            || !matches!(
                m.item,
                IfakMedkit | CmsKit | AnalginBlister | CharcoalBlister | FieldPlaster
            )
        {
            return;
        }
        let t = m.progress;
        let w = m.sample(p.crouch, p.prone, slim).blend * (1. - p.prone) * (1. - p.treatment_wall);
        let neck = body[1].w_axis.truncate();
        if m.item == FieldPlaster {
            if m.presents_arm() {
                let left = m.zone == BodyZone::LeftArm;
                let side = if left { 1. } else { -1. };
                let (tool, other) = if left { (5, 8) } else { (8, 5) };
                let unseal = pulse(t, 0.07, 0.205, 0.34, 0.538) * w;
                let spread = ramp(t, 0.245, 0.387);
                let present = neck + Vec3::new(side * (0.14 + 0.02 * spread), -0.19, -0.442);
                hand_to(body, tool, present, unseal);
                hand_to(
                    body,
                    other,
                    neck + Vec3::new(
                        -side * (0.131 + 0.110 * spread),
                        -0.19 - 0.023 * spread,
                        -0.465 + 0.028 * spread,
                    ),
                    unseal,
                );
            }
            return;
        }
        if m.item.is_blister() {
            let s = if matches!(m.zone, BodyZone::LeftArm | BodyZone::LeftLeg) {
                -1.
            } else {
                1.
            };
            let (carrier, free) = if s > 0. { (5, 8) } else { (8, 5) };
            let raise = self.swallow();
            let pinch = pulse(t, 0.17, 0.28, 0.337, 0.43);
            let card = neck
                + Vec3::new(
                    s * (0.186 + 0.082 * raise - 0.032 * pinch),
                    -0.283 - 0.064 * raise,
                    -0.465 + 0.03 * raise,
                );
            let palm = neck
                + Vec3::new(
                    -s * (0.16 - 0.065 * pinch - 0.106 * raise),
                    -0.268 + 0.059 * pinch + 0.372 * raise,
                    -0.462 + 0.154 * raise - 0.036 * pinch,
                );
            hand_to(body, carrier, card, w);
            hand_to(body, free, palm, w);
            return;
        }
        if m.presents_leg() {
            return;
        }
        let (open, first, second) = self.kit();
        let lift = first + second;
        let time = (t - 0.42).clamp(0., 0.28);
        let beat = if m.item == IfakMedkit {
            (time * PI * 2. * self.steps.clamp(1, 6) as f32 / 0.28).sin()
        } else {
            m.gesture()
        };
        let holder = neck
            + Vec3::new(
                0.232 + 0.019 * lift,
                -0.432 + 0.053 * open,
                -0.425 - 0.035 * open,
            );
        let grab = neck
            + Vec3::new(
                -0.15 + 0.095 * open - 0.051 * ramp(t, 0.5, 0.55) * open,
                -0.278 + 0.046 * open,
                -0.435 - 0.055 * open,
            );
        let work = neck
            + Vec3::new(
                -0.181 + 0.014 * beat,
                -0.163 - 0.022 * beat,
                -0.449 - 0.021 * beat,
            );
        hand_to(body, 5, holder, w);
        // At the instant of pickup the grip on the free wrist and the
        // socket in the case coincide. During transport only the wrist moves.
        let socket = self.kit_pose(body);
        let grip = if m.item == IfakMedkit {
            socket.transform_point3(Vec3::new(0., 3.2, -0.73) / 24.) - Vec3::new(0.068, 0., 0.009)
        } else {
            let single = (self.duration * 20.).round() as u16 == 11 + 5 * u16::from(self.steps);
            let slot = if single {
                1.
            } else if self.steps == 1 {
                0.
            } else {
                ramp(t, 0.445, 0.602)
            };
            socket.transform_point3(
                Vec3::new(1.56 * slot, 0.78 + 0.07 * slot, 0.72 - 0.18 * slot) / 24.,
            ) - Vec3::new(0.106, 0.019, -0.035)
        };
        let dock = grab.lerp(grip, pulse(t, 0.171, 0.295, 0.78, 0.89));
        let travel = lift * (1. - lift);
        hand_to(
            body,
            8,
            dock.lerp(work, lift) + Vec3::new(0., 0.196, 0.051) * travel,
            w,
        );
    }
    pub(super) fn blister_eye(self, body: &mut avatar::Palette, w: f32) {
        if self.motion.other || !self.motion.item.is_blister() {
            return;
        }
        let free = if matches!(self.motion.zone, BodyZone::LeftArm | BodyZone::LeftLeg) {
            5
        } else {
            8
        };
        let wrist = body[free + 2].w_axis.truncate();
        hand_to(
            body,
            free,
            wrist + Vec3::new(0., 0.008, 0.284),
            w * self.swallow(),
        );
    }
    pub(super) fn kit_pose(self, body: &avatar::Palette) -> Mat4 {
        let hand = body[7].w_axis.truncate();
        let (open, first, second) = self.kit();
        let angle = Quat::from_rotation_y(0.12)
            * Quat::from_rotation_x(0.32 + 0.038 * open - 0.027 * (first + second))
            * Quat::from_rotation_y(PI);
        if self.motion.item == MedItemKind::CmsKit {
            return Mat4::from_rotation_translation(angle, hand + Vec3::new(-0.128, 0.064, -0.075));
        }
        let flat = angle * Quat::from_rotation_x(FRAC_PI_2);
        let center = hand + Vec3::new(-0.122, 0.070, -0.077);
        Mat4::from_rotation_translation(flat, center - flat * Vec3::Y * (3.2 / 24.))
    }

    // Preview a body layer only while the matching action is active. The
    // confirmed bitmask remains authoritative after release or interruption.
    pub(super) fn transfer_layer(self) -> Option<(u8, &'static str, f32)> {
        use MedItemKind::*;
        let m = self.motion;
        if m.other || !m.zone.is_limb() {
            return None;
        }
        let (flag, key, a, b) = match m.item {
            TourniquetCat => (super::DRESS_TOURNIQUET, super::STRAP, 0.315, 0.441),
            AluSplint => (super::DRESS_SPLINT, super::SPLINT, 0.61, 0.73),
            FieldPlaster => (super::DRESS_PLASTER, super::PATCH, 0.65, 0.77),
            _ => return None,
        };
        Some((flag, key, ramp(m.progress, a, b) * m.weight.clamp(0., 1.)))
    }

    pub(in crate::render::geo_gbuffer) fn held_detail(
        self,
        body: &avatar::Palette,
        prop: Mat4,
        mesh: &BakedGeoMesh,
        bones: &mut [Mat4],
    ) {
        use MedItemKind::*;
        let m = self.motion;
        if m.other || m.weight <= 0. {
            return;
        }
        let t = m.progress;
        let mut set = |name: &str, mat: Mat4| {
            if let Some(b) = mesh.bone_by_name.get(name).and_then(|i| bones.get_mut(*i)) {
                *b = mat;
            }
        };
        let to_local = prop.inverse();
        match m.item {
            IfakMedkit | CmsKit => {
                let (open, first, second) = self.kit();
                let hand = body[10].w_axis.truncate();
                let dock = hand + Vec3::new(0.106, 0.019, -0.035);
                let rim = body[10].transform_point3(Vec3::new(0.118, 0.006, 0.045));
                let grip = dock.lerp(rim, ramp(first + second, 0., 0.43));
                let return_to_case = m.weight.clamp(0., 1.);
                let pick = ramp(first, 0., 0.21) * return_to_case;
                let swap = ramp(second, 0., 0.21) * return_to_case;
                if m.item == IfakMedkit {
                    set(
                        "pouch_flap",
                        hinge(
                            Vec3::new(0., 6., -0.82) / 24.,
                            Quat::from_rotation_x(1.95 * open),
                        ),
                    );
                    set(
                        "zipper_tab",
                        Mat4::from_translation(
                            Vec3::new(-0.206, 0., 0.)
                                * ramp(t, 0.115, 0.23)
                                * (1. - ramp(t, 0.836, 0.906)),
                        ),
                    );
                    let slot = Vec3::new(0., 3.2, 0.16) / 24.;
                    let mut pad = transfer(
                        slot,
                        to_local.transform_point3(hand + Vec3::new(0.068, 0.0, 0.009)),
                        Quat::from_rotation_y(0.21 * first),
                        pick,
                    );
                    pad.w_axis.z -= 0.037 * open * (1. - pick);
                    set("gauze_pad", pad);
                } else {
                    set(
                        "case_lid",
                        hinge(
                            Vec3::new(0., 1.32, 2.15) / 24.,
                            Quat::from_rotation_x(1.97 * open),
                        ),
                    );
                    let slot = Vec3::new(0., 0.78, 0.72) / 24.;
                    let tweezers = transfer(
                        slot,
                        to_local.transform_point3(grip),
                        Quat::from_rotation_x(-0.52 * first) * Quat::from_rotation_y(0.88 * first),
                        pick,
                    );
                    let pivot = Vec3::new(0., 0.78, 1.35) / 24.;
                    let angle = first * 0.081 * m.gesture();
                    set(
                        "forceps_l",
                        tweezers * hinge(pivot, Quat::from_rotation_y(angle)),
                    );
                    set(
                        "forceps_r",
                        tweezers * hinge(pivot, Quat::from_rotation_y(-angle)),
                    );
                    let slot = Vec3::new(1.56, 0.85, 0.54) / 24.;
                    let tool = transfer(
                        slot,
                        to_local.transform_point3(grip),
                        Quat::from_rotation_x(-0.52 * second)
                            * Quat::from_rotation_y(0.83 * second),
                        swap,
                    );
                    set("stapler_body", tool);
                    set(
                        "stapler_lever",
                        tool * hinge(
                            Vec3::new(1.56, 1.12, 0.9) / 24.,
                            Quat::from_rotation_x(-0.21 * second * m.gesture()),
                        ),
                    );
                }
            }
            AnalginBlister | CharcoalBlister => {
                let left = matches!(m.zone, BodyZone::LeftArm | BodyZone::LeftLeg);
                let palm = body[if left { 7 } else { 10 }];
                let side = if left { -1. } else { 1. };
                let wide = m.item == AnalginBlister;
                let contact = ramp(t, 0.265, 0.344);
                let done = ramp(t, 0.565, 0.61);
                let cell = Vec3::new(
                    if wide { -1.32 } else { -0.94 },
                    0.36,
                    if wide { -0.64 } else { -0.56 },
                ) / 24.;
                let point = palm.transform_point3(Vec3::new(0.061 * side, -0.011, -0.051));
                let foil = cell + Vec3::new(0., -0.28, -0.38) / 24.;
                bones.fill(Mat4::IDENTITY);
                if let Some(&j) = mesh.bone_by_name.get("pill_1") {
                    let carry = transfer(
                        cell,
                        to_local.transform_point3(point),
                        Quat::from_rotation_z(contact * 1.1),
                        contact,
                    );
                    bones[j] = carry
                        * Mat4::from_translation(cell)
                        * Mat4::from_scale(Vec3::splat(1. - done))
                        * Mat4::from_translation(-cell);
                }
                if let Some(&j) = mesh.bone_by_name.get("foil_tear_1") {
                    bones[j] = hinge(foil, Quat::from_rotation_x(1.87 * ramp(t, 0.212, 0.33)));
                }
                if let Some(&j) = mesh.bone_by_name.get("dome_1") {
                    let base = cell - Vec3::Y * (0.14 / 24.);
                    bones[j] = Mat4::from_translation(base)
                        * Mat4::from_scale(Vec3::new(1., 1. - 0.68 * contact, 1.))
                        * Mat4::from_translation(-base);
                }
            }
            FieldPlaster => {
                for (name, side, start) in [("peel_wing_l", -1., 0.186), ("peel_wing_r", 1., 0.248)]
                {
                    let u = ramp(t, start, start + 0.18);
                    let pivot = Vec3::new(1.24 * side, 0.08, 0.) / 24.;
                    let width = 1. - ramp(t, start + 0.115, start + 0.196);
                    let peel = Mat4::from_translation(pivot)
                        * Mat4::from_rotation_z(2.42 * side * u)
                        * Mat4::from_scale(Vec3::new(width, width, 1.))
                        * Mat4::from_translation(-pivot);
                    set(name, peel);
                }
                if let Some(&j) = mesh.bone_by_name.get("pad_body") {
                    let pad = bones[j];
                    for name in ["peel_wing_l", "peel_wing_r"] {
                        if let Some(&idx) = mesh.bone_by_name.get(name) {
                            bones[idx] = pad * bones[idx];
                        }
                    }
                }
            }
            AluSplint => {
                let fold = 1. - ramp(t, 0.105, 0.374);
                let rot = hinge(
                    Vec3::new(0., 0.95 / 24., 0.),
                    Quat::from_rotation_x(PI * fold),
                );
                set("splint_upper", rot);
                for (name, start, z) in [
                    ("strap_1", 0.36, -3.1),
                    ("strap_2", 0.49, 0.),
                    ("strap_3", 0.62, 3.1),
                ] {
                    let w = pulse(t, start, start + 0.05, start + 0.06, start + 0.13);
                    let layer = if name == "strap_1" {
                        rot
                    } else {
                        Mat4::IDENTITY
                    };
                    set(
                        name,
                        layer
                            * hinge(
                                Vec3::new(-1.4, 0.35, z) / 24.,
                                Quat::from_rotation_z(w * 0.095),
                            ),
                    );
                }
            }
            _ => {}
        }
        if let Some((_, _, amount)) = self.transfer_layer() {
            let scale = 1. - ramp(amount, 0.44, 1.);
            if scale < 1. {
                let shrink = Mat4::from_scale(Vec3::splat(scale));
                for mat in bones.iter_mut().take(mesh.bones.len()) {
                    *mat = shrink * *mat;
                }
            }
        }
    }
}
