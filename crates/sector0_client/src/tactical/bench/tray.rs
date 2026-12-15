//! Inventory cards and projected hit regions. The inventory, not the renderer,
//! confirms changes; the model and mouse use the same camera transform.
use super::{Bounds, HudBatch, Mat4, Quat, UiRect, Vec2, Vec3};
use std::path::Path;
use std::sync::OnceLock;

const CAP: usize = 5;
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Stock {
    pub counts: [u16; CAP],
    pub space: bool,
    pub creative: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Load {
    pub battery: bool,
    pub item: Option<usize>,
}
impl Load {
    fn contains(self, i: usize) -> bool {
        if i == 0 {
            self.battery
        } else {
            self.item == Some(i)
        }
    }
}

#[derive(Debug)]
pub(crate) struct Card {
    pub id: String,
    label: String,
}
#[derive(Debug)]
pub(crate) struct Catalog {
    pub id: &'static str,
    pub items: Vec<Card>,
    body: Bounds,
    battery: Bounds,
    socket: Vec3,
    pub battery_bone: usize,
}
impl Catalog {
    fn read(root: &Path, id: &'static str) -> Option<Self> {
        let dir = root.join("uav").join(id);
        let raw = std::fs::read_to_string(dir.join(format!("{id}.geo.json"))).ok()?;
        let baked =
            crate::geo_mesh::bake_geo_model(&sector0_data::geo::parse_geo_json(&raw).ok()?, 32.);
        let body = Bounds::of(&baked);
        let battery_bone = *baked.bone_by_name.get("battery")?;
        let socket = match id {
            "mavic_3t" => {
                baked
                    .bones
                    .get(*baked.bone_by_name.get("drop_mount")?)?
                    .pivot_m
            }
            "fpv_quad_10" => {
                baked
                    .bones
                    .get(*baked.bone_by_name.get("payload_mount")?)?
                    .pivot_m
            }
            _ => body.center,
        };
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for v in baked
            .vertices
            .iter()
            .filter(|v| v.bone_idx as usize == battery_bone)
        {
            let p = Vec3::from(v.pos);
            lo = lo.min(p);
            hi = hi.max(p);
        }
        let battery = Bounds {
            center: (lo + hi) * 0.5,
            span: (hi - lo).max_element(),
            height: (hi.y - lo.y).max(0.001),
        };
        if !battery.center.is_finite() || battery.span <= 0. {
            return None;
        }
        let mut items = vec![Card {
            id: "uav_battery".into(),
            label: match id {
                "fpv_quad_10" => "АКБ FPV",
                "rq20_puma" => "АКБ PUMA",
                _ => "АКБ MAVIC",
            }
            .into(),
        }];
        if matches!(id, "mavic_3t" | "fpv_quad_10") {
            let spec: serde_json::Value =
                serde_json::from_slice(&std::fs::read(dir.join(format!("{id}.uav.json"))).ok()?)
                    .ok()?;
            for id in spec
                .pointer("/quad/compatible_payloads")?
                .as_array()?
                .iter()
                .filter_map(|s| s.as_str())
                .take(CAP - 1)
            {
                if id.is_empty() || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
                    continue;
                }
                let label = id
                    .split('_')
                    .take(2)
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_uppercase();
                items.push(Card {
                    id: id.to_owned(),
                    label,
                });
            }
        }
        Some(Self {
            id,
            items,
            body,
            battery,
            socket,
            battery_bone,
        })
    }
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct Layout {
    pub w: f32,
    pub h: f32,
    pub s: f32,
    pub panel: UiRect,
    n: usize,
}
impl Layout {
    fn new(w: f32, h: f32, n: usize) -> Self {
        let s = (h / 360.).min(w / 550.).clamp(0.35, 4.);
        let height = (23. + 53. * n as f32) * s;
        Self {
            w,
            h,
            s,
            panel: UiRect::new(w - 76. * s, (h - height) * 0.5, 64. * s, height),
            n,
        }
    }
    pub fn card(self, i: usize) -> UiRect {
        UiRect::new(
            self.panel.x + 8. * self.s,
            self.panel.y + (20. + i as f32 * 53.) * self.s,
            48. * self.s,
            48. * self.s,
        )
    }
    fn hit(self, p: Vec2) -> Option<usize> {
        (0..self.n).find(|&i| self.card(i).contains(p))
    }
}
fn center(r: UiRect) -> Vec2 {
    Vec2::new(r.x + r.w * 0.5, r.y + r.h * 0.5)
}
fn ease(v: f32) -> f32 {
    1. - (1. - v.clamp(0., 1.)).powi(3)
}
fn wrap(v: f32) -> f32 {
    (v + 180.).rem_euclid(360.) - 180.
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tray {
    pub catalog: &'static Catalog,
    pub stock: Stock,
    pub load: Load,
    pub carry: Option<usize>,
    pulled: bool,
    pointer: Option<Vec2>,
    right_down: Option<Vec2>,
    orbit: bool,
    pose: Vec2,
    turn: Option<(Vec2, Vec2, f32)>,
    zoom: f32,
    clock: f32,
    closing: bool,
    open: f32,
    last_click: Option<(Vec2, f32)>,
    swing: Vec2,
    drift: Vec2,
    velocity: Vec2,
    snap: f32,
    pub change: Option<Load>,
    pub busy: bool,
}
impl Tray {
    #[cfg(test)]
    pub fn open(root: &Path) -> Option<Self> {
        Self::open_for(root, "mavic_3t")
    }
    pub fn open_for(root: &Path, id: &'static str) -> Option<Self> {
        static CATALOGS: [OnceLock<Option<Catalog>>; 3] = [const { OnceLock::new() }; 3];
        let n = match id {
            "mavic_3t" => 0,
            "fpv_quad_10" => 1,
            "rq20_puma" => 2,
            _ => return None,
        };
        let catalog = CATALOGS[n]
            .get_or_init(|| Catalog::read(root, id))
            .as_ref()?;
        Some(Self {
            catalog,
            stock: Stock::default(),
            load: Load::default(),
            carry: None,
            pulled: false,
            pointer: None,
            right_down: None,
            orbit: false,
            pose: Vec2::new(-28., 24.),
            turn: None,
            zoom: 1.,
            clock: 0.,
            closing: false,
            open: 0.,
            last_click: None,
            swing: Vec2::ZERO,
            drift: Vec2::ZERO,
            velocity: Vec2::ZERO,
            snap: 0.,
            change: None,
            busy: false,
        })
    }
    pub fn layout(self, w: f32, h: f32) -> Layout {
        Layout::new(w, h, self.catalog.items.len())
    }
    pub fn shade(self) -> f32 {
        ease(self.open) * 0.56
    }
    fn belly_facing(self) -> bool {
        (self.rotation() * Vec3::NEG_Y).z > 0.25
    }
    pub fn flip(&mut self) {
        if self.closing || self.carry.is_some() {
            return;
        }
        let pitch = if self.belly_facing() { 24. } else { -156. };
        self.turn = Some((self.pose, Vec2::new(self.pose.x, pitch), 0.));
        self.orbit = false;
    }
    pub fn close(&mut self) {
        self.closing = true;
        self.carry = None;
        self.orbit = false;
    }
    fn animate(&mut self, dt: f32) {
        self.clock += dt;
        self.open = (self.open + dt * if self.closing { -6.25 } else { 4.0 }).clamp(0., 1.);
        self.snap = (self.snap - dt * 5.).max(0.);
        if let Some((from, to, t)) = self.turn {
            let t = t + dt / 0.32;
            self.pose = from.lerp(to, ease(t));
            self.turn = (t < 1.).then_some((from, to, t));
        }
    }
    fn rotation(self) -> Quat {
        let angle = Vec2::new(-32., 18.).lerp(self.pose, ease(self.open));
        Quat::from_euler(
            glam::EulerRot::XYZ,
            angle.y.to_radians(),
            (180. + angle.x).to_radians(),
            0.,
        )
    }
    fn scale(self, l: Layout) -> f32 {
        (l.w * 0.5).min(l.h * 0.62) * self.zoom * (0.46 + 0.54 * ease(self.open))
            / self.catalog.body.span
    }
    pub fn model(self, l: Layout) -> Mat4 {
        let t = ease(self.open);
        let pos = Vec3::new(
            l.w * (0.36 - 0.4 * t),
            -l.h * 0.40 * (1. - t)
                + ((self.clock * 1.9).sin() * 0.84 + (self.snap * 4.8).sin() * self.snap * 2.)
                    * l.s,
            0.,
        );
        Mat4::from_scale_rotation_translation(Vec3::splat(self.scale(l)), self.rotation(), pos)
            * Mat4::from_translation(-self.catalog.body.center)
    }
    fn accessible(self, i: usize) -> bool {
        if i == 0 && self.catalog.id != "mavic_3t" {
            return wrap(self.pose.y).abs() < 85.;
        }
        if i == 0 {
            (self.rotation() * Vec3::Z).z > 0.0872
        } else {
            self.belly_facing()
        }
    }
    pub fn installed(self, i: usize) -> bool {
        self.load.contains(i) && !(self.pulled && self.carry == Some(i))
    }
    fn anchor(self, i: usize, l: Layout) -> Vec2 {
        let pos = if i == 0 {
            self.catalog.battery.center
        } else {
            self.catalog.socket
        };
        let p = self.model(l).transform_point3(pos);
        Vec2::new(l.w * 0.5 + p.x, l.h * 0.5 - p.y)
    }
    fn near(self, i: usize, p: Vec2, l: Layout) -> bool {
        self.accessible(i) && p.x < l.panel.x && p.distance(self.anchor(i, l)) <= 42. * l.s
    }
    fn count(self, i: usize) -> u16 {
        if self.stock.creative {
            99
        } else {
            self.stock.counts.get(i).copied().unwrap_or_default()
        }
    }
    pub fn available(self, i: usize) -> bool {
        self.count(i) > 0
    }
    fn occupied_at(self, p: Vec2, l: Layout) -> Option<usize> {
        (0..l.n).find(|&i| {
            self.load.contains(i) && self.accessible(i) && p.distance(self.anchor(i, l)) < 26. * l.s
        })
    }
    fn press(&mut self, p: Vec2, l: Layout) {
        let card = l.hit(p);
        if let Some(i) = card.or_else(|| self.occupied_at(p, l)) {
            if self.busy {
                return;
            }
            let mounted = self.load.contains(i);
            if mounted && !(self.stock.space || self.stock.creative) {
                return;
            }
            if !mounted && self.count(i) == 0 {
                return;
            }
            self.carry = Some(i);
            self.pulled = mounted;
            self.orbit = false;
            self.last_click = None;
            self.swing = Vec2::ZERO;
            self.drift = Vec2::ZERO;
            self.velocity = Vec2::ZERO;
            if !self.accessible(i) {
                let target = if i == 0 && self.catalog.id != "mavic_3t" {
                    Vec2::new(self.pose.x, 35.)
                } else if i == 0 {
                    Vec2::new(148., 14.)
                } else {
                    // Negative pitch rolls the underbelly directly toward the camera (belly.z = -sin(pitch) > 0).
                    Vec2::new(self.pose.x, -138.)
                };
                let delta = target - self.pose;
                self.turn = Some((
                    self.pose,
                    self.pose + Vec2::new(wrap(delta.x), wrap(delta.y)),
                    0.,
                ));
            }
        } else if p.x < l.panel.x {
            if self
                .last_click
                .is_some_and(|(q, t)| self.clock - t < 0.30 && q.distance(p) < 5. * l.s)
            {
                self.pose = Vec2::new(-28., 24.);
                self.zoom = 1.;
                self.turn = None;
                self.orbit = false;
                self.last_click = None;
            } else {
                self.orbit = true;
                self.last_click = Some((p, self.clock));
            }
        }
    }
    fn release(&mut self, p: Vec2, l: Layout) -> Option<Load> {
        self.orbit = false;
        let i = self.carry.take()?;
        let from_model = std::mem::take(&mut self.pulled);
        let attach = self.near(i, p, l);
        if !attach && (!from_model || p.x < l.panel.x) {
            return None;
        }
        let mut next = self.load;
        if i == 0 {
            next.battery = attach;
        } else {
            next.item = attach.then_some(i);
        }
        (next != self.load).then_some(next)
    }
    pub fn update(
        &mut self,
        win: &bevy::window::Window,
        mouse: &bevy::input::ButtonInput<bevy::input::mouse::MouseButton>,
        wheel: f32,
        dt: f32,
    ) -> bool {
        use bevy::input::mouse::MouseButton::{Left, Right};
        let l = self.layout(win.physical_width() as f32, win.physical_height() as f32);
        self.animate(dt.min(0.08));
        if self.closing {
            return self.open > 0.;
        }
        let Some(p) = win.physical_cursor_position() else {
            self.pointer = None;
            if !mouse.pressed(Left) {
                self.orbit = false;
                self.carry = None;
                self.pulled = false;
            }
            self.right_down = None;
            return true;
        };
        let delta = (p - self.pointer.unwrap_or(p)) / l.s;
        self.pointer = Some(p);
        if mouse.just_pressed(Left) {
            self.press(p, l);
        } else if mouse.pressed(Left) && self.orbit {
            self.turn = None;
            let sign = self.pose.y.to_radians().cos().signum();
            self.pose.x = wrap(self.pose.x + delta.x * 0.45 * sign);
            self.pose.y = wrap(self.pose.y + delta.y * 0.45);
        }
        if self.carry.is_some() {
            // Analytic critically damped spring, in logical pixels relative to the pointer.
            let dt = dt.clamp(0., 0.08);
            let x = (self.drift - delta).clamp_length_max(34.);
            let v = self.velocity + x * 34.;
            let decay = (-34. * dt).exp();
            self.drift = (x + v * dt) * decay;
            self.velocity = (self.velocity - v * (34. * dt)) * decay;
            self.swing = self.swing.lerp(
                (-self.drift * 0.012).clamp_length_max(0.34),
                1. - (-17. * dt).exp(),
            );
        }
        if mouse.just_released(Left)
            || (!mouse.pressed(Left) && (self.carry.is_some() || self.orbit))
        {
            self.change = self.release(p, l);
        }
        if mouse.just_pressed(Right) && p.x < l.panel.x {
            self.right_down = Some(p);
        }
        if self.right_down.is_some_and(|q| q.distance(p) > 4. * l.s) {
            self.right_down = None;
        }
        if mouse.just_released(Right)
            && self.right_down.take().is_some()
            && p.x < l.panel.x
            && p.distance(Vec2::new(0.46 * l.w, 0.5 * l.h))
                > self.scale(l) * self.catalog.body.span * 0.51
        {
            self.close();
        }
        if wheel.abs() > 0.001 {
            self.zoom = (self.zoom + wheel.signum() * 0.09).clamp(0.68, 1.6);
        }
        true
    }

    fn payload_mount_scale(self) -> f32 {
        // FPV warheads (PG-7VL, OG-7V) match the FPV frame 1:1 in geo units; Mavic drop
        // munitions scale to 0.38 below `drop_mount` matching Java `UavWorkbenchPipRenderer`.
        if self.catalog.id == "fpv_quad_10" {
            1.0
        } else {
            0.38
        }
    }

    pub fn miniature(self, l: Layout, i: usize, bounds: Bounds, held: bool) -> Mat4 {
        let r = l.card(i);
        let b = if i == 0 { self.catalog.battery } else { bounds };
        let hovered = self.pointer.is_some_and(|p| r.contains(p));
        let p = if held {
            self.pointer.unwrap_or(center(r))
        } else {
            center(r)
        };
        let yaw = if !held && hovered {
            self.clock * 1.35
        } else {
            0.65
        };
        let mut rot = Quat::from_euler(glam::EulerRot::XYZ, 0.42, yaw, 0.);
        let mut scale = r.h * 0.68 / b.span;
        let mut xy = p;
        if held {
            scale *= 1.38;
            xy += self.drift * l.s;
            let sway = 0.026 * (self.clock * 3.2).sin();
            rot = Quat::from_euler(
                glam::EulerRot::XYZ,
                0.5 + self.swing.y + sway,
                0.60,
                -self.swing.x + sway,
            );
            if self.near(i, p, l) {
                let a = self.anchor(i, l);
                let m = (1. - p.distance(a) / (42. * l.s)).clamp(0.35, 1.);
                xy = xy.lerp(a, ease(m));
                rot = rot.slerp(self.rotation(), m);
                let target = if i == 0 {
                    self.scale(l)
                } else {
                    self.scale(l) * self.payload_mount_scale()
                };
                scale += (target - scale) * m;
            }
        }
        let pos = Vec3::new(
            xy.x - l.w * 0.5,
            l.h * 0.5 - xy.y,
            if held { l.h * 2. } else { l.h },
        );
        Mat4::from_scale_rotation_translation(Vec3::splat(scale), rot, pos)
            * Mat4::from_translation(-b.center)
    }
    pub fn mounted_item(self, l: Layout, bounds: Bounds) -> Mat4 {
        let mount_scale = self.payload_mount_scale();
        let hang_y = if self.catalog.id == "fpv_quad_10" {
            -(bounds.height * 0.35)
        } else {
            -(bounds.height * mount_scale * 0.55 + 0.012)
        };
        self.model(l)
            * Mat4::from_translation(self.catalog.socket + Vec3::new(0., hang_y, 0.))
            * Mat4::from_scale(Vec3::splat(mount_scale))
            * Mat4::from_translation(-bounds.center)
    }
    /// One projected target supplies the mesh and the drop-state tint.
    pub fn ghost(self, l: Layout) -> Option<(usize, bool)> {
        let i = self
            .carry
            .or_else(|| self.pointer.and_then(|p| self.occupied_at(p, l)))?;
        self.accessible(i).then_some((
            i,
            self.carry.is_some() && self.pointer.is_some_and(|p| self.near(i, p, l)),
        ))
    }
    pub fn confirmed(&mut self, load: Load) {
        self.load = load;
        self.snap = 1.;
        self.busy = false;
    }
    pub fn draw(self, b: &mut HudBatch, w: f32, h: f32) {
        let l = self.layout(w, h);
        let s = l.s;
        let r = l.panel;
        let green = [0.34, 0.94, 0.54, 0.98];
        let amber = [1., 0.79, 0.35, 1.];
        let white = [0.96, 0.98, 0.97, 1.];
        let muted = [0.69, 0.77, 0.82, 0.92];
        let edge = [0.48, 0.56, 0.62, 0.58];
        let cursor = self.pointer;
        let hover = cursor
            .and_then(|p| l.hit(p))
            .filter(|_| self.carry.is_none());
        let returning = self.carry.is_some() && cursor.is_some_and(|p| p.x >= r.x);
        b.rect_outline(r.x, r.y, r.w, r.h, s, if returning { green } else { edge });
        b.rect(r.x + s, r.y + 16. * s, r.w - 2. * s, s, edge);
        let inverted = self.belly_facing();
        b.text_centered(
            r.x + r.w * 0.5,
            r.y + 4. * s,
            s,
            if inverted {
                "НИЗ"
            } else if self.catalog.id == "mavic_3t" && self.accessible(0) {
                "ХВОСТ"
            } else {
                "ВЕРХ"
            },
            if inverted { green } else { amber },
        );
        for (i, c) in self.catalog.items.iter().enumerate() {
            let slot = l.card(i);
            let qty = self.count(i);
            let installed = self.installed(i);
            let hov = hover == Some(i);
            let accent = if installed {
                green
            } else if hov {
                amber
            } else {
                edge
            };
            if hov {
                b.rect(slot.x, slot.y, slot.w, slot.h, [0.25, 0.34, 0.39, 0.18]);
            }
            b.rect_outline(slot.x, slot.y, slot.w, slot.h, s, accent);
            let x = slot.x + slot.w - 4. * s;
            let y = slot.y + 4. * s;
            if installed {
                b.line(
                    x - 7. * s,
                    y + 3. * s,
                    x - 4. * s,
                    y + 6. * s,
                    1.4 * s,
                    green,
                );
                b.line(x - 4. * s, y + 6. * s, x, y, 1.4 * s, green);
            } else {
                b.text_right(
                    x,
                    y,
                    s,
                    &qty.to_string(),
                    if qty > 0 { white } else { muted },
                );
            }
            if hov {
                let state = if self.busy {
                    "Синхронизация"
                } else if installed && !self.stock.creative && !self.stock.space {
                    "Инвентарь заполнен"
                } else if installed {
                    "Установлен   ЛКМ снять"
                } else if qty == 0 {
                    "Нет в инвентаре"
                } else {
                    "ЛКМ   Перетащить на модель"
                };
                let title = c.label.as_str();
                let tw = (state.chars().count().max(title.chars().count()).max(17) as f32 * 6.
                    + 14.)
                    * s;
                let tx = r.x - tw - 8. * s;
                let ty = slot.y + 5. * s;
                b.rect(tx, ty, tw, 38. * s, [0.035, 0.06, 0.08, 0.89]);
                b.rect_outline(tx, ty, tw, 38. * s, s, accent);
                b.text(tx + 6. * s, ty + 4. * s, s, title, white);
                b.text(
                    tx + 6. * s,
                    ty + 15. * s,
                    s,
                    if i == 0 && self.catalog.id != "mavic_3t" {
                        "ОТСЕК  /  ВЕРХ"
                    } else if i == 0 {
                        "ОТСЕК  /  ХВОСТ"
                    } else {
                        "ОТСЕК  /  НИЗ"
                    },
                    muted,
                );
                b.text(
                    tx + 6. * s,
                    ty + 26. * s,
                    s,
                    &state.to_uppercase(),
                    if installed { green } else { muted },
                );
            }
        }
        let hint = if self.carry.is_some() {
            "ЛКМ   ОТПУСТИТЬ     /     ЛОТОК   ВЕРНУТЬ"
        } else {
            "ЛКМ   ВРАЩАТЬ ИЛИ ТЯНУТЬ МОДУЛЬ     /     КОЛЕСО   ЗУМ     /     ПКМ ПО ФОНУ   ЗАКРЫТЬ"
        };
        b.text_centered(
            0.5 * w,
            h - 16. * s,
            s.min(w / (hint.chars().count() as f32 * 6.4)),
            hint,
            [0.74, 0.81, 0.85, 0.8],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tray() -> Tray {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let mut t = Tray::open(&dir).unwrap();
        t.clock = 1.;
        t
    }
    #[test]
    fn tray_matches_the_selected_game_catalog_and_ghost_tracks_its_model() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        for id in ["fpv_quad_10", "mavic_3t", "rq20_puma"] {
            let spec: serde_json::Value = serde_json::from_slice(
                &std::fs::read(dir.join(format!("uav/{id}/{id}.uav.json"))).unwrap(),
            )
            .unwrap();
            let expected = spec
                .pointer("/quad/compatible_payloads")
                .and_then(|v| v.as_array())
                .map_or(0, Vec::len);
            let mut t = Tray::open_for(&dir, id).unwrap();
            assert_eq!(t.catalog.items.len(), 1 + expected);
            t.open = 1.;
            let l = t.layout(1280., 720.);
            t.pointer = None;
            assert!(t.ghost(l).is_none());
            t.carry = Some(0);
            t.pose = Vec2::new(148., 14.);
            assert_eq!(t.ghost(l), Some((0, false)));
            t.pointer = Some(t.anchor(0, l));
            assert_eq!(t.ghost(l), Some((0, true)));
            t.pose.y = 150.;
            assert!(t.ghost(l).is_none());
        }
    }

    #[test]
    fn camera_benches_use_projected_battery_positions() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        for id in ["fpv_quad_10", "rq20_puma"] {
            let mut t = Tray::open_for(&dir, id).unwrap();
            t.open = 1.;
            t.stock.counts[0] = 1;
            let l = t.layout(1280., 720.);
            t.press(center(l.card(0)), l);
            t.animate(0.5);
            let dst = t.anchor(0, l);
            assert!(dst.is_finite() && dst.x < l.panel.x);
            assert_eq!(
                t.release(dst, l),
                Some(Load {
                    battery: true,
                    item: None
                })
            );
        }
    }

    #[test]

    fn java_tray_is_compact_and_the_five_cards_do_not_overlap() {
        let t = tray();
        assert_eq!(t.catalog.items.len(), 5);
        for (w, h) in [(640., 360.), (854., 480.), (1280., 720.), (1920., 1080.)] {
            let l = Layout::new(w, h, t.catalog.items.len());
            assert!((l.panel.w - 64. * l.s).abs() < 0.01);
            for i in 0..5 {
                let r = l.card(i);
                assert!(r.x > w * 0.7 && r.x + r.w < w && r.y > 0. && r.y + r.h < h);
                assert_eq!(l.hit(center(r)), Some(i));
            }
        }
    }
    #[test]
    fn inventory_to_model_and_back_requires_a_real_drag() {
        let mut t = tray();
        let l = Layout::new(1280., 720., 5);
        let card = center(l.card(0));
        t.press(card, l);
        assert!(t.carry.is_none());
        t.stock.counts[0] = 1;
        t.press(card, l);
        assert_eq!(t.carry, Some(0));
        t.animate(0.5);
        let bay = t.anchor(0, l);
        assert!(t.accessible(0));
        assert!(t.release(card, l).is_none());
        t.press(card, l);
        let changed = t.release(bay, l).unwrap();
        assert!(changed.battery);
        t.load = changed;
        t.stock.counts[0] = 0;
        t.stock.space = true;
        t.press(bay, l);
        assert_eq!(t.carry, Some(0));
        assert!(t.release(bay, l).is_none());
        t.press(bay, l);
        assert!(!t.release(card, l).unwrap().battery);
    }
    #[test]
    fn flip_changes_side_without_moving_the_inventory() {
        let mut t = tray();
        let first = t.pose;
        t.flip();
        t.animate(0.12);
        assert_ne!(t.pose, first);
        t.animate(0.3);
        assert_eq!(t.pose.y, -156.);
        t.flip();
        t.animate(0.4);
        assert_eq!(first, t.pose);
        assert!(t.change.is_none());
    }

    #[test]
    fn full_bag_cannot_remove_an_installed_piece() {
        let mut t = tray();
        t.load.battery = true;
        let l = Layout::new(1280., 720., 5);
        t.press(center(l.card(0)), l);
        assert!(t.carry.is_none());
        assert!(t.load.battery);
    }

    #[test]
    fn payload_click_flips_belly_toward_camera_at_real_scale() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let mut t = Tray::open_for(&dir, "fpv_quad_10").unwrap();
        t.open = 1.;
        t.stock.creative = true;
        let l = t.layout(1280., 720.);
        assert!(!t.belly_facing());
        t.press(center(l.card(1)), l);
        t.animate(0.4);
        assert!(t.belly_facing(), "payload click must flip belly toward camera, pose={:?}", t.pose);
        assert!(t.accessible(1));
        assert_eq!(t.payload_mount_scale(), 1.0);
    }
}
