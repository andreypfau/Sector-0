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
    pub head_yaw_rel: f32,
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
    /// `0 = none`, `1 = Mantle1B`, `2 = Vault1B`, `3 = Climb2B`.
    pub parkour_kind: u8,
    pub progress: f32,
    pub ledge: Option<Vec3>,
    pub free_hand: Option<Vec3>,
    pub free_hand_force_raise: bool,
    pub airborne: f32,
    pub vy_mps: f32,
    pub landing_01: f32,
    /// Lateral cover peek lean (`-1.0` left, `+1.0` right).
    pub lean_lat: f32,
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

fn peek_lean(p: BaseMotion, brace: f32) -> f32 {
    if p.lean_lat.is_finite() {
        p.lean_lat.clamp(-1.0, 1.0) * (1.0 - p.prone) * (1.0 - brace)
    } else {
        0.0
    }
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
    let bend = pole_vec - dir * pole_vec.dot(dir);
    let bend_dir = if bend.length_squared() > 1e-10 {
        bend.normalize()
    } else {
        // A parallel pole gives no bend plane. Keep the elbow perpendicular
        // to the reach even when the arm points straight down.
        (Vec3::NEG_Y + dir * dir.y).normalize_or(dir.any_orthonormal_vector())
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
        // A low obstacle can come back to sole height on landing. End
        // contact at the first push-off, even for a slow horizontal step.
        // A one-block vault can clear the lip in the first three ticks.
        // Set the hands during takeoff, keep them through the push, and
        // retain the longer reach-in when approaching a higher obstacle.
        let takeoff = match p.parkour_kind {
            1 => 0.181,
            2 => 0.159,
            3 => 0.17,
            _ => 0.067 + 0.073 * ease((at.y - 1.) / 0.28),
        };
        let clearance = if matches!(p.parkour_kind, 1..=3) {
            let release = ease((p.progress - 0.28) / 0.33) * ease((0.15 - at.y) / 0.37);
            let follow = ease((p.progress - 0.35) / 0.30) * ease((0.15 - at.y) / 0.15);
            ease((at.y + 0.36) / 0.49) * ease((0.22 - at.z) / 0.54) * (1. - release) * (1. - follow)
        } else {
            let band = 0.16 + 0.26 * ease((p.progress - 0.41) / 0.30);
            let release = ease((p.progress - 0.22) / 0.30) * ease(1. - at.y / band);
            ease((at.y + 0.25) / 0.22) * ease((0.16 - at.z) / 0.32) * (1. - release)
        };
        ease(p.progress / takeoff) * ease((1. - p.progress) / 0.22) * clearance
    } else {
        0.
    }
}

const SEGMENT: f32 = 0.375;
const EXTENSION: f32 = 2. * SEGMENT;

fn horizontal(length: f32, height: f32) -> f32 {
    (length * length - height * height).max(0.).sqrt()
}

/// Two equal skin segments with a horizontal support plane for the middle
/// joint. All points, including the pole, are in the same model space.
/// Keep contact height first, then the requested horizontal position. Use
/// the returned tip as well as the joint when the contact is out of reach.
#[must_use]
pub fn supported_limb(root: Vec3, target: Vec3, pole: Vec3, joint_floor: f32) -> Limb {
    let root = if root.is_finite() { root } else { Vec3::ZERO };
    let delta = target - root;
    let delta = if delta.is_finite() {
        delta
    } else {
        Vec3::NEG_Y * EXTENSION
    };
    let floor = (joint_floor - root.y).clamp(-SEGMENT, SEGMENT);
    let floor = if floor.is_finite() { floor } else { -SEGMENT };
    let dy = delta.y.clamp(floor - SEGMENT, EXTENSION);
    let flat = delta.with_y(0.);
    let forward = flat.normalize_or(Vec3::NEG_Z);
    // If even a straight limb would put the joint below its support,
    // the two segments meet on the plane. Their horizontal projections
    // bound the annulus in which the wrist or ankle can still land.
    let (near, far) = if floor > 0.5 * dy {
        let upper = horizontal(SEGMENT, floor);
        let lower = horizontal(SEGMENT, dy - floor);
        ((upper - lower).abs(), upper + lower)
    } else {
        (0., horizontal(EXTENSION, dy))
    };
    let distance = flat.length().clamp(near, far);
    let line = forward * distance + Vec3::Y * dy;
    let half = line * 0.5;
    let radius = horizontal(SEGMENT, half.length());
    // The joint lives on a circle around the root-to-tip axis. Intersect
    // this circle with the floor, never translate the joint on its own.
    let up = (Vec3::Y * distance - forward * dy).normalize_or(Vec3::Y);
    let side = forward.cross(Vec3::Y);
    let hint = pole - root;
    let bend = (up * hint.dot(up) + side * hint.dot(side)).normalize_or(up);
    let mut offset = bend * radius;
    if half.y + offset.y < floor && up.y > 0. {
        let rise = ((floor - half.y) / up.y).clamp(-radius, radius);
        let across = horizontal(radius, rise).copysign(hint.dot(side));
        offset = up * rise + side * across;
    }
    Limb {
        root,
        mid: root + half + offset,
        tip: root + line,
    }
}

