use std::collections::HashMap;

use sector0_destruct::{
    BlockDecal, BlockStrengthClass, DecalKind, DestructWorldQuery, SectorRestoreJournal,
    resolve_he_explosion, resolve_ramming,
};

struct TestWorld {
    blocks: HashMap<[i32; 3], (BlockStrengthClass, u32)>,
}

impl TestWorld {
    fn new() -> Self {
        Self {
            blocks: HashMap::new(),
        }
    }

    fn set(&mut self, pos: [i32; 3], strength: BlockStrengthClass, state_id: u32) {
        if strength == BlockStrengthClass::Air {
            self.blocks.remove(&pos);
        } else {
            self.blocks.insert(pos, (strength, state_id));
        }
    }

    fn apply_broken(&mut self, broken: &[[i32; 3]]) {
        for &pos in broken {
            self.blocks.remove(&pos);
        }
    }

    fn apply_restore(
        &mut self,
        batch: Vec<([i32; 3], u32)>,
        strength_for_state: fn(u32) -> BlockStrengthClass,
    ) {
        for (pos, state_id) in batch {
            let strength = strength_for_state(state_id);
            self.set(pos, strength, state_id);
        }
    }
}

impl DestructWorldQuery for TestWorld {
    fn strength(&self, pos: [i32; 3]) -> BlockStrengthClass {
        self.blocks
            .get(&pos)
            .map(|(s, _)| *s)
            .unwrap_or(BlockStrengthClass::Air)
    }

    fn raw_state_id(&self, pos: [i32; 3]) -> u32 {
        self.blocks.get(&pos).map(|(_, id)| *id).unwrap_or(0)
    }
}

fn face_offset(face: u8) -> [i32; 3] {
    match face {
        0 => [0, -1, 0], // Down
        1 => [0, 1, 0],  // Up
        2 => [0, 0, -1], // North
        3 => [0, 0, 1],  // South
        4 => [-1, 0, 0], // West
        5 => [1, 0, 0],  // East
        _ => panic!("invalid face code: {face}"),
    }
}

fn flat_terrain_world() -> TestWorld {
    let mut world = TestWorld::new();
    for x in -10..=10 {
        for z in -10..=10 {
            for y in 58..=64 {
                let (strength, state_id) = if y == 64 {
                    (BlockStrengthClass::Fragile, 2) // turf/grass
                } else if y == 63 {
                    (BlockStrengthClass::WoodFence, 3) // dirt
                } else {
                    (BlockStrengthClass::BrickWall, 4) // stone
                };
                world.set([x, y, z], strength, state_id);
            }
        }
    }
    world
}

fn state_to_strength(state_id: u32) -> BlockStrengthClass {
    match state_id {
        0 => BlockStrengthClass::Air,
        2 => BlockStrengthClass::Fragile,
        3 => BlockStrengthClass::WoodFence,
        4 => BlockStrengthClass::BrickWall,
        5 => BlockStrengthClass::ReinforcedConcrete,
        99 => BlockStrengthClass::Indestructible,
        _ => BlockStrengthClass::BrickWall,
    }
}

#[test]
fn slow_tank_crushes_wood_fence_effortlessly() {
    let mut world = TestWorld::new();
    let fence_a = [0, 65, -1];
    let fence_b = [1, 65, -1];
    world.set(fence_a, BlockStrengthClass::WoodFence, 101);
    world.set(fence_b, BlockStrengthClass::WoodFence, 102);

    let mut journal = SectorRestoreJournal::new();
    let result = resolve_ramming(&world, &mut journal, 66.0, 2.0, &[fence_a, fence_b]);

    assert_eq!(result.broken_blocks, vec![fence_a, fence_b]);
    assert!(result.speed_loss_mps > 0.0 && result.speed_loss_mps < 0.6);
    assert_eq!(journal.original_block_state(fence_a), Some(101));
    assert_eq!(journal.original_block_state(fence_b), Some(102));
}

#[test]
fn fast_tank_breaks_brick_wall_with_speed_loss() {
    let mut world = TestWorld::new();
    let wall_a = [0, 65, -2];
    let wall_b = [0, 66, -2];
    world.set(wall_a, BlockStrengthClass::BrickWall, 45);
    world.set(wall_b, BlockStrengthClass::BrickWall, 45);

    let mut journal = SectorRestoreJournal::new();
    let result = resolve_ramming(&world, &mut journal, 66.0, 10.0, &[wall_a, wall_b]);

    assert_eq!(result.broken_blocks, vec![wall_a, wall_b]);
    assert!(result.speed_loss_mps > 0.1 && result.speed_loss_mps < 10.0);
    assert_eq!(journal.original_block_state(wall_a), Some(45));
    assert_eq!(journal.original_block_state(wall_b), Some(45));
}

