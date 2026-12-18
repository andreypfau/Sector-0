use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::ViewTarget;
use bevy::render::{Extract, ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3, Vec4};
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_render::sky::ExtractedSky;
use mcrs_minecraft_render::{Brightness, CameraOrigin, DeferredFrame, FrameView, WorldPass};

use sector0_protocol::messages::LifeStateKind;

use crate::protocol_bridge::Sector0ClientWorldState;
use crate::render::atmosphere::{Sector0AtmosphereState, WorldHeatPlume};
use crate::render::config::{OpticsMode, Sector0RenderConfig, Sector0ShaderPreset};
use crate::render::depth_copy::Sector0DepthCopy;
use crate::render::flashlight_glare::FlashlightGlareState;
use crate::render::geo_gbuffer::{EntityHeatTarget, draw_geo_forward_off};
use crate::render::hdr_lighting::{Sector0HdrTarget, run_hdr_lighting};
use crate::render::shadow_pass::ShadowAtlasGpu;
use crate::render::vfx_pass::run_vfx_pass;
use crate::render::water_pass::run_water_pass;
use crate::tactical::uav::{
    UavCameraKind, UavControlState, active_uav_record, active_uav_telemetry,
};

fn feed_params(world: &Sector0ClientWorldState, uav: &UavControlState) -> [f32; 4] {
    if !uav.is_live_feed() || uav.tablet_open || uav.impact_static_s > 0.0 {
        return [0.0; 4];
    }
    let Some(rec) = active_uav_record(world, uav) else {
        return [0.0; 4];
    };
    let mode = match UavCameraKind::from_spec_id(&rec.spec_id) {
        UavCameraKind::FpvQuad => 1.0,
        UavCameraKind::MavicGimbal | UavCameraKind::PumaGimbal => 2.0,
        UavCameraKind::LancetNose => 3.0,
        UavCameraKind::ShahedNose => return [0.0; 4],
    };
    let Some(tel) = active_uav_telemetry(world, uav).filter(|t| t.uav_id == rec.uav_id) else {
        return [mode, 0.0, 0.0, 0.0];
    };
    let loss = (1.0 - tel.link_q).clamp(0.0, 1.0);
    if tel.fiber_optic && loss < 0.95 {
        return [mode, 0.0, 0.0, 1.0];
    }
    [mode, loss, tel.jammer_intensity.clamp(0.0, 1.0), 0.0]
}

mod shafts;

const BLOOM_MIPS: usize = 4;
pub const MAX_HEAT_PLUMES: usize = 8;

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
    sun_shape: [f32; 4],
    feed_horizon: [f32; 4],
    weather_combat: [f32; 4],
    status_fx: [f32; 4],
    optics_flags: [u32; 4],
    shock_rings: [[f32; 4]; 4],
    feed: [f32; 4],
    medical: [[f32; 4]; 2],
    scope: [f32; 4],
    scope_center: [f32; 4],
    blizzard: [f32; 4],
    weather_fx: [f32; 4], // x = rain_face, y = pitch_up_01, z = lightning_flash, w = lightning_close
    grade_params: [f32; 4], // x = exposure, y = gamma_inv, z = saturation, w = cas_sharpness
    grade_tint: [f32; 4],   // rgb = highlight_split_tint, w = toe_lift
    combat_visor: [f32; 4], // x = visor_dirt_01, y = visor_dirt_surface_kind, z = heat_shimmer_01, w = visor_dirt_seed
    glare_params: [f32; 4], // xy = screen_uv, z = shock_blind_01, w = adapted_glare_01
    glare_fx: [f32; 4],     // x = afterimage_01, y = beam_radius_uv, z = tint_mode, w = on_screen_01
    tank_fire_fx: [f32; 4], // offset 448: [flash_01, agc_01, sensor_mode_f, bloom_kick]
    heat_plumes_a: [[f32; 4]; MAX_HEAT_PLUMES], // offset 464: [uv_x, uv_y, radius_uv, height_uv]
    heat_plumes_b: [[f32; 4]; MAX_HEAT_PLUMES], // offset 592: [strength, rev_depth, phase_or_rise, active]
}

#[cfg(test)]
pub(crate) const POST_FINAL_UNIFORMS_SIZE: usize = std::mem::size_of::<PostFinalUniforms>();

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

#[derive(Resource)]
pub(crate) struct ExtractedPostFrame {
    config: Sector0RenderConfig,
    atm: Sector0AtmosphereState,
    cam_world_y: f32,
    time_sec: f32,
    world_shown: bool,
    view_distance_chunks: f32,
    strategic_map_active: bool,
    feed: [f32; 4],
    medical: [[f32; 4]; 2],
    blizzard_face: [f32; 2],
    rain_face: f32,
    brightness: f32,
    sharpness_01: f32,
    pub glare: FlashlightGlareState,
    pub tank_fire_fx: [f32; 4],
    shot_optics: [f32; 2],
}

/// Lens motion crests after the flash. A softer, longer negative lobe
/// follows it as exposure recovers. No accumulating full-screen whiteout.
fn shot_optics(age: f32, suppressed: bool, ads: f32, planted: bool) -> [f32; 2] {
    if !(0.0..0.155).contains(&age) || !ads.is_finite() {
        return [0.; 2];
    }
    let smooth = |t: f32| {
        let t = t.clamp(0., 1.);
        t * t * (3. - 2. * t)
    };
    let weight = if suppressed { 0.32 } else { 1. };
    let hold = if planted { 0.52 } else { 1. };
    let impact = smooth(age / 0.018) * (1. - smooth((age - 0.018) / 0.091));
    let flash = 1. - smooth(age / 0.048);
    let iris = smooth((age - 0.015) / 0.042) * (1. - smooth((age - 0.057) / 0.098));
    [
        impact * weight * hold * (1. - 0.28 * ads.clamp(0., 1.)),
        weight * (flash * 0.21 - iris * 0.075),
    ]
}

impl ExtractedPostFrame {
    #[inline]
    #[must_use]
    pub(crate) fn glare_active(&self) -> bool {
        self.glare.glare_active()
    }

    #[inline]
    #[must_use]
    pub(crate) fn should_run_post_chain(&self) -> bool {
        let fire_fx_active = self.tank_fire_fx[0] > 0.001
            || self.tank_fire_fx[1] > 0.001
            || self.tank_fire_fx[3] > 0.001;
        self.world_shown
            && (self.config.resolve().run_post_chain
                || self.feed[0] != 0.0
                || self.glare_active()
                || self.shot_optics != [0.; 2]
                || fire_fx_active
                || !self.atm.shock_rings.is_empty())
    }
}

impl Default for ExtractedPostFrame {
    fn default() -> Self {
        Self {
            config: Sector0RenderConfig::default(),
            atm: Sector0AtmosphereState::default(),
            cam_world_y: 0.0,
            time_sec: 0.0,
            world_shown: false,
            view_distance_chunks: 0.0,
            strategic_map_active: false,
            feed: [0.0; 4],
            medical: [[0.0; 4]; 2],
            blizzard_face: [0.0; 2],
            rain_face: 0.0,
            brightness: 0.5,
            sharpness_01: 0.5,
            glare: FlashlightGlareState::default(),
            tank_fire_fx: [0.0; 4],
            shot_optics: [0.; 2],
        }
    }
}

