//! Model-space avatar frames. All distances are in blocks. +Y up, -Z forward.
//! This is also the order of the cross-sections of the player skin.
use super::{BodyZone, Limb, MedItemKind, TreatmentMotion, ease, unit};
use glam::{EulerRot, Mat4, Quat, Vec3};

pub const RINGS: usize = 17;
pub type Frames = [Mat4; RINGS];

/// Server ticks wrap. A sample just before the start belongs to the rest pose.
#[derive(Clone, Copy, Debug)]
pub struct TimedTreatment {
    pub started_tick: u32,
    pub duration_ticks: u16,
    pub item: MedItemKind,
    pub zone: BodyZone,
    pub other: bool,
}

fn elapsed(now: u32, start: u32) -> u32 {
    let n = now.wrapping_sub(start);
    if n > i32::MAX as u32 { 0 } else { n }
}

impl TimedTreatment {
    pub fn elapsed_ticks(self, tick: u32) -> u16 {
        elapsed(tick, self.started_tick).min(u32::from(self.duration_ticks)) as u16
    }
    /// Stop at the last authoritative frame, then release over 210 milliseconds.
    pub fn sample(self, tick: u32, partial: f32, cancelled: Option<u32>) -> TreatmentMotion {
        let phase = unit(partial);
        let stop = cancelled.filter(|at| tick.wrapping_sub(*at) <= i32::MAX as u32);
        let at = stop.unwrap_or(tick);
        let fraction = if stop.is_none() && tick.wrapping_sub(self.started_tick) <= i32::MAX as u32
        {
            phase
        } else {
            0.
        };
        let ticks = f32::from(self.elapsed_ticks(at)) + fraction;
        let release = stop.map_or(0., |at| elapsed(tick, at) as f32 + phase);
        TreatmentMotion {
            zone: self.zone,
            item: self.item,
            other: self.other,
            progress: unit(ticks / f32::from(self.duration_ticks.max(1))),
            weight: release_weight(release),
        }
    }
}

pub fn release_weight(ticks: f32) -> f32 {
    unit(1. - ticks.max(0.) / 4.2)
}

/// Inputs are stance blend weights, angles in radians and planted foot
/// offsets relative to the avatar. Leave yaw zero when a parent turns it.
#[derive(Clone, Copy, Debug, Default)]
pub struct BaseMotion {
    pub yaw: f32,
    pub pitch: f32,
    pub crouch: f32,
    pub prone: f32,
    pub slim: bool,
    pub wall: f32,
    pub sprint: f32,
    pub ads: f32,
    pub moving: f32,
    pub phase: f32,
    pub steps: [Vec3; 2],
    pub climbing: bool,
    pub progress: f32,
    pub ledge: Option<Vec3>,
    pub free_hand: Option<Vec3>,
}

pub fn frame(center: Vec3, rotation: Quat) -> Mat4 {
    Mat4::from_rotation_translation(rotation, center)
}
pub fn limb(root: Vec3, mid: Vec3, tip: Vec3) -> [Mat4; 3] {
    let [a, b, c] = Limb { root, mid, tip }.rotations();
    [frame(root, a), frame(mid, b), frame(tip, c)]
}
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Analytic law-of-cosines 2-bone IK solver for a joint chain (`shoulder -> elbow -> hand`).
#[must_use]
pub fn solve_two_bone_ik(
    shoulder: Vec3,
    hand: Vec3,
    pole_hint: Vec3,
    upper_len: f32,
    forearm_len: f32,
) -> Vec3 {
    let to_hand = hand - shoulder;
    let max_reach = (upper_len + forearm_len - 0.005).max(0.05);
    let min_reach = (upper_len - forearm_len).abs().max(0.05);
    let d = to_hand.length().clamp(min_reach, max_reach);
    let dir = to_hand.normalize_or_zero();
    if dir.length_squared() < 1e-6 {
        return shoulder + Vec3::new(0.0, -upper_len, 0.0);
    }
    let cos_a = ((upper_len * upper_len + d * d - forearm_len * forearm_len)
        / (2.0 * upper_len * d))
        .clamp(-1.0, 1.0);
    let sin_a = (1.0 - cos_a * cos_a).max(0.0).sqrt();

    let pole_vec = pole_hint - shoulder;
    let bend_dir = (pole_vec - dir * pole_vec.dot(dir)).normalize_or_zero();
    let bend_dir = if bend_dir.length_squared() > 1e-4 {
        bend_dir
    } else {
        Vec3::NEG_Y
    };
    shoulder + dir * (upper_len * cos_a) + bend_dir * (upper_len * sin_a)
}

