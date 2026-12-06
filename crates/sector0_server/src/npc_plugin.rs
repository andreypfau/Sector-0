use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::message::MessageWriter;
use bevy_ecs::prelude::{Added, Commands, IntoScheduleConfigs, Query, Res, Single, With};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_shared::OutboundPlayerPacket;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::WorldView;
use sector0_data::ammo::{ShellDef, ShellKind};
use sector0_data::vehicle::{TrackSideDef, VehicleSpec};
use sector0_medical::BodyZone;
use sector0_protocol::limits::MAX_RAGDOLL_NPCS;
use sector0_protocol::messages::{NpcPosture, RagdollNpcBatchMsg, RagdollNpcEntry, ServerMessage};
use sector0_vehicle_physics::VoxelSolidQuery;

use crate::add_dimension_scoped_plugin;
use crate::destruct_plugin::{TickBrokenBlocks, is_block_solid};
use crate::net_bridge::{broadcast_sector0, send_sector0_to_player};
use crate::vehicle_plugin::{
    McrsWorldVoxelQuery, NextIds, Vehicle, VehicleCatalog, vehicle_hull_half_extents_m,
};

const FIXED_TICK_DT_S: f32 = 0.05;
const GRAVITY_MPS2: f32 = 9.81;
const MAX_NPC_SPEED_MPS: f32 = 12.0;
const NPC_STANDING_HEIGHT_M: f64 = 1.80;
const NPC_STANDING_RADIUS_M: f64 = 0.42;
const NPC_DOWNED_HEIGHT_M: f64 = 0.55;
const NPC_DOWNED_RADIUS_M: f64 = 0.52;
const STANDING_SURFACE_MARGIN_M: f32 = 0.36;
const STANDING_CONTACT_MARGIN_M: f32 = 0.42;
const STANDING_OVERLAP_MARGIN_M: f32 = 0.32;
const HIGH_SPEED_KNOCKDOWN_MPS: f32 = 5.2;
const KNOCKDOWN_GET_UP_DELAY_S: f32 = 4.0;
const GET_UP_DURATION_S: f32 = 1.1;
const CORPSE_LIFETIME_S: f32 = 90.0;
const TRACK_CRUSH_MIN_SPEED_MPS: f32 = 0.35;
const HEAD_OFFSET_ALONG_LEAN_M: f32 = 0.72;
const TORSO_OFFSET_ALONG_LEAN_M: f32 = 0.10;

pub const ZONE_BIT_HEAD: u8 = 1 << 0;
pub const ZONE_BIT_THORAX: u8 = 1 << 1;
pub const ZONE_BIT_STOMACH: u8 = 1 << 2;
pub const ZONE_BIT_LEFT_ARM: u8 = 1 << 3;
pub const ZONE_BIT_RIGHT_ARM: u8 = 1 << 4;
pub const ZONE_BIT_LEFT_LEG: u8 = 1 << 5;
pub const ZONE_BIT_RIGHT_LEG: u8 = 1 << 6;

/// Default test soldier spawns on the proving ground (pos, yaw_rad).
pub const PROVING_GROUND_NPC_SPAWNS: [([f64; 3], f32); 4] = [
    ([0.0, -60.0, -5.0], 0.0),
    ([4.5, -60.0, -10.0], 0.0),
    ([-5.5, -60.0, -22.0], 0.0),
    ([6.0, -60.0, -24.0], 0.0),
];

/// Authoritative humanoid ragdoll/posture state machine reusable for test NPCs and future players.
#[derive(Component, Debug, Clone)]
pub struct RagdollNpc {
    pub npc_id: u32,
    pub pos: glam::DVec3,
    pub vel: glam::Vec3,
    pub yaw_rad: f32,
    pub posture: NpcPosture,
    pub lean_dir_rad: f32,
    pub anim_progress: f32,
    pub destroyed_zones_mask: u8,
    pub impulse: glam::Vec3,
    pub event_seq: u16,
    pub hp: f32,
    pub get_up_timer_s: f32,
    pub corpse_age_s: f32,
}

impl RagdollNpc {
    pub fn new(npc_id: u32, pos: glam::DVec3, yaw_rad: f32) -> Self {
        let safe_pos = if pos.is_finite() {
            pos
        } else {
            glam::DVec3::ZERO
        };
        let safe_yaw = if yaw_rad.is_finite() { yaw_rad } else { 0.0 };
        Self {
            npc_id,
            pos: safe_pos,
            vel: glam::Vec3::ZERO,
            yaw_rad: safe_yaw,
            posture: NpcPosture::Standing,
            lean_dir_rad: 0.0,
            anim_progress: 0.0,
            destroyed_zones_mask: 0,
            impulse: glam::Vec3::ZERO,
            event_seq: 0,
            hp: 100.0,
            get_up_timer_s: 0.0,
            corpse_age_s: 0.0,
        }
    }

    pub fn is_dead(&self) -> bool {
        matches!(
            self.posture,
            NpcPosture::DeadIntact | NpcPosture::DeadCrushed | NpcPosture::DeadTornOpen
        )
    }

    pub fn capsule_dimensions(&self) -> (f64, f64) {
        match self.posture {
            NpcPosture::Standing | NpcPosture::Leaning => {
                (NPC_STANDING_HEIGHT_M, NPC_STANDING_RADIUS_M)
            }
            NpcPosture::KnockedDown
            | NpcPosture::GettingUp
            | NpcPosture::DeadIntact
            | NpcPosture::DeadCrushed
            | NpcPosture::DeadTornOpen => (NPC_DOWNED_HEIGHT_M, NPC_DOWNED_RADIUS_M),
        }
    }

