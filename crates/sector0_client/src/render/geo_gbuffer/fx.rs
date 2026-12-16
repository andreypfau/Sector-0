//! Render-only sockets. Snapshot the last submitted pose, never feed it into simulation.
use super::Sector0ClientWorldState;
use crate::infantry::{
    catalog::ClientWeaponCatalog,
    control::active_weapon_state,
    state::{InfantryControlState, weapon_1p_scale},
};
use bevy::prelude::{Resource, World};
use glam::{DVec3, EulerRot, Quat, Vec3};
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
    /// Live posed 3P weapon tactical flashlight `(world_bezel_pos, world_forward_dir)`.
    pub tactical_light: Option<(DVec3, Vec3)>,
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

    pub(crate) fn tactical_light(&self, entity_key: u32, near_pos: DVec3) -> Option<(DVec3, Vec3)> {
        let (pos, dir) = self.0.read().ok()?.get(&entity_key)?.tactical_light?;
        (pos.is_finite()
            && dir.is_finite()
            && dir.length_squared() > 0.5
            && pos.distance_squared(near_pos) < 9.0)
            .then_some((pos, dir.normalize()))
    }
}

pub(super) fn local(
    main: &World,
    world: &Sector0ClientWorldState,
    cam_rot: Option<bevy::math::Quat>,
) -> Option<Origins> {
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
    let view = Quat::from_array(cam_rot?.to_array());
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
        tactical_light: None,
    })
}
