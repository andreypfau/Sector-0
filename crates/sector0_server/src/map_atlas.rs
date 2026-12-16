use std::collections::HashMap;
use std::io::Write;

use bevy_app::{App, Plugin};
use bevy_ecs::prelude::Resource;
use flate2::Compression;
use flate2::write::ZlibEncoder;
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_world::world::storage::view::DimensionView;
use mcrs_minecraft_volume::{BlockVolume, SectionBlocks, Volume};
use mcrs_voxel::{BlockStateId, LocalPos, SectionPos};
use sector0_protocol::limits::{MAX_MAP_TILE_BYTES, MAX_MAP_TILE_REQUESTS};
use sector0_protocol::messages::{MapTileChunkMsg, MapTilesRequestMsg};

use crate::add_dimension_scoped_plugin;

/// Number of cells along one side of a satellite map tile (`64 × 64`).
pub const TILE_SIDE_CELLS: u8 = 64;

/// Uncompressed wire size of a single surface cell (`i16 top_y` + `top_rgb` + `side_rgb` + `flags`).
pub const CELL_BYTES: usize = 9;

/// Uncompressed payload size of a full `64 × 64` tile (`36_864` bytes).
pub const TILE_RAW_BYTES: usize =
    (TILE_SIDE_CELLS as usize) * (TILE_SIDE_CELLS as usize) * CELL_BYTES;

/// Default block stride per cell (`1` m/cell for `64 × 64` m tiles; `2` for `128 × 128` m tiles).
pub const DEFAULT_STEP_BLOCKS: u8 = 1;

/// Fallback flat ground surface elevation when a column has no loaded terrain (`GROUND_SURFACE_Y = -60`).
pub const DEFAULT_GROUND_Y: i16 = -60;

/// Full standard Minecraft Overworld vertical scan bounds (`y ∈ [-64, 319]`).
pub const DEFAULT_SCAN_MIN_Y: i32 = -64;
pub const DEFAULT_SCAN_MAX_Y: i32 = 319;

/// Per-tick cap on cold/dirty satellite tile builds so large bursts never stall server ticks.
pub const MAX_TILE_BUILDS_PER_TICK: usize = 4;

/// Maximum valid `step_blocks` matching Java `SatelliteTileCache`.
const MAX_STEP_BLOCKS: u8 = 16;

/// Upper bound on cached tiles to prevent unbounded memory growth from arbitrary tile requests.
const MAX_CACHED_TILES: usize = 4_096;

/// Safe world coordinate bound (`±500_000` blocks) rejecting out-of-bounds satellite tile requests.
pub const MAX_WORLD_BLOCK_COORD: i32 = 500_000;

/// Surface flag bitmask — exact wire parity with Java `SatelliteTileCache` and spec §8.1.1.
pub const SURFACE_FLAG_NONE: u8 = 0;
pub const SURFACE_FLAG_WATER: u8 = 1 << 0;
pub const SURFACE_FLAG_FOLIAGE: u8 = 1 << 1;
pub const SURFACE_FLAG_ROAD_OR_CONCRETE: u8 = 1 << 2;
pub const SURFACE_FLAG_CRATER_SCORCH: u8 = 1 << 3;

/// Single sampled terrain column stored in a satellite map tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceCell {
    pub top_y: i16,
    pub top_rgb: [u8; 3],
    pub side_rgb: [u8; 3],
    pub surface_flags: u8,
}

#[derive(Debug, Clone)]
struct CachedTile {
    revision: u32,
    dirty: bool,
    last_used_seq: u64,
    compressed_zlib: Vec<u8>,
}

/// Server-side cache of compressed `64 × 64` satellite surface tiles with dirty-rect invalidation.
#[derive(Resource, Debug, Clone)]
pub struct MapSurfaceAtlas {
    step_blocks: u8,
    default_ground_y: i16,
    max_cached_tiles: usize,
    access_seq: u64,
    tiles: HashMap<(i32, i32), CachedTile>,
}

impl Default for MapSurfaceAtlas {
    fn default() -> Self {
        Self::new(DEFAULT_STEP_BLOCKS, DEFAULT_GROUND_Y)
    }
}

impl MapSurfaceAtlas {
    pub fn new(step_blocks: u8, default_ground_y: i16) -> Self {
        Self {
            step_blocks: step_blocks.clamp(1, MAX_STEP_BLOCKS),
            default_ground_y,
            max_cached_tiles: MAX_CACHED_TILES,
            access_seq: 0,
            tiles: HashMap::new(),
        }
    }

    pub fn tile_in_bounds(&self, tile_x: i32, tile_z: i32) -> bool {
        let span = i64::from(self.tile_span_blocks());
        let step = i64::from(self.step_blocks);
        let last_off = i64::from(TILE_SIDE_CELLS.saturating_sub(1)) * step;
        let limit = i64::from(MAX_WORLD_BLOCK_COORD);
        let ox = i64::from(tile_x) * span;
        let oz = i64::from(tile_z) * span;
        let ex = ox + last_off;
        let ez = oz + last_off;
        ox.abs() <= limit && ex.abs() <= limit && oz.abs() <= limit && ez.abs() <= limit
    }

    fn next_access_seq(&mut self) -> u64 {
        self.access_seq = self.access_seq.wrapping_add(1).max(1);
        self.access_seq
    }

    fn evict_lru_to_fit(&mut self) {
        while self.tiles.len() >= self.max_cached_tiles {
            let Some(oldest_key) = self
                .tiles
                .iter()
                .min_by_key(|(_, tile)| tile.last_used_seq)
                .map(|(&k, _)| k)
            else {
                break;
            };
            self.tiles.remove(&oldest_key);
        }
    }

    pub fn step_blocks(&self) -> u8 {
        self.step_blocks
    }

    pub fn default_ground_y(&self) -> i16 {
        self.default_ground_y
    }

    pub fn tile_span_blocks(&self) -> i32 {
        i32::from(TILE_SIDE_CELLS) * i32::from(self.step_blocks)
    }

    pub fn world_to_tile(&self, world_x: i32, world_z: i32) -> (i32, i32) {
        let span = self.tile_span_blocks();
        (world_x.div_euclid(span), world_z.div_euclid(span))
    }

    pub fn tile_revision(&self, tile_x: i32, tile_z: i32) -> Option<u32> {
        self.tiles.get(&(tile_x, tile_z)).map(|tile| tile.revision)
    }

