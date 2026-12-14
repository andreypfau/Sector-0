//! Resolve the patient after both local and remote bodies have been extracted.
//! The contact frame is presentation-only and never authorizes or retargets a hold.
use super::super::{local::View, peer_draw::PeerDraw};
use super::pose;
use glam::DVec3;

pub(in crate::render::geo_gbuffer) fn pair(
    peers: &mut [PeerDraw],
    world: &crate::protocol_bridge::Sector0ClientWorldState,
) {
    if world.medical_timelines.is_empty() {
        return;
    }
    for i in 0..peers.len() {
        let Some(actor) = peers.get(i) else { continue };
        let Some(action) = actor.pose.treatment.filter(|a| a.motion.assists_player()) else {
            continue;
        };
        let Some(sync) = world
            .medical_pose(actor.entity)
            .filter(|s| s.target_kind == 1)
        else {
            continue;
        };
        let Some(patient) = peers.iter().find(|p| {
            p.entity == sync.target_id
                && !p
                    .local
                    .as_ref()
                    .is_some_and(|l| matches!(l.view, View::First { .. }))
        }) else {
            continue;
        };
        // Keep the eye pass in the same world location as the complete
        // shadow body. Its render origin is offset to clear the near plane.
        if let Some(sample) = world.aid_contact(
            actor.entity,
            action.motion.progress * f32::from(sync.duration_ticks),
        ) {
            let first = actor
                .local
                .as_ref()
                .is_some_and(|l| matches!(l.view, View::First { .. }));
            let origin = if first {
                peers
                    .iter()
                    .find(|p| {
                        p.entity == actor.entity
                            && p.local
                                .as_ref()
                                .is_some_and(|l| matches!(l.view, View::Shadow))
                    })
                    .map_or(actor.pos, |p| p.pos)
            } else {
                actor.pos
            };
            let root = DVec3::from_array(origin);
            let mut face = sample.face;
            let adjustment = glam::Quat::from_rotation_y(-actor.yaw)
                * (root - DVec3::from_array(actor.pos)).as_vec3();
            face.w_axis += adjustment.extend(0.);
            let target = root + sample.feet_delta;
            // Do not move a local camera, a fallen mesh or a second actor
            // performing its own action. Preserve separate gameplay positions.
            if !first
                && patient.local.is_none()
                && patient.fallen.is_none()
                && patient.pose.treatment.is_none()
                && target.distance_squared(DVec3::from_array(patient.pos)) < 0.55 * 0.55
                && let Some(other) = peers.iter_mut().find(|p| p.entity == sync.target_id)
            {
                other.pos = target.to_array();
            }
            if let Some(draw) = peers.get_mut(i) {
                draw.pose.aid = Some(face);
                draw.pose.aid_step = sample.step;
            }
            continue;
        }
        let body = patient
            .fallen
            .as_deref()
            .copied()
            .unwrap_or_else(|| pose::unarmed(patient.pose, patient.skin.slim));
        let delta = DVec3::from_array(patient.pos) - DVec3::from_array(actor.pos);
        let face = action
            .motion
            .patient_face(&body, delta, actor.yaw, patient.yaw);
        if let Some(draw) = peers.get_mut(i) {
            draw.pose.aid = face;
        }
    }
}
