use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::{ViewDepthStencilTexture, ViewTarget};
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::Mat4;
use mcrs_minecraft_render::{DEPTH_COMPARE, FrameView, WorldPass};
use sector0_data::vehicle::VehicleSpec;

use crate::geo_mesh::{
    BakedGeoMesh, GeoVertex, MAX_VEHICLE_BONES, VehicleBoneRoles, bake_geo_model,
    evaluate_bone_matrices, resolve_vehicle_bone_roles, vehicle_hull_matrix,
};
use crate::protocol_bridge::{ClientVehicleRecord, Sector0ClientWorldState};

/// Maximum simultaneous vehicles in one frame pass via dynamic uniform offsets.
const MAX_DRAW_VEHICLES: usize = 64;
/// Dynamic uniform buffer alignment (256 bytes satisfies all Vulkan/DX12/Metal GPUs).
const UNIFORM_ALIGN: usize = 256;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct VehicleUniforms {
    clip_from_hull: [[f32; 4]; 4],
    hull_normal_mat: [[f32; 4]; 4],
    sun_dir: [f32; 4],
    deco_mask: [u32; 4],
    bones: [[[f32; 4]; 4]; MAX_VEHICLE_BONES],
}

const UNIFORM_STRIDE: usize =
    std::mem::size_of::<VehicleUniforms>().div_ceil(UNIFORM_ALIGN) * UNIFORM_ALIGN;

#[derive(Resource, Clone)]
pub struct Sector0AssetsRoot(pub PathBuf);

#[derive(Resource, Default)]
struct ExtractedVehicles {
    vehicles: Vec<ClientVehicleRecord>,
    assets_root: PathBuf,
}

struct GpuVehicleAsset {
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    index_count: u32,
    texture_bind_group: wgpu::BindGroup,
    baked: BakedGeoMesh,
    roles: VehicleBoneRoles,
}

#[derive(Resource)]
struct VehicleGpuPipeline {
    pipeline: wgpu::RenderPipeline,
    pipeline_format: wgpu::TextureFormat,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform_buffer: wgpu::Buffer,
    uniform_bind_group: wgpu::BindGroup,
    assets: HashMap<String, Option<GpuVehicleAsset>>,
    draws_last_frame: u32,
}

pub struct Sector0VehicleRenderPlugin {
    pub assets_root: PathBuf,
}

impl Plugin for Sector0VehicleRenderPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Sector0AssetsRoot(self.assets_root.clone()));

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedVehicles>()
            .add_systems(ExtractSchedule, extract_vehicles)
            .add_systems(
                Core3d,
                draw_vehicles
                    .in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward),
            );
    }
}

fn extract_vehicles(main: Res<MainWorld>, mut extracted: ResMut<ExtractedVehicles>) {
    extracted.vehicles.clear();
    if let Some(root) = main.get_resource::<Sector0AssetsRoot>() {
        extracted.assets_root = root.0.clone();
    }
    if let Some(world_state) = main.get_resource::<Sector0ClientWorldState>() {
        extracted
            .vehicles
            .extend(world_state.vehicles.values().cloned());
    }
}

fn create_pipeline(
    device: &wgpu::Device,
    target_format: wgpu::TextureFormat,
) -> VehicleGpuPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_vehicle_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/vehicle.wgsl").into()),
    });

    let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_vehicle_uniform_layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: wgpu::BufferSize::new(
                    std::mem::size_of::<VehicleUniforms>() as u64
                ),
            },
            count: None,
        }],
    });

    let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_vehicle_texture_layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_vehicle_pipeline_layout"),
        bind_group_layouts: &[Some(&uniform_layout), Some(&texture_layout)],
        immediate_size: 0,
    });

    let vertex_layout = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<GeoVertex>() as wgpu::BufferAddress,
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
                format: wgpu::VertexFormat::Uint32,
                offset: 32,
                shader_location: 3,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Sint32,
                offset: 36,
                shader_location: 4,
            },
        ],
    };

    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_vehicle_pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(vertex_layout)],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: CORE_3D_DEPTH_FORMAT,
            depth_write_enabled: Some(true),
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
                format: target_format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("sector0_pixel_art_sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Nearest,
        mipmap_filter: wgpu::MipmapFilterMode::Nearest,
        ..Default::default()
    });

    let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_vehicle_uniforms"),
        size: (UNIFORM_STRIDE * MAX_DRAW_VEHICLES) as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let uniform_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_vehicle_uniform_bg"),
        layout: &uniform_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &uniform_buffer,
                offset: 0,
                size: wgpu::BufferSize::new(std::mem::size_of::<VehicleUniforms>() as u64),
            }),
        }],
    });

    VehicleGpuPipeline {
        pipeline,
        pipeline_format: target_format,
        texture_layout,
        sampler,
        uniform_buffer,
        uniform_bind_group,
        assets: HashMap::new(),
        draws_last_frame: 0,
    }
}

