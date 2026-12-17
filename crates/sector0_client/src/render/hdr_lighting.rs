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

pub(crate) const FLAG_LIVE_FEED: u32 = 1 << 3;
pub(crate) const FLAG_ENABLE_SSCS: u32 = 1 << 4;
pub(crate) const FLAG_SSCS_HIGH: u32 = 1 << 5;
pub(crate) const FLAG_ENABLE_PUDDLE_RIPPLES: u32 = 1 << 6;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct HdrLightingUniforms {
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
    clip_from_relative: [[f32; 4]; 4],
    world_origin_sun: [f32; 4], // xy = (camera_section.xz * 16).rem_euclid(4096), z = true_sun_cos, w = true_sun_sin
    atmos_scatter: [f32; 4],    // rgb = Mie halo/haze tint, w = Mie g
    mist_layers: [f32; 4],      // x = ground mist density, y = altitude haze density, z = wind drift, w = twilight_dusk_01
    grade_surface: [f32; 4],    // x = cloud_shadow_strength, y = macro_var_strength, z = puddle_strength, w = gtao_strength
    sky_horizon_tint: [f32; 4], // rgb = Rayleigh horizon tint, w = foliage SSS strength
}

#[cfg(test)]
pub(crate) const HDR_LIGHTING_UNIFORMS_SIZE: usize = std::mem::size_of::<HdrLightingUniforms>();

pub(crate) fn shader_source() -> String {
    [
        include_str!("../shaders/hdr_lighting.wgsl"),
        "\n",
        include_str!("../shaders/hdr_lighting_shadows.wgsl"),
        "\n",
        include_str!("../shaders/hdr_lighting_atmos.wgsl"),
        "\n",
        include_str!("../shaders/hdr_lighting_surface.wgsl"),
    ]
    .concat()
}

fn clamp_finite(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)]
}

fn srgb_to_linear_channel(c: f32) -> f32 {
    let x = clamp_finite(c, 0.0, 1.0, 0.0);
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

fn pack_hdr_flags_w(
    is_srgb: bool,
    env: &ExtractedHdrEnv,
    plan: &super::config::ResolvedRenderPlan,
) -> u32 {
    let strategic_map = env.tactical_overhead_active && env.config.optics == OpticsMode::None;
    let rain = clamp_finite(env.rain, 0.0, 1.0, 0.0);
    let mut flags = u32::from(is_srgb)
        | (u32::from(strategic_map) << 1)
        | (u32::from(env.field_lighting()) << 2);
    if env.live_feed {
        flags |= FLAG_LIVE_FEED;
    }
    if plan.enable_sscs && !env.tactical_overhead_active {
        flags |= FLAG_ENABLE_SSCS;
    }
    if plan.sscs_high && !env.tactical_overhead_active {
        flags |= FLAG_SSCS_HIGH;
    }
    if plan.enable_puddle_ripples && rain > 0.05 && !env.tactical_overhead_active {
        flags |= FLAG_ENABLE_PUDDLE_RIPPLES;
    }
    flags
}

fn compute_grade_surface_and_sss(
    env: &ExtractedHdrEnv,
    plan: &super::config::ResolvedRenderPlan,
) -> ([f32; 4], f32) {
    let strategic_map = env.tactical_overhead_active && env.config.optics == OpticsMode::None;
    let cloud_shadow = if plan.enable_cloud_shadows && !strategic_map {
        0.48
    } else {
        0.0
    };
    let macro_var = if plan.enable_macro_var && !strategic_map {
        1.0
    } else {
        0.0
    };
    let puddles = if !plan.enable_puddles || strategic_map {
        0.0
    } else if plan.enable_puddle_ripples {
        1.0
    } else {
        0.65
    };
    let gtao = if !plan.enable_gtao || strategic_map {
        0.0
    } else if plan.gtao_high {
        1.0
    } else {
        0.85
    };
    let sss = if !plan.enable_sss || strategic_map {
        0.0
    } else if env.config.preset == Sector0ShaderPreset::Low {
        0.65
    } else {
        1.0
    };
    ([cloud_shadow, macro_var, puddles, gtao], sss)
}

pub(crate) const HORIZON_NIGHT: [f32; 3] = [0.0028, 0.0046, 0.0085];

/// Shared 16-byte-aligned atmospheric fog + horizon rim-fade uniforms passed to translucent
/// surface passes (`glass_pass`, `water_pass`) so they match `hdr_lighting_atmos.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub(crate) struct SurfaceFogUniforms {
    /// rgb = linear fog horizon tint, w = base fog density (0 = off)
    pub fog_color_density: [f32; 4],
    /// rgb = linear Rayleigh horizon tint, w = snow_veil (0..1)
    pub fog_horizon_tint: [f32; 4],
    /// x = cam_world_y, y = ground_mist_base_y, z = combat_haze, w = live_feed (0 or 1)
    pub fog_params: [f32; 4],
    /// x = rim_start, y = rim_end, z = eff_ground_mist, w = eff_altitude_mist
    pub fog_rim_mist: [f32; 4],
    /// rgb = pre-scaled Mie halo tint, w = Mie g
    pub fog_scatter: [f32; 4],
}