    pub fn bump_event(&mut self) {
        self.event_seq = self.event_seq.wrapping_add(1);
    }

    pub fn to_entry(&self) -> RagdollNpcEntry {
        RagdollNpcEntry {
            npc_id: self.npc_id,
            pos: [
                finite_f64(self.pos.x),
                finite_f64(self.pos.y),
                finite_f64(self.pos.z),
            ],
            vel: [
                finite_f32(self.vel.x),
                finite_f32(self.vel.y),
                finite_f32(self.vel.z),
            ],
            yaw_rad: finite_f32(self.yaw_rad),
            posture: self.posture,
            lean_dir_rad: finite_f32(self.lean_dir_rad),
            anim_progress: finite_f32(self.anim_progress).clamp(0.0, 1.0),
            destroyed_zones_mask: self.destroyed_zones_mask,
            impulse: [
                finite_f32(self.impulse.x),
                finite_f32(self.impulse.y),
                finite_f32(self.impulse.z),
            ],
            event_seq: self.event_seq,
        }
    }
}

#[derive(Clone, Default)]
pub struct Sector0NpcPlugin;

impl Plugin for Sector0NpcPlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            sub_app.add_systems(
                FixedUpdate,
                (send_existing_npcs_to_joined_players, step_ragdoll_npcs)
                    .chain()
                    .in_set(TickSet::Simulate)
                    .after(crate::destruct_plugin::process_explosions),
            );
        });
    }
}

#[inline]
fn finite_f32(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

#[inline]
fn finite_f64(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}

#[inline]
pub fn lean_dir_vec(angle_rad: f32) -> glam::Vec3 {
    let a = finite_f32(angle_rad);
    glam::Vec3::new(a.sin(), 0.0, a.cos())
}

#[inline]
pub fn angle_of_xz(dir: glam::Vec3) -> f32 {
    if dir.x.is_finite() && dir.z.is_finite() && (dir.x * dir.x + dir.z * dir.z) > 1e-8 {
        dir.x.atan2(dir.z)
    } else {
        0.0
    }
}

#[inline]
fn clamp_vec3_len(v: glam::Vec3, max_len: f32) -> glam::Vec3 {
    if !v.is_finite() {
        return glam::Vec3::ZERO;
    }
    let len_sq = v.length_squared();
    let max_sq = max_len * max_len;
    if len_sq > max_sq && len_sq > 1e-12 {
        v * (max_len / len_sq.sqrt())
    } else {
        v
    }
}

pub fn spawn_ragdoll_npc(
    commands: &mut Commands,
    next_ids: &mut NextIds,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    pos: glam::DVec3,
    yaw_rad: f32,
) -> u32 {
    let npc_id = next_ids.alloc_npc();
    let npc = RagdollNpc::new(npc_id, pos, yaw_rad);
    let entry = npc.to_entry();
    commands.spawn(npc);
    broadcast_sector0(
        packets,
        sessions.iter().copied(),
        &ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg { npcs: vec![entry] }),
    );
    npc_id
}

pub fn spawn_proving_ground_npcs(
    commands: &mut Commands,
    next_ids: &mut NextIds,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
) -> Vec<u32> {
    let mut ids = Vec::with_capacity(PROVING_GROUND_NPC_SPAWNS.len());
    let mut entries = Vec::with_capacity(PROVING_GROUND_NPC_SPAWNS.len());
    for (pos, yaw) in PROVING_GROUND_NPC_SPAWNS {
        let npc_id = next_ids.alloc_npc();
        let npc = RagdollNpc::new(npc_id, glam::DVec3::from_array(pos), yaw);
        entries.push(npc.to_entry());
        ids.push(npc_id);
        commands.spawn(npc);
    }
    if !entries.is_empty() {
        broadcast_sector0(
            packets,
            sessions.iter().copied(),
            &ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg { npcs: entries }),
        );
    }
    ids
}

/// Classifies the struck body zone from hit world position relative to the NPC's posture.
pub fn classify_npc_hit_zone(npc: &RagdollNpc, hit_world: glam::DVec3) -> BodyZone {
    let rel_xz = glam::Vec3::new(
        (hit_world.x - npc.pos.x) as f32,
        0.0,
        (hit_world.z - npc.pos.z) as f32,
    );
    if matches!(npc.posture, NpcPosture::KnockedDown | NpcPosture::GettingUp) {
        let dir = lean_dir_vec(npc.lean_dir_rad);
        let left = glam::Vec3::new(dir.z, 0.0, -dir.x);
        let along = rel_xz.dot(dir);
        let lat = rel_xz.dot(left);
        if along >= 0.45 {
            return BodyZone::Head;
        }
        if along >= -0.15 {
            if lat > 0.24 {
                return BodyZone::LeftArm;
            }
            if lat < -0.24 {
                return BodyZone::RightArm;
            }
            return BodyZone::Thorax;
        }
        if along >= -0.42 {
            return BodyZone::Stomach;
        }
        return if lat >= 0.0 {
            BodyZone::LeftLeg
        } else {
            BodyZone::RightLeg
        };
    }

    let rel_y = (hit_world.y - npc.pos.y) as f32;
    let left = glam::Vec3::new(npc.yaw_rad.cos(), 0.0, -npc.yaw_rad.sin());
    let lat = rel_xz.dot(left);
    if rel_y >= 1.40 {
        BodyZone::Head
    } else if rel_y >= 0.85 {
        if lat > 0.24 {
            BodyZone::LeftArm
        } else if lat < -0.24 {
            BodyZone::RightArm
        } else {
            BodyZone::Thorax
        }
    } else if rel_y >= 0.58 {
        BodyZone::Stomach
    } else if lat >= 0.0 {
        BodyZone::LeftLeg
    } else {
        BodyZone::RightLeg
    }
}

