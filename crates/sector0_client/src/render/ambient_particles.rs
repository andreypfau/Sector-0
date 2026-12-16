use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use mcrs_minecraft_render::sky::ExtractedSky;
use mcrs_minecraft_render::{CameraOrigin, FrameView, WorldPass};

use crate::render::atmosphere::Sector0AtmosphereState;
use crate::render::config::Sector0RenderConfig;
use crate::render::depth_copy::Sector0DepthCopy;
use crate::render::hdr_lighting::Sector0HdrTarget;
use crate::render::shadow_pass::ShadowAtlasGpu;
use crate::render::vfx_pass::rain::{Roofs, f32_to_f16_bits};

/// Common multiple of 16 (section), 24 (motes), 28 (ash), 32 (leaves), 160 (birds),
/// and 12/14 (Y boxes), and 0.8/0.6 * 3360 = 2688/2016 are exact multiples of 24/28/32.
const WRAP_PERIOD_I64: i64 = 3360;
const WRAP_PERIOD_F64: f64 = 3360.0;
const WRAP_PERIOD_F32: f32 = 3360.0;
const ROOF_GRID_DIM: u32 = 32;
const ROOF_CELL_BLOCKS: i32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct AmbientParticleUniforms {
    clip_from_relative: [[f32; 4]; 4],
    relative_from_clip: [[f32; 4]; 4],
    cam_right_mote: [f32; 4], // xyz = cam_right, w = mote_alpha_scale
    cam_up_sec_y: [f32; 4],   // xyz = cam_up, w = (camera_section.y * 16)
    cam_pos_time: [f32; 4],   // xyz = camera_offset, w = time_sec
    cam_mod_travel: [f32; 4], // xyz = cam_world mod 3360, w = wind_travel mod 3360
    wind_weather: [f32; 4],   // x = wind_x, y = wind_z, z = wind_sec, w = snow_cover
    env_params: [f32; 4],     // x = day_factor, y = rain, z = bird_base_y, w = combat_intensity
    roof_vp: [f32; 4],        // x = roof_rel_origin_x, y = roof_rel_origin_z, z = vp_w, w = vp_h
    fog_cell: [f32; 4],       // rgb = linear fog/horizon tint, w = roof_cell_blocks
    layer_ends: [u32; 4],     // [end0, end1, end2, end3]
}

/// Partitions `budget` into cumulative end indices `[end0, end1, end2, end3]` for
/// Layer 0 (45% motes), Layer 1 (25% leaves/dust), Layer 2 (15% ash/embers), Layer 3 (15% 5-bird flocks).
#[must_use]
pub(crate) fn partition_layer_budget(budget: u32) -> [u32; 4] {
    if budget == 0 {
        return [0; 4];
    }
    // Round bird layer down to a multiple of 5 so every flock has 5 complete birds.
    let l3 = ((budget * 15) / 100) / 5 * 5;
    let l2 = (budget * 15) / 100;
    let l1 = (budget * 25) / 100;
    let l0 = budget.saturating_sub(l1 + l2 + l3);
    [l0, l0 + l1, l0 + l1 + l2, budget]
}

