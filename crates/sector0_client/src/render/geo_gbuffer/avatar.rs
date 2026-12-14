//! A skin is a regular geo draw. Rings share the same bone on each side of
//! an elbow or knee, so even deep bends cannot open a seam in the sleeve.
use super::{BakedGeoMesh, GeoVertex};
use glam::{Mat4, Quat, Vec3};
pub(super) const RINGS: usize = 17;
pub(super) type Palette = [Mat4; RINGS];

pub(super) fn frame(center: Vec3, rot: Quat) -> Mat4 {
    Mat4::from_rotation_translation(rot, center)
}

pub(super) fn limb(a: Vec3, b: Vec3, c: Vec3) -> [Mat4; 3] {
    // Parallel transport the section instead of rebuilding its orientation
    // from a world axis at the pole. Upright bind pose points down.
    let u = (b - a).try_normalize().unwrap_or(Vec3::NEG_Y);
    let v = (c - b).try_normalize().unwrap_or(u);
    let upper = Quat::from_rotation_arc(Vec3::NEG_Y, u);
    let lower = Quat::from_rotation_arc(u, v) * upper;
    [
        frame(a, upper),
        frame(b, upper.slerp(lower, 0.5)),
        frame(c, lower),
    ]
}

pub(super) fn skin_mesh(slim: bool) -> BakedGeoMesh {
    visible_skin(slim, None)
}

pub(super) fn visible_skin(slim: bool, first_person_arms: Option<bool>) -> BakedGeoMesh {
    let mut mesh = BakedGeoMesh {
        vertices: vec![],
        indices: vec![],
        bones: vec![],
        bone_by_name: Default::default(),
        units_per_meter: 16.,
    };
    let arm = if slim { 3. } else { 4. };
    for (first, dim, uv, overlay) in [
        (0, [8., 8., 8.], [0., 0.], [32., 0.]),
        (2, [8., 12., 4.], [16., 16.], [16., 32.]),
        (5, [arm, 12., 4.], [40., 16.], [40., 32.]),
        (8, [arm, 12., 4.], [32., 48.], [48., 48.]),
        (11, [4., 12., 4.], [0., 16.], [0., 32.]),
        (14, [4., 12., 4.], [16., 48.], [0., 48.]),
    ] {
        if first_person_arms.is_some_and(|arms| first == 0 || (!arms && matches!(first, 5 | 8))) {
            continue;
        }
        add_part(&mut mesh, first, dim, uv, 0.);
        add_part(
            &mut mesh,
            first,
            dim,
            overlay,
            if first == 0 { 0.5 } else { 0.25 },
        );
    }
    mesh
}

pub(super) fn add_part(
    mesh: &mut BakedGeoMesh,
    first: u32,
    [w, h, d]: [f32; 3],
    [u, v]: [f32; 2],
    extra: f32,
) {
    let x = (w * 0.5 + extra) / 16.;
    let z = (d * 0.5 + extra) / 16.;
    let p = [
        Vec3::new(x, 0., z),
        Vec3::new(x, 0., -z),
        Vec3::new(-x, 0., -z),
        Vec3::new(-x, 0., z),
    ];
    let segments = if first == 0 { 1 } else { 2 };
    let mut quad = |points: [(Vec3, u32); 4], normal: Vec3, rect: [f32; 4]| {
        let start = mesh.vertices.len() as u32;
        let [l, t, r, b] = rect;
        for ((pos, ring), [s, y]) in points.into_iter().zip([[l, t], [r, t], [r, b], [l, b]]) {
            let offset = if ring == 0 {
                extra
            } else if ring == segments {
                -extra
            } else {
                0.
            };
            mesh.vertices.push(GeoVertex {
                pos: (pos + Vec3::Y * offset / 16.).to_array(),
                normal: normal.to_array(),
                uv: [s / 64., y / 64.],
                bone_idx: first + ring,
                deco_bit: -1,
                heat: 0.76,
                _pad: 0.,
            });
        }
        mesh.indices.extend([0, 3, 2, 0, 2, 1].map(|i| start + i));
    };
    for (a, b, normal, s, width) in [
        (0, 1, Vec3::X, u, d),
        (1, 2, Vec3::NEG_Z, u + d, w),
        (2, 3, Vec3::NEG_X, u + d + w, d),
        (3, 0, Vec3::Z, u + d + w + d, w),
    ] {
        for ring in 0..segments {
            let height = h / segments as f32;
            let y = v + d + ring as f32 * height;
            quad(
                [
                    (p[a], ring),
                    (p[b], ring),
                    (p[b], ring + 1),
                    (p[a], ring + 1),
                ],
                normal,
                [s, y, s + width, y + height],
            );
        }
    }
    quad(
        [(p[0], 0), (p[3], 0), (p[2], 0), (p[1], 0)],
        Vec3::Y,
        [u + d, v, u + d + w, v + d],
    );
    quad(
        [
            (p[1], segments),
            (p[2], segments),
            (p[3], segments),
            (p[0], segments),
        ],
        Vec3::NEG_Y,
        [u + d + w, v + d, u + d + w + w, v],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_person_has_a_torso_and_legs_and_exactly_one_pair_of_arms() {
        for slim in [false, true] {
            for arms in [false, true] {
                let mesh = visible_skin(slim, Some(arms));
                for ring in 0..RINGS as u32 {
                    let visible = mesh.vertices.iter().any(|v| v.bone_idx == ring);
                    assert_eq!(visible, ring >= 2 && (arms || !(5..=10).contains(&ring)));
                }
                assert!(
                    mesh.indices
                        .iter()
                        .all(|index| (*index as usize) < mesh.vertices.len())
                );
            }
        }
    }
    #[test]
    fn both_skin_formats_have_bounded_uvs_and_connected_elbows() {
        for slim in [false, true] {
            let m = skin_mesh(slim);
            assert!(
                m.vertices
                    .iter()
                    .all(|v| v.bone_idx < RINGS as u32
                        && v.uv.iter().all(|s| (0.0..=1.0).contains(s)))
            );
            let arm = limb(Vec3::ZERO, -Vec3::Y, -Vec3::Y - Vec3::Z);
            let joints: Vec<_> = m
                .vertices
                .iter()
                .filter(|v| v.bone_idx == 6)
                .map(|v| arm[1].transform_point3(v.pos.into()))
                .collect();
            for p in &joints {
                assert!(p.is_finite());
                assert_eq!(joints.iter().filter(|j| *j == p).count(), 4);
            }
        }
    }
}
