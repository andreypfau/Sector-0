//! Temporary loss of balance and return to a standing pose.
use super::{BaseMotion, Frames as Palette, fall::Body, frame, limb, solve_two_bone_ik};
use glam::{Mat4, Quat, Vec3};
use std::f32::consts::PI;

#[derive(Default)]
pub struct Balance(Option<Box<Motion>>);

struct Motion {
    body: Body,
    recovery: Option<(Palette, f32)>,
}

impl Balance {
    pub fn active(&self) -> bool {
        self.0.is_some()
    }

    pub fn palette(&self, yaw: f32, slim: bool) -> Option<Box<Palette>> {
        let m = self.0.as_ref()?;
        Some(match m.recovery {
            Some((from, k)) => recovery(from, k, yaw, slim),
            None => Box::new(m.body.palette()),
        })
    }

    /// Construct the starting pose once. Resuming a fall during recovery
    /// keeps the current joints and only applies the new impulse.
    pub fn advance(
        &mut self,
        state: (u8, Vec3),
        yaw: f32,
        slim: bool,
        dt: f32,
        start: impl FnOnce() -> Body,
        step: impl FnOnce(&mut Body, f32),
    ) {
        let (phase, impulse) = state;
        let dt = dt.clamp(0., 0.1);
        if phase == 1 {
            if let Some(m) = self.0.as_mut() {
                if let Some((from, k)) = m.recovery.take() {
                    m.body.resume_at(&recovery(from, k, yaw, slim));
                    if impulse.is_finite() {
                        m.body.kick(impulse);
                    }
                }
            } else {
                let mut body = start();
                body.follow_server_root(false);
                self.0 = Some(Box::new(Motion {
                    body,
                    recovery: None,
                }));
            }
            if let Some(m) = self.0.as_mut() {
                step(&mut m.body, dt);
            }
        } else if let Some(m) = self.0.as_mut() {
            let (_, k) = m.recovery.get_or_insert_with(|| (m.body.palette(), 0.));
            // Match the server's 1.1 s rise. If healing skipped the rise
            // message, leave the last pose smoothly instead of snapping.
            *k = (*k + dt / if phase == 2 { 1.1 } else { 0.35 }).min(1.);
            if *k >= 1. && phase != 2 {
                self.0 = None;
            }
        }
    }
}

pub fn recovery(from: Palette, k: f32, yaw: f32, slim: bool) -> Box<Palette> {
    let p = BaseMotion {
        slim,
        crouch: (k * PI).sin(),
        ..Default::default()
    };
    if k <= 0. {
        return Box::new(from);
    }
    let mut to = p.solve(None).map(|m| Mat4::from_rotation_y(yaw) * m);
    if k >= 1. {
        return Box::new(to);
    }
    let t = k * k * (3. - 2. * k);
    let at = |b: &Palette, i: usize| b[i].w_axis.truncate();
    let base = Quat::from_rotation_y(yaw);
    let goal = to;
    let blend = |i: usize| Quat::from_mat4(&from[i]).slerp(Quat::from_mat4(&goal[i]), t);
    let pelvis = at(&from, 4).lerp(at(&goal, 4), t);
    // Keep the spine and head rigid. Interpolating all ring centres
    // independently shortens the torso halfway through a quarter turn.
    let spine = blend(2);
    let neck = pelvis + spine * Vec3::Y * 0.75;
    let head = blend(0);
    let mid = neck + head * Vec3::Y * (0.235 - 0.02 * t);
    to[0] = frame(mid + head * Vec3::Y * 0.25, head);
    to[1] = frame(mid - head * Vec3::Y * 0.25, head);
    to[2] = frame(neck, spine);
    to[3] = frame(pelvis.lerp(neck, 0.5), spine);
    to[4] = frame(pelvis, blend(4));
    let transverse = Quat::from_mat4(&from[2]).slerp(base, t);
    for (i, side) in [(5, 1.), (8, -1.), (11, 1.), (14, -1.)] {
        let leg = i >= 11;
        let root = if leg { pelvis } else { neck }
            + transverse
                * Vec3::X
                * side
                * if leg {
                    0.125
                } else if slim {
                    0.344
                } else {
                    0.375
                };
        let delay = if leg { 0.10 } else { 0. };
        let f = ((k - delay) / (1. - delay)).clamp(0., 1.);
        let f = f * f * (3. - 2. * f);
        let mut end = at(&from, i + 2).lerp(at(&goal, i + 2), f);
        let mut pole = at(&from, i + 1).lerp(at(&goal, i + 1), f);
        let arc = (PI * f).sin();
        if leg {
            pole += base * Vec3::new(side * 0.10, 0.18, -0.36) * arc;
            end.y += 0.038 * arc;
        } else {
            // Brace on the floor before releasing the hands to the sides.
            end.y = (end.y - 0.33 * arc).max(0.135);
            end += base * Vec3::new(side * 0.10, 0., -0.16) * arc;
            pole += base * Vec3::new(side * 0.30, 0.07, 0.12) * arc;
        }
        let delta = end - root;
        end = root + delta.normalize_or(Vec3::NEG_Y) * delta.length().clamp(0.13, 0.745);
        let joint = solve_two_bone_ik(root, end, pole, 0.375, 0.375);
        let local = transverse.inverse();
        let rings = limb(local * root, local * joint, local * end);
        for (dst, m) in to[i..i + 3].iter_mut().zip(rings) {
            *dst = Mat4::from_quat(transverse) * m;
        }
        if leg {
            let boot = Quat::from_mat4(&to[i + 2]).slerp(base, t);
            to[i + 2] = frame(end, boot);
        }
    }
    Box::new(to)
}
