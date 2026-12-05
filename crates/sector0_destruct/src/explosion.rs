use std::collections::{BTreeMap, HashSet};

use crate::{
    BlockDecal, BlockStrengthClass, DecalKind, DestructWorldQuery, DestructionResult,
    SectorRestoreJournal,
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

    // Floating roofs/bridges have an air gap beneath them; skip pinning so terrain below can still crater.
    let check_bottom = surf_y.saturating_sub(max_crater_depth);
    let mut y = check_bottom;
    while y < surf_y {
        if world.strength([x, y, z]) == BlockStrengthClass::Air {
            return None;
        }
        y = y.saturating_add(1);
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

fn classify_decal(dist_sq: f64, scorch_radius_sq: f64) -> DecalKind {
    if dist_sq <= scorch_radius_sq {
        DecalKind::BlastScorch
    } else {
        DecalKind::ShrapnelChips
    }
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

/// Resolves a spherical/raycast HE crater honoring each column's `original_surface_y - max_crater_depth`.
pub fn resolve_he_explosion(
    world: &impl DestructWorldQuery,
    journal: &mut SectorRestoreJournal,
    center: [f64; 3],
    blast_power: f32,
    max_crater_depth: i32,
) -> DestructionResult {
    if !center.iter().all(|c| c.is_finite())
        || !blast_power.is_finite()
        || blast_power <= 0.0
        || max_crater_depth < 0
    {
        return DestructionResult::default();
    }

    let power = blast_power.min(MAX_BLAST_POWER);
    let radius = power as f64;
    let radius_sq = radius * radius;
    let r_ceil = radius.ceil() as i32;

    let cx = center[0].floor() as i32;
    let cy = center[1].floor() as i32;
    let cz = center[2].floor() as i32;

    let mut candidates: Vec<(f64, [i32; 3])> = Vec::new();
    for x in cx.saturating_sub(r_ceil)..=cx.saturating_add(r_ceil) {
        for z in cz.saturating_sub(r_ceil)..=cz.saturating_add(r_ceil) {
            for y in cy.saturating_sub(r_ceil)..=cy.saturating_add(r_ceil) {
                let pos = [x, y, z];
                let d_sq = dist_sq_to_voxel(center, pos);
                if d_sq <= radius_sq {
                    candidates.push((d_sq, pos));
                }
            }
        }
    }

    candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut broken_blocks = Vec::new();
    let mut broken_set = HashSet::new();
    let mut surviving_blocked = HashSet::new();
    let mut ungrounded_cols: HashSet<(i32, i32)> = HashSet::new();

    for (d_sq, pos) in candidates {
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
            let min_breakable_exclusive = orig_y.saturating_sub(max_crater_depth);
            if pos[1] <= min_breakable_exclusive {
                surviving_blocked.insert(pos);
                continue;
            }
        }

        let dist = d_sq.sqrt();
        let occlusion = ray_occlusion_cost(world, center, pos, dist, &surviving_blocked);
        let remaining =
            power - (dist as f32) * FALLOFF_PER_BLOCK - occlusion - blast_resistance(strength);

        if remaining > 0.0 {
            journal.record_block(pos, world.raw_state_id(pos));
            broken_set.insert(pos);
            broken_blocks.push(pos);
        } else {
            surviving_blocked.insert(pos);
        }
    }

    let scorch_radius_sq = (radius * 0.65) * (radius * 0.65);
    let decal_radius_sq = (radius + 1.0) * (radius + 1.0);
    let mut decal_map: BTreeMap<([i32; 3], u8), DecalKind> = BTreeMap::new();

    // 1) Surviving blocks bordering any newly broken crater block get exposed-face decals.
    for &b_pos in &broken_blocks {
        for &(face, offset) in &FACE_OFFSETS {
            let neighbor = [
                b_pos[0].saturating_add(offset[0]),
                b_pos[1].saturating_add(offset[1]),
                b_pos[2].saturating_add(offset[2]),
            ];
            if broken_set.contains(&neighbor) || world.strength(neighbor) == BlockStrengthClass::Air
            {
                continue;
            }
            let exposed_face = face ^ 1;
            let kind = classify_decal(dist_sq_to_voxel(center, neighbor), scorch_radius_sq);
            insert_decal(&mut decal_map, neighbor, exposed_face, kind);
        }
    }

    // 2) Surviving exposed blocks within blast radius facing the blast also receive scorch/shrapnel.
    let decal_r = (radius + 1.0).ceil() as i32;
    for x in cx.saturating_sub(decal_r)..=cx.saturating_add(decal_r) {
        for y in cy.saturating_sub(decal_r)..=cy.saturating_add(decal_r) {
            for z in cz.saturating_sub(decal_r)..=cz.saturating_add(decal_r) {
                let pos = [x, y, z];
                if broken_set.contains(&pos) || world.strength(pos) == BlockStrengthClass::Air {
                    continue;
                }
                let d_sq = dist_sq_to_voxel(center, pos);
                if d_sq > decal_radius_sq {
                    continue;
                }
                let to_center = [
                    center[0] - (x as f64 + 0.5),
                    center[1] - (y as f64 + 0.5),
                    center[2] - (z as f64 + 0.5),
                ];
                for &(face, offset) in &FACE_OFFSETS {
                    let dot = to_center[0] * offset[0] as f64
                        + to_center[1] * offset[1] as f64
                        + to_center[2] * offset[2] as f64;
                    if dot <= 0.0 {
                        continue;
                    }
                    let adj = [
                        x.saturating_add(offset[0]),
                        y.saturating_add(offset[1]),
                        z.saturating_add(offset[2]),
                    ];
                    if broken_set.contains(&adj) || world.strength(adj) == BlockStrengthClass::Air {
                        let kind = classify_decal(d_sq, scorch_radius_sq);
                        insert_decal(&mut decal_map, pos, face, kind);
                    }
                }
            }
        }
    }

    let decals = decal_map
        .into_iter()
        .map(|((pos, face), kind)| BlockDecal { pos, face, kind })
        .collect();

    DestructionResult {
        broken_blocks,
        decals,
        speed_loss_mps: 0.0,
    }
}