fn reach(p: BaseMotion) -> f32 {
    if let Some(at) = p.ledge
        && p.climbing
    {
        // Release as the hips clear the lip, not at a fixed time in a clip.
        ease(p.progress / 0.14)
            * ease((1. - p.progress) / 0.22)
            * ease((at.y + 0.22) / 0.38)
            * ease((0.16 - at.z) / 0.32)
    } else {
        0.
    }
}

fn body_pose(p: BaseMotion) -> Frames {
    let mut body = [Mat4::IDENTITY; RINGS];
    let BaseMotion {
        prone,
        crouch,
        ads,
        phase,
        moving,
        ..
    } = p;
    let run = p.sprint * (1. - ads) * (1. - prone);
    let stride = phase.sin() * moving;
    let bounce = phase.cos().powi(2) * moving;
    let transfer = phase.cos() * moving;
    let crawl = prone * moving;
    let brace = if p.climbing {
        ease(p.progress / 0.18) * ease((1. - p.progress) / 0.24)
    } else {
        0.
    };
    let rise = ease((p.progress - 0.22) / 0.56);
    let pitch = p.pitch.clamp(-1.25, 1.25);
    let lean = mix(
        -0.09 - 0.18 * crouch - 0.19 * run - (0.28 + 0.18 * rise) * brace,
        -1.47 + 0.024 * crawl * (phase * 2.).sin(),
        prone,
    );
    let mut spine = Quat::from_euler(
        EulerRot::YXZ,
        -0.23 * (1. - prone) + 0.055 * stride + 0.075 * transfer * prone,
        lean,
        0.046 * transfer + 0.055 * stride * prone,
    );
    let mut pelvis = Vec3::new(
        (0.032 + prone * 0.032) * transfer,
        mix(
            0.757 - 0.20 * crouch - (0.052 + 0.036 * run) * bounce - 0.16 * brace,
            0.185 + 0.017 * crawl * phase.sin().powi(2),
            prone,
        ),
        0.11 * crouch + 0.38 * prone + brace * (0.08 - rise * 0.12),
    );
    if let Some(edge) = p.ledge {
        // Move the torso over the hands before solving the arms. Keeping the
        // shoulders upright here used to force IK to stop short of the block.
        let weight = reach(p);
        let high = ease((edge.y - 0.10) / 0.93);
        let tilt = Quat::from_rotation_x(mix(-1.22, -0.36, high));
        let neck = Vec3::new(
            edge.x * 0.78,
            (edge.y + 0.605).clamp(0.58, 1.43),
            edge.z + mix(0.02, 0.245, high),
        );
        pelvis = pelvis.lerp(neck - tilt * Vec3::Y * 0.75, weight);
        spine = spine.slerp(tilt, weight);
    }
    let neck = pelvis + spine * Vec3::Y * 0.75;
    let head_rot = Quat::from_rotation_x(pitch * mix(0.74, 0.35, prone));
    let head = neck
        + Vec3::new(
            -0.035 * ads - 0.115 * prone,
            mix(0.215, 0.105, prone),
            -0.245 * prone,
        );
    body[0] = frame(head + head_rot * Vec3::Y * 0.25, head_rot);
    body[1] = frame(head - head_rot * Vec3::Y * 0.25, head_rot);
    body[2] = frame(neck, spine);
    body[3] = frame(pelvis.lerp(neck, 0.5), spine);
    body[4] = frame(
        pelvis,
        spine.slerp(Quat::from_rotation_x(-1.47 * prone), 0.65),
    );

    for (i, (side, start)) in [(1., 11), (-1., 14)].into_iter().enumerate() {
        let hip = pelvis + Vec3::X * 0.125 * side;
        // Alternating knee tuck drives the hip shift during crawling.
        let tuck = (0.5 + 0.5 * phase.cos() * side) * moving;
        let stride = p.steps.get(i).copied().unwrap_or_default();
        let lead = if side > 0. { 1. - rise } else { rise };
        let step = Vec3::new(side * 0.13, 0.016, 0.) + stride * (1. - brace);
        let foot = (step + Vec3::new(0., 0.06 + 0.27 * lead, 0.19 - 0.37 * lead) * brace).lerp(
            Vec3::new(
                side * (0.18 + 0.11 * tuck),
                0.145 + 0.055 * tuck,
                1.095 - 0.18 * tuck,
            ),
            prone,
        );
        let pole = hip + Vec3::NEG_Z.lerp(Vec3::new(side, -0.18, 0.), prone);
        let mut knee = solve_two_bone_ik(hip, foot, pole, 0.375, 0.375);
        knee.y = knee.y.max(0.147);
        let [a, b, mut c] = limb(hip, knee, foot);
        // The end ring is the sole. A planted foot must stay level even
        // when the shin is oblique, or the boot clips through the floor.
        let flex = prone.max(brace).max(ease(stride.y / 0.16));
        c = frame(foot, Quat::IDENTITY.slerp(Quat::from_mat4(&c), flex));
        if let Some(slice) = body.get_mut(start..start + 3) {
            slice.copy_from_slice(&[a, b, c]);
        }
    }

    body
}

