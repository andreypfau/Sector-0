//! Cab radio anchored to the vehicle model. Coordinates use the Java 384 by 228 layout.

use super::{Control, MAX, MIN};
use crate::protocol_bridge::Sector0ClientWorldState;
use crate::vehicle::catalog::VehicleSpecCatalog;
use crate::vehicle::control::{VehicleCameraMode, VehicleControlState, vehicle_hull_quat};
use bevy::math::{Quat, Vec2};
use glam::{DVec3, Vec3};
use sector0_data::vehicle::CabRadioStyle;

pub(super) const PANEL: Vec2 = Vec2::new(384., 228.);
pub(super) const BUTTONS: [(Control, f32, f32, f32, f32); 5] = [
    (Control::Power, 18., 16., 56., 26.),
    (Control::Minus, 84., 174., 34., 24.),
    (Control::Plus, 124., 174., 34., 24.),
    (Control::Scan, 166., 174., 64., 24.),
    (Control::Mute, 236., 174., 48., 24.),
];
pub(super) const KNOBS: [(Control, Vec2, f32); 2] = [
    (Control::Volume, Vec2::new(46., 96.), 20.),
    (Control::Frequency, Vec2::new(329., 142.), 24.),
];

#[derive(Clone, Copy, Debug)]
pub(super) struct Cab {
    pub id: u32,
    pub style: CabRadioStyle,
    pub anchor: Vec2,
    pub size: f32,
    pub aimed: bool,
}

fn hit_box(eye: Vec3, ray: Vec3, half: Vec3) -> bool {
    if !eye.is_finite() || !ray.is_finite() || !half.is_finite() || ray.length_squared() < 0.9 {
        return false;
    }
    let mut near = 0_f32;
    let mut far = 2.6_f32;
    for ((o, d), h) in eye
        .to_array()
        .into_iter()
        .zip(ray.to_array())
        .zip(half.to_array())
    {
        let extent = h + 0.04;
        if d.abs() < 1e-6 {
            if o.abs() > extent {
                return false;
            }
        } else {
            let a = (-extent - o) / d;
            let b = (extent - o) / d;
            near = near.max(a.min(b));
            far = far.min(a.max(b));
        }
    }
    near <= far
}

impl Cab {
    pub(super) fn project(
        ctrl: &VehicleControlState,
        world: &Sector0ClientWorldState,
        catalog: &VehicleSpecCatalog,
        camera: Quat,
        viewport: Vec2,
    ) -> Option<Self> {
        if ctrl.camera_mode != VehicleCameraMode::FirstPersonCab || ctrl.first_person_optics {
            return None;
        }
        let id = ctrl.seated_vehicle_id?;
        let vehicle = world.vehicles.get(&id)?;
        if vehicle.is_knocked_out() {
            return None;
        }
        let spec = catalog.get(&vehicle.spec_id)?;
        let panel = spec.cab_radio.as_ref()?;
        let units = spec.units_per_meter;
        if !units.is_finite()
            || units <= 0.
            || !camera.is_finite()
            || !ctrl.active_fov_deg.is_finite()
        {
            return None;
        }
        // Both cab and radio_panel are rigid chassis children in the authored
        // models. As in vehicle::camera mirror the authored X axis exactly once.
        let hull = vehicle_hull_quat(vehicle);
        let center = Vec3::from(panel.center_u) * Vec3::new(-1., 1., 1.) / units;
        let half = Vec3::from(panel.half_extents_u) / units;
        let eye = hull.inverse()
            * (ctrl.last_camera_world_pos - DVec3::from_array(vehicle.smooth_pos())).as_vec3();
        let camera = glam::Quat::from_array(camera.to_array());
        let delta = eye - center;
        let view = camera.inverse() * (hull * -delta);
        let aimed = hit_box(delta, hull.inverse() * (camera * Vec3::NEG_Z), half);
        let mut anchor = Vec2::splat(0.5);
        let mut size = 0.1;
        if view.is_finite() && view.z < -0.02 {
            let focal = 0.5 / (ctrl.active_fov_deg.clamp(1., 175.).to_radians() * 0.5).tan();
            let scale = focal / -view.z;
            anchor += Vec2::new(view.x * viewport.y / viewport.x, -view.y) * scale;
            anchor = anchor.clamp(Vec2::splat(0.08), Vec2::splat(0.92));
            size = (half.x * 2. * scale).clamp(0.10, 0.35);
        }
        Some(Self {
            id,
            style: panel.style,
            anchor,
            size,
            aimed,
        })
    }

