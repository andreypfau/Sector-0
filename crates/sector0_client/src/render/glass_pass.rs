use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Mat4, Vec3};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client_world::client_terrain_set::ClientTerrainSet;
use mcrs_minecraft_client_world::column_change::ColumnChange;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_render::sky::ExtractedSky;
use mcrs_minecraft_render::{CameraOrigin, DEPTH_COMPARE, FrameView, WorldPass};
use mcrs_minecraft_volume::{BlockVolume, LightVolume};
use mcrs_voxel::{BlockPos, BlockStateId, ColumnPos, LocalPos};

use crate::audio::SpatialSound;
use crate::render::atmosphere::Sector0AtmosphereState;
use crate::render::config::{OpticsMode, Sector0RenderConfig};
use crate::render::depth_copy::Sector0DepthCopy;
use crate::render::hdr_lighting::{
    ExtractedHdrEnv, HORIZON_NIGHT, Sector0HdrTarget, SurfaceFogUniforms, compute_surface_fog,
    run_hdr_lighting,
};
use crate::render::shadow_pass::compute_sky_light_dir;
use crate::render::vfx_pass::{Sector0VfxPool, run_vfx_pass};
use crate::render::water_pass::run_water_pass;

const MAX_GLASS_VERTS: usize = 524_288;
const MAX_GLASS_QUADS: usize = MAX_GLASS_VERTS / 6;
const MAX_GLASS_REBUILDS_PER_FRAME: usize = 4;
const GLASS_IMPULSE_TTL_S: f64 = 0.6;
const MAX_RECENT_GLASS_IMPULSES: usize = 64;
const GLASS_IMPACT_CLIP: &str = "weapon/impact_glass.ogg";
const MAX_PENDING_GLASS_SOUNDS: usize = 64;
const MAX_MULTI_PANE_STAGGER: u32 = 4;
const MULTI_PANE_BURST_WINDOW_S: f32 = 0.12;

