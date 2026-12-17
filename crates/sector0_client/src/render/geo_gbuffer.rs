mod avatar;
mod diagnostics;
pub use diagnostics::PoseProbe;
mod cab;
mod fx;
pub(super) mod glazing;
pub(crate) use fx::FxSockets;
mod fall;
pub(crate) use fall::Bodies as PlayerBodies;
pub(crate) use fall::DroppedWeapons;
pub(crate) use fall::npc::Actors as NpcActors;
pub(crate) use fall::VehicleBloodSoakQueue;
pub(super) mod local;
mod medicine;
mod movement;
mod peer;
pub(crate) use peer::Rig as PeerRig;
mod peer_draw;
mod pose;
#[cfg(test)]
mod carry_preview;
pub(crate) mod swallow;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::{ViewDepthStencilTexture, ViewTarget};
use bevy::render::{ExtractSchedule, MainWorld, Render, RenderApp, RenderSystems};
use bytemuck::{Pod, Zeroable};
use glam::{EulerRot, Mat4, Quat, Vec3};
use mcrs_minecraft_client_entity::NetworkEntities;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_entity_visual::Motion as EntityMotion;
use mcrs_minecraft_render::sky::ExtractedSky;
use mcrs_minecraft_render::{DEPTH_COMPARE, DeferredFrame, FrameView, GBUFFER_FORMATS, WorldPass};
use mcrs_minecraft_volume::LightVolume;
use mcrs_voxel::BlockPos;
use sector0_data::vehicle::VehicleSpec;
use sector0_protocol::messages::{
    FLAG_FIRE_ACTIVE, FLAG_KNOCKED_OUT, GEAR_FLAG_BACKPACK_OPEN, SHELL_STYLE_AUTOCANNON_BULLET,
    SHELL_STYLE_HE_BLAST, SHELL_STYLE_HEAT, SHELL_STYLE_KINETIC_AP, UAV_FLAG_FIBER_OPTIC,
    UAV_FLAG_PAYLOAD_ATTACHED, UavFlightPhase, UavLauncherStateMsg,
};

use crate::geo_mesh::{
    BakedGeoMesh, BakedTrackLinksMesh, GeoVertex, LauncherBonePose, MAX_VEHICLE_BONES,
    VehicleBoneRoles, apply_live_uav_bone_overrides, apply_mounted_uav_bone_animation,
    bake_rocket_tubes_mesh, bake_track_links_mesh, bake_vehicle_geo_model, evaluate_bone_matrices,
    evaluate_detached_turret_matrices, evaluate_launcher_bone_matrices,
    evaluate_steered_bone_matrices_into, resolve_vehicle_bone_roles, steering_wheel_deg,
    transform_geo_bone_local_to_world, vehicle_hull_matrix, write_rocket_tube_matrices,
    write_track_link_matrices,
};
use crate::protocol_bridge::{
    ClientProjectileRecord, ClientVehicleHitDecal, ClientVehicleRecord, DetachedTurretRecord,
    SampledVehiclePose, Sector0ClientWorldState, shortest_angle_diff,
};
use crate::render::config::Sector0RenderConfig;
use crate::render::decal_pass::{DecalEntry, DecalKind, Sector0DecalStore};
use crate::render::depth_copy::Sector0DepthCopy;
use crate::tactical::physics::{CasingKind, SecondaryPhysicsState};
use crate::tactical::uav::UavControlState;
use crate::vehicle::catalog::VehicleSpecCatalog;
use crate::vehicle::control::VehicleControlState;

#[derive(Resource, Clone)]
pub struct Sector0AssetsRoot(pub PathBuf);

const INITIAL_INSTANCE_CAP: usize = 128;
const INITIAL_BONE_CAP: usize = 128 * MAX_VEHICLE_BONES;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct GeoFrameUniforms {
    pub clip_from_relative: [[f32; 4]; 4],
    pub prev_clip_from_relative: [[f32; 4]; 4],
    pub sun_dir: [f32; 4],
    pub eye_day: [f32; 4],
    pub cab: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct GeoInstanceGpu {
    pub hull_from_model: [[f32; 4]; 4],
    pub prev_hull_from_model: [[f32; 4]; 4],
    pub hull_normal_mat: [[f32; 4]; 4],
    /// x = bone_offset, y = deco_lo, z = deco_hi, w = caster_id
    pub meta: [u32; 4],
    /// x = block_light (0..240), y = sky_light (0..240), z = heat_scale, w = flags
    pub light_heat: [f32; 4],
}

/// Full-resolution `R8Unorm` thermal signature mask written by `.geo.json` models in
/// `WorldPass::Entities` (0.0 = cold/unwritten terrain, 0.5..1.0 = warm armor / hot engine & barrel).
#[derive(Resource)]
pub struct EntityHeatTarget {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub size: UVec2,
}

impl EntityHeatTarget {
    pub fn create(device: &wgpu::Device, size: UVec2) -> Self {
        let size = size.max(UVec2::ONE);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sector0_entity_heat"),
            size: wgpu::Extent3d {
                width: size.x,
                height: size.y,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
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

pub struct GpuTrackLinks {
    pub vertex_buffer: wgpu::Buffer,
    pub index_buffer: wgpu::Buffer,
    pub index_count: u32,
    pub baked: BakedTrackLinksMesh,
}

#[derive(Clone, Debug)]
pub struct RocketTubesMeta {
    pub asset_key: String,
    pub parent_bone_idx: usize,
    pub tube_count: usize,
    pub slide_dist_m: f32,
}

pub struct GpuGeoAsset {
    clips: crate::infantry::anim::WeaponAnimSet,
    span: f32,
    rear: f32,
    pub bounding_radius_m: f32,
    pub vertex_buffer: wgpu::Buffer,
    pub index_buffer: wgpu::Buffer,
    pub index_count: u32,
    pub opaque_count: u32,
    pub texture_bind_group: wgpu::BindGroup,
    pub baked: BakedGeoMesh,
    pub roles: VehicleBoneRoles,
    pub track_links: Option<GpuTrackLinks>,
    pub rocket_tubes: Option<RocketTubesMeta>,
    pub pending_tubes_mesh: Option<BakedGeoMesh>,
    pub detached_turret_bones: Option<Vec<[[f32; 4]; 4]>>,
    pub range10: Option<std::sync::Arc<crate::infantry::range_asset::RangeMotionSet>>,
}

pub struct GeoDrawBatch {
    pub spec_id: String,
    pub instance_index: u32,
    pub caster_id: u32,
    pub is_track_links: bool,
    /// Section-relative bounding sphere `[cx, cy, cz, radius_m]` for frustum culling (`radius <= 0` disables culling).
    pub cull_sphere: [f32; 4],
}

/// Conservative frustum-vs-sphere test working identically for forward-Z `[0, 1]`, reverse-Z `[1, 0]`,
/// and infinite reverse-Z projections. `check_near_z = false` skips the near depth plane (for shadow tiles).
#[inline]
#[must_use]
pub(crate) fn sphere_in_frustum(vp: &Mat4, sphere: [f32; 4], check_near_z: bool) -> bool {
    let r = sphere[3];
    if !r.is_finite() || r <= 0.0 {
        return true;
    }
    let c = Vec3::new(sphere[0], sphere[1], sphere[2]);
    if !c.is_finite() {
        return true;
    }
    let r0 = vp.row(0);
    let r1 = vp.row(1);
    let r2 = vp.row(2);
    let r3 = vp.row(3);
    let planes = [
        r3 + r0, // left
        r3 - r0, // right
        r3 + r1, // bottom
        r3 - r1, // top
        r3 - r2, // far (standard) / near (reverse-Z)
        r2,      // near (standard) / far (reverse-Z)
    ];
    let count = if check_near_z { 6 } else { 5 };
    for p in planes.iter().take(count) {
        let len = p.truncate().length();
        if len > 1e-6 && (p.x * c.x + p.y * c.y + p.z * c.z + p.w) < -r * len {
            return false;
        }
    }
    true
}

/// Shared GPU `.geo.json` registry + bone/instance storage buffers reused by BOTH `geo_gbuffer`
/// and `shadow_pass` (zero duplicate GPU uploads or CPU triangle collection).
#[derive(Resource)]
pub struct GpuGeoRegistry {
    pub assets: HashMap<String, Option<GpuGeoAsset>>,
    pub texture_layout: wgpu::BindGroupLayout,
    pub sampler: wgpu::Sampler,
    pub frame_buffer: wgpu::Buffer,
    pub instances_buffer: wgpu::Buffer,
    pub bones_buffer: wgpu::Buffer,
    pub buffer_generation: u64,
    pub frame_bg: Option<(u64, wgpu::BindGroup)>,
    pub instance_cap: usize,
    pub bone_cap: usize,
    pub batches: Vec<GeoDrawBatch>,
    pub prev_hulls: HashMap<u32, Mat4>,
    pub prev_camera_section: Option<[i32; 3]>,
    pub clip_from_rel: Mat4,
    pub prev_clip_from_rel: Option<Mat4>,
}

#[derive(Clone, Debug)]
struct ExtractedVehicleEntry {
    record: ClientVehicleRecord,
    block_light_240: f32,
    sky_light_240: f32,
}

#[derive(Clone, Debug)]
struct ExtractedDetachedTurretEntry {
    record: DetachedTurretRecord,
    block_light_240: f32,
    sky_light_240: f32,
}

#[derive(Clone, Copy, Debug)]
struct SwallowToyDraw {
    scene_origin: glam::DVec3,
    scene_yaw: f32,
    toy_local: Mat4,
    light: [f32; 2],
}

/// Per-launcher client animation state driving Deploy (`0°->18°/22°`), Idle BIT, Launch slide/recoil,
/// and Reload choreography across frames inside `ExtractedGeoFrame`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ClientLauncherAnim {
    pub prev_state: u8,
    pub smooth_yaw_rad: f32,
    pub smooth_reload_p: f32,
    pub idle_t: f32,
    pub firing_t: f32,
    pub just_armed_t: f32,
    pub has_ever_been_empty: bool,
    pub deploy_t: f32,
}

impl ClientLauncherAnim {
    pub(crate) fn new(l: &UavLauncherStateMsg) -> Self {
        let yaw = if l.yaw_rad.is_finite() { l.yaw_rad } else { 0.0 };
        let rp = if l.reload_progress.is_finite() {
            l.reload_progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let is_deploying = l.state == 2 && rp < 0.99;
        Self {
            prev_state: l.state,
            smooth_yaw_rad: yaw,
            smooth_reload_p: rp,
            idle_t: 0.0,
            firing_t: if l.state == 1 { 0.0 } else { 10.0 },
            just_armed_t: 10.0,
            has_ever_been_empty: l.state == 1 || l.state == 3,
            deploy_t: if is_deploying { rp } else { 0.0 },
        }
    }

    pub(crate) fn advance(&mut self, l: &UavLauncherStateMsg, dt: f32) {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.1)
        } else {
            0.0
        };
        let target_yaw = if l.yaw_rad.is_finite() {
            l.yaw_rad
        } else {
            self.smooth_yaw_rad
        };
        let dyaw = shortest_angle_diff(self.smooth_yaw_rad, target_yaw);
        self.smooth_yaw_rad += dyaw * (1.0 - (-12.0 * dt).exp());

        let target_rp = if l.reload_progress.is_finite() {
            l.reload_progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if self.prev_state != l.state && l.state == 2 {
            self.smooth_reload_p = target_rp;
        } else {
            self.smooth_reload_p += (target_rp - self.smooth_reload_p) * (1.0 - (-14.0 * dt).exp());
        }

        if l.state == 1 || l.state == 3 {
            self.has_ever_been_empty = true;
        }
        if l.state == 1 && self.prev_state != 1 {
            self.firing_t = 0.0;
        }
        if l.state == 0 && self.prev_state == 2 {
            self.just_armed_t = 0.0;
        }

        self.idle_t = (self.idle_t + dt) % 1000.0;
        self.firing_t = (self.firing_t + dt).min(10.0);
        self.just_armed_t = (self.just_armed_t + dt).min(10.0);
        if l.state == 2 && !self.has_ever_been_empty {
            self.deploy_t = self.smooth_reload_p.clamp(0.0, 1.0);
        } else {
            self.deploy_t = (self.deploy_t + dt / 0.75).clamp(0.0, 1.0);
        }
        self.prev_state = l.state;
    }

    pub(crate) fn to_bone_pose(self, is_lancet: bool, state: u8) -> LauncherBonePose {
        LauncherBonePose {
            is_lancet,
            state,
            smooth_reload_p: self.smooth_reload_p,
            idle_t: self.idle_t,
            firing_t: self.firing_t,
            just_armed_t: self.just_armed_t,
            has_ever_been_empty: self.has_ever_been_empty,
            deploy_t: self.deploy_t,
        }
    }
}

#[inline]
pub(crate) fn launcher_child_uav_spec(launcher_spec_id: &str) -> Option<&'static str> {
    if launcher_spec_id.contains("lancet") {
        Some("uav:lancet_3")
    } else if launcher_spec_id.contains("shahed") {
        Some("uav:shahed_136")
    } else {
        None
    }
}

#[inline]
pub(crate) fn should_emit_launcher_child(
    state: u8,
    anim: &ClientLauncherAnim,
    has_live_uav_from_launcher: bool,
) -> bool {
    match state {
        0 => true,
        1 => !has_live_uav_from_launcher,
        2 => anim.has_ever_been_empty && anim.smooth_reload_p >= 0.20,
        _ => false,
    }
}

#[derive(Clone, Copy, Debug)]
struct ClientUavVisualState {
    age_s: f32,
    flags: u16,
}

#[derive(Clone, Debug)]
struct ExtractedProjectileEntry {
    projectile_id: u32,
    spec_id: &'static str,
    pos: [f64; 3],
    prev_pos: [f64; 3],
    vel: [f32; 3],
    age_s: f32,
    motor_burn_s: f32,
    render_scale: f32,
    spin_rad_s: f32,
    block_light_240: f32,
    sky_light_240: f32,
}

/// Matches workbench (`tray.rs`) `0.38x` scale for Mavic drop munitions (`16.0 / 0.38 ≈ 42.105` upm).
pub(crate) const UAV_DROP_MUNITION_UPM: f32 = 16.0 / 0.38;

/// Server grounded-quad rest height above surface (`uav_plugin.rs`: `ground_y + 0.08 m`).
const UAV_GROUNDED_BASE_OFFSET_M: f32 = 0.08;
/// Small positive pad so grounded under-belly ordnance rests on top of asphalt without z-fighting.
const UAV_GROUNDED_CLEARANCE_M: f32 = 0.002;
/// `fiber_spool_module` lowest vertex at `spool_mount` (`(-0.45 - 1.27) / 16 = -0.1075 m`).
const FPV_FIBER_SPOOL_LOCAL_MIN_Y_M: f32 = -0.1075;

/// Local attachment pose (drone-local meters) and grounded render lift for a carried UAV payload.
#[derive(Clone, Copy, Debug)]
pub(crate) struct UavPayloadMount {
    pub local_offset: Vec3,
    pub local_rot: Quat,
    pub grounded_lift_m: f32,
}

#[inline]
#[must_use]
pub(crate) fn projectile_upm_for_spec(spec_id: &str) -> Option<f32> {
    match spec_id {
        "ordnance:rocket_122_grad" => Some(16.0),
        "ordnance:rocket_227_gmlrs" => Some(16.05),
        "ordnance:artillery_155_he" => Some(29.0),
        "ordnance:apfsds_120_125" => Some(28.2),
        "ordnance:heat_he_120_125" => Some(30.1),
        "ordnance:casing_152_brass" => Some(35.6),
        "ordnance:casing_120_stub" => Some(58.2),
        "ordnance:casing_127_brass" => Some(100.0),
        "ordnance:vog_17_drop" | "ordnance:hedp_drop_mun" => Some(UAV_DROP_MUNITION_UPM),
        "ordnance:pg7vl_warhead" | "ordnance:og7v_warhead" => Some(16.0),
        _ => None,
    }
}

/// Maps a UAV drop or attached belly payload ID to its 3D `.geo.json` ordnance spec key.
#[must_use]
pub(crate) fn resolve_uav_drop_spec_id(ordnance_id: &str) -> &'static str {
    let lower = ordnance_id.to_ascii_lowercase();
    if lower.contains("pg7") {
        "ordnance:pg7vl_warhead"
    } else if lower.contains("og7") {
        "ordnance:og7v_warhead"
    } else if lower.contains("vog") {
        "ordnance:vog_17_drop"
    } else {
        "ordnance:hedp_drop_mun"
    }
}

/// Returns true only while a belly payload is still physically attached to a Mavic/FPV UAV.
#[must_use]
pub(crate) fn should_render_uav_payload(spec_id: &str, payload_id: &str, flags: u16) -> bool {
    !payload_id.is_empty()
        && (flags & UAV_FLAG_PAYLOAD_ATTACHED) != 0
        && (spec_id == "mavic_3t" || spec_id.starts_with("fpv_quad"))
}

/// Computes exact under-belly offset, orientation, and grounded lift for a carried UAV payload
/// from `.geo.json` anchor pivots (`drop_mount` / `payload_mount`) and baked ordnance bounds.
#[must_use]
pub(crate) fn uav_payload_mount(uav_spec_id: &str, payload_spec_id: &str) -> UavPayloadMount {
    if uav_spec_id.starts_with("fpv_quad") {
        // Seat warhead mounting plate flush below `fpv_quad_10` belly straps (`+0.58 u = +0.03625 m`)
        // at `payload_mount.z = -1.2 u = -0.075 m`; clears frame, arms, rotors, and corner feet.
        const FPV_BELLY_CEILING_M: f32 = 0.035;
        let (min_y_u, max_y_u) = match payload_spec_id {
            "ordnance:og7v_warhead" => (-0.92_f32, 1.38_f32),
            _ => (-1.32_f32, 1.42_f32),
        };
        let local_y = FPV_BELLY_CEILING_M - max_y_u / 16.0;
        let local_min_y = local_y + min_y_u / 16.0;
        let grounded_lift_m =
            (UAV_GROUNDED_CLEARANCE_M - (UAV_GROUNDED_BASE_OFFSET_M + local_min_y)).max(0.0);
        UavPayloadMount {
            local_offset: Vec3::new(0.0, local_y, -1.2 / 16.0),
            local_rot: Quat::IDENTITY,
            grounded_lift_m,
        }
    } else {
        // Cradle Mavic drop munitions horizontally fore-aft under `drop_mount` (`z = +0.2 u`,
        // jaw bottom `-0.14 u = -0.00875 m`), rolled 45 deg into X-fins so fins clear the belly,
        // drop jaws, camera gimbal, and rear landing nubs while keeping minimal grounded lift.
        const MAVIC_MOUNT_CEILING_M: f32 = -0.010;
        let (length_u, fin_diag_u) = match payload_spec_id {
            "ordnance:vog_17_drop" => (
                8.78_f32,
                (2.25_f32 + 0.15_f32) * std::f32::consts::FRAC_1_SQRT_2,
            ),
            _ => (
                9.625_f32,
                (2.55_f32 + 0.16_f32) * std::f32::consts::FRAC_1_SQRT_2,
            ),
        };
        let length_m = length_u / UAV_DROP_MUNITION_UPM;
        let half_y_m = fin_diag_u / UAV_DROP_MUNITION_UPM;
        let local_y = MAVIC_MOUNT_CEILING_M - half_y_m;
        let local_z = 0.2 / 16.0 - length_m * 0.5;
        let local_min_y = local_y - half_y_m;
        let grounded_lift_m =
            (UAV_GROUNDED_CLEARANCE_M - (UAV_GROUNDED_BASE_OFFSET_M + local_min_y)).max(0.0);
        let local_rot = (Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)
            * Quat::from_rotation_y(std::f32::consts::FRAC_PI_4))
        .normalize();
        UavPayloadMount {
            local_offset: Vec3::new(0.0, local_y, local_z),
            local_rot,
            grounded_lift_m,
        }
    }
}

