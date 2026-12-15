//! World-anchored precipitation. Cache only the first exposed surface in
//! each nearby column, including transparent roofs. No screen-space overlay.
use super::{ExtractedVfx, MAX_PARTICLES, Particle, ParticleKind};
use crate::render::atmosphere::{BiomeClimate, BiomeClimateTable, PrecipitationKind};
use crate::render::config::Sector0ShaderPreset;
use bevy::prelude::*;
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_block::fluid_keys::Fluid;
use mcrs_minecraft_client_world::column::Column;
use mcrs_minecraft_client_world::column_change::ColumnChange;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::joined_game::CurrentDimension;
use mcrs_minecraft_render::CameraOrigin;
use mcrs_minecraft_volume::BiomeVolume;
use mcrs_voxel::{BlockPos, ColumnPos, LocalPos, SectionPos};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
pub(in crate::render) struct Surface {
    pub(in crate::render) top: f32,
    pub(in crate::render) water: bool,
    pub(in crate::render) biome_id: Option<u16>,
}

type Tile = [Option<Surface>; 256];

#[derive(Resource)]
pub(crate) struct Roofs {
    tiles: HashMap<ColumnPos, Tile>,
    filled_sections: HashSet<SectionPos>,
    climate_gen: u64,
    last_cover_key: Option<(i32, i32, i32, u64)>,
    motion: Motion,
    sky_light: bool,
}

impl Default for Roofs {
    fn default() -> Self {
        Self {
            tiles: HashMap::new(),
            filled_sections: HashSet::new(),
            climate_gen: 0,
            last_cover_key: None,
            motion: Motion::default(),
            sky_light: true,
        }
    }
}

impl Roofs {
    fn surface_at(&self, x: i32, z: i32) -> Option<Surface> {
        let pos = ColumnPos::new(x.div_euclid(16), z.div_euclid(16));
        let idx = (z.rem_euclid(16) * 16 + x.rem_euclid(16)) as usize;
        *self.tiles.get(&pos)?.get(idx)?
    }

    pub(crate) fn is_sheltered_at(&self, p: glam::DVec3) -> bool {
        p.is_finite()
            && self
                .surface_at(p.x.floor() as i32, p.z.floor() as i32)
                .is_some_and(|s| f64::from(s.top) > p.y)
    }

    /// Exports a 32x32 world-space roof height grid encoded as IEEE-754 binary16 into `out_f16`.
    /// Columns with no cached surface are encoded as `-1000.0` (unobstructed sky).
    pub(crate) fn export_roof_height_grid_32x32(
        &self,
        origin_x: i32,
        origin_z: i32,
        cell_blocks: i32,
        out_f16: &mut [u16; 1024],
    ) {
        let step = cell_blocks.max(1);
        for gz in 0..32i32 {
            let wz = origin_z.saturating_add(gz.saturating_mul(step));
            let row = (gz as usize) * 32;
            for gx in 0..32i32 {
                let wx = origin_x.saturating_add(gx.saturating_mul(step));
                let height = self
                    .surface_at(wx, wz)
                    .map(|s| s.top)
                    .filter(|v| v.is_finite())
                    .unwrap_or(-1000.0);
                if let Some(slot) = out_f16.get_mut(row + gx as usize) {
                    *slot = f32_to_f16_bits(height);
                }
            }
        }
    }
}

/// Converts finite `f32` to IEEE-754 binary16 bits (round-to-nearest-even).
/// Clamps overflow to `±65504.0` and maps `NaN` to `+0.0` so GPU `R16Float` textures stay finite.
#[must_use]
pub(crate) fn f32_to_f16_bits(v: f32) -> u16 {
    if v.is_nan() {
        return 0;
    }
    let clamped = v.clamp(-65_504.0, 65_504.0);
    let bits = clamped.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let frac = bits & 0x007F_FFFF;

    // Normal binary16 range (biased exponent >= 1 => f32 exponent >= 113).
    let h_exp = exp - 112;
    if h_exp >= 1 {
        let mant = frac >> 13;
        let rem = frac & 0x1FFF;
        let round_up = rem > 0x1000 || (rem == 0x1000 && (mant & 1) != 0);
        let rounded = mant + u32::from(round_up);
        if rounded >= 0x400 {
            let next_exp = h_exp + 1;
            if next_exp >= 31 {
                return sign | 0x7BFF;
            }
            return sign | ((next_exp as u16) << 10);
        }
        return sign | ((h_exp as u16) << 10) | (rounded as u16);
    }

    // Too small to round up even to the minimum binary16 subnormal (2^-24).
    if exp < 102 {
        return sign;
    }

    // Subnormal binary16 (102 <= exp <= 112 => shift in 14..=24).
    let sig = frac | 0x0080_0000;
    let shift = (126 - exp) as u32;
    let half = 1u32 << (shift - 1);
    let mask = (1u32 << shift) - 1;
    let mant = sig >> shift;
    let rem = sig & mask;
    let round_up = rem > half || (rem == half && (mant & 1) != 0);
    let out_mant = mant + u32::from(round_up);
    sign | (out_mant as u16)
}

/// Rain on the driver's window must stop under the same roofs as world rain.
pub(in crate::render) fn camera_sheltered(main: &bevy::render::MainWorld) -> bool {
    let (Some(roofs), Some(origin)) = (
        main.get_resource::<Roofs>(),
        main.get_resource::<CameraOrigin>(),
    ) else {
        return false;
    };
    let p = origin.section.as_dvec3() * 16. + origin.offset.as_dvec3();
    roofs
        .surface_at(p.x.floor() as i32, p.z.floor() as i32)
        .is_some_and(|s| f64::from(s.top) > p.y)
}

/// True when the camera is outdoors under open sky in a snow-precipitating column.
pub(in crate::render) fn camera_in_snow(main: &bevy::render::MainWorld) -> bool {
    camera_precipitation_kind(main) == PrecipitationKind::Snow
}

/// True when the camera is outdoors under open sky in a liquid-rain column.
pub(in crate::render) fn camera_in_rain(main: &bevy::render::MainWorld) -> bool {
    camera_precipitation_kind(main) == PrecipitationKind::Rain
}

fn camera_precipitation_kind(main: &bevy::render::MainWorld) -> PrecipitationKind {
    let (Some(roofs), Some(origin)) = (
        main.get_resource::<Roofs>(),
        main.get_resource::<CameraOrigin>(),
    ) else {
        return PrecipitationKind::None;
    };
    if !roofs.sky_light {
        return PrecipitationKind::None;
    }
    let p = origin.section.as_dvec3() * 16. + origin.offset.as_dvec3();
    if !p.is_finite() {
        return PrecipitationKind::None;
    }
    let Some(surface) = roofs.surface_at(p.x.floor() as i32, p.z.floor() as i32) else {
        return PrecipitationKind::None;
    };
    if f64::from(surface.top) > p.y {
        return PrecipitationKind::None;
    }
    let climates = main.get_resource::<BiomeClimateTable>();
    let eval_y = (p.y.floor() as i32).max(surface.top.floor() as i32);
    column_precipitation(surface, eval_y, climates, roofs.sky_light)
}

/// Evaluates precipitation kind for a single column at `eval_y` from real session biome climate.
/// Falls back to Rain when biome or climate registry data is unknown/unavailable so a stray snow
/// or ice block never flips a whole region to snow.
pub(in crate::render) fn column_precipitation(
    surface: Surface,
    eval_y: i32,
    climates: Option<&BiomeClimateTable>,
    sky_light: bool,
) -> PrecipitationKind {
    if !sky_light {
        return PrecipitationKind::None;
    }
    if let (Some(table), Some(biome_id)) = (climates, surface.biome_id)
        && let Some(climate) = table.climate(biome_id)
    {
        return climate.precipitation_at(eval_y, BiomeClimate::OVERWORLD_SEA_LEVEL);
    }
    PrecipitationKind::Rain
}

