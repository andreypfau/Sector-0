use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::{ExtractSchedule, MainWorld, Render, RenderApp, RenderSystems};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client::camera::PlayerCamera;
use mcrs_minecraft_client::sky::SkyEnvironment;
use mcrs_minecraft_client_world::client_terrain_set::ClientTerrainSet;
use mcrs_minecraft_client_world::column_change::ColumnChange;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::joined_game::CurrentDimension;
use mcrs_minecraft_client_world::player_view::RequestedViewDistance;
use mcrs_minecraft_dimension_environment::environment::WeatherLevel;
use mcrs_minecraft_environment::{AdvanceTime, ClockTime, ClockTimeMarkers, Easing, WorldClocks};
use mcrs_minecraft_network::client::ConnectionEnded;
use mcrs_minecraft_render::sky::{ExtractedSky, SkyEffects};
use mcrs_minecraft_render::{CameraOrigin, FrameView, RenderDistance, WorldFog, WorldPass};
use mcrs_voxel::{BlockStateId, ColumnPos, LocalPos};

use crate::protocol_bridge::Sector0ClientWorldState;
use crate::render::config::Sector0RenderConfig;
use crate::render::geo_gbuffer::{GpuGeoRegistry, geo_vertex_layout};
use crate::render::light_cluster::{GpuLightCluster, ShadowSpotlightInput};
use crate::tactical::artillery::ArtilleryMapState;
use crate::tactical::uav::{UavControlState, active_uav_telemetry};

pub const SHADOW_ATLAS_WIDTH: u32 = 2048;
pub const SHADOW_ATLAS_HEIGHT: u32 = 2048;
pub const SUN_CASCADE_RES: u32 = 1024;
pub const SPOT_TILE_RES: u32 = 512;
pub const MAX_SHADOW_TILES: usize = 7; // 3 Sun CSM + 4 Spotlights
const MAX_OCCLUDER_QUADS: usize = 65_536;
const MAX_SKYLINE_QUADS: usize = 98_304;
const MAX_MACRO_QUADS: usize = 65_536;
const SKYLINE_VERT_START: u32 = (MAX_OCCLUDER_QUADS * 6) as u32;
const MACRO_VERT_START: u32 = SKYLINE_VERT_START + (MAX_SKYLINE_QUADS * 6) as u32;
const SKYLINE_COLUMNS_PER_FRAME: usize = 24;
const MACRO_COLUMNS_PER_FRAME: usize = 32;
const LOCAL_COLUMNS_PER_FRAME: usize = 9;
const LOCAL_REBLOCKED_COLUMNS_PER_FRAME: usize = 4;
const REBLOCKED_REBUILD_COOLDOWN_S: f64 = 0.50;

fn shadow_trace_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("SECTOR0_SHADOW_TRACE").is_ok_and(|v| v == "1"))
}

pub const NO_EXCLUDED_CASTER: u32 = u32::MAX;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ShadowTileUniforms {
    light_vp: [[f32; 4]; 4],
    exclude: [u32; 4],
}

const TILE_UNIFORM_STRIDE: usize = std::mem::size_of::<ShadowTileUniforms>().div_ceil(256) * 256;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct ShadowAtlasUniforms {
    pub sun_vp: [[[f32; 4]; 4]; 3],
    /// x = cascade0 radius, y = cascade1 radius, z = cascade_count, w = spot_count
    pub sun_splits: [f32; 4],
    pub spot_vp: [[[f32; 4]; 4]; 4],
    /// [u_min, v_min, u_max, v_max] guarded 1 texel inward per tile (0..3 sun, 3..7 spots)
    pub tile_uv_bounds: [[f32; 4]; 7],
    /// xyz = clamped sun_dir, w = enabled (0/1)
    pub sun_dir_enabled: [f32; 4],
    pub focus_relative: [f32; 4],
    /// x = c2 radius, y = c2 coverage, z/w = reserved
    pub far_params: [f32; 4],
}

#[derive(Resource)]
pub struct ShadowAtlasGpu {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub cmp_sampler: wgpu::Sampler,
    pub uniform_buffer: wgpu::Buffer,
    pub uniforms: ShadowAtlasUniforms,
    tile_uniform_buf: wgpu::Buffer,
    geo_pipeline: wgpu::RenderPipeline,
    block_pipeline: wgpu::RenderPipeline,
    geo_bgl: wgpu::BindGroupLayout,
    block_bg: wgpu::BindGroup,
    geo_bg_cache: Option<(u64, wgpu::BindGroup)>,
    block_vb: wgpu::Buffer,
    block_vert_count: u32,
    skyline_vert_count: u32,
    macro_vert_count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum CasterKind {
    None = 0,
    Solid = 1,
    Leaves = 2,
    Partial = 3,
}

#[derive(Clone, Copy, Debug)]
struct PartialBox {
    min: [f32; 3],
    max: [f32; 3],
}

#[derive(Default)]
struct CasterLookup {
    blocks_ptr: usize,
    state_count: usize,
    by_state: Vec<CasterKind>,
    partial_ranges: Vec<(u32, u16)>,
    partial_boxes: Vec<PartialBox>,
}

impl CasterLookup {
    fn ensure(&mut self, blocks: &Blocks) {
        let ptr = Arc::as_ptr(&blocks.0) as usize;
        let count = blocks.state_count();
        if self.blocks_ptr == ptr && self.state_count == count {
            return;
        }
        self.by_state.clear();
        self.partial_ranges.clear();
        self.partial_boxes.clear();
        self.by_state.reserve(count);
        self.partial_ranges.reserve(count);
        for id in blocks.states() {
            let st = blocks.state(id);
            let mut kind = CasterKind::None;
            let mut range = (0u32, 0u16);
            if !st.flags.contains(BlockStateFlags::IS_AIR) {
                if st.flags.contains(BlockStateFlags::IS_SOLID_RENDER) {
                    kind = CasterKind::Solid;
                } else if blocks
                    .owner(id)
                    .is_some_and(|b| b.identifier.as_str().ends_with("_leaves"))
                {
                    kind = CasterKind::Leaves;
                } else {
                    let start = self.partial_boxes.len() as u32;
                    for b in blocks.shape(st.occlusion_shape) {
                        let min = [b.min.x, b.min.y, b.min.z];
                        let max = [b.max.x, b.max.y, b.max.z];
                        if (max[0] - min[0]) > 1e-4
                            && (max[1] - min[1]) > 1e-4
                            && (max[2] - min[2]) > 1e-4
                        {
                            self.partial_boxes.push(PartialBox { min, max });
                        }
                    }
                    let added = self.partial_boxes.len() as u32 - start;
                    if added > 0 {
                        kind = CasterKind::Partial;
                        range = (start, added.min(u32::from(u16::MAX)) as u16);
                    }
                }
            }
            self.by_state.push(kind);
            self.partial_ranges.push(range);
        }
        self.blocks_ptr = ptr;
        self.state_count = count;
    }

    #[inline]
    fn get(&self, id: BlockStateId) -> CasterKind {
        self.by_state
            .get(id.index())
            .copied()
            .unwrap_or(CasterKind::None)
    }

    #[inline]
    fn partial_boxes(&self, id: BlockStateId) -> &[PartialBox] {
        let Some(&(start, len)) = self.partial_ranges.get(id.index()) else {
            return &[];
        };
        let s = start as usize;
        let e = s.saturating_add(usize::from(len));
        self.partial_boxes.get(s..e).unwrap_or(&[])
    }
}

#[cfg(test)]
#[derive(Clone, Copy)]
struct PrioritizedQuad {
    dist_sq: f32,
    verts: [[f32; 3]; 4],
}

#[derive(Default)]
struct OccluderScratch {
    solid: Vec<bool>,
    occupied_rows: Vec<bool>,
    occupied_y: Vec<bool>,
    partials: Vec<(IVec3, BlockStateId)>,
    mask_a: Vec<bool>,
    mask_b: Vec<bool>,
    #[cfg(test)]
    quads: Vec<PrioritizedQuad>,
}

struct CachedOccluderColumn {
    y_lo: i32,
    y_hi: i32,
    revision: u64,
    quads: Vec<[[f32; 3]; 4]>,
}

/// Per-column greedy local shadow occluder cache mirroring `SkylineCache`.
/// Clean columns are reused across chunk mutations and camera movement; only newly entered or
/// dirty columns are rebuilt within per-frame budgets.
#[derive(Default)]
struct LocalOccluderColumnCache {
    region: Option<(IVec2, i32)>,
    y_center: Option<i32>,
    r_y: i32,
    order: Vec<IVec2>,
    columns: HashMap<IVec2, CachedOccluderColumn>,
    revisions: HashMap<IVec2, u64>,
    dirty_immediate: HashSet<IVec2>,
    dirty_reblocked: HashSet<IVec2>,
    pending_immediate: bool,
    next_revision: u64,
}

impl LocalOccluderColumnCache {
    fn clear(&mut self) {
        self.region = None;
        self.y_center = None;
        self.r_y = 0;
        self.order.clear();
        self.columns.clear();
        self.revisions.clear();
        self.dirty_immediate.clear();
        self.dirty_reblocked.clear();
        self.pending_immediate = false;
    }

    fn contains_in_region(&self, col: IVec2) -> bool {
        self.region.is_none_or(|(center, chunks)| {
            let d = (col - center).abs();
            d.x <= chunks && d.y <= chunks
        })
    }

    fn invalidate_column(&mut self, col: IVec2, is_reblocked: bool) {
        if !self.contains_in_region(col) {
            return;
        }
        self.next_revision = self.next_revision.wrapping_add(1).max(1);
        self.revisions.insert(col, self.next_revision);
        if is_reblocked {
            if !self.dirty_immediate.contains(&col) {
                self.dirty_reblocked.insert(col);
            }
        } else {
            self.dirty_reblocked.remove(&col);
            self.dirty_immediate.insert(col);
            self.pending_immediate = true;
        }
    }

    /// Invalidates the column containing `(bx, bz)` and any adjacent column whose 1-block halo
    /// touches `(bx, bz)` so chunk-border faces and diagonal floor plinths stay seam-free.
    fn invalidate_block_xz(&mut self, bx: i32, bz: i32, is_reblocked: bool) {
        let sx = bx >> 4;
        let sz = bz >> 4;
        let lx = bx.rem_euclid(16);
        let lz = bz.rem_euclid(16);
        let dx_lo = if lx == 0 { -1 } else { 0 };
        let dx_hi = if lx == 15 { 1 } else { 0 };
        let dz_lo = if lz == 0 { -1 } else { 0 };
        let dz_hi = if lz == 15 { 1 } else { 0 };
        for dz in dz_lo..=dz_hi {
            for dx in dx_lo..=dx_hi {
                self.invalidate_column(IVec2::new(sx + dx, sz + dz), is_reblocked);
            }
        }
    }

    /// Invalidates a column and its 8 neighbors when a whole column arrives, fills, or departs.
    fn invalidate_neighborhood(&mut self, col: IVec2) {
        for dz in -1..=1 {
            for dx in -1..=1 {
                self.invalidate_column(col + IVec2::new(dx, dz), false);
            }
        }
    }

    fn has_immediate_work(&self) -> bool {
        self.pending_immediate || !self.dirty_immediate.is_empty()
    }

    fn recenter(
        &mut self,
        center: IVec2,
        chunks: i32,
        cam_y: i32,
        r_y: i32,
        step_y: i32,
    ) -> (bool, i32, i32) {
        let mut region_changed = false;
        if self.region != Some((center, chunks)) {
            self.region = Some((center, chunks));
            let inside = |p: IVec2| {
                let d = (p - center).abs();
                d.x <= chunks && d.y <= chunks
            };
            self.columns.retain(|p, _| inside(*p));
            self.revisions.retain(|p, _| inside(*p));
            self.dirty_immediate.retain(|p| inside(*p));
            self.dirty_reblocked.retain(|p| inside(*p));
            self.order.clear();
            let side = (2 * chunks + 1).max(0) as usize;
            self.order.reserve(side * side);
            for z in -chunks..=chunks {
                for x in -chunks..=chunks {
                    self.order.push(center + IVec2::new(x, z));
                }
            }
            self.order.sort_by(|&a, &b| {
                (a - center)
                    .length_squared()
                    .cmp(&(b - center).length_squared())
                    .then_with(|| (a.x, a.y).cmp(&(b.x, b.y)))
            });
            self.pending_immediate = true;
            region_changed = true;
        }
        if self.y_center.is_none_or(|cy| (cam_y - cy).abs() >= step_y) || self.r_y != r_y {
            self.y_center = Some(cam_y);
            self.r_y = r_y;
            self.pending_immediate = true;
        }
        let yc = self.y_center.unwrap_or(cam_y);
        (region_changed, yc - self.r_y, yc + self.r_y)
    }

    #[allow(clippy::too_many_arguments)]
    fn update_columns(
        &mut self,
        y_lo: i32,
        y_hi: i32,
        immediate_budget: usize,
        reblocked_budget: usize,
        allow_reblocked: bool,
        is_loaded: impl Fn(IVec2) -> bool,
        mut build_column: impl FnMut(IVec2, i32, i32) -> Vec<[[f32; 3]; 4]>,
    ) -> (usize, bool) {
        let mut rebuilt = 0usize;
        let mut ran_reblocked = false;

        if self.has_immediate_work() {
            let mut rem = immediate_budget;
            let mut still_pending = false;
            for &col in &self.order {
                let target_rev = self.revisions.get(&col).copied().unwrap_or(0);
                let dirty_now = self.dirty_immediate.contains(&col);
                let needs_build = match self.columns.get(&col) {
                    None => true,
                    Some(cached) => {
                        cached.y_lo != y_lo
                            || cached.y_hi != y_hi
                            || (dirty_now && cached.revision != target_rev)
                    }
                };
                if !needs_build {
                    self.dirty_immediate.remove(&col);
                    continue;
                }
                if !is_loaded(col) {
                    self.columns.insert(
                        col,
                        CachedOccluderColumn {
                            y_lo,
                            y_hi,
                            revision: target_rev,
                            quads: Vec::new(),
                        },
                    );
                    self.dirty_immediate.remove(&col);
                    self.dirty_reblocked.remove(&col);
                    continue;
                }
                if rem == 0 {
                    still_pending = true;
                    break;
                }
                let quads = build_column(col, y_lo, y_hi);
                self.columns.insert(
                    col,
                    CachedOccluderColumn {
                        y_lo,
                        y_hi,
                        revision: target_rev,
                        quads,
                    },
                );
                self.dirty_immediate.remove(&col);
                self.dirty_reblocked.remove(&col);
                rem -= 1;
                rebuilt += 1;
            }
            self.pending_immediate = still_pending;
        }

        if allow_reblocked && !self.dirty_reblocked.is_empty() {
            let mut rem = reblocked_budget;
            for &col in &self.order {
                if !self.dirty_reblocked.contains(&col) {
                    continue;
                }
                let target_rev = self.revisions.get(&col).copied().unwrap_or(0);
                if self.columns.get(&col).is_some_and(|c| {
                    c.revision == target_rev && c.y_lo == y_lo && c.y_hi == y_hi
                }) {
                    self.dirty_reblocked.remove(&col);
                    continue;
                }
                if !is_loaded(col) {
                    self.columns.insert(
                        col,
                        CachedOccluderColumn {
                            y_lo,
                            y_hi,
                            revision: target_rev,
                            quads: Vec::new(),
                        },
                    );
                    self.dirty_reblocked.remove(&col);
                    continue;
                }
                if rem == 0 {
                    break;
                }
                let quads = build_column(col, y_lo, y_hi);
                self.columns.insert(
                    col,
                    CachedOccluderColumn {
                        y_lo,
                        y_hi,
                        revision: target_rev,
                        quads,
                    },
                );
                self.dirty_reblocked.remove(&col);
                rem -= 1;
                rebuilt += 1;
                ran_reblocked = true;
            }
        }

        (rebuilt, ran_reblocked)
    }

