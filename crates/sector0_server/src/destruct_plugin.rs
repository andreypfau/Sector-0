use std::collections::HashSet;

use bevy_app::{App, FixedPreUpdate, FixedUpdate, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{Message, MessageReader, MessageWriter};
use bevy_ecs::prelude::{IntoScheduleConfigs, Res, ResMut, Resource, Single, With};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_shared::OutboundPlayerPacket;
use mcrs_minecraft_engine_world::block_update::BlockSetRequest;
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::{DimensionView, WorldView};
use mcrs_minecraft_engine_world::world::sub_app::DimensionLabel;
use mcrs_minecraft_simulation::BlockUpdateFlags;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, BlockStateId};
use sector0_destruct::{
    BlockStrengthClass, DecalKind, DestructWorldQuery, SectorRestoreJournal, resolve_he_explosion,
    resolve_ramming,
};
use sector0_protocol::messages::{
    BlockDecalBatchMsg, BlockDecalEntry, DecalKind as ProtoDecalKind, ServerMessage,
};

use crate::net_bridge::broadcast_sector0;
use crate::{add_dimension_scoped_plugin, broadcast_dim};

#[derive(Resource, Default)]
pub struct SectorRestoreJournalRes(pub SectorRestoreJournal);

/// Blocks destroyed earlier inside the current FixedUpdate tick before `TickSet::WorldWrite`
/// flushes `BlockSetRequest`, ensuring physics and rays treat them as Air immediately.
#[derive(Resource, Default)]
pub struct TickBrokenBlocks(pub HashSet<[i32; 3]>);

#[derive(Message, Clone, Copy, Debug)]
pub struct ExplosionRequest {
    pub center: glam::DVec3,
    pub blast_power: f32,
    pub max_crater_depth: i32,
}

#[derive(Clone, Default)]
pub struct Sector0DestructPlugin;

impl Plugin for Sector0DestructPlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            sub_app.init_resource::<SectorRestoreJournalRes>();
            sub_app.init_resource::<TickBrokenBlocks>();
            sub_app.add_message::<ExplosionRequest>();
            sub_app.add_systems(FixedPreUpdate, clear_tick_broken_blocks);
            sub_app.add_systems(
                FixedUpdate,
                process_explosions
                    .in_set(TickSet::Simulate)
                    .after(crate::ballistics_plugin::step_projectiles),
            );
        });
    }
}

fn clear_tick_broken_blocks(mut broken: ResMut<TickBrokenBlocks>) {
    broken.0.clear();
}

pub fn is_block_solid(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: Option<&HashSet<[i32; 3]>>,
    x: i32,
    y: i32,
    z: i32,
) -> bool {
    if tick_broken.is_some_and(|set| set.contains(&[x, y, z])) {
        return false;
    }
    let Ok(state_id) = view.block(BlockPos::new(x, y, z)) else {
        return false;
    };
    if state_id == BlockStateId::AIR {
        return false;
    }
    let state = blocks.0.state(state_id);
    !blocks.0.shape(state.collision_shape).is_empty()
}

#[derive(Debug, Clone, Copy)]
pub struct VoxelRayHit {
    pub dist: f64,
    pub pos: glam::DVec3,
    pub voxel: [i32; 3],
    pub normal: glam::Vec3,
}