fn night_horizon_fog(fog_rgb: [f32; 3], day_factor: f32, snow_veil: f32) -> [f32; 3] {
    if day_factor < 0.25 && snow_veil < 0.01 {
        let t = clamp_finite(day_factor / 0.25, 0.0, 1.0, 0.0);
        let smoothstep_day = t * t * (3.0 - 2.0 * t);
        lerp3(HORIZON_NIGHT, fog_rgb, smoothstep_day)
    } else {
        fog_rgb
    }
}

fn snow_veil_fog_rgb(fog_rgb: [f32; 3], day_factor: f32, snow_veil: f32) -> [f32; 3] {
    if snow_veil <= 0.001 {
        return fog_rgb;
    }
    let blizzard_storm = ((snow_veil - 0.42) / 0.58).clamp(0.0, 1.0);
    let day_scale = 0.04 + 0.96 * day_factor;
    let snow_col = [
        (0.74 + 0.04 * blizzard_storm) * day_scale,
        (0.80 + 0.03 * blizzard_storm) * day_scale,
        (0.88 + 0.03 * blizzard_storm) * day_scale,
    ];
    let blend = (snow_veil * 0.84 + blizzard_storm * 0.08).clamp(0.0, 0.94);
    lerp3(fog_rgb, snow_col, blend)
}

pub(super) struct CalibratedLighting {
    pub(super) sun_color: [f32; 3],
    pub(super) sky_ambient: [f32; 3],
    pub(super) sky_horizon_rgb: [f32; 3],
    pub(super) atmos_scatter: [f32; 4],
    pub(super) mist_layers: [f32; 4],
    pub(super) true_sun_cos: f32,
    pub(super) true_sun_sin: f32,
    pub(super) day_factor: f32,
}

pub(super) fn compute_calibrated_lighting(
    sun_angle: f32,
    sky_light_factor: f32,
    field_lighting: bool,
    rain: f32,
    thunder: f32,
    cloud_cover: f32,
    atm_enable: bool,
) -> CalibratedLighting {
    let rain = clamp_finite(rain, 0.0, 1.0, 0.0);
    let thunder = clamp_finite(thunder, 0.0, 1.0, 0.0);
    let cloud_cover = clamp_finite(cloud_cover, 0.0, 1.0, 0.0);
    let cloud = cloud_cover.max(rain);

    let (true_sun_sin, true_sun_cos) = if sun_angle.is_finite() {
        let (s, c) = sun_angle.sin_cos();
        (clamp_finite(s, -1.0, 1.0, 0.0), clamp_finite(c, -1.0, 1.0, 1.0))
    } else {
        (0.0, 1.0)
    };

    let raw_day = if field_lighting {
        super::atmosphere::field_daylight(sun_angle, sky_light_factor)
    } else {
        super::atmosphere::daylight(sun_angle)
    };
    let day = clamp_finite(raw_day, 0.0, 1.0, 1.0);

    let twilight_dusk_01 =
        (1.0 - ((true_sun_cos - 0.14).abs() / 0.34).clamp(0.0, 1.0)).powf(1.35)
            * (1.0 - rain * 0.65);

    // Keep afternoon bright before warming smoothly into golden hour and dropping to moonlight.
    let day_lift = (day / 0.62).clamp(0.0, 1.0);
    let day_smooth = day_lift * day_lift * (3.0 - 2.0 * day_lift);
    let dusk_blend = twilight_dusk_01 * (day / 0.08).clamp(0.0, 1.0);

    const SUN_NOON: [f32; 3] = [1.95 * 1.04, 1.95 * 0.99, 1.95 * 0.91];
    const SUN_DUSK: [f32; 3] = [1.65 * 1.28, 1.65 * 0.72, 1.65 * 0.34];
    const MOON_NIGHT: [f32; 3] = [0.095 * 0.58, 0.095 * 0.72, 0.095 * 1.00];

    const SKY_NOON: [f32; 3] = [0.24, 0.34, 0.56];
    const SKY_DUSK: [f32; 3] = [0.18, 0.24, 0.44];
    const SKY_NIGHT: [f32; 3] = [0.014, 0.022, 0.038];

    const HORIZON_NOON: [f32; 3] = [0.46, 0.62, 0.86];
    const HORIZON_DUSK: [f32; 3] = [0.42, 0.26, 0.16];

    let sun_clear = lerp3(MOON_NIGHT, SUN_NOON, day_smooth);
    let sun_base = lerp3(sun_clear, SUN_DUSK, dusk_blend);
    let sun_cloud_atten = 1.0 - 0.72 * cloud;
    let sun_color = [
        sun_base[0] * sun_cloud_atten,
        sun_base[1] * sun_cloud_atten,
        sun_base[2] * sun_cloud_atten,
    ];

    let sky_clear = lerp3(SKY_NIGHT, SKY_NOON, day_smooth);
    let sky_base = lerp3(sky_clear, SKY_DUSK, dusk_blend);
    let overcast_scale = 0.18 + 0.82 * day;
    let overcast_sky = [
        0.34 * overcast_scale,
        0.38 * overcast_scale,
        0.44 * overcast_scale,
    ];
    let sky_ambient = lerp3(sky_base, overcast_sky, cloud);

    let hor_clear = lerp3(HORIZON_NIGHT, HORIZON_NOON, day_smooth);
    let hor_base = lerp3(hor_clear, HORIZON_DUSK, dusk_blend);
    let overcast_hor_scale = 0.03 + 0.97 * day;
    let overcast_hor = [
        0.32 * overcast_hor_scale,
        0.36 * overcast_hor_scale,
        0.42 * overcast_hor_scale,
    ];
    let sky_horizon_rgb = lerp3(hor_base, overcast_hor, cloud);

    let mie_base = lerp3([0.55, 0.72, 0.96], [1.18, 0.62, 0.26], twilight_dusk_01);
    let mie_scale = 0.015 + 0.985 * day;
    let atmos_scatter = [
        mie_base[0] * mie_scale,
        mie_base[1] * mie_scale,
        mie_base[2] * mie_scale,
        lerp(0.76, 0.55, rain),
    ];

    let atm_w = if atm_enable { 1.0 } else { 0.0 };
    // Strengthen clean daytime altitude aerial haze for distant hill/forest depth cues while keeping night crisp.
    let mist_layers = [
        (0.00042 + 0.0042 * twilight_dusk_01 + 0.0052 * rain) * atm_w,
        (0.00010 + 0.00038 * day_smooth + 0.0016 * rain) * atm_w,
        1.4 + 2.2 * rain + 1.8 * thunder,
        twilight_dusk_01,
    ];

    CalibratedLighting {
        sun_color,
        sky_ambient,
        sky_horizon_rgb,
        atmos_scatter,
        mist_layers,
        true_sun_cos,
        true_sun_sin,
        day_factor: day,
    }
}