    fn write_vertices(
        &self,
        sec_base: IVec3,
        max_quads: usize,
        out_vertices: &mut Vec<[f32; 3]>,
    ) {
        out_vertices.clear();
        if max_quads == 0 {
            return;
        }
        let mut total_quads = 0usize;
        for &col_pos in &self.order {
            let Some(col) = self.columns.get(&col_pos) else {
                continue;
            };
            if col.quads.is_empty() {
                continue;
            }
            let take = col.quads.len().min(max_quads.saturating_sub(total_quads));
            if take == 0 {
                break;
            }
            let ox = (col_pos.x * 16 - sec_base.x) as f32;
            let oy = (col.y_lo - sec_base.y) as f32;
            let oz = (col_pos.y * 16 - sec_base.z) as f32;
            out_vertices.reserve(take * 6);
            for &q in &col.quads[..take] {
                let a = [q[0][0] + ox, q[0][1] + oy, q[0][2] + oz];
                let b = [q[1][0] + ox, q[1][1] + oy, q[1][2] + oz];
                let c = [q[2][0] + ox, q[2][1] + oy, q[2][2] + oz];
                let d = [q[3][0] + ox, q[3][1] + oy, q[3][2] + oz];
                out_vertices.extend_from_slice(&[a, b, c, a, c, d]);
            }
            total_quads += take;
            if total_quads >= max_quads {
                break;
            }
        }
    }
}

#[derive(Resource, Default)]
struct LocalShadowOccluders {
    focus_relative: Vec3,
    radii: [f32; 3],
    skyline: SkylineCache,
    macro_skyline: SkylineCache,
    column_cache: LocalOccluderColumnCache,
    aerial: bool,
    flight_ground: Option<(u32, f32)>,
    flight_offset: Vec3,
    /// Section-relative positions `[f32; 3]` (6 vertices per quad) rebuilt on dirty columns / movement.
    vertices: Arc<Vec<[f32; 3]>>,
    caster_lut: CasterLookup,
    scratch: OccluderScratch,
    last_center: Option<IVec3>,
    last_section: Option<IVec3>,
    last_rebuild_s: Option<f64>,
    last_dimension: Option<String>,
    generation: u64,
    dirty: bool,
    reblocked_dirty: bool,
}

#[derive(Resource, Default)]
pub(super) struct ExtractedShadowState {
    day_clock: Option<ClockTime>,
    clock_fraction: f32,
    rain_level: f32,
    thunder_level: f32,
    render_distance: u8,
    view_east: f32,
    focus_relative: Vec3,
    radii: [f32; 3],
    skyline_generation: u64,
    skyline_coverage: f32,
    skyline_update: Option<Arc<Vec<[f32; 3]>>>,
    macro_generation: u64,
    macro_coverage: f32,
    macro_update: Option<Arc<Vec<[f32; 3]>>>,
    config: Sector0RenderConfig,
    occluder_update: Option<Arc<Vec<[f32; 3]>>>,
    generation: u64,
}

#[must_use]
pub fn clamp_sun_direction(raw: Vec3) -> Vec3 {
    if !raw.is_finite() || raw.length_squared() < 1e-6 {
        return Vec3::new(0.45, 0.82, 0.35).normalize();
    }
    let mut n = raw.normalize();
    if n.y < 0.16 {
        n.y = 0.16;
        n = n.normalize();
    }
    n
}

/// Match Sector0AtmosphereState: the sun and moon move in the X/Y plane.
#[must_use]
pub(crate) fn compute_sky_light_dir(sky: Option<&ExtractedSky>) -> Vec3 {
    if let Some(sky) = sky {
        let sun_a = sky.uniform.angles[0];
        let raw = if sun_a.is_finite() && sun_a.cos() >= -0.24 {
            Vec3::new(-sun_a.sin(), sun_a.cos(), 0.0)
        } else {
            let moon_a = sky.uniform.angles[1];
            if moon_a.is_finite() {
                Vec3::new(-moon_a.sin(), moon_a.cos(), 0.0)
            } else {
                Vec3::new(0.48, 0.78, 0.44)
            }
        };
        clamp_sun_direction(raw)
    } else {
        clamp_sun_direction(Vec3::new(0.48, 0.78, 0.44))
    }
}

/// Computes a texel-snapped orthographic light View-Projection matrix for a Sun/Moon CSM cascade.
/// Standard-Z `[0..1]` (`Mat4::orthographic_rh`) matches WebGPU/Vulkan shadow depth testing.
#[must_use]
pub fn build_texel_snapped_cascade_vp(
    cam_offset: Vec3,
    sun_dir: Vec3,
    radius_m: f32,
    tile_res: u32,
) -> Mat4 {
    cascade_for_section(IVec3::ZERO, cam_offset, sun_dir, radius_m, tile_res)
}

fn cascade_for_section(
    section: IVec3,
    cam_offset: Vec3,
    sun_dir: Vec3,
    radius_m: f32,
    tile_res: u32,
) -> Mat4 {
    let dir = clamp_sun_direction(sun_dir);
    let cam_offset = if cam_offset.is_finite() {
        cam_offset
    } else {
        Vec3::ZERO
    };
    let r = if radius_m.is_finite() && radius_m > 1.0 {
        radius_m
    } else {
        32.0
    };
    // Keep the basis continuous through noon.
    let up = if dir.z.abs() < 0.96 { Vec3::Z } else { Vec3::Y };
    let base_view = Mat4::look_to_rh(Vec3::ZERO, -dir, up);
    // Anchor the grid in world space. Only the small sub-texel correction goes
    // back to f32, even when the camera is millions of blocks from spawn.
    let base = glam::DVec3::from_array(section.as_dvec3().to_array()) * 16.0;
    let light_pos = base_view
        .as_dmat4()
        .transform_point3(base + cam_offset.as_dvec3());
    let step = f64::from(2.0 * r) / f64::from(tile_res.max(1));
    let phase = light_pos.truncate() - (light_pos.truncate() / step).floor() * step;
    let center_ws = cam_offset
        - base_view
            .transpose()
            .transform_vector3(phase.as_vec2().extend(0.0));

    // Cover the outer fade even at grazing sun angles. The shader converts
    // the world-space bias to depth units using this same span.
    let half_depth = (r * 1.15).max(42.0);
    let eye = center_ws + dir * half_depth;
    let view = Mat4::look_to_rh(eye, -dir, up);
    let proj = Mat4::orthographic_rh(-r, r, -r, r, 0.5, half_depth * 2.0 + 0.5);
    proj * view
}

#[must_use]
pub fn build_spotlight_vp(pos_rel: Vec3, dir: Vec3, cos_outer: f32, range_m: f32) -> Mat4 {
    let forward = if dir.is_finite() && dir.length_squared() > 1e-6 {
        dir.normalize()
    } else {
        Vec3::NEG_Z
    };
    let up = if forward.y.abs() > 0.96 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    let view = Mat4::look_to_rh(pos_rel, forward, up);
    let half_angle = if cos_outer.is_finite() {
        cos_outer.clamp(0.05, 0.995).acos()
    } else {
        0.5
    };
    let fov_y = (half_angle * 2.0).clamp(0.15, std::f32::consts::FRAC_PI_2 * 1.65);
    let far = if range_m.is_finite() && range_m > 1.0 {
        range_m
    } else {
        32.0
    };
    let proj = Mat4::perspective_rh(fov_y, 1.0, 0.25, far);
    proj * view
}

/// Computes guarded `[u_min, v_min, u_max, v_max]` UV rectangles inset by 1 texel on all 4 edges
/// to prevent PCF cross-tile bleed inside the 4-quadrant `2048×2048` atlas.
#[must_use]
pub fn atlas_tile_uv_bounds() -> [[f32; 4]; 7] {
    let w = SHADOW_ATLAS_WIDTH as f32;
    let h = SHADOW_ATLAS_HEIGHT as f32;
    let rect = |x0: u32, y0: u32, rw: u32, rh: u32| {
        [
            (x0 as f32 + 1.0) / w,
            (y0 as f32 + 1.0) / h,
            ((x0 + rw) as f32 - 1.0) / w,
            ((y0 + rh) as f32 - 1.0) / h,
        ]
    };
    [
        // Tile 0 (C0 Near): top-left quadrant
        rect(0, 0, SUN_CASCADE_RES, SUN_CASCADE_RES),
        // Tile 1 (C1 Mid): top-right quadrant
        rect(SUN_CASCADE_RES, 0, SUN_CASCADE_RES, SUN_CASCADE_RES),
        // Tile 2 (C2 Far Macro): bottom-left quadrant
        rect(0, SUN_CASCADE_RES, SUN_CASCADE_RES, SUN_CASCADE_RES),
        // Tiles 3..6 (4 Spotlights): 2×2 grid in bottom-right quadrant
        rect(SUN_CASCADE_RES, SUN_CASCADE_RES, SPOT_TILE_RES, SPOT_TILE_RES),
        rect(
            SUN_CASCADE_RES + SPOT_TILE_RES,
            SUN_CASCADE_RES,
            SPOT_TILE_RES,
            SPOT_TILE_RES,
        ),
        rect(
            SUN_CASCADE_RES,
            SUN_CASCADE_RES + SPOT_TILE_RES,
            SPOT_TILE_RES,
            SPOT_TILE_RES,
        ),
        rect(
            SUN_CASCADE_RES + SPOT_TILE_RES,
            SUN_CASCADE_RES + SPOT_TILE_RES,
            SPOT_TILE_RES,
            SPOT_TILE_RES,
        ),
    ]
}

pub struct Sector0ShadowPassPlugin;

impl Plugin for Sector0ShadowPassPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LocalShadowOccluders>()
            .add_systems(Update, mark_occluders_dirty.after(ClientTerrainSet::Settle))
            .add_systems(
                PostUpdate,
                rebuild_local_block_occluders
                    .after(crate::tactical::artillery::override_artillery_strategic_camera),
            )
            .add_systems(Last, sync_wrapped_day_fog_and_clear_color);

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedShadowState>()
            .add_systems(ExtractSchedule, extract_shadow_state)
            .add_systems(
                Render,
                correct_sky_angles
                    .after(RenderSystems::ExtractCommands)
                    .before(RenderSystems::Prepare),
            )
            .add_systems(
                Core3d,
                raster_shadow_atlas
                    .in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Upload)
                    .before(WorldPass::Entities),
            );
    }
}

fn mark_occluders_dirty(
    mut ended: Option<MessageReader<ConnectionEnded>>,
    dimension: Query<&CurrentDimension>,
    mut changes: MessageReader<ColumnChange>,
    mut occluders: ResMut<LocalShadowOccluders>,
) {
    if ended.as_mut().is_some_and(|r| r.read().count() > 0) {
        occluders.clear_for_reset();
        let _ = changes.read().count();
        return;
    }
    let current_dim = dimension.iter().next().map(|d| d.key.as_str());
    occluders.sync_dimension(current_dim);

    let (radius, _, _) = caster_radii(occluders.aerial);
    let local_chunks = (radius + 15) / 16;
    for change in changes.read() {
        let (sx, sz, reblocked_pos) = match change {
            ColumnChange::Arrived(p, _) | ColumnChange::Departed(p, _) => (p.x, p.z, None),
            ColumnChange::Filled(p) => (p.0.x, p.0.z, None),
            ColumnChange::Reblocked(p, _) => (p.x >> 4, p.z >> 4, Some(*p)),
            ColumnChange::Relit(..) | ColumnChange::Signed(..) => continue,
        };
        // Distant streaming columns cannot change a face in this local mesh.
        let col_pos = IVec2::new(sx, sz);
        occluders.skyline.invalidate(col_pos);
        occluders.macro_skyline.invalidate(col_pos);
        if occluders.last_center.is_none_or(|c| {
            let cx = c.x >> 4;
            let cz = c.z >> 4;
            (sx - cx).abs() <= local_chunks + 1 && (sz - cz).abs() <= local_chunks + 1
        }) {
            if let Some(bp) = reblocked_pos {
                occluders.column_cache.invalidate_block_xz(bp.x, bp.z, true);
                occluders.reblocked_dirty = true;
            } else {
                occluders.column_cache.invalidate_neighborhood(col_pos);
                occluders.dirty = true;
            }
        }
    }
}

fn cascade_radii(view_chunks: u8, count: u32) -> [f32; 3] {
    let vd_blocks = f32::from(view_chunks.clamp(2, 40)) * 16.0;
    match count {
        0 => [32.0, 128.0, 0.0],
        1 => [vd_blocks.min(96.0), vd_blocks.min(224.0), 0.0],
        2 => [vd_blocks.min(56.0), vd_blocks.min(224.0), 0.0],
        _ => [vd_blocks.min(64.0), vd_blocks.min(192.0), vd_blocks.min(640.0)],
    }
}

fn draw_far_tile(cascades: u32, tile: usize) -> bool {
    (cascades == 1 && tile == 0) || (cascades >= 2 && tile == 1)
}

fn draw_macro_tile(cascades: u32, tile: usize) -> bool {
    cascades >= 3 && tile == 2
}

// The sun/moon path lies in the X/Y plane. Along a row of terrain only
// height transitions in X and the tops of overhangs can shadow the surface.
// Keep integer world coordinates until upload to avoid precision loss.
#[derive(Clone, Copy)]
struct SkylineQuad {
    a: IVec3,
    b: IVec3,
}

impl SkylineQuad {
    fn append_vertices(self, dst: &mut Vec<[f32; 3]>, base: IVec3) {
        let a = (self.a - base).as_vec3();
        let b = (self.b - base).as_vec3();
        let lo = [a.x, a.y, a.z];
        let hi = [b.x, b.y, b.z];
        if self.a.z == self.b.z {
            // Vertical Z-wall in XY plane (north/south skyline step).
            dst.extend_from_slice(&[lo, [b.x, a.y, a.z], hi, lo, hi, [a.x, b.y, a.z]]);
        } else {
            dst.extend_from_slice(&[lo, [b.x, b.y, a.z], hi, lo, hi, [a.x, a.y, b.z]]);
        }
    }
}

type Surface = Option<(i32, bool)>; // top Y and whether to retain a roof/canopy

fn emit_skyline_grid<const W: usize, const H: usize>(
    quads: &mut Vec<SkylineQuad>,
    origin: IVec2,
    cell_size: i32,
    min_step: u32,
    west: [Surface; H],
    north: [Surface; W],
    grid: [[Surface; W]; H],
) {
    let step_span = |a: Surface, b: Surface| match (a, b) {
        (Some((ha, _)), Some((hb, _))) if ha.abs_diff(hb) >= min_step => {
            Some((ha.min(hb), ha.max(hb)))
        }
        _ => None,
    };

    let mut prev_row = north;
    for (z, row) in grid.iter().enumerate() {
        let wz = origin.y + z as i32 * cell_size;

        // Horizontal roof/canopy caps merged along X.
        let mut roof: Option<(i32, i32)> = None;
        for (x, cell) in row.iter().copied().chain(std::iter::once(None)).enumerate() {
            let wx = origin.x + x as i32 * cell_size;
            if let Some((x0, y)) = roof
                && cell != Some((y, true))
            {
                quads.push(SkylineQuad {
                    a: IVec3::new(x0, y, wz),
                    b: IVec3::new(wx, y, wz + cell_size),
                });
                roof = None;
            }
            if let Some((y, true)) = cell {
                roof.get_or_insert((wx, y));
            }
        }

        // Z-facing vertical walls (north/south steps) RLE-merged along X.
        let mut z_run: Option<(i32, i32, i32)> = None;
        for (x, (prev_c, cur_c)) in prev_row
            .iter()
            .copied()
            .zip(row.iter().copied())
            .chain(std::iter::once((None, None)))
            .enumerate()
        {
            let span = step_span(prev_c, cur_c);
            let wx = origin.x + x as i32 * cell_size;
            match (z_run, span) {
                (Some((_, lo, hi)), Some((slo, shi))) if lo == slo && hi == shi => {}
                (Some((x0, lo, hi)), next) => {
                    quads.push(SkylineQuad {
                        a: IVec3::new(x0, lo, wz),
                        b: IVec3::new(wx, hi, wz),
                    });
                    z_run = next.map(|(slo, shi)| (wx, slo, shi));
                }
                (None, next) => {
                    z_run = next.map(|(slo, shi)| (wx, slo, shi));
                }
            }
        }

        prev_row = *row;
    }

    // X-facing vertical walls (east/west steps) RLE-merged along Z.
    for x in 0..W {
        let wx = origin.x + x as i32 * cell_size;
        let mut x_run: Option<(i32, i32, i32)> = None;
        for z in 0..=H {
            let span = if z < H {
                let prev_c = if x == 0 {
                    west.get(z).copied().flatten()
                } else {
                    grid.get(z).and_then(|r| r.get(x - 1)).copied().flatten()
                };
                let cur_c = grid.get(z).and_then(|r| r.get(x)).copied().flatten();
                step_span(prev_c, cur_c)
            } else {
                None
            };
            let wz = origin.y + z as i32 * cell_size;
            match (x_run, span) {
                (Some((_, lo, hi)), Some((slo, shi))) if lo == slo && hi == shi => {}
                (Some((z0, lo, hi)), next) => {
                    quads.push(SkylineQuad {
                        a: IVec3::new(wx, lo, z0),
                        b: IVec3::new(wx, hi, wz),
                    });
                    x_run = next.map(|(slo, shi)| (wz, slo, shi));
                }
                (None, next) => {
                    x_run = next.map(|(slo, shi)| (wz, slo, shi));
                }
            }
        }
    }
}

fn column_bounds(col: &mcrs_minecraft_client_world::column::Column) -> Option<(i32, i32)> {
    let mut ys = col.sections().filter_map(|(sy, sec)| sec.map(|_| sy));
    let bottom = ys.next()?;
    Some((ys.last().unwrap_or(bottom), bottom))
}

fn column_surface(
    col: &mcrs_minecraft_client_world::column::Column,
    blocks: &Blocks,
    caster_lut: &CasterLookup,
    x: u8,
    z: u8,
    top: i32,
    bottom: i32,
) -> Surface {
    for sy in (bottom..=top).rev() {
        let Some(section) = col.section(sy) else {
            continue;
        };
        for y in (0..16).rev() {
            let Some(&id) = section.blocks.get(LocalPos::new(x, y, z).index()) else {
                continue;
            };
            let leaves = match caster_lut.get(id) {
                CasterKind::Solid => false,
                CasterKind::Leaves => true,
                CasterKind::None | CasterKind::Partial => continue,
            };
            let top_y = sy * 16 + i32::from(y) + 1;
            let below = top_y - 4;
            let cover = leaves
                || col
                    .section(below >> 4)
                    .and_then(|s| s.blocks.get(LocalPos::new(x, below as u8, z).index()))
                    .is_none_or(|&b| blocks.state(b).flags.contains(BlockStateFlags::IS_AIR));
            return Some((top_y, cover));
        }
    }
    None
}

fn macro_cell_surface(
    col: &mcrs_minecraft_client_world::column::Column,
    blocks: &Blocks,
    caster_lut: &CasterLookup,
    cx: u8,
    cz: u8,
    top: i32,
    bottom: i32,
) -> Surface {
    let x0 = cx * 4;
    let z0 = cz * 4;
    // Scan top-down across all 16 columns in the 4×4 cell so the first occupied Y is the exact max.
    for sy in (bottom..=top).rev() {
        let Some(section) = col.section(sy) else {
            continue;
        };
        for y in (0..16).rev() {
            let mut found = false;
            let mut cover = false;
            for dz in 0..4u8 {
                let z = z0 + dz;
                for dx in 0..4u8 {
                    let x = x0 + dx;
                    let Some(&id) = section.blocks.get(LocalPos::new(x, y, z).index()) else {
                        continue;
                    };
                    let leaves = match caster_lut.get(id) {
                        CasterKind::Solid => false,
                        CasterKind::Leaves => true,
                        CasterKind::None | CasterKind::Partial => continue,
                    };
                    found = true;
                    if !cover {
                        let top_y = sy * 16 + i32::from(y) + 1;
                        let below = top_y - 4;
                        cover = leaves
                            || col
                                .section(below >> 4)
                                .and_then(|s| {
                                    s.blocks.get(LocalPos::new(x, below as u8, z).index())
                                })
                                .is_none_or(|&b| {
                                    blocks.state(b).flags.contains(BlockStateFlags::IS_AIR)
                                });
                    }
                }
            }
            if found {
                return Some((sy * 16 + i32::from(y) + 1, cover));
            }
        }
    }
    None
}

fn skyline_column(
    pos: IVec2,
    columns: &ColumnStore,
    blocks: &Blocks,
    caster_lut: &CasterLookup,
) -> Vec<SkylineQuad> {
    let mut quads = Vec::new();
    let Some(column) = columns.get(ColumnPos::new(pos.x, pos.y)) else {
        return quads;
    };
    let Some((top, bottom)) = column_bounds(column) else {
        return quads;
    };
    let west_col = columns
        .get(ColumnPos::new(pos.x - 1, pos.y))
        .and_then(|col| column_bounds(col).map(|(t, b)| (col, t, b)));
    let north_col = columns
        .get(ColumnPos::new(pos.x, pos.y - 1))
        .and_then(|col| column_bounds(col).map(|(t, b)| (col, t, b)));
    let west: [Surface; 16] = std::array::from_fn(|z| {
        west_col.and_then(|(c, t, b)| column_surface(c, blocks, caster_lut, 15, z as u8, t, b))
    });
    let north: [Surface; 16] = std::array::from_fn(|x| {
        north_col.and_then(|(c, t, b)| column_surface(c, blocks, caster_lut, x as u8, 15, t, b))
    });
    let grid: [[Surface; 16]; 16] = std::array::from_fn(|z| {
        std::array::from_fn(|x| {
            column_surface(column, blocks, caster_lut, x as u8, z as u8, top, bottom)
        })
    });
    emit_skyline_grid(&mut quads, pos * 16, 1, 1, west, north, grid);
    quads
}

