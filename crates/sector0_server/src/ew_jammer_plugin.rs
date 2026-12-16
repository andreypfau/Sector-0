use std::collections::{HashMap, HashSet};

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{Message, MessageReader, MessageWriter};
use bevy_ecs::prelude::{
    Commands, Component, IntoScheduleConfigs, Local, Query, Res, ResMut, Resource, Single, With,
};
use bevy_ecs::system::SystemParam;
use glam::{DVec3, Quat, Vec3};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_item::{ItemAppExt, Selected, Slots};
use mcrs_minecraft_engine_player::{player_network_id, process_movement};
use mcrs_minecraft_engine_shared::OutboundPlayerPacket;
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::{DimensionView, WorldView};
use mcrs_minecraft_game_mode::PlayerGameMode;
use mcrs_minecraft_item_component::{Count, CustomData};
use mcrs_minecraft_item_table::ItemTable;
use mcrs_minecraft_vanilla_inventory::VanillaInventoryRequests;
use sector0_ballistics::{BoneWorldTransforms, trace_armor_layers};
use sector0_data::geo::{GeoModel, is_destructible_deco_cube};
use sector0_data::vehicle::VehicleSpec;
use sector0_medical::LifeState;
use sector0_protocol::limits::MAX_RADIO_JAMMERS;
use sector0_protocol::messages::{
    ClientMessage, EwJammerConfigMsg, EwJammerEntry, EwJammerMountActionMsg, EwJammerRadioSyncMsg,
    FLAG_ENGINE_DISABLED, FLAG_KNOCKED_OUT, ServerMessage, UavEquipmentActionMsg,
};
use sector0_radio::jamming::{JammerEmitter, compute_uav_jamming};
use sector0_radio::{EwJamMode, PlacementMode, STATION_88_KHZ, clamp_freq_khz};

use crate::add_dimension_scoped_plugin;
use crate::destruct_plugin::{TickBrokenBlocks, raycast_voxels};
use crate::equipment_items::{
    EquipmentRequestSource, ITEM_ID_EW_JAMMER_DOME, OFFHAND_SLOT, auto_grant_spawned_equipment,
    clear_equipment_slot, consume_equipment_item, find_available_equipment_slot,
    place_equipment_in_slot, player_held_equipment_by_data, stack_equipment_id_from_custom_data,
};
use crate::intel_plugin::TEAM_FRIENDLY;
use crate::medical_plugin::PlayerMedical;
use crate::net_bridge::{Sector0ClientPacket, broadcast_sector0};
use crate::vehicle_plugin::{
    Vehicle, VehicleCatalog, VehicleIndex, VehicleOccupant, compute_vehicle_bones,
};

const FIXED_TICK_DT_S: f32 = 0.05;

pub const EW_JAMMER_MAX_HP: f32 = 60.0;
pub const EW_JAMMER_HALF_EXTENTS_M: [f32; 3] = [0.31, 0.23, 0.31];
pub const EW_GROUND_BATTERY_S: f32 = 300.0;
pub const EW_CARRIED_BATTERY_S: f32 = 300.0;
pub const EW_VEHICLE_BACKUP_BATTERY_S: f32 = 240.0;
pub const EW_MAX_MOUNTED_PER_VEHICLE: usize = 2;
pub const EW_ATTACH_MAX_DIST_M: f64 = 4.2;
pub const EW_GROUND_PLACE_MAX_DIST_M: f64 = 3.2;
pub const EW_GROUND_MAX_SLOPE_DEG: f32 = 35.0;
pub const EW_PICKUP_MAX_DIST_M: f64 = 3.2;
pub const EW_CONFIG_MAX_DIST_M: f64 = 3.6;
pub const EW_EYE_SERVER_TOLERANCE_M: f64 = 2.5;
pub const EW_DEFAULT_FREQ_KHZ: u32 = STATION_88_KHZ;
pub const EW_THROW_SPEED_MPS: f32 = 7.5;
const EW_THROW_GRAVITY_MPS2: f32 = 9.81;
const EW_THROW_MAX_AGE_S: f32 = 10.0;

const ACTION_ATTACH_VEHICLE: u8 = 0;
const ACTION_PLACE_GROUND: u8 = 1;
const ACTION_PICK_UP: u8 = 2;
const ACTION_TOGGLE_CARRIED: u8 = 3;
const UAV_ACTION_THROW_EW_JAMMER: u8 = 0;

/// In-flight parabolic `ew_jammer_dome` projectile spawned by `UavEquipmentAction::ThrowEwJammer`.
#[derive(Component, Debug, Clone)]
pub struct ThrownEwJammer {
    pub thrower_entity: Entity,
    pub thrower_net_id: u32,
    pub team_id: u8,
    pub pos: DVec3,
    pub vel: Vec3,
    pub yaw_rad: f32,
    pub mode: EwJamMode,
    pub center_freq_khz: u32,
    pub active: bool,
    pub battery_s: f32,
    pub hp: f32,
    pub age_s: f32,
}

/// Active thrown EW jammer projectiles stepped at 20 Hz in `FixedUpdate`.
#[derive(Resource, Default, Debug)]
pub struct ActiveThrownEwJammers(pub Vec<ThrownEwJammer>);

#[derive(Message, Clone, Copy, Debug)]
pub struct EwJammerDamageEvent {
    pub jammer_id: u32,
    pub damage: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct EwJammerObb {
    pub jammer_id: u32,
    pub attach_vehicle_id: u32,
    pub center: DVec3,
    pub rot: Quat,
    pub half_extents: [f32; 3],
}

#[derive(Debug, Clone)]
pub struct EwJammerRecord {
    pub jammer_id: u32,
    pub owner_entity: Entity,
    pub owner_entity_id: u32,
    pub team_id: u8,
    pub placement: PlacementMode,
    pub active: bool,
    pub mode: EwJamMode,
    pub center_freq_khz: u32,
    pub pos: DVec3,
    pub yaw_rad: f32,
    pub world_normal: Vec3,
    pub attach_vehicle_entity: Option<Entity>,
    pub attach_vehicle_id: u32,
    pub attach_bone: String,
    pub attach_local_pos: [f32; 3],
    pub attach_local_normal: [f32; 3],
    pub battery_s: f32,
    pub using_generator: bool,
    pub hp: f32,
    pub just_destroyed: bool,
    destroyed_sync_sent: bool,
}

impl EwJammerRecord {
    fn safe_normal(&self) -> Vec3 {
        if self.world_normal.is_finite() && self.world_normal.length_squared() > 1e-6 {
            self.world_normal.normalize()
        } else {
            Vec3::Y
        }
    }

    pub fn obb_center(&self) -> DVec3 {
        let n = self.safe_normal();
        self.pos + n.as_dvec3() * f64::from(EW_JAMMER_HALF_EXTENTS_M[1])
    }

    pub fn obb(&self) -> EwJammerObb {
        let n = self.safe_normal();
        let rot = Quat::from_rotation_arc(Vec3::Y, n)
            * Quat::from_rotation_y(finite_f32(self.yaw_rad, 0.0));
        EwJammerObb {
            jammer_id: self.jammer_id,
            attach_vehicle_id: self.attach_vehicle_id,
            center: self.obb_center(),
            rot,
            half_extents: EW_JAMMER_HALF_EXTENTS_M,
        }
    }

    pub fn battery_ratio(&self) -> f32 {
        match self.placement {
            PlacementMode::VehicleMounted => {
                if self.using_generator {
                    -1.0
                } else {
                    (self.battery_s / EW_VEHICLE_BACKUP_BATTERY_S).clamp(0.0, 1.0)
                }
            }
            PlacementMode::GroundDeployed => (self.battery_s / EW_GROUND_BATTERY_S).clamp(0.0, 1.0),
            PlacementMode::Carried => (self.battery_s / EW_CARRIED_BATTERY_S).clamp(0.0, 1.0),
        }
    }

    pub fn to_wire(&self) -> EwJammerEntry {
        EwJammerEntry {
            jammer_id: self.jammer_id,
            owner_entity_id: self.owner_entity_id,
            team_id: self.team_id,
            placement_mode: self.placement as u8,
            active: self.active,
            jam_mode: self.mode as u8,
            center_freq_khz: clamp_freq_khz(self.center_freq_khz),
            half_bw_khz: self.mode.half_bandwidth_khz(),
            pos: self.pos.to_array(),
            yaw_rad: finite_f32(self.yaw_rad, 0.0),
            attach_vehicle_id: self.attach_vehicle_id,
            attach_bone: self.attach_bone.clone(),
            attach_local_pos: self.attach_local_pos,
            attach_local_normal: self.attach_local_normal,
            radius_m: self.mode.effective_radius_m(self.placement),
            battery_ratio: self.battery_ratio(),
            hp_ratio: (self.hp / EW_JAMMER_MAX_HP).clamp(0.0, 1.0),
            just_destroyed: self.just_destroyed,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct CarriedConfig {
    mode: EwJamMode,
    center_freq_khz: u32,
    battery_s: f32,
    hp: f32,
}

impl Default for CarriedConfig {
    fn default() -> Self {
        Self {
            mode: EwJamMode::UavOnly,
            center_freq_khz: EW_DEFAULT_FREQ_KHZ,
            battery_s: EW_CARRIED_BATTERY_S,
            hp: EW_JAMMER_MAX_HP,
        }
    }
}

#[inline]
fn sanitize_battery_s(v: f32, max_s: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, max_s)
    } else {
        max_s
    }
}

#[inline]
fn sanitize_hp(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.1, EW_JAMMER_MAX_HP)
    } else {
        EW_JAMMER_MAX_HP
    }
}

