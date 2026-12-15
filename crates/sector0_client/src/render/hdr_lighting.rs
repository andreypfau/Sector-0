mod cabin;

use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssets;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::GpuImage;
use bevy::render::view::ViewTarget;
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bevy::render::{Render, RenderSystems};
use bytemuck::{Pod, Zeroable};
use glam::Mat4;
use mcrs_minecraft_render::sky::{ExtractedSky, SkyEffects};
use mcrs_minecraft_render::{CameraOrigin, DeferredFrame, FrameView, WorldPass};

use crate::render::atmosphere::Sector0AtmosphereState;
use crate::render::config::{OpticsMode, Sector0RenderConfig, Sector0ShaderPreset};
use crate::render::depth_copy::Sector0DepthCopy;
use crate::render::light_cluster::{GpuLightCluster, MAX_LIGHTS_PER_TILE, run_light_cull};
use crate::render::shadow_pass::ShadowAtlasGpu;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct HdrLightingUniforms {
    relative_from_clip: [[f32; 4]; 4],
    camera_offset_time: [f32; 4],
    viewport_tiles: [u32; 4],
    light_flags: [u32; 4],
    sun_color_day: [f32; 4],
    sky_ambient: [f32; 4],
    fog_color_density: [f32; 4],
    fog_params: [f32; 4],
    feed_horizon: [f32; 4],
    stars: [f32; 4],
    cover: [f32; 4],
    moon: [f32; 4],
    cab: cabin::CabLight,
    storm_fx: [f32; 4], // x = cloud_cover, y = lightning_flash, z = lightning_close, w = pad
}

/// Fade before the rectangular edge of the streamed world in either palette.
pub(super) fn feed_horizon(chunks: f32) -> [f32; 4] {
    let range = chunks.max(2.0) * 16.0;
    [range * 0.62, range * 0.94, 0.0, 0.0]
}

/// Full-resolution linear `Rgba16Float` HDR scene buffer produced by `hdr_lighting` and consumed
/// by `decal_pass`, `water_pass`, `vfx_pass`, and `post_chain`.
#[derive(Resource)]
pub struct Sector0HdrTarget {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub size: UVec2,
}

impl Sector0HdrTarget {
    pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

    pub fn create(device: &wgpu::Device, size: UVec2) -> Self {
        let size = size.max(UVec2::ONE);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sector0_hdr_scene"),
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
        Self {
            texture,
            view,
            size,
        }
    }

    pub fn ensure_size(&mut self, device: &wgpu::Device, size: UVec2) {
        let size = size.max(UVec2::ONE);
        if self.size != size {
            *self = Self::create(device, size);
        }
    }
}

#[derive(Resource, Default)]
pub(crate) struct ExtractedHdrEnv {
    config: Sector0RenderConfig,
    wetness: f32,
    rain: f32,
    thunder: f32,
    cloud_cover: f32,
    lightning_flash: f32,
    lightning_close: f32,
    pane_rain: f32,
    blizzard_haze: f32,
    time_sec: f32,
    cam_world_y: f32,
    ground_mist_base_y: f32,
    combat_haze: f32,
    world_shown: bool,
    view_distance_chunks: f32,
    tactical_overhead_active: bool,
    live_feed: bool,
    cab: Option<(u32, cabin::CabLight)>,
    stars: [f32; 4],
}

#[derive(Resource)]
pub(crate) struct HdrLightingPipeline {
    pipeline: wgpu::RenderPipeline,
    bgl0: wgpu::BindGroupLayout,
    bgl1: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform_buffer: wgpu::Buffer,
}

pub struct Sector0HdrLightingPlugin;

impl ExtractedHdrEnv {
    pub(super) fn render_plan(&self) -> super::config::ResolvedRenderPlan {
        self.config.resolve()
    }

    pub(super) fn cab_vehicle(&self) -> Option<u32> {
        self.cab.map(|(id, _)| id)
    }

    pub(super) fn pane_drops(&self) -> f32 {
        self.pane_rain.clamp(0., 1.)
    }