    /// Marks every cached tile overlapping `[min_x..=max_x] × [min_z..=max_z]` dirty and bumps
    /// its revision once per clean→dirty transition so clients re-fetch craters and destruction.
    pub fn mark_dirty_rect(&mut self, min_x: i32, min_z: i32, max_x: i32, max_z: i32) {
        if self.tiles.is_empty() {
            return;
        }
        let (lo_x, hi_x) = if min_x <= max_x {
            (min_x, max_x)
        } else {
            (max_x, min_x)
        };
        let (lo_z, hi_z) = if min_z <= max_z {
            (min_z, max_z)
        } else {
            (max_z, min_z)
        };
        let span = self.tile_span_blocks();
        let min_tx = lo_x.div_euclid(span);
        let max_tx = hi_x.div_euclid(span);
        let min_tz = lo_z.div_euclid(span);
        let max_tz = hi_z.div_euclid(span);

        let span_tx = i64::from(max_tx) - i64::from(min_tx) + 1;
        let span_tz = i64::from(max_tz) - i64::from(min_tz) + 1;
        if span_tx.saturating_mul(span_tz) <= self.tiles.len() as i64 {
            for tz in min_tz..=max_tz {
                for tx in min_tx..=max_tx {
                    if let Some(tile) = self.tiles.get_mut(&(tx, tz)) {
                        mark_tile_dirty(tile);
                    }
                }
            }
        } else {
            for (&(tx, tz), tile) in &mut self.tiles {
                if (min_tx..=max_tx).contains(&tx) && (min_tz..=max_tz).contains(&tz) {
                    mark_tile_dirty(tile);
                }
            }
        }
    }

    /// Returns a cached compressed tile or builds/rebuilds it via `sample_column(world_x, world_z)`.
    /// Returns `None` if coordinates are outside `±MAX_WORLD_BLOCK_COORD`, overflow `i32`, or
    /// the compressed payload exceeds `MAX_MAP_TILE_BYTES`.
    pub fn get_or_build_tile<F>(
        &mut self,
        tile_x: i32,
        tile_z: i32,
        mut sample_column: F,
    ) -> Option<MapTileChunkMsg>
    where
        F: FnMut(i32, i32) -> SurfaceCell,
    {
        if !self.tile_in_bounds(tile_x, tile_z) {
            return None;
        }
        let key = (tile_x, tile_z);
        if self.tiles.get(&key).is_some_and(|cached| !cached.dirty) {
            let seq = self.next_access_seq();
            if let Some(cached) = self.tiles.get_mut(&key) {
                cached.last_used_seq = seq;
                return Some(MapTileChunkMsg {
                    tile_x,
                    tile_z,
                    revision: cached.revision,
                    step_blocks: self.step_blocks,
                    side_cells: TILE_SIDE_CELLS,
                    zlib_payload: cached.compressed_zlib.clone(),
                });
            }
        }

        let span = self.tile_span_blocks();
        let origin_x = tile_x.checked_mul(span)?;
        let origin_z = tile_z.checked_mul(span)?;
        let step = i32::from(self.step_blocks);
        let side = usize::from(TILE_SIDE_CELLS);

        let mut raw = Vec::with_capacity(TILE_RAW_BYTES);
        for lz in 0..side {
            let dz = i32::try_from(lz).ok()?.checked_mul(step)?;
            let wz = origin_z.checked_add(dz)?;
            for lx in 0..side {
                let dx = i32::try_from(lx).ok()?.checked_mul(step)?;
                let wx = origin_x.checked_add(dx)?;
                let cell = sample_column(wx, wz);
                let y_be = cell.top_y.to_be_bytes();
                raw.extend_from_slice(&[
                    y_be[0],
                    y_be[1],
                    cell.top_rgb[0],
                    cell.top_rgb[1],
                    cell.top_rgb[2],
                    cell.side_rgb[0],
                    cell.side_rgb[1],
                    cell.side_rgb[2],
                    cell.surface_flags,
                ]);
            }
        }

        let compressed = compress_tile_payload(&raw)?;
        let seq = self.next_access_seq();
        let revision = if let Some(entry) = self.tiles.get_mut(&key) {
            entry.dirty = false;
            entry.last_used_seq = seq;
            entry.compressed_zlib = compressed.clone();
            entry.revision
        } else {
            let rev = 1;
            if self.max_cached_tiles > 0 {
                self.evict_lru_to_fit();
                self.tiles.insert(
                    key,
                    CachedTile {
                        revision: rev,
                        dirty: false,
                        last_used_seq: seq,
                        compressed_zlib: compressed.clone(),
                    },
                );
            }
            rev
        };

        Some(MapTileChunkMsg {
            tile_x,
            tile_z,
            revision,
            step_blocks: self.step_blocks,
            side_cells: TILE_SIDE_CELLS,
            zlib_payload: compressed,
        })
    }

    /// Processes a client `MapTilesRequestMsg` (`0x0B`), capping at `MAX_MAP_TILE_REQUESTS`,
    /// deduplicating entries within the batch, rejecting out-of-bounds tiles, and skipping clean
    /// tiles whose revision matches.
    pub fn handle_tiles_request<F>(
        &mut self,
        req: &MapTilesRequestMsg,
        sample_column: F,
    ) -> Vec<MapTileChunkMsg>
    where
        F: FnMut(i32, i32) -> SurfaceCell,
    {
        self.handle_tiles_request_budgeted(req, MAX_MAP_TILE_REQUESTS, sample_column)
            .0
    }

    /// Processes a client `MapTilesRequestMsg` (`0x0B`) while capping cold/dirty tile builds to
    /// `max_builds`, returning `(chunks, tiles_built)`. Clean cached tiles never consume budget.
    pub fn handle_tiles_request_budgeted<F>(
        &mut self,
        req: &MapTilesRequestMsg,
        max_builds: usize,
        mut sample_column: F,
    ) -> (Vec<MapTileChunkMsg>, usize)
    where
        F: FnMut(i32, i32) -> SurfaceCell,
    {
        let cap = req.tiles.len().min(MAX_MAP_TILE_REQUESTS);
        let mut out = Vec::with_capacity(cap);
        let mut seen = Vec::with_capacity(cap);
        let mut built = 0_usize;

        for entry in req.tiles.iter().take(MAX_MAP_TILE_REQUESTS) {
            if !self.tile_in_bounds(entry.tile_x, entry.tile_z) {
                continue;
            }
            let key = (entry.tile_x, entry.tile_z);
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);

            let cached_state = self
                .tiles
                .get(&key)
                .map(|cached| (!cached.dirty, cached.revision));
            let cached_clean = matches!(cached_state, Some((true, _)));
            if let Some((true, revision)) = cached_state
                && entry.known_revision != 0
                && revision == entry.known_revision
            {
                let seq = self.next_access_seq();
                if let Some(cached) = self.tiles.get_mut(&key) {
                    cached.last_used_seq = seq;
                }
                continue;
            }

            if !cached_clean {
                if built >= max_builds {
                    continue;
                }
                built += 1;
            }

            if let Some(chunk) =
                self.get_or_build_tile(entry.tile_x, entry.tile_z, &mut sample_column)
            {
                out.push(chunk);
            }
        }
        (out, built)
    }
}

fn mark_tile_dirty(tile: &mut CachedTile) {
    if !tile.dirty {
        tile.dirty = true;
        tile.revision = tile.revision.saturating_add(1).max(1);
    }
}

fn compress_with_level(raw: &[u8], level: Compression) -> Option<Vec<u8>> {
    let mut encoder = ZlibEncoder::new(Vec::new(), level);
    encoder.write_all(raw).ok()?;
    encoder.finish().ok()
}

