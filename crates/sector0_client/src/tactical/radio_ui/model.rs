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
        Some(Self {
            mesh,
            center: Vec3::Y * ((body_min.y + body_max.y) / 2.),
            height: body_max.y - body_min.y,
            glass: [
                Vec3::new(hi.x, hi.y, lo.z),
                Vec3::new(lo.x, hi.y, lo.z),
                Vec3::new(hi.x, lo.y, lo.z),
            ],
            led: Vec3::new((led_lo.x + led_hi.x) / 2., led_hi.y, led_lo.z),
        })
    }

    fn control(&self, idx: usize) -> Option<Control> {
        let b = &self.mesh.bones.get(idx)?.name;
        PARTS.iter().find(|(name, _)| b == name).map(|p| p.1)
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Pose {
    pub model: Mat4,
    pub highlight: f32,
    knobs: Vec2,
    press: Option<Control>,
    depth: f32,
    ptt: f32,
    sway: f32,
    latches: Tuning,
}

impl Pose {
    pub(crate) fn projection(aspect: f32) -> Mat4 {
        Mat4::orthographic_rh(-aspect * 0.5, aspect * 0.5, -0.5, 0.5, 3., -3.)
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
        let yaw = -18. * side * (1. - t) + (-6. + orbit.x) * t;
        let pitch = -10. * (1. - t) + (3. + orbit.y) * t;
        let rot = Quat::from_rotation_x(pitch.to_radians())
            * Quat::from_rotation_y(PI + yaw.to_radians())
            * Quat::from_rotation_z((-8. * side * (1. - t)).to_radians());
        let scale = 0.58 * (0.561 + (zoom - 0.561) * t) / model.height;
        let scale = scale * (size.x / size.y).min(1.);
        self.model = Mat4::from_scale_rotation_translation(
            Vec3::splat(scale),
            rot,
            pos - rot * model.center * scale,
        );
    }

    pub(super) fn animate(&mut self, t: Tuning, ptt: bool, time: f32, dt: f32) {
        let target = Vec2::new(
            16. * PI * normalized(t.freq),
            (-135. + 270. * t.volume).to_radians(),
        );
        let k = 1. - (-dt * 22.).exp();
        self.knobs = self.knobs.lerp(target, k);
        self.ptt += (f32::from(ptt) - self.ptt) * k;
        self.depth = (self.depth - dt * 6.).max(0.);
        self.sway = (time * 2.4).sin() * 0.02;
        self.latches = t;
    }

    pub(super) fn press(&mut self, part: Control) {
        self.press = Some(part);
        self.depth = 1.;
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
        let pressed = |part| {
            if self.press == Some(part) {
                self.depth
            } else {
                0.
            }
        };
        for (mat, bone) in mats.iter_mut().zip(&mesh.bones) {
            let pivot = bone.pivot_m;
            let turn = |q: Quat| Mat4::from_rotation_translation(q, pivot - q * pivot);
            let front = |v| Mat4::from_translation(Vec3::Z * (0.07 * u * v));
            *mat = match bone.name.as_str() {
                "knob_freq" => turn(Quat::from_rotation_y(-self.knobs.x)),
                "knob_vol" => turn(Quat::from_rotation_y(-self.knobs.y)),
                "antenna" => turn(Quat::from_rotation_z(self.sway)),
                "btn_power_side" => Mat4::from_translation(
                    Vec3::NEG_X
                        * u
                        * 0.12
                        * pressed(Control::Power).max(0.32 * f32::from(self.latches.power)),
                ),
                "btn_ptt_side" => Mat4::from_translation(Vec3::X * u * 0.12 * self.ptt),
                "btn_step_minus" => front(pressed(Control::Minus)),
                "btn_step_plus" => front(pressed(Control::Plus)),
                "btn_scan" => {
                    front(pressed(Control::Scan).max(0.35 * f32::from(self.latches.scanning)))
                }
                "btn_squelch" => {
                    front(pressed(Control::Squelch).max(0.35 * f32::from(self.latches.squelch)))
                }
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
}
