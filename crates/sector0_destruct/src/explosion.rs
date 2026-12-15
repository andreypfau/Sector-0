use std::collections::{BTreeMap, HashSet};

use crate::{
    BlockDecal, BlockReplacement, BlockStrengthClass, CraterSurfaceMaterial, DecalKind,
    DestructWorldQuery, DestructionResult, ExplosionOptions, SectorRestoreJournal,
};

const MAX_BLAST_POWER: f32 = 16.0;
const FALLOFF_PER_BLOCK: f32 = 0.65;
const RAY_STEP: f64 = 0.45;

const FACE_OFFSETS: [(u8, [i32; 3]); 6] = [
    (0, [0, -1, 0]), // Down (-Y)
    (1, [0, 1, 0]),  // Up (+Y)
    (2, [0, 0, -1]), // North (-Z)
    (3, [0, 0, 1]),  // South (+Z)
    (4, [-1, 0, 0]), // West (-X)
    (5, [1, 0, 0]),  // East (+X)
];

fn blast_resistance(strength: BlockStrengthClass) -> f32 {
    match strength {
        BlockStrengthClass::Air => 0.0,
        BlockStrengthClass::Fragile => 0.15,
        BlockStrengthClass::WoodFence => 0.40,
        BlockStrengthClass::BrickWall => 0.90,
        BlockStrengthClass::ReinforcedConcrete => 2.50,
        BlockStrengthClass::Indestructible => f32::INFINITY,
    }
}

fn mix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn hash_voxel(pos: [i32; 3], salt: u64, seed: u64) -> u64 {
    let px = u64::from(pos[0] as u32);
    let py = u64::from(pos[1] as u32);
    let pz = u64::from(pos[2] as u32);
    let packed = px.wrapping_mul(0x9E37_79B1_85EB_CA87)
        ^ py.wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ pz.wrapping_mul(0x1656_67B1_9E37_79F9)
        ^ salt
        ^ seed;
    mix64(packed)
}

fn hash_unit_f32(pos: [i32; 3], salt: u64, seed: u64) -> f32 {
    ((hash_voxel(pos, salt, seed) >> 40) as f32) * (1.0 / 16_777_216.0)
}

struct AnisotropicBasis {
    shifted_cx: f64,
    cy: f64,
    shifted_cz: f64,
    fwd: [f64; 2],
    right: [f64; 2],
    scale_long: f64,
    scale_lat: f64,
    scale_y: f64,
    shift: f64,
    lobe_amp2: f64,
    lobe_phase2: f64,
    lobe_amp3: f64,
    lobe_phase3: f64,
}

impl AnisotropicBasis {
    fn new(center: [f64; 3], r_exc: f64, in_dir: [f32; 3], seed: u64) -> Self {
        let dir = if in_dir.iter().all(|c| c.is_finite()) {
            let dx = f64::from(in_dir[0]);
            let dy = f64::from(in_dir[1]);
            let dz = f64::from(in_dir[2]);
            let len_sq = dx * dx + dy * dy + dz * dz;
            if len_sq > 1e-8 {
                let inv = 1.0 / len_sq.sqrt();
                [dx * inv, dy * inv, dz * inv]
            } else {
                [0.0, -1.0, 0.0]
            }
        } else {
            [0.0, -1.0, 0.0]
        };

        let s_unit = |salt: u64| -> f64 {
            let h = mix64(seed ^ salt);
            ((h >> 40) as f64) * (1.0 / 16_777_216.0)
        };
        let horiz_len = (dir[0] * dir[0] + dir[2] * dir[2]).sqrt();
        let (fwd, right, grazing) = if horiz_len > 1e-4 {
            let f = [dir[0] / horiz_len, dir[2] / horiz_len];
            let r = [-f[1], f[0]];
            let g = (1.0 - dir[1].abs().clamp(0.0, 1.0)).clamp(0.0, 1.0);
            (f, r, g)
        } else {
            // Even vertical impacts (grenades, mortars, steep dives) get a seeded orientation
            // and mild asymmetry so adjacent craters never stamp identical circles.
            let phi = s_unit(0xA11C_E001) * std::f64::consts::TAU;
            let f = [phi.cos(), phi.sin()];
            let r = [-f[1], f[0]];
            (f, r, 0.0)
        };

        let rad_jitter = 0.90 + s_unit(0xA11C_E002) * 0.22;
        let aspect_jitter = 0.88 + s_unit(0xA11C_E003) * 0.24;
        let shift = 0.28 * r_exc * grazing;
        Self {
            shifted_cx: center[0] + fwd[0] * shift,
            cy: center[1],
            shifted_cz: center[2] + fwd[1] * shift,
            fwd,
            right,
            scale_long: (1.0 + 0.24 * grazing) * rad_jitter * aspect_jitter,
            scale_lat: (1.0 - 0.14 * grazing) * rad_jitter / aspect_jitter.sqrt(),
            scale_y: 0.92,
            shift,
            lobe_amp2: 0.06 + s_unit(0xA11C_E004) * 0.09,
            lobe_phase2: s_unit(0xA11C_E005) * std::f64::consts::TAU,
            lobe_amp3: 0.05 + s_unit(0xA11C_E006) * 0.08,
            lobe_phase3: s_unit(0xA11C_E007) * std::f64::consts::TAU,
        }
    }