fn load_vehicle_gpu_asset(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture_layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    assets_root: &Path,
    spec_id: &str,
) -> Option<GpuVehicleAsset> {
    let dir = assets_root.join("vehicles").join(spec_id);
    let geo_path = dir.join(format!("{spec_id}.geo.json"));
    let tex_path = dir.join(format!("{spec_id}.png"));
    let spec_path = dir.join(format!("{spec_id}.sector0.json"));

    let geo_raw = match std::fs::read_to_string(&geo_path) {
        Ok(s) => s,
        Err(err) => {
            tracing::warn!(%spec_id, path = %geo_path.display(), %err, "vehicle geo.json missing");
            return None;
        }
    };
    let model = match sector0_data::geo::parse_geo_json(&geo_raw) {
        Ok(m) => m,
        Err(err) => {
            tracing::warn!(%spec_id, %err, "failed to parse vehicle geo.json");
            return None;
        }
    };
    let spec: Option<VehicleSpec> = std::fs::read_to_string(&spec_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    let upm = spec.as_ref().map_or(16.0, |s| s.units_per_meter);
    let baked = bake_geo_model(&model, upm);
    if baked.vertices.is_empty() || baked.indices.is_empty() {
        return None;
    }
    let roles = resolve_vehicle_bone_roles(&baked, spec.as_ref());

    let rgba = match image::open(&tex_path) {
        Ok(img) => img.to_rgba8(),
        Err(err) => {
            tracing::warn!(%spec_id, path = %tex_path.display(), %err, "vehicle texture missing; using fallback olive");
            image::RgbaImage::from_pixel(4, 4, image::Rgba([95, 108, 72, 255]))
        }
    };
    let (width, height) = rgba.dimensions();
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sector0_vehicle_texture"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba.as_raw(),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * width.max(1)),
            rows_per_image: Some(height.max(1)),
        },
        wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
    );
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let texture_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_vehicle_tex_bg"),
        layout: texture_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });

    let vertex_bytes = bytemuck::cast_slice(&baked.vertices);
    let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_vehicle_vb"),
        size: vertex_bytes.len() as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&vertex_buffer, 0, vertex_bytes);

    let index_bytes = bytemuck::cast_slice(&baked.indices);
    let index_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_vehicle_ib"),
        size: index_bytes.len() as u64,
        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&index_buffer, 0, index_bytes);

    tracing::info!(
        %spec_id,
        verts = baked.vertices.len(),
        tris = baked.indices.len() / 3,
        bones = baked.bones.len(),
        "baked .geo.json vehicle onto GPU"
    );

    Some(GpuVehicleAsset {
        vertex_buffer,
        index_buffer,
        index_count: baked.indices.len() as u32,
        texture_bind_group,
        baked,
        roles,
    })
}

