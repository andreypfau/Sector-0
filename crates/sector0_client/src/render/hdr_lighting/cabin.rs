//! Seat-local daylight and powered displays. All distances are in blocks.
use super::ExtractedHdrEnv;
use crate::protocol_bridge::Sector0ClientWorldState;
use crate::tactical::radio_ew::RadioEwState;
use crate::vehicle::catalog::VehicleSpecCatalog;
use crate::vehicle::control::{VehicleCameraMode, VehicleControlState};
use bevy::render::MainWorld;
use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Quat, Vec3};
use sector0_data::vehicle::{CabRadioDef, CabRadioStyle};

#[repr(C)]
#[derive(Default, Debug, Clone, Copy, Pod, Zeroable)]
pub(super) struct CabLight {
    eye: [f32; 4],
    x: [f32; 4],
    y: [f32; 4],
    z: [f32; 4],
}

fn active(env: &ExtractedHdrEnv, ctrl: &VehicleControlState) -> bool {
    env.world_shown
        && env.config.resolve().use_hdr_pipeline
        && env.field_lighting()
        && !env.tactical_overhead_active
        && !env.live_feed
        && ctrl.seated_vehicle_id.is_some()
        && ctrl.camera_mode == VehicleCameraMode::FirstPersonCab
        && !ctrl.first_person_optics
}

/// Build a world-to-cabin rotation and a camera offset relative to the radio.
/// Subtract large world coordinates in f64 before converting to block units.
fn space(panel: &CabRadioDef, u: f32, hull: Quat, from_hull: DVec3, on: bool) -> Option<CabLight> {
    if !u.is_finite() || u <= 0. || !hull.is_finite() || !hull.is_normalized() {
        return None;
    }
    let center = Vec3::from_array(panel.center_u) * Vec3::new(-1., 1., 1.) / u;
    let eye = hull.inverse() * from_hull.as_vec3() - center;
    let half = Vec3::from_array(panel.half_extents_u) / u;
    if !eye.is_finite()
        || eye.length_squared() > 5.76
        || !half.is_finite()
        || half.min_element() <= 0.
    {
        return None;
    }
    let mode = match (on, panel.style) {
        (false, _) => 1.,
        (true, CabRadioStyle::RuAnalogAmber) => 2.,
        (true, CabRadioStyle::UsaTacticalGreen) => 3.,
    };
    Some(CabLight {
        eye: eye.extend(mode).to_array(),
        x: (hull * Vec3::X).extend(center.x).to_array(),
        y: (hull * Vec3::Y).extend(half.x).to_array(),
        z: (hull * Vec3::Z).extend(half.y).to_array(),
    })
}

pub(super) fn extract(main: &MainWorld, env: &ExtractedHdrEnv) -> Option<(u32, CabLight)> {
    let ctrl = main.get_resource::<VehicleControlState>()?;
    if !active(env, ctrl) {
        return None;
    }
    let id = ctrl.seated_vehicle_id?;
    let vehicle = main
        .get_resource::<Sector0ClientWorldState>()?
        .vehicles
        .get(&id)?;
    if vehicle.is_knocked_out() {
        return None;
    }
    let spec = main
        .get_resource::<VehicleSpecCatalog>()?
        .get(&vehicle.spec_id)?;
    let panel = spec.cab_radio.as_ref()?;
    let seat = ctrl.seated_seat_id.as_deref()?;
    if !spec
        .seats
        .iter()
        .any(|s| s.id == seat && s.parent_bone == panel.parent_bone)
    {
        return None;
    }
    let on = main
        .get_resource::<RadioEwState>()
        .is_some_and(|radio| radio.cab_powered(id));
    let offset = ctrl.last_camera_world_pos - DVec3::from_array(vehicle.smooth_pos());
    let light = space(
        panel,
        spec.units_per_meter,
        vehicle.smooth_hull_quat(),
        offset,
        on,
    )?;
    Some((id, light))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vehicle::catalog::default_assets_root;
    use glam::Vec4;

    #[test]
    fn cab_space_tracks_the_authored_radio_after_rotation_and_floating_origin_rebase() {
        let catalog = VehicleSpecCatalog::load_from_assets(&default_assets_root());
        for (id, style) in [("bm21_grad", 2.), ("m142_himars", 3.)] {
            let spec = catalog.get(id).unwrap();
            let panel = spec.cab_radio.as_ref().unwrap();
            let u = spec.units_per_meter;
            let center = Vec3::from_array(panel.center_u) * Vec3::new(-1., 1., 1.) / u;
            let seat = spec.seats.iter().find(|s| s.id == "driver_main").unwrap();
            let eye = Vec3::from_array(seat.eye_pos) * Vec3::new(-1., 1., 1.) / u;
            let hull = Quat::from_euler(glam::EulerRot::YXZ, 1.3, -0.07, 0.13);
            let position = DVec3::new(1_112_933., 77., -11_105_100.);
            let camera = position + (hull * eye).as_dvec3();
            let lit = space(panel, u, hull, camera - position, true).unwrap();
            assert_eq!(lit.eye[3], style);
            let from_camera = hull * (center - eye);
            let local = Vec3::from_array(lit.eye[..3].try_into().unwrap())
                + Vec3::new(
                    Vec4::from(lit.x).truncate().dot(from_camera),
                    Vec4::from(lit.y).truncate().dot(from_camera),
                    Vec4::from(lit.z).truncate().dot(from_camera),
                );
            assert!(local.length() < 0.00001);
            let dim = space(panel, u, hull, camera - position, false).unwrap();
            assert_eq!(dim.eye[3], 1.);
            assert!(space(panel, 0., hull, camera - position, true).is_none());
            assert!(space(panel, u, hull, DVec3::splat(f64::NAN), true).is_none());
            assert!(space(panel, u, hull, DVec3::splat(18.), true).is_none());
        }
    }

    #[test]
    fn cabin_excludes_maps_remote_feeds_optics_and_third_person() {
        let mut env = ExtractedHdrEnv {
            world_shown: true,
            ..Default::default()
        };
        let mut ctrl = VehicleControlState {
            seated_vehicle_id: Some(8),
            camera_mode: VehicleCameraMode::FirstPersonCab,
            ..Default::default()
        };
        assert!(active(&env, &ctrl));
        env.tactical_overhead_active = true;
        assert!(!active(&env, &ctrl));
        env.tactical_overhead_active = false;
        env.live_feed = true;
        assert!(!active(&env, &ctrl));
        env.live_feed = false;
        ctrl.first_person_optics = true;
        assert!(!active(&env, &ctrl));
        ctrl.first_person_optics = false;
        ctrl.camera_mode = VehicleCameraMode::ThirdPersonBack;
        assert!(!active(&env, &ctrl));
        ctrl.camera_mode = VehicleCameraMode::FirstPersonCab;
        env.config.preset = super::super::Sector0ShaderPreset::Off;
        assert!(!active(&env, &ctrl));
        assert_eq!(bytemuck::bytes_of(&CabLight::default()), &[0; 64]);
    }
}