    pub(super) fn cab_frame(&self) -> [u32; 4] {
        let Some(id) = self.cab_vehicle() else {
            return [0; 4];
        };
        [id, 1, self.time_sec.to_bits(), self.pane_drops().to_bits()]
    }

    pub(super) fn cab_rain(&self) -> f32 {
        self.rain.clamp(0., 1.)
    }

    fn read_atmosphere(&mut self, atm: &Sector0AtmosphereState) {
        self.wetness = atm.wetness;
        self.rain = atm.rain_level;
        self.thunder = atm.thunder_level;
        self.cloud_cover = atm.cloud_cover;
        self.lightning_flash = atm.lightning_flash;
        self.lightning_close = atm.lightning_close;
        self.pane_rain = atm.liquid_precipitation();
        self.blizzard_haze = atm.blizzard_haze;
        self.ground_mist_base_y = atm.ground_mist_base_y;
        self.combat_haze = atm.combat_haze;
    }

    /// Overhead cloud cover remains visible through windows and under roofs.
    /// Sensor palettes and the tactical map own their own backdrop.
    fn sky_veil(&self) -> [f32; 2] {
        if self.tactical_overhead_active
            || !self.field_lighting()
            || self.config.preset == Sector0ShaderPreset::Off
        {
            return [0., 0.];
        }
        let rain = self.rain.clamp(0., 1.);
        [rain, rain * self.thunder.clamp(0., 1.)]
    }

    fn field_lighting(&self) -> bool {
        !self.config.optics.is_active()
    }
}

/// xy rotates the direction into the same celestial frame as the native sky.
/// z tracks the dimension's own twilight curve. The clock may be paused.
fn night_sky(cfg: &Sector0RenderConfig, angles: [f32; 4], rain: f32) -> Option<[f32; 4]> {
    let [_, _, angle, light] = angles;
    if cfg.optics.is_active() || !angle.is_finite() || !light.is_finite() || !rain.is_finite() {
        return None;
    }
    let level = match cfg.preset {
        Sector0ShaderPreset::Off => return None,
        Sector0ShaderPreset::Low => 1.,
        Sector0ShaderPreset::Medium => 2.,
        Sector0ShaderPreset::High => 3.,
    };
    let (sin, cos) = angle.sin_cos();
    let visibility = (light / 0.6).clamp(0., 1.).powi(2) * (1. - rain.clamp(0., 1.)).powi(2);
    Some([cos, sin, visibility, level])
}

// The renderer extracts a fresh copy each frame. Skip the native star draw
// only while replacing it, retaining all other sky layers and the Off path.
fn prepare_night_sky(mut env: ResMut<ExtractedHdrEnv>, sky: Option<ResMut<ExtractedSky>>) {
    env.stars = [0.; 4];
    let Some(mut sky) = sky else { return };
    if env.world_shown
        && sky.effects.contains(SkyEffects::STARS)
        && let Some(field) = night_sky(&env.config, sky.uniform.angles, env.rain)
    {
        env.stars = field;
        sky.uniform.angles[3] = 0.;
    }
}

impl Plugin for Sector0HdrLightingPlugin {
    fn build(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedHdrEnv>()
            .add_systems(
                Render,
                prepare_night_sky
                    .after(super::shadow_pass::correct_sky_angles)
                    .before(RenderSystems::Prepare),
            )
            .add_systems(ExtractSchedule, extract_hdr_env)
            .add_systems(
                Core3d,
                run_hdr_lighting
                    .in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward)
                    .after(run_light_cull)
                    .before(mcrs_minecraft_gui_render::draw_gui),
            );
    }
}

