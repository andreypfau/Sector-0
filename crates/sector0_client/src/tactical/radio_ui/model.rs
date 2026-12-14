//! Orthographic preview and picking share the baked in-game mesh and bone palette.

use super::{Control, Tuning, normalized};
use crate::geo_mesh::{BakedGeoMesh, bake_geo_model};
use crate::infantry::anim::MAX_WEAPON_BONES;
use bevy::math::Vec2;
use glam::{Mat4, Quat, Vec3};
use std::f32::consts::PI;
use std::path::Path;

pub(super) const PARTS: [(&str, Control); 8] = [
    ("btn_power_side", Control::Power),
    ("btn_ptt_side", Control::Ptt),
    ("btn_step_minus", Control::Minus),
    ("btn_step_plus", Control::Plus),
    ("btn_scan", Control::Scan),
    ("btn_squelch", Control::Squelch),
    ("knob_freq", Control::Frequency),
    ("knob_vol", Control::Volume),
];

#[derive(Debug)]
pub(super) struct Model {
    mesh: BakedGeoMesh,
    center: Vec3,
    height: f32,
    glass: [Vec3; 3],
    led: Vec3,
}

impl Model {
    pub(super) fn load(root: &Path) -> Option<Self> {
        let path = root.join("equipment/tactical_radio/tactical_radio.geo.json");
        let raw = std::fs::read_to_string(path).ok()?;
        let geo = sector0_data::geo::parse_geo_json(&raw).ok()?;
        let mesh = bake_geo_model(&geo, 32.);
        let bounds = |name: &str, include: bool| {
            let i = *mesh.bone_by_name.get(name)?;
            let (lo, hi) = mesh
                .vertices
                .iter()
                .filter(|v| (v.bone_idx as usize == i) == include)
                .map(|v| Vec3::from(v.pos))
                .fold(
                    (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
                    |(lo, hi), p| (lo.min(p), hi.max(p)),
                );
            (lo.is_finite() && hi.is_finite() && hi.y > lo.y).then_some((lo, hi))
        };
        let (body_min, body_max) = bounds("antenna", false)?;
        let (lo, hi) = bounds("screen_glass", true)?;
        let (led_lo, led_hi) = bounds("led_status", true)?;
        let inset = 0.02 / 32.;
        Some(Self {
            mesh,
            center: Vec3::Y * ((body_min.y + body_max.y) / 2.),
            height: body_max.y - body_min.y,
            glass: [
                Vec3::new(hi.x - inset, hi.y - inset, lo.z),
                Vec3::new(lo.x + inset, hi.y - inset, lo.z),
                Vec3::new(hi.x - inset, lo.y + inset, lo.z),
            ],
            led: Vec3::new((led_lo.x + led_hi.x) / 2., led_hi.y, (led_lo.z + led_hi.z) / 2.),
        })
    }

    fn control(&self, idx: usize) -> Option<Control> {
        let b = &self.mesh.bones.get(idx)?.name;
        PARTS.iter().find(|(name, _)| b == name).map(|p| p.1)
    }
}

fn step_button_spring(current: f32, target: f32, dt: f32) -> f32 {
    if !dt.is_finite() || dt <= 0. {
        return current.clamp(0., 1.);
    }
    let cur = current.clamp(0., 1.);
    let tgt = target.clamp(0., 1.);
    if tgt > cur {
        (cur + dt / 0.065).min(tgt)
    } else if tgt < cur {
        (cur - dt / 0.095).max(tgt)
    } else {
        cur
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Pose {
    pub model: Mat4,
    pub highlight: f32,
    pub dim: f32,
    knobs: Vec2,
    power_press: f32,
    ptt_press: f32,
    minus_press: f32,
    plus_press: f32,
    scan_press: f32,
    squelch_press: f32,
    minus_hold: f32,
    plus_hold: f32,
    scan_hold: f32,
    squelch_hold: f32,
    parallax: Vec2,
    roll_deg: f32,
    breath_deg: f32,
    antenna_deg: f32,
    antenna_vel: f32,
    prev_lift: f32,
    prev_yaw: f32,
    sway: f32,
}

impl Pose {
    pub(crate) fn projection(aspect: f32) -> Mat4 {
        Mat4::orthographic_rh(-aspect * 0.5, aspect * 0.5, -0.5, 0.5, 3., -3.)
    }

    pub(super) fn snap(&mut self, t: Tuning, ptt: bool) {
        self.knobs = Vec2::new(
            16. * PI * normalized(t.freq),
            (-135. + 270. * t.volume).to_radians(),
        );
        self.power_press = f32::from(t.power);
        self.ptt_press = f32::from(t.power && ptt);
        self.scan_press = if t.power && t.scanning { 0.68 } else { 0. };
        self.squelch_press = if t.power && t.squelch { 0.68 } else { 0. };
    }

    pub(super) fn place(
        &mut self,
        model: &Model,
        size: Vec2,
        left: bool,
        t: f32,
        orbit: Vec2,
        zoom: f32,
    ) {
        let side = if left { -1. } else { 1. };
        let pos = Vec3::new(0.349 * side * (1. - t), -0.332 + 0.192 * t, 0.);
        let yaw = -18. * side * (1. - t) + (-6. + orbit.x + self.parallax.x) * t;
        let pitch = (-10. * (1. - t) + (3. + orbit.y + self.parallax.y + self.breath_deg) * t)
            .clamp(-80., 80.);
        let roll = -8. * side * (1. - t) + self.roll_deg * t;
        let rot = Quat::from_rotation_x(pitch.to_radians())
            * Quat::from_rotation_y(PI + yaw.to_radians())
            * Quat::from_rotation_z(roll.to_radians());
        let scale = 0.58 * (0.561 + (zoom - 0.561) * t) / model.height;
        let scale = scale * (size.x / size.y).min(1.);
        self.dim = 0.56 * t;
        self.model = Mat4::from_scale_rotation_translation(
            Vec3::splat(scale),
            rot,
            pos - rot * model.center * scale,
        );
    }

    #[cfg(test)]
    pub(super) fn animate(&mut self, t: Tuning, ptt: bool, time: f32, dt: f32) {
        self.animate_with_motion(t, ptt, time, dt, 1., Vec2::ZERO, Vec2::ZERO, true);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn animate_with_motion(
        &mut self,
        t: Tuning,
        ptt: bool,
        time: f32,
        dt: f32,
        lift: f32,
        orbit: Vec2,
        cursor_norm: Vec2,
        orbiting: bool,
    ) {
        let dt = if dt.is_finite() {
            dt.clamp(0., 0.05)
        } else {
            0.016
        };
        let target = Vec2::new(
            16. * PI * normalized(t.freq),
            (-135. + 270. * t.volume).to_radians(),
        );
        let knob_k = 1. - (-dt / 0.035).exp();
        self.knobs = self.knobs.lerp(target, knob_k);

        let par_target = if orbiting {
            Vec2::ZERO
        } else {
            Vec2::new(cursor_norm.x.clamp(-1., 1.) * 5., -cursor_norm.y.clamp(-1., 1.) * 3.)
        };
        let par_k = 1. - (-dt / 0.08).exp();
        self.parallax = self.parallax.lerp(par_target, par_k);
        self.roll_deg = (time * 1.35).sin() * 0.65;
        self.breath_deg = (time * 1.85).cos() * 0.45;

        let total_yaw = (self.parallax.x + orbit.x) * lift;
        if dt > 1e-4 {
            let lift_vel = (lift - self.prev_lift) / dt;
            let yaw_vel = (total_yaw - self.prev_yaw) / dt;
            self.antenna_vel += (-lift_vel * 18. - yaw_vel * 0.22) * dt;
            let accel = -95. * self.antenna_deg - 7.5 * self.antenna_vel;
            self.antenna_vel += accel * dt;
            self.antenna_deg = (self.antenna_deg + self.antenna_vel * dt).clamp(-14., 14.);
        }
        self.prev_lift = lift;
        self.prev_yaw = total_yaw;
        self.sway = (self.antenna_deg + (time * 2.4).sin() * 1.15).to_radians();

        self.minus_hold = (self.minus_hold - dt).max(0.);
        self.plus_hold = (self.plus_hold - dt).max(0.);
        self.scan_hold = (self.scan_hold - dt).max(0.);
        self.squelch_hold = (self.squelch_hold - dt).max(0.);

        self.power_press = step_button_spring(self.power_press, f32::from(t.power), dt);
        self.ptt_press = step_button_spring(self.ptt_press, f32::from(t.power && ptt), dt);
        self.minus_press = step_button_spring(self.minus_press, f32::from(self.minus_hold > 0.), dt);
        self.plus_press = step_button_spring(self.plus_press, f32::from(self.plus_hold > 0.), dt);
        self.scan_press = step_button_spring(
            self.scan_press,
            if self.scan_hold > 0. {
                1.
            } else if t.power && t.scanning {
                0.68
            } else {
                0.
            },
            dt,
        );
        self.squelch_press = step_button_spring(
            self.squelch_press,
            if self.squelch_hold > 0. {
                1.
            } else if t.power && t.squelch {
                0.68
            } else {
                0.
            },
            dt,
        );
    }

    pub(super) fn press(&mut self, part: Control) {
        match part {
            Control::Minus => self.minus_hold = 0.065,
            Control::Plus => self.plus_hold = 0.065,
            Control::Scan => self.scan_hold = 0.065,
            Control::Squelch => self.squelch_hold = 0.065,
            _ => {}
        }
    }

    pub(super) fn hover(&mut self, model: &Model, part: Option<Control>) {
        self.highlight = PARTS
            .iter()
            .find(|p| Some(p.1) == part)
            .and_then(|(name, _)| model.mesh.bone_by_name.get(*name))
            .map_or(0., |i| (i + 1) as f32);
    }

    pub(crate) fn bones(&self, mesh: &BakedGeoMesh) -> [Mat4; MAX_WEAPON_BONES] {
        let mut mats = [Mat4::IDENTITY; MAX_WEAPON_BONES];
        let u = 1. / mesh.units_per_meter;
        for (mat, bone) in mats.iter_mut().zip(&mesh.bones) {
            let pivot = bone.pivot_m;
            let turn = |q: Quat| Mat4::from_rotation_translation(q, pivot - q * pivot);
            let front = |v| Mat4::from_translation(Vec3::Z * (0.07 * u * v));
            *mat = match bone.name.as_str() {
                "knob_freq" => turn(Quat::from_rotation_y(-self.knobs.x)),
                "knob_vol" => turn(Quat::from_rotation_y(-self.knobs.y)),
                "antenna" => turn(Quat::from_rotation_z(self.sway)),
                "btn_power_side" => {
                    Mat4::from_translation(Vec3::NEG_X * u * 0.12 * self.power_press)
                }
                "btn_ptt_side" => Mat4::from_translation(Vec3::X * u * 0.12 * self.ptt_press),
                "btn_step_minus" => front(self.minus_press),
                "btn_step_plus" => front(self.plus_press),
                "btn_scan" => front(self.scan_press),
                "btn_squelch" => front(self.squelch_press),
                _ => Mat4::IDENTITY,
            };
        }
        mats
    }

    fn screen(&self, p: Vec3, size: Vec2) -> Vec2 {
        let p = self.model.transform_point3(p);
        size * 0.5 + Vec2::new(p.x, -p.y) * size.y
    }

    pub(super) fn lcd(&self, model: &Model, size: Vec2) -> Option<[Vec2; 3]> {
        let [a, b, c] = model.glass.map(|p| self.screen(p, size));
        ((b - a).perp_dot(c - a) > 1.).then_some([a, b, c])
    }

    pub(super) fn led(&self, model: &Model, size: Vec2) -> Option<Vec2> {
        let p = self.screen(model.led, size);
        (self.nearest(model, size, p)? == *model.mesh.bone_by_name.get("led_status")?).then_some(p)
    }

    pub(super) fn pick(&self, model: &Model, size: Vec2, p: Vec2) -> Option<Control> {
        model.control(self.nearest(model, size, p)?)
    }

    // Orthographic projection makes barycentric depth affine. All triangles
    // participate, so an opaque casing in front of a button wins as on the GPU.
    fn nearest(&self, model: &Model, size: Vec2, p: Vec2) -> Option<usize> {
        let mesh = &model.mesh;
        let cursor =
            glam::Vec2::from_array(((p - size * 0.5) / Vec2::new(size.y, -size.y)).to_array());
        let matrices = self.bones(mesh).map(|mat| self.model * mat);
        let mut depth = f32::NEG_INFINITY;
        let mut hit = None;
        for triangle in mesh.indices.chunks_exact(3) {
            let &[a, b, c] = triangle else { continue };
            let Some(v) = mesh.vertices.get(a as usize) else {
                continue;
            };
            let id = v.bone_idx as usize;
            let Some(m) = matrices.get(id) else { continue };
            let a = m.transform_point3(v.pos.into());
            let Some(b) = mesh.vertices.get(b as usize) else {
                continue;
            };
            let Some(c) = mesh.vertices.get(c as usize) else {
                continue;
            };
            let u = m.transform_point3(b.pos.into()) - a;
            let v = m.transform_point3(c.pos.into()) - a;
            let det = u.truncate().perp_dot(v.truncate());
            if det.abs() < 1e-10 {
                continue;
            }
            let d = cursor - a.truncate();
            let x = d.perp_dot(v.truncate()) / det;
            let y = u.truncate().perp_dot(d) / det;
            if x < -1e-5 || y < -1e-5 || x + y > 1.00001 {
                continue;
            }
            let z = a.z + x * u.z + y * v.z;
            if z > depth {
                depth = z;
                hit = Some(id);
            }
        }
        hit
    }

    /// Find a visible point for automated pointer input, including side buttons.
    pub(super) fn button_position(&self, model: &Model, size: Vec2, part: Control) -> Option<Vec2> {
        let mesh = &model.mesh;
        let name = PARTS.iter().find(|p| p.1 == part)?.0;
        let id = *mesh.bone_by_name.get(name)?;
        let mat = *self.bones(mesh).get(id)?;
        let mut candidates = Vec::new();
        for tri in mesh.indices.chunks_exact(3) {
            let &[a, b, c] = tri else { continue };
            if mesh.vertices.get(a as usize)?.bone_idx as usize != id {
                continue;
            }
            let point = |i: u32| {
                Some(self.screen(
                    mat.transform_point3(mesh.vertices.get(i as usize)?.pos.into()),
                    size,
                ))
            };
            let (a, b, c) = (point(a)?, point(b)?, point(c)?);
            candidates.push(((b - a).perp_dot(c - a).abs(), (a + b + c) / 3.));
        }
        candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
        candidates.into_iter().map(|(_, p)| p).find(|p| {
            p.min_element() > 0. && p.cmplt(size).all() && self.pick(model, size, *p) == Some(part)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transformed_buttons_reject_the_case_and_track_zoom() {
        let model = Model::load(&crate::vehicle::catalog::default_assets_root()).unwrap();
        let size = Vec2::new(1366., 768.);
        let mut pose = Pose::default();
        for zoom in [0.68, 1., 1.6] {
            pose.place(&model, size, false, 1., Vec2::new(23., 15.), zoom);
            assert!(pose.lcd(&model, size).is_some());
            for control in [
                Control::Plus,
                Control::Minus,
                Control::Scan,
                Control::Squelch,
                Control::Frequency,
                Control::Volume,
            ] {
                let center = pose.button_position(&model, size, control).unwrap();
                assert_eq!(pose.pick(&model, size, center), Some(control));
            }
            pose.place(&model, size, true, 1., Vec2::new(186., -3.), zoom);
            assert!(pose.lcd(&model, size).is_none());
            assert!(pose.button_position(&model, size, Control::Plus).is_none());
        }
        for (yaw, control) in [(65., Control::Power), (-65., Control::Ptt)] {
            pose.place(&model, size, false, 1., Vec2::new(yaw, 8.), 1.);
            assert!(pose.button_position(&model, size, control).is_some());
        }
    }

    #[test]
    fn offhand_lifts_from_left_and_returns_to_center() {
        let model = Model::load(&crate::vehicle::catalog::default_assets_root()).unwrap();
        let size = Vec2::new(1920., 1080.);
        let mut pose = Pose::default();
        for left in [true, false] {
            pose.place(&model, size, left, 0., Vec2::ZERO, 1.);
            assert_eq!(pose.model.transform_point3(model.center).x < 0., left);
            pose.place(&model, size, left, 1., Vec2::ZERO, 1.);
            assert!(pose.model.transform_point3(model.center).x.abs() < 0.0001);
        }
    }

    #[test]
    fn latches_match_java_depths_and_independent_springs_do_not_snap() {
        let model = Model::load(&crate::vehicle::catalog::default_assets_root()).unwrap();
        let u = 1. / model.mesh.units_per_meter;
        let idx = |name: &str| model.mesh.bone_by_name[name];

        // Powered OFF with squelch=true must NOT depress btn_squelch or btn_power_side.
        let mut pose = Pose::default();
        let off = Tuning {
            power: false,
            squelch: true,
            scanning: false,
            ..Default::default()
        };
        for _ in 0..20 {
            pose.animate(off, false, 0., 0.05);
        }
        let mats = pose.bones(&model.mesh);
        assert!(
            mats[idx("btn_squelch")].w_axis.z.abs() < 1e-6,
            "squelch must not latch while powered off"
        );
        assert!(mats[idx("btn_power_side")].w_axis.x.abs() < 1e-6);

        // Powered ON with squelch + scan: power latches to full 1.0 (0.12 u), scan/squelch to 0.68 (0.07 u).
        let on = Tuning {
            power: true,
            squelch: true,
            scanning: true,
            ..Default::default()
        };
        for _ in 0..25 {
            pose.animate(on, false, 0., 0.02);
        }
        let mats = pose.bones(&model.mesh);
        assert!(
            (mats[idx("btn_power_side")].w_axis.x + 0.12 * u).abs() < 1e-4,
            "power latch depth expected -0.12 u, got {}",
            mats[idx("btn_power_side")].w_axis.x / u
        );
        assert!(
            (mats[idx("btn_scan")].w_axis.z - 0.68 * 0.07 * u).abs() < 1e-4,
            "scan latch depth expected 0.68*0.07 u, got {}",
            mats[idx("btn_scan")].w_axis.z / (0.07 * u)
        );
        assert!(
            (mats[idx("btn_squelch")].w_axis.z - 0.68 * 0.07 * u).abs() < 1e-4,
            "squelch latch depth expected 0.68*0.07 u, got {}",
            mats[idx("btn_squelch")].w_axis.z / (0.07 * u)
        );

        // Independent springs: pressing Minus then Plus keeps Minus depressed instead of snapping to 0.
        pose.press(Control::Minus);
        pose.animate(on, false, 0.02, 0.02);
        let minus_before = pose.bones(&model.mesh)[idx("btn_step_minus")].w_axis.z;
        assert!(minus_before > 0.01 * u);
        pose.press(Control::Plus);
        pose.animate(on, false, 0.04, 0.02);
        let mats = pose.bones(&model.mesh);
        assert!(
            mats[idx("btn_step_minus")].w_axis.z > 0.01 * u,
            "pressing Plus must not snap Minus back to 0"
        );
        assert!(mats[idx("btn_step_plus")].w_axis.z > 0.01 * u);
    }
}