    fn eff_distances(&self, pos: [i32; 3]) -> (f64, f64) {
        let rx = (pos[0] as f64 + 0.5) - self.shifted_cx;
        let ry = (pos[1] as f64 + 0.5) - self.cy;
        let rz = (pos[2] as f64 + 0.5) - self.shifted_cz;
        let along = rx * self.fwd[0] + rz * self.fwd[1];
        let across = rx * self.right[0] + rz * self.right[1];
        let u = along / self.scale_long;
        let v = across / self.scale_lat;
        let raw_horiz = (u * u + v * v).sqrt();
        // Low-frequency angular lobes break up circular symmetry into natural irregular rims.
        let theta = v.atan2(u);
        let lobe = (1.0
            + self.lobe_amp2 * (2.0 * theta + self.lobe_phase2).cos()
            + self.lobe_amp3 * (3.0 * theta + self.lobe_phase3).cos())
        .clamp(0.78, 1.24);
        let eff_horiz = raw_horiz / lobe;
        let vy = ry / self.scale_y;
        let eff_dist = (eff_horiz * eff_horiz + vy * vy).sqrt();
        (eff_horiz, eff_dist)
    }
}

fn probe_grounded_surface_y(
    world: &impl DestructWorldQuery,
    x: i32,
    z: i32,
    start_y: i32,
    r_ceil: i32,
    max_crater_depth: i32,
) -> Option<i32> {
    let surf_y = if world.strength([x, start_y, z]) != BlockStrengthClass::Air {
        start_y
    } else {
        let min_scan = start_y.saturating_sub(r_ceil.saturating_add(1));
        let mut y = start_y;
        let mut found = None;
        while y > min_scan {
            y = y.saturating_sub(1);
            if world.strength([x, y, z]) != BlockStrengthClass::Air {
                found = Some(y);
                break;
            }
        }
        found?
    };

    // Floating roofs/bridges have an air gap beneath them; hitting Indestructible bedrock confirms solid ground.
    let check_bottom = surf_y.saturating_sub(max_crater_depth);
    let mut y = surf_y;
    while y > check_bottom {
        y = y.saturating_sub(1);
        match world.strength([x, y, z]) {
            BlockStrengthClass::Indestructible => return Some(surf_y),
            BlockStrengthClass::Air => return None,
            _ => {}
        }
    }
    Some(surf_y)
}