/// Exact 3D Amanatides-Woo voxel DDA raycast honoring `TickBrokenBlocks`.
pub fn raycast_voxels(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: Option<&HashSet<[i32; 3]>>,
    origin: glam::DVec3,
    dir: glam::DVec3,
    max_dist: f64,
) -> Option<VoxelRayHit> {
    if !origin.is_finite() || !dir.is_finite() || !max_dist.is_finite() || max_dist <= 0.0 {
        return None;
    }
    let dir_len_sq = dir.length_squared();
    if dir_len_sq <= 1e-12 {
        return None;
    }
    let d = dir / dir_len_sq.sqrt();

    let mut vx = origin.x.floor() as i32;
    let mut vy = origin.y.floor() as i32;
    let mut vz = origin.z.floor() as i32;

    if is_block_solid(view, blocks, tick_broken, vx, vy, vz) {
        return Some(VoxelRayHit {
            dist: 0.0,
            pos: origin,
            voxel: [vx, vy, vz],
            normal: (-d).as_vec3().normalize_or_zero(),
        });
    }

    let axis_setup = |o: f64, comp: f64, v: i32| -> (i32, f64, f64) {
        if comp.abs() < 1e-12 {
            (0, f64::INFINITY, f64::INFINITY)
        } else if comp > 0.0 {
            let next_boundary = f64::from(v) + 1.0;
            (1, (next_boundary - o) / comp, 1.0 / comp)
        } else {
            let next_boundary = f64::from(v);
            (-1, (next_boundary - o) / comp, -1.0 / comp)
        }
    };

    let (sx, mut t_max_x, t_dx) = axis_setup(origin.x, d.x, vx);
    let (sy, mut t_max_y, t_dy) = axis_setup(origin.y, d.y, vy);
    let (sz, mut t_max_z, t_dz) = axis_setup(origin.z, d.z, vz);

    let max_iters = ((max_dist * 3.0) as usize).saturating_add(64).min(16_384);
    for _ in 0..max_iters {
        let (t, nx, ny, nz) = if t_max_x <= t_max_y && t_max_x <= t_max_z {
            let t = t_max_x;
            vx = vx.saturating_add(sx);
            t_max_x += t_dx;
            (t, -sx as f32, 0.0, 0.0)
        } else if t_max_y <= t_max_z {
            let t = t_max_y;
            vy = vy.saturating_add(sy);
            t_max_y += t_dy;
            (t, 0.0, -sy as f32, 0.0)
        } else {
            let t = t_max_z;
            vz = vz.saturating_add(sz);
            t_max_z += t_dz;
            (t, 0.0, 0.0, -sz as f32)
        };
        if t > max_dist {
            break;
        }
        if is_block_solid(view, blocks, tick_broken, vx, vy, vz) {
            let hit_dist = t.max(0.0);
            return Some(VoxelRayHit {
                dist: hit_dist,
                pos: origin + d * hit_dist,
                voxel: [vx, vy, vz],
                normal: glam::Vec3::new(nx, ny, nz),
            });
        }
    }
    None
}

pub fn classify_block_strength(blocks: &Blocks, state_id: BlockStateId) -> BlockStrengthClass {
    if state_id == BlockStateId::AIR {
        return BlockStrengthClass::Air;
    }
    if let Some(entry) = blocks.0.owner(state_id) {
        let name = entry.identifier.path();
        return match name {
            "air" | "void_air" | "cave_air" => BlockStrengthClass::Air,
            "bedrock" | "obsidian" | "barrier" | "command_block" | "reinforced_deepslate" => {
                BlockStrengthClass::Indestructible
            }
            _ if name.contains("fence")
                || name.contains("plank")
                || name.contains("wood")
                || name.contains("log")
                || name.contains("door") =>
            {
                BlockStrengthClass::WoodFence
            }
            _ if (name.contains("glass")
                || name.contains("leaves")
                || name.contains("tall_grass"))
                && name != "grass_block" =>
            {
                BlockStrengthClass::Fragile
            }
            "bricks" | "dirt" | "grass_block" | "coarse_dirt" | "sand" | "gravel"
            | "cobblestone" | "stone_bricks" => BlockStrengthClass::BrickWall,
            "iron_block" | "stone" | "deepslate" | "concrete" => {
                BlockStrengthClass::ReinforcedConcrete
            }
            _ => {
                let res = blocks.0.state(state_id).explosion_resistance;
                if res >= 1000.0 {
                    BlockStrengthClass::Indestructible
                } else if res >= 10.0 {
                    BlockStrengthClass::ReinforcedConcrete
                } else if res <= 1.0 {
                    BlockStrengthClass::Fragile
                } else {
                    BlockStrengthClass::BrickWall
                }
            }
        };
    }
    BlockStrengthClass::BrickWall
}

pub struct McrsDestructWorldQuery<'a> {
    pub view: &'a DimensionView<'a>,
    pub blocks: &'a Blocks,
    pub tick_broken: &'a HashSet<[i32; 3]>,
}

impl DestructWorldQuery for McrsDestructWorldQuery<'_> {
    fn strength(&self, pos: [i32; 3]) -> BlockStrengthClass {
        if self.tick_broken.contains(&pos) {
            return BlockStrengthClass::Air;
        }
        let Ok(state_id) = self.view.block(BlockPos::new(pos[0], pos[1], pos[2])) else {
            return BlockStrengthClass::Air;
        };
        classify_block_strength(self.blocks, state_id)
    }

    fn raw_state_id(&self, pos: [i32; 3]) -> u32 {
        if self.tick_broken.contains(&pos) {
            return u32::from(BlockStateId::AIR.number());
        }
        self.view
            .block(BlockPos::new(pos[0], pos[1], pos[2]))
            .map_or_else(
                |_| u32::from(BlockStateId::AIR.number()),
                |id| u32::from(id.number()),
            )
    }
}

