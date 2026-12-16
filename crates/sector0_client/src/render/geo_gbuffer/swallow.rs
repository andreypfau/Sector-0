//! One-shot cosmetic clip for a small wooden toy. Body and toy share a clock.
//! Input seconds, model space (+Y up, -Z forward). The caller supplies world
//! translation and facing once. There is no simulation, input or network code.
pub(crate) mod demo;

use glam::{EulerRot, Mat4, Quat, Vec3};
use sector0_medical::body_pose::{Frames, frame, limb, solve_two_bone_ik};

pub const FREE_LEFT: f32 = 0.62;
pub const RELEASE: f32 = 1.90;
pub const END: f32 = 4.65;
pub const SUPPORT: Vec3 = Vec3::new(-8. / 32., 2.5 / 32., 0.);

#[derive(Clone, Copy)]
pub struct Pose {
    pub body: Frames,
    pub toy: Mat4,
    /// Eye pose for preview, replaces the camera in the standalone viewer.
    pub eye: Mat4,
}

fn smooth(t: f32, a: f32, b: f32) -> f32 {
    let u = ((t - a) / (b - a)).clamp(0., 1.);
    u * u * (3. - 2. * u)
}

// Hermite handles have units per second, so changing the sampling frequency
// never changes the motion. End points can have non-zero matching tangents.
type Key = (f32, [f32; 3], [f32; 3]);
fn path(s: f32, keys: &[Key]) -> Vec3 {
    for pair in keys.windows(2) {
        let [(t0, p0, d0), (t1, p1, d1)] = pair else {
            continue;
        };
        if s <= *t1 {
            let dt = t1 - t0;
            let u = ((s - t0) / dt).clamp(0., 1.);
            return Vec3::from_array(*p0).lerp((*p1).into(), u * u * (3. - 2. * u))
                + (Vec3::from_array(*d0) * (1. - u) - Vec3::from_array(*d1) * u)
                    * dt
                    * u
                    * (1. - u);
        }
    }
    keys.last().map_or(Vec3::ZERO, |k| k.1.into())
}
const STILL: [f32; 3] = [0.; 3];
fn turn(a: Vec3) -> Quat {
    Quat::from_euler(EulerRot::YXZ, a.x, a.y, a.z)
}

fn glider(t: f32) -> Mat4 {
    // All keys, including the first sample in free flight, belong to the same
    // curve. The hands follow the prop until their respective departure.
    let p = path(
        t,
        &[
            (0., [0.104, 1.235, -0.581], STILL),
            (0.33, [0.099, 1.227, -0.575], [0.0, 0.008, -0.01]),
            (FREE_LEFT, [0.121, 1.25, -0.585], [0.19, 0.22, 0.035]),
            (0.95, [0.356, 1.278, -0.546], [1.0, 0.00, 0.21]),
            (1.35, [0.717, 1.224, -0.411], [0.62, -0.21, 0.34]),
            (1.55, [0.812, 1.207, -0.379], [0.15, 0.0, 0.05]),
            (1.70, [0.758, 1.252, -0.506], [-0.71, 0.65, -1.67]),
            (1.82, [0.595, 1.337, -0.717], [-2.2, 1.43, -2.48]),
            (RELEASE, [0.394, 1.47, -0.918], [-1.85, 2.31, -3.86]),
            (2.18, [0.084, 2.045, -2.189], [-0.62, 1.77, -5.03]),
            (2.85, [-0.049, 2.979, -5.450], [0.27, 1.02, -4.65]),
            (3.53, [0.596, 3.639, -8.417], [1.89, 0.76, -3.98]),
            (4.22, [2.501, 3.955, -10.704], [3.58, 0.041, -2.39]),
            (END, [4.189, 3.892, -11.488], [4.12, -0.33, -1.27]),
        ],
    );
    let angles = path(
        t,
        &[
            (0., [0.061, -0.119, 0.046], STILL),
            (0.46, [0.089, -0.108, 0.068], [0.083, 0.019, 0.074]),
            (0.86, [0.035, -0.012, 0.111], [-0.45, 0.044, 0.013]),
            (1.35, [-0.105, 0.002, 0.112], [-0.16, 0.025, 0.068]),
            (1.55, [-0.128, -0.045, 0.119], [0.0, 0.038, -0.03]),
            (1.74, [0.03, -0.08, 0.089], [1.14, 0.55, -0.83]),
            (RELEASE, [0.201, 0.146, -0.119], [0.55, 0.15, -0.26]),
            (2.24, [0.074, 0.227, -0.025], [-0.35, -0.33, 0.70]),
            (2.67, [-0.023, 0.116, 0.112], [-0.26, -0.23, -0.43]),
            (3.19, [-0.244, 0.179, -0.304], [-0.74, -0.16, -0.74]),
            (3.84, [-0.738, 0.075, -0.473], [-0.71, -0.13, 0.15]),
            (END, [-1.23, -0.068, -0.148], [-0.42, 0.05, 0.26]),
        ],
    );
    frame(p, turn(angles))
}

