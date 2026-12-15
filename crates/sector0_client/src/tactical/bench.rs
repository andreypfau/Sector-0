//! Held-item inspection and the inventory-backed Mavic workbench.
pub(crate) mod tray;
use super::{UiRect, presentation::Device};
use crate::{geo_mesh::BakedGeoMesh, render::hud_2d::HudBatch};
use bevy::math::Vec2;
use glam::{Mat4, Quat, Vec3};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Bounds {
    center: Vec3,
    span: f32,
    height: f32,
}
impl Bounds {
    pub fn of(mesh: &BakedGeoMesh) -> Self {
        let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        for v in &mesh.vertices {
            let p = Vec3::from(v.pos);
            lo = lo.min(p);
            hi = hi.max(p);
        }
        Self {
            center: (lo + hi) * 0.5,
            span: (hi - lo).max_element().max(0.001),
            height: (hi.y - lo.y).max(0.001),
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bench {
    pub tray: Option<tray::Tray>,
    pub id: &'static str,
    pub phase: f32,
    yaw: f32,
    pitch: f32,
    zoom: f32,
    spin: bool,
    selected: Option<usize>,
    pointer: Option<Vec2>,
    dragging: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Part(usize),
    Spin,
    Reset,
    Flip,
    Plus,
    Minus,
    Close,
}
type Button = (UiRect, Action, &'static str);
fn unit(w: f32, h: f32) -> f32 {
    (w / 1280.).min(h / 720.)
}
impl Bench {
    pub fn new(id: &'static str) -> Self {
        let (yaw, pitch) = if Device::for_id(id).is_some_and(|d| d.folder() == "equipment") {
            (2.78, 0.12)
        } else {
            (0.64, 0.47)
        };
        Self {
            id,
            tray: None,
            yaw,
            pitch,
            zoom: 1.,
            phase: 0.,
            spin: false,
            selected: None,
            pointer: None,
            dragging: false,
        }
    }
    pub fn folder(self) -> &'static str {
        if Device::for_id(self.id).is_some_and(|d| d.folder() == "equipment") {
            "equipment"
        } else {
            "uav"
        }
    }
    fn label(self) -> &'static str {
        match self.id {
            "mavic_3t" => "MAVIC 3T",
            "rq20_puma" => "RQ-20 PUMA",
            "fpv_quad_10" => "FPV QUAD 10",
            "mavic_rc" => "MAVIC RC",
            "uav_tablet" => "ПЛАНШЕТ БПЛА",
            "fpv_controller" => "ПУЛЬТ FPV",
            _ => "ОЧКИ FPV",
        }
    }
    fn parts(self) -> &'static [(&'static str, &'static str)] {
        match self.id {
            "rq20_puma" => &[
                ("fuselage", "КОРПУС"),
                ("wing_left", "ЛЕВОЕ КРЫЛО"),
                ("tail", "ХВОСТ"),
                ("propeller", "ВИНТ"),
            ],
            "mavic_3t" => &[
                ("body", "КОРПУС"),
                ("battery", "БАТАРЕЯ"),
                ("gimbal_pitch", "КАМЕРА"),
                ("rotor_fl", "ВИНТ"),
            ],
            "fpv_quad_10" => &[
                ("frame", "РАМА"),
                ("battery", "БАТАРЕЯ"),
                ("fpv_cam", "КАМЕРА"),
                ("rotor_fl", "ВИНТ"),
            ],
            "uav_tablet" => &[
                ("body", "КОРПУС"),
                ("screen", "ЭКРАН"),
                ("ant_left", "АНТЕННА"),
            ],
            "fpv_goggles" => &[
                ("visor", "ОЧКИ"),
                ("strap", "РЕМЕНЬ"),
                ("ant_patch", "АНТЕННА"),
            ],
            _ => &[
                ("body", "КОРПУС"),
                ("screen", "ЭКРАН"),
                ("stick_left", "ЛЕВЫЙ СТИК"),
                ("stick_right", "ПРАВЫЙ СТИК"),
            ],
        }
    }
    pub fn highlight(self, mesh: &BakedGeoMesh) -> f32 {
        self.selected
            .and_then(|i| self.parts().get(i))
            .and_then(|(name, _)| mesh.bone_by_name.get(*name))
            .map_or(0., |i| (*i + 1) as f32)
    }
    pub fn transform(self, b: Bounds, aspect: f32) -> Mat4 {
        let rot = Quat::from_euler(glam::EulerRot::XYZ, self.pitch, self.yaw, 0.);
        let scale = self.zoom * aspect.min(1.7) * 0.70 / b.span;
        let pos = Vec3::new(-0.15 * aspect, 0., -1.6);
        Mat4::from_scale_rotation_translation(Vec3::splat(scale), rot, pos - rot * b.center * scale)
    }
    fn buttons(self, w: f32, h: f32) -> impl Iterator<Item = Button> {
        let s = unit(w, h);
        let side = w - 268. * s;
        let rect = move |i: f32| UiRect::new(side, (176. + i * 52.) * s, 228. * s, 42. * s);
        self.parts()
            .iter()
            .enumerate()
            .map(move |(i, (_, label))| (rect(i as f32), Action::Part(i), *label))
            .chain([
                (rect(5.), Action::Spin, "АВТОВРАЩЕНИЕ"),
                (rect(6.), Action::Flip, "РАЗВЕРНУТЬ"),
                (rect(7.), Action::Reset, "СБРОС"),
                (
                    UiRect::new(40. * s, h - 83. * s, 48. * s, 42. * s),
                    Action::Minus,
                    "-",
                ),
                (
                    UiRect::new(190. * s, h - 83. * s, 48. * s, 42. * s),
                    Action::Plus,
                    "+",
                ),
                (
                    UiRect::new(side, 36. * s, 228. * s, 42. * s),
                    Action::Close,
                    "ESC    ЗАКРЫТЬ",
                ),
            ])
    }
    fn run(&mut self, cmd: Action) {
        match cmd {
            Action::Part(i) => self.selected = (self.selected != Some(i)).then_some(i),
            Action::Spin => self.spin = !self.spin,
            Action::Flip => self.yaw += std::f32::consts::PI,
            Action::Reset => *self = Self::new(self.id),
            Action::Plus => self.zoom *= 1.14,
            Action::Minus => self.zoom /= 1.14,
            Action::Close => {}
        }
    }
    pub fn update(
        &mut self,
        window: &bevy::window::Window,
        mouse: &bevy::input::ButtonInput<bevy::input::mouse::MouseButton>,
        wheel: f32,
        dt: f32,
    ) -> bool {
        use bevy::input::mouse::MouseButton::Left;
        if let Some(t) = &mut self.tray {
            return t.update(window, mouse, wheel, dt);
        }
        let w = window.physical_width() as f32;
        let h = window.physical_height() as f32;
        let cursor = window.physical_cursor_position();
        if let Some(p) = cursor {
            if mouse.just_pressed(Left) {
                self.dragging = true;
                if let Some((_, action, _)) = self.buttons(w, h).find(|(r, ..)| r.contains(p)) {
                    self.dragging = false;
                    if action == Action::Close {
                        return false;
                    }
                    self.run(action);
                }
            } else if self.dragging
                && mouse.pressed(Left)
                && let Some(old) = self.pointer
            {
                let d = (p - old) * 5. / h.max(1.);
                self.yaw += d.x;
                self.pitch = (self.pitch + d.y).clamp(-1.55, 1.55);
                self.spin = false;
            }
        }
        self.pointer = cursor;
        self.dragging &= mouse.pressed(Left);
        self.zoom = (self.zoom * 1.12f32.powf(wheel.clamp(-4., 4.))).clamp(0.55, 1.85);
        if self.spin {
            self.yaw += dt * 0.68;
            self.phase += dt * 10.;
        }
        self.yaw = self.yaw.rem_euclid(std::f32::consts::TAU);
        self.phase = self.phase.rem_euclid(std::f32::consts::TAU);
        true
    }
    pub fn draw(self, b: &mut HudBatch, w: f32, h: f32) {
        if let Some(t) = self.tray {
            return t.draw(b, w, h);
        }
        let s = unit(w, h);
        let gold = [0.99, 0.77, 0.31, 1.];
        let white = [0.90, 0.92, 0.82, 1.];
        let muted = [0.63, 0.69, 0.61, 1.];
        let edge = [0.54, 0.59, 0.45, 0.43];
        b.rect(40. * s, 39. * s, 6. * s, 43. * s, gold);
        b.text(63. * s, 39. * s, 1.6 * s, "ВЕРСТАК   /   3D-ОСМОТР", muted);
        b.text(62. * s, 61. * s, 3. * s, self.label(), white);
        b.rect(40. * s, 106. * s, w - 80. * s, s, edge);
        b.rect(40. * s, h - 106. * s, w - 80. * s, s, edge);
        b.text(w - 268. * s, 136. * s, 2. * s, "ДЕТАЛИ", gold);
        b.text_centered(
            139. * s,
            h - 70. * s,
            2. * s,
            &format!("{:.0}%", self.zoom * 100.),
            white,
        );
        b.text(
            290. * s,
            h - 68. * s,
            1.7 * s,
            "ЛКМ   ВРАЩЕНИЕ      КОЛЕСО   МАСШТАБ",
            muted,
        );
        for (r, cmd, label) in self.buttons(w, h) {
            let on = matches!(cmd,Action::Part(i) if self.selected==Some(i))
                || (cmd == Action::Spin && self.spin);
            let hover = self.pointer.is_some_and(|p| r.contains(p));
            b.rect(
                r.x,
                r.y,
                r.w,
                r.h,
                if on {
                    gold
                } else if hover {
                    [0.24, 0.27, 0.20, 0.98]
                } else {
                    [0.085, 0.102, 0.09, 0.95]
                },
            );
            b.rect_outline(r.x, r.y, r.w, r.h, s, if hover { gold } else { edge });
            b.text_centered(
                r.x + r.w * 0.5,
                r.y + 14. * s,
                1.95 * s,
                label,
                if on { [0.08, 0.10, 0.07, 1.] } else { white },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inspect_models_with_valid_parts_and_bounds() {
        for id in [
            "mavic_3t",
            "rq20_puma",
            "fpv_quad_10",
            "uav_tablet",
            "fpv_controller",
            "fpv_goggles",
            "mavic_rc",
        ] {
            let view = Bench::new(id);
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../assets")
                .join(view.folder())
                .join(id);
            let raw = std::fs::read_to_string(dir.join(format!("{id}.geo.json"))).unwrap();
            let baked = crate::geo_mesh::bake_geo_model(
                &sector0_data::geo::parse_geo_json(&raw).unwrap(),
                32.,
            );
            for (bone, _) in view.parts() {
                assert!(baked.bone_by_name.contains_key(*bone), "{id} {bone}");
            }
            let m = view.transform(Bounds::of(&baked), 1.7778);
            for v in &baked.vertices {
                let p = m.transform_point3(v.pos.into());
                assert!(
                    p.z < -0.07 && p.x.abs() < -p.z * 1.1 && p.y.abs() < -p.z * 0.57,
                    "{id} {p}"
                );
            }
        }
    }
    #[test]
    fn clickable_areas_match_layout() {
        let mut bench = Bench::new("mavic_3t");
        for (w, h) in [(854., 480.), (1280., 720.), (1920., 1080.)] {
            let mut covered = vec![];
            for (r, cmd, _) in bench.buttons(w, h) {
                let mid = Vec2::new(r.x + r.w * 0.5, r.y + r.h * 0.5);
                assert!(r.x >= 0. && r.y >= 0. && r.x + r.w <= w && r.y + r.h <= h);
                assert!(covered.iter().all(|other: &UiRect| !other.contains(mid)));
                covered.push(r);
                bench.run(cmd);
            }
            bench.run(Action::Reset);
            assert_eq!(bench.zoom, 1.);
            assert_eq!(bench.selected, None);
        }
    }
}