fn compress_tile_payload(raw: &[u8]) -> Option<Vec<u8>> {
    let fast = compress_with_level(raw, Compression::fast())?;
    if fast.len() <= MAX_MAP_TILE_BYTES {
        return Some(fast);
    }
    let best = compress_with_level(raw, Compression::best())?;
    (best.len() <= MAX_MAP_TILE_BYTES).then_some(best)
}

fn strip_block_namespace(block_name: &str) -> &str {
    block_name
        .rsplit_once(':')
        .map_or(block_name, |(_, path)| path)
}

/// Maps a Minecraft block identifier (with or without `minecraft:` prefix) to military-satellite
/// `(top_rgb, side_rgb, surface_flags)` using the exact bitmask consumed by Java `SatelliteTileCache`.
pub fn classify_block_visual(block_name: &str) -> ([u8; 3], [u8; 3], u8) {
    let name = strip_block_namespace(block_name);
    match name {
        "grass_block" => ([0x58, 0x86, 0x42], [0x6E, 0x54, 0x3A], SURFACE_FLAG_NONE),
        "dirt" | "rooted_dirt" | "farmland" | "dirt_path" => {
            ([0x78, 0x5B, 0x40], [0x60, 0x47, 0x31], SURFACE_FLAG_NONE)
        }
        "podzol" | "mycelium" => ([0x5E, 0x4C, 0x33], [0x54, 0x40, 0x2B], SURFACE_FLAG_NONE),
        "coarse_dirt" => (
            [0x63, 0x4B, 0x36],
            [0x4F, 0x3B, 0x2A],
            SURFACE_FLAG_CRATER_SCORCH,
        ),
        "mud" | "packed_mud" | "muddy_mangrove_roots" => (
            [0x44, 0x3C, 0x38],
            [0x36, 0x30, 0x2C],
            SURFACE_FLAG_CRATER_SCORCH,
        ),
        "bedrock" | "obsidian" | "crying_obsidian" | "blackstone" | "basalt" | "magma_block" => (
            [0x38, 0x38, 0x3A],
            [0x2B, 0x2B, 0x2D],
            SURFACE_FLAG_CRATER_SCORCH,
        ),
        "water" => ([0x32, 0x5E, 0x8A], [0x24, 0x47, 0x6B], SURFACE_FLAG_WATER),
        "lava" => ([0xD4, 0x58, 0x1E], [0xA8, 0x3E, 0x12], SURFACE_FLAG_NONE),
        "gray_concrete" | "cyan_terracotta" => (
            [0x5C, 0x62, 0x68],
            [0x48, 0x4E, 0x54],
            SURFACE_FLAG_ROAD_OR_CONCRETE,
        ),
        "black_concrete" | "deepslate_tiles" => (
            [0x3C, 0x40, 0x45],
            [0x2E, 0x32, 0x36],
            SURFACE_FLAG_ROAD_OR_CONCRETE,
        ),
        "smooth_stone" | "light_gray_concrete" | "white_concrete" => (
            [0x8F, 0x93, 0x96],
            [0x72, 0x76, 0x79],
            SURFACE_FLAG_ROAD_OR_CONCRETE,
        ),
        "stone_bricks"
        | "cracked_stone_bricks"
        | "mossy_stone_bricks"
        | "chiseled_stone_bricks" => (
            [0x7C, 0x80, 0x82],
            [0x62, 0x66, 0x69],
            SURFACE_FLAG_ROAD_OR_CONCRETE,
        ),
        "iron_block" | "raw_iron_block" => (
            [0xB8, 0xBE, 0xC4],
            [0x8F, 0x96, 0x9C],
            SURFACE_FLAG_ROAD_OR_CONCRETE,
        ),
        "stone" | "deepslate" | "andesite" | "diorite" | "granite" | "tuff" => {
            ([0x7E, 0x82, 0x84], [0x64, 0x68, 0x6B], SURFACE_FLAG_NONE)
        }
        "cobblestone" | "cobbled_deepslate" | "mossy_cobblestone" => {
            ([0x73, 0x76, 0x78], [0x5A, 0x5D, 0x60], SURFACE_FLAG_NONE)
        }
        "bricks" | "brick_slab" | "brick_stairs" | "brick_wall" | "terracotta" => {
            ([0x9E, 0x4F, 0x3B], [0x87, 0x3E, 0x2D], SURFACE_FLAG_NONE)
        }
        "spruce_planks" | "dark_oak_planks" => {
            ([0x6E, 0x50, 0x32], [0x56, 0x3D, 0x25], SURFACE_FLAG_NONE)
        }
        "oak_planks" | "birch_planks" | "jungle_planks" | "acacia_planks" | "oak_fence" => {
            ([0x9A, 0x7A, 0x4E], [0x7C, 0x60, 0x3B], SURFACE_FLAG_NONE)
        }
        "sand" | "sandstone" | "smooth_sandstone" | "cut_sandstone" => {
            ([0xC4, 0xB4, 0x82], [0xA6, 0x96, 0x68], SURFACE_FLAG_NONE)
        }
        "red_sand" | "red_sandstone" => ([0xB6, 0x6B, 0x3A], [0x94, 0x54, 0x2B], SURFACE_FLAG_NONE),
        "gravel" | "clay" => ([0x84, 0x82, 0x7E], [0x6A, 0x68, 0x64], SURFACE_FLAG_NONE),
        "snow" | "snow_block" | "powder_snow" | "ice" | "packed_ice" | "blue_ice" => {
            ([0xD4, 0xDC, 0xE2], [0xB2, 0xBC, 0xC4], SURFACE_FLAG_NONE)
        }
        _ if name.contains("leaves") || name.contains("moss") => {
            ([0x41, 0x6E, 0x31], [0x31, 0x54, 0x24], SURFACE_FLAG_FOLIAGE)
        }
        _ if name.contains("concrete")
            || name.contains("polished_")
            || name.contains("asphalt") =>
        {
            (
                [0x6E, 0x72, 0x76],
                [0x55, 0x59, 0x5D],
                SURFACE_FLAG_ROAD_OR_CONCRETE,
            )
        }
        _ if name.contains("brick") => ([0x98, 0x4E, 0x3C], [0x7E, 0x3C, 0x2D], SURFACE_FLAG_NONE),
        _ if name.contains("plank") || name.contains("fence") || name.contains("door") => {
            ([0x92, 0x72, 0x48], [0x74, 0x58, 0x36], SURFACE_FLAG_NONE)
        }
        _ if name.contains("log") || name.contains("wood") || name.contains("stem") => {
            ([0x6A, 0x52, 0x38], [0x53, 0x3E, 0x28], SURFACE_FLAG_NONE)
        }
        _ => ([0x74, 0x78, 0x76], [0x5C, 0x60, 0x5E], SURFACE_FLAG_NONE),
    }
}

/// Superflat grass cell at `ground_y` used when distant chunks (`550–1350 m`) are not loaded.
pub fn flat_ground_cell(ground_y: i16) -> SurfaceCell {
    let (top_rgb, side_rgb, surface_flags) = classify_block_visual("grass_block");
    SurfaceCell {
        top_y: ground_y,
        top_rgb,
        side_rgb,
        surface_flags,
    }
}