/// Identifies snowy/icy blocks and returns `(is_snowy, optional_snow_layer_height)`.
pub(in crate::render) fn is_snowy_block(
    blocks: &Blocks,
    id: mcrs_voxel::BlockStateId,
) -> (bool, f32) {
    let Some(entry) = blocks.owner(id) else {
        return (false, 0.0);
    };
    let name = entry.identifier.as_str();
    let short = name.rsplit(':').next().unwrap_or(name);
    if short == "snow" {
        let layers = entry
            .value_of(id, "layers")
            .and_then(|v| {
                (1u8..=8).find(|&n| {
                    let s = [b'0' + n];
                    std::str::from_utf8(&s).is_ok_and(|txt| v.renders_to(txt))
                })
            })
            .unwrap_or(1);
        return (true, f32::from(layers) / 8.0);
    }
    if matches!(
        short,
        "snow_block" | "powder_snow" | "ice" | "packed_ice" | "blue_ice" | "frosted_ice"
    ) {
        return (true, 0.0);
    }
    let snowy_prop = entry
        .value_of(id, "snowy")
        .is_some_and(|v| v.renders_to("true"));
    (snowy_prop, 0.0)
}

pub(in crate::render) fn scan(column: &Column, blocks: &Blocks) -> Tile {
    scan_inner(column, blocks, None)
}

fn scan_with_biomes(
    column: &Column,
    blocks: &Blocks,
    col_pos: ColumnPos,
    columns: &ColumnStore,
    filled_sections: &HashSet<SectionPos>,
) -> Tile {
    scan_inner(column, blocks, Some((col_pos, columns, filled_sections)))
}

fn scan_inner(
    column: &Column,
    blocks: &Blocks,
    biome_ctx: Option<(ColumnPos, &ColumnStore, &HashSet<SectionPos>)>,
) -> Tile {
    let mut tile = [None; 256];
    // Scan occupied sections only. Flat worlds can have twenty empty ones.
    let layers: Vec<_> = column
        .sections()
        .filter_map(|(y, sec)| Some((y, sec?)))
        .collect();
    for (layer_idx, &(sy, sec)) in layers.iter().enumerate().rev() {
        for (i, dst) in tile.iter_mut().enumerate() {
            if dst.is_some() {
                continue;
            }
            for y in (0..16u8).rev() {
                let lx = (i % 16) as u8;
                let lz = (i / 16) as u8;
                let idx = LocalPos::new(lx, y, lz).index();
                let Some(&id) = sec.blocks.get(idx) else {
                    continue;
                };
                let state = blocks.state(id);
                if state.flags.contains(BlockStateFlags::IS_AIR) {
                    continue;
                }
                let (_, snow_layer_h) = is_snowy_block(blocks, id);
                // Use the collision shape for transparent roofs and partial
                // blocks. Top and bottom slabs must end rain at different Y.
                let solid_height = blocks
                    .shape(state.collision_shape)
                    .iter()
                    .map(|b| b.max.y)
                    .fold(0.0_f32, f32::max)
                    .max(snow_layer_h);
                let water = solid_height < 0.88
                    && state.fluid.is_some_and(|f| f.fluid == Fluid::Water.id());
                if !water && solid_height <= 0. {
                    continue;
                }
                let depth = if water { 0.88 } else { solid_height };
                let block_y = sy * 16 + i32::from(y);
                let biome_id = biome_ctx.and_then(|(col_pos, columns, filled)| {
                    let wx = col_pos.x * 16 + i32::from(lx);
                    let wz = col_pos.z * 16 + i32::from(lz);
                    let sp = SectionPos::new(col_pos.x, sy, col_pos.z);
                    if !filled.contains(&sp) {
                        return columns.biome_at(BlockPos::new(wx, block_y, wz)).ok();
                    }
                    // Client-synthesized sections from local block edits default to biome 0;
                    // read the received biome from the nearest server section below.
                    layers[..layer_idx]
                        .iter()
                        .rev()
                        .find(|&&(below_sy, _)| {
                            !filled.contains(&SectionPos::new(col_pos.x, below_sy, col_pos.z))
                        })
                        .and_then(|&(below_sy, _)| {
                            columns
                                .biome_at(BlockPos::new(wx, below_sy * 16 + 15, wz))
                                .ok()
                        })
                        .or_else(|| columns.biome_at(BlockPos::new(wx, block_y, wz)).ok())
                });
                *dst = Some(Surface {
                    top: block_y as f32 + depth,
                    water,
                    biome_id,
                });
                break;
            }
        }
        if tile.iter().all(Option::is_some) {
            break;
        }
    }
    tile
}

#[allow(clippy::too_many_arguments)]
pub(super) fn refresh(
    mut ended: MessageReader<mcrs_minecraft_network::client::ConnectionEnded>,
    mut changes: MessageReader<ColumnChange>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    origin: Option<Res<CameraOrigin>>,
    climates: Option<Res<BiomeClimateTable>>,
    dimension: Query<&CurrentDimension>,
    mut atmosphere: ResMut<super::Sector0AtmosphereState>,
    mut roofs: ResMut<Roofs>,
    time: Option<Res<Time>>,
) {
    if ended.read().next().is_some() {
        roofs.tiles.clear();
        roofs.filled_sections.clear();
        roofs.last_cover_key = None;
    }
    if let Some(time) = time {
        roofs
            .motion
            .advance(time.delta_secs_f64(), atmosphere.thunder_level);
        roofs.motion.elapsed = time.elapsed_secs_f64();
    }
    let mut roofs_dirty = false;
    for change in changes.read() {
        roofs_dirty = true;
        match *change {
            ColumnChange::Arrived(p, _) | ColumnChange::Departed(p, _) => {
                roofs.tiles.remove(&p);
                roofs
                    .filled_sections
                    .retain(|sp| sp.x != p.x || sp.z != p.z);
            }
            ColumnChange::Reblocked(p, _) => {
                roofs
                    .tiles
                    .remove(&ColumnPos::new(p.x.div_euclid(16), p.z.div_euclid(16)));
            }
            ColumnChange::Filled(sp) => {
                roofs.filled_sections.insert(sp);
                roofs.tiles.remove(&ColumnPos::new(sp.x, sp.z));
            }
            _ => {}
        }
    }
    let (Some(columns), Some(blocks), Some(origin)) = (columns, blocks, origin) else {
        roofs.tiles.clear();
        roofs.filled_sections.clear();
        roofs.last_cover_key = None;
        atmosphere.set_snow_cover_target(0.0);
        atmosphere.set_rain_cover_target(1.0);
        return;
    };
    let dim = dimension.single().ok();
    roofs.sky_light = match climates.as_deref() {
        Some(table) => table.dimension_has_skylight(dim),
        None => dim.is_none_or(|d| {
            let key = d.key.as_str();
            key != "minecraft:the_nether" && key != "minecraft:the_end"
        }),
    };
    let climate_gen = climates.as_deref().map_or(0, BiomeClimateTable::generation);
    if blocks.is_changed() || roofs.climate_gen != climate_gen {
        roofs.tiles.clear();
        roofs.climate_gen = climate_gen;
        roofs_dirty = true;
    }
    let center = origin.section;
    let range = if atmosphere.rain_level > 0.02 { 2 } else { 0 };
    roofs
        .tiles
        .retain(|p, _| p.x.abs_diff(center.x) <= 2 && p.z.abs_diff(center.z) <= 2);
    for z in center.z - range..=center.z + range {
        for x in center.x - range..=center.x + range {
            let pos = ColumnPos::new(x, z);
            if let Some(col) = columns.get(pos)
                && !roofs.tiles.contains_key(&pos)
            {
                let tile = scan_with_biomes(col, &blocks, pos, &columns, &roofs.filled_sections);
                roofs.tiles.insert(pos, tile);
                roofs_dirty = true;
            }
        }
    }
    let cam = origin.section.as_dvec3() * 16.0 + origin.offset.as_dvec3();
    if cam.is_finite() {
        let cx = cam.x.floor() as i32;
        let cy = cam.y.floor() as i32;
        let cz = cam.z.floor() as i32;
        let cover_key = (cx >> 1, cy >> 1, cz >> 1, climate_gen ^ u64::from(roofs.sky_light));
        if roofs_dirty || roofs.last_cover_key != Some(cover_key) {
            roofs.last_cover_key = Some(cover_key);
            let mut total = 0u32;
            let mut snow_cols = 0u32;
            let mut rain_cols = 0u32;
            for dz in (-10..=10).step_by(2) {
                for dx in (-10..=10).step_by(2) {
                    if let Some(s) = roofs.surface_at(cx + dx, cz + dz) {
                        total += 1;
                        let eval_y = cy.max(s.top.floor() as i32);
                        match column_precipitation(s, eval_y, climates.as_deref(), roofs.sky_light) {
                            PrecipitationKind::Snow => snow_cols += 1,
                            PrecipitationKind::Rain => rain_cols += 1,
                            PrecipitationKind::None => {}
                        }
                    }
                }
            }
            let (snow_frac, rain_frac) = if total > 0 {
                (
                    snow_cols as f32 / total as f32,
                    rain_cols as f32 / total as f32,
                )
            } else {
                (0.0, 1.0)
            };
            atmosphere.set_snow_cover_target(snow_frac);
            atmosphere.set_rain_cover_target(rain_frac);
        }
    }
}

