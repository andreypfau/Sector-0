use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client_world::client_terrain_set::ClientTerrainSet;
use mcrs_minecraft_client_world::column_change::ColumnChange;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_render::sky::ExtractedSky;
use mcrs_minecraft_render::{CameraOrigin, FrameView, WorldPass};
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
const MAX_OCCLUDER_QUADS: usize = 32_768;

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
    block_bgl: wgpu::BindGroupLayout,
    block_vb: wgpu::Buffer,
    block_vert_count: u32,
}

#[derive(Resource, Default)]
struct LocalShadowOccluders {
    focus_relative: Vec3,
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
struct ExtractedShadowState {
    focus_relative: Vec3,
    aerial: bool,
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

    // Bounded depth span (84m for c0, 192m for c1) keeps NDC bias tight and prevents Peter-Panning.
    let half_depth = (r * 1.15).clamp(42.0, 96.0);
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
            );

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedShadowState>()
            .add_systems(ExtractSchedule, extract_shadow_state)
            .add_systems(
                Core3d,
                raster_shadow_atlas
                    .in_set(Core3dSystems::MainPass)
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
        if occluders.last_center.is_none_or(|c| {
            let range = |x: i32| ((x - radius - 1) >> 4)..=((x + radius + 1) >> 4);
            range(c.x).contains(&sx) && range(c.z).contains(&sz)
        }) {
            occluders.dirty = true;
        }
    }
}

// On overhead views let the existing 23–29 m cascade crossfade retire local
// terrain casters before the moving cache boundary. Dynamic meshes still
// render in both sun cascades and spotlights retain their local casters.
fn draw_block_tile(aerial: bool, tile: usize) -> bool {
    !aerial || tile != 1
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
    if aerial { (42, 38, 6) } else { (38, 14, 12) }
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
    time: Res<Time>,
    origin: Option<Res<CameraOrigin>>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    map: Res<ArtilleryMapState>,
    uav: Res<UavControlState>,
    world: Res<Sector0ClientWorldState>,
    mut occluders: ResMut<LocalShadowOccluders>,
) {
    if cfg.resolve().cascade_count == 0 {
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
                // Skip pure flat floor blocks whose 4 horizontal neighbors are also solid and
                // have air above (reduces vertex count by >90% while keeping all walls/obstacles!).
                let above_solid = is_solid(x, y + 1, z);
                let below_solid = is_solid(x, y - 1, z);
                let nx = is_solid(x - 1, y, z);
                let px = is_solid(x + 1, y, z);
                let nz = is_solid(x, y, z - 1);
                let pz = is_solid(x, y, z + 1);
                if nx && px && nz && pz && !above_solid && below_solid {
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

fn extract_shadow_state(main: Res<MainWorld>, mut extracted: ResMut<ExtractedShadowState>) {
    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        extracted.config = *cfg;
    }
    if let Some(occ) = main.get_resource::<LocalShadowOccluders>() {
        extracted.focus_relative = occ.focus_relative;
        extracted.aerial = occ.aerial;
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
                constant: 1,
                slope_scale: 1.0,
                clamp: 0.0,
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
                constant: 1,
                slope_scale: 1.0,
                clamp: 0.0,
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
        size: (MAX_OCCLUDER_QUADS * 6 * 12) as u64,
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
        block_bgl,
        block_vb,
        block_vert_count: 0,
    }
}

#[allow(clippy::too_many_arguments)]
fn raster_shadow_atlas(
    mut commands: Commands,
    mut extracted: ResMut<ExtractedShadowState>,
    frame_view: Option<Res<FrameView>>,
    sky: Option<Res<ExtractedSky>>,
    geo_reg: Option<Res<GpuGeoRegistry>>,
    light_cluster: Option<Res<GpuLightCluster>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    atlas_opt: Option<ResMut<ShadowAtlasGpu>>,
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
    let sun_dir = compute_sky_light_dir(sky.as_deref());

    let cam_off = extracted.focus_relative;
    let section = frame_view.camera_section;
    let c0_vp = cascade_for_section(section, cam_off, sun_dir, 32.0, SUN_CASCADE_RES);
    let c1_vp = cascade_for_section(section, cam_off, sun_dir, 128.0, SUN_CASCADE_RES);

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
        sun_splits: [32.0, 128.0, plan.cascade_count as f32, spot_count as f32],
        spot_vp: spot_vps,
        tile_uv_bounds: atlas_tile_uv_bounds(),
        focus_relative: cam_off.extend(0.0).to_array(),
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

    let geo_bg = geo_reg.as_deref().map(|reg| {
        wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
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
        })
    });

    let block_bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_shadow_block_bg"),
        layout: &atlas.block_bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &atlas.tile_uniform_buf,
                offset: 0,
                size: wgpu::BufferSize::new(std::mem::size_of::<ShadowTileUniforms>() as u64),
            }),
        }],
    });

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
            timestamp_writes: None,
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

        if atlas.block_vert_count > 0 && draw_block_tile(extracted.aerial, idx) {
            pass.set_pipeline(&atlas.block_pipeline);
            pass.set_bind_group(0, &block_bg, &[dyn_off]);
            pass.set_vertex_buffer(0, atlas.block_vb.slice(..));
            pass.draw(0..atlas.block_vert_count, 0..1);
        }

        if let (Some(reg), Some(bg)) = (geo_reg.as_deref(), geo_bg.as_ref())
            && !reg.batches.is_empty()
        {
            pass.set_pipeline(&atlas.geo_pipeline);
            pass.set_bind_group(0, bg, &[dyn_off]);
            for batch in &reg.batches {
                let Some(Some(asset)) = reg.assets.get(&batch.spec_id) else {
                    continue;
                };
                pass.set_vertex_buffer(0, asset.vertex_buffer.slice(..));
                pass.set_index_buffer(asset.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(
                    0..asset.index_count,
                    0,
                    batch.instance_index..(batch.instance_index + 1),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(shadow_focus(&origin, &map, &uav, &world).y, -24.0);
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
    fn aerial_casters_blend_out_before_the_cached_boundary() {
        let (horizontal, vertical, step_y) = caster_radii(true);
        assert!(horizontal - 8 >= 32);
        assert!(vertical - step_y >= 32);
        assert!(draw_block_tile(true, 0));
        assert!(!draw_block_tile(true, 1));
        assert!(draw_block_tile(true, 2));
        assert!(draw_block_tile(false, 1));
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
        for r in [32., 128.] {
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
