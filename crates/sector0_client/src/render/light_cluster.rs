use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::{ExtractSchedule, MainWorld, Render, RenderApp, RenderSystems};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec3};
use mcrs_minecraft_client_entity::NetworkEntities;
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_entity_render::EntityClock;
use mcrs_minecraft_entity_visual::{Motion as EntityMotion, SyncedData};
use mcrs_minecraft_render::{CameraOrigin, FrameView, WorldPass};

use crate::infantry::state::tactical_mode_from_u8;
use crate::protocol_bridge::Sector0ClientWorldState;
use crate::render::config::{OpticsMode, Sector0RenderConfig};
use crate::render::depth_copy::Sector0DepthCopy;
use crate::vehicle::catalog::VehicleSpecCatalog;
use crate::vehicle::control::mc_look_dir;
use sector0_data::vehicle::VehicleSpec;
use sector0_protocol::messages::{
    FLAG_IR_SPOTLIGHT, LifeStateKind, NPC_AI_EXT_HEALING, NPC_AI_EXT_THROWING_GRENADE,
    NPC_AI_FLAG_CROUCHING, NPC_AI_FLAG_DOWNED, NPC_AI_FLAG_FLASHLIGHT, NpcPosture, RagdollNpcEntry,
};
use sector0_weapons::TacticalMode;

pub const MAX_DYNAMIC_LIGHTS: usize = 256;
pub const TILE_SIZE: u32 = 16;
pub const MAX_LIGHTS_PER_TILE: u32 = 64;
pub const MAX_TRANSIENT_LIGHTS: usize = 40;
pub const TRANSIENT_MERGE_RADIUS_M: f32 = 6.0;
pub const MAX_TRANSIENT_BLAST_RADIUS_M: f32 = 38.0;
const TRANSIENT_DECAY_EXPONENT: f32 = 1.8;
const TRANSIENT_FLASH_PHASE_CUTOFF_S: f32 = 0.28;
const MAX_MERGED_TRANSIENT_INTENSITY: f32 = 48.0;
/// Top-byte tag in `exclude_caster_id` that matches any peer/NPC part tag in `inst.info.w`
/// sharing the same low 24-bit entity key (including bit 23 `0x0080_0000` for NPCs).
pub const PEER_CASTER_EXCLUDE_TAG: u32 = 0xFE00_0000;

#[derive(Clone, Debug)]
pub struct DynamicLightInput {
    pub pos_world: [f64; 3],
    pub radius: f32,
    pub dir: [f32; 3],
    /// `<= -1.5` indicates an omnidirectional point light.
    pub cos_outer: f32,
    pub cos_inner: f32,
    pub color_hdr: [f32; 3],
    pub intensity: f32,
    pub volumetric_strength: f32,
    pub cast_shadow: bool,
    pub exclude_caster_id: u32,
    /// `None` = persistent (until cleared); `Some(s)` = decays over `s` seconds.
    pub ttl_sec: Option<f32>,
    pub initial_ttl: f32,
}

impl DynamicLightInput {
    #[must_use]
    pub fn point(pos_world: [f64; 3], radius: f32, color_hdr: [f32; 3], intensity: f32) -> Self {
        Self {
            pos_world,
            radius,
            dir: [0.0, -1.0, 0.0],
            cos_outer: -2.0,
            cos_inner: -2.0,
            color_hdr,
            intensity,
            volumetric_strength: 0.25,
            cast_shadow: false,
            exclude_caster_id: crate::render::shadow_pass::NO_EXCLUDED_CASTER,
            ttl_sec: None,
            initial_ttl: 0.0,
        }
    }

    #[must_use]
    pub fn is_spotlight(&self) -> bool {
        self.cos_outer > -1.5 && Vec3::from_array(self.dir).normalize_or_zero().length_squared() > 0.5
    }

