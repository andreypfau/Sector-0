//! Surface anchors and arm motion for assisting a second player.
use super::{Frames, MedItemKind, TreatmentMotion, limb, solve_two_bone_ik};
use glam::{DVec3, Mat4, Quat, Vec3};

pub fn front_surface(body: &Frames, zone: usize) -> Option<Mat4> {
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

fn receiver(body: &Frames, zone: usize) -> Option<Mat4> {
    if let Some(face) = front_surface(body, zone) {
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

impl TreatmentMotion {
    pub fn assists_player(self) -> bool {
        self.other
            && matches!(
                self.item,
                MedItemKind::AsepticBandage | MedItemKind::FieldPlaster
            )
    }

    /// Convert a patient's local skin surface into the helper's local space.
    /// Subtract world coordinates before reducing to f32.
    pub fn patient_face(
        self,
        body: &Frames,
        delta: DVec3,
        yaw: f32,
        patient_yaw: f32,
    ) -> Option<Mat4> {
        if !self.assists_player()
            || !delta.is_finite()
            || !yaw.is_finite()
            || !patient_yaw.is_finite()
        {
            return None;
        }
        let surface = receiver(body, usize::from(self.zone.wire_index()))?;
        let relative = Mat4::from_rotation_y(-yaw)
            * Mat4::from_rotation_translation(Quat::from_rotation_y(patient_yaw), delta.as_vec3());
        let target = relative * surface;
        target.is_finite().then_some(target)
    }

    pub fn reach_patient(self, body: &mut Frames, face: Mat4, blend: f32) {
        if blend <= 0. {
            return;
        }
        let t = self.contact_phase();
        for (start, side) in [(5, 1.), (8, -1.)] {
            let Some(rings) = body.get_mut(start..start + 3) else {
                continue;
            };
            let [a, mid, b] = rings else { continue };
            let shoulder = a.w_axis.truncate();
            let x = if side > 0. {
                self.dressing_x() - 0.144
            } else {
                0.208
            };
            let target = face.transform_point3(Vec3::new(x, -0.062, -0.091 - 0.09 * (1. - t)));
            let v = target - shoulder;
            let hand = shoulder + v.normalize_or(Vec3::NEG_Z) * v.length().clamp(0.055, 0.745);
            let pole = shoulder + Vec3::new(side * 0.68, -0.92, 0.25);
            let elbow = solve_two_bone_ik(shoulder, hand, pole, 0.375, 0.375);
            // The resting elbow has its own support plane. Carry both bone
            // directions into the reach so the last release frame is continuous.
            let previous = mid.w_axis.truncate();
            let upper = super::rig::steer(previous - shoulder, elbow - shoulder, blend);
            let lower = super::rig::steer(b.w_axis.truncate() - previous, hand - elbow, blend);
            let mid = shoulder + upper;
            rings.copy_from_slice(&limb(shoulder, mid, mid + lower));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BodyZone, body_pose::BaseMotion};

    #[test]
    fn both_arms_keep_their_length_through_release_when_the_patient_turns() {
        for slim in [false, true] {
            for item in [MedItemKind::AsepticBandage, MedItemKind::FieldPlaster] {
                for zone in BodyZone::ALL {
                    let base = BaseMotion {
                        slim,
                        yaw: 0.36,
                        ..Default::default()
                    };
                    let patient = BaseMotion::default().solve(None);
                    let mut prev = None;
                    for i in 0..=100 {
                        let t = i as f32 / 100.;
                        let motion = TreatmentMotion {
                            zone,
                            item,
                            progress: 0.55,
                            weight: 1. - t,
                            other: true,
                        };
                        let face = motion
                            .patient_face(&patient, DVec3::new(-0.3, 0., -0.8), base.yaw, 2.4 + t)
                            .expect("patient");
                        let body = base.solve_with_patient(Some(motion), Some(face));
                        for j in [5, 6, 8, 9] {
                            let len = body[j].w_axis.distance(body[j + 1].w_axis);
                            assert!((len - 0.375).abs() < 0.00001, "{j} {len}");
                        }
                        if let Some(old) = prev.as_ref() {
                            let old: &Frames = old;
                            for j in [6, 7, 9, 10] {
                                let d = body[j].w_axis.distance(old[j].w_axis);
                                assert!(d < 0.05, "{zone:?} {item:?} {i} {j} {d}");
                            }
                        }
                        prev = Some(body);
                    }
                }
            }
        }
    }

    #[test]
    fn assisting_returns_both_elbows_to_rest_at_the_end_of_release() {
        for prone in [0., 1.] {
            for slim in [false, true] {
                let base = BaseMotion {
                    slim,
                    prone,
                    ..Default::default()
                };
                let rest = base.solve(None);
                for zone in BodyZone::ALL {
                    let motion = TreatmentMotion {
                        zone,
                        progress: 0.54,
                        weight: 0.,
                        item: MedItemKind::AsepticBandage,
                        other: true,
                    };
                    let target = motion
                        .patient_face(&rest, DVec3::NEG_Z, 0., std::f32::consts::PI)
                        .expect("patient");
                    for weight in [0., 0.00001] {
                        let blend = base.solve_with_patient(
                            Some(TreatmentMotion { weight, ..motion }),
                            Some(target),
                        );
                        for i in 5..11 {
                            let delta = blend[i].w_axis.distance(rest[i].w_axis);
                            assert!(
                                delta < 0.0004,
                                "{prone} {slim} {zone:?} {weight} ring {i} delta {delta}"
                            );
                        }
                    }
                }
            }
        }
    }
}