fn arm(root: Vec3, goal: Vec3, hint: Vec3) -> [Mat4; 3] {
    let delta = goal - root;
    // Keep a little elbow flex even at the end of the follow-through.
    let extra = (delta.length() - 0.724).max(0.);
    let tip = root + delta.clamp_length_max(0.724 + 0.020 * extra / (extra + 0.020));
    let mid = solve_two_bone_ik(root, tip, root + hint, 0.375, 0.375);
    limb(root, mid, tip)
}

// Twist the cuff about the forearm, so its upper edge contacts the wood.
// A small overlap consumes the extra skin layer, including the slim variant.
fn carrying(root: Vec3, contact: Vec3, q: Quat, pole: Vec3, free: Vec3, w: f32) -> [Mat4; 3] {
    if w <= 0. {
        return arm(root, free, pole);
    }
    let n = q * Vec3::Y;
    let mut goal = contact - n * 0.106;
    for _ in 0..5 {
        let chain = arm(root, goal, pole);
        let f = -chain[2].y_axis.truncate();
        let top = (n - f * f.dot(n)).normalize_or(Vec3::Y);
        goal = contact - top * 0.123 + f * 0.019;
    }
    let mut a = arm(root, free.lerp(goal, w), pole);
    let p = a[2].w_axis.truncate();
    let f = -a[2].y_axis.truncate();
    let x = f.cross(n).normalize_or(Vec3::X);
    let top = x.cross(f);
    let grip = Quat::from_mat4(&Mat4::from_cols(
        x.extend(0.),
        (-f).extend(0.),
        (-top).extend(0.),
        p.extend(1.),
    ));
    a[2] = frame(p, Quat::from_mat4(&a[2]).slerp(grip, w));
    a
}

