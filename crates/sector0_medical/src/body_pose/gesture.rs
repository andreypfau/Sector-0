//! Visual actions. Trigger on confirmed visual state edges, never on a repeated sync.
//! All output except look_pitch is in the caller's local body space (forward -Z).
use super::{BaseMotion, Frames, limb, supported_limb};
use glam::{Mat4, Quat, Vec3};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gesture {
    PackOpen,
    PackClose,
    PackWear,
    Vest,
    Helmet,
}
pub struct Display {
    pub body: Frames,
    pub root: Mat4,
    pub flap: Mat4,
    pub straps: [Mat4; 2],
    pub look_pitch: f32,
    pub show: bool,
    pub accent: f32,
}
impl Display {
    /// Local matrices are shared by the client and the offline rig.
    pub fn bone(&self, name: &str) -> Mat4 {
        match name {
            "flap_top" => self.flap,
            "strap_left" => self.straps[0],
            "strap_right" => self.straps[1],
            _ => Mat4::IDENTITY,
        }
    }
}

fn ramp(t: f32, a: f32, b: f32) -> f32 {
    let f = ((t - a) / (b - a)).clamp(0., 1.);
    f * f * (3. - 2. * f)
}
fn wave(t: f32, a: f32, b: f32, c: f32, d: f32) -> f32 {
    ramp(t, a, b) * (1. - ramp(t, c, d))
}
fn at(p: Vec3, q: Quat) -> Mat4 {
    Mat4::from_rotation_translation(q, p)
}
fn about(pt: Vec3, q: Quat) -> Mat4 {
    at(pt - q * pt, q)
}
fn strap(sign: f32, t: f32, ht: f32) -> Mat4 {
    let slip = wave(t, 0.045, 0.123, 0.154, 0.265);
    let stow = ramp(t, 0.139, 0.31);
    // Fold down the empty loop. Keep the stitched lower edge on the
    // bag while its free side flexes away from the raised elbow.
    let seam = Vec3::new(sign * 0.194, 0.178, 0.142);
    let scale = Vec3::new(
        1.,
        1. + 0.07 * slip - (0.82 - ht) * 1.72 * stow - 0.10 * stow,
        1. + 0.28 * slip - 0.86 * stow,
    );
    Mat4::from_translation(seam)
        * Mat4::from_rotation_y(-sign * (0.25 * slip - 0.22 * stow))
        * Mat4::from_rotation_z(-sign * 0.032 * slip)
        * Mat4::from_scale(scale)
        * Mat4::from_translation(-seam)
}
fn mix(a: Mat4, b: Mat4, t: f32) -> Mat4 {
    at(
        a.w_axis.truncate().lerp(b.w_axis.truncate(), t),
        Quat::from_mat4(&a).slerp(Quat::from_mat4(&b), t),
    )
}
impl Gesture {
    pub const fn duration(self) -> f32 {
        match self {
            Self::PackOpen => 2.54,
            Self::PackClose => 1.86,
            Self::PackWear => 2.32,
            Self::Vest => 1.86,
            Self::Helmet => 1.34,
        }
    }
    /// The action does not own player movement, state changes or inventory.
    /// Hold PackOpen at its last frame until the panel closes.
    pub fn sample(
        self,
        id: &str,
        progress: f32,
        base: BaseMotion,
        first: bool,
        over_vest: bool,
    ) -> Display {
        let mut t = if progress.is_finite() {
            progress.clamp(0., 1.)
        } else {
            0.
        };
        if self == Self::PackClose {
            t = 1. - t;
        }
        let pack = matches!(self, Self::PackOpen | Self::PackWear | Self::PackClose);
        let wear = self == Self::PackWear;
        let helmet = self == Self::Helmet;
        let vest = self == Self::Vest;
        let ht = match id {
            "backpack_assault_small" => 20. / 32.,
            "backpack_raid_large" => 24.8 / 32.,
            _ => 21.5 / 32.,
        };
        let lean = if pack {
            if wear {
                wave(t, 0., 0.22, 0.65, 1.)
            } else {
                ramp(t, 0.016, 0.41)
            }
        } else if helmet {
            wave(t, 0.08, 0.43, 0.73, 1.)
        } else {
            wave(t, 0., 0.36, 0.72, 1.)
        };
        let run = base.sprint * (1. - base.prone);
        let armor = f32::from(over_vest);
        let rear = 0.39 + 0.07 * run + 0.065 * armor + 0.36 * base.prone;
        let free_hand = if first {
            let rest = super::gait::free_wrist_offset(base.phase, base.moving, run)
                + Vec3::Z * (0.022 * run * armor);
            Some(
                Vec3::new(0., 1.62, -rear)
                    + Quat::from_rotation_x(base.pitch.clamp(-0.4, 0.6)) * rest,
            )
        } else {
            base.free_hand
        };
        let mut body = BaseMotion {
            yaw: 0.,
            free_hand,
            pitch: base.pitch - lean * if helmet { 0.13 } else { 0.27 },
            ..base
        }
        .solve(None);
        let [_, neck, chest, ..] = body;
        let anchor = chest * Mat4::from_translation(Vec3::NEG_Y * 0.75);
        let center = anchor.w_axis.truncate();
        let eyes = neck.w_axis.truncate() + Vec3::Y * 0.19;
        let near = if first { 0.085 } else { 0. };
        let mut flap = Mat4::IDENTITY;
        let mut straps = [Mat4::IDENTITY; 2];
        // Opening and closing share a reversible timeline. When a pack
        // is equipped for the first time, pick it up with the lid shut.
        let phase = if wear {
            0.824 * (1. - ramp(t, 0.062, 0.98))
        } else {
            t
        };
        let pull = ramp(phase, 0.30, 0.54);
        let round = ramp(phase, 0.472, 0.722);
        let settle = ramp(phase, 0.563, 0.788);
        let mut show = true;
        let (mut root, pitch, accent) = if pack {
            // Free the right shoulder, then take the load on the left.
            // Each strap hinges around its sewn rear edge. The forward
            // loop first loosens, then collapses against the pack.
            straps[1] = strap(1., phase, ht);
            straps[0] = strap(-1., phase - 0.181, ht);
            let open = if wear { 0. } else { ramp(t, 0.826, 0.98) };
            let dock =
                anchor * Mat4::from_translation(Vec3::Z * if over_vest { 0.085 } else { 0. });
            let forward = at(
                center + Vec3::new(-0.02, 0.009 - ht * 0.287, -0.75 - near * 0.34),
                Quat::from_rotation_y(0.10) * Quat::from_rotation_x(0.075),
            );
            let mut r = mix(dock, forward, round);
            let away = pull * (1. - settle);
            let carry = wave(phase, 0.25, 0.476, 0.61, 0.796);
            let release = wave(phase, 0.126, 0.334, 0.431, 0.585);
            r.w_axis += Vec3::new(
                -0.545 * away,
                0.048 * release
                    - 0.064 * carry
                    - (0.214 + ht - 0.665) * wave(phase, 0.253, 0.436, 0.503, 0.664),
                0.226 * release + 0.046 * wave(phase, 0.52, 0.641, 0.679, 0.788),
            )
            .extend(0.);
            r *= Mat4::from_rotation_y(-1.11 * away)
                * Mat4::from_rotation_z(0.16 * carry)
                * Mat4::from_rotation_x(-0.12 * release);
            if wear {
                r.w_axis.y -= 0.48 * (1. - ramp(t, 0., 0.195));
            }
            flap = about(
                Vec3::new(0., ht, 4.5 / 32.),
                Quat::from_rotation_x(-1.62 * open),
            );
            (r, -0.98 * lean, open)
        } else if helmet {
            let lift = ramp(t, 0.045, 0.61);
            let settle = ramp(t, 0.57, 0.754);
            let arc = wave(t, 0.18, 0.507, 0.58, 0.755);
            let start = at(
                eyes + Vec3::new(0.02, -1.082, -0.544 - near),
                Quat::from_rotation_x(0.35) * Quat::from_rotation_z(-0.14),
            );
            let mut r = mix(start, neck, lift);
            r.w_axis += Vec3::new(
                0.,
                0.458 * arc - 0.023 * wave(t, 0.72, 0.76, 0.77, 0.84),
                -0.375 * wave(t, 0.13, 0.36, 0.438, 0.63),
            )
            .extend(0.);
            r *= Mat4::from_rotation_x(-0.19 * arc);
            show = !first || t < 0.515;
            (
                r,
                -0.36 * wave(t, 0., 0.165, 0.2, 0.44) - 0.115 * wave(t, 0.62, 0.76, 0.78, 1.),
                settle,
            )
        } else {
            let approach = ramp(t, 0.12, 0.59);
            let drop = wave(t, 0.12, 0.35, 0.4, 0.64);
            let start = at(
                center + Vec3::new(0.02, -0.38, -0.54),
                Quat::from_rotation_x(-0.29) * Quat::from_rotation_y(0.15),
            );
            let mut r = mix(start, anchor, approach);
            r.w_axis.y += (if first { 0.064 } else { 0.145 }) * drop
                - 0.026 * wave(t, 0.58, 0.67, 0.68, 0.78);
            (
                r,
                -0.56 * wave(t, 0., 0.19, 0.72, 1.) - 0.77 * wave(t, 0.25, 0.56, 0.77, 1.),
                approach,
            )
        };
        for (i, s) in [(5, 1.0_f32), (8, -1.)] {
            let Some([a, b, c]) = body.get(i..i + 3) else {
                continue;
            };
            let shoulder = a.w_axis.truncate();
            let idle = c.w_axis.truncate();
            let right = s > 0.;
            let (goal, w) = if pack {
                let (side, edge) = match id {
                    "backpack_assault_small" => (0.183, 0.304),
                    "backpack_raid_large" => (0.241, 0.405),
                    _ => (0.214, 0.353),
                };
                let strap = straps[usize::from(right)];
                let loop_grip = root.transform_point3(strap.transform_point3(Vec3::new(
                    s * 0.24,
                    0.64,
                    -0.237,
                )));
                let lift = if wear { ramp(t, 0., 0.128) } else { 1. };
                if right {
                    // Peel one strap forward, clear the elbow, then catch
                    // the front edge once it is within the right palm.
                    let clear = shoulder + Vec3::new(0.213, -0.42, -0.394);
                    let brace = shoulder + Vec3::new(-0.098, -0.361, -0.483);
                    let release = loop_grip.lerp(clear, ramp(phase, 0.111, 0.238));
                    let wait = release.lerp(brace, ramp(phase, 0.242, 0.573));
                    let unzip = ramp(phase, 0.718, 0.839);
                    let grip = Vec3::new(side * (0.23 + 0.77 * unzip), ht - 0.018, edge);
                    let tip = root.transform_point3(flap.transform_point3(grip));
                    (
                        wait.lerp(tip, ramp(phase, 0.56, 0.743)),
                        ramp(phase, 0., 0.099) * lift,
                    )
                } else {
                    // Lift the second loop with the left palm and draw the
                    // elbow back before swinging the pack around the hip.
                    let slip = loop_grip
                        + root.transform_vector3(Vec3::new(-0.035, 0.074, -0.096))
                            * wave(phase, 0.32, 0.394, 0.435, 0.457)
                        + Vec3::new(-0.012, 0.028, -0.058) * wave(phase, 0.267, 0.351, 0.385, 0.45);
                    let carry = root.transform_point3(Vec3::new(-side * 0.824, ht + 0.092, 0.052));
                    let support =
                        root.transform_point3(Vec3::new(-side - 0.039, ht - 0.123, 0.245));
                    let grip = carry.lerp(support, ramp(phase, 0.682, 0.785));
                    (
                        slip.lerp(grip, ramp(phase, 0.352, 0.478)),
                        ramp(phase, 0.115, 0.257) * lift,
                    )
                }
            } else if helmet {
                let touch = root.transform_point3(Vec3::new(s * 0.307, 0.224, -0.029));
                let chin = neck.transform_point3(Vec3::new(s * 0.245, 0.032, -0.266));
                let adjust = ramp(t, 0.65, 0.815) * if right { 1. } else { 0.51 };
                (
                    touch.lerp(chin, adjust),
                    wave(t, 0., 0.171, if right { 0.855 } else { 0.8 }, 1.),
                )
            } else {
                let adjust = if right {
                    ramp(t, 0.52, 0.69)
                } else {
                    ramp(t, 0.61, 0.78)
                };
                let check = if right {
                    wave(t, 0.69, 0.76, 0.77, 0.84)
                } else {
                    wave(t, 0.76, 0.82, 0.83, 0.89)
                };
                let p = Vec3::new(
                    s * (0.262 - 0.078 * adjust),
                    0.60 - 0.275 * adjust - 0.056 * check,
                    -0.129 - 0.151 * adjust,
                );
                (
                    root.transform_point3(p),
                    wave(t, 0., 0.166, if right { 0.83 } else { 0.89 }, 1.),
                )
            };
            if w <= 0. {
                continue;
            }
            let target = idle.lerp(goal, w);
            // Keep a soft bend as the hand catches up with the load.
            let delta = target - shoulder;
            let gap = (delta.length() - 0.67).max(0.);
            let reach = 0.67 + 0.078 * (1. - (-gap / 0.078).exp());
            let target = shoulder + delta.clamp_length_max(0.75 + (reach - 0.75) * w);
            let outward = if pack {
                let pull = if right { phase } else { phase - 0.181 };
                let slide = wave(pull, 0.034, 0.136, 0.177, 0.282);
                let toward = Vec3::new(s * (0.42 + 0.71 * slide), -0.74, 0.073 + 0.52 * slide);
                if right {
                    toward
                } else {
                    let space = wave(phase, 0.23, 0.365, 0.522, 0.723);
                    let back = root.transform_vector3(Vec3::new(-1.09, -0.18, -1.02));
                    toward.lerp(back, space)
                        + Vec3::new(-0.21, 0.69, 0.23) * wave(phase, 0.5, 0.597, 0.64, 0.719)
                }
            } else if helmet {
                Vec3::new(s * 0.92, -0.38, 0.038)
            } else {
                Vec3::new(s * 0.39, -0.78, 0.17)
            };
            let pole = b.w_axis.truncate().lerp(shoulder + outward, w);
            let arm = supported_limb(shoulder, target, pole, 0.128);
            if let Some(slice) = body.get_mut(i..i + 3) {
                slice.copy_from_slice(&limb(shoulder, arm.mid, arm.tip));
            }
        }
        // The headless pass needs clearance above the neck ring. Offset the entire
        // group once. This keeps both wrists attached even when looking down.
        if first {
            let offset = if pack {
                Vec3::new(0., -0.105, 0.205)
            } else if vest {
                Vec3::new(0., -0.205, 0.215)
            } else if helmet {
                Vec3::new(0., -0.063, 0.154)
            } else {
                Vec3::new(0., -0.028, 0.176)
            };
            let active = if pack && !wear {
                ramp(t, 0., 0.245)
            } else {
                wave(t, 0., 0.18, 0.835, 1.)
            };
            let offset = (Vec3::Z * rear).lerp(offset, active);
            for bone in &mut body {
                bone.w_axis += offset.extend(0.);
            }
            root.w_axis += offset.extend(0.);
        }
        Display {
            body,
            root,
            flap,
            straps,
            show,
            look_pitch: pitch,
            accent,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_eye_pass_joins_the_live_idle_wrist() {
        for vest in [false, true] {
            for pitch in [-0.41, 0., 0.19] {
                let base = BaseMotion {
                    pitch,
                    ..Default::default()
                };
                let rear = 0.39 + 0.065 * f32::from(vest);
                let hand = Vec3::new(0., 1.62, -rear)
                    + Quat::from_rotation_x(pitch.clamp(-0.4, 0.6))
                        * crate::body_pose::gait::free_wrist_offset(0., 0., 0.);
                let rest = BaseMotion {
                    free_hand: Some(hand),
                    ..base
                }
                .solve(None);
                for (g, t) in [
                    (Gesture::PackOpen, 0.),
                    (Gesture::PackClose, 1.),
                    (Gesture::PackWear, 1.),
                    (Gesture::Vest, 1.),
                    (Gesture::Helmet, 1.),
                ] {
                    let shown = g.sample("", t, base, true, vest);
                    for (a, b) in shown.body.iter().zip(rest) {
                        assert!(
                            a.abs_diff_eq(Mat4::from_translation(Vec3::Z * rear) * b, 0.0001),
                            "{g:?} {t}"
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn pack_holds_open_and_returns_to_its_socket() {
        for first in [true, false] {
            let f = |g: Gesture, t| {
                g.sample("backpack_tactical_med", t, Default::default(), first, true)
            };
            let open = f(Gesture::PackOpen, 1.);
            let closing = f(Gesture::PackClose, 0.);
            assert_eq!(open.body, closing.body);
            assert_eq!(open.root, closing.root);
            assert_eq!(open.flap, closing.flap);
            assert_ne!(open.flap, Mat4::IDENTITY);
            let at_rest = f(Gesture::PackClose, 1.);
            assert!(at_rest.root.abs_diff_eq(
                at_rest.body[2] * Mat4::from_translation(Vec3::new(0., -0.75, 0.085)),
                1e-5
            ));
        }
    }
    #[test]
    fn shoulder_loops_release_in_sequence_and_follow_the_bag_back() {
        for first in [false, true] {
            for id in [
                "backpack_tactical_med",
                "backpack_raid_large",
                "backpack_assault_small",
            ] {
                let sample = |g: Gesture, t| g.sample(id, t, Default::default(), first, false);
                let rest = sample(Gesture::PackOpen, 0.);
                let right = sample(Gesture::PackOpen, 0.105);
                let left = sample(Gesture::PackOpen, 0.28);
                assert_eq!(rest.straps, [Mat4::IDENTITY; 2]);
                assert_eq!(right.straps[0], Mat4::IDENTITY);
                assert!(right.straps[1].z_axis.length() > 1.2);
                assert!(left.straps[1].z_axis.length() < 0.3);
                assert!(left.straps[0].z_axis.length() > 1.2);
                for (pose, side, wrist) in [(right, 1., 7), (left, -1., 10)] {
                    let strap = pose.root * pose.straps[usize::from(side > 0.)];
                    let handle = strap.transform_point3(Vec3::new(side * 0.175, 0.64, -0.146));
                    assert!(pose.body[wrist].w_axis.truncate().distance(handle) < 0.16);
                }
                for g in [Gesture::PackOpen, Gesture::PackClose, Gesture::PackWear] {
                    let mut last = sample(g, 0.);
                    for step in 1..=200 {
                        let p = sample(g, step as f32 / 200.);
                        for i in [6, 7, 9, 10] {
                            let d = p.body[i].w_axis.distance(last.body[i].w_axis);
                            assert!(d < 0.064, "{g:?} {id} first={first} {step} {i} jump {d}");
                        }
                        if g == Gesture::PackOpen {
                            let back = sample(Gesture::PackClose, 1. - step as f32 / 200.);
                            for (a, b) in p.straps.iter().zip(back.straps) {
                                assert!(a.abs_diff_eq(b, 1e-5));
                            }
                        }
                        last = p;
                    }
                    if g != Gesture::PackOpen {
                        assert_eq!(last.straps, [Mat4::IDENTITY; 2]);
                    }
                }
            }
        }
    }

    #[test]
    fn equipment_settles_without_a_swap() {
        for first in [true, false] {
            for kind in [Gesture::Helmet, Gesture::Vest, Gesture::PackWear] {
                let p = kind.sample("", 1., Default::default(), first, false);
                let target = if kind == Gesture::Helmet {
                    p.body[1]
                } else {
                    p.body[2] * Mat4::from_translation(Vec3::NEG_Y * 0.75)
                };
                assert!(p.root.abs_diff_eq(target, 1e-5));
            }
        }
    }
}