/// Authoritative server registry for carried, ground-deployed, and vehicle-mounted `ew_jammer_dome` units.
#[derive(Resource, Debug)]
pub struct EwJammerRegistry {
    next_id: u32,
    jammers: Vec<EwJammerRecord>,
    carried_configs: HashMap<Entity, CarriedConfig>,
    dirty: bool,
}

impl Default for EwJammerRegistry {
    fn default() -> Self {
        Self {
            next_id: 1,
            jammers: Vec::new(),
            carried_configs: HashMap::new(),
            dirty: false,
        }
    }
}

impl EwJammerRegistry {
    fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }

    #[allow(clippy::too_many_arguments)]
    pub fn mount_system_vehicle_jammer(
        &mut self,
        vehicle_entity: Entity,
        vehicle_id: u32,
        team_id: u8,
        spec: &VehicleSpec,
        geo: &GeoModel,
        vehicle: &Vehicle,
        mode: EwJamMode,
    ) -> u32 {
        let bones = compute_vehicle_bones(geo, spec, vehicle);
        let probe_eye = vehicle.chassis.pos + DVec3::Y * 4.5;
        let hit = raycast_vehicle_surface(
            spec,
            geo,
            vehicle_entity,
            vehicle,
            probe_eye,
            DVec3::NEG_Y,
            5.0,
        );
        let (bone_name, world_pos, world_normal, local_pos, local_normal) = match hit {
            Some(h) => (
                h.bone_name,
                h.world_pos,
                h.world_normal,
                h.local_pos,
                h.local_normal,
            ),
            None => {
                let fallback_bone = if bones.get("turret_shell").is_some() {
                    "turret_shell"
                } else {
                    "hull_body"
                };
                let world_p = vehicle.chassis.pos + DVec3::Y * 2.4;
                let local_p = bones
                    .world_to_bone_local(fallback_bone, world_p)
                    .unwrap_or([0.0, 2.4, 0.0]);
                (
                    fallback_bone.to_owned(),
                    world_p,
                    Vec3::Y,
                    local_p,
                    [0.0, 1.0, 0.0],
                )
            }
        };
        let using_generator =
            (vehicle.damage.state_flags() & (FLAG_ENGINE_DISABLED | FLAG_KNOCKED_OUT)) == 0;
        let id = self.alloc_id();
        self.jammers.push(EwJammerRecord {
            jammer_id: id,
            owner_entity: Entity::PLACEHOLDER,
            owner_entity_id: 0,
            team_id,
            placement: PlacementMode::VehicleMounted,
            active: true,
            mode,
            center_freq_khz: EW_DEFAULT_FREQ_KHZ,
            pos: world_pos,
            yaw_rad: vehicle.turret.yaw_rad,
            world_normal,
            attach_vehicle_entity: Some(vehicle_entity),
            attach_vehicle_id: vehicle_id,
            attach_bone: bone_name,
            attach_local_pos: local_pos,
            attach_local_normal: local_normal,
            battery_s: EW_VEHICLE_BACKUP_BATTERY_S,
            using_generator,
            hp: EW_JAMMER_MAX_HP,
            just_destroyed: false,
            destroyed_sync_sent: false,
        });
        self.dirty = true;
        id
    }

    pub fn jammers(&self) -> &[EwJammerRecord] {
        &self.jammers
    }

    pub fn get_jammer(&self, jammer_id: u32) -> Option<&EwJammerRecord> {
        self.jammers.iter().find(|j| j.jammer_id == jammer_id)
    }

    pub fn active_emitters(&self) -> Vec<JammerEmitter> {
        self.jammers
            .iter()
            .filter(|j| j.active && !j.just_destroyed && j.hp > 0.0 && j.pos.is_finite())
            .map(|j| JammerEmitter {
                id: j.jammer_id,
                team_id: j.team_id,
                pos: j.pos,
                active: true,
                mode: j.mode,
                placement: j.placement,
                center_freq_khz: clamp_freq_khz(j.center_freq_khz),
                half_bw_khz: j.mode.half_bandwidth_khz(),
            })
            .collect()
    }

    pub fn query_uav_jamming(
        &self,
        pos: DVec3,
        uav_team: u8,
        occ_fn: impl Fn(DVec3, DVec3) -> u32,
    ) -> f32 {
        let emitters = self.active_emitters();
        compute_uav_jamming(pos, uav_team, &emitters, occ_fn)
    }

    /// Applies projectile/blast damage to a deployed or mounted jammer. Returns `true` if just destroyed.
    pub fn apply_damage(&mut self, jammer_id: u32, damage: f32) -> bool {
        if !damage.is_finite() || damage <= 0.0 {
            return false;
        }
        let Some(j) = self.jammers.iter_mut().find(|j| {
            j.jammer_id == jammer_id && !j.just_destroyed && j.placement != PlacementMode::Carried
        }) else {
            return false;
        };
        j.hp = (j.hp - damage).max(0.0);
        self.dirty = true;
        if j.hp <= 0.0 {
            j.active = false;
            j.just_destroyed = true;
            true
        } else {
            false
        }
    }

    /// Applies `ExplosionRequest` blast damage to active deployed/mounted jammers within blast radius.
    pub fn apply_explosion_damage(
        &mut self,
        center: DVec3,
        blast_radius_m: f32,
        blast_power: f32,
    ) -> Vec<u32> {
        if !center.is_finite()
            || !blast_radius_m.is_finite()
            || blast_radius_m <= 0.0
            || !blast_power.is_finite()
            || blast_power <= 0.0
        {
            return Vec::new();
        }
        let max_r = f64::from((blast_radius_m * 1.5).min(8.0));
        let mut destroyed = Vec::new();
        for j in &mut self.jammers {
            if j.just_destroyed || j.placement == PlacementMode::Carried || j.hp <= 0.0 {
                continue;
            }
            let dist = j.obb_center().distance(center);
            if !dist.is_finite() || dist > max_r {
                continue;
            }
            let dmg = if dist < 4.0 {
                EW_JAMMER_MAX_HP
            } else {
                let t = ((dist as f32 - 4.0) / 4.0).clamp(0.0, 1.0);
                60.0 - 35.0 * t
            };
            j.hp = (j.hp - dmg).max(0.0);
            self.dirty = true;
            if j.hp <= 0.0 {
                j.active = false;
                j.just_destroyed = true;
                destroyed.push(j.jammer_id);
            }
        }
        destroyed
    }

    pub fn active_jammer_obbs(&self) -> Vec<EwJammerObb> {
        self.jammers
            .iter()
            .filter(|j| {
                !j.just_destroyed
                    && j.hp > 0.0
                    && j.placement != PlacementMode::Carried
                    && j.pos.is_finite()
            })
            .map(EwJammerRecord::obb)
            .collect()
    }

    /// Updates world transforms for all mounted jammers on `vehicle_id` using current tick bones.
    pub fn sync_mounted_poses_from_bones(
        &mut self,
        vehicle_id: u32,
        bones: &BoneWorldTransforms,
        chassis_yaw: f32,
    ) {
        for j in &mut self.jammers {
            if j.placement == PlacementMode::VehicleMounted
                && j.attach_vehicle_id == vehicle_id
                && !j.just_destroyed
                && !apply_mounted_bone_pose(j, bones, chassis_yaw)
            {
                j.hp = 0.0;
                j.active = false;
                j.just_destroyed = true;
                self.dirty = true;
            }
        }
    }

    pub fn vehicle_mounted_count(&self, vehicle_id: u32) -> usize {
        self.jammers
            .iter()
            .filter(|j| {
                j.placement == PlacementMode::VehicleMounted
                    && j.attach_vehicle_id == vehicle_id
                    && !j.just_destroyed
                    && j.hp > 0.0
            })
            .count()
    }

    pub fn vehicle_has_mounted_jammer(&self, vehicle_id: u32) -> bool {
        self.vehicle_mounted_count(vehicle_id) > 0
    }

    pub fn entries(&self) -> Vec<EwJammerEntry> {
        self.jammers
            .iter()
            .take(MAX_RADIO_JAMMERS)
            .map(EwJammerRecord::to_wire)
            .collect()
    }

    pub fn status_summary(&self) -> (usize, usize) {
        let active = self
            .jammers
            .iter()
            .filter(|j| j.active && !j.just_destroyed && j.hp > 0.0)
            .count();
        (active, self.jammers.len())
    }

    pub fn prune_offline_owners(&mut self, live_owners: &HashSet<Entity>) {
        self.carried_configs
            .retain(|owner, _| live_owners.contains(owner));
        let before = self.jammers.len();
        self.jammers.retain(|j| {
            j.placement != PlacementMode::Carried || live_owners.contains(&j.owner_entity)
        });
        if self.jammers.len() != before {
            self.dirty = true;
        }
    }

    fn ensure_carried_mut(
        &mut self,
        player: Entity,
        owner_entity_id: u32,
        pos: DVec3,
        yaw_rad: f32,
    ) -> &mut EwJammerRecord {
        if let Some(idx) = self
            .jammers
            .iter()
            .position(|j| j.placement == PlacementMode::Carried && j.owner_entity == player)
        {
            return &mut self.jammers[idx];
        }
        let cfg = self
            .carried_configs
            .get(&player)
            .copied()
            .unwrap_or_default();
        let jammer_id = self.alloc_id();
        self.jammers.push(EwJammerRecord {
            jammer_id,
            owner_entity: player,
            owner_entity_id,
            team_id: TEAM_FRIENDLY,
            placement: PlacementMode::Carried,
            active: false,
            mode: cfg.mode,
            center_freq_khz: cfg.center_freq_khz,
            pos,
            yaw_rad,
            world_normal: Vec3::Y,
            attach_vehicle_entity: None,
            attach_vehicle_id: 0,
            attach_bone: String::new(),
            attach_local_pos: [0.0; 3],
            attach_local_normal: [0.0, 1.0, 0.0],
            battery_s: sanitize_battery_s(cfg.battery_s, EW_CARRIED_BATTERY_S),
            using_generator: false,
            hp: sanitize_hp(cfg.hp),
            just_destroyed: false,
            destroyed_sync_sent: false,
        });
        self.dirty = true;
        let last = self.jammers.len() - 1;
        &mut self.jammers[last]
    }
}