fn macro_skyline_column(
    pos: IVec2,
    columns: &ColumnStore,
    blocks: &Blocks,
    caster_lut: &CasterLookup,
) -> Vec<SkylineQuad> {
    let mut quads = Vec::new();
    let Some(column) = columns.get(ColumnPos::new(pos.x, pos.y)) else {
        return quads;
    };
    let Some((top, bottom)) = column_bounds(column) else {
        return quads;
    };
    let west_col = columns
        .get(ColumnPos::new(pos.x - 1, pos.y))
        .and_then(|col| column_bounds(col).map(|(t, b)| (col, t, b)));
    let north_col = columns
        .get(ColumnPos::new(pos.x, pos.y - 1))
        .and_then(|col| column_bounds(col).map(|(t, b)| (col, t, b)));
    let west: [Surface; 4] = std::array::from_fn(|cz| {
        west_col.and_then(|(c, t, b)| macro_cell_surface(c, blocks, caster_lut, 3, cz as u8, t, b))
    });
    let north: [Surface; 4] = std::array::from_fn(|cx| {
        north_col.and_then(|(c, t, b)| macro_cell_surface(c, blocks, caster_lut, cx as u8, 3, t, b))
    });
    let grid: [[Surface; 4]; 4] = std::array::from_fn(|cz| {
        std::array::from_fn(|cx| {
            macro_cell_surface(column, blocks, caster_lut, cx as u8, cz as u8, top, bottom)
        })
    });
    emit_skyline_grid(&mut quads, pos * 16, 4, 2, west, north, grid);
    quads
}

#[derive(Clone, Copy)]
struct SkylineSpec {
    max_quads: usize,
    columns_per_frame: usize,
    min_coverage: f32,
    build_column: fn(IVec2, &ColumnStore, &Blocks, &CasterLookup) -> Vec<SkylineQuad>,
}

#[derive(Default)]
struct SkylineCache {
    region: Option<(IVec2, i32)>,
    order: Vec<IVec2>,
    columns: HashMap<IVec2, Vec<SkylineQuad>>,
    pending: bool,
    upload_delay: u8,
    section: Option<IVec3>,
    vertices: Arc<Vec<[f32; 3]>>,
    coverage: f32,
    generation: u64,
}

impl SkylineCache {
    fn clear(&mut self) {
        self.region = None;
        self.order.clear();
        self.columns.clear();
        self.pending = false;
        self.upload_delay = 0;
        self.section = None;
        Arc::make_mut(&mut self.vertices).clear();
        self.coverage = 0.0;
        self.generation = self.generation.wrapping_add(1);
    }

    fn invalidate(&mut self, pos: IVec2) {
        // The eastern and southern neighbours hold shared X/Z boundary walls.
        for p in [pos, pos + IVec2::X, pos + IVec2::Y] {
            self.pending |= self.columns.remove(&p).is_some();
        }
    }

