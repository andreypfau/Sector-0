//! A single presentation track shared by the viewmodel and both local and remote avatars.

use super::{state::COUNT_GESTURE_S, traversal::smooth};
use crate::geo_mesh::BakedGeoMesh;
use glam::{EulerRot, Mat4, Quat, Vec3};

/// All points are in weapon space, before either camera or avatar placement.
/// The object keeps the same material, geometry and slot throughout the gesture.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sample {
    pub delta: Mat4,
    pub grip: Vec3,
    pub normal: Vec3,
    pub label: Vec3,
    pub grasp: f32,
    pub look: f32,
    palm_offset: f32,
    moving: [Option<usize>; 3],
}

impl Sample {
    pub fn moves(self, index: usize) -> bool {
        self.moving.contains(&Some(index))
    }

    /// Conjugate the gesture by the current animated body. This keeps bob and
    /// sway shared by the hand, the mesh and the label, even during a blend.
    pub fn apply(self, bones: &mut [Mat4], frame: Mat4) {
        if self.delta == Mat4::IDENTITY {
            return;
        }
        let delta = frame * self.delta * frame.inverse();
        if delta.is_finite() {
            for (idx, bone) in bones.iter_mut().enumerate() {
                if self.moves(idx) {
                    *bone = delta * *bone;
                }
            }
        }
    }

    /// Keep a little space around the edge on approach. At full contact the
    /// wrist position depends exclusively on the moving surface.
    pub fn wrist(self, rest: Vec3, contact: Vec3, down: Vec3) -> Vec3 {
        rest.lerp(contact, self.grasp) + down * (0.25 * self.grasp * (1. - self.grasp))
    }

    /// Apply after the 3P body, weapon cant and ordinary arm IK have settled.
    pub fn avatar(
        self,
        body: &mut sector0_medical::body_pose::Frames,
        held: Mat4,
        bones: &mut [Mat4],
        slots: &mut [Option<Mat4>; 5],
        slim: bool,
    ) {
        use sector0_medical::body_pose::{frame, limb, supported_limb};
        self.apply(bones, Mat4::IDENTITY);
        if let Some(slot) = slots.last_mut().and_then(Option::as_mut) {
            *slot = self.delta * *slot;
        }
        if self.grasp <= 0. {
            return;
        }
        let [_, _, _, _, _, _, _, _, shoulder, elbow, hand, ..] = body;
        let root = shoulder.w_axis.truncate();
        let normal = held
            .transform_vector3(self.normal)
            .normalize_or(Vec3::NEG_X);
        let contact = held.transform_point3(self.grip)
            + normal * (self.palm_offset - if slim { 0.002 } else { 0. });
        let tip = self.wrist(hand.w_axis.truncate(), contact, Vec3::NEG_Y);
        let pole = elbow
            .w_axis
            .truncate()
            .lerp(root + Vec3::new(-0.41, -0.42, 0.13), self.grasp);
        let arm = supported_limb(root, tip, pole, 0.10);
        for (old, next) in [shoulder, elbow, hand]
            .into_iter()
            .zip(limb(root, arm.mid, arm.tip))
        {
            *old = frame(
                old.w_axis
                    .truncate()
                    .lerp(next.w_axis.truncate(), self.grasp),
                Quat::from_mat4(old).slerp(Quat::from_mat4(&next), self.grasp),
            );
        }
        // Aim the head relative to the existing pitch and lean. Keep its lower
        // edge planted and never change the observer camera or gameplay aim.
        let [top, base, ..] = body;
        let current = Quat::from_mat4(base);
        let neck = base.w_axis.truncate();
        let eye = neck + current * Vec3::Y * 0.2;
        let at = current.conjugate() * (held.transform_point3(self.label) - eye);
        let yaw = (-at.x).atan2((-at.z).max(0.05)).clamp(-0.32, 0.32);
        let pitch = at.y.atan2(at.x.hypot(at.z)).clamp(-0.43, 0.18);
        let q = current * Quat::from_euler(EulerRot::YXZ, yaw * self.look, pitch * self.look, 0.);
        *top = frame(neck + q * Vec3::Y * top.w_axis.truncate().distance(neck), q);
        *base = frame(neck, q);
    }
}