fn ray_occlusion_cost(
    world: &impl DestructWorldQuery,
    center: [f64; 3],
    target: [i32; 3],
    dist: f64,
    surviving_blocked: &HashSet<[i32; 3]>,
) -> f32 {
    if dist <= 1e-6 {
        return 0.0;
    }
    let inv = 1.0 / dist;
    let dx = (target[0] as f64 + 0.5 - center[0]) * inv;
    let dy = (target[1] as f64 + 0.5 - center[1]) * inv;
    let dz = (target[2] as f64 + 0.5 - center[2]) * inv;

    let mut cost = 0.0_f32;
    let mut last_voxel: Option<[i32; 3]> = None;
    let mut t = RAY_STEP;
    while t < dist - 0.25 {
        let voxel = [
            (center[0] + dx * t).floor() as i32,
            (center[1] + dy * t).floor() as i32,
            (center[2] + dz * t).floor() as i32,
        ];
        if voxel != target && last_voxel != Some(voxel) {
            last_voxel = Some(voxel);
            if surviving_blocked.contains(&voxel) {
                return f32::INFINITY;
            }
            let res = blast_resistance(world.strength(voxel));
            if !res.is_finite() {
                return f32::INFINITY;
            }
            cost += res;
        }
        t += RAY_STEP;
    }
    cost
}

fn dist_sq_to_voxel(center: [f64; 3], pos: [i32; 3]) -> f64 {
    let dx = pos[0] as f64 + 0.5 - center[0];
    let dy = pos[1] as f64 + 0.5 - center[1];
    let dz = pos[2] as f64 + 0.5 - center[2];
    dx * dx + dy * dy + dz * dz
}

fn insert_decal(
    decals: &mut BTreeMap<([i32; 3], u8), DecalKind>,
    pos: [i32; 3],
    face: u8,
    kind: DecalKind,
) {
    decals
        .entry((pos, face))
        .and_modify(|existing| {
            if kind == DecalKind::BlastScorch {
                *existing = DecalKind::BlastScorch;
            }
        })
        .or_insert(kind);
}

/// Resolves a default vertical HE crater honoring each column's `original_surface_y - max_crater_depth`.
pub fn resolve_he_explosion(
    world: &impl DestructWorldQuery,
    journal: &mut SectorRestoreJournal,
    center: [f64; 3],
    blast_power: f32,
    max_crater_depth: i32,
) -> DestructionResult {
    resolve_he_explosion_with_options(
        world,
        journal,
        center,
        blast_power,
        max_crater_depth,
        ExplosionOptions::default(),
    )
}