fn unarmed(p: BaseMotion, slim: bool) -> Frames {
    let mut body = body_pose(p);
    let neck = body[2].w_axis.truncate();
    for (i, (side, start)) in [(1., 5), (-1., 8)].into_iter().enumerate() {
        let shoulder = neck + Vec3::X * side * if slim { 0.344 } else { 0.375 };
        // The elbow follows the opposite foot even while walking backwards.
        let swing = (p.steps.get(i).map_or(0., |v| v.z) / 0.30).clamp(-1., 1.);
        let bend = 0.13 + p.sprint * 0.88;
        let pitch = (0.50 + 0.21 * p.sprint) * swing - bend * 0.40;
        let elbow = shoulder + Quat::from_rotation_x(pitch) * Vec3::NEG_Y * 0.375;
        let hand = elbow + Quat::from_rotation_x(pitch + bend) * Vec3::NEG_Y * 0.375;
        let pull = p.phase.cos() * p.moving * side;
        let hand = hand.lerp(
            Vec3::new(
                side * 0.39,
                0.155 + 0.06 * pull.max(0.),
                -0.90 + pull * 0.148,
            ),
            p.prone,
        );
        // Lower the raised wrist along an arc as the player looks down.
        // A straight lerp would shorten the arm and flare out the elbow.
        let hand = if side > 0.
            && let Some(target) = p.free_hand
        {
            let amount = (1. - ease((-p.pitch - 0.12) / 0.88)) * (1. - p.prone);
            let from = hand - shoulder;
            let to = target - shoulder;
            if amount > 0.
                && let Some(a) = from.try_normalize()
                && let Some(b) = to.try_normalize()
            {
                let turn = Quat::IDENTITY.slerp(Quat::from_rotation_arc(a, b), amount);
                shoulder + turn * a * mix(from.length(), to.length(), amount)
            } else {
                hand
            }
        } else {
            hand
        };
        let hand = shoulder + (hand - shoulder).clamp_length_max(0.75);
        let pole = shoulder + Vec3::new(side * (0.30 + p.prone), -0.7, 0.7);
        let mut elbow = solve_two_bone_ik(shoulder, hand, pole, 0.375, 0.375);
        elbow.y = elbow.y.max(0.142);
        if let Some(part) = body.get_mut(start..start + 3) {
            part.copy_from_slice(&limb(shoulder, elbow, hand));
        }
    }
    body
}

impl BaseMotion {
    /// Resolve all 17 frames including the constrained entry and exit poses.
    pub fn solve(self, action: Option<TreatmentMotion>) -> Frames {
        let mut body = unarmed(self, self.slim);
        if let Some(action) = action {
            action.apply_to(&mut body, self.crouch, self.prone, self.slim, self.wall);
        }
        if self.yaw != 0. {
            let turn = Mat4::from_rotation_y(self.yaw);
            for f in &mut body {
                *f = turn * *f;
            }
        }
        body
    }
    pub fn core(self) -> Frames {
        body_pose(self)
    }
    pub fn reach(self) -> f32 {
        reach(self)
    }
}

/// Interpolate segment direction along an arc. Interpolating endpoints
/// independently makes the elbow collapse as the forearm swings past it.
fn steer(from: Vec3, to: Vec3, weight: f32) -> Vec3 {
    let a = from.normalize_or(Vec3::NEG_Y);
    let b = to.normalize_or(a);
    let turn = Quat::IDENTITY.slerp(Quat::from_rotation_arc(a, b), weight);
    turn * a * mix(from.length(), to.length(), weight)
}

