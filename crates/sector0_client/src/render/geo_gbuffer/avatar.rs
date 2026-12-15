//! A skin is a regular geo draw. Rings share the same bone on each side of
//! an elbow or knee, so even deep bends cannot open a seam in the sleeve.
use super::{BakedGeoMesh, GeoVertex};
use glam::Vec3;
#[cfg(test)]
pub(super) use sector0_medical::body_pose::RINGS;
pub(super) use sector0_medical::body_pose::{Frames as Palette, frame, limb};

pub(super) fn skin_mesh(slim: bool) -> BakedGeoMesh {
    visible_skin(slim, None)
}

pub(super) fn visible_skin(slim: bool, first_person_arms: Option<bool>) -> BakedGeoMesh {
    build_skin(slim, first_person_arms, None, 0)
}

/// Builds a corpse skin mesh omitting any destroyed limb/head/torso zones
/// (`BodyZone::bit()` mask) and paints bloody pixel stumps onto exposed sockets.
pub(super) fn dismembered_skin(
    slim: bool,
    destroyed_mask: u8,
    pixels: &mut image::RgbaImage,
) -> BakedGeoMesh {
    let paint = |pixels: &mut image::RgbaImage, xs: std::ops::Range<u32>, ys: std::ops::Range<u32>, bone: bool| {
        for y in ys.clone() {
            for x in xs.clone() {
                let is_center = bone
                    && x >= xs.start + (xs.end - xs.start) / 3
                    && x < xs.end - (xs.end - xs.start) / 3
                    && y >= ys.start + (ys.end - ys.start) / 3
                    && y < ys.end - (ys.end - ys.start) / 3;
                let n = ((x * 19 + y * 11) % 5) as u8;
                let col = if is_center {
                    image::Rgba([218 - n * 6, 204 - n * 6, 178 - n * 5, 255])
                } else if (x + y) % 3 == 0 {
                    image::Rgba([88 + n * 6, 10 + n, 14 + n, 255])
                } else {
                    image::Rgba([138 + n * 7, 16 + n * 2, 20 + n * 2, 255])
                };
                if let Some(p) = pixels.get_pixel_mut_checked(x, y) {
                    *p = col;
                }
            }
        }
    };
    let clear_overlay = |pixels: &mut image::RgbaImage, xs: std::ops::Range<u32>, ys: std::ops::Range<u32>| {
        for y in ys {
            for x in xs.clone() {
                if let Some(p) = pixels.get_pixel_mut_checked(x, y) {
                    *p = image::Rgba([0, 0, 0, 0]);
                }
            }
        }
    };
    // Head destroyed (0x01): bloody neck stump + bone vertebra on torso top & collar drip.
    if destroyed_mask & 0x01 != 0 {
        paint(pixels, 21..27, 16..20, true);
        clear_overlay(pixels, 21..27, 32..36);
        paint(pixels, 22..26, 20..22, false);
        paint(pixels, 34..38, 20..22, false);
    }
    // Torso rupture / full crush: expose mangled visceral meat & ribs (keep torso remnant mesh
    // so fully-crushed 0x7F corpses remain visible on the ground and never bake an empty buffer).
    if destroyed_mask & 0x06 == 0x06 {
        paint(pixels, 16..40, 16..32, false);
        paint(pixels, 21..27, 21..27, true);
        paint(pixels, 33..39, 21..27, true);
        clear_overlay(pixels, 16..40, 32..48);
    } else if destroyed_mask & 0x06 == 0x02 {
        paint(pixels, 21..27, 21..26, true);
        paint(pixels, 33..39, 21..26, false);
        clear_overlay(pixels, 21..27, 37..42);
    } else if destroyed_mask & 0x06 == 0x04 {
        paint(pixels, 21..27, 26..31, false);
        paint(pixels, 33..39, 26..31, false);
        clear_overlay(pixels, 21..27, 42..47);
    }
    // Right arm destroyed (0x10): right torso shoulder socket (+X side face u=16..20, y=20..26).
    if destroyed_mask & 0x10 != 0 {
        paint(pixels, 16..20, 20..26, true);
        clear_overlay(pixels, 16..20, 36..42);
    }
    // Left arm destroyed (0x08): left torso shoulder socket (-X side face u=28..32, y=20..26).
    if destroyed_mask & 0x08 != 0 {
        paint(pixels, 28..32, 20..26, true);
        clear_overlay(pixels, 28..32, 36..42);
    }
    // Right leg destroyed (0x40): right hip bottom cap (u=28..32, y=16..20).
    if destroyed_mask & 0x40 != 0 {
        paint(pixels, 28..32, 16..20, true);
        paint(pixels, 20..24, 29..32, false);
        clear_overlay(pixels, 28..32, 32..36);
    }
    // Left leg destroyed (0x20): left hip bottom cap (u=32..36, y=16..20).
    if destroyed_mask & 0x20 != 0 {
        paint(pixels, 32..36, 16..20, true);
        paint(pixels, 24..28, 29..32, false);
        clear_overlay(pixels, 32..36, 32..36);
    }
    build_skin(slim, None, None, destroyed_mask)
}