#[derive(Clone, Default)]
pub struct Sector0EwJammerPlugin;

impl Plugin for Sector0EwJammerPlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            if let Ok(source) = sub_app.allocate_request_source() {
                sub_app.insert_resource(EquipmentRequestSource(source));
            }
            sub_app.init_resource::<EwJammerRegistry>();
            sub_app.init_resource::<ActiveThrownEwJammers>();
            sub_app.add_message::<EwJammerDamageEvent>();
            sub_app.add_systems(
                FixedUpdate,
                (
                    auto_grant_spawned_equipment,
                    process_ew_jammer_packets,
                    step_thrown_ew_jammers,
                    sync_vehicle_ew_flags,
                )
                    .chain()
                    .in_set(TickSet::Simulate)
                    .after(process_movement)
                    .before(crate::vehicle_plugin::process_vehicle_client_packets),
            );
            sub_app.add_systems(
                FixedUpdate,
                step_ew_jammers
                    .in_set(TickSet::Simulate)
                    .after(crate::ballistics_plugin::apply_explosion_jammer_damage)
                    .after(crate::destruct_plugin::process_explosions)
                    .after(crate::medical_plugin::step_medical_simulation),
            );
        });
    }
}

/// Intersects a ray `(ray_origin, ray_dir)` with an oriented jammer OBB (`0.62 x 0.46 x 0.62 m`).
pub fn ray_hit_jammer_obb(
    obb: &EwJammerObb,
    ray_origin: DVec3,
    ray_dir: DVec3,
    max_dist: f64,
) -> Option<(f64, Vec3)> {
    if !ray_origin.is_finite()
        || !ray_dir.is_finite()
        || ray_dir.length_squared() <= 1e-12
        || !max_dist.is_finite()
        || max_dist <= 0.0
        || !obb.center.is_finite()
        || !obb.rot.is_finite()
    {
        return None;
    }
    let dir_d = ray_dir.normalize();
    let inv_rot = obb.rot.normalize().inverse();
    let o_local = inv_rot * (ray_origin - obb.center).as_vec3();
    let d_local = inv_rot * dir_d.as_vec3();

    let mut t_enter = f32::NEG_INFINITY;
    let mut t_exit = f32::INFINITY;
    let mut hit_axis: Option<(usize, f32)> = None;

    for (axis, &h) in obb.half_extents.iter().enumerate() {
        let d = d_local[axis];
        let o = o_local[axis];
        if d.abs() < 1e-8 {
            if o < -h || o > h {
                return None;
            }
            continue;
        }
        let inv_d = 1.0 / d;
        let t1 = (-h - o) * inv_d;
        let t2 = (h - o) * inv_d;
        let (t_min_i, sign_i, t_max_i) = if t1 <= t2 {
            (t1, -1.0_f32, t2)
        } else {
            (t2, 1.0_f32, t1)
        };
        if t_min_i > t_enter {
            t_enter = t_min_i;
            hit_axis = Some((axis, sign_i));
        }
        t_exit = t_exit.min(t_max_i);
        if t_enter > t_exit {
            return None;
        }
    }

    if t_exit <= 1e-5 || t_enter < -0.02 || f64::from(t_enter.max(0.0)) > max_dist {
        return None;
    }

    let n_local = match hit_axis {
        Some((0, s)) => Vec3::new(s, 0.0, 0.0),
        Some((1, s)) => Vec3::new(0.0, s, 0.0),
        Some((_, s)) => Vec3::new(0.0, 0.0, s),
        None => return None,
    };
    let n_world = (obb.rot.normalize() * n_local).normalize_or(Vec3::Y);
    Some((f64::from(t_enter.max(0.0)), n_world))
}

fn finite_f32(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

fn look_dir_to_yaw(dir: Vec3) -> f32 {
    if dir.x.is_finite() && dir.z.is_finite() && (dir.x * dir.x + dir.z * dir.z) > 1e-6 {
        (-dir.x).atan2(-dir.z)
    } else {
        0.0
    }
}

fn is_mountable_geo_bone(bone_name: &str) -> bool {
    let lower = bone_name.to_ascii_lowercase();
    !(lower.contains("wheel")
        || lower.contains("track")
        || lower.contains("idler")
        || lower.contains("sprocket")
        || lower.contains("barrel")
        || lower.contains("rcws")
        || lower.starts_with("door_")
        || lower.starts_with("radio_"))
}

struct VehicleSurfaceHit {
    vehicle_entity: Entity,
    vehicle_id: u32,
    bone_name: String,
    world_pos: DVec3,
    world_normal: Vec3,
    local_pos: [f32; 3],
    local_normal: [f32; 3],
    dist: f64,
}

fn raycast_vehicle_surface(
    spec: &VehicleSpec,
    geo: &GeoModel,
    v_entity: Entity,
    v: &Vehicle,
    eye_pos: DVec3,
    ray_dir: DVec3,
    max_dist: f64,
) -> Option<VehicleSurfaceHit> {
    let bones = compute_vehicle_bones(geo, spec, v);
    let hits = trace_armor_layers(spec, &bones, eye_pos, ray_dir);
    for hit in hits {
        let dist = hit.entry_world.distance(eye_pos);
        if f64::from(hit.t_enter) > max_dist || dist > max_dist {
            break;
        }
        if hit.normal_world.y < -0.3 {
            continue;
        }
        let Some(plate) = spec.armor_plates.get(hit.plate_index) else {
            continue;
        };
        let bone_name = plate.parent_bone.clone();
        let Some(local_pos) = bones.world_to_bone_local(&bone_name, hit.entry_world) else {
            continue;
        };
        let local_normal = bones
            .world_normal_to_bone_local(&bone_name, hit.normal_world)
            .unwrap_or([0.0, 1.0, 0.0]);
        return Some(VehicleSurfaceHit {
            vehicle_entity: v_entity,
            vehicle_id: v.id,
            bone_name,
            world_pos: hit.entry_world,
            world_normal: hit.normal_world,
            local_pos,
            local_normal,
            dist,
        });
    }

    // Fallback to structural GeoModel cubes for unplated vehicle surfaces.
    let dir_f = ray_dir.normalize().as_vec3();
    let mut best: Option<VehicleSurfaceHit> = None;
    for bone in &geo.bones {
        if !is_mountable_geo_bone(&bone.name) {
            continue;
        }
        let Some(bone_mat) = bones.get(&bone.name) else {
            continue;
        };
        if !bone_mat.is_finite() || bone_mat.determinant().abs() < 1e-12 {
            continue;
        }
        let inv = bone_mat.inverse();
        let o_bone = inv.transform_point3(eye_pos.as_vec3());
        let d_bone = inv.transform_vector3(dir_f);
        for cube in &bone.cubes {
            if is_destructible_deco_cube(&bone.name, cube) {
                continue;
            }
            let min = Vec3::from_array(cube.origin);
            let max = min + Vec3::from_array(cube.size);
            let Some((t_hit, n_bone)) = ray_aabb_with_normal(o_bone, d_bone, min, max) else {
                continue;
            };
            let hit_world = eye_pos + ray_dir.normalize() * f64::from(t_hit);
            let dist = hit_world.distance(eye_pos);
            if dist > max_dist {
                continue;
            }
            let n_world = bone_mat.transform_vector3(n_bone).normalize_or(Vec3::Y);
            if n_world.y < -0.3 {
                continue;
            }
            if best.as_ref().is_none_or(|b| dist < b.dist)
                && let Some(local_pos) = bones.world_to_bone_local(&bone.name, hit_world)
            {
                let local_normal = bones
                    .world_normal_to_bone_local(&bone.name, n_world)
                    .unwrap_or([0.0, 1.0, 0.0]);
                best = Some(VehicleSurfaceHit {
                    vehicle_entity: v_entity,
                    vehicle_id: v.id,
                    bone_name: bone.name.clone(),
                    world_pos: hit_world,
                    world_normal: n_world,
                    local_pos,
                    local_normal,
                    dist,
                });
            }
        }
    }
    best
}

pub(crate) fn ray_aabb_with_normal(o: Vec3, d: Vec3, min: Vec3, max: Vec3) -> Option<(f32, Vec3)> {
    let mut t_enter = f32::NEG_INFINITY;
    let mut t_exit = f32::INFINITY;
    let mut hit_axis: Option<(usize, f32)> = None;
    for axis in 0..3 {
        let da = d[axis];
        let oa = o[axis];
        if da.abs() < 1e-8 {
            if oa < min[axis] || oa > max[axis] {
                return None;
            }
            continue;
        }
        let inv_d = 1.0 / da;
        let t1 = (min[axis] - oa) * inv_d;
        let t2 = (max[axis] - oa) * inv_d;
        let (t_min_i, sign_i, t_max_i) = if t1 <= t2 {
            (t1, -1.0_f32, t2)
        } else {
            (t2, 1.0_f32, t1)
        };
        if t_min_i > t_enter {
            t_enter = t_min_i;
            hit_axis = Some((axis, sign_i));
        }
        t_exit = t_exit.min(t_max_i);
        if t_enter > t_exit {
            return None;
        }
    }
    if t_exit <= 1e-5 || t_enter < -0.02 {
        return None;
    }
    let n = match hit_axis {
        Some((0, s)) => Vec3::new(s, 0.0, 0.0),
        Some((1, s)) => Vec3::new(0.0, s, 0.0),
        Some((_, s)) => Vec3::new(0.0, 0.0, s),
        None => return None,
    };
    Some((t_enter.max(0.0), n))
}

type EwPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        &'static Transform,
        Option<&'static VehicleOccupant>,
        Option<&'static PlayerMedical>,
        Option<&'static Slots>,
        Option<&'static Selected>,
        Option<&'static PlayerGameMode>,
    ),
    With<Player>,
