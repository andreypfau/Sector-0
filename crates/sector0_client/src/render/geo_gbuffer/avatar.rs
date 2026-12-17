//! A skin is a regular geo draw. Rings share the same bone on each side of
//! an elbow or knee, so even deep bends cannot open a seam in the sleeve.
use super::{BakedGeoMesh, GeoVertex};
use glam::Vec3;
#[cfg(test)]
pub(super) use sector0_medical::body_pose::RINGS;
pub(super) use sector0_medical::body_pose::{Frames as Palette, frame, limb};
use sector0_protocol::messages::{
    BodyZone, MUTILATION_STAGE_CRUSHED, MUTILATION_STAGE_DESTROYED, MUTILATION_STAGE_INTACT,
    MUTILATION_STAGE_PARTIAL, mutilation_quadrant, mutilation_stage,
};

// 5 pixel-art gore swatches packed into the 256 unused texels (x = 56..64, y = 16..48)
// of every standard 64x64 Minecraft skin. Inset by 0.02 px so Nearest sampling never bleeds.
const UV_BRAIN: [f32; 4] = [56.02, 16.02, 63.98, 23.98];
const UV_BONE: [f32; 4] = [56.02, 24.02, 63.98, 29.98];
const UV_THORAX: [f32; 4] = [56.02, 30.02, 63.98, 37.98];
const UV_INTESTINE: [f32; 4] = [56.02, 38.02, 63.98, 43.98];
const UV_MEAT: [f32; 4] = [56.02, 44.02, 63.98, 47.98];

pub(super) fn skin_mesh(slim: bool) -> BakedGeoMesh {
    visible_skin(slim, None)
}

pub(super) fn visible_skin(slim: bool, first_person_arms: Option<bool>) -> BakedGeoMesh {
    build_skin(slim, first_person_arms, None, 0, 0, false)
}

fn effective_zone_stage(
    destroyed_mask: u8,
    mutilation_mask: u16,
    crushed: bool,
    zone: BodyZone,
) -> u8 {
    let explicit = mutilation_stage(mutilation_mask, zone);
    let legacy = (destroyed_mask & (1u8 << (zone as u8))) != 0;
    if !legacy {
        explicit
    } else if explicit >= MUTILATION_STAGE_DESTROYED {
        explicit
    } else if crushed {
        if zone == BodyZone::Head {
            MUTILATION_STAGE_DESTROYED
        } else {
            MUTILATION_STAGE_CRUSHED
        }
    } else {
        MUTILATION_STAGE_DESTROYED
    }
}

fn blit_swatch<const H: usize>(
    pixels: &mut image::RgbaImage,
    y0: u32,
    art: &[[u8; 8]; H],
    palette: &[[u8; 4]],
) {
    for (ly, row) in art.iter().enumerate() {
        for (lx, &idx) in row.iter().enumerate() {
            let Some(&col) = palette.get(idx as usize).or_else(|| palette.first()) else {
                continue;
            };
            if let Some(p) = pixels.get_pixel_mut_checked(56 + lx as u32, y0 + ly as u32) {
                *p = image::Rgba(col);
            }
        }
    }
}

fn paint_gore_swatches(pixels: &mut image::RgbaImage) {
    const BRAIN_PAL: [[u8; 4]; 4] = [
        [92, 18, 24, 255],
        [140, 68, 78, 255],
        [212, 148, 154, 255],
        [226, 168, 174, 255],
    ];
    const BRAIN_ART: [[u8; 8]; 8] = [
        [0, 1, 2, 1, 1, 2, 1, 0],
        [1, 2, 3, 2, 1, 2, 3, 1],
        [2, 3, 2, 1, 2, 3, 2, 2],
        [1, 1, 2, 2, 1, 1, 2, 1],
        [2, 2, 1, 3, 2, 2, 1, 2],
        [2, 3, 2, 2, 1, 3, 2, 2],
        [1, 2, 1, 2, 2, 1, 2, 1],
        [0, 1, 2, 1, 1, 2, 1, 0],
    ];
    const BONE_PAL: [[u8; 4]; 3] = [
        [232, 226, 206, 255],
        [204, 194, 172, 255],
        [148, 42, 42, 255],
    ];
    const BONE_ART: [[u8; 8]; 6] = [
        [2, 2, 1, 0, 0, 1, 2, 2],
        [1, 0, 0, 0, 0, 0, 1, 1],
        [1, 0, 0, 1, 0, 0, 0, 1],
        [1, 0, 1, 0, 0, 0, 0, 1],
        [1, 1, 0, 0, 0, 1, 0, 1],
        [2, 2, 1, 0, 0, 1, 2, 2],
    ];
    const THORAX_PAL: [[u8; 4]; 4] = [
        [58, 12, 16, 255],
        [38, 8, 12, 255],
        [112, 18, 24, 255],
        [218, 210, 192, 255],
    ];
    const THORAX_ART: [[u8; 8]; 8] = [
        [2, 0, 0, 1, 1, 0, 0, 2],
        [2, 3, 3, 0, 0, 3, 3, 2],
        [0, 0, 1, 1, 1, 1, 0, 0],
        [2, 3, 3, 3, 1, 3, 3, 2],
        [0, 1, 1, 0, 0, 1, 1, 0],
        [2, 3, 3, 0, 1, 3, 3, 2],
        [0, 0, 1, 1, 1, 1, 0, 0],
        [2, 2, 0, 0, 0, 0, 2, 2],
    ];
    const INTESTINE_PAL: [[u8; 4]; 4] = [
        [68, 14, 20, 255],
        [104, 28, 36, 255],
        [186, 82, 92, 255],
        [212, 114, 122, 255],
    ];
    const INTESTINE_ART: [[u8; 8]; 6] = [
        [1, 2, 3, 2, 1, 2, 3, 1],
        [2, 3, 2, 1, 2, 3, 2, 2],
        [1, 1, 2, 2, 1, 1, 2, 1],
        [2, 2, 1, 3, 2, 2, 1, 2],
        [2, 3, 2, 2, 1, 3, 2, 1],
        [1, 2, 1, 0, 1, 2, 1, 0],
    ];
    const MEAT_PAL: [[u8; 4]; 3] = [
        [92, 12, 16, 255],
        [142, 22, 28, 255],
        [178, 44, 48, 255],
    ];
    const MEAT_ART: [[u8; 8]; 4] = [
        [0, 1, 2, 1, 0, 1, 1, 0],
        [1, 2, 1, 0, 1, 2, 1, 1],
        [1, 0, 1, 2, 1, 0, 2, 1],
        [0, 1, 1, 0, 2, 1, 0, 1],
    ];
    blit_swatch(pixels, 16, &BRAIN_ART, &BRAIN_PAL);
    blit_swatch(pixels, 24, &BONE_ART, &BONE_PAL);
    blit_swatch(pixels, 30, &THORAX_ART, &THORAX_PAL);
    blit_swatch(pixels, 38, &INTESTINE_ART, &INTESTINE_PAL);
    blit_swatch(pixels, 44, &MEAT_ART, &MEAT_PAL);
}

