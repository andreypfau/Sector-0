use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::ViewTarget;
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_render::sky::ExtractedSky;
use mcrs_minecraft_render::{CameraOrigin, DeferredFrame, FrameView, WorldPass};

use sector0_protocol::messages::LifeStateKind;

use crate::protocol_bridge::Sector0ClientWorldState;
use crate::render::atmosphere::Sector0AtmosphereState;
use crate::render::config::{OpticsMode, Sector0RenderConfig};
use crate::render::depth_copy::Sector0DepthCopy;
use crate::render::geo_gbuffer::{EntityHeatTarget, draw_geo_forward_off};
use crate::render::hdr_lighting::{Sector0HdrTarget, run_hdr_lighting};
use crate::render::shadow_pass::compute_sky_light_dir;
use crate::render::vfx_pass::run_vfx_pass;
use crate::render::water_pass::run_water_pass;

const BLOOM_MIPS: usize = 4;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BloomUniforms {
    params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PostFinalUniforms {
    relative_from_clip: [[f32; 4]; 4],
    camera_world_y_time: [f32; 4],
    camera_offset_pad: [f32; 4],
    sun_screen_dir: [f32; 4],
    fog_color_density: [f32; 4],
    weather_combat: [f32; 4],
    status_fx: [f32; 4],
    optics_flags: [u32; 4],
    shock_rings: [[f32; 4]; 4],
}

/// Computes half-resolution Dual-Kawase bloom mip chain sizes, guaranteed `>= 1×1` for any viewport.
#[must_use]
pub fn bloom_mip_sizes(base: UVec2, levels: usize) -> Vec<UVec2> {
    let mut out = Vec::with_capacity(levels);
    let mut cur = base.max(UVec2::ONE);
    for _ in 0..levels {
        cur = UVec2::new((cur.x / 2).max(1), (cur.y / 2).max(1));
        out.push(cur);
    }
    out
}

struct BloomMip {
    _tex: wgpu::Texture,
    view: wgpu::TextureView,
    size: UVec2,
}

#[derive(Resource, Default)]
pub(crate) struct ExtractedPostFrame {
    config: Sector0RenderConfig,
    atm: Sector0AtmosphereState,
    cam_world_y: f32,
    time_sec: f32,
    world_shown: bool,
    strategic_map_active: bool,
}

/// Computes `optics_flags.y` bitmask (`bit0: enable_atm`, `bit1: strategic_map`).
/// Strictly disables strategic map correction whenever any optics (FLIR/NVG) are active.
#[inline]
#[must_use]
pub(crate) fn pack_post_optics_flags_y(
    enable_atmosphere: bool,
    strategic_map_active: bool,
    optics: OpticsMode,
) -> u32 {
    let strategic_bit = u32::from(strategic_map_active && optics == OpticsMode::None);
    u32::from(enable_atmosphere) | (strategic_bit << 1)
}

#[derive(Resource)]
pub(crate) struct PostChainGpu {
    bloom_extract_pipe: wgpu::RenderPipeline,
    bloom_down_pipe: wgpu::RenderPipeline,
    bloom_up_pipe: wgpu::RenderPipeline,
    bloom_bgl: wgpu::BindGroupLayout,
    bloom_u_buf: wgpu::Buffer,
    bloom_mips: Vec<BloomMip>,
    bloom_base_size: UVec2,

    final_pipe: Option<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    final_bgl: wgpu::BindGroupLayout,
    final_shader: wgpu::ShaderModule,
    final_u_buf: wgpu::Buffer,
    sampler: wgpu::Sampler,
}

pub struct Sector0PostChainPlugin;

impl Plugin for Sector0PostChainPlugin {
    fn build(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedPostFrame>()
            .add_systems(ExtractSchedule, extract_post_frame)
            .add_systems(
                Core3d,
                run_post_chain
                    .in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward)
                    .after(run_hdr_lighting)
                    .after(run_water_pass)
                    .after(run_vfx_pass)
                    .after(draw_geo_forward_off)
                    .before(mcrs_minecraft_gui_render::draw_gui),
            );
    }
}

