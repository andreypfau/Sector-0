use super::avatar::{Palette, frame, limb};
use super::peer::Pose;
use crate::geo_mesh::BakedGeoMesh;
use crate::infantry::anim::{
    ActiveWeaponClip, WeaponAnimPlayback, WeaponAnimSet, evaluate_weapon_bones,
};
use crate::render::viewmodel_pass::solve_two_bone_ik;
use glam::{EulerRot, Mat4, Quat, Vec3};
use sector0_medical::body_pose::{
    locomotion::{articulate, fit_core, roll_floor, roll_pose},
    plant_palms, supported_limb,
};
use sector0_protocol::messages::{
    BODY_ACTION_CLIMB_2B, BODY_ACTION_INSPECT, BODY_ACTION_MANTLE_1B, BODY_ACTION_MELEE_BASH,
    BODY_ACTION_MINE_BLOCK, BODY_ACTION_PUNCH_AIR_L, BODY_ACTION_PUNCH_AIR_R,
    BODY_ACTION_PUNCH_HIT, BODY_ACTION_RELOAD_CANCEL, BODY_ACTION_RELOAD_DRY,
    BODY_ACTION_RELOAD_EMPTY_START, BODY_ACTION_RELOAD_END, BODY_ACTION_RELOAD_LOOP,
    BODY_ACTION_RELOAD_START, BODY_ACTION_RELOAD_TAC, BODY_ACTION_VAULT_1B,
};

