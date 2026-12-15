use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::core_pipeline::schedule::Core3d;
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::view::ViewDepthStencilTexture;
use mcrs_minecraft_render::WorldPass;

/// Persistent full-resolution reverse-Z `Depth32Float` snapshot captured in `WorldPass::Overlay`,
/// strictly before `mcrs`'s `WorldPass::Forward` discards depth and `draw_gui` clears it to `0.0`.
#[derive(Resource)]
pub struct Sector0DepthCopy {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub size: UVec2,
}

impl Sector0DepthCopy {
    #[must_use]
    pub fn safe_size(size: UVec2) -> UVec2 {
        size.max(UVec2::ONE)
    }

    pub fn create(device: &wgpu::Device, size: UVec2) -> Self {
        let size = Self::safe_size(size);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sector0_depth_copy"),
            size: wgpu::Extent3d {
                width: size.x,
                height: size.y,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: CORE_3D_DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("sector0_depth_copy_view"),
            aspect: wgpu::TextureAspect::DepthOnly,
            ..Default::default()
        });
        Self {
            texture,
            view,
            size,
        }
    }

    pub fn ensure_size(&mut self, device: &wgpu::Device, size: UVec2) {
        let size = Self::safe_size(size);
        if self.size != size {
            *self = Self::create(device, size);
        }
    }
}

#[derive(Resource)]
struct DepthCopyPipeline {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
}

pub struct Sector0DepthCopyPlugin;

impl Plugin for Sector0DepthCopyPlugin {
    fn build(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app.add_systems(
            Core3d,
            copy_depth_in_overlay
                .in_set(WorldPass::Lighting)
                .after(WorldPass::Entities)
                .before(WorldPass::Overlay),
        );
    }
}

fn build_depth_copy_pipeline(device: &wgpu::Device) -> DepthCopyPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_depth_copy_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/depth_copy.wgsl").into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_depth_copy_bgl"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_depth_copy_layout"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_depth_copy_pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: CORE_3D_DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[],
        }),
        multiview_mask: None,
        cache: None,
    });
    DepthCopyPipeline { pipeline, bgl }
}

fn copy_depth_in_overlay(
    mut commands: Commands,
    view: ViewQuery<&ViewDepthStencilTexture>,
    env: Option<Res<super::hdr_lighting::ExtractedHdrEnv>>,
    device: Res<RenderDevice>,
    pipeline: Option<Res<DepthCopyPipeline>>,
    depth_copy: Option<ResMut<Sector0DepthCopy>>,
    mut details: super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    let src_depth = view.into_inner();
    let size = UVec2::new(src_depth.texture().width(), src_depth.texture().height());
    let wgpu_dev = device.wgpu_device();

    if pipeline.is_none() {
        commands.insert_resource(build_depth_copy_pipeline(wgpu_dev));
        commands.insert_resource(Sector0DepthCopy::create(wgpu_dev, size));
        return;
    }
    // Skip depth snapshot pass completely on Off preset when neither HDR nor post-chain runs.
    if let Some(env) = env.as_deref() {
        let plan = env.render_plan();
        if !plan.use_hdr_pipeline && !plan.run_post_chain {
            return;
        }
    }
    let (Some(pipe), Some(mut dst)) = (pipeline, depth_copy) else {
        return;
    };
    dst.ensure_size(wgpu_dev, size);

    let src_view = src_depth
        .texture()
        .create_view(&wgpu::TextureViewDescriptor {
            label: Some("sector0_depth_copy_src"),
            aspect: wgpu::TextureAspect::DepthOnly,
            ..Default::default()
        });
    let bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_depth_copy_bg"),
        layout: &pipe.bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&src_view),
        }],
    });

    let sample = details.begin(wgpu_dev, "depth_copy");
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_depth_copy_pass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &dst.view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: sample.as_ref().map(|s| s.writes()),
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(&pipe.pipeline);
    pass.set_bind_group(0, &bg, &[]);
    pass.draw(0..3, 0..1);
    drop(pass);
    if let Some(s) = sample {
        s.finish(ctx.command_encoder());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resize_dimensions_clamp_zero_to_one() {
        assert_eq!(Sector0DepthCopy::safe_size(UVec2::ZERO), UVec2::ONE);
        assert_eq!(
            Sector0DepthCopy::safe_size(UVec2::new(0, 720)),
            UVec2::new(1, 720)
        );
        assert_eq!(
            Sector0DepthCopy::safe_size(UVec2::new(1280, 720)),
            UVec2::new(1280, 720)
        );
    }
}
