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

#[derive(Clone, Copy, Debug)]
pub struct Turn {
    pub progress: f32,
    pub prone: bool,
    pub rotation: Quat,
}
impl Turn {
    pub fn from_local(progress: f32, prone: bool, side: f32, forward: f32) -> Self {
        // On foot the shoulder drops before the body turns and a foot finds
        // the ground before the final rise. Keep prone lateral rolls broad.
        let u = if prone {
            progress
        } else {
            (progress - 0.05) / 0.90
        };
        let q = ease(u);
        let phase = if prone {
            q
        } else {
            // Let the shoulder enter the turn before the hips, then spread
            // the rotation over the full interval instead of snapping at 50%.
            let ramp = 0.17;
            let x = u.clamp(0., 1.);
            let v = x.min(1. - x);
            let d = if v < ramp {
                v * v / (2. * ramp)
            } else {
                v - ramp * 0.5
            };
            let turn = d / (1. - ramp);
            if x < 0.5 { turn } else { 1. - turn }
        };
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

/// Head stabilization for the eye pass. The full turn remains on the world
/// avatar. Follow the leading shoulder, counter-tilt on release and settle.
/// Returns pitch, roll (radians) and eye-height offset in avatar coordinates.
pub fn roll_view(
    t: f32,
    prone: bool,
    crouching: bool,
    lateral: bool,
    left: bool,
) -> (f32, f32, f32) {
    let dive = ease(t / 0.38) * ease((1. - t) / 0.54);
    let rise = ease((t - 0.51) / 0.25) * ease((1. - t) / 0.24);
    let side = if left { 1. } else { -1. };
    let bank = ease(t / 0.34) * ease((0.79 - t) / 0.46) - 0.25 * rise;
    if prone {
        return (-0.075 * dive, side * 0.24 * bank, 0.09 * dive);
    }
    let pitch = if lateral { -0.19 } else { -0.32 };
    let roll = if lateral { 0.48 } else { 0.215 };
    (
        pitch * dive + 0.04 * rise,
        side * roll * bank,
        if crouching { -0.52 } else { -0.79 } * dive,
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
        let (_, _, dip) = roll_view(r.progress, r.prone, base.crouch > 0.5, false, false);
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
    let flat = Quat::from_rotation_arc(Vec3::X, span);
    for (side, start) in [(1., 5), (-1., 8)] {
        let Some([a, b, c]) = body.get_mut(start..start + 3) else {
            continue;
        };
        let root = a.w_axis.truncate();
        let recovery = ease((t - 0.38) / 0.31);
        let phase = ease((t - 0.1) / 0.37) * ease((0.98 - t) / 0.41);
        let free = if turn.is_some() {
            Vec3::new(
                side * (0.26 - 0.11 * phase),
                eye - 0.34 + (0.048 + 0.04 * side) * phase,
                -0.41 - 0.065 * side * phase - 0.062 * recovery,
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
            .lerp(edge + span * side * 0.28, support);
        let w = brace.max(support);
        let pole = b
            .w_axis
            .truncate()
            .lerp(root + Vec3::new(0.46 * side, -0.47, 0.28), w);
        let arm = supported_limb(root, target, pole, 0.14);
        [*a, *b, *c] = limb(root, arm.mid, arm.tip);
        *c = frame(arm.tip, Quat::from_mat4(c).slerp(flat, support));
    }
    body
}

// Ledge-space motion. These waypoints describe the visible skeleton relative
// to the palms, independent of how fast the collision box has cleared the lip.
// Each row holds time, hips (height, advance), lean, right and left sole
// (height, advance). The first 15 cm of the surface are the palm rest.
type Key = [f32; 8];
#[rustfmt::skip]
const STEP: &[Key] = &[
    [0.00, 0.757, 0.00, 0.09, 0.016, 0.00, 0.016, 0.00],
    [0.17, 0.63, -0.02, 0.66, 0.016, 0.00, 0.016, 0.00],
    [0.26, 0.72, 0.01, 0.78, 0.14,  0.10, 0.016, 0.00],
    [0.39, 1.03, 0.06, 0.95, 0.67,  0.20, 0.33, -0.07],
    [0.51, 1.31, 0.15, 1.12, 1.10,  0.34, 0.61, -0.09],
    [0.62, 1.46, 0.36, 1.03, 1.016, 0.65, 0.82,  0.07],
    [0.74, 1.52, 0.62, 0.80, 1.016, 0.65, 1.13,  0.30],
    [0.88, 1.67, 0.85, 0.40, 1.016, 0.65, 1.16,  0.79],
    [1.00, 1.757,0.98, 0.09, 1.016, 0.98, 1.016, 0.98],
];
#[rustfmt::skip]
const PULL: &[Key] = &[
    [0.00, 0.757, 0.00, 0.09, 0.016, 0.00, 0.016, 0.00],
    [0.09, 0.61, -0.05, 0.36, 0.016, 0.00, 0.016, 0.00],
    [0.19, 0.96, -0.02, 0.16, 0.51,  0.17, 0.25, -0.03],
    [0.27, 1.10, -0.01, 0.18, 0.69,  0.23, 0.39, -0.07],
    [0.36, 1.21, -0.03, 0.21, 0.69,  0.23, 0.55, -0.14],
    [0.46, 1.61, -0.04, 0.53, 1.02,  0.24, 0.95, -0.13],
    [0.56, 1.96, 0.07, 0.96, 1.55,  0.20, 1.25, -0.05],
    [0.66, 2.26, 0.14, 1.12, 2.11,  0.32, 1.56, -0.03],
    [0.75, 2.44, 0.38, 1.01, 2.016, 0.66, 1.87,  0.12],
    [0.84, 2.52, 0.68, 0.78, 2.016, 0.66, 2.15,  0.41],
    [0.94, 2.70, 0.94, 0.28, 2.016, 0.75, 2.09,  0.96],
    [1.00, 2.757,1.01, 0.09, 2.016, 1.01, 2.016, 1.01],
];
#[rustfmt::skip]
const PASS: &[Key] = &[
    [0.00, 0.757, 0.00, 0.09, 0.016, 0.00, 0.016, 0.00],
    [0.13, 0.62, -0.01, 0.62, 0.016, 0.00, 0.016, 0.00],
    [0.22, 0.76, 0.06, 0.86, 0.30,  0.16, 0.016, 0.00],
    [0.34, 1.18, 0.19, 1.15, 1.11,  0.30, 0.60, -0.11],
    [0.43, 1.395, 0.38, 1.35, 1.23,  0.73, 1.09,  0.26],
    [0.54, 1.43, 0.83, 1.04, 1.17,  1.22, 1.13,  0.90],
    [0.65, 1.42, 1.32, 0.49, 1.16,  1.73, 1.12,  1.46],
    [0.73, 1.29, 1.62, 0.28, 0.86,  1.95, 1.02,  1.79],
    [0.85, 0.71, 1.96, 0.36, 0.016, 2.03, 0.25,  1.83],
    [0.91, 0.55, 2.09, 0.64, 0.016, 2.03, 0.016, 1.94],
    [1.00, 0.757,2.25, 0.09, 0.016, 2.25, 0.016, 2.25],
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
    let (start, end, fade) = match kind {
        2 => (0.16, 0.421, 0.14),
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
    let axis = Quat::from_rotation_arc(Vec3::X, span);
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
        ease((t - 0.18) / 0.255) * ease((0.82 - t) / 0.24)
    } else {
        0.
    };
    let pull = if kind == 3 {
        ease((t - 0.1) / 0.15) * ease((0.62 - t) / 0.22)
    } else {
        0.
    };
    let transfer = if kind != 2 {
        ease((t - 0.29) / 0.29) * ease((1. - t) / 0.29)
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
    let waist = place(0.10 * vault - 0.075 * pull + 0.065 * transfer, h, advance);
    let tilt = axis
        * Quat::from_euler(
            glam::EulerRot::YXZ,
            0.17 * vault,
            -lean,
            0.55 * vault + 0.045 * pull,
        );
    let mut neck = waist + tilt * Vec3::Y * 0.75;
    let mut rear = Vec3::ZERO;
    let eye_y = 1.62 - ledge_view(kind, t, edge.y).1;
    if let Some(vest) = eye {
        rear = Vec3::Z * (0.39 + 0.07 * p.sprint + if vest { 0.065 } else { 0. });
        // Keep the headless first-person collar behind the near plane.
        let up = eye_y - 0.31;
        let collar = Vec3::new(0.035 * transfer, up, 0.105);
        neck = collar;
    }
    if w <= 0. {
        *body = steady;
        for m in body {
            m.w_axis += rear.extend(0.);
        }
        return true;
    }
    let neck = (base(2) + rear).lerp(neck, w);
    let trunk = Quat::from_mat4(&steady[2]).slerp(tilt, w);
    let belt = neck - trunk * Vec3::Y * 0.75;
    body[2] = frame(neck, trunk);
    body[3] = frame(neck.lerp(belt, 0.5), trunk);
    body[4] = frame(
        belt,
        Quat::from_mat4(&steady[4]).slerp(Quat::IDENTITY.slerp(tilt, 0.48), w),
    );
    let look = Quat::from_mat4(&steady[0]).slerp(
        axis * Quat::from_rotation_x(0.30 * pull - 0.30 * transfer - 0.22 * vault),
        w,
    );
    let center = neck + Vec3::Y * 0.215;
    body[0] = frame(center + look * Vec3::Y * 0.25, look);
    body[1] = frame(center - look * Vec3::Y * 0.25, look);
    for (side, a, l, foot_y, foot_d) in
        [(1., 5, 11, right_y, right_d), (-1., 8, 14, left_y, left_d)]
    {
        let hip = belt + (base(l) - base(4)).lerp(span * side * 0.125, w);
        let through = ease((t - 0.12) / 0.28) * ease((0.79 - t) / 0.22);
        let x = 0.135 * side + 0.50 * vault + 0.22 * through * side;
        let x = if kind == 2 && side < 0. {
            x - 0.43 * ease((t - 0.65) / 0.09) * ease((0.875 - t) / 0.105)
        } else {
            x
        };
        let lag = if kind == 2 {
            1. - ease((t - 0.48) / 0.23)
        } else {
            1.
        };
        let target = place(x, foot_y, foot_d) + rear * lag;
        let raw = (base(l + 2) + rear).lerp(target, w);
        let goal = hip + (raw - hip).clamp_length_max(0.75 - 0.004 * w);
        let wall =
            ease((top + 0.18 - foot_y) / 0.46) * ease((t - 0.09) / 0.15) * ease((0.62 - t) / 0.19);
        let pole = hip
            + axis
                * Vec3::new(
                    side * (0.13 + 0.54 * w + 1.6 * wall) + 0.48 * vault,
                    0.42 * w,
                    -1.,
                );
        let leg = supported_limb(hip, goal, pole, -4.);
        [body[l], body[l + 1], body[l + 2]] = limb(hip, leg.mid, leg.tip);
        let flat = 1. - ease((foot_y - 0.016).abs() / 0.29);
        let ankle = (foot_y - 0.016)
            .max(0.)
            .min((foot_y - top - 0.016).abs())
            .min(0.38);
        body[l + 2] = frame(leg.tip, axis * Quat::from_rotation_x(ankle * (1. - flat)));
        let grip = support_phase(kind, t, side);
        let palm = edge + span * side * 0.28;
        let shoulder = neck + span * side * if p.slim { 0.344 } else { 0.375 };
        let root = (base(a) + rear).lerp(shoulder, w);
        let root = root.lerp(palm + (root - palm).clamp_length_max(0.735), grip);
        let follow = if eye.is_some() {
            Vec3::new(side * 0.285, eye_y - 0.36 + side * 0.06, -0.45)
        } else {
            root + axis * Vec3::new(side * 0.12, -0.48 + 0.08 * side, -0.29)
        };
        let free = (base(a + 2) + rear).lerp(follow, w);
        let target = free.lerp(palm, grip);
        let pole = (base(a + 1) + rear).lerp(root + axis * Vec3::new(side * 0.85, 0.04, 0.41), w);
        let arm = supported_limb(root, target, pole, -4.);
        [body[a], body[a + 1], body[a + 2]] = limb(root, arm.mid, arm.tip);
        body[a + 2] = frame(arm.tip, Quat::from_mat4(&steady[a + 2]).slerp(axis, grip));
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
        for i in [7, 10] {
            assert!(high[i].w_axis.distance(low[i].w_axis) < 0.001);
        }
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
                        assert!(eye[id].w_axis.distance(world[id].w_axis) < 0.0001);
                        assert!(
                            eye[id]
                                .w_axis
                                .truncate()
                                .distance(edge + Vec3::X * side * 0.28)
                                < 0.0001
                        );
                        assert!(eye[id].y_axis.y > 0.999);
                    }
                }
            }
        }
    }

    #[test]
    fn roll_keeps_a_visible_guard_and_a_level_horizon_at_both_ends() {
        for slim in [false, true] {
            let p = BaseMotion {
                slim,
                ..Default::default()
            };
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
                assert!((q * Vec3::Y).y > 0.85);
                if step == 0 || step == 120 {
                    assert!(pitch.abs() + bank.abs() + dip.abs() < 0.0001);
                }
                if (36..=75).contains(&step) {
                    for idx in [7, 10] {
                        let at =
                            q.inverse() * (eye[idx].w_axis.truncate() - Vec3::Y * (1.62 + dip));
                        let half = -at.z * 35_f32.to_radians().tan();
                        assert!(
                            at.y.abs() < half && at.x.abs() < half * 1.77,
                            "{idx} t={t} {at:?}"
                        );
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
                assert!(held[i].w_axis.distance(at(0.23)[i].w_axis) < 0.0001);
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
}
