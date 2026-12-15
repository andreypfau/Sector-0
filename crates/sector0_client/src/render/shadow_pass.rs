use std::collections::HashMap;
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
use mcrs_minecraft_client_world::player_view::RequestedViewDistance;
use mcrs_minecraft_dimension_environment::environment::WeatherLevel;
use mcrs_minecraft_environment::{AdvanceTime, ClockTime, ClockTimeMarkers, Easing, WorldClocks};
use mcrs_minecraft_render::sky::{ExtractedSky, SkyEffects};
use mcrs_minecraft_render::{CameraOrigin, FrameView, RenderDistance, WorldFog, WorldPass};
use mcrs_voxel::{ColumnPos, LocalPos};

use crate::protocol_bridge::Sector0ClientWorldState;
use crate::render::config::Sector0RenderConfig;
use crate::render::geo_gbuffer::{GpuGeoRegistry, geo_vertex_layout};
use crate::render::light_cluster::{GpuLightCluster, ShadowSpotlightInput};
use crate::tactical::artillery::ArtilleryMapState;
use crate::tactical::uav::{UavControlState, active_uav_telemetry};

pub const SHADOW_ATLAS_WIDTH: u32 = 2048;
pub const SHADOW_ATLAS_HEIGHT: u32 = 1536;
pub const SUN_CASCADE_RES: u32 = 1024;
pub const SPOT_TILE_RES: u32 = 512;
pub const MAX_SHADOW_TILES: usize = 6; // 2 Sun CSM + 4 Spotlights
const MAX_OCCLUDER_QUADS: usize = 65_536;
const MAX_SKYLINE_QUADS: usize = 98_304;
const SKYLINE_VERT_START: u32 = (MAX_OCCLUDER_QUADS * 6) as u32;
const SKYLINE_COLUMNS_PER_FRAME: usize = 24;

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
    pub sun_vp: [[[f32; 4]; 4]; 2],
    /// x = cascade0 radius, y = cascade1 radius, z = cascade_count, w = spot_count
    pub sun_splits: [f32; 4],
    pub spot_vp: [[[f32; 4]; 4]; 4],
    /// [u_min, v_min, u_max, v_max] guarded 1 texel inward per tile (0..2 sun, 2..6 spots)
    pub tile_uv_bounds: [[f32; 4]; 6],
    /// xyz = clamped sun_dir, w = enabled (0/1)
    pub sun_dir_enabled: [f32; 4],
    pub focus_relative: [f32; 4],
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
}

