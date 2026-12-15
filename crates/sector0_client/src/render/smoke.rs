//! Sustained clouds are depth-clipped volumes. Transient dust stays in the VFX pool.
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::ViewTarget;
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use mcrs_minecraft_render::{FrameView, WorldPass, sky::ExtractedSky};
use sector0_protocol::{
    limits::{DENSITY_CELLS, DENSITY_SIDE},
    messages::SmokeCloudMsg,
};
use std::sync::Arc;
use wgpu::{self as w, util::DeviceExt};

use super::{
    config::Sector0RenderConfig, depth_copy::Sector0DepthCopy, hdr_lighting::Sector0HdrTarget,
    vfx_pass::Sector0VfxPool,
};

const LIMIT: usize = sector0_protocol::limits::MAX_ENVIRONMENT_CLOUDS;
const SHADER: &str = include_str!("../shaders/smoke.wgsl");
const COMPOSITE_SHADER: &str = r#"
@group(0) @binding(0) var smoke_tex: texture_2d<f32>;
@group(0) @binding(1) var smoke_smp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs(@builtin(vertex_index) n: u32) -> VsOut {
    let v = vec2<f32>(f32((n << 1u) & 2u), f32(n & 2u));
    var out: VsOut;
    out.pos = vec4<f32>(v * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2<f32>(v.x, 1.0 - v.y);
    return out;
}

@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(smoke_tex, smoke_smp, in.uv, 0.0);
    if c.a < 0.002 { discard; }
    return c;
}
"#;

#[derive(Clone, Debug)]
pub struct ActiveSmokeCloud {
    event: SmokeCloudMsg,
    age: f32,
    anchor_age: f32,
    density: Option<Arc<[u8; DENSITY_CELLS]>>,
}

impl ActiveSmokeCloud {
    pub(super) fn from_snapshot(c: &sector0_protocol::EnvironmentCloud) -> Self {
        let age = f32::from(c.age_ticks) * 0.05;
        Self {
            event: c.event.clone(),
            age,
            anchor_age: age,
            density: c.density.as_deref().copied().map(Arc::new),
        }
    }

    /// Reconciles an existing local cloud in-place against a new server snapshot without
    /// snapping age backwards or causing 5 Hz visual stutter.
    pub(super) fn reconcile(&mut self, c: &sector0_protocol::EnvironmentCloud) {
        let snap_age = f32::from(c.age_ticks) * 0.05;
        self.event = c.event.clone();
        // Smoothly pull continuous age toward authoritative server age (snap only on large jumps).
        if (self.age - snap_age).abs() > 0.35 {
            self.age = snap_age;
        } else {
            self.age += (snap_age - self.age) * 0.35;
        }
        self.anchor_age = snap_age;
        self.density = c.density.as_deref().copied().map(Arc::new);
    }

    pub(super) fn cloud_id(&self) -> u32 {
        self.event.cloud_id
    }

    fn append_mask(&self, out: &mut Vec<u8>) -> bool {
        if let Some(grid) = self.density.as_deref() {
            out.extend_from_slice(grid);
            return true;
        }
        out.resize(out.len() + DENSITY_CELLS, 255);
        false
    }

    pub(crate) fn density_info(&self) -> (u32, u32, u32, usize) {
        let map = self.density.as_deref().unwrap_or(&[255; DENSITY_CELLS]);
        let hash = map.iter().fold(0x811c9dc5_u32, |h, &v| {
            (h ^ u32::from(v)).wrapping_mul(16777619)
        });
        (
            self.event.cloud_id,
            hash,
            map.iter().map(|&v| u32::from(v)).sum(),
            map.iter().filter(|&&v| v == 0).count(),
        )
    }

    fn drift(&self) -> f32 {
        travel((self.age - self.anchor_age).max(0.))
    }

    pub(crate) fn sample(&self) -> (u32, f32, [f64; 3]) {
        let world = bevy::math::DVec3::from_array(self.event.center)
            + Vec3::from_array(self.event.velocity).as_dvec3() * f64::from(self.drift());
        (self.event.cloud_id, self.age, world.to_array())
    }

