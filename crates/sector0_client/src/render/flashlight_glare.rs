//! Tarkov-style flashlight blinding & dark-adapted pupil physics.

use bevy::camera::CameraUpdateSystems;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use glam::{DVec3, Quat, Vec3};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client::camera::PlayerCamera;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::joined_game::CurrentDimension;
use mcrs_minecraft_environment::{ClockTime, ClockTimeMarkers, WorldClocks};
use mcrs_minecraft_render::CameraOrigin;
use mcrs_minecraft_volume::{BlockVolume, LightVolume};
use mcrs_voxel::BlockPos;
use sector0_protocol::messages::FLAG_IR_SPOTLIGHT;

use crate::infantry::state::LOCAL_PLAYER_CASTER_ID;
use crate::protocol_bridge::Sector0ClientWorldState;
use crate::render::atmosphere::{BiomeClimateTable, Sector0AtmosphereState};
use crate::render::config::{OpticsMode, Sector0RenderConfig};
use crate::render::glass_pass::classify_glass_block_name;
use crate::render::light_cluster::{
    DynamicLightInput, Sector0DynamicLights, sync_remote_and_npc_flashlights,
    vehicle_headlights_for_spec,
};
use crate::render::shadow_pass::day_clock_angle;
use crate::render::smoke::ActiveSmokeCloud;
use crate::render::vfx_pass::Sector0VfxPool;
use crate::tactical::artillery::ArtilleryMapState;
use crate::tactical::uav::UavControlState;
use crate::vehicle::catalog::{VehicleSpecCatalog, find_seat};
use crate::vehicle::control::VehicleControlState;

const FLASHLIGHT_MAX_RANGE_M: f32 = 28.0;
const HEADLIGHT_MAX_RANGE_M: f32 = 42.0;
const MAX_TOTAL_IRRADIANCE: f32 = 1.25;
pub const SMOKE_GLARE_BLOCK_TAU: f32 = 0.85;

#[derive(Resource, Debug, Clone, Copy, PartialEq, Default)]
pub struct FlashlightGlareState {
    pub shock_blind_01: f32,
    pub adapted_glare_01: f32,
    pub afterimage_01: f32,
    pub pupil_dilation_01: f32,
    pub adaptation_01: f32,
    pub total_irradiance: f32,
    pub beam_radius_uv: f32,
    /// `0.0` = white/LED tactical flashlight, `1.0` = warm headlight, `2.0` = NVG P43 overexposure.
    pub tint_mode: f32,
    pub los_clear: bool,
    pub dominant_world_pos: Option<[f64; 3]>,
}

impl FlashlightGlareState {
    #[inline]
    #[must_use]
    pub fn glare_active(&self) -> bool {
        self.shock_blind_01 > 0.002
            || self.adapted_glare_01 > 0.002
            || self.afterimage_01 > 0.002
    }
}

pub struct Sector0FlashlightGlarePlugin;

impl Plugin for Sector0FlashlightGlarePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<FlashlightGlareState>().add_systems(
            PostUpdate,
            step_flashlight_glare
                .after(sync_remote_and_npc_flashlights)
                .after(CameraUpdateSystems),
        );
    }
}

#[derive(Default)]
struct GlareRuntimeTracker {
    peak_exposure_01: f32,
    smoothed_irradiance: f32,
    pupil_initialized: bool,
}

#[derive(SystemParam)]
struct GlareWorldParams<'w, 's> {
    world_state: Option<Res<'w, Sector0ClientWorldState>>,
    lights: Option<Res<'w, Sector0DynamicLights>>,
    render_cfg: Option<Res<'w, Sector0RenderConfig>>,
    atm: Option<Res<'w, Sector0AtmosphereState>>,
    clocks: Option<Res<'w, WorldClocks>>,
    markers: Option<Res<'w, ClockTimeMarkers>>,
    columns: Option<Res<'w, ColumnStore>>,
    blocks: Option<Res<'w, Blocks>>,
    origin: Option<Res<'w, CameraOrigin>>,
    camera_q: Query<'w, 's, &'static GlobalTransform, With<PlayerCamera>>,
    vehicle_ctrl: Option<Res<'w, VehicleControlState>>,
    vehicle_catalog: Option<Res<'w, VehicleSpecCatalog>>,
    uav: Option<Res<'w, UavControlState>>,
    arty: Option<Res<'w, ArtilleryMapState>>,
    climate: Option<Res<'w, BiomeClimateTable>>,
    dim: Query<'w, 's, &'static CurrentDimension>,
}