#[test]
fn slow_tank_is_stopped_by_brick_wall_without_breaking() {
    let mut world = TestWorld::new();
    let wall = [0, 65, -2];
    world.set(wall, BlockStrengthClass::BrickWall, 45);

    let mut journal = SectorRestoreJournal::new();
    let result = resolve_ramming(&world, &mut journal, 66.0, 2.0, &[wall]);

    assert!(result.broken_blocks.is_empty());
    assert!((result.speed_loss_mps - 2.0).abs() < 1e-4);
    assert_eq!(journal.original_block_state(wall), None);
    assert_eq!(world.strength(wall), BlockStrengthClass::BrickWall);
}

#[test]
fn ramming_skips_air_dedups_positions_and_stops_on_indestructible() {
    let mut world = TestWorld::new();
    let fence = [0, 65, 0];
    let bedrock = [0, 65, -1];
    let behind = [0, 65, -2];
    world.set(fence, BlockStrengthClass::WoodFence, 11);
    world.set(bedrock, BlockStrengthClass::Indestructible, 99);
    world.set(behind, BlockStrengthClass::Fragile, 20);

    let mut journal = SectorRestoreJournal::new();
    let result = resolve_ramming(
        &world,
        &mut journal,
        66.0,
        12.0,
        &[[0, 65, 1], fence, fence, bedrock, behind],
    );

    assert_eq!(result.broken_blocks, vec![fence]);
    assert!((result.speed_loss_mps - 12.0).abs() < 1e-4);
    assert_eq!(journal.original_block_state(bedrock), None);
    assert_eq!(journal.original_block_state(behind), None);
}

#[test]
fn repeated_he_blasts_respect_original_surface_depth_cap() {
    let mut world = flat_terrain_world();
    let original_snapshot = world.blocks.clone();
    let mut journal = SectorRestoreJournal::new();

    let mut total_broken = 0usize;
    for blast_idx in 0..5 {
        let res = resolve_he_explosion(&world, &mut journal, [0.0, 64.0, 0.0], 5.5, 3);
        if blast_idx == 0 {
            assert!(
                !res.broken_blocks.is_empty(),
                "first HE blast must excavate crater"
            );
            assert!(
                res.broken_blocks.contains(&[0, 64, 0]),
                "surface block at ground zero must break"
            );
            assert!(
                res.broken_blocks.contains(&[0, 62, 0]),
                "3-block crater must reach y=62 under y=64 surface"
            );
        }
        for &pos in &res.broken_blocks {
            assert!(
                pos[1] >= 61,
                "blast {blast_idx} broke block below y=61: {pos:?}"
            );
        }
        total_broken += res.broken_blocks.len();
        world.apply_broken(&res.broken_blocks);
    }

    assert!(total_broken > 0);
    assert_eq!(journal.original_surface_y.get(&(0, 0)), Some(&64));
    assert_eq!(journal.original_block_state([0, 64, 0]), Some(2));
    assert_eq!(journal.original_block_state([0, 63, 0]), Some(3));
    assert_eq!(journal.original_block_state([0, 62, 0]), Some(4));
    assert_eq!(journal.original_block_state([0, 61, 0]), None);

    // Every intact block at y <= 61 must still be untouched.
    for x in -10..=10 {
        for z in -10..=10 {
            for y in 58..=61 {
                assert_ne!(
                    world.strength([x, y, z]),
                    BlockStrengthClass::Air,
                    "block at [{x}, {y}, {z}] should remain intact"
                );
            }
        }
    }

    let restored = journal.drain_restore_batch(usize::MAX);
    assert_eq!(restored.len(), total_broken);
    assert!(journal.is_empty());
    assert!(journal.original_surface_y.is_empty());

    world.apply_restore(restored, state_to_strength);
    assert_eq!(world.blocks, original_snapshot);
}

#[test]
fn surviving_crater_border_blocks_receive_exposed_face_decals() {
    let mut world = flat_terrain_world();
    let mut journal = SectorRestoreJournal::new();

    let res = resolve_he_explosion(&world, &mut journal, [0.5, 64.5, 0.5], 5.5, 3);
    world.apply_broken(&res.broken_blocks);

    assert!(!res.decals.is_empty());
    let has_scorch = res.decals.iter().any(|d| d.kind == DecalKind::BlastScorch);
    let has_shrapnel = res
        .decals
        .iter()
        .any(|d| d.kind == DecalKind::ShrapnelChips);
    assert!(has_scorch, "expected BlastScorch decals near crater core");
    assert!(
        has_shrapnel,
        "expected ShrapnelChips decals on outer crater"
    );

    let mut seen = std::collections::HashSet::new();
    for BlockDecal { pos, face, .. } in &res.decals {
        assert!(*face <= 5, "invalid face code {face}");
        assert!(
            seen.insert((*pos, *face)),
            "duplicate decal on {pos:?} face {face}"
        );
        assert_ne!(
            world.strength(*pos),
            BlockStrengthClass::Air,
            "decal target {pos:?} must be a surviving solid block"
        );
        let offset = face_offset(*face);
        let adjacent = [pos[0] + offset[0], pos[1] + offset[1], pos[2] + offset[2]];
        assert_eq!(
            world.strength(adjacent),
            BlockStrengthClass::Air,
            "decal face {face} on {pos:?} must border exposed air at {adjacent:?}"
        );
    }

    // Crater floor block directly beneath center must have an Up (1) decal.
    assert!(
        res.decals
            .iter()
            .any(|d| d.pos == [0, 61, 0] && d.face == 1),
        "expected crater floor [0, 61, 0] Up face decal"
    );
}