/// Builds a corpse skin mesh with 3D partial/full voxel gore, pixel-art swatches on the
/// unused 64x64 region `(56..64, 16..48)`, and per-zone tank-crush staining.
pub(super) fn dismembered_skin(
    slim: bool,
    destroyed_mask: u8,
    mutilation_mask: u16,
    crushed: bool,
    pixels: &mut image::RgbaImage,
) -> BakedGeoMesh {
    if mutilation_mask != 0 || destroyed_mask != 0 || crushed {
        paint_gore_swatches(pixels);
    }
    let paint =
        |pixels: &mut image::RgbaImage, xs: std::ops::Range<u32>, ys: std::ops::Range<u32>, bone: bool| {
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
    let clear_overlay =
        |pixels: &mut image::RgbaImage, xs: std::ops::Range<u32>, ys: std::ops::Range<u32>| {
            for y in ys {
                for x in xs.clone() {
                    if let Some(p) = pixels.get_pixel_mut_checked(x, y) {
                        *p = image::Rgba([0, 0, 0, 0]);
                    }
                }
            }
        };
    let blend_px = |pixels: &mut image::RgbaImage, x: u32, y: u32, tint: [u8; 3], strength: u16| {
        let Some(p) = pixels.get_pixel_mut_checked(x, y) else {
            return;
        };
        if p.0[3] == 0 {
            return;
        }
        let inv = 255 - strength;
        p.0[0] = ((u16::from(p.0[0]) * inv + u16::from(tint[0]) * strength + 127) / 255) as u8;
        p.0[1] = ((u16::from(p.0[1]) * inv + u16::from(tint[1]) * strength + 127) / 255) as u8;
        p.0[2] = ((u16::from(p.0[2]) * inv + u16::from(tint[2]) * strength + 127) / 255) as u8;
    };
    let stain_crushed_region = |pixels: &mut image::RgbaImage,
                                (u, v): (u32, u32),
                                (ou, ov): (u32, u32),
                                w: u32,
                                d: u32,
                                ys: std::ops::Range<u32>,
                                seed: u32| {
        let total_w = 2 * (w + d);
        for ly in ys {
            for lx in 0..total_w {
                let h = (lx * 37 + ly * 17 + seed * 13) % 29;
                let is_side = lx < d || (d + w..d + w + d).contains(&lx);
                let stain = if is_side {
                    (h % 5 != 0).then_some(([112u8, 14, 18], 185u16))
                } else if h < 2 {
                    Some(([84u8, 10, 14], 220u16))
                } else if h < 6 {
                    Some(([124u8, 14, 18], 190u16))
                } else if (ly + seed) % 4 == 0 && h % 2 == 0 {
                    Some(([46u8, 22, 22], 90u16))
                } else {
                    None
                };
                if let Some((tint, strength)) = stain {
                    blend_px(pixels, u + lx, v + d + ly, tint, strength);
                    blend_px(pixels, ou + lx, ov + d + ly, tint, strength);
                }
            }
        }
    };
    let stain_cuff = |pixels: &mut image::RgbaImage,
                      (u, v): (u32, u32),
                      (ou, ov): (u32, u32),
                      w: u32,
                      d: u32| {
        let total_w = 2 * (w + d);
        for ly in 4..6 {
            for lx in 0..total_w {
                let strength = if ly == 5 { 215 } else { 150 };
                blend_px(pixels, u + lx, v + d + ly, [120, 14, 18], strength);
                blend_px(pixels, ou + lx, ov + d + ly, [120, 14, 18], strength);
            }
        }
    };

    let head_s = effective_zone_stage(destroyed_mask, mutilation_mask, crushed, BodyZone::Head);
    let thorax_s = effective_zone_stage(destroyed_mask, mutilation_mask, crushed, BodyZone::Thorax);
    let stomach_s =
        effective_zone_stage(destroyed_mask, mutilation_mask, crushed, BodyZone::Stomach);
    let larm_s = effective_zone_stage(destroyed_mask, mutilation_mask, crushed, BodyZone::LeftArm);
    let rarm_s = effective_zone_stage(destroyed_mask, mutilation_mask, crushed, BodyZone::RightArm);
    let lleg_s = effective_zone_stage(destroyed_mask, mutilation_mask, crushed, BodyZone::LeftLeg);
    let rleg_s = effective_zone_stage(destroyed_mask, mutilation_mask, crushed, BodyZone::RightLeg);
    let quad = mutilation_quadrant(mutilation_mask);
    let legacy_all_crushed = crushed && destroyed_mask == 0 && mutilation_mask == 0;

    match head_s {
        MUTILATION_STAGE_DESTROYED => {
            paint(pixels, 21..27, 16..20, true);
            clear_overlay(pixels, 21..27, 32..36);
            paint(pixels, 22..26, 20..22, false);
            paint(pixels, 34..38, 20..22, false);
        }
        MUTILATION_STAGE_CRUSHED => {
            stain_crushed_region(pixels, (0, 0), (32, 0), 8, 8, 0..8, 6);
        }
        _ => {}
    }

    if thorax_s == MUTILATION_STAGE_CRUSHED
        || stomach_s == MUTILATION_STAGE_CRUSHED
        || legacy_all_crushed
    {
        let torso_ys = match (
            thorax_s == MUTILATION_STAGE_CRUSHED || legacy_all_crushed,
            stomach_s == MUTILATION_STAGE_CRUSHED || legacy_all_crushed,
        ) {
            (true, false) => 0..6,
            (false, true) => 6..12,
            _ => 0..12,
        };
        stain_crushed_region(pixels, (16, 16), (16, 32), 8, 4, torso_ys, 1);
    }
    if thorax_s == MUTILATION_STAGE_DESTROYED && stomach_s == MUTILATION_STAGE_DESTROYED {
        paint(pixels, 16..40, 16..32, false);
        paint(pixels, 21..27, 21..27, true);
        paint(pixels, 33..39, 21..27, true);
        clear_overlay(pixels, 16..40, 32..48);
    } else {
        match thorax_s {
            MUTILATION_STAGE_DESTROYED => {
                paint(pixels, 21..27, 21..26, true);
                paint(pixels, 33..39, 21..26, false);
                clear_overlay(pixels, 21..27, 37..42);
                clear_overlay(pixels, 33..39, 37..42);
            }
            MUTILATION_STAGE_PARTIAL => {
                let xs = if quad == 2 { 33..39 } else { 21..27 };
                clear_overlay(pixels, xs.clone(), 37..42);
                for y in 20..26 {
                    for x in xs.clone() {
                        if x == xs.start || x + 1 == xs.end || y == 20 || y == 25 {
                            blend_px(pixels, x, y, [118, 14, 18], 195);
                        }
                    }
                }
            }
            _ => {}
        }
        match stomach_s {
            MUTILATION_STAGE_DESTROYED => {
                paint(pixels, 21..27, 26..31, false);
                paint(pixels, 33..39, 26..31, false);
                clear_overlay(pixels, 21..27, 42..47);
                clear_overlay(pixels, 33..39, 42..47);
            }
            MUTILATION_STAGE_PARTIAL => {
                let xs = if quad == 2 { 33..39 } else { 21..27 };
                clear_overlay(pixels, xs.clone(), 42..47);
                for y in 26..32 {
                    for x in xs.clone() {
                        if x == xs.start || x + 1 == xs.end || y == 26 || y == 31 {
                            blend_px(pixels, x, y, [118, 14, 18], 195);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let arm_w = if slim { 3 } else { 4 };
    match rarm_s {
        MUTILATION_STAGE_CRUSHED => {
            stain_crushed_region(pixels, (40, 16), (40, 32), arm_w, 4, 0..12, 2);
        }
        MUTILATION_STAGE_DESTROYED => {
            paint(pixels, 16..20, 20..26, true);
            clear_overlay(pixels, 16..20, 36..42);
        }
        MUTILATION_STAGE_PARTIAL => {
            stain_cuff(pixels, (40, 16), (40, 32), arm_w, 4);
        }
        _ => {}
    }
    match larm_s {
        MUTILATION_STAGE_CRUSHED => {
            stain_crushed_region(pixels, (32, 48), (48, 48), arm_w, 4, 0..12, 3);
        }
        MUTILATION_STAGE_DESTROYED => {
            paint(pixels, 28..32, 20..26, true);
            clear_overlay(pixels, 28..32, 36..42);
        }
        MUTILATION_STAGE_PARTIAL => {
            stain_cuff(pixels, (32, 48), (48, 48), arm_w, 4);
        }
        _ => {}
    }
    match rleg_s {
        MUTILATION_STAGE_CRUSHED => {
            stain_crushed_region(pixels, (0, 16), (0, 32), 4, 4, 0..12, 4);
        }
        MUTILATION_STAGE_DESTROYED => {
            paint(pixels, 28..32, 16..20, true);
            paint(pixels, 20..24, 29..32, false);
            clear_overlay(pixels, 28..32, 32..36);
        }
        MUTILATION_STAGE_PARTIAL => {
            stain_cuff(pixels, (0, 16), (0, 32), 4, 4);
        }
        _ => {}
    }
    match lleg_s {
        MUTILATION_STAGE_CRUSHED => {
            stain_crushed_region(pixels, (16, 48), (0, 48), 4, 4, 0..12, 5);
        }
        MUTILATION_STAGE_DESTROYED => {
            paint(pixels, 32..36, 16..20, true);
            paint(pixels, 24..28, 29..32, false);
            clear_overlay(pixels, 32..36, 32..36);
        }
        MUTILATION_STAGE_PARTIAL => {
            stain_cuff(pixels, (16, 48), (0, 48), 4, 4);
        }
        _ => {}
    }

    build_skin(slim, None, None, destroyed_mask, mutilation_mask, crushed)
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
    build_skin(slim, first.then_some(true), Some(pixels), 0, 0, false)
}

fn build_skin(
    slim: bool,
    first_person_arms: Option<bool>,
    mut seated: Option<&mut image::RgbaImage>,
    destroyed_mask: u8,
    mutilation_mask: u16,
    crushed: bool,
) -> BakedGeoMesh {
    let mut mesh = BakedGeoMesh {
        vertices: vec![],
        indices: vec![],
        bones: vec![],
        bone_by_name: Default::default(),
        units_per_meter: 16.,
    };
    let arm = if slim { 3. } else { 4. };
    let quad = mutilation_quadrant(mutilation_mask);
    let stage_of = |zone: BodyZone| effective_zone_stage(destroyed_mask, mutilation_mask, crushed, zone);

    // 1. Head (bones 0..=1)
    if first_person_arms.is_none() {
        match stage_of(BodyZone::Head) {
            MUTILATION_STAGE_INTACT => {
                add_part(&mut mesh, 0, [8., 8., 8.], [0., 0.], 0.);
                add_part(&mut mesh, 0, [8., 8., 8.], [32., 0.], 0.5);
            }
            MUTILATION_STAGE_PARTIAL => {
                add_head_stage1(&mut mesh, quad);
            }
            MUTILATION_STAGE_DESTROYED => {
                add_head_stage2(&mut mesh, quad);
            }
            MUTILATION_STAGE_CRUSHED => {
                add_part(&mut mesh, 0, [8., 8., 8.], [0., 0.], 0.);
                add_part(&mut mesh, 0, [8., 8., 8.], [32., 0.], 0.5);
                add_head_stage3(&mut mesh);
            }
            _ => {}
        }
    }

    // 2. Torso (bones 2..=4: Thorax + Stomach)
    let thorax_s = stage_of(BodyZone::Thorax);
    let stomach_s = stage_of(BodyZone::Stomach);
    if thorax_s == MUTILATION_STAGE_INTACT && stomach_s == MUTILATION_STAGE_INTACT {
        add_part(&mut mesh, 2, [8., 12., 4.], [16., 16.], 0.);
        if let Some(pixels) = seated.as_deref_mut() {
            fold_clothing(pixels, [8., 12., 4.], [16., 16.], [16., 32.]);
        } else {
            add_part(&mut mesh, 2, [8., 12., 4.], [16., 32.], 0.25);
        }
    } else if thorax_s == MUTILATION_STAGE_DESTROYED && stomach_s == MUTILATION_STAGE_DESTROYED {
        add_torso_stage2_through(&mut mesh);
    } else {
        let carve_thorax = matches!(
            thorax_s,
            MUTILATION_STAGE_PARTIAL | MUTILATION_STAGE_DESTROYED
        );
        let carve_stomach = matches!(
            stomach_s,
            MUTILATION_STAGE_PARTIAL | MUTILATION_STAGE_DESTROYED
        );
        add_torso_carved(&mut mesh, [16., 16.], 0., carve_thorax, carve_stomach, quad);
        if let Some(pixels) = seated.as_deref_mut() {
            fold_clothing(pixels, [8., 12., 4.], [16., 16.], [16., 32.]);
        } else {
            add_torso_carved(
                &mut mesh,
                [16., 32.],
                0.25,
                carve_thorax,
                carve_stomach,
                quad,
            );
        }
        add_torso_gore_inserts(&mut mesh, thorax_s, stomach_s, quad);
    }

    // 3. Limbs: RightArm (5..=7), LeftArm (8..=10), RightLeg (11..=13), LeftLeg (14..=16)
    for (first, zone, dim, uv, overlay) in [
        (5, BodyZone::RightArm, [arm, 12., 4.], [40., 16.], [40., 32.]),
        (8, BodyZone::LeftArm, [arm, 12., 4.], [32., 48.], [48., 48.]),
        (11, BodyZone::RightLeg, [4., 12., 4.], [0., 16.], [0., 32.]),
        (14, BodyZone::LeftLeg, [4., 12., 4.], [16., 48.], [0., 48.]),
    ] {
        if first_person_arms.is_some_and(|arms| !arms && matches!(first, 5 | 8)) {
            continue;
        }
        match stage_of(zone) {
            MUTILATION_STAGE_INTACT => {
                add_part(&mut mesh, first, dim, uv, 0.);
                if let Some(pixels) = seated.as_deref_mut() {
                    fold_clothing(pixels, dim, uv, overlay);
                } else {
                    add_part(&mut mesh, first, dim, overlay, 0.25);
                }
            }
            MUTILATION_STAGE_PARTIAL => {
                if matches!(quad, 1 | 2) {
                    // Upper-limb impact (`v >= 0.50`): keep lower forearm/shin intact and carve
                    // a deep upper-thigh / upper-arm gunshot cavity with exposed bone.
                    add_part(&mut mesh, first, dim, uv, 0.);
                    add_part(&mut mesh, first, dim, overlay, 0.25);
                    add_limb_stage1_upper_wound(&mut mesh, first, dim, quad == 2);
                } else {
                    add_part_upper_only(&mut mesh, first, dim, uv, 0.);
                    add_part_upper_only(&mut mesh, first, dim, overlay, 0.25);
                    add_limb_stage1_gnawed_lower(&mut mesh, first, dim);
                }
            }
            MUTILATION_STAGE_DESTROYED => {
                add_limb_stage2_skeletonized(&mut mesh, first, dim);
            }
            MUTILATION_STAGE_CRUSHED => {
                add_part(&mut mesh, first, dim, uv, 0.);
                add_part(&mut mesh, first, dim, overlay, 0.25);
                add_limb_stage3_shards(&mut mesh, first);
            }
            _ => {}
        }
    }
    mesh
}

fn push_gore_box(
    mesh: &mut BakedGeoMesh,
    bone_idx: u32,
    min_px: [f32; 3],
    max_px: [f32; 3],
    uv_rect_px: [f32; 4],
) {
    let [x0, y0, z0] = min_px.map(|v| v / 16.);
    let [x1, y1, z1] = max_px.map(|v| v / 16.);
    if x1 <= x0 || y1 <= y0 || z1 <= z0 {
        return;
    }
    let [l, t, r, b] = uv_rect_px.map(|v| v / 64.);
    let uvs = [[l, t], [r, t], [r, b], [l, b]];
    let faces = [
        (
            [[x1, y1, z1], [x1, y1, z0], [x1, y0, z0], [x1, y0, z1]],
            Vec3::X,
        ),
        (
            [[x1, y1, z0], [x0, y1, z0], [x0, y0, z0], [x1, y0, z0]],
            Vec3::NEG_Z,
        ),
        (
            [[x0, y1, z0], [x0, y1, z1], [x0, y0, z1], [x0, y0, z0]],
            Vec3::NEG_X,
        ),
        (
            [[x0, y1, z1], [x1, y1, z1], [x1, y0, z1], [x0, y0, z1]],
            Vec3::Z,
        ),
        (
            [[x1, y1, z1], [x0, y1, z1], [x0, y1, z0], [x1, y1, z0]],
            Vec3::Y,
        ),
        (
            [[x1, y0, z0], [x0, y0, z0], [x0, y0, z1], [x1, y0, z1]],
            Vec3::NEG_Y,
        ),
    ];
    for (corners, normal) in faces {
        let start = mesh.vertices.len() as u32;
        for (pos, uv) in corners.into_iter().zip(uvs) {
            mesh.vertices.push(GeoVertex {
                pos,
                normal: normal.to_array(),
                uv,
                bone_idx,
                deco_bit: -1,
                heat: 0.76,
                _pad: 0.,
            });
        }
        mesh.indices.extend([0, 3, 2, 0, 2, 1].map(|i| start + i));
    }
}

fn ordered_box(
    mesh: &mut BakedGeoMesh,
    bone_idx: u32,
    a: [f32; 3],
    b: [f32; 3],
    uv_rect_px: [f32; 4],
) {
    let min_px = [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])];
    let max_px = [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2])];
    push_gore_box(mesh, bone_idx, min_px, max_px, uv_rect_px);
}

fn add_head_stage1(mesh: &mut BakedGeoMesh, quadrant: u8) {
    // Hit-localized head gore:
    // `0` = Front-Center face/forehead crater (keeps BOTH left & right cheeks intact!),
    // `1` = Right side blown (`+X, -Z`), `2` = Back of head blown (`+Z`), `3` = Left side blown (`-X, -Z`).
    let mode = quadrant & 0b11;
    let mut emit_quad = |points: [(Vec3, u32); 4], normal: Vec3, rect: [f32; 4], extra: f32| {
        let start = mesh.vertices.len() as u32;
        let [l, t, r, b] = rect;
        for ((pos, ring), [s, y]) in points.into_iter().zip([[l, t], [r, t], [r, b], [l, b]]) {
            let offset = if ring == 0 { extra } else { -extra };
            mesh.vertices.push(GeoVertex {
                pos: (pos + Vec3::Y * offset / 16.).to_array(),
                normal: normal.to_array(),
                uv: [s / 64., y / 64.],
                bone_idx: ring,
                deco_bit: -1,
                heat: 0.76,
                _pad: 0.,
            });
        }
        mesh.indices.extend([0, 3, 2, 0, 2, 1].map(|i| start + i));
    };

    if mode == 0 || mode == 2 {
        // Center-front (`mode == 0`, crater at `x in [-2.2, 2.2], z in [-4, 0]`) or
        // Center-back (`mode == 2`, crater at `x in [-2.2, 2.2], z in [0, 4]`):
        // emit the 3 surviving columns (intact full half + left/right cheeks) with flush meat walls.
        let rear_crater = mode == 2;
        let sub_blocks: [([f32; 2], [f32; 2], bool, bool, bool, bool); 3] = if !rear_crater {
            [
                ([-4.0, 4.0], [0.0, 4.0], true, true, false, true),    // full back half
                ([-4.0, -2.2], [-4.0, 0.0], true, false, true, false), // left cheek
                ([2.2, 4.0], [-4.0, 0.0], false, true, true, false),   // right cheek
            ]
        } else {
            [
                ([-4.0, 4.0], [-4.0, 0.0], true, true, true, false),   // full front face
                ([-4.0, -2.2], [0.0, 4.0], true, false, false, true),  // back-left rim
                ([2.2, 4.0], [0.0, 4.0], false, true, false, true),    // back-right rim
            ]
        };
        for ([x0_px, x1_px], [z0_px, z1_px], ext_nx, ext_px, ext_nz, ext_pz) in sub_blocks {
            for ([u, v], extra) in [([0.0_f32, 0.0_f32], 0.0_f32), ([32.0, 0.0], 0.5)] {
                let is_overlay = extra > 0.0;
                let lx0 = (x0_px - if ext_nx { extra } else { 0.0 }) / 16.0;
                let lx1 = (x1_px + if ext_px { extra } else { 0.0 }) / 16.0;
                let lz0 = (z0_px - if ext_nz { extra } else { 0.0 }) / 16.0;
                let lz1 = (z1_px + if ext_pz { extra } else { 0.0 }) / 16.0;
                let p = [
                    Vec3::new(lx1, 0., lz1),
                    Vec3::new(lx1, 0., lz0),
                    Vec3::new(lx0, 0., lz0),
                    Vec3::new(lx0, 0., lz1),
                ];
                if ext_px {
                    emit_quad(
                        [(p[0], 0), (p[1], 0), (p[1], 1), (p[0], 1)],
                        Vec3::X,
                        [u + (4.0 - z1_px), v + 8.0, u + (4.0 - z0_px), v + 16.0],
                        extra,
                    );
                } else if !is_overlay {
                    emit_quad([(p[0], 0), (p[1], 0), (p[1], 1), (p[0], 1)], Vec3::X, UV_MEAT, 0.0);
                }
                if ext_nz {
                    emit_quad(
                        [(p[1], 0), (p[2], 0), (p[2], 1), (p[1], 1)],
                        Vec3::NEG_Z,
                        [u + 8.0 + (4.0 - x1_px), v + 8.0, u + 8.0 + (4.0 - x0_px), v + 16.0],
                        extra,
                    );
                } else if !is_overlay {
                    emit_quad([(p[1], 0), (p[2], 0), (p[2], 1), (p[1], 1)], Vec3::NEG_Z, UV_MEAT, 0.0);
                }
                if ext_nx {
                    emit_quad(
                        [(p[2], 0), (p[3], 0), (p[3], 1), (p[2], 1)],
                        Vec3::NEG_X,
                        [u + 16.0 + (z0_px + 4.0), v + 8.0, u + 16.0 + (z1_px + 4.0), v + 16.0],
                        extra,
                    );
                } else if !is_overlay {
                    emit_quad([(p[2], 0), (p[3], 0), (p[3], 1), (p[2], 1)], Vec3::NEG_X, UV_MEAT, 0.0);
                }
                if ext_pz {
                    emit_quad(
                        [(p[3], 0), (p[0], 0), (p[0], 1), (p[3], 1)],
                        Vec3::Z,
                        [u + 24.0 + (x0_px + 4.0), v + 8.0, u + 24.0 + (x1_px + 4.0), v + 16.0],
                        extra,
                    );
                } else if !is_overlay {
                    emit_quad([(p[3], 0), (p[0], 0), (p[0], 1), (p[3], 1)], Vec3::Z, UV_MEAT, 0.0);
                }
                emit_quad(
                    [(p[0], 0), (p[3], 0), (p[2], 0), (p[1], 0)],
                    Vec3::Y,
                    [u + 8.0 + (4.0 - x1_px), v + (4.0 - z1_px), u + 8.0 + (4.0 - x0_px), v + (4.0 - z0_px)],
                    extra,
                );
                emit_quad(
                    [(p[1], 1), (p[2], 1), (p[3], 1), (p[0], 1)],
                    Vec3::NEG_Y,
                    [u + 16.0 + (4.0 - x1_px), v + (4.0 - z0_px), u + 16.0 + (4.0 - x0_px), v + (4.0 - z1_px)],
                    extra,
                );
            }
        }
        let sz = if rear_crater { 1.0_f32 } else { -1.0_f32 };
        ordered_box(mesh, 1, [-2.0, 3.0, 0.1 * sz], [2.0, 6.4, 3.4 * sz], UV_BRAIN);
        ordered_box(mesh, 1, [-2.1, 0.1, 0.1 * sz], [2.1, 2.4, 3.5 * sz], UV_MEAT);
        ordered_box(mesh, 1, [-1.9, 0.1, 0.4 * sz], [1.9, 1.4, 3.2 * sz], UV_BONE);
        ordered_box(mesh, 1, [-2.1, 6.8, 0.2 * sz], [2.1, 7.8, 2.6 * sz], UV_BONE);
        return;
    }

    // Side blow-out: `mode == 1` -> Right (`+X, -Z`, idx=1), `mode == 3` -> Left (`-X, -Z`, idx=0).
    let blown = if mode == 1 { 1u8 } else { 0u8 };
    let blown_qx = (blown & 1) != 0;
    let blown_qz = (blown & 2) != 0;

    for idx in 0u8..4 {
        if idx == blown {
            continue;
        }
        let qx = (idx & 1) != 0;
        let qz = (idx & 2) != 0;
        let (x0_px, x1_px) = if qx { (0.0_f32, 4.0_f32) } else { (-4.0, 0.0) };
        let (z0_px, z1_px) = if qz { (0.0_f32, 4.0_f32) } else { (-4.0, 0.0) };

        for (layer_uv, extra) in [([0.0_f32, 0.0_f32], 0.0_f32), ([32.0, 0.0], 0.5)] {
            let [u, v] = layer_uv;
            let is_overlay = extra > 0.0;
            // Expand only outer skin faces for the hat overlay; keep cut planes flush at 0.
            let lx0 = (x0_px - if !qx { extra } else { 0.0 }) / 16.0;
            let lx1 = (x1_px + if qx { extra } else { 0.0 }) / 16.0;
            let lz0 = (z0_px - if !qz { extra } else { 0.0 }) / 16.0;
            let lz1 = (z1_px + if qz { extra } else { 0.0 }) / 16.0;
            let p = [
                Vec3::new(lx1, 0., lz1),
                Vec3::new(lx1, 0., lz0),
                Vec3::new(lx0, 0., lz0),
                Vec3::new(lx0, 0., lz1),
            ];
            // +X face
            if qx {
                emit_quad(
                    [(p[0], 0), (p[1], 0), (p[1], 1), (p[0], 1)],
                    Vec3::X,
                    [u + (4.0 - z1_px), v + 8.0, u + (4.0 - z0_px), v + 16.0],
                    extra,
                );
            } else if !is_overlay && blown_qx && qz == blown_qz {
                emit_quad(
                    [(p[0], 0), (p[1], 0), (p[1], 1), (p[0], 1)],
                    Vec3::X,
                    UV_MEAT,
                    0.0,
                );
            }
            // -Z face
            if !qz {
                emit_quad(
                    [(p[1], 0), (p[2], 0), (p[2], 1), (p[1], 1)],
                    Vec3::NEG_Z,
                    [
                        u + 8.0 + (4.0 - x1_px),
                        v + 8.0,
                        u + 8.0 + (4.0 - x0_px),
                        v + 16.0,
                    ],
                    extra,
                );
            } else if !is_overlay && !blown_qz && qx == blown_qx {
                emit_quad(
                    [(p[1], 0), (p[2], 0), (p[2], 1), (p[1], 1)],
                    Vec3::NEG_Z,
                    UV_MEAT,
                    0.0,
                );
            }
            // -X face
            if !qx {
                emit_quad(
                    [(p[2], 0), (p[3], 0), (p[3], 1), (p[2], 1)],
                    Vec3::NEG_X,
                    [
                        u + 16.0 + (z0_px + 4.0),
                        v + 8.0,
                        u + 16.0 + (z1_px + 4.0),
                        v + 16.0,
                    ],
                    extra,
                );
            } else if !is_overlay && !blown_qx && qz == blown_qz {
                emit_quad(
                    [(p[2], 0), (p[3], 0), (p[3], 1), (p[2], 1)],
                    Vec3::NEG_X,
                    UV_MEAT,
                    0.0,
                );
            }
            // +Z face
            if qz {
                emit_quad(
                    [(p[3], 0), (p[0], 0), (p[0], 1), (p[3], 1)],
                    Vec3::Z,
                    [
                        u + 24.0 + (x0_px + 4.0),
                        v + 8.0,
                        u + 24.0 + (x1_px + 4.0),
                        v + 16.0,
                    ],
                    extra,
                );
            } else if !is_overlay && blown_qz && qx == blown_qx {
                emit_quad(
                    [(p[3], 0), (p[0], 0), (p[0], 1), (p[3], 1)],
                    Vec3::Z,
                    UV_MEAT,
                    0.0,
                );
            }
            // +Y top face
            emit_quad(
                [(p[0], 0), (p[3], 0), (p[2], 0), (p[1], 0)],
                Vec3::Y,
                [
                    u + 8.0 + (4.0 - x1_px),
                    v + (4.0 - z1_px),
                    u + 8.0 + (4.0 - x0_px),
                    v + (4.0 - z0_px),
                ],
                extra,
            );
            // -Y bottom face
            emit_quad(
                [(p[1], 1), (p[2], 1), (p[3], 1), (p[0], 1)],
                Vec3::NEG_Y,
                [
                    u + 16.0 + (4.0 - x1_px),
                    v + (4.0 - z0_px),
                    u + 16.0 + (4.0 - x0_px),
                    v + (4.0 - z1_px),
                ],
                extra,
            );
        }
    }

    // 3D voxel brain + jagged ivory skull rim attached to head-bottom bone 1 (y in [0..8] px).
    let sx = if blown_qx { 1.0_f32 } else { -1.0_f32 };
    let sz = if blown_qz { 1.0_f32 } else { -1.0_f32 };
    // Main brain hemisphere (3.5 x 3.2 x 5.6 px)
    ordered_box(mesh, 1, [-0.3 * sx, 3.2, -2.3 * sz], [3.2 * sx, 6.4, 3.3 * sz], UV_BRAIN);
    // Protruding brain lobe (2.2 x 2.0 x 2.6 px)
    ordered_box(mesh, 1, [1.6 * sx, 3.8, 1.3 * sz], [3.8 * sx, 5.8, 3.9 * sz], UV_BRAIN);
    // Bloody cavity base + lower jaw/chin bone remnant inside the bullet-gnawed quadrant
    ordered_box(mesh, 1, [0.1 * sx, 0.2, 0.1 * sz], [3.5 * sx, 2.5, 3.5 * sz], UV_MEAT);
    ordered_box(mesh, 1, [0.0, 0.1, 0.0], [2.7 * sx, 1.5, 2.7 * sz], UV_BONE);
    // Jagged 0.7 px ivory skull rim strips
    ordered_box(mesh, 1, [0.0, 2.5, 0.3 * sz], [0.7 * sx, 7.6, 3.6 * sz], UV_BONE);
    ordered_box(mesh, 1, [0.3 * sx, 2.9, 0.0], [3.6 * sx, 7.4, 0.7 * sz], UV_BONE);
    ordered_box(mesh, 1, [0.0, 7.2, 0.0], [2.4 * sx, 7.9, 2.1 * sz], UV_BONE);
    ordered_box(mesh, 1, [0.0, 2.2, 0.0], [2.9 * sx, 2.9, 2.8 * sz], UV_BONE);
}

fn add_head_stage2(mesh: &mut BakedGeoMesh, quadrant: u8) {
    // Heavily bullet-gnawed skull on head bone 1 (never vanishes completely!):
    // intact lower jawbone + slightly chipped ivory cranium + ragged meat strips + exposed brain.
    let blown = quadrant & 0b11;
    let sx = if (blown & 1) != 0 { 1.0_f32 } else { -1.0_f32 };
    let sz = if (blown & 2) != 0 { 1.0_f32 } else { -1.0_f32 };
    // Bloody neck collar on upper torso bone 2
    push_gore_box(mesh, 2, [-2.2, -0.2, -2.2], [2.2, 0.9, 2.2], UV_MEAT);
    push_gore_box(mesh, 2, [-0.8, 0.2, -0.8], [0.8, 1.8, 0.8], UV_BONE);
    // Lower jaw & mandible (ivory bone + ragged crimson chin/cheek tissue)
    push_gore_box(mesh, 1, [-2.5, 0.2, -3.2], [2.5, 1.9, 2.2], UV_BONE);
    ordered_box(mesh, 1, [-3.3 * sx, 0.3, -3.3 * sz], [1.6 * sx, 2.3, 2.6 * sz], UV_MEAT);
    // Core bullet-chipped ivory cranium (carved deeper on the hit quadrant `(sx, sz)`)
    push_gore_box(mesh, 1, [-2.8, 1.8, -2.8], [2.8, 5.4, 2.8], UV_BONE);
    ordered_box(mesh, 1, [-3.0 * sx, 4.6, -3.0 * sz], [1.2 * sx, 7.1, 1.4 * sz], UV_BONE);
    // Jagged cranium rim ridges around the chewed cavity
    ordered_box(mesh, 1, [-0.2 * sx, 4.8, 0.4 * sz], [0.9 * sx, 7.0, 3.1 * sz], UV_BONE);
    ordered_box(mesh, 1, [0.4 * sx, 4.5, -0.2 * sz], [3.1 * sx, 6.8, 0.9 * sz], UV_BONE);
    // Exposed pink brain chunks nested inside the gnawed cavity
    ordered_box(mesh, 1, [-0.4 * sx, 4.2, -0.4 * sz], [2.9 * sx, 6.7, 2.9 * sz], UV_BRAIN);
    ordered_box(mesh, 1, [1.2 * sx, 3.6, 1.0 * sz], [3.2 * sx, 5.5, 3.2 * sz], UV_BRAIN);
    // Ragged dark-crimson meat shreds clinging to opposite temple/back of skull
    ordered_box(mesh, 1, [-3.5 * sx, 1.4, -3.4 * sz], [-1.8 * sx, 6.2, 2.4 * sz], UV_MEAT);
    ordered_box(mesh, 1, [-2.8 * sx, 1.2, -3.5 * sz], [2.4 * sx, 5.6, -1.9 * sz], UV_MEAT);
}

fn add_head_stage3(mesh: &mut BakedGeoMesh) {
    // Extruded brain & bone shards from a track-crushed head (bone 1).
    push_gore_box(mesh, 1, [3.6, 1.2, -1.8], [5.4, 3.4, 1.6], UV_BRAIN);
    push_gore_box(mesh, 1, [-5.2, 1.4, -1.4], [-3.6, 3.2, 1.8], UV_MEAT);
    push_gore_box(mesh, 1, [3.8, 2.8, -0.8], [5.8, 3.7, 0.6], UV_BONE);
}

fn add_torso_stage2_through(mesh: &mut BakedGeoMesh) {
    // Through-cavity torn torso with central 3D white spine column (1.5 x 5.5 x 1.5 px) + torn meat collars.
    push_gore_box(mesh, 2, [-4.0, -3.0, -2.0], [4.0, 0.0, 2.0], UV_MEAT);
    push_gore_box(mesh, 4, [-4.0, 0.0, -2.0], [4.0, 3.0, 2.0], UV_MEAT);
    push_gore_box(mesh, 3, [2.3, -3.2, -1.9], [3.9, 3.2, 1.9], UV_THORAX);
    push_gore_box(mesh, 3, [-3.9, -3.2, -1.9], [-2.3, 3.2, 1.9], UV_THORAX);
    push_gore_box(mesh, 3, [-0.75, -2.75, -0.75], [0.75, 2.75, 0.75], UV_BONE);
    push_gore_box(mesh, 3, [1.1, 0.8, -0.6], [2.6, 1.5, 0.4], UV_BONE);
    push_gore_box(mesh, 3, [-2.6, -0.6, -0.4], [-1.0, 0.1, 0.6], UV_BONE);
}

fn add_torso_carved(
    mesh: &mut BakedGeoMesh,
    [u, v]: [f32; 2],
    extra: f32,
    carve_thorax: bool,
    carve_stomach: bool,
    quadrant: u8,
) {
    let [w, h, d] = [8.0_f32, 12.0_f32, 4.0_f32];
    let x = (w * 0.5 + extra) / 16.;
    let z = (d * 0.5 + extra) / 16.;
    let p = [
        Vec3::new(x, 0., z),
        Vec3::new(x, 0., -z),
        Vec3::new(-x, 0., -z),
        Vec3::new(-x, 0., z),
    ];
    let back = quadrant == 2;
    let carved_face_idx = if back { 3usize } else { 1usize };
    let cx = match quadrant {
        1 => 1.35_f32,
        3 => -1.35_f32,
        _ => 0.0_f32,
    };

    let quad = |mesh: &mut BakedGeoMesh, points: [(Vec3, u32); 4], normal: Vec3, rect: [f32; 4]| {
        let start = mesh.vertices.len() as u32;
        let [l, t, r, b] = rect;
        for ((pos, ring), [s, y]) in points.into_iter().zip([[l, t], [r, t], [r, b], [l, b]]) {
            let offset = if ring == 0 {
                extra
            } else if ring == 2 {
                -extra
            } else {
                0.
            };
            mesh.vertices.push(GeoVertex {
                pos: (pos + Vec3::Y * offset / 16.).to_array(),
                normal: normal.to_array(),
                uv: [s / 64., y / 64.],
                bone_idx: 2 + ring,
                deco_bit: -1,
                heat: 0.76,
                _pad: 0.,
            });
        }
        mesh.indices.extend([0, 3, 2, 0, 2, 1].map(|i| start + i));
    };

    let emit_framed_face = |mesh: &mut BakedGeoMesh, ring: u32, hx0: f32, hx1: f32, hy0: f32, hy1: f32| {
        let bone_idx = 2 + ring;
        let z_px = if back { 2.0_f32 } else { -2.0_f32 };
        let normal = if back { Vec3::Z } else { Vec3::NEG_Z };
        let v_top = v + d + ring as f32 * 6.0;
        let s_of = |x_px: f32| {
            if back {
                u + d + w + d + (x_px + 4.0)
            } else {
                u + d + (4.0 - x_px)
            }
        };
        let t_of = |y_px: f32| v_top + (-y_px);
        let strips = [
            (-4.0_f32, 4.0_f32, hy1, 0.0_f32),
            (-4.0, 4.0, -6.0, hy0),
            (-4.0, hx0, hy0, hy1),
            (hx1, 4.0, hy0, hy1),
        ];
        for (sx0, sx1, sy0, sy1) in strips {
            if sx1 <= sx0 || sy1 <= sy0 {
                continue;
            }
            let start = mesh.vertices.len() as u32;
            let (corners, uvs) = if back {
                (
                    [
                        [sx0 / 16., sy1 / 16., z_px / 16.],
                        [sx1 / 16., sy1 / 16., z_px / 16.],
                        [sx1 / 16., sy0 / 16., z_px / 16.],
                        [sx0 / 16., sy0 / 16., z_px / 16.],
                    ],
                    [
                        [s_of(sx0) / 64., t_of(sy1) / 64.],
                        [s_of(sx1) / 64., t_of(sy1) / 64.],
                        [s_of(sx1) / 64., t_of(sy0) / 64.],
                        [s_of(sx0) / 64., t_of(sy0) / 64.],
                    ],
                )
            } else {
                (
                    [
                        [sx1 / 16., sy1 / 16., z_px / 16.],
                        [sx0 / 16., sy1 / 16., z_px / 16.],
                        [sx0 / 16., sy0 / 16., z_px / 16.],
                        [sx1 / 16., sy0 / 16., z_px / 16.],
                    ],
                    [
                        [s_of(sx1) / 64., t_of(sy1) / 64.],
                        [s_of(sx0) / 64., t_of(sy1) / 64.],
                        [s_of(sx0) / 64., t_of(sy0) / 64.],
                        [s_of(sx1) / 64., t_of(sy0) / 64.],
                    ],
                )
            };
            for (pos, uv) in corners.into_iter().zip(uvs) {
                mesh.vertices.push(GeoVertex {
                    pos,
                    normal: normal.to_array(),
                    uv,
                    bone_idx,
                    deco_bit: -1,
                    heat: 0.76,
                    _pad: 0.,
                });
            }
            mesh.indices.extend([0, 3, 2, 0, 2, 1].map(|i| start + i));
        }
    };

    for (face_idx, (a, b, normal, s, width)) in [
        (0, 1, Vec3::X, u, d),
        (1, 2, Vec3::NEG_Z, u + d, w),
        (2, 3, Vec3::NEG_X, u + d + w, d),
        (3, 0, Vec3::Z, u + d + w + d, w),
    ]
    .into_iter()
    .enumerate()
    {
        for ring in 0u32..2 {
            let carved = face_idx == carved_face_idx
                && ((ring == 0 && carve_thorax) || (ring == 1 && carve_stomach));
            if carved {
                if extra == 0.0 {
                    if ring == 0 {
                        emit_framed_face(mesh, 0, cx - 2.6, cx + 2.6, -5.2, -0.8);
                    } else {
                        emit_framed_face(mesh, 1, cx - 2.5, cx + 2.5, -5.1, -0.9);
                    }
                }
                continue;
            }
            let height = h / 2.0;
            let y = v + d + ring as f32 * height;
            quad(
                mesh,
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
        mesh,
        [(p[0], 0), (p[3], 0), (p[2], 0), (p[1], 0)],
        Vec3::Y,
        [u + d, v, u + d + w, v + d],
    );
    quad(
        mesh,
        [(p[1], 2), (p[2], 2), (p[3], 2), (p[0], 2)],
        Vec3::NEG_Y,
        [u + d + w, v + d, u + d + w + w, v],
    );
}

fn add_torso_gore_inserts(mesh: &mut BakedGeoMesh, thorax_s: u8, stomach_s: u8, quadrant: u8) {
    let z_sign = if quadrant == 2 { 1.0_f32 } else { -1.0_f32 };
    let cx = match quadrant {
        1 => 1.35_f32,
        3 => -1.35_f32,
        _ => 0.0_f32,
    };
    match thorax_s {
        MUTILATION_STAGE_PARTIAL | MUTILATION_STAGE_DESTROYED => {
            // 1.8 px deep dark thoracic cavity backing + torn inner walls on bone 2.
            ordered_box(
                mesh,
                2,
                [cx - 2.7, -5.3, -0.25 * z_sign],
                [cx + 2.7, -0.7, 0.25 * z_sign],
                UV_THORAX,
            );
            ordered_box(mesh, 2, [cx - 2.7, -1.0, 0.2 * z_sign], [cx + 2.7, -0.6, 2.0 * z_sign], UV_MEAT);
            ordered_box(mesh, 2, [cx - 2.7, -5.4, 0.2 * z_sign], [cx + 2.7, -5.0, 2.0 * z_sign], UV_MEAT);
            ordered_box(mesh, 2, [cx - 2.8, -5.2, 0.2 * z_sign], [cx - 2.4, -0.8, 2.0 * z_sign], UV_MEAT);
            ordered_box(mesh, 2, [cx + 2.4, -5.2, 0.2 * z_sign], [cx + 2.8, -0.8, 2.0 * z_sign], UV_MEAT);
            // 3 horizontal broken 3D ribs (4.4 x 0.7 x 0.7 px) protruding slightly across cavity.
            ordered_box(mesh, 2, [cx - 2.3, -2.0, 1.55 * z_sign], [cx + 2.1, -1.3, 2.25 * z_sign], UV_BONE);
            ordered_box(mesh, 2, [cx - 2.1, -3.4, 1.55 * z_sign], [cx + 2.3, -2.7, 2.25 * z_sign], UV_BONE);
            ordered_box(mesh, 2, [cx - 2.3, -4.8, 1.55 * z_sign], [cx + 2.1, -4.1, 2.25 * z_sign], UV_BONE);
            if thorax_s == MUTILATION_STAGE_DESTROYED {
                push_gore_box(mesh, 2, [-0.75, -5.2, -0.75], [0.75, -0.8, 0.75], UV_BONE);
            }
        }
        MUTILATION_STAGE_CRUSHED => {
            // Laterally extruded ribs & thoracic organs (+-1.2..2.4 px past torso sides).
            push_gore_box(mesh, 2, [3.6, -4.6, -1.5], [5.8, -2.2, 1.4], UV_MEAT);
            push_gore_box(mesh, 2, [3.8, -3.5, -0.8], [6.2, -2.7, 0.5], UV_BONE);
            push_gore_box(mesh, 2, [-5.6, -4.8, -1.4], [-3.6, -2.4, 1.3], UV_THORAX);
            push_gore_box(mesh, 2, [-6.3, -4.0, -0.5], [-3.8, -3.2, 0.8], UV_BONE);
        }
        _ => {}
    }
    match stomach_s {
        MUTILATION_STAGE_PARTIAL | MUTILATION_STAGE_DESTROYED => {
            // Abdominal cavity backing + walls on bone 3.
            ordered_box(
                mesh,
                3,
                [cx - 2.6, -5.2, -0.2 * z_sign],
                [cx + 2.6, -0.8, 0.4 * z_sign],
                UV_MEAT,
            );
            ordered_box(mesh, 3, [cx - 2.6, -1.1, 0.4 * z_sign], [cx + 2.6, -0.7, 2.0 * z_sign], UV_MEAT);
            ordered_box(mesh, 3, [cx - 2.6, -5.3, 0.4 * z_sign], [cx + 2.6, -4.9, 2.0 * z_sign], UV_MEAT);
            ordered_box(mesh, 3, [cx - 2.7, -5.1, 0.4 * z_sign], [cx - 2.3, -0.9, 2.0 * z_sign], UV_MEAT);
            ordered_box(mesh, 3, [cx + 2.3, -5.1, 0.4 * z_sign], [cx + 2.7, -0.9, 2.0 * z_sign], UV_MEAT);
            // 3 stepped 3D intestine loops protruding 0.8..1.6 px outward on lower torso / pelvis.
            ordered_box(
                mesh,
                3,
                [cx - 1.9, -2.5, 1.2 * z_sign],
                [cx + 1.7, -1.4, 2.9 * z_sign],
                UV_INTESTINE,
            );
            ordered_box(
                mesh,
                3,
                [cx - 2.1, -3.9, 1.3 * z_sign],
                [cx + 2.1, -2.7, 3.55 * z_sign],
                UV_INTESTINE,
            );
            ordered_box(
                mesh,
                4,
                [cx - 1.5, 0.7, 1.3 * z_sign],
                [cx + 1.3, 2.0, 3.2 * z_sign],
                UV_INTESTINE,
            );
            if stomach_s == MUTILATION_STAGE_DESTROYED {
                push_gore_box(mesh, 4, [-0.75, 0.8, -0.75], [0.75, 5.2, 0.75], UV_BONE);
            }
        }
        MUTILATION_STAGE_CRUSHED => {
            // Laterally extruded coiled intestines (+-1.4..2.4 px past waist sides).
            push_gore_box(mesh, 4, [3.6, 1.1, -1.4], [6.3, 3.4, 1.2], UV_INTESTINE);
            push_gore_box(mesh, 4, [-6.1, 1.6, -1.2], [-3.6, 3.9, 1.4], UV_INTESTINE);
        }
        _ => {}
    }
}

fn add_part_upper_only(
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
    let mut quad = |points: [(Vec3, u32); 4], normal: Vec3, rect: [f32; 4]| {
        let start = mesh.vertices.len() as u32;
        let [l, t, r, b] = rect;
        for ((pos, ring), [s, y]) in points.into_iter().zip([[l, t], [r, t], [r, b], [l, b]]) {
            let offset = if ring == 0 { extra } else { 0. };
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
    let height = h * 0.5;
    let y = v + d;
    for (a, b, normal, s, width) in [
        (0, 1, Vec3::X, u, d),
        (1, 2, Vec3::NEG_Z, u + d, w),
        (2, 3, Vec3::NEG_X, u + d + w, d),
        (3, 0, Vec3::Z, u + d + w + d, w),
    ] {
        quad(
            [(p[a], 0), (p[b], 0), (p[b], 1), (p[a], 1)],
            normal,
            [s, y, s + width, y + height],
        );
    }
    quad(
        [(p[0], 0), (p[3], 0), (p[2], 0), (p[1], 0)],
        Vec3::Y,
        [u + d, v, u + d + w, v + d],
    );
}

/// Emits an outward-CCW skinned rectangular prism connecting `ring_top` to `ring_bot` (e.g. an
/// intact articulated bone shaft or torn flesh strip that bends cleanly with ragdoll limb joints).
fn add_skinned_prism(
    mesh: &mut BakedGeoMesh,
    ring_top: u32,
    ring_bot: u32,
    center_xz_px: [f32; 2],
    half_xz_px: [f32; 2],
    uv_rect_px: [f32; 4],
) {
    let cx = center_xz_px[0] / 16.0;
    let cz = center_xz_px[1] / 16.0;
    let hx = half_xz_px[0] / 16.0;
    let hz = half_xz_px[1] / 16.0;
    if hx <= 0.0 || hz <= 0.0 {
        return;
    }
    let p = [
        Vec3::new(cx + hx, 0.0, cz + hz),
        Vec3::new(cx + hx, 0.0, cz - hz),
        Vec3::new(cx - hx, 0.0, cz - hz),
        Vec3::new(cx - hx, 0.0, cz + hz),
    ];
    let [l, t, r, b] = uv_rect_px.map(|v| v / 64.0);
    let uvs = [[l, t], [r, t], [r, b], [l, b]];
    let mut quad = |points: [(Vec3, u32); 4], normal: Vec3| {
        let start = mesh.vertices.len() as u32;
        for ((pos, bone_idx), uv) in points.into_iter().zip(uvs) {
            mesh.vertices.push(GeoVertex {
                pos: pos.to_array(),
                normal: normal.to_array(),
                uv,
                bone_idx,
                deco_bit: -1,
                heat: 0.76,
                _pad: 0.0,
            });
        }
        mesh.indices.extend([0, 3, 2, 0, 2, 1].map(|i| start + i));
    };
    for (a, b_idx, normal) in [
        (0, 1, Vec3::X),
        (1, 2, Vec3::NEG_Z),
        (2, 3, Vec3::NEG_X),
        (3, 0, Vec3::Z),
    ] {
        quad(
            [
                (p[a], ring_top),
                (p[b_idx], ring_top),
                (p[b_idx], ring_bot),
                (p[a], ring_bot),
            ],
            normal,
        );
    }
    quad(
        [
            (p[0], ring_top),
            (p[3], ring_top),
            (p[2], ring_top),
            (p[1], ring_top),
        ],
        Vec3::Y,
    );
    quad(
        [
            (p[1], ring_bot),
            (p[2], ring_bot),
            (p[3], ring_bot),
            (p[0], ring_bot),
        ],
        Vec3::NEG_Y,
    );
}

fn add_limb_stage1_upper_wound(
    mesh: &mut BakedGeoMesh,
    first: u32,
    [w, _, d]: [f32; 3],
    rear: bool,
) {
    let z_sign = if rear { 1.0_f32 } else { -1.0_f32 };
    // Torn meat rim & exposed upper femur/humerus shaft on the hit upper segment (`first`).
    ordered_box(
        mesh,
        first,
        [-w * 0.46, -5.2, 0.35 * z_sign],
        [w * 0.46, -1.2, (d * 0.52 + 0.55) * z_sign],
        UV_MEAT,
    );
    ordered_box(
        mesh,
        first,
        [-0.72, -4.8, 0.85 * z_sign],
        [0.72, -1.6, (d * 0.52 + 0.72) * z_sign],
        UV_BONE,
    );
}

fn add_limb_stage1_gnawed_lower(mesh: &mut BakedGeoMesh, first: u32, [w, _, d]: [f32; 3]) {
    let joint = first + 1;
    let tip = first + 2;
    let is_leg = matches!(first, 11 | 14);
    let bone_r = if is_leg { 0.88 } else { 0.72 };
    // Torn crimson flesh cuff at the elbow/knee transition
    push_gore_box(
        mesh,
        joint,
        [-w * 0.5, -0.7, -d * 0.5],
        [w * 0.5, 0.4, d * 0.5],
        UV_MEAT,
    );
    // Intact continuous ivory lower-limb bone shaft (radius/tibia) spanning joint -> tip
    add_skinned_prism(mesh, joint, tip, [0.0, 0.0], [bone_r, bone_r], UV_BONE);
    // Surviving gnawed crimson meat strip clinging along the back/side of the lower bone
    add_skinned_prism(
        mesh,
        joint,
        tip,
        [0.45, 0.45],
        [w * 0.30, d * 0.30],
        UV_MEAT,
    );
    // Ragged hand/foot remnant at the tip ring so the lower limb never disappears
    push_gore_box(
        mesh,
        tip,
        [-w * 0.38, -0.5, -d * 0.38],
        [w * 0.38, 1.3, d * 0.38],
        UV_MEAT,
    );
    push_gore_box(
        mesh,
        tip,
        [-bone_r, -0.7, -bone_r],
        [bone_r, 0.5, bone_r],
        UV_BONE,
    );
}

fn add_limb_stage2_skeletonized(mesh: &mut BakedGeoMesh, first: u32, [w, _, d]: [f32; 3]) {
    let joint = first + 1;
    let tip = first + 2;
    let is_leg = matches!(first, 11 | 14);
    let upper_r = if is_leg { 0.86 } else { 0.70 };
    let lower_r = if is_leg { 0.74 } else { 0.60 };
    let knob_r = if is_leg { 1.18 } else { 1.00 };
    // Torn crimson meat collar at the shoulder/hip root
    push_gore_box(
        mesh,
        first,
        [-w * 0.46, -1.6, -d * 0.46],
        [w * 0.46, 0.2, d * 0.46],
        UV_MEAT,
    );
    // Continuous slightly-chipped upper bone (humerus/femur) + elbow/knee joint condyle
    add_skinned_prism(mesh, first, joint, [0.0, 0.0], [upper_r, upper_r], UV_BONE);
    push_gore_box(
        mesh,
        joint,
        [-knob_r, -0.9, -knob_r],
        [knob_r, 0.9, knob_r],
        UV_BONE,
    );
    // Sparse ragged meat scrap clinging around the joint & upper shaft
    push_gore_box(
        mesh,
        joint,
        [-0.5, -1.4, -knob_r - 0.3],
        [knob_r + 0.35, 1.1, 0.6],
        UV_MEAT,
    );
    // Continuous slightly-chipped lower bone (radius/tibia) + bony hand/foot tip
    add_skinned_prism(mesh, joint, tip, [0.0, 0.0], [lower_r, lower_r], UV_BONE);
    push_gore_box(
        mesh,
        tip,
        [-knob_r * 0.9, -0.6, -knob_r * 0.9],
        [knob_r * 0.9, 0.9, knob_r * 0.9],
        UV_BONE,
    );
}

fn add_limb_stage3_shards(mesh: &mut BakedGeoMesh, first: u32) {
    let joint = first + 1;
    let sx = if matches!(first, 5 | 11) { 1.0_f32 } else { -1.0_f32 };
    ordered_box(mesh, joint, [sx * 1.4, -1.2, -0.6], [sx * 3.4, 0.5, 0.6], UV_BONE);
    ordered_box(mesh, joint, [sx * 1.2, -2.0, -1.2], [sx * 2.8, 0.2, 1.2], UV_MEAT);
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
    fn dismembered_skin_keeps_gnawed_skull_and_skeletonized_bones_without_vanishing() {
        let mut pixels = image::RgbaImage::from_pixel(64, 64, image::Rgba([40, 120, 60, 255]));
        let mesh = dismembered_skin(false, 0x01 | 0x40, 0, false, &mut pixels);
        // Gnawed head keeps skull geometry on bone 1 (never vanishes completely)
        assert!(mesh.vertices.iter().any(|v| v.bone_idx == 1 && uv_in_rect(v.uv, UV_BONE)));
        // Skeletonized right leg keeps continuous bone across all 3 rings (11..=13)
        for ring in 11..=13u32 {
            assert!(
                mesh.vertices.iter().any(|v| v.bone_idx == ring && uv_in_rect(v.uv, UV_BONE)),
                "skeletonized right leg must retain bone ring {ring}"
            );
        }
        assert!(mesh.vertices.iter().any(|v| (14..=16).contains(&v.bone_idx)));
        // Neck stump crimson + pale bone center
        assert!(pixels.get_pixel(21, 16).0[0] >= 80 && pixels.get_pixel(21, 16).0[1] <= 30);
        assert!(pixels.get_pixel(24, 18).0[0] >= 180 && pixels.get_pixel(24, 18).0[2] >= 150);
        // Fully torn-open corpse (all 7 zones 0x7F, non-crushed) keeps non-empty gnawed skull,
        // torso spine, and skeletonized limbs so corpse never vanishes or uploads empty buffers.
        let mut full_px = image::RgbaImage::from_pixel(64, 64, image::Rgba([40, 120, 60, 255]));
        let torn = dismembered_skin(false, 0x7F, 0, false, &mut full_px);
        assert!(!torn.vertices.is_empty() && !torn.indices.is_empty());
        assert!(torn.vertices.iter().any(|v| v.bone_idx == 1));
        assert!(torn.vertices.iter().any(|v| (2..=4).contains(&v.bone_idx)));
        assert!(torn.vertices.iter().any(|v| (5..=16).contains(&v.bone_idx)));
    }

    #[test]
    fn crushed_skin_keeps_full_body_and_uniform_instead_of_red_meat_block() {
        // Crushed body with intact head (0x7E): head, torso, arms, and legs all stay visible.
        let mut px = image::RgbaImage::from_pixel(64, 64, image::Rgba([40, 120, 60, 255]));
        let intact_head = dismembered_skin(false, 0x7E, 0, true, &mut px);
        for range in [0..=1, 2..=4, 5..=7, 8..=10, 11..=13, 14..=16] {
            assert!(
                intact_head.vertices.iter().any(|v| range.contains(&v.bone_idx)),
                "crushed corpse must keep bone range {range:?} visible"
            );
        }
        // Front/back torso uniform must remain mostly recognizable green instead of wiped solid red,
        // while still carrying localized dark-crimson crush blood splatters.
        let mut uniform_kept = 0usize;
        let mut blood_stained = 0usize;
        for y in 20..32 {
            for x in (20..28).chain(32..40) {
                let [r, g, _, _] = px.get_pixel(x, y).0;
                if g > r + 20 {
                    uniform_kept += 1;
                } else if r > g + 20 {
                    blood_stained += 1;
                }
            }
        }
        assert!(uniform_kept >= 100, "expected intact uniform shading, got {uniform_kept}/192");
        assert!(blood_stained >= 16, "expected crimson crush splatters, got {blood_stained}/192");

        // Crushed body with Stage 2 gnawed head (0x7F): keeps gnawed skull on bone 1 + crushed torso/limbs.
        let mut headless_px = image::RgbaImage::from_pixel(64, 64, image::Rgba([40, 120, 60, 255]));
        let headless = dismembered_skin(false, 0x7F, 0, true, &mut headless_px);
        assert!(headless.vertices.iter().any(|v| v.bone_idx == 1 && uv_in_rect(v.uv, UV_BONE)));
        for range in [2..=4, 5..=7, 8..=10, 11..=13, 14..=16] {
            assert!(
                headless.vertices.iter().any(|v| range.contains(&v.bone_idx)),
                "headless crushed corpse must keep bone range {range:?} visible"
            );
        }
        // Bloody neck stump + pale bone center painted on torso top when head popped.
        assert!(headless_px.get_pixel(21, 16).0[0] >= 80 && headless_px.get_pixel(21, 16).0[1] <= 30);
        assert!(headless_px.get_pixel(24, 18).0[0] >= 180 && headless_px.get_pixel(24, 18).0[2] >= 150);
    }

    fn uv_in_rect(uv: [f32; 2], rect_px: [f32; 4]) -> bool {
        let u = uv[0] * 64.0;
        let v = uv[1] * 64.0;
        u >= rect_px[0] - 0.005
            && u <= rect_px[2] + 0.005
            && v >= rect_px[1] - 0.005
            && v <= rect_px[3] + 0.005
    }

    #[test]
    fn gore_swatches_paint_all_five_distinct_textures_in_unused_region() {
        use sector0_protocol::messages::set_mutilation_stage;
        let mut px = image::RgbaImage::from_pixel(64, 64, image::Rgba([10, 20, 30, 255]));
        let mask = set_mutilation_stage(0, BodyZone::Head, MUTILATION_STAGE_PARTIAL);
        let _ = dismembered_skin(false, 0, mask, false, &mut px);

        let swatch_ranges = [
            ("brain", 16..24u32),
            ("bone", 24..30u32),
            ("thorax", 30..38u32),
            ("intestine", 38..44u32),
            ("meat", 44..48u32),
        ];
        let mut averages = Vec::new();
        for (name, ys) in swatch_ranges {
            let mut sum = [0u64; 3];
            let mut count = 0u64;
            for y in ys {
                for x in 56..64 {
                    let [r, g, b, a] = px.get_pixel(x, y).0;
                    assert_eq!(a, 255, "{name} swatch pixel ({x},{y}) must be opaque");
                    assert_ne!([r, g, b], [10, 20, 30], "{name} pixel ({x},{y}) unpainted");
                    sum[0] += u64::from(r);
                    sum[1] += u64::from(g);
                    sum[2] += u64::from(b);
                    count += 1;
                }
            }
            averages.push((
                name,
                [
                    (sum[0] / count) as i32,
                    (sum[1] / count) as i32,
                    (sum[2] / count) as i32,
                ],
            ));
        }
        // Every pair of swatches must have a clearly distinct average color.
        for i in 0..averages.len() {
            for j in (i + 1)..averages.len() {
                let d = (averages[i].1[0] - averages[j].1[0]).abs()
                    + (averages[i].1[1] - averages[j].1[1]).abs()
                    + (averages[i].1[2] - averages[j].1[2]).abs();
                assert!(
                    d >= 35,
                    "swatches {} and {} too similar (L1={d})",
                    averages[i].0,
                    averages[j].0
                );
            }
        }
        // Verify exact signature hues: bone ivory center, brain gyri pink, thorax pale rib streak.
        assert_eq!(px.get_pixel(59, 25).0, [232, 226, 206, 255]);
        assert_eq!(px.get_pixel(58, 16).0, [212, 148, 154, 255]);
        assert_eq!(px.get_pixel(57, 31).0, [218, 210, 192, 255]);
    }

    #[test]
    fn head_stage1_preserves_three_quadrants_and_emits_3d_brain_and_skull_rim() {
        use sector0_protocol::messages::{set_mutilation_quadrant, set_mutilation_stage};
        let intact = skin_mesh(false);
        let intact_head_verts = intact.vertices.iter().filter(|v| v.bone_idx <= 1).count();
        for q in 0u8..4 {
            let mask = set_mutilation_quadrant(
                set_mutilation_stage(0, BodyZone::Head, MUTILATION_STAGE_PARTIAL),
                q,
            );
            let mut px = image::RgbaImage::from_pixel(64, 64, image::Rgba([80, 90, 70, 255]));
            let mesh = dismembered_skin(false, 0, mask, false, &mut px);
            let head_verts: Vec<_> = mesh.vertices.iter().filter(|v| v.bone_idx <= 1).collect();
            assert!(
                head_verts.len() > intact_head_verts,
                "q={q}: expected brain + skull rim + 3 quadrants ({} > {})",
                head_verts.len(),
                intact_head_verts
            );
            assert!(
                head_verts.iter().any(|v| uv_in_rect(v.uv, UV_BRAIN)),
                "q={q}: missing 3D voxel brain geometry"
            );
            assert!(
                head_verts.iter().any(|v| uv_in_rect(v.uv, UV_BONE)),
                "q={q}: missing jagged skull rim geometry"
            );
            // Preserves original skin UVs (u < 32, v < 16) on the 3 surviving quadrants.
            assert!(
                head_verts
                    .iter()
                    .any(|v| v.uv[0] * 64.0 < 32.0 && v.uv[1] * 64.0 < 16.0),
                "q={q}: surviving quadrants must preserve original head skin UVs"
            );
            assert!(
                mesh.indices
                    .iter()
                    .all(|&idx| (idx as usize) < mesh.vertices.len())
            );
        }

        // Head Stage 2 retains heavily bullet-gnawed skull + brain on bone 1 AND neck collar on bone 2.
        let decap_mask = set_mutilation_stage(0, BodyZone::Head, MUTILATION_STAGE_DESTROYED);
        let mut px = image::RgbaImage::from_pixel(64, 64, image::Rgba([80, 90, 70, 255]));
        let decap = dismembered_skin(false, 0x01, decap_mask, false, &mut px);
        assert!(
            decap
                .vertices
                .iter()
                .any(|v| v.bone_idx == 1 && uv_in_rect(v.uv, UV_BONE)),
            "Head Stage 2 must keep chipped ivory skull on bone 1 instead of deleting head"
        );
        assert!(
            decap
                .vertices
                .iter()
                .any(|v| v.bone_idx == 1 && uv_in_rect(v.uv, UV_BRAIN)),
            "Head Stage 2 must expose 3D brain chunks inside the gnawed cavity"
        );
        assert!(
            decap
                .vertices
                .iter()
                .any(|v| v.bone_idx == 2 && uv_in_rect(v.uv, UV_MEAT)),
            "Head Stage 2 must emit crimson neck collar on bone 2"
        );
    }

    #[test]
    fn thorax_stomach_and_limb_stage1_emit_expected_3d_voxel_gore() {
        use sector0_protocol::messages::set_mutilation_stage;

        // Thorax Stage 1: dark cavity + 3D broken ribs on bone 2.
        let mut px = image::RgbaImage::from_pixel(64, 64, image::Rgba([80, 90, 70, 255]));
        let thorax = dismembered_skin(
            false,
            0,
            set_mutilation_stage(0, BodyZone::Thorax, MUTILATION_STAGE_PARTIAL),
            false,
            &mut px,
        );
        assert!(
            thorax
                .vertices
                .iter()
                .any(|v| v.bone_idx == 2 && uv_in_rect(v.uv, UV_THORAX)),
            "Thorax Stage 1 must emit thoracic cavity backing on bone 2"
        );
        let rib_verts = thorax
            .vertices
            .iter()
            .filter(|v| v.bone_idx == 2 && uv_in_rect(v.uv, UV_BONE))
            .count();
        assert_eq!(rib_verts, 3 * 24, "Thorax Stage 1 must emit 3 3D broken ribs");

        // Stomach Stage 1: protruding 3D intestine loops on bones 3 & 4.
        let mut px = image::RgbaImage::from_pixel(64, 64, image::Rgba([80, 90, 70, 255]));
        let stomach = dismembered_skin(
            false,
            0,
            set_mutilation_stage(0, BodyZone::Stomach, MUTILATION_STAGE_PARTIAL),
            false,
            &mut px,
        );
        assert!(
            stomach
                .vertices
                .iter()
                .any(|v| matches!(v.bone_idx, 3 | 4) && uv_in_rect(v.uv, UV_INTESTINE) && v.pos[2].abs() > 2.5 / 16.0),
            "Stomach Stage 1 must emit protruding 3D intestine loops"
        );

        // Limb Stage 1: keeps intact upper segment AND gnawed lower bone shaft spanning elbow -> tip.
        for (zone, elbow_bone, tip_bone) in [
            (BodyZone::RightArm, 6u32, 7u32),
            (BodyZone::LeftArm, 9u32, 10u32),
            (BodyZone::RightLeg, 12u32, 13u32),
            (BodyZone::LeftLeg, 15u32, 16u32),
        ] {
            let mut px = image::RgbaImage::from_pixel(64, 64, image::Rgba([80, 90, 70, 255]));
            let limb_mesh = dismembered_skin(
                false,
                0,
                set_mutilation_stage(0, zone, MUTILATION_STAGE_PARTIAL),
                false,
                &mut px,
            );
            assert!(
                limb_mesh
                    .vertices
                    .iter()
                    .any(|v| v.bone_idx == elbow_bone && uv_in_rect(v.uv, UV_BONE)),
                "{zone:?} Stage 1 must emit exposed bone at joint {elbow_bone}"
            );
            assert!(
                limb_mesh
                    .vertices
                    .iter()
                    .any(|v| v.bone_idx == tip_bone && uv_in_rect(v.uv, UV_BONE)),
                "{zone:?} Stage 1 must keep intact lower bone shaft to tip {tip_bone}"
            );
            assert!(
                limb_mesh
                    .vertices
                    .iter()
                    .any(|v| v.bone_idx == elbow_bone && uv_in_rect(v.uv, UV_MEAT)),
                "{zone:?} Stage 1 must emit torn flesh collar on joint {elbow_bone}"
            );
        }
    }

    #[test]
    fn torso_stage2_limb_stage2_and_stage3_emit_spine_sockets_and_extruded_gore() {
        use sector0_protocol::messages::set_mutilation_stage;

        // Torso Stage 2 (Thorax=2 & Stomach=2): through-cavity + central 3D spine on bone 3.
        let mut px = image::RgbaImage::from_pixel(64, 64, image::Rgba([80, 90, 70, 255]));
        let torso2_mask = set_mutilation_stage(
            set_mutilation_stage(0, BodyZone::Thorax, MUTILATION_STAGE_DESTROYED),
            BodyZone::Stomach,
            MUTILATION_STAGE_DESTROYED,
        );
        let torso2 = dismembered_skin(false, 0x06, torso2_mask, false, &mut px);
        assert!(
            torso2
                .vertices
                .iter()
                .any(|v| v.bone_idx == 3 && uv_in_rect(v.uv, UV_BONE) && v.pos[1].abs() > 2.5 / 16.0),
            "Torso Stage 2 must emit central 3D spine column on bone 3"
        );

        // Limb Stage 2 (RightArm=2, LeftLeg=2): skeletonized bone across all 3 rings (never vanishes!).
        let mut px = image::RgbaImage::from_pixel(64, 64, image::Rgba([80, 90, 70, 255]));
        let limb2_mask = set_mutilation_stage(
            set_mutilation_stage(0, BodyZone::RightArm, MUTILATION_STAGE_DESTROYED),
            BodyZone::LeftLeg,
            MUTILATION_STAGE_DESTROYED,
        );
        let limb2 = dismembered_skin(false, 0x10 | 0x20, limb2_mask, false, &mut px);
        for ring in (5..=7u32).chain(14..=16u32) {
            assert!(
                limb2
                    .vertices
                    .iter()
                    .any(|v| v.bone_idx == ring && uv_in_rect(v.uv, UV_BONE)),
                "Stage 2 limb must keep skeletonized ivory bone across ring {ring}"
            );
        }
        assert!(
            limb2
                .vertices
                .iter()
                .any(|v| v.bone_idx == 5 && uv_in_rect(v.uv, UV_MEAT)),
            "RightArm Stage 2 must keep ragged crimson shoulder cuff on bone 5"
        );
        assert!(
            limb2
                .vertices
                .iter()
                .any(|v| v.bone_idx == 14 && uv_in_rect(v.uv, UV_MEAT)),
            "LeftLeg Stage 2 must keep ragged crimson hip cuff on bone 14"
        );

        // Stage 3 (Track-Crushed Thorax + Stomach + LeftLeg): keep zones + extruded lateral gore.
        let mut px = image::RgbaImage::from_pixel(64, 64, image::Rgba([40, 120, 60, 255]));
        let crush_mask = set_mutilation_stage(
            set_mutilation_stage(
                set_mutilation_stage(0, BodyZone::Thorax, MUTILATION_STAGE_CRUSHED),
                BodyZone::Stomach,
                MUTILATION_STAGE_CRUSHED,
            ),
            BodyZone::LeftLeg,
            MUTILATION_STAGE_CRUSHED,
        );
        let crushed = dismembered_skin(false, 0x26, crush_mask, true, &mut px);
        assert!(
            crushed
                .vertices
                .iter()
                .any(|v| v.bone_idx == 2 && uv_in_rect(v.uv, UV_BONE) && v.pos[0].abs() > 5.0 / 16.0),
            "Stage 3 Thorax must extrude lateral rib shards beyond torso sides"
        );
        assert!(
            crushed
                .vertices
                .iter()
                .any(|v| v.bone_idx == 4 && uv_in_rect(v.uv, UV_INTESTINE) && v.pos[0].abs() > 5.0 / 16.0),
            "Stage 3 Stomach must extrude lateral intestines beyond waist sides"
        );
        assert!(
            crushed
                .vertices
                .iter()
                .any(|v| v.bone_idx == 15 && uv_in_rect(v.uv, UV_BONE) && v.pos[0].abs() > 2.5 / 16.0),
            "Stage 3 LeftLeg must extrude lateral bone shard on knee bone 15"
        );
    }

    #[test]
    fn push_gore_box_triangles_have_outward_ccw_winding_matching_normals() {
        let mut mesh = BakedGeoMesh {
            vertices: vec![],
            indices: vec![],
            bones: vec![],
            bone_by_name: Default::default(),
            units_per_meter: 16.,
        };
        push_gore_box(&mut mesh, 2, [-1.0, -2.0, -0.5], [1.5, 0.5, 1.0], UV_BONE);
        assert_eq!(mesh.vertices.len(), 24);
        assert_eq!(mesh.indices.len(), 36);
        for tri in mesh.indices.chunks_exact(3) {
            let a = Vec3::from_array(mesh.vertices[tri[0] as usize].pos);
            let b = Vec3::from_array(mesh.vertices[tri[1] as usize].pos);
            let c = Vec3::from_array(mesh.vertices[tri[2] as usize].pos);
            let n = Vec3::from_array(mesh.vertices[tri[0] as usize].normal);
            let geo_n = (b - a).cross(c - a).normalize();
            assert!(
                geo_n.dot(n) > 0.999,
                "inverted winding: geo_n={geo_n:?}, expected normal={n:?}"
            );
        }
    }
}
