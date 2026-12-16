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
    // In a prone or fallen pose the anatomical front may be against
    // the floor. Find the exposed side of this rectangular cross-section.
    if body[2].y_axis.y.abs() < 0.62 {
        let i = match zone {
            0 => 0,
            1 => 2,
            2 => 3,
            3 => 9,
            4 => 6,
            5 => 15,
            6 => 12,
            _ => return None,
        };
        let (a, b) = (body[i], body[i + 1]);
        let along = if zone == 0 { 0.31 } else { 0.52 };
        let center = a.w_axis.truncate().lerp(b.w_axis.truncate(), along);
        let up = (a.w_axis - b.w_axis).truncate().try_normalize()?;
        if let Some(right) = up.cross(Vec3::NEG_Y).try_normalize() {
            let back = right.cross(up);
            let half = if zone == 0 { 4.5 / 16. } else { 2.25 / 16. };
            let width = if matches!(zone, 1 | 2) {
                4.25 / 16.
            } else {
                half
            };
            let rotation = Quat::from_mat4(&a).slerp(Quat::from_mat4(&b), along);
            let local = rotation.inverse() * back;
            let depth = 1.
                / (local.x.abs() / width)
                    .max(local.z.abs() / half)
                    .max(1. / width);
            let axes = glam::Mat3::from_cols(right, up, back);
            return Some(Mat4::from_rotation_translation(
                Quat::from_mat3(&axes),
                center - back * depth,
            ));
        }
    }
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

/// Lower the hips and hinge the spine before reaching. The ankles stay on
/// their supports, and the head follows only part of the torso rotation.
fn lower_to_patient(body: &mut Frames, point: Vec3, blend: f32) {
    let old = *body;
    let pos = |i: usize| old[i].w_axis.truncate();
    let w = blend * super::ease((1.05 - point.y) / 0.55) * super::ease((pos(2).y - 0.58) / 0.3);
    if w <= 0. {
        return;
    }
    let lateral = point.x.clamp(-0.2, 0.2);
    let hip = pos(4).lerp(Vec3::new(lateral * 0.25, 0.394, 0.034), w);
    let old_spine = Quat::from_mat4(&old[2]);
    let tilt = Quat::from_rotation_y(-lateral * 0.95) * Quat::from_rotation_x(-1.087);
    let spine = old_spine.slerp(tilt, w);
    let turn = spine * old_spine.inverse();
    let neck = hip + spine * Vec3::Y * 0.75;
    let head = Quat::from_mat4(&old[0]).slerp(Quat::from_rotation_x(-0.88), w);
    let head_pos =
        neck + (0.5 * (pos(0) + pos(1)) - pos(2)).lerp(head * Vec3::new(0., 0.215, -0.01), w);
    body[0] = super::frame(head_pos + head * Vec3::Y * 0.25, head);
    body[1] = super::frame(head_pos - head * Vec3::Y * 0.25, head);
    body[2] = super::frame(neck, spine);
    body[3] = super::frame(neck.lerp(hip, 0.5), spine);
    body[4] = super::frame(
        hip,
        Quat::from_mat4(&old[4]).slerp(Quat::from_rotation_x(-0.35), w),
    );
    for i in [5, 8] {
        let delta = neck + turn * (pos(i) - pos(2)) - pos(i);
        for m in &mut body[i..i + 3] {
            m.w_axis += delta.extend(0.);
        }
    }
    for (i, side) in [(11, 1.), (14, -1.)] {
        let root = hip + pos(i) - pos(4);
        let ankle = pos(i + 2).lerp(Vec3::new(side * 0.18, 0.014, 0.095), w);
        let pole = (pos(i + 1) - pos(i)).lerp(Vec3::new(side * 0.46, 0., -0.84), w);
        let leg = super::bend(root, ankle, pole);
        let mut rings = limb(root, leg.mid, leg.tip);
        rings[2] = super::frame(
            leg.tip,
            Quat::from_mat4(&old[i + 2]).slerp(Quat::IDENTITY, w),
        );
        body[i..i + 3].copy_from_slice(&rings);
    }
}

/// Translation of the contact surface between consecutive server ticks,
/// in the helper's local space. The face is already at `fraction`.
#[derive(Clone, Copy, Debug, Default)]
pub struct PatientStep {
    pub travel: Vec3,
    pub fraction: f32,
}

