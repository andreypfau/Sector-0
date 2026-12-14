use crate::{BodyZone, MedItemKind};
use glam::{Quat, Vec3};
/// Deterministic local-space joints for a timed item action. Y up, forward -Z.
/// The caller owns world-space rotation, action start tick and cancellation.
#[derive(Clone, Copy, Debug)]
pub struct TreatmentMotion {
    pub zone: BodyZone,
    pub item: MedItemKind,
    pub progress: f32,
    pub weight: f32,
    pub other: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Limb {
    pub root: Vec3,
    pub mid: Vec3,
    pub tip: Vec3,
}

#[derive(Clone, Copy, Debug)]
pub struct TreatmentPose {
    pub blend: f32,
    pub pelvis: Vec3,
    pub neck: Vec3,
    pub spine: Quat,
    pub look: Quat,
    pub right: Limb,
    pub left: Limb,
    pub right_leg: Limb,
    pub left_leg: Limb,
    pub tool_right: bool,
}

fn unit(s: f32) -> f32 {
    if s.is_finite() { s.clamp(0., 1.) } else { 0. }
}

fn ease(s: f32) -> f32 {
    let v = unit(s);
    v * v * (3. - 2. * v)
}

// Pin the goal to the reachable sphere *before* finding the elbow or knee.
// An unconstrained tip after solving the joint would stretch the skin.
fn bend(root: Vec3, goal: Vec3, pole: Vec3) -> Limb {
    let v = goal - root;
    let axis = v.try_normalize().unwrap_or(Vec3::NEG_Y);
    let half = v.length().clamp(0.012, 0.749) * 0.5;
    let away = (pole - axis * axis.dot(pole))
        .try_normalize()
        .unwrap_or_else(|| axis.any_orthonormal_vector());
    let mid = root + axis * half + away * (0.375_f32.powi(2) - half * half).sqrt();
    Limb {
        root,
        mid,
        tip: root + axis * 2. * half,
    }
}

impl TreatmentMotion {
    pub fn sample(self, crouching: f32, prone: f32, slim: bool) -> TreatmentPose {
        self.sample_in_space(crouching, prone, slim, 0.)
    }

