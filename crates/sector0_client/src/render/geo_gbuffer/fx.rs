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

#[derive(Clone, Copy, Debug)]
pub(crate) struct Origins {
    pub flash: DVec3,
    pub casing: DVec3,
    /// Live posed 3P weapon tactical flashlight `(world_bezel_pos, world_forward_dir)`.
    pub tactical_light: Option<(DVec3, Vec3)>,
    /// Local F5 count label, paired with the exact presentation clock.
    pub check: Option<(f32, DVec3)>,
}
#[derive(Resource, Default, Clone, Debug)]
pub(crate) struct FxSockets(Arc<RwLock<HashMap<u32, Origins>>>);

#[cfg(test)]
#[test]
fn check_anchor_is_local_to_this_player_and_this_frame() {
    let sockets = FxSockets::default();
    let pin = DVec3::new(1_000_000.12, 12.31, -894.3);
    sockets.replace(HashMap::from([(
        19,
        Origins {
            flash: pin,
            casing: pin,
            tactical_light: None,
            check: Some((0.93, pin)),
        },
    )]));
    assert_eq!(sockets.check_anchor(19, 0.93), Some(pin));
    assert_eq!(sockets.check_anchor(18, 0.93), None);
    assert_eq!(sockets.check_anchor(19, 0.97), None);
    sockets.replace(HashMap::new());
    assert_eq!(sockets.check_anchor(19, 0.93), None);
}

#[cfg(test)]
#[test]
fn presentation_fx_f5_uses_matching_world_socket_and_rejects_stale_frames() {
    let sockets = FxSockets::default();
    let flash = DVec3::new(1_000_000.01, 4.0, -30.0);
    let casing = flash + DVec3::X * 0.2;
    sockets.replace(HashMap::from([(
        71,
        Origins {
            flash,
            casing,
            tactical_light: None,
            check: None,
        },
    )]));
    let local = sockets.get_near(71, flash + DVec3::Z).unwrap();
    assert_eq!(local.flash, flash);
    assert_eq!(local.casing, casing);
    assert!(sockets.get_near(72, flash).is_none());
    assert!(sockets.get_near(71, DVec3::ZERO).is_none());
    assert!(sockets.get_near(71, DVec3::NAN).is_none());
}

impl FxSockets {
    pub(crate) fn check_anchor(&self, entity: u32, elapsed: f32) -> Option<DVec3> {
        let (time, point) = self.0.read().ok()?.get(&entity)?.check?;
        (time == elapsed && point.is_finite()).then_some(point)
    }

    pub(super) fn replace(&self, frame: HashMap<u32, Origins>) {
        if let Ok(mut slots) = self.0.write() {
            *slots = frame;
        }
    }

    pub(crate) fn get(&self, shot: &WeaponShotBroadcastMsg) -> Option<Origins> {
        self.get_near(shot.shooter_entity_id, DVec3::from_array(shot.muzzle_world))
    }

    pub(crate) fn get_near(&self, entity: u32, near: DVec3) -> Option<Origins> {
        let fx = *self.0.read().ok()?.get(&entity)?;
        // Ignore an old pose across a teleport or a world change.
        (fx.casing.is_finite() && fx.flash.distance_squared(near) < 9.0).then_some(fx)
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
    use crate::render::viewmodel_pass::{imported_fx, project_foreground, viewmodel_degrees};
    let point = |[x, y, z]: [f32; 3]| pose.pos_m + local * Vec3::new(-x, y, z) * scale;
    let elapsed = main
        .get_resource::<bevy::prelude::Time>()
        .map_or(0., |t| t.elapsed_secs());
    let (flash, casing) = imported_fx(cat, inf, ws, elapsed).unwrap_or_else(|| {
        (
            point(cat.visual_tip(spec, &ws.equipped_attachments[1])),
            point(spec.anchors.eject_port),
        )
    });
    let magnified = cat
        .attachment_def(cat.view_optic(&ws.weapon_id, &ws.equipped_attachments[0]))
        .is_some_and(|o| o.magnification > 1.5);
    let fov = viewmodel_degrees(pose.ads_t, 0., magnified);
    let world_point =
        |p| eye + (view * project_foreground(p, inf.active_fov_deg, fov, 2.5)).as_dvec3();
    Some(Origins {
        flash: world_point(flash),
        casing: world_point(casing),
        tactical_light: None,
        check: None,
    })
}