/// Plant the palms on the shared lip in local model space, before yaw.
pub fn plant_palms(body: &mut Frames, motion: BaseMotion, palm_side: Option<Vec3>) {
    if super::locomotion::over_lip(body, motion, palm_side, None) {
        return;
    }
    // A peer may stop receiving an anchor after clearing the rim. Finish
    // the follow-through on its original clock even after contact ends.
    let edge = motion.ledge.filter(|at| at.is_finite()).unwrap_or_default();
    let w = reach(motion);
    let recover = if motion.climbing && matches!(motion.parkour_kind, 1..=3) {
        ease((motion.progress - 0.16) / 0.13) * ease((1. - motion.progress) / 0.34)
    } else {
        0.
    };
    if w <= 0. && recover <= 0. {
        return;
    }
    let span = palm_side
        .unwrap_or(Vec3::X)
        .with_y(0.)
        .normalize_or(Vec3::X);
    let flat = Quat::from_rotation_arc(Vec3::X, span);
    let [_, _, neck, ..] = body;
    let neck = neck.w_axis.truncate();
    for (side, start) in [(1., 5), (-1., 8)] {
        let target = edge + span * (0.28 * side);
        let Some([a, b, c]) = body.get_mut(start..start + 3) else {
            continue;
        };
        let shoulder = a.w_axis.truncate().lerp(
            neck + Vec3::X * side * if motion.slim { 0.344 } else { 0.375 },
            w,
        );
        let lateral = if motion.parkour_kind == 2 {
            0.08
        } else {
            -0.02
        };
        let follow = shoulder + Vec3::new(side * 0.025 + lateral, -0.43 + 0.045 * side, -0.41);
        let hand = c.w_axis.truncate().lerp(follow, recover).lerp(target, w);
        // Lead the palm outwards, so that meeting the top of the block
        // does not snap the elbow from behind the torso to its side.
        let pole = b.w_axis.truncate().lerp(
            shoulder + Vec3::new(side * 0.76, 0.37, 0.31),
            w + 0.6 * recover * (1. - w),
        );
        // A high lip may be above the shoulder. Keep the elbow as high
        // as the joint circle permits without breaking a reachable grip.
        let line = (hand - shoulder).clamp_length_max(EXTENSION);
        let half = line.length() * 0.5;
        let lift = line.normalize_or(Vec3::NEG_Z).with_y(0.).length();
        let ceiling = shoulder.y + line.y * 0.5 + horizontal(SEGMENT, half) * lift;
        let floor = mix(0.142, edge.y + 0.145, w).min(ceiling).max(0.142);
        let arm = supported_limb(shoulder, shoulder + line, pole, floor);
        [*a, *b, *c] = limb(shoulder, arm.mid, arm.tip);
        let wrist = Quat::from_mat4(c).slerp(flat, w);
        *c = frame(arm.tip, wrist);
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
    let ads = unit(ads);
    let ads_upright = ads * (1. - prone);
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
    let t = p.progress;
    let rise = match p.parkour_kind {
        1 => ease((t - 0.29) / 0.36),
        2 => ease((t - 0.36) / 0.35),
        3 => ease((t - 0.47) / 0.35),
        _ => ease((t - 0.22) / 0.56),
    };
    // Lead with the left shoulder on the high pull, bringing the right knee
    // through as weight transfers back across the rim. On a speed vault the
    // shoulders unload early and the feet trail the hips.
    let pull = if p.parkour_kind == 3 {
        ease((t - 0.08) / 0.19) * ease((0.6 - t) / 0.26)
    } else {
        0.
    };
    let drive = ease((t - 0.21) / 0.30) * ease((0.86 - t) / 0.27);
    let pitch = p.pitch.clamp(-1.25, 1.25);
    let air = p.airborne.clamp(0.0, 1.0) * (1.0 - prone) * (1.0 - brace);
    let land = p.landing_01.clamp(0.0, 1.0) * (1.0 - prone) * (1.0 - brace);
    let crouch_room = 1.0 - 0.45 * crouch;
    let fall_w = ((-p.vy_mps - 1.5) / 10.5).clamp(0.0, 1.0) * air;
    let jump_w = ((p.vy_mps + 1.0) / 7.5).clamp(0.0, 1.0) * air;
    // Keep a soft tuck as vertical speed crosses zero. Both the ascent
    // and descent weights reach zero near the apex.
    let float_w = (air - jump_w - fall_w).max(0.);
    let vault_lat = if p.parkour_kind == 2 {
        brace * (1. - ease((t - 0.46) / 0.34))
    } else {
        0.
    };
    let lean = mix(
        -0.09 - 0.18 * crouch - 0.19 * run - 0.07 * ads - (0.28 + 0.18 * rise) * brace
            - 0.14 * jump_w
            + 0.08 * fall_w,
        -1.47 + 0.024 * crawl * (phase * 2.).sin(),
        prone,
    );
    // The feet support the torso. Do not shift the hips sideways and
    // then counter-roll the shoulders on every footfall.
    let upright = (1. - prone) * (1. - crouch) * (1. - brace) * (1. - ads) * (1. - air);
    let travel = moving * upright;
    let yaw = (-0.23 - 0.17 * ads) * (1. - prone)
        + 0.055 * stride
        + 0.075 * transfer * prone
        + 0.34 * vault_lat;
    let twist = (0.049 + 0.019 * run) * phase.sin();
    let roll = 0.046 * transfer + 0.055 * stride * prone + 0.42 * vault_lat;
    let peek = peek_lean(p, brace);
    let spine_roll = if peek != 0.0 {
        mix(roll, 0.005 * phase.cos(), travel) - 0.30 * peek
    } else {
        mix(roll, 0.005 * phase.cos(), travel)
    };
    let mut spine = Quat::from_euler(
        EulerRot::YXZ,
        mix(yaw, twist, travel),
        mix(lean, -0.051 - 0.146 * run, travel),
        spine_roll,
    );
    let mut pelvis = Vec3::new(
        (0.032 + prone * 0.032) * transfer - 0.08 * vault_lat,
        mix(
            0.757 - 0.20 * crouch - (0.052 + 0.036 * run) * bounce - 0.12 * brace + 0.04 * jump_w,
            0.185 + 0.017 * crawl * phase.sin().powi(2),
            prone,
        ),
        0.11 * crouch + 0.38 * prone + brace * (0.08 - rise * 0.12),
    );
    let crossing = phase.sin().powi(2);
    let elevation = mix(0.731 - 0.029 * crossing, 0.687 + 0.028 * crossing, run);
    pelvis.x = mix(pelvis.x, (0.007 - 0.003 * run) * phase.cos(), travel);
    if peek != 0.0 {
        pelvis.x = (pelvis.x + 0.14 * peek).clamp(-0.16, 0.16);
    }
    pelvis.y = mix(pelvis.y, elevation, travel);
    // Apply weighted landing shock-absorption AFTER locomotion blend so walking/sprinting
    // landings still visibly compress the knees and dip the torso (matching Java ArticulatedPlayerPose).
    if land > 0.001 {
        let comp = land * crouch_room;
        pelvis.y = (pelvis.y - 0.23 * comp).max(0.42);
        pelvis.z += 0.075 * comp;
        spine *= Quat::from_rotation_x(-0.30 * comp);
    }
    if let Some(edge) = p.ledge {
        // Move the torso over the hands before solving the arms. Keeping the
        // shoulders upright here used to force IK to stop short of the block.
        let weight = reach(p);
        let high = ease((edge.y - 0.10) / 0.93);
        let (tilt, shift) = match p.parkour_kind {
            1 => (
                Quat::from_euler(EulerRot::YXZ, -0.08, mix(-1.14, -0.36, high), 0.06),
                -0.016,
            ),
            2 => (
                Quat::from_euler(EulerRot::YXZ, 0.24, mix(-1.04, -0.44, high), 0.38),
                -0.06,
            ),
            3 => (
                Quat::from_euler(
                    EulerRot::YXZ,
                    -0.18 * pull + 0.1 * drive,
                    mix(-1.09, -0.30, high) + 0.08 * pull,
                    0.12 * pull - 0.075 * drive,
                ),
                -0.066 * pull + 0.03 * drive,
            ),
            _ => (Quat::from_rotation_x(mix(-1.14, -0.36, high)), 0.),
        };
        let neck = Vec3::new(
            edge.x * 0.78 + shift,
            (edge.y + 0.62 - 0.076 * pull).clamp(0.62, 1.43),
            edge.z + mix(0.02, 0.245, high),
        );
        let mut target_pelvis = neck - tilt * Vec3::Y * 0.75;
        if target_pelvis.y < 0.36 {
            target_pelvis.y = 0.36;
        }
        pelvis = pelvis.lerp(target_pelvis, weight);
        spine = spine.slerp(tilt, weight);
    }
    let [right, left] = p.steps;
    let legs = [(1., 11, right), (-1., 14, left)].map(|(side, start, stride)| {
        let tuck = (0.5 + 0.5 * phase.cos() * side) * moving;
        let lead = if side > 0. { 1. - rise } else { rise };
        let step = Vec3::new(side * 0.13, 0.016, 0.) + stride * (1. - brace) * (1. - air);
        let vault_leg = if p.parkour_kind == 2 {
            // Sweep legs laterally clear of the 1-block obstacle while keeping left/right
            // separated and well below hip height so shins never fold into thighs.
            let max_lift = (pelvis.y - 0.34).clamp(0.04, 0.28);
            Vec3::new(
                (0.14 + side * 0.04 + 0.092 * drive) * vault_lat,
                (max_lift * (0.65 + 0.35 * lead)) * brace,
                (0.19 - 0.32 * lead + 0.07 * drive) * brace,
            )
        } else if p.parkour_kind == 3 {
            let lift = (pelvis.y - 0.35).clamp(0.04, 0.30);
            Vec3::new(
                side * 0.055 * pull,
                (0.035 + lift * lead * (0.48 + 0.52 * drive)) * brace,
                (0.31 - 0.45 * lead + 0.13 * pull) * brace,
            )
        } else {
            let max_lift = (pelvis.y - 0.36).clamp(0.04, 0.24);
            Vec3::new(
                0.,
                (0.04 + max_lift * lead) * brace,
                (0.24 - 0.32 * lead) * brace,
            )
        };
        let mut air_leg = if side > 0. {
            Vec3::new(
                0.03 * air,
                0.22 * jump_w + 0.14 * fall_w + 0.125 * float_w,
                -0.18 * jump_w - 0.06 * fall_w - 0.12 * float_w,
            )
        } else {
            Vec3::new(
                -0.04 * air,
                0.115 * jump_w + 0.20 * fall_w + 0.105 * float_w,
                0.20 * jump_w + 0.12 * fall_w + 0.15 * float_w,
            )
        } * (1. - land);
        // Crouch and landing compression can lower the hips before the
        // airborne blend clears. Limit the tuck to the remaining room.
        air_leg.y = air_leg.y.min((pelvis.y - step.y - 0.37).max(0.));
        let mut foot = (step + vault_leg + air_leg).lerp(
            Vec3::new(
                side * (0.18 + 0.11 * tuck),
                0.145 + 0.055 * tuck,
                1.095 - 0.18 * tuck,
            ),
            prone,
        );
        // Prevent anatomical knee hyper-flexion (> ~114 deg) during parkour/mantle/vault:
        // keep foot strictly below hip and at least 0.41 m from hip so calves never fold into thighs.
        if prone < 0.25 && brace > 0.01 {
            let hip_est = pelvis + Vec3::X * (0.125 * side);
            let mut delta = foot - hip_est;
            let max_y = -0.22;
            if delta.y > max_y {
                delta.y = max_y;
            }
            let min_reach = 0.41_f32;
            let len = delta.length();
            if len < min_reach {
                let dir = if len > 1e-4 {
                    delta / len
                } else {
                    Vec3::new(0.0, -0.88, 0.47)
                };
                delta = dir * min_reach;
                if delta.y > max_y {
                    delta.y = max_y;
                }
            }
            foot = hip_est + delta;
            if foot.y < 0.016 {
                foot.y = 0.016;
                let dy = foot.y - hip_est.y;
                let need_h = (min_reach * min_reach - dy * dy).max(0.0).sqrt();
                let cur_h = (foot - hip_est).with_y(0.0);
                if cur_h.length() < need_h {
                    let hdir = cur_h.try_normalize().unwrap_or(Vec3::Z);
                    foot.x = hip_est.x + hdir.x * need_h;
                    foot.z = hip_est.z + hdir.z * need_h;
                }
            }
        }
        (side, start, stride, foot)
    });
    // Give both planted boots the same pelvis correction. Cap the dip
    // for stale anchors and leave the torso on its path over a ledge.
    let mut drop = 0_f32;
    let hip_tilt = if peek != 0.0 {
        Quat::from_rotation_z(-0.105 * peek)
    } else {
        Quat::IDENTITY
    };
    for (side, _, _, foot) in legs {
        let hip_off = if peek != 0.0 {
            hip_tilt * (Vec3::X * (0.125 * side))
        } else {
            Vec3::X * (0.125 * side)
        };
        let hip = pelvis + hip_off;
        let span = (foot - hip).with_y(0.).length();
        let height = horizontal(EXTENSION - 0.001, span);
        drop = drop.max(hip.y - foot.y - height);
    }
    pelvis.y -= drop.min(0.13) * (1. - prone) * (1. - reach(p)) * (1. - air);
    let neck = pelvis + spine * Vec3::Y * 0.75;
    // A small delayed nod absorbs the landing. Pivot at the base of
    // the head so it stays on the collar throughout every stance, including prone!
    let lag = phase - 0.42;
    let nod = -0.01 - 0.018 * run - (0.016 + 0.014 * run) * (lag * 2.).cos();
    let follow = Quat::from_euler(
        EulerRot::YXZ,
        (0.022 + 0.014 * run) * lag.sin() * travel,
        nod * travel,
        -0.011 * lag.cos() * travel,
    );
    let head_yaw = p.head_yaw_rel.clamp(-1.15, 1.15);
    let head_pitch = pitch * mix(0.74, 0.36, prone) + 0.22 * prone - 0.05 * ads_upright
        - 0.12 * fall_w
        - 0.14 * brace * (1. - rise)
        + 0.09 * pull;
    let head_roll = if ads_upright != 0.0 || peek != 0.0 {
        (-0.17 * ads_upright - 0.24 * peek).clamp(-0.42, 0.42)
    } else {
        0.0
    };
    let head_rot = follow * Quat::from_euler(EulerRot::YXZ, head_yaw, head_pitch, head_roll);
    // Keep the neck-to-head base solidly seated on the collar in standing, crouch, and prone
    // (no sideways -0.115 or forward -0.245 detachment when crawling); in upright ADS, tuck
    // right/down/forward into cheek-weld toward the right-shoulder buttstock.
    let collar = neck
        + Vec3::new(
            0.030 * ads_upright,
            -0.025 * ads_upright + 0.035 * prone,
            -0.025 * ads_upright - 0.025 * prone,
        );
    let head_up = if head_roll != 0.0 {
        follow * Quat::from_rotation_z(head_roll) * Vec3::Y
    } else {
        follow * Vec3::Y
    };
    let head = collar + head_up * 0.215;
    body[0] = frame(head + head_rot * Vec3::Y * 0.25, head_rot);
    body[1] = frame(head - head_rot * Vec3::Y * 0.25, head_rot);
    body[2] = frame(neck, spine);
    body[3] = frame(pelvis.lerp(neck, 0.5), spine);
    body[4] = frame(
        pelvis,
        spine.slerp(Quat::from_rotation_x(-1.47 * prone), 0.65),
    );

    let pelvis_rot = Quat::from_mat4(&body[4]);
    for (side, start, stride, foot) in legs {
        let hip_offset = if p.parkour_kind == 2 && brace > 0.01 {
            Vec3::X.lerp(pelvis_rot * Vec3::X, brace) * (0.125 * side)
        } else if peek != 0.0 {
            hip_tilt * (Vec3::X * (0.125 * side))
        } else {
            Vec3::X * (0.125 * side)
        };
        let hip = pelvis + hip_offset;
        // Upward-forward pole bias during parkour avoids the dy==0 knee-flip singularity.
        let pole_dir = Vec3::new(side * 0.14 * brace, 0.40 * brace, -1.0)
            .normalize_or(Vec3::NEG_Z)
            .lerp(Vec3::new(side, -0.18, 0.), prone);
        let pole = hip + pole_dir;
        let leg = supported_limb(hip, foot, pole, 0.147);
        let [a, b, mut c] = limb(leg.root, leg.mid, leg.tip);
        // Pivot on the heel or toe while the boot rolls. Only hand
        // rotation over to the shin once the whole sole has lifted.
        use super::gait::HALF_SOLE;
        let height = super::gait::toe_lift(p.sprint * (1. - p.crouch));
        let ankle = (stride.y.clamp(0., height) / HALF_SOLE).asin();
        let toe = Quat::from_rotation_x(-ankle * (stride.z / 0.115).clamp(-1., 1.) * travel);
        let flex = prone
            .max(brace)
            .max(air * ease((leg.tip.y - 0.016) / 0.18))
            .max(ease((stride.y - height) / 0.040));
        c = frame(leg.tip, toe.slerp(Quat::from_mat4(&c), flex));
        if let Some(slice) = body.get_mut(start..start + 3) {
            slice.copy_from_slice(&[a, b, c]);
        }
    }

    body
}

fn unarmed(p: BaseMotion, slim: bool) -> Frames {
    let mut body = body_pose(p);
    let neck = body[2].w_axis.truncate();
    let raise = if p.free_hand.is_some() {
        let pitch_keep = if p.free_hand_force_raise {
            1.
        } else {
            1. - ease((-p.pitch - 0.12) / 0.88)
        };
        pitch_keep * (1. - p.prone)
    } else {
        0.
    };
    // Both feet carry direction through the change of support. A soft
    // envelope replaces the hard cut at the toe-off velocity and lets a
    // reversal pass through neutral without flipping the hands.
    let [right, left] = p.steps;
    let span = right - left;
    let along = span.z + 0.35 * span.x.abs() * span.z / span.z.hypot(0.16);
    let drive = along * 0.5 * super::gait::radians_per_block(p.sprint);
    let wave = p.phase.sin();
    let stride = p.moving * drive * ((0.20 + wave * wave) / (0.20 + drive * drive)).sqrt();
    let air_arm = p.airborne.clamp(0.0, 1.0) * (1. - p.prone) * (1. - reach(p));
    let land_arm = p.landing_01.clamp(0.0, 1.0) * (1. - p.prone) * (1. - reach(p));
    let fall_arm = ((-p.vy_mps - 1.2) / 10.0).clamp(0.0, 1.0) * air_arm;
    let loose = p.moving
        * (1. - p.prone)
        * (1. - p.crouch)
        * (1. - p.ads)
        * (1. - reach(p))
        * (1. - air_arm);
    let run = p.sprint;
    let brace = if p.climbing {
        ease(p.progress / 0.18) * ease((1. - p.progress) / 0.24)
    } else {
        0.
    };
    let peek = peek_lean(p, brace);
    for (i, (side, start)) in [(1., 5), (-1., 8)].into_iter().enumerate() {
        let mut offset = Vec3::X * side * if slim { 0.344 } else { 0.375 };
        let presented = if side > 0. { raise } else { 0. };
        let swing_arm = loose * (1. - presented);
        let swing = side * stride;
        let relaxed = Quat::from_rotation_y((0.049 + 0.019 * run) * stride)
            * (offset + Vec3::new(side * 0.008, -0.037, 0.));
        offset = offset.lerp(relaxed, swing_arm);
        if side > 0. && run > 0. && raise > 0. {
            // Keep the 1P raised sprint shoulder steady without stride-phase oscillation.
            let turn = 0.395 * run * raise;
            offset = Quat::from_rotation_y(turn) * offset;
        }
        if peek != 0.0 {
            offset = Quat::from_rotation_z(-0.30 * peek) * offset;
        }
        let shoulder = neck + offset;
        let reach_z = (p.steps[i].z / 0.30).clamp(-1., 1.);
        let bend = 0.13 + run * 0.88 + air_arm * 0.45 + land_arm * 0.42;
        let pitch = (0.50 + 0.21 * run) * reach_z - bend * 0.40
            + (0.48 + 0.92 * fall_arm) * air_arm
            + 0.24 * land_arm;
        // The elbow leads on the return. The trailing forearm catches up
        // as the shoulder reverses, leaving a small bend on the backswing.
        let trail = p.phase.cos() * wave * swing;
        let upper = mix(-0.085 + 0.30 * swing, -0.44 + 0.52 * swing, run) + 0.22 * land_arm;
        let lower = mix(0.145 + 0.32 * swing, 0.75 + 0.595 * swing, run)
            - (0.09 + 0.13 * run) * trail
            + 0.40 * land_arm;
        let air_flare = ((0.28 + 0.48 * fall_arm) * air_arm + 0.20 * land_arm) * (1. - presented);
        let peek_arm_roll = if peek != 0.0 {
            Quat::from_rotation_z(-0.24 * peek)
        } else {
            Quat::IDENTITY
        };
        let segment = |angle, flare| {
            peek_arm_roll
                * Quat::from_rotation_z((flare * swing_arm + air_flare) * side)
                * Quat::from_rotation_x(angle)
                * Vec3::NEG_Y
                * SEGMENT
        };
        // Let the sleeve pass outside the hip on the backswing. Otherwise
        // the clearance solver has to kick it sideways for one frame.
        let open = ease(-swing);
        let elbow = shoulder + segment(mix(pitch, upper, swing_arm), 0.058 + 0.042 * open);
        let hand = elbow + segment(mix(pitch + bend, lower, swing_arm), -0.017 + 0.042 * open);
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
            let amount = raise;
            let from = hand - shoulder;
            let to = target - shoulder;
            if amount > 0.
                && let Some(a) = from.try_normalize()
                && let Some(b) = to.try_normalize()
            {
                let turn = Quat::IDENTITY.slerp(Quat::from_rotation_arc(a, b), amount);
                // Ease into the reach limit before IK straightens the
                // elbow. Sharp stops were visible with a vest or on turns.
                let d = to.length();
                let excess = (d - 0.710).max(0.);
                let reach = if p.free_hand_force_raise {
                    d
                } else {
                    d.min(0.710) + 0.026 * excess / (0.026 + excess)
                };
                shoulder + turn * a * mix(from.length(), reach, amount)
            } else {
                hand
            }
        } else {
            hand
        };
        let pole = shoulder + Vec3::new(side * (0.30 + p.prone), -0.7, 0.7);
        let arm = supported_limb(shoulder, hand, pole.lerp(elbow, swing_arm), 0.142);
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
mod stride_shape {
    use super::*;
    use crate::body_pose::footwork::Footwork;
    use glam::DVec3;

    fn samples(sprint: bool, slim: bool, reverse: bool) -> Vec<Frames> {
        let mut p = BaseMotion {
            slim,
            moving: 1.,
            sprint: f32::from(sprint),
            ..Default::default()
        };
        let mut feet = Footwork::default();
        let speed = if sprint { 5.61 } else { 4.3 };
        let dir = if reverse { DVec3::Z } else { DVec3::NEG_Z };
        // Include different alignments of heel strike and the render clock.
        let mut frames = Vec::new();
        for n in 0..360 {
            let at = dir * (f64::from(n) * f64::from(speed) / 120.);
            feet.step(&mut p, at, 0., speed, 1. / 120., None);
            if n >= 120 {
                frames.push(p.solve(None));
            }
        }
        frames
    }

    #[test]
    fn stance_keeps_the_loaded_edge_still_in_world_space() {
        use std::f32::consts::{PI, TAU};
        for (speed, run) in [(4.3_f32, 0.), (5.61, 1.)] {
            for hz in [20, 30, 60, 144] {
                for direction in [-1_f32, 1.] {
                    let dt = 1. / hz as f32;
                    let mut feet = Footwork::default();
                    let mut p = BaseMotion {
                        moving: 1.,
                        sprint: run,
                        ..Default::default()
                    };
                    let mut anchor = [None; 2];
                    let mut checked = [0; 2];
                    for n in 0..4 * hz {
                        let z = direction * speed * n as f32 * dt;
                        feet.step(&mut p, DVec3::Z * f64::from(z), 0., speed, dt, None);
                        if n < hz {
                            continue;
                        }
                        let body = p.solve(None);
                        for (i, foot) in [body[13], body[16]].into_iter().enumerate() {
                            let a = (p.phase + PI * (i as f32 + 1.)).rem_euclid(TAU) - PI;
                            if a.abs() > PI * (0.495 - 0.19 * run) {
                                anchor[i] = None;
                                continue;
                            }
                            let floor =
                                foot.w_axis.y - 0.125 * (foot.z_axis.y.abs() + foot.x_axis.y.abs());
                            // A rolling sole pivots about the grounded edge. Undo
                            // the centre's arc to compare the same point on the floor.
                            let offset = direction * a.signum() * 0.125 * (1. - foot.z_axis.z);
                            let mark = z + foot.w_axis.z - offset;
                            let first = *anchor[i].get_or_insert(mark);
                            assert!(
                                (mark - first).abs() < 0.003,
                                "slip {} run {run} hz {hz} a {a}",
                                mark - first
                            );
                            assert!(
                                (floor - 0.016).abs() < 0.003,
                                "floor {floor} run {run} hz {hz} a {a}"
                            );
                            checked[i] += 1;
                        }
                    }
                    assert!(checked.into_iter().all(|n| n > hz / 2));
                }
            }
        }
    }

    #[test]
    fn short_rises_do_not_throw_a_boot_across_the_stance() {
        // At a step the old contact must be released. Crossing the
        // centre of the stance still follows the root one tick at a time.
        for sprint in [false, true] {
            let speed = if sprint { 5.61 } else { 4.3 };
            let mut feet = Footwork::default();
            let mut p = BaseMotion {
                moving: 1.,
                sprint: f32::from(sprint),
                ..Default::default()
            };
            let mut seen = 0;
            let mut old = p.steps;
            for n in 0..96 {
                let pos = DVec3::new(
                    0.,
                    f64::from(n) * 0.0625,
                    -f64::from(n) * f64::from(speed) * 0.05,
                );
                feet.step(&mut p, pos, 0., speed, 0.05, None);
                if n > 15 {
                    for (a, b) in p.steps.into_iter().zip(old) {
                        if a.y.abs() < 0.0001 && b.y.abs() < 0.0001 && a.z * b.z < 0. {
                            seen += 1;
                            assert!(
                                ((a.z - b.z) - speed * 0.05).abs() < 0.002,
                                "stance {a} <- {b}"
                            );
                        }
                    }
                }
                old = p.steps;
            }
            assert!(seen > 5);
        }
    }

    #[test]
    fn walk_has_ground_contact_and_sprint_has_only_a_short_flight() {
        for sprint in [false, true] {
            let poses = samples(sprint, false, false);
            let mut air = 0;
            for body in &poses {
                let low = |i: usize| {
                    let foot = body[i];
                    foot.w_axis.y - 0.125 * (foot.z_axis.y.abs() + foot.x_axis.y.abs())
                };
                let floor = low(13).min(low(16));
                assert!(floor >= -0.002, "boot through ground {floor}");
                air += usize::from(floor > 0.020);
            }
            if sprint {
                assert!(
                    (10..=80).contains(&air),
                    "sprint air {air} / {}",
                    poses.len()
                );
            } else {
                assert_eq!(air, 0, "walk airborne");
            }
        }
    }

    #[test]
    fn keep_belt_level_and_shoulders_centred_in_both_gaits() {
        for sprint in [false, true] {
            let poses = samples(sprint, false, false);
            for (bone, axis, max_span) in
                [(4, 0, 0.017), (4, 1, 0.040), (2, 0, 0.026), (2, 1, 0.042)]
            {
                let mut min = f32::MAX;
                let mut max = f32::MIN;
                for p in &poses {
                    let v = p[bone].w_axis[axis];
                    max = max.max(v);
                    min = min.min(v);
                }
                assert!(
                    max - min < max_span,
                    "sprint {sprint} bone {bone} axis {axis} span {}",
                    max - min
                );
            }
        }
    }

    #[test]
    fn head_has_its_own_small_nod_and_remains_seated_on_the_shirt() {
        for sprint in [false, true] {
            let poses = samples(sprint, false, false);
            let mut min = 1_f32;
            let mut max = -1_f32;
            for body in poses {
                let face = body[0];
                assert!(face.z_axis.x.abs() < 0.065 && face.z_axis.y.abs() < 0.10);
                let base = body[1].w_axis.truncate();
                let top = body[2].w_axis.truncate();
                assert!(
                    (base.y - top.y) < -0.01 && base.distance(top) < 0.06,
                    "visible gap {base} {top}"
                );
                assert!((face.w_axis.distance(body[1].w_axis) - 0.50).abs() < 0.00001);
                min = min.min(face.z_axis.y);
                max = max.max(face.z_axis.y);
            }
            assert!(
                max - min > if sprint { 0.045 } else { 0.023 },
                "static head {min} {max}"
            );
        }
        let idle = BaseMotion::default().solve(None);
        assert!(idle[0].z_axis.y.abs() < 0.00001);
    }

    #[test]
    fn arm_sweeps_in_a_narrow_plane_and_opposes_the_same_side_leg() {
        for sprint in [false, true] {
            for slim in [false, true] {
                for reverse in [false, true] {
                    let poses = samples(sprint, slim, reverse);
                    for (i, foot) in [(5, 13), (8, 16)] {
                        let mut front = 0_f32;
                        let mut back = 0_f32;
                        for b in &poses {
                            let [a, e, w] = [i, i + 1, i + 2].map(|i| b[i].w_axis.truncate());
                            assert!((a.distance(e) - 0.375).abs() < 0.00001);
                            assert!((w.distance(e) - 0.375).abs() < 0.00001);
                            assert!(
                                (e.x - a.x).abs() < 0.042,
                                "elbow flare {} sprint {sprint}",
                                e.x - a.x
                            );
                            assert!((w.x - a.x).abs() < 0.052, "wrist crosses in");
                            let dz = w.z - a.z;
                            front = front.min(dz);
                            back = back.max(dz);
                            let leg = b[foot].w_axis.z;
                            if leg.abs() > 0.235 && b[foot].w_axis.y < 0.06 {
                                assert!(dz * leg < 0., "wrong arm {dz} foot {leg}");
                            }
                        }
                        assert!(front < -0.22 && back > 0.13, "swing {front} {back}");
                        for pair in poses.windows(2) {
                            let wrist_step = pair[0][i + 2].w_axis.distance(pair[1][i + 2].w_axis);
                            assert!(
                                wrist_step < 0.049,
                                "sprint {sprint} hand moved {wrist_step} in 1/120 s"
                            );
                        }
                    }
                }
            }
        }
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

    fn check_segments(body: &Frames, phase: f32) {
        for joint in [6, 9, 12, 15] {
            let mid = body[joint].w_axis;
            for end in [joint - 1, joint + 1] {
                let length = mid.distance(body[end].w_axis);
                assert!(
                    (length - 0.375).abs() < 0.00001,
                    "phase={phase} joint={joint} end={end} length={length}"
                );
            }
        }
    }

    #[test]
    fn two_bone_ik_preserves_segment_lengths_with_a_collinear_pole() {
        let root = Vec3::new(0.2, 0.3, 0.4);
        for dir in [Vec3::Y, Vec3::NEG_Y, Vec3::new(1., -2., 1.).normalize()] {
            let tip = root + dir * 0.4;
            for pole in [root, tip, root + dir * 0.9] {
                let joint = solve_two_bone_ik(root, tip, pole, 0.30, 0.27);
                assert!((joint.distance(root) - 0.30).abs() < 1e-5);
                assert!((joint.distance(tip) - 0.27).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn support_keeps_an_exactly_reachable_palm_and_lifts_the_elbow() {
        let shoulder = Vec3::new(0.37, 0.19, 0.1);
        for distance in [0., 0.52, 0.7496, 0.75] {
            let hand = shoulder + Vec3::NEG_Z * distance;
            let arm = supported_limb(shoulder, hand, shoulder + Vec3::new(0.4, -1., 0.), 0.142);
            assert!(arm.tip.distance(hand) < 0.00001, "{distance} {arm:?}");
            assert!(arm.mid.y >= 0.14199);
            assert!((arm.mid.distance(arm.root) - 0.375).abs() < 0.00001);
            assert!((arm.mid.distance(arm.tip) - 0.375).abs() < 0.00001);
        }
    }

    #[test]
    fn support_keeps_the_planted_foot_through_a_full_stride() {
        let body = BaseMotion {
            moving: 1.,
            phase: std::f32::consts::FRAC_PI_2,
            steps: [Vec3::Z * 0.30, Vec3::NEG_Z * 0.30],
            ..Default::default()
        }
        .solve(None);
        for (i, side) in [(13, 1.), (16, -1.)] {
            let sole = Vec3::new(0.13 * side, 0.016, 0.30 * side);
            assert!(body[i].w_axis.truncate().distance(sole) < 0.00001);
            assert!(body[i].y_axis.y > 0.999);
        }
        check_segments(&body, 0.25);
    }

    #[test]
    fn support_rejects_an_unreachable_step_without_detaching_the_hip() {
        let body = BaseMotion {
            steps: [Vec3::Z * 1.2, Vec3::ZERO],
            ..Default::default()
        }
        .solve(None);
        assert!(body[4].w_axis.y > 0.6);
        assert!(body[11].w_axis.distance(body[4].w_axis) < 0.126);
        assert!(body[13].w_axis.z < 0.75);
        assert!((body[13].w_axis.y - 0.016).abs() < 0.00001);
        check_segments(&body, 0.);
    }

    #[test]
    fn support_preserves_lengths_across_the_entire_gait_and_climb() {
        for n in 0..=120 {
            let progress = n as f32 / 120.;
            let phase = progress * std::f32::consts::TAU;
            let step = Vec3::Z * (0.32 * phase.sin());
            for slim in [false, true] {
                for (prone, climbing) in [(0., false), (0.5, false), (1., false), (0., true)] {
                    let motion = BaseMotion {
                        slim,
                        prone,
                        moving: 1.,
                        steps: [step, -step],
                        phase,
                        progress,
                        climbing,
                        ledge: climbing.then_some(Vec3::new(0., 1.45 - 1.65 * progress, -0.51)),
                        ..Default::default()
                    };
                    let mut body = motion.solve(None);
                    plant_palms(&mut body, motion, None);
                    check_segments(&body, progress);
                    for knee in [12, 15] {
                        assert!(body[knee].w_axis.y >= 0.14699, "{progress} {knee}");
                    }
                }
            }
        }
    }

    #[test]
    fn support_keeps_both_palms_flat_on_a_turned_ledge_and_releases() {
        let span = Quat::from_rotation_y(0.23) * Vec3::X;
        for slim in [false, true] {
            for (progress, height, distance) in
                [(0.22, 1.05, 0.62), (0.32, 0.57, 0.49), (0.41, 0.18, 0.38)]
            {
                let edge = Vec3::new(0.03, height, -distance);
                let motion = BaseMotion {
                    slim,
                    progress,
                    climbing: true,
                    ledge: Some(edge),
                    ..Default::default()
                };
                let mut body = motion.solve(None);
                plant_palms(&mut body, motion, Some(span));
                for (idx, side) in [(7, 1.), (10, -1.)] {
                    let goal = edge + span * (0.28 * side);
                    assert!(body[idx].w_axis.truncate().distance(goal) < 0.00001);
                    assert!(body[idx].y_axis.y > 0.99999);
                    assert!(body[idx - 1].w_axis.y >= height + 0.14499);
                }
                check_segments(&body, progress);
                let before = body;
                plant_palms(
                    &mut body,
                    BaseMotion {
                        progress: 1.,
                        ..motion
                    },
                    Some(span),
                );
                assert_eq!(body, before);
            }
        }
    }

    #[test]
    fn support_keeps_reachable_contacts_through_a_turn_at_the_edge() {
        for dir in [Vec3::X, Vec3::Z, Vec3::NEG_X, Vec3::NEG_Z] {
            for h in [0.18, 0.62, 1., 1.36, 1.51, 1.82, 2.] {
                let edge = Vec3::new(0.1, h, -0.46);
                let p = BaseMotion {
                    climbing: true,
                    progress: 0.35,
                    ledge: Some(edge),
                    ..Default::default()
                };
                let mut body = p.solve(None);
                plant_palms(&mut body, p, Some(dir));
                for (i, sign) in [(7, 1.), (10, -1.)] {
                    let at = edge + dir * (0.28 * sign);
                    let shoulder = body[i - 2].w_axis.truncate();
                    if at.distance(shoulder) <= 0.75 {
                        assert!(
                            body[i].w_axis.truncate().distance(at) < 0.00001,
                            "height={h} dir={dir:?} shoulder={shoulder:?} goal={at:?} actual={:?}",
                            body[i].w_axis
                        );
                    }
                    assert!(body[i].y_axis.y > 0.99999, "{h} {dir:?}");
                }
                check_segments(&body, h);
            }
        }
    }

    #[test]
    fn support_keeps_the_elbows_on_the_same_side_approaching_the_lip() {
        let mut previous = None::<Frames>;
        let mut worst = (0., 0., 0);
        for n in 0..=240 {
            let t = n as f32 / 240.;
            let motion = BaseMotion {
                climbing: true,
                progress: t,
                ledge: Some(Vec3::new(0., 1.45 - 1.65 * t, -0.51)),
                ..Default::default()
            };
            let mut body = motion.solve(None);
            plant_palms(&mut body, motion, None);
            if let Some(last) = previous {
                for i in [6, 9] {
                    let gap = body[i].w_axis.distance(last[i].w_axis);
                    if gap > worst.0 {
                        worst = (gap, t, i);
                    }
                }
            }
            previous = Some(body);
        }
        assert!(worst.0 < 0.0625, "{worst:?}");
    }

    #[test]
    fn supported_vault_has_time_to_touch_before_the_first_jump_apex() {
        // Recorded camera and observer offsets during the first 150 ms.
        for (t, y, z) in [
            (0.0716, 0.189, 0.45),
            (0.137, -0.022, 0.43),
            (0.0714, 0.935, 0.51),
            (0.203, -0.014, 0.41),
        ] {
            let at = Vec3::new(0., y, -z);
            let p = BaseMotion {
                progress: t,
                ledge: Some(at),
                climbing: true,
                moving: 0.6,
                ..Default::default()
            };
            let mut body = p.solve(None);
            plant_palms(&mut body, p, None);
            check_segments(&body, t);
            for (i, sign) in [(7, 1.), (10, -1.)] {
                let gap = body[i]
                    .w_axis
                    .truncate()
                    .distance(at + Vec3::X * (0.28 * sign));
                assert!(gap < 0.002, "t={t} y={y} gap={gap}");
            }
        }
    }

    #[test]
    fn palms_release_once_when_landing_on_a_low_ledge() {
        // A running jump reaches its apex above the lip, then drops back
        // onto it. Returning to the height of the feet is not another grip.
        for samples in [
            [
                (0.147, 0.580),
                (0.368, -0.166),
                (0.515, -0.252),
                (0.662, -0.024),
                (0.735, 0.0),
                (0.809, 0.0),
            ],
            [
                (0.132, 0.247),
                (0.263, -0.166),
                (0.395, -0.252),
                (0.526, -0.024),
                (0.592, 0.0),
                (0.658, 0.0),
            ],
        ] {
            let weight = samples.map(|(progress, height)| {
                BaseMotion {
                    climbing: true,
                    progress,
                    ledge: Some(Vec3::new(0., height, -0.42)),
                    ..Default::default()
                }
                .reach()
            });
            assert!(weight[0] > 0.98);
            assert!(weight[2] == 0.);
            assert!(weight[3..].iter().all(|w| *w < 0.01), "{weight:?}");
        }
    }

    #[test]
    fn support_does_not_stretch_to_a_ledge_above_the_shoulders() {
        let p = BaseMotion {
            climbing: true,
            progress: 0.3,
            ledge: Some(Vec3::new(0., 2.3, -0.5)),
            ..Default::default()
        };
        let mut body = p.solve(None);
        plant_palms(&mut body, p, None);
        check_segments(&body, p.progress);
        for shoulder in [5, 8] {
            assert!(body[shoulder].w_axis.distance(body[shoulder + 2].w_axis) <= 0.75001);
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

    #[test]
    fn prone_head_stays_anchored_to_neck_and_airborne_lifts_legs() {
        let prone = BaseMotion {
            prone: 1.0,
            ..Default::default()
        }
        .solve(None);
        // Collar (index 1) / neck must stay closely attached to upper chest (index 2).
        let neck_to_head = prone[1]
            .w_axis
            .truncate()
            .distance(prone[2].w_axis.truncate());
        assert!(
            neck_to_head < 0.28,
            "prone head detached from neck: {neck_to_head}"
        );
        check_segments(&prone, 0.0);

        let grounded = BaseMotion::default().solve(None);
        let jumping = BaseMotion {
            airborne: 1.0,
            vy_mps: 6.0,
            ..Default::default()
        }
        .solve(None);
        let falling = BaseMotion {
            airborne: 1.0,
            vy_mps: -9.0,
            ..Default::default()
        }
        .solve(None);
        assert!(
            jumping[13].w_axis.y > grounded[13].w_axis.y + 0.05
                || jumping[16].w_axis.y > grounded[16].w_axis.y + 0.05,
            "jump pose should lift feet off ground"
        );
        assert!(
            falling[13].w_axis.y > grounded[13].w_axis.y + 0.05,
            "fall pose should lift legs into brace"
        );
        check_segments(&jumping, 0.0);
        check_segments(&falling, 0.0);
    }

    #[test]
    fn airborne_knees_keep_a_bend_through_the_apex_and_the_landing_blend() {
        for crouch in [0., 0.5, 1.] {
            for moving in [0., 1.] {
                for phase in [0., std::f32::consts::FRAC_PI_2, std::f32::consts::PI] {
                    for i in -48..=28 {
                        let vy_mps = i as f32 * 0.25;
                        for (airborne, landing_01) in [(1., 0.), (0.8, 0.8), (0.35, 1.)] {
                            let body = BaseMotion {
                                airborne,
                                vy_mps,
                                landing_01,
                                crouch,
                                moving,
                                phase,
                                sprint: moving,
                                ..Default::default()
                            }
                            .solve(None);
                            check_segments(&body, phase);
                            for l in [11, 14] {
                                let hip = body[l].w_axis.truncate();
                                let knee = body[l + 1].w_axis.truncate();
                                let foot = body[l + 2].w_axis.truncate();
                                let flex = (knee - hip).cross(foot - knee).x;
                                let span = foot.distance(hip);
                                assert!(
                                    flex < -0.01 && span > 0.35,
                                    "knee {l} {crouch} {moving} {phase} {vy_mps} {airborne} {landing_01}: {flex} {span}"
                                );
                                let sole = body[l + 2];
                                let low =
                                    foot.y - 0.125 * (sole.x_axis.y.abs() + sole.z_axis.y.abs());
                                assert!(low >= 0., "sole {l} {vy_mps} {airborne} {low}");
                                if airborne == 1. && (-2.0..=0.0).contains(&vy_mps) {
                                    assert!(foot.y > 0.055, "apex {l} {vy_mps} {}", foot.y);
                                }
                            }
                            assert!(body[12].w_axis.x - body[15].w_axis.x > 0.18);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn parkour_legs_never_fold_or_cross_and_landing_compresses_while_moving() {
        for kind in [1u8, 2, 3] {
            for step in 0..=20 {
                let t = step as f32 / 20.0;
                for ey in [1.15_f32, 0.70, 0.35, 0.10, -0.02] {
                    let motion = BaseMotion {
                        climbing: true,
                        parkour_kind: kind,
                        progress: t,
                        ledge: Some(Vec3::new(0.0, ey, -0.43)),
                        moving: 1.0,
                        ..Default::default()
                    };
                    let body = motion.solve(None);
                    check_segments(&body, t);
                    assert!(
                        body[4].w_axis.y >= 0.34,
                        "kind={kind} t={t} ey={ey} pelvis sank: {}",
                        body[4].w_axis.y
                    );
                    for leg_start in [11usize, 14] {
                        let hip = body[leg_start].w_axis.truncate();
                        let knee = body[leg_start + 1].w_axis.truncate();
                        let foot = body[leg_start + 2].w_axis.truncate();
                        let u = (knee - hip).normalize();
                        let v = (foot - knee).normalize();
                        let flex_deg = u.dot(v).clamp(-1.0, 1.0).acos().to_degrees();
                        assert!(
                            flex_deg <= 122.0,
                            "kind={kind} t={t} ey={ey} leg={leg_start} over-folded: {flex_deg:.1} deg"
                        );
                    }
                    assert!(
                        body[12].w_axis.x > body[15].w_axis.x - 0.03,
                        "kind={kind} t={t} ey={ey} knees crossed: R={} L={}",
                        body[12].w_axis.x,
                        body[15].w_axis.x
                    );
                }
            }
        }
        // Moving landing must visibly drop pelvis even at full running speed (moving = 1.0)!
        let run_flat = BaseMotion {
            moving: 1.0,
            sprint: 1.0,
            phase: 0.7,
            ..Default::default()
        }
        .solve(None);
        let run_land = BaseMotion {
            moving: 1.0,
            sprint: 1.0,
            phase: 0.7,
            landing_01: 0.85,
            airborne: 0.4,
            ..Default::default()
        }
        .solve(None);
        let drop = run_flat[4].w_axis.y - run_land[4].w_axis.y;
        assert!(
            drop >= 0.16,
            "moving landing squat too weak: pelvis drop={drop:.3}m"
        );
    }

    #[test]
    fn lateral_peek_lean_zero_matches_rest_pose_and_tilts_cleanly_left_right() {
        let rest = BaseMotion::default().solve(None);
        for neutral in [0.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let body = BaseMotion {
                lean_lat: neutral,
                ..Default::default()
            }
            .solve(None);
            assert_eq!(body, rest, "neutral lean_lat={neutral:?} must match rest pose bit-for-bit");
        }

        let right = BaseMotion {
            lean_lat: 1.0,
            ..Default::default()
        }
        .solve(None);
        let left = BaseMotion {
            lean_lat: -1.0,
            ..Default::default()
        }
        .solve(None);
        // Out-of-range inputs clamp cleanly to [-1, 1].
        assert_eq!(
            BaseMotion {
                lean_lat: 5.0,
                ..Default::default()
            }
            .solve(None),
            right
        );
        assert_eq!(
            BaseMotion {
                lean_lat: -5.0,
                ..Default::default()
            }
            .solve(None),
            left
        );

        // Pelvis shifts symmetrically ±0.14 while keeping legs anchored to the ground.
        assert!((right[4].w_axis.x - 0.14).abs() < 1e-5, "right pelvis.x={}", right[4].w_axis.x);
        assert!((left[4].w_axis.x + 0.14).abs() < 1e-5, "left pelvis.x={}", left[4].w_axis.x);
        assert!((right[4].w_axis.y - left[4].w_axis.y).abs() < 1e-5);

        // Torso rolls -0.30 right / +0.30 left; head tilts -0.24 / +0.24 without detaching from neck.
        let (_, _, rest_roll) = Quat::from_mat4(&rest[2]).to_euler(EulerRot::YXZ);
        let (_, _, right_roll) = Quat::from_mat4(&right[2]).to_euler(EulerRot::YXZ);
        let (_, _, left_roll) = Quat::from_mat4(&left[2]).to_euler(EulerRot::YXZ);
        assert!((right_roll - (rest_roll - 0.30)).abs() < 1e-4, "right_roll={right_roll}");
        assert!((left_roll - (rest_roll + 0.30)).abs() < 1e-4, "left_roll={left_roll}");

        let (_, _, right_head_roll) = Quat::from_mat4(&right[0]).to_euler(EulerRot::YXZ);
        let (_, _, left_head_roll) = Quat::from_mat4(&left[0]).to_euler(EulerRot::YXZ);
        assert!((right_head_roll + 0.24).abs() < 1e-4, "right_head_roll={right_head_roll}");
        assert!((left_head_roll - 0.24).abs() < 1e-4, "left_head_roll={left_head_roll}");

        let dx_right = right[2].w_axis.x - rest[2].w_axis.x;
        let dx_left = left[2].w_axis.x - rest[2].w_axis.x;
        assert!(dx_right > 0.30, "right peek neck shift too small: {dx_right}");
        assert!(dx_left < -0.30, "left peek neck shift too small: {dx_left}");
        assert!((dx_right + dx_left).abs() < 0.01, "asymmetric neck peek: {dx_right} vs {dx_left}");

        // Smooth continuous sweep from -1.0 to +1.0 with finite orthonormal frames and zero cracks.
        let mut prev: Option<Frames> = None;
        for step in 0..=40 {
            let lean_lat = -1.0 + 2.0 * (step as f32 / 40.0);
            let body = BaseMotion {
                lean_lat,
                ..Default::default()
            }
            .solve(None);
            check_segments(&body, lean_lat);
            for (idx, m) in body.iter().enumerate() {
                assert!(
                    m.is_finite() && (m.determinant() - 1.0).abs() < 1e-4,
                    "lean_lat={lean_lat} frame={idx} invalid"
                );
                if let Some(last) = prev {
                    let delta = m.w_axis.truncate().distance(last[idx].w_axis.truncate());
                    assert!(
                        delta < 0.03,
                        "lean_lat={lean_lat} frame={idx} discontinuous step {delta}"
                    );
                }
            }
            assert!(
                body[1].w_axis.truncate().distance(body[2].w_axis.truncate()) < 0.06,
                "head detached from neck at lean_lat={lean_lat}"
            );
            for hip in [11, 14] {
                let d = body[hip].w_axis.truncate().distance(body[4].w_axis.truncate());
                assert!(d < 0.13, "hip socket {hip} detached ({d}) at lean_lat={lean_lat}");
            }
            for shoulder in [5, 8] {
                let d = body[shoulder]
                    .w_axis
                    .truncate()
                    .distance(body[2].w_axis.truncate());
                assert!(d < 0.38, "shoulder {shoulder} detached ({d}) at lean_lat={lean_lat}");
            }
            for boot in [13, 16] {
                assert!(
                    (body[boot].w_axis.y - 0.016).abs() < 0.002,
                    "boot {boot} lifted at lean_lat={lean_lat}: y={}",
                    body[boot].w_axis.y
                );
            }
            prev = Some(body);
        }
    }

    #[test]
    fn ads_cheek_weld_shifts_right_deepens_stance_and_composes_with_peek_lean() {
        let rest = BaseMotion::default().solve(None);
        let ads = BaseMotion {
            ads: 1.0,
            ..Default::default()
        }
        .solve(None);

        // Head shifts right (+X), down (-Y), and forward (-Z) relative to neck into cheek-weld.
        let head_center = |f: &Frames| (f[0].w_axis.truncate() + f[1].w_axis.truncate()) * 0.5;
        let rest_rel = head_center(&rest) - rest[2].w_axis.truncate();
        let ads_rel = head_center(&ads) - ads[2].w_axis.truncate();
        let d_head = ads_rel - rest_rel;
        assert!(d_head.x > 0.05, "ADS head must shift right (+X) toward stock: {d_head}");
        assert!(d_head.y < -0.02, "ADS head must tuck down (-Y) toward stock: {d_head}");
        assert!(d_head.z < -0.02, "ADS head must lean forward (-Z) into sight: {d_head}");

        // Head tilts -0.17 rad right onto the right buttstock and nods -0.05 rad down.
        let (_, ads_head_pitch, ads_head_roll) = Quat::from_mat4(&ads[0]).to_euler(EulerRot::YXZ);
        assert!(
            (ads_head_roll + 0.17).abs() < 1e-4,
            "ADS cheek-weld roll={ads_head_roll}"
        );
        assert!(
            (ads_head_pitch + 0.05).abs() < 1e-4,
            "ADS head nod={ads_head_pitch}"
        );

        // Torso deepens forward lean (-0.07) and right-bladed combat yaw (-0.17).
        let (rest_yaw, rest_pitch, _) = Quat::from_mat4(&rest[2]).to_euler(EulerRot::YXZ);
        let (ads_yaw, ads_pitch, _) = Quat::from_mat4(&ads[2]).to_euler(EulerRot::YXZ);
        assert!(
            ((ads_pitch - rest_pitch) + 0.07).abs() < 1e-4,
            "ADS torso lean delta={}",
            ads_pitch - rest_pitch
        );
        assert!(
            ((ads_yaw - rest_yaw) + 0.17).abs() < 1e-4,
            "ADS torso yaw delta={}",
            ads_yaw - rest_yaw
        );

        // Prone ADS cancels upright cheek-weld offsets cleanly.
        let prone_hip = BaseMotion {
            prone: 1.0,
            ..Default::default()
        }
        .solve(None);
        let prone_ads = BaseMotion {
            prone: 1.0,
            ads: 1.0,
            ..Default::default()
        }
        .solve(None);
        assert_eq!(prone_ads[0], prone_hip[0], "prone ADS must not drag head into ground");
        assert_eq!(prone_ads[2], prone_hip[2], "prone ADS must keep prone torso alignment");

        // Additive head_roll composition with Q/E lean_lat stays cleanly within [-0.42, 0.42].
        let ads_right = BaseMotion {
            ads: 1.0,
            lean_lat: 1.0,
            ..Default::default()
        }
        .solve(None);
        let ads_left = BaseMotion {
            ads: 1.0,
            lean_lat: -1.0,
            ..Default::default()
        }
        .solve(None);
        let (_, _, roll_r) = Quat::from_mat4(&ads_right[0]).to_euler(EulerRot::YXZ);
        let (_, _, roll_l) = Quat::from_mat4(&ads_left[0]).to_euler(EulerRot::YXZ);
        assert!((roll_r + 0.41).abs() < 1e-4 && roll_r >= -0.42, "roll_r={roll_r}");
        assert!((roll_l - 0.07).abs() < 1e-4 && roll_l <= 0.42, "roll_l={roll_l}");

        // Continuous ADS blend from 0 -> 1 produces finite orthonormal frames with zero snaps.
        let mut prev: Option<Frames> = None;
        for step in 0..=20 {
            let body = BaseMotion {
                ads: step as f32 / 20.0,
                ..Default::default()
            }
            .solve(None);
            check_segments(&body, step as f32 / 20.0);
            for (idx, m) in body.iter().enumerate() {
                assert!(m.is_finite() && (m.determinant() - 1.0).abs() < 1e-4);
                if let Some(last) = prev {
                    assert!(
                        m.w_axis.truncate().distance(last[idx].w_axis.truncate()) < 0.015,
                        "ADS blend step={step} frame={idx} snapped"
                    );
                }
            }
            prev = Some(body);
        }
    }

    #[test]
    fn first_person_unarmed_sprint_shoulder_does_not_oscillate_with_stride_phase() {
        let mut first_offset: Option<Vec3> = None;
        for i in 0..=16 {
            let phase = i as f32 * std::f32::consts::TAU / 16.0;
            let body = BaseMotion {
                moving: 1.0,
                sprint: 1.0,
                phase,
                free_hand: Some(Vec3::new(0.30, 1.40, -0.85)),
                ..Default::default()
            }
            .solve(None);
            let rel = body[5].w_axis.truncate() - body[2].w_axis.truncate();
            if let Some(expected) = first_offset {
                assert!(
                    rel.distance(expected) < 1e-5,
                    "1P right shoulder oscillated at phase={phase}: {rel:?} vs {expected:?}"
                );
            } else {
                first_offset = Some(rel);
            }
        }
    }
}