    pub(super) fn layout(self, size: Vec2, t: f32) -> Layout {
        // Use the physical height at the dashboard anchor. The horizontal
        // foreshortening relaxes while the panel approaches the viewer.
        let expanded = (size * Vec2::new(0.84, 0.72) / PANEL)
            .min_element()
            .max(0.001);
        let anchor = (self.size * size.y / PANEL.y).clamp(0.1 * expanded, 0.45 * expanded);
        let settle = 0.92 + 0.08 * (t / 0.7).clamp(0., 1.);
        let scale = Vec2::new(settle, 1.) * (anchor + (expanded - anchor) * t);
        let center = self.anchor.lerp(Vec2::splat(0.5), t) * size;
        Layout {
            origin: center - 0.5 * PANEL * scale,
            scale,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Layout {
    pub origin: Vec2,
    pub scale: Vec2,
}

impl Layout {
    pub fn screen(self, p: Vec2) -> Vec2 {
        self.origin + p * self.scale
    }
    fn local(self, p: Vec2) -> Vec2 {
        (p - self.origin) / self.scale
    }
    pub fn contains(self, p: Vec2) -> bool {
        let p = self.local(p);
        p.min_element() >= 0. && p.cmple(PANEL).all()
    }
    pub fn hit(self, p: Vec2) -> Option<Control> {
        let p = self.local(p);
        for (c, x, y, w, h) in BUTTONS {
            if (x..=x + w).contains(&p.x) && (y..=y + h).contains(&p.y) {
                return Some(c);
            }
        }
        for (c, center, radius) in KNOBS {
            if p.distance(center) <= radius + 6. {
                return Some(c);
            }
        }
        ((90.0..=274.).contains(&p.x) && (20.0..=79.9).contains(&p.y)).then_some(Control::Panorama)
    }
    pub fn tune(self, p: Vec2) -> i32 {
        let t = ((self.local(p).x - 92.) / 180.).clamp(0., 1.);
        (MIN as f32 + t * (MAX - MIN) as f32).round() as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_cab_bounds_are_selectable_from_both_front_seats() {
        use crate::vehicle::catalog::{VehicleSpecCatalog, default_assets_root};
        let catalog = VehicleSpecCatalog::load_from_assets(&default_assets_root());
        for (id, style) in [
            ("bm21_grad", CabRadioStyle::RuAnalogAmber),
            ("m142_himars", CabRadioStyle::UsaTacticalGreen),
        ] {
            let spec = catalog.get(id).unwrap();
            let radio = spec.cab_radio.as_ref().unwrap();
            assert_eq!(radio.style, style);
            let center = Vec3::from(radio.center_u) / spec.units_per_meter;
            let half = Vec3::from(radio.half_extents_u) / spec.units_per_meter;
            let rec = crate::protocol_bridge::ClientVehicleRecord {
                vehicle_id: 114,
                spec_id: id.to_owned(),
                ..Default::default()
            };
            let mut world = Sector0ClientWorldState::default();
            world.vehicles.insert(rec.vehicle_id, rec);
            for seat in spec.seats.iter().filter(|s| s.parent_bone == "cab") {
                let eye = Vec3::from(seat.eye_pos) / spec.units_per_meter;
                let ray = (center - eye).normalize();
                assert!(hit_box(eye - center, ray, half));
                assert!(!hit_box(eye - center, -ray, half));
                let mirror = Vec3::new(-1., 1., 1.);
                let (yaw, pitch) = crate::vehicle::camera::dir_to_mc_yaw_pitch(ray * mirror);
                let ctrl = VehicleControlState {
                    seated_vehicle_id: Some(114),
                    seated_seat_id: Some(seat.id.clone()),
                    camera_mode: VehicleCameraMode::FirstPersonCab,
                    last_camera_world_pos: (eye * mirror).as_dvec3(),
                    ..Default::default()
                };
                // Project the pitch that mouse input can actually reach in this seat.
                let (min, max) = ctrl.view_pitch_limits(seat.id == "commander_sight");
                let cam = crate::vehicle::camera::mc_orientation(yaw, pitch.clamp(min, max), 0.);
                let cab =
                    Cab::project(&ctrl, &world, &catalog, cam, Vec2::new(1920., 1080.)).unwrap();
                assert!(cab.aimed);
                assert!(cab.anchor.distance(Vec2::splat(0.5)) < 0.001);
                assert_eq!(cab.style, style);
            }
        }
    }

    #[test]
    fn opened_cab_keeps_java_margins_and_usable_rim_on_all_displays() {
        let cab = Cab {
            id: 8,
            style: CabRadioStyle::RuAnalogAmber,
            anchor: Vec2::new(0.65, 0.83),
            size: 0.20,
            aimed: true,
        };
        for size in [
            Vec2::new(1280., 720.),
            Vec2::new(1080., 1200.),
            Vec2::new(3440., 1440.),
        ] {
            let layout = cab.layout(size, 1.);
            let extent = layout.screen(PANEL) - layout.screen(Vec2::ZERO);
            let scale = (0.84 * size.x / PANEL.x).min(0.72 * size.y / PANEL.y);
            assert!((extent - PANEL * scale).length() < 0.001, "{extent:?}");
            for (part, center, radius) in KNOBS {
                let edge = |extra| layout.screen(center + Vec2::X * (radius + extra));
                assert_eq!(layout.hit(edge(5.5)), Some(part));
                assert_ne!(layout.hit(edge(6.5)), Some(part));
            }
        }
        let start = cab.layout(Vec2::new(1280., 720.), 0.);
        let extent = start.screen(PANEL) - start.screen(Vec2::ZERO);
        assert!((extent.y - 144.0).abs() < 0.001);
        assert!((extent.x * PANEL.y / (extent.y * PANEL.x) - 0.92).abs() < 0.001);
    }

    #[test]
    fn panel_uses_the_same_transform_for_visuals_and_input() {
        let cab = Cab {
            id: 33,
            style: CabRadioStyle::RuAnalogAmber,
            anchor: Vec2::new(0.75, 0.65),
            size: 0.20,
            aimed: true,
        };
        for size in [Vec2::new(640., 360.), Vec2::new(2560., 1080.)] {
            for t in [0., 0.4, 1.] {
                let layout = cab.layout(size, t);
                let p = layout.screen(Vec2::new(329., 142.));
                assert_eq!(layout.hit(p), Some(Control::Frequency));
                let p = layout.screen(Vec2::new(182., 36.));
                assert_eq!(layout.hit(p), Some(Control::Panorama));
                assert_eq!(layout.tune(p), 69_000);
            }
        }
    }
}