#[test]
fn drain_restore_batch_respects_limit_and_preserves_order() {
    let mut world = TestWorld::new();
    let blocks = [[0, 65, 0], [1, 65, 0], [2, 65, 0], [3, 65, 0], [4, 65, 0]];
    for (idx, pos) in blocks.iter().enumerate() {
        world.set(*pos, BlockStrengthClass::WoodFence, 100 + idx as u32);
    }

    let mut journal = SectorRestoreJournal::new();
    let res = resolve_ramming(&world, &mut journal, 66.0, 8.0, &blocks);
    assert_eq!(res.broken_blocks.len(), 5);
    assert_eq!(journal.pending_restore_count(), 5);

    assert!(journal.drain_restore_batch(0).is_empty());
    assert_eq!(journal.pending_restore_count(), 5);

    let batch1 = journal.drain_restore_batch(2);
    assert_eq!(batch1.len(), 2);
    assert_eq!(journal.pending_restore_count(), 3);

    let batch2 = journal.drain_restore_batch(2);
    assert_eq!(batch2.len(), 2);
    assert_eq!(journal.pending_restore_count(), 1);

    let batch3 = journal.drain_restore_batch(10);
    assert_eq!(batch3.len(), 1);
    assert!(journal.is_empty());

    let all: Vec<_> = batch1.into_iter().chain(batch2).chain(batch3).collect();
    assert_eq!(all.len(), 5);
}

#[test]
fn non_finite_and_invalid_inputs_are_safely_ignored() {
    let world = flat_terrain_world();
    let mut journal = SectorRestoreJournal::new();

    for (mass, speed) in [
        (f32::NAN, 10.0),
        (66.0, f32::NAN),
        (f32::INFINITY, 5.0),
        (66.0, f32::NEG_INFINITY),
        (0.0, 10.0),
        (-66.0, 10.0),
        (66.0, 0.0),
        (66.0, -5.0),
    ] {
        let r = resolve_ramming(&world, &mut journal, mass, speed, &[[0, 64, 0]]);
        assert!(r.broken_blocks.is_empty());
        assert_eq!(r.speed_loss_mps, 0.0);
    }

    for (center, power, depth) in [
        ([f64::NAN, 64.0, 0.0], 5.0, 3),
        ([0.0, f64::INFINITY, 0.0], 5.0, 3),
        ([0.0, 64.0, 0.0], f32::NAN, 3),
        ([0.0, 64.0, 0.0], f32::INFINITY, 3),
        ([0.0, 64.0, 0.0], 0.0, 3),
        ([0.0, 64.0, 0.0], -4.0, 3),
        ([0.0, 64.0, 0.0], 5.0, -1),
    ] {
        let r = resolve_he_explosion(&world, &mut journal, center, power, depth);
        assert!(r.broken_blocks.is_empty());
        assert!(r.decals.is_empty());
    }
    assert!(journal.is_empty());
}

#[test]
fn indestructible_wall_shields_blocks_behind_blast() {
    let mut world = TestWorld::new();
    // Blast at (0.5, 65.5, 0.5). Indestructible shield at x = 1, fragile glass behind at x = 2.
    for y in 64..=67 {
        for z in -2..=2 {
            world.set([1, y, z], BlockStrengthClass::Indestructible, 99);
            world.set([2, y, z], BlockStrengthClass::Fragile, 20);
        }
    }
    // Fragile glass on unshielded side at x = -1.
    world.set([-1, 65, 0], BlockStrengthClass::Fragile, 20);

    let mut journal = SectorRestoreJournal::new();
    let res = resolve_he_explosion(&world, &mut journal, [0.5, 65.5, 0.5], 4.0, 3);

    assert!(res.broken_blocks.contains(&[-1, 65, 0]));
    assert!(
        !res.broken_blocks.iter().any(|p| p[0] >= 1),
        "indestructible wall and shielded blocks behind it must not break: {:?}",
        res.broken_blocks
    );
}