    /// Fold the hips back and bring the knee up when a wall blocks the
    /// usual forward bend. Limit the goals before solving either joint.
    pub fn sample_in_space(
        self,
        crouching: f32,
        prone: f32,
        slim: bool,
        wall: f32,
    ) -> TreatmentPose {
        use BodyZone::*;
        use MedItemKind::*;
        let t = unit(self.progress);
        let blend = unit(self.weight) * ease(t / 0.18) * ease((1. - t) / 0.16);
        let crouch = unit(crouching);
        let prone = unit(prone);
        let left_side = matches!(self.zone, LeftArm | LeftLeg);
        let side = if left_side { -1. } else { 1. };
        let tablets = matches!(self.item, AnalginBlister | CharcoalBlister);
        let legs = matches!(self.zone, LeftLeg | RightLeg) && !self.other && !tablets;
        let arms = matches!(self.zone, LeftArm | RightArm) && !self.other && !tablets;
        let work = ease((t - 0.18) / 0.64);
        let turns = match self.item {
            AsepticBandage => 2.,
            TourniquetCat => 1.,
            AluSplint => 0.5,
            _ => 0.,
        };
        let phase = work * turns * std::f32::consts::TAU;
        let (s, c) = phase.sin_cos();
        let lower = if legs {
            1.
        } else if self.other {
            0.45
        } else {
            0.
        };
        let hip = Vec3::new(
            -side * lower * 0.045,
            0.753 - 0.19 * crouch - 0.21 * lower * (1. - crouch),
            0.11 * crouch + 0.12 * lower,
        );
        let tuck = unit(wall);
        let folded = if legs {
            Vec3::new(hip.x, 0.45 - 0.04 * crouch, 0.39)
        } else {
            Vec3::new(hip.x, hip.y.min(0.65), 0.31)
        };
        let pelvis = hip
            .lerp(folded, tuck)
            .lerp(Vec3::new(0., 0.19, 0.38), prone);
        let lean = -0.07 - 0.16 * crouch - lower * (0.95 - 0.12 * crouch);
        let lean = lean + ((if legs { -0.23 } else { -0.12 }) - lean) * tuck;
        let spine = Quat::from_rotation_x(lean + (-1.47 - lean) * prone);
        let neck = pelvis + spine * Vec3::Y * 0.75;
        let look = Quat::from_rotation_x(-0.2 - (0.6 - 0.32 * tuck) * lower - 0.55 * prone);
        let foot = |x: f32| {
            let forward = if x == side && legs { 0.29 } else { 0. };
            let goal = Vec3::new(0.14 * x, 0.014, -forward)
                .lerp(Vec3::new(0.14 * x, 0.014 + forward * 0.46, 0.05), tuck)
                .lerp(Vec3::new(0.18 * x, 0.14, 1.095), prone);
            bend(
                pelvis + Vec3::X * (0.125 * x),
                goal,
                Vec3::new(x * 0.36 * tuck, 0., -1.).lerp(Vec3::new(x, -0.1, 0.), prone),
            )
        };
        let right_leg = foot(1.);
        let left_leg = foot(-1.);
        let knee = if left_side {
            left_leg.mid
        } else {
            right_leg.mid
        };
        let span = if slim { 0.33 } else { 0.37 };
        let hand = |x: f32| {
            let shoulder = neck + Vec3::X * (x * span);
            let held_side = x == side;
            let goal = if self.other {
                neck + Vec3::new(0.15 * x, -0.22 + 0.04 * s * x, -0.57 - 0.04 * c * x)
            } else if tablets {
                let raise = ease((t - 0.29) / 0.24) * ease((0.79 - t) / 0.17);
                if x > 0. {
                    neck + Vec3::new(0.09, -0.26 + 0.39 * raise, -0.46 + 0.19 * raise)
                } else {
                    neck + Vec3::new(-0.18, -0.29, -0.47)
                }
            } else if arms {
                if held_side {
                    neck + Vec3::new(0.035 * side, -0.24, -0.64)
                } else {
                    // Trace the near and far sides of the raised sleeve in sequence.
                    neck + Vec3::new(
                        -side * (0.105 + 0.058 * c),
                        -0.28 + 0.151 * s,
                        -0.37 - 0.13 * work - 0.06 * c,
                    )
                }
            } else if legs {
                knee + Vec3::new(
                    x * (0.15 + 0.032 * c),
                    0.085 - 0.064 * work + 0.082 * s * x * side,
                    -0.113 - 0.069 * c * x * side,
                )
            } else {
                let lift = match self.zone {
                    Head => 0.12,
                    Thorax => -0.235,
                    _ => -0.46,
                };
                neck + Vec3::new(0.165 * x, lift + 0.048 * s * x, -0.28 - 0.04 * c * x)
            };
            let mut goal = goal;
            goal.z = goal.z.max(-0.98 + 0.9 * tuck);
            // Prone elbows stay in front of the chest and above the ground.
            let low = neck
                + Vec3::new(
                    0.16 * x,
                    -0.028 + 0.023 * s * x * side,
                    -0.48 - 0.09 * c * x * side,
                );
            bend(
                shoulder,
                goal.lerp(low, prone),
                Vec3::new(x * 0.52, -1. + prone, 0.22),
            )
        };
        TreatmentPose {
            blend,
            pelvis,
            neck,
            spine,
            look,
            right: hand(1.),
            left: hand(-1.),
            right_leg,
            left_leg,
            tool_right: !arms || left_side,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn close_wall_keeps_head_knees_and_hands_out_of_the_stone() {
        for zone in [
            BodyZone::RightLeg,
            BodyZone::LeftLeg,
            BodyZone::LeftArm,
            BodyZone::RightArm,
        ] {
            for i in 0..=20 {
                for crouch in [0., 1.] {
                    let motion = action(zone, i as f32 / 20.);
                    let p = motion.sample_in_space(crouch, 0., false, 1.);
                    let head = p.neck + p.look * Vec3::new(0., 0.215, -0.01);
                    assert!(head.z >= 0.06, "head {head:?} {zone:?}");
                    for arm in [p.left, p.right, p.left_leg, p.right_leg] {
                        assert!(arm.mid.z >= -0.12 && arm.tip.z >= -0.12, "{zone:?} {arm:?}");
                        assert!((arm.mid.distance(arm.tip) - 0.375).abs() < 0.0001);
                        assert!((arm.mid.distance(arm.root) - 0.375).abs() < 0.0001);
                    }
                }
            }
        }
    }

    fn action(zone: BodyZone, t: f32) -> TreatmentMotion {
        TreatmentMotion {
            zone,
            item: MedItemKind::AsepticBandage,
            progress: t,
            weight: 1.0,
            other: false,
        }
    }
    #[test]
    fn left_and_right_mirror_and_do_not_stretch() {
        for crouch in [0., 1.] {
            for i in 0..101 {
                let t = i as f32 / 100.;
                for (left, right) in [
                    (BodyZone::LeftArm, BodyZone::RightArm),
                    (BodyZone::LeftLeg, BodyZone::RightLeg),
                ] {
                    let a = action(left, t).sample(crouch, 0., false);
                    let b = action(right, t).sample(crouch, 0., false);
                    let mirror = Vec3::new(-1., 1., 1.);
                    assert!((a.right.tip * mirror).distance(b.left.tip) < 1e-4);
                    assert!((a.left.mid * mirror).distance(b.right.mid) < 1e-4);
                    for l in [a.right, a.left, a.right_leg, a.left_leg] {
                        assert!((l.root.distance(l.mid) - 0.375).abs() < 0.001);
                        assert!((l.mid.distance(l.tip) - 0.375).abs() < 0.001);
                    }
                }
            }
        }
    }
    #[test]
    fn arm_reaches_out_and_leg_uses_two_hands() {
        let arm = action(BodyZone::LeftArm, 0.5).sample(0., 0., false);
        assert!(arm.left.tip.z < -0.5);
        assert!(arm.left.tip.y > 1.06);
        let leg = action(BodyZone::LeftLeg, 0.5).sample(0., 0., false);
        assert!(leg.neck.y < arm.neck.y - 0.31);
        for hand in [leg.left.tip, leg.right.tip] {
            assert!(hand.distance(leg.left_leg.mid) < 0.34, "{leg:?}");
        }
        assert!(leg.left.tip.distance(leg.right.tip) > 0.21);
    }
    #[test]
    fn fade_cancels_without_a_phase_jump_or_invalid_samples() {
        let mut a = action(BodyZone::Thorax, 0.48);
        let p = a.sample(0., 0., false);
        a.weight = 0.35;
        let q = a.sample(0., 0., false);
        assert_eq!(p.left.tip, q.left.tip);
        assert!((q.blend - 0.35).abs() < 0.001);
        assert_eq!(
            action(BodyZone::RightArm, 1.).sample(0., 0., false).blend,
            0.
        );
        a.progress = f32::NAN;
        let safe = a.sample(f32::NAN, f32::INFINITY, false);
        assert!(safe.left.tip.is_finite() && safe.blend == 0.);
    }
}
