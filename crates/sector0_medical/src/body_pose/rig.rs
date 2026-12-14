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
    pub space: super::BodySpace,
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

/// Weighted obstruction in the space swept by the torso. Test terrain
/// in world coordinates before losing precision at a section boundary.
pub fn front_obstruction(
    feet: glam::DVec3,
    yaw: f32,
    solid: impl Fn(i32, i32, i32) -> bool,
) -> f32 {
    let forward = (Quat::from_rotation_y(yaw) * Vec3::NEG_Z).as_dvec3();
    let mut weight = 0_f32;
    for x in (feet.x - 1.2).floor() as i32..=(feet.x + 1.2).floor() as i32 {
        for z in (feet.z - 1.2).floor() as i32..=(feet.z + 1.2).floor() as i32 {
            let corner = glam::DVec3::new(f64::from(x), feet.y, f64::from(z));
            let offset = corner - feet;
            let near =
                offset.max(glam::DVec3::ZERO) + (offset + glam::DVec3::ONE).min(glam::DVec3::ZERO);
            let d = near.length();
            let ahead = near.dot(forward);
            if d >= 1.18 || ahead <= 0.1 * d {
                continue;
            }
            // A continuous wall beside the player must not count as a
            // sequence of protruding corners when walking parallel to it.
            let side = forward.cross(glam::DVec3::Y);
            let edge = (offset + glam::DVec3::splat(0.5)).dot(side).abs()
                - 0.5 * (side.x.abs() + side.z.abs());
            let factor = ((1.18 - d) / 0.72).clamp(0., 1.)
                * ((ahead / d - 0.1) / 0.55).clamp(0., 1.)
                * ((0.3 - edge) / 0.12).clamp(0., 1.);
            if factor as f32 > weight
                && [0.42, 1.2, 1.59]
                    .into_iter()
                    .any(|dy| solid(x, (feet.y + dy).floor() as i32, z))
            {
                weight = factor as f32;
            }
        }
    }
    weight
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

// The elbow moves on a circle perpendicular to the shoulder-wrist axis.
// Project to the intersection with the floor on the same side of the arm.
fn supported_arm(root: Vec3, tip: Vec3, pole: Vec3) -> Limb {
    let mut arm = super::bend(root, tip, pole - root);
    const FLOOR: f32 = 0.142;
    if arm.mid.y >= FLOOR {
        return arm;
    }
    let center = root.lerp(arm.tip, 0.5);
    let radius = center.distance(arm.mid);
    let axis = (arm.tip - root).normalize_or(Vec3::NEG_Y);
    let up = Vec3::Y - axis * axis.y;
    if let Some(vertical) = up.try_normalize() {
        let lateral = axis.cross(vertical);
        let rise = ((FLOOR - center.y) / up.length()).clamp(-radius, radius);
        let run = (radius * radius - rise * rise).max(0.).sqrt();
        let side = (arm.mid - center).dot(lateral);
        arm.mid = center + vertical * rise + lateral * run.copysign(side);
    }
    arm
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
        let arm = supported_arm(shoulder, hand, pole);
        let arm = if p.prone < 0.01 {
            clear_cuff(arm, body[3], slim, side)
        } else {
            arm
        };
        if let Some(part) = body.get_mut(start..start + 3) {
            part.copy_from_slice(&limb(arm.root, arm.mid, arm.tip));
        }
    }
    body
}

/// Keep the entire flat end of the sleeve outside the torso, including
/// corners when the forearm twists. Re-solve the elbow instead of stretching
/// the lower arm. Use the same clearance on the rest pose and on release.
fn clear_cuff(mut arm: Limb, chest: Mat4, slim: bool, side: f32) -> Limb {
    let half = if slim { 0.09375 } else { 0.125 };
    let inverse = chest.inverse();
    let pole = arm.mid - arm.root;
    for _ in 0..8 {
        let local = inverse.transform_point3(arm.tip);
        let wrist = inverse * frame(arm.tip, arm.rotations()[2]);
        let extent = wrist.x_axis.truncate().abs() * half + wrist.z_axis.truncate().abs() * 0.125;
        let bounds = Vec3::new(0.25, 0.375, 0.125) + extent;
        if (local.abs() - bounds).max_element() >= 0. {
            break;
        }
        let out = (local.x * side / bounds.x).clamp(0., 1.);
        let front = (-local.z / bounds.z).clamp(0.08, 1.);
        let down = ease((-local.y - 0.34) / 0.08) * 0.4;
        let dy = (bounds.y + local.y + 0.002) / down.max(0.001);
        let dx = (bounds.x - local.x * side + 0.004) / out.max(0.001);
        let dz = (bounds.z + local.z + 0.004) / front;
        let push = Vec3::new(side * out, -down, -front) * dx.min(dz).min(dy);
        arm = super::bend(arm.root, arm.tip + chest.transform_vector3(push), pole);
    }
    arm
}