/// Applies a direct primary shell or MG bullet hit to a living `RagdollNpc`.
pub fn apply_projectile_hit_to_npc(
    npc: &mut RagdollNpc,
    shell: &ShellDef,
    hit_world: glam::DVec3,
    seg_dir: glam::DVec3,
    impact_speed_mps: f32,
    seed: u64,
) {
    if npc.is_dead() {
        return;
    }
    let zone = classify_npc_hit_zone(npc, hit_world);
    let raw_horiz = glam::Vec3::new(seg_dir.x as f32, 0.0, seg_dir.z as f32);
    let horiz_dir = if raw_horiz.length_squared() > 1e-6 {
        raw_horiz.normalize()
    } else {
        glam::Vec3::NEG_Z
    };

    if shell.caliber_mm >= 40.0 {
        let mut mask = match zone {
            BodyZone::Head => ZONE_BIT_HEAD | ZONE_BIT_THORAX,
            BodyZone::Thorax | BodyZone::Stomach => ZONE_BIT_THORAX | ZONE_BIT_STOMACH,
            BodyZone::LeftArm => ZONE_BIT_THORAX | ZONE_BIT_STOMACH | ZONE_BIT_LEFT_ARM,
            BodyZone::RightArm => ZONE_BIT_THORAX | ZONE_BIT_STOMACH | ZONE_BIT_RIGHT_ARM,
            BodyZone::LeftLeg | BodyZone::RightLeg => {
                ZONE_BIT_LEFT_LEG | ZONE_BIT_RIGHT_LEG | ZONE_BIT_STOMACH
            }
        };
        if matches!(shell.kind, ShellKind::He | ShellKind::Heat) {
            const ADJACENT_LIMBS: [u8; 3] = [ZONE_BIT_LEFT_ARM, ZONE_BIT_RIGHT_ARM, ZONE_BIT_HEAD];
            let hash = seed
                ^ u64::from(npc.npc_id).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ 0xBF58_476D_1CE4_E5B9;
            let count = 1 + ((hash & 1) as usize);
            let start = ((hash >> 8) % 3) as usize;
            for i in 0..count {
                mask |= ADJACENT_LIMBS[(start + i) % ADJACENT_LIMBS.len()];
            }
        }
        let horiz_speed = (finite_f32(impact_speed_mps) * 0.008).clamp(5.5, 11.0);
        let vert_speed = (1.8 + finite_f32(shell.explosive_mass_kg) * 0.6).clamp(1.5, 4.0);
        let impulse = horiz_dir * horiz_speed + glam::Vec3::Y * vert_speed;

        npc.hp = 0.0;
        npc.posture = NpcPosture::DeadTornOpen;
        npc.destroyed_zones_mask |= mask;
        npc.anim_progress = 1.0;
        npc.lean_dir_rad = angle_of_xz(horiz_dir);
        npc.impulse = impulse;
        npc.vel = impulse;
        npc.corpse_age_s = 0.0;
        npc.bump_event();
        return;
    }

    let base_dmg = if shell.caliber_mm >= 12.0 { 65.0 } else { 40.0 };
    let dmg = if zone == BodyZone::Head {
        base_dmg * 2.0
    } else {
        base_dmg
    };
    npc.hp = (npc.hp - dmg).max(0.0);
    let kb_horiz = if shell.caliber_mm >= 12.0 { 2.8 } else { 2.0 };
    let impulse = clamp_vec3_len(horiz_dir * kb_horiz + glam::Vec3::Y * 0.6, 3.5);
    npc.impulse = impulse;
    npc.vel = clamp_vec3_len(npc.vel + impulse, 3.5);
    if npc.hp <= 0.0 {
        npc.corpse_age_s = 0.0;
        npc.lean_dir_rad = angle_of_xz(horiz_dir);
        if shell.caliber_mm >= 12.0 && zone == BodyZone::Head {
            npc.posture = NpcPosture::DeadTornOpen;
            npc.destroyed_zones_mask |= ZONE_BIT_HEAD;
            npc.anim_progress = 1.0;
        } else {
            npc.posture = NpcPosture::DeadIntact;
            npc.anim_progress = 0.0;
        }
    }
    npc.bump_event();
}

/// Applies a physical shrapnel fragment hit (`18..34 dmg`) to a living `RagdollNpc`.
pub fn apply_shrapnel_hit_to_npc(npc: &mut RagdollNpc, seg_dir: glam::DVec3, damage: f32) {
    if npc.is_dead() {
        return;
    }
    let raw_horiz = glam::Vec3::new(seg_dir.x as f32, 0.0, seg_dir.z as f32);
    let horiz_dir = if raw_horiz.length_squared() > 1e-6 {
        raw_horiz.normalize()
    } else {
        glam::Vec3::NEG_Z
    };
    npc.hp = (npc.hp - finite_f32(damage).clamp(0.0, 100.0)).max(0.0);
    let impulse = clamp_vec3_len(horiz_dir * 1.8 + glam::Vec3::Y * 0.45, 3.5);
    npc.impulse = impulse;
    npc.vel = clamp_vec3_len(npc.vel + impulse, 3.5);
    if npc.hp <= 0.0 {
        npc.posture = NpcPosture::DeadIntact;
        npc.anim_progress = 0.0;
        npc.lean_dir_rad = angle_of_xz(horiz_dir);
        npc.corpse_age_s = 0.0;
    }
    npc.bump_event();
}

