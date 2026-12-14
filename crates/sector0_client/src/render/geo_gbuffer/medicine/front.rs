use super::{Action, BodyZone, MedItemKind, ROLL_CORE, avatar};
use crate::geo_mesh::BakedGeoMesh;
use glam::{Mat4, Quat, Vec3};

/// The torso and head use the front face of the base skin. Wrist and shin
/// rings have their own surface solver in contact.rs.
pub(super) fn surface(body: &avatar::Palette, zone: usize) -> Option<Mat4> {
    let (a, b, along, depth) = match zone {
        0 => (0, 1, 0.31, 4.5 / 16.),
        1 => (2, 3, 0.52, 2.25 / 16.),
        2 => (3, 4, 0.52, 2.25 / 16.),
        _ => return None,
    };
    let start = *body.get(a)?;
    let end = *body.get(b)?;
    let point = Vec3::NEG_Z * depth;
    let pos = start
        .transform_point3(point)
        .lerp(end.transform_point3(point), along);
    let up = (start.transform_point3(point) - end.transform_point3(point)).try_normalize()?;
    let lateral = start.x_axis.truncate().lerp(end.x_axis.truncate(), along);
    let back = lateral.cross(up).try_normalize()?;
    let rot = Quat::from_mat3(&glam::Mat3::from_cols(up.cross(back), up, back));
    Some(Mat4::from_rotation_translation(rot, pos))
}

impl Action {
    pub(super) fn fit_front(self, body: &mut avatar::Palette, p: super::Pose) {
        let Some(face) = surface(body, usize::from(self.motion.zone.wire_index())) else {
            return;
        };
        let blend = self.motion.sample(p.crouch, p.prone, false).blend;
        // The player looks down at their own chest. Rotate the complete
        // close-up together so a bent elbow cannot pull a prop off the skin.
        let (angle, offset) = match self.motion.zone {
            BodyZone::Head => (0., Vec3::new(0., 0.035, -0.356)),
            BodyZone::Thorax => (1.23, Vec3::new(0., -0.395, -0.095)),
            _ => (1.06, Vec3::new(0., -0.61, -0.244)),
        };
        let stance = -0.35 * p.crouch - 1.20 * p.prone;
        let eye = Vec3::Y * (1.62 + stance);
        // Crouching reduces the view dip and prone suppresses it. Apply
        // only the missing angle to the close-up, around the same eye.
        let reference = if self.motion.zone == BodyZone::Head {
            18.
        } else {
            68.
        };
        let pitch = -p.pitch.to_degrees();
        let (dip, _) = crate::infantry::camera::treatment_view(
            self.motion.zone.wire_index(),
            true,
            pitch,
            0.5,
            1.,
            stance,
        );
        let correction = (reference - pitch - dip).to_radians();
        let offset = Quat::from_rotation_x(correction) * offset;
        let angle = angle + correction;
        let pivot = face.w_axis.truncate();
        let turn = Quat::IDENTITY.slerp(
            Quat::from_rotation_x(angle) * Quat::from_mat4(&face).inverse(),
            blend,
        );
        let dest = pivot.lerp(eye + offset - self.eye_offset(p, false), blend);
        let local = Mat4::from_rotation_translation(turn, dest - turn * pivot);
        for frame in body.iter_mut() {
            *frame = local * *frame;
        }
    }

    pub(super) fn central_prop(
        self,
        body: &avatar::Palette,
        prop: Mat4,
        mesh: &BakedGeoMesh,
        bones: &[Mat4],
    ) -> Mat4 {
        let m = self.motion;
        let Some(face) = surface(body, usize::from(m.zone.wire_index())) else {
            return prop;
        };
        self.on_surface(body, prop, mesh, bones, face)
    }

    pub(in crate::render::geo_gbuffer) fn on_surface(
        self,
        body: &avatar::Palette,
        prop: Mat4,
        mesh: &BakedGeoMesh,
        bones: &[Mat4],
        face: Mat4,
    ) -> Mat4 {
        let m = self.motion;
        let rolling = m.item == MedItemKind::AsepticBandage;
        let (name, point, offset, angle) = if rolling {
            ("roll_core", ROLL_CORE, 0.062, std::f32::consts::FRAC_PI_2)
        } else {
            (
                "pad_body",
                Vec3::Y * (0.11 / 24.),
                0.004,
                -std::f32::consts::FRAC_PI_2,
            )
        };
        let Some(part) = mesh.bone_by_name.get(name).and_then(|i| bones.get(*i)) else {
            return prop;
        };
        let Some(hand) = body.get(7) else { return prop };
        let center = part.transform_point3(point);
        let target = face.transform_point3(Vec3::new(m.dressing_x(), 0., -offset));
        // Never stretch the arm or detach a prop to span the server's
        // interaction range. Fall back smoothly to the medic's palm.
        let reach = if m.other {
            ((0.216 - target.distance(hand.w_axis.truncate())) / 0.029).clamp(0., 1.)
        } else {
            1.
        };
        let press = m.contact() * reach;
        let rest = hand.transform_point3(Vec3::new(-0.035, -0.026, 0.));
        let rot = Quat::from_mat4(&prop)
            .slerp(Quat::from_mat4(&face) * Quat::from_rotation_x(angle), press);
        Mat4::from_rotation_translation(rot, rest.lerp(target, press) - rot * center)
    }
}
