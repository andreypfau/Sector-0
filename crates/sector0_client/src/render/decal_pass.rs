use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec3};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client_world::client_terrain_set::ClientTerrainSet;
use mcrs_minecraft_client_world::column_change::ColumnChange;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_render::{DeferredFrame, FrameView, WorldPass};
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;

use crate::render::config::Sector0RenderConfig;
use crate::render::depth_copy::Sector0DepthCopy;
use crate::render::hdr_lighting::{Sector0HdrTarget, run_hdr_lighting};
use crate::render::water_pass::run_water_pass;

pub const MAX_DECALS: usize = 2048;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecalKind {
    TrackMark = 0,
    ScorchCrater = 1,
    BulletHole = 2,
    BloodDecal = 3,
    ArmorHitDecal = 4,
}

#[derive(Clone, Debug)]
pub struct DecalEntry {
    pub pos_world: [f64; 3],
    pub yaw_rad: f32,
    /// Unit surface normal (`[0, 1, 0]` for ground, wall/armor normal for vertical surfaces).
    pub normal: [f32; 3],
    pub half_extents: [f32; 3],
    pub kind: DecalKind,
    pub color: [f32; 3],
    pub alpha: f32,
    pub seed: f32,
    /// Optional supporting voxel block below a ground decal; pruned automatically if blasted away.
    pub support_block: Option<IVec3>,
}

#[derive(Resource, Default, Debug)]
pub struct Sector0DecalStore {
    pub decals: Vec<DecalEntry>,
    next_slot: usize,
}

impl Sector0DecalStore {
    pub fn push(&mut self, entry: DecalEntry) {
        if !entry.pos_world.iter().all(|v| v.is_finite())
            || !entry
                .half_extents
                .iter()
                .all(|v| v.is_finite() && *v > 0.01)
            || !entry.alpha.is_finite()
            || !entry.yaw_rad.is_finite()
            || !entry.seed.is_finite()
            || !entry.color.iter().all(|v| v.is_finite())
        {
            return;
        }
        if self.decals.len() < MAX_DECALS {
            self.decals.push(entry);
        } else {
            let idx = self.next_slot % MAX_DECALS;
            self.decals[idx] = entry;
            self.next_slot = self.next_slot.wrapping_add(1);
        }
    }

    pub fn push_scorch(&mut self, pos_world: [f64; 3], radius: f32) {
        let r = radius.clamp(0.4, 8.0);
        let support = IVec3::new(
            pos_world[0].floor() as i32,
            (pos_world[1] - 0.5).floor() as i32,
            pos_world[2].floor() as i32,
        );
        self.push(DecalEntry {
            pos_world,
            yaw_rad: (pos_world[0] * 1.7 + pos_world[2] * 3.1) as f32,
            normal: [0.0, 1.0, 0.0],
            half_extents: [r, 0.65, r],
            kind: DecalKind::ScorchCrater,
            color: [0.025, 0.022, 0.020],
            alpha: 0.85,
            seed: (self.decals.len() as f32) * 0.37,
            support_block: Some(support),
        });
    }

    /// Re-checks live voxel support so ground decals never float over craters.
    pub fn prune_unsupported(&mut self, is_solid: impl Fn(IVec3) -> bool) {
        self.decals
            .retain(|d| d.support_block.is_none_or(&is_solid));
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DecalFrameUniforms {
    clip_from_relative: [[f32; 4]; 4],
    relative_from_clip: [[f32; 4]; 4],
    viewport: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DecalInstanceGpu {
    model_from_local: [[f32; 4]; 4],
    inv_model: [[f32; 4]; 4],
    color_alpha: [f32; 4],
    meta: [f32; 4],
}

#[derive(Resource, Default)]
struct ExtractedDecals {
    config: Sector0RenderConfig,
    decals: Vec<DecalEntry>,
}

#[derive(Resource)]
struct DecalGpuPipeline {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    uniform_buf: wgpu::Buffer,
    instances_buf: wgpu::Buffer,
    cube_vb: wgpu::Buffer,
    cube_ib: wgpu::Buffer,
    index_count: u32,
}

pub struct Sector0DecalPassPlugin;

impl Plugin for Sector0DecalPassPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Sector0DecalStore>().add_systems(
            Update,
            prune_decals_on_chunk_change.after(ClientTerrainSet::Settle),
        );

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedDecals>()
            .add_systems(ExtractSchedule, extract_decals)
            .add_systems(
                Core3d,
                run_decal_pass
                    .in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward)
                    .after(run_hdr_lighting)
                    .before(run_water_pass)
                    .before(mcrs_minecraft_gui_render::draw_gui),
            );
    }
}