    pub(super) fn advance(&mut self, dt: f32) -> bool {
        self.age += dt.max(0.);
        self.age < self.event.duration_s
    }
}

pub(super) fn receive(list: &mut Vec<ActiveSmokeCloud>, m: &SmokeCloudMsg) {
    if list.len() >= LIMIT
        || list.iter().any(|c| c.event.cloud_id == m.cloud_id)
        || !m.center.iter().all(|x| x.is_finite())
        || !m.velocity.iter().all(|v| v.is_finite())
        || !m.radius_m.is_finite()
        || m.radius_m <= 0.
        || !m.duration_s.is_finite()
        || m.duration_s <= 0.
    {
        return;
    }
    let mut event = m.clone();
    event.radius_m = event.radius_m.min(22.);
    event.duration_s = event.duration_s.min(35.);
    list.push(ActiveSmokeCloud {
        event,
        age: 0.,
        anchor_age: 0.,
        density: None,
    });
}

// Match step_smoke_clouds' damped displacement at 20 Hz. Evaluate the geometric
// sum from age instead of accumulating an error at each display refresh.
fn travel(t: f32) -> f32 {
    let ticks = t * 20.;
    let damping = 1.0_f32 - 1.2 * 0.05;
    let speed = damping.powf(ticks.floor());
    0.05 * ((1. - speed) / (1. - damping) + ticks.fract() * speed)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Layer {
    sphere: [f32; 4],
    shape: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniform {
    inverse: [[f32; 4]; 4],
    eye: [f32; 4],
    info: [f32; 4],
    sun_dir: [f32; 4],
    sun_col: [f32; 4],
    fog_col: [f32; 4],
    viewport: [f32; 4],
    clouds: [Layer; LIMIT],
}

#[derive(Resource, Default)]
struct Frame {
    clouds: Vec<ActiveSmokeCloud>,
    mask: Vec<u8>,
    wind_time: f64,
    rain_level: f32,
    blizzard_haze: f32,
    cfg: Sector0RenderConfig,
}

// Same +X/+Z travelling gust as the canopy. Reduce coordinates and time
// before conversion to f32, including on long-running worlds.
fn gust_origin(origin: IVec3, time: f64) -> f32 {
    let pixel = (origin.x.rem_euclid(128) * 4 + origin.z.rem_euclid(128) * 3) % 128;
    let phase = f64::from(pixel) * std::f64::consts::TAU / 128.;
    (phase - 1.65 * time).rem_euclid(std::f64::consts::TAU) as f32
}

pub(super) struct SmokePlugin;
impl Plugin for SmokePlugin {
    fn build(&self, app: &mut App) {
        let Some(render) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render
            .init_resource::<Frame>()
            .add_systems(ExtractSchedule, extract)
            .add_systems(
                Core3d,
                draw.in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward)
                    .after(super::hdr_lighting::run_hdr_lighting)
                    .after(super::water_pass::run_water_pass)
                    .after(super::geo_gbuffer::draw_geo_forward_off)
                    .before(super::vfx_pass::run_vfx_pass),
            );
    }
}

fn extract(main: Res<MainWorld>, mut frame: ResMut<Frame>) {
    frame.wind_time = super::wind::clock(&main);
    frame.mask.clear();
    frame.clouds.clear();
    if let Some(pool) = main.get_resource::<Sector0VfxPool>() {
        frame.clouds.clone_from(&pool.smoke_clouds);
        for cloud in pool.smoke_clouds.iter().take(LIMIT) {
            cloud.append_mask(&mut frame.mask);
        }
    }
    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        frame.cfg = *cfg;
    }
    if let Some(atm) = main.get_resource::<super::atmosphere::Sector0AtmosphereState>() {
        frame.rain_level = atm.rain_level;
        frame.blizzard_haze = atm.blizzard_haze;
    } else {
        frame.rain_level = 0.0;
        frame.blizzard_haze = 0.0;
    }
}

struct Pipeline {
    format: w::TextureFormat,
    pipeline: w::RenderPipeline,
    composite_pipeline: w::RenderPipeline,
    buffer: w::Buffer,
    volume: w::Texture,
    grid: w::TextureView,
    sampler: w::Sampler,
    half_size: UVec2,
    half_tex: w::Texture,
    half_view: w::TextureView,
    uploaded: Vec<u8>,
}

