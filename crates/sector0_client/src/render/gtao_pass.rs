use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::Mat4;
use mcrs_minecraft_render::{DeferredFrame, FrameView, WorldPass};

use crate::render::config::Sector0RenderConfig;
use crate::render::depth_copy::Sector0DepthCopy;

const GTAO_RADIUS_M: f32 = 1.65;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct GtaoUniforms {
    relative_from_clip: [[f32; 4]; 4],
    clip_from_relative: [[f32; 4]; 4],
    camera_offset_pad: [f32; 4], // xyz = camera_offset, w = pad
    params: [f32; 4],             // x = half_w, y = half_h, z = radius_m, w = aspect
    quality: [u32; 4],            // x = num_slices, y = steps_per_dir, z = blur_radius, w = full_w
}

/// Computes half-resolution dimensions for GTAO targets, guaranteed `>= 1x1`.
#[must_use]
pub(crate) fn half_res_size(full: UVec2) -> UVec2 {
    UVec2::new(full.x.div_ceil(2), full.y.div_ceil(2)).max(UVec2::ONE)
}

/// Returns `(num_slices, steps_per_dir, blur_radius)` when GTAO should run, or `None` to bypass.
#[must_use]
pub(crate) fn gtao_quality_params(
    cfg: &Sector0RenderConfig,
    world_shown: bool,
    tactical_overhead_active: bool,
) -> Option<(u32, u32, u32)> {
    let plan = cfg.resolve();
    if !world_shown
        || !plan.use_hdr_pipeline
        || !plan.enable_gtao
        || cfg.optics.is_active()
        || tactical_overhead_active
    {
        return None;
    }
    if plan.gtao_high {
        Some((3, 4, 2))
    } else {
        Some((2, 3, 1))
    }
}

fn sanitize_f32(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

/// Half-resolution R8Unorm GTAO output consumed by `hdr_lighting` at `@binding(9)`.
#[derive(Resource)]
pub struct GtaoTarget {
    pub view: wgpu::TextureView,
    pub valid: bool,
    _blur_tex: wgpu::Texture,
    _raw_tex: wgpu::Texture,
    raw_view: wgpu::TextureView,
    half_size: UVec2,
}

impl GtaoTarget {
    pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

    fn create_r8_target(
        device: &wgpu::Device,
        label: &str,
        size: UVec2,
    ) -> (wgpu::Texture, wgpu::TextureView) {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.x,
                height: size.y,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: Self::FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        (texture, view)
    }

    fn create(device: &wgpu::Device, full_size: UVec2) -> Self {
        let half_size = half_res_size(full_size);
        let (raw_tex, raw_view) = Self::create_r8_target(device, "sector0_gtao_raw", half_size);
        let (blur_tex, blur_view) = Self::create_r8_target(device, "sector0_gtao_blur", half_size);
        Self {
            view: blur_view,
            valid: false,
            _blur_tex: blur_tex,
            _raw_tex: raw_tex,
            raw_view,
            half_size,
        }
    }

    fn ensure_size(&mut self, device: &wgpu::Device, full_size: UVec2) {
        let half_size = half_res_size(full_size);
        if self.half_size != half_size {
            *self = Self::create(device, full_size);
        }
    }
}

#[derive(Resource, Default)]
pub(crate) struct ExtractedGtaoEnv {
    config: Sector0RenderConfig,
    world_shown: bool,
    tactical_overhead_active: bool,
}

#[derive(Resource)]
pub(crate) struct GtaoPipeline {
    gtao_pipe: wgpu::RenderPipeline,
    blur_pipe: wgpu::RenderPipeline,
    gtao_bgl: wgpu::BindGroupLayout,
    blur_bgl: wgpu::BindGroupLayout,
    uniform_buf: wgpu::Buffer,
}

impl GtaoPipeline {
    fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sector0_gtao_wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/gtao.wgsl").into()),
        });

        let ubo_entry = || wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let depth_entry = || wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let tex_unfiltered = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };

        // Separate BGLs ensure Pass 1 never binds `raw_tex` while rendering into it.
        // Both passes bind G-buffer `light_tex` at @binding(4) so thin cutout foliage
        // never casts solid half-res AO into 1-pixel grass gaps or shimmers on sway.
        let gtao_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sector0_gtao_raw_bgl"),
            entries: &[
                ubo_entry(),
                depth_entry(),
                tex_unfiltered(2),
                tex_unfiltered(4),
            ],
        });
        let blur_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sector0_gtao_blur_bgl"),
            entries: &[
                ubo_entry(),
                depth_entry(),
                tex_unfiltered(2),
                tex_unfiltered(3),
                tex_unfiltered(4),
            ],
        });

        let make_pipe = |label: &str, entry_point: &str, bgl: &wgpu::BindGroupLayout| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(bgl)],
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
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
                    entry_point: Some(entry_point),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: GtaoTarget::FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };

        let gtao_pipe = make_pipe("sector0_gtao_raw_pipeline", "fs_gtao", &gtao_bgl);
        let blur_pipe = make_pipe("sector0_gtao_blur_pipeline", "fs_blur", &blur_bgl);
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sector0_gtao_uniforms"),
            size: std::mem::size_of::<GtaoUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            gtao_pipe,
            blur_pipe,
            gtao_bgl,
            blur_bgl,
            uniform_buf,
        }
    }
}

