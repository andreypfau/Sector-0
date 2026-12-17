use std::collections::HashSet;

use bevy_app::{App, FixedPreUpdate, FixedUpdate, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{Message, MessageReader, MessageWriter};
use bevy_ecs::prelude::{IntoScheduleConfigs, Query, Res, ResMut, Resource, Single, With, Without};
use bevy_ecs::system::SystemParam;
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_player::player_network_id;
use mcrs_minecraft_engine_shared::{OutboundPlayerPacket, send_own_entity_state};
use mcrs_minecraft_engine_world::block_update::BlockSetRequest;
use mcrs_minecraft_engine_world::entity::physics::{Transform, Velocity};
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::{DimensionView, WorldView};
use mcrs_minecraft_game_mode::PlayerGameMode;
use mcrs_minecraft_protocol::VarInt;
use mcrs_minecraft_protocol_game::LpVec3;
use mcrs_minecraft_protocol_game::clientbound::ClientboundSetEntityMotion;
use mcrs_minecraft_simulation::BlockUpdateFlags;
use mcrs_minecraft_volume::{Access, BlockVolume, Volume};
use mcrs_voxel::{BlockPos, BlockStateId, SectionPos};
use sector0_ballistics::{
    collect_blast_deco_bits, explosion_blast_max_radius_m, resolve_vehicle_blast_splash_with_los,
};
use sector0_destruct::{
    BlockStrengthClass, CraterSurfaceMaterial, DecalKind, DestructWorldQuery, ExplosionOptions,
    SectorRestoreJournal, resolve_he_explosion_with_options, resolve_ramming,
};
use sector0_medical::{AnatomicalHit, BodyZone, DamageCause, LifeState, apply_anatomical_damage};
use sector0_protocol::limits::MAX_FUEL_FIRE_PATCHES;
use sector0_protocol::messages::{
    BlastWaveEventMsg, BlockDecalBatchMsg, BlockDecalEntry, CrewVoiceKind,
    DecalKind as ProtoDecalKind, FuelFirePatchEntry, FuelFirePatchSyncMsg, ServerMessage,
    SmokeCloudMsg, VehicleCueKind, VehicleCueMsg,
};

use crate::add_dimension_scoped_plugin;
use crate::ballistics_plugin::{detach_vehicle_turret, is_shatterable_glass_state};
use crate::intel_plugin::TacticalIntelState;
use crate::map_atlas::MapSurfaceAtlas;
use crate::medical_plugin::{
    PlayerCorpseEntity, PlayerMedical, PlayerMedicalDamageEvent, apply_corpse_kinetic_impulse,
    apply_postmortem_corpse_damage, is_invulnerable_gamemode,
};
use crate::net_bridge::{broadcast_sector0, send_sector0_to_player};
use crate::npc_plugin::{
    AiAcousticBus, AiSoundEvent, AiSoundKind, RagdollNpc, ZONE_BIT_OBLITERATED,
    apply_blast_splash_to_npc_with_tnt, compute_blast_overpressure_kpa,
};
use crate::vehicle_plugin::{Vehicle, VehicleCatalog, VehicleOccupant, compute_vehicle_bones};

#[derive(Resource, Default)]
pub struct SectorRestoreJournalRes(pub SectorRestoreJournal);

/// Max blocks restored per `FixedUpdate` tick during an incremental `/s0 reset`.
pub const SECTOR_RESET_BATCH_SIZE: usize = 384;
const EXPLOSION_GLASS_BREAK_SOUND_RANGE_M: f32 = 22.0;

/// Tracks an incremental `/s0 reset` draining `SectorRestoreJournal` at
/// `SECTOR_RESET_BATCH_SIZE` (`384`) blocks per tick to avoid single-tick server stalls.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingSectorReset {
    pub active: bool,
    pub restored_total: usize,
}

impl PendingSectorReset {
    pub fn begin(&mut self) {
        self.active = true;
        self.restored_total = 0;
    }

    pub fn clear(&mut self) {
        self.active = false;
        self.restored_total = 0;
    }
}

/// Blocks destroyed earlier inside the current FixedUpdate tick before `TickSet::WorldWrite`
/// flushes `BlockSetRequest`, ensuring physics and rays treat them as Air immediately.
#[derive(Resource, Default)]
pub struct TickBrokenBlocks(pub HashSet<[i32; 3]>);

pub const DEFAULT_FUEL_FIRE_DURATION_S: f32 = 12.0;
pub const DEFAULT_FUEL_FIRE_DPS: f32 = 14.0;
pub const DEFAULT_FUEL_FIRE_RADIUS_M: f32 = 1.65;
const FUEL_FIRE_TICK_DT_S: f32 = 0.05;
const MAX_SERVER_BLAST_SMOKE_CLOUDS: usize = 48;
const MAX_SAME_CRATER_MERGE_DIST_M: f64 = 3.5;
const BLAST_SMOKE_CLOUD_ID_BIT: u32 = 0x8000_0000;
const MAX_MERGED_BLAST_SMOKE_RADIUS_M: f32 = 15.0;
const MAX_MERGED_BLAST_SMOKE_DURATION_S: f32 = 30.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FuelFirePatch {
    pub id: u32,
    pub pos: glam::DVec3,
    pub radius_m: f32,
    pub remaining_s: f32,
    pub dps: f32,
}

#[derive(Resource, Default, Debug, Clone)]
pub struct ActiveFuelFirePatches {
    pub patches: Vec<FuelFirePatch>,
    next_id: u32,
    just_spawned_ids: HashSet<u32>,
}

impl ActiveFuelFirePatches {
    pub fn alloc_id(&mut self) -> u32 {
        let id = self.next_id.max(1);
        self.next_id = id.wrapping_add(1).max(1);
        id
    }

    pub fn push_patch(&mut self, patch: FuelFirePatch) {
        if self.patches.len() >= MAX_FUEL_FIRE_PATCHES
            && let Some((evict_idx, _)) = self
                .patches
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| a.remaining_s.total_cmp(&b.remaining_s))
        {
            let removed = self.patches.remove(evict_idx);
            self.just_spawned_ids.remove(&removed.id);
        }
        self.just_spawned_ids.insert(patch.id);
        self.patches.push(patch);
    }

    pub fn to_sync_msg(&self) -> FuelFirePatchSyncMsg {
        FuelFirePatchSyncMsg {
            patches: self
                .patches
                .iter()
                .take(MAX_FUEL_FIRE_PATCHES)
                .map(|p| FuelFirePatchEntry {
                    patch_id: p.id,
                    pos: p.pos.to_array(),
                    radius_m: p.radius_m.max(0.0),
                    remaining_s: p.remaining_s.max(0.0),
                })
                .collect(),
        }
    }
}

#[derive(Message, Clone, Copy, Debug)]
pub struct ExplosionRequest {
    pub center: glam::DVec3,
    pub in_dir: glam::Vec3,
    pub seed: u64,
    pub blast_power: f32,
    pub blast_radius_m: f32,
    pub max_crater_depth: i32,
    pub exclude_player: Option<Entity>,
    pub tnt_eq_kg_override: Option<f32>,
    pub blast_source_kind: u8,
    pub overpressure_plate_max_mm: f32,
    pub overpressure_reach_m: f32,
    pub spawn_fuel_fire_count: u8,
    pub max_crater_depth_override: Option<i32>,
    /// Optional explosive yield (kg TNT eq.) used ONLY for volumetric blast-smoke lobe sizing
    /// when the caller already broadcast `BlastWaveEventMsg` (e.g. `ballistics_plugin::emit_shell_explosion`).
    pub smoke_tnt_kg: Option<f32>,
}

/// Internal server notification emitted whenever an external `BlastWaveEventMsg` fires,
/// allowing systems such as UAV operator concussion checks to react in the same tick.
#[derive(Message, Clone, Copy, Debug)]
pub struct BlastWaveNotification {
    pub origin: glam::DVec3,
    pub tnt_eq_kg: f32,
    pub dir: glam::Vec3,
    pub directivity: f32,
    pub source_kind: u8,
    pub max_radius_m: f32,
}

impl Default for ExplosionRequest {
    fn default() -> Self {
        Self {
            center: glam::DVec3::ZERO,
            in_dir: glam::Vec3::NEG_Y,
            seed: 0,
            blast_power: 0.0,
            blast_radius_m: 0.0,
            max_crater_depth: 0,
            exclude_player: None,
            tnt_eq_kg_override: None,
            blast_source_kind: 0,
            overpressure_plate_max_mm: 0.0,
            overpressure_reach_m: 0.0,
            spawn_fuel_fire_count: 0,
            max_crater_depth_override: None,
            smoke_tnt_kg: None,
        }
    }
}

#[derive(Clone, Default)]
pub struct Sector0DestructPlugin;

impl Plugin for Sector0DestructPlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            sub_app.init_resource::<SectorRestoreJournalRes>();
            sub_app.init_resource::<PendingSectorReset>();
            sub_app.init_resource::<TickBrokenBlocks>();
            sub_app.init_resource::<ActiveFuelFirePatches>();
            sub_app.add_message::<ExplosionRequest>();
            sub_app.add_message::<BlastWaveNotification>();
            sub_app.add_systems(FixedPreUpdate, clear_tick_broken_blocks);
            sub_app.add_systems(
                FixedUpdate,
                (
                    process_explosions
                        .in_set(TickSet::Simulate)
                        .after(crate::ballistics_plugin::process_backblasts),
                    step_fuel_fire_patches
                        .in_set(TickSet::Simulate)
                        .after(process_explosions)
                        .after(crate::ballistics_plugin::apply_explosion_jammer_damage)
                        .before(crate::medical_plugin::step_medical_simulation)
                        .before(crate::npc_plugin::step_ragdoll_npcs),
                    step_pending_sector_reset
                        .in_set(TickSet::Simulate)
                        .after(step_fuel_fire_patches),
                ),
            );
        });
    }
}

fn clear_tick_broken_blocks(mut broken: ResMut<TickBrokenBlocks>) {
    broken.0.clear();
}

pub fn is_block_chunk_loaded(view: &DimensionView<'_>, bx: i32, by: i32, bz: i32) -> bool {
    view.access(SectionPos::from(BlockPos::new(bx, by, bz))) != Access::Unloaded
}

pub fn is_pos_chunk_loaded(view: &DimensionView<'_>, pos: glam::DVec3) -> bool {
    if !pos.is_finite() {
        return false;
    }
    let bx = pos.x.floor() as i32;
    let by = pos.y.floor() as i32;
    let bz = pos.z.floor() as i32;
    is_block_chunk_loaded(view, bx, by, bz)
        && is_block_chunk_loaded(view, bx, by.saturating_sub(1), bz)
}

pub fn is_foliage_block(blocks: &Blocks, state_id: BlockStateId) -> bool {
    let Some(owner) = blocks.0.owner(state_id) else {
        return false;
    };
    let name = owner.identifier.path();
    name.contains("leaves")
        || name.contains("tall_grass")
        || name.contains("short_grass")
        || name == "grass"
        || name.contains("fern")
        || name.contains("bush")
        || name.contains("vine")
        || name.contains("azalea")
        || name.contains("sapling")
        || name == "cobweb"
        || name == "bamboo"
        || name == "cactus"
        || name == "lily_pad"
        || name.contains("dripleaf")
}

