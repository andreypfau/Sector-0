//! Sustained clouds are depth-clipped volumes. Transient dust stays in the VFX pool.
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::ViewTarget;
use bevy::render::{ExtractSchedule, MainWorld, Render, RenderApp, RenderSystems};
use bytemuck::{Pod, Zeroable};
use mcrs_minecraft_render::{FrameView, WorldPass, sky::ExtractedSky};
use sector0_protocol::{
    limits::{DENSITY_CELLS, DENSITY_SIDE},
    messages::SmokeCloudMsg,
};
use std::sync::Arc;
use wgpu::{self as w, util::DeviceExt};

use crate::protocol_bridge::{SmokeCarveQueue, SmokeCarveRayEvent, SmokeCarveSphereEvent};

use super::{
    config::Sector0RenderConfig,
    depth_copy::Sector0DepthCopy,
    hdr_lighting::Sector0HdrTarget,
    light_cluster::{DynamicLightInput, Sector0DynamicLights},
    vfx_pass::Sector0VfxPool,
};

const LIMIT: usize = sector0_protocol::limits::MAX_ENVIRONMENT_CLOUDS;
pub const MAX_CARVE_RAYS: usize = 64;
pub const MAX_CARVE_SPHERES: usize = 16;
const MAX_SMOKE_LIGHTS: usize = 16;
const MAX_LIGHTS_PER_CLOUD: usize = 4;
const SMOKE_TILE_COLS: usize = 16;
const SMOKE_TILE_ROWS: usize = 8;
const SMOKE_TILE_COUNT: usize = SMOKE_TILE_COLS * SMOKE_TILE_ROWS;
const MAX_CLOUDS_PER_TILE: usize = 16;
const WORLEY_TEX_SIZE: u32 = 32;
// Matches `hdr_lighting::HORIZON_NIGHT` so night smoke melts into the true dark horizon.
const HORIZON_NIGHT: Vec3 = Vec3::new(0.0028, 0.0046, 0.0085);

const SHADER: &str = include_str!("../shaders/smoke.wgsl");
const COMPOSITE_SHADER: &str = r#"
struct CompScene {
    inverse: mat4x4<f32>,
    eye: vec4<f32>,
}

@group(0) @binding(0) var smoke_tex: texture_2d<f32>;
@group(0) @binding(1) var smoke_occl_tex: texture_2d<f32>;
@group(0) @binding(2) var depth_tex: texture_depth_2d;
@group(0) @binding(3) var<uniform> u: CompScene;

fn bilateral_weight(full_d: f32, tap_d: f32, tap_rear: f32) -> f32 {
    // If both the full-res pixel and the half-res tap lie strictly behind the smoke volume's
    // rear surface, neither clips the smoke so preserve full bilinear smoothness.
    if tap_rear < 9999.0 && full_d > tap_rear + 0.5 && tap_d > tap_rear + 0.5 {
        return 1.0;
    }
    let fd = min(full_d, 250.0);
    let td = min(tap_d, 250.0);
    let sigma = max(0.22, min(fd, td) * 0.045);
    let r = (fd - td) / sigma;
    return exp(-0.5 * r * r);
}