impl BaseMotion {
    /// Resolve all 17 frames including the constrained entry and exit poses.
    pub fn solve(self, action: Option<TreatmentMotion>) -> Frames {
        self.solve_with_patient(action, None)
    }

    pub fn solve_with_patient(
        self,
        action: Option<TreatmentMotion>,
        patient: Option<Mat4>,
    ) -> Frames {
        let mut body = unarmed(self, self.slim);
        if let Some(action) = action {
            action.apply_to(&mut body, self.crouch, self.prone, self.slim, self.wall);
            if let Some(face) = patient.filter(|_| action.assists_player()) {
                action.reach_patient(
                    &mut body,
                    face,
                    action.sample(self.crouch, self.prone, self.slim).blend,
                );
            }
        }
        self.space.constrain(&mut body, self.prone);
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
pub(super) fn steer(from: Vec3, to: Vec3, weight: f32) -> Vec3 {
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
            let mut segment = Limb { root, mid, tip };
            let support = self.presents_leg()
                && matches!(
                    (self.zone, i),
                    (BodyZone::LeftLeg, 11) | (BodyZone::RightLeg, 14)
                )
                && prone < 0.01;
            if support {
                // A step pivots about the knee, not the standing hip. Give
                // the sole a small lift and plant it level at both ends.
                let ankle = pos(i + 2).lerp(l.tip, w) + Vec3::Y * (0.055 * 4. * w * (1. - w));
                segment = super::bend(root, ankle, mid - root);
            }
            if i < 11 && (self.presents_arm() || self.presents_leg()) && prone < 0.01 {
                // Swing past the outside of the rib cage on the way to
                // the other limb. Rotate the whole arm about its shoulder.
                let side = if i == 5 { 1. } else { -1. };
                let swing = Quat::from_rotation_z(
                    side * (if matches!(self.zone, BodyZone::LeftArm | BodyZone::RightArm) {
                        0.36
                    } else {
                        0.215
                    }) * 4.
                        * w
                        * (1. - w),
                );
                segment.mid = root + swing * (mid - root);
                segment.tip = root + swing * (tip - root);
                segment = clear_cuff(segment, body[3], slim, side);
            }
            if let Some(part) = body.get_mut(i..i + 3) {
                let mut frames = limb(root, segment.mid, segment.tip);
                if i >= 11 {
                    // Preserve the planted sole's independent rotation.
                    if let Some(sole) = old.get(i + 2) {
                        let target = if support {
                            Quat::IDENTITY
                        } else {
                            l.rotations()[2]
                        };
                        let rot = Quat::from_mat4(sole).slerp(target, w);
                        frames[2] = frame(segment.tip, rot);
                    }
                }
                part.copy_from_slice(&frames);
            }
        }
        // If a wrist grazes a close wall, lean back as one unit. Pulling
        // just the wrist would press it into the chest again. Keep both
        // boots planted and solve the knees from the shifted hips.
        if wall > 0. && (self.presents_arm() || self.presents_leg()) {
            let front = |m: Mat4| {
                m.w_axis.z
                    - m.x_axis.z.abs() * (if slim { 0.09375 } else { 0.125 })
                    - m.z_axis.z.abs() * 0.125
            };
            let limit = -1.24 + 0.97 * unit(wall);
            let retreat = (limit - front(body[7]).min(front(body[10]))).max(0.);
            if retreat > 0. {
                super::space::shift_core(body, Vec3::Z * retreat, prone);
            }
        }
        a.tool_right
    }
}