fn sanitize_f32(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    let x = c.clamp(0.0, 1.0);
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

#[derive(Resource)]
pub(crate) struct ExtractedAmbientParticles {
    config: Sector0RenderConfig,
    world_shown: bool,
    tactical_overhead_active: bool,
    live_feed: bool,
    time_sec: f32,
    wind_sec: f32,
    wind_travel: f32,
    rain: f32,
    thunder: f32,
    combat_haze: f32,
    blast_dust_veil: f32,
    ground_mist_base_y: f32,
    snow_cover: f32,
    roof_origin_x: i32,
    roof_origin_z: i32,
    roof_grid: [u16; 1024],
}

impl Default for ExtractedAmbientParticles {
    fn default() -> Self {
        Self {
            config: Sector0RenderConfig::default(),
            world_shown: false,
            tactical_overhead_active: false,
            live_feed: false,
            time_sec: 0.0,
            wind_sec: 0.0,
            wind_travel: 0.0,
            rain: 0.0,
            thunder: 0.0,
            combat_haze: 0.0,
            blast_dust_veil: 0.0,
            ground_mist_base_y: 62.0,
            snow_cover: 0.0,
            roof_origin_x: -32,
            roof_origin_z: -32,
            roof_grid: [f32_to_f16_bits(-1000.0); 1024],
        }
    }
}

#[derive(Resource)]
pub(crate) struct AmbientParticlePipeline {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    uniform_buf: wgpu::Buffer,
    roof_tex: wgpu::Texture,
    roof_view: wgpu::TextureView,
    _fallback_occl_tex: wgpu::Texture,
    fallback_occl_view: wgpu::TextureView,
    fallback_occl_samp: wgpu::Sampler,
}

impl AmbientParticlePipeline {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sector0_ambient_particles_wgsl"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../shaders/ambient_particles.wgsl").into(),
            ),
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sector0_ambient_particles_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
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
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sector0_ambient_particles_layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sector0_ambient_particles_pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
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
                    // Preserve Sector0HdrTarget.a (smoke transmittance) so ambient motes/birds never punch holes in smoke.
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::SrcAlpha,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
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

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sector0_ambient_particles_uniforms"),
            size: std::mem::size_of::<AmbientParticleUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let roof_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sector0_ambient_roof_grid_32x32"),
            size: wgpu::Extent3d {
                width: ROOF_GRID_DIM,
                height: ROOF_GRID_DIM,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let roof_view = roof_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let fallback_occl_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sector0_ambient_fallback_smoke_occl"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let clear_occl: [u16; 4] = [
            f32_to_f16_bits(1.0e4),
            f32_to_f16_bits(1.0),
            f32_to_f16_bits(1.0e4),
            f32_to_f16_bits(1.0e4),
        ];
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &fallback_occl_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&clear_occl),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(8),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let fallback_occl_view =
            fallback_occl_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let fallback_occl_samp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sector0_ambient_fallback_smoke_occl_samp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        Self {
            pipeline,
            bgl,
            uniform_buf,
            roof_tex,
            roof_view,
            _fallback_occl_tex: fallback_occl_tex,
            fallback_occl_view,
            fallback_occl_samp,
        }
    }
}

pub struct Sector0AmbientParticlesPlugin;

impl Plugin for Sector0AmbientParticlesPlugin {
    fn build(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedAmbientParticles>()
            .add_systems(ExtractSchedule, extract_ambient_particles)
            .add_systems(
                Core3d,
                run_ambient_particles
                    .in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward)
                    .after(super::hdr_lighting::run_hdr_lighting)
                    // Ordered after `smoke::draw` via `smoke::SmokePlugin` (`.before(run_ambient_particles)`)
                    // and transitively via `run_vfx_pass`.
                    .after(super::vfx_pass::run_vfx_pass)
                    .before(super::post_chain::run_post_chain)
                    .before(mcrs_minecraft_gui_render::draw_gui),
            );
    }
}