/// Vertical render lift for a grounded quad + under-belly attachments so no munition or fiber
/// spool clips into asphalt when parked at the server's `ground_y + 0.08 m` rest height.
#[inline]
#[must_use]
pub(crate) fn uav_grounded_lift_m(
    uav_spec_id: &str,
    payload_spec_id: Option<&str>,
    has_fiber_spool: bool,
    flight_phase: UavFlightPhase,
) -> f32 {
    if flight_phase != UavFlightPhase::GroundedIdle {
        return 0.0;
    }
    let pay_lift =
        payload_spec_id.map_or(0.0, |spec| uav_payload_mount(uav_spec_id, spec).grounded_lift_m);
    let spool_lift = if has_fiber_spool {
        (UAV_GROUNDED_CLEARANCE_M - (UAV_GROUNDED_BASE_OFFSET_M + FPV_FIBER_SPOOL_LOCAL_MIN_Y_M))
            .max(0.0)
    } else {
        0.0
    };
    pay_lift.max(spool_lift)
}

/// Returns true when an FPV drone carries the rear `fiber_spool_module` reel.
#[must_use]
pub(crate) fn should_render_uav_fiber_spool(spec_id: &str, flags: u16) -> bool {
    (flags & UAV_FLAG_FIBER_OPTIC) != 0 && spec_id == "fpv_quad_10"
}

/// Maps heavy ejected casings (`152 mm`, `120 mm` stub, `12.7 mm` HMG) to their 3D ordnance meshes.
#[must_use]
pub(crate) fn heavy_casing_spec(kind: CasingKind) -> Option<&'static str> {
    match kind {
        CasingKind::Artillery152 => Some("ordnance:casing_152_brass"),
        CasingKind::Tank120Stub => Some("ordnance:casing_120_stub"),
        CasingKind::Mg127Brass => Some("ordnance:casing_127_brass"),
        _ => None,
    }
}

/// Projects one bone-attached [`ClientVehicleHitDecal`] through the live vehicle bone world matrices
/// into a [`DecalEntry`] sized and styled by `shell_style`.
#[must_use]
pub(crate) fn project_vehicle_hit_decal_entry(
    mesh: &BakedGeoMesh,
    bone_mats: &[Mat4],
    hull_pos: glam::DVec3,
    hull_rot: Quat,
    vehicle_id: u32,
    decal_idx: usize,
    decal: &ClientVehicleHitDecal,
) -> Option<DecalEntry> {
    let (world_pos, world_normal, world_fwd) = transform_geo_bone_local_to_world(
        mesh,
        bone_mats,
        hull_pos,
        hull_rot,
        &decal.parent_bone,
        decal.local_pos,
        decal.local_normal,
    )?;
    let (kind, half_extents, color, alpha) = match decal.shell_style {
        SHELL_STYLE_KINETIC_AP => (
            DecalKind::ArmorHitDecal,
            [0.22, 0.22, 0.22],
            [0.12, 0.11, 0.10],
            0.92,
        ),
        SHELL_STYLE_HEAT => (
            DecalKind::ArmorHitDecal,
            [0.38, 0.38, 0.26],
            [0.16, 0.13, 0.11],
            0.95,
        ),
        SHELL_STYLE_HE_BLAST => (
            DecalKind::ScorchCrater,
            [0.65, 0.65, 0.32],
            [0.08, 0.08, 0.08],
            0.90,
        ),
        SHELL_STYLE_AUTOCANNON_BULLET => (
            DecalKind::BulletHole,
            [0.12, 0.12, 0.16],
            [0.15, 0.14, 0.13],
            0.85,
        ),
        _ => (
            DecalKind::ArmorHitDecal,
            [0.24, 0.24, 0.22],
            [0.13, 0.12, 0.11],
            0.88,
        ),
    };
    let yaw_rad =
        if (world_fwd.x * world_fwd.x + world_fwd.z * world_fwd.z) > 1e-6 {
            (-world_fwd.x).atan2(-world_fwd.z)
        } else {
            0.0
        };
    let seed = ((vehicle_id.wrapping_mul(31).wrapping_add(decal_idx as u32)) % 1024) as f32 * 0.37;
    Some(DecalEntry {
        pos_world: world_pos.to_array(),
        yaw_rad,
        normal: world_normal.to_array(),
        half_extents,
        kind,
        color,
        alpha,
        seed,
        support_block: None,
        support_state: None,
    })
}

#[derive(Clone, Debug)]
struct EwJammerMount {
    vehicle_id: u32,
    attach_bone: String,
    local_pos: [f32; 3],
    local_normal: [f32; 3],
    fallback_yaw_rad: f32,
}

fn compute_ew_mount_transform(
    parent_mesh: &BakedGeoMesh,
    parent_bones: &[Mat4],
    parent_pos: glam::DVec3,
    parent_rot: Quat,
    mount: &EwJammerMount,
    camera_section: [i32; 3],
) -> Option<(Mat4, Quat)> {
    let (world_pos, world_normal, world_fwd) = transform_geo_bone_local_to_world(
        parent_mesh,
        parent_bones,
        parent_pos,
        parent_rot,
        &mount.attach_bone,
        mount.local_pos,
        mount.local_normal,
    )?;
    let up = world_normal.normalize_or(Vec3::Y);
    let fallback_fwd = Quat::from_rotation_y(mount.fallback_yaw_rad) * Vec3::NEG_Z;
    let raw_fwd = if world_fwd.length_squared() > 0.25 {
        world_fwd
    } else {
        fallback_fwd
    };
    let proj_fwd = raw_fwd - up * raw_fwd.dot(up);
    let fwd = if proj_fwd.length_squared() > 1e-5 {
        proj_fwd.normalize()
    } else {
        let ref_axis = if up.y.abs() < 0.95 { Vec3::Y } else { Vec3::NEG_Z };
        up.cross(ref_axis).normalize_or(Vec3::NEG_Z)
    };
    let right = fwd.cross(up).normalize_or(Vec3::X);
    let ortho_fwd = up.cross(right).normalize_or(Vec3::NEG_Z);
    let rot = Quat::from_mat3(&glam::Mat3::from_cols(right, up, -ortho_fwd)).normalize();
    let rel_pos = Vec3::new(
        (world_pos.x - f64::from(camera_section[0]) * 16.0) as f32,
        (world_pos.y - f64::from(camera_section[1]) * 16.0) as f32,
        (world_pos.z - f64::from(camera_section[2]) * 16.0) as f32,
    );
    if !rel_pos.is_finite() || !rot.is_finite() {
        return None;
    }
    Some((Mat4::from_rotation_translation(rot, rel_pos), rot))
}

fn sync_vehicle_hit_decals(
    world: Option<Res<Sector0ClientWorldState>>,
    catalog: Option<Res<VehicleSpecCatalog>>,
    decal_store: Option<ResMut<Sector0DecalStore>>,
    mut mesh_cache: Local<HashMap<String, Option<(BakedGeoMesh, VehicleBoneRoles)>>>,
) {
    let (Some(world), Some(catalog), Some(mut decal_store)) = (world, catalog, decal_store) else {
        return;
    };
    let any_decals = world.vehicles.values().any(|v| !v.hit_decals.is_empty());
    if !any_decals {
        decal_store.replace_vehicle_hit_decals(Vec::new());
        return;
    }
    let mut entries = Vec::new();
    let mut vehicles: Vec<&ClientVehicleRecord> = world
        .vehicles
        .values()
        .filter(|v| !v.hit_decals.is_empty())
        .collect();
    vehicles.sort_by_key(|v| v.vehicle_id);
    for v in vehicles {
        let cached = mesh_cache
            .entry(v.spec_id.clone())
            .or_insert_with(|| {
                let spec = catalog.get(&v.spec_id);
                let geo = catalog.geo(&v.spec_id)?;
                let upm = spec.map_or(16.0, |s| s.units_per_meter);
                let baked = bake_vehicle_geo_model(geo, spec, upm);
                let roles = resolve_vehicle_bone_roles(&baked, spec);
                Some((baked, roles))
            });
        let Some((baked, roles)) = cached.as_ref() else {
            continue;
        };
        let bone_mats = evaluate_bone_matrices(baked, roles, v);
        let hull_pos = glam::DVec3::from_array(v.smooth_pos());
        let hull_rot = v.smooth_hull_quat();
        for (idx, decal) in v.hit_decals.iter().enumerate() {
            if let Some(entry) = project_vehicle_hit_decal_entry(
                baked,
                &bone_mats,
                hull_pos,
                hull_rot,
                v.vehicle_id,
                idx,
                decal,
            ) {
                entries.push(entry);
            }
        }
    }
    decal_store.replace_vehicle_hit_decals(entries);
}

#[must_use]
pub(crate) fn resolve_projectile_model(
    model_id: Option<&str>,
    shell_id: &str,
    caliber_mm: f32,
    motor_burn_s: f32,
) -> Option<(&'static str, f32)> {
    if let Some(raw) = model_id.map(str::trim).filter(|s| !s.is_empty()) {
        let key = raw.strip_prefix("ordnance:").unwrap_or(raw);
        match key {
            "rocket_122_grad" => return Some(("ordnance:rocket_122_grad", 12.0)),
            "rocket_227_gmlrs" => return Some(("ordnance:rocket_227_gmlrs", 8.0)),
            "artillery_155_he" => return Some(("ordnance:artillery_155_he", 18.0)),
            "apfsds" | "apfsds_120_125" => return Some(("ordnance:apfsds_120_125", 0.0)),
            "heat_he" | "heat_he_120_125" => return Some(("ordnance:heat_he_120_125", 0.0)),
            _ => {}
        }
    }
    let cal = if caliber_mm.is_finite() { caliber_mm } else { 0.0 };
    let burn = if motor_burn_s.is_finite() { motor_burn_s } else { 0.0 };
    if burn > 0.0 {
        let lower = shell_id.to_ascii_lowercase();
        if cal >= 180.0 || lower.contains("gmlrs") || lower.contains("227") {
            return Some(("ordnance:rocket_227_gmlrs", 8.0));
        }
        return Some(("ordnance:rocket_122_grad", 12.0));
    }
    if cal < 40.0 {
        return None;
    }
    let lower = shell_id.to_ascii_lowercase();
    if lower.contains("gmlrs") || lower.contains("227") {
        Some(("ordnance:rocket_227_gmlrs", 8.0))
    } else if lower.contains("rocket") || lower.contains("grad") || lower.contains("9m22") {
        Some(("ordnance:rocket_122_grad", 12.0))
    } else if cal >= 145.0
        || lower.contains("152")
        || lower.contains("155")
        || lower.contains("krasnopol")
        || lower.contains("excalibur")
    {
        Some(("ordnance:artillery_155_he", 18.0))
    } else if lower.contains("apfsds")
        || lower.contains("m829")
        || lower.contains("dm63")
        || lower.contains("3bm")
    {
        Some(("ordnance:apfsds_120_125", 0.0))
    } else {
        Some(("ordnance:heat_he_120_125", 0.0))
    }
}

fn resolve_projectile_model_spec(proj: &ClientProjectileRecord) -> Option<(&'static str, f32)> {
    resolve_projectile_model(
        proj.projectile_model_id.as_deref(),
        &proj.shell_id,
        proj.caliber_mm,
        proj.motor_burn_s,
    )
}

/// Aligns a `-Z`-forward projectile mesh along live velocity `vel` and spins around its forward axis.
#[must_use]
pub(crate) fn projectile_orientation(vel: Vec3, spin_angle_rad: f32) -> Quat {
    let Some(fwd) = vel.try_normalize() else {
        return Quat::IDENTITY;
    };
    let horiz = fwd.x.hypot(fwd.z);
    let yaw = if horiz > 1e-5 {
        (-fwd.x).atan2(-fwd.z)
    } else {
        0.0
    };
    let pitch = fwd.y.clamp(-1.0, 1.0).asin();
    let spin = if spin_angle_rad.is_finite() {
        spin_angle_rad
    } else {
        0.0
    };
    (Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0) * Quat::from_rotation_z(spin)).normalize()
}

#[inline]
#[must_use]
pub(crate) fn projectile_flir_heat_scale(motor_burn_s: f32, age_s: f32) -> f32 {
    if motor_burn_s.is_finite() && age_s.is_finite() && motor_burn_s > 0.0 && age_s < motor_burn_s {
        // Active rocket motor burn glows blazing white-hot in FLIR.
        2.2
    } else if motor_burn_s.is_finite() && motor_burn_s > 0.0 {
        // Residual hot rocket casing after motor burnout.
        1.55
    } else {
        // Hot cannon/artillery projectile in flight.
        1.35
    }
}

fn rocket_tubes_palette_rgba() -> image::RgbaImage {
    let mut img = image::RgbaImage::new(16, 4);
    let swatches = [
        image::Rgba([74, 88, 60, 255]),    // olive-drab warhead body
        image::Rgba([184, 158, 94, 255]),  // brass/steel nose fuze tip
        image::Rgba([118, 124, 130, 255]), // machined gunmetal rear nozzle
        image::Rgba([10, 11, 13, 255]),    // near-black hollow empty bore
    ];
    for (idx, col) in swatches.into_iter().enumerate() {
        let x0 = (idx as u32) * 4;
        for y in 0..4 {
            for x in x0..(x0 + 4) {
                img.put_pixel(x, y, col);
            }
        }
    }
    img
}

#[derive(Resource, Default)]
pub(crate) struct ExtractedGeoFrame {
    pub(crate) probe: Option<PoseProbe>,
    probe_info: HashMap<u32, diagnostics::ProbeInfo>,
    wheels: HashMap<u32, f32>,
    aircraft: HashMap<u32, crate::tactical::presentation::Motion>,
    launcher_anims: HashMap<u32, ClientLauncherAnim>,
    launcher_poses: HashMap<u32, LauncherBonePose>,
    uav_visuals: HashMap<u32, ClientUavVisualState>,
    ew_mounts: HashMap<u32, EwJammerMount>,
    peer_gear_flags: HashMap<u32, u8>,
    sockets: FxSockets,
    local_fx: Option<(u32, fx::Origins)>,
    peers: Vec<peer_draw::PeerDraw>,
    swallow_toy: Option<SwallowToyDraw>,
    vehicles: Vec<ExtractedVehicleEntry>,
    detached_turrets: Vec<ExtractedDetachedTurretEntry>,
    projectiles: Vec<ExtractedProjectileEntry>,
    assets_root: PathBuf,
    config: Sector0RenderConfig,
    /// Local vehicle hidden in 1P optics camera draws (still casts shadows in `shadow_pass`).
    hidden_1p_vehicle_id: Option<u32>,
    /// Ensure X-Ray hitcam target `.geo.json` stays loaded even if target is outside view.
    xray_target_spec_id: Option<String>,
}

#[derive(Resource)]
pub(crate) struct GeoGBufferPipelines {
    gbuffer_pipeline: wgpu::RenderPipeline,
    glass_pipeline: wgpu::RenderPipeline,
    forward_pipeline: Option<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    frame_bgl: wgpu::BindGroupLayout,
    shader: wgpu::ShaderModule,
}

#[must_use]
pub fn geo_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<GeoVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 12,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 24,
                shader_location: 2,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint32,
                offset: 32,
                shader_location: 3,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Sint32,
                offset: 36,
                shader_location: 4,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32,
                offset: 40,
                shader_location: 5,
            },
        ],
    }
}

/// CPU mirror of `mcrs_minecraft_render::GBUFFER_ENCODE_WGSL` octahedral encoding for tests.
#[must_use]
pub fn octahedral_encode_cpu(n: Vec3) -> [f32; 2] {
    let nn = n.normalize_or_zero();
    let denom = (nn.x.abs() + nn.y.abs() + nn.z.abs()).max(1e-6);
    let px = nn.x / denom;
    let py = nn.y / denom;
    if nn.z < 0.0 {
        let sx = if px >= 0.0 { 1.0 } else { -1.0 };
        let sy = if py >= 0.0 { 1.0 } else { -1.0 };
        [(1.0 - py.abs()) * sx, (1.0 - px.abs()) * sy]
    } else {
        [px, py]
    }
}

#[must_use]
pub fn octahedral_decode_cpu(e: [f32; 2]) -> Vec3 {
    let z = 1.0 - e[0].abs() - e[1].abs();
    let (x, y) = if z < 0.0 {
        let sx = if e[0] >= 0.0 { 1.0 } else { -1.0 };
        let sy = if e[1] >= 0.0 { 1.0 } else { -1.0 };
        ((1.0 - e[1].abs()) * sx, (1.0 - e[0].abs()) * sy)
    } else {
        (e[0], e[1])
    };
    Vec3::new(x, y, z).normalize_or_zero()
}

/// Pure bone palette packer for multiple vehicles; returns packed instances & concatenated bone matrices.
#[must_use]
pub fn pack_vehicle_instances(
    vehicles: &[(ClientVehicleRecord, f32, f32)],
    meshes: &HashMap<String, (&BakedGeoMesh, &VehicleBoneRoles)>,
    prev_hulls: &HashMap<u32, Mat4>,
    camera_section: [i32; 3],
) -> (Vec<GeoInstanceGpu>, Vec<[[f32; 4]; 4]>, Vec<GeoDrawBatch>) {
    pack_animated(
        vehicles,
        meshes,
        prev_hulls,
        camera_section,
        &HashMap::new(),
        &HashMap::new(),
    )
}