    #[must_use]
    pub fn is_finite(&self) -> bool {
        self.pos_world.iter().all(|v| v.is_finite())
            && self.radius.is_finite()
            && self.radius > 0.05
            && self.dir.iter().all(|v| v.is_finite())
            && self.cos_outer.is_finite()
            && self.cos_inner.is_finite()
            && self.color_hdr.iter().all(|v| v.is_finite() && *v >= 0.0)
            && self.intensity.is_finite()
            && self.intensity > 0.001
            && self.volumetric_strength.is_finite()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ShadowSpotlightInput {
    pub pos_rel: Vec3,
    pub dir: Vec3,
    pub cos_outer: f32,
    pub range: f32,
    pub intensity: f32,
    pub exclude_caster_id: u32,
    pub light_index: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct DynamicLightGpu {
    pub pos_radius: [f32; 4],
    pub dir_cos_outer: [f32; 4],
    pub color_intensity: [f32; 4],
    /// x = cos_inner, y = shadow_tile_idx (-1.0 if none), z = volumetric_strength, w = flags
    pub extra: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LightCullUniforms {
    view_from_relative: [[f32; 4]; 4],
    relative_from_clip: [[f32; 4]; 4],
    dims: [u32; 4],
    counts: [u32; 4],
}

#[derive(Resource, Default, Debug)]
pub struct Sector0DynamicLights {
    pub test_lights: Vec<DynamicLightInput>,
    pub transient_lights: Vec<DynamicLightInput>,
    pub infantry_flashlight: Option<DynamicLightInput>,
    pub remote_flashlights: Vec<DynamicLightInput>,
    pub force_vehicle_headlights: bool,
    last_camera_world: Option<[f64; 3]>,
}

fn is_warm_transient_point(light: &DynamicLightInput) -> bool {
    !light.is_spotlight() && light.color_hdr[0] >= light.color_hdr[2]
}

/// Extends warm explosion afterglows into a lingering 0.9–1.5 s orange decay
/// while leaving short peak flashes (<= 0.34 s), cool lightning, and already-long TTLs intact.
fn normalize_transient_ttl(light: &DynamicLightInput, ttl_sec: f32) -> f32 {
    let is_warm_glow = !light.is_spotlight()
        && light.color_hdr[0] >= 0.85
        && light.color_hdr[2] <= 0.35
        && light.color_hdr[0] > light.color_hdr[2] * 2.2;
    if is_warm_glow && (0.35..0.90).contains(&ttl_sec) {
        (ttl_sec * 2.2).clamp(0.90, 1.50)
    } else {
        ttl_sec
    }
}

/// Compresses oversized warm blast radii (e.g. 56–72 m Grad/HIMARS rockets) into 26–38 m
/// so MLRS salvos stay within 16x16 light tile capacity while preserving yield hierarchy.
fn cap_transient_blast_radius(light: &DynamicLightInput) -> f32 {
    if !is_warm_transient_point(light) || light.radius <= 26.0 {
        return light.radius;
    }
    let t = ((light.radius - 26.0) / (72.0 - 26.0)).clamp(0.0, 1.0);
    26.0 + t * (MAX_TRANSIENT_BLAST_RADIUS_M - 26.0)
}

fn can_merge_transient(a: &DynamicLightInput, b: &DynamicLightInput) -> bool {
    if a.is_spotlight() || b.is_spotlight() {
        return false;
    }
    // Keep a single blast's crisp short peak flash distinct from its warm lingering afterglow.
    let same_phase = (a.initial_ttl <= TRANSIENT_FLASH_PHASE_CUTOFF_S)
        == (b.initial_ttl <= TRANSIENT_FLASH_PHASE_CUTOFF_S);
    if !same_phase {
        return false;
    }
    let same_hue = (a.color_hdr[2] > a.color_hdr[0]) == (b.color_hdr[2] > b.color_hdr[0]);
    if !same_hue {
        return false;
    }
    let dx = a.pos_world[0] - b.pos_world[0];
    let dy = a.pos_world[1] - b.pos_world[1];
    let dz = a.pos_world[2] - b.pos_world[2];
    let merge_r = f64::from(TRANSIENT_MERGE_RADIUS_M);
    (dx * dx + dy * dy + dz * dz) < merge_r * merge_r
}

fn transient_priority(light: &DynamicLightInput, cam_world: Option<[f64; 3]>) -> f32 {
    let energy = light.intensity * light.radius;
    if let Some(cam) = cam_world {
        let dx = light.pos_world[0] - cam[0];
        let dy = light.pos_world[1] - cam[1];
        let dz = light.pos_world[2] - cam[2];
        let dist_sq = (dx * dx + dy * dy + dz * dz).max(1.0) as f32;
        energy / dist_sq
    } else {
        energy
    }
}

impl Sector0DynamicLights {
    pub fn push_transient(&mut self, mut light: DynamicLightInput, ttl_sec: f32) {
        if !ttl_sec.is_finite() || ttl_sec <= 0.0 || !light.is_finite() {
            return;
        }
        let ttl_sec = normalize_transient_ttl(&light, ttl_sec);
        light.radius = cap_transient_blast_radius(&light);
        light.ttl_sec = Some(ttl_sec);
        light.initial_ttl = ttl_sec;

        // Merge into the nearest compatible active transient flash within < 6 m.
        let mut best_merge: Option<(usize, f64)> = None;
        for (idx, existing) in self.transient_lights.iter().enumerate() {
            if !can_merge_transient(existing, &light) {
                continue;
            }
            let dx = existing.pos_world[0] - light.pos_world[0];
            let dy = existing.pos_world[1] - light.pos_world[1];
            let dz = existing.pos_world[2] - light.pos_world[2];
            let d2 = dx * dx + dy * dy + dz * dz;
            if best_merge.is_none_or(|(_, best_d2)| d2 < best_d2) {
                best_merge = Some((idx, d2));
            }
        }

        if let Some((idx, _)) = best_merge {
            let existing = &mut self.transient_lights[idx];
            let wa = existing.intensity.max(0.01);
            let wb = light.intensity.max(0.01);
            let inv_w64 = 1.0 / (f64::from(wa) + f64::from(wb));
            existing.pos_world = [
                (existing.pos_world[0] * f64::from(wa) + light.pos_world[0] * f64::from(wb))
                    * inv_w64,
                (existing.pos_world[1] * f64::from(wa) + light.pos_world[1] * f64::from(wb))
                    * inv_w64,
                (existing.pos_world[2] * f64::from(wa) + light.pos_world[2] * f64::from(wb))
                    * inv_w64,
            ];
            let inv_wf = 1.0 / (wa + wb);
            existing.color_hdr = [
                (existing.color_hdr[0] * wa + light.color_hdr[0] * wb) * inv_wf,
                (existing.color_hdr[1] * wa + light.color_hdr[1] * wb) * inv_wf,
                (existing.color_hdr[2] * wa + light.color_hdr[2] * wb) * inv_wf,
            ];
            existing.intensity = existing
                .intensity
                .hypot(light.intensity)
                .min(MAX_MERGED_TRANSIENT_INTENSITY);
            existing.radius = existing.radius.max(light.radius);
            existing.volumetric_strength =
                existing.volumetric_strength.max(light.volumetric_strength);
            let new_ttl = existing.ttl_sec.unwrap_or(0.0).max(ttl_sec);
            existing.ttl_sec = Some(new_ttl);
            existing.initial_ttl = new_ttl;
            return;
        }

        self.transient_lights.push(light);
        self.trim_transient_lights();
    }

    fn trim_transient_lights(&mut self) {
        let cam = self.last_camera_world;
        while self.transient_lights.len() > MAX_TRANSIENT_LIGHTS {
            let mut worst_idx = 0usize;
            let mut worst_score = f32::INFINITY;
            for (i, l) in self.transient_lights.iter().enumerate() {
                let score = transient_priority(l, cam);
                if score < worst_score {
                    worst_score = score;
                    worst_idx = i;
                }
            }
            self.transient_lights.swap_remove(worst_idx);
        }
    }
}

#[derive(Resource, Default)]
pub struct ExtractedDynamicLights {
    pub raw_lights: Vec<DynamicLightInput>,
    pub config: Sector0RenderConfig,
}

#[derive(Resource)]
pub struct GpuLightCluster {
    pub lights_buffer: wgpu::Buffer,
    pub tile_counts_buffer: wgpu::Buffer,
    pub tile_indices_buffer: wgpu::Buffer,
    pub cull_uniforms: wgpu::Buffer,
    pub cull_pipeline: wgpu::ComputePipeline,
    pub cull_bgl: wgpu::BindGroupLayout,
    pub active_light_count: u32,
    pub tile_grid: UVec2,
    pub tile_cap: usize,
    pub selected_spotlights: Vec<ShadowSpotlightInput>,
}

#[must_use]
pub fn tile_grid_dims(viewport: UVec2) -> UVec2 {
    let w = viewport.x.max(1);
    let h = viewport.y.max(1);
    UVec2::new(w.div_ceil(TILE_SIZE), h.div_ceil(TILE_SIZE))
}

/// Builds forward headlight spotlights for a vehicle from its live hull pose and optional `VehicleSpec`.
#[must_use]
pub fn vehicle_headlights_for_record(
    vehicle_id: u32,
    pos: [f64; 3],
    yaw_rad: f32,
    pitch_rad: f32,
    roll_rad: f32,
) -> [DynamicLightInput; 2] {
    let rot = Quat::from_euler(glam::EulerRot::YXZ, yaw_rad, pitch_rad, roll_rad);
    let forward = (rot * Vec3::NEG_Z).normalize_or_zero();
    let dir = (forward + Vec3::new(0.0, -0.09, 0.0)).normalize_or_zero();
    let offsets = [Vec3::new(-1.35, 1.15, -3.5), Vec3::new(1.35, 1.15, -3.5)];
    offsets.map(|off| {
        let w = rot * off;
        DynamicLightInput {
            pos_world: [
                pos[0] + f64::from(w.x),
                pos[1] + f64::from(w.y),
                pos[2] + f64::from(w.z),
            ],
            radius: 42.0,
            dir: [dir.x, dir.y, dir.z],
            cos_outer: 34.0_f32.to_radians().cos(),
            cos_inner: 16.0_f32.to_radians().cos(),
            color_hdr: [1.0, 0.94, 0.80],
            intensity: 6.5,
            volumetric_strength: 0.75,
            cast_shadow: true,
            exclude_caster_id: vehicle_id,
            ttl_sec: None,
            initial_ttl: 0.0,
        }
    })
}

/// Builds spec-accurate headlight spotlights (falling back to default twin headlights if spec omits them).
#[must_use]
pub fn vehicle_headlights_for_spec(
    vehicle_id: u32,
    pos: [f64; 3],
    yaw_rad: f32,
    pitch_rad: f32,
    roll_rad: f32,
    spec: Option<&VehicleSpec>,
) -> Vec<DynamicLightInput> {
    let Some(s) = spec.filter(|s| !s.headlights.is_empty()) else {
        return vehicle_headlights_for_record(vehicle_id, pos, yaw_rad, pitch_rad, roll_rad)
            .to_vec();
    };
    let rot = Quat::from_euler(glam::EulerRot::YXZ, yaw_rad, pitch_rad, roll_rad);
    let upm = s.units_per_meter.max(1.0);
    s.headlights
        .iter()
        .map(|hl| {
            let local_m = Vec3::new(-hl.pos[0] / upm, hl.pos[1] / upm, hl.pos[2] / upm);
            let local_dir = Vec3::new(-hl.dir[0], hl.dir[1], hl.dir[2]).normalize_or_zero();
            let wpos = rot * local_m;
            let wdir = (rot
                * if local_dir.length_squared() > 1e-4 {
                    local_dir
                } else {
                    Vec3::NEG_Z
                })
            .normalize_or_zero();
            let outer = (hl.cone_deg.clamp(8.0, 75.0) * 0.5).to_radians();
            let inner = (outer * 0.55).max(0.05);
            DynamicLightInput {
                pos_world: [
                    pos[0] + f64::from(wpos.x),
                    pos[1] + f64::from(wpos.y),
                    pos[2] + f64::from(wpos.z),
                ],
                radius: hl.range_m.clamp(8.0, 90.0),
                dir: [wdir.x, wdir.y, wdir.z],
                cos_outer: outer.cos(),
                cos_inner: inner.cos(),
                color_hdr: [1.0, 0.94, 0.80],
                intensity: 6.5,
                volumetric_strength: 0.75,
                cast_shadow: true,
                exclude_caster_id: vehicle_id,
                ttl_sec: None,
                initial_ttl: 0.0,
            }
        })
        .collect()
}

/// Packs, filters, prioritizes, and caps dynamic lights to `max_lights` (`<= 256`), returning both
/// GPU structs and prioritized shadow-casting spotlight descriptors (`<= max_spot_shadows`).
#[must_use]
pub fn pack_dynamic_lights(
    inputs: &[DynamicLightInput],
    camera_section: [i32; 3],
    camera_offset: Vec3,
    max_lights: usize,
    max_spot_shadows: usize,
) -> (Vec<DynamicLightGpu>, Vec<ShadowSpotlightInput>) {
    let cap = max_lights.min(MAX_DYNAMIC_LIGHTS);
    if cap == 0 {
        return (Vec::new(), Vec::new());
    }

    let mut scored: Vec<(f32, &DynamicLightInput, Vec3)> = inputs
        .iter()
        .filter(|l| l.is_finite())
        .map(|l| {
            let rel = Vec3::new(
                (l.pos_world[0] - f64::from(camera_section[0]) * 16.0) as f32,
                (l.pos_world[1] - f64::from(camera_section[1]) * 16.0) as f32,
                (l.pos_world[2] - f64::from(camera_section[2]) * 16.0) as f32,
            );
            let dist_sq = rel.distance_squared(camera_offset).max(1.0);
            let score = (l.intensity * l.radius) / dist_sq + if l.cast_shadow { 10.0 } else { 0.0 };
            (score, l, rel)
        })
        .collect();

    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.truncate(cap);

    let mut gpu_lights = Vec::with_capacity(scored.len());
    let mut spot_candidates: Vec<(f32, ShadowSpotlightInput)> = Vec::new();

    for (idx, (score, l, rel)) in scored.into_iter().enumerate() {
        let dir = Vec3::from_array(l.dir).normalize_or_zero();
        let is_spot = l.cos_outer > -1.5 && dir.length_squared() > 0.5;
        let cos_outer = if is_spot {
            l.cos_outer.clamp(-0.99, 0.999)
        } else {
            -2.0
        };
        let cos_inner = if is_spot {
            l.cos_inner.clamp(cos_outer, 0.9995)
        } else {
            -2.0
        };

        gpu_lights.push(DynamicLightGpu {
            pos_radius: [rel.x, rel.y, rel.z, l.radius.clamp(0.1, 250.0)],
            dir_cos_outer: [dir.x, dir.y, dir.z, cos_outer],
            color_intensity: [
                l.color_hdr[0].clamp(0.0, 64.0),
                l.color_hdr[1].clamp(0.0, 64.0),
                l.color_hdr[2].clamp(0.0, 64.0),
                l.intensity.clamp(0.0, 128.0),
            ],
            extra: [cos_inner, -1.0, l.volumetric_strength.clamp(0.0, 2.0), 0.0],
        });

        if is_spot && l.cast_shadow {
            spot_candidates.push((
                score,
                ShadowSpotlightInput {
                    pos_rel: rel,
                    dir,
                    cos_outer,
                    range: l.radius.clamp(1.0, 128.0),
                    intensity: l.intensity,
                    exclude_caster_id: l.exclude_caster_id,
                    light_index: idx,
                },
            ));
        }
    }

    spot_candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut selected_spots = Vec::with_capacity(max_spot_shadows.min(4));
    for (tile_idx, (_, spot)) in spot_candidates
        .into_iter()
        .take(max_spot_shadows.min(4))
        .enumerate()
    {
        if let Some(g) = gpu_lights.get_mut(spot.light_index) {
            g.extra[1] = tile_idx as f32;
        }
        selected_spots.push(spot);
    }

    (gpu_lights, selected_spots)
}

/// Builds a shadow-casting tactical weapon spotlight for an alive upright NPC with active flashlight.
/// Uses the live posed 3P weapon tactical rail socket when available (falling back to chest/handguard
/// height rather than head/mouth height) and excludes own peer parts from self-shadowing.
#[must_use]
pub fn npc_flashlight_input_with_socket(
    e: &RagdollNpcEntry,
    live_socket: Option<(glam::DVec3, Vec3)>,
) -> Option<DynamicLightInput> {
    if (e.ai_flags & NPC_AI_FLAG_FLASHLIGHT) == 0
        || (e.ai_flags & NPC_AI_FLAG_DOWNED) != 0
        || (e.ai_ext_flags & (NPC_AI_EXT_HEALING | NPC_AI_EXT_THROWING_GRENADE)) != 0
        || e.weapon_visual_id == 0
        || (e.destroyed_zones_mask & 128) != 0
        || !matches!(e.posture, NpcPosture::Standing | NpcPosture::Leaning)
        || !e.pos.iter().all(|v| v.is_finite())
        || !e.yaw_rad.is_finite()
    {
        return None;
    }
    let (pos_world, dir) = if let Some((bezel_pos, bezel_dir)) = live_socket
        && bezel_pos.is_finite()
        && bezel_dir.is_finite()
        && bezel_dir.length_squared() > 0.5
    {
        (bezel_pos.to_array(), bezel_dir.normalize())
    } else {
        let fwd = Vec3::new(e.yaw_rad.sin(), 0.0, e.yaw_rad.cos()).normalize_or_zero();
        if fwd.length_squared() < 0.5 {
            return None;
        }
        let dir = Vec3::new(e.yaw_rad.sin(), -0.05, e.yaw_rad.cos()).normalize();
        let right = Vec3::new(-e.yaw_rad.cos(), 0.0, e.yaw_rad.sin());
        let rail_y = if (e.ai_flags & NPC_AI_FLAG_CROUCHING) != 0 {
            0.98_f64
        } else {
            1.24_f64
        };
        let pos_world = [
            e.pos[0] + f64::from(fwd.x * 0.68 + right.x * 0.14),
            e.pos[1] + rail_y,
            e.pos[2] + f64::from(fwd.z * 0.68 + right.z * 0.14),
        ];
        (pos_world, dir)
    };
    Some(DynamicLightInput {
        pos_world,
        radius: 36.0,
        dir: [dir.x, dir.y, dir.z],
        cos_outer: 26.0_f32.to_radians().cos(),
        cos_inner: 14.0_f32.to_radians().cos(),
        color_hdr: [0.933, 0.961, 1.0],
        intensity: 5.2,
        volumetric_strength: 0.65,
        cast_shadow: true,
        exclude_caster_id: PEER_CASTER_EXCLUDE_TAG | 0x0080_0000 | (e.npc_id & 0x007F_FFFF),
        ttl_sec: None,
        initial_ttl: 0.0,
    })
}

#[must_use]
pub fn npc_flashlight_input(e: &RagdollNpcEntry) -> Option<DynamicLightInput> {
    npc_flashlight_input_with_socket(e, None)
}

/// Rebuilds `Sector0DynamicLights::remote_flashlights` every frame from remote players
/// (excluding the local player) and alive upright NPCs with active flashlights.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_remote_and_npc_flashlights(
    world_state: Res<Sector0ClientWorldState>,
    render_cfg: Option<Res<Sector0RenderConfig>>,
    net_entities: Option<Res<NetworkEntities>>,
    entity_clock: Option<Res<EntityClock>>,
    fx_sockets: Option<Res<super::geo_gbuffer::FxSockets>>,
    joined: Query<&JoinedGame>,
    peer_poses: Query<(
        Option<&EntityMotion>,
        Option<&PhysicsTransform>,
        Option<&SyncedData>,
    )>,
    mut lights: ResMut<Sector0DynamicLights>,
) {
    lights.remote_flashlights.clear();

    let nvg_active = render_cfg
        .as_deref()
        .is_some_and(|c| c.optics == OpticsMode::Nvg);
    let local_pid = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());

    if let Some(net_entities) = net_entities.as_deref() {
        let partial_tick = entity_clock.as_deref().map_or(1.0, |c| c.partial_tick);
        for (&eid, vis) in &world_state.remote_weapon_visuals {
            if Some(eid) == local_pid || vis.weapon_id.is_empty() {
                continue;
            }
            if world_state
                .player_medical
                .get(&eid)
                .is_some_and(|m| m.life_state != LifeStateKind::Alive)
                || world_state.find_player_seat(eid).is_some()
            {
                continue;
            }
            let mode = tactical_mode_from_u8(vis.tactical_flags & 0x07);
            let is_ir = mode == TacticalMode::IrFlood;
            let is_vis = matches!(mode, TacticalMode::Flashlight | TacticalMode::FlashlightLaser);
            if !is_vis && !(is_ir && nvg_active) {
                continue;
            }
            let Some(ent) = net_entities.get(eid as i32) else {
                continue;
            };
            let Ok((motion_opt, ptf_opt, synced_opt)) = peer_poses.get(ent) else {
                continue;
            };
            if synced_opt.is_some_and(|d| d.is_dying() || d.is_invisible()) {
                continue;
            }
            let (base_pos, yaw_deg, pitch_deg) = if let Some(m) = motion_opt {
                let p = m.frame_position(partial_tick);
                let dy = (m.current.yaw - m.previous.yaw + 180.0).rem_euclid(360.0) - 180.0;
                (
                    [p.x, p.y, p.z],
                    m.previous.yaw + dy * partial_tick,
                    m.previous.pitch + (m.current.pitch - m.previous.pitch) * partial_tick,
                )
            } else if let Some(ptf) = ptf_opt {
                (
                    [ptf.translation.x, ptf.translation.y, ptf.translation.z],
                    ptf.rotation.yaw(),
                    ptf.rotation.pitch(),
                )
            } else {
                continue;
            };
            if !base_pos.iter().all(|v| v.is_finite())
                || !yaw_deg.is_finite()
                || !pitch_deg.is_finite()
            {
                continue;
            }
            let dir = mc_look_dir(yaw_deg, pitch_deg).normalize_or_zero();
            if dir.length_squared() < 0.5 {
                continue;
            }
            let (pos_world, dir) = if let Some((bezel_pos, bezel_dir)) = fx_sockets
                .as_deref()
                .and_then(|s| s.tactical_light(eid, glam::DVec3::from_array(base_pos)))
            {
                (bezel_pos.to_array(), bezel_dir)
            } else {
                let right = dir.cross(Vec3::Y).normalize_or(Vec3::X);
                let rail_y = match world_state.player_stances.get(&eid).map_or(0, |s| s.stance) {
                    1 => 0.98_f64,
                    2 => 0.38_f64,
                    _ => 1.24_f64,
                };
                (
                    [
                        base_pos[0] + f64::from(dir.x * 0.68 + right.x * 0.14),
                        base_pos[1] + rail_y + f64::from(dir.y * 0.55),
                        base_pos[2] + f64::from(dir.z * 0.68 + right.z * 0.14),
                    ],
                    dir,
                )
            };
            lights.remote_flashlights.push(DynamicLightInput {
                pos_world,
                radius: 36.0,
                dir: [dir.x, dir.y, dir.z],
                cos_outer: 26.0_f32.to_radians().cos(),
                cos_inner: 14.0_f32.to_radians().cos(),
                color_hdr: if is_ir {
                    [0.75, 1.0, 0.80]
                } else {
                    [0.933, 0.961, 1.0]
                },
                intensity: if is_ir { 2.2 } else { 5.2 },
                volumetric_strength: if is_ir { 0.30 } else { 0.65 },
                cast_shadow: true,
                exclude_caster_id: PEER_CASTER_EXCLUDE_TAG | (eid & 0x007F_FFFF),
                ttl_sec: None,
                initial_ttl: 0.0,
            });
        }
    }

    for entry in world_state.ragdoll_npcs.values() {
        let npc_key = 0x0080_0000 | (entry.npc_id & 0x007F_FFFF);
        let live_socket = fx_sockets
            .as_deref()
            .and_then(|s| s.tactical_light(npc_key, glam::DVec3::from_array(entry.pos)));
        if let Some(spot) = npc_flashlight_input_with_socket(entry, live_socket) {
            lights.remote_flashlights.push(spot);
        }
    }
}

pub struct Sector0LightClusterPlugin;

impl Plugin for Sector0LightClusterPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Sector0DynamicLights>()
            .add_systems(Update, decay_transient_lights)
            .add_systems(PostUpdate, sync_remote_and_npc_flashlights);

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedDynamicLights>()
            .add_systems(ExtractSchedule, extract_dynamic_lights)
            .add_systems(
                Render,
                prepare_light_cluster.in_set(RenderSystems::PrepareBindGroups),
            )
            .add_systems(
                Core3d,
                run_light_cull
                    .in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward)
                    .before(mcrs_minecraft_gui_render::draw_gui),
            );
    }
}

