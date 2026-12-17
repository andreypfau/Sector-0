//! Motion of the shared gameplay root. Limbs and their contacts are client-side.
use super::{
    GRAVITY_MPS2, MAX_NPC_SPEED_MPS, McrsWorldVoxelQuery, NPC_DOWNED_HEIGHT_M,
    NPC_WALL_CLEARANCE_M, NpcPosture, RagdollNpc, angle_of_xz, clamp_vec3_len, finite_f32,
};
use glam::{DVec3, Vec3};
use mcrs_minecraft_volume::{BlockVolume, Unavailable};
use mcrs_voxel::{BlockPos, BlockStateId};

const FALL_DURATION_S: f32 = 0.70;
const MAX_GLIDE_MPS: f32 = 6.0;
const FALL_SUPPORT_HALF_M: f64 = 0.16;

/// Matches `sector0_medical::body_pose::fall` `RELEASE[0..18]` durations (seconds).
const STAGGER_FALL_DURATIONS_S: [f32; 18] = [
    1.04, 1.29, 0.93, 0.48, 1.78, 0.96, 1.12, 0.88, 0.88, 1.48, 0.82, 1.36, 0.94, 1.52, 0.74, 0.78,
    1.06, 0.62,
];

#[must_use]
pub(crate) fn fall_duration_for_stagger(stagger: Option<u8>) -> f32 {
    stagger
        .and_then(|k| STAGGER_FALL_DURATIONS_S.get(usize::from(k)).copied())
        .unwrap_or(FALL_DURATION_S)
}

impl RagdollNpc {
    pub(super) fn set_fallen_posture(&mut self, posture: NpcPosture) {
        if matches!(
            self.posture,
            NpcPosture::Standing | NpcPosture::Leaning | NpcPosture::GettingUp
        ) {
            self.anim_progress = 0.0;
            if self.vel.x.hypot(self.vel.z) > 0.2 && self.impulse.x.hypot(self.impulse.z) < 0.05 {
                self.lean_dir_rad = angle_of_xz(self.vel);
            }
        }
        self.posture = posture;
    }

    pub(super) fn step_fallen_root(
        &mut self,
        query: Option<&McrsWorldVoxelQuery<'_>>,
        probe_support: bool,
        dt: f32,
    ) -> Option<f64> {
        let duration = fall_duration_for_stagger(self.fall.and_then(|f| f.stagger));
        step_root_with_duration(
            &mut self.pos,
            &mut self.vel,
            &mut self.anim_progress,
            query,
            probe_support,
            dt,
            duration,
        )
    }
}

/// Both player and NPC roots use the same sweep. Never move into an unloaded
/// column or through a thin collision shape, even between two network ticks.
#[cfg(test)]
pub(crate) fn step_root(
    pos: &mut DVec3,
    vel: &mut Vec3,
    phase: &mut f32,
    query: Option<&McrsWorldVoxelQuery<'_>>,
    probe_support: bool,
    dt: f32,
) -> Option<f64> {
    step_root_with_duration(pos, vel, phase, query, probe_support, dt, FALL_DURATION_S)
}