fn extract_post_frame(main: Res<MainWorld>, mut extracted: ResMut<ExtractedPostFrame>) {
    extracted.world_shown = main
        .get_resource::<mcrs_minecraft_gui_screen::WorldShown>()
        .is_none_or(|w| *w == mcrs_minecraft_gui_screen::WorldShown::Shown);
    extracted.strategic_map_active = main
        .get_resource::<crate::tactical::artillery::ArtilleryMapState>()
        .is_some_and(|a| a.open)
        || main
            .get_resource::<crate::tactical::uav::UavControlState>()
            .is_some_and(|u| u.tablet_open);
    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        extracted.config = *cfg;
    }
    if let Some(ws) = main.get_resource::<Sector0ClientWorldState>() {
        let mut local_pid = None;
        for entity in main.iter_entities() {
            if let Some(j) = entity.get::<JoinedGame>() {
                local_pid = u32::try_from(j.player_id).ok();
                break;
            }
        }
        if let Some(pid) = local_pid
            && let Some(det) = ws.player_medical_detailed.get(&pid)
        {
            let total_hp: f32 = det.zones.iter().map(|z| z.hp.max(0.0)).sum();
            let total_max: f32 = det.zones.iter().map(|z| z.base_max_hp.max(1.0)).sum();
            let hp_frac = (total_hp / total_max.max(1.0)).clamp(0.0, 1.0);
            let low_hp = ((0.65 - hp_frac) / 0.60).clamp(0.0, 1.0);
            let downed = if det.life_state == LifeStateKind::Downed {
                0.85
            } else {
                0.0
            };
            let med_fx = (low_hp.max(downed) * 0.85 + det.effective_pain_01.clamp(0.0, 1.0) * 0.55)
                .clamp(0.0, 1.0);
            extracted.config.medical_desat = extracted.config.medical_desat.max(med_fx);
        }
    }
    if let Some(atm) = main.get_resource::<Sector0AtmosphereState>() {
        extracted.atm = atm.clone();
    }
    if let Some(origin) = main.get_resource::<CameraOrigin>() {
        extracted.cam_world_y = (origin.section.y * 16) as f32 + origin.offset.y;
    }
    if let Some(time) = main.get_resource::<Time>() {
        extracted.time_sec = time.elapsed_secs();
    }
}

fn create_bloom_mips(device: &wgpu::Device, base: UVec2) -> Vec<BloomMip> {
    bloom_mip_sizes(base, BLOOM_MIPS)
        .into_iter()
        .map(|size| {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("sector0_bloom_mip"),
                size: wgpu::Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: Sector0HdrTarget::FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            BloomMip {
                _tex: tex,
                view,
                size,
            }
        })
        .collect()
}

fn create_post_chain_gpu(device: &wgpu::Device, base: UVec2) -> PostChainGpu {
    let bloom_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_bloom_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/bloom.wgsl").into()),
    });
    let bloom_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_bloom_bgl"),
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
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });
    let bloom_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_bloom_layout"),
        bind_group_layouts: &[Some(&bloom_bgl)],
        immediate_size: 0,
    });
    let mk_bloom = |entry: &str, additive: bool| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(entry),
            layout: Some(&bloom_layout),
            vertex: wgpu::VertexState {
                module: &bloom_shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &bloom_shader,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: Sector0HdrTarget::FORMAT,
                    blend: if additive {
                        Some(wgpu::BlendState {
                            color: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::One,
                                dst_factor: wgpu::BlendFactor::One,
                                operation: wgpu::BlendOperation::Add,
                            },
                            alpha: wgpu::BlendComponent::OVER,
                        })
                    } else {
                        None
                    },
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    };

    let final_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_post_final_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/post_final.wgsl").into()),
    });
    let final_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_post_final_bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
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
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 6,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });

    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("sector0_post_linear_sampler"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let bloom_u_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_bloom_uniforms"),
        size: (256 * (BLOOM_MIPS * 2 + 1)) as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let final_u_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_post_final_uniforms"),
        size: std::mem::size_of::<PostFinalUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    PostChainGpu {
        bloom_extract_pipe: mk_bloom("fs_extract", false),
        bloom_down_pipe: mk_bloom("fs_down", false),
        bloom_up_pipe: mk_bloom("fs_up", true),
        bloom_bgl,
        bloom_u_buf,
        bloom_mips: create_bloom_mips(device, base),
        bloom_base_size: base.max(UVec2::ONE),
        final_pipe: None,
        final_bgl,
        final_shader,
        final_u_buf,
        sampler,
    }
}