/// Proportional `(ttl / initial_ttl)^1.8` decay using the telescoping per-step ratio
/// `(next_ttl / prev_ttl)^1.8`, staying frame-rate independent without extra struct fields.
fn step_transient_lights(transient_lights: &mut Vec<DynamicLightInput>, dt: f32) {
    if !dt.is_finite() || dt <= 0.0 {
        return;
    }
    transient_lights.retain_mut(|l| {
        if let Some(ttl) = l.ttl_sec.as_mut() {
            let prev_ttl = *ttl;
            *ttl -= dt;
            if *ttl <= 0.0 {
                return false;
            }
            if l.initial_ttl > 0.0 && prev_ttl > 0.0 {
                let ratio = (f64::from(*ttl) / f64::from(prev_ttl))
                    .clamp(0.0, 1.0)
                    .powf(f64::from(TRANSIENT_DECAY_EXPONENT));
                l.intensity = (f64::from(l.intensity) * ratio) as f32;
            }
        }
        true
    });
}

fn decay_transient_lights(
    time: Res<Time>,
    cam_origin: Option<Res<CameraOrigin>>,
    mut lights: ResMut<Sector0DynamicLights>,
) {
    if let Some(o) = cam_origin.as_deref() {
        let pos = [
            f64::from(o.section.x) * 16.0 + f64::from(o.offset.x),
            f64::from(o.section.y) * 16.0 + f64::from(o.offset.y),
            f64::from(o.section.z) * 16.0 + f64::from(o.offset.z),
        ];
        if pos.iter().all(|v| v.is_finite()) {
            lights.last_camera_world = Some(pos);
        }
    }
    step_transient_lights(&mut lights.transient_lights, time.delta_secs());
    lights.trim_transient_lights();
}