#[derive(Resource, Default)]
struct LocalShadowOccluders {
    focus_relative: Vec3,
    radii: [f32; 2],
    skyline: SkylineCache,
    aerial: bool,
    flight_ground: Option<(u32, f32)>,
    flight_offset: Vec3,
    /// Section-relative positions `[f32; 3]` (6 vertices per quad) rebuilt on dirty columns / movement.
    vertices: Vec<[f32; 3]>,
    last_center: Option<IVec3>,
    last_section: Option<IVec3>,
    generation: u64,
    dirty: bool,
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
    radii: [f32; 2],
    skyline_generation: u64,
    skyline_coverage: f32,
    skyline_update: Option<Arc<Vec<[f32; 3]>>>,
    config: Sector0RenderConfig,
    occluder_verts: Vec<[f32; 3]>,
    generation: u64,
    occluders_updated: bool,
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
/// to prevent PCF cross-tile bleed inside the `2048×1536` atlas.
#[must_use]
pub fn atlas_tile_uv_bounds() -> [[f32; 4]; 6] {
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
        rect(0, 0, SUN_CASCADE_RES, SUN_CASCADE_RES),
        rect(SUN_CASCADE_RES, 0, SUN_CASCADE_RES, SUN_CASCADE_RES),
        rect(0, SUN_CASCADE_RES, SPOT_TILE_RES, SPOT_TILE_RES),
        rect(SPOT_TILE_RES, SUN_CASCADE_RES, SPOT_TILE_RES, SPOT_TILE_RES),
        rect(
            SPOT_TILE_RES * 2,
            SUN_CASCADE_RES,
            SPOT_TILE_RES,
            SPOT_TILE_RES,
        ),
        rect(
            SPOT_TILE_RES * 3,
            SUN_CASCADE_RES,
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
    mut changes: MessageReader<ColumnChange>,
    mut occluders: ResMut<LocalShadowOccluders>,
) {
    let (radius, _, _) = caster_radii(occluders.aerial);
    for change in changes.read() {
        let (sx, sz) = match change {
            ColumnChange::Arrived(p, _) | ColumnChange::Departed(p, _) => (p.x, p.z),
            ColumnChange::Filled(p) => (p.0.x, p.0.z),
            ColumnChange::Reblocked(p, _) => (p.x >> 4, p.z >> 4),
            ColumnChange::Relit(..) | ColumnChange::Signed(..) => continue,
        };
        // Distant streaming columns cannot change a face in this local mesh.
        occluders.skyline.invalidate(IVec2::new(sx, sz));
        if occluders.last_center.is_none_or(|c| {
            let range = |x: i32| ((x - radius - 1) >> 4)..=((x + radius + 1) >> 4);
            range(c.x).contains(&sx) && range(c.z).contains(&sz)
        }) {
            occluders.dirty = true;
        }
    }
}

fn cascade_radii(view_chunks: u8, count: u32) -> [f32; 2] {
    // At 256 m the fixed 1024 px outer tile still resolves two texels per block.
    // Give the detailed near cascade 56 m reach (~42-52 m crisp 3D shadows) to avoid close pop-in.
    let outer = f32::from(view_chunks.clamp(2, 16)) * 16.;
    [if count == 1 { outer.min(96.) } else { outer.min(56.) }, outer]
}

fn draw_far_tile(cascades: u32, tile: usize) -> bool {
    cascades != 0 && tile + 1 == cascades as usize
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

fn append_skyline_row<const N: usize>(
    quads: &mut Vec<SkylineQuad>,
    start: IVec2,
    mut prev: Surface,
    cells: [Surface; N],
) {
    let mut roof = None;
    for (offset, cell) in cells.into_iter().chain([None]).enumerate() {
        let x = start.x + offset as i32;
        let z = start.y;
        if let (Some((a, _)), Some((b, _))) = (prev, cell)
            && a != b
        {
            quads.push(SkylineQuad {
                a: IVec3::new(x, a.min(b), z),
                b: IVec3::new(x, a.max(b), z + 1),
            });
        }
        if let Some((x0, y)) = roof
            && cell != Some((y, true))
        {
            quads.push(SkylineQuad {
                a: IVec3::new(x0, y, z),
                b: IVec3::new(x, y, z + 1),
            });
            roof = None;
        }
        if let Some((y, true)) = cell {
            roof.get_or_insert((x, y));
        }
        prev = cell;
    }
}

fn skyline_column(pos: IVec2, columns: &ColumnStore, blocks: &Blocks) -> Vec<SkylineQuad> {
    let mut quads = Vec::new();
    let Some(column) = columns.get(ColumnPos::new(pos.x, pos.y)) else {
        return quads;
    };
    let west = columns.get(ColumnPos::new(pos.x - 1, pos.y));
    let north = columns.get(ColumnPos::new(pos.x, pos.y - 1));
    let surface =
        |col: &mcrs_minecraft_client_world::column::Column, x: u8, z: u8, top: i32, bottom: i32| {
            for sy in (bottom..=top).rev() {
                let Some(section) = col.section(sy) else {
                    continue;
                };
                for y in (0..16).rev() {
                    let Some(&id) = section.blocks.get(LocalPos::new(x, y, z).index()) else {
                        continue;
                    };
                    let flags = blocks.state(id).flags;
                    if flags.contains(BlockStateFlags::IS_AIR) {
                        continue;
                    }
                    let solid = flags.contains(BlockStateFlags::IS_SOLID_RENDER);
                    let leaves = !solid
                        && blocks
                            .owner(id)
                            .is_some_and(|b| b.identifier.as_str().ends_with("_leaves"));
                    if !solid && !leaves {
                        continue;
                    }
                    let top = sy * 16 + i32::from(y) + 1;
                    let below = top - 4;
                    let cover = leaves
                        || col
                            .section(below >> 4)
                            .and_then(|s| s.blocks.get(LocalPos::new(x, below as u8, z).index()))
                            .is_none_or(|&b| {
                                blocks.state(b).flags.contains(BlockStateFlags::IS_AIR)
                            });
                    return Some((top, cover));
                }
            }
            None
        };
    let bounds = |col: &mcrs_minecraft_client_world::column::Column| {
        let mut ys = col.sections().filter_map(|(sy, sec)| sec.map(|_| sy));
        let bottom = ys.next()?;
        Some((ys.last().unwrap_or(bottom), bottom))
    };
    let Some((top, bottom)) = bounds(column) else {
        return quads;
    };
    let west = west.and_then(|col| bounds(col).map(|(top, bottom)| (col, top, bottom)));
    let north = north.and_then(|col| bounds(col).map(|(top, bottom)| (col, top, bottom)));
    let mut prev_row: [Option<(i32, bool)>; 16] =
        std::array::from_fn(|x| north.and_then(|(col, t, b)| surface(col, x as u8, 15, t, b)));
    for z in 0..16 {
        let prev = west.and_then(|(col, top, bottom)| surface(col, 15, z, top, bottom));
        let cells = std::array::from_fn::<_, 16, _>(|x| surface(column, x as u8, z, top, bottom));
        append_skyline_row(&mut quads, pos * 16 + IVec2::Y * i32::from(z), prev, cells);
        // Emit Z-axis vertical wall skirts between adjacent north/south height steps so distant
        // structures cast solid shadows under both N/S and E/W sun angles.
        let wz = pos.y * 16 + i32::from(z);
        for x in 0..16usize {
            if let (Some((a, _)), Some((b, _))) = (prev_row[x], cells[x])
                && a != b
            {
                let wx = pos.x * 16 + x as i32;
                quads.push(SkylineQuad {
                    a: IVec3::new(wx, a.min(b), wz),
                    b: IVec3::new(wx + 1, a.max(b), wz),
                });
            }
        }
        prev_row = cells;
    }
    quads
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

    fn update(
        &mut self,
        focus: IVec3,
        radius: f32,
        section: IVec3,
        columns: &ColumnStore,
        blocks: &Blocks,
    ) {
        let center = IVec2::new(focus.x >> 4, focus.z >> 4);
        let chunks = (radius / 16.).ceil() as i32 + 2;
        self.recenter(center, chunks);
        let rebase = self.section != Some(section);
        if !self.pending && !rebase {
            return;
        }
        if self.pending {
            let mut budget = SKYLINE_COLUMNS_PER_FRAME;
            self.pending = false;
            for &p in &self.order {
                if let std::collections::hash_map::Entry::Vacant(slot) = self.columns.entry(p) {
                    if budget == 0 {
                        self.pending = true;
                        break;
                    }
                    slot.insert(skyline_column(p, columns, blocks));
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
        self.rebuild_vertices(center, section, radius, MAX_SKYLINE_QUADS);
    }

    fn rebuild_vertices(&mut self, center: IVec2, section: IVec3, radius: f32, max_quads: usize) {
        let vertices = Arc::make_mut(&mut self.vertices);
        vertices.clear();
        self.coverage = radius;
        let base = section * 16;
        for &p in &self.order {
            let Some(quads) = self.columns.get(&p) else {
                continue;
            };
            if vertices.len() / 6 + quads.len() > max_quads {
                // Never cut through a column. Fade before the first omitted
                // chunk, allowing for movement anywhere in the focus chunk.
                let distance = (p - center).as_vec2().length() - std::f32::consts::SQRT_2;
                self.coverage = (distance * 16.).clamp(32., radius);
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
        for [x, y, z] in &mut self.vertices {
            *x += delta.x;
            *y += delta.y;
            *z += delta.z;
        }
        self.generation = self.generation.wrapping_add(1);
    }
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
    let cascades = cfg.resolve().cascade_count;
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
    occluders.focus_relative = focus;
    let (r_xz, r_y, step_y) = caster_radii(aerial);
    let cam_block = origin.section * 16 + IVec3::from_array(focus.floor().as_ivec3().to_array());
    let radii = cascade_radii(distance.as_deref().map_or(16, |d| d.0), cascades);
    occluders.radii = radii;
    let outer = if cascades == 1 { radii[0] } else { radii[1] };
    occluders
        .skyline
        .update(cam_block, outer, origin.section, &columns, &blocks);
    let moved_far = occluders.last_center.is_none_or(|c| {
        let d = (c - cam_block).abs();
        d.x >= 8 || d.z >= 8 || d.y >= step_y
    });
    if !occluders.dirty && !moved_far && occluders.last_section.is_some() {
        occluders.rebase(origin.section);
        return;
    }

    occluders.vertices.clear();
    // One padded occupancy volume per rebuild. Read contiguous rows from
    // resident sections once instead of looking up six neighbours per face.
    let pad = IVec3::new(r_xz + 1, r_y + 1, r_xz + 1);
    let lo = cam_block - pad;
    let hi = cam_block + pad;
    let width = hi.x - lo.x + 1;
    let index = |x, y, z| (((y - lo.y) * width + (z - lo.z)) * width + (x - lo.x)) as usize;
    let mut solid = vec![false; index(hi.x, hi.y, hi.z) + 1];
    // The tall aerial cache often covers many empty rows. Visit only rows
    // containing casters, without changing the order or the padded neighbours.
    let mut occupied_rows = vec![false; solid.len() / width as usize];
    for sz in (lo.z >> 4)..=(hi.z >> 4) {
        for sx in (lo.x >> 4)..=(hi.x >> 4) {
            let Some(col) = columns.get(ColumnPos::new(sx, sz)) else {
                continue;
            };
            let x0 = lo.x.max(sx * 16);
            let count = (hi.x.min(sx * 16 + 15) - x0 + 1) as usize;
            for y in lo.y..=hi.y {
                let Some(section) = col.section(y >> 4) else {
                    continue;
                };
                for z in lo.z.max(sz * 16)..=hi.z.min(sz * 16 + 15) {
                    let src = LocalPos::new(x0 as u8, y as u8, z as u8).index();
                    let dst = index(x0, y, z);
                    let mut occupied = false;
                    for (v, &id) in solid[dst..dst + count]
                        .iter_mut()
                        .zip(&section.blocks[src..src + count])
                    {
                        let flags = blocks.state(id).flags;
                        // Cutout leaf blocks are absent from IS_SOLID_RENDER.
                        // Their exterior is sufficient for stable canopy shadows.
                        *v = !flags.contains(BlockStateFlags::IS_AIR)
                            && (flags.contains(BlockStateFlags::IS_SOLID_RENDER)
                                || blocks
                                    .owner(id)
                                    .is_some_and(|b| b.identifier.as_str().ends_with("_leaves")));
                        occupied |= *v;
                    }
                    if occupied && let Some(row) = occupied_rows.get_mut(dst / width as usize) {
                        *row = true;
                    }
                }
            }
        }
    }
    let is_solid = |x, y, z| solid[index(x, y, z)];

    let sec_base = origin.section * 16;
    let mut quads = 0usize;

    // Scan top-down so elevated roofs/walls are always captured first before hitting the quad cap.
    'outer: for y in ((cam_block.y - r_y)..=(cam_block.y + r_y)).rev() {
        for z in (cam_block.z - r_xz)..=(cam_block.z + r_xz) {
            if occupied_rows.get(index(lo.x, y, z) / width as usize) == Some(&false) {
                continue;
            }
            for x in (cam_block.x - r_xz)..=(cam_block.x + r_xz) {
                if !is_solid(x, y, z) {
                    continue;
                }
                // Skip interior flat floor blocks only when none of their 4 horizontal neighbors
                // rises into a wall above — keeping the 1-block floor collar at every wall base
                // eliminates PCF bright-seam light leaks along wall-floor intersections.
                let above_solid = is_solid(x, y + 1, z);
                let below_solid = is_solid(x, y - 1, z);
                let nx = is_solid(x - 1, y, z);
                let px = is_solid(x + 1, y, z);
                let nz = is_solid(x, y, z - 1);
                let pz = is_solid(x, y, z + 1);
                let adj_wall_above = is_solid(x - 1, y + 1, z)
                    || is_solid(x + 1, y + 1, z)
                    || is_solid(x, y + 1, z - 1)
                    || is_solid(x, y + 1, z + 1);
                if nx && px && nz && pz && !above_solid && below_solid && !adj_wall_above {
                    continue;
                }
                let rx = (x - sec_base.x) as f32;
                let ry = (y - sec_base.y) as f32;
                let rz = (z - sec_base.z) as f32;
                let mut push_quad = |a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3]| {
                    occluders.vertices.extend_from_slice(&[a, b, c, a, c, d]);
                    quads += 1;
                };
                if !above_solid {
                    push_quad(
                        [rx, ry + 1.0, rz],
                        [rx, ry + 1.0, rz + 1.0],
                        [rx + 1.0, ry + 1.0, rz + 1.0],
                        [rx + 1.0, ry + 1.0, rz],
                    );
                }
                if !below_solid {
                    push_quad(
                        [rx, ry, rz + 1.0],
                        [rx, ry, rz],
                        [rx + 1.0, ry, rz],
                        [rx + 1.0, ry, rz + 1.0],
                    );
                }
                if !nx {
                    push_quad(
                        [rx, ry, rz],
                        [rx, ry, rz + 1.0],
                        [rx, ry + 1.0, rz + 1.0],
                        [rx, ry + 1.0, rz],
                    );
                }
                if !px {
                    push_quad(
                        [rx + 1.0, ry, rz + 1.0],
                        [rx + 1.0, ry, rz],
                        [rx + 1.0, ry + 1.0, rz],
                        [rx + 1.0, ry + 1.0, rz + 1.0],
                    );
                }
                if !nz {
                    push_quad(
                        [rx + 1.0, ry, rz],
                        [rx, ry, rz],
                        [rx, ry + 1.0, rz],
                        [rx + 1.0, ry + 1.0, rz],
                    );
                }
                if !pz {
                    push_quad(
                        [rx, ry, rz + 1.0],
                        [rx + 1.0, ry, rz + 1.0],
                        [rx + 1.0, ry + 1.0, rz + 1.0],
                        [rx, ry + 1.0, rz + 1.0],
                    );
                }
                if quads >= MAX_OCCLUDER_QUADS {
                    break 'outer;
                }
            }
        }
    }

    occluders.last_center = Some(cam_block);
    occluders.last_section = Some(origin.section);
    occluders.generation = occluders.generation.wrapping_add(1);
    occluders.dirty = false;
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
        if extracted.generation == occ.generation {
            return;
        }
        extracted.occluder_verts = occ.vertices.clone();
        extracted.generation = occ.generation;
        extracted.occluders_updated = true;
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
                slope_scale: 0.35,
                clamp: 0.0004,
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
                slope_scale: 0.35,
                clamp: 0.0004,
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
        size: ((MAX_OCCLUDER_QUADS + MAX_SKYLINE_QUADS) * 6 * 12) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let uniforms = ShadowAtlasUniforms {
        sun_vp: [Mat4::IDENTITY.to_cols_array_2d(); 2],
        sun_splits: [32.0, 128.0, 0.0, 0.0],
        spot_vp: [Mat4::IDENTITY.to_cols_array_2d(); 4],
        tile_uv_bounds: atlas_tile_uv_bounds(),
        sun_dir_enabled: [0.45, 0.82, 0.35, 0.0],
        focus_relative: [0.0; 4],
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
    // Follow the interpolated sky direction continuously so shadows never freeze and jump by 0.2 deg.
    let sun_dir = compute_sky_light_dir(sky.as_deref());

    let cam_off = extracted.focus_relative;
    let section = frame_view.camera_section;
    let [near, far] = extracted.radii.map(|r| r.max(32.));
    let c0_vp = cascade_for_section(section, cam_off, sun_dir, near, SUN_CASCADE_RES);
    let c1_vp = cascade_for_section(section, cam_off, sun_dir, far, SUN_CASCADE_RES);

    let spots: &[ShadowSpotlightInput] = light_cluster
        .as_deref()
        .map_or(&[], |c| c.selected_spotlights.as_slice());
    let spot_count = spots.len().min(plan.max_spotlight_shadows as usize).min(4);

    let mut spot_vps = [Mat4::IDENTITY.to_cols_array_2d(); 4];
    for (i, s) in spots.iter().take(spot_count).enumerate() {
        spot_vps[i] = build_spotlight_vp(s.pos_rel, s.dir, s.cos_outer, s.range).to_cols_array_2d();
    }

    let enabled = plan.use_hdr_pipeline && (plan.cascade_count > 0 || spot_count > 0);
    atlas.uniforms = ShadowAtlasUniforms {
        sun_vp: [c0_vp.to_cols_array_2d(), c1_vp.to_cols_array_2d()],
        sun_splits: [near, far, plan.cascade_count as f32, spot_count as f32],
        spot_vp: spot_vps,
        tile_uv_bounds: atlas_tile_uv_bounds(),
        focus_relative: cam_off
            .extend(extracted.skyline_coverage.max(32.))
            .to_array(),
        sun_dir_enabled: [
            sun_dir.x,
            sun_dir.y,
            sun_dir.z,
            if enabled { 1.0 } else { 0.0 },
        ],
    };
    queue.write_buffer(
        &atlas.uniform_buffer,
        0,
        bytemuck::bytes_of(&atlas.uniforms),
    );

    if shadow_trace_enabled() {
        *trace_tick = trace_tick.wrapping_add(1);
        if *trace_tick % 120 == 1 || extracted.skyline_update.is_some() {
            tracing::warn!(
                ?section, ?cam_off, ?sun_dir, enabled,
                day_clock = ?extracted.day_clock,
                sun_angle = ?sky.as_deref().map(|s| s.uniform.angles[0]),
                splits = ?atlas.uniforms.sun_splits,
                local_verts = extracted.occluder_verts.len(),
                far_verts = extracted.skyline_update.as_ref().map_or(atlas.skyline_vert_count, |v| v.len() as u32),
                first = ?extracted.skyline_update.as_ref().and_then(|v| v.first()),
                coverage = extracted.skyline_coverage,
                generation = extracted.skyline_generation,
                "shadow atlas"
            );
        }
    }

    if !enabled {
        return;
    }

    if extracted.occluders_updated {
        let count = extracted.occluder_verts.len().min(MAX_OCCLUDER_QUADS * 6);
        if count > 0 {
            queue.write_buffer(
                &atlas.block_vb,
                0,
                bytemuck::cast_slice(&extracted.occluder_verts[..count]),
            );
        }
        atlas.block_vert_count = count as u32;
        extracted.occluders_updated = false;
    }
    if let Some(vertices) = extracted.skyline_update.take() {
        atlas.skyline_vert_count = vertices.len() as u32;
        if !vertices.is_empty() {
            queue.write_buffer(
                &atlas.block_vb,
                u64::from(SKYLINE_VERT_START) * 12,
                bytemuck::cast_slice(vertices.as_slice()),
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
            active: plan.cascade_count >= 1,
        },
        TileConfig {
            vx: SUN_CASCADE_RES as f32,
            vy: 0.0,
            vw: SUN_CASCADE_RES as f32,
            vh: SUN_CASCADE_RES as f32,
            vp: atlas.uniforms.sun_vp[1],
            exclude: NO_EXCLUDED_CASTER,
            active: plan.cascade_count >= 2,
        },
        TileConfig {
            vx: 0.0,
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
            vx: SPOT_TILE_RES as f32,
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
            vx: (SPOT_TILE_RES * 2) as f32,
            vy: SUN_CASCADE_RES as f32,
            vw: SPOT_TILE_RES as f32,
            vh: SPOT_TILE_RES as f32,
            vp: spot_vps[2],
            exclude: spots
                .get(2)
                .map_or(NO_EXCLUDED_CASTER, |s| s.exclude_caster_id),
            active: spot_count >= 3,
        },
        TileConfig {
            vx: (SPOT_TILE_RES * 3) as f32,
            vy: SUN_CASCADE_RES as f32,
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

        let far_tile = draw_far_tile(plan.cascade_count, idx) && atlas.skyline_vert_count > 0;
        // Keep the 38 m local mesh edge out of the outer sun tile. The
        // single-cascade preset still needs nearby geometry for overhangs.
        let local_tile = idx != 1 && atlas.block_vert_count > 0;
        if local_tile || far_tile {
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
        }

        // Alpha-tested leaf tufts only resolve in the near cascade C0; skip in 256m C1 & spotlights.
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
            vertices: vec![[0., 15., 16.], [1., 16., 15.]],
            ..Default::default()
        };
        let before = mesh.vertices.clone();
        mesh.rebase(next);
        assert_eq!(mesh.vertices, vec![[16., -1., 0.], [17., 0., -1.]]);
        assert_eq!(mesh.last_center, Some(IVec3::new(14, -48, 0)));
        assert_eq!(mesh.generation, 1);
        mesh.rebase(next);
        assert_eq!(mesh.generation, 1);
        mesh.rebase(old);
        assert_eq!(mesh.vertices, before);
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
        assert!(draw_far_tile(2, 1));
        assert!(draw_far_tile(1, 0));
        assert!(!draw_far_tile(2, 0));
        assert!(!draw_far_tile(2, 2));
        assert_eq!(cascade_radii(50, 2), [56., 256.]);
        assert_eq!(cascade_radii(6, 2), [56., 96.]);
        assert_eq!(cascade_radii(50, 1)[0], 96.);
    }

    #[test]
    fn shadow_far_mesh_keeps_roofs_and_both_sides_of_a_chunk_edge() {
        let mut quads = Vec::new();
        let high = Some((70, true));
        let ground = Some((64, false));
        append_skyline_row(
            &mut quads,
            IVec2::new(-16, 8),
            ground,
            [high, high, ground, ground],
        );
        let mut vertices = Vec::new();
        for quad in &quads {
            quad.append_vertices(&mut vertices, IVec3::new(-16, 64, 0));
        }
        assert_eq!(vertices.len(), 18, "two walls and one merged roof");
        assert!(vertices.contains(&[0., 0., 8.]));
        assert!(vertices.contains(&[2., 6., 9.]));
        quads.clear();
        append_skyline_row(&mut quads, IVec2::ZERO, None, [ground; 16]);
        assert!(
            quads.is_empty(),
            "flat terrain and unloaded neighbours must not cast walls"
        );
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
        cache.rebuild_vertices(IVec2::ZERO, IVec3::ZERO, 256., 3);
        assert_eq!(cache.vertices.len(), 12);
        assert!((120.0..144.0).contains(&cache.coverage));
        cache.rebuild_vertices(IVec2::ZERO, IVec3::ZERO, 256., 4);
        assert_eq!(cache.coverage, 256.);
        assert_eq!(cache.vertices.len(), 24);
    }

    #[test]
    fn shadow_far_depth_covers_the_fade_band_even_at_sunset() {
        let sun = clamp_sun_direction(Vec3::new(1., 0.16, 0.));
        let vp = build_texel_snapped_cascade_vp(Vec3::ZERO, sun, 256., SUN_CASCADE_RES);
        for x in [-230., 230.] {
            let ndc = vp.transform_point3(Vec3::new(x, 0., 0.));
            assert!((0.0..1.0).contains(&ndc.z), "{ndc:?}");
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
        let bounds = atlas_tile_uv_bounds();
        let eps_u = 0.9 / SHADOW_ATLAS_WIDTH as f32;
        let eps_v = 0.9 / SHADOW_ATLAS_HEIGHT as f32;
        // Cascade 0 [0..0.5, 0..2/3] vs Cascade 1 [0.5..1.0, 0..2/3]
        assert!(bounds[0][0] >= eps_u);
        assert!(bounds[0][2] <= 0.5 - eps_u);
        assert!(bounds[1][0] >= 0.5 + eps_u);
        assert!(bounds[1][2] <= 1.0 - eps_u);
        // Spotlights live strictly below y = 1024/1536
        let split_v = SUN_CASCADE_RES as f32 / SHADOW_ATLAS_HEIGHT as f32;
        assert!(bounds[0][3] <= split_v - eps_v);
        for b in &bounds[2..6] {
            assert!(b[1] >= split_v + eps_v);
            assert!(b[3] <= 1.0 - eps_v);
        }
    }
}