pub(crate) fn step_root_with_duration(
    pos: &mut DVec3,
    vel: &mut Vec3,
    phase: &mut f32,
    query: Option<&McrsWorldVoxelQuery<'_>>,
    probe_support: bool,
    dt: f32,
    duration_s: f32,
) -> Option<f64> {
    let q = query?;
    if !pos.is_finite() {
        return None;
    }
    let progress = finite_f32(*phase).clamp(0.0, 1.0);
    if progress == 1.0 && *vel == Vec3::ZERO && !probe_support {
        return Some(pos.y);
    }

    *phase = (progress + dt / duration_s.max(0.1)).min(1.0);
    let vy = finite_f32(vel.y);
    let airborne = vy.abs() > 0.05 || !has_ground_support(q, *pos);
    let (start, mut end) = if airborne {
        let start = clamp_vec3_len(vel.with_y(0.0), MAX_NPC_SPEED_MPS);
        let air_damp = (1.0 - 0.8 * dt).max(0.0);
        (start, start * air_damp)
    } else {
        // A quadratic speed curve stops at the end of the fall, even over an edge.
        // Later impulses get a short, damped slide without rewinding the original event.
        let damp = if progress < 1.0 {
            ((1.0 - *phase) / (1.0 - progress)).powi(2)
        } else {
            (1.0 - 10.0 * dt).max(0.0)
        };
        let start = clamp_vec3_len(vel.with_y(0.0), MAX_GLIDE_MPS);
        (start, start * damp)
    };
    if end.length_squared() < 0.05 * 0.05 {
        end = Vec3::ZERO;
    }
    let step = (start + end) * (0.5 * dt);
    *vel = end.with_y(
        (vy - GRAVITY_MPS2 * dt).clamp(-MAX_NPC_SPEED_MPS, MAX_NPC_SPEED_MPS),
    );

    // Clip each axis independently, preserving the component along a wall.
    if sweep(q, pos, DVec3::X, f64::from(step.x)) {
        vel.x = 0.0;
    }
    if sweep(q, pos, DVec3::Z, f64::from(step.z)) {
        vel.z = 0.0;
    }
    if sweep(q, pos, DVec3::Y, f64::from(vel.y * dt)) {
        let grounded = vel.y < 0.0;
        vel.y = 0.0;
        return grounded.then_some(pos.y);
    }
    None
}

/// Narrow vertical center-of-mass ground check so bodies over craters are treated as airborne.
fn has_ground_support(q: &McrsWorldVoxelQuery<'_>, pos: DVec3) -> bool {
    let mut probe = pos;
    sweep(q, &mut probe, DVec3::Y, -0.06)
}