fn pack_animated(
    vehicles: &[(ClientVehicleRecord, f32, f32)],
    meshes: &HashMap<String, (&BakedGeoMesh, &VehicleBoneRoles)>,
    prev_hulls: &HashMap<u32, Mat4>,
    camera_section: [i32; 3],
    aircraft: &HashMap<u32, crate::tactical::presentation::Motion>,
    wheels: &HashMap<u32, f32>,
) -> (Vec<GeoInstanceGpu>, Vec<[[f32; 4]; 4]>, Vec<GeoDrawBatch>) {
    let entries: Vec<ExtractedVehicleEntry> = vehicles
        .iter()
        .map(|(record, block_light_240, sky_light_240)| ExtractedVehicleEntry {
            record: record.clone(),
            block_light_240: *block_light_240,
            sky_light_240: *sky_light_240,
        })
        .collect();
    pack_animated_with_lookup(
        &entries,
        |spec_id| meshes.get(spec_id).map(|&(b, r)| (b, r, None, None, 7.5)),
        prev_hulls,
        camera_section,
        aircraft,
        wheels,
        &HashMap::new(),
        &HashMap::new(),
        &HashMap::new(),
    )
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn pack_animated_with_lookup<'a, F>(
    vehicles: &[ExtractedVehicleEntry],
    lookup: F,
    prev_hulls: &HashMap<u32, Mat4>,
    camera_section: [i32; 3],
    aircraft: &HashMap<u32, crate::tactical::presentation::Motion>,
    wheels: &HashMap<u32, f32>,
    launcher_poses: &HashMap<u32, LauncherBonePose>,
    uav_visuals: &HashMap<u32, ClientUavVisualState>,
    ew_mounts: &HashMap<u32, EwJammerMount>,
) -> (Vec<GeoInstanceGpu>, Vec<[[f32; 4]; 4]>, Vec<GeoDrawBatch>)
where
    F: Fn(
        &str,
    ) -> Option<(
        &'a BakedGeoMesh,
        &'a VehicleBoneRoles,
        Option<&'a BakedTrackLinksMesh>,
        Option<&'a RocketTubesMeta>,
        f32,
    )>,
{
    let mut instances = Vec::with_capacity(vehicles.len() * 2);
    let mut bones_flat: Vec<[[f32; 4]; 4]> = Vec::new();
    let mut batches = Vec::with_capacity(vehicles.len() * 2);
    let mut bone_mats: Vec<Mat4> = Vec::with_capacity(MAX_VEHICLE_BONES);
    let mut computed: Vec<bool> = Vec::with_capacity(MAX_VEHICLE_BONES);
    let mut track_pose_buf = Vec::with_capacity(128);
    let mut launcher_mount_mats: HashMap<u32, (Mat4, Quat)> = HashMap::new();
    let ew_target_vehicles: HashSet<u32> = ew_mounts.values().map(|m| m.vehicle_id).collect();
    let mut ew_vehicle_poses: HashMap<u32, (glam::DVec3, Quat, &'a BakedGeoMesh, Vec<Mat4>)> =
        HashMap::new();

    for entry in vehicles {
        let record = &entry.record;
        let block_l = entry.block_light_240;
        let sky_l = entry.sky_light_240;
        let Some((baked, roles, track_links, rocket_tubes, bound_r)) = lookup(&record.spec_id)
        else {
            continue;
        };
        let bone_offset = bones_flat.len() as u32;
        let id_prefix = record.vehicle_id >> 24;
        let launcher_key = record.vehicle_id & 0x00FF_FFFF;
        let (hull_mat, hull_normal_mat) = if id_prefix == 0x50
            && let Some(pose) = launcher_poses.get(&launcher_key)
        {
            let child_local = evaluate_launcher_bone_matrices(baked, pose, &mut bone_mats);
            let hmat = vehicle_hull_matrix(record, camera_section);
            if let Some(child_in_launcher) = child_local {
                let mount_world = hmat * child_in_launcher;
                let mount_rot = Quat::from_mat4(&mount_world).normalize();
                launcher_mount_mats.insert(launcher_key, (mount_world, mount_rot));
            }
            (hmat, Mat4::from_quat(record.smooth_hull_quat()))
        } else if id_prefix == 0x58 {
            evaluate_steered_bone_matrices_into(
                baked,
                roles,
                record,
                0.0,
                false,
                &mut bone_mats,
                &mut computed,
            );
            if let Some(pose) = launcher_poses.get(&launcher_key) {
                apply_mounted_uav_bone_animation(baked, pose, &mut bone_mats);
            }
            if let Some(&(mount_world, mount_rot)) = launcher_mount_mats.get(&launcher_key) {
                (mount_world, Mat4::from_quat(mount_rot))
            } else {
                (
                    vehicle_hull_matrix(record, camera_section),
                    Mat4::from_quat(record.smooth_hull_quat()),
                )
            }
        } else {
            let spin = wheels.get(&record.vehicle_id).copied().unwrap_or_else(|| {
                steering_wheel_deg(record.smooth_steer_angle_rad(), roles.max_steer_rad)
            });
            let hide_static_belts = track_links.is_some();
            evaluate_steered_bone_matrices_into(
                baked,
                roles,
                record,
                spin,
                hide_static_belts,
                &mut bone_mats,
                &mut computed,
            );
            if let Some(animation) = aircraft.get(&record.vehicle_id) {
                animation.apply(baked, &mut bone_mats);
            }
            if id_prefix == 0x40
                && let Some(vis) = uav_visuals.get(&record.vehicle_id)
            {
                apply_live_uav_bone_overrides(
                    baked,
                    &record.spec_id,
                    vis.flags,
                    vis.age_s,
                    &mut bone_mats,
                );
            }
            // Live thrown world grenades (`0x7000_0000` ID space): hide pulled pin & safety spoon
            // and shift model to its physical centroid so spin tumbles cleanly around the body center.
            if (record.vehicle_id >> 28) == 0x7
                && record.spec_id.starts_with("ordnance:")
                && !bone_mats.is_empty()
            {
                let min_y = baked
                    .vertices
                    .iter()
                    .map(|v| v.pos[1])
                    .fold(f32::INFINITY, f32::min);
                let max_y = baked
                    .vertices
                    .iter()
                    .map(|v| v.pos[1])
                    .fold(f32::NEG_INFINITY, f32::max);
                let mid_y = if min_y.is_finite() && max_y.is_finite() {
                    (min_y + max_y) * 0.5
                } else {
                    0.0
                };
                let center_shift = Mat4::from_translation(Vec3::new(0.0, -mid_y, 0.0));
                for (idx, bone) in baked.bones.iter().enumerate() {
                    if let Some(m) = bone_mats.get_mut(idx) {
                        if matches!(bone.name.as_str(), "pin_ring" | "safety_spoon" | "spoon" | "pin")
                        {
                            *m = Mat4::ZERO;
                        } else {
                            *m = center_shift * *m;
                        }
                    }
                }
            }
            if ew_target_vehicles.contains(&record.vehicle_id) {
                ew_vehicle_poses.insert(
                    record.vehicle_id,
                    (
                        glam::DVec3::from_array(record.smooth_pos()),
                        record.smooth_hull_quat(),
                        baked,
                        bone_mats.clone(),
                    ),
                );
            }
            if id_prefix == 0x60
                && let Some(mount) = ew_mounts.get(&record.vehicle_id)
                && let Some((parent_pos, parent_rot, parent_mesh, parent_bones)) =
                    ew_vehicle_poses.get(&mount.vehicle_id)
            {
                let Some((mount_mat, mount_rot)) = compute_ew_mount_transform(
                    parent_mesh,
                    parent_bones,
                    *parent_pos,
                    *parent_rot,
                    mount,
                    camera_section,
                ) else {
                    continue;
                };
                (mount_mat, Mat4::from_quat(mount_rot))
            } else {
                (
                    vehicle_hull_matrix(record, camera_section),
                    Mat4::from_quat(record.smooth_hull_quat()),
                )
            }
        };
        for m in &bone_mats {
            bones_flat.push(m.to_cols_array_2d());
        }
        if bone_mats.is_empty() {
            bones_flat.push(Mat4::IDENTITY.to_cols_array_2d());
        }

        let prev_hull = prev_hulls
            .get(&record.vehicle_id)
            .copied()
            .unwrap_or(hull_mat);
        let rel_origin = hull_mat.w_axis.truncate();
        let cull_y_off = if id_prefix == 0x58 { 0.0 } else { 1.4 };
        let cull_sphere = [rel_origin.x, rel_origin.y + cull_y_off, rel_origin.z, bound_r];

        let heat_scale = if (record.flags & FLAG_FIRE_ACTIVE) != 0 {
            1.45
        } else if (record.flags & FLAG_KNOCKED_OUT) != 0 {
            0.18
        } else if record.spec_id.starts_with("weapon:") || record.spec_id.starts_with("gear:") {
            // Infantry gear/weapons stay warm body-adjacent contrast in FLIR without glowing like tank engines.
            0.65
        } else {
            // Modulate live FLIR thermal intensity from engine RPM and barrel heat (matches Java).
            let rpm_boost = (record.engine_rpm / 2200.0).clamp(0.0, 1.0) * 0.25;
            let barrel_boost = record
                .barrel_heat
                .iter()
                .copied()
                .fold(0.0_f32, f32::max)
                .clamp(0.0, 1.0)
                * 0.35;
            (0.72 + rpm_boost + barrel_boost).clamp(0.65, 1.35)
        };
        let charred = if (record.flags & FLAG_KNOCKED_OUT) != 0 {
            1.0
        } else if let Some(motion) = aircraft.get(&record.vehicle_id) {
            // Negative values encode the opacity of the two rotor blur samples.
            -motion.speed.clamp(0., 1.)
        } else {
            0.0
        };
        let hull_cols = hull_mat.to_cols_array_2d();
        let prev_cols = prev_hull.to_cols_array_2d();
        let norm_cols = hull_normal_mat.to_cols_array_2d();
        let light_heat = [
            block_l.clamp(0.0, 240.0),
            sky_l.clamp(0.0, 240.0),
            heat_scale,
            charred,
        ];
        let inst_idx = instances.len() as u32;
        instances.push(GeoInstanceGpu {
            hull_from_model: hull_cols,
            prev_hull_from_model: prev_cols,
            hull_normal_mat: norm_cols,
            meta: [
                bone_offset,
                record.destructible_deco_mask as u32,
                (record.destructible_deco_mask >> 32) as u32,
                record.vehicle_id,
            ],
            light_heat,
        });
        batches.push(GeoDrawBatch {
            spec_id: record.spec_id.clone(),
            instance_index: inst_idx,
            caster_id: record.vehicle_id,
            is_track_links: false,
            cull_sphere,
        });

        // Companion draw batch for conforming animated (or severed) pixel track links.
        if let Some(links) = track_links {
            let link_bone_offset = bones_flat.len() as u32;
            write_track_link_matrices(links, record, &mut track_pose_buf, &mut bones_flat);
            let link_inst_idx = instances.len() as u32;
            instances.push(GeoInstanceGpu {
                hull_from_model: hull_cols,
                prev_hull_from_model: prev_cols,
                hull_normal_mat: norm_cols,
                meta: [link_bone_offset, 0, 0, record.vehicle_id],
                light_heat,
            });
            batches.push(GeoDrawBatch {
                spec_id: record.spec_id.clone(),
                instance_index: link_inst_idx,
                caster_id: record.vehicle_id,
                is_track_links: true,
                cull_sphere,
            });
        }

        // Companion single-batch draw for per-tube 40/6 MLRS rockets (loaded warheads + empty recesses).
        if let Some(tubes) = rocket_tubes {
            let parent_mat = bone_mats
                .get(tubes.parent_bone_idx)
                .copied()
                .unwrap_or(Mat4::IDENTITY);
            let tube_bone_offset = bones_flat.len() as u32;
            write_rocket_tube_matrices(
                tubes.tube_count,
                tubes.slide_dist_m,
                parent_mat,
                record,
                &mut bones_flat,
            );
            let tube_inst_idx = instances.len() as u32;
            instances.push(GeoInstanceGpu {
                hull_from_model: hull_cols,
                prev_hull_from_model: prev_cols,
                hull_normal_mat: norm_cols,
                meta: [tube_bone_offset, 0, 0, record.vehicle_id],
                light_heat,
            });
            batches.push(GeoDrawBatch {
                spec_id: tubes.asset_key.clone(),
                instance_index: tube_inst_idx,
                caster_id: record.vehicle_id,
                is_track_links: false,
                cull_sphere,
            });
        }
    }

    (instances, bones_flat, batches)
}

pub struct Sector0GeoGBufferPlugin {
    pub assets_root: PathBuf,
}

impl Plugin for Sector0GeoGBufferPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Sector0AssetsRoot(self.assets_root.clone()));
        let sockets = FxSockets::default();
        app.insert_resource(sockets.clone());
        app.init_resource::<fall::DroppedWeapons>()
            .init_resource::<fall::VehicleBloodSoakQueue>()
            .init_resource::<swallow::demo::SwallowDemoState>()
            .add_systems(
                PreUpdate,
                swallow::demo::suppress_swallow_mouse_look.after(bevy::input::InputSystems),
            )
            .add_systems(
                Update,
                (
                    swallow::demo::poll_swallow_shortcut,
                    swallow::demo::advance_swallow_demo,
                )
                    .chain()
                    .after(crate::infantry::control::poll_infantry_controls),
            )
            .add_systems(
                FixedPreUpdate,
                swallow::demo::suppress_swallow_movement,
            )
            .add_systems(PostUpdate, sync_vehicle_hit_decals);

        if app.get_sub_app(RenderApp).is_some() {
            app.init_resource::<fall::Bodies>()
                .init_resource::<NpcActors>()
                .init_resource::<local::Body>()
                .init_resource::<cab::Cabins>()
                .add_systems(
                    PostUpdate,
                    (
                        cab::restore,
                        fall::step,
                        fall::npc::step,
                        fall::dropped_weapon::step_system,
                        peer::animate,
                        local::animate,
                        cab::animate.after(crate::vehicle::camera::override_vehicle_camera),
                    )
                        .chain()
                        .after(mcrs_minecraft_entity_render::EntitySlotSystems),
                );
        }
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .insert_resource(ExtractedGeoFrame {
                sockets,
                ..Default::default()
            })
            .add_systems(
                ExtractSchedule,
                extract_geo_frame.after(super::viewmodel_pass::extract_viewmodel_state),
            )
            .add_systems(
                Render,
                prepare_geo_gpu_buffers.in_set(RenderSystems::PrepareBindGroups),
            )
            .add_systems(
                Core3d,
                (
                    draw_geo_gbuffer.in_set(WorldPass::Entities),
                    glazing::draw
                        .in_set(Core3dSystems::MainPass)
                        .after(super::vfx_pass::run_vfx_pass)
                        .before(super::post_chain::run_post_chain),
                    draw_geo_forward_off
                        .in_set(Core3dSystems::MainPass)
                        .after(WorldPass::Forward)
                        .before(mcrs_minecraft_gui_render::draw_gui),
                ),
            );
    }
}