fn extract_ambient_particles(
    main: Res<MainWorld>,
    mut extracted: ResMut<ExtractedAmbientParticles>,
    mut wind_travel: Local<f64>,
) {
    extracted.world_shown = main
        .get_resource::<mcrs_minecraft_gui_screen::WorldShown>()
        .is_none_or(|w| *w == mcrs_minecraft_gui_screen::WorldShown::Shown);
    extracted.tactical_overhead_active = main
        .get_resource::<crate::tactical::artillery::ArtilleryMapState>()
        .is_some_and(|a| a.open)
        || main
            .get_resource::<crate::tactical::uav::UavControlState>()
            .is_some_and(|u| u.tablet_open);
    extracted.live_feed = main
        .get_resource::<crate::tactical::uav::UavControlState>()
        .is_some_and(|u| u.live_feed_uav_id.is_some() && !extracted.tactical_overhead_active);

    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        extracted.config = *cfg;
    }
    if let Some(atm) = main.get_resource::<Sector0AtmosphereState>() {
        extracted.rain = sanitize_f32(atm.rain_level, 0.0, 1.0, 0.0);
        extracted.thunder = sanitize_f32(atm.thunder_level, 0.0, 1.0, 0.0);
        extracted.combat_haze = sanitize_f32(atm.combat_haze, 0.0, 1.0, 0.0);
        extracted.blast_dust_veil = sanitize_f32(atm.blast_dust_veil, 0.0, 1.0, 0.0);
        extracted.ground_mist_base_y = sanitize_f32(atm.ground_mist_base_y, -128.0, 512.0, 62.0);
        extracted.snow_cover = sanitize_f32(atm.snow_cover, 0.0, 1.0, 0.0);
    }

    let (dt, elapsed) = main
        .get_resource::<Time>()
        .map_or((0.0, 0.0), |t| (t.delta_secs_f64(), t.elapsed_secs()));
    extracted.time_sec = sanitize_f32(elapsed, 0.0, 1.0e7, 0.0);

    let wind_sec = super::wind::clock(&main);
    extracted.wind_sec = sanitize_f32(wind_sec as f32, 0.0, 1000.0, 0.0);

    // Integrate wind travel monotonically over frame intervals so gusts never jump particles back.
    if dt.is_finite() && dt > 0.0 {
        let clamped_dt = dt.min(0.25);
        let speed = 0.75 + 1.35 * f64::from(extracted.rain) + 1.85 * f64::from(extracted.thunder);
        *wind_travel = (*wind_travel + clamped_dt * speed).rem_euclid(WRAP_PERIOD_F64);
    }
    extracted.wind_travel = sanitize_f32(*wind_travel as f32, 0.0, WRAP_PERIOD_F32, 0.0);

    let plan = extracted.config.resolve();
    if plan.ambient_particle_budget == 0
        || !extracted.world_shown
        || !plan.use_hdr_pipeline
        || extracted.config.optics.is_active()
        || extracted.tactical_overhead_active
    {
        return;
    }

    if let Some(origin) = main.get_resource::<CameraOrigin>() {
        let cam_x = f64::from(origin.section.x) * 16.0 + f64::from(origin.offset.x);
        let cam_z = f64::from(origin.section.z) * 16.0 + f64::from(origin.offset.z);
        if cam_x.is_finite() && cam_z.is_finite() {
            // Snap 64x64-block roof grid origin to 2-block steps so roof lookups never jitter.
            let snapped_cx =
                (cam_x.floor() as i32).div_euclid(ROOF_CELL_BLOCKS) * ROOF_CELL_BLOCKS;
            let snapped_cz =
                (cam_z.floor() as i32).div_euclid(ROOF_CELL_BLOCKS) * ROOF_CELL_BLOCKS;
            let half_span = (ROOF_GRID_DIM as i32 / 2) * ROOF_CELL_BLOCKS;
            extracted.roof_origin_x = snapped_cx.saturating_sub(half_span);
            extracted.roof_origin_z = snapped_cz.saturating_sub(half_span);
        }
    }

    if let Some(roofs) = main.get_resource::<Roofs>() {
        roofs.export_roof_height_grid_32x32(
            extracted.roof_origin_x,
            extracted.roof_origin_z,
            ROOF_CELL_BLOCKS,
            &mut extracted.roof_grid,
        );
        if let Some(surface_ground) = estimate_terrain_ground_y(&extracted.roof_grid) {
            extracted.ground_mist_base_y = sanitize_f32(surface_ground, -128.0, 512.0, 62.0);
        }
    } else {
        extracted.roof_grid.fill(f32_to_f16_bits(-1000.0));
    }
}

fn f16_bits_to_f32(bits: u16) -> f32 {
    let sign = u32::from((bits >> 15) & 1);
    let exp = i32::from((bits >> 10) & 0x1F);
    let mant = u32::from(bits & 0x03FF);
    if exp == 0 {
        0.0
    } else if exp == 31 {
        f32::NAN
    } else {
        f32::from_bits((sign << 31) | (((exp + 112) as u32) << 23) | (mant << 13))
    }
}