fn prune_decals_on_chunk_change(
    mut changes: MessageReader<ColumnChange>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    mut store: ResMut<Sector0DecalStore>,
) {
    if changes.read().next().is_none() || store.decals.is_empty() {
        return;
    }
    let (Some(columns), Some(blocks)) = (columns, blocks) else {
        return;
    };
    store.prune_unsupported(|b| {
        columns.block(BlockPos::new(b.x, b.y, b.z)).is_ok_and(|id| {
            let flags = blocks.state(id).flags;
            !flags.contains(BlockStateFlags::IS_AIR)
                && (flags.contains(BlockStateFlags::IS_SOLID_RENDER)
                    || !blocks.shape(blocks.state(id).collision_shape).is_empty())
        })
    });
}

fn extract_decals(main: Res<MainWorld>, mut extracted: ResMut<ExtractedDecals>) {
    extracted.decals.clear();
    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        extracted.config = *cfg;
    }
    if let Some(store) = main.get_resource::<Sector0DecalStore>() {
        extracted.decals.extend(store.decals.iter().cloned());
    }
}

fn create_decal_pipeline(device: &wgpu::Device, queue: &wgpu::Queue) -> DecalGpuPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_decal_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/decal.wgsl").into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_decal_bgl"),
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
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_decal_layout"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let vb_layout = wgpu::VertexBufferLayout {
        array_stride: 12,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        }],
    };
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_decal_pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(vb_layout)],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: Some(wgpu::Face::Front),
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: Sector0HdrTarget::FORMAT,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    let verts: [[f32; 3]; 8] = [
        [-0.5, -0.5, -0.5],
        [0.5, -0.5, -0.5],
        [0.5, 0.5, -0.5],
        [-0.5, 0.5, -0.5],
        [-0.5, -0.5, 0.5],
        [0.5, -0.5, 0.5],
        [0.5, 0.5, 0.5],
        [-0.5, 0.5, 0.5],
    ];
    let indices: [u16; 36] = [
        0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 2, 3, 7, 2, 7, 6, 0, 4, 7, 0, 7, 3,
        1, 2, 6, 1, 6, 5,
    ];
    let cube_vb = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_decal_cube_vb"),
        size: std::mem::size_of_val(&verts) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&cube_vb, 0, bytemuck::cast_slice(&verts));
    let cube_ib = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_decal_cube_ib"),
        size: std::mem::size_of_val(&indices) as u64,
        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&cube_ib, 0, bytemuck::cast_slice(&indices));

    let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_decal_uniforms"),
        size: std::mem::size_of::<DecalFrameUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let instances_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_decal_instances"),
        size: (MAX_DECALS * std::mem::size_of::<DecalInstanceGpu>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    DecalGpuPipeline {
        pipeline,
        bgl,
        uniform_buf,
        instances_buf,
        cube_vb,
        cube_ib,
        index_count: indices.len() as u32,
    }
}