    fn recenter(&mut self, center: IVec2, chunks: i32) {
        if self.region != Some((center, chunks)) {
            self.region = Some((center, chunks));
            self.order.clear();
            let inside = |p: IVec2| {
                // A teleport can separate cached columns by millions of chunks.
                let delta = (p - center).abs();
                delta.max_element() <= chunks && delta.length_squared() <= chunks * chunks
            };
            self.columns.retain(|p, _| inside(*p));
            for z in -chunks..=chunks {
                for x in -chunks..=chunks {
                    let p = center + IVec2::new(x, z);
                    if inside(p) {
                        self.order.push(p);
                    }
                }
            }
            self.order.sort_by_key(|&p| (p - center).length_squared());
            self.pending = true;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn update(
        &mut self,
        focus: IVec3,
        radius: f32,
        section: IVec3,
        columns: &ColumnStore,
        blocks: &Blocks,
        caster_lut: &CasterLookup,
        spec: SkylineSpec,
    ) {
        let center = IVec2::new(focus.x >> 4, focus.z >> 4);
        let chunks = (radius / 16.).ceil() as i32 + 2;
        self.recenter(center, chunks);
        let rebase = self.section != Some(section);
        if !self.pending && !rebase {
            return;
        }
        if self.pending {
            let mut budget = spec.columns_per_frame;
            self.pending = false;
            for &p in &self.order {
                if let std::collections::hash_map::Entry::Vacant(slot) = self.columns.entry(p) {
                    if columns.get(ColumnPos::new(p.x, p.y)).is_none() {
                        // Record unloaded slots without spending frame budget so invalidate()
                        // still triggers when those columns later arrive.
                        slot.insert(Vec::new());
                        continue;
                    }
                    if budget == 0 {
                        self.pending = true;
                        break;
                    }
                    slot.insert((spec.build_column)(p, columns, blocks, caster_lut));
                    budget -= 1;
                }
            }
        }
        // Batch streaming arrivals. Never defer a render-origin shift.
        if self.pending && !rebase && self.upload_delay > 0 {
            self.upload_delay -= 1;
            return;
        }
        self.upload_delay = 3;
        self.rebuild_vertices(center, section, radius, spec.max_quads, spec.min_coverage);
    }

    fn rebuild_vertices(
        &mut self,
        center: IVec2,
        section: IVec3,
        radius: f32,
        max_quads: usize,
        min_coverage: f32,
    ) {
        let vertices = Arc::make_mut(&mut self.vertices);
        vertices.clear();
        let radius = if radius.is_finite() {
            radius.max(0.0)
        } else {
            0.0
        };
        let floor = min_coverage.min(radius);
        self.coverage = radius;
        let base = section * 16;
        for &p in &self.order {
            let Some(quads) = self.columns.get(&p) else {
                // Columns populate strictly outward in `self.order`; cap coverage at the first unbuilt ring.
                let distance = (p - center).as_vec2().length() - std::f32::consts::SQRT_2;
                self.coverage = (distance * 16.).clamp(floor, radius);
                break;
            };
            if vertices.len() / 6 + quads.len() > max_quads {
                // Never cut through a column. Fade before the first omitted
                // chunk, allowing for movement anywhere in the focus chunk.
                let distance = (p - center).as_vec2().length() - std::f32::consts::SQRT_2;
                self.coverage = (distance * 16.).clamp(floor, radius);
                break;
            }
            for quad in quads {
                quad.append_vertices(vertices, base);
            }
        }
        self.section = Some(section);
        self.generation = self.generation.wrapping_add(1);
    }
}

impl LocalShadowOccluders {
    // A render-origin shift alone doesn't change the blocks casting shadows.
    // Move the existing vertices by exactly one integer section offset.
    fn rebase(&mut self, next: IVec3) {
        let Some(old) = self.last_section.replace(next) else {
            return;
        };
        if old == next {
            return;
        }
        let delta = ((old - next) * 16).as_vec3();
        for [x, y, z] in Arc::make_mut(&mut self.vertices) {
            *x += delta.x;
            *y += delta.y;
            *z += delta.z;
        }
        self.generation = self.generation.wrapping_add(1);
    }

    fn reblocked_cooldown_elapsed(&self, now_s: f64) -> bool {
        self.last_rebuild_s.is_none_or(|last| {
            !now_s.is_finite() || now_s < last || (now_s - last) >= REBLOCKED_REBUILD_COOLDOWN_S
        })
    }

    fn should_rebuild(&self, moved_far: bool, now_s: f64) -> bool {
        if self.dirty
            || moved_far
            || self.last_section.is_none()
            || self.column_cache.has_immediate_work()
        {
            return true;
        }
        if self.reblocked_dirty || !self.column_cache.dirty_reblocked.is_empty() {
            return self.reblocked_cooldown_elapsed(now_s);
        }
        false
    }

    fn clear_for_reset(&mut self) {
        Arc::make_mut(&mut self.vertices).clear();
        self.skyline.clear();
        self.macro_skyline.clear();
        self.column_cache.clear();
        self.last_center = None;
        self.last_section = None;
        self.last_rebuild_s = None;
        self.last_dimension = None;
        self.flight_ground = None;
        self.flight_offset = Vec3::ZERO;
        self.dirty = false;
        self.reblocked_dirty = false;
        self.generation = self.generation.wrapping_add(1);
    }

    fn sync_dimension(&mut self, current_dim: Option<&str>) -> bool {
        let Some(cur) = current_dim else {
            return false;
        };
        let switched = self
            .last_dimension
            .as_deref()
            .is_some_and(|prev| prev != cur);
        if switched {
            self.clear_for_reset();
        }
        if self.last_dimension.as_deref() != Some(cur) {
            self.last_dimension = Some(cur.to_owned());
        }
        switched
    }
}

#[cfg(test)]
#[inline]
fn has_adj_wall_above(is_solid: impl Fn(i32, i32, i32) -> bool, x: i32, y: i32, z: i32) -> bool {
    is_solid(x - 1, y + 1, z)
        || is_solid(x + 1, y + 1, z)
        || is_solid(x, y + 1, z - 1)
        || is_solid(x, y + 1, z + 1)
        || is_solid(x - 1, y + 1, z - 1)
        || is_solid(x + 1, y + 1, z - 1)
        || is_solid(x - 1, y + 1, z + 1)
        || is_solid(x + 1, y + 1, z + 1)
}

#[inline]
fn has_adj_wall_above_idx(solid: &[bool], above: usize, stride_z: usize) -> bool {
    solid[above - 1]
        || solid[above + 1]
        || solid[above - stride_z]
        || solid[above + stride_z]
        || solid[above - stride_z - 1]
        || solid[above - stride_z + 1]
        || solid[above + stride_z - 1]
        || solid[above + stride_z + 1]
}

#[cfg(test)]
#[inline]
fn quad_dist_sq_to_point(min: [f32; 3], max: [f32; 3], p: Vec3) -> f32 {
    let dx = (min[0] - p.x).max(0.0).max(p.x - max[0]);
    let dy = (min[1] - p.y).max(0.0).max(p.y - max[1]);
    let dz = (min[2] - p.z).max(0.0).max(p.z - max[2]);
    dx * dx + dy * dy + dz * dz
}

/// Greedy 2D rectangle merger over a `u_len × v_len` mask (`mask[v * u_len + u]`).
/// Clears every merged cell in-place and invokes `emit(u0, v0, u1, v1)`.
fn greedy_merge_2d(
    mask: &mut [bool],
    u_len: usize,
    v_len: usize,
    mut emit: impl FnMut(usize, usize, usize, usize),
) {
    for v in 0..v_len {
        let row_off = v * u_len;
        let mut u = 0;
        while u < u_len {
            if !mask[row_off + u] {
                u += 1;
                continue;
            }
            let mut w = 1;
            while u + w < u_len && mask[row_off + u + w] {
                w += 1;
            }
            let mut h = 1;
            'grow: while v + h < v_len {
                let next_row = (v + h) * u_len + u;
                for du in 0..w {
                    if !mask[next_row + du] {
                        break 'grow;
                    }
                }
                h += 1;
            }
            for dv in 0..h {
                let clear_row = (v + dv) * u_len + u;
                for du in 0..w {
                    mask[clear_row + du] = false;
                }
            }
            emit(u, v, u + w, v + h);
            u += w;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_partial_box_quads(
    rx: f32,
    ry: f32,
    rz: f32,
    box_shape: PartialBox,
    adj_solid: [bool; 6], // [+Y, -Y, -X, +X, -Z, +Z]
    mut emit: impl FnMut([f32; 3], [f32; 3], [[f32; 3]; 4]),
) {
    let x0 = rx + box_shape.min[0];
    let y0 = ry + box_shape.min[1];
    let z0 = rz + box_shape.min[2];
    let x1 = rx + box_shape.max[0];
    let y1 = ry + box_shape.max[1];
    let z1 = rz + box_shape.max[2];
    if (x1 - x0) <= 1e-4 || (y1 - y0) <= 1e-4 || (z1 - z0) <= 1e-4 {
        return;
    }
    let min = [x0, y0, z0];
    let max = [x1, y1, z1];
    if !(box_shape.max[1] >= 1.0 - 1e-4 && adj_solid[0]) {
        emit(
            min,
            max,
            [[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]],
        );
    }
    if !(box_shape.min[1] <= 1e-4 && adj_solid[1]) {
        emit(
            min,
            max,
            [[x0, y0, z1], [x0, y0, z0], [x1, y0, z0], [x1, y0, z1]],
        );
    }
    if !(box_shape.min[0] <= 1e-4 && adj_solid[2]) {
        emit(
            min,
            max,
            [[x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0]],
        );
    }
    if !(box_shape.max[0] >= 1.0 - 1e-4 && adj_solid[3]) {
        emit(
            min,
            max,
            [[x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1]],
        );
    }
    if !(box_shape.min[2] <= 1e-4 && adj_solid[4]) {
        emit(
            min,
            max,
            [[x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0]],
        );
    }
    if !(box_shape.max[2] >= 1.0 - 1e-4 && adj_solid[5]) {
        emit(
            min,
            max,
            [[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]],
        );
    }
}

/// Shared greedy 2D face merger for a padded `(inner_w + 2) × (inner_h + 2) × (inner_w + 2)`
/// occupancy volume starting at `lo = inner_lo - IVec3::ONE`. Emits quads relative to `origin_offset`.
#[allow(clippy::too_many_arguments)]
fn extract_greedy_quads_from_volume(
    scratch: &mut OccluderScratch,
    caster_lut: &CasterLookup,
    lo: IVec3,
    inner_w: usize,
    inner_h: usize,
    origin_offset: Vec3,
    mut emit: impl FnMut([f32; 3], [f32; 3], [[f32; 3]; 4]),
) {
    if inner_w == 0 || inner_h == 0 {
        return;
    }
    let width = inner_w + 2;
    let height = inner_h + 2;
    let stride_z = width;
    let stride_y = width * width;
    let expected_vol = height * stride_y;
    if scratch.solid.len() < expected_vol
        || scratch.occupied_rows.len() < height * width
        || scratch.occupied_y.len() < height
    {
        return;
    }

    let rx0 = origin_offset.x;
    let ry0 = origin_offset.y;
    let rz0 = origin_offset.z;

    let solid = &scratch.solid;
    let occupied_rows = &scratch.occupied_rows;
    let occupied_y = &scratch.occupied_y;
    let mask_a = &mut scratch.mask_a;
    let mask_b = &mut scratch.mask_b;

    // Pass 1: +Y and -Y horizontal faces greedy-merged in XZ per Y slice.
    let xz_len = inner_w * inner_w;
    mask_a.resize(xz_len, false);
    mask_b.resize(xz_len, false);
    mask_a.fill(false);
    mask_b.fill(false);
    for uy in 0..inner_h {
        let gy = uy + 1;
        if !occupied_y[gy] {
            continue;
        }
        let mut any_py = false;
        let mut any_ny = false;
        for uz in 0..inner_w {
            let gz = uz + 1;
            if !occupied_rows[gy * width + gz] {
                continue;
            }
            let row_base = (gy * width + gz) * width;
            let mask_row = uz * inner_w;
            for ux in 0..inner_w {
                let gx = ux + 1;
                let i = row_base + gx;
                if !solid[i] {
                    continue;
                }
                let above_solid = solid[i + stride_y];
                let below_solid = solid[i - stride_y];
                if !above_solid {
                    // Keep the 1-block floor collar (including diagonal corners) at every wall base
                    // to eliminate PCF bright-seam light leaks along wall-floor intersections.
                    let flat_interior = below_solid
                        && solid[i - 1]
                        && solid[i + 1]
                        && solid[i - stride_z]
                        && solid[i + stride_z]
                        && !has_adj_wall_above_idx(solid, i + stride_y, stride_z);
                    if !flat_interior {
                        mask_a[mask_row + ux] = true;
                        any_py = true;
                    }
                }
                if !below_solid {
                    mask_b[mask_row + ux] = true;
                    any_ny = true;
                }
            }
        }
        let ry = ry0 + uy as f32;
        if any_py {
            let yp = ry + 1.0;
            greedy_merge_2d(mask_a, inner_w, inner_w, |u0, v0, u1, v1| {
                let x0 = rx0 + u0 as f32;
                let x1 = rx0 + u1 as f32;
                let z0 = rz0 + v0 as f32;
                let z1 = rz0 + v1 as f32;
                emit(
                    [x0, yp, z0],
                    [x1, yp, z1],
                    [[x0, yp, z0], [x0, yp, z1], [x1, yp, z1], [x1, yp, z0]],
                );
            });
        }
        if any_ny {
            greedy_merge_2d(mask_b, inner_w, inner_w, |u0, v0, u1, v1| {
                let x0 = rx0 + u0 as f32;
                let x1 = rx0 + u1 as f32;
                let z0 = rz0 + v0 as f32;
                let z1 = rz0 + v1 as f32;
                emit(
                    [x0, ry, z0],
                    [x1, ry, z1],
                    [[x0, ry, z1], [x0, ry, z0], [x1, ry, z0], [x1, ry, z1]],
                );
            });
        }
    }

    // Pass 2: -Z and +Z vertical faces greedy-merged in XY per Z slice.
    let xy_len = inner_w * inner_h;
    mask_a.resize(xy_len, false);
    mask_b.resize(xy_len, false);
    mask_a.fill(false);
    mask_b.fill(false);
    for uz in 0..inner_w {
        let gz = uz + 1;
        let mut any_nz = false;
        let mut any_pz = false;
        for uy in 0..inner_h {
            let gy = uy + 1;
            if !occupied_rows[gy * width + gz] {
                continue;
            }
            let row_base = (gy * width + gz) * width;
            let mask_row = uy * inner_w;
            for ux in 0..inner_w {
                let gx = ux + 1;
                let i = row_base + gx;
                if !solid[i] {
                    continue;
                }
                if !solid[i - stride_z] {
                    mask_a[mask_row + ux] = true;
                    any_nz = true;
                }
                if !solid[i + stride_z] {
                    mask_b[mask_row + ux] = true;
                    any_pz = true;
                }
            }
        }
        let rz = rz0 + uz as f32;
        if any_nz {
            greedy_merge_2d(mask_a, inner_w, inner_h, |u0, v0, u1, v1| {
                let x0 = rx0 + u0 as f32;
                let x1 = rx0 + u1 as f32;
                let y0 = ry0 + v0 as f32;
                let y1 = ry0 + v1 as f32;
                emit(
                    [x0, y0, rz],
                    [x1, y1, rz],
                    [[x1, y0, rz], [x0, y0, rz], [x0, y1, rz], [x1, y1, rz]],
                );
            });
        }
        if any_pz {
            let zp = rz + 1.0;
            greedy_merge_2d(mask_b, inner_w, inner_h, |u0, v0, u1, v1| {
                let x0 = rx0 + u0 as f32;
                let x1 = rx0 + u1 as f32;
                let y0 = ry0 + v0 as f32;
                let y1 = ry0 + v1 as f32;
                emit(
                    [x0, y0, zp],
                    [x1, y1, zp],
                    [[x0, y0, zp], [x1, y0, zp], [x1, y1, zp], [x0, y1, zp]],
                );
            });
        }
    }

    // Pass 3: -X and +X vertical faces greedy-merged in ZY per X slice.
    mask_a.fill(false);
    mask_b.fill(false);
    for ux in 0..inner_w {
        let gx = ux + 1;
        let mut any_nx = false;
        let mut any_px = false;
        for uy in 0..inner_h {
            let gy = uy + 1;
            if !occupied_y[gy] {
                continue;
            }
            let layer_base = gy * stride_y;
            let mask_row = uy * inner_w;
            for uz in 0..inner_w {
                let gz = uz + 1;
                if !occupied_rows[gy * width + gz] {
                    continue;
                }
                let i = layer_base + gz * width + gx;
                if !solid[i] {
                    continue;
                }
                if !solid[i - 1] {
                    mask_a[mask_row + uz] = true;
                    any_nx = true;
                }
                if !solid[i + 1] {
                    mask_b[mask_row + uz] = true;
                    any_px = true;
                }
            }
        }
        let rx = rx0 + ux as f32;
        if any_nx {
            greedy_merge_2d(mask_a, inner_w, inner_h, |u0, v0, u1, v1| {
                let z0 = rz0 + u0 as f32;
                let z1 = rz0 + u1 as f32;
                let y0 = ry0 + v0 as f32;
                let y1 = ry0 + v1 as f32;
                emit(
                    [rx, y0, z0],
                    [rx, y1, z1],
                    [[rx, y0, z0], [rx, y0, z1], [rx, y1, z1], [rx, y1, z0]],
                );
            });
        }
        if any_px {
            let xp = rx + 1.0;
            greedy_merge_2d(mask_b, inner_w, inner_h, |u0, v0, u1, v1| {
                let z0 = rz0 + u0 as f32;
                let z1 = rz0 + u1 as f32;
                let y0 = ry0 + v0 as f32;
                let y1 = ry0 + v1 as f32;
                emit(
                    [xp, y0, z0],
                    [xp, y1, z1],
                    [[xp, y0, z1], [xp, y0, z0], [xp, y1, z0], [xp, y1, z1]],
                );
            });
        }
    }

    // Pass 4: Non-solid partial occluders (slabs, stairs, walls/fences) via exact occlusion_shape AABBs.
    for &(pos, id) in &scratch.partials {
        let gx = pos.x - lo.x;
        let gy = pos.y - lo.y;
        let gz = pos.z - lo.z;
        if gx <= 0
            || gx + 1 >= width as i32
            || gy <= 0
            || gy + 1 >= height as i32
            || gz <= 0
            || gz + 1 >= width as i32
        {
            continue;
        }
        let i = (gy as usize * width + gz as usize) * width + gx as usize;
        let adj_solid = [
            solid[i + stride_y],
            solid[i - stride_y],
            solid[i - 1],
            solid[i + 1],
            solid[i - stride_z],
            solid[i + stride_z],
        ];
        let rx = (gx - 1) as f32 + rx0;
        let ry = (gy - 1) as f32 + ry0;
        let rz = (gz - 1) as f32 + rz0;
        for &box_shape in caster_lut.partial_boxes(id) {
            emit_partial_box_quads(rx, ry, rz, box_shape, adj_solid, &mut emit);
        }
    }
}

/// Builds greedy shadow occluder quads for a single chunk column `col_pos` over `y_lo..=y_hi`
/// using a 1-block halo from neighboring columns so seams across chunk edges stay exact.
/// Returned quad coordinates are column-local relative to `(col_pos.x * 16, y_lo, col_pos.y * 16)`.
fn build_occluder_column(
    col_pos: IVec2,
    y_lo: i32,
    y_hi: i32,
    columns: &ColumnStore,
    caster_lut: &CasterLookup,
    scratch: &mut OccluderScratch,
) -> Vec<[[f32; 3]; 4]> {
    if y_hi < y_lo || columns.get(ColumnPos::new(col_pos.x, col_pos.y)).is_none() {
        return Vec::new();
    }
    let inner_lo = IVec3::new(col_pos.x * 16, y_lo, col_pos.y * 16);
    let inner_hi = IVec3::new(col_pos.x * 16 + 15, y_hi, col_pos.y * 16 + 15);
    let lo = inner_lo - IVec3::ONE;
    let hi = inner_hi + IVec3::ONE;
    let width = 18i32;
    let inner_h = (y_hi - y_lo + 1) as usize;
    let height = inner_h + 2;
    let index = |x, y, z| (((y - lo.y) * width + (z - lo.z)) * width + (x - lo.x)) as usize;
    let vol_len = height * (width as usize) * (width as usize);
    let row_len = height * (width as usize);

    scratch.solid.clear();
    scratch.solid.resize(vol_len, false);
    scratch.occupied_rows.clear();
    scratch.occupied_rows.resize(row_len, false);
    scratch.occupied_y.clear();
    scratch.occupied_y.resize(height, false);
    scratch.partials.clear();

    for sz in (col_pos.y - 1)..=(col_pos.y + 1) {
        for sx in (col_pos.x - 1)..=(col_pos.x + 1) {
            let Some(col) = columns.get(ColumnPos::new(sx, sz)) else {
                continue;
            };
            let x0 = lo.x.max(sx * 16);
            let x1 = hi.x.min(sx * 16 + 15);
            let z0 = lo.z.max(sz * 16);
            let z1 = hi.z.min(sz * 16 + 15);
            let count = (x1 - x0 + 1) as usize;
            let in_center_col = sx == col_pos.x && sz == col_pos.y;
            for sy in (lo.y >> 4)..=(hi.y >> 4) {
                let Some(section) = col.section(sy) else {
                    continue;
                };
                let y0 = lo.y.max(sy * 16);
                let y1 = hi.y.min(sy * 16 + 15);
                for y in y0..=y1 {
                    let y_in_inner = in_center_col && y >= inner_lo.y && y <= inner_hi.y;
                    for z in z0..=z1 {
                        let src = LocalPos::new(x0 as u8, y as u8, z as u8).index();
                        let dst = index(x0, y, z);
                        let mut occupied = false;
                        for (dx, (v, &id)) in scratch.solid[dst..dst + count]
                            .iter_mut()
                            .zip(&section.blocks[src..src + count])
                            .enumerate()
                        {
                            match caster_lut.get(id) {
                                CasterKind::Solid | CasterKind::Leaves => {
                                    *v = true;
                                    occupied = true;
                                }
                                CasterKind::Partial => {
                                    *v = false;
                                    if y_in_inner {
                                        let wx = x0 + dx as i32;
                                        scratch.partials.push((IVec3::new(wx, y, z), id));
                                    }
                                }
                                CasterKind::None => {
                                    *v = false;
                                }
                            }
                        }
                        if occupied {
                            if let Some(row) = scratch.occupied_rows.get_mut(dst / width as usize) {
                                *row = true;
                            }
                            if let Some(layer) = scratch.occupied_y.get_mut((y - lo.y) as usize) {
                                *layer = true;
                            }
                        }
                    }
                }
            }
        }
    }

    let mut quads = Vec::new();
    extract_greedy_quads_from_volume(
        scratch,
        caster_lut,
        lo,
        16,
        inner_h,
        Vec3::ZERO,
        |_min, _max, verts| quads.push(verts),
    );
    quads
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn build_occluder_vertices_from_volume(
    scratch: &mut OccluderScratch,
    caster_lut: &CasterLookup,
    cam_block: IVec3,
    sec_base: IVec3,
    r_xz: i32,
    r_y: i32,
    max_quads: usize,
    out_vertices: &mut Vec<[f32; 3]>,
) {
    out_vertices.clear();
    if r_xz < 0 || r_y < 0 || max_quads == 0 {
        return;
    }
    let pad = IVec3::new(r_xz + 1, r_y + 1, r_xz + 1);
    let lo = cam_block - pad;
    let inner_lo = cam_block - IVec3::new(r_xz, r_y, r_xz);
    let inner_w = (2 * r_xz + 1) as usize;
    let inner_h = (2 * r_y + 1) as usize;
    let origin_offset = Vec3::new(
        (inner_lo.x - sec_base.x) as f32,
        (inner_lo.y - sec_base.y) as f32,
        (inner_lo.z - sec_base.z) as f32,
    );
    let cam_rel = Vec3::new(
        (cam_block.x - sec_base.x) as f32 + 0.5,
        (cam_block.y - sec_base.y) as f32 + 0.5,
        (cam_block.z - sec_base.z) as f32 + 0.5,
    );

    let mut quads = std::mem::take(&mut scratch.quads);
    quads.clear();
    extract_greedy_quads_from_volume(
        scratch,
        caster_lut,
        lo,
        inner_w,
        inner_h,
        origin_offset,
        |min, max, verts| {
            quads.push(PrioritizedQuad {
                dist_sq: quad_dist_sq_to_point(min, max, cam_rel),
                verts,
            });
        },
    );

    // Pass 5: Camera-centered radial priority ensures nearby walls/plinths/slabs never truncate.
    if quads.len() > max_quads {
        quads.select_nth_unstable_by(max_quads, |a, b| a.dist_sq.total_cmp(&b.dist_sq));
        quads.truncate(max_quads);
    }
    out_vertices.reserve(quads.len() * 6);
    for q in quads.iter() {
        let [a, b, c, d] = q.verts;
        out_vertices.extend_from_slice(&[a, b, c, a, c, d]);
    }
    scratch.quads = quads;
}

fn caster_radii(aerial: bool) -> (i32, i32, i32) {
    if aerial { (56, 44, 6) } else { (64, 34, 12) }
}

fn flight_ground_y(previous: Option<f32>, target: f32, dt: f32) -> f32 {
    let Some(y) = previous else { return target };
    // Telemetry can move from a treetop to the valley floor in one packet.
    // Filter in absolute Y so a camera section change never moves the grid.
    let step = dt.clamp(0., 0.1);
    let delta = (target - y) * (1. - (-6. * step).exp());
    y + delta.clamp(-12. * step, 12. * step)
}

// Bias the local cascade toward the visible terrain. A shallow view must
// still cover the ground below, and a camera turn must not teleport the cache.
fn flight_lookahead(previous: Option<Vec3>, dir: Vec3, alt: f32, dt: f32) -> Vec3 {
    let target =
        (Vec3::new(dir.x, 0., dir.z) * (alt.max(0.) / (-dir.y).max(0.6))).clamp_length_max(18.);
    let Some(prev) = previous else { return target };
    let dt = dt.clamp(0., 0.1);
    prev + ((target - prev) * (1. - (-8. * dt).exp())).clamp_length_max(36. * dt)
}

// Keep the shadowed volume on the ground while the camera is high above it.
// The vertex buffer remains relative to the same section as the camera.
fn shadow_focus(
    origin: &CameraOrigin,
    map: &ArtilleryMapState,
    uav: &UavControlState,
    world: &Sector0ClientWorldState,
) -> Vec3 {
    let base = glam::DVec3::from_array(origin.section.as_dvec3().to_array()) * 16.0;
    let offset = Vec3::from_array(origin.offset.to_array());
    let focus = if map.open {
        (glam::DVec3::new(map.center_x, map.ground_y, map.center_z) - base).as_vec3()
    } else if uav.tablet_open {
        (glam::DVec3::new(
            uav.tablet_center_x,
            uav.tablet_ground_y,
            uav.tablet_center_z,
        ) - base)
            .as_vec3()
    } else if let Some(id) = uav.live_feed_uav_id
        && let Some(tel) = active_uav_telemetry(world, uav).filter(|t| t.uav_id == id)
    {
        offset - Vec3::Y * tel.agl_altitude_m.max(0.0)
    } else {
        offset
    };
    if focus.is_finite() { focus } else { offset }
}

#[allow(clippy::too_many_arguments)]
fn rebuild_local_block_occluders(
    cfg: Res<Sector0RenderConfig>,
    distance: Option<Res<RequestedViewDistance>>,
    time: Res<Time>,
    origin: Option<Res<CameraOrigin>>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    map: Res<ArtilleryMapState>,
    uav: Res<UavControlState>,
    world: Res<Sector0ClientWorldState>,
    mut occluders: ResMut<LocalShadowOccluders>,
    mut trace_tick: Local<u32>,
) {
    let cascades = u32::from(cfg.resolve().sun_cascades);
    *trace_tick = trace_tick.wrapping_add(1);
    if shadow_trace_enabled() && *trace_tick % 120 == 1 && occluders.generation == 0 {
        tracing::warn!(
            cascades,
            origin = origin.is_some(),
            columns = columns.is_some(),
            blocks = blocks.is_some(),
            "shadow cache bootstrap"
        );
    }
    if cascades == 0 {
        return;
    }
    let (Some(origin), Some(columns), Some(blocks)) = (origin, columns, blocks) else {
        return;
    };
    let mut focus = shadow_focus(&origin, &map, &uav, &world);
    let aerial = map.open || uav.tablet_open || uav.live_feed_uav_id.is_some();
    if aerial != occluders.aerial {
        occluders.aerial = aerial;
        occluders.dirty = true;
    }
    if let Some(id) = uav
        .live_feed_uav_id
        .filter(|_| !map.open && !uav.tablet_open)
    {
        let base_y = (origin.section.y * 16) as f32;
        let prev = occluders
            .flight_ground
            .filter(|(last, _)| *last == id)
            .map(|(_, y)| y);
        let y = flight_ground_y(prev, base_y + focus.y, time.delta_secs());
        occluders.flight_ground = Some((id, y));
        focus.y = y - base_y;
        if let Some(record) = crate::tactical::uav::active_uav_record(&world, &uav) {
            let (_, rot) = crate::tactical::uav::feed_pose(record, &uav);
            let forward = Vec3::from_array((rot * bevy::math::Vec3::NEG_Z).to_array());
            occluders.flight_offset = flight_lookahead(
                prev.map(|_| occluders.flight_offset),
                forward,
                origin.offset.y - focus.y,
                time.delta_secs(),
            );
            focus += occluders.flight_offset;
        }
    } else {
        occluders.flight_ground = None;
        occluders.flight_offset = Vec3::ZERO;
    }
    let occluders = &mut *occluders;
    occluders.caster_lut.ensure(&blocks);
    occluders.focus_relative = focus;
    let (r_xz, r_y, step_y) = caster_radii(aerial);
    let cam_block = origin.section * 16 + IVec3::from_array(focus.floor().as_ivec3().to_array());
    let radii = cascade_radii(distance.as_deref().map_or(16, |d| d.0), cascades);
    occluders.radii = radii;
    let outer = if cascades == 1 { radii[0] } else { radii[1] };
    occluders.skyline.update(
        cam_block,
        outer,
        origin.section,
        &columns,
        &blocks,
        &occluders.caster_lut,
        SkylineSpec {
            max_quads: MAX_SKYLINE_QUADS,
            columns_per_frame: SKYLINE_COLUMNS_PER_FRAME,
            min_coverage: 32.0,
            build_column: skyline_column,
        },
    );
    if cascades >= 3 && radii[2] > 0.0 {
        occluders.macro_skyline.update(
            cam_block,
            radii[2],
            origin.section,
            &columns,
            &blocks,
            &occluders.caster_lut,
            SkylineSpec {
                max_quads: MAX_MACRO_QUADS,
                columns_per_frame: MACRO_COLUMNS_PER_FRAME,
                min_coverage: 0.0,
                build_column: macro_skyline_column,
            },
        );
    }
    let center_col = IVec2::new(cam_block.x >> 4, cam_block.z >> 4);
    let chunks = (r_xz + 15) / 16;
    let (region_changed, y_lo, y_hi) =
        occluders
            .column_cache
            .recenter(center_col, chunks, cam_block.y, r_y, step_y);
    let now_s = time.elapsed_secs_f64();
    if !occluders.should_rebuild(region_changed, now_s) {
        occluders.rebase(origin.section);
        return;
    }

    // Rebuild only newly entered or dirty chunk columns within per-frame budgets and reuse clean
    // cached columns so rapid crater edits never rescan ~1.22M voxels synchronously on main thread.
    let reblocked_ready = (occluders.reblocked_dirty
        || !occluders.column_cache.dirty_reblocked.is_empty())
        && occluders.reblocked_cooldown_elapsed(now_s);
    let caster_lut = &occluders.caster_lut;
    let scratch = &mut occluders.scratch;
    let (rebuilt, ran_reblocked) = occluders.column_cache.update_columns(
        y_lo,
        y_hi,
        LOCAL_COLUMNS_PER_FRAME,
        LOCAL_REBLOCKED_COLUMNS_PER_FRAME,
        reblocked_ready,
        |col_pos| columns.get(ColumnPos::new(col_pos.x, col_pos.y)).is_some(),
        |col_pos, yl, yh| build_occluder_column(col_pos, yl, yh, &columns, caster_lut, scratch),
    );
    if ran_reblocked || occluders.last_rebuild_s.is_none() {
        occluders.last_rebuild_s = Some(now_s);
    }

    let needs_reassemble = rebuilt > 0 || region_changed || occluders.last_section.is_none();
    if needs_reassemble {
        let sec_base = origin.section * 16;
        let out_vertices = Arc::make_mut(&mut occluders.vertices);
        occluders
            .column_cache
            .write_vertices(sec_base, MAX_OCCLUDER_QUADS, out_vertices);
        occluders.last_center = Some(cam_block);
        occluders.last_section = Some(origin.section);
        occluders.generation = occluders.generation.wrapping_add(1);
    } else {
        occluders.rebase(origin.section);
    }
    occluders.dirty = occluders.column_cache.has_immediate_work();
    occluders.reblocked_dirty = !occluders.column_cache.dirty_reblocked.is_empty();
}

fn day_clock_ticks_24k(clock: ClockTime, overstep: f32) -> Option<f32> {
    let partial = if clock.paused {
        clock.partial_tick
    } else {
        clock.partial_tick + (overstep - 1.0) * clock.rate
    };
    if !partial.is_finite() {
        return None;
    }
    let wrapped = (clock.total_ticks.rem_euclid(24_000) as f64 + f64::from(partial))
        .rem_euclid(24_000.0);
    Some(wrapped as f32)
}

/// The two endpoints of minecraft:day's sun track share the noon tick.
/// Interpolating them as wrapped angles collapses the entire orbit to 0/TAU.
/// Evaluate the original unwrapped day curve, including sub-tick movement.
pub(crate) fn day_clock_angle(clock: ClockTime, overstep: f32) -> Option<f32> {
    let ticks_24k = day_clock_ticks_24k(clock, overstep)?;
    let phase = (f64::from(ticks_24k) - 6_000.0).rem_euclid(24_000.0) / 24_000.0;
    let curve = Easing::CubicBezier([0.362, 0.241, 0.638, 0.759]);
    Some(curve.ease(phase as f32) * std::f32::consts::TAU)
}

fn sample_cyclic_track<const N: usize>(ticks: f32, keys: &[(f32, [f32; N])]) -> [f32; N] {
    const PERIOD: f32 = 24_000.0;
    let at = ticks.rem_euclid(PERIOD);
    let last = keys.len() - 1;
    let (start_t, from, end_t, to) = if at < keys[0].0 {
        (keys[last].0 - PERIOD, keys[last].1, keys[0].0, keys[0].1)
    } else if at >= keys[last].0 {
        (keys[last].0, keys[last].1, keys[0].0 + PERIOD, keys[0].1)
    } else {
        let mut found = (keys[last].0, keys[last].1, keys[0].0 + PERIOD, keys[0].1);
        for pair in keys.windows(2) {
            if at < pair[1].0 {
                found = (pair[0].0, pair[0].1, pair[1].0, pair[1].1);
                break;
            }
        }
        found
    };
    let span = (end_t - start_t).max(1.0);
    let f = ((at - start_t) / span).clamp(0.0, 1.0);
    let mut out = [0.0; N];
    for i in 0..N {
        out[i] = from[i] + (to[i] - from[i]) * f;
    }
    out
}

fn unpack_argb(hex: u32) -> [f32; 4] {
    [
        ((hex >> 16) & 0xff) as f32 / 255.0,
        ((hex >> 8) & 0xff) as f32 / 255.0,
        (hex & 0xff) as f32 / 255.0,
        ((hex >> 24) & 0xff) as f32 / 255.0,
    ]
}

fn eval_vanilla_overworld_day_sky(
    uniform: &mut mcrs_minecraft_render::SkyUniform,
    ticks_24k: f32,
    total_ticks: i64,
    orbit: f32,
    rain_level: f32,
    thunder_level: f32,
    render_distance: u8,
    view_east: f32,
) {
    // Exact vanilla 26.4 `minecraft:overworld` + `minecraft:day` periodic (24_000-tick) tracks.
    // mcrs drops `Track.period` on network registries, clamping ticks >= 24_000 (Day 2+) to the
    // final midnight/dawn keyframes (#000000 sky, #191926 clouds, stuck orange sunrise horizon).
    const SKY_BASE: [f32; 3] = [0x78 as f32 / 255.0, 0xa7 as f32 / 255.0, 1.0];
    const FOG_BASE: [f32; 3] = [0xc0 as f32 / 255.0, 0xd8 as f32 / 255.0, 1.0];
    const CLOUD_NIGHT: [f32; 3] = [0x19 as f32 / 255.0, 0x19 as f32 / 255.0, 0x26 as f32 / 255.0];
    const FOG_NIGHT: [f32; 3] = [0x0f as f32 / 255.0, 0x0f as f32 / 255.0, 0x16 as f32 / 255.0];
    const SKY_LIGHT_NIGHT: [f32; 3] = [0x7a as f32 / 255.0, 0x7a as f32 / 255.0, 1.0];

    const SKY_MUL: [(f32, [f32; 1]); 4] = [
        (133.0, [1.0]),
        (11_867.0, [1.0]),
        (13_670.0, [0.0]),
        (22_330.0, [0.0]),
    ];
    const FOG_MUL: [(f32, [f32; 3]); 4] = [
        (133.0, [1.0, 1.0, 1.0]),
        (11_867.0, [1.0, 1.0, 1.0]),
        (13_670.0, FOG_NIGHT),
        (22_330.0, FOG_NIGHT),
    ];
    const CLOUD_MUL: [(f32, [f32; 3]); 4] = [
        (133.0, [1.0, 1.0, 1.0]),
        (11_867.0, [1.0, 1.0, 1.0]),
        (13_670.0, CLOUD_NIGHT),
        (22_330.0, CLOUD_NIGHT),
    ];
    const SKY_LIGHT_COL: [(f32, [f32; 3]); 4] = [
        (730.0, [1.0, 1.0, 1.0]),
        (11_270.0, [1.0, 1.0, 1.0]),
        (13_140.0, SKY_LIGHT_NIGHT),
        (22_860.0, SKY_LIGHT_NIGHT),
    ];
    const SKY_LIGHT_FAC: [(f32, [f32; 1]); 4] = [
        (730.0, [1.0]),
        (11_270.0, [1.0]),
        (13_140.0, [0.24]),
        (22_860.0, [0.24]),
    ];
    const STAR_BRIGHTNESS: [(f32, [f32; 1]); 12] = [
        (92.0, [0.037]),
        (627.0, [0.0]),
        (11_373.0, [0.0]),
        (11_732.0, [0.016]),
        (11_959.0, [0.044]),
        (12_399.0, [0.143]),
        (12_729.0, [0.258]),
        (13_228.0, [0.5]),
        (22_772.0, [0.5]),
        (23_032.0, [0.364]),
        (23_356.0, [0.225]),
        (23_758.0, [0.101]),
    ];
    const SUNRISE_HEX: [(f32, u32); 32] = [
        (71.0, 0x5fefa333),
        (310.0, 0x29f5ba33),
        (565.0, 0x06fbd433),
        (730.0, 0x00ffe533),
        (11_270.0, 0x00ffe533),
        (11_397.0, 0x04fcd833),
        (11_522.0, 0x0ff9cb33),
        (11_690.0, 0x29f5ba33),
        (11_929.0, 0x5fefa333),
        (12_243.0, 0xb1e78733),
        (12_358.0, 0xcce47e33),
        (12_512.0, 0xe9e07233),
        (12_613.0, 0xf6dd6b33),
        (12_732.0, 0xfeda6333),
        (12_841.0, 0xfed75c33),
        (13_035.0, 0xecd25133),
        (13_252.0, 0xc1cc4733),
        (13_775.0, 0x36be3733),
        (13_888.0, 0x1fbb3533),
        (14_039.0, 0x09b73333),
        (14_192.0, 0x00b33333),
        (21_807.0, 0x00b23333),
        (21_961.0, 0x09b73333),
        (22_112.0, 0x1fbb3533),
        (22_225.0, 0x36be3733),
        (22_748.0, 0xc1cc4733),
        (22_965.0, 0xecd25133),
        (23_159.0, 0xfed75c33),
        (23_272.0, 0xfeda6333),
        (23_488.0, 0xe9e07233),
        (23_642.0, 0xcce47e33),
        (23_757.0, 0xb1e78733),
    ];

    let sunrise_keys: [(f32, [f32; 4]); 32] =
        std::array::from_fn(|i| (SUNRISE_HEX[i].0, unpack_argb(SUNRISE_HEX[i].1)));

    let sky_m = sample_cyclic_track(ticks_24k, &SKY_MUL)[0];
    let sky_rgb = [SKY_BASE[0] * sky_m, SKY_BASE[1] * sky_m, SKY_BASE[2] * sky_m];
    let fog_m = sample_cyclic_track(ticks_24k, &FOG_MUL);
    let mut fog_rgb = [
        FOG_BASE[0] * fog_m[0],
        FOG_BASE[1] * fog_m[1],
        FOG_BASE[2] * fog_m[2],
    ];
    let cloud_m = sample_cyclic_track(ticks_24k, &CLOUD_MUL);
    let sky_light_rgb = sample_cyclic_track(ticks_24k, &SKY_LIGHT_COL);
    let sky_light_fac = sample_cyclic_track(ticks_24k, &SKY_LIGHT_FAC)[0];
    let sunrise = sample_cyclic_track(ticks_24k, &sunrise_keys);
    let star = sample_cyclic_track(ticks_24k, &STAR_BRIGHTNESS)[0];

    // Match `mcrs_minecraft_fog::FogParameters::from_inputs` fog tinting.
    let rain = rain_level.clamp(0.0, 1.0);
    let thunder = (thunder_level * rain).clamp(0.0, 1.0);
    if render_distance >= 4 && sunrise[3] > 0.0 {
        let sun_east = if orbit.sin() > 0.0 { -1.0 } else { 1.0 };
        let toward = (sun_east * view_east).max(0.0);
        if toward > 0.0 {
            let w = (toward * sunrise[3]).clamp(0.0, 1.0);
            for i in 0..3 {
                fog_rgb[i] += w * (sunrise[i] - fog_rgb[i]);
            }
        }
    }
    let mut fog_sky = sky_rgb;
    if rain > 0.0 {
        let rain_dark = [1.0 - 0.5 * rain, 1.0 - 0.5 * rain, 1.0 - 0.4 * rain];
        for i in 0..3 {
            fog_sky[i] = (fog_sky[i] * rain_dark[i]).clamp(0.0, 1.0);
        }
    }
    if thunder > 0.0 {
        let t_dark = 1.0 - 0.5 * thunder;
        for c in &mut fog_sky {
            *c = (*c * t_dark).clamp(0.0, 1.0);
        }
    }
    let sky_end_chunks = if uniform.fog[3].is_finite() && uniform.fog[3] > 1.0 {
        (uniform.fog[3] / 16.0).min(f32::from(render_distance.max(2)))
    } else {
        f32::from(render_distance.max(2))
    };
    let progress = (sky_end_chunks / 32.0).clamp(0.0, 1.0);
    let sky_share = 1.0 - f64::from(0.25 + progress * 0.75).powf(0.25) as f32;
    for i in 0..3 {
        fog_rgb[i] += sky_share * (fog_sky[i] - fog_rgb[i]);
    }

    uniform.disc = [sky_rgb[0], sky_rgb[1], sky_rgb[2], 0.0];
    uniform.sunrise = [
        Srgba::gamma_function(sunrise[0]),
        Srgba::gamma_function(sunrise[1]),
        Srgba::gamma_function(sunrise[2]),
        sunrise[3],
    ];
    uniform.angles = [
        orbit,
        orbit + std::f32::consts::PI,
        orbit,
        Srgba::gamma_function(star),
    ];
    uniform.moon[0] = 1.0 + (total_ticks.rem_euclid(192_000) / 24_000) as f32;
    uniform.fog = [fog_rgb[0], fog_rgb[1], fog_rgb[2], uniform.fog[3]];
    uniform.cloud_color = [
        Srgba::gamma_function(cloud_m[0]),
        Srgba::gamma_function(cloud_m[1]),
        Srgba::gamma_function(cloud_m[2]),
        0.8,
    ];
    uniform.sky_light = [
        sky_light_rgb[0],
        sky_light_rgb[1],
        sky_light_rgb[2],
        sky_light_fac,
    ];
}

fn correct_wrapped_angles(angles: &mut [f32; 4], orbit: f32) -> bool {
    let [sun, moon, stars, _] = angles;
    // Keep working native tracks and custom sky data.
    if sun.abs() < 0.000003 || (sun.abs() - std::f32::consts::TAU).abs() < 0.000003 {
        *sun = orbit;
        *moon = orbit + std::f32::consts::PI;
        *stars = orbit;
        return true;
    }
    false
}

fn find_day_clock(clocks: &WorldClocks, markers: Option<&ClockTimeMarkers>) -> Option<ClockTime> {
    if let Some(markers) = markers {
        for (id, clock) in clocks.iter() {
            if let Some((_, noon)) = markers
                .of_clock(id)
                .find(|(name, _)| name.as_str() == "minecraft:noon")
            {
                return (noon.ticks == 6000 && noon.period_ticks == Some(24_000)).then_some(*clock);
            }
        }
    }
    // Network timelines may omit command markers. The stock registry assigns
    // minecraft:overworld clock ID 0. Non-celestial skies are skipped by callers.
    clocks.iter().next().map(|(_, clock)| *clock)
}

/// Runs in `Last` (strictly after mcrs's `PostUpdate` `evaluate_sky`) so `ClearColor` (the
/// horizon strip below the sky disc) and `WorldFog` (distant terrain fog) also match the
/// wrapped 24,000-tick overworld cycle when mcrs drops timeline periodicity on Day 2+.
#[allow(clippy::too_many_arguments)]
fn sync_wrapped_day_fog_and_clear_color(
    sky_env: Option<Res<SkyEnvironment>>,
    clocks: Option<Res<WorldClocks>>,
    markers: Option<Res<ClockTimeMarkers>>,
    advance: Option<Res<AdvanceTime>>,
    fixed: Option<Res<Time<Fixed>>>,
    weather: Option<Res<WeatherLevel>>,
    render_distance: Option<Res<RenderDistance>>,
    requested_vd: Option<Res<RequestedViewDistance>>,
    camera: Query<&GlobalTransform, With<PlayerCamera>>,
    mut clear: ResMut<ClearColor>,
    world_fog: Option<ResMut<WorldFog>>,
) {
    let (Some(sky_env), Some(clocks)) = (sky_env, clocks) else {
        return;
    };
    if !sky_env.key().effects.contains(SkyEffects::CELESTIAL) {
        return;
    }
    let Some(clock) = find_day_clock(&clocks, markers.as_deref()) else {
        return;
    };
    if clock.total_ticks >= 0 && clock.total_ticks < 24_000 {
        return;
    }
    let fraction = if advance.is_some_and(|a| !a.0) {
        1.0
    } else {
        fixed.map_or(1.0, |t| t.overstep_fraction())
    };
    let (Some(ticks_24k), Some(orbit)) = (
        day_clock_ticks_24k(clock, fraction),
        day_clock_angle(clock, fraction),
    ) else {
        return;
    };
    let (rain, thunder) = weather.map_or((0.0, 0.0), |w| (w.rain, w.thunder));
    let rd = render_distance
        .map(|r| r.0)
        .or_else(|| requested_vd.map(|r| r.0))
        .unwrap_or(16);
    let view_east = camera.iter().next().map_or(0.0, |tf| tf.forward().x);
    let mut dummy = mcrs_minecraft_render::SkyUniform::zeroed();
    dummy.fog[3] = 16.0 * f32::from(rd.max(2));
    eval_vanilla_overworld_day_sky(
        &mut dummy,
        ticks_24k,
        clock.total_ticks,
        orbit,
        rain,
        thunder,
        rd,
        view_east,
    );
    let fog_rgb = [dummy.fog[0], dummy.fog[1], dummy.fog[2]];
    clear.0 = Color::srgb(fog_rgb[0], fog_rgb[1], fog_rgb[2]);
    if let Some(mut wf) = world_fog {
        wf.color = fog_rgb;
    }
}

/// mcrs refreshes ExtractedSky every frame. Patch that single copy before its
/// GPU upload so the sky disc, post-processing, lighting and CSM agree.
pub(super) fn correct_sky_angles(extracted: Res<ExtractedShadowState>, sky: Option<ResMut<ExtractedSky>>) {
    let (Some(mut sky), Some(clock)) = (sky, extracted.day_clock) else {
        return;
    };
    if sky.effects.contains(SkyEffects::CELESTIAL)
        && let Some(ticks_24k) = day_clock_ticks_24k(clock, extracted.clock_fraction)
        && let Some(orbit) = day_clock_angle(clock, extracted.clock_fraction)
    {
        let unwrapped = correct_wrapped_angles(&mut sky.uniform.angles, orbit);
        // Whenever mcrs dropped timeline periodicity (all network joins, causing Day 2+
        // `total_ticks >= 24_000` to clamp to midnight #000000 sky and stuck sunrise fog),
        // recompute the periodic overworld day sky tracks from the wrapped 24_000-tick clock.
        if unwrapped || clock.total_ticks >= 24_000 || clock.total_ticks < 0 {
            eval_vanilla_overworld_day_sky(
                &mut sky.uniform,
                ticks_24k,
                clock.total_ticks,
                orbit,
                extracted.rain_level,
                extracted.thunder_level,
                extracted.render_distance,
                extracted.view_east,
            );
        }
    }
}

fn extract_day_clock(main: &MainWorld) -> Option<ClockTime> {
    let clocks = main.get_resource::<WorldClocks>()?;
    find_day_clock(clocks, main.get_resource::<ClockTimeMarkers>())
}

fn extract_shadow_state(main: Res<MainWorld>, mut extracted: ResMut<ExtractedShadowState>) {
    extracted.day_clock = extract_day_clock(&main);
    extracted.clock_fraction = if main.get_resource::<AdvanceTime>().is_some_and(|adv| !adv.0) {
        1.0
    } else {
        main.get_resource::<Time<Fixed>>()
            .map_or(1.0, |time| time.overstep_fraction())
    };
    if let Some(weather) = main.get_resource::<WeatherLevel>() {
        extracted.rain_level = weather.rain;
        extracted.thunder_level = weather.thunder;
    } else {
        extracted.rain_level = 0.0;
        extracted.thunder_level = 0.0;
    }
    extracted.render_distance = main
        .get_resource::<RequestedViewDistance>()
        .map_or(16, |vd| vd.0);
    extracted.view_east = main
        .try_query_filtered::<&GlobalTransform, With<PlayerCamera>>()
        .and_then(|mut q| q.iter(&main).next().map(|tf| tf.forward().x))
        .unwrap_or(0.0);
    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        extracted.config = *cfg;
    }
    if let Some(occ) = main.get_resource::<LocalShadowOccluders>() {
        extracted.focus_relative = occ.focus_relative;
        extracted.radii = occ.radii;
        if extracted.skyline_generation != occ.skyline.generation {
            extracted.skyline_generation = occ.skyline.generation;
            extracted.skyline_coverage = occ.skyline.coverage;
            extracted.skyline_update = Some(Arc::clone(&occ.skyline.vertices));
        }
        if extracted.macro_generation != occ.macro_skyline.generation {
            extracted.macro_generation = occ.macro_skyline.generation;
            extracted.macro_coverage = occ.macro_skyline.coverage;
            extracted.macro_update = Some(Arc::clone(&occ.macro_skyline.vertices));
        }
        if extracted.generation == occ.generation {
            return;
        }
        extracted.occluder_update = Some(Arc::clone(&occ.vertices));
        extracted.generation = occ.generation;
    }
}

fn create_shadow_atlas(device: &wgpu::Device) -> ShadowAtlasGpu {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_shadow_depth_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/shadow_depth.wgsl").into()),
    });

    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sector0_shadow_atlas"),
        size: wgpu::Extent3d {
            width: SHADOW_ATLAS_WIDTH,
            height: SHADOW_ATLAS_HEIGHT,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("sector0_shadow_atlas_view"),
        aspect: wgpu::TextureAspect::DepthOnly,
        ..Default::default()
    });
    let cmp_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("sector0_shadow_cmp_sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        compare: Some(wgpu::CompareFunction::LessEqual),
        ..Default::default()
    });