/// Applies HE / HEAT explosive blast splash to a living `RagdollNpc`.
pub fn apply_blast_splash_to_npc(
    npc: &mut RagdollNpc,
    blast_center: glam::DVec3,
    blast_radius_m: f32,
    occluding_voxels: u8,
) {
    if npc.is_dead() || !blast_radius_m.is_finite() || blast_radius_m <= 0.0 {
        return;
    }
    if occluding_voxels >= 3 {
        return;
    }
    let torso_y = if matches!(npc.posture, NpcPosture::Standing | NpcPosture::Leaning) {
        1.0
    } else {
        0.45
    };
    let torso = glam::DVec3::new(npc.pos.x, npc.pos.y + torso_y, npc.pos.z);
    let delta = torso - blast_center;
    let dist = delta.length();
    let outer_radius = blast_radius_m * 1.5;
    if !dist.is_finite() || dist > f64::from(outer_radius) {
        return;
    }
    let eff_dist = (dist as f32) * if occluding_voxels > 0 { 1.6 } else { 1.0 };
    if eff_dist > outer_radius {
        return;
    }
    let horiz = glam::DVec3::new(delta.x, 0.0, delta.z);
    let horiz_dir = if horiz.length_squared() > 1e-6 {
        horiz.normalize().as_vec3()
    } else {
        glam::Vec3::Z
    };

    if eff_dist < blast_radius_m * 0.55 {
        const LIMBS: [u8; 4] = [
            ZONE_BIT_LEFT_ARM,
            ZONE_BIT_RIGHT_ARM,
            ZONE_BIT_HEAD,
            ZONE_BIT_LEFT_LEG,
        ];
        let hash = u64::from(npc.npc_id).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (blast_center.x.to_bits() ^ blast_center.z.to_bits());
        let limb_bit = LIMBS[(hash as usize) % LIMBS.len()];
        let close_frac = 1.0 - (eff_dist / (blast_radius_m * 0.55).max(0.1)).clamp(0.0, 1.0);
        let horiz_speed = (4.5 + 5.0 * close_frac).clamp(4.0, 9.5);
        let impulse = clamp_vec3_len(horiz_dir * horiz_speed + glam::Vec3::Y * 2.8, 10.0);

        npc.hp = 0.0;
        npc.posture = NpcPosture::DeadTornOpen;
        npc.destroyed_zones_mask |= ZONE_BIT_THORAX | ZONE_BIT_STOMACH | limb_bit;
        npc.anim_progress = 1.0;
        npc.lean_dir_rad = angle_of_xz(horiz_dir);
        npc.impulse = impulse;
        npc.vel = impulse;
        npc.corpse_age_s = 0.0;
        npc.bump_event();
    } else if eff_dist < blast_radius_m * 1.1 {
        let mid_span = (blast_radius_m * 0.55).max(0.1);
        let t = 1.0 - ((eff_dist - blast_radius_m * 0.55) / mid_span).clamp(0.0, 1.0);
        let speed = (4.0 + 3.0 * t).clamp(4.0, 7.0);
        let impulse = clamp_vec3_len(
            horiz_dir * (speed * 0.94) + glam::Vec3::Y * (speed * 0.32),
            7.0,
        );
        npc.posture = NpcPosture::KnockedDown;
        npc.get_up_timer_s = KNOCKDOWN_GET_UP_DELAY_S;
        npc.anim_progress = 0.0;
        npc.lean_dir_rad = angle_of_xz(horiz_dir);
        npc.impulse = impulse;
        npc.vel = impulse;
        npc.bump_event();
    } else if matches!(npc.posture, NpcPosture::Standing | NpcPosture::Leaning) {
        npc.posture = NpcPosture::Leaning;
        npc.lean_dir_rad = angle_of_xz(horiz_dir);
        npc.anim_progress = (npc.anim_progress + 0.35).min(0.85);
        npc.vel = clamp_vec3_len(npc.vel + horiz_dir * 2.0, 3.5);
    }
}

#[derive(Clone, Copy)]
struct TrackBand {
    min_x: f32,
    max_x: f32,
    min_z: f32,
    max_z: f32,
}

impl TrackBand {
    fn from_side(side: &TrackSideDef, u_per_m: f32) -> Self {
        let inv_u = 1.0 / u_per_m.max(1.0);
        let half_w = (side.link.size[0].abs() * 0.5 * inv_u).clamp(0.20, 0.65);
        let mut min_cx = f32::INFINITY;
        let mut max_cx = f32::NEG_INFINITY;
        let mut min_cz = f32::INFINITY;
        let mut max_cz = f32::NEG_INFINITY;

        for c in side
            .roadwheel_centers
            .iter()
            .copied()
            .chain([side.idler_center, side.sprocket_center])
        {
            // Bedrock .geo.json mirrors X; negate to right-handed hull-local meters (-X left, +X right).
            let lx = -c[0] * inv_u;
            let lz = c[2] * inv_u;
            if lx.is_finite() && lz.is_finite() {
                min_cx = min_cx.min(lx);
                max_cx = max_cx.max(lx);
                min_cz = min_cz.min(lz);
                max_cz = max_cz.max(lz);
            }
        }
        if !min_cx.is_finite() {
            return Self {
                min_x: 0.0,
                max_x: 0.0,
                min_z: 0.0,
                max_z: 0.0,
            };
        }
        Self {
            min_x: min_cx - half_w,
            max_x: max_cx + half_w,
            min_z: min_cz - 0.05,
            max_z: max_cz + 0.05,
        }
    }

