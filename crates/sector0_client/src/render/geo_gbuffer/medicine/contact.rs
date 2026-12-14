use super::{Action, BodyZone, MedItemKind, avatar};
use crate::geo_mesh::BakedGeoMesh;
use glam::{Mat3, Mat4, Quat, Vec3};

impl Action {
    /// Resolve contact after local camera fitting and after the animated
    /// part has moved inside the item. The observer uses the same solver.
    pub(in crate::render::geo_gbuffer) fn held_prop(
        self,
        body: &avatar::Palette,
        slim: bool,
        prop: Mat4,
        mesh: &BakedGeoMesh,
        bones: &[Mat4],
    ) -> Mat4 {
        use MedItemKind::*;
        let m = self.motion;
        if m.central_dressing() {
            return self.central_prop(body, prop, mesh, bones);
        }
        if m.other || m.item == AsepticBandage || m.weight <= 0. {
            return prop;
        }
        let left = matches!(m.zone, BodyZone::LeftArm | BodyZone::LeftLeg);
        let limb = m.presents_arm() || m.presents_leg();
        let right = if m.item.is_blister() {
            !left
        } else {
            !limb || left
        };
        let hand = body[if right { 7 } else { 10 }].w_axis.truncate();
        let side = if right { 1. } else { -1. };
        let grip = Quat::from_rotation_y(side * 0.34) * Quat::from_rotation_x(0.52);
        let top = hand + Vec3::new(-side * 0.062, 0.12, -0.032);
        let (part, point) = match m.item {
            AnalginBlister | CharcoalBlister => {
                return Mat4::from_rotation_translation(grip, top);
            }
            CmsKit | IfakMedkit => {
                // Both hinges belong on the far edge. The pouch is stored
                // upright in the asset, the case is already lying flat.
                let base = grip * Quat::from_rotation_y(std::f32::consts::PI);
                let center = hand + Vec3::new(-side * 0.095, 0.062, -0.062);
                if m.item == CmsKit {
                    return Mat4::from_rotation_translation(base, center);
                }
                let flat = base * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
                return Mat4::from_rotation_translation(
                    flat,
                    center - flat * Vec3::Y * (3.2 / 24.),
                );
            }
            AdrenalineSyringe => ("needle", Vec3::new(0., 0.7, -2.88)),
            MorphineSyringe => ("needle", Vec3::new(0., 0.75, -2.88)),
            FieldPlaster => ("pad_body", Vec3::new(0., 0.11, 0.)),
            TourniquetCat => ("strap_loop", Vec3::ZERO),
            AluSplint => ("splint_lower", Vec3::ZERO),
            _ => return prop,
        };
        // Until contact, seat the animated barrel on the final wrist cap.
        // The wrist moves again when the first-person view is fitted.
        let mut prop = prop;
        if m.item.is_syringe()
            && let Some(glass) = mesh
                .bone_by_name
                .get("barrel_glass")
                .and_then(|i| bones.get(*i))
        {
            let wrist = body[if right { 7 } else { 10 }];
            let seat = wrist.transform_point3(Vec3::new(-side * 0.02, -0.018, 0.));
            let center = (prop * *glass).transform_point3(Vec3::Y * (point.y / 24.));
            prop.w_axis += (seat - center).extend(0.);
        }
        let press = m.contact();
        if !limb || press <= 0. {
            return prop;
        }
        let Some(frame) = mesh.bone_by_name.get(part).and_then(|i| bones.get(*i)) else {
            return prop;
        };
        let j = match m.zone {
            BodyZone::LeftArm => 9,
            BodyZone::RightArm => 6,
            BodyZone::LeftLeg => 15,
            BodyZone::RightLeg => 12,
            _ => return prop,
        };
        let (a, b) = (body[j], body[j + 1]);
        let t = m.contact_along();
        let Some(axis) = (b.w_axis - a.w_axis).truncate().try_normalize() else {
            return prop;
        };
        // The elbow and wrist rings twist independently. Interpolate the same
        // four corners as the skin, retaining the slim variant's width.
        let x = a.x_axis.truncate().lerp(b.x_axis.truncate(), t);
        let z = a.z_axis.truncate().lerp(b.z_axis.truncate(), t);
        let basis = Mat3::from_cols(x, axis, z);
        if basis.determinant().abs() < 0.001 {
            return prop;
        }
        let normal = m.working_normal(axis);
        let q = basis.inverse() * normal;
        let width = if slim && m.presents_arm() { 1.75 } else { 2.25 };
        let extent = (q.x.abs() / width).max(q.z.abs() / 2.25) * 16.;
        if extent < 0.001 {
            return prop;
        }
        let radial = (x * q.x + z * q.z) / extent;
        let center = a.w_axis.truncate().lerp(b.w_axis.truncate(), t);
        let needle = matches!(m.item, AdrenalineSyringe | MorphineSyringe);
        let face = if needle {
            normal
        } else if q.x.abs() / width > q.z.abs() / 2.25 {
            axis.cross(z).normalize_or(normal) * q.x.signum() * basis.determinant().signum()
        } else {
            x.cross(axis).normalize_or(normal) * q.z.signum() * basis.determinant().signum()
        };
        let target = if needle {
            Mat3::from_cols(axis.cross(face), axis, face)
        } else {
            Mat3::from_cols(face.cross(axis), face, axis)
        };
        let rot = Quat::from_mat4(&prop).slerp(Quat::from_mat3(&target), press);
        let contact = center + radial + face * 0.002;
        let local = frame.transform_point3(point / 24.);
        let origin = prop.w_axis.truncate().lerp(contact - rot * local, press);
        Mat4::from_rotation_translation(rot, origin)
    }
}