pub(super) fn base_motion(p: Pose, slim: bool) -> sector0_medical::body_pose::BaseMotion {
    let parkour_kind = match p.action {
        BODY_ACTION_MANTLE_1B => 1,
        BODY_ACTION_VAULT_1B => 2,
        BODY_ACTION_CLIMB_2B => 3,
        _ => 0,
    };
    sector0_medical::body_pose::BaseMotion {
        yaw: 0.,
        pitch: p.pitch,
        head_yaw_rel: p.head_yaw_rel,
        crouch: p.crouch,
        prone: p.prone,
        slim,
        wall: p.treatment_wall,
        space: p.space,
        sprint: p.sprint,
        ads: p.ads,
        moving: p.moving,
        phase: p.phase,
        steps: p.steps,
        climbing: parkour_kind != 0,
        parkour_kind,
        progress: p.progress,
        ledge: p.ledge,
        free_hand: p.free_hand,
        free_hand_force_raise: p.free_hand_force_raise,
        airborne: p.airborne,
        vy_mps: p.vy_mps,
        landing_01: p.landing_01,
        lean_lat: p.lean_lat,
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

pub(super) fn weapon_scale_3p(length_m: f32, span: f32) -> f32 {
    if !length_m.is_finite() || !span.is_finite() {
        return 1.0;
    }
    let mult = if length_m < 0.50 { 1.50 } else { 1.40 };
    (length_m * mult / span.max(0.01)).clamp(0.95, 1.60)
}

fn body_pose(p: Pose) -> Palette {
    base_motion(p, false).core()
}

pub(super) fn carrying_device(
    p: Pose,
    slim: bool,
    device: crate::tactical::presentation::Device,
) -> (Palette, Mat4) {
    let mut body = body_pose(p);
    let eye = body[1].w_axis.truncate() + Vec3::Y * 0.19;
    let motion = crate::tactical::presentation::HandMotion {
        walk_phase: p.phase,
        walk_strength: p.moving,
        sprint: p.sprint,
        ..Default::default()
    };
    let (base, right, left) = p.operator.pose(device, eye, false, p.device_time, motion);
    let pivot = body[2].w_axis.truncate();
    let q = Quat::from_mat4(&body[3]) * Quat::from_rotation_x(p.pitch.clamp(-0.5, 0.5) * 0.36);
    let tilt = Mat4::from_rotation_translation(q, pivot - q * pivot);
    let puma_u = if device == crate::tactical::presentation::Device::Puma
        && p.operator.puma_launch.is_finite()
        && p.operator.puma_launch > 0.0
    {
        p.operator.puma_launch.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut torso_rot = Quat::IDENTITY;
    let mut body_shift = Vec3::ZERO;
    let mut settle_w = 0.0_f32;
    let mut unarmed_rest: Option<[Vec3; 2]> = None;
    if puma_u > 0.0 {
        let launch = crate::tactical::presentation::sample_puma_launch(puma_u);
        let stance_scale = (1.0 - p.prone).clamp(0.0, 1.0);
        let pelvis_scale = stance_scale
            * (1.0 - 0.5 * p.crouch).clamp(0.0, 1.0)
            * (1.0 - p.airborne).clamp(0.0, 1.0);
        torso_rot = Quat::from_euler(
            EulerRot::YXZ,
            launch.torso_angles.x * stance_scale,
            launch.torso_angles.y * stance_scale,
            launch.torso_angles.z * stance_scale,
        );
        let hips_delta = Quat::from_rotation_y(launch.torso_angles.x * 0.40 * stance_scale);
        let head_delta = Quat::from_euler(
            EulerRot::YXZ,
            launch.head_angles.x * stance_scale,
            launch.head_angles.y * stance_scale,
            launch.head_angles.z * stance_scale,
        );
        body_shift = launch.pelvis_shift * pelvis_scale;
        let orig_pelvis = body[4].w_axis.truncate();
        let orig_neck = body[2].w_axis.truncate();
        let orig_spine = Quat::from_mat4(&body[2]);
        let orig_hips = Quat::from_mat4(&body[4]);
        let orig_head_rot = Quat::from_mat4(&body[1]);
        let head_mid_rel =
            (body[0].w_axis.truncate() + body[1].w_axis.truncate()) * 0.5 - orig_neck;
        let new_pelvis = orig_pelvis + body_shift;
        let new_spine = torso_rot * orig_spine;
        let new_hips = hips_delta * orig_hips;
        let new_neck = new_pelvis + new_spine * Vec3::Y * 0.75;
        let new_head_rot = head_delta * orig_head_rot;
        let new_head_mid = new_neck + head_mid_rel;
        body[0] = frame(new_head_mid + new_head_rot * Vec3::Y * 0.25, new_head_rot);
        body[1] = frame(new_head_mid - new_head_rot * Vec3::Y * 0.25, new_head_rot);
        body[2] = frame(new_neck, new_spine);
        body[3] = frame(
            new_pelvis.lerp(new_neck, 0.5),
            new_hips.slerp(new_spine, 0.72),
        );
        body[4] = frame(new_pelvis, new_hips);
        if pelvis_scale > 0.01
            && (body_shift.length_squared() > 1e-8 || launch.torso_angles.x.abs() > 1e-4)
        {
            for (side, start) in [(1.0_f32, 11usize), (-1.0_f32, 14usize)] {
                let foot = body[start + 2].w_axis.truncate();
                let ankle_rot = Quat::from_mat4(&body[start + 2]);
                let hip = new_pelvis + new_hips * Vec3::X * (0.125 * side);
                let pole = hip + new_hips * Vec3::NEG_Z;
                let leg = supported_limb(hip, foot, pole, 0.147);
                let [a, b, _] = limb(leg.root, leg.mid, leg.tip);
                let c = frame(leg.tip, ankle_rot);
                if let Some(slice) = body.get_mut(start..start + 3) {
                    slice.copy_from_slice(&[a, b, c]);
                }
            }
        }
        settle_w = ease((puma_u - 0.62) / 0.38);
        if settle_w > 0.0001 {
            let idle_body = unarmed(
                Pose {
                    free_hand: None,
                    roll: None,
                    ..p
                },
                slim,
            );
            unarmed_rest = Some([
                idle_body[7].w_axis.truncate(),
                idle_body[10].w_axis.truncate(),
            ]);
        }
    }
    let arm_pivot = body[2].w_axis.truncate();
    let peek = if p.lean_lat.is_finite() {
        p.lean_lat.clamp(-1.0, 1.0) * (1.0 - p.prone)
    } else {
        0.0
    };
    let two_handed =
        !device.is_one_handed() || (device.is_grenade() && p.operator.show_grenade_left_hand());
    let windup_env = if puma_u > 0.0 {
        pulse(puma_u, 0.0, 0.18, 0.36)
    } else {
        0.0
    };
    let throw_env = if puma_u > 0.0 {
        pulse(puma_u, 0.18, 0.42, 0.78)
    } else {
        0.0
    };
    for (side, wrist, index) in [(1., right, 5), (-1., left, 8)] {
        if side < 0. && !two_handed && p.operator.worn <= 0. {
            continue;
        }
        let side_vec = Vec3::X * side * if slim { 0.33 } else { 0.37 };
        let shoulder = arm_pivot
            + torso_rot
                * if peek != 0.0 {
                    Quat::from_rotation_z(-0.30 * peek) * side_vec
                } else {
                    side_vec
                };
        let mut tip = tilt.transform_point3(wrist) + body_shift * (1.0 - settle_w);
        if let Some([rest_r, rest_l]) = unarmed_rest {
            let rest = if side > 0.0 { rest_r } else { rest_l };
            tip = tip.lerp(rest, settle_w);
        }
        if side < 0. && p.operator.worn > 0. {
            let action = (p.operator.lowered * std::f32::consts::PI).sin().max(0.);
            let reach = (action * 1.6).min(1.);
            let temple =
                body[1].transform_point3(Vec3::new(-0.31, 0.36 - 0.09 * p.operator.lowered, -0.23));
            tip = tip.lerp(temple, reach * reach * (3. - 2. * reach));
        }
        let pole_offset = if puma_u > 0.0 && side > 0.0 {
            Vec3::new(
                side * 0.42 + 0.18 * throw_env,
                -0.75 + 0.10 * throw_env,
                0.05 + 0.22 * windup_env - 0.14 * throw_env,
            )
        } else {
            Vec3::new(side * 0.42, -0.75, 0.05)
        };
        let pole = shoulder + q * pole_offset;
        let arm = supported_limb(shoulder, tip, pole, 0.142);
        if let Some(dst) = body.get_mut(index..index + 3) {
            dst.copy_from_slice(&limb(shoulder, arm.mid, arm.tip));
        }
    }
    let turn = p.roll.map_or(Mat4::IDENTITY, |roll| {
        let turn = roll_pose(&mut body, roll.turn(), slim);
        let lift = 0.003 - roll_floor(&body, slim);
        for ring in &mut body {
            ring.w_axis.y += lift;
        }
        Mat4::from_translation(Vec3::Y * lift) * turn
    });
    let wall = fit_core(&mut body, base_motion(p, slim), p.roll.is_some());
    let hide_thrown = (device.is_grenade()
        && p.operator.grenade_throw > 0.12
        && p.operator.grenade_throw < 0.64)
        || (device == crate::tactical::presentation::Device::Puma
            && p.operator.puma_launch_hides_prop());
    let prop_scale = if hide_thrown {
        0.0
    } else {
        device.world_scale_fix()
    };
    let prop_shift = Mat4::from_translation(body_shift);
    (
        body,
        wall * turn * prop_shift * tilt * base * Mat4::from_scale(Vec3::splat(prop_scale)),
    )
}

pub(super) fn using_item(
    p: Pose,
    slim: bool,
    item: crate::infantry::item_use::Use,
) -> (Palette, Mat4) {
    item.kind.shared().solve(item.elapsed, base_motion(p, slim))
}

pub(super) fn unarmed(p: Pose, slim: bool) -> Palette {
    let mut body = articulate(
        base_motion(p, slim),
        p.roll.map(crate::infantry::roll::Roll::turn),
        p.palm_side,
    );
    // In unarmed 1P, dampen step-driven 3P left-arm swing so the off-hand stays
    // calmly at the side instead of punching in front of the camera, while smoothly
    // restoring full 3P arm motion on look-down or prone crawl.
    if p.free_hand.is_some()
        && p.roll.is_none()
        && p.ledge.is_none()
        && (p.steps[0].length_squared() > 1e-8 || p.steps[1].length_squared() > 1e-8)
    {
        let keep_3p = p.prone.clamp(0.0, 1.0).max(if p.free_hand_force_raise {
            0.0
        } else {
            ease((-p.pitch - 0.12) / 0.88)
        });
        if keep_3p < 0.999 {
            let calm = articulate(
                base_motion(
                    Pose {
                        steps: p.steps.map(|s| s * keep_3p),
                        ..p
                    },
                    slim,
                ),
                None,
                p.palm_side,
            );
            let shift = (body[2].w_axis - calm[2].w_axis).truncate();
            for idx in 8..11 {
                let mut m = calm[idx];
                m.w_axis += shift.extend(0.0);
                body[idx] = m;
            }
        }
    }
    if p.free_hand.is_none()
        && p.roll.is_none()
        && matches!(
            p.action,
            BODY_ACTION_PUNCH_AIR_R
                | BODY_ACTION_PUNCH_AIR_L
                | BODY_ACTION_PUNCH_HIT
                | BODY_ACTION_MINE_BLOCK
                | BODY_ACTION_MELEE_BASH
        )
    {
        let u = p.progress.clamp(0.0, 1.0);
        let strike = (u * std::f32::consts::PI).sin().powf(0.75);
        let left = p.action == BODY_ACTION_PUNCH_AIR_L;
        let side = if left { -1.0_f32 } else { 1.0_f32 };
        let idx = if left { 8 } else { 5 };
        let shoulder = body[idx].w_axis.truncate();
        let chest_q = Quat::from_mat4(&body[3]) * Quat::from_rotation_x(p.pitch.clamp(-0.8, 0.8));
        let reach = if p.action == BODY_ACTION_MINE_BLOCK {
            Vec3::new(side * 0.08 - side * 0.14 * strike, -0.22 + 0.12 * strike, -0.44 - 0.18 * strike)
        } else {
            Vec3::new(side * 0.06 - side * 0.18 * strike, -0.10 + 0.06 * strike, -0.48 - 0.24 * strike)
        };
        let tip = shoulder + chest_q * reach;
        let pole = shoulder + chest_q * Vec3::new(side * 0.36, -0.52, 0.16);
        let arm = supported_limb(shoulder, tip, pole, 0.142);
        if let Some(dst) = body.get_mut(idx..idx + 3) {
            dst.copy_from_slice(&limb(shoulder, arm.mid, arm.tip));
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
    let peek = if p.lean_lat.is_finite() {
        p.lean_lat.clamp(-1.0, 1.0) * (1.0 - prone)
    } else {
        0.0
    };
    let weapon_roll = if peek != 0.0 {
        -0.05 - 0.39 * cant - 0.12 * run + swing - 0.24 * peek
    } else {
        -0.05 - 0.39 * cant - 0.12 * run + swing
    };
    let rot = Quat::from_euler(
        EulerRot::YXZ,
        (0.40 - 0.33 * ads + swing + run * 0.23 + 0.09 * cant - 0.11 * prone)
            * (1. - 0.65 * ease(pitch / 0.85)),
        mix(
            (pitch * 0.82 - 0.026 * (1. - ads) * (1. - ready) - down + 0.102 * p.kick)
                .clamp(-0.94, 0.94),
            (pitch * 0.6 + 0.02 + 0.06 * p.kick).clamp(-0.06, 0.62),
            prone,
        ),
        weapon_roll,
    );
    // Socket seated back in the shoulder pocket, clearing both chest and cheek-welded
    // head across standing hipfire/ADS, crouch, prone, Q/E lean, and extreme pitches.
    let socket_offset = Vec3::new(
        mix(0.372, 0.398, prone)
            + 0.036 * ads
            + 0.068 * ease(pitch / 0.85)
            + 0.018 * ease(-pitch / 0.85)
            + 0.012 * p.kick,
        mix(
            -0.220 + 0.205 * ads - 0.065 * run - 0.044 * cant,
            0.063 + 0.047 * ads,
            prone,
        ) + 0.012 * bounce,
        -0.02 - 0.16 * prone + 0.022 * p.kick,
    );
    let socket = neck
        + if peek != 0.0 {
            Quat::from_rotation_z(-0.24 * peek) * socket_offset
        } else {
            socket_offset
        };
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
        BODY_ACTION_RELOAD_START => ActiveWeaponClip::ReloadStart,
        BODY_ACTION_RELOAD_EMPTY_START => ActiveWeaponClip::ReloadEmptyStart,
        BODY_ACTION_RELOAD_LOOP => ActiveWeaponClip::ReloadLoop,
        BODY_ACTION_RELOAD_END => ActiveWeaponClip::ReloadEnd,
        BODY_ACTION_RELOAD_CANCEL => ActiveWeaponClip::ReloadCancel,
        BODY_ACTION_INSPECT => ActiveWeaponClip::Inspect,
        _ if p.bolt_cycle_t > 0.001 && clips.clips.contains_key("bolt_cycle") => {
            ActiveWeaponClip::BoltCycle
        }
        _ => ActiveWeaponClip::Idle,
    };
    let inspect = clip == ActiveWeaponClip::Inspect;
    let bolt_cycle = clip == ActiveWeaponClip::BoltCycle;
    let reload = clip.is_reload();
    let t = if bolt_cycle {
        p.bolt_cycle_t
    } else if reload || inspect {
        p.progress
    } else {
        0.
    };
    let authored_reload = reload && clips.drives_left_wrist(clip);
    let cant = if inspect || authored_reload || bolt_cycle {
        0.
    } else if clip == ActiveWeaponClip::ReloadLoop {
        1.0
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
            bolt_kick_m: if bolt_cycle || clips.clips.contains_key("bolt_cycle") {
                0.0
            } else {
                p.kick * 0.035
            },
            reload_cycle_index: p.reload_cycle,
            loop_variation_amp: if clip == ActiveWeaponClip::ReloadLoop {
                0.14
            } else {
                0.0
            },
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
    let mag_slot = bone("slot_mag");
    let has_internal_art_mag = baked.bone_by_name.contains_key("s0_art_v3");
    let slots = [
        bone("slot_optic"),
        bone("slot_muzzle"),
        bone("slot_underbarrel"),
        bone("slot_tactical_side"),
        if has_internal_art_mag { None } else { mag_slot },
    ];
    let mut r = bone("hand_right_ik").map_or(Vec3::ZERO, |m| m.w_axis.truncate());
    if bolt_cycle && let Some(handle) = bone("charging_handle") {
        let knob = handle.transform_point3(Vec3::new(2.12 / 32.0, -0.36 / 32.0, 0.0));
        let reach = ease((t - 0.06) / 0.18) * ease((0.94 - t) / 0.18);
        let clear_x = (1.0 - reach) * reach * 4.0 * 0.045;
        r = r.lerp(knob + Vec3::new(0.014, -0.008, 0.010), reach) + Vec3::X * clear_x;
    }
    let mut l = bone("hand_left_ik").map_or(r, |m| m.w_axis.truncate());
    if reload && !authored_reload {
        l = crate::infantry::anim::fallback_wrist(l, mag_slot, bone("charging_handle"), clip, t);
    }
    // On short props both wrist targets used to collapse onto the shoulder.
    // Use the rest pose so moving tracks never push the whole item around.
    let reach_gap = baked
        .bone_by_name
        .get("hand_right_ik")
        .and_then(|i| baked.bones.get(*i))
        .map_or(0., |b| (0.28 - (rear - b.pivot_m.z) * scale).max(0.));
    let anchor = neck + Vec3::new(-0.30, 0.02, -1.85) * reach_gap;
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
    let peek = if p.lean_lat.is_finite() {
        p.lean_lat.clamp(-1.0, 1.0) * (1.0 - prone)
    } else {
        0.0
    };
    for (side, target, start) in [(1., right, 5), (-1., left, 8)] {
        let shoulder =
            neck + spine * Vec3::new(side * if slim { 0.324 } else { 0.352 }, -0.115, -0.03);
        let mut pole_offset = Vec3::new(side * (0.36 + 0.74 * prone), -1., 0.05);
        if side > 0. {
            pole_offset.x += side * 0.16 * p.ads;
            pole_offset.y += 0.28 * p.ads;
        }
        if peek != 0.0 {
            pole_offset = Quat::from_rotation_z(-0.24 * peek) * pole_offset;
        }
        let pole = shoulder + pole_offset;
        let mut clamped_target = target;
        if reload {
            if prone > 0.01 {
                clamped_target.y = clamped_target.y.max(0.08 * prone);
            }
            let to_target = clamped_target - shoulder;
            let reach_dist = to_target.length();
            if reach_dist > 0.695 {
                clamped_target = shoulder + to_target * (0.695 / reach_dist);
            }
        }
        let mut elbow = solve_two_bone_ik(shoulder, clamped_target, pole, 0.35, 0.35);
        let pull = p.prone * p.moving * side * (p.phase + 0.45).cos();
        elbow.z += 0.086 * pull;
        elbow.x += 0.040 * side * pull;
        elbow.y = elbow.y.max(0.14 + 0.05 * pull.max(0.));
        let wrist_end = if reload {
            let forearm = clamped_target - elbow;
            let forearm_len = forearm.length();
            if forearm_len > 0.375 {
                elbow + forearm * (0.375 / forearm_len)
            } else {
                clamped_target
            }
        } else {
            clamped_target
        };
        let root = shoulder + (shoulder - elbow).normalize_or_zero() * 0.10;
        let tip = wrist_end
            + (wrist_end - elbow).normalize_or_zero() * if side < 0. { 0.032 } else { 0.055 };
        if let Some(slice) = body.get_mut(start..start + 3) {
            slice.copy_from_slice(&limb(root, elbow, tip));
        }
    }
    let mut fx_held = fx_held;
    if let Some(roll) = p.roll {
        // Preserve pre-roll rifle grip before roll_pose fits unarmed brace segments.
        let armed_arms = [body[5], body[6], body[7], body[8], body[9], body[10]];
        let turn = roll_pose(&mut body, roll.turn(), slim);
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
        for (arm_i, (start, side, grip)) in [(5, 1., r), (8, -1., l)].into_iter().enumerate() {
            let arm = &mut body[start..start + 3];
            let root = arm[0].w_axis.truncate();
            let tip = held.transform_point3(grip)
                + chest.transform_vector3(Vec3::new(side * 0.024, -0.052, -0.073));
            let pole = root + chest.transform_vector3(Vec3::new(side * 0.54, -0.76, -0.28));
            let elbow = solve_two_bone_ik(root, tip, pole, 0.375, 0.375);
            let posed = limb(root, elbow, tip);
            let blend = ease(t / 0.12) * ease((1. - t) / 0.12);
            for (j, (bone, next)) in arm.iter_mut().zip(posed).enumerate() {
                let base = turn * armed_arms[arm_i * 3 + j];
                *bone = frame(
                    base.w_axis.truncate().lerp(next.w_axis.truncate(), blend),
                    Quat::from_mat4(&base).slerp(Quat::from_mat4(&next), blend),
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
        plant_palms(&mut body, base_motion(p, slim), p.palm_side);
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
    fn supported_palms_and_carrying_a_ration_never_stretch_a_forearm() {
        let mut item =
            crate::infantry::item_use::Use::new(crate::infantry::item_use::Kind::Meal, 0);
        for slim in [false, true] {
            for i in 0..=45 {
                let t = i as f32 / 45.;
                let edge = Vec3::new(0.5, 1.94 - t * 1.80, -0.81);
                let body = unarmed(
                    Pose {
                        ledge: Some(edge),
                        action: BODY_ACTION_CLIMB_2B,
                        progress: t,
                        ..Default::default()
                    },
                    slim,
                );
                item.elapsed = t * item.kind.duration();
                let (meal, _) = using_item(Pose::default(), slim, item);
                for (idx, actor) in [body, meal].iter().enumerate() {
                    for &[a, b] in &[[5, 6], [6, 7], [8, 9], [9, 10]] {
                        let span = actor[a].w_axis.distance(actor[b].w_axis);
                        assert!((span - 0.375).abs() < 0.0003, "{i} {idx} {a}: {span}");
                    }
                }
            }
        }
    }

    #[test]
    fn turning_over_and_drinking_next_to_a_wall_keep_the_head_clear() {
        use crate::infantry::{
            item_use::{Kind, Use},
            roll::Roll,
        };
        let base = Pose {
            space: sector0_medical::body_pose::BodySpace::sample(
                glam::DVec3::new(0.50, 0., 0.31),
                0.,
                |_, _, z| z < 0,
            ),
            ..Default::default()
        };
        for prone in [true, false] {
            for i in 0..=40 {
                let t = i as f32 / 40.;
                let mut r = Roll::from_input(Vec3::NEG_Z, 0., 0., prone);
                r.elapsed = t * Roll::DURATION;
                let p = Pose {
                    prone: f32::from(prone),
                    ..base
                };
                let mut item = Use::new(Kind::Water, 0);
                item.elapsed = t * item.kind.duration();
                for actor in [
                    unarmed(Pose { roll: Some(r), ..p }, false),
                    using_item(p, false, item).0,
                ] {
                    for m in actor.iter().take(2) {
                        let near = m.w_axis.z - 0.25 * (m.x_axis.z.abs() + m.z_axis.z.abs());
                        assert!(near >= -0.305, "{prone} {i} {near}");
                    }
                }
            }
        }
    }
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
                                at.abs_diff_eq(edge + Vec3::new(side * 0.28, 0.115, 0.), 0.003),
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
            let scale = weapon_scale_3p(catalog.render_specs[id].length_m, span);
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
            let scale = weapon_scale_3p(catalog.render_specs[id].length_m, span);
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
        let catalog = crate::infantry::catalog::ClientWeaponCatalog::load_from_assets(&root);
        for id in ["glock17", "deagle_50"] {
            let raw =
                std::fs::read_to_string(root.join(format!("weapons/{id}/{id}.geo.json"))).unwrap();
            let mesh = bake_geo_model(&sector0_data::geo::parse_geo_json(&raw).unwrap(), 32.);
            let clips = load_weapon_animation_set(&root, id);
            let rear = mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::max);
            let span = rear - mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::min);
            let scale = weapon_scale_3p(catalog.render_specs[id].length_m, span);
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
                    let s = solve(p, slim, &mesh, &clips, false, scale, rear);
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
        let scale = weapon_scale_3p(0.945, span);
        let roll_axis = |progress| {
            let p = Pose {
                action: BODY_ACTION_RELOAD_DRY,
                progress,
                ..Default::default()
            };
            solve(p, false, &mesh, &clips, false, scale, rear)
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
                    let s = solve(p, false, &mesh, &clips, false, scale, rear);
                    assert!(s.body.iter().all(|m| m.is_finite()));
                    if action == BODY_ACTION_INSPECT && pitch == 0. && prone == 0. && step == 9 {
                        let idle = solve(Pose::default(), false, &mesh, &clips, false, scale, rear);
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

    #[test]
    fn authored_rifle_reloads_keep_3p_arms_unbounded_free_and_clear_in_standing_prone_and_motion() {
        let root = crate::vehicle::catalog::default_assets_root();
        let catalog = crate::infantry::catalog::ClientWeaponCatalog::load_from_assets(&root);
        for id in ["ak12_2023", "m4a1_block2", "svds", "awm_338"] {
            let raw =
                std::fs::read_to_string(root.join(format!("weapons/{id}/{id}.geo.json"))).unwrap();
            let mesh = bake_geo_model(&sector0_data::geo::parse_geo_json(&raw).unwrap(), 32.);
            let clips = load_weapon_animation_set(&root, id);
            let rear = mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::max);
            let span = rear - mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::min);
            let scale = weapon_scale_3p(catalog.render_specs[id].length_m, span);
            for action in [BODY_ACTION_RELOAD_TAC, BODY_ACTION_RELOAD_DRY] {
                for (prone, moving) in [(0., 0.), (0., 1.), (1., 0.), (1., 1.)] {
                    let mut prev_l: Option<Vec3> = None;
                    let mut prev_r: Option<Vec3> = None;
                    for step in 0..=48 {
                        let progress = step as f32 / 48.0;
                        let p = Pose {
                            prone,
                            moving,
                            phase: progress * std::f32::consts::TAU,
                            action,
                            progress,
                            ..Default::default()
                        };
                        let s = solve(p, false, &mesh, &clips, false, scale, rear);
                        assert!(s.body.iter().all(|m| m.is_finite()), "{id} {action} {step}");
                        assert!(s.held.is_finite(), "{id} {action} {step}");
                        assert_clear(id, p, &s, &mesh);
                        // Forearm segments must not over-stretch or teleport between frames.
                        for (sh_idx, el_idx, wr_idx, prev) in
                            [(5, 6, 7, &mut prev_r), (8, 9, 10, &mut prev_l)]
                        {
                            let sh = s.body[sh_idx].w_axis.truncate();
                            let el = s.body[el_idx].w_axis.truncate();
                            let wr = s.body[wr_idx].w_axis.truncate();
                            assert!(
                                sh.distance(el) < 0.56 && el.distance(wr) < 0.44,
                                "{id} {action} stretch sh-el={} el-wr={}",
                                sh.distance(el),
                                el.distance(wr)
                            );
                            if let Some(last) = *prev {
                                assert!(
                                    wr.distance(last) < 0.22,
                                    "{id} {action} step={step} wrist jump={}",
                                    wr.distance(last)
                                );
                            }
                            *prev = Some(wr);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn puma_hand_launch_3p_body_is_smooth_hides_prop_at_release_and_returns_to_idle() {
        use crate::tactical::presentation::{Device, PUMA_LAUNCH_RELEASE_U};
        for slim in [false, true] {
            let mut idle_pose = Pose::default();
            idle_pose.operator.held = Some(Device::Puma);
            idle_pose.operator.raise = 1.0;
            let (idle_body, idle_prop) = carrying_device(idle_pose, slim, Device::Puma);
            let unarmed_idle = unarmed(Pose::default(), slim);
            assert!(idle_prop.x_axis.truncate().length() > 0.1);

            let steps = 60usize;
            let mut prev = idle_body;
            for step in 1..=steps {
                let u = step as f32 / steps as f32;
                let mut p = idle_pose;
                p.operator.puma_launch = u;
                let (body, prop) = carrying_device(p, slim, Device::Puma);
                assert!(prop.is_finite(), "slim={slim} u={u} non-finite prop");
                let prop_scale = prop.x_axis.truncate().length();
                if u < PUMA_LAUNCH_RELEASE_U {
                    assert!(
                        prop_scale > 0.1,
                        "Puma must stay visible before release at u={u:.3}"
                    );
                } else {
                    assert!(
                        prop_scale < 1e-5,
                        "Puma must hide at/after release u={u:.3}, got scale={prop_scale}"
                    );
                }
                for (j, (cur, last)) in body.iter().zip(prev.iter()).enumerate() {
                    assert!(
                        cur.is_finite() && (cur.determinant() - 1.0).abs() < 1e-4,
                        "slim={slim} u={u} bone {j} invalid"
                    );
                    let dp = cur.w_axis.truncate().distance(last.w_axis.truncate());
                    let dq = Quat::from_mat4(cur).angle_between(Quat::from_mat4(last));
                    assert!(
                        dp < 0.12 && dq < 0.25,
                        "slim={slim} u={u:.3} bone {j} snapped dp={dp:.4} dq={dq:.4}"
                    );
                }
                for &[a, b] in &[
                    [5, 6],
                    [6, 7],
                    [8, 9],
                    [9, 10],
                    [11, 12],
                    [12, 13],
                    [14, 15],
                    [15, 16],
                ] {
                    let span = body[a]
                        .w_axis
                        .truncate()
                        .distance(body[b].w_axis.truncate());
                    assert!(
                        (span - 0.375).abs() < 0.001,
                        "slim={slim} u={u:.3} segment {a}-{b} stretched to {span:.4}"
                    );
                }
                // Torso coils right at windup (u ~= 0.183) and drives left during follow-through (u = 0.50).
                if step == 11 {
                    assert!(
                        body[2].x_axis.z > 0.15,
                        "expected right windup torso twist at u={u:.3}, x_axis.z={}",
                        body[2].x_axis.z
                    );
                } else if step == 30 {
                    assert!(
                        body[2].x_axis.z < -0.15,
                        "expected left follow-through torso twist at u={u:.3}, x_axis.z={}",
                        body[2].x_axis.z
                    );
                }
                prev = body;
            }
            // At u = 1.0, core skeleton & both wrists settle cleanly onto unarmed idle (zero snap).
            for j in [0, 1, 2, 3, 4, 11, 12, 13, 14, 15, 16] {
                let d = prev[j]
                    .w_axis
                    .truncate()
                    .distance(unarmed_idle[j].w_axis.truncate());
                assert!(
                    d < 0.002,
                    "slim={slim} bone {j} did not return to idle (dist={d:.4})"
                );
            }
            for wrist in [7, 10] {
                let d = prev[wrist]
                    .w_axis
                    .truncate()
                    .distance(unarmed_idle[wrist].w_axis.truncate());
                assert!(
                    d < 0.01,
                    "slim={slim} wrist {wrist} did not settle to unarmed idle (dist={d:.4})"
                );
            }
        }
    }

    #[test]
    fn weapon_scale_3p_uses_short_and_long_multipliers_and_clamps_bounds() {
        assert!((weapon_scale_3p(0.24, 0.34) - (0.24 * 1.50 / 0.34)).abs() < 1e-5);
        assert!((weapon_scale_3p(0.95, 1.12) - (0.95 * 1.40 / 1.12)).abs() < 1e-5);
        assert!((weapon_scale_3p(0.90, 0.90) - 1.40).abs() < 1e-5);
        assert_eq!(weapon_scale_3p(0.10, 2.00), 0.95);
        assert_eq!(weapon_scale_3p(2.00, 0.50), 1.60);
        assert_eq!(weapon_scale_3p(0.50, 0.0), 1.60);
        assert_eq!(weapon_scale_3p(f32::NAN, 1.0), 1.0);
    }

    #[test]
    fn all_15_weapons_clear_body_and_seat_support_hand_in_hipfire_ads_stances_and_lean() {
        const ALL_WEAPONS: [&str; 15] = [
            "ak12_2023",
            "awm_338",
            "deagle_50",
            "glock17",
            "m4a1_block2",
            "s0_cinder",
            "s0_dune",
            "s0_ember",
            "s0_nocturne",
            "s0_ochre",
            "s0_rift",
            "s0_slate",
            "s0_storm",
            "s0_taiga",
            "svds",
        ];
        let root = default_assets_root();
        let catalog = crate::infantry::catalog::ClientWeaponCatalog::load_from_assets(&root);
        for id in ALL_WEAPONS {
            let raw =
                std::fs::read_to_string(root.join(format!("weapons/{id}/{id}.geo.json"))).unwrap();
            let mesh = bake_geo_model(&sector0_data::geo::parse_geo_json(&raw).unwrap(), 32.);
            let clips = load_weapon_animation_set(&root, id);
            let rear = mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::max);
            let span = rear - mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::min);
            let scale = weapon_scale_3p(catalog.render_specs[id].length_m, span);
            let l_idx = mesh.bone_by_name["hand_left_ik"];

            for (ads, crouch, prone, lean_lat) in [
                (0., 0., 0., 0.),
                (1., 0., 0., 0.),
                (0., 1., 0., 0.),
                (1., 1., 0., 0.),
                (0., 0., 1., 0.),
                (1., 0., 1., 0.),
                (0., 0., 0., -1.),
                (0., 0., 0., 1.),
                (1., 0., 0., -1.),
                (1., 0., 0., 1.),
                (1., 1., 0., -1.),
                (1., 1., 0., 1.),
            ] {
                let p = Pose {
                    ads,
                    crouch,
                    prone,
                    lean_lat,
                    ..Default::default()
                };
                let s = solve(p, false, &mesh, &clips, false, scale, rear);
                assert!(s.body.iter().all(|m| m.is_finite()) && s.held.is_finite());
                assert_clear(id, p, &s, &mesh);

                // Support hand must stay seated on the handguard target (< 1.5 cm).
                let l_at = s
                    .held
                    .transform_point3(s.bones[l_idx].transform_point3(mesh.bones[l_idx].pivot_m));
                let (_, rot, _) = s.held.to_scale_rotation_translation();
                let l_target = l_at + rot * Vec3::new(-0.046, -0.113, 0.0);
                let wrist_dir = (s.body[10].w_axis.truncate() - s.body[9].w_axis.truncate())
                    .normalize_or_zero();
                let hand_anchor = s.body[10].w_axis.truncate() - wrist_dir * 0.032;
                let hand_dist = hand_anchor.distance(l_target);
                assert!(
                    hand_dist < 0.015,
                    "{id} floating support hand dist={hand_dist:.4} for {p:?}"
                );
                let palm = s.body[10].inverse().transform_point3(l_at);
                assert!(
                    palm.x.abs() < 0.13 && palm.z.abs() < 0.13 && palm.y.abs() < 0.16,
                    "{id} support palm offset {palm:?} for {p:?}"
                );
            }

            // ADS lifts gun noticeably above hipfire even when `ready == 1.0`, aligns barrel
            // yaw to ~4 degrees, and flares + lifts the right firing elbow.
            let hip = solve(
                Pose {
                    ready: 1.0,
                    ..Default::default()
                },
                false,
                &mesh,
                &clips,
                false,
                scale,
                rear,
            );
            let ads = solve(
                Pose {
                    ads: 1.0,
                    ready: 1.0,
                    ..Default::default()
                },
                false,
                &mesh,
                &clips,
                false,
                scale,
                rear,
            );
            let lift_y = ads.held.w_axis.y - hip.held.w_axis.y;
            assert!(
                lift_y > 0.15,
                "{id} expected significant ADS Y lift (>0.15 m), got {lift_y:.4}"
            );
            let (_, ads_rot, _) = ads.held.to_scale_rotation_translation();
            let fwd = ads_rot * Vec3::NEG_Z;
            let ads_yaw_deg = (-fwd.x).atan2(-fwd.z).to_degrees();
            assert!(
                (ads_yaw_deg - 4.0).abs() < 1.5,
                "{id} expected ADS barrel yaw ~4 deg, got {ads_yaw_deg:.2}"
            );
            assert!(
                ads.body[6].w_axis.x > hip.body[6].w_axis.x + 0.05
                    && ads.body[6].w_axis.y > hip.body[6].w_axis.y + 0.05,
                "{id} expected right firing elbow to flare/lift in ADS: hip={:?} ads={:?}",
                hip.body[6].w_axis.truncate(),
                ads.body[6].w_axis.truncate()
            );

            // Q/E lean shifts upper body & rotates elbow poles smoothly with zero joint snaps.
            let mut prev: Option<Palette> = None;
            for step in 0..=20 {
                let lean_lat = -1.0 + 2.0 * (step as f32 / 20.0);
                let cur = solve(
                    Pose {
                        ads: 1.0,
                        lean_lat,
                        ..Default::default()
                    },
                    false,
                    &mesh,
                    &clips,
                    false,
                    scale,
                    rear,
                )
                .body;
                if let Some(last) = prev {
                    for (j, (a, b)) in cur.iter().zip(last.iter()).enumerate() {
                        let dp = a.w_axis.truncate().distance(b.w_axis.truncate());
                        assert!(
                            dp < 0.08,
                            "{id} lean_lat={lean_lat:.2} bone {j} snapped dp={dp:.4}"
                        );
                    }
                }
                prev = Some(cur);
            }
            let lean_l = solve(
                Pose {
                    ads: 1.0,
                    lean_lat: -1.0,
                    ..Default::default()
                },
                false,
                &mesh,
                &clips,
                false,
                scale,
                rear,
            )
            .body;
            let lean_r = solve(
                Pose {
                    ads: 1.0,
                    lean_lat: 1.0,
                    ..Default::default()
                },
                false,
                &mesh,
                &clips,
                false,
                scale,
                rear,
            )
            .body;
            assert!(
                lean_r[2].w_axis.x > lean_l[2].w_axis.x + 0.40,
                "{id} expected clear lateral torso lean shift"
            );
            assert!(
                lean_r[6].w_axis.y < lean_l[6].w_axis.y - 0.10,
                "{id} expected elbow poles to tilt with Q/E lean"
            );
        }
    }

    #[test]
    fn unarmed_first_person_dampens_left_arm_swing_while_preserving_legs_and_look_down() {
        let base = Pose {
            moving: 1.0,
            sprint: 1.0,
            phase: std::f32::consts::FRAC_PI_2,
            steps: [Vec3::new(0.0, 0.0, -0.40), Vec3::new(0.0, 0.0, 0.39)],
            ..Default::default()
        };
        let third = unarmed(base, false);
        let first = unarmed(
            Pose {
                free_hand: Some(Vec3::new(0.32, 1.38, -0.88)),
                ..base
            },
            false,
        );
        // Left wrist in 1P stays pulled back compared to full 3P sprint forward punch.
        assert!(
            first[10].w_axis.z > third[10].w_axis.z + 0.18,
            "expected damped 1P left arm (1P z={} vs 3P z={})",
            first[10].w_axis.z,
            third[10].w_axis.z
        );
        // Legs remain identical to full striding 3P, and left arm segments keep exact 0.375 m.
        assert_eq!(&first[11..], &third[11..]);
        for &[a, b] in &[[8, 9], [9, 10]] {
            let span = first[a].w_axis.truncate().distance(first[b].w_axis.truncate());
            assert!((span - 0.375).abs() < 0.001, "left arm segment {a}-{b} stretched: {span}");
        }
        assert!(
            first[8].w_axis.truncate().distance(first[2].w_axis.truncate()) < 0.39,
            "left shoulder must remain welded to neck"
        );
        // Looking straight down smoothly restores the unified 3P body.
        let down = Pose {
            pitch: -1.35,
            ..base
        };
        assert_eq!(
            unarmed(
                Pose {
                    free_hand: Some(Vec3::new(0.32, 1.38, -0.88)),
                    ..down
                },
                false
            ),
            unarmed(down, false)
        );
    }
}