#[derive(Debug, Clone, Copy)]
pub struct GlassImpulseEntry {
    pub block: BlockPos,
    pub dir: [f32; 3],
    pub speed_mps: f32,
    pub caliber_scale: f32,
    pub time_s: f64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PendingGlassSound {
    pub delay_s: f32,
    pub pos: DVec3,
    pub gain: f32,
    pub rate: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GlassStyle {
    pub rgb: [f32; 3],
    pub alpha: f32,
    /// `0` = clear glass, `1` = stained glass, `2` = tinted glass, `3` = ice.
    pub kind: u8,
    pub is_pane: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CachedGlassQuad {
    corners: [[f32; 3]; 4],
    normal: [f32; 3],
    uvs: [[f32; 2]; 4],
    rgb: [f32; 3],
    alpha: f32,
    sky_01: f32,
    block_01: f32,
    kind: u8,
    is_pane: bool,
    crack_code: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GlassVertex {
    pos_rel: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
    color_alpha: [f32; 4],
    light_kind: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GlassUniforms {
    clip_from_relative: [[f32; 4]; 4],
    camera_offset_day: [f32; 4],
    sun_dir_rain: [f32; 4],
    sky_color: [f32; 4],
    fog: SurfaceFogUniforms,
}

#[derive(Default)]
struct GlassStateLut {
    blocks_ptr: usize,
    state_count: usize,
    styles: Vec<Option<GlassStyle>>,
    solid_render: Vec<bool>,
}

impl GlassStateLut {
    fn ensure(&mut self, blocks: &Blocks) {
        let ptr = Arc::as_ptr(&blocks.0) as usize;
        let count = blocks.0.state_count();
        if self.blocks_ptr == ptr && self.state_count == count {
            return;
        }
        self.styles.clear();
        self.solid_render.clear();
        self.styles.reserve(count);
        self.solid_render.reserve(count);
        for id in blocks.0.states() {
            self.styles.push(classify_glass_state(blocks, id));
            self.solid_render.push(
                blocks
                    .0
                    .state(id)
                    .flags
                    .contains(BlockStateFlags::IS_SOLID_RENDER),
            );
        }
        self.blocks_ptr = ptr;
        self.state_count = count;
    }

    #[inline]
    fn style(&self, id: BlockStateId) -> Option<GlassStyle> {
        self.styles.get(id.index()).copied().flatten()
    }

    #[inline]
    fn is_solid_render(&self, id: BlockStateId) -> bool {
        self.solid_render.get(id.index()).copied().unwrap_or(false)
    }
}

#[derive(Resource, Default)]
pub struct GlassColumnCache {
    by_column: HashMap<ColumnPos, Vec<CachedGlassQuad>>,
    /// Tracks live glass blocks per column so ANY block break (`Reblocked -> AIR`) spawns shatter shards.
    glass_blocks: HashMap<BlockPos, [f32; 3]>,
    by_col_positions: HashMap<ColumnPos, Vec<BlockPos>>,
    dirty_columns: HashSet<ColumnPos>,
    recent_glass_impulses: Vec<GlassImpulseEntry>,
    cracked_blocks: HashMap<BlockPos, u32>,
    pending_glass_sounds: Vec<PendingGlassSound>,
    burst_window_s: f32,
    burst_pane_count: u32,
    shatter_seq: u32,
    revision: u64,
    state_lut: GlassStateLut,
}

impl GlassColumnCache {
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn set_column_quads(&mut self, col_pos: ColumnPos, col_quads: Vec<CachedGlassQuad>) -> bool {
        let changed = if col_quads.is_empty() {
            self.by_column.remove(&col_pos).is_some()
        } else if self.by_column.get(&col_pos) == Some(&col_quads) {
            false
        } else {
            self.by_column.insert(col_pos, col_quads);
            true
        };
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
        changed
    }

    fn remove_column_quads(&mut self, col_pos: &ColumnPos) -> bool {
        let changed = self.by_column.remove(col_pos).is_some();
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
        changed
    }

    fn clear_all(&mut self) {
        let had_quads = !self.by_column.is_empty();
        self.by_column.clear();
        self.glass_blocks.clear();
        self.by_col_positions.clear();
        self.dirty_columns.clear();
        self.recent_glass_impulses.clear();
        self.cracked_blocks.clear();
        self.pending_glass_sounds.clear();
        self.burst_window_s = 0.0;
        self.burst_pane_count = 0;
        if had_quads {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    fn take_dirty_budget(&mut self, cam_col: ColumnPos, budget: usize) -> Vec<ColumnPos> {
        if self.dirty_columns.is_empty() || budget == 0 {
            return Vec::new();
        }
        let mut ordered: Vec<ColumnPos> = self.dirty_columns.iter().copied().collect();
        ordered.sort_unstable_by_key(|&c| {
            let dx = i64::from(c.x) - i64::from(cam_col.x);
            let dz = i64::from(c.z) - i64::from(cam_col.z);
            (dx * dx + dz * dz, c.x, c.z)
        });
        ordered.truncate(budget);
        for &c in &ordered {
            self.dirty_columns.remove(&c);
        }
        ordered
    }
    /// Records a directional ballistic impulse on a glass block, pruning entries older than `0.6 s`.
    pub fn record_glass_impulse(
        &mut self,
        block: BlockPos,
        dir: [f32; 3],
        speed_mps: f32,
        caliber_scale: f32,
        time_s: f64,
    ) {
        if !time_s.is_finite() {
            return;
        }
        self.prune_stale_impulses(time_s);
        let v = Vec3::from_array(dir);
        let norm_dir = if v.is_finite() && v.length_squared() > 1e-6 {
            v.normalize().to_array()
        } else {
            [0.0, 0.25, 0.0]
        };
        let speed = if speed_mps.is_finite() {
            speed_mps.clamp(0.5, 40.0)
        } else {
            7.5
        };
        let caliber = if caliber_scale.is_finite() {
            caliber_scale.clamp(0.4, 3.0)
        } else {
            1.0
        };
        self.recent_glass_impulses.push(GlassImpulseEntry {
            block,
            dir: norm_dir,
            speed_mps: speed,
            caliber_scale: caliber,
            time_s,
        });
        if self.recent_glass_impulses.len() > MAX_RECENT_GLASS_IMPULSES {
            let excess = self.recent_glass_impulses.len() - MAX_RECENT_GLASS_IMPULSES;
            self.recent_glass_impulses.drain(0..excess);
        }
    }

    /// Marks a glass block as cracked (escalating web intensity on repeat hits) and flags its column dirty.
    pub fn record_glass_crack(&mut self, block: BlockPos, seed: u32) {
        let entry = self.cracked_blocks.entry(block).or_insert(0);
        let prev_level = (*entry >> 7).min(3);
        let next_level = (prev_level + 1).min(3);
        let seed_7 = if prev_level > 0 {
            (*entry & 0x7F).max(1)
        } else {
            ((seed ^ (seed >> 7) ^ (seed >> 14)) & 0x7F).max(1)
        };
        *entry = (next_level << 7) | seed_7;
        mark_col_and_neighbors(&mut self.dirty_columns, block);
    }

    fn prune_stale_impulses(&mut self, now_s: f64) {
        if !now_s.is_finite() {
            return;
        }
        self.recent_glass_impulses
            .retain(|e| (now_s - e.time_s) <= GLASS_IMPULSE_TTL_S && e.time_s <= now_s + 0.05);
    }

    #[must_use]
    pub(crate) fn lookup_glass_impulse(
        &self,
        block: BlockPos,
        now_s: f64,
    ) -> Option<GlassImpulseEntry> {
        if !now_s.is_finite() {
            return None;
        }
        let fresh = |e: &&GlassImpulseEntry| {
            (now_s - e.time_s) <= GLASS_IMPULSE_TTL_S && e.time_s <= now_s + 0.05
        };
        if let Some(exact) = self
            .recent_glass_impulses
            .iter()
            .rev()
            .filter(fresh)
            .find(|e| e.block == block)
        {
            return Some(*exact);
        }
        self.recent_glass_impulses
            .iter()
            .rev()
            .filter(fresh)
            .find(|e| {
                (e.block.x - block.x).abs() <= 1
                    && (e.block.y - block.y).abs() <= 1
                    && (e.block.z - block.z).abs() <= 1
            })
            .copied()
    }
}

fn mark_col_and_neighbors(dirty: &mut HashSet<ColumnPos>, pos: BlockPos) {
    let cx = pos.x.div_euclid(16);
    let cz = pos.z.div_euclid(16);
    dirty.insert(ColumnPos::new(cx, cz));
    let lx = pos.x.rem_euclid(16);
    let lz = pos.z.rem_euclid(16);
    if lx == 0 {
        dirty.insert(ColumnPos::new(cx - 1, cz));
    } else if lx == 15 {
        dirty.insert(ColumnPos::new(cx + 1, cz));
    }
    if lz == 0 {
        dirty.insert(ColumnPos::new(cx, cz - 1));
    } else if lz == 15 {
        dirty.insert(ColumnPos::new(cx, cz + 1));
    }
}

#[derive(Resource, Default)]
pub(crate) struct ExtractedGlass {
    config: Sector0RenderConfig,
    quads: Vec<CachedGlassQuad>,
    rain_level: f32,
    cache_revision: u64,
    extracted_cam_chunk: Option<(i32, i32, i32)>,
    mesh_revision: u64,
}

#[derive(Resource)]
pub(crate) struct GlassGpuPipeline {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    uniform_buf: wgpu::Buffer,
    vb: wgpu::Buffer,
}

pub struct Sector0GlassRenderPlugin;

impl Plugin for Sector0GlassRenderPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<GlassColumnCache>().add_systems(
            Update,
            (
                track_dirty_glass_and_shatter.after(ClientTerrainSet::Settle),
                rebuild_dirty_glass_columns.after(track_dirty_glass_and_shatter),
            ),
        );

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedGlass>()
            .add_systems(ExtractSchedule, extract_glass)
            .add_systems(
                Core3d,
                run_glass_pass
                    .in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward)
                    .after(run_hdr_lighting)
                    .after(run_water_pass)
                    .before(run_vfx_pass)
                    .before(mcrs_minecraft_gui_render::draw_gui),
            );
    }
}

#[must_use]
pub(crate) fn classify_glass_block_name(name: &str) -> Option<GlassStyle> {
    if name == "glass" {
        return Some(GlassStyle {
            rgb: [0.76, 0.87, 0.94],
            alpha: 0.20,
            kind: 0,
            is_pane: false,
        });
    }
    if name == "glass_pane" {
        return Some(GlassStyle {
            rgb: [0.76, 0.87, 0.94],
            alpha: 0.22,
            kind: 0,
            is_pane: true,
        });
    }
    if name == "tinted_glass" {
        return Some(GlassStyle {
            rgb: [0.09, 0.08, 0.11],
            alpha: 0.56,
            kind: 2,
            is_pane: false,
        });
    }
    if name == "ice" || name == "frosted_ice" {
        return Some(GlassStyle {
            rgb: [0.42, 0.66, 0.92],
            alpha: 0.56,
            kind: 3,
            is_pane: false,
        });
    }
    let (prefix, is_pane) = if let Some(p) = name.strip_suffix("_stained_glass_pane") {
        (p, true)
    } else if let Some(p) = name.strip_suffix("_stained_glass") {
        (p, false)
    } else {
        return None;
    };
    let rgb = match prefix {
        "white" => [0.92, 0.92, 0.92],
        "light_gray" => [0.50, 0.50, 0.48],
        "gray" => [0.20, 0.22, 0.24],
        "black" => [0.05, 0.05, 0.07],
        "brown" => [0.34, 0.20, 0.10],
        "red" => [0.68, 0.11, 0.10],
        "orange" => [0.85, 0.36, 0.06],
        "yellow" => [0.90, 0.76, 0.12],
        "lime" => [0.38, 0.72, 0.10],
        "green" => [0.18, 0.38, 0.10],
        "cyan" => [0.10, 0.48, 0.52],
        "light_blue" => [0.30, 0.62, 0.88],
        "blue" => [0.12, 0.20, 0.66],
        "purple" => [0.42, 0.14, 0.68],
        "magenta" => [0.72, 0.20, 0.64],
        "pink" => [0.88, 0.44, 0.58],
        _ => [0.72, 0.82, 0.88],
    };
    Some(GlassStyle {
        rgb,
        alpha: 0.28,
        kind: 1,
        is_pane,
    })
}

fn classify_glass_state(blocks: &Blocks, id: BlockStateId) -> Option<GlassStyle> {
    let owner = blocks.0.owner(id)?;
    classify_glass_block_name(owner.identifier.path())
}

fn hash_u32_01(mut x: u32) -> f32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x as f32) * (1.0 / 4_294_967_296.0)
}

fn shatter_seed(pos: BlockPos, seq: u32) -> u32 {
    let mut h = (pos.x as u32).wrapping_mul(0x9e37_79b1)
        ^ (pos.y as u32).wrapping_mul(0x85eb_ca77)
        ^ (pos.z as u32).wrapping_mul(0xc2b2_ae3d)
        ^ seq.wrapping_mul(0x27d4_eb2f);
    h ^= h >> 15;
    h.max(1)
}

fn resolve_shatter_params(
    pos: BlockPos,
    impulse: Option<GlassImpulseEntry>,
    seed: u32,
) -> ([f64; 3], [f32; 3], f32, f32, usize) {
    let origin = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ];
    let (dir, speed_mps, caliber_scale) = if let Some(imp) = impulse {
        (imp.dir, imp.speed_mps, imp.caliber_scale)
    } else {
        let angle = hash_u32_01(seed) * std::f32::consts::TAU;
        let d = Vec3::new(angle.cos(), 0.28, angle.sin()).normalize();
        (d.to_array(), 4.5, 1.0)
    };
    let base = (32.0 + (caliber_scale.clamp(0.5, 2.5) - 0.5) * 5.0).round() as usize;
    let jitter = (seed % 5) as usize;
    let count = (base + jitter).clamp(30, 44);
    (origin, dir, speed_mps, caliber_scale, count)
}

/// Spawns directional ballistic glass shards tinted by the broken glass color.
pub(crate) fn spawn_glass_block_shatter(
    vfx: &mut Sector0VfxPool,
    pos: BlockPos,
    rgb: [f32; 3],
    impulse: Option<GlassImpulseEntry>,
    seed: u32,
) {
    let (origin, dir, speed_mps, caliber_scale, count) = resolve_shatter_params(pos, impulse, seed);
    vfx.spawn_glass_shards(origin, dir, speed_mps, caliber_scale, rgb, count, seed);
}

pub(crate) fn schedule_glass_shatter_cascade(
    queue: &mut Vec<PendingGlassSound>,
    pos: BlockPos,
    pane_idx: u32,
    seed: u32,
) {
    if pane_idx >= MAX_MULTI_PANE_STAGGER {
        return;
    }
    let center = DVec3::new(
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    );
    let base_delay = if pane_idx == 0 {
        0.0
    } else {
        let slot = (pane_idx - 1) as f32;
        0.020 + slot * 0.015 + hash_u32_01(seed.wrapping_add(pane_idx * 17)) * 0.015
    };
    let mut push_capped = |sound: PendingGlassSound| {
        if queue.len() < MAX_PENDING_GLASS_SOUNDS {
            queue.push(sound);
        }
    };
    // 1) Main crisp shatter at t = 0.00 s (staggered 20-65 ms for multi-pane bursts up to 4 panes).
    push_capped(PendingGlassSound {
        delay_s: base_delay,
        pos: center,
        gain: 0.95,
        rate: 0.92 + hash_u32_01(seed.wrapping_add(1)) * 0.14,
    });
    // 2) Bright crystalline scatter at t = 0.035..0.075 s.
    let scat_ox = (hash_u32_01(seed.wrapping_add(2)) - 0.5) * 0.5;
    let scat_oz = (hash_u32_01(seed.wrapping_add(3)) - 0.5) * 0.5;
    push_capped(PendingGlassSound {
        delay_s: base_delay + 0.035 + hash_u32_01(seed.wrapping_add(4)) * 0.040,
        pos: DVec3::new(
            center.x + f64::from(scat_ox),
            center.y - 0.15,
            center.z + f64::from(scat_oz),
        ),
        gain: 0.52,
        rate: 1.28 + hash_u32_01(seed.wrapping_add(5)) * 0.20,
    });
    // 3) 2-4 soft high-pitched floor tinkles at t = 0.24..0.82 s.
    let tinkle_count = if pane_idx >= 2 { 2 } else { 2 + (seed % 3) };
    for i in 0..tinkle_count {
        let salt = seed.wrapping_add(10 + i * 7);
        let frac = ((i as f32) + hash_u32_01(salt) * 0.75) / (tinkle_count as f32);
        let delay_s = base_delay + 0.24 + frac.clamp(0.0, 1.0) * (0.82 - 0.24);
        let rate = 1.60 + hash_u32_01(salt.wrapping_add(1)) * 0.50;
        let gain = 0.14 + hash_u32_01(salt.wrapping_add(2)) * 0.12;
        let ox = (hash_u32_01(salt.wrapping_add(3)) - 0.5) * 1.4;
        let oz = (hash_u32_01(salt.wrapping_add(4)) - 0.5) * 1.4;
        push_capped(PendingGlassSound {
            delay_s,
            pos: DVec3::new(
                center.x + f64::from(ox),
                center.y - 0.65,
                center.z + f64::from(oz),
            ),
            gain,
            rate,
        });
    }
}

pub(crate) fn tick_pending_glass_sounds(queue: &mut [PendingGlassSound], dt: f32) {
    if !dt.is_finite() || dt <= 0.0 {
        return;
    }
    for sound in queue {
        sound.delay_s -= dt;
    }
}

pub(crate) fn flush_ready_glass_sounds(
    queue: &mut Vec<PendingGlassSound>,
    mut emit: impl FnMut(SpatialSound),
) {
    let mut idx = 0;
    while idx < queue.len() {
        if queue[idx].delay_s <= 0.0 {
            let s = queue.swap_remove(idx);
            emit(SpatialSound {
                npc_fall: None,
                clip: (GLASS_IMPACT_CLIP).into(),
                pos: s.pos,
                gain: s.gain,
                rate: s.rate,
            });
        } else {
            idx += 1;
        }
    }
}

fn track_dirty_glass_and_shatter(
    time: Res<Time>,
    mut ended: MessageReader<mcrs_minecraft_network::client::ConnectionEnded>,
    mut changes: MessageReader<ColumnChange>,
    blocks: Option<Res<Blocks>>,
    mut cache: ResMut<GlassColumnCache>,
    mut vfx: ResMut<Sector0VfxPool>,
    mut spatial_sounds: MessageWriter<SpatialSound>,
) {
    let dt = time.delta_secs();
    let now_s = time.elapsed_secs_f64();
    cache.burst_window_s = (cache.burst_window_s - dt).max(0.0);
    if cache.burst_window_s <= 0.0 {
        cache.burst_pane_count = 0;
    }
    tick_pending_glass_sounds(&mut cache.pending_glass_sounds, dt);
    cache.prune_stale_impulses(now_s);

    if ended.read().count() > 0 {
        cache.clear_all();
    }
    if let Some(b) = blocks.as_deref() {
        cache.state_lut.ensure(b);
    }
    for ev in changes.read() {
        match ev {
            ColumnChange::Arrived(col, _) => {
                cache.dirty_columns.insert(*col);
                // Re-cull border glass faces in neighboring loaded columns too.
                for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    let nb = ColumnPos::new(col.x + dx, col.z + dz);
                    if cache.by_column.contains_key(&nb) {
                        cache.dirty_columns.insert(nb);
                    }
                }
            }
            ColumnChange::Departed(col, _) => {
                cache.remove_column_quads(col);
                cache.dirty_columns.remove(col);
                if let Some(positions) = cache.by_col_positions.remove(col) {
                    for p in positions {
                        cache.glass_blocks.remove(&p);
                        cache.cracked_blocks.remove(&p);
                    }
                }
                cache
                    .cracked_blocks
                    .retain(|p, _| p.x.div_euclid(16) != col.x || p.z.div_euclid(16) != col.z);
            }
            ColumnChange::Filled(sec) => {
                cache.dirty_columns.insert(ColumnPos::new(sec.x, sec.z));
            }
            ColumnChange::Relit(col, _) => {
                if cache.by_column.contains_key(col) || cache.by_col_positions.contains_key(col) {
                    cache.dirty_columns.insert(*col);
                }
            }
            ColumnChange::Reblocked(pos, new_state) => {
                mark_col_and_neighbors(&mut cache.dirty_columns, *pos);
                let is_now_air = blocks.as_deref().is_some_and(|b| {
                    b.0.state(*new_state).flags.contains(BlockStateFlags::IS_AIR)
                });
                if is_now_air {
                    cache.cracked_blocks.remove(pos);
                    if let Some(rgb) = cache.glass_blocks.remove(pos) {
                        let impulse = cache.lookup_glass_impulse(*pos, now_s);
                        let seed = shatter_seed(*pos, cache.shatter_seq);
                        cache.shatter_seq = cache.shatter_seq.wrapping_add(1);
                        spawn_glass_block_shatter(&mut vfx, *pos, rgb, impulse, seed);
                        if cache.burst_pane_count < MAX_MULTI_PANE_STAGGER {
                            let pane_idx = cache.burst_pane_count;
                            cache.burst_pane_count += 1;
                            cache.burst_window_s = MULTI_PANE_BURST_WINDOW_S;
                            schedule_glass_shatter_cascade(
                                &mut cache.pending_glass_sounds,
                                *pos,
                                pane_idx,
                                seed,
                            );
                        }
                    }
                } else if blocks.is_some() && cache.state_lut.style(*new_state).is_none() {
                    cache.cracked_blocks.remove(pos);
                }
            }
            _ => {}
        }
    }

