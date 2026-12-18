mod bench_store;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{MessageReader, MessageWriter};
use bevy_ecs::prelude::{
    Commands, IntoScheduleConfigs, Local, Query, Res, ResMut, Resource, Single, With,
};
use bevy_ecs::system::SystemParam;
use glam::{DVec3, Quat, Vec3};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_item::{Selected, Slots, StackCommandsExt};
use mcrs_minecraft_engine_player::{player_network_id, process_movement};
use mcrs_minecraft_engine_shared::GameProfile;
use mcrs_minecraft_engine_shared::OutboundPlayerPacket;
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::entity::player::chunk_view::PlayerViewDistance;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::lifecycle::column_loading::ColumnLoading;
use mcrs_minecraft_engine_world::world::storage::view::{DimensionView, WorldView};
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_item_component::{Count, CustomData};
use mcrs_voxel::{ColumnPos, SectionPos};
use sector0_ballistics::ew_signal::{
    UavLinkQuery, compute_uav_link_quality, effective_ew_susceptibility, smooth_link_quality,
};
use sector0_ballistics::quad_flight::{
    QuadFlightMode, QuadPilotInput, QuadUavState, step_quad_uav,
};
use sector0_ballistics::uav_flight::{
    FixedWingTerminalMode, FixedWingUavState, step_fixed_wing_uav,
};
use sector0_ballistics::{
    BoneWorldTransforms, collect_blast_deco_bits, compute_overpressure_kpa,
    concussion_intensity_01, directional_factor, first_vehicle_surface_hit, resolve_vehicle_hit,
};
use sector0_data::ammo::{ShellDef, ShellKind};
use sector0_data::uav::{
    LauncherSpec, OrdnanceKind, OrdnanceSpec, PivotEntry, UavClass, UavHitZoneDestroyAction,
    UavSignalMode, UavSpec, parse_launcher_spec, parse_ordnance_spec, parse_uav_spec,
};
use sector0_data::vehicle::VehicleSpec;
use sector0_medical::{AnatomicalHit, BodyZone, DamageCause, LifeState};
use sector0_protocol::limits::{MAX_FIBER_NODES, MAX_PEER_UAV_VISUALS, MAX_UAV_STATES};
use sector0_protocol::messages::{BENCH_SUBSCRIBE, BenchSnapshotMsg, PLACE_CAMERA_ONLY};
use sector0_protocol::messages::{
    BLAST_SOURCE_EXPLOSION, BLAST_SOURCE_GRENADE_BLAST, BLAST_SOURCE_RATO_LAUNCH,
    BLAST_SOURCE_SHAHED_DETONATION, ClientMessage, CrewVoiceKind, FPV_INPUT_FLAG_DETONATE_MANUAL,
    FPV_INPUT_FLAG_MOTORS_ARMED, FPV_INPUT_FLAG_RTH_REQUEST, FiberFilamentSyncMsg,
    FpvControlInputMsg, FpvLinkTelemetryMsg, ImpactKind, PeerUavVisualEntry, PeerUavVisualSyncMsg,
    ProjectileImpactMsg, ServerMessage, UAV_FLAG_ACRO_MODE, UAV_FLAG_ENGINE_DAMAGED,
    UAV_FLAG_EW_DEGRADED, UAV_FLAG_EW_LOST_LINK, UAV_FLAG_FIBER_OPTIC, UAV_FLAG_FLIR_FEED,
    UAV_FLAG_FUEL_LEAK, UAV_FLAG_ON_FIRE, UAV_FLAG_OPERATOR_LIVE, UAV_FLAG_OPTICAL_LOCK,
    UAV_FLAG_PAYLOAD_ATTACHED, UAV_FLAG_RATO_ATTACHED, UAV_FLAG_WARHEAD_ARMED,
    UAV_FLAG_WING_LEFT_DESTROYED, UAV_FLAG_WING_RIGHT_DESTROYED, UavCameraSwitchMsg, UavCommandMsg,
    UavDespawnMsg, UavDropProjectileMsg, UavEquipmentActionMsg, UavFlightPhase,
    UavGimbalControlMsg, UavLaunchOrderMsg, UavLauncherInteractMsg, UavLauncherStateMsg,
    UavPayloadDropMsg, UavSpawnMsg, UavStateBatchMsg, UavStateEntry, UavWaypointEntry,
    VehicleCueKind, VehicleCueMsg, VehicleHitDecalMsg,
};
pub use sector0_protocol::messages::UAV_FLAG_GIMBAL_DESTROYED;

use crate::add_dimension_scoped_plugin;
use crate::ballistics_plugin::{
    CustomFragmentBurst, PendingBackblast, PendingBackblasts, PendingFragmentBursts,
    detach_vehicle_turret, ray_segment_capsule_hit, shell_decal_style,
};
use crate::destruct_plugin::{
    BlastWaveNotification, ExplosionRequest, TickBrokenBlocks, VoxelRayHit, count_occluding_voxels,
    is_block_solid, is_pos_chunk_loaded, raycast_voxels,
};
use crate::equipment_items::{
    ITEM_ID_F1_FRAG_GRENADE, ITEM_ID_FIBER_SPOOL_MODULE, ITEM_ID_FPV_CONTROLLER,
    ITEM_ID_FPV_GOGGLES, ITEM_ID_FPV_QUAD_10, ITEM_ID_HEDP_DROP_MUN, ITEM_ID_LANCET_3,
    ITEM_ID_LANCET_3_CATAPULT, ITEM_ID_MAVIC_3T, ITEM_ID_MAVIC_RC, ITEM_ID_PG7VL_WARHEAD,
    ITEM_ID_RQ20_PUMA, ITEM_ID_SHAHED_136, ITEM_ID_SHAHED_LAUNCHER_RAIL, ITEM_ID_TACTICAL_RADIO,
    ITEM_ID_UAV_BATTERY, ITEM_ID_UAV_TABLET, ITEM_ID_VOG_17_DROP, OFFHAND_SLOT,
    SECTOR0_ITEM_TAG_KEY, canonical_equipment_id, consume_equipment_item_with_overlay,
    equipment_max_stack_size, place_equipment_in_slot_with_count, player_count_item_with_overlay,
    player_has_goggles_worn, stack_equipment_id_from_custom_data,
};
use crate::ew_jammer_plugin::{EwJammerRegistry, ray_aabb_with_normal};
use crate::grenade_plugin::{
    GRENADE_RADIUS_M, GRENADE_RESTITUTION, HandGrenadePhase, PlayerGrenadeHands,
};
use crate::intel_plugin::{TEAM_FRIENDLY, TEAM_NEUTRAL, TacticalIntelState};
use crate::map_atlas::MapSurfaceAtlas;
use crate::medical_plugin::{PlayerMedical, PlayerMedicalDamageEvent};
use crate::net_bridge::{Sector0ClientPacket, broadcast_sector0, send_sector0_to_player};
use crate::npc_plugin::RagdollNpc;
use crate::proving_ground::GROUND_SURFACE_Y;
use crate::vehicle_plugin::{
    MAX_STRATEGIC_STREAM_RADIUS, NextIds, SmokeCloudEntry, SmokeClouds, StrategicCameraView,
    Vehicle, VehicleCatalog, VehicleIndex, VehicleOccupant, compute_vehicle_bones,
};

const FIXED_TICK_DT_S: f32 = 0.05;
const TELEMETRY_INTERVAL_S: f32 = 0.10;
const TELEMETRY_EPS_S: f32 = 1e-5;
const EYE_SERVER_TOLERANCE_M: f64 = 2.5;

pub const MAX_UAVS_PER_TEAM: usize = 4;
pub const UAV_SPOT_ID_BASE: u32 = 0x4000_0000;
pub const EW_JAMMER_SPOT_ID_BASE: u32 = 3_000_000;
pub const CONCUSSION_FORCE_DETACH_THRESHOLD: f32 = 0.45;
const MAVIC_RTH_HOVER_CLEARANCE_M: f64 = 2.4;

#[inline]
pub fn uav_laser_spotter_id(uav_id: u32) -> u32 {
    UAV_SPOT_ID_BASE.wrapping_add(uav_id)
}

const UAV_ACTION_PLACE_LAUNCHER: u8 = 1;
const UAV_ACTION_HAND_LAUNCH_PUMA: u8 = 2;
const UAV_ACTION_LAUNCH_QUAD: u8 = 3;
const UAV_ACTION_RECOVER_UAV: u8 = 4;
const UAV_ACTION_CONFIGURE_DRONE_LOADOUT: u8 = 5;
const UAV_ACTION_PLACE_QUAD_GROUND: u8 = 6;

const LAUNCHER_INTERACT_OPEN_TABLET: u8 = 0;
const LAUNCHER_INTERACT_ROTATE_YAW: u8 = 1;
const LAUNCHER_INTERACT_RELOAD_DRONE: u8 = 2;
const LAUNCHER_INTERACT_PACK_UP: u8 = 3;

const UAV_CMD_DIVE_NOW: u8 = 0;
const UAV_CMD_RETARGET: u8 = 1;
const UAV_CMD_ABORT_SELF_DESTRUCT: u8 = 2;
const UAV_CMD_RTH: u8 = 3;

const UAV_CAMERA_DEFAULT_STREAM_RADIUS: u8 = 16;
const UAV_CAMERA_STREAM_HYSTERESIS_CHUNKS: i32 = 1;

fn resolve_uav_stream_radius(view_dist: Option<&PlayerViewDistance>) -> u8 {
    view_dist
        .map_or(UAV_CAMERA_DEFAULT_STREAM_RADIUS, |d| d.distance)
        .clamp(6, MAX_STRATEGIC_STREAM_RADIUS)
}
const FIBER_GROUND_SCAN_MAX_M: f64 = 64.0;
const MAX_FIBER_DRAPE_RAYS_PER_TICK: usize = 6;
const TELEMETRY_AGL_SCAN_MAX_M: f64 = 220.0;
const RF_OCCLUSION_CACHE_TICKS: u32 = 5;

const GIMBAL_ACTION_UPDATE: u8 = 0;
const GIMBAL_ACTION_TOGGLE_GROUND_LOCK: u8 = 1;
const GIMBAL_ACTION_TOGGLE_NADIR: u8 = 2;
const GIMBAL_ACTION_REQUEST_OPTICAL_LOCK: u8 = 3;
const GIMBAL_ACTION_CLEAR_OPTICAL_LOCK: u8 = 4;
const GIMBAL_ACTION_LRF_LASER_PING: u8 = 5;

const CAM_ACTION_ENTER_FEED: u8 = 0;
const CAM_ACTION_EXIT_FEED: u8 = 1;
const CAM_ACTION_CYCLE_NEXT: u8 = 2;
const CAM_ACTION_CYCLE_PREV: u8 = 3;

const LAUNCHER_STATE_ARMED: u8 = 0;
const LAUNCHER_STATE_FIRING: u8 = 1;
const LAUNCHER_STATE_RELOADING: u8 = 2;
const LAUNCHER_STATE_EMPTY: u8 = 3;
const LAUNCHER_STATE_DESPAWNED: u8 = 4;

const DESPAWN_REASON_IMPACT: u8 = 0;
pub(crate) const DESPAWN_REASON_AIRBURST_WARHEAD: u8 = 1;
const DESPAWN_REASON_CRASH: u8 = 2;
const DESPAWN_REASON_FUEL_EXHAUSTED: u8 = 3;
const DESPAWN_REASON_ABORTED: u8 = 4;
const DESPAWN_REASON_RECOVERED: u8 = 5;

const DROP_EVENT_RELEASED: u8 = 0;
const DROP_EVENT_IMPACT_DETONATE: u8 = 1;
const DROP_EVENT_AIRBURST_DETONATE: u8 = 2;
const MAX_DROP_PROJECTILES: usize = 32;
const DROP_GRAVITY_MPS2: f32 = 9.81;

const FIBER_NODE_STEP_M: f32 = 14.0;
const FIBER_DRAPE_RATE_MPS: f32 = 15.0;
const FIBER_TRACK_CUT_BLAST_MIN_POWER: f32 = 2.0;

const UAV_SPEC_FALLBACKS: &[&str] = &[
    include_str!("../../../assets/uav/shahed_136/shahed_136.uav.json"),
    include_str!("../../../assets/uav/rq20_puma/rq20_puma.uav.json"),
    include_str!("../../../assets/uav/lancet_3/lancet_3.uav.json"),
    include_str!("../../../assets/uav/fpv_quad_10/fpv_quad_10.uav.json"),
    include_str!("../../../assets/uav/mavic_3t/mavic_3t.uav.json"),
];

const LAUNCHER_SPEC_FALLBACKS: &[&str] = &[
    include_str!("../../../assets/uav/shahed_launcher_rail/shahed_launcher_rail.launcher.json"),
    include_str!("../../../assets/uav/lancet_3_catapult/lancet_3_catapult.launcher.json"),
];

const ORDNANCE_SPEC_FALLBACKS: &[&str] = &[
    include_str!("../../../assets/ordnance/f1_frag_grenade/f1_frag_grenade.ordnance.json"),
    include_str!("../../../assets/ordnance/fiber_spool_module/fiber_spool_module.ordnance.json"),
    include_str!("../../../assets/ordnance/hedp_drop_mun/hedp_drop_mun.ordnance.json"),
    include_str!("../../../assets/ordnance/m67_frag_grenade/m67_frag_grenade.ordnance.json"),
    include_str!("../../../assets/ordnance/og7v_warhead/og7v_warhead.ordnance.json"),
    include_str!("../../../assets/ordnance/pg7vl_warhead/pg7vl_warhead.ordnance.json"),
    include_str!("../../../assets/ordnance/vog_17_drop/vog_17_drop.ordnance.json"),
];

#[derive(Resource, Clone, Debug)]
pub struct UavCatalog {
    pub uavs: HashMap<String, UavSpec>,
    pub launchers: HashMap<String, LauncherSpec>,
    pub ordnance: HashMap<String, OrdnanceSpec>,
}

fn find_asset_dir(sub: &str) -> Option<PathBuf> {
    [
        PathBuf::from(format!("assets/{sub}")),
        PathBuf::from(format!("../../assets/{sub}")),
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../assets/{sub}")),
    ]
    .into_iter()
    .find(|p| p.is_dir())
}

impl UavCatalog {
    pub fn load_default() -> Self {
        let mut uavs = HashMap::new();
        let mut launchers = HashMap::new();
        let mut ordnance = HashMap::new();

        if let Some(root) = find_asset_dir("uav")
            && let Ok(read_dir) = std::fs::read_dir(&root)
        {
            for dir_entry in read_dir.flatten() {
                let path = dir_entry.path();
                let Some(dir_name) = path
                    .is_dir()
                    .then(|| path.file_name().and_then(|n| n.to_str()))
                    .flatten()
                else {
                    continue;
                };
                let uav_path = path.join(format!("{dir_name}.uav.json"));
                if uav_path.is_file()
                    && let Ok(raw) = std::fs::read_to_string(&uav_path)
                    && let Ok(spec) = parse_uav_spec(&raw)
                {
                    uavs.insert(spec.id.clone(), spec);
                }
                let launcher_path = path.join(format!("{dir_name}.launcher.json"));
                if launcher_path.is_file()
                    && let Ok(raw) = std::fs::read_to_string(&launcher_path)
                    && let Ok(spec) = parse_launcher_spec(&raw)
                {
                    launchers.insert(spec.id.clone(), spec);
                }
            }
        }

        if let Some(root) = find_asset_dir("ordnance")
            && let Ok(read_dir) = std::fs::read_dir(&root)
        {
            for dir_entry in read_dir.flatten() {
                let path = dir_entry.path();
                let Some(dir_name) = path
                    .is_dir()
                    .then(|| path.file_name().and_then(|n| n.to_str()))
                    .flatten()
                else {
                    continue;
                };
                let spec_path = path.join(format!("{dir_name}.ordnance.json"));
                if spec_path.is_file()
                    && let Ok(raw) = std::fs::read_to_string(&spec_path)
                    && let Ok(spec) = parse_ordnance_spec(&raw)
                {
                    ordnance.insert(spec.id.clone(), spec);
                }
            }
        }

        for raw in UAV_SPEC_FALLBACKS {
            if let Ok(spec) = parse_uav_spec(raw) {
                uavs.entry(spec.id.clone()).or_insert(spec);
            }
        }
        for raw in LAUNCHER_SPEC_FALLBACKS {
            if let Ok(spec) = parse_launcher_spec(raw) {
                launchers.entry(spec.id.clone()).or_insert(spec);
            }
        }
        for raw in ORDNANCE_SPEC_FALLBACKS {
            if let Ok(spec) = parse_ordnance_spec(raw) {
                ordnance.entry(spec.id.clone()).or_insert(spec);
            }
        }

        Self {
            uavs,
            launchers,
            ordnance,
        }
    }

    pub fn get_uav(&self, id: &str) -> Option<&UavSpec> {
        self.uavs.get(id)
    }

    pub fn get_launcher(&self, id: &str) -> Option<&LauncherSpec> {
        self.launchers.get(id)
    }

    pub fn get_ordnance(&self, id: &str) -> Option<&OrdnanceSpec> {
        self.ordnance.get(id)
    }

    pub fn uav_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = self.uavs.keys().map(String::as_str).collect();
        ids.sort_unstable();
        ids
    }

    pub fn launcher_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = self.launchers.keys().map(String::as_str).collect();
        ids.sort_unstable();
        ids
    }

    pub fn ordnance_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = self.ordnance.keys().map(String::as_str).collect();
        ids.sort_unstable();
        ids
    }
}

/// Extension hook for Task 7 workbench-configured multirotor loadouts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PreppedDroneConfig {
    pub drone_id: String,
    pub battery_installed: bool,
    pub payload_id: String,
    pub fiber_spool: bool,
}

#[derive(Resource, Default, Debug, Clone)]
pub struct PreppedDroneLoadouts(pub HashMap<Entity, PreppedDroneConfig>);

/// Only one live entity may claim the profile slot in a dimension.
#[derive(Resource, Default)]
struct BenchSessions {
    profiles: HashMap<Entity, u128>,
    store: bench_store::Store,
    subscribers: HashMap<Entity, Option<BenchSnapshotMsg>>,
}

fn bind_bench_profiles(
    players: Query<(Entity, &GameProfile), With<Player>>,
    dimensions: Query<
        &mcrs_minecraft_resource::ResourceKeyBuf<mcrs_minecraft_dimension::Dimension>,
        With<Dimension>,
    >,
    save: Option<Res<mcrs_minecraft_engine_world::world::world_save::WorldSave>>,
    catalog: Res<UavCatalog>,
    mut sessions: ResMut<BenchSessions>,
    mut loads: ResMut<PreppedDroneLoadouts>,
    mut registry: ResMut<UavRegistry>,
) {
    let s = &mut *sessions;
    let Ok(dimension) = dimensions.single() else {
        return;
    };
    s.store.configure(
        save.as_ref()
            .map_or(Path::new("."), |save| save.0.as_path()),
        dimension.as_str(),
    );
    s.profiles.retain(|e, id| {
        if players.contains(*e) {
            return true;
        }
        s.subscribers.remove(e);
        registry.prepped_payload_counts.remove(e);
        loads.0.remove(e);
        s.store.leave(*id);
        false
    });
    for (e, p) in &players {
        let id = p.id.as_u128();
        if s.profiles.contains_key(&e) || s.profiles.values().any(|other| *other == id) {
            continue;
        }
        s.profiles.insert(e, id);
        if let Some((cfg, count)) = s.store.join(id, &catalog) {
            loads.0.insert(e, cfg);
            if count != 0 {
                registry.prepped_payload_counts.insert(e, count);
            }
        }
    }
}

fn sync_bench_profiles(
    players: Query<&Owner, With<Player>>,
    mut sessions: ResMut<BenchSessions>,
    loads: Res<PreppedDroneLoadouts>,
    registry: Res<UavRegistry>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    let s = &mut *sessions;
    for (e, id) in &s.profiles {
        let count = registry
            .prepped_payload_counts
            .get(e)
            .copied()
            .unwrap_or_default();
        s.store.update(*id, loads.0.get(e).map(|cfg| (cfg, count)));
    }
    s.store.flush(&s.profiles);
    for (e, previous) in &mut sessions.subscribers {
        let Ok(owner) = players.get(*e) else {
            continue;
        };
        let cfg = loads.0.get(e);
        if let Some(old) = previous
            && cfg.map_or(old.drone_id.is_empty(), |c| {
                c.drone_id == old.drone_id
                    && c.battery_installed == old.battery_installed
                    && c.payload_id == old.item_id
            })
        {
            continue;
        }
        let snapshot = cfg
            .map(|c| BenchSnapshotMsg {
                drone_id: c.drone_id.clone(),
                battery_installed: c.battery_installed,
                item_id: c.payload_id.clone(),
            })
            .unwrap_or_default();
        *previous = Some(snapshot.clone());
        send_sector0_to_player(
            &mut packets,
            owner.0,
            &ServerMessage::BenchSnapshot(snapshot),
        );
    }
}

fn camera_ready(held: Option<&str>, cfg: Option<&PreppedDroneConfig>) -> bool {
    cfg.is_some_and(|c| {
        held == Some(c.drone_id.as_str())
            && matches!(c.drone_id.as_str(), ITEM_ID_MAVIC_3T | ITEM_ID_FPV_QUAD_10)
            && c.battery_installed
    })
}

/// Extension hook for Task 7 aerial dropped munitions (`vog_17_drop`, `hedp_drop_mun`, `m67`, `f1`).
#[derive(Debug, Clone)]
pub struct DroppedMunition {
    pub drop_id: u32,
    pub source_uav_id: u32,
    pub owner_entity: Option<Entity>,
    pub team_id: u8,
    pub ordnance_id: String,
    pub pos: DVec3,
    pub vel: Vec3,
    pub remaining_fuze_s: f32,
}

#[derive(Resource, Default, Debug)]
pub struct ActiveDroppedMunitions(pub Vec<DroppedMunition>);

/// Extension hook for Task 7 fiber-optic filament tracking on multirotor FPV drones.
#[derive(Debug, Clone, Default)]
pub struct FiberFilamentTrack {
    pub snapped: bool,
    pub total_length_m: f32,
    pub tension_01: f32,
    pub nodes: Vec<[f32; 3]>,
    pub grounded: Vec<bool>,
    pub drape_cursor: usize,
}

#[derive(Debug, Clone)]
pub enum UavFlightDynamics {
    FixedWing(FixedWingUavState),
    Quad(QuadUavState),
}

#[derive(Debug, Clone)]
pub struct UavHitZoneRuntime {
    pub id: String,
    pub bone: String,
    pub center_u: [f32; 3],
    pub half_extents_u: [f32; 3],
    pub hp: f32,
    pub max_hp: f32,
    pub on_destroy: UavHitZoneDestroyAction,
}

#[derive(Debug, Clone)]
pub struct ActiveUav {
    pub uav_id: u32,
    pub owner_launcher_id: u32,
    pub owner_entity: Option<Entity>,
    pub owner_entity_id: u32,
    pub team_id: u8,
    pub spec_id: String,
    pub payload_id: String,
    pub dynamics: UavFlightDynamics,
    pub launch_origin: DVec3,
    pub gimbal_yaw_rad: f32,
    pub gimbal_pitch_rad: f32,
    pub zoom_index: u8,
    pub sensor_mode: u8,
    pub ground_lock_pos: Option<DVec3>,
    pub nadir_mode: bool,
    pub optical_lock_vehicle_id: u32,
    pub optical_lock_point: Option<DVec3>,
    pub gimbal_destroyed: bool,
    pub fire_timer_s: Option<f32>,
    pub remaining_drops: u8,
    pub operator_live: Option<Entity>,
    pub link_q: f32,
    pub jammer_intensity: f32,
    pub last_sent_link_q: f32,
    pub last_fpv_input: Option<(f32, FpvControlInputMsg)>,
    pub hit_zones: Vec<UavHitZoneRuntime>,
    pub fiber_track: Option<FiberFilamentTrack>,
    pub(crate) rth_latched: bool,
    pub(crate) fiber_sync_dirty: bool,
    pub(crate) flight_tick: u32,
    pub(crate) cached_occ_op: u32,
    pub(crate) cached_occ_tick: u32,
}

impl ActiveUav {
    pub fn pos(&self) -> DVec3 {
        match &self.dynamics {
            UavFlightDynamics::FixedWing(fw) => fw.pos,
            UavFlightDynamics::Quad(q) => q.pos,
        }
    }

    pub fn prev_pos(&self) -> DVec3 {
        match &self.dynamics {
            UavFlightDynamics::FixedWing(fw) => fw.prev_pos,
            UavFlightDynamics::Quad(q) => q.prev_pos,
        }
    }

    pub fn vel(&self) -> DVec3 {
        match &self.dynamics {
            UavFlightDynamics::FixedWing(fw) => fw.vel,
            UavFlightDynamics::Quad(q) => q.vel,
        }
    }

    pub fn yaw_rad(&self) -> f32 {
        match &self.dynamics {
            UavFlightDynamics::FixedWing(fw) => fw.yaw_rad,
            UavFlightDynamics::Quad(q) => q.yaw_rad,
        }
    }

    pub fn pitch_rad(&self) -> f32 {
        match &self.dynamics {
            UavFlightDynamics::FixedWing(fw) => fw.pitch_rad,
            UavFlightDynamics::Quad(q) => q.pitch_rad,
        }
    }

    pub fn roll_rad(&self) -> f32 {
        match &self.dynamics {
            UavFlightDynamics::FixedWing(fw) => fw.roll_rad,
            UavFlightDynamics::Quad(q) => q.roll_rad,
        }
    }

    pub fn phase(&self) -> UavFlightPhase {
        match &self.dynamics {
            UavFlightDynamics::FixedWing(fw) => fw.phase,
            UavFlightDynamics::Quad(q) => q.phase,
        }
    }

    pub fn remaining_fuel_s(&self) -> f32 {
        match &self.dynamics {
            UavFlightDynamics::FixedWing(fw) => fw.remaining_fuel_s,
            UavFlightDynamics::Quad(q) => q.remaining_battery_s,
        }
    }

    pub fn rotation(&self) -> Quat {
        uav_world_rotation(self.yaw_rad(), self.pitch_rad(), self.roll_rad())
    }

    pub fn gimbal_world_pos(&self, spec: &UavSpec) -> DVec3 {
        let inv_u = 1.0 / spec.units_per_meter.max(1.0);
        let local_u = spec
            .optics
            .as_ref()
            .and_then(|o| spec.model.pivots_u.get(&o.camera_bone))
            .map_or([0.0, 0.0, 0.0], |p| match p {
                PivotEntry::Vec3(v) => *v,
                PivotEntry::Scalar(y) => [0.0, *y, 0.0],
            });
        self.pos() + (self.rotation() * (Vec3::from_array(local_u) * inv_u)).as_dvec3()
    }

    pub fn broadphase_radius_m(&self, spec: &UavSpec) -> f64 {
        let inv_u = f64::from(1.0 / spec.units_per_meter.max(1.0));
        let max_dim = f64::from(
            spec.model.dimensions_u[0]
                .max(spec.model.dimensions_u[1])
                .max(spec.model.dimensions_u[2]),
        );
        (max_dim * inv_u * 0.65).max(1.5)
    }

    pub fn world_hitbox_obb(
        &self,
        zone_idx: usize,
        units_per_meter: f32,
    ) -> Option<(DVec3, Quat, Vec3)> {
        let zone = self.hit_zones.get(zone_idx)?;
        let inv_u = 1.0 / units_per_meter.max(1.0);
        let rot = self.rotation();
        let center = self.pos() + (rot * (Vec3::from_array(zone.center_u) * inv_u)).as_dvec3();
        let half = Vec3::from_array(zone.half_extents_u).abs() * inv_u;
        Some((center, rot, half))
    }

    pub fn compute_flags(&self, ew_degraded: bool, ew_lost: bool) -> u16 {
        let mut flags = 0_u16;
        match &self.dynamics {
            UavFlightDynamics::FixedWing(fw) => {
                if fw.rato_attached {
                    flags |= UAV_FLAG_RATO_ATTACHED;
                }
                if fw.engine_damaged || fw.engine_health_01 < 0.75 {
                    flags |= UAV_FLAG_ENGINE_DAMAGED;
                }
                if fw.wing_left_destroyed {
                    flags |= UAV_FLAG_WING_LEFT_DESTROYED;
                }
                if fw.wing_right_destroyed {
                    flags |= UAV_FLAG_WING_RIGHT_DESTROYED;
                }
                if self.fire_timer_s.is_some() {
                    flags |= UAV_FLAG_ON_FIRE;
                }
                if fw.fuel_leak {
                    flags |= UAV_FLAG_FUEL_LEAK;
                }
                if fw.warhead_armed {
                    flags |= UAV_FLAG_WARHEAD_ARMED;
                }
                if fw.phase == UavFlightPhase::OpticalTerminalLock
                    || self.optical_lock_vehicle_id != 0
                {
                    flags |= UAV_FLAG_OPTICAL_LOCK;
                }
            }
            UavFlightDynamics::Quad(q) => {
                if q.engine_damaged {
                    flags |= UAV_FLAG_ENGINE_DAMAGED;
                }
                if q.phase == UavFlightPhase::BurningSpiral || self.fire_timer_s.is_some() {
                    flags |= UAV_FLAG_ON_FIRE;
                }
                if q.warhead_armed {
                    flags |= UAV_FLAG_WARHEAD_ARMED;
                }
                if q.fiber_optic {
                    flags |= UAV_FLAG_FIBER_OPTIC;
                }
                if q.mode == QuadFlightMode::Acro {
                    flags |= UAV_FLAG_ACRO_MODE;
                }
            }
        }
        if !self.payload_id.is_empty() && self.remaining_drops > 0 {
            flags |= UAV_FLAG_PAYLOAD_ATTACHED;
        }
        if self.sensor_mode == 2 {
            flags |= UAV_FLAG_FLIR_FEED;
        }
        if ew_degraded {
            flags |= UAV_FLAG_EW_DEGRADED;
        }
        if ew_lost {
            flags |= UAV_FLAG_EW_LOST_LINK;
        }
        if self.operator_live.is_some() {
            flags |= UAV_FLAG_OPERATOR_LIVE;
        }
        if self.gimbal_destroyed {
            flags |= UAV_FLAG_GIMBAL_DESTROYED;
        }
        flags
    }

    pub fn to_state_entry(&self) -> UavStateEntry {
        let (elevon_l, elevon_r, prop_rpm, active_wp) = match &self.dynamics {
            UavFlightDynamics::FixedWing(fw) => (
                fw.elevon_left_rad,
                fw.elevon_right_rad,
                fw.prop_rpm,
                fw.active_waypoint_idx.min(usize::from(u8::MAX)) as u8,
            ),
            UavFlightDynamics::Quad(q) => (0.0, 0.0, q.rotor_rpm, 0),
        };
        let ew_lost = self.link_q < 0.05;
        let ew_degraded = self.link_q < 0.75 || self.jammer_intensity > 0.15;
        UavStateEntry {
            uav_id: self.uav_id,
            pos: self.pos().to_array(),
            vel: self.vel().as_vec3().to_array(),
            yaw_rad: self.yaw_rad(),
            pitch_rad: self.pitch_rad(),
            roll_rad: self.roll_rad(),
            elevon_left_rad: elevon_l,
            elevon_right_rad: elevon_r,
            gimbal_yaw_rad: self.gimbal_yaw_rad,
            gimbal_pitch_rad: self.gimbal_pitch_rad,
            prop_rpm,
            flight_phase: self.phase(),
            flags: self.compute_flags(ew_degraded, ew_lost),
            remaining_fuel_s: self.remaining_fuel_s(),
            active_waypoint_idx: active_wp,
        }
    }

    pub fn to_spawn_msg(&self) -> UavSpawnMsg {
        let (terminal_mode, orbit_radius_m, waypoints, target_pos) = match &self.dynamics {
            UavFlightDynamics::FixedWing(fw) => (
                fw.terminal_mode as u8,
                fw.orbit_radius_m,
                fw.waypoints.clone(),
                fw.target_pos.to_array(),
            ),
            UavFlightDynamics::Quad(q) => (0, 0.0, Vec::new(), q.home_pos.to_array()),
        };
        UavSpawnMsg {
            uav_id: self.uav_id,
            owner_launcher_id: self.owner_launcher_id,
            owner_entity_id: self.owner_entity_id,
            team_id: self.team_id,
            spec_id: self.spec_id.clone(),
            payload_id: self.payload_id.clone(),
            flags: self.compute_flags(false, false),
            pos: self.pos().to_array(),
            vel: self.vel().as_vec3().to_array(),
            yaw_rad: self.yaw_rad(),
            pitch_rad: self.pitch_rad(),
            roll_rad: self.roll_rad(),
            terminal_mode,
            orbit_radius_m,
            waypoints,
            target_pos,
        }
    }

    pub fn is_grounded_idle(&self) -> bool {
        matches!(&self.dynamics, UavFlightDynamics::Quad(q) if q.grounded_idle)
            || self.phase() == UavFlightPhase::GroundedIdle
    }

    pub fn is_fiber_snapped(&self) -> bool {
        self.fiber_track.as_ref().is_some_and(|f| f.snapped)
            || matches!(&self.dynamics, UavFlightDynamics::Quad(q) if q.fiber_snapped)
    }

    pub fn has_active_link(&self) -> bool {
        self.link_q >= 0.05 && !self.is_fiber_snapped()
    }

    pub fn is_warhead_armed(&self) -> bool {
        match &self.dynamics {
            UavFlightDynamics::FixedWing(fw) => fw.warhead_armed,
            UavFlightDynamics::Quad(q) => q.warhead_armed,
        }
    }

    /// Only the owner, active live operator, or (for unowned command UAVs) friendly team may command.
    pub fn can_player_command(&self, player: Entity) -> bool {
        self.team_id == TEAM_FRIENDLY
            && (self.owner_entity == Some(player)
                || self.operator_live == Some(player)
                || self.owner_entity.is_none())
    }

    /// Personal quads are strictly owner-bound; unpiloted friendly fixed-wing UAVs allow wingman feed.
    pub fn can_player_switch_camera(&self, player: Entity) -> bool {
        if self.team_id != TEAM_FRIENDLY
            || self.gimbal_destroyed
            || self.operator_live.is_some_and(|op| op != player)
        {
            return false;
        }
        match &self.dynamics {
            UavFlightDynamics::Quad(_) => self.owner_entity.is_none_or(|o| o == player),
            UavFlightDynamics::FixedWing(_) => true,
        }
    }
}

fn is_spectator(gm: Option<&PlayerGameMode>) -> bool {
    matches!(gm, Some(PlayerGameMode(GameMode::Spectator)))
}

fn is_creative(gm: Option<&PlayerGameMode>) -> bool {
    matches!(gm, Some(PlayerGameMode(GameMode::Creative)))
}

fn player_has_uav_controller(
    spec_id: &str,
    creative: bool,
    player: Entity,
    slots: Option<&Slots>,
    aux: &UavPacketAux<'_, '_>,
    tick_slots: &TickSlotState,
) -> bool {
    if creative {
        return true;
    }
    let Some(slots) = slots else {
        return false;
    };
    match spec_id {
        ITEM_ID_FPV_QUAD_10 => {
            tick_slots.has_item(player, slots, aux, ITEM_ID_FPV_CONTROLLER)
                && tick_slots.has_item(player, slots, aux, ITEM_ID_FPV_GOGGLES)
        }
        ITEM_ID_MAVIC_3T => tick_slots.has_item(player, slots, aux, ITEM_ID_MAVIC_RC),
        _ => {
            tick_slots.has_item(player, slots, aux, ITEM_ID_UAV_TABLET)
                || tick_slots.has_item(player, slots, aux, ITEM_ID_TACTICAL_RADIO)
        }
    }
}

fn fixed_wing_jammer_intensity_01(raw_jammer_int: f32, spec: &UavSpec) -> f32 {
    sector0_radio::jamming::normalize_uav_jammer_intensity_01(
        raw_jammer_int,
        effective_ew_susceptibility(spec),
    )
}

fn can_uav_auto_spot(uav: &ActiveUav) -> bool {
    if uav.team_id == TEAM_NEUTRAL {
        return false;
    }
    if uav.spec_id != ITEM_ID_RQ20_PUMA && uav.spec_id != ITEM_ID_MAVIC_3T {
        return false;
    }
    if uav.is_grounded_idle() || uav.phase() == UavFlightPhase::BurningSpiral {
        return false;
    }
    uav.has_active_link() && !uav.gimbal_destroyed
}

fn resolve_detached_quad_mode(
    q: &mut QuadUavState,
    rth_latched: &mut bool,
    link_lost: &mut bool,
) -> QuadFlightMode {
    if q.grounded_idle {
        if q.params.supports_hover_hold {
            QuadFlightMode::HoverRecon
        } else {
            QuadFlightMode::Stabilized
        }
    } else if q.detached_hover && q.remaining_battery_s > 0.0 && !*link_lost {
        // Intentional disconnect hold for both FPV & Mavic while RF/fiber link & battery hold.
        QuadFlightMode::HoverRecon
    } else if q.params.supports_hover_hold && q.remaining_battery_s > 0.0 && !*link_lost {
        // Detached Mavic maintains safe GPS hover only while RF link holds (no EW link loss).
        QuadFlightMode::HoverRecon
    } else {
        // Detached FPV drops ballistically; EW-jammed detached Mavic triggers FailsafeRthOrHover (RTH).
        q.detached_hover = false;
        if q.params.supports_rth && *link_lost && q.remaining_battery_s > 0.0 {
            *rth_latched = true;
        }
        if !q.params.supports_rth {
            *link_lost = true;
        }
        QuadFlightMode::FailsafeRthOrHover
    }
}

fn mavic_rth_landing_target_y(home_surface_y: f64) -> f64 {
    home_surface_y + MAVIC_RTH_HOVER_CLEARANCE_M
}

fn should_exclude_player_capsule_for_rth(uav: &ActiveUav, player_ent: Entity) -> bool {
    if uav.owner_entity != Some(player_ent) && uav.operator_live != Some(player_ent) {
        return false;
    }
    matches!(
        &uav.dynamics,
        UavFlightDynamics::Quad(q)
            if q.params.supports_rth
                && (uav.rth_latched || q.phase == UavFlightPhase::FailsafeRthOrHover)
    )
}

#[derive(Debug, Clone)]
pub struct DeployedLauncher {
    pub launcher_id: u32,
    pub owner_entity: Option<Entity>,
    pub owner_entity_id: u32,
    pub team_id: u8,
    pub spec_id: String,
    pub pos: DVec3,
    pub yaw_rad: f32,
    pub target_yaw_rad: Option<f32>,
    pub yaw_rotate_remaining_s: f32,
    pub deploy_remaining_s: f32,
    pub reload_remaining_s: f32,
    pub firing_remaining_s: f32,
    pub loaded_drone: bool,
    pub reserve_drones: u8,
    pub hp: f32,
    pub max_hp: f32,
    pub despawned: bool,
    pub pending_launch: Option<(Entity, u32, u8, UavLaunchOrderMsg)>,
    pub dirty: bool,
}

impl DeployedLauncher {
    pub fn state_code(&self) -> u8 {
        if self.despawned {
            LAUNCHER_STATE_DESPAWNED
        } else if self.firing_remaining_s > 0.0 {
            LAUNCHER_STATE_FIRING
        } else if self.deploy_remaining_s > 0.0 || self.reload_remaining_s > 0.0 {
            LAUNCHER_STATE_RELOADING
        } else if self.loaded_drone {
            LAUNCHER_STATE_ARMED
        } else {
            LAUNCHER_STATE_EMPTY
        }
    }

    pub fn reload_progress(&self, spec: &LauncherSpec) -> f32 {
        let reload_dur = launcher_reload_duration_s(spec);
        if self.deploy_remaining_s > 0.0 && spec.operation.deploy_time_s > 0.0 {
            (1.0 - self.deploy_remaining_s / spec.operation.deploy_time_s).clamp(0.0, 1.0)
        } else if self.reload_remaining_s > 0.0 && reload_dur > 0.0 {
            (1.0 - self.reload_remaining_s / reload_dur).clamp(0.0, 1.0)
        } else if self.loaded_drone {
            1.0
        } else {
            0.0
        }
    }

    pub fn to_wire(&self, spec: &LauncherSpec) -> UavLauncherStateMsg {
        UavLauncherStateMsg {
            launcher_id: self.launcher_id,
            team_id: self.team_id,
            spec_id: self.spec_id.clone(),
            pos: self.pos.to_array(),
            yaw_rad: self.yaw_rad,
            state: self.state_code(),
            reload_progress: self.reload_progress(spec),
            reserve_drones: self.reserve_drones,
        }
    }
}

#[derive(Resource, Debug)]
pub struct UavRegistry {
    pub launchers: Vec<DeployedLauncher>,
    pub active_uavs: Vec<ActiveUav>,
    pub live_cameras: HashMap<Entity, u32>,
    pub(crate) last_stream_chunk: HashMap<Entity, (i32, i32)>,
    pub(crate) prev_peer_visual_non_empty: bool,
    pub(crate) prepped_payload_counts: HashMap<Entity, u8>,
    pub(crate) prev_vehicle_poses: HashMap<u32, DVec3>,
    next_uav_id: u32,
    next_launcher_id: u32,
    next_drop_id: u32,
}

impl Default for UavRegistry {
    fn default() -> Self {
        Self {
            launchers: Vec::new(),
            active_uavs: Vec::new(),
            live_cameras: HashMap::new(),
            last_stream_chunk: HashMap::new(),
            prev_peer_visual_non_empty: false,
            prepped_payload_counts: HashMap::new(),
            prev_vehicle_poses: HashMap::new(),
            next_uav_id: 1,
            next_launcher_id: 1,
            next_drop_id: 1,
        }
    }
}

impl UavRegistry {
    pub fn alloc_uav_id(&mut self) -> u32 {
        let id = self.next_uav_id.max(1);
        self.next_uav_id = id.wrapping_add(1).max(1);
        id
    }

    pub fn alloc_launcher_id(&mut self) -> u32 {
        let id = self.next_launcher_id.max(1);
        self.next_launcher_id = id.wrapping_add(1).max(1);
        id
    }

    pub fn alloc_drop_id(&mut self) -> u32 {
        let id = self.next_drop_id.max(1);
        self.next_drop_id = id.wrapping_add(1).max(1);
        id
    }

    pub fn team_uav_count(&self, team_id: u8) -> usize {
        self.active_uavs
            .iter()
            .filter(|u| u.team_id == team_id)
            .count()
    }

    pub fn can_spawn_for_team(&self, team_id: u8) -> bool {
        self.can_spawn_for_team_with_extra(team_id, &[])
    }

    pub fn can_spawn_for_team_with_extra(&self, team_id: u8, extra: &[ActiveUav]) -> bool {
        let total = self.active_uavs.len() + extra.len();
        let team =
            self.team_uav_count(team_id) + extra.iter().filter(|u| u.team_id == team_id).count();
        total < MAX_UAV_STATES && team < MAX_UAVS_PER_TEAM
    }

    pub fn find_uav(&self, uav_id: u32) -> Option<&ActiveUav> {
        self.active_uavs.iter().find(|u| u.uav_id == uav_id)
    }

    pub fn find_uav_mut(&mut self, uav_id: u32) -> Option<&mut ActiveUav> {
        self.active_uavs.iter_mut().find(|u| u.uav_id == uav_id)
    }

    pub fn find_launcher(&self, launcher_id: u32) -> Option<&DeployedLauncher> {
        self.launchers
            .iter()
            .find(|l| l.launcher_id == launcher_id && !l.despawned)
    }

    pub fn find_launcher_mut(&mut self, launcher_id: u32) -> Option<&mut DeployedLauncher> {
        self.launchers
            .iter_mut()
            .find(|l| l.launcher_id == launcher_id && !l.despawned)
    }

    pub fn operator_live_uav(&self, player: Entity) -> Option<&ActiveUav> {
        let uav_id = self.live_cameras.get(&player).copied()?;
        self.find_uav(uav_id)
    }

    pub fn operator_live_uav_mut(&mut self, player: Entity) -> Option<&mut ActiveUav> {
        let uav_id = self.live_cameras.get(&player).copied()?;
        self.find_uav_mut(uav_id)
    }

    pub fn detach_operator_camera(
        &mut self,
        player: Entity,
        intentional_exit: bool,
    ) -> Option<u32> {
        self.last_stream_chunk.remove(&player);
        let prev_id = self.live_cameras.remove(&player)?;
        if let Some(uav) = self.find_uav_mut(prev_id) {
            if uav.operator_live == Some(player) {
                uav.operator_live = None;
            }
            safe_transition_uav_on_detach(uav, intentional_exit);
        }
        Some(prev_id)
    }
}

#[inline]
pub fn column_pos_from_world(pos: DVec3) -> Option<ColumnPos> {
    if !pos.is_finite() {
        return None;
    }
    let bx = pos.x.clamp(-30_000_000.0, 30_000_000.0).floor() as i32;
    let bz = pos.z.clamp(-30_000_000.0, 30_000_000.0).floor() as i32;
    Some(ColumnPos::new(bx >> 4, bz >> 4))
}

/// Ref-counted chunk ticket tracker keeping `ColumnLoading` active around every active UAV.
#[derive(Resource, Default, Debug)]
pub struct UavChunkTicketTracker {
    uav_columns: HashMap<u32, ColumnPos>,
    column_counts: HashMap<ColumnPos, usize>,
}

impl UavChunkTicketTracker {
    pub fn tracked_uav_count(&self) -> usize {
        self.uav_columns.len()
    }

    pub fn uav_column(&self, uav_id: u32) -> Option<ColumnPos> {
        self.uav_columns.get(&uav_id).copied()
    }

    pub fn column_refcount(&self, col: ColumnPos) -> usize {
        self.column_counts.get(&col).copied().unwrap_or(0)
    }

    fn increment_column(&mut self, col: ColumnPos, loading: &mut ColumnLoading) {
        let count = self.column_counts.entry(col).or_insert(0);
        if *count == 0 {
            loading.add_ticket(col);
        }
        *count += 1;
    }

    fn decrement_column(&mut self, col: ColumnPos, loading: &mut ColumnLoading) {
        if let Some(count) = self.column_counts.get_mut(&col) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.column_counts.remove(&col);
                loading.remove_ticket(col);
            }
        }
    }

    fn for_each_ring_col(center: ColumnPos, mut f: impl FnMut(ColumnPos)) {
        for dz in -1..=1 {
            for dx in -1..=1 {
                f(ColumnPos::new(center.x + dx, center.z + dz));
            }
        }
    }

    fn increment_ring(&mut self, center: ColumnPos, loading: &mut ColumnLoading) {
        Self::for_each_ring_col(center, |col| self.increment_column(col, loading));
    }

    fn decrement_ring(&mut self, center: ColumnPos, loading: &mut ColumnLoading) {
        Self::for_each_ring_col(center, |col| self.decrement_column(col, loading));
    }

    /// Synchronizes `ColumnLoading` tickets with all active `(uav_id, world_pos)` pairs.
    /// Maintains a ref-counted 3x3 ring around each UAV's anchored chunk, re-anchoring only
    /// on >= 2-chunk displacement (1-chunk hysteresis) and always adding new tickets before removing old ones.
    pub fn sync_uavs(
        &mut self,
        active_positions: impl Iterator<Item = (u32, DVec3)>,
        loading: &mut ColumnLoading,
    ) {
        let mut desired: HashMap<u32, ColumnPos> = HashMap::new();
        for (uav_id, pos) in active_positions {
            if let Some(col) = column_pos_from_world(pos) {
                desired.insert(uav_id, col);
            }
        }

        for (&uav_id, &new_col) in &desired {
            match self.uav_columns.get(&uav_id).copied() {
                Some(old_col)
                    if (new_col.x - old_col.x)
                        .abs()
                        .max((new_col.z - old_col.z).abs())
                        < 2 => {}
                Some(old_col) => {
                    self.increment_ring(new_col, loading);
                    self.decrement_ring(old_col, loading);
                    self.uav_columns.insert(uav_id, new_col);
                }
                None => {
                    self.increment_ring(new_col, loading);
                    self.uav_columns.insert(uav_id, new_col);
                }
            }
        }

        let removed: Vec<(u32, ColumnPos)> = self
            .uav_columns
            .iter()
            .filter(|(id, _)| !desired.contains_key(id))
            .map(|(&id, &col)| (id, col))
            .collect();
        for (uav_id, old_col) in removed {
            self.uav_columns.remove(&uav_id);
            self.decrement_ring(old_col, loading);
        }
    }
}

/// Marker component distinguishing a `StrategicCameraView` managed by UAV live camera
/// so closing the artillery map does not tear down UAV chunk streaming.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct UavCameraStreamActive;

#[derive(Resource, Debug, Default)]
pub struct PlayerPrevHpSnapshot(pub HashMap<Entity, f32>);

#[derive(Resource, Debug, Default)]
struct TelemetryCadenceTimer(f32);

#[derive(Clone, Default)]
pub struct Sector0UavPlugin;

pub type UavPlugin = Sector0UavPlugin;

impl Plugin for Sector0UavPlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            sub_app.insert_resource(UavCatalog::load_default());
            sub_app.init_resource::<UavRegistry>();
            sub_app.init_resource::<UavChunkTicketTracker>();
            sub_app.init_resource::<PreppedDroneLoadouts>();
            sub_app.init_resource::<BenchSessions>();
            sub_app.add_systems(
                FixedUpdate,
                (
                    bind_bench_profiles
                        .in_set(TickSet::Simulate)
                        .after(process_movement)
                        .before(process_uav_packets),
                    sync_bench_profiles
                        .in_set(TickSet::Simulate)
                        .after(process_uav_packets),
                ),
            );
            sub_app.init_resource::<ActiveDroppedMunitions>();
            sub_app.init_resource::<PlayerPrevHpSnapshot>();
            sub_app.init_resource::<TelemetryCadenceTimer>();
            sub_app.add_systems(
                FixedUpdate,
                (
                    send_existing_uavs_and_launchers_to_joined_players
                        .in_set(TickSet::Simulate)
                        .after(process_movement),
                    process_uav_packets
                        .in_set(TickSet::Simulate)
                        .after(process_movement)
                        .before(crate::vehicle_plugin::process_vehicle_client_packets),
                    step_launchers_and_uavs
                        .in_set(TickSet::Simulate)
                        .after(crate::vehicle_plugin::step_tactical_intel)
                        .before(crate::ballistics_plugin::spawn_fragment_bursts),
                    uav_post_tick_sync
                        .in_set(TickSet::Simulate)
                        .after(crate::medical_plugin::step_medical_simulation)
                        .after(crate::ew_jammer_plugin::step_ew_jammers)
                        .after(crate::destruct_plugin::process_explosions)
                        .after(crate::ballistics_plugin::step_projectiles),
                ),
            );
        });
    }
}

#[inline]
pub fn uav_world_rotation(yaw_rad: f32, pitch_rad: f32, roll_rad: f32) -> Quat {
    Quat::from_euler(
        glam::EulerRot::YXZ,
        finite_f32(yaw_rad, 0.0),
        finite_f32(pitch_rad, 0.0),
        finite_f32(roll_rad, 0.0),
    )
}

#[inline]
fn finite_f32(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

#[inline]
fn wrap_angle_rad(mut angle: f32) -> f32 {
    if !angle.is_finite() {
        return 0.0;
    }
    angle = (angle + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    angle
}

#[inline]
fn dir_from_yaw_pitch(yaw_rad: f32, pitch_rad: f32) -> DVec3 {
    let cp = f64::from(pitch_rad.cos());
    DVec3::new(
        -f64::from(yaw_rad.sin()) * cp,
        f64::from(pitch_rad.sin()),
        -f64::from(yaw_rad.cos()) * cp,
    )
    .normalize_or(DVec3::NEG_Z)
}

#[inline]
fn yaw_pitch_from_dir(dir: DVec3) -> (f32, f32) {
    let d = dir.normalize_or(DVec3::NEG_Z);
    let horiz = d.x.hypot(d.z).max(1e-6);
    ((-d.x).atan2(-d.z) as f32, (d.y / horiz).atan() as f32)
}

#[inline]
fn look_dir_to_yaw(dir: Vec3) -> f32 {
    if dir.x * dir.x + dir.z * dir.z > 1e-8 {
        (-dir.x).atan2(-dir.z)
    } else {
        0.0
    }
}

#[inline]
fn player_body_pos(tf: &Transform) -> DVec3 {
    DVec3::from_array(tf.translation.to_array())
}

#[inline]
fn player_eye_pos(tf: &Transform) -> DVec3 {
    DVec3::new(tf.translation.x, tf.translation.y + 1.62, tf.translation.z)
}

fn world_ray_hits_obb(
    origin: DVec3,
    dir: DVec3,
    max_dist: f64,
    center: DVec3,
    rot: Quat,
    half_extents: Vec3,
) -> Option<(f64, Vec3)> {
    let inv_rot = rot.inverse();
    let local_o = inv_rot * (origin - center).as_vec3();
    let local_d = (inv_rot * dir.as_vec3()).normalize_or_zero();
    if local_d.length_squared() <= 1e-8 {
        return None;
    }
    let (t_local, n_local) = ray_aabb_with_normal(local_o, local_d, -half_extents, half_extents)?;
    let t = f64::from(t_local);
    if !t.is_finite() || t > max_dist {
        return None;
    }
    Some((t, (rot * n_local).normalize_or(Vec3::Y)))
}

pub fn segment_intersects_smoke_clouds(
    start: DVec3,
    end: DVec3,
    clouds: &[SmokeCloudEntry],
) -> bool {
    let seg = end - start;
    let seg_len_sq = seg.length_squared();
    clouds.iter().any(|cloud| {
        if cloud.remaining_s <= 0.0
            || !cloud.center.is_finite()
            || !cloud.radius_m.is_finite()
            || cloud.radius_m <= 0.0
        {
            return false;
        }
        let closest = if seg_len_sq <= 1e-12 {
            start
        } else {
            let t = ((cloud.center - start).dot(seg) / seg_len_sq).clamp(0.0, 1.0);
            start + seg * t
        };
        closest.distance_squared(cloud.center) <= f64::from(cloud.radius_m * cloud.radius_m)
    })
}

pub(crate) fn safe_transition_uav_on_detach(uav: &mut ActiveUav, intentional_exit: bool) {
    uav.last_fpv_input = None;
    let fiber_snapped = uav.fiber_track.as_ref().is_some_and(|f| f.snapped);
    let signal_lost = uav.link_q < 0.05 || fiber_snapped;
    match &mut uav.dynamics {
        UavFlightDynamics::FixedWing(fw) => {
            if fw.phase == UavFlightPhase::ManualFpvFlight && uav.optical_lock_vehicle_id == 0 {
                // Lancet without OpticalLock returns safely to orbit over its target zone instead of tumbling.
                fw.phase = UavFlightPhase::LoiterOrbit;
                fw.phase_time_s = 0.0;
            }
        }
        UavFlightDynamics::Quad(q) => {
            if q.engine_damaged {
                q.detached_hover = false;
                q.mode = QuadFlightMode::FailsafeRthOrHover;
                q.phase = UavFlightPhase::BurningSpiral;
                q.rotor_rpm = 0.0;
            } else if q.grounded_idle {
                q.detached_hover = false;
                q.mode = if q.params.supports_hover_hold {
                    QuadFlightMode::HoverRecon
                } else {
                    QuadFlightMode::Stabilized
                };
                q.phase = UavFlightPhase::GroundedIdle;
                q.rotor_rpm = 0.0;
            } else if intentional_exit
                && !signal_lost
                && !uav.rth_latched
                && q.remaining_battery_s > 0.0
            {
                q.detached_hover = true;
                q.mode = QuadFlightMode::HoverRecon;
                q.phase = UavFlightPhase::ManualHoverRecon;
            } else if q.params.supports_hover_hold
                && q.remaining_battery_s > 0.0
                && !uav.rth_latched
                && !signal_lost
            {
                q.detached_hover = false;
                q.mode = QuadFlightMode::HoverRecon;
                q.phase = UavFlightPhase::ManualHoverRecon;
            } else {
                q.detached_hover = false;
                q.mode = QuadFlightMode::FailsafeRthOrHover;
                q.phase = UavFlightPhase::FailsafeRthOrHover;
                if !q.params.supports_rth {
                    q.rotor_rpm = 0.0;
                }
            }
        }
    }
}

pub fn ordnance_to_shell_def(ord: &OrdnanceSpec, impact_speed_mps: f32) -> ShellDef {
    ShellDef {
        id: ord.id.clone(),
        display_name: ord.display_name.clone(),
        kind: ord.shell_kind.unwrap_or(ShellKind::He),
        caliber_mm: ord.caliber_mm.max(1.0),
        mass_kg: ord.mass_kg.max(ord.explosive_mass_kg).max(0.1),
        muzzle_velocity_mps: impact_speed_mps.max(1.0),
        pen_0deg_mm: ord.pen_0deg_mm,
        pen_60deg_mm: ord.pen_60deg_mm,
        normalization_deg: 0.0,
        ricochet_start_deg: 89.0,
        ricochet_guaranteed_deg: 90.0,
        explosive_mass_kg: ord.explosive_mass_kg,
        blast_radius_m: ord.blast_radius_m,
        spall_cone_deg: 45.0,
        spall_rays: ord.spall_rays,
        drag_coeff: ord.drag_coeff.max(0.0),
        max_flight_time_s: 10.0,
        projectile_model_id: None,
        projectile_render_scale: 1.0,
        propellant_charges: Vec::new(),
        rocket_motor: None,
        guidance: None,
        smoke_cloud_radius_m: 0.0,
        smoke_cloud_duration_s: 0.0,
        smoke_blocks_thermal: false,
    }
}

pub fn warhead_to_shell_def(spec: &UavSpec) -> Option<ShellDef> {
    let w = spec.warhead.as_ref()?;
    Some(ShellDef {
        id: w.shell_id.clone(),
        display_name: spec.display_name.clone(),
        kind: w.shell_kind,
        caliber_mm: w.caliber_mm,
        mass_kg: spec.flight.mass_kg.max(w.tnt_eq_kg),
        muzzle_velocity_mps: spec
            .flight
            .dive_speed_max_mps
            .max(spec.flight.cruise_speed_mps),
        pen_0deg_mm: w.pen_0deg_mm,
        pen_60deg_mm: w.pen_60deg_mm,
        normalization_deg: 0.0,
        ricochet_start_deg: 89.0,
        ricochet_guaranteed_deg: 90.0,
        explosive_mass_kg: w.tnt_eq_kg,
        blast_radius_m: w.blast_radius_m,
        spall_cone_deg: 45.0,
        spall_rays: w.spall_rays,
        drag_coeff: 0.001,
        max_flight_time_s: 10.0,
        projectile_model_id: None,
        projectile_render_scale: 1.0,
        propellant_charges: Vec::new(),
        rocket_motor: None,
        guidance: None,
        smoke_cloud_radius_m: 0.0,
        smoke_cloud_duration_s: 0.0,
        smoke_blocks_thermal: false,
    })
}

pub(crate) fn warhead_fragment_shell_def(spec: &UavSpec) -> Option<ShellDef> {
    let w = spec.warhead.as_ref()?;
    Some(ShellDef {
        id: format!("{}_frag", w.shell_id),
        display_name: format!("{} Fragments", spec.display_name),
        kind: sector0_data::ammo::ShellKind::Bullet,
        caliber_mm: 7.62,
        mass_kg: (w.fragments.mass_max_g * 0.001).max(0.01),
        muzzle_velocity_mps: w.fragments.speed_max_mps.max(850.0),
        pen_0deg_mm: w.fragments.rha_pen_max_mm,
        pen_60deg_mm: w.fragments.rha_pen_min_mm,
        normalization_deg: 0.0,
        ricochet_start_deg: 75.0,
        ricochet_guaranteed_deg: 85.0,
        explosive_mass_kg: 0.0,
        blast_radius_m: 0.0,
        spall_cone_deg: 10.0,
        spall_rays: 0,
        drag_coeff: w.fragments.drag_min_inv_m.max(0.01),
        max_flight_time_s: 1.6,
        projectile_model_id: None,
        projectile_render_scale: 1.0,
        propellant_charges: Vec::new(),
        rocket_motor: None,
        guidance: None,
        smoke_cloud_radius_m: 0.0,
        smoke_cloud_duration_s: 0.0,
        smoke_blocks_thermal: false,
    })
}

pub(crate) fn shahed_blast_source_kind(spec: &UavSpec) -> u8 {
    if spec.class == UavClass::LoiteringHeavy || spec.id == "shahed_136" {
        BLAST_SOURCE_SHAHED_DETONATION
    } else {
        BLAST_SOURCE_EXPLOSION
    }
}

fn fuel_fire_patch_count(uav: &ActiveUav, spec: &UavSpec) -> u8 {
    let Some(w) = spec.warhead.as_ref() else {
        return 0;
    };
    if w.fuel_fire_patches_max == 0 {
        return 0;
    }
    let ratio = (uav.remaining_fuel_s() / spec.flight.max_fuel_s.max(1.0)).clamp(0.0, 1.0);
    let span = w
        .fuel_fire_patches_max
        .saturating_sub(w.fuel_fire_patches_min);
    let count = f32::from(w.fuel_fire_patches_min) + f32::from(span) * ratio;
    (count.round() as u8).clamp(w.fuel_fire_patches_min, w.fuel_fire_patches_max)
}

fn mark_atlas_dirty_for_blast(atlas: Option<&mut MapSurfaceAtlas>, center: DVec3, power: f32) {
    let Some(atlas) = atlas else {
        return;
    };
    if !center.is_finite() || !power.is_finite() || power <= 0.0 {
        return;
    }
    let cx = center.x.floor() as i32;
    let cz = center.z.floor() as i32;
    let r = (power.ceil() as i32).clamp(1, 32).saturating_add(1);
    atlas.mark_dirty_rect(
        cx.saturating_sub(r),
        cz.saturating_sub(r),
        cx.saturating_add(r),
        cz.saturating_add(r),
    );
}

#[allow(clippy::too_many_arguments)]
fn queue_warhead_detonation(
    uav: &ActiveUav,
    spec: &UavSpec,
    pos: DVec3,
    normal: Vec3,
    in_dir: Vec3,
    airburst: bool,
    explosions: &mut MessageWriter<ExplosionRequest>,
    frag_bursts: &mut PendingFragmentBursts,
    map_atlas: Option<&mut MapSurfaceAtlas>,
) {
    let Some(w) = spec.warhead.as_ref() else {
        return;
    };
    let tnt_blast = (w.tnt_eq_kg * w.blast_energy_frac).max(0.1);
    let fire_count = if airburst {
        0
    } else {
        fuel_fire_patch_count(uav, spec)
    };
    let crater_depth = if airburst {
        0
    } else {
        i32::from(w.max_crater_depth)
    };
    explosions.write(ExplosionRequest {
        center: pos,
        in_dir,
        seed: u64::from(uav.uav_id) ^ pos.x.to_bits(),
        blast_power: w.blast_power,
        blast_radius_m: w.blast_radius_m,
        max_crater_depth: crater_depth,
        exclude_player: None,
        tnt_eq_kg_override: Some(tnt_blast),
        blast_source_kind: shahed_blast_source_kind(spec),
        overpressure_plate_max_mm: w.overpressure_plate_max_mm,
        overpressure_reach_m: w.overpressure_reach_m,
        spawn_fuel_fire_count: fire_count,
        max_crater_depth_override: Some(crater_depth),
        smoke_tnt_kg: None,
    });
    mark_atlas_dirty_for_blast(map_atlas, pos, w.blast_power);

    frag_bursts.0.push(CustomFragmentBurst {
        origin: pos,
        normal,
        spherical: airburst,
        profile: w.fragments.clone(),
        owner_entity: uav.owner_entity,
        team_id: uav.team_id,
    });
}

#[allow(clippy::too_many_arguments)]
fn queue_ordnance_detonation(
    source_id: u32,
    owner_entity: Option<Entity>,
    team_id: u8,
    ord: &OrdnanceSpec,
    pos: DVec3,
    normal: Vec3,
    in_dir: Vec3,
    airburst: bool,
    explosions: &mut MessageWriter<ExplosionRequest>,
    frag_bursts: &mut PendingFragmentBursts,
    map_atlas: Option<&mut MapSurfaceAtlas>,
) {
    let tnt_blast = (ord.explosive_mass_kg * ord.blast_energy_frac).max(0.015);
    let crater_depth = if airburst {
        0
    } else {
        i32::from(ord.max_crater_depth)
    };
    let source_kind = match ord.kind {
        OrdnanceKind::FragGrenade => BLAST_SOURCE_GRENADE_BLAST,
        OrdnanceKind::DropMunition if ord.id == ITEM_ID_VOG_17_DROP => BLAST_SOURCE_GRENADE_BLAST,
        _ => BLAST_SOURCE_EXPLOSION,
    };
    let overpressure_plate_max_mm = match ord.shell_kind {
        Some(ShellKind::He) => ord.pen_0deg_mm.clamp(6.0, 20.0),
        _ => (ord.blast_power * 4.5).clamp(6.0, 20.0),
    };
    explosions.write(ExplosionRequest {
        center: pos,
        in_dir,
        seed: u64::from(source_id) ^ pos.x.to_bits(),
        blast_power: ord.blast_power,
        blast_radius_m: ord.blast_radius_m,
        max_crater_depth: crater_depth,
        exclude_player: None,
        tnt_eq_kg_override: Some(tnt_blast),
        blast_source_kind: source_kind,
        overpressure_plate_max_mm,
        overpressure_reach_m: (ord.blast_radius_m * 0.85).clamp(1.8, 5.0),
        spawn_fuel_fire_count: 0,
        max_crater_depth_override: Some(crater_depth),
        smoke_tnt_kg: None,
    });
    mark_atlas_dirty_for_blast(map_atlas, pos, ord.blast_power);
    if let Some(profile) = ord.fragments.as_ref() {
        frag_bursts.0.push(CustomFragmentBurst {
            origin: pos,
            normal,
            spherical: airburst,
            profile: profile.clone(),
            owner_entity,
            team_id,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_vehicle_ordnance_hit(
    source_id: u32,
    owner_entity: Option<Entity>,
    v_ent: Entity,
    prev: DVec3,
    entry_world: DVec3,
    seg_dir: DVec3,
    norm: Vec3,
    speed_mps: f32,
    shell: &ShellDef,
    blast_radius_m: f32,
    vehicles: &mut Query<(Entity, &mut Vehicle)>,
    veh_catalog: &VehicleCatalog,
    seated_players: &Query<(Entity, &Owner, &VehicleOccupant), With<Player>>,
    players: &Query<(Entity, &Owner, &Transform, Option<&VehicleOccupant>), With<Player>>,
    med_damage: &mut MessageWriter<PlayerMedicalDamageEvent>,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
) -> bool {
    let Ok((_, mut target)) = vehicles.get_mut(v_ent) else {
        return false;
    };
    let (Some(vspec), Some(geo)) = (
        veh_catalog.get(&target.spec_id),
        veh_catalog.geo(&target.spec_id),
    ) else {
        return false;
    };
    let bones = compute_vehicle_bones(geo, vspec, &target);
    let was_on_fire = target.damage.fuel_fire_active;
    let seed = u64::from(source_id) ^ u64::from(target.id);
    let primary = resolve_vehicle_hit(
        vspec,
        &mut target.damage,
        &bones,
        shell,
        prev,
        seg_dir,
        speed_mps,
        seed,
    );
    let (mut outcome, resolved_dir) = if let Some(out) = primary {
        (out, seg_dir)
    } else {
        // Inflated OBB fallback or grazing/proximity blast missed thin plate ray: re-aim toward hull/turret center.
        let chassis_pos = target.chassis.pos;
        let aim_center = chassis_pos + DVec3::Y * 1.15;
        let to_center = aim_center - entry_world;
        let probe_dir = if to_center.length_squared() > 1e-6 {
            to_center.normalize()
        } else {
            DVec3::NEG_Y
        };
        let inv_u = 1.0 / vspec.units_per_meter.max(1.0);
        let hull_half = Vec3::from_array(vspec.mobility.hull_half_extents_u) * inv_u;
        // Back the probe outside the hull/turret/ERA bounding sphere so it always strikes the facing exterior plate.
        let outer_radius = f64::from(hull_half.max_element() + 2.5).max(5.5);
        let probe_origin = aim_center - probe_dir * outer_radius;
        let probe_speed = speed_mps.max(40.0);
        if let Some(out) = resolve_vehicle_hit(
            vspec,
            &mut target.damage,
            &bones,
            shell,
            probe_origin,
            probe_dir,
            probe_speed,
            seed ^ 0x517C_C1B7_2722_0A95,
        ) {
            (out, probe_dir)
        } else if let Some(roof_out) = resolve_vehicle_hit(
            vspec,
            &mut target.damage,
            &bones,
            shell,
            chassis_pos + DVec3::Y * 4.5,
            DVec3::NEG_Y,
            probe_speed,
            seed ^ 0xA24B_AED4_963E_E407,
        ) {
            (roof_out, DVec3::NEG_Y)
        } else {
            return false;
        }
    };

    // Spec §2.4: 40mm HEDP penetrating engine/fuel compartment has 45% MTO fire chance.
    if shell.id == ITEM_ID_HEDP_DROP_MUN
        && outcome.kind == ImpactKind::Penetration
        && !target.damage.fuel_fire_active
    {
        let hit_mto = outcome.xray.module_deltas.iter().any(|d| {
            target
                .damage
                .modules
                .iter()
                .find(|m| m.id == d.id)
                .is_some_and(|m| {
                    matches!(
                        m.kind,
                        sector0_data::armor::ModuleKind::Engine
                            | sector0_data::armor::ModuleKind::Transmission
                            | sector0_data::armor::ModuleKind::FuelTank
                    )
                })
        });
        let fire_roll =
            (seed ^ target.chassis.pos.x.to_bits()).wrapping_mul(0x9E37_79B9_7F4A_7C15) % 100;
        if hit_mto && fire_roll < 45 {
            target.damage.fuel_fire_active = true;
        }
    }

    outcome.xray.target_vehicle_id = target.id;
    broadcast_sector0(
        packets,
        sessions.iter().copied(),
        &ServerMessage::ProjectileImpact(ProjectileImpactMsg {
            projectile_id: source_id,
            pos: entry_world.to_array(),
            normal: norm.to_array(),
            kind: outcome.kind,
            hit_vehicle_id: Some(target.id),
            in_dir: resolved_dir.as_vec3().to_array(),
            caliber_mm: shell.caliber_mm,
            tnt_eq_kg: shell.explosive_mass_kg,
        }),
    );
    broadcast_sector0(
        packets,
        sessions.iter().copied(),
        &ServerMessage::VehicleHitDecal(VehicleHitDecalMsg {
            vehicle_id: target.id,
            parent_bone: outcome.hit_plate_bone.clone(),
            local_pos: outcome.hit_local_pos,
            local_normal: outcome.hit_local_normal,
            caliber_mm: shell.caliber_mm,
            kind: outcome.kind,
            local_dir: outcome.hit_local_dir,
            shell_style: shell_decal_style(shell),
        }),
    );
    if let Some(deco) = veh_catalog.deco_cubes(&target.spec_id) {
        target.destroyed_deco_mask |= collect_blast_deco_bits(
            deco,
            target.destroyed_deco_mask,
            &bones,
            entry_world,
            blast_radius_m.min(4.5),
        );
    }
    if let Some(era_pos) = outcome.era_detonated_pos {
        broadcast_sector0(
            packets,
            sessions.iter().copied(),
            &ServerMessage::VehicleCue(VehicleCueMsg {
                vehicle_id: target.id,
                kind: VehicleCueKind::EraDetonate,
                pos: era_pos.to_array(),
                intensity: 1.0,
            }),
        );
    }
    if !was_on_fire && target.damage.fuel_fire_active {
        for (_, vo, occ) in seated_players {
            if occ.vehicle_entity == v_ent {
                send_sector0_to_player(
                    packets,
                    vo.0,
                    &ServerMessage::VehicleCue(VehicleCueMsg {
                        vehicle_id: target.id,
                        kind: VehicleCueKind::CrewVoice(CrewVoiceKind::FireAlert),
                        pos: target.chassis.pos.to_array(),
                        intensity: 1.0,
                    }),
                );
            }
        }
    }
    if let Some(op) = owner_entity
        && let Some(op_sess) = players
            .iter()
            .find(|(e, _, _, _)| *e == op)
            .map(|(_, o, _, _)| o.0)
    {
        send_sector0_to_player(packets, op_sess, &ServerMessage::XRayHit(outcome.xray));
    }
    if outcome.detach_turret {
        detach_vehicle_turret(&mut target, veh_catalog, packets, sessions, seed);
    }
    if outcome.knocked_out_now || outcome.crew_blast_damage > 0.0 {
        let (dmg, cause, overpressure_kpa, blast_dist_m) = if outcome.crew_blast_damage > 0.0 {
            (
                outcome.crew_blast_damage.max(250.0),
                DamageCause::Blast,
                if outcome.detach_turret { 800.0 } else { 650.0 },
                if outcome.detach_turret { 1.0 } else { 2.0 },
            )
        } else {
            (250.0, DamageCause::VehicleInterior, 0.0, 10.0)
        };
        let impulse = (resolved_dir.as_vec3() * 4.0 + Vec3::Y * 3.0).to_array();
        for (pe, _, occ) in seated_players {
            if occ.vehicle_entity == v_ent {
                med_damage.write(PlayerMedicalDamageEvent {
                    player: pe,
                    hit: AnatomicalHit::default_for(BodyZone::Thorax),
                    damage: dmg,
                    cause,
                    caliber_mm: shell.caliber_mm,
                    overpressure_kpa,
                    blast_dist_m,
                    impulse,
                    ballistic_wound: None,
                    shrapnel_rng_unit: None,
                });
            }
        }
    }
    true
}

fn dist_point_to_vehicle_hull_m(
    vspec: &sector0_data::vehicle::VehicleSpec,
    v: &Vehicle,
    pos: DVec3,
) -> f64 {
    let inv_u = 1.0 / vspec.units_per_meter.max(1.0);
    let hull_half = (Vec3::from_array(vspec.mobility.hull_half_extents_u) * inv_u)
        .max(Vec3::new(1.1, 1.15, 2.0));
    let rot = Quat::from_euler(
        glam::EulerRot::YXZ,
        v.chassis.yaw_rad,
        v.chassis.pitch_rad,
        v.chassis.roll_rad,
    );
    let hull_center = v.chassis.pos + (rot * Vec3::new(0.0, hull_half.y, 0.0)).as_dvec3();
    let local = rot.inverse() * (pos - hull_center).as_vec3();
    let clamped = local.clamp(-hull_half, hull_half);
    f64::from((local - clamped).length())
}

#[allow(clippy::too_many_arguments)]
fn apply_proximity_vehicle_ordnance_hits(
    source_id: u32,
    owner_entity: Option<Entity>,
    detonation_pos: DVec3,
    shell: &ShellDef,
    blast_radius_m: f32,
    impact_speed_mps: f32,
    exclude_vehicle: Option<Entity>,
    vehicles: &mut Query<(Entity, &mut Vehicle)>,
    veh_catalog: &VehicleCatalog,
    seated_players: &Query<(Entity, &Owner, &VehicleOccupant), With<Player>>,
    players: &Query<(Entity, &Owner, &Transform, Option<&VehicleOccupant>), With<Player>>,
    med_damage: &mut MessageWriter<PlayerMedicalDamageEvent>,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
) -> Option<u32> {
    let max_dist_m = f64::from(blast_radius_m.max(0.5) + 1.5);
    let coarse_r_sq = (max_dist_m + 8.0) * (max_dist_m + 8.0);
    let mut best: Option<(bool, f64, Entity, u32, DVec3)> = None;
    for (v_ent, v_ro) in vehicles.iter() {
        if exclude_vehicle == Some(v_ent) {
            continue;
        }
        if v_ro.chassis.pos.distance_squared(detonation_pos) > coarse_r_sq {
            continue;
        }
        let Some(vspec) = veh_catalog.get(&v_ro.spec_id) else {
            continue;
        };
        let dist_m = dist_point_to_vehicle_hull_m(vspec, v_ro, detonation_pos);
        if dist_m > max_dist_m {
            continue;
        }
        let alive = !v_ro.damage.knocked_out;
        let is_better = match best {
            None => true,
            Some((best_alive, best_dist, _, _, _)) => {
                (alive && !best_alive) || (alive == best_alive && dist_m < best_dist)
            }
        };
        if is_better {
            best = Some((alive, dist_m, v_ent, v_ro.id, v_ro.chassis.pos));
        }
    }
    let (_, hull_dist_m, v_ent, veh_id, veh_pos) = best?;
    let aim_center = veh_pos + DVec3::Y * 1.15;
    let to_center = aim_center - detonation_pos;
    let seg_dir = if to_center.length_squared() > 1e-6 {
        to_center.normalize()
    } else {
        DVec3::NEG_Y
    };
    let prev = detonation_pos - seg_dir * 0.35;
    let norm = (-seg_dir).as_vec3().normalize_or(Vec3::Y);
    let standoff_he_shell;
    let effective_shell = if shell.kind == ShellKind::Heat && hull_dist_m > 0.65 {
        // Shaped-charge jets disperse rapidly in air; beyond 0.65 m standoff resolve as HE blast/frag only.
        let standoff_pen_0 = shell.pen_0deg_mm.min(18.0);
        standoff_he_shell = ShellDef {
            kind: ShellKind::He,
            pen_0deg_mm: standoff_pen_0,
            pen_60deg_mm: shell.pen_60deg_mm.min(10.0).min(standoff_pen_0 * 0.5),
            spall_rays: 0,
            ..shell.clone()
        };
        &standoff_he_shell
    } else {
        shell
    };
    if apply_vehicle_ordnance_hit(
        source_id,
        owner_entity,
        v_ent,
        prev,
        detonation_pos,
        seg_dir,
        norm,
        impact_speed_mps.max(40.0),
        effective_shell,
        blast_radius_m,
        vehicles,
        veh_catalog,
        seated_players,
        players,
        med_damage,
        packets,
        sessions,
    ) {
        Some(veh_id)
    } else {
        None
    }
}

fn raycast_ground_surface_y_bounded(
    pos: DVec3,
    max_dist_m: f64,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
) -> f64 {
    let fallback = f64::from(GROUND_SURFACE_Y);
    let Some((dv, b)) = view.zip(blocks) else {
        return fallback;
    };
    if let Some(hit) = raycast_voxels(dv, b, Some(tick_broken), pos, DVec3::NEG_Y, max_dist_m) {
        hit.pos.y
    } else {
        fallback
    }
}

fn raycast_ground_surface_y(
    pos: DVec3,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
) -> f64 {
    raycast_ground_surface_y_bounded(pos, 600.0, view, blocks, tick_broken)
}

fn simulate_drop_fall_time_s(agl_m: f32, drag_coeff: f32, init_vy_mps: f32) -> f32 {
    if !agl_m.is_finite() || agl_m <= 0.15 {
        return 0.0;
    }
    let dt = FIXED_TICK_DT_S;
    let k = if drag_coeff.is_finite() {
        drag_coeff.max(0.0)
    } else {
        0.0
    };
    let mut y = (agl_m - 0.15).max(0.0);
    let mut vy = if init_vy_mps.is_finite() {
        init_vy_mps
    } else {
        -0.5
    };
    let mut t = 0.0_f32;
    for _ in 0..400 {
        if y <= 0.0 {
            break;
        }
        let accel = -k * vy.abs() * vy - DROP_GRAVITY_MPS2;
        let next_y = y + (vy + 0.5 * accel * dt) * dt;
        vy += accel * dt;
        if next_y <= 0.0 {
            let frac = (y / (y - next_y).max(1e-5)).clamp(0.0, 1.0);
            t += dt * frac;
            break;
        }
        y = next_y;
        t += dt;
    }
    t
}

fn initial_drop_vel_for_ordnance(uav_vel: DVec3, ordnance_id: &str) -> Vec3 {
    let uv = uav_vel.as_vec3();
    if ordnance_id == ITEM_ID_HEDP_DROP_MUN {
        Vec3::new(uv.x * 0.15, -1.0, uv.z * 0.15)
    } else {
        Vec3::new(uv.x * 0.35, -0.5, uv.z * 0.35)
    }
}

fn build_fpv_telemetry(
    uav: &ActiveUav,
    spec: &UavSpec,
    ground_y: f64,
    catalog: &UavCatalog,
) -> FpvLinkTelemetryMsg {
    let signal_mode = spec.optics.as_ref().map_or(0, |o| match o.signal_mode {
        UavSignalMode::None => 0,
        UavSignalMode::AnalogFpv => 1,
        UavSignalMode::DigitalHd => 2,
        UavSignalMode::LancetCam => 3,
    });
    let max_fuel = match &uav.dynamics {
        UavFlightDynamics::Quad(q) => q.max_battery_s.max(1.0),
        UavFlightDynamics::FixedWing(_) => spec.flight.max_fuel_s.max(1.0),
    };
    let (fiber_optic, fiber_used_m, fiber_tension_01) =
        uav.fiber_track.as_ref().map_or((false, 0.0, 0.0), |f| {
            (true, f.total_length_m, f.tension_01)
        });
    let fiber_max_m = spec.quad.as_ref().map_or(0.0, |q| q.fiber_max_length_m);
    let agl_altitude_m = (uav.pos().y - ground_y).max(0.0) as f32;
    let drop_fall_time_s = if spec.quad.as_ref().is_some_and(|q| q.max_drops > 0) {
        let ord = if !uav.payload_id.is_empty() {
            catalog.get_ordnance(&uav.payload_id)
        } else {
            catalog.get_ordnance(ITEM_ID_F1_FRAG_GRENADE)
        };
        let drag = ord.map_or(0.005, |o| o.drag_coeff);
        let init_vy = if uav.payload_id == ITEM_ID_HEDP_DROP_MUN {
            -1.0
        } else {
            -0.5
        };
        simulate_drop_fall_time_s(agl_altitude_m, drag, init_vy)
    } else {
        0.0
    };
    FpvLinkTelemetryMsg {
        uav_id: uav.uav_id,
        signal_mode,
        link_q: if uav.gimbal_destroyed {
            0.0
        } else {
            uav.link_q.clamp(0.0, 1.0)
        },
        jammer_intensity: uav.jammer_intensity.clamp(0.0, 1.0),
        fiber_optic,
        fiber_used_m,
        fiber_max_m,
        fiber_tension_01,
        battery_ratio: (uav.remaining_fuel_s() / max_fuel).clamp(0.0, 1.0),
        agl_altitude_m,
        drop_fall_time_s,
        optical_lock_vehicle_id: uav.optical_lock_vehicle_id,
        optical_lock_world_pos: uav.optical_lock_point.unwrap_or(DVec3::ZERO).to_array(),
        remaining_drops: uav.remaining_drops,
        loaded_payload_id: uav.payload_id.clone(),
    }
}

#[allow(clippy::too_many_arguments)]
fn attach_operator_live_camera(
    player: Entity,
    owner_session: PlayerSession,
    target_id: u32,
    stream_radius: u8,
    catalog: &UavCatalog,
    registry: &mut UavRegistry,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    if registry.live_cameras.get(&player).copied() != Some(target_id) {
        registry.detach_operator_camera(player, true);
    }
    let focus = {
        let Some(uav) = registry.find_uav_mut(target_id) else {
            return;
        };
        uav.operator_live = Some(player);
        if let UavFlightDynamics::Quad(q) = &mut uav.dynamics {
            q.detached_hover = false;
        }
        uav.ground_lock_pos.unwrap_or_else(|| uav.pos())
    };
    let sec = SectionPos::from(bevy_math::DVec3::new(focus.x, 0.0, focus.z));
    let cx = sec.x.clamp(-1_875_000, 1_875_000);
    let cz = sec.z.clamp(-1_875_000, 1_875_000);
    let clamped_radius = stream_radius.clamp(6, MAX_STRATEGIC_STREAM_RADIUS);
    registry.live_cameras.insert(player, target_id);
    registry.last_stream_chunk.insert(player, (cx, cz));
    commands.entity(player).insert((
        StrategicCameraView {
            center: SectionPos::new(cx, 0, cz),
            radius: clamped_radius,
        },
        UavCameraStreamActive,
    ));

    if let Some(uav) = registry.find_uav_mut(target_id)
        && let Some(spec) = catalog.get_uav(&uav.spec_id)
    {
        let surface_y = raycast_ground_surface_y(uav.pos(), view, blocks, tick_broken);
        let tel = build_fpv_telemetry(uav, spec, surface_y, catalog);
        uav.last_sent_link_q = tel.link_q;
        send_sector0_to_player(
            packets,
            owner_session,
            &ServerMessage::FpvLinkTelemetry(tel),
        );
    }
}

fn detach_telemetry_msg() -> FpvLinkTelemetryMsg {
    FpvLinkTelemetryMsg {
        uav_id: 0,
        signal_mode: 0,
        link_q: 0.0,
        jammer_intensity: 0.0,
        fiber_optic: false,
        fiber_used_m: 0.0,
        fiber_max_m: 0.0,
        fiber_tension_01: 0.0,
        battery_ratio: 0.0,
        agl_altitude_m: 0.0,
        drop_fall_time_s: 0.0,
        optical_lock_vehicle_id: 0,
        optical_lock_world_pos: [0.0; 3],
        remaining_drops: 0,
        loaded_payload_id: String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn force_detach_player_camera(
    player: Entity,
    session: Option<PlayerSession>,
    has_stream_marker: bool,
    has_strategic_view: bool,
    intentional_exit: bool,
    registry: &mut UavRegistry,
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let Some(_prev) = registry.detach_operator_camera(player, intentional_exit) else {
        if has_stream_marker {
            commands
                .entity(player)
                .remove::<(StrategicCameraView, UavCameraStreamActive)>();
        }
        return;
    };
    if has_stream_marker || !has_strategic_view {
        commands
            .entity(player)
            .remove::<(StrategicCameraView, UavCameraStreamActive)>();
    } else {
        commands.entity(player).remove::<UavCameraStreamActive>();
    }
    if let Some(sess) = session {
        send_sector0_to_player(
            packets,
            sess,
            &ServerMessage::FpvLinkTelemetry(detach_telemetry_msg()),
        );
    }
}

type UavPlayerQuery<'w, 's> = Query<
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
        Option<&'static UavCameraStreamActive>,
        Option<&'static StrategicCameraView>,
    ),
    With<Player>,
>;

#[derive(SystemParam)]
struct UavPacketAux<'w, 's> {
    benches: ResMut<'w, BenchSessions>,
    blocks: Option<Res<'w, Blocks>>,
    tick_broken: Res<'w, TickBrokenBlocks>,
    smoke_clouds: Res<'w, SmokeClouds>,
    env_clock: Option<Res<'w, crate::net_bridge::environment::EnvironmentClock>>,
    intel: Option<ResMut<'w, TacticalIntelState>>,
    vehicles: Query<'w, 's, &'static Vehicle>,
    vehicle_catalog: Res<'w, VehicleCatalog>,
    custom_data: Query<'w, 's, &'static CustomData>,
    counts: Query<'w, 's, &'static Count>,
    table: Option<Res<'w, mcrs_minecraft_item_table::ItemTable>>,
    vanilla_req: Option<Res<'w, mcrs_minecraft_vanilla_inventory::VanillaInventoryRequests>>,
    eq_src: Option<Res<'w, crate::equipment_items::EquipmentRequestSource>>,
    view_distances: Query<'w, 's, &'static PlayerViewDistance, With<Player>>,
}

type TickStackRem = HashMap<Entity, u8>;

struct PendingSlotWrite {
    item_id: &'static str,
    count: u8,
    replaced_stack: Option<(Entity, u8)>,
}

#[derive(Default)]
struct TickSlotState {
    stack_rem: TickStackRem,
    used_empty_slots: HashMap<Entity, HashSet<u16>>,
    slot_writes: HashMap<(Entity, u16), PendingSlotWrite>,
}

impl TickSlotState {
    fn count_item(
        &self,
        player: Entity,
        slots: &Slots,
        aux: &UavPacketAux<'_, '_>,
        canonical: &'static str,
    ) -> u32 {
        let real = player_count_item_with_overlay(
            slots,
            &aux.custom_data,
            &aux.counts,
            canonical,
            &self.stack_rem,
        );
        let pending: u32 = self
            .slot_writes
            .iter()
            .filter_map(|(&(pe, _), pw)| {
                (pe == player && pw.item_id == canonical).then_some(u32::from(pw.count))
            })
            .sum();
        real.saturating_add(pending)
    }

    fn has_item(
        &self,
        player: Entity,
        slots: &Slots,
        aux: &UavPacketAux<'_, '_>,
        canonical: &'static str,
    ) -> bool {
        self.count_item(player, slots, aux, canonical) > 0
    }

    fn held_item(
        &self,
        player: Entity,
        slots: Option<&Slots>,
        selected: Option<&Selected>,
        aux: &UavPacketAux<'_, '_>,
    ) -> Option<(u16, &'static str)> {
        let slots = slots?;
        let slot = selected.map_or(0, |s| s.0);
        if slot < 9 {
            let s_idx = u16::from(slot);
            if let Some(pw) = self.slot_writes.get(&(player, s_idx)) {
                return Some((s_idx, pw.item_id));
            }
            if let Some(stack) = slots.get(usize::from(s_idx))
                && self.stack_rem.get(&stack).copied() != Some(0)
                && let Some(id) = aux
                    .custom_data
                    .get(stack)
                    .ok()
                    .and_then(stack_equipment_id_from_custom_data)
            {
                return Some((s_idx, id));
            }
        }
        let off = OFFHAND_SLOT as u16;
        if let Some(pw) = self.slot_writes.get(&(player, off)) {
            return Some((off, pw.item_id));
        }
        slots
            .get(OFFHAND_SLOT)
            .filter(|stack| self.stack_rem.get(stack).copied() != Some(0))
            .and_then(|stack| {
                aux.custom_data
                    .get(stack)
                    .ok()
                    .and_then(stack_equipment_id_from_custom_data)
                    .map(|id| (off, id))
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn consume_item(
        &mut self,
        player: Entity,
        canonical: &'static str,
        qty: u8,
        pref_slot: Option<u16>,
        slots: &Slots,
        aux: &UavPacketAux<'_, '_>,
        commands: &mut Commands,
    ) -> bool {
        if qty == 0 || self.count_item(player, slots, aux, canonical) < u32::from(qty) {
            return false;
        }
        let mut rem = qty;

        // 1) Respect explicit preferred slot if that slot holds a buffered same-tick write.
        if let Some(pref) = pref_slot
            && self
                .slot_writes
                .get(&(player, pref))
                .is_some_and(|pw| pw.item_id == canonical && pw.count > 0)
        {
            rem = self.drain_pending_write(player, pref, rem, commands);
        }

        // 2) Drain untouched / remaining pre-existing slot entities.
        if rem > 0 {
            let real_avail = player_count_item_with_overlay(
                slots,
                &aux.custom_data,
                &aux.counts,
                canonical,
                &self.stack_rem,
            );
            let take_real = rem.min(real_avail.min(u32::from(u8::MAX)) as u8);
            if take_real > 0 {
                if !consume_equipment_item_with_overlay(
                    player,
                    canonical,
                    take_real,
                    pref_slot,
                    slots,
                    &aux.custom_data,
                    &aux.counts,
                    &mut self.stack_rem,
                    commands,
                ) {
                    return false;
                }
                rem -= take_real;
            }
        }

        // 3) Drain any remaining amount from buffered same-tick writes deterministically by slot index.
        if rem > 0 {
            let mut write_slots: Vec<u16> = self
                .slot_writes
                .iter()
                .filter_map(|(&(pe, slot_idx), pw)| {
                    (pe == player && pw.item_id == canonical && pw.count > 0).then_some(slot_idx)
                })
                .collect();
            write_slots.sort_unstable();
            for slot_idx in write_slots {
                if rem == 0 {
                    break;
                }
                rem = self.drain_pending_write(player, slot_idx, rem, commands);
            }
        }
        rem == 0
    }

    fn drain_pending_write(
        &mut self,
        player: Entity,
        slot_idx: u16,
        rem: u8,
        commands: &mut Commands,
    ) -> u8 {
        if rem == 0 {
            return 0;
        }
        let Some(pw) = self.slot_writes.get_mut(&(player, slot_idx)) else {
            return rem;
        };
        let take = rem.min(pw.count);
        pw.count -= take;
        if pw.count == 0 {
            let removed = self.slot_writes.remove(&(player, slot_idx));
            if let Some(PendingSlotWrite {
                replaced_stack: Some((old_ent, old_cnt)),
                ..
            }) = removed
            {
                // Retire the original stack physically if its buffered write was later completely drained.
                commands.entity(old_ent).consume(old_cnt);
            } else if let Some(used) = self.used_empty_slots.get_mut(&player) {
                used.remove(&slot_idx);
            }
        }
        rem - take
    }

    #[allow(clippy::too_many_arguments)]
    fn plan_and_apply_delta(
        &mut self,
        player: Entity,
        invuln: bool,
        slots: &Slots,
        _gm: Option<&PlayerGameMode>,
        aux: &UavPacketAux<'_, '_>,
        takes: &[(&'static str, u8)],
        pref_take_slot: Option<u16>,
        gives: &[(&'static str, u8)],
        commands: &mut Commands,
    ) -> bool {
        if invuln {
            return true;
        }
        // 1) Verify every requested consumption against combined live slots + buffered tick writes.
        if !takes.is_empty() {
            let mut required: HashMap<&'static str, u32> = HashMap::new();
            for &(id, qty) in takes {
                if qty > 0 {
                    *required.entry(id).or_insert(0) += u32::from(qty);
                }
            }
            for (id, qty) in required {
                if self.count_item(player, slots, aux, id) < qty {
                    return false;
                }
            }
        }

        // 2) Pre-plan all inventory returns atomically without modifying state or `commands` on failure.
        let mut sim_used = self
            .used_empty_slots
            .get(&player)
            .cloned()
            .unwrap_or_default();
        let mut sim_writes: HashMap<u16, (&'static str, u8)> = self
            .slot_writes
            .iter()
            .filter_map(|(&(pe, slot), pw)| {
                (pe == player).then_some((slot, (pw.item_id, pw.count)))
            })
            .collect();
        let mut planned_order: Vec<u16> = Vec::new();

        if !gives.is_empty() {
            if aux.table.is_none() || aux.eq_src.is_none() {
                return false;
            }
            for &(raw_id, qty) in gives {
                if qty == 0 {
                    continue;
                }
                let Some(canonical) = canonical_equipment_id(raw_id) else {
                    return false;
                };
                let max_stack = equipment_max_stack_size(canonical);
                let mut remaining = qty;

                if max_stack > 1 {
                    for idx in 0..36_u16 {
                        if remaining == 0 {
                            break;
                        }
                        if let Some(&(w_id, w_cnt)) = sim_writes.get(&idx) {
                            if w_id == canonical && w_cnt < max_stack {
                                let add = remaining.min(max_stack - w_cnt);
                                sim_writes.insert(idx, (canonical, w_cnt + add));
                                if !planned_order.contains(&idx) {
                                    planned_order.push(idx);
                                }
                                remaining -= add;
                            }
                            continue;
                        }
                        let Some(stack) = slots.get(usize::from(idx)) else {
                            continue;
                        };
                        if self.stack_rem.contains_key(&stack) {
                            continue;
                        }
                        let is_match = aux
                            .custom_data
                            .get(stack)
                            .ok()
                            .and_then(stack_equipment_id_from_custom_data)
                            == Some(canonical);
                        if !is_match {
                            continue;
                        }
                        let cur = aux.counts.get(stack).map_or(1, |c| c.get());
                        if cur >= max_stack {
                            continue;
                        }
                        let add = remaining.min(max_stack - cur);
                        sim_writes.insert(idx, (canonical, cur + add));
                        if !planned_order.contains(&idx) {
                            planned_order.push(idx);
                        }
                        remaining -= add;
                    }
                }

                while remaining > 0 {
                    let Some(target_slot) = (0..36_u16).find(|idx| {
                        slots.get(usize::from(*idx)).is_none()
                            && !sim_used.contains(idx)
                            && !sim_writes.contains_key(idx)
                    }) else {
                        return false;
                    };
                    sim_used.insert(target_slot);
                    let put = remaining.min(max_stack);
                    sim_writes.insert(target_slot, (canonical, put));
                    if !planned_order.contains(&target_slot) {
                        planned_order.push(target_slot);
                    }
                    remaining -= put;
                }
            }
        }

        // 3) Commit buffered writes & retire any displaced pre-existing stack entities immediately in `stack_rem`,
        // BEFORE executing `takes`, so a same-tick follow-up packet can never double-consume displaced `S0`.
        for slot_idx in planned_order {
            let Some(&(canonical, final_count)) = sim_writes.get(&slot_idx) else {
                continue;
            };
            if let Some(existing) = self.slot_writes.get_mut(&(player, slot_idx)) {
                existing.item_id = canonical;
                existing.count = final_count;
            } else {
                let replaced_stack = slots.get(usize::from(slot_idx)).map(|orig_stack| {
                    let orig_cnt = aux.counts.get(orig_stack).map_or(1, |c| c.get());
                    self.stack_rem.insert(orig_stack, 0);
                    (orig_stack, orig_cnt)
                });
                self.slot_writes.insert(
                    (player, slot_idx),
                    PendingSlotWrite {
                        item_id: canonical,
                        count: final_count,
                        replaced_stack,
                    },
                );
            }
        }
        self.used_empty_slots.insert(player, sim_used);

        // 4) Commit all consumptions through the unified overlay (`slots` first, then `slot_writes`).
        for &(id, qty) in takes {
            if qty > 0 && !self.consume_item(player, id, qty, pref_take_slot, slots, aux, commands)
            {
                return false;
            }
        }
        true
    }

    fn flush_writes(
        &self,
        players: &UavPlayerQuery<'_, '_>,
        aux: &UavPacketAux<'_, '_>,
        commands: &mut Commands,
    ) {
        if self.slot_writes.is_empty() {
            return;
        }
        let fallback = aux.eq_src.as_deref().map(|s| s.0);
        let vanilla_req = aux.vanilla_req.is_some();
        let mut sorted: Vec<((Entity, u16), &PendingSlotWrite)> =
            self.slot_writes.iter().map(|(&k, v)| (k, v)).collect();
        sorted.sort_by_key(|&((pe, slot), _)| (pe.index_u32(), slot));
        for ((player, slot_idx), pw) in sorted {
            if pw.count == 0 {
                continue;
            }
            let gm = players.get(player).ok().and_then(|p| p.7);
            let _ = place_equipment_in_slot_with_count(
                player,
                pw.item_id,
                pw.count,
                slot_idx,
                gm,
                aux.table.as_deref(),
                vanilla_req,
                fallback,
                commands,
            );
        }
    }
}

fn held_any_sector0_visual_id(
    slots: Option<&Slots>,
    selected: Option<&Selected>,
    custom_data: &Query<&CustomData>,
) -> String {
    let Some(slots) = slots else {
        return String::new();
    };
    let read_id = |slot_idx: usize| -> Option<String> {
        let stack = slots.get(slot_idx)?;
        let cd = custom_data.get(stack).ok()?;
        let id = cd.0.get_string(SECTOR0_ITEM_TAG_KEY)?;
        if !id.is_empty() && id.len() <= 64 {
            Some(id.to_owned())
        } else {
            None
        }
    };
    let slot = usize::from(selected.map_or(0, |s| s.0));
    if slot < 9
        && let Some(id) = read_id(slot)
    {
        return id;
    }
    read_id(OFFHAND_SLOT).unwrap_or_default()
}

fn send_existing_uavs_and_launchers_to_joined_players(
    joined: Query<&Owner, (With<Player>, bevy_ecs::prelude::Added<Player>)>,
    catalog: Res<UavCatalog>,
    registry: Res<UavRegistry>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    for &Owner(session) in &joined {
        for l in &registry.launchers {
            if !l.despawned
                && let Some(spec) = catalog.get_launcher(&l.spec_id)
            {
                send_sector0_to_player(
                    &mut packets,
                    session,
                    &ServerMessage::UavLauncherState(l.to_wire(spec)),
                );
            }
        }
        for u in &registry.active_uavs {
            send_sector0_to_player(
                &mut packets,
                session,
                &ServerMessage::UavSpawn(u.to_spawn_msg()),
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn process_uav_packets(
    dimension: Single<Entity, With<Dimension>>,
    world_view: WorldView<'_, '_>,
    mut reader: MessageReader<Sector0ClientPacket>,
    catalog: Res<UavCatalog>,
    mut registry: ResMut<UavRegistry>,
    mut prepped_loadouts: ResMut<PreppedDroneLoadouts>,
    mut drops: ResMut<ActiveDroppedMunitions>,
    players: UavPlayerQuery<'_, '_>,
    mut aux: UavPacketAux<'_, '_>,
    mut explosions: MessageWriter<ExplosionRequest>,
    mut frag_bursts: ResMut<PendingFragmentBursts>,
    mut pending_backblasts: Option<ResMut<PendingBackblasts>>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    let sessions: Vec<PlayerSession> = players
        .iter()
        .map(|(_, o, _, _, _, _, _, _, _, _)| o.0)
        .collect();
    let mut tick_slots = TickSlotState::default();
    let view = world_view.get(*dimension);

    for pkt in reader.read() {
        match &pkt.message {
            ClientMessage::UavEquipmentAction(msg) if msg.action == BENCH_SUBSCRIBE => {
                if aux.benches.profiles.contains_key(&pkt.entity)
                    && players
                        .get(pkt.entity)
                        .ok()
                        .is_some_and(|p| !is_spectator(p.7))
                {
                    aux.benches.subscribers.insert(pkt.entity, None);
                }
            }
            ClientMessage::UavEquipmentAction(msg) => handle_equipment_action(
                pkt.entity,
                msg,
                &catalog,
                &mut registry,
                &mut prepped_loadouts,
                &players,
                &mut aux,
                view.as_ref(),
                &mut tick_slots,
                &sessions,
                &mut commands,
                &mut packets,
            ),
            ClientMessage::UavLauncherInteract(msg) => handle_launcher_interact(
                pkt.entity,
                msg,
                &catalog,
                &mut registry,
                &players,
                &mut aux,
                &mut tick_slots,
                &sessions,
                &mut commands,
                &mut packets,
            ),
            ClientMessage::UavLaunchOrder(msg) => handle_launch_order(
                pkt.entity,
                msg,
                &catalog,
                &mut registry,
                &mut prepped_loadouts,
                &players,
                &mut aux,
                &mut tick_slots,
                &mut pending_backblasts,
                &sessions,
                &mut commands,
                &mut packets,
            ),
            ClientMessage::UavCommand(msg) => handle_uav_command(
                pkt.entity,
                msg,
                &catalog,
                &mut registry,
                &players,
                &aux,
                &tick_slots,
                &mut explosions,
                &mut frag_bursts,
                &sessions,
                &mut commands,
                &mut packets,
            ),
            ClientMessage::UavCameraSwitch(msg) => handle_camera_switch(
                pkt.entity,
                msg,
                resolve_uav_stream_radius(aux.view_distances.get(pkt.entity).ok()),
                &catalog,
                &mut registry,
                &players,
                &aux,
                &tick_slots,
                view.as_ref(),
                &mut commands,
                &mut packets,
            ),
            ClientMessage::UavGimbalControl(msg) => handle_gimbal_control(
                pkt.entity,
                msg,
                &catalog,
                &mut registry,
                &players,
                &mut aux,
                &tick_slots,
                view.as_ref(),
                &mut packets,
            ),
            ClientMessage::UavPayloadDrop(msg) => handle_payload_drop(
                pkt.entity,
                msg,
                &catalog,
                &mut registry,
                &mut drops,
                &players,
                &aux,
                &tick_slots,
                &sessions,
                &mut packets,
            ),
            ClientMessage::FpvControlInput(msg) => {
                if ![msg.throttle, msg.pitch, msg.roll, msg.yaw, msg.cam_tilt_deg]
                    .into_iter()
                    .all(f32::is_finite)
                {
                    continue;
                }
                if let Ok((_, _, _, occ, med, slots, _, gm, _, _)) = players.get(pkt.entity)
                    && occ.is_none()
                    && med.is_none_or(|m| m.0.life_state == LifeState::Alive)
                    && !is_spectator(gm)
                    && let Some(uav) = registry.operator_live_uav_mut(pkt.entity)
                    && uav.uav_id == msg.uav_id
                    && uav.has_active_link()
                    && player_has_uav_controller(
                        &uav.spec_id,
                        is_creative(gm),
                        pkt.entity,
                        slots,
                        &aux,
                        &tick_slots,
                    )
                    && uav.phase() != UavFlightPhase::OpticalTerminalLock
                    && uav.phase() != UavFlightPhase::BurningSpiral
                {
                    uav.last_fpv_input = Some((0.25, *msg));
                    match &mut uav.dynamics {
                        UavFlightDynamics::FixedWing(fw) => {
                            if uav.spec_id == "lancet_3" {
                                fw.phase = UavFlightPhase::ManualFpvFlight;
                            }
                        }
                        UavFlightDynamics::Quad(q) => {
                            if (msg.flags & FPV_INPUT_FLAG_RTH_REQUEST) != 0
                                && q.params.supports_rth
                            {
                                uav.rth_latched = true;
                            } else if msg.pitch.abs() > 0.1
                                || msg.roll.abs() > 0.1
                                || msg.throttle.abs() > 0.1
                            {
                                uav.rth_latched = false;
                            }
                            if q.params.supports_rth {
                                let clamped_tilt = msg
                                    .cam_tilt_deg
                                    .clamp(q.params.cam_tilt_min_deg, q.params.cam_tilt_max_deg);
                                if uav.ground_lock_pos.is_none() && !uav.nadir_mode {
                                    uav.gimbal_pitch_rad = clamped_tilt.to_radians();
                                }
                            } else {
                                uav.gimbal_pitch_rad = msg
                                    .cam_tilt_deg
                                    .clamp(q.params.cam_tilt_min_deg, q.params.cam_tilt_max_deg)
                                    .to_radians();
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    tick_slots.flush_writes(&players, &aux, &mut commands);
}

fn canonical_launcher_id(raw: &str) -> Option<&'static str> {
    match raw {
        "shahed_launcher_rail" => Some(ITEM_ID_SHAHED_LAUNCHER_RAIL),
        "lancet_3_catapult" => Some(ITEM_ID_LANCET_3_CATAPULT),
        _ => None,
    }
}

pub(crate) fn required_drone_item_for_launcher(launcher_spec_id: &str) -> Option<&'static str> {
    match launcher_spec_id {
        ITEM_ID_SHAHED_LAUNCHER_RAIL => Some(ITEM_ID_SHAHED_136),
        ITEM_ID_LANCET_3_CATAPULT => Some(ITEM_ID_LANCET_3),
        _ => None,
    }
}

fn launcher_reload_duration_s(spec: &LauncherSpec) -> f32 {
    let cap = match spec.id.as_str() {
        ITEM_ID_SHAHED_LAUNCHER_RAIL => 6.0,
        ITEM_ID_LANCET_3_CATAPULT => 4.0,
        _ => 6.0,
    };
    spec.operation.reload_time_s.clamp(0.1, cap)
}

fn validate_workbench_loadout(
    drone_id: &str,
    payload_id: &str,
    fiber_spool: bool,
    catalog: &UavCatalog,
) -> Option<(&'static str, &'static str, bool, u8)> {
    let canonical_drone = match drone_id {
        ITEM_ID_FPV_QUAD_10 => ITEM_ID_FPV_QUAD_10,
        ITEM_ID_MAVIC_3T => ITEM_ID_MAVIC_3T,
        ITEM_ID_RQ20_PUMA => ITEM_ID_RQ20_PUMA,
        _ => return None,
    };
    let spec = catalog.get_uav(canonical_drone)?;
    if canonical_drone == ITEM_ID_RQ20_PUMA {
        if !payload_id.is_empty() || fiber_spool {
            return None;
        }
        return Some((canonical_drone, "", false, 0));
    }
    let q_def = spec.quad.as_ref()?;
    if fiber_spool && !q_def.supports_fiber_spool {
        return None;
    }
    let canonical_payload: &'static str = if payload_id.is_empty() {
        ""
    } else {
        let can = canonical_equipment_id(payload_id)?;
        if !q_def.compatible_payloads.iter().any(|p| p == can) {
            return None;
        }
        can
    };
    let max_qty = if canonical_payload.is_empty() {
        0
    } else {
        catalog
            .get_ordnance(canonical_payload)
            .map_or(1, |o| o.max_drops_per_sortie.max(1))
            .min(q_def.max_drops.max(1))
    };
    Some((canonical_drone, canonical_payload, fiber_spool, max_qty))
}

#[allow(clippy::too_many_arguments)]
fn handle_equipment_action(
    player: Entity,
    msg: &UavEquipmentActionMsg,
    catalog: &UavCatalog,
    registry: &mut UavRegistry,
    prepped_loadouts: &mut PreppedDroneLoadouts,
    players: &UavPlayerQuery<'_, '_>,
    aux: &mut UavPacketAux<'_, '_>,
    view: Option<&DimensionView<'_>>,
    tick_slots: &mut TickSlotState,
    sessions: &[PlayerSession],
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    if !matches!(
        msg.action,
        UAV_ACTION_PLACE_LAUNCHER
            | UAV_ACTION_HAND_LAUNCH_PUMA
            | UAV_ACTION_LAUNCH_QUAD
            | UAV_ACTION_RECOVER_UAV
            | UAV_ACTION_CONFIGURE_DRONE_LOADOUT
            | UAV_ACTION_PLACE_QUAD_GROUND
            | PLACE_CAMERA_ONLY
    ) {
        return;
    }
    let Ok((_, owner, tf, occ, med, slots, selected, gm, marker, strat_view)) = players.get(player) else {
        return;
    };
    if occ.is_some()
        || med.is_some_and(|m| m.0.life_state != LifeState::Alive)
        || is_spectator(gm)
    {
        return;
    }
    let net_id = player_network_id(owner.0) as u32;
    let invuln = is_creative(gm);

    if msg.action == UAV_ACTION_CONFIGURE_DRONE_LOADOUT {
        let Some(slots) = slots else {
            return;
        };
        let old_cfg = prepped_loadouts.0.get(&player).cloned();
        let old_pay_count = registry
            .prepped_payload_counts
            .get(&player)
            .copied()
            .unwrap_or(0);

        if msg.drone_id.is_empty() {
            let Some(prev) = old_cfg else {
                return;
            };
            let mut gives: Vec<(&'static str, u8)> = Vec::new();
            if prev.battery_installed {
                gives.push((ITEM_ID_UAV_BATTERY, 1));
            }
            if prev.fiber_spool {
                gives.push((ITEM_ID_FIBER_SPOOL_MODULE, 1));
            }
            if !prev.payload_id.is_empty()
                && old_pay_count > 0
                && let Some(c) = canonical_equipment_id(&prev.payload_id)
            {
                gives.push((c, old_pay_count));
            }
            if tick_slots.plan_and_apply_delta(
                player,
                invuln,
                slots,
                gm,
                aux,
                &[],
                None,
                &gives,
                commands,
            ) {
                prepped_loadouts.0.remove(&player);
                registry.prepped_payload_counts.remove(&player);
            }
            return;
        }

        let Some((can_drone, can_pay, new_fiber, max_pay_qty)) =
            validate_workbench_loadout(&msg.drone_id, &msg.payload_id, msg.fiber_spool, catalog)
        else {
            return;
        };
        if !invuln && !tick_slots.has_item(player, slots, aux, can_drone) {
            return;
        }

        let old_bat = old_cfg.as_ref().is_some_and(|c| c.battery_installed);
        let old_fib = old_cfg.as_ref().is_some_and(|c| c.fiber_spool);
        let old_pay: &'static str = old_cfg
            .as_ref()
            .and_then(|c| canonical_equipment_id(&c.payload_id))
            .unwrap_or("");
        let old_cnt = if old_pay.is_empty() {
            0
        } else {
            old_pay_count.max(1)
        };

        let new_pay_cnt = if can_pay.is_empty() {
            0
        } else if invuln {
            max_pay_qty
        } else {
            let avail = tick_slots.count_item(player, slots, aux, can_pay);
            let existing = if old_pay == can_pay {
                u32::from(old_cnt)
            } else {
                0
            };
            let target = (existing + avail).min(u32::from(max_pay_qty)) as u8;
            if target == 0 {
                return;
            }
            target
        };

        let mut takes: Vec<(&'static str, u8)> = Vec::new();
        let mut gives: Vec<(&'static str, u8)> = Vec::new();
        match (old_bat, msg.battery_installed) {
            (false, true) => takes.push((ITEM_ID_UAV_BATTERY, 1)),
            (true, false) => gives.push((ITEM_ID_UAV_BATTERY, 1)),
            _ => {}
        }
        match (old_fib, new_fiber) {
            (false, true) => takes.push((ITEM_ID_FIBER_SPOOL_MODULE, 1)),
            (true, false) => gives.push((ITEM_ID_FIBER_SPOOL_MODULE, 1)),
            _ => {}
        }
        if old_pay == can_pay {
            if new_pay_cnt > old_cnt {
                takes.push((can_pay, new_pay_cnt - old_cnt));
            } else if old_cnt > new_pay_cnt {
                gives.push((old_pay, old_cnt - new_pay_cnt));
            }
        } else {
            if !old_pay.is_empty() && old_cnt > 0 {
                gives.push((old_pay, old_cnt));
            }
            if !can_pay.is_empty() && new_pay_cnt > 0 {
                takes.push((can_pay, new_pay_cnt));
            }
        }

        if !tick_slots.plan_and_apply_delta(
            player, invuln, slots, gm, aux, &takes, None, &gives, commands,
        ) {
            return;
        }
        prepped_loadouts.0.insert(
            player,
            PreppedDroneConfig {
                drone_id: can_drone.to_owned(),
                battery_installed: msg.battery_installed,
                payload_id: can_pay.to_owned(),
                fiber_spool: new_fiber,
            },
        );
        if new_pay_cnt > 0 {
            registry.prepped_payload_counts.insert(player, new_pay_cnt);
        } else {
            registry.prepped_payload_counts.remove(&player);
        }
        return;
    }

    if msg.action == UAV_ACTION_RECOVER_UAV {
        let Some(slots) = slots else {
            return;
        };
        let Some(u_idx) = registry.active_uavs.iter().position(|u| {
            u.uav_id == msg.target_uav_id
                && u.team_id == TEAM_FRIENDLY
                && u.owner_entity.is_none_or(|o| o == player)
                && matches!(&u.dynamics, UavFlightDynamics::Quad(q) if !q.engine_damaged)
        }) else {
            return;
        };
        let (
            spec_id,
            pos,
            vel,
            payload_id,
            rem_drops,
            has_battery,
            fiber_intact_unspooled,
            op_live,
        ) = {
            let u = &registry.active_uavs[u_idx];
            let fib = u
                .fiber_track
                .as_ref()
                .is_some_and(|f| !f.snapped && f.total_length_m < 1.0);
            let bat = matches!(
                &u.dynamics,
                UavFlightDynamics::Quad(q) if !q.grounded_idle || q.remaining_battery_s > 0.0
            );
            (
                u.spec_id.clone(),
                u.pos(),
                u.vel(),
                u.payload_id.clone(),
                u.remaining_drops,
                bat,
                fib,
                u.operator_live,
            )
        };
        let surface_y =
            raycast_ground_surface_y(pos, view, aux.blocks.as_deref(), &aux.tick_broken.0);
        if player_body_pos(tf).distance(pos) > 5.0 || pos.y - surface_y > 2.8 || vel.length() > 3.5
        {
            return;
        }
        let Some(can_drone) = canonical_equipment_id(&spec_id) else {
            return;
        };
        let mut gives: Vec<(&'static str, u8)> = vec![(can_drone, 1)];
        if has_battery {
            gives.push((ITEM_ID_UAV_BATTERY, 1));
        }
        if !payload_id.is_empty()
            && rem_drops > 0
            && let Some(c) = canonical_equipment_id(&payload_id)
        {
            gives.push((c, rem_drops));
        }
        if fiber_intact_unspooled {
            gives.push((ITEM_ID_FIBER_SPOOL_MODULE, 1));
        }
        if !tick_slots.plan_and_apply_delta(
            player,
            invuln,
            slots,
            gm,
            aux,
            &[],
            None,
            &gives,
            commands,
        ) {
            return;
        }
        if let Some(op) = op_live {
            let op_sess = players.get(op).ok().map(|p| p.1.0);
            let op_marker = players.get(op).ok().is_some_and(|p| p.8.is_some());
            let op_strat = players.get(op).ok().is_some_and(|p| p.9.is_some());
            force_detach_player_camera(op, op_sess, op_marker, op_strat, false, registry, commands, packets);
        } else if registry.live_cameras.get(&player).copied() == Some(msg.target_uav_id) {
            force_detach_player_camera(
                player,
                Some(owner.0),
                marker.is_some(),
                strat_view.is_some(),
                false,
                registry,
                commands,
                packets,
            );
        }
        registry.active_uavs.swap_remove(u_idx);
        broadcast_sector0(
            packets,
            sessions.iter().copied(),
            &ServerMessage::UavDespawn(UavDespawnMsg {
                uav_id: msg.target_uav_id,
                reason: DESPAWN_REASON_RECOVERED,
                pos: pos.to_array(),
                normal: [0.0, 1.0, 0.0],
                hit_vehicle_id: None,
                warhead_detonated: false,
            }),
        );
        return;
    }

    let eye = DVec3::from_array(msg.eye_pos);
    let look_raw = Vec3::from_array(msg.look_dir);
    if !eye.is_finite()
        || !look_raw.is_finite()
        || eye.distance(player_eye_pos(tf)) > EYE_SERVER_TOLERANCE_M
    {
        return;
    }
    let look = look_raw.normalize_or_zero();
    if look.length_squared() <= 1e-8 {
        return;
    }

    match msg.action {
        UAV_ACTION_PLACE_LAUNCHER => {
            let Some(slots) = slots else {
                return;
            };
            let held = tick_slots.held_item(player, Some(slots), selected, aux);
            let launcher_id_str = canonical_launcher_id(&msg.drone_id)
                .or_else(|| held.and_then(|(_, id)| canonical_launcher_id(id)));
            let Some(launcher_spec_id) = launcher_id_str else {
                return;
            };
            let Some(spec) = catalog.get_launcher(launcher_spec_id) else {
                return;
            };

            if !invuln && !tick_slots.has_item(player, slots, aux, launcher_spec_id) {
                return;
            }

            // Match quad placement ergonomics: 6 m reach, side-face snap to block top, and ground fallback ahead of feet.
            let max_dist = f64::from(spec.operation.interact_range_m.max(6.0));
            let hit_opt = if let (Some(dim_view), Some(blocks_ref)) = (view, aux.blocks.as_deref())
            {
                if let Some(vhit) = raycast_voxels(
                    dim_view,
                    blocks_ref,
                    Some(&aux.tick_broken.0),
                    eye,
                    look.as_dvec3(),
                    max_dist,
                ) {
                    let min_ny = spec.operation.max_slope_deg.to_radians().cos();
                    if vhit.normal.y >= min_ny {
                        Some(vhit.pos)
                    } else {
                        // Grazing a side face of a step/curb snaps cleanly onto that block's top surface if clear.
                        let top = DVec3::new(
                            f64::from(vhit.voxel[0]) + 0.5,
                            f64::from(vhit.voxel[1]) + 1.0,
                            f64::from(vhit.voxel[2]) + 0.5,
                        );
                        if raycast_voxels(
                            dim_view,
                            blocks_ref,
                            Some(&aux.tick_broken.0),
                            top + DVec3::Y * 0.15,
                            DVec3::Y,
                            1.8,
                        )
                        .is_none()
                        {
                            Some(top)
                        } else {
                            None
                        }
                    }
                } else {
                    None
                }
            } else {
                None
            };
            let fwd_h =
                DVec3::new(f64::from(look.x), 0.0, f64::from(look.z)).normalize_or(DVec3::NEG_Z);
            let place_pos = match hit_opt {
                Some(p) => p,
                None => {
                    // Always resolve a ground position 1.8 m ahead of player feet when aiming level/shallow.
                    let mut ahead_dist = 1.8_f64;
                    if let (Some(dv), Some(b)) = (view, aux.blocks.as_deref())
                        && let Some(wall) =
                            raycast_voxels(dv, b, Some(&aux.tick_broken.0), eye, fwd_h, 2.2)
                    {
                        ahead_dist = (wall.dist - 0.45).clamp(0.4, 1.8);
                    }
                    let feet = player_body_pos(tf);
                    let fallback_xz = feet + fwd_h * ahead_dist;
                    let probe = DVec3::new(fallback_xz.x, feet.y + 2.0, fallback_xz.z);
                    let surf_y = if view.is_some_and(|dv| is_pos_chunk_loaded(dv, probe)) {
                        raycast_ground_surface_y(
                            probe,
                            view,
                            aux.blocks.as_deref(),
                            &aux.tick_broken.0,
                        )
                        .clamp(feet.y - 3.0, feet.y + 2.5)
                    } else {
                        feet.y
                    };
                    DVec3::new(fallback_xz.x, surf_y, fallback_xz.z)
                }
            };

            let yaw_rad = look_dir_to_yaw(look);
            let fwd = DVec3::new(-f64::from(yaw_rad.sin()), 0.0, -f64::from(yaw_rad.cos()));
            if let (Some(dim_view), Some(blocks_ref)) = (view, aux.blocks.as_deref()) {
                // Check immediate clearance along the actual upward launch rail angle (+18°..+22°)
                // instead of shooting a brutal 12 m horizontal knee-height laser that fails on curbs/slopes.
                let rail_pitch = spec.model.rail_pitch_deg.clamp(12.0, 45.0).to_radians();
                let (sp, cp) = rail_pitch.sin_cos();
                let launch_dir = DVec3::new(fwd.x * f64::from(cp), f64::from(sp), fwd.z * f64::from(cp))
                    .normalize_or(DVec3::Y);
                let probe = place_pos + DVec3::Y * 1.15;
                let fwd_clear = f64::from(spec.operation.clear_forward_m).clamp(0.0, 3.2);
                if fwd_clear > 0.5
                    && raycast_voxels(
                        dim_view,
                        blocks_ref,
                        Some(&aux.tick_broken.0),
                        probe + launch_dir * 0.9,
                        launch_dir,
                        fwd_clear,
                    )
                    .is_some()
                {
                    return;
                }
            }

            if !invuln {
                let pref = held
                    .filter(|(_, id)| *id == launcher_spec_id)
                    .map(|(s, _)| s);
                if !tick_slots.consume_item(player, launcher_spec_id, 1, pref, slots, aux, commands)
                {
                    return;
                }
            }

            let launcher_id = registry.alloc_launcher_id();
            let rec = DeployedLauncher {
                launcher_id,
                owner_entity: Some(player),
                owner_entity_id: net_id,
                team_id: TEAM_FRIENDLY,
                spec_id: spec.id.clone(),
                pos: place_pos,
                yaw_rad,
                target_yaw_rad: None,
                yaw_rotate_remaining_s: 0.0,
                deploy_remaining_s: spec.operation.deploy_time_s.max(0.0),
                reload_remaining_s: 0.0,
                firing_remaining_s: 0.0,
                loaded_drone: false,
                reserve_drones: 0,
                hp: spec.operation.hp.max(10.0),
                max_hp: spec.operation.hp.max(10.0),
                despawned: false,
                pending_launch: None,
                dirty: false,
            };
            broadcast_sector0(
                packets,
                sessions.iter().copied(),
                &ServerMessage::UavLauncherState(rec.to_wire(spec)),
            );
            registry.launchers.push(rec);
        }
        UAV_ACTION_HAND_LAUNCH_PUMA => {
            if !registry.can_spawn_for_team(TEAM_FRIENDLY) {
                return;
            }
            let Some(slots) = slots else {
                return;
            };
            if let Some(cfg) = prepped_loadouts.0.get(&player)
                && cfg.drone_id == ITEM_ID_RQ20_PUMA
                && !cfg.battery_installed
            {
                return;
            }
            let Some(puma_spec) = catalog.get_uav(ITEM_ID_RQ20_PUMA) else {
                return;
            };
            let held = tick_slots.held_item(player, Some(slots), selected, aux);
            if !invuln {
                let pref = held
                    .filter(|(_, id)| *id == ITEM_ID_RQ20_PUMA)
                    .map(|(s, _)| s);
                if !tick_slots.consume_item(
                    player,
                    ITEM_ID_RQ20_PUMA,
                    1,
                    pref,
                    slots,
                    aux,
                    commands,
                ) {
                    return;
                }
            }
            if prepped_loadouts
                .0
                .get(&player)
                .is_some_and(|c| c.drone_id == ITEM_ID_RQ20_PUMA)
            {
                prepped_loadouts.0.remove(&player);
                registry.prepped_payload_counts.remove(&player);
            }

            let launch_yaw = look_dir_to_yaw(look);
            let fwd_h = DVec3::new(
                -f64::from(launch_yaw.sin()),
                0.0,
                -f64::from(launch_yaw.cos()),
            );
            let origin = eye + fwd_h * 0.8 + DVec3::Y * 0.2;
            let ground_y = tf.translation.y;
            let orbit_center = origin + fwd_h * 110.0;
            let target_pos = DVec3::new(orbit_center.x, ground_y, orbit_center.z);
            let uav_id = registry.alloc_uav_id();
            let fw = FixedWingUavState::from_launch(
                puma_spec,
                origin,
                launch_yaw,
                puma_spec.flight.hand_launch_pitch_deg,
                FixedWingTerminalMode::LoiterOrbit,
                Vec::new(),
                target_pos,
                puma_spec.flight.loiter_orbit_radius_m,
                puma_spec.flight.cruise_alt_default_m,
                0.0,
                u64::from(uav_id),
            );
            let uav = ActiveUav {
                uav_id,
                owner_launcher_id: 0,
                owner_entity: Some(player),
                owner_entity_id: net_id,
                team_id: TEAM_FRIENDLY,
                spec_id: puma_spec.id.clone(),
                payload_id: String::new(),
                dynamics: UavFlightDynamics::FixedWing(fw),
                launch_origin: origin,
                gimbal_yaw_rad: launch_yaw,
                gimbal_pitch_rad: -0.35,
                zoom_index: 0,
                sensor_mode: 0,
                ground_lock_pos: None,
                nadir_mode: false,
                optical_lock_vehicle_id: 0,
                optical_lock_point: None,
                gimbal_destroyed: false,
                fire_timer_s: None,
                remaining_drops: 0,
                operator_live: None,
                link_q: 1.0,
                jammer_intensity: 0.0,
                last_sent_link_q: 1.0,
                last_fpv_input: None,
                hit_zones: runtime_hit_zones(puma_spec),
                fiber_track: None,
                rth_latched: false,
                fiber_sync_dirty: false,
                flight_tick: 0,
                cached_occ_op: 0,
                cached_occ_tick: u32::MAX,
            };
            broadcast_sector0(
                packets,
                sessions.iter().copied(),
                &ServerMessage::UavSpawn(uav.to_spawn_msg()),
            );
            registry.active_uavs.push(uav);
        }
        UAV_ACTION_LAUNCH_QUAD => {
            if !registry.can_spawn_for_team(TEAM_FRIENDLY) {
                return;
            }
            let Some(slots) = slots else {
                return;
            };
            let Some(cfg) = prepped_loadouts.0.get(&player).cloned() else {
                return;
            };
            let canonical_drone = match cfg.drone_id.as_str() {
                ITEM_ID_FPV_QUAD_10 => ITEM_ID_FPV_QUAD_10,
                ITEM_ID_MAVIC_3T => ITEM_ID_MAVIC_3T,
                _ => return,
            };
            if !msg.drone_id.is_empty() && msg.drone_id != canonical_drone {
                return;
            }
            if !cfg.battery_installed {
                return;
            }
            let Some(quad_spec) = catalog.get_uav(canonical_drone) else {
                return;
            };
            if !invuln {
                let has_controls = if canonical_drone == ITEM_ID_FPV_QUAD_10 {
                    tick_slots.has_item(player, slots, aux, ITEM_ID_FPV_CONTROLLER)
                        && tick_slots.has_item(player, slots, aux, ITEM_ID_FPV_GOGGLES)
                } else {
                    tick_slots.has_item(player, slots, aux, ITEM_ID_MAVIC_RC)
                };
                if !has_controls {
                    return;
                }
            }
            let held = tick_slots.held_item(player, Some(slots), selected, aux);
            let pref = held
                .filter(|(_, id)| *id == canonical_drone)
                .map(|(s, _)| s);
            if !tick_slots.plan_and_apply_delta(
                player,
                invuln,
                slots,
                gm,
                aux,
                &[(canonical_drone, 1)],
                pref,
                &[],
                commands,
            ) {
                return;
            }
            let cfg = prepped_loadouts.0.remove(&player).unwrap_or(cfg);
            let pay_count = registry
                .prepped_payload_counts
                .remove(&player)
                .unwrap_or(if cfg.payload_id.is_empty() { 0 } else { 1 });

            let launch_yaw = look_dir_to_yaw(look);
            let fwd_h = DVec3::new(
                -f64::from(launch_yaw.sin()),
                0.0,
                -f64::from(launch_yaw.cos()),
            );
            let fwd_offset = if let (Some(dv), Some(b)) = (view, aux.blocks.as_deref())
                && raycast_voxels(dv, b, Some(&aux.tick_broken.0), eye, fwd_h, 0.95).is_some()
            {
                0.35
            } else {
                0.75
            };
            let origin = eye + fwd_h * fwd_offset + DVec3::Y * 0.15;
            let q_state = QuadUavState::from_spec(quad_spec, origin, launch_yaw, cfg.fiber_spool);
            let uav_id = spawn_quad_uav(
                registry,
                quad_spec,
                q_state,
                origin,
                launch_yaw,
                cfg.payload_id,
                pay_count,
                player,
                net_id,
                Some(player),
                sessions,
                packets,
            );
            let stream_radius = resolve_uav_stream_radius(aux.view_distances.get(player).ok());
            attach_operator_live_camera(
                player,
                owner.0,
                uav_id,
                stream_radius,
                catalog,
                registry,
                view,
                aux.blocks.as_deref(),
                &aux.tick_broken.0,
                commands,
                packets,
            );
        }
        UAV_ACTION_PLACE_QUAD_GROUND | PLACE_CAMERA_ONLY => {
            if !registry.can_spawn_for_team(TEAM_FRIENDLY) {
                return;
            }
            let Some(slots) = slots else {
                return;
            };
            let held = tick_slots.held_item(player, Some(slots), selected, aux);
            if msg.action == PLACE_CAMERA_ONLY
                && (held.map(|(_, id)| id) != Some(msg.drone_id.as_str())
                    || !camera_ready(held.map(|(_, id)| id), prepped_loadouts.0.get(&player)))
            {
                return;
            }
            let canonical_drone = match msg.drone_id.as_str() {
                ITEM_ID_FPV_QUAD_10 => ITEM_ID_FPV_QUAD_10,
                ITEM_ID_MAVIC_3T => ITEM_ID_MAVIC_3T,
                "" => match held.map(|(_, id)| id) {
                    Some(ITEM_ID_FPV_QUAD_10) => ITEM_ID_FPV_QUAD_10,
                    Some(ITEM_ID_MAVIC_3T) => ITEM_ID_MAVIC_3T,
                    _ => return,
                },
                _ => return,
            };
            let Some(quad_spec) = catalog.get_uav(canonical_drone) else {
                return;
            };
            let pref = held
                .filter(|(_, id)| *id == canonical_drone)
                .map(|(s, _)| s);
            let matching_prepped = prepped_loadouts
                .0
                .get(&player)
                .filter(|c| c.drone_id == canonical_drone)
                .cloned();
            let (has_battery, fiber_spool, payload_id, pay_count) = if let Some(cfg) =
                matching_prepped
            {
                if !tick_slots.plan_and_apply_delta(
                    player,
                    invuln,
                    slots,
                    gm,
                    aux,
                    &[(canonical_drone, 1)],
                    pref,
                    &[],
                    commands,
                ) {
                    return;
                }
                let cfg = prepped_loadouts.0.remove(&player).unwrap_or(cfg);
                let pay_cnt = registry
                    .prepped_payload_counts
                    .remove(&player)
                    .unwrap_or(if cfg.payload_id.is_empty() { 0 } else { 1 });
                (
                    cfg.battery_installed,
                    cfg.fiber_spool,
                    cfg.payload_id,
                    pay_cnt,
                )
            } else {
                // Quick-placing an FPV in Creative without a bench preset mounts a live PG-7VL warhead.
                let effective_payload = if invuln
                    && msg.action == UAV_ACTION_PLACE_QUAD_GROUND
                    && canonical_drone == ITEM_ID_FPV_QUAD_10
                    && msg.payload_id.is_empty()
                {
                    ITEM_ID_PG7VL_WARHEAD
                } else {
                    msg.payload_id.as_str()
                };
                let Some((can_drone, can_pay, use_fiber, _max_qty)) = validate_workbench_loadout(
                    canonical_drone,
                    effective_payload,
                    msg.fiber_spool,
                    catalog,
                ) else {
                    return;
                };
                let mut takes: Vec<(&'static str, u8)> = vec![(can_drone, 1)];
                if msg.battery_installed {
                    takes.push((ITEM_ID_UAV_BATTERY, 1));
                }
                if use_fiber {
                    takes.push((ITEM_ID_FIBER_SPOOL_MODULE, 1));
                }
                let pay_cnt = if can_pay.is_empty() {
                    0
                } else {
                    takes.push((can_pay, 1));
                    1
                };
                if !tick_slots.plan_and_apply_delta(
                    player,
                    invuln,
                    slots,
                    gm,
                    aux,
                    &takes,
                    pref,
                    &[],
                    commands,
                ) {
                    return;
                }
                (
                    msg.battery_installed,
                    use_fiber,
                    can_pay.to_owned(),
                    pay_cnt,
                )
            };

            let fwd_h =
                DVec3::new(f64::from(look.x), 0.0, f64::from(look.z)).normalize_or(DVec3::NEG_Z);
            let place_pos = if let (Some(dv), Some(b)) = (view, aux.blocks.as_deref())
                && let Some(vhit) =
                    raycast_voxels(dv, b, Some(&aux.tick_broken.0), eye, look.as_dvec3(), 6.0)
                && vhit.normal.y > 0.5
            {
                vhit.pos + DVec3::Y * 0.08
            } else {
                let mut ahead_dist = 1.8_f64;
                if let (Some(dv), Some(b)) = (view, aux.blocks.as_deref())
                    && let Some(wall) =
                        raycast_voxels(dv, b, Some(&aux.tick_broken.0), eye, fwd_h, 2.2)
                {
                    ahead_dist = (wall.dist - 0.35).clamp(0.05, 1.8);
                }
                let feet_y = player_body_pos(tf).y;
                let fallback_xz = player_body_pos(tf) + fwd_h * ahead_dist;
                let probe = DVec3::new(fallback_xz.x, feet_y + 2.0, fallback_xz.z);
                let surf_y = if view.is_some_and(|dv| is_pos_chunk_loaded(dv, probe)) {
                    raycast_ground_surface_y(probe, view, aux.blocks.as_deref(), &aux.tick_broken.0)
                        .clamp(feet_y - 3.0, feet_y + 3.0)
                } else {
                    feet_y
                };
                DVec3::new(fallback_xz.x, surf_y + 0.08, fallback_xz.z)
            };
            let place_yaw = look_dir_to_yaw(look);
            let q_state = QuadUavState::from_spec_grounded(
                quad_spec,
                place_pos,
                place_yaw,
                has_battery,
                fiber_spool,
            );
            spawn_quad_uav(
                registry, quad_spec, q_state, place_pos, place_yaw, payload_id, pay_count, player,
                net_id, None, sessions, packets,
            );
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_quad_uav(
    registry: &mut UavRegistry,
    quad_spec: &UavSpec,
    q_state: QuadUavState,
    origin: DVec3,
    launch_yaw: f32,
    payload_id: String,
    pay_count: u8,
    owner_entity: Entity,
    owner_entity_id: u32,
    operator_live: Option<Entity>,
    sessions: &[PlayerSession],
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) -> u32 {
    let init_cam_pitch = quad_spec
        .quad
        .as_ref()
        .map_or(-0.4, |q| q.cam_tilt_default_deg.to_radians());
    let fiber_track = if q_state.fiber_optic {
        Some(FiberFilamentTrack {
            snapped: false,
            total_length_m: 0.0,
            tension_01: 0.0,
            nodes: vec![origin.as_vec3().to_array()],
            grounded: vec![true],
            drape_cursor: 0,
        })
    } else {
        None
    };
    let uav_id = registry.alloc_uav_id();
    let sync_msg = fiber_track.as_ref().map(|f| FiberFilamentSyncMsg {
        uav_id,
        snapped: f.snapped,
        total_length_m: f.total_length_m,
        nodes: f.nodes.clone(),
    });
    let uav = ActiveUav {
        uav_id,
        owner_launcher_id: 0,
        owner_entity: Some(owner_entity),
        owner_entity_id,
        team_id: TEAM_FRIENDLY,
        spec_id: quad_spec.id.clone(),
        payload_id,
        dynamics: UavFlightDynamics::Quad(q_state),
        launch_origin: origin,
        gimbal_yaw_rad: launch_yaw,
        gimbal_pitch_rad: init_cam_pitch,
        zoom_index: 0,
        sensor_mode: 0,
        ground_lock_pos: None,
        nadir_mode: false,
        optical_lock_vehicle_id: 0,
        optical_lock_point: None,
        gimbal_destroyed: false,
        fire_timer_s: None,
        remaining_drops: pay_count,
        operator_live,
        link_q: 1.0,
        jammer_intensity: 0.0,
        last_sent_link_q: 1.0,
        last_fpv_input: None,
        hit_zones: runtime_hit_zones(quad_spec),
        fiber_track,
        rth_latched: false,
        fiber_sync_dirty: false,
        flight_tick: 0,
        cached_occ_op: 0,
        cached_occ_tick: u32::MAX,
    };
    broadcast_sector0(
        packets,
        sessions.iter().copied(),
        &ServerMessage::UavSpawn(uav.to_spawn_msg()),
    );
    if let Some(fmsg) = sync_msg {
        broadcast_sector0(
            packets,
            sessions.iter().copied(),
            &ServerMessage::FiberFilamentSync(fmsg),
        );
    }
    registry.active_uavs.push(uav);
    uav_id
}

fn runtime_hit_zones(spec: &UavSpec) -> Vec<UavHitZoneRuntime> {
    spec.hitboxes
        .iter()
        .map(|h| UavHitZoneRuntime {
            id: h.id.clone(),
            bone: h.bone.clone(),
            center_u: h.center_u,
            half_extents_u: h.half_extents_u,
            hp: h.hp,
            max_hp: h.hp,
            on_destroy: h.on_destroy,
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn handle_launcher_interact(
    player: Entity,
    msg: &UavLauncherInteractMsg,
    catalog: &UavCatalog,
    registry: &mut UavRegistry,
    players: &UavPlayerQuery<'_, '_>,
    aux: &mut UavPacketAux<'_, '_>,
    tick_slots: &mut TickSlotState,
    sessions: &[PlayerSession],
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let Ok((_, owner, tf, occ, med, slots, selected, gm, _, _)) = players.get(player) else {
        return;
    };
    if occ.is_some()
        || med.is_some_and(|m| m.0.life_state != LifeState::Alive)
        || is_spectator(gm)
    {
        return;
    }
    let Some(launcher) = registry.find_launcher_mut(msg.launcher_id) else {
        return;
    };
    let Some(spec) = catalog.get_launcher(&launcher.spec_id) else {
        return;
    };
    if launcher.team_id != TEAM_FRIENDLY {
        return;
    }
    let invuln = is_creative(gm);
    let dist = player_body_pos(tf).distance(launcher.pos);
    let tablet_range = f64::from(
        spec.operation
            .tablet_remote_range_m
            .max(spec.operation.interact_range_m),
    ) + 1.5;
    let max_range = match msg.action {
        LAUNCHER_INTERACT_OPEN_TABLET => tablet_range,
        LAUNCHER_INTERACT_RELOAD_DRONE => {
            if invuln || launcher.reserve_drones > 0 {
                tablet_range.max(6.5)
            } else {
                f64::from(spec.operation.interact_range_m) + 2.5
            }
        }
        _ => f64::from(spec.operation.interact_range_m) + 1.5,
    };
    if !dist.is_finite() || !max_range.is_finite() || dist > max_range {
        return;
    }

    match msg.action {
        LAUNCHER_INTERACT_OPEN_TABLET => {
            send_sector0_to_player(
                packets,
                owner.0,
                &ServerMessage::UavLauncherState(launcher.to_wire(spec)),
            );
        }
        LAUNCHER_INTERACT_ROTATE_YAW => {
            if launcher.firing_remaining_s > 0.0
                || launcher.deploy_remaining_s > 0.0
                || launcher.reload_remaining_s > 0.0
            {
                return;
            }
            launcher.pending_launch = None;
            launcher.target_yaw_rad = Some(wrap_angle_rad(msg.target_yaw_rad));
            launcher.yaw_rotate_remaining_s = spec.operation.yaw_rotate_time_s.max(0.05);
            launcher.dirty = true;
        }
        LAUNCHER_INTERACT_RELOAD_DRONE => {
            if launcher.loaded_drone
                || launcher.reload_remaining_s > 0.0
                || launcher.firing_remaining_s > 0.0
                || launcher.deploy_remaining_s > 0.0
            {
                return;
            }
            let Some(drone_item_id) = required_drone_item_for_launcher(&launcher.spec_id) else {
                return;
            };
            let has_inv_drone =
                slots.is_some_and(|s| tick_slots.has_item(player, s, aux, drone_item_id));
            if has_inv_drone {
                if !invuln {
                    let Some(slots_ref) = slots else {
                        return;
                    };
                    let pref = tick_slots
                        .held_item(player, Some(slots_ref), selected, aux)
                        .filter(|(_, id)| *id == drone_item_id)
                        .map(|(s, _)| s);
                    if !tick_slots.consume_item(
                        player,
                        drone_item_id,
                        1,
                        pref,
                        slots_ref,
                        aux,
                        commands,
                    ) {
                        return;
                    }
                }
            } else if invuln {
                // Creative mode: allow free drone loading without requiring bag or reserve stock.
            } else if launcher.reserve_drones > 0 {
                launcher.reserve_drones = launcher.reserve_drones.saturating_sub(1);
            } else {
                return;
            }
            let base_reload = launcher_reload_duration_s(spec);
            launcher.reload_remaining_s = if invuln {
                1.2_f32.min(base_reload)
            } else {
                base_reload
            };
            launcher.dirty = true;
            broadcast_sector0(
                packets,
                sessions.iter().copied(),
                &ServerMessage::UavLauncherState(launcher.to_wire(spec)),
            );
        }
        LAUNCHER_INTERACT_PACK_UP => {
            if launcher.deploy_remaining_s > 0.0
                || launcher.reload_remaining_s > 0.0
                || launcher.firing_remaining_s > 0.0
                || launcher.pending_launch.is_some()
            {
                return;
            }
            let Some(slots) = slots else {
                return;
            };
            let Some(item_id) = canonical_equipment_id(&spec.id) else {
                return;
            };
            let mut gives: Vec<(&'static str, u8)> = vec![(item_id, 1)];
            if launcher.loaded_drone
                && let Some(drone_item_id) = required_drone_item_for_launcher(&launcher.spec_id)
            {
                gives.push((drone_item_id, 1));
            }
            if !tick_slots.plan_and_apply_delta(
                player,
                invuln,
                slots,
                gm,
                aux,
                &[],
                None,
                &gives,
                commands,
            ) {
                return;
            }
            launcher.despawned = true;
            let msg_wire = launcher.to_wire(spec);
            broadcast_sector0(
                packets,
                sessions.iter().copied(),
                &ServerMessage::UavLauncherState(msg_wire),
            );
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_launch_order(
    player: Entity,
    msg: &UavLaunchOrderMsg,
    catalog: &UavCatalog,
    registry: &mut UavRegistry,
    prepped_loadouts: &mut PreppedDroneLoadouts,
    players: &UavPlayerQuery<'_, '_>,
    aux: &mut UavPacketAux<'_, '_>,
    tick_slots: &mut TickSlotState,
    pending_backblasts: &mut Option<ResMut<PendingBackblasts>>,
    sessions: &[PlayerSession],
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let Ok((_, owner, tf, occ, med, slots, selected, gm, _, _)) = players.get(player) else {
        return;
    };
    if occ.is_some()
        || med.is_some_and(|m| m.0.life_state != LifeState::Alive)
        || is_spectator(gm)
    {
        return;
    }
    if !DVec3::from_array(msg.target_pos).is_finite() {
        return;
    }
    let team_id = TEAM_FRIENDLY;
    if !registry.can_spawn_for_team(team_id) {
        return;
    }

    // Hand-launched RQ-20 Puma mission order from `uav_tablet` (`launcher_id == 0`).
    if msg.launcher_id == 0 && msg.uav_spec_id == ITEM_ID_RQ20_PUMA {
        let Some(slots) = slots else {
            return;
        };
        if let Some(cfg) = prepped_loadouts.0.get(&player)
            && cfg.drone_id == ITEM_ID_RQ20_PUMA
            && !cfg.battery_installed
        {
            return;
        }
        let Some(puma_spec) = catalog.get_uav(ITEM_ID_RQ20_PUMA) else {
            return;
        };
        let invuln = is_creative(gm);
        let held = tick_slots.held_item(player, Some(slots), selected, aux);
        if !invuln {
            let pref = held
                .filter(|(_, id)| *id == ITEM_ID_RQ20_PUMA)
                .map(|(s, _)| s);
            if !tick_slots.consume_item(player, ITEM_ID_RQ20_PUMA, 1, pref, slots, aux, commands) {
                return;
            }
        } else if !tick_slots.has_item(player, slots, aux, ITEM_ID_RQ20_PUMA) {
            return;
        }
        if prepped_loadouts
            .0
            .get(&player)
            .is_some_and(|c| c.drone_id == ITEM_ID_RQ20_PUMA)
        {
            prepped_loadouts.0.remove(&player);
            registry.prepped_payload_counts.remove(&player);
        }

        let body_pos = player_body_pos(tf);
        let launch_yaw = first_waypoint_yaw(body_pos, msg);
        let fwd_h = DVec3::new(
            -f64::from(launch_yaw.sin()),
            0.0,
            -f64::from(launch_yaw.cos()),
        );
        let origin = player_eye_pos(tf) + fwd_h * 0.8 + DVec3::Y * 0.2;
        let min_alt = puma_spec.flight.cruise_alt_min_m.max(35.0);
        let max_alt = puma_spec.flight.cruise_alt_max_m.max(min_alt);
        let cruise_alt =
            if msg.default_cruise_alt_m.is_finite() && msg.default_cruise_alt_m > 0.0 {
                msg.default_cruise_alt_m
            } else {
                puma_spec.flight.cruise_alt_default_m
            }
            .clamp(min_alt, max_alt);
        let orbit_r = if msg.orbit_radius_m.is_finite() && msg.orbit_radius_m > 0.0 {
            msg.orbit_radius_m
        } else {
            puma_spec.flight.loiter_orbit_radius_m
        }
        .clamp(45.0, 260.0);
        let max_wp = usize::from(puma_spec.flight.max_waypoints);
        let waypoints: Vec<UavWaypointEntry> = msg
            .waypoints
            .iter()
            .take(max_wp)
            .copied()
            .filter(|w| w.x.is_finite() && w.z.is_finite())
            .map(|mut w| {
                w.cruise_alt_m = if w.cruise_alt_m.is_finite() && w.cruise_alt_m > 0.0 {
                    w.cruise_alt_m.clamp(min_alt, max_alt)
                } else {
                    cruise_alt
                };
                w
            })
            .collect();
        let target_pos = DVec3::from_array(msg.target_pos);
        let net_id = player_network_id(owner.0) as u32;
        let uav_id = registry.alloc_uav_id();
        let fw = FixedWingUavState::from_launch(
            puma_spec,
            origin,
            launch_yaw,
            puma_spec.flight.hand_launch_pitch_deg,
            FixedWingTerminalMode::LoiterOrbit,
            waypoints,
            target_pos,
            orbit_r,
            cruise_alt,
            0.0,
            u64::from(uav_id),
        );
        let uav = ActiveUav {
            uav_id,
            owner_launcher_id: 0,
            owner_entity: Some(player),
            owner_entity_id: net_id,
            team_id,
            spec_id: puma_spec.id.clone(),
            payload_id: String::new(),
            dynamics: UavFlightDynamics::FixedWing(fw),
            launch_origin: origin,
            gimbal_yaw_rad: launch_yaw,
            gimbal_pitch_rad: -0.35,
            zoom_index: 0,
            sensor_mode: 0,
            ground_lock_pos: None,
            nadir_mode: false,
            optical_lock_vehicle_id: 0,
            optical_lock_point: None,
            gimbal_destroyed: false,
            fire_timer_s: None,
            remaining_drops: 0,
            operator_live: None,
            link_q: 1.0,
            jammer_intensity: 0.0,
            last_sent_link_q: 1.0,
            last_fpv_input: None,
            hit_zones: runtime_hit_zones(puma_spec),
            fiber_track: None,
            rth_latched: false,
            fiber_sync_dirty: false,
            flight_tick: 0,
            cached_occ_op: 0,
            cached_occ_tick: u32::MAX,
        };
        broadcast_sector0(
            packets,
            sessions.iter().copied(),
            &ServerMessage::UavSpawn(uav.to_spawn_msg()),
        );
        registry.active_uavs.push(uav);
        return;
    }

    let Some(launcher_idx) = registry
        .launchers
        .iter()
        .position(|l| l.launcher_id == msg.launcher_id && !l.despawned)
    else {
        return;
    };
    let launcher_spec = {
        let l = &registry.launchers[launcher_idx];
        let Some(spec) = catalog.get_launcher(&l.spec_id) else {
            return;
        };
        if l.team_id != team_id
            || !l.loaded_drone
            || l.pending_launch.is_some()
            || l.firing_remaining_s > 0.0
            || l.reload_remaining_s > 0.0
            || l.deploy_remaining_s > 0.0
        {
            return;
        }
        let max_remote = f64::from(spec.operation.tablet_remote_range_m.max(25.0));
        if player_body_pos(tf).distance(l.pos) > max_remote {
            return;
        }
        if !msg.uav_spec_id.is_empty() && msg.uav_spec_id != spec.uav_id {
            return;
        }
        spec.clone()
    };

    let Some(uav_spec) = catalog.get_uav(&launcher_spec.uav_id) else {
        return;
    };
    let wp1_yaw = first_waypoint_yaw(registry.launchers[launcher_idx].pos, msg);
    let net_id = player_network_id(owner.0) as u32;
    let delta = wrap_angle_rad(wp1_yaw - registry.launchers[launcher_idx].yaw_rad).abs();
    let tol = launcher_spec.operation.auto_turn_tolerance_deg.to_radians();

    if delta <= tol {
        let uav_id = registry.alloc_uav_id();
        let launcher = &mut registry.launchers[launcher_idx];
        let uav = fire_uav_from_launcher(
            uav_id,
            launcher,
            &launcher_spec,
            uav_spec,
            player,
            net_id,
            team_id,
            msg,
            pending_backblasts.as_deref_mut(),
        );
        broadcast_sector0(
            packets,
            sessions.iter().copied(),
            &ServerMessage::UavLauncherState(launcher.to_wire(&launcher_spec)),
        );
        broadcast_sector0(
            packets,
            sessions.iter().copied(),
            &ServerMessage::UavSpawn(uav.to_spawn_msg()),
        );
        registry.active_uavs.push(uav);
    } else {
        let launcher = &mut registry.launchers[launcher_idx];
        launcher.target_yaw_rad = Some(wp1_yaw);
        launcher.yaw_rotate_remaining_s = launcher_spec.operation.yaw_rotate_time_s.max(0.2);
        launcher.pending_launch = Some((player, net_id, team_id, msg.clone()));
        launcher.dirty = true;
    }
}

fn first_waypoint_yaw(launcher_pos: DVec3, msg: &UavLaunchOrderMsg) -> f32 {
    let target_xz = msg
        .waypoints
        .first()
        .map_or(DVec3::from_array(msg.target_pos), |w| {
            DVec3::new(w.x, launcher_pos.y, w.z)
        });
    let dx = target_xz.x - launcher_pos.x;
    let dz = target_xz.z - launcher_pos.z;
    if dx * dx + dz * dz <= 1e-4 {
        0.0
    } else {
        (-dx).atan2(-dz) as f32
    }
}

#[allow(clippy::too_many_arguments)]
fn fire_uav_from_launcher(
    uav_id: u32,
    launcher: &mut DeployedLauncher,
    launcher_spec: &LauncherSpec,
    uav_spec: &UavSpec,
    owner_entity: Entity,
    owner_entity_id: u32,
    team_id: u8,
    msg: &UavLaunchOrderMsg,
    pending_backblasts: Option<&mut PendingBackblasts>,
) -> ActiveUav {
    launcher.loaded_drone = false;
    launcher.pending_launch = None;
    launcher.target_yaw_rad = None;
    launcher.yaw_rotate_remaining_s = 0.0;
    launcher.firing_remaining_s = launcher_spec.model.rail_slide_duration_s.max(0.25);
    launcher.dirty = true;

    let yaw = launcher.yaw_rad;
    let rot_y = Quat::from_rotation_y(yaw);
    let mount_local_m = launcher_spec
        .model
        .drone_mount_world_pos_m
        .unwrap_or([0.0, 1.2, 0.0]);
    let spawn_origin = launcher.pos + (rot_y * Vec3::from_array(mount_local_m)).as_dvec3();

    let cruise_alt = finite_f32(
        msg.default_cruise_alt_m,
        uav_spec.flight.cruise_alt_default_m,
    )
    .clamp(
        uav_spec.flight.cruise_alt_min_m.max(20.0),
        uav_spec
            .flight
            .cruise_alt_max_m
            .max(uav_spec.flight.cruise_alt_min_m),
    );
    let min_orbit = uav_spec.flight.loiter_orbit_radius_min_m.max(40.0);
    let max_orbit = uav_spec
        .flight
        .loiter_orbit_radius_max_m
        .max(min_orbit)
        .max(200.0);
    let orbit_r = finite_f32(msg.orbit_radius_m, uav_spec.flight.loiter_orbit_radius_m)
        .clamp(min_orbit, max_orbit);
    let dive_deg = finite_f32(msg.dive_angle_deg, uav_spec.flight.dive_angle_default_deg).clamp(
        uav_spec.flight.dive_angle_min_deg,
        uav_spec
            .flight
            .dive_angle_max_deg
            .max(uav_spec.flight.dive_angle_min_deg),
    );
    let max_wp = usize::from(uav_spec.flight.max_waypoints);
    let waypoints: Vec<UavWaypointEntry> = msg
        .waypoints
        .iter()
        .take(max_wp)
        .copied()
        .filter(|w| w.x.is_finite() && w.z.is_finite())
        .map(|mut w| {
            w.cruise_alt_m = if w.cruise_alt_m.is_finite() && w.cruise_alt_m > 0.0 {
                w.cruise_alt_m.clamp(
                    uav_spec.flight.cruise_alt_min_m.max(20.0),
                    uav_spec
                        .flight
                        .cruise_alt_max_m
                        .max(uav_spec.flight.cruise_alt_min_m),
                )
            } else {
                cruise_alt
            };
            w
        })
        .collect();
    let target_pos = DVec3::from_array(msg.target_pos);
    let terminal_mode = FixedWingTerminalMode::from(msg.terminal_mode);

    if let (Some(bb), Some(pending)) = (launcher_spec.backblast.as_ref(), pending_backblasts) {
        let inv_u = 1.0 / launcher_spec.units_per_meter.max(1.0);
        let bb_origin =
            launcher.pos + (rot_y * (Vec3::from_array(bb.origin_local_u) * inv_u)).as_dvec3();
        let rear_dir = (rot_y * Vec3::Z).normalize_or(Vec3::Z);
        pending.0.push(PendingBackblast {
            vehicle_id: 0,
            origin: bb_origin,
            dir: rear_dir,
            length_m: bb.cone_length_m,
            half_angle_deg: bb.cone_half_angle_deg,
            max_infantry_dmg: bb.max_damage_hp,
            block_break_range_m: bb.cone_length_m,
            intensity: 1.0,
            blast_source_kind: BLAST_SOURCE_RATO_LAUNCH,
        });
    }

    let fw = FixedWingUavState::from_launch(
        uav_spec,
        spawn_origin,
        yaw,
        launcher_spec.model.rail_pitch_deg,
        terminal_mode,
        waypoints,
        target_pos,
        orbit_r,
        cruise_alt,
        dive_deg,
        u64::from(uav_id) ^ 0x5A17_C0DE,
    );

    ActiveUav {
        uav_id,
        owner_launcher_id: launcher.launcher_id,
        owner_entity: Some(owner_entity),
        owner_entity_id,
        team_id,
        spec_id: uav_spec.id.clone(),
        payload_id: uav_spec
            .warhead
            .as_ref()
            .map_or_else(String::new, |w| w.shell_id.clone()),
        dynamics: UavFlightDynamics::FixedWing(fw),
        launch_origin: spawn_origin,
        gimbal_yaw_rad: yaw,
        gimbal_pitch_rad: launcher_spec.model.rail_pitch_deg.to_radians(),
        zoom_index: 0,
        sensor_mode: 0,
        ground_lock_pos: None,
        nadir_mode: false,
        optical_lock_vehicle_id: 0,
        optical_lock_point: None,
        gimbal_destroyed: false,
        fire_timer_s: None,
        remaining_drops: 0,
        operator_live: None,
        link_q: 1.0,
        jammer_intensity: 0.0,
        last_sent_link_q: 1.0,
        last_fpv_input: None,
        hit_zones: runtime_hit_zones(uav_spec),
        fiber_track: None,
        rth_latched: false,
        fiber_sync_dirty: false,
        flight_tick: 0,
        cached_occ_op: 0,
        cached_occ_tick: u32::MAX,
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_uav_command(
    player: Entity,
    msg: &UavCommandMsg,
    catalog: &UavCatalog,
    registry: &mut UavRegistry,
    players: &UavPlayerQuery<'_, '_>,
    aux: &UavPacketAux<'_, '_>,
    tick_slots: &TickSlotState,
    explosions: &mut MessageWriter<ExplosionRequest>,
    frag_bursts: &mut PendingFragmentBursts,
    sessions: &[PlayerSession],
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let Ok((_, _, tf, _, med, slots, _, gm, _, _)) = players.get(player) else {
        return;
    };
    if med.is_some_and(|m| m.0.life_state != LifeState::Alive) || is_spectator(gm) {
        return;
    }
    let Some(idx) = registry
        .active_uavs
        .iter()
        .position(|u| u.uav_id == msg.uav_id && u.can_player_command(player))
    else {
        return;
    };
    let spec_id = registry.active_uavs[idx].spec_id.clone();
    let Some(spec) = catalog.get_uav(&spec_id) else {
        return;
    };
    if !player_has_uav_controller(&spec_id, is_creative(gm), player, slots, aux, tick_slots) {
        return;
    }
    if !registry.active_uavs[idx].has_active_link() {
        return;
    }

    match msg.action {
        UAV_CMD_DIVE_NOW => {
            if registry.active_uavs[idx].is_grounded_idle() {
                return;
            }
            if let UavFlightDynamics::FixedWing(fw) = &mut registry.active_uavs[idx].dynamics {
                if let Some(tgt) = msg
                    .new_target_pos
                    .map(DVec3::from_array)
                    .filter(|p| p.is_finite())
                {
                    fw.target_pos = tgt;
                }
                fw.command_dive_now(spec);
            }
        }
        UAV_CMD_RETARGET => {
            if let Some(tgt) = msg
                .new_target_pos
                .map(DVec3::from_array)
                .filter(|p| p.is_finite())
                && let UavFlightDynamics::FixedWing(fw) = &mut registry.active_uavs[idx].dynamics
            {
                fw.target_pos = tgt;
            }
        }
        UAV_CMD_ABORT_SELF_DESTRUCT => {
            let uav_ref = &registry.active_uavs[idx];
            if uav_ref.is_grounded_idle() {
                return;
            }
            let has_explosive = spec.warhead.is_some()
                || (!uav_ref.payload_id.is_empty()
                    && catalog.get_ordnance(&uav_ref.payload_id).is_some());
            if has_explosive && !uav_ref.is_warhead_armed() {
                return;
            }
            let uav = registry.active_uavs.remove(idx);
            let pos = uav.pos();
            let detonated = if spec.warhead.is_some() {
                queue_warhead_detonation(
                    &uav,
                    spec,
                    pos,
                    Vec3::Y,
                    Vec3::NEG_Y,
                    true,
                    explosions,
                    frag_bursts,
                    None,
                );
                true
            } else if !uav.payload_id.is_empty()
                && let Some(ord) = catalog.get_ordnance(&uav.payload_id)
            {
                queue_ordnance_detonation(
                    uav.uav_id,
                    uav.owner_entity,
                    uav.team_id,
                    ord,
                    pos,
                    Vec3::Y,
                    Vec3::NEG_Y,
                    true,
                    explosions,
                    frag_bursts,
                    None,
                );
                true
            } else {
                false
            };
            if let Some(op) = uav.operator_live {
                let op_sess = players.get(op).ok().map(|p| p.1.0);
                let has_marker = players.get(op).ok().is_some_and(|p| p.8.is_some());
                let has_strat = players.get(op).ok().is_some_and(|p| p.9.is_some());
                force_detach_player_camera(
                    op, op_sess, has_marker, has_strat, false, registry, commands, packets,
                );
            }
            broadcast_sector0(
                packets,
                sessions.iter().copied(),
                &ServerMessage::UavDespawn(UavDespawnMsg {
                    uav_id: uav.uav_id,
                    reason: DESPAWN_REASON_ABORTED,
                    pos: pos.to_array(),
                    normal: [0.0, 1.0, 0.0],
                    hit_vehicle_id: None,
                    warhead_detonated: detonated,
                }),
            );
        }
        UAV_CMD_RTH => {
            let uav = &mut registry.active_uavs[idx];
            let home_pos = msg
                .new_target_pos
                .map(DVec3::from_array)
                .filter(|p| p.is_finite())
                .unwrap_or_else(|| player_body_pos(tf));
            match &mut uav.dynamics {
                UavFlightDynamics::FixedWing(fw) => {
                    uav.optical_lock_vehicle_id = 0;
                    uav.optical_lock_point = None;
                    fw.clear_optical_lock();
                    fw.waypoints.clear();
                    fw.active_waypoint_idx = 0;
                    fw.target_pos = home_pos;
                    fw.terminal_mode = FixedWingTerminalMode::LoiterOrbit;
                    match fw.phase {
                        UavFlightPhase::BurningSpiral
                        | UavFlightPhase::RatoBoost
                        | UavFlightPhase::HandLaunchClimb => {}
                        UavFlightPhase::LoiterOrbit => {
                            let d_xz =
                                DVec3::new(home_pos.x - fw.pos.x, 0.0, home_pos.z - fw.pos.z)
                                    .length();
                            if d_xz > f64::from(fw.orbit_radius_m * 1.4) {
                                fw.phase = UavFlightPhase::Cruise;
                                fw.phase_time_s = 0.0;
                            }
                        }
                        _ => {
                            fw.phase = UavFlightPhase::Cruise;
                            fw.phase_time_s = 0.0;
                        }
                    }
                }
                UavFlightDynamics::Quad(q) => {
                    q.home_pos = home_pos;
                    q.rth_altitude_target_y = None;
                    if q.params.supports_rth {
                        uav.rth_latched = true;
                        if q.remaining_battery_s > 0.0 && !q.engine_damaged {
                            q.grounded_idle = false;
                        }
                        q.detached_hover = false;
                    }
                }
            }
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_payload_drop(
    player: Entity,
    msg: &UavPayloadDropMsg,
    catalog: &UavCatalog,
    registry: &mut UavRegistry,
    drops: &mut ActiveDroppedMunitions,
    players: &UavPlayerQuery<'_, '_>,
    aux: &UavPacketAux<'_, '_>,
    tick_slots: &TickSlotState,
    sessions: &[PlayerSession],
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let Ok((_, _, _, occ, med, slots, _, gm, _, _)) = players.get(player) else {
        return;
    };
    if occ.is_some()
        || med.is_some_and(|m| m.0.life_state != LifeState::Alive)
        || is_spectator(gm)
    {
        return;
    }
    if drops.0.len() >= MAX_DROP_PROJECTILES {
        return;
    }
    let Some(uav) = registry.operator_live_uav_mut(player) else {
        return;
    };
    if uav.uav_id != msg.uav_id
        || !uav.can_player_command(player)
        || uav.is_grounded_idle()
        || uav.link_q < 0.25
        || uav.is_fiber_snapped()
        || !player_has_uav_controller(&uav.spec_id, is_creative(gm), player, slots, aux, tick_slots)
        || uav.remaining_drops == 0
        || uav.payload_id.is_empty()
    {
        return;
    }
    let Some(spec) = catalog.get_uav(&uav.spec_id) else {
        return;
    };
    if !spec.quad.as_ref().is_some_and(|q| q.max_drops > 0) {
        return;
    }
    let Some(ord_spec) = catalog.get_ordnance(&uav.payload_id) else {
        return;
    };
    let ordnance_id = uav.payload_id.clone();
    uav.remaining_drops -= 1;
    if uav.remaining_drops == 0 {
        uav.payload_id.clear();
    }
    let team_id = uav.team_id;
    let source_uav_id = uav.uav_id;
    let owner_entity = uav.owner_entity;
    let pos = uav.pos() - DVec3::Y * 0.15;
    let vel = initial_drop_vel_for_ordnance(uav.vel(), &ordnance_id);
    let remaining_fuze_s = ord_spec.fuze_time_s.unwrap_or(0.0);
    let drop_id = registry.alloc_drop_id();
    broadcast_sector0(
        packets,
        sessions.iter().copied(),
        &ServerMessage::UavDropProjectile(UavDropProjectileMsg {
            drop_id,
            source_uav_id,
            ordnance_id: ordnance_id.clone(),
            event_kind: DROP_EVENT_RELEASED,
            pos: pos.to_array(),
            vel: vel.to_array(),
            remaining_fuze_s,
        }),
    );
    drops.0.push(DroppedMunition {
        drop_id,
        source_uav_id,
        owner_entity,
        team_id,
        ordnance_id,
        pos,
        vel,
        remaining_fuze_s,
    });
}

#[allow(clippy::too_many_arguments)]
fn handle_camera_switch(
    player: Entity,
    msg: &UavCameraSwitchMsg,
    stream_radius: u8,
    catalog: &UavCatalog,
    registry: &mut UavRegistry,
    players: &UavPlayerQuery<'_, '_>,
    aux: &UavPacketAux<'_, '_>,
    tick_slots: &TickSlotState,
    view: Option<&DimensionView<'_>>,
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let Ok((_, owner, _, occ, med, slots, _, gm, marker, strat_view)) = players.get(player) else {
        return;
    };
    if msg.action == CAM_ACTION_EXIT_FEED {
        force_detach_player_camera(
            player,
            Some(owner.0),
            marker.is_some(),
            strat_view.is_some(),
            true,
            registry,
            commands,
            packets,
        );
        return;
    }
    if occ.is_some()
        || med.is_some_and(|m| m.0.life_state != LifeState::Alive)
        || is_spectator(gm)
    {
        return;
    }
    let creative = is_creative(gm);

    let candidate_ids: Vec<u32> = registry
        .active_uavs
        .iter()
        .filter(|u| {
            u.can_player_switch_camera(player)
                && catalog
                    .get_uav(&u.spec_id)
                    .is_some_and(|s| s.optics.is_some())
                && player_has_uav_controller(&u.spec_id, creative, player, slots, aux, tick_slots)
        })
        .map(|u| u.uav_id)
        .collect();
    if candidate_ids.is_empty() {
        return;
    }

    let current_live = registry.live_cameras.get(&player).copied();
    let target_id = match msg.action {
        CAM_ACTION_ENTER_FEED => {
            if candidate_ids.contains(&msg.uav_id) {
                msg.uav_id
            } else {
                return;
            }
        }
        CAM_ACTION_CYCLE_NEXT => {
            let next_pos = current_live
                .and_then(|cid| candidate_ids.iter().position(|id| *id == cid))
                .map_or(0, |i| (i + 1) % candidate_ids.len());
            candidate_ids[next_pos]
        }
        CAM_ACTION_CYCLE_PREV => {
            let prev_pos = current_live
                .and_then(|cid| candidate_ids.iter().position(|id| *id == cid))
                .map_or(candidate_ids.len().saturating_sub(1), |i| {
                    (i + candidate_ids.len() - 1) % candidate_ids.len()
                });
            candidate_ids[prev_pos]
        }
        _ => return,
    };

    let target_valid = registry.find_uav(target_id).is_some_and(|u| {
        u.can_player_switch_camera(player)
            && catalog
                .get_uav(&u.spec_id)
                .is_some_and(|s| s.optics.is_some())
            && player_has_uav_controller(&u.spec_id, creative, player, slots, aux, tick_slots)
    });
    if !target_valid {
        return;
    }

    attach_operator_live_camera(
        player,
        owner.0,
        target_id,
        stream_radius,
        catalog,
        registry,
        view,
        aux.blocks.as_deref(),
        &aux.tick_broken.0,
        commands,
        packets,
    );
}

#[allow(clippy::too_many_arguments)]
fn handle_gimbal_control(
    player: Entity,
    msg: &UavGimbalControlMsg,
    catalog: &UavCatalog,
    registry: &mut UavRegistry,
    players: &UavPlayerQuery<'_, '_>,
    aux: &mut UavPacketAux<'_, '_>,
    tick_slots: &TickSlotState,
    view: Option<&DimensionView<'_>>,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let Ok((_, owner, _, occ, med, slots, _, gm, _, _)) = players.get(player) else {
        return;
    };
    if occ.is_some()
        || med.is_some_and(|m| m.0.life_state != LifeState::Alive)
        || is_spectator(gm)
    {
        return;
    }
    let Some(uav_idx) = registry
        .active_uavs
        .iter()
        .position(|u| u.uav_id == msg.uav_id && u.operator_live == Some(player))
    else {
        return;
    };
    let spec_id = registry.active_uavs[uav_idx].spec_id.clone();
    let Some(spec) = catalog.get_uav(&spec_id) else {
        return;
    };
    let Some(optics) = spec.optics.as_ref() else {
        return;
    };
    if !player_has_uav_controller(&spec_id, is_creative(gm), player, slots, aux, tick_slots) {
        return;
    }
    if registry.active_uavs[uav_idx].gimbal_destroyed
        || !registry.active_uavs[uav_idx].has_active_link()
    {
        return;
    }

    let uav = &mut registry.active_uavs[uav_idx];
    if !optics.zoom_levels.is_empty() {
        uav.zoom_index = msg.zoom_index.min((optics.zoom_levels.len() - 1) as u8);
    }
    uav.sensor_mode = if msg.sensor_mode == 2 && optics.has_flir {
        2
    } else {
        msg.sensor_mode.min(1)
    };

    let p_min = optics.gimbal_pitch_min_deg.to_radians();
    let p_max = optics.gimbal_pitch_max_deg.to_radians().max(p_min);
    let aim_update = msg.gimbal_yaw_rad.is_finite()
        && msg.gimbal_pitch_rad.is_finite()
        && matches!(
            msg.action,
            GIMBAL_ACTION_UPDATE | GIMBAL_ACTION_TOGGLE_GROUND_LOCK | GIMBAL_ACTION_LRF_LASER_PING
        );

    let gimbal_pos = uav.gimbal_world_pos(spec);
    let look_dir = if optics.gimbal_yaw_bone.is_some() {
        if aim_update {
            uav.gimbal_yaw_rad = wrap_angle_rad(msg.gimbal_yaw_rad);
            uav.gimbal_pitch_rad = msg.gimbal_pitch_rad.clamp(p_min, p_max);
        }
        dir_from_yaw_pitch(uav.gimbal_yaw_rad, uav.gimbal_pitch_rad)
    } else if (p_max - p_min).abs() <= 1e-4 {
        // Fixed nose camera (e.g. Lancet-3): strictly boresighted to airframe nose + mount offset.
        uav.gimbal_yaw_rad = wrap_angle_rad(uav.yaw_rad());
        let fixed_offset = 0.0_f32.clamp(p_min, p_max);
        uav.gimbal_pitch_rad = (uav.pitch_rad() + fixed_offset).clamp(-1.48, 1.48);
        dir_from_yaw_pitch(uav.gimbal_yaw_rad, uav.gimbal_pitch_rad)
    } else {
        uav.gimbal_yaw_rad = wrap_angle_rad(uav.yaw_rad());
        uav.gimbal_pitch_rad = if aim_update {
            msg.gimbal_pitch_rad.clamp(p_min, p_max)
        } else {
            uav.gimbal_pitch_rad.clamp(p_min, p_max)
        };
        dir_from_yaw_pitch(uav.gimbal_yaw_rad, uav.gimbal_pitch_rad)
    };

    match msg.action {
        GIMBAL_ACTION_TOGGLE_GROUND_LOCK if optics.supports_ground_lock => {
            if uav.ground_lock_pos.is_some() {
                uav.ground_lock_pos = None;
            } else {
                let range = f64::from(optics.spot_range_m.max(900.0));
                uav.ground_lock_pos = raycast_gimbal_world_hit(
                    gimbal_pos,
                    look_dir,
                    range,
                    view,
                    aux.blocks.as_deref(),
                    &aux.tick_broken.0,
                    aux.vehicles.iter(),
                    &aux.vehicle_catalog,
                    &aux.smoke_clouds.0,
                )
                .map(|(p, _)| p);
            }
        }
        GIMBAL_ACTION_TOGGLE_NADIR if optics.supports_nadir_toggle => {
            uav.nadir_mode = !uav.nadir_mode;
            if uav.nadir_mode {
                uav.gimbal_pitch_rad = p_min;
            } else {
                uav.gimbal_pitch_rad = (-25.0_f32.to_radians()).clamp(p_min, p_max);
            }
        }
        GIMBAL_ACTION_LRF_LASER_PING if optics.has_lrf => {
            let range = f64::from(optics.lrf_range_m.max(900.0));
            if let Some((hit_pos, _)) = raycast_gimbal_world_hit(
                gimbal_pos,
                look_dir,
                range,
                view,
                aux.blocks.as_deref(),
                &aux.tick_broken.0,
                aux.vehicles.iter(),
                &aux.vehicle_catalog,
                &aux.smoke_clouds.0,
            ) && let Some(intel) = aux.intel.as_deref_mut()
            {
                intel.record_laser_spot(uav_laser_spotter_id(uav.uav_id), uav.team_id, hit_pos);
            }
        }
        GIMBAL_ACTION_REQUEST_OPTICAL_LOCK => {
            let (Some(max_range), Some(cone_deg)) =
                (optics.optical_lock_range_m, optics.optical_lock_cone_deg)
            else {
                return;
            };
            let max_r = f64::from(max_range);
            let cone_rad = f64::from(cone_deg).to_radians();
            let mut best: Option<(f64, u32, DVec3)> = None;
            for v in &aux.vehicles {
                if v.damage.knocked_out || v.team_id == TEAM_NEUTRAL || v.team_id == uav.team_id {
                    continue;
                }
                let tgt = v.chassis.pos + DVec3::Y * 1.1;
                let to_t = tgt - gimbal_pos;
                let dist = to_t.length();
                if !dist.is_finite() || dist <= 0.5 || dist > max_r {
                    continue;
                }
                let along = to_t.dot(look_dir);
                if along <= 0.0 {
                    continue;
                }
                let perp = (dist * dist - along * along).max(0.0).sqrt();
                let angle = perp.atan2(along);
                let ang_r = (2.2 / dist).clamp(0.0, 1.0).asin();
                if angle > cone_rad + ang_r {
                    continue;
                }
                if aux.env_clock.as_deref().map_or_else(
                    || segment_intersects_smoke_clouds(gimbal_pos, tgt, &aux.smoke_clouds.0),
                    |clk| clk.smoke_optical_depth(&aux.smoke_clouds, gimbal_pos, tgt, false) >= 0.45,
                ) {
                    continue;
                }
                if let (Some(dv), Some(blocks_ref)) = (view, aux.blocks.as_deref())
                    && raycast_voxels(
                        dv,
                        blocks_ref,
                        Some(&aux.tick_broken.0),
                        gimbal_pos,
                        to_t / dist,
                        dist,
                    )
                    .is_some_and(|h| h.dist + 1.5 < dist)
                {
                    continue;
                }
                if best.as_ref().is_none_or(|(ba, _, _)| angle < *ba) {
                    best = Some((angle, v.id, tgt));
                }
            }
            if let Some((_, vid, tgt)) = best {
                uav.optical_lock_vehicle_id = vid;
                uav.optical_lock_point = Some(tgt);
                if let UavFlightDynamics::FixedWing(fw) = &mut uav.dynamics {
                    fw.engage_optical_lock(tgt);
                }
                let tel = build_fpv_telemetry(
                    uav,
                    spec,
                    raycast_ground_surface_y(
                        uav.pos(),
                        view,
                        aux.blocks.as_deref(),
                        &aux.tick_broken.0,
                    ),
                    catalog,
                );
                uav.last_sent_link_q = tel.link_q;
                send_sector0_to_player(packets, owner.0, &ServerMessage::FpvLinkTelemetry(tel));
            }
        }
        GIMBAL_ACTION_CLEAR_OPTICAL_LOCK => {
            uav.optical_lock_vehicle_id = 0;
            uav.optical_lock_point = None;
            if let UavFlightDynamics::FixedWing(fw) = &mut uav.dynamics {
                fw.clear_optical_lock();
            }
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn raycast_gimbal_world_hit<'a>(
    origin: DVec3,
    dir: DVec3,
    max_range_m: f64,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
    vehicles: impl IntoIterator<Item = &'a Vehicle>,
    veh_catalog: &VehicleCatalog,
    smoke_clouds: &[SmokeCloudEntry],
) -> Option<(DVec3, Vec3)> {
    let mut best: Option<(f64, DVec3, Vec3)> = None;
    for v in vehicles {
        if v.damage.knocked_out || v.chassis.pos.distance(origin) > max_range_m + 10.0 {
            continue;
        }
        let Some(spec) = veh_catalog.get(&v.spec_id) else {
            continue;
        };
        let Some(geo) = veh_catalog.geo(&v.spec_id) else {
            continue;
        };
        let bones = compute_vehicle_bones(geo, spec, v);
        if let Some((t, n)) = first_vehicle_surface_hit(spec, &bones, origin, dir) {
            let t_dist = f64::from(t);
            if t_dist <= max_range_m && best.as_ref().is_none_or(|(bt, _, _)| t_dist < *bt) {
                best = Some((t_dist, origin + dir * t_dist, n));
            }
        }
    }
    if let (Some(dv), Some(b)) = (view, blocks)
        && let Some(vh) = raycast_voxels(dv, b, Some(tick_broken), origin, dir, max_range_m)
        && best.as_ref().is_none_or(|(bt, _, _)| vh.dist < *bt)
    {
        best = Some((vh.dist, vh.pos, vh.normal));
    }
    for cloud in smoke_clouds {
        if cloud.remaining_s <= 0.0 || !cloud.center.is_finite() || cloud.radius_m <= 0.0 {
            continue;
        }
        let oc = cloud.center - origin;
        let proj = oc.dot(dir);
        if proj < 0.0 {
            continue;
        }
        let closest = origin + dir * proj;
        let dist_sq = (closest - cloud.center).length_squared();
        let r_sq = f64::from(cloud.radius_m) * f64::from(cloud.radius_m);
        if dist_sq <= r_sq {
            let t_enter = (proj - (r_sq - dist_sq).sqrt()).max(0.0);
            if t_enter <= max_range_m && best.as_ref().is_none_or(|(bt, _, _)| t_enter < *bt) {
                best = Some((
                    t_enter,
                    origin + dir * t_enter,
                    (-dir).as_vec3().normalize_or(Vec3::Y),
                ));
            }
        }
    }
    if best.is_none() && dir.y < -1e-4 {
        let ground_y = f64::from(GROUND_SURFACE_Y);
        let t = (ground_y - origin.y) / dir.y;
        if t > 0.0 && t <= max_range_m {
            let hit = origin + dir * t;
            if view.is_none_or(|dv| !is_pos_chunk_loaded(dv, hit)) {
                best = Some((t, hit, Vec3::Y));
            }
        }
    }
    best.map(|(_, p, n)| (p, n))
}

#[derive(SystemParam)]
struct UavStepContext<'w, 's> {
    dimension: Single<'w, 's, Entity, With<Dimension>>,
    world_view: WorldView<'w, 's>,
    column_loading: Query<'w, 's, &'static mut ColumnLoading>,
    blocks: Option<Res<'w, Blocks>>,
    tick_broken: Res<'w, TickBrokenBlocks>,
    ew_jammers: Option<Res<'w, EwJammerRegistry>>,
    smoke_clouds: Res<'w, SmokeClouds>,
    env_clock: Option<Res<'w, crate::net_bridge::environment::EnvironmentClock>>,
    veh_catalog: Res<'w, VehicleCatalog>,
    vehicle_index: Res<'w, VehicleIndex>,
    vehicles: Query<'w, 's, (Entity, &'static mut Vehicle)>,
    ragdoll_npcs: Query<'w, 's, (Entity, &'static RagdollNpc)>,
    seated_players: Query<'w, 's, (Entity, &'static Owner, &'static VehicleOccupant), With<Player>>,
    map_atlas: Option<ResMut<'w, MapSurfaceAtlas>>,
    intel: Option<ResMut<'w, TacticalIntelState>>,
    frag_bursts: ResMut<'w, PendingFragmentBursts>,
    pending_backblasts: Option<ResMut<'w, PendingBackblasts>>,
}

fn decimate_fiber_nodes(nodes: &mut Vec<[f32; 3]>, grounded: &mut Vec<bool>) {
    if grounded.len() < nodes.len() {
        grounded.resize(nodes.len(), false);
    }
    if nodes.len() <= MAX_FIBER_NODES / 2 {
        return;
    }
    let last_idx = nodes.len() - 1;
    let keep_tail = 12.min(last_idx);
    let tail_start = last_idx - keep_tail;
    let mut compacted = Vec::with_capacity(nodes.len() / 2 + keep_tail + 2);
    let mut compacted_g = Vec::with_capacity(nodes.len() / 2 + keep_tail + 2);
    for (idx, &p) in nodes.iter().enumerate() {
        if idx == 0 || idx >= tail_start || idx % 2 == 0 {
            compacted.push(p);
            compacted_g.push(grounded.get(idx).copied().unwrap_or(false));
        }
    }
    *nodes = compacted;
    *grounded = compacted_g;
}

/// Steps vertical terrain drape for ungrounded fiber nodes; returns `(draped_moved, scans_performed)`.
fn step_fiber_node_ground_drape<F>(
    track: &mut FiberFilamentTrack,
    uav_pos: DVec3,
    dt: f32,
    mut scan_surface_y: F,
) -> (bool, usize)
where
    F: FnMut(DVec3) -> f64,
{
    let len = track.nodes.len();
    if len <= 1 {
        return (false, 0);
    }
    if track.grounded.len() < len {
        track.grounded.resize(len, false);
    }
    let count = len - 1;
    let start = track.drape_cursor % count;
    let mut draped_moved = false;
    let mut scans = 0_usize;
    let mut last_offset = start;
    for step in 0..count {
        let offset = (start + step) % count;
        let n_idx = 1 + offset;
        last_offset = offset;
        if track.grounded[n_idx] {
            continue;
        }
        let np = DVec3::from_array(track.nodes[n_idx].map(f64::from));
        if np.distance(uav_pos) < 8.0 {
            continue;
        }
        scans += 1;
        let surf_y = scan_surface_y(np + DVec3::Y * 0.25) as f32 + 0.02;
        if track.nodes[n_idx][1] > surf_y + 0.005 {
            let before = track.nodes[n_idx][1];
            track.nodes[n_idx][1] = (track.nodes[n_idx][1] - FIBER_DRAPE_RATE_MPS * dt).max(surf_y);
            if (before - track.nodes[n_idx][1]).abs() > 0.12 {
                draped_moved = true;
            }
            if track.nodes[n_idx][1] <= surf_y + 0.005 {
                track.grounded[n_idx] = true;
            }
        } else {
            track.grounded[n_idx] = true;
        }
        if scans >= MAX_FIBER_DRAPE_RAYS_PER_TICK {
            break;
        }
    }
    track.drape_cursor = (last_offset + 1) % count;
    (draped_moved, scans)
}

/// Computes operator-to-UAV occlusion voxels, skipping LOS completely on fiber-optic UAVs and
/// caching RF occlusion every `RF_OCCLUSION_CACHE_TICKS` ticks clamped to `radio_range_m`.
fn compute_cached_operator_occlusion<F>(
    uav: &mut ActiveUav,
    fiber_optic: bool,
    op_eye: DVec3,
    radio_range_m: f64,
    mut raycast_occ: F,
) -> u32
where
    F: FnMut(DVec3, DVec3) -> u32,
{
    if fiber_optic {
        uav.cached_occ_op = 0;
        uav.cached_occ_tick = uav.flight_tick;
        return 0;
    }
    if uav.cached_occ_tick == u32::MAX
        || uav.flight_tick.wrapping_sub(uav.cached_occ_tick) >= RF_OCCLUSION_CACHE_TICKS
    {
        let pos = uav.pos();
        let delta = pos - op_eye;
        let dist = delta.length();
        let clamped_end = if dist > radio_range_m && dist > 1e-6 {
            op_eye + (delta / dist) * radio_range_m
        } else {
            pos
        };
        uav.cached_occ_op = raycast_occ(op_eye, clamped_end);
        uav.cached_occ_tick = uav.flight_tick;
    }
    uav.cached_occ_op
}

/// Inflated multi-probe swept voxel check bounded to airframe height so grazing/nose-tip hits
/// detonate reliably without false floor self-collisions on landed or taking-off quads.
#[allow(clippy::too_many_arguments)]
fn sweep_uav_voxel_impact(
    dv: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: &HashSet<[i32; 3]>,
    prev: DVec3,
    next: DVec3,
    seg_dir: DVec3,
    seg_len: f64,
    is_quad: bool,
) -> Option<VoxelRayHit> {
    let (horiz_r, vert_half, center_y) = if is_quad {
        (0.35_f64, 0.10_f64, 0.10_f64)
    } else {
        (0.65_f64, 0.35_f64, 0.0_f64)
    };
    let center_shift = DVec3::new(0.0, center_y, 0.0);
    let prev_c = prev + center_shift;
    let next_c = next + center_shift;
    let horiz_fwd = DVec3::new(seg_dir.x, 0.0, seg_dir.z);
    let offsets = if horiz_fwd.length_squared() > 1e-8 {
        let side = horiz_fwd.normalize().cross(DVec3::Y).normalize_or(DVec3::X);
        [
            DVec3::ZERO,
            side * horiz_r,
            -side * horiz_r,
            DVec3::Y * vert_half,
            -DVec3::Y * vert_half,
        ]
    } else {
        [
            DVec3::ZERO,
            DVec3::X * horiz_r,
            -DVec3::X * horiz_r,
            DVec3::Z * horiz_r,
            -DVec3::Z * horiz_r,
        ]
    };
    let nose_ext = DVec3::new(
        seg_dir.x * horiz_r,
        seg_dir.y * vert_half,
        seg_dir.z * horiz_r,
    )
    .length();
    let probe_len = seg_len + nose_ext;
    let seg_dir_f = seg_dir.as_vec3();

    let mut best: Option<VoxelRayHit> = None;
    for off in offsets {
        if let Some(mut hit) = raycast_voxels(
            dv,
            blocks,
            Some(tick_broken),
            prev_c + off,
            seg_dir,
            probe_len,
        ) {
            if hit.dist <= 1e-6 && off != DVec3::ZERO {
                hit.normal = (-off).as_vec3().normalize_or(Vec3::Y);
                if seg_dir_f.dot(hit.normal) > 0.05 {
                    continue;
                }
            }
            if best.as_ref().is_none_or(|b| hit.dist < b.dist) {
                best = Some(hit);
            }
        }
    }
    if best.is_some() {
        return best;
    }
    // Check nose/perimeter solid voxel overlap at `next_c` in case the probe ended flush inside a face.
    let contact_offsets = [
        seg_dir * nose_ext,
        offsets[1],
        offsets[2],
        offsets[3],
        offsets[4],
    ];
    for (i, off) in contact_offsets.into_iter().enumerate() {
        let pt = next_c + off;
        let vx = pt.x.floor() as i32;
        let vy = pt.y.floor() as i32;
        let vz = pt.z.floor() as i32;
        if is_block_solid(dv, blocks, Some(tick_broken), vx, vy, vz) {
            let norm = (-off)
                .as_vec3()
                .normalize_or((-seg_dir).as_vec3().normalize_or(Vec3::Y));
            if i > 0 && seg_dir_f.dot(norm) > 0.05 {
                continue;
            }
            return Some(VoxelRayHit {
                dist: seg_len,
                pos: pt,
                voxel: [vx, vy, vz],
                normal: norm,
            });
        }
    }
    None
}

/// Swept inflated vehicle hull + posed armor-plate (including turret) OBB fallback
/// used only when exact `first_vehicle_surface_hit` misses (e.g. track/seam/grazing impacts).
fn sweep_uav_vehicle_obb_fallback(
    vspec: &VehicleSpec,
    v_ro: &Vehicle,
    bones: Option<&BoneWorldTransforms>,
    prev: DVec3,
    seg_dir: DVec3,
    probe_dist: f64,
    is_quad: bool,
) -> Option<(f64, Vec3)> {
    let (horiz_radius_m, vert_radius_m) = if is_quad {
        (0.35_f32, 0.10_f32)
    } else {
        (0.65_f32, 0.35_f32)
    };
    let mut best: Option<(f64, Vec3)> = None;
    let seg_dir_f = seg_dir.as_vec3();
    let fallback_norm = (-seg_dir_f).normalize_or(Vec3::Y);

    let inv_u = 1.0 / vspec.units_per_meter.max(1.0);
    let hull_half = (Vec3::from_array(vspec.mobility.hull_half_extents_u) * inv_u)
        .max(Vec3::new(1.1, 0.65, 2.0));
    let inflated_half = hull_half + Vec3::new(horiz_radius_m, vert_radius_m, horiz_radius_m);
    let rot = Quat::from_euler(
        glam::EulerRot::YXZ,
        v_ro.chassis.yaw_rad,
        v_ro.chassis.pitch_rad,
        v_ro.chassis.roll_rad,
    );
    let center = v_ro.chassis.pos + (rot * Vec3::new(0.0, hull_half.y, 0.0)).as_dvec3();
    let local_prev = rot.inverse() * (prev - center).as_vec3();
    let local_dir_hull = (rot.inverse() * seg_dir_f).normalize_or_zero();
    if local_prev.x.abs() <= inflated_half.x
        && local_prev.y.abs() <= inflated_half.y
        && local_prev.z.abs() <= inflated_half.z
    {
        let excess = local_prev - local_prev.clamp(-hull_half, hull_half);
        let outward_local = if excess.length_squared() > 1e-8 {
            excess.normalize()
        } else {
            local_prev.normalize_or_zero()
        };
        if local_dir_hull.dot(outward_local) <= 0.05 {
            let norm = if outward_local.length_squared() > 1e-6 {
                (rot * outward_local).normalize_or(fallback_norm)
            } else {
                fallback_norm
            };
            return Some((0.0, norm));
        }
    } else if let Some(hit) =
        world_ray_hits_obb(prev, seg_dir, probe_dist, center, rot, inflated_half)
    {
        best = Some(hit);
    }

    if let Some(bones) = bones {
        for plate in &vspec.armor_plates {
            let Some(bone_world) = bones.get(&plate.parent_bone) else {
                continue;
            };
            let plate_mat = bone_world
                * glam::Mat4::from_translation(Vec3::from_array(plate.center))
                * glam::Mat4::from_quat(plate.local_rotation_quat());
            if !plate_mat.is_finite() {
                continue;
            }
            let ax = plate_mat.x_axis.truncate();
            let ay = plate_mat.y_axis.truncate();
            let az = plate_mat.z_axis.truncate();
            let (sx, sy, sz) = (ax.length(), ay.length(), az.length());
            if sx <= 1e-6 || sy <= 1e-6 || sz <= 1e-6 {
                continue;
            }
            let (ux, uy, uz) = (ax / sx, ay / sy, az / sz);
            let plate_center = plate_mat.w_axis.truncate().as_dvec3();
            let base_half = Vec3::new(
                plate.half_extents[0].abs() * sx,
                plate.half_extents[1].abs() * sy,
                plate.half_extents[2].abs() * sz,
            );
            let axis_inflate = |u: Vec3| {
                Vec3::new(
                    u.x * horiz_radius_m,
                    u.y * vert_radius_m,
                    u.z * horiz_radius_m,
                )
                .length()
            };
            let half = base_half + Vec3::new(axis_inflate(ux), axis_inflate(uy), axis_inflate(uz));
            let rel = (prev - plate_center).as_vec3();
            let local_o = Vec3::new(rel.dot(ux), rel.dot(uy), rel.dot(uz));
            let local_d = Vec3::new(seg_dir_f.dot(ux), seg_dir_f.dot(uy), seg_dir_f.dot(uz))
                .normalize_or_zero();
            if local_d.length_squared() <= 1e-8 {
                continue;
            }
            if local_o.x.abs() <= half.x && local_o.y.abs() <= half.y && local_o.z.abs() <= half.z {
                let excess = local_o - local_o.clamp(-base_half, base_half);
                let outward_local = if excess.length_squared() > 1e-8 {
                    excess.normalize()
                } else {
                    local_o.normalize_or_zero()
                };
                if local_d.dot(outward_local) <= 0.05 {
                    let norm = if outward_local.length_squared() > 1e-6 {
                        (ux * outward_local.x + uy * outward_local.y + uz * outward_local.z)
                            .normalize_or(fallback_norm)
                    } else {
                        fallback_norm
                    };
                    return Some((0.0, norm));
                }
                continue;
            }
            if let Some((t_local, n_local)) = ray_aabb_with_normal(local_o, local_d, -half, half) {
                let t = f64::from(t_local);
                if t.is_finite() && t <= probe_dist && best.is_none_or(|(bt, _)| t < bt) {
                    let n_world =
                        (ux * n_local.x + uy * n_local.y + uz * n_local.z).normalize_or(Vec3::Y);
                    best = Some((t, n_world));
                }
            }
        }
    }
    best
}

fn has_lateral_solid_voxel(
    pos: DVec3,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
) -> bool {
    let Some((dv, b)) = view.zip(blocks) else {
        return false;
    };
    let bx = pos.x.floor() as i32;
    let by = (pos.y + 0.02).floor() as i32;
    let bz = pos.z.floor() as i32;
    // Check lateral obstacle/wall blocks at and immediately above apex level (`dy in 0..=1`),
    // deliberately excluding `dy = -1` so flat open ground directly underneath never falsifies a wall snag.
    for dx in -2..=2 {
        for dy in 0..=1 {
            for dz in -2..=2 {
                if crate::destruct_plugin::is_block_solid(
                    dv,
                    b,
                    Some(tick_broken),
                    bx + dx,
                    by + dy,
                    bz + dz,
                ) {
                    return true;
                }
            }
        }
    }
    false
}

fn compute_fiber_snag_bend_deg(
    track: &FiberFilamentTrack,
    current_pos: DVec3,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
) -> Option<f32> {
    if track.snapped || track.nodes.len() < 2 {
        return None;
    }
    let len = track.nodes.len();
    let start_idx = len.saturating_sub(6).max(1);
    let mut max_bend: Option<f32> = None;
    for idx in start_idx..len {
        let prev = DVec3::from_array(track.nodes[idx - 1].map(f64::from));
        let apex = DVec3::from_array(track.nodes[idx].map(f64::from));
        let u = apex - prev;
        let v = current_pos - apex;
        if u.length_squared() <= 0.25 || v.length_squared() <= 0.25 {
            continue;
        }
        if !has_lateral_solid_voxel(apex, view, blocks, tick_broken) {
            continue;
        }
        let dot = u.normalize().dot(v.normalize()).clamp(-1.0, 1.0);
        let deg = dot.acos().to_degrees() as f32;
        max_bend = Some(max_bend.map_or(deg, |m| m.max(deg)));
    }
    max_bend
}

fn point_to_segment_dist_sq(p: DVec3, a: DVec3, b: DVec3) -> f64 {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq <= 1e-12 {
        return p.distance_squared(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    p.distance_squared(a + ab * t)
}

fn segment_intersects_local_xz_rect(
    a_world: DVec3,
    b_world: DVec3,
    center: DVec3,
    yaw_rad: f32,
    half_w: f64,
    half_l: f64,
) -> Option<(f64, f64)> {
    let inv = Quat::from_rotation_y(yaw_rad).inverse();
    let la = inv * (a_world - center).as_vec3();
    let lb = inv * (b_world - center).as_vec3();
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    let dx = f64::from(lb.x - la.x);
    let dz = f64::from(lb.z - la.z);
    for (p0, d, limit) in [(f64::from(la.x), dx, half_w), (f64::from(la.z), dz, half_l)] {
        if d.abs() <= 1e-9 {
            if p0 < -limit || p0 > limit {
                return None;
            }
        } else {
            let mut ta = (-limit - p0) / d;
            let mut tb = (limit - p0) / d;
            if ta > tb {
                std::mem::swap(&mut ta, &mut tb);
            }
            t0 = t0.max(ta);
            t1 = t1.min(tb);
            if t0 > t1 {
                return None;
            }
        }
    }
    Some((t0, t1))
}

fn segment_touches_vehicle_track_at_crossing(
    a: DVec3,
    b: DVec3,
    center: DVec3,
    yaw_rad: f32,
    half_w: f64,
    half_l: f64,
) -> bool {
    let Some((t0, t1)) = segment_intersects_local_xz_rect(a, b, center, yaw_rad, half_w, half_l)
    else {
        return false;
    };
    let y0 = a.y + (b.y - a.y) * t0;
    let y1 = a.y + (b.y - a.y) * t1;
    y0.min(y1) <= center.y + 0.85
}

fn vehicle_track_half_extents(spec: &sector0_data::vehicle::VehicleSpec) -> (f64, f64) {
    let inv_u = 1.0 / f64::from(spec.units_per_meter.max(1.0));
    let mut max_x = 0.0_f64;
    let mut max_z = 0.0_f64;
    for plate in &spec.armor_plates {
        if plate.parent_bone.contains("hull") || plate.parent_bone.contains("track") {
            max_x = max_x.max(f64::from(plate.center[0].abs() + plate.half_extents[0]) * inv_u);
            max_z = max_z.max(f64::from(plate.center[2].abs() + plate.half_extents[2]) * inv_u);
        }
    }
    (max_x.max(1.75), max_z.max(3.4))
}

// Empty free-camera props can be put back in the inventory after touching
// a floor. Never override collision handling for other game entities.
fn park_camera(q: &mut QuadUavState, floor: DVec3) {
    q.pos = floor + DVec3::Y * 0.08;
    q.prev_pos = q.pos;
    q.vel = DVec3::ZERO;
    q.grounded_idle = true;
    q.detached_hover = false;
    q.phase = UavFlightPhase::GroundedIdle;
    q.rotor_rpm = 0.0;
}

fn should_camera_touchdown(uav: &ActiveUav, impact_speed_mps: f32) -> bool {
    let UavFlightDynamics::Quad(q) = &uav.dynamics else {
        return false;
    };
    if !matches!(uav.spec_id.as_str(), ITEM_ID_MAVIC_3T | ITEM_ID_FPV_QUAD_10)
        || !impact_speed_mps.is_finite()
        || impact_speed_mps > 12.0
        || !q.vel.y.is_finite()
        || q.vel.y > 0.0
    {
        return false;
    }
    // Armed FPVs carrying a live warhead must detonate on ground/voxel dive instead of soft-parking.
    let armed_fpv_dive = uav.spec_id == ITEM_ID_FPV_QUAD_10
        && !uav.payload_id.is_empty()
        && q.warhead_armed
        && (impact_speed_mps >= q.params.impact_detonate_min_speed_mps.max(2.0)
            || q.pitch_rad < -0.35
            || q.vel.y < -2.0);
    !armed_fpv_dive
}

#[allow(clippy::too_many_arguments)]
fn step_launchers_and_uavs(
    catalog: Res<UavCatalog>,
    mut registry: ResMut<UavRegistry>,
    mut ticket_tracker: ResMut<UavChunkTicketTracker>,
    mut drops: ResMut<ActiveDroppedMunitions>,
    mut step_tick: Local<u32>,
    players: Query<(Entity, &Owner, &Transform, Option<&VehicleOccupant>), With<Player>>,
    mut ctx: UavStepContext<'_, '_>,
    mut explosions: MessageWriter<ExplosionRequest>,
    mut med_damage: MessageWriter<PlayerMedicalDamageEvent>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    let dt = FIXED_TICK_DT_S;
    *step_tick = step_tick.wrapping_add(1);
    let server_tick = *step_tick;
    let view = ctx.world_view.get(*ctx.dimension);
    let sessions: Vec<PlayerSession> = players.iter().map(|(_, o, _, _)| o.0).collect();

    // 1) Step deployed launchers (deploy, reload, rotation, pending launch, firing state).
    let mut newly_spawned: Vec<ActiveUav> = Vec::new();
    let mut ready_to_fire: Vec<usize> = Vec::new();
    for (idx, l) in registry.launchers.iter_mut().enumerate() {
        if l.despawned {
            continue;
        }
        let Some(spec) = catalog.get_launcher(&l.spec_id) else {
            continue;
        };
        if l.deploy_remaining_s > 0.0 {
            l.deploy_remaining_s = (l.deploy_remaining_s - dt).max(0.0);
            if l.deploy_remaining_s <= 0.0 || server_tick.is_multiple_of(4) {
                l.dirty = true;
            }
        }
        if l.reload_remaining_s > 0.0 {
            l.reload_remaining_s = (l.reload_remaining_s - dt).max(0.0);
            if l.reload_remaining_s <= 0.0 {
                l.loaded_drone = true;
                l.dirty = true;
            } else if server_tick.is_multiple_of(4) {
                l.dirty = true;
            }
        }
        if l.firing_remaining_s > 0.0 {
            l.firing_remaining_s = (l.firing_remaining_s - dt).max(0.0);
            if l.firing_remaining_s <= 0.0 {
                l.dirty = true;
            }
        }
        if let Some(target_yaw) = l.target_yaw_rad {
            let max_rate = std::f32::consts::PI / spec.operation.yaw_rotate_time_s.max(0.2);
            let diff = wrap_angle_rad(target_yaw - l.yaw_rad);
            let step = max_rate * dt;
            if diff.abs() <= step {
                l.yaw_rad = target_yaw;
                l.target_yaw_rad = None;
                l.yaw_rotate_remaining_s = 0.0;
            } else {
                l.yaw_rad = wrap_angle_rad(l.yaw_rad + diff.signum() * step);
                l.yaw_rotate_remaining_s = (l.yaw_rotate_remaining_s - dt).max(0.0);
            }
            l.dirty = true;
            if l.loaded_drone
                && l.firing_remaining_s <= 0.0
                && l.reload_remaining_s <= 0.0
                && l.deploy_remaining_s <= 0.0
                && let Some((_, _, _, ref order)) = l.pending_launch
            {
                let tol = spec.operation.auto_turn_tolerance_deg.to_radians();
                if wrap_angle_rad(first_waypoint_yaw(l.pos, order) - l.yaw_rad).abs() <= tol {
                    ready_to_fire.push(idx);
                }
            }
        }
    }
    for idx in ready_to_fire {
        let ready = {
            let l = &registry.launchers[idx];
            !l.despawned
                && l.loaded_drone
                && l.firing_remaining_s <= 0.0
                && l.reload_remaining_s <= 0.0
                && l.deploy_remaining_s <= 0.0
        };
        if !ready {
            continue;
        }
        let Some(team_id) = registry.launchers[idx].pending_launch.as_ref().map(|p| p.2) else {
            continue;
        };
        if !registry.can_spawn_for_team_with_extra(team_id, &newly_spawned) {
            // Reject queued launch cleanly without violating global/team caps or losing ammo.
            registry.launchers[idx].pending_launch = None;
            registry.launchers[idx].dirty = true;
            continue;
        }
        if let Some((op_ent, op_id, team_id, order)) = registry.launchers[idx].pending_launch.take()
        {
            let l_spec_id = registry.launchers[idx].spec_id.clone();
            if let Some(l_spec) = catalog.get_launcher(&l_spec_id)
                && let Some(u_spec) = catalog.get_uav(&l_spec.uav_id)
            {
                let uav_id = registry.alloc_uav_id();
                let uav = fire_uav_from_launcher(
                    uav_id,
                    &mut registry.launchers[idx],
                    l_spec,
                    u_spec,
                    op_ent,
                    op_id,
                    team_id,
                    &order,
                    ctx.pending_backblasts.as_deref_mut(),
                );
                broadcast_sector0(
                    &mut packets,
                    sessions.iter().copied(),
                    &ServerMessage::UavSpawn(uav.to_spawn_msg()),
                );
                newly_spawned.push(uav);
            }
        }
    }
    registry.active_uavs.extend(newly_spawned);

    // 2) Step active UAVs: EW link quality, optical lock tracking & smoke break, flight, collision.
    let active_emitters = ctx
        .ew_jammers
        .as_deref()
        .map_or_else(Vec::new, EwJammerRegistry::active_emitters);
    let operator_poses: HashMap<Entity, (DVec3, bool)> = players
        .iter()
        .map(|(e, _, tf, occ)| (e, (player_body_pos(tf), occ.is_some())))
        .collect();
    let vehicle_targets: HashMap<u32, (DVec3, DVec3, bool)> = ctx
        .vehicles
        .iter()
        .map(|(_, v)| {
            (
                v.id,
                (
                    v.chassis.pos + DVec3::Y * 1.1,
                    v.chassis.vel,
                    v.damage.knocked_out,
                ),
            )
        })
        .collect();
    // Lazily cache vehicle bone transforms per tick only after passing broadphase checks.
    let mut vehicle_bones_cache: HashMap<Entity, BoneWorldTransforms> = HashMap::new();

    let ground_y = f64::from(GROUND_SURFACE_Y);
    let mut despawns: Vec<(usize, UavDespawnMsg, bool)> = Vec::new();

    for (idx, uav) in registry.active_uavs.iter_mut().enumerate() {
        let Some(spec) = catalog.get_uav(&uav.spec_id) else {
            continue;
        };

        // Advance fuel fire burn timer (`fuselage_fuel` HP==0 -> engine kill spiral after 3.0 s).
        if let Some(rem) = uav.fire_timer_s.as_mut() {
            *rem -= dt;
            if *rem <= 0.0 {
                uav.fire_timer_s = None;
                if let UavFlightDynamics::FixedWing(fw) = &mut uav.dynamics {
                    fw.trigger_burning_spiral(false, false, true);
                }
            }
        }

        // Compute EW jamming intensity & operator link quality (including fast Tier-5 cut to 0.0).
        let occ_fn = |a: DVec3, b: DVec3| -> u32 {
            if let (Some(dv), Some(b_ref)) = (view.as_ref(), ctx.blocks.as_deref()) {
                count_occluding_voxels(dv, b_ref, &ctx.tick_broken.0, a, b, 12).into()
            } else {
                0
            }
        };
        let jammer_int = if active_emitters.is_empty() {
            0.0
        } else {
            sector0_radio::jamming::compute_uav_jamming(
                uav.pos(),
                uav.team_id,
                &active_emitters,
                occ_fn,
            )
        };
        let norm_jammer_01 = fixed_wing_jammer_intensity_01(jammer_int, spec);
        if let UavFlightDynamics::FixedWing(fw) = &mut uav.dynamics {
            fw.jammer_intensity_01 = norm_jammer_01;
        }
        let quad_engine_dead =
            matches!(&uav.dynamics, UavFlightDynamics::Quad(q) if q.engine_damaged);
        let op_entity = uav.operator_live.or(uav.owner_entity);
        if quad_engine_dead {
            uav.link_q = 0.0;
            uav.jammer_intensity = norm_jammer_01;
        } else if let Some((op_pos, op_enclosed)) =
            op_entity.and_then(|e| operator_poses.get(&e).copied())
        {
            let fiber_intact = uav.fiber_track.as_ref().is_some_and(|f| !f.snapped);
            let op_eye = op_pos + DVec3::Y * 1.62;
            let op_dist_m = uav.pos().distance(op_eye) as f32;
            let (fiber_optic, fiber_snapped) = match &uav.fiber_track {
                Some(f) => (true, f.snapped),
                None => (false, !fiber_intact),
            };
            let radio_range_m = f64::from(spec.radio_range_m.max(100.0));
            let prev_occ_tick = uav.cached_occ_tick;
            let prev_occ = uav.cached_occ_op;
            // 3-ray vertical median + low-altitude horizon floor prevents unloaded chunk edges or
            // single-voxel clips from snapping long-range link quality between 30% and 100%.
            let op_occ_fn = |a: DVec3, b: DVec3| -> u32 {
                let d = a.distance(b);
                let c = occ_fn(a, b);
                let mut target = if c > 0 || d > 200.0 {
                    let mut samples = [
                        c,
                        occ_fn(a, b + DVec3::new(0.0, 1.5, 0.0)),
                        occ_fn(a, b - DVec3::new(0.0, 1.5, 0.0)),
                    ];
                    samples.sort_unstable();
                    samples[1]
                } else {
                    c
                };
                if d > 240.0 && b.y <= a.y + 8.0 {
                    let horizon_occ = (((d - 240.0) / 260.0).clamp(0.0, 4.0)).round() as u32;
                    target = target.max(horizon_occ);
                }
                target
            };
            let mut n_occ_op = compute_cached_operator_occlusion(
                uav,
                fiber_optic,
                op_eye,
                radio_range_m,
                op_occ_fn,
            );
            if prev_occ_tick != u32::MAX && uav.cached_occ_tick != prev_occ_tick {
                n_occ_op = n_occ_op.clamp(prev_occ.saturating_sub(2), prev_occ.saturating_add(2));
                uav.cached_occ_op = n_occ_op;
            }
            let query = UavLinkQuery::from_spec(
                spec,
                op_dist_m,
                n_occ_op,
                op_enclosed,
                fiber_optic,
                fiber_snapped,
                jammer_int,
            );
            let raw = compute_uav_link_quality(&query);
            uav.jammer_intensity = raw.jammer_intensity_01;
            uav.link_q = if raw.signal_tier >= 5 {
                0.0
            } else {
                smooth_link_quality(uav.link_q, raw.link_q, dt)
            };
        } else if jammer_int > 0.0 {
            let (fiber_optic, fiber_snapped) = match &uav.fiber_track {
                Some(f) => (true, f.snapped),
                None => (false, false),
            };
            let origin_dist_m = uav.pos().distance(uav.launch_origin) as f32;
            let query = UavLinkQuery::from_spec(
                spec,
                origin_dist_m,
                0,
                false,
                fiber_optic,
                fiber_snapped,
                jammer_int,
            );
            let raw = compute_uav_link_quality(&query);
            uav.jammer_intensity = raw.jammer_intensity_01;
            uav.link_q = if raw.signal_tier >= 5 {
                0.0
            } else {
                smooth_link_quality(uav.link_q, raw.link_q, dt)
            };
        } else {
            uav.jammer_intensity = norm_jammer_01;
        }

        // OpticalTerminalLock tracking + immediate smoke/voxel counterplay break.
        let mut target_vel_opt: Option<DVec3> = None;
        if let UavFlightDynamics::FixedWing(fw) = &mut uav.dynamics
            && fw.phase == UavFlightPhase::OpticalTerminalLock
        {
            let broken = match vehicle_targets.get(&uav.optical_lock_vehicle_id).copied() {
                Some((tpos, tvel, knocked_out)) if !knocked_out => {
                    let smoke_blocked = ctx.env_clock.as_deref().map_or_else(
                        || segment_intersects_smoke_clouds(fw.pos, tpos, &ctx.smoke_clouds.0),
                        |clk| clk.smoke_optical_depth(&ctx.smoke_clouds, fw.pos, tpos, false) >= 0.45,
                    );
                    let voxel_blocked =
                        view.as_ref()
                            .zip(ctx.blocks.as_deref())
                            .is_some_and(|(dv, b)| {
                                let d = tpos - fw.pos;
                                let dist = d.length();
                                dist > 1.5
                                    && raycast_voxels(
                                        dv,
                                        b,
                                        Some(&ctx.tick_broken.0),
                                        fw.pos,
                                        d / dist,
                                        dist,
                                    )
                                    .is_some_and(|h| h.dist + 1.5 < dist)
                            });
                    if smoke_blocked || voxel_blocked {
                        true
                    } else {
                        fw.target_pos = tpos;
                        uav.optical_lock_point = Some(tpos);
                        target_vel_opt = Some(tvel);
                        false
                    }
                }
                _ => true,
            };
            if broken {
                uav.optical_lock_vehicle_id = 0;
                uav.optical_lock_point = None;
                fw.clear_optical_lock();
            }
        }

        // Step flight kinematics (FixedWing vs Quad).
        uav.flight_tick = uav.flight_tick.wrapping_add(1);
        let mut step_events_fuel_exhausted = false;
        let mut step_events_ground = false;
        let mut quad_manual_detonate = false;
        match &mut uav.dynamics {
            UavFlightDynamics::FixedWing(fw) => {
                let mut stepped_manual = false;
                if let Some((rem_age, fpv_in)) = uav.last_fpv_input.as_mut() {
                    *rem_age -= dt;
                    if *rem_age <= 0.0
                        || uav.link_q < 0.05
                        || fw.phase == UavFlightPhase::OpticalTerminalLock
                    {
                        uav.last_fpv_input = None;
                    } else if fw.phase == UavFlightPhase::ManualFpvFlight && spec.id == "lancet_3" {
                        let in_copy = *fpv_in;
                        step_manual_lancet_kinematics(fw, spec, &in_copy, ground_y, dt);
                        stepped_manual = true;
                        step_events_ground = fw.pos.y <= ground_y;
                        step_events_fuel_exhausted =
                            fw.remaining_fuel_s <= 0.0 && spec.warhead.is_none();
                    }
                }
                if !stepped_manual {
                    if fw.phase == UavFlightPhase::ManualFpvFlight {
                        fw.phase = UavFlightPhase::LoiterOrbit;
                        fw.phase_time_s = 0.0;
                    }
                    let ev = step_fixed_wing_uav(fw, spec, target_vel_opt, ground_y, dt);
                    step_events_fuel_exhausted = ev.fuel_exhausted && spec.warhead.is_none();
                    step_events_ground = ev.ground_impact;
                }
            }
            UavFlightDynamics::Quad(q) => {
                let fiber_snapped = uav.fiber_track.as_ref().is_some_and(|f| f.snapped);
                let mut link_lost = uav.link_q < 0.05 || fiber_snapped || q.engine_damaged;
                let mut manual_det = false;
                let mut motors_armed = false;
                let (mut mode, mut throttle, mut pitch, mut roll, mut yaw, cam_tilt_deg) =
                    if q.engine_damaged || (uav.rth_latched && q.params.supports_rth) {
                        (QuadFlightMode::FailsafeRthOrHover, 0.0, 0.0, 0.0, 0.0, None)
                    } else if uav.operator_live.is_some() {
                        if let Some((rem_age, fpv_in)) = uav.last_fpv_input.as_mut() {
                            *rem_age -= dt;
                            if *rem_age <= 0.0 || link_lost {
                                uav.last_fpv_input = None;
                                let m = if q.params.supports_hover_hold {
                                    QuadFlightMode::HoverRecon
                                } else {
                                    QuadFlightMode::Stabilized
                                };
                                (m, 0.0, 0.0, 0.0, 0.0, None)
                            } else {
                                manual_det = (fpv_in.flags & FPV_INPUT_FLAG_DETONATE_MANUAL) != 0
                                    && q.warhead_armed
                                    && !q.grounded_idle
                                    && !link_lost;
                                motors_armed = (fpv_in.flags & FPV_INPUT_FLAG_MOTORS_ARMED) != 0;
                                fpv_in.flags &= !FPV_INPUT_FLAG_DETONATE_MANUAL;
                                let req_mode = match QuadFlightMode::from(fpv_in.flight_mode) {
                                    QuadFlightMode::Acro if q.params.supports_acro => {
                                        QuadFlightMode::Acro
                                    }
                                    QuadFlightMode::HoverRecon if q.params.supports_hover_hold => {
                                        QuadFlightMode::HoverRecon
                                    }
                                    _ if q.params.supports_hover_hold => QuadFlightMode::HoverRecon,
                                    _ => QuadFlightMode::Stabilized,
                                };
                                (
                                    req_mode,
                                    fpv_in.throttle,
                                    fpv_in.pitch,
                                    fpv_in.roll,
                                    fpv_in.yaw,
                                    Some(fpv_in.cam_tilt_deg),
                                )
                            }
                        } else {
                            let m = if q.params.supports_hover_hold {
                                QuadFlightMode::HoverRecon
                            } else {
                                QuadFlightMode::Stabilized
                            };
                            (m, 0.0, 0.0, 0.0, 0.0, None)
                        }
                    } else {
                        let detached_mode =
                            resolve_detached_quad_mode(q, &mut uav.rth_latched, &mut link_lost);
                        (detached_mode, 0.0, 0.0, 0.0, 0.0, None)
                    };

                // Tier 2-4 deterministic analog EW link jitter (fiber stays 100% crisp).
                if !q.fiber_optic
                    && !link_lost
                    && uav.link_q < 0.85
                    && uav.operator_live.is_some()
                    && !uav.rth_latched
                {
                    let amp = ((0.85 - uav.link_q) / 0.80).clamp(0.0, 1.0) * 0.24;
                    let phase_f = uav.flight_tick as f32 * 1.37 + uav.uav_id as f32 * 0.71;
                    pitch = (pitch + phase_f.sin() * amp).clamp(-1.0, 1.0);
                    roll = (roll + (phase_f * 1.3).cos() * amp).clamp(-1.0, 1.0);
                    yaw = (yaw + (phase_f * 0.85).sin() * amp * 0.75).clamp(-1.0, 1.0);
                    if mode == QuadFlightMode::Acro {
                        throttle = (throttle + (phase_f * 1.9).cos() * amp * 0.4).clamp(0.0, 1.0);
                    }
                }
                if link_lost && !q.params.supports_rth && !q.grounded_idle {
                    mode = QuadFlightMode::FailsafeRthOrHover;
                }
                if q.params.supports_rth && (uav.rth_latched || link_lost) {
                    let dist_home_xz =
                        DVec3::new(q.home_pos.x - q.pos.x, 0.0, q.home_pos.z - q.pos.z).length();
                    if dist_home_xz < 3.0 {
                        let home_surface_y = raycast_ground_surface_y(
                            DVec3::new(q.home_pos.x, q.home_pos.y + 1.0, q.home_pos.z),
                            view.as_ref(),
                            ctx.blocks.as_deref(),
                            &ctx.tick_broken.0,
                        );
                        q.rth_altitude_target_y = Some(mavic_rth_landing_target_y(home_surface_y));
                    }
                }

                // Capture an anchor vertex when flying closely alongside a solid wall/corner (`<= 2 m` laterally)
                // so smooth-turning trajectories still wrap the tether around obstacle corners.
                if let Some(track) = uav.fiber_track.as_mut()
                    && !track.snapped
                    && let Some(last_arr) = track.nodes.last().copied()
                {
                    let last_node = DVec3::from_array(last_arr.map(f64::from));
                    let incoming = q.prev_pos - last_node;
                    if incoming.length_squared() >= 16.0
                        && has_lateral_solid_voxel(
                            q.prev_pos,
                            view.as_ref(),
                            ctx.blocks.as_deref(),
                            &ctx.tick_broken.0,
                        )
                    {
                        if track.nodes.len() >= MAX_FIBER_NODES - 1 {
                            decimate_fiber_nodes(&mut track.nodes, &mut track.grounded);
                        }
                        track.nodes.push(q.prev_pos.as_vec3().to_array());
                        track.grounded.push(false);
                        uav.fiber_sync_dirty = true;
                    }
                }

                let bend_deg = uav.fiber_track.as_ref().and_then(|t| {
                    compute_fiber_snag_bend_deg(
                        t,
                        q.pos,
                        view.as_ref(),
                        ctx.blocks.as_deref(),
                        &ctx.tick_broken.0,
                    )
                });
                let q_ev = step_quad_uav(
                    q,
                    QuadPilotInput {
                        mode,
                        throttle,
                        pitch,
                        roll,
                        yaw,
                        cam_tilt_deg,
                        link_lost,
                        rth_requested: uav.rth_latched && q.params.supports_rth,
                        manual_detonate: manual_det,
                        motors_armed,
                        fiber_snag_bend_deg: bend_deg,
                    },
                    dt,
                );
                if let Some(track) = uav.fiber_track.as_mut() {
                    track.total_length_m = q.fiber_used_m;
                    track.tension_01 = q.fiber_tension_01;
                    if q_ev.fiber_snapped {
                        track.snapped = true;
                        uav.link_q = 0.0;
                        uav.fiber_sync_dirty = true;
                    }
                    if !track.snapped {
                        let need_push = track.nodes.last().is_none_or(|p| {
                            DVec3::from_array(p.map(f64::from)).distance(q.pos)
                                >= f64::from(FIBER_NODE_STEP_M)
                        });
                        if need_push {
                            if track.nodes.len() >= MAX_FIBER_NODES - 1 {
                                decimate_fiber_nodes(&mut track.nodes, &mut track.grounded);
                            }
                            track.nodes.push(q.pos.as_vec3().to_array());
                            track.grounded.push(false);
                            uav.fiber_sync_dirty = true;
                        }
                        let (draped_moved, _) =
                            step_fiber_node_ground_drape(track, q.pos, dt, |p| {
                                raycast_ground_surface_y_bounded(
                                    p,
                                    FIBER_GROUND_SCAN_MAX_M,
                                    view.as_ref(),
                                    ctx.blocks.as_deref(),
                                    &ctx.tick_broken.0,
                                )
                            });
                        if draped_moved {
                            uav.fiber_sync_dirty = true;
                        }
                    }
                }
                quad_manual_detonate = q_ev.manual_detonate_requested;
                step_events_fuel_exhausted =
                    q_ev.battery_exhausted && !q.engine_damaged && q.pos.y <= ground_y + 0.1;
                step_events_ground = q.pos.y <= ground_y;
            }
        }

        if quad_manual_detonate
            && !uav.payload_id.is_empty()
            && let Some(ord) = catalog.get_ordnance(&uav.payload_id)
        {
            let pos = uav.pos();
            let dir = dir_from_yaw_pitch(uav.yaw_rad(), uav.pitch_rad()).as_vec3();
            let det_speed = (uav.vel().length() as f32).max(40.0);
            let shell = ordnance_to_shell_def(ord, det_speed);
            let prox_hit_veh_id = apply_proximity_vehicle_ordnance_hits(
                uav.uav_id,
                uav.operator_live.or(uav.owner_entity),
                pos,
                &shell,
                ord.blast_radius_m,
                det_speed,
                None,
                &mut ctx.vehicles,
                &ctx.veh_catalog,
                &ctx.seated_players,
                &players,
                &mut med_damage,
                &mut packets,
                &sessions,
            );
            queue_ordnance_detonation(
                uav.uav_id,
                uav.owner_entity,
                uav.team_id,
                ord,
                pos,
                Vec3::Y,
                dir,
                true,
                &mut explosions,
                &mut ctx.frag_bursts,
                ctx.map_atlas.as_deref_mut(),
            );
            despawns.push((
                idx,
                UavDespawnMsg {
                    uav_id: uav.uav_id,
                    reason: DESPAWN_REASON_IMPACT,
                    pos: pos.to_array(),
                    normal: [0.0, 1.0, 0.0],
                    hit_vehicle_id: prox_hit_veh_id,
                    warhead_detonated: true,
                },
                true,
            ));
            continue;
        }

        // Update stabilized gimbal orientation while Puma GroundLock is active, or sync fixed-boresight cameras.
        if let Some(lock_pt) = uav.ground_lock_pos
            && !uav.gimbal_destroyed
        {
            let gp = uav.gimbal_world_pos(spec);
            let (gy, gp_pitch) = yaw_pitch_from_dir(lock_pt - gp);
            uav.gimbal_yaw_rad = gy;
            uav.gimbal_pitch_rad = gp_pitch;
        } else if let Some(optics) = spec.optics.as_ref()
            && optics.gimbal_yaw_bone.is_none()
            && (optics.gimbal_pitch_max_deg - optics.gimbal_pitch_min_deg).abs() <= 1e-2
        {
            let offset = 0.0_f32.clamp(
                optics.gimbal_pitch_min_deg.to_radians(),
                optics.gimbal_pitch_max_deg.to_radians(),
            );
            uav.gimbal_yaw_rad = wrap_angle_rad(uav.yaw_rad());
            uav.gimbal_pitch_rad = (uav.pitch_rad() + offset).clamp(-1.48, 1.48);
        }

        // Swept vehicle / voxel / ground impact resolution.
        if matches!(&uav.dynamics, UavFlightDynamics::Quad(q) if q.grounded_idle) {
            continue;
        }
        let prev = uav.prev_pos();
        let pos = uav.pos();
        let seg = pos - prev;
        let seg_len = seg.length();
        let seg_dir = if seg_len > 1e-6 {
            seg / seg_len
        } else {
            dir_from_yaw_pitch(uav.yaw_rad(), uav.pitch_rad())
        };
        let speed_mps = (uav.vel().length() as f32).max(spec.flight.cruise_speed_mps * 0.5);

        // First check vehicles along segment `[prev, pos + seg_dir * 0.65]` after leaving launcher/operator.
        let is_quad = matches!(uav.dynamics, UavFlightDynamics::Quad(_));
        let total_t = match &uav.dynamics {
            UavFlightDynamics::FixedWing(fw) => fw.total_flight_s,
            UavFlightDynamics::Quad(q) => q.flight_time_s,
        };
        let collision_grace_s = if is_quad { 0.04 } else { 0.15 };
        let ground_grace_s = if is_quad { 0.04 } else { 0.25 };
        let impact_speed_mps = (seg_len as f32 / dt).max(uav.vel().length() as f32);

        let impact_radius_f64: f64 = if is_quad { 0.35 } else { 0.65 };

        let mut hit_vehicle: Option<(Entity, u32, f64, Vec3)> = None;
        if total_t > collision_grace_s {
            let probe_dist = seg_len + impact_radius_f64;
            for (v_ent, v_ro) in ctx.vehicles.iter() {
                if v_ro.chassis.pos.distance_squared(pos) > 256.0 {
                    continue;
                }
                let Some(vspec) = ctx.veh_catalog.get(&v_ro.spec_id) else {
                    continue;
                };
                let bones_opt = ctx.veh_catalog.geo(&v_ro.spec_id).map(|geo| {
                    &*vehicle_bones_cache
                        .entry(v_ent)
                        .or_insert_with(|| compute_vehicle_bones(geo, vspec, v_ro))
                });
                let mut exact_hit = false;
                if let Some(bones) = bones_opt
                    && let Some((t_hit, normal)) =
                        first_vehicle_surface_hit(vspec, bones, prev, seg_dir)
                {
                    let t = f64::from(t_hit);
                    if t <= probe_dist {
                        exact_hit = true;
                        if hit_vehicle.as_ref().is_none_or(|(_, _, bt, _)| t < *bt) {
                            hit_vehicle = Some((v_ent, v_ro.id, t, normal));
                        }
                    }
                }
                if !exact_hit
                    && seg_len > 1e-4
                    && let Some((t, normal)) = sweep_uav_vehicle_obb_fallback(
                        vspec, v_ro, bones_opt, prev, seg_dir, probe_dist, is_quad,
                    )
                    && hit_vehicle.as_ref().is_none_or(|(_, _, bt, _)| t < *bt)
                {
                    hit_vehicle = Some((v_ent, v_ro.id, t, normal));
                }
            }
        }

        // Direct UAV collision against living/downed/dead characters (players & RagdollNpcs),
        // so armed FPVs and loitering munitions detonate right on contact instead of passing through!
        let mut hit_character: Option<(f64, DVec3, Vec3, bool)> = None;
        if total_t > collision_grace_s {
            let char_probe = seg_len + 0.45;
            let uav_extra_r = if is_quad { 0.30 } else { 0.45 };
            for (_, npc) in &ctx.ragdoll_npcs {
                if npc.is_obliterated() {
                    continue;
                }
                let (h, r) = npc.capsule_dimensions();
                let foot = bevy_math::DVec3::new(npc.pos.x, npc.pos.y, npc.pos.z);
                if let Some(t) =
                    ray_segment_capsule_hit(prev, seg_dir, char_probe, foot, h, r + uav_extra_r)
                    && hit_character.as_ref().is_none_or(|(bt, _, _, _)| t < *bt)
                {
                    let raw_hp = prev + seg_dir * t.min(char_probe);
                    // Anchor direct-impact detonation onto the NPC's own unobstructed body axis so
                    // an adjacent curb, doorstep, or doorframe cannot occlude blast splash to the struck NPC.
                    let hp = DVec3::new(
                        npc.pos.x,
                        raw_hp.y.clamp(npc.pos.y + 0.25, npc.pos.y + (h - 0.15).max(0.30)),
                        npc.pos.z,
                    );
                    hit_character = Some((t, hp, (-seg_dir).as_vec3().normalize_or(Vec3::Y), true));
                }
            }
            for (p_ent, _, tf, occ) in &players {
                if occ.is_some()
                    || (uav.owner_entity == Some(p_ent) && total_t < 1.0)
                    || (uav.operator_live == Some(p_ent) && total_t < 1.0)
                    || should_exclude_player_capsule_for_rth(uav, p_ent)
                {
                    continue;
                }
                if let Some(t) = ray_segment_capsule_hit(
                    prev,
                    seg_dir,
                    char_probe,
                    tf.translation,
                    1.8,
                    0.38 + uav_extra_r,
                ) && hit_character.as_ref().is_none_or(|(bt, _, _, _)| t < *bt)
                {
                    let hp = prev + seg_dir * t.min(char_probe);
                    let non_owner =
                        uav.owner_entity != Some(p_ent) && uav.operator_live != Some(p_ent);
                    hit_character = Some((
                        t,
                        hp,
                        (-seg_dir).as_vec3().normalize_or(Vec3::Y),
                        non_owner,
                    ));
                }
            }
        }

        let char_closer_than_veh = hit_character
            .as_ref()
            .is_some_and(|(tc, _, _, _)| hit_vehicle.as_ref().is_none_or(|(_, _, tv, _)| *tc < *tv));
        if char_closer_than_veh && let Some((_, hit_pos, norm, non_owner_char)) = hit_character {
            let (detonated, prox_veh_id) = match &uav.dynamics {
                UavFlightDynamics::FixedWing(_) => {
                    if spec.warhead.is_some() {
                        let prox_id = warhead_to_shell_def(spec).and_then(|shell| {
                            let rad = spec.warhead.as_ref().map_or(1.5, |w| w.blast_radius_m);
                            apply_proximity_vehicle_ordnance_hits(
                                uav.uav_id,
                                uav.operator_live.or(uav.owner_entity),
                                hit_pos,
                                &shell,
                                rad,
                                speed_mps.max(40.0),
                                None,
                                &mut ctx.vehicles,
                                &ctx.veh_catalog,
                                &ctx.seated_players,
                                &players,
                                &mut med_damage,
                                &mut packets,
                                &sessions,
                            )
                        });
                        queue_warhead_detonation(
                            uav,
                            spec,
                            hit_pos,
                            norm,
                            seg_dir.as_vec3(),
                            false,
                            &mut explosions,
                            &mut ctx.frag_bursts,
                            ctx.map_atlas.as_deref_mut(),
                        );
                        (true, prox_id)
                    } else {
                        (false, None)
                    }
                }
                UavFlightDynamics::Quad(q) => {
                    // Exposed FPV front contact-fuze wires trigger reliably even on slow/hovering body hits.
                    let min_spd = 0.10_f32;
                    if let Some(ord) = quad_impact_ordnance(
                        uav,
                        q,
                        &catalog,
                        impact_speed_mps,
                        false,
                        min_spd,
                        non_owner_char,
                    ) {
                        let shell = ordnance_to_shell_def(ord, impact_speed_mps.max(40.0));
                        let prox_id = apply_proximity_vehicle_ordnance_hits(
                            uav.uav_id,
                            uav.operator_live.or(uav.owner_entity),
                            hit_pos,
                            &shell,
                            ord.blast_radius_m,
                            impact_speed_mps.max(40.0),
                            None,
                            &mut ctx.vehicles,
                            &ctx.veh_catalog,
                            &ctx.seated_players,
                            &players,
                            &mut med_damage,
                            &mut packets,
                            &sessions,
                        );
                        queue_ordnance_detonation(
                            uav.uav_id,
                            uav.owner_entity,
                            uav.team_id,
                            ord,
                            hit_pos,
                            norm,
                            seg_dir.as_vec3(),
                            false,
                            &mut explosions,
                            &mut ctx.frag_bursts,
                            ctx.map_atlas.as_deref_mut(),
                        );
                        (true, prox_id)
                    } else {
                        (false, None)
                    }
                }
            };
            despawns.push((
                idx,
                UavDespawnMsg {
                    uav_id: uav.uav_id,
                    reason: if detonated {
                        DESPAWN_REASON_IMPACT
                    } else {
                        DESPAWN_REASON_CRASH
                    },
                    pos: hit_pos.to_array(),
                    normal: norm.to_array(),
                    hit_vehicle_id: prox_veh_id,
                    warhead_detonated: detonated,
                },
                detonated,
            ));
            continue;
        }

        if let Some((v_ent, veh_id, t_hit, norm)) = hit_vehicle {
            let entry_world = prev + seg_dir * t_hit.min(seg_len + impact_radius_f64);
            let mut detonated = false;
            match &uav.dynamics {
                UavFlightDynamics::FixedWing(_) => {
                    if let Some(shell) = warhead_to_shell_def(spec) {
                        detonated = true;
                        let rad = spec.warhead.as_ref().map_or(1.5, |w| w.blast_radius_m);
                        apply_vehicle_ordnance_hit(
                            uav.uav_id,
                            uav.operator_live.or(uav.owner_entity),
                            v_ent,
                            prev,
                            entry_world,
                            seg_dir,
                            norm,
                            speed_mps,
                            &shell,
                            rad,
                            &mut ctx.vehicles,
                            &ctx.veh_catalog,
                            &ctx.seated_players,
                            &players,
                            &mut med_damage,
                            &mut packets,
                            &sessions,
                        );
                        queue_warhead_detonation(
                            uav,
                            spec,
                            entry_world,
                            norm,
                            seg_dir.as_vec3(),
                            false,
                            &mut explosions,
                            &mut ctx.frag_bursts,
                            ctx.map_atlas.as_deref_mut(),
                        );
                    }
                }
                UavFlightDynamics::Quad(q) => {
                    let min_spd = q.params.impact_detonate_min_speed_mps.max(2.0);
                    if let Some(ord) =
                        quad_impact_ordnance(uav, q, &catalog, impact_speed_mps, true, min_spd, false)
                    {
                        detonated = true;
                        let shell = ordnance_to_shell_def(ord, impact_speed_mps.max(40.0));
                        apply_vehicle_ordnance_hit(
                            uav.uav_id,
                            uav.operator_live.or(uav.owner_entity),
                            v_ent,
                            prev,
                            entry_world,
                            seg_dir,
                            norm,
                            impact_speed_mps.max(40.0),
                            &shell,
                            ord.blast_radius_m,
                            &mut ctx.vehicles,
                            &ctx.veh_catalog,
                            &ctx.seated_players,
                            &players,
                            &mut med_damage,
                            &mut packets,
                            &sessions,
                        );
                        queue_ordnance_detonation(
                            uav.uav_id,
                            uav.owner_entity,
                            uav.team_id,
                            ord,
                            entry_world,
                            norm,
                            seg_dir.as_vec3(),
                            false,
                            &mut explosions,
                            &mut ctx.frag_bursts,
                            ctx.map_atlas.as_deref_mut(),
                        );
                    }
                }
            }
            despawns.push((
                idx,
                UavDespawnMsg {
                    uav_id: uav.uav_id,
                    reason: if detonated {
                        DESPAWN_REASON_IMPACT
                    } else {
                        DESPAWN_REASON_CRASH
                    },
                    pos: entry_world.to_array(),
                    normal: norm.to_array(),
                    hit_vehicle_id: Some(veh_id),
                    warhead_detonated: detonated,
                },
                detonated,
            ));
            continue;
        }

        // Voxel or ground collision (inflated multi-probe sweep for reliable first-hit impact).
        let voxel_hit = if total_t > collision_grace_s
            && seg_len > 1e-6
            && let (Some(dv), Some(blocks_ref)) = (view.as_ref(), ctx.blocks.as_deref())
        {
            sweep_uav_voxel_impact(
                dv,
                blocks_ref,
                &ctx.tick_broken.0,
                prev,
                pos,
                seg_dir,
                seg_len,
                is_quad,
            )
        } else {
            None
        };
        let camera_touchdown = should_camera_touchdown(uav, impact_speed_mps);
        if let Some(vhit) = voxel_hit {
            if camera_touchdown
                && vhit.normal.y > 0.65
                && let UavFlightDynamics::Quad(q) = &mut uav.dynamics
                && !q.engine_damaged
                && q.remaining_battery_s > 0.0
            {
                park_camera(q, vhit.pos);
                continue;
            }
            if let UavFlightDynamics::Quad(q) = &mut uav.dynamics
                && q.params.supports_hover_hold
                && !q.engine_damaged
                && vhit.normal.y > 0.65
                && q.remaining_battery_s > 0.0
                && impact_speed_mps <= 7.5
            {
                q.pos = DVec3::new(vhit.pos.x, vhit.pos.y + 0.04, vhit.pos.z);
                q.vel = DVec3::ZERO;
                q.rotor_rpm = q.params.rpm_cruise * 0.4;
                continue;
            }
            let (detonated, prox_veh_id) = match &uav.dynamics {
                UavFlightDynamics::FixedWing(_) => {
                    if spec.warhead.is_some() {
                        let prox_id = warhead_to_shell_def(spec).and_then(|shell| {
                            let rad = spec.warhead.as_ref().map_or(1.5, |w| w.blast_radius_m);
                            apply_proximity_vehicle_ordnance_hits(
                                uav.uav_id,
                                uav.operator_live.or(uav.owner_entity),
                                vhit.pos,
                                &shell,
                                rad,
                                speed_mps.max(40.0),
                                None,
                                &mut ctx.vehicles,
                                &ctx.veh_catalog,
                                &ctx.seated_players,
                                &players,
                                &mut med_damage,
                                &mut packets,
                                &sessions,
                            )
                        });
                        queue_warhead_detonation(
                            uav,
                            spec,
                            vhit.pos,
                            vhit.normal,
                            seg_dir.as_vec3(),
                            false,
                            &mut explosions,
                            &mut ctx.frag_bursts,
                            ctx.map_atlas.as_deref_mut(),
                        );
                        (true, prox_id)
                    } else {
                        (false, None)
                    }
                }
                UavFlightDynamics::Quad(q) => {
                    let min_spd = q.params.impact_detonate_min_speed_mps.max(2.0);
                    if let Some(ord) =
                        quad_impact_ordnance(uav, q, &catalog, impact_speed_mps, true, min_spd, false)
                    {
                        let shell = ordnance_to_shell_def(ord, impact_speed_mps.max(40.0));
                        let prox_id = apply_proximity_vehicle_ordnance_hits(
                            uav.uav_id,
                            uav.operator_live.or(uav.owner_entity),
                            vhit.pos,
                            &shell,
                            ord.blast_radius_m,
                            impact_speed_mps.max(40.0),
                            None,
                            &mut ctx.vehicles,
                            &ctx.veh_catalog,
                            &ctx.seated_players,
                            &players,
                            &mut med_damage,
                            &mut packets,
                            &sessions,
                        );
                        queue_ordnance_detonation(
                            uav.uav_id,
                            uav.owner_entity,
                            uav.team_id,
                            ord,
                            vhit.pos,
                            vhit.normal,
                            seg_dir.as_vec3(),
                            false,
                            &mut explosions,
                            &mut ctx.frag_bursts,
                            ctx.map_atlas.as_deref_mut(),
                        );
                        (true, prox_id)
                    } else {
                        (false, None)
                    }
                }
            };
            let reason = if !detonated || uav.phase() == UavFlightPhase::BurningSpiral {
                DESPAWN_REASON_CRASH
            } else {
                DESPAWN_REASON_IMPACT
            };
            despawns.push((
                idx,
                UavDespawnMsg {
                    uav_id: uav.uav_id,
                    reason,
                    pos: vhit.pos.to_array(),
                    normal: vhit.normal.to_array(),
                    hit_vehicle_id: prox_veh_id,
                    warhead_detonated: detonated,
                },
                detonated,
            ));
            continue;
        }

        if (total_t > ground_grace_s && (step_events_ground || pos.y <= ground_y + 0.05))
            || step_events_fuel_exhausted
        {
            if camera_touchdown
                && !step_events_fuel_exhausted
                && let UavFlightDynamics::Quad(q) = &mut uav.dynamics
                && !q.engine_damaged
                && q.remaining_battery_s > 0.0
            {
                park_camera(q, DVec3::new(pos.x, ground_y, pos.z));
                continue;
            }
            if let UavFlightDynamics::Quad(q) = &mut uav.dynamics
                && q.params.supports_hover_hold
                && !q.engine_damaged
                && !step_events_fuel_exhausted
                && impact_speed_mps <= 7.5
            {
                q.pos.y = ground_y + 0.04;
                q.vel = DVec3::ZERO;
                q.rotor_rpm = q.params.rpm_cruise * 0.4;
                continue;
            }
            let impact_pos = DVec3::new(pos.x, pos.y.max(ground_y), pos.z);
            let (detonated, prox_veh_id) = match &uav.dynamics {
                UavFlightDynamics::FixedWing(_) => {
                    if !step_events_fuel_exhausted && spec.warhead.is_some() {
                        let prox_id = warhead_to_shell_def(spec).and_then(|shell| {
                            let rad = spec.warhead.as_ref().map_or(1.5, |w| w.blast_radius_m);
                            apply_proximity_vehicle_ordnance_hits(
                                uav.uav_id,
                                uav.operator_live.or(uav.owner_entity),
                                impact_pos,
                                &shell,
                                rad,
                                speed_mps.max(40.0),
                                None,
                                &mut ctx.vehicles,
                                &ctx.veh_catalog,
                                &ctx.seated_players,
                                &players,
                                &mut med_damage,
                                &mut packets,
                                &sessions,
                            )
                        });
                        queue_warhead_detonation(
                            uav,
                            spec,
                            impact_pos,
                            Vec3::Y,
                            seg_dir.as_vec3(),
                            false,
                            &mut explosions,
                            &mut ctx.frag_bursts,
                            ctx.map_atlas.as_deref_mut(),
                        );
                        (true, prox_id)
                    } else {
                        (false, None)
                    }
                }
                UavFlightDynamics::Quad(q) => {
                    let min_spd = q.params.impact_detonate_min_speed_mps.max(2.0);
                    let ground_hit = step_events_ground || pos.y <= ground_y + 0.15;
                    let eff_speed = if step_events_fuel_exhausted && ground_hit {
                        impact_speed_mps.max(min_spd)
                    } else {
                        impact_speed_mps
                    };
                    if let Some(ord) =
                        quad_impact_ordnance(uav, q, &catalog, eff_speed, ground_hit, min_spd, false)
                    {
                        let shell = ordnance_to_shell_def(ord, impact_speed_mps.max(40.0));
                        let prox_id = apply_proximity_vehicle_ordnance_hits(
                            uav.uav_id,
                            uav.operator_live.or(uav.owner_entity),
                            impact_pos,
                            &shell,
                            ord.blast_radius_m,
                            impact_speed_mps.max(40.0),
                            None,
                            &mut ctx.vehicles,
                            &ctx.veh_catalog,
                            &ctx.seated_players,
                            &players,
                            &mut med_damage,
                            &mut packets,
                            &sessions,
                        );
                        queue_ordnance_detonation(
                            uav.uav_id,
                            uav.owner_entity,
                            uav.team_id,
                            ord,
                            impact_pos,
                            Vec3::Y,
                            seg_dir.as_vec3(),
                            false,
                            &mut explosions,
                            &mut ctx.frag_bursts,
                            ctx.map_atlas.as_deref_mut(),
                        );
                        (true, prox_id)
                    } else {
                        (false, None)
                    }
                }
            };
            let reason = if detonated {
                if uav.phase() == UavFlightPhase::BurningSpiral
                    && matches!(&uav.dynamics, UavFlightDynamics::FixedWing(_))
                {
                    DESPAWN_REASON_CRASH
                } else {
                    DESPAWN_REASON_IMPACT
                }
            } else if step_events_fuel_exhausted {
                DESPAWN_REASON_FUEL_EXHAUSTED
            } else {
                DESPAWN_REASON_CRASH
            };
            despawns.push((
                idx,
                UavDespawnMsg {
                    uav_id: uav.uav_id,
                    reason,
                    pos: impact_pos.to_array(),
                    normal: [0.0, 1.0, 0.0],
                    hit_vehicle_id: prox_veh_id,
                    warhead_detonated: detonated,
                },
                detonated,
            ));
        }
    }

    despawns.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (idx, msg, _) in despawns {
        registry.active_uavs.swap_remove(idx);
        broadcast_sector0(
            &mut packets,
            sessions.iter().copied(),
            &ServerMessage::UavDespawn(msg),
        );
    }

    // 2b) 4 Hz recon drone auto-spotting underneath airborne `rq20_puma` and `mavic_3t`.
    if let Some(intel) = ctx.intel.as_deref_mut()
        && intel.server_tick().is_multiple_of(5)
    {
        for uav in &registry.active_uavs {
            if !can_uav_auto_spot(uav) {
                continue;
            }
            let is_puma = uav.spec_id == ITEM_ID_RQ20_PUMA;
            let uav_pos = uav.pos();
            if !uav_pos.is_finite() {
                continue;
            }
            let surf_y = raycast_ground_surface_y_bounded(
                uav_pos,
                TELEMETRY_AGL_SCAN_MAX_M,
                view.as_ref(),
                ctx.blocks.as_deref(),
                &ctx.tick_broken.0,
            );
            let agl = (uav_pos.y - surf_y).max(0.0);
            let scan_radius_m = if is_puma {
                (agl * 1.6).clamp(110.0, 190.0)
            } else {
                (agl * 1.4).clamp(65.0, 120.0)
            };
            let scan_radius_sq = scan_radius_m * scan_radius_m;

            for (_, v) in ctx.vehicles.iter() {
                if v.damage.knocked_out || v.team_id == TEAM_NEUTRAL || !v.chassis.pos.is_finite() {
                    continue;
                }
                // Exclude only crewed allies so proving-ground unoccupied targets are spotted too.
                if v.team_id == uav.team_id && !v.seats.is_empty() {
                    continue;
                }
                if v.chassis.pos.y > uav_pos.y + 15.0 {
                    continue;
                }
                let dx = v.chassis.pos.x - uav_pos.x;
                let dz = v.chassis.pos.z - uav_pos.z;
                if dx * dx + dz * dz > scan_radius_sq {
                    continue;
                }
                let sight_pos = v.chassis.pos + DVec3::Y * 1.4;
                if ctx.env_clock.as_deref().map_or_else(
                    || segment_intersects_smoke_clouds(uav_pos, sight_pos, &ctx.smoke_clouds.0),
                    |clk| clk.smoke_optical_depth(&ctx.smoke_clouds, uav_pos, sight_pos, false) >= 0.45,
                ) {
                    continue;
                }
                if let (Some(dv), Some(b_ref)) = (view.as_ref(), ctx.blocks.as_deref())
                    && count_occluding_voxels(dv, b_ref, &ctx.tick_broken.0, uav_pos, sight_pos, 1)
                        > 0
                {
                    continue;
                }
                intel.record_recon_auto_spot(
                    uav.team_id,
                    v.id,
                    v.chassis.pos + DVec3::Y * 1.2,
                    6.0,
                );
            }
        }
    }

    if let Ok(mut loading) = ctx.column_loading.get_mut(*ctx.dimension) {
        ticket_tracker.sync_uavs(
            registry.active_uavs.iter().map(|u| (u.uav_id, u.pos())),
            &mut loading,
        );
    }

    // 3) Step dropped aerial munitions (`vog_17_drop`, `hedp_drop_mun`, `m67`, `f1`).
    let mut d_idx = 0_usize;
    while d_idx < drops.0.len() {
        let Some(ord) = catalog.get_ordnance(&drops.0[d_idx].ordnance_id) else {
            drops.0.swap_remove(d_idx);
            continue;
        };
        let is_timed = ord.fuze_time_s.is_some();
        let drag_k = ord.drag_coeff.max(0.0);
        let vel0 = drops.0[d_idx].vel;
        let speed0 = vel0.length();
        let accel = -drag_k * speed0 * vel0 + Vec3::new(0.0, -DROP_GRAVITY_MPS2, 0.0);
        let avg_vel = vel0 + accel * (0.5 * dt);
        let step_v = avg_vel * dt;
        let prev = drops.0[d_idx].pos;
        let seg_len = f64::from(step_v.length());
        let seg_dir = if seg_len > 1e-6 {
            step_v.as_dvec3() / seg_len
        } else {
            DVec3::NEG_Y
        };
        let radius = if is_timed { GRENADE_RADIUS_M } else { 0.06 };
        let probe_dist = seg_len + radius;

        let mut hit_veh: Option<(Entity, u32, f64, Vec3)> = None;
        for (v_ent, v_ro) in ctx.vehicles.iter() {
            if v_ro.chassis.pos.distance_squared(prev) > 144.0 {
                continue;
            }
            let Some(vspec) = ctx.veh_catalog.get(&v_ro.spec_id) else {
                continue;
            };
            let bones_opt = ctx.veh_catalog.geo(&v_ro.spec_id).map(|geo| {
                &*vehicle_bones_cache
                    .entry(v_ent)
                    .or_insert_with(|| compute_vehicle_bones(geo, vspec, v_ro))
            });
            let mut exact_hit = false;
            if let Some(bones) = bones_opt
                && let Some((t_hit, normal)) =
                    first_vehicle_surface_hit(vspec, bones, prev, seg_dir)
            {
                let t = f64::from(t_hit);
                if t <= probe_dist {
                    exact_hit = true;
                    if hit_veh.as_ref().is_none_or(|(_, _, bt, _)| t < *bt) {
                        hit_veh = Some((v_ent, v_ro.id, t, normal));
                    }
                }
            }
            if !exact_hit
                && seg_len > 1e-4
                && let Some((t, normal)) = sweep_uav_vehicle_obb_fallback(
                    vspec, v_ro, bones_opt, prev, seg_dir, probe_dist, true,
                )
                && hit_veh.as_ref().is_none_or(|(_, _, bt, _)| t < *bt)
            {
                hit_veh = Some((v_ent, v_ro.id, t, normal));
            }
        }

        let voxel_hit = if let (Some(dv), Some(b_ref)) = (view.as_ref(), ctx.blocks.as_deref()) {
            raycast_voxels(
                dv,
                b_ref,
                Some(&ctx.tick_broken.0),
                prev,
                seg_dir,
                probe_dist,
            )
            .map(|h| (h.dist, h.pos, h.normal.normalize_or(Vec3::Y)))
        } else {
            None
        };

        let mut best_surface: Option<(f64, DVec3, Vec3, Option<Entity>)> = None;
        if let Some((v_ent, _, t, n)) = hit_veh {
            let hp = prev + seg_dir * t.min(seg_len);
            best_surface = Some((t, hp, n, Some(v_ent)));
        }
        if !is_timed {
            for (_, npc) in &ctx.ragdoll_npcs {
                if npc.is_obliterated() {
                    continue;
                }
                let (h, r) = npc.capsule_dimensions();
                let foot = bevy_math::DVec3::new(npc.pos.x, npc.pos.y, npc.pos.z);
                if let Some(t) =
                    ray_segment_capsule_hit(prev, seg_dir, probe_dist, foot, h, r + radius + 0.12)
                    && best_surface.as_ref().is_none_or(|(bt, _, _, _)| t < *bt)
                {
                    let hp = prev + seg_dir * t.min(seg_len);
                    best_surface = Some((t, hp, Vec3::Y, None));
                }
            }
            for (_, _, tf, occ) in &players {
                if occ.is_some() {
                    continue;
                }
                if let Some(t) = ray_segment_capsule_hit(
                    prev,
                    seg_dir,
                    probe_dist,
                    tf.translation,
                    1.8,
                    0.38 + radius + 0.12,
                ) && best_surface.as_ref().is_none_or(|(bt, _, _, _)| t < *bt)
                {
                    let hp = prev + seg_dir * t.min(seg_len);
                    best_surface = Some((t, hp, Vec3::Y, None));
                }
            }
        }
        if let Some((t, hp, n)) = voxel_hit
            && best_surface.as_ref().is_none_or(|(bt, _, _, _)| t < *bt)
        {
            best_surface = Some((t, hp, n, None));
        }
        let next_pos_raw = prev + step_v.as_dvec3();
        if best_surface.is_none()
            && next_pos_raw.y <= ground_y + radius
            && view
                .as_ref()
                .is_none_or(|dv| !is_pos_chunk_loaded(dv, next_pos_raw))
        {
            let t_g = if step_v.y < -1e-4 {
                ((ground_y + radius - prev.y) / f64::from(step_v.y) * seg_len).clamp(0.0, seg_len)
            } else {
                0.0
            };
            let hp = DVec3::new(
                prev.x + seg_dir.x * t_g,
                ground_y + radius,
                prev.z + seg_dir.z * t_g,
            );
            best_surface = Some((t_g, hp, Vec3::Y, None));
        }

        if is_timed {
            if let Some((hit_dist, _, norm, _)) = best_surface {
                let travel = (hit_dist - radius).max(0.0);
                let frac = if seg_len > 1e-6 {
                    (travel / seg_len).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                };
                drops.0[d_idx].pos = prev + seg_dir * travel + norm.as_dvec3() * 0.002;
                drops.0[d_idx].vel += accel * (dt * frac);
                let v_n = drops.0[d_idx].vel.dot(norm);
                if v_n < 0.0 {
                    let v_t = drops.0[d_idx].vel - norm * v_n;
                    drops.0[d_idx].vel = v_t * 0.55 - norm * (GRENADE_RESTITUTION * v_n);
                }
            } else {
                drops.0[d_idx].pos = next_pos_raw;
                drops.0[d_idx].vel += accel * dt;
            }
            drops.0[d_idx].remaining_fuze_s -= dt;
            if drops.0[d_idx].remaining_fuze_s <= 1e-4 {
                let d = drops.0.swap_remove(d_idx);
                let airborne = view.as_ref().zip(ctx.blocks.as_deref()).map_or(
                    d.pos.y - ground_y > 0.35,
                    |(dv, b)| {
                        raycast_voxels(dv, b, Some(&ctx.tick_broken.0), d.pos, DVec3::NEG_Y, 0.35)
                            .is_none()
                    },
                );
                let event_kind = if airborne {
                    DROP_EVENT_AIRBURST_DETONATE
                } else {
                    DROP_EVENT_IMPACT_DETONATE
                };
                broadcast_sector0(
                    &mut packets,
                    sessions.iter().copied(),
                    &ServerMessage::UavDropProjectile(UavDropProjectileMsg {
                        drop_id: d.drop_id,
                        source_uav_id: d.source_uav_id,
                        ordnance_id: d.ordnance_id.clone(),
                        event_kind,
                        pos: d.pos.to_array(),
                        vel: d.vel.to_array(),
                        remaining_fuze_s: 0.0,
                    }),
                );
                let shell = ordnance_to_shell_def(ord, 40.0);
                apply_proximity_vehicle_ordnance_hits(
                    d.drop_id,
                    d.owner_entity,
                    d.pos,
                    &shell,
                    ord.blast_radius_m,
                    40.0,
                    None,
                    &mut ctx.vehicles,
                    &ctx.veh_catalog,
                    &ctx.seated_players,
                    &players,
                    &mut med_damage,
                    &mut packets,
                    &sessions,
                );
                queue_ordnance_detonation(
                    d.drop_id,
                    d.owner_entity,
                    d.team_id,
                    ord,
                    d.pos,
                    Vec3::Y,
                    Vec3::NEG_Y,
                    airborne,
                    &mut explosions,
                    &mut ctx.frag_bursts,
                    ctx.map_atlas.as_deref_mut(),
                );
                continue;
            }
        } else if let Some((_, hit_pos, norm, veh_ent_opt)) = best_surface {
            let d = drops.0.swap_remove(d_idx);
            let impact_spd = (d.vel + accel * dt).length().max(15.0);
            let shell = ordnance_to_shell_def(ord, impact_spd.max(40.0));
            let direct_resolved = if let Some(v_ent) = veh_ent_opt {
                apply_vehicle_ordnance_hit(
                    d.drop_id,
                    d.owner_entity,
                    v_ent,
                    prev,
                    hit_pos,
                    seg_dir,
                    norm,
                    impact_spd,
                    &shell,
                    ord.blast_radius_m,
                    &mut ctx.vehicles,
                    &ctx.veh_catalog,
                    &ctx.seated_players,
                    &players,
                    &mut med_damage,
                    &mut packets,
                    &sessions,
                )
            } else {
                false
            };
            if !direct_resolved {
                apply_proximity_vehicle_ordnance_hits(
                    d.drop_id,
                    d.owner_entity,
                    hit_pos,
                    &shell,
                    ord.blast_radius_m,
                    impact_spd.max(40.0),
                    None,
                    &mut ctx.vehicles,
                    &ctx.veh_catalog,
                    &ctx.seated_players,
                    &players,
                    &mut med_damage,
                    &mut packets,
                    &sessions,
                );
            }
            queue_ordnance_detonation(
                d.drop_id,
                d.owner_entity,
                d.team_id,
                ord,
                hit_pos,
                norm,
                seg_dir.as_vec3(),
                false,
                &mut explosions,
                &mut ctx.frag_bursts,
                ctx.map_atlas.as_deref_mut(),
            );
            broadcast_sector0(
                &mut packets,
                sessions.iter().copied(),
                &ServerMessage::UavDropProjectile(UavDropProjectileMsg {
                    drop_id: d.drop_id,
                    source_uav_id: d.source_uav_id,
                    ordnance_id: d.ordnance_id.clone(),
                    event_kind: DROP_EVENT_IMPACT_DETONATE,
                    pos: hit_pos.to_array(),
                    vel: d.vel.to_array(),
                    remaining_fuze_s: 0.0,
                }),
            );
            continue;
        } else {
            drops.0[d_idx].pos = next_pos_raw;
            drops.0[d_idx].vel += accel * dt;
        }
        d_idx += 1;
    }

    let _ = &ctx.vehicle_index;
}

fn step_manual_lancet_kinematics(
    fw: &mut FixedWingUavState,
    spec: &UavSpec,
    input: &FpvControlInputMsg,
    ground_y_m: f64,
    dt_s: f32,
) {
    fw.prev_pos = fw.pos;
    fw.remaining_fuel_s = (fw.remaining_fuel_s - dt_s).max(0.0);
    if fw.remaining_fuel_s <= 0.0 {
        fw.trigger_burning_spiral(false, false, true);
        return;
    }
    let speed = (fw.vel.length() as f32).max(spec.flight.loiter_speed_mps.max(20.0));
    let yaw_in = finite_f32(input.yaw, 0.0).clamp(-1.0, 1.0);
    let pitch_in = finite_f32(input.pitch, 0.0).clamp(-1.0, 1.0);
    let roll_in = finite_f32(input.roll, 0.0).clamp(-1.0, 1.0);
    let yaw_rate = -yaw_in * 1.15 - roll_in * 0.65;
    let pitch_rate = pitch_in * 1.05;
    fw.yaw_rad = wrap_angle_rad(fw.yaw_rad + yaw_rate * dt_s);
    fw.pitch_rad = (fw.pitch_rad + pitch_rate * dt_s).clamp(-1.25, 0.85);
    fw.roll_rad = (yaw_rate * 0.45).clamp(-0.95, 0.95);

    let thr = finite_f32(input.throttle, 0.7).clamp(0.4, 1.0);
    let rpm_cruise = spec.model.propeller_rpm_cruise.max(1.0);
    let rpm_dive = spec.model.propeller_rpm_dive.max(rpm_cruise);
    let dive_boost = (rpm_dive / rpm_cruise).powi(2).max(1.50);
    let dive_factor = (-fw.pitch_rad.sin() / std::f32::consts::FRAC_1_SQRT_2).clamp(0.0, 1.0);
    let power_blend = dive_factor.max(((thr - 0.7) / 0.3).clamp(0.0, 1.0));
    let thrust_scale = 1.0 + (dive_boost - 1.0) * power_blend;
    fw.prop_rpm = rpm_cruise + (rpm_dive - rpm_cruise) * thr.max(dive_factor);

    let elevon_max = spec.model.elevon_max_deg.max(15.0).to_radians();
    let e_pitch = pitch_in * elevon_max * 0.80;
    let e_roll = (roll_in * 0.70 + yaw_in * 0.30) * elevon_max * 0.60;
    fw.elevon_left_rad = (e_pitch + e_roll).clamp(-elevon_max, elevon_max);
    fw.elevon_right_rad = (e_pitch - e_roll).clamp(-elevon_max, elevon_max);

    let max_spd = spec
        .flight
        .dive_speed_max_mps
        .max(spec.flight.cruise_speed_mps);
    let g_along = -9.81 * fw.pitch_rad.sin();
    let thrust = spec.flight.thrust_accel_mps2.max(4.5) * (0.4 + 0.6 * thr) * thrust_scale;
    let dive_sin = spec
        .flight
        .dive_angle_default_deg
        .max(48.0)
        .to_radians()
        .sin()
        .max(0.5);
    let eq_kd = (spec.flight.thrust_accel_mps2.max(4.0) * dive_boost + 9.81 * dive_sin)
        / (max_spd * max_spd);
    let base_kd = spec.flight.drag_coeff_inv_m.max(0.001);
    let drag_k = base_kd + (base_kd.min(eq_kd) - base_kd) * dive_factor;
    let drag = drag_k * speed * speed;
    let next_speed = (speed + (thrust + g_along - drag) * dt_s).clamp(15.0, max_spd);
    fw.vel = dir_from_yaw_pitch(fw.yaw_rad, fw.pitch_rad) * f64::from(next_speed);
    fw.pos += fw.vel * f64::from(dt_s);
    fw.phase_time_s += dt_s;
    fw.total_flight_s += dt_s;
    let _ = ground_y_m;
}

#[derive(SystemParam)]
struct UavPostSyncContext<'w, 's> {
    dimension: Single<'w, 's, Entity, With<Dimension>>,
    world_view: WorldView<'w, 's>,
    column_loading: Query<'w, 's, &'static mut ColumnLoading>,
    blocks: Option<Res<'w, Blocks>>,
    tick_broken: Res<'w, TickBrokenBlocks>,
    catalog: Res<'w, UavCatalog>,
    veh_catalog: Res<'w, VehicleCatalog>,
    vehicles: Query<'w, 's, &'static Vehicle>,
    custom_data: Query<'w, 's, &'static CustomData>,
    hands: Option<Res<'w, PlayerGrenadeHands>>,
    intel: Option<Res<'w, TacticalIntelState>>,
    view_distances: Query<'w, 's, &'static PlayerViewDistance, With<Player>>,
}

#[allow(clippy::too_many_arguments)]
fn uav_post_tick_sync(
    mut sync_ctx: UavPostSyncContext<'_, '_>,
    mut registry: ResMut<UavRegistry>,
    mut ticket_tracker: ResMut<UavChunkTicketTracker>,
    mut prev_hps: ResMut<PlayerPrevHpSnapshot>,
    mut telemetry_timer: ResMut<TelemetryCadenceTimer>,
    mut fallback_tick: Local<u32>,
    players: UavPlayerQuery<'_, '_>,
    mut med_dmg_reader: MessageReader<PlayerMedicalDamageEvent>,
    mut blast_reader: MessageReader<BlastWaveNotification>,
    mut explosion_reader: MessageReader<ExplosionRequest>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    let view = sync_ctx.world_view.get(*sync_ctx.dimension);
    let blocks = &sync_ctx.blocks;
    let tick_broken = &sync_ctx.tick_broken;
    let catalog = &sync_ctx.catalog;
    let veh_catalog = &sync_ctx.veh_catalog;
    let vehicles = &sync_ctx.vehicles;
    let custom_data = &sync_ctx.custom_data;
    let hands = &sync_ctx.hands;
    *fallback_tick = fallback_tick.wrapping_add(1);
    let server_tick = sync_ctx
        .intel
        .as_deref()
        .map_or(*fallback_tick, TacticalIntelState::server_tick);
    let sessions: Vec<PlayerSession> = players
        .iter()
        .map(|(_, o, _, _, _, _, _, _, _, _)| o.0)
        .collect();

    // Track all players who received medical damage this tick (event OR HP delta).
    let mut damaged_players: HashSet<Entity> = med_dmg_reader
        .read()
        .filter(|e| e.damage > 0.0)
        .map(|e| e.player)
        .collect();
    let blasts: Vec<BlastWaveNotification> = blast_reader.read().copied().collect();
    let cut_explosions: Vec<(DVec3, f64)> = explosion_reader
        .read()
        .filter(|r| {
            r.blast_power.is_finite()
                && r.blast_power >= FIBER_TRACK_CUT_BLAST_MIN_POWER
                && r.center.is_finite()
        })
        .map(|r| {
            let rad = if r.blast_radius_m.is_finite() && r.blast_radius_m > 0.0 {
                r.blast_radius_m
            } else {
                sector0_ballistics::explosion_blast_max_radius_m(r.blast_power)
            };
            (r.center, f64::from(rad))
        })
        .collect();

    // Check fiber-optic tethers against blasts (`blast_power >= 2.0`) and moving vehicle tracks/hulls (`Review Focus #4`).
    let mut moving_tracks: Vec<(DVec3, DVec3, f32, f64, f64)> = Vec::new();
    let mut current_vehicle_ids: HashSet<u32> = HashSet::new();
    for v in vehicles {
        current_vehicle_ids.insert(v.id);
        let prev_v = registry
            .prev_vehicle_poses
            .get(&v.id)
            .copied()
            .unwrap_or(v.chassis.pos);
        if (v.chassis.vel.length() >= 0.45 || prev_v.distance(v.chassis.pos) >= 0.06)
            && let Some(vspec) = veh_catalog.get(&v.spec_id)
        {
            let (hw, hl) = vehicle_track_half_extents(vspec);
            moving_tracks.push((prev_v, v.chassis.pos, v.chassis.yaw_rad, hw, hl));
        }
    }
    if !cut_explosions.is_empty() || !moving_tracks.is_empty() {
        for uav in &mut registry.active_uavs {
            let uav_pos = uav.pos();
            let Some(track) = uav.fiber_track.as_mut() else {
                continue;
            };
            if track.snapped || track.nodes.is_empty() {
                continue;
            }
            let mut cut_now = false;
            for idx in 0..track.nodes.len() {
                let a = DVec3::from_array(track.nodes[idx].map(f64::from));
                let b = if idx + 1 < track.nodes.len() {
                    DVec3::from_array(track.nodes[idx + 1].map(f64::from))
                } else {
                    uav_pos
                };
                if !cut_now
                    && cut_explosions
                        .iter()
                        .any(|&(c, r)| point_to_segment_dist_sq(c, a, b) <= r * r)
                {
                    cut_now = true;
                }
                if !cut_now
                    && moving_tracks.iter().any(|&(prev_v, cur_v, yaw, hw, hl)| {
                        segment_touches_vehicle_track_at_crossing(a, b, cur_v, yaw, hw, hl)
                            || segment_touches_vehicle_track_at_crossing(a, b, prev_v, yaw, hw, hl)
                    })
                {
                    cut_now = true;
                }
                if cut_now {
                    break;
                }
            }
            if cut_now {
                track.snapped = true;
                track.tension_01 = 1.0;
                uav.link_q = 0.0;
                uav.fiber_sync_dirty = true;
                if let UavFlightDynamics::Quad(q) = &mut uav.dynamics {
                    q.cut_fiber_externally();
                }
            }
        }
    }
    registry
        .prev_vehicle_poses
        .retain(|id, _| current_vehicle_ids.contains(id));
    for v in vehicles {
        registry.prev_vehicle_poses.insert(v.id, v.chassis.pos);
    }

    let mut online_map: HashMap<Entity, (PlayerSession, DVec3, bool, bool, bool, bool)> =
        HashMap::new();
    let mut alive_entities: HashSet<Entity> = HashSet::new();
    for (pe, owner, tf, occ, med, _, _, gm, has_marker, has_strat) in &players {
        alive_entities.insert(pe);
        let cur_hp: f32 = med.map_or(0.0, |m| m.0.zones.iter().map(|z| z.hp).sum());
        // Acute non-event trauma (fall >= 16 HP, blacked-leg sprint >= 2.5 HP) detaches camera;
        // passive bleed/starvation trickle (<= ~0.13 HP/tick) must not lock injured pilots out of camera.
        if let Some(prev) = prev_hps.0.insert(pe, cur_hp)
            && cur_hp + 1.0 <= prev
        {
            damaged_players.insert(pe);
        }
        let not_alive =
            med.is_some_and(|m| m.0.life_state != LifeState::Alive) || is_spectator(gm);
        let enclosed_seat = occ.is_some_and(|o| {
            vehicles
                .get(o.vehicle_entity)
                .ok()
                .and_then(|v| veh_catalog.get(&v.spec_id))
                .and_then(|vs| vs.seats.iter().find(|s| s.id == o.seat_id))
                .is_none_or(|s| s.is_enclosed)
        });
        online_map.insert(
            pe,
            (
                owner.0,
                player_body_pos(tf),
                occ.is_some(),
                not_alive,
                has_marker.is_some(),
                has_strat.is_some(),
            ),
        );
        let _ = enclosed_seat;
    }
    prev_hps.0.retain(|e, _| alive_entities.contains(e));

    // Check Review Focus #1 forced exit on every player currently attached to a live camera.
    let mut any_detached = false;
    let active_camera_players: Vec<(Entity, u32)> = registry
        .live_cameras
        .iter()
        .map(|(&e, &id)| (e, id))
        .collect();
    for (player, cam_uav_id) in active_camera_players {
        let Some(&(sess, pos, seated, not_alive, has_marker, has_strat)) = online_map.get(&player) else {
            // Player disconnected.
            registry.detach_operator_camera(player, false);
            any_detached = true;
            continue;
        };
        let uav_broken = registry
            .find_uav(cam_uav_id)
            .is_none_or(|u| u.gimbal_destroyed);
        let conc_high = !blasts.is_empty() && {
            let is_creative_pilot = players.get(player).ok().is_some_and(|p| is_creative(p.7));
            let occ_enclosed = players.get(player).ok().and_then(|p| p.3).is_some_and(|o| {
                vehicles
                    .get(o.vehicle_entity)
                    .ok()
                    .and_then(|v| veh_catalog.get(&v.spec_id))
                    .and_then(|vs| vs.seats.iter().find(|s| s.id == o.seat_id))
                    .is_none_or(|s| s.is_enclosed)
            });
            if occ_enclosed || is_creative_pilot {
                false
            } else {
                let torso = pos + DVec3::Y * 1.0;
                blasts.iter().any(|bw| {
                    // Friendly/nearby propellant blasts (MLRS backblast, cannon muzzle blast, RATO)
                    // must not kick an operator out of their UAV tablet/feed; only actual warhead
                    // detonations (or real HP damage in Survival) force-detach.
                    if matches!(
                        bw.source_kind,
                        sector0_protocol::messages::BLAST_SOURCE_CANNON_MUZZLE
                            | sector0_protocol::messages::BLAST_SOURCE_BACKBLAST
                            | sector0_protocol::messages::BLAST_SOURCE_RATO_LAUNCH
                    ) {
                        return false;
                    }
                    let delta = torso - bw.origin;
                    let dist = delta.length();
                    if !dist.is_finite() || dist > f64::from(bw.max_radius_m.max(1.0)) {
                        return false;
                    }
                    let occ = if let (Some(dv), Some(b)) = (view.as_ref(), blocks.as_deref()) {
                        count_occluding_voxels(dv, b, &tick_broken.0, bw.origin, torso, 3)
                    } else {
                        0
                    };
                    let los_mult = match occ {
                        0 => 1.0_f32,
                        1 => 0.30_f32,
                        2 => 0.10_f32,
                        _ => 0.0_f32,
                    };
                    if los_mult <= 0.0 {
                        return false;
                    }
                    let dir_f = directional_factor(
                        bw.dir.to_array(),
                        delta.as_vec3().to_array(),
                        bw.directivity,
                    );
                    let kpa = compute_overpressure_kpa(bw.tnt_eq_kg, dist as f32, los_mult) * dir_f;
                    concussion_intensity_01(kpa) >= CONCUSSION_FORCE_DETACH_THRESHOLD
                })
            }
        };

        if damaged_players.contains(&player) || seated || not_alive || uav_broken || conc_high {
            any_detached = true;
            force_detach_player_camera(
                player,
                Some(sess),
                has_marker,
                has_strat,
                false,
                &mut registry,
                &mut commands,
                &mut packets,
            );
        }
    }

    if let Ok(mut loading) = sync_ctx.column_loading.get_mut(*sync_ctx.dimension) {
        ticket_tracker.sync_uavs(
            registry.active_uavs.iter().map(|u| (u.uav_id, u.pos())),
            &mut loading,
        );
    }

    // Update StrategicCameraView on every chunk boundary (or live render-distance change)
    // using the operator's actual PlayerViewDistance so UAV view loads uniformly without shrinking ViewArea.
    let live_pairs: Vec<(Entity, u32)> = registry
        .live_cameras
        .iter()
        .map(|(&e, &id)| (e, id))
        .collect();
    for (player, uav_id) in live_pairs {
        if let Some(uav) = registry.find_uav(uav_id) {
            let focus = uav.ground_lock_pos.unwrap_or_else(|| uav.pos());
            let sec = SectionPos::from(bevy_math::DVec3::new(focus.x, 0.0, focus.z));
            let cx = sec.x.clamp(-1_875_000, 1_875_000);
            let cz = sec.z.clamp(-1_875_000, 1_875_000);
            let target_radius =
                resolve_uav_stream_radius(sync_ctx.view_distances.get(player).ok());
            let current_radius = players
                .get(player)
                .ok()
                .and_then(|(_, _, _, _, _, _, _, _, _, strat_view)| strat_view.map(|v| v.radius));
            let chunk_moved = registry
                .last_stream_chunk
                .get(&player)
                .is_none_or(|&(px, pz)| {
                    (cx - px).abs().max((cz - pz).abs()) >= UAV_CAMERA_STREAM_HYSTERESIS_CHUNKS
                });
            if chunk_moved || current_radius != Some(target_radius) {
                registry.last_stream_chunk.insert(player, (cx, cz));
                commands.entity(player).insert((
                    StrategicCameraView {
                        center: SectionPos::new(cx, 0, cz),
                        radius: target_radius,
                    },
                    UavCameraStreamActive,
                ));
            }
        }
    }

    // Broadcast dirty launcher states (`0x17`).
    for l in &mut registry.launchers {
        if l.dirty {
            l.dirty = false;
            if let Some(spec) = catalog.get_launcher(&l.spec_id) {
                broadcast_sector0(
                    &mut packets,
                    sessions.iter().copied(),
                    &ServerMessage::UavLauncherState(l.to_wire(spec)),
                );
            }
        }
    }

    // Broadcast batched UAV state updates (`0x19`, capped at MAX_UAV_STATES = 16).
    if !registry.active_uavs.is_empty() && !sessions.is_empty() {
        let entries: Vec<UavStateEntry> = registry
            .active_uavs
            .iter()
            .take(MAX_UAV_STATES)
            .map(ActiveUav::to_state_entry)
            .collect();
        broadcast_sector0(
            &mut packets,
            sessions.iter().copied(),
            &ServerMessage::UavStateBatch(UavStateBatchMsg {
                server_tick,
                entries,
            }),
        );
    }

    // Send FpvLinkTelemetry (`0x1E`) at 10 Hz OR immediately when link_q transitions to 0.0,
    // plus FiberFilamentSync (`0x20`) and PeerUavVisualSync (`0x26`) at 10 Hz / on transitions.
    telemetry_timer.0 += FIXED_TICK_DT_S;
    let due_10hz = telemetry_timer.0 + TELEMETRY_EPS_S >= TELEMETRY_INTERVAL_S;
    if due_10hz {
        telemetry_timer.0 = (telemetry_timer.0 - TELEMETRY_INTERVAL_S).max(0.0);
    }
    for uav in &mut registry.active_uavs {
        if let Some(track) = uav.fiber_track.as_ref()
            && !sessions.is_empty()
            && (uav.fiber_sync_dirty
                || (due_10hz && !track.snapped && uav.vel().length_squared() > 0.01))
        {
            broadcast_sector0(
                &mut packets,
                sessions.iter().copied(),
                &ServerMessage::FiberFilamentSync(FiberFilamentSyncMsg {
                    uav_id: uav.uav_id,
                    snapped: track.snapped,
                    total_length_m: track.total_length_m,
                    nodes: track.nodes.iter().take(MAX_FIBER_NODES).copied().collect(),
                }),
            );
            uav.fiber_sync_dirty = false;
        }
        let Some(op_ent) = uav.operator_live else {
            continue;
        };
        let Some(&(sess, _, _, _, _, _)) = online_map.get(&op_ent) else {
            continue;
        };
        let dropped_to_zero = uav.link_q == 0.0 && uav.last_sent_link_q > 0.0;
        if (due_10hz || dropped_to_zero)
            && let Some(spec) = catalog.get_uav(&uav.spec_id)
        {
            let surf_y = raycast_ground_surface_y_bounded(
                uav.pos(),
                TELEMETRY_AGL_SCAN_MAX_M,
                view.as_ref(),
                blocks.as_deref(),
                &tick_broken.0,
            );
            let tel = build_fpv_telemetry(uav, spec, surf_y, catalog);
            uav.last_sent_link_q = tel.link_q;
            send_sector0_to_player(&mut packets, sess, &ServerMessage::FpvLinkTelemetry(tel));
        }
    }

    let immediate_peer_sync = any_detached
        || registry
            .active_uavs
            .iter()
            .any(|u| u.flight_tick == 1 && u.operator_live.is_some());
    if (due_10hz || immediate_peer_sync) && !sessions.is_empty() {
        let mut peers = Vec::new();
        for (pe, owner, _, _, _, slots, selected, _, _, _) in &players {
            if peers.len() >= MAX_PEER_UAV_VISUALS {
                break;
            }
            let live_uav = registry.operator_live_uav(pe);
            let goggles_down = live_uav.is_some_and(|u| u.spec_id == ITEM_ID_FPV_QUAD_10);
            let goggles_worn =
                slots.is_some_and(|s| player_has_goggles_worn(s, custom_data)) || goggles_down;
            let held_item_id = held_any_sector0_visual_id(slots, selected, custom_data);
            let (slx, sly, srx, sry) = live_uav.and_then(|u| u.last_fpv_input.as_ref()).map_or(
                (0.0, 0.0, 0.0, 0.0),
                |(_, f)| {
                    (
                        finite_f32(f.yaw, 0.0).clamp(-1.0, 1.0),
                        finite_f32(f.throttle, 0.0).clamp(-1.0, 1.0),
                        finite_f32(f.roll, 0.0).clamp(-1.0, 1.0),
                        finite_f32(f.pitch, 0.0).clamp(-1.0, 1.0),
                    )
                },
            );
            let (pin_pulled, spoon_popped) = hands
                .as_deref()
                .and_then(|h| h.0.get(&pe))
                .map_or((false, false), |held| {
                    (true, matches!(held.phase, HandGrenadePhase::Cooking { .. }))
                });
            peers.push(PeerUavVisualEntry {
                entity_id: player_network_id(owner.0) as u32,
                held_item_id,
                goggles_worn,
                goggles_down,
                operator_live: live_uav.is_some(),
                stick_left_x: slx,
                stick_left_y: sly,
                stick_right_x: srx,
                stick_right_y: sry,
                grenade_pin_pulled: pin_pulled,
                grenade_spoon_popped: spoon_popped,
            });
        }
        let any_interesting = peers.iter().any(|p| {
            p.operator_live
                || p.goggles_worn
                || p.goggles_down
                || p.grenade_pin_pulled
                || p.grenade_spoon_popped
                || !p.held_item_id.is_empty()
        });
        if any_interesting || registry.prev_peer_visual_non_empty || immediate_peer_sync {
            registry.prev_peer_visual_non_empty = any_interesting;
            broadcast_sector0(
                &mut packets,
                sessions.iter().copied(),
                &ServerMessage::PeerUavVisualSync(PeerUavVisualSyncMsg { peers }),
            );
        }
    }
}

fn ray_hits_sphere(origin: DVec3, dir: DVec3, max_dist: f64, center: DVec3, radius: f64) -> bool {
    let oc = center - origin;
    let proj = oc.dot(dir);
    let clamped = proj.clamp(0.0, max_dist);
    let closest = origin + dir * clamped;
    closest.distance_squared(center) <= radius * radius
}

fn aa_projectile_zone_damage(caliber_mm: f32, max_hp: f32) -> f32 {
    if !caliber_mm.is_finite() || caliber_mm <= 0.0 {
        return 0.0;
    }
    if caliber_mm >= 20.0 {
        max_hp.max(120.0)
    } else if (18.0..19.2).contains(&caliber_mm) {
        // 12-gauge shotgun buckshot pellet (18.5 mm bore) — individual pellets deal light damage, not .50 BMG!
        7.5
    } else if caliber_mm >= 12.0 {
        36.0
    } else if caliber_mm >= 7.0 {
        // 7.62 / .338 rifle rounds: 1 hit detonates warhead_nose (20 HP) or kills engine/damages wing cleanly.
        22.0
    } else {
        // 5.45 / 5.56 / 9 mm rounds: 1 hit into wing/engine causes immediate glide/speed loss; 2 hits detonate warhead.
        16.0
    }
}

fn classify_wing_break(zone_id: &str) -> (bool, bool) {
    if zone_id.contains("right") || zone_id == "rear_wings" {
        (false, true)
    } else {
        (true, false)
    }
}

/// Tests a non-fragment projectile segment against all active UAV OBB hitboxes before terrain/vehicles.
/// Returns `true` if the projectile struck a UAV hitbox and should be consumed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_projectile_against_uavs(
    registry: &mut UavRegistry,
    catalog: &UavCatalog,
    next_ids: &mut NextIds,
    prev_pos: DVec3,
    seg_dir: DVec3,
    max_dist: f64,
    caliber_mm: f32,
    projectile_id: u32,
    seed: u64,
    spawned_fragments: &mut Vec<crate::ballistics_plugin::ActiveProjectile>,
    explosions: &mut MessageWriter<ExplosionRequest>,
    map_atlas: Option<&mut MapSurfaceAtlas>,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
) -> bool {
    resolve_projectile_against_uavs_detailed(
        registry,
        catalog,
        next_ids,
        prev_pos,
        seg_dir,
        max_dist,
        caliber_mm,
        projectile_id,
        seed,
        spawned_fragments,
        explosions,
        map_atlas,
        packets,
        sessions,
    )
    .is_some()
}

/// Detailed UAV projectile hit result `(impact_world_pos, surface_normal, zone_destroyed)`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_projectile_against_uavs_detailed(
    registry: &mut UavRegistry,
    catalog: &UavCatalog,
    next_ids: &mut NextIds,
    prev_pos: DVec3,
    seg_dir: DVec3,
    max_dist: f64,
    caliber_mm: f32,
    projectile_id: u32,
    seed: u64,
    spawned_fragments: &mut Vec<crate::ballistics_plugin::ActiveProjectile>,
    explosions: &mut MessageWriter<ExplosionRequest>,
    map_atlas: Option<&mut MapSurfaceAtlas>,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
) -> Option<(DVec3, Vec3, bool)> {
    if registry.active_uavs.is_empty() || !max_dist.is_finite() || max_dist <= 0.0 {
        return None;
    }
    let mut best: Option<(usize, usize, f64, Vec3)> = None;
    for (u_idx, uav) in registry.active_uavs.iter().enumerate() {
        let Some(spec) = catalog.get_uav(&uav.spec_id) else {
            continue;
        };
        // Continuous relative-velocity sweep against the UAV's motion over the tick (`prev_pos -> pos`)
        // so bullets never tunnel through a 51-82 m/s Shahed between 20 Hz server steps.
        let uav_delta = match &uav.dynamics {
            UavFlightDynamics::FixedWing(fw) => fw.pos - fw.prev_pos,
            UavFlightDynamics::Quad(_) => DVec3::ZERO,
        };
        let rel_vec = seg_dir * max_dist - uav_delta;
        let rel_dist = rel_vec.length();
        let (test_dir, test_dist) = if rel_dist > 1e-5 {
            (rel_vec / rel_dist, rel_dist)
        } else {
            (seg_dir, max_dist)
        };
        if !ray_hits_sphere(
            prev_pos,
            test_dir,
            test_dist,
            uav.pos(),
            uav.broadphase_radius_m(spec) + uav_delta.length() * 0.5,
        ) {
            continue;
        }
        for (z_idx, hz) in uav.hit_zones.iter().enumerate() {
            if hz.hp <= 0.0 {
                continue;
            }
            let Some((center, rot, half)) = uav.world_hitbox_obb(z_idx, spec.units_per_meter)
            else {
                continue;
            };
            if let Some((t_hit, norm)) =
                world_ray_hits_obb(prev_pos, test_dir, test_dist, center, rot, half)
            {
                let world_t = (t_hit / test_dist.max(1e-6)) * max_dist;
                if best.as_ref().is_none_or(|(_, _, bt, _)| world_t < *bt) {
                    best = Some((u_idx, z_idx, world_t, norm));
                }
            }
        }
    }

    let (u_idx, z_idx, t_hit, norm) = best?;

    let hit_pos = prev_pos + seg_dir * t_hit;
    broadcast_sector0(
        packets,
        sessions.iter().copied(),
        &ServerMessage::ProjectileImpact(ProjectileImpactMsg {
            projectile_id,
            pos: hit_pos.to_array(),
            normal: norm.to_array(),
            kind: ImpactKind::Penetration,
            hit_vehicle_id: None,
            in_dir: seg_dir.as_vec3().to_array(),
            caliber_mm: caliber_mm.max(0.0),
            tnt_eq_kg: 0.0,
        }),
    );

    let spec_id = registry.active_uavs[u_idx].spec_id.clone();
    let Some(spec) = catalog.get_uav(&spec_id) else {
        return Some((hit_pos, norm, false));
    };

    let (action, zone_id, destroyed_now, below_half, dmg_frac) = {
        let hz = &mut registry.active_uavs[u_idx].hit_zones[z_idx];
        let dmg = aa_projectile_zone_damage(caliber_mm, hz.max_hp);
        hz.hp = (hz.hp - dmg).max(0.0);
        (
            hz.on_destroy,
            hz.id.clone(),
            hz.hp <= 0.0,
            hz.hp < hz.max_hp * 0.5,
            (dmg / hz.max_hp.max(1.0)).clamp(0.25, 1.0),
        )
    };

    if let UavFlightDynamics::FixedWing(fw) = &mut registry.active_uavs[u_idx].dynamics {
        if below_half && action == UavHitZoneDestroyAction::FireAndSpiral {
            fw.fuel_leak = true;
        }
        if !destroyed_now {
            // Even a single rifle bullet hitting a wing or engine immediately degrades flight realistically.
            match action {
                UavHitZoneDestroyAction::WingBreakSpiral => {
                    let (wl, _) = classify_wing_break(&zone_id);
                    fw.apply_wing_bullet_damage(wl, dmg_frac);
                }
                UavHitZoneDestroyAction::EngineKillSpiral => {
                    fw.apply_engine_bullet_damage(dmg_frac);
                }
                _ => {}
            }
        }
    }

    if !destroyed_now {
        return Some((hit_pos, norm, false));
    }

    match action {
        UavHitZoneDestroyAction::AirburstWarhead => {
            let uav = registry.active_uavs.swap_remove(u_idx);
            let uav_pos = uav.pos();
            let detonated = if let (Some(w), Some(frag_shell)) =
                (spec.warhead.as_ref(), warhead_fragment_shell_def(spec))
            {
                crate::ballistics_plugin::spawn_fragment_burst_entries(
                    next_ids,
                    &frag_shell,
                    &w.fragments,
                    0,
                    uav.team_id,
                    uav_pos,
                    norm,
                    true,
                    None,
                    seed ^ u64::from(uav.uav_id),
                    spawned_fragments,
                );
                explosions.write(ExplosionRequest {
                    center: uav_pos,
                    in_dir: seg_dir.as_vec3(),
                    seed: seed ^ u64::from(uav.uav_id),
                    blast_power: w.blast_power,
                    blast_radius_m: w.blast_radius_m,
                    max_crater_depth: 0,
                    exclude_player: None,
                    tnt_eq_kg_override: Some((w.tnt_eq_kg * w.blast_energy_frac).max(0.1)),
                    blast_source_kind: shahed_blast_source_kind(spec),
                    overpressure_plate_max_mm: w.overpressure_plate_max_mm,
                    overpressure_reach_m: w.overpressure_reach_m,
                    spawn_fuel_fire_count: 0,
                    max_crater_depth_override: Some(0),
                    smoke_tnt_kg: None,
                });
                mark_atlas_dirty_for_blast(map_atlas, uav_pos, w.blast_power);
                true
            } else if !uav.payload_id.is_empty()
                && let Some(ord) = catalog.get_ordnance(&uav.payload_id)
            {
                if let Some(profile) = ord.fragments.as_ref() {
                    let frag_shell = ordnance_to_shell_def(ord, 20.0);
                    crate::ballistics_plugin::spawn_fragment_burst_entries(
                        next_ids,
                        &frag_shell,
                        profile,
                        0,
                        uav.team_id,
                        uav_pos,
                        norm,
                        true,
                        None,
                        seed ^ u64::from(uav.uav_id),
                        spawned_fragments,
                    );
                }
                let tnt_blast = (ord.explosive_mass_kg * ord.blast_energy_frac).max(0.015);
                let source_kind = match ord.kind {
                    OrdnanceKind::FragGrenade => BLAST_SOURCE_GRENADE_BLAST,
                    OrdnanceKind::DropMunition if ord.id == ITEM_ID_VOG_17_DROP => {
                        BLAST_SOURCE_GRENADE_BLAST
                    }
                    _ => BLAST_SOURCE_EXPLOSION,
                };
                explosions.write(ExplosionRequest {
                    center: uav_pos,
                    in_dir: seg_dir.as_vec3(),
                    seed: seed ^ u64::from(uav.uav_id),
                    blast_power: ord.blast_power,
                    blast_radius_m: ord.blast_radius_m,
                    max_crater_depth: 0,
                    exclude_player: None,
                    tnt_eq_kg_override: Some(tnt_blast),
                    blast_source_kind: source_kind,
                    overpressure_plate_max_mm: 0.0,
                    overpressure_reach_m: 0.0,
                    spawn_fuel_fire_count: 0,
                    max_crater_depth_override: Some(0),
                    smoke_tnt_kg: None,
                });
                mark_atlas_dirty_for_blast(map_atlas, uav_pos, ord.blast_power);
                true
            } else {
                false
            };
            broadcast_sector0(
                packets,
                sessions.iter().copied(),
                &ServerMessage::UavDespawn(UavDespawnMsg {
                    uav_id: uav.uav_id,
                    reason: DESPAWN_REASON_AIRBURST_WARHEAD,
                    pos: uav_pos.to_array(),
                    normal: norm.to_array(),
                    hit_vehicle_id: None,
                    warhead_detonated: detonated,
                }),
            );
        }
        UavHitZoneDestroyAction::FireAndSpiral => {
            let uav = &mut registry.active_uavs[u_idx];
            if uav.fire_timer_s.is_none() {
                uav.fire_timer_s = Some(3.0);
            }
        }
        UavHitZoneDestroyAction::EngineKillSpiral => {
            let uav = &mut registry.active_uavs[u_idx];
            let uav_pos = uav.pos();
            let uav_id = uav.uav_id;
            match &mut uav.dynamics {
                UavFlightDynamics::FixedWing(fw) => {
                    fw.trigger_burning_spiral(false, false, true);
                }
                UavFlightDynamics::Quad(q) => {
                    let dir_v = seg_dir.as_vec3().normalize_or_zero();
                    let horiz = Vec3::new(dir_v.x, 0.0, dir_v.z);
                    let h_dir = if horiz.length_squared() > 1e-4 {
                        horiz.normalize()
                    } else {
                        let ang = ((seed ^ u64::from(uav_id)) % 360) as f32 * std::f32::consts::TAU
                            / 360.0;
                        Vec3::new(ang.cos(), 0.0, ang.sin())
                    };
                    // Horizontal knockback + slight downward drop so shot-down quads tumble immediately without popping upward.
                    let kick = h_dir * 2.6 + Vec3::new(0.0, -0.45, 0.0);
                    let lever = (hit_pos - uav_pos).as_vec3();
                    let torque = lever.cross(dir_v) * 18.0;
                    let spin_sign = if ((seed ^ u64::from(uav_id)) & 1) == 0 {
                        1.0
                    } else {
                        -1.0
                    };
                    let omega = Vec3::new(
                        if torque.x.abs() > 2.5 {
                            torque.x
                        } else {
                            -spin_sign * 5.2
                        },
                        if torque.y.abs() > 2.5 {
                            torque.y
                        } else {
                            spin_sign * 6.0
                        },
                        if torque.z.abs() > 2.5 {
                            torque.z
                        } else {
                            spin_sign * 8.4
                        },
                    );
                    q.kill_motors_with_impulse(kick, omega);
                    uav.rth_latched = false;
                    uav.link_q = 0.0;
                    uav.last_fpv_input = None;
                    if let Some(f) = &mut uav.fiber_track {
                        f.snapped = true;
                        f.tension_01 = 1.0;
                        uav.fiber_sync_dirty = true;
                    }
                }
            }
        }
        UavHitZoneDestroyAction::WingBreakSpiral => {
            let (wl, wr) = classify_wing_break(&zone_id);
            if let UavFlightDynamics::FixedWing(fw) = &mut registry.active_uavs[u_idx].dynamics {
                fw.trigger_burning_spiral(wl, wr, false);
            }
        }
        UavHitZoneDestroyAction::GimbalBlind => {
            let uav = &mut registry.active_uavs[u_idx];
            uav.gimbal_destroyed = true;
            uav.ground_lock_pos = None;
            uav.optical_lock_vehicle_id = 0;
            uav.optical_lock_point = None;
        }
    }
    Some((hit_pos, norm, true))
}

/// Resolves whether a crashing or impacting quadrotor detonates its mounted ordnance:
/// - Armed FPV kamikaze strikes detonate at `>= min_armed_speed_mps` (and close-range direct
///   non-owner character strikes detonate once `flight_time_s >= 0.35` via exposed front contact wires).
/// - Shot-down (`engine_damaged`) quads carrying a live warhead (FPV) or remaining drop munitions (Mavic)
///   detonate upon hitting terrain, voxels, vehicles, or characters; unloaded quads crash without exploding.
fn quad_impact_ordnance<'a>(
    uav: &ActiveUav,
    q: &QuadUavState,
    catalog: &'a UavCatalog,
    impact_speed_mps: f32,
    ground_or_voxel_hit: bool,
    min_armed_speed_mps: f32,
    direct_non_owner_char: bool,
) -> Option<&'a OrdnanceSpec> {
    if uav.payload_id.is_empty()
        || !impact_speed_mps.is_finite()
        || !min_armed_speed_mps.is_finite()
    {
        return None;
    }
    let has_live_payload = if uav.spec_id == ITEM_ID_FPV_QUAD_10 {
        true
    } else {
        uav.remaining_drops > 0
    };
    if !has_live_payload {
        return None;
    }
    let fuze_live = q.warhead_armed || (direct_non_owner_char && q.flight_time_s >= 0.10);
    let normal_armed_strike = uav.spec_id == ITEM_ID_FPV_QUAD_10
        && fuze_live
        && impact_speed_mps >= min_armed_speed_mps;
    let shot_down_crash = q.engine_damaged && (ground_or_voxel_hit || impact_speed_mps >= 1.2);
    if !normal_armed_strike && !shot_down_crash {
        return None;
    }
    catalog.get_ordnance(&uav.payload_id)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_launcher_for_command(
    registry: &mut UavRegistry,
    catalog: &UavCatalog,
    owner_entity: Option<Entity>,
    owner_entity_id: u32,
    spec_id: &str,
    pos: DVec3,
    yaw_rad: f32,
    team_id: u8,
    deploy_immediately: bool,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
) -> Option<u32> {
    let spec = catalog.get_launcher(spec_id)?;
    let launcher_id = registry.alloc_launcher_id();
    let rec = DeployedLauncher {
        launcher_id,
        owner_entity,
        owner_entity_id,
        team_id,
        spec_id: spec.id.clone(),
        pos,
        yaw_rad: wrap_angle_rad(yaw_rad),
        target_yaw_rad: None,
        yaw_rotate_remaining_s: 0.0,
        deploy_remaining_s: if deploy_immediately {
            0.0
        } else {
            spec.operation.deploy_time_s.max(0.0)
        },
        reload_remaining_s: 0.0,
        firing_remaining_s: 0.0,
        loaded_drone: true,
        reserve_drones: spec.operation.field_ammo_capacity.saturating_sub(1),
        hp: spec.operation.hp.max(10.0),
        max_hp: spec.operation.hp.max(10.0),
        despawned: false,
        pending_launch: None,
        dirty: false,
    };
    if !sessions.is_empty() {
        broadcast_sector0(
            packets,
            sessions.iter().copied(),
            &ServerMessage::UavLauncherState(rec.to_wire(spec)),
        );
    }
    registry.launchers.push(rec);
    Some(launcher_id)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_strike_uav_for_command(
    registry: &mut UavRegistry,
    catalog: &UavCatalog,
    owner_entity: Option<Entity>,
    owner_entity_id: u32,
    team_id: u8,
    target_xz: [f64; 2],
    cruise_alt_m: f32,
    ground_y: f64,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
) -> Option<u32> {
    if !registry.can_spawn_for_team(team_id) {
        return None;
    }
    let spec = catalog.get_uav("shahed_136")?;
    let alt = finite_f32(cruise_alt_m, spec.flight.cruise_alt_default_m).clamp(
        spec.flight.cruise_alt_min_m.max(20.0),
        spec.flight.cruise_alt_max_m.max(120.0),
    );
    let tx = if target_xz[0].is_finite() {
        target_xz[0]
    } else {
        0.0
    };
    let tz = if target_xz[1].is_finite() {
        target_xz[1]
    } else {
        -40.0
    };
    let target_pos = DVec3::new(tx, ground_y, tz);
    let origin = DVec3::new(tx, ground_y + f64::from(alt), tz - 320.0);
    let uav_id = registry.alloc_uav_id();
    let yaw = std::f32::consts::PI;
    let fw = FixedWingUavState::from_launch(
        spec,
        origin,
        yaw,
        0.0,
        FixedWingTerminalMode::DirectDive,
        Vec::new(),
        target_pos,
        spec.flight.loiter_orbit_radius_m,
        alt,
        spec.flight.dive_angle_default_deg,
        u64::from(uav_id) ^ 0xC0DE_57A1,
    );
    let uav = ActiveUav {
        uav_id,
        owner_launcher_id: 0,
        owner_entity,
        owner_entity_id,
        team_id,
        spec_id: spec.id.clone(),
        payload_id: spec
            .warhead
            .as_ref()
            .map_or_else(String::new, |w| w.shell_id.clone()),
        dynamics: UavFlightDynamics::FixedWing(fw),
        launch_origin: origin,
        gimbal_yaw_rad: yaw,
        gimbal_pitch_rad: 0.0,
        zoom_index: 0,
        sensor_mode: 0,
        ground_lock_pos: None,
        nadir_mode: false,
        optical_lock_vehicle_id: 0,
        optical_lock_point: None,
        gimbal_destroyed: false,
        fire_timer_s: None,
        remaining_drops: 0,
        operator_live: None,
        link_q: 1.0,
        jammer_intensity: 0.0,
        last_sent_link_q: 1.0,
        last_fpv_input: None,
        hit_zones: runtime_hit_zones(spec),
        fiber_track: None,
        rth_latched: false,
        fiber_sync_dirty: false,
        flight_tick: 0,
        cached_occ_op: 0,
        cached_occ_tick: u32::MAX,
    };
    if !sessions.is_empty() {
        broadcast_sector0(
            packets,
            sessions.iter().copied(),
            &ServerMessage::UavSpawn(uav.to_spawn_msg()),
        );
    }
    registry.active_uavs.push(uav);
    Some(uav_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::equipment_items::ITEM_ID_OG7V_WARHEAD;

    #[test]
    fn empty_camera_returns_to_parked_state_on_landing() {
        let catalog = UavCatalog::load_default();
        for id in [ITEM_ID_MAVIC_3T, ITEM_ID_FPV_QUAD_10] {
            let mut q = QuadUavState::from_spec_grounded(
                catalog.get_uav(id).unwrap(),
                DVec3::ZERO,
                0.,
                true,
                false,
            );
            q.grounded_idle = false;
            q.vel = -DVec3::Y * 4.;
            park_camera(&mut q, DVec3::new(0., -60., 0.));
            assert!(q.grounded_idle);
            assert_eq!(q.phase, UavFlightPhase::GroundedIdle);
            assert_eq!(q.vel, DVec3::ZERO);
            assert_eq!(q.rotor_rpm, 0.);
            assert!((q.pos.y + 59.92).abs() < 0.0001);
        }
    }

    #[test]
    fn camera_placement_requires_equipped_empty_camera() {
        let mut config = PreppedDroneConfig {
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: true,
            ..Default::default()
        };
        assert!(camera_ready(Some(ITEM_ID_MAVIC_3T), Some(&config)));
        assert!(!camera_ready(Some(ITEM_ID_FPV_QUAD_10), Some(&config)));
        assert!(!camera_ready(Some(ITEM_ID_MAVIC_3T), None));
        config.payload_id = "vog_17_drop".into();
        assert!(camera_ready(Some(ITEM_ID_MAVIC_3T), Some(&config)));
        config.battery_installed = false;
        assert!(!camera_ready(Some(ITEM_ID_MAVIC_3T), Some(&config)));
    }

    #[test]
    fn uav_catalog_loads_all_uav_launcher_and_ordnance_specs() {
        let cat = UavCatalog::load_default();
        assert_eq!(
            cat.uav_ids().len(),
            5,
            "expected 5 uav specs: {:?}",
            cat.uav_ids()
        );
        assert_eq!(
            cat.launcher_ids().len(),
            2,
            "expected 2 launcher specs: {:?}",
            cat.launcher_ids()
        );
        assert_eq!(
            cat.ordnance_ids().len(),
            7,
            "expected 7 ordnance specs: {:?}",
            cat.ordnance_ids()
        );
        assert!(cat.get_uav("shahed_136").is_some());
        assert!(cat.get_uav("rq20_puma").is_some());
        assert!(cat.get_uav("lancet_3").is_some());
        assert!(cat.get_uav("fpv_quad_10").is_some());
        assert!(cat.get_uav("mavic_3t").is_some());
        assert!(cat.get_launcher("shahed_launcher_rail").is_some());
        assert!(cat.get_launcher("lancet_3_catapult").is_some());
    }

    #[test]
    fn warhead_to_shell_def_maps_shahed_and_kz6_heat_correctly() {
        let cat = UavCatalog::load_default();
        let lancet = cat.get_uav("lancet_3").unwrap();
        let kz6 = warhead_to_shell_def(lancet).unwrap();
        assert_eq!(kz6.kind, sector0_data::ammo::ShellKind::Heat);
        assert!((kz6.pen_0deg_mm - 300.0).abs() < 1e-4);
        assert!((kz6.explosive_mass_kg - 3.0).abs() < 1e-4);

        let shahed = cat.get_uav("shahed_136").unwrap();
        let he = warhead_to_shell_def(shahed).unwrap();
        assert_eq!(he.kind, sector0_data::ammo::ShellKind::He);
        assert!((he.explosive_mass_kg - 45.0).abs() < 1e-4);
    }

    #[test]
    fn manual_lancet_steep_dive_reaches_near_83_mps_and_transitions_fuel_cleanly() {
        let cat = UavCatalog::load_default();
        let spec = cat.get_uav("lancet_3").unwrap();
        let mut fw = FixedWingUavState::from_launch(
            spec,
            DVec3::new(0.0, 260.0, 0.0),
            0.0,
            0.0,
            FixedWingTerminalMode::LoiterOrbit,
            Vec::new(),
            DVec3::new(0.0, -60.0, -400.0),
            95.0,
            160.0,
            60.0,
            1,
        );
        fw.phase = UavFlightPhase::ManualFpvFlight;
        fw.pitch_rad = -60.0_f32.to_radians();
        fw.vel = dir_from_yaw_pitch(fw.yaw_rad, fw.pitch_rad) * 30.5;

        let input = FpvControlInputMsg {
            uav_id: 1,
            seq: 1,
            flight_mode: 0,
            throttle: 1.0,
            pitch: -0.25,
            roll: 0.25,
            yaw: 0.0,
            cam_tilt_deg: 0.0,
            flags: 0,
        };
        let mut peak_speed = 0.0_f64;
        for _ in 0..110 {
            let mut hold = input;
            if fw.pitch_rad <= -60.0_f32.to_radians() {
                hold.pitch = 0.0;
            }
            step_manual_lancet_kinematics(&mut fw, spec, &hold, -60.0, 0.05);
            peak_speed = peak_speed.max(fw.vel.length());
        }
        assert!(
            (78.0..=83.1).contains(&peak_speed),
            "sustained -60 deg Lancet manual dive must accelerate to ~78..83 m/s, got {peak_speed:.2}"
        );
        assert!(
            fw.prop_rpm > 5000.0,
            "dive RPM should exceed 5000, got {}",
            fw.prop_rpm
        );

        // Deflect elevons under explicit pilot pitch+roll and verify fuel exhaustion triggers BurningSpiral.
        fw.remaining_fuel_s = 0.03;
        step_manual_lancet_kinematics(&mut fw, spec, &input, -60.0, 0.05);
        assert_eq!(fw.phase, UavFlightPhase::BurningSpiral);
        assert!(fw.engine_damaged);
        assert_eq!(fw.prop_rpm, 0.0);
    }

    #[test]
    fn f1_70m_fall_time_and_ordnance_shells_align_with_airburst_and_heat_specs() {
        let cat = UavCatalog::load_default();
        let f1 = cat.get_ordnance(ITEM_ID_F1_FRAG_GRENADE).unwrap();
        let fall_t = simulate_drop_fall_time_s(70.0, f1.drag_coeff, -0.5);
        assert!(
            fall_t > 3.7 && fall_t < 4.1,
            "70 m drop fall time must align just past 3.8 s F1 fuse, got {fall_t:.3}"
        );

        let pg7vl = ordnance_to_shell_def(cat.get_ordnance(ITEM_ID_PG7VL_WARHEAD).unwrap(), 25.0);
        assert_eq!(pg7vl.kind, ShellKind::Heat);
        assert!((pg7vl.pen_0deg_mm - 500.0).abs() < 1e-4);

        let hedp = ordnance_to_shell_def(cat.get_ordnance(ITEM_ID_HEDP_DROP_MUN).unwrap(), 20.0);
        assert_eq!(hedp.kind, ShellKind::Heat);
        assert!((hedp.pen_0deg_mm - 58.0).abs() < 1e-4);

        let (d, p, fib, max_q) =
            validate_workbench_loadout(ITEM_ID_MAVIC_3T, ITEM_ID_VOG_17_DROP, false, &cat).unwrap();
        assert_eq!(d, ITEM_ID_MAVIC_3T);
        assert_eq!(p, ITEM_ID_VOG_17_DROP);
        assert!(!fib);
        assert_eq!(max_q, 2);
        assert!(
            validate_workbench_loadout(ITEM_ID_MAVIC_3T, ITEM_ID_PG7VL_WARHEAD, false, &cat)
                .is_none()
        );
        assert!(
            validate_workbench_loadout(ITEM_ID_MAVIC_3T, ITEM_ID_F1_FRAG_GRENADE, true, &cat)
                .is_none()
        );
    }

    #[test]
    fn sharp_fiber_segment_geometry_and_vehicle_track_xz_detection() {
        assert!(segment_touches_vehicle_track_at_crossing(
            DVec3::new(-24.0, -59.98, -14.0),
            DVec3::new(-24.0, -59.98, -28.0),
            DVec3::new(-24.0, -60.0, -20.0),
            0.0,
            1.8,
            3.8,
        ));
        assert!(!segment_touches_vehicle_track_at_crossing(
            DVec3::new(-24.0, -59.98, -14.0),
            DVec3::new(-24.0, -59.98, -28.0),
            DVec3::new(-30.0, -60.0, -20.0),
            0.0,
            1.8,
            3.8,
        ));
        // Elevated diagonal tether anchored on the ground far behind the tank must NOT snap
        // when crossing overhead well above vehicle hull height.
        assert!(!segment_touches_vehicle_track_at_crossing(
            DVec3::new(-24.0, -59.98, 20.0),
            DVec3::new(-24.0, -30.0, -60.0),
            DVec3::new(-24.0, -60.0, -20.0),
            0.0,
            1.8,
            3.8,
        ));
    }

    #[test]
    fn manual_lancet_roll_banks_into_turns_under_yxz() {
        let cat = UavCatalog::load_default();
        let spec = cat.get_uav("lancet_3").unwrap();
        let base_fw = || {
            let mut fw = FixedWingUavState::from_launch(
                spec,
                DVec3::new(0.0, 200.0, 0.0),
                0.0,
                0.0,
                FixedWingTerminalMode::LoiterOrbit,
                Vec::new(),
                DVec3::new(0.0, 0.0, -400.0),
                95.0,
                160.0,
                55.0,
                7,
            );
            fw.phase = UavFlightPhase::ManualFpvFlight;
            fw.pitch_rad = -0.35;
            fw.vel = dir_from_yaw_pitch(fw.yaw_rad, fw.pitch_rad) * 40.0;
            fw
        };

        let mut right_fw = base_fw();
        step_manual_lancet_kinematics(
            &mut right_fw,
            spec,
            &FpvControlInputMsg {
                uav_id: 1,
                seq: 1,
                flight_mode: 0,
                throttle: 0.7,
                pitch: 0.0,
                roll: 1.0,
                yaw: 0.65,
                cam_tilt_deg: 0.0,
                flags: 0,
            },
            0.0,
            0.05,
        );
        assert!(
            right_fw.yaw_rad < 0.0 && right_fw.roll_rad < 0.0,
            "manual Lancet right turn must yield yaw_rate < 0 & roll_rad < 0 (right wing down), got yaw={}, roll={}",
            right_fw.yaw_rad,
            right_fw.roll_rad
        );

        let mut left_fw = base_fw();
        step_manual_lancet_kinematics(
            &mut left_fw,
            spec,
            &FpvControlInputMsg {
                uav_id: 1,
                seq: 1,
                flight_mode: 0,
                throttle: 0.7,
                pitch: 0.0,
                roll: -1.0,
                yaw: -0.65,
                cam_tilt_deg: 0.0,
                flags: 0,
            },
            0.0,
            0.05,
        );
        assert!(
            left_fw.yaw_rad > 0.0 && left_fw.roll_rad > 0.0,
            "manual Lancet left turn must yield yaw_rate > 0 & roll_rad > 0 (left wing down), got yaw={}, roll={}",
            left_fw.yaw_rad,
            left_fw.roll_rad
        );
    }

    #[test]
    fn fiber_node_grounded_cache_and_los_skip() {
        let mut track = FiberFilamentTrack {
            snapped: false,
            total_length_m: 30.0,
            tension_01: 0.1,
            nodes: vec![[0.0, 0.02, 0.0], [15.0, 0.5, 0.0]],
            grounded: vec![true, false],
            drape_cursor: 0,
        };
        // First pass scans the ungrounded node and settles it onto ground (`y = 0.02`).
        let (moved1, scans1) =
            step_fiber_node_ground_drape(&mut track, DVec3::new(40.0, 5.0, 0.0), 0.05, |_| 0.0);
        assert!(moved1);
        assert_eq!(scans1, 1);
        assert!(
            track.grounded[1],
            "node touching ground must be flagged grounded"
        );
        // Second pass skips scanning the grounded node completely (`scans == 0`).
        let (moved2, scans2) =
            step_fiber_node_ground_drape(&mut track, DVec3::new(40.0, 5.0, 0.0), 0.05, |_| 0.0);
        assert!(!moved2);
        assert_eq!(scans2, 0, "grounded fiber nodes must not rescan terrain");

        // High-altitude fiber track with 15 ungrounded nodes must cap per-tick scans at <= 6 and round-robin all nodes.
        let mut high_nodes = vec![[0.0_f32, 0.02, 0.0]];
        let mut high_grounded = vec![true];
        for i in 1..=15 {
            high_nodes.push([i as f32 * 14.0, 20.0, 0.0]);
            high_grounded.push(false);
        }
        let mut high_track = FiberFilamentTrack {
            snapped: false,
            total_length_m: 220.0,
            tension_01: 0.1,
            nodes: high_nodes,
            grounded: high_grounded,
            ..Default::default()
        };
        let mut total_scans = 0_usize;
        for tick in 0..3 {
            let (moved, scans) = step_fiber_node_ground_drape(
                &mut high_track,
                DVec3::new(500.0, 20.0, 0.0),
                0.05,
                |_| 0.0,
            );
            assert!(
                moved,
                "tick {tick} must drape ungrounded high-altitude nodes"
            );
            assert!(
                scans <= 6,
                "tick {tick} must cap fiber drape scans to <= 6, got {scans}"
            );
            total_scans += scans;
        }
        assert!(
            total_scans >= 15,
            "round-robin draping across 3 ticks must scan all 15 nodes, got {total_scans}"
        );
        for (idx, n) in high_track.nodes.iter().enumerate().skip(1) {
            assert!(
                n[1] < 20.0,
                "node {idx} must have been draped across 3 round-robin ticks, got y={}",
                n[1]
            );
        }

        // Verify fiber-optic UAV skips RF LOS occlusion completely while RF UAV caches for 5 ticks.
        let cat = UavCatalog::load_default();
        let spec = cat.get_uav(ITEM_ID_FPV_QUAD_10).unwrap();
        let mut uav = ActiveUav {
            uav_id: 1,
            owner_launcher_id: 0,
            owner_entity: None,
            owner_entity_id: 0,
            team_id: TEAM_FRIENDLY,
            spec_id: spec.id.clone(),
            payload_id: String::new(),
            dynamics: UavFlightDynamics::Quad(QuadUavState::from_spec(
                spec,
                DVec3::new(200.0, 10.0, 0.0),
                0.0,
                true,
            )),
            launch_origin: DVec3::ZERO,
            gimbal_yaw_rad: 0.0,
            gimbal_pitch_rad: 0.0,
            zoom_index: 0,
            sensor_mode: 0,
            ground_lock_pos: None,
            nadir_mode: false,
            optical_lock_vehicle_id: 0,
            optical_lock_point: None,
            gimbal_destroyed: false,
            fire_timer_s: None,
            remaining_drops: 0,
            operator_live: None,
            link_q: 1.0,
            jammer_intensity: 0.0,
            last_sent_link_q: 1.0,
            last_fpv_input: None,
            hit_zones: Vec::new(),
            fiber_track: Some(track),
            rth_latched: false,
            fiber_sync_dirty: false,
            flight_tick: 1,
            cached_occ_op: 0,
            cached_occ_tick: u32::MAX,
        };
        let mut calls = 0_usize;
        let occ_fiber =
            compute_cached_operator_occlusion(&mut uav, true, DVec3::ZERO, 1000.0, |_, _| {
                calls += 1;
                9
            });
        assert_eq!(occ_fiber, 0);
        assert_eq!(
            calls, 0,
            "fiber-optic UAV must skip RF LOS occlusion raycast"
        );

        // RF UAV computes on first tick, reuses cache on ticks 2..5, recomputes on tick 6.
        uav.cached_occ_tick = u32::MAX;
        assert_eq!(
            compute_cached_operator_occlusion(&mut uav, false, DVec3::ZERO, 1000.0, |_, _| {
                calls += 1;
                4
            }),
            4
        );
        assert_eq!(calls, 1);
        for t in 2..=5 {
            uav.flight_tick = t;
            assert_eq!(
                compute_cached_operator_occlusion(&mut uav, false, DVec3::ZERO, 1000.0, |_, _| {
                    calls += 1;
                    99
                }),
                4
            );
        }
        assert_eq!(calls, 1, "RF LOS must remain cached for 5 ticks");
        uav.flight_tick = 6;
        assert_eq!(
            compute_cached_operator_occlusion(&mut uav, false, DVec3::ZERO, 1000.0, |_, _| {
                calls += 1;
                7
            }),
            7
        );
        assert_eq!(calls, 2);
    }

    #[test]
    fn resolve_projectile_against_uavs_detonates_fpv_payload_airburst_warhead() {
        use bevy_ecs::message::Messages;
        use bevy_ecs::system::RunSystemOnce;
        use bevy_ecs::world::World;
        use mcrs_minecraft_engine_shared::PacketPayload;
        use mcrs_minecraft_engine_world::session::PlayerSessionCounter;
        use mcrs_minecraft_protocol::packets::common;
        use mcrs_minecraft_protocol::{Decode, VarInt};
        use sector0_protocol::decode_server;

        let cat = UavCatalog::load_default();
        let spec = cat.get_uav(ITEM_ID_FPV_QUAD_10).unwrap();
        assert!(
            spec.warhead.is_none(),
            "fpv_quad_10 must use payload_id rather than built-in spec.warhead"
        );

        let uav_pos = DVec3::new(0.0, 20.0, -30.0);
        let mut q = QuadUavState::from_spec(spec, uav_pos, 0.0, false);
        q.flight_time_s = 2.0;
        let uav = ActiveUav {
            uav_id: 77,
            owner_launcher_id: 0,
            owner_entity: None,
            owner_entity_id: 0,
            team_id: TEAM_FRIENDLY,
            spec_id: spec.id.clone(),
            payload_id: ITEM_ID_PG7VL_WARHEAD.to_owned(),
            dynamics: UavFlightDynamics::Quad(q),
            launch_origin: DVec3::ZERO,
            gimbal_yaw_rad: 0.0,
            gimbal_pitch_rad: 0.0,
            zoom_index: 0,
            sensor_mode: 0,
            ground_lock_pos: None,
            nadir_mode: false,
            optical_lock_vehicle_id: 0,
            optical_lock_point: None,
            gimbal_destroyed: false,
            fire_timer_s: None,
            remaining_drops: 0,
            operator_live: None,
            link_q: 1.0,
            jammer_intensity: 0.0,
            last_sent_link_q: 1.0,
            last_fpv_input: None,
            hit_zones: vec![UavHitZoneRuntime {
                id: "warhead_payload".to_owned(),
                bone: "frame".to_owned(),
                center_u: [0.0, 0.0, 0.0],
                half_extents_u: [5.0, 3.0, 5.0],
                hp: 10.0,
                max_hp: 10.0,
                on_destroy: UavHitZoneDestroyAction::AirburstWarhead,
            }],
            fiber_track: None,
            rth_latched: false,
            fiber_sync_dirty: false,
            flight_tick: 10,
            cached_occ_op: 0,
            cached_occ_tick: u32::MAX,
        };

        let mut world = World::new();
        world.insert_resource(cat);
        world.insert_resource(NextIds::default());
        world.insert_resource(Messages::<ExplosionRequest>::default());
        world.insert_resource(Messages::<OutboundPlayerPacket>::default());
        let mut reg = UavRegistry::default();
        reg.active_uavs.push(uav);
        world.insert_resource(reg);

        let sess = PlayerSessionCounter::default().next();
        let hit = world
            .run_system_once(
                move |mut registry: ResMut<UavRegistry>,
                      catalog: Res<UavCatalog>,
                      mut next_ids: ResMut<NextIds>,
                      mut explosions: MessageWriter<ExplosionRequest>,
                      mut packets: MessageWriter<OutboundPlayerPacket>| {
                    let mut frags = Vec::new();
                    resolve_projectile_against_uavs(
                        &mut registry,
                        &catalog,
                        &mut next_ids,
                        DVec3::new(0.0, 20.0, -35.0),
                        DVec3::Z,
                        15.0,
                        12.7,
                        501,
                        0xBEEF,
                        &mut frags,
                        &mut explosions,
                        None,
                        &mut packets,
                        &[sess],
                    )
                },
            )
            .expect("resolve_projectile_against_uavs runs");

        assert!(hit, "12.7 mm round must hit FPV AirburstWarhead hit zone");
        assert!(
            world.resource::<UavRegistry>().active_uavs.is_empty(),
            "destroyed AirburstWarhead FPV must be removed from registry"
        );
        let expls: Vec<ExplosionRequest> = world
            .resource_mut::<Messages<ExplosionRequest>>()
            .drain()
            .collect();
        assert_eq!(
            expls.len(),
            1,
            "FPV payload AirburstWarhead shoot-down must emit ExplosionRequest"
        );
        assert!(expls[0].blast_power > 0.0 && expls[0].blast_radius_m > 0.0);

        let pkts: Vec<OutboundPlayerPacket> = world
            .resource_mut::<Messages<OutboundPlayerPacket>>()
            .drain()
            .collect();
        let despawn = pkts
            .iter()
            .filter_map(|pkt| match &pkt.data {
                PacketPayload::OwnEntityState(bytes) => {
                    let mut slice = bytes.as_ref();
                    let _id = VarInt::decode(&mut slice).ok()?;
                    let common::clientbound::Payload::Raw(raw) =
                        common::clientbound::Payload::decode(&mut slice).ok()?
                    else {
                        return None;
                    };
                    match decode_server(raw.data.0.0).ok()? {
                        ServerMessage::UavDespawn(d) => Some(d),
                        _ => None,
                    }
                }
                _ => None,
            })
            .find(|d| d.uav_id == 77)
            .expect("UavDespawn must be emitted on payload airburst shoot-down");
        assert_eq!(despawn.reason, DESPAWN_REASON_AIRBURST_WARHEAD);
        assert!(
            despawn.warhead_detonated,
            "AirburstWarhead shoot-down on FPV with pg7vl_warhead must set warhead_detonated=true"
        );
    }

    #[test]
    fn vehicle_fallback_obb_covers_turret_and_leaves_air_above_hull_clear() {
        let vcat = VehicleCatalog::load_default();
        let vspec = vcat.get("m1a2_sepv3_abrams").unwrap();
        let geo = vcat.geo("m1a2_sepv3_abrams").unwrap();
        let veh = Vehicle::new(1, vspec, DVec3::ZERO, 0.0);
        let bones = compute_vehicle_bones(geo, vspec, &veh);

        // Grazing ray 0.20 m outside Abrams left turret side armor (`x = -1.70, y = 2.05`):
        // exact surface hit misses, turret-aware fallback OBB catches it cleanly.
        let turret_prev = DVec3::new(-1.70, 2.05, 2.5);
        let turret_dir = DVec3::NEG_Z;
        assert!(
            first_vehicle_surface_hit(vspec, &bones, turret_prev, turret_dir)
                .is_none_or(|(t, _)| f64::from(t) > 3.5),
            "grazing ray 0.20 m off turret cheek must miss exact surface plates"
        );
        assert!(
            sweep_uav_vehicle_obb_fallback(
                vspec,
                &veh,
                Some(&bones),
                turret_prev,
                turret_dir,
                3.5,
                true,
            )
            .is_some(),
            "turret-aware OBB fallback must catch grazing turret impacts"
        );

        // Empty air directly above front glacis well in front of the turret (`y = 2.30, z = -3.4`)
        // must NOT trigger a false fallback hit.
        let air_prev = DVec3::new(-2.5, 2.30, -3.4);
        let air_dir = DVec3::X;
        assert!(
            first_vehicle_surface_hit(vspec, &bones, air_prev, air_dir).is_none(),
            "ray through empty air above glacis must miss exact plates"
        );
        assert!(
            sweep_uav_vehicle_obb_fallback(
                vspec,
                &veh,
                Some(&bones),
                air_prev,
                air_dir,
                5.0,
                true,
            )
            .is_none(),
            "fallback OBB must not blindly inflate empty air above hull decks"
        );
    }

    #[test]
    fn detach_operator_camera_clears_last_stream_chunk() {
        let mut world = bevy_ecs::world::World::new();
        let player = world.spawn_empty().id();
        let mut reg = UavRegistry::default();
        reg.live_cameras.insert(player, 99);
        reg.last_stream_chunk.insert(player, (3, -2));

        assert_eq!(reg.detach_operator_camera(player, false), Some(99));
        assert!(
            !reg.last_stream_chunk.contains_key(&player),
            "detach_operator_camera must clear last_stream_chunk on all detach/disconnect paths"
        );
    }

    #[test]
    fn fpv_contact_detonates_at_low_speed_and_warhead_blast_kills_flings_dismembers_npc() {
        use crate::npc_plugin::apply_blast_splash_to_npc_with_tnt;
        use sector0_protocol::messages::NpcPosture;

        let cat = UavCatalog::load_default();
        let spec = cat.get_uav(ITEM_ID_FPV_QUAD_10).unwrap();

        for payload_id in [ITEM_ID_PG7VL_WARHEAD, ITEM_ID_OG7V_WARHEAD] {
            let mut q = QuadUavState::from_spec(spec, DVec3::new(0.0, -59.0, 0.0), 0.0, false);
            q.warhead_armed = true;
            q.flight_time_s = 1.0;
            q.vel = DVec3::new(0.0, -4.0, -4.5);
            let uav = ActiveUav {
                uav_id: 42,
                owner_launcher_id: 0,
                owner_entity: None,
                owner_entity_id: 0,
                team_id: TEAM_FRIENDLY,
                spec_id: spec.id.clone(),
                payload_id: payload_id.to_owned(),
                dynamics: UavFlightDynamics::Quad(q.clone()),
                launch_origin: DVec3::new(0.0, -60.0, 10.0),
                gimbal_yaw_rad: 0.0,
                gimbal_pitch_rad: 0.0,
                zoom_index: 0,
                sensor_mode: 0,
                ground_lock_pos: None,
                nadir_mode: false,
                optical_lock_vehicle_id: 0,
                optical_lock_point: None,
                gimbal_destroyed: false,
                fire_timer_s: None,
                remaining_drops: 1,
                operator_live: None,
                link_q: 1.0,
                jammer_intensity: 0.0,
                last_sent_link_q: 1.0,
                last_fpv_input: None,
                hit_zones: Vec::new(),
                fiber_track: None,
                rth_latched: false,
                fiber_sync_dirty: false,
                flight_tick: 20,
                cached_occ_op: 0,
                cached_occ_tick: u32::MAX,
            };

            // 1) Direct low-speed (1.0 m/s) character contact must detonate reliably.
            let ord = quad_impact_ordnance(&uav, &q, &cat, 1.0, false, 0.5, true)
                .expect("armed FPV striking soldier at 1.0 m/s must detonate");
            assert_eq!(ord.id, payload_id);

            // 2) Close-range launch (< 2.5 m, warhead_armed=false) hitting non-owner after >= 0.35 s also detonates.
            let mut q_close = q.clone();
            q_close.warhead_armed = false;
            q_close.flight_time_s = 0.45;
            assert!(
                quad_impact_ordnance(&uav, &q_close, &cat, 1.0, false, 0.5, true).is_some(),
                "FPV {payload_id} close-range direct non-owner hit after 0.45 s must detonate"
            );

            // 3) Armed FPV diving into ground at 6.0 m/s must NOT soft-park via camera_touchdown.
            assert!(
                !should_camera_touchdown(&uav, 6.0),
                "armed FPV {payload_id} diving at 6.0 m/s must not soft-land"
            );

            // 4) Resulting warhead blast at 1.5 m kills, flings (>= 8 m/s), and dismembers soldier.
            let tnt_blast = (ord.explosive_mass_kg * ord.blast_energy_frac).max(0.015);
            let mut npc = RagdollNpc::new(500, DVec3::new(1.5, -60.0, 0.0), 0.0);
            apply_blast_splash_to_npc_with_tnt(
                &mut npc,
                DVec3::new(0.0, -59.5, 0.0),
                ord.blast_radius_m,
                ord.blast_power,
                0,
                Some(tnt_blast),
            );
            assert!(
                npc.is_dead(),
                "{payload_id} blast at 1.5 m must kill soldier"
            );
            assert_eq!(
                npc.posture,
                NpcPosture::DeadTornOpen,
                "{payload_id} blast at 1.5 m must dismember soldier"
            );
            assert_ne!(
                npc.destroyed_zones_mask, 0,
                "{payload_id} blast at 1.5 m must mark severed body zones"
            );
            assert!(
                npc.impulse.length() >= 8.0,
                "{payload_id} blast at 1.5 m must fling soldier >= 8.0 m/s, got {:.2}",
                npc.impulse.length()
            );
        }
    }

    #[test]
    fn launcher_reload_works_for_shahed_and_lancet_in_creative_and_survival() {
        use bevy_app::Update;
        use bevy_ecs::system::RunSystemOnce;
        use mcrs_minecraft_engine_item::{ItemAppExt, ItemPlugin};
        use mcrs_minecraft_engine_registries::test_item_table;
        use mcrs_minecraft_engine_world::entity::physics::Rotation;
        use mcrs_minecraft_engine_world::session::PlayerSessionCounter;
        use crate::equipment_items::EquipmentRequestSource;

        let mut app = App::new();
        app.add_plugins(ItemPlugin::default().in_schedule(Update));
        let source = app
            .allocate_request_source()
            .expect("allocate request source");
        app.insert_resource(EquipmentRequestSource(source));
        app.insert_resource(test_item_table());
        app.insert_resource(UavCatalog::load_default());
        app.insert_resource(VehicleCatalog::load_default());
        app.init_resource::<UavRegistry>();
        app.init_resource::<BenchSessions>();
        app.init_resource::<TickBrokenBlocks>();
        app.init_resource::<SmokeClouds>();
        app.add_message::<OutboundPlayerPacket>();
        app.finish();
        app.cleanup();

        let make_empty_launcher = |id: u32, spec_id: &str, pos: DVec3| DeployedLauncher {
            launcher_id: id,
            owner_entity: None,
            owner_entity_id: 1,
            team_id: TEAM_FRIENDLY,
            spec_id: spec_id.to_owned(),
            pos,
            yaw_rad: 0.0,
            target_yaw_rad: None,
            yaw_rotate_remaining_s: 0.0,
            deploy_remaining_s: 0.0,
            reload_remaining_s: 0.0,
            firing_remaining_s: 0.0,
            loaded_drone: false,
            reserve_drones: 0,
            hp: 100.0,
            max_hp: 100.0,
            despawned: false,
            pending_launch: None,
            dirty: false,
        };

        {
            let mut reg = app.world_mut().resource_mut::<UavRegistry>();
            reg.launchers.push(make_empty_launcher(
                1,
                ITEM_ID_SHAHED_LAUNCHER_RAIL,
                DVec3::new(0.0, -60.0, -10.0),
            ));
            reg.launchers.push(make_empty_launcher(
                2,
                ITEM_ID_LANCET_3_CATAPULT,
                DVec3::new(0.0, -60.0, -10.0),
            ));
        }

        let mut sess_counter = PlayerSessionCounter::default();
        let creative_sess = sess_counter.next();
        let creative_player = app
            .world_mut()
            .spawn((
                Player,
                Owner(creative_sess),
                Transform {
                    translation: bevy_math::DVec3::new(0.0, -60.0, 0.0),
                    rotation: Rotation::new(180.0, 0.0),
                },
                Slots::new(41),
                Selected(0),
                PlayerGameMode(GameMode::Creative),
            ))
            .id();

        let run_reload = |app: &mut App, actor: Entity, sess: PlayerSession, lid: u32| {
            app.world_mut()
                .run_system_once(
                    move |catalog: Res<UavCatalog>,
                          mut registry: ResMut<UavRegistry>,
                          players: UavPlayerQuery<'_, '_>,
                          mut aux: UavPacketAux<'_, '_>,
                          mut commands: Commands,
                          mut packets: MessageWriter<OutboundPlayerPacket>| {
                        let mut tick_slots = TickSlotState::default();
                        let msg = UavLauncherInteractMsg {
                            launcher_id: lid,
                            action: LAUNCHER_INTERACT_RELOAD_DRONE,
                            target_yaw_rad: 0.0,
                        };
                        handle_launcher_interact(
                            actor,
                            &msg,
                            &catalog,
                            &mut registry,
                            &players,
                            &mut aux,
                            &mut tick_slots,
                            &[sess],
                            &mut commands,
                            &mut packets,
                        );
                        tick_slots.flush_writes(&players, &aux, &mut commands);
                    },
                )
                .expect("handle_launcher_interact runs");
            app.update();
        };

        // 1) Creative mode with empty bag & reserve_drones == 0 reloads BOTH Shahed & Lancet at 10 m tablet range!
        run_reload(&mut app, creative_player, creative_sess, 1);
        run_reload(&mut app, creative_player, creative_sess, 2);
        {
            let reg = app.world().resource::<UavRegistry>();
            for (lid, label) in [(1, "shahed_launcher_rail"), (2, "lancet_3_catapult")] {
                let l = reg.find_launcher(lid).unwrap();
                assert!(
                    l.reload_remaining_s > 0.0 && l.reload_remaining_s <= 1.2 + 1e-4,
                    "Creative reload for {label} must start briskly even with empty bag/reserve, got {}",
                    l.reload_remaining_s
                );
                assert_eq!(l.state_code(), LAUNCHER_STATE_RELOADING);
            }
        }

        // 2) Survival mode: reset launchers within 4 m, reject empty bag, then reload with shahed_136 & lancet_3!
        {
            let mut reg = app.world_mut().resource_mut::<UavRegistry>();
            for l in &mut reg.launchers {
                l.pos = DVec3::new(0.0, -60.0, -4.0);
                l.reload_remaining_s = 0.0;
                l.loaded_drone = false;
            }
        }
        let surv_sess = sess_counter.next();
        let surv_player = app
            .world_mut()
            .spawn((
                Player,
                Owner(surv_sess),
                Transform {
                    translation: bevy_math::DVec3::new(0.0, -60.0, 0.0),
                    rotation: Rotation::new(180.0, 0.0),
                },
                Slots::new(41),
                Selected(0),
                PlayerGameMode(GameMode::Survival),
            ))
            .id();

        run_reload(&mut app, surv_player, surv_sess, 1);
        run_reload(&mut app, surv_player, surv_sess, 2);
        {
            let reg = app.world().resource::<UavRegistry>();
            assert_eq!(reg.find_launcher(1).unwrap().reload_remaining_s, 0.0);
            assert_eq!(reg.find_launcher(2).unwrap().reload_remaining_s, 0.0);
        }

        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<mcrs_minecraft_item_table::ItemTable>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(surv_player).unwrap();
                    assert!(place_equipment_in_slot_with_count(
                        surv_player,
                        ITEM_ID_SHAHED_136,
                        1,
                        0,
                        gm,
                        Some(&table),
                        false,
                        Some(eq_src.0),
                        &mut commands,
                    ));
                    assert!(place_equipment_in_slot_with_count(
                        surv_player,
                        ITEM_ID_LANCET_3,
                        1,
                        1,
                        gm,
                        Some(&table),
                        false,
                        Some(eq_src.0),
                        &mut commands,
                    ));
                },
            )
            .expect("grant shahed_136 and lancet_3");
        app.update();

        run_reload(&mut app, surv_player, surv_sess, 1);
        run_reload(&mut app, surv_player, surv_sess, 2);
        {
            let reg = app.world().resource::<UavRegistry>();
            assert!((reg.find_launcher(1).unwrap().reload_remaining_s - 6.0).abs() < 1e-4);
            assert!((reg.find_launcher(2).unwrap().reload_remaining_s - 4.0).abs() < 1e-4);
        }
        let (shahed_rem, lancet_rem) = app
            .world_mut()
            .run_system_once(
                move |players: Query<&Slots>, cd: Query<&CustomData>, counts: Query<&Count>| {
                    let slots = players.get(surv_player).unwrap();
                    let empty = HashMap::new();
                    (
                        player_count_item_with_overlay(slots, &cd, &counts, ITEM_ID_SHAHED_136, &empty),
                        player_count_item_with_overlay(slots, &cd, &counts, ITEM_ID_LANCET_3, &empty),
                    )
                },
            )
            .expect("count remaining drones");
        assert_eq!(shahed_rem, 0, "Survival Shahed reload must consume shahed_136");
        assert_eq!(lancet_rem, 0, "Survival Lancet reload must consume lancet_3");
    }

    fn build_uav_handler_test_app() -> App {
        use crate::equipment_items::EquipmentRequestSource;
        use bevy_app::Update;
        use mcrs_minecraft_engine_item::{ItemAppExt, ItemPlugin};
        use mcrs_minecraft_engine_registries::test_item_table;

        let mut app = App::new();
        app.add_plugins(ItemPlugin::default().in_schedule(Update));
        let source = app
            .allocate_request_source()
            .expect("allocate request source");
        app.insert_resource(EquipmentRequestSource(source));
        app.insert_resource(test_item_table());
        app.insert_resource(UavCatalog::load_default());
        app.insert_resource(VehicleCatalog::load_default());
        app.init_resource::<UavRegistry>();
        app.init_resource::<PreppedDroneLoadouts>();
        app.init_resource::<ActiveDroppedMunitions>();
        app.init_resource::<PendingFragmentBursts>();
        app.init_resource::<BenchSessions>();
        app.init_resource::<TickBrokenBlocks>();
        app.init_resource::<SmokeClouds>();
        app.init_resource::<TacticalIntelState>();
        app.add_message::<ExplosionRequest>();
        app.add_message::<OutboundPlayerPacket>();
        app.finish();
        app.cleanup();
        app
    }

    fn make_test_quad_uav(
        cat: &UavCatalog,
        uav_id: u32,
        spec_id: &str,
        owner_entity: Option<Entity>,
        pos: DVec3,
        payload_id: &str,
        remaining_drops: u8,
        fiber_optic: bool,
    ) -> ActiveUav {
        let spec = cat.get_uav(spec_id).unwrap();
        let q = QuadUavState::from_spec(spec, pos, 0.0, fiber_optic);
        let fiber_track = fiber_optic.then(|| FiberFilamentTrack {
            snapped: false,
            total_length_m: 10.0,
            tension_01: 0.0,
            nodes: vec![pos.as_vec3().to_array()],
            grounded: vec![true],
            drape_cursor: 0,
        });
        ActiveUav {
            uav_id,
            owner_launcher_id: 0,
            owner_entity,
            owner_entity_id: 1,
            team_id: TEAM_FRIENDLY,
            spec_id: spec.id.clone(),
            payload_id: payload_id.to_owned(),
            dynamics: UavFlightDynamics::Quad(q),
            launch_origin: pos,
            gimbal_yaw_rad: 0.0,
            gimbal_pitch_rad: -0.3,
            zoom_index: 0,
            sensor_mode: 0,
            ground_lock_pos: None,
            nadir_mode: false,
            optical_lock_vehicle_id: 0,
            optical_lock_point: None,
            gimbal_destroyed: false,
            fire_timer_s: None,
            remaining_drops,
            operator_live: None,
            link_q: 1.0,
            jammer_intensity: 0.0,
            last_sent_link_q: 1.0,
            last_fpv_input: None,
            hit_zones: runtime_hit_zones(spec),
            fiber_track,
            rth_latched: false,
            fiber_sync_dirty: false,
            flight_tick: 20,
            cached_occ_op: 0,
            cached_occ_tick: u32::MAX,
        }
    }

    fn spawn_test_player(
        app: &mut App,
        sess: PlayerSession,
        gm: GameMode,
        pos: bevy_math::DVec3,
    ) -> Entity {
        use mcrs_minecraft_engine_world::entity::physics::Rotation;
        app.world_mut()
            .spawn((
                Player,
                Owner(sess),
                Transform {
                    translation: pos,
                    rotation: Rotation::new(180.0, 0.0),
                },
                Slots::new(41),
                Selected(0),
                PlayerGameMode(gm),
            ))
            .id()
    }

    fn grant_test_item(app: &mut App, player: Entity, item_id: &'static str, slot: u16) {
        use crate::equipment_items::EquipmentRequestSource;
        use bevy_ecs::system::RunSystemOnce;
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<mcrs_minecraft_item_table::ItemTable>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(player).unwrap();
                    assert!(place_equipment_in_slot_with_count(
                        player,
                        item_id,
                        1,
                        slot,
                        gm,
                        Some(&table),
                        false,
                        Some(eq_src.0),
                        &mut commands,
                    ));
                },
            )
            .expect("grant test item");
        app.update();
    }

    #[test]
    fn spectator_rejected_from_uav_equipment_launcher_launch_and_commands() {
        use bevy_ecs::system::RunSystemOnce;
        use mcrs_minecraft_engine_world::session::PlayerSessionCounter;

        let mut app = build_uav_handler_test_app();
        let cat = UavCatalog::load_default();
        let mut sess_counter = PlayerSessionCounter::default();
        let spec_sess = sess_counter.next();
        let spec_player = spawn_test_player(
            &mut app,
            spec_sess,
            GameMode::Spectator,
            bevy_math::DVec3::new(0.0, -60.0, 0.0),
        );

        // Seed an armed launcher and an active airborne armed FPV owned by spec_player.
        {
            let mut reg = app.world_mut().resource_mut::<UavRegistry>();
            reg.launchers.push(DeployedLauncher {
                launcher_id: 10,
                owner_entity: Some(spec_player),
                owner_entity_id: 1,
                team_id: TEAM_FRIENDLY,
                spec_id: ITEM_ID_SHAHED_LAUNCHER_RAIL.to_owned(),
                pos: DVec3::new(0.0, -60.0, -3.0),
                yaw_rad: 0.0,
                target_yaw_rad: None,
                yaw_rotate_remaining_s: 0.0,
                deploy_remaining_s: 0.0,
                reload_remaining_s: 0.0,
                firing_remaining_s: 0.0,
                loaded_drone: true,
                reserve_drones: 2,
                hp: 100.0,
                max_hp: 100.0,
                despawned: false,
                pending_launch: None,
                dirty: false,
            });
            let mut fpv = make_test_quad_uav(
                &cat,
                20,
                ITEM_ID_FPV_QUAD_10,
                Some(spec_player),
                DVec3::new(0.0, -55.0, -5.0),
                ITEM_ID_PG7VL_WARHEAD,
                1,
                false,
            );
            if let UavFlightDynamics::Quad(q) = &mut fpv.dynamics {
                q.warhead_armed = true;
            }
            reg.active_uavs.push(fpv);
        }

        app.world_mut()
            .run_system_once(
                move |catalog: Res<UavCatalog>,
                      mut registry: ResMut<UavRegistry>,
                      mut prepped: ResMut<PreppedDroneLoadouts>,
                      mut drops: ResMut<ActiveDroppedMunitions>,
                      players: UavPlayerQuery<'_, '_>,
                      mut aux: UavPacketAux<'_, '_>,
                      mut explosions: MessageWriter<ExplosionRequest>,
                      mut frag_bursts: ResMut<PendingFragmentBursts>,
                      mut pending_backblasts: Option<ResMut<PendingBackblasts>>,
                      mut commands: Commands,
                      mut packets: MessageWriter<OutboundPlayerPacket>| {
                    let mut tick_slots = TickSlotState::default();
                    let sessions = [spec_sess];

                    // 1) Equipment actions: workbench, place launcher, hand-launch Puma, place quad ground.
                    for (action, drone_id) in [
                        (UAV_ACTION_CONFIGURE_DRONE_LOADOUT, ITEM_ID_MAVIC_3T),
                        (UAV_ACTION_PLACE_LAUNCHER, ITEM_ID_SHAHED_LAUNCHER_RAIL),
                        (UAV_ACTION_HAND_LAUNCH_PUMA, ITEM_ID_RQ20_PUMA),
                        (UAV_ACTION_PLACE_QUAD_GROUND, ITEM_ID_FPV_QUAD_10),
                    ] {
                        let msg = UavEquipmentActionMsg {
                            action,
                            target_uav_id: 0,
                            eye_pos: [0.0, -58.38, 0.0],
                            look_dir: [0.0, -0.5, -0.866],
                            drone_id: drone_id.to_owned(),
                            battery_installed: true,
                            payload_id: String::new(),
                            fiber_spool: false,
                        };
                        handle_equipment_action(
                            spec_player,
                            &msg,
                            &catalog,
                            &mut registry,
                            &mut prepped,
                            &players,
                            &mut aux,
                            None,
                            &mut tick_slots,
                            &sessions,
                            &mut commands,
                            &mut packets,
                        );
                    }

                    // 2) Launcher interact (rotate/pack up) & launch order (launcher + hand-launch Puma).
                    handle_launcher_interact(
                        spec_player,
                        &UavLauncherInteractMsg {
                            launcher_id: 10,
                            action: LAUNCHER_INTERACT_ROTATE_YAW,
                            target_yaw_rad: 1.0,
                        },
                        &catalog,
                        &mut registry,
                        &players,
                        &mut aux,
                        &mut tick_slots,
                        &sessions,
                        &mut commands,
                        &mut packets,
                    );
                    handle_launch_order(
                        spec_player,
                        &UavLaunchOrderMsg {
                            launcher_id: 10,
                            uav_spec_id: ITEM_ID_SHAHED_136.to_owned(),
                            terminal_mode: 1,
                            default_cruise_alt_m: 100.0,
                            dive_angle_deg: 45.0,
                            orbit_radius_m: 120.0,
                            waypoints: Vec::new(),
                            target_pos: [0.0, -60.0, -200.0],
                        },
                        &catalog,
                        &mut registry,
                        &mut prepped,
                        &players,
                        &mut aux,
                        &mut tick_slots,
                        &mut pending_backblasts,
                        &sessions,
                        &mut commands,
                        &mut packets,
                    );

                    // 3) Camera switch, UAV command (AbortSelfDestruct), payload drop.
                    handle_camera_switch(
                        spec_player,
                        &UavCameraSwitchMsg {
                            action: CAM_ACTION_ENTER_FEED,
                            uav_id: 20,
                        },
                        16,
                        &catalog,
                        &mut registry,
                        &players,
                        &aux,
                        &tick_slots,
                        None,
                        &mut commands,
                        &mut packets,
                    );
                    handle_uav_command(
                        spec_player,
                        &UavCommandMsg {
                            uav_id: 20,
                            action: UAV_CMD_ABORT_SELF_DESTRUCT,
                            new_target_pos: None,
                        },
                        &catalog,
                        &mut registry,
                        &players,
                        &aux,
                        &tick_slots,
                        &mut explosions,
                        &mut frag_bursts,
                        &sessions,
                        &mut commands,
                        &mut packets,
                    );
                    handle_payload_drop(
                        spec_player,
                        &UavPayloadDropMsg {
                            uav_id: 20,
                            slot_index: 0,
                        },
                        &catalog,
                        &mut registry,
                        &mut drops,
                        &players,
                        &aux,
                        &tick_slots,
                        &sessions,
                        &mut packets,
                    );
                },
            )
            .expect("spectator rejection system runs");

        let reg = app.world().resource::<UavRegistry>();
        assert!(
            app.world().resource::<PreppedDroneLoadouts>().0.is_empty(),
            "Spectator must not configure workbench loadouts"
        );
        assert_eq!(
            reg.launchers.len(),
            1,
            "Spectator must not spawn extra launchers"
        );
        assert!(
            reg.find_launcher(10).unwrap().loaded_drone
                && reg.find_launcher(10).unwrap().target_yaw_rad.is_none(),
            "Spectator must not rotate or fire launchers"
        );
        assert_eq!(
            reg.active_uavs.len(),
            1,
            "Spectator must not spawn new UAVs or self-destruct existing UAVs"
        );
        assert!(
            reg.live_cameras.is_empty(),
            "Spectator must not attach to live UAV cameras"
        );
    }

    #[test]
    fn uav_command_and_camera_hardening_ownership_controller_link_armed_grounded() {
        use bevy_ecs::system::RunSystemOnce;
        use mcrs_minecraft_engine_world::session::PlayerSessionCounter;

        let mut app = build_uav_handler_test_app();
        let cat = UavCatalog::load_default();
        let mut sess_counter = PlayerSessionCounter::default();
        let owner_sess = sess_counter.next();
        let other_sess = sess_counter.next();
        let owner = spawn_test_player(
            &mut app,
            owner_sess,
            GameMode::Survival,
            bevy_math::DVec3::new(0.0, -60.0, 0.0),
        );
        let teammate = spawn_test_player(
            &mut app,
            other_sess,
            GameMode::Survival,
            bevy_math::DVec3::new(2.0, -60.0, 0.0),
        );
        // Teammate even holds FPV controller + goggles + Mavic RC: must STILL be blocked from hijacking!
        grant_test_item(&mut app, teammate, ITEM_ID_FPV_CONTROLLER, 0);
        grant_test_item(&mut app, teammate, ITEM_ID_FPV_GOGGLES, 1);
        grant_test_item(&mut app, teammate, ITEM_ID_MAVIC_RC, 2);

        let seed_fpv = |app: &mut App,
                        uav_id: u32,
                        link_q: f32,
                        fiber_snapped: bool,
                        warhead_armed: bool,
                        grounded_idle: bool| {
            let mut uav = make_test_quad_uav(
                &cat,
                uav_id,
                ITEM_ID_FPV_QUAD_10,
                Some(owner),
                DVec3::new(0.0, -50.0, -10.0),
                ITEM_ID_PG7VL_WARHEAD,
                1,
                fiber_snapped,
            );
            uav.link_q = link_q;
            if let Some(f) = uav.fiber_track.as_mut() {
                f.snapped = fiber_snapped;
            }
            if let UavFlightDynamics::Quad(q) = &mut uav.dynamics {
                q.warhead_armed = warhead_armed;
                q.grounded_idle = grounded_idle;
                q.fiber_snapped = fiber_snapped;
                if grounded_idle {
                    q.phase = UavFlightPhase::GroundedIdle;
                }
            }
            app.world_mut().resource_mut::<UavRegistry>().active_uavs.push(uav);
        };

        // Seed 5 FPVs testing each rejection guard + valid detonation.
        seed_fpv(&mut app, 101, 1.0, false, true, false); // valid armed airborne
        seed_fpv(&mut app, 102, 0.02, false, true, false); // EW jammed (link_q < 0.05)
        seed_fpv(&mut app, 103, 1.0, true, true, false); // fiber snapped
        seed_fpv(&mut app, 104, 1.0, false, false, false); // warhead unarmed
        seed_fpv(&mut app, 105, 1.0, false, true, true); // GroundedIdle

        // Also seed a grounded Mavic with drop payload to verify GroundedIdle drop rejection.
        {
            let mut mavic = make_test_quad_uav(
                &cat,
                106,
                ITEM_ID_MAVIC_3T,
                Some(owner),
                DVec3::new(0.0, -59.9, -2.0),
                ITEM_ID_VOG_17_DROP,
                2,
                false,
            );
            mavic.operator_live = Some(owner);
            if let UavFlightDynamics::Quad(q) = &mut mavic.dynamics {
                q.grounded_idle = true;
                q.phase = UavFlightPhase::GroundedIdle;
            }
            let mut reg = app.world_mut().resource_mut::<UavRegistry>();
            reg.live_cameras.insert(owner, 106);
            reg.active_uavs.push(mavic);
        }

        let run_cmd = |app: &mut App, actor: Entity, uav_id: u32, action: u8| {
            app.world_mut()
                .run_system_once(
                    move |catalog: Res<UavCatalog>,
                          mut registry: ResMut<UavRegistry>,
                          players: UavPlayerQuery<'_, '_>,
                          aux: UavPacketAux<'_, '_>,
                          mut explosions: MessageWriter<ExplosionRequest>,
                          mut frag_bursts: ResMut<PendingFragmentBursts>,
                          mut commands: Commands,
                          mut packets: MessageWriter<OutboundPlayerPacket>| {
                        let tick_slots = TickSlotState::default();
                        handle_uav_command(
                            actor,
                            &UavCommandMsg {
                                uav_id,
                                action,
                                new_target_pos: None,
                            },
                            &catalog,
                            &mut registry,
                            &players,
                            &aux,
                            &tick_slots,
                            &mut explosions,
                            &mut frag_bursts,
                            &[owner_sess, other_sess],
                            &mut commands,
                            &mut packets,
                        );
                    },
                )
                .expect("run handle_uav_command");
        };

        let run_cam = |app: &mut App, actor: Entity, uav_id: u32| {
            app.world_mut()
                .run_system_once(
                    move |catalog: Res<UavCatalog>,
                          mut registry: ResMut<UavRegistry>,
                          players: UavPlayerQuery<'_, '_>,
                          aux: UavPacketAux<'_, '_>,
                          mut commands: Commands,
                          mut packets: MessageWriter<OutboundPlayerPacket>| {
                        let tick_slots = TickSlotState::default();
                        handle_camera_switch(
                            actor,
                            &UavCameraSwitchMsg {
                                action: CAM_ACTION_ENTER_FEED,
                                uav_id,
                            },
                            16,
                            &catalog,
                            &mut registry,
                            &players,
                            &aux,
                            &tick_slots,
                            None,
                            &mut commands,
                            &mut packets,
                        );
                    },
                )
                .expect("run handle_camera_switch");
        };

        // 1) Non-owner teammate cannot hijack camera or detonate owner's FPV!
        run_cam(&mut app, teammate, 101);
        assert_eq!(
            app.world().resource::<UavRegistry>().live_cameras.get(&teammate),
            None,
            "non-owner teammate must be rejected from entering another player's FPV camera"
        );
        run_cmd(&mut app, teammate, 101, UAV_CMD_ABORT_SELF_DESTRUCT);
        assert!(
            app.world().resource::<UavRegistry>().find_uav(101).is_some(),
            "non-owner teammate must be rejected from detonating another player's FPV"
        );

        // 2) Owner WITHOUT controller/goggles is rejected from camera switch and live command!
        run_cam(&mut app, owner, 101);
        assert_ne!(
            app.world().resource::<UavRegistry>().live_cameras.get(&owner),
            Some(&101),
            "Survival owner without FPV controller/goggles must not attach to FPV camera"
        );
        run_cmd(&mut app, owner, 101, UAV_CMD_ABORT_SELF_DESTRUCT);
        assert!(
            app.world().resource::<UavRegistry>().find_uav(101).is_some(),
            "Survival owner without FPV controller/goggles must not remote-detonate FPV"
        );

        // Grant owner FPV controller + goggles + Mavic RC.
        grant_test_item(&mut app, owner, ITEM_ID_FPV_CONTROLLER, 0);
        grant_test_item(&mut app, owner, ITEM_ID_FPV_GOGGLES, 1);
        grant_test_item(&mut app, owner, ITEM_ID_MAVIC_RC, 2);

        // 3) Jammed (102), fiber-snapped (103), unarmed (104), and GroundedIdle (105) all reject remote detonate!
        for rejected_id in [102, 103, 104, 105] {
            run_cmd(&mut app, owner, rejected_id, UAV_CMD_ABORT_SELF_DESTRUCT);
            assert!(
                app.world().resource::<UavRegistry>().find_uav(rejected_id).is_some(),
                "UAV #{rejected_id} must reject remote self-destruct under link/armed/grounded guard"
            );
        }

        // 4) GroundedIdle Mavic (106) must reject payload drop!
        app.world_mut()
            .run_system_once(
                move |catalog: Res<UavCatalog>,
                      mut registry: ResMut<UavRegistry>,
                      mut drops: ResMut<ActiveDroppedMunitions>,
                      players: UavPlayerQuery<'_, '_>,
                      aux: UavPacketAux<'_, '_>,
                      mut packets: MessageWriter<OutboundPlayerPacket>| {
                    let tick_slots = TickSlotState::default();
                    handle_payload_drop(
                        owner,
                        &UavPayloadDropMsg {
                            uav_id: 106,
                            slot_index: 0,
                        },
                        &catalog,
                        &mut registry,
                        &mut drops,
                        &players,
                        &aux,
                        &tick_slots,
                        &[owner_sess],
                        &mut packets,
                    );
                },
            )
            .expect("run handle_payload_drop");
        assert!(
            app.world().resource::<ActiveDroppedMunitions>().0.is_empty(),
            "GroundedIdle Mavic must reject payload drop"
        );

        // 5) Armed airborne unjammed FPV (101) owned by player WITH controller succeeds!
        run_cmd(&mut app, owner, 101, UAV_CMD_ABORT_SELF_DESTRUCT);
        assert!(
            app.world().resource::<UavRegistry>().find_uav(101).is_none(),
            "authorized owner with controller and active link must detonate armed airborne FPV"
        );
    }

    #[test]
    fn fixed_wing_ew_normalization_uses_shared_curve_and_preserves_base_cep() {
        use sector0_ballistics::uav_flight::compute_gps_cep_radius_m;

        let cat = UavCatalog::load_default();
        for id in [ITEM_ID_SHAHED_136, ITEM_ID_LANCET_3, ITEM_ID_RQ20_PUMA] {
            let spec = cat.get_uav(id).unwrap();
            let zero_norm = fixed_wing_jammer_intensity_01(0.0, spec);
            assert_eq!(
                zero_norm, 0.0,
                "{id} with raw_jammer_int==0 must normalize to 0.0"
            );
            assert!(
                (compute_gps_cep_radius_m(zero_norm) - 3.0).abs() < 1e-4,
                "{id} with 0 jamming must keep 3.0 m base CEP (not 18 m)"
            );

            let mild_raw = 1.5_f32;
            let eff_susc = effective_ew_susceptibility(spec);
            let expected =
                sector0_radio::jamming::normalize_uav_jammer_intensity_01(mild_raw, eff_susc);
            let actual = fixed_wing_jammer_intensity_01(mild_raw, spec);
            assert!((actual - expected).abs() < 1e-6);
            assert!(
                actual > 0.0 && actual < 0.75,
                "{id} mild raw jammer {mild_raw} must saturate smoothly below 1.0, got {actual}"
            );
            assert!(
                compute_gps_cep_radius_m(actual) < 15.0,
                "{id} mild jamming must not clamp straight to 18.0 m max CEP"
            );
        }
    }

    #[test]
    fn auto_spot_ew_gimbal_detached_mavic_rth_clearance_and_laser_spot_id() {
        let cat = UavCatalog::load_default();
        let mut world = bevy_ecs::world::World::new();
        let owner = world.spawn_empty().id();
        let stranger = world.spawn_empty().id();

        // 1) Cross-wave UAV_FLAG_GIMBAL_DESTROYED reuse & auto-spot gating.
        assert_eq!(
            UAV_FLAG_GIMBAL_DESTROYED,
            sector0_protocol::messages::UAV_FLAG_GIMBAL_DESTROYED
        );
        let mut mavic = make_test_quad_uav(
            &cat,
            5,
            ITEM_ID_MAVIC_3T,
            Some(owner),
            DVec3::new(0.0, -30.0, -40.0),
            "",
            0,
            false,
        );
        assert!(can_uav_auto_spot(&mavic));

        mavic.link_q = 0.02;
        assert!(
            !can_uav_auto_spot(&mavic),
            "auto-spot must be skipped when link_q < 0.05"
        );
        mavic.link_q = 1.0;

        mavic.gimbal_destroyed = true;
        assert_ne!(mavic.compute_flags(false, false) & UAV_FLAG_GIMBAL_DESTROYED, 0);
        assert!(
            !can_uav_auto_spot(&mavic),
            "auto-spot must be skipped when UAV_FLAG_GIMBAL_DESTROYED is set"
        );
        mavic.gimbal_destroyed = false;

        // 2) Detached Mavic under EW loses link and triggers FailsafeRthOrHover (RTH) instead of forcing link_lost=false!
        let UavFlightDynamics::Quad(q) = &mut mavic.dynamics else {
            panic!("expected quad");
        };
        q.detached_hover = true;
        let mut link_lost = false;
        let mode_clear = resolve_detached_quad_mode(q, &mut mavic.rth_latched, &mut link_lost);
        assert_eq!(mode_clear, QuadFlightMode::HoverRecon);
        assert!(!mavic.rth_latched);

        let mut link_lost_ew = true;
        let mode_ew = resolve_detached_quad_mode(q, &mut mavic.rth_latched, &mut link_lost_ew);
        assert_eq!(
            mode_ew,
            QuadFlightMode::FailsafeRthOrHover,
            "EW-jammed detached Mavic must enter FailsafeRthOrHover"
        );
        assert!(
            link_lost_ew,
            "detached Mavic under EW must NOT force link_lost = false"
        );
        assert!(
            mavic.rth_latched,
            "EW-jammed detached Mavic must latch RTH"
        );
        let _ = step_quad_uav(
            q,
            QuadPilotInput {
                mode: mode_ew,
                throttle: 0.0,
                pitch: 0.0,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: None,
                link_lost: link_lost_ew,
                rth_requested: mavic.rth_latched,
                manual_detonate: false,
                motors_armed: false,
                fiber_snag_bend_deg: None,
            },
            0.05,
        );
        assert_eq!(q.phase, UavFlightPhase::FailsafeRthOrHover);

        // 3) Mavic RTH landing target clears standing owner (>= +2.4 m) & excludes owner capsule during RTH!
        let ground_y = -60.0_f64;
        let target_y = mavic_rth_landing_target_y(ground_y);
        assert!(
            target_y >= ground_y + 2.4,
            "Mavic RTH target altitude must clear standing owner (>= +2.4 m), got {}",
            target_y - ground_y
        );
        assert!(
            should_exclude_player_capsule_for_rth(&mavic, owner),
            "Mavic during RTH must exclude owner's player capsule"
        );
        assert!(
            !should_exclude_player_capsule_for_rth(&mavic, stranger),
            "Mavic RTH exclusion must only apply to owner/operator"
        );

        // 4) UAV laser spotter ID uses UAV_SPOT_ID_BASE (0x4000_0000) so UAV #1 never collides with Vehicle #1.
        assert_eq!(UAV_SPOT_ID_BASE, 0x4000_0000);
        let uav_spot_id = uav_laser_spotter_id(1);
        assert_eq!(uav_spot_id, 0x4000_0001);
        let mut intel = TacticalIntelState::default();
        intel.record_laser_spot(1, TEAM_FRIENDLY, DVec3::new(10.0, -60.0, -50.0));
        intel.record_laser_spot(uav_spot_id, TEAM_FRIENDLY, DVec3::new(30.0, -60.0, -80.0));
        assert_eq!(
            intel.laser_spots().len(),
            2,
            "UAV #1 laser spot must coexist with Vehicle #1 laser spot without collision"
        );
        assert!(intel.laser_spots().iter().any(|s| s.spotter_id == 1));
        assert!(intel.laser_spots().iter().any(|s| s.spotter_id == uav_spot_id));
    }

    #[test]
    fn fpv_direct_npc_body_contact_detonates_reliably_even_at_slow_approach() {
        let cat = UavCatalog::load_default();
        let mut fpv = make_test_quad_uav(
            &cat,
            77,
            ITEM_ID_FPV_QUAD_10,
            None,
            DVec3::new(0.0, 64.0, 0.0),
            ITEM_ID_PG7VL_WARHEAD,
            0,
            false,
        );
        if let UavFlightDynamics::Quad(q) = &mut fpv.dynamics {
            q.warhead_armed = false;
            q.flight_time_s = 0.15;
        } else {
            panic!("expected quad");
        }
        let UavFlightDynamics::Quad(q) = &fpv.dynamics else {
            panic!("expected quad");
        };
        let ord = quad_impact_ordnance(&fpv, q, &cat, 0.25, false, 0.10, true);
        assert!(
            ord.is_some(),
            "FPV carrying PG-7VL must detonate on direct non-owner NPC body hit even at 0.25 m/s"
        );
    }
}