pub struct Sector0GtaoPassPlugin;

impl Plugin for Sector0GtaoPassPlugin {
    fn build(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedGtaoEnv>()
            .add_systems(ExtractSchedule, extract_gtao_env)
            .add_systems(
                Core3d,
                run_gtao_pass
                    .in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward)
                    .before(super::hdr_lighting::run_hdr_lighting),
            );
    }
}

fn extract_gtao_env(main: Res<MainWorld>, mut extracted: ResMut<ExtractedGtaoEnv>) {
    extracted.world_shown = main
        .get_resource::<mcrs_minecraft_gui_screen::WorldShown>()
        .is_none_or(|w| *w == mcrs_minecraft_gui_screen::WorldShown::Shown);
    extracted.tactical_overhead_active = main
        .get_resource::<crate::tactical::artillery::ArtilleryMapState>()
        .is_some_and(|a| a.open)
        || main
            .get_resource::<crate::tactical::uav::UavControlState>()
            .is_some_and(|u| u.tablet_open);
    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        extracted.config = *cfg;
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_gtao_pass(
    mut commands: Commands,
    env: Res<ExtractedGtaoEnv>,
    frame: Option<Res<DeferredFrame>>,
    frame_view: Option<Res<FrameView>>,
    depth_copy: Option<Res<Sector0DepthCopy>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipe_opt: Option<Res<GtaoPipeline>>,
    target_opt: Option<ResMut<GtaoTarget>>,
    mut details: super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    let Some((num_slices, steps_per_dir, blur_radius)) =
        gtao_quality_params(&env.config, env.world_shown, env.tactical_overhead_active)
    else {
        if let Some(mut target) = target_opt {
            target.valid = false;
        }
        return;
    };

    let Some(depth_copy) = depth_copy else {
        if let Some(mut target) = target_opt {
            target.valid = false;
        }
        return;
    };
    let wgpu_dev = device.wgpu_device();
    if pipe_opt.is_none() || target_opt.is_none() {
        if pipe_opt.is_none() {
            commands.insert_resource(GtaoPipeline::new(wgpu_dev));
        }
        if target_opt.is_none() {
            commands.insert_resource(GtaoTarget::create(wgpu_dev, depth_copy.size));
        }
        return;
    }

    let (Some(pipe), Some(mut target)) = (pipe_opt, target_opt) else {
        return;
    };
    let (Some(frame), Some(frame_view)) = (frame, frame_view) else {
        target.valid = false;
        return;
    };
    let (Some(normal_view), Some(light_view)) = (frame.targets.get(1), frame.targets.get(2)) else {
        target.valid = false;
        return;
    };

    let clip_from_rel = Mat4::from_cols_array(&frame_view.clip_from_relative.to_cols_array());
    let rel_from_clip = clip_from_rel.inverse();
    if !clip_from_rel.is_finite() || !rel_from_clip.is_finite() {
        target.valid = false;
        return;
    }

    target.ensure_size(wgpu_dev, depth_copy.size);
    let full_w = depth_copy.size.x.max(1);
    let full_h = depth_copy.size.y.max(1);
    let aspect = sanitize_f32(full_w as f32 / full_h as f32, 0.25, 8.0, 16.0 / 9.0);

    let uniforms = GtaoUniforms {
        relative_from_clip: rel_from_clip.to_cols_array_2d(),
        clip_from_relative: clip_from_rel.to_cols_array_2d(),
        camera_offset_pad: [
            sanitize_f32(frame_view.camera_offset.x, -64.0, 64.0, 0.0),
            sanitize_f32(frame_view.camera_offset.y, -64.0, 64.0, 0.0),
            sanitize_f32(frame_view.camera_offset.z, -64.0, 64.0, 0.0),
            0.0,
        ],
        params: [
            target.half_size.x as f32,
            target.half_size.y as f32,
            GTAO_RADIUS_M,
            aspect,
        ],
        quality: [num_slices, steps_per_dir, blur_radius, full_w],
    };
    queue.write_buffer(&pipe.uniform_buf, 0, bytemuck::bytes_of(&uniforms));

    // Pass 1: half-res raw GTAO horizon integration -> raw_view.
    let raw_bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_gtao_raw_bg"),
        layout: &pipe.gtao_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: pipe.uniform_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&depth_copy.view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(normal_view),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(light_view),
            },
        ],
    });
    let raw_sample = details.begin(wgpu_dev, "gtao_raw");
    let mut raw_pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_gtao_raw_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.raw_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: raw_sample.as_ref().map(|s| s.writes()),
            occlusion_query_set: None,
            multiview_mask: None,
        });
    raw_pass.set_pipeline(&pipe.gtao_pipe);
    raw_pass.set_bind_group(0, &raw_bg, &[]);
    raw_pass.draw(0..3, 0..1);
    drop(raw_pass);
    if let Some(sample) = raw_sample {
        sample.finish(ctx.command_encoder());
    }

    // Pass 2: depth/normal-aware bilateral filter -> target.view.
    let blur_bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_gtao_blur_bg"),
        layout: &pipe.blur_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: pipe.uniform_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&depth_copy.view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(normal_view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&target.raw_view),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(light_view),
            },
        ],
    });
    let blur_sample = details.begin(wgpu_dev, "gtao_blur");
    let mut blur_pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_gtao_blur_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: blur_sample.as_ref().map(|s| s.writes()),
            occlusion_query_set: None,
            multiview_mask: None,
        });
    blur_pass.set_pipeline(&pipe.blur_pipe);
    blur_pass.set_bind_group(0, &blur_bg, &[]);
    blur_pass.draw(0..3, 0..1);
    drop(blur_pass);
    if let Some(sample) = blur_sample {
        sample.finish(ctx.command_encoder());
    }

    target.valid = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::config::{OpticsMode, Sector0ShaderPreset};

    #[test]
    fn gtao_uniforms_are_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<GtaoUniforms>() % 16, 0);
        assert_eq!(std::mem::size_of::<GtaoUniforms>(), 176);
    }

    #[test]
    fn half_res_size_handles_zero_even_and_odd_viewports() {
        assert_eq!(half_res_size(UVec2::ZERO), UVec2::ONE);
        assert_eq!(half_res_size(UVec2::new(0, 720)), UVec2::new(1, 360));
        assert_eq!(half_res_size(UVec2::new(1, 1)), UVec2::ONE);
        assert_eq!(half_res_size(UVec2::new(1280, 720)), UVec2::new(640, 360));
        assert_eq!(half_res_size(UVec2::new(1921, 1081)), UVec2::new(961, 541));
    }

    #[test]
    fn gtao_quality_matrix_respects_presets_optics_and_map() {
        let mut cfg = Sector0RenderConfig {
            preset: Sector0ShaderPreset::Off,
            ..Default::default()
        };
        assert_eq!(gtao_quality_params(&cfg, true, false), None);

        cfg.preset = Sector0ShaderPreset::Low;
        assert_eq!(gtao_quality_params(&cfg, true, false), None);

        cfg.preset = Sector0ShaderPreset::Medium;
        assert_eq!(gtao_quality_params(&cfg, true, false), Some((2, 3, 1)));
        assert_eq!(gtao_quality_params(&cfg, false, false), None);
        assert_eq!(gtao_quality_params(&cfg, true, true), None);

        cfg.preset = Sector0ShaderPreset::High;
        assert_eq!(gtao_quality_params(&cfg, true, false), Some((3, 4, 2)));

        for optics in [
            OpticsMode::FlirWhiteHot,
            OpticsMode::FlirBlackHot,
            OpticsMode::Nvg,
        ] {
            cfg.optics = optics;
            assert_eq!(gtao_quality_params(&cfg, true, false), None);
        }
    }

    #[test]
    fn gtao_wgsl_validates_with_naga_and_exposes_entry_points() {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};

        let src = include_str!("../shaders/gtao.wgsl");
        let module = wgpu::naga::front::wgsl::parse_str(src)
            .unwrap_or_else(|e| panic!("gtao.wgsl parse error:\n{}", e.emit_to_string(src)));
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("gtao.wgsl validation error:\n{}", e.emit_to_string(src)));

        for ep in ["vs_main", "fs_gtao", "fs_blur"] {
            assert!(
                module.entry_points.iter().any(|e| e.name == ep),
                "gtao.wgsl missing entry point {ep}"
            );
        }
    }
}
