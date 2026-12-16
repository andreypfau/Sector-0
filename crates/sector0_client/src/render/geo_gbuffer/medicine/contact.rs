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
        let (part, point) = match m.item {
            AnalginBlister | CharcoalBlister => {
                let t = m.progress;
                let push = ((t - 0.18) / 0.12).clamp(0., 1.) * ((0.44 - t) / 0.10).clamp(0., 1.);
                let angle = Quat::from_rotation_x(0.46 - 0.17 * push)
                    * Quat::from_rotation_z(side * (0.065 + 0.26 * push));
                let center = hand + Vec3::new(-side * 0.106, 0.093, -0.036);
                return Mat4::from_rotation_translation(angle, center);
            }
            CmsKit | IfakMedkit => return self.kit_pose(body),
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
        if matches!(m.item, AluSplint | TourniquetCat | FieldPlaster) && limb {
            let j = match m.zone {
                BodyZone::LeftArm => 9,
                BodyZone::RightArm => 6,
                BodyZone::LeftLeg => 15,
                _ => 12,
            };
            let axis = (body[j + 1].w_axis - body[j].w_axis)
                .truncate()
                .normalize_or(Vec3::NEG_Y);
            let face = if m.presents_leg() && matches!(m.item, AluSplint | TourniquetCat) {
                let x = (body[j].x_axis + body[j + 1].x_axis).truncate();
                x.cross(axis).normalize_or(Vec3::NEG_Z)
            } else {
                m.working_normal(axis)
            };
            let basis = Mat3::from_cols(face.cross(axis), face, axis);
            let hold = Quat::from_mat3(&basis) * Quat::from_rotation_y(side * 0.27 * (1. - press));
            let seat = hand - face * 0.120;
            prop = Mat4::from_rotation_translation(hold, seat);
            if m.item == FieldPlaster && m.presents_arm() {
                let a = ((m.progress - 0.305) / 0.234).clamp(0., 1.);
                let u = a * a * (3. - 2. * a);
                let view = Quat::from_rotation_x(0.80) * Quat::from_rotation_z(-0.08 * side);
                let support = body[if right { 7 } else { 10 }].y_axis.truncate();
                let approach = (1. - ((m.progress - 0.155) / 0.07).clamp(0., 1.)) + u;
                let thumb = hand
                    + Vec3::new(-side * 0.106, -0.010, 0.017)
                    + support * (0.008 + 0.026 * approach);
                prop = Mat4::from_rotation_translation(view.slerp(hold, u), thumb.lerp(seat, u));
            }
        }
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
        let normal = if m.presents_leg() && matches!(m.item, AluSplint | TourniquetCat) {
            x.cross(axis).normalize_or(Vec3::NEG_Z)
        } else {
            m.working_normal(axis)
        };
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
        } else {
            // Keep the contact on the square cross-section. Blend only the
            // orientation through the corner instead of switching face in
            // one frame as the knee turns into the first-person view.
            let nx = axis.cross(z).normalize_or(normal) * q.x.signum();
            let nz = x.cross(axis).normalize_or(normal) * q.z.signum();
            let dx = q.x.abs() / width;
            let dz = q.z.abs() / 2.25;
            let u = (0.5 + (dx - dz) / (dx + dz)).clamp(0., 1.);
            let w = u * u * (3. - 2. * u);
            (nz.lerp(nx, w) * basis.determinant().signum()).normalize_or(normal)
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