pub(super) fn precipitation_radius(preset: Sector0ShaderPreset) -> i32 {
    match preset {
        Sector0ShaderPreset::High => 15,
        Sector0ShaderPreset::Medium => 12,
        _ => 9,
    }
}

fn hash(x: i32, z: i32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x9e3779b9) ^ (z as u32).wrapping_mul(0x85ebca6b);
    h = (h ^ (h >> 16)).wrapping_mul(0x7feb352d);
    h = (h ^ (h >> 15)).wrapping_mul(0x846ca68b);
    h ^ (h >> 16)
}

// The mean drift is an integral of weather over *frame intervals*.
// Advect two infinite world lattices at different speeds, never re-seed
// on a camera section change or multiply a live gust by session age.
#[derive(Clone, Copy, Default)]
struct Motion {
    elapsed: f64,
    wind_sec: f64,
    airborne: f64,
    blowing: f64,
    extra_fall: f64,
}

impl Motion {
    fn advance(&mut self, dt: f64, storm: f32) {
        if dt <= 0. || !dt.is_finite() || !storm.is_finite() {
            return;
        }
        let storm = f64::from(storm.clamp(0., 1.));
        let base = 0.59 * (1. + 4.4 * storm);
        self.airborne += dt * base * (0.45 + 0.55 * storm);
        self.blowing += dt * base * 1.60;
        self.extra_fall += dt * 1.45 * storm;
    }

    #[cfg(test)]
    fn steady(elapsed: f64, storm: f32) -> Self {
        let mut motion = Self {
            elapsed,
            wind_sec: crate::render::wind::seconds(None, 0., elapsed),
            ..default()
        };
        motion.advance(elapsed, storm);
        motion
    }

    fn phase(self, x: f64, z: f64) -> f64 {
        // Match the travelling canopy wave before reducing to f32, including
        // in negative coordinates and far from the origin.
        ((x * 4. + z * 3.).rem_euclid(128.) * (std::f64::consts::TAU / 128.)) - 1.65 * self.wind_sec
    }
}

// Shifting exactly one cell changes the enumerated source index, not its
// seed. Adjacent camera disks see the same particles in their common area.
#[derive(Clone, Copy)]
struct Lattice {
    east: f64,
    south: f64,
    shift_x: i32,
    shift_z: i32,
    scale: f64,
}

impl Lattice {
    fn new(travel: f64, scale: f64) -> Self {
        let east = travel * 0.8;
        let south = travel * 0.6;
        Self {
            east: east - east.round(),
            south: south - south.round(),
            shift_x: east.round() as i64 as i32,
            shift_z: south.round() as i64 as i32,
            scale,
        }
    }

    fn at(self, x: i32, z: i32, low: bool, motion: Motion) -> Option<Stream> {
        let sx = x.wrapping_sub(self.shift_x);
        let sz = z.wrapping_sub(self.shift_z);
        if low && (sx ^ sz) & 1 != 0 {
            return None;
        }
        let seed = hash(sx, sz);
        let x = f64::from(x) + self.east + 0.12 + f64::from(sample(seed, 0)) * 0.76;
        let z = f64::from(z) + self.south + 0.12 + f64::from(sample(seed, 8)) * 0.76;
        let (sine, cosine) = motion.phase(x, z).sin_cos();
        // A bounded ripple along the mean flow. The canopy gust is a
        // sine; its integral at a fixed point is cosine / frequency.
        let gust_offset = self.scale * (0.20 / 1.65) * cosine;
        Some(Stream {
            seed,
            wx: x + 0.8 * gust_offset,
            wz: z + 0.6 * gust_offset,
            speed: (self.scale * (0.59 + 0.20 * sine)) as f32,
        })
    }
}

#[derive(Clone, Copy)]
struct Stream {
    seed: u32,
    wx: f64,
    wz: f64,
    speed: f32,
}

fn sample(seed: u32, bits: u32) -> f32 {
    ((seed >> bits) & 255) as f32 / 255.
}