    fn contains_xz(&self, lx: f32, lz: f32, margin: f32) -> bool {
        lx >= self.min_x - margin
            && lx <= self.max_x + margin
            && lz >= self.min_z - margin
            && lz <= self.max_z + margin
    }
}

struct VehicleFootprint {
    pos: glam::DVec3,
    rot: glam::Quat,
    inv_rot: glam::Quat,
    vel: glam::Vec3,
    angular_vel: glam::Vec3,
    horiz_speed: f32,
    half_x: f32,
    half_z: f32,
    left_track: TrackBand,
    right_track: TrackBand,
}

impl VehicleFootprint {
    fn from_vehicle(v: &Vehicle, spec: &VehicleSpec) -> Self {
        let half = vehicle_hull_half_extents_m(spec);
        let rot = v.chassis.rotation();
        let vel = v.chassis.vel.as_vec3();
        let u_per_m = spec.units_per_meter.max(1.0);
        Self {
            pos: v.chassis.pos,
            rot,
            inv_rot: rot.inverse(),
            vel,
            angular_vel: v.chassis.angular_vel,
            horiz_speed: vel.x.hypot(vel.z),
            half_x: half.x,
            half_z: half.z,
            left_track: TrackBand::from_side(&spec.tracks_left, u_per_m),
            right_track: TrackBand::from_side(&spec.tracks_right, u_per_m),
        }
    }

    fn world_to_local(&self, world_pt: glam::DVec3) -> glam::Vec3 {
        self.inv_rot * (world_pt - self.pos).as_vec3()
    }

    fn outward_track_pop_dir(&self, is_left_track: bool) -> glam::Vec3 {
        let local_x = if is_left_track {
            glam::Vec3::NEG_X
        } else {
            glam::Vec3::X
        };
        let world_lat = self.rot * local_x;
        let horiz = glam::Vec3::new(world_lat.x, 0.0, world_lat.z).normalize_or_zero();
        if horiz.length_squared() > 0.5 {
            (horiz + glam::Vec3::Y * 0.28).normalize()
        } else {
            glam::Vec3::new(if is_left_track { -1.0 } else { 1.0 }, 0.28, 0.0).normalize()
        }
    }
}

fn send_existing_npcs_to_joined_players(
    joined: Query<&Owner, (With<Player>, Added<Player>)>,
    npcs: Query<&RagdollNpc>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    if joined.is_empty() {
        return;
    }
    let mut entries: Vec<RagdollNpcEntry> = npcs.iter().map(RagdollNpc::to_entry).collect();
    if entries.is_empty() {
        return;
    }
    entries.sort_by_key(|e| e.npc_id);
    for &Owner(session) in &joined {
        for chunk in entries.chunks(MAX_RAGDOLL_NPCS) {
            send_sector0_to_player(
                &mut packets,
                session,
                &ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg {
                    npcs: chunk.to_vec(),
                }),
            );
        }
    }
}

fn integrate_npc_ground_motion(
    npc: &mut RagdollNpc,
    query: Option<&McrsWorldVoxelQuery<'_>>,
    dt: f32,
    friction_per_s: f32,
) -> Option<f64> {
    npc.vel = clamp_vec3_len(npc.vel, MAX_NPC_SPEED_MPS);
    let ground_before =
        query.and_then(|q| q.surface_height_below(npc.pos.x, npc.pos.y + 0.75, npc.pos.z, 6.0));
    let grounded = ground_before.is_some_and(|gy| npc.pos.y <= gy + 0.04 && npc.vel.y <= 0.05);

    if grounded {
        npc.vel.y = 0.0;
        let damp = (1.0 - friction_per_s * dt).clamp(0.0, 1.0);
        npc.vel.x *= damp;
        npc.vel.z *= damp;
        if npc.vel.x.hypot(npc.vel.z) < 0.05 {
            npc.vel.x = 0.0;
            npc.vel.z = 0.0;
        }
    } else {
        npc.vel.y -= GRAVITY_MPS2 * dt;
        npc.vel = clamp_vec3_len(npc.vel, MAX_NPC_SPEED_MPS);
    }

    let next_x = npc.pos.x + f64::from(npc.vel.x * dt);
    let next_z = npc.pos.z + f64::from(npc.vel.z * dt);
    let next_y = npc.pos.y + f64::from(npc.vel.y * dt);

    if let Some(q) = query {
        let check_by = (npc.pos.y + 0.35).floor() as i32;
        if !is_block_solid(
            q.view,
            q.blocks,
            q.tick_broken,
            next_x.floor() as i32,
            check_by,
            npc.pos.z.floor() as i32,
        ) {
            npc.pos.x = next_x;
        } else {
            npc.vel.x = 0.0;
        }
        if !is_block_solid(
            q.view,
            q.blocks,
            q.tick_broken,
            npc.pos.x.floor() as i32,
            check_by,
            next_z.floor() as i32,
        ) {
            npc.pos.z = next_z;
        } else {
            npc.vel.z = 0.0;
        }
        npc.pos.y = next_y;

        if let Some(gy) = q.surface_height_below(npc.pos.x, npc.pos.y + 0.75, npc.pos.z, 6.0) {
            if npc.pos.y <= gy + 0.02 && npc.vel.y <= 0.0 {
                npc.pos.y = gy;
                npc.vel.y = 0.0;
            } else if npc.pos.y < gy {
                npc.pos.y = gy;
                npc.vel.y = npc.vel.y.max(0.0);
            }
            return Some(gy);
        }
        return None;
    }

    npc.pos = glam::DVec3::new(next_x, next_y, next_z);
    None
}