#[allow(clippy::too_many_arguments)]
fn run_decal_pass(
    mut commands: Commands,
    extracted: Res<ExtractedDecals>,
    frame: Option<Res<DeferredFrame>>,
    frame_view: Option<Res<FrameView>>,
    depth_copy: Option<Res<Sector0DepthCopy>>,
    hdr_target: Option<Res<Sector0HdrTarget>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipe_opt: Option<Res<DecalGpuPipeline>>,
    mut ctx: RenderContext,
) {
    let wgpu_dev = device.wgpu_device();
    if pipe_opt.is_none() {
        commands.insert_resource(create_decal_pipeline(wgpu_dev, &queue));
        return;
    }
    let plan = extracted.config.resolve();
    if !plan.use_hdr_pipeline || !plan.enable_decals || extracted.decals.is_empty() {
        return;
    }
    let (Some(frame), Some(frame_view), Some(depth_copy), Some(hdr_target), Some(pipe)) =
        (frame, frame_view, depth_copy, hdr_target, pipe_opt)
    else {
        return;
    };

    let cam_sec = frame_view.camera_section;
    let mut gpu_decals = Vec::with_capacity(extracted.decals.len().min(MAX_DECALS));
    for d in extracted.decals.iter().take(MAX_DECALS) {
        let rel = Vec3::new(
            (d.pos_world[0] - f64::from(cam_sec.x) * 16.0) as f32,
            (d.pos_world[1] - f64::from(cam_sec.y) * 16.0) as f32,
            (d.pos_world[2] - f64::from(cam_sec.z) * 16.0) as f32,
        );
        let scale = Vec3::new(
            d.half_extents[0] * 2.0,
            d.half_extents[1] * 2.0,
            d.half_extents[2] * 2.0,
        );
        let n = Vec3::from_array(d.normal).normalize_or_zero();
        let align = if n.length_squared() > 0.25 {
            Quat::from_rotation_arc(Vec3::Y, n)
        } else {
            Quat::IDENTITY
        };
        let model = Mat4::from_scale_rotation_translation(
            scale,
            align * Quat::from_rotation_y(d.yaw_rad),
            rel,
        );
        gpu_decals.push(DecalInstanceGpu {
            model_from_local: model.to_cols_array_2d(),
            inv_model: model.inverse().to_cols_array_2d(),
            color_alpha: [d.color[0], d.color[1], d.color[2], d.alpha.clamp(0.0, 1.0)],
            meta: [d.kind as u32 as f32, d.seed, 0.0, 0.0],
        });
    }
    if gpu_decals.is_empty() {
        return;
    }
    queue.write_buffer(&pipe.instances_buf, 0, bytemuck::cast_slice(&gpu_decals));

    let clip_from_rel = Mat4::from_cols_array(&frame_view.clip_from_relative.to_cols_array());
    let u = DecalFrameUniforms {
        clip_from_relative: clip_from_rel.to_cols_array_2d(),
        relative_from_clip: clip_from_rel.inverse().to_cols_array_2d(),
        viewport: [hdr_target.size.x as f32, hdr_target.size.y as f32, 0.0, 0.0],
    };
    queue.write_buffer(&pipe.uniform_buf, 0, bytemuck::bytes_of(&u));

    let bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_decal_bg"),
        layout: &pipe.bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: pipe.uniform_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: pipe.instances_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&depth_copy.view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&frame.targets[1]),
            },
        ],
    });

    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_decal_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &hdr_target.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(&pipe.pipeline);
    pass.set_bind_group(0, &bg, &[]);
    pass.set_vertex_buffer(0, pipe.cube_vb.slice(..));
    pass.set_index_buffer(pipe.cube_ib.slice(..), wgpu::IndexFormat::Uint16);
    pass.draw_indexed(0..pipe.index_count, 0, 0..gpu_decals.len() as u32);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decal_pruning_removes_floating_decals_over_craters() {
        let mut store = Sector0DecalStore::default();
        store.push_scorch([2.5, -60.0, 4.5], 2.0);
        store.push_scorch([10.5, -60.0, 4.5], 2.0);
        assert_eq!(store.decals.len(), 2);

        // Simulate crater blasting away block (2, -61, 4) while (10, -61, 4) stays solid.
        store.prune_unsupported(|b| b.x != 2);
        assert_eq!(store.decals.len(), 1);
        assert_eq!(store.decals[0].pos_world[0], 10.5);
    }

    #[test]
    fn test_decal_push_rejects_non_finite_fields() {
        let mut store = Sector0DecalStore::default();
        store.push(DecalEntry {
            pos_world: [0.0, 0.0, 0.0],
            yaw_rad: f32::NAN,
            normal: [0.0, 1.0, 0.0],
            half_extents: [1.0, 0.5, 1.0],
            kind: DecalKind::ScorchCrater,
            color: [0.1, 0.1, 0.1],
            alpha: 0.8,
            seed: 0.5,
            support_block: None,
        });
        store.push(DecalEntry {
            pos_world: [0.0, 0.0, 0.0],
            yaw_rad: 0.0,
            normal: [0.0, 1.0, 0.0],
            half_extents: [1.0, 0.5, 1.0],
            kind: DecalKind::ScorchCrater,
            color: [f32::INFINITY, 0.1, 0.1],
            alpha: 0.8,
            seed: 0.5,
            support_block: None,
        });
        assert!(store.decals.is_empty());
    }
}