fn extract_hdr_env(
    main: Res<MainWorld>,
    mut extracted: ResMut<ExtractedHdrEnv>,
    mut smooth_pane_rain: Local<f32>,
) {
    extracted.world_shown = main
        .get_resource::<mcrs_minecraft_gui_screen::WorldShown>()
        .is_none_or(|w| *w == mcrs_minecraft_gui_screen::WorldShown::Shown);
    extracted.view_distance_chunks = main
        .get_resource::<mcrs_minecraft_client_world::player_view::RequestedViewDistance>()
        .map(|r| f32::from(r.0))
        .unwrap_or(16.0);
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
        extracted.read_atmosphere(atm);
    }
    extracted.cab = cabin::extract(&main, &extracted);
    let dt = main.get_resource::<Time>().map_or(0.016, Time::delta_secs).clamp(0.0, 0.25);
    let target_pane = if !extracted.config.sun_rays_and_weather
        || (extracted.cab.is_some() && super::vfx_pass::rain::camera_sheltered(&main))
    {
        0.0
    } else {
        extracted.pane_rain
    };
    let rate = if target_pane > *smooth_pane_rain { 2.8 } else { 0.55 };
    *smooth_pane_rain += (target_pane - *smooth_pane_rain) * (1.0 - (-dt * rate).exp());
    if *smooth_pane_rain < 0.002 && target_pane == 0.0 {
        *smooth_pane_rain = 0.0;
    }
    extracted.pane_rain = *smooth_pane_rain;
    if let Some(origin) = main.get_resource::<CameraOrigin>() {
        extracted.cam_world_y = (origin.section.y * 16) as f32 + origin.offset.y;
    }
    if let Some(time) = main.get_resource::<Time>() {
        extracted.time_sec = time.elapsed_secs();
    }
}