/// Maps `ClientOptions.brightness` (`0..=1`, neutral `0.5`) to `(exposure_mult, gamma_inv)`.
/// Non-finite inputs fall back cleanly to neutral `(1.0, 1.0)`.
#[inline]
#[must_use]
pub(crate) fn brightness_grade_multipliers(brightness: f32) -> (f32, f32) {
    let b = if brightness.is_finite() {
        brightness.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let delta = b - 0.5;
    let exposure_mult = (delta * 0.90).exp2();
    let gamma_inv = 1.0 / (1.0 + delta * 0.28);
    (exposure_mult, gamma_inv)
}

/// Computes calibrated AgX-lite scene grading `(grade_params, grade_tint)` from time-of-day,
/// overcast/rain weight, brightness slider, and CAS sharpness.
#[must_use]
fn scene_grade_uniforms(
    day_factor: f32,
    overcast: f32,
    brightness: f32,
    cas_sharpness: f32,
) -> ([f32; 4], [f32; 4]) {
    let day = if day_factor.is_finite() {
        day_factor.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let ov = if overcast.is_finite() {
        overcast.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let cas = if cas_sharpness.is_finite() {
        cas_sharpness.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let lerp3 = |a: [f32; 3], b: [f32; 3], t: f32| {
        [
            lerp(a[0], b[0], t),
            lerp(a[1], b[1], t),
            lerp(a[2], b[2], t),
        ]
    };
    let dusk = (4.0 * day * (1.0 - day)).clamp(0.0, 1.0) * (1.0 - ov);

    // Night -> Noon base
    let mut exposure = lerp(1.12, 1.06, day);
    let mut sat = lerp(0.74, 1.04, day);
    let mut tint = lerp3([0.93, 0.97, 1.05], [1.01, 1.00, 0.99], day);
    let mut toe_lift = lerp(0.0005, 0.002, day);

    // Golden hour (clear dawn/dusk peak around day = 0.5)
    exposure = lerp(exposure, 1.14, dusk);
    sat = lerp(sat, 1.08, dusk);
    tint = lerp3(tint, [1.05, 0.99, 0.93], dusk);
    toe_lift = lerp(toe_lift, 0.002, dusk);

    // Overcast / rain scaled by daylight so rainy nights preserve night exposure.
    let day_ov = ov * day;
    exposure = lerp(exposure, 1.02, day_ov);
    sat = lerp(sat, 0.90, day_ov) * (1.0 - 0.08 * ov * (1.0 - day));
    tint = lerp3(tint, [0.97, 0.99, 1.02], day_ov);
    toe_lift = lerp(toe_lift, 0.002, day_ov);

    let (exposure_mult, gamma_inv) = brightness_grade_multipliers(brightness);
    let final_exposure = (exposure * exposure_mult).clamp(0.45, 2.60);
    (
        [final_exposure, gamma_inv, sat.clamp(0.40, 1.35), cas],
        [tint[0], tint[1], tint[2], toe_lift],
    )
}

/// Computes `(sun_screen_dir, sun_shape)` for `PostFinalUniforms`.
/// Always populates daytime solar screen UV, elevation (`sun_screen_dir[3]`), and forward
/// alignment (`sun_shape[3]`) regardless of `enable_godrays` so optical scope reflections and
/// sun glare track the live sun on every preset, while gating godray `energy` (`sun_screen_dir[2]`)
/// strictly on `enable_godrays && use_hdr_pipeline && has_atlas`.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub(crate) fn compute_sun_screen_uniforms(
    clip_from_rel: Mat4,
    cam_fwd: Vec3,
    sun_dir: Vec3,
    strategic_map: bool,
    enable_godrays: bool,
    use_hdr_pipeline: bool,
    has_atlas: bool,
    high_preset: bool,
    rain_level: f32,
    wetness: f32,
) -> ([f32; 4], [f32; 4]) {
    if strategic_map
        || !sun_dir.is_finite()
        || sun_dir.length_squared() <= 0.25
        || sun_dir.y <= 0.0
    {
        return ([0.0; 4], [0.0; 4]);
    }
    let sun_clip = clip_from_rel * sun_dir.extend(0.0);
    let sun_fwd_dot = if cam_fwd.is_finite() {
        cam_fwd.dot(sun_dir)
    } else {
        0.0
    };
    let fwd_clamped = if sun_fwd_dot.is_finite() {
        sun_fwd_dot.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if !sun_clip.is_finite() || sun_clip.w <= 0.02 || sun_fwd_dot <= 0.08 {
        return ([0.5, 0.0, 0.0, sun_dir.y], [0.0, 0.0, 0.0, fwd_clamped]);
    }
    let ndc = sun_clip.truncate() / sun_clip.w;
    if !ndc.is_finite() {
        return ([0.5, 0.0, 0.0, sun_dir.y], [0.0, 0.0, 0.0, fwd_clamped]);
    }
    let uv = [
        (ndc.x * 0.5 + 0.5).clamp(-0.85, 1.85),
        (0.5 - ndc.y * 0.5).clamp(-0.85, 1.85),
    ];
    let godrays_active = enable_godrays && use_hdr_pipeline && has_atlas;
    let energy = if godrays_active {
        shafts::strength(uv, sun_fwd_dot, sun_dir.y, rain_level, wetness)
    } else {
        0.0
    };
    let sun_screen_dir = [uv[0], uv[1], energy, sun_dir.y];
    let sun_shape = if godrays_active {
        let scale = 0.0375 / sun_clip.w.max(0.12);
        // Clamp sun disc sampling footprint in UV so narrow magnified scope FOVs (8..11 deg)
        // stay strictly inside the clear ocular aperture instead of hitting the dark 3D bezel.
        [
            (clip_from_rel.row(0).truncate().length() * scale).min(0.12),
            (clip_from_rel.row(1).truncate().length() * scale).min(0.12),
            if high_preset { 1.0 } else { 0.0 },
            fwd_clamped,
        ]
    } else {
        [0.0, 0.0, 0.0, fwd_clamped]
    };
    (sun_screen_dir, sun_shape)
}

/// Packs a 3D world-space expanding shockwave sphere into `PostFinalUniforms.shock_rings[i]`:
/// `xyz = origin_rel` (camera-section-relative world coords),
/// `w = floor(radius_m * 16.0) + strength` (11-bit radius up to 120 m + 12-bit strength in `0..0.995`).
#[must_use]
pub(crate) fn pack_shock_sphere(
    rel: Vec3,
    cam_off: Vec3,
    age_sec: f32,
    max_age_sec: f32,
    max_radius_m: f32,
) -> Option<[f32; 4]> {
    if !rel.is_finite()
        || !cam_off.is_finite()
        || !max_age_sec.is_finite()
        || max_age_sec <= 1e-4
    {
        return None;
    }
    let frac = if age_sec.is_finite() {
        (age_sec / max_age_sec).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let max_r = if max_radius_m.is_finite() {
        max_radius_m.clamp(3.0, 90.0)
    } else {
        8.0
    };
    let dist_m = (rel - cam_off).length().max(1.0);
    // Keep shockwave local and subtle; cull distant blasts beyond 2.2x their blast radius.
    if dist_m > max_r * 2.2 + 35.0 {
        return None;
    }
    let atten_r = max_r.max(8.0) * 1.15;
    let dist_atten = 1.0 / (1.0 + (dist_m / atten_r).powi(2));
    let strength = ((1.0 - frac).powf(1.8) * dist_atten * 0.85).clamp(0.0, 0.995);
    if strength < 0.015 {
        return None;
    }
    let world_r = (max_r * (0.14 + 0.86 * frac)).clamp(1.0, 120.0);
    let packed = (world_r * 16.0).floor() + strength;
    Some([rel.x, rel.y, rel.z, packed])
}

/// Projects a world-space shockwave ring into screen UV with angular distance scaling and falloff.
#[cfg(test)]
#[must_use]
pub(crate) fn project_shock_ring(
    rel: Vec3,
    cam_off: Vec3,
    clip_from_rel: Mat4,
    age_sec: f32,
    max_age_sec: f32,
    max_radius_m: f32,
) -> Option<[f32; 4]> {
    if !rel.is_finite()
        || !cam_off.is_finite()
        || !max_age_sec.is_finite()
        || max_age_sec <= 1e-4
    {
        return None;
    }
    let frac = if age_sec.is_finite() {
        (age_sec / max_age_sec).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let max_r = if max_radius_m.is_finite() {
        max_radius_m.clamp(3.0, 120.0)
    } else {
        8.0
    };
    let dist_m = (rel - cam_off).length().max(2.0);
    let yield_boost = (0.80 + (max_r / 42.0).clamp(0.0, 0.70)).clamp(0.80, 1.50);
    let atten_r = max_r.max(8.0) * 1.65;
    let dist_atten = 1.0 / (1.0 + (dist_m / atten_r).powi(2));
    let strength = ((1.0 - frac).powf(1.55) * dist_atten * yield_boost).clamp(0.0, 1.0);
    let rc = clip_from_rel * rel.extend(1.0);
    if !rc.is_finite() || rc.w <= 0.1 {
        // Strong explosion immediately engulfing the camera (< 6 m): project as a full-screen
        // expanding pressure wave while keeping distant behind-camera rings culled.
        if dist_m < 6.0 && max_r >= 10.0 && strength > 0.04 {
            let radius_uv = (0.08 + frac * 0.92).clamp(0.08, 1.0);
            return Some([0.5, 0.5, radius_uv, (strength * 0.85).clamp(0.0, 1.0)]);
        }
        return None;
    }
    let ndc = rc.truncate() / rc.w;
    if !ndc.is_finite() {
        return None;
    }
    let world_r = max_r * (0.12 + 0.88 * frac);
    let proj_raw = clip_from_rel.row(1).truncate().length();
    let proj_scale = if proj_raw.is_finite() {
        proj_raw.max(0.5)
    } else {
        1.0
    };
    let radius_uv = (world_r * proj_scale / dist_m).clamp(0.018, 0.98);
    Some([ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5, radius_uv, strength])
}

/// Projects a world-space dominant flashlight source into screen UV and smooth edge visibility
/// `on_screen_01` (`0.0` behind camera or past `|ndc| >= 1.25`, `1.0` inside `|ndc| <= 0.90`).
#[must_use]
pub(crate) fn project_glare_source(
    world_pos: [f64; 3],
    camera_section: [i32; 3],
    clip_from_rel: Mat4,
) -> ([f32; 2], f32) {
    if !world_pos.iter().all(|v| v.is_finite()) {
        return ([0.5, 0.5], 0.0);
    }
    let rel = Vec3::new(
        (world_pos[0] - f64::from(camera_section[0]) * 16.0) as f32,
        (world_pos[1] - f64::from(camera_section[1]) * 16.0) as f32,
        (world_pos[2] - f64::from(camera_section[2]) * 16.0) as f32,
    );
    if !rel.is_finite() {
        return ([0.5, 0.5], 0.0);
    }
    let clip = clip_from_rel * rel.extend(1.0);
    if !clip.is_finite() || clip.w <= 0.05 {
        return ([0.5, 0.5], 0.0);
    }
    let ndc_x = clip.x / clip.w;
    let ndc_y = clip.y / clip.w;
    if !ndc_x.is_finite() || !ndc_y.is_finite() {
        return ([0.5, 0.5], 0.0);
    }
    let uv_x = (ndc_x * 0.5 + 0.5).clamp(-0.5, 1.5);
    let uv_y = (0.5 - ndc_y * 0.5).clamp(-0.5, 1.5);
    let max_ndc = ndc_x.abs().max(ndc_y.abs());
    let edge_t = ((max_ndc - 0.90) / (1.25 - 0.90)).clamp(0.0, 1.0);
    let smooth_edge = edge_t * edge_t * (3.0 - 2.0 * edge_t);
    let on_screen_01 = (1.0 - smooth_edge).clamp(0.0, 1.0);
    ([uv_x, uv_y], on_screen_01)
}

/// Projects a world-space `WorldHeatPlume` into screen-space uniforms `(plume_a, plume_b, score)`:
/// - `plume_a = [uv_x, uv_y, radius_uv, height_uv]`
/// - `plume_b = [strength, rev_depth, rise_speed, active(1.0)]`
/// - `score = strength / dist_m`
#[must_use]
pub(crate) fn project_heat_plume(
    plume: &WorldHeatPlume,
    cam_sec: [i32; 3],
    clip_from_rel: Mat4,
    aspect: f32,
) -> Option<([f32; 4], [f32; 4], f32)> {
    if !plume.pos_world.iter().all(|v| v.is_finite())
        || !plume.radius_m.is_finite()
        || plume.radius_m <= 0.01
        || !plume.height_m.is_finite()
        || plume.height_m <= 0.01
        || !plume.strength.is_finite()
        || plume.strength <= 0.001
        || !plume.lifetime_s.is_finite()
        || plume.lifetime_s <= 1e-4
        || !plume.age_s.is_finite()
        || plume.age_s < 0.0
        || plume.age_s >= plume.lifetime_s
    {
        return None;
    }
    let rel = Vec3::new(
        (plume.pos_world[0] - f64::from(cam_sec[0]) * 16.0) as f32,
        (plume.pos_world[1] - f64::from(cam_sec[1]) * 16.0) as f32,
        (plume.pos_world[2] - f64::from(cam_sec[2]) * 16.0) as f32,
    );
    if !rel.is_finite() {
        return None;
    }
    let clip = clip_from_rel * rel.extend(1.0);
    if !clip.is_finite() || clip.w <= 0.15 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    if !ndc.is_finite() {
        return None;
    }
    let rev_depth = ndc.z;
    if rev_depth <= 1e-6 || rev_depth > 1.0 {
        return None;
    }
    let uv_x = ndc.x * 0.5 + 0.5;
    let uv_y = 0.5 - ndc.y * 0.5;
    let proj_y_raw = clip_from_rel.row(1).truncate().length();
    let proj_y_scale = if proj_y_raw.is_finite() {
        proj_y_raw.max(0.5)
    } else {
        1.0
    };
    let safe_aspect = if aspect.is_finite() {
        aspect.clamp(0.5, 4.0)
    } else {
        16.0 / 9.0
    };
    let dist_m = clip.w.max(0.25);
    let r_m = plume.radius_m.clamp(0.1, 30.0);
    let h_m = plume.height_m.clamp(0.2, 40.0);
    let radius_uv = (0.5 * r_m * proj_y_scale / (dist_m * safe_aspect)).clamp(0.008, 0.45);
    let height_uv = (0.5 * h_m * proj_y_scale / dist_m).clamp(0.012, 0.72);

    // Near-screen / on-screen culling (WGPU UV y=0 is top; plume rises upward to uv_y - height_uv).
    if uv_x + radius_uv < -0.08
        || uv_x - radius_uv > 1.08
        || uv_y + 0.12 < 0.0
        || uv_y - height_uv > 1.08
    {
        return None;
    }

    let life_frac = (plume.age_s / plume.lifetime_s).clamp(0.0, 1.0);
    let life_fade = (1.0 - life_frac).clamp(0.0, 1.0).powf(0.75);
    let max_dist = (r_m.max(1.0) * 55.0).clamp(45.0, 260.0);
    let dist_atten = 1.0 / (1.0 + (dist_m / (max_dist * 0.55)).powi(2));
    let eff_strength = (plume.strength.clamp(0.0, 2.5) * life_fade * dist_atten).clamp(0.0, 1.5);
    if eff_strength < 0.008 {
        return None;
    }
    let rise = if plume.rise_speed.is_finite() {
        plume.rise_speed.clamp(0.5, 25.0)
    } else {
        4.0
    };
    let score = eff_strength / dist_m.max(1.0);
    Some((
        [uv_x, uv_y, radius_uv, height_uv],
        [eff_strength, rev_depth, rise, 1.0],
        score,
    ))
}

/// Projects and packs up to 8 visible on-screen/near-screen strongest plumes sorted by `strength / dist`.
#[must_use]
pub(crate) fn pack_heat_plumes(
    plumes: &[WorldHeatPlume],
    cam_sec: [i32; 3],
    clip_from_rel: Mat4,
    aspect: f32,
) -> ([[f32; 4]; MAX_HEAT_PLUMES], [[f32; 4]; MAX_HEAT_PLUMES]) {
    let mut heat_a = [[0.0_f32; 4]; MAX_HEAT_PLUMES];
    let mut heat_b = [[0.0_f32; 4]; MAX_HEAT_PLUMES];
    if plumes.is_empty() {
        return (heat_a, heat_b);
    }
    let mut projected: Vec<([f32; 4], [f32; 4], f32)> = plumes
        .iter()
        .filter_map(|p| project_heat_plume(p, cam_sec, clip_from_rel, aspect))
        .collect();
    projected.sort_by(|a, b| b.2.total_cmp(&a.2));
    for (idx, (pa, pb, _)) in projected.into_iter().take(MAX_HEAT_PLUMES).enumerate() {
        heat_a[idx] = pa;
        heat_b[idx] = pb;
    }
    (heat_a, heat_b)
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
    shafts: shafts::Shafts,
    capillaries: wgpu::TextureView,
    bloom_extract_pipe: wgpu::RenderPipeline,
    bloom_down_pipe: wgpu::RenderPipeline,
    bloom_up_pipe: wgpu::RenderPipeline,
    bloom_bgl: wgpu::BindGroupLayout,
    bloom_u_buf: wgpu::Buffer,
    bloom_mips: Vec<BloomMip>,
    bloom_down_bgs: Vec<wgpu::BindGroup>,
    bloom_up_bgs: Vec<wgpu::BindGroup>,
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

#[test]
fn drug_transitions_match_java_onset_fade_and_reset() {
    let mut ramps = DrugRamps::default();
    let mut frame = [[0.0; 4]; 2];
    for i in 0..10 {
        frame = medical_params([0., 0., 100., 100.], [10., 0.95, 15., 0.]);
        ramps.apply(&mut frame, 0.1);
        if i == 0 {
            assert!((0.78..0.84).contains(&frame[0][3]));
            assert!((0.01..0.12).contains(&frame[1][0]));
        }
    }
    assert!((frame[0][3] - 0.95).abs() < 0.001);
    assert_eq!(frame[1][0], 1.);
    for i in 0..17 {
        frame = [[0.; 4]; 2];
        ramps.apply(&mut frame, 0.1);
        if i == 0 {
            assert!(frame[0][3] > 0.93 && frame[1][0] > 0.95);
        }
    }
    assert_eq!(frame, [[0.; 4]; 2]);
    frame[0][3] = 0.78;
    ramps.apply(&mut frame, 1.);
    assert_eq!(frame[0][3], 0.78);
}

#[test]
fn medical_tunnel_and_drugs_have_independent_inputs() {
    let healthy = medical_params([0., 0., 100., 100.], [0., 0.9, 0., 0.]);
    assert_eq!(healthy, [[0.; 4]; 2]);
    let hurt = medical_params([0.75, 0.5, 100., 100.], [20., 0.95, 6., 0.1]);
    assert!((hurt[0][2] - 0.805).abs() < 0.001);
    assert_eq!(hurt[0][3], 0.95);
    assert_eq!(hurt[1][0], 0.4);
    assert_eq!(medical_params([1., 1., 0., 0.], [0.; 4])[0][2], 1.);
}

#[test]
fn capillaries_follow_health_and_downed_state() {
    assert_eq!(low_health(0.75, LifeStateKind::Alive), 0.);
    assert!(low_health(0.35, LifeStateKind::Alive) > 0.49);
    assert!(low_health(0.9, LifeStateKind::Downed) >= 0.85);
    assert_eq!(low_health(0., LifeStateKind::Dead), 0.);
}

// Match MedicalShaderBridge.computeFxUniforms. Pain already includes the
// server-side analgesic effect, so it must not be reduced a second time.
fn medical_params(vitals: [f32; 4], drugs: [f32; 4]) -> [[f32; 4]; 2] {
    let clean = |v: f32| if v.is_finite() { v.max(0.) } else { 0. };
    let [hp, pain, water, energy] = vitals.map(clean);
    let [duration, strength, adrenaline, nausea] = drugs.map(clean);
    let deficit = |v: f32, limit: f32| (1. - v / limit).clamp(0., 1.);
    let tunnel = hp * 0.78 + pain * 0.44 + deficit(water, 25.) * 0.35 + deficit(energy, 20.) * 0.35;
    let pk = if duration > 0. { strength.min(1.) } else { 0. };
    let boost = if adrenaline > 0. {
        (adrenaline / 15.).clamp(0.25, 1.)
    } else {
        0.
    };
    [
        [hp.min(1.), pain.min(1.), tunnel.min(1.), pk],
        [boost, nausea.min(1.), 0., 0.],
    ]
}

fn low_health(fraction: f32, state: LifeStateKind) -> f32 {
    match state {
        LifeStateKind::Alive => ((0.65 - fraction) / 0.60).clamp(0., 1.),
        LifeStateKind::Downed => ((0.65 - fraction) / 0.65).clamp(0.85, 1.),
        LifeStateKind::Dead => 0.,
    }
}

// MedicalShaderBridge steps the two effect envelopes separately from the
// remaining item duration. In particular a short server tick is not a cut.
#[derive(Default)]
struct DrugRamps {
    adrenaline: f32,
    morphine: f32,
}

impl DrugRamps {
    fn apply(&mut self, frame: &mut [[f32; 4]; 2], dt: f32) {
        let dt = if dt.is_finite() {
            dt.clamp(0., 0.25)
        } else {
            0.
        };
        let step = |phase: &mut f32, active: bool, rise: f32, fade: f32| {
            let change = if active { dt / rise } else { -dt / fade };
            *phase = (*phase + change).clamp(0., 1.);
            *phase * *phase * (3. - 2. * *phase)
        };
        frame[1][0] = step(&mut self.adrenaline, frame[1][0] > 0., 0.55, 1.50);
        let pk = frame[0][3];
        let m = step(&mut self.morphine, pk >= 0.90, 0.90, 1.60);
        if pk >= 0.90 {
            frame[0][3] = 0.78 + (pk - 0.78) * m;
        } else if m > 0.001 {
            let base = pk.max(0.78 * (m * 4.).min(1.));
            frame[0][3] = base + (0.95 - base) * m;
        }
    }
}

// Smoothly ramps face/visor blizzard exposure: gusts whip in/out fast when stepping under a roof,
// while peripheral frost creeps in gradually outdoors and thaws smoothly inside shelter.
#[derive(Default)]
struct BlizzardFaceRamp {
    gust: f32,
    frost: f32,
}

impl BlizzardFaceRamp {
    fn step(&mut self, dt: f32, exposed: bool, haze: f32, thunder: f32, low_preset: bool) -> [f32; 2] {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.25)
        } else {
            0.0
        };
        let haze = haze.clamp(0.0, 1.0);
        let thunder = thunder.clamp(0.0, 1.0);
        let scale = if low_preset { 0.72 } else { 1.0 };
        let (gust_target, frost_target) = if exposed {
            let storm = ((haze - 0.36) / 0.64).clamp(0.0, 1.0);
            let gust = (storm * (0.28 + 0.72 * thunder) * scale).clamp(0.0, 1.0);
            let frost = (haze * (0.32 + 0.68 * thunder) * scale).clamp(0.0, 1.0);
            (gust, frost)
        } else {
            (0.0, 0.0)
        };
        let ramp = |cur: &mut f32, target: f32, rise: f32, fall: f32| {
            let rate = if target > *cur { rise } else { fall };
            *cur = (*cur + (target - *cur) * (dt * rate).min(1.0)).clamp(0.0, 1.0);
            *cur
        };
        [
            ramp(&mut self.gust, gust_target, 2.0, 3.2),
            ramp(&mut self.frost, frost_target, 0.42, 0.72),
        ]
    }
}

// Smoothly ramps face/visor raindrop wetness outdoors in liquid rain and drains/dries under shelter.
#[derive(Default)]
struct RainFaceRamp {
    wet: f32,
}

impl RainFaceRamp {
    fn step(&mut self, dt: f32, exposed: bool, rain: f32, thunder: f32, low_preset: bool) -> f32 {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.25)
        } else {
            0.0
        };
        let scale = if low_preset { 0.68 } else { 1.0 };
        let target = if exposed {
            (rain.clamp(0.0, 1.0) * (0.68 + 0.32 * thunder.clamp(0.0, 1.0)) * scale).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let rate = if target > self.wet { 0.90 } else { 0.58 };
        self.wet = (self.wet + (target - self.wet) * (dt * rate).min(1.0)).clamp(0.0, 1.0);
        self.wet
    }
}

/// Projects world blizzard wind (`+0.8 X, +0.6 Z`) into screen-space lateral flow and headwind (`0..1`).
#[must_use]
fn project_blizzard_wind(cam_fwd: Vec3, cam_right: Vec3) -> (f32, f32) {
    let wind = Vec2::new(0.8, 0.6);
    let fwd_xz = Vec2::new(cam_fwd.x, cam_fwd.z).normalize_or(Vec2::NEG_Y);
    let right_xz = Vec2::new(cam_right.x, cam_right.z).normalize_or(Vec2::X);
    let wind_screen_x = right_xz.dot(wind).clamp(-1.0, 1.0);
    let headwind_01 = (0.5 - 0.5 * fwd_xz.dot(wind)).clamp(0.0, 1.0);
    (wind_screen_x, headwind_01)
}

fn extract_post_frame(
    main: Res<MainWorld>,
    joined: Extract<Query<&JoinedGame>>,
    mut extracted: ResMut<ExtractedPostFrame>,
    mut ramps: Local<DrugRamps>,
    mut blizzard_ramp: Local<BlizzardFaceRamp>,
    mut rain_ramp: Local<RainFaceRamp>,
) {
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
    extracted.view_distance_chunks = main
        .get_resource::<mcrs_minecraft_client_world::player_view::RequestedViewDistance>()
        .map_or(16., |d| f32::from(d.0));
    extracted.brightness = main
        .get_resource::<Brightness>()
        .map_or(0.5, |b| if b.0.is_finite() { b.0.clamp(0.0, 1.0) } else { 0.5 });
    extracted.sharpness_01 = main
        .get_resource::<crate::menu::Sector0MenuState>()
        .map_or(0.5, |m| f32::from(m.hud.sharpness.min(100)) / 100.0);
    extracted.feed = [0.0; 4];
    extracted.medical = [[0.0; 4]; 2];
    let mut has_medical = false;
    if let Some(ws) = main.get_resource::<Sector0ClientWorldState>() {
        if !extracted.strategic_map_active
            && let Some(uav) = main.get_resource::<UavControlState>()
        {
            extracted.feed = feed_params(ws, uav);
        }
        let local_pid = joined.iter().next().and_then(|j| u32::try_from(j.player_id).ok());
        if let Some(pid) = local_pid
            && let Some(det) = ws.player_medical_detailed.get(&pid)
        {
            extracted.config.medical_desat = 0.;
            if det.life_state != LifeStateKind::Dead {
                has_medical = true;
                let total_hp: f32 = det.zones.iter().map(|z| z.hp.max(0.0)).sum();
                let total_max: f32 = det.zones.iter().map(|z| z.base_max_hp.max(1.0)).sum();
                let hp_frac = (total_hp / total_max.max(1.0)).clamp(0.0, 1.0);
                // Vital-zone loss (Head=0, Thorax=1) and active bleeding drive progressive black
                // tunnel vision immediately — even before losing 35% of total 440 HP or on painkillers.
                let vital_loss = det
                    .zones
                    .iter()
                    .filter(|z| matches!(z.zone, sector0_protocol::BodyZone::Head | sector0_protocol::BodyZone::Thorax))
                    .map(|z| (1.0 - z.hp.max(0.0) / z.base_max_hp.max(1.0)).clamp(0.0, 1.0))
                    .fold(0.0_f32, f32::max);
                let bleed_drive = det
                    .zones
                    .iter()
                    .flat_map(|z| z.wounds.iter())
                    .map(|w| match w.kind {
                        1 => 0.34_f32, // HeavyBleed
                        0 => 0.16_f32, // LightBleed
                        _ => 0.0_f32,
                    })
                    .sum::<f32>()
                    .min(0.68);
                extracted.medical = medical_params(
                    [
                        low_health(hp_frac, det.life_state),
                        det.effective_pain_01,
                        det.hydration,
                        det.energy,
                    ],
                    [
                        det.painkiller_s,
                        det.painkiller_strength,
                        det.adrenaline_s,
                        det.nausea_01,
                    ],
                );
                let trauma_tunnel = (vital_loss * 0.68 + bleed_drive).clamp(0.0, 1.0);
                extracted.medical[0][2] = extracted.medical[0][2].max(trauma_tunnel);
            }
        }
    }
    if let Some(phys) = main.get_resource::<crate::tactical::physics::SecondaryPhysicsState>() {
        let combat_tunnel = (phys.suppression_01 * 0.72 + phys.hit_shock_01 * 0.88).clamp(0.0, 1.0);
        if combat_tunnel > 0.005 {
            has_medical = true;
            extracted.medical[0][2] = extracted.medical[0][2].max(combat_tunnel);
        }
    }
    if let Some([vitals, drugs]) = main
        .get_resource::<crate::infantry::state::InfantryControlState>()
        .and_then(|i| i.qa.medical_fx)
    {
        has_medical = true;
        extracted.medical = medical_params(vitals, drugs);
        extracted.config.medical_desat = 0.;
    }
    if has_medical {
        let dt = main.get_resource::<Time>().map_or(0., Time::delta_secs);
        ramps.apply(&mut extracted.medical, dt);
    } else {
        *ramps = DrugRamps::default();
    }
    if extracted.strategic_map_active
        || main
            .get_resource::<UavControlState>()
            .is_some_and(|u| u.is_live_feed())
    {
        extracted.medical = [[0.; 4]; 2];
        extracted.config.medical_desat = 0.;
        extracted.config.concussion_strength = 0.;
    }
    if let Some(atm) = main.get_resource::<Sector0AtmosphereState>() {
        extracted.atm = atm.clone();
    }
    extracted.glare = main
        .get_resource::<FlashlightGlareState>()
        .copied()
        .unwrap_or_default();
    let dt = main.get_resource::<Time>().map_or(0.0, Time::delta_secs);
    let uav_live = main
        .get_resource::<UavControlState>()
        .is_some_and(UavControlState::is_live_feed);
    let vehicle_ctrl = main.get_resource::<crate::vehicle::control::VehicleControlState>();
    let seated = vehicle_ctrl.is_some_and(crate::vehicle::control::VehicleControlState::is_seated);
    extracted.tank_fire_fx = vehicle_ctrl
        .filter(|c| c.is_seated() && c.first_person_optics)
        .map_or([0.0; 4], |c| c.sight_dynamics.post_fire_fx(c.sensor_mode));
    let first_person = main
        .get_resource::<mcrs_minecraft_entity_visual::CameraMode>()
        .is_none_or(|m| *m == mcrs_minecraft_entity_visual::CameraMode::FirstPerson);
    extracted.shot_optics = main
        .get_resource::<crate::infantry::state::InfantryControlState>()
        .filter(|s| first_person && !uav_live && !seated && !extracted.strategic_map_active
            && !s.last_weapon_id.is_empty() && extracted.config.optics == OpticsMode::None)
        .map_or([0.; 2], |s| shot_optics(
            s.fire_anim_s, s.muzzle_flash_dur_s < 0.08, s.ads_progress_01, s.bipod.resting(),
        ));
    let outdoor_visor_ok = extracted.config.sun_rays_and_weather
        && extracted.config.preset != Sector0ShaderPreset::Off
        && extracted.config.optics == OpticsMode::None
        && first_person
        && !extracted.strategic_map_active
        && !uav_live
        && !seated;
    let snow_face_exposed = outdoor_visor_ok && super::vfx_pass::rain::camera_in_snow(&main);
    let rain_face_exposed = outdoor_visor_ok && super::vfx_pass::rain::camera_in_rain(&main);
    extracted.blizzard_face = blizzard_ramp.step(
        dt,
        snow_face_exposed,
        extracted.atm.blizzard_haze,
        extracted.atm.thunder_level,
        extracted.config.preset == Sector0ShaderPreset::Low,
    );
    extracted.rain_face = rain_ramp.step(
        dt,
        rain_face_exposed,
        extracted.atm.liquid_precipitation(),
        extracted.atm.thunder_level,
        extracted.config.preset == Sector0ShaderPreset::Low,
    );
    if let Some(origin) = main.get_resource::<CameraOrigin>() {
        extracted.cam_world_y = (origin.section.y * 16) as f32 + origin.offset.y;
    }
    if let Some(time) = main.get_resource::<Time>() {
        extracted.time_sec = time.elapsed_secs();
    }
}

fn create_bloom_mip_bgs(
    device: &wgpu::Device,
    bgl: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    u_buf: &wgpu::Buffer,
    mips: &[BloomMip],
) -> (Vec<wgpu::BindGroup>, Vec<wgpu::BindGroup>) {
    let mk = |src: &wgpu::TextureView, slot: usize| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sector0_bloom_cached_bg"),
            layout: bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(src),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: u_buf,
                        offset: (slot * 256) as u64,
                        size: wgpu::BufferSize::new(std::mem::size_of::<BloomUniforms>() as u64),
                    }),
                },
            ],
        })
    };
    let mut down = Vec::with_capacity(mips.len().saturating_sub(1));
    let mut up = Vec::with_capacity(mips.len().saturating_sub(1));
    for i in 0..mips.len().saturating_sub(1) {
        down.push(mk(&mips[i].view, 1 + i));
        up.push(mk(&mips[i + 1].view, BLOOM_MIPS + i));
    }
    (down, up)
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