/// Resolves an anisotropic noisy HE crater with bedrock floor cushioning, surface material
/// conversion (anchored to actual excavated radius `R_crater`), and sparse non-tiling decals.
pub fn resolve_he_explosion_with_options(
    world: &impl DestructWorldQuery,
    journal: &mut SectorRestoreJournal,
    center: [f64; 3],
    blast_power: f32,
    max_crater_depth: i32,
    options: ExplosionOptions,
) -> DestructionResult {
    if !center.iter().all(|c| c.is_finite())
        || !blast_power.is_finite()
        || blast_power <= 0.0
        || max_crater_depth < 0
    {
        return DestructionResult::default();
    }

    let power = blast_power.min(MAX_BLAST_POWER);
    let radius = f64::from(power);
    let r_exc = f64::from(((power - 0.90) / 1.30).max(1.0));
    let basis = AnisotropicBasis::new(center, r_exc, options.in_dir, options.seed);
    let r_ceil = radius.ceil() as i32;
    let r_scan = (basis.shift + radius * basis.scale_long.max(basis.scale_lat) * 1.25).ceil() as i32;

    let cx = center[0].floor() as i32;
    let cy = center[1].floor() as i32;
    let cz = center[2].floor() as i32;

    let mut candidates: Vec<(f64, [i32; 3])> = Vec::new();
    for x in cx.saturating_sub(r_scan)..=cx.saturating_add(r_scan) {
        for z in cz.saturating_sub(r_scan)..=cz.saturating_add(r_scan) {
            for y in cy.saturating_sub(r_ceil)..=cy.saturating_add(r_ceil) {
                let pos = [x, y, z];
                let (_, eff_dist) = basis.eff_distances(pos);
                if eff_dist <= radius {
                    candidates.push((eff_dist, pos));
                }
            }
        }
    }

    candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut broken_blocks = Vec::new();
    let mut broken_set = HashSet::new();
    let mut surviving_blocked = HashSet::new();
    let mut ungrounded_cols: HashSet<(i32, i32)> = HashSet::new();

    for (eff_dist, pos) in candidates {
        let strength = world.strength(pos);
        if strength == BlockStrengthClass::Air {
            continue;
        }
        if strength == BlockStrengthClass::Indestructible {
            surviving_blocked.insert(pos);
            continue;
        }

        let col = (pos[0], pos[2]);
        let orig_surface_y = if let Some(&y) = journal.original_surface_y.get(&col) {
            Some(y)
        } else if ungrounded_cols.contains(&col) {
            None
        } else if let Some(surf_y) =
            probe_grounded_surface_y(world, pos[0], pos[2], cy, r_ceil, max_crater_depth)
        {
            Some(journal.seed_surface_y(pos[0], pos[2], surf_y))
        } else {
            ungrounded_cols.insert(col);
            None
        };

        if let Some(orig_y) = orig_surface_y {
            let (eff_h, _) = basis.eff_distances(pos);
            // Radially tapered + column-jittered floor depth eliminates uniform flat-bottom bowls.
            let col_depth = if max_crater_depth <= 1 {
                max_crater_depth
            } else {
                let frac = (eff_h / r_exc.max(1.0)).clamp(0.0, 1.0);
                let col_jit = (hash_unit_f32([pos[0], 0, pos[2]], 0x3333_4444, options.seed) - 0.5) * 0.9;
                let tapered = (max_crater_depth as f64) * (1.0 - 0.48 * frac * frac) + f64::from(col_jit);
                (tapered.round() as i32).clamp(1, max_crater_depth)
            };
            let min_breakable_exclusive = orig_y.saturating_sub(col_depth);
            if pos[1] <= min_breakable_exclusive {
                surviving_blocked.insert(pos);
                continue;
            }
        }

        // Preserve a 1-block scorched soil cushion over bedrock whenever soil exists or previously existed
        // above `pos`, while still allowing a 1-block-thin soil layer directly over bedrock to excavate.
        let above = [pos[0], pos[1].saturating_add(1), pos[2]];
        let below = [pos[0], pos[1].saturating_sub(1), pos[2]];
        let cushion_over_bedrock = world.strength(below) == BlockStrengthClass::Indestructible
            && (world.strength(above) != BlockStrengthClass::Air
                || broken_set.contains(&above)
                || orig_surface_y.is_some_and(|sy| sy > pos[1])
                || journal.original_block_state(above).is_some());
        if cushion_over_bedrock {
            surviving_blocked.insert(pos);
            continue;
        }

        let euclid_dist = dist_sq_to_voxel(center, pos).sqrt();
        let occlusion = ray_occlusion_cost(world, center, pos, euclid_dist, &surviving_blocked);
        let rim_noise = if eff_dist >= 0.55 * r_exc {
            (hash_unit_f32(pos, 0x1111_2222, options.seed) * 2.0 - 1.0) * 0.22 * power
        } else {
            0.0
        };
        let remaining =
            power - (eff_dist as f32) * FALLOFF_PER_BLOCK - occlusion - blast_resistance(strength)
                + rim_noise;

        if remaining > 0.0 {
            journal.record_block(pos, world.raw_state_id(pos));
            broken_set.insert(pos);
            broken_blocks.push(pos);
        } else {
            surviving_blocked.insert(pos);
        }
    }

    let mut r_crater = 0.0_f64;
    for &pos in &broken_blocks {
        let (eff_h, _) = basis.eff_distances(pos);
        if eff_h > r_crater {
            r_crater = eff_h;
        }
    }

    let post_r_xz = r_scan
        .max((basis.shift + (r_crater + 2.0) * basis.scale_long).ceil() as i32)
        .max((radius + 1.0).ceil() as i32);
    let post_r_y = (radius + 1.0).ceil() as i32;
    let decal_radius_sq = (radius + 1.0) * (radius + 1.0);
    let wall_crack_radius = radius * 0.85;
    let shrapnel_min_dist = (0.65 * r_crater).max(1.5).min(0.65 * radius);

    let mut replaced_blocks = Vec::new();
    let mut decal_map: BTreeMap<([i32; 3], u8), DecalKind> = BTreeMap::new();
    let mut fallback_scorch: Option<(f64, [i32; 3], u8)> = None;

    for x in cx.saturating_sub(post_r_xz)..=cx.saturating_add(post_r_xz) {
        for y in cy.saturating_sub(post_r_y)..=cy.saturating_add(post_r_y) {
            for z in cz.saturating_sub(post_r_xz)..=cz.saturating_add(post_r_xz) {
                let pos = [x, y, z];
                if broken_set.contains(&pos) {
                    continue;
                }
                let strength = world.strength(pos);
                if strength == BlockStrengthClass::Air {
                    continue;
                }

                let d_sq = dist_sq_to_voxel(center, pos);
                let (eff_horiz, _) = basis.eff_distances(pos);
                let within_soil_band = r_crater > 0.0 && eff_horiz <= r_crater + 1.6 && y <= cy;
                if d_sq > decal_radius_sq && !within_soil_band {
                    continue;
                }

                let to_center = [
                    center[0] - (x as f64 + 0.5),
                    center[1] - (y as f64 + 0.5),
                    center[2] - (z as f64 + 0.5),
                ];

                let mut any_exposed = false;
                let mut borders_broken = false;
                let mut up_exposed = false;
                let mut above_broken = false;
                let mut has_blast_facing_vertical = false;
                let mut exposed_faces = [(false, false, false); 6]; // (exposed, borders_broken, faces_blast)

                for &(face, offset) in &FACE_OFFSETS {
                    let adj = [
                        x.saturating_add(offset[0]),
                        y.saturating_add(offset[1]),
                        z.saturating_add(offset[2]),
                    ];
                    let adj_broken = broken_set.contains(&adj);
                    let adj_air = world.strength(adj) == BlockStrengthClass::Air;
                    if !(adj_broken || adj_air) {
                        continue;
                    }
                    let dot = to_center[0] * f64::from(offset[0])
                        + to_center[1] * f64::from(offset[1])
                        + to_center[2] * f64::from(offset[2]);
                    let faces_blast = dot > 0.0;
                    exposed_faces[usize::from(face)] = (true, adj_broken, faces_blast);
                    any_exposed = true;
                    if adj_broken {
                        borders_broken = true;
                    }
                    if face == 1 {
                        up_exposed = true;
                        if adj_broken {
                            above_broken = true;
                        }
                    } else if face >= 2 && (adj_broken || faces_blast) {
                        has_blast_facing_vertical = true;
                    }
                }

                if !any_exposed {
                    continue;
                }

                let dist = d_sq.sqrt();
                let mut clear_ray_cached: Option<bool> = None;
                let mut has_clear_ray = || -> bool {
                    if let Some(v) = clear_ray_cached {
                        return v;
                    }
                    let v = ray_occlusion_cost(world, center, pos, dist, &surviving_blocked)
                        .is_finite();
                    clear_ray_cached = Some(v);
                    v
                };

                // 1) Classify natural crater soil/masonry replacement (never Indestructible).
                if strength != BlockStrengthClass::Indestructible {
                    let masonry_wall_candidate = matches!(
                        strength,
                        BlockStrengthClass::BrickWall | BlockStrengthClass::ReinforcedConcrete
                    ) && has_blast_facing_vertical
                        && dist <= wall_crack_radius
                        && (y > cy || !within_soil_band || (!borders_broken && !up_exposed));

                    let material = if masonry_wall_candidate && has_clear_ray() {
                        Some(CraterSurfaceMaterial::CrackedMasonry)
                    } else if within_soil_band && (borders_broken || has_clear_ray()) {
                        if (y <= cy.saturating_sub(1) && above_broken)
                            || (borders_broken && eff_horiz <= 0.72 * r_crater)
                        {
                            Some(CraterSurfaceMaterial::ScorchedCore)
                        } else if borders_broken || (up_exposed && eff_horiz <= r_crater + 0.5) {
                            Some(CraterSurfaceMaterial::ChurnedSoil)
                        } else if up_exposed && eff_horiz <= r_crater + 1.6 {
                            let t = ((eff_horiz - (r_crater + 0.5)) / 1.1).clamp(0.0, 1.0) as f32;
                            let prob = 0.75 - 0.60 * t;
                            if hash_unit_f32(pos, 0x2222_3333, options.seed) < prob {
                                Some(CraterSurfaceMaterial::ScorchedRim)
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    };

                    if let Some(material) = material {
                        // Caller records original block state into `journal` only when a replacement is actually applied.
                        replaced_blocks.push(BlockReplacement { pos, material });
                    }
                }

                // 2) Sparse non-tiling exposed-face decals.
                if d_sq > decal_radius_sq {
                    continue;
                }
                let is_hard_block = matches!(
                    strength,
                    BlockStrengthClass::ReinforcedConcrete | BlockStrengthClass::Indestructible
                );
                for (face_idx, &(exposed, face_borders_broken, faces_blast)) in
                    exposed_faces.iter().enumerate()
                {
                    if !exposed || !(face_borders_broken || faces_blast) {
                        continue;
                    }
                    let face = face_idx as u8;
                    if face_borders_broken {
                        let replace = fallback_scorch.is_none_or(|(best_d, _, _)| d_sq < best_d);
                        if replace {
                            fallback_scorch = Some((d_sq, pos, face));
                        }
                    }

                    let is_wall_or_hard = face >= 2 || y > cy || is_hard_block;
                    let salt = 0x4444_0000_u64 ^ u64::from(face);
                    let roll = hash_unit_f32(pos, salt, options.seed);

                    if !is_wall_or_hard {
                        // Soft crater floor / ground: sparse ~35% BlastScorch inside core, no outer ShrapnelChips.
                        let in_soft_core = if r_crater > 0.0 {
                            face_borders_broken || (eff_horiz <= 0.78 * r_crater && has_clear_ray())
                        } else {
                            dist <= 0.65 * radius && has_clear_ray()
                        };
                        if in_soft_core && roll < 0.35 {
                            insert_decal(&mut decal_map, pos, face, DecalKind::BlastScorch);
                        }
                    } else {
                        let in_wall_scorch = dist <= 0.75 * radius
                            && (face_borders_broken || (faces_blast && has_clear_ray()));
                        if in_wall_scorch && roll < 0.65 {
                            insert_decal(&mut decal_map, pos, face, DecalKind::BlastScorch);
                        } else if dist >= shrapnel_min_dist
                            && (face_borders_broken || (faces_blast && has_clear_ray()))
                        {
                            let chip_roll =
                                hash_unit_f32(pos, 0x6666_0000_u64 ^ u64::from(face), options.seed);
                            if chip_roll < 0.40 {
                                insert_decal(&mut decal_map, pos, face, DecalKind::ShrapnelChips);
                            }
                        }
                    }
                }
            }
        }
    }

    // Guarantee at least one scorch decal on tiny 1-block craters where sparse hash missed every face.
    if !broken_blocks.is_empty()
        && !decal_map.values().any(|&k| k == DecalKind::BlastScorch)
        && let Some((_, pos, face)) = fallback_scorch
    {
        insert_decal(&mut decal_map, pos, face, DecalKind::BlastScorch);
    }

    let decals = decal_map
        .into_iter()
        .map(|((pos, face), kind)| BlockDecal { pos, face, kind })
        .collect();

    DestructionResult {
        broken_blocks,
        replaced_blocks,
        decals,
        speed_loss_mps: 0.0,
    }
}