    flush_ready_glass_sounds(&mut cache.pending_glass_sounds, |s| {
        spatial_sounds.write(s);
    });
}

#[allow(clippy::too_many_arguments)]
fn emit_box_faces(
    out: &mut Vec<CachedGlassQuad>,
    wx: f32,
    wy: f32,
    wz: f32,
    min: Vec3,
    max: Vec3,
    style: GlassStyle,
    sky_01: f32,
    block_01: f32,
    crack_code: u32,
    cull_face: [bool; 6],
) {
    let x0 = wx + min.x;
    let y0 = wy + min.y;
    let z0 = wz + min.z;
    let x1 = wx + max.x;
    let y1 = wy + max.y;
    let z1 = wz + max.z;
    let faces: [([[f32; 3]; 4], [f32; 3], [[f32; 2]; 4]); 6] = [
        // 0: +Y (top)
        (
            [[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]],
            [0.0, 1.0, 0.0],
            [[min.x, min.z], [min.x, max.z], [max.x, max.z], [max.x, min.z]],
        ),
        // 1: -Y (bottom)
        (
            [[x0, y0, z1], [x0, y0, z0], [x1, y0, z0], [x1, y0, z1]],
            [0.0, -1.0, 0.0],
            [[min.x, max.z], [min.x, min.z], [max.x, min.z], [max.x, max.z]],
        ),
        // 2: +X (east)
        (
            [[x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1]],
            [1.0, 0.0, 0.0],
            [[max.z, min.y], [min.z, min.y], [min.z, max.y], [max.z, max.y]],
        ),
        // 3: -X (west)
        (
            [[x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0]],
            [-1.0, 0.0, 0.0],
            [[min.z, min.y], [max.z, min.y], [max.z, max.y], [min.z, max.y]],
        ),
        // 4: +Z (south)
        (
            [[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]],
            [0.0, 0.0, 1.0],
            [[min.x, min.y], [max.x, min.y], [max.x, max.y], [min.x, max.y]],
        ),
        // 5: -Z (north)
        (
            [[x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0]],
            [0.0, 0.0, -1.0],
            [[max.x, min.y], [min.x, min.y], [min.x, max.y], [max.x, max.y]],
        ),
    ];
    for (idx, (corners, normal, uvs)) in faces.into_iter().enumerate() {
        if cull_face[idx] {
            continue;
        }
        out.push(CachedGlassQuad {
            corners,
            normal,
            uvs,
            rgb: style.rgb,
            alpha: style.alpha,
            sky_01,
            block_01,
            kind: style.kind,
            is_pane: style.is_pane,
            crack_code,
        });
    }
}

