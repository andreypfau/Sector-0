use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::atmosphere::Sector0AtmosphereState;
use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::Mat4;
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_block::fluid_keys::Fluid;
use mcrs_minecraft_client_world::client_terrain_set::ClientTerrainSet;
use mcrs_minecraft_client_world::column_change::ColumnChange;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_render::sky::ExtractedSky;
use mcrs_minecraft_render::{CameraOrigin, DEPTH_COMPARE, FrameView, WorldPass};
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, BlockStateId, ColumnPos, LocalPos};

use crate::render::config::Sector0RenderConfig;
use crate::render::depth_copy::Sector0DepthCopy;
use crate::render::hdr_lighting::{
    ExtractedHdrEnv, Sector0HdrTarget, SurfaceFogUniforms, compute_surface_fog, run_hdr_lighting,
};
use crate::render::shadow_pass::compute_sky_light_dir;

const MAX_WATER_VERTS: usize = 65_536;
const MAX_WATER_REBUILDS_PER_FRAME: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaterQuad {
    pub x0: i32,
    pub z0: i32,
    pub x1: i32,
    pub z1: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct WaterVertex {
    pos_rel: [f32; 3],
    world_xz: [f32; 2],
    exposure: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct WaterUniforms {
    clip_from_relative: [[f32; 4]; 4],
    relative_from_clip: [[f32; 4]; 4],
    camera_offset_time: [f32; 4],
    sun_dir_day: [f32; 4],
    sky_color: [f32; 4],
    viewport: [f32; 4],
    fog: SurfaceFogUniforms,
}

/// Pure greedy exposed water-top quad extractor on a `[0..width) × [0..depth)` horizontal slice at `y`.
/// Skips submerged water (`!is_air_above`) and merges adjacent exposed water blocks into minimal quads.
#[must_use]
pub fn extract_exposed_water_quads(
    base_x: i32,
    base_z: i32,
    y: i32,
    width: usize,
    depth: usize,
    is_water: &dyn Fn(i32, i32, i32) -> bool,
    is_air_above: &dyn Fn(i32, i32, i32) -> bool,
) -> Vec<WaterQuad> {
    surface_quads(base_x, base_z, y, width, depth, &|x, y, z| {
        (is_water(x, y, z) && is_air_above(x, y + 1, z)).then_some(true)
    })
    .into_iter()
    .map(|(quad, _)| quad)
    .collect()
}

// Greedy merging must preserve the boundary of a roof above a pool.
fn surface_quads(
    base_x: i32,
    base_z: i32,
    y: i32,
    width: usize,
    depth: usize,
    surface: &dyn Fn(i32, i32, i32) -> Option<bool>,
) -> Vec<(WaterQuad, bool)> {
    let mut mask = vec![None; width * depth];
    for dz in 0..depth {
        for dx in 0..width {
            let wx = base_x + dx as i32;
            let wz = base_z + dz as i32;
            mask[dz * width + dx] = surface(wx, y, wz);
        }
    }

    let mut quads = Vec::new();
    for dz in 0..depth {
        for dx in 0..width {
            let Some(exposed) = mask[dz * width + dx] else {
                continue;
            };
            let mut w = 1usize;
            while dx + w < width && mask[dz * width + dx + w] == Some(exposed) {
                w += 1;
            }
            let mut h = 1usize;
            'grow: while dz + h < depth {
                for ix in 0..w {
                    if mask[(dz + h) * width + dx + ix] != Some(exposed) {
                        break 'grow;
                    }
                }
                h += 1;
            }
            for iz in 0..h {
                for ix in 0..w {
                    mask[(dz + iz) * width + dx + ix] = None;
                }
            }
            quads.push((
                WaterQuad {
                    x0: base_x + dx as i32,
                    z0: base_z + dz as i32,
                    x1: base_x + (dx + w) as i32,
                    z1: base_z + (dz + h) as i32,
                    y,
                },
                exposed,
            ));
        }
    }
    quads
}

#[derive(Default)]
struct WaterStateLut {
    blocks_ptr: usize,
    state_count: usize,
    is_water: Vec<bool>,
    is_air_above: Vec<bool>,
}

impl WaterStateLut {
    fn ensure(&mut self, blocks: &Blocks) {
        let ptr = Arc::as_ptr(&blocks.0) as usize;
        let count = blocks.state_count();
        if self.blocks_ptr == ptr && self.state_count == count {
            return;
        }
        let water_id = Fluid::Water.id();
        self.is_water.clear();
        self.is_air_above.clear();
        self.is_water.reserve(count);
        self.is_air_above.reserve(count);
        for id in blocks.states() {
            let st = blocks.state(id);
            let water = st.fluid.is_some_and(|f| f.fluid == water_id);
            let air_above = st.flags.contains(BlockStateFlags::IS_AIR)
                || (!water && !st.flags.contains(BlockStateFlags::IS_SOLID_RENDER));
            self.is_water.push(water);
            self.is_air_above.push(air_above);
        }
        self.blocks_ptr = ptr;
        self.state_count = count;
    }

    #[inline]
    fn is_water(&self, id: BlockStateId) -> bool {
        self.is_water.get(id.index()).copied().unwrap_or(false)
    }

    #[inline]
    fn is_air_above(&self, id: BlockStateId) -> bool {
        self.is_air_above.get(id.index()).copied().unwrap_or(false)
    }
}

#[derive(Resource, Default)]
struct WaterColumnCache {
    by_column: HashMap<ColumnPos, Vec<(WaterQuad, bool)>>,
    dirty_columns: HashSet<ColumnPos>,
    revision: u64,
    state_lut: WaterStateLut,
}

impl WaterColumnCache {
    #[must_use]
    fn revision(&self) -> u64 {
        self.revision
    }

    fn set_column_quads(&mut self, col_pos: ColumnPos, col_quads: Vec<(WaterQuad, bool)>) -> bool {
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
        self.dirty_columns.clear();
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
}

#[derive(Resource, Default)]
pub(crate) struct ExtractedWater {
    config: Sector0RenderConfig,
    quads: Vec<(WaterQuad, bool)>,
    rain_level: f32,
    time_sec: f32,
    cache_revision: u64,
    extracted_cam_chunk: Option<(i32, i32, i32)>,
    mesh_revision: u64,
}

#[derive(Resource)]
pub(crate) struct WaterGpuPipeline {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    uniform_buffer: wgpu::Buffer,
    vb: wgpu::Buffer,
}

pub struct Sector0WaterRenderPlugin;

impl Plugin for Sector0WaterRenderPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WaterColumnCache>().add_systems(
            Update,
            (
                track_dirty_water_columns.after(ClientTerrainSet::Settle),
                rebuild_dirty_water_columns.after(track_dirty_water_columns),
            ),
        );

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedWater>()
            .add_systems(ExtractSchedule, extract_water)
            .add_systems(
                Core3d,
                run_water_pass
                    .in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward)
                    .after(run_hdr_lighting)
                    .before(mcrs_minecraft_gui_render::draw_gui),
            );
    }
}