#[allow(clippy::too_many_arguments)]
fn draw_vehicles(
    mut commands: Commands,
    view: ViewQuery<(&ViewTarget, &ViewDepthStencilTexture)>,
    frame_view: Option<Res<FrameView>>,
    extracted: Res<ExtractedVehicles>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut pipeline_res: Option<ResMut<VehicleGpuPipeline>>,
    mut ctx: RenderContext,
) {
    let Some(frame_view) = frame_view else {
        return;
    };
    if extracted.vehicles.is_empty() {
        return;
    }

    let (target, depth) = view.into_inner();
    let target_format = target.main_texture_format();

    let needs_init = pipeline_res
        .as_ref()
        .is_none_or(|p| p.pipeline_format != target_format);
    if needs_init {
        commands.insert_resource(create_pipeline(device.wgpu_device(), target_format));
        return;
    }
    let Some(gpu) = pipeline_res.as_deref_mut() else {
        return;
    };

    // Ensure every visible vehicle spec is baked once onto GPU.
    let wgpu_device = device.wgpu_device();
    let wgpu_queue: &wgpu::Queue = &queue;
    for v in &extracted.vehicles {
        if !gpu.assets.contains_key(&v.spec_id) {
            let loaded = load_vehicle_gpu_asset(
                wgpu_device,
                wgpu_queue,
                &gpu.texture_layout,
                &gpu.sampler,
                &extracted.assets_root,
                &v.spec_id,
            );
            gpu.assets.insert(v.spec_id.clone(), loaded);
        }
    }

    let clip_from_rel = Mat4::from_cols_array(&frame_view.clip_from_relative.to_cols_array());
    let cam_sec = [
        frame_view.camera_section.x,
        frame_view.camera_section.y,
        frame_view.camera_section.z,
    ];

    gpu.draws_last_frame = 0;

    // Stage all vehicle uniforms into non-overlapping 256-byte aligned slots first,
    // then issue all draws inside one single render pass via dynamic uniform offsets.
    let mut draw_list: Vec<(u32, String)> = Vec::new();
    for vehicle in extracted.vehicles.iter().take(MAX_DRAW_VEHICLES) {
        let Some(Some(asset)) = gpu.assets.get(&vehicle.spec_id) else {
            continue;
        };
        let slot = draw_list.len();
        let hull_mat = vehicle_hull_matrix(vehicle, cam_sec);
        let clip_from_hull = clip_from_rel * hull_mat;
        let hull_normal_mat = Mat4::from_quat(
            glam::Quat::from_rotation_y(-vehicle.yaw_rad)
                * glam::Quat::from_rotation_x(vehicle.pitch_rad)
                * glam::Quat::from_rotation_z(vehicle.roll_rad),
        );

        let bone_mats = evaluate_bone_matrices(&asset.baked, &asset.roles, vehicle);
        let mut bones_gpu = [Mat4::IDENTITY.to_cols_array_2d(); MAX_VEHICLE_BONES];
        for (i, m) in bone_mats.iter().enumerate().take(MAX_VEHICLE_BONES) {
            bones_gpu[i] = m.to_cols_array_2d();
        }

        let uniforms = VehicleUniforms {
            clip_from_hull: clip_from_hull.to_cols_array_2d(),
            hull_normal_mat: hull_normal_mat.to_cols_array_2d(),
            sun_dir: [0.45, 0.82, 0.35, 0.0],
            deco_mask: [
                vehicle.destructible_deco_mask as u32,
                (vehicle.destructible_deco_mask >> 32) as u32,
                0,
                0,
            ],
            bones: bones_gpu,
        };
        let byte_offset = (slot * UNIFORM_STRIDE) as u64;
        wgpu_queue.write_buffer(
            &gpu.uniform_buffer,
            byte_offset,
            bytemuck::bytes_of(&uniforms),
        );
        draw_list.push((byte_offset as u32, vehicle.spec_id.clone()));
    }

    if draw_list.is_empty() {
        return;
    }

    let color_attachment = target.get_color_attachment();
    let depth_attachment = depth.get_attachment(wgpu::StoreOp::Store);
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_vehicle_pass"),
            color_attachments: &[Some(color_attachment)],
            depth_stencil_attachment: Some(depth_attachment),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(&gpu.pipeline);
    for (dyn_offset, spec_id) in &draw_list {
        let Some(Some(asset)) = gpu.assets.get(spec_id) else {
            continue;
        };
        pass.set_bind_group(0, &gpu.uniform_bind_group, &[*dyn_offset]);
        pass.set_bind_group(1, &asset.texture_bind_group, &[]);
        pass.set_vertex_buffer(0, asset.vertex_buffer.slice(..));
        pass.set_index_buffer(asset.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..asset.index_count, 0, 0..1);
        gpu.draws_last_frame = gpu.draws_last_frame.saturating_add(1);
    }
}