fn rebuild_dirty_glass_columns(
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    cam_origin: Option<Res<CameraOrigin>>,
    mut cache: ResMut<GlassColumnCache>,
) {
    let (Some(columns), Some(blocks)) = (columns, blocks) else {
        return;
    };
    if cache.dirty_columns.is_empty() {
        return;
    }
    let cache = &mut *cache;
    cache.state_lut.ensure(&blocks);
    let cam_col = cam_origin
        .as_deref()
        .map_or(ColumnPos::new(0, 0), |o| ColumnPos::new(o.section.x, o.section.z));
    let dirty = cache.take_dirty_budget(cam_col, MAX_GLASS_REBUILDS_PER_FRAME);
    const DIRS: [(i32, i32, i32); 6] = [
        (0, 1, 0),
        (0, -1, 0),
        (1, 0, 0),
        (-1, 0, 0),
        (0, 0, 1),
        (0, 0, -1),
    ];

    for col_pos in dirty {
        if let Some(old_positions) = cache.by_col_positions.remove(&col_pos) {
            for p in old_positions {
                cache.glass_blocks.remove(&p);
            }
        }
        let Some(col) = columns.get(col_pos) else {
            cache.remove_column_quads(&col_pos);
            continue;
        };
        let mut col_quads = Vec::new();
        let mut col_glass_positions = Vec::new();
        let base_x = col_pos.x * 16;
        let base_z = col_pos.z * 16;

        for (sy, sec_opt) in col.sections() {
            let Some(sec) = sec_opt else {
                continue;
            };
            let lut = &cache.state_lut;
            let has_glass = sec.states.iter().any(|&id| lut.style(id).is_some());
            if !has_glass {
                continue;
            }
            let nb_state = |lx: i32, ly: i32, lz: i32, dx: i32, dy: i32, dz: i32| {
                let nx = lx + dx;
                let ny = ly + dy;
                let nz = lz + dz;
                if (0..16).contains(&nx) && (0..16).contains(&ny) && (0..16).contains(&nz) {
                    Some(sec.blocks[LocalPos::new(nx as u8, ny as u8, nz as u8).index()])
                } else {
                    columns
                        .block(BlockPos::new(base_x + nx, sy * 16 + ny, base_z + nz))
                        .ok()
                }
            };
            for ly in 0..16i32 {
                let wy = sy * 16 + ly;
                for lz in 0..16i32 {
                    let wz = base_z + lz;
                    let row_idx = LocalPos::new(0, ly as u8, lz as u8).index();
                    for lx in 0..16i32 {
                        let state_id = sec.blocks[row_idx + lx as usize];
                        let Some(style) = lut.style(state_id) else {
                            continue;
                        };
                        let wx = base_x + lx;
                        let bp = BlockPos::new(wx, wy, wz);
                        if style.kind != 3 {
                            cache.glass_blocks.insert(bp, style.rgb);
                            col_glass_positions.push(bp);
                        }
                        let mut best_sky = 0u8;
                        let mut best_blk = 0u8;
                        if let Ok(v) = columns.light(bp) {
                            best_sky = best_sky.max(v & 0x0F);
                            best_blk = best_blk.max(v >> 4);
                        }
                        for (dx, dy, dz) in DIRS {
                            if let Ok(v) = columns.light(BlockPos::new(wx + dx, wy + dy, wz + dz)) {
                                best_sky = best_sky.max(v & 0x0F);
                                best_blk = best_blk.max(v >> 4);
                            }
                        }
                        let sky_01 = f32::from(best_sky) / 15.0;
                        let block_01 = f32::from(best_blk) / 15.0;
                        let crack_code = cache.cracked_blocks.get(&bp).copied().unwrap_or(0);

                        if style.is_pane {
                            let shapes = blocks.0.shape(blocks.0.state(state_id).selection_shape);
                            let mut cull = [false; 6];
                            for (fi, (dx, dy, dz)) in DIRS.into_iter().enumerate() {
                                if let Some(nb) = nb_state(lx, ly, lz, dx, dy, dz)
                                    && (lut.style(nb).is_some_and(|s| s.is_pane)
                                        || lut.is_solid_render(nb))
                                {
                                    cull[fi] = true;
                                }
                            }
                            for aabb in shapes {
                                emit_box_faces(
                                    &mut col_quads,
                                    wx as f32,
                                    wy as f32,
                                    wz as f32,
                                    Vec3::new(aabb.min.x, aabb.min.y, aabb.min.z),
                                    Vec3::new(aabb.max.x, aabb.max.y, aabb.max.z),
                                    style,
                                    sky_01,
                                    block_01,
                                    crack_code,
                                    cull,
                                );
                            }
                        } else {
                            let mut cull = [false; 6];
                            for (fi, (dx, dy, dz)) in DIRS.into_iter().enumerate() {
                                if let Some(nb) = nb_state(lx, ly, lz, dx, dy, dz)
                                    && (nb == state_id
                                        || (lut.is_solid_render(nb) && lut.style(nb).is_none()))
                                {
                                    cull[fi] = true;
                                }
                            }
                            emit_box_faces(
                                &mut col_quads,
                                wx as f32,
                                wy as f32,
                                wz as f32,
                                Vec3::ZERO,
                                Vec3::ONE,
                                style,
                                sky_01,
                                block_01,
                                crack_code,
                                cull,
                            );
                        }
                    }
                }
            }
        }

        if !col_glass_positions.is_empty() {
            cache.by_col_positions.insert(col_pos, col_glass_positions);
        }
        cache.set_column_quads(col_pos, col_quads);
    }
}