#[inline]
fn clamp01(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[inline]
fn sanitize_dt(dt: f32) -> f32 {
    if dt.is_finite() && dt > 0.0 {
        dt.min(0.1)
    } else {
        0.0
    }
}

#[inline]
fn approach_exp(current: f32, target: f32, dt: f32, tau: f32) -> f32 {
    let cur = if current.is_finite() { current } else { 0.0 };
    let tgt = if target.is_finite() { target } else { 0.0 };
    if dt <= 0.0 || !tau.is_finite() || tau <= 1e-5 {
        return tgt;
    }
    let alpha = 1.0 - (-dt / tau).exp();
    cur + (tgt - cur) * alpha
}

#[inline]
#[must_use]
pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if !x.is_finite() || !edge0.is_finite() || !edge1.is_finite() {
        return 0.0;
    }
    let denom = edge1 - edge0;
    if denom.abs() < 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn soft_cap_irradiance(raw: f32) -> f32 {
    if !raw.is_finite() || raw <= 0.0 {
        return 0.0;
    }
    if raw <= 0.95 {
        raw
    } else {
        0.95 + 0.30 * (1.0 - (-(raw - 0.95) / 0.30).exp())
    }
}

#[inline]
#[must_use]
pub fn optics_glare_multiplier(optics: OpticsMode) -> f32 {
    match optics {
        OpticsMode::None => 1.0,
        OpticsMode::Nvg => 1.8,
        OpticsMode::FlirWhiteHot | OpticsMode::FlirBlackHot => 0.0,
    }
}

#[inline]
#[must_use]
pub fn compute_ambient_luma(sky_01: f32, block_01: f32, daylight_factor: f32, overcast: f32) -> f32 {
    let sky = clamp01(sky_01);
    let blk = clamp01(block_01);
    let day = clamp01(daylight_factor);
    let ov = clamp01(overcast);
    (sky * day * (1.0 - 0.35 * ov))
        .max(blk * 0.92)
        .clamp(0.0, 1.0)
}

#[inline]
#[must_use]
pub fn target_pupil_dilation(ambient_luma: f32) -> f32 {
    let luma = clamp01(ambient_luma);
    (1.0 - 0.88 * luma.powf(0.65)).clamp(0.12, 1.0)
}

#[inline]
#[must_use]
pub fn step_pupil_dilation(current: f32, target: f32, dt: f32) -> f32 {
    let target = if target.is_finite() {
        target.clamp(0.12, 1.0)
    } else {
        1.0
    };
    if !current.is_finite() || current <= 0.0 {
        return target;
    }
    let dt = sanitize_dt(dt);
    if dt <= 0.0 {
        return current.clamp(0.12, 1.0);
    }
    let tau = if target < current { 0.35 } else { 2.40 };
    approach_exp(current, target, dt, tau).clamp(0.12, 1.0)
}

/// Smooths active spotlight irradiance into effective eye luminance so dark-adapted pupils
/// genuinely constrict (`1.0 -> ~0.35`) over `1.2–2.0 s` when staring at a flashlight and
/// slowly re-dilate once the beam moves away.
#[inline]
#[must_use]
pub fn step_irradiance_pupil_dilation(
    current_pupil_01: f32,
    smoothed_irradiance: &mut f32,
    ambient_luma: f32,
    total_irradiance: f32,
    dt: f32,
) -> f32 {
    let dt = sanitize_dt(dt);
    let irr = if total_irradiance.is_finite() && total_irradiance > 0.0 {
        total_irradiance.min(MAX_TOTAL_IRRADIANCE)
    } else {
        0.0
    };
    if !smoothed_irradiance.is_finite() || *smoothed_irradiance < 0.0 {
        *smoothed_irradiance = 0.0;
    }
    if dt > 0.0 {
        let smooth_tau = if irr > *smoothed_irradiance {
            0.60
        } else {
            1.40
        };
        *smoothed_irradiance = approach_exp(*smoothed_irradiance, irr, dt, smooth_tau)
            .clamp(0.0, MAX_TOTAL_IRRADIANCE);
    }
    let effective_luma = (clamp01(ambient_luma) + *smoothed_irradiance * 0.55).clamp(0.0, 1.0);
    let target_dilation = target_pupil_dilation(effective_luma);
    step_pupil_dilation(current_pupil_01, target_dilation, dt)
}

/// Evaluates perceptual glare irradiance contributed by one external spotlight at the eye.
#[must_use]
pub fn evaluate_spotlight_irradiance(
    light: &DynamicLightInput,
    cam_pos: DVec3,
    cam_fwd: Vec3,
    max_range_cap_m: f32,
    los_clear: bool,
) -> f32 {
    if !los_clear || !light.is_finite() || !light.is_spotlight() {
        return 0.0;
    }
    let cam_fwd = cam_fwd.normalize_or_zero();
    if !cam_pos.is_finite() || cam_fwd.length_squared() < 0.25 {
        return 0.0;
    }
    let light_pos = DVec3::from_array(light.pos_world);
    let delta = cam_pos - light_pos;
    let dist = delta.length() as f32;
    let cap = if max_range_cap_m.is_finite() {
        max_range_cap_m.max(2.0)
    } else {
        FLASHLIGHT_MAX_RANGE_M
    };
    let max_r = light.radius.clamp(2.0, cap);
    if !dist.is_finite() || dist < 0.4 || dist > max_r {
        return 0.0;
    }
    let to_cam = (delta / f64::from(dist)).as_vec3();
    let light_dir = Vec3::from_array(light.dir).normalize_or_zero();
    if light_dir.length_squared() < 0.25 {
        return 0.0;
    }
    let cos_outer = light.cos_outer.clamp(-0.99, 0.995);
    let cos_inner = light.cos_inner.clamp(cos_outer, 0.9995);

    let dist_atten = (1.0 / (1.0 + 0.008 * dist * dist)) * smoothstep(max_r, 2.0, dist);
    let cone_atten = smoothstep(cos_outer - 0.03, cos_inner, light_dir.dot(to_cam));
    let gaze_atten = smoothstep(0.18, 0.94, cam_fwd.dot(-to_cam));
    if dist_atten <= 0.0 || cone_atten <= 0.0 || gaze_atten <= 0.0 {
        return 0.0;
    }
    let intensity_scale = (light.intensity / 5.2).clamp(0.0, 1.4);
    let raw = 2.20 * intensity_scale * dist_atten * cone_atten * gaze_atten;
    soft_cap_irradiance(raw)
}

/// Exact sub-voxel AABB LOS check (`0.15 m` step): solid walls and closed doors block 100%,
/// while air, water, clear/stained glass, and open doorways transmit light.
#[must_use]
pub fn has_glare_voxel_los(
    columns: &ColumnStore,
    blocks: &Blocks,
    from: DVec3,
    to: DVec3,
) -> bool {
    if !from.is_finite() || !to.is_finite() {
        return false;
    }
    let delta = to - from;
    let dist = delta.length();
    if !dist.is_finite() || dist <= 0.16 {
        return true;
    }
    let step_vec = delta / dist;
    let step = 0.15_f64;
    let end = (dist - 0.08).max(0.08);
    let mut t = 0.08_f64;
    loop {
        let sample_t = t.min(end);
        let p = from + step_vec * sample_t;
        let bx = p.x.floor() as i32;
        let by = p.y.floor() as i32;
        let bz = p.z.floor() as i32;
        if let Ok(state_id) = columns.block(BlockPos::new(bx, by, bz)) {
            let state = blocks.state(state_id);
            if !state.flags.contains(BlockStateFlags::IS_AIR) {
                let name = blocks.owner(state_id).map_or("", |e| e.identifier.path());
                let transparent_pass = matches!(name, "water" | "lava" | "barrier" | "light")
                    || classify_glass_block_name(name).is_some_and(|g| g.kind != 2);
                if !transparent_pass {
                    let lx = (p.x - f64::from(bx)) as f32;
                    let ly = (p.y - f64::from(by)) as f32;
                    let lz = (p.z - f64::from(bz)) as f32;
                    for aabb in blocks.shape(state.collision_shape) {
                        if lx >= aabb.min.x
                            && lx <= aabb.max.x
                            && ly >= aabb.min.y
                            && ly <= aabb.max.y
                            && lz >= aabb.min.z
                            && lz <= aabb.max.z
                        {
                            return false;
                        }
                    }
                }
            }
        }
        if sample_t >= end {
            break;
        }
        t += step;
    }
    true
}

/// Integrates volumetric smoke optical depth `tau` along `[eye, light_pos]` through active smoke
/// clouds, respecting live growth radius, fade-in/fade-out weight, and opaque core profile.
#[must_use]
pub fn smoke_optical_depth_along_segment(
    clouds: &[ActiveSmokeCloud],
    eye: DVec3,
    light_pos: DVec3,
) -> f32 {
    if clouds.is_empty() || !eye.is_finite() || !light_pos.is_finite() {
        return 0.0;
    }
    let delta = light_pos - eye;
    let seg_len = delta.length() as f32;
    if !seg_len.is_finite() || seg_len <= 1e-4 {
        return 0.0;
    }
    let dir = (delta / f64::from(seg_len)).as_vec3();
    let mut tau = 0.0_f32;
    for cloud in clouds {
        let (center_arr, radius, weight) = cloud.volume_bounds();
        if !radius.is_finite() || radius <= 0.05 || !weight.is_finite() || weight <= 0.005 {
            continue;
        }
        let center = DVec3::from_array(center_arr);
        if !center.is_finite() {
            continue;
        }
        let to_c = (center - eye).as_vec3();
        let mid = to_c.dot(dir);
        let lateral_sq = (to_c - dir * mid).length_squared();
        let r_sq = radius * radius;
        if lateral_sq >= r_sq {
            continue;
        }
        let half_chord = (r_sq - lateral_sq).sqrt();
        let t0 = (mid - half_chord).max(0.0);
        let t1 = (mid + half_chord).min(seg_len);
        if t1 <= t0 {
            continue;
        }
        let chord = t1 - t0;
        let b = (lateral_sq.sqrt() / radius).clamp(0.0, 1.0);
        let radial_profile = 1.0 - smoothstep(0.55, 1.0, b);
        tau += weight * radial_profile * chord * 0.68;
    }
    tau
}

/// Converts integrated smoke optical depth `tau` into a glare transmission multiplier in `[0, 1]`,
/// attenuating smoothly down to exact `0.0` once `tau >= 0.85`.
#[inline]
#[must_use]
pub fn smoke_glare_transmission(tau: f32) -> f32 {
    if !tau.is_finite() || tau <= 0.0 {
        return 1.0;
    }
    if tau >= SMOKE_GLARE_BLOCK_TAU {
        return 0.0;
    }
    let fade_to_zero = 1.0 - smoothstep(0.0, SMOKE_GLARE_BLOCK_TAU, tau);
    ((-tau).exp() * fade_to_zero).clamp(0.0, 1.0)
}

/// Steps the asymmetric Tarkov flashlight blinding & adaptation state machine.
pub fn step_glare_dynamics(
    state: &mut FlashlightGlareState,
    peak_exposure_01: &mut f32,
    total_irradiance: f32,
    optics: OpticsMode,
    dt: f32,
) {
    let dt = sanitize_dt(dt);
    let irr = if total_irradiance.is_finite() && total_irradiance > 0.0 {
        total_irradiance.min(MAX_TOTAL_IRRADIANCE)
    } else {
        0.0
    };

    if optics.is_flir() {
        clear_active_glare(state, peak_exposure_01);
        return;
    }

    let optics_mult = optics_glare_multiplier(optics);
    let pupil = if state.pupil_dilation_01.is_finite() && state.pupil_dilation_01 > 0.0 {
        state.pupil_dilation_01.clamp(0.12, 1.0)
    } else {
        1.0
    };
    let drive = (irr * pupil * optics_mult).clamp(0.0, 1.8);
    state.total_irradiance = irr;

    if dt <= 0.0 {
        return;
    }

    if drive > 0.08 {
        let adapt_tau = if optics == OpticsMode::Nvg {
            0.68
        } else {
            0.95
        };
        state.adaptation_01 = approach_exp(state.adaptation_01, 1.0, dt, adapt_tau).clamp(0.0, 1.0);
        let shock_target = (drive * (1.0 - 0.88 * state.adaptation_01)).clamp(0.0, 1.0);
        let shock_tau = if shock_target > state.shock_blind_01 {
            0.085
        } else {
            0.38
        };
        state.shock_blind_01 =
            approach_exp(state.shock_blind_01, shock_target, dt, shock_tau).clamp(0.0, 1.0);
        let adapted_target = if optics == OpticsMode::Nvg {
            (drive * 0.42).clamp(0.0, 0.75)
        } else {
            let adapt_mix = 0.32 + (0.18 - 0.32) * state.adaptation_01;
            (drive * adapt_mix).clamp(0.0, 0.40)
        };
        state.adapted_glare_01 =
            approach_exp(state.adapted_glare_01, adapted_target, dt, 0.25).clamp(0.0, 0.75);
        state.afterimage_01 = (state.afterimage_01 * (-dt / 0.95).exp()).clamp(0.0, 0.85);
        *peak_exposure_01 = peak_exposure_01
            .max(state.shock_blind_01)
            .max(state.adapted_glare_01)
            .clamp(0.0, 1.0);
    } else {
        if *peak_exposure_01 > 0.25 {
            state.afterimage_01 = state
                .afterimage_01
                .max((*peak_exposure_01 * 0.65).clamp(0.0, 0.85));
        }
        *peak_exposure_01 = 0.0;
        state.shock_blind_01 = (state.shock_blind_01 * (-dt / 0.22).exp()).clamp(0.0, 1.0);
        state.adapted_glare_01 = (state.adapted_glare_01 * (-dt / 0.28).exp()).clamp(0.0, 0.75);
        state.afterimage_01 = (state.afterimage_01 * (-dt / 0.95).exp()).clamp(0.0, 0.85);
        // Slow dark-room adaptation recovery defeats rapid flashlight-strobe exploits.
        state.adaptation_01 = (state.adaptation_01 * (-dt / 4.20).exp()).clamp(0.0, 1.0);

        if state.shock_blind_01 < 1e-4 {
            state.shock_blind_01 = 0.0;
        }
        if state.adapted_glare_01 < 1e-4 {
            state.adapted_glare_01 = 0.0;
        }
        if state.afterimage_01 < 1e-4 {
            state.afterimage_01 = 0.0;
        }
        if state.adaptation_01 < 1e-4 {
            state.adaptation_01 = 0.0;
        }
    }
}

fn clear_active_glare(state: &mut FlashlightGlareState, peak_exposure_01: &mut f32) {
    state.shock_blind_01 = 0.0;
    state.adapted_glare_01 = 0.0;
    state.afterimage_01 = 0.0;
    state.total_irradiance = 0.0;
    state.tint_mode = 0.0;
    state.los_clear = false;
    state.dominant_world_pos = None;
    *peak_exposure_01 = 0.0;
}

fn find_day_clock(clocks: &WorldClocks, markers: Option<&ClockTimeMarkers>) -> Option<ClockTime> {
    if let Some(markers) = markers {
        for (id, clock) in clocks.iter() {
            if let Some((_, noon)) = markers
                .of_clock(id)
                .find(|(name, _)| name.as_str() == "minecraft:noon")
            {
                return (noon.ticks == 6000 && noon.period_ticks == Some(24_000)).then_some(*clock);
            }
        }
    }
    clocks.iter().next().map(|(_, clock)| *clock)
}

fn sample_daylight_factor(
    clocks: Option<&WorldClocks>,
    markers: Option<&ClockTimeMarkers>,
    climate: Option<&BiomeClimateTable>,
    dim: Option<&CurrentDimension>,
) -> f32 {
    if climate.is_some_and(|c| !c.dimension_has_skylight(dim)) {
        return 0.0;
    }
    clocks
        .and_then(|c| find_day_clock(c, markers))
        .and_then(|clock| day_clock_angle(clock, 1.0))
        .map_or(1.0, super::atmosphere::daylight)
}

fn sample_eye_light(
    columns: Option<&ColumnStore>,
    blocks: Option<&Blocks>,
    cam_pos: DVec3,
    cam_fwd: Vec3,
) -> Option<(f32, f32)> {
    let cols = columns?;
    let sample_at = |p: DVec3| -> Option<(f32, f32, bool)> {
        let bp = BlockPos::new(
            p.x.floor() as i32,
            p.y.floor() as i32,
            p.z.floor() as i32,
        );
        let packed = cols.light(bp).ok()?;
        let solid = packed == 0
            && blocks.is_some_and(|blks| {
                cols.block(bp).is_ok_and(|id| {
                    blks.state(id)
                        .flags
                        .contains(BlockStateFlags::IS_SOLID_RENDER)
                })
            });
        Some((
            f32::from(packed & 0x0F) / 15.0,
            f32::from(packed >> 4) / 15.0,
            solid,
        ))
    };
    let (sky, blk, solid) = sample_at(cam_pos)?;
    if solid
        && let Some((bs, bb, false)) = sample_at(cam_pos - (cam_fwd * 0.25).as_dvec3())
    {
        return Some((bs, bb));
    }
    Some((sky, blk))
}

fn is_inside_enclosed_armored_cab(
    vehicle_ctrl: Option<&VehicleControlState>,
    world_state: Option<&Sector0ClientWorldState>,
    catalog: Option<&VehicleSpecCatalog>,
) -> bool {
    let Some(ctrl) = vehicle_ctrl else {
        return false;
    };
    let Some(vid) = ctrl.seated_vehicle_id else {
        return false;
    };
    let Some(rec) = world_state.and_then(|w| w.vehicles.get(&vid)) else {
        return true;
    };
    let Some(spec) = catalog.and_then(|c| c.get(&rec.spec_id)) else {
        return true;
    };
    let seat = ctrl
        .seated_seat_id
        .as_deref()
        .and_then(|id| find_seat(spec, id))
        .or_else(|| spec.seats.first());
    let Some(seat) = seat else {
        return true;
    };
    if !seat.is_enclosed {
        return false;
    }
    let has_cab_glass =
        seat.parent_bone == "cab" && (spec.cab_radio.is_some() || rec.cab_doors_open);
    !has_cab_glass
}

fn step_flashlight_glare(
    time: Res<Time>,
    ctx: GlareWorldParams,
    vfx_pool: Option<Res<Sector0VfxPool>>,
    mut tracker: Local<GlareRuntimeTracker>,
    mut state: ResMut<FlashlightGlareState>,
) {
    let dt = sanitize_dt(time.delta_secs());
    let optics = ctx
        .render_cfg
        .as_deref()
        .map_or(OpticsMode::None, |c| c.optics);

    let Some(cam_gtf) = ctx.camera_q.iter().next() else {
        clear_active_glare(&mut state, &mut tracker.peak_exposure_01);
        return;
    };
    let cam_pos = if let Some(origin) = ctx.origin.as_deref() {
        DVec3::new(
            f64::from(origin.section.x) * 16.0 + f64::from(origin.offset.x),
            f64::from(origin.section.y) * 16.0 + f64::from(origin.offset.y),
            f64::from(origin.section.z) * 16.0 + f64::from(origin.offset.z),
        )
    } else {
        let t = cam_gtf.translation();
        DVec3::new(f64::from(t.x), f64::from(t.y), f64::from(t.z))
    };
    let fwd_raw = cam_gtf.forward();
    let cam_fwd = Vec3::new(fwd_raw.x, fwd_raw.y, fwd_raw.z).normalize_or_zero();
    if !cam_pos.is_finite() || cam_fwd.length_squared() < 0.25 {
        clear_active_glare(&mut state, &mut tracker.peak_exposure_01);
        return;
    }

    // Update dark-adapted pupil dilation from local eye light + solar daylight + overcast.
    let daylight_factor = sample_daylight_factor(
        ctx.clocks.as_deref(),
        ctx.markers.as_deref(),
        ctx.climate.as_deref(),
        ctx.dim.iter().next(),
    );
    let overcast = ctx.atm.as_deref().map_or(0.0, |a| {
        clamp01(a.cloud_cover.max(a.rain_level).max(a.thunder_level))
    });
    let eye_light = sample_eye_light(
        ctx.columns.as_deref(),
        ctx.blocks.as_deref(),
        cam_pos,
        cam_fwd,
    );
    let (sky_01, block_01) = eye_light.unwrap_or((1.0, 0.0));
    let ambient_luma = compute_ambient_luma(sky_01, block_01, daylight_factor, overcast);
    if eye_light.is_some() && !tracker.pupil_initialized {
        tracker.smoothed_irradiance = 0.0;
        state.pupil_dilation_01 = target_pupil_dilation(ambient_luma);
        tracker.pupil_initialized = true;
    } else {
        state.pupil_dilation_01 = step_irradiance_pupil_dilation(
            state.pupil_dilation_01,
            &mut tracker.smoothed_irradiance,
            ambient_luma,
            state.total_irradiance,
            dt,
        );
    }

    // Exclusions: FLIR, UAV feed/tablet, artillery map tablet, enclosed armored cab without glass.
    let uav_or_tablet = ctx
        .uav
        .as_deref()
        .is_some_and(|u| u.is_live_feed() || u.tablet_open)
        || ctx.arty.as_deref().is_some_and(|a| a.open);
    let armored_cab = is_inside_enclosed_armored_cab(
        ctx.vehicle_ctrl.as_deref(),
        ctx.world_state.as_deref(),
        ctx.vehicle_catalog.as_deref(),
    );
    if optics.is_flir() || uav_or_tablet || armored_cab {
        clear_active_glare(&mut state, &mut tracker.peak_exposure_01);
        return;
    }

    let columns = ctx.columns.as_deref();
    let blocks = ctx.blocks.as_deref();
    let smoke_clouds = vfx_pool
        .as_deref()
        .map_or(&[][..], |p| p.smoke_clouds.as_slice());
    let seated_vehicle_id = ctx.vehicle_ctrl.as_deref().and_then(|c| c.seated_vehicle_id);

    let mut total_irr = 0.0_f32;
    let mut best_irr = 0.0_f32;
    let mut best_pos: Option<[f64; 3]> = None;
    let mut best_dist = FLASHLIGHT_MAX_RANGE_M;
    let mut best_is_headlight = false;
    let mut any_los_clear = false;

    let mut consider_light = |light: &DynamicLightInput, max_range_cap_m: f32, is_headlight: bool| {
        if light.exclude_caster_id == LOCAL_PLAYER_CASTER_ID {
            return;
        }
        let irr = evaluate_spotlight_irradiance(light, cam_pos, cam_fwd, max_range_cap_m, true);
        if irr <= 0.0 {
            return;
        }
        let light_pos = DVec3::from_array(light.pos_world);
        let clear = match (columns, blocks) {
            (Some(cols), Some(blks)) => has_glare_voxel_los(cols, blks, light_pos, cam_pos),
            _ => true,
        };
        if !clear {
            return;
        }
        let smoke_tau = smoke_optical_depth_along_segment(smoke_clouds, cam_pos, light_pos);
        let smoke_trans = smoke_glare_transmission(smoke_tau);
        if smoke_trans <= 0.0 {
            return;
        }
        let irr = irr * smoke_trans;
        any_los_clear = true;
        total_irr += irr;
        if irr > best_irr {
            best_irr = irr;
            best_pos = Some(light.pos_world);
            best_dist = cam_pos.distance(light_pos) as f32;
            best_is_headlight = is_headlight || (light.color_hdr[0] > light.color_hdr[2] + 0.12);
        }
    };

    if let Some(lights) = ctx.lights.as_deref() {
        for light in &lights.remote_flashlights {
            consider_light(light, FLASHLIGHT_MAX_RANGE_M, false);
        }
        for light in &lights.test_lights {
            consider_light(light, HEADLIGHT_MAX_RANGE_M, false);
        }
        if let Some(world_state) = ctx.world_state.as_deref() {
            let catalog = ctx.vehicle_catalog.as_deref();
            for v in world_state.vehicles.values() {
                if Some(v.vehicle_id) == seated_vehicle_id {
                    continue;
                }
                let smooth_pos = v.smooth_pos();
                if lights.force_vehicle_headlights || v.headlights_on {
                    let spec = catalog.and_then(|c| c.get(&v.spec_id));
                    for hl in vehicle_headlights_for_spec(
                        v.vehicle_id,
                        smooth_pos,
                        v.smooth_yaw_rad(),
                        v.smooth_pitch_rad(),
                        v.smooth_roll_rad(),
                        spec,
                    ) {
                        consider_light(&hl, HEADLIGHT_MAX_RANGE_M, true);
                    }
                }
                if optics == OpticsMode::Nvg && (v.flags & FLAG_IR_SPOTLIGHT) != 0 {
                    let hull_q = v.smooth_hull_quat();
                    let rot = hull_q
                        * Quat::from_rotation_y(v.smooth_turret_yaw_rad())
                        * Quat::from_rotation_x(v.smooth_turret_pitch_rad());
                    let dir = (rot * Vec3::NEG_Z).normalize_or_zero();
                    let origin_off = hull_q * Vec3::new(0.0, 2.2, 0.0);
                    let ir_spot = DynamicLightInput {
                        pos_world: [
                            smooth_pos[0] + f64::from(origin_off.x),
                            smooth_pos[1] + f64::from(origin_off.y),
                            smooth_pos[2] + f64::from(origin_off.z),
                        ],
                        radius: HEADLIGHT_MAX_RANGE_M,
                        dir: [dir.x, dir.y, dir.z],
                        cos_outer: 16.0_f32.to_radians().cos(),
                        cos_inner: 8.0_f32.to_radians().cos(),
                        color_hdr: [0.70, 1.0, 0.78],
                        intensity: 7.5,
                        volumetric_strength: 0.65,
                        cast_shadow: true,
                        exclude_caster_id: v.vehicle_id,
                        ttl_sec: None,
                        initial_ttl: 0.0,
                    };
                    consider_light(&ir_spot, HEADLIGHT_MAX_RANGE_M, false);
                }
            }
        }
    }

    state.los_clear = any_los_clear;
    state.dominant_world_pos = best_pos;
    state.beam_radius_uv = if best_pos.is_some() {
        (0.60 / best_dist.max(1.5)).clamp(0.04, 0.28)
    } else {
        0.04
    };
    if optics == OpticsMode::Nvg {
        state.tint_mode = 2.0;
    } else if best_pos.is_some() {
        state.tint_mode = if best_is_headlight { 1.0 } else { 0.0 };
    } else if !state.glare_active() {
        state.tint_mode = 0.0;
    }

    step_glare_dynamics(
        &mut state,
        &mut tracker.peak_exposure_01,
        total_irr.min(MAX_TOTAL_IRRADIANCE),
        optics,
        dt,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_flashlight(pos: [f64; 3], dir: [f32; 3]) -> DynamicLightInput {
        DynamicLightInput {
            pos_world: pos,
            radius: 36.0,
            dir,
            cos_outer: 26.0_f32.to_radians().cos(),
            cos_inner: 14.0_f32.to_radians().cos(),
            color_hdr: [0.933, 0.961, 1.0],
            intensity: 5.2,
            volumetric_strength: 0.65,
            cast_shadow: true,
            exclude_caster_id: crate::render::shadow_pass::NO_EXCLUDED_CASTER,
            ttl_sec: None,
            initial_ttl: 0.0,
        }
    }

    #[test]
    fn dark_room_peak_blind_reaches_0_65_within_0_2s_and_adapts_by_2_5s() {
        let light = test_flashlight([0.0, 1.5, 10.0], [0.0, 0.0, -1.0]);
        let cam_pos = DVec3::new(0.0, 1.5, 0.0);
        let cam_fwd = Vec3::new(0.0, 0.0, 1.0);
        let irr = evaluate_spotlight_irradiance(&light, cam_pos, cam_fwd, 28.0, true);
        assert!(irr > 0.90, "expected strong 10m beam irradiance, got {irr}");

        let ambient = compute_ambient_luma(0.0, 0.0, 0.0, 0.0);
        let mut state = FlashlightGlareState {
            pupil_dilation_01: target_pupil_dilation(ambient),
            ..Default::default()
        };
        assert!((state.pupil_dilation_01 - 1.0).abs() < 1e-4);

        let mut peak = 0.0_f32;
        let mut smoothed_irr = 0.0_f32;
        let dt = 1.0 / 60.0;
        let mut step_frame = |state: &mut FlashlightGlareState, irr_in: f32| {
            state.pupil_dilation_01 = step_irradiance_pupil_dilation(
                state.pupil_dilation_01,
                &mut smoothed_irr,
                ambient,
                state.total_irradiance,
                dt,
            );
            step_glare_dynamics(state, &mut peak, irr_in, OpticsMode::None, dt);
        };
        let shader_veil = |s: &FlashlightGlareState| {
            (s.shock_blind_01 * 0.82 + s.adapted_glare_01 * 0.14).clamp(0.0, 1.0)
        };

        // t = 0.2 s: sharp initial dazzle before eye adaptation completes.
        for _ in 0..12 {
            step_frame(&mut state, irr);
        }
        assert!(
            state.shock_blind_01 >= 0.65,
            "t=0.2s dark peak shock should be >= 0.65, got {}",
            state.shock_blind_01
        );

        // t = 0.5 s: still strongly dazzling.
        for _ in 0..18 {
            step_frame(&mut state, irr);
        }
        let veil_0_5s = shader_veil(&state);
        assert!(
            state.shock_blind_01 >= 0.55 && veil_0_5s >= 0.45,
            "t=0.5s should still dazzle strongly: shock={}, veil={veil_0_5s}",
            state.shock_blind_01
        );

        // t = 2.5 s: pupil constricts and fullscreen veil subsides dramatically, leaving a tight emitter halo.
        for _ in 0..120 {
            step_frame(&mut state, irr);
        }
        let veil_2_5s = shader_veil(&state);
        assert!(
            state.adaptation_01 >= 0.85,
            "t=2.5s adaptation should be >= 0.85, got {}",
            state.adaptation_01
        );
        assert!(
            state.pupil_dilation_01 < 0.50,
            "t=2.5s pupil must genuinely constrict under flashlight irradiance, got {}",
            state.pupil_dilation_01
        );
        assert!(
            state.shock_blind_01 < 0.16,
            "t=2.5s adapted shock should drop below 0.16, got {}",
            state.shock_blind_01
        );
        assert!(
            state.adapted_glare_01 > 0.05 && state.adapted_glare_01 < 0.20,
            "t=2.5s should keep a crisp emitter halo without whiteout, got {}",
            state.adapted_glare_01
        );
        assert!(
            veil_2_5s < 0.16 && veil_2_5s < veil_0_5s * 0.30,
            "t=2.5s veil must drop sharply from t=0.5s: veil_0_5s={veil_0_5s}, veil_2_5s={veil_2_5s}"
        );

        // Slow dark-room recovery once the flashlight moves away.
        for _ in 0..60 {
            step_frame(&mut state, 0.0);
        }
        assert!(
            state.adaptation_01 > 0.65 && state.pupil_dilation_01 < 0.60,
            "dark recovery at +1.0s must remain slow: adapt={}, pupil={}",
            state.adaptation_01,
            state.pupil_dilation_01
        );
        for _ in 0..300 {
            step_frame(&mut state, 0.0);
        }
        assert!(
            state.pupil_dilation_01 > 0.80 && state.adaptation_01 < 0.30,
            "dark recovery by +6.0s should restore dark-adapted vision: adapt={}, pupil={}",
            state.adaptation_01,
            state.pupil_dilation_01
        );

        // Close-range bright flashlight constricts dark pupil from 1.0 down to ~0.35 within 2.0 s,
        // and naked-eye adapted_glare_01 never exceeds the 0.40 cap.
        let mut close_state = FlashlightGlareState {
            pupil_dilation_01: 1.0,
            ..Default::default()
        };
        let mut close_peak = 0.0_f32;
        let mut close_smooth = 0.0_f32;
        for _ in 0..120 {
            close_state.pupil_dilation_01 = step_irradiance_pupil_dilation(
                close_state.pupil_dilation_01,
                &mut close_smooth,
                0.0,
                close_state.total_irradiance,
                dt,
            );
            step_glare_dynamics(&mut close_state, &mut close_peak, 1.20, OpticsMode::None, dt);
            assert!(
                close_state.adapted_glare_01 <= 0.40 + 1e-5,
                "naked-eye adapted_glare_01 must stay <= 0.40, got {}",
                close_state.adapted_glare_01
            );
        }
        assert!(
            (0.28..=0.42).contains(&close_state.pupil_dilation_01),
            "2.0s close flashlight pupil should constrict near ~0.35, got {}",
            close_state.pupil_dilation_01
        );
    }

    #[test]
    fn afterimage_persists_on_exit_and_anti_strobe_keeps_adaptation_high() {
        let dt = 1.0 / 60.0;
        let mut state = FlashlightGlareState {
            pupil_dilation_01: 1.0,
            ..Default::default()
        };
        let mut peak = 0.0_f32;

        // 0.5 s exposure, then turn light off for 0.4 s.
        for _ in 0..30 {
            step_glare_dynamics(&mut state, &mut peak, 0.95, OpticsMode::None, dt);
        }
        let shock_before_off = state.shock_blind_01;
        for _ in 0..24 {
            step_glare_dynamics(&mut state, &mut peak, 0.0, OpticsMode::None, dt);
        }
        assert!(
            state.afterimage_01 > 0.15,
            "afterimage at t=0.4s after off should exceed 0.15, got {}",
            state.afterimage_01
        );
        assert!(
            state.shock_blind_01 < shock_before_off * 0.35,
            "shock should decay rapidly once beam leaves: before={shock_before_off}, after={}",
            state.shock_blind_01
        );

        // Anti-strobe: adapt for 3.5 s, blink off 0.3 s, blink back on 0.2 s.
        let mut strobe = FlashlightGlareState {
            pupil_dilation_01: 1.0,
            ..Default::default()
        };
        let mut strobe_peak = 0.0_f32;
        for _ in 0..210 {
            step_glare_dynamics(&mut strobe, &mut strobe_peak, 0.95, OpticsMode::None, dt);
        }
        for _ in 0..18 {
            step_glare_dynamics(&mut strobe, &mut strobe_peak, 0.0, OpticsMode::None, dt);
        }
        assert!(
            strobe.adaptation_01 > 0.70,
            "adaptation must remain high across 0.3s off blink, got {}",
            strobe.adaptation_01
        );
        for _ in 0..12 {
            step_glare_dynamics(&mut strobe, &mut strobe_peak, 0.95, OpticsMode::None, dt);
        }
        assert!(
            strobe.shock_blind_01 < 0.45,
            "strobe toggle after 0.3s must NOT re-trigger full shock, got {}",
            strobe.shock_blind_01
        );
    }

    #[test]
    fn bright_noon_pupil_constriction_caps_shock_below_0_14() {
        let noon_luma = compute_ambient_luma(1.0, 0.0, 1.0, 0.0);
        let noon_pupil = target_pupil_dilation(noon_luma);
        assert!((noon_pupil - 0.12).abs() < 1e-4);

        let torch_luma = compute_ambient_luma(0.0, 9.5 / 15.0, 0.0, 0.0);
        let torch_pupil = target_pupil_dilation(torch_luma);
        assert!((0.35..=0.45).contains(&torch_pupil), "torch_pupil={torch_pupil}");

        // Pupil constricts much faster (0.35s) than it dilates (2.40s).
        let constricted = step_pupil_dilation(1.0, 0.12, 0.05);
        let dilated = step_pupil_dilation(0.12, 1.0, 0.05);
        assert!((1.0 - constricted) > (dilated - 0.12) * 3.0);

        let light = test_flashlight([0.0, 1.5, 10.0], [0.0, 0.0, -1.0]);
        let irr = evaluate_spotlight_irradiance(
            &light,
            DVec3::new(0.0, 1.5, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            28.0,
            true,
        );
        let mut state = FlashlightGlareState {
            pupil_dilation_01: noon_pupil,
            ..Default::default()
        };
        let mut peak = 0.0_f32;
        for _ in 0..60 {
            step_glare_dynamics(&mut state, &mut peak, irr, OpticsMode::None, 1.0 / 60.0);
            assert!(
                state.shock_blind_01 <= 0.14,
                "bright noon shock must stay <= 0.14, got {}",
                state.shock_blind_01
            );
        }
    }

    #[test]
    fn nvg_amplifies_glare_and_flir_is_completely_immune() {
        let dt = 1.0 / 60.0;
        let mut normal = FlashlightGlareState {
            pupil_dilation_01: 1.0,
            ..Default::default()
        };
        let mut nvg = normal;
        let mut p_norm = 0.0_f32;
        let mut p_nvg = 0.0_f32;

        for _ in 0..18 {
            step_glare_dynamics(&mut normal, &mut p_norm, 0.55, OpticsMode::None, dt);
            step_glare_dynamics(&mut nvg, &mut p_nvg, 0.55, OpticsMode::Nvg, dt);
        }
        assert!(nvg.shock_blind_01 > normal.shock_blind_01 + 0.15);
        assert!(nvg.adapted_glare_01 > normal.adapted_glare_01 + 0.10);
        assert!(nvg.adaptation_01 > normal.adaptation_01);

        // Switching to either FLIR polarity zeroes all glare immediately.
        step_glare_dynamics(&mut nvg, &mut p_nvg, 1.2, OpticsMode::FlirWhiteHot, dt);
        assert_eq!(nvg.shock_blind_01, 0.0);
        assert_eq!(nvg.adapted_glare_01, 0.0);
        assert_eq!(nvg.afterimage_01, 0.0);
        assert!(!nvg.glare_active());

        let mut flir_bhot = FlashlightGlareState {
            shock_blind_01: 0.8,
            adapted_glare_01: 0.4,
            afterimage_01: 0.3,
            pupil_dilation_01: 1.0,
            ..Default::default()
        };
        let mut p_bhot = 0.8_f32;
        step_glare_dynamics(&mut flir_bhot, &mut p_bhot, 1.2, OpticsMode::FlirBlackHot, dt);
        assert_eq!(flir_bhot.shock_blind_01, 0.0);
        assert_eq!(flir_bhot.adapted_glare_01, 0.0);
        assert_eq!(flir_bhot.afterimage_01, 0.0);
    }

    #[test]
    fn cone_gaze_distance_and_occlusion_attenuation_bounds() {
        let light = test_flashlight([0.0, 1.5, 10.0], [0.0, 0.0, -1.0]);
        let cam_pos = DVec3::new(0.0, 1.5, 0.0);
        let cam_fwd = Vec3::new(0.0, 0.0, 1.0);

        let direct = evaluate_spotlight_irradiance(&light, cam_pos, cam_fwd, 28.0, true);
        assert!(direct > 0.80);
        // Half-intensity (2.6 vs 5.2 baseline) scales down proportionally without saturating.
        let mut half_light = light.clone();
        half_light.intensity = 2.6;
        let half_irr = evaluate_spotlight_irradiance(&half_light, cam_pos, cam_fwd, 28.0, true);
        assert!(
            (half_irr - direct * 0.5).abs() < 0.02,
            "expected half intensity to produce ~half irradiance: full={direct}, half={half_irr}"
        );

        // Occluded by wall/closed door -> zero.
        assert_eq!(
            evaluate_spotlight_irradiance(&light, cam_pos, cam_fwd, 28.0, false),
            0.0
        );
        // Too far (> 28 m) or too close (< 0.4 m) -> zero.
        assert_eq!(
            evaluate_spotlight_irradiance(&light, DVec3::new(0.0, 1.5, -20.0), cam_fwd, 28.0, true),
            0.0
        );
        assert_eq!(
            evaluate_spotlight_irradiance(&light, DVec3::new(0.0, 1.5, 9.8), cam_fwd, 28.0, true),
            0.0
        );
        // Outside 26 deg cone (45 deg off axis) -> zero.
        let off_cone_cam = DVec3::new(10.0, 1.5, 0.0);
        let look_at_light = (DVec3::new(0.0, 1.5, 10.0) - off_cone_cam)
            .as_vec3()
            .normalize();
        assert_eq!(
            evaluate_spotlight_irradiance(&light, off_cone_cam, look_at_light, 28.0, true),
            0.0
        );
        // Looking perpendicular / away from beam -> zero.
        assert_eq!(
            evaluate_spotlight_irradiance(&light, cam_pos, Vec3::new(1.0, 0.0, 0.0), 28.0, true),
            0.0
        );
        assert_eq!(
            evaluate_spotlight_irradiance(&light, cam_pos, Vec3::new(0.0, 0.0, -1.0), 28.0, true),
            0.0
        );
        // Point light is ignored.
        let pt = DynamicLightInput::point([0.0, 1.5, 5.0], 16.0, [1.0, 1.0, 1.0], 5.0);
        assert_eq!(
            evaluate_spotlight_irradiance(&pt, cam_pos, cam_fwd, 28.0, true),
            0.0
        );
        // Headlight reaches up to 42 m.
        let mut hl = test_flashlight([0.0, 1.5, 32.0], [0.0, 0.0, -1.0]);
        hl.radius = 42.0;
        hl.intensity = 6.5;
        assert!(evaluate_spotlight_irradiance(&hl, cam_pos, cam_fwd, 42.0, true) > 0.0);
        assert_eq!(
            evaluate_spotlight_irradiance(&hl, DVec3::new(0.0, 1.5, -13.0), cam_fwd, 42.0, true),
            0.0
        );
    }

    #[test]
    fn dense_smoke_blocks_flashlight_glare_while_off_axis_and_distant_clouds_do_not() {
        let make_cloud = |id: u32, center: [f64; 3], radius_m: f32, age_ticks: u16, duration_s: f32| {
            ActiveSmokeCloud::from_snapshot(&sector0_protocol::EnvironmentCloud {
                event: sector0_protocol::messages::SmokeCloudMsg {
                    cloud_id: id,
                    vehicle_id: 0,
                    center,
                    velocity: [0.0, 0.0, 0.0],
                    radius_m,
                    duration_s,
                    blocks_thermal: true,
                },
                age_ticks,
                density: None,
            })
        };

        let eye = DVec3::new(0.0, 1.5, 0.0);
        let light_pos = DVec3::new(0.0, 1.5, 10.0);

        // Mature dense cloud squarely between eye and flashlight: tau >= 0.85 -> glare 0.0.
        let blocking = [make_cloud(1, [0.0, 1.5, 5.0], 4.0, 40, 15.0)];
        let tau_block = smoke_optical_depth_along_segment(&blocking, eye, light_pos);
        assert!(
            tau_block >= SMOKE_GLARE_BLOCK_TAU,
            "expected tau >= 0.85 through dense smoke core, got {tau_block}"
        );
        assert_eq!(smoke_glare_transmission(tau_block), 0.0);

        // Off-axis cloud outside its radius does not attenuate glare.
        let off_axis = [make_cloud(2, [8.0, 1.5, 5.0], 4.0, 40, 15.0)];
        let tau_off = smoke_optical_depth_along_segment(&off_axis, eye, light_pos);
        assert_eq!(tau_off, 0.0);
        assert_eq!(smoke_glare_transmission(tau_off), 1.0);

        // Cloud behind the flashlight or behind the eye does not block segment [eye, light_pos].
        let behind = [
            make_cloud(3, [0.0, 1.5, 18.0], 4.0, 40, 15.0),
            make_cloud(4, [0.0, 1.5, -6.0], 4.0, 40, 15.0),
        ];
        assert_eq!(smoke_optical_depth_along_segment(&behind, eye, light_pos), 0.0);

        // Nearly dissipated smoke (low fade weight) yields partial smooth attenuation in (0, 1).
        let fading = [make_cloud(5, [0.0, 1.5, 5.0], 3.0, 298, 15.0)];
        let tau_fade = smoke_optical_depth_along_segment(&fading, eye, light_pos);
        assert!(
            tau_fade > 0.0 && tau_fade < SMOKE_GLARE_BLOCK_TAU,
            "expected partial fading tau in (0, 0.85), got {tau_fade}"
        );
        let trans_fade = smoke_glare_transmission(tau_fade);
        assert!(trans_fade > 0.0 && trans_fade < 1.0);

        // Threshold boundary check at exactly 0.85.
        assert_eq!(smoke_glare_transmission(SMOKE_GLARE_BLOCK_TAU), 0.0);
        assert!(smoke_glare_transmission(SMOKE_GLARE_BLOCK_TAU - 0.05) > 0.0);
    }
}
