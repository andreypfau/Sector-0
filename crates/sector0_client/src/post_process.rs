use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::{ViewDepthStencilTexture, ViewTarget};
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};

#[derive(Resource, Clone, Copy, Debug)]
pub struct Sector0PostSettings {
    pub enabled: bool,
    pub vignette_strength: f32,
    pub haze_strength: f32,
    pub concussion_strength: f32,
    pub haze_tint: [f32; 3],
    pub time_sec: f32,
}

impl Default for Sector0PostSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            vignette_strength: 0.28,
            haze_strength: 0.22,
            concussion_strength: 0.0,
            haze_tint: [0.68, 0.74, 0.80],
            time_sec: 0.0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PostUniforms {
    params: [f32; 4],
    tint: [f32; 4],
}

#[derive(Resource)]
struct PostGpuPipeline {
    pipeline: wgpu::RenderPipeline,
    format: wgpu::TextureFormat,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform_buffer: wgpu::Buffer,
}

pub struct Sector0PostProcessPlugin;

impl Plugin for Sector0PostProcessPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Sector0PostSettings>()
            .add_systems(Update, tick_post_time);

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<Sector0PostSettings>()
            .add_systems(ExtractSchedule, extract_post_settings)
            .add_systems(Core3d, run_post_process.in_set(Core3dSystems::PostProcess));
    }
}

fn tick_post_time(time: Res<Time>, mut settings: ResMut<Sector0PostSettings>) {
    settings.time_sec = time.elapsed_secs();
}

fn extract_post_settings(main: Res<MainWorld>, mut extracted: ResMut<Sector0PostSettings>) {
    if let Some(settings) = main.get_resource::<Sector0PostSettings>() {
        *extracted = *settings;
    }
}

fn create_post_pipeline(device: &wgpu::Device, format: wgpu::TextureFormat) -> PostGpuPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_post_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/post.wgsl").into()),
    });

    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_post_bgl"),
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
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_post_layout"),
        bind_group_layouts: &[Some(&bind_group_layout)],
        immediate_size: 0,
    });

    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_post_pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("sector0_post_sampler"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });

    let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_post_uniforms"),
        size: std::mem::size_of::<PostUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    PostGpuPipeline {
        pipeline,
        format,
        bind_group_layout,
        sampler,
        uniform_buffer,
    }
}

fn run_post_process(
    mut commands: Commands,
    view: ViewQuery<(&ViewTarget, &ViewDepthStencilTexture)>,
    settings: Res<Sector0PostSettings>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipeline_res: Option<Res<PostGpuPipeline>>,
    mut ctx: RenderContext,
) {
    if !settings.enabled {
        return;
    }
    let (target, depth) = view.into_inner();
    let format = target.main_texture_format();

    let needs_init = pipeline_res.as_ref().is_none_or(|p| p.format != format);
    if needs_init {
        commands.insert_resource(create_post_pipeline(device.wgpu_device(), format));
        return;
    }
    let Some(gpu) = pipeline_res else {
        return;
    };

    let uniforms = PostUniforms {
        params: [
            if settings.enabled { 1.0 } else { 0.0 },
            settings.vignette_strength.clamp(0.0, 2.0),
            settings.haze_strength.clamp(0.0, 1.0),
            settings.time_sec,
        ],
        tint: [
            settings.haze_tint[0],
            settings.haze_tint[1],
            settings.haze_tint[2],
            settings.concussion_strength.clamp(0.0, 1.0),
        ],
    };
    queue.write_buffer(&gpu.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));

    let post = target.post_process_write();
    let depth_view = depth.texture().create_view(&wgpu::TextureViewDescriptor {
        label: Some("sector0_post_depth_view"),
        aspect: wgpu::TextureAspect::DepthOnly,
        ..Default::default()
    });
    let bind_group = device
        .wgpu_device()
        .create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sector0_post_bg"),
            layout: &gpu.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(post.source),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&gpu.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: gpu.uniform_buffer.as_entire_binding(),
                },
            ],
        });

    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_post_process_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: post.destination,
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
    pass.set_pipeline(&gpu.pipeline);
    pass.set_bind_group(0, &bind_group, &[]);
    pass.draw(0..3, 0..1);
}