fn extract_glass(main: Res<MainWorld>, mut extracted: ResMut<ExtractedGlass>) {
    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        extracted.config = *cfg;
    }
    extracted.rain_level = main
        .get_resource::<Sector0AtmosphereState>()
        .map_or(0.0, |a| a.rain_level);
    let plan = extracted.config.resolve();
    if !plan.use_hdr_pipeline
        || (!plan.disable_mcrs_translucent && !extracted.config.optics.is_active())
    {
        if !extracted.quads.is_empty() {
            extracted.quads.clear();
            extracted.extracted_cam_chunk = None;
            extracted.mesh_revision = extracted.mesh_revision.wrapping_add(1);
        }
        return;
    }
    let Some(cache) = main.get_resource::<GlassColumnCache>() else {
        if !extracted.quads.is_empty() {
            extracted.quads.clear();
            extracted.extracted_cam_chunk = None;
            extracted.mesh_revision = extracted.mesh_revision.wrapping_add(1);
        }
        return;
    };
    let cam_sec = main
        .get_resource::<CameraOrigin>()
        .map_or(IVec3::ZERO, |o| o.section);
    let max_chunk_dist = match extracted.config.preset {
        crate::render::config::Sector0ShaderPreset::High => 16,
        _ => 12,
    };
    let window = (cam_sec.x, cam_sec.z, max_chunk_dist);
    let rev = cache.revision();
    if extracted.extracted_cam_chunk == Some(window) && extracted.cache_revision == rev {
        return;
    }
    extracted.quads.clear();
    let mut visible_cols: Vec<(i64, ColumnPos)> = cache
        .by_column
        .keys()
        .filter(|col| {
            (col.x - cam_sec.x).abs() <= max_chunk_dist
                && (col.z - cam_sec.z).abs() <= max_chunk_dist
        })
        .map(|&col| {
            let dx = i64::from(col.x) - i64::from(cam_sec.x);
            let dz = i64::from(col.z) - i64::from(cam_sec.z);
            (dx * dx + dz * dz, col)
        })
        .collect();
    // Always prioritize nearest glass columns first so dense cities never drop windows right in front of the player.
    visible_cols.sort_unstable_by_key(|&(d2, col)| (d2, col.x, col.z));
    for (_, col) in visible_cols {
        if let Some(quads) = cache.by_column.get(&col) {
            let rem = MAX_GLASS_QUADS.saturating_sub(extracted.quads.len());
            if rem == 0 {
                break;
            }
            if quads.len() <= rem {
                extracted.quads.extend_from_slice(quads);
            } else {
                extracted.quads.extend_from_slice(&quads[..rem]);
                break;
            }
        }
    }
    extracted.extracted_cam_chunk = Some(window);
    extracted.cache_revision = rev;
    extracted.mesh_revision = extracted.mesh_revision.wrapping_add(1);
}