>;

#[derive(SystemParam)]
struct EwPacketContext<'w, 's> {
    dimension: Single<'w, 's, Entity, With<Dimension>>,
    world_view: WorldView<'w, 's>,
    blocks: Option<Res<'w, Blocks>>,
    tick_broken: Res<'w, TickBrokenBlocks>,
    catalog: Res<'w, VehicleCatalog>,
    index: Res<'w, VehicleIndex>,
    custom_data: Query<'w, 's, &'static CustomData>,
    counts: Query<'w, 's, &'static Count>,
    table: Option<Res<'w, ItemTable>>,
    vanilla_requests: Option<Res<'w, VanillaInventoryRequests>>,
    fallback_source: Option<Res<'w, EquipmentRequestSource>>,
}

/// Per-player slot overrides accumulated within one packet-processing pass so deferred `Commands`
/// mutations are visible to subsequent packets on the same tick.
type TickSlotOverlay = HashMap<Entity, HashMap<u16, Option<&'static str>>>;

fn held_slot_index(selected: Option<&Selected>) -> Option<u16> {
    let slot = selected.map_or(0, |s| s.0);
    (slot < 9).then_some(u16::from(slot))
}

fn held_equipment_in_tick(
    player: Entity,
    slots: Option<&Slots>,
    selected: Option<&Selected>,
    custom_data: &Query<&CustomData>,
    slot_overlay: &TickSlotOverlay,
) -> Option<&'static str> {
    let slots = slots?;
    let slot = held_slot_index(selected)?;
    if let Some(overridden) = slot_overlay.get(&player).and_then(|m| m.get(&slot)) {
        return *overridden;
    }
    let stack = slots.get(usize::from(slot))?;
    custom_data
        .get(stack)
        .ok()
        .and_then(stack_equipment_id_from_custom_data)
}

fn is_slot_occupied_in_tick(
    player: Entity,
    slot: u16,
    slots: &Slots,
    slot_overlay: &TickSlotOverlay,
) -> bool {
    if let Some(overridden) = slot_overlay.get(&player).and_then(|m| m.get(&slot)) {
        return overridden.is_some();
    }
    slots.get(usize::from(slot)).is_some()
}

#[allow(clippy::too_many_arguments)]
fn consume_held_jammer_slot(
    player: Entity,
    slots: Option<&Slots>,
    selected: Option<&Selected>,
    game_mode: Option<&PlayerGameMode>,
    ctx: &EwPacketContext<'_, '_>,
    slot_overlay: &mut TickSlotOverlay,
    commands: &mut Commands,
) -> bool {
    let Some(_slots) = slots else {
        return false;
    };
    let Some(slot_u16) = held_slot_index(selected) else {
        return false;
    };
    let Ok(slot_u8) = u8::try_from(slot_u16) else {
        return false;
    };
    if held_equipment_in_tick(player, slots, selected, &ctx.custom_data, slot_overlay)
        != Some(ITEM_ID_EW_JAMMER_DOME)
    {
        return false;
    }
    if !clear_equipment_slot(
        player,
        slot_u8,
        game_mode,
        ctx.table.is_some(),
        ctx.vanilla_requests.is_some(),
        ctx.fallback_source.as_deref().map(|r| r.0),
        commands,
    ) {
        return false;
    }
    slot_overlay
        .entry(player)
        .or_default()
        .insert(slot_u16, None);
    true
}

#[allow(clippy::too_many_arguments)]
fn process_ew_jammer_packets(
    mut reader: MessageReader<Sector0ClientPacket>,
    mut registry: ResMut<EwJammerRegistry>,
    mut thrown: ResMut<ActiveThrownEwJammers>,
    mut vehicles: Query<(Entity, &mut Vehicle)>,
    players: EwPlayerQuery<'_, '_>,
    ctx: EwPacketContext<'_, '_>,
    mut commands: Commands,
) {
    let view = ctx.world_view.get(*ctx.dimension);
    let mut slot_overlay = TickSlotOverlay::new();
    for pkt in reader.read() {
        match &pkt.message {
            ClientMessage::EwJammerConfig(msg) => {
                handle_ew_config(
                    pkt.entity,
                    msg,
                    &mut registry,
                    &players,
                    &ctx.custom_data,
                    &slot_overlay,
                );
            }
            ClientMessage::EwJammerMountAction(msg) => {
                handle_ew_mount_action(
                    pkt.entity,
                    msg,
                    &mut registry,
                    &mut vehicles,
                    &players,
                    &ctx,
                    view.as_ref(),
                    &mut slot_overlay,
                    &mut commands,
                );
            }
            ClientMessage::UavEquipmentAction(msg) if msg.action == UAV_ACTION_THROW_EW_JAMMER => {
                handle_throw_ew_jammer(
                    pkt.entity,
                    msg,
                    &mut registry,
                    &mut thrown,
                    &vehicles,
                    &players,
                    &ctx,
                    &mut slot_overlay,
                    &mut commands,
                );
            }
            _ => {}
        }
    }
}

fn handle_ew_config(
    player: Entity,
    msg: &EwJammerConfigMsg,
    registry: &mut EwJammerRegistry,
    players: &EwPlayerQuery<'_, '_>,
    custom_data: &Query<&CustomData>,
    slot_overlay: &TickSlotOverlay,
) {
    let Ok(mode) = EwJamMode::try_from(msg.jam_mode) else {
        return;
    };
    let Ok((_, owner, tf, occ, med, slots, selected, _)) = players.get(player) else {
        return;
    };
    if med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
        return;
    }
    let freq = clamp_freq_khz(msg.center_freq_khz);
    let own_carried_id = registry
        .jammers
        .iter()
        .find(|j| j.placement == PlacementMode::Carried && j.owner_entity == player)
        .map(|j| j.jammer_id);

    if msg.jammer_id == 0 || Some(msg.jammer_id) == own_carried_id {
        if occ.is_some() {
            return;
        }
        let holding = held_equipment_in_tick(player, slots, selected, custom_data, slot_overlay)
            == Some(ITEM_ID_EW_JAMMER_DOME);
        if !holding {
            return;
        }
        let net_id = player_network_id(owner.0) as u32;
        let player_pos = DVec3::new(tf.translation.x, tf.translation.y + 1.1, tf.translation.z);
        let yaw_rad = tf.rotation.yaw().to_radians();
        let rec = registry.ensure_carried_mut(player, net_id, player_pos, yaw_rad);
        rec.mode = mode;
        rec.center_freq_khz = freq;
        rec.active = msg.active && rec.battery_s > 0.0;
        let cfg = CarriedConfig {
            mode,
            center_freq_khz: freq,
            battery_s: rec.battery_s,
            hp: sanitize_hp(rec.hp),
        };
        registry.carried_configs.insert(player, cfg);
        registry.dirty = true;
        return;
    }

    let eye = DVec3::new(tf.translation.x, tf.translation.y + 1.62, tf.translation.z);
    let body = DVec3::new(tf.translation.x, tf.translation.y + 1.0, tf.translation.z);
    let Some(j) = registry
        .jammers
        .iter_mut()
        .find(|j| j.jammer_id == msg.jammer_id && !j.just_destroyed && j.hp > 0.0)
    else {
        return;
    };
    if j.placement == PlacementMode::Carried {
        return;
    }
    let dist = j.obb_center().distance(eye).min(j.pos.distance(body));
    if !dist.is_finite() || dist > EW_CONFIG_MAX_DIST_M {
        return;
    }
    j.mode = mode;
    j.center_freq_khz = freq;
    j.active = msg.active && (j.using_generator || j.battery_s > 0.0);
    registry.dirty = true;
}