/// Ease stance changes during a held action. A half-tick sampling offset
/// should move the wrists by less than a skin pixel.
pub const TREATMENT_CROUCH_RATE: f32 = 8.;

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
    fn prone_elbows_keep_both_lengths_when_they_rest_on_the_floor() {
        for slim in [false, true] {
            for i in 0..64 {
                for moving in [0., 1.] {
                    let p = BaseMotion {
                        slim,
                        prone: 1.,
                        phase: i as f32 * 0.1,
                        moving,
                        ..Default::default()
                    };
                    let body = p.solve(None);
                    for elbow in [6, 9] {
                        let mid = body[elbow].w_axis;
                        assert!(mid.y >= 0.14199);
                        for end in [elbow - 1, elbow + 1] {
                            let len = mid.distance(body[end].w_axis);
                            assert!((len - 0.375).abs() < 0.00001, "segment {end} length {len}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn head_and_torso_clear_a_wall_through_the_entire_turn() {
        let feet = glam::DVec3::new(0.5, 0., 0.301);
        let mut worst = 0_f32;
        let mut failed = 0;
        let mut info = None;
        for degrees in [-80_f32, -55., -35., 0., 35., 55., 80.] {
            let yaw = degrees.to_radians();
            for crouch in [0., 1.] {
                for prone in [0., 1.] {
                    if prone > 0. && crouch > 0. {
                        continue;
                    }
                    let base = BaseMotion {
                        yaw,
                        crouch,
                        prone,
                        wall: front_obstruction(feet, yaw, |_, _, z| z < 0),
                        space: super::super::BodySpace::sample(feet, yaw, |_, _, z| z < 0),
                        ..Default::default()
                    };
                    for zone in [BodyZone::LeftArm, BodyZone::RightLeg, BodyZone::Thorax] {
                        let task = action(zone);
                        for tick in 0..=60 {
                            let motion =
                                task.sample(task.started_tick.wrapping_add(tick), 0., None);
                            let frames = base.solve(Some(motion));
                            for (i, frame) in frames.iter().take(5).enumerate() {
                                let half = if i < 2 { 0.25 } else { 0.125 };
                                let front = frame.w_axis.z
                                    - 0.25 * frame.x_axis.z.abs()
                                    - half * frame.z_axis.z.abs();
                                let depth = -front - feet.z as f32;
                                if depth > 0.001 {
                                    failed += 1;
                                }
                                if depth > worst {
                                    worst = depth;
                                    info = Some((degrees, crouch, prone, zone, tick, i));
                                }
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(failed, 0, "worst={worst}, sample={info:?}");
    }

    #[test]
    fn stance_midpoint_stays_within_one_skin_pixel_of_the_previous_frame() {
        for zone in [
            BodyZone::LeftArm,
            BodyZone::RightArm,
            BodyZone::LeftLeg,
            BodyZone::RightLeg,
        ] {
            for step in 0..=60 {
                let pose = |crouch| {
                    BaseMotion {
                        crouch,
                        ..Default::default()
                    }
                    .solve(Some(action(zone).sample(
                        (u32::MAX - 29).wrapping_add(step),
                        0.,
                        None,
                    )))
                };
                let initial = pose(0.);
                let next = pose(1. - (-TREATMENT_CROUCH_RATE * 0.025).exp());
                for i in [7, 10, 12, 15] {
                    let dist = initial[i].w_axis.distance(next[i].w_axis);
                    assert!(dist <= 0.0625, "{zone:?} {step} {i} {dist}");
                }
            }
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
                                "{zone:?} {n} {t} slim={slim} {:?} -> {:?}",
                                last[n].w_axis,
                                m.w_axis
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
    fn wrist_path_through_approach_and_return_is_continuous() {
        for zone in [
            BodyZone::LeftLeg,
            BodyZone::RightLeg,
            BodyZone::LeftArm,
            BodyZone::RightArm,
        ] {
            for slim in [false, true] {
                let mut last = None::<Vec3>;
                let mut worst = (0, 0.);
                for step in 0..=300 {
                    let t = step as f32 / 300.;
                    let motion = TreatmentMotion {
                        progress: t,
                        ..action(zone).sample(0, 0., None)
                    };
                    let pose = BaseMotion {
                        slim,
                        ..Default::default()
                    }
                    .solve(Some(motion));
                    let grip = |i: usize| {
                        let wrist = pose[i].w_axis.truncate();
                        wrist
                            + (wrist - pose[i - 1].w_axis.truncate()).normalize_or(Vec3::NEG_Y)
                                * 0.043
                    };
                    let at =
                        crate::body_pose::Winding::at(zone, crate::body_pose::Winding::progress(t));
                    let pass = 0.5 + 0.5 * (at.corner.x * std::f32::consts::FRAC_PI_2).sin();
                    let center = match zone {
                        BodyZone::LeftArm => grip(7),
                        BodyZone::RightArm => grip(10),
                        _ => grip(10).lerp(grip(7), pass),
                    };
                    if let Some(p) = last
                        && center.distance(p) > worst.1
                    {
                        worst = (step, center.distance(p));
                    }
                    last = Some(center);
                }
                let limit = if matches!(zone, BodyZone::LeftArm | BodyZone::RightArm) {
                    0.044
                } else {
                    0.036
                };
                assert!(worst.1 < limit, "{zone:?} slim={slim} worst gap={worst:?}");
            }
        }
    }

    #[test]
    fn planted_boot_clears_the_floor_while_the_other_leg_is_wrapped() {
        for (zone, foot) in [(BodyZone::LeftLeg, 13), (BodyZone::RightLeg, 16)] {
            for wall in [0., 1.] {
                for crouch in [0., 1.] {
                    for step in 0..=60 {
                        let motion = TreatmentMotion {
                            weight: step as f32 / 60.,
                            ..action(zone).sample(0, 0., None)
                        };
                        let f = BaseMotion {
                            wall,
                            crouch,
                            ..Default::default()
                        }
                        .solve(Some(motion));
                        let sole = f[foot];
                        let low = sole.w_axis.y
                            - (sole.x_axis.y.abs() + sole.z_axis.y.abs()) * 2.25 / 16.;
                        assert!(
                            low >= -0.001 && sole.w_axis.y < 0.091,
                            "{zone:?} crouch={crouch} wall={wall} step={step} lowest={low} height={}",
                            sole.w_axis.y
                        );
                        for i in [foot - 2, foot - 1] {
                            assert!((f[i].w_axis.distance(f[i + 1].w_axis) - 0.375).abs() < 0.001);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn passing_hand_stays_out_of_the_other_leg() {
        for (zone, wrist, thigh) in [(BodyZone::LeftLeg, 7, 11), (BodyZone::RightLeg, 10, 14)] {
            for slim in [false, true] {
                for crouch in [0., 0.5, 1.] {
                    for wall in [0., 1.] {
                        let mut worst = (1., 0, 0);
                        for step in 0..=180 {
                            let motion = TreatmentMotion {
                                progress: 0.22 + step as f32 / 180. * 0.62,
                                ..action(zone).sample(0, 0., None)
                            };
                            let body = BaseMotion {
                                slim,
                                crouch,
                                wall,
                                ..Default::default()
                            }
                            .solve(Some(motion));
                            let tip = body[wrist].w_axis.truncate();
                            for bone in [thigh, thigh + 1] {
                                let a = body[bone].w_axis.truncate();
                                let line = body[bone + 1].w_axis.truncate() - a;
                                let closest = a + line
                                    * ((tip - a).dot(line) / line.length_squared()).clamp(0., 1.);
                                let gap = closest.distance(tip);
                                if gap < worst.0 {
                                    worst = (gap, step, bone)
                                }
                            }
                        }
                        assert!(
                            worst.0 >= 0.25,
                            "{zone:?} slim={slim} crouch={crouch} wall={wall} near={worst:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn wrists_clear_the_torso_across_four_wraps_and_release() {
        for zone in [
            BodyZone::LeftArm,
            BodyZone::RightArm,
            BodyZone::LeftLeg,
            BodyZone::RightLeg,
        ] {
            for slim in [false, true] {
                for crouch in [0., 0.5, 1.] {
                    for wall in [0., 1.] {
                        let base = BaseMotion {
                            slim,
                            crouch,
                            wall,
                            ..Default::default()
                        };
                        let task = action(zone);
                        for tick in 0..=60 {
                            let active =
                                task.sample(task.started_tick.wrapping_add(tick), 0., None);
                            for weight in [1., 0.75, 0.5, 0.25] {
                                let pose = base.solve(Some(TreatmentMotion { weight, ..active }));
                                for hand in [7, 10] {
                                    let local = pose[3]
                                        .inverse()
                                        .transform_point3(pose[hand].w_axis.truncate());
                                    let gap = (local.abs() - Vec3::new(0.25, 0.375, 0.125))
                                        .max(Vec3::ZERO)
                                        .length();
                                    if wall > 0.99 {
                                        let wrist = pose[hand];
                                        let front = wrist.w_axis.z
                                            - wrist.x_axis.z.abs()
                                                * (if slim { 0.09375 } else { 0.125 })
                                            - wrist.z_axis.z.abs() * 0.125;
                                        assert!(
                                            front >= -0.3,
                                            "{zone:?} slim={slim} crouch={crouch} wall={wall} tick={tick} weight={weight} hand={hand} front gap={front}"
                                        );
                                    }
                                    let corner = pose[3].inverse() * pose[hand];
                                    let extent = corner.x_axis.truncate().abs()
                                        * if slim { 0.09375 } else { 0.125 }
                                        + corner.z_axis.truncate().abs() * 0.125;
                                    let clearance =
                                        (local.abs() - Vec3::new(0.25, 0.375, 0.125) - extent)
                                            .max_element();
                                    assert!(
                                        clearance >= -0.001 && gap >= 0.085,
                                        "{zone:?} slim={slim} crouch={crouch} wall={wall} tick={tick} weight={weight} hand={hand} local={local:?} gap={gap} clearance={clearance}"
                                    );
                                }
                            }
                        }
                    }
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