@vertex
fn vs(@builtin(vertex_index) n: u32) -> @builtin(position) vec4<f32> {
    let v = vec2<f32>(f32((n << 1u) & 2u), f32(n & 2u));
    return vec4<f32>(v * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let full_dims = vec2<i32>(textureDimensions(depth_tex));
    let full_f = max(vec2<f32>(full_dims), vec2<f32>(1.0));
    let full_px = clamp(vec2<i32>(floor(pixel.xy)), vec2<i32>(0), full_dims - vec2<i32>(1));
    let full_z = textureLoad(depth_tex, full_px, 0);
    let uv = pixel.xy / full_f;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let h = u.inverse * vec4<f32>(ndc, max(full_z, 0.00001), 1.0);
    let ray = h.xyz / h.w - u.eye.xyz;
    let full_depth_m = select(min(length(ray), 10000.0), 10000.0, full_z <= 0.000001);

    let half_dims = vec2<i32>(textureDimensions(smoke_tex));
    let hmax = half_dims - vec2<i32>(1);
    let half_f = uv * vec2<f32>(half_dims) - vec2<f32>(0.5);
    let h0 = vec2<i32>(floor(half_f));
    let f = clamp(half_f - vec2<f32>(h0), vec2<f32>(0.0), vec2<f32>(1.0));

    let p00 = clamp(h0 + vec2<i32>(0, 0), vec2<i32>(0), hmax);
    let p10 = clamp(h0 + vec2<i32>(1, 0), vec2<i32>(0), hmax);
    let p01 = clamp(h0 + vec2<i32>(0, 1), vec2<i32>(0), hmax);
    let p11 = clamp(h0 + vec2<i32>(1, 1), vec2<i32>(0), hmax);

    let c00 = textureLoad(smoke_tex, p00, 0);
    let c10 = textureLoad(smoke_tex, p10, 0);
    let c01 = textureLoad(smoke_tex, p01, 0);
    let c11 = textureLoad(smoke_tex, p11, 0);

    let o00 = textureLoad(smoke_occl_tex, p00, 0);
    let o10 = textureLoad(smoke_occl_tex, p10, 0);
    let o01 = textureLoad(smoke_occl_tex, p01, 0);
    let o11 = textureLoad(smoke_occl_tex, p11, 0);

    // Depth-aware nearest-pixel upsample: preserves crisp blocky 2x2 Minecraft pixel-art smoke
    // tiles (no blurry bilinear smear) while keeping razor-sharp depth silhouettes around weapons,
    // soldiers, foliage, and windows.
    let b00 = max((1.0 - f.x) * (1.0 - f.y), 0.001);
    let b10 = max(f.x * (1.0 - f.y), 0.001);
    let b01 = max((1.0 - f.x) * f.y, 0.001);
    let b11 = max(f.x * f.y, 0.001);

    let w00 = b00 * bilateral_weight(full_depth_m, o00.a, o00.b);
    let w10 = b10 * bilateral_weight(full_depth_m, o10.a, o10.b);
    let w01 = b01 * bilateral_weight(full_depth_m, o01.a, o01.b);
    let w11 = b11 * bilateral_weight(full_depth_m, o11.a, o11.b);
    let w_max = max(max(w00, w10), max(w01, w11));

    var out_c = vec4<f32>(0.0);
    if w_max >= 0.0001 {
        var best_w = w00;
        out_c = c00;
        if w10 > best_w { best_w = w10; out_c = c10; }
        if w01 > best_w { best_w = w01; out_c = c01; }
        if w11 > best_w { out_c = c11; }
    } else {
        // Fallback outer-ring nearest depth-matched tap when all 4 primary taps are foreground-clipped.
        var best_fb_w = 0.0;
        var fb_c = vec4<f32>(0.0);
        for (var oy = -1; oy <= 2; oy++) {
            for (var ox = -1; ox <= 2; ox++) {
                if ox >= 0 && ox <= 1 && oy >= 0 && oy <= 1 { continue; }
                let tp = clamp(h0 + vec2<i32>(ox, oy), vec2<i32>(0), hmax);
                let to = textureLoad(smoke_occl_tex, tp, 0);
                let bw = bilateral_weight(full_depth_m, to.a, to.b);
                if bw > 0.0001 {
                    let d_off = vec2<f32>(f32(ox), f32(oy)) - f;
                    let w = bw / (0.25 + dot(d_off, d_off));
                    if w > best_fb_w {
                        best_fb_w = w;
                        fb_c = textureLoad(smoke_tex, tp, 0);
                    }
                }
            }
        }
        if best_fb_w >= 0.0001 {
            out_c = fb_c;
        } else {
            // Isolated foreground pixel strictly closer than nearby smoke front: zero bleed.
            let min_front = min(min(o00.r, o10.r), min(o01.r, o11.r));
            if full_depth_m < min_front {
                discard;
            }
            var best_d = abs(full_depth_m - o00.a);
            out_c = c00;
            let d10 = abs(full_depth_m - o10.a);
            if d10 < best_d { best_d = d10; out_c = c10; }
            let d01 = abs(full_depth_m - o01.a);
            if d01 < best_d { best_d = d01; out_c = c01; }
            let d11 = abs(full_depth_m - o11.a);
            if d11 < best_d { out_c = c11; }
        }
    }

    if out_c.a < 0.002 { discard; }
    return out_c;
}
"#;

/// Render-world 3D smoke occlusion MRT output (`Rgba16Float`: `front_t_m`, `transmittance`,
/// `rear_t_m`, `half_depth_m`) consumed by downstream VFX and ambient particle passes.
#[derive(Resource)]
pub struct SmokeOcclusionTarget {
    pub view: wgpu::TextureView,
    pub sampler: wgpu::Sampler,
    pub size: UVec2,
    pub has_active_smoke: bool,
}

#[derive(Resource)]
struct FallbackSmokeOcclusion {
    _tex: w::Texture,
    view: w::TextureView,
    sampler: w::Sampler,
}

impl FallbackSmokeOcclusion {
    fn create(device: &w::Device, queue: &w::Queue) -> Self {
        let tex = device.create_texture(&w::TextureDescriptor {
            label: Some("smoke occlusion 1x1 fallback"),
            size: w::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: w::TextureDimension::D2,
            format: w::TextureFormat::Rgba16Float,
            usage: w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let far = super::vfx_pass::rain::f32_to_f16_bits(10_000.0).to_le_bytes();
        let one = super::vfx_pass::rain::f32_to_f16_bits(1.0).to_le_bytes();
        let clear_px = [far[0], far[1], one[0], one[1], far[0], far[1], far[0], far[1]];
        queue.write_texture(
            w::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: w::Origin3d::ZERO,
                aspect: w::TextureAspect::All,
            },
            &clear_px,
            w::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(8),
                rows_per_image: Some(1),
            },
            w::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let view = tex.create_view(&w::TextureViewDescriptor::default());
        let sampler = device.create_sampler(&w::SamplerDescriptor {
            label: Some("smoke occlusion nearest"),
            mag_filter: w::FilterMode::Nearest,
            min_filter: w::FilterMode::Nearest,
            ..Default::default()
        });
        Self {
            _tex: tex,
            view,
            sampler,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ActiveSmokeCloud {
    event: SmokeCloudMsg,
    age: f32,
    anchor_age: f32,
    density: Option<Arc<[u8; DENSITY_CELLS]>>,
}

#[inline]
fn cloud_growth(age: f32) -> f32 {
    0.50 + 0.50 * (1.0 - (-2.8 * age.max(0.0)).exp())
}

impl ActiveSmokeCloud {
    pub(crate) fn from_snapshot(c: &sector0_protocol::EnvironmentCloud) -> Self {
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

    /// Returns `(world_center, live_radius_m, fade_weight_01)` matching the volumetric shader's
    /// growth and fade-in/fade-out curves.
    #[must_use]
    pub(crate) fn volume_bounds(&self) -> ([f64; 3], f32, f32) {
        let (_, _, center) = self.sample();
        let remaining = (self.event.duration_s - self.age).max(0.0);
        let weight = (self.age * 3.0).clamp(0.0, 1.0) * (remaining * 1.6).clamp(0.0, 1.0);
        let radius = self.event.radius_m * cloud_growth(self.age);
        (center, radius, weight)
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

#[derive(Clone, Copy, Debug)]
struct ActiveCarveRay {
    p0: [f32; 3],
    p1: [f32; 3],
    radius_m: f32,
    age_s: f32,
    max_age_s: f32,
    flash_strength: f32,
    seed: f32,
}

#[derive(Clone, Copy, Debug)]
struct ActiveCarveSphere {
    center: [f32; 3],
    radius_m: f32,
    age_s: f32,
    max_age_s: f32,
    flash_glow: f32,
    seed: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct SmokeCarveRayGpu {
    pub p0_radius: [f32; 4],
    pub p1_age: [f32; 4],
    /// `[max_age_s, flash_strength, seed, flags]`
    pub meta: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct SmokeCarveSphereGpu {
    pub center_radius: [f32; 4],
    /// `[age_s, max_age_s, flash_glow, seed]`
    pub timing: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SmokeCarveUniform {
    rays: [SmokeCarveRayGpu; MAX_CARVE_RAYS],
    spheres: [SmokeCarveSphereGpu; MAX_CARVE_SPHERES],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Layer {
    sphere: [f32; 4],
    shape: [f32; 4],
    ray_mask_lo: u32,
    ray_mask_hi: u32,
    sphere_mask: u32,
    /// Bit 0 = heavy blast smoke flag; bits 16..31 = per-cloud top-4 dynamic light bitmask.
    flags_lights: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SmokeLightGpu {
    pos_radius: [f32; 4],
    color_intensity: [f32; 4],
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
    counts: [u32; 4],
    clouds: [Layer; LIMIT],
    lights: [SmokeLightGpu; MAX_SMOKE_LIGHTS],
    tiles: [[u32; 4]; SMOKE_TILE_COUNT],
}

#[derive(Resource, Default)]
struct Frame {
    clouds: Vec<ActiveSmokeCloud>,
    mask: Vec<u8>,
    carve_rays: Vec<ActiveCarveRay>,
    carve_spheres: Vec<ActiveCarveSphere>,
    lights: Vec<DynamicLightInput>,
    wind_time: f64,
    rain_level: f32,
    blizzard_haze: f32,
    cfg: Sector0RenderConfig,
}

fn step_active_carves(
    rays: &mut Vec<ActiveCarveRay>,
    spheres: &mut Vec<ActiveCarveSphere>,
    dt: f32,
) {
    let dt = if dt.is_finite() && dt > 0.0 {
        dt.min(0.25)
    } else {
        0.0
    };
    rays.retain_mut(|r| {
        r.age_s += dt;
        r.age_s.is_finite() && r.max_age_s.is_finite() && r.age_s < r.max_age_s
    });
    spheres.retain_mut(|s| {
        s.age_s += dt;
        s.age_s.is_finite() && s.max_age_s.is_finite() && s.age_s < s.max_age_s
    });
}

fn push_active_carve_ray(rays: &mut Vec<ActiveCarveRay>, ev: SmokeCarveRayEvent) {
    if !ev.p0.iter().all(|v| v.is_finite())
        || !ev.p1.iter().all(|v| v.is_finite())
        || !ev.radius_m.is_finite()
        || ev.radius_m <= 0.0
        || !ev.max_age_s.is_finite()
        || ev.max_age_s <= 0.0
        || !ev.flash_strength.is_finite()
        || !ev.seed.is_finite()
    {
        return;
    }
    let seg_len_sq = (ev.p1[0] - ev.p0[0]).powi(2)
        + (ev.p1[1] - ev.p0[1]).powi(2)
        + (ev.p1[2] - ev.p0[2]).powi(2);
    if seg_len_sq < 1e-4 {
        return;
    }
    // Merge consecutive frames from the same bullet/projectile ID (encoded in `seed > 0`)
    // into one continuous tunnel ray instead of duplicating slots.
    if ev.seed > 0.0
        && let Some(existing) = rays
            .iter_mut()
            .rev()
            .find(|r| r.seed.to_bits() == ev.seed.to_bits())
    {
        existing.p1 = ev.p1;
        existing.radius_m = existing.radius_m.max(ev.radius_m.min(3.5));
        existing.max_age_s = existing.max_age_s.max(ev.max_age_s.min(6.0));
        existing.flash_strength = existing.flash_strength.max(ev.flash_strength.clamp(0.0, 2.5));
        return;
    }
    if rays.len() >= MAX_CARVE_RAYS {
        let evict_idx = rays
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| (a.age_s / a.max_age_s).total_cmp(&(b.age_s / b.max_age_s)))
            .map_or(0, |(idx, _)| idx);
        rays.remove(evict_idx);
    }
    rays.push(ActiveCarveRay {
        p0: ev.p0,
        p1: ev.p1,
        radius_m: ev.radius_m.min(3.5),
        age_s: 0.0,
        max_age_s: ev.max_age_s.min(6.0),
        flash_strength: ev.flash_strength.clamp(0.0, 2.5),
        seed: ev.seed,
    });
}

fn push_active_carve_sphere(spheres: &mut Vec<ActiveCarveSphere>, ev: SmokeCarveSphereEvent) {
    if !ev.center.iter().all(|v| v.is_finite())
        || !ev.radius_m.is_finite()
        || ev.radius_m <= 0.0
        || !ev.max_age_s.is_finite()
        || ev.max_age_s <= 0.0
        || !ev.flash_glow.is_finite()
        || !ev.seed.is_finite()
    {
        return;
    }
    if spheres.len() >= MAX_CARVE_SPHERES {
        let evict_idx = spheres
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| (a.age_s / a.max_age_s).total_cmp(&(b.age_s / b.max_age_s)))
            .map_or(0, |(idx, _)| idx);
        spheres.remove(evict_idx);
    }
    spheres.push(ActiveCarveSphere {
        center: ev.center,
        radius_m: ev.radius_m.min(12.0),
        age_s: 0.0,
        max_age_s: ev.max_age_s.min(8.0),
        flash_glow: ev.flash_glow.clamp(0.0, 3.0),
        seed: ev.seed,
    });
}

#[inline]
fn dist_sq_point_segment(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq <= 1e-8 {
        return (p - a).length_squared();
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    (p - (a + ab * t)).length_squared()
}

/// Computes `(ray_mask_lo, ray_mask_hi, sphere_mask)` for a single cloud bounding sphere against
/// active relative-space GPU carve rays and spheres (`r + r_cut * 1.8` inclusive margin).
/// Skips explosion carve spheres for freshly spawned blast clouds (`is_blast_cloud && cloud_age <= sphere_age + 0.35`)
/// to prevent client self-blowout.
#[allow(clippy::too_many_arguments)]
fn compute_cloud_carve_masks(
    cloud_center: Vec3,
    cloud_radius: f32,
    is_blast_cloud: bool,
    cloud_age: f32,
    rays: &[SmokeCarveRayGpu],
    ray_count: usize,
    spheres: &[SmokeCarveSphereGpu],
    sphere_count: usize,
) -> (u32, u32, u32) {
    let mut ray_mask_lo = 0u32;
    let mut ray_mask_hi = 0u32;
    let mut sphere_mask = 0u32;

    for (ri, r) in rays.iter().take(ray_count.min(MAX_CARVE_RAYS)).enumerate() {
        let p0 = Vec3::new(r.p0_radius[0], r.p0_radius[1], r.p0_radius[2]);
        let p1 = Vec3::new(r.p1_age[0], r.p1_age[1], r.p1_age[2]);
        let r_cut = r.p0_radius[3].max(0.0);
        let inflate = cloud_radius + r_cut * 1.8;
        if dist_sq_point_segment(cloud_center, p0, p1) <= inflate * inflate {
            if ri < 32 {
                ray_mask_lo |= 1u32 << ri;
            } else {
                ray_mask_hi |= 1u32 << (ri - 32);
            }
        }
    }

    for (si, s) in spheres
        .iter()
        .take(sphere_count.min(MAX_CARVE_SPHERES))
        .enumerate()
    {
        if is_blast_cloud && cloud_age <= s.timing[0] + 0.35 {
            continue;
        }
        let center = Vec3::new(s.center_radius[0], s.center_radius[1], s.center_radius[2]);
        let r_cut = s.center_radius[3].max(0.0);
        let inflate = cloud_radius + r_cut * 1.8;
        if (cloud_center - center).length_squared() <= inflate * inflate {
            sphere_mask |= 1u32 << si;
        }
    }

    (ray_mask_lo, ray_mask_hi, sphere_mask)
}

/// Computes smoke distance-fog tint anchored to `HORIZON_NIGHT` at night (no artificial grey floor).
fn compute_smoke_fog_tint(day: f32, rain_level: f32) -> Vec3 {
    let rain_dim = 1.0 - 0.32 * rain_level.clamp(0.0, 1.0);
    let day_clamped = if day.is_finite() {
        day.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let day_lift = (day_clamped / 0.62).clamp(0.0, 1.0);
    let day_smooth = day_lift * day_lift * (3.0 - 2.0 * day_lift);
    let fog_day = Vec3::new(0.52, 0.56, 0.62) * rain_dim;
    HORIZON_NIGHT.lerp(fog_day, day_smooth)
}

/// Conservative frustum-vs-sphere test (works for forward-Z, reverse-Z, and infinite reverse-Z),
/// always keeping clouds enclosing the camera and padding radius for wind lean + curl warp.
fn cloud_in_frustum(clip_from_rel: &Mat4, eye: Vec3, center: Vec3, radius: f32) -> bool {
    if !center.is_finite() || !radius.is_finite() || radius <= 0.0 {
        return false;
    }
    let cull_r = radius * 1.18 + 0.45;
    if (center - eye).length_squared() <= cull_r * cull_r {
        return true;
    }
    let r0 = clip_from_rel.row(0);
    let r1 = clip_from_rel.row(1);
    let r2 = clip_from_rel.row(2);
    let r3 = clip_from_rel.row(3);
    let planes = [
        r3 + r0, // left
        r3 - r0, // right
        r3 + r1, // bottom
        r3 - r1, // top
        r3 - r2, // near (reverse-Z) / far (standard)
        r2,      // far (reverse-Z) / near (standard)
    ];
    for p in planes {
        let len = p.truncate().length();
        if len > 1e-6
            && (p.x * center.x + p.y * center.y + p.z * center.z + p.w) < -cull_r * len
        {
            return false;
        }
    }
    true
}

/// Bins frustum-visible front-to-back clouds into the 16x8 screen tile grid, capping each tile at
/// `MAX_CLOUDS_PER_TILE` (6) closest clouds so empty tiles run zero raymarch loops.
fn bin_clouds_to_screen_tiles(
    clip_from_rel: &Mat4,
    eye: Vec3,
    clouds: &[Layer],
    count: usize,
) -> [[u32; 4]; SMOKE_TILE_COUNT] {
    let mut tiles = [[0u32; 4]; SMOKE_TILE_COUNT];
    let mut tile_counts = [0u8; SMOKE_TILE_COUNT];
    let active = count.min(clouds.len()).min(LIMIT);

    for (ci, c) in clouds.iter().take(active).enumerate() {
        let center = Vec3::new(c.sphere[0], c.sphere[1], c.sphere[2]);
        let r = c.sphere[3] * 1.18 + 0.45;
        if !center.is_finite() || !r.is_finite() || r <= 0.0 {
            continue;
        }
        let (tx0, tx1, ty0, ty1) = if (center - eye).length_squared() <= r * r * 3.0 {
            (0usize, SMOKE_TILE_COLS - 1, 0usize, SMOKE_TILE_ROWS - 1)
        } else {
            let mut min_u = f32::INFINITY;
            let mut max_u = f32::NEG_INFINITY;
            let mut min_v = f32::INFINITY;
            let mut max_v = f32::NEG_INFINITY;
            let mut crosses_eye = false;
            for sx in [-1.0_f32, 1.0] {
                for sy in [-1.0_f32, 1.0] {
                    for sz in [-1.0_f32, 1.0] {
                        let corner = center + Vec3::new(sx * r, sy * r, sz * r);
                        let clip = *clip_from_rel * corner.extend(1.0);
                        if !clip.is_finite() || clip.w <= 0.05 {
                            crosses_eye = true;
                            break;
                        }
                        let u = (clip.x / clip.w) * 0.5 + 0.5;
                        let v = 0.5 - (clip.y / clip.w) * 0.5;
                        min_u = min_u.min(u);
                        max_u = max_u.max(u);
                        min_v = min_v.min(v);
                        max_v = max_v.max(v);
                    }
                    if crosses_eye {
                        break;
                    }
                }
                if crosses_eye {
                    break;
                }
            }
            if crosses_eye {
                (0usize, SMOKE_TILE_COLS - 1, 0usize, SMOKE_TILE_ROWS - 1)
            } else if max_u < 0.0 || min_u > 1.0 || max_v < 0.0 || min_v > 1.0 {
                continue;
            } else {
                let x0 = ((min_u * SMOKE_TILE_COLS as f32).floor() as i32)
                    .clamp(0, SMOKE_TILE_COLS as i32 - 1) as usize;
                let x1 = ((max_u * SMOKE_TILE_COLS as f32).floor() as i32)
                    .clamp(0, SMOKE_TILE_COLS as i32 - 1) as usize;
                let y0 = ((min_v * SMOKE_TILE_ROWS as f32).floor() as i32)
                    .clamp(0, SMOKE_TILE_ROWS as i32 - 1) as usize;
                let y1 = ((max_v * SMOKE_TILE_ROWS as f32).floor() as i32)
                    .clamp(0, SMOKE_TILE_ROWS as i32 - 1) as usize;
                (x0, x1, y0, y1)
            }
        };

        for ty in ty0..=ty1 {
            let row = ty * SMOKE_TILE_COLS;
            for tx in tx0..=tx1 {
                let tidx = row + tx;
                if usize::from(tile_counts[tidx]) >= MAX_CLOUDS_PER_TILE {
                    continue;
                }
                tile_counts[tidx] += 1;
                if ci < 32 {
                    tiles[tidx][0] |= 1u32 << ci;
                } else {
                    tiles[tidx][1] |= 1u32 << (ci - 32);
                }
            }
        }
    }
    tiles
}

/// Picks up to `MAX_LIGHTS_PER_CLOUD` (4) brightest intersecting lights from `lights[..light_count]`
/// for one cloud, packed as a 16-bit bitmask into bits `16..31` of `Layer::flags_lights`.
fn select_cloud_light_mask(
    cloud_center: Vec3,
    cloud_radius: f32,
    lights: &[SmokeLightGpu],
    light_count: usize,
) -> u16 {
    let n = light_count.min(lights.len()).min(MAX_SMOKE_LIGHTS);
    if n == 0 || !cloud_center.is_finite() || !cloud_radius.is_finite() {
        return 0;
    }
    let mut hits: [(f32, usize); MAX_SMOKE_LIGHTS] = [(0.0, 0); MAX_SMOKE_LIGHTS];
    let mut hit_count = 0usize;
    for (li, l) in lights.iter().take(n).enumerate() {
        let l_pos = Vec3::new(l.pos_radius[0], l.pos_radius[1], l.pos_radius[2]);
        let l_r = l.pos_radius[3];
        let intensity = l.color_intensity[3];
        if l_r <= 0.01 || intensity <= 0.01 {
            continue;
        }
        let d2 = (l_pos - cloud_center).length_squared();
        let reach = cloud_radius + l_r;
        if d2 <= reach * reach {
            hits[hit_count] = (intensity / (d2 + 1.0), li);
            hit_count += 1;
        }
    }
    if hit_count == 0 {
        return 0;
    }
    hits[..hit_count].sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut mask = 0u16;
    for &(_, li) in hits.iter().take(hit_count.min(MAX_LIGHTS_PER_CLOUD)) {
        mask |= 1u16 << li;
    }
    mask
}

#[inline]
fn worley_hash3(x: i32, y: i32, z: i32, seed: u32) -> [f32; 3] {
    let mut h = (x as u32).wrapping_mul(374_761_393)
        ^ (y as u32).wrapping_mul(668_265_263)
        ^ (z as u32).wrapping_mul(2_147_483_647)
        ^ seed.wrapping_mul(1_597_334_677);
    h = (h ^ (h >> 15)).wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(3_266_489_917);
    h ^= h >> 16;
    [
        (h & 0xFF) as f32 / 255.0,
        ((h >> 8) & 0xFF) as f32 / 255.0,
        ((h >> 16) & 0xFF) as f32 / 255.0,
    ]
}

fn sample_tileable_worley(u: f32, v: f32, w: f32, cells: i32, seed: u32) -> f32 {
    let px = u * cells as f32;
    let py = v * cells as f32;
    let pz = w * cells as f32;
    let cx = px.floor() as i32;
    let cy = py.floor() as i32;
    let cz = pz.floor() as i32;
    let mut min_d2 = 4.0_f32;
    for dz in -1..=1 {
        for dy in -1..=1 {
            for dx in -1..=1 {
                let nx = cx + dx;
                let ny = cy + dy;
                let nz = cz + dz;
                let j = worley_hash3(
                    nx.rem_euclid(cells),
                    ny.rem_euclid(cells),
                    nz.rem_euclid(cells),
                    seed,
                );
                let ddx = px - (nx as f32 + 0.15 + 0.70 * j[0]);
                let ddy = py - (ny as f32 + 0.15 + 0.70 * j[1]);
                let ddz = pz - (nz as f32 + 0.15 + 0.70 * j[2]);
                min_d2 = min_d2.min(ddx * ddx + ddy * ddy + ddz * ddz);
            }
        }
    }
    1.0 - (min_d2.sqrt() * 1.15).clamp(0.0, 1.0)
}

fn sample_tileable_value_noise(u: f32, v: f32, w: f32, cells: i32, seed: u32) -> f32 {
    let px = u * cells as f32;
    let py = v * cells as f32;
    let pz = w * cells as f32;
    let cx = px.floor() as i32;
    let cy = py.floor() as i32;
    let cz = pz.floor() as i32;
    let fx = px - cx as f32;
    let fy = py - cy as f32;
    let fz = pz - cz as f32;
    let sx = fx * fx * (3.0 - 2.0 * fx);
    let sy = fy * fy * (3.0 - 2.0 * fy);
    let sz = fz * fz * (3.0 - 2.0 * fz);
    let corner = |dx: i32, dy: i32, dz: i32| -> f32 {
        worley_hash3(
            (cx + dx).rem_euclid(cells),
            (cy + dy).rem_euclid(cells),
            (cz + dz).rem_euclid(cells),
            seed,
        )[0]
    };
    let c000 = corner(0, 0, 0);
    let c100 = corner(1, 0, 0);
    let c010 = corner(0, 1, 0);
    let c110 = corner(1, 1, 0);
    let c001 = corner(0, 0, 1);
    let c101 = corner(1, 0, 1);
    let c011 = corner(0, 1, 1);
    let c111 = corner(1, 1, 1);
    let c00 = c000 + (c100 - c000) * sx;
    let c10 = c010 + (c110 - c010) * sx;
    let c01 = c001 + (c101 - c001) * sx;
    let c11 = c011 + (c111 - c011) * sx;
    let c0 = c00 + (c10 - c00) * sy;
    let c1 = c01 + (c11 - c01) * sy;
    c0 + (c1 - c0) * sz
}

/// Generates a deterministic `32x32x32` `Rgba8Unorm` seamlessly tileable 3D Worley/FBM texture:
/// `.r` = 4-cell Worley billow, `.g` = 8-cell Worley detail, `.b` = 2-octave FBM, `.a` = combined billow.
fn generate_worley_fbm_3d_rgba8() -> Vec<u8> {
    let side = WORLEY_TEX_SIZE as usize;
    let inv = 1.0 / side as f32;
    let mut out = Vec::with_capacity(side * side * side * 4);
    for iz in 0..side {
        let w = (iz as f32 + 0.5) * inv;
        for iy in 0..side {
            let v = (iy as f32 + 0.5) * inv;
            for ix in 0..side {
                let u = (ix as f32 + 0.5) * inv;
                let w1 = sample_tileable_worley(u, v, w, 4, 101);
                let w2 = sample_tileable_worley(u, v, w, 8, 211);
                let fbm = 0.60 * sample_tileable_value_noise(u, v, w, 4, 307)
                    + 0.40 * sample_tileable_value_noise(u, v, w, 8, 409);
                let combined = (w1 * 0.65 + w2 * 0.25 + fbm * 0.10).clamp(0.0, 1.0);
                out.push((w1.clamp(0.0, 1.0) * 255.0).round() as u8);
                out.push((w2.clamp(0.0, 1.0) * 255.0).round() as u8);
                out.push((fbm.clamp(0.0, 1.0) * 255.0).round() as u8);
                out.push((combined * 255.0).round() as u8);
            }
        }
    }
    out
}

/// Selects the top-16 nearest bright dynamic lights that intersect at least one active smoke cloud.
fn select_top_smoke_lights(
    lights: &[DynamicLightInput],
    origin: bevy::math::DVec3,
    clouds: &[Layer],
    cloud_count: usize,
) -> ([SmokeLightGpu; MAX_SMOKE_LIGHTS], usize) {
    let mut out = [SmokeLightGpu::zeroed(); MAX_SMOKE_LIGHTS];
    if lights.is_empty() || cloud_count == 0 {
        return (out, 0);
    }
    let active_clouds = &clouds[..cloud_count.min(clouds.len())];
    let mut candidates: Vec<(f32, SmokeLightGpu)> = Vec::new();

    for l in lights {
        if !l.is_finite() || l.intensity <= 0.01 || l.radius <= 0.2 {
            continue;
        }
        let pos_rel = (bevy::math::DVec3::from_array(l.pos_world) - origin).as_vec3();
        if !pos_rel.is_finite() {
            continue;
        }
        let mut best_dist_sq = f32::INFINITY;
        let mut hits_any = false;
        for c in active_clouds {
            let cc = Vec3::new(c.sphere[0], c.sphere[1], c.sphere[2]);
            let cr = c.sphere[3];
            let d2 = (pos_rel - cc).length_squared();
            let reach = cr + l.radius;
            if d2 <= reach * reach {
                hits_any = true;
                best_dist_sq = best_dist_sq.min(d2);
            }
        }
        if !hits_any {
            continue;
        }
        let intensity = if l.is_spotlight() {
            l.intensity * 0.45
        } else {
            l.intensity
        };
        let score = intensity / (best_dist_sq + 1.0);
        candidates.push((
            score,
            SmokeLightGpu {
                pos_radius: [pos_rel.x, pos_rel.y, pos_rel.z, l.radius.min(48.0)],
                color_intensity: [
                    l.color_hdr[0].clamp(0.0, 8.0),
                    l.color_hdr[1].clamp(0.0, 8.0),
                    l.color_hdr[2].clamp(0.0, 8.0),
                    intensity.min(16.0),
                ],
            },
        ));
    }

    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    let n = candidates.len().min(MAX_SMOKE_LIGHTS);
    for (dst, (_, gpu)) in out.iter_mut().zip(candidates.into_iter().take(n)) {
        *dst = gpu;
    }
    (out, n)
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
                Render,
                ensure_smoke_occlusion_target.in_set(RenderSystems::PrepareResources),
            )
            .add_systems(
                Core3d,
                draw.in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward)
                    .after(super::hdr_lighting::run_hdr_lighting)
                    .after(super::water_pass::run_water_pass)
                    .after(super::glass_pass::run_glass_pass)
                    .after(super::geo_gbuffer::draw_geo_forward_off)
                    .before(super::vfx_pass::run_vfx_pass)
                    .before(super::ambient_particles::run_ambient_particles),
            );
    }
}

fn ensure_smoke_occlusion_target(
    mut commands: Commands,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    fallback: Option<Res<FallbackSmokeOcclusion>>,
    occl: Option<Res<SmokeOcclusionTarget>>,
) {
    if fallback.is_some() && occl.is_some() {
        return;
    }
    let fb = FallbackSmokeOcclusion::create(device.wgpu_device(), &queue);
    if occl.is_none() {
        commands.insert_resource(SmokeOcclusionTarget {
            view: fb.view.clone(),
            sampler: fb.sampler.clone(),
            size: UVec2::ONE,
            has_active_smoke: false,
        });
    }
    if fallback.is_none() {
        commands.insert_resource(fb);
    }
}

fn extract(mut main: ResMut<MainWorld>, mut frame: ResMut<Frame>) {
    let dt = main.get_resource::<Time>().map_or(0.0, Time::delta_secs);
    let frame = &mut *frame;
    step_active_carves(&mut frame.carve_rays, &mut frame.carve_spheres, dt);
    if let Some(mut queue) = main.get_resource_mut::<SmokeCarveQueue>() {
        for ev in queue.rays.drain(..) {
            push_active_carve_ray(&mut frame.carve_rays, ev);
        }
        for ev in queue.spheres.drain(..) {
            push_active_carve_sphere(&mut frame.carve_spheres, ev);
        }
    }

    frame.wind_time = super::wind::clock(&main);
    frame.mask.clear();
    frame.clouds.clear();
    if let Some(pool) = main.get_resource::<Sector0VfxPool>() {
        frame.clouds.clone_from(&pool.smoke_clouds);
        for cloud in pool.smoke_clouds.iter().take(LIMIT) {
            cloud.append_mask(&mut frame.mask);
        }
    }
    frame.lights.clear();
    if let Some(lights) = main.get_resource::<Sector0DynamicLights>() {
        frame.lights.extend(
            lights
                .transient_lights
                .iter()
                // Skip ultra-short gunfire muzzle flashes (<= 0.14 s) so shooting never flashes smoke clouds.
                .filter(|l| l.is_finite() && (l.ttl_sec.is_none() || l.initial_ttl > 0.14))
                .cloned(),
        );
        frame
            .lights
            .extend(lights.test_lights.iter().filter(|l| l.is_finite()).cloned());
        if let Some(fl) = lights
            .infantry_flashlight
            .as_ref()
            .filter(|l| l.is_finite())
        {
            frame.lights.push(fl.clone());
        }
        frame.lights.extend(
            lights
                .remote_flashlights
                .iter()
                .filter(|l| l.is_finite())
                .cloned(),
        );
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
    carve_buffer: w::Buffer,
    volume: w::Texture,
    grid: w::TextureView,
    sampler: w::Sampler,
    _worley_tex: w::Texture,
    worley_view: w::TextureView,
    worley_sampler: w::Sampler,
    half_size: UVec2,
    half_tex: w::Texture,
    half_view: w::TextureView,
    occl_tex: w::Texture,
    occl_view: w::TextureView,
    uploaded: Vec<u8>,
}

impl Pipeline {
    fn create_half_target(
        device: &w::Device,
        half_size: UVec2,
        label: &'static str,
    ) -> (w::Texture, w::TextureView) {
        let tex = device.create_texture(&w::TextureDescriptor {
            label: Some(label),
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
            let (tex, view) = Self::create_half_target(device, half_size, "smoke half-res target");
            let (occl_tex, occl_view) =
                Self::create_half_target(device, half_size, "smoke half-res occlusion");
            self.half_size = half_size;
            self.half_tex = tex;
            self.half_view = view;
            self.occl_tex = occl_tex;
            self.occl_view = occl_view;
        }
    }

    fn new(
        device: &w::Device,
        queue: &w::Queue,
        format: w::TextureFormat,
        half_size: UVec2,
    ) -> Self {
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
        let carve_buffer = device.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some("smoke carve data"),
            contents: bytemuck::bytes_of(&SmokeCarveUniform::zeroed()),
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
                targets: &[
                    Some(w::ColorTargetState {
                        format: w::TextureFormat::Rgba16Float,
                        blend: None,
                        write_mask: w::ColorWrites::ALL,
                    }),
                    Some(w::ColorTargetState {
                        format: w::TextureFormat::Rgba16Float,
                        blend: None,
                        write_mask: w::ColorWrites::ALL,
                    }),
                ],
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
        let worley_tex = device.create_texture(&w::TextureDescriptor {
            label: Some("smoke worley fbm 3d"),
            size: w::Extent3d {
                width: WORLEY_TEX_SIZE,
                height: WORLEY_TEX_SIZE,
                depth_or_array_layers: WORLEY_TEX_SIZE,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: w::TextureDimension::D3,
            format: w::TextureFormat::Rgba8Unorm,
            usage: w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let worley_data = generate_worley_fbm_3d_rgba8();
        queue.write_texture(
            w::TexelCopyTextureInfo {
                texture: &worley_tex,
                mip_level: 0,
                origin: w::Origin3d::ZERO,
                aspect: w::TextureAspect::All,
            },
            &worley_data,
            w::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(WORLEY_TEX_SIZE * 4),
                rows_per_image: Some(WORLEY_TEX_SIZE),
            },
            w::Extent3d {
                width: WORLEY_TEX_SIZE,
                height: WORLEY_TEX_SIZE,
                depth_or_array_layers: WORLEY_TEX_SIZE,
            },
        );
        let worley_view = worley_tex.create_view(&w::TextureViewDescriptor::default());
        let worley_sampler = device.create_sampler(&w::SamplerDescriptor {
            label: Some("smoke worley repeat"),
            address_mode_u: w::AddressMode::Repeat,
            address_mode_v: w::AddressMode::Repeat,
            address_mode_w: w::AddressMode::Repeat,
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            ..Default::default()
        });
        let (half_tex, half_view) =
            Self::create_half_target(device, half_size, "smoke half-res target");
        let (occl_tex, occl_view) =
            Self::create_half_target(device, half_size, "smoke half-res occlusion");
        Self {
            format,
            pipeline,
            composite_pipeline,
            buffer,
            carve_buffer,
            volume,
            grid,
            sampler,
            _worley_tex: worley_tex,
            worley_view,
            worley_sampler,
            half_size,
            half_tex,
            half_view,
            occl_tex,
            occl_view,
            uploaded: Vec::new(),
        }
    }
}

fn reset_occlusion_to_fallback(
    occl_target: &mut Option<ResMut<SmokeOcclusionTarget>>,
    fallback: Option<&FallbackSmokeOcclusion>,
) {
    if let (Some(occl), Some(fb)) = (occl_target.as_deref_mut(), fallback) {
        if occl.has_active_smoke || occl.size != UVec2::ONE {
            occl.view = fb.view.clone();
            occl.size = UVec2::ONE;
            occl.has_active_smoke = false;
        }
    } else if let Some(occl) = occl_target.as_deref_mut() {
        occl.has_active_smoke = false;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw(
    mut commands: Commands,
    view: ViewQuery<&ViewTarget>,
    frame: Res<Frame>,
    camera: Option<Res<FrameView>>,
    sky: Option<Res<ExtractedSky>>,
    depth: Option<Res<Sector0DepthCopy>>,
    hdr: Option<Res<Sector0HdrTarget>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut state: Local<Option<Pipeline>>,
    fallback: Option<Res<FallbackSmokeOcclusion>>,
    mut occl_target: Option<ResMut<SmokeOcclusionTarget>>,
    times: Option<Res<super::gpu_timers::GpuSamples>>,
    mut clock: Local<super::gpu_timers::PassClock>,
    mut ctx: RenderContext,
) {
    if frame.clouds.is_empty() {
        reset_occlusion_to_fallback(&mut occl_target, fallback.as_deref());
        return;
    }
    let (Some(camera), Some(depth)) = (camera, depth) else {
        reset_occlusion_to_fallback(&mut occl_target, fallback.as_deref());
        return;
    };
    let clip_from_rel = Mat4::from_cols_array(&camera.clip_from_relative.to_cols_array());
    let inverse = clip_from_rel.inverse();
    if !clip_from_rel.is_finite() || !inverse.is_finite() {
        reset_occlusion_to_fallback(&mut occl_target, fallback.as_deref());
        return;
    }
    let eye = camera.camera_offset;
    let origin = (camera.camera_section * 16).as_dvec3();

    // Build relative-space CS2 GPU carve buffer (rays + spheres).
    let mut carve_u = SmokeCarveUniform::zeroed();
    let mut ray_count = 0usize;
    for r in frame.carve_rays.iter().take(MAX_CARVE_RAYS) {
        let p0 = (bevy::math::DVec3::from_array(r.p0.map(f64::from)) - origin).as_vec3();
        let p1 = (bevy::math::DVec3::from_array(r.p1.map(f64::from)) - origin).as_vec3();
        if !p0.is_finite() || !p1.is_finite() {
            continue;
        }
        carve_u.rays[ray_count] = SmokeCarveRayGpu {
            p0_radius: [p0.x, p0.y, p0.z, r.radius_m],
            p1_age: [p1.x, p1.y, p1.z, r.age_s],
            meta: [r.max_age_s, r.flash_strength, r.seed, 0.0],
        };
        ray_count += 1;
    }
    let mut sphere_count = 0usize;
    for s in frame.carve_spheres.iter().take(MAX_CARVE_SPHERES) {
        let c = (bevy::math::DVec3::from_array(s.center.map(f64::from)) - origin).as_vec3();
        if !c.is_finite() {
            continue;
        }
        carve_u.spheres[sphere_count] = SmokeCarveSphereGpu {
            center_radius: [c.x, c.y, c.z, s.radius_m],
            timing: [s.age_s, s.max_age_s, s.flash_glow, s.seed],
        };
        sphere_count += 1;
    }

    let mut u = Uniform::zeroed();
    u.inverse = inverse.to_cols_array_2d();
    let wind = gust_origin(camera.camera_section * 16, frame.wind_time);
    u.eye = eye.extend(wind).to_array();
    let day = sky.as_deref().map_or(1., |s| {
        super::atmosphere::field_daylight(s.uniform.angles[0], s.uniform.sky_light[3])
    });
    let thermal = frame.cfg.optics.is_flir();
    let use_hdr = frame.cfg.resolve().use_hdr_pipeline;

    // Frustum-cull on CPU and sort remaining clouds front-to-back from camera so volumetric
    // transmittance and front_t_m are exact when plumes overlap, preserving each cloud's
    // original 3D density volume slot index (`orig_index`).
    let mut ordered: Vec<(f32, usize, Vec3, f32, &ActiveSmokeCloud)> =
        Vec::with_capacity(frame.clouds.len().min(LIMIT));
    for (index, c) in frame.clouds.iter().take(LIMIT).enumerate() {
        let m = &c.event;
        let center = (bevy::math::DVec3::from_array(m.center) - origin).as_vec3()
            + Vec3::from_array(m.velocity) * c.drift();
        if !center.is_finite() {
            continue;
        }
        let radius = m.radius_m * cloud_growth(c.age);
        if !cloud_in_frustum(&clip_from_rel, eye, center, radius) {
            continue;
        }
        let near_dist = (center - eye).length() - radius;
        ordered.push((near_dist, index, center, radius, c));
    }
    ordered.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut count = 0;
    for (_, orig_index, center, radius, c) in ordered {
        let m = &c.event;
        let remaining = m.duration_s - c.age;
        let weight = (c.age * 3.).min(1.) * (remaining * 1.6).clamp(0., 1.);
        if weight <= 0.002 {
            continue;
        }
        let Some(dst) = u.clouds.get_mut(count) else {
            break;
        };
        // Heavy explosion blast-smoke lobes (`cloud_id` bit 31, `vehicle_id == 0`).
        let is_blast_cloud = (m.cloud_id & 0x8000_0000) != 0 && m.vehicle_id == 0;
        let (ray_mask_lo, ray_mask_hi, sphere_mask) = compute_cloud_carve_masks(
            center,
            radius,
            is_blast_cloud,
            c.age,
            &carve_u.rays,
            ray_count,
            &carve_u.spheres,
            sphere_count,
        );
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
                orig_index as f32 + 1.
            } else {
                0.
            },
        ];
        dst.ray_mask_lo = ray_mask_lo;
        dst.ray_mask_hi = ray_mask_hi;
        dst.sphere_mask = sphere_mask;
        dst.flags_lights = u32::from(is_blast_cloud);
        count += 1;
    }
    if count == 0 {
        reset_occlusion_to_fallback(&mut occl_target, fallback.as_deref());
        return;
    }

    let (smoke_lights, light_count) = select_top_smoke_lights(&frame.lights, origin, &u.clouds, count);
    u.lights = smoke_lights;
    for c in &mut u.clouds[..count] {
        let center = Vec3::new(c.sphere[0], c.sphere[1], c.sphere[2]);
        let lmask = select_cloud_light_mask(center, c.sphere[3], &u.lights, light_count);
        c.flags_lights |= u32::from(lmask) << 16;
    }
    u.tiles = bin_clouds_to_screen_tiles(&clip_from_rel, eye, &u.clouds, count);
    u.counts = [ray_count as u32, sphere_count as u32, light_count as u32, 0];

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
        Vec3::new(0.74, 0.72, 0.68)
    } else {
        Vec3::new(0.60, 0.59, 0.56)
    };
    let lit_col = base_tint * rain_dim;
    let fog_tint = compute_smoke_fog_tint(day, frame.rain_level);
    let fog_density = 0.0028 + 0.006 * frame.rain_level + 0.014 * frame.blizzard_haze;
    u.sun_dir = [sun_v.x, sun_v.y, sun_v.z, (frame.wind_time % 3600.0) as f32];
    u.sun_col = [lit_col.x, lit_col.y, lit_col.z, (0.75 + 0.25 * day) * rain_dim];
    u.fog_col = [fog_tint.x, fog_tint.y, fog_tint.z, fog_density];

    let target = view.into_inner();
    let (attachment, format, full_size) = if use_hdr {
        let Some(hdr) = hdr.as_deref() else {
            reset_occlusion_to_fallback(&mut occl_target, fallback.as_deref());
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
        *state = Some(Pipeline::new(dev, &queue, format, half_size));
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
    queue.write_buffer(&p.carve_buffer, 0, bytemuck::bytes_of(&carve_u));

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
            w::BindGroupEntry {
                binding: 4,
                resource: p.carve_buffer.as_entire_binding(),
            },
            w::BindGroupEntry {
                binding: 5,
                resource: w::BindingResource::TextureView(&p.worley_view),
            },
            w::BindGroupEntry {
                binding: 6,
                resource: w::BindingResource::Sampler(&p.worley_sampler),
            },
        ],
    });
    let sample = clock.start(times.as_deref(), dev, "cloud_volume");
    {
        let mut half_pass = ctx
            .command_encoder()
            .begin_render_pass(&w::RenderPassDescriptor {
                label: Some("cloud volume half-res"),
                color_attachments: &[
                    Some(w::RenderPassColorAttachment {
                        view: &p.half_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: w::Operations {
                            load: w::LoadOp::Clear(w::Color::TRANSPARENT),
                            store: w::StoreOp::Store,
                        },
                    }),
                    Some(w::RenderPassColorAttachment {
                        view: &p.occl_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: w::Operations {
                            load: w::LoadOp::Clear(w::Color {
                                r: 10_000.0,
                                g: 1.0,
                                b: 10_000.0,
                                a: 10_000.0,
                            }),
                            store: w::StoreOp::Store,
                        },
                    }),
                ],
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

    // Publish live half-res smoke occlusion MRT view for downstream VFX & ambient particle passes.
    if let Some(occl) = occl_target.as_deref_mut() {
        occl.view = p.occl_view.clone();
        occl.size = p.half_size;
        occl.has_active_smoke = true;
    } else {
        let sampler = fallback.as_deref().map_or_else(
            || {
                dev.create_sampler(&w::SamplerDescriptor {
                    label: Some("smoke occlusion nearest"),
                    mag_filter: w::FilterMode::Nearest,
                    min_filter: w::FilterMode::Nearest,
                    ..Default::default()
                })
            },
            |fb| fb.sampler.clone(),
        );
        commands.insert_resource(SmokeOcclusionTarget {
            view: p.occl_view.clone(),
            sampler,
            size: p.half_size,
            has_active_smoke: true,
        });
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
                resource: w::BindingResource::TextureView(&p.occl_view),
            },
            w::BindGroupEntry {
                binding: 2,
                resource: w::BindingResource::TextureView(&depth.view),
            },
            w::BindGroupEntry {
                binding: 3,
                resource: p.buffer.as_entire_binding(),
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
        assert_eq!(size_of::<Layer>(), 48);
        assert_eq!(size_of::<Layer>() % 16, 0);
        assert_eq!(size_of::<SmokeLightGpu>(), 32);
        assert_eq!(size_of::<SmokeLightGpu>() % 16, 0);
        assert_eq!(size_of::<SmokeCarveRayGpu>(), 48);
        assert_eq!(size_of::<SmokeCarveRayGpu>() % 16, 0);
        assert_eq!(size_of::<SmokeCarveSphereGpu>(), 32);
        assert_eq!(size_of::<SmokeCarveSphereGpu>() % 16, 0);
        assert_eq!(
            size_of::<SmokeCarveUniform>(),
            48 * MAX_CARVE_RAYS + 32 * MAX_CARVE_SPHERES
        );
        assert_eq!(size_of::<SmokeCarveUniform>() % 16, 0);
        assert_eq!(
            size_of::<Uniform>(),
            176 + 48 * LIMIT + 32 * MAX_SMOKE_LIGHTS + 16 * SMOKE_TILE_COUNT
        );
        assert_eq!(size_of::<Uniform>() % 16, 0);
        let post_final = concat!(
            include_str!("../shaders/post_final.wgsl"),
            "\n",
            include_str!("../shaders/camera_feed.wgsl")
        );
        for src in [SHADER, COMPOSITE_SHADER, post_final] {
            let module =
                wgsl::parse_str(src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
            Validator::new(ValidationFlags::all(), Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
        }
    }

    #[test]
    fn cpu_bitmask_culling_sets_lo_hi_and_sphere_bits_precisely() {
        let mut rays = [SmokeCarveRayGpu::zeroed(); MAX_CARVE_RAYS];
        // Ray 0 passes straight through cloud center (10, 2, 0).
        rays[0] = SmokeCarveRayGpu {
            p0_radius: [0.0, 2.0, 0.0, 0.98],
            p1_age: [20.0, 2.0, 0.0, 0.05],
            meta: [2.7, 0.8, 1.0, 0.0],
        };
        // Ray 1 is far away and must NOT set bit 1.
        rays[1] = SmokeCarveRayGpu {
            p0_radius: [0.0, 2.0, 30.0, 0.98],
            p1_age: [20.0, 2.0, 30.0, 0.05],
            meta: [2.7, 0.8, 2.0, 0.0],
        };
        // Ray 35 grazes inside inflated margin r + r_cut * 1.8 = 4.0 + 1.8 = 5.8 m.
        rays[35] = SmokeCarveRayGpu {
            p0_radius: [10.0, 2.0, 5.4, 1.0],
            p1_age: [12.0, 2.0, 5.4, 0.1],
            meta: [2.7, 0.9, 3.0, 0.0],
        };
        let mut spheres = [SmokeCarveSphereGpu::zeroed(); MAX_CARVE_SPHERES];
        // Sphere 2 overlaps cloud (age 0.1 s); sphere 3 misses.
        spheres[2] = SmokeCarveSphereGpu {
            center_radius: [12.0, 2.0, 1.0, 3.8],
            timing: [0.1, 3.2, 1.0, 7.0],
        };
        spheres[3] = SmokeCarveSphereGpu {
            center_radius: [40.0, 2.0, 0.0, 3.8],
            timing: [0.1, 3.2, 1.0, 8.0],
        };

        let (lo, hi, sm) = compute_cloud_carve_masks(
            Vec3::new(10.0, 2.0, 0.0),
            4.0,
            false,
            0.2,
            &rays,
            36,
            &spheres,
            4,
        );
        assert_eq!(lo, 1u32 << 0);
        assert_eq!(hi, 1u32 << (35 - 32));
        assert_eq!(sm, 1u32 << 2);

        // Self-blowout protection: freshly spawned blast cloud (age 0.2 <= 0.1 + 0.35) must NOT
        // be carved by its own explosion sphere, whereas an older blast cloud (age 2.0) MUST be.
        let (_, _, sm_fresh_blast) = compute_cloud_carve_masks(
            Vec3::new(10.0, 2.0, 0.0),
            4.0,
            true,
            0.2,
            &rays,
            36,
            &spheres,
            4,
        );
        assert_eq!(sm_fresh_blast, 0);
        let (_, _, sm_old_blast) = compute_cloud_carve_masks(
            Vec3::new(10.0, 2.0, 0.0),
            4.0,
            true,
            2.0,
            &rays,
            36,
            &spheres,
            4,
        );
        assert_eq!(sm_old_blast, 1u32 << 2);
    }

    #[test]
    fn active_carves_step_expire_and_enforce_gpu_caps() {
        let mut rays = Vec::new();
        let mut spheres = Vec::new();

        // Degenerate / non-finite events are ignored.
        push_active_carve_ray(
            &mut rays,
            SmokeCarveRayEvent {
                p0: [f32::NAN, 0.0, 0.0],
                p1: [1.0, 0.0, 0.0],
                radius_m: 0.68,
                max_age_s: 1.5,
                flash_strength: 0.8,
                seed: 1.0,
            },
        );
        assert!(rays.is_empty());

        for i in 0..(MAX_CARVE_RAYS + 10) {
            push_active_carve_ray(
                &mut rays,
                SmokeCarveRayEvent {
                    p0: [i as f32, 1.0, 0.0],
                    p1: [i as f32, 1.0, 10.0],
                    radius_m: 0.68,
                    max_age_s: 1.0,
                    flash_strength: 0.7,
                    seed: i as f32,
                },
            );
        }
        assert_eq!(rays.len(), MAX_CARVE_RAYS);

        for i in 0..(MAX_CARVE_SPHERES + 5) {
            push_active_carve_sphere(
                &mut spheres,
                SmokeCarveSphereEvent {
                    center: [i as f32 * 4.0, 1.0, 0.0],
                    radius_m: 4.0,
                    max_age_s: 0.5,
                    flash_glow: 1.0,
                    seed: i as f32,
                },
            );
        }
        assert_eq!(spheres.len(), MAX_CARVE_SPHERES);

        // Advance 0.6 s (in three 0.2 s frames): spheres (0.5 s) expire, rays (1.0 s) remain.
        for _ in 0..3 {
            step_active_carves(&mut rays, &mut spheres, 0.2);
        }
        assert!(spheres.is_empty());
        assert_eq!(rays.len(), MAX_CARVE_RAYS);

        // Advance another 0.5 s: all rays expire.
        for _ in 0..3 {
            step_active_carves(&mut rays, &mut spheres, 0.2);
        }
        assert!(rays.is_empty());
    }

    #[test]
    fn select_top_smoke_lights_prioritizes_bright_nearby_lights_and_caps_at_16() {
        let cloud = Layer {
            sphere: [0.0, 2.0, 0.0, 5.0],
            shape: [1.0, 0.0, 1.0, 0.0],
            ray_mask_lo: 0,
            ray_mask_hi: 0,
            sphere_mask: 0,
            flags_lights: 0,
        };
        let mut lights = Vec::new();
        // 20 dim lights near the cloud, 1 bright muzzle flash right inside, and 1 far away.
        for i in 0..20 {
            lights.push(DynamicLightInput::point(
                [1.0 + (i as f64) * 0.2, 2.0, 0.0],
                12.0,
                [1.0, 0.6, 0.2],
                1.5,
            ));
        }
        lights.push(DynamicLightInput::point(
            [0.0, 2.0, 0.0],
            14.0,
            [1.0, 0.55, 0.15],
            12.0,
        ));
        lights.push(DynamicLightInput::point(
            [500.0, 2.0, 0.0],
            10.0,
            [1.0, 0.6, 0.2],
            10.0,
        ));

        let (selected, count) =
            select_top_smoke_lights(&lights, bevy::math::DVec3::ZERO, &[cloud], 1);
        assert_eq!(count, MAX_SMOKE_LIGHTS);
        assert!((selected[0].color_intensity[3] - 12.0).abs() < 1e-4);
        assert!(selected[..count].iter().all(|l| l.pos_radius[0] < 100.0));

        // Per-cloud light selection picks at most 4 brightest intersecting lights, including index 0.
        let cloud_mask =
            select_cloud_light_mask(Vec3::new(0.0, 2.0, 0.0), 5.0, &selected, count);
        assert_eq!(cloud_mask.count_ones() as usize, MAX_LIGHTS_PER_CLOUD);
        assert_ne!(cloud_mask & 1u16, 0, "brightest muzzle flash must be selected");
    }

    #[test]
    fn worley_fbm_3d_texture_is_non_constant_finite_and_tileable() {
        let data = generate_worley_fbm_3d_rgba8();
        let side = WORLEY_TEX_SIZE as usize;
        assert_eq!(data.len(), side * side * side * 4);

        for ch in 0..4 {
            let mut min_v = u8::MAX;
            let mut max_v = u8::MIN;
            for px in data.chunks_exact(4) {
                min_v = min_v.min(px[ch]);
                max_v = max_v.max(px[ch]);
            }
            assert!(
                max_v.saturating_sub(min_v) > 80,
                "channel {ch} should span rich contrast, got [{min_v}, {max_v}]"
            );
        }

        // Seamless periodic tileability across all 3 axes: seam delta matches interior neighbor delta.
        let at = |x: usize, y: usize, z: usize| -> i32 {
            i32::from(data[((z * side + y) * side + x) * 4])
        };
        let mut seam_x = 0i64;
        let mut inner_x = 0i64;
        let mut seam_y = 0i64;
        let mut seam_z = 0i64;
        for a in 0..side {
            for b in 0..side {
                seam_x += (at(0, a, b) - at(side - 1, a, b)).abs() as i64;
                inner_x += (at(15, a, b) - at(16, a, b)).abs() as i64;
                seam_y += (at(a, 0, b) - at(a, side - 1, b)).abs() as i64;
                seam_z += (at(a, b, 0) - at(a, b, side - 1)).abs() as i64;
            }
        }
        let samples = (side * side) as f32;
        let mean_inner = inner_x as f32 / samples;
        for (axis, total) in [("x", seam_x), ("y", seam_y), ("z", seam_z)] {
            let mean_seam = total as f32 / samples;
            assert!(
                mean_seam <= mean_inner * 1.8 + 8.0,
                "axis {axis} wrap seam delta {mean_seam} should match interior {mean_inner}"
            );
        }
    }

    #[test]
    fn frustum_culling_tile_binning_and_night_tint_work_cleanly() {
        let f = 1.0_f32 / (30.0_f32.to_radians()).tan();
        let aspect = 16.0_f32 / 9.0;
        let near = 0.1_f32;
        let vp = Mat4::from_cols(
            Vec4::new(f / aspect, 0.0, 0.0, 0.0),
            Vec4::new(0.0, f, 0.0, 0.0),
            Vec4::new(0.0, 0.0, 0.0, -1.0),
            Vec4::new(0.0, 0.0, near, 0.0),
        );

        // Visible ahead, enclosed by camera, behind camera, and far off-screen left/right.
        assert!(cloud_in_frustum(&vp, Vec3::ZERO, Vec3::new(0.0, 0.0, -30.0), 4.0));
        assert!(cloud_in_frustum(&vp, Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 4.0));
        assert!(!cloud_in_frustum(&vp, Vec3::ZERO, Vec3::new(0.0, 0.0, 30.0), 4.0));
        assert!(!cloud_in_frustum(&vp, Vec3::ZERO, Vec3::new(90.0, 0.0, -25.0), 4.0));

        // 20 stacked clouds at screen center: center tile caps at MAX_CLOUDS_PER_TILE (16) closest,
        // while far corner tiles stay empty (0 clouds).
        let mut clouds = [Layer::zeroed(); LIMIT];
        for (i, c) in clouds.iter_mut().take(20).enumerate() {
            c.sphere = [0.0, 0.0, -40.0 - i as f32 * 4.0, 2.5];
            c.shape = [1.0, 0.0, 1.0, 0.0];
        }
        let tiles = bin_clouds_to_screen_tiles(&vp, Vec3::ZERO, &clouds, 20);
        let center_tile = tiles[4 * SMOKE_TILE_COLS + 8];
        let center_count = (center_tile[0].count_ones() + center_tile[1].count_ones()) as usize;
        assert_eq!(center_count, MAX_CLOUDS_PER_TILE);
        assert_eq!(center_tile[0], (1u32 << MAX_CLOUDS_PER_TILE) - 1);
        assert_eq!(tiles[0], [0, 0, 0, 0], "unoccupied corner tile must stay empty");

        // Night fog tint matches HORIZON_NIGHT with zero grey bias; opening curve starts at 0.50.
        let night = compute_smoke_fog_tint(0.0, 0.0);
        assert!((night - HORIZON_NIGHT).length() < 1e-6);
        assert!((cloud_growth(0.0) - 0.50).abs() < 1e-6);
        assert!(cloud_growth(0.5) > 0.85);

        // Consecutive segments from the same bullet seed merge into one ray in render state.
        let mut rays = Vec::new();
        push_active_carve_ray(
            &mut rays,
            SmokeCarveRayEvent {
                p0: [0.0, 2.0, 0.0],
                p1: [0.0, 2.0, 6.0],
                radius_m: 0.98,
                max_age_s: 2.7,
                flash_strength: 0.72,
                seed: 0.25,
            },
        );
        push_active_carve_ray(
            &mut rays,
            SmokeCarveRayEvent {
                p0: [0.0, 2.0, 6.0],
                p1: [0.0, 2.0, 14.0],
                radius_m: 0.98,
                max_age_s: 2.7,
                flash_strength: 0.72,
                seed: 0.25,
            },
        );
        assert_eq!(rays.len(), 1);
        assert_eq!(rays[0].p0, [0.0, 2.0, 0.0]);
        assert_eq!(rays[0].p1, [0.0, 2.0, 14.0]);
    }
}
