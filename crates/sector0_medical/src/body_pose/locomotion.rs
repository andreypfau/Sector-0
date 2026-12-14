//! Shared articulation for the player's movement. Feet remain in the
//! independent movement envelope. Contacts are in avatar coordinates.
use super::{BaseMotion, Frames, ease, frame, limb, plant_palms, supported_limb};
use glam::{Mat4, Quat, Vec3};

#[derive(Clone, Copy, Debug)]
pub struct Turn {
    pub progress: f32,
    pub prone: bool,
    pub rotation: Quat,
}
impl Turn {
    pub fn from_local(progress: f32, prone: bool, side: f32, forward: f32) -> Self {
        let angle = std::f32::consts::TAU * ease(progress);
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
    let rotate = r.rotation;
    let center = Vec3::Y * if r.prone { 0.24 } else { 0.68 };
    for (orig, goal) in body.iter_mut().zip(curled) {
        let at = orig.w_axis.truncate().lerp(goal.w_axis.truncate(), tuck);
        let q = Quat::from_mat4(orig).slerp(Quat::from_mat4(&goal), tuck);
        *orig = frame(center + rotate * (at - center), rotate * q);
    }
    frame(center - rotate * center, rotate)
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
        fit_segments(&mut body);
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