/// Fade before the rectangular edge of the streamed world in either palette.
pub(super) fn feed_horizon(chunks: f32) -> [f32; 4] {
    let chunks = clamp_finite(chunks, 2.0, 256.0, 16.0);
    let range = chunks * 16.0;
    [range * 0.62, range * 0.94, 0.0, 0.0]
}

fn infantry_horizon(chunks: f32) -> [f32; 4] {
    let chunks = clamp_finite(chunks, 2.0, 256.0, 16.0);
    let range = chunks * 16.0;
    [range * 0.78, range * 0.97, 0.0, 0.0]
}

fn aerial_fog_density(
    view_distance_chunks: f32,
    day_factor: f32,
    rain: f32,
    snow_veil: f32,
) -> f32 {
    // Scale atmospheric fog gently with render distance so 50-chunk vistas stay readable;
    // lift clean daytime aerial perspective (~80-100 m+) without making clear nights foggy.
    let vd = clamp_finite(view_distance_chunks, 12.0, 128.0, 16.0);
    let day = clamp_finite(day_factor, 0.0, 1.0, 1.0);
    let rain = clamp_finite(rain, 0.0, 1.0, 0.0);
    let snow = clamp_finite(snow_veil, 0.0, 1.0, 0.0);
    let blizzard_storm = ((snow - 0.42) / 0.58).clamp(0.0, 1.0);
    let clear_base = lerp(0.00048, 0.00088, day);
    let base = ((clear_base + 0.0046 * rain) * (14.0 / vd).powf(0.75)).clamp(0.00028, 0.006);
    let snow_add = snow * (0.0085 + 0.020 * snow) + blizzard_storm * 0.015;
    (base + snow_add).clamp(0.00028, 0.046)
}

struct ResolvedAtmosphere {
    cal: CalibratedLighting,
    fog_rgb: [f32; 3],
    sky_horizon_rgb: [f32; 3],
    fog_density: f32,
    snow_veil: f32,
    rim_start: f32,
    rim_end: f32,
    rain: f32,
    cloud_cover: f32,
    wetness: f32,
    combat_haze: f32,
    atm_enable: bool,
}