    let geo_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_shadow_geo_bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(
                        std::mem::size_of::<ShadowTileUniforms>() as u64,
                    ),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });
    let block_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_shadow_block_bgl"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: wgpu::BufferSize::new(
                    std::mem::size_of::<ShadowTileUniforms>() as u64
                ),
            },
            count: None,
        }],
    });

    let geo_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_shadow_geo_layout"),
        bind_group_layouts: &[Some(&geo_bgl)],
        immediate_size: 0,
    });
    let geo_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_shadow_geo_pipeline"),
        layout: Some(&geo_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_geo"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(geo_vertex_layout())],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState {
                constant: 0,
                slope_scale: 0.85,
                clamp: 0.0012,
            },
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: None,
        multiview_mask: None,
        cache: None,
    });

    let block_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_shadow_block_layout"),
        bind_group_layouts: &[Some(&block_bgl)],
        immediate_size: 0,
    });
    let block_vb_layout = wgpu::VertexBufferLayout {
        array_stride: 12,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        }],
    };
    let block_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_shadow_block_pipeline"),
        layout: Some(&block_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_block"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(block_vb_layout)],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState {
                constant: 0,
                slope_scale: 0.85,
                clamp: 0.0012,
            },
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: None,
        multiview_mask: None,
        cache: None,
    });

    let tile_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_shadow_tile_uniforms"),
        size: (TILE_UNIFORM_STRIDE * MAX_SHADOW_TILES) as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_shadow_atlas_uniforms"),
        size: std::mem::size_of::<ShadowAtlasUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let block_vb = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_shadow_block_vb"),
        size: ((MAX_OCCLUDER_QUADS + MAX_SKYLINE_QUADS + MAX_MACRO_QUADS) * 6 * 12) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let uniforms = ShadowAtlasUniforms {
        sun_vp: [Mat4::IDENTITY.to_cols_array_2d(); 3],
        sun_splits: [32.0, 128.0, 0.0, 0.0],
        spot_vp: [Mat4::IDENTITY.to_cols_array_2d(); 4],
        tile_uv_bounds: atlas_tile_uv_bounds(),
        sun_dir_enabled: [0.45, 0.82, 0.35, 0.0],
        focus_relative: [0.0; 4],
        far_params: [0.0; 4],
    };

    let block_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_shadow_block_bg"),
        layout: &block_bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &tile_uniform_buf,
                offset: 0,
                size: wgpu::BufferSize::new(std::mem::size_of::<ShadowTileUniforms>() as u64),
            }),
        }],
    });

    ShadowAtlasGpu {
        texture,
        view,
        cmp_sampler,
        uniform_buffer,
        uniforms,
        tile_uniform_buf,
        geo_pipeline,
        block_pipeline,
        geo_bgl,
        block_bg,
        geo_bg_cache: None,
        block_vb,
        block_vert_count: 0,
        skyline_vert_count: 0,
        macro_vert_count: 0,
    }
}