/// Estimates true local terrain ground elevation (25th percentile of valid cached surface cells)
/// so elevated perches or rooftops never lift the ground dust/leaf altitude cap into midair.
fn estimate_terrain_ground_y(roof_grid: &[u16; 1024]) -> Option<f32> {
    let mut valid = Vec::with_capacity(64);
    for &bits in roof_grid {
        let y = f16_bits_to_f32(bits);
        if y.is_finite() && y > -500.0 {
            valid.push(y);
        }
    }
    if valid.is_empty() {
        return None;
    }
    valid.sort_by(f32::total_cmp);
    valid.get(valid.len() / 4).copied()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_ambient_particles(
    mut commands: Commands,
    extracted: Res<ExtractedAmbientParticles>,
    frame_view: Option<Res<FrameView>>,
    sky: Option<Res<ExtractedSky>>,
    depth_copy: Option<Res<Sector0DepthCopy>>,
    hdr_target: Option<Res<Sector0HdrTarget>>,
    smoke_occl: Option<Res<crate::render::smoke::SmokeOcclusionTarget>>,
    shadow_atlas: Option<Res<ShadowAtlasGpu>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipe_opt: Option<Res<AmbientParticlePipeline>>,
    mut details: super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    let plan = extracted.config.resolve();
    let budget = plan.ambient_particle_budget;
    if budget == 0
        || !extracted.world_shown
        || !plan.use_hdr_pipeline
        || extracted.config.optics.is_active()
        || extracted.tactical_overhead_active
    {
        return;
    }

    let wgpu_dev = device.wgpu_device();
    let wgpu_queue: &wgpu::Queue = &queue;
    let Some(pipe) = pipe_opt else {
        commands.insert_resource(AmbientParticlePipeline::new(wgpu_dev, wgpu_queue));
        return;
    };

    let (Some(frame_view), Some(depth_copy), Some(hdr_target), Some(shadow_atlas)) =
        (frame_view, depth_copy, hdr_target, shadow_atlas)
    else {
        return;
    };

    let clip_from_rel = Mat4::from_cols_array(&frame_view.clip_from_relative.to_cols_array());
    let rel_from_clip = clip_from_rel.inverse();
    if !clip_from_rel.is_finite() || !rel_from_clip.is_finite() {
        return;
    }

    let c0 = rel_from_clip.project_point3(Vec3::new(0.0, 0.0, 0.5));
    let cr = rel_from_clip.project_point3(Vec3::new(0.1, 0.0, 0.5));
    let cu = rel_from_clip.project_point3(Vec3::new(0.0, 0.1, 0.5));
    let cam_right = (cr - c0).normalize_or(Vec3::X);
    let cam_up = (cu - c0).normalize_or(Vec3::Y);
    if !cam_right.is_finite() || !cam_up.is_finite() {
        return;
    }

    let sec = frame_view.camera_section;
    let cam_off = Vec3::new(
        sanitize_f32(frame_view.camera_offset.x, -64.0, 64.0, 0.0),
        sanitize_f32(frame_view.camera_offset.y, -64.0, 64.0, 0.0),
        sanitize_f32(frame_view.camera_offset.z, -64.0, 64.0, 0.0),
    );
    let wrap_axis = |sec_coord: i32, offset: f32| -> f32 {
        let base = (i64::from(sec_coord) * 16).rem_euclid(WRAP_PERIOD_I64) as f32;
        (base + offset).rem_euclid(WRAP_PERIOD_F32)
    };
    let [mx, my, mz] = [
        wrap_axis(sec.x, cam_off.x),
        wrap_axis(sec.y, cam_off.y),
        wrap_axis(sec.z, cam_off.z),
    ];

    let day_factor = sky.as_deref().map_or(1.0, |s| {
        let [sun_a, ..] = s.uniform.angles;
        let [_, _, _, sky_l] = s.uniform.sky_light;
        sanitize_f32(
            super::atmosphere::field_daylight(sun_a, sky_l),
            0.0,
            1.0,
            1.0,
        )
    });
    let [fog_r, fog_g, fog_b] = if let Some(sky) = sky.as_deref() {
        let [fr, fg, fb, _] = sky.uniform.fog;
        [
            srgb_to_linear(sanitize_f32(fr, 0.02, 1.0, 0.72)),
            srgb_to_linear(sanitize_f32(fg, 0.02, 1.0, 0.83)),
            srgb_to_linear(sanitize_f32(fb, 0.02, 1.0, 0.96)),
        ]
    } else {
        [0.48, 0.62, 0.82]
    };

    let gust = 1.0 + 0.35 * (extracted.wind_sec * 1.65).sin();
    let wind_speed = (0.75 + 1.35 * extracted.rain + 1.85 * extracted.thunder) * gust;
    let wind_x = sanitize_f32(0.8 * wind_speed, -20.0, 20.0, 0.6);
    let wind_z = sanitize_f32(0.6 * wind_speed, -20.0, 20.0, 0.45);

    let roof_rel_origin_x = sanitize_f32(
        (i64::from(extracted.roof_origin_x) - i64::from(sec.x) * 16) as f32,
        -4096.0,
        4096.0,
        -32.0,
    );
    let roof_rel_origin_z = sanitize_f32(
        (i64::from(extracted.roof_origin_z) - i64::from(sec.z) * 16) as f32,
        -4096.0,
        4096.0,
        -32.0,
    );
    let terrain_ground_y = sanitize_f32(extracted.ground_mist_base_y, -128.0, 512.0, 62.0);
    let combat_intensity = sanitize_f32(
        extracted.combat_haze.max(extracted.blast_dust_veil),
        0.0,
        1.0,
        0.0,
    );
    let section_world_y = sanitize_f32((i64::from(sec.y) * 16) as f32, -2048.0, 2048.0, 0.0);

    let uniforms = AmbientParticleUniforms {
        clip_from_relative: clip_from_rel.to_cols_array_2d(),
        relative_from_clip: rel_from_clip.to_cols_array_2d(),
        cam_right_mote: [
            cam_right.x,
            cam_right.y,
            cam_right.z,
            if extracted.live_feed { 0.45 } else { 1.0 },
        ],
        cam_up_sec_y: [cam_up.x, cam_up.y, cam_up.z, section_world_y],
        cam_pos_time: [cam_off.x, cam_off.y, cam_off.z, extracted.time_sec],
        cam_mod_travel: [mx, my, mz, extracted.wind_travel],
        wind_weather: [wind_x, wind_z, extracted.wind_sec, extracted.snow_cover],
        env_params: [day_factor, extracted.rain, terrain_ground_y, combat_intensity],
        roof_vp: [
            roof_rel_origin_x,
            roof_rel_origin_z,
            hdr_target.size.x.max(1) as f32,
            hdr_target.size.y.max(1) as f32,
        ],
        fog_cell: [fog_r, fog_g, fog_b, ROOF_CELL_BLOCKS as f32],
        layer_ends: partition_layer_budget(budget),
    };
    queue.write_buffer(&pipe.uniform_buf, 0, bytemuck::bytes_of(&uniforms));

    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &pipe.roof_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(&extracted.roof_grid),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(ROOF_GRID_DIM * 2),
            rows_per_image: Some(ROOF_GRID_DIM),
        },
        wgpu::Extent3d {
            width: ROOF_GRID_DIM,
            height: ROOF_GRID_DIM,
            depth_or_array_layers: 1,
        },
    );

    let (smoke_occl_view, smoke_occl_samp) = smoke_occl
        .as_deref()
        .filter(|s| s.has_active_smoke)
        .map_or(
            (&pipe.fallback_occl_view, &pipe.fallback_occl_samp),
            |s| (&s.view, &s.sampler),
        );

    let bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_ambient_particles_bg"),
        layout: &pipe.bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: pipe.uniform_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: shadow_atlas.uniform_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&depth_copy.view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&pipe.roof_view),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(&shadow_atlas.view),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::Sampler(&shadow_atlas.cmp_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::TextureView(smoke_occl_view),
            },
            wgpu::BindGroupEntry {
                binding: 7,
                resource: wgpu::BindingResource::Sampler(smoke_occl_samp),
            },
        ],
    });

    let sample = details.begin(wgpu_dev, "ambient_particles");
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_ambient_particles_pass"),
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
            timestamp_writes: sample.as_ref().map(|s| s.writes()),
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(&pipe.pipeline);
    pass.set_bind_group(0, &bg, &[]);
    pass.draw(0..6, 0..budget);
    drop(pass);
    if let Some(s) = sample {
        s.finish(ctx.command_encoder());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f16_bits_to_f32(bits: u16) -> f32 {
        let sign = u32::from(bits & 0x8000) << 16;
        let exp = (bits >> 10) & 0x1F;
        let mant = u32::from(bits & 0x03FF);
        if exp == 0 {
            if mant == 0 {
                return f32::from_bits(sign);
            }
            let val = (mant as f32) * 2.0_f32.powi(-24);
            return if sign != 0 { -val } else { val };
        }
        if exp == 31 {
            return if mant == 0 {
                if sign != 0 { f32::NEG_INFINITY } else { f32::INFINITY }
            } else {
                f32::NAN
            };
        }
        let f_exp = (u32::from(exp) + 112) << 23;
        let f_mant = mant << 13;
        f32::from_bits(sign | f_exp | f_mant)
    }

    #[test]
    fn ambient_particle_uniforms_are_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<AmbientParticleUniforms>() % 16, 0);
        assert_eq!(std::mem::size_of::<AmbientParticleUniforms>(), 272);
    }

    #[test]
    fn f32_to_f16_bits_accuracy_and_nan_safety() {
        for expected in [-1000.0_f32, -60.0, 0.0, 64.5, 320.0] {
            let encoded = f32_to_f16_bits(expected);
            let decoded = f16_bits_to_f32(encoded);
            assert!(decoded.is_finite(), "expected finite decode for {expected}");
            assert!(
                (decoded - expected).abs() <= 0.5,
                "f16 round-trip error for {expected}: decoded={decoded} (bits={encoded:#06x})"
            );
        }
        // Exact checks for values representable without rounding in binary16.
        assert_eq!(f16_bits_to_f32(f32_to_f16_bits(-1000.0)), -1000.0);
        assert_eq!(f16_bits_to_f32(f32_to_f16_bits(-60.0)), -60.0);
        assert_eq!(f16_bits_to_f32(f32_to_f16_bits(0.0)), 0.0);
        assert_eq!(f16_bits_to_f32(f32_to_f16_bits(64.5)), 64.5);
        assert_eq!(f16_bits_to_f32(f32_to_f16_bits(320.0)), 320.0);

        // NaN maps to finite +0.0 (never leaks NaN into R16Float texture).
        let nan_bits = f32_to_f16_bits(f32::NAN);
        assert_eq!(nan_bits, 0);
        assert!(f16_bits_to_f32(nan_bits).is_finite());

        // Subnormal & overflow clamp stay finite and accurate.
        let sub = 2.0_f32.powi(-20);
        assert!((f16_bits_to_f32(f32_to_f16_bits(sub)) - sub).abs() < 1e-7);
        assert_eq!(f16_bits_to_f32(f32_to_f16_bits(100_000.0)), 65_504.0);
        assert_eq!(f16_bits_to_f32(f32_to_f16_bits(-100_000.0)), -65_504.0);

        // Roof grid export clamps cell_blocks <= 0 and fills missing columns with -1000.0.
        let roofs = Roofs::default();
        let mut grid = [0u16; 1024];
        roofs.export_roof_height_grid_32x32(-32, -32, 0, &mut grid);
        let sentinel = f32_to_f16_bits(-1000.0);
        assert!(grid.iter().all(|&bits| bits == sentinel));
    }

    #[test]
    fn layer_partitioning_sums_to_budget_and_aligns_bird_flocks() {
        for budget in [0u32, 1, 17, 100, 384, 500, 1024] {
            let [e0, e1, e2, e3] = partition_layer_budget(budget);
            assert!(e0 <= e1 && e1 <= e2 && e2 <= e3);
            assert_eq!(e3, budget);
            let counts = [e0, e1 - e0, e2 - e1, e3 - e2];
            assert_eq!(counts.iter().sum::<u32>(), budget);
            assert_eq!(counts[3] % 5, 0, "bird layer must contain complete 5-bird flocks");
        }
        assert_eq!(partition_layer_budget(384), [176, 272, 329, 384]);
        assert_eq!(partition_layer_budget(1024), [465, 721, 874, 1024]);
    }

    #[test]
    fn ambient_particles_wgsl_validates_with_naga() {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};

        let src = include_str!("../shaders/ambient_particles.wgsl");
        let module = wgpu::naga::front::wgsl::parse_str(src).unwrap_or_else(|e| {
            panic!(
                "ambient_particles.wgsl parse error:\n{}",
                e.emit_to_string(src)
            )
        });
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| {
                panic!(
                    "ambient_particles.wgsl validation error:\n{}",
                    e.emit_to_string(src)
                )
            });
        for ep in ["vs_main", "fs_main"] {
            assert!(
                module.entry_points.iter().any(|e| e.name == ep),
                "ambient_particles.wgsl missing entry point {ep}"
            );
        }
    }

    #[test]
    fn estimate_terrain_ground_y_ignores_isolated_perches_and_unloaded_cells() {
        let mut grid = [f32_to_f16_bits(-1000.0); 1024];
        assert_eq!(estimate_terrain_ground_y(&grid), None);
        for cell in grid.iter_mut().take(63) {
            *cell = f32_to_f16_bits(-60.0);
        }
        grid[63] = f32_to_f16_bits(-33.0);
        let est = estimate_terrain_ground_y(&grid).expect("valid surface cells present");
        assert!((est - (-60.0)).abs() < 0.25, "expected -60.0, got {est}");
    }
}