pub fn sample(seconds: f32, slim: bool) -> Pose {
    let t = if seconds.is_finite() {
        seconds.clamp(0., END)
    } else {
        0.
    };
    let toy = glider(t);
    let shift = smooth(t, 0.60, 1.56);
    let step = smooth(t, 1.32, 1.82);
    let drive = smooth(t, 1.50, 2.045);
    let settle = smooth(t, 2.12, 3.04);
    let breathe = 0.005 * (t * 3.4).sin();
    let pelvis = path(
        t,
        &[
            (0., [0., 0.726, 0.], STILL),
            (0.62, [0., 0.727, -0.008], STILL),
            (1.18, [0.052, 0.703, 0.038], [0.10, -0.061, 0.061]),
            (1.50, [0.087, 0.679, 0.058], [0.01, 0.004, -0.028]),
            (1.74, [0.044, 0.681, -0.029], [-0.35, 0.16, -0.63]),
            (2.05, [-0.049, 0.703, -0.171], [-0.023, -0.082, -0.112]),
            (2.32, [-0.054, 0.687, -0.174], [0.049, 0.023, 0.034]),
            (2.96, [-0.015, 0.713, -0.124], STILL),
            (END, [-0.012, 0.716, -0.12], STILL),
        ],
    );
    let r = turn(path(
        t,
        &[
            (0., [-0.095, -0.057, 0.012], STILL),
            (0.53, [-0.091, -0.062, 0.018], [-0.04, 0.01, 0.009]),
            (1.15, [-0.31, -0.039, -0.042], [-0.71, -0.082, -0.16]),
            (1.5, [-0.428, -0.098, -0.087], [0.01, -0.055, 0.04]),
            (1.75, [-0.215, -0.124, 0.015], [3.07, -0.26, 0.64]),
            (2.01, [0.532, -0.199, 0.109], [0.34, -0.095, -0.02]),
            (2.27, [0.465, -0.188, 0.067], [-0.55, 0.12, -0.209]),
            (2.99, [0.092, -0.057, 0.009], [-0.28, 0.053, 0.017]),
            (END, [-0.197, -0.041, 0.009], [-0.08, -0.013, 0.01]),
        ],
    ));
    let hips = Quat::from_rotation_y(-0.18 * shift + 0.42 * drive - 0.21 * settle);
    let neck = pelvis + r * Vec3::Y * (0.75 + breathe);
    let look = path(
        t,
        &[
            (0., [-0.049, -0.333, 0.0], STILL),
            (0.42, [-0.051, -0.337, 0.003], STILL),
            (1.05, [-0.256, -0.214, -0.023], [-0.39, 0.01, -0.05]),
            (1.49, [-0.395, -0.256, -0.043], [0.042, -0.005, 0.018]),
            (1.81, [-0.152, -0.127, 0.002], [0.81, 0.74, 0.08]),
            (2.22, [0.027, 0.163, 0.023], [0.0, 0.32, -0.012]),
            (2.54, [0.018, 0.189, 0.004], [-0.04, -0.014, -0.036]),
            (3.2, [-0.034, 0.203, 0.0], [-0.123, -0.078, 0.0]),
            (END, [-0.348, 0.129, -0.011], [-0.218, -0.039, 0.0]),
        ],
    );
    let head = turn(look + Vec3::Y * 0.095 * (1. - smooth(t, 0.65, 1.32)));
    let collar = neck + Vec3::new(-0.016, -0.021, 0.004);
    let mut body = [Mat4::IDENTITY; 17];
    body[0] = frame(collar + head * Vec3::Y * 0.5, head);
    body[1] = frame(collar, head);
    body[2] = frame(neck, r);
    body[3] = frame(pelvis.lerp(neck, 0.5), hips.slerp(r, 0.78));
    body[4] = frame(pelvis, hips);
    let reach = if slim { 0.344 } else { 0.375 };
    let right = neck + r * Vec3::X * reach;
    let left = neck - r * Vec3::X * reach;
    let pole_r = Vec3::new(0.3 - 0.09 * shift + 0.09 * drive, -1., 0.48 - 0.29 * drive);
    let pole_l = Vec3::new(-0.60, -1., 0.31);
    let free_l = path(
        t,
        &[
            (FREE_LEFT, [-0.143, 1.132, -0.583], [0., -0.56, 0.02]),
            (0.91, [-0.349, 0.999, -0.527], [-0.77, -0.30, 0.26]),
            (1.50, [-0.494, 0.970, -0.486], [0.01, 0.062, -0.042]),
            (1.83, [-0.501, 0.92, -0.333], [0.14, -0.29, 1.15]),
            (2.12, [-0.432, 0.802, 0.065], [0.03, -0.072, 0.67]),
            (2.37, [-0.455, 0.811, 0.099], [-0.041, 0.014, -0.295]),
            (2.97, [-0.436, 0.783, -0.19], [0.076, 0.03, -0.168]),
            (3.50, [-0.395, 0.79, -0.204], [0.02, 0., 0.029]),
            (END, [-0.392, 0.793, -0.236], STILL),
        ],
    );
    let free_r = path(
        t,
        &[
            (RELEASE, [0.391, 1.301, -0.922], [-2.17, 1.91, -2.47]),
            (2.043, [0.071, 1.543, -1.118], [-1.39, 0.68, -0.13]),
            (2.24, [-0.042, 1.444, -1.031], [0.067, -1.036, 0.680]),
            (2.55, [0.127, 1.021, -0.692], [0.79, -1.105, 1.19]),
            (2.95, [0.406, 0.777, -0.253], [0.31, -0.16, 0.81]),
            (3.34, [0.443, 0.795, -0.083], [-0.041, 0.017, 0.004]),
            (3.82, [0.398, 0.805, -0.146], [-0.031, 0.0, 0.0]),
            (END, [0.393, 0.801, -0.111], STILL),
        ],
    );
    let rot = Quat::from_mat4(&toy);
    body[5..8].copy_from_slice(&carrying(
        right,
        toy.transform_point3(Vec3::Z * 0.042),
        rot,
        pole_r,
        free_r,
        1. - smooth(t, RELEASE, RELEASE + 0.083),
    ));
    body[8..11].copy_from_slice(&carrying(
        left,
        toy.transform_point3(SUPPORT),
        rot,
        pole_l,
        free_l,
        1. - smooth(t, FREE_LEFT, 0.797),
    ));
    for (side, i) in [(1., 11), (-1., 14)] {
        // A short weight transfer. Only the supporting toe stays planted.
        // Swing the other sole through free space before it takes the load.
        let (lift, pitch, back) = if side < 0. {
            let swing = 4. * step * (1. - step);
            let pitch = swing * (-0.37 + 0.56 * step);
            (0.092 * swing, pitch, -0.057 - 0.243 * step)
        } else {
            let heel = smooth(t, 1.76, 2.065) * (1. - smooth(t, 2.22, 2.74));
            let catch = smooth(t, 2.145, 2.675);
            let pitch = -0.32 * heel;
            let lift = -0.125 * pitch.sin() + 0.038 * 4. * catch * (1. - catch);
            (
                lift,
                pitch,
                0.085 - 0.07 * catch + 0.125 * (pitch.cos() - 1.),
            )
        };
        let foot = Vec3::new(
            side * (0.188 + if side < 0. { 0.044 * step } else { 0. }),
            lift,
            back,
        );
        let hip = pelvis + hips * Vec3::X * (side * 0.125);
        let leg = sector0_medical::body_pose::supported_limb(
            hip,
            foot,
            hip + Vec3::new(side * 0.43, 0., -1.),
            0.138,
        );
        let [a, b, _] = limb(hip, leg.mid, leg.tip);
        let c = frame(
            leg.tip,
            Quat::from_rotation_y(-0.14 * side) * Quat::from_rotation_x(pitch),
        );
        body[i..i + 3].copy_from_slice(&[a, b, c]);
    }
    let watch = smooth(t, 0.51, 1.62) * (1. - smooth(t, 1.51, 2.25));
    let view = turn(Vec3::new(
        look.x * 1.03 - 0.065 * (1. - drive) - 0.403 * watch,
        look.y * 1.08 - 0.198 * (1. - drive) - 0.137 * watch,
        look.z * 0.29,
    ));
    let eye = frame(
        neck.lerp(pelvis + Vec3::Y * 0.75, 0.35) + Vec3::new(0.054 * watch, 0.20, -0.087),
        view,
    );
    Pose { body, toy, eye }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pos(frame: Mat4) -> Vec3 {
        frame.w_axis.truncate()
    }
    fn palm(frame: Mat4) -> Vec3 {
        frame.transform_point3(Vec3::new(0., 0.019, -0.123))
    }
    #[test]
    fn both_cuffs_touch_the_wood_until_their_own_release() {
        for slim in [false, true] {
            for i in 0..=456 {
                let t = i as f32 / 240.;
                let p = sample(t, slim);
                let right = palm(p.body[7]).distance(p.toy.transform_point3(Vec3::Z * 0.042));
                assert!(right < 0.0005, "right {slim} {t} {right}");
                let left = palm(p.body[10]).distance(p.toy.transform_point3(SUPPORT));
                if t <= FREE_LEFT {
                    assert!(left < 0.0005, "left {slim} {t} {left}");
                }
                if t > 0.84 {
                    assert!(left > 0.13, "support still attached: {t}");
                }
            }
        }
    }
    #[test]
    fn bend_and_step_keep_solid_segments() {
        for slim in [true, false] {
            let mut last = sample(0., slim);
            for i in 0..=558 {
                let p = sample(i as f32 / 120., slim);
                for m in p.body.iter().chain([&p.eye, &p.toy]) {
                    assert!(m.is_finite() && (m.determinant() - 1.).abs() < 1e-4);
                }
                for j in [5, 6, 8, 9, 11, 12, 14, 15] {
                    let len = pos(p.body[j]).distance(pos(p.body[j + 1]));
                    assert!((len - 0.375).abs() < 0.00001);
                }
                for (a, b) in p.body.into_iter().zip(last.body) {
                    assert!(pos(a).distance(pos(b)) < 0.051);
                    assert!(Quat::from_mat4(&a).angle_between(Quat::from_mat4(&b)) < 0.125);
                }
                let sole = |m: Mat4| pos(m).y - 0.125 * m.z_axis.y.abs();
                let planted = sole(p.body[13]).min(sole(p.body[16]));
                assert!(planted.abs() < 0.001, "no support at {i}");
                if i == 188 {
                    assert!(sole(p.body[16]) > 0.060);
                }
                if i == 289 {
                    assert!(sole(p.body[13]) > 0.028);
                }
                assert!(pos(p.eye).distance(pos(last.eye)) < 0.014);
                last = p;
            }
        }
    }
    #[test]
    fn prop_position_and_velocity_do_not_jump_on_release() {
        let step = 1. / 1200.;
        let before = pos(sample(RELEASE - step, false).toy);
        let release = pos(sample(RELEASE, false).toy);
        let after = pos(sample(RELEASE + step, false).toy);
        assert!(((release - before) - (after - release)).length() / step < 0.06);
        for slim in [true, false] {
            let mut last = 0.;
            for i in 0..=30 {
                let p = sample(RELEASE + i as f32 / 120., slim);
                let sep = palm(p.body[7]).distance(p.toy.transform_point3(Vec3::Z * 0.042));
                assert!(sep >= last, "reattached {i} {sep} {last}");
                last = sep;
            }
            assert!(last > 0.5);
        }
    }
    #[test]
    fn clamped_time_and_deterministic_replay() {
        for t in [-3., f32::NAN, f32::INFINITY] {
            assert_eq!(sample(t, true).toy, sample(0., true).toy);
        }
        assert_eq!(sample(18., false).body, sample(END, false).body);
        for i in 0..=279 {
            let t = i as f32 / 60.;
            assert_eq!(sample(t, true).toy, sample(t, false).toy);
        }
    }
}