#[allow(clippy::too_many_arguments)]
fn handle_ew_mount_action(
    player: Entity,
    msg: &EwJammerMountActionMsg,
    registry: &mut EwJammerRegistry,
    vehicles: &mut Query<(Entity, &mut Vehicle)>,
    players: &EwPlayerQuery<'_, '_>,
    ctx: &EwPacketContext<'_, '_>,
    view: Option<&DimensionView<'_>>,
    slot_overlay: &mut TickSlotOverlay,
    commands: &mut Commands,
) {
    let Ok((_, owner, tf, occ, med, slots, selected, game_mode)) = players.get(player) else {
        return;
    };
    if occ.is_some() || med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
        return;
    }
    let net_id = player_network_id(owner.0) as u32;
    let eye = DVec3::from_array(msg.eye_pos);
    let look_raw = Vec3::from_array(msg.look_dir);
    if !eye.is_finite() || !look_raw.is_finite() {
        return;
    }
    let server_eye = DVec3::new(tf.translation.x, tf.translation.y + 1.62, tf.translation.z);
    let eye_delta = eye.distance(server_eye);
    if matches!(
        msg.action,
        ACTION_ATTACH_VEHICLE | ACTION_PLACE_GROUND | ACTION_PICK_UP
    ) && (!eye_delta.is_finite() || eye_delta > EW_EYE_SERVER_TOLERANCE_M)
    {
        return;
    }
    let look = look_raw.normalize_or_zero();

    match msg.action {
        ACTION_TOGGLE_CARRIED => {
            let holding =
                held_equipment_in_tick(player, slots, selected, &ctx.custom_data, slot_overlay)
                    == Some(ITEM_ID_EW_JAMMER_DOME);
            if !holding {
                return;
            }
            let pos = DVec3::new(tf.translation.x, tf.translation.y + 1.1, tf.translation.z);
            let yaw = tf.rotation.yaw().to_radians();
            let rec = registry.ensure_carried_mut(player, net_id, pos, yaw);
            rec.active = !rec.active && rec.battery_s > 0.0;
            registry.dirty = true;
        }
        ACTION_ATTACH_VEHICLE => {
            if look.length_squared() <= 1e-8 {
                return;
            }
            if held_equipment_in_tick(player, slots, selected, &ctx.custom_data, slot_overlay)
                != Some(ITEM_ID_EW_JAMMER_DOME)
            {
                return;
            }
            let ray_dir = look.as_dvec3();
            let mut best_hit: Option<VehicleSurfaceHit> = None;
            if msg.vehicle_id > 0 {
                if let Some(&veh_entity) = ctx.index.0.get(&msg.vehicle_id)
                    && let Ok((_, v)) = vehicles.get(veh_entity)
                    && !v.damage.knocked_out
                    && registry.vehicle_mounted_count(v.id) < EW_MAX_MOUNTED_PER_VEHICLE
                    && let (Some(spec), Some(geo)) =
                        (ctx.catalog.get(&v.spec_id), ctx.catalog.geo(&v.spec_id))
                {
                    best_hit = raycast_vehicle_surface(
                        spec,
                        geo,
                        veh_entity,
                        v,
                        eye,
                        ray_dir,
                        EW_ATTACH_MAX_DIST_M,
                    );
                }
            } else {
                for (veh_entity, v) in vehicles.iter() {
                    if v.damage.knocked_out
                        || registry.vehicle_mounted_count(v.id) >= EW_MAX_MOUNTED_PER_VEHICLE
                        || v.chassis.pos.distance_squared(eye) > 144.0
                    {
                        continue;
                    }
                    let (Some(spec), Some(geo)) =
                        (ctx.catalog.get(&v.spec_id), ctx.catalog.geo(&v.spec_id))
                    else {
                        continue;
                    };
                    if let Some(hit) = raycast_vehicle_surface(
                        spec,
                        geo,
                        veh_entity,
                        v,
                        eye,
                        ray_dir,
                        EW_ATTACH_MAX_DIST_M,
                    ) && best_hit.as_ref().is_none_or(|b| hit.dist < b.dist)
                    {
                        best_hit = Some(hit);
                    }
                }
            }
            let Some(hit) = best_hit else {
                return;
            };
            if !consume_held_jammer_slot(
                player,
                slots,
                selected,
                game_mode,
                ctx,
                slot_overlay,
                commands,
            ) {
                return;
            }
            let (cfg, active) = take_carried_jammer_state(registry, player);
            deploy_vehicle_mounted_jammer(
                registry,
                vehicles,
                player,
                net_id,
                TEAM_FRIENDLY,
                hit,
                look_dir_to_yaw(look),
                cfg.mode,
                cfg.center_freq_khz,
                active,
                cfg.battery_s,
                cfg.hp,
            );
        }
        ACTION_PLACE_GROUND => {
            if look.length_squared() <= 1e-8 {
                return;
            }
            if held_equipment_in_tick(player, slots, selected, &ctx.custom_data, slot_overlay)
                != Some(ITEM_ID_EW_JAMMER_DOME)
            {
                return;
            }
            let (Some(dim_view), Some(blocks_ref)) = (view, ctx.blocks.as_deref()) else {
                return;
            };
            let Some(hit) = raycast_voxels(
                dim_view,
                blocks_ref,
                Some(&ctx.tick_broken.0),
                eye,
                look.as_dvec3(),
                EW_GROUND_PLACE_MAX_DIST_M,
            ) else {
                return;
            };
            let min_normal_y = EW_GROUND_MAX_SLOPE_DEG.to_radians().cos();
            if hit.dist > EW_GROUND_PLACE_MAX_DIST_M || hit.normal.y < min_normal_y {
                return;
            }
            if !consume_held_jammer_slot(
                player,
                slots,
                selected,
                game_mode,
                ctx,
                slot_overlay,
                commands,
            ) {
                return;
            }
            let (cfg, active) = take_carried_jammer_state(registry, player);
            deploy_ground_jammer(
                registry,
                player,
                net_id,
                TEAM_FRIENDLY,
                hit.pos,
                look_dir_to_yaw(look),
                hit.normal.normalize_or(Vec3::Y),
                cfg.mode,
                cfg.center_freq_khz,
                active,
                cfg.battery_s,
                cfg.hp,
            );
        }
        ACTION_PICK_UP => {
            let pickup_reach = |placement: PlacementMode| -> f64 {
                if placement == PlacementMode::VehicleMounted {
                    EW_ATTACH_MAX_DIST_M
                } else {
                    EW_PICKUP_MAX_DIST_M
                }
            };
            let picked_idx = if msg.target_jammer_id > 0 {
                registry.jammers.iter().position(|j| {
                    j.jammer_id == msg.target_jammer_id
                        && j.placement != PlacementMode::Carried
                        && !j.just_destroyed
                        && j.hp > 0.0
                        && j.obb_center().distance(eye).min(j.pos.distance(eye))
                            <= pickup_reach(j.placement)
                })
            } else if look.length_squared() > 1e-8 {
                let ray_dir = look.as_dvec3();
                registry
                    .jammers
                    .iter()
                    .enumerate()
                    .filter(|(_, j)| {
                        j.placement != PlacementMode::Carried && !j.just_destroyed && j.hp > 0.0
                    })
                    .filter_map(|(idx, j)| {
                        ray_hit_jammer_obb(&j.obb(), eye, ray_dir, pickup_reach(j.placement))
                            .map(|(t, _)| (idx, t))
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(idx, _)| idx)
            } else {
                None
            };
            let Some(idx) = picked_idx else {
                return;
            };
            if let Some(s) = slots {
                let preferred = selected.map(|sel| sel.0);
                let Some(target_slot) = find_available_equipment_slot(preferred, |slot_idx| {
                    is_slot_occupied_in_tick(player, slot_idx, s, slot_overlay)
                }) else {
                    return;
                };
                if !place_equipment_in_slot(
                    player,
                    ITEM_ID_EW_JAMMER_DOME,
                    target_slot,
                    game_mode,
                    ctx.table.as_deref(),
                    ctx.vanilla_requests.is_some(),
                    ctx.fallback_source.as_deref().map(|r| r.0),
                    commands,
                ) {
                    return;
                }
                slot_overlay
                    .entry(player)
                    .or_default()
                    .insert(target_slot, Some(ITEM_ID_EW_JAMMER_DOME));
            }
            let removed = registry.jammers.remove(idx);
            if removed.placement == PlacementMode::VehicleMounted
                && let Some(veh_ent) = removed.attach_vehicle_entity
                && let Ok((_, mut v)) = vehicles.get_mut(veh_ent)
            {
                v.ew_jammer_mounted = registry.vehicle_has_mounted_jammer(v.id);
            }
            // Preserve remaining battery and HP across pickup to stop free recharge/repair exploits.
            registry.carried_configs.insert(
                player,
                CarriedConfig {
                    mode: removed.mode,
                    center_freq_khz: removed.center_freq_khz,
                    battery_s: sanitize_battery_s(removed.battery_s, EW_CARRIED_BATTERY_S),
                    hp: sanitize_hp(removed.hp),
                },
            );
            registry.dirty = true;
        }
        _ => {}
    }
}

fn take_carried_jammer_state(
    registry: &mut EwJammerRegistry,
    player: Entity,
) -> (CarriedConfig, bool) {
    if let Some(pos) = registry
        .jammers
        .iter()
        .position(|j| j.placement == PlacementMode::Carried && j.owner_entity == player)
    {
        let rec = registry.jammers.remove(pos);
        registry.dirty = true;
        let taken = CarriedConfig {
            mode: rec.mode,
            center_freq_khz: rec.center_freq_khz,
            battery_s: sanitize_battery_s(rec.battery_s, EW_CARRIED_BATTERY_S),
            hp: sanitize_hp(rec.hp),
        };
        // Reset defaults to full battery/HP so any newly crafted/spawned jammer starts fresh.
        registry.carried_configs.insert(
            player,
            CarriedConfig {
                mode: rec.mode,
                center_freq_khz: rec.center_freq_khz,
                battery_s: EW_CARRIED_BATTERY_S,
                hp: EW_JAMMER_MAX_HP,
            },
        );
        return (taken, rec.active && taken.battery_s > 0.0);
    }
    let cfg = registry
        .carried_configs
        .get(&player)
        .copied()
        .unwrap_or_default();
    let taken = CarriedConfig {
        mode: cfg.mode,
        center_freq_khz: cfg.center_freq_khz,
        battery_s: sanitize_battery_s(cfg.battery_s, EW_CARRIED_BATTERY_S),
        hp: sanitize_hp(cfg.hp),
    };
    if let Some(stored) = registry.carried_configs.get_mut(&player) {
        stored.battery_s = EW_CARRIED_BATTERY_S;
        stored.hp = EW_JAMMER_MAX_HP;
    }
    (taken, false)
}