pub fn is_block_solid(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: Option<&HashSet<[i32; 3]>>,
    x: i32,
    y: i32,
    z: i32,
) -> bool {
    if tick_broken.is_some_and(|set| !set.is_empty() && set.contains(&[x, y, z])) {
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

pub fn is_block_ballistic_solid(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: Option<&HashSet<[i32; 3]>>,
    x: i32,
    y: i32,
    z: i32,
) -> bool {
    if tick_broken.is_some_and(|set| !set.is_empty() && set.contains(&[x, y, z])) {
        return false;
    }
    let Ok(state_id) = view.block(BlockPos::new(x, y, z)) else {
        return false;
    };
    if state_id == BlockStateId::AIR || is_foliage_block(blocks, state_id) {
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
    raycast_voxels_inner(view, blocks, tick_broken, origin, dir, max_dist, false)
}

/// Ballistic voxel DDA raycast that lets rounds/shrapnel shoot cleanly through tree leaves & foliage.
pub fn raycast_voxels_ballistic(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: Option<&HashSet<[i32; 3]>>,
    origin: glam::DVec3,
    dir: glam::DVec3,
    max_dist: f64,
) -> Option<VoxelRayHit> {
    raycast_voxels_inner(view, blocks, tick_broken, origin, dir, max_dist, true)
}

fn raycast_voxels_inner(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: Option<&HashSet<[i32; 3]>>,
    origin: glam::DVec3,
    dir: glam::DVec3,
    max_dist: f64,
    skip_foliage: bool,
) -> Option<VoxelRayHit> {
    let hit_fn = if skip_foliage {
        is_block_ballistic_solid
    } else {
        is_block_solid
    };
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

    if hit_fn(view, blocks, tick_broken, vx, vy, vz) {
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
        if hit_fn(view, blocks, tick_broken, vx, vy, vz) {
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

fn classify_block_name_strength(name: &str, explosion_resistance: f32) -> BlockStrengthClass {
    match name {
        "air" | "void_air" | "cave_air" => BlockStrengthClass::Air,
        "bedrock" | "obsidian" | "barrier" | "command_block" | "reinforced_deepslate" => {
            BlockStrengthClass::Indestructible
        }
        "iron_door" | "iron_trapdoor" => BlockStrengthClass::ReinforcedConcrete,
        _ if name.contains("copper_door") || name.contains("copper_trapdoor") => {
            BlockStrengthClass::ReinforcedConcrete
        }
        _ if name.contains("fence")
            || name.contains("plank")
            || name.contains("wood")
            || name.contains("log")
            || name.contains("door") =>
        {
            BlockStrengthClass::WoodFence
        }
        _ if (name.contains("glass") || name.contains("leaves") || name.contains("tall_grass"))
            && name != "grass_block" =>
        {
            BlockStrengthClass::Fragile
        }
        "bricks"
        | "dirt"
        | "grass_block"
        | "coarse_dirt"
        | "mud"
        | "podzol"
        | "rooted_dirt"
        | "mycelium"
        | "sand"
        | "sandstone"
        | "gravel"
        | "tuff"
        | "cobbled_deepslate"
        | "cobblestone"
        | "stone_bricks"
        | "cracked_stone_bricks" => BlockStrengthClass::BrickWall,
        "iron_block" | "stone" | "deepslate" | "concrete" | "terracotta" => {
            BlockStrengthClass::ReinforcedConcrete
        }
        _ if name.ends_with("_concrete") || name.ends_with("_terracotta") => {
            BlockStrengthClass::ReinforcedConcrete
        }
        _ => {
            if explosion_resistance >= 1000.0 {
                BlockStrengthClass::Indestructible
            } else if explosion_resistance >= 10.0 {
                BlockStrengthClass::ReinforcedConcrete
            } else if explosion_resistance <= 1.0 {
                BlockStrengthClass::Fragile
            } else {
                BlockStrengthClass::BrickWall
            }
        }
    }
}

/// Returns `true` when a block name represents a full `1x1x1` visual cube that can host flush block decals
/// (rejecting fences, slabs, stairs, doors, walls, panes, bars, and other partial-block silhouettes).
pub fn is_full_cube_decal_host_name(name: &str) -> bool {
    let bare = name.rsplit_once(':').map_or(name, |(_, path)| path);
    if matches!(
        bare,
        "" | "air"
            | "void_air"
            | "cave_air"
            | "water"
            | "lava"
            | "snow"
            | "grass"
            | "short_grass"
            | "tall_grass"
            | "fern"
            | "large_fern"
            | "dead_bush"
            | "vine"
            | "ladder"
            | "lever"
            | "bell"
            | "anvil"
            | "chipped_anvil"
            | "damaged_anvil"
            | "cauldron"
            | "hopper"
            | "brewing_stand"
            | "lantern"
            | "soul_lantern"
            | "chain"
            | "iron_bars"
            | "end_rod"
            | "lightning_rod"
    ) {
        return false;
    }
    !(bare.contains("fence")
        || bare.contains("slab")
        || bare.contains("stairs")
        || bare.contains("wall")
        || bare.contains("door")
        || bare.contains("pane")
        || bare.contains("bars")
        || bare.contains("carpet")
        || bare.contains("torch")
        || bare.contains("rail")
        || bare.contains("button")
        || bare.contains("pressure_plate")
        || bare.contains("sign")
        || bare.contains("sapling")
        || bare.contains("flower")
        || bare.contains("chest")
        || bare.contains("bed")
        || bare.contains("banner")
        || bare.contains("candle")
        || bare.contains("lantern")
        || bare.contains("pot"))
}

pub fn is_full_cube_decal_host(blocks: &Blocks, state_id: BlockStateId) -> bool {
    if state_id == BlockStateId::AIR {
        return false;
    }
    blocks
        .0
        .owner(state_id)
        .is_some_and(|entry| is_full_cube_decal_host_name(entry.identifier.path()))
}

pub fn classify_block_strength(blocks: &Blocks, state_id: BlockStateId) -> BlockStrengthClass {
    if state_id == BlockStateId::AIR {
        return BlockStrengthClass::Air;
    }
    if let Some(entry) = blocks.0.owner(state_id) {
        let res = blocks.0.state(state_id).explosion_resistance;
        return classify_block_name_strength(entry.identifier.path(), res);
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

pub const MAX_RAM_STRUCTURAL_BLOCKS_PER_TICK: usize = 6;

#[derive(Debug, Clone, Default)]
pub struct VehicleRamOutcome {
    pub speed_loss_mps: f32,
    pub broken_blocks: Vec<([i32; 3], BlockStateId, BlockStrengthClass)>,
    pub structural_broken: usize,
    pub hit_structural_cap: bool,
    pub hit_hard_obstacle: bool,
}

fn is_structural_ram_strength(strength: BlockStrengthClass) -> bool {
    matches!(
        strength,
        BlockStrengthClass::WoodFence
            | BlockStrengthClass::BrickWall
            | BlockStrengthClass::ReinforcedConcrete
    )
}

fn cap_ram_swept_blocks(
    swept_blocks: &[[i32; 3]],
    strength_of: impl Fn([i32; 3]) -> BlockStrengthClass,
) -> (Vec<[i32; 3]>, bool) {
    let mut capped = Vec::with_capacity(swept_blocks.len().min(MAX_RAM_STRUCTURAL_BLOCKS_PER_TICK + 8));
    let mut seen = HashSet::with_capacity(swept_blocks.len());
    let mut structural_queued = 0_usize;
    let mut hit_structural_cap = false;

    for &pos in swept_blocks {
        if !seen.insert(pos) {
            continue;
        }
        let strength = strength_of(pos);
        match strength {
            BlockStrengthClass::Air => continue,
            BlockStrengthClass::Fragile => capped.push(pos),
            BlockStrengthClass::WoodFence
            | BlockStrengthClass::BrickWall
            | BlockStrengthClass::ReinforcedConcrete => {
                if structural_queued < MAX_RAM_STRUCTURAL_BLOCKS_PER_TICK {
                    structural_queued += 1;
                    capped.push(pos);
                } else {
                    hit_structural_cap = true;
                }
            }
            BlockStrengthClass::Indestructible => {
                capped.push(pos);
                break;
            }
        }
    }

    (capped, hit_structural_cap)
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
) -> VehicleRamOutcome {
    if swept_blocks.is_empty() || !speed_mps.is_finite() || speed_mps <= 0.1 {
        return VehicleRamOutcome::default();
    }
    let query = McrsDestructWorldQuery {
        view,
        blocks,
        tick_broken: &tick_broken.0,
    };
    let (capped_swept, mut hit_structural_cap) =
        cap_ram_swept_blocks(swept_blocks, |pos| query.strength(pos));
    if capped_swept.is_empty() {
        return VehicleRamOutcome::default();
    }
    let result = resolve_ramming(&query, journal, mass_tons, speed_mps, &capped_swept);
    let hit_hard_obstacle = result.broken_blocks.len() < capped_swept.len();
    if hit_hard_obstacle {
        hit_structural_cap = false;
    }
    let mut broken_blocks = Vec::with_capacity(result.broken_blocks.len());
    let mut structural_broken = 0_usize;
    for pos in result.broken_blocks {
        let bpos = BlockPos::new(pos[0], pos[1], pos[2]);
        let old_state = view.block(bpos).unwrap_or(BlockStateId::AIR);
        let strength = classify_block_strength(blocks, old_state);
        if is_structural_ram_strength(strength) {
            structural_broken += 1;
        }
        tick_broken.0.insert(pos);
        sets.write(BlockSetRequest {
            dimension,
            pos: bpos,
            new_state: BlockStateId::AIR,
            flags: BlockUpdateFlags::CLIENTS,
            recursion_left: 0,
        });
        broken_blocks.push((pos, old_state, strength));
    }
    VehicleRamOutcome {
        speed_loss_mps: result.speed_loss_mps,
        broken_blocks,
        structural_broken,
        hit_structural_cap,
        hit_hard_obstacle,
    }
}

type SplashPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        Option<&'static PlayerGameMode>,
        &'static Transform,
        &'static PlayerMedical,
        Option<&'static mut Velocity>,
    ),
    (With<Player>, Without<VehicleOccupant>),
>;

pub(crate) fn count_occluding_voxels(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: &HashSet<[i32; 3]>,
    from: glam::DVec3,
    to: glam::DVec3,
    max_count: u8,
) -> u8 {
    let delta = to - from;
    let total_dist = delta.length();
    if !total_dist.is_finite() || total_dist <= 0.25 {
        return 0;
    }
    let dir = delta / total_dist;
    let mut cursor = from + dir * 0.15;
    let mut remaining = total_dist - 0.15;
    let mut count = 0_u8;
    let mut last_voxel: Option<[i32; 3]> = None;

    while remaining > 0.12 && count < max_count {
        let Some(hit) = raycast_voxels_ballistic(view, blocks, Some(tick_broken), cursor, dir, remaining)
        else {
            break;
        };
        if hit.dist >= remaining - 0.12 {
            break;
        }
        if last_voxel != Some(hit.voxel) {
            count = count.saturating_add(1);
            last_voxel = Some(hit.voxel);
        }
        let step = (hit.dist + 0.35).min(remaining);
        cursor += dir * step;
        remaining -= step;
    }
    count
}

fn crater_block_hash_pct(pos: [i32; 3], seed: u64) -> u32 {
    let mut x = u64::from(pos[0] as u32).wrapping_mul(0x9E37_79B1_85EB_CA87)
        ^ u64::from(pos[1] as u32).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ u64::from(pos[2] as u32).wrapping_mul(0x1656_67B1_9E37_79F9)
        ^ seed
        ^ 0x517C_C1B7_2722_0A95;
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((x ^ (x >> 31)) % 100) as u32
}

/// Maps an original block identifier path + crater zone to its natural voxel replacement,
/// or `None` for non-convertible blocks (wood, metal, glass, bedrock).
pub fn select_crater_replacement_block_name(
    orig_name: &str,
    material: CraterSurfaceMaterial,
    pos: [i32; 3],
    seed: u64,
) -> Option<&'static str> {
    let name = orig_name.strip_prefix("minecraft:").unwrap_or(orig_name);
    let h = crater_block_hash_pct(pos, seed);
    match name {
        "grass_block" | "dirt" | "coarse_dirt" | "podzol" | "rooted_dirt" | "mud" | "mycelium" => {
            match material {
                CraterSurfaceMaterial::ScorchedCore => Some(if h < 50 {
                    "minecraft:mud"
                } else if h < 68 {
                    "minecraft:tuff"
                } else if h < 75 {
                    "minecraft:cobbled_deepslate"
                } else {
                    "minecraft:coarse_dirt"
                }),
                CraterSurfaceMaterial::ChurnedSoil => Some(if h < 53 {
                    "minecraft:coarse_dirt"
                } else if h < 88 {
                    "minecraft:dirt"
                } else {
                    "minecraft:gravel"
                }),
                CraterSurfaceMaterial::ScorchedRim => Some(if h < 45 {
                    "minecraft:dirt"
                } else if h < 68 {
                    "minecraft:podzol"
                } else if h < 85 {
                    "minecraft:rooted_dirt"
                } else {
                    "minecraft:coarse_dirt"
                }),
                CraterSurfaceMaterial::CrackedMasonry => None,
            }
        }
        "sand" | "red_sand" => match material {
            CraterSurfaceMaterial::ScorchedCore => Some(if h < 50 {
                "minecraft:coarse_dirt"
            } else {
                "minecraft:sandstone"
            }),
            CraterSurfaceMaterial::ChurnedSoil | CraterSurfaceMaterial::ScorchedRim => {
                Some(if h < 70 {
                    "minecraft:sandstone"
                } else {
                    "minecraft:gravel"
                })
            }
            CraterSurfaceMaterial::CrackedMasonry => None,
        },
        "bricks" | "stone_bricks" | "stone" | "cobblestone" | "deepslate" | "sandstone"
        | "concrete"
            if material != CraterSurfaceMaterial::ScorchedRim =>
        {
            Some(if h < 45 {
                "minecraft:cracked_stone_bricks"
            } else if h < 75 {
                "minecraft:tuff"
            } else {
                "minecraft:cobblestone"
            })
        }
        _ if name.ends_with("_concrete") && material != CraterSurfaceMaterial::ScorchedRim => {
            Some(if h < 45 {
                "minecraft:cracked_stone_bricks"
            } else if h < 75 {
                "minecraft:tuff"
            } else {
                "minecraft:cobblestone"
            })
        }
        _ => None,
    }
}

fn resolve_replacement_state(blocks: &Blocks, name: &str) -> Option<BlockStateId> {
    if let Some(id) = blocks.0.default_state(name) {
        return Some(id);
    }
    match name {
        "minecraft:mud" | "minecraft:podzol" | "minecraft:rooted_dirt" => blocks
            .0
            .default_state("minecraft:coarse_dirt")
            .or_else(|| blocks.0.default_state("minecraft:dirt")),
        "minecraft:coarse_dirt" | "minecraft:gravel" => blocks.0.default_state("minecraft:dirt"),
        "minecraft:tuff" | "minecraft:cobbled_deepslate" | "minecraft:cracked_stone_bricks" => {
            blocks
                .0
                .default_state("minecraft:cobblestone")
                .or_else(|| blocks.0.default_state("minecraft:stone"))
        }
        _ => None,
    }
}

#[derive(SystemParam)]
pub(crate) struct ExplosionAuxParams<'w, 's> {
    intel: Option<Res<'w, TacticalIntelState>>,
    catalog: Option<Res<'w, VehicleCatalog>>,
    vehicles: Query<'w, 's, (Entity, &'static mut Vehicle)>,
    seated_players: Query<'w, 's, (Entity, &'static Owner, &'static VehicleOccupant), With<Player>>,
    fuel_fires: ResMut<'w, ActiveFuelFirePatches>,
    smoke_clouds: Option<ResMut<'w, crate::vehicle_plugin::SmokeClouds>>,
    env_clock: Option<ResMut<'w, crate::net_bridge::environment::EnvironmentClock>>,
    door_integrity: Option<ResMut<'w, crate::interact_plugin::DoorIntegrityMap>>,
    acoustic_bus: Option<ResMut<'w, AiAcousticBus>>,
    blast_waves: MessageWriter<'w, BlastWaveNotification>,
}

fn nearest_corpse_blast_zone(
    corpse_pos: glam::DVec3,
    lean_dir_rad: f32,
    blast_center: glam::DVec3,
) -> BodyZone {
    let yaw = if lean_dir_rad.is_finite() {
        lean_dir_rad
    } else {
        0.0
    };
    let dir = glam::DVec3::new(f64::from(yaw.sin()), 0.0, f64::from(yaw.cos()));
    let side = glam::DVec3::new(-dir.z, 0.0, dir.x);
    let base = glam::DVec3::new(corpse_pos.x, corpse_pos.y + 0.25, corpse_pos.z);
    let candidates = [
        (BodyZone::Head, base + dir * 0.65),
        (BodyZone::Thorax, base + dir * 0.20),
        (BodyZone::Stomach, base - dir * 0.18),
        (BodyZone::LeftLeg, base - dir * 0.60 + side * 0.14),
        (BodyZone::RightLeg, base - dir * 0.60 - side * 0.14),
    ];
    candidates
        .into_iter()
        .min_by(|(_, a), (_, b)| {
            a.distance_squared(blast_center)
                .total_cmp(&b.distance_squared(blast_center))
        })
        .map_or(BodyZone::Thorax, |(zone, _)| zone)
}

fn is_blast_smoke_entry(c: &crate::vehicle_plugin::SmokeCloudEntry) -> bool {
    c.vehicle_id == 0 && (c.cloud_id & BLAST_SMOKE_CLOUD_ID_BIT) != 0
}

fn build_blast_smoke_lobes(
    center: glam::DVec3,
    blast_power: f32,
    tnt_eq_kg_override: Option<f32>,
    seed: u64,
) -> Vec<crate::vehicle_plugin::SmokeCloudEntry> {
    if !center.is_finite() || !blast_power.is_finite() || blast_power < 3.0 {
        return Vec::new();
    }
    let tnt = tnt_eq_kg_override
        .filter(|w| w.is_finite() && *w > 0.0)
        .unwrap_or(blast_power * 0.5);
    let lobe_id = |idx: u32| -> u32 {
        let mix = (seed as u32)
            ^ ((seed >> 32) as u32).wrapping_mul(0x9E37_79B9)
            ^ (center.x.to_bits() as u32).wrapping_mul(31)
            ^ (center.z.to_bits() as u32).wrapping_mul(131)
            ^ idx.wrapping_mul(0x45D9_F3B);
        BLAST_SMOKE_CLOUD_ID_BIT | (mix & 0x7FFF_FFFF)
    };

    if tnt < 5.0 {
        let s = ((tnt - 1.5) / 3.5).clamp(0.0, 1.0);
        let r0 = (4.2 + 1.8 * s).clamp(4.2, 6.5);
        let rem0 = (10.0 + 4.0 * s).clamp(10.0, 15.0);
        let mut lobes = Vec::with_capacity(2);
        lobes.push(crate::vehicle_plugin::SmokeCloudEntry {
            cloud_id: lobe_id(0),
            vehicle_id: 0,
            center: center + glam::DVec3::new(0.0, f64::from(r0) * 0.42, 0.0),
            velocity: glam::Vec3::new(0.0, 0.45, 0.0),
            radius_m: r0,
            remaining_s: rem0,
            blocks_thermal: false,
        });
        if tnt >= 2.5 || blast_power >= 4.5 {
            let angle = explosion_hash_unit(seed, 101) * std::f64::consts::TAU;
            let r1 = (4.4 + 2.1 * s).clamp(4.2, 6.5);
            let rem1 = (11.0 + 4.0 * s).clamp(10.0, 15.0);
            lobes.push(crate::vehicle_plugin::SmokeCloudEntry {
                cloud_id: lobe_id(1),
                vehicle_id: 0,
                center: center
                    + glam::DVec3::new(angle.cos() * 1.4, f64::from(r0) * 0.85, angle.sin() * 1.4),
                velocity: glam::Vec3::new(0.0, 0.45, 0.0),
                radius_m: r1,
                remaining_s: rem1,
                blocks_thermal: false,
            });
        }
        return lobes;
    }

    let base_angle = explosion_hash_unit(seed, 201) * std::f64::consts::TAU;
    let dir_x = base_angle.cos();
    let dir_z = base_angle.sin();

    // Medium-heavy ordnance (e.g. 6.4 kg BM-21 Grad rockets, 152 mm HE):
    // 2 larger composite lobes (wide dust-skirt base + tall rising plume/cap) so rapid
    // multi-rocket salvos stay expressive without saturating the 32-cloud cap.
    if tnt < 10.0 {
        let s = ((tnt - 5.0) / 5.0).clamp(0.0, 1.0);
        let base_off = 1.2 + 0.6 * f64::from(s);
        let base_r = (8.2 + 1.6 * s).clamp(8.2, 9.8);
        let base_rem = (19.0 + 4.0 * s).clamp(19.0, 23.0);
        let plume_off = 1.0 + 0.5 * f64::from(s);
        let plume_y = 7.6 + 1.6 * f64::from(s);
        let plume_r = (8.8 + 2.0 * s).clamp(8.8, 10.8);
        let plume_rem = (21.0 + 4.0 * s).clamp(21.0, 25.0);
        return vec![
            crate::vehicle_plugin::SmokeCloudEntry {
                cloud_id: lobe_id(0),
                vehicle_id: 0,
                center: center + glam::DVec3::new(dir_x * base_off, 2.8, dir_z * base_off),
                velocity: glam::Vec3::new(0.0, 0.35, 0.0),
                radius_m: base_r,
                remaining_s: base_rem,
                blocks_thermal: false,
            },
            crate::vehicle_plugin::SmokeCloudEntry {
                cloud_id: lobe_id(1),
                vehicle_id: 0,
                center: center + glam::DVec3::new(-dir_x * plume_off, plume_y, -dir_z * plume_off),
                velocity: glam::Vec3::new(0.0, 0.90, 0.0),
                radius_m: plume_r,
                remaining_s: plume_rem,
                blocks_thermal: false,
            },
        ];
    }

    // Large detonations (155 mm HE, 23 kg HIMARS GMLRS, 45 kg Shahed, tank ammo cookoff):
    // 4-5 overlapping voxel smoke lobes (2 dust-skirt + 1 dark stem + 1-2 mushroom cap).
    let scale = ((tnt.ln() - 5.0_f32.ln()) / (45.0_f32.ln() - 5.0_f32.ln())).clamp(0.0, 1.0);
    let perp_x = -dir_z;
    let perp_z = dir_x;

    let skirt_off = 3.0 + 1.5 * f64::from(scale);
    let skirt_r = (6.5 + 3.0 * scale).clamp(6.5, 9.5);
    let skirt_rem = (18.0 + 6.0 * scale).clamp(18.0, 24.0);
    let stem_r = (5.5 + 2.0 * scale).clamp(5.5, 7.5);
    let stem_rem = (20.0 + 6.0 * scale).clamp(20.0, 26.0);
    let cap_r = (7.5 + 4.0 * scale).clamp(7.5, 11.5);
    let cap_y = 9.5 + 2.0 * f64::from(scale);
    let cap_rem = (22.0 + 6.0 * scale).clamp(22.0, 28.0);
    let two_caps = tnt >= 15.0;

    let mut lobes = Vec::with_capacity(if two_caps { 5 } else { 4 });
    // 2 offset ground dust-skirt lobes.
    lobes.push(crate::vehicle_plugin::SmokeCloudEntry {
        cloud_id: lobe_id(0),
        vehicle_id: 0,
        center: center + glam::DVec3::new(dir_x * skirt_off, 2.2, dir_z * skirt_off),
        velocity: glam::Vec3::new(0.0, 0.25, 0.0),
        radius_m: skirt_r,
        remaining_s: skirt_rem,
        blocks_thermal: false,
    });
    lobes.push(crate::vehicle_plugin::SmokeCloudEntry {
        cloud_id: lobe_id(1),
        vehicle_id: 0,
        center: center + glam::DVec3::new(-dir_x * skirt_off, 2.2, -dir_z * skirt_off),
        velocity: glam::Vec3::new(0.0, 0.25, 0.0),
        radius_m: (skirt_r * 0.96).clamp(6.5, 9.5),
        remaining_s: (skirt_rem - 0.8).clamp(18.0, 24.0),
        blocks_thermal: false,
    });
    // 1 rising dark stem lobe.
    lobes.push(crate::vehicle_plugin::SmokeCloudEntry {
        cloud_id: lobe_id(2),
        vehicle_id: 0,
        center: center + glam::DVec3::new(0.0, 5.5, 0.0),
        velocity: glam::Vec3::new(0.0, 1.15, 0.0),
        radius_m: stem_r,
        remaining_s: stem_rem,
        blocks_thermal: false,
    });
    // 1-2 wide rising mushroom cap lobes.
    let cap_lat = if two_caps { 2.2 } else { 0.0 };
    lobes.push(crate::vehicle_plugin::SmokeCloudEntry {
        cloud_id: lobe_id(3),
        vehicle_id: 0,
        center: center + glam::DVec3::new(perp_x * cap_lat, cap_y, perp_z * cap_lat),
        velocity: glam::Vec3::new(0.0, 0.75, 0.0),
        radius_m: cap_r,
        remaining_s: cap_rem,
        blocks_thermal: false,
    });
    if two_caps {
        lobes.push(crate::vehicle_plugin::SmokeCloudEntry {
            cloud_id: lobe_id(4),
            vehicle_id: 0,
            center: center
                + glam::DVec3::new(-perp_x * cap_lat, (cap_y + 1.0).min(12.5), -perp_z * cap_lat),
            velocity: glam::Vec3::new(0.0, 0.75, 0.0),
            radius_m: (cap_r * 0.92).clamp(7.5, 11.5),
            remaining_s: (cap_rem - 1.0).clamp(22.0, 28.0),
            blocks_thermal: false,
        });
    }
    lobes
}

fn push_blast_smoke_lobes(
    clouds: &mut crate::vehicle_plugin::SmokeClouds,
    _env_clock: Option<&mut crate::net_bridge::environment::EnvironmentClock>,
    lobes: Vec<crate::vehicle_plugin::SmokeCloudEntry>,
) -> Vec<SmokeCloudMsg> {
    let mut emitted = Vec::with_capacity(lobes.len());
    // Only merge lobes landing practically on top of the exact same crater (<= 3.5 m) so nearby
    // MLRS rockets always keep independent smoke plumes instead of stealing/vanishing Rocket 1's smoke.
    let mut pre_existing_len = clouds.0.len();
    let mut merged_ids: Vec<u32> = Vec::with_capacity(lobes.len());

    for mut entry in lobes {
        let merge_idx = clouds
            .0
            .iter()
            .take(pre_existing_len)
            .enumerate()
            .filter(|(_, c)| {
                is_blast_smoke_entry(c)
                    && !merged_ids.contains(&c.cloud_id)
                    && c.center.is_finite()
                    && entry.center.is_finite()
                    && c.center.distance_squared(entry.center)
                        <= MAX_SAME_CRATER_MERGE_DIST_M * MAX_SAME_CRATER_MERGE_DIST_M
            })
            .min_by(|(_, a), (_, b)| {
                a.center
                    .distance_squared(entry.center)
                    .total_cmp(&b.center.distance_squared(entry.center))
            })
            .map(|(i, _)| i);
        if let Some(existing) = merge_idx.and_then(|idx| clouds.0.get_mut(idx)) {
            let r_max = existing.radius_m.max(entry.radius_m);
            let r_min = existing.radius_m.min(entry.radius_m);
            // Keep existing center and age untouched so Rocket 1's plume never teleports or re-flashes!
            existing.radius_m = (r_max.powi(3) + 0.35 * r_min.powi(3))
                .cbrt()
                .min(MAX_MERGED_BLAST_SMOKE_RADIUS_M.max(r_max));
            existing.remaining_s = (existing.remaining_s + entry.remaining_s * 0.25)
                .max(entry.remaining_s)
                .min(MAX_MERGED_BLAST_SMOKE_DURATION_S);
            merged_ids.push(existing.cloud_id);
            continue;
        }

        if clouds.0.len() >= MAX_SERVER_BLAST_SMOKE_CLOUDS {
            let evict_idx = clouds
                .0
                .iter()
                .enumerate()
                .filter(|(_, c)| is_blast_smoke_entry(c))
                .min_by(|(_, a), (_, b)| a.remaining_s.total_cmp(&b.remaining_s))
                .map(|(i, _)| i);
            let Some(idx) = evict_idx else {
                break;
            };
            clouds.0.remove(idx);
            if idx < pre_existing_len {
                pre_existing_len -= 1;
            }
        }
        while clouds.0.iter().any(|c| c.cloud_id == entry.cloud_id) {
            entry.cloud_id =
                BLAST_SMOKE_CLOUD_ID_BIT | (entry.cloud_id.wrapping_add(1) & 0x7FFF_FFFF);
        }
        emitted.push(SmokeCloudMsg {
            cloud_id: entry.cloud_id,
            vehicle_id: entry.vehicle_id,
            center: entry.center.to_array(),
            velocity: entry.velocity.to_array(),
            radius_m: entry.radius_m,
            duration_s: entry.remaining_s,
            blocks_thermal: entry.blocks_thermal,
        });
        clouds.0.push(entry);
    }
    emitted
}

fn explosion_hash_unit(seed: u64, salt: u64) -> f64 {
    let mut x = seed ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    let bits = ((x ^ (x >> 31)) >> 40) as u32;
    f64::from(bits) / f64::from(1_u32 << 24)
}

fn find_fuel_fire_surface_y(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: &HashSet<[i32; 3]>,
    bx: i32,
    center_y: f64,
    bz: i32,
) -> f64 {
    let cy = center_y.floor() as i32;
    for by in (cy.saturating_sub(8)..=cy.saturating_add(4)).rev() {
        if is_block_solid(view, blocks, Some(tick_broken), bx, by, bz)
            && !is_block_solid(view, blocks, Some(tick_broken), bx, by + 1, bz)
        {
            return f64::from(by + 1);
        }
    }
    center_y
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn process_explosions(
    mut reader: MessageReader<ExplosionRequest>,
    dimension: Single<Entity, With<Dimension>>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    all_players: Query<&Owner, With<Player>>,
    mut unseated_players: SplashPlayerQuery<'_, '_>,
    mut ragdoll_npcs: Query<&mut RagdollNpc>,
    mut player_corpses: Query<&mut PlayerCorpseEntity>,
    mut journal: ResMut<SectorRestoreJournalRes>,
    mut tick_broken: ResMut<TickBrokenBlocks>,
    mut map_atlas: Option<ResMut<MapSurfaceAtlas>>,
    mut sets: MessageWriter<BlockSetRequest>,
    mut med_damage: MessageWriter<PlayerMedicalDamageEvent>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
    mut aux: ExplosionAuxParams<'_, '_>,
) {
    let Some(blocks) = blocks else {
        reader.clear();
        return;
    };
    let Some(view) = world.get(*dimension) else {
        reader.clear();
        return;
    };
    let sessions: Vec<PlayerSession> = all_players.iter().map(|o| o.0).collect();
    let emitted_tick = aux
        .intel
        .as_deref()
        .map_or(0, TacticalIntelState::server_tick);
    let mut batched_decals = Vec::new();
    let mut fuel_fires_created = false;
    for req in reader.read() {
        let query = McrsDestructWorldQuery {
            view: &view,
            blocks: &blocks,
            tick_broken: &tick_broken.0,
        };
        let max_crater_depth = req
            .max_crater_depth_override
            .unwrap_or(req.max_crater_depth)
            .max(0);
        let res = resolve_he_explosion_with_options(
            &query,
            &mut journal.0,
            req.center.to_array(),
            req.blast_power,
            max_crater_depth,
            ExplosionOptions {
                in_dir: req.in_dir.to_array(),
                seed: req.seed,
            },
        );
        let mut dirty_bounds: Option<(i32, i32, i32, i32)> = None;
        let mut glass_break_pos: Option<glam::DVec3> = None;
        for pos in res.broken_blocks {
            tick_broken.0.insert(pos);
            let bpos = BlockPos::new(pos[0], pos[1], pos[2]);
            if glass_break_pos.is_none()
                && view
                    .block(bpos)
                    .ok()
                    .is_some_and(|st| is_shatterable_glass_state(&blocks, st))
            {
                glass_break_pos = Some(glam::DVec3::new(
                    f64::from(pos[0]) + 0.5,
                    f64::from(pos[1]) + 0.5,
                    f64::from(pos[2]) + 0.5,
                ));
            }
            if let Some(integrity) = aux.door_integrity.as_deref_mut() {
                integrity.0.remove(&bpos);
                integrity
                    .0
                    .remove(&BlockPos::new(pos[0], pos[1].saturating_sub(1), pos[2]));
            }
            dirty_bounds = Some(match dirty_bounds {
                Some((lo_x, lo_z, hi_x, hi_z)) => (
                    lo_x.min(pos[0]),
                    lo_z.min(pos[2]),
                    hi_x.max(pos[0]),
                    hi_z.max(pos[2]),
                ),
                None => (pos[0], pos[2], pos[0], pos[2]),
            });
            sets.write(BlockSetRequest {
                dimension: *dimension,
                pos: bpos,
                new_state: BlockStateId::AIR,
                flags: BlockUpdateFlags::CLIENTS,
                recursion_left: 0,
            });
        }
        if let (Some(gpos), Some(bus)) = (glass_break_pos, aux.acoustic_bus.as_deref_mut()) {
            bus.push_sound(AiSoundEvent {
                pos: gpos,
                kind: AiSoundKind::GlassBreak,
                source_team_id: None,
                source_entity: None,
                base_range_m: EXPLOSION_GLASS_BREAK_SOUND_RANGE_M,
            });
        }
        for rep in res.replaced_blocks {
            let bpos = BlockPos::new(rep.pos[0], rep.pos[1], rep.pos[2]);
            let Ok(orig_state) = view.block(bpos) else {
                continue;
            };
            if classify_block_strength(&blocks, orig_state) == BlockStrengthClass::Indestructible {
                continue;
            }
            let Some(owner) = blocks.0.owner(orig_state) else {
                continue;
            };
            let Some(target_name) = select_crater_replacement_block_name(
                owner.identifier.path(),
                rep.material,
                rep.pos,
                req.seed,
            ) else {
                continue;
            };
            let Some(new_state) = resolve_replacement_state(&blocks, target_name) else {
                continue;
            };
            if new_state == orig_state {
                continue;
            }
            journal
                .0
                .record_block(rep.pos, u32::from(orig_state.number()));
            dirty_bounds = Some(match dirty_bounds {
                Some((lo_x, lo_z, hi_x, hi_z)) => (
                    lo_x.min(rep.pos[0]),
                    lo_z.min(rep.pos[2]),
                    hi_x.max(rep.pos[0]),
                    hi_z.max(rep.pos[2]),
                ),
                None => (rep.pos[0], rep.pos[2], rep.pos[0], rep.pos[2]),
            });
            sets.write(BlockSetRequest {
                dimension: *dimension,
                pos: bpos,
                new_state,
                flags: BlockUpdateFlags::CLIENTS,
                recursion_left: 0,
            });
        }
        if let (Some(atlas), Some((lo_x, lo_z, hi_x, hi_z))) =
            (map_atlas.as_deref_mut(), dirty_bounds)
        {
            atlas.mark_dirty_rect(lo_x, lo_z, hi_x, hi_z);
        }
        for decal in res.decals {
            let host_ok = view
                .block(BlockPos::new(decal.pos[0], decal.pos[1], decal.pos[2]))
                .ok()
                .is_some_and(|st| is_full_cube_decal_host(&blocks, st));
            if !host_ok {
                continue;
            }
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

        // Apply radial HE/HEAT overpressure + fragmentation + knockback to unseated infantry
        // AFTER block destruction so freshly shattered cover opens LOS cleanly.
        if req.blast_radius_m.is_finite()
            && req.blast_radius_m > 0.0
            && req.blast_power.is_finite()
            && req.blast_power > 0.0
        {
            let outer_radius = req.blast_radius_m * 1.5;
            for (p_entity, owner, gm, tf, med, velocity_opt) in &mut unseated_players {
                if req.exclude_player == Some(p_entity)
                    || med.0.life_state == LifeState::Dead
                    || is_invulnerable_gamemode(gm)
                {
                    continue;
                }
                let downed = matches!(med.0.life_state, LifeState::Downed { .. });
                let body_top_y = tf.translation.y + if downed { 0.48 } else { 1.70 };
                let closest_y = req.center.y.clamp(tf.translation.y, body_top_y);
                let closest_body = glam::DVec3::new(tf.translation.x, closest_y, tf.translation.z);
                let los_target = glam::DVec3::new(
                    tf.translation.x,
                    tf.translation.y + if downed { 0.45 } else { 1.0 },
                    tf.translation.z,
                );
                let delta = closest_body - req.center;
                let dist = delta.length();
                if !dist.is_finite() || dist > f64::from(outer_radius) {
                    continue;
                }
                let occluding = count_occluding_voxels(
                    &view,
                    &blocks,
                    &tick_broken.0,
                    req.center,
                    los_target,
                    3,
                );
                let los_mult = match occluding {
                    0 => 1.0_f32,
                    1 | 2 => 0.25_f32,
                    _ => continue,
                };
                let factor = (1.0 - (dist as f32) / outer_radius)
                    .clamp(0.0, 1.0)
                    .powf(1.4);
                let total_dmg = req.blast_power * 68.0 * factor * los_mult;
                if total_dmg < 1.0 {
                    continue;
                }

                let horiz = glam::DVec3::new(delta.x, 0.0, delta.z);
                let horiz_dir = if horiz.length_squared() > 1e-6 {
                    horiz.normalize().as_vec3()
                } else {
                    glam::Vec3::Z
                };
                let kb_speed = (req.blast_power * 2.4 * factor * los_mult).clamp(0.0, 12.0);
                let mut impulse_mps = horiz_dir * kb_speed;
                impulse_mps.y = (kb_speed * 0.42).clamp(0.0, 5.5);
                let imp_len = impulse_mps.length();
                if imp_len > 12.0 {
                    impulse_mps *= 12.0 / imp_len;
                }
                let impulse = impulse_mps.to_array();

                // Minecraft entity motion uses blocks/tick (`m/s * 0.05`).
                let vel_bpt = bevy_math::DVec3::new(
                    f64::from(impulse[0]) * 0.05,
                    f64::from(impulse[1]) * 0.05,
                    f64::from(impulse[2]) * 0.05,
                );
                if let Some(mut vel) = velocity_opt {
                    vel.0 += vel_bpt;
                }
                let motion_pkt = ClientboundSetEntityMotion {
                    entity_id: VarInt(player_network_id(owner.0)),
                    velocity: LpVec3(vel_bpt),
                };
                send_own_entity_state(&mut packets, owner.0, &motion_pkt, "blast_knockback");

                // Distribute overpressure + fragmentation across limbs first, then vital zones,
                // so limbs record bleed/fracture before vital depletion kills the player.
                const ZONE_SHARES: [(BodyZone, f32); 6] = [
                    (BodyZone::LeftLeg, 0.09),
                    (BodyZone::RightLeg, 0.09),
                    (BodyZone::LeftArm, 0.09),
                    (BodyZone::RightArm, 0.09),
                    (BodyZone::Thorax, 0.46),
                    (BodyZone::Head, 0.18),
                ];
                let overpressure_kpa = compute_blast_overpressure_kpa(
                    req.tnt_eq_kg_override,
                    req.blast_power,
                    outer_radius,
                    dist as f32,
                    los_mult,
                );
                let direct_limb_sever = req.tnt_eq_kg_override.is_some()
                    && occluding == 0
                    && (dist as f32) <= 1.25
                    && overpressure_kpa >= 180.0
                    && total_dmg >= 85.0;
                let sever_zone = if (req.center.y - tf.translation.y) < 0.72 {
                    BodyZone::LeftLeg
                } else if (req.center.y - tf.translation.y) > 1.38 {
                    BodyZone::Head
                } else {
                    BodyZone::Thorax
                };
                for (zone, share) in ZONE_SHARES {
                    med_damage.write(PlayerMedicalDamageEvent {
                        player: p_entity,
                        hit: AnatomicalHit::default_for(zone),
                        damage: total_dmg * share,
                        cause: DamageCause::Blast,
                        caliber_mm: if direct_limb_sever && zone == sever_zone {
                            30.0
                        } else {
                            0.0
                        },
                        overpressure_kpa,
                        blast_dist_m: dist as f32,
                        impulse,
                        ballistic_wound: None,
                        shrapnel_rng_unit: None,
                    });
                }
            }

            // Apply post-mortem blast trauma and launch velocity to tracked `PlayerCorpseEntity` records.
            let all_sessions: Vec<PlayerSession> = all_players.iter().map(|o| o.0).collect();
            for mut corpse in &mut player_corpses {
                if (corpse.destroyed_zones_mask & ZONE_BIT_OBLITERATED) != 0 {
                    continue;
                }
                let corpse_pos = glam::DVec3::new(corpse.pos.x, corpse.pos.y, corpse.pos.z);
                let torso = glam::DVec3::new(corpse.pos.x, corpse.pos.y + 0.45, corpse.pos.z);
                let delta = torso - req.center;
                let dist = delta.length();
                if !dist.is_finite() || dist > f64::from(outer_radius) {
                    continue;
                }
                let occluding =
                    count_occluding_voxels(&view, &blocks, &tick_broken.0, req.center, torso, 3);
                let los_mult = match occluding {
                    0 => 1.0_f32,
                    1 | 2 => 0.25_f32,
                    _ => continue,
                };
                let factor = (1.0 - (dist as f32) / outer_radius)
                    .clamp(0.0, 1.0)
                    .powf(1.4);
                let overpressure_kpa = compute_blast_overpressure_kpa(
                    req.tnt_eq_kg_override,
                    req.blast_power,
                    outer_radius,
                    dist as f32,
                    los_mult,
                );
                let horiz = glam::DVec3::new(delta.x, 0.0, delta.z);
                let horiz_dir = if horiz.length_squared() > 1e-6 {
                    horiz.normalize().as_vec3()
                } else {
                    glam::Vec3::Z
                };
                let launch_horiz = (req.blast_power * 2.2 * factor * los_mult).clamp(0.0, 18.0);
                let launch_up = (req.blast_power * 0.95 * factor * los_mult).clamp(0.0, 7.5);
                let launch_vel = horiz_dir * launch_horiz + glam::Vec3::Y * launch_up;
                if launch_vel.is_finite() && launch_vel.length_squared() > 1e-4 {
                    let next_vel = corpse.velocity + launch_vel;
                    let len = next_vel.length();
                    corpse.velocity = if !next_vel.is_finite() {
                        glam::Vec3::ZERO
                    } else if len > 22.0 {
                        next_vel * (22.0 / len)
                    } else {
                        next_vel
                    };
                }
                let imp = if launch_vel.is_finite() {
                    launch_vel.to_array()
                } else {
                    [0.0; 3]
                };
                let nearest_zone =
                    nearest_corpse_blast_zone(corpse_pos, corpse.lean_dir_rad, req.center);
                let upd = apply_postmortem_corpse_damage(
                    &mut corpse,
                    nearest_zone,
                    6.0,
                    DamageCause::Blast,
                    0.0,
                    overpressure_kpa,
                    dist as f32,
                    imp,
                )
                .or_else(|| apply_corpse_kinetic_impulse(&mut corpse, imp));
                if let Some(upd) = upd {
                    broadcast_sector0(
                        &mut packets,
                        all_sessions.iter().copied(),
                        &ServerMessage::CorpsePostMortemUpdate(upd),
                    );
                }
            }

            // Apply HE / HEAT blast splash to living ragdoll NPCs and non-obliterated corpses with voxel LOS occlusion.
            for mut npc in &mut ragdoll_npcs {
                if npc.is_obliterated() {
                    continue;
                }
                let torso_y = if matches!(
                    npc.posture,
                    sector0_protocol::messages::NpcPosture::Standing
                        | sector0_protocol::messages::NpcPosture::Leaning
                ) {
                    1.0
                } else {
                    0.45
                };
                let torso = glam::DVec3::new(npc.pos.x, npc.pos.y + torso_y, npc.pos.z);
                if (torso - req.center).length() > f64::from(outer_radius) {
                    continue;
                }
                let occluding =
                    count_occluding_voxels(&view, &blocks, &tick_broken.0, req.center, torso, 3);
                apply_blast_splash_to_npc_with_tnt(
                    &mut npc,
                    req.center,
                    req.blast_radius_m,
                    req.blast_power,
                    occluding,
                    req.tnt_eq_kg_override,
                );
            }
        }

        if let Some(tnt_eq_kg) = req.tnt_eq_kg_override.filter(|w| w.is_finite() && *w > 0.0) {
            if req.center.is_finite() {
                let max_radius_m = explosion_blast_max_radius_m(tnt_eq_kg);
                broadcast_sector0(
                    &mut packets,
                    sessions.iter().copied(),
                    &ServerMessage::BlastWaveEvent(BlastWaveEventMsg {
                        origin: req.center.to_array(),
                        tnt_eq_kg,
                        dir: [0.0, 1.0, 0.0],
                        directivity: 0.0,
                        source_kind: req.blast_source_kind,
                        max_radius_m,
                        emitted_tick,
                    }),
                );
                aux.blast_waves.write(BlastWaveNotification {
                    origin: req.center,
                    tnt_eq_kg,
                    dir: glam::Vec3::Y,
                    directivity: 0.0,
                    source_kind: req.blast_source_kind,
                    max_radius_m,
                });
            }

            if (tnt_eq_kg >= 5.0 || req.overpressure_plate_max_mm > 0.0)
                && req.blast_radius_m.is_finite()
                && req.blast_radius_m > 0.0
                && let Some(catalog) = aux.catalog.as_deref()
            {
                let broadphase = f64::from(req.blast_radius_m) + 12.0;
                for (veh_entity, mut v) in &mut aux.vehicles {
                    if !v.chassis.pos.is_finite()
                        || (v.chassis.pos - req.center).length() > broadphase
                    {
                        continue;
                    }
                    let Some(spec) = catalog.get(&v.spec_id) else {
                        continue;
                    };
                    let Some(geo) = catalog.geo(&v.spec_id) else {
                        continue;
                    };
                    let bones = compute_vehicle_bones(geo, spec, &v);
                    let veh_target = v.chassis.pos + glam::DVec3::new(0.0, 1.2, 0.0);
                    let occluding = count_occluding_voxels(
                        &view,
                        &blocks,
                        &tick_broken.0,
                        req.center,
                        veh_target,
                        3,
                    );
                    let los_mult = match occluding {
                        0 => 1.0_f32,
                        1 => 0.35_f32,
                        _ => 0.0_f32,
                    };
                    if los_mult <= 0.0 {
                        continue;
                    }
                    let was_on_fire = v.damage.fuel_fire_active;
                    let outcome = resolve_vehicle_blast_splash_with_los(
                        spec,
                        &bones,
                        &mut v.damage,
                        req.center,
                        tnt_eq_kg,
                        req.blast_radius_m,
                        req.overpressure_plate_max_mm,
                        req.overpressure_reach_m,
                        los_mult,
                    );
                    if outcome.overpressure_kpa >= 40.0
                        && let Some(deco_cubes) = catalog.deco_cubes(&v.spec_id)
                    {
                        let deco_bits = collect_blast_deco_bits(
                            deco_cubes,
                            v.destroyed_deco_mask,
                            &bones,
                            req.center,
                            (req.blast_radius_m * 0.6).min(7.5),
                        );
                        v.destroyed_deco_mask |= deco_bits;
                    }
                    if !outcome.era_depleted_plates.is_empty() {
                        broadcast_sector0(
                            &mut packets,
                            sessions.iter().copied(),
                            &ServerMessage::VehicleCue(VehicleCueMsg {
                                vehicle_id: v.id,
                                kind: VehicleCueKind::EraDetonate,
                                pos: req.center.to_array(),
                                intensity: 1.0,
                            }),
                        );
                    }
                    let victim_sessions: Vec<PlayerSession> = aux
                        .seated_players
                        .iter()
                        .filter(|(_, _, occ)| occ.vehicle_entity == veh_entity)
                        .map(|(_, o, _)| o.0)
                        .collect();
                    if outcome.track_broken_now {
                        broadcast_sector0(
                            &mut packets,
                            sessions.iter().copied(),
                            &ServerMessage::VehicleCue(VehicleCueMsg {
                                vehicle_id: v.id,
                                kind: VehicleCueKind::TrackSnap,
                                pos: req.center.to_array(),
                                intensity: 1.0,
                            }),
                        );
                        for &vs in &victim_sessions {
                            send_sector0_to_player(
                                &mut packets,
                                vs,
                                &ServerMessage::VehicleCue(VehicleCueMsg {
                                    vehicle_id: v.id,
                                    kind: VehicleCueKind::CrewVoice(CrewVoiceKind::TrackBroken),
                                    pos: v.chassis.pos.to_array(),
                                    intensity: 1.0,
                                }),
                            );
                        }
                    }
                    if outcome.barrel_damaged_now {
                        for &vs in &victim_sessions {
                            send_sector0_to_player(
                                &mut packets,
                                vs,
                                &ServerMessage::VehicleCue(VehicleCueMsg {
                                    vehicle_id: v.id,
                                    kind: VehicleCueKind::CrewVoice(CrewVoiceKind::BarrelDamaged),
                                    pos: v.chassis.pos.to_array(),
                                    intensity: 1.0,
                                }),
                            );
                        }
                    }
                    if !was_on_fire && v.damage.fuel_fire_active {
                        for &vs in &victim_sessions {
                            send_sector0_to_player(
                                &mut packets,
                                vs,
                                &ServerMessage::VehicleCue(VehicleCueMsg {
                                    vehicle_id: v.id,
                                    kind: VehicleCueKind::CrewVoice(CrewVoiceKind::FireAlert),
                                    pos: v.chassis.pos.to_array(),
                                    intensity: 1.0,
                                }),
                            );
                        }
                    }
                    if outcome.catastrophic_detonation {
                        detach_vehicle_turret(&mut v, catalog, &mut packets, &sessions, req.seed);
                    }

                    let hull_kill = outcome.overpressure_kill
                        || outcome.thin_armor_breached
                        || outcome.catastrophic_detonation;
                    if hull_kill || !outcome.exposed_seat_damage.is_empty() {
                        let delta = v.chassis.pos - req.center;
                        let horiz = glam::DVec3::new(delta.x, 0.0, delta.z);
                        let dir = if horiz.length_squared() > 1e-6 {
                            horiz.normalize().as_vec3()
                        } else {
                            glam::Vec3::Y
                        };
                        let impulse = (dir * 4.0 + glam::Vec3::Y * 3.0).to_array();
                        for (p_entity, _, occ) in &aux.seated_players {
                            if occ.vehicle_entity != veh_entity {
                                continue;
                            }
                            let seat_is_enclosed = spec
                                .seats
                                .iter()
                                .find(|s| s.id == occ.seat_id)
                                .is_none_or(|s| s.is_enclosed);
                            let dmg = if hull_kill {
                                outcome.crew_blast_damage.max(250.0)
                            } else if !seat_is_enclosed {
                                outcome
                                    .exposed_seat_damage
                                    .iter()
                                    .find(|(id, _)| *id == occ.seat_id)
                                    .map_or(0.0, |(_, d)| *d)
                            } else {
                                0.0
                            };
                            if dmg > 0.0 {
                                let dist_m = (v.chassis.pos - req.center).length() as f32;
                                let overpressure_kpa = if outcome.catastrophic_detonation {
                                    outcome.overpressure_kpa.max(700.0)
                                } else {
                                    outcome.overpressure_kpa
                                };
                                let blast_dist_m = if outcome.catastrophic_detonation {
                                    1.0
                                } else {
                                    dist_m
                                };
                                med_damage.write(PlayerMedicalDamageEvent {
                                    player: p_entity,
                                    hit: AnatomicalHit::default_for(BodyZone::Thorax),
                                    damage: dmg,
                                    cause: DamageCause::Blast,
                                    caliber_mm: 0.0,
                                    overpressure_kpa,
                                    blast_dist_m,
                                    impulse,
                                    ballistic_wound: None,
                                    shrapnel_rng_unit: None,
                                });
                            }
                        }
                    }
                }
            }
        }

        // Heavy UAV warhead / ordnance / shell / grenade detonations leave a multi-lobe
        // volumetric blast-smoke column that clients render and bullets/blasts can carve.
        if req.center.is_finite()
            && req.blast_power.is_finite()
            && req.blast_power >= 3.0
            && let Some(clouds) = aux.smoke_clouds.as_deref_mut()
        {
            let smoke_tnt = req
                .smoke_tnt_kg
                .filter(|w| w.is_finite() && *w > 0.0)
                .or(req.tnt_eq_kg_override);
            let lobes = build_blast_smoke_lobes(
                req.center,
                req.blast_power,
                smoke_tnt,
                req.seed,
            );
            for msg in push_blast_smoke_lobes(clouds, aux.env_clock.as_deref_mut(), lobes) {
                broadcast_sector0(
                    &mut packets,
                    sessions.iter().copied(),
                    &ServerMessage::SmokeCloud(msg),
                );
            }
        }

        if req.spawn_fuel_fire_count > 0 && req.center.is_finite() {
            let count = usize::from(req.spawn_fuel_fire_count).min(MAX_FUEL_FIRE_PATCHES);
            for i in 0..count {
                let salt = (i as u64).wrapping_add(1);
                let jitter_a = explosion_hash_unit(req.seed, salt * 3 + 1);
                let jitter_r = explosion_hash_unit(req.seed, salt * 3 + 2);
                let jitter_rad = explosion_hash_unit(req.seed, salt * 3 + 3) as f32;
                let angle =
                    (i as f64 / count as f64) * std::f64::consts::TAU + (jitter_a - 0.5) * 0.65;
                let dist = 3.5 + jitter_r * 4.0;
                let px = req.center.x + dist * angle.cos();
                let pz = req.center.z + dist * angle.sin();
                let py = find_fuel_fire_surface_y(
                    &view,
                    &blocks,
                    &tick_broken.0,
                    px.floor() as i32,
                    req.center.y,
                    pz.floor() as i32,
                );
                let id = aux.fuel_fires.alloc_id();
                aux.fuel_fires.push_patch(FuelFirePatch {
                    id,
                    pos: glam::DVec3::new(px, py, pz),
                    radius_m: DEFAULT_FUEL_FIRE_RADIUS_M + jitter_rad * 0.35,
                    remaining_s: DEFAULT_FUEL_FIRE_DURATION_S,
                    dps: DEFAULT_FUEL_FIRE_DPS,
                });
                fuel_fires_created = true;
            }
        }
    }
    if fuel_fires_created {
        broadcast_sector0(
            &mut packets,
            sessions.iter().copied(),
            &ServerMessage::FuelFirePatchSync(aux.fuel_fires.to_sync_msg()),
        );
    }
    if !batched_decals.is_empty() {
        for chunk in batched_decals.chunks(sector0_protocol::limits::MAX_DECAL_BATCH) {
            broadcast_sector0(
                &mut packets,
                all_players.iter().map(|o| o.0),
                &ServerMessage::BlockDecalBatch(BlockDecalBatchMsg {
                    decals: chunk.to_vec(),
                }),
            );
        }
    }
}

type FuelFirePlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        Option<&'static PlayerGameMode>,
        &'static Transform,
        &'static PlayerMedical,
        Option<&'static VehicleOccupant>,
    ),
    With<Player>,
>;

pub(crate) fn step_fuel_fire_patches(
    mut fuel_fires: ResMut<ActiveFuelFirePatches>,
    catalog: Option<Res<VehicleCatalog>>,
    vehicles: Query<&Vehicle>,
    players: FuelFirePlayerQuery<'_, '_>,
    mut ragdoll_npcs: Query<&mut RagdollNpc>,
    mut med_damage: MessageWriter<PlayerMedicalDamageEvent>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    if fuel_fires.patches.is_empty() {
        fuel_fires.just_spawned_ids.clear();
        return;
    }

    let dt = FUEL_FIRE_TICK_DT_S;
    let just_spawned = std::mem::take(&mut fuel_fires.just_spawned_ids);

    // Apply DoT (14 DPS default) to exposed players and living NPCs standing inside active patches.
    // Enclosed vehicle occupants (`seat.is_enclosed == true`) are strictly immune.
    for (p_entity, _, gm, tf, med, occ) in &players {
        if med.0.life_state == LifeState::Dead || is_invulnerable_gamemode(gm) {
            continue;
        }
        let is_enclosed = occ.is_some_and(|o| {
            let spec_id = vehicles
                .iter()
                .find(|v| v.id == o.vehicle_id)
                .map(|v| v.spec_id.as_str());
            let spec = spec_id.and_then(|id| catalog.as_deref()?.get(id));
            spec.and_then(|s| s.seats.iter().find(|sd| sd.id == o.seat_id))
                .is_none_or(|sd| sd.is_enclosed)
        });
        if is_enclosed {
            continue;
        }
        let mut max_dps = 0.0_f32;
        for patch in &fuel_fires.patches {
            if just_spawned.contains(&patch.id) {
                continue;
            }
            let dx = tf.translation.x - patch.pos.x;
            let dz = tf.translation.z - patch.pos.z;
            let dy = (tf.translation.y - patch.pos.y).abs();
            let r = f64::from(patch.radius_m);
            if dx * dx + dz * dz <= r * r && dy <= 1.8 {
                max_dps = max_dps.max(patch.dps);
            }
        }
        if max_dps > 0.0 {
            med_damage.write(PlayerMedicalDamageEvent::simple(
                p_entity,
                BodyZone::Thorax,
                max_dps * dt,
                DamageCause::Fire,
                [0.0; 3],
            ));
        }
    }

    for mut npc in &mut ragdoll_npcs {
        if npc.is_dead() {
            continue;
        }
        let mut max_dps = 0.0_f32;
        for patch in &fuel_fires.patches {
            if just_spawned.contains(&patch.id) {
                continue;
            }
            let dx = npc.pos.x - patch.pos.x;
            let dz = npc.pos.z - patch.pos.z;
            let dy = (npc.pos.y - patch.pos.y).abs();
            let r = f64::from(patch.radius_m);
            if dx * dx + dz * dz <= r * r && dy <= 1.8 {
                max_dps = max_dps.max(patch.dps);
            }
        }
        if max_dps > 0.0 {
            let outcome = apply_anatomical_damage(
                &mut npc.medical,
                AnatomicalHit::default_for(BodyZone::Thorax),
                max_dps * dt,
                DamageCause::Fire,
                0.0,
                0.0,
                100.0,
                0.5,
            );
            npc.sync_posture_from_medical();
            if outcome.life_state == LifeState::Dead {
                npc.corpse_age_s = 0.0;
            }
        }
    }

    let before_len = fuel_fires.patches.len();
    for patch in &mut fuel_fires.patches {
        if !just_spawned.contains(&patch.id) {
            patch.remaining_s -= dt;
        }
    }
    fuel_fires.patches.retain(|p| p.remaining_s > 1e-4);

    if fuel_fires.patches.len() != before_len {
        broadcast_sector0(
            &mut packets,
            players.iter().map(|(_, o, _, _, _, _)| o.0),
            &ServerMessage::FuelFirePatchSync(fuel_fires.to_sync_msg()),
        );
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
    restore_sector_blocks_inner(
        dimension,
        blocks,
        journal,
        tick_broken,
        None,
        sets,
        max_blocks,
    )
}

fn restore_sector_blocks_inner(
    dimension: Entity,
    blocks: &Blocks,
    journal: &mut SectorRestoreJournal,
    tick_broken: &mut TickBrokenBlocks,
    map_atlas: Option<&mut MapSurfaceAtlas>,
    sets: &mut MessageWriter<BlockSetRequest>,
    max_blocks: usize,
) -> usize {
    let state_count = blocks.0.state_count();
    let batch = journal.drain_batch(max_blocks);
    let count = batch.len();
    let mut dirty_bounds: Option<(i32, i32, i32, i32)> = None;
    for (pos, raw_id) in batch {
        let Ok(num) = u16::try_from(raw_id) else {
            continue;
        };
        let Some(state) = BlockStateId::checked(num, state_count) else {
            continue;
        };
        tick_broken.0.remove(&pos);
        dirty_bounds = Some(match dirty_bounds {
            Some((lo_x, lo_z, hi_x, hi_z)) => (
                lo_x.min(pos[0]),
                lo_z.min(pos[2]),
                hi_x.max(pos[0]),
                hi_z.max(pos[2]),
            ),
            None => (pos[0], pos[2], pos[0], pos[2]),
        });
        sets.write(BlockSetRequest {
            dimension,
            pos: BlockPos::new(pos[0], pos[1], pos[2]),
            new_state: state,
            flags: BlockUpdateFlags::CLIENTS,
            recursion_left: 0,
        });
    }
    if let (Some(atlas), Some((lo_x, lo_z, hi_x, hi_z))) = (map_atlas, dirty_bounds) {
        atlas.mark_dirty_rect(lo_x, lo_z, hi_x, hi_z);
    }
    count
}

pub(crate) fn step_pending_sector_reset(
    dimension: Single<Entity, With<Dimension>>,
    blocks: Option<Res<Blocks>>,
    mut pending: ResMut<PendingSectorReset>,
    mut journal: ResMut<SectorRestoreJournalRes>,
    mut tick_broken: ResMut<TickBrokenBlocks>,
    mut map_atlas: Option<ResMut<MapSurfaceAtlas>>,
    mut sets: MessageWriter<BlockSetRequest>,
) {
    if !pending.active {
        return;
    }
    if journal.0.is_empty() {
        pending.active = false;
        return;
    }
    let Some(blocks) = blocks.as_deref() else {
        return;
    };
    let restored = restore_sector_blocks_inner(
        *dimension,
        blocks,
        &mut journal.0,
        &mut tick_broken,
        map_atlas.as_deref_mut(),
        &mut sets,
        SECTOR_RESET_BATCH_SIZE,
    );
    pending.restored_total = pending.restored_total.saturating_add(restored);
    if journal.0.is_empty() || restored == 0 {
        pending.active = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector0_destruct::CraterSurfaceMaterial;

    #[test]
    fn crater_replacement_block_mapping_respects_material_and_keeps_rim_mostly_non_mud() {
        let core_allowed = [
            "minecraft:mud",
            "minecraft:tuff",
            "minecraft:cobbled_deepslate",
            "minecraft:coarse_dirt",
        ];
        for i in 0..32 {
            let picked = select_crater_replacement_block_name(
                "grass_block",
                CraterSurfaceMaterial::ScorchedCore,
                [i, -63, i * 3],
                77,
            )
            .expect("grass_block + ScorchedCore must produce replacement");
            assert!(
                core_allowed.contains(&picked),
                "unexpected ScorchedCore block {picked}"
            );
        }

        let mut non_mud_rim = 0usize;
        let rim_allowed = [
            "minecraft:dirt",
            "minecraft:podzol",
            "minecraft:rooted_dirt",
            "minecraft:coarse_dirt",
        ];
        for x in 0..8 {
            for z in 0..8 {
                let picked = select_crater_replacement_block_name(
                    "grass_block",
                    CraterSurfaceMaterial::ScorchedRim,
                    [x, -61, z],
                    99,
                )
                .expect("grass_block + ScorchedRim must produce replacement");
                assert!(
                    rim_allowed.contains(&picked),
                    "unexpected rim block {picked}"
                );
                if matches!(
                    picked,
                    "minecraft:dirt" | "minecraft:podzol" | "minecraft:rooted_dirt"
                ) {
                    non_mud_rim += 1;
                }
            }
        }
        assert!(
            non_mud_rim >= 48,
            "ScorchedRim must keep >= 75% (48/64) non-MudCrater blocks, got {non_mud_rim}/64"
        );

        let masonry_allowed = [
            "minecraft:cracked_stone_bricks",
            "minecraft:cobblestone",
            "minecraft:tuff",
        ];
        for i in 0..24 {
            let picked = select_crater_replacement_block_name(
                "bricks",
                CraterSurfaceMaterial::CrackedMasonry,
                [i, 65, -i],
                13,
            )
            .expect("bricks + CrackedMasonry must produce replacement");
            assert!(
                masonry_allowed.contains(&picked),
                "unexpected masonry block {picked}"
            );
        }

        for untouched in ["oak_planks", "iron_block", "bedrock"] {
            for mat in [
                CraterSurfaceMaterial::ScorchedCore,
                CraterSurfaceMaterial::ChurnedSoil,
                CraterSurfaceMaterial::ScorchedRim,
                CraterSurfaceMaterial::CrackedMasonry,
            ] {
                assert_eq!(
                    select_crater_replacement_block_name(untouched, mat, [1, 2, 3], 5),
                    None,
                    "{untouched} + {mat:?} must return None"
                );
            }
        }
    }

    #[test]
    fn crater_replacement_blocks_retain_soil_brick_wall_strength_class() {
        for soil in [
            "mud",
            "podzol",
            "rooted_dirt",
            "mycelium",
            "coarse_dirt",
            "dirt",
            "gravel",
            "tuff",
            "cobbled_deepslate",
            "cracked_stone_bricks",
            "sandstone",
        ] {
            assert_eq!(
                classify_block_name_strength(soil, 0.5),
                BlockStrengthClass::BrickWall,
                "{soil} must keep BrickWall strength so overlapping craters never over-excavate"
            );
        }
        assert_eq!(
            classify_block_name_strength("bedrock", 3600000.0),
            BlockStrengthClass::Indestructible
        );
        assert_eq!(
            classify_block_name_strength("glass", 0.3),
            BlockStrengthClass::Fragile
        );
    }

    #[test]
    fn full_cube_decal_host_rejects_fences_slabs_stairs_and_keeps_solid_blocks() {
        for partial in [
            "oak_fence",
            "spruce_fence_gate",
            "cobblestone_wall",
            "stone_brick_slab",
            "oak_stairs",
            "iron_bars",
            "glass_pane",
            "oak_door",
            "oak_trapdoor",
            "snow",
            "short_grass",
        ] {
            assert!(
                !is_full_cube_decal_host_name(partial),
                "non-full block {partial} must not host floating 1x1 block decals"
            );
        }
        for full in [
            "grass_block",
            "dirt",
            "coarse_dirt",
            "mud",
            "stone",
            "bricks",
            "iron_block",
            "oak_planks",
            "cobbled_deepslate",
            "snow_block",
        ] {
            assert!(
                is_full_cube_decal_host_name(full),
                "full cube block {full} must host flush block decals"
            );
        }
    }

    #[test]
    fn metal_doors_and_trapdoors_classify_as_reinforced_concrete_while_wood_stays_wood_fence() {
        for metal in [
            "iron_door",
            "iron_trapdoor",
            "copper_door",
            "exposed_copper_door",
            "weathered_copper_trapdoor",
            "waxed_oxidized_copper_door",
        ] {
            assert_eq!(
                classify_block_name_strength(metal, 5.0),
                BlockStrengthClass::ReinforcedConcrete,
                "{metal} must classify as ReinforcedConcrete before generic door branch"
            );
        }
        for wood in ["oak_door", "spruce_door", "oak_trapdoor", "oak_fence_gate"] {
            assert_eq!(
                classify_block_name_strength(wood, 3.0),
                BlockStrengthClass::WoodFence,
                "{wood} must remain WoodFence"
            );
        }
    }

    #[test]
    fn colored_concrete_and_terracotta_classify_as_reinforced_concrete_and_ram_cap_limits_structural_blocks() {
        for block in [
            "concrete",
            "white_concrete",
            "gray_concrete",
            "light_gray_concrete",
            "terracotta",
            "red_terracotta",
            "white_glazed_terracotta",
        ] {
            assert_eq!(
                classify_block_name_strength(block, 1.8),
                BlockStrengthClass::ReinforcedConcrete,
                "{block} must classify as ReinforcedConcrete"
            );
        }
        assert_eq!(
            classify_block_name_strength("white_concrete_powder", 0.5),
            BlockStrengthClass::Fragile,
            "concrete powder must not be promoted to ReinforcedConcrete"
        );

        let swept: Vec<[i32; 3]> = (0..12).map(|i| [i, 64, 0]).collect();
        let (capped, hit_cap) = cap_ram_swept_blocks(&swept, |pos| {
            if pos[0] < 2 {
                BlockStrengthClass::Fragile
            } else {
                BlockStrengthClass::BrickWall
            }
        });
        assert!(hit_cap, "10 brick blocks must trigger structural ram cap");
        assert_eq!(
            capped.len(),
            2 + MAX_RAM_STRUCTURAL_BLOCKS_PER_TICK,
            "fragile blocks pass freely while structural blocks cap at 6 per tick"
        );
    }

    #[test]
    fn nearest_corpse_blast_zone_picks_closest_anatomical_region() {
        let pos = glam::DVec3::new(10.0, 64.0, 20.0);
        // Facing +X (yaw = PI/2 -> dir = (1, 0, 0), side = (0, 0, 1)).
        let yaw = std::f32::consts::FRAC_PI_2;
        assert_eq!(
            nearest_corpse_blast_zone(pos, yaw, glam::DVec3::new(11.5, 64.25, 20.0)),
            BodyZone::Head
        );
        assert_eq!(
            nearest_corpse_blast_zone(pos, yaw, glam::DVec3::new(10.22, 64.25, 20.0)),
            BodyZone::Thorax
        );
        assert_eq!(
            nearest_corpse_blast_zone(pos, yaw, glam::DVec3::new(9.80, 64.25, 20.0)),
            BodyZone::Stomach
        );
        assert_eq!(
            nearest_corpse_blast_zone(pos, yaw, glam::DVec3::new(8.8, 64.25, 20.5)),
            BodyZone::LeftLeg
        );
        assert_eq!(
            nearest_corpse_blast_zone(pos, yaw, glam::DVec3::new(8.8, 64.25, 19.5)),
            BodyZone::RightLeg
        );
    }

    #[test]
    fn shahed_and_medium_blast_smoke_lobes_and_cap_eviction() {
        let center = glam::DVec3::new(100.0, 64.0, -40.0);

        // Shahed (45 kg TNT): 4-5 overlapping lobes (2 dust-skirt + 1 stem + 2 cap).
        let shahed = build_blast_smoke_lobes(center, 14.5, Some(45.0), 42);
        assert!(
            (4..=5).contains(&shahed.len()),
            "Shahed must spawn 4-5 smoke lobes, got {}",
            shahed.len()
        );
        assert_eq!(shahed.len(), 5);
        for lobe in &shahed {
            assert_ne!(lobe.cloud_id & 0x8000_0000, 0);
            assert_eq!(lobe.vehicle_id, 0);
            assert!(!lobe.blocks_thermal);
        }
        // 2 ground dust-skirt lobes.
        for skirt in &shahed[0..2] {
            let horiz = (skirt.center - center).with_y(0.0).length();
            assert!((3.0..=4.51).contains(&horiz), "skirt horiz={horiz}");
            assert!(((skirt.center.y - center.y) - 2.2).abs() < 1e-4);
            assert!((6.5..=9.5).contains(&skirt.radius_m));
            assert!((18.0..=24.0).contains(&skirt.remaining_s));
            assert!((skirt.velocity.y - 0.25).abs() < 1e-4);
        }
        // 1 rising dark stem lobe.
        let stem = &shahed[2];
        assert!(((stem.center.y - center.y) - 5.5).abs() < 1e-4);
        assert!((5.5..=7.5).contains(&stem.radius_m));
        assert!((20.0..=26.0).contains(&stem.remaining_s));
        assert!((stem.velocity.y - 1.15).abs() < 1e-4);
        // 2 wide rising mushroom cap lobes.
        for cap in &shahed[3..5] {
            let dy = cap.center.y - center.y;
            assert!((9.5..=12.5).contains(&dy), "cap dy={dy}");
            assert!((7.5..=11.5).contains(&cap.radius_m));
            assert!((22.0..=28.0).contains(&cap.remaining_s));
            assert!((cap.velocity.y - 0.75).abs() < 1e-4);
        }

        // Medium blast (tnt < 5.0): 1-2 overlapping clouds.
        let med = build_blast_smoke_lobes(center, 3.5, None, 7);
        assert!((1..=2).contains(&med.len()));
        for lobe in &med {
            assert!((4.2..=6.5).contains(&lobe.radius_m));
            assert!((10.0..=15.0).contains(&lobe.remaining_s));
            assert!((lobe.velocity.y - 0.45).abs() < 1e-4);
        }

        // Below threshold blast_power < 3.0 produces no blast smoke.
        assert!(build_blast_smoke_lobes(center, 2.5, Some(1.0), 1).is_empty());

        // Cap enforcement at 32: evicts oldest non-vehicle blast clouds, preserves vehicle clouds,
        // and keeps every cloud_id unique.
        let mut clouds = crate::vehicle_plugin::SmokeClouds(vec![
            crate::vehicle_plugin::SmokeCloudEntry {
                cloud_id: 1,
                vehicle_id: 7,
                center,
                velocity: glam::Vec3::ZERO,
                radius_m: 6.5,
                remaining_s: 12.0,
                blocks_thermal: true,
            },
            crate::vehicle_plugin::SmokeCloudEntry {
                cloud_id: 2,
                vehicle_id: 7,
                center,
                velocity: glam::Vec3::ZERO,
                radius_m: 6.5,
                remaining_s: 12.0,
                blocks_thermal: true,
            },
        ]);
        for i in 0..11_u64 {
            let lobes = build_blast_smoke_lobes(
                center + glam::DVec3::new(i as f64 * 45.0, 0.0, 0.0),
                14.5,
                Some(45.0),
                100 + i,
            );
            let msgs = push_blast_smoke_lobes(&mut clouds, None, lobes);
            assert_eq!(msgs.len(), 5);
            if i == 7 {
                // 8 separate MLRS/Shahed impacts (40 blast lobes + 2 vehicle clouds) must coexist without stealing.
                assert_eq!(clouds.0.len(), 42);
            }
        }
        assert_eq!(clouds.0.len(), MAX_SERVER_BLAST_SMOKE_CLOUDS);
        assert_eq!(
            clouds.0.iter().filter(|c| c.vehicle_id == 7).count(),
            2,
            "vehicle defensive smoke must never be evicted by blast smoke"
        );
        let unique_ids: HashSet<u32> = clouds.0.iter().map(|c| c.cloud_id).collect();
        assert_eq!(unique_ids.len(), clouds.0.len());
    }

    #[test]
    fn mlrs_smoke_tnt_kg_sizes_grad_two_lobes_and_himars_five_lobes() {
        let center = glam::DVec3::new(12.0, 64.0, -18.0);
        let req_default = ExplosionRequest::default();
        assert_eq!(req_default.smoke_tnt_kg, None);
        assert_eq!(req_default.tnt_eq_kg_override, None);

        // BM-21 Grad (6.4 kg TNT, blast_power = 8.84): 2 larger expressive composite lobes
        // (wide dust-skirt base + tall rising plume/cap).
        let grad_req = ExplosionRequest {
            center,
            blast_power: 8.84,
            smoke_tnt_kg: Some(6.4),
            seed: 122,
            ..Default::default()
        };
        let grad_tnt = grad_req
            .smoke_tnt_kg
            .filter(|w| w.is_finite() && *w > 0.0)
            .or(grad_req.tnt_eq_kg_override);
        let grad_lobes =
            build_blast_smoke_lobes(center, grad_req.blast_power, grad_tnt, grad_req.seed);
        assert_eq!(
            grad_lobes.len(),
            2,
            "6.4 kg Grad rocket must emit 2 larger composite blast-smoke lobes"
        );
        for lobe in &grad_lobes {
            assert_ne!(lobe.cloud_id & BLAST_SMOKE_CLOUD_ID_BIT, 0);
            assert_eq!(lobe.vehicle_id, 0);
            assert!(!lobe.blocks_thermal);
        }
        assert!(grad_lobes[0].radius_m >= 8.2 && grad_lobes[0].radius_m <= 9.8);
        assert!(grad_lobes[1].radius_m >= 8.8 && grad_lobes[1].radius_m <= 10.8);
        assert!(grad_lobes[1].center.y > grad_lobes[0].center.y + 4.0);
        assert!(grad_lobes[1].velocity.y > grad_lobes[0].velocity.y);

        // M142 HIMARS GMLRS (23.0 kg TNT, blast_power = 11.96): 5 lobes (2 skirt + 1 stem + 2 caps).
        let himars_req = ExplosionRequest {
            center,
            blast_power: 11.96,
            smoke_tnt_kg: Some(23.0),
            seed: 227,
            ..Default::default()
        };
        let himars_tnt = himars_req
            .smoke_tnt_kg
            .filter(|w| w.is_finite() && *w > 0.0)
            .or(himars_req.tnt_eq_kg_override);
        let himars_lobes =
            build_blast_smoke_lobes(center, himars_req.blast_power, himars_tnt, himars_req.seed);
        assert_eq!(
            himars_lobes.len(),
            5,
            "23.0 kg HIMARS GMLRS must emit 5 blast-smoke lobes with dual mushroom caps"
        );
    }

    #[test]
    fn grad_salvo_overlapping_detonations_merge_and_replenish_clouds() {
        let center = glam::DVec3::new(0.0, 64.0, 0.0);
        let mut clouds = crate::vehicle_plugin::SmokeClouds(vec![
            crate::vehicle_plugin::SmokeCloudEntry {
                cloud_id: 7,
                vehicle_id: 0,
                center,
                velocity: glam::Vec3::ZERO,
                radius_m: 6.0,
                remaining_s: 12.0,
                blocks_thermal: true,
            },
        ]);
        let mut env_clock = crate::net_bridge::environment::EnvironmentClock::default();

        // First Grad rocket spawns 2 distinct composite lobes without merging its own siblings.
        let lobes1 = build_blast_smoke_lobes(center, 8.84, Some(6.4), 1);
        let msgs1 = push_blast_smoke_lobes(&mut clouds, Some(&mut env_clock), lobes1);
        assert_eq!(msgs1.len(), 2);
        assert_eq!(clouds.0.len(), 3);

        // Rocket 2 landing 6 m away must spawn independent smoke without stealing Rocket 1's smoke.
        let init_centers = [clouds.0[1].center, clouds.0[2].center];
        let init_radii = [clouds.0[1].radius_m, clouds.0[2].radius_m];
        clouds.0[1].remaining_s = 4.0;
        clouds.0[2].remaining_s = 4.0;

        let lobes2 =
            build_blast_smoke_lobes(center + glam::DVec3::new(6.0, 0.0, 0.0), 8.84, Some(6.4), 2);
        let msgs2 = push_blast_smoke_lobes(&mut clouds, Some(&mut env_clock), lobes2);
        assert_eq!(
            msgs2.len(),
            2,
            "nearby Grad detonation 6 m away must keep independent smoke lobes"
        );
        assert_eq!(clouds.0.len(), 5);
        for idx in 0..2 {
            assert_eq!(
                clouds.0[idx + 1].center, init_centers[idx],
                "Rocket 1 smoke must not teleport when Rocket 2 lands 6 m away"
            );
        }

        // Exact same-crater hit (1.0 m away) merges in-place without teleporting center.
        let lobes_same =
            build_blast_smoke_lobes(center + glam::DVec3::new(1.0, 0.0, 0.0), 8.84, Some(6.4), 3);
        let msgs_same = push_blast_smoke_lobes(&mut clouds, Some(&mut env_clock), lobes_same);
        assert!(msgs_same.is_empty(), "same-crater hit must merge in place");
        for idx in 0..2 {
            let c = &clouds.0[idx + 1];
            assert!(c.radius_m > init_radii[idx], "merged cloud must expand");
            assert!(c.radius_m <= MAX_MERGED_BLAST_SMOKE_RADIUS_M);
            assert!(c.remaining_s >= 19.0, "merged cloud must replenish lifetime");
            assert_eq!(
                c.center, init_centers[idx],
                "same-crater merge must never teleport existing smoke center"
            );
        }
        // Non-blast tactical smoke grenade must never be merged or altered by blast merging.
        assert_eq!(clouds.0[0].cloud_id, 7);
        assert!((clouds.0[0].radius_m - 6.0).abs() < 1e-5);
        assert!((clouds.0[0].remaining_s - 12.0).abs() < 1e-5);
        assert_eq!(clouds.0[0].center, center);

        // Full 20-rocket Grad salvo stays bounded cleanly by MAX_SERVER_BLAST_SMOKE_CLOUDS.
        for i in 2..20_u64 {
            let dx = ((i % 5) as f64 - 2.0) * 5.0;
            let dz = ((i / 5) as f64 - 1.5) * 5.0;
            let lobes = build_blast_smoke_lobes(
                center + glam::DVec3::new(dx, 0.0, dz),
                8.84,
                Some(6.4),
                10 + i,
            );
            let _ = push_blast_smoke_lobes(&mut clouds, Some(&mut env_clock), lobes);
        }
        let blast_count = clouds.0.iter().filter(|c| is_blast_smoke_entry(c)).count();
        assert!(
            blast_count <= MAX_SERVER_BLAST_SMOKE_CLOUDS,
            "20-rocket Grad salvo must respect cap (got {blast_count})"
        );
        for c in clouds.0.iter().filter(|c| is_blast_smoke_entry(c)) {
            assert!(c.radius_m <= MAX_MERGED_BLAST_SMOKE_RADIUS_M);
            assert!(c.remaining_s <= MAX_MERGED_BLAST_SMOKE_DURATION_S);
        }

        // A distant detonation outside merge distance still spawns 2 fresh lobes normally.
        let before_far = clouds.0.len();
        let far_lobes =
            build_blast_smoke_lobes(center + glam::DVec3::new(60.0, 0.0, 0.0), 8.84, Some(6.4), 99);
        let far_msgs = push_blast_smoke_lobes(&mut clouds, Some(&mut env_clock), far_lobes);
        assert_eq!(far_msgs.len(), 2);
        assert_eq!(clouds.0.len(), (before_far + 2).min(MAX_SERVER_BLAST_SMOKE_CLOUDS));
    }

    #[test]
    fn batched_sector_reset_restores_across_multiple_ticks_without_single_tick_drain() {
        use bevy_ecs::message::Messages;
        use mcrs_minecraft_engine_registries::test_corpus;

        let (blocks, _) = test_corpus();
        let stone = blocks.default_state("minecraft:stone").unwrap();

        let mut app = App::new();
        app.world_mut().spawn(Dimension);
        app.insert_resource(blocks.clone());
        app.init_resource::<PendingSectorReset>();
        app.init_resource::<SectorRestoreJournalRes>();
        app.init_resource::<TickBrokenBlocks>();
        app.add_message::<BlockSetRequest>();
        app.add_systems(FixedUpdate, step_pending_sector_reset);

        const TOTAL_BLOCKS: usize = SECTOR_RESET_BATCH_SIZE * 2 + 132; // 900 > 384
        {
            let mut journal = app.world_mut().resource_mut::<SectorRestoreJournalRes>();
            for i in 0..TOTAL_BLOCKS {
                let pos = [(i % 30) as i32, 1 + (i / 30) as i32, 0];
                journal.0.record_block(pos, u32::from(stone.number()));
            }
        }
        {
            let mut broken = app.world_mut().resource_mut::<TickBrokenBlocks>();
            for i in 0..TOTAL_BLOCKS {
                let pos = [(i % 30) as i32, 1 + (i / 30) as i32, 0];
                broken.0.insert(pos);
            }
        }

        // Inactive reset must not drain anything.
        app.world_mut().run_schedule(FixedUpdate);
        assert_eq!(
            app.world().resource::<SectorRestoreJournalRes>().0.pending_restore_count(),
            TOTAL_BLOCKS
        );

        // Trigger batched reset -> drains strictly <= 384 blocks/tick across 3 ticks.
        app.world_mut().resource_mut::<PendingSectorReset>().begin();

        app.world_mut().run_schedule(FixedUpdate);
        let b1: Vec<BlockSetRequest> = app
            .world_mut()
            .resource_mut::<Messages<BlockSetRequest>>()
            .drain()
            .collect();
        assert_eq!(b1.len(), SECTOR_RESET_BATCH_SIZE);
        assert!(app.world().resource::<PendingSectorReset>().active);
        assert_eq!(
            app.world().resource::<SectorRestoreJournalRes>().0.pending_restore_count(),
            TOTAL_BLOCKS - SECTOR_RESET_BATCH_SIZE
        );

        app.world_mut().run_schedule(FixedUpdate);
        let b2: Vec<BlockSetRequest> = app
            .world_mut()
            .resource_mut::<Messages<BlockSetRequest>>()
            .drain()
            .collect();
        assert_eq!(b2.len(), SECTOR_RESET_BATCH_SIZE);
        assert!(app.world().resource::<PendingSectorReset>().active);
        assert_eq!(
            app.world().resource::<SectorRestoreJournalRes>().0.pending_restore_count(),
            132
        );

        app.world_mut().run_schedule(FixedUpdate);
        let b3: Vec<BlockSetRequest> = app
            .world_mut()
            .resource_mut::<Messages<BlockSetRequest>>()
            .drain()
            .collect();
        assert_eq!(b3.len(), 132);
        assert!(!app.world().resource::<PendingSectorReset>().active);
        assert_eq!(
            app.world().resource::<PendingSectorReset>().restored_total,
            TOTAL_BLOCKS
        );
        assert!(app.world().resource::<SectorRestoreJournalRes>().0.is_empty());
        assert!(app.world().resource::<TickBrokenBlocks>().0.is_empty());

        // Triggering reset on an empty journal clears immediately.
        app.world_mut().resource_mut::<PendingSectorReset>().begin();
        app.world_mut().run_schedule(FixedUpdate);
        assert!(!app.world().resource::<PendingSectorReset>().active);
    }

    #[test]
    fn explosion_and_ballistics_schedule_orders_explosions_before_first_shrapnel_step() {
        use mcrs_minecraft_engine_registries::test_corpus;
        use mcrs_minecraft_engine_world::palette::{ChunkBlocks, SectionStates};
        use mcrs_minecraft_engine_world::world::dimension::DimensionTypeConfig;
        use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;
        use mcrs_minecraft_engine_world::world::sub_app::DimensionLabel;
        use mcrs_voxel::LocalPos;

        let (blocks, _) = test_corpus();
        let stone = blocks.default_state("minecraft:stone").unwrap();
        let fence = blocks.default_state("minecraft:oak_fence").unwrap();
        let mut states = SectionStates::homogeneous(BlockStateId::AIR);
        for x in 0..16 {
            for z in 0..16 {
                states.set(LocalPos::new(x, 0, z), stone);
            }
        }
        for y in 1..=3 {
            for z in 0..16 {
                states.set(LocalPos::new(5, y, z), fence);
            }
        }

        let mut app = App::new();
        let spos = SectionPos::new(0, 0, 0);
        let mut index = SectionIndex::new();
        let section = app.world_mut().spawn_empty().id();
        index.insert(spos, section);
        index.land(spos, section, ChunkBlocks::new(states), None, false);
        let dim = app
            .world_mut()
            .spawn((Dimension, index, DimensionTypeConfig::new(0, 16)))
            .id();
        app.insert_resource(DimensionLabel(dim));
        app.insert_resource(blocks.clone());
        app.insert_resource(VehicleCatalog::load_default());
        app.init_resource::<crate::vehicle_plugin::NextIds>();
        app.add_message::<crate::net_bridge::Sector0ClientPacket>();
        app.add_message::<OutboundPlayerPacket>();
        app.add_message::<BlockSetRequest>();
        app.add_message::<PlayerMedicalDamageEvent>();
        app.add_plugins((
            crate::grenade_plugin::Sector0GrenadePlugin,
            crate::ballistics_plugin::Sector0BallisticsPlugin,
            Sector0DestructPlugin,
        ));

        app.world_mut()
            .resource_mut::<crate::grenade_plugin::ActiveGrenades>()
            .0
            .push(crate::grenade_plugin::ActiveGrenade {
                id: 1,
                thrower_entity: None,
                thrower_net_id: 1,
                team_id: crate::intel_plugin::TEAM_FRIENDLY,
                grenade_id: crate::equipment_items::ITEM_ID_M67_FRAG_GRENADE.to_owned(),
                is_smoke: false,
                pos: glam::DVec3::new(4.2, 1.062, 5.5),
                vel: glam::Vec3::ZERO,
                remaining_fuze_s: 0.01,
                last_surface_normal: glam::Vec3::Y,
                resting: true,
                in_water: false,
                bounce_count: 1,
            });

        // Single FixedUpdate tick: step_grenades -> spawn_fragment_bursts -> process_explosions
        // breaks the oak_fence BEFORE step_projectiles takes the 1st shrapnel step!
        app.world_mut().run_schedule(FixedUpdate);

        let broken = &app.world().resource::<TickBrokenBlocks>().0;
        assert!(
            broken.contains(&[5, 1, 5]),
            "process_explosions must break the oak_fence on the detonation tick"
        );
        let active_frags = &app.world().resource::<crate::ballistics_plugin::ActiveProjectiles>().0;
        assert!(
            active_frags
                .iter()
                .any(|p| p.is_fragment && p.state.pos.x > 6.0 && p.state.vel.normalize().y < 0.46),
            "freshly spawned low-belt grenade shrapnel must pass through the explosion-broken oak_fence on step 1"
        );
    }
}