impl PatientStep {
    fn wrist(self, offset: Vec3) -> Vec3 {
        let reachable = |v: Vec3| v.normalize_or(Vec3::NEG_Z) * v.length().clamp(0.055, 0.745);
        if self.travel == Vec3::ZERO || !self.travel.is_finite() {
            return reachable(offset);
        }
        // Clamping the interpolated goal creates a kink if only one
        // endpoint is in reach. Interpolate the reachable goals, then
        // solve the elbow once so neither bone changes length.
        let t = super::unit(self.fraction);
        let from = offset - self.travel * t;
        reachable(reachable(from).lerp(reachable(from + self.travel), t))
    }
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
        let mut target = relative * surface;
        // A supine patient can be approached from either side. Use the
        // medic's transverse axis on the exposed plane, so the two cuffs
        // never swap places when the patient is facing the other way.
        if body[2].y_axis.y.abs() < 0.62 {
            let back = target.z_axis.truncate().try_normalize()?;
            if let Some(up) = back.cross(Vec3::NEG_X).try_normalize() {
                target.x_axis = up.cross(back).extend(0.);
                target.y_axis = up.extend(0.);
            }
        }
        target.is_finite().then_some(target)
    }

    pub fn reach_patient(self, body: &mut Frames, face: Mat4, blend: f32) {
        self.reach_moving_patient(body, face, blend, PatientStep::default());
    }

    pub fn reach_moving_patient(
        self,
        body: &mut Frames,
        face: Mat4,
        blend: f32,
        step: PatientStep,
    ) {
        if blend <= 0. {
            return;
        }
        lower_to_patient(body, face.w_axis.truncate(), blend);
        let t = self.contact_phase();
        for (start, side) in [(5, 1.), (8, -1.)] {
            let Some(rings) = body.get_mut(start..start + 3) else {
                continue;
            };
            let [a, mid, b] = rings else { continue };
            let shoulder = a.w_axis.truncate();
            let x = if face.z_axis.y < -0.65 {
                let sign = face.x_axis.x.signum();
                if side > 0. {
                    sign * (self.dressing_x() * sign + 0.144).max(0.074)
                } else {
                    -sign * 0.243
                }
            } else if side > 0. {
                self.dressing_x() - 0.144
            } else {
                0.208
            };
            // The free hand settles first and yields slightly under load.
            // Keep the working palm pinned to the same moving surface.
            let brace = if side < 0. { self.gesture() } else { 0. };
            let target = face.transform_point3(Vec3::new(
                x,
                -0.062 + 0.043 * brace,
                -0.091 - 0.09 * (1. - t) - 0.013 * brace,
            ));
            let hand = shoulder + step.wrist(target - shoulder);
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
    fn helper_steadies_the_surface_independently_of_the_active_hand() {
        let face = Mat4::from_rotation_translation(
            Quat::from_rotation_y(std::f32::consts::PI),
            Vec3::new(0., 1.1, -0.57),
        );
        let at = |progress| {
            let m = TreatmentMotion {
                zone: BodyZone::Thorax,
                item: MedItemKind::FieldPlaster,
                progress,
                weight: 1.,
                other: true,
            };
            BaseMotion::default().solve_with_patient(Some(m), Some(face))
        };
        let a = at(0.56);
        let b = at(0.76);
        assert!(a[7].w_axis.distance(b[7].w_axis) < 0.001);
        assert!(a[10].w_axis.distance(b[10].w_axis) > 0.015);
    }

    // Recorded lateral step, ticks 17 and 18 of an assisted bandage.
    // The wrist leaves the reachable sphere part way through this tick.
    #[test]
    fn fast_patient_crossing_reach_limit_follows_server_wrists() {
        let start = Mat4::from_cols_array(&[
            -0.998536, -0.054090, -0.000029, 0., -0.054013, 0.997131, -0.053026, 0., 0.002897,
            -0.052947, -0.998593, 0., 0.481207, 0.942635, -0.737402, 1.,
        ]);
        let delta = Vec3::X * 0.5289064;
        for slim in [false, true] {
            let base = BaseMotion {
                slim,
                ..Default::default()
            };
            let motion = |t: f32| TreatmentMotion {
                zone: BodyZone::LeftArm,
                item: MedItemKind::AsepticBandage,
                progress: (17. + t) / 61.,
                weight: 1.,
                other: true,
            };
            let surface = |t: f32| Mat4::from_translation(delta * t) * start;
            let a = base.solve_with_patient(Some(motion(0.)), Some(surface(0.)));
            let b = base.solve_with_patient(Some(motion(1.)), Some(surface(1.)));
            for i in 0..=100 {
                let t = i as f32 * 0.01;
                let m = motion(t);
                let mut pose = base.core();
                m.apply_to(&mut pose, 0., 0., slim, 0.);
                m.reach_moving_patient(
                    &mut pose,
                    surface(t),
                    m.sample(0., 0., slim).blend,
                    PatientStep {
                        travel: delta,
                        fraction: t,
                    },
                );
                for j in [7, 10] {
                    let want = a[j].w_axis.lerp(b[j].w_axis, t);
                    let err = want.distance(pose[j].w_axis);
                    assert!(err < 1. / 16., "t={t} joint={j} error={err}");
                    for k in [j - 2, j - 1] {
                        let len = pose[k].w_axis.distance(pose[k + 1].w_axis);
                        assert!((len - 0.375).abs() < 0.0001, "{len}");
                    }
                }
            }
        }
    }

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
    fn prone_patient_exposes_the_upper_surface_instead_of_the_floor() {
        let skin = BaseMotion {
            prone: 1.,
            ..Default::default()
        }
        .solve(None);
        let m = TreatmentMotion {
            zone: BodyZone::Thorax,
            item: MedItemKind::AsepticBandage,
            other: true,
            progress: 0.54,
            weight: 1.,
        };
        let face = m.patient_face(&skin, DVec3::NEG_Z, 0., 0.).unwrap();
        assert!(
            face.w_axis.y > skin[2].w_axis.y && face.z_axis.y < -0.8,
            "{face}"
        );
    }

    #[test]
    fn fallen_arm_does_not_cross_the_helpers_wrists() {
        let patient = BaseMotion {
            prone: 1.,
            ..Default::default()
        }
        .solve(None);
        for j in 0..24 {
            for i in 20..81 {
                let m = TreatmentMotion {
                    zone: BodyZone::LeftArm,
                    item: MedItemKind::AsepticBandage,
                    other: true,
                    progress: i as f32 / 100.,
                    weight: 1.,
                };
                let mut face = m
                    .patient_face(
                        &patient,
                        DVec3::NEG_Z,
                        0.,
                        j as f32 * std::f32::consts::TAU / 24.,
                    )
                    .unwrap();
                face.w_axis = Vec3::new(0., 0.28, -0.79).extend(1.);
                let body = BaseMotion::default().solve_with_patient(Some(m), Some(face));
                let gap = body[7].w_axis.x - body[10].w_axis.x;
                assert!(gap >= 0.26, "heading {j} phase {i} gap {gap}");
            }
        }
    }

    #[test]
    fn lower_to_a_fallen_patient_without_stretching_or_floating() {
        for slim in [false, true] {
            for crouch in [0., 1.] {
                let base = BaseMotion {
                    slim,
                    crouch,
                    ..Default::default()
                };
                let face = Mat4::from_rotation_translation(
                    Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
                    Vec3::new(0.01, 0.28, -0.87),
                );
                let mut last: Option<Frames> = None;
                for i in 0..=100 {
                    let motion = TreatmentMotion {
                        zone: BodyZone::Thorax,
                        item: MedItemKind::AsepticBandage,
                        other: true,
                        progress: 0.54,
                        weight: i as f32 / 100.,
                    };
                    let body = base.solve_with_patient(Some(motion), Some(face));
                    if i == 100 {
                        let target =
                            face.transform_point3(Vec3::new(motion.dressing_x(), 0., -0.062));
                        let gap = body[7].w_axis.truncate().distance(target);
                        assert!(gap < 0.185, "wrist too far from dressing {gap}");
                        assert!(body[2].w_axis.y < 0.94);
                        assert!(body[13].w_axis.y.abs() < 0.03 && body[16].w_axis.y.abs() < 0.03);
                    }
                    for j in [5, 6, 8, 9, 11, 12, 14, 15] {
                        assert!(
                            (body[j].w_axis.distance(body[j + 1].w_axis) - 0.375).abs() < 0.0001
                        );
                    }
                    if let Some(old) = last {
                        for j in 0..17 {
                            let d = body[j].w_axis.distance(old[j].w_axis);
                            assert!(d < 0.05, "{i} {j} {d}");
                        }
                    }
                    last = Some(body);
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