fn resolve_atmosphere(env: &ExtractedHdrEnv, sky: Option<&ExtractedSky>) -> ResolvedAtmosphere {
    let plan = env.config.resolve();
    let atm_enable = plan.enable_atmosphere
        && env.config.optics == OpticsMode::None
        && !env.tactical_overhead_active;
    let rain = clamp_finite(env.rain, 0.0, 1.0, 0.0);
    let thunder = clamp_finite(env.thunder, 0.0, 1.0, 0.0);
    let cloud_cover = clamp_finite(env.cloud_cover, 0.0, 1.0, 0.0);
    let wetness = clamp_finite(env.wetness, 0.0, 1.0, 0.0);
    let combat_haze = clamp_finite(env.combat_haze, 0.0, 1.0, 0.0);

    let (sun_angle, sky_light_factor, raw_fog_rgb) = if let Some(sky) = sky {
        // `mcrs` stores sky.uniform.fog in sRGB — linearize once so distance fog matches linear sky.
        let fog = [
            srgb_to_linear_channel(clamp_finite(sky.uniform.fog[0], 0.005, 1.0, 0.72)),
            srgb_to_linear_channel(clamp_finite(sky.uniform.fog[1], 0.006, 1.0, 0.83)),
            srgb_to_linear_channel(clamp_finite(sky.uniform.fog[2], 0.010, 1.0, 0.96)),
        ];
        (sky.uniform.angles[0], sky.uniform.sky_light[3], fog)
    } else {
        (0.0, 1.0, [0.52, 0.68, 0.86])
    };
    let cal = compute_calibrated_lighting(
        sun_angle,
        sky_light_factor,
        env.field_lighting(),
        rain,
        thunder,
        cloud_cover,
        atm_enable,
    );
    let day_factor = cal.day_factor;

    let snow_veil = if atm_enable {
        clamp_finite(env.blizzard_haze, 0.0, 1.0, 0.0)
    } else {
        0.0
    };
    let fog_rgb = night_horizon_fog(raw_fog_rgb, day_factor, snow_veil);
    let fog_rgb = snow_veil_fog_rgb(fog_rgb, day_factor, snow_veil);
    let sky_horizon_rgb = if snow_veil > 0.001 {
        lerp3(cal.sky_horizon_rgb, fog_rgb, (snow_veil * 0.85).clamp(0.0, 0.92))
    } else {
        cal.sky_horizon_rgb
    };
    let fog_density = if atm_enable {
        aerial_fog_density(env.view_distance_chunks, day_factor, rain, snow_veil)
    } else {
        0.0
    };
    let [rim_start, rim_end, ..] = if fog_density > 0.0 && !env.tactical_overhead_active {
        if env.live_feed {
            feed_horizon(env.view_distance_chunks)
        } else {
            infantry_horizon(env.view_distance_chunks)
        }
    } else {
        [0.0; 4]
    };

    ResolvedAtmosphere {
        cal,
        fog_rgb,
        sky_horizon_rgb,
        fog_density,
        snow_veil,
        rim_start,
        rim_end,
        rain,
        cloud_cover,
        wetness,
        combat_haze,
        atm_enable,
    }
}

pub(crate) fn compute_surface_fog(
    env: Option<&ExtractedHdrEnv>,
    sky: Option<&ExtractedSky>,
) -> SurfaceFogUniforms {
    let Some(env) = env else {
        return SurfaceFogUniforms::default();
    };
    let atm = resolve_atmosphere(env, sky);
    if atm.fog_density <= 0.0 {
        return SurfaceFogUniforms::default();
    }
    let dusk = atm.cal.mist_layers[3];
    let night_mist_scale = lerp(0.35, 1.0, atm.cal.day_factor);
    let mist_mult = (1.0 + 0.35 * dusk + 0.25 * atm.rain) * night_mist_scale;
    let mie_scale = (0.28 + 0.52 * dusk) * (1.0 - 0.65 * atm.rain);
    SurfaceFogUniforms {
        fog_color_density: [
            atm.fog_rgb[0],
            atm.fog_rgb[1],
            atm.fog_rgb[2],
            atm.fog_density,
        ],
        fog_horizon_tint: [
            atm.sky_horizon_rgb[0],
            atm.sky_horizon_rgb[1],
            atm.sky_horizon_rgb[2],
            atm.snow_veil,
        ],
        fog_params: [
            clamp_finite(env.cam_world_y, -10_000.0, 10_000.0, 64.0),
            clamp_finite(env.ground_mist_base_y, -10_000.0, 10_000.0, 63.0),
            atm.combat_haze,
            if env.live_feed { 1.0 } else { 0.0 },
        ],
        fog_rim_mist: [
            atm.rim_start,
            atm.rim_end,
            atm.cal.mist_layers[0] * mist_mult,
            atm.cal.mist_layers[1] * mist_mult,
        ],
        fog_scatter: [
            atm.cal.atmos_scatter[0] * mie_scale,
            atm.cal.atmos_scatter[1] * mie_scale,
            atm.cal.atmos_scatter[2] * mie_scale,
            atm.cal.atmos_scatter[3],
        ],
    }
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
    _white_1x1_tex: wgpu::Texture,
    white_1x1_view: wgpu::TextureView,
}

pub struct Sector0HdrLightingPlugin;

impl ExtractedHdrEnv {
    pub(super) fn render_plan(&self) -> super::config::ResolvedRenderPlan {
        self.config.resolve()
    }