fn track_dirty_water_columns(
    mut ended: MessageReader<mcrs_minecraft_network::client::ConnectionEnded>,
    mut changes: MessageReader<ColumnChange>,
    mut cache: ResMut<WaterColumnCache>,
) {
    if ended.read().count() > 0 {
        cache.clear_all();
    }
    for ev in changes.read() {
        match ev {
            ColumnChange::Arrived(col, _) => {
                cache.dirty_columns.insert(*col);
            }
            ColumnChange::Departed(col, _) => {
                cache.remove_column_quads(col);
                cache.dirty_columns.remove(col);
            }
            ColumnChange::Filled(sec) => {
                cache.dirty_columns.insert(ColumnPos::new(sec.x, sec.z));
            }
            ColumnChange::Reblocked(pos, _) => {
                cache
                    .dirty_columns
                    .insert(ColumnPos::new(pos.x.div_euclid(16), pos.z.div_euclid(16)));
            }
            _ => {}
        }
    }
}

fn rebuild_dirty_water_columns(
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    cam_origin: Option<Res<CameraOrigin>>,
    mut cache: ResMut<WaterColumnCache>,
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
    let dirty = cache.take_dirty_budget(cam_col, MAX_WATER_REBUILDS_PER_FRAME);

    for col_pos in dirty {
        let Some(col) = columns.get(col_pos) else {
            cache.remove_column_quads(&col_pos);
            continue;
        };
        let mut col_quads = Vec::new();
        let mut surfaces = None;
        let base_x = col_pos.x * 16;
        let base_z = col_pos.z * 16;
        for (sy, sec_opt) in col.sections() {
            let Some(sec) = sec_opt else {
                continue;
            };
            let lut = &cache.state_lut;
            let has_any_water = sec.states.iter().any(|&id| lut.is_water(id));
            if !has_any_water {
                continue;
            }
            let above_sec = col.section(sy + 1);
            let tile = surfaces.get_or_insert_with(|| super::vfx_pass::rain::scan(col, &blocks));
            for ly in 0..16u8 {
                let wy = sy * 16 + i32::from(ly);
                col_quads.extend(surface_quads(base_x, base_z, wy, 16, 16, &|x, y, z| {
                    let lx = (x - base_x) as u8;
                    let lz = (z - base_z) as u8;
                    let id = sec.blocks[LocalPos::new(lx, ly, lz).index()];
                    if !lut.is_water(id) {
                        return None;
                    }
                    let air_above = if ly < 15 {
                        lut.is_air_above(sec.blocks[LocalPos::new(lx, ly + 1, lz).index()])
                    } else if let Some(above) = above_sec {
                        lut.is_air_above(above.blocks[LocalPos::new(lx, 0, lz).index()])
                    } else {
                        columns
                            .block(BlockPos::new(x, y + 1, z))
                            .is_ok_and(|above_id| lut.is_air_above(above_id))
                    };
                    if !air_above {
                        return None;
                    }
                    let idx = ((z - base_z) * 16 + x - base_x) as usize;
                    Some(
                        tile.get(idx).is_some_and(|s| {
                            s.is_some_and(|s| s.water && s.top.floor() as i32 == y)
                        }),
                    )
                }));
            }
        }
        cache.set_column_quads(col_pos, col_quads);
    }
}