fn extract_geo_frame(
    main: Res<MainWorld>,
    joined: bevy::render::Extract<Query<&JoinedGame>>,
    peer_rigs: bevy::render::Extract<Query<&peer::Rig>>,
    cam_q: bevy::render::Extract<
        Query<&Transform, With<mcrs_minecraft_client::camera::PlayerCamera>>,
    >,
    mut extracted: ResMut<ExtractedGeoFrame>,
    viewmodel: Option<Res<super::viewmodel_pass::ExtractedViewmodelRes>>,
) {
    extracted.peers.clear();
    extracted.probe = main.get_resource::<PoseProbe>().cloned();
    extracted.probe_info.clear();
    if extracted.probe.is_some()
        && let Some(state) = main.get_resource::<Sector0ClientWorldState>()
    {
        extracted
            .probe_info
            .extend(state.medical_timelines.iter().map(|(id, timeline)| {
                let m = timeline.snapshot();
                (
                    *id,
                    diagnostics::ProbeInfo {
                        stance: state.player_stances.get(id).map_or(0, |s| s.stance),
                        session: m.session_id,
                        elapsed: m.elapsed_ticks,
                        duration: m.duration_ticks,
                    },
                )
            }));
    }
    extracted.local_fx = None;
    extracted.swallow_toy = None;
    extracted.vehicles.clear();
    extracted.detached_turrets.clear();
    extracted.projectiles.clear();
    extracted.launcher_poses.clear();
    extracted.ew_mounts.clear();
    extracted.peer_gear_flags.clear();
    if let Some(root) = main.get_resource::<Sector0AssetsRoot>() {
        extracted.assets_root = root.0.clone();
    }
    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        extracted.config = *cfg;
    }
    extracted.hidden_1p_vehicle_id = main
        .get_resource::<VehicleControlState>()
        .filter(|c| c.first_person_optics)
        .and_then(|c| c.seated_vehicle_id);
    let active_uav_feed = main
        .get_resource::<UavControlState>()
        .and_then(|u| u.live_feed_uav_id);
    let columns = main.get_resource::<ColumnStore>();
    if let Some((scene_origin, scene_yaw, toy_local, toy_world)) = main
        .get_resource::<swallow::demo::SwallowDemoState>()
        .and_then(swallow::demo::SwallowDemoState::toy_draw_pose)
    {
        let (block_l, sky_l) = sample_voxel_light(columns, toy_world);
        extracted.swallow_toy = Some(SwallowToyDraw {
            scene_origin,
            scene_yaw,
            toy_local,
            light: [block_l, sky_l],
        });
    }
    if let Some(bodies) = main.get_resource::<fall::Bodies>() {
        bodies.extract(columns, &mut extracted.peers);
    }
    if let Some(npcs) = main.get_resource::<NpcActors>() {
        npcs.extract(columns, main.get_resource(), &mut extracted.peers);
    }
    if let Some(dropped) = main.get_resource::<fall::DroppedWeapons>() {
        for w in dropped.iter_draws() {
            if !w.pos.iter().all(|v| v.is_finite()) {
                continue;
            }
            let (block_l, sky_l) = sample_voxel_light(columns, w.pos);
            extracted.vehicles.push(ExtractedVehicleEntry {
                record: ClientVehicleRecord {
                    vehicle_id: 0x7600_0000 | (w.id & 0x00FF_FFFF),
                    spec_id: w.spec_id,
                    pos: w.pos,
                    prev_pos: w.pos,
                    yaw_rad: w.yaw_rad,
                    prev_yaw_rad: w.yaw_rad,
                    pitch_rad: w.pitch_rad,
                    prev_pitch_rad: w.pitch_rad,
                    roll_rad: w.roll_rad,
                    prev_roll_rad: w.roll_rad,
                    state_interp_t: 1.0,
                    ..ClientVehicleRecord::default()
                },
                block_light_240: block_l,
                sky_light_240: sky_l,
            });
        }
    }
    if let Some(world_state) = main.get_resource::<Sector0ClientWorldState>() {
        extracted.xray_target_spec_id = world_state
            .latest_xray_hit
            .as_ref()
            .map(|(h, _)| h.target_spec_id.clone());
        let mut records: Vec<&ClientVehicleRecord> = world_state.vehicles.values().collect();
        records.sort_by_key(|r| r.vehicle_id);
        for rec in records {
            let (block_l, sky_l) = sample_voxel_light(columns, rec.pos);
            extracted.vehicles.push(ExtractedVehicleEntry {
                record: rec.clone(),
                block_light_240: block_l,
                sky_light_240: sky_l,
            });
        }
        // Live UAVs rendered through the same G-buffer, shadow cascade, and OFF forward passes.
        let dt = main
            .get_resource::<bevy::prelude::Time>()
            .map_or(0.016, |t| t.delta_secs().min(0.1));
        extracted
            .aircraft
            .retain(|key, _| world_state.uavs.contains_key(&(key & 0x0fff_ffff)));
        extracted
            .uav_visuals
            .retain(|key, _| world_state.uavs.contains_key(&(key & 0x0fff_ffff)));
        let mut uavs: Vec<_> = world_state.uavs.values().collect();
        uavs.sort_by_key(|u| u.uav_id);
        for u in uavs {
            let uav_vid = 0x4000_0000 | (u.uav_id & 0x0FFF_FFFF);
            extracted.aircraft.entry(uav_vid).or_default().advance(u, dt);
            let vis = extracted
                .uav_visuals
                .entry(uav_vid)
                .or_insert(ClientUavVisualState {
                    age_s: 0.0,
                    flags: u.flags,
                });
            vis.age_s = (vis.age_s + dt).min(600.0);
            vis.flags = u.flags;
            if active_uav_feed == Some(u.uav_id) {
                continue;
            }
            let pose = u.render_pose();
            let (yaw, pitch, roll) = pose.body.to_euler(glam::EulerRot::YXZ);
            let has_payload = should_render_uav_payload(&u.spec_id, &u.payload_id, u.flags);
            let has_spool = should_render_uav_fiber_spool(&u.spec_id, u.flags);
            let pay_spec = has_payload.then(|| resolve_uav_drop_spec_id(&u.payload_id));
            let grounded_lift_m =
                uav_grounded_lift_m(&u.spec_id, pay_spec, has_spool, u.flight_phase);
            let uav_pos_dvec = pose.pos + glam::DVec3::Y * f64::from(grounded_lift_m);
            let uav_pos = uav_pos_dvec.to_array();
            let (block_l, sky_l) = sample_voxel_light(columns, uav_pos);
            extracted.vehicles.push(ExtractedVehicleEntry {
                record: ClientVehicleRecord {
                    vehicle_id: uav_vid,
                    spec_id: format!("uav:{}", u.spec_id),
                    pos: uav_pos,
                    prev_pos: uav_pos,
                    yaw_rad: yaw,
                    prev_yaw_rad: yaw,
                    pitch_rad: pitch,
                    prev_pitch_rad: pitch,
                    roll_rad: roll,
                    prev_roll_rad: roll,
                    state_interp_t: 1.0,
                    ..ClientVehicleRecord::default()
                },
                block_light_240: block_l,
                sky_light_240: sky_l,
            });
            if let Some(pay_spec_id) = pay_spec {
                let mount = uav_payload_mount(&u.spec_id, pay_spec_id);
                let pay_pos =
                    (uav_pos_dvec + (pose.body * mount.local_offset).as_dvec3()).to_array();
                let pay_rot = (pose.body * mount.local_rot).normalize();
                let (pay_yaw, pay_pitch, pay_roll) = pay_rot.to_euler(EulerRot::YXZ);
                extracted.vehicles.push(ExtractedVehicleEntry {
                    record: ClientVehicleRecord {
                        vehicle_id: 0x4800_0000 | (u.uav_id & 0x07FF_FFFF),
                        spec_id: pay_spec_id.to_owned(),
                        pos: pay_pos,
                        prev_pos: pay_pos,
                        yaw_rad: pay_yaw,
                        prev_yaw_rad: pay_yaw,
                        pitch_rad: pay_pitch,
                        prev_pitch_rad: pay_pitch,
                        roll_rad: pay_roll,
                        prev_roll_rad: pay_roll,
                        state_interp_t: 1.0,
                        sampled: SampledVehiclePose {
                            valid: true,
                            pos: pay_pos,
                            hull_rot: pay_rot,
                            yaw_rad: pay_yaw,
                            pitch_rad: pay_pitch,
                            roll_rad: pay_roll,
                            ..SampledVehiclePose::default()
                        },
                        ..ClientVehicleRecord::default()
                    },
                    block_light_240: block_l,
                    sky_light_240: sky_l,
                });
            }
            if has_spool {
                // Mounted at `spool_mount` pivot `[0, -0.45, 3.6]` u on `fpv_quad_10.geo.json`.
                let spool_local = Vec3::new(0.0, -0.45 / 16.0, 3.6 / 16.0);
                let spool_pos = (uav_pos_dvec + (pose.body * spool_local).as_dvec3()).to_array();
                extracted.vehicles.push(ExtractedVehicleEntry {
                    record: ClientVehicleRecord {
                        vehicle_id: 0x4C00_0000 | (u.uav_id & 0x03FF_FFFF),
                        spec_id: "ordnance:fiber_spool_module".to_owned(),
                        pos: spool_pos,
                        prev_pos: spool_pos,
                        yaw_rad: yaw,
                        prev_yaw_rad: yaw,
                        pitch_rad: pitch,
                        prev_pitch_rad: pitch,
                        roll_rad: roll,
                        prev_roll_rad: roll,
                        state_interp_t: 1.0,
                        ..ClientVehicleRecord::default()
                    },
                    block_light_240: block_l,
                    sky_light_240: sky_l,
                });
            }
        }
        extracted
            .launcher_anims
            .retain(|lid, _| world_state.uav_launchers.contains_key(lid));
        let mut launchers: Vec<_> = world_state.uav_launchers.values().collect();
        launchers.sort_by_key(|l| l.launcher_id);
        for l in launchers {
            if l.state == 4 || !l.pos.iter().all(|v| v.is_finite()) {
                continue;
            }
            let anim = match extracted.launcher_anims.get_mut(&l.launcher_id) {
                Some(existing) => {
                    existing.advance(l, dt);
                    *existing
                }
                None => {
                    let created = ClientLauncherAnim::new(l);
                    extracted.launcher_anims.insert(l.launcher_id, created);
                    created
                }
            };
            let is_lancet = l.spec_id.contains("lancet");
            let lid_masked = l.launcher_id & 0x00FF_FFFF;
            extracted
                .launcher_poses
                .insert(lid_masked, anim.to_bone_pose(is_lancet, l.state));
            let (block_l, sky_l) = sample_voxel_light(columns, l.pos);
            extracted.vehicles.push(ExtractedVehicleEntry {
                record: ClientVehicleRecord {
                    vehicle_id: 0x5000_0000 | lid_masked,
                    spec_id: format!("uav:{}", l.spec_id),
                    pos: l.pos,
                    prev_pos: l.pos,
                    yaw_rad: anim.smooth_yaw_rad,
                    prev_yaw_rad: anim.smooth_yaw_rad,
                    state_interp_t: 1.0,
                    ..ClientVehicleRecord::default()
                },
                block_light_240: block_l,
                sky_light_240: sky_l,
            });
            let has_live_uav_from_launcher = l.launcher_id != 0
                && world_state
                    .uavs
                    .values()
                    .any(|u| u.owner_launcher_id == l.launcher_id);
            if should_emit_launcher_child(l.state, &anim, has_live_uav_from_launcher)
                && let Some(child_spec) = launcher_child_uav_spec(&l.spec_id)
            {
                extracted.vehicles.push(ExtractedVehicleEntry {
                    record: ClientVehicleRecord {
                        vehicle_id: 0x5800_0000 | lid_masked,
                        spec_id: child_spec.to_owned(),
                        pos: l.pos,
                        prev_pos: l.pos,
                        yaw_rad: anim.smooth_yaw_rad,
                        prev_yaw_rad: anim.smooth_yaw_rad,
                        state_interp_t: 1.0,
                        ..ClientVehicleRecord::default()
                    },
                    block_light_240: block_l,
                    sky_light_240: sky_l,
                });
            }
        }
        let mut projs: Vec<_> = world_state.projectiles.values().collect();
        projs.sort_by_key(|p| p.projectile_id);
        for p in projs {
            if !p.pos.iter().all(|v| v.is_finite()) {
                continue;
            }
            let Some((spec_id, default_spin)) = resolve_projectile_model_spec(p) else {
                continue;
            };
            let prev_pos = if p.prev_pos.iter().all(|v| v.is_finite()) {
                p.prev_pos
            } else if p.origin.iter().all(|v| v.is_finite()) {
                p.origin
            } else {
                p.pos
            };
            let spin_rad_s = if p.spin_rad_s.is_finite() && p.spin_rad_s.abs() > 1e-4 {
                p.spin_rad_s
            } else {
                default_spin
            };
            let render_scale = if p.render_scale.is_finite() && p.render_scale > 0.05 {
                p.render_scale.clamp(0.1, 8.0)
            } else {
                1.0
            };
            let (block_l, sky_l) = sample_voxel_light(columns, p.pos);
            extracted.projectiles.push(ExtractedProjectileEntry {
                projectile_id: p.projectile_id,
                spec_id,
                pos: p.pos,
                prev_pos,
                vel: p.vel,
                age_s: if p.age_s.is_finite() { p.age_s } else { 0.0 },
                motor_burn_s: if p.motor_burn_s.is_finite() {
                    p.motor_burn_s
                } else {
                    0.0
                },
                render_scale,
                spin_rad_s,
                block_light_240: block_l,
                sky_light_240: sky_l,
            });
        }
        for j in world_state.ew_jammers.values() {
            if (j.placement_mode != 1 && j.placement_mode != 2)
                || j.just_destroyed
                || j.hp_ratio <= 0.0
            {
                continue;
            }
            let vid = 0x6000_0000 | (j.jammer_id & 0x0FFF_FFFF);
            if j.placement_mode == 2 && j.attach_vehicle_id != 0 {
                extracted.ew_mounts.insert(
                    vid,
                    EwJammerMount {
                        vehicle_id: j.attach_vehicle_id,
                        attach_bone: j.attach_bone.clone(),
                        local_pos: j.attach_local_pos,
                        local_normal: j.attach_local_normal,
                        fallback_yaw_rad: j.yaw_rad,
                    },
                );
            }
            let (block_l, sky_l) = sample_voxel_light(columns, j.pos);
            extracted.vehicles.push(ExtractedVehicleEntry {
                record: ClientVehicleRecord {
                    vehicle_id: vid,
                    spec_id: "equip:ew_jammer_dome".to_owned(),
                    pos: j.pos,
                    prev_pos: j.pos,
                    yaw_rad: j.yaw_rad,
                    prev_yaw_rad: j.yaw_rad,
                    state_interp_t: 1.0,
                    ..ClientVehicleRecord::default()
                },
                block_light_240: block_l,
                sky_light_240: sky_l,
            });
        }
        let now_ns_g = crate::protocol_bridge::monotonic_now_ns();
        for g in world_state.active_grenades.values() {
            if !g.msg.pos.iter().all(|v| v.is_finite()) {
                continue;
            }
            let (pred_pos, yaw_rad, pitch_rad, roll_rad) = g.predicted_pose(now_ns_g);
            let (block_l, sky_l) = sample_voxel_light(columns, pred_pos);
            let stem = if g.msg.grenade_id.contains("f1") {
                "f1_frag_grenade"
            } else {
                "m67_frag_grenade"
            };
            extracted.vehicles.push(ExtractedVehicleEntry {
                record: ClientVehicleRecord {
                    vehicle_id: 0x7000_0000 | (g.msg.grenade_entity_id & 0x0FFF_FFFF),
                    spec_id: format!("ordnance:{stem}"),
                    pos: pred_pos,
                    prev_pos: pred_pos,
                    yaw_rad,
                    prev_yaw_rad: yaw_rad,
                    pitch_rad,
                    prev_pitch_rad: pitch_rad,
                    roll_rad,
                    prev_roll_rad: roll_rad,
                    state_interp_t: 1.0,
                    ..ClientVehicleRecord::default()
                },
                block_light_240: block_l,
                sky_light_240: sky_l,
            });
        }
        for dr in world_state.uav_drops.values() {
            if !dr.pos.iter().all(|v| v.is_finite()) {
                continue;
            }
            let (block_l, sky_l) = sample_voxel_light(columns, dr.pos);
            let spec_id = resolve_uav_drop_spec_id(&dr.ordnance_id);
            let vel = Vec3::from_array(dr.vel);
            let (yaw_rad, pitch_rad, roll_rad) = if vel.is_finite() && vel.length_squared() > 0.04 {
                let q = if matches!(spec_id, "ordnance:pg7vl_warhead" | "ordnance:og7v_warhead") {
                    projectile_orientation(vel, 0.0)
                } else {
                    Quat::from_rotation_arc(Vec3::NEG_Y, vel.normalize())
                };
                q.to_euler(EulerRot::YXZ)
            } else {
                (dr.yaw_rad, dr.pitch_rad, 0.0)
            };
            extracted.vehicles.push(ExtractedVehicleEntry {
                record: ClientVehicleRecord {
                    vehicle_id: 0x7100_0000 | (dr.drop_id & 0x0FFF_FFFF),
                    spec_id: spec_id.to_owned(),
                    pos: dr.pos,
                    prev_pos: dr.pos,
                    yaw_rad,
                    prev_yaw_rad: yaw_rad,
                    pitch_rad,
                    prev_pitch_rad: pitch_rad,
                    roll_rad,
                    prev_roll_rad: roll_rad,
                    state_interp_t: 1.0,
                    ..ClientVehicleRecord::default()
                },
                block_light_240: block_l,
                sky_light_240: sky_l,
            });
        }
        // Heavy 3D ejected shell casings (152 mm brass, 120 mm tank stub, 12.7 mm HMG brass).
        if let Some(phys) = main.get_resource::<SecondaryPhysicsState>() {
            for (idx, casing) in phys.casings.iter().enumerate() {
                let Some(spec_id) = heavy_casing_spec(casing.kind) else {
                    continue;
                };
                if !casing.pos.is_finite() || !casing.rot.is_finite() {
                    continue;
                }
                let pos = casing.pos.to_array();
                let (yaw_rad, pitch_rad, roll_rad) = casing.rot.normalize().to_euler(EulerRot::YXZ);
                let (block_l, sky_l) = sample_voxel_light(columns, pos);
                extracted.vehicles.push(ExtractedVehicleEntry {
                    record: ClientVehicleRecord {
                        vehicle_id: 0x7900_0000 | ((idx as u32) & 0x00FF_FFFF),
                        spec_id: spec_id.to_owned(),
                        pos,
                        prev_pos: pos,
                        yaw_rad,
                        prev_yaw_rad: yaw_rad,
                        pitch_rad,
                        prev_pitch_rad: pitch_rad,
                        roll_rad,
                        prev_roll_rad: roll_rad,
                        state_interp_t: 1.0,
                        ..ClientVehicleRecord::default()
                    },
                    block_light_240: block_l,
                    sky_light_240: sky_l,
                });
            }
        }
        for (&eid, gear) in &world_state.player_gear {
            if gear.gear_flags != 0 {
                extracted.peer_gear_flags.insert(eid, gear.gear_flags);
            }
        }
        if let Some(local_id) = joined
            .iter()
            .next()
            .and_then(|j| u32::try_from(j.player_id).ok())
            && main
                .get_resource::<crate::tactical::gear_ui::GearUiState>()
                .is_some_and(|ui| {
                    ui.active_panel == crate::tactical::gear_ui::GearPanelKind::Backpack
                })
        {
            *extracted.peer_gear_flags.entry(local_id).or_insert(0) |= GEAR_FLAG_BACKPACK_OPEN;
        }
        let mut turrets: Vec<&DetachedTurretRecord> =
            world_state.detached_turrets.values().collect();
        turrets.sort_by_key(|t| t.vehicle_id);
        for td in turrets {
            let pos = [td.state.pos.x, td.state.pos.y, td.state.pos.z];
            let (block_l, sky_l) = sample_voxel_light(columns, pos);
            extracted
                .detached_turrets
                .push(ExtractedDetachedTurretEntry {
                    record: td.clone(),
                    block_light_240: block_l,
                    sky_light_240: sky_l,
                });
        }

        // Remote players' 3P weapons (with ADS/sprint/reload/stance pose) and 3D armor/gear
        // (helmet, plate carrier vest, backpack) rendered through the shared G-buffer & shadows.
        let local_pid = joined.iter().next().and_then(|j| u32::try_from(j.player_id).ok());
        let cabins = main.get_resource::<cab::Cabins>();
        if let Some(cabins) = cabins {
            cabins.extract(&main, local_pid, &mut extracted);
        }
        if let Some(id) = local_pid {
            let cam_rot = cam_q.iter().next().map(|tf| tf.rotation);
            extracted.local_fx = fx::local(&main, world_state, cam_rot).map(|fx| (id, fx));
            local::extract(
                &main,
                world_state,
                id,
                viewmodel.is_some_and(|v| v.owns_arms()),
                &mut extracted.peers,
            );
        }
        if let Some(net_entities) = main.get_resource::<NetworkEntities>() {
            let mut peer_ids: Vec<u32> = world_state
                .remote_weapon_visuals
                .keys()
                .chain(world_state.player_gear.keys())
                .copied()
                .chain(peer_rigs.iter().map(|r| r.eid))
                .filter(|eid| Some(*eid) != local_pid)
                .collect();
            peer_ids.sort_unstable();
            peer_ids.dedup();
            for eid in peer_ids {
                if fall::dead(world_state, eid) || cabins.is_some_and(|c| c.contains(eid)) {
                    continue;
                }
                let Some(ent) = net_entities.get(eid as i32) else {
                    continue;
                };
                let Ok(ent_ref) = main.get_entity(ent) else {
                    continue;
                };
                let (base_pos, yaw_deg, pitch_deg) = if let Some(m) = ent_ref.get::<EntityMotion>()
                {
                    let t = main
                        .get_resource::<mcrs_minecraft_entity_render::EntityClock>()
                        .map_or(1., |clock| clock.partial_tick);
                    let p = m.frame_position(t);
                    let shift = ent_ref
                        .get::<peer::Rig>()
                        .map_or(glam::DVec3::ZERO, |r| r.aid_shift);
                    let dy = (m.current.yaw - m.previous.yaw + 180.).rem_euclid(360.) - 180.;
                    (
                        [p.x + shift.x, p.y + shift.y, p.z + shift.z],
                        m.previous.yaw
                            + dy * t
                            + ent_ref.get::<peer::Rig>().map_or(0., |r| r.aid_turn),
                        m.previous.pitch + (m.current.pitch - m.previous.pitch) * t,
                    )
                } else if let Some(ptf) = ent_ref.get::<PhysicsTransform>() {
                    (
                        [ptf.translation.x, ptf.translation.y, ptf.translation.z],
                        ptf.rotation.yaw(),
                        ptf.rotation.pitch(),
                    )
                } else {
                    continue;
                };
                let (base_pos, yaw_deg) = ent_ref
                    .get::<peer::Rig>()
                    .and_then(|r| r.pose.stamp?.remote)
                    .map_or((base_pos, yaw_deg), |(feet, turn)| {
                        (feet.to_array(), (std::f32::consts::PI - turn).to_degrees())
                    });
                // Model -Z is forward; Quat::from_rotation_y(PI - mc_yaw) aligns -Z with Minecraft look dir.
                let yaw_rad = std::f32::consts::PI - yaw_deg.to_radians();
                let peer_body_yaw = ent_ref
                    .get::<peer::Rig>()
                    .filter(|r| r.pose.cab.is_none())
                    .map_or(yaw_rad, |r| r.yaw_state.yaw_or(yaw_rad));
                let pitch_rad = -pitch_deg.to_radians();
                let fwd = Vec3::new(-yaw_deg.to_radians().sin(), 0.0, yaw_deg.to_radians().cos());
                let right = Vec3::new(-fwd.z, 0.0, fwd.x);
                let stance = world_state
                    .player_stances
                    .get(&eid)
                    .map(|s| s.stance)
                    .unwrap_or(0);
                // Vertical offsets matching Standing (0), Crouch (1), Prone (2).
                let (torso_y, head_y, prone_pitch) = match stance {
                    1 => (0.98_f64, 1.32_f64, 0.0_f32),
                    2 => (0.30_f64, 0.42_f64, -0.25_f32),
                    _ => (1.24_f64, 1.62_f64, 0.0_f32),
                };
                let (block_l, sky_l) = sample_voxel_light(columns, base_pos);
                let flinch = main
                    .get_resource::<fall::Bodies>()
                    .and_then(|b| b.flinch(eid));

                let draw_index = extracted.peers.len();
                if let Some(rig) = ent_ref.get::<peer::Rig>()
                    && let Some(bones) = rig.stumble.palette(yaw_rad, rig.skin.slim)
                {
                    extracted.peers.push(peer_draw::PeerDraw {
                        local: None,
                        flinch: None,
                        fallen: Some(bones),
                        skin: rig.skin.clone(),
                        pose: peer::Pose {
                            dressings: rig.pose.dressings,
                            ..Default::default()
                        },
                        entity: eid,
                        pos: base_pos,
                        yaw: 0.,
                        weapon: String::new(),
                        attachments: Default::default(),
                        light: [block_l, sky_l],
                        length: 0.,
                        destroyed_mask: 0,
                        mutilation_mask: 0,
                        crushed: false,
                    });
                } else if let Some(rig) = ent_ref.get::<peer::Rig>()
                    && rig.pose.treatment.is_none()
                    && let Some(device) = rig.pose.operator.held.filter(|_| rig.pose.item.is_none())
                {
                    extracted.peers.push(peer_draw::PeerDraw {
                        local: None,
                        flinch,
                        fallen: None,
                        skin: rig.skin.clone(),
                        pose: rig.pose,
                        entity: eid,
                        pos: base_pos,
                        yaw: peer_body_yaw,
                        weapon: format!("{}:{}", device.geo_prefix(), device.id()),
                        attachments: Default::default(),
                        light: [block_l, sky_l],
                        length: 0.,
                        destroyed_mask: 0,
                        mutilation_mask: 0,
                        crushed: false,
                    });
                } else if let Some(rig) = ent_ref.get::<peer::Rig>()
                    && let Some(held) = rig
                        .pose
                        .treatment
                        .map(|a| format!("medicine:{}", a.id()))
                        .or_else(|| rig.pose.item.map(|item| format!("item:{}", item.kind.id())))
                {
                    extracted.peers.push(peer_draw::PeerDraw {
                        local: None,
                        flinch,
                        fallen: None,
                        skin: rig.skin.clone(),
                        pose: rig.pose,
                        entity: eid,
                        pos: base_pos,
                        yaw: peer_body_yaw,
                        weapon: held,
                        attachments: Default::default(),
                        light: [block_l, sky_l],
                        length: 0.,
                        destroyed_mask: 0,
                        mutilation_mask: 0,
                        crushed: false,
                    });
                } else if let Some(rig) = ent_ref.get::<peer::Rig>()
                    && rig.empty_hands()
                {
                    extracted.peers.push(peer_draw::PeerDraw {
                        local: None,
                        flinch,
                        fallen: None,
                        skin: rig.skin.clone(),
                        pose: rig.pose,
                        entity: eid,
                        pos: base_pos,
                        yaw: peer_body_yaw,
                        weapon: String::new(),
                        attachments: Default::default(),
                        light: [block_l, sky_l],
                        length: 0.,
                        destroyed_mask: 0,
                        mutilation_mask: 0,
                        crushed: false,
                    });
                } else if let Some(rig) = ent_ref.get::<peer::Rig>()
                    && let Some(vis) = rig.displayed.as_ref().or_else(|| world_state.remote_weapon_visuals.get(&eid))
                    && let Some(spec) = main
                        .get_resource::<crate::infantry::catalog::ClientWeaponCatalog>()
                        .and_then(|c| c.render_spec(&vis.weapon_id))
                {
                    extracted.peers.push(peer_draw::PeerDraw {
                        local: None,
                        flinch,
                        fallen: None,
                        skin: rig.skin.clone(),
                        pose: rig.displayed_pose(),
                        entity: eid,
                        pos: base_pos,
                        yaw: peer_body_yaw,
                        weapon: format!("weapon:{}", vis.weapon_id),
                        attachments: vis.equipped_attachments.clone().map(|s| {
                            if s.is_empty() {
                                s
                            } else {
                                format!("attach:{s}")
                            }
                        }),
                        light: [block_l, sky_l],
                        length: spec.length_m,
                        destroyed_mask: 0,
                        mutilation_mask: 0,
                        crushed: false,
                    });
                } else if let Some(vis) = world_state.remote_weapon_visuals.get(&eid)
                    && !vis.weapon_id.is_empty()
                    && ent_ref
                        .get::<mcrs_minecraft_entity_visual::SyncedData>()
                        .is_none_or(|d| !d.is_dying() && !d.is_invisible())
                {
                    let ads_01 = f32::from(vis.ads_01_q) / 255.0;
                    let ob_01 = f32::from(vis.obstruction_q) / 255.0;
                    let reload_roll = if vis.bolt_locked_open { 0.32_f32 } else { 0.0 };
                    let reload_pitch = if vis.bolt_locked_open { -0.22_f32 } else { 0.0 };
                    let side_off = 0.24 * (1.0 - ads_01 * 0.55);
                    let fwd_off = 0.36 - ob_01 * 0.18;
                    let up_off = torso_y - 0.10 + f64::from(ads_01 * 0.14);
                    let wpos = [
                        base_pos[0] + f64::from(fwd.x * fwd_off + right.x * side_off),
                        base_pos[1] + up_off,
                        base_pos[2] + f64::from(fwd.z * fwd_off + right.z * side_off),
                    ];
                    extracted.vehicles.push(ExtractedVehicleEntry {
                        record: ClientVehicleRecord {
                            vehicle_id: 0x7200_0000 | (eid & 0x00FF_FFFF),
                            spec_id: format!("weapon:{}", vis.weapon_id),
                            pos: wpos,
                            prev_pos: wpos,
                            yaw_rad,
                            prev_yaw_rad: yaw_rad,
                            pitch_rad: pitch_rad + reload_pitch + prone_pitch,
                            prev_pitch_rad: pitch_rad + reload_pitch + prone_pitch,
                            roll_rad: reload_roll,
                            prev_roll_rad: reload_roll,
                            state_interp_t: 1.0,
                            ..ClientVehicleRecord::default()
                        },
                        block_light_240: block_l,
                        sky_light_240: sky_l,
                    });
                }
                if let Some(draw) = extracted.peers.get_mut(draw_index)
                    && let Some(bodies) = main.get_resource::<fall::Bodies>()
                {
                    bodies.apply_wounds(eid, world_state, &mut draw.skin);
                }

                if let Some(gear) = world_state.player_gear.get(&eid) {
                    // Remote gear follows the same animated joints as F5, including
                    // during temporary falls. Only use static anchors without a rig.
                    if let Some(draw) = extracted.peers.get_mut(draw_index) {
                        if !gear.helmet_id.is_empty()
                            || !gear.vest_id.is_empty()
                            || !gear.backpack_id.is_empty()
                        {
                            draw.local = Some(Box::new(local::Appearance {
                                view: local::View::World,
                                gear: local::gear_keys(gear),
                            }));
                        }
                        continue;
                    }
                    if !gear.helmet_id.is_empty() {
                        let hpos = [base_pos[0], base_pos[1] + head_y - 0.24, base_pos[2]];
                        extracted.vehicles.push(ExtractedVehicleEntry {
                            record: ClientVehicleRecord {
                                vehicle_id: 0x7300_0000 | (eid & 0x00FF_FFFF),
                                spec_id: format!("gear:{}", gear.helmet_id),
                                pos: hpos,
                                prev_pos: hpos,
                                yaw_rad,
                                prev_yaw_rad: yaw_rad,
                                pitch_rad: pitch_rad * 0.85,
                                prev_pitch_rad: pitch_rad * 0.85,
                                state_interp_t: 1.0,
                                ..ClientVehicleRecord::default()
                            },
                            block_light_240: block_l,
                            sky_light_240: sky_l,
                        });
                    }
                    if !gear.vest_id.is_empty() {
                        let vpos = [base_pos[0], base_pos[1] + torso_y - 0.56, base_pos[2]];
                        extracted.vehicles.push(ExtractedVehicleEntry {
                            record: ClientVehicleRecord {
                                vehicle_id: 0x7400_0000 | (eid & 0x00FF_FFFF),
                                spec_id: format!("gear:{}", gear.vest_id),
                                pos: vpos,
                                prev_pos: vpos,
                                yaw_rad,
                                prev_yaw_rad: yaw_rad,
                                pitch_rad: prone_pitch,
                                prev_pitch_rad: prone_pitch,
                                state_interp_t: 1.0,
                                ..ClientVehicleRecord::default()
                            },
                            block_light_240: block_l,
                            sky_light_240: sky_l,
                        });
                    }
                    if !gear.backpack_id.is_empty() {
                        let bpos = [
                            base_pos[0] - f64::from(fwd.x * 0.22),
                            base_pos[1] + torso_y - 0.58,
                            base_pos[2] - f64::from(fwd.z * 0.22),
                        ];
                        extracted.vehicles.push(ExtractedVehicleEntry {
                            record: ClientVehicleRecord {
                                vehicle_id: 0x7500_0000 | (eid & 0x00FF_FFFF),
                                spec_id: format!("gear:{}", gear.backpack_id),
                                pos: bpos,
                                prev_pos: bpos,
                                yaw_rad,
                                prev_yaw_rad: yaw_rad,
                                pitch_rad: prone_pitch,
                                prev_pitch_rad: prone_pitch,
                                state_interp_t: 1.0,
                                ..ClientVehicleRecord::default()
                            },
                            block_light_240: block_l,
                            sky_light_240: sky_l,
                        });
                    }
                }
            }
        }
        medicine::assist::pair(&mut extracted.peers, world_state);
    }
}