/// Sweep the low root box, without walking step-up or standing headroom probes.
/// A fast fall must still hit a slab crossed between successive tick positions.
fn sweep(q: &McrsWorldVoxelQuery<'_>, pos: &mut DVec3, axis: DVec3, distance: f64) -> bool {
    if distance == 0.0 {
        return false;
    }
    let half_xz = if axis.y == 0.0 {
        NPC_WALL_CLEARANCE_M
    } else {
        FALL_SUPPORT_HALF_M
    };
    let horizontal = DVec3::new(half_xz, 0.0, half_xz);
    let min = *pos - horizontal;
    let max = *pos + horizontal + DVec3::Y * NPC_DOWNED_HEIGHT_M;
    let lo = min + axis * distance.min(0.0);
    let hi = max + axis * distance.max(0.0);
    let mut allowed = distance;
    let mut clip = |a: DVec3, b: DVec3| {
        const EPS: f64 = 1e-8;
        if !a.cmplt(hi - DVec3::splat(EPS)).all() || !b.cmpgt(lo + DVec3::splat(EPS)).all() {
            return;
        }
        if distance > 0.0 {
            let gap = (a - max).dot(axis);
            if gap >= -EPS {
                allowed = allowed.min(gap.max(0.0));
            } else if (a - *pos).dot(axis) > -0.15 {
                // Already overlapping a solid block ahead (e.g. standing 0.30..0.44m from wall
                // when knocked down): stop penetration instead of ignoring the wall and tunneling!
                allowed = 0.0;
            }
        } else {
            let gap = (b - min).dot(axis);
            if gap <= EPS {
                allowed = allowed.max(gap.min(0.0));
            } else if (*pos - b).dot(axis) > -0.15 {
                allowed = 0.0;
            }
        }
    };
    // Include fences and other shapes extending above the block that owns them.
    for y in (lo.y.floor() as i32).saturating_sub(1)..=hi.y.floor() as i32 {
        for x in lo.x.floor() as i32..=hi.x.floor() as i32 {
            for z in lo.z.floor() as i32..=hi.z.floor() as i32 {
                if q.tick_broken.is_some_and(|set| set.contains(&[x, y, z])) {
                    continue;
                }
                let origin = DVec3::new(f64::from(x), f64::from(y), f64::from(z));
                let state_id = match q.view.block(BlockPos::new(x, y, z)) {
                    Ok(BlockStateId::AIR) | Err(Unavailable::Outside) => continue,
                    Err(Unavailable::Unloaded | Unavailable::Foreign) => {
                        clip(origin, origin + DVec3::ONE);
                        continue;
                    }
                    Ok(state) => state,
                };
                let state = q.blocks.0.state(state_id);
                for b in q.blocks.0.shape(state.collision_shape) {
                    let a = DVec3::from_array(b.min.to_array().map(f64::from));
                    let b = DVec3::from_array(b.max.to_array().map(f64::from));
                    clip(origin + a, origin + b);
                }
            }
        }
    }
    *pos += axis * allowed;
    allowed != distance
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_ecs::prelude::Res;
    use bevy_ecs::system::RunSystemOnce;
    use bevy_ecs::world::World;
    use mcrs_minecraft_block::definition::Blocks;
    use mcrs_minecraft_engine_registries::test_corpus;
    use mcrs_minecraft_engine_world::palette::{ChunkBlocks, SectionStates};
    use mcrs_minecraft_engine_world::world::dimension::{Dimension, DimensionTypeConfig};
    use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;
    use mcrs_minecraft_engine_world::world::storage::view::WorldView;
    use mcrs_voxel::{LocalPos, SectionPos};

    fn test_world_with_section(states: SectionStates, blocks: Blocks) -> (World, bevy_ecs::entity::Entity) {
        let mut world = World::new();
        let pos = SectionPos::new(0, 0, 0);
        let mut index = SectionIndex::new();
        let section = world.spawn_empty().id();
        index.insert(pos, section);
        index.land(pos, section, ChunkBlocks::new(states), None, false);
        let dim = world
            .spawn((Dimension, index, DimensionTypeConfig::new(0, 16)))
            .id();
        world.insert_resource(blocks);
        (world, dim)
    }

    #[test]
    fn fall_duration_for_stagger_matches_all_18_release_patterns_and_fallback() {
        let expected: [f32; 18] = [
            1.04, 1.29, 0.93, 0.48, 1.78, 0.96, 1.12, 0.88, 0.88, 1.48, 0.82, 1.36, 0.94, 1.52,
            0.74, 0.78, 1.06, 0.62,
        ];
        for (idx, exp) in expected.iter().enumerate() {
            assert!(
                (fall_duration_for_stagger(Some(idx as u8)) - exp).abs() < 1e-6,
                "stagger {idx} must match RELEASE[{idx}] = {exp}"
            );
        }
        assert!((fall_duration_for_stagger(None) - FALL_DURATION_S).abs() < 1e-6);
        assert!((fall_duration_for_stagger(Some(18)) - FALL_DURATION_S).abs() < 1e-6);
        assert!((fall_duration_for_stagger(Some(255)) - FALL_DURATION_S).abs() < 1e-6);
    }

    #[test]
    fn crater_one_by_one_drops_off_center_corpse_into_hole() {
        let (blocks, _) = test_corpus();
        let stone = blocks.default_state("minecraft:stone").unwrap();
        let mut states = SectionStates::homogeneous(BlockStateId::AIR);
        for x in 0..16 {
            for z in 0..16 {
                states.set(LocalPos::new(x, 1, z), stone);
                states.set(LocalPos::new(x, 3, z), stone);
            }
        }
        // Carve a single 1x1 crater hole at (5, 3, 5).
        states.set(LocalPos::new(5, 3, 5), BlockStateId::AIR);

        let (mut world, dim) = test_world_with_section(states, blocks.clone());
        let (first_tick_y, final_y, final_vel) = world
            .run_system_once(move |wv: WorldView, blocks: Res<Blocks>| {
                let view = wv.get(dim).unwrap();
                let q = McrsWorldVoxelQuery {
                    view: &view,
                    blocks: &blocks,
                    tick_broken: None,
                };
                // Off-center inside the 1x1 crater: would hover under 0.44 m Y-sweep, drops under 0.16 m.
                let mut pos = DVec3::new(5.32, 4.0, 5.65);
                let mut vel = Vec3::ZERO;
                let mut phase = 1.0_f32;
                step_root(&mut pos, &mut vel, &mut phase, Some(&q), true, 0.05);
                let first_y = pos.y;
                for _ in 0..24 {
                    step_root(&mut pos, &mut vel, &mut phase, Some(&q), true, 0.05);
                }
                (first_y, pos.y, vel)
            })
            .unwrap();
        assert!(
            first_tick_y < 4.0,
            "body over 1x1 crater must start dropping immediately, got y={first_tick_y}"
        );
        assert!(
            (final_y - 2.0).abs() < 1e-4,
            "body must settle on y=2.0 crater floor, got y={final_y}"
        );
        assert_eq!(final_vel, Vec3::ZERO);
    }

    #[test]
    fn airborne_blast_launch_preserves_high_horizontal_velocity_until_landing() {
        let (blocks, _) = test_corpus();
        let stone = blocks.default_state("minecraft:stone").unwrap();
        let mut states = SectionStates::homogeneous(BlockStateId::AIR);
        for x in 0..16 {
            for z in 0..16 {
                states.set(LocalPos::new(x, 1, z), stone);
            }
        }
        let (mut world, dim) = test_world_with_section(states, blocks.clone());
        let (air_vel_after_1, air_vel_after_5, air_dx, grounded_vel_after_1) = world
            .run_system_once(move |wv: WorldView, blocks: Res<Blocks>| {
                let view = wv.get(dim).unwrap();
                let q = McrsWorldVoxelQuery {
                    view: &view,
                    blocks: &blocks,
                    tick_broken: None,
                };
                let start = DVec3::new(2.5, 2.0, 8.5);
                let mut pos = start;
                let mut vel = Vec3::new(14.0, 5.5, 0.0);
                let mut phase = 0.0_f32;
                step_root(&mut pos, &mut vel, &mut phase, Some(&q), false, 0.05);
                let v1 = vel;
                for _ in 0..4 {
                    step_root(&mut pos, &mut vel, &mut phase, Some(&q), false, 0.05);
                }
                let v5 = vel;
                let dx = pos.x - start.x;

                // Contrast: grounded root with vy == 0 still clamps to MAX_GLIDE_MPS.
                let mut g_pos = start;
                let mut g_vel = Vec3::new(14.0, 0.0, 0.0);
                let mut g_phase = 0.0_f32;
                step_root(&mut g_pos, &mut g_vel, &mut g_phase, Some(&q), false, 0.05);
                (v1, v5, dx, g_vel)
            })
            .unwrap();
        assert!(
            air_vel_after_1.x > 13.0,
            "airborne horizontal velocity must not clamp to MAX_GLIDE_MPS, got {:?}",
            air_vel_after_1
        );
        assert!(
            air_vel_after_5.x > 10.5 && air_dx > 2.5,
            "airborne blast trajectory must carry momentum across ticks: vel={air_vel_after_5:?}, dx={air_dx}"
        );
        assert!(
            grounded_vel_after_1.x <= MAX_GLIDE_MPS,
            "grounded root must remain clamped by MAX_GLIDE_MPS, got {:?}",
            grounded_vel_after_1
        );
    }

    #[test]
    fn shot_near_wall_never_tunnels_through_solid_block() {
        let (blocks, _) = test_corpus();
        let stone = blocks.default_state("minecraft:stone").unwrap();
        let mut states = SectionStates::homogeneous(BlockStateId::AIR);
        for x in 0..16 {
            for z in 0..16 {
                states.set(LocalPos::new(x, 0, z), stone);
            }
        }
        // Solid 3-block-high wall at x == 5.
        for z in 6..=10 {
            for y in 1..=3 {
                states.set(LocalPos::new(5, y, z), stone);
            }
        }
        let (mut world, dim) = test_world_with_section(states, blocks.clone());
        let end_x = world
            .run_system_once(move |wv: WorldView, blocks: Res<Blocks>| {
                let view = wv.get(dim).unwrap();
                let q = McrsWorldVoxelQuery {
                    view: &view,
                    blocks: &blocks,
                    tick_broken: None,
                };
                // Standing NPC at x=4.68 (0.32 m from x=5 wall) knocked down toward +X at 8.8 m/s.
                let mut pos = DVec3::new(4.68, 1.0, 8.5);
                let mut vel = Vec3::new(8.8, 0.8, 0.0);
                let mut phase = 0.0_f32;
                for _ in 0..10 {
                    step_root(&mut pos, &mut vel, &mut phase, Some(&q), false, 0.05);
                }
                pos.x
            })
            .unwrap();
        assert!(
            end_x < 4.95,
            "shot NPC near wall must not tunnel through x=5 block, ended at x={end_x}"
        );
    }
}