fn extract_water(main: Res<MainWorld>, mut extracted: ResMut<ExtractedWater>) {
    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        extracted.config = *cfg;
    }
    extracted.rain_level = main
        .get_resource::<Sector0AtmosphereState>()
        .map_or(0., |a| a.rain_level);
    if let Some(time) = main.get_resource::<Time>() {
        extracted.time_sec = time.elapsed_secs();
    }
    if !extracted.config.resolve().enable_water_pass {
        if !extracted.quads.is_empty() {
            extracted.quads.clear();
            extracted.extracted_cam_chunk = None;
            extracted.mesh_revision = extracted.mesh_revision.wrapping_add(1);
        }
        return;
    }
    let Some(cache) = main.get_resource::<WaterColumnCache>() else {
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
    for (col, quads) in &cache.by_column {
        if (col.x - cam_sec.x).abs() <= max_chunk_dist
            && (col.z - cam_sec.z).abs() <= max_chunk_dist
        {
            extracted.quads.extend_from_slice(quads);
        }
    }
    extracted.extracted_cam_chunk = Some(window);
    extracted.cache_revision = rev;
    extracted.mesh_revision = extracted.mesh_revision.wrapping_add(1);
}

fn create_water_pipeline(device: &wgpu::Device) -> WaterGpuPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_water_surface_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/water_surface.wgsl").into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_water_bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_water_layout"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let vb_layout = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<WaterVertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 12,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32,
                offset: 20,
                shader_location: 2,
            },
        ],
    };
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_water_pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(vb_layout)],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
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
    let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_water_uniforms"),
        size: std::mem::size_of::<WaterUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let vb = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_water_vb"),
        size: (MAX_WATER_VERTS * std::mem::size_of::<WaterVertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    WaterGpuPipeline {
        pipeline,
        bgl,
        uniform_buffer,
        vb,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_water_pass(
    mut commands: Commands,
    extracted: Res<ExtractedWater>,
    hdr_env: Option<Res<ExtractedHdrEnv>>,
    frame_view: Option<Res<FrameView>>,
    sky: Option<Res<ExtractedSky>>,
    depth_copy: Option<Res<Sector0DepthCopy>>,
    hdr_target: Option<Res<Sector0HdrTarget>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipe_opt: Option<Res<WaterGpuPipeline>>,
    mut last_upload: Local<Option<(IVec3, u64, u32)>>,
    mut details: super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    let wgpu_dev = device.wgpu_device();
    if pipe_opt.is_none() {
        commands.insert_resource(create_water_pipeline(wgpu_dev));
        return;
    }
    if !extracted.config.resolve().enable_water_pass || extracted.quads.is_empty() {
        return;
    }
    let (Some(frame_view), Some(depth_copy), Some(hdr_target), Some(pipe)) =
        (frame_view, depth_copy, hdr_target, pipe_opt)
    else {
        return;
    };

    let sec_base = frame_view.camera_section * 16;
    let vert_count = if let Some((prev_sec, prev_rev, prev_verts)) = *last_upload
        && prev_sec == frame_view.camera_section
        && prev_rev == extracted.mesh_revision
    {
        prev_verts
    } else {
        let mut verts = Vec::with_capacity((extracted.quads.len() * 6).min(MAX_WATER_VERTS));
        for (q, exposed) in &extracted.quads {
            let exposure = if *exposed { 1. } else { 0. };
            if verts.len() + 6 > MAX_WATER_VERTS {
                break;
            }
            let y = (q.y - sec_base.y) as f32 + 0.88;
            let x0 = (q.x0 - sec_base.x) as f32;
            let x1 = (q.x1 - sec_base.x) as f32;
            let z0 = (q.z0 - sec_base.z) as f32;
            let z1 = (q.z1 - sec_base.z) as f32;
            let v00 = WaterVertex {
                exposure,
                pos_rel: [x0, y, z0],
                world_xz: [q.x0 as f32, q.z0 as f32],
            };
            let v10 = WaterVertex {
                exposure,
                pos_rel: [x1, y, z0],
                world_xz: [q.x1 as f32, q.z0 as f32],
            };
            let v11 = WaterVertex {
                exposure,
                pos_rel: [x1, y, z1],
                world_xz: [q.x1 as f32, q.z1 as f32],
            };
            let v01 = WaterVertex {
                exposure,
                pos_rel: [x0, y, z1],
                world_xz: [q.x0 as f32, q.z1 as f32],
            };
            verts.extend_from_slice(&[v00, v01, v11, v00, v11, v10]);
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
        let a = sky.uniform.angles[0];
        let dir = compute_sky_light_dir(Some(sky));
        let d = super::atmosphere::field_daylight(a, sky.uniform.sky_light[3]);
        let clamp_f = |v: f32, lo: f32, hi: f32, fb: f32| {
            if v.is_finite() { v.clamp(lo, hi) } else { fb }
        };
        let sky_f = clamp_f(sky.uniform.sky_light[3], 0.0, 1.0, d).powf(1.6) * (0.14 + 0.86 * d);
        (
            dir,
            d,
            [
                clamp_f(sky.uniform.sky_light[0], 0.02, 1.0, 0.42) * sky_f + 0.012,
                clamp_f(sky.uniform.sky_light[1], 0.03, 1.0, 0.64) * sky_f + 0.018,
                clamp_f(sky.uniform.sky_light[2], 0.05, 1.2, 0.92) * sky_f + 0.030,
            ],
        )
    } else {
        (compute_sky_light_dir(None), 1.0, [0.42, 0.64, 0.92])
    };

    let fog = compute_surface_fog(hdr_env.as_deref(), sky.as_deref());
    let u = WaterUniforms {
        clip_from_relative: clip_from_rel.to_cols_array_2d(),
        relative_from_clip: clip_from_rel.inverse().to_cols_array_2d(),
        camera_offset_time: [
            frame_view.camera_offset.x,
            frame_view.camera_offset.y,
            frame_view.camera_offset.z,
            extracted.time_sec,
        ],
        sun_dir_day: [sun_dir.x, sun_dir.y, sun_dir.z, day],
        sky_color: [sky_rgb[0], sky_rgb[1], sky_rgb[2], extracted.rain_level],
        viewport: [hdr_target.size.x as f32, hdr_target.size.y as f32, 0.0, 0.0],
        fog,
    };
    queue.write_buffer(&pipe.uniform_buffer, 0, bytemuck::bytes_of(&u));

    let bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_water_bg"),
        layout: &pipe.bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: pipe.uniform_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&depth_copy.view),
            },
        ],
    });

    let gpu_time = details.begin(wgpu_dev, "water");
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_water_pass"),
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
                // depth_ops: None marks attachment DEPTH_STENCIL_READ so depth_copy can also be sampled.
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
    use crate::render::config::{OpticsMode, Sector0ShaderPreset};

    #[test]
    fn test_greedy_water_merges_adjacent_exposed_surface_and_skips_submerged() {
        let is_water = |x: i32, y: i32, z: i32| {
            (0..4).contains(&x) && (0..4).contains(&z) && (y == 62 || y == 63)
        };
        let is_air_above = |_x: i32, y: i32, _z: i32| y > 63;

        // Top layer y = 63 merges cleanly into 1 quad (4x4).
        let top = extract_exposed_water_quads(0, 0, 63, 16, 16, &is_water, &is_air_above);
        assert_eq!(top.len(), 1);
        assert_eq!(
            top[0],
            WaterQuad {
                x0: 0,
                z0: 0,
                x1: 4,
                z1: 4,
                y: 63
            }
        );

        // Submerged layer y = 62 emits 0 quads.
        let submerged = extract_exposed_water_quads(0, 0, 62, 16, 16, &is_water, &is_air_above);
        assert!(submerged.is_empty());
    }

    #[test]
    fn one_pool_can_straddle_a_roof_edge() {
        let quads = surface_quads(-4, 2, 0, 8, 4, &|x, _, _| Some(x < 0));
        assert_eq!(quads.len(), 2);
        for (quad, exposed) in quads {
            assert_eq!(quad.x1 - quad.x0, 4);
            assert_eq!(quad.z1 - quad.z0, 4);
            assert_eq!(exposed, quad.x1 == 0);
        }
    }

    #[test]
    fn test_water_pass_skipped_when_off_or_flir_nvg() {
        let off = Sector0RenderConfig {
            preset: Sector0ShaderPreset::Off,
            ..Default::default()
        };
        assert!(!off.resolve().enable_water_pass);

        let flir = Sector0RenderConfig {
            preset: Sector0ShaderPreset::High,
            optics: OpticsMode::FlirWhiteHot,
            ..Default::default()
        };
        assert!(!flir.resolve().enable_water_pass);
    }

    #[test]
    fn water_cache_revision_advances_only_on_actual_mesh_change() {
        let mut cache = WaterColumnCache::default();
        let col = ColumnPos::new(-3, 4);
        assert_eq!(cache.revision(), 0);

        // No-op mutations on empty cache must not bump revision.
        assert!(!cache.set_column_quads(col, Vec::new()));
        assert!(!cache.remove_column_quads(&col));
        cache.clear_all();
        assert_eq!(cache.revision(), 0);

        let quad = (
            WaterQuad {
                x0: -48,
                z0: 64,
                x1: -32,
                z1: 80,
                y: 62,
            },
            true,
        );
        assert!(cache.set_column_quads(col, vec![quad]));
        assert_eq!(cache.revision(), 1);

        // Re-inserting identical water quads leaves revision unchanged.
        assert!(!cache.set_column_quads(col, vec![quad]));
        assert_eq!(cache.revision(), 1);

        // Changing exposure or removing column advances revision monotonically.
        assert!(cache.set_column_quads(col, vec![(quad.0, false)]));
        assert_eq!(cache.revision(), 2);
        assert!(cache.remove_column_quads(&col));
        assert_eq!(cache.revision(), 3);
        assert!(!cache.remove_column_quads(&col));
        assert_eq!(cache.revision(), 3);
    }

    #[test]
    fn water_shader_validates_with_naga_and_uniform_layout_is_16_byte_aligned() {
        use wgpu::naga::{
            front::wgsl,
            valid::{Capabilities, ValidationFlags, Validator},
        };

        assert_eq!(std::mem::size_of::<WaterUniforms>(), 272);
        assert_eq!(std::mem::size_of::<WaterUniforms>() % 16, 0);

        let src = include_str!("../shaders/water_surface.wgsl");
        let module = wgsl::parse_str(src)
            .unwrap_or_else(|e| panic!("water_surface.wgsl:\n{}", e.emit_to_string(src)));
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("water_surface.wgsl:\n{}", e.emit_to_string(src)));
        assert!(src.contains("eval_surface_fog"));
        assert!(src.contains("rim_fade"));
    }

    #[test]
    fn water_dirty_column_budget_caps_per_frame_prioritizes_nearest_and_drains() {
        let mut cache = WaterColumnCache::default();
        let cam = ColumnPos::new(-4, 8);
        for d in 0..10 {
            cache.dirty_columns.insert(ColumnPos::new(cam.x, cam.z + d));
        }

        let f1 = cache.take_dirty_budget(cam, MAX_WATER_REBUILDS_PER_FRAME);
        assert_eq!(f1.len(), MAX_WATER_REBUILDS_PER_FRAME);
        assert_eq!(
            f1,
            vec![
                ColumnPos::new(-4, 8),
                ColumnPos::new(-4, 9),
                ColumnPos::new(-4, 10),
                ColumnPos::new(-4, 11),
            ]
        );
        assert_eq!(cache.dirty_columns.len(), 6);

        let f2 = cache.take_dirty_budget(cam, MAX_WATER_REBUILDS_PER_FRAME);
        assert_eq!(f2.len(), MAX_WATER_REBUILDS_PER_FRAME);
        assert_eq!(
            f2,
            vec![
                ColumnPos::new(-4, 12),
                ColumnPos::new(-4, 13),
                ColumnPos::new(-4, 14),
                ColumnPos::new(-4, 15),
            ]
        );
        assert_eq!(cache.dirty_columns.len(), 2);

        let f3 = cache.take_dirty_budget(cam, MAX_WATER_REBUILDS_PER_FRAME);
        assert_eq!(
            f3,
            vec![ColumnPos::new(-4, 16), ColumnPos::new(-4, 17)]
        );
        assert!(cache.dirty_columns.is_empty());
    }
}
