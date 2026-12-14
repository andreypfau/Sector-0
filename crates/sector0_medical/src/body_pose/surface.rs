//! Contact with the animated skin in coordinates relative to the avatar's feet.
use super::{BodyZone, Frames};
use crate::AnatomicalHit;
use glam::Vec3;

pub fn skin_contact(
    body: &Frames,
    slim: bool,
    start: Vec3,
    end: Vec3,
) -> Option<(f32, AnatomicalHit)> {
    if !start.is_finite() || !end.is_finite() || body.iter().any(|m| !m.is_finite()) {
        return None;
    }
    let dir = (end - start).try_normalize()?;
    let mut distance = start.distance(end);
    let mut result = None;
    let arm = if slim { 0.09375 } else { 0.125 };
    // Match avatar::add_part's segment seams and quad diagonals. Exclude the
    // translucent outer layer (clothes and hair must not affect contact).
    for (first, last, zone, x, z) in [
        (0, 1, BodyZone::Head, 0.25, 0.25),
        (2, 4, BodyZone::Thorax, 0.25, 0.125),
        (5, 7, BodyZone::RightArm, arm, 0.125),
        (8, 10, BodyZone::LeftArm, arm, 0.125),
        (11, 13, BodyZone::RightLeg, 0.125, 0.125),
        (14, 16, BodyZone::LeftLeg, 0.125, 0.125),
    ] {
        let corners = |m: &glam::Mat4| {
            let c = m.w_axis.truncate();
            let a = m.x_axis.truncate() * x;
            let b = m.z_axis.truncate() * z;
            [c + a + b, c + a - b, c - a - b, c - a + b]
        };
        let outer = if matches!(zone, BodyZone::LeftArm | BodyZone::LeftLeg) {
            3
        } else {
            2
        };
        let count = last - first;
        for (i, pair) in body.get(first..=last)?.windows(2).enumerate() {
            let [a, b] = pair else { continue };
            let [a0, a1, a2, a3] = corners(a);
            let [b0, b1, b2, b3] = corners(b);
            let mut face = |quad, side, cap: Option<f32>| {
                let Some((t, u, v)) = quad_contact(start, dir, quad) else {
                    return;
                };
                if t > distance || (result.is_some() && t == distance) {
                    return;
                }
                distance = t;
                let v = cap.unwrap_or(1. - v);
                let torso = zone == BodyZone::Thorax;
                result = Some(AnatomicalHit {
                    zone: if torso && i == 1 {
                        BodyZone::Stomach
                    } else {
                        zone
                    },
                    surface_side: side,
                    // The medical overlay increases U toward local +X on the
                    // chest and toward local -Z on the lateral faces.
                    surface_u: (if side == 0 || side == 5 - outer {
                        1. - u
                    } else {
                        u
                    })
                    .clamp(0.15, 0.85),
                    surface_v: (if torso {
                        v
                    } else {
                        (v + (count - 1 - i) as f32) / count as f32
                    })
                    .clamp(0.15, 0.85),
                });
            };
            face([a0, a1, b1, b0], outer, None);
            face([a1, a2, b2, b1], 0, None);
            face([a2, a3, b3, b2], 5 - outer, None);
            face([a3, a0, b0, b3], 1, None);
            if i == 0 {
                face([a0, a3, a2, a1], 0, Some(1.));
            }
            if i + 1 == count {
                face([b1, b2, b3, b0], 0, Some(0.));
            }
        }
    }
    result.map(|hit| (distance, hit))
}

fn quad_contact(start: Vec3, dir: Vec3, [a, b, c, d]: [Vec3; 4]) -> Option<(f32, f32, f32)> {
    // At bent joints a quad can be non-planar. Keep the nearer triangle.
    let triangle = |first: Vec3, second: Vec3| {
        let x = first - a;
        let y = second - a;
        let p = dir.cross(y);
        let det = x.dot(p);
        if det.abs() < 1e-8 {
            return None;
        }
        let delta = start - a;
        let u = delta.dot(p) / det;
        if !(-1e-6..=1.000001).contains(&u) {
            return None;
        }
        let q = delta.cross(x);
        let v = dir.dot(q) / det;
        let t = y.dot(q) / det;
        (v >= -1e-6 && u + v <= 1.000001 && t >= 0. && t.is_finite()).then_some((t, u, v))
    };
    let left = triangle(d, c).map(|(t, u, v)| (t, v, u + v));
    let right = triangle(c, b).map(|(t, u, v)| (t, u + v, u));
    [left, right]
        .into_iter()
        .flatten()
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MedItemKind;
    use crate::body_pose::{BaseMotion, TreatmentMotion};
    use glam::Quat;

    #[test]
    fn prone_skin_leaves_the_standing_head_space_empty() {
        let upright = BaseMotion::default().solve(None);
        let prone = BaseMotion {
            prone: 1.,
            ..Default::default()
        }
        .solve(None);
        let center = (upright[0].w_axis + upright[1].w_axis).truncate() * 0.5;
        let across = |f| skin_contact(f, false, center - Vec3::Z, center + Vec3::Z);
        let (distance, hit) = across(&upright).expect("standing face");
        assert_eq!((hit.zone, hit.surface_side), (BodyZone::Head, 0));
        assert!((distance - 0.75).abs() < 0.001);
        assert!(across(&prone).is_none());
        let head = (prone[0].w_axis + prone[1].w_axis).truncate() * 0.5;
        let (_, hit) = skin_contact(&prone, false, head - Vec3::X, head).expect("prone head");
        assert_eq!(hit.zone, BodyZone::Head);
    }

    #[test]
    fn bent_sleeves_follow_the_wrist_through_rotation_and_mirror() {
        for slim in [true, false] {
            for (zone, wrist) in [(BodyZone::LeftArm, 10), (BodyZone::RightArm, 7)] {
                for yaw in [0_f32, 0.78, -2.61] {
                    let p = BaseMotion {
                        slim,
                        yaw,
                        ..Default::default()
                    };
                    let body = p.solve(Some(TreatmentMotion {
                        zone,
                        item: MedItemKind::AsepticBandage,
                        progress: 0.54,
                        weight: 1.,
                        other: false,
                    }));
                    let point = body[wrist]
                        .w_axis
                        .truncate()
                        .lerp(body[wrist - 1].w_axis.truncate(), 0.20);
                    let start = point - (Quat::from_rotation_y(yaw) * Vec3::Z) * 0.45;
                    let (t, hit) = skin_contact(&body, slim, start, point).expect("sleeve");
                    assert_eq!(hit.zone, zone);
                    assert!(hit.surface_v >= 0. && hit.surface_v <= 0.5);
                    assert!(
                        skin_contact(
                            &body,
                            slim,
                            start,
                            start + (point - start).normalize() * (t - 0.01)
                        )
                        .is_none()
                    );
                    assert!(skin_contact(&p.solve(None), slim, start, point).is_none());
                }
            }
        }
    }

    #[test]
    fn reject_invalid_or_collapsed_segments() {
        let mut b = BaseMotion::default().solve(None);
        let point = Vec3::Y * 1.6;
        assert!(skin_contact(&b, false, point, point).is_none());
        assert!(skin_contact(&b, false, point, Vec3::NAN).is_none());
        b[0].x_axis.x = f32::NAN;
        assert!(skin_contact(&b, false, point - Vec3::Z, point + Vec3::Z).is_none());
    }
}