impl TreatmentMotion {
    pub fn apply_to(
        self,
        body: &mut Frames,
        crouch: f32,
        prone: f32,
        slim: bool,
        wall: f32,
    ) -> bool {
        let a = self.sample_in_space(crouch, prone, slim, wall);
        let w = a.blend;
        if w <= 0. {
            return a.tool_right;
        }
        let head = a.neck + a.look * Vec3::new(0., 0.215, -0.01);
        let old = *body;
        let pos = |i: usize| old.get(i).map_or(Vec3::ZERO, |m| m.w_axis.truncate());
        let pelvis = pos(4).lerp(a.pelvis, w);
        let spine = Quat::from_mat4(&old[2]).slerp(a.spine, w);
        let neck = pelvis + spine * Vec3::Y * 0.75;
        let look = Quat::from_mat4(&old[0]).slerp(a.look, w);
        let center = neck + ((pos(0) + pos(1)) * 0.5 - pos(2)).lerp(head - a.neck, w);
        body[0] = frame(center + look * Vec3::Y * 0.25, look);
        body[1] = frame(center - look * Vec3::Y * 0.25, look);
        body[2] = frame(neck, spine);
        body[3] = frame(pelvis.lerp(neck, 0.5), spine);
        body[4] = frame(
            pelvis,
            Quat::from_mat4(&old[4]).slerp(a.spine.slerp(Quat::IDENTITY, 0.5), w),
        );
        for (i, l) in [
            (5, a.right),
            (8, a.left),
            (11, a.right_leg),
            (14, a.left_leg),
        ] {
            let (origin, base, target) = if i < 11 {
                (neck, pos(2), a.neck)
            } else {
                (pelvis, pos(4), a.pelvis)
            };
            let root = origin + (pos(i) - base).lerp(l.root - target, w);
            let mid = root + steer(pos(i + 1) - pos(i), l.mid - l.root, w);
            let tip = mid + steer(pos(i + 2) - pos(i + 1), l.tip - l.mid, w);
            if let Some(part) = body.get_mut(i..i + 3) {
                let mut frames = limb(root, mid, tip);
                if i >= 11 {
                    // Preserve the planted sole's independent rotation.
                    if let Some(sole) = old.get(i + 2) {
                        let rot = Quat::from_mat4(sole).slerp(l.rotations()[2], w);
                        frames[2] = frame(tip, rot);
                    }
                }
                part.copy_from_slice(&frames);
            }
        }
        a.tool_right
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn action(zone: BodyZone) -> TimedTreatment {
        TimedTreatment {
            item: MedItemKind::AsepticBandage,
            zone,
            other: false,
            started_tick: u32::MAX - 29,
            duration_ticks: 60,
        }
    }
    #[test]
    fn held_time_survives_tick_wrap_and_cancel_freezes_the_turn() {
        let task = action(BodyZone::LeftArm);
        assert_eq!(task.sample(u32::MAX - 30, 0., None).progress, 0.);
        assert_eq!(task.sample(0, 0., None).progress, 0.5);
        assert!((task.sample(0, 0.5, None).progress - 30.5 / 60.).abs() < 1e-6);
        assert_eq!(task.sample(30, 0., None).progress, 1.);
        let last = task.sample(2, 0.1, Some(0));
        assert_eq!(last.progress, 0.5);
        assert!((last.weight - 0.5).abs() < 1e-5);
        assert_eq!(task.sample(5, 0., Some(0)).weight, 0.);
        assert!(task.sample(5, f32::NAN, None).progress.is_finite());
    }
    #[test]
    fn crouch_moves_the_whole_model_continuously_while_wrapping_and_releasing() {
        for zone in [
            BodyZone::LeftArm,
            BodyZone::RightArm,
            BodyZone::LeftLeg,
            BodyZone::RightLeg,
        ] {
            for slim in [false, true] {
                let task = action(zone);
                let mut prev = None::<Frames>;
                for step in 0..=100 {
                    let t = step as f32 / 100.;
                    let base = BaseMotion {
                        crouch: t,
                        slim,
                        ..Default::default()
                    };
                    let motion = task.sample(0, 0., None);
                    let body = base.solve(Some(TreatmentMotion {
                        weight: 1. - t,
                        ..motion
                    }));
                    for (n, m) in body.iter().enumerate() {
                        assert!(m.is_finite() && (m.determinant() - 1.).abs() < 1e-4);
                        if let Some(last) = prev {
                            assert!(
                                m.w_axis.distance(last[n].w_axis) < 0.035,
                                "{zone:?} {n} {t}"
                            );
                        }
                    }
                    if step == 100 {
                        assert_eq!(body, base.solve(None));
                    }
                    prev = Some(body);
                }
            }
        }
    }

    #[test]
    fn turned_frames_preserve_mirrored_wrists_knees_and_spine_in_a_bend() {
        let base = BaseMotion {
            yaw: 0.73,
            crouch: 0.4,
            ..Default::default()
        };
        let to_local = Quat::from_rotation_y(-base.yaw);
        let point = |frames: &Frames, i: usize| to_local * frames[i].w_axis.truncate();
        for (lhs, rhs) in [
            (BodyZone::LeftLeg, BodyZone::RightLeg),
            (BodyZone::LeftArm, BodyZone::RightArm),
        ] {
            let l = base.solve(Some(action(lhs).sample(0, 0., None)));
            let r = base.solve(Some(action(rhs).sample(0, 0., None)));
            for (a, b) in [(7, 10), (10, 7), (12, 15), (15, 12), (2, 2), (4, 4)] {
                assert!(
                    point(&l, a).distance(point(&r, b) * Vec3::new(-1., 1., 1.)) < 0.0001,
                    "{lhs:?} {a} {b}"
                );
            }
            if lhs == BodyZone::LeftLeg {
                assert!(point(&l, 2).z < point(&l, 4).z - 0.52);
            }
        }
    }
}