fn create_hdr_lighting_pipeline(device: &wgpu::Device) -> HdrLightingPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_hdr_lighting_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/hdr_lighting.wgsl").into()),
    });

    let tex_2d = |binding: u32, filterable: bool| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };

    let bgl0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_hdr_lighting_bgl0"),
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
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            tex_2d(2, false),
            tex_2d(3, false),
            tex_2d(4, false),
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            tex_2d(6, true),
            tex_2d(8, false),
            wgpu::BindGroupLayoutEntry {
                binding: 7,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });

    let bgl1 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_hdr_lighting_bgl1"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });

    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_hdr_lighting_layout"),
        bind_group_layouts: &[Some(&bgl0), Some(&bgl1)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_hdr_lighting_pipeline"),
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
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: Sector0HdrTarget::FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("sector0_hdr_sky_sampler"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_hdr_lighting_uniforms"),
        size: std::mem::size_of::<HdrLightingUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    HdrLightingPipeline {
        pipeline,
        bgl0,
        bgl1,
        sampler,
        uniform_buffer,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_hdr_lighting(
    mut commands: Commands,
    view: ViewQuery<&ViewTarget>,
    env: Res<ExtractedHdrEnv>,
    frame: Option<Res<DeferredFrame>>,
    frame_view: Option<Res<FrameView>>,
    sky: Option<Res<ExtractedSky>>,
    images: Res<RenderAssets<GpuImage>>,
    depth_copy: Option<Res<Sector0DepthCopy>>,
    shadow_atlas: Option<Res<ShadowAtlasGpu>>,
    light_cluster: Option<Res<GpuLightCluster>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipe_opt: Option<Res<HdrLightingPipeline>>,
    hdr_opt: Option<ResMut<Sector0HdrTarget>>,
    mut details: super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    let wgpu_dev = device.wgpu_device();
    let Some(depth_copy) = depth_copy else {
        return;
    };
    if pipe_opt.is_none() || hdr_opt.is_none() {
        commands.insert_resource(create_hdr_lighting_pipeline(wgpu_dev));
        commands.insert_resource(Sector0HdrTarget::create(wgpu_dev, depth_copy.size));
        return;
    }
    let plan = env.config.resolve();
    if !env.world_shown || !plan.use_hdr_pipeline {
        return;
    }
    let (
        Some(frame),
        Some(frame_view),
        Some(shadow_atlas),
        Some(light_cluster),
        Some(pipe),
        Some(mut hdr_target),
    ) = (
        frame,
        frame_view,
        shadow_atlas,
        light_cluster,
        pipe_opt,
        hdr_opt,
    )
    else {
        return;
    };

    hdr_target.ensure_size(wgpu_dev, depth_copy.size);
    let target = view.into_inner();

    let clip_from_rel = Mat4::from_cols_array(&frame_view.clip_from_relative.to_cols_array());
    let rel_from_clip = clip_from_rel.inverse();

    let (sun_color, sky_amb, fog_rgb, day_factor) = if let Some(sky) = sky.as_deref() {
        let day = if env.field_lighting() {
            super::atmosphere::field_daylight(sky.uniform.angles[0], sky.uniform.sky_light[3])
        } else {
            super::atmosphere::daylight(sky.uniform.angles[0])
        };
        let clamp_f = |v: f32, lo: f32, hi: f32, fb: f32| {
            if v.is_finite() { v.clamp(lo, hi) } else { fb }
        };
        let dusk = (4.0 * day * (1.0 - day)).clamp(0.0, 1.0);
        let warm = [
            0.22 + 0.78 * day + 0.14 * dusk,
            0.28 + 0.68 * day - 0.04 * dusk,
            0.42 + 0.46 * day - 0.14 * dusk,
        ];
        // Modulate cool sky hemisphere bounce by both tint luminance AND vanilla `sky_light[3]`
        // (`SkyLightFactor`: 1.0 day -> 0.24 midnight) so night sky ambient actually darkens.
        let sky_factor = clamp_f(sky.uniform.sky_light[3], 0.0, 1.0, day);
        let sky_tint_luma = (clamp_f(sky.uniform.sky_light[0], 0.0, 1.0, 0.85)
            + clamp_f(sky.uniform.sky_light[1], 0.0, 1.0, 0.85)
            + clamp_f(sky.uniform.sky_light[2], 0.0, 1.0, 0.85))
            / 3.0;
        let sky_scale = sky_tint_luma * sky_factor.powf(1.25) * (0.28 + 0.72 * day);
        let amb = [
            0.34 * sky_scale + 0.036,
            0.44 * sky_scale + 0.048,
            0.62 * sky_scale + 0.074,
        ];
        // `mcrs` stores sky.uniform.fog in sRGB — linearize once so distance fog matches linear sky.
        let srgb_to_lin = |c: f32| {
            let x = c.clamp(0.0, 1.0);
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        let fog = [
            srgb_to_lin(clamp_f(sky.uniform.fog[0], 0.005, 1.0, 0.72)),
            srgb_to_lin(clamp_f(sky.uniform.fog[1], 0.006, 1.0, 0.83)),
            srgb_to_lin(clamp_f(sky.uniform.fog[2], 0.010, 1.0, 0.96)),
        ];
        (warm, amb, fog, day)
    } else {
        (
            [1.05, 0.97, 0.86],
            [0.46, 0.58, 0.78],
            [0.52, 0.68, 0.86],
            1.0,
        )
    };
    let snow_veil = if plan.enable_atmosphere
        && env.config.optics == OpticsMode::None
        && !env.tactical_overhead_active
    {
        env.blizzard_haze.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let blizzard_storm = ((snow_veil - 0.42) / 0.58).clamp(0.0, 1.0);
    let fog_rgb = if snow_veil > 0.001 {
        let day_scale = 0.20 + 0.80 * day_factor;
        let snow_col = [
            (0.74 + 0.04 * blizzard_storm) * day_scale,
            (0.80 + 0.03 * blizzard_storm) * day_scale,
            (0.88 + 0.03 * blizzard_storm) * day_scale,
        ];
        let blend = (snow_veil * 0.84 + blizzard_storm * 0.08).clamp(0.0, 0.94);
        [
            fog_rgb[0] + (snow_col[0] - fog_rgb[0]) * blend,
            fog_rgb[1] + (snow_col[1] - fog_rgb[1]) * blend,
            fog_rgb[2] + (snow_col[2] - fog_rgb[2]) * blend,
        ]
    } else {
        fog_rgb
    };
    let fog_density = if plan.enable_atmosphere
        && env.config.optics == OpticsMode::None
        && !env.tactical_overhead_active
    {
        // Scale atmospheric fog gently with render distance so 50-chunk vistas stay readable.
        let vd = env.view_distance_chunks.max(12.0);
        let base = ((0.0014 + 0.0044 * env.rain) * (14.0 / vd).powf(0.75)).clamp(0.00045, 0.006);
        let snow_add = snow_veil * (0.0085 + 0.020 * snow_veil) + blizzard_storm * 0.015;
        (base + snow_add).clamp(0.00045, 0.046)
    } else {
        0.0
    };

    let strategic_map_flag =
        u32::from(env.tactical_overhead_active && env.config.optics == OpticsMode::None);
    let flags_w = u32::from(target.main_texture_format().is_srgb())
        | (strategic_map_flag << 1)
        | (u32::from(env.field_lighting()) << 2);

    let cloud_image = sky
        .as_deref()
        .filter(|s| s.effects.contains(SkyEffects::CLOUDS))
        .and_then(|s| images.get(s.clouds));
    // Keep block precision for the cloud mask at large world coordinates.
    let mut cover = [0.; 4];
    let mut moon = [0., 0., 0., snow_veil];
    if let Some(sky) = sky.as_deref() {
        let (s, c) = sky.uniform.angles[1].sin_cos();
        moon = [-s, c, 0., snow_veil];
        if let Some(img) = cloud_image {
            let sec = frame_view.camera_section;
            let off = frame_view.camera_offset;
            let [height, drift, range, _] = sky.uniform.cloud;
            let periodic = |n: i32, delta: f32, drift: f32, dimension: u32| {
                (f64::from(n) * 16. + f64::from(delta) + f64::from(drift))
                    .rem_euclid(12. * f64::from(dimension.max(1))) as f32
            };
            cover = [
                periodic(sec.x, off.x, drift, img.texture_descriptor.size.width),
                periodic(sec.z, off.z, 3.96, img.texture_descriptor.size.height),
                height - (sec.y as f32 * 16. + off.y),
                range,
            ];
        }
    }

    let storm_fx = if plan.enable_atmosphere
        && env.config.optics == OpticsMode::None
        && !env.tactical_overhead_active
    {
        [
            env.cloud_cover.clamp(0.0, 1.0),
            env.lightning_flash.clamp(0.0, 1.0),
            env.lightning_close.clamp(0.0, 1.0),
            0.0,
        ]
    } else {
        [0.0; 4]
    };
    let u = HdrLightingUniforms {
        stars: env.stars,
        cab: env.cab.map(|(_, c)| c).unwrap_or_default(),
        storm_fx,
        cover,
        moon,
        relative_from_clip: rel_from_clip.to_cols_array_2d(),
        camera_offset_time: [
            frame_view.camera_offset.x,
            frame_view.camera_offset.y,
            frame_view.camera_offset.z,
            env.time_sec,
        ],
        viewport_tiles: [
            hdr_target.size.x,
            hdr_target.size.y,
            light_cluster.tile_grid.x,
            light_cluster.tile_grid.y,
        ],
        light_flags: [
            light_cluster.active_light_count,
            u32::from(plan.use_tiled_culling),
            MAX_LIGHTS_PER_TILE,
            flags_w,
        ],
        sun_color_day: [sun_color[0], sun_color[1], sun_color[2], day_factor],
        sky_ambient: [sky_amb[0], sky_amb[1], sky_amb[2], env.wetness],
        fog_color_density: [fog_rgb[0], fog_rgb[1], fog_rgb[2], fog_density],
        feed_horizon: {
            let [start, end, ..] = if env.live_feed && fog_density > 0.0 {
                feed_horizon(env.view_distance_chunks)
            } else {
                [0.0; 4]
            };
            let [veil, storm] = env.sky_veil();
            [start, end, veil, storm]
        },
        fog_params: [
            env.cam_world_y,
            env.ground_mist_base_y,
            env.rain,
            env.combat_haze,
        ],
    };
    queue.write_buffer(&pipe.uniform_buffer, 0, bytemuck::bytes_of(&u));

    let bg0 = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_hdr_lighting_bg0"),
        layout: &pipe.bgl0,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: pipe.uniform_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: shadow_atlas.uniform_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&frame.targets[0]),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&frame.targets[1]),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(&frame.targets[2]),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::TextureView(&depth_copy.view),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::TextureView(target.main_texture_view()),
            },
            wgpu::BindGroupEntry {
                binding: 7,
                resource: wgpu::BindingResource::Sampler(&pipe.sampler),
            },
            wgpu::BindGroupEntry {
                binding: 8,
                resource: wgpu::BindingResource::TextureView(
                    cloud_image.map_or(target.main_texture_view(), |img| &img.texture_view),
                ),
            },
        ],
    });

    let bg1 = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_hdr_lighting_bg1"),
        layout: &pipe.bgl1,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&shadow_atlas.view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&shadow_atlas.cmp_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: light_cluster.lights_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: light_cluster.tile_counts_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: light_cluster.tile_indices_buffer.as_entire_binding(),
            },
        ],
    });

    let gpu_time = details.begin(wgpu_dev, "lighting");
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_hdr_lighting_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &hdr_target.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: gpu_time.as_ref().map(|sample| sample.writes()),
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(&pipe.pipeline);
    pass.set_bind_group(0, &bg0, &[]);
    pass.set_bind_group(1, &bg1, &[]);
    pass.draw(0..3, 0..1);
    drop(pass);
    if let Some(sample) = gpu_time {
        sample.finish(ctx.command_encoder());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn night_sky_follows_the_world_clock_and_fades_without_randomness() {
        let cfg = Sector0RenderConfig::default();
        let angles = [3., 0., 0.8, 0.6];
        let field = night_sky(&cfg, angles, 0.).unwrap();
        assert!((field[0] - 0.8_f32.cos()).abs() < 1e-5);
        assert!((field[1] - 0.8_f32.sin()).abs() < 1e-5);
        assert!(field[2] > 0.8);
        let dusk = night_sky(&cfg, [3., 0., 0.8, 0.3], 0.).unwrap();
        assert!((dusk[2] - 0.25).abs() < 0.001);
        let cloudy = night_sky(&cfg, angles, 0.5).unwrap();
        assert!(cloudy[2] < field[2] && cloudy[2] > 0.);
        assert_eq!(night_sky(&cfg, angles, 1.).unwrap()[2], 0.);
        assert_eq!(night_sky(&cfg, [0.; 4], 0.).unwrap()[2], 0.);
        for invalid in [f32::NAN, f32::INFINITY] {
            assert!(night_sky(&cfg, [0., 0., invalid, 0.5], 0.).is_none());
        }
        let mut mode = cfg;
        mode.preset = Sector0ShaderPreset::Medium;
        assert!(night_sky(&mode, angles, 0.).unwrap()[3] < field[3]);
        mode.preset = Sector0ShaderPreset::Off;
        assert!(night_sky(&mode, angles, 0.).is_none());
        mode = cfg;
        mode.optics = OpticsMode::FlirWhiteHot;
        assert!(night_sky(&mode, angles, 0.).is_none());
    }

    #[test]
    fn rain_tints_normal_sky_and_live_views_without_fog_or_a_wet_camera_lens() {
        let mut env = ExtractedHdrEnv::default();
        let mut sky = Sector0AtmosphereState::default();
        sky.set_rain_cover_target(0.);
        for (rain, storm) in [(0., 0.), (0.5, 0.), (1., 0.), (1., 1.), (0., 1.)] {
            for _ in 0..65 {
                sky.step(0.1, rain, storm, None);
            }
            env.read_atmosphere(&sky);
            for live in [false, true] {
                env.live_feed = live;
                let [r, t] = env.sky_veil();
                assert!((r - rain).abs() < 0.001 && (t - rain * storm).abs() < 0.001);
            }
        }
        sky.step(1., 1., 1., None);
        env.read_atmosphere(&sky);
        env.tactical_overhead_active = true;
        assert_eq!(env.sky_veil(), [0., 0.]);
        env.tactical_overhead_active = false;
        env.config.optics = OpticsMode::FlirWhiteHot;
        assert_eq!(env.sky_veil(), [0., 0.]);
        env.config.optics = OpticsMode::None;
        env.config.preset = Sector0ShaderPreset::Off;
        assert_eq!(env.sky_veil(), [0., 0.]);
    }

    #[test]
    fn droplets_on_cabin_glass_follow_local_rain_not_snow_or_global_weather() {
        let mut sky = Sector0AtmosphereState::default();
        let mut env = ExtractedHdrEnv::default();
        for (rain, cover, snow, expected) in [
            (0., 1., 0., 0.),
            (1., 1., 0., 1.),
            (1., 0., 0., 0.),
            (1., 1., 1., 0.),
            (0.8, 0.5, 0., 0.4),
        ] {
            sky.set_rain_cover_target(cover);
            sky.set_snow_cover_target(snow);
            for _ in 0..65 {
                sky.step(0.1, rain, 0., None);
                env.read_atmosphere(&sky);
            }
            assert!((env.pane_drops() - expected).abs() < 0.001);
            assert!((env.cab_rain() - rain).abs() < 0.001);
        }
    }

    #[test]
    fn wet_stone_outlasts_the_rain_but_not_the_dry_interval() {
        let mut sky = Sector0AtmosphereState::default();
        let mut env = ExtractedHdrEnv::default();
        for _ in 0..100 {
            sky.step(0.1, 1., 0., Some(0.));
        }
        for _ in 0..20 {
            sky.step(0.1, 0., 0., Some(0.));
        }
        env.read_atmosphere(&sky);
        assert!(env.rain < 0.01 && env.wetness > 0.7);
        for _ in 0..1200 {
            sky.step(0.1, 0., 0., Some(0.));
        }
        env.read_atmosphere(&sky);
        assert!(env.wetness < 0.01);
    }

    #[test]
    fn visible_light_matches_across_world_map_and_feed_but_not_sensor_modes() {
        let mut env = ExtractedHdrEnv::default();
        assert!(env.field_lighting());
        env.tactical_overhead_active = true;
        assert!(env.field_lighting());
        env.tactical_overhead_active = false;
        env.live_feed = true;
        assert!(env.field_lighting());
        for mode in [OpticsMode::Nvg, OpticsMode::FlirWhiteHot] {
            env.config.optics = mode;
            assert!(!env.field_lighting());
        }
    }

    #[test]
    fn g5_lighting_shaders_preserve_snow_headroom_dark_face_detail_and_single_tonemap() {
        use wgpu::naga::{
            front::wgsl,
            valid::{Capabilities, ValidationFlags, Validator},
        };
        let hdr_src = include_str!("../shaders/hdr_lighting.wgsl");
        let vm_src = include_str!("../shaders/viewmodel.wgsl");
        let post_src = format!(
            "{}\n{}",
            include_str!("../shaders/camera_feed.wgsl"),
            include_str!("../shaders/post_final.wgsl")
        );
        for (name, src) in [
            ("hdr_lighting.wgsl", hdr_src),
            ("viewmodel.wgsl", vm_src),
            ("geo_gbuffer.wgsl", include_str!("../shaders/geo_gbuffer.wgsl")),
            ("post_final+camera_feed.wgsl", post_src.as_str()),
        ] {
            let module = wgsl::parse_str(src)
                .unwrap_or_else(|e| panic!("{name}:\n{}", e.emit_to_string(src)));
            Validator::new(ValidationFlags::all(), Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{name}:\n{}", e.emit_to_string(src)));
        }
        assert!(
            hdr_src.contains("bright_albedo"),
            "hdr_lighting.wgsl must protect bright snow/white planes from bloom blowout"
        );
        assert_eq!(
            post_src.matches("field_tonemap(").count(),
            2,
            "post_final.wgsl must apply field_tonemap strictly once"
        );
    }
}