/// At cab distances two offset layers visibly split at tight bends. Flatten
/// only the clothing at upload time. Keep the hat and the on-foot skin intact.
pub(super) fn seated_skin(slim: bool, first: bool, pixels: &mut image::RgbaImage) -> BakedGeoMesh {
    if first {
        // With the head omitted the eye can see straight into the shirt's
        // normally hidden 8×4 neckline. Extend each shoulder's edge texel
        // under it, then apply any jacket detailing over that fabric.
        for y in 16..20 {
            for x in 21..27 {
                let edge = if x < 24 { 20 } else { 27 };
                if let Some(color) = pixels.get_pixel_checked(edge, y).copied()
                    && let Some(base) = pixels.get_pixel_mut_checked(x, y)
                {
                    *base = color;
                }
            }
        }
    }
    build_skin(slim, first.then_some(true), Some(pixels), 0)
}

fn build_skin(
    slim: bool,
    first_person_arms: Option<bool>,
    mut seated: Option<&mut image::RgbaImage>,
    destroyed_mask: u8,
) -> BakedGeoMesh {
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
        let destroyed = match first {
            0 => destroyed_mask & 0x01 != 0,
            // Keep mangled torso core even when both thorax & stomach are destroyed (e.g. tank crush 0x7F).
            2 => false,
            5 => destroyed_mask & 0x10 != 0,
            8 => destroyed_mask & 0x08 != 0,
            11 => destroyed_mask & 0x40 != 0,
            14 => destroyed_mask & 0x20 != 0,
            _ => false,
        };
        if destroyed {
            continue;
        }
        add_part(&mut mesh, first, dim, uv, 0.);
        if first == 2 && destroyed_mask & 0x06 == 0x06 {
            continue;
        }
        if first != 0
            && let Some(pixels) = seated.as_deref_mut()
        {
            fold_clothing(pixels, dim, uv, overlay);
            continue;
        }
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

fn fold_clothing(pixels: &mut image::RgbaImage, dim: [f32; 3], uv: [f32; 2], overlay: [f32; 2]) {
    let [w, h, d] = dim.map(|n| n as u32);
    let [u, v] = uv.map(|n| n as u32);
    let [ou, ov] = overlay.map(|n| n as u32);
    for y in 0..d + h {
        // Only the two end faces occupy the short rows above the sides.
        let span = if y < d { d..d + 2 * w } else { 0..2 * (w + d) };
        for x in span {
            let Some(&image::Rgba([r, g, b, a])) = pixels.get_pixel_checked(ou + x, ov + y) else {
                continue;
            };
            let Some(base) = pixels.get_pixel_mut_checked(u + x, v + y) else {
                continue;
            };
            let [br, bg, bb, _] = base.0;
            let a = u16::from(a);
            let mix = |under: u8, top: u8| {
                ((u16::from(under) * (255 - a) + u16::from(top) * a + 127) / 255) as u8
            };
            *base = image::Rgba([mix(br, r), mix(bg, g), mix(bb, b), 255]);
        }
    }
}

fn add_part(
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
    fn medical_surfaces_match_the_skin_mesh_on_both_triangle_diagonals() {
        use sector0_medical::body_pose::{BaseMotion, TreatmentMotion, skin_contact};
        use sector0_medical::{BodyZone, MedItemKind};
        for slim in [false, true] {
            let skin = skin_mesh(slim);
            let mut checked = 0;
            for prone in [0., 1.] {
                let body = BaseMotion {
                    slim,
                    prone,
                    yaw: 0.91,
                    ..Default::default()
                }
                .solve(Some(TreatmentMotion {
                    zone: BodyZone::RightLeg,
                    item: MedItemKind::AsepticBandage,
                    progress: 0.45,
                    weight: 1.,
                    other: false,
                }));
                // Base mesh alternating with the inflated decorative layer.
                let mut skip = 0;
                for faces in [6, 10, 10, 10, 10, 10] {
                    let n = faces * 6;
                    for tri in skin.indices[skip..skip + n].chunks_exact(3) {
                        let corner = |idx: u32| {
                            let v = &skin.vertices[idx as usize];
                            body[v.bone_idx as usize].transform_point3(Vec3::from_array(v.pos))
                        };
                        let (a, b, c) = (corner(tri[0]), corner(tri[1]), corner(tri[2]));
                        let center = (a + b + c) / 3.;
                        let normal = (b - a).cross(c - a).normalize() * 0.0005;
                        let (t, _) = skin_contact(&body, slim, center - normal, center + normal)
                            .expect("skin triangle");
                        assert!((t - 0.0005).abs() < 0.00001, "{t} at {center:?}");
                        checked += 1;
                    }
                    skip += n * 2;
                }
            }
            assert_eq!(checked, 224);
        }
    }

    #[test]
    fn seated_clothes_preserve_the_pattern_on_each_arm_and_leave_the_hat_alone() {
        use image::{Rgba, RgbaImage};
        for slim in [false, true] {
            for first in [false, true] {
                let mut pixels = RgbaImage::new(64, 64);
                let base = Rgba([22, 32, 132, 255]);
                let jacket = Rgba([222, 222, 12, 255]);
                let translucent = Rgba([222, 222, 12, 128]);
                for (u, v, ou, ov) in [
                    (16, 16, 16, 32),
                    (40, 16, 40, 32),
                    (32, 48, 48, 48),
                    (0, 16, 0, 32),
                    (16, 48, 0, 48),
                ] {
                    pixels.put_pixel(u + 4, v, base);
                    pixels.put_pixel(u + 6, v + 7, base);
                    pixels.put_pixel(ou + 6, ov + 7, translucent);
                    pixels.put_pixel(ou + 4, ov + 15, jacket);
                }
                pixels.put_pixel(44, 4, translucent);
                pixels.put_pixel(55, 36, jacket);
                let mesh = seated_skin(slim, first, &mut pixels);
                assert_eq!(
                    mesh.vertices.iter().filter(|v| v.bone_idx < 2).count(),
                    if first { 0 } else { 48 }
                );
                for (u, v) in [(16, 16), (40, 16), (32, 48), (0, 16), (16, 48)] {
                    assert_eq!(*pixels.get_pixel(u + 4, v), base);
                    assert_eq!(*pixels.get_pixel(u + 6, v + 7), Rgba([122, 127, 72, 255]));
                    assert_eq!(*pixels.get_pixel(u + 4, v + 15), jacket);
                }
                assert_eq!(*pixels.get_pixel(44, 4), translucent);
                assert_eq!(*pixels.get_pixel(12, 4), Rgba([0; 4]));
                assert_eq!(
                    *pixels.get_pixel(55, 20),
                    if slim { Rgba([0; 4]) } else { jacket }
                );
            }
        }
    }

    #[test]
    fn headless_cab_pass_closes_the_neckline_below_the_camera_only() {
        use image::{Rgba, RgbaImage};
        let collar = Rgba([110, 82, 71, 255]);
        let left = Rgba([24, 132, 140, 255]);
        let right = Rgba([27, 128, 132, 255]);
        let detail = Rgba([245, 220, 22, 255]);
        let mut original = RgbaImage::new(64, 64);
        for y in 16..20 {
            for x in 20..28 {
                original.put_pixel(
                    x,
                    y,
                    match x {
                        20 => left,
                        27 => right,
                        _ => collar,
                    },
                );
            }
        }
        original.put_pixel(22, 33, detail);
        let mut world = original.clone();
        let mut eye = original;
        seated_skin(false, false, &mut world);
        seated_skin(false, true, &mut eye);
        assert_eq!(*world.get_pixel(23, 16), collar);
        assert_eq!(*eye.get_pixel(23, 16), left);
        assert_eq!(*eye.get_pixel(24, 18), right);
        assert_eq!(*eye.get_pixel(22, 17), detail);
        for (x, y, pixel) in eye.enumerate_pixels() {
            if !(20..28).contains(&x) || !(16..20).contains(&y) {
                assert_eq!(pixel, world.get_pixel(x, y));
            }
        }
    }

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

    #[test]
    fn dismembered_skin_omits_destroyed_head_and_paints_bloody_neck_stump() {
        let mut pixels = image::RgbaImage::from_pixel(64, 64, image::Rgba([40, 120, 60, 255]));
        let mesh = dismembered_skin(false, 0x01 | 0x40, &mut pixels);
        assert!(mesh.vertices.iter().all(|v| v.bone_idx >= 2));
        assert!(mesh.vertices.iter().all(|v| !(11..=13).contains(&v.bone_idx)));
        assert!(mesh.vertices.iter().any(|v| (14..=16).contains(&v.bone_idx)));
        // Neck stump crimson + pale bone center
        assert!(pixels.get_pixel(21, 16).0[0] >= 80 && pixels.get_pixel(21, 16).0[1] <= 30);
        assert!(pixels.get_pixel(24, 18).0[0] >= 180 && pixels.get_pixel(24, 18).0[2] >= 150);
        // Fully crushed corpse (all 7 zones 0x7F) must keep a non-empty mangled torso remnant
        // so GPU buffer upload never panics on a zero-sized vertex/index buffer.
        let mut full_px = image::RgbaImage::from_pixel(64, 64, image::Rgba([40, 120, 60, 255]));
        let crushed = dismembered_skin(false, 0x7F, &mut full_px);
        assert!(!crushed.vertices.is_empty() && !crushed.indices.is_empty());
        assert!(crushed.vertices.iter().all(|v| (2..=4).contains(&v.bone_idx)));
    }
}
