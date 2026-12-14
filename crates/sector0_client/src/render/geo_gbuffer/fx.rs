//! Render-only sockets. Snapshot the last submitted pose, never feed it into simulation.
use super::{MainWorld, PhysicsTransform, Sector0ClientWorldState};
use crate::infantry::{
    catalog::ClientWeaponCatalog,
    control::active_weapon_state,
    state::{InfantryControlState, weapon_1p_scale},
};
use bevy::prelude::Resource;
use glam::{DVec3, EulerRot, Quat, Vec3};
use mcrs_minecraft_client_world::player::Player;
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

pub(super) fn local(main: &MainWorld, world: &Sector0ClientWorldState) -> Option<Origins> {
    let inf = main.get_resource::<InfantryControlState>()?;
    let cat = main.get_resource::<ClientWeaponCatalog>()?;
    let ws = active_weapon_state(world, inf)?;
    let spec = cat.render_spec(&ws.weapon_id)?;
    let player = main.iter_entities().find(|e| e.contains::<Player>())?;
    let tf = player.get::<PhysicsTransform>()?;
    let eye = DVec3::new(
        tf.translation.x,
        tf.translation.y + 1.62 + f64::from(inf.smooth_eye_offset_m),
        tf.translation.z,
    );
    let view = Quat::from_euler(
        EulerRot::YXZ,
        std::f32::consts::PI - tf.rotation.yaw().to_radians(),
        -tf.rotation.pitch().to_radians(),
        0.,
    );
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
        flash: point(spec.anchors.muzzle_point),
        casing: point(spec.anchors.eject_port),
    })
}