#[allow(clippy::too_many_arguments)]
fn deploy_vehicle_mounted_jammer(
    registry: &mut EwJammerRegistry,
    vehicles: &mut Query<(Entity, &mut Vehicle)>,
    owner_entity: Entity,
    owner_entity_id: u32,
    team_id: u8,
    hit: VehicleSurfaceHit,
    yaw_rad: f32,
    mode: EwJamMode,
    center_freq_khz: u32,
    active: bool,
    battery_s: f32,
    hp: f32,
) {
    let using_generator = vehicles.get(hit.vehicle_entity).ok().is_some_and(|(_, v)| {
        (v.damage.state_flags() & (FLAG_ENGINE_DISABLED | FLAG_KNOCKED_OUT)) == 0
    });
    let battery_s = sanitize_battery_s(battery_s, EW_VEHICLE_BACKUP_BATTERY_S);
    let hp = sanitize_hp(hp);
    let id = registry.alloc_id();
    registry.jammers.push(EwJammerRecord {
        jammer_id: id,
        owner_entity,
        owner_entity_id,
        team_id,
        placement: PlacementMode::VehicleMounted,
        active: active && (using_generator || battery_s > 0.0),
        mode,
        center_freq_khz,
        pos: hit.world_pos,
        yaw_rad,
        world_normal: hit.world_normal,
        attach_vehicle_entity: Some(hit.vehicle_entity),
        attach_vehicle_id: hit.vehicle_id,
        attach_bone: hit.bone_name,
        attach_local_pos: hit.local_pos,
        attach_local_normal: hit.local_normal,
        battery_s,
        using_generator,
        hp,
        just_destroyed: false,
        destroyed_sync_sent: false,
    });
    if let Ok((_, mut v)) = vehicles.get_mut(hit.vehicle_entity) {
        v.ew_jammer_mounted = true;
    }
    registry.dirty = true;
}

#[allow(clippy::too_many_arguments)]
fn deploy_ground_jammer(
    registry: &mut EwJammerRegistry,
    owner_entity: Entity,
    owner_entity_id: u32,
    team_id: u8,
    pos: DVec3,
    yaw_rad: f32,
    world_normal: Vec3,
    mode: EwJamMode,
    center_freq_khz: u32,
    active: bool,
    battery_s: f32,
    hp: f32,
) {
    let battery_s = sanitize_battery_s(battery_s, EW_GROUND_BATTERY_S);
    let hp = sanitize_hp(hp);
    let id = registry.alloc_id();
    registry.jammers.push(EwJammerRecord {
        jammer_id: id,
        owner_entity,
        owner_entity_id,
        team_id,
        placement: PlacementMode::GroundDeployed,
        active: active && battery_s > 0.0,
        mode,
        center_freq_khz,
        pos,
        yaw_rad,
        world_normal,
        attach_vehicle_entity: None,
        attach_vehicle_id: 0,
        attach_bone: String::new(),
        attach_local_pos: [0.0; 3],
        attach_local_normal: [0.0, 1.0, 0.0],
        battery_s,
        using_generator: false,
        hp,
        just_destroyed: false,
        destroyed_sync_sent: false,
    });
    registry.dirty = true;
}