pub(super) fn emit(world: &World, out: &mut ExtractedVfx) {
    if !out.config.sun_rays_and_weather
        || out.rain_level <= 0.02
        || !out.config.resolve().use_hdr_pipeline
        || world
            .get_resource::<crate::tactical::artillery::ArtilleryMapState>()
            .is_some_and(|m| m.open)
    {
        return;
    }
    let (Some(roofs), Some(origin)) = (
        world.get_resource::<Roofs>(),
        world.get_resource::<CameraOrigin>(),
    ) else {
        return;
    };
    if !roofs.sky_light {
        return;
    }
    let climates = world.get_resource::<BiomeClimateTable>();
    let radius = precipitation_radius(out.config.preset);
    let low = out.config.preset == Sector0ShaderPreset::Low;
    let center = origin.section.as_dvec3() * 16. + origin.offset.as_dvec3();
    if !center.is_finite() {
        return;
    }
    let cell = center.floor().as_ivec3();
    let motion = Motion {
        wind_sec: crate::render::wind::clock(world),
        ..roofs.motion
    };
    let cached_col = std::cell::Cell::new(None::<(ColumnPos, Option<&Tile>)>);
    emit_disk(
        out,
        motion,
        center,
        cell,
        radius,
        low,
        climates,
        roofs.sky_light,
        |qx, qz| {
            let pos = ColumnPos::new(qx.div_euclid(16), qz.div_euclid(16));
            let tile = match cached_col.get() {
                Some((p, t)) if p == pos => t,
                _ => {
                    let t = roofs.tiles.get(&pos);
                    cached_col.set(Some((pos, t)));
                    t
                }
            };
            let idx = (qz.rem_euclid(16) * 16 + qx.rem_euclid(16)) as usize;
            *tile?.get(idx)?
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn emit_disk(
    out: &mut ExtractedVfx,
    motion: Motion,
    center: bevy::math::DVec3,
    cell: IVec3,
    radius: i32,
    low: bool,
    climates: Option<&BiomeClimateTable>,
    sky_light: bool,
    lookup: impl Fn(i32, i32) -> Option<Surface>,
) {
    if !sky_light {
        return;
    }
    let precip_at = |x: i32, z: i32| -> Option<(Surface, PrecipitationKind)> {
        let surface = lookup(x, z)?;
        let eval_y = cell.y.max(surface.top.floor() as i32);
        let precip = column_precipitation(surface, eval_y, climates, sky_light);
        Some((surface, precip))
    };
    let mut any_snow = false;
    for dz in -radius..=radius {
        for dx in -radius..=radius {
            if dx * dx + dz * dz > radius * radius {
                continue;
            }
            let x = cell.x + dx;
            let z = cell.z + dz;
            if let Some((surface, precip)) = precip_at(x, z) {
                match precip {
                    PrecipitationKind::Rain => {
                        streaks(out, motion, center, x, z, surface, radius as f32);
                    }
                    PrecipitationKind::Snow => any_snow = true,
                    PrecipitationKind::None => {}
                }
            }
        }
    }
    if !any_snow {
        return;
    }
    let layers = SnowLayers::new(motion, out.thunder_level, radius as f32, low);
    // Enumerate a small padded source disk. Wind offsets and the cell's
    // jitter can move particles into view from just outside the eye disk.
    let extent = radius + 3;
    for dz in -extent..=extent {
        for dx in -extent..=extent {
            if dx * dx + dz * dz > extent * extent {
                continue;
            }
            layers.emit_column(out, center, cell.x + dx, cell.z + dz, &precip_at);
        }
    }
}

#[cfg(test)]
fn emit_snow_column(
    out: &mut ExtractedVfx,
    eye: bevy::math::DVec3,
    x: i32,
    z: i32,
    surface: Surface,
    radius: f32,
    low: bool,
) {
    let motion = Motion::steady(f64::from(out.time_sec), out.thunder_level);
    SnowLayers::new(motion, out.thunder_level, radius, low).emit_column(out, eye, x, z, &|_, _| {
        Some((surface, PrecipitationKind::Snow))
    });
}

struct SnowLayers {
    air: Lattice,
    ground: Lattice,
    motion: Motion,
    radius: f32,
    low: bool,
    storm: f32,
}

impl SnowLayers {
    fn new(motion: Motion, intensity: f32, radius: f32, low: bool) -> Self {
        let storm = intensity.clamp(0., 1.);
        let scale = 1. + 4.4 * f64::from(storm);
        Self {
            air: Lattice::new(motion.airborne, scale * (0.45 + 0.55 * f64::from(storm))),
            ground: Lattice::new(motion.blowing, scale * 1.60),
            motion,
            radius,
            low,
            storm,
        }
    }

    fn emit_column(
        &self,
        out: &mut ExtractedVfx,
        eye: bevy::math::DVec3,
        x: i32,
        z: i32,
        lookup: &impl Fn(i32, i32) -> Option<(Surface, PrecipitationKind)>,
    ) {
        if let Some(stream) = self.air.at(x, z, self.low, self.motion) {
            self.flakes(out, eye, stream, lookup, false);
            if !self.low && self.storm > 0.35 {
                let fine_stream = Stream {
                    seed: stream.seed.wrapping_mul(0x9e37_79b1) ^ 0x517c_c1b7,
                    wx: stream.wx + 0.43 * (sample(stream.seed, 12) as f64 - 0.5),
                    wz: stream.wz + 0.43 * (sample(stream.seed, 20) as f64 - 0.5),
                    speed: stream.speed * 1.12,
                };
                self.flakes(out, eye, fine_stream, lookup, true);
            }
        }
        if self.storm > 0.15
            && let Some(stream) = self.ground.at(x, z, self.low, self.motion)
        {
            self.ribbon(out, eye, stream, lookup);
            if self.storm > 0.28 {
                self.air_curtains(out, eye, stream, lookup);
            }
        }
    }

    fn flakes(
        &self,
        out: &mut ExtractedVfx,
        eye: bevy::math::DVec3,
        stream: Stream,
        lookup: &impl Fn(i32, i32) -> Option<(Surface, PrecipitationKind)>,
        fine_extra: bool,
    ) {
        let sample = |bits| sample(stream.seed, bits);
        let storm = self.storm;
        let base_fall = 1.40 + sample(16) * 0.80;
        let fall_speed = base_fall + 1.45 * storm;
        // Constant vertical period keeps particle positions strictly continuous
        // when storm intensity ramps while filling the full height of the frame.
        let period = if fine_extra { 3.8_f64 } else { 3.4_f64 };
        let phase = f64::from(sample(24)) * period
            - self.motion.elapsed * f64::from(base_fall)
            - self.motion.extra_fall;
        let first = ((eye.y - f64::from(self.radius) - phase) / period).ceil();
        let sway_amp = 0.24 * (1.0 - 0.65 * storm);
        let max_layers = if self.low {
            5
        } else if fine_extra {
            7
        } else {
            9
        };
        let sparse_prob = if self.low {
            0.74
        } else if fine_extra {
            0.22
        } else {
            (0.56 - 0.44 * storm).clamp(0.10, 0.56)
        };
        let extra_onset = if fine_extra {
            ((storm - 0.35) * 3.0).clamp(0.0, 1.0)
        } else {
            1.0
        };
        for i in 0..max_layers {
            let layer = first + f64::from(i);
            let y = phase + layer * period;
            if y >= eye.y + f64::from(self.radius) {
                break;
            }
            let sway_x = (y as f32 * 0.85 + sample(0) * std::f32::consts::TAU).sin() * sway_amp;
            let sway_z = (y as f32 * 0.72 + sample(8) * std::f32::consts::TAU).cos() * sway_amp;
            let wx = stream.wx + f64::from(sway_x);
            let wz = stream.wz + f64::from(sway_z);
            let horiz_sq = ((wx - eye.x).powi(2) + (wz - eye.z).powi(2)) as f32;
            let dist = (horiz_sq + (y - eye.y).powi(2) as f32).sqrt();
            if dist >= self.radius {
                continue;
            }
            // Keep fine snow denser across the whole volume in a blizzard while
            // gently thinning gentle snowfall near the lens.
            let close = ((5.5 - horiz_sq.sqrt()) * 1.15).clamp(0., 1.);
            let sparse = sample((layer.rem_euclid(24.) as u32 * 5) % 24) < sparse_prob;
            let visibility = if sparse { 1. - close * (1.0 - 0.45 * storm) } else { 1. };
            let fade =
                ((self.radius - dist) * 0.26).clamp(0., 1.) * ((dist - 0.90) * 1.15).clamp(0., 1.);
            let opacity = if fine_extra {
                0.56 + 0.24 * storm
            } else {
                0.66 + 0.26 * storm
            };
            let alpha = fade
                * (opacity + close * (0.92 - opacity))
                * out.rain_level
                * visibility
                * extra_onset;
            if alpha < 0.015 || out.particles.len() >= MAX_PARTICLES {
                continue;
            }
            // Fine Minecraft pixel snowflakes (~1.6-4.4 cm): stay crisp and tiny even right near the camera.
            let small = if fine_extra {
                0.008 + 0.005 * sample(16)
            } else {
                0.010 + 0.006 * sample(16)
            };
            let near_hi = if fine_extra {
                0.013 + 0.006 * sample(8)
            } else {
                0.017 + 0.008 * sample(8)
            };
            let size = small + close * (near_hi - small);
            let Some((surface, PrecipitationKind::Snow)) =
                lookup(wx.floor() as i32, wz.floor() as i32)
            else {
                continue;
            };
            if y - f64::from(size) < f64::from(surface.top) {
                continue;
            }
            out.particles.push(Particle {
                pos_world: [wx, y, wz],
                vel: [0.8 * stream.speed, -fall_speed, 0.6 * stream.speed],
                size,
                color_hdr: [0.94, 0.97, 1.03],
                alpha,
                kind: ParticleKind::Snow,
                rot_rad: sample(24) * std::f32::consts::TAU,
                gravity: 0.0,
                drag: 0.0,
                age: 0.0,
                lifetime: 1.0,
                grow_rate: 0.0,
                soft_fade: 0.0,
            });
        }
    }

    fn ribbon(
        &self,
        out: &mut ExtractedVfx,
        eye: bevy::math::DVec3,
        stream: Stream,
        lookup: &impl Fn(i32, i32) -> Option<(Surface, PrecipitationKind)>,
    ) {
        let sample = |bits| sample(stream.seed, bits);
        let threshold = if self.low { 0.82 } else { 0.58 };
        if sample(16) <= threshold || out.particles.len() >= MAX_PARTICLES {
            return;
        }
        let wx = stream.wx;
        let wz = stream.wz;
        let x = wx.floor() as i32;
        let z = wz.floor() as i32;
        let Some((surface, PrecipitationKind::Snow)) = lookup(x, z) else {
            return;
        };
        let y = surface.top + 0.14 + sample(8) * 0.96;
        let dist = (bevy::math::DVec3::new(wx, f64::from(y), wz) - eye).length() as f32;
        let fade =
            ((self.radius - dist) * 0.28).clamp(0.0, 1.0) * ((dist - 0.80) * 1.25).clamp(0.0, 1.0);
        let onset = ((self.storm - 0.15) * 4.).clamp(0., 1.);
        let alpha = fade * (0.24 + 0.28 * self.storm) * out.rain_level * onset;
        if alpha < 0.015 {
            return;
        }
        let size = 0.026 + 0.022 * sample(0);
        let half = 0.44 + 0.34 * sample(8);
        // Billboards can extend beyond their centre column. Exclude ribbons
        // straddling a roof, a wall corner or a change of precipitation.
        let rx = f64::from(half * 0.8 + size);
        let rz = f64::from(half * 0.6 + size);
        for qz in (wz - rz).floor() as i32..=(wz + rz).floor() as i32 {
            for qx in (wx - rx).floor() as i32..=(wx + rx).floor() as i32 {
                if (qx, qz) == (x, z) {
                    continue;
                }
                let Some((side, PrecipitationKind::Snow)) = lookup(qx, qz) else {
                    return;
                };
                if (side.top - surface.top).abs() > 0.5 || side.top >= y - size - 0.05 {
                    return;
                }
            }
        }
        out.particles.push(Particle {
            pos_world: [wx, f64::from(y), wz],
            vel: [0.8 * stream.speed, -0.04, 0.6 * stream.speed],
            size,
            color_hdr: [0.86, 0.91, 0.98],
            alpha,
            kind: ParticleKind::Snow,
            rot_rad: sample(24) * std::f32::consts::TAU,
            gravity: 0.0,
            drag: 0.0,
            age: 0.0,
            lifetime: 1.0,
            grow_rate: half,
            soft_fade: 0.22,
        });
    }

    /// Elevated sweeping snow-dust curtains across eye-level, buildings, and tree canopies.
    fn air_curtains(
        &self,
        out: &mut ExtractedVfx,
        eye: bevy::math::DVec3,
        stream: Stream,
        lookup: &impl Fn(i32, i32) -> Option<(Surface, PrecipitationKind)>,
    ) {
        let sample = |bits| sample(stream.seed, bits);
        let threshold = if self.low { 0.88 } else { 0.66 };
        if sample(8) <= threshold || out.particles.len() >= MAX_PARTICLES {
            return;
        }
        let wx = stream.wx;
        let wz = stream.wz;
        let x = wx.floor() as i32;
        let z = wz.floor() as i32;
        let Some((surface, PrecipitationKind::Snow)) = lookup(x, z) else {
            return;
        };
        let air_onset = ((self.storm - 0.28) * 2.5).clamp(0.0, 1.0);
        let period = 3.2_f64;
        let fall_speed = 0.85 + 0.45 * sample(16);
        let phase = f64::from(sample(0)) * period - self.motion.elapsed * f64::from(fall_speed);
        let min_y = f64::from(surface.top) + 1.45;
        let max_y = (eye.y + 8.5).max(min_y + 1.0);
        let first = ((min_y.max(eye.y - 3.5) - phase) / period).ceil();
        let bands = if self.low { 2 } else { 3 };
        let size = 0.036 + 0.032 * sample(24);
        let half = 0.64 + 0.46 * sample(0);
        let rx = f64::from(half * 0.8 + size);
        let rz = f64::from(half * 0.6 + size);

        for i in 0..bands {
            if out.particles.len() >= MAX_PARTICLES {
                break;
            }
            let y = phase + (first + f64::from(i)) * period;
            if y < min_y || y > max_y {
                continue;
            }
            let dist = (bevy::math::DVec3::new(wx, y, wz) - eye).length() as f32;
            if dist >= self.radius {
                continue;
            }
            let fade = ((self.radius - dist) * 0.22).clamp(0.0, 1.0)
                * ((dist - 1.1) * 0.85).clamp(0.0, 1.0);
            // Tie elevated blizzard curtains to the live travelling wind wave so gusts roll past in surges.
            let surge = (0.58 + 0.56 * self.motion.phase(wx, wz).sin() as f32).clamp(0.24, 1.18);
            let alpha = fade * (0.18 + 0.22 * self.storm) * surge * out.rain_level * air_onset;
            if alpha < 0.015 {
                continue;
            }
            let mut clear = true;
            'clearance: for qz in (wz - rz).floor() as i32..=(wz + rz).floor() as i32 {
                for qx in (wx - rx).floor() as i32..=(wx + rx).floor() as i32 {
                    let Some((side, PrecipitationKind::Snow)) = lookup(qx, qz) else {
                        clear = false;
                        break 'clearance;
                    };
                    if f64::from(side.top) >= y - f64::from(size) - 0.12 {
                        clear = false;
                        break 'clearance;
                    }
                }
            }
            if !clear {
                continue;
            }
            out.particles.push(Particle {
                pos_world: [wx, y, wz],
                vel: [
                    0.8 * stream.speed,
                    -0.24 * stream.speed,
                    0.6 * stream.speed,
                ],
                size,
                color_hdr: [0.88, 0.93, 1.0],
                alpha,
                kind: ParticleKind::Snow,
                rot_rad: (sample(16) + i as f32 * 0.37) * std::f32::consts::TAU,
                gravity: 0.0,
                drag: 0.0,
                age: 0.0,
                lifetime: 1.0,
                grow_rate: half,
                soft_fade: 0.42,
            });
        }
    }
}

// Use a fixed world phase for each stream. Moving the eye changes which
// drops are visible, never their height or their speed.
fn streaks(
    out: &mut ExtractedVfx,
    motion: Motion,
    eye: bevy::math::DVec3,
    x: i32,
    z: i32,
    surface: Surface,
    radius: f32,
) {
    let h = hash(x, z);
    let sample = |bits: u32| ((h >> bits) & 255) as f32 / 255.;
    let dx = 0.15 + sample(0) * 0.7;
    let dz = 0.15 + sample(8) * 0.7;
    let wx = f64::from(x) + f64::from(dx);
    let wz = f64::from(z) + f64::from(dz);
    let horizontal = ((wx - eye.x).powi(2) + (wz - eye.z).powi(2)) as f32;
    let speed = 10. + sample(16) * 4.;
    let period = 6.5;
    let phase = (f64::from(sample(24) * period) - motion.elapsed * f64::from(speed))
        .rem_euclid(f64::from(period)) as f32;
    let y0 = eye.y as f32;
    let first = phase + ((y0 - radius - phase) / period).ceil() * period;
    // Same +X/+Z direction, phase domain (16 texels/block) and gust
    // frequency as foliage.wgsl. Evaluating in world space avoids camera pops.
    let gust = 0.48 + 0.40 * motion.phase(f64::from(x), f64::from(z)).sin() as f32;
    let wind = (0.045 + 0.10 * gust) * (1. + 0.35 * out.rain_level + 0.3 * out.thunder_level);
    let mut draw = |kind: ParticleKind, y: f32, size: f32, half: f32, opacity: f32| {
        let dist = (horizontal + (y - y0).powi(2)).sqrt();
        let fade = ((radius - dist) * 0.32).clamp(0., 1.) * ((dist - 0.65) * 1.5).clamp(0., 1.);
        let alpha = fade * opacity * out.rain_level;
        if alpha < 0.015 || out.particles.len() >= MAX_PARTICLES {
            return;
        }
        out.particles.push(Particle {
            pos_world: [wx, f64::from(y), wz],
            vel: [0.8 * wind, half, 0.6 * wind],
            size,
            color_hdr: [0.40, 0.56, 0.75],
            alpha,
            kind,
            rot_rad: 0.,
            gravity: 0.,
            drag: 0.,
            age: 0.,
            lifetime: 1.,
            grow_rate: 0.,
            soft_fade: 0.,
        });
    };
    let half = 0.12 + 0.07 * sample(16);
    let storm = out.thunder_level.clamp(0., 1.);
    let base_opacity = 0.42 + 0.14 * storm;
    for i in 0..6 {
        let y = first + i as f32 * period;
        if y - half >= surface.top && y < y0 + radius {
            let near = horizontal < 12. && (y - y0).abs() < 2.8;
            let width = if near && sample(0) > 0.88 {
                0.022
            } else {
                0.009 + 0.005 * sample(8)
            };
            draw(ParticleKind::Rain, y, width, half, base_opacity);
        }
    }
    // A ring or a short pixel splash starts as the tip reaches the surface.
    let elapsed = (surface.top + half - phase).rem_euclid(period) / speed;
    if surface.water && elapsed < 0.32 {
        draw(
            ParticleKind::Ripple,
            surface.top + 0.014,
            0.05 + (0.61 + 0.12 * storm) * elapsed,
            0.,
            (0.62 + 0.14 * storm) * (1. - elapsed / 0.32),
        );
    } else if !surface.water && elapsed < 0.115 {
        let t = elapsed / 0.115;
        draw(
            ParticleKind::Splash,
            surface.top + 0.05 + (0.24 + 0.08 * storm) * t * (1. - t),
            0.050 + t * (0.048 + 0.016 * storm),
            0.,
            (0.54 + 0.16 * storm) * (1. - t),
        );
    }
    drop(draw);
    // In a thunderstorm, add a second denser wind-slanted pixel downpour layer inside the cell.
    if storm > 0.15 && radius > 9.5 {
        let h2 = hash(x ^ 0x2c1b_3c6d, z ^ 0x19a4_7f53);
        let s2 = |bits: u32| ((h2 >> bits) & 255) as f32 / 255.;
        let wx2 = f64::from(x) + f64::from(0.14 + s2(0) * 0.72);
        let wz2 = f64::from(z) + f64::from(0.14 + s2(8) * 0.72);
        let horiz2 = ((wx2 - eye.x).powi(2) + (wz2 - eye.z).powi(2)) as f32;
        let speed2 = 13.5 + s2(16) * 4.5;
        let period2 = 4.9;
        let phase2 = (f64::from(s2(24) * period2) - motion.elapsed * f64::from(speed2))
            .rem_euclid(f64::from(period2)) as f32;
        let first2 = phase2 + ((y0 - radius - phase2) / period2).ceil() * period2;
        let wind2 = wind * (1.28 + 0.25 * gust);
        let half2 = 0.16 + 0.08 * s2(16);
        let storm_onset = ((storm - 0.15) / 0.85).clamp(0., 1.);
        for i in 0..7 {
            let y = first2 + i as f32 * period2;
            if y - half2 >= surface.top && y < y0 + radius {
                let dist = (horiz2 + (y - y0).powi(2)).sqrt();
                let fade =
                    ((radius - dist) * 0.30).clamp(0., 1.) * ((dist - 0.70) * 1.4).clamp(0., 1.);
                let alpha = fade * (0.34 + 0.18 * gust) * storm_onset * out.rain_level;
                if alpha >= 0.015 && out.particles.len() < MAX_PARTICLES {
                    out.particles.push(Particle {
                        pos_world: [wx2, f64::from(y), wz2],
                        vel: [0.8 * wind2, half2, 0.6 * wind2],
                        size: 0.0085 + 0.0045 * s2(8),
                        color_hdr: [0.44, 0.60, 0.80],
                        alpha,
                        kind: ParticleKind::Rain,
                        rot_rad: 0.,
                        gravity: 0.,
                        drag: 0.,
                        age: 0.,
                        lifetime: 1.,
                        grow_rate: 0.,
                        soft_fade: 0.,
                    });
                }
            }
        }
        // Secondary storm splash bounce for crisp rainy ground mist in heavy downpours.
        let elapsed2 = (surface.top + half2 - phase2).rem_euclid(period2) / speed2;
        if !surface.water && elapsed2 < 0.12 && horiz2 < 120. && out.particles.len() < MAX_PARTICLES
        {
            let t = elapsed2 / 0.12;
            let y = surface.top + 0.06 + 0.28 * t * (1. - t);
            let dist = (horiz2 + (y - y0).powi(2)).sqrt();
            let fade = ((radius - dist) * 0.32).clamp(0., 1.) * ((dist - 0.65) * 1.5).clamp(0., 1.);
            let alpha = fade * 0.44 * (1. - t) * storm_onset * out.rain_level;
            if alpha >= 0.015 {
                out.particles.push(Particle {
                    pos_world: [wx2, f64::from(y), wz2],
                    vel: [0.8 * wind2, 0., 0.6 * wind2],
                    size: 0.056 + t * 0.052,
                    color_hdr: [0.46, 0.62, 0.80],
                    alpha,
                    kind: ParticleKind::Splash,
                    rot_rad: 0.,
                    gravity: 0.,
                    drag: 0.,
                    age: 0.,
                    lifetime: 1.,
                    grow_rate: 0.,
                    soft_fade: 0.,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::DVec3;

    fn snowy_snapshot(motion: Motion, storm: f32, eye: DVec3) -> Vec<Particle> {
        let table = BiomeClimateTable::from_test_entries(
            vec![Some(BiomeClimate {
                has_precipitation: true,
                base_temperature: 0.0,
                frozen_ocean: false,
            })],
            vec![Some(true)],
        );
        let mut out = ExtractedVfx {
            rain_level: 1.0,
            thunder_level: storm,
            time_sec: motion.elapsed as f32,
            ..default()
        };
        emit_disk(
            &mut out,
            motion,
            eye,
            eye.floor().as_ivec3(),
            15,
            false,
            Some(&table),
            true,
            |_, _| {
                Some(Surface {
                    top: 0.,
                    water: false,
                    biome_id: Some(0),
                })
            },
        );
        out.particles
    }

    fn max_step(a: &[Particle], b: &[Particle], eye: DVec3, ground: bool) -> f64 {
        // Only compare particles well inside the disk, away from the floor
        // and the change in sprite size near the camera. Match sprite seeds
        // and take the nearest layer instead of relying on submission order.
        let mut matched = 0;
        let mut missing = 0;
        let mut worst = 0.0_f64;
        for p in a {
            let at = DVec3::from_array(p.pos_world);
            let d = at - eye;
            if (p.soft_fade > 0.05) != ground
                || !(6.5..10.0).contains(&d.x.hypot(d.z))
                || (!ground && !(0.3..7.5).contains(&at.y))
            {
                continue;
            }
            let step = b
                .iter()
                .filter(|q| {
                    q.size == p.size && q.rot_rad == p.rot_rad && q.grow_rate == p.grow_rate
                })
                .map(|q| at.distance(DVec3::from_array(q.pos_world)))
                .fold(f64::INFINITY, f64::min);
            if step.is_finite() {
                worst = worst.max(step);
                matched += 1;
            } else {
                missing += 1;
            }
        }
        if missing > 0 {
            eprintln!(
                "ground={ground} matched={matched}, missing={missing}, worst finite step={worst:.5}"
            );
        }
        assert!(matched + missing >= 35, "too few candidate particles");
        if missing == 0 { worst } else { f64::INFINITY }
    }

    #[test]
    fn blizzard_frame_steps_stay_bounded_after_long_sessions_and_intensity_changes() {
        let eye = DVec3::new(-16.01, 2.0, 15.99);
        let mut max = 0.0_f64;
        for t in [600.0, 86_400.0] {
            let motion = Motion::steady(t, 0.8);
            let a = snowy_snapshot(motion, 0.8, eye);
            for storm in [0.8, 0.81] {
                let mut next = motion;
                next.advance(1. / 60., storm);
                next.elapsed += 1. / 60.;
                next.wind_sec = crate::render::wind::seconds(None, 0., next.elapsed);
                let b = snowy_snapshot(next, storm, eye);
                let flakes = max_step(&a, &b, eye, false);
                let ground = max_step(&a, &b, eye, true);
                eprintln!(
                    "t={t} storm={storm} max step in 1/60 s: flakes={flakes:.5}, ground={ground:.5}"
                );
                max = max.max(flakes).max(ground);
            }
        }
        assert!(max < 0.14, "snow teleported {max:.5} blocks between frames");
    }

    #[test]
    fn snow_seeds_in_view_do_not_depend_on_the_camera_section_or_disk_origin() {
        let eye = DVec3::new(-16.01, -0.01, 15.99);
        let motion = Motion::steady(600., 1.);
        let a = snowy_snapshot(motion, 1., eye);
        let b = snowy_snapshot(motion, 1., eye + DVec3::splat(0.02));
        for ground in [false, true] {
            let movement = max_step(&a, &b, eye, ground);
            assert!(movement < 1e-6, "camera jump moved snow by {movement:.6}");
        }
    }

    #[test]
    fn wrapped_world_wind_and_local_motion_stay_continuous_across_refresh_rates() {
        let eye = DVec3::new(29_998_960.0, 2.0, -29_998_960.0);
        let mut start = Motion::steady(86_400., 1.);
        start.wind_sec = 40. * std::f64::consts::PI - 0.002;
        let a = snowy_snapshot(start, 1., eye);
        for hz in [30, 60, 144] {
            let dt = 1. / f64::from(hz);
            let mut motion = start;
            motion.advance(dt, 1.);
            motion.elapsed += dt;
            motion.wind_sec = crate::render::wind::seconds(None, 0., start.wind_sec + dt);
            let b = snowy_snapshot(motion, 1., eye);
            for ground in [false, true] {
                let speed = max_step(&a, &b, eye, ground) / dt;
                assert!(
                    (1.0..8.5).contains(&speed),
                    "hz={hz}, ground={ground}, speed={speed}"
                );
            }
            for _ in 1..hz {
                motion.advance(dt, 1.);
            }
            assert!((motion.airborne - start.airborne - 0.59 * 5.4).abs() < 1e-7);
            assert!((motion.blowing - start.blowing - 0.59 * 5.4 * 1.60).abs() < 1e-7);
            assert!((motion.extra_fall - start.extra_fall - 1.45).abs() < 1e-7);
        }
    }

    #[test]
    fn drifting_snow_ribbons_never_cross_a_roof_corner_or_warm_biome_edge() {
        let mut out = ExtractedVfx {
            rain_level: 1.,
            thunder_level: 1.,
            ..default()
        };
        let layers = SnowLayers::new(Motion::steady(600., 1.), 1., 15., false);
        let eye = DVec3::new(0., 2., 0.);
        let lookup = |x, z| {
            Some((
                Surface {
                    top: if x >= 0 && z >= 0 { 6. } else { 0. },
                    water: false,
                    biome_id: None,
                },
                if z < -3 {
                    PrecipitationKind::Rain
                } else {
                    PrecipitationKind::Snow
                },
            ))
        };
        for x in -12..=12 {
            for z in -12..=12 {
                layers.emit_column(&mut out, eye, x, z, &lookup);
            }
        }
        let mut count = 0;
        for p in out.particles.iter().filter(|p| p.soft_fade > 0.05) {
            let [x, y, z] = p.pos_world;
            let rx = f64::from(0.8 * p.grow_rate);
            let rz = f64::from(0.6 * p.grow_rate);
            assert!(z - rz >= -3.);
            if y < 6. {
                assert!(x + rx < 0. || z + rz < 0.);
            } else if p.soft_fade < 0.30 {
                // Ground spindrift at y >= 6 only sits on top of the elevated roof.
                assert!(x - rx >= 0. && z - rz >= 0.);
            }
            count += 1;
        }
        assert!(count > 40);
    }

    #[test]
    fn roofs_clip_whole_streaks_and_only_the_exposed_surface_splashes() {
        for water in [true, false] {
            let mut out = ExtractedVfx {
                rain_level: 1.,
                ..default()
            };
            for i in 0..120 {
                out.time_sec = i as f32 / 60.;
                streaks(
                    &mut out,
                    Motion::steady(f64::from(i) / 60., 0.),
                    DVec3::new(-16., 1., 0.),
                    -17,
                    -2,
                    Surface {
                        top: 4.,
                        water,
                        biome_id: None,
                    },
                    15.,
                );
            }
            assert!(out.particles.iter().any(|p| p.kind == ParticleKind::Rain));
            assert!(
                out.particles
                    .iter()
                    .all(|p| p.pos_world[1] - f64::from(p.vel[1]) >= 4.)
            );
            assert!(out.particles.iter().any(|p| p.kind == ParticleKind::Ripple) == water);
            assert!(out.particles.iter().any(|p| p.kind == ParticleKind::Splash) != water);
        }
    }

    #[test]
    fn rain_tilts_with_the_foliage_gust_and_stays_inside_the_cell() {
        let sample = |time| {
            let mut out = ExtractedVfx {
                rain_level: 1.,
                time_sec: time,
                ..default()
            };
            streaks(
                &mut out,
                Motion::steady(f64::from(time), 0.),
                DVec3::new(0., 2., 4.),
                0,
                1,
                Surface {
                    top: 0.,
                    water: false,
                    biome_id: None,
                },
                15.,
            );
            out.particles
                .into_iter()
                .find(|p| p.kind == ParticleKind::Rain)
                .unwrap()
        };
        let a = sample(0.);
        let b = sample(1.);
        assert!((a.vel[0] - b.vel[0]).abs() > 0.01);
        for drop in [a, b] {
            assert!(drop.vel[0] > 0. && drop.vel[2] > 0.);
            assert!((0.6 * drop.vel[0] - 0.8 * drop.vel[2]).abs() < 0.00001);
            assert!((0.04..0.96).contains(&drop.pos_world[0]));
            assert!((1.04..1.96).contains(&drop.pos_world[2]));
        }
    }

    #[test]
    fn moving_through_a_section_boundary_preserves_world_phase() {
        let drops = |eye_y: f64, t: f32| {
            let mut out = ExtractedVfx {
                rain_level: 1.,
                time_sec: t,
                ..default()
            };
            streaks(
                &mut out,
                Motion::steady(f64::from(t), 0.),
                DVec3::new(0., eye_y, 4.),
                0,
                1,
                Surface {
                    top: 0.,
                    water: false,
                    biome_id: None,
                },
                15.,
            );
            out.particles
                .into_iter()
                .filter(|p| p.kind == ParticleKind::Rain)
                .map(|p| p.pos_world[1])
                .collect::<Vec<_>>()
        };
        let original = drops(15.95, 2.);
        let moved = drops(16.05, 2.);
        let later = drops(16.05, 2.01);
        assert!(original.len() >= 2);
        for y in original.into_iter().filter(|y| (6.0..26.).contains(y)) {
            assert!(moved.contains(&y));
            assert!(later.iter().any(|v| (0.099..0.141).contains(&(y - v))));
        }
    }

    #[test]
    fn snow_layers_clip_under_roofs_blizzard_adds_drift_and_low_reduces_particles() {
        let emit_field = |preset: Sector0ShaderPreset, thunder: f32, roof_top: f32| {
            let mut out = ExtractedVfx {
                rain_level: 1.0,
                thunder_level: thunder,
                time_sec: 1.5,
                ..default()
            };
            out.config.preset = preset;
            let eye = DVec3::new(0.5, 2.0, 0.5);
            let radius = precipitation_radius(preset);
            for dz in -radius..=radius {
                for dx in -radius..=radius {
                    if dx * dx + dz * dz > radius * radius {
                        continue;
                    }
                    emit_snow_column(
                        &mut out,
                        eye,
                        dx,
                        dz,
                        Surface {
                            top: roof_top,
                            water: false,
                            biome_id: None,
                        },
                        radius as f32,
                        preset == Sector0ShaderPreset::Low,
                    );
                }
            }
            out.particles
        };

        // Roof at y=6.0 completely prevents precipitation below y=6.0.
        let sheltered = emit_field(Sector0ShaderPreset::High, 1.0, 6.0);
        assert!(sheltered.iter().all(|p| p.kind == ParticleKind::Snow));
        assert!(
            sheltered
                .iter()
                .all(|p| p.pos_world[1] - f64::from(p.size) >= 5.95)
        );

        // Open ground at y=0.0: snowfall has larger near flakes than fine mid-layer flakes.
        let gentle = emit_field(Sector0ShaderPreset::High, 0.0, 0.0);
        assert!(gentle.iter().all(|p| p.kind == ParticleKind::Snow));
        let near_max = gentle
            .iter()
            .filter(|p| {
                let dx = p.pos_world[0] - 0.5;
                let dz = p.pos_world[2] - 0.5;
                dx * dx + dz * dz < 25.0
            })
            .map(|p| p.size)
            .fold(0.0_f32, f32::max);
        let mid_avg: Vec<f32> = gentle
            .iter()
            .filter(|p| {
                let dx = p.pos_world[0] - 0.5;
                let dz = p.pos_world[2] - 0.5;
                dx * dx + dz * dz > 64.0
            })
            .map(|p| p.size)
            .collect();
        assert!(!mid_avg.is_empty());
        let mid_mean = mid_avg.iter().sum::<f32>() / mid_avg.len() as f32;
        assert!(
            near_max > mid_mean * 1.4,
            "near_max={near_max} mid_mean={mid_mean}"
        );

        // Blizzard adds stronger lateral drift, ground spindrift, AND elevated airborne gusts.
        let blizzard = emit_field(Sector0ShaderPreset::High, 1.0, 0.0);
        let blowing_ground = blizzard
            .iter()
            .filter(|p| p.soft_fade > 0.05 && p.pos_world[1] <= 1.35)
            .count();
        let blowing_air = blizzard
            .iter()
            .filter(|p| p.soft_fade > 0.05 && p.pos_world[1] > 1.35)
            .count();
        assert!(
            blowing_ground > 10,
            "expected ground spindrift in blizzard, got {blowing_ground}"
        );
        assert!(
            blowing_air > 15,
            "expected elevated airborne blizzard curtains, got {blowing_air}"
        );
        // Individual snowflakes stay fine (radius <= 0.036 m, no chunky 15cm snowballs).
        let max_flake_size = blizzard
            .iter()
            .filter(|p| p.soft_fade <= 0.05)
            .map(|p| p.size)
            .fold(0.0_f32, f32::max);
        assert!(
            max_flake_size <= 0.036,
            "snowflakes must stay fine, max radius={max_flake_size}"
        );
        let max_drift_gentle = gentle
            .iter()
            .map(|p| p.vel[0].abs())
            .fold(0.0_f32, f32::max);
        let max_drift_blizz = blizzard
            .iter()
            .map(|p| p.vel[0].abs())
            .fold(0.0_f32, f32::max);
        assert!(max_drift_blizz > max_drift_gentle * 1.5);

        // Low preset uses significantly fewer particles than High while keeping visibility via atmosphere.
        let low = emit_field(Sector0ShaderPreset::Low, 1.0, 0.0);
        assert!(!low.is_empty() && low.len() * 2 < blizzard.len());
    }

    #[test]
    fn climate_controls_bare_cold_snow_single_warm_ice_dry_altitude_border_and_unknown_fallback() {
        let table = BiomeClimateTable::from_test_entries(
            vec![
                // 0: snowy_plains (cold, precipitates)
                Some(BiomeClimate {
                    has_precipitation: true,
                    base_temperature: 0.0,
                    frozen_ocean: false,
                }),
                // 1: plains (warm, precipitates)
                Some(BiomeClimate {
                    has_precipitation: true,
                    base_temperature: 0.8,
                    frozen_ocean: false,
                }),
                // 2: savanna (dry, no precipitation)
                Some(BiomeClimate {
                    has_precipitation: false,
                    base_temperature: 2.0,
                    frozen_ocean: false,
                }),
                // 3: windswept_hills (base 0.2 -> rain at y=75, snow at y=150)
                Some(BiomeClimate {
                    has_precipitation: true,
                    base_temperature: 0.2,
                    frozen_ocean: false,
                }),
                // 4: unknown custom biome (missing climate)
                None,
            ],
            vec![Some(true)],
        );

        let run_case = |eye: DVec3,
                        table_opt: Option<&BiomeClimateTable>,
                        sky_light: bool,
                        lookup: &dyn Fn(i32, i32) -> Option<Surface>| {
            let mut out = ExtractedVfx {
                rain_level: 1.0,
                thunder_level: 0.0,
                time_sec: 3.25,
                ..default()
            };
            out.config.preset = Sector0ShaderPreset::High;
            emit_disk(
                &mut out,
                Motion::steady(3.25, 0.),
                eye,
                eye.floor().as_ivec3(),
                12,
                false,
                table_opt,
                sky_light,
                lookup,
            );
            out.particles
        };

        // 1. Open cold biome over bare dirt/stone -> Snow, zero Rain.
        let cold_bare = run_case(DVec3::new(0.5, 66.0, 0.5), Some(&table), true, &|_, _| {
            Some(Surface {
                top: 64.0,
                water: false,
                biome_id: Some(0),
            })
        });
        assert!(cold_bare.iter().any(|p| p.kind == ParticleKind::Snow));
        assert!(cold_bare.iter().all(|p| p.kind != ParticleKind::Rain));

        // 2. Warm biome (even with ice/snow block on top) -> Rain only, ZERO Snow!
        let warm_one_ice = run_case(DVec3::new(0.5, 66.0, 0.5), Some(&table), true, &|_, _| {
            Some(Surface {
                top: 64.0,
                water: false,
                biome_id: Some(1),
            })
        });
        assert!(warm_one_ice.iter().any(|p| p.kind == ParticleKind::Rain));
        assert!(warm_one_ice.iter().all(|p| p.kind != ParticleKind::Snow));

        // 3. Dry biome -> zero Rain and zero Snow.
        let dry = run_case(DVec3::new(0.5, 66.0, 0.5), Some(&table), true, &|_, _| {
            Some(Surface {
                top: 64.0,
                water: false,
                biome_id: Some(2),
            })
        });
        assert!(dry.is_empty());

        // 4. Altitude transition in windswept_hills: y=75 -> Rain, y=150 -> Snow.
        let alt_low = run_case(DVec3::new(0.5, 76.0, 0.5), Some(&table), true, &|_, _| {
            Some(Surface {
                top: 74.0,
                water: false,
                biome_id: Some(3),
            })
        });
        assert!(alt_low.iter().any(|p| p.kind == ParticleKind::Rain));
        assert!(alt_low.iter().all(|p| p.kind != ParticleKind::Snow));

        let alt_high = run_case(DVec3::new(0.5, 151.0, 0.5), Some(&table), true, &|_, _| {
            Some(Surface {
                top: 149.0,
                water: false,
                biome_id: Some(3),
            })
        });
        assert!(alt_high.iter().any(|p| p.kind == ParticleKind::Snow));
        assert!(alt_high.iter().all(|p| p.kind != ParticleKind::Rain));

        // 5. Warm/cold border at x=0: Rain strictly on x<0, Snow strictly on x>=0 (no leak!).
        let border = run_case(DVec3::new(0.0, 66.0, 0.0), Some(&table), true, &|x, _| {
            Some(Surface {
                top: 64.0,
                water: false,
                biome_id: Some(if x < 0 { 1 } else { 0 }),
            })
        });
        assert!(border.iter().any(|p| p.kind == ParticleKind::Rain));
        assert!(border.iter().any(|p| p.kind == ParticleKind::Snow));
        assert!(
            border
                .iter()
                .filter(|p| p.kind == ParticleKind::Rain)
                .all(|p| p.pos_world[0] < 0.0)
        );
        assert!(
            border
                .iter()
                .filter(|p| p.kind == ParticleKind::Snow)
                .all(|p| p.pos_world[0] >= 0.0)
        );

        // 6. Unknown biome entry (id=4 or id=999) or missing registry -> safe Rain fallback, no Snow flip on stray ice.
        for (tbl, bid) in [
            (Some(&table), Some(4)),
            (Some(&table), Some(999)),
            (None, None),
        ] {
            let fb = run_case(DVec3::new(0.5, 66.0, 0.5), tbl, true, &|_, _| {
                Some(Surface {
                    top: 64.0,
                    water: false,
                    biome_id: bid,
                })
            });
            assert!(fb.iter().any(|p| p.kind == ParticleKind::Rain));
            assert!(fb.iter().all(|p| p.kind != ParticleKind::Snow));
        }

        // 7. No skylight dimension (Nether/End) -> zero precipitation.
        let no_sky = run_case(DVec3::new(0.5, 66.0, 0.5), Some(&table), false, &|_, _| {
            Some(Surface {
                top: 64.0,
                water: false,
                biome_id: Some(0),
            })
        });
        assert!(no_sky.is_empty());
    }
}