fn create_post_chain_gpu(device: &wgpu::Device, queue: &wgpu::Queue, base: UVec2) -> PostChainGpu {
    use wgpu::util::DeviceExt;
    let mask = image::load_from_memory(include_bytes!(
        "../../../../client/src/main/resources/assets/sector0/textures/effect/capillaries_mask.png"
    ))
    .map(|texture| texture.to_rgba8())
    .unwrap_or_else(|error| {
        warn!("Could not decode the capillary mask: {error}");
        image::RgbaImage::new(1, 1)
    });
    let capillaries = device
        .create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("sector0_capillaries"),
                size: wgpu::Extent3d {
                    width: mask.width(),
                    height: mask.height(),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            mask.as_raw(),
        )
        .create_view(&Default::default());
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
        source: wgpu::ShaderSource::Wgsl(
            concat!(
                include_str!("../shaders/post_final.wgsl"),
                "\n",
                include_str!("../shaders/camera_feed.wgsl")
            )
            .into(),
        ),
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
            wgpu::BindGroupLayoutEntry {
                binding: 7,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 8,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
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

    let bloom_mips = create_bloom_mips(device, base);
    let (bloom_down_bgs, bloom_up_bgs) =
        create_bloom_mip_bgs(device, &bloom_bgl, &sampler, &bloom_u_buf, &bloom_mips);
    PostChainGpu {
        shafts: shafts::Shafts::new(device, base),
        capillaries,
        bloom_extract_pipe: mk_bloom("fs_extract", false),
        bloom_down_pipe: mk_bloom("fs_down", false),
        bloom_up_pipe: mk_bloom("fs_up", true),
        bloom_bgl,
        bloom_u_buf,
        bloom_mips,
        bloom_down_bgs,
        bloom_up_bgs,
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
pub(super) fn run_post_chain(
    mut commands: Commands,
    view: ViewQuery<&ViewTarget>,
    extracted: Res<ExtractedPostFrame>,
    viewmodel: Option<Res<super::viewmodel_pass::ExtractedViewmodelRes>>,
    frame: Option<Res<DeferredFrame>>,
    frame_view: Option<Res<FrameView>>,
    sky: Option<Res<ExtractedSky>>,
    depth_copy: Option<Res<Sector0DepthCopy>>,
    hdr_target: Option<Res<Sector0HdrTarget>>,
    heat_target: Option<Res<EntityHeatTarget>>,
    atlas: Option<Res<ShadowAtlasGpu>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    gpu_opt: Option<ResMut<PostChainGpu>>,
    mut details: super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    let wgpu_dev = device.wgpu_device();
    let Some(depth_copy) = depth_copy else {
        return;
    };
    if gpu_opt.is_none() {
        commands.insert_resource(create_post_chain_gpu(wgpu_dev, &queue, depth_copy.size));
        return;
    }
    if !extracted.should_run_post_chain() {
        return;
    }
    let plan = extracted.config.resolve();
    let (Some(mut gpu), Some(frame), Some(frame_view), Some(heat_target)) =
        (gpu_opt, frame, frame_view, heat_target)
    else {
        return;
    };

    if gpu.bloom_base_size != depth_copy.size {
        gpu.shafts.view = shafts::Shafts::target(wgpu_dev, depth_copy.size);
        gpu.bloom_mips = create_bloom_mips(wgpu_dev, depth_copy.size);
        let (down_bgs, up_bgs) = create_bloom_mip_bgs(
            wgpu_dev,
            &gpu.bloom_bgl,
            &gpu.sampler,
            &gpu.bloom_u_buf,
            &gpu.bloom_mips,
        );
        gpu.bloom_down_bgs = down_bgs;
        gpu.bloom_up_bgs = up_bgs;
        gpu.bloom_base_size = depth_copy.size;
    }

    let target = view.into_inner();
    let target_format = target.main_texture_format();
    ensure_final_pipeline(wgpu_dev, &mut gpu, target_format);

    let strategic_map =
        extracted.strategic_map_active && extracted.config.optics == OpticsMode::None;

    // 1. Run true HDR Dual-Kawase bloom passes if enabled and HDR scene target is active.
    // Medium uses single-pass 5-tap half-res Kawase extract+blur (1 pass) to meet the #81 budget;
    // High runs the full 4-level Dual-Kawase pyramid (7 passes).
    if plan.use_hdr_pipeline
        && plan.enable_bloom
        && !strategic_map
        && let Some(hdr) = hdr_target.as_deref()
        && gpu.bloom_mips.len() == BLOOM_MIPS
    {
        let full_pyramid = extracted.config.preset == Sector0ShaderPreset::High;
        let active_mips = if full_pyramid { BLOOM_MIPS } else { 1 };
        const SLOTS: usize = 2 * BLOOM_MIPS - 1;
        let mut uniform_blob = [0u8; SLOTS * 256];
        let mut write_slot = |slot: usize, src_size: UVec2, threshold: f32, radius: f32| {
            let bu = BloomUniforms {
                params: [
                    1.0 / (src_size.x.max(1) as f32),
                    1.0 / (src_size.y.max(1) as f32),
                    threshold,
                    radius,
                ],
            };
            let off = slot * 256;
            uniform_blob[off..off + std::mem::size_of::<BloomUniforms>()]
                .copy_from_slice(bytemuck::bytes_of(&bu));
        };
        write_slot(0, hdr.size, 1.35, if full_pyramid { 1.0 } else { 2.25 });
        for i in 0..(active_mips - 1) {
            write_slot(1 + i, gpu.bloom_mips[i].size, 0.0, 1.0);
            write_slot(BLOOM_MIPS + i, gpu.bloom_mips[i + 1].size, 0.0, 0.95);
        }
        let upload_bytes = if full_pyramid {
            uniform_blob.len()
        } else {
            std::mem::size_of::<BloomUniforms>()
        };
        queue.write_buffer(&gpu.bloom_u_buf, 0, &uniform_blob[..upload_bytes]);

        let extract_bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sector0_bloom_extract_bg"),
            layout: &gpu.bloom_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&hdr.view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&gpu.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &gpu.bloom_u_buf,
                        offset: 0,
                        size: wgpu::BufferSize::new(std::mem::size_of::<BloomUniforms>() as u64),
                    }),
                },
            ],
        });

        let mut run_bloom_step = |pipe: &wgpu::RenderPipeline,
                                  bg: &wgpu::BindGroup,
                                  dst_view: &wgpu::TextureView,
                                  slot: usize,
                                  clear: bool| {
            const LABELS: [&str; SLOTS] = [
                "bloom_extract",
                "bloom_down_1",
                "bloom_down_2",
                "bloom_down_3",
                "bloom_up_0",
                "bloom_up_1",
                "bloom_up_2",
            ];
            let gpu_time = LABELS
                .get(slot)
                .and_then(|label| details.begin(wgpu_dev, label));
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
                    timestamp_writes: gpu_time.as_ref().map(|sample| sample.writes()),
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, bg, &[]);
            pass.draw(0..3, 0..1);
            drop(pass);
            if let Some(sample) = gpu_time {
                sample.finish(ctx.command_encoder());
            }
        };

        // Extract -> mip[0]
        run_bloom_step(&gpu.bloom_extract_pipe, &extract_bg, &gpu.bloom_mips[0].view, 0, true);
        // Downsample mip[0] -> ... -> mip[active_mips - 1]
        for i in 0..(active_mips - 1) {
            run_bloom_step(
                &gpu.bloom_down_pipe,
                &gpu.bloom_down_bgs[i],
                &gpu.bloom_mips[i + 1].view,
                1 + i,
                true,
            );
        }
        // Upsample mip[active_mips - 1] -> ... -> mip[0]
        for i in (0..(active_mips - 1)).rev() {
            run_bloom_step(
                &gpu.bloom_up_pipe,
                &gpu.bloom_up_bgs[i],
                &gpu.bloom_mips[i].view,
                BLOOM_MIPS + i,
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

    let (sun_dir, day_factor) = if let Some(sky) = sky.as_deref() {
        let (sin, cos) = sky.uniform.angles[0].sin_cos();
        let d = if sky
            .effects
            .contains(mcrs_minecraft_render::sky::SkyEffects::CELESTIAL)
        {
            Vec3::new(-sin, cos, 0.)
        } else {
            Vec3::ZERO
        };
        let day = if !extracted.config.optics.is_active() {
            super::atmosphere::field_daylight(sky.uniform.angles[0], sky.uniform.sky_light[3])
        } else {
            super::atmosphere::daylight(sky.uniform.angles[0])
        };
        (d, day)
    } else {
        (Vec3::ZERO, 1.0)
    };

    let unproj = |ndc_x: f32, ndc_y: f32| -> Vec3 {
        let p = rel_from_clip * Vec4::new(ndc_x, ndc_y, 0.5, 1.0);
        p.truncate() / p.w.abs().max(1e-5) * p.w.signum()
    };
    let center_pt = unproj(0.0, 0.0);
    let cam_fwd = (center_pt - cam_off).normalize_or(Vec3::NEG_Z);
    let cam_right = (unproj(0.5, 0.0) - center_pt).normalize_or(Vec3::X);

    let (sun_screen_dir, sun_shape) = compute_sun_screen_uniforms(
        clip_from_rel,
        cam_fwd,
        sun_dir,
        strategic_map,
        plan.enable_godrays,
        plan.use_hdr_pipeline,
        atlas.is_some(),
        extracted.config.preset == Sector0ShaderPreset::High,
        extracted.atm.rain_level,
        extracted.atm.wetness,
    );

    let uav_feed_active = extracted.feed[0] >= 0.5;
    let mut shock_rings = [[0.0_f32; 4]; 4];
    if !strategic_map && !uav_feed_active {
        for (slot, ring) in shock_rings
            .iter_mut()
            .zip(extracted.atm.shock_rings.iter())
        {
            let rel = Vec3::new(
                (ring.origin_world[0] - f64::from(frame_view.camera_section.x) * 16.0) as f32,
                (ring.origin_world[1] - f64::from(frame_view.camera_section.y) * 16.0) as f32,
                (ring.origin_world[2] - f64::from(frame_view.camera_section.z) * 16.0) as f32,
            );
            if let Some(packed_sphere) = pack_shock_sphere(
                rel,
                cam_off,
                ring.age_sec,
                ring.max_age_sec,
                ring.max_radius_m,
            ) {
                *slot = packed_sphere;
            }
        }
    }

    let optics_code = match extracted.config.optics {
        OpticsMode::None => 0u32,
        OpticsMode::FlirWhiteHot => 1u32,
        OpticsMode::FlirBlackHot => 2u32,
        OpticsMode::Nvg => 3u32,
    };

    let (wind_screen_x, headwind_01) = project_blizzard_wind(cam_fwd, cam_right);
    let blizzard_uniform = if optics_code == 0 && !strategic_map && extracted.feed[0] < 0.5 {
        let [gust, frost] = extracted.blizzard_face;
        let face_mult = 0.68 + 0.54 * headwind_01;
        let frost_mult = 0.84 + 0.28 * headwind_01;
        [
            (gust * face_mult).clamp(0.0, 1.25),
            (frost * frost_mult).clamp(0.0, 1.12),
            wind_screen_x,
            headwind_01,
        ]
    } else {
        [0.0; 4]
    };

    let pitch_up_01 = ((cam_fwd.y + 0.15) / 1.15).clamp(0.0, 1.0);
    let weather_fx_uniform = if optics_code == 0 && !strategic_map && extracted.feed[0] < 0.5 {
        let rain_mult = 0.72 + 0.42 * pitch_up_01 + 0.24 * headwind_01 * extracted.atm.thunder_level;
        [
            (extracted.rain_face * rain_mult).clamp(0.0, 1.25),
            pitch_up_01,
            extracted.atm.lightning_flash.clamp(0.0, 1.0),
            extracted.atm.lightning_close.clamp(0.0, 1.0),
        ]
    } else {
        [0.0; 4]
    };

    let overcast = extracted
        .atm
        .rain_level
        .max(extracted.atm.cloud_cover * 0.85)
        .clamp(0.0, 1.0);
    let cas_sharpness = if plan.enable_cas && !strategic_map && extracted.feed[0] < 0.5 {
        if extracted.sharpness_01.is_finite() {
            extracted.sharpness_01.clamp(0.0, 1.0)
        } else {
            0.5
        }
    } else {
        0.0
    };
    let (grade_params, grade_tint) =
        scene_grade_uniforms(day_factor, overcast, extracted.brightness, cas_sharpness);

    let finite_clamp = |v: f32, lo: f32, hi: f32| if v.is_finite() { v.clamp(lo, hi) } else { lo };
    let combat_visor = if optics_code == 0 && !strategic_map && extracted.feed[0] < 0.5 {
        let dirt = finite_clamp(extracted.atm.visor_dirt_01, 0.0, 1.0);
        let surface_kind = finite_clamp(extracted.atm.visor_dirt_surface_kind, 0.0, 3.0);
        let heat_shimmer = if matches!(
            extracted.config.preset,
            Sector0ShaderPreset::Medium | Sector0ShaderPreset::High
        ) {
            finite_clamp(extracted.atm.heat_shimmer_01, 0.0, 1.0)
        } else {
            0.0
        };
        let seed = if extracted.atm.visor_dirt_seed.is_finite() {
            extracted.atm.visor_dirt_seed.rem_euclid(1024.0)
        } else {
            0.0
        };
        [dirt, surface_kind, heat_shimmer, seed]
    } else {
        [0.0; 4]
    };

    let (glare_params, glare_fx) = if extracted.glare_active()
        && !strategic_map
        && extracted.feed[0] < 0.5
        && !extracted.config.optics.is_flir()
    {
        let shock = finite_clamp(extracted.glare.shock_blind_01, 0.0, 1.8);
        let adapted = finite_clamp(extracted.glare.adapted_glare_01, 0.0, 1.8);
        let afterimage = finite_clamp(extracted.glare.afterimage_01, 0.0, 1.2);
        let beam_radius = finite_clamp(extracted.glare.beam_radius_uv, 0.04, 0.85);
        let tint_mode = finite_clamp(extracted.glare.tint_mode, 0.0, 2.0);
        let (glare_uv, on_screen_01) =
            extracted
                .glare
                .dominant_world_pos
                .map_or(([0.5, 0.5], 0.0), |world_pos| {
                    project_glare_source(
                        world_pos,
                        [
                            frame_view.camera_section.x,
                            frame_view.camera_section.y,
                            frame_view.camera_section.z,
                        ],
                        clip_from_rel,
                    )
                });
        (
            [glare_uv[0], glare_uv[1], shock, adapted],
            [afterimage, beam_radius, tint_mode, on_screen_01],
        )
    } else {
        ([0.5, 0.5, 0.0, 0.0], [0.0, 0.08, 0.0, 0.0])
    };

    let tank_fire_fx = if !strategic_map && extracted.feed[0] < 0.5 {
        [
            finite_clamp(extracted.tank_fire_fx[0], 0.0, 1.0),
            finite_clamp(extracted.tank_fire_fx[1], 0.0, 1.0),
            finite_clamp(extracted.tank_fire_fx[2], 0.0, 2.0),
            finite_clamp(extracted.tank_fire_fx[3], 0.0, 1.0),
        ]
    } else {
        [0.0; 4]
    };
    let vp_aspect = depth_copy.size.x.max(1) as f32 / depth_copy.size.y.max(1) as f32;
    let (heat_plumes_a, heat_plumes_b) = if !strategic_map
        && extracted.feed[0] < 0.5
        && extracted.config.preset != Sector0ShaderPreset::Off
    {
        pack_heat_plumes(
            &extracted.atm.heat_plumes,
            [
                frame_view.camera_section.x,
                frame_view.camera_section.y,
                frame_view.camera_section.z,
            ],
            clip_from_rel,
            vp_aspect,
        )
    } else {
        ([[0.0; 4]; MAX_HEAT_PLUMES], [[0.0; 4]; MAX_HEAT_PLUMES])
    };

    let use_hdr_src = plan.use_hdr_pipeline && hdr_target.is_some();
    let u = PostFinalUniforms {
        medical: extracted.medical,
        scope: viewmodel.as_deref().map_or([0.; 4], |v| v.scope_params()),
        scope_center: viewmodel
            .as_deref()
            .map_or([0.5, 0.5, 0., 0.], |v| v.scope_center_params()),
        blizzard: blizzard_uniform,
        weather_fx: weather_fx_uniform,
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
        sun_screen_dir,
        sun_shape,
        feed_horizon: {
            let [near, far, ..] = super::hdr_lighting::feed_horizon(extracted.view_distance_chunks);
            let [impact, exposure] = extracted.shot_optics;
            [near, far, impact, exposure]
        },
        weather_combat: [
            extracted.atm.rain_level,
            extracted.atm.combat_haze,
            if strategic_map || uav_feed_active {
                0.0
            } else {
                extracted.atm.blast_dust_veil
            },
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
                if uav_feed_active {
                    0.0
                } else {
                    extracted.config.concussion_strength
                },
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
        feed: extracted.feed,
        grade_params,
        grade_tint,
        combat_visor,
        glare_params,
        glare_fx,
        tank_fire_fx,
        heat_plumes_a,
        heat_plumes_b,
    };
    queue.write_buffer(&gpu.final_u_buf, 0, bytemuck::bytes_of(&u));

    if sun_screen_dir[2] > 0.0001
        && let (Some(hdr), Some(shadows)) = (hdr_target.as_deref(), atlas.as_deref())
    {
        gpu.shafts.draw(
            wgpu_dev,
            ctx.command_encoder(),
            &gpu.final_u_buf,
            [&depth_copy.view, &hdr.view],
            shadows,
            &mut details,
        );
    }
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
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(&gpu.capillaries),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(&gpu.shafts.view),
                },
            ],
        });
        let gpu_time = details.begin(wgpu_dev, "post_colour");
        let mut pass = ctx
            .command_encoder()
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("sector0_post_final_pass"),
                color_attachments: &[Some(target.get_color_attachment())],
                depth_stencil_attachment: None,
                timestamp_writes: gpu_time.as_ref().map(|sample| sample.writes()),
                occlusion_query_set: None,
                multiview_mask: None,
            });
        pass.set_pipeline(final_pipe);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        if let Some(sample) = gpu_time {
            sample.finish(ctx.command_encoder());
        }
    } else {
        // OFF preset with active status/NVG/glare overlay: ping-pong ViewTarget directly.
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
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(&gpu.capillaries),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(&gpu.shafts.view),
                },
            ],
        });
        let gpu_time = details.begin(wgpu_dev, "post_overlay");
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
                timestamp_writes: gpu_time.as_ref().map(|sample| sample.writes()),
                occlusion_query_set: None,
                multiview_mask: None,
            });
        pass.set_pipeline(final_pipe);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        if let Some(sample) = gpu_time {
            sample.finish(ctx.command_encoder());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shot_optics_keep_the_center_clear_and_die_after_one_impulse() {
        let shot = |age| shot_optics(age, false, 0., false);
        assert_eq!(shot(f32::NAN), [0.; 2]);
        assert_eq!(shot(0.2), [0.; 2]);
        assert_eq!(shot(-1.), [0.; 2]);
        assert!(shot(0.)[0] < shot(0.02)[0]);
        assert!(shot(0.02)[0] > shot(0.09)[0]);
        assert!(shot(0.)[1] > 0. && shot(0.085)[1] < 0.);
        let supported = shot_optics(0.02, true, 1., true);
        assert!(supported[0] < 0.45 * shot(0.02)[0]);
        assert!(supported[1] < 0.4 * shot(0.02)[1]);
        assert_eq!(ExtractedPostFrame::default().shot_optics, [0.; 2]);
    }

    #[test]
    fn clean_feeds_keep_their_own_camera_profile_and_detach_cleanly() {
        let world = Sector0ClientWorldState::default();
        let mut uav = UavControlState::default();
        for (spec, mode) in [("fpv_quad_10", 1.0), ("rq20_puma", 2.0), ("mavic_3t", 2.0)] {
            let (rec, tel) = crate::tactical::uav::sample_qa_uav_preview(spec, false, 0.0);
            uav.qa.active_uav = Some(rec);
            uav.qa.telemetry = Some(tel);
            uav.live_feed_uav_id = Some(901);
            assert_eq!(feed_params(&world, &uav), [mode, 0.0, 0.0, 0.0]);
            uav.detach_feed();
            assert_eq!(feed_params(&world, &uav), [0.0; 4]);
        }
    }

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

    #[test]
    fn blizzard_face_ramps_outdoors_thaws_indoors_and_tracks_headwind() {
        let mut ramp = BlizzardFaceRamp::default();
        let mut cur = [0.0; 2];
        for _ in 0..40 {
            cur = ramp.step(0.1, true, 1.0, 1.0, false);
        }
        assert!(cur[0] > 0.90 && cur[1] > 0.78, "outdoors={cur:?}");
        let peak = cur;
        for _ in 0..5 {
            cur = ramp.step(0.1, false, 1.0, 1.0, false);
        }
        assert!(cur[0] < peak[0] * 0.45, "gust must fade quickly indoors: {cur:?}");
        assert!(cur[1] < peak[1], "frost must begin thawing indoors: {cur:?}");
        for _ in 0..60 {
            cur = ramp.step(0.1, false, 1.0, 1.0, false);
        }
        assert!(cur[0] < 0.01 && cur[1] < 0.03, "must fully clear indoors: {cur:?}");

        // Facing directly into SE-flowing wind (+0.8 X, +0.6 Z) means looking NW (-0.8 X, -0.6 Z).
        let (lat_into, hw_into) = project_blizzard_wind(Vec3::new(-0.8, 0.0, -0.6), Vec3::new(0.6, 0.0, -0.8));
        let (_, hw_away) = project_blizzard_wind(Vec3::new(0.8, 0.0, 0.6), Vec3::new(-0.6, 0.0, 0.8));
        let (lat_cross, hw_cross) = project_blizzard_wind(Vec3::new(-0.6, 0.0, 0.8), Vec3::new(0.8, 0.0, 0.6));
        assert!(hw_into > 0.99 && hw_away < 0.01);
        assert!(lat_into.abs() < 0.02);
        assert!(lat_cross > 0.99 && (hw_cross - 0.5).abs() < 0.02);
    }

    #[test]
    fn rain_face_builds_outdoors_and_drains_under_shelter() {
        let mut ramp = RainFaceRamp::default();
        let mut cur = 0.0;
        for _ in 0..35 {
            cur = ramp.step(0.1, true, 1.0, 1.0, false);
        }
        assert!(cur > 0.92, "outdoors rain_face={cur}");
        for _ in 0..10 {
            cur = ramp.step(0.1, false, 1.0, 1.0, false);
        }
        assert!(cur < 0.65 && cur > 0.35, "draining smoothly={cur}");
        for _ in 0..80 {
            cur = ramp.step(0.1, false, 1.0, 1.0, false);
        }
        assert!(cur < 0.02, "must dry indoors={cur}");
    }

    #[test]
    fn brightness_mapping_handles_neutral_extremes_and_non_finite() {
        let (exp_mid, gam_mid) = brightness_grade_multipliers(0.5);
        assert!((exp_mid - 1.0).abs() < 1e-6 && (gam_mid - 1.0).abs() < 1e-6);

        let (exp_lo, gam_lo) = brightness_grade_multipliers(0.0);
        assert!(exp_lo < 1.0 && gam_lo > 1.0, "dim={exp_lo}, {gam_lo}");

        let (exp_hi, gam_hi) = brightness_grade_multipliers(1.0);
        assert!(exp_hi > 1.0 && gam_hi < 1.0, "bright={exp_hi}, {gam_hi}");

        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let (e, g) = brightness_grade_multipliers(invalid);
            assert!((e - 1.0).abs() < 1e-6 && (g - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn shock_ring_radius_and_strength_shrink_monotonically_with_distance() {
        let proj = Mat4::perspective_infinite_reverse_rh(70.0_f32.to_radians(), 16.0 / 9.0, 0.05);
        let sample = |dist: f32| {
            project_shock_ring(Vec3::new(0.0, 0.0, -dist), Vec3::ZERO, proj, 0.25, 0.65, 16.0)
                .unwrap()
        };
        let r15 = sample(15.0);
        let r30 = sample(30.0);
        let r60 = sample(60.0);
        let r120 = sample(120.0);
        assert!(r15[2] > r30[2] && r30[2] > r60[2] && r60[2] > r120[2]);
        assert!(r15[3] > r30[3] && r30[3] > r60[3] && r60[3] > r120[3]);
        assert!(
            project_shock_ring(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO, proj, 0.25, 0.65, 16.0)
                .is_none()
        );
        // 3D world-space sphere packing encodes origin_rel + radius_m + strength losslessly inside 1 vec4.
        let s15 = pack_shock_sphere(Vec3::new(3.0, 1.5, -15.0), Vec3::ZERO, 0.25, 0.65, 16.0).unwrap();
        let s40 = pack_shock_sphere(Vec3::new(3.0, 1.5, -40.0), Vec3::ZERO, 0.25, 0.65, 16.0).unwrap();
        let rad15 = s15[3].floor() * 0.0625;
        let str15 = s15[3].fract();
        let str40 = s40[3].fract();
        assert!((s15[0] - 3.0).abs() < 1e-5 && (s15[2] + 15.0).abs() < 1e-5);
        assert!(rad15 > 4.0 && rad15 < 16.0, "decoded 3D shock radius={rad15}");
        assert!(str15 > str40 && str40 > 0.0, "3D shock strength must attenuate with distance");
        assert!(
            pack_shock_sphere(Vec3::new(0.0, 0.0, -200.0), Vec3::ZERO, 0.25, 0.65, 16.0).is_none(),
            "distant blast outside local 2.2x cull radius must not pack a shock sphere"
        );
    }

    #[test]
    fn scene_grade_anchors_keep_night_dark_and_preserve_day_presets() {
        let (night_p, night_t) = scene_grade_uniforms(0.0, 0.0, 0.5, 0.5);
        assert!((night_p[0] - 1.12).abs() < 1e-5);
        assert!((night_t[3] - 0.0005).abs() < 1e-6);

        let (noon_p, noon_t) = scene_grade_uniforms(1.0, 0.0, 0.5, 0.5);
        assert!((noon_p[0] - 1.06).abs() < 1e-5);
        assert!((noon_t[3] - 0.002).abs() < 1e-6);

        let (dusk_p, _) = scene_grade_uniforms(0.5, 0.0, 0.5, 0.5);
        assert!((dusk_p[0] - 1.14).abs() < 1e-5);

        let (overcast_p, _) = scene_grade_uniforms(1.0, 1.0, 0.5, 0.5);
        assert!((overcast_p[0] - 1.02).abs() < 1e-5);

        let (nan_p, nan_t) = scene_grade_uniforms(f32::NAN, f32::INFINITY, f32::NAN, f32::NAN);
        assert!(nan_p.iter().chain(nan_t.iter()).all(|v| v.is_finite()));
    }

    #[test]
    fn hud_options_sharpness_defaults_to_50_and_loads_legacy_json() {
        use crate::menu::HudOptions;
        assert_eq!(HudOptions::default().sharpness, 50);
        let legacy: HudOptions =
            serde_json::from_str(r#"{"heading":false,"hotbar":"always"}"#).unwrap();
        assert_eq!(legacy.sharpness, 50);
        assert!(!legacy.heading);
        let custom: HudOptions = serde_json::from_str(r#"{"sharpness":80}"#).unwrap();
        assert_eq!(custom.sharpness, 80);
    }

    #[test]
    fn glare_active_forces_off_preset_post_chain_and_stays_inactive_when_clear() {
        let mut frame = ExtractedPostFrame {
            world_shown: true,
            config: Sector0RenderConfig {
                preset: Sector0ShaderPreset::Off,
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(!frame.glare_active());
        assert!(!frame.should_run_post_chain());

        frame.glare.shock_blind_01 = 0.72;
        assert!(frame.glare_active());
        assert!(frame.should_run_post_chain());

        frame.glare.shock_blind_01 = 0.0;
        frame.glare.adapted_glare_01 = 0.35;
        assert!(frame.glare_active());
        assert!(frame.should_run_post_chain());

        frame.glare.adapted_glare_01 = 0.0;
        frame.glare.afterimage_01 = 0.20;
        assert!(frame.glare_active());
        assert!(frame.should_run_post_chain());

        frame.world_shown = false;
        assert!(!frame.should_run_post_chain());

        frame.world_shown = true;
        frame.glare = FlashlightGlareState {
            shock_blind_01: f32::NAN,
            ..Default::default()
        };
        assert!(!frame.glare_active());
        assert!(!frame.should_run_post_chain());
    }

    #[test]
    fn project_glare_source_gates_behind_camera_and_fades_near_edges() {
        let proj = Mat4::perspective_infinite_reverse_rh(70.0_f32.to_radians(), 16.0 / 9.0, 0.05);
        let section = [100, 4, -50];
        let sec_origin = [
            f64::from(section[0]) * 16.0,
            f64::from(section[1]) * 16.0,
            f64::from(section[2]) * 16.0,
        ];

        // Centered in front of camera (rel = (0, 0, -10)) -> UV (0.5, 0.5), on_screen_01 == 1.0.
        let (center_uv, center_on) = project_glare_source(
            [sec_origin[0], sec_origin[1], sec_origin[2] - 10.0],
            section,
            proj,
        );
        assert!((center_uv[0] - 0.5).abs() < 1e-4 && (center_uv[1] - 0.5).abs() < 1e-4);
        assert!((center_on - 1.0).abs() < 1e-5);

        // Behind camera (clip.w <= 0.05) -> on_screen_01 == 0.0.
        let (_, behind_on) = project_glare_source(
            [sec_origin[0], sec_origin[1], sec_origin[2] + 10.0],
            section,
            proj,
        );
        assert_eq!(behind_on, 0.0);

        let (_, too_close_on) = project_glare_source(
            [sec_origin[0], sec_origin[1], sec_origin[2] - 0.02],
            section,
            proj,
        );
        assert_eq!(too_close_on, 0.0);

        // Edge smooth fade for |ndc| in 0.90..1.25 and zero past 1.25.
        let fx = proj.x_axis.x;
        let edge_x = 1.05 * 10.0 / fx;
        let (_, edge_on) = project_glare_source(
            [
                sec_origin[0] + f64::from(edge_x),
                sec_origin[1],
                sec_origin[2] - 10.0,
            ],
            section,
            proj,
        );
        assert!(edge_on > 0.05 && edge_on < 0.95, "edge_on={edge_on}");

        let far_x = 1.40 * 10.0 / fx;
        let (_, far_on) = project_glare_source(
            [
                sec_origin[0] + f64::from(far_x),
                sec_origin[1],
                sec_origin[2] - 10.0,
            ],
            section,
            proj,
        );
        assert_eq!(far_on, 0.0);

        // Non-finite input stays finite and off-screen.
        let (nan_uv, nan_on) = project_glare_source([f64::NAN, 0.0, 0.0], section, proj);
        assert!(nan_uv[0].is_finite() && nan_uv[1].is_finite());
        assert_eq!(nan_on, 0.0);
    }

    #[test]
    fn post_final_uniforms_preserves_shafts_prefix_and_appends_glare_at_416() {
        assert_eq!(POST_FINAL_UNIFORMS_SIZE, 720);
        assert_eq!(std::mem::offset_of!(PostFinalUniforms, feed_horizon), 128);
        assert_eq!(std::mem::offset_of!(PostFinalUniforms, glare_params), 416);
        assert_eq!(std::mem::offset_of!(PostFinalUniforms, glare_fx), 432);
        assert_eq!(std::mem::offset_of!(PostFinalUniforms, tank_fire_fx), 448);
        assert_eq!(std::mem::offset_of!(PostFinalUniforms, heat_plumes_a), 464);
        assert_eq!(std::mem::offset_of!(PostFinalUniforms, heat_plumes_b), 592);
    }

    #[test]
    fn project_heat_plume_projects_uv_reverse_z_and_packs_top_8_by_strength_over_dist() {
        let aspect = 16.0_f32 / 9.0;
        let near = 0.05_f32;
        let proj = Mat4::perspective_infinite_reverse_rh(70.0_f32.to_radians(), aspect, near);
        let section = [10, 4, -5];
        let sec_o = [
            f64::from(section[0]) * 16.0,
            f64::from(section[1]) * 16.0,
            f64::from(section[2]) * 16.0,
        ];

        let mk_plume = |dx: f64, dy: f64, dz: f64, strength: f32| WorldHeatPlume {
            pos_world: [sec_o[0] + dx, sec_o[1] + dy, sec_o[2] + dz],
            radius_m: 1.5,
            height_m: 3.0,
            strength,
            rise_speed: 6.5,
            age_s: 0.0,
            lifetime_s: 2.0,
        };

        // Centered plume 10 m ahead -> UV (0.5, 0.5), reverse-Z depth == near / 10.0, active == 1.0.
        let (a, b, score_near) =
            project_heat_plume(&mk_plume(0.0, 0.0, -10.0, 1.0), section, proj, aspect)
                .expect("visible near plume");
        assert!((a[0] - 0.5).abs() < 1e-4 && (a[1] - 0.5).abs() < 1e-4);
        assert!(a[2] > 0.01 && a[3] > a[2], "radius_uv={} height_uv={}", a[2], a[3]);
        assert!(b[0] > 0.5 && (b[1] - near / 10.0).abs() < 1e-5);
        assert!((b[2] - 6.5).abs() < 1e-5 && (b[3] - 1.0).abs() < 1e-5);

        // Farther plume has smaller reverse-Z depth (closer > farther in reverse-Z) and lower priority score.
        let (_, b_far, score_far) =
            project_heat_plume(&mk_plume(0.0, 0.0, -25.0, 1.0), section, proj, aspect)
                .expect("visible far plume");
        assert!(b[1] > b_far[1], "closer plume must have larger reverse-Z depth");
        assert!(score_near > score_far);

        // Behind camera or expired plumes are culled cleanly.
        assert!(project_heat_plume(&mk_plume(0.0, 0.0, 8.0, 1.0), section, proj, aspect).is_none());
        let mut expired = mk_plume(0.0, 0.0, -10.0, 1.0);
        expired.age_s = 2.5;
        assert!(project_heat_plume(&expired, section, proj, aspect).is_none());

        // Packing 12 visible plumes keeps the top 8 sorted strongest/nearest first.
        let plumes: Vec<WorldHeatPlume> = (0..12)
            .map(|i| mk_plume(0.0, 0.0, -(6.0 + f64::from(i) * 4.0), 1.0))
            .collect();
        let (pa, pb) = pack_heat_plumes(&plumes, section, proj, aspect);
        assert!(pb.iter().all(|slot| slot[3] > 0.5));
        for i in 0..7 {
            assert!(
                pb[i][1] >= pb[i + 1][1],
                "top 8 plumes must be sorted by descending strength/dist (nearest first): slot {i}"
            );
            assert!(pa[i].iter().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn sun_screen_dir_populates_during_daytime_even_when_godrays_disabled() {
        let proj = Mat4::perspective_infinite_reverse_rh(70.0_f32.to_radians(), 16.0 / 9.0, 0.05);
        let cam_fwd = Vec3::NEG_Z;
        let day_sun = Vec3::new(0.15, 0.35, -0.924_662_1).normalize();

        // Daytime with enable_godrays == false: UV, elevation, and forward dot are populated, energy stays 0.
        let (dir_no_rays, shape_no_rays) = compute_sun_screen_uniforms(
            proj, cam_fwd, day_sun, false, false, true, true, true, 0.0, 0.0,
        );
        assert!(
            dir_no_rays[0] > 0.5 && dir_no_rays[0] < 0.9 && dir_no_rays[1] > 0.0 && dir_no_rays[1] < 0.5,
            "expected upper-right screen UV for daytime sun, got {dir_no_rays:?}"
        );
        assert_eq!(dir_no_rays[2], 0.0, "godray energy must stay 0 when godrays are disabled");
        assert!((dir_no_rays[3] - day_sun.y).abs() < 1e-5);
        assert!((shape_no_rays[3] - cam_fwd.dot(day_sun)).abs() < 1e-5);
        assert!(shape_no_rays[3] > 0.55);

        // Daytime with enable_godrays == true: identical UV/elevation/fwd dot plus positive godray energy.
        let (dir_rays, shape_rays) = compute_sun_screen_uniforms(
            proj, cam_fwd, day_sun, false, true, true, true, true, 0.0, 0.0,
        );
        assert!((dir_rays[0] - dir_no_rays[0]).abs() < 1e-6);
        assert!((dir_rays[1] - dir_no_rays[1]).abs() < 1e-6);
        assert!(dir_rays[2] > 0.05, "godray energy should be active when enabled: {dir_rays:?}");
        assert!(shape_rays[0] > 0.0 && shape_rays[2] > 0.5);
        assert!((shape_rays[3] - shape_no_rays[3]).abs() < 1e-6);

        // Daytime sun behind camera keeps elevation with zenith UV and zero godray energy / forward dot.
        let behind_sun = Vec3::new(0.0, 0.45, 0.893).normalize();
        let (dir_behind, shape_behind) = compute_sun_screen_uniforms(
            proj, cam_fwd, behind_sun, false, false, true, false, false, 0.0, 0.0,
        );
        assert_eq!(dir_behind[2], 0.0);
        assert!((dir_behind[3] - behind_sun.y).abs() < 1e-5);
        assert_eq!(shape_behind[3], 0.0);

        // Nighttime and strategic map keep uniforms strictly zeroed.
        let night_sun = Vec3::new(0.0, -0.35, -0.936).normalize();
        assert_eq!(
            compute_sun_screen_uniforms(proj, cam_fwd, night_sun, false, true, true, true, true, 0.0, 0.0),
            ([0.0; 4], [0.0; 4])
        );
        assert_eq!(
            compute_sun_screen_uniforms(proj, cam_fwd, day_sun, true, true, true, true, true, 0.0, 0.0),
            ([0.0; 4], [0.0; 4])
        );
    }

    #[test]
    fn post_final_wgsl_validates_with_naga() {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};

        let src = concat!(
            include_str!("../shaders/post_final.wgsl"),
            "\n",
            include_str!("../shaders/camera_feed.wgsl")
        );
        let module = wgpu::naga::front::wgsl::parse_str(src)
            .unwrap_or_else(|e| panic!("post_final.wgsl parse failed:\n{}", e.emit_to_string(src)));
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| {
                panic!(
                    "post_final.wgsl validation failed:\n{}",
                    e.emit_to_string(src)
                )
            });
    }
}