fn ensure_final_pipeline(
    device: &wgpu::Device,
    gpu: &mut PostChainGpu,
    format: wgpu::TextureFormat,
) {
    if gpu.final_pipe.as_ref().is_some_and(|(f, _)| *f == format) {
        return;
    }
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_post_final_layout"),
        bind_group_layouts: &[Some(&gpu.final_bgl)],
        immediate_size: 0,
    });
    let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_post_final_pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &gpu.final_shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &gpu.final_shader,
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
    gpu.final_pipe = Some((format, pipe));
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_post_chain(
    mut commands: Commands,
    view: ViewQuery<&ViewTarget>,
    extracted: Res<ExtractedPostFrame>,
    frame: Option<Res<DeferredFrame>>,
    frame_view: Option<Res<FrameView>>,
    sky: Option<Res<ExtractedSky>>,
    depth_copy: Option<Res<Sector0DepthCopy>>,
    hdr_target: Option<Res<Sector0HdrTarget>>,
    heat_target: Option<Res<EntityHeatTarget>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    gpu_opt: Option<ResMut<PostChainGpu>>,
    mut ctx: RenderContext,
) {
    let wgpu_dev = device.wgpu_device();
    let Some(depth_copy) = depth_copy else {
        return;
    };
    if gpu_opt.is_none() {
        commands.insert_resource(create_post_chain_gpu(wgpu_dev, depth_copy.size));
        return;
    }
    let plan = extracted.config.resolve();
    if !extracted.world_shown || !plan.run_post_chain {
        return;
    }
    let (Some(mut gpu), Some(frame), Some(frame_view), Some(heat_target)) =
        (gpu_opt, frame, frame_view, heat_target)
    else {
        return;
    };

    if gpu.bloom_base_size != depth_copy.size {
        gpu.bloom_mips = create_bloom_mips(wgpu_dev, depth_copy.size);
        gpu.bloom_base_size = depth_copy.size;
    }

    let target = view.into_inner();
    let target_format = target.main_texture_format();
    ensure_final_pipeline(wgpu_dev, &mut gpu, target_format);

    let strategic_map =
        extracted.strategic_map_active && extracted.config.optics == OpticsMode::None;

    // 1. Run true HDR Dual-Kawase bloom passes if enabled and HDR scene target is active.
    if plan.use_hdr_pipeline
        && plan.enable_bloom
        && !strategic_map
        && let Some(hdr) = hdr_target.as_deref()
        && gpu.bloom_mips.len() == BLOOM_MIPS
    {
        let mut run_bloom_step = |pipe: &wgpu::RenderPipeline,
                                  src_view: &wgpu::TextureView,
                                  dst_view: &wgpu::TextureView,
                                  src_size: UVec2,
                                  slot: usize,
                                  threshold: f32,
                                  radius: f32,
                                  clear: bool| {
            let bu = BloomUniforms {
                params: [
                    1.0 / (src_size.x.max(1) as f32),
                    1.0 / (src_size.y.max(1) as f32),
                    threshold,
                    radius,
                ],
            };
            let off = (slot * 256) as u64;
            queue.write_buffer(&gpu.bloom_u_buf, off, bytemuck::bytes_of(&bu));
            let bg =
                wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("sector0_bloom_bg"),
                    layout: &gpu.bloom_bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(src_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&gpu.sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &gpu.bloom_u_buf,
                                offset: off,
                                size: wgpu::BufferSize::new(
                                    std::mem::size_of::<BloomUniforms>() as u64
                                ),
                            }),
                        },
                    ],
                });
            let mut pass = ctx
                .command_encoder()
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("sector0_bloom_step"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: dst_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: if clear {
                                wgpu::LoadOp::Clear(wgpu::Color::BLACK)
                            } else {
                                wgpu::LoadOp::Load
                            },
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
        };

        // Extract -> mip[0] (higher threshold keeps pixelated muzzle flashes crisp without huge blur halo).
        run_bloom_step(
            &gpu.bloom_extract_pipe,
            &hdr.view,
            &gpu.bloom_mips[0].view,
            hdr.size,
            0,
            1.35,
            1.0,
            true,
        );
        // Downsample mip[0] -> mip[1] -> mip[2] -> mip[3]
        for i in 0..(BLOOM_MIPS - 1) {
            run_bloom_step(
                &gpu.bloom_down_pipe,
                &gpu.bloom_mips[i].view,
                &gpu.bloom_mips[i + 1].view,
                gpu.bloom_mips[i].size,
                1 + i,
                0.0,
                1.0,
                true,
            );
        }
        // Upsample mip[3] -> mip[2] -> mip[1] -> mip[0]
        for i in (0..(BLOOM_MIPS - 1)).rev() {
            run_bloom_step(
                &gpu.bloom_up_pipe,
                &gpu.bloom_mips[i + 1].view,
                &gpu.bloom_mips[i].view,
                gpu.bloom_mips[i + 1].size,
                BLOOM_MIPS + i,
                0.0,
                0.95,
                false,
            );
        }
    }

    // 2. Final composite pass: atmosphere + godrays + bloom + optics + status + ACES -> ViewTarget.
    let clip_from_rel = Mat4::from_cols_array(&frame_view.clip_from_relative.to_cols_array());
    let rel_from_clip = clip_from_rel.inverse();
    let cam_off = Vec3::new(
        frame_view.camera_offset.x,
        frame_view.camera_offset.y,
        frame_view.camera_offset.z,
    );

    let (sun_dir, day_factor, fog_rgb) = if let Some(sky) = sky.as_deref() {
        let a = sky.uniform.angles[0];
        let d = compute_sky_light_dir(Some(sky));
        let day = if a.is_finite() {
            ((a.cos() + 0.20) / 1.20).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let clamp_f = |v: f32, lo: f32, hi: f32, fb: f32| {
            if v.is_finite() { v.clamp(lo, hi) } else { fb }
        };
        (
            d,
            day,
            [
                clamp_f(sky.uniform.fog[0], 0.05, 1.0, 0.52),
                clamp_f(sky.uniform.fog[1], 0.06, 1.0, 0.68),
                clamp_f(sky.uniform.fog[2], 0.08, 1.0, 0.86),
            ],
        )
    } else {
        (compute_sky_light_dir(None), 1.0, [0.52, 0.68, 0.86])
    };

    let sun_clip = clip_from_rel * (cam_off + sun_dir * 400.0).extend(1.0);
    let (sun_uv, sun_vis) = if sun_clip.w > 0.01 {
        let ndc = sun_clip.truncate() / sun_clip.w;
        let uv = [ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5];
        let vis = if (-0.3..=1.3).contains(&uv[0]) && (-0.3..=1.3).contains(&uv[1]) {
            day_factor
        } else {
            0.0
        };
        (uv, vis)
    } else {
        ([0.5, 0.2], 0.0)
    };

    let mut shock_rings = [[0.0_f32; 4]; 4];
    for (slot, ring) in extracted.atm.shock_rings.iter().take(4).enumerate() {
        let rel = Vec3::new(
            (ring.origin_world[0] - f64::from(frame_view.camera_section.x) * 16.0) as f32,
            (ring.origin_world[1] - f64::from(frame_view.camera_section.y) * 16.0) as f32,
            (ring.origin_world[2] - f64::from(frame_view.camera_section.z) * 16.0) as f32,
        );
        let rc = clip_from_rel * rel.extend(1.0);
        if rc.w > 0.1 {
            let ndc = rc.truncate() / rc.w;
            let frac = (ring.age_sec / ring.max_age_sec).clamp(0.0, 1.0);
            shock_rings[slot] = [
                ndc.x * 0.5 + 0.5,
                0.5 - ndc.y * 0.5,
                0.05 + frac * 0.55,
                (1.0 - frac).powi(2),
            ];
        }
    }

    let optics_code = match extracted.config.optics {
        OpticsMode::None => 0u32,
        OpticsMode::FlirWhiteHot => 1u32,
        OpticsMode::FlirBlackHot => 2u32,
        OpticsMode::Nvg => 3u32,
    };

    let use_hdr_src = plan.use_hdr_pipeline && hdr_target.is_some();
    let u = PostFinalUniforms {
        relative_from_clip: rel_from_clip.to_cols_array_2d(),
        camera_world_y_time: [
            extracted.cam_world_y,
            extracted.atm.ground_mist_base_y,
            extracted.time_sec,
            day_factor,
        ],
        camera_offset_pad: [
            cam_off.x,
            cam_off.y,
            cam_off.z,
            if use_hdr_src { 1.0 } else { 0.0 },
        ],
        sun_screen_dir: [
            sun_uv[0],
            sun_uv[1],
            sun_vis,
            if plan.enable_godrays && !strategic_map {
                1.0
            } else {
                0.0
            },
        ],
        fog_color_density: [fog_rgb[0], fog_rgb[1], fog_rgb[2], 0.0032],
        weather_combat: [
            extracted.atm.rain_level,
            extracted.atm.combat_haze,
            extracted.atm.blast_dust_veil,
            if plan.enable_bloom && !strategic_map {
                0.20
            } else {
                0.0
            },
        ],
        status_fx: if strategic_map {
            [0.0; 4]
        } else {
            [
                extracted.config.concussion_strength,
                extracted.config.medical_desat,
                extracted.config.uav_signal_noise,
                extracted.config.scope_dof_strength,
            ]
        },
        optics_flags: [
            optics_code,
            pack_post_optics_flags_y(
                plan.enable_atmosphere,
                extracted.strategic_map_active,
                extracted.config.optics,
            ),
            depth_copy.size.x,
            depth_copy.size.y,
        ],
        shock_rings,
    };
    queue.write_buffer(&gpu.final_u_buf, 0, bytemuck::bytes_of(&u));

    let Some((_, final_pipe)) = gpu.final_pipe.as_ref() else {
        return;
    };
    let Some(bloom_view) = gpu.bloom_mips.first().map(|m| &m.view) else {
        return;
    };

    if let (true, Some(hdr)) = (use_hdr_src, hdr_target.as_deref()) {
        let bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sector0_post_final_hdr_bg"),
            layout: &gpu.final_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: gpu.final_u_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&hdr.view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(bloom_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&depth_copy.view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&frame.targets[2]),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&heat_target.view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Sampler(&gpu.sampler),
                },
            ],
        });
        let mut pass = ctx
            .command_encoder()
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("sector0_post_final_pass"),
                color_attachments: &[Some(target.get_color_attachment())],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        pass.set_pipeline(final_pipe);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..3, 0..1);
    } else {
        // OFF preset with active status/NVG overlay: ping-pong ViewTarget directly.
        let post = target.post_process_write();
        let bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sector0_post_final_off_bg"),
            layout: &gpu.final_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: gpu.final_u_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(post.source),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(bloom_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&depth_copy.view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&frame.targets[2]),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&heat_target.view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Sampler(&gpu.sampler),
                },
            ],
        });
        let mut pass = ctx
            .command_encoder()
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("sector0_post_final_off_pass"),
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
        pass.set_pipeline(final_pipe);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bloom_mip_sizes_handle_odd_and_tiny_viewports() {
        assert_eq!(
            bloom_mip_sizes(UVec2::new(1280, 720), 4),
            vec![
                UVec2::new(640, 360),
                UVec2::new(320, 180),
                UVec2::new(160, 90),
                UVec2::new(80, 45),
            ]
        );
        let tiny = bloom_mip_sizes(UVec2::new(3, 2), 4);
        assert_eq!(tiny.len(), 4);
        for s in tiny {
            assert!(s.x >= 1 && s.y >= 1);
        }
    }

    #[test]
    fn test_strategic_map_post_flag_never_leaks_to_normal_or_flir() {
        assert_eq!(
            pack_post_optics_flags_y(true, false, OpticsMode::None),
            0b01
        );
        assert_eq!(pack_post_optics_flags_y(true, true, OpticsMode::None), 0b11);
        assert_eq!(
            pack_post_optics_flags_y(true, true, OpticsMode::FlirWhiteHot),
            0b01
        );
        assert_eq!(pack_post_optics_flags_y(true, true, OpticsMode::Nvg), 0b01);
    }
}