fn create_glass_pipeline(device: &wgpu::Device) -> GlassGpuPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_glass_surface_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/glass_surface.wgsl").into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_glass_bgl"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_glass_layout"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let vb_layout = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<GlassVertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 12,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 24,
                shader_location: 2,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 32,
                shader_location: 3,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 48,
                shader_location: 4,
            },
        ],
    };
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_glass_pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(vb_layout)],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: CORE_3D_DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(DEPTH_COMPARE),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: Sector0HdrTarget::FORMAT,
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::SrcAlpha,
                        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                        operation: wgpu::BlendOperation::Add,
                    },
                    // Preserve Sector0HdrTarget.a (smoke transmittance).
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_glass_uniforms"),
        size: std::mem::size_of::<GlassUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let vb = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_glass_vb"),
        size: (MAX_GLASS_VERTS * std::mem::size_of::<GlassVertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    GlassGpuPipeline {
        pipeline,
        bgl,
        uniform_buf,
        vb,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_glass_pass(
    mut commands: Commands,
    extracted: Res<ExtractedGlass>,
    hdr_env: Option<Res<ExtractedHdrEnv>>,
    frame_view: Option<Res<FrameView>>,
    sky: Option<Res<ExtractedSky>>,
    depth_copy: Option<Res<Sector0DepthCopy>>,
    hdr_target: Option<Res<Sector0HdrTarget>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipe_opt: Option<Res<GlassGpuPipeline>>,
    mut last_upload: Local<Option<(IVec3, u64, u32)>>,
    mut details: super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    let wgpu_dev = device.wgpu_device();
    if pipe_opt.is_none() {
        commands.insert_resource(create_glass_pipeline(wgpu_dev));
        return;
    }
    if !extracted.config.resolve().use_hdr_pipeline || extracted.quads.is_empty() {
        return;
    }
    let (Some(frame_view), Some(depth_copy), Some(hdr_target), Some(pipe)) =
        (frame_view, depth_copy, hdr_target, pipe_opt)
    else {
        return;
    };

    let sec_base = frame_view.camera_section * 16;
    let bx = sec_base.x as f32;
    let by = sec_base.y as f32;
    let bz = sec_base.z as f32;

    let vert_count = if let Some((prev_sec, prev_rev, prev_verts)) = *last_upload
        && prev_sec == frame_view.camera_section
        && prev_rev == extracted.mesh_revision
    {
        prev_verts
    } else {
        let mut verts = Vec::with_capacity((extracted.quads.len() * 6).min(MAX_GLASS_VERTS));
        for q in &extracted.quads {
            if verts.len() + 6 > MAX_GLASS_VERTS {
                break;
            }
            let color_alpha = [q.rgb[0], q.rgb[1], q.rgb[2], q.alpha];
            let packed_w = ((q.crack_code & 0x1FF) << 1) | u32::from(q.is_pane);
            let light_kind = [
                q.sky_01,
                q.block_01,
                f32::from(q.kind),
                packed_w as f32,
            ];
            let mk = |i: usize| GlassVertex {
                pos_rel: [
                    q.corners[i][0] - bx,
                    q.corners[i][1] - by,
                    q.corners[i][2] - bz,
                ],
                normal: q.normal,
                uv: q.uvs[i],
                color_alpha,
                light_kind,
            };
            let (v0, v1, v2, v3) = (mk(0), mk(1), mk(2), mk(3));
            verts.extend_from_slice(&[v0, v1, v2, v0, v2, v3]);
        }
        if verts.is_empty() {
            return;
        }
        queue.write_buffer(&pipe.vb, 0, bytemuck::cast_slice(&verts));
        let count = verts.len() as u32;
        *last_upload = Some((frame_view.camera_section, extracted.mesh_revision, count));
        count
    };
    if vert_count == 0 {
        return;
    }

    let clip_from_rel = Mat4::from_cols_array(&frame_view.clip_from_relative.to_cols_array());
    let (sun_dir, day, sky_rgb) = if let Some(sky) = sky.as_deref() {
        let day = super::atmosphere::field_daylight(sky.uniform.angles[0], sky.uniform.sky_light[3]);
        let clamp_f = |v: f32, lo: f32, hi: f32, fb: f32| {
            if v.is_finite() { v.clamp(lo, hi) } else { fb }
        };
        let sky_factor = clamp_f(sky.uniform.sky_light[3], 0.0, 1.0, day);
        let sky_tint_luma = (clamp_f(sky.uniform.sky_light[0], 0.0, 1.0, 0.85)
            + clamp_f(sky.uniform.sky_light[1], 0.0, 1.0, 0.85)
            + clamp_f(sky.uniform.sky_light[2], 0.0, 1.0, 0.85))
            / 3.0;
        let sky_scale = sky_tint_luma * sky_factor.powf(1.25) * (0.28 + 0.72 * day);
        (
            compute_sky_light_dir(Some(sky)),
            day,
            [
                0.42 * sky_scale + HORIZON_NIGHT[0],
                0.54 * sky_scale + HORIZON_NIGHT[1],
                0.76 * sky_scale + HORIZON_NIGHT[2],
            ],
        )
    } else {
        (compute_sky_light_dir(None), 1.0, [0.44, 0.57, 0.81])
    };
    let optics_code = match extracted.config.optics {
        OpticsMode::None => 0.0,
        OpticsMode::FlirWhiteHot => 1.0,
        OpticsMode::FlirBlackHot => 2.0,
        OpticsMode::Nvg => 3.0,
    };
    let fog = compute_surface_fog(hdr_env.as_deref(), sky.as_deref());
    let u = GlassUniforms {
        clip_from_relative: clip_from_rel.to_cols_array_2d(),
        camera_offset_day: [
            frame_view.camera_offset.x,
            frame_view.camera_offset.y,
            frame_view.camera_offset.z,
            day,
        ],
        sun_dir_rain: [sun_dir.x, sun_dir.y, sun_dir.z, extracted.rain_level],
        sky_color: [sky_rgb[0], sky_rgb[1], sky_rgb[2], optics_code],
        fog,
    };
    queue.write_buffer(&pipe.uniform_buf, 0, bytemuck::bytes_of(&u));

    let bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_glass_bg"),
        layout: &pipe.bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: pipe.uniform_buf.as_entire_binding(),
        }],
    });

    let gpu_time = details.begin(wgpu_dev, "glass");
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_glass_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &hdr_target.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_copy.view,
                depth_ops: None,
                stencil_ops: None,
            }),
            timestamp_writes: gpu_time.as_ref().map(|sample| sample.writes()),
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(&pipe.pipeline);
    pass.set_bind_group(0, &bg, &[]);
    pass.set_vertex_buffer(0, pipe.vb.slice(..));
    pass.draw(0..vert_count, 0..1);
    drop(pass);
    if let Some(sample) = gpu_time {
        sample.finish(ctx.command_encoder());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::vfx_pass::ParticleKind;

    #[test]
    fn classifies_clear_tinted_stained_glass_panes_and_ice() {
        assert!(classify_glass_block_name("glass").is_some_and(|s| s.kind == 0 && !s.is_pane));
        assert!(classify_glass_block_name("glass_pane").is_some_and(|s| s.kind == 0 && s.is_pane));
        assert!(classify_glass_block_name("tinted_glass").is_some_and(|s| s.kind == 2));
        assert!(
            classify_glass_block_name("light_blue_stained_glass_pane")
                .is_some_and(|s| s.kind == 1 && s.is_pane)
        );
        assert!(classify_glass_block_name("ice").is_some_and(|s| s.kind == 3));
        assert!(classify_glass_block_name("stone").is_none());
    }

    #[test]
    fn glass_block_shatter_spawns_ballistic_glass_shards_without_voxel_clods() {
        let mut pool = Sector0VfxPool::default();
        let imp = GlassImpulseEntry {
            block: BlockPos::new(1, 2, 3),
            dir: [0.0, 0.0, 1.0],
            speed_mps: 9.5,
            caliber_scale: 1.25,
            time_s: 5.0,
        };
        let (origin, dir, speed, caliber, count) =
            resolve_shatter_params(BlockPos::new(1, 2, 3), Some(imp), 19);
        assert_eq!(origin, [1.5, 2.5, 3.5]);
        assert_eq!(dir, [0.0, 0.0, 1.0]);
        assert_eq!(speed, 9.5);
        assert_eq!(caliber, 1.25);
        assert!((30..=44).contains(&count));

        spawn_glass_block_shatter(&mut pool, BlockPos::new(1, 2, 3), [0.76, 0.87, 0.94], Some(imp), 19);
        assert!(pool.particles.len() >= count);
        assert!(
            pool.particles
                .iter()
                .all(|p| p.kind != ParticleKind::VoxelClod),
            "shatter must use ballistic GlassShard particles instead of opaque VoxelClod"
        );
    }

    #[test]
    fn glass_impulse_records_looks_up_exact_adjacent_and_prunes_stale() {
        let mut cache = GlassColumnCache::default();
        let a = BlockPos::new(10, 64, 10);
        let b = BlockPos::new(20, 64, 20);
        cache.record_glass_impulse(a, [3.0, 0.0, 4.0], 11.0, 1.2, 1.0);
        cache.record_glass_impulse(b, [0.0, 0.0, -1.0], 8.0, 0.9, 1.4);

        let exact = cache.lookup_glass_impulse(a, 1.5).unwrap();
        assert_eq!(exact.block, a);
        assert!((exact.dir[0] - 0.6).abs() < 1e-4 && (exact.dir[2] - 0.8).abs() < 1e-4);

        // Adjacent pane within 1 block inherits fresh blast/bullet impulse.
        let adj = cache
            .lookup_glass_impulse(BlockPos::new(11, 64, 10), 1.5)
            .unwrap();
        assert_eq!(adj.block, a);

        // Distant block does not match.
        assert!(cache.lookup_glass_impulse(BlockPos::new(15, 64, 10), 1.5).is_none());

        // Newer impulse on same block wins; recording at t = 1.7 prunes t = 1.0 (> 0.6 s).
        cache.record_glass_impulse(a, [0.0, 1.0, 0.0], 6.5, 1.0, 1.55);
        assert_eq!(cache.lookup_glass_impulse(a, 1.6).unwrap().dir, [0.0, 1.0, 0.0]);

        cache.record_glass_impulse(BlockPos::new(30, 64, 30), [1.0, 0.0, 0.0], 7.0, 1.0, 1.7);
        assert!(
            cache.recent_glass_impulses.iter().all(|e| e.time_s >= 1.1),
            "entries older than 0.6 s must be pruned"
        );
        // Past 0.6 s TTL, lookup returns None.
        assert!(cache.lookup_glass_impulse(a, 2.3).is_none());
    }

    #[test]
    fn glass_crack_recording_stores_seed_escalates_and_marks_dirty_columns() {
        let mut cache = GlassColumnCache::default();
        // Border block (lx = 0, lz = 0 in column (1, 0)) marks its column and touching neighbors.
        let bp = BlockPos::new(16, 64, 0);
        cache.record_glass_crack(bp, 77);
        let first = *cache.cracked_blocks.get(&bp).unwrap();
        assert_eq!(first >> 7, 1);
        assert!((first & 0x7F) > 0);
        assert!(cache.dirty_columns.contains(&ColumnPos::new(1, 0)));
        assert!(cache.dirty_columns.contains(&ColumnPos::new(0, 0)));
        assert!(cache.dirty_columns.contains(&ColumnPos::new(1, -1)));

        // Repeat crack escalates intensity while preserving the original fracture seed.
        cache.dirty_columns.clear();
        cache.record_glass_crack(bp, 999);
        let second = *cache.cracked_blocks.get(&bp).unwrap();
        assert_eq!(second >> 7, 2);
        assert_eq!(second & 0x7F, first & 0x7F);
        assert!(cache.dirty_columns.contains(&ColumnPos::new(1, 0)));
    }

    #[test]
    fn glass_shatter_cascade_schedules_expected_delays_rates_gains_and_drains() {
        let mut queue = Vec::new();
        schedule_glass_shatter_cascade(&mut queue, BlockPos::new(4, 65, -2), 0, 42);
        assert!((4..=6).contains(&queue.len()));

        let main = queue[0];
        assert_eq!(main.delay_s, 0.0);
        assert!((main.gain - 0.95).abs() < 1e-5);
        assert!((0.92..=1.06).contains(&main.rate));

        let scatter = queue[1];
        assert!((0.035..=0.075).contains(&scatter.delay_s));
        assert!((scatter.gain - 0.52).abs() < 1e-5);
        assert!((1.28..=1.48).contains(&scatter.rate));

        let tinkles = &queue[2..];
        assert!((2..=4).contains(&tinkles.len()));
        for t in tinkles {
            assert!((0.24..=0.82).contains(&t.delay_s));
            assert!((0.14..=0.26).contains(&t.gain));
            assert!((1.60..=2.10).contains(&t.rate));
        }

        // Multi-pane stagger caps at 4 panes total and staggers panes 1..=3 into 20-65 ms.
        for pane_idx in 1..=4 {
            let before = queue.len();
            schedule_glass_shatter_cascade(
                &mut queue,
                BlockPos::new(4 + pane_idx as i32, 65, -2),
                pane_idx,
                42 + pane_idx,
            );
            if pane_idx < MAX_MULTI_PANE_STAGGER {
                assert!(queue.len() > before);
                assert!((0.020..=0.065).contains(&queue[before].delay_s));
            } else {
                assert_eq!(queue.len(), before);
            }
        }

        // Stepping and flushing drains every scheduled sound cleanly as weapon/impact_glass.ogg.
        let total = queue.len();
        let mut emitted = Vec::new();
        flush_ready_glass_sounds(&mut queue, |s| emitted.push(s));
        assert_eq!(emitted.len(), 1, "pane 0 main shatter fires immediately");
        for _ in 0..100 {
            tick_pending_glass_sounds(&mut queue, 0.01);
            flush_ready_glass_sounds(&mut queue, |s| emitted.push(s));
        }
        assert!(queue.is_empty());
        assert_eq!(emitted.len(), total);
        assert!(emitted.iter().all(|s| s.clip == GLASS_IMPACT_CLIP && s.npc_fall.is_none()));
    }

    #[test]
    fn glass_cache_revision_advances_only_on_actual_mesh_change() {
        let mut cache = GlassColumnCache::default();
        let col = ColumnPos::new(2, -1);
        assert_eq!(cache.revision(), 0);

        // No-op operations on an empty column must not bump revision.
        assert!(!cache.set_column_quads(col, Vec::new()));
        assert!(!cache.remove_column_quads(&col));
        cache.clear_all();
        assert_eq!(cache.revision(), 0);

        let quad = CachedGlassQuad {
            corners: [
                [0.0, 64.0, 0.0],
                [1.0, 64.0, 0.0],
                [1.0, 65.0, 0.0],
                [0.0, 65.0, 0.0],
            ],
            normal: [0.0, 0.0, 1.0],
            uvs: [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            rgb: [0.76, 0.87, 0.94],
            alpha: 0.20,
            sky_01: 1.0,
            block_01: 0.0,
            kind: 0,
            is_pane: false,
            crack_code: 0,
        };

        // Inserting new quads advances revision; re-inserting identical quads does not.
        assert!(cache.set_column_quads(col, vec![quad]));
        assert_eq!(cache.revision(), 1);
        assert!(!cache.set_column_quads(col, vec![quad]));
        assert_eq!(cache.revision(), 1);

        // Modifying crack code or clearing advances revision monotonically.
        let mut cracked = quad;
        cracked.crack_code = 0x81;
        assert!(cache.set_column_quads(col, vec![cracked]));
        assert_eq!(cache.revision(), 2);
        cache.clear_all();
        assert_eq!(cache.revision(), 3);
        // Second clear on already-empty cache does not bump revision.
        cache.clear_all();
        assert_eq!(cache.revision(), 3);
    }

    #[test]
    fn glass_shader_validates_with_naga_and_uniform_layout_is_16_byte_aligned() {
        use wgpu::naga::{
            front::wgsl,
            valid::{Capabilities, ValidationFlags, Validator},
        };

        assert_eq!(std::mem::size_of::<GlassUniforms>(), 192);
        assert_eq!(std::mem::size_of::<GlassUniforms>() % 16, 0);

        let src = include_str!("../shaders/glass_surface.wgsl");
        let module = wgsl::parse_str(src)
            .unwrap_or_else(|e| panic!("glass_surface.wgsl:\n{}", e.emit_to_string(src)));
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("glass_surface.wgsl:\n{}", e.emit_to_string(src)));
        assert!(src.contains("eval_surface_fog"));
        assert!(src.contains("rim_fade"));
    }

    #[test]
    fn glass_dirty_column_budget_caps_per_frame_prioritizes_nearest_and_drains() {
        let mut cache = GlassColumnCache::default();
        let cam = ColumnPos::new(10, -5);
        for d in 0..10 {
            cache.dirty_columns.insert(ColumnPos::new(cam.x + d, cam.z));
        }

        let f1 = cache.take_dirty_budget(cam, MAX_GLASS_REBUILDS_PER_FRAME);
        assert_eq!(f1.len(), MAX_GLASS_REBUILDS_PER_FRAME);
        assert_eq!(
            f1,
            vec![
                ColumnPos::new(10, -5),
                ColumnPos::new(11, -5),
                ColumnPos::new(12, -5),
                ColumnPos::new(13, -5),
            ]
        );
        assert_eq!(cache.dirty_columns.len(), 6);

        let f2 = cache.take_dirty_budget(cam, MAX_GLASS_REBUILDS_PER_FRAME);
        assert_eq!(f2.len(), MAX_GLASS_REBUILDS_PER_FRAME);
        assert_eq!(
            f2,
            vec![
                ColumnPos::new(14, -5),
                ColumnPos::new(15, -5),
                ColumnPos::new(16, -5),
                ColumnPos::new(17, -5),
            ]
        );
        assert_eq!(cache.dirty_columns.len(), 2);

        let f3 = cache.take_dirty_budget(cam, MAX_GLASS_REBUILDS_PER_FRAME);
        assert_eq!(
            f3,
            vec![ColumnPos::new(18, -5), ColumnPos::new(19, -5)]
        );
        assert!(cache.dirty_columns.is_empty());
    }
}
