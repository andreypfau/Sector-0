//! A strip made of quads with a moving end. Each edge of a quad uses the
//! skin's two actual joint frames, so the cloth flexes with the lower limb.
//! All turns share one mesh, material and draw, including in the shadow pass.
use super::avatar;
use crate::geo_mesh::{BakedGeoMesh, GeoVertex};
use glam::{Mat4, Vec3};
use sector0_medical::{BodyZone, body_pose::Winding};

pub(in crate::render::geo_gbuffer) const KEY: &str = "dressing:limb_bandage";
const STEPS: usize = Winding::EDGES * 2;
const LEAD: usize = 3;
pub(in crate::render::geo_gbuffer) fn mesh() -> BakedGeoMesh {
    let mut mesh = BakedGeoMesh {
        vertices: Vec::with_capacity(STEPS * 8),
        indices: Vec::with_capacity(STEPS * 36),
        bones: vec![],
        bone_by_name: Default::default(),
        units_per_meter: 16.,
    };
    // Opaque woven panels from the existing 128 px applied_bandage_wrap atlas.
    let swatches = [
        (77., 18.),
        (19., 24.),
        (109., 24.),
        (35., 30.),
        (49., 1.),
        (106., 1.),
        (52., 30.),
        (103., 30.),
    ];
    for (edge, (x, y)) in swatches.into_iter().enumerate() {
        for half in 0..2 {
            let from = (edge * 2 + half) as u32;
            let base = mesh.vertices.len() as u32;
            for (bone_idx, u, v) in [
                (from, 0., -1.),
                (from + 1, 1., -1.),
                (from + 1, 1., 1.),
                (from, 0., 1.),
            ] {
                mesh.vertices.push(GeoVertex {
                    pos: [0., v, 0.],
                    normal: Vec3::Z.to_array(),
                    uv: [
                        (x + 0.5 + (half as f32 + u) * 7.5) / 128.,
                        (y + 2.5 + v * 2.) / 128.,
                    ],
                    bone_idx,
                    deco_bit: -1,
                    heat: 0.73,
                    _pad: 0.,
                });
            }
            // Turn both edges back under the cloth so that a bare sleeve
            // and a skin with a second layer meet the same strip.
            for i in base..base + 4 {
                if let Some(mut vertex) = mesh.vertices.get(i as usize).copied() {
                    vertex.pos[2] = -0.043;
                    vertex.normal = [0., vertex.pos[1], 0.];
                    mesh.vertices.push(vertex);
                }
            }
            // Mirroring the winding direction reverses the order on one side.
            for [a, b, c, d] in [[0, 1, 2, 3], [4, 5, 1, 0], [3, 2, 6, 7]] {
                mesh.indices
                    .extend([a, b, c, a, c, d, c, b, a, d, c, a].map(|i| base + i));
            }
        }
    }
    // The slack between the last laid edge and the rolling core shares
    // the same woven swatch and draw call. It has no turned-under edges.
    let patch = mesh.vertices.get(..4).unwrap_or_default().to_vec();
    for i in 0..LEAD {
        let start = mesh.vertices.len() as u32;
        for mut v in patch.iter().copied() {
            v.bone_idx += (STEPS + i) as u32;
            mesh.vertices.push(v);
        }
        mesh.indices
            .extend([0, 1, 2, 0, 2, 3, 2, 1, 0, 3, 2, 0].map(|i| start + i));
    }
    mesh
}

pub(in crate::render::geo_gbuffer) fn draw_frames(
    body: &avatar::Palette,
    zone: usize,
    w: f32,
    slim: bool,
    roll: Option<(usize, Vec3, f32)>,
) -> Option<[Mat4; STEPS + 1 + LEAD]> {
    let strip = frames(body, zone, w, slim)?;
    let edge = strip[STEPS];
    let mut draw = [edge; STEPS + 1 + LEAD];
    draw[..=STEPS].copy_from_slice(&strip);
    if let Some((_, center, weight)) = roll.filter(|(id, _, _)| *id == zone) {
        let start = edge.w_axis.truncate();
        let delta = center - start;
        let reach = delta.length();
        // Let the strip fall away as a cancelled action unravels. Never
        // draw a long ribbon across the player on the way back to rest.
        // A hand circling past the fingertips feeds a longer lead
        // than two hands passing the roll around a leg.
        let release = if matches!(zone, 3 | 4) { 0.76 } else { 0.49 };
        let tension = weight * ((release - reach) / 0.11).clamp(0., 1.);
        if tension <= 0. || reach <= 0.032 {
            return Some(draw);
        }
        let pull = delta.normalize_or_zero() * (reach - 0.032).max(0.) * tension;
        let across = edge.y_axis.truncate();
        let bend =
            (edge.z_axis.truncate() * 0.03 - Vec3::Y * 0.02) * pull.length().min(0.12) / 0.12;
        for (i, frame) in draw.iter_mut().skip(STEPS + 1).enumerate() {
            let t = (i + 1) as f32 / LEAD as f32;
            let position = start + pull * t + bend * (4. * t * (1. - t));
            frame.w_axis = position.extend(1.);
            frame.y_axis = (across * (1. - 0.25 * t * tension)).extend(0.);
        }
    }
    Some(draw)
}