fn sample_voxel_light(columns: Option<&ColumnStore>, pos: [f64; 3]) -> (f32, f32) {
    let Some(store) = columns else {
        return (0.0, 240.0);
    };
    let bx = pos[0].floor() as i32;
    let by = (pos[1] + 1.5).floor() as i32;
    let bz = pos[2].floor() as i32;
    match store.light(BlockPos::new(bx, by, bz)) {
        Ok(packed) => {
            let sky = f32::from(packed & 0x0f) * 16.0;
            let block = f32::from(packed >> 4) * 16.0;
            (block, sky)
        }
        Err(_) => (0.0, 240.0),
    }
}

fn create_geo_registry(device: &wgpu::Device) -> (GpuGeoRegistry, GeoGBufferPipelines) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_geo_gbuffer_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/geo_gbuffer.wgsl").into()),
    });

    let frame_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_geo_frame_bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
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
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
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

    let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_geo_tex_bgl"),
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

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_geo_gbuffer_layout"),
        bind_group_layouts: &[Some(&frame_bgl), Some(&texture_layout)],
        immediate_size: 0,
    });

    let gbuffer_targets = [
        Some(wgpu::ColorTargetState {
            format: GBUFFER_FORMATS[0],
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        }),
        Some(wgpu::ColorTargetState {
            format: GBUFFER_FORMATS[1],
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        }),
        Some(wgpu::ColorTargetState {
            format: GBUFFER_FORMATS[2],
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        }),
        Some(wgpu::ColorTargetState {
            format: wgpu::TextureFormat::R8Unorm,
            blend: None,
            write_mask: wgpu::ColorWrites::RED,
        }),
    ];

    let gbuffer_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_geo_gbuffer_pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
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
            depth_write_enabled: Some(true),
            depth_compare: Some(DEPTH_COMPARE),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_gbuffer"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &gbuffer_targets,
        }),
        multiview_mask: None,
        cache: None,
    });

    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("sector0_geo_nearest_sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Nearest,
        mipmap_filter: wgpu::MipmapFilterMode::Nearest,
        ..Default::default()
    });

    let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_geo_frame_uniforms"),
        size: std::mem::size_of::<GeoFrameUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let instances_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_geo_instances_ssbo"),
        size: (INITIAL_INSTANCE_CAP * std::mem::size_of::<GeoInstanceGpu>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let bones_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_geo_bones_ssbo"),
        size: (INITIAL_BONE_CAP * std::mem::size_of::<[[f32; 4]; 4]>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    (
        GpuGeoRegistry {
            assets: HashMap::new(),
            texture_layout,
            sampler,
            frame_buffer,
            instances_buffer,
            bones_buffer,
            buffer_generation: 1,
            frame_bg: None,
            instance_cap: INITIAL_INSTANCE_CAP,
            bone_cap: INITIAL_BONE_CAP,
            batches: Vec::new(),
            prev_hulls: HashMap::new(),
            prev_camera_section: None,
            clip_from_rel: Mat4::IDENTITY,
            prev_clip_from_rel: None,
        },
        GeoGBufferPipelines {
            gbuffer_pipeline,
            glass_pipeline: glazing::pipeline(device, &pipeline_layout, &shader),
            forward_pipeline: None,
            frame_bgl,
            shader,
        },
    )
}

fn ensure_forward_pipeline(
    device: &wgpu::Device,
    pipes: &mut GeoGBufferPipelines,
    tex_layout: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) {
    if pipes
        .forward_pipeline
        .as_ref()
        .is_some_and(|(f, _)| *f == format)
    {
        return;
    }
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_geo_forward_layout"),
        bind_group_layouts: &[Some(&pipes.frame_bgl), Some(tex_layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_geo_forward_off_pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &pipes.shader,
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
            depth_write_enabled: Some(true),
            depth_compare: Some(DEPTH_COMPARE),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &pipes.shader,
            entry_point: Some("fs_forward_off"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    pipes.forward_pipeline = Some((format, pipeline));
}

fn load_geo_asset(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture_layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    assets_root: &Path,
    spec_id: &str,
) -> Option<GpuGeoAsset> {
    let (dir, stem) = if let Some(uav_id) = spec_id.strip_prefix("uav:") {
        (assets_root.join("uav").join(uav_id), uav_id)
    } else if let Some(eq_id) = spec_id.strip_prefix("equip:") {
        (assets_root.join("equipment").join(eq_id), eq_id)
    } else if let Some(ord_id) = spec_id.strip_prefix("ordnance:") {
        (assets_root.join("ordnance").join(ord_id), ord_id)
    } else if let Some(id) = spec_id.strip_prefix("medicine:") {
        sector0_medical::MedItemKind::from_item_id(id)?;
        (assets_root.join("medical").join(id), id)
    } else if spec_id == medicine::wrap::KEY {
        let path = assets_root.join("medical/_overlays/applied_bandage_wrap.png");
        let texture = image::open(path).ok()?.to_rgba8();
        return upload_geo_asset(
            device,
            queue,
            texture_layout,
            sampler,
            spec_id,
            medicine::wrap::mesh(),
            VehicleBoneRoles::default(),
            texture,
        );
    } else if let Some(id) = spec_id.strip_prefix("dressing:") {
        (assets_root.join("medical/_overlays"), id)
    } else if spec_id == swallow::demo::TOY_SPEC_ID {
        (assets_root.join("demo/swallow"), "swallow")
    } else if let Some(id) = spec_id.strip_prefix("item:") {
        let kind = crate::infantry::item_use::Kind::from_id(id)?;
        (assets_root.join(kind.folder()).join(id), id)
    } else if let Some(id) = spec_id.strip_prefix("provision:") {
        (assets_root.join("provisions").join(id), id)
    } else if let Some(id) = spec_id.strip_prefix("ammo:") {
        (assets_root.join("weapons/ammo").join(id), id)
    } else if let Some(att) = spec_id.strip_prefix("attach:") {
        (assets_root.join("weapons/attachments").join(att), att)
    } else if let Some(wpn_id) = spec_id.strip_prefix("weapon:") {
        if let Some(loaded) =
            crate::infantry::range_asset::load_range10_weapon(assets_root, wpn_id)
        {
            let mut asset = upload_geo_asset(
                device,
                queue,
                texture_layout,
                sampler,
                spec_id,
                loaded.baked,
                VehicleBoneRoles::default(),
                loaded.texture,
            )?;
            asset.range10 = Some(loaded.motion);
            return Some(asset);
        }
        (assets_root.join("weapons").join(wpn_id), wpn_id)
    } else if let Some(gear_id) = spec_id.strip_prefix("gear:") {
        (assets_root.join("gear").join(gear_id), gear_id)
    } else {
        (assets_root.join("vehicles").join(spec_id), spec_id)
    };
    let geo_path = dir.join(format!("{stem}.geo.json"));
    let tex_path = dir.join(format!("{stem}.png"));
    let spec_path = dir.join(format!("{stem}.sector0.json"));

    let geo_raw = std::fs::read_to_string(&geo_path).ok()?;
    let model = sector0_data::geo::parse_geo_json(&geo_raw).ok()?;
    let spec: Option<VehicleSpec> = std::fs::read_to_string(&spec_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    // Both perspectives must agree on the asset's units before presentation scale.
    let default_upm = if spec_id.starts_with("gear:") {
        GEAR_UPM
    } else if spec_id.starts_with("weapon:") {
        std::fs::read_to_string(&spec_path)
            .ok()
            .and_then(|s| {
                serde_json::from_str::<crate::infantry::catalog::WeaponRenderSpec>(&s).ok()
            })
            .map_or(32., |s| s.units_per_meter.max(1.))
    } else if spec_id == "ordnance:m67_frag_grenade" || spec_id == "ordnance:f1_frag_grenade" {
        54.0
    } else if let Some(proj_upm) = projectile_upm_for_spec(spec_id) {
        proj_upm
    } else if spec_id.starts_with("medicine:") {
        24.
    } else if spec_id == swallow::demo::TOY_SPEC_ID
        || spec_id.starts_with("attach:")
        || spec_id.starts_with("item:")
        || spec_id.starts_with("provision:")
        || spec_id.starts_with("ammo:")
    {
        32.
    } else {
        16.0
    };
    let upm = spec.as_ref().map_or(default_upm, |s| s.units_per_meter);
    let mut baked = bake_vehicle_geo_model(&model, spec.as_ref(), upm);
    if matches!(
        spec_id,
        "uav:rq20_puma" | "uav:mavic_3t" | "uav:fpv_quad_10" | "uav:shahed_136" | "uav:lancet_3"
    ) {
        crate::tactical::presentation::add_trails(&mut baked);
    }
    if baked.vertices.is_empty() || baked.indices.is_empty() {
        return None;
    }
    let roles = resolve_vehicle_bone_roles(&baked, spec.as_ref());

    let rgba = match image::open(&tex_path) {
        Ok(img) => img.to_rgba8(),
        Err(_) => image::RgbaImage::from_pixel(4, 4, image::Rgba([95, 108, 72, 255])),
    };
    let opaque = spec
        .as_ref()
        .map(|def| glazing::partition(&mut baked, &model, def));
    let mut asset = upload_geo_asset(
        device,
        queue,
        texture_layout,
        sampler,
        spec_id,
        baked,
        roles,
        rgba,
    )?;
    if let Some(opaque) = opaque {
        asset.opaque_count = opaque as u32;
    }
    if let Some(def) = spec.as_ref()
        && let Some(baked_links) = bake_track_links_mesh(
            def,
            model.texture_width.max(1) as f32,
            model.texture_height.max(1) as f32,
        )
    {
        let lv_bytes = bytemuck::cast_slice(&baked_links.vertices);
        let lv_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sector0_track_links_vb"),
            size: lv_bytes.len().max(4) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&lv_buf, 0, lv_bytes);
        let li_bytes = bytemuck::cast_slice(&baked_links.indices);
        let li_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sector0_track_links_ib"),
            size: li_bytes.len().max(4) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&li_buf, 0, li_bytes);
        let index_count = baked_links.indices.len() as u32;
        tracing::info!(
            %spec_id,
            left_links = baked_links.left_count,
            right_links = baked_links.right_count,
            "baked conforming GPU track links"
        );
        asset.track_links = Some(GpuTrackLinks {
            vertex_buffer: lv_buf,
            index_buffer: li_buf,
            index_count,
            baked: baked_links,
        });
    }
    if let Some(def) = spec.as_ref()
        && let Some(baked_tubes) = bake_rocket_tubes_mesh(def, &asset.baked)
    {
        let tubes_key = format!("mlrs_tubes:{spec_id}");
        tracing::info!(
            %spec_id,
            tubes = baked_tubes.tube_count,
            verts = baked_tubes.mesh.vertices.len(),
            "baked per-tube MLRS rocket mesh"
        );
        asset.rocket_tubes = Some(RocketTubesMeta {
            asset_key: tubes_key,
            parent_bone_idx: baked_tubes.parent_bone_idx,
            tube_count: baked_tubes.tube_count,
            slide_dist_m: baked_tubes.slide_dist_m,
        });
        asset.pending_tubes_mesh = Some(baked_tubes.mesh);
    }
    if asset.roles.turret_yaw_bone.is_some() {
        let dt_mats = evaluate_detached_turret_matrices(&asset.baked, &asset.roles);
        asset.detached_turret_bones = Some(dt_mats.iter().map(Mat4::to_cols_array_2d).collect());
    }
    if let Some(id) = spec_id.strip_prefix("weapon:") {
        asset.clips = crate::infantry::anim::load_weapon_animation_set(assets_root, id);
    } else if let Some(kind) = spec_id
        .strip_prefix("item:")
        .and_then(crate::infantry::item_use::Kind::from_id)
    {
        asset.clips = kind.clips(assets_root);
    } else if let Some(id) = spec_id.strip_prefix("medicine:") {
        asset.clips = medicine::load_clips(&dir, id);
    }
    Some(asset)
}

#[allow(clippy::too_many_arguments)]
fn upload_geo_asset(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture_layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    spec_id: &str,
    baked: BakedGeoMesh,
    roles: VehicleBoneRoles,
    rgba: image::RgbaImage,
) -> Option<GpuGeoAsset> {
    if baked.vertices.is_empty() || baked.indices.is_empty() {
        return None;
    }
    let (width, height) = rgba.dimensions();
    // Upload as Rgba8Unorm (sRGB byte values directly) to match mcrs G-buffer targets[0] sRGB space.
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sector0_geo_texture"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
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
        rgba.as_raw(),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * width.max(1)),
            rows_per_image: Some(height.max(1)),
        },
        wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
    );
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let texture_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_geo_tex_bg"),
        layout: texture_layout,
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
    });

    let v_bytes = bytemuck::cast_slice(&baked.vertices);
    let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_geo_vb"),
        size: v_bytes.len() as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&vertex_buffer, 0, v_bytes);

    let i_bytes = bytemuck::cast_slice(&baked.indices);
    let index_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_geo_ib"),
        size: i_bytes.len() as u64,
        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&index_buffer, 0, i_bytes);

    tracing::info!(
        %spec_id,
        verts = baked.vertices.len(),
        tris = baked.indices.len() / 3,
        bones = baked.bones.len(),
        "baked .geo.json model into unified GpuGeoRegistry"
    );

    let bounding_radius_m = baked
        .vertices
        .iter()
        .map(|v| Vec3::from_array(v.pos).length())
        .fold(2.5_f32, f32::max)
        + 2.0;

    Some(GpuGeoAsset {
        clips: Default::default(),
        rear: baked.vertices.iter().map(|v| v.pos[2]).fold(0., f32::max),
        span: baked.vertices.iter().map(|v| v.pos[2]).fold(0., f32::max)
            - baked.vertices.iter().map(|v| v.pos[2]).fold(0., f32::min),
        bounding_radius_m,
        vertex_buffer,
        index_buffer,
        index_count: baked.indices.len() as u32,
        opaque_count: baked.indices.len() as u32,
        texture_bind_group,
        baked,
        roles,
        track_links: None,
        rocket_tubes: None,
        pending_tubes_mesh: None,
        detached_turret_bones: None,
        range10: None,
    })
}