fn classify_surface_block(
    block_name: &str,
    is_solid: bool,
    by: i32,
    crater_ref_y: i16,
) -> Option<SurfaceCell> {
    let name = strip_block_namespace(block_name);
    if matches!(name, "air" | "void_air" | "cave_air") {
        return None;
    }
    let is_liquid = matches!(name, "water" | "lava");
    if !is_solid && !is_liquid {
        return None;
    }
    let (top_rgb, side_rgb, mut surface_flags) = classify_block_visual(name);
    // Report top surface elevation (`by + 1`) so flat grass at `by = -61` aligns seamlessly
    // with `GROUND_SURFACE_Y = -60` and unloaded `flat_ground_cell(-60)`.
    let top_y = by
        .saturating_add(1)
        .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
    if top_y < crater_ref_y && matches!(name, "dirt" | "coarse_dirt" | "bedrock" | "mud") {
        surface_flags |= SURFACE_FLAG_CRATER_SCORCH;
    }
    Some(SurfaceCell {
        top_y,
        top_rgb,
        side_rgb,
        surface_flags,
    })
}

#[cfg(test)]
fn sample_column_with<'a, F>(ground_y: i16, mut lookup: F) -> SurfaceCell
where
    F: FnMut(i32) -> Option<(&'a str, bool)>,
{
    let min_y = DEFAULT_SCAN_MIN_Y.min(i32::from(ground_y).saturating_sub(10));
    let max_y = DEFAULT_SCAN_MAX_Y.max(i32::from(ground_y).saturating_add(40));
    for by in (min_y..=max_y).rev() {
        let Some((block_name, is_solid)) = lookup(by) else {
            continue;
        };
        if let Some(cell) = classify_surface_block(block_name, is_solid, by, ground_y) {
            return cell;
        }
    }
    flat_ground_cell(ground_y)
}

fn resolve_mcrs_block<'a>(blocks: &'a Blocks, state_id: BlockStateId) -> Option<(&'a str, bool)> {
    if state_id == BlockStateId::AIR {
        return None;
    }
    let block_name = blocks
        .0
        .owner(state_id)
        .map_or("stone", |entry| entry.identifier.path());
    let state = blocks.0.state(state_id);
    let is_solid = !blocks.0.shape(state.collision_shape).is_empty();
    Some((block_name, is_solid))
}

/// Scans a loaded column top-down across the dimension's full section height range for the highest
/// solid or liquid MCRS block, skipping uniform-air sections in O(1).
/// Returns `None` if the column is unloaded or contains only air/non-solid blocks.
pub fn sample_mcrs_column_opt(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    wx: i32,
    wz: i32,
    crater_ref_y: i16,
) -> Option<SurfaceCell> {
    let (min_sy, max_sy) = if let Some(layout) = view.column_layout() {
        if layout.sections == 0 {
            return None;
        }
        let max_sy = layout
            .min_section_y
            .saturating_add(i32::try_from(layout.sections).unwrap_or(i32::MAX))
            .saturating_sub(1);
        (layout.min_section_y, max_sy)
    } else {
        let bounds = view.bounds();
        if bounds.min.y > bounds.max.y {
            return None;
        }
        (
            bounds.min.y >> SectionPos::BITS,
            bounds.max.y >> SectionPos::BITS,
        )
    };

    let sx = wx >> SectionPos::BITS;
    let sz = wz >> SectionPos::BITS;
    let lx = (wx & SectionPos::MASK as i32) as u8;
    let lz = (wz & SectionPos::MASK as i32) as u8;

    for sy in (min_sy..=max_sy).rev() {
        let Ok(section) = view.section(SectionPos::new(sx, sy, sz)) else {
            continue;
        };
        let base_y = sy << SectionPos::BITS;
        if let Some(uniform_id) = section.uniform() {
            if let Some((block_name, is_solid)) = resolve_mcrs_block(blocks, uniform_id)
                && let Some(cell) = classify_surface_block(
                    block_name,
                    is_solid,
                    base_y + (SectionPos::SIZE as i32 - 1),
                    crater_ref_y,
                )
            {
                return Some(cell);
            }
            continue;
        }
        for ly in (0..SectionPos::SIZE as u8).rev() {
            let state_id = section.get(LocalPos::new(lx, ly, lz));
            let Some((block_name, is_solid)) = resolve_mcrs_block(blocks, state_id) else {
                continue;
            };
            if let Some(cell) =
                classify_surface_block(block_name, is_solid, base_y + i32::from(ly), crater_ref_y)
            {
                return Some(cell);
            }
        }
    }
    None
}

/// Scans the dimension's full section height range top-down for the highest solid/liquid MCRS
/// block, falling back to `flat_ground_cell(ground_y)` if the chunk is unloaded or purely air.
pub fn sample_mcrs_column(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    wx: i32,
    wz: i32,
    ground_y: i16,
) -> SurfaceCell {
    sample_mcrs_column_opt(view, blocks, wx, wz, ground_y)
        .unwrap_or_else(|| flat_ground_cell(ground_y))
}

/// Registers the dimension-scoped `MapSurfaceAtlas` resource.
#[derive(Clone, Default)]
pub struct Sector0MapAtlasPlugin;

