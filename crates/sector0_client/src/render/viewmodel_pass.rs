use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::ViewTarget;
use bevy::render::{Extract, ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::{EulerRot, Mat4, Quat, Vec3};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client::camera::{FovOptions, PlayerCamera};
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_entity_visual::CameraMode;
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_render::sky::ExtractedSky;
use mcrs_minecraft_render::{CameraOrigin, DEPTH_COMPARE, WorldPass};
use mcrs_minecraft_volume::{BlockVolume, LightVolume};
use mcrs_voxel::BlockPos;
use sector0_data::geo::parse_geo_json;

use crate::geo_mesh::{BakedGeoMesh, GeoVertex, bake_geo_model};
use crate::infantry::anim::{
    ActiveWeaponClip, MAX_WEAPON_BONES, WeaponAnimSet, evaluate_weapon_bones,
    load_weapon_animation_set,
};
use crate::infantry::catalog::{ClientWeaponCatalog, WeaponRenderSpec};
use crate::infantry::control::empty_stow_duration_s;
use crate::infantry::state::{
    ActiveLaserBeam, InfantryControlState, ViewmodelPose, weapon_1p_scale,
};
use crate::render::config::Sector0RenderConfig;
use crate::render::geo_gbuffer::{Sector0AssetsRoot, draw_geo_forward_off, geo_vertex_layout};
use crate::render::hdr_lighting::Sector0HdrTarget;
use crate::render::post_chain::run_post_chain;
use crate::render::vfx_pass::run_vfx_pass;
use crate::tactical::artillery::ArtilleryMapState;
use crate::tactical::uav::UavControlState;
use crate::vehicle::control::{VehicleControlState, raycast_solid_voxels};

const MAX_VIEWMODEL_DRAWS: usize = 16;
pub(super) fn scope_radius(height: f32, mag: f32) -> f32 {
    let ratio = if (3.5..=4.5).contains(&mag) {
        0.225
    } else {
        0.27
    };
    height * ratio
}

fn lens_aperture(w: f32, h: f32, mag: f32, ads: f32) -> [f32; 4] {
    let t = ((ads - 0.68) / 0.19).clamp(0., 1.);
    let radius = if mag > 1.5 { scope_radius(h, mag) } else { 0. };
    [w * 0.5, h * 0.5, radius * t * t * (3. - 2. * t), 0.]
}

/// Live screen-space projection of the active 3D optic eyepiece computed from the exact
/// `proj * optic_model` matrix used to rasterize the 3D scope housing. Shared across
/// `viewmodel_pass`, `post_chain`, and `hud_2d` so housing, cutout, glass shader, and
/// reticle stay pixel-locked through recoil, breathing, sway, and ADS transitions.
#[derive(Clone, Copy, Debug)]
pub(super) struct LiveScopeProjection {
    pub active: bool,
    pub magnified: bool,
    /// Rear ocular bell center in normalized viewport UV (`0..1`, top-left origin).
    pub center_uv: [f32; 2],
    /// Interior reticle plane center in normalized viewport UV (parallax-shifted inside glass).
    pub reticle_uv: [f32; 2],
    /// Clear glass aperture radius in units of viewport height (`radius_px / h`; `0` for 1x).
    pub radius_h: f32,
    /// Unit screen-space right vector of the 3D optic housing in pixel coordinates (`+X` right, `+Y` down).
    pub screen_right: [f32; 2],
    /// Signed eyebox shadow lag (`[dx, dy, mag]`) combining sway, bob, and live recoil kick.
    pub eyebox: [f32; 3],
    /// Normalized gunfire recoil kick `[0, 1]` driving dynamic scope shadow sweep.
    pub recoil_kick_01: f32,
    /// Smoothstepped ADS opacity `[0, 1]`.
    pub ads_alpha: f32,
    /// Reverse-Z NDC depth of the scope's front objective plane (`0.0` = clear everything;
    /// `> 0.0` = discard rear rail/receiver behind objective while keeping front barrel & muzzle visible).
    pub objective_ndc_z: f32,
}

impl Default for LiveScopeProjection {
    fn default() -> Self {
        Self {
            active: false,
            magnified: false,
            center_uv: [0.5, 0.5],
            reticle_uv: [0.5, 0.5],
            radius_h: 0.0,
            screen_right: [1.0, 0.0],
            eyebox: [0.0; 3],
            recoil_kick_01: 0.0,
            ads_alpha: 0.0,
            objective_ndc_z: 0.0,
        }
    }
}

fn project_vm_point_uv(proj: Mat4, p_cam: Vec3) -> Option<[f32; 2]> {
    if !p_cam.is_finite() || p_cam.z >= -0.025 {
        return None;
    }
    let clip = proj * p_cam.extend(1.0);
    if !clip.is_finite() || clip.w.abs() < 1e-5 {
        return None;
    }
    let ndc_x = clip.x / clip.w;
    let ndc_y = clip.y / clip.w;
    Some([ndc_x * 0.5 + 0.5, 0.5 - ndc_y * 0.5])
}

#[allow(clippy::too_many_arguments)]
fn project_live_scope_aperture(
    proj: Mat4,
    optic_model: Mat4,
    eye_local_m: Vec3,
    ret_local_m: Vec3,
    obj_min_z_m: Option<f32>,
    lens_radius_u: f32,
    optic_mag: f32,
    ads_t: f32,
    aspect: f32,
    lens_motion: Vec2,
    recoil_eyebox: [f32; 3],
) -> LiveScopeProjection {
    let mut out = LiveScopeProjection::default();
    let ads_open = ((ads_t - 0.62) / 0.24).clamp(0.0, 1.0);
    let open_s = ads_open * ads_open * (3.0 - 2.0 * ads_open);
    let ads_fade = ((ads_t - 0.66) / 0.20).clamp(0.0, 1.0);
    let ads_alpha = ads_fade * ads_fade * (3.0 - 2.0 * ads_fade);
    if ads_alpha <= 0.001 && open_s <= 0.001 {
        return out;
    }
    let p_eye = optic_model.transform_point3(eye_local_m);
    let Some(center_uv) = project_vm_point_uv(proj, p_eye) else {
        return out;
    };
    let p_ret = optic_model.transform_point3(ret_local_m);
    let raw_ret_uv = project_vm_point_uv(proj, p_ret).unwrap_or(center_uv);

    let magnified = optic_mag > 1.5;
    let r_u = if magnified {
        lens_radius_u.max(0.66) * 1.11
    } else {
        lens_radius_u.clamp(0.35, 0.85) * 0.92
    };
    let r_local_m = r_u / 32.0;
    let p_right = optic_model.transform_point3(eye_local_m + Vec3::new(r_local_m, 0.0, 0.0));
    let p_up = optic_model.transform_point3(eye_local_m + Vec3::new(0.0, r_local_m, 0.0));
    let right_uv = project_vm_point_uv(proj, p_right);
    let up_uv = project_vm_point_uv(proj, p_up);

    let safe_aspect = aspect.max(0.25);
    let mut screen_right = [1.0_f32, 0.0];
    let mut radius_h = 0.0_f32;
    if let Some(ruv) = right_uv {
        let dx = (ruv[0] - center_uv[0]) * safe_aspect;
        let dy = ruv[1] - center_uv[1];
        let len = dx.hypot(dy);
        if len > 1e-4 {
            screen_right = [dx / len, dy / len];
        }
        radius_h = len;
    }
    if let Some(uuv) = up_uv {
        let dx = (uuv[0] - center_uv[0]) * safe_aspect;
        let dy = uuv[1] - center_uv[1];
        let ulen = dx.hypot(dy);
        radius_h = if radius_h > 1e-4 {
            0.5 * (radius_h + ulen)
        } else {
            ulen
        };
    }

    let live_radius_h = if magnified {
        let base_r = if radius_h > 1e-4 {
            radius_h
        } else {
            scope_radius(1.0, optic_mag)
        };
        base_r.clamp(0.09, 0.44) * open_s
    } else if radius_h > 1e-4 {
        radius_h.clamp(0.03, 0.22) * open_s
    } else {
        0.0
    };

    // Subtle interior reticle parallax inside magnified scopes (clamped cleanly within glass);
    // 1x holographics track the projected glass plane directly.
    let reticle_uv = if magnified && live_radius_h > 1e-4 {
        let mut dx = (raw_ret_uv[0] - center_uv[0]) * safe_aspect;
        let mut dy = raw_ret_uv[1] - center_uv[1];
        let max_shift = live_radius_h * 0.16;
        let dlen = dx.hypot(dy);
        if dlen > max_shift && dlen > 1e-6 {
            let s = max_shift / dlen;
            dx *= s;
            dy *= s;
        }
        [center_uv[0] + dx / safe_aspect, center_uv[1] + dy]
    } else {
        raw_ret_uv
    };

    // Eyebox shadow combines sway/walk/lean/wobble lag, live recoil pitch/yaw/Z punch,
    // and ADS entry eye-relief settling (`1.0 - ads_alpha`).
    let recoil_vec = Vec2::new(
        recoil_eyebox[0] * 0.45,
        -recoil_eyebox[1] * 0.16 + recoil_eyebox[2] * 3.8,
    );
    let recoil_kick_01 = (recoil_eyebox[1].abs() * 0.17
        + recoil_eyebox[2].abs() * 14.0
        + recoil_eyebox[0].abs() * 0.18)
        .clamp(0.0, 1.0);
    let ads_entry = (1.0 - ads_alpha).clamp(0.0, 1.0);
    let entry_vec = Vec2::new(0.22, -0.30) * ads_entry;
    let drift = (lens_motion + recoil_vec + entry_vec).clamp_length_max(1.0);

    out.active = true;
    out.magnified = magnified;
    out.center_uv = center_uv;
    out.reticle_uv = reticle_uv;
    out.radius_h = live_radius_h;
    out.screen_right = screen_right;
    out.eyebox = [
        drift.x,
        drift.y,
        drift
            .length()
            .max(recoil_kick_01 * 0.72)
            .max(ads_entry * 0.88)
            .clamp(0.0, 1.0),
    ];
    out.recoil_kick_01 = recoil_kick_01;
    out.ads_alpha = ads_alpha;
    if magnified {
        // Cut only weapon geometry behind the rear ocular lens plane so the full rail,
        // handguard, and barrel forward of the eyepiece stay continuously visible in the scope.
        let cut_local_z = eye_local_m.z - 0.015;
        let _ = obj_min_z_m;
        let p_cut = optic_model.transform_point3(Vec3::new(eye_local_m.x, eye_local_m.y, cut_local_z));
        if p_cut.is_finite() && p_cut.z < -0.03 {
            let clip_cut = proj * p_cut.extend(1.0);
            if clip_cut.is_finite() && clip_cut.w.abs() > 1e-5 {
                out.objective_ndc_z = (clip_cut.z / clip_cut.w).clamp(0.0, 1.0);
            }
        }
    }
    out
}
const ARM_MAX_VERTS: usize = 256;
const ARM_MAX_INDICES: usize = 384;
const FLASH_MAX_VERTS: usize = 24;
const FLASH_MAX_INDICES: usize = 36;

const VM_UNIFORM_STRIDE: usize = 512;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ViewmodelUniforms {
    clip_from_model: [[f32; 4]; 4],
    view_from_model: [[f32; 4]; 4],
    sun_dir_light: [f32; 4],
    tint_emissive: [f32; 4],
    flags: [f32; 4],
    lens: [f32; 4],
    muzzle_light: [f32; 4],
    sun_color_shadow: [f32; 4],
    sky_color_wet: [f32; 4],
    horizon_color_block: [f32; 4],
    world_up_day: [f32; 4],
    world_light_pos: [f32; 4],
    world_light_col: [f32; 4],
}

#[derive(Clone, Copy, Debug, Default)]
struct Range1PInput {
    live: crate::infantry::range_asset::Live,
    walk_phase: f32,
    motion_01: f32,
    sprint_01: f32,
    ads_01: f32,
    fire_anim_s: f32,
    reload_progress_01: f32,
    reload_is_empty: bool,
    inspect_elapsed_s: Option<f32>,
    hand_return: Option<crate::infantry::state::HandReturn>,
    shoulder_lock: f32,
    draw_elapsed_s: f32,
    holster_t: Option<f32>,
    // Centre of the two feet, in the same actor space as the live wrists.
    support_contact: Option<Vec3>,
    /// Rigid Sector-0 delta (LookLag + RecoilSolverState + wall_retract + lean + landing + customize + roll)
    /// applied uniformly to both the weapon and 1P arms without duplicating Range-10 idle/walk/run.
    delta_pos_m: Vec3,
    delta_rot_deg: Vec3,
    /// Optional body-local eye offset delta when aiming through an attached optic.
    optic_eye_delta_body: Vec3,
    /// Smooth `[0, 1]` Tarkov-style left-shoulder carry blend (`0` = right, `1` = left).
    left_shoulder_t: f32,
}

#[derive(Clone, Debug)]
struct ExtractedViewmodel {
    range10_in: Option<Range1PInput>,
    radio: Option<crate::tactical::radio_ui::model::Pose>,
    bench: Option<crate::tactical::bench::Bench>,
    display: Option<(
        crate::tactical::presentation::Device,
        f32,
        crate::tactical::presentation::HandMotion,
        crate::tactical::presentation::Operator,
    )>,
    item: Option<crate::infantry::item_use::Use>,
    active: bool,
    dt: f32,
    elapsed_s: f32,
    body_shoulders_cam: Option<[Vec3; 2]>,
    eye_world: glam::DVec3,
    cam_rot: Quat,
    has_camera: bool,
    wall_dist_m: f32,
    base_world_fov_deg: f32,
    live_world_fov_deg: f32,
    prone_t: f32,
    look_pitch_deg: f32,
    weapon_id: String,
    weapon_kind: u8,
    attachments: [String; 5],
    render_spec: Option<WeaponRenderSpec>,
    pose: ViewmodelPose,
    scale_1p: f32,
    optic_mag: f32,
    optic_lens_radius_u: f32,
    visual_tip: [f32; 3],
    lens_motion: Vec2,
    recoil_eyebox: [f32; 3],
    local_sky_light: f32,
    local_block_light: f32,
    sun_shadow_01: f32,
    player_skin: Option<(String, std::sync::Arc<[u8]>, bool)>,
    customize_slot: Option<u8>,
    customize_blend_01: f32,
    customize_preview: Option<(u8, String)>,
    assets_root: PathBuf,
    config: Sector0RenderConfig,
}

impl Default for ExtractedViewmodel {
    fn default() -> Self {
        Self {
            range10_in: None,
            display: None,
            radio: None,
            bench: None,
            item: None,
            active: false,
            dt: 0.016,
            elapsed_s: 0.0,
            body_shoulders_cam: None,
            eye_world: glam::DVec3::ZERO,
            cam_rot: Quat::IDENTITY,
            has_camera: false,
            wall_dist_m: 2.5,
            base_world_fov_deg: 70.0,
            live_world_fov_deg: 70.0,
            prone_t: 0.0,
            look_pitch_deg: 0.0,
            weapon_id: String::new(),
            weapon_kind: 0,
            attachments: Default::default(),
            render_spec: None,
            pose: ViewmodelPose::default(),
            scale_1p: 1.28,
            optic_mag: 0.,
            optic_lens_radius_u: 0.,
            visual_tip: [0.; 3],
            lens_motion: Vec2::ZERO,
            recoil_eyebox: [0.; 3],
            local_sky_light: 1.0,
            local_block_light: 0.0,
            sun_shadow_01: 1.0,
            player_skin: None,
            customize_slot: None,
            customize_blend_01: 0.0,
            customize_preview: None,
            assets_root: PathBuf::from("assets"),
            config: Sector0RenderConfig::default(),
        }
    }
}

/// Follow local illumination over a small, frame-rate-independent interval.
/// Do not carry the old light across a teleport, a pause or a world change.
#[derive(Default)]
pub(super) struct EyeAdaptation(Option<(bevy::math::DVec3, Vec2)>);

impl EyeAdaptation {
    fn step(&mut self, p: bevy::math::DVec3, light: Vec2, dt: f32) -> Vec2 {
        let v = match self.0 {
            Some((last, v)) if p.distance_squared(last) < 4. && (0.0..0.25).contains(&dt) => {
                v.lerp(light, 1. - (-dt / 0.095).exp())
            }
            _ => light,
        };
        self.0 = Some((p, v));
        v
    }
}

/// Voxel lights live at block centres. Interpolate sky and block channels
/// separately before computing illumination. Missing neighbors at the edge
/// of a streamed section must not pull the sample towards darkness.
fn eye_light(eye: bevy::math::DVec3, sample: impl Fn(BlockPos) -> Option<u8>) -> Option<Vec2> {
    if !eye.is_finite() {
        return None;
    }
    let grid = eye - bevy::math::DVec3::splat(0.5);
    let cell = grid.floor();
    let t = (grid - cell).as_vec3();
    let first = cell.as_ivec3();
    let at = BlockPos::new(first.x, first.y, first.z);
    let mut total = Vec2::ZERO;
    let mut weight = 0.;
    for (dx, wx) in [(0, 1. - t.x), (1, t.x)] {
        for (dy, wy) in [(0, 1. - t.y), (1, t.y)] {
            for (dz, wz) in [(0, 1. - t.z), (1, t.z)] {
                let w = wx * wy * wz;
                if w > 0.
                    && let Some(b) = sample(at.offset(dx, dy, dz))
                {
                    total += Vec2::new(f32::from(b & 15), f32::from(b >> 4)) * w;
                    weight += w;
                }
            }
        }
    }
    (weight > 0.).then(|| total / (15. * weight))
}

/// Blends world daylight with the player's local voxel sky/block light so 1P hands and items
/// dim naturally inside dark rooms while preserving torchlight and interactive UI legibility.
#[must_use]
pub(crate) fn compute_viewmodel_light(
    daylight: f32,
    sky_light_01: f32,
    block_light_01: f32,
    ui_focus: bool,
) -> f32 {
    let day = if daylight.is_finite() {
        daylight.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let sky = if sky_light_01.is_finite() {
        sky_light_01.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let block = if block_light_01.is_finite() {
        block_light_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    // Match hdr_lighting.wgsl nonlinear sky^2 attenuation and block^1.7 torch falloff.
    let sky_term = day * (0.20 + 0.80 * sky * sky);
    let torch_term = block.powf(1.7) * 0.92;
    let combined = sky_term.max(torch_term);
    let floor = if ui_focus { 0.42 } else { 0.05 };
    combined.clamp(floor, 1.0)
}

/// Applies warm block-light coloration to 1P hands and weapons when voxel torchlight dominates
/// local sky illumination, keeping outdoor daylight and interactive UI neutral.
#[must_use]
pub(crate) fn compute_viewmodel_tint(
    daylight: f32,
    sky_light_01: f32,
    block_light_01: f32,
    ui_focus: bool,
) -> [f32; 3] {
    if ui_focus {
        return [1.0, 1.0, 1.0];
    }
    let day = if daylight.is_finite() {
        daylight.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let sky = if sky_light_01.is_finite() {
        sky_light_01.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let block = if block_light_01.is_finite() {
        block_light_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    // Fade weak spill continuously to neutral under open sky.
    let torch_term = (block.powf(1.7) * 0.92 - 0.012).max(0.);
    // The readability floor isn't incoming light. Count only sky reaching
    // this cell, so changing time outside a windowless room cannot cool it.
    let sky_term = day * sky * sky;
    let warm = (torch_term / (torch_term + sky_term * 0.68 + 0.06)).clamp(0.0, 1.0);
    [
        1.0 + 0.25 * warm,
        1.0 - 0.15 * warm,
        1.0 - 0.53 * warm,
    ]
}

/// Transforms the world sky light direction into camera view-space and computes the direct
/// sunlight specular weight (`[0.0, 1.0]`) gated by daylight and local voxel sky openness.
///
/// Indoors (`sky_light_01 -> 0`), direct sunlight specular drops to zero and the key vector
/// eases toward a soft overhead fill so roofed rooms never show blazing outdoor sun highlights.
#[must_use]
pub(crate) fn compute_viewmodel_sun_view(
    world_sun_dir: Option<Vec3>,
    cam_rot: Quat,
    has_camera: bool,
    daylight: f32,
    sky_light_01: f32,
    ui_focus: bool,
) -> (Vec3, f32) {
    let studio_dir = Vec3::new(0.35, 0.85, 0.40).normalize();
    if ui_focus {
        return (studio_dir, 0.48);
    }
    let day = if daylight.is_finite() {
        daylight.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let sky_open = if sky_light_01.is_finite() {
        sky_light_01.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let world_dir = world_sun_dir
        .filter(|v| v.is_finite() && v.length_squared() > 1e-6)
        .map(Vec3::normalize)
        .unwrap_or_else(|| super::shadow_pass::compute_sky_light_dir(None));
    let raw_view = if has_camera && cam_rot.is_finite() && cam_rot.length_squared() > 1e-6 {
        let inv_cam = cam_rot.normalize().inverse();
        (inv_cam * world_dir).normalize_or(studio_dir)
    } else if world_sun_dir.is_some() {
        world_dir
    } else {
        studio_dir
    };
    let sky_exposure = sky_open * sky_open;
    let outdoor_t = (sky_open / 0.35).clamp(0.0, 1.0);
    let outdoor_s = outdoor_t * outdoor_t * (3.0 - 2.0 * outdoor_t);
    let indoor_fill = Vec3::new(0.22, 0.88, 0.42).normalize();
    let sun_dir_view = indoor_fill.lerp(raw_view, outdoor_s).normalize_or(studio_dir);
    let sun_spec_weight = (sky_exposure * (0.08 + 0.92 * day)).clamp(0.0, 1.0);
    (sun_dir_view, sun_spec_weight)
}

/// Resolves the live view-space muzzle position and flash intensity `[x, y, z, intensity]`
/// from the posed weapon bone palette (`slot_muzzle` / `muzzle_point` / `muzzle` / `weapon_body`),
/// `visual_tip`, and active `muzzle_flash_01`.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub(crate) fn compute_viewmodel_muzzle_light(
    weapon_model: Mat4,
    weapon_baked: Option<&BakedGeoMesh>,
    bone_mats: &[Mat4; MAX_WEAPON_BONES],
    frame: Mat4,
    visual_tip: [f32; 3],
    units_per_meter: f32,
    muzzle_flash_01: f32,
    vm_gun_light: f32,
) -> [f32; 4] {
    let upm = if units_per_meter.is_finite() {
        units_per_meter.max(1.0)
    } else {
        32.0
    };
    let tip_m = if visual_tip.iter().all(|v| v.is_finite()) {
        Vec3::new(-visual_tip[0], visual_tip[1], visual_tip[2]) / upm
    } else {
        Vec3::ZERO
    };
    let has_tip = tip_m.length_squared() > 1e-4;
    let bone_order = if has_tip {
        ["slot_muzzle", "muzzle", "muzzle_point", "muzzle_tip"]
    } else {
        ["muzzle", "muzzle_point", "slot_muzzle", "muzzle_tip"]
    };
    let muzzle_bone = weapon_baked.and_then(|b| {
        bone_order.into_iter().find_map(|name| {
            let idx = *b.bone_by_name.get(name)?;
            let bone = b.bones.get(idx)?;
            Some((bone_mats[idx.min(MAX_WEAPON_BONES - 1)], bone.pivot_m))
        })
    });
    let muzzle_local = match muzzle_bone {
        Some((bm, pivot_m)) => bm.transform_point3(if has_tip { tip_m } else { pivot_m }),
        None => frame.transform_point3(if has_tip {
            tip_m
        } else {
            Vec3::new(0.0, 0.02, -0.55)
        }),
    };
    let raw_view = weapon_model.transform_point3(muzzle_local);
    let muzzle_view = if raw_view.is_finite() {
        raw_view
    } else {
        Vec3::new(0.08, -0.06, -0.55)
    };
    let flash_01 = if muzzle_flash_01.is_finite() {
        muzzle_flash_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let gun_light = if vm_gun_light.is_finite() {
        vm_gun_light.max(0.0)
    } else {
        0.0
    };
    let intensity = if flash_01 > 0.02 {
        flash_01.powf(0.75) * gun_light
    } else {
        0.0
    };
    [muzzle_view.x, muzzle_view.y, muzzle_view.z, intensity]
}

/// Computes signed optical scope eyebox motion from look sway, strafe/walk bob,
/// collision-limited lean (`eff_lean_01`), and dispersion/breathing sight wobble (`ads_wobble_01`).
#[must_use]
pub(crate) fn compute_scope_lens_motion(inf: &InfantryControlState) -> Vec2 {
    let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
    let lean = finite(inf.eff_lean_01).clamp(-1.0, 1.0);
    let wobble = finite(inf.ads_wobble_01).clamp(0.0, 1.0);
    let phase = finite(inf.breath_phase_s);
    let wobble_x = (phase * 1.45 + 0.55).sin() * wobble * 0.28;
    let wobble_y = (phase * 2.15 + 0.25).cos() * wobble * 0.22;
    let walk_phase = finite(inf.walk_bob_phase);
    let walk_str = finite(inf.walk_bob_strength).clamp(0.0, 2.0);
    Vec2::new(
        finite(inf.sway_lag_yaw_deg) * 0.65
            + finite(inf.strafe_lean_deg) * 0.17
            + walk_phase.sin() * walk_str * 0.33
            + lean * 0.34
            + wobble_x,
        finite(inf.sway_lag_pitch_deg) * 0.65
            + finite(inf.vertical_lag_m) * 19.0
            + (2.0 * walk_phase).cos() * walk_str * 0.22
            + lean.abs() * 0.08
            + wobble_y,
    )
}

#[derive(Resource, Default)]
pub(crate) struct ExtractedViewmodelRes(ExtractedViewmodel, pub(super) LiveScopeProjection);

impl ExtractedViewmodelRes {
    pub(super) fn owns_arms(&self) -> bool {
        self.0.active
    }

    pub(super) fn scope_params(&self) -> [f32; 4] {
        let ex = &self.0;
        if !ex.active || ex.optic_mag <= 1.5 || ex.pose.ads_t <= 0. {
            return [0.; 4];
        }
        if self.1.active && self.1.magnified && self.1.radius_h > 0.0 {
            return [
                self.1.radius_h,
                self.1.eyebox[0],
                self.1.eyebox[1],
                self.1.eyebox[2],
            ];
        }
        let ads_fade = ((ex.pose.ads_t - 0.66) / 0.20).clamp(0.0, 1.0);
        let ads_alpha = ads_fade * ads_fade * (3.0 - 2.0 * ads_fade);
        let ads_entry = (1.0 - ads_alpha).clamp(0.0, 1.0);
        let drift = (ex.lens_motion + Vec2::new(0.22, -0.30) * ads_entry).clamp_length_max(1.);
        [
            scope_radius(1., ex.optic_mag),
            drift.x,
            drift.y,
            drift.length().max(ads_entry * 0.88).clamp(0.0, 1.0),
        ]
    }

    pub(super) fn scope_center_params(&self) -> [f32; 4] {
        if self.1.active && self.1.magnified && self.1.radius_h > 0.0 {
            [
                self.1.center_uv[0],
                self.1.center_uv[1],
                self.1.ads_alpha,
                self.1.recoil_kick_01,
            ]
        } else {
            [0.5, 0.5, 0.0, 0.0]
        }
    }
}

struct BakedGpuMesh {
    bounds: crate::tactical::bench::Bounds,
    vb: wgpu::Buffer,
    ib: wgpu::Buffer,
    index_count: u32,
    tex_bg: wgpu::BindGroup,
    baked: Option<BakedGeoMesh>,
    contacts: Option<PalmContacts>,
    anims: WeaponAnimSet,
    range10: Option<std::sync::Arc<crate::infantry::range_asset::RangeMotionSet>>,
}

#[derive(Resource)]
struct ViewmodelGpuState {
    hdr_pipe: wgpu::RenderPipeline,
    flash_hdr_pipe: wgpu::RenderPipeline,
    backdrop_hdr_pipe: wgpu::RenderPipeline,
    off_pipe: Option<(
        wgpu::TextureFormat,
        wgpu::RenderPipeline,
        wgpu::RenderPipeline,
        wgpu::RenderPipeline,
    )>,
    shader: wgpu::ShaderModule,
    u_bgl: wgpu::BindGroupLayout,
    tex_bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    u_buf: wgpu::Buffer,
    bones_buf: wgpu::Buffer,
    depth_tex: wgpu::Texture,
    depth_view: wgpu::TextureView,
    depth_size: UVec2,
    meshes: HashMap<String, Option<BakedGpuMesh>>,
    arms_vb: wgpu::Buffer,
    arms_ib: wgpu::Buffer,
    arms_tex_bg: wgpu::BindGroup,
    player_skin_key: String,
    player_skin_bg: Option<wgpu::BindGroup>,
    flash_vb: wgpu::Buffer,
    flash_ib: wgpu::Buffer,
    flash_tex_bg: wgpu::BindGroup,
    flash_loaded_from_disk: bool,
    last_anim_key: Option<(String, ActiveWeaponClip)>,
    last_bones: [Mat4; MAX_WEAPON_BONES],
    blend_from_bones: [Mat4; MAX_WEAPON_BONES],
    blend_remaining_s: f32,
    blend_duration_s: f32,
}

pub struct Sector0ViewmodelPlugin;

/// Latest live animated 1P weapon muzzle `(world_pos, world_dir)` shared between RenderApp and MainWorld
/// so the tactical flashlight and laser beam track the actual rifle barrel instead of camera look.
#[derive(Resource, Clone, Default)]
pub struct LiveMuzzlePoseShare(
    pub std::sync::Arc<std::sync::RwLock<Option<(glam::DVec3, Vec3)>>>,
);

/// RenderApp resource holding the current frame's 1-frame tactical laser beam.
/// Extracted from `InfantryControlState::active_laser` and live-patched to the exact
/// posed 1P weapon tactical rail/muzzle socket before `run_vfx_pass` executes (0-frame lag).
#[derive(Resource, Clone, Debug, Default)]
pub struct ExtractedLaserBeam(pub Option<ActiveLaserBeam>);

static LIVE_LASER_BEAM: OnceLock<RwLock<Option<ActiveLaserBeam>>> = OnceLock::new();
static LIVE_MUZZLE_LOCAL: OnceLock<RwLock<Option<(Vec3, Vec3)>>> = OnceLock::new();

fn live_laser_beam_lock() -> &'static RwLock<Option<ActiveLaserBeam>> {
    LIVE_LASER_BEAM.get_or_init(|| RwLock::new(None))
}

fn publish_live_laser_beam(beam: Option<ActiveLaserBeam>) {
    if let Ok(mut guard) = live_laser_beam_lock().write() {
        *guard = beam;
    }
}

/// Latest live-patched 1-frame tactical laser beam (0-frame lag after `PrepareAssets`).
#[allow(dead_code)]
pub(crate) fn latest_live_laser_beam() -> Option<ActiveLaserBeam> {
    live_laser_beam_lock()
        .read()
        .ok()
        .and_then(|g| g.clone())
}

fn live_muzzle_local_lock() -> &'static RwLock<Option<(Vec3, Vec3)>> {
    LIVE_MUZZLE_LOCAL.get_or_init(|| RwLock::new(None))
}

fn publish_live_muzzle_local(local: Option<(Vec3, Vec3)>) {
    if let Ok(mut guard) = live_muzzle_local_lock().write() {
        *guard = local;
    }
}

/// Latest camera-space `(offset_m, view_dir)` of the live 1P weapon tactical rail / muzzle socket,
/// allowing `MainWorld` to transform the emitter by the current frame's `PlayerCamera` with zero flick lag.
pub(crate) fn latest_live_muzzle_local() -> Option<(Vec3, Vec3)> {
    live_muzzle_local_lock().read().ok().and_then(|g| *g)
}

/// Patches the 1-frame tactical laser beam origin onto the exact posed 1P weapon rail/muzzle socket.
pub(crate) fn patch_laser_to_live_muzzle(beam: &mut ActiveLaserBeam, world_pos: glam::DVec3) {
    if world_pos.is_finite() {
        beam.origin = world_pos.to_array();
    }
}

static CUSTOMIZE_RAIL_ANCHORS: OnceLock<RwLock<[Option<[f32; 2]>; 5]>> = OnceLock::new();

fn customize_rail_anchors_lock() -> &'static RwLock<[Option<[f32; 2]>; 5]> {
    CUSTOMIZE_RAIL_ANCHORS.get_or_init(|| RwLock::new([None; 5]))
}

fn publish_customize_rail_anchors(anchors: [Option<[f32; 2]>; 5]) {
    if let Ok(mut guard) = customize_rail_anchors_lock().write() {
        *guard = anchors;
    }
}

/// Latest exact 5 animated weapon rail bone projections in physical viewport pixels.
#[allow(dead_code)]
pub(crate) fn latest_customize_rail_anchors() -> [Option<[f32; 2]>; 5] {
    customize_rail_anchors_lock()
        .read()
        .map_or([None; 5], |g| *g)
}

impl Plugin for Sector0ViewmodelPlugin {
    fn build(&self, app: &mut App) {
        let share = LiveMuzzlePoseShare::default();
        app.insert_resource(share.clone());
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .insert_resource(share)
            .init_resource::<ExtractedViewmodelRes>()
            .init_resource::<ExtractedLaserBeam>()
            .add_systems(ExtractSchedule, extract_viewmodel_state)
            .add_systems(
                bevy::render::Render,
                patch_flashlight_to_live_muzzle
                    .in_set(bevy::render::RenderSystems::PrepareAssets),
            )
            .add_systems(
                Core3d,
                draw_viewmodel_1p
                    .in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward)
                    .after(draw_geo_forward_off)
                    .after(run_vfx_pass)
                    .after(super::geo_gbuffer::glazing::draw)
                    .before(run_post_chain)
                    .before(mcrs_minecraft_gui_render::draw_gui),
            );
    }
}

/// Evaluates the live 1P animated weapon muzzle / tactical light emitter before `prepare_light_cluster`
/// runs, patching the local player's flashlight spotlight with zero frame lag (Java `WeaponWorldRenderer` parity).
fn patch_flashlight_to_live_muzzle(
    extracted: Res<ExtractedViewmodelRes>,
    gpu: Option<Res<ViewmodelGpuState>>,
    mut lights: Option<ResMut<crate::render::light_cluster::ExtractedDynamicLights>>,
    share: Option<Res<LiveMuzzlePoseShare>>,
    mut extracted_laser: Option<ResMut<ExtractedLaserBeam>>,
    sky: Option<Res<ExtractedSky>>,
) {
    let ex = &extracted.0;
    let is_firearm = ex.active
        && ex.radio.is_none()
        && ex.bench.is_none()
        && ex.item.is_none()
        && ex.display.is_none()
        && !ex.weapon_id.is_empty();
    if !is_firearm || !ex.has_camera {
        if let Some(s) = share
            && let Ok(mut g) = s.0.write()
        {
            *g = None;
        }
        publish_live_muzzle_local(None);
        if let Some(ref mut laser_res) = extracted_laser {
            if let Some(ref mut beam) = laser_res.0
                && let Some(sky) = sky.as_deref()
            {
                let daylight = super::atmosphere::field_daylight(
                    sky.uniform.angles[0],
                    sky.uniform.sky_light[3],
                );
                let sky_l = ex.local_sky_light.clamp(0.0, 1.0);
                let blk_l = ex.local_block_light.clamp(0.0, 1.0);
                beam.ambient_light_01 =
                    (daylight * sky_l * sky_l).max(blk_l.powf(1.7) * 0.85).clamp(0.0, 1.0);
            }
            publish_live_laser_beam(laser_res.0.clone());
        } else {
            publish_live_laser_beam(None);
        }
        return;
    }

    let pose = ex.pose;
    let weapon_rot = Quat::from_euler(
        EulerRot::YXZ,
        pose.rot_deg.y.to_radians(),
        pose.rot_deg.x.to_radians(),
        pose.rot_deg.z.to_radians(),
    );
    let wkey = format!("weapons:{}", ex.weapon_id);
    let mesh = gpu
        .as_deref()
        .and_then(|gpu| gpu.meshes.get(&wkey))
        .and_then(Option::as_ref);
    let imported = ex
        .range10_in
        .zip(mesh.and_then(|m| m.range10.as_deref()))
        .map(|(input, motion)| (evaluate_imported(motion, input, ex.elapsed_s), input));
    let weapon_model = if let Some((ref eval, input)) = imported {
        imported_model(eval, input, pose)
    } else {
        let base =
            Mat4::from_scale_rotation_translation(Vec3::splat(ex.scale_1p), weapon_rot, pose.pos_m);
        mesh.and_then(|m| m.baked.as_ref()).map_or(base, |b| {
            safe_foreground(base, b, (1. - pose.ads_t * 4.).clamp(0., 1.))
        })
    };
    let upm = ex.render_spec.as_ref().map_or(32.0, |rs| {
        if rs.units_per_meter.is_finite() {
            rs.units_per_meter.max(1.0)
        } else {
            32.0
        }
    });
    let tip_m = if ex.visual_tip.iter().all(|v| v.is_finite()) {
        Vec3::new(-ex.visual_tip[0], ex.visual_tip[1], ex.visual_tip[2]) / upm
    } else {
        Vec3::ZERO
    };
    let front = gpu
        .as_deref()
        .and_then(|gpu| gpu.meshes.get(&format!("attach:{}", ex.attachments[3])))
        .and_then(Option::as_ref)
        .and_then(|g| g.baked.as_ref())
        .map_or(-0.06, |mesh| {
            mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::min)
        });
    let tac_bezel_offset = Vec3::Z * front;
    let tac_anchor_m = ex.render_spec.as_ref().and_then(|rs| {
        let a = rs.anchors.slot_tactical_side;
        (a.iter().all(|v| v.is_finite()) && Vec3::from_array(a).length_squared() > 1e-4)
            .then_some(Vec3::new(-a[0], a[1], a[2]) / upm + tac_bezel_offset)
    });
    let has_tactical = !ex.attachments[3].is_empty();

    let mut flash_local = tip_m;
    let (bone_mat, local_origin) = if let Some(gpu) = gpu.as_deref()
        && let Some(Some(wmesh)) = gpu.meshes.get(&wkey)
        && let Some(ref baked) = wmesh.baked
    {
        let mut bone_mats = imported.as_ref().map_or_else(
            || evaluate_weapon_bones(baked, &wmesh.anims, pose.anim),
            |(eval, _)| eval.bone_mats,
        );
        if pose.eye_lock > 0. {
            stabilize_view_frame(&mut bone_mats, baked, pose.eye_lock);
        }
        if gpu.blend_remaining_s > 0.0
            && gpu.last_anim_key.as_ref().is_some_and(|(k, _)| k == &wkey)
        {
            let u =
                1.0 - (gpu.blend_remaining_s / gpu.blend_duration_s.max(0.001)).clamp(0.0, 1.0);
            let s = u * u * (3.0 - 2.0 * u);
            for i in 0..MAX_WEAPON_BONES {
                bone_mats[i] = lerp_mat4_trs(gpu.blend_from_bones[i], bone_mats[i], s);
            }
        }
        let body_idx = baked
            .bone_by_name
            .get("weapon_body")
            .copied()
            .unwrap_or(0)
            .min(MAX_WEAPON_BONES - 1);
        let socket = baked
            .bone_by_name
            .get("slot_muzzle")
            .and_then(|&idx| bone_mats.get(idx))
            .copied()
            .unwrap_or(bone_mats[body_idx]);
        flash_local = socket.transform_point3(tip_m);
        if has_tactical
            && let Some(&tac_idx) = baked.bone_by_name.get("slot_tactical_side")
            && let Some(tac_bone) = baked.bones.get(tac_idx)
        {
            (
                bone_mats[tac_idx.min(MAX_WEAPON_BONES - 1)],
                tac_bone.pivot_m + tac_bezel_offset,
            )
        } else if has_tactical && let Some(tac_m) = tac_anchor_m {
            (bone_mats[body_idx], tac_m)
        } else if let Some(&muz_idx) = baked.bone_by_name.get("slot_muzzle") {
            let m = bone_mats[muz_idx.min(MAX_WEAPON_BONES - 1)];
            let p = if tip_m.length_squared() > 1e-4 {
                tip_m
            } else {
                baked.bones.get(muz_idx).map_or(Vec3::ZERO, |b| b.pivot_m)
            };
            (m, p)
        } else {
            (bone_mats[body_idx], tip_m)
        }
    } else if has_tactical && let Some(tac_m) = tac_anchor_m {
        (Mat4::IDENTITY, tac_m)
    } else {
        (Mat4::IDENTITY, tip_m)
    };

    let xform = weapon_model * bone_mat;
    let raw_view_pt = xform.transform_point3(local_origin);
    let view_pt = if raw_view_pt.is_finite() {
        raw_view_pt
    } else {
        Vec3::new(0.08, -0.06, -0.40)
    };
    let fov = viewmodel_degrees(pose.ads_t, 0., ex.optic_mag > 1.5);
    let cam_local_offset = project_foreground(view_pt, ex.live_world_fov_deg, fov, ex.wall_dist_m);
    let flash_offset = project_foreground(
        weapon_model.transform_point3(flash_local),
        ex.live_world_fov_deg,
        fov,
        ex.wall_dist_m,
    );
    let view_dir = xform
        .transform_vector3(Vec3::NEG_Z)
        .normalize_or(Vec3::NEG_Z);
    let world_offset = ex.cam_rot * cam_local_offset;
    let cam_fwd = (ex.cam_rot * Vec3::NEG_Z).normalize_or(Vec3::NEG_Z);
    let raw_world_dir = ex.cam_rot * view_dir;
    let world_dir = if raw_world_dir.is_finite() && raw_world_dir.length_squared() > 1e-4 {
        raw_world_dir.normalize_or(cam_fwd)
    } else {
        cam_fwd
    };
    let world_pos = ex.eye_world + world_offset.as_dvec3();

    if world_pos.is_finite() && world_dir.is_finite() {
        publish_live_muzzle_local(Some((cam_local_offset, view_dir)));
        if let Some(ref mut extracted_lights) = lights {
            for light in &mut extracted_lights.raw_lights {
                if light.exclude_caster_id == crate::infantry::state::LOCAL_PLAYER_CASTER_ID {
                    light.pos_world = world_pos.to_array();
                    light.dir = world_dir.to_array();
                }
            }
        }
        if let Some(s) = share
            && let Ok(mut g) = s.0.write()
        {
            let flash = ex.eye_world + (ex.cam_rot * flash_offset).as_dvec3();
            *g = flash.is_finite().then_some((flash, world_dir));
        }
        if let Some(ref mut laser_res) = extracted_laser {
            if let Some(ref mut beam) = laser_res.0 {
                patch_laser_to_live_muzzle(beam, world_pos);
                if let Some(sky) = sky.as_deref() {
                    let daylight = super::atmosphere::field_daylight(
                        sky.uniform.angles[0],
                        sky.uniform.sky_light[3],
                    );
                    let sky_l = ex.local_sky_light.clamp(0.0, 1.0);
                    let blk_l = ex.local_block_light.clamp(0.0, 1.0);
                    beam.ambient_light_01 =
                        (daylight * sky_l * sky_l).max(blk_l.powf(1.7) * 0.85).clamp(0.0, 1.0);
                }
            }
            publish_live_laser_beam(laser_res.0.clone());
        } else {
            publish_live_laser_beam(None);
        }
    } else {
        publish_live_muzzle_local(None);
        publish_live_laser_beam(extracted_laser.as_deref().and_then(|l| l.0.clone()));
    }
}

#[cfg(test)]
#[test]
fn presentation_interrupt_draw_retraces_only_visible_part() {
    let mut frame = ExtractedViewmodel {
        range10_in: Some(Range1PInput {
            draw_elapsed_s: 0.23,
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut stow = StowPose::new(&frame);
    assert!(stow.advance(&mut frame, 0.01, 0.5, Some(0.25)));
    assert!((frame.range10_in.unwrap().draw_elapsed_s - 0.115).abs() < 0.0001);
}

#[cfg(test)]
#[test]
fn planted_contact_is_invariant_under_pitch_and_recoil() {
    use crate::infantry::range_asset::{Live, RangeEvalInput, load_range10_weapon};
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    for id in ["s0_pkm", "s0_m249", "s0_m240b", "s0_sv98"] {
        let w = load_range10_weapon(&root, id).unwrap();
        let m = w.motion;
        let support = sector0_protocol::messages::BODY_ACTION_BIPOD_REST;
        let live = Live {
            support,
            progress: 1.,
            ..Default::default()
        };
        let eval = m.live(
            RangeEvalInput {
                ads: 1.,
                ..Default::default()
            },
            None,
            live,
        );
        let contact = Vec3::new(
            0.352,
            m.support_height().unwrap(),
            -sector0_protocol::arsenal::bipod_reach(id).unwrap(),
        );
        let local = eval.weapon_body_mat().inverse().transform_point3(contact);
        let mut ctrl = InfantryControlState::default();
        ctrl.bipod.action = support;
        ctrl.bipod.progress = 1.;
        let cat = ClientWeaponCatalog::load_from_assets(&root);
        let mut input = build_range10_1p_input(id, "", 0, &ctrl, &cat);
        input.live = live;
        let model = |i| imported_model(&eval, i, ViewmodelPose::default());
        let original = model(input);
        input.delta_pos_m = Vec3::new(0.023, 0.041, 0.065);
        input.delta_rot_deg = Vec3::new(4.5, 2., -3.);
        let shifted = model(input);
        let p0 = original.transform_point3(local);
        let p1 = shifted.transform_point3(local);
        // Bipod legs stay grounded vertically/laterally while allowing axial rearward shoulder kick (+Z).
        assert!(
            (p1.x - p0.x).abs() < 0.015 && (p1.y - p0.y).abs() < 0.015 && p1.z > p0.z + 0.02,
            "{id}: p0={p0:?} p1={p1:?}"
        );
        assert!(!original.abs_diff_eq(shifted, 0.001));
    }
}

#[cfg(test)]
#[test]
fn planted_sight_projects_onto_same_world_point_while_panning() {
    use sector0_protocol::arsenal::BipodState;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let cat = ClientWeaponCatalog::load_from_assets(&root);
    for id in ["s0_pkm", "s0_m249", "s0_m240b", "s0_rpk74", "s0_sv98", "s0_m82", "s0_m24", "svds", "awm_338"] {
        let mut ctrl = InfantryControlState::default();
        ctrl.bipod = BipodState::deploy([0.55, 64., 0.5], 0.);
        ctrl.bipod.advance(id, 5.);
        let planted = Vec3::from_array(ctrl.bipod.foot_center(id).unwrap().map(|x| x as f32));
        for (ads, world_fov) in [(0., 70.), (0., 90.), (0.5, 65.), (1., 56.), (1., 21.), (1., 11.2)] {
            ctrl.ads_progress_01 = ads;
            ctrl.viewmodel_pose.ads_t = ads;
            let (offset, weight) = planted_sight(&cat, &ctrl, id, "", 0, world_fov).unwrap();
            assert!(offset.is_finite() && weight == 1. && offset.z < -0.25, "{id} {offset:?}");
            for (yaw, pitch) in [(0., 0.), (20., -16.), (-20., 16.)] {
                let rot = Quat::from_array(crate::vehicle::camera::mc_orientation(yaw, pitch, 0.).to_array());
                let eye = planted - rot * offset;
                // Camera eye must stay strictly above the ledge top (y = 65.0) across all FOVs & ±16° pitch!
                assert!(
                    eye.y >= planted.y + 0.075 && eye.y <= planted.y + 1.15,
                    "{id} ads={ads} fov={world_fov} pitch={pitch} eye={eye:?} planted={planted:?}"
                );
            }
        }
    }
}

pub(super) struct StowPose {
    initial: ViewmodelPose,
    initial_focus: f32,
    initial_draw_s: f32,
    phase: f32,
}

impl StowPose {
    fn new(frame: &ExtractedViewmodel) -> Self {
        Self {
            initial: frame.pose,
            initial_focus: frame.range10_in.map_or(0.0, |input| input.ads_01),
            initial_draw_s: frame.range10_in.map_or(0., |i| i.draw_elapsed_s),
            phase: 0.0,
        }
    }

    fn advance(
        &mut self,
        frame: &mut ExtractedViewmodel,
        dt: f32,
        duration_s: f32,
        remaining_s: Option<f32>,
    ) -> bool {
        // On slot changes the incoming draw owns the deadline. With empty
        // hands there is no competing draw, so play the whole authored clip.
        let duration_s = duration_s.max(0.01);
        let next = match remaining_s {
            Some(left) => 1.0 - left / duration_s,
            None => self.phase + dt / duration_s,
        };
        let t = self.phase.max(next).min(1.0);
        self.phase = t;
        if t >= 1.0 {
            return false;
        }
        let pose = &mut frame.pose;
        *pose = self.initial;
        pose.check_elapsed = self.initial.check_elapsed.map(|e| {
            crate::infantry::mag_inspect::travel(Some(e))
                * (1. - crate::infantry::traversal::smooth(t / 0.45))
        });
        pose.muzzle_flash_01 = 0.0;
        pose.ads_t = self.initial.ads_t * (1.0 - t);
        if let Some(input) = &mut frame.range10_in {
            if input.hand_return.is_none() {
                use crate::infantry::state::{HandReturn, ReturnPose};
                let from = if let Some(t) = input.live.check.take() {
                    Some(ReturnPose::Check(t))
                } else if input.reload_progress_01 > 0. {
                    Some(ReturnPose::Reload {
                        phase: input.reload_progress_01,
                        empty: input.reload_is_empty,
                        stage: input.live.reload,
                    })
                } else {
                    input.inspect_elapsed_s.map(ReturnPose::Inspect)
                };
                input.hand_return = from.map(|from| HandReturn { from, age: 0. });
            }
            if let Some(release) = &mut input.hand_return {
                release.age = (release.age + dt).max(0.145 * t);
            }
            input.holster_t = Some(t);
            input.draw_elapsed_s = self.initial_draw_s * (1. - t);
            input.ads_01 = self.initial_focus * (1.0 - t);
            input.live.support = 0;
            input.live.reload = 0;
            input.fire_anim_s = 5.0;
            pose.anim.clip = ActiveWeaponClip::PutAway;
            pose.anim.time_s = duration_s * t;
        } else {
            pose.pos_m += Vec3::new(0.05, -0.46, -0.07) * t * t;
            pose.rot_deg += Vec3::new(-29., -8., 12.) * t * t;
            if self.initial.reload_dip_01 == 0.0 {
                pose.anim.clip = ActiveWeaponClip::PutAway;
                pose.anim.time_s = 0.38 * t;
            }
        }
        true
    }
}

#[cfg(test)]
#[test]
fn weapon_handoff_1p_extract_cannot_stow_the_next_packets_mesh() {
    use crate::infantry::control::advance_weapon_handoff;
    use crate::protocol_bridge::Sector0ClientWorldState;
    use sector0_protocol::{ServerMessage, messages::WeaponStateSyncMsg};
    let mut render = World::new();
    let mut main = MainWorld::default();
    let mut packet = WeaponStateSyncMsg {
        weapon_id: "ak12_2023".into(),
        chamber_ammo_id: 1,
        mag_id: "original".into(),
        mag_count: 21,
        mag_cap: 30,
        fire_mode: 1,
        tactical_mode: 0,
        bolt_locked_open: false,
        heat_q: 0,
        reload_state: 0,
        reload_remaining_ms: 0,
        equipped_attachments: Default::default(),
        reject_reason: 0,
    };
    let catalog =
        ClientWeaponCatalog::load_from_assets(&crate::vehicle::catalog::default_assets_root());
    let duration = empty_stow_duration_s(&catalog, &packet.weapon_id);
    main.insert_resource(catalog);
    main.init_resource::<InfantryControlState>();
    main.init_resource::<Sector0ClientWorldState>();
    render.insert_resource(main);
    render.init_resource::<ExtractedViewmodelRes>();
    render.init_resource::<ExtractedLaserBeam>();
    let mut schedule = Schedule::default();
    schedule.add_systems(extract_viewmodel_state);
    let sync = |render: &mut World, packet: &WeaponStateSyncMsg| {
        render.resource_mut::<MainWorld>()
            .resource_mut::<Sector0ClientWorldState>()
            .apply_server_message(&ServerMessage::WeaponStateSync(packet.clone()));
    };
    let tick = |render: &mut World, slot, dt| {
        render.resource_mut::<MainWorld>().resource_scope(
            |main, mut inf: Mut<InfantryControlState>| {
                let ws = main.resource::<Sector0ClientWorldState>().local_weapon.as_ref();
                advance_weapon_handoff(
                    &mut inf, main.resource::<ClientWeaponCatalog>(), ws,
                    Some(slot), ws.map(|w| w.weapon_id.as_str()), dt,
                );
            },
        );
    };
    sync(&mut render, &packet);
    tick(&mut render, 0, 0.);
    tick(&mut render, 0, 3.);
    schedule.run(&mut render);
    packet.weapon_id = "s0_m82".into();
    packet.mag_id = "incoming".into();
    sync(&mut render, &packet);
    // The following extraction can happen before the next controller tick.
    for step in [None, Some(0.), Some(duration * 0.97)] {
        if let Some(dt) = step {
            tick(&mut render, 1, dt);
        }
        schedule.run(&mut render);
        let frame = &render.resource::<ExtractedViewmodelRes>().0;
        assert_eq!(frame.weapon_id, "ak12_2023");
        assert_eq!(frame.attachments[4], "original");
        assert_eq!(frame.range10_in.unwrap().holster_t.is_some(), step.is_some());
    }
    tick(&mut render, 1, duration * 0.04);
    schedule.run(&mut render);
    let frame = &render.resource::<ExtractedViewmodelRes>().0;
    assert_eq!(frame.weapon_id, "s0_m82");
    assert_eq!(frame.attachments[4], "incoming");
    assert_eq!(frame.range10_in.unwrap().draw_elapsed_s, 0.);
    assert!(frame.range10_in.unwrap().holster_t.is_none());
}

#[cfg(test)]
#[test]
fn presentation_clock_stow_preserves_initial_weights_until_draw_starts() {
    for fps in [30, 60, 120] {
        let mut frame = ExtractedViewmodel {
            range10_in: Some(Range1PInput {
                ads_01: 0.75,
                ..Default::default()
            }),
            ..Default::default()
        };
        frame.pose.ads_t = 0.84375;
        let mut stow = StowPose::new(&frame);
        let dt = 1.0 / fps as f32;
        for i in 0..=fps / 10 {
            let remaining = 0.2 - i as f32 * dt;
            assert!(stow.advance(&mut frame, dt, 0.2, Some(remaining)));
        }
        let input = frame.range10_in.unwrap();
        assert!((input.holster_t.unwrap() - 0.5).abs() < 1e-5);
        assert!((input.ads_01 - 0.375).abs() < 1e-5);
        assert!((frame.pose.ads_t - 0.421875).abs() < 1e-5);
        // The very first frame of the incoming draw must be visible.
        assert!(!stow.advance(&mut frame, dt, 0.2, Some(0.0)));
    }
}

#[cfg(test)]
#[test]
fn presentation_clock_stow_to_empty_keeps_the_full_clip() {
    let mut frame = ExtractedViewmodel {
        range10_in: Some(Range1PInput::default()),
        ..Default::default()
    };
    let mut stow = StowPose::new(&frame);
    for _ in 0..5 {
        assert!(stow.advance(&mut frame, 0.08, 0.8, None));
    }
    assert!((frame.range10_in.unwrap().holster_t.unwrap() - 0.5).abs() < 1e-5);
    // A new item selected in the middle of stow takes over immediately.
    assert!(!stow.advance(&mut frame, 0.08, 0.19, Some(0.0)));
}

pub(super) fn extract_viewmodel_state(
    main: Res<MainWorld>,
    mode: Extract<Query<&PlayerGameMode, With<Player>>>,
    cam_tf: Extract<Query<&Transform, With<PlayerCamera>>>,
    sky: Option<Res<ExtractedSky>>,
    mut out: ResMut<ExtractedViewmodelRes>,
    mut laser_out: ResMut<ExtractedLaserBeam>,
    mut stow: Local<Option<StowPose>>,
    mut carry: Local<crate::tactical::presentation::Operator>,
    mut adaptation: Local<EyeAdaptation>,
    mut smooth_sun_shadow: Local<Option<f32>>,
) {
    laser_out.0 = None;
    let mut ex = ExtractedViewmodel::default();
    let frame_dt = main
        .get_resource::<Time>()
        .map_or(0.016, |t| t.delta_secs().clamp(0.0, 0.1));
    ex.dt = frame_dt;
    ex.elapsed_s = main.get_resource::<Time>().map_or(0.0, Time::elapsed_secs);
    if let Some(root) = main.get_resource::<Sector0AssetsRoot>() {
        ex.assets_root = root.0.clone();
    }
    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        ex.config = *cfg;
    }
    if let Some(fov) = main.get_resource::<FovOptions>() {
        ex.base_world_fov_deg = f32::from(fov.fov).clamp(30.0, 110.0);
    }
    let body_owns_arms = main
        .get_resource::<super::geo_gbuffer::local::Body>()
        .is_some_and(super::geo_gbuffer::local::Body::owns_action_arms);
    let swallow_active = main
        .get_resource::<super::geo_gbuffer::swallow::demo::SwallowDemoState>()
        .is_some_and(super::geo_gbuffer::swallow::demo::SwallowDemoState::is_active);
    if let Some(origin) = main.get_resource::<CameraOrigin>()
        && let Ok(tf) = cam_tf.single()
    {
        let eye_bevy = origin.section.as_dvec3() * 16.0 + origin.offset.as_dvec3();
        let eye_world = glam::DVec3::from_array(eye_bevy.to_array());
        let cam_rot = Quat::from_xyzw(tf.rotation.x, tf.rotation.y, tf.rotation.z, tf.rotation.w);
        ex.eye_world = eye_world;
        ex.cam_rot = cam_rot;
        ex.has_camera = eye_world.is_finite() && cam_rot.is_finite();
        let fwd = (cam_rot * Vec3::NEG_Z).normalize_or(Vec3::NEG_Z);
        ex.look_pitch_deg = (-fwd.y.clamp(-1.0, 1.0).asin()).to_degrees();
        if ex.has_camera
            && let (Some(columns), Some(blocks)) = (
                main.get_resource::<ColumnStore>(),
                main.get_resource::<Blocks>(),
            )
        {
            if let Some(hit) = raycast_solid_voxels(eye_world, fwd, 2.5, columns, blocks) {
                let d = eye_world.distance(hit) as f32;
                if d.is_finite() {
                    ex.wall_dist_m = d.clamp(0.0, 2.5);
                }
            }
            // 3-point voxel sun-occlusion probe so walking under roofs/overhangs/building shadows
            // drops the 1P weapon & hands cleanly into cool shadow matching the deferred world.
            let sun_dir = super::shadow_pass::compute_sky_light_dir(sky.as_deref());
            let up_v = (cam_rot * Vec3::Y).normalize_or(Vec3::Y);
            let probes = [
                eye_world + fwd.as_dvec3() * 0.25,
                eye_world + fwd.as_dvec3() * 0.45 + up_v.as_dvec3() * 0.06,
                eye_world + fwd.as_dvec3() * 0.15 - up_v.as_dvec3() * 0.14,
            ];
            let mut lit_count = 0.0_f32;
            for p in probes {
                if raycast_solid_voxels(p + sun_dir.as_dvec3() * 0.18, sun_dir, 48.0, columns, blocks)
                    .is_none()
                {
                    lit_count += 1.0;
                }
            }
            let raw_shadow = lit_count / 3.0;
            let alpha = 1.0 - (-frame_dt * 14.0).exp();
            let next_sh = smooth_sun_shadow
                .map_or(raw_shadow, |prev| prev + (raw_shadow - prev) * alpha);
            *smooth_sun_shadow = Some(next_sh);
            ex.sun_shadow_01 = next_sh.clamp(0.0, 1.0);
        } else if let Some(prev) = *smooth_sun_shadow {
            ex.sun_shadow_01 = prev.clamp(0.0, 1.0);
        }
        if let Some(body) = main.get_resource::<super::geo_gbuffer::local::Body>() {
            ex.body_shoulders_cam = body.first_person_shoulders_cam(eye_world, cam_rot);
        }
    }
    if let Some(body) = main.get_resource::<super::geo_gbuffer::local::Body>() {
        ex.player_skin = body.current_skin();
    }
    if let Some(gear) = main.get_resource::<crate::tactical::gear_ui::GearUiState>()
        && gear.active_panel == crate::tactical::gear_ui::GearPanelKind::WeaponCustomize
    {
        ex.customize_slot = Some(gear.customize_slot);
    }
    if let (Some(columns), Some(origin)) = (
        main.get_resource::<ColumnStore>(),
        main.get_resource::<CameraOrigin>(),
    ) {
        let eye = origin.section.as_dvec3() * 16.0 + origin.offset.as_dvec3();
        let blocks = main.get_resource::<Blocks>();
        let sample = |bp| {
            let b = columns.light(bp).ok()?;
            // A full wall has no air sample. Counting it as black makes the
            // hands suddenly go dark when the camera approaches the wall.
            if b == 0
                && let Some(states) = blocks
                && states
                    .state(columns.block(bp).ok()?)
                    .flags
                    .contains(BlockStateFlags::IS_SOLID_RENDER)
            {
                return None;
            }
            Some(b)
        };
        if let Some(target) = eye_light(eye, sample) {
            let dt = main.get_resource::<Time>().map_or(1., Time::delta_secs);
            let light = adaptation.step(eye, target, dt);
            ex.local_sky_light = light.x;
            ex.local_block_light = light.y;
        } else if let Some((_, prev)) = adaptation.0 {
            // Preserve last valid indoor/outdoor eye sample across doorway/chunk edges instead of flashing to 1.0.
            ex.local_sky_light = prev.x;
            ex.local_block_light = prev.y;
        }
    } else if let Some((_, prev)) = adaptation.0 {
        ex.local_sky_light = prev.x;
        ex.local_block_light = prev.y;
    }
    if let Some(atm) = main.get_resource::<super::atmosphere::Sector0AtmosphereState>() {
        // Attenuate outdoor sky light under heavy cloud cover & precipitation so held weapons match the world.
        let rain_dim =
            1.0 - 0.30 * atm.rain_level.clamp(0.0, 1.0) - 0.12 * atm.thunder_level.clamp(0.0, 1.0);
        ex.local_sky_light = (ex.local_sky_light * rain_dim.clamp(0.45, 1.0)).clamp(0.0, 1.0);
    }
    if let Some(pose) = main
        .get_resource::<crate::tactical::radio_ew::RadioEwState>()
        .and_then(|radio| radio.inspection_pose())
    {
        *stow = None;
        *carry = Default::default();
        ex.active = true;
        ex.weapon_id = "tactical_radio".to_owned();
        ex.radio = Some(pose);
        out.0 = ex;
        return;
    }
    if let Some(view) = main
        .get_resource::<crate::tactical::gear_ui::GearUiState>()
        .and_then(|g| g.bench)
    {
        *stow = None;
        *carry = Default::default();
        ex.active = true;
        ex.weapon_id = view.id.to_owned();
        ex.bench = Some(view);
        out.0 = ex;
        return;
    }
    let seated = main
        .get_resource::<VehicleControlState>()
        .is_some_and(VehicleControlState::is_seated);
    let tactical_cam_active = main
        .get_resource::<UavControlState>()
        .is_some_and(|uav| uav.tablet_open || uav.is_live_feed())
        || main
            .get_resource::<ArtilleryMapState>()
            .is_some_and(|a| a.open);
    let first_person = main
        .get_resource::<CameraMode>()
        .is_none_or(|m| *m == CameraMode::FirstPerson);
    let spectator = mode.single().is_ok_and(|m| m.0 == GameMode::Spectator);
    if !(seated || tactical_cam_active || spectator || swallow_active) {
        laser_out.0 = main
            .get_resource::<InfantryControlState>()
            .and_then(|inf| inf.active_laser.clone());
    }
    if seated || tactical_cam_active || !first_person || spectator || body_owns_arms || swallow_active
    {
        *stow = None;
        *carry = Default::default();
        out.0 = ex;
        return;
    }
    let (Some(inf), Some(cat)) = (
        main.get_resource::<InfantryControlState>(),
        main.get_resource::<ClientWeaponCatalog>(),
    ) else {
        out.0 = ex;
        return;
    };
    ex.prone_t = main
        .get_resource::<super::geo_gbuffer::local::Body>()
        .and_then(super::geo_gbuffer::local::Body::first_person_prone)
        .unwrap_or_else(|| f32::from(inf.stance == sector0_weapons::PlayerStance::Prone));
    ex.customize_blend_01 = if inf.customize_blend_01.is_finite() {
        inf.customize_blend_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    ex.customize_preview = inf.customize_preview.clone();
    if ex.customize_slot.is_none() && inf.customize_open {
        ex.customize_slot = Some(inf.customize_slot);
    }
    let current = inf.displayed_weapon.as_ref();
    let uav_state = main.get_resource::<UavControlState>();
    let puma_u = uav_state.map_or(0.0, UavControlState::puma_launch_progress_01);
    let resting_desired = uav_state
        .and_then(|u| u.held_display)
        .or_else(|| {
            // Server consumes a 1-count grenade stack as soon as cooking starts (LMB+RMB) or on
            // throw release; keep rendering from `inf.grenade_held_id` so the live grenade never vanishes!
            if inf.grenade_pin_pulled || inf.grenade_cooking || inf.grenade_throw_anim_s > 0.0 {
                inf.grenade_held_id
                    .as_deref()
                    .and_then(crate::tactical::presentation::Device::for_id)
            } else {
                None
            }
        });
    let desired = if puma_u > 0.0 {
        Some(crate::tactical::presentation::Device::Puma)
    } else {
        resting_desired
    };
    carry.advance_carrier(desired, None, frame_dt);
    carry.sync_puma_launch(puma_u, resting_desired);
    if let Some((_, progress)) = uav_state.and_then(|u| u.camera_press) {
        carry.press = progress;
    }
    carry.grenade_pin = inf.grenade_pin_pulled;
    carry.grenade_cook = inf.grenade_cooking;
    carry.grenade_underhand = inf.grenade_underhand;
    carry.grenade_throw =
        (inf.grenade_throw_anim_s / crate::tactical::presentation::GRENADE_THROW_DURATION_S)
            .clamp(0.0, 1.0);
    carry.grenade_cook_t = inf.grenade_cook_elapsed_s;
    carry.advance_grenade_blends(frame_dt);
    if let Some(device) = carry.held
        && inf.using.is_none_or(|u| !u.accepted)
        && inf.parkour.is_none()
    {
        *stow = None;
        ex.active = true;
        ex.weapon_id = device.id().to_owned();
        let time = main.get_resource::<Time>().map_or(0., |t| t.elapsed_secs());
        let motion = crate::tactical::presentation::HandMotion {
            walk_phase: inf.walk_bob_phase,
            walk_strength: inf.walk_bob_strength.clamp(0., 1.),
            sprint: inf.sprint_blend_01.clamp(0., 1.),
            sway_yaw_deg: inf.sway_lag_yaw_deg,
            sway_pitch_deg: inf.sway_lag_pitch_deg,
            strafe_lean_deg: inf.strafe_lean_deg,
            vertical_lag_m: inf.vertical_lag_m,
            landing_dip_m: inf.landing_dip_m,
        };
        ex.display = Some((device, time, motion, *carry));
        laser_out.0 = None;
        out.0 = ex;
        return;
    }
    if let Some(using) = inf.using.filter(|u| u.accepted) {
        *stow = None;
        ex.active = true;
        ex.weapon_id = using.kind.id().to_owned();
        ex.item = Some(using);
        ex.pose.anim = using.playback();
        laser_out.0 = None;
        out.0 = ex;
        return;
    }
    if out.0.active
        && out.0.bench.is_none()
        && out.0.radio.is_none()
        && out.0.display.is_none()
        && out.0.item.is_none()
        // Two different slots may contain the same model. The slot timer
        // still needs to finish before the next draw starts at phase zero.
        && inf.stow_remaining_s > 0.0
        && current.is_some_and(|ws| ws.weapon_id == out.0.weapon_id)
    {
        // The controller, shadow caster and observer use the outgoing item's
        // full clip, independent of the speed or identity of the next slot.
        let stow_dur = empty_stow_duration_s(&cat, &out.0.weapon_id);
        let remaining_s = Some(inf.stow_remaining_s);
        let transition = stow.get_or_insert_with(|| StowPose::new(&out.0));
        if transition.advance(&mut out.0, frame_dt, stow_dur, remaining_s) {
            laser_out.0 = None;
            // Only retain the outgoing item. Keep its arm anchors and the
            // presentation clock live if the player looks down during stow.
            out.0.dt = ex.dt;
            out.0.elapsed_s = ex.elapsed_s;
            out.0.body_shoulders_cam = ex.body_shoulders_cam;
            out.0.look_pitch_deg = ex.look_pitch_deg;
            out.0.prone_t = ex.prone_t;
            out.0.base_world_fov_deg = ex.base_world_fov_deg;
            out.0.live_world_fov_deg = inf.active_fov_deg.clamp(8., 120.);
            if let Some(input) = &mut out.0.range10_in {
                input.walk_phase = inf.walk_bob_phase;
                input.motion_01 = inf.walk_bob_strength.clamp(0., 1.);
                input.sprint_01 = inf.carry_sprint.clamp(0., 1.);
            }
            return;
        }
    }
    *stow = None;
    if let Some(ws) = current
        && !ws.weapon_id.is_empty()
    {
        ex.active = true;
        ex.live_world_fov_deg = inf.active_fov_deg.clamp(8.0, 120.0);
        ex.weapon_id = ws.weapon_id.clone();
        ex.weapon_kind = if cat.is_shotgun(&ws.weapon_id) {
            6
        } else {
            super::vfx_pass::gunfire::weapon_kind_from_id(&ws.weapon_id)
        };
        ex.attachments = ws.equipped_attachments.clone();
        if ex.attachments[0].is_empty() {
            ex.attachments[0] = cat.view_optic(&ws.weapon_id, "").to_owned();
        }
        let optic_def = cat.attachment_def(&ex.attachments[0]);
        ex.optic_mag = optic_def.map_or(0., |a| a.magnification);
        ex.optic_lens_radius_u = optic_def.map_or(0., |a| a.ocular_lens_radius_u);
        ex.lens_motion = compute_scope_lens_motion(inf);
        ex.recoil_eyebox = [
            inf.recoil.spring_yaw_deg * 0.45 + inf.recoil.spring_roll_deg * 0.30,
            inf.recoil.spring_pitch_deg.max(0.0),
            inf.recoil.spring_z_m.clamp(0.0, 0.105),
        ];
        if !ws.mag_id.is_empty() && inf.qa.weapon_override.is_none() {
            ex.attachments[4].clone_from(&ws.mag_id);
        }
        if let Some((slot, ref att_id)) = ex.customize_preview
            && usize::from(slot) < ex.attachments.len()
        {
            ex.attachments[usize::from(slot)] = att_id.clone();
        }
        ex.render_spec = cat.render_spec(&ws.weapon_id).cloned();
        if let Some(spec) = &ex.render_spec {
            ex.visual_tip = cat.visual_tip(spec, &ex.attachments[1]);
        }
        ex.pose = inf.viewmodel_pose;
        ex.scale_1p = if cat.imported_motion.contains_key(&ws.weapon_id) {
            1.0
        } else {
            weapon_1p_scale(&ws.weapon_id, cat)
        };
        if cat.imported_motion.contains_key(&ws.weapon_id) {
            let mut input = build_range10_1p_input(
                &ws.weapon_id,
                &ex.attachments[0],
                ws.reload_state,
                inf,
                cat,
            );
            input.live.belt_remaining = Some(ws.mag_count);
            ex.range10_in = Some(input);
        }
        // Returning from F5 mid-stow leaves no cached frame. Reconstruct the
        // outgoing clip from the same clock, not phase zero of the new draw.
        if inf.stow_remaining_s > 0. {
            if let Some(input) = &mut ex.range10_in {
                input.draw_elapsed_s = 5.;
            }
            let duration = empty_stow_duration_s(&cat, &ws.weapon_id);
            let mut transition = StowPose::new(&ex);
            transition.advance(&mut ex, frame_dt, duration, Some(inf.stow_remaining_s));
            *stow = Some(transition);
            laser_out.0 = None;
        }
    }
    out.0 = ex;
}

fn build_range10_1p_input(
    weapon_id: &str,
    optic_id: &str,
    reload_state: u8,
    ctrl: &InfantryControlState,
    catalog: &ClientWeaponCatalog,
) -> Range1PInput {
    let ads_raw = if ctrl.ads_progress_01.is_finite() {
        ctrl.ads_progress_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let ads_t = ads_raw * ads_raw * (3.0 - 2.0 * ads_raw);
    let optic_def = catalog.attachment_def(optic_id);
    let magnified_optic = optic_def.is_some_and(|o| o.magnification > 1.5);

    let imported = catalog.imported_motion.get(weapon_id);
    let studio = imported.is_some_and(|m| m.studio());
    let mut dpos = Vec3::ZERO;
    let mut drot = Vec3::ZERO;

    // 1. Sector-0 LookLag mouse turning inertia + Bodycam/CoD movement look-tilt & carry pitch.
    let heft = catalog
        .weapon_def(weapon_id)
        .map_or(0.35, |w| ((w.empty_mass_kg - 1.) / 7.0).clamp(0., 1.));
    let feel = catalog.handling_feel(weapon_id);
    let moving_01 = ctrl.walk_bob_strength.clamp(0.0, 1.0);
    let sprint_01 = ctrl.carry_sprint.clamp(0.0, 1.0);
    let brace = ctrl.fire_ready.powi(2) * (2. - ctrl.fire_ready);
    let move_sway_boost = 1.0 + 0.42 * moving_01 + 0.55 * sprint_01;
    let lag_scale = (1.0 - ads_t * if magnified_optic { 0.84 } else { 0.62 })
        * (1.05 + 0.60 * heft)
        * (1. - 0.36 * brace)
        * move_sway_boost;
    let yaw_lag = ctrl.sway_lag_yaw_deg.clamp(-7.5, 7.5) * lag_scale;
    let pitch_lag = ctrl.sway_lag_pitch_deg.clamp(-5.5, 5.5) * lag_scale;
    let roll_lag = (ctrl.sway_lag_roll_deg * 1.85).clamp(-10.0, 10.0) * lag_scale;
    // Fix LookLag rotation sign (`-=`): barrel trails behind mouse turn in camera -Z space (Bodycam/CoD feel).
    drot.y -= yaw_lag;
    drot.x -= pitch_lag;
    drot.z += roll_lag;
    dpos += Vec3::new(
        ctrl.sway_lag_linear_m[0].clamp(-0.032, 0.032),
        ctrl.sway_lag_linear_m[1].clamp(-0.024, 0.024),
        0.0,
    ) * (lag_scale * 1.15);
    // Static look-pitch weapon carry tilt during walk/run (disabled on planted bipod so feet stay glued to the ledge).
    if ctrl.look_pitch_deg.is_finite() && ctrl.bipod.action == 0 && ctrl.customize_blend_01 <= 1e-4 {
        let lp = ctrl.look_pitch_deg.clamp(-70.0, 70.0);
        let lp_w = (0.28 + 0.52 * moving_01 + 0.48 * sprint_01) * (1.0 - ads_t * 0.88);
        drot.x += (-lp * 0.14) * lp_w;
        drot.z += (lp * 0.065) * lp_w;
        dpos.y += (-lp / 70.0) * 0.018 * lp_w;
        dpos.z += (lp.abs() / 70.0) * 0.014 * lp_w;
    }

    // Living respiration & sniper ADS optics figure-8 sway (settled cleanly by Shift breath-hold or bipod).
    if studio {
        let mag = optic_def.map_or(1.0, |o| o.magnification.max(1.0));
        let is_sniper = catalog
            .weapon_def(weapon_id)
            .is_some_and(|w| w.weapon_class == sector0_weapons::WeaponClass::Sniper);
        let bipod_damp = if ctrl.bipod.resting() { 0.28 } else { 1.0 };
        let w = (0.22 + ctrl.respiration_load)
            * (1. - ads_t * if magnified_optic { 0.25 } else { 0.52 })
            * (1. - 0.55 * brace)
            * (1. - ctrl.breath_settle * 0.85)
            * (1. - ctrl.obstruction_01)
            * bipod_damp;
        let phase = ctrl.respiration_phase;
        let lung = phase.sin() - 0.15 * (phase * 2.).cos();
        dpos.y += lung * w * 0.0115;
        dpos.z += phase.cos() * w * 0.0055;
        drot.x += (phase - 0.42).sin() * w * 0.52;
        drot.z += (phase * 0.5).cos() * w * 0.24;
        // Dedicated Tarkov-style figure-8 scope wobble in magnified ADS / sniper sights.
        if ads_t > 0.05 && (magnified_optic || is_sniper) {
            let scope_w = ads_t
                * (1.0 - ctrl.breath_settle * 0.88)
                * bipod_damp
                * (0.70 + 0.30 * (mag / 4.0).clamp(0.5, 2.0))
                * (1.0 + ctrl.respiration_load * 1.4 + moving_01 * 0.85);
            // Use exact half-integer harmonics commensurate with `respiration_phase`'s `4π` wrap
            // so sniper ADS sway loops smoothly forever with zero discontinuity/teleport.
            let sw_x = (phase * 0.5).sin() + 0.32 * (phase * 1.5 + 0.8).cos();
            let sw_y = (phase * 1.0 + 0.4).sin() + 0.28 * (phase * 0.5).cos();
            dpos.x += sw_x * 0.0042 * scope_w;
            dpos.y += sw_y * 0.0048 * scope_w;
            drot.y += sw_x * 0.42 * scope_w;
            drot.x += sw_y * 0.48 * scope_w;
            drot.z += sw_x * 0.35 * scope_w;
        }
        // Broken / blacked-out (0 HP) arm instability: visible hand tremor, unsteady figure-8
        // arm fatigue drift, and slight wounded rifle sag/cant across ALL Arsenal-20 firearms.
        let arm_count = ctrl.med_impaired_arm_flags.count_ones() as f32;
        let pain_w = if ctrl.med_pk_suppressed {
            0.0
        } else {
            ((ctrl.med_eff_pain_01 - 0.20) / 0.80).clamp(0.0, 1.0)
        };
        if arm_count > 0.0 || pain_w > 0.01 {
            let t = ctrl.breath_phase_s;
            let hold_damp = if ctrl.hold_breath_active { 0.55 } else { 1.0 };
            let ads_keep = (1.0 - ads_t * 0.25) * hold_damp * bipod_damp;
            let tremor = (pain_w * 0.55 + arm_count * 1.15).min(2.6) * ads_keep;
            let hi_x = (t * 27.0).sin() * 0.6 + (t * 39.0 + 1.1).cos() * 0.4;
            let hi_y = (t * 23.0 + 0.7).cos() * 0.6 + (t * 43.0).sin() * 0.4;
            let drift_x = (t * 1.9).sin() * 0.7 + (t * 3.4 + 0.5).cos() * 0.3;
            let drift_y = (t * 1.6 + 0.9).cos() * 0.7 + (t * 2.9).sin() * 0.3;
            dpos.x += (hi_x * 0.0036 + drift_x * 0.0062) * tremor;
            dpos.y += (hi_y * 0.0032 + drift_y * 0.0056) * tremor
                - arm_count * 0.010 * (1.0 - ads_t * 0.72) * bipod_damp;
            drot.x += (hi_y * 1.15 + drift_y * 1.40) * tremor
                - arm_count * 1.25 * (1.0 - ads_t * 0.58) * bipod_damp;
            drot.y += (hi_x * 1.25 + drift_x * 1.50) * tremor;
            let cant_sign = if (ctrl.med_impaired_arm_flags & 0x02) != 0 {
                -1.0
            } else {
                1.0
            };
            drot.z += cant_sign * (3.8 * arm_count) * (1.0 - ads_t * 0.52) * bipod_damp
                + hi_x * 1.45 * tremor;
        }
    }
    let mirror_w = if ctrl.customize_blend_01 < 0.05 && ctrl.bipod.action == 0 {
        if ctrl.left_shoulder_t.is_finite() {
            ctrl.left_shoulder_t.clamp(0.0, 1.0)
        } else {
            0.0
        }
    } else {
        0.0
    };
    let hand_sign = 1.0 - 2.0 * mirror_w;
    // Crisp CoD/Tarkov shoulder seating thump on ADS entry (`ads_settle_01`).
    if ctrl.ads_settle_01.is_finite() && ctrl.ads_settle_01 > 0.002 {
        let settle = ctrl.ads_settle_01.clamp(0.0, 1.0);
        dpos.z += settle * 0.014;
        drot.x -= settle * 1.10;
        drot.z -= settle * 0.85 * hand_sign;
    }
    // 2. Start/stop inertia, strafe lean, landing dip & vertical lag (weight-scaled via handling_feel).
    let inertia_keep = 1.0 - ads_t * if magnified_optic { 0.68 } else { 0.46 };
    let dip_mult = feel.landing_dip_mult.clamp(0.65, 1.85);
    dpos.z += ctrl.move_inertia_z_m.clamp(-0.045, 0.045) * 1.25 * inertia_keep;
    drot.x += ctrl.move_inertia_pitch_deg.clamp(-5.5, 5.5) * 1.25 * inertia_keep;
    drot.z += ctrl.strafe_lean_deg.clamp(-6.5, 6.5) * 1.35 * inertia_keep;
    let land_dip = (ctrl.landing_dip_m * dip_mult).clamp(-0.12, 0.06);
    let vlag = ctrl.vertical_lag_m.clamp(-0.085, 0.085);
    dpos.y += (vlag * 1.15 + land_dip * 0.95) * inertia_keep;
    drot.x += (-vlag * 56.0 + land_dip * 62.0) * inertia_keep;
    drot.z += (land_dip * 24.0) * inertia_keep;

    // 3. Sector-0 two-stage wall obstruction (`wall_retract` / HighReady / SideTuck).
    if ctrl.bipod.action == 0 && (ctrl.obstruction_01 > 0.005 || ctrl.obstruction_stage2_01 > 0.005)
    {
        let raw = ctrl.obstruction_01.clamp(0.0, 1.0);
        let carry = 1. - ctrl.viewmodel_pose.traversal.weight;
        let ob = raw * raw * (3.0 - 2.0 * raw) * carry;
        // Make room for the butt outside the elbow before raising the barrel.
        dpos.x += ob * (0.048 + 0.026 * heft) * hand_sign;
        dpos.z += ob * 0.078;
        drot.x += ob * 3.5;
        drot.z -= ob * 3.0 * hand_sign;
        let s2_raw = ctrl.obstruction_stage2_01.clamp(0.0, 1.0);
        if s2_raw > 0.001 {
            let s2 = s2_raw * s2_raw * (3.0 - 2.0 * s2_raw) * carry;
            let tuck = ctrl.obstruction_side_tuck_01.clamp(0.0, 1.0);
            let high_pos = Vec3::new(0.080 * hand_sign, -0.279, 0.046);
            let high_rot = Vec3::new(30.0 + 7. * heft, -3.0 * hand_sign, -9.0 * hand_sign);
            let side_pos = Vec3::new(-0.075 * hand_sign, -0.048, 0.055);
            let side_rot = Vec3::new(-12.0, 44.0 * hand_sign, 24.0 * hand_sign);
            dpos += high_pos.lerp(side_pos, tuck) * s2;
            drot += high_rot.lerp(side_rot, tuck) * s2;
        }
    }

    // 4. Q/E tactical lean counter-cant.
    if ctrl.eff_lean_01.is_finite() && ctrl.eff_lean_01.abs() > 1e-4 {
        let lean = ctrl.eff_lean_01.clamp(-1.0, 1.0);
        let cant_deg = 5.5 * (1.0 - ads_t) + if magnified_optic { 1.2 } else { 2.5 } * ads_t;
        drot.z += lean * cant_deg;
        dpos.x += lean * 0.015 * (1.0 - ads_t * 0.72);
        dpos.y -= lean.abs() * 0.008 * (1.0 - ads_t * 0.75);
    }

    // 5. Dry-fire & fire-selector micro-impulses.
    if let Some(df) = ctrl.dry_fire_anim_s
        && df.is_finite()
        && (0.0..0.060).contains(&df)
    {
        let env = ((df / 0.060).clamp(0.0, 1.0) * std::f32::consts::PI).sin();
        let keep = 1.0 - ads_t * 0.45;
        dpos.z += 0.0045 * env * keep;
        drot.x -= 0.75 * env * keep;
        drot.z += 1.15 * env * (1.0 - ads_t * 0.40);
    }
    if ctrl.fire_selector_roll_deg.is_finite() && ctrl.fire_selector_roll_deg.abs() > 1e-4 {
        drot.z += ctrl.fire_selector_roll_deg.clamp(-4.5, 4.5) * (1.0 - ads_t * 0.50);
    }

    // 6. Sector-0 procedural `RecoilSolverState` (single source of firing recoil; zero polygon fire kick).
    let spring_z = (ctrl.recoil.spring_z_m + ctrl.recoil.bolt_vibe_z_m()).clamp(-0.025, 0.155);
    let z_ads_keep = if magnified_optic { 0.72 } else { 0.82 };
    let pitch_ads_keep = if magnified_optic { 0.56 } else { 0.50 };
    let lat_ads_keep = if magnified_optic { 0.48 } else { 0.65 };
    dpos.z += spring_z * (1.0 - ads_t * (1.0 - z_ads_keep));
    dpos.x += ctrl.recoil.spring_x_m * (1.0 - ads_t * (1.0 - lat_ads_keep));
    dpos.y += spring_z * 0.11 * (1.0 - ads_t * 0.45);
    drot.x += ctrl.recoil.spring_pitch_deg * (1.0 - ads_t * (1.0 - pitch_ads_keep));
    drot.y += (ctrl.recoil.spring_yaw_deg + ctrl.recoil.bolt_vibe_yaw_deg())
        * (1.0 - ads_t * (1.0 - lat_ads_keep));
    drot.z += ctrl.recoil.spring_roll_deg * 1.45 * (1.0 - ads_t * 0.32);

    // 7. Apply the same body gesture to the imported motion and its wrists.
    let gesture = ctrl.viewmodel_pose.traversal;
    let axes = |r: Vec3| {
        Quat::from_euler(
            EulerRot::YXZ,
            r.y.to_radians(),
            r.x.to_radians(),
            r.z.to_radians(),
        )
    };
    // Pivot about the current grip, not the eye. A long prop rotating around
    // the camera sweeps the off-hand across the whole screen on recovery.
    let pivot = Vec3::new(0.18 * hand_sign, -0.22, -0.36);
    dpos += gesture.shift + pivot - axes(gesture.turn) * pivot;
    drot += gesture.turn;
    if !studio {
        let (shift, turn) = crate::infantry::state::count_gesture(ctrl.check_pose_time(), ads_t);
        dpos += shift + pivot - axes(turn) * pivot;
        drot += turn;
    }
    if let Some(roll) = ctrl.roll {
        // Keep the firearm & hands visibly tucked across the chest throughout the entire 1P
        // combat roll instead of plunging them off the bottom edge and popping back abruptly.
        let p = roll.progress();
        let enter = crate::infantry::traversal::smooth(p / 0.24);
        let exit = crate::infantry::traversal::smooth((1.0 - p) / 0.28);
        let w = enter * exit;
        let arch = roll.arch();
        let side_sign = if roll.side.abs() > 0.15 {
            roll.side.signum()
        } else if ctrl.left_shoulder_t > 0.5 {
            -1.0
        } else {
            1.0
        };
        let sweep = (std::f32::consts::TAU * p).sin() * w;
        dpos += Vec3::new(
            -0.055 * side_sign * w,
            -0.068 - 0.032 * arch * w,
            0.062 * w + 0.018 * arch * w,
        );
        drot += Vec3::new(
            -9.5 * w + 10.5 * sweep,
            34.0 * side_sign * w,
            -26.0 * side_sign * w - 12.0 * sweep * side_sign,
        );
    }
    let swap_live = (ctrl.bipod.action == 0
        && ctrl.customize_blend_01 < 0.05
        && ctrl.roll.is_none())
    .then_some(ctrl.shoulder_swap_elapsed_s)
    .flatten()
    .map(|t| {
        (
            (t / ctrl.shoulder_swap_duration_s.max(0.15)).clamp(0.0, 1.0),
            ctrl.shoulder_swap_to_left,
        )
    });
    let left_hand_live = ctrl.left_shoulder && ctrl.bipod.action == 0 && ctrl.customize_blend_01 < 0.05;
    let ls = mirror_w;
    if ctrl.customize_blend_01.is_finite()
        && ctrl.customize_blend_01 > 1e-4
        && sector0_protocol::messages::reload_state_phase(reload_state)
            == sector0_protocol::messages::RELOAD_PHASE_IDLE
    {
        let c = ctrl.customize_blend_01.clamp(0.0, 1.0);
        let ct = c * c * (3.0 - 2.0 * c);
        let orbit_yaw = if ctrl.customize_orbit_yaw_deg.is_finite() {
            ctrl.customize_orbit_yaw_deg.clamp(-24.0, 24.0)
        } else {
            0.0
        };
        let orbit_pitch = if ctrl.customize_orbit_pitch_deg.is_finite() {
            ctrl.customize_orbit_pitch_deg.clamp(-16.0, 16.0)
        } else {
            0.0
        };
        // Pivot around the weapon's own center instead of camera (0,0,0) so the entire firearm
        // stays framed cleanly in the left-center viewport with room for the right-side tray.
        let turn = Vec3::new(3.0 + orbit_pitch * 0.65, 22.0 + orbit_yaw * 0.85, -7.0) * ct;
        let gun_pivot = Vec3::new(0.04, -0.14, -0.46);
        let shift = Vec3::new(-0.08, 0.085, -0.09) * ct;
        dpos += shift + gun_pivot - axes(turn) * gun_pivot;
        drot += turn;
    }

    // Optional optic ADS eye-anchor alignment relative to Range-10 iron-sight line.
    let optic_eye_delta_body = if imported.is_some_and(|m| m.integral_scope()) {
        Vec3::ZERO
    } else if let Some(opt) = optic_def {
        let anchor_u = catalog
            .optic_eye_anchor(optic_id)
            .unwrap_or([0.0, 1.05, 0.0]);
        let inv_u = 1.0 / 32.0;
        let center_y = if optic_id == "optic_eotech_exps3" {
            0.25 * inv_u
        } else {
            0.0
        };
        let (mount_p, iron_p) = if let Some(m) = imported {
            (m.optic_mount_body, m.iron_sight_body)
        } else if weapon_id == "s0_ember" {
            (
                Vec3::new(0.0, 0.172, -0.155),
                Vec3::new(0.0, 0.2019, -0.050),
            )
        } else {
            (
                Vec3::new(0.0, 0.168, -0.145),
                Vec3::new(0.0, 0.2089, -0.050),
            )
        };
        let optic_eye = mount_p
            + Vec3::new(
                -anchor_u[0] * inv_u,
                anchor_u[1] * inv_u + center_y,
                anchor_u[2] * inv_u,
            );
        let relief_z = if opt.magnification > 1.5 {
            opt.ads_eye_relief_z_m.clamp(0.08, 0.28)
        } else {
            opt.ads_eye_relief_z_m.clamp(0.20, 0.30)
        };
        let aim_eye_z = if let Some(m) = imported.filter(|m| m.studio()) {
            let frame = m.clip(crate::infantry::range_asset::RangeClip::Aim);
            let aim_idx = ((frame.frames.len().saturating_sub(1) as f32) * 0.31).round() as usize;
            frame
                .frames
                .get(aim_idx)
                .and_then(|j| Some(j.get(28)?.p.z - j.get(21)?.p.z))
                .unwrap_or(0.238)
        } else if weapon_id == "s0_ember" {
            0.284
        } else {
            0.293
        };
        let cur_dist_z = aim_eye_z - optic_eye.z;
        let dz = if opt.magnification <= 1.5 && aim_eye_z > 0.42 {
            // Keep pistol RMRs at natural extended-arm distance instead of yanking toward face.
            0.0
        } else {
            (cur_dist_z - relief_z).clamp(-0.18, 0.16)
        };
        Vec3::new(iron_p.x - optic_eye.x, iron_p.y - optic_eye.y, dz)
    } else {
        Vec3::ZERO
    };

    let reload_phase = sector0_protocol::messages::reload_state_phase(reload_state);
    let reloading = reload_phase != sector0_protocol::messages::RELOAD_PHASE_IDLE;
    Range1PInput {
        live: crate::infantry::range_asset::Live {
            ready: ctrl.fire_ready,
            check: ctrl.mag_check_elapsed_s,
            melee: ctrl.melee_elapsed_s.map(|t| {
                (t / crate::infantry::state::MELEE_BASH_DURATION_S).clamp(0.0, 1.0)
            }),
            reload: reload_phase,
            support: ctrl.bipod.action,
            progress: ctrl.bipod.progress,
            last: !reloading
                && (ctrl.bolt_locked_open
                    || (ctrl.fire_anim_is_last_round && ctrl.fire_anim_s < 0.17)),
            shot_age: Some(ctrl.fire_anim_s),
            belt_remaining: None,
            hide_irons: !optic_id.is_empty(),
            left_hand: left_hand_live,
            swap: swap_live,
        },
        walk_phase: ctrl.walk_bob_phase,
        motion_01: ctrl.walk_bob_strength.clamp(0.0, 1.0),
        sprint_01: ctrl.carry_sprint.clamp(0.0, 1.0),
        ads_01: ads_raw,
        fire_anim_s: ctrl.fire_anim_s,
        reload_progress_01: if reloading {
            ctrl.viewmodel_pose.reload_progress_01.clamp(0.0, 1.0)
        } else {
            0.0
        },
        reload_is_empty: ctrl.viewmodel_pose.reload_is_empty,
        inspect_elapsed_s: ctrl.inspect_elapsed_s,
        hand_return: ctrl.hand_return,
        shoulder_lock: if studio {
            ctrl.obstruction_stage2_01.clamp(0., 1.)
        } else {
            ctrl.obstruction_stage2_01.clamp(0., 1.).max(
                crate::infantry::state::count_gesture_alpha(ctrl.check_pose_time()),
            )
        },
        draw_elapsed_s: ctrl.draw_elapsed_s,
        holster_t: None,
        support_contact: imported
            .and_then(|m| m.support_height())
            .zip(sector0_protocol::arsenal::bipod_reach(weapon_id))
            .map(|(h, reach)| Vec3::new(0.352, h, -reach)),
        delta_pos_m: dpos,
        delta_rot_deg: drot,
        optic_eye_delta_body,
        left_shoulder_t: ls,
    }
}

pub use sector0_medical::body_pose::solve_two_bone_ik;

/// Solve the visible forearm at its authored length. The virtual root is
/// only for IK: the mesh continues to the real shoulder behind the camera,
/// so the open upper edge never swings into view during an inspection.
fn sleeve_elbow(shoulder: Vec3, wrist: Vec3, bend: Vec3, segment: f32) -> Vec3 {
    let root = wrist + (shoulder - wrist).clamp_length_max(1.88 * segment);
    solve_two_bone_ik(root, wrist, root + bend, segment, segment)
}

// In front of the camera the sum of the two tangent vectors reproduces
// the shortest arc from -Z. Fade the projected Y term on the way back
// so the two vectors no longer cancel at +Z.
fn wrist_axes(dir: Vec3, roll: f32) -> (Vec3, Vec3) {
    let projected_y = Vec3::Y - dir * dir.y;
    let back = dir.z.max(0.0);
    let up_hint = Vec3::X.cross(dir) + projected_y * (1.0 - back * back);
    let right = dir
        .cross(up_hint)
        .try_normalize()
        .unwrap_or_else(|| dir.any_orthonormal_vector());
    let up = right.cross(dir);
    let (s, c) = roll.sin_cos();
    (right * c - up * s, right * s + up * c)
}

const CUFF: [f32; 2] = [0.86, 0.84];
const GLOVE: [f32; 2] = [0.81, 0.79];
const TIP: f32 = 0.70;

/// One continuous, square sleeve with a closed, fingerless end.
#[allow(clippy::too_many_arguments)]
fn emit_connected_limb(
    verts: &mut Vec<GeoVertex>,
    idxs: &mut Vec<u32>,
    shoulder: Vec3,
    elbow: Vec3,
    wrist: Vec3,
    half_w: f32,
    wrist_roll_rad: f32,
    skin_arm: Option<(bool, bool)>,
) {
    let dir0 = (elbow - shoulder).normalize_or(Vec3::NEG_Z);
    let dir1 = (wrist - elbow).normalize_or(dir0);
    let elbow_dir = (dir0 + dir1).normalize_or(dir1);

    let (r2, u2) = wrist_axes(dir1, wrist_roll_rad);
    // Transport the same square around the elbow so adjacent rings never
    // pick unrelated corners when the arm crosses the vertical.
    let to_elbow = Quat::from_rotation_arc(dir1, elbow_dir);
    let to_shoulder = Quat::from_rotation_arc(elbow_dir, dir0) * to_elbow;
    let (r0, u0) = (to_shoulder * r2, to_shoulder * u2);
    let (r1, u1) = (to_elbow * r2, to_elbow * u2);
    let fist_tip = wrist + dir1 * (half_w * TIP);

    let ring_pts = |center: Vec3, r: Vec3, u: Vec3, hw: f32, hh: f32| -> [Vec3; 4] {
        [
            center - r * hw - u * hh, // bottom-left
            center + r * hw - u * hh, // bottom-right
            center + r * hw + u * hh, // top-right
            center - r * hw + u * hh, // top-left
        ]
    };

    let rings: [([Vec3; 4], f32); 4] = [
        (
            ring_pts(shoulder, r0, u0, half_w * 1.04, half_w * 1.04),
            0.0,
        ),
        (ring_pts(elbow, r1, u1, half_w * 0.96, half_w * 0.96), 0.48),
        (
            ring_pts(wrist, r2, u2, half_w * CUFF[0], half_w * CUFF[1]),
            0.79,
        ),
        (
            ring_pts(fist_tip, r2, u2, half_w * GLOVE[0], half_w * GLOVE[1]),
            1.0,
        ),
    ];

    // Emit 4 crisp flat-shaded sides per segment (matching Minecraft Classic boxy arm aesthetic).
    let skin_rect = skin_arm.map(|(is_left, slim)| {
        let w = if slim { 3.0_f32 } else { 4.0_f32 };
        let d = 4.0_f32;
        let h = 12.0_f32;
        let (u, v) = if is_left { (32.0_f32, 48.0_f32) } else { (40.0_f32, 16.0_f32) };
        let cols = [
            (u, u + d),
            (u + d, u + d + w),
            (u + d + w, u + 2.0 * d + w),
            (u + 2.0 * d + w, u + 2.0 * d + 2.0 * w),
        ];
        (cols, (v + d) / 64.0, (v + d + h) / 64.0, (u + d + w) / 64.0, (u + d + 2.0 * w) / 64.0, v / 64.0, (v + d) / 64.0)
    });
    for seg in 0..3 {
        let (p_a, va) = rings[seg];
        let (p_b, vb) = rings[seg + 1];
        for side in 0..4 {
            let next = (side + 1) % 4;
            let a0 = p_a[side];
            let a1 = p_a[next];
            let b1 = p_b[next];
            let b0 = p_b[side];
            // Outward normal for CCW winding [a0, b0, b1, a1]:
            let n = (b0 - a0).cross(b1 - a0).normalize_or(Vec3::Y);
            let (u0_s, u1_s, va_s, vb_s) = if let Some((cols, v_top, v_bot, _, _, _, _)) = skin_rect {
                let (cu0, cu1) = cols[side];
                (
                    cu0 / 64.0,
                    cu1 / 64.0,
                    v_top + (v_bot - v_top) * va,
                    v_top + (v_bot - v_top) * vb,
                )
            } else {
                (side as f32 * 0.25, (side + 1) as f32 * 0.25, va, vb)
            };
            let base = verts.len() as u32;
            let quad = [
                (a0, [u0_s, va_s]),
                (b0, [u0_s, vb_s]),
                (b1, [u1_s, vb_s]),
                (a1, [u1_s, va_s]),
            ];
            for (pt, uv) in quad {
                verts.push(GeoVertex {
                    pos: pt.to_array(),
                    normal: n.to_array(),
                    uv,
                    bone_idx: 0,
                    deco_bit: -1,
                    heat: 0.72,
                    _pad: 0.0,
                });
            }
            idxs.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
    // Cap fist end using the player's actual wrist-bottom skin pixels when available.
    let (cap, vc) = rings[3];
    let cap_n = dir1;
    let base = verts.len() as u32;
    let cap_uvs = if let Some((_, _, _, cu0, cu1, cv0, cv1)) = skin_rect {
        [[cu0, cv0], [cu1, cv0], [cu1, cv1], [cu0, cv1]]
    } else {
        [[0.2, vc], [0.8, vc], [0.8, 0.95], [0.2, 0.95]]
    };
    for (pt, uv) in cap.into_iter().zip(cap_uvs) {
        verts.push(GeoVertex {
            pos: pt.to_array(),
            normal: cap_n.to_array(),
            uv,
            bone_idx: 0,
            deco_bit: -1,
            heat: 0.72,
            _pad: 0.0,
        });
    }
    idxs.extend_from_slice(&[base, base + 3, base + 2, base, base + 2, base + 1]);
}

/// Builds expanding view-aligned pixel-art muzzle flash quads from a 2x2 sprite atlas,
/// varying rotation per shot and adding horizontal side-brake jets for DTK attachments.
fn emit_muzzle_flash_quads(
    verts: &mut Vec<GeoVertex>,
    idxs: &mut Vec<u32>,
    center: Vec3,
    size_outer: f32,
    variant: u32,
    side_brake_scale: f32,
) {
    let to_cam = (-center).normalize_or(Vec3::Z);
    let up_ref = if to_cam.y.abs() > 0.92 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let base_right = up_ref.cross(to_cam).normalize_or(Vec3::X);
    let base_up = to_cam.cross(base_right).normalize_or(Vec3::Y);
    // Rotate per shot so full-auto bursts never look like a frozen blinking sprite.
    let angle = (variant as f32) * 1.37;
    let (sa, ca) = angle.sin_cos();
    let right = base_right * ca + base_up * sa;
    let up = -base_right * sa + base_up * ca;

    let emit_quad = |verts: &mut Vec<GeoVertex>,
                     idxs: &mut Vec<u32>,
                     q_center: Vec3,
                     r_axis: Vec3,
                     u_axis: Vec3,
                     half_w: f32,
                     half_h: f32,
                     cell: u32| {
        let cx = (cell % 2) as f32 * 0.5;
        let cy = ((cell / 2) % 2) as f32 * 0.5;
        let pts = [
            (q_center - r_axis * half_w - u_axis * half_h, [cx, cy + 0.5]),
            (q_center + r_axis * half_w - u_axis * half_h, [cx + 0.5, cy + 0.5]),
            (q_center + r_axis * half_w + u_axis * half_h, [cx + 0.5, cy]),
            (q_center - r_axis * half_w + u_axis * half_h, [cx, cy]),
        ];
        let base = verts.len() as u32;
        for (p, uv) in pts {
            verts.push(GeoVertex {
                pos: p.to_array(),
                normal: to_cam.to_array(),
                uv,
                bone_idx: 0,
                deco_bit: -1,
                heat: 1.0,
                _pad: 0.0,
            });
        }
        idxs.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    };

    // Quad 1: outer pixel muzzle star / suppressor gas puff.
    emit_quad(verts, idxs, center, right, up, size_outer, size_outer, variant % 4);
    // Quad 2: rotated +90 deg inner bright core.
    emit_quad(
        verts,
        idxs,
        center,
        up,
        -right,
        size_outer * 0.68,
        size_outer * 0.68,
        (variant + 1) % 4,
    );
    // Quads 3 & 4: horizontal side gas wings for DTK muzzle brakes.
    if side_brake_scale > 0.05 {
        let wing_w = size_outer * 0.82 * side_brake_scale.clamp(0.6, 1.35);
        let wing_h = size_outer * 0.34 * side_brake_scale.clamp(0.6, 1.35);
        let shift = size_outer * 0.78;
        for (i, sign) in [-1.0_f32, 1.0_f32].into_iter().enumerate() {
            emit_quad(
                verts,
                idxs,
                center + base_right * (sign * shift),
                base_right * sign,
                base_up,
                wing_w,
                wing_h,
                (variant + 2 + i as u32) % 4,
            );
        }
    }
}

/// Builds a reverse-Z infinite-far RH perspective matrix matching `mcrs` `DEPTH_COMPARE` (`GreaterEqual`).
#[must_use]
pub fn reverse_z_perspective_rh(fov_y_rad: f32, aspect: f32, near: f32) -> Mat4 {
    let f = 1.0 / (fov_y_rad.clamp(0.2, 2.2) * 0.5).tan();
    let asp = aspect.max(0.1);
    Mat4::from_cols(
        glam::Vec4::new(f / asp, 0.0, 0.0, 0.0),
        glam::Vec4::new(0.0, f, 0.0, 0.0),
        glam::Vec4::new(0.0, 0.0, 0.0, -1.0),
        glam::Vec4::new(0.0, 0.0, near, 0.0),
    )
}

fn create_depth_target(device: &wgpu::Device, size: UVec2) -> (wgpu::Texture, wgpu::TextureView) {
    let s = size.max(UVec2::ONE);
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sector0_viewmodel_depth"),
        size: wgpu::Extent3d {
            width: s.x,
            height: s.y,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: CORE_3D_DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

#[allow(clippy::too_many_arguments)]
fn create_texture_bind_group(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex_bgl: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    rgba: &[u8],
    tw: u32,
    th: u32,
    label: &str,
) -> wgpu::BindGroup {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: tw.max(1),
            height: th.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(tw.max(1) * 4),
            rows_per_image: Some(th.max(1)),
        },
        wgpu::Extent3d {
            width: tw.max(1),
            height: th.max(1),
            depth_or_array_layers: 1,
        },
    );
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout: tex_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

/// Procedural 32x64 combat sleeve + Velcro wrist cuff + dark charcoal tactical glove texture.
fn build_tactical_arm_texture() -> (Vec<u8>, u32, u32) {
    let (w, h) = (32u32, 64u32);
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let v = y as f32 / (h - 1) as f32;
        for x in 0..w {
            let hash = ((x.wrapping_mul(73) ^ y.wrapping_mul(151)) & 15) as i32;
            let px: [u8; 4] = if v < 0.70 {
                // EMR / ranger-olive military combat uniform camo sleeve.
                let base = match hash % 5 {
                    0 => [66, 76, 54],
                    1 => [54, 64, 46],
                    2 => [78, 86, 62],
                    3 => [48, 56, 40],
                    _ => [60, 70, 50],
                };
                let fold = if (y % 8) == 0 { -6 } else { 0 };
                [
                    (base[0] + fold).clamp(20, 220) as u8,
                    (base[1] + fold).clamp(20, 220) as u8,
                    (base[2] + fold).clamp(20, 220) as u8,
                    255,
                ]
            } else if v < 0.77 {
                // Dark reinforced wrist cuff / watch strap band.
                [34, 37, 33, 255]
            } else {
                // Dark charcoal/tan tactical Mechanix glove + knuckle armor strip.
                let knuckle = v > 0.87 && v < 0.93 && (x % 8) < 6;
                if knuckle {
                    [56, 54, 48, 255]
                } else {
                    let g = (40 + (hash % 3) * 4) as u8;
                    [g + 2, g + 1, g, 255]
                }
            };
            out.extend_from_slice(&px);
        }
    }
    (out, w, h)
}

/// Procedural fallback 64x64 2x2 pixel-art muzzle flash atlas if disk PNG is missing.
fn build_fallback_flash_atlas() -> (Vec<u8>, u32, u32) {
    let (w, h) = (64u32, 64u32);
    let mut out = vec![0u8; (w * h * 4) as usize];
    for cell in 0..4u32 {
        let ox = (cell % 2) * 32;
        let oy = (cell / 2) * 32;
        let rot = cell as f32 * 0.42;
        for ly in 0..32u32 {
            for lx in 0..32u32 {
                let px = (lx as f32 + 0.5) / 16.0 - 1.0;
                let py = (ly as f32 + 0.5) / 16.0 - 1.0;
                let d = px.hypot(py);
                let ang = py.atan2(px) + rot;
                let spikes = 0.55 + 0.45 * (ang * 4.0).cos().abs().powf(2.2);
                let val = ((1.0 - d / spikes).max(0.0)).powf(1.3);
                if val > 0.05 {
                    let idx = (((oy + ly) * w + (ox + lx)) * 4) as usize;
                    out[idx] = 255;
                    out[idx + 1] = (180.0 + 75.0 * val).min(255.0) as u8;
                    out[idx + 2] = (70.0 + 185.0 * val * val).min(255.0) as u8;
                    out[idx + 3] = (val * 255.0).min(255.0) as u8;
                }
            }
        }
    }
    (out, w, h)
}

fn load_muzzle_flash_atlas(assets_root: &Path) -> Option<(Vec<u8>, u32, u32)> {
    let candidates = [
        assets_root.join("vfx").join("muzzle_flash_pixel_atlas.png"),
        assets_root
            .join("..")
            .join("client")
            .join("src")
            .join("main")
            .join("resources")
            .join("assets")
            .join("sector0")
            .join("textures")
            .join("vfx")
            .join("muzzle_flash_pixel_atlas.png"),
    ];
    for path in candidates {
        if let Ok(img) = image::open(&path) {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            return Some((rgba.into_raw(), w, h));
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn upload_geo_mesh_gpu(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex_bgl: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    verts: &[GeoVertex],
    idxs: &[u32],
    rgba: &[u8],
    tw: u32,
    th: u32,
    baked: Option<BakedGeoMesh>,
    anims: WeaponAnimSet,
) -> BakedGpuMesh {
    let vb_bytes = bytemuck::cast_slice(verts);
    let vb = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_viewmodel_vb"),
        size: vb_bytes.len().max(4) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    if !vb_bytes.is_empty() {
        queue.write_buffer(&vb, 0, vb_bytes);
    }
    let ib_bytes = bytemuck::cast_slice(idxs);
    let ib = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_viewmodel_ib"),
        size: ib_bytes.len().max(4) as u64,
        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    if !ib_bytes.is_empty() {
        queue.write_buffer(&ib, 0, ib_bytes);
    }
    let tex_bg = create_texture_bind_group(
        device,
        queue,
        tex_bgl,
        sampler,
        rgba,
        tw,
        th,
        "sector0_viewmodel_tex",
    );
    BakedGpuMesh {
        vb,
        ib,
        index_count: idxs.len() as u32,
        tex_bg,
        contacts: baked.as_ref().and_then(PalmContacts::from_mesh),
        bounds: baked
            .as_ref()
            .map(crate::tactical::bench::Bounds::of)
            .unwrap_or_default(),
        baked,
        anims,
        range10: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn load_weapon_or_attach_mesh(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex_bgl: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    assets_root: &Path,
    rel_dir: &str,
    id: &str,
    is_weapon: bool,
) -> Option<BakedGpuMesh> {
    if is_weapon
        && rel_dir == "weapons"
        && let Some(loaded) = crate::infantry::range_asset::load_range10_weapon(assets_root, id)
    {
        let (tw, th) = loaded.texture.dimensions();
        let verts = loaded.baked.vertices.clone();
        let idxs = loaded.baked.indices.clone();
        let mut gpu_mesh = upload_geo_mesh_gpu(
            device,
            queue,
            tex_bgl,
            sampler,
            &verts,
            &idxs,
            loaded.texture.as_raw(),
            tw,
            th,
            Some(loaded.baked),
            WeaponAnimSet::default(),
        );
        gpu_mesh.range10 = Some(loaded.motion);
        return Some(gpu_mesh);
    }
    let dir = assets_root.join(rel_dir).join(id);
    let geo_raw = std::fs::read_to_string(dir.join(format!("{id}.geo.json"))).ok()?;
    let model = parse_geo_json(&geo_raw).ok()?;
    let baked = bake_geo_model(&model, 32.0);
    if baked.indices.is_empty() {
        return None;
    }
    let img = image::open(dir.join(format!("{id}.png")))
        .ok()
        .map(|i| i.to_rgba8());
    let (rgba, tw, th) = match img {
        Some(buf) => {
            let (w, h) = buf.dimensions();
            (buf.into_raw(), w, h)
        }
        None => (vec![74, 78, 76, 255], 1, 1),
    };
    let anims = if let Some(k) = crate::infantry::item_use::Kind::from_id(id) {
        k.clips(assets_root)
    } else if is_weapon && rel_dir == "weapons" {
        load_weapon_animation_set(assets_root, id)
    } else {
        WeaponAnimSet::default()
    };
    let verts = baked.vertices.clone();
    let idxs = baked.indices.clone();
    Some(upload_geo_mesh_gpu(
        device,
        queue,
        tex_bgl,
        sampler,
        &verts,
        &idxs,
        &rgba,
        tw,
        th,
        Some(baked),
        anims,
    ))
}

fn create_viewmodel_pipelines(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    u_bgl: &wgpu::BindGroupLayout,
    tex_bgl: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> (
    wgpu::RenderPipeline,
    wgpu::RenderPipeline,
    wgpu::RenderPipeline,
) {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_viewmodel_layout"),
        bind_group_layouts: &[Some(u_bgl), Some(tex_bgl)],
        immediate_size: 0,
    });
    let opaque = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_viewmodel_pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(geo_vertex_layout())],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            // Render viewmodel shells double-sided so scope-cut front barrels and tight sprint poses
            // never expose hollow backface-culled interiors.
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: CORE_3D_DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(DEPTH_COMPARE),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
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
    let flash = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_viewmodel_flash_pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(geo_vertex_layout())],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: CORE_3D_DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(DEPTH_COMPARE),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::SrcAlpha,
                        dst_factor: wgpu::BlendFactor::One,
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
    let backdrop = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_bench_glass"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_glass"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: CORE_3D_DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_glass"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::COLOR,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    (opaque, flash, backdrop)
}

fn create_viewmodel_gpu(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: UVec2,
) -> ViewmodelGpuState {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_viewmodel_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/viewmodel.wgsl").into()),
    });
    let u_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_viewmodel_u_bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });
    let tex_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_viewmodel_tex_bgl"),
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
        ],
    });
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("sector0_viewmodel_sampler"),
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Nearest,
        ..Default::default()
    });
    let (hdr_pipe, flash_hdr_pipe, backdrop_hdr_pipe) = create_viewmodel_pipelines(
        device,
        &shader,
        &u_bgl,
        &tex_bgl,
        wgpu::TextureFormat::Rgba16Float,
    );
    let u_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_viewmodel_ubuf"),
        size: (MAX_VIEWMODEL_DRAWS * VM_UNIFORM_STRIDE) as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bones_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_viewmodel_bones"),
        size: (MAX_WEAPON_BONES * std::mem::size_of::<[[f32; 4]; 4]>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let (depth_tex, depth_view) = create_depth_target(device, size);

    let (arm_rgba, aw, ah) = build_tactical_arm_texture();
    let arms_tex_bg = create_texture_bind_group(
        device,
        queue,
        &tex_bgl,
        &sampler,
        &arm_rgba,
        aw,
        ah,
        "sector0_viewmodel_arm_tex",
    );
    let arms_vb = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_viewmodel_arms_vb"),
        size: (ARM_MAX_VERTS * std::mem::size_of::<GeoVertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let arms_ib = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_viewmodel_arms_ib"),
        size: (ARM_MAX_INDICES * std::mem::size_of::<u32>()) as u64,
        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let (flash_rgba, fw, fh) = build_fallback_flash_atlas();
    let flash_tex_bg = create_texture_bind_group(
        device,
        queue,
        &tex_bgl,
        &sampler,
        &flash_rgba,
        fw,
        fh,
        "sector0_viewmodel_flash_tex",
    );
    let flash_vb = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_viewmodel_flash_vb"),
        size: (FLASH_MAX_VERTS * std::mem::size_of::<GeoVertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let flash_ib = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_viewmodel_flash_ib"),
        size: (FLASH_MAX_INDICES * std::mem::size_of::<u32>()) as u64,
        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    ViewmodelGpuState {
        hdr_pipe,
        flash_hdr_pipe,
        backdrop_hdr_pipe,
        off_pipe: None,
        shader,
        u_bgl,
        tex_bgl,
        sampler,
        u_buf,
        bones_buf,
        depth_tex,
        depth_view,
        depth_size: size.max(UVec2::ONE),
        meshes: HashMap::new(),
        arms_vb,
        arms_ib,
        arms_tex_bg,
        player_skin_key: String::new(),
        player_skin_bg: None,
        flash_vb,
        flash_ib,
        flash_tex_bg,
        flash_loaded_from_disk: false,
        last_anim_key: None,
        last_bones: [Mat4::IDENTITY; MAX_WEAPON_BONES],
        blend_from_bones: [Mat4::IDENTITY; MAX_WEAPON_BONES],
        blend_remaining_s: 0.0,
        blend_duration_s: 0.08,
    }
}

fn lerp_mat4_trs(a: Mat4, b: Mat4, t: f32) -> Mat4 {
    if a == Mat4::ZERO || b == Mat4::ZERO {
        return if t < 0.5 { a } else { b };
    }
    let (sa, ra, ta) = a.to_scale_rotation_translation();
    let (sb, rb, tb) = b.to_scale_rotation_translation();
    if !(ra.is_finite() && rb.is_finite() && ta.is_finite() && tb.is_finite()) {
        return b;
    }
    Mat4::from_scale_rotation_translation(sa.lerp(sb, t), ra.slerp(rb, t), ta.lerp(tb, t))
}

/// Port of Java `WeaponWorldRenderer.computeHandInvFovRatioFromBaseFov` & `resolveFirstPersonBodyAnchoredShoulders`.
fn resolve_body_anchored_shoulders(
    default_r: Vec3,
    default_l: Vec3,
    body_shoulders_cam: Option<[Vec3; 2]>,
    base_world_fov_deg: f32,
    look_pitch_deg: f32,
    ads_t: f32,
    prone_t: f32,
    cust_t: f32,
) -> (Vec3, Vec3, f32) {
    let safe_base = if base_world_fov_deg.is_finite() {
        base_world_fov_deg.clamp(30.0, 110.0)
    } else {
        70.0
    };
    let tan_world = (safe_base * 0.5).to_radians().tan().max(0.1);
    let tan_hand = 35.0_f32.to_radians().tan();
    let inv_fov_ratio = (tan_hand / tan_world).clamp(0.50, 1.50);
    let Some([real_r, real_l]) = body_shoulders_cam else {
        return (default_r, default_l, inv_fov_ratio);
    };
    // Only anchor shoulders to the visible 1P torso when looking downward (`look_pitch_deg > 10`).
    // Pitching upward puts behind-camera torso shoulders above eye level and stretches sleeves near
    // the viewport edge (e.g. holding the FPV controller toward the sky).
    let pitch_down = ((look_pitch_deg - 10.0) / 26.0).clamp(0.0, 1.0);
    let pitch_w = pitch_down * pitch_down * (3.0 - 2.0 * pitch_down);
    let ads_c = ads_t.clamp(0.0, 1.0);
    let ads_s = ads_c * ads_c * (3.0 - 2.0 * ads_c);
    let body_blend = pitch_w
        * (1.0 - ads_s)
        * (1.0 - prone_t.clamp(0.0, 1.0))
        * (1.0 - cust_t.clamp(0.0, 1.0));
    if body_blend <= 0.001 {
        return (default_r, default_l, inv_fov_ratio);
    }
    let rx = (real_r.x * inv_fov_ratio).clamp(0.14, 0.65);
    let ry = (real_r.y * inv_fov_ratio).clamp(-0.65, -0.06);
    let rz = real_r.z.min(-0.06).clamp(-0.55, -0.06);
    let lx = (real_l.x * inv_fov_ratio).clamp(-0.65, -0.14);
    let ly = (real_l.y * inv_fov_ratio).clamp(-0.65, -0.06);
    let lz = real_l.z.min(-0.14).clamp(-0.55, -0.14);
    (
        default_r.lerp(Vec3::new(rx, ry, rz), body_blend),
        default_l.lerp(Vec3::new(lx, ly, lz), body_blend),
        inv_fov_ratio,
    )
}

fn flatten_player_arm_overlays(raw_64x64: &[u8], slim: bool) -> Vec<u8> {
    let mut out = raw_64x64.to_vec();
    if out.len() < 64 * 64 * 4 {
        return out;
    }
    let w = if slim { 3usize } else { 4usize };
    let d = 4usize;
    let h = 12usize;
    for (bu, bv, ou, ov) in [(40usize, 16usize, 40usize, 32usize), (32, 48, 48, 48)] {
        for y in 0..d + h {
            let x_range = if y < d { d..d + 2 * w } else { 0..2 * (w + d) };
            for x in x_range {
                let src = ((ov + y) * 64 + (ou + x)) * 4;
                let dst = ((bv + y) * 64 + (bu + x)) * 4;
                if src + 4 > out.len() || dst + 4 > out.len() {
                    continue;
                }
                let a = u16::from(out[src + 3]);
                if a == 0 {
                    continue;
                }
                for c in 0..3 {
                    let bg = u16::from(out[dst + c]);
                    let fg = u16::from(out[src + c]);
                    out[dst + c] = ((bg * (255 - a) + fg * a + 127) / 255) as u8;
                }
                out[dst + 3] = 255;
            }
        }
    }
    out
}

fn stabilize_view_frame(mats: &mut [Mat4; MAX_WEAPON_BONES], mesh: &BakedGeoMesh, lock: f32) {
    let Some(frame) = mesh
        .bone_by_name
        .get("weapon_body")
        .and_then(|&i| mats.get(i))
        .copied()
    else {
        return;
    };
    let rotation = Quat::from_mat4(&frame);
    if !rotation.is_finite() || !rotation.is_normalized() || !frame.is_finite() {
        return;
    }
    // Strip duplicate animated weapon_body offset under eye_lock so fire_ads keyframes
    // (+10 cm on AWM) never double-stack with Layer-3 procedural Z recoil and jam the
    // 3D scope tube behind the camera near plane.
    let trans = frame.w_axis.truncate() * lock;
    let remove = Mat4::from_rotation_translation(Quat::IDENTITY.slerp(rotation, lock), trans).inverse();
    for m in mats {
        *m = remove * *m;
    }
}

fn bone_world_pos(
    baked: &BakedGeoMesh,
    bone_mats: &[Mat4; MAX_WEAPON_BONES],
    name: &str,
) -> Option<Vec3> {
    let idx = baked.bone_by_name.get(name).copied()?;
    let bone = baked.bones.get(idx)?;
    Some(bone_mats[idx.min(MAX_WEAPON_BONES - 1)].transform_point3(bone.pivot_m))
}

/// Rest anchors and outer planes in the prop's bind space. Compute once on
/// upload. Short props and items without two distinct supports keep their IK.
#[derive(Clone, Copy)]
struct PalmContacts {
    left: Vec3,
    right: Vec3,
    bottom: f32,
    side: f32,
}

impl PalmContacts {
    fn from_mesh(mesh: &BakedGeoMesh) -> Option<Self> {
        let pivot = |name: &str| Some(mesh.bones.get(*mesh.bone_by_name.get(name)?)?.pivot_m);
        let left = pivot("hand_left_ik")?;
        let right = pivot("hand_right_ik")?;
        let front = *mesh.bone_by_name.get("handguard")?;
        let rear = *mesh.bone_by_name.get("pistol_grip")?;
        let mut bottom = f32::INFINITY;
        let mut side = f32::NEG_INFINITY;
        for v in &mesh.vertices {
            if v.bone_idx as usize == front {
                bottom = bottom.min(v.pos[1]);
            } else if v.bone_idx as usize == rear {
                side = side.max(v.pos[0]);
            }
        }
        (bottom.is_finite() && side.is_finite()).then_some(Self {
            left,
            right,
            bottom,
            side,
        })
    }
}

/// Solve against the outside of the rendered glove, not its skeleton point.
/// A small overlap keeps the seam closed under pixel filtering.
fn place_glove(
    shoulder: Vec3,
    bend: Vec3,
    width: f32,
    point: Vec3,
    normal: Vec3,
    left: bool,
) -> (Vec3, f32) {
    let mut wrist = point + normal * width;
    let mut roll = 0.;
    for _ in 0..3 {
        let elbow = sleeve_elbow(shoulder, wrist, bend, width * 3.);
        let dir = (wrist - elbow).normalize_or(Vec3::NEG_Z);
        // Bring a full edge of the square to the surface. Project its
        // normal onto the cuff, damping roll when viewed along the arm.
        let (x, y) = wrist_axes(dir, 0.);
        let (s, c) = if left {
            (-normal.dot(x), -normal.dot(y))
        } else {
            (-normal.dot(y), normal.dot(x))
        };
        roll = s.atan2(c.max(0.10));
        let (r, u) = wrist_axes(dir, roll);
        let radius = |dims: [f32; 2]| r.dot(normal).abs() * dims[0] + u.dot(normal).abs() * dims[1];
        let depth = radius(CUFF).max(radius(GLOVE) - TIP * dir.dot(normal));
        wrist = point + normal * (width * depth - 0.005);
    }
    (wrist, roll)
}

/// Smoothly ramps parkour palm IK reach to zero as the closest palm approaches `v.z = -0.18`,
/// reaching `0.0` before the `-0.05` near-plane cutoff so 1P hands never snap in one frame.
pub(crate) fn parkour_palm_release(parkour: f32, palm_cam_z: Option<f32>) -> f32 {
    let s = (parkour * 5.0).min((1.0 - parkour) * 4.0).clamp(0.0, 1.0);
    let base = s * s * (3.0 - 2.0 * s);
    let Some(cam_z) = palm_cam_z else {
        return base;
    };
    if !cam_z.is_finite() {
        return 0.0;
    }
    // Smoothstep fade straddling v.z = -0.18: full reach at <= -0.34, released by >= -0.12 (before -0.05).
    let u = ((-0.12 - cam_z) / 0.22).clamp(0.0, 1.0);
    let z_smooth = u * u * (3.0 - 2.0 * u);
    base * z_smooth
}

fn animated_left_wrist(
    mesh: &BakedGeoMesh,
    mats: &[Mat4; MAX_WEAPON_BONES],
    pose: ViewmodelPose,
    frame: Mat4,
    rest: Vec3,
) -> Vec3 {
    let inv = frame.inverse();
    let slot = |name| {
        bone_world_pos(mesh, mats, name).map(|p| Mat4::from_translation(inv.transform_point3(p)))
    };
    let wrist = crate::infantry::anim::fallback_wrist(
        inv.transform_point3(rest),
        slot("slot_mag"),
        slot("charging_handle"),
        pose.anim.clip,
        pose.reload_progress_01,
    );
    frame.transform_point3(wrist)
}

fn safe_foreground(weapon_model: Mat4, baked: &BakedGeoMesh, hip_near_w: f32) -> Mat4 {
    if hip_near_w <= 0.001 {
        return weapon_model;
    }
    let mut worst_z = f32::NEG_INFINITY;
    for bname in ["receiver", "top_cover"] {
        if let Some(&bidx) = baked.bone_by_name.get(bname) {
            for v in baked.vertices.iter().step_by(3) {
                if v.bone_idx as usize != bidx {
                    continue;
                }
                let cp = weapon_model.transform_point3(Vec3::from_array(v.pos));
                if cp.z > -0.045 {
                    worst_z = worst_z.max(cp.z);
                }
            }
        }
    }
    if worst_z > -0.045 {
        let push_z = ((-0.045 - worst_z) * hip_near_w).clamp(-0.14, 0.0);
        Mat4::from_translation(Vec3::new(0.0, 0.0, push_z)) * weapon_model
    } else {
        weapon_model
    }
}

pub(super) fn project_foreground(point: Vec3, world_fov: f32, hand_fov: f32, wall: f32) -> Vec3 {
    let z = (-point.z).clamp(0.05, 2.5);
    let room = if wall.is_finite() {
        (wall - 0.14).clamp(0.04, z)
    } else {
        z
    };
    let ratio = ((world_fov.clamp(8., 120.) * 0.5).to_radians().tan()
        / (hand_fov * 0.5).to_radians().tan())
    .clamp(0.1, 2.2);
    // Keep the on-screen point stable if the world-space ray starts near a wall.
    (point.truncate() * (ratio * room / z)).extend(-room)
}

pub(super) fn imported_fx(
    cat: &ClientWeaponCatalog,
    ctrl: &InfantryControlState,
    ws: &sector0_protocol::messages::WeaponStateSyncMsg,
    elapsed: f32,
) -> Option<(Vec3, Vec3)> {
    let motion = cat.imported_motion.get(&ws.weapon_id)?;
    let spec = cat.render_spec(&ws.weapon_id)?;
    let input = build_range10_1p_input(
        &ws.weapon_id,
        cat.view_optic(&ws.weapon_id, &ws.equipped_attachments[0]),
        ws.reload_state,
        ctrl,
        cat,
    );
    let eval = evaluate_imported(motion, input, elapsed);
    let model = imported_model(&eval, input, ctrl.viewmodel_pose);
    let [x, y, z] = cat.visual_tip(spec, &ws.equipped_attachments[1]);
    let tip = Vec3::new(-x, y, z) / spec.units_per_meter.max(1.);
    Some((
        model.transform_point3(tip),
        model.transform_point3(motion.port_position),
    ))
}

fn evaluate_imported(
    rmotion: &crate::infantry::range_asset::RangeMotionSet,
    r_in: Range1PInput,
    elapsed_s: f32,
) -> crate::infantry::range_asset::RangeEvalPose {
    use crate::infantry::range_asset::{RangeClip, RangeEvalInput};
    let (clip, phase) = if let Some(ht) = r_in.holster_t {
        let remain = 1. - ht.clamp(0., 1.);
        let draw = rmotion.clip(RangeClip::Draw).duration_s;
        if r_in.draw_elapsed_s < draw * remain {
            (RangeClip::Draw, (r_in.draw_elapsed_s / draw).clamp(0., 1.))
        } else {
            (RangeClip::Holster, ht.clamp(0.0, 1.0))
        }
    } else if r_in.reload_progress_01 > 0.0 || r_in.live.reload != 0 {
        let rc = if r_in.reload_is_empty {
            RangeClip::ReloadEmpty
        } else {
            RangeClip::ReloadTactical
        };
        (rc, r_in.reload_progress_01)
    } else if let Some(ins_s) = r_in.inspect_elapsed_s {
        let dur = rmotion.clip(RangeClip::Inspect).duration_s;
        (RangeClip::Inspect, (ins_s / dur).clamp(0.0, 1.0))
    } else {
        let draw_dur = rmotion.clip(RangeClip::Draw).duration_s;
        if r_in.draw_elapsed_s < draw_dur {
            (
                RangeClip::Draw,
                (r_in.draw_elapsed_s / draw_dur).clamp(0.0, 1.0),
            )
        } else {
            let idle_dur = rmotion.clip(RangeClip::Idle).duration_s;
            (RangeClip::Idle, (elapsed_s / idle_dur).rem_euclid(1.0))
        }
    };
    let fire_dur = rmotion.clip(RangeClip::Fire).duration_s;
    let fire_pulse = if r_in.fire_anim_s < fire_dur {
        (r_in.fire_anim_s / fire_dur).clamp(0.0, 0.999)
    } else {
        1.0
    };
    let step = (r_in.walk_phase / std::f32::consts::TAU).rem_euclid(1.0);
    rmotion.live(
        RangeEvalInput {
            clip,
            phase,
            ads: r_in.ads_01,
            motion: r_in.motion_01,
            sprint: r_in.sprint_01,
            step,
            fire_pulse,
        },
        r_in.hand_return,
        crate::infantry::range_asset::Live {
            shot_age: Some(r_in.fire_anim_s),
            ..r_in.live
        },
    )
}

/// Recover the physical first-person bipod offset in real metric camera space.
/// Exact camera-to-bipod-foot world offset that locks the 1P viewmodel feet onto the world block
/// across hipfire, reload, and 1x ADS while enforcing a pitch-invariant minimum clearance ratio
/// so 4x/8x scoped cameras never drop into the ledge at full `-16°` upward pitch.
pub(crate) fn planted_sight(
    cat: &ClientWeaponCatalog,
    ctrl: &InfantryControlState,
    id: &str,
    equipped: &str,
    reload_state: u8,
    world_fov: f32,
) -> Option<(Vec3, f32)> {
    let motion = cat.imported_motion.get(id)?;
    let optic = cat.view_optic(id, equipped);
    let input = build_range10_1p_input(id, optic, reload_state, ctrl, cat);
    let contact = input.support_contact?;
    let weight = plant_weight(input);
    if weight <= 0. {
        return None;
    }
    let eval = evaluate_imported(motion, input, 0.);
    let local = eval.weapon_body_mat().inverse().transform_point3(contact);
    let pos = imported_model(&eval, input, ctrl.viewmodel_pose).transform_point3(local);
    let magnified = cat
        .attachment_def(optic)
        .is_some_and(|a| a.magnification > 1.5);
    let c = ctrl.customize_blend_01.clamp(0.0, 1.0);
    let cust_smooth = c * c * (3.0 - 2.0 * c);
    let hand_fov = viewmodel_degrees(ctrl.viewmodel_pose.ads_t, cust_smooth, magnified);
    let r_raw = ((world_fov.clamp(8.0, 120.0) * 0.5).to_radians().tan()
        / (hand_fov * 0.5).to_radians().tan())
    .clamp(0.1, 2.2);
    // Pitch-invariant clearance floor at the fixed 16° bipod elevation limit (`sin(16°)`, `cos(16°)`).
    let (s16, c16) = 16_f32.to_radians().sin_cos();
    let r_safe = (0.08 + (-pos.z).max(0.05) * s16) / ((-pos.y).max(0.05) * c16);
    let r = r_raw.max(r_safe);
    let offset = Vec3::new(pos.x * r, pos.y * r, pos.z);
    offset.is_finite().then_some((offset, weight))
}

fn plant_weight(input: Range1PInput) -> f32 {
    use sector0_protocol::messages::{
        BODY_ACTION_BIPOD_DEPLOY, BODY_ACTION_BIPOD_FOLD, BODY_ACTION_BIPOD_REST,
    };
    let u = match input.live.support {
        BODY_ACTION_BIPOD_REST => 1.,
        BODY_ACTION_BIPOD_DEPLOY => input.live.progress,
        BODY_ACTION_BIPOD_FOLD => 1. - input.live.progress,
        _ => return 0.,
    };
    crate::infantry::traversal::smooth((u - 0.59) / 0.38)
}

fn grip_delta(input: Range1PInput, rotation: Quat, eye: Vec3, view: Quat, shift: Vec3) -> Mat4 {
    let raw = Mat4::from_rotation_translation(rotation, input.delta_pos_m);
    let Some(point) = input.support_contact else {
        return raw;
    };
    let w = plant_weight(input);
    if w <= 0. {
        return raw;
    }
    // Bipod legs anchor vertical/lateral muzzle wander on the ledge while transmitting axial
    // rearward recoil punch (+Z) squarely into the shooter's shoulder with crisp pitch & roll torque.
    let pivot = view * (point - eye) + shift;
    let axis = view * Vec3::X;
    let roll_axis = view * Vec3::Z;
    let planted = Quat::from_axis_angle(axis, input.delta_rot_deg.x.to_radians() * 0.64)
        * Quat::from_axis_angle(roll_axis, input.delta_rot_deg.z.to_radians() * 0.04);
    let q = rotation.slerp(planted, w);
    let shoulder_kick = Vec3::new(0.0, 0.0, input.delta_pos_m.z.max(0.0) * 0.92);
    Mat4::from_rotation_translation(
        q,
        input
            .delta_pos_m
            .lerp(pivot - planted * pivot + shoulder_kick, w),
    )
}

fn imported_model(
    rpose: &crate::infantry::range_asset::RangeEvalPose,
    r_in: Range1PInput,
    pose: ViewmodelPose,
) -> Mat4 {
    let eye = rpose.eye_pos_1p();
    let frame_up = rpose.view_rotation();
    let wj = rpose.joints[crate::infantry::range_asset::RANGE_BONE_COUNT];
    let mut base_pos = frame_up * (wj.p - eye);
    let base_rot = (frame_up * wj.q).normalize();
    if r_in.optic_eye_delta_body.length_squared() > 1e-8 && pose.ads_t > 0.001 {
        base_pos += (base_rot * r_in.optic_eye_delta_body) * pose.ads_t;
    }
    let d_rot = Quat::from_euler(
        EulerRot::YXZ,
        r_in.delta_rot_deg.y.to_radians(),
        r_in.delta_rot_deg.x.to_radians(),
        r_in.delta_rot_deg.z.to_radians(),
    );
    let delta_m = grip_delta(
        r_in,
        d_rot,
        eye,
        frame_up,
        base_pos - frame_up * (wj.p - eye),
    );
    delta_m * Mat4::from_rotation_translation(base_rot, base_pos)
}

/// A freed hand tracks the projected edge while visible and follows through
/// below the camera when it passes the lip. Never send it back to a hidden grip.
// Solve the support plane against the actual square cuff and end cap.
// A constant wrist height floats whenever the forearm changes angle.
fn seat_support_glove(
    pose: ViewmodelPose,
    wrist: Vec3,
    width: f32,
    roll: f32,
    elbow: impl Fn(Vec3) -> Vec3,
) -> Vec3 {
    let Some((point, normal)) = pose.left_surface else {
        return wrist;
    };
    let strength =
        pose.traversal.left * parkour_palm_release(pose.traversal.phase, pose.palm_cam_z);
    if strength <= 0.
        || !matches!(
            pose.traversal.kind,
            Some(
                sector0_protocol::parkour::Move::Vault1B
                    | sector0_protocol::parkour::Move::Mantle1B
            )
        )
    {
        return wrist;
    }
    let mut at = wrist;
    for _ in 0..3 {
        let dir = (at - elbow(at)).normalize_or(Vec3::NEG_Z);
        let (r, u) = wrist_axes(dir, roll);
        let extent = |wh: [f32; 2]| r.dot(normal).abs() * wh[0] + u.dot(normal).abs() * wh[1];
        let clearance = width * extent(CUFF).max(extent(GLOVE) - TIP * dir.dot(normal));
        at += normal * (clearance - normal.dot(at - point)).clamp(-0.055, 0.055);
    }
    // Never let the trailing corner fall through on approach or release.
    let gap = (at - wrist).dot(normal);
    let touch = crate::infantry::traversal::smooth(strength / 0.32);
    wrist.lerp(at, if gap > 0. { touch } else { strength })
}

fn support_wrist(pose: ViewmodelPose, wrist: Vec3, side: f32) -> Vec3 {
    let g = pose.traversal;
    let reach = if side < 0. { g.left } else { g.right };
    if reach <= 0. && g.weight <= 0. {
        return wrist;
    }
    let follow = Vec3::new(side * 0.27, -0.39 - 0.14 * g.load, -0.36);
    let at = pose.palms.map_or(follow, |pair| {
        let w = parkour_palm_release(g.phase, pose.palm_cam_z);
        let projected = pair[usize::from(side < 0.)];
        if g.kind != Some(sector0_protocol::parkour::Move::Climb2B) {
            let z = pose.palm_cam_z.unwrap_or(-0.43);
            let (surface, normal) = pose
                .left_surface
                .unwrap_or((projected * (-z / 0.43), Vec3::Y));
            return follow.lerp(surface + normal * 0.105, w);
        }
        let point = projected + Vec3::new(0., 0.035, 0.026);
        follow.lerp(
            point.clamp(Vec3::new(-0.56, -0.65, -0.62), Vec3::new(0.56, 0.29, -0.17)),
            w,
        )
    });
    let slide = if matches!(
        g.kind,
        Some(sector0_protocol::parkour::Move::Vault1B | sector0_protocol::parkour::Move::Mantle1B)
    ) && side < 0.
    {
        g.weight
    } else if g.kind == Some(sector0_protocol::parkour::Move::Climb2B) {
        0.65 * g.weight
    } else {
        0.
    };
    wrist.lerp(follow, slide).lerp(at, reach)
}

#[cfg(test)]
pub(super) fn preview_carry(
    id: &str,
    cat: &ClientWeaponCatalog,
    ctrl: &InfantryControlState,
    mesh: &BakedGeoMesh,
    clips: &WeaponAnimSet,
    imported: Option<&crate::infantry::range_asset::RangeMotionSet>,
    stow: Option<f32>,
    clock: f32,
) -> (Mat4, Vec<GeoVertex>, Vec<u32>, f32, Vec<Mat4>) {
    let mut pose = ctrl.viewmodel_pose;
    if !mesh.bone_by_name.contains_key("arsenal20") {
        pose.mag_sample = crate::infantry::mag_inspect::sample(mesh, pose.check_elapsed);
    }
    if let Some(t) = stow {
        pose.pos_m += Vec3::new(0.05, -0.46, -0.07) * t * t;
        pose.rot_deg += Vec3::new(-29., -8., 12.) * t * t;
        pose.anim.clip = ActiveWeaponClip::PutAway;
        pose.anim.time_s = 0.38 * t;
    }
    let fov = viewmodel_degrees(pose.ads_t, 0., false);
    if let Some(motion) = imported {
        let mut input = build_range10_1p_input(id, "", 0, ctrl, cat);
        input.holster_t = stow;
        input.reload_progress_01 = pose.reload_progress_01;
        input.reload_is_empty = pose.reload_is_empty;
        let evaluated = evaluate_imported(motion, input, clock);
        let model = imported_model(&evaluated, input, pose);
        let (v, i) = build_range10_1p_arms(
            &evaluated,
            input,
            pose,
            Some(false),
            None,
            70.,
            0.,
            0.,
            0.,
            None,
        );
        return (model, v, i, fov, evaluated.bone_mats.to_vec());
    }
    let mats = evaluate_weapon_bones(mesh, clips, pose.anim);
    let r = pose.rot_deg;
    let rot = Quat::from_euler(
        EulerRot::YXZ,
        r.y.to_radians(),
        r.x.to_radians(),
        r.z.to_radians(),
    );
    let model = Mat4::from_scale_rotation_translation(
        Vec3::splat(weapon_1p_scale(id, cat)),
        rot,
        pose.pos_m,
    );
    let frame = mats[mesh.bone_by_name["weapon_body"]];
    let at = |n| bone_world_pos(mesh, &mats, n).unwrap();
    let (v, i) = first_person_arms(
        pose,
        rot,
        model,
        frame,
        at("hand_right_ik"),
        at("hand_left_ik"),
        None,
        1.28,
        PalmContacts::from_mesh(mesh),
        None,
        None,
        70.,
        0.,
        0.,
        0.,
    );
    (model * frame, v, i, fov, mats.to_vec())
}

#[cfg(test)]
pub(super) fn preview_unarmed(
    body: &[Mat4; 17],
    view: Quat,
    eye: Vec3,
) -> (Vec<GeoVertex>, Vec<u32>) {
    let (mut v, mut i) = (Vec::new(), Vec::new());
    let at = |n: usize| view.inverse() * (body[n].w_axis.truncate() - eye);
    for a in [5, 8] {
        let w = at(a + 2);
        let e = at(a + 1);
        emit_connected_limb(
            &mut v,
            &mut i,
            at(a),
            e,
            w - (w - e).normalize_or_zero() * (0.10 * TIP),
            0.10,
            0.,
            None,
        );
    }
    (v, i)
}

pub(super) fn viewmodel_degrees(ads: f32, customize: f32, magnified: bool) -> f32 {
    // Change the framing of the foreground only. Keep the world camera,
    // the authored motion, magnified lens calibration and item scale intact.
    let focus = if magnified || !ads.is_finite() {
        0.
    } else {
        ads.clamp(0., 1.)
    };
    70. - 6.5 * customize - 12. * focus * (1. - customize)
}

#[allow(clippy::too_many_arguments)]
fn first_person_arms(
    pose: ViewmodelPose,
    weapon_rot: Quat,
    weapon_model: Mat4,
    frame: Mat4,
    r_base_local: Vec3,
    l_base_local: Vec3,
    bolt_knob_local: Option<Vec3>,
    bolt_cycle_dur_s: f32,
    contacts: Option<PalmContacts>,
    player_slim: Option<bool>,
    body_shoulders_cam: Option<[Vec3; 2]>,
    base_world_fov_deg: f32,
    prone_t: f32,
    cust_t: f32,
    look_pitch_deg: f32,
) -> (Vec<GeoVertex>, Vec<u32>) {
    let ads = pose.ads_t;
    let bolt_hand_w = if pose.anim.clip == ActiveWeaponClip::BoltCycle && bolt_knob_local.is_some() {
        let u = (pose.anim.time_s / bolt_cycle_dur_s.max(0.1)).clamp(0.0, 1.0);
        let s0 = ((u - 0.06) / 0.18).clamp(0.0, 1.0);
        let s1 = ((0.94 - u) / 0.18).clamp(0.0, 1.0);
        (s0 * s0 * (3.0 - 2.0 * s0)) * (s1 * s1 * (3.0 - 2.0 * s1))
    } else {
        0.0
    };
    let mut r_target_local =
        r_base_local + frame.transform_vector3(Vec3::new(0.004, -0.012, 0.008));
    if bolt_hand_w > 0.001 && let Some(knob) = bolt_knob_local {
        let clear_x = (1.0 - bolt_hand_w) * bolt_hand_w * 4.0 * 0.048;
        let bolt_target = knob + frame.transform_vector3(Vec3::new(0.014 + clear_x, -0.008, 0.010));
        r_target_local = r_target_local.lerp(bolt_target, bolt_hand_w);
    }
    let r_hand = weapon_model.transform_point3(r_target_local);
    // Move only the extended resting pose back along the model. Let go
    // of this correction when the animation brings the hands together.
    let extension = (r_base_local - l_base_local).dot(frame.transform_vector3(Vec3::Z));
    let t = ((extension - 0.20) / 0.18).clamp(0., 1.);
    let extended = t * t * (3. - 2. * t);
    let tuck = 0.112 * extended;
    let l_hand = weapon_model.transform_point3(
        l_base_local
            + frame.transform_vector3(Vec3::new(-0.037, -0.059 + 0.004 * ads, 0.010 + tuck)),
    );

    let recoil_push = Vec3::new(0.0, 0.0, pose.recoil_z_m * 0.55);
    let default_r_shoulder =
        Vec3::new(0.27, -0.35, 0.06).lerp(Vec3::new(0.22, -0.30, 0.04), ads) + recoil_push;
    // Bring the elbow down and in for long items, especially when
    // rotating the model for inspection. Keep close hand poses intact.
    let default_l_shoulder = Vec3::new(-0.27, -0.36, 0.02)
        .lerp(Vec3::new(-0.145, -0.49, 0.02), extended)
        .lerp(Vec3::new(-0.19, -0.33, -0.04), ads)
        + recoil_push;
    let (r_shoulder, l_shoulder, inv_fov_ratio) = resolve_body_anchored_shoulders(
        default_r_shoulder,
        default_l_shoulder,
        body_shoulders_cam,
        base_world_fov_deg,
        look_pitch_deg,
        ads,
        prone_t,
        cust_t,
    );

    let ld = ((look_pitch_deg - 20.0) / 50.0).clamp(0.0, 1.0);
    let look_down_01 = ld * ld * (3.0 - 2.0 * ld);
    let hip_arm_scale = 0.62 + ((0.86 * inv_fov_ratio).clamp(0.62, 0.90) - 0.62) * look_down_01;
    let arm_scale = hip_arm_scale * (1.0 - ads) + 0.52 * ads;
    let half_w = 0.125 * arm_scale;
    // Keep IK segment length decoupled from look-down sleeve thickness (Java WeaponWorldRenderer parity)
    // so looking straight down never crams oversized bones into a hairpin elbow singularity.
    let ik_scale = 0.62 * (1.0 - ads) + 0.52 * ads;
    let seg = 3. * (0.125 * ik_scale);
    let r_lift = contacts.map_or(0.0, |c| {
        let r = frame.inverse().transform_point3(r_base_local);
        let u = ((r.y - c.right.y - 0.035) / 0.10).clamp(0.0, 1.0);
        u * u * (3.0 - 2.0 * u)
    });
    let r_action_w = bolt_hand_w.max(r_lift);
    let mut right_roll = (-16.0_f32 + 26.0 * r_action_w).to_radians();
    let mut left_roll = (18.0_f32).to_radians();
    let pitch_rad = look_pitch_deg.to_radians();
    let gravity_down = Vec3::new(0.0, -pitch_rad.cos(), -pitch_rad.sin());
    let look_down_pole_w = look_down_01 * (1.0 - ads * 0.85) * (1.0 - prone_t) * (1.0 - cust_t);
    let r_bend = (weapon_rot * Vec3::new(0.24 + 0.24 * r_action_w, -0.34 + 0.14 * r_action_w, 0.38))
        .lerp(
            Vec3::new(0.62, -0.18, 0.22) + gravity_down * 0.22,
            look_down_pole_w,
        );
    let l_bend = (weapon_rot * Vec3::new(-0.18, -0.40, 0.33))
        .lerp(Vec3::new(-0.105, -0.48, 0.24), extended * 0.8)
        .lerp(
            Vec3::new(-0.68, -0.20, 0.22) + gravity_down * 0.22,
            look_down_pole_w,
        );
    let (r_hand, l_hand) = if let Some(c) = contacts {
        let prop = weapon_model * frame;
        let inv = frame.inverse();
        let l = inv.transform_point3(l_base_local);
        let r = inv.transform_point3(r_base_local);
        // Release smoothly when the authored clip moves a hand away.
        let weight = |distance: f32| {
            let t = ((distance - 0.065) / 0.065).clamp(0., 1.);
            1. - t * t * (3. - 2. * t)
        };
        let (right, right_angle) = place_glove(
            r_shoulder,
            r_bend,
            half_w,
            prop.transform_point3(Vec3::new(c.side, r.y - 0.022, r.z + 0.009)),
            prop.x_axis.truncate().normalize_or(Vec3::X),
            false,
        );
        let (left, left_angle) = place_glove(
            l_shoulder,
            l_bend,
            half_w,
            prop.transform_point3(Vec3::new(l.x - 0.010, c.bottom, l.z + 0.020 + tuck * 0.77)),
            -prop.y_axis.truncate().normalize_or(Vec3::Y),
            true,
        );
        let rw = weight(r.distance(c.right)) * (1.0 - bolt_hand_w);
        // Pump-action fire clips slide handguard + hand_left_ik purely along Z; keep palm flush on
        // the bottom rail instead of fading into the detached fallback mid-stroke.
        let pump_slide = matches!(
            pose.anim.clip,
            ActiveWeaponClip::Fire | ActiveWeaponClip::FireAds | ActiveWeaponClip::FireLastRound
        ) && (l.x - c.left.x).abs() < 0.005
            && (l.y - c.left.y).abs() < 0.005;
        let lw = if pump_slide {
            1.0
        } else {
            weight(l.distance(c.left))
        };
        right_roll += (right_angle - right_roll) * rw * (1. - pose.traversal.right);
        left_roll += (left_angle - left_roll) * lw * (1. - pose.traversal.left);
        (r_hand.lerp(right, rw), l_hand.lerp(left, lw))
    } else {
        (r_hand, l_hand)
    };
    let r_hand = support_wrist(pose, r_hand, 1.);
    let mut l_hand = support_wrist(pose, l_hand, -1.);
    if let Some(check) = pose.mag_sample {
        let prop = weapon_model * frame;
        let (wrist, angle) = place_glove(
            l_shoulder,
            l_bend,
            if player_slim == Some(true) {
                half_w * 0.86
            } else {
                half_w
            },
            prop.transform_point3(check.grip),
            prop.transform_vector3(check.normal)
                .normalize_or(Vec3::NEG_X),
            true,
        );
        let normal = prop
            .transform_vector3(check.normal)
            .normalize_or(Vec3::NEG_X);
        l_hand = check.wrist(l_hand, wrist - normal * 0.027, Vec3::NEG_Y);
        left_roll += (angle - left_roll) * check.grasp;
    }
    // Decoupled heavy-recoil hand lag (shotguns): hands trail slightly behind the weapon's
    // sharp initial kick and catch up smoothly during the heavy return (`0` on all rifles).
    let hand_lag_offset = if pose.hand_lag_z_m.abs() > 1e-5 || pose.hand_lag_pitch_deg.abs() > 1e-4
    {
        Vec3::new(
            0.0,
            (pose.hand_lag_pitch_deg * 0.0014).clamp(-0.022, 0.022),
            (pose.hand_lag_z_m * 0.65).clamp(-0.032, 0.032),
        )
    } else {
        Vec3::ZERO
    };
    let r_hand = r_hand + hand_lag_offset * 0.85;
    let l_hand = l_hand + hand_lag_offset;
    let r_elbow = sleeve_elbow(r_shoulder, r_hand, r_bend, seg);
    let l_hand = seat_support_glove(
        pose,
        l_hand,
        if player_slim == Some(true) {
            half_w * 0.86
        } else {
            half_w
        },
        left_roll,
        |w| sleeve_elbow(l_shoulder, w, l_bend, seg),
    );
    let l_elbow = sleeve_elbow(l_shoulder, l_hand, l_bend, seg);

    let mut arm_verts = Vec::with_capacity(ARM_MAX_VERTS);
    let mut arm_idxs = Vec::with_capacity(ARM_MAX_INDICES);
    let arm_w = if player_slim == Some(true) {
        half_w * 0.86
    } else {
        half_w
    };
    emit_connected_limb(
        &mut arm_verts,
        &mut arm_idxs,
        r_shoulder,
        r_elbow,
        r_hand,
        arm_w,
        right_roll,
        player_slim.map(|slim| (false, slim)),
    );
    emit_connected_limb(
        &mut arm_verts,
        &mut arm_idxs,
        l_shoulder,
        l_elbow,
        l_hand,
        arm_w,
        left_roll,
        player_slim.map(|slim| (true, slim)),
    );
    (arm_verts, arm_idxs)
}

/// Weapon-space wrist shift & wrist roll when an underbarrel grip with `hand_left_ik` is equipped.
pub(crate) fn resolve_grip_hand_override(
    grip_id: &str,
    grip_baked: &BakedGeoMesh,
    weapon_baked: &BakedGeoMesh,
    bone_mats: &[Mat4],
    rest_wrist_l_body: Vec3,
) -> Option<(Vec3, f32, Vec3)> {
    let h_idx = *grip_baked.bone_by_name.get("hand_left_ik")?;
    let grip_local = grip_baked.bones.get(h_idx)?.pivot_m;
    if !grip_local.is_finite() {
        return None;
    }
    let ub_idx = *weapon_baked.bone_by_name.get("slot_underbarrel")?;
    let ub_bone = weapon_baked.bones.get(ub_idx)?;
    let mat_idx = if ub_idx >= crate::infantry::range_asset::RANGE_PART_COUNT
        && let Some(p) = ub_bone.parent
        && p > 0
    {
        p
    } else {
        ub_idx
    };
    let ub_mat = bone_mats
        .get(mat_idx.min(MAX_WEAPON_BONES - 1))
        .copied()
        .unwrap_or(Mat4::IDENTITY);
    // Track moving fore-ends (e.g. Mossberg 590 pump bone 6) so the hand stays glued during pump strokes.
    let expected_rest_body = ub_mat.transform_point3(rest_wrist_l_body);
    let local_shift = Vec3::new(
        (grip_local.x + 0.014).clamp(-0.045, 0.035),
        (grip_local.y * 0.85).clamp(-0.065, 0.010),
        (grip_local.z + (ub_bone.pivot_m.z - rest_wrist_l_body.z)).clamp(-0.055, 0.055),
    );
    let body_shift = ub_mat.transform_vector3(local_shift);
    let roll_rad = match grip_id {
        "grip_rk1_vert" => 44.0_f32.to_radians(),
        "grip_b25u_canted" => 36.0_f32.to_radians(),
        "grip_se5_express" => 24.0_f32.to_radians(),
        "grip_afg2_angled" => 22.0_f32.to_radians(),
        _ => 26.0_f32.to_radians(),
    };
    Some((body_shift, roll_rad, expected_rest_body))
}

#[allow(clippy::too_many_arguments)]
fn build_range10_1p_arms(
    rpose: &crate::infantry::range_asset::RangeEvalPose,
    r_in: Range1PInput,
    pose: ViewmodelPose,
    player_slim: Option<bool>,
    body_shoulders_cam: Option<[Vec3; 2]>,
    base_world_fov_deg: f32,
    prone_t: f32,
    cust_t: f32,
    look_pitch_deg: f32,
    grip_override: Option<(Vec3, f32, Vec3)>,
) -> (Vec<GeoVertex>, Vec<u32>) {
    use crate::infantry::range_asset::{RANGE_BONE_COUNT, bone};

    let ads_t = pose.ads_t;
    let eye = rpose.eye_pos_1p();
    let frame_up = rpose.view_rotation();
    let wj = rpose.joints[RANGE_BONE_COUNT];
    let base_rot = (frame_up * wj.q).normalize();
    let optic_shift = if r_in.optic_eye_delta_body.length_squared() > 1e-8 && ads_t > 0.001 {
        (base_rot * r_in.optic_eye_delta_body) * ads_t
    } else {
        Vec3::ZERO
    };
    let d_rot = Quat::from_euler(
        EulerRot::YXZ,
        r_in.delta_rot_deg.y.to_radians(),
        r_in.delta_rot_deg.x.to_radians(),
        r_in.delta_rot_deg.z.to_radians(),
    );
    let delta_m = grip_delta(r_in, d_rot, eye, frame_up, optic_shift);
    let to_cam = |p: Vec3| -> Vec3 { delta_m.transform_point3(frame_up * (p - eye) + optic_shift) };

    let r_sh_raw = to_cam(rpose.joints[bone::SHOULDER_R].p);
    let r_el_raw = to_cam(rpose.joints[bone::ELBOW_R].p);
    let mut r_wr = support_wrist(pose, to_cam(rpose.joints[bone::WRIST_R].p), 1.);
    let l_sh_raw = to_cam(rpose.joints[bone::SHOULDER_L].p);
    let l_el_raw = to_cam(rpose.joints[bone::ELBOW_L].p);
    let mut l_wr = support_wrist(pose, to_cam(rpose.joints[bone::WRIST_L].p), -1.);
    // The avatar has a longer hand than the foreground skin. Project the
    // animated leading round onto the actual square palm used by the renderer.
    if let Some((point, left, weight)) = rpose.feed_grip {
        let target = to_cam(wj.p + wj.q * point);
        let width = 0.096 * (1. - 0.14 * ads_t.clamp(0., 1.))
            * if player_slim == Some(true) { 0.86 } else { 1. };
        let (wrist, elbow, roll) = if left {
            (&mut l_wr, l_el_raw, 16.0_f32)
        } else {
            (&mut r_wr, r_el_raw, -12.0_f32)
        };
        let mut tip = *wrist;
        for _ in 0..4 {
            let dir = (tip - elbow).normalize_or(Vec3::NEG_Z);
            let (r, u) = wrist_axes(dir, roll.to_radians());
            let rel = target - tip;
            let x = width * GLOVE[0];
            let y = width * GLOVE[1];
            let closest = r * rel.dot(r).clamp(-x, x) + u * rel.dot(u).clamp(-y, y)
                + dir * rel.dot(dir).clamp(0.008, width * TIP);
            tip += rel - closest;
        }
        *wrist += (tip - *wrist).clamp_length_max(0.102) * weight;
    }
    let planted = pose.traversal.weight.max(r_in.shoulder_lock);
    let fixed = |idx: usize| frame_up * (rpose.joints[idx].p - eye);

    // Anchor shoulders to the look-down 1P torso only when pitching downward (>10 deg).
    let (r_sh, l_sh, _inv_fov) = resolve_body_anchored_shoulders(
        r_sh_raw.lerp(fixed(bone::SHOULDER_R), planted),
        l_sh_raw.lerp(fixed(bone::SHOULDER_L), planted),
        body_shoulders_cam,
        base_world_fov_deg,
        look_pitch_deg,
        ads_t,
        prone_t,
        cust_t,
    );
    let elbow = |sh: Vec3, raw_sh: Vec3, wr: Vec3, raw: Vec3, side: f32| {
        let w = planted.max(crate::infantry::traversal::smooth(
            sh.distance(raw_sh) / 0.07,
        ));
        let pole = raw.lerp(sh + Vec3::new(side * 0.35, -0.59, 0.13), planted);
        raw.lerp(solve_two_bone_ik(sh, wr, pole, 0.375, 0.375), w)
    };

    let base_hw = 0.096 * (1.0 - 0.14 * ads_t.clamp(0.0, 1.0));
    let arm_w = if player_slim == Some(true) {
        base_hw * 0.86
    } else {
        base_hw
    };
    let mirror_roll_w = if r_in.left_shoulder_t.is_finite() {
        r_in.left_shoulder_t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut right_roll = (-12.0_f32 - 4.0 * mirror_roll_w).to_radians();
    let mut left_roll = (16.0_f32 - 4.0 * mirror_roll_w).to_radians();
    let support_is_right = r_in.live.left_hand && r_in.live.swap.is_none();
    // Dynamically shift the support hand onto equipped underbarrel grips whenever resting on the
    // fore-end (left hand right-handed, right hand mirrored when left-handed).
    let mut grip_hold_w = 0.0_f32;
    if let Some((mut body_shift, mut target_roll, mut expected_rest_body)) = grip_override
        && r_in.live.swap.is_none()
        && pose.mag_sample.is_none()
        && rpose.feed_grip.is_none()
        && pose.traversal.weight < 0.05
    {
        let wr_idx = if support_is_right {
            bone::WRIST_R
        } else {
            bone::WRIST_L
        };
        if support_is_right {
            body_shift.x = -body_shift.x;
            expected_rest_body.x = -expected_rest_body.x;
            target_roll = -target_roll;
        }
        let wrist_body = wj.q.inverse() * (rpose.joints[wr_idx].p - wj.p);
        let dist = wrist_body.distance(expected_rest_body);
        let hand_on_forend = 1.0 - crate::infantry::traversal::smooth((dist - 0.025) / 0.065);
        let cust_fade = 1.0 - crate::infantry::traversal::smooth(cust_t / 0.15);
        grip_hold_w = (hand_on_forend * cust_fade).clamp(0.0, 1.0);
        if grip_hold_w > 1e-4 {
            let shifted_world = rpose.joints[wr_idx].p + wj.q * (body_shift * grip_hold_w);
            let shifted_cam = support_wrist(
                pose,
                to_cam(shifted_world),
                if support_is_right { 1. } else { -1. },
            );
            if support_is_right {
                r_wr = r_wr.lerp(shifted_cam, grip_hold_w);
                right_roll += (target_roll - right_roll) * grip_hold_w;
            } else {
                l_wr = l_wr.lerp(shifted_cam, grip_hold_w);
                left_roll += (target_roll - left_roll) * grip_hold_w;
            }
        }
    }
    let r_el = if support_is_right && grip_hold_w > 1e-4 {
        let ik_el = solve_two_bone_ik(
            r_sh,
            r_wr,
            r_el_raw.lerp(r_sh + Vec3::new(0.35, -0.62, 0.13), 0.55),
            0.375,
            0.375,
        );
        elbow(r_sh, r_sh_raw, r_wr, r_el_raw, 1.).lerp(ik_el, grip_hold_w)
    } else {
        elbow(r_sh, r_sh_raw, r_wr, r_el_raw, 1.)
    };
    if let Some(check) = pose.mag_sample {
        let prop = imported_model(rpose, r_in, pose);
        let (wrist, angle) = place_glove(
            l_sh,
            Vec3::new(-0.35, -0.59, 0.13),
            arm_w,
            prop.transform_point3(check.grip),
            prop.transform_vector3(check.normal)
                .normalize_or(Vec3::NEG_X),
            true,
        );
        l_wr = check.wrist(l_wr, wrist, Vec3::NEG_Y);
        left_roll += (angle - left_roll) * check.grasp;
    }
    let l_wr = seat_support_glove(pose, l_wr, arm_w, left_roll, |w| {
        elbow(l_sh, l_sh_raw, w, l_el_raw, -1.)
    });
    let l_el = if !support_is_right && grip_hold_w > 1e-4 {
        let ik_el = solve_two_bone_ik(
            l_sh,
            l_wr,
            l_el_raw.lerp(l_sh + Vec3::new(-0.35, -0.62, 0.13), 0.55),
            0.375,
            0.375,
        );
        elbow(l_sh, l_sh_raw, l_wr, l_el_raw, -1.).lerp(ik_el, grip_hold_w)
    } else {
        elbow(l_sh, l_sh_raw, l_wr, l_el_raw, -1.)
    };
    // During dramatic cross-body reloads (e.g. LMG belt/lid), anchor the shoulder root
    // strictly outward-downward-behind the camera near plane toward the anatomical shoulder
    // socket so the upper sleeve neither slices open nor swings across the camera lens.
    let anchor_behind_near = |sh: Vec3, el: Vec3, side: f32| -> Vec3 {
        if look_pitch_deg < 20.0 && cust_t < 0.05 && sh.z < 0.08 && el.z < sh.z - 0.04 {
            let socket = Vec3::new(
                if side < 0.0 {
                    sh.x.min(-0.30)
                } else {
                    sh.x.max(0.30)
                },
                sh.y.min(-0.34),
                0.10,
            );
            let back = (socket - sh).normalize_or(Vec3::Z);
            if back.z > 0.15 {
                let extra = ((0.10 - sh.z) / back.z).clamp(0.0, 0.30);
                let out = sh + back * extra;
                return Vec3::new(
                    if side < 0.0 {
                        out.x.min(-0.28)
                    } else {
                        out.x.max(0.28)
                    },
                    out.y.min(-0.32),
                    out.z,
                );
            }
        }
        sh
    };
    let r_sh = anchor_behind_near(r_sh, r_el, 1.0);
    let l_sh = anchor_behind_near(l_sh, l_el, -1.0);

    let mut arm_verts = Vec::with_capacity(ARM_MAX_VERTS);
    let mut arm_idxs = Vec::with_capacity(ARM_MAX_INDICES);
    emit_connected_limb(
        &mut arm_verts,
        &mut arm_idxs,
        r_sh,
        r_el,
        r_wr,
        arm_w,
        right_roll,
        player_slim.map(|slim| (false, slim)),
    );
    emit_connected_limb(
        &mut arm_verts,
        &mut arm_idxs,
        l_sh,
        l_el,
        l_wr,
        arm_w,
        left_roll,
        player_slim.map(|slim| (true, slim)),
    );
    (arm_verts, arm_idxs)
}

#[allow(clippy::too_many_arguments)]
fn draw_viewmodel_1p(
    mut commands: Commands,
    view: ViewQuery<&ViewTarget>,
    mut extracted: ResMut<ExtractedViewmodelRes>,
    sky: Option<Res<ExtractedSky>>,
    hdr_env: Option<Res<super::hdr_lighting::ExtractedHdrEnv>>,
    dyn_lights: Option<Res<super::light_cluster::ExtractedDynamicLights>>,
    hdr_target: Option<Res<Sector0HdrTarget>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    gpu_opt: Option<ResMut<ViewmodelGpuState>>,
    mut details: super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    extracted.1 = LiveScopeProjection::default();
    if !extracted.0.active {
        publish_customize_rail_anchors([None; 5]);
        return;
    }
    let target = view.into_inner();
    let tex_size = target.main_texture().size();
    let target_size = UVec2::new(tex_size.width.max(1), tex_size.height.max(1));
    let use_hdr = extracted.0.config.resolve().use_hdr_pipeline && hdr_target.is_some();
    let size = if let (true, Some(hdr)) = (use_hdr, hdr_target.as_deref()) {
        hdr.size.max(UVec2::ONE)
    } else {
        target_size
    };
    let wgpu_dev = device.wgpu_device();
    let wgpu_queue: &wgpu::Queue = &queue;

    if gpu_opt.is_none() {
        commands.insert_resource(create_viewmodel_gpu(wgpu_dev, wgpu_queue, size));
        return;
    }
    let Some(mut gpu) = gpu_opt else {
        return;
    };
    if gpu.depth_size != size {
        let (dt, dv) = create_depth_target(wgpu_dev, size);
        gpu.depth_tex = dt;
        gpu.depth_view = dv;
        gpu.depth_size = size;
    }
    if !gpu.flash_loaded_from_disk {
        gpu.flash_loaded_from_disk = true;
        if let Some((rgba, fw, fh)) = load_muzzle_flash_atlas(&extracted.0.assets_root) {
            gpu.flash_tex_bg = create_texture_bind_group(
                wgpu_dev,
                wgpu_queue,
                &gpu.tex_bgl,
                &gpu.sampler,
                &rgba,
                fw,
                fh,
                "sector0_viewmodel_flash_atlas_png",
            );
        }
    }

    if !use_hdr {
        let fmt = target.main_texture_format();
        if gpu.off_pipe.as_ref().is_none_or(|(f, ..)| *f != fmt) {
            let (p, fp, bg) =
                create_viewmodel_pipelines(wgpu_dev, &gpu.shader, &gpu.u_bgl, &gpu.tex_bgl, fmt);
            gpu.off_pipe = Some((fmt, p, fp, bg));
        }
    }

    // Ensure main weapon & equipped attachments are baked and cached on GPU.
    let item = extracted.0.item;
    let bench = extracted.0.bench;
    let radio = extracted.0.radio;
    let folder = if radio.is_some() {
        "equipment"
    } else if let Some(v) = bench {
        v.folder()
    } else if let Some((device, ..)) = extracted.0.display {
        device.folder()
    } else {
        item.map_or("weapons", |u| u.kind.folder())
    };
    let wkey = format!("{folder}:{}", extracted.0.weapon_id);
    let tray = bench
        .and_then(|v| v.tray)
        .map(|t| (t, t.layout(size.x as f32, size.y as f32)));
    if let Some((t, _)) = tray {
        for card in t.catalog.items.iter().skip(1) {
            let key = format!("ordnance:{}", card.id);
            if !gpu.meshes.contains_key(&key) {
                let mesh = load_weapon_or_attach_mesh(
                    wgpu_dev,
                    wgpu_queue,
                    &gpu.tex_bgl,
                    &gpu.sampler,
                    &extracted.0.assets_root,
                    "ordnance",
                    &card.id,
                    true,
                );
                gpu.meshes.insert(key, mesh);
            }
        }
    }
    if !gpu.meshes.contains_key(&wkey) {
        let loaded = load_weapon_or_attach_mesh(
            wgpu_dev,
            wgpu_queue,
            &gpu.tex_bgl,
            &gpu.sampler,
            &extracted.0.assets_root,
            folder,
            &extracted.0.weapon_id,
            true,
        );
        gpu.meshes.insert(wkey.clone(), loaded);
    }
    for att in &extracted.0.attachments {
        if att.is_empty() {
            continue;
        }
        let akey = format!("attach:{att}");
        if !gpu.meshes.contains_key(&akey) {
            let loaded = load_weapon_or_attach_mesh(
                wgpu_dev,
                wgpu_queue,
                &gpu.tex_bgl,
                &gpu.sampler,
                &extracted.0.assets_root,
                "weapons/attachments",
                att,
                false,
            );
            gpu.meshes.insert(akey, loaded);
        }
    }

    // Evaluate Range-10 motion pose if this weapon uses a Range-10 bundle (`ak12_2023`, `s0_ember`).
    let range10_eval: Option<(crate::infantry::range_asset::RangeEvalPose, Range1PInput)> = if radio
        .is_none()
        && bench.is_none()
        && item.is_none()
        && extracted.0.display.is_none()
        && let Some(r_in) = extracted.0.range10_in
        && let Some(Some(wmesh)) = gpu.meshes.get(&wkey)
        && let Some(ref rmotion) = wmesh.range10
    {
        let rpose = evaluate_imported(rmotion, r_in, extracted.0.elapsed_s);
        Some((rpose, r_in))
    } else {
        None
    };

    // Evaluate 48-bone animation palette for the active firearm.
    let mut bone_mats: [Mat4; MAX_WEAPON_BONES] = if let Some((ref rpose, _)) = range10_eval {
        rpose.bone_mats
    } else if let Some(Some(wmesh)) = gpu.meshes.get(&wkey)
        && let Some(ref baked) = wmesh.baked
    {
        if let Some(pose) = radio {
            pose.bones(baked)
        } else if let Some(view) = bench {
            let mut mats = evaluate_weapon_bones(baked, &wmesh.anims, extracted.0.pose.anim);
            crate::tactical::presentation::Motion {
                phase: view.phase,
                ..Default::default()
            }
            .apply(baked, &mut mats);
            mats
        } else if let Some(action) = item {
            action.bones(baked, &wmesh.anims)
        } else if let Some((_, _, _, carry)) = extracted.0.display {
            // Animate 1P carried device bones (grenade pin_ring, safety_spoon, controller sticks, visor).
            let mut mats = [Mat4::IDENTITY; MAX_WEAPON_BONES];
            let src = carry.bones(baked);
            let n = src.len().min(MAX_WEAPON_BONES);
            mats[..n].copy_from_slice(&src[..n]);
            mats
        } else {
            evaluate_weapon_bones(baked, &wmesh.anims, extracted.0.pose.anim)
        }
    } else {
        [Mat4::IDENTITY; MAX_WEAPON_BONES]
    };
    if extracted.0.pose.eye_lock > 0.
        && let Some(baked) = gpu
            .meshes
            .get(&wkey)
            .and_then(|m| m.as_ref())
            .and_then(|m| m.baked.as_ref())
    {
        stabilize_view_frame(&mut bone_mats, baked, extracted.0.pose.eye_lock);
    }
    // Smooth dt-independent bone-matrix crossfade (~0.075 s) on weapon clip transitions
    // (eliminates single-frame teleports when starting to shoot while running/walking).
    // For Range-10, fire animates only the fast 0.15 s `slider` bolt pulse — never damp it.
    if radio.is_none() && bench.is_none() && item.is_none() && extracted.0.display.is_none() {
        let cur_key = (wkey.clone(), extracted.0.pose.anim.clip);
        let is_fire_clip = |c: ActiveWeaponClip| {
            matches!(
                c,
                ActiveWeaponClip::Fire
                    | ActiveWeaponClip::FireAds
                    | ActiveWeaponClip::FireLastRound
            )
        };
        let mut elapsed = extracted.0.dt;
        if let Some((ref prev_wkey, prev_clip)) = gpu.last_anim_key {
            if prev_wkey == &wkey && prev_clip != cur_key.1 {
                if range10_eval
                    .as_ref()
                    .is_some_and(|(pose, r)| pose.studio || r.hand_return.is_some())
                    || (range10_eval.is_some()
                        && (is_fire_clip(prev_clip) || is_fire_clip(cur_key.1)))
                {
                    gpu.blend_remaining_s = 0.0;
                } else {
                    gpu.blend_from_bones = gpu.last_bones;
                    let long_exit = prev_clip == ActiveWeaponClip::Inspect || prev_clip.is_reload();
                    gpu.blend_duration_s = if long_exit && !is_fire_clip(cur_key.1) {
                        0.145
                    } else {
                        0.075
                    };
                    // A long frame before a cut did not spend its duration in
                    // the incoming action. Retain the previous pose on entry.
                    elapsed = elapsed.min(gpu.blend_duration_s * 0.22);
                    gpu.blend_remaining_s = gpu.blend_duration_s;
                }
            } else if prev_wkey != &wkey {
                gpu.blend_remaining_s = 0.0;
            }
        }
        if gpu.blend_remaining_s > 0.0 {
            gpu.blend_remaining_s = (gpu.blend_remaining_s - elapsed).max(0.0);
            let u = 1.0 - (gpu.blend_remaining_s / gpu.blend_duration_s.max(0.001)).clamp(0.0, 1.0);
            let s = u * u * (3.0 - 2.0 * u);
            for i in 0..MAX_WEAPON_BONES {
                bone_mats[i] = lerp_mat4_trs(gpu.blend_from_bones[i], bone_mats[i], s);
            }
        }
        gpu.last_bones = bone_mats;
        gpu.last_anim_key = Some(cur_key);
    } else {
        gpu.last_anim_key = None;
        gpu.blend_remaining_s = 0.0;
    }
    // Apply after the ordinary clip blend so the temporary delta is never
    // recorded as the starting pose of a later clip.
    let mut pose = extracted.0.pose;
    let mut check_anchor = pose.check_elapsed.and_then(|_| {
        let mesh = gpu.meshes.get(&wkey)?.as_ref()?.baked.as_ref()?;
        crate::infantry::range_asset::check_label(mesh, &bone_mats)
    });
    if pose.check_elapsed.is_some()
        && radio.is_none()
        && bench.is_none()
        && item.is_none()
        && extracted.0.display.is_none()
        && let Some(baked) = gpu
            .meshes
            .get(&wkey)
            .and_then(|m| m.as_ref())
            .and_then(|m| m.baked.as_ref())
        && !baked.bone_by_name.contains_key("arsenal20")
        && let Some(check) = crate::infantry::mag_inspect::sample(baked, pose.check_elapsed)
    {
        let frame = baked
            .bone_by_name
            .get("weapon_body")
            .and_then(|i| bone_mats.get(*i))
            .copied()
            .unwrap_or(Mat4::IDENTITY);
        check.apply(&mut bone_mats, frame);
        check_anchor = Some(frame.transform_point3(check.label));
        pose.mag_sample = Some(check);
    }
    let flat_bones: [[[f32; 4]; 4]; MAX_WEAPON_BONES] = bone_mats.map(|m| m.to_cols_array_2d());
    wgpu_queue.write_buffer(&gpu.bones_buf, 0, bytemuck::cast_slice(&flat_bones));

    // Java FirstPersonArmRenderer uses 70.0 deg vertical hand FOV, zooming in gently during WeaponCustomize.
    let cust_blend = if extracted.0.customize_blend_01.is_finite() {
        extracted.0.customize_blend_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let cust_smooth = cust_blend * cust_blend * (3.0 - 2.0 * cust_blend);
    let aspect = size.x as f32 / size.y as f32;
    let proj = if radio.is_some() {
        crate::tactical::radio_ui::model::Pose::projection(aspect)
    } else if let Some((_, l)) = tray {
        Mat4::orthographic_rh(
            -l.w * 0.5,
            l.w * 0.5,
            -l.h * 0.5,
            l.h * 0.5,
            4. * l.h,
            -4. * l.h,
        )
    } else {
        let vm_fov_deg = viewmodel_degrees(
            extracted.0.pose.ads_t,
            cust_smooth,
            extracted.0.optic_mag > 1.5,
        );
        reverse_z_perspective_rh(vm_fov_deg.to_radians(), aspect, 0.03)
    };
    let weapon_rot = Quat::from_euler(
        EulerRot::YXZ,
        pose.rot_deg.y.to_radians(),
        pose.rot_deg.x.to_radians(),
        pose.rot_deg.z.to_radians(),
    );
    let weapon_model = if let Some((ref rpose, r_in)) = range10_eval {
        imported_model(rpose, r_in, pose)
    } else {
        Mat4::from_scale_rotation_translation(
            Vec3::splat(extracted.0.scale_1p),
            weapon_rot,
            pose.pos_m,
        )
    };
    let item_pose = item.map(|u| u.pose(Vec3::ZERO, true)).or_else(|| {
        extracted
            .0
            .display
            .map(|(d, time, motion, carry)| carry.pose(d, Vec3::ZERO, true, time, motion))
    });
    let weapon_model = item_pose.map_or(weapon_model, |p| p.0);
    let active_model = gpu.meshes.get(&wkey).and_then(|o| o.as_ref());
    let weapon_baked = active_model.and_then(|m| m.baked.as_ref());
    let integral_scope =
        weapon_baked.is_some_and(|mesh| mesh.bone_by_name.contains_key("integral_scope"));
    let weapon_model = if cust_blend <= 0.01
        && range10_eval.is_none()
        && item_pose.is_none()
        && radio.is_none()
        && tray.is_none()
        && bench.is_none()
        && let Some(baked) = weapon_baked
    {
        safe_foreground(weapon_model, baked, (1. - pose.ads_t * 4.).clamp(0., 1.))
    } else {
        weapon_model
    };
    let weapon_model = if let Some(pose) = radio {
        pose.model
    } else if let Some((t, l)) = tray {
        t.model(l)
    } else {
        bench
            .zip(active_model)
            .map_or(weapon_model, |(view, mesh)| {
                view.transform(mesh.bounds, aspect)
            })
    };
    let highlight = bench.zip(weapon_baked).map_or_else(
        || radio.map_or(0., |pose| pose.highlight),
        |(view, baked)| view.highlight(baked),
    );

    // Each draw entry: (key, model_mat, tint_emissive, flags)
    let mut draw_list: Vec<(String, Mat4, [f32; 4], [f32; 4])> =
        Vec::with_capacity(MAX_VIEWMODEL_DRAWS);
    let hide_thrown_prop = extracted.0.display.is_some_and(|(d, _, _, c)| {
        (d.is_grenade() && c.grenade_throw_hides_prop())
            || (d == crate::tactical::presentation::Device::Puma && c.puma_launch_hides_prop())
    });
    if !hide_thrown_prop {
        draw_list.push((
            wkey.clone(),
            weapon_model,
            [1.0, 1.0, 1.0, 0.0],
            tray.map_or([1.0, 0.0, highlight, 0.0], |(t, _)| {
                let hide = if t.installed(0) {
                    0.
                } else {
                    -((t.catalog.battery_bone + 1) as f32)
                };
                [1., -1., hide, 0.]
            }),
        ));
    }
    if let Some((t, l)) = tray {
        for (i, c) in t.catalog.items.iter().enumerate() {
            let key = if i == 0 {
                wkey.clone()
            } else {
                format!("ordnance:{}", c.id)
            };
            let Some(mesh) = gpu.meshes.get(&key).and_then(|v| v.as_ref()) else {
                continue;
            };
            let filter = if i == 0 {
                (t.catalog.battery_bone + 1) as f32
            } else {
                0.
            };
            if let Some((target, ready)) = t.ghost(l)
                && target == i
            {
                let model = if i == 0 {
                    t.model(l)
                } else {
                    t.mounted_item(l, mesh.bounds)
                };
                let tint = if ready {
                    [0.35, 1.0, 0.55, 0.]
                } else {
                    [0.72, 0.86, 1.0, 0.]
                };
                // Direct solid snap onto mount point (no offset hologram).
                draw_list.push((key.clone(), model, tint, [0., -2., filter, 0.]));
            }
            let flags = [0., -1., filter, 0.];
            let white = [1., 1., 1., 0.];
            let shade = if t.available(i) || t.installed(i) {
                white
            } else {
                [0.42, 0.45, 0.47, 0.]
            };
            draw_list.push((
                key.clone(),
                t.miniature(l, i, mesh.bounds, false),
                shade,
                flags,
            ));
            if t.carry == Some(i) {
                let tint = if t.ghost(l) == Some((i, true)) {
                    [0.60, 1.35, 0.84, 0.48]
                } else {
                    white
                };
                draw_list.push((key, t.miniature(l, i, mesh.bounds, true), tint, flags));
            } else if i != 0 && t.installed(i) {
                draw_list.push((key, t.mounted_item(l, mesh.bounds), white, flags));
            }
        }
    }

    let drives_wrist =
        item.is_none() && active_model.is_some_and(|m| m.anims.drives_left_wrist(pose.anim.clip));

    let mut arms_index_count = 0u32;
    let mut flash_index_count = 0u32;
    let mut flash_slot: Option<usize> = None;
    let mut vm_muzzle_light = [0.08_f32, -0.06, -0.55, 0.0];
    let mut live_scope = LiveScopeProjection::default();

    let mut rail_anchors: [Option<[f32; 2]>; 5] = [None; 5];
    let can_project_rails = item.is_none()
        && radio.is_none()
        && bench.is_none()
        && extracted.0.display.is_none();
    if let Some(ref rs) = extracted.0.render_spec {
        let upm = rs.units_per_meter.max(1.0);
        let slot_defs: [(&str, [f32; 3]); 5] = [
            ("slot_optic", rs.anchors.slot_optic),
            ("slot_muzzle", rs.anchors.slot_muzzle),
            ("slot_underbarrel", rs.anchors.slot_underbarrel),
            ("slot_tactical_side", rs.anchors.slot_tactical_side),
            ("slot_mag", rs.anchors.slot_mag),
        ];
        for (slot_idx, (att_id, (bone_name, anchor_u))) in
            extracted.0.attachments.iter().zip(slot_defs).enumerate()
        {
            let local_m = Vec3::new(-anchor_u[0] / upm, anchor_u[1] / upm, anchor_u[2] / upm);
            let slot_mat = if let Some(baked) = weapon_baked
                && let Some(&bidx) = baked.bone_by_name.get(bone_name)
                && let Some(bone) = baked.bones.get(bidx)
            {
                let mat_idx = if bidx >= crate::infantry::range_asset::RANGE_PART_COUNT
                    && let Some(p) = bone.parent
                    && p > 0
                {
                    p
                } else {
                    bidx
                };
                bone_mats[mat_idx.min(MAX_WEAPON_BONES - 1)] * Mat4::from_translation(bone.pivot_m)
            } else {
                Mat4::from_translation(local_m)
            };
            let m = weapon_model * slot_mat;
            if can_project_rails {
                let cam_p = if slot_idx == 4
                    && let Some(anchor) = check_anchor
                {
                    weapon_model.transform_point3(anchor)
                } else {
                    m.transform_point3(Vec3::ZERO)
                };
                if cam_p.is_finite() && cam_p.z < -0.04 {
                    let clip = proj * cam_p.extend(1.0);
                    if clip.is_finite() && clip.w.abs() > 1e-5 {
                        let ndc_x = clip.x / clip.w;
                        let ndc_y = clip.y / clip.w;
                        if ndc_x.is_finite() && ndc_y.is_finite() {
                            let sx = (ndc_x * 0.5 + 0.5) * target_size.x as f32;
                            let sy = (0.5 - ndc_y * 0.5) * target_size.y as f32;
                            if sx.is_finite() && sy.is_finite() {
                                rail_anchors[slot_idx] = Some([sx, sy]);
                            }
                        }
                    }
                }
            }
            if att_id.is_empty()
                || (slot_idx == 4
                    && weapon_baked.is_some_and(|b| b.bone_by_name.contains_key("s0_art_v3")))
                || (slot_idx == 1
                    && range10_eval.is_some()
                    && crate::infantry::catalog::is_baked_stock_muzzle(
                        &extracted.0.weapon_id,
                        att_id,
                    ))
            {
                continue;
            }
            if slot_idx == 0
                && let Some(mesh) = weapon_baked
                && let Some(anchor) = mesh
                    .bone_by_name
                    .get("integral_scope")
                    .and_then(|i| mesh.bones.get(*i))
            {
                if radio.is_none() && tray.is_none() && pose.ads_t > 0.55 {
                    live_scope = project_live_scope_aperture(
                        proj,
                        weapon_model,
                        anchor.pivot_m,
                        anchor.pivot_m - Vec3::Z * 0.18,
                        None,
                        1.08,
                        extracted.0.optic_mag,
                        pose.ads_t,
                        aspect,
                        extracted.0.lens_motion,
                        extracted.0.recoil_eyebox,
                    );
                }
                continue;
            }
            if slot_idx == 0 && radio.is_none() && tray.is_none() && pose.ads_t > 0.55 {
                let akey = format!("attach:{att_id}");
                let extra_y = if att_id == "optic_eotech_exps3" {
                    0.25 / 32.0
                } else {
                    0.0
                };
                let att_baked = gpu
                    .meshes
                    .get(&akey)
                    .and_then(|o| o.as_ref())
                    .and_then(|am| am.baked.as_ref());
                let bone_pivot = |name: &str| {
                    att_baked.and_then(|ab| {
                        ab.bone_by_name
                            .get(name)
                            .and_then(|&idx| ab.bones.get(idx))
                            .map(|b| b.pivot_m)
                    })
                };
                let eye_m = bone_pivot("eye_anchor")
                    .or_else(|| bone_pivot("lens_rear"))
                    .unwrap_or(Vec3::new(0.0, 1.4 / 32.0, 0.0))
                    + Vec3::new(0.0, extra_y, 0.0);
                let ret_m = bone_pivot("reticle_plane")
                    .or_else(|| bone_pivot("lens_rear"))
                    .unwrap_or(eye_m)
                    + Vec3::new(0.0, extra_y, 0.0);
                let obj_min_z_m = att_baked.and_then(|ab| {
                    let body_idx = ab.bone_by_name.get("scope_body").copied();
                    let min_z = ab
                        .vertices
                        .iter()
                        .filter(|v| body_idx.is_none_or(|bi| v.bone_idx as usize == bi))
                        .map(|v| v.pos[2])
                        .fold(f32::INFINITY, f32::min);
                    min_z.is_finite().then_some(min_z - 0.012)
                });
                live_scope = project_live_scope_aperture(
                    proj,
                    m,
                    eye_m,
                    ret_m,
                    obj_min_z_m,
                    extracted.0.optic_lens_radius_u,
                    extracted.0.optic_mag,
                    pose.ads_t,
                    aspect,
                    extracted.0.lens_motion,
                    extracted.0.recoil_eyebox,
                );
            }
            let is_preview_slot = extracted
                .0
                .customize_preview
                .as_ref()
                .is_some_and(|(s, id)| usize::from(*s) == slot_idx && !id.is_empty());
            let selected_slot = extracted.0.customize_slot == Some(slot_idx as u8);
            let att_tint = if is_preview_slot {
                let pulse = if extracted.0.elapsed_s.is_finite() {
                    0.92 + 0.08 * (extracted.0.elapsed_s * 6.0).sin()
                } else {
                    1.0
                };
                // Subtle teal-white emissive highlight for live 3D hover attachment preview.
                [
                    1.28 * pulse,
                    1.82 * pulse,
                    1.88 * pulse,
                    (0.42 * pulse).clamp(0.28, 0.52),
                ]
            } else if selected_slot {
                let pulse = if extracted.0.elapsed_s.is_finite() {
                    0.92 + 0.08 * (extracted.0.elapsed_s * 5.2).sin()
                } else {
                    1.0
                };
                [
                    1.65 * pulse,
                    1.70 * pulse,
                    1.80 * pulse,
                    (0.46 * pulse).clamp(0.32, 0.56),
                ]
            } else {
                [1.0, 1.0, 1.0, 0.0]
            };
            draw_list.push((format!("attach:{att_id}"), m, att_tint, [0.0, 0.0, 0.0, 0.0]));
        }

        // Continuous 3-ring skinned tactical arms matching Java FirstPersonArmRenderer proportions & grip.
        let r_base_local = weapon_baked
            .and_then(|b| bone_world_pos(b, &bone_mats, "hand_right_ik"))
            .unwrap_or(Vec3::new(
                -rs.anchors.hand_right_ik[0] / upm,
                rs.anchors.hand_right_ik[1] / upm,
                rs.anchors.hand_right_ik[2] / upm,
            ));
        let mut l_base_local = weapon_baked
            .and_then(|b| bone_world_pos(b, &bone_mats, "hand_left_ik"))
            .unwrap_or(Vec3::new(
                -rs.anchors.hand_left_ik[0] / upm,
                rs.anchors.hand_left_ik[1] / upm,
                rs.anchors.hand_left_ik[2] / upm,
            ));

        let contacts = active_model.and_then(|m| m.contacts);
        let frame = weapon_baked
            .and_then(|m| m.bone_by_name.get("weapon_body"))
            .and_then(|i| bone_mats.get(*i))
            .copied()
            .unwrap_or(Mat4::IDENTITY);
        if !drives_wrist
            && pose.reload_progress_01 > 0.
            && let Some(baked) = weapon_baked
        {
            l_base_local = animated_left_wrist(baked, &bone_mats, pose, frame, l_base_local);
        }
        let player_slim = extracted.0.player_skin.as_ref().map(|(_, _, slim)| *slim);
        let bolt_knob_local = weapon_baked.and_then(|b| {
            let idx = *b.bone_by_name.get("charging_handle")?;
            let bone = b.bones.get(idx)?;
            let mat = bone_mats[idx.min(MAX_WEAPON_BONES - 1)] * Mat4::from_translation(bone.pivot_m);
            Some(mat.transform_point3(Vec3::new(2.12 / 32.0, -0.36 / 32.0, 0.0)))
        });
        let bolt_cycle_dur_s = active_model
            .and_then(|m| m.anims.clips.get("bolt_cycle"))
            .map_or(1.28, |c| c.length_s);
        let cust_t = cust_smooth;
        let grip_override = if !extracted.0.attachments[2].is_empty()
            && let Some(wbaked) = weapon_baked
            && let Some(rmotion) = active_model.and_then(|m| m.range10.as_ref())
            && let Some(gbaked) = gpu
                .meshes
                .get(&format!("attach:{}", extracted.0.attachments[2]))
                .and_then(|o| o.as_ref())
                .and_then(|gm| gm.baked.as_ref())
        {
            resolve_grip_hand_override(
                &extracted.0.attachments[2],
                gbaked,
                wbaked,
                &bone_mats,
                rmotion.rest_wrist_l_body,
            )
        } else {
            None
        };
        let (arm_verts, arm_idxs) = if let Some((ref rpose, r_in)) = range10_eval {
            build_range10_1p_arms(
                rpose,
                r_in,
                pose,
                player_slim,
                extracted.0.body_shoulders_cam,
                extracted.0.base_world_fov_deg,
                extracted.0.prone_t,
                cust_t,
                extracted.0.look_pitch_deg,
                grip_override,
            )
        } else {
            first_person_arms(
                pose,
                weapon_rot,
                weapon_model,
                frame,
                r_base_local,
                l_base_local,
                bolt_knob_local,
                bolt_cycle_dur_s,
                contacts,
                player_slim,
                extracted.0.body_shoulders_cam,
                extracted.0.base_world_fov_deg,
                extracted.0.prone_t,
                cust_t,
                extracted.0.look_pitch_deg,
            )
        };
        if !arm_verts.is_empty()
            && arm_verts.len() <= ARM_MAX_VERTS
            && arm_idxs.len() <= ARM_MAX_INDICES
        {
            wgpu_queue.write_buffer(&gpu.arms_vb, 0, bytemuck::cast_slice(&arm_verts));
            wgpu_queue.write_buffer(&gpu.arms_ib, 0, bytemuck::cast_slice(&arm_idxs));
            arms_index_count = arm_idxs.len() as u32;
            draw_list.push((
                "__arms".to_owned(),
                Mat4::IDENTITY,
                [1.0, 1.0, 1.0, 0.0],
                [-1.0, 0.0, 0.0, 0.0],
            ));
        }

        // Resolve live view-space muzzle position & flash intensity for metallic barrel/receiver glint.
        let w_kind = extracted.0.weapon_kind;
        let m_kind =
            super::vfx_pass::gunfire::muzzle_kind_from_attachment(&extracted.0.attachments[1]);
        let suppressed = m_kind == 3;
        let spec = super::vfx_pass::gunfire::muzzle_fx_spec(w_kind, m_kind, suppressed);
        vm_muzzle_light = compute_viewmodel_muzzle_light(
            weapon_model,
            weapon_baked,
            &bone_mats,
            frame,
            extracted.0.visual_tip,
            upm,
            pose.muzzle_flash_01,
            spec.vm_gun_light,
        );

        // Authentic pixel-art muzzle flash / DTK side wings / suppressor gas puff at live muzzle tip!
        if pose.muzzle_flash_01 > 0.02 {
            let muzzle_view =
                Vec3::new(vm_muzzle_light[0], vm_muzzle_light[1], vm_muzzle_light[2]);
            let expand = 1.0 - pose.muzzle_flash_01;
            let outer_half = if spec.suppressed {
                0.052 + 0.055 * expand
            } else {
                (0.098 + 0.088 * expand) * spec.flame_scale.clamp(0.52, 1.38)
            };
            let mut f_verts = Vec::with_capacity(16);
            let mut f_idxs = Vec::with_capacity(24);
            emit_muzzle_flash_quads(
                &mut f_verts,
                &mut f_idxs,
                muzzle_view,
                outer_half,
                pose.flash_variant,
                spec.side_brake_scale,
            );
            if !f_verts.is_empty()
                && f_verts.len() <= FLASH_MAX_VERTS
                && f_idxs.len() <= FLASH_MAX_INDICES
            {
                wgpu_queue.write_buffer(&gpu.flash_vb, 0, bytemuck::cast_slice(&f_verts));
                wgpu_queue.write_buffer(&gpu.flash_ib, 0, bytemuck::cast_slice(&f_idxs));
                flash_index_count = f_idxs.len() as u32;
                flash_slot = Some(draw_list.len());
                let scoped_flash_damp = if live_scope.active && live_scope.magnified {
                    1.0 - crate::infantry::traversal::smooth((pose.ads_t - 0.55) / 0.35) * 0.55
                } else {
                    1.0
                };
                let alpha = pose.muzzle_flash_01.powf(0.65)
                    * if spec.suppressed { 0.55 } else { 1.0 }
                    * scoped_flash_damp;
                draw_list.push((
                    "__flash".to_owned(),
                    Mat4::IDENTITY,
                    [
                        spec.vm_flash_tint[0],
                        spec.vm_flash_tint[1],
                        spec.vm_flash_tint[2],
                        spec.vm_flash_emissive,
                    ],
                    [0.0, 1.0, alpha, 0.0],
                ));
            }
        }
    }
    extracted.1 = live_scope;
    publish_customize_rail_anchors(rail_anchors);

    if let Some((skin_key, skin_px, slim)) = extracted.0.player_skin.as_ref()
        && gpu.player_skin_key != *skin_key
        && skin_px.len() >= 64 * 64 * 4
    {
        let flat = flatten_player_arm_overlays(skin_px, *slim);
        gpu.player_skin_bg = Some(create_texture_bind_group(
            wgpu_dev,
            wgpu_queue,
            &gpu.tex_bgl,
            &gpu.sampler,
            &flat,
            64,
            64,
            "sector0_viewmodel_player_skin_arms",
        ));
        gpu.player_skin_key.clone_from(skin_key);
    }
    let player_slim = extracted.0.player_skin.as_ref().map(|(_, _, slim)| *slim);
    if let Some((_, right, left)) = item_pose {
        let mut verts = Vec::with_capacity(128);
        let mut indices = Vec::with_capacity(256);
        let (r_sh, l_sh, inv_fov_ratio) = resolve_body_anchored_shoulders(
            Vec3::new(0.26, -0.36, 0.04),
            Vec3::new(-0.26, -0.36, 0.04),
            extracted.0.body_shoulders_cam,
            extracted.0.base_world_fov_deg,
            extracted.0.look_pitch_deg,
            0.0,
            extracted.0.prone_t,
            0.0,
        );
        let ld = ((extracted.0.look_pitch_deg - 20.0) / 50.0).clamp(0.0, 1.0);
        let look_down_01 = ld * ld * (3.0 - 2.0 * ld);
        let prop_arm_scale = 1.0 + ((inv_fov_ratio * 1.18).clamp(1.0, 1.24) - 1.0) * look_down_01;
        let arm_w = if player_slim == Some(true) { 0.052 } else { 0.058 } * prop_arm_scale;
        // One-handed items (radio, grenades at rest, small medical/provisions/attachments)
        // only draw the right arm — left hand joins smoothly for two-handed items or grenade pin-pull/cook.
        let show_left = item.is_some()
            || extracted.0.display.is_none_or(|(d, _, _, carry)| {
                !d.is_one_handed() || (d.is_grenade() && carry.show_grenade_left_hand())
            });
        for (side, hand, shoulder) in [(1., right, r_sh), (-1., left, l_sh)] {
            if side < 0. && !show_left {
                continue;
            }
            let pole = shoulder + Vec3::new(side * 0.25, -0.32, 0.04);
            let elbow = solve_two_bone_ik(shoulder, hand, pole, 0.28, 0.28);
            emit_connected_limb(
                &mut verts,
                &mut indices,
                shoulder,
                elbow,
                hand,
                arm_w,
                side * 0.22,
                player_slim.map(|slim| (side < 0.0, slim)),
            );
        }
        if verts.len() <= ARM_MAX_VERTS && indices.len() <= ARM_MAX_INDICES {
            wgpu_queue.write_buffer(&gpu.arms_vb, 0, bytemuck::cast_slice(&verts));
            wgpu_queue.write_buffer(&gpu.arms_ib, 0, bytemuck::cast_slice(&indices));
            arms_index_count = indices.len() as u32;
            draw_list.push((
                "__arms".to_owned(),
                Mat4::IDENTITY,
                [1., 1., 1., 0.],
                [-1., 0., 0., 0.],
            ));
        }
    }
    if pose.traversal.hidden() {
        draw_list.retain(|(key, ..)| key == "__arms");
        flash_slot = None;
    }
    draw_list.truncate(MAX_VIEWMODEL_DRAWS);
    let ui_focus = radio.is_some() || tray.is_some();
    let field = use_hdr && !ui_focus && bench.is_none();
    let (sun_angle, sky_light_factor) = sky
        .as_deref()
        .map_or((0.0, 1.0), |s| (s.uniform.angles[0], s.uniform.sky_light[3]));
    let (cal, wetness, lightning) = hdr_env.as_deref().map_or_else(
        || {
            (
                super::hdr_lighting::compute_calibrated_lighting(
                    sun_angle,
                    sky_light_factor,
                    true,
                    0.0,
                    0.0,
                    0.0,
                    true,
                ),
                0.0,
                0.0,
            )
        },
        |env| env.viewmodel_env(sun_angle, sky_light_factor),
    );
    let daylight = cal.day_factor;
    let vm_light = compute_viewmodel_light(
        daylight,
        extracted.0.local_sky_light,
        extracted.0.local_block_light,
        ui_focus,
    );
    let vm_tint = compute_viewmodel_tint(
        daylight,
        extracted.0.local_sky_light,
        extracted.0.local_block_light,
        ui_focus,
    );
    let world_sun_dir = sky
        .as_deref()
        .map(|s| super::shadow_pass::compute_sky_light_dir(Some(s)));
    let (sun_dir_view, sun_spec_weight) = compute_viewmodel_sun_view(
        world_sun_dir,
        extracted.0.cam_rot,
        extracted.0.has_camera,
        daylight,
        extracted.0.local_sky_light,
        ui_focus || bench.is_some(),
    );
    let sun_encoded = sun_dir_view * (1.0 + sun_spec_weight);
    let inv_cam = if extracted.0.has_camera
        && extracted.0.cam_rot.is_finite()
        && extracted.0.cam_rot.length_squared() > 1e-6
    {
        extracted.0.cam_rot.normalize().inverse()
    } else {
        Quat::IDENTITY
    };
    let world_up_view = if ui_focus || bench.is_some() {
        Vec3::Y
    } else {
        (inv_cam * Vec3::Y).normalize_or(Vec3::Y)
    };
    // Pick the strongest nearby non-muzzle world dynamic light (fires, blasts, lamps, headlights).
    let (world_light_pos, world_light_col) = if field
        && extracted.0.has_camera
        && let Some(dl) = dyn_lights.as_deref()
    {
        let mut best_score = 0.0_f32;
        let mut best_pos = [0.0_f32; 4];
        let mut best_col = [0.0_f32; 3];
        for l in &dl.raw_lights {
            if !l.is_finite()
                || (l.ttl_sec.is_some() && l.initial_ttl <= 0.14)
                || l.exclude_caster_id == crate::infantry::state::LOCAL_PLAYER_CASTER_ID
            {
                continue;
            }
            let rel_w = glam::DVec3::from_array(l.pos_world) - extracted.0.eye_world;
            let dist = rel_w.length() as f32;
            if !dist.is_finite() || dist >= l.radius || dist < 0.05 {
                continue;
            }
            // External spotlights (NPC flashlights, vehicle headlights) only light the viewmodel
            // when the camera actually lies inside their forward cone.
            let mut cone_mult = 1.0_f32;
            if l.cos_outer > -1.5 {
                let l_to_eye = (-rel_w.as_vec3()).normalize_or_zero();
                let l_dir = Vec3::from_array(l.dir).normalize_or_zero();
                let cos_a = l_to_eye.dot(l_dir);
                if cos_a <= l.cos_outer {
                    continue;
                }
                let denom = (l.cos_inner - l.cos_outer).max(0.001);
                cone_mult = ((cos_a - l.cos_outer) / denom).clamp(0.0, 1.0);
            }
            let fall = 1.0 - dist / l.radius;
            let score = l.intensity * cone_mult * (fall * fall) / (1.0 + dist * dist * 0.25);
            if score > best_score {
                best_score = score;
                let vp = inv_cam * rel_w.as_vec3();
                best_pos = [vp.x, vp.y, vp.z, l.radius];
                best_col = [
                    l.color_hdr[0] * l.intensity * cone_mult,
                    l.color_hdr[1] * l.intensity * cone_mult,
                    l.color_hdr[2] * l.intensity * cone_mult,
                ];
            }
        }
        (
            best_pos,
            [best_col[0], best_col[1], best_col[2], extracted.0.local_sky_light],
        )
    } else {
        ([0.0; 4], [0.0, 0.0, 0.0, extracted.0.local_sky_light])
    };
    let lightning_boost = [
        cal.sky_ambient[0] + lightning * 0.65,
        cal.sky_ambient[1] + lightning * 0.78,
        cal.sky_ambient[2] + lightning * 1.05,
    ];
    for (slot, (key, model_mat, tint, flags)) in draw_list.iter().enumerate() {
        let clip_from_model = proj * *model_mat;
        // Field HDR shader computes calibrated sun/sky/block lighting directly; keep raw albedo tint there.
        let tint_emissive = if !field && use_hdr && flags[1] >= 0.0 && flags[1] <= 0.5 {
            [
                tint[0] * vm_tint[0],
                tint[1] * vm_tint[1],
                tint[2] * vm_tint[2],
                tint[3],
            ]
        } else {
            *tint
        };
        let u = ViewmodelUniforms {
            clip_from_model: clip_from_model.to_cols_array_2d(),
            view_from_model: model_mat.to_cols_array_2d(),
            sun_dir_light: [
                sun_encoded.x,
                sun_encoded.y,
                sun_encoded.z,
                if field || extracted.0.config.optics.is_active() {
                    vm_light
                } else {
                    0.92
                },
            ],
            tint_emissive,
            flags: [
                flags[0],
                flags[1],
                flags[2],
                tray.map_or(
                    if ui_focus {
                        2.0
                    } else if field {
                        1.0
                    } else {
                        0.0
                    },
                    |(_, l)| -l.panel.h / l.s,
                ),
            ],
            lens: if let Some((t, l)) = tray {
                [l.panel.x, l.panel.y, l.s, t.shade()]
            } else if let Some(pose) = radio {
                [0., 0., 0., pose.dim]
            } else if cust_blend > 1e-4 && bench.is_none() && slot == 0 {
                [0.0, 0.0, 0.0, (cust_smooth * 0.34).clamp(0.0, 0.5)]
            } else if extracted.1.active
                && extracted.1.radius_h > 0.0
                && extracted.1.magnified
                && key == "__flash"
            {
                // Mask 1P muzzle-flash quads out of magnified scope ocular apertures so fire never clips through glass.
                [
                    extracted.1.center_uv[0] * size.x as f32,
                    extracted.1.center_uv[1] * size.y as f32,
                    extracted.1.radius_h * size.y as f32,
                    0.0,
                ]
            } else if extracted.1.active
                && extracted.1.radius_h > 0.0
                && (key == &wkey || key.starts_with("attach:"))
                && (extracted.1.magnified || (pose.ads_t > 0.72 && key == &wkey))
            {
                // Clear obstructing rear/front iron sights and scope tubes strictly inside the
                // optical glass aperture (`min_cut_z = 0.0` on weapon body & mounted optic so fixed
                // front posts never stick into magnified scopes or 1x reflex glass windows).
                let is_optic =
                    key.strip_prefix("attach:") == Some(extracted.0.attachments[0].as_str());
                let min_cut_z = if is_optic || integral_scope || key == &wkey {
                    0.0
                } else {
                    extracted.1.objective_ndc_z
                };
                let radius_scale = if extracted.1.magnified { 1.0 } else { 0.88 };
                [
                    extracted.1.center_uv[0] * size.x as f32,
                    extracted.1.center_uv[1] * size.y as f32,
                    extracted.1.radius_h * size.y as f32 * radius_scale,
                    min_cut_z,
                ]
            } else if key.strip_prefix("attach:") == Some(extracted.0.attachments[0].as_str()) {
                lens_aperture(
                    size.x as f32,
                    size.y as f32,
                    extracted.0.optic_mag,
                    pose.ads_t,
                )
            } else {
                [0.; 4]
            },
            muzzle_light: if ui_focus || bench.is_some() || flags[1] > 0.5 || flags[1] < -0.5 {
                [
                    vm_muzzle_light[0],
                    vm_muzzle_light[1],
                    vm_muzzle_light[2],
                    0.0,
                ]
            } else {
                vm_muzzle_light
            },
            sun_color_shadow: [
                cal.sun_color[0],
                cal.sun_color[1],
                cal.sun_color[2],
                extracted.0.sun_shadow_01,
            ],
            sky_color_wet: [
                lightning_boost[0],
                lightning_boost[1],
                lightning_boost[2],
                wetness,
            ],
            horizon_color_block: [
                cal.sky_horizon_rgb[0],
                cal.sky_horizon_rgb[1],
                cal.sky_horizon_rgb[2],
                extracted.0.local_block_light,
            ],
            world_up_day: [
                world_up_view.x,
                world_up_view.y,
                world_up_view.z,
                daylight,
            ],
            world_light_pos,
            world_light_col,
        };
        wgpu_queue.write_buffer(
            &gpu.u_buf,
            (slot * VM_UNIFORM_STRIDE) as u64,
            bytemuck::bytes_of(&u),
        );
    }

    let u_bg =
        wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sector0_viewmodel_u_bg"),
            layout: &gpu.u_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &gpu.u_buf,
                        offset: 0,
                        size: std::num::NonZeroU64::new(
                            std::mem::size_of::<ViewmodelUniforms>() as u64
                        ),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: gpu.bones_buf.as_entire_binding(),
                },
            ],
        });

    let mut color_att = if let (true, Some(hdr)) = (use_hdr, hdr_target.as_deref()) {
        wgpu::RenderPassColorAttachment {
            view: &hdr.view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        }
    } else {
        target.get_color_attachment()
    };

    if bench.is_some() && tray.is_none() {
        color_att.ops.load = wgpu::LoadOp::Clear(wgpu::Color {
            r: 0.018,
            g: 0.027,
            b: 0.023,
            a: 1.,
        });
    }
    let (opaque_pipe, flash_pipe, backdrop) = if use_hdr {
        (&gpu.hdr_pipe, &gpu.flash_hdr_pipe, &gpu.backdrop_hdr_pipe)
    } else if let Some((_, ref p, ref fp, ref bg)) = gpu.off_pipe {
        (p, fp, bg)
    } else {
        return;
    };

    let gpu_time = details.begin(wgpu_dev, "hands");
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_viewmodel_1p_pass"),
            color_attachments: &[Some(color_att)],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &gpu.depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0), // reverse-Z far = 0.0
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: gpu_time.as_ref().map(|sample| sample.writes()),
            occlusion_query_set: None,
            multiview_mask: None,
        });

    if !draw_list.is_empty()
        && (tray.is_some()
            || radio.is_some_and(|p| p.dim > 1e-4)
            || (cust_blend > 1e-4 && bench.is_none()))
    {
        pass.set_pipeline(backdrop);
        pass.set_bind_group(0, &u_bg, &[0]);
        pass.set_bind_group(1, &gpu.flash_tex_bg, &[]);
        pass.draw(0..3, 0..1);
    }
    // 1. Opaque pass: skinned weapon, attachments, continuous 3-ring tactical arms.
    pass.set_pipeline(opaque_pipe);
    for (slot, (key, _, _, _)) in draw_list.iter().enumerate() {
        if key == "__flash" {
            continue;
        }
        if key == "__arms" {
            if arms_index_count > 0 {
                let arm_bg = gpu.player_skin_bg.as_ref().unwrap_or(&gpu.arms_tex_bg);
                pass.set_bind_group(0, &u_bg, &[(slot * VM_UNIFORM_STRIDE) as u32]);
                pass.set_bind_group(1, arm_bg, &[]);
                pass.set_vertex_buffer(0, gpu.arms_vb.slice(..));
                pass.set_index_buffer(gpu.arms_ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..arms_index_count, 0, 0..1);
            }
            continue;
        }
        let Some(mesh) = gpu.meshes.get(key).and_then(|o| o.as_ref()) else {
            continue;
        };
        pass.set_bind_group(0, &u_bg, &[(slot * VM_UNIFORM_STRIDE) as u32]);
        pass.set_bind_group(1, &mesh.tex_bg, &[]);
        pass.set_vertex_buffer(0, mesh.vb.slice(..));
        pass.set_index_buffer(mesh.ib.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..mesh.index_count, 0, 0..1);
    }

    // 2. Additive translucent pass: 2-quad pixel-art muzzle flash at muzzle tip.
    if let Some(fslot) = flash_slot
        && flash_index_count > 0
    {
        pass.set_pipeline(flash_pipe);
        pass.set_bind_group(0, &u_bg, &[(fslot * VM_UNIFORM_STRIDE) as u32]);
        pass.set_bind_group(1, &gpu.flash_tex_bg, &[]);
        pass.set_vertex_buffer(0, gpu.flash_vb.slice(..));
        pass.set_index_buffer(gpu.flash_ib.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..flash_index_count, 0, 0..1);
    }
    drop(pass);
    if let Some(sample) = gpu_time {
        sample.finish(ctx.command_encoder());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traversal_release_keeps_follow_through_until_the_hand_regrips() {
        use crate::infantry::traversal::Carry;
        use sector0_protocol::parkour::Move;
        for style in [Carry::Sidearm, Carry::Standard, Carry::Long, Carry::Heavy] {
            let at = |t| {
                let pose = ViewmodelPose {
                    traversal: style.sample(Move::Vault1B, t),
                    ..Default::default()
                };
                support_wrist(pose, Vec3::new(0.13, -0.07, -0.68), -1.)
            };
            assert!(at(0.90599).distance(at(0.90601)) < 0.001);
            assert_eq!(at(0.), at(1.));
        }
    }

    #[test]
    fn presentation_fx_close_wall_reprojects_both_fields_of_view() {
        for ads in [0., 0.55, 1.] {
            let hand = viewmodel_degrees(ads, 0., false);
            let point = Vec3::new(0.24, -0.13, -0.75);
            for fov in [40., 70., 95.] {
                for wall in [0.12, 0.53, f32::INFINITY] {
                    let p = project_foreground(point, fov, hand, wall);
                    let screen = |v: Vec3, degrees: f32| {
                        v.truncate() / (-v.z * (degrees * 0.5).to_radians().tan())
                    };
                    assert!(screen(p, fov).abs_diff_eq(screen(point, hand), 1e-5));
                }
            }
        }
        assert_eq!(viewmodel_degrees(1., 0., true), 70.);
    }

    #[test]
    fn presentation_clock_interrupted_inspection_returns_from_its_actual_frame() {
        use crate::infantry::state::{HandReturn, ReturnPose};
        let catalog =
            ClientWeaponCatalog::load_from_assets(&crate::vehicle::catalog::default_assets_root());
        for id in ["s0_ember", "ak12_2023"] {
            let motion = &catalog.imported_motion[id];
            let matrix = |inspect_elapsed_s, hand_return| {
                let input = Range1PInput {
                    inspect_elapsed_s,
                    hand_return,
                    fire_anim_s: 5.,
                    draw_elapsed_s: 5.,
                    ..Default::default()
                };
                imported_model(
                    &evaluate_imported(motion, input, 0.),
                    input,
                    ViewmodelPose::default(),
                )
            };
            for t in [0.19, 0.63, 1.24, 1.86] {
                let release = |age| {
                    matrix(
                        None,
                        Some(HandReturn {
                            from: ReturnPose::Inspect(t),
                            age,
                        }),
                    )
                };
                assert!(matrix(Some(t), None).abs_diff_eq(release(0.), 0.0001));
                assert!(matrix(None, None).abs_diff_eq(release(0.145), 0.0001));
                assert!(release(0.066).is_finite());
            }
        }
        let mut inf = InfantryControlState::default();
        for t in [0.035, 0.12, 0.24, 0.48, 0.8] {
            inf.mag_check_elapsed_s = Some(t);
            inf.release_gesture();
            let a = crate::infantry::state::count_gesture_alpha;
            assert!((a(Some(t)) - a(inf.check_pose_time())).abs() < 0.0001);
        }
    }

    #[test]
    fn presentation_clock_focused_stow_starts_from_the_visible_pose() {
        let catalog =
            ClientWeaponCatalog::load_from_assets(&crate::vehicle::catalog::default_assets_root());
        for id in ["s0_ember", "ak12_2023"] {
            let motion = &catalog.imported_motion[id];
            let matrix = |holster_t| {
                let input = Range1PInput {
                    holster_t,
                    ads_01: 1.,
                    fire_anim_s: 5.,
                    draw_elapsed_s: 5.,
                    ..Default::default()
                };
                imported_model(
                    &evaluate_imported(motion, input, 0.),
                    input,
                    ViewmodelPose::default(),
                )
            };
            assert!(matrix(None).abs_diff_eq(matrix(Some(0.)), 0.002), "{id}");
        }
    }

    #[test]
    fn visual_motion_retains_the_lens_center_across_the_whole_clip() {
        let root = crate::vehicle::catalog::default_assets_root();
        let catalog = ClientWeaponCatalog::load_from_assets(&root);
        for id in ["ak12_2023", "awm_338"] {
            let raw =
                std::fs::read_to_string(root.join(format!("weapons/{id}/{id}.geo.json"))).unwrap();
            let mesh = bake_geo_model(&parse_geo_json(&raw).unwrap(), 32.);
            let clips = load_weapon_animation_set(&root, id);
            for optic in catalog.optic_eye_anchors.keys() {
                let mut initial = None;
                for i in 0..50 {
                    let ctrl = InfantryControlState {
                        ads_progress_01: 1.,
                        fire_anim_s: i as f32 / 144.,
                        breath_phase_s: i as f32 * 0.04,
                        ..Default::default()
                    };
                    let pose = crate::infantry::state::compute_viewmodel_pose(
                        id, optic, 0, &ctrl, &catalog,
                    );
                    let mut mats = evaluate_weapon_bones(&mesh, &clips, pose.anim);
                    stabilize_view_frame(&mut mats, &mesh, pose.eye_lock);
                    let slot = bone_world_pos(&mesh, &mats, "slot_optic").unwrap();
                    let at = pose.pos_m + slot * weapon_1p_scale(id, &catalog);
                    let start = *initial.get_or_insert(at);
                    let magnified = catalog
                        .attachment_def(optic)
                        .is_some_and(|a| a.magnification > 1.5);
                    if magnified {
                        // Magnified scopes keep X/Y aperture centered inside eyebox while Z recoil stays alive.
                        let xy_drift = (at.truncate() - start.truncate()).length();
                        assert!(xy_drift < 0.012, "{id} {optic}, frame {i}: xy_drift={xy_drift}");
                    } else {
                        // 1x optics & irons preserve living recoil blowback!
                        assert!(at.is_finite(), "{id} {optic}, frame {i}");
                    }
                }
            }
        }
    }

    #[test]
    fn visual_motion_shadow_moves_but_the_aperture_matches_the_hud() {
        let mut frame = ExtractedViewmodelRes::default();
        frame.0.active = true;
        frame.0.pose.ads_t = 1.;
        frame.0.lens_motion = Vec2::new(-1., 2.);
        for mag in [1., 2.8, 4., 8.] {
            frame.0.optic_mag = mag;
            let params = frame.scope_params();
            if mag == 1. {
                assert_eq!(params, [0.; 4]);
            } else {
                assert!(params[1] < 0. && params[2] > 0. && params[3] <= 1.);
                assert_eq!(params[0] * 1080., scope_radius(1080., mag));
            }
        }
    }

    #[test]
    fn visual_motion_reload_limits_reach_and_keeps_wrist_outside_the_prop() {
        let root = crate::vehicle::catalog::default_assets_root();
        let catalog = ClientWeaponCatalog::load_from_assets(&root);
        for id in [
            "ak12_2023",
            "m4a1_block2",
            "awm_338",
            "svds",
            "glock17",
            "deagle_50",
            "s0_nocturne",
            "s0_taiga",
            "s0_rift",
            "s0_storm",
            "s0_cinder",
            "s0_slate",
            "s0_ember",
            "s0_dune",
            "s0_ochre",
        ] {
            let raw =
                std::fs::read_to_string(root.join(format!("weapons/{id}/{id}.geo.json"))).unwrap();
            let mesh = bake_geo_model(&parse_geo_json(&raw).unwrap(), 32.);
            let clips = load_weapon_animation_set(&root, id);
            let contacts = PalmContacts::from_mesh(&mesh);
            let mut max_reach = 0_f32;
            let mut max_crossing = f32::NEG_INFINITY;
            let mut max_delta = 0_f32;
            let stages: &[u8] = if matches!(id, "s0_nocturne" | "s0_taiga" | "s0_rift") {
                &[1, 2, 3, 4, 5, 6, 7]
            } else {
                &[1, 2]
            };
            for &kind in stages {
                let clip = match kind {
                    2 => "reload_empty",
                    3 => "reload_start",
                    4 => "reload_empty_start",
                    5 => "reload_loop",
                    6 => "reload_end",
                    7 => "reload_cancel",
                    _ => "reload_tactical",
                };
                let duration = clips.clips[clip].length_s;
                assert!(
                    (duration - catalog.reload_stage_duration(id, kind)).abs() < 1e-4,
                    "{id} {clip}: clip={duration} catalog={}",
                    catalog.reload_stage_duration(id, kind)
                );
                let mut last = None;
                for i in 0..=(duration * 144.).ceil() as usize {
                    let ctrl = InfantryControlState {
                        reload_elapsed_s: i as f32 / 144.,
                        reload_is_empty: matches!(kind, 2 | 4),
                        ..Default::default()
                    };
                    let pose = crate::infantry::state::compute_viewmodel_pose(
                        id, "", kind, &ctrl, &catalog,
                    );
                    let mats = evaluate_weapon_bones(&mesh, &clips, pose.anim);
                    let rot = Quat::from_euler(
                        EulerRot::YXZ,
                        pose.rot_deg.y.to_radians(),
                        pose.rot_deg.x.to_radians(),
                        pose.rot_deg.z.to_radians(),
                    );
                    let model = Mat4::from_scale_rotation_translation(
                        Vec3::splat(weapon_1p_scale(id, &catalog)),
                        rot,
                        pose.pos_m,
                    );
                    let frame = mats[mesh.bone_by_name["weapon_body"]];
                    let at = |name| bone_world_pos(&mesh, &mats, name).unwrap();
                    let mut left = at("hand_left_ik");
                    if !clips.drives_left_wrist(pose.anim.clip) {
                        left = animated_left_wrist(&mesh, &mats, pose, frame, left);
                    }
                    let (verts, _) = first_person_arms(
                        pose,
                        rot,
                        model,
                        frame,
                        at("hand_right_ik"),
                        left,
                        None,
                        1.28,
                        contacts,
                        None,
                        None,
                        70.0,
                        0.0,
                        0.0,
                        0.0,
                    );
                    let (_, left) = verts.split_at(verts.len() / 2);
                    let center = |start: usize| {
                        (0..4)
                            .map(|k| Vec3::from_array(left[start + k * 4].pos))
                            .sum::<Vec3>()
                            * 0.25
                    };
                    let wrist = center(17);
                    assert!(left.iter().all(|v| Vec3::from_array(v.pos).is_finite()));
                    if let Some(previous) = last {
                        max_delta = max_delta.max(wrist.distance(previous));
                    }
                    last = Some(wrist);
                    max_reach = max_reach.max(center(0).distance(wrist));
                    if id == "ak12_2023"
                        && kind == 2
                        && (0.66..0.87).contains(&pose.reload_progress_01)
                    {
                        let local = (model * frame).inverse();
                        for vert in &left[32..] {
                            max_crossing =
                                max_crossing.max(local.transform_point3(vert.pos.into()).x);
                        }
                    }
                }
            }
            assert!(
                max_crossing < -0.018 && max_delta < 0.045 && max_reach < 0.92,
                "{id} reach={max_reach} crossing={max_crossing} delta={max_delta}"
            );
        }
    }

    #[test]
    fn sleeve_does_not_twist_at_vertical() {
        let limb = |angle: f32| {
            let mut verts = Vec::new();
            let direction = Quat::from_rotation_x(angle) * Vec3::NEG_Z;
            emit_connected_limb(
                &mut verts,
                &mut Vec::new(),
                Vec3::new(-0.2, -0.3, 0.),
                Vec3::ZERO,
                direction * 0.23,
                0.0775,
                0.46,
                None,
            );
            verts
        };
        // Rotating -Z about X gives z = -cos(angle). Cover both signs of Y.
        for angle in [
            std::f32::consts::FRAC_PI_2,
            (-0.92_f32).acos(),
            std::f32::consts::PI,
        ] {
            for center in [angle, -angle] {
                let a = limb(center - 0.001);
                let b = limb(center + 0.001);
                assert!(!a.is_empty() && a.len() == b.len());
                for (u, v) in a.iter().zip(&b) {
                    let delta = Vec3::from_array(u.pos).distance(v.pos.into());
                    assert!(delta < 0.002, "wrist twist at {center}: {delta} m");
                }
            }
        }
    }

    #[test]
    fn wrist_axes_stay_orthonormal_when_folding_back_toward_the_camera() {
        for azimuth in 0..16 {
            let angle = azimuth as f32 * std::f32::consts::TAU / 16.;
            let radial = Quat::from_rotation_z(angle) * Vec3::X;
            for z in [-1.0_f32, -0.5, 0.0] {
                let dir = Vec3::Z * z + radial * (1. - z * z).sqrt();
                let (r, u) = wrist_axes(dir, 0.46);
                let expected =
                    Quat::from_rotation_arc(Vec3::NEG_Z, dir) * Quat::from_rotation_z(-0.46);
                assert!(r.distance(expected * Vec3::X) < 1e-5);
                assert!(u.distance(expected * Vec3::Y) < 1e-5);
            }
            let mut last = None::<Vec3>;
            for z in [0.9199_f32, 0.9201, 0.99, 0.99999, 1.0] {
                let dir = Vec3::Z * z + radial * (1. - z * z).sqrt();
                let (r, u) = wrist_axes(dir, 0.46);
                assert!((r.length() - 1.).abs() < 1e-5 && (u.length() - 1.).abs() < 1e-5);
                assert!(r.cross(u).distance(-dir) < 1e-5);
                if let Some(prev) = last {
                    assert!(prev.distance(r) < 0.35, "azimuth={azimuth}, z={z}");
                }
                last = Some(r);
            }
        }
    }

    #[test]
    fn glove_faces_follow_the_prop_through_inspection() {
        use crate::infantry::state::compute_viewmodel_pose;
        let root = crate::vehicle::catalog::default_assets_root();
        let catalog = ClientWeaponCatalog::load_from_assets(&root);
        for id in ["m4a1_block2", "svds", "awm_338", "ak12_2023"] {
            let raw =
                std::fs::read_to_string(root.join(format!("weapons/{id}/{id}.geo.json"))).unwrap();
            let baked = bake_geo_model(&parse_geo_json(&raw).unwrap(), 32.);
            let anims = load_weapon_animation_set(&root, id);
            let min_y = baked
                .vertices
                .iter()
                .filter(|v| v.bone_idx as usize == baked.bone_by_name["handguard"])
                .map(|v| v.pos[1])
                .fold(f32::INFINITY, f32::min);
            let max_x = baked
                .vertices
                .iter()
                .filter(|v| v.bone_idx as usize == baked.bone_by_name["pistol_grip"])
                .map(|v| v.pos[0])
                .fold(f32::NEG_INFINITY, f32::max);
            let contacts = PalmContacts::from_mesh(&baked);
            let mut worst = glam::Vec4::splat(f32::NEG_INFINITY);
            for step in 0..=120 {
                let ctrl = InfantryControlState {
                    inspect_elapsed_s: Some(anims.clips["inspect"].length_s * step as f32 / 120.),
                    ..Default::default()
                };
                let pose = compute_viewmodel_pose(id, "", 0, &ctrl, &catalog);
                let mats = evaluate_weapon_bones(&baked, &anims, pose.anim);
                let rot = Quat::from_euler(
                    EulerRot::YXZ,
                    pose.rot_deg.y.to_radians(),
                    pose.rot_deg.x.to_radians(),
                    pose.rot_deg.z.to_radians(),
                );
                let model = Mat4::from_scale_rotation_translation(
                    Vec3::splat(weapon_1p_scale(id, &catalog)),
                    rot,
                    pose.pos_m,
                );
                let frame = mats[baked.bone_by_name["weapon_body"]];
                let at = |name| bone_world_pos(&baked, &mats, name).unwrap();
                let (verts, _) = first_person_arms(
                    pose,
                    rot,
                    model,
                    frame,
                    at("hand_right_ik"),
                    at("hand_left_ik"),
                    None,
                    1.28,
                    contacts,
                    None,
                    None,
                    70.0,
                    0.0,
                    0.0,
                    0.0,
                );
                let local = (model * frame).inverse();
                let (right, left) = verts.split_at(verts.len() / 2);
                let pos = |v: &GeoVertex| local.transform_point3(v.pos.into());
                let left_depth = left
                    .iter()
                    .rev()
                    .take(20)
                    .map(|v| pos(v).y - min_y)
                    .fold(f32::NEG_INFINITY, f32::max);
                let right_depth = right
                    .iter()
                    .rev()
                    .take(20)
                    .map(|v| max_x - pos(v).x)
                    .fold(f32::NEG_INFINITY, f32::max);
                // A single corner touching an infinite plane is not a hold.
                // Check the midpoints of the actual glove edges as well.
                let edge_gap = |hand: &[GeoVertex], left: bool| {
                    let mut gap = f32::INFINITY;
                    for quad in hand[hand.len() - 20..hand.len() - 4].as_chunks::<4>().0 {
                        for (a, b) in [(0, 3), (1, 2)] {
                            let mid = (pos(&quad[a]) + pos(&quad[b])) * 0.5;
                            let d = if left { min_y - mid.y } else { mid.x - max_x };
                            gap = gap.min(d);
                        }
                    }
                    gap
                };
                worst = worst.max(glam::Vec4::new(
                    left_depth,
                    right_depth,
                    edge_gap(left, true),
                    edge_gap(right, false),
                ));
            }
            assert!(
                worst.max_element() < 0.008,
                "{id} glove overlap (L,R), gap: {worst:?}"
            );
        }
    }

    #[test]
    fn long_reach_keeps_visible_forearm_at_authored_length() {
        let shoulder = Vec3::new(-0.27, -0.36, 0.02);
        for z in [-0.29, -0.48, -0.72, -0.93] {
            let wrist = Vec3::new(-0.04, -0.16, z);
            let len = 0.233;
            let elbow = sleeve_elbow(shoulder, wrist, Vec3::NEG_Y, len);
            assert!((elbow.distance(wrist) - len).abs() < 1e-4);
            if z == -0.29 {
                assert!((shoulder.distance(elbow) - len).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn block_hands_use_one_closed_end_per_sleeve() {
        let (mut vertices, mut indices) = (Vec::new(), Vec::new());
        for side in [-1., 1.] {
            emit_connected_limb(
                &mut vertices,
                &mut indices,
                Vec3::new(side * 0.2, 0., 0.),
                Vec3::new(side * 0.2, -0.3, 0.),
                Vec3::new(side * 0.2, -0.15, -0.3),
                0.075,
                0.,
                None,
            );
        }
        assert_eq!(vertices.len(), 2 * (3 * 4 + 1) * 4);
        assert!(vertices.len() <= ARM_MAX_VERTS && indices.len() <= ARM_MAX_INDICES);
        assert!(indices.iter().all(|i| (*i as usize) < vertices.len()));
    }

    #[test]
    fn two_bone_ik_preserves_segment_lengths() {
        let shoulder = Vec3::new(0.28, -0.34, 0.04);
        let hand = Vec3::new(0.18, -0.22, -0.36);
        let elbow = solve_two_bone_ik(
            shoulder,
            hand,
            shoulder + Vec3::new(0.2, -0.4, 0.35),
            0.30,
            0.29,
        );
        assert!((elbow.distance(shoulder) - 0.30).abs() < 0.01);
        assert!((elbow.distance(hand) - 0.29).abs() < 0.01);
    }

    #[test]
    fn lens_opens_only_for_equipped_optics_at_eye() {
        let radius = |mag, ads| lens_aperture(1280., 720., mag, ads)[2];
        assert_eq!(radius(0., 1.), 0.);
        assert_eq!(radius(8., 0.5), 0.);
        assert!(radius(1., 1.) < radius(4., 1.));
        assert_eq!(radius(8., 1.), scope_radius(720., 8.));
        assert_eq!(radius(1., 1.), 0.);
        assert!(std::mem::size_of::<ViewmodelUniforms>() <= VM_UNIFORM_STRIDE);
    }

    #[test]
    fn live_scope_projection_tracks_3d_eyepiece_under_heavy_recoil_pitch_and_kickback() {
        let root = crate::vehicle::catalog::default_assets_root();
        let catalog = ClientWeaponCatalog::load_from_assets(&root);
        let rs = catalog.render_spec("awm_338").unwrap();
        let opt = catalog.attachment_def("optic_pm2_8x").unwrap();
        let eye_u = catalog.optic_eye_anchor("optic_pm2_8x").unwrap();
        let eye_local_m = Vec3::new(-eye_u[0] / 32.0, eye_u[1] / 32.0, eye_u[2] / 32.0);
        let ret_local_m = Vec3::new(-eye_u[0] / 32.0, eye_u[1] / 32.0, (eye_u[2] - 0.85) / 32.0);
        let slot_local_m = Vec3::new(
            -rs.anchors.slot_optic[0] / 32.0,
            rs.anchors.slot_optic[1] / 32.0,
            rs.anchors.slot_optic[2] / 32.0,
        );
        let aspect = 16.0_f32 / 9.0;
        let proj = reverse_z_perspective_rh(70.0_f32.to_radians(), aspect, 0.03);
        let scale = weapon_1p_scale("awm_338", &catalog);

        // At rest ADS, projected ocular sits at dead-center (0.5, 0.5).
        let rest_ctrl = InfantryControlState {
            ads_progress_01: 1.0,
            fire_anim_s: 1.0,
            ..Default::default()
        };
        let rest_pose =
            crate::infantry::state::compute_viewmodel_pose("awm_338", "optic_pm2_8x", 0, &rest_ctrl, &catalog);
        let rest_rot = Quat::from_euler(
            EulerRot::YXZ,
            rest_pose.rot_deg.y.to_radians(),
            rest_pose.rot_deg.x.to_radians(),
            rest_pose.rot_deg.z.to_radians(),
        );
        let rest_m =
            Mat4::from_scale_rotation_translation(Vec3::splat(scale), rest_rot, rest_pose.pos_m)
                * Mat4::from_translation(slot_local_m);
        let rest_proj = project_live_scope_aperture(
            proj,
            rest_m,
            eye_local_m,
            ret_local_m,
            Some(-8.4 / 32.0),
            opt.ocular_lens_radius_u,
            opt.magnification,
            rest_pose.ads_t,
            aspect,
            Vec2::ZERO,
            [0.0; 3],
        );
        assert!(rest_proj.active && rest_proj.magnified);
        assert!((rest_proj.center_uv[0] - 0.5).abs() < 0.015);
        assert!((rest_proj.center_uv[1] - 0.5).abs() < 0.015);
        assert!(rest_proj.radius_h > 0.20 && rest_proj.radius_h < 0.32);
        assert!(
            rest_proj.objective_ndc_z > 0.01 && rest_proj.objective_ndc_z < 0.4,
            "magnified scope must expose reverse-Z objective depth so front barrel stays visible: {}",
            rest_proj.objective_ndc_z
        );

        // Under heavy gunfire recoil pitch + Z kickback, live projection MUST track exact 3D eye_anchor!
        let mut kick_ctrl = InfantryControlState {
            ads_progress_01: 1.0,
            fire_anim_s: 0.04,
            ..Default::default()
        };
        kick_ctrl.recoil.spring_z_m = 0.055;
        kick_ctrl.recoil.spring_pitch_deg = 5.5;
        kick_ctrl.recoil.spring_roll_deg = 3.2;
        let kick_pose =
            crate::infantry::state::compute_viewmodel_pose("awm_338", "optic_pm2_8x", 0, &kick_ctrl, &catalog);
        let kick_rot = Quat::from_euler(
            EulerRot::YXZ,
            kick_pose.rot_deg.y.to_radians(),
            kick_pose.rot_deg.x.to_radians(),
            kick_pose.rot_deg.z.to_radians(),
        );
        let kick_m =
            Mat4::from_scale_rotation_translation(Vec3::splat(scale), kick_rot, kick_pose.pos_m)
                * Mat4::from_translation(slot_local_m);
        let kick_proj = project_live_scope_aperture(
            proj,
            kick_m,
            eye_local_m,
            ret_local_m,
            Some(-8.4 / 32.0),
            opt.ocular_lens_radius_u,
            opt.magnification,
            kick_pose.ads_t,
            aspect,
            Vec2::ZERO,
            [0.4, 5.5, 0.055],
        );
        let expected_uv = project_vm_point_uv(proj, kick_m.transform_point3(eye_local_m)).unwrap();
        assert!((kick_proj.center_uv[0] - expected_uv[0]).abs() < 1e-5);
        assert!((kick_proj.center_uv[1] - expected_uv[1]).abs() < 1e-5);
        // Kickback shifts & scales the eyepiece with the 3D scope housing and drives recoil eyebox shadow.
        assert!(
            (kick_proj.center_uv[1] - rest_proj.center_uv[1]).abs() > 0.004
                && kick_proj.radius_h > rest_proj.radius_h
        );
        assert!(kick_proj.recoil_kick_01 > 0.5);
        assert!(kick_proj.eyebox[2] > 0.35);
    }

    #[test]
    fn reverse_z_perspective_maps_near_to_one_and_far_toward_zero() {
        let proj = reverse_z_perspective_rh(70.0_f32.to_radians(), 16.0 / 9.0, 0.03);
        let near_p = proj * glam::Vec4::new(0.0, 0.0, -0.03, 1.0);
        let far_p = proj * glam::Vec4::new(0.0, 0.0, -10.0, 1.0);
        assert!((near_p.z / near_p.w - 1.0).abs() < 1e-4);
        assert!(far_p.z / far_p.w > 0.0 && far_p.z / far_p.w < 0.01);
    }

    #[test]
    fn skinned_limb_emits_finite_ccw_geometry_and_flash_emits_two_quads() {
        let mut verts = Vec::new();
        let mut idxs = Vec::new();
        emit_connected_limb(
            &mut verts,
            &mut idxs,
            Vec3::new(0.27, -0.35, 0.06),
            Vec3::new(0.29, -0.44, -0.14),
            Vec3::new(0.16, -0.22, -0.36),
            0.0775,
            -0.28,
            Some((false, false)),
        );
        assert!(!verts.is_empty());
        assert_eq!(idxs.len() % 3, 0);
        assert!(verts.iter().all(|v| v.pos.iter().all(|x| x.is_finite())));
        assert!(
            verts.iter().all(|v| v.uv[0] >= 40.0 / 64.0 - 1e-4 && v.uv[0] <= 56.0 / 64.0 + 1e-4),
            "right player skin arm UVs must lie within 64x64 right arm region"
        );
        // Verify fist cap emits outward +dir1 face and side quads have outward CCW winding.
        let dir1 = (Vec3::new(0.16, -0.22, -0.36) - Vec3::new(0.29, -0.44, -0.14)).normalize();
        assert!(
            verts.iter().any(|v| Vec3::from_array(v.normal).dot(dir1) > 0.99),
            "fist end cap must emit outward +dir1 face"
        );
        // Verify 2nd sleeve overlay compositing onto base arm pixels.
        let mut skin = vec![0u8; 64 * 64 * 4];
        let base_px = (20 * 64 + 44) * 4;
        let ov_px = (36 * 64 + 44) * 4;
        skin[base_px..base_px + 4].copy_from_slice(&[200, 160, 120, 255]);
        skin[ov_px..ov_px + 4].copy_from_slice(&[40, 80, 40, 255]);
        let flat = flatten_player_arm_overlays(&skin, false);
        assert_eq!(&flat[base_px..base_px + 4], &[40, 80, 40, 255]);

        let mut fv = Vec::new();
        let mut fi = Vec::new();
        emit_muzzle_flash_quads(&mut fv, &mut fi, Vec3::new(0.1, -0.1, -0.8), 0.14, 2, 0.0);
        assert_eq!(fv.len(), 8);
        assert_eq!(fi.len(), 12);
        fv.clear();
        fi.clear();
        emit_muzzle_flash_quads(&mut fv, &mut fi, Vec3::new(0.1, -0.1, -0.8), 0.14, 3, 1.0);
        assert_eq!(fv.len(), 16);
        assert_eq!(fi.len(), 24);
    }

    #[test]
    fn viewmodel_lighting_dims_indoors_preserves_torchlight_and_keeps_ui_legible() {
        let outdoor_day = compute_viewmodel_light(1.0, 1.0, 0.0, false);
        let indoor_dark = compute_viewmodel_light(1.0, 0.0, 0.0, false);
        let indoor_torch = compute_viewmodel_light(0.0, 0.0, 14.0 / 15.0, false);
        let dark_ui = compute_viewmodel_light(0.0, 0.0, 0.0, true);
        let nan_safe = compute_viewmodel_light(f32::NAN, f32::INFINITY, -5.0, false);

        assert!(outdoor_day >= 0.95, "outdoor_day={outdoor_day}");
        assert!(
            (0.18..=0.35).contains(&indoor_dark),
            "indoor hands must dim inside dark rooms: {indoor_dark}"
        );
        assert!(indoor_torch >= 0.80, "indoor torchlight={indoor_torch}");
        assert!(dark_ui >= 0.40, "interactive radio/workbench floor={dark_ui}");
        assert!(nan_safe.is_finite() && (0.14..=1.0).contains(&nan_safe));
    }

    #[test]
    fn eye_light_interpolates_both_channels_across_cell_and_section_boundaries() {
        use bevy::math::DVec3;
        let sample = |p: BlockPos| Some(if p.x < -16 { 0x0f } else { 0xf0 });
        let at = |x: f64| eye_light(DVec3::new(x, -58.2, 0.1), sample).unwrap();
        assert_eq!(at(-16.5), Vec2::X);
        assert!(at(-16.).abs_diff_eq(Vec2::splat(0.5), 1e-6));
        assert_eq!(at(-15.5), Vec2::Y);
        assert!(at(-16.001).abs_diff_eq(at(-15.999), 0.003));
        let corner = eye_light(DVec3::ZERO, |p| {
            Some(if p == BlockPos::new(-1, -1, -1) {
                0xf0
            } else {
                0x00
            })
        })
        .unwrap();
        assert!(corner.abs_diff_eq(Vec2::new(0., 0.125), 1e-6));
    }

    #[test]
    fn eye_light_never_counts_unloaded_cells_as_a_bright_or_dark_voxel() {
        use bevy::math::DVec3;
        let p = DVec3::new(16., -58.2, -16.);
        let partial = eye_light(p, |b| (b.x < 16).then_some(0x96)).unwrap();
        assert!(partial.abs_diff_eq(Vec2::new(0.4, 0.6), 1e-6));
        assert!(eye_light(p, |_| None).is_none());
        assert!(eye_light(DVec3::NAN, |_| Some(15)).is_none());
        assert!(
            eye_light(p, |_| Some(0))
                .unwrap()
                .abs_diff_eq(Vec2::ZERO, 1e-6)
        );
    }

    #[test]
    fn adaptation_is_frame_independent_and_starts_fresh_at_a_new_location() {
        use bevy::math::DVec3;
        let mut mid = vec![];
        for fps in [30, 60, 120, 144] {
            let dt = 1. / fps as f32;
            let mut eye = EyeAdaptation::default();
            let start = DVec3::new(1_090_822., -58.2, -11_290_442.);
            assert_eq!(eye.step(start, Vec2::X, dt), Vec2::X);
            let mut v = Vec2::X;
            for k in 1..=fps / 6 {
                let p = start + DVec3::X * (k as f64 * 8. / fps as f64);
                v = eye.step(p, Vec2::Y, dt);
            }
            assert!(v.y > 0.68 && v.y < 0.93, "{v:?}");
            mid.push(v);
            assert_eq!(eye.step(start + DVec3::X * 65., Vec2::X, dt), Vec2::X);
            assert_eq!(eye.step(start + DVec3::X * 65., Vec2::Y, f32::NAN), Vec2::Y);
        }
        assert!(mid.windows(2).all(|p| p[0].abs_diff_eq(p[1], 0.0001)));
    }

    #[test]
    fn warm_surface_tint_is_not_diluted_by_the_visibility_floor_in_a_roofed_room() {
        let day = compute_viewmodel_tint(1., 0., 10. / 15., false);
        let night = compute_viewmodel_tint(0., 0., 10. / 15., false);
        assert!(Vec3::from(day).abs_diff_eq(Vec3::from(night), 0.005));
        let outside = compute_viewmodel_tint(1., 1., 2. / 15., false);
        assert!(Vec3::from(outside).abs_diff_eq(Vec3::ONE, 0.02));
    }

    #[test]
    fn viewmodel_torchlight_applies_warm_tint_and_nonlinear_falloff() {
        let out_tint = compute_viewmodel_tint(1.0, 1.0, 0.0, false);
        let dark_tint = compute_viewmodel_tint(1.0, 0.0, 0.0, false);
        let torch_tint = compute_viewmodel_tint(1.0, 0.0, 11.0 / 15.0, false);
        let ui_tint = compute_viewmodel_tint(1.0, 0.0, 14.0 / 15.0, true);
        let mid_torch_l = compute_viewmodel_light(1.0, 0.0, 11.0 / 15.0, false);

        assert_eq!(out_tint, [1.0, 1.0, 1.0]);
        assert_eq!(dark_tint, [1.0, 1.0, 1.0]);
        assert_eq!(ui_tint, [1.0, 1.0, 1.0]);
        assert!(
            torch_tint[0] > 1.08 && torch_tint[2] < 0.78 && torch_tint[0] > torch_tint[2] * 1.4,
            "indoor torch must apply warm tint matching world block_glow: {torch_tint:?}"
        );
        assert!(
            mid_torch_l < 0.62,
            "3-block torch must dim noticeably below outdoor midday: {mid_torch_l}"
        );
    }

    #[test]
    fn body_anchored_shoulders_follow_real_torso_in_hipfire_and_relax_in_ads() {
        let def_r = Vec3::new(0.27, -0.35, 0.06);
        let def_l = Vec3::new(-0.27, -0.36, 0.02);
        let body = [Vec3::new(0.36, -0.44, -0.22), Vec3::new(-0.36, -0.44, -0.22)];
        // Looking downward anchors shoulders to the visible chest.
        let (r_hip, l_hip, _) =
            resolve_body_anchored_shoulders(def_r, def_l, Some(body), 70.0, 55.0, 0.0, 0.0, 0.0);
        // Looking upward keeps lower-frame default shoulders so arms never narrow/stretch.
        let (r_up, l_up, _) =
            resolve_body_anchored_shoulders(def_r, def_l, Some(body), 70.0, -65.0, 0.0, 0.0, 0.0);
        let (r_ads, l_ads, _) =
            resolve_body_anchored_shoulders(def_r, def_l, Some(body), 70.0, 55.0, 1.0, 0.0, 0.0);
        assert!((r_hip - body[0]).length() < 0.02 && (l_hip - body[1]).length() < 0.02);
        assert!((r_up - def_r).length() < 1e-4 && (l_up - def_l).length() < 1e-4);
        assert!((r_ads - def_r).length() < 1e-4 && (l_ads - def_l).length() < 1e-4);
    }

    #[test]
    fn world_sun_dir_transforms_into_view_space_under_yaw_pitch_and_gates_indoors() {
        use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

        assert_eq!(std::mem::size_of::<ViewmodelUniforms>(), 304);
        assert_eq!(std::mem::size_of::<ViewmodelUniforms>() % 16, 0);

        // World sun to East (+X): identity camera keeps sun at +X, yawing 90 deg right puts sun ahead (-Z).
        let east = Vec3::X;
        let (dir_id, spec_day) =
            compute_viewmodel_sun_view(Some(east), Quat::IDENTITY, true, 1.0, 1.0, false);
        assert!(dir_id.abs_diff_eq(Vec3::X, 1e-5));
        assert!((spec_day - 1.0).abs() < 1e-5);

        let yaw_right = Quat::from_rotation_y(-FRAC_PI_2);
        let (dir_yaw, _) =
            compute_viewmodel_sun_view(Some(east), yaw_right, true, 1.0, 1.0, false);
        assert!(
            dir_yaw.abs_diff_eq(Vec3::NEG_Z, 1e-5),
            "looking East toward East sun must place view-space sun straight ahead (-Z): {dir_yaw:?}"
        );

        // Pitching 45 deg upward toward an overhead (+Y) sun tilts view-space sun forward (-Z, +Y).
        let pitch_up = Quat::from_rotation_x(FRAC_PI_4);
        let (dir_pitch, _) =
            compute_viewmodel_sun_view(Some(Vec3::Y), pitch_up, true, 1.0, 1.0, false);
        let expected_pitch = Vec3::new(0.0, FRAC_PI_4.cos(), -FRAC_PI_4.sin());
        assert!(dir_pitch.abs_diff_eq(expected_pitch, 1e-5), "dir_pitch={dir_pitch:?}");

        // Combined yaw + pitch matches exact cam_rot.inverse() * world_sun.
        let oblique_sun = Vec3::new(-0.55, 0.72, 0.42).normalize();
        let cam_rot = Quat::from_euler(EulerRot::YXZ, 0.78, -0.34, 0.0);
        let (dir_combo, _) =
            compute_viewmodel_sun_view(Some(oblique_sun), cam_rot, true, 1.0, 1.0, false);
        let expected_combo = (cam_rot.inverse() * oblique_sun).normalize();
        assert!(dir_combo.abs_diff_eq(expected_combo, 1e-5));

        // Roofed indoor room suppresses direct sun specular even at midday.
        let (dir_indoor, spec_indoor) =
            compute_viewmodel_sun_view(Some(oblique_sun), cam_rot, true, 1.0, 0.0, false);
        assert!(dir_indoor.is_finite() && (dir_indoor.length() - 1.0).abs() < 1e-4);
        assert_eq!(spec_indoor, 0.0, "indoor room must not get direct sunlight specular");

        // Nighttime outdoors drastically attenuates specular compared to sunlit midday.
        let (_, spec_night) =
            compute_viewmodel_sun_view(Some(oblique_sun), cam_rot, true, 0.0, 1.0, false);
        assert!(spec_night < 0.15 && spec_day > spec_night * 8.0);

        // Absent ExtractedSky + NaN inputs stay clean, finite, and normalized.
        let (dir_fallback, spec_fallback) =
            compute_viewmodel_sun_view(None, Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0), true, f32::NAN, f32::NAN, false);
        assert!(dir_fallback.is_finite() && (dir_fallback.length() - 1.0).abs() < 1e-4);
        assert!(spec_fallback.is_finite() && (0.0..=1.0).contains(&spec_fallback));

        // UI/workbench focus stays invariant to camera rotation.
        let (dir_ui_a, spec_ui_a) =
            compute_viewmodel_sun_view(Some(oblique_sun), cam_rot, true, 0.0, 0.0, true);
        let (dir_ui_b, spec_ui_b) =
            compute_viewmodel_sun_view(Some(Vec3::NEG_X), Quat::IDENTITY, true, 1.0, 1.0, true);
        assert!(dir_ui_a.abs_diff_eq(dir_ui_b, 1e-6));
        assert_eq!(spec_ui_a, spec_ui_b);
    }

    #[test]
    fn muzzle_light_carries_posed_view_space_position_and_flash_intensity() {
        let root = crate::vehicle::catalog::default_assets_root();
        let catalog = ClientWeaponCatalog::load_from_assets(&root);
        let raw = std::fs::read_to_string(root.join("weapons/ak12_2023/ak12_2023.geo.json")).unwrap();
        let baked = bake_geo_model(&parse_geo_json(&raw).unwrap(), 32.0);
        let spec = catalog.render_spec("ak12_2023").unwrap();
        let tip = catalog.visual_tip(spec, "");
        let upm = spec.units_per_meter.max(1.0);
        let weapon_model = Mat4::from_scale_rotation_translation(
            Vec3::splat(weapon_1p_scale("ak12_2023", &catalog)),
            Quat::IDENTITY,
            Vec3::new(0.14, -0.18, -0.32),
        );
        let mut bone_mats = [Mat4::IDENTITY; MAX_WEAPON_BONES];
        let slot_idx = baked.bone_by_name["slot_muzzle"];
        let kick_shift = Vec3::new(0.0, 0.015, 0.04);
        bone_mats[slot_idx] = Mat4::from_translation(kick_shift);

        // Idle (not firing): finite view-space muzzle position in front of eye, zero flash intensity.
        let idle = compute_viewmodel_muzzle_light(
            weapon_model,
            Some(&baked),
            &bone_mats,
            Mat4::IDENTITY,
            tip,
            upm,
            0.0,
            1.0,
        );
        assert!(idle.iter().all(|v| v.is_finite()));
        assert!(idle[2] < -0.4, "rifle muzzle must lie well in front of camera: {idle:?}");
        assert_eq!(idle[3], 0.0);

        let expected_tip_local = Vec3::new(-tip[0], tip[1], tip[2]) / upm;
        let expected_view =
            weapon_model.transform_point3(bone_mats[slot_idx].transform_point3(expected_tip_local));
        assert!(Vec3::new(idle[0], idle[1], idle[2]).abs_diff_eq(expected_view, 1e-5));

        // Active muzzle flash: same live view-space position and positive flash intensity.
        let firing = compute_viewmodel_muzzle_light(
            weapon_model,
            Some(&baked),
            &bone_mats,
            Mat4::IDENTITY,
            tip,
            upm,
            0.90,
            0.95,
        );
        assert!(Vec3::new(firing[0], firing[1], firing[2]).abs_diff_eq(expected_view, 1e-5));
        assert!(firing[3] > 0.75 && firing[3] <= 1.0, "firing flash intensity={}", firing[3]);

        // Zero visual_tip falls back cleanly to baked muzzle bone pivot; NaN inputs stay finite & silent.
        let from_bone = compute_viewmodel_muzzle_light(
            weapon_model,
            Some(&baked),
            &bone_mats,
            Mat4::IDENTITY,
            [0.0; 3],
            upm,
            0.5,
            0.8,
        );
        assert!(from_bone.iter().all(|v| v.is_finite()) && from_bone[2] < -0.3 && from_bone[3] > 0.3);

        let nan_safe = compute_viewmodel_muzzle_light(
            Mat4::from_translation(Vec3::NAN),
            None,
            &bone_mats,
            Mat4::IDENTITY,
            [f32::NAN; 3],
            f32::NAN,
            f32::NAN,
            f32::INFINITY,
        );
        assert!(nan_safe.iter().all(|v| v.is_finite()));
        assert_eq!(nan_safe[3], 0.0);
    }

    #[test]
    fn viewmodel_wgsl_validates_with_naga() {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};

        let src = include_str!("../shaders/viewmodel.wgsl");
        let module = wgpu::naga::front::wgsl::parse_str(src)
            .unwrap_or_else(|e| panic!("viewmodel.wgsl parse failed:\n{}", e.emit_to_string(src)));
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| {
                panic!("viewmodel.wgsl validation failed:\n{}", e.emit_to_string(src))
            });
    }

    #[test]
    fn parkour_palm_release_smoothsteps_near_minus_018_without_one_frame_snap() {
        let mut prev = parkour_palm_release(0.5, Some(-0.45));
        assert!((prev - 1.0).abs() < 1e-5, "far palm keeps full reach");
        // Sweep continuously from -0.45 m across -0.18 m past the -0.05 m clip plane in 1 cm steps.
        for step in 1..=50 {
            let z = -0.45 + step as f32 * 0.01;
            let cur = parkour_palm_release(0.5, Some(z));
            assert!(
                cur <= prev + 1e-6,
                "release must decrease monotonically as palm approaches eye: z={z} cur={cur} prev={prev}"
            );
            assert!(
                (prev - cur) < 0.09,
                "release must not snap in 1 frame near z={z}: delta={}",
                prev - cur
            );
            prev = cur;
        }
        // Strictly midway through the fade around v.z = -0.18 (neither 0 nor 1).
        let mid = parkour_palm_release(0.5, Some(-0.18));
        assert!(mid > 0.05 && mid < 0.6, "expected smooth partial release at -0.18, got {mid}");
        // Already zero before -0.05 so `palms = None` transition causes zero hand jump.
        assert_eq!(parkour_palm_release(0.5, Some(-0.12)), 0.0);
        assert_eq!(parkour_palm_release(0.5, Some(-0.05)), 0.0);
        assert_eq!(parkour_palm_release(0.5, Some(0.05)), 0.0);
        assert_eq!(parkour_palm_release(0.5, Some(f32::NAN)), 0.0);
        // Without palm Z, preserves pure parkour progress curve.
        assert!((parkour_palm_release(0.5, None) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn patch_laser_to_live_muzzle_updates_origin_and_guards_nan() {
        let mut beam = ActiveLaserBeam {
            origin: [1.0, 2.0, 3.0],
            end: [10.0, 2.0, 3.0],
            hit_surface: true,
            is_ir: false,
            ambient_light_01: 0.4,
            max_range_m: 75.0,
        };
        patch_laser_to_live_muzzle(&mut beam, glam::DVec3::new(1.25, 2.15, 2.90));
        assert_eq!(beam.origin, [1.25, 2.15, 2.90]);
        assert_eq!(beam.end, [10.0, 2.0, 3.0]);
        patch_laser_to_live_muzzle(&mut beam, glam::DVec3::NAN);
        assert_eq!(beam.origin, [1.25, 2.15, 2.90]);
    }

    #[test]
    fn scope_eyebox_responds_to_lean_ads_wobble_and_ads_entry_phase() {
        let rest = InfantryControlState::default();
        assert_eq!(compute_scope_lens_motion(&rest), Vec2::ZERO);

        // Tactical Q/E lean shifts eyebox shadow oppositely along X and slightly along Y.
        let lean_left = compute_scope_lens_motion(&InfantryControlState {
            lean_01: -1.0,
            eff_lean_01: -1.0,
            ..Default::default()
        });
        let lean_right = compute_scope_lens_motion(&InfantryControlState {
            lean_01: 1.0,
            eff_lean_01: 1.0,
            ..Default::default()
        });
        assert!(lean_left.x < -0.25 && lean_right.x > 0.25);
        assert!((lean_left.x + lean_right.x).abs() < 1e-5);
        assert!(lean_left.y > 0.05 && (lean_left.y - lean_right.y).abs() < 1e-5);
        let blocked = InfantryControlState {
            lean_01: 1.0,
            eff_lean_01: 0.0,
            ..Default::default()
        };
        assert_eq!(compute_scope_lens_motion(&blocked), Vec2::ZERO);
        let catalog = ClientWeaponCatalog::default();
        let offsets = |ctrl: &InfantryControlState| {
            let pose = build_range10_1p_input("s0_ember", "", 0, ctrl, &catalog);
            (pose.delta_pos_m, pose.delta_rot_deg)
        };
        assert_eq!(offsets(&blocked), offsets(&rest));
        let partial = InfantryControlState {
            eff_lean_01: 0.5,
            ..blocked
        };
        assert!(compute_scope_lens_motion(&partial).distance(lean_right * 0.5) < 1e-5);
        assert!((offsets(&partial).1.z - offsets(&rest).1.z - 2.75).abs() < 1e-5);

        // ADS sight wobble shifts eyebox off-center and evolves smoothly with breath phase.
        let wob_a = compute_scope_lens_motion(&InfantryControlState {
            ads_wobble_01: 0.85,
            breath_phase_s: 0.0,
            ..Default::default()
        });
        let wob_b = compute_scope_lens_motion(&InfantryControlState {
            ads_wobble_01: 0.85,
            breath_phase_s: 1.2,
            ..Default::default()
        });
        assert!(wob_a.length() > 0.15 && (wob_a - wob_b).length() > 0.15);

        // Non-finite state stays finite and safe.
        let nan_motion = compute_scope_lens_motion(&InfantryControlState {
            lean_01: f32::NAN,
            eff_lean_01: f32::NAN,
            ads_wobble_01: f32::INFINITY,
            breath_phase_s: f32::NAN,
            ..Default::default()
        });
        assert!(nan_motion.is_finite());

        // ADS entry phase (ads_alpha < 1.0) shifts eye-relief offset & boosts shadow lag, then clears at full ADS.
        let aspect = 16.0_f32 / 9.0;
        let proj = reverse_z_perspective_rh(70.0_f32.to_radians(), aspect, 0.03);
        let optic_m = Mat4::from_translation(Vec3::new(0.0, 0.0, -0.24));
        let eye_m = Vec3::ZERO;
        let ret_m = Vec3::new(0.0, 0.0, -0.025);
        let entering = project_live_scope_aperture(
            proj,
            optic_m,
            eye_m,
            ret_m,
            None,
            1.4,
            8.0,
            0.74,
            aspect,
            Vec2::ZERO,
            [0.0; 3],
        );
        let settled = project_live_scope_aperture(
            proj,
            optic_m,
            eye_m,
            ret_m,
            None,
            1.4,
            8.0,
            1.0,
            aspect,
            Vec2::ZERO,
            [0.0; 3],
        );
        assert!(entering.active && entering.ads_alpha > 0.1 && entering.ads_alpha < 0.9);
        assert!(
            entering.eyebox[0].abs() > 0.10
                && entering.eyebox[1].abs() > 0.10
                && entering.eyebox[2] > 0.50,
            "ADS entry must drive eyebox shift & shadow magnitude: {:?}",
            entering.eyebox
        );
        assert!(
            settled.eyebox[2] < 1e-4,
            "settled stationary ADS must clear entry shadow: {:?}",
            settled.eyebox
        );

        // Lean + wobble propagate cleanly into scope_params() uniform output.
        let mut frame = ExtractedViewmodelRes::default();
        frame.0.active = true;
        frame.0.optic_mag = 8.0;
        frame.0.pose.ads_t = 1.0;
        frame.0.lens_motion = lean_right;
        let p_lean = frame.scope_params();
        assert!(p_lean[1] > 0.25 && p_lean[3] > 0.25 && p_lean[3] <= 1.0);
        frame.0.pose.ads_t = 0.74;
        frame.0.lens_motion = Vec2::ZERO;
        let p_entry = frame.scope_params();
        assert!(p_entry[1].abs() > 0.10 && p_entry[3] > 0.50);
    }

    #[test]
    fn customize_framing_keeps_weapon_and_slots_inside_viewport() {
        let root = crate::vehicle::catalog::default_assets_root();
        let cat = ClientWeaponCatalog::load_from_assets(&root);
        let aspect = 16.0_f32 / 9.0;
        let proj = reverse_z_perspective_rh(
            viewmodel_degrees(0.0, 1.0, false).to_radians(),
            aspect,
            0.015,
        );
        for id in ["m4a1_block2", "ak12_2023", "s0_cinder", "s0_pkm"] {
            let loaded = crate::infantry::range_asset::load_range10_weapon(&root, id).unwrap();
            let ctrl = InfantryControlState {
                customize_open: true,
                customize_blend_01: 1.0,
                ..Default::default()
            };
            let input = build_range10_1p_input(id, "", 0, &ctrl, &cat);
            let rpose = loaded.motion.live(
                crate::infantry::range_asset::RangeEvalInput {
                    clip: crate::infantry::range_asset::RangeClip::Idle,
                    phase: 0.0,
                    ads: 0.0,
                    motion: 0.0,
                    sprint: 0.0,
                    step: 0.0,
                    fire_pulse: 1.0,
                },
                None,
                input.live,
            );
            let view_from_actor = Mat4::from_quat(rpose.view_rotation())
                * Mat4::from_translation(-rpose.eye_pos_1p());
            let d_rot = Quat::from_euler(
                EulerRot::YXZ,
                input.delta_rot_deg.y.to_radians(),
                input.delta_rot_deg.x.to_radians(),
                input.delta_rot_deg.z.to_radians(),
            );
            let wep = Mat4::from_translation(input.delta_pos_m)
                * Mat4::from_quat(d_rot)
                * view_from_actor
                * rpose.weapon_body_mat();
            for sname in ["slot_optic", "slot_muzzle", "slot_underbarrel", "slot_tactical_side", "slot_mag"] {
                if let Some(&bidx) = loaded.baked.bone_by_name.get(sname) {
                    let piv = loaded.baked.bones[bidx].pivot_m;
                    let cam_pt = wep.transform_point3(piv);
                    let clip = proj * cam_pt.extend(1.0);
                    assert!(clip.w > 0.02, "{id} {sname}: behind camera ({cam_pt})");
                    let u = 0.5 + 0.5 * (clip.x / clip.w);
                    let v = 0.5 - 0.5 * (clip.y / clip.w);
                    assert!(
                        (0.05..=0.80).contains(&u) && (0.08..=0.92).contains(&v),
                        "{id} {sname}: customize anchor out of viewport u={u:.3} v={v:.3}"
                    );
                }
            }
        }
    }

    #[test]
    fn underbarrel_grips_retarget_left_hand_at_rest_and_release_during_reload() {
        let root = crate::vehicle::catalog::default_assets_root();
        let loaded = crate::infantry::range_asset::load_range10_weapon(&root, "s0_dune")
            .expect("s0_dune range10");
        let rest_pose = loaded.motion.live(
            crate::infantry::range_asset::RangeEvalInput::default(),
            None,
            crate::infantry::range_asset::Live::default(),
        );
        let reload_pose = loaded.motion.live(
            crate::infantry::range_asset::RangeEvalInput {
                clip: crate::infantry::range_asset::RangeClip::ReloadTactical,
                phase: 0.35,
                ..Default::default()
            },
            None,
            crate::infantry::range_asset::Live::default(),
        );
        let r_in = Range1PInput::default();
        let pose = ViewmodelPose::default();
        let (base_rest_v, _) = build_range10_1p_arms(
            &rest_pose,
            r_in,
            pose,
            Some(false),
            None,
            70.0,
            0.0,
            0.0,
            0.0,
            None,
        );
        let (base_rel_v, _) = build_range10_1p_arms(
            &reload_pose,
            r_in,
            pose,
            Some(false),
            None,
            70.0,
            0.0,
            0.0,
            0.0,
            None,
        );
        let left_fist_y = |verts: &[GeoVertex]| -> Vec3 {
            // Left arm is emitted second; last 4 vertices are the left fist cap.
            let n = verts.len();
            verts[n - 4..n]
                .iter()
                .map(|v| Vec3::from_array(v.pos))
                .sum::<Vec3>()
                * 0.25
        };
        let base_rest_fist = left_fist_y(&base_rest_v);
        let base_rel_fist = left_fist_y(&base_rel_v);

        for grip_id in [
            "grip_rk1_vert",
            "grip_afg2_angled",
            "grip_se5_express",
            "grip_b25u_canted",
        ] {
            let raw = std::fs::read_to_string(
                root.join(format!("weapons/attachments/{grip_id}/{grip_id}.geo.json")),
            )
            .expect(grip_id);
            let parsed = sector0_data::geo::parse_geo_json(&raw).expect(grip_id);
            let gbaked = crate::geo_mesh::bake_geo_model(&parsed, 32.0);
            let ov = resolve_grip_hand_override(
                grip_id,
                &gbaked,
                &loaded.baked,
                &rest_pose.bone_mats,
                loaded.motion.rest_wrist_l_body,
            )
            .expect(grip_id);
            let (grip_rest_v, _) = build_range10_1p_arms(
                &rest_pose,
                r_in,
                pose,
                Some(false),
                None,
                70.0,
                0.0,
                0.0,
                0.0,
                Some(ov),
            );
            let (grip_rel_v, _) = build_range10_1p_arms(
                &reload_pose,
                r_in,
                pose,
                Some(false),
                None,
                70.0,
                0.0,
                0.0,
                0.0,
                Some(ov),
            );
            let rest_shift = left_fist_y(&grip_rest_v).distance(base_rest_fist);
            let rel_shift = left_fist_y(&grip_rel_v).distance(base_rel_fist);
            assert!(
                rest_shift > 0.015,
                "{grip_id}: left hand must shift onto grip at rest (shift={rest_shift:.4} m)"
            );
            assert!(
                rel_shift < 0.005,
                "{grip_id}: left hand must release grip during reload (shift={rel_shift:.4} m)"
            );
        }

        // Verify all 12 Blockbench-rebuilt attachments parse, bake cleanly, and have zero NaNs.
        for att_id in [
            "optic_okp7",
            "optic_aimpoint_t2",
            "optic_vortex_razor_6x",
            "optic_rmr_pistol",
            "grip_se5_express",
            "grip_b25u_canted",
            "muzzle_salvo12_supp",
            "muzzle_gk02_brake",
            "muzzle_762_pbs_supp",
            "muzzle_lmg_heavy_comp",
            "tac_x400_ultra",
            "tac_dbal_pl",
        ] {
            let raw = std::fs::read_to_string(
                root.join(format!("weapons/attachments/{att_id}/{att_id}.geo.json")),
            )
            .expect(att_id);
            let parsed = sector0_data::geo::parse_geo_json(&raw).expect(att_id);
            let baked = crate::geo_mesh::bake_geo_model(&parsed, 32.0);
            assert!(!baked.vertices.is_empty() && !baked.indices.is_empty(), "{att_id} empty");
            assert!(
                baked
                    .vertices
                    .iter()
                    .all(|v| v.pos.iter().all(|x| x.is_finite()) && v.uv.iter().all(|u| u.is_finite())),
                "{att_id} non-finite vertex"
            );
            let png = image::open(
                root.join(format!("weapons/attachments/{att_id}/{att_id}.png")),
            )
            .expect(att_id);
            assert!(png.width() >= 64 && png.height() >= 64, "{att_id} tiny texture");
        }
    }
}