    pub(super) fn viewmodel_env(
        &self,
        sun_angle: f32,
        sky_light_factor: f32,
    ) -> (CalibratedLighting, f32, f32) {
        let plan = self.render_plan();
        let cal = compute_calibrated_lighting(
            sun_angle,
            sky_light_factor,
            self.field_lighting(),
            self.rain,
            self.thunder,
            self.cloud_cover,
            plan.enable_atmosphere,
        );
        (
            cal,
            clamp_finite(self.wetness, 0.0, 1.0, 0.0),
            clamp_finite(self.lightning_flash, 0.0, 2.0, 0.0),
        )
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

fn create_hdr_lighting_pipeline(device: &wgpu::Device, queue: &wgpu::Queue) -> HdrLightingPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_hdr_lighting_wgsl"),
        source: wgpu::ShaderSource::Wgsl(shader_source().into()),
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
            tex_2d(9, true),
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

    let white_1x1_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sector0_gtao_white_1x1"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &white_1x1_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &[255u8],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(1),
            rows_per_image: Some(1),
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    let white_1x1_view = white_1x1_tex.create_view(&wgpu::TextureViewDescriptor::default());

    HdrLightingPipeline {
        pipeline,
        bgl0,
        bgl1,
        sampler,
        uniform_buffer,
        _white_1x1_tex: white_1x1_tex,
        white_1x1_view,
    }
}

type HdrPassInputs<'w> = (
    Option<Res<'w, ShadowAtlasGpu>>,
    Option<Res<'w, GpuLightCluster>>,
    Option<Res<'w, super::gtao_pass::GtaoTarget>>,
);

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
    pass_inputs: HdrPassInputs<'_>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipe_opt: Option<Res<HdrLightingPipeline>>,
    hdr_opt: Option<ResMut<Sector0HdrTarget>>,
    mut details: super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    let (shadow_atlas, light_cluster, gtao_target) = pass_inputs;
    let wgpu_dev = device.wgpu_device();
    let Some(depth_copy) = depth_copy else {
        return;
    };
    if pipe_opt.is_none() || hdr_opt.is_none() {
        commands.insert_resource(create_hdr_lighting_pipeline(wgpu_dev, &queue));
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

    let atm = resolve_atmosphere(&env, sky.as_deref());
    let cal = atm.cal;
    let day_factor = cal.day_factor;
    let snow_veil = atm.snow_veil;
    let fog_rgb = atm.fog_rgb;
    let sky_horizon_rgb = atm.sky_horizon_rgb;
    let fog_density = atm.fog_density;
    let rain = atm.rain;
    let cloud_cover = atm.cloud_cover;
    let wetness = atm.wetness;
    let combat_haze = atm.combat_haze;
    let atm_enable = atm.atm_enable;

    let flags_w = pack_hdr_flags_w(target.main_texture_format().is_srgb(), &env, &plan);
    let (grade_surface, sss_strength) = compute_grade_surface_and_sss(&env, &plan);

    let cloud_image = sky
        .as_deref()
        .filter(|s| s.effects.contains(SkyEffects::CLOUDS))
        .and_then(|s| images.get(s.clouds));
    // Keep block precision for the cloud mask at large world coordinates.
    let mut cover = [0.; 4];
    let mut moon = [0., 0., 0., snow_veil];
    if let Some(sky) = sky.as_deref() {
        let moon_angle = if sky.uniform.angles[1].is_finite() {
            sky.uniform.angles[1]
        } else {
            0.0
        };
        let (s, c) = moon_angle.sin_cos();
        moon = [-s, c, 0., snow_veil];
        if let Some(img) = cloud_image {
            let sec = frame_view.camera_section;
            let off = frame_view.camera_offset;
            let [height, drift, range, _] = sky.uniform.cloud;
            let height = clamp_finite(height, -10_000.0, 10_000.0, 192.0);
            let drift = if drift.is_finite() { drift } else { 0.0 };
            let range = clamp_finite(range, 0.0, 10_000.0, 0.0);
            let periodic = |n: i32, delta: f32, drift: f32, dimension: u32| {
                let delta = if delta.is_finite() { delta } else { 0.0 };
                (f64::from(n) * 16. + f64::from(delta) + f64::from(drift))
                    .rem_euclid(12. * f64::from(dimension.max(1))) as f32
            };
            cover = [
                periodic(sec.x, off.x, drift, img.texture_descriptor.size.width),
                periodic(sec.z, off.z, 3.96, img.texture_descriptor.size.height),
                height - (sec.y as f32 * 16. + clamp_finite(off.y, -100_000.0, 100_000.0, 0.0)),
                range,
            ];
        }
    }

    let storm_fx = if atm_enable {
        [
            cloud_cover,
            clamp_finite(env.lightning_flash, 0.0, 1.0, 0.0),
            clamp_finite(env.lightning_close, 0.0, 1.0, 0.0),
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
            clamp_finite(frame_view.camera_offset.x, -100_000.0, 100_000.0, 0.0),
            clamp_finite(frame_view.camera_offset.y, -100_000.0, 100_000.0, 0.0),
            clamp_finite(frame_view.camera_offset.z, -100_000.0, 100_000.0, 0.0),
            if env.time_sec.is_finite() {
                env.time_sec
            } else {
                0.0
            },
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
        sun_color_day: [
            cal.sun_color[0],
            cal.sun_color[1],
            cal.sun_color[2],
            day_factor,
        ],
        sky_ambient: [
            cal.sky_ambient[0],
            cal.sky_ambient[1],
            cal.sky_ambient[2],
            wetness,
        ],
        fog_color_density: [fog_rgb[0], fog_rgb[1], fog_rgb[2], fog_density],
        feed_horizon: {
            let [veil, storm] = env.sky_veil();
            [atm.rim_start, atm.rim_end, veil, storm]
        },
        fog_params: [
            clamp_finite(env.cam_world_y, -10_000.0, 10_000.0, 64.0),
            clamp_finite(env.ground_mist_base_y, -10_000.0, 10_000.0, 63.0),
            rain,
            combat_haze,
        ],
        clip_from_relative: clip_from_rel.to_cols_array_2d(),
        world_origin_sun: [
            frame_view.camera_section.x.wrapping_mul(16).rem_euclid(4096) as f32,
            frame_view.camera_section.z.wrapping_mul(16).rem_euclid(4096) as f32,
            cal.true_sun_cos,
            cal.true_sun_sin,
        ],
        atmos_scatter: cal.atmos_scatter,
        mist_layers: cal.mist_layers,
        grade_surface,
        sky_horizon_tint: [
            sky_horizon_rgb[0],
            sky_horizon_rgb[1],
            sky_horizon_rgb[2],
            sss_strength,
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
            wgpu::BindGroupEntry {
                binding: 9,
                resource: wgpu::BindingResource::TextureView(
                    gtao_target
                        .as_deref()
                        .filter(|g| plan.enable_gtao && g.valid)
                        .map_or(&pipe.white_1x1_view, |g| &g.view),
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
        let hdr_src = shader_source();
        let vm_src = include_str!("../shaders/viewmodel.wgsl");
        let post_src = format!(
            "{}\n{}",
            include_str!("../shaders/camera_feed.wgsl"),
            include_str!("../shaders/post_final.wgsl")
        );
        for (name, src) in [
            ("hdr_lighting.wgsl", hdr_src.as_str()),
            ("gtao.wgsl", include_str!("../shaders/gtao.wgsl")),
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

    #[test]
    fn hdr_flags_and_grade_surface_gate_across_presets_optics_and_map() {
        // Off preset: all surface features and shadow/ripple flags disabled.
        let mut env = ExtractedHdrEnv::default();
        env.config.preset = Sector0ShaderPreset::Off;
        env.rain = 0.8;
        let plan_off = env.config.resolve();
        let flags_off = pack_hdr_flags_w(true, &env, &plan_off);
        assert_eq!(
            flags_off & (FLAG_ENABLE_SSCS | FLAG_SSCS_HIGH | FLAG_ENABLE_PUDDLE_RIPPLES | FLAG_LIVE_FEED),
            0
        );
        assert_eq!(compute_grade_surface_and_sss(&env, &plan_off), ([0.0; 4], 0.0));

        // Low preset: macro variation + 0.65 SSS, no cloud shadows/puddles/GTAO/SSCS.
        env.config.preset = Sector0ShaderPreset::Low;
        let plan_low = env.config.resolve();
        let flags_low = pack_hdr_flags_w(false, &env, &plan_low);
        assert_eq!(
            flags_low & (FLAG_ENABLE_SSCS | FLAG_SSCS_HIGH | FLAG_ENABLE_PUDDLE_RIPPLES),
            0
        );
        assert_eq!(
            compute_grade_surface_and_sss(&env, &plan_low),
            ([0.0, 1.0, 0.0, 0.0], 0.65)
        );

        // Medium preset: SSCS (not high), cloud shadows 0.48, puddles 0.65, GTAO 0.85, SSS 1.0.
        env.config.preset = Sector0ShaderPreset::Medium;
        let plan_med = env.config.resolve();
        let flags_med = pack_hdr_flags_w(false, &env, &plan_med);
        assert_ne!(flags_med & FLAG_ENABLE_SSCS, 0);
        assert_eq!(flags_med & (FLAG_SSCS_HIGH | FLAG_ENABLE_PUDDLE_RIPPLES), 0);
        assert_eq!(
            compute_grade_surface_and_sss(&env, &plan_med),
            ([0.48, 1.0, 0.65, 0.85], 1.0)
        );

        // High preset with rain > 0.05 + live_feed: all flags on, full surface strengths.
        env.config.preset = Sector0ShaderPreset::High;
        env.live_feed = true;
        let plan_high = env.config.resolve();
        let flags_high = pack_hdr_flags_w(true, &env, &plan_high);
        assert_ne!(flags_high & FLAG_LIVE_FEED, 0);
        assert_ne!(flags_high & FLAG_ENABLE_SSCS, 0);
        assert_ne!(flags_high & FLAG_SSCS_HIGH, 0);
        assert_ne!(flags_high & FLAG_ENABLE_PUDDLE_RIPPLES, 0);
        assert_eq!(
            compute_grade_surface_and_sss(&env, &plan_high),
            ([0.48, 1.0, 1.0, 1.0], 1.0)
        );

        // Dry High preset (rain <= 0.05): puddle ripples bit must clear.
        env.rain = 0.05;
        let flags_dry = pack_hdr_flags_w(true, &env, &plan_high);
        assert_eq!(flags_dry & FLAG_ENABLE_PUDDLE_RIPPLES, 0);

        // Tactical overhead map suppresses SSCS, ripples, and all surface grading.
        env.rain = 0.9;
        env.tactical_overhead_active = true;
        let flags_map = pack_hdr_flags_w(false, &env, &plan_high);
        assert_ne!(flags_map & 2u32, 0);
        assert_eq!(
            flags_map & (FLAG_ENABLE_SSCS | FLAG_SSCS_HIGH | FLAG_ENABLE_PUDDLE_RIPPLES),
            0
        );
        assert_eq!(
            compute_grade_surface_and_sss(&env, &plan_high),
            ([0.0; 4], 0.0)
        );

        // Optics (FLIR/NVG) on High disables SSCS, ripples, and all surface grading.
        env.tactical_overhead_active = false;
        for optics in [OpticsMode::FlirWhiteHot, OpticsMode::Nvg] {
            env.config.optics = optics;
            let plan_opt = env.config.resolve();
            let flags_opt = pack_hdr_flags_w(false, &env, &plan_opt);
            assert_eq!(
                flags_opt & (FLAG_ENABLE_SSCS | FLAG_SSCS_HIGH | FLAG_ENABLE_PUDDLE_RIPPLES),
                0
            );
            assert_eq!(
                compute_grade_surface_and_sss(&env, &plan_opt),
                ([0.0; 4], 0.0)
            );
        }
    }

    #[test]
    fn calibrated_lighting_and_feed_horizon_match_spec_anchors() {
        let fh = feed_horizon(16.0);
        assert!((fh[0] - 256.0 * 0.62).abs() < 1e-4);
        assert!((fh[1] - 256.0 * 0.94).abs() < 1e-4);
        assert!(feed_horizon(f32::NAN)[0].is_finite());

        let ih = infantry_horizon(16.0);
        assert!((ih[0] - 256.0 * 0.78).abs() < 1e-4);
        assert!((ih[1] - 256.0 * 0.97).abs() < 1e-4);
        assert!(infantry_horizon(f32::NAN)[0].is_finite());

        // Clear noon: sun ~ [2.028, 1.9305, 1.7745], sky ~ [0.24, 0.34, 0.56], contrast > 5:1.
        let noon = compute_calibrated_lighting(0.0, 1.0, true, 0.0, 0.0, 0.0, true);
        assert!((noon.sun_color[0] - 2.028).abs() < 1e-3);
        assert!((noon.sun_color[1] - 1.9305).abs() < 1e-3);
        assert!((noon.sky_ambient[0] - 0.24).abs() < 1e-3);
        assert!((noon.sky_ambient[2] - 0.56).abs() < 1e-3);
        assert!(noon.mist_layers[3] < 0.01);

        // Golden hour (cos(angle) == 0.14): twilight peaks at 1.0, warm amber sun & horizon.
        let dusk = compute_calibrated_lighting(0.14_f32.acos(), 0.7, true, 0.0, 0.0, 0.0, true);
        assert!((dusk.mist_layers[3] - 1.0).abs() < 1e-4);
        assert!((dusk.sun_color[0] - 2.112).abs() < 1e-2);
        assert!((dusk.sun_color[2] - 0.561).abs() < 1e-2);
        assert!((dusk.sky_horizon_rgb[0] - 0.42).abs() < 1e-2);
        assert!((dusk.sky_horizon_rgb[2] - 0.16).abs() < 1e-2);

        // Full rain/overcast at noon: sun attenuated by 0.28x, overcast sky & Mie g == 0.55.
        let rainy = compute_calibrated_lighting(0.0, 1.0, true, 1.0, 0.5, 1.0, true);
        assert!((rainy.sun_color[0] - 2.028 * 0.28).abs() < 1e-3);
        assert!((rainy.sky_ambient[0] - 0.34).abs() < 1e-3);
        assert!((rainy.atmos_scatter[3] - 0.55).abs() < 1e-4);

        // Night: cool moon 0.095 * [0.58, 0.72, 1.0], dark sky [0.014, 0.022, 0.038], dark indigo horizon.
        let night =
            compute_calibrated_lighting(std::f32::consts::PI, 0.24, true, 0.0, 0.0, 0.0, true);
        assert!((night.sun_color[2] - 0.095).abs() < 1e-3);
        assert!((night.sky_ambient[0] - 0.014).abs() < 1e-3);
        assert!((night.sky_ambient[2] - 0.038).abs() < 1e-3);
        assert!((night.sky_horizon_rgb[2] - HORIZON_NIGHT[2]).abs() < 1e-4);

        // Midnight fog clamps bright vanilla fog down to HORIZON_NIGHT unless blizzard snow veil is active.
        assert_eq!(night_horizon_fog([0.2, 0.2, 0.25], 0.0, 0.0), HORIZON_NIGHT);
        assert_eq!(night_horizon_fog([0.2, 0.2, 0.25], 0.25, 0.0), [0.2, 0.2, 0.25]);
        assert_eq!(night_horizon_fog([0.2, 0.2, 0.25], 0.0, 0.5), [0.2, 0.2, 0.25]);

        // Non-finite inputs never produce NaN or Inf.
        let nan_case = compute_calibrated_lighting(
            f32::NAN,
            f32::INFINITY,
            true,
            f32::NAN,
            f32::NEG_INFINITY,
            f32::NAN,
            true,
        );
        for v in nan_case
            .sun_color
            .iter()
            .chain(nan_case.sky_ambient.iter())
            .chain(nan_case.sky_horizon_rgb.iter())
            .chain(nan_case.atmos_scatter.iter())
            .chain(nan_case.mist_layers.iter())
        {
            assert!(v.is_finite());
        }
    }

    #[test]
    fn night_overcast_blizzard_and_combat_haze_stay_dark_and_surface_fog_is_aligned() {
        assert_eq!(HDR_LIGHTING_UNIFORMS_SIZE, 464);
        assert_eq!(HDR_LIGHTING_UNIFORMS_SIZE % 16, 0);
        assert_eq!(std::mem::size_of::<SurfaceFogUniforms>(), 80);
        assert_eq!(std::mem::size_of::<SurfaceFogUniforms>() % 16, 0);

        // Overcast midnight uses the lowered 0.03 horizon scale instead of milky 0.16.
        let overcast_night =
            compute_calibrated_lighting(std::f32::consts::PI, 0.24, true, 1.0, 0.5, 1.0, true);
        assert!(
            overcast_night.sky_horizon_rgb.iter().all(|&c| c < 0.02),
            "overcast midnight horizon must stay authentically dark, got {:?}",
            overcast_night.sky_horizon_rgb
        );

        // Night blizzard snow veil uses the lowered 0.04 scale; noon snow stays bright.
        let night_snow = snow_veil_fog_rgb(HORIZON_NIGHT, 0.0, 1.0);
        assert!(
            night_snow.iter().all(|&c| c < 0.04),
            "night blizzard snow fog must stay dark, got {:?}",
            night_snow
        );
        let day_snow = snow_veil_fog_rgb([0.5, 0.6, 0.7], 1.0, 1.0);
        assert!(day_snow[2] > 0.80);

        // Combat haze shader path scales toward dark night tint by day_factor.
        let hdr_src = shader_source();
        assert!(
            hdr_src.contains("vec3<f32>(0.008, 0.009, 0.012)"),
            "hdr_lighting_atmos.wgsl must blend combat haze toward dark night floor"
        );

        // SurfaceFogUniforms mirrors HDR fog density and rim fade; disabled under FLIR/Off.
        let mut env = ExtractedHdrEnv::default();
        env.view_distance_chunks = 16.0;
        let active_fog = compute_surface_fog(Some(&env), None);
        assert!(active_fog.fog_color_density[3] > 0.0);
        assert!(active_fog.fog_rim_mist[1] > active_fog.fog_rim_mist[0]);
        assert!(active_fog.fog_rim_mist[0] > 0.0);

        env.config.optics = OpticsMode::FlirWhiteHot;
        let flir_fog = compute_surface_fog(Some(&env), None);
        assert_eq!(flir_fog.fog_color_density[3], 0.0);
        assert_eq!(flir_fog.fog_rim_mist[1], 0.0);
    }

    #[test]
    fn daytime_aerial_perspective_adds_depth_cues_while_keeping_night_crisp_and_dark() {
        let noon = compute_calibrated_lighting(0.0, 1.0, true, 0.0, 0.0, 0.0, true);
        let night =
            compute_calibrated_lighting(std::f32::consts::PI, 0.24, true, 0.0, 0.0, 0.0, true);

        // Daytime altitude haze is meaningfully stronger than clear night, yet clean and bounded.
        assert!(
            noon.mist_layers[1] > night.mist_layers[1] * 3.0,
            "noon altitude haze ({}) must exceed clear night ({})",
            noon.mist_layers[1],
            night.mist_layers[1]
        );
        assert!(noon.mist_layers[1] < 0.001, "daytime haze must stay clean");
        assert!(night.mist_layers[1] <= 0.00012, "night haze must stay minimal");

        let day_d16 = aerial_fog_density(16.0, noon.day_factor, 0.0, 0.0);
        let night_d16 = aerial_fog_density(16.0, night.day_factor, 0.0, 0.0);
        let day_d50 = aerial_fog_density(50.0, noon.day_factor, 0.0, 0.0);
        assert!(day_d16 > night_d16 * 1.5);
        assert!(day_d16 > day_d50 && day_d50 >= 0.00028);
        assert!(night_d16 < 0.0005);

        // At 100 m on a clear day, aerial perspective begins gently (~5..16%) without washing out foreground.
        let opt_100m = (100.0_f32 - 28.0) * day_d16 + (100.0 - 24.0) * noon.mist_layers[1];
        let fog_100m = 1.0 - (-opt_100m).exp();
        assert!(
            (0.05..0.16).contains(&fog_100m),
            "100 m clear-day aerial perspective out of target band: {fog_100m}"
        );
        // Non-finite inputs remain finite and bounded.
        assert!(aerial_fog_density(f32::NAN, f32::INFINITY, f32::NAN, f32::NEG_INFINITY).is_finite());
    }
}
