use std::collections::HashMap;

use sector0_destruct::{
    BlockDecal, BlockStrengthClass, CraterSurfaceMaterial, DecalKind, DestructWorldQuery,
    ExplosionOptions, SectorRestoreJournal, resolve_he_explosion,
    resolve_he_explosion_with_options, resolve_ramming,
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

    // Crater floor block directly beneath center receives natural ScorchedCore surface conversion.
    assert!(
        res.replaced_blocks
            .iter()
            .any(|r| r.pos == [0, 61, 0] && r.material == CraterSurfaceMaterial::ScorchedCore),
        "expected crater floor [0, 61, 0] to receive ScorchedCore replacement"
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

#[test]
fn grazing_he_crater_elongates_along_incoming_dir_and_has_non_identical_rim_with_seed() {
    let world = flat_terrain_world();
    let mut journal_a = SectorRestoreJournal::new();
    let mut journal_b = SectorRestoreJournal::new();

    let res_a = resolve_he_explosion_with_options(
        &world,
        &mut journal_a,
        [0.5, 64.5, 0.5],
        6.5,
        3,
        ExplosionOptions {
            in_dir: [0.0, -0.15, -0.988],
            seed: 101,
        },
    );
    let res_b = resolve_he_explosion_with_options(
        &world,
        &mut journal_b,
        [0.5, 64.5, 0.5],
        6.5,
        3,
        ExplosionOptions {
            in_dir: [0.0, -0.15, -0.988],
            seed: 202,
        },
    );

    assert!(res_a.broken_blocks.contains(&[0, 64, 0]));
    assert!(res_b.broken_blocks.contains(&[0, 64, 0]));

    let min_x = res_a.broken_blocks.iter().map(|p| p[0]).min().unwrap();
    let max_x = res_a.broken_blocks.iter().map(|p| p[0]).max().unwrap();
    let min_z = res_a.broken_blocks.iter().map(|p| p[2]).min().unwrap();
    let max_z = res_a.broken_blocks.iter().map(|p| p[2]).max().unwrap();
    let span_x = max_x - min_x;
    let span_z = max_z - min_z;
    let avg_z: f64 = res_a.broken_blocks.iter().map(|p| p[2] as f64).sum::<f64>()
        / res_a.broken_blocks.len() as f64;

    assert!(
        span_z > span_x,
        "grazing -Z impact must elongate along Z (span_z={span_z}, span_x={span_x})"
    );
    assert!(
        avg_z < 0.0,
        "grazing -Z impact must shift crater center forward toward -Z (avg_z={avg_z})"
    );

    let set_a: std::collections::HashSet<_> = res_a.broken_blocks.iter().copied().collect();
    let set_b: std::collections::HashSet<_> = res_b.broken_blocks.iter().copied().collect();
    assert_ne!(
        set_a, set_b,
        "distinct seeds must produce non-identical outer crater rim silhouettes"
    );
}

#[test]
fn bedrock_cushion_preserves_scorched_floor_above_indestructible_and_still_breaks_1_block_floor() {
    // 1) Proving-ground 3-block floor (y=-61, -62, -63) above bedrock (y=-64):
    // y=-61 and -62 break, y=-63 survives as ScorchedCore cushion, y=-64 untouched.
    let mut world3 = TestWorld::new();
    for x in -12..=12 {
        for z in -12..=12 {
            world3.set([x, -61, z], BlockStrengthClass::BrickWall, 2); // grass_block
            world3.set([x, -62, z], BlockStrengthClass::BrickWall, 3); // dirt
            world3.set([x, -63, z], BlockStrengthClass::BrickWall, 3); // dirt cushion
            world3.set([x, -64, z], BlockStrengthClass::Indestructible, 99); // bedrock
        }
    }
    let mut journal3 = SectorRestoreJournal::new();
    let res3 = resolve_he_explosion_with_options(
        &world3,
        &mut journal3,
        [0.5, -60.5, 0.5],
        10.4,
        4,
        ExplosionOptions {
            in_dir: [0.0, -1.0, 0.0],
            seed: 7,
        },
    );

    assert!(res3.broken_blocks.contains(&[0, -61, 0]));
    assert!(res3.broken_blocks.contains(&[0, -62, 0]));
    assert!(
        !res3.broken_blocks.contains(&[0, -63, 0]),
        "bedrock cushion block [0,-63,0] above bedrock must survive excavation"
    );
    assert!(
        !res3.broken_blocks.iter().any(|p| p[1] <= -64),
        "bedrock must never break"
    );
    assert!(
        !res3.replaced_blocks.iter().any(|r| r.pos[1] <= -64),
        "bedrock must never be replaced"
    );
    assert!(
        res3.replaced_blocks
            .iter()
            .any(|r| r.pos == [0, -63, 0] && r.material == CraterSurfaceMaterial::ScorchedCore),
        "surviving bedrock cushion [0,-63,0] must become ScorchedCore"
    );

    // Follow-up crater-floor blasts (y=-62.0 and y=-62.5) must ALSO preserve the y=-63 cushion
    // across both already-exposed floor and intact adjacent 3-block rim columns.
    world3.apply_broken(&res3.broken_blocks);
    for (idx, cy) in [-62.0_f64, -62.5_f64].into_iter().enumerate() {
        let follow = resolve_he_explosion_with_options(
            &world3,
            &mut journal3,
            [1.5, cy, 0.5],
            10.4,
            4,
            ExplosionOptions {
                in_dir: [0.0, -1.0, 0.0],
                seed: 20 + idx as u64,
            },
        );
        assert!(
            !follow.broken_blocks.iter().any(|p| p[1] <= -63),
            "follow-up crater blast at cy={cy} broke y=-63 cushion or bedrock: {:?}",
            follow.broken_blocks
        );
        world3.apply_broken(&follow.broken_blocks);
    }

    // Grounded indestructible bunker wall shields blocks behind it from soil replacement and decals.
    let mut shielded_world = flat_terrain_world();
    for y in 60..=67 {
        for z in -10..=10 {
            shielded_world.set([1, y, z], BlockStrengthClass::Indestructible, 99);
        }
    }
    let mut shielded_journal = SectorRestoreJournal::new();
    let shielded_res = resolve_he_explosion_with_options(
        &shielded_world,
        &mut shielded_journal,
        [-0.5, 64.5, 0.5],
        6.0,
        3,
        ExplosionOptions {
            in_dir: [0.0, -1.0, 0.0],
            seed: 55,
        },
    );
    assert!(
        !shielded_res.replaced_blocks.iter().any(|r| r.pos[0] >= 2),
        "soil replacement must not leak behind Indestructible wall: {:?}",
        shielded_res.replaced_blocks
    );
    assert!(
        !shielded_res.decals.iter().any(|d| d.pos[0] >= 2),
        "decals must not leak behind Indestructible wall: {:?}",
        shielded_res.decals
    );

    // 2) Review Focus #1: 1-block dirt (y=-63) directly over bedrock (y=-64) MUST still break.
    let mut world1 = TestWorld::new();
    for x in -8..=8 {
        for z in -8..=8 {
            world1.set([x, -63, z], BlockStrengthClass::BrickWall, 2); // top surface dirt
            world1.set([x, -64, z], BlockStrengthClass::Indestructible, 99); // bedrock
        }
    }
    let mut journal1 = SectorRestoreJournal::new();
    let res1 = resolve_he_explosion_with_options(
        &world1,
        &mut journal1,
        [0.5, -62.5, 0.5],
        6.0,
        3,
        ExplosionOptions {
            in_dir: [0.0, -1.0, 0.0],
            seed: 9,
        },
    );
    assert!(
        res1.broken_blocks.contains(&[0, -63, 0]),
        "1-block soil directly over bedrock must still break so craters are not zero-depth"
    );
    assert!(!res1.broken_blocks.iter().any(|p| p[1] <= -64));
    assert!(!res1.replaced_blocks.iter().any(|r| r.pos[1] <= -64));
}

#[test]
fn crater_replacements_stay_tight_to_excavated_radius_and_overlapping_blasts_restore_originals() {
    // Use BrickWall ground (same strength as real grass_block/dirt on server) + standing masonry wall at x=5.
    let mut world = TestWorld::new();
    for x in -12..=12 {
        for z in -12..=12 {
            world.set([x, 64, z], BlockStrengthClass::BrickWall, 2); // grass_block
            world.set([x, 63, z], BlockStrengthClass::BrickWall, 3); // dirt
            world.set([x, 62, z], BlockStrengthClass::BrickWall, 4); // stone
            world.set([x, 61, z], BlockStrengthClass::BrickWall, 4); // stone
        }
    }
    // Intact reinforced concrete wall standing 4 blocks from center at x=4, y=65..67.
    for z in -2..=2 {
        for y in 65..=67 {
            world.set([4, y, z], BlockStrengthClass::ReinforcedConcrete, 5);
        }
    }
    let original_snapshot = world.blocks.clone();
    let mut journal = SectorRestoreJournal::new();

    let res1 = resolve_he_explosion_with_options(
        &world,
        &mut journal,
        [0.5, 64.5, 0.5],
        7.5,
        3,
        ExplosionOptions {
            in_dir: [0.0, -1.0, 0.0],
            seed: 42,
        },
    );
    assert!(!res1.broken_blocks.is_empty());
    let r_crater = res1
        .broken_blocks
        .iter()
        .map(|p| {
            let dx = p[0] as f64 + 0.5 - 0.5;
            let dz = p[2] as f64 + 0.5 - 0.5;
            (dx * dx + dz * dz).sqrt()
        })
        .fold(0.0_f64, f64::max);

    for rep in &res1.replaced_blocks {
        if matches!(
            rep.material,
            CraterSurfaceMaterial::ScorchedCore
                | CraterSurfaceMaterial::ChurnedSoil
                | CraterSurfaceMaterial::ScorchedRim
        ) {
            let dx = rep.pos[0] as f64 + 0.5 - 0.5;
            let dz = rep.pos[2] as f64 + 0.5 - 0.5;
            let horiz = (dx * dx + dz * dz).sqrt();
            assert!(
                horiz <= r_crater + 2.0,
                "soil replacement {:?} at horiz={horiz:.2} exceeded r_crater+2.0 ({:.2})",
                rep,
                r_crater + 2.0
            );
        }
    }
    assert!(
        res1.replaced_blocks.iter().any(|r| r.pos[0] == 4
            && r.pos[1] >= 65
            && r.material == CraterSurfaceMaterial::CrackedMasonry),
        "intact masonry wall 4 blocks from power=7.5 blast must get CrackedMasonry"
    );

    // Pure explosion kernel must NOT over-record unapplied replacements into journal
    // (the caller filters shielded footprints and unconvertible blocks like planks/iron first).
    assert_eq!(
        journal.pending_restore_count(),
        res1.broken_blocks.len(),
        "unapplied replacements must not pre-populate SectorRestoreJournal"
    );

    // Apply both broken blocks and surface replacements (simulated with synthetic state_id=77),
    // mirroring destruct_plugin recording originals right before mutating each replaced block.
    world.apply_broken(&res1.broken_blocks);
    for rep in &res1.replaced_blocks {
        journal.record_block(rep.pos, world.raw_state_id(rep.pos));
        world.set(rep.pos, BlockStrengthClass::BrickWall, 77);
    }

    // Review Focus #2: Overlapping second blast must NOT overwrite original grass_block in journal.
    let res2 = resolve_he_explosion_with_options(
        &world,
        &mut journal,
        [2.5, 64.5, 0.5],
        6.5,
        3,
        ExplosionOptions {
            in_dir: [0.0, -1.0, 0.0],
            seed: 99,
        },
    );
    world.apply_broken(&res2.broken_blocks);
    for rep in &res2.replaced_blocks {
        journal.record_block(rep.pos, world.raw_state_id(rep.pos));
        world.set(rep.pos, BlockStrengthClass::BrickWall, 78);
    }

    let restored = journal.drain_restore_batch(usize::MAX);
    world.apply_restore(restored, |id| match id {
        0 => BlockStrengthClass::Air,
        5 => BlockStrengthClass::ReinforcedConcrete,
        _ => BlockStrengthClass::BrickWall,
    });
    assert_eq!(
        world.blocks, original_snapshot,
        "overlapping blasts with surface replacements must restore exact pre-battle world"
    );
}

#[test]
fn sparse_decal_policy_avoids_full_floor_polka_dot_tiling() {
    let mut world = flat_terrain_world();
    let mut journal = SectorRestoreJournal::new();

    let res = resolve_he_explosion_with_options(
        &world,
        &mut journal,
        [0.5, 64.5, 0.5],
        6.5,
        3,
        ExplosionOptions {
            in_dir: [0.0, -1.0, 0.0],
            seed: 1234,
        },
    );
    world.apply_broken(&res.broken_blocks);

    let broken_set: std::collections::HashSet<_> = res.broken_blocks.iter().copied().collect();
    let exposed_floor_blocks: std::collections::HashSet<[i32; 3]> = res
        .broken_blocks
        .iter()
        .map(|p| [p[0], p[1] - 1, p[2]])
        .filter(|below| {
            !broken_set.contains(below) && world.strength(*below) != BlockStrengthClass::Air
        })
        .collect();
    assert!(
        exposed_floor_blocks.len() >= 10,
        "expected substantial exposed crater floor, got {}",
        exposed_floor_blocks.len()
    );

    let floor_scorch_count = res
        .decals
        .iter()
        .filter(|d| {
            d.kind == DecalKind::BlastScorch && d.face == 1 && exposed_floor_blocks.contains(&d.pos)
        })
        .count();
    let ratio = floor_scorch_count as f64 / exposed_floor_blocks.len() as f64;
    assert!(
        ratio < 0.60,
        "crater floor BlastScorch ratio {ratio:.2} ({floor_scorch_count}/{}) must be < 0.60 to avoid polka-dot tiling",
        exposed_floor_blocks.len()
    );
    assert!(
        res.decals.iter().any(|d| d.kind == DecalKind::BlastScorch),
        "must still emit BlastScorch decals"
    );
    assert!(
        res.decals
            .iter()
            .any(|d| d.kind == DecalKind::ShrapnelChips),
        "must still emit ShrapnelChips decals on exposed walls"
    );
}
