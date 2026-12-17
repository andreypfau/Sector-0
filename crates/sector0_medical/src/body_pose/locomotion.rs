//! Shared articulation for the player's movement. Feet remain in the
//! independent movement envelope. Contacts are in avatar coordinates.
use super::{BaseMotion, Frames, ease, frame, limb, plant_palms, supported_limb};
use glam::{Mat4, Quat, Vec3};

/// A ground roll uses the full standing action. The prone turn keeps
/// its shorter sideways impulse. The caller still resolves collisions.
pub fn roll_speed(elapsed: f32, prone: bool) -> Option<f32> {
    let duration = if prone { 0.34 } else { 0.55 };
    let t = elapsed / duration;
    if !(0. ..1.).contains(&t) {
        return None;
    }
    let peak = if prone { 4.5 } else { 5.4 };
    Some(peak * (0.35 + 0.65 * (std::f32::consts::PI * t).sin()))
}

fn roll_turn_phase(progress: f32, prone: bool) -> f32 {
    // On foot the shoulder drops before the body turns and a foot finds
    // the ground before the final rise. Keep prone lateral rolls broad.
    let u = if prone {
        progress
    } else {
        (progress - 0.05) / 0.90
    };
    if prone {
        ease(u)
    } else {
        // Let the shoulder enter the turn before the hips, then spread
        // the rotation over the full interval instead of snapping at 50%.
        let ramp = 0.17;
        let x = if u.is_finite() { u.clamp(0., 1.) } else { 0. };
        let v = x.min(1. - x);
        let d = if v < ramp {
            v * v / (2. * ramp)
        } else {
            v - ramp * 0.5
        };
        let turn = d / (1. - ramp);
        if x < 0.5 { turn } else { 1. - turn }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Turn {
    pub progress: f32,
    pub prone: bool,
    pub rotation: Quat,
}
impl Turn {
    pub fn from_local(progress: f32, prone: bool, side: f32, forward: f32) -> Self {
        let phase = roll_turn_phase(progress, prone);
        let angle = std::f32::consts::TAU * phase;
        let rotation = if prone || side.abs() > forward.abs() * 1.25 {
            Quat::from_rotation_z(-side.signum() * angle)
        } else {
            Quat::from_rotation_x(-forward.signum() * angle)
        };
        Self {
            progress,
            prone,
            rotation,
        }
    }
}

// Tuck first, rotate the compact silhouette and then extend into the
// original stance. A prone player rolls about the long axis of the body.
pub fn roll_pose(body: &mut Frames, r: Turn, slim: bool) -> Mat4 {
    let t = r.progress.clamp(0., 1.);
    let tuck = ease(t / 0.29) * ease((1. - t) / 0.35);
    let shoulder = if r.prone {
        0.
    } else {
        ease(t / 0.18) * ease((0.71 - t) / 0.27)
    };
    let recover = if r.prone { 0. } else { ease((t - 0.42) / 0.28) };
    let mut curled = *body;
    let pelvis = if r.prone {
        Vec3::new(0., 0.24, 0.31)
    } else {
        Vec3::new(0.028 * shoulder, 0.52, 0.24 - 0.105 * recover)
    };
    // The shoulder, rather than the crown, leads the diagonal arc.
    let shoulder_roll = if r.prone {
        0.
    } else {
        0.56 * ease((t - 0.18) / 0.17) * ease((0.635 - t) / 0.20)
    };
    let spine = Quat::from_rotation_z(0.075 * shoulder + shoulder_roll)
        * Quat::from_rotation_x(if r.prone {
            -1.53
        } else {
            -0.84 + 0.08 * recover
        });
    let neck = pelvis + spine * Vec3::Y * 0.75;
    let nod = Quat::from_rotation_z(-0.25 * shoulder_roll)
        * Quat::from_rotation_x(if r.prone {
            -1.18
        } else {
            -1.42 + 0.12 * recover
        });
    let head =
        neck + nod * Vec3::Y * (0.22 - 0.12 * shoulder_roll) + Vec3::X * 0.21 * shoulder_roll;
    curled[0] = frame(head + nod * Vec3::Y * 0.25, nod);
    curled[1] = frame(head - nod * Vec3::Y * 0.25, nod);
    curled[2] = frame(neck, spine);
    curled[3] = frame(neck.lerp(pelvis, 0.5), spine);
    curled[4] = frame(pelvis, spine);
    for (s, a, l) in [(1., 5, 11), (-1., 8, 14)] {
        let root = neck + spine * Vec3::X * s * if slim { 0.326 } else { 0.355 };
        let reach = (1. - recover) * shoulder * s;
        let brace = if r.prone {
            0.
        } else {
            ease(t / 0.18) * ease((0.47 - t) / 0.19)
        };
        let elbow = root + Vec3::new(0.028 * s, -0.305, 0.19 + 0.04 * reach - 0.32 * brace);
        let palm = elbow
            + Vec3::new(
                -0.219 * s + 0.12 * s * brace,
                0.015 + 0.095 * reach - 0.14 * brace,
                -0.293,
            );
        curled[a..a + 3].copy_from_slice(&limb(root, elbow, palm));
        let hip = pelvis + Vec3::X * (0.133 * s);
        let knee = hip
            + if r.prone {
                Vec3::new(0.02 * s, -0.06, 0.366)
            } else {
                Vec3::new(0.043 * s, -0.19, -0.316)
            };
        let foot = knee
            + if r.prone {
                Vec3::new(0., 0.122, 0.345)
            } else {
                Vec3::new(0., -0.30, 0.175 - 0.22 * recover * s)
            };
        curled[l..l + 3].copy_from_slice(&limb(hip, knee, foot));
    }
    for (orig, goal) in body.iter_mut().zip(curled) {
        let at = orig.w_axis.truncate().lerp(goal.w_axis.truncate(), tuck);
        let q = Quat::from_mat4(orig).slerp(Quat::from_mat4(&goal), tuck);
        *orig = frame(at, q);
    }
    // Fit before turning. Recomputing a limb relative to world Y at the
    // upside-down frame can twist a sleeve by almost a half-turn.
    fit_segments(body);
    let center = Vec3::Y * if r.prone { 0.24 } else { 0.68 };
    let turn = frame(center - r.rotation * center, r.rotation);
    for m in body {
        *m = turn * *m;
    }
    turn
}

pub fn roll_floor(body: &Frames, slim: bool) -> f32 {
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

/// Keep both long bones at their rig lengths even halfway through the tuck.
fn fit_segments(body: &mut Frames) {
    for idx in [5, 8, 11, 14] {
        let Some([a, b, c]) = body.get_mut(idx..idx + 3) else {
            continue;
        };
        let root = a.w_axis.truncate();
        let mid = b.w_axis.truncate();
        let target = c.w_axis.truncate();
        let fit = supported_limb(root, target, mid, -8.);
        let [upper, lower, _] = limb(root, fit.mid, fit.tip);
        *a = upper;
        *b = lower;
        c.w_axis = fit.tip.extend(1.);
    }
}
/// Translate anything carried with the torso by exactly its wall correction.
pub fn fit_core(body: &mut Frames, base: BaseMotion, rolling: bool) -> Mat4 {
    let [_, _, before, ..] = *body;
    base.space
        .constrain(body, if rolling { 1. } else { base.prone });
    let [_, _, after, ..] = *body;
    Mat4::from_translation((after.w_axis - before.w_axis).truncate())
}

pub fn articulate(base: BaseMotion, turn: Option<Turn>, palm_side: Option<Vec3>) -> Frames {
    let mut body = BaseMotion {
        yaw: 0.,
        space: Default::default(),
        ..base
    }
    .solve(None);
    if let Some(r) = turn {
        roll_pose(&mut body, r, base.slim);
        let lift = 0.003 - roll_floor(&body, base.slim);
        for b in &mut body {
            b.w_axis.y += lift;
        }
        fit_core(&mut body, base, true);
    } else {
        fit_core(&mut body, base, false);
        plant_palms(&mut body, base, palm_side);
    }
    if base.yaw != 0. {
        let yaw = Mat4::from_rotation_y(base.yaw);
        for m in &mut body {
            *m = yaw * *m;
        }
    }
    body
}

/// True 360-degree first-person roll view locked to `Turn::from_local`'s phase curve.
/// Returns `(pitch, bank, eye_dip)` in radians and avatar-space meters, applied as
/// `Quat::from_rotation_x(pitch) * Quat::from_rotation_z(bank)` in `+Y up, -Z forward, +X right`.
pub fn roll_view_directed(
    t: f32,
    prone: bool,
    crouching: bool,
    lateral: bool,
    forward_sign: f32,
    side_sign: f32,
) -> (f32, f32, f32) {
    use std::f32::consts::{PI, TAU};
    let t = if t.is_finite() { t.clamp(0., 1.) } else { 0. };
    let phase = roll_turn_phase(t, prone);
    let dive = ease(t / 0.38) * ease((1. - t) / 0.54);
    let forward_dir = if forward_sign.is_finite() && forward_sign < -0.01 {
        -1.0
    } else {
        1.0
    };
    let side_dir = if side_sign.is_finite() && side_sign < -0.01 {
        -1.0
    } else {
        1.0
    };
    if prone || lateral {
        let pitch_tuck = if prone { -0.08 * dive } else { -0.14 * dive };
        let bank = -side_dir * TAU * phase;
        let dip = if prone { 0.09 } else { -0.45 } * dive;
        return (pitch_tuck, bank, dip);
    }
    let pitch = -forward_dir * TAU * phase;
    let bank = side_dir * 0.28 * (PI * phase).sin();
    let dip = if crouching { -0.58 } else { -0.95 } * dive;
    (pitch, bank, dip)
}

/// First-person roll view wrapper preserving the legacy 5-argument signature.
/// Returns pitch, roll (radians) and eye-height offset in avatar coordinates.
pub fn roll_view(
    t: f32,
    prone: bool,
    crouching: bool,
    lateral: bool,
    left: bool,
) -> (f32, f32, f32) {
    roll_view_directed(
        t,
        prone,
        crouching,
        lateral,
        1.0,
        if left { -1.0 } else { 1.0 },
    )
}

/// Pose the headless skin at camera distance. The regular rearward camera
/// offset would move the hands off the lip. Move the shoulder line instead,
/// then solve each forearm once against the original world-space contact.
pub fn eye_motion(
    base: BaseMotion,
    turn: Option<Turn>,
    palm_side: Option<Vec3>,
    vest: bool,
) -> Frames {
    let mut body = base.solve(None);
    if turn.is_none() && over_lip(&mut body, base, palm_side, Some(vest)) {
        return body;
    }
    let (t, support, eye, tuck) = if let Some(r) = turn {
        let tuck = ease(r.progress / 0.28) * ease((1. - r.progress) / 0.32);
        let lateral = r.prone || r.rotation.z.abs() > r.rotation.x.abs();
        let (_, _, dip) = roll_view(r.progress, r.prone, base.crouch > 0.5, lateral, false);
        (
            r.progress,
            0.,
            1.62 - 0.35 * base.crouch - 1.2 * base.prone + dip,
            tuck,
        )
    } else {
        let b = ease((base.progress * 5.).min((1. - base.progress) * 2.1));
        let drop = base.ledge.map_or(0., |at| (0.94 - at.y).clamp(0., 0.74));
        (base.progress, base.reach(), 1.62 - b * drop, 0.)
    };
    let edge = base.ledge.unwrap_or(Vec3::NEG_Z);
    let span = palm_side
        .unwrap_or(Vec3::X)
        .with_y(0.)
        .normalize_or(Vec3::X);
    let brace = if turn.is_some() {
        tuck
    } else {
        ease(t / 0.14) * ease((1. - t) / 0.29)
    };
    // A planted hand and the approach share one easing envelope.
    // Two full-strength lerps would double the initial acceleration.
    let prepare = (brace - support).max(0.) / (1. - support).max(0.0001);
    let rear = 0.39 + 0.07 * base.sprint + if vest { 0.065 } else { 0. };
    let rear = rear + base.prone * 0.09;
    let [_, _, collar, ..] = body;
    let origin = collar.w_axis.truncate();
    let reach = Vec3::new(
        origin.x * 0.55,
        (edge.y + (0.78 + 0.72 * edge.z).clamp(0.32, 0.47))
            .min(eye - 0.35)
            .max(0.43),
        (edge.z + 0.6).min(0.11),
    );
    let ready = Vec3::new(origin.x * 0.45, eye - 0.31, 0.16);
    let offset = Vec3::Z * rear;
    let offset = offset
        .lerp(ready - origin, prepare)
        .lerp(reach - origin, support);
    for m in &mut body {
        m.w_axis += offset.extend(0.);
    }
    // As the eye descends, fold the spine around the belt and flex both
    // knees instead of translating the feet through the floor.
    let [_, _, neck, _, belt, ..] = body;
    let root = neck.w_axis.truncate();
    let min_y = 0.44 - 0.26 * base.prone;
    let gap = min_y - belt.w_axis.y;
    let softness = (0.32 - gap.abs()).max(0.);
    let correction = gap.max(0.) + softness * softness / 1.28;
    if correction > 0. {
        let old_axis = belt.w_axis.truncate() - root;
        let y = (old_axis.y + correction).clamp(-0.75, 0.75);
        let horizontal = (0.75_f32.powi(2) - y * y).max(0.).sqrt();
        let axis = old_axis.with_y(0.).normalize_or(Vec3::Z) * horizontal + Vec3::Y * y;
        let rotation = Quat::from_rotation_arc(old_axis.normalize_or(Vec3::NEG_Y), axis / 0.75);
        for m in body.iter_mut().skip(2).take(3) {
            let point = root + rotation * (m.w_axis.truncate() - root);
            *m = frame(point, rotation * Quat::from_mat4(m));
        }
    }
    let [_, _, _, _, new_belt, ..] = body;
    for (side, start) in [(1., 11), (-1., 14)] {
        let Some([a, b, c]) = body.get_mut(start..start + 3) else {
            continue;
        };
        let hip = (a.w_axis + new_belt.w_axis - belt.w_axis).truncate();
        let from = c.w_axis.truncate();
        let flex = ease((0.16 - from.y) / 0.15);
        if flex > 0. || correction > 0. {
            // Pull the trailing boot past the far edge while the chest is
            // still behind the first-person camera on the drop from a vault.
            let clear = if base.parkour_kind == 2 {
                ease((edge.z - 0.79) / 0.46) * ease((1. - t) / 0.15)
            } else {
                0.
            };
            let z = from.z - clear * (from.z - edge.z + 1.06).max(0.);
            let tip = Vec3::new(from.x, from.y.max(0.016), z);
            let hint = hip + Vec3::new(side * 0.14 * brace, 0.40 * brace, -1.);
            let leg = supported_limb(hip, tip, hint, 0.146);
            let foot = Quat::from_mat4(c).slerp(Quat::IDENTITY, flex);
            [*a, *b, *c] = limb(hip, leg.mid, leg.tip);
            *c = frame(leg.tip, foot);
        }
    }
    let collar_pos = body[2].w_axis.truncate();
    let flat = Quat::from_rotation_arc(Vec3::X, span);
    for (side, start) in [(1., 5), (-1., 8)] {
        let Some([a, b, c]) = body.get_mut(start..start + 3) else {
            continue;
        };
        let root = a.w_axis.truncate();
        let recovery = ease((t - 0.38) / 0.31);
        let phase = ease((t - 0.1) / 0.37) * ease((0.98 - t) / 0.41);
        let free = if turn.is_some() {
            // Tuck both hands tight against the chest so arms rotate cleanly with `r.rotation`
            // instead of thrusting straight out in front of the 1P camera during a 360 roll.
            let chest_drop = -0.20 * (1.0 - base.prone) - 0.04 * base.prone;
            collar_pos
                + Vec3::new(
                    side * (0.18 - 0.03 * phase),
                    chest_drop + 0.02 * side * phase,
                    -0.12 + 0.03 * side * phase,
                )
        } else {
            let lateral = if base.parkour_kind == 2 { 0.07 } else { -0.035 };
            Vec3::new(
                side * (0.28 + 0.08 * recovery) + lateral * phase,
                eye - 0.36 - 0.06 * recovery + 0.052 * side * phase,
                -0.49 + 0.20 * recovery - 0.065 * side * phase,
            )
        };
        let target = c
            .w_axis
            .truncate()
            .lerp(free, prepare)
            .lerp(edge + Vec3::Y * 0.115 + span * side * 0.28, support);
        let w = brace.max(support);
        let pole = b
            .w_axis
            .truncate()
            .lerp(root + Vec3::new(0.46 * side, -0.47, 0.28), w);
        let arm = supported_limb(root, target, pole, 0.14);
        [*a, *b, *c] = limb(root, arm.mid, arm.tip);
        *c = frame(arm.tip, Quat::from_mat4(c).slerp(flat, support));
    }
    if let Some(r) = turn {
        let pivot = Vec3::new(0., eye, 0.);
        let rot = frame(pivot - r.rotation * pivot, r.rotation);
        for m in &mut body {
            *m = rot * *m;
        }
    }
    body
}

// Ledge-space motion. These waypoints describe the visible skeleton relative
// to the palms, independent of how fast the collision box has cleared the lip.
// Time, hip height, forward travel, spine lean, right and left boot
// (height, forward travel). The edge is at 0.57. A loaded boot stays at
// the same position while the pelvis moves past it.
type Key = [f32; 8];
#[rustfmt::skip]
const STEP: &[Key] = &[
    [0.00, 0.757, 0.00, 0.09, 0.016, 0.00, 0.016, 0.00],
    [0.16, 0.625,-0.02, 0.68, 0.016, 0.00, 0.016, 0.00],
    [0.26, 0.745,-0.01, 0.82, 0.145, 0.00, 0.016, 0.00],
    [0.37, 1.01, -0.015,0.96, 0.55, -0.01, 0.29, -0.06],
    [0.45, 1.235, 0.025,1.05, 0.81,  0.09, 0.53, -0.04],
    [0.52, 1.41,  0.15, 0.96, 1.10,  0.35, 0.69,  0.03],
    [0.57, 1.46,  0.24, 0.81, 1.095, 0.59, 0.79,  0.035],
    [0.62, 1.475, 0.35, 0.68, 1.016, 0.76, 0.93,  0.055],
    [0.71, 1.52,  0.59, 0.54, 1.016, 0.76, 1.125, 0.34],
    [0.81, 1.61,  0.78, 0.39, 1.016, 0.76, 1.125, 0.81],
    [0.87, 1.67,  0.88, 0.27, 1.016, 0.76, 1.016, 0.98],
    [0.94, 1.72,  0.95, 0.16, 1.065, 0.88, 1.016, 0.98],
    [1.00, 1.757, 0.98, 0.09, 1.016, 0.98, 1.016, 0.98],
];
#[rustfmt::skip]
const PULL: &[Key] = &[
    [0.00, 0.757, 0.00, 0.09, 0.016, 0.00, 0.016, 0.00],
    [0.09, 0.61, -0.05, 0.24, 0.016, 0.00, 0.016, 0.00],
    [0.19, 0.96, -0.03, 0.13, 0.435, 0.06, 0.23, -0.03],
    [0.27, 1.10, -0.035,0.14, 0.655, 0.18, 0.38, -0.07],
    [0.36, 1.21, -0.04, 0.155,0.655, 0.18, 0.51, -0.14],
    [0.46, 1.61, -0.04, 0.53, 1.005, 0.19, 0.92, -0.13],
    [0.56, 1.96, -0.01, 0.92, 1.42,  0.04, 1.26, -0.05],
    [0.61, 2.135, 0.01, 1.04, 1.65,  0.075,1.425, 0.00],
    [0.68, 2.39,  0.135,0.95, 2.10,  0.35, 1.66,  0.05],
    [0.72, 2.445, 0.235,0.78, 2.095, 0.58, 1.79,  0.025],
    [0.75, 2.465, 0.345,0.68, 2.016, 0.76, 1.93,  0.045],
    [0.82, 2.51,  0.59, 0.53, 2.016, 0.76, 2.125, 0.34],
    [0.88, 2.61,  0.78, 0.39, 2.016, 0.76, 2.125, 0.78],
    [0.92, 2.65,  0.89, 0.27, 2.016, 0.76, 2.016, 1.01],
    [0.96, 2.725, 0.97, 0.15, 2.065, 0.885,2.016, 1.01],
    [1.00, 2.757, 1.01, 0.09, 2.016, 1.01, 2.016, 1.01],
];
#[rustfmt::skip]
const PASS: &[Key] = &[
    [0.00, 0.757, 0.00, 0.09, 0.016, 0.00, 0.016, 0.00],
    [0.13, 0.62, -0.01, 0.62, 0.016, 0.00, 0.016, 0.00],
    [0.22, 0.745, 0.00, 0.86, 0.25,  0.00, 0.016, 0.00],
    [0.32, 1.105, 0.00, 1.10, 0.80,  0.025,0.44, -0.085],
    [0.38, 1.31,  0.00, 1.23, 1.09,  0.20, 0.89, -0.105],
    [0.43, 1.405, 0.055,1.27, 1.12,  0.465,1.10,  0.085],
    [0.47, 1.425, 0.345,1.25, 1.135, 0.71, 1.115, 0.41],
    [0.55, 1.45,  0.82, 0.93, 1.15,  1.14, 1.13,  0.88],
    [0.65, 1.44,  1.325,0.48, 1.135, 1.70, 1.125, 1.42],
    [0.71, 1.36,  1.59, 0.28, 0.90,  1.93, 1.095, 1.81],
    [0.78, 1.06,  1.86, 0.23, 0.46,  2.09, 0.62,  2.00],
    [0.85, 0.715, 2.045,0.34, 0.016, 2.18, 0.155, 2.03],
    [0.90, 0.57,  2.125,0.60, 0.016, 2.18, 0.016, 2.06],
    [0.95, 0.655, 2.20, 0.32, 0.016, 2.18, 0.054, 2.16],
    [1.00, 0.757, 2.25, 0.09, 0.016, 2.25, 0.016, 2.25],
];

fn ledge_key(kind: u8, t: f32) -> Key {
    let keys = match kind {
        2 => PASS,
        3 => PULL,
        _ => STEP,
    };
    let i = keys.partition_point(|k| k[0] < t).clamp(1, keys.len() - 1);
    let [a, b] = [keys[i - 1], keys[i]];
    let dt = b[0] - a[0];
    let u = ((t - a[0]) / dt).clamp(0., 1.);
    // Monotone cubic interpolation, with zero tangent at a planted foot.
    std::array::from_fn(|j| {
        let slope = |p: Key, q: Key| (q[j] - p[j]) / (q[0] - p[0]);
        let tangent = |k: usize| {
            if k == 0 || k + 1 == keys.len() {
                return 0.;
            }
            let x = slope(keys[k - 1], keys[k]);
            let y = slope(keys[k], keys[k + 1]);
            if x * y <= 0. {
                0.
            } else {
                2. * x * y / (x + y)
            }
        };
        a[j] + (b[j] - a[j]) * ease(u)
            + dt * u * (1. - u) * ((1. - u) * tangent(i - 1) - u * tangent(i))
    })
}

fn support_phase(kind: u8, t: f32, side: f32) -> f32 {
    if side > 0. && kind != 3 {
        return 0.;
    }
    let (start, end, fade) = match kind {
        2 => (0.20, 0.481, 0.14),
        3 => (0.204, 0.636, 0.175),
        _ => (0.178, 0.496, 0.18),
    };
    ease(t / (start + side * 0.012)) * ease((end + fade + side * 0.011 - t) / fade)
}
fn action_weight(kind: u8, t: f32) -> f32 {
    ease(t / 0.125) * ease((1. - t) / if kind == 2 { 0.10 } else { 0.125 })
}
/// Camera clearance over the same lip the wrists are tracking. The caller
/// keeps manual head pitch, stance, collision and input unchanged.
pub fn ledge_view(kind: u8, t: f32, lip_y: f32) -> (f32, f32) {
    let [_, h, _, lean, ..] = ledge_key(kind, t);
    let high = kind == 3;
    let above = h - (if high { 2. } else { 1. }) + 0.75 * lean.cos() + 0.18;
    let pitch = if high {
        (above * 55.).clamp(-25., 29.)
    } else {
        28.
    };
    let drop = (1.62 - lip_y - above).clamp(-0.20, 1.12);
    let w = action_weight(kind, t);
    // Give the gaze a longer release than the palm. Otherwise the view
    // snaps through the full downward tilt in the final few frames.
    let look = ease(t / 0.228) * ease((1. - t) / 0.33);
    let extra = if kind == 2 {
        12. * ease((t - 0.18) / 0.25) * ease((0.72 - t) / 0.24)
    } else {
        0.
    };
    ((pitch + extra) * look, drop * w)
}

pub(super) fn over_lip(
    body: &mut Frames,
    p: BaseMotion,
    palm_side: Option<Vec3>,
    eye: Option<bool>,
) -> bool {
    let kind = p.parkour_kind;
    if !p.climbing || !(1..=3).contains(&kind) {
        return false;
    }
    let Some(edge) = p.ledge.filter(|e| e.is_finite() && e.length_squared() < 9.) else {
        return false;
    };
    let t = p.progress.clamp(0., 1.);
    let span = palm_side
        .unwrap_or(Vec3::X)
        .with_y(0.)
        .normalize_or(Vec3::X);
    // At a half turn an unconstrained rotation arc can invert the up axis.
    let axis = Quat::from_rotation_y((-span.z).atan2(span.x));
    let [_, h, advance, lean, right_y, right_d, left_y, left_d] = ledge_key(kind, t);
    let mut w = action_weight(kind, t) * ease((3.0 - edge.length()) / 0.75);
    if eye.is_none() {
        let edge_local = axis.inverse() * edge;
        let crossed = ease(edge_local.z / 0.35);
        let drift = (0.57 + edge_local.z - advance).max(0.);
        w *= 1. - crossed * ease((drift - 0.35) / 0.75);
    }
    let top = if kind == 3 { 2. } else { 1. };
    let place = |x, y, d| edge + axis * Vec3::new(x, y - top, 0.57 - d);
    let vault = if kind == 2 {
        ease((t - 0.185) / 0.265) * ease((0.82 - t) / 0.25)
    } else {
        0.
    };
    let pull = if kind == 3 {
        ease((t - 0.1) / 0.15) * ease((0.62 - t) / 0.22)
    } else {
        0.
    };
    let transfer = if kind != 2 {
        let load = if kind == 3 { 0.61 } else { 0.45 };
        let release = if kind == 3 { 0.87 } else { 0.80 };
        ease((t - load) / 0.18) * ease((1. - t) / (1. - release))
    } else {
        0.
    };
    let steady = BaseMotion {
        climbing: false,
        ledge: None,
        parkour_kind: 0,
        progress: 0.,
        yaw: 0.,
        ..p
    }
    .solve(None);
    let base = |i: usize| steady[i].w_axis.truncate();
    let waist = place(0.17 * vault - 0.075 * pull + 0.103 * transfer, h, advance);
    let tilt = axis
        * Quat::from_euler(
            glam::EulerRot::YXZ,
            0.045 * vault,
            -lean,
            0.455 * vault + 0.045 * pull,
        );
    let mut neck = waist + tilt * Vec3::Y * 0.75;
    let mut rear = Vec3::ZERO;
    let eye_y = 1.62 - ledge_view(kind, t, edge.y).1;
    if let Some(vest) = eye {
        rear = Vec3::Z * (0.39 + 0.07 * p.sprint + if vest { 0.065 } else { 0. });
        // Keep the headless first-person collar behind the near plane while staying
        // within attached-shoulder reach of the raised palm line (zero shoulder detachment).
        let up = eye_y - 0.31;
        let palm_mid = edge + Vec3::Y * 0.115;
        let grip_any = support_phase(kind, t, 1.).max(support_phase(kind, t, -1.));
        let raw_collar = Vec3::new(0.035 * transfer, up, 0.105);
        let collar = raw_collar.lerp(
            palm_mid + (raw_collar - palm_mid).clamp_length_max(0.62),
            grip_any,
        );
        neck = collar;
    }
    if w <= 0. {
        *body = steady;
        for m in body {
            m.w_axis += rear.extend(0.);
        }
        return true;
    }
    let eye_offset = neck - (waist + tilt * Vec3::Y * 0.75);
    let neck = (base(2) + rear).lerp(neck, w);
    let trunk = Quat::from_mat4(&steady[2]).slerp(tilt, w);
    let belt = neck - trunk * Vec3::Y * 0.75;
    body[2] = frame(neck, trunk);
    body[3] = frame(neck.lerp(belt, 0.5), trunk);
    body[4] = frame(
        belt,
        Quat::from_mat4(&steady[4]).slerp(axis.slerp(tilt, 0.72), w),
    );
    let look = Quat::from_mat4(&steady[0]).slerp(
        axis * Quat::from_rotation_x(0.30 * pull - 0.30 * transfer - 0.22 * vault),
        w,
    );
    let center = neck + Vec3::Y * 0.215;
    body[0] = frame(center + look * Vec3::Y * 0.25, look);
    body[1] = frame(center - look * Vec3::Y * 0.25, look);
    let leg_yaw = Quat::IDENTITY.slerp(axis, w);
    for (side, a, l, foot_y, foot_d) in
        [(1., 5, 11, right_y, right_d), (-1., 8, 14, left_y, left_d)]
    {
        // Use the same hip-to-ankle path in both views. The camera moves the
        // collar back, which must not steer the knee or reverse its bend.
        let socket = Vec3::X * (side * 0.125);
        let hip = belt + leg_yaw * (base(l) - base(4)).lerp(socket, w);
        let right = side > 0.;
        let shift = if kind == 2 {
            let sweep = if right {
                ease((t - 0.155) / 0.27) * ease((0.845 - t) / 0.26)
            } else {
                ease((t - 0.23) / 0.215) * ease((0.785 - t) / 0.215)
            };
            // The trailing foot takes the inner arc. Bring it back first to
            // leave room for the leading shin to extend on landing.
            let split = ease((t - 0.36) / 0.10) * ease((0.71 - t) / 0.12);
            (0.668 - if right { 0. } else { 0.095 * split }) * sweep
        } else if right {
            let lift = if kind == 3 { 0.55 } else { 0.24 };
            let release = if kind == 3 { 0.92 } else { 0.87 };
            0.12 * ease((t - lift) / 0.13) * ease((1. - t) / (1. - release))
        } else {
            -0.035 * transfer
        };
        let boot = place(shift, foot_y, foot_d);
        let mut goal = (base(l + 2) + rear - socket).lerp(boot + eye_offset, w) + leg_yaw * socket;
        // A final game-root lift can lag the planted foot during the stand blend.
        if eye.is_none() && kind != 2 && foot_d > 0.57 {
            goal.y += (edge.y + 0.016 - goal.y).max(0.) * ease(w / 0.1);
        }
        let delta = leg_yaw.inverse() * (goal - hip).clamp_length_max(0.744);

        // Choose the forward tangent of the knee circle in the sagittal
        // plane. It remains forward even when both feet sweep to the right.
        // Steer gently outwards to keep the knee beside the torso on a pull.
        let forward = Vec3::new(0., -delta.z, delta.y).normalize_or(Vec3::NEG_Z);
        let outside = delta.cross(forward).normalize_or(Vec3::X);
        let open = if kind == 2 {
            let launch = if right {
                ease((t - 0.08) / 0.13) * ease((0.45 - t) / 0.15)
            } else {
                0.
            };
            let spread = ease((t - 0.33) / 0.10) * ease((0.72 - t) / 0.14);
            0.11 + 0.79 * launch
                + (if right { 0.55 } else { 0.28 }) * spread
                + 0.22 * ease((t - 0.58) / 0.10) * ease((0.84 - t) / 0.10)
        } else {
            let drive = if kind == 3 { 0.67 } else { 0.51 };
            let peak = if right { drive } else { drive + 0.16 };
            let brace = if right && kind == 3 {
                0.61 * ease((t - 0.10) / 0.10) * ease((0.47 - t) / 0.15)
            } else {
                0.
            };
            0.12 + brace + 0.72 * ease((t - peak + 0.22) / 0.18) * ease((peak + 0.19 - t) / 0.16)
        };
        let pole = hip + leg_yaw * (forward + outside * side * open * w);
        let leg = supported_limb(hip, hip + leg_yaw * delta, pole, hip.y - 0.375);
        // The leg skin is a square section. Keep its twist with the pelvis
        // even while the foot is planted and the shin inclines sideways.
        let [thigh, knee, shin] = leg.rotations();
        body[l] = frame(hip, thigh * leg_yaw);
        body[l + 1] = frame(leg.mid, knee * leg_yaw);
        let clearance = (foot_y - 0.016).min((foot_y - top - 0.016).abs());
        let ankle = Quat::IDENTITY.slerp(shin, ease(clearance / 0.25));
        let boot_rot = Quat::from_mat4(&steady[l + 2]).slerp(ankle, w) * leg_yaw;
        body[l + 2] = frame(leg.tip, boot_rot);
        let grip = support_phase(kind, t, side);
        let palm = edge + Vec3::Y * 0.115 + span * side * 0.28;
        let shoulder = neck + span * side * if p.slim { 0.344 } else { 0.375 };
        // Keep the shoulder anchored on the torso socket (zero shoulder detachment).
        let root = (base(a) + rear).lerp(shoulder, w);
        let follow = if eye.is_some() {
            Vec3::new(side * 0.285, eye_y - 0.36 + side * 0.06, -0.45)
        } else {
            root + axis * Vec3::new(side * 0.12, -0.48 + 0.08 * side, -0.29)
        };
        let free = (base(a + 2) + rear).lerp(follow, w);
        let free_local = axis.inverse() * (free - edge);
        let palm_local = axis.inverse() * (palm - edge);
        // Lift palms ahead of advancing into `-Z` so approach/release clears the block corner.
        let grip_y = 1. - (1. - grip) * (1. - grip);
        let grip_z = grip * grip;
        let mut hand_local = Vec3::new(
            free_local.x + (palm_local.x - free_local.x) * grip,
            free_local.y + (palm_local.y - free_local.y) * grip_y,
            free_local.z + (palm_local.z - free_local.z) * grip_z,
        );
        let over_block = kind != 2 || hand_local.z > -0.85;
        if kind == 3 && t < 0.24 {
            // Trace the round corner of the clearance volume. Switching between
            // the front and top planes in one tick used to snap both elbows.
            let around = ease((grip - 0.57) / 0.43);
            let safe_z = free_local.z.max(0.30);
            hand_local.z = free_local.z + (safe_z - free_local.z) * ease(grip / 0.28);
            hand_local.z *= 1. - around;
            hand_local.y += 0.112 * ease(grip / 0.63) * (1. - around);
        } else if over_block && hand_local.y < 0.115 && hand_local.z < 0.18 {
            let dy = 0.115 - hand_local.y;
            let dz = 0.18 - hand_local.z;
            if dy <= dz {
                hand_local.y = 0.115;
            } else {
                hand_local.z = 0.18;
            }
        }
        let target = edge + axis * hand_local;
        // Bring the elbows over the lip before the high pull carries the
        // shoulders past the hands. The floor then stays on one IK branch.
        let over = if kind == 3 && eye.is_none() {
            ease((t - 0.30) / 0.18) * ease((0.79 - t) / 0.125)
        } else {
            0.
        };
        let pole = (base(a + 1) + rear).lerp(
            root + axis * Vec3::new(side * 0.85, 0.18 + 0.22 * grip, 0.48 - 1.42 * over),
            w,
        );
        // Lift elbows over the block lip (`edge.y + 0.145`) without pulling reachable palms off.
        const ARM_SEGMENT: f32 = 0.375;
        const ARM_EXTENSION: f32 = 2.0 * ARM_SEGMENT;
        let line = (target - root).clamp_length_max(ARM_EXTENSION);
        let half = line.length() * 0.5;
        let radius = (ARM_SEGMENT * ARM_SEGMENT - half * half).max(0.).sqrt();
        let lift = line.normalize_or(Vec3::NEG_Z).with_y(0.).length();
        let ceiling = root.y + line.y * 0.5 + radius * lift - 0.001;
        let low_floor = root.y - ARM_SEGMENT;
        let arm_floor = (low_floor + (edge.y + 0.145 - low_floor) * grip).min(ceiling);
        let arm = supported_limb(root, target, pole, arm_floor);
        [body[a], body[a + 1], body[a + 2]] = limb(root, arm.mid, arm.tip);
        if kind == 3 {
            // The arm goes straight up on the catch. Transport all three square
            // rings from forward without spurious `axis.inverse()` axial twist.
            let toward = axis * Vec3::NEG_Z;
            let rest = axis * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
            let upper = (arm.mid - root).normalize_or(Vec3::NEG_Y);
            let forearm = (arm.tip - arm.mid).normalize_or(upper);
            let swing = Quat::from_rotation_arc(toward, upper) * rest;
            let bisector = (upper + forearm).normalize_or(toward);
            let elbow = Quat::from_rotation_arc(toward, bisector) * rest;
            let wrist_q = Quat::from_rotation_arc(toward, forearm) * rest;
            let contact = ease(t / 0.06) * ease((1. - t) / 0.15);
            for (j, q) in [(a, swing), (a + 1, elbow), (a + 2, wrist_q)] {
                let rot = Quat::from_mat4(&body[j]).slerp(q, contact);
                body[j] = frame(body[j].w_axis.truncate(), rot);
            }
        }
        // In 3P world view the lower edge of the square wrist rests on the block.
        // In 1P (`eye.is_some()`), keep the parallel-transported forearm ring orientation
        // so the close-up forearm never twists 107°–150° into an inside-out bowtie wedge.
        if eye.is_none() {
            let contact =
                axis * Quat::from_rotation_x(std::f32::consts::PI - (0.115_f32 / 0.125).asin());
            let base_wrist = Quat::from_mat4(&body[a + 2]);
            let wrist = base_wrist.slerp(contact, grip);
            body[a + 2] = frame(arm.tip, wrist);
        } else {
            body[a + 2] = frame(arm.tip, Quat::from_mat4(&body[a + 2]));
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approach(kind: u8, t: f32) -> BaseMotion {
        BaseMotion {
            climbing: true,
            parkour_kind: kind,
            progress: t,
            ledge: Some(Vec3::new(0., 1.18 - 1.35 * t, -0.5)),
            ..Default::default()
        }
    }

    #[test]
    fn standing_roll_continues_through_recovery_without_a_speed_spike() {
        let travel = |prone| {
            (0..11)
                .map(|i| roll_speed(i as f32 * 0.05, prone).unwrap_or_default() / 20.)
                .sum::<f32>()
        };
        assert!((2.20..2.32).contains(&travel(false)));
        assert!((1.10..1.26).contains(&travel(true)));
        assert!(roll_speed(0.40, false).is_some());
        assert_eq!(roll_speed(0.40, true), None);
        assert_eq!(roll_speed(0.55, false), None);
        assert!((0..55).all(|i| roll_speed(i as f32 / 100., false).unwrap_or_default() <= 5.4));
    }
    #[test]
    fn high_climb_loads_one_shoulder_before_driving_the_knee() {
        let low = articulate(approach(1, 0.32), None, Some(Vec3::X));
        let high = articulate(approach(3, 0.32), None, Some(Vec3::X));
        assert!(high[2].w_axis.x.abs() > low[2].w_axis.x.abs() + 0.028);
        assert!(high[12].w_axis.distance(low[12].w_axis) > 0.045);
        assert!(high[10].w_axis.distance(low[10].w_axis) < 0.001);
        assert!(high[7].w_axis.distance(low[7].w_axis) > 0.10);
    }

    #[test]
    fn roll_gathers_before_turning_and_uncoils_into_a_split_stance() {
        let make = |t| Turn::from_local(t, false, 0.35, 1.);
        let windup = make(0.13);
        assert!(windup.rotation.angle_between(Quat::IDENTITY) < 0.18);
        let out = articulate(BaseMotion::default(), Some(make(0.8)), None);
        assert!((out[13].w_axis.z - out[16].w_axis.z).abs() > 0.04);
    }

    fn check_segments(body: &Frames) {
        assert!(body.iter().all(|m| m.is_finite()));
        for root in [5, 8, 11, 14] {
            for idx in [root, root + 1] {
                let d = body[idx].w_axis.distance(body[idx + 1].w_axis);
                assert!((d - 0.375).abs() < 0.0001, "joint {idx} length {d}");
            }
        }
    }

    #[test]
    fn first_and_third_person_plant_on_the_same_block_even_with_a_vest() {
        for kind in 1..=3 {
            for slim in [true, false] {
                for (progress, y, z) in [
                    (0.22, 1.05, -0.62),
                    (0.32, 0.57, -0.49),
                    (0.41, 0.18, -0.38),
                ] {
                    let edge = Vec3::new(0., y, z);
                    let p = BaseMotion {
                        slim,
                        ledge: Some(edge),
                        ..approach(kind, progress)
                    };
                    let world = articulate(p, None, Some(Vec3::X));
                    let eye = eye_motion(p, None, Some(Vec3::X), true);
                    check_segments(&eye);
                    for (id, side) in [(7, 1.), (10, -1.)] {
                        if kind != 3 && side > 0. {
                            assert!(world[id].w_axis.distance(edge.extend(1.)) > 0.35);
                            continue;
                        }
                        assert!(eye[id].w_axis.distance(world[id].w_axis) < 0.0001);
                        assert!(
                            eye[id]
                                .w_axis
                                .truncate()
                                .distance(edge + Vec3::Y * 0.115 + Vec3::X * side * 0.28)
                                < 0.0001
                        );
                        assert!(
                            eye[id].y_axis.dot(eye[id - 1].y_axis) > 0.45
                                && eye[id].z_axis.dot(eye[id - 1].z_axis) > 0.45,
                            "1P forearm twisted on climb kind={kind} id={id} t={progress}"
                        );
                        let contact = world[id].w_axis.y - 0.125 * world[id].z_axis.y.abs();
                        assert!(
                            (contact - edge.y).abs() < 0.001,
                            "palm gap {kind} {id} {progress}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn roll_completes_full_360_with_chest_tucked_arms_and_level_ends() {
        use std::f32::consts::{PI, TAU};
        for slim in [false, true] {
            let shoulder_half = if slim { 0.344 } else { 0.375 };
            let p = BaseMotion {
                slim,
                ..Default::default()
            };
            let mut min_up_y = 1.0_f32;
            for step in 0..=120 {
                let t = step as f32 / 120.;
                let turn = Some(Turn::from_local(t, false, 0., 1.));
                let world = articulate(p, turn, None);
                let eye = eye_motion(p, turn, None, false);
                check_segments(&world);
                check_segments(&eye);
                assert!((roll_floor(&world, slim) - 0.003).abs() < 0.0001);
                let (pitch, bank, dip) = roll_view(t, false, false, false, false);
                let q = Quat::from_rotation_x(pitch) * Quat::from_rotation_z(bank);
                min_up_y = min_up_y.min((q * Vec3::Y).y);

                // Shoulders remain solidly attached to the collar throughout the 360 roll.
                for idx in [5, 8] {
                    let dist = eye[idx]
                        .w_axis
                        .truncate()
                        .distance(eye[2].w_axis.truncate());
                    assert!(
                        (dist - shoulder_half).abs() < 0.002,
                        "shoulder {idx} detached at t={t}: {dist}"
                    );
                }

                if step == 0 || step == 120 {
                    assert!(dip.abs() < 0.0001 && bank.abs() < 0.0001);
                    assert!((q * Vec3::Y).distance(Vec3::Y) < 0.0001);
                    assert!((q * Vec3::NEG_Z).distance(Vec3::NEG_Z) < 0.0001);
                    assert!(pitch.sin().abs() < 0.0001 && (pitch.cos() - 1.0).abs() < 0.0001);
                }
                if step == 60 {
                    assert!((pitch + PI).abs() < 0.001, "expected -PI at t=0.5, got {pitch}");
                    assert!((q * Vec3::Y).y < -0.9, "camera must invert mid-roll");
                }
                if step == 120 {
                    assert!((pitch + TAU).abs() < 0.001, "expected -TAU at t=1.0, got {pitch}");
                }
                if (36..=75).contains(&step) {
                    // Hands stay tucked close to the chest instead of blocking the center camera cone.
                    for idx in [7, 10] {
                        let at =
                            q.inverse() * (eye[idx].w_axis.truncate() - Vec3::Y * (1.62 + dip));
                        assert!(
                            at.z > -0.18 && at.y < -0.25,
                            "hand {idx} blocked 1P camera at t={t}: {at:?}"
                        );
                    }
                }
            }
            assert!(min_up_y < -0.9, "forward roll must pass through full inversion");
        }
    }

    #[test]
    fn roll_view_directed_covers_all_directions_smoothly_mod_tau() {
        use std::f32::consts::{PI, TAU};

        // Forward vs backward standing rolls flip pitch sign and pass through -PI / +PI to -TAU / +TAU.
        let (fwd_q1, _, _) = roll_view_directed(0.25, false, false, false, 1.0, 1.0);
        let (bwd_q1, _, _) = roll_view_directed(0.25, false, false, false, -1.0, 1.0);
        assert!(fwd_q1 < -0.2 && bwd_q1 > 0.2, "fwd={fwd_q1} bwd={bwd_q1}");
        assert!((fwd_q1 + bwd_q1).abs() < 1e-5);

        let (fwd_mid, fwd_bank_mid, fwd_dip_stand) =
            roll_view_directed(0.5, false, false, false, 1.0, 1.0);
        let (bwd_mid, _, fwd_dip_crouch) =
            roll_view_directed(0.5, false, true, false, -1.0, 1.0);
        assert!((fwd_mid + PI).abs() < 1e-4);
        assert!((bwd_mid - PI).abs() < 1e-4);
        assert!(fwd_bank_mid.abs() > 0.20 && fwd_bank_mid.abs() < 0.32);
        assert!(fwd_dip_stand < fwd_dip_crouch && fwd_dip_crouch < -0.45);

        let (fwd_end, fwd_bank_end, fwd_dip_end) =
            roll_view_directed(1.0, false, false, false, 1.0, 1.0);
        let (bwd_end, bwd_bank_end, bwd_dip_end) =
            roll_view_directed(1.0, false, false, false, -1.0, -1.0);
        assert!((fwd_end + TAU).abs() < 1e-4 && fwd_bank_end.abs() < 1e-4 && fwd_dip_end.abs() < 1e-4);
        assert!((bwd_end - TAU).abs() < 1e-4 && bwd_bank_end.abs() < 1e-4 && bwd_dip_end.abs() < 1e-4);

        // Lateral & prone rolls flip bank sign between right (-TAU) and left (+TAU), reaching ±PI at t=0.5.
        for prone in [false, true] {
            let (_, right_q1, _) = roll_view_directed(0.25, prone, false, true, 0.0, 1.0);
            let (_, left_q1, _) = roll_view_directed(0.25, prone, false, true, 0.0, -1.0);
            assert!(right_q1 < -0.2 && left_q1 > 0.2, "prone={prone} r={right_q1} l={left_q1}");
            assert!((right_q1 + left_q1).abs() < 1e-5);

            let (p_mid, right_mid, dip_mid) =
                roll_view_directed(0.5, prone, false, true, 0.0, 1.0);
            let (_, left_mid, _) = roll_view_directed(0.5, prone, false, true, 0.0, -1.0);
            assert!((right_mid + PI).abs() < 1e-4);
            assert!((left_mid - PI).abs() < 1e-4);
            assert!(p_mid < 0.0);
            if prone {
                assert!(dip_mid > 0.05);
            } else {
                assert!(dip_mid < -0.35);
            }

            // Seamless start (t=0) and end (t=1) mod TAU for every roll configuration.
            for t in [0.0_f32, 1.0] {
                for (fwd, side) in [(1.0, 1.0), (-1.0, -1.0), (0.0, 1.0), (0.0, -1.0)] {
                    for lat in [false, true] {
                        let (pitch, bank, dip) =
                            roll_view_directed(t, prone, false, lat, fwd, side);
                        let q = Quat::from_rotation_x(pitch) * Quat::from_rotation_z(bank);
                        assert!(dip.abs() < 1e-4);
                        assert!((q * Vec3::Y).distance(Vec3::Y) < 1e-4);
                        assert!((q * Vec3::NEG_Z).distance(Vec3::NEG_Z) < 1e-4);
                        assert!((q * Vec3::X).distance(Vec3::X) < 1e-4);
                    }
                }
            }

            // Monotone smooth progression without sudden jumps.
            let mut prev = 0.0_f32;
            for i in 1..=100 {
                let t = i as f32 / 100.;
                let (_, bank, _) = roll_view_directed(t, prone, false, true, 0.0, 1.0);
                assert!(bank <= prev + 1e-5);
                assert!((bank - prev).abs() < 0.18, "jump at t={t}: {prev} -> {bank}");
                prev = bank;
            }
            assert!((prev + TAU).abs() < 1e-4);
        }
    }

    // Sample the rendered frame against a fixed world-space edge, including the
    // moving game root and the blends back to standing at either end.
    fn traversal_frame(kind: u8, t: f32, eye: bool) -> Frames {
        let (height, y, d) = match kind {
            2 => (
                1.,
                0.89 * ease((t - 0.15) / 0.31) * ease((0.91 - t) / 0.27),
                0.08 * ease(t / 0.24) + 2.17 * ease((t - 0.19) / 0.81),
            ),
            3 => (
                2.,
                0.37 * ease((t - 0.08) / 0.21) + 1.63 * ease((t - 0.31) / 0.47),
                0.11 * ease(t / 0.56) + 0.90 * ease((t - 0.56) / 0.44),
            ),
            _ => (
                1.,
                0.24 * ease((t - 0.18) / 0.28) + 0.76 * ease((t - 0.41) / 0.42),
                0.12 * ease(t / 0.4) + 0.86 * ease((t - 0.39) / 0.61),
            ),
        };
        let root = Vec3::new(0., y, -d);
        let motion = BaseMotion {
            ledge: Some(Vec3::new(0., height, -0.57) - root),
            ..approach(kind, t)
        };
        let mut body = if eye {
            eye_motion(motion, None, Some(Vec3::X), true)
        } else {
            articulate(motion, None, Some(Vec3::X))
        };
        for joint in &mut body {
            joint.w_axis += root.extend(0.);
        }
        body
    }

    #[test]
    fn traversal_rotates_the_whole_leg_with_the_edge() {
        for kind in 1..=3 {
            for t in [0.26, 0.47, 0.63, 0.78] {
                let p = approach(kind, t);
                let straight = articulate(p, None, Some(Vec3::X));
                for span in [Vec3::Z, Vec3::NEG_Z, Vec3::NEG_X] {
                    let rotation = Quat::from_rotation_y((-span.z).atan2(span.x));
                    let turned = BaseMotion {
                        ledge: p.ledge.map(|e| rotation * e),
                        ..p
                    };
                    let body = articulate(turned, None, Some(span));
                    for i in [4, 11, 12, 13, 14, 15, 16] {
                        let target = Mat4::from_quat(rotation) * straight[i];
                        assert!(
                            body[i].abs_diff_eq(target, 0.0001),
                            "kind={kind} t={t} joint={i} span={span:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn climb_sleeve_stays_continuous_as_arms_reach_overhead() {
        for slim in [false, true] {
            let mut last = traversal_frame(3, 0., slim);
            for i in 1..=104 {
                let body = traversal_frame(3, i as f32 / 104., slim);
                for j in [5, 6, 8, 9] {
                    let rotation = Quat::from_mat4(&body[j]);
                    let delta = rotation.angle_between(Quat::from_mat4(&last[j]));
                    assert!(delta < 1.15, "sleeve {j} turned {delta} at {i} slim={slim}");
                }
                last = body;
            }
        }
    }

    #[test]
    fn climb_elbows_travel_over_the_lip_without_changing_bend_side() {
        for slim in [false, true] {
            let at = |t| {
                let p = BaseMotion {
                    slim,
                    ledge: Some(Vec3::new(0., 2., -0.57)),
                    ..approach(3, t)
                };
                articulate(p, None, Some(Vec3::X))
            };
            let mut last = at(0.30);
            for i in 31..=82 {
                let t = i as f32 / 100.;
                let body = at(t);
                for (j, side) in [(5, 1.), (8, -1.)] {
                    let elbow = body[j + 1].w_axis;
                    let delta = elbow.distance(last[j + 1].w_axis);
                    assert!(delta < 0.15, "elbow {j} jumped {delta} at {t} slim={slim}");
                    if (0.40..0.61).contains(&t) {
                        assert!((elbow.x - body[j].w_axis.x) * side > 0.);
                    }
                }
                last = body;
            }
        }
    }

    #[test]
    fn vault_shins_separate_as_the_leading_leg_extends() {
        // Test a separating plane for the two complete 4 x 4 skin sections.
        // The shins overlap in a front projection while tilted to the right.
        for i in 35..=80 {
            let t = i as f32 / 100.;
            let body = traversal_frame(2, t, false);
            let separated = |normal: Vec3| {
                let bound = |j: usize, side: f32| {
                    let m = body[j];
                    let extent = m.x_axis.truncate().dot(normal).abs()
                        + m.z_axis.truncate().dot(normal).abs();
                    m.w_axis.truncate().dot(normal) + side * 0.125 * extent
                };
                bound(12, -1.).min(bound(13, -1.)) > bound(15, 1.).max(bound(16, 1.))
            };
            assert!(
                (0..=6).any(|rise| {
                    (-4..=1).any(|turn| separated(Vec3::new(5., rise as f32, turn as f32)))
                }),
                "shin overlap at {t}"
            );
        }
    }

    #[test]
    fn traversal_skin_clears_the_torso_and_the_ledge() {
        // Outer skin is 1/4 pixel above the 4x4 leg and 8x4 torso.
        let half = 2.25 / 16.;
        let chest = Vec3::new(4.25 / 16., 0.375, half);
        for kind in 1..=3 {
            let top = if kind == 3 { 2. } else { 1. };
            for i in 0..=240 {
                let t = i as f32 / 240.;
                let body = traversal_frame(kind, t, false);
                let inv = body[3].inverse();
                // Palm center is 0.15 m inside the near face at -0.42 m.
                let clear = |p: Vec3| p.y >= top || p.z >= -0.42 || (kind == 2 && p.z <= -1.42);
                for (j, ring) in body[..5].iter().enumerate() {
                    let depth = if j < 2 { 4.25 / 16. } else { half };
                    let y = match j {
                        0 | 2 => 1. / 64.,
                        1 | 4 => -1. / 64.,
                        _ => 0.,
                    };
                    for x in [-chest.x, chest.x] {
                        for z in [-depth, depth] {
                            let pt = ring.transform_point3(Vec3::new(x, y, z));
                            assert!(clear(pt), "torso {kind} {t} {j} {pt:?}");
                        }
                    }
                }
                for l in [11, 14] {
                    for x in [-half, half] {
                        for z in [-half, half] {
                            let corner = Vec3::new(x, 0., z);
                            let knee = body[l + 1].transform_point3(corner);
                            let sole = body[l + 2].transform_point3(corner - Vec3::Y / 64.);
                            for step in 0..=8 {
                                let pt = knee.lerp(sole, step as f32 / 8.);
                                let local = inv.transform_point3(pt);
                                assert!(
                                    (local.abs() - chest).max_element() > 0.,
                                    "trunk {kind} {t} {l}"
                                );
                                assert!(pt.y >= 0., "floor {kind} {t} {l}");
                                assert!(clear(pt), "ledge {kind} {t} {l} {pt:?}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn traversal_knees_flex_forward_clear_of_the_chest_in_both_views() {
        for kind in 1..=3 {
            for eye in [false, true] {
                let mut last = traversal_frame(kind, 0., eye);
                for step in 0..=240 {
                    let t = step as f32 / 240.;
                    let body = traversal_frame(kind, t, eye);
                    let p = |i: usize| body[i].w_axis.truncate();
                    check_segments(&body);
                    let spine = (p(2) - p(4)).normalize();
                    for l in [11, 14] {
                        let hip = p(l);
                        let knee = p(l + 1);
                        let boot = p(l + 2);
                        let flex = (knee - hip).cross(boot - knee).x;
                        assert!(flex < 0.001, "reverse knee {kind} {eye} {t} {l}: {flex}");
                        assert!(
                            hip.distance(boot) > 0.325,
                            "folded leg {kind} {eye} {t} {l}"
                        );
                        for j in l..=l + 2 {
                            let turn =
                                Quat::from_mat4(&body[j]).angle_between(Quat::from_mat4(&last[j]));
                            assert!(turn < 0.24, "leg twist {kind} {eye} {t} {j}: {turn}");
                        }
                        for point in [knee, knee.lerp(boot, 0.5), boot] {
                            let chest = p(4) + spine * (point - p(4)).dot(spine).clamp(0.16, 0.75);
                            assert!(point.distance(chest) > 0.27, "chest {kind} {eye} {t} {l}");
                        }
                    }
                    assert!(p(12).x - p(15).x > 0.18, "knees crossed {kind} {eye} {t}");
                    assert!(p(13).x - p(16).x > 0.18, "boots crossed {kind} {eye} {t}");
                    last = body;
                }
            }
        }
    }

    #[test]
    fn traversal_plants_one_boot_then_carries_weight_over_it() {
        for (kind, from, to, top) in [(1, 0.62, 0.81, 1.), (3, 0.75, 0.88, 2.)] {
            let first = traversal_frame(kind, from, false);
            let plant = first[13].w_axis;
            assert!((plant.y - top - 0.016).abs() < 0.001 && plant.z < -0.70);
            for i in 1..=32 {
                let t = from + (to - from) * i as f32 / 32.;
                let body = traversal_frame(kind, t, false);
                assert!(
                    plant.distance(body[13].w_axis) < 0.002,
                    "boot drift {kind} {t}"
                );
                assert!(body[13].y_axis.y > 0.999);
            }
            let loaded = traversal_frame(kind, to, false);
            assert!(loaded[4].w_axis.z < first[4].w_axis.z - 0.26);
            assert!(loaded[4].w_axis.y > first[4].w_axis.y + 0.08);
        }
        let pass = traversal_frame(2, 0.50, false);
        assert!(pass[16].w_axis.x > pass[4].w_axis.x + 0.12);
        assert!(pass[13].w_axis.x > pass[16].w_axis.x + 0.22);
        for i in 20..=47 {
            let body = traversal_frame(2, i as f32 * 0.01, false);
            let palm = body[10].w_axis.truncate();
            assert!(palm.distance(Vec3::new(-0.28, 1.115, -0.57)) < 0.001);
        }
    }

    #[test]
    fn vault_trailing_knee_sweeps_continuously_past_the_lip() {
        // Check the previous vault root path as well, including low frame rates.
        // Compare bone vectors so the moving player's translation drops out.
        let pose = |t: f32| {
            let y = 1.01 * ease((t - 0.16) / 0.29) * ease((0.88 - t) / 0.24);
            let d = 0.07 * ease(t / 0.24) + 2.18 * ease((t - 0.197) / 0.803);
            let motion = BaseMotion {
                ledge: Some(Vec3::new(0., 1. - y, d - 0.57)),
                ..approach(2, t)
            };
            articulate(motion, None, Some(Vec3::X))
        };
        for steps in [46, 184] {
            let mut last = pose(0.);
            for i in 1..=steps {
                let body = pose(i as f32 / steps as f32);
                check_segments(&body);
                for j in [11, 12, 14, 15] {
                    let segment = |f: &Frames| f[j + 1].w_axis - f[j].w_axis;
                    let delta = segment(&body).distance(segment(&last));
                    assert!(
                        delta < 0.17 * 46. / steps as f32,
                        "vault frame {i}/{steps}, segment {j} changed by {delta:.4} m"
                    );
                }
                last = body;
            }
        }
    }

    #[test]
    fn over_lip_prevents_shoulder_detachment_buried_palms_low_elbows_and_wall_leg_clipping() {
        for kind in [1_u8, 2, 3] {
            let top = if kind == 3 { 2.0_f32 } else { 1.0 };
            for slim in [false, true] {
                let shoulder_half = if slim { 0.344 } else { 0.375 };
                for step in 0..=100 {
                    let t = step as f32 / 100.;
                    // Track the block lip in avatar coordinates as the player advances over it.
                    let [_, h, advance, ..] = ledge_key(kind, t);
                    let player_y = (h - 0.757).max(0.);
                    let edge = Vec3::new(0., top - player_y, -0.57 + advance);
                    let motion = BaseMotion {
                        slim,
                        ledge: Some(edge),
                        ..approach(kind, t)
                    };
                    let world = articulate(motion, None, Some(Vec3::X));
                    let eye = eye_motion(motion, None, Some(Vec3::X), true);
                    check_segments(&world);
                    check_segments(&eye);

                    // 1. Shoulders stay anchored to the torso socket (zero detachment) in both 3P and 1P.
                    // Steady-state `BaseMotion::solve` includes anatomical clavicle/drop offset (~8 mm).
                    for body in [&world, &eye] {
                        for idx in [5, 8] {
                            let dist = body[idx]
                                .w_axis
                                .truncate()
                                .distance(body[2].w_axis.truncate());
                            assert!(
                                (dist - shoulder_half).abs() < 0.02,
                                "kind={kind} slim={slim} t={t} shoulder {idx} detached: {dist}"
                            );
                        }
                    }

                    // 2 & 3. Planted palms stay above `edge.y + 0.08` and elbows clear the lip (`edge.y + 0.10`).
                    for (side, elbow_idx, palm_idx) in [(1.0_f32, 6, 7), (-1.0, 9, 10)] {
                        let grip = support_phase(kind, t, side);
                        let palm = world[palm_idx].w_axis.truncate();
                        let elbow = world[elbow_idx].w_axis.truncate();
                        if grip > 0.95 {
                            assert!(
                                palm.y > edge.y + 0.08,
                                "kind={kind} t={t} palm {palm_idx} buried at y={} (edge.y={})",
                                palm.y,
                                edge.y
                            );
                            assert!(
                                eye[palm_idx].w_axis.y > edge.y + 0.08,
                                "kind={kind} t={t} 1P palm {palm_idx} buried at y={} (edge.y={})",
                                eye[palm_idx].w_axis.y,
                                edge.y
                            );
                            if kind != 3 || t >= 0.25 || elbow.z < edge.z + 0.22 {
                                assert!(
                                    elbow.y > edge.y + 0.10,
                                    "kind={kind} t={t} elbow {elbow_idx} clipped lip: {elbow:?} edge={edge:?}"
                                );
                            }
                        }
                        // Even during approach/release, palms never slice into the solid block volume.
                        let in_wall_z = if kind == 2 {
                            palm.z < edge.z + 0.15 && palm.z > edge.z - 0.85
                        } else {
                            palm.z < edge.z + 0.15
                        };
                        if in_wall_z {
                            assert!(
                                palm.y > edge.y + 0.08,
                                "kind={kind} t={t} palm {palm_idx} clipped block: {palm:?} edge={edge:?}"
                            );
                        }
                    }

                    // 4. Feet and knees do not penetrate the solid wall face below `edge.y + 0.08`.
                    for (knee_idx, foot_idx) in [(12, 13), (15, 16)] {
                        let knee = world[knee_idx].w_axis.truncate();
                        let foot = world[foot_idx].w_axis.truncate();
                        let on_far_side = kind == 2 && foot.z <= edge.z - 0.85;
                        let planted_on_top = kind != 2 && foot.y >= edge.y && foot.z <= edge.z + 0.15;
                        if foot.y < edge.y + 0.08 && !on_far_side && !planted_on_top {
                            let min_z = if foot.y < edge.y {
                                edge.z + 0.20
                            } else {
                                edge.z + 0.155
                            };
                            assert!(
                                foot.z >= min_z,
                                "kind={kind} t={t} foot {foot_idx} penetrated wall: {foot:?} edge={edge:?}"
                            );
                        }
                        let knee_far_side = kind == 2 && knee.z <= edge.z - 0.85;
                        if knee.y < edge.y + 0.08 && !knee_far_side {
                            assert!(
                                knee.z >= edge.z + 0.16,
                                "kind={kind} t={t} knee {knee_idx} penetrated wall: {knee:?} edge={edge:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn motion_carries_the_hips_over_the_lip_only_after_loading_the_palms() {
        for kind in 1..=3 {
            let at = |t: f32| {
                let edge = Vec3::new(0., if kind == 3 { 2. } else { 1. }, -0.57);
                let m = BaseMotion {
                    ledge: Some(edge),
                    ..approach(kind, t)
                };
                articulate(m, None, Some(Vec3::X))
            };
            let start = at(0.);
            let load = at(if kind == 3 { 0.09 } else { 0.14 });
            assert!(load[4].w_axis.y < start[4].w_axis.y - 0.08);
            let held = at(0.36);
            if kind == 3 {
                assert!(held[2].w_axis.y < 2.);
            } else {
                assert!(held[4].w_axis.y < 1.26);
            }
            for i in [7, 10] {
                let movement = held[i].w_axis.distance(at(0.23)[i].w_axis);
                if i == 7 && kind != 3 {
                    assert!(held[i].w_axis.distance(held[10].w_axis) > 0.65);
                } else {
                    assert!(movement < 0.0001);
                }
            }
            if kind != 2 {
                let t = if kind == 3 { 0.75 } else { 0.62 };
                let first = at(t);
                let top = if kind == 3 { 2. } else { 1. };
                assert!((first[13].w_axis.y - top - 0.016).abs() < 0.01);
                assert!(first[16].w_axis.y < top - 0.06);
            } else {
                let pass = at(0.53);
                assert!(pass[4].w_axis.y < 1.47);
                assert!(pass[13].w_axis.y > 1.08 && pass[16].w_axis.y > 1.08);
                assert!(at(0.89)[4].w_axis.y < 0.62);
            }
        }
    }

    #[test]
    fn contact_pose_is_independent_of_tick_size_and_root_lift() {
        for kind in 1..=3 {
            let delta = Vec3::new(0.02, 0.28, -0.09);
            for t in [0.24, 0.42, 0.56, 0.71] {
                let p = approach(kind, t);
                let q = BaseMotion {
                    ledge: p.ledge.map(|l| l - delta),
                    ..p
                };
                let a = articulate(p, None, Some(Vec3::X));
                let b = articulate(q, None, Some(Vec3::X));
                for i in [2, 4, 7, 10, 13, 16] {
                    assert!(
                        a[i].w_axis
                            .truncate()
                            .distance(b[i].w_axis.truncate() + delta)
                            < 0.001
                    );
                }
            }
        }
    }

    #[test]
    fn third_person_over_lip_blends_smoothly_to_body_when_walking_past_ledge() {
        for kind in 1..=3 {
            let mut prev_z: Option<f32> = None;
            for step in 0..=40 {
                let past = step as f32 * 0.08;
                let p = BaseMotion {
                    climbing: true,
                    parkour_kind: kind,
                    progress: 0.72,
                    ledge: Some(Vec3::new(0., 0., -0.4 + past)),
                    ..Default::default()
                };
                let body = articulate(p, None, Some(Vec3::X));
                let z = body[2].w_axis.z;
                assert!(z.is_finite());
                if let Some(last) = prev_z {
                    assert!(
                        (z - last).abs() < 0.16,
                        "kind={kind} step={step} past={past} jumped from {last} to {z}"
                    );
                }
                prev_z = Some(z);
            }
            // Once well past the lip, the rendered torso matches the normal standing root.
            let steady = BaseMotion::default().solve(None);
            let far = BaseMotion {
                climbing: true,
                parkour_kind: kind,
                progress: 0.72,
                ledge: Some(Vec3::new(0., 0., 2.4)),
                ..Default::default()
            };
            let body = articulate(far, None, Some(Vec3::X));
            assert!(
                (body[2].w_axis.z - steady[2].w_axis.z).abs() < 0.001,
                "kind={kind} far torso z={} steady={}",
                body[2].w_axis.z,
                steady[2].w_axis.z
            );
        }
    }

    #[test]
    fn raised_limb_antipode_stays_finite_without_bowtie_flip() {
        // High-raised leg near +Y antipode must produce smooth unit quaternions with no NaN or twist snap.
        let raised = crate::body_pose::Limb {
            root: Vec3::ZERO,
            mid: Vec3::new(0.0, 0.374, -0.01),
            tip: Vec3::new(0.0, 0.374, -0.384),
        };
        let rots = raised.rotations();
        for q in rots {
            assert!(q.is_finite() && (q.length() - 1.0).abs() < 1e-4);
        }
        assert!(rots[0].dot(rots[2]) > 0.0, "upper/lower rotations must share hemisphere");
    }
}