#[allow(clippy::too_many_arguments)]
fn raster_shadow_atlas(
    mut commands: Commands,
    mut extracted: ResMut<ExtractedShadowState>,
    frame_view: Option<Res<FrameView>>,
    sky: Option<Res<ExtractedSky>>,
    geo_reg: Option<Res<GpuGeoRegistry>>,
    foliage: Option<Res<super::foliage::FoliageGpu>>,
    light_cluster: Option<Res<GpuLightCluster>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    atlas_opt: Option<ResMut<ShadowAtlasGpu>>,
    mut trace_tick: Local<u32>,
    timings: Option<Res<super::gpu_timers::GpuSamples>>,
    mut timer: Local<super::gpu_timers::PassClock>,
    mut ctx: RenderContext,
) {
    let wgpu_dev = device.wgpu_device();
    if atlas_opt.is_none() {
        commands.insert_resource(create_shadow_atlas(wgpu_dev));
        return;
    }
    let (Some(mut atlas), Some(frame_view)) = (atlas_opt, frame_view) else {
        return;
    };

    let plan = extracted.config.resolve();
    let sun_cascades = u32::from(plan.sun_cascades);
    // Follow the interpolated sky direction continuously so shadows never freeze and jump by 0.2 deg.
    let sun_dir = compute_sky_light_dir(sky.as_deref());

    let finite_or = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
    let cam_off = if extracted.focus_relative.is_finite() {
        extracted.focus_relative
    } else {
        Vec3::ZERO
    };
    let section = frame_view.camera_section;
    let [r0, r1, r2] = extracted.radii;
    let near = finite_or(r0, 64.0).clamp(32.0, 128.0);
    let far = finite_or(r1, 192.0).clamp(near, 256.0);
    let macro_r = if sun_cascades >= 3 {
        finite_or(r2, far).clamp(far, 640.0)
    } else {
        0.0
    };
    let c0_vp = cascade_for_section(section, cam_off, sun_dir, near, SUN_CASCADE_RES);
    let c1_vp = cascade_for_section(section, cam_off, sun_dir, far, SUN_CASCADE_RES);
    let c2_vp = if sun_cascades >= 3 {
        cascade_for_section(section, cam_off, sun_dir, macro_r, SUN_CASCADE_RES)
    } else {
        Mat4::IDENTITY
    };

    let spots: &[ShadowSpotlightInput] = light_cluster
        .as_deref()
        .map_or(&[], |c| c.selected_spotlights.as_slice());
    let spot_count = spots.len().min(plan.max_spotlight_shadows as usize).min(4);

    let mut spot_vps = [Mat4::IDENTITY.to_cols_array_2d(); 4];
    for (slot, s) in spot_vps.iter_mut().zip(spots.iter().take(spot_count)) {
        *slot = build_spotlight_vp(s.pos_rel, s.dir, s.cos_outer, s.range).to_cols_array_2d();
    }

    let enabled = plan.use_hdr_pipeline && (sun_cascades > 0 || spot_count > 0);
    let skyline_cov = finite_or(extracted.skyline_coverage, 32.0).clamp(32.0, far);
    let far_params = if sun_cascades >= 3 {
        let macro_cov = finite_or(extracted.macro_coverage, 0.0).clamp(0.0, macro_r);
        [macro_r, macro_cov, 0.0, 0.0]
    } else {
        [0.0; 4]
    };
    atlas.uniforms = ShadowAtlasUniforms {
        sun_vp: [
            c0_vp.to_cols_array_2d(),
            c1_vp.to_cols_array_2d(),
            c2_vp.to_cols_array_2d(),
        ],
        sun_splits: [near, far, f32::from(plan.sun_cascades), spot_count as f32],
        spot_vp: spot_vps,
        tile_uv_bounds: atlas_tile_uv_bounds(),
        focus_relative: cam_off.extend(skyline_cov).to_array(),
        sun_dir_enabled: [
            sun_dir.x,
            sun_dir.y,
            sun_dir.z,
            if enabled { 1.0 } else { 0.0 },
        ],
        far_params,
    };
    queue.write_buffer(
        &atlas.uniform_buffer,
        0,
        bytemuck::bytes_of(&atlas.uniforms),
    );

    if shadow_trace_enabled() {
        *trace_tick = trace_tick.wrapping_add(1);
        if *trace_tick % 120 == 1
            || extracted.skyline_update.is_some()
            || extracted.macro_update.is_some()
        {
            tracing::warn!(
                ?section, ?cam_off, ?sun_dir, enabled,
                day_clock = ?extracted.day_clock,
                sun_angle = ?sky.as_deref().map(|s| s.uniform.angles[0]),
                splits = ?atlas.uniforms.sun_splits,
                far_params = ?atlas.uniforms.far_params,
                local_verts = extracted.occluder_update.as_ref().map_or(atlas.block_vert_count, |v| v.len() as u32),
                far_verts = extracted.skyline_update.as_ref().map_or(atlas.skyline_vert_count, |v| v.len() as u32),
                macro_verts = extracted.macro_update.as_ref().map_or(atlas.macro_vert_count, |v| v.len() as u32),
                first = ?extracted.skyline_update.as_ref().and_then(|v| v.first()),
                coverage = extracted.skyline_coverage,
                macro_coverage = extracted.macro_coverage,
                generation = extracted.skyline_generation,
                "shadow atlas"
            );
        }
    }

    if !enabled {
        return;
    }

    if let Some(vertices) = extracted.occluder_update.take() {
        let count = vertices.len().min(MAX_OCCLUDER_QUADS * 6);
        atlas.block_vert_count = count as u32;
        if let Some(slice) = vertices.get(..count)
            && !slice.is_empty()
        {
            queue.write_buffer(&atlas.block_vb, 0, bytemuck::cast_slice(slice));
        }
    }
    if let Some(vertices) = extracted.skyline_update.take() {
        let count = vertices.len().min(MAX_SKYLINE_QUADS * 6);
        atlas.skyline_vert_count = count as u32;
        if let Some(slice) = vertices.get(..count)
            && !slice.is_empty()
        {
            queue.write_buffer(
                &atlas.block_vb,
                u64::from(SKYLINE_VERT_START) * 12,
                bytemuck::cast_slice(slice),
            );
        }
    }
    if let Some(vertices) = extracted.macro_update.take() {
        let count = vertices.len().min(MAX_MACRO_QUADS * 6);
        atlas.macro_vert_count = count as u32;
        if let Some(slice) = vertices.get(..count)
            && !slice.is_empty()
        {
            queue.write_buffer(
                &atlas.block_vb,
                u64::from(MACRO_VERT_START) * 12,
                bytemuck::cast_slice(slice),
            );
        }
    }

    struct TileConfig {
        vx: f32,
        vy: f32,
        vw: f32,
        vh: f32,
        vp: [[f32; 4]; 4],
        exclude: u32,
        active: bool,
    }
    let tile_configs = [
        TileConfig {
            vx: 0.0,
            vy: 0.0,
            vw: SUN_CASCADE_RES as f32,
            vh: SUN_CASCADE_RES as f32,
            vp: atlas.uniforms.sun_vp[0],
            exclude: NO_EXCLUDED_CASTER,
            active: sun_cascades >= 1,
        },
        TileConfig {
            vx: SUN_CASCADE_RES as f32,
            vy: 0.0,
            vw: SUN_CASCADE_RES as f32,
            vh: SUN_CASCADE_RES as f32,
            vp: atlas.uniforms.sun_vp[1],
            exclude: NO_EXCLUDED_CASTER,
            active: sun_cascades >= 2,
        },
        TileConfig {
            vx: 0.0,
            vy: SUN_CASCADE_RES as f32,
            vw: SUN_CASCADE_RES as f32,
            vh: SUN_CASCADE_RES as f32,
            vp: atlas.uniforms.sun_vp[2],
            exclude: NO_EXCLUDED_CASTER,
            active: sun_cascades >= 3,
        },
        TileConfig {
            vx: SUN_CASCADE_RES as f32,
            vy: SUN_CASCADE_RES as f32,
            vw: SPOT_TILE_RES as f32,
            vh: SPOT_TILE_RES as f32,
            vp: spot_vps[0],
            exclude: spots
                .first()
                .map_or(NO_EXCLUDED_CASTER, |s| s.exclude_caster_id),
            active: spot_count >= 1,
        },
        TileConfig {
            vx: (SUN_CASCADE_RES + SPOT_TILE_RES) as f32,
            vy: SUN_CASCADE_RES as f32,
            vw: SPOT_TILE_RES as f32,
            vh: SPOT_TILE_RES as f32,
            vp: spot_vps[1],
            exclude: spots
                .get(1)
                .map_or(NO_EXCLUDED_CASTER, |s| s.exclude_caster_id),
            active: spot_count >= 2,
        },
        TileConfig {
            vx: SUN_CASCADE_RES as f32,
            vy: (SUN_CASCADE_RES + SPOT_TILE_RES) as f32,
            vw: SPOT_TILE_RES as f32,
            vh: SPOT_TILE_RES as f32,
            vp: spot_vps[2],
            exclude: spots
                .get(2)
                .map_or(NO_EXCLUDED_CASTER, |s| s.exclude_caster_id),
            active: spot_count >= 3,
        },
        TileConfig {
            vx: (SUN_CASCADE_RES + SPOT_TILE_RES) as f32,
            vy: (SUN_CASCADE_RES + SPOT_TILE_RES) as f32,
            vw: SPOT_TILE_RES as f32,
            vh: SPOT_TILE_RES as f32,
            vp: spot_vps[3],
            exclude: spots
                .get(3)
                .map_or(NO_EXCLUDED_CASTER, |s| s.exclude_caster_id),
            active: spot_count >= 4,
        },
    ];

    for (idx, cfg) in tile_configs.iter().enumerate() {
        if cfg.active {
            let tu = ShadowTileUniforms {
                light_vp: cfg.vp,
                exclude: [cfg.exclude, 0, 0, 0],
            };
            queue.write_buffer(
                &atlas.tile_uniform_buf,
                (idx * TILE_UNIFORM_STRIDE) as u64,
                bytemuck::bytes_of(&tu),
            );
        }
    }

    if let Some(reg) = geo_reg.as_deref()
        && atlas
            .geo_bg_cache
            .as_ref()
            .is_none_or(|(g, _)| *g != reg.buffer_generation)
    {
        let bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sector0_shadow_geo_bg"),
            layout: &atlas.geo_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &atlas.tile_uniform_buf,
                        offset: 0,
                        size: wgpu::BufferSize::new(
                            std::mem::size_of::<ShadowTileUniforms>() as u64
                        ),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: reg.instances_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: reg.bones_buffer.as_entire_binding(),
                },
            ],
        });
        atlas.geo_bg_cache = Some((reg.buffer_generation, bg));
    }

    let sample = timer.start(timings.as_deref(), wgpu_dev, "shadow_atlas");
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_shadow_atlas_pass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &atlas.view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: sample.as_ref().map(|s| s.writes()),
            occlusion_query_set: None,
            multiview_mask: None,
        });

    for (idx, cfg) in tile_configs.iter().enumerate() {
        if !cfg.active {
            continue;
        }
        let dyn_off = (idx * TILE_UNIFORM_STRIDE) as u32;
        pass.set_viewport(cfg.vx, cfg.vy, cfg.vw, cfg.vh, 0.0, 1.0);
        pass.set_scissor_rect(cfg.vx as u32, cfg.vy as u32, cfg.vw as u32, cfg.vh as u32);

        let far_tile = draw_far_tile(sun_cascades, idx) && atlas.skyline_vert_count > 0;
        let macro_tile = draw_macro_tile(sun_cascades, idx) && atlas.macro_vert_count > 0;
        // Keep the local mesh edge out of C1/C2 outer sun tiles; draw it in C0 and spotlights.
        let local_tile = (idx == 0 || idx >= 3) && atlas.block_vert_count > 0;
        if local_tile || far_tile || macro_tile {
            pass.set_pipeline(&atlas.block_pipeline);
            pass.set_bind_group(0, &atlas.block_bg, &[dyn_off]);
            pass.set_vertex_buffer(0, atlas.block_vb.slice(..));
            if local_tile {
                pass.draw(0..atlas.block_vert_count, 0..1);
            }
            if far_tile {
                pass.draw(
                    SKYLINE_VERT_START..SKYLINE_VERT_START + atlas.skyline_vert_count,
                    0..1,
                );
            }
            if macro_tile {
                pass.draw(
                    MACRO_VERT_START..MACRO_VERT_START + atlas.macro_vert_count,
                    0..1,
                );
            }
        }

        // Alpha-tested leaf tufts only resolve in the near cascade C0; skip in C1/C2 & spotlights.
        if idx == 0
            && let Some(leaves) = &foliage
        {
            leaves.cast(&mut pass, &queue, idx, cfg.vp);
        }

        if let (Some(reg), Some((_, bg))) = (geo_reg.as_deref(), atlas.geo_bg_cache.as_ref())
            && !reg.batches.is_empty()
        {
            let tile_vp = Mat4::from_cols_array_2d(&cfg.vp);
            pass.set_pipeline(&atlas.geo_pipeline);
            pass.set_bind_group(0, bg, &[dyn_off]);
            for batch in &reg.batches {
                // First-person cutaway only. The intact local avatar casts its shadow.
                if batch.caster_id >> 24 == 0x8d {
                    continue;
                }
                let [_, _, _, cull_r] = batch.cull_sphere;
                // Skip fine infantry / small props / track links in the coarse 640 m C2 cascade.
                if idx == 2 && (batch.is_track_links || !cull_r.is_finite() || cull_r < 2.5) {
                    continue;
                }
                if !super::geo_gbuffer::sphere_in_frustum(&tile_vp, batch.cull_sphere, false) {
                    continue;
                }
                let Some(Some(asset)) = reg.assets.get(&batch.spec_id) else {
                    continue;
                };
                if batch.is_track_links {
                    let Some(tl) = asset.track_links.as_ref() else {
                        continue;
                    };
                    pass.set_vertex_buffer(0, tl.vertex_buffer.slice(..));
                    pass.set_index_buffer(tl.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(
                        0..tl.index_count,
                        0,
                        batch.instance_index..(batch.instance_index + 1),
                    );
                } else {
                    pass.set_vertex_buffer(0, asset.vertex_buffer.slice(..));
                    pass.set_index_buffer(asset.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(
                        0..asset.opaque_count,
                        0,
                        batch.instance_index..(batch.instance_index + 1),
                    );
                }
            }
        }
    }
    drop(pass);
    if let Some(sample) = sample {
        sample.finish(ctx.command_encoder(), queue.get_timestamp_period());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadow_clock_matches_the_vanilla_day_curve_and_respects_pause() {
        for (total_ticks, expected) in [
            (0, 282.37433),
            (1500, 304.8352),
            (6500, 5.1254),
            (9000, 34.6014),
            (11000, 62.4543),
            (15000, 127.0686),
            (18000, 180.0),
        ] {
            let clock = ClockTime {
                total_ticks,
                paused: true,
                ..default()
            };
            let angle = day_clock_angle(clock, 0.1).unwrap();
            assert!((angle.to_degrees() - expected).abs() < 0.01);
            assert_eq!(day_clock_angle(clock, 0.9), Some(angle));
            let long_session = ClockTime {
                total_ticks: total_ticks + 24_000 * 1_000_000_000,
                ..clock
            };
            assert_eq!(day_clock_angle(long_session, 0.1), Some(angle));
        }
    }

    #[test]
    fn shadow_clock_interpolates_across_noon_and_preserves_valid_sky_tracks() {
        let clock = ClockTime {
            total_ticks: 6000,
            partial_tick: 0.5,
            ..default()
        };
        let before = day_clock_angle(clock, 0.25).unwrap();
        let after = day_clock_angle(clock, 0.75).unwrap();
        assert!(before.sin() < 0.0 && after.sin() > 0.0);
        assert!((before.sin() - after.sin()).abs() < 0.0002);
        assert_eq!(day_clock_angle(clock, f32::NAN), None);
        for endpoint in [0.0, std::f32::consts::TAU] {
            let mut tracks = [endpoint, std::f32::consts::PI, endpoint, 0.3];
            correct_wrapped_angles(&mut tracks, before);
            assert_eq!(tracks, [before, before + std::f32::consts::PI, before, 0.3]);
            correct_wrapped_angles(&mut tracks, after);
            assert_eq!(tracks[0], before);
        }
    }

    #[test]
    fn test_sun_direction_clamps_horizon_and_rejects_nan() {
        let clamped_nan = clamp_sun_direction(Vec3::NAN);
        assert!(clamped_nan.is_finite());
        assert!(clamped_nan.y >= 0.16);

        let clamped_low = clamp_sun_direction(Vec3::new(1.0, -0.5, 0.0));
        assert!(clamped_low.is_finite());
        assert!(clamped_low.y >= 0.159);
    }

    #[test]
    fn test_texel_snapped_cascade_matrix_eliminates_subtexel_jitter() {
        let sun = Vec3::new(0.4, 0.85, 0.25).normalize();
        let a = build_texel_snapped_cascade_vp(Vec3::new(1.000, 2.0, 3.0), sun, 32.0, 1024);
        let b = build_texel_snapped_cascade_vp(Vec3::new(1.001, 2.0, 3.0), sun, 32.0, 1024);
        assert!(a.to_cols_array().iter().all(|v| v.is_finite()));
        assert!(b.to_cols_array().iter().all(|v| v.is_finite()));
        // 0.001m is far below 1 texel (64m / 1024 = 0.0625m), so snapped VP must match closely.
        let max_diff = a
            .to_cols_array()
            .iter()
            .zip(b.to_cols_array().iter())
            .map(|(x, y)| (x - y).abs())
            .fold(0.0_f32, f32::max);
        assert!(max_diff < 1e-3, "sub-texel shift caused jitter: {max_diff}");
    }

    #[test]
    fn crossing_section_preserves_the_world_positions_of_cached_shadow_vertices() {
        let old = IVec3::new(1, -4, -1);
        let next = IVec3::new(0, -3, 0);
        let mut mesh = LocalShadowOccluders {
            last_section: Some(old),
            last_center: Some(IVec3::new(14, -48, 0)),
            vertices: Arc::new(vec![[0., 15., 16.], [1., 16., 15.]]),
            ..Default::default()
        };
        let before = (*mesh.vertices).clone();
        mesh.rebase(next);
        assert_eq!(*mesh.vertices, vec![[16., -1., 0.], [17., 0., -1.]]);
        assert_eq!(mesh.last_center, Some(IVec3::new(14, -48, 0)));
        assert_eq!(mesh.generation, 1);
        mesh.rebase(next);
        assert_eq!(mesh.generation, 1);
        mesh.rebase(old);
        assert_eq!(*mesh.vertices, before);
        assert_eq!(mesh.generation, 2);
    }

    #[test]
    fn shadow_focus_follows_the_ground_for_map_and_aerial_camera() {
        let origin = CameraOrigin::of(bevy::math::DVec3::new(1.0, 4.0, 42.0));
        let world = Sector0ClientWorldState::default();
        let mut map = ArtilleryMapState::default();
        let mut uav = UavControlState::default();
        let (rec, tel) = crate::tactical::uav::sample_qa_uav_preview("rq20_puma", false, 0.0);
        uav.live_feed_uav_id = Some(rec.uav_id);
        uav.qa.telemetry = Some(tel);
        assert_eq!(shadow_focus(&origin, &map, &uav, &world).y, 4.0);
        uav.qa.active_uav = Some(rec);
        assert_eq!(shadow_focus(&origin, &map, &uav, &world).y, -24.0);
        uav.qa.active_uav = None;
        uav.detach_feed();
        assert_eq!(shadow_focus(&origin, &map, &uav, &world).y, 4.0);
        map.open = true;
        map.center_x = 1.0;
        map.center_z = 2.0;
        map.ground_y = -60.0;
        assert_eq!(
            shadow_focus(&origin, &map, &uav, &world),
            Vec3::new(1.0, -60.0, -30.0)
        );
    }

    #[test]
    fn shadow_lookahead_is_bounded_and_stable_on_camera_turns() {
        let front = flight_lookahead(None, Vec3::NEG_Z, 80., 0.016);
        assert!(front.z < -12. && front.length() <= 19.);
        let turn = flight_lookahead(Some(front), Vec3::Z, 80., 0.016);
        assert!(turn.distance(front) < 1.);
        assert_eq!(flight_lookahead(None, Vec3::NEG_Y, 100., 0.016), Vec3::ZERO);
        assert!(flight_lookahead(None, Vec3::NEG_Z, 1., 0.016).length() < 2.);
    }

    #[test]
    fn aerial_and_ground_receivers_share_the_far_cascade() {
        let (horizontal, vertical, step_y) = caster_radii(true);
        assert!(horizontal - 8 >= 32);
        assert!(vertical - step_y >= 32);
        assert!(draw_far_tile(3, 1));
        assert!(!draw_far_tile(3, 0));
        assert!(!draw_far_tile(3, 2));
        assert!(draw_far_tile(2, 1));
        assert!(draw_far_tile(1, 0));
        assert!(!draw_far_tile(2, 0));
        assert!(!draw_far_tile(2, 2));
        assert!(!draw_far_tile(0, 0));
        assert!(draw_macro_tile(3, 2));
        assert!(!draw_macro_tile(3, 1));
        assert!(!draw_macro_tile(2, 2));
        assert_eq!(cascade_radii(50, 3), [64., 192., 640.]);
        assert_eq!(cascade_radii(16, 3), [64., 192., 256.]);
        assert_eq!(cascade_radii(6, 3), [64., 96., 96.]);
        assert_eq!(cascade_radii(2, 3), [32., 32., 32.]);
        assert_eq!(cascade_radii(50, 2), [56., 224., 0.]);
        assert_eq!(cascade_radii(6, 2), [56., 96., 0.]);
        assert_eq!(cascade_radii(2, 2), [32., 32., 0.]);
        assert_eq!(cascade_radii(50, 1)[0], 96.);
    }

    #[test]
    fn shadow_far_mesh_keeps_roofs_and_both_sides_of_a_chunk_edge() {
        let mut quads = Vec::new();
        let high = Some((70, true));
        let ground = Some((64, false));
        emit_skyline_grid(
            &mut quads,
            IVec2::new(-16, 8),
            1,
            1,
            [ground],
            [None; 4],
            [[high, high, ground, ground]],
        );
        let mut vertices = Vec::new();
        for quad in &quads {
            quad.append_vertices(&mut vertices, IVec3::new(-16, 64, 0));
        }
        assert_eq!(vertices.len(), 18, "two walls and one merged roof");
        assert!(vertices.contains(&[0., 0., 8.]));
        assert!(vertices.contains(&[2., 6., 9.]));
        quads.clear();
        emit_skyline_grid(
            &mut quads,
            IVec2::ZERO,
            1,
            1,
            [None],
            [None; 16],
            [[ground; 16]],
        );
        assert!(
            quads.is_empty(),
            "flat terrain and unloaded neighbours must not cast walls"
        );
    }

    #[test]
    fn test_skyline_rle_merges_uniform_walls_preserving_extents() {
        let ground = Some((64, false));
        let wall_lo = Some((74, false));
        let wall_hi = Some((78, false));

        // 12x8 uniform plateau surrounded by flat ground: 40 unit wall segments merge into 4 quads.
        let mut grid = [[ground; 16]; 16];
        for row in &mut grid[4..12] {
            for cell in &mut row[2..14] {
                *cell = wall_lo;
            }
        }
        let mut quads = Vec::new();
        emit_skyline_grid(&mut quads, IVec2::ZERO, 1, 1, [ground; 16], [ground; 16], grid);
        assert_eq!(quads.len(), 4, "40 unit walls must merge into 4 RLE quads");
        let has_quad = |qs: &[SkylineQuad], a: IVec3, b: IVec3| {
            qs.iter().any(|q| q.a == a && q.b == b)
        };
        // North & south Z-walls merged along X (2..14), west & east X-walls merged along Z (4..12).
        assert!(has_quad(&quads, IVec3::new(2, 64, 4), IVec3::new(14, 74, 4)));
        assert!(has_quad(&quads, IVec3::new(2, 64, 12), IVec3::new(14, 74, 12)));
        assert!(has_quad(&quads, IVec3::new(2, 64, 4), IVec3::new(2, 74, 12)));
        assert!(has_quad(&quads, IVec3::new(14, 64, 4), IVec3::new(14, 74, 12)));

        // Raise the eastern half of the plateau to 78: Z-walls must split cleanly at x = 8.
        for row in &mut grid[4..12] {
            for cell in &mut row[8..14] {
                *cell = wall_hi;
            }
        }
        quads.clear();
        emit_skyline_grid(&mut quads, IVec2::ZERO, 1, 1, [ground; 16], [ground; 16], grid);
        // 2 north Z-runs + 2 south Z-runs + 3 X-runs (x=2, x=8 step, x=14) = 7 quads vs 48 unmerged.
        assert_eq!(quads.len(), 7);
        assert!(has_quad(&quads, IVec3::new(2, 64, 4), IVec3::new(8, 74, 4)));
        assert!(has_quad(&quads, IVec3::new(8, 64, 4), IVec3::new(14, 78, 4)));
        assert!(has_quad(&quads, IVec3::new(8, 74, 4), IVec3::new(8, 78, 12)));
    }

    #[test]
    fn test_macro_skyline_emits_steps_ge_2_and_skips_flat_steps() {
        let g64 = Some((64, false));
        let g65 = Some((65, false));
        let g66 = Some((66, false));
        let canopy = Some((72, true));

        // 1-block rolling hills (|h_a - h_b| < 2) must emit zero step faces.
        let rolling = [
            [g64, g65, g64, g65],
            [g65, g64, g65, g64],
            [g64, g65, g64, g65],
            [g65, g64, g65, g64],
        ];
        let mut quads = Vec::new();
        emit_skyline_grid(&mut quads, IVec2::ZERO, 4, 2, [g64; 4], [g64; 4], rolling);
        assert!(
            quads.is_empty(),
            "macro skyline must skip flat and 1-block steps: {} emitted",
            quads.len()
        );

        // A 2x2 ridge at y=66 (step == 2) emits 4 merged walls; a 1-block bump at (0,0) is skipped.
        let mut ridge = [[g64; 4]; 4];
        ridge[0][0] = g65;
        ridge[1][1] = g66;
        ridge[1][2] = g66;
        ridge[2][1] = g66;
        ridge[2][2] = g66;
        emit_skyline_grid(&mut quads, IVec2::ZERO, 4, 2, [g64; 4], [g64; 4], ridge);
        assert_eq!(quads.len(), 4, "only the |dh| >= 2 ridge should emit walls");
        let has_quad = |qs: &[SkylineQuad], a: IVec3, b: IVec3| {
            qs.iter().any(|q| q.a == a && q.b == b)
        };
        assert!(has_quad(&quads, IVec3::new(4, 64, 4), IVec3::new(12, 66, 4)));
        assert!(has_quad(&quads, IVec3::new(4, 64, 12), IVec3::new(12, 66, 12)));
        assert!(has_quad(&quads, IVec3::new(4, 64, 4), IVec3::new(4, 66, 12)));
        assert!(has_quad(&quads, IVec3::new(12, 64, 4), IVec3::new(12, 66, 12)));

        // Canopy cells emit a merged 8x4 roof cap alongside their step faces.
        let mut forest = [[g64; 4]; 4];
        forest[1][0] = canopy;
        forest[1][1] = canopy;
        quads.clear();
        emit_skyline_grid(&mut quads, IVec2::ZERO, 4, 2, [g64; 4], [g64; 4], forest);
        assert!(has_quad(&quads, IVec3::new(0, 72, 4), IVec3::new(8, 72, 8)));
        assert!(has_quad(&quads, IVec3::new(0, 64, 4), IVec3::new(8, 72, 4)));
        assert!(has_quad(&quads, IVec3::new(0, 64, 8), IVec3::new(8, 72, 8)));
    }

    #[test]
    fn shadow_cache_survives_teleport_and_invalidates_only_the_affected_seam() {
        let mut cache = SkylineCache::default();
        let center = IVec2::new(1_800_000, -1_800_000);
        for pos in [center, center + IVec2::X, center - IVec2::X] {
            cache.columns.insert(pos, vec![]);
        }
        cache.invalidate(center);
        assert!(cache.pending);
        assert_eq!(cache.columns.len(), 1);
        assert!(cache.columns.contains_key(&(center - IVec2::X)));
        cache.recenter(-center, 18);
        assert!(cache.columns.is_empty());
        assert_eq!(cache.order.first(), Some(&-center));
        assert!(cache.order.contains(&(-center + IVec2::new(14, 0))));
        assert!(!cache.order.contains(&(-center + IVec2::new(19, 0))));
    }

    #[test]
    fn shadow_dense_forest_fades_before_the_geometry_budget_runs_out() {
        let mut cache = SkylineCache::default();
        let quad = SkylineQuad {
            a: IVec3::ZERO,
            b: IVec3::ONE,
        };
        cache.order = vec![IVec2::ZERO, IVec2::new(10, 0)];
        cache.columns.insert(IVec2::ZERO, vec![quad; 2]);
        cache.columns.insert(IVec2::new(10, 0), vec![quad; 2]);
        cache.rebuild_vertices(IVec2::ZERO, IVec3::ZERO, 256., 3, 32.0);
        assert_eq!(cache.vertices.len(), 12);
        assert!((120.0..144.0).contains(&cache.coverage));
        cache.rebuild_vertices(IVec2::ZERO, IVec3::ZERO, 256., 4, 32.0);
        assert_eq!(cache.coverage, 256.);
        assert_eq!(cache.vertices.len(), 24);
    }

    #[test]
    fn shadow_far_depth_covers_the_fade_band_even_at_sunset() {
        let sun = clamp_sun_direction(Vec3::new(1., 0.16, 0.));
        for (radius, sample_x) in [(256.0, 230.0), (640.0, 615.0)] {
            let vp = build_texel_snapped_cascade_vp(Vec3::ZERO, sun, radius, SUN_CASCADE_RES);
            assert!(vp.to_cols_array().iter().all(|v| v.is_finite()));
            for x in [-sample_x, sample_x] {
                let ndc = vp.transform_point3(Vec3::new(x, 0., 0.));
                assert!((0.0..1.0).contains(&ndc.z), "radius {radius}: {ndc:?}");
            }
        }
    }

    #[test]
    fn flight_height_follows_hills_without_snapping_to_treetops() {
        let y = flight_ground_y(Some(64.), 77., 1. / 60.);
        assert!(y > 64. && y < 64.25);
        assert_eq!(flight_ground_y(None, 77., 0.), 77.);
        assert_eq!(flight_ground_y(Some(64.), 65., 0.), 64.);
    }

    #[test]
    fn shadow_texel_phase_survives_moving_across_cache_and_section_edges() {
        let sun = Vec3::new(-0.49, 0.76, 0.41).normalize();
        let point = Vec3::new(-16.5, 65.5, 14.75);
        for r in [32., 96., 128., 256.] {
            let project = |t: f32| {
                let focus = point + Vec3::new(t, (t * 0.21).sin() * 3., -0.75 * t);
                let section = IVec3::from_array((focus / 16.).floor().as_ivec3().to_array());
                let base = Vec3::from_array(section.as_vec3().to_array()) * 16.;
                let vp = cascade_for_section(section, focus - base, sun, r, SUN_CASCADE_RES);
                vp.transform_point3(point - base).truncate() * (SUN_CASCADE_RES as f32 * 0.5)
            };
            for step in -320..=320 {
                let delta = project(step as f32 * 0.05) - project(0.);
                assert!(
                    (delta - delta.round()).length() < 0.001,
                    "phase drift {delta:?}"
                );
            }
        }
    }

    #[test]
    fn shadow_grid_does_not_jump_when_render_origin_changes_section() {
        let sun = Vec3::new(0.48, 0.78, 0.44).normalize();
        let camera = Vec3::new(16.0, 3.5, 6.25);
        let point = Vec3::new(12.0, 1.0, 1.0);
        for r in [32.0, 128.0] {
            let project = |section: IVec3| {
                let base = Vec3::from_array(section.as_vec3().to_array()) * 16.0;
                let vp = cascade_for_section(section, camera - base, sun, r, SUN_CASCADE_RES);
                vp.transform_point3(point - base).truncate() * (SUN_CASCADE_RES as f32 * 0.5)
            };
            for section in [IVec3::X, IVec3::Y, IVec3::NEG_Z] {
                let delta = project(IVec3::ZERO) - project(section);
                assert!(
                    delta.length() < 0.001,
                    "grid shifted {delta:?} shadow texels at {r}m"
                );
            }
        }
    }

    #[test]
    fn wrapped_day_sky_recovers_blue_daytime_after_day_one() {
        let mut u = mcrs_minecraft_render::SkyUniform::zeroed();
        u.fog[3] = 512.0;
        // Day 344 morning (8,233,000 % 24,000 = 1,000) must match Day 1 morning.
        let clock = ClockTime {
            total_ticks: 8_233_000,
            partial_tick: 0.0,
            rate: 1.0,
            paused: false,
        };
        let ticks_24k = day_clock_ticks_24k(clock, 1.0).unwrap();
        let orbit = day_clock_angle(clock, 1.0).unwrap();
        eval_vanilla_overworld_day_sky(&mut u, ticks_24k, clock.total_ticks, orbit, 0.0, 0.0, 49, 0.0);
        assert!(u.disc[2] > 0.95 && u.disc[1] > 0.60, "expected blue day sky disc: {:?}", u.disc);
        assert!(u.cloud_color[0] > 0.95 && u.cloud_color[2] > 0.95, "expected bright day clouds: {:?}", u.cloud_color);
        assert_eq!(u.sunrise[3], 0.0, "no sunrise glow at tick 1000");
        assert_eq!(u.angles[3], 0.0, "no stars at tick 1000");
        assert!((u.sky_light[3] - 1.0).abs() < 1e-4, "full daylight sky_light_factor");

        // Sunset at tick 12,732 should have strong orange horizon glow.
        let mut sunset = mcrs_minecraft_render::SkyUniform::zeroed();
        sunset.fog[3] = 512.0;
        eval_vanilla_overworld_day_sky(&mut sunset, 12_732.0, 12_732, 1.57, 0.0, 0.0, 16, 1.0);
        assert!(sunset.sunrise[3] > 0.90, "expected sunset glow: {:?}", sunset.sunrise);

        // Midnight at tick 18,000 should be dark sky with stars.
        let mut night = mcrs_minecraft_render::SkyUniform::zeroed();
        night.fog[3] = 512.0;
        eval_vanilla_overworld_day_sky(&mut night, 18_000.0, 8_250_000, std::f32::consts::PI, 0.0, 0.0, 16, 0.0);
        assert!(night.disc[2] < 0.01, "expected dark night sky: {:?}", night.disc);
        assert!(night.angles[3] > 0.15, "expected stars at midnight");
    }

    #[test]
    fn test_atlas_uv_bounds_maintain_one_texel_guard_margin() {
        assert_eq!(SHADOW_ATLAS_WIDTH, 2048);
        assert_eq!(SHADOW_ATLAS_HEIGHT, 2048);
        assert_eq!(MAX_SHADOW_TILES, 7);

        let bounds = atlas_tile_uv_bounds();
        let eps_u = 0.9 / SHADOW_ATLAS_WIDTH as f32;
        let eps_v = 0.9 / SHADOW_ATLAS_HEIGHT as f32;

        // Expected outer (un-inset) UV rects for all 7 tiles in the 4-quadrant 2048×2048 atlas.
        let expected_quads: [[f32; 4]; 7] = [
            [0.0, 0.0, 0.5, 0.5],     // Tile 0: C0 top-left
            [0.5, 0.0, 1.0, 0.5],     // Tile 1: C1 top-right
            [0.0, 0.5, 0.5, 1.0],     // Tile 2: C2 bottom-left
            [0.5, 0.5, 0.75, 0.75],   // Tile 3: Spot 0
            [0.75, 0.5, 1.0, 0.75],   // Tile 4: Spot 1
            [0.5, 0.75, 0.75, 1.0],   // Tile 5: Spot 2
            [0.75, 0.75, 1.0, 1.0],   // Tile 6: Spot 3
        ];

        for (idx, (b, q)) in bounds.iter().zip(expected_quads.iter()).enumerate() {
            assert!(b[0] < b[2] && b[1] < b[3], "tile {idx} degenerate: {b:?}");
            assert!(b[0] >= q[0] + eps_u, "tile {idx} u_min guard failed: {b:?}");
            assert!(b[1] >= q[1] + eps_v, "tile {idx} v_min guard failed: {b:?}");
            assert!(b[2] <= q[2] - eps_u, "tile {idx} u_max guard failed: {b:?}");
            assert!(b[3] <= q[3] - eps_v, "tile {idx} v_max guard failed: {b:?}");
        }

        // Pairwise zero-overlap check with >= 1.8 texels separation across all 7 tiles.
        let sep_u = 1.8 / SHADOW_ATLAS_WIDTH as f32;
        let sep_v = 1.8 / SHADOW_ATLAS_HEIGHT as f32;
        for i in 0..bounds.len() {
            for j in (i + 1)..bounds.len() {
                let a = bounds[i];
                let b = bounds[j];
                let separated = a[2] + sep_u <= b[0]
                    || b[2] + sep_u <= a[0]
                    || a[3] + sep_v <= b[1]
                    || b[3] + sep_v <= a[1];
                assert!(separated, "tiles {i} ({a:?}) and {j} ({b:?}) overlap");
            }
        }
    }

    fn make_test_volume(
        cam_block: IVec3,
        r_xz: i32,
        r_y: i32,
        solids: &[IVec3],
        partials: &[(IVec3, BlockStateId)],
    ) -> OccluderScratch {
        let pad = IVec3::new(r_xz + 1, r_y + 1, r_xz + 1);
        let lo = cam_block - pad;
        let width = (2 * r_xz + 3) as usize;
        let height = (2 * r_y + 3) as usize;
        let mut scratch = OccluderScratch {
            solid: vec![false; height * width * width],
            occupied_rows: vec![false; height * width],
            occupied_y: vec![false; height],
            partials: partials.to_vec(),
            ..Default::default()
        };
        for &p in solids {
            let gx = (p.x - lo.x) as usize;
            let gy = (p.y - lo.y) as usize;
            let gz = (p.z - lo.z) as usize;
            scratch.solid[(gy * width + gz) * width + gx] = true;
            scratch.occupied_rows[gy * width + gz] = true;
            scratch.occupied_y[gy] = true;
        }
        scratch
    }

    #[test]
    fn local_occluder_greedy_rle_reduces_flat_wall_quads_by_at_least_4x() {
        let cam = IVec3::ZERO;
        let mut wall = Vec::new();
        // 12 wide × 8 tall × 1 thick flat wall at z = 3.
        for y in 0..8 {
            for x in -6..6 {
                wall.push(IVec3::new(x, y, 3));
            }
        }
        let unmerged_exposed_faces = 12 * 8 * 2 + 12 * 2 + 8 * 2; // 232 unit quads
        let mut scratch = make_test_volume(cam, 10, 10, &wall, &[]);
        let lut = CasterLookup::default();
        let mut verts = Vec::new();
        build_occluder_vertices_from_volume(
            &mut scratch,
            &lut,
            cam,
            IVec3::ZERO,
            10,
            10,
            MAX_OCCLUDER_QUADS,
            &mut verts,
        );
        let merged_quads = verts.len() / 6;
        assert_eq!(merged_quads, 6, "solid 12x8x1 wall must merge into 6 box faces");
        assert!(
            merged_quads * 4 <= unmerged_exposed_faces,
            "greedy merge must reduce quad count by >= 4x ({merged_quads} vs {unmerged_exposed_faces})"
        );
    }

    #[test]
    fn slab_occlusion_shape_emits_half_height_occluder_quads() {
        let cam = IVec3::ZERO;
        let slab_id = BlockStateId::checked(1, 2).unwrap();
        let lut = CasterLookup {
            blocks_ptr: 1,
            state_count: 2,
            by_state: vec![CasterKind::None, CasterKind::Partial],
            partial_ranges: vec![(0, 0), (0, 1)],
            partial_boxes: vec![PartialBox {
                min: [0.0, 0.0, 0.0],
                max: [1.0, 0.5, 1.0],
            }],
        };
        let slab_pos = IVec3::new(2, 1, 2);
        let mut scratch = make_test_volume(cam, 4, 4, &[], &[(slab_pos, slab_id)]);
        let mut verts = Vec::new();
        build_occluder_vertices_from_volume(
            &mut scratch,
            &lut,
            cam,
            IVec3::ZERO,
            4,
            4,
            MAX_OCCLUDER_QUADS,
            &mut verts,
        );
        assert_eq!(verts.len(), 6 * 6, "floating half-slab emits 6 faces");
        let min_y = verts.iter().map(|v| v[1]).fold(f32::INFINITY, f32::min);
        let max_y = verts.iter().map(|v| v[1]).fold(f32::NEG_INFINITY, f32::max);
        assert!((min_y - 1.0).abs() < 1e-5, "slab bottom at y=1.0, got {min_y}");
        assert!((max_y - 1.5).abs() < 1e-5, "slab top at y=1.5 (0..0.5), got {max_y}");
        // Top cap at y = 1.5 must be present.
        assert!(
            verts.iter().filter(|v| (v[1] - 1.5).abs() < 1e-5).count() >= 6,
            "slab must emit top cap at +0.5 Y"
        );
    }

    #[test]
    fn adj_wall_above_catches_cardinal_and_diagonal_corner_neighbors() {
        // Every cardinal and diagonal offset at y + 1 must trigger `has_adj_wall_above`.
        for (dx, dz) in [
            (-1, 0),
            (1, 0),
            (0, -1),
            (0, 1),
            (-1, -1),
            (1, -1),
            (-1, 1),
            (1, 1),
        ] {
            assert!(
                has_adj_wall_above(|x, y, z| x == dx && y == 1 && z == dz, 0, 0, 0),
                "expected adj_wall_above for offset ({dx}, +1, {dz})"
            );
        }
        assert!(!has_adj_wall_above(|_, _, _| false, 0, 0, 0));

        // 5x5 solid floor (y = 0) with solid foundation underneath (y = -1) and one corner pillar at (1, 1, 1).
        // Floor cell (0, 0, 0) touches the pillar ONLY diagonally at (+1, +1, +1), so its +Y plinth must be kept!
        let cam = IVec3::ZERO;
        let mut solids = Vec::new();
        for x in -2..=2 {
            for z in -2..=2 {
                solids.push(IVec3::new(x, -1, z));
                solids.push(IVec3::new(x, 0, z));
            }
        }
        solids.push(IVec3::new(1, 1, 1));
        let mut scratch = make_test_volume(cam, 4, 4, &solids, &[]);
        let lut = CasterLookup::default();
        let mut verts = Vec::new();
        build_occluder_vertices_from_volume(
            &mut scratch,
            &lut,
            cam,
            IVec3::ZERO,
            4,
            4,
            MAX_OCCLUDER_QUADS,
            &mut verts,
        );
        // Check that a +Y quad at y = 1.0 covers the diagonal plinth cell [0..1, 1.0, 0..1].
        let covers_diag_plinth = verts.chunks_exact(6).any(|tri| {
            tri.iter().all(|v| (v[1] - 1.0).abs() < 1e-5) && {
                let x0 = tri.iter().map(|v| v[0]).fold(f32::INFINITY, f32::min);
                let x1 = tri.iter().map(|v| v[0]).fold(f32::NEG_INFINITY, f32::max);
                let z0 = tri.iter().map(|v| v[2]).fold(f32::INFINITY, f32::min);
                let z1 = tri.iter().map(|v| v[2]).fold(f32::NEG_INFINITY, f32::max);
                x0 <= 0.01 && x1 >= 0.99 && z0 <= 0.01 && z1 >= 0.99
            }
        });
        assert!(
            covers_diag_plinth,
            "diagonal corner plinth at (0, 0, 0) next to pillar (1, 1, 1) must emit +Y quad"
        );
    }

    #[test]
    fn near_camera_priority_keeps_near_walls_before_far_walls_under_quad_cap() {
        let cam = IVec3::ZERO;
        // One single block at x = 2 (6 quads, dist ~1.5) and one at x = 14 (6 quads, dist ~13.5).
        let solids = [IVec3::new(2, 0, 0), IVec3::new(14, 0, 0)];
        let mut scratch = make_test_volume(cam, 16, 4, &solids, &[]);
        let lut = CasterLookup::default();
        let mut verts = Vec::new();
        build_occluder_vertices_from_volume(
            &mut scratch,
            &lut,
            cam,
            IVec3::ZERO,
            16,
            4,
            6,
            &mut verts,
        );
        assert_eq!(verts.len(), 6 * 6);
        assert!(
            verts.iter().all(|v| v[0] <= 3.01),
            "quad cap must keep the near block at x=2..3 and drop the far block at x=14..15"
        );
    }

    #[test]
    fn reblocked_respects_combat_cooldown_while_chunk_arrivals_rebuild_immediately() {
        let mut app = App::new();
        app.add_message::<ConnectionEnded>()
            .add_message::<ColumnChange>()
            .init_resource::<LocalShadowOccluders>()
            .add_systems(Update, mark_occluders_dirty);

        {
            let mut occ = app.world_mut().resource_mut::<LocalShadowOccluders>();
            occ.last_center = Some(IVec3::ZERO);
            occ.last_section = Some(IVec3::ZERO);
            occ.last_rebuild_s = Some(10.0);
        }

        // Reblocked inside local radius triggers throttled flag only.
        app.world_mut().write_message(ColumnChange::Reblocked(
            mcrs_voxel::BlockPos::new(4, 64, 4),
            BlockStateId::AIR,
        ));
        app.update();

        let occ = app.world().resource::<LocalShadowOccluders>();
        assert!(!occ.dirty);
        assert!(occ.reblocked_dirty);
        assert!(!occ.should_rebuild(false, 10.050));
        assert!(!occ.should_rebuild(false, 10.499));
        assert!(occ.should_rebuild(false, 10.501));
        assert!(occ.should_rebuild(false, 11.000));

        // Chunk arrival sets immediate `dirty`, bypassing the 500 ms Reblocked cooldown.
        app.world_mut().write_message(ColumnChange::Filled(
            mcrs_voxel::SectionPos::new(0, 4, 0),
        ));
        app.update();
        let occ = app.world().resource::<LocalShadowOccluders>();
        assert!(occ.dirty);
        assert!(occ.should_rebuild(false, 10.010));
    }

    #[test]
    fn local_column_cache_reuses_clean_columns_and_matches_full_rebuild() {
        let mut world_solids: HashSet<IVec3> = HashSet::new();
        // 3x3 chunk floor at y = 0..=1 plus a wall crossing chunk seam x = 15..=16.
        for x in -16..32 {
            for z in -16..32 {
                world_solids.insert(IVec3::new(x, -1, z));
                world_solids.insert(IVec3::new(x, 0, z));
            }
        }
        for y in 1..=4 {
            for x in 12..=20 {
                world_solids.insert(IVec3::new(x, y, 6));
            }
        }

        let build_from_set =
            |solids: &HashSet<IVec3>, col: IVec2, y_lo: i32, y_hi: i32, scratch: &mut OccluderScratch| {
                let inner_lo = IVec3::new(col.x * 16, y_lo, col.y * 16);
                let lo = inner_lo - IVec3::ONE;
                let width = 18usize;
                let inner_h = (y_hi - y_lo + 1) as usize;
                let height = inner_h + 2;
                scratch.solid.clear();
                scratch.solid.resize(height * width * width, false);
                scratch.occupied_rows.clear();
                scratch.occupied_rows.resize(height * width, false);
                scratch.occupied_y.clear();
                scratch.occupied_y.resize(height, false);
                scratch.partials.clear();
                for gy in 0..height {
                    let wy = lo.y + gy as i32;
                    for gz in 0..width {
                        let wz = lo.z + gz as i32;
                        for gx in 0..width {
                            let wx = lo.x + gx as i32;
                            if solids.contains(&IVec3::new(wx, wy, wz)) {
                                scratch.solid[(gy * width + gz) * width + gx] = true;
                                scratch.occupied_rows[gy * width + gz] = true;
                                scratch.occupied_y[gy] = true;
                            }
                        }
                    }
                }
                let mut quads = Vec::new();
                let lut = CasterLookup::default();
                extract_greedy_quads_from_volume(
                    scratch,
                    &lut,
                    lo,
                    16,
                    inner_h,
                    Vec3::ZERO,
                    |_min, _max, verts| quads.push(verts),
                );
                quads
            };

        let mut cache = LocalOccluderColumnCache::default();
        let mut scratch = OccluderScratch::default();
        let (_, y_lo, y_hi) = cache.recenter(IVec2::ZERO, 1, 2, 6, 12);

        // Initial fill under budget = 4 takes 3 frames to cover all 9 columns (4 + 4 + 1).
        let mut built_initial = 0usize;
        for expected in [4usize, 4, 1] {
            let mut calls = 0usize;
            let (n, _) = cache.update_columns(
                y_lo,
                y_hi,
                4,
                4,
                false,
                |_| true,
                |col, yl, yh| {
                    calls += 1;
                    build_from_set(&world_solids, col, yl, yh, &mut scratch)
                },
            );
            assert_eq!(n, expected);
            assert_eq!(calls, expected);
            built_initial += n;
        }
        assert_eq!(built_initial, 9);
        assert!(!cache.has_immediate_work());

        // Interior crater edit at (4, 0, 4): invalidates ONLY column (0, 0), reusing 8 clean columns.
        world_solids.remove(&IVec3::new(4, 0, 4));
        cache.invalidate_block_xz(4, 4, true);
        let mut rebuilt_cols = Vec::new();
        let (n, ran_reblocked) = cache.update_columns(
            y_lo,
            y_hi,
            LOCAL_COLUMNS_PER_FRAME,
            LOCAL_REBLOCKED_COLUMNS_PER_FRAME,
            true,
            |_| true,
            |col, yl, yh| {
                rebuilt_cols.push(col);
                build_from_set(&world_solids, col, yl, yh, &mut scratch)
            },
        );
        assert!(ran_reblocked);
        assert_eq!(n, 1);
        assert_eq!(rebuilt_cols, vec![IVec2::new(0, 0)]);

        // Border crater edit at x = 15, z = 6: invalidates ONLY seam columns (0, 0) and (1, 0).
        world_solids.remove(&IVec3::new(15, 2, 6));
        cache.invalidate_block_xz(15, 6, true);
        rebuilt_cols.clear();
        let (n, ran_reblocked) = cache.update_columns(
            y_lo,
            y_hi,
            LOCAL_COLUMNS_PER_FRAME,
            LOCAL_REBLOCKED_COLUMNS_PER_FRAME,
            true,
            |_| true,
            |col, yl, yh| {
                rebuilt_cols.push(col);
                build_from_set(&world_solids, col, yl, yh, &mut scratch)
            },
        );
        assert!(ran_reblocked);
        assert_eq!(n, 2);
        assert!(rebuilt_cols.contains(&IVec2::new(0, 0)));
        assert!(rebuilt_cols.contains(&IVec2::new(1, 0)));

        // Incremental cached output must be bit-for-bit identical to a full cold rebuild.
        let mut incremental_verts = Vec::new();
        cache.write_vertices(IVec3::ZERO, MAX_OCCLUDER_QUADS, &mut incremental_verts);

        let mut full_cache = LocalOccluderColumnCache::default();
        let (_, fy_lo, fy_hi) = full_cache.recenter(IVec2::ZERO, 1, 2, 6, 12);
        full_cache.update_columns(
            fy_lo,
            fy_hi,
            9,
            9,
            true,
            |_| true,
            |col, yl, yh| build_from_set(&world_solids, col, yl, yh, &mut scratch),
        );
        let mut full_verts = Vec::new();
        full_cache.write_vertices(IVec3::ZERO, MAX_OCCLUDER_QUADS, &mut full_verts);

        assert!(!incremental_verts.is_empty());
        assert_eq!(
            incremental_verts, full_verts,
            "incremental per-column shadow cache must match full rebuild identically"
        );
    }

    #[test]
    fn connection_ended_and_dimension_change_clear_local_shadow_occluders() {
        let mut app = App::new();
        app.add_message::<ConnectionEnded>()
            .add_message::<ColumnChange>()
            .init_resource::<LocalShadowOccluders>()
            .add_systems(Update, mark_occluders_dirty);

        {
            let mut occ = app.world_mut().resource_mut::<LocalShadowOccluders>();
            occ.last_center = Some(IVec3::new(10, 64, 10));
            occ.last_section = Some(IVec3::new(0, 4, 0));
            occ.last_rebuild_s = Some(5.0);
            occ.dirty = true;
            occ.reblocked_dirty = true;
            occ.vertices = Arc::new(vec![[1.0, 2.0, 3.0]; 6]);
            occ.skyline.vertices = Arc::new(vec![[4.0, 5.0, 6.0]; 6]);
            occ.macro_skyline.vertices = Arc::new(vec![[7.0, 8.0, 9.0]; 6]);
        }

        let gen_before = app.world().resource::<LocalShadowOccluders>().generation;
        app.world_mut().write_message(ConnectionEnded {
            reason: mcrs_minecraft_network::client::ConnectionEnd::Left,
        });
        app.update();

        let mut occ = app.world_mut().resource_mut::<LocalShadowOccluders>();
        assert!(occ.vertices.is_empty());
        assert!(occ.skyline.vertices.is_empty());
        assert!(occ.macro_skyline.vertices.is_empty());
        assert!(occ.last_center.is_none());
        assert!(occ.last_section.is_none());
        assert!(occ.last_rebuild_s.is_none());
        assert!(!occ.dirty && !occ.reblocked_dirty);
        assert_eq!(occ.generation, gen_before.wrapping_add(1));

        // Dimension switch also wipes cached geometry cleanly.
        assert!(!occ.sync_dimension(Some("minecraft:overworld")));
        occ.vertices = Arc::new(vec![[1.0, 2.0, 3.0]; 6]);
        occ.last_center = Some(IVec3::ZERO);
        let gen_dim = occ.generation;
        assert!(!occ.sync_dimension(Some("minecraft:overworld")));
        assert_eq!(occ.vertices.len(), 6);
        assert!(occ.sync_dimension(Some("minecraft:the_nether")));
        assert!(occ.vertices.is_empty());
        assert!(occ.last_center.is_none());
        assert_eq!(occ.generation, gen_dim.wrapping_add(1));
    }
}