fn prepare_geo_gpu_buffers(
    mut commands: Commands,
    extracted: Res<ExtractedGeoFrame>,
    frame_view: Option<Res<FrameView>>,
    (env, sky): (
        Option<Res<super::hdr_lighting::ExtractedHdrEnv>>,
        Option<Res<ExtractedSky>>,
    ),
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    registry_opt: Option<ResMut<GpuGeoRegistry>>,
    pipes_opt: Option<Res<GeoGBufferPipelines>>,
) {
    let wgpu_dev = device.wgpu_device();
    if registry_opt.is_none() {
        let (reg, pipes) = create_geo_registry(wgpu_dev);
        commands.insert_resource(reg);
        commands.insert_resource(pipes);
        return;
    }
    let Some(mut reg) = registry_opt else {
        return;
    };
    let Some(frame_view) = frame_view else {
        extracted.sockets.replace(Default::default());
        reg.batches.clear();
        return;
    };

    let wgpu_queue: &wgpu::Queue = &queue;
    let active_skins: HashSet<&str> = extracted
        .peers
        .iter()
        .map(|p| p.skin.key.as_str())
        .collect();
    reg.assets
        .retain(|key, _| !key.starts_with("skin:") || active_skins.contains(key.as_str()));
    for peer in &extracted.peers {
        peer.preload(&mut reg, wgpu_dev, wgpu_queue, &extracted.assets_root);
    }
    for spec_id in extracted
        .vehicles
        .iter()
        .map(|e| e.record.spec_id.as_str())
        .chain(
            extracted
                .detached_turrets
                .iter()
                .map(|t| t.record.spec_id.as_str()),
        )
        .chain(extracted.projectiles.iter().map(|p| p.spec_id))
        .chain(extracted.xray_target_spec_id.as_deref())
        .chain(
            extracted
                .swallow_toy
                .is_some()
                .then_some(swallow::demo::TOY_SPEC_ID),
        )
    {
        if !reg.assets.contains_key(spec_id) {
            let mut loaded = load_geo_asset(
                wgpu_dev,
                wgpu_queue,
                &reg.texture_layout,
                &reg.sampler,
                &extracted.assets_root,
                spec_id,
            );
            let pending_tubes = loaded.as_mut().and_then(|a| {
                Some((
                    a.rocket_tubes.as_ref()?.asset_key.clone(),
                    a.pending_tubes_mesh.take()?,
                ))
            });
            reg.assets.insert(spec_id.to_owned(), loaded);
            if let Some((tubes_key, tubes_mesh)) = pending_tubes
                && !reg.assets.contains_key(&tubes_key)
            {
                let tubes_asset = upload_geo_asset(
                    wgpu_dev,
                    wgpu_queue,
                    &reg.texture_layout,
                    &reg.sampler,
                    &tubes_key,
                    tubes_mesh,
                    VehicleBoneRoles::default(),
                    rocket_tubes_palette_rgba(),
                );
                reg.assets.insert(tubes_key, tubes_asset);
            }
        }
    }

    let clip_from_rel = Mat4::from_cols_array(&frame_view.clip_from_relative.to_cols_array());
    let prev_clip = reg.prev_clip_from_rel.unwrap_or(clip_from_rel);
    let day = sky.as_deref().map_or(1., |sky| {
        super::atmosphere::field_daylight(sky.uniform.angles[0], sky.uniform.sky_light[3])
    });
    let frame_u = GeoFrameUniforms {
        clip_from_relative: clip_from_rel.to_cols_array_2d(),
        prev_clip_from_relative: prev_clip.to_cols_array_2d(),
        sun_dir: super::shadow_pass::compute_sky_light_dir(sky.as_deref())
            .extend(env.as_ref().map_or(0., |e| e.cab_rain()))
            .to_array(),
        eye_day: [
            frame_view.camera_offset.x,
            frame_view.camera_offset.y,
            frame_view.camera_offset.z,
            day,
        ],
        cab: env.as_ref().map_or([0; 4], |e| e.cab_frame()),
    };
    wgpu_queue.write_buffer(&reg.frame_buffer, 0, bytemuck::bytes_of(&frame_u));
    reg.clip_from_rel = clip_from_rel;
    reg.prev_clip_from_rel = Some(clip_from_rel);

    let cam_sec = [
        frame_view.camera_section.x,
        frame_view.camera_section.y,
        frame_view.camera_section.z,
    ];
    if let Some(prev_sec) = reg.prev_camera_section
        && prev_sec != cam_sec
    {
        let shift = Vec3::new(
            ((prev_sec[0] - cam_sec[0]) * 16) as f32,
            ((prev_sec[1] - cam_sec[1]) * 16) as f32,
            ((prev_sec[2] - cam_sec[2]) * 16) as f32,
        );
        if shift.length_squared() > 256.0 * 256.0 {
            reg.prev_hulls.clear();
        } else {
            for prev_mat in reg.prev_hulls.values_mut() {
                prev_mat.w_axis.x += shift.x;
                prev_mat.w_axis.y += shift.y;
                prev_mat.w_axis.z += shift.z;
            }
        }
    }
    reg.prev_camera_section = Some(cam_sec);
    let (mut instances, mut bones_flat, mut batches) = pack_animated_with_lookup(
        &extracted.vehicles,
        |spec_id| {
            reg.assets.get(spec_id)?.as_ref().map(|a| {
                (
                    &a.baked,
                    &a.roles,
                    a.track_links.as_ref().map(|tl| &tl.baked),
                    a.rocket_tubes.as_ref(),
                    a.bounding_radius_m,
                )
            })
        },
        &reg.prev_hulls,
        cam_sec,
        &extracted.aircraft,
        &extracted.wheels,
        &extracted.launcher_poses,
        &extracted.uav_visuals,
        &extracted.ew_mounts,
    );
    let veh_batch_end = batches.len();

    // Append blown-off detached turrets using cached rest-recentered turret bones.
    for td_entry in &extracted.detached_turrets {
        let Some(Some(asset)) = reg.assets.get(&td_entry.record.spec_id) else {
            continue;
        };
        let bone_offset = bones_flat.len() as u32;
        if let Some(cached) = asset.detached_turret_bones.as_ref()
            && !cached.is_empty()
        {
            bones_flat.extend_from_slice(cached);
        } else {
            let bone_mats = evaluate_detached_turret_matrices(&asset.baked, &asset.roles);
            if bone_mats.is_empty() {
                bones_flat.push(Mat4::IDENTITY.to_cols_array_2d());
            } else {
                for m in &bone_mats {
                    bones_flat.push(m.to_cols_array_2d());
                }
            }
        }
        let st = td_entry.record.state;
        let rel_pos = Vec3::new(
            (st.pos.x - f64::from(cam_sec[0]) * 16.0) as f32,
            (st.pos.y - f64::from(cam_sec[1]) * 16.0) as f32,
            (st.pos.z - f64::from(cam_sec[2]) * 16.0) as f32,
        );
        let rot = st.rotation();
        let hull_mat = Mat4::from_rotation_translation(rot, rel_pos);
        let inst_idx = instances.len() as u32;
        instances.push(GeoInstanceGpu {
            hull_from_model: hull_mat.to_cols_array_2d(),
            prev_hull_from_model: hull_mat.to_cols_array_2d(),
            hull_normal_mat: Mat4::from_quat(rot).to_cols_array_2d(),
            meta: [
                bone_offset,
                td_entry.record.destroyed_deco_mask as u32,
                (td_entry.record.destroyed_deco_mask >> 32) as u32,
                td_entry.record.vehicle_id.wrapping_add(100_000),
            ],
            light_heat: [
                td_entry.block_light_240.clamp(0.0, 240.0),
                td_entry.sky_light_240.clamp(0.0, 240.0),
                0.35,
                1.0,
            ],
        });
        batches.push(GeoDrawBatch {
            spec_id: td_entry.record.spec_id.clone(),
            instance_index: inst_idx,
            caster_id: td_entry.record.vehicle_id.wrapping_add(100_000),
            is_track_links: false,
            cull_sphere: [rel_pos.x, rel_pos.y + 0.5, rel_pos.z, 4.5],
        });
    }

    let first_peer = instances.len();
    let mut fx = HashMap::new();
    if let Some((id, origins)) = extracted.local_fx {
        fx.insert(id, origins);
    }
    for peer in &extracted.peers {
        let gear_flags = extracted
            .peer_gear_flags
            .get(&peer.entity)
            .copied()
            .unwrap_or(0);
        if let Some(origins) = peer.append(
            &reg,
            cam_sec,
            gear_flags,
            &mut instances,
            &mut bones_flat,
            &mut batches,
        ) {
            fx.insert(peer.entity, origins);
        }
    }
    if let Some(probe) = &extracted.probe {
        probe.record(
            &extracted.peers,
            instances.get(first_peer..).unwrap_or_default(),
            &bones_flat,
            clip_from_rel,
            cam_sec,
            &extracted.probe_info,
        );
    }
    if let Some(toy) = extracted.swallow_toy
        && let Some(Some(asset)) = reg.assets.get(swallow::demo::TOY_SPEC_ID)
    {
        let origin_rel = Vec3::new(
            (toy.scene_origin.x - f64::from(cam_sec[0]) * 16.0) as f32,
            (toy.scene_origin.y - f64::from(cam_sec[1]) * 16.0) as f32,
            (toy.scene_origin.z - f64::from(cam_sec[2]) * 16.0) as f32,
        );
        let scene_rot = glam::Quat::from_rotation_y(toy.scene_yaw);
        let scene_basis = Mat4::from_rotation_translation(scene_rot, origin_rel);
        let model = scene_basis * toy.toy_local;
        let world_rot = (scene_rot * glam::Quat::from_mat4(&toy.toy_local)).normalize();
        let prev = reg
            .prev_hulls
            .get(&swallow::demo::TOY_CASTER_ID)
            .copied()
            .unwrap_or(model);
        let bone_offset = bones_flat.len() as u32;
        let bone_count = asset.baked.bones.len().max(1);
        bones_flat.resize(
            bones_flat.len() + bone_count,
            Mat4::IDENTITY.to_cols_array_2d(),
        );
        let inst_idx = instances.len() as u32;
        let rel_p = model.w_axis.truncate();
        instances.push(GeoInstanceGpu {
            hull_from_model: model.to_cols_array_2d(),
            prev_hull_from_model: prev.to_cols_array_2d(),
            hull_normal_mat: Mat4::from_quat(world_rot).to_cols_array_2d(),
            meta: [bone_offset, 0, 0, swallow::demo::TOY_CASTER_ID],
            light_heat: [
                toy.light[0].clamp(0.0, 240.0),
                toy.light[1].clamp(0.0, 240.0),
                0.45,
                0.0,
            ],
        });
        batches.push(GeoDrawBatch {
            spec_id: swallow::demo::TOY_SPEC_ID.to_owned(),
            instance_index: inst_idx,
            caster_id: swallow::demo::TOY_CASTER_ID,
            is_track_links: false,
            cull_sphere: [rel_p.x, rel_p.y, rel_p.z, 2.0],
        });
    }
    // Render active 3D rockets & heavy shells in flight oriented along live velocity with axial spin.
    for proj in &extracted.projectiles {
        let Some(Some(asset)) = reg.assets.get(proj.spec_id) else {
            continue;
        };
        let rel_pos = Vec3::new(
            (proj.pos[0] - f64::from(cam_sec[0]) * 16.0) as f32,
            (proj.pos[1] - f64::from(cam_sec[1]) * 16.0) as f32,
            (proj.pos[2] - f64::from(cam_sec[2]) * 16.0) as f32,
        );
        if !rel_pos.is_finite() {
            continue;
        }
        let prev_rel = Vec3::new(
            (proj.prev_pos[0] - f64::from(cam_sec[0]) * 16.0) as f32,
            (proj.prev_pos[1] - f64::from(cam_sec[1]) * 16.0) as f32,
            (proj.prev_pos[2] - f64::from(cam_sec[2]) * 16.0) as f32,
        );
        let spin_angle = (proj.age_s * proj.spin_rad_s).rem_euclid(std::f32::consts::TAU);
        let rot = projectile_orientation(Vec3::from_array(proj.vel), spin_angle);
        let scale = proj.render_scale;
        let model = Mat4::from_scale_rotation_translation(Vec3::splat(scale), rot, rel_pos);
        let caster_id = 0x5C00_0000 | (proj.projectile_id & 0x03FF_FFFF);
        let prev_model = reg.prev_hulls.get(&caster_id).copied().unwrap_or_else(|| {
            let p = if prev_rel.is_finite() {
                prev_rel
            } else {
                rel_pos
            };
            Mat4::from_scale_rotation_translation(Vec3::splat(scale), rot, p)
        });
        let bone_offset = bones_flat.len() as u32;
        let bone_count = asset.baked.bones.len().max(1);
        bones_flat.resize(
            bones_flat.len() + bone_count,
            Mat4::IDENTITY.to_cols_array_2d(),
        );
        let heat_scale = projectile_flir_heat_scale(proj.motor_burn_s, proj.age_s);
        let inst_idx = instances.len() as u32;
        instances.push(GeoInstanceGpu {
            hull_from_model: model.to_cols_array_2d(),
            prev_hull_from_model: prev_model.to_cols_array_2d(),
            hull_normal_mat: Mat4::from_quat(rot).to_cols_array_2d(),
            meta: [bone_offset, 0, 0, caster_id],
            light_heat: [
                proj.block_light_240.clamp(0.0, 240.0),
                proj.sky_light_240.clamp(0.0, 240.0),
                heat_scale,
                0.0,
            ],
        });
        let radius = (asset.bounding_radius_m * scale).max(2.0);
        batches.push(GeoDrawBatch {
            spec_id: proj.spec_id.to_owned(),
            instance_index: inst_idx,
            caster_id,
            is_track_links: false,
            cull_sphere: [rel_pos.x, rel_pos.y, rel_pos.z, radius],
        });
    }
    extracted.sockets.replace(fx);
    // Update previous hull cache directly from packed instances (zero duplicate hull matrix math).
    reg.prev_hulls.clear();
    for instance in instances.iter().skip(first_peer) {
        reg.prev_hulls.insert(
            instance.meta[3],
            Mat4::from_cols_array_2d(&instance.hull_from_model),
        );
    }
    for batch in batches.iter().take(veh_batch_end) {
        if !batch.is_track_links
            && let Some(inst) = instances.get(batch.instance_index as usize)
        {
            reg.prev_hulls.insert(
                batch.caster_id,
                Mat4::from_cols_array_2d(&inst.hull_from_model),
            );
        }
    }

    let mut reallocated = false;
    if instances.len() > reg.instance_cap {
        let new_cap = instances.len().next_power_of_two();
        reg.instances_buffer = wgpu_dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sector0_geo_instances_ssbo"),
            size: (new_cap * std::mem::size_of::<GeoInstanceGpu>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        reg.instance_cap = new_cap;
        reallocated = true;
    }
    if bones_flat.len() > reg.bone_cap {
        let new_cap = bones_flat.len().next_power_of_two();
        reg.bones_buffer = wgpu_dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sector0_geo_bones_ssbo"),
            size: (new_cap * std::mem::size_of::<[[f32; 4]; 4]>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        reg.bone_cap = new_cap;
        reallocated = true;
    }
    if reallocated {
        reg.buffer_generation = reg.buffer_generation.wrapping_add(1);
    }
    if let Some(pipes) = pipes_opt.as_deref()
        && reg
            .frame_bg
            .as_ref()
            .is_none_or(|(g, _)| *g != reg.buffer_generation)
    {
        let bg = frame_binding(wgpu_dev, pipes, &reg);
        let bg_gen = reg.buffer_generation;
        reg.frame_bg = Some((bg_gen, bg));
    }

    if !instances.is_empty() {
        wgpu_queue.write_buffer(&reg.instances_buffer, 0, bytemuck::cast_slice(&instances));
    }
    if !bones_flat.is_empty() {
        wgpu_queue.write_buffer(&reg.bones_buffer, 0, bytemuck::cast_slice(&bones_flat));
    }
    reg.batches = batches;
}

fn frame_binding(
    device: &wgpu::Device,
    pipes: &GeoGBufferPipelines,
    reg: &GpuGeoRegistry,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_geo_frame_bg"),
        layout: &pipes.frame_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: reg.frame_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: reg.instances_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: reg.bones_buffer.as_entire_binding(),
            },
        ],
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_geo_gbuffer(
    mut commands: Commands,
    view: ViewQuery<&ViewDepthStencilTexture>,
    extracted: Res<ExtractedGeoFrame>,
    frame: Option<Res<DeferredFrame>>,
    env: Option<Res<super::hdr_lighting::ExtractedHdrEnv>>,
    registry: Option<Res<GpuGeoRegistry>>,
    pipes: Option<Res<GeoGBufferPipelines>>,
    heat_opt: Option<ResMut<EntityHeatTarget>>,
    device: Res<RenderDevice>,
    mut details: super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    let depth = view.into_inner();
    let size = UVec2::new(depth.texture().width(), depth.texture().height());
    let wgpu_dev = device.wgpu_device();

    if heat_opt.is_none() {
        commands.insert_resource(EntityHeatTarget::create(wgpu_dev, size));
        return;
    }
    let Some(mut heat) = heat_opt else {
        return;
    };
    heat.ensure_size(wgpu_dev, size);

    if !extracted.config.resolve().use_hdr_pipeline {
        return;
    }
    let (Some(frame), Some(reg), Some(pipes)) = (frame, registry, pipes) else {
        return;
    };

    // Always clear EntityHeatTarget to 0.0 so FLIR never reads stale heat from prior frames.
    let color_attachments = [
        Some(wgpu::RenderPassColorAttachment {
            view: &frame.targets[0],
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        }),
        Some(wgpu::RenderPassColorAttachment {
            view: &frame.targets[1],
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        }),
        Some(wgpu::RenderPassColorAttachment {
            view: &frame.targets[2],
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        }),
        Some(wgpu::RenderPassColorAttachment {
            view: &heat.view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        }),
    ];

    let fallback_bg;
    let frame_bg = match reg.frame_bg.as_ref() {
        Some((g, bg)) if *g == reg.buffer_generation => bg,
        _ => {
            fallback_bg = frame_binding(wgpu_dev, &pipes, &reg);
            &fallback_bg
        }
    };

    let gpu_time = details.begin(wgpu_dev, "geometry");
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_geo_gbuffer_pass"),
            color_attachments: &color_attachments,
            depth_stencil_attachment: Some(depth.get_attachment(wgpu::StoreOp::Store)),
            timestamp_writes: gpu_time.as_ref().map(|sample| sample.writes()),
            occlusion_query_set: None,
            multiview_mask: None,
        });

    if reg.batches.is_empty() {
        drop(pass);
        if let Some(sample) = gpu_time {
            sample.finish(ctx.command_encoder());
        }
        return;
    }

    let cab_id = env.as_ref().and_then(|env| env.cab_vehicle());
    pass.set_pipeline(&pipes.gbuffer_pipeline);
    pass.set_bind_group(0, frame_bg, &[]);
    for batch in &reg.batches {
        if batch.caster_id >> 24 == 0x80 || extracted.hidden_1p_vehicle_id == Some(batch.caster_id)
        {
            continue;
        }
        if !sphere_in_frustum(&reg.clip_from_rel, batch.cull_sphere, true) {
            continue;
        }
        let Some(Some(asset)) = reg.assets.get(&batch.spec_id) else {
            continue;
        };
        pass.set_bind_group(1, &asset.texture_bind_group, &[]);
        if batch.is_track_links {
            let Some(tl) = asset.track_links.as_ref() else {
                continue;
            };
            pass.set_vertex_buffer(0, tl.vertex_buffer.slice(..));
            pass.set_index_buffer(tl.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(
                0..tl.index_count,
                0,
                batch.instance_index..(batch.instance_index + 1),
            );
        } else {
            pass.set_vertex_buffer(0, asset.vertex_buffer.slice(..));
            pass.set_index_buffer(asset.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            let count = if cab_id == Some(batch.caster_id) {
                asset.opaque_count
            } else {
                asset.index_count
            };
            pass.draw_indexed(
                0..count,
                0,
                batch.instance_index..(batch.instance_index + 1),
            );
        }
    }
    drop(pass);
    if let Some(sample) = gpu_time {
        sample.finish(ctx.command_encoder());
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_geo_forward_off(
    view: ViewQuery<&ViewTarget>,
    extracted: Res<ExtractedGeoFrame>,
    depth_copy: Option<Res<Sector0DepthCopy>>,
    registry: Option<Res<GpuGeoRegistry>>,
    pipes_opt: Option<ResMut<GeoGBufferPipelines>>,
    device: Res<RenderDevice>,
    mut details: super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    if extracted.config.resolve().use_hdr_pipeline {
        return;
    }
    let (Some(depth_copy), Some(reg), Some(mut pipes)) = (depth_copy, registry, pipes_opt) else {
        return;
    };
    if reg.batches.is_empty() {
        return;
    }
    let target = view.into_inner();
    let format = target.main_texture_format();
    let wgpu_dev = device.wgpu_device();
    ensure_forward_pipeline(wgpu_dev, &mut pipes, &reg.texture_layout, format);
    let Some((_, pipeline)) = pipes.forward_pipeline.as_ref() else {
        return;
    };

    let fallback_bg;
    let frame_bg = match reg.frame_bg.as_ref() {
        Some((g, bg)) if *g == reg.buffer_generation => bg,
        _ => {
            fallback_bg = frame_binding(wgpu_dev, &pipes, &reg);
            &fallback_bg
        }
    };

    let gpu_time = details.begin(wgpu_dev, "geometry_forward");
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_geo_forward_off_pass"),
            color_attachments: &[Some(target.get_color_attachment())],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_copy.view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: gpu_time.as_ref().map(|sample| sample.writes()),
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, frame_bg, &[]);
    for batch in &reg.batches {
        if batch.caster_id >> 24 == 0x80 || extracted.hidden_1p_vehicle_id == Some(batch.caster_id)
        {
            continue;
        }
        if !sphere_in_frustum(&reg.clip_from_rel, batch.cull_sphere, true) {
            continue;
        }
        let Some(Some(asset)) = reg.assets.get(&batch.spec_id) else {
            continue;
        };
        pass.set_bind_group(1, &asset.texture_bind_group, &[]);
        if batch.is_track_links {
            let Some(tl) = asset.track_links.as_ref() else {
                continue;
            };
            pass.set_vertex_buffer(0, tl.vertex_buffer.slice(..));
            pass.set_index_buffer(tl.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(
                0..tl.index_count,
                0,
                batch.instance_index..(batch.instance_index + 1),
            );
        } else {
            pass.set_vertex_buffer(0, asset.vertex_buffer.slice(..));
            pass.set_index_buffer(asset.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(
                0..asset.index_count,
                0,
                batch.instance_index..(batch.instance_index + 1),
            );
        }
    }
    drop(pass);
    if let Some(sample) = gpu_time {
        sample.finish(ctx.command_encoder());
    }
}

// Keep wearable geometry in the same units as Java GearAssetRegistry.
const GEAR_UPM: f32 = 32.;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo_mesh::{bake_geo_model, classify_bone_thermal_heat};

    #[test]
    fn wearable_gear_matches_java_scale_and_clears_the_skin() {
        let root = crate::vehicle::catalog::default_assets_root();
        for id in [
            "helmet_6b47",
            "helmet_opscore_fast",
            "vest_6b45",
            "vest_jpc_avs",
        ] {
            let path = root.join("gear").join(id).join(format!("{id}.geo.json"));
            let geo =
                sector0_data::geo::parse_geo_json(&std::fs::read_to_string(path).unwrap()).unwrap();
            let baked = bake_geo_model(&geo, GEAR_UPM);
            let half_width = baked
                .vertices
                .iter()
                .map(|v| v.pos[0].abs())
                .fold(0., f32::max);
            assert!(half_width > 0.26 && half_width < 0.33, "{id} {half_width}");
            let height = baked.vertices.iter().map(|v| v.pos[1]).fold(0., f32::max);
            let min = if id.starts_with("helmet") {
                0.54
            } else {
                0.775
            };
            assert!(height > min, "{id} height {height}");
        }
        assert_eq!(GEAR_UPM, 32.);
    }

    #[test]
    fn test_octahedral_roundtrip_matches_mcrs_precision() {
        let samples = [
            Vec3::X,
            Vec3::NEG_X,
            Vec3::Y,
            Vec3::NEG_Y,
            Vec3::Z,
            Vec3::NEG_Z,
            Vec3::new(0.3, 0.7, -0.6).normalize(),
            Vec3::new(-0.5, -0.5, -0.7).normalize(),
        ];
        for n in samples {
            let enc = octahedral_encode_cpu(n);
            let dec = octahedral_decode_cpu(enc);
            assert!(
                (dec - n).length() < 1e-3,
                "octahedral roundtrip failed for {n:?}: got {dec:?}"
            );
        }
    }

    #[test]
    fn test_classify_bone_thermal_heat_marks_engine_and_barrel_hot() {
        assert!(classify_bone_thermal_heat("engine_deck_louver") >= 0.85);
        assert!(classify_bone_thermal_heat("gun_mantlet") >= 0.85);
        assert!(classify_bone_thermal_heat("main_barrel") >= 0.85);
        let hull = classify_bone_thermal_heat("hull_front");
        assert!((0.45..=0.75).contains(&hull));
    }

    #[test]
    fn test_bone_palette_packing_handles_multiple_vehicles_and_caps_safely() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..");
        let geo_raw = std::fs::read_to_string(
            root.join("assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.geo.json"),
        )
        .expect("read geo");
        let model = sector0_data::geo::parse_geo_json(&geo_raw).expect("parse geo");
        let baked = bake_geo_model(&model, 16.0);
        let roles = resolve_vehicle_bone_roles(&baked, None);
        let mut meshes = HashMap::new();
        meshes.insert("m1a2_sepv3_abrams".to_owned(), (&baked, &roles));

        let mk = |id: u32, z: f64| {
            (
                ClientVehicleRecord {
                    vehicle_id: id,
                    spec_id: "m1a2_sepv3_abrams".to_owned(),
                    pos: [0.0, -60.0, z],
                    turret_yaw_rad: 0.2 * id as f32,
                    last_tick: 1,
                    ..ClientVehicleRecord::default()
                },
                0.0,
                240.0,
            )
        };
        let vehicles = vec![mk(1, 8.0), mk(2, -40.0), mk(3, -80.0)];
        let (insts, bones, batches) =
            pack_vehicle_instances(&vehicles, &meshes, &HashMap::new(), [0, -4, 0]);
        assert_eq!(insts.len(), 3);
        assert_eq!(batches.len(), 3);
        assert_eq!(bones.len(), 3 * baked.bones.len());
        assert_eq!(insts[0].meta[0], 0);
        assert_eq!(insts[1].meta[0], baked.bones.len() as u32);
        assert_eq!(insts[2].meta[0], (2 * baked.bones.len()) as u32);
        for m in &bones {
            for col in m {
                assert!(col.iter().all(|v| v.is_finite()));
            }
        }
    }

    #[test]
    fn demo_swallow_glider_parses_and_bakes_at_32_upm_with_five_bones() {
        let root = crate::vehicle::catalog::default_assets_root();
        let path = root.join("demo/swallow/swallow.geo.json");
        let geo_raw = std::fs::read_to_string(&path).expect("read swallow.geo.json");
        let model = sector0_data::geo::parse_geo_json(&geo_raw).expect("parse swallow.geo.json");
        let baked = bake_geo_model(&model, 32.0);
        assert_eq!(baked.bones.len(), 5);
        assert!(!baked.vertices.is_empty());
        assert!(!baked.indices.is_empty());
        assert!(baked.vertices.iter().all(|v| {
            v.pos.iter().all(|c| c.is_finite()) && v.normal.iter().all(|c| c.is_finite())
        }));
        let half_span = baked
            .vertices
            .iter()
            .map(|v| v.pos[0].abs())
            .fold(0.0_f32, f32::max);
        // 32 u/block wingspan is ~0.9-1.1m (half-span ~0.45-0.55m), never 2x oversized at 16 u/block.
        assert!(
            (0.35..=0.65).contains(&half_span),
            "unexpected swallow half-span at 32 upm: {half_span}m"
        );
    }

    #[test]
    fn sphere_in_frustum_handles_reverse_z_infinite_perspective_and_ortho_shadows() {
        let proj = Mat4::perspective_infinite_reverse_rh(60.0_f32.to_radians(), 16.0 / 9.0, 0.1);
        let view = Mat4::look_at_rh(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
        let vp = proj * view;
        assert!(sphere_in_frustum(&vp, [0.0, 0.0, -25.0, 4.0], true));
        assert!(!sphere_in_frustum(&vp, [0.0, 0.0, 25.0, 4.0], true));
        assert!(!sphere_in_frustum(&vp, [80.0, 0.0, -25.0, 4.0], true));
        // Shadow ortho tile: caster laterally outside fails, caster ahead of near plane passes when check_near_z=false.
        let ortho = Mat4::orthographic_rh(-20.0, 20.0, -20.0, 20.0, 0.0, 100.0);
        assert!(sphere_in_frustum(&ortho, [0.0, 0.0, -50.0, 4.0], false));
        assert!(sphere_in_frustum(&ortho, [0.0, 0.0, 15.0, 4.0], false));
        assert!(!sphere_in_frustum(&ortho, [45.0, 0.0, -50.0, 4.0], false));
    }

    #[test]
    fn launcher_anim_state_machine_handles_deploy_reload_firing_dedup_and_just_armed_bit() {
        let mk = |state: u8, reload_progress: f32, yaw_rad: f32| UavLauncherStateMsg {
            launcher_id: 7,
            team_id: 1,
            spec_id: "lancet_3_catapult".to_owned(),
            pos: [0.0, 64.0, 0.0],
            yaw_rad,
            state,
            reload_progress,
            reserve_drones: 2,
        };
        // Initial deploy (state == 2, never empty): child must NOT emit during deploy.
        let mut anim = ClientLauncherAnim::new(&mk(2, 0.0, 0.0));
        assert!(!anim.has_ever_been_empty);
        anim.advance(&mk(2, 0.5, 0.0), 0.1);
        assert!(!should_emit_launcher_child(2, &anim, false));
        assert!(anim.deploy_t > 0.2);

        // Transitions to Empty -> marks has_ever_been_empty; no child drone.
        anim.advance(&mk(3, 0.0, 0.0), 0.05);
        assert!(anim.has_ever_been_empty);
        assert!(!should_emit_launcher_child(3, &anim, false));

        // Reload starts -> child hidden below 0.20, visible at >= 0.20.
        anim.advance(&mk(2, 0.10, 0.0), 0.05);
        assert!(!should_emit_launcher_child(2, &anim, false));
        anim.advance(&mk(2, 0.65, 0.0), 0.10);
        anim.advance(&mk(2, 0.65, 0.0), 0.10);
        assert!(should_emit_launcher_child(2, &anim, false));

        // Armed after Reload -> resets just_armed_t for BIT wiggle and emits child.
        anim.advance(&mk(0, 1.0, 0.5), 0.05);
        assert!(anim.just_armed_t < 0.2);
        assert!(should_emit_launcher_child(0, &anim, false));

        // Firing -> resets firing_t and deduplicates when live UAV with matching owner_launcher_id exists.
        anim.advance(&mk(1, 0.0, 0.5), 0.02);
        assert!(anim.firing_t < 0.1);
        assert!(should_emit_launcher_child(1, &anim, false));
        assert!(!should_emit_launcher_child(1, &anim, true));
        assert_eq!(launcher_child_uav_spec("shahed_launcher_rail"), Some("uav:shahed_136"));
        assert_eq!(launcher_child_uav_spec("lancet_3_catapult"), Some("uav:lancet_3"));
    }

    #[test]
    fn projectile_models_load_at_exact_upm_and_orient_spin_and_heat_cleanly() {
        let root = crate::vehicle::catalog::default_assets_root();
        let specs = [
            ("ordnance:rocket_122_grad", "rocket_122_grad", 16.0, 2.5..=3.2),
            ("ordnance:rocket_227_gmlrs", "rocket_227_gmlrs", 16.05, 3.6..=4.3),
            ("ordnance:artillery_155_he", "artillery_155_he", 29.0, 0.75..=1.10),
            ("ordnance:apfsds_120_125", "apfsds_120_125", 28.2, 0.70..=1.00),
            ("ordnance:heat_he_120_125", "heat_he_120_125", 30.1, 0.65..=0.90),
        ];
        for (spec_id, stem, expected_upm, len_range) in specs {
            assert_eq!(projectile_upm_for_spec(spec_id), Some(expected_upm));
            let geo_path = root.join("ordnance").join(stem).join(format!("{stem}.geo.json"));
            let raw = std::fs::read_to_string(&geo_path).expect("read projectile geo");
            let model = sector0_data::geo::parse_geo_json(&raw).expect("parse projectile geo");
            let baked = bake_geo_model(&model, expected_upm);
            assert!(!baked.vertices.is_empty());
            assert!(!baked.indices.is_empty());
            let min_z = baked.vertices.iter().map(|v| v.pos[2]).fold(f32::INFINITY, f32::min);
            let max_z = baked.vertices.iter().map(|v| v.pos[2]).fold(f32::NEG_INFINITY, f32::max);
            let len_m = max_z - min_z;
            assert!(
                len_range.contains(&len_m),
                "{spec_id} baked length {len_m}m outside expected {len_range:?}"
            );
        }

        // Resolution & spin defaults.
        assert_eq!(
            resolve_projectile_model(Some("rocket_122_grad"), "9m22u_122_rocket", 122.0, 1.6),
            Some(("ordnance:rocket_122_grad", 12.0))
        );
        assert_eq!(
            resolve_projectile_model(Some("rocket_227_gmlrs"), "m31_227_gmlrs", 227.0, 2.8),
            Some(("ordnance:rocket_227_gmlrs", 8.0))
        );
        assert_eq!(
            resolve_projectile_model(None, "m829a4", 120.0, 0.0),
            Some(("ordnance:apfsds_120_125", 0.0))
        );
        assert_eq!(
            resolve_projectile_model(None, "m830a1", 120.0, 0.0),
            Some(("ordnance:heat_he_120_125", 0.0))
        );
        assert_eq!(resolve_projectile_model(None, "762x51_m80", 7.62, 0.0), None);

        // Velocity alignment keeps -Z nose locked onto velocity across spin angles and steep dives.
        for vel in [
            Vec3::new(0.0, 18.0, -45.0),
            Vec3::new(30.0, -75.0, 22.0),
            Vec3::new(0.0, -90.0, 0.0),
            Vec3::new(0.0, 0.0, 60.0),
        ] {
            let dir = vel.normalize();
            let q0 = projectile_orientation(vel, 0.0);
            let q1 = projectile_orientation(vel, 1.7);
            assert!(((q0 * Vec3::NEG_Z) - dir).length() < 1e-4, "vel={vel:?}");
            assert!(((q1 * Vec3::NEG_Z) - dir).length() < 1e-4, "vel={vel:?}");
            assert!((q0 * Vec3::X - q1 * Vec3::X).length() > 0.5, "axial spin should rotate radial axis");
        }

        // FLIR thermal emission boosts while motor burns.
        assert!(projectile_flir_heat_scale(1.6, 0.4) > projectile_flir_heat_scale(1.6, 2.5));
        assert!(projectile_flir_heat_scale(1.6, 2.5) > projectile_flir_heat_scale(0.0, 0.4));
    }

    #[test]
    fn uav_payload_flag_vog_mapping_fiber_spool_and_heavy_casings_load_cleanly() {
        let root = crate::vehicle::catalog::default_assets_root();

        // VOG drop mapping & payload attached flag.
        assert_eq!(resolve_uav_drop_spec_id("vog"), "ordnance:vog_17_drop");
        assert_eq!(resolve_uav_drop_spec_id("vog_17"), "ordnance:vog_17_drop");
        assert_eq!(resolve_uav_drop_spec_id("vog_17_drop"), "ordnance:vog_17_drop");
        assert_eq!(resolve_uav_drop_spec_id("pg7vl_warhead"), "ordnance:pg7vl_warhead");
        assert_eq!(resolve_uav_drop_spec_id("og7v_warhead"), "ordnance:og7v_warhead");
        assert_eq!(resolve_uav_drop_spec_id("hedp_drop_mun"), "ordnance:hedp_drop_mun");

        assert!(should_render_uav_payload(
            "mavic_3t",
            "vog_17",
            UAV_FLAG_PAYLOAD_ATTACHED
        ));
        assert!(!should_render_uav_payload("mavic_3t", "vog_17", 0));
        assert!(!should_render_uav_payload("fpv_quad_10", "pg7vl", 0));
        assert!(!should_render_uav_payload(
            "mavic_3t",
            "",
            UAV_FLAG_PAYLOAD_ATTACHED
        ));

        assert!(should_render_uav_fiber_spool("fpv_quad_10", UAV_FLAG_FIBER_OPTIC));
        assert!(!should_render_uav_fiber_spool("fpv_quad_10", 0));
        assert!(!should_render_uav_fiber_spool("mavic_3t", UAV_FLAG_FIBER_OPTIC));

        // Heavy 3D casings mapping & asset baking on disk.
        assert_eq!(
            heavy_casing_spec(CasingKind::Artillery152),
            Some("ordnance:casing_152_brass")
        );
        assert_eq!(
            heavy_casing_spec(CasingKind::Tank120Stub),
            Some("ordnance:casing_120_stub")
        );
        assert_eq!(
            heavy_casing_spec(CasingKind::Mg127Brass),
            Some("ordnance:casing_127_brass")
        );
        assert_eq!(heavy_casing_spec(CasingKind::Rifle545), None);

        for (stem, upm) in [
            ("vog_17_drop", UAV_DROP_MUNITION_UPM),
            ("hedp_drop_mun", UAV_DROP_MUNITION_UPM),
            ("pg7vl_warhead", 16.0),
            ("og7v_warhead", 16.0),
            ("fiber_spool_module", 16.0),
            ("casing_152_brass", 35.6),
            ("casing_120_stub", 58.2),
            ("casing_127_brass", 100.0),
        ] {
            let path = root.join("ordnance").join(stem).join(format!("{stem}.geo.json"));
            let raw = std::fs::read_to_string(&path).expect("read ordnance geo");
            let model = sector0_data::geo::parse_geo_json(&raw).expect("parse ordnance geo");
            let baked = bake_geo_model(&model, upm);
            assert!(!baked.vertices.is_empty(), "{stem} must bake non-empty vertices");
            assert!(!baked.indices.is_empty(), "{stem} must bake non-empty indices");
        }
    }

    #[test]
    fn uav_mounted_ordnance_clears_drone_chassis_and_ground_at_real_geo_bounds() {
        let root = crate::vehicle::catalog::default_assets_root();
        let load_baked = |folder: &str, stem: &str, upm: f32| {
            let path = root.join(folder).join(stem).join(format!("{stem}.geo.json"));
            let raw = std::fs::read_to_string(&path).expect("read geo");
            let model = sector0_data::geo::parse_geo_json(&raw).expect("parse geo");
            bake_geo_model(&model, upm)
        };
        let mesh_aabb = |mesh: &BakedGeoMesh, rot: Quat, off: Vec3| -> (Vec3, Vec3) {
            let mut lo = Vec3::splat(f32::INFINITY);
            let mut hi = Vec3::splat(f32::NEG_INFINITY);
            for v in &mesh.vertices {
                let p = rot * Vec3::from_array(v.pos) + off;
                lo = lo.min(p);
                hi = hi.max(p);
            }
            (lo, hi)
        };
        let bone_aabb = |mesh: &BakedGeoMesh, bone_name: &str| -> (Vec3, Vec3) {
            let idx = *mesh.bone_by_name.get(bone_name).expect("bone present") as u32;
            let mut lo = Vec3::splat(f32::INFINITY);
            let mut hi = Vec3::splat(f32::NEG_INFINITY);
            for v in mesh.vertices.iter().filter(|v| v.bone_idx == idx) {
                let p = Vec3::from_array(v.pos);
                lo = lo.min(p);
                hi = hi.max(p);
            }
            (lo, hi)
        };
        let aabb_overlaps = |(a_lo, a_hi): (Vec3, Vec3), (b_lo, b_hi): (Vec3, Vec3)| {
            a_lo.x < b_hi.x
                && b_lo.x < a_hi.x
                && a_lo.y < b_hi.y
                && b_lo.y < a_hi.y
                && a_lo.z < b_hi.z
                && b_lo.z < a_hi.z
        };

        // 1) Mavic 3T + VOG-17 / 40mm HEDP drop munitions at 0.38x workbench scale (42.105 upm).
        let mavic = load_baked("uav", "mavic_3t", 16.0);
        let (mavic_lo, _mavic_hi) = mesh_aabb(&mavic, Quat::IDENTITY, Vec3::ZERO);
        let (_gimbal_lo, gimbal_hi) = bone_aabb(&mavic, "gimbal_pitch");
        for (stem, spec_id, expected_len) in [
            ("vog_17_drop", "ordnance:vog_17_drop", 0.19_f32..=0.22_f32),
            ("hedp_drop_mun", "ordnance:hedp_drop_mun", 0.21_f32..=0.24_f32),
        ] {
            let upm = projectile_upm_for_spec(spec_id).expect("drop munition upm");
            assert!((upm - UAV_DROP_MUNITION_UPM).abs() < 1e-4);
            let ord = load_baked("ordnance", stem, upm);
            let (raw_lo, raw_hi) = mesh_aabb(&ord, Quat::IDENTITY, Vec3::ZERO);
            assert!(
                expected_len.contains(&(raw_hi.y - raw_lo.y)),
                "{stem} height {}m outside {expected_len:?}",
                raw_hi.y - raw_lo.y
            );

            let mount = uav_payload_mount("mavic_3t", spec_id);
            let (pay_lo, pay_hi) = mesh_aabb(&ord, mount.local_rot, mount.local_offset);
            assert!(
                pay_hi.y < mavic_lo.y,
                "{stem} top {}m must stay strictly beneath entire mavic_3t mesh bottom {}m",
                pay_hi.y,
                mavic_lo.y
            );
            assert!(
                pay_lo.z > gimbal_hi.z,
                "{stem} front {}m must clear mavic_3t gimbal_pitch {}m",
                pay_lo.z,
                gimbal_hi.z
            );
            let lift = uav_grounded_lift_m(
                "mavic_3t",
                Some(spec_id),
                false,
                UavFlightPhase::GroundedIdle,
            );
            let grounded_world_bottom = UAV_GROUNDED_BASE_OFFSET_M + lift + pay_lo.y;
            assert!(
                grounded_world_bottom >= 0.0,
                "{stem} grounded world bottom {grounded_world_bottom}m clipped below ground"
            );
            assert_eq!(
                uav_grounded_lift_m(
                    "mavic_3t",
                    Some(spec_id),
                    false,
                    UavFlightPhase::ManualHoverRecon,
                ),
                0.0
            );
        }

        // 2) FPV Quad 10 + PG-7VL / OG-7V warheads at 1:1 (16.0 upm).
        let fpv = load_baked("uav", "fpv_quad_10", 16.0);
        for (stem, spec_id) in [
            ("pg7vl_warhead", "ordnance:pg7vl_warhead"),
            ("og7v_warhead", "ordnance:og7v_warhead"),
        ] {
            assert_eq!(projectile_upm_for_spec(spec_id), Some(16.0));
            let ord = load_baked("ordnance", stem, 16.0);
            let mount = uav_payload_mount("fpv_quad_10", spec_id);
            let pay_aabb = mesh_aabb(&ord, mount.local_rot, mount.local_offset);
            let (pay_lo, pay_hi) = pay_aabb;

            // Zero triangle-AABB overlap with every part of fpv_quad_10 (frame, arms, feet, props).
            for tri in fpv.indices.chunks_exact(3) {
                let mut t_lo = Vec3::splat(f32::INFINITY);
                let mut t_hi = Vec3::splat(f32::NEG_INFINITY);
                for &vi in tri {
                    let p = Vec3::from_array(fpv.vertices[vi as usize].pos);
                    t_lo = t_lo.min(p);
                    t_hi = t_hi.max(p);
                }
                assert!(
                    !aabb_overlaps(pay_aabb, (t_lo, t_hi)),
                    "{stem} AABB {pay_aabb:?} overlapped fpv_quad_10 triangle ({t_lo:?}..{t_hi:?})"
                );
            }
            for bone_name in [
                "fpv_cam",
                "battery",
                "vtx_antenna",
                "rotor_fl",
                "rotor_fr",
                "rotor_rl",
                "rotor_rr",
            ] {
                assert!(
                    !aabb_overlaps(pay_aabb, bone_aabb(&fpv, bone_name)),
                    "{stem} overlapped fpv_quad_10 bone `{bone_name}`"
                );
            }
            let frame_idx = fpv.bone_by_name["frame"] as u32;
            for v in fpv.vertices.iter().filter(|v| v.bone_idx == frame_idx) {
                if v.pos[0].abs() <= 0.25 {
                    assert!(
                        v.pos[1] > pay_hi.y,
                        "{stem} top {}m intruded into fpv_quad_10 belly vertex y={}m",
                        pay_hi.y,
                        v.pos[1]
                    );
                }
            }
            let lift = uav_grounded_lift_m(
                "fpv_quad_10",
                Some(spec_id),
                false,
                UavFlightPhase::GroundedIdle,
            );
            let grounded_world_bottom = UAV_GROUNDED_BASE_OFFSET_M + lift + pay_lo.y;
            assert!(
                grounded_world_bottom >= 0.0,
                "{stem} grounded world bottom {grounded_world_bottom}m clipped below ground"
            );
            assert_eq!(
                uav_grounded_lift_m(
                    "fpv_quad_10",
                    Some(spec_id),
                    false,
                    UavFlightPhase::ManualFpvFlight,
                ),
                0.0
            );
        }

        // 3) SampledVehiclePose preserves exact +90 deg horizontal cradle orientation with zero gimbal drift.
        let mount = uav_payload_mount("mavic_3t", "ordnance:vog_17_drop");
        for (yaw, pitch, roll) in [(0.0_f32, 0.0_f32, 0.0_f32), (1.3, 0.35, -0.4), (-2.4, -0.25, 0.5)]
        {
            let body = Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll).normalize();
            let pay_rot = (body * mount.local_rot).normalize();
            let (py, pp, pr) = pay_rot.to_euler(EulerRot::YXZ);
            let rec = ClientVehicleRecord {
                sampled: SampledVehiclePose {
                    valid: true,
                    hull_rot: pay_rot,
                    yaw_rad: py,
                    pitch_rad: pp,
                    roll_rad: pr,
                    ..SampledVehiclePose::default()
                },
                ..ClientVehicleRecord::default()
            };
            assert!(rec.smooth_hull_quat().dot(pay_rot).abs() > 0.9999);
        }
    }

    #[test]
    fn turret_attached_hit_decals_and_ew_mounts_rotate_with_live_turret_yaw() {
        let root = crate::vehicle::catalog::default_assets_root();
        let catalog = VehicleSpecCatalog::load_from_assets(&root);
        let spec = catalog.get("m1a2_sepv3_abrams").expect("abrams spec");
        let geo = catalog.geo("m1a2_sepv3_abrams").expect("abrams geo");
        let mesh = bake_vehicle_geo_model(geo, Some(spec), spec.units_per_meter);
        let roles = resolve_vehicle_bone_roles(&mesh, Some(spec));

        let mut rec = ClientVehicleRecord {
            vehicle_id: 7,
            spec_id: "m1a2_sepv3_abrams".to_owned(),
            pos: [50.0, 64.0, -30.0],
            prev_pos: [50.0, 64.0, -30.0],
            state_interp_t: 1.0,
            ..ClientVehicleRecord::default()
        };
        let decal_ap = ClientVehicleHitDecal {
            parent_bone: "turret".to_owned(),
            local_pos: [0.0, 32.0, -24.0],
            local_normal: [0.0, 0.0, -1.0],
            shell_style: SHELL_STYLE_KINETIC_AP,
            impact_time_s: 1.0,
        };
        let decal_he = ClientVehicleHitDecal {
            shell_style: SHELL_STYLE_HE_BLAST,
            ..decal_ap.clone()
        };
        let decal_mg = ClientVehicleHitDecal {
            shell_style: SHELL_STYLE_AUTOCANNON_BULLET,
            ..decal_ap.clone()
        };

        let mats0 = evaluate_bone_matrices(&mesh, &roles, &rec);
        let d_ap0 = project_vehicle_hit_decal_entry(
            &mesh,
            &mats0,
            glam::DVec3::from_array(rec.pos),
            rec.smooth_hull_quat(),
            rec.vehicle_id,
            0,
            &decal_ap,
        )
        .expect("ap decal at yaw=0");
        let d_he0 = project_vehicle_hit_decal_entry(
            &mesh,
            &mats0,
            glam::DVec3::from_array(rec.pos),
            rec.smooth_hull_quat(),
            rec.vehicle_id,
            1,
            &decal_he,
        )
        .expect("he decal at yaw=0");
        let d_mg0 = project_vehicle_hit_decal_entry(
            &mesh,
            &mats0,
            glam::DVec3::from_array(rec.pos),
            rec.smooth_hull_quat(),
            rec.vehicle_id,
            2,
            &decal_mg,
        )
        .expect("mg decal at yaw=0");
        assert_eq!(d_ap0.kind, DecalKind::ArmorHitDecal);
        assert_eq!(d_he0.kind, DecalKind::ScorchCrater);
        assert_eq!(d_mg0.kind, DecalKind::BulletHole);
        assert!(d_he0.half_extents[0] > d_ap0.half_extents[0]);
        assert!(d_ap0.half_extents[0] > d_mg0.half_extents[0]);

        // Rotate turret +90 deg: decal normal & world position must swing around turret pivot.
        rec.turret_yaw_rad = std::f32::consts::FRAC_PI_2;
        rec.prev_turret_yaw_rad = std::f32::consts::FRAC_PI_2;
        let mats90 = evaluate_bone_matrices(&mesh, &roles, &rec);
        let d_ap90 = project_vehicle_hit_decal_entry(
            &mesh,
            &mats90,
            glam::DVec3::from_array(rec.pos),
            rec.smooth_hull_quat(),
            rec.vehicle_id,
            0,
            &decal_ap,
        )
        .expect("ap decal at yaw=90");
        assert!((Vec3::from_array(d_ap0.normal) - Vec3::NEG_Z).length() < 1e-3);
        assert!((Vec3::from_array(d_ap90.normal) - Vec3::NEG_X).length() < 1e-3);
        assert!(
            glam::DVec3::from_array(d_ap0.pos_world)
                .distance(glam::DVec3::from_array(d_ap90.pos_world))
                > 1.0
        );

        // Turret-mounted EW jammer also tracks turret yaw & normal smoothly.
        let mount = EwJammerMount {
            vehicle_id: rec.vehicle_id,
            attach_bone: "turret".to_owned(),
            local_pos: [0.0, 38.0, -16.0],
            local_normal: [0.0, 1.0, 0.0],
            fallback_yaw_rad: 0.0,
        };
        let (m0, r0) = compute_ew_mount_transform(
            &mesh,
            &mats0,
            glam::DVec3::from_array(rec.pos),
            rec.smooth_hull_quat(),
            &mount,
            [3, 4, -2],
        )
        .expect("ew mount yaw=0");
        let (m90, r90) = compute_ew_mount_transform(
            &mesh,
            &mats90,
            glam::DVec3::from_array(rec.pos),
            rec.smooth_hull_quat(),
            &mount,
            [3, 4, -2],
        )
        .expect("ew mount yaw=90");
        assert!((r0 * Vec3::Y - Vec3::Y).length() < 1e-3);
        assert!((r90 * Vec3::Y - Vec3::Y).length() < 1e-3);
        assert!((r0 * Vec3::NEG_Z - Vec3::NEG_Z).length() < 1e-3);
        assert!((r90 * Vec3::NEG_Z - Vec3::NEG_X).length() < 1e-3);
        assert!((m0.w_axis.truncate() - m90.w_axis.truncate()).length() > 0.5);
    }
}
