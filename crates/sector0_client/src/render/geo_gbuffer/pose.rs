use super::avatar::{Palette, RINGS, frame, limb};
use super::peer::Pose;
use crate::geo_mesh::BakedGeoMesh;
use crate::infantry::anim::{
    ActiveWeaponClip, WeaponAnimPlayback, WeaponAnimSet, evaluate_weapon_bones,
};
use crate::render::viewmodel_pass::solve_two_bone_ik;
use glam::{EulerRot, Mat4, Quat, Vec3};
use sector0_protocol::messages::{BODY_ACTION_CLIMB_2B, BODY_ACTION_MANTLE_1B};
use sector0_protocol::messages::{
    BODY_ACTION_INSPECT, BODY_ACTION_RELOAD_DRY, BODY_ACTION_RELOAD_TAC,
};

fn reach(p: Pose) -> f32 {
    if let Some(at) = p.ledge
        && (BODY_ACTION_MANTLE_1B..=BODY_ACTION_CLIMB_2B).contains(&p.action)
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

pub(super) struct Solved {
    pub body: Palette,
    pub held: Mat4,
    pub fx_held: Mat4,
    pub bones: Vec<Mat4>,
    pub slots: [Option<Mat4>; 5],
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
fn ease(t: f32) -> f32 {
    let s = t.clamp(0., 1.);
    s * s * (3. - 2. * s)
}
fn pulse(t: f32, start: f32, peak: f32, end: f32) -> f32 {
    ease((t - start) / (peak - start)) * ease((end - t) / 0.12)
}

fn body_pose(p: Pose) -> Palette {
    let mut body = [Mat4::IDENTITY; RINGS];
    let Pose {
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
    let brace = if (BODY_ACTION_MANTLE_1B..=BODY_ACTION_CLIMB_2B).contains(&p.action) {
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
        let stride = p.steps[i];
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

pub(super) fn carrying_device(
    p: Pose,
    slim: bool,
    device: crate::tactical::presentation::Device,
) -> (Palette, Mat4) {
    let mut body = body_pose(p);
    let eye = body[1].w_axis.truncate() + Vec3::Y * 0.19;
    let (base, right, left) = p.operator.pose(device, eye, false, p.device_time, p.moving);
    let pivot = body[2].w_axis.truncate();
    let q = Quat::from_mat4(&body[3]) * Quat::from_rotation_x(p.pitch.clamp(-0.5, 0.5) * 0.36);
    let tilt = Mat4::from_rotation_translation(q, pivot - q * pivot);
    for (side, wrist, index) in [(1., right, 5), (-1., left, 8)] {
        let shoulder = pivot + Vec3::X * side * if slim { 0.33 } else { 0.37 };
        let mut tip = tilt.transform_point3(wrist);
        if side < 0. && p.operator.worn > 0. {
            let action = (p.operator.lowered * std::f32::consts::PI).sin().max(0.);
            let reach = (action * 1.6).min(1.);
            let temple =
                body[1].transform_point3(Vec3::new(-0.31, 0.36 - 0.09 * p.operator.lowered, -0.23));
            tip = tip.lerp(temple, reach * reach * (3. - 2. * reach));
        }
        let pole = shoulder + q * Vec3::new(side * 0.42, -0.75, 0.05);
        let elbow = solve_two_bone_ik(shoulder, tip, pole, 0.375, 0.375);
        body[index..index + 3].copy_from_slice(&limb(shoulder, elbow, tip));
    }
    let turn = p.roll.map_or(Mat4::IDENTITY, |roll| {
        let turn = roll_pose(&mut body, roll, slim);
        let lift = 0.003 - roll_floor(&body, slim);
        for ring in &mut body {
            ring.w_axis.y += lift;
        }
        Mat4::from_translation(Vec3::Y * lift) * turn
    });
    (
        body,
        turn * tilt * base * Mat4::from_scale(Vec3::splat(0.5)),
    )
}

pub(super) fn using_item(
    p: Pose,
    slim: bool,
    item: crate::infantry::item_use::Use,
) -> (Palette, Mat4) {
    let mut body = body_pose(p);
    let eye = body[1].w_axis.truncate() + Vec3::Y * 0.19;
    let (prop, right, left) = item.pose(eye, false);
    for (side, hand, i) in [(1., right, 5), (-1., left, 8)] {
        let shoulder = body[2].w_axis.truncate() + Vec3::X * side * if slim { 0.33 } else { 0.37 };
        let pole = shoulder + Vec3::new(side * 0.47, -1., 0.04);
        let elbow = solve_two_bone_ik(shoulder, hand, pole, 0.375, 0.375);
        let grip = hand + Vec3::new(side * 0.048, -0.065, 0.025);
        body[i..i + 3].copy_from_slice(&limb(shoulder, elbow, grip));
    }
    (body, prop)
}

fn plant_palms(body: &mut Palette, p: Pose, slim: bool) {
    let Some(edge) = p.ledge else {
        return;
    };
    let w = reach(p);
    if w <= 0. {
        return;
    }
    let span = p.palm_side.unwrap_or(Vec3::X);
    let flat = Quat::from_rotation_arc(Vec3::X, span);
    let neck = body[2].w_axis.truncate();
    for (side, start) in [(1., 5), (-1., 8)] {
        let target = edge + span * (0.28 * side);
        let arm = &mut body[start..start + 3];
        let shoulder = arm[0]
            .w_axis
            .truncate()
            .lerp(neck + Vec3::X * side * if slim { 0.344 } else { 0.375 }, w);
        let hand = arm[2].w_axis.truncate().lerp(target, w);
        let pole = shoulder + Vec3::new(side * 0.64, 0.16, 0.72);
        let mut elbow = solve_two_bone_ik(shoulder, hand, pole, 0.375, 0.375);
        elbow.y = elbow.y.max(hand.y + 0.145 * w);
        let [a, b, c] = limb(shoulder, elbow, hand);
        let wrist = Quat::from_mat4(&c).slerp(flat, w);
        arm.copy_from_slice(&[a, b, frame(hand, wrist)]);
    }
}

// Tuck first, rotate the compact silhouette and then extend into the
// original stance. A prone player rolls about the long axis of the body.
fn roll_pose(body: &mut Palette, r: crate::infantry::roll::Roll, slim: bool) -> Mat4 {
    let t = r.progress();
    let tuck = ease(t / 0.29) * ease((1. - t) / 0.31);
    let mut curled = *body;
    let pelvis = if r.prone {
        Vec3::new(0., 0.24, 0.31)
    } else {
        Vec3::new(0., 0.47, 0.27)
    };
    let spine = Quat::from_rotation_x(if r.prone { -1.53 } else { -0.94 });
    let neck = pelvis + spine * Vec3::Y * 0.70;
    let nod = Quat::from_rotation_x(if r.prone { -1.18 } else { -1.92 });
    let head = neck + nod * Vec3::Y * 0.22;
    curled[0] = frame(head + nod * Vec3::Y * 0.25, nod);
    curled[1] = frame(head - nod * Vec3::Y * 0.25, nod);
    curled[2] = frame(neck, spine);
    curled[3] = frame(neck.lerp(pelvis, 0.5), spine);
    curled[4] = frame(pelvis, spine);
    for (s, a, l) in [(1., 5, 11), (-1., 8, 14)] {
        let shoulder = neck + Vec3::X * s * if slim { 0.326 } else { 0.355 };
        let elbow = shoulder + Vec3::new(0.028 * s, -0.305, 0.19);
        let palm = elbow + Vec3::new(-0.219 * s, 0.015, -0.293);
        curled[a..a + 3].copy_from_slice(&limb(shoulder, elbow, palm));
        let hip = pelvis + Vec3::X * (0.133 * s);
        let knee = hip
            + if r.prone {
                Vec3::new(0.02 * s, -0.06, 0.366)
            } else {
                Vec3::new(0.03 * s, -0.087, -0.36)
            };
        let foot = knee
            + if r.prone {
                Vec3::new(0., 0.122, 0.345)
            } else {
                Vec3::new(0., -0.234, 0.286)
            };
        curled[l..l + 3].copy_from_slice(&limb(hip, knee, foot));
    }
    let rotate = r.rotation();
    let center = Vec3::Y * if r.prone { 0.24 } else { 0.68 };
    for (orig, goal) in body.iter_mut().zip(curled) {
        let at = orig.w_axis.truncate().lerp(goal.w_axis.truncate(), tuck);
        let q = Quat::from_mat4(orig).slerp(Quat::from_mat4(&goal), tuck);
        *orig = frame(center + rotate * (at - center), rotate * q);
    }
    frame(center - rotate * center, rotate)
}

fn roll_floor(body: &Palette, slim: bool) -> f32 {
    let mut low = f32::MAX;
    for (i, orig) in body.iter().enumerate() {
        // Extent along world Y of the actual rotated skin cross-section,
        // including the outer skin layer (hat, sleeves, trousers).
        let (x, z, extra) = match i {
            0 | 1 => (4., 4., 0.5),
            2..=4 => (4., 2., 0.25),
            5..=10 if slim => (1.5, 2., 0.25),
            _ => (2., 2., 0.25),
        };
        let rim = orig.x_axis.y.abs() * (x + extra)
            + orig.z_axis.y.abs() * (z + extra)
            + extra * orig.y_axis.y.abs();
        low = low.min(orig.w_axis.y - rim / 16.);
    }
    low
}

pub(super) fn unarmed(p: Pose, slim: bool) -> Palette {
    let mut body = body_pose(p);
    let neck = body[2].w_axis.truncate();
    for (i, (side, start)) in [(1., 5), (-1., 8)].into_iter().enumerate() {
        let shoulder = neck + Vec3::X * side * if slim { 0.344 } else { 0.375 };
        // The elbow follows the opposite foot even while walking backwards.
        let swing = (p.steps[i].z / 0.30).clamp(-1., 1.);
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
        body[start..start + 3].copy_from_slice(&limb(shoulder, elbow, hand));
    }
    plant_palms(&mut body, p, slim);
    if let Some(r) = p.roll {
        roll_pose(&mut body, r, slim);
        let lift = 0.003 - roll_floor(&body, slim);
        for ring in &mut body {
            ring.w_axis.y += lift;
        }
    }
    body
}

fn placement(p: Pose, neck: Vec3, scale: f32, rear: f32, cant: f32) -> (Mat4, Quat) {
    let Pose {
        prone,
        ads,
        phase,
        moving,
        ..
    } = p;
    let stride = phase.sin() * moving;
    let bounce = phase.cos().powi(2) * moving;
    let pitch = p.pitch.clamp(-1.25, 1.25);
    let ready = ease(p.ready * 1.65);
    let run = p.carry_sprint.unwrap_or(p.sprint) * (1. - ads) * (1. - prone) * (1. - ready);
    let down = run * 0.34 + 0.55 * p.lower + p.blocked * 0.31;
    let swing = 0.026 * stride * (1. - ads);
    let rot = Quat::from_euler(
        EulerRot::YXZ,
        (0.39 - 0.095 * ads + swing + run * 0.23 + 0.09 * cant - 0.11 * prone)
            * (1. - 0.65 * ease(pitch / 0.85)),
        mix(
            (pitch * 0.82 - 0.026 * (1. - ads) * (1. - ready) - down + 0.102 * p.kick)
                .clamp(-0.94, 0.94),
            (pitch * 0.6 + 0.02 + 0.06 * p.kick).clamp(-0.06, 0.62),
            prone,
        ),
        -0.05 - 0.39 * cant - 0.12 * run + swing,
    );
    // Socket just outside the shoulder, in front of the chest and to the
    // side of the head even at maximum upward/downward pitch.
    let socket = neck
        + Vec3::new(
            mix(0.323, 0.355, prone) + 0.008 * ads + 0.035 * ease(pitch / 0.85),
            mix(
                -0.177 + 0.045 * ads.max(ready * 0.85) - 0.065 * run - 0.044 * cant,
                0.063 + 0.047 * ads,
                prone,
            ) + 0.012 * bounce,
            -0.11 - 0.125 * prone + 0.030 * p.kick,
        );
    let held = Mat4::from_scale_rotation_translation(
        Vec3::splat(scale),
        rot,
        socket - rot * Vec3::Z * rear * scale,
    );
    (held, rot)
}

pub(super) fn solve(
    p: Pose,
    slim: bool,
    baked: &BakedGeoMesh,
    clips: &WeaponAnimSet,
    optic: bool,
    scale: f32,
    rear: f32,
) -> Solved {
    let mut body = body_pose(p);
    let neck = body[2].w_axis.truncate();
    let spine = Quat::from_mat4(&body[2]);
    let prone = p.prone;
    let clip = match p.action {
        BODY_ACTION_RELOAD_DRY => ActiveWeaponClip::ReloadEmpty,
        BODY_ACTION_RELOAD_TAC => ActiveWeaponClip::ReloadTactical,
        BODY_ACTION_INSPECT => ActiveWeaponClip::Inspect,
        _ => ActiveWeaponClip::Idle,
    };
    let inspect = clip == ActiveWeaponClip::Inspect;
    let reload = matches!(
        clip,
        ActiveWeaponClip::ReloadEmpty | ActiveWeaponClip::ReloadTactical
    );
    let t = if reload || inspect { p.progress } else { 0. };
    let authored_reload = reload && clips.drives_left_wrist(clip);
    let cant = if inspect || authored_reload {
        0.
    } else {
        (t * std::f32::consts::PI).sin().max(0.)
    };
    let time_s = clips
        .clips
        .get(clip.clip_name())
        .map_or(0., |c| c.length_s * t);
    let mut bones = evaluate_weapon_bones(
        baked,
        clips,
        WeaponAnimPlayback {
            clip,
            time_s,
            has_optic: optic,
            bolt_kick_m: p.kick * 0.035,
            ..Default::default()
        },
    )
    .to_vec();
    bones.resize(baked.bones.len().max(1), Mat4::IDENTITY);
    // The clip's large camera-relative rotation belongs to the viewmodel.
    // Rebase all tracks to the animated body, keeping relative motion intact.
    let motion = baked
        .bone_by_name
        .get("weapon_body")
        .and_then(|i| bones.get(*i))
        .copied()
        .unwrap_or(Mat4::IDENTITY);
    let inv = motion.inverse();
    if inv.is_finite() {
        for m in &mut bones {
            *m = inv * *m;
        }
    }
    let bone = |name: &str| -> Option<Mat4> {
        let i = *baked.bone_by_name.get(name)?;
        Some(*bones.get(i)? * Mat4::from_translation(baked.bones.get(i)?.pivot_m))
    };
    let slots = [
        "slot_optic",
        "slot_muzzle",
        "slot_underbarrel",
        "slot_tactical_side",
        "slot_mag",
    ]
    .map(bone);
    let r = bone("hand_right_ik").map_or(Vec3::ZERO, |m| m.w_axis.truncate());
    let mut l = bone("hand_left_ik").map_or(r, |m| m.w_axis.truncate());
    if reload && !authored_reload {
        l = crate::infantry::anim::fallback_wrist(l, slots[4], bone("charging_handle"), clip, t);
    }
    // On short props both wrist targets used to collapse onto the shoulder.
    // Use the rest pose so moving tracks never push the whole item around.
    let reach_gap = baked
        .bone_by_name
        .get("hand_right_ik")
        .and_then(|i| baked.bones.get(*i))
        .map_or(0., |b| (0.32 - (rear - b.pivot_m.z) * scale).max(0.));
    let anchor = neck + Vec3::new(-0.49, 0.14, -1.19) * reach_gap;
    let (mut held, mut rot) = placement(p, anchor, scale, rear, cant);
    if (inspect || authored_reload) && motion.is_finite() {
        // Preserve the silhouette in world space with a smaller arc than the
        // camera clip. Pivot about the rear socket, outside the avatar.
        // Clear the cheek before rolling. At steep pitch, limit how far
        // the eye-space animation swings back towards the head.
        let out = pulse(t, 0., if inspect { 0.17 } else { 0.12 }, 1.);
        let arc = mix(0.50, 0.21, prone) * (1. - 0.70 * ease(p.pitch.abs() / 1.2));
        let tilt = Quat::IDENTITY.slerp(Quat::from_mat4(&motion), arc * out);
        let lift = if inspect { 0.025 } else { -0.035 };
        let shift = Vec3::new(0.112, lift * (1. - prone), -0.112) * out;
        let pivot = held.transform_point3(Vec3::Z * rear);
        rot = (rot * tilt).normalize();
        held = Mat4::from_scale_rotation_translation(
            Vec3::splat(scale),
            rot,
            pivot + shift - rot * Vec3::Z * rear * scale,
        );
    }
    // When the event arrives the next displayed frame has already raised the
    // hands. Use the same placement for its particles, even on the first frame.
    let fx_held = placement(
        Pose {
            ready: 1.,
            kick: 0.66,
            ..p
        },
        anchor,
        scale,
        rear,
        cant,
    )
    .0;
    let right = held.transform_point3(r) + rot * Vec3::new(0.014, -0.051, 0.);
    let left = held.transform_point3(l) + rot * Vec3::new(-0.046, -0.113, 0.);
    for (side, target, start) in [(1., right, 5), (-1., left, 8)] {
        let shoulder =
            neck + spine * Vec3::new(side * if slim { 0.324 } else { 0.352 }, -0.115, -0.03);
        let pole = shoulder + Vec3::new(side * (0.36 + 0.74 * prone), -1., 0.05);
        let mut elbow = solve_two_bone_ik(shoulder, target, pole, 0.35, 0.35);
        let pull = p.prone * p.moving * side * (p.phase + 0.45).cos();
        elbow.z += 0.086 * pull;
        elbow.x += 0.040 * side * pull;
        elbow.y = elbow.y.max(0.14 + 0.05 * pull.max(0.));
        let root = shoulder + (shoulder - elbow).normalize_or_zero() * 0.10;
        let tip =
            target + (target - elbow).normalize_or_zero() * if side < 0. { 0.032 } else { 0.055 };
        if let Some(slice) = body.get_mut(start..start + 3) {
            slice.copy_from_slice(&limb(root, elbow, tip));
        }
    }
    let mut fx_held = fx_held;
    if let Some(roll) = p.roll {
        let turn = roll_pose(&mut body, roll, slim);
        let t = roll.progress();
        let tuck = ease(t / 0.24) * ease((1. - t) / 0.24);
        let chest = body[3];
        let axis = Quat::from_mat4(&chest)
            * Quat::from_rotation_z(if roll.lateral() { 1.01 } else { 0.11 })
            * Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let mid = (r + l) * 0.5;
        let at = (turn * held).transform_point3(mid).lerp(
            chest.transform_point3(Vec3::new(0.045, 0.022, -0.275)),
            tuck,
        );
        let q = (Quat::from_mat4(&turn) * rot).slerp(axis, tuck);
        held = Mat4::from_scale_rotation_translation(Vec3::splat(scale), q, at - q * mid * scale);
        // Keep both wrists attached throughout the transition, including
        // the frames where the player is upside down.
        for (start, side, grip) in [(5, 1., r), (8, -1., l)] {
            let arm = &mut body[start..start + 3];
            let root = arm[0].w_axis.truncate();
            let tip = held.transform_point3(grip)
                + chest.transform_vector3(Vec3::new(side * 0.024, -0.052, -0.073));
            let pole = root + chest.transform_vector3(Vec3::new(side * 0.54, -0.76, -0.28));
            let elbow = solve_two_bone_ik(root, tip, pole, 0.375, 0.375);
            let posed = limb(root, elbow, tip);
            let blend = ease(t / 0.12) * ease((1. - t) / 0.12);
            for (bone, next) in arm.iter_mut().zip(posed) {
                *bone = frame(
                    bone.w_axis.truncate().lerp(next.w_axis.truncate(), blend),
                    Quat::from_mat4(bone).slerp(Quat::from_mat4(&next), blend),
                );
            }
        }
        // Ground the finished pose after solving both elbows. The supporting
        // point changes between shoulder, head, sleeve and the held mesh.
        let low = baked
            .vertices
            .iter()
            .filter_map(|v| {
                let joint = bones.get(v.bone_idx as usize)?;
                Some(
                    held.transform_point3(joint.transform_point3(v.pos.into()))
                        .y,
                )
            })
            .fold(f32::MAX, f32::min);
        let lift = (0.008 - low).max(0.003 - roll_floor(&body, slim));
        held.w_axis.y += lift;
        for m in &mut body {
            m.w_axis.y += lift;
        }
        fx_held = held;
    } else {
        plant_palms(&mut body, p, slim);
    }
    Solved {
        body,
        held,
        fx_held,
        bones,
        slots,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        geo_mesh::bake_geo_model, infantry::anim::load_weapon_animation_set,
        vehicle::catalog::default_assets_root,
    };
    #[test]
    fn both_palms_land_flat_on_the_lip_while_the_body_rises() {
        let root = default_assets_root();
        let id = "ak12_2023";
        let raw =
            std::fs::read_to_string(root.join(format!("weapons/{id}/{id}.geo.json"))).unwrap();
        let mesh = bake_geo_model(&sector0_data::geo::parse_geo_json(&raw).unwrap(), 32.);
        let clips = load_weapon_animation_set(&root, id);
        for action in [
            BODY_ACTION_MANTLE_1B,
            sector0_protocol::messages::BODY_ACTION_VAULT_1B,
            BODY_ACTION_CLIMB_2B,
        ] {
            for (progress, height, distance) in
                [(0.22, 1.05, 0.62), (0.32, 0.57, 0.49), (0.41, 0.18, 0.38)]
            {
                let edge = Vec3::new(0., height, -distance);
                let p = Pose {
                    action,
                    progress,
                    ledge: Some(edge),
                    moving: 1.,
                    ..Default::default()
                };
                for slim in [false, true] {
                    for body in [
                        unarmed(p, slim),
                        solve(p, slim, &mesh, &clips, false, 1., 0.25).body,
                    ] {
                        for (idx, side) in [(7, 1.), (10, -1.)] {
                            let at = body[idx].w_axis.truncate();
                            assert!(
                                at.abs_diff_eq(edge + Vec3::X * (side * 0.28), 0.003),
                                "{action} {progress} {at:?}"
                            );
                            assert!(body[idx].y_axis.y > 0.999);
                            assert!(body[idx - 1].w_axis.truncate().distance(at) < 0.41);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn roll_keeps_the_held_mesh_with_the_chest_and_both_hands() {
        use crate::infantry::roll::Roll;
        let root = default_assets_root();
        let catalog = crate::infantry::catalog::ClientWeaponCatalog::load_from_assets(&root);
        for id in [
            "ak12_2023",
            "m4a1_block2",
            "svds",
            "awm_338",
            "glock17",
            "deagle_50",
        ] {
            let raw =
                std::fs::read_to_string(root.join(format!("weapons/{id}/{id}.geo.json"))).unwrap();
            let mesh = bake_geo_model(&sector0_data::geo::parse_geo_json(&raw).unwrap(), 32.);
            let clips = load_weapon_animation_set(&root, id);
            let rear = mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::max);
            let span = rear - mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::min);
            let scale = (catalog.render_specs[id].length_m / span.max(0.01)).clamp(0.65, 1.35);
            for (prone, side) in [(false, 0.), (false, 1.), (true, -1.), (true, 1.)] {
                for step in 1..20 {
                    let mut r = Roll::from_input(Vec3::NEG_Z, side, 0., prone);
                    r.elapsed = step as f32 * Roll::DURATION / 20.;
                    let p = Pose {
                        roll: Some(r),
                        prone: f32::from(prone),
                        ..Default::default()
                    };
                    let s = solve(p, step % 2 == 0, &mesh, &clips, false, scale, rear);
                    let mut center = Vec3::ZERO;
                    for (name, idx) in [("hand_left_ik", 10), ("hand_right_ik", 7)] {
                        let b = mesh.bone_by_name[name];
                        let at = s
                            .held
                            .transform_point3(s.bones[b].transform_point3(mesh.bones[b].pivot_m));
                        center += at * 0.5;
                        assert!(
                            at.distance(s.body[idx].w_axis.truncate()) < 0.20,
                            "{id} {step} {name}"
                        );
                    }
                    if (6..=13).contains(&step) {
                        let pos = s.body[3].inverse().transform_point3(center);
                        assert!(
                            pos.x.abs() < 0.12
                                && pos.y.abs() < 0.15
                                && (-0.32..-0.15).contains(&pos.z),
                            "{id} {step} {pos}"
                        );
                    }
                    let bottom = mesh
                        .vertices
                        .iter()
                        .map(|v| {
                            s.held
                                .transform_point3(
                                    s.bones[v.bone_idx as usize].transform_point3(v.pos.into()),
                                )
                                .y
                        })
                        .fold(f32::MAX, f32::min);
                    assert!(bottom >= -0.02, "{id} {prone} {step} {bottom}");
                    let floor = roll_floor(&s.body, step % 2 == 0);
                    assert!(
                        floor >= -0.001 && bottom.min(floor) < 0.01,
                        "{id} {prone} {step} support {floor} prop {bottom}"
                    );
                }
            }
        }
    }

    #[test]
    fn roll_turns_over_and_keeps_the_skin_above_the_floor() {
        use crate::infantry::roll::Roll;
        for prone in [false, true] {
            let mesh = super::super::avatar::skin_mesh(false);
            for step in 1..20 {
                let t = step as f32 / 20.;
                let mut roll = Roll::from_input(Vec3::NEG_Z, 0., 0., prone);
                roll.elapsed = t * Roll::DURATION;
                let p = Pose {
                    roll: Some(roll),
                    prone: f32::from(prone),
                    ..Default::default()
                };
                let body = unarmed(p, false);
                let floor = mesh
                    .vertices
                    .iter()
                    .map(|v| body[v.bone_idx as usize].transform_point3(v.pos.into()).y)
                    .fold(f32::MAX, f32::min);
                assert!(floor > -0.035 && floor < 0.045, "{t} {floor}");
                if step == 10 {
                    if prone {
                        assert!(body[3].x_axis.x < -0.95);
                    } else {
                        assert!(body[2].w_axis.y < body[4].w_axis.y);
                    }
                }
            }
        }
    }

    #[test]
    fn inspect_meshes_clear_the_observers_head_and_chest() {
        let root = default_assets_root();
        let catalog = crate::infantry::catalog::ClientWeaponCatalog::load_from_assets(&root);
        for id in ["m4a1_block2", "svds", "awm_338", "glock17", "deagle_50"] {
            let raw =
                std::fs::read_to_string(root.join(format!("weapons/{id}/{id}.geo.json"))).unwrap();
            let mesh = bake_geo_model(&sector0_data::geo::parse_geo_json(&raw).unwrap(), 32.);
            let clips = load_weapon_animation_set(&root, id);
            let rear = mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::max);
            let span = rear - mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::min);
            let scale = (catalog.render_specs[id].length_m / span.max(0.01)).clamp(0.65, 1.35);
            for pitch in [-1.25, -0.5, 0., 0.5, 1.25] {
                for step in 0..=16 {
                    for (prone, crouch) in [(0., 0.), (0., 1.), (0.5, 0.), (1., 0.)] {
                        let p = Pose {
                            pitch,
                            prone,
                            crouch,
                            action: BODY_ACTION_INSPECT,
                            progress: step as f32 / 16.,
                            ..Default::default()
                        };
                        let s = solve(p, false, &mesh, &clips, false, scale, rear);
                        assert_clear(id, p, &s, &mesh);
                    }
                }
            }
        }
    }

    fn assert_clear(id: &str, p: Pose, s: &Solved, mesh: &BakedGeoMesh) {
        let chest = s.body[3].inverse() * s.held;
        let skull = s.body[0].inverse() * s.held;
        for v in &mesh.vertices {
            let point = s.bones[v.bone_idx as usize].transform_point3(v.pos.into());
            let c = chest.transform_point3(point).abs();
            let h = (skull.transform_point3(point) + Vec3::Y * 0.25).abs();
            assert!(
                !c.cmplt(Vec3::new(0.25, 0.375, 0.125)).all(),
                "{id} chest {p:?} {c:?}"
            );
            assert!(h.max_element() >= 0.25, "{id} head {p:?} {h:?}");
        }
    }

    #[test]
    fn compact_props_stay_in_front_of_both_wrists() {
        let root = default_assets_root();
        for id in ["glock17", "deagle_50"] {
            let raw =
                std::fs::read_to_string(root.join(format!("weapons/{id}/{id}.geo.json"))).unwrap();
            let mesh = bake_geo_model(&sector0_data::geo::parse_geo_json(&raw).unwrap(), 32.);
            let clips = load_weapon_animation_set(&root, id);
            let rear = mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::max);
            for slim in [false, true] {
                for (prone, ads, action) in [
                    (0., 0., 0),
                    (0., 1., 0),
                    (1., 0., 0),
                    (0., 0., BODY_ACTION_RELOAD_TAC),
                ] {
                    let p = Pose {
                        prone,
                        ads,
                        action,
                        progress: 0.45,
                        ..Default::default()
                    };
                    let s = solve(p, slim, &mesh, &clips, false, 0.65, rear);
                    let neck = s.body[2].w_axis.truncate();
                    let hand = s.body[7].w_axis.truncate();
                    assert!(neck.z - hand.z > 0.38, "{id} {p:?} {hand:?}");
                    let tip = s.held.transform_point3(Vec3::NEG_Z * 0.21);
                    for wrist in [7, 10] {
                        assert!(s.body[wrist].w_axis.z > tip.z, "{id} {wrist} {p:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn unarmed_hands_counter_the_step_in_both_directions() {
        for dir in [-1., 1.] {
            let p = Pose {
                moving: 1.,
                phase: std::f32::consts::FRAC_PI_2,
                steps: [Vec3::Z * (0.25 * dir), Vec3::Z * (-0.25 * dir)],
                ..Default::default()
            };
            for slim in [false, true] {
                let pose = unarmed(p, slim);
                for (shoulder, hand, foot) in [(5, 7, 13), (8, 10, 16)] {
                    let sweep = pose[hand].w_axis.z - pose[shoulder].w_axis.z;
                    assert!(sweep * pose[foot].w_axis.z < -0.02);
                }
            }
        }
    }

    #[test]
    fn support_foot_is_flat_and_crawl_bends_alternate() {
        let standing = body_pose(Pose {
            moving: 1.,
            phase: 1.2,
            ..Default::default()
        });
        for i in [13, 16] {
            assert!(standing[i].y_axis.y > 0.999);
        }
        let crawl = |phase| {
            body_pose(Pose {
                prone: 1.,
                moving: 1.,
                phase,
                ..Default::default()
            })
        };
        let a = crawl(0.);
        let b = crawl(std::f32::consts::PI);
        assert!(a[12].w_axis.x.abs() > b[12].w_axis.x.abs() + 0.05);
        assert!(b[15].w_axis.x.abs() > a[15].w_axis.x.abs() + 0.05);
    }

    #[test]
    fn ak12_does_not_enter_chest_or_head_through_stance_changes() {
        let root = default_assets_root();
        let raw =
            std::fs::read_to_string(root.join("weapons/ak12_2023/ak12_2023.geo.json")).unwrap();
        let mesh = bake_geo_model(&sector0_data::geo::parse_geo_json(&raw).unwrap(), 32.);
        let clips = load_weapon_animation_set(&root, "ak12_2023");
        let span = mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::max)
            - mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::min);
        let rear = mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::max);
        let roll_axis = |progress| {
            let p = Pose {
                action: BODY_ACTION_RELOAD_DRY,
                progress,
                ..Default::default()
            };
            solve(p, false, &mesh, &clips, false, 0.945 / span, rear)
                .held
                .y_axis
                .truncate()
                .normalize()
        };
        assert!(
            roll_axis(0.23).distance(roll_axis(0.77)) > 0.3,
            "observers should see the two distinct poses of the empty reload"
        );
        for pitch in [-1.25, -0.6, 0., 0.6, 1.25] {
            for step in 0..=30 {
                let progress = step as f32 / 30.;
                for (ads, crouch, prone, sprint, action) in [
                    (0., 0., 0., 0., 0),
                    (1., 0., 0., 0., 0),
                    (0., 1., 0., 0., 0),
                    (0., 0., 0., 1., 0),
                    (1., 0., progress, 0., 0),
                    (0., 0., progress, 0., 0),
                    (0., 0., 0., 0., BODY_ACTION_RELOAD_TAC),
                    (0., 0., 1., 0., BODY_ACTION_RELOAD_TAC),
                    (0., 0., 0., 0., BODY_ACTION_RELOAD_DRY),
                    (0., 0., progress, 0., BODY_ACTION_RELOAD_DRY),
                    (0., 0., 1., 0., BODY_ACTION_RELOAD_DRY),
                    (0., 0., 0., 0., BODY_ACTION_INSPECT),
                    (0., 0., progress, 0., BODY_ACTION_INSPECT),
                    (0., 0., 1. - progress, 0., BODY_ACTION_INSPECT),
                    (0., 0., 1., 0., BODY_ACTION_INSPECT),
                ] {
                    let p = Pose {
                        pitch,
                        ads,
                        crouch,
                        prone,
                        sprint,
                        action,
                        progress,
                        ..Default::default()
                    };
                    let s = solve(
                        p,
                        false,
                        &mesh,
                        &clips,
                        false,
                        0.945 / span,
                        mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::max),
                    );
                    assert!(s.body.iter().all(|m| m.is_finite()));
                    if action == BODY_ACTION_INSPECT && pitch == 0. && prone == 0. && step == 9 {
                        let idle = solve(
                            Pose::default(),
                            false,
                            &mesh,
                            &clips,
                            false,
                            0.945 / span,
                            mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::max),
                        );
                        assert!(
                            s.held.z_axis.distance(idle.held.z_axis) > 0.08,
                            "inspect must be visible to observers"
                        );
                    }
                    assert_clear("ak12_2023", p, &s, &mesh);
                    for (name, idx) in [("hand_right_ik", 7), ("hand_left_ik", 10)] {
                        if idx == 10 && action != 0 {
                            continue;
                        }
                        let i = mesh.bone_by_name[name];
                        let at = s
                            .held
                            .transform_point3(s.bones[i].transform_point3(mesh.bones[i].pivot_m));
                        let palm = s.body[idx].inverse().transform_point3(at);
                        assert!(
                            palm.x.abs() < 0.13 && palm.z.abs() < 0.13 && palm.y.abs() < 0.16,
                            "{p:?} {name} {palm:?}"
                        );
                    }
                }
            }
        }
    }
}