fn clamp_pos_to_ground(npc: &mut RagdollNpc, query: Option<&McrsWorldVoxelQuery<'_>>) {
    if let Some(q) = query
        && let Some(gy) = q.surface_height_below(npc.pos.x, npc.pos.y + 0.75, npc.pos.z, 6.0)
    {
        npc.pos.y = gy;
        npc.vel.y = 0.0;
    }
}

#[allow(clippy::too_many_arguments)]
pub fn step_ragdoll_npcs(
    dimension: Single<Entity, With<Dimension>>,
    catalog: Res<VehicleCatalog>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    tick_broken: Res<TickBrokenBlocks>,
    // Strictly immutable Vehicle query enforces one-way mass coupling: NPCs NEVER alter tank physics.
    vehicles: Query<&Vehicle>,
    players: Query<&Owner, With<Player>>,
    mut npcs: Query<(Entity, &mut RagdollNpc)>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    let dt = FIXED_TICK_DT_S;
    let view = world.get(*dimension);
    let voxel_query = view
        .as_ref()
        .zip(blocks.as_deref())
        .map(|(dim_view, blocks_ref)| McrsWorldVoxelQuery {
            view: dim_view,
            blocks: blocks_ref,
            tick_broken: Some(&tick_broken.0),
        });

    let footprints: Vec<VehicleFootprint> = vehicles
        .iter()
        .filter_map(|v| {
            let spec = catalog.get(&v.spec_id)?;
            Some(VehicleFootprint::from_vehicle(v, spec))
        })
        .collect();

    let sessions: Vec<PlayerSession> = players.iter().map(|o| o.0).collect();
    let mut despawned_ids: Vec<u32> = Vec::new();
    let mut active_entries: Vec<RagdollNpcEntry> = Vec::new();

    for (entity, mut npc) in &mut npcs {
        match npc.posture {
            NpcPosture::Standing | NpcPosture::Leaning => {
                integrate_npc_ground_motion(&mut npc, voxel_query.as_ref(), dt, 6.5);

                let mut active_push = false;
                for fp in &footprints {
                    let p_local = fp.world_to_local(npc.pos);
                    let contact_x = fp.half_x + STANDING_CONTACT_MARGIN_M;
                    let contact_z = fp.half_z + STANDING_CONTACT_MARGIN_M;
                    if p_local.x.abs() > contact_x
                        || p_local.z.abs() > contact_z
                        || p_local.y >= 2.2
                        || p_local.y + (NPC_STANDING_HEIGHT_M as f32) <= -0.2
                    {
                        continue;
                    }

                    let surface_x = fp.half_x + STANDING_SURFACE_MARGIN_M;
                    let surface_z = fp.half_z + STANDING_SURFACE_MARGIN_M;
                    let pen_x = surface_x - p_local.x.abs();
                    let pen_z = surface_z - p_local.z.abs();
                    let sx = if p_local.x >= 0.0 { 1.0 } else { -1.0 };
                    let sz = if p_local.z >= 0.0 { 1.0 } else { -1.0 };

                    let local_normal = if pen_x <= pen_z {
                        glam::Vec3::new(sx, 0.0, 0.0)
                    } else {
                        glam::Vec3::new(0.0, 0.0, sz)
                    };
                    let wn = fp.rot * local_normal;
                    let face_normal = glam::Vec3::new(wn.x, 0.0, wn.z).normalize_or_zero();
                    if face_normal.length_squared() < 0.25 {
                        continue;
                    }

                    let r_contact = (npc.pos - fp.pos).as_vec3();
                    let v_tank = fp.vel + fp.angular_vel.cross(r_contact);
                    let v_tank_xz = glam::Vec3::new(v_tank.x, 0.0, v_tank.z);
                    let v_push = v_tank_xz.dot(face_normal).max(0.0);

                    let overlap_x = fp.half_x + STANDING_OVERLAP_MARGIN_M;
                    let overlap_z = fp.half_z + STANDING_OVERLAP_MARGIN_M;
                    let deep_overlap = p_local.x.abs() < overlap_x && p_local.z.abs() < overlap_z;
                    if v_push < 0.25 && !(deep_overlap && fp.horiz_speed >= 0.12) {
                        if deep_overlap {
                            // Even for a stationary tank overlapping an NPC spawn, push cleanly outside bumper.
                            let mut pushed_local = p_local;
                            if pen_x <= pen_z && pen_x > 0.0 {
                                pushed_local.x = sx * surface_x;
                            } else if pen_z > 0.0 {
                                pushed_local.z = sz * surface_z;
                            }
                            let pushed_world = fp.pos + (fp.rot * pushed_local).as_dvec3();
                            npc.pos.x = pushed_world.x;
                            npc.pos.z = pushed_world.z;
                            clamp_pos_to_ground(&mut npc, voxel_query.as_ref());
                        }
                        continue;
                    }

                    let push_dir = if v_push > 0.2 && v_tank_xz.length_squared() > 0.04 {
                        (face_normal * 0.65 + v_tank_xz.normalize() * 0.35).normalize_or_zero()
                    } else {
                        face_normal
                    };
                    let push_dir = if push_dir.length_squared() > 0.25 {
                        push_dir
                    } else {
                        face_normal
                    };
                    let push_angle = angle_of_xz(push_dir);

                    // Keep standing/leaning NPC flush outside bumper, never embedded inside hull.
                    if pen_x > 0.0 && pen_z > 0.0 {
                        let mut pushed_local = p_local;
                        if pen_x <= pen_z {
                            pushed_local.x = sx * surface_x;
                        } else {
                            pushed_local.z = sz * surface_z;
                        }
                        let pushed_world = fp.pos + (fp.rot * pushed_local).as_dvec3();
                        npc.pos.x = pushed_world.x;
                        npc.pos.z = pushed_world.z;
                        clamp_pos_to_ground(&mut npc, voxel_query.as_ref());
                    }

                    if v_push >= HIGH_SPEED_KNOCKDOWN_MPS {
                        let knock_speed = (v_push * 0.85).clamp(2.5, 6.5);
                        let impulse = push_dir * knock_speed + glam::Vec3::Y * 1.1;
                        npc.posture = NpcPosture::KnockedDown;
                        npc.get_up_timer_s = KNOCKDOWN_GET_UP_DELAY_S;
                        npc.lean_dir_rad = push_angle;
                        npc.anim_progress = 0.0;
                        npc.vel = impulse;
                        npc.impulse = impulse;
                        npc.bump_event();
                        active_push = true;
                        break;
                    }

                    // Gentle-to-moderate push: lean progressively before falling down.
                    npc.posture = NpcPosture::Leaning;
                    npc.lean_dir_rad = push_angle;
                    npc.anim_progress = (npc.anim_progress + (0.55 + v_push * 0.45) * dt).min(1.0);
                    let slide_vel = push_dir * v_push.clamp(0.0, 4.5);
                    npc.vel = glam::Vec3::new(slide_vel.x, 0.0, slide_vel.z);
                    npc.impulse = npc.vel;
                    active_push = true;

                    if npc.anim_progress >= 1.0 {
                        let fall_speed = (v_push * 0.55).clamp(1.0, 2.8);
                        npc.posture = NpcPosture::KnockedDown;
                        npc.get_up_timer_s = KNOCKDOWN_GET_UP_DELAY_S;
                        npc.anim_progress = 0.0;
                        npc.vel = push_dir * fall_speed;
                        npc.impulse = npc.vel;
                        npc.bump_event();
                    }
                    break;
                }

                if !active_push && npc.posture == NpcPosture::Leaning {
                    npc.anim_progress = (npc.anim_progress - 1.8 * dt).max(0.0);
                    if npc.anim_progress <= 0.0 {
                        npc.posture = NpcPosture::Standing;
                        npc.anim_progress = 0.0;
                    }
                }
            }
            NpcPosture::KnockedDown => {
                let ground_y = integrate_npc_ground_motion(&mut npc, voxel_query.as_ref(), dt, 6.5);
                let dir = lean_dir_vec(npc.lean_dir_rad);
                let head_world = npc.pos + (dir * HEAD_OFFSET_ALONG_LEAN_M).as_dvec3();
                let torso_world = npc.pos + (dir * TORSO_OFFSET_ALONG_LEAN_M).as_dvec3();

                let mut under_any_vehicle = false;
                let mut crushed = false;
                for fp in &footprints {
                    let head_local = fp.world_to_local(head_world);
                    let torso_local = fp.world_to_local(torso_world);
                    let root_local = fp.world_to_local(npc.pos);

                    let head_left = fp.left_track.contains_xz(head_local.x, head_local.z, 0.14);
                    let head_right = fp.right_track.contains_xz(head_local.x, head_local.z, 0.14);
                    if (head_left || head_right)
                        && head_local.y.abs() < 0.85
                        && (fp.horiz_speed >= TRACK_CRUSH_MIN_SPEED_MPS
                            || head_local.y.abs() < 0.55)
                    {
                        let pop_dir = fp.outward_track_pop_dir(head_left);
                        npc.posture = NpcPosture::DeadCrushed;
                        npc.hp = 0.0;
                        npc.destroyed_zones_mask |= ZONE_BIT_HEAD;
                        npc.anim_progress = 1.0;
                        npc.vel = glam::Vec3::ZERO;
                        npc.impulse = pop_dir * 4.5;
                        npc.corpse_age_s = 0.0;
                        if let Some(gy) = ground_y {
                            npc.pos.y = gy;
                        }
                        npc.bump_event();
                        crushed = true;
                        break;
                    }

                    let torso_left = fp
                        .left_track
                        .contains_xz(torso_local.x, torso_local.z, 0.16);
                    let torso_right =
                        fp.right_track
                            .contains_xz(torso_local.x, torso_local.z, 0.16);
                    if (torso_left || torso_right)
                        && torso_local.y.abs() < 0.85
                        && (fp.horiz_speed >= TRACK_CRUSH_MIN_SPEED_MPS
                            || torso_local.y.abs() < 0.55)
                    {
                        npc.posture = NpcPosture::DeadCrushed;
                        npc.hp = 0.0;
                        npc.anim_progress = 1.0;
                        npc.vel = glam::Vec3::ZERO;
                        npc.impulse = glam::Vec3::ZERO;
                        npc.corpse_age_s = 0.0;
                        if let Some(gy) = ground_y {
                            npc.pos.y = gy;
                        }
                        npc.bump_event();
                        crushed = true;
                        break;
                    }

                    let in_hull = |pt: glam::Vec3| {
                        pt.x.abs() <= fp.half_x + 0.25
                            && pt.z.abs() <= fp.half_z + 0.25
                            && pt.y.abs() < 1.8
                    };
                    if in_hull(root_local) || in_hull(torso_local) || in_hull(head_local) {
                        under_any_vehicle = true;
                        npc.vel.x *= 0.5;
                        npc.vel.z *= 0.5;
                        if let Some(gy) = ground_y {
                            npc.pos.y = gy;
                            npc.vel.y = 0.0;
                        }
                    }
                }

                if !crushed && !under_any_vehicle {
                    npc.get_up_timer_s = (npc.get_up_timer_s - dt).max(0.0);
                    if npc.get_up_timer_s <= 0.0 {
                        npc.posture = NpcPosture::GettingUp;
                        npc.anim_progress = 0.0;
                        npc.vel = glam::Vec3::ZERO;
                        npc.bump_event();
                    }
                }
            }
            NpcPosture::GettingUp => {
                integrate_npc_ground_motion(&mut npc, voxel_query.as_ref(), dt, 10.0);
                let mut interrupted = false;
                for fp in &footprints {
                    let p_local = fp.world_to_local(npc.pos);
                    if p_local.x.abs() <= fp.half_x + 0.42
                        && p_local.z.abs() <= fp.half_z + 0.42
                        && p_local.y.abs() < 1.8
                        && (fp.horiz_speed >= TRACK_CRUSH_MIN_SPEED_MPS
                            || (p_local.x.abs() <= fp.half_x + 0.25
                                && p_local.z.abs() <= fp.half_z + 0.25))
                    {
                        npc.posture = NpcPosture::KnockedDown;
                        npc.get_up_timer_s = KNOCKDOWN_GET_UP_DELAY_S;
                        npc.anim_progress = 0.0;
                        npc.bump_event();
                        interrupted = true;
                        break;
                    }
                }
                if !interrupted {
                    npc.anim_progress = (npc.anim_progress + dt / GET_UP_DURATION_S).min(1.0);
                    if npc.anim_progress >= 1.0 {
                        npc.posture = NpcPosture::Standing;
                        npc.anim_progress = 0.0;
                        npc.vel = glam::Vec3::ZERO;
                        npc.bump_event();
                    }
                }
            }
            NpcPosture::DeadIntact | NpcPosture::DeadCrushed | NpcPosture::DeadTornOpen => {
                let ground_y = integrate_npc_ground_motion(&mut npc, voxel_query.as_ref(), dt, 7.5);
                let head_intact = (npc.destroyed_zones_mask & ZONE_BIT_HEAD) == 0;
                if npc.posture == NpcPosture::DeadIntact || head_intact {
                    let dir = lean_dir_vec(npc.lean_dir_rad);
                    let head_world = npc.pos + (dir * HEAD_OFFSET_ALONG_LEAN_M).as_dvec3();
                    let torso_world = npc.pos + (dir * TORSO_OFFSET_ALONG_LEAN_M).as_dvec3();

                    for fp in &footprints {
                        let head_local = fp.world_to_local(head_world);
                        let head_left = fp.left_track.contains_xz(head_local.x, head_local.z, 0.14);
                        let head_right =
                            fp.right_track.contains_xz(head_local.x, head_local.z, 0.14);
                        if head_intact
                            && (head_left || head_right)
                            && head_local.y.abs() < 0.85
                            && (fp.horiz_speed >= TRACK_CRUSH_MIN_SPEED_MPS
                                || head_local.y.abs() < 0.55)
                        {
                            let pop_dir = fp.outward_track_pop_dir(head_left);
                            if npc.posture == NpcPosture::DeadIntact {
                                npc.posture = NpcPosture::DeadCrushed;
                            }
                            npc.destroyed_zones_mask |= ZONE_BIT_HEAD;
                            npc.anim_progress = 1.0;
                            npc.vel = glam::Vec3::ZERO;
                            npc.impulse = pop_dir * 4.5;
                            if let Some(gy) = ground_y {
                                npc.pos.y = gy;
                            }
                            npc.bump_event();
                            break;
                        }

                        if npc.posture == NpcPosture::DeadIntact {
                            let torso_local = fp.world_to_local(torso_world);
                            let torso_left =
                                fp.left_track
                                    .contains_xz(torso_local.x, torso_local.z, 0.16);
                            let torso_right =
                                fp.right_track
                                    .contains_xz(torso_local.x, torso_local.z, 0.16);
                            if (torso_left || torso_right)
                                && torso_local.y.abs() < 0.85
                                && (fp.horiz_speed >= TRACK_CRUSH_MIN_SPEED_MPS
                                    || torso_local.y.abs() < 0.55)
                            {
                                npc.posture = NpcPosture::DeadCrushed;
                                npc.anim_progress = 1.0;
                                npc.vel = glam::Vec3::ZERO;
                                npc.impulse = glam::Vec3::ZERO;
                                if let Some(gy) = ground_y {
                                    npc.pos.y = gy;
                                }
                                npc.bump_event();
                                break;
                            }
                        }
                    }
                }

                npc.corpse_age_s += dt;
                if npc.corpse_age_s >= CORPSE_LIFETIME_S {
                    despawned_ids.push(npc.npc_id);
                    commands.entity(entity).despawn();
                    continue;
                }
            }
        }

        active_entries.push(npc.to_entry());
    }

    for npc_id in despawned_ids {
        broadcast_sector0(
            &mut packets,
            sessions.iter().copied(),
            &ServerMessage::RagdollNpcDespawn(npc_id),
        );
    }

    if !active_entries.is_empty() && !sessions.is_empty() {
        active_entries.sort_by_key(|e| e.npc_id);
        for chunk in active_entries.chunks(MAX_RAGDOLL_NPCS) {
            broadcast_sector0(
                &mut packets,
                sessions.iter().copied(),
                &ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg {
                    npcs: chunk.to_vec(),
                }),
            );
        }
    }
}
