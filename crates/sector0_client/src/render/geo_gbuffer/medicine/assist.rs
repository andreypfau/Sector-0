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