/// Exact time reversal also lets an interrupted gesture start its return
/// from the visible pose, including when interrupted before first contact.
pub(crate) fn travel(elapsed: Option<f32>) -> f32 {
    elapsed
        .filter(|t| t.is_finite())
        .map_or(0., |t| t.min(COUNT_GESTURE_S - t).max(0.))
}

pub(crate) fn label_alpha(elapsed: Option<f32>) -> f32 {
    smooth((travel(elapsed) - 0.585) / 0.225)
}

pub(crate) fn sample(baked: &BakedGeoMesh, elapsed: Option<f32>) -> Option<Sample> {
    let t = travel(elapsed);
    if t <= 0. {
        return None;
    }
    let index = |name: &str| baked.bone_by_name.get(name).copied();
    let slot = index("slot_mag")?;
    let socket = baked.bones.get(slot)?.pivot_m;
    let inset = index("inset");
    let panel = index("panel");
    let internal = baked.bone_by_name.contains_key("s0_art_v3");
    if !socket.is_finite() || (internal && inset.is_none() && panel.is_none()) {
        // Fixed silhouettes (including tube-fed props) have no loose piece.
        return None;
    }
    let moving = [
        Some(slot),
        inset.or(panel),
        inset.and(index("inset_colour")),
    ];
    let compact = socket.z > 0.;
    let (pivot, half, depth) = if let Some(i) = inset {
        // The small colour insert belongs to this part. The other pixel
        // ornament is attached to the body and must stay there.
        (baked.bones.get(i)?.pivot_m, 0.017, 0.112)
    } else if let Some(i) = panel {
        (baked.bones.get(i)?.pivot_m, 0.025, 0.071)
    } else if compact {
        (socket + Vec3::new(0., -0.084, 0.021), 0.020, 0.084)
    } else {
        (socket + Vec3::new(0., -0.083, -0.006), 0.021, 0.083)
    };
    if !pivot.is_finite() {
        return None;
    }
    let grasp = smooth((t - 0.018) / 0.275);
    let drop = smooth((t - 0.325) / 0.228);
    let aside = smooth((t - 0.455) / 0.391);
    let lift = smooth((t - 0.558) / 0.31);
    let look = smooth((t - 0.488) / 0.411);
    let glance = smooth((t - 0.858) / 0.235);
    let distance = if compact { 0.184 } else { 0.132 };
    let shift = Vec3::new(
        -0.244 * aside - 0.006 * glance,
        -distance * drop + (distance + 0.009) * lift + 0.006 * glance,
        -0.019 * drop + if compact { -0.128 } else { 0.049 } * lift,
    );
    let turn = Quat::from_euler(
        EulerRot::YXZ,
        -0.32 * aside + 0.16 * glance,
        0.56 * lift + 0.058 * glance,
        0.58 * aside - 0.071 * glance,
    );
    let delta = Mat4::from_rotation_translation(turn, pivot + shift - turn * pivot);
    let grip = pivot + Vec3::new(-half, if compact { -0.054 } else { -0.045 }, 0.007);
    Some(Sample {
        delta,
        grip: delta.transform_point3(grip),
        normal: turn * Vec3::new(-0.88, -0.46, 0.1).normalize(),
        label: delta.transform_point3(pivot + Vec3::Y * depth),
        grasp,
        look,
        // The end of the square sleeve turns from a corner to the flat cap
        // as the forearm lifts. Roll the contact in as it turns, and reverse
        // the same motion before seating the part again.
        palm_offset: 0.068 - 0.052 * smooth((t - 0.31) / 0.49),
        moving,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infantry::range_asset::load_range10_weapon;
    use crate::{geo_mesh::bake_geo_model, vehicle::catalog::default_assets_root};

    fn legacy(id: &str) -> BakedGeoMesh {
        let path = default_assets_root().join(format!("weapons/{id}/{id}.geo.json"));
        let geo = std::fs::read_to_string(path).unwrap();
        bake_geo_model(&sector0_data::geo::parse_geo_json(&geo).unwrap(), 32.)
    }

    #[test]
    fn check_only_moves_attached_geometry_and_returns_the_same_item() {
        let root = default_assets_root();
        let ak = load_range10_weapon(&root, "ak12_2023").unwrap();
        let ember = load_range10_weapon(&root, "s0_ember").unwrap();
        let m4 = legacy("m4a1_block2");
        let slate = legacy("s0_slate");
        let fixed = legacy("s0_rift");
        assert!(sample(&fixed, Some(1.)).is_none());
        for mesh in [&ak.baked, &ember.baked, &m4, &slate] {
            for time in [
                None,
                Some(-1.),
                Some(0.),
                Some(COUNT_GESTURE_S),
                Some(f32::NAN),
            ] {
                assert!(sample(mesh, time).is_none());
            }
            let held = sample(mesh, Some(COUNT_GESTURE_S * 0.5)).unwrap();
            let moves = |name: &str| held.moves(mesh.bone_by_name[name]);
            assert!(moves("slot_mag"));
            assert!(!moves("weapon_body"));
            if mesh.bone_by_name.contains_key("inset") {
                assert!(moves("inset") && moves("inset_colour"));
                assert!(!moves("pixel_round"));
            }
            if mesh.bone_by_name.contains_key("panel") {
                assert!(moves("panel"));
            }
            let docked = sample(mesh, Some(0.31)).unwrap();
            assert_eq!(docked.grasp, 1.);
            assert_eq!(docked.delta, Mat4::IDENTITY);
            assert!(held.grip.distance(docked.grip) > 0.15);
            let mut last = docked.grip;
            let steps = (COUNT_GESTURE_S * 100.0).round() as usize;
            for i in 1..steps {
                let t = i as f32 * 0.01;
                let s = sample(mesh, Some(t)).unwrap();
                assert!(s.delta.is_finite() && (s.delta.determinant() - 1.).abs() < 1e-4);
                assert!(s.grip.distance(last) < 0.029);
                assert!(s.delta.transform_point3(docked.grip).distance(s.grip) < 1e-5);
                if s.delta != Mat4::IDENTITY {
                    assert_eq!(s.grasp, 1.);
                }
                last = s.grip;
            }
            assert_eq!(last, docked.grip);
        }
    }

    #[test]
    fn check_follows_the_animated_frame_and_the_avatar_palm() {
        let root = default_assets_root();
        let ak = load_range10_weapon(&root, "ak12_2023").unwrap();
        let m4 = legacy("m4a1_block2");
        for mesh in [&ak.baked, &m4] {
            let slot = mesh.bone_by_name["slot_mag"];
            let seat = Mat4::from_translation(mesh.bones[slot].pivot_m);
            let check = sample(mesh, Some(1.02)).unwrap();
            let frame = Mat4::from_rotation_translation(
                Quat::from_rotation_z(-0.31),
                Vec3::new(0.13, 1.36, -0.37),
            );
            let mut bones = vec![frame; mesh.bones.len()];
            check.apply(&mut bones, frame);
            for (index, actual) in bones.iter().enumerate() {
                let expected = if check.moves(index) {
                    frame * check.delta
                } else {
                    frame
                };
                assert!(actual.abs_diff_eq(expected, 1e-5));
            }
            for slim in [false, true] {
                let mut body: sector0_medical::body_pose::Frames =
                    std::array::from_fn(|_| Mat4::IDENTITY);
                let palm = frame.transform_point3(check.grip)
                    + frame.transform_vector3(check.normal) * if slim { 0.014 } else { 0.016 };
                body[8] = Mat4::from_translation(palm + Vec3::new(-0.1, 0.24, 0.37));
                let mut slots = [None, None, None, None, Some(seat)];
                bones.fill(Mat4::IDENTITY);
                check.avatar(&mut body, frame, &mut bones, &mut slots, slim);
                assert!(body[10].w_axis.truncate().distance(palm) < 1e-5);
                assert_eq!(body[7], Mat4::IDENTITY);
                assert!(slots[4].unwrap().abs_diff_eq(bones[slot] * seat, 1e-5));
                assert!(body.iter().all(|m| m.is_finite()));
            }
        }
    }
}