fn extract_dynamic_lights(main: Res<MainWorld>, mut extracted: ResMut<ExtractedDynamicLights>) {
    extracted.raw_lights.clear();
    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        extracted.config = *cfg;
    }
    let Some(store) = main.get_resource::<Sector0DynamicLights>() else {
        return;
    };
    if let Some(fl) = &store.infantry_flashlight
        && fl.is_finite()
    {
        extracted.raw_lights.push(fl.clone());
    }
    extracted
        .raw_lights
        .extend(store.remote_flashlights.iter().cloned());
    extracted
        .raw_lights
        .extend(store.test_lights.iter().cloned());
    extracted
        .raw_lights
        .extend(store.transient_lights.iter().cloned());

    let catalog = main.get_resource::<VehicleSpecCatalog>();
    let nvg_active = extracted.config.optics == OpticsMode::Nvg;
    if let Some(world_state) = main.get_resource::<Sector0ClientWorldState>() {
        for v in world_state.vehicles.values() {
            let spec = catalog.and_then(|c| c.get(&v.spec_id));
            let smooth_pos = v.smooth_pos();
            if store.force_vehicle_headlights || v.headlights_on {
                extracted.raw_lights.extend(vehicle_headlights_for_spec(
                    v.vehicle_id,
                    smooth_pos,
                    v.smooth_yaw_rad(),
                    v.smooth_pitch_rad(),
                    v.smooth_roll_rad(),
                    spec,
                ));
            }
            if nvg_active && (v.flags & FLAG_IR_SPOTLIGHT) != 0 {
                let hull_q = v.smooth_hull_quat();
                let rot = hull_q
                    * Quat::from_rotation_y(v.smooth_turret_yaw_rad())
                    * Quat::from_rotation_x(v.smooth_turret_pitch_rad());
                let dir = (rot * Vec3::NEG_Z).normalize_or_zero();
                let origin_off = hull_q * Vec3::new(0.0, 2.2, 0.0);
                extracted.raw_lights.push(DynamicLightInput {
                    pos_world: [
                        smooth_pos[0] + f64::from(origin_off.x),
                        smooth_pos[1] + f64::from(origin_off.y),
                        smooth_pos[2] + f64::from(origin_off.z),
                    ],
                    radius: 75.0,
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
                });
            }
        }
    }
}

