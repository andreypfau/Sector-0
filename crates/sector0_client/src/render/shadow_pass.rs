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
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;

use crate::render::config::Sector0RenderConfig;
use crate::render::geo_gbuffer::{GpuGeoRegistry, geo_vertex_layout};
use crate::render::light_cluster::{GpuLightCluster, ShadowSpotlightInput};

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
    /// Section-relative positions `[f32; 3]` (6 vertices per quad) rebuilt on dirty columns / movement.
    vertices: Vec<[f32; 3]>,
    last_center: Option<IVec3>,
    last_section: Option<IVec3>,
    generation: u64,
    dirty: bool,
}

#[derive(Resource, Default)]
struct ExtractedShadowState {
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

/// Unified Sun/Moon light direction from `mcrs` `ExtractedSky` (angled Z tilt matching Java
/// so midday vehicles and walls cast clear, readable diagonal shadows onto the ground).
#[must_use]
pub(crate) fn compute_sky_light_dir(sky: Option<&ExtractedSky>) -> Vec3 {
    if let Some(sky) = sky {
        let sun_a = sky.uniform.angles[0];
        let raw = if sun_a.is_finite() && sun_a.cos() >= -0.15 {
            Vec3::new(-sun_a.sin(), sun_a.cos(), 0.48)
        } else {
            let moon_a = sky.uniform.angles[1];
            if moon_a.is_finite() {
                Vec3::new(-moon_a.sin(), moon_a.cos(), 0.42)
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
    let dir = clamp_sun_direction(sun_dir);
    let r = if radius_m.is_finite() && radius_m > 1.0 {
        radius_m
    } else {
        32.0
    };
    let up = if dir.y.abs() > 0.96 { Vec3::Z } else { Vec3::Y };
    let base_view = Mat4::look_to_rh(Vec3::ZERO, -dir, up);
    let cam_ls = base_view.transform_point3(cam_offset);

    let world_units_per_texel = (2.0 * r) / (tile_res.max(1) as f32);
    let snapped_x = (cam_ls.x / world_units_per_texel).floor() * world_units_per_texel;
    let snapped_y = (cam_ls.y / world_units_per_texel).floor() * world_units_per_texel;
    let center_ws = base_view
        .inverse()
        .transform_point3(Vec3::new(snapped_x, snapped_y, cam_ls.z));

    // Bounded depth span (84m for c0, 192m for c1) keeps NDC bias tight and prevents Peter-Panning.
    let half_depth = (r * 1.15).clamp(42.0, 96.0);
    let eye = center_ws + dir * half_depth;
    let view = Mat4::look_at_rh(eye, center_ws, up);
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
        app.init_resource::<LocalShadowOccluders>().add_systems(
            Update,
            (
                mark_occluders_dirty.after(ClientTerrainSet::Settle),
                rebuild_local_block_occluders.after(mark_occluders_dirty),
            ),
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
    if changes.read().next().is_some() {
        occluders.dirty = true;
    }
}

fn rebuild_local_block_occluders(
    cfg: Res<Sector0RenderConfig>,
    origin: Option<Res<CameraOrigin>>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    mut occluders: ResMut<LocalShadowOccluders>,
) {
    if cfg.resolve().cascade_count == 0 {
        return;
    }
    let (Some(origin), Some(columns), Some(blocks)) = (origin, columns, blocks) else {
        return;
    };
    let cam_block = IVec3::new(
        origin.section.x * 16 + origin.offset.x.floor() as i32,
        origin.section.y * 16 + origin.offset.y.floor() as i32,
        origin.section.z * 16 + origin.offset.z.floor() as i32,
    );
    let moved_far = occluders.last_center.is_none_or(|c| {
        let d = (c - cam_block).abs();
        d.x >= 8 || d.z >= 8 || d.y >= 12
    });
    let section_changed = occluders.last_section != Some(origin.section);
    if !occluders.dirty && !moved_far && !section_changed {
        return;
    }

    occluders.vertices.clear();
    let is_solid = |x: i32, y: i32, z: i32| -> bool {
        columns.block(BlockPos::new(x, y, z)).is_ok_and(|id| {
            let flags = blocks.state(id).flags;
            !flags.contains(BlockStateFlags::IS_AIR)
                && flags.contains(BlockStateFlags::IS_SOLID_RENDER)
        })
    };

    let sec_base = origin.section * 16;
    let r_xz = 38;
    let r_y = 14;
    let mut quads = 0usize;

    // Scan top-down so elevated roofs/walls are always captured first before hitting the quad cap.
    'outer: for y in ((cam_block.y - r_y)..=(cam_block.y + r_y)).rev() {
        for z in (cam_block.z - r_xz)..=(cam_block.z + r_xz) {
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
    if let Some(occ) = main.get_resource::<LocalShadowOccluders>()
        && extracted.generation != occ.generation
    {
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

    let cam_off = Vec3::new(
        frame_view.camera_offset.x,
        frame_view.camera_offset.y,
        frame_view.camera_offset.z,
    );
    let c0_vp = build_texel_snapped_cascade_vp(cam_off, sun_dir, 32.0, SUN_CASCADE_RES);
    let c1_vp = build_texel_snapped_cascade_vp(cam_off, sun_dir, 128.0, SUN_CASCADE_RES);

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

        if atlas.block_vert_count > 0 {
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