impl Plugin for Sector0MapAtlasPlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            // Align with Java SatelliteTileCache.DEFAULT_STEP_BLOCKS = 2 so the first tile batch matches cleanly.
            sub_app.insert_resource(MapSurfaceAtlas::new(2, DEFAULT_GROUND_Y));
        });
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use flate2::read::ZlibDecoder;
    use sector0_protocol::messages::{MapTileRequestEntry, ServerMessage};
    use sector0_protocol::{decode_server, encode_server};

    use super::*;

    fn decompress_tile(payload: &[u8]) -> Vec<u8> {
        let mut decoder = ZlibDecoder::new(payload);
        let mut raw = Vec::new();
        decoder
            .read_to_end(&mut raw)
            .expect("tile payload must be valid zlib");
        raw
    }

    fn read_cell(raw: &[u8], lx: usize, lz: usize) -> SurfaceCell {
        let off = (lz * usize::from(TILE_SIDE_CELLS) + lx) * CELL_BYTES;
        let top_y = i16::from_be_bytes([raw[off], raw[off + 1]]);
        let top_rgb = [raw[off + 2], raw[off + 3], raw[off + 4]];
        let side_rgb = [raw[off + 5], raw[off + 6], raw[off + 7]];
        let surface_flags = raw[off + 8];
        SurfaceCell {
            top_y,
            top_rgb,
            side_rgb,
            surface_flags,
        }
    }

    #[test]
    fn tile_build_and_zlib_roundtrip_matches_9_byte_big_endian_layout() {
        let mut atlas = MapSurfaceAtlas::new(2, DEFAULT_GROUND_Y);
        let brick = classify_block_visual("minecraft:bricks");
        let road = classify_block_visual("gray_concrete");
        let water = classify_block_visual("water");
        let foliage = classify_block_visual("oak_leaves");
        let crater = classify_block_visual("bedrock");

        assert_eq!(road.2, SURFACE_FLAG_ROAD_OR_CONCRETE);
        assert_eq!(water.2, SURFACE_FLAG_WATER);
        assert_eq!(foliage.2, SURFACE_FLAG_FOLIAGE);
        assert_eq!(crater.2, SURFACE_FLAG_CRATER_SCORCH);
        assert!(brick.0[0] > brick.0[1], "bricks top should be reddish");
        assert!(brick.1[0] > brick.1[1], "bricks facade should be reddish");

        let chunk = atlas
            .get_or_build_tile(0, 0, |wx, wz| match (wx, wz) {
                (6, 10) => SurfaceCell {
                    top_y: -44,
                    top_rgb: brick.0,
                    side_rgb: brick.1,
                    surface_flags: brick.2,
                },
                (20, 4) => SurfaceCell {
                    top_y: -60,
                    top_rgb: road.0,
                    side_rgb: road.1,
                    surface_flags: road.2,
                },
                (14, 24) => SurfaceCell {
                    top_y: -62,
                    top_rgb: water.0,
                    side_rgb: water.1,
                    surface_flags: water.2,
                },
                (8, 16) => SurfaceCell {
                    top_y: -63,
                    top_rgb: crater.0,
                    side_rgb: crater.1,
                    surface_flags: crater.2,
                },
                _ => flat_ground_cell(DEFAULT_GROUND_Y),
            })
            .expect("tile should build and compress");

        assert_eq!(chunk.tile_x, 0);
        assert_eq!(chunk.tile_z, 0);
        assert_eq!(chunk.revision, 1);
        assert_eq!(chunk.step_blocks, 2);
        assert_eq!(chunk.side_cells, TILE_SIDE_CELLS);
        assert!(chunk.zlib_payload.len() <= MAX_MAP_TILE_BYTES);

        // Verify wire protocol encode/decode roundtrip as well.
        let encoded = encode_server(&ServerMessage::MapTileChunk(chunk.clone()))
            .expect("MapTileChunk must encode");
        let decoded = decode_server(&encoded).expect("MapTileChunk must decode");
        assert_eq!(decoded, ServerMessage::MapTileChunk(chunk.clone()));

        let raw = decompress_tile(&chunk.zlib_payload);
        assert_eq!(raw.len(), TILE_RAW_BYTES);
        assert_eq!(raw.len(), 36_864);

        // With step_blocks = 2: (lx=3, lz=5) -> wx=6, wz=10.
        let bldg = read_cell(&raw, 3, 5);
        assert_eq!(bldg.top_y, -44);
        assert_eq!(bldg.top_rgb, brick.0);
        assert_eq!(bldg.side_rgb, brick.1);
        assert_eq!(bldg.surface_flags, brick.2);

        // (lx=10, lz=2) -> wx=20, wz=4 (road).
        let road_cell = read_cell(&raw, 10, 2);
        assert_eq!(road_cell.top_y, -60);
        assert_eq!(road_cell.surface_flags, SURFACE_FLAG_ROAD_OR_CONCRETE);

        // (lx=7, lz=12) -> wx=14, wz=24 (water).
        let water_cell = read_cell(&raw, 7, 12);
        assert_eq!(water_cell.top_y, -62);
        assert_eq!(water_cell.surface_flags, SURFACE_FLAG_WATER);

        // (lx=4, lz=8) -> wx=8, wz=16 (crater).
        let crater_cell = read_cell(&raw, 4, 8);
        assert_eq!(crater_cell.top_y, -63);
        assert_eq!(crater_cell.surface_flags, SURFACE_FLAG_CRATER_SCORCH);

        // Flat ground cell check at (0, 0).
        let flat = read_cell(&raw, 0, 0);
        assert_eq!(flat, flat_ground_cell(DEFAULT_GROUND_Y));
    }

    #[test]
    fn mark_dirty_rect_bumps_revision_and_triggers_rebuild_for_stale_client() {
        let mut atlas = MapSurfaceAtlas::default(); // step_blocks = 1 (64x64 m tiles)
        let mut sample_calls = 0_usize;

        // Build tiles (-1, 0), (0, 0), and (2, 0).
        for tx in [-1, 0, 2] {
            let chunk = atlas
                .get_or_build_tile(tx, 0, |_, _| {
                    sample_calls += 1;
                    flat_ground_cell(DEFAULT_GROUND_Y)
                })
                .expect("initial tile build must succeed");
            assert_eq!(chunk.revision, 1);
        }
        assert_eq!(
            sample_calls,
            3 * usize::from(TILE_SIDE_CELLS) * usize::from(TILE_SIDE_CELLS)
        );

        // Explosion crater crossing boundary between tile (-1, 0) [x=-64..-1] and tile (0, 0) [x=0..63].
        // Also pass inverted coords to ensure min/max normalization works.
        atlas.mark_dirty_rect(4, 12, -3, 8);
        assert_eq!(atlas.tile_revision(-1, 0), Some(2));
        assert_eq!(atlas.tile_revision(0, 0), Some(2));
        assert_eq!(atlas.tile_revision(2, 0), Some(1));

        // A second crater inside the same dirty tile before rebuild must not double-bump revision.
        atlas.mark_dirty_rect(1, 9, 3, 11);
        assert_eq!(atlas.tile_revision(0, 0), Some(2));

        let (crater_top, crater_side, crater_flags) = classify_block_visual("bedrock");
        let req = MapTilesRequestMsg {
            tiles: vec![
                MapTileRequestEntry {
                    tile_x: -1,
                    tile_z: 0,
                    known_revision: 1,
                },
                MapTileRequestEntry {
                    tile_x: 0,
                    tile_z: 0,
                    known_revision: 1,
                },
                MapTileRequestEntry {
                    tile_x: 2,
                    tile_z: 0,
                    known_revision: 1,
                },
            ],
        };
        let responses = atlas.handle_tiles_request(&req, |wx, wz| {
            if wx == 2 && wz == 10 {
                SurfaceCell {
                    top_y: -63,
                    top_rgb: crater_top,
                    side_rgb: crater_side,
                    surface_flags: crater_flags,
                }
            } else {
                flat_ground_cell(DEFAULT_GROUND_Y)
            }
        });

        // Only dirty tiles (-1, 0) and (0, 0) are rebuilt and sent; unaffected (2, 0) is skipped.
        assert_eq!(responses.len(), 2);
        assert_eq!(responses[0].tile_x, -1);
        assert_eq!(responses[0].revision, 2);
        assert_eq!(responses[1].tile_x, 0);
        assert_eq!(responses[1].revision, 2);

        let raw = decompress_tile(&responses[1].zlib_payload);
        let cell = read_cell(&raw, 2, 10);
        assert_eq!(cell.top_y, -63);
        assert_eq!(cell.surface_flags, SURFACE_FLAG_CRATER_SCORCH);

        // Once client acknowledges revision 2, no further tiles are sent.
        let ack_req = MapTilesRequestMsg {
            tiles: vec![
                MapTileRequestEntry {
                    tile_x: -1,
                    tile_z: 0,
                    known_revision: 2,
                },
                MapTileRequestEntry {
                    tile_x: 0,
                    tile_z: 0,
                    known_revision: 2,
                },
            ],
        };
        let ack_res = atlas.handle_tiles_request(&ack_req, |_, _| {
            panic!("up-to-date clean tiles must not re-sample");
        });
        assert!(ack_res.is_empty());
    }

    #[test]
    fn up_to_date_revision_skips_retransmission() {
        let mut atlas = MapSurfaceAtlas::default();
        let initial = atlas
            .get_or_build_tile(3, -2, |_, _| flat_ground_cell(DEFAULT_GROUND_Y))
            .expect("tile must build");
        assert_eq!(initial.revision, 1);

        // Client with known_revision == 1 gets zero packets and zero re-sampling.
        let req = MapTilesRequestMsg {
            tiles: vec![MapTileRequestEntry {
                tile_x: 3,
                tile_z: -2,
                known_revision: 1,
            }],
        };
        let res = atlas.handle_tiles_request(&req, |_, _| {
            panic!("up-to-date tile must not be re-sampled");
        });
        assert!(res.is_empty());

        // Fresh client with known_revision == 0 gets cached tile without re-sampling.
        let fresh_req = MapTilesRequestMsg {
            tiles: vec![MapTileRequestEntry {
                tile_x: 3,
                tile_z: -2,
                known_revision: 0,
            }],
        };
        let fresh_res = atlas.handle_tiles_request(&fresh_req, |_, _| {
            panic!("clean cached tile must be served from cache without re-sampling");
        });
        assert_eq!(fresh_res.len(), 1);
        assert_eq!(fresh_res[0].revision, 1);
        assert_eq!(fresh_res[0].zlib_payload, initial.zlib_payload);

        // Request list exceeding MAX_MAP_TILE_REQUESTS (16) is capped at 16, and duplicates collapse.
        let mut many = vec![
            MapTileRequestEntry {
                tile_x: 10,
                tile_z: 0,
                known_revision: 0,
            },
            MapTileRequestEntry {
                tile_x: 10,
                tile_z: 0,
                known_revision: 0,
            },
        ];
        for i in 11..35 {
            many.push(MapTileRequestEntry {
                tile_x: i,
                tile_z: 0,
                known_revision: 0,
            });
        }
        let capped = atlas.handle_tiles_request(&MapTilesRequestMsg { tiles: many }, |_, _| {
            flat_ground_cell(DEFAULT_GROUND_Y)
        });
        // First 16 entries contain 1 duplicate (10, 0) + 14 unique (11..=24) = 15 unique chunks <= 16.
        assert_eq!(capped.len(), 15);
    }

    #[test]
    fn unloaded_chunk_fallback_produces_flat_ground_at_minus_60() {
        // 1. Direct flat_ground_cell helper produces superflat grass at y = -60.
        let flat = flat_ground_cell(DEFAULT_GROUND_Y);
        assert_eq!(flat.top_y, -60);
        assert!(
            flat.top_rgb[1] > flat.top_rgb[0],
            "grass top must be greenish"
        );
        assert!(
            flat.side_rgb[0] > flat.side_rgb[2],
            "dirt side must be earthy brown"
        );
        assert_eq!(flat.surface_flags, SURFACE_FLAG_NONE);

        // 2. Unloaded column (lookup always returns None) falls back cleanly to flat_ground_cell(-60).
        let unloaded = sample_column_with(DEFAULT_GROUND_Y, |_| None);
        assert_eq!(unloaded, flat);

        // 3. Loaded superflat column (grass_block at by = -61, short_grass non-solid at by = -60)
        // matches unloaded flat ground elevation (-60) seamlessly with zero chunk-border step.
        let loaded_flat = sample_column_with(DEFAULT_GROUND_Y, |by| match by {
            -60 => Some(("short_grass", false)),
            -61 => Some(("grass_block", true)),
            -62 | -63 => Some(("dirt", true)),
            -64 => Some(("bedrock", true)),
            _ => None,
        });
        assert_eq!(loaded_flat, flat);

        // 4. Elevated brick wall at by = -60..=-58 reports surface top_y = -57 (+3 m above ground).
        let wall = sample_column_with(DEFAULT_GROUND_Y, |by| match by {
            -60..=-58 => Some(("bricks", true)),
            -61 => Some(("grass_block", true)),
            _ => None,
        });
        assert_eq!(wall.top_y, -57);
        assert_eq!(wall.top_rgb, classify_block_visual("bricks").0);

        // 5. Water (non-solid collision shape) is still sampled as a liquid surface with WATER flag.
        let water = sample_column_with(DEFAULT_GROUND_Y, |by| match by {
            -61 => Some(("water", false)),
            -62 => Some(("dirt", true)),
            _ => None,
        });
        assert_eq!(water.top_y, -60);
        assert_eq!(water.surface_flags, SURFACE_FLAG_WATER);

        // 6. Crater exposing dirt at by = -62 reports top_y = -61 and marks CRATER_SCORCH.
        let crater = sample_column_with(DEFAULT_GROUND_Y, |by| match by {
            -62 | -63 => Some(("dirt", true)),
            -64 => Some(("bedrock", true)),
            _ => None,
        });
        assert_eq!(crater.top_y, -61);
        assert_ne!(crater.surface_flags & SURFACE_FLAG_CRATER_SCORCH, 0);
    }

    #[test]
    fn overflow_tile_coords_and_incompressible_noise_return_none_without_panicking() {
        let mut atlas = MapSurfaceAtlas::default();
        assert!(
            atlas
                .get_or_build_tile(i32::MAX, 0, |_, _| flat_ground_cell(DEFAULT_GROUND_Y))
                .is_none()
        );

        // Pseudo-random incompressible 36 KB payload must return None instead of exceeding 16 KB.
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        let incompressible = atlas.get_or_build_tile(0, 0, |_, _| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let b = state.to_le_bytes();
            SurfaceCell {
                top_y: i16::from_le_bytes([b[0], b[1]]),
                top_rgb: [b[2], b[3], b[4]],
                side_rgb: [b[5], b[6], b[7]],
                surface_flags: (state >> 56) as u8,
            }
        });
        assert!(incompressible.is_none());
    }

    #[test]
    fn out_of_bounds_tile_coords_are_rejected_without_sampling() {
        let mut atlas_1 = MapSurfaceAtlas::new(1, DEFAULT_GROUND_Y); // span = 64
        let mut atlas_2 = MapSurfaceAtlas::new(2, DEFAULT_GROUND_Y); // span = 128

        // Boundary tile (7811 * 64 = 499_904 ..= 499_967 <= 500_000) succeeds.
        assert!(atlas_1.tile_in_bounds(7811, -7812));
        assert!(
            atlas_1
                .get_or_build_tile(7811, -7812, |_, _| flat_ground_cell(DEFAULT_GROUND_Y))
                .is_some()
        );

        // Beyond ±500_000 blocks must be rejected before invoking sample_column.
        let mut sampled = 0_usize;
        for &(tx, tz) in &[(7813, 0), (-7813, 0), (0, 7813), (0, -7813), (i32::MIN, 0)] {
            assert!(
                atlas_1
                    .get_or_build_tile(tx, tz, |_, _| {
                        sampled += 1;
                        flat_ground_cell(DEFAULT_GROUND_Y)
                    })
                    .is_none(),
                "step=1 tile ({tx}, {tz}) outside ±500_000 blocks must return None"
            );
        }
        assert_eq!(sampled, 0, "out-of-bounds tiles must never sample columns");

        // step_blocks = 2 (span = 128): tile 3906 starts at 499_968 and ends at 500_094 > 500_000.
        assert!(atlas_2.tile_in_bounds(3905, -3906));
        assert!(!atlas_2.tile_in_bounds(3906, 0));
        assert!(!atlas_2.tile_in_bounds(-3907, 0));

        let req = MapTilesRequestMsg {
            tiles: vec![
                MapTileRequestEntry {
                    tile_x: 5000,
                    tile_z: 0,
                    known_revision: 0,
                },
                MapTileRequestEntry {
                    tile_x: 0,
                    tile_z: 0,
                    known_revision: 0,
                },
                MapTileRequestEntry {
                    tile_x: 0,
                    tile_z: -5000,
                    known_revision: 0,
                },
            ],
        };
        let res = atlas_2.handle_tiles_request(&req, |_, _| flat_ground_cell(DEFAULT_GROUND_Y));
        assert_eq!(res.len(), 1);
        assert_eq!((res[0].tile_x, res[0].tile_z), (0, 0));
    }

    #[test]
    fn lru_eviction_keeps_hot_tiles_cached_when_cap_exceeded() {
        let mut atlas = MapSurfaceAtlas::new(2, DEFAULT_GROUND_Y);
        atlas.max_cached_tiles = 3;

        // Populate 3 tiles: (0,0), (1,0), (2,0).
        for tx in 0..3 {
            assert!(
                atlas
                    .get_or_build_tile(tx, 0, |_, _| flat_ground_cell(DEFAULT_GROUND_Y))
                    .is_some()
            );
        }
        assert_eq!(atlas.tiles.len(), 3);

        // Touch (0,0) via cache hit (no sampling) so (1,0) becomes the LRU entry.
        assert!(
            atlas
                .get_or_build_tile(0, 0, |_, _| panic!("hot tile must hit cache"))
                .is_some()
        );

        // Also touch (2,0) via known_revision match in handle_tiles_request.
        let keep_warm = MapTilesRequestMsg {
            tiles: vec![MapTileRequestEntry {
                tile_x: 2,
                tile_z: 0,
                known_revision: 1,
            }],
        };
        assert!(
            atlas
                .handle_tiles_request(&keep_warm, |_, _| panic!("up-to-date tile must not sample"))
                .is_empty()
        );

        // Insert (3,0) -> must evict (1,0) and keep (0,0), (2,0), (3,0) cached.
        assert!(
            atlas
                .get_or_build_tile(3, 0, |_, _| flat_ground_cell(DEFAULT_GROUND_Y))
                .is_some()
        );
        assert_eq!(atlas.tiles.len(), 3);
        assert!(atlas.tile_revision(1, 0).is_none(), "LRU tile (1,0) must be evicted");
        assert!(atlas.tile_revision(0, 0).is_some(), "hot tile (0,0) must stay cached");
        assert!(atlas.tile_revision(2, 0).is_some(), "warm tile (2,0) must stay cached");
        assert!(atlas.tile_revision(3, 0).is_some(), "new tile (3,0) must be cached");

        // Accessing (0,0) and (3,0) must still hit cache without rebuilding.
        assert!(
            atlas
                .get_or_build_tile(0, 0, |_, _| panic!("(0,0) must still be cached"))
                .is_some()
        );
        assert!(
            atlas
                .get_or_build_tile(3, 0, |_, _| panic!("(3,0) must still be cached"))
                .is_some()
        );
    }

    #[test]
    fn sample_column_scans_elevated_terrain_above_zero_instead_of_clamping_to_minus_19() {
        // Real world column (e.g. novodonbass) with underground stone down to -64 and grass at y = 63.
        let grass_y64 = sample_column_with(DEFAULT_GROUND_Y, |by| match by {
            64 => Some(("short_grass", false)),
            63 => Some(("grass_block", true)),
            -64..=62 => Some(("stone", true)),
            _ => None,
        });
        assert_eq!(grass_y64.top_y, 64);
        assert_eq!(grass_y64.top_rgb, classify_block_visual("grass_block").0);
        assert_eq!(grass_y64.surface_flags, SURFACE_FLAG_NONE);

        // Low elevated road at y = 11 over stone -> reports top_y = 12 with ROAD flag.
        let road_y12 = sample_column_with(DEFAULT_GROUND_Y, |by| match by {
            11 => Some(("gray_concrete", true)),
            -64..=10 => Some(("stone", true)),
            _ => None,
        });
        assert_eq!(road_y12.top_y, 12);
        assert_eq!(road_y12.surface_flags, SURFACE_FLAG_ROAD_OR_CONCRETE);

        // Tall building roof at y = 148 -> reports top_y = 149 with brick color.
        let roof = sample_column_with(DEFAULT_GROUND_Y, |by| match by {
            148 => Some(("bricks", true)),
            -64..=147 => Some(("stone", true)),
            _ => None,
        });
        assert_eq!(roof.top_y, 149);
        assert_eq!(roof.top_rgb, classify_block_visual("bricks").0);
    }

    #[test]
    fn sample_mcrs_column_scans_real_dimension_sections_for_elevated_and_flat_worlds() {
        use bevy_ecs::system::SystemState;
        use bevy_ecs::world::World;
        use mcrs_minecraft_engine_registries::test_corpus;
        use mcrs_minecraft_engine_world::palette::{ChunkBlocks, SectionStates};
        use mcrs_minecraft_engine_world::world::dimension::DimensionTypeConfig;
        use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;
        use mcrs_minecraft_engine_world::world::storage::view::WorldView;

        let (blocks, _) = test_corpus();
        let stone = blocks.default_state("minecraft:stone").unwrap();
        let dirt = blocks.default_state("minecraft:dirt").unwrap();
        let grass = blocks.default_state("minecraft:grass_block").unwrap();
        let bedrock = blocks.default_state("minecraft:bedrock").unwrap();
        let water = blocks.default_state("minecraft:water").unwrap();

        let mut world = World::new();
        let mut index = SectionIndex::new();
        let mut land = |spos: SectionPos, states: SectionStates| {
            let entity = world.spawn_empty().id();
            index.insert(spos, entity);
            index.land(spos, entity, ChunkBlocks::new(states), None, false);
        };

        // 1) Elevated novodonbass-like chunk (0, *, 0): stone at y=-32..-17 (sy=-2) and y=48..63 (sy=3),
        //    grass at (4, 64, 8), water at (6, 65, 8), air sky above (sy=5).
        land(SectionPos::new(0, -2, 0), SectionStates::homogeneous(stone));
        land(SectionPos::new(0, 3, 0), SectionStates::homogeneous(stone));
        let mut s4 = SectionStates::homogeneous(BlockStateId::AIR);
        s4.set(LocalPos::new(4, 0, 8), grass);
        s4.set(LocalPos::new(6, 1, 8), water);
        land(SectionPos::new(0, 4, 0), s4);
        land(
            SectionPos::new(0, 5, 0),
            SectionStates::homogeneous(BlockStateId::AIR),
        );

        // 2) Low elevated terrain at y = 11 -> top_y = 12 in chunk (1, 0, 1).
        let mut s_low = SectionStates::homogeneous(BlockStateId::AIR);
        s_low.set(LocalPos::new(4, 11, 4), grass);
        land(SectionPos::new(1, 0, 1), s_low);

        // 3) Flat proving-ground column at negative coords (-5, *, -3) and crater at (-5, *, -4)
        //    in section (-1, -4, -1) where base_y = -64, lx = 11, lz = 13 / 12.
        let mut s_flat = SectionStates::homogeneous(BlockStateId::AIR);
        s_flat.set(LocalPos::new(11, 0, 13), bedrock);
        s_flat.set(LocalPos::new(11, 1, 13), dirt);
        s_flat.set(LocalPos::new(11, 2, 13), dirt);
        s_flat.set(LocalPos::new(11, 3, 13), grass);
        s_flat.set(LocalPos::new(11, 0, 12), bedrock);
        s_flat.set(LocalPos::new(11, 2, 12), dirt);
        land(SectionPos::new(-1, -4, -1), s_flat);

        let dim = world
            .spawn((index, DimensionTypeConfig::new(-64, 384)))
            .id();
        let mut state: SystemState<WorldView> = SystemState::new(&mut world);
        let world_view = state.get_mut(&mut world).expect("valid WorldView");
        let view = world_view.get(dim).expect("dimension view");

        // Elevated grass at (4, 64, 8) -> top_y = 65 (NOT underground stone at -19!).
        let elev_grass = sample_mcrs_column_opt(&view, blocks, 4, 8, DEFAULT_GROUND_Y)
            .expect("elevated grass column must resolve");
        assert_eq!(elev_grass.top_y, 65);
        assert_eq!(elev_grass.top_rgb, classify_block_visual("grass_block").0);

        // Uniform solid stone section top at (0, 63, 0) -> top_y = 64 via uniform fast-path.
        let uniform_stone = sample_mcrs_column_opt(&view, blocks, 0, 0, DEFAULT_GROUND_Y)
            .expect("uniform stone section must resolve");
        assert_eq!(uniform_stone.top_y, 64);
        assert_eq!(uniform_stone.top_rgb, classify_block_visual("stone").0);

        // Elevated water at (6, 65, 8) -> top_y = 66 with WATER flag.
        let elev_water = sample_mcrs_column_opt(&view, blocks, 6, 8, DEFAULT_GROUND_Y)
            .expect("elevated water column must resolve");
        assert_eq!(elev_water.top_y, 66);
        assert_eq!(elev_water.surface_flags, SURFACE_FLAG_WATER);

        // Low elevated grass at (20, 11, 20) -> top_y = 12.
        let low_grass = sample_mcrs_column_opt(&view, blocks, 20, 20, DEFAULT_GROUND_Y)
            .expect("y=12 grass column must resolve");
        assert_eq!(low_grass.top_y, 12);
        assert_eq!(low_grass.top_rgb, classify_block_visual("grass_block").0);

        // Flat proving-ground grass at (-5, -61, -3) -> top_y = -60 matching flat_ground_cell.
        let flat_grass = sample_mcrs_column_opt(&view, blocks, -5, -3, DEFAULT_GROUND_Y)
            .expect("proving ground column must resolve");
        assert_eq!(flat_grass, flat_ground_cell(DEFAULT_GROUND_Y));

        // Flat proving-ground crater exposing dirt at (-5, -62, -4) -> top_y = -61 + CRATER_SCORCH.
        let flat_crater = sample_mcrs_column_opt(&view, blocks, -5, -4, DEFAULT_GROUND_Y)
            .expect("proving ground crater column must resolve");
        assert_eq!(flat_crater.top_y, -61);
        assert_ne!(flat_crater.surface_flags & SURFACE_FLAG_CRATER_SCORCH, 0);

        // Unloaded column returns None from _opt and respects caller fallback height in sample_mcrs_column.
        assert!(sample_mcrs_column_opt(&view, blocks, 500, 500, DEFAULT_GROUND_Y).is_none());
        assert_eq!(
            sample_mcrs_column(&view, blocks, 500, 500, 64),
            flat_ground_cell(64)
        );
    }

    #[test]
    fn handle_tiles_request_budgeted_caps_cold_builds_without_blocking_cached_hits() {
        let mut atlas = MapSurfaceAtlas::new(2, DEFAULT_GROUND_Y);
        assert!(
            atlas
                .get_or_build_tile(0, 0, |_, _| flat_ground_cell(64))
                .is_some()
        );
        assert!(
            atlas
                .get_or_build_tile(5, 0, |_, _| flat_ground_cell(64))
                .is_some()
        );

        let req = MapTilesRequestMsg {
            tiles: vec![
                MapTileRequestEntry {
                    tile_x: 0,
                    tile_z: 0,
                    known_revision: 0,
                },
                MapTileRequestEntry {
                    tile_x: 1,
                    tile_z: 0,
                    known_revision: 0,
                },
                MapTileRequestEntry {
                    tile_x: 2,
                    tile_z: 0,
                    known_revision: 0,
                },
                MapTileRequestEntry {
                    tile_x: 3,
                    tile_z: 0,
                    known_revision: 0,
                },
                MapTileRequestEntry {
                    tile_x: 4,
                    tile_z: 0,
                    known_revision: 0,
                },
                MapTileRequestEntry {
                    tile_x: 5,
                    tile_z: 0,
                    known_revision: 0,
                },
            ],
        };

        let (batch1, built1) = atlas.handle_tiles_request_budgeted(&req, 2, |_, _| flat_ground_cell(64));
        assert_eq!(built1, 2);
        let coords1: Vec<(i32, i32)> = batch1.iter().map(|c| (c.tile_x, c.tile_z)).collect();
        assert_eq!(coords1, vec![(0, 0), (1, 0), (2, 0), (5, 0)]);
        assert!(atlas.tile_revision(3, 0).is_none());
        assert!(atlas.tile_revision(4, 0).is_none());

        // Subsequent tick builds the two deferred tiles.
        let req2 = MapTilesRequestMsg {
            tiles: vec![
                MapTileRequestEntry {
                    tile_x: 3,
                    tile_z: 0,
                    known_revision: 0,
                },
                MapTileRequestEntry {
                    tile_x: 4,
                    tile_z: 0,
                    known_revision: 0,
                },
            ],
        };
        let (batch2, built2) = atlas.handle_tiles_request_budgeted(&req2, 2, |_, _| flat_ground_cell(64));
        assert_eq!(built2, 2);
        assert_eq!(batch2.len(), 2);
        assert_eq!(atlas.tile_revision(3, 0), Some(1));
        assert_eq!(atlas.tile_revision(4, 0), Some(1));
    }
}
