//! Render-only sockets. Snapshot the last submitted pose, never feed it into simulation.
use super::Sector0ClientWorldState;
use crate::infantry::{
    catalog::ClientWeaponCatalog,
    control::active_weapon_state,
    state::{InfantryControlState, weapon_1p_scale},
};
use bevy::prelude::{Resource, Transform, World};
use glam::{DVec3, EulerRot, Quat, Vec3};
use mcrs_minecraft_client::camera::PlayerCamera;
use mcrs_minecraft_entity_visual::CameraMode;
use mcrs_minecraft_render::CameraOrigin;
use sector0_protocol::messages::WeaponShotBroadcastMsg;
use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

#[derive(Clone, Copy)]
pub(crate) struct Origins {
    pub flash: DVec3,
    pub casing: DVec3,
}
#[derive(Resource, Default, Clone)]
pub(crate) struct FxSockets(Arc<RwLock<HashMap<u32, Origins>>>);

impl FxSockets {
    pub(super) fn replace(&self, frame: HashMap<u32, Origins>) {
        if let Ok(mut slots) = self.0.write() {
            *slots = frame;
        }
    }

    pub(crate) fn get(&self, shot: &WeaponShotBroadcastMsg) -> Option<Origins> {
        let fx = *self.0.read().ok()?.get(&shot.shooter_entity_id)?;
        // Ignore an old pose across a teleport or a world change.
        (fx.casing.is_finite()
            && fx
                .flash
                .distance_squared(DVec3::from_array(shot.muzzle_world))
                < 9.)
            .then_some(fx)
    }
}

pub(super) fn local(main: &World, world: &Sector0ClientWorldState) -> Option<Origins> {
    // Both F5 modes take their sockets from the posed world mesh.
    if main
        .get_resource::<CameraMode>()
        .is_some_and(|mode| !mode.is_first_person())
    {
        return None;
    }
    let inf = main.get_resource::<InfantryControlState>()?;
    let cat = main.get_resource::<ClientWeaponCatalog>()?;
    let ws = active_weapon_state(world, inf)?;
    let spec = cat.render_spec(&ws.weapon_id)?;
    // CameraOrigin already includes the interpolated root, stance and step.
    // Preserve its section precision even far from spawn.
    let origin = main.get_resource::<CameraOrigin>()?;
    let camera = main
        .iter_entities()
        .find(|e| e.contains::<PlayerCamera>())?;
    let view = Quat::from_array(camera.get::<Transform>()?.rotation.to_array());
    let eye = DVec3::from_array(origin.section.as_dvec3().to_array()) * 16.
        + DVec3::from_array(origin.offset.as_dvec3().to_array());
    if !eye.is_finite() || !view.is_finite() {
        return None;
    }
    let pose = inf.viewmodel_pose;
    let r = pose.rot_deg;
    let local = Quat::from_euler(
        EulerRot::YXZ,
        r.y.to_radians(),
        r.x.to_radians(),
        r.z.to_radians(),
    );
    let scale = weapon_1p_scale(&ws.weapon_id, cat) / spec.units_per_meter.max(1.);
    let point = |[x, y, z]: [f32; 3]| {
        eye + (view * (pose.pos_m + local * Vec3::new(-x, y, z) * scale)).as_dvec3()
    };
    Some(Origins {
        flash: point(cat.visual_tip(spec, &ws.equipped_attachments[1])),
        casing: point(spec.anchors.eject_port),
    })
}
