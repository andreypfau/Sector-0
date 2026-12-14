//! Resolve the patient after both local and remote bodies have been extracted.
//! The contact frame is presentation-only and never authorizes or retargets a hold.
use super::super::{local::View, peer_draw::PeerDraw};
use super::{Action, MedItemKind, avatar, front, pose};
use glam::{DVec3, Mat4, Quat, Vec3};
use sector0_medical::body_pose::solve_two_bone_ik;

pub(in crate::render::geo_gbuffer) fn pair(
    peers: &mut [PeerDraw],
    world: &crate::protocol_bridge::Sector0ClientWorldState,
) {
    if world.medical_timelines.is_empty() {
        return;
    }
    for i in 0..peers.len() {
        let Some(actor) = peers.get(i) else { continue };
        let Some(action) = actor.pose.treatment.filter(|a| {
            a.motion.other
                && matches!(
                    a.motion.item,
                    MedItemKind::AsepticBandage | MedItemKind::FieldPlaster
                )
        }) else {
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
        let zone = usize::from(action.motion.zone.wire_index());
        let Some(frame) = receiver(&body, zone) else {
            continue;
        };
        let delta = (DVec3::from_array(patient.pos) - DVec3::from_array(actor.pos)).as_vec3();
        let relative = Mat4::from_rotation_y(-actor.yaw)
            * Mat4::from_rotation_translation(Quat::from_rotation_y(patient.yaw), delta);
        let face = relative * frame;
        if face.is_finite()
            && let Some(draw) = peers.get_mut(i)
        {
            draw.pose.aid = Some(face);
        }
    }
}

fn receiver(body: &avatar::Palette, zone: usize) -> Option<Mat4> {
    if let Some(face) = front::surface(body, zone) {
        return Some(face);
    }
    let i = match zone {
        3 => 9,
        4 => 6,
        5 => 15,
        6 => 12,
        _ => return None,
    };
    let (a, b) = (*body.get(i)?, *body.get(i + 1)?);
    let point = Vec3::NEG_Z * (2.25 / 16.);
    let center = a
        .transform_point3(point)
        .lerp(b.transform_point3(point), 0.52);
    Some(Mat4::from_rotation_translation(
        Quat::from_mat4(&a).slerp(Quat::from_mat4(&b), 0.52),
        center,
    ))
}

impl Action {
    pub(super) fn reach_patient(self, body: &mut avatar::Palette, face: Mat4, blend: f32) {
        let t = self.motion.contact_phase();
        for (start, side) in [(5, 1.), (8, -1.)] {
            let Some(rings) = body.get_mut(start..start + 3) else {
                continue;
            };
            let [a, _, b] = rings else { continue };
            let shoulder = a.w_axis.truncate();
            let x = if side > 0. {
                self.motion.dressing_x() - 0.144
            } else {
                0.208
            };
            let target = face.transform_point3(Vec3::new(x, -0.062, -0.091 - 0.09 * (1. - t)));
            let v = b.w_axis.truncate().lerp(target, blend) - shoulder;
            let hand = shoulder + v.normalize_or(Vec3::NEG_Z) * v.length().clamp(0.055, 0.745);
            let pole = shoulder + Vec3::new(side * 0.68, -0.92, 0.25);
            let elbow = solve_two_bone_ik(shoulder, hand, pole, 0.375, 0.375);
            rings.copy_from_slice(&avatar::limb(shoulder, elbow, hand));
        }
    }
}