#[test]
fn overhead_roof_does_not_poison_ground_surface_heightmap() {
    let mut world = flat_terrain_world();
    // Add an overhead roof at y = 74 above ground y = 64.
    for x in -4..=4 {
        for z in -4..=4 {
            world.set([x, 74, z], BlockStrengthClass::BrickWall, 45);
        }
    }

    let mut journal = SectorRestoreJournal::new();
    let res = resolve_he_explosion(&world, &mut journal, [0.5, 64.5, 0.5], 4.5, 3);

    assert_eq!(journal.original_surface_y.get(&(0, 0)), Some(&64));
    assert!(res.broken_blocks.contains(&[0, 64, 0]));
    assert!(res.broken_blocks.contains(&[0, 62, 0]));
    assert!(!res.broken_blocks.iter().any(|p| p[1] < 61));
}

#[test]
fn tall_brick_wall_base_hit_breaks_ground_wall_and_caps_terrain_depth() {
    let mut world = flat_terrain_world();
    // Tall brick wall standing on terrain at z = 0, x in -2..=2, y in 65..=70.
    for x in -2..=2 {
        for y in 65..=70 {
            world.set([x, y, 0], BlockStrengthClass::BrickWall, 45);
        }
    }

    let mut journal = SectorRestoreJournal::new();
    let res = resolve_he_explosion(&world, &mut journal, [0.5, 65.5, 0.5], 4.5, 3);

    assert!(
        res.broken_blocks.contains(&[0, 65, 0]),
        "ground-level wall block at y=65 must break: {:?}",
        res.broken_blocks
    );
    assert_eq!(journal.original_surface_y.get(&(0, 0)), Some(&65));
    // Subsequent blasts at same base cannot dig past original_surface_y - 3
    // (<= 62 for wall columns at z = 0; <= 61 for open terrain).
    world.apply_broken(&res.broken_blocks);
    let follow_up = resolve_he_explosion(&world, &mut journal, [0.5, 64.5, 0.5], 5.5, 3);
    assert!(
        !follow_up
            .broken_blocks
            .iter()
            .any(|p| p[1] <= 61 || (p[2] == 0 && (-2..=2).contains(&p[0]) && p[1] <= 62)),
        "terrain beneath wall must stay depth-capped: {:?}",
        follow_up.broken_blocks
    );
}

#[test]
fn floating_roof_hit_first_does_not_block_ground_cratering_below() {
    let mut world = flat_terrain_world();
    // Floating roof/bridge at y = 74, air at y = 65..=73, terrain at y <= 64.
    for x in -4..=4 {
        for z in -4..=4 {
            world.set([x, 74, z], BlockStrengthClass::BrickWall, 45);
        }
    }

    let mut journal = SectorRestoreJournal::new();
    let roof_blast = resolve_he_explosion(&world, &mut journal, [0.5, 74.5, 0.5], 4.0, 3);
    assert!(roof_blast.broken_blocks.contains(&[0, 74, 0]));
    assert!(
        !journal.original_surface_y.contains_key(&(0, 0)),
        "floating roof must not pin terrain surface heightmap"
    );
    world.apply_broken(&roof_blast.broken_blocks);

    let ground_blast = resolve_he_explosion(&world, &mut journal, [0.5, 64.5, 0.5], 4.5, 3);
    assert!(
        ground_blast.broken_blocks.contains(&[0, 64, 0]),
        "ground at y=64 must crater normally after roof blast: {:?}",
        ground_blast.broken_blocks
    );
    assert_eq!(journal.original_surface_y.get(&(0, 0)), Some(&64));
    assert!(!ground_blast.broken_blocks.iter().any(|p| p[1] <= 61));
}

#[test]
fn bounding_square_corner_columns_outside_blast_sphere_are_not_pinned() {
    let world = flat_terrain_world();
    let mut journal = SectorRestoreJournal::new();

    // radius = 4.0 => r_ceil = 4. Corner (4, 4) has horizontal dist^2 = 32 > 16.
    let _res = resolve_he_explosion(&world, &mut journal, [0.5, 64.5, 0.5], 4.0, 3);

    assert!(journal.original_surface_y.contains_key(&(0, 0)));
    for corner in [(4, 4), (4, -4), (-4, 4), (-4, -4), (4, 3), (-4, 3)] {
        assert!(
            !journal.original_surface_y.contains_key(&corner),
            "corner {corner:?} outside blast sphere must not be pinned"
        );
    }

    // Also verify seed_surface_y preserves first-touch semantics.
    journal.seed_surface_y(0, 0, 99);
    assert_eq!(journal.original_surface_y.get(&(0, 0)), Some(&64));
}