impl Pipeline {
    fn create_half_target(device: &w::Device, half_size: UVec2) -> (w::Texture, w::TextureView) {
        let tex = device.create_texture(&w::TextureDescriptor {
            label: Some("smoke half-res target"),
            size: w::Extent3d {
                width: half_size.x.max(1),
                height: half_size.y.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: w::TextureDimension::D2,
            format: w::TextureFormat::Rgba16Float,
            usage: w::TextureUsages::RENDER_ATTACHMENT | w::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&w::TextureViewDescriptor::default());
        (tex, view)
    }

    fn ensure_half_target(&mut self, device: &w::Device, half_size: UVec2) {
        if self.half_size != half_size {
            let (tex, view) = Self::create_half_target(device, half_size);
            self.half_size = half_size;
            self.half_tex = tex;
            self.half_view = view;
        }
    }

    fn new(device: &w::Device, format: w::TextureFormat, half_size: UVec2) -> Self {
        let shader = device.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("smoke volume"),
            source: w::ShaderSource::Wgsl(SHADER.into()),
        });
        let comp_shader = device.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("smoke composite"),
            source: w::ShaderSource::Wgsl(COMPOSITE_SHADER.into()),
        });
        let buffer = device.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some("clouds"),
            contents: bytemuck::bytes_of(&Uniform::zeroed()),
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
        });
        let pipeline = device.create_render_pipeline(&w::RenderPipelineDescriptor {
            label: Some("smoke volume half-res"),
            layout: None,
            vertex: w::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: default(),
                buffers: &[],
            },
            primitive: w::PrimitiveState {
                cull_mode: None,
                ..default()
            },
            depth_stencil: None,
            multisample: default(),
            fragment: Some(w::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: default(),
                targets: &[Some(w::ColorTargetState {
                    format: w::TextureFormat::Rgba16Float,
                    blend: None,
                    write_mask: w::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let composite_pipeline = device.create_render_pipeline(&w::RenderPipelineDescriptor {
            label: Some("smoke composite"),
            layout: None,
            vertex: w::VertexState {
                module: &comp_shader,
                entry_point: Some("vs"),
                compilation_options: default(),
                buffers: &[],
            },
            primitive: w::PrimitiveState {
                cull_mode: None,
                ..default()
            },
            depth_stencil: None,
            multisample: default(),
            fragment: Some(w::FragmentState {
                module: &comp_shader,
                entry_point: Some("fs"),
                compilation_options: default(),
                targets: &[Some(w::ColorTargetState {
                    format,
                    blend: Some(w::BlendState {
                        color: w::BlendComponent {
                            src_factor: w::BlendFactor::One,
                            dst_factor: w::BlendFactor::OneMinusSrcAlpha,
                            operation: w::BlendOperation::Add,
                        },
                        alpha: w::BlendComponent {
                            src_factor: w::BlendFactor::Zero,
                            dst_factor: w::BlendFactor::OneMinusSrcAlpha,
                            operation: w::BlendOperation::Add,
                        },
                    }),
                    write_mask: w::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let volume = device.create_texture(&w::TextureDescriptor {
            label: Some("voxel smoke multipliers"),
            size: w::Extent3d {
                width: DENSITY_SIDE as u32,
                height: DENSITY_SIDE as u32,
                depth_or_array_layers: (DENSITY_SIDE * LIMIT) as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: w::TextureDimension::D3,
            format: w::TextureFormat::R8Unorm,
            usage: w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let grid = volume.create_view(&w::TextureViewDescriptor::default());
        let sampler = device.create_sampler(&w::SamplerDescriptor {
            label: Some("smoke lattice"),
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            ..Default::default()
        });
        let (half_tex, half_view) = Self::create_half_target(device, half_size);
        Self {
            format,
            pipeline,
            composite_pipeline,
            buffer,
            volume,
            grid,
            sampler,
            half_size,
            half_tex,
            half_view,
            uploaded: Vec::new(),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw(
    view: ViewQuery<&ViewTarget>,
    frame: Res<Frame>,
    camera: Option<Res<FrameView>>,
    sky: Option<Res<ExtractedSky>>,
    depth: Option<Res<Sector0DepthCopy>>,
    hdr: Option<Res<Sector0HdrTarget>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut state: Local<Option<Pipeline>>,
    times: Option<Res<super::gpu_timers::GpuSamples>>,
    mut clock: Local<super::gpu_timers::PassClock>,
    mut ctx: RenderContext,
) {
    if frame.clouds.is_empty() {
        return;
    }
    let (Some(camera), Some(depth)) = (camera, depth) else {
        return;
    };
    let inverse = camera.clip_from_relative.inverse();
    if !inverse.is_finite() {
        return;
    }
    let eye = camera.camera_offset;
    let origin = (camera.camera_section * 16).as_dvec3();
    let mut u = Uniform::zeroed();
    u.inverse = inverse.to_cols_array_2d();
    let wind = gust_origin(camera.camera_section * 16, frame.wind_time);
    u.eye = eye.extend(wind).to_array();
    let day = sky.as_deref().map_or(1., |s| {
        super::atmosphere::field_daylight(s.uniform.angles[0], s.uniform.sky_light[3])
    });
    let thermal = frame.cfg.optics.is_flir();
    let use_hdr = frame.cfg.resolve().use_hdr_pipeline;
    let mut count = 0;
    for (index, c) in frame.clouds.iter().take(LIMIT).enumerate() {
        let m = &c.event;
        let center = (bevy::math::DVec3::from_array(m.center) - origin).as_vec3()
            + Vec3::from_array(m.velocity) * c.drift();
        if !center.is_finite() {
            continue;
        }
        let remaining = m.duration_s - c.age;
        let weight = (c.age * 3.).min(1.) * (remaining * 1.6).clamp(0., 1.);
        let radius = m.radius_m * (0.35 + 0.65 * (1. - (-1.6 * c.age).exp()));
        let Some(dst) = u.clouds.get_mut(count) else {
            break;
        };
        dst.sphere = center.extend(radius).to_array();
        let phase = (m.cloud_id.wrapping_mul(2654435761) >> 24) as f32;
        dst.shape = [
            weight
                * if thermal && !m.blocks_thermal {
                    0.1
                } else {
                    1.
                },
            phase,
            c.age,
            if c.density.is_some() {
                index as f32 + 1.
            } else {
                0.
            },
        ];
        count += 1;
    }
    if count == 0 {
        return;
    }
    let detail = match frame.cfg.preset {
        super::config::Sector0ShaderPreset::High => 1.,
        super::config::Sector0ShaderPreset::Medium => 0.55,
        _ => 0.,
    };
    u.info = [count as f32, day, if use_hdr { 1. } else { 0. }, detail];
    let sun_v = sky
        .as_deref()
        .map_or(Vec3::new(0.45, 0.82, 0.35), |s| {
            let angle = s.uniform.angles[0];
            Vec3::new(angle.sin(), angle.cos().max(0.18), 0.32).normalize()
        });
    let rain_dim = 1.0 - 0.32 * frame.rain_level.clamp(0.0, 1.0);
    let base_tint = if use_hdr {
        Vec3::new(0.68, 0.69, 0.70)
    } else {
        Vec3::new(0.56, 0.57, 0.58)
    };
    let lit_col = base_tint * rain_dim;
    let fog_tint = Vec3::new(0.52, 0.56, 0.62) * (0.18 + 0.82 * day) * rain_dim;
    let fog_density = 0.0028 + 0.006 * frame.rain_level + 0.014 * frame.blizzard_haze;
    u.sun_dir = [sun_v.x, sun_v.y, sun_v.z, (frame.wind_time % 3600.0) as f32];
    u.sun_col = [lit_col.x, lit_col.y, lit_col.z, (0.75 + 0.25 * day) * rain_dim];
    u.fog_col = [fog_tint.x, fog_tint.y, fog_tint.z, fog_density];
    let target = view.into_inner();
    let (attachment, format, full_size) = if use_hdr {
        let Some(hdr) = hdr.as_deref() else {
            return;
        };
        (
            w::RenderPassColorAttachment {
                view: &hdr.view,
                depth_slice: None,
                resolve_target: None,
                ops: w::Operations {
                    load: w::LoadOp::Load,
                    store: w::StoreOp::Store,
                },
            },
            Sector0HdrTarget::FORMAT,
            hdr.size,
        )
    } else {
        let sz = target.main_texture().size();
        (
            target.get_color_attachment(),
            target.main_texture_format(),
            UVec2::new(sz.width.max(1), sz.height.max(1)),
        )
    };
    let half_size = UVec2::new((full_size.x / 2).max(1), (full_size.y / 2).max(1));
    u.viewport = [
        half_size.x as f32,
        half_size.y as f32,
        full_size.x as f32,
        full_size.y as f32,
    ];
    let dev = device.wgpu_device();
    if state.as_ref().is_none_or(|p| p.format != format) {
        *state = Some(Pipeline::new(dev, format, half_size));
    }
    let Some(p) = state.as_mut() else {
        return;
    };
    p.ensure_half_target(dev, half_size);
    if p.uploaded != frame.mask && !frame.mask.is_empty() {
        let side = DENSITY_SIDE as u32;
        queue.write_texture(
            w::TexelCopyTextureInfo {
                texture: &p.volume,
                mip_level: 0,
                origin: w::Origin3d::ZERO,
                aspect: w::TextureAspect::All,
            },
            &frame.mask,
            w::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(side),
                rows_per_image: Some(side),
            },
            w::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: (frame.mask.len() / DENSITY_CELLS) as u32 * side,
            },
        );
        p.uploaded.clone_from(&frame.mask);
    }
    queue.write_buffer(&p.buffer, 0, bytemuck::bytes_of(&u));
    let group = dev.create_bind_group(&w::BindGroupDescriptor {
        label: Some("cloud depth"),
        layout: &p.pipeline.get_bind_group_layout(0),
        entries: &[
            w::BindGroupEntry {
                binding: 0,
                resource: p.buffer.as_entire_binding(),
            },
            w::BindGroupEntry {
                binding: 1,
                resource: w::BindingResource::TextureView(&depth.view),
            },
            w::BindGroupEntry {
                binding: 2,
                resource: w::BindingResource::TextureView(&p.grid),
            },
            w::BindGroupEntry {
                binding: 3,
                resource: w::BindingResource::Sampler(&p.sampler),
            },
        ],
    });
    let sample = clock.start(times.as_deref(), dev, "cloud_volume");
    {
        let mut half_pass = ctx
            .command_encoder()
            .begin_render_pass(&w::RenderPassDescriptor {
                label: Some("cloud volume half-res"),
                color_attachments: &[Some(w::RenderPassColorAttachment {
                    view: &p.half_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: w::Operations {
                        load: w::LoadOp::Clear(w::Color::TRANSPARENT),
                        store: w::StoreOp::Store,
                    },
                })],
                timestamp_writes: sample.as_ref().map(|s| s.writes()),
                ..default()
            });
        half_pass.set_pipeline(&p.pipeline);
        half_pass.set_bind_group(0, &group, &[]);
        half_pass.draw(0..3, 0..1);
    }
    if let Some(s) = sample {
        s.finish(ctx.command_encoder(), queue.get_timestamp_period());
    }
    let comp_group = dev.create_bind_group(&w::BindGroupDescriptor {
        label: Some("smoke composite bg"),
        layout: &p.composite_pipeline.get_bind_group_layout(0),
        entries: &[
            w::BindGroupEntry {
                binding: 0,
                resource: w::BindingResource::TextureView(&p.half_view),
            },
            w::BindGroupEntry {
                binding: 1,
                resource: w::BindingResource::Sampler(&p.sampler),
            },
        ],
    });
    let mut comp_pass = ctx
        .command_encoder()
        .begin_render_pass(&w::RenderPassDescriptor {
            label: Some("cloud volume composite"),
            color_attachments: &[Some(attachment)],
            ..default()
        });
    comp_pass.set_pipeline(&p.composite_pipeline);
    comp_pass.set_bind_group(0, &comp_group, &[]);
    comp_pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot_preserves_density_and_empty_layers_never_reuse_the_previous_mask() {
        let mut v = sector0_protocol::EnvironmentCloud {
            event: SmokeCloudMsg {
                cloud_id: 9,
                vehicle_id: 0,
                center: [2., 0., 0.],
                velocity: [0., 0., 0.],
                radius_m: 2.,
                duration_s: 6.,
                blocks_thermal: false,
            },
            age_ticks: 2,
            density: Some(Box::new(std::array::from_fn(|i| (i % 251) as u8))),
        };
        let mut staging = Vec::new();
        let cloud = ActiveSmokeCloud::from_snapshot(&v);
        assert!(cloud.append_mask(&mut staging));
        assert_eq!(&staging[..], v.density.as_deref().unwrap());
        v.density = None;
        let plain = ActiveSmokeCloud::from_snapshot(&v);
        assert!(!plain.append_mask(&mut staging));
        assert_eq!(staging.len(), 1024);
        assert!(staging[512..].iter().all(|&b| b == 255));
    }

    #[test]
    fn joining_a_mature_cloud_does_not_repeat_the_initial_drift_or_its_lifetime() {
        let snapshot = sector0_protocol::EnvironmentCloud {
            event: SmokeCloudMsg {
                cloud_id: 1,
                vehicle_id: 0,
                center: [2., 0., 0.],
                velocity: [0.5, 0., 0.],
                radius_m: 2.,
                duration_s: 6.,
                blocks_thermal: true,
            },
            age_ticks: 100,
            density: None,
        };
        let mut cloud = ActiveSmokeCloud::from_snapshot(&snapshot);
        assert_eq!(cloud.age, 5.);
        assert_eq!(cloud.drift(), 0.);
        assert!(cloud.advance(0.05));
        assert!((cloud.drift() - 0.05).abs() < 0.00001);
        assert!(!cloud.advance(0.95));
    }

    #[test]
    fn drag_matches_the_server_at_every_tick_and_interpolates_in_between() {
        let mut x = 0.0;
        let mut v = 1.0_f32;
        for i in 0..700 {
            let time = i as f32 * 0.05;
            assert!((travel(time) - x).abs() < 0.00001);
            assert!((travel(time + 0.025) - x - 0.025 * v).abs() < 0.00001);
            x += v * 0.05;
            v *= 1.0 - 1.2 * 0.05;
        }
    }

    #[test]
    fn smoke_wind_tracks_world_space_when_camera_rebases_or_world_time_is_large() {
        let angle = |origin: [i32; 3], tick, dt| {
            let at = Vec3::new(-146.75, -57., 9.5) - IVec3::from_array(origin).as_vec3();
            (gust_origin(
                IVec3::from_array(origin),
                crate::render::wind::seconds(Some(tick), dt, 0.),
            ) + (4. * at.x + 3. * at.z) * std::f32::consts::TAU / 128.)
                .sin()
        };
        let tick = 4_800_000_000;
        let a = angle([-144, -64, 0], tick, 0.9);
        let b = angle([-160, -64, 16], tick, 0.9);
        assert!((a - b).abs() < 0.00001);
        assert!((a - angle([-144, -64, 0], tick + 1, 0.)).abs() < 0.009);
        assert!((a - angle([-144, -64, 0], tick + 19, 0.9)).abs() > 0.04);
        let time = crate::render::wind::seconds(Some(tick), 0.9, 0.);
        let large = gust_origin(IVec3::new(-30_000_000, 32, 30_000_000), time);
        let zero = gust_origin(IVec3::ZERO, time);
        assert!((large - zero).abs() < 1e-5);
    }

    #[test]
    fn volume_layout_and_shader_are_valid() {
        use wgpu::naga::{
            front::wgsl,
            valid::{Capabilities, ValidationFlags, Validator},
        };
        assert_eq!(size_of::<Uniform>(), 160 + 32 * LIMIT);
        for src in [SHADER, COMPOSITE_SHADER] {
            let module =
                wgsl::parse_str(src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
            Validator::new(ValidationFlags::all(), Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
        }
    }
}