#[allow(clippy::too_many_arguments)]
pub fn apply_vehicle_ram(
    dimension: Entity,
    view: &DimensionView<'_>,
    blocks: &Blocks,
    journal: &mut SectorRestoreJournal,
    tick_broken: &mut TickBrokenBlocks,
    sets: &mut MessageWriter<BlockSetRequest>,
    mass_tons: f32,
    speed_mps: f32,
    swept_blocks: &[[i32; 3]],
) -> f32 {
    if swept_blocks.is_empty() || speed_mps <= 0.1 {
        return 0.0;
    }
    let query = McrsDestructWorldQuery {
        view,
        blocks,
        tick_broken: &tick_broken.0,
    };
    let result = resolve_ramming(&query, journal, mass_tons, speed_mps, swept_blocks);
    for pos in result.broken_blocks {
        tick_broken.0.insert(pos);
        sets.write(BlockSetRequest {
            dimension,
            pos: BlockPos::new(pos[0], pos[1], pos[2]),
            new_state: BlockStateId::AIR,
            flags: BlockUpdateFlags::CLIENTS,
            recursion_left: 0,
        });
    }
    result.speed_loss_mps
}

#[allow(clippy::too_many_arguments)]
fn process_explosions(
    mut reader: MessageReader<ExplosionRequest>,
    dimension: Single<Entity, With<Dimension>>,
    label: Option<Res<DimensionLabel>>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    mut journal: ResMut<SectorRestoreJournalRes>,
    mut tick_broken: ResMut<TickBrokenBlocks>,
    mut sets: MessageWriter<BlockSetRequest>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    let host_dim = broadcast_dim(*dimension, label.as_deref());
    let Some(blocks) = blocks else {
        reader.clear();
        return;
    };
    let Some(view) = world.get(*dimension) else {
        reader.clear();
        return;
    };
    let mut batched_decals = Vec::new();
    for req in reader.read() {
        let query = McrsDestructWorldQuery {
            view: &view,
            blocks: &blocks,
            tick_broken: &tick_broken.0,
        };
        let res = resolve_he_explosion(
            &query,
            &mut journal.0,
            req.center.to_array(),
            req.blast_power,
            req.max_crater_depth,
        );
        for pos in res.broken_blocks {
            tick_broken.0.insert(pos);
            sets.write(BlockSetRequest {
                dimension: *dimension,
                pos: BlockPos::new(pos[0], pos[1], pos[2]),
                new_state: BlockStateId::AIR,
                flags: BlockUpdateFlags::CLIENTS,
                recursion_left: 0,
            });
        }
        for decal in res.decals {
            let kind = match decal.kind {
                DecalKind::BlastScorch => ProtoDecalKind::BlastScorch,
                DecalKind::ShrapnelChips => ProtoDecalKind::ShrapnelChips,
                DecalKind::TrackRut => ProtoDecalKind::TrackRut,
                DecalKind::BloodPool => ProtoDecalKind::BloodPool,
            };
            batched_decals.push(BlockDecalEntry {
                pos: decal.pos,
                face: decal.face,
                kind,
            });
        }
    }
    if !batched_decals.is_empty() {
        for chunk in batched_decals.chunks(sector0_protocol::limits::MAX_DECAL_BATCH) {
            broadcast_sector0(
                &mut packets,
                host_dim,
                &ServerMessage::BlockDecalBatch(BlockDecalBatchMsg {
                    decals: chunk.to_vec(),
                }),
            );
        }
    }
}

pub fn restore_sector_blocks(
    dimension: Entity,
    blocks: &Blocks,
    journal: &mut SectorRestoreJournal,
    tick_broken: &mut TickBrokenBlocks,
    sets: &mut MessageWriter<BlockSetRequest>,
    max_blocks: usize,
) -> usize {
    let state_count = blocks.0.state_count();
    let batch = journal.drain_restore_batch(max_blocks);
    let count = batch.len();
    for (pos, raw_id) in batch {
        let Ok(num) = u16::try_from(raw_id) else {
            continue;
        };
        let Some(state) = BlockStateId::checked(num, state_count) else {
            continue;
        };
        tick_broken.0.remove(&pos);
        sets.write(BlockSetRequest {
            dimension,
            pos: BlockPos::new(pos[0], pos[1], pos[2]),
            new_state: state,
            flags: BlockUpdateFlags::CLIENTS,
            recursion_left: 0,
        });
    }
    count
}