fn create_light_cluster(device: &wgpu::Device) -> GpuLightCluster {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_light_cull_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/light_cull.wgsl").into()),
    });
    let cull_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_light_cull_bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_light_cull_layout"),
        bind_group_layouts: &[Some(&cull_bgl)],
        immediate_size: 0,
    });
    let cull_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("sector0_light_cull_pipeline"),
        layout: Some(&layout),
        module: &shader,
        entry_point: Some("cs_main"),
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        cache: None,
    });

    let lights_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_dynamic_lights_ssbo"),
        size: (MAX_DYNAMIC_LIGHTS * std::mem::size_of::<DynamicLightGpu>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let init_tiles = 80 * 45;
    let tile_counts_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_tile_counts_ssbo"),
        size: (init_tiles * std::mem::size_of::<u32>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let tile_indices_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_tile_indices_ssbo"),
        size: (init_tiles * MAX_LIGHTS_PER_TILE as usize * std::mem::size_of::<u32>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let cull_uniforms = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_light_cull_uniforms"),
        size: std::mem::size_of::<LightCullUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    GpuLightCluster {
        lights_buffer,
        tile_counts_buffer,
        tile_indices_buffer,
        cull_uniforms,
        cull_pipeline,
        cull_bgl,
        active_light_count: 0,
        tile_grid: UVec2::new(80, 45),
        tile_cap: init_tiles,
        selected_spotlights: Vec::new(),
    }
}

fn prepare_light_cluster(
    mut commands: Commands,
    extracted: Res<ExtractedDynamicLights>,
    frame_view: Option<Res<FrameView>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    cluster_opt: Option<ResMut<GpuLightCluster>>,
) {
    let wgpu_dev = device.wgpu_device();
    if cluster_opt.is_none() {
        commands.insert_resource(create_light_cluster(wgpu_dev));
        return;
    }
    let (Some(mut cluster), Some(frame_view)) = (cluster_opt, frame_view) else {
        return;
    };

    let plan = extracted.config.resolve();
    let cam_sec = [
        frame_view.camera_section.x,
        frame_view.camera_section.y,
        frame_view.camera_section.z,
    ];
    let cam_off = Vec3::new(
        frame_view.camera_offset.x,
        frame_view.camera_offset.y,
        frame_view.camera_offset.z,
    );

    let (gpu_lights, spots) = pack_dynamic_lights(
        &extracted.raw_lights,
        cam_sec,
        cam_off,
        plan.max_dynamic_lights as usize,
        plan.max_spotlight_shadows as usize,
    );
    cluster.active_light_count = gpu_lights.len() as u32;
    cluster.selected_spotlights = spots;
    if !gpu_lights.is_empty() {
        queue.write_buffer(&cluster.lights_buffer, 0, bytemuck::cast_slice(&gpu_lights));
    }

    let vp = UVec2::new(
        frame_view.viewport.x.max(1.0) as u32,
        frame_view.viewport.y.max(1.0) as u32,
    );
    let grid = tile_grid_dims(vp);
    cluster.tile_grid = grid;
    let total_tiles = (grid.x as usize) * (grid.y as usize);
    if total_tiles > cluster.tile_cap {
        let cap = total_tiles.next_power_of_two();
        cluster.tile_counts_buffer = wgpu_dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sector0_tile_counts_ssbo"),
            size: (cap * std::mem::size_of::<u32>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        cluster.tile_indices_buffer = wgpu_dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sector0_tile_indices_ssbo"),
            size: (cap * MAX_LIGHTS_PER_TILE as usize * std::mem::size_of::<u32>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        cluster.tile_cap = cap;
    }

    let clip_from_rel = Mat4::from_cols_array(&frame_view.clip_from_relative.to_cols_array());
    let rel_from_clip = clip_from_rel.inverse();
    let u = LightCullUniforms {
        view_from_relative: Mat4::IDENTITY.to_cols_array_2d(),
        relative_from_clip: rel_from_clip.to_cols_array_2d(),
        dims: [vp.x, vp.y, grid.x, grid.y],
        counts: [
            cluster.active_light_count,
            MAX_LIGHTS_PER_TILE,
            u32::from(plan.use_tiled_culling),
            0,
        ],
    };
    queue.write_buffer(&cluster.cull_uniforms, 0, bytemuck::bytes_of(&u));
}

pub(crate) fn run_light_cull(
    extracted: Res<ExtractedDynamicLights>,
    depth_copy: Option<Res<Sector0DepthCopy>>,
    cluster: Option<Res<GpuLightCluster>>,
    device: Res<RenderDevice>,
    mut details: super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    let plan = extracted.config.resolve();
    if !plan.use_hdr_pipeline || !plan.use_tiled_culling {
        return;
    }
    let (Some(depth_copy), Some(cluster)) = (depth_copy, cluster) else {
        return;
    };
    // Skip compute pass completely when zero dynamic lights are active.
    if cluster.active_light_count == 0 {
        return;
    }
    let wgpu_dev = device.wgpu_device();
    let bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sector0_light_cull_bg"),
            layout: &cluster.cull_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: cluster.cull_uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&depth_copy.view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: cluster.lights_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: cluster.tile_counts_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: cluster.tile_indices_buffer.as_entire_binding(),
                },
            ],
        });

    let sample = details.begin(wgpu_dev, "light_cull");
    let mut pass = ctx
        .command_encoder()
        .begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("sector0_light_cull_pass"),
            timestamp_writes: sample.as_ref().map(|s| s.compute_writes()),
        });
    pass.set_pipeline(&cluster.cull_pipeline);
    pass.set_bind_group(0, &bg, &[]);
    pass.dispatch_workgroups(cluster.tile_grid.x.max(1), cluster.tile_grid.y.max(1), 1);
    drop(pass);
    if let Some(s) = sample {
        s.finish(ctx.command_encoder());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_light_collector_caps_at_256_and_drops_non_finite() {
        let mut inputs = Vec::new();
        for i in 0..300 {
            inputs.push(DynamicLightInput::point(
                [i as f64 * 0.5, -60.0, 0.0],
                12.0,
                [1.0, 0.8, 0.6],
                3.0,
            ));
        }
        inputs.push(DynamicLightInput::point(
            [0.0, -60.0, 0.0],
            f32::NAN,
            [1.0, 1.0, 1.0],
            5.0,
        ));
        let (gpu, spots) = pack_dynamic_lights(&inputs, [0, -4, 0], Vec3::ZERO, 256, 4);
        assert_eq!(gpu.len(), 256);
        assert!(spots.is_empty());
        for l in &gpu {
            assert!(l.pos_radius.iter().all(|v| v.is_finite()));
            assert!(l.color_intensity.iter().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn test_tile_grid_dims_handles_odd_and_tiny_viewports() {
        assert_eq!(tile_grid_dims(UVec2::new(1280, 720)), UVec2::new(80, 45));
        assert_eq!(tile_grid_dims(UVec2::new(854, 480)), UVec2::new(54, 30));
        assert_eq!(tile_grid_dims(UVec2::new(1, 1)), UVec2::new(1, 1));
        assert_eq!(tile_grid_dims(UVec2::ZERO), UVec2::new(1, 1));
    }

    #[test]
    fn test_vehicle_headlights_generate_twin_spotlights_with_caster_id() {
        let [l, r] = vehicle_headlights_for_record(7, [0.0, -60.0, 8.0], 0.0, 0.0, 0.0);
        assert_eq!(l.exclude_caster_id, 7);
        assert_eq!(r.exclude_caster_id, 7);
        assert!(l.cast_shadow && r.cast_shadow);
        let (gpu, spots) = pack_dynamic_lights(&[l, r], [0, -4, 0], Vec3::ZERO, 256, 4);
        assert_eq!(gpu.len(), 2);
        assert_eq!(spots.len(), 2);
        assert_eq!(gpu[0].extra[1], 0.0);
        assert_eq!(gpu[1].extra[1], 1.0);

        // Positive yaw (+90 deg CCW around +Y) turns forward (-Z) to (-X), matching vehicle_hull_quat.
        let [rot_l, _] = vehicle_headlights_for_record(
            7,
            [0.0, -60.0, 8.0],
            std::f32::consts::FRAC_PI_2,
            0.0,
            0.0,
        );
        assert!(
            rot_l.dir[0] < -0.9,
            "rotated headlight must point along -X, got {:?}",
            rot_l.dir
        );
    }

    #[test]
    fn npc_flashlight_input_respects_flag_posture_yaw_and_self_shadow_offset() {
        let mut e = RagdollNpcEntry {
            fall: None,
            npc_id: 42,
            pos: [10.0, -60.0, 20.0],
            vel: [0.0; 3],
            yaw_rad: 0.0,
            posture: NpcPosture::Standing,
            lean_dir_rad: 0.0,
            anim_progress: 0.0,
            destroyed_zones_mask: 0,
            impulse: [0.0; 3],
            event_seq: 1,
            helmet_visual_id: 0,
            vest_visual_id: 0,
            weapon_visual_id: 1,
            ai_flags: 0,
            ai_ext_flags: 0,
            skin_visual_id: 0,
            mutilation_mask: 0,
        };
        assert!(npc_flashlight_input(&e).is_none());

        e.ai_flags = NPC_AI_FLAG_FLASHLIGHT;
        let spot = npc_flashlight_input(&e).unwrap();
        assert!(spot.is_spotlight());
        assert_eq!(spot.radius, 36.0);
        assert_eq!(spot.intensity, 5.2);
        assert_eq!(spot.volumetric_strength, 0.65);
        assert_eq!(spot.exclude_caster_id, PEER_CASTER_EXCLUDE_TAG | 0x0080_0000 | 42);
        assert_eq!(spot.exclude_caster_id >> 24, 0xFE);
        // yaw=0 -> fwd=(0,0,1), right=(-1,0,0) -> chest/rail fallback pos=(10 - 0.14, -60 + 1.24, 20 + 0.68)
        assert!((spot.pos_world[0] - (10.0 - 0.14)).abs() < 1e-4);
        assert!((spot.pos_world[1] - (-60.0 + 1.24)).abs() < 1e-4);
        assert!((spot.pos_world[2] - (20.0 + 0.68)).abs() < 1e-4);
        let expected_dir = Vec3::new(0.0, -0.05, 1.0).normalize();
        assert!((spot.dir[0] - expected_dir.x).abs() < 1e-5);
        assert!((spot.dir[1] - expected_dir.y).abs() < 1e-5);
        assert!((spot.dir[2] - expected_dir.z).abs() < 1e-5);

        // Live posed 3P tactical rail socket overrides fallback cleanly.
        let bezel = glam::DVec3::new(9.72, -58.82, 20.88);
        let barrel_dir = Vec3::new(0.25, -0.02, 0.97).normalize();
        let snapped = npc_flashlight_input_with_socket(&e, Some((bezel, barrel_dir))).unwrap();
        assert!((snapped.pos_world[0] - bezel.x).abs() < 1e-6);
        assert!((snapped.pos_world[1] - bezel.y).abs() < 1e-6);
        assert!((snapped.pos_world[2] - bezel.z).abs() < 1e-6);
        assert!((snapped.dir[0] - barrel_dir.x).abs() < 1e-5);
        assert!((snapped.dir[2] - barrel_dir.z).abs() < 1e-5);

        // Unarmed, healing, throwing, dead, or downed NPCs emit no rifle flashlight.
        e.ai_ext_flags = NPC_AI_EXT_HEALING;
        assert!(npc_flashlight_input(&e).is_none());
        e.ai_ext_flags = NPC_AI_EXT_THROWING_GRENADE;
        assert!(npc_flashlight_input(&e).is_none());
        e.ai_ext_flags = 0;
        e.weapon_visual_id = 0;
        assert!(npc_flashlight_input(&e).is_none());
        e.weapon_visual_id = 1;
        e.posture = NpcPosture::DeadIntact;
        assert!(npc_flashlight_input(&e).is_none());
        e.posture = NpcPosture::Standing;
        e.ai_flags = NPC_AI_FLAG_FLASHLIGHT | NPC_AI_FLAG_DOWNED;
        assert!(npc_flashlight_input(&e).is_none());
    }

    #[test]
    fn peer_caster_exclude_id_matches_all_own_part_tags_without_cross_collision() {
        let shadow_excludes = |ex: u32, inst_w: u32| -> bool {
            let ex_exact = ex != crate::render::shadow_pass::NO_EXCLUDED_CASTER && inst_w == ex;
            let ex_peer = (ex >> 24) == (PEER_CASTER_EXCLUDE_TAG >> 24)
                && (inst_w >> 24) != 0
                && (inst_w & 0x00FF_FFFF) == (ex & 0x00FF_FFFF);
            ex_exact || ex_peer
        };

        let npc_ex = PEER_CASTER_EXCLUDE_TAG | 0x0080_0000 | 42;
        let player_ex = PEER_CASTER_EXCLUDE_TAG | 42;
        assert_eq!(npc_ex >> 24, 0xFE);
        assert_eq!(player_ex >> 24, 0xFE);

        // Matches body (0x81), gun (0x72), flashlight (0x86), and armor/gear (0x73..75).
        for part in [
            0x8100_0000_u32,
            0x7200_0000,
            0x8600_0000,
            0x7300_0000,
            0x7400_0000,
            0x7500_0000,
        ] {
            assert!(shadow_excludes(npc_ex, part | 0x0080_0000 | 42));
            assert!(shadow_excludes(player_ex, part | 42));
            assert!(!shadow_excludes(npc_ex, part | 42));
            assert!(!shadow_excludes(player_ex, part | 0x0080_0000 | 42));
            assert!(!shadow_excludes(npc_ex, part | 0x0080_0000 | 43));
        }

        // Vehicles (top byte 0x00), local player shadow, and sentinel remain unaffected.
        assert!(!shadow_excludes(npc_ex, 42));
        assert!(!shadow_excludes(player_ex, 42));
        assert!(shadow_excludes(42, 42));
        assert!(!shadow_excludes(
            npc_ex,
            crate::infantry::state::LOCAL_PLAYER_CASTER_ID,
        ));
        assert!(shadow_excludes(
            crate::infantry::state::LOCAL_PLAYER_CASTER_ID,
            crate::infantry::state::LOCAL_PLAYER_CASTER_ID,
        ));
        assert!(!shadow_excludes(
            crate::render::shadow_pass::NO_EXCLUDED_CASTER,
            0x8180_002A,
        ));
    }

    #[test]
    fn transient_light_decay_is_fps_independent_across_60_and_144_hz() {
        let mut lights_60 = Sector0DynamicLights::default();
        let mut lights_144 = Sector0DynamicLights::default();
        let seed = DynamicLightInput::point([0.0, 64.0, 0.0], 10.0, [1.0, 0.6, 0.2], 12.0);
        lights_60.push_transient(seed.clone(), 2.0);
        lights_144.push_transient(seed, 2.0);

        // Single 60 FPS step matches proportional (ttl / initial_ttl)^1.8 curve.
        let mut single = lights_60.transient_lights.clone();
        step_transient_lights(&mut single, 1.0 / 60.0);
        let expected_single = 12.0 * ((2.0 - 1.0 / 60.0) / 2.0_f32).powf(1.8);
        assert!(
            (single[0].intensity - expected_single).abs() < 1e-4,
            "single 60 Hz step should match proportional^1.8 ({expected_single}), got {}",
            single[0].intensity
        );

        for _ in 0..60 {
            step_transient_lights(&mut lights_60.transient_lights, 1.0 / 60.0);
        }
        for _ in 0..144 {
            step_transient_lights(&mut lights_144.transient_lights, 1.0 / 144.0);
        }

        assert_eq!(lights_60.transient_lights.len(), 1);
        assert_eq!(lights_144.transient_lights.len(), 1);
        let i60 = lights_60.transient_lights[0].intensity;
        let i144 = lights_144.transient_lights[0].intensity;
        let expected = 12.0 * 0.5_f32.powf(1.8);
        assert!(
            (i60 - i144).abs() < 1e-3,
            "decay after 1.0 s must match at 60 FPS ({i60}) vs 144 FPS ({i144})"
        );
        assert!(
            (i60 - expected).abs() < 1e-3,
            "decay after 1.0 s should match 0.5^1.8 ({expected}), got {i60}"
        );

        // Advancing past remaining TTL expires both lights cleanly.
        step_transient_lights(&mut lights_60.transient_lights, 1.05);
        step_transient_lights(&mut lights_144.transient_lights, 1.05);
        assert!(lights_60.transient_lights.is_empty());
        assert!(lights_144.transient_lights.is_empty());
    }

    #[test]
    fn transient_lights_merge_within_6m_extend_warm_explosions_cap_count_and_shrink_grad_radius() {
        // 1. Grad blast radii shrink from 72 m down into [26, 38] m and warm afterglows extend to 0.9..=1.5 s.
        let mut blast = Sector0DynamicLights::default();
        blast.push_transient(
            DynamicLightInput::point([0.0, 65.8, 0.0], 72.0, [1.0, 0.90, 0.66], 34.0),
            0.15,
        );
        blast.push_transient(
            DynamicLightInput::point([0.0, 65.4, 0.0], 62.0, [1.0, 0.50, 0.14], 20.0),
            0.50,
        );
        assert_eq!(
            blast.transient_lights.len(),
            2,
            "single explosion keeps crisp flash distinct from lingering warm afterglow"
        );
        assert!(blast.transient_lights[0].radius <= 38.0 && blast.transient_lights[0].radius >= 26.0);
        assert!(blast.transient_lights[1].radius <= 38.0 && blast.transient_lights[1].radius >= 26.0);
        assert!((blast.transient_lights[0].initial_ttl - 0.15).abs() < 1e-4);
        assert!(
            (0.90..=1.50).contains(&blast.transient_lights[1].initial_ttl),
            "warm Grad glow must extend into 0.9..=1.5 s, got {}",
            blast.transient_lights[1].initial_ttl
        );

        // Cool blue lightning retains its wide storm radius and short duration.
        blast.push_transient(
            DynamicLightInput::point([50.0, 68.0, 0.0], 72.0, [0.74, 0.88, 1.0], 28.0),
            0.28,
        );
        let bolt = blast.transient_lights.last().unwrap();
        assert_eq!(bolt.radius, 72.0);
        assert!((bolt.initial_ttl - 0.28).abs() < 1e-4);

        // 2. Nearby (< 6 m) same-phase flashes merge into weighted centroid with combined energy & refreshed TTL.
        let mut merge = Sector0DynamicLights::default();
        merge.push_transient(
            DynamicLightInput::point([0.0, 64.0, 0.0], 24.0, [1.0, 0.50, 0.14], 10.0),
            1.0,
        );
        merge.push_transient(
            DynamicLightInput::point([4.0, 64.0, 0.0], 30.0, [1.0, 0.50, 0.14], 10.0),
            1.2,
        );
        assert_eq!(merge.transient_lights.len(), 1);
        let m = &merge.transient_lights[0];
        assert!((m.pos_world[0] - 2.0).abs() < 1e-5);
        assert!((m.intensity - 10.0_f32.hypot(10.0)).abs() < 1e-4);
        assert!((m.ttl_sec.unwrap() - 1.2).abs() < 1e-5);
        assert!((m.initial_ttl - 1.2).abs() < 1e-5);

        // A flash >= 6 m away remains separate.
        merge.push_transient(
            DynamicLightInput::point([12.0, 64.0, 0.0], 24.0, [1.0, 0.50, 0.14], 10.0),
            1.0,
        );
        assert_eq!(merge.transient_lights.len(), 2);

        // 3. Active transient lights cap strictly at MAX_TRANSIENT_LIGHTS (<= 48), keeping brightest/nearest.
        let mut capped = Sector0DynamicLights::default();
        capped.last_camera_world = Some([0.0, 64.0, 0.0]);
        for i in (0..60).rev() {
            let x = (i as f64 + 1.0) * 10.0;
            let intensity = if i == 0 { 30.0 } else { 4.0 };
            capped.push_transient(
                DynamicLightInput::point([x, 64.0, 0.0], 20.0, [1.0, 0.55, 0.18], intensity),
                1.0,
            );
        }
        assert_eq!(capped.transient_lights.len(), MAX_TRANSIENT_LIGHTS);
        assert!(capped.transient_lights.len() <= 48);
        assert!(
            capped
                .transient_lights
                .iter()
                .any(|l| (l.pos_world[0] - 10.0).abs() < 1e-4),
            "nearest brightest flash must survive eviction"
        );
        assert!(
            capped
                .transient_lights
                .iter()
                .all(|l| l.pos_world[0] <= 400.5),
            "farthest dim flashes must be evicted first"
        );
    }
}