fn frames(body: &avatar::Palette, zone: usize, w: f32, slim: bool) -> Option<[Mat4; STEPS + 1]> {
    let zone = *BodyZone::ALL.get(zone)?;
    let (a, b, arm) = match zone {
        BodyZone::LeftArm => (9, 10, true),
        BodyZone::RightArm => (6, 7, true),
        BodyZone::LeftLeg => (15, 16, false),
        BodyZone::RightLeg => (12, 13, false),
        _ => return None,
    };
    let mid = body[a];
    let end = body[b];
    let half = if arm { 0.157 } else { 0.113 };
    let width = if arm && slim { 1.75 } else { 2.25 };
    let limit = w.clamp(0., 1.);
    Some(std::array::from_fn(|i| {
        // Collapse the unused tail onto the leading edge. Earlier turns stay
        // fixed instead of scaling as the wrist advances.
        let t = (i as f32 / STEPS as f32).min(limit);
        let path = Winding::at(zone, t);
        let margin = 0.004 + t * 0.006;
        let offset = path.corner * Vec3::new(width / 16. + margin, 0., 2.25 / 16. + margin);
        let start = mid.transform_point3(offset);
        let finish = end.transform_point3(offset);
        let normal = mid
            .transform_vector3(path.corner)
            .lerp(end.transform_vector3(path.corner), path.along)
            .normalize_or(Vec3::Z);
        let across = finish - start;
        let tangent = across.cross(normal).normalize_or(Vec3::X);
        let center = start.lerp(finish, path.along);
        Mat4::from_cols(
            tangent.extend(0.),
            (across * half).extend(0.),
            normal.extend(0.),
            center.extend(1.),
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_edges_fold_in_to_meet_the_sleeve_under_the_outer_skin_layer() {
        let strip = mesh();
        for step in 0..=STEPS {
            for y in [-1., 1.] {
                assert!(
                    strip
                        .vertices
                        .iter()
                        .any(|v| v.bone_idx == step as u32 && v.pos[1] == y && v.pos[2] < -0.035)
                );
            }
        }
    }

    #[test]
    fn strip_stays_on_the_sleeve_and_only_the_free_end_moves() {
        let surface = mesh();
        assert_eq!(surface.vertices.len(), STEPS * 8 + LEAD * 4);
        for slim in [false, true] {
            for zone in 3..=6 {
                let mut body = [Mat4::IDENTITY; avatar::RINGS];
                for base in [5, 8, 11, 14] {
                    body[base..base + 3].copy_from_slice(&avatar::limb(
                        Vec3::Y * 0.375,
                        Vec3::ZERO,
                        Vec3::NEG_Z * 0.375,
                    ));
                }
                let done = frames(&body, zone, 1., slim).unwrap();
                let rest = draw_frames(&body, zone, 1., slim, None).unwrap();
                assert!(rest[STEPS..].iter().all(|m| *m == done[STEPS]));
                let edge = done[STEPS].w_axis.truncate();
                let center = edge + Vec3::X * 0.2;
                let active = draw_frames(&body, zone, 1., slim, Some((zone, center, 1.))).unwrap();
                assert_eq!(active[..=STEPS], done);
                assert!(
                    (active[STEPS + LEAD].w_axis.truncate().distance(center) - 0.032).abs()
                        < 0.0001
                );
                for tip in [
                    (zone + 1, center, 1.),
                    (zone, center, 0.),
                    (zone, center + Vec3::Y, 1.),
                ] {
                    assert_eq!(draw_frames(&body, zone, 1., slim, Some(tip)).unwrap(), rest);
                }
                for step in 0..=STEPS {
                    let part = frames(&body, zone, step as f32 / STEPS as f32, slim).unwrap();
                    assert_eq!(part[..=step], done[..=step]);
                    assert!(
                        part[step..]
                            .iter()
                            .all(|m| *m == done[step] && m.is_finite())
                    );
                }
                for v in &surface.vertices {
                    assert!(v.uv.iter().all(|x| (0.0..=1.).contains(x)));
                    let m = rest[v.bone_idx as usize];
                    let pos = m.transform_point3(Vec3::from_array(v.pos));
                    assert!(pos.is_finite());
                    assert!(pos.x.abs() <= 0.16);
                }
            }
        }
        assert!(frames(&[Mat4::IDENTITY; avatar::RINGS], 1, 1., false).is_none());
    }
}