fn find_unspent_jammer_slot(
    player: Entity,
    slots: &Slots,
    selected: Option<&Selected>,
    custom_data: &Query<&CustomData>,
    slot_overlay: &TickSlotOverlay,
) -> Option<u16> {
    let mut order: Vec<u16> = Vec::with_capacity(37);
    if let Some(sel) = held_slot_index(selected) {
        order.push(sel);
    }
    order.push(OFFHAND_SLOT as u16);
    for idx in 0..36_u16 {
        if !order.contains(&idx) {
            order.push(idx);
        }
    }
    for idx in order {
        if let Some(overridden) = slot_overlay.get(&player).and_then(|m| m.get(&idx)) {
            if *overridden == Some(ITEM_ID_EW_JAMMER_DOME) {
                return Some(idx);
            }
            continue;
        }
        if let Some(stack) = slots.get(usize::from(idx))
            && custom_data
                .get(stack)
                .ok()
                .and_then(stack_equipment_id_from_custom_data)
                == Some(ITEM_ID_EW_JAMMER_DOME)
        {
            return Some(idx);
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn handle_throw_ew_jammer(
    player: Entity,
    msg: &UavEquipmentActionMsg,
    registry: &mut EwJammerRegistry,
    thrown: &mut ActiveThrownEwJammers,
    vehicles: &Query<(Entity, &mut Vehicle)>,
    players: &EwPlayerQuery<'_, '_>,
    ctx: &EwPacketContext<'_, '_>,
    slot_overlay: &mut TickSlotOverlay,
    commands: &mut Commands,
) {
    let Ok((_, owner, tf, occ, med, slots, selected, _)) = players.get(player) else {
        return;
    };
    if med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
        return;
    }
    if let Some(occ) = occ {
        let is_enclosed = vehicles
            .get(occ.vehicle_entity)
            .ok()
            .and_then(|(_, v)| ctx.catalog.get(&v.spec_id))
            .and_then(|spec| spec.seats.iter().find(|s| s.id == occ.seat_id))
            .is_none_or(|s| s.is_enclosed);
        if is_enclosed {
            return;
        }
    }
    let Some(slots) = slots else {
        return;
    };
    let eye = DVec3::from_array(msg.eye_pos);
    let look_raw = Vec3::from_array(msg.look_dir);
    if !eye.is_finite() || !look_raw.is_finite() || look_raw.length_squared() <= 1e-8 {
        return;
    }
    let server_eye = DVec3::new(tf.translation.x, tf.translation.y + 1.62, tf.translation.z);
    let eye_ok = eye.distance(server_eye) <= EW_EYE_SERVER_TOLERANCE_M
        || occ
            .and_then(|o| vehicles.get(o.vehicle_entity).ok())
            .is_some_and(|(_, v)| eye.distance(v.chassis.pos) <= 4.5);
    if !eye_ok {
        return;
    }

    let Some(consume_slot) =
        find_unspent_jammer_slot(player, slots, selected, &ctx.custom_data, slot_overlay)
    else {
        return;
    };
    if !consume_equipment_item(
        player,
        ITEM_ID_EW_JAMMER_DOME,
        1,
        Some(consume_slot),
        slots,
        &ctx.custom_data,
        &ctx.counts,
        commands,
    ) {
        return;
    }
    slot_overlay
        .entry(player)
        .or_default()
        .insert(consume_slot, None);

    let (cfg, _) = take_carried_jammer_state(registry, player);
    let look = look_raw.normalize();
    let loft = 0.22 * (1.0 - look.y.abs()).max(0.0);
    let dir = (look + Vec3::Y * loft).normalize_or(look);
    let net_id = player_network_id(owner.0) as u32;

    thrown.0.push(ThrownEwJammer {
        thrower_entity: player,
        thrower_net_id: net_id,
        team_id: TEAM_FRIENDLY,
        pos: eye,
        vel: dir * EW_THROW_SPEED_MPS,
        yaw_rad: look_dir_to_yaw(look),
        mode: cfg.mode,
        center_freq_khz: cfg.center_freq_khz,
        active: cfg.battery_s > 0.0,
        battery_s: cfg.battery_s,
        hp: cfg.hp,
        age_s: 0.0,
    });
}

#[allow(clippy::too_many_arguments)]
fn step_thrown_ew_jammers(
    dimension: Single<Entity, With<Dimension>>,
    world_view: WorldView,
    blocks: Option<Res<Blocks>>,
    tick_broken: Res<TickBrokenBlocks>,
    catalog: Res<VehicleCatalog>,
    mut registry: ResMut<EwJammerRegistry>,
    mut thrown: ResMut<ActiveThrownEwJammers>,
    mut vehicles: Query<(Entity, &mut Vehicle)>,
) {
    if thrown.0.is_empty() {
        return;
    }
    let dt = FIXED_TICK_DT_S;
    let dt_f64 = f64::from(dt);
    let view = world_view.get(*dimension);
    let min_normal_y = EW_GROUND_MAX_SLOPE_DEG.to_radians().cos();

    let mut idx = 0;
    while idx < thrown.0.len() {
        let remove = {
            let proj = &mut thrown.0[idx];
            let prev_pos = proj.pos;
            let next_pos = prev_pos
                + proj.vel.as_dvec3() * dt_f64
                + DVec3::new(
                    0.0,
                    -0.5 * f64::from(EW_THROW_GRAVITY_MPS2) * dt_f64 * dt_f64,
                    0.0,
                );
            proj.vel.y -= EW_THROW_GRAVITY_MPS2 * dt;
            proj.age_s += dt;

            let seg = next_pos - prev_pos;
            let seg_len = seg.length();
            if seg_len <= 1e-8 || !seg_len.is_finite() {
                proj.age_s >= EW_THROW_MAX_AGE_S
            } else {
                let seg_dir = seg / seg_len;
                let voxel_hit = view.as_ref().zip(blocks.as_deref()).and_then(|(dv, b)| {
                    raycast_voxels(dv, b, Some(&tick_broken.0), prev_pos, seg_dir, seg_len)
                });
                let max_veh_dist = voxel_hit.map_or(seg_len, |vh| vh.dist);

                let mut best_veh: Option<VehicleSurfaceHit> = None;
                for (veh_entity, v) in vehicles.iter() {
                    if v.damage.knocked_out
                        || registry.vehicle_mounted_count(v.id) >= EW_MAX_MOUNTED_PER_VEHICLE
                        || v.chassis.pos.distance_squared(prev_pos) > 225.0
                    {
                        continue;
                    }
                    let (Some(spec), Some(geo)) =
                        (catalog.get(&v.spec_id), catalog.geo(&v.spec_id))
                    else {
                        continue;
                    };
                    if let Some(hit) = raycast_vehicle_surface(
                        spec,
                        geo,
                        veh_entity,
                        v,
                        prev_pos,
                        seg_dir,
                        max_veh_dist,
                    ) && best_veh.as_ref().is_none_or(|b| hit.dist < b.dist)
                    {
                        best_veh = Some(hit);
                    }
                }

                if let Some(hit) = best_veh {
                    deploy_vehicle_mounted_jammer(
                        &mut registry,
                        &mut vehicles,
                        proj.thrower_entity,
                        proj.thrower_net_id,
                        proj.team_id,
                        hit,
                        proj.yaw_rad,
                        proj.mode,
                        proj.center_freq_khz,
                        proj.active,
                        proj.battery_s,
                        proj.hp,
                    );
                    true
                } else if let Some(vhit) = voxel_hit {
                    if vhit.normal.y >= min_normal_y {
                        deploy_ground_jammer(
                            &mut registry,
                            proj.thrower_entity,
                            proj.thrower_net_id,
                            proj.team_id,
                            vhit.pos,
                            proj.yaw_rad,
                            Vec3::Y,
                            proj.mode,
                            proj.center_freq_khz,
                            proj.active,
                            proj.battery_s,
                            proj.hp,
                        );
                        true
                    } else {
                        let vel_n = proj.vel.dot(vhit.normal);
                        proj.vel =
                            (proj.vel - vhit.normal * vel_n) * 0.4 - vhit.normal * (0.25 * vel_n);
                        proj.pos = vhit.pos + vhit.normal.as_dvec3() * 0.05;
                        proj.age_s >= EW_THROW_MAX_AGE_S
                    }
                } else {
                    proj.pos = next_pos;
                    proj.age_s >= EW_THROW_MAX_AGE_S
                }
            }
        };
        if remove {
            thrown.0.swap_remove(idx);
        } else {
            idx += 1;
        }
    }
}

fn sync_vehicle_ew_flags(registry: Res<EwJammerRegistry>, mut vehicles: Query<&mut Vehicle>) {
    for mut v in &mut vehicles {
        let has_jammer = registry.vehicle_has_mounted_jammer(v.id);
        if v.ew_jammer_mounted != has_jammer {
            v.ew_jammer_mounted = has_jammer;
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn step_ew_jammers(
    mut registry: ResMut<EwJammerRegistry>,
    mut damage_events: MessageReader<EwJammerDamageEvent>,
    catalog: Res<VehicleCatalog>,
    index: Res<VehicleIndex>,
    mut vehicles: Query<(Entity, &mut Vehicle)>,
    players: EwPlayerQuery<'_, '_>,
    custom_data: Query<&CustomData>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
    mut known_sessions: Local<HashSet<PlayerSession>>,
) {
    let dt = FIXED_TICK_DT_S;

    // 1) Remove jammers whose `just_destroyed = true` sync frame was already sent last tick.
    let before_len = registry.jammers.len();
    registry.jammers.retain(|j| !j.destroyed_sync_sent);
    if registry.jammers.len() != before_len {
        registry.dirty = true;
    }

    // 2) Apply queued external damage events.
    for ev in damage_events.read() {
        let _ = registry.apply_damage(ev.jammer_id, ev.damage);
    }

    // 3) Synchronize carried jammers against live player state (slot selection, Alive, unseated).
    let mut active_player_sessions = Vec::new();
    let mut active_session_set = HashSet::new();
    let mut new_joiner = false;
    let mut live_players: HashMap<Entity, (u32, DVec3, f32, bool)> = HashMap::new();
    for (p_ent, owner, tf, occ, med, slots, selected, _) in &players {
        active_player_sessions.push(owner.0);
        active_session_set.insert(owner.0);
        if known_sessions.insert(owner.0) {
            new_joiner = true;
        }
        let alive = med.is_none_or(|m| m.0.life_state == LifeState::Alive);
        let holding_jammer = slots.is_some_and(|s| {
            player_held_equipment_by_data(s, selected, &custom_data) == Some(ITEM_ID_EW_JAMMER_DOME)
        });
        let can_carry = alive && occ.is_none() && holding_jammer;
        live_players.insert(
            p_ent,
            (
                player_network_id(owner.0) as u32,
                DVec3::new(tf.translation.x, tf.translation.y + 1.1, tf.translation.z),
                tf.rotation.yaw().to_radians(),
                can_carry,
            ),
        );
    }
    known_sessions.retain(|s| active_session_set.contains(s));
    registry
        .carried_configs
        .retain(|owner, _| live_players.contains_key(owner));

    // Cache live vehicle bone transforms for mounted jammers.
    let mut vehicle_lookup: HashMap<u32, (Entity, VehicleBoneLookup)> = HashMap::new();
    for (v_ent, v) in vehicles.iter() {
        let flags = v.damage.state_flags();
        let generator_on = (flags & (FLAG_ENGINE_DISABLED | FLAG_KNOCKED_OUT)) == 0;
        let bones = catalog
            .get(&v.spec_id)
            .zip(catalog.geo(&v.spec_id))
            .map(|(spec, geo)| compute_vehicle_bones(geo, spec, v));
        vehicle_lookup.insert(
            v.id,
            (
                v_ent,
                VehicleBoneLookup {
                    generator_on,
                    bones,
                    chassis_yaw: v.chassis.yaw_rad,
                },
            ),
        );
    }

    // Remove carried jammers whose owner disconnected or stowed/unequipped/died, saving config if alive.
    let mut dirtied = false;
    let mut idx = 0;
    while idx < registry.jammers.len() {
        let is_carried = registry.jammers[idx].placement == PlacementMode::Carried;
        if is_carried {
            let owner = registry.jammers[idx].owner_entity;
            match live_players.get(&owner).copied() {
                Some((net_id, pos, yaw, true)) => {
                    let cfg = {
                        let j = &mut registry.jammers[idx];
                        j.owner_entity_id = net_id;
                        j.pos = pos;
                        j.yaw_rad = yaw;
                        if j.active {
                            j.battery_s = (j.battery_s - dt).max(0.0);
                            if j.battery_s <= 0.0 {
                                j.active = false;
                                dirtied = true;
                            }
                        }
                        CarriedConfig {
                            mode: j.mode,
                            center_freq_khz: j.center_freq_khz,
                            battery_s: j.battery_s,
                            hp: sanitize_hp(j.hp),
                        }
                    };
                    registry.carried_configs.insert(owner, cfg);
                    idx += 1;
                }
                Some((_, _, _, false)) => {
                    let removed = registry.jammers.remove(idx);
                    registry.carried_configs.insert(
                        owner,
                        CarriedConfig {
                            mode: removed.mode,
                            center_freq_khz: removed.center_freq_khz,
                            battery_s: removed.battery_s,
                            hp: sanitize_hp(removed.hp),
                        },
                    );
                    dirtied = true;
                }
                None => {
                    registry.jammers.remove(idx);
                    registry.carried_configs.remove(&owner);
                    dirtied = true;
                }
            }
        } else {
            let placement = registry.jammers[idx].placement;
            if placement == PlacementMode::GroundDeployed {
                let j = &mut registry.jammers[idx];
                if !j.just_destroyed && j.active {
                    j.battery_s = (j.battery_s - dt).max(0.0);
                    if j.battery_s <= 0.0 {
                        j.active = false;
                        dirtied = true;
                    }
                }
                idx += 1;
            } else {
                // VehicleMounted: verify vehicle still exists in world & index.
                let vid = registry.jammers[idx].attach_vehicle_id;
                let still_indexed = index.0.contains_key(&vid);
                let veh_entry = vehicle_lookup.get(&vid);
                let Some((veh_ent, vdata)) = veh_entry else {
                    registry.jammers.remove(idx);
                    dirtied = true;
                    continue;
                };
                if !still_indexed {
                    registry.jammers.remove(idx);
                    dirtied = true;
                    continue;
                }
                let j = &mut registry.jammers[idx];
                j.attach_vehicle_entity = Some(*veh_ent);
                if !j.just_destroyed {
                    if let Some(bones) = vdata.bones.as_ref()
                        && !apply_mounted_bone_pose(j, bones, vdata.chassis_yaw)
                    {
                        // Attached bone removed (e.g. detached turret cookoff) -> destroy jammer.
                        j.hp = 0.0;
                        j.active = false;
                        j.just_destroyed = true;
                        dirtied = true;
                    }
                    if !j.just_destroyed {
                        if vdata.generator_on {
                            j.using_generator = true;
                            j.battery_s = EW_VEHICLE_BACKUP_BATTERY_S;
                        } else {
                            j.using_generator = false;
                            if j.active {
                                j.battery_s = (j.battery_s - dt).max(0.0);
                                if j.battery_s <= 0.0 {
                                    j.active = false;
                                    dirtied = true;
                                }
                            }
                        }
                    }
                }
                idx += 1;
            }
        }
    }
    if dirtied {
        registry.dirty = true;
    }

    // Ensure every alive, unseated player actively holding ew_jammer_dome has a Carried sync entry.
    for (p_ent, (net_id, pos, yaw, can_carry)) in &live_players {
        if *can_carry {
            let _ = registry.ensure_carried_mut(*p_ent, *net_id, *pos, *yaw);
        }
    }

    // 4) Sync EXT_FLAG_EW_JAMMER_MOUNTED backing boolean on every vehicle.
    for (_, mut v) in &mut vehicles {
        let has_jammer = registry.vehicle_has_mounted_jammer(v.id);
        if v.ew_jammer_mounted != has_jammer {
            v.ew_jammer_mounted = has_jammer;
        }
    }

    // 5) Broadcast EwJammerRadioSync (0x25) and arm cleanup for newly destroyed jammers.
    if !active_player_sessions.is_empty()
        && (registry.dirty || new_joiner || !registry.jammers.is_empty())
    {
        let msg = ServerMessage::EwJammerRadioSync(EwJammerRadioSyncMsg {
            jammers: registry.entries(),
        });
        broadcast_sector0(&mut packets, active_player_sessions, &msg);
        registry.dirty = false;
    }

    for j in &mut registry.jammers {
        if j.just_destroyed {
            j.destroyed_sync_sent = true;
        }
    }
}

struct VehicleBoneLookup {
    generator_on: bool,
    bones: Option<BoneWorldTransforms>,
    chassis_yaw: f32,
}

fn apply_mounted_bone_pose(
    j: &mut EwJammerRecord,
    bones: &BoneWorldTransforms,
    chassis_yaw: f32,
) -> bool {
    let Some(bone_mat) = bones.get(&j.attach_bone) else {
        return false;
    };
    let world_p = bone_mat.transform_point3(Vec3::from_array(j.attach_local_pos));
    let world_n = bone_mat
        .transform_vector3(Vec3::from_array(j.attach_local_normal))
        .normalize_or(Vec3::Y);
    if world_p.is_finite() {
        j.pos = world_p.as_dvec3();
    }
    if world_n.is_finite() {
        j.world_normal = world_n;
    }
    let bone_fwd = bone_mat.transform_vector3(Vec3::NEG_Z);
    j.yaw_rad =
        if bone_fwd.is_finite() && (bone_fwd.x * bone_fwd.x + bone_fwd.z * bone_fwd.z) > 1e-6 {
            (-bone_fwd.x).atan2(-bone_fwd.z)
        } else {
            chassis_yaw
        };
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obb_hit_and_damage_edge_cases_ignore_non_finite_and_carried() {
        let mut reg = EwJammerRegistry::default();
        let owner = Entity::from_raw_u32(1).unwrap();
        let carried_id = reg.ensure_carried_mut(owner, 1, DVec3::ZERO, 0.0).jammer_id;
        assert!(!reg.apply_damage(carried_id, 60.0));

        let g_id = reg.alloc_id();
        reg.jammers.push(EwJammerRecord {
            jammer_id: g_id,
            owner_entity: owner,
            owner_entity_id: 1,
            team_id: TEAM_FRIENDLY,
            placement: PlacementMode::GroundDeployed,
            active: true,
            mode: EwJamMode::UavOnly,
            center_freq_khz: EW_DEFAULT_FREQ_KHZ,
            pos: DVec3::new(0.0, 0.0, 0.0),
            yaw_rad: 0.0,
            world_normal: Vec3::Y,
            attach_vehicle_entity: None,
            attach_vehicle_id: 0,
            attach_bone: String::new(),
            attach_local_pos: [0.0; 3],
            attach_local_normal: [0.0, 1.0, 0.0],
            battery_s: EW_GROUND_BATTERY_S,
            using_generator: false,
            hp: EW_JAMMER_MAX_HP,
            just_destroyed: false,
            destroyed_sync_sent: false,
        });
        let obb = reg.get_jammer(g_id).unwrap().obb();
        assert!(ray_hit_jammer_obb(&obb, DVec3::new(-2.0, 0.23, 0.0), DVec3::X, 5.0).is_some());
        assert!(ray_hit_jammer_obb(&obb, DVec3::new(f64::NAN, 0.0, 0.0), DVec3::X, 5.0).is_none());
        assert!(!reg.apply_damage(g_id, f32::NAN));
        assert!(
            reg.apply_explosion_damage(DVec3::new(9.0, 0.23, 0.0), 10.0, 8.0)
                .is_empty()
        );
        assert_eq!(reg.get_jammer(g_id).unwrap().hp, EW_JAMMER_MAX_HP);
    }

    #[test]
    fn held_equipment_in_tick_fails_closed_when_slots_absent() {
        let mut world = bevy_ecs::world::World::new();
        let player = world.spawn_empty().id();
        let mut qs = world.query::<&CustomData>();
        let q = qs.query(&world);
        let overlay = TickSlotOverlay::new();
        assert_eq!(
            held_equipment_in_tick(player, None, None, &q, &overlay),
            None
        );
    }

    #[test]
    fn pickup_and_redeploy_preserves_depleted_battery_and_damaged_hp_while_fresh_starts_full() {
        let mut reg = EwJammerRegistry::default();
        let player = Entity::from_raw_u32(7).unwrap();

        // 1) Fresh newly spawned jammer starts at full 300 s battery and 100% HP (60.0).
        let (fresh_cfg, _) = take_carried_jammer_state(&mut reg, player);
        assert_eq!(fresh_cfg.battery_s, EW_CARRIED_BATTERY_S);
        assert_eq!(fresh_cfg.hp, EW_JAMMER_MAX_HP);
        deploy_ground_jammer(
            &mut reg,
            player,
            7,
            TEAM_FRIENDLY,
            DVec3::ZERO,
            0.0,
            Vec3::Y,
            fresh_cfg.mode,
            fresh_cfg.center_freq_khz,
            true,
            fresh_cfg.battery_s,
            fresh_cfg.hp,
        );
        assert_eq!(reg.jammers.len(), 1);
        assert_eq!(reg.jammers[0].battery_s, EW_GROUND_BATTERY_S);
        assert_eq!(reg.jammers[0].hp, EW_JAMMER_MAX_HP);

        // 2) Deplete battery to 95 s and damage HP to 24.0 (40% HP), then pick up into CarriedConfig.
        let id = reg.jammers[0].jammer_id;
        reg.jammers[0].battery_s = 95.0;
        assert!(!reg.apply_damage(id, 36.0));
        assert!((reg.jammers[0].hp - 24.0).abs() < 1e-4);

        let removed = reg.jammers.remove(0);
        reg.carried_configs.insert(
            player,
            CarriedConfig {
                mode: removed.mode,
                center_freq_khz: removed.center_freq_khz,
                battery_s: sanitize_battery_s(removed.battery_s, EW_CARRIED_BATTERY_S),
                hp: sanitize_hp(removed.hp),
            },
        );

        // Holding it in hand loads the depleted battery & damaged HP (never auto-recharged/repaired).
        {
            let carried = reg.ensure_carried_mut(player, 7, DVec3::ZERO, 0.0);
            assert!((carried.battery_s - 95.0).abs() < 1e-4);
            assert!((carried.hp - 24.0).abs() < 1e-4);
            carried.active = true;
        }

        // Re-deploying on the ground restores depleted 95 s battery and damaged 24 HP!
        let (redeploy_cfg, was_active) = take_carried_jammer_state(&mut reg, player);
        assert!(was_active);
        assert!((redeploy_cfg.battery_s - 95.0).abs() < 1e-4);
        assert!((redeploy_cfg.hp - 24.0).abs() < 1e-4);
        deploy_ground_jammer(
            &mut reg,
            player,
            7,
            TEAM_FRIENDLY,
            DVec3::new(2.0, 0.0, 0.0),
            0.0,
            Vec3::Y,
            redeploy_cfg.mode,
            redeploy_cfg.center_freq_khz,
            was_active,
            redeploy_cfg.battery_s,
            redeploy_cfg.hp,
        );
        let redeployed = &reg.jammers[0];
        assert!((redeployed.battery_s - 95.0).abs() < 1e-4);
        assert!((redeployed.hp - 24.0).abs() < 1e-4);

        // 3) After consuming that jammer, a subsequent brand-new jammer for the same player starts full!
        let (next_fresh, _) = take_carried_jammer_state(&mut reg, player);
        assert_eq!(next_fresh.battery_s, EW_CARRIED_BATTERY_S);
        assert_eq!(next_fresh.hp, EW_JAMMER_MAX_HP);
    }

    #[test]
    fn prune_offline_owners_removes_stale_carried_configs_and_records() {
        let mut reg = EwJammerRegistry::default();
        let online = Entity::from_raw_u32(10).unwrap();
        let offline = Entity::from_raw_u32(11).unwrap();

        let _ = reg.ensure_carried_mut(online, 10, DVec3::ZERO, 0.0);
        let _ = reg.ensure_carried_mut(offline, 11, DVec3::ZERO, 0.0);
        reg.carried_configs.insert(online, CarriedConfig::default());
        reg.carried_configs.insert(offline, CarriedConfig::default());

        let live: HashSet<Entity> = [online].into_iter().collect();
        reg.prune_offline_owners(&live);

        assert!(reg.carried_configs.contains_key(&online));
        assert!(!reg.carried_configs.contains_key(&offline));
        assert!(reg.jammers.iter().any(|j| j.owner_entity == online));
        assert!(!reg.jammers.iter().any(|j| j.owner_entity == offline));
    }
}
