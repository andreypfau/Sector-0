mod assist;
pub mod balance;
pub mod fall;
pub mod footwork;
pub mod gait;
pub mod gesture;
pub mod locomotion;
pub mod prop;
mod rig;
mod space;
mod surface;
use crate::{BodyZone, MedItemKind};
pub use assist::{PatientStep, front_surface};
use glam::{Quat, Vec3};
pub use rig::*;
pub use space::{BodySpace, above_support};
pub use surface::skin_contact;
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

fn beat(t: f32, start: f32, peak: f32, end: f32) -> f32 {
    ease((t - start) / (peak - start)) * ease((end - t) / (end - peak))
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

/// Two turns around the four faces of a block-style limb. The renderer and
/// arm solver use the same path, including the direction on mirrored limbs.
#[derive(Clone, Copy, Debug)]
pub struct Winding {
    pub corner: Vec3,
    pub along: f32,
}

impl Winding {
    pub const EDGES: usize = 8;
    pub fn progress(t: f32) -> f32 {
        // Short ease-in/out with a nearly constant speed through both passes.
        let u = unit((t - 0.22) / 0.62);
        let ramp = u.min(1. - u);
        let d = if ramp < 0.12 {
            ramp * ramp / 0.24
        } else {
            ramp - 0.06
        };
        if u < 0.5 { d / 0.88 } else { 1. - d / 0.88 }
    }

    pub fn at(zone: BodyZone, progress: f32) -> Self {
        let p = unit(progress);
        let turn = p * Self::EDGES as f32;
        let mirror = if matches!(zone, BodyZone::LeftArm | BodyZone::LeftLeg) {
            1.
        } else {
            -1.
        };
        let u = turn.fract() * 2. - 1.;
        let (x, z) = match turn as u8 % 4 {
            0 => (1., u),
            1 => (-u, 1.),
            2 => (-1., -u),
            _ => (u, -1.),
        };
        let leg = matches!(zone, BodyZone::LeftLeg | BodyZone::RightLeg);
        Self {
            corner: Vec3::new(mirror * x, 0., z),
            along: if leg {
                0.53 - 0.34 * p
            } else {
                0.75 - 0.52 * p
            },
        }
    }
}

fn safe_rotation_arc(from: Vec3, to: Vec3, fallback_axis: Vec3) -> Quat {
    let dot = from.dot(to);
    if dot < -0.96 {
        // Near 180° antipode: pitch smoothly around the anatomical flexion axis instead of
        // twisting around an arbitrary perpendicular axis (which creates an hourglass/bowtie limb).
        Quat::from_axis_angle(fallback_axis.normalize_or(Vec3::X), std::f32::consts::PI)
    } else {
        Quat::from_rotation_arc(from, to)
    }
}

impl Limb {
    /// Parallel transport the section through the joint. The skin and
    /// bandage share these frames even for a sharply flexed elbow or high-raised thigh.
    pub fn rotations(self) -> [Quat; 3] {
        let u = (self.mid - self.root).normalize_or(Vec3::NEG_Y);
        let v = (self.tip - self.mid).normalize_or(u);
        let upper = safe_rotation_arc(Vec3::NEG_Y, u, Vec3::X);
        let lower_raw = safe_rotation_arc(u, v, upper * Vec3::X) * upper;
        let lower = if upper.dot(lower_raw) < 0.0 {
            -lower_raw
        } else {
            lower_raw
        };
        [upper, upper.slerp(lower, 0.5), lower]
    }
}

impl TreatmentMotion {
    /// Signed gesture on the action clock. The supported side responds to
    /// the change of load, while the other wrist carries the prop. No wall
    /// clock offsets: release, replay and the observer use the same pose.
    pub fn gesture(self) -> f32 {
        use MedItemKind::*;
        let t = unit(self.progress);
        let b = |a, p, z| beat(t, a, p, z);
        match self.item {
            FieldPlaster => {
                b(0.10, 0.32, 0.52) - 0.85 * b(0.46, 0.62, 0.79) + 0.43 * b(0.73, 0.83, 0.95)
            }
            AsepticBandage => {
                b(0.08, 0.21, 0.38) - 0.64 * b(0.30, 0.46, 0.60) + 0.70 * b(0.55, 0.69, 0.80)
                    - 0.50 * b(0.76, 0.84, 0.96)
            }
            TourniquetCat => {
                b(0.13, 0.28, 0.42) - 0.76 * b(0.32, 0.45, 0.54) + b(0.48, 0.62, 0.72)
                    - 0.88 * b(0.68, 0.80, 0.91)
            }
            AluSplint => {
                b(0.08, 0.25, 0.40) - b(0.32, 0.43, 0.54) + 0.58 * b(0.48, 0.59, 0.69)
                    - b(0.65, 0.78, 0.90)
            }
            IfakMedkit => {
                b(0.05, 0.22, 0.33) - 0.72 * b(0.26, 0.39, 0.49) + 0.90 * b(0.43, 0.57, 0.68)
                    - b(0.62, 0.76, 0.91)
            }
            CmsKit => {
                -0.5 * b(0.08, 0.23, 0.35) + b(0.28, 0.42, 0.55) - 0.78 * b(0.51, 0.61, 0.68)
                    + b(0.63, 0.77, 0.92)
            }
            AnalginBlister => {
                b(0.10, 0.26, 0.41) - b(0.35, 0.56, 0.77) + 0.36 * b(0.71, 0.81, 0.94)
            }
            CharcoalBlister => {
                -b(0.09, 0.22, 0.36) + b(0.30, 0.47, 0.64) - 0.62 * b(0.59, 0.74, 0.89)
            }
            AdrenalineSyringe => {
                b(0.10, 0.25, 0.40) - b(0.34, 0.49, 0.66) + 0.56 * b(0.58, 0.74, 0.88)
            }
            MorphineSyringe => {
                -0.57 * b(0.08, 0.31, 0.45) + b(0.36, 0.50, 0.65) - 0.74 * b(0.55, 0.69, 0.90)
            }
        }
    }

    /// Timing of the working hand. Zero presents the item, one establishes
    /// contact. Most actions include a short pause against the selected limb.
    pub fn contact(self) -> f32 {
        self.contact_phase() * unit(self.weight)
    }

    /// The rigid joint solver already fades from the sampled pose to rest.
    /// Releasing the button must not seek within the clip while fading.
    pub fn contact_phase(self) -> f32 {
        use MedItemKind::*;
        let t = unit(self.progress);
        let (start, press, lift, away) = match self.item {
            AsepticBandage if self.other || self.central_dressing() => (0.14, 0.27, 0.82, 0.935),
            FieldPlaster => (0.31, 0.54, 0.78, 0.91),
            AdrenalineSyringe | MorphineSyringe => (0.43, 0.64, 0.83, 0.95),
            TourniquetCat => (0.13, 0.28, 0.83, 0.94),
            AluSplint => (0.20, 0.36, 0.81, 0.93),
            IfakMedkit | CmsKit => (0.26, 0.45, 0.66, 0.82),
            _ => return 0.,
        };
        ease((t - start) / (press - start)) * ease((away - t) / (away - lift))
    }

    /// Front face of the receiver's skin. The roll passes across the cloth
    /// twice while the free hand holds the other end in place.
    pub fn central_dressing(self) -> bool {
        !self.other
            && !self.zone.is_limb()
            && matches!(
                self.item,
                MedItemKind::AsepticBandage | MedItemKind::FieldPlaster
            )
    }

    pub fn dressing_x(self) -> f32 {
        if self.item == MedItemKind::AsepticBandage {
            let turn = Winding::progress(self.progress) * std::f32::consts::TAU;
            0.045 - 0.123 * turn.cos()
        } else if self.zone == BodyZone::Head {
            0.094
        } else {
            0.
        }
    }

    fn applying_hand(self, neck: Vec3, spine: Quat, look: Quat, x: f32) -> Vec3 {
        let head = self.zone == BodyZone::Head;
        let (origin, rot) = if head {
            (neck + look * Vec3::new(0., 0.215, -0.01), look)
        } else {
            (
                neck - spine
                    * Vec3::Y
                    * if self.zone == BodyZone::Thorax {
                        0.195
                    } else {
                        0.57
                    },
                spine,
            )
        };
        let open = 1. - self.contact_phase();
        let working = x > 0.;
        let side = if working {
            self.dressing_x() + 0.12 + 0.045 * open
        } else {
            -0.185 - 0.04 * open
        };
        let height = if head {
            0.093 - 0.24 * open
        } else {
            0.06 * open
        };
        let depth = if head { 4.5 / 16. } else { 2.25 / 16. };
        let clearance = if working && self.item == MedItemKind::AsepticBandage {
            0.148
        } else {
            0.119
        };
        origin + rot * Vec3::new(side, height, -depth - clearance - 0.12 * open)
    }

    pub fn presents_arm(self) -> bool {
        !self.other
            && !self.item.is_blister()
            && matches!(self.zone, BodyZone::LeftArm | BodyZone::RightArm)
    }

    pub fn presents_leg(self) -> bool {
        !self.other
            && !self.item.is_blister()
            && matches!(self.zone, BodyZone::LeftLeg | BodyZone::RightLeg)
    }

    pub fn contact_along(self) -> f32 {
        match self.item {
            MedItemKind::TourniquetCat => 0.25,
            MedItemKind::AluSplint => 0.48,
            MedItemKind::FieldPlaster => 0.52,
            _ => 0.60,
        }
    }

    pub fn working_normal(self, axis: Vec3) -> Vec3 {
        let side = if matches!(self.zone, BodyZone::LeftArm | BodyZone::LeftLeg) {
            1.
        } else {
            -1.
        };
        let aim = if self.presents_leg() {
            Vec3::new(side * 0.52, 0., -1.)
        } else {
            Vec3::new(side, 0.92, 0.57)
        };
        (aim - axis * axis.dot(aim)).normalize_or(Vec3::Y)
    }

    pub fn sleeve_offset(self, prone: f32, wall: f32) -> Vec3 {
        if self.presents_arm() {
            Vec3::new(0., -0.165, -0.158) * (1. - unit(wall)) * (1. - unit(prone))
        } else {
            Vec3::ZERO
        }
    }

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
        let (enter, exit) = match self.item {
            FieldPlaster => (0.285, 0.225),
            AnalginBlister | CharcoalBlister => (0.24, 0.21),
            AsepticBandage => (0.216, 0.16),
            _ => (0.22, 0.19),
        };
        let blend = unit(self.weight) * ease(t / enter) * ease((1. - t) / exit);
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
        } else if self.other && self.zone.is_leg() {
            0.96
        } else if self.other {
            0.45
        } else {
            0.
        };
        let winding = self.item == AsepticBandage && !self.other;
        let knee_bend = if legs {
            0.083
        } else if self.other && self.zone.is_leg() {
            0.134
        } else {
            0.
        };
        let hip = Vec3::new(
            -side * lower * 0.045,
            0.753 - 0.19 * crouch - 0.21 * lower * (1. - crouch) - knee_bend,
            0.11 * crouch + 0.12 * lower,
        );
        let tuck = unit(wall);
        let free = (1. - prone) * (1. - tuck);
        let accent = self.gesture();
        let response = if self.other { 0. } else { accent * free };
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
        let reach = if arms {
            -side * 0.3 * (1. - tuck) * (1. - prone)
        } else {
            0.
        };
        let tilt = -side * knee_bend * (1. - tuck) * (1. - prone);
        // The small counter-turn is centred at the pelvis. Boots stay planted
        // and the planted posture still takes precedence beside a wall.
        let spine = Quat::from_rotation_z(tilt + side * response * 0.023)
            * Quat::from_rotation_x(lean + (-1.47 - lean) * prone + response * 0.033)
            * Quat::from_rotation_y(reach);
        let neck = pelvis + spine * Vec3::Y * 0.75;
        let look = Quat::from_rotation_y(-side * response * 0.065)
            * Quat::from_rotation_x(if arms {
                -0.03 - 0.72 * prone + 0.045 * response
            } else {
                -0.2 - (0.6 - 0.32 * tuck) * lower - 0.55 * prone + 0.055 * response
            });
        let foot = |x: f32| {
            let forward = if x == side && legs { 0.29 } else { 0. };
            // Step the supporting foot back and turn its knee out before
            // passing the roll behind the opposite shin.
            let support = if legs && x != side { 1. - prone } else { 0. };
            let goal = Vec3::new(0.14 * x, 0.014, -forward)
                .lerp(Vec3::new(0.14 * x, 0.014 + forward * 0.46, 0.05), tuck)
                .lerp(Vec3::new(0.18 * x, 0.14, 1.095), prone)
                + Vec3::new(0.21 * x, 0., 0.26) * support;
            bend(
                pelvis + Vec3::X * (0.125 * x),
                goal,
                Vec3::new(x * 0.36 * tuck, 0., -1.)
                    .lerp(Vec3::new(x, -0.1, 0.), prone)
                    .lerp(Vec3::new(x, 0., -0.1), support),
            )
        };
        let right_leg = foot(1.);
        let left_leg = foot(-1.);
        let span = if slim { 0.33 } else { 0.37 };
        // Let the shoulders roll forward and down as the player presents the
        // sleeve. Winding up at neck height would intersect the chin.
        let working = neck + self.sleeve_offset(prone, tuck);
        let shoulder_of = |x: f32| working + spine * Vec3::X * (x * span);
        let path = Winding::at(self.zone, Winding::progress(t));
        // The presented palm points across the chest. Draw its elbow
        // forward so the free forearm can work around the fingertip end.
        let present = if arms && winding { free } else { 0. };
        let presented_pole =
            Vec3::new(side * 0.16, -1., 0.).lerp(Vec3::new(side * 0.045, -2.48, -2.12), present);
        let sleeve = if arms {
            let shoulder = shoulder_of(side);
            let mut wrist = working
                + Vec3::new(-side * 0.056, -0.25, -0.465)
                    .lerp(Vec3::new(-side * 0.081, -0.239, -0.317), present)
                + Vec3::new(side * 0.028, 0.026, -0.014) * response;
            wrist.z = wrist.z.max(-0.98 + 0.9 * tuck);
            Some(bend(shoulder, wrist, presented_pole))
        } else {
            None
        };
        let hand = |x: f32| {
            let shoulder = shoulder_of(x);
            let held_side = x == side;
            let mut sweep = Vec3::ZERO;
            let goal = if self.other {
                neck + Vec3::new(0.15 * x, -0.22 + 0.04 * s * x, -0.57 - 0.04 * c * x)
            } else if tablets {
                let raise = if self.item == AnalginBlister {
                    ease((t - 0.29) / 0.24) * ease((0.79 - t) / 0.17)
                } else {
                    ease((t - 0.35) / 0.22) * ease((0.83 - t) / 0.19)
                };
                let gather = beat(t, 0.10, 0.28, 0.44);
                if !held_side {
                    neck + Vec3::new(
                        x * (0.14 - 0.065 * raise - 0.037 * gather),
                        -0.26 + 0.39 * raise + 0.038 * gather,
                        -0.46 + 0.19 * raise - 0.057 * (4. * raise * (1. - raise)),
                    )
                } else {
                    neck + Vec3::new(x * (0.18 + 0.07 * raise), -0.29 - 0.05 * raise, -0.47)
                        + Vec3::new(x * 0.028, 0.036, -0.027) * response
                }
            } else if self.central_dressing() {
                self.applying_hand(neck, spine, look, x)
            } else if let Some(raised) = sleeve {
                if held_side {
                    raised.tip
                } else if !winding {
                    let axis = (raised.tip - raised.mid).normalize_or(Vec3::NEG_Y);
                    let normal = self.working_normal(axis);
                    let reach = match self.item {
                        FieldPlaster => 0.263,
                        TourniquetCat => 0.28,
                        AluSplint => 0.295,
                        AdrenalineSyringe | MorphineSyringe => 0.342,
                        _ => 0.365,
                    };
                    let anchor = raised.mid.lerp(raised.tip, self.contact_along());
                    let lift = 1. - self.contact_phase();
                    anchor
                        + normal * (reach + 0.115 * lift)
                        + axis * ((0.083 + 0.042 * response) * lift)
                        + normal.cross(axis) * (x * 0.037 * response)
                } else {
                    let [_, elbow, wrist] = raised.rotations();
                    // The fabric follows each straight face. The hand
                    // rounds the corner in a continuous arc instead of
                    // accelerating in the middle of every square edge.
                    let angle = Winding::progress(t) * 2. * std::f32::consts::TAU
                        - std::f32::consts::FRAC_PI_4;
                    let (sz, cx) = angle.sin_cos();
                    let arc = Vec3::new(x * cx, 0., sz);
                    let around = (elbow * arc).lerp(wrist * arc, path.along);
                    let axis = (raised.tip - raised.mid).normalize_or(Vec3::NEG_Y);
                    let radial = (around - axis * around.dot(axis)).normalize_or(Vec3::X * x);
                    sweep = radial;
                    // Leave a cuff-width of clearance beyond the hand.
                    // The flexible leader reaches back to the laid strip.
                    let along =
                        path.along + (1.445 - 0.022 * Winding::progress(t) - path.along) * present;
                    let clearance = 0.25
                        + present * (0.054 - 0.075 * ease(radial.z * 1.5) * ease(radial.y * 1.45));
                    raised.mid.lerp(raised.tip, along) + radial * clearance
                }
            } else if winding && legs {
                let shin = if left_side { left_leg } else { right_leg };
                let axis = (shin.tip - shin.mid).normalize_or(Vec3::NEG_Y);
                let front = axis.cross(Vec3::X).normalize_or(Vec3::Z);
                // Both hands take the cloth at the middle of the front and
                // back faces. The free hand stays outside the opposite edge.
                let side_reach = (path.corner.x * x).max(0.);
                let contact = shin.mid.lerp(shin.tip, path.along);
                contact
                    + Vec3::X * x * (0.132 + 0.092 * side_reach)
                    + front * (0.184 * path.corner.z)
            } else if legs {
                let shin = if left_side { left_leg } else { right_leg };
                let axis = (shin.tip - shin.mid).normalize_or(Vec3::NEG_Y);
                let anchor = shin.mid.lerp(shin.tip, self.contact_along());
                if held_side {
                    anchor + Vec3::new(0.215 * x, 0.03, -0.048) - axis * (response * 0.048)
                } else {
                    anchor
                        + self.working_normal(axis) * (0.27 + 0.075 * (1. - self.contact_phase()))
                        + axis * (response * 0.032)
                }
            } else if matches!(self.item, IfakMedkit | CmsKit) {
                let open = ease((t - 0.10) / 0.23) * ease((0.93 - t) / 0.20);
                let high = if self.zone == Head { 0.08 } else { 0. };
                // Stagger the carrying and free hands. The latter clears the
                // lid on opening, dips inwards, then peels away on closing.
                if x > 0. {
                    neck + Vec3::new(
                        0.22 - 0.07 * open + 0.020 * response,
                        -0.46 + high + 0.10 * open + 0.028 * response,
                        -0.33 - 0.095 * open - 0.025 * response,
                    )
                } else {
                    neck + Vec3::new(
                        -0.31 + 0.19 * open - 0.049 * response,
                        -0.33 + high + 0.115 * open + 0.070 * response,
                        -0.36 - 0.033 * open + 0.060 * response,
                    )
                }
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
                    -0.028 + 0.023 * s * x * side + 0.021 * accent,
                    -0.48 - 0.09 * c * x * side + 0.036 * accent * x * side,
                );
            let pole = if sleeve.is_some() && held_side {
                presented_pole.lerp(Vec3::X * x, prone)
            } else {
                Vec3::new(x * 0.52, -1. + prone, 0.22)
                    .lerp(Vec3::new(x * 1.82, -0.67, 0.21) + sweep * 0.2, present)
            };
            bend(
                shoulder,
                if self.central_dressing() {
                    goal
                } else {
                    goal.lerp(low, prone)
                },
                pole,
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
            tool_right: if winding && legs {
                path.corner.x >= 0.
            } else if tablets {
                !left_side
            } else {
                !(arms || legs) || left_side
            },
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
    fn held_items_keep_an_active_hand_through_the_middle_of_the_clip() {
        use MedItemKind::*;
        for (item, zone) in [
            (FieldPlaster, BodyZone::RightArm),
            (AsepticBandage, BodyZone::LeftArm),
            (TourniquetCat, BodyZone::LeftLeg),
            (AluSplint, BodyZone::RightLeg),
            (IfakMedkit, BodyZone::Stomach),
            (CmsKit, BodyZone::LeftArm),
            (AnalginBlister, BodyZone::Head),
            (CharcoalBlister, BodyZone::Head),
            (AdrenalineSyringe, BodyZone::LeftArm),
            (MorphineSyringe, BodyZone::LeftArm),
        ] {
            let at = |t| {
                TreatmentMotion {
                    item,
                    ..action(zone, t)
                }
                .sample(0., 0., false)
            };
            for start in [0.26, 0.46, 0.61] {
                let a = at(start);
                let mut travel = 0_f32;
                for step in 1..=16 {
                    let b = at(start + step as f32 * 0.01);
                    travel = travel
                        .max(a.right.tip.distance(b.right.tip))
                        .max(a.left.tip.distance(b.left.tip));
                }
                assert!(travel > 0.009, "{item:?} froze at {start}: {travel}");
            }
        }
    }

    #[test]
    fn similar_props_have_different_hand_paths() {
        use MedItemKind::*;
        for (a, b, zone) in [
            (AnalginBlister, CharcoalBlister, BodyZone::Head),
            (AdrenalineSyringe, MorphineSyringe, BodyZone::LeftArm),
            (CmsKit, IfakMedkit, BodyZone::LeftArm),
        ] {
            let mut gap = 0_f32;
            for i in 1..=40 {
                let sample = |item| {
                    TreatmentMotion {
                        item,
                        ..action(zone, i as f32 / 40.)
                    }
                    .sample(0., 0., false)
                };
                let (p, q) = (sample(a), sample(b));
                gap = gap
                    .max(p.left.tip.distance(q.left.tip))
                    .max(p.right.tip.distance(q.right.tip));
            }
            assert!(gap > 0.045, "{a:?} and {b:?} share their path: {gap}");
        }
    }
    #[test]
    fn hand_roles_and_presented_arms_mirror_for_each_handheld_item() {
        use MedItemKind::*;
        for item in [
            FieldPlaster,
            TourniquetCat,
            AluSplint,
            IfakMedkit,
            CmsKit,
            AdrenalineSyringe,
            MorphineSyringe,
            AnalginBlister,
            CharcoalBlister,
        ] {
            for slim in [false, true] {
                for step in 0..=50 {
                    let sample = |zone| {
                        TreatmentMotion {
                            item,
                            ..action(zone, step as f32 / 50.)
                        }
                        .sample(0., 0., slim)
                    };
                    let a = sample(BodyZone::LeftArm);
                    let b = sample(BodyZone::RightArm);
                    let mirror = Vec3::new(-1., 1., 1.);
                    assert_ne!(a.tool_right, b.tool_right, "{item:?}");
                    assert!(a.left.tip.distance(b.right.tip * mirror) < 0.0001);
                    assert!(a.right.tip.distance(b.left.tip * mirror) < 0.0001);
                    if item.is_blister() {
                        assert!(!a.tool_right && a.left.tip.y < a.neck.y - 0.18);
                        if step == 30 {
                            assert!(a.right.tip.y > a.neck.y + 0.06);
                        }
                    } else {
                        assert!(a.tool_right);
                        let axis = a.left.tip - a.left.mid;
                        let point = a.left.mid
                            + axis
                                * ((a.right.tip - a.left.mid).dot(axis) / axis.length_squared())
                                    .clamp(0., 1.);
                        let gap = point.distance(a.right.tip);
                        assert!(
                            (0.225..=0.56).contains(&gap),
                            "{item:?} slim={slim} step={step} gap={gap}"
                        );
                    }
                }
            }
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
    fn roll_passes_between_both_hands_and_advances_up_the_shin() {
        for zone in [BodyZone::LeftLeg, BodyZone::RightLeg] {
            let mut passes = 0;
            let mut previous = None;
            let mut highest = 0_f32;
            let mut lowest = 1_f32;
            for step in 22..=84 {
                let pose = action(zone, step as f32 * 0.01).sample(0., 0., false);
                let leg = if zone == BodyZone::LeftLeg {
                    pose.left_leg
                } else {
                    pose.right_leg
                };
                let wrist = if pose.tool_right {
                    pose.right.tip
                } else {
                    pose.left.tip
                };
                let along = (wrist - leg.mid).dot((leg.tip - leg.mid).normalize()) / 0.375;
                highest = highest.max(along);
                lowest = lowest.min(along);
                if previous.is_some_and(|p| p != pose.tool_right) {
                    passes += 1;
                }
                previous = Some(pose.tool_right);
                assert!(pose.left.tip.distance(pose.right.tip) > 0.21);
            }
            assert!(passes >= 4, "one hand held the roll: {passes}");
            assert!(highest > 0.33 && lowest < 0.24, "{lowest} {highest}");
        }
    }

    #[test]
    fn working_wrist_goes_around_the_raised_sleeve_without_crossing_its_axis() {
        for slim in [false, true] {
            for crouch in [0., 1.] {
                let mut last: Option<Vec3> = None;
                let mut angle = 0.;
                for step in 0..=120 {
                    let p = action(BodyZone::LeftArm, 0.22 + 0.62 * step as f32 / 120.)
                        .sample(crouch, 0., slim);
                    let axis = (p.left.tip - p.left.mid).normalize();
                    let delta = p.right.tip - p.left.mid;
                    let radius = delta - axis * delta.dot(axis);
                    assert!(radius.length() > 0.193, "{step} radius {}", radius.length());
                    let radial = radius.normalize();
                    if let Some(v) = last {
                        angle += axis.dot(v.cross(radial)).atan2(v.dot(radial));
                    }
                    last = Some(radial);
                }
                assert!(
                    (angle.abs() - std::f32::consts::TAU * 2.).abs() < 0.2,
                    "angle {angle}"
                );
            }
        }
    }

    #[test]
    fn winding_arm_keeps_the_working_sleeve_outside_the_presented_forearm() {
        for slim in [false, true] {
            for zone in [BodyZone::LeftArm, BodyZone::RightArm] {
                for step in 0..=124 {
                    let p = action(zone, 0.22 + step as f32 * 0.005).sample(0., 0., slim);
                    let (arm, hand) = if zone == BodyZone::LeftArm {
                        (p.left, p.right)
                    } else {
                        (p.right, p.left)
                    };
                    assert!((arm.tip.x - arm.mid.x).abs() > 0.28);
                    for i in 0..=10 {
                        let point = hand.mid.lerp(hand.tip, i as f32 / 10.);
                        let axis = arm.tip - arm.mid;
                        let t = (point - arm.mid).dot(axis) / axis.length_squared();
                        let near = arm.mid + axis * t.clamp(0., 1.);
                        let gap = near.distance(point);
                        assert!(gap >= 0.247, "{slim} {zone:?} step {step}, gap {gap}");
                    }
                }
            }
        }
    }

    #[test]
    fn wrapping_hands_clear_the_face_in_the_observer_view() {
        for slim in [false, true] {
            for zone in [BodyZone::LeftArm, BodyZone::RightArm] {
                for crouch in [0., 1.] {
                    for step in 0..=120 {
                        let p =
                            action(zone, 0.22 + step as f32 / 120. * 0.62).sample(crouch, 0., slim);
                        let head = p.neck + p.look * Vec3::new(0., 0.215, -0.01);
                        for hand in [p.left, p.right] {
                            let in_face = p.look.inverse() * (hand.tip - head);
                            let gap = (in_face.abs() - Vec3::splat(0.25)).max(Vec3::ZERO).length();
                            assert!(
                                gap >= 0.15,
                                "{zone:?} step {step}, face clearance {gap} at {in_face:?}"
                            );
                        }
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
    fn release_keeps_both_wrist_targets_for_each_dressing_zone() {
        for zone in BodyZone::ALL {
            for item in [MedItemKind::AsepticBandage, MedItemKind::FieldPlaster] {
                let active = TreatmentMotion {
                    item,
                    ..action(zone, 0.66)
                };
                let before = active.sample(0., 0., false);
                let during = TreatmentMotion {
                    weight: 0.35,
                    ..active
                }
                .sample(0., 0., false);
                assert_eq!(before.left.tip, during.left.tip);
                assert_eq!(before.right.tip, during.right.tip);
                assert!(during.blend < before.blend);
            }
        }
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
