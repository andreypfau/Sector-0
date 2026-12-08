use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{MessageReader, MessageWriter};
use bevy_ecs::prelude::{
    Commands, IntoScheduleConfigs, Query, Res, ResMut, Resource, Single, With,
};
use bevy_ecs::system::SystemParam;
use glam::{DVec3, Quat, Vec3};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_item::{Selected, Slots};
use mcrs_minecraft_engine_player::{player_network_id, process_movement};
use mcrs_minecraft_engine_shared::OutboundPlayerPacket;
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::{DimensionView, WorldView};
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_item_component::{Count, CustomData};
use mcrs_voxel::SectionPos;
use sector0_ballistics::ew_signal::{UavLinkQuery, compute_uav_link_quality, smooth_link_quality};
use sector0_ballistics::quad_flight::{QuadFlightMode, QuadUavState};
use sector0_ballistics::uav_flight::{
    FixedWingTerminalMode, FixedWingUavState, step_fixed_wing_uav,
};
use sector0_ballistics::{
    collect_blast_deco_bits, compute_overpressure_kpa, concussion_intensity_01, directional_factor,
    first_vehicle_surface_hit, resolve_vehicle_hit,
};
use sector0_data::ammo::ShellDef;
use sector0_data::uav::{
    LauncherSpec, OrdnanceSpec, PivotEntry, UavClass, UavHitZoneDestroyAction, UavSignalMode,
    UavSpec, parse_launcher_spec, parse_ordnance_spec, parse_uav_spec,
};
use sector0_medical::{BodyZone, LifeState};
use sector0_protocol::limits::MAX_UAV_STATES;
use sector0_protocol::messages::{
    BLAST_SOURCE_EXPLOSION, BLAST_SOURCE_RATO_LAUNCH, BLAST_SOURCE_SHAHED_DETONATION,
    ClientMessage, CrewVoiceKind, FpvControlInputMsg, FpvLinkTelemetryMsg, ImpactKind,
    ProjectileImpactMsg, ServerMessage, UAV_FLAG_ACRO_MODE, UAV_FLAG_ENGINE_DAMAGED,
    UAV_FLAG_EW_DEGRADED, UAV_FLAG_EW_LOST_LINK, UAV_FLAG_FIBER_OPTIC, UAV_FLAG_FLIR_FEED,
    UAV_FLAG_FUEL_LEAK, UAV_FLAG_ON_FIRE, UAV_FLAG_OPERATOR_LIVE, UAV_FLAG_OPTICAL_LOCK,
    UAV_FLAG_PAYLOAD_ATTACHED, UAV_FLAG_RATO_ATTACHED, UAV_FLAG_WARHEAD_ARMED,
    UAV_FLAG_WING_LEFT_DESTROYED, UAV_FLAG_WING_RIGHT_DESTROYED, UavCameraSwitchMsg, UavCommandMsg,
    UavDespawnMsg, UavEquipmentActionMsg, UavFlightPhase, UavGimbalControlMsg, UavLaunchOrderMsg,
    UavLauncherInteractMsg, UavLauncherStateMsg, UavSpawnMsg, UavStateBatchMsg, UavStateEntry,
    UavWaypointEntry, VehicleCueKind, VehicleCueMsg, VehicleHitDecalMsg,
};

use crate::add_dimension_scoped_plugin;
use crate::ballistics_plugin::{
    CustomFragmentBurst, PendingBackblast, PendingBackblasts, PendingFragmentBursts,
    detach_vehicle_turret, shell_decal_style,
};
use crate::destruct_plugin::{
    BlastWaveNotification, ExplosionRequest, TickBrokenBlocks, count_occluding_voxels,
    is_pos_chunk_loaded, raycast_voxels,
};
use crate::equipment_items::{
    ITEM_ID_LANCET_3_CATAPULT, ITEM_ID_RQ20_PUMA, ITEM_ID_SHAHED_LAUNCHER_RAIL, OFFHAND_SLOT,
    consume_equipment_item_with_overlay, give_equipment_item_with_count,
    player_count_item_with_overlay, stack_equipment_id_from_custom_data,
};
use crate::ew_jammer_plugin::{EwJammerRegistry, ray_aabb_with_normal};
use crate::indirect_fire::is_near_supply_zone;
use crate::intel_plugin::{TEAM_FRIENDLY, TEAM_NEUTRAL, TacticalIntelState};
use crate::map_atlas::MapSurfaceAtlas;
use crate::medical_plugin::{PlayerMedical, PlayerMedicalDamageEvent};
use crate::net_bridge::{Sector0ClientPacket, broadcast_sector0, send_sector0_to_player};
use crate::proving_ground::{GROUND_SURFACE_Y, SupplyZones};
use crate::vehicle_plugin::{
    NextIds, SmokeCloudEntry, SmokeClouds, StrategicCameraView, Vehicle, VehicleCatalog,
    VehicleIndex, VehicleOccupant, compute_vehicle_bones,
};

const FIXED_TICK_DT_S: f32 = 0.05;
const TELEMETRY_INTERVAL_S: f32 = 0.10;
const TELEMETRY_EPS_S: f32 = 1e-5;
const EYE_SERVER_TOLERANCE_M: f64 = 2.5;

pub const MAX_UAVS_PER_TEAM: usize = 4;
pub const UAV_SPOT_ID_BASE: u32 = 2_000_000;
pub const EW_JAMMER_SPOT_ID_BASE: u32 = 3_000_000;
pub const UAV_FLAG_GIMBAL_DESTROYED: u16 = 1 << 15;
pub const CONCUSSION_FORCE_DETACH_THRESHOLD: f32 = 0.45;

const UAV_ACTION_PLACE_LAUNCHER: u8 = 1;
const UAV_ACTION_HAND_LAUNCH_PUMA: u8 = 2;

const LAUNCHER_INTERACT_OPEN_TABLET: u8 = 0;
const LAUNCHER_INTERACT_ROTATE_YAW: u8 = 1;
const LAUNCHER_INTERACT_RELOAD_DRONE: u8 = 2;
const LAUNCHER_INTERACT_PACK_UP: u8 = 3;

const UAV_CMD_DIVE_NOW: u8 = 0;
const UAV_CMD_RETARGET: u8 = 1;
const UAV_CMD_ABORT_SELF_DESTRUCT: u8 = 2;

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
#[derive(Debug, Clone, Default)]
pub struct PreppedDroneConfig {
    pub drone_id: String,
    pub battery_installed: bool,
    pub payload_id: String,
    pub fiber_spool: bool,
}

#[derive(Resource, Default, Debug, Clone)]
pub struct PreppedDroneLoadouts(pub HashMap<Entity, PreppedDroneConfig>);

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
                if fw.engine_damaged {
                    flags |= UAV_FLAG_ENGINE_DAMAGED;
                }
                if fw.wing_left_destroyed {
                    flags |= UAV_FLAG_WING_LEFT_DESTROYED;
                }
                if fw.wing_right_destroyed {
                    flags |= UAV_FLAG_WING_RIGHT_DESTROYED;
                }
                if fw.phase == UavFlightPhase::BurningSpiral || self.fire_timer_s.is_some() {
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
            UavFlightDynamics::Quad(_) => (0, 0.0, Vec::new(), [0.0; 3]),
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
        if self.deploy_remaining_s > 0.0 && spec.operation.deploy_time_s > 0.0 {
            (1.0 - self.deploy_remaining_s / spec.operation.deploy_time_s).clamp(0.0, 1.0)
        } else if self.reload_remaining_s > 0.0 && spec.operation.reload_time_s > 0.0 {
            (1.0 - self.reload_remaining_s / spec.operation.reload_time_s).clamp(0.0, 1.0)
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
    next_uav_id: u32,
    next_launcher_id: u32,
}

impl Default for UavRegistry {
    fn default() -> Self {
        Self {
            launchers: Vec::new(),
            active_uavs: Vec::new(),
            live_cameras: HashMap::new(),
            next_uav_id: 1,
            next_launcher_id: 1,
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

    pub fn detach_operator_camera(&mut self, player: Entity) -> Option<u32> {
        let prev_id = self.live_cameras.remove(&player)?;
        if let Some(uav) = self.find_uav_mut(prev_id) {
            if uav.operator_live == Some(player) {
                uav.operator_live = None;
            }
            safe_transition_uav_on_detach(uav);
        }
        Some(prev_id)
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
            sub_app.init_resource::<PreppedDroneLoadouts>();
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

pub(crate) fn safe_transition_uav_on_detach(uav: &mut ActiveUav) {
    uav.last_fpv_input = None;
    if let UavFlightDynamics::FixedWing(fw) = &mut uav.dynamics
        && fw.phase == UavFlightPhase::ManualFpvFlight
        && uav.optical_lock_vehicle_id == 0
    {
        // Lancet without OpticalLock returns safely to orbit over its target zone instead of tumbling.
        fw.phase = UavFlightPhase::LoiterOrbit;
        fw.phase_time_s = 0.0;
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

fn build_fpv_telemetry(uav: &ActiveUav, spec: &UavSpec, ground_y: f64) -> FpvLinkTelemetryMsg {
    let signal_mode = spec.optics.as_ref().map_or(0, |o| match o.signal_mode {
        UavSignalMode::None => 0,
        UavSignalMode::AnalogFpv => 1,
        UavSignalMode::DigitalHd => 2,
        UavSignalMode::LancetCam => 3,
    });
    let max_fuel = spec.flight.max_fuel_s.max(1.0);
    let (fiber_optic, fiber_used_m, fiber_tension_01) =
        uav.fiber_track.as_ref().map_or((false, 0.0, 0.0), |f| {
            (true, f.total_length_m, f.tension_01)
        });
    let fiber_max_m = spec.quad.as_ref().map_or(0.0, |q| q.fiber_max_length_m);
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
        agl_altitude_m: (uav.pos().y - ground_y).max(0.0) as f32,
        drop_fall_time_s: 0.0,
        optical_lock_vehicle_id: uav.optical_lock_vehicle_id,
        optical_lock_world_pos: uav.optical_lock_point.unwrap_or(DVec3::ZERO).to_array(),
        remaining_drops: uav.remaining_drops,
        loaded_payload_id: uav.payload_id.clone(),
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

fn force_detach_player_camera(
    player: Entity,
    session: Option<PlayerSession>,
    has_stream_marker: bool,
    registry: &mut UavRegistry,
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let Some(_prev) = registry.detach_operator_camera(player) else {
        if has_stream_marker {
            commands
                .entity(player)
                .remove::<(StrategicCameraView, UavCameraStreamActive)>();
        }
        return;
    };
    if has_stream_marker {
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
    ),
    With<Player>,
>;

#[derive(SystemParam)]
struct UavPacketAux<'w, 's> {
    blocks: Option<Res<'w, Blocks>>,
    tick_broken: Res<'w, TickBrokenBlocks>,
    smoke_clouds: Res<'w, SmokeClouds>,
    intel: Option<ResMut<'w, TacticalIntelState>>,
    supply_zones: Option<Res<'w, SupplyZones>>,
    vehicles: Query<'w, 's, &'static Vehicle>,
    vehicle_catalog: Res<'w, VehicleCatalog>,
    custom_data: Query<'w, 's, &'static CustomData>,
    counts: Query<'w, 's, &'static Count>,
    table: Option<Res<'w, mcrs_minecraft_item_table::ItemTable>>,
    vanilla_req: Option<Res<'w, mcrs_minecraft_vanilla_inventory::VanillaInventoryRequests>>,
    eq_src: Option<Res<'w, crate::equipment_items::EquipmentRequestSource>>,
}

type TickStackRem = HashMap<Entity, u8>;

fn held_item_with_overlay(
    slots: Option<&Slots>,
    selected: Option<&Selected>,
    custom_data: &Query<&CustomData>,
    stack_rem: &TickStackRem,
) -> Option<(u16, &'static str)> {
    let slots = slots?;
    let slot = selected.map_or(0, |s| s.0);
    if slot < 9 {
        let s_idx = u16::from(slot);
        if let Some(stack) = slots.get(usize::from(s_idx))
            && stack_rem.get(&stack).copied() != Some(0)
            && let Some(id) = custom_data
                .get(stack)
                .ok()
                .and_then(stack_equipment_id_from_custom_data)
        {
            return Some((s_idx, id));
        }
    }
    slots
        .get(OFFHAND_SLOT)
        .filter(|stack| stack_rem.get(stack).copied() != Some(0))
        .and_then(|stack| {
            custom_data
                .get(stack)
                .ok()
                .and_then(stack_equipment_id_from_custom_data)
                .map(|id| (OFFHAND_SLOT as u16, id))
        })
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
        .map(|(_, o, _, _, _, _, _, _, _)| o.0)
        .collect();
    let mut stack_rem: TickStackRem = HashMap::new();
    let mut pack_up_grants: HashMap<Entity, usize> = HashMap::new();
    let view = world_view.get(*dimension);

    for pkt in reader.read() {
        match &pkt.message {
            ClientMessage::UavEquipmentAction(msg) => handle_equipment_action(
                pkt.entity,
                msg,
                &catalog,
                &mut registry,
                &players,
                &mut aux,
                view.as_ref(),
                &mut stack_rem,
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
                &mut pack_up_grants,
                &sessions,
                &mut commands,
                &mut packets,
            ),
            ClientMessage::UavLaunchOrder(msg) => handle_launch_order(
                pkt.entity,
                msg,
                &catalog,
                &mut registry,
                &players,
                &mut pending_backblasts,
                &sessions,
                &mut packets,
            ),
            ClientMessage::UavCommand(msg) => handle_uav_command(
                pkt.entity,
                msg,
                &catalog,
                &mut registry,
                &players,
                &mut explosions,
                &mut frag_bursts,
                &sessions,
                &mut commands,
                &mut packets,
            ),
            ClientMessage::UavCameraSwitch(msg) => handle_camera_switch(
                pkt.entity,
                msg,
                &catalog,
                &mut registry,
                &players,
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
                view.as_ref(),
                &mut packets,
            ),
            ClientMessage::FpvControlInput(msg) => {
                if let Ok((_, _, _, occ, med, _, _, _, _)) = players.get(pkt.entity)
                    && occ.is_none()
                    && med.is_none_or(|m| m.0.life_state == LifeState::Alive)
                    && let Some(uav) = registry.operator_live_uav_mut(pkt.entity)
                    && uav.uav_id == msg.uav_id
                    && uav.link_q >= 0.05
                    && uav.phase() != UavFlightPhase::OpticalTerminalLock
                    && uav.phase() != UavFlightPhase::BurningSpiral
                {
                    uav.last_fpv_input = Some((0.25, *msg));
                    if let UavFlightDynamics::FixedWing(fw) = &mut uav.dynamics
                        && uav.spec_id == "lancet_3"
                    {
                        fw.phase = UavFlightPhase::ManualFpvFlight;
                    }
                }
            }
            _ => {}
        }
    }
}

fn canonical_launcher_id(raw: &str) -> Option<&'static str> {
    match raw {
        "shahed_launcher_rail" | "shahed_136" => Some(ITEM_ID_SHAHED_LAUNCHER_RAIL),
        "lancet_3_catapult" | "lancet_3" => Some(ITEM_ID_LANCET_3_CATAPULT),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_equipment_action(
    player: Entity,
    msg: &UavEquipmentActionMsg,
    catalog: &UavCatalog,
    registry: &mut UavRegistry,
    players: &UavPlayerQuery<'_, '_>,
    aux: &mut UavPacketAux<'_, '_>,
    view: Option<&DimensionView<'_>>,
    stack_rem: &mut TickStackRem,
    sessions: &[PlayerSession],
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    if !matches!(
        msg.action,
        UAV_ACTION_PLACE_LAUNCHER | UAV_ACTION_HAND_LAUNCH_PUMA
    ) {
        return;
    }
    let Ok((_, owner, tf, occ, med, slots, selected, gm, _)) = players.get(player) else {
        return;
    };
    if occ.is_some() || med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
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
    let net_id = player_network_id(owner.0) as u32;
    let invuln = matches!(
        gm,
        Some(PlayerGameMode(GameMode::Creative | GameMode::Spectator))
    );

    match msg.action {
        UAV_ACTION_PLACE_LAUNCHER => {
            let Some(slots) = slots else {
                return;
            };
            let held = held_item_with_overlay(Some(slots), selected, &aux.custom_data, stack_rem);
            let launcher_id_str = canonical_launcher_id(&msg.drone_id)
                .or_else(|| held.and_then(|(_, id)| canonical_launcher_id(id)));
            let Some(launcher_spec_id) = launcher_id_str else {
                return;
            };
            let Some(spec) = catalog.get_launcher(launcher_spec_id) else {
                return;
            };

            if !invuln {
                let avail = player_count_item_with_overlay(
                    slots,
                    &aux.custom_data,
                    &aux.counts,
                    launcher_spec_id,
                    stack_rem,
                );
                if avail == 0 {
                    return;
                }
            }

            let max_dist = f64::from(spec.operation.interact_range_m.max(3.5));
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
                    if vhit.normal.y < min_ny {
                        return;
                    }
                    Some(vhit.pos)
                } else {
                    None
                }
            } else {
                None
            };
            let place_pos = match hit_opt {
                Some(p) => p,
                None => {
                    // Allow unloaded flat ground fallback only if chunk is unloaded and look points down.
                    let ground_y = f64::from(GROUND_SURFACE_Y);
                    if look.y < -0.05 && view.is_none_or(|dv| !is_pos_chunk_loaded(dv, eye)) {
                        let t = (ground_y - eye.y) / f64::from(look.y);
                        if t > 0.0 && t <= max_dist {
                            eye + look.as_dvec3() * t
                        } else {
                            return;
                        }
                    } else {
                        return;
                    }
                }
            };

            let yaw_rad = look_dir_to_yaw(look);
            let fwd = DVec3::new(-f64::from(yaw_rad.sin()), 0.0, -f64::from(yaw_rad.cos()));
            if let (Some(dim_view), Some(blocks_ref)) = (view, aux.blocks.as_deref()) {
                let probe = place_pos + DVec3::Y * 0.85;
                if spec.operation.clear_forward_m > 0.5
                    && raycast_voxels(
                        dim_view,
                        blocks_ref,
                        Some(&aux.tick_broken.0),
                        probe + fwd * 1.2,
                        fwd,
                        f64::from(spec.operation.clear_forward_m),
                    )
                    .is_some()
                {
                    return;
                }
                if spec.operation.clear_rear_m > 0.5
                    && raycast_voxels(
                        dim_view,
                        blocks_ref,
                        Some(&aux.tick_broken.0),
                        probe - fwd * 1.2,
                        -fwd,
                        f64::from(spec.operation.clear_rear_m),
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
                if !consume_equipment_item_with_overlay(
                    player,
                    launcher_spec_id,
                    1,
                    pref,
                    slots,
                    &aux.custom_data,
                    &aux.counts,
                    stack_rem,
                    commands,
                ) {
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
                loaded_drone: true,
                reserve_drones: spec.operation.field_ammo_capacity.saturating_sub(1),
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
            let Some(puma_spec) = catalog.get_uav(ITEM_ID_RQ20_PUMA) else {
                return;
            };
            let held = held_item_with_overlay(Some(slots), selected, &aux.custom_data, stack_rem);
            if !invuln {
                let pref = held
                    .filter(|(_, id)| *id == ITEM_ID_RQ20_PUMA)
                    .map(|(s, _)| s);
                if !consume_equipment_item_with_overlay(
                    player,
                    ITEM_ID_RQ20_PUMA,
                    1,
                    pref,
                    slots,
                    &aux.custom_data,
                    &aux.counts,
                    stack_rem,
                    commands,
                ) {
                    return;
                }
            }

            let launch_yaw = look_dir_to_yaw(look);
            let fwd_h = DVec3::new(
                -f64::from(launch_yaw.sin()),
                0.0,
                -f64::from(launch_yaw.cos()),
            );
            let origin = eye + fwd_h * 0.8 + DVec3::Y * 0.2;
            let ground_y = tf.translation.y;
            let orbit_center = origin + fwd_h * 220.0;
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
            };
            broadcast_sector0(
                packets,
                sessions.iter().copied(),
                &ServerMessage::UavSpawn(uav.to_spawn_msg()),
            );
            registry.active_uavs.push(uav);
        }
        _ => {}
    }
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
    pack_up_grants: &mut HashMap<Entity, usize>,
    sessions: &[PlayerSession],
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let Ok((_, owner, tf, occ, med, slots, _, gm, _)) = players.get(player) else {
        return;
    };
    if occ.is_some() || med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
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
    let dist = player_body_pos(tf).distance(launcher.pos);
    let max_range = if msg.action == LAUNCHER_INTERACT_OPEN_TABLET {
        f64::from(
            spec.operation
                .tablet_remote_range_m
                .max(spec.operation.interact_range_m),
        ) + 1.5
    } else {
        f64::from(spec.operation.interact_range_m) + 1.5
    };
    if !dist.is_finite() || dist > max_range {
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
            let near_supply = aux
                .supply_zones
                .as_deref()
                .is_some_and(|sz| is_near_supply_zone(launcher.pos, &sz.0, 15.0));
            if launcher.reserve_drones == 0 && !near_supply {
                return;
            }
            if !near_supply {
                launcher.reserve_drones = launcher.reserve_drones.saturating_sub(1);
            }
            launcher.reload_remaining_s = spec.operation.reload_time_s.max(0.1);
            launcher.dirty = true;
            broadcast_sector0(
                packets,
                sessions.iter().copied(),
                &ServerMessage::UavLauncherState(launcher.to_wire(spec)),
            );
        }
        LAUNCHER_INTERACT_PACK_UP => {
            let full_reserve = spec.operation.field_ammo_capacity.saturating_sub(1);
            if launcher.deploy_remaining_s > 0.0
                || launcher.reload_remaining_s > 0.0
                || launcher.firing_remaining_s > 0.0
                || launcher.pending_launch.is_some()
                || !launcher.loaded_drone
                || launcher.reserve_drones != full_reserve
            {
                return;
            }
            let Some(slots) = slots else {
                return;
            };
            let free_slots = (0..36_usize)
                .filter(|&idx| slots.get(idx).is_none())
                .count();
            let used_grants = *pack_up_grants.get(&player).unwrap_or(&0);
            if free_slots <= used_grants {
                return;
            }
            let item_id = spec.id.clone();
            let given = give_equipment_item_with_count(
                player,
                &item_id,
                1,
                None,
                true,
                slots,
                gm,
                &aux.custom_data,
                Some(&aux.counts),
                aux.table.as_deref(),
                aux.vanilla_req.is_some(),
                aux.eq_src.as_deref().map(|s| s.0),
                commands,
            );
            if !given {
                return;
            }
            *pack_up_grants.entry(player).or_insert(0) += 1;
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
    players: &UavPlayerQuery<'_, '_>,
    pending_backblasts: &mut Option<ResMut<PendingBackblasts>>,
    sessions: &[PlayerSession],
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let Ok((_, owner, tf, occ, med, _, _, _, _)) = players.get(player) else {
        return;
    };
    if occ.is_some() || med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
        return;
    }
    let team_id = TEAM_FRIENDLY;
    if !registry.can_spawn_for_team(team_id) {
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
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_uav_command(
    player: Entity,
    msg: &UavCommandMsg,
    catalog: &UavCatalog,
    registry: &mut UavRegistry,
    players: &UavPlayerQuery<'_, '_>,
    explosions: &mut MessageWriter<ExplosionRequest>,
    frag_bursts: &mut PendingFragmentBursts,
    sessions: &[PlayerSession],
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let Ok((_, _, _, _, med, _, _, _, _)) = players.get(player) else {
        return;
    };
    if med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
        return;
    }
    let Some(idx) = registry
        .active_uavs
        .iter()
        .position(|u| u.uav_id == msg.uav_id && u.team_id == TEAM_FRIENDLY)
    else {
        return;
    };
    let spec_id = registry.active_uavs[idx].spec_id.clone();
    let Some(spec) = catalog.get_uav(&spec_id) else {
        return;
    };

    match msg.action {
        UAV_CMD_DIVE_NOW => {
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
            let uav = registry.active_uavs.remove(idx);
            let pos = uav.pos();
            if spec.warhead.is_some() {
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
            }
            if let Some(op) = uav.operator_live {
                let op_sess = players.get(op).ok().map(|p| p.1.0);
                let has_marker = players.get(op).ok().is_some_and(|p| p.8.is_some());
                force_detach_player_camera(op, op_sess, has_marker, registry, commands, packets);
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
                    warhead_detonated: spec.warhead.is_some(),
                }),
            );
        }
        _ => {}
    }
}

fn handle_camera_switch(
    player: Entity,
    msg: &UavCameraSwitchMsg,
    catalog: &UavCatalog,
    registry: &mut UavRegistry,
    players: &UavPlayerQuery<'_, '_>,
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let Ok((_, owner, _, occ, med, _, _, _, marker)) = players.get(player) else {
        return;
    };
    if msg.action == CAM_ACTION_EXIT_FEED {
        force_detach_player_camera(
            player,
            Some(owner.0),
            marker.is_some(),
            registry,
            commands,
            packets,
        );
        return;
    }
    if occ.is_some() || med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
        return;
    }

    let candidate_ids: Vec<u32> = registry
        .active_uavs
        .iter()
        .filter(|u| {
            u.team_id == TEAM_FRIENDLY
                && !u.gimbal_destroyed
                && u.operator_live.is_none_or(|op| op == player)
                && catalog
                    .get_uav(&u.spec_id)
                    .is_some_and(|s| s.optics.is_some())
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
        u.team_id == TEAM_FRIENDLY
            && !u.gimbal_destroyed
            && u.operator_live.is_none_or(|op| op == player)
            && catalog
                .get_uav(&u.spec_id)
                .is_some_and(|s| s.optics.is_some())
    });
    if !target_valid {
        return;
    }

    if current_live != Some(target_id) {
        registry.detach_operator_camera(player);
    }

    let focus = {
        let Some(uav) = registry.find_uav_mut(target_id) else {
            return;
        };
        uav.operator_live = Some(player);
        uav.ground_lock_pos.unwrap_or_else(|| uav.pos())
    };
    let sec = SectionPos::from(bevy_math::DVec3::new(focus.x, 0.0, focus.z));
    registry.live_cameras.insert(player, target_id);
    commands.entity(player).insert((
        StrategicCameraView {
            center: SectionPos::new(
                sec.x.clamp(-1_875_000, 1_875_000),
                0,
                sec.z.clamp(-1_875_000, 1_875_000),
            ),
            radius: 10,
        },
        UavCameraStreamActive,
    ));

    if let Some(uav) = registry.find_uav_mut(target_id)
        && let Some(spec) = catalog.get_uav(&uav.spec_id)
    {
        let tel = build_fpv_telemetry(uav, spec, f64::from(GROUND_SURFACE_Y));
        uav.last_sent_link_q = tel.link_q;
        send_sector0_to_player(packets, owner.0, &ServerMessage::FpvLinkTelemetry(tel));
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_gimbal_control(
    player: Entity,
    msg: &UavGimbalControlMsg,
    catalog: &UavCatalog,
    registry: &mut UavRegistry,
    players: &UavPlayerQuery<'_, '_>,
    aux: &mut UavPacketAux<'_, '_>,
    view: Option<&DimensionView<'_>>,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let Ok((_, owner, _, occ, med, _, _, _, _)) = players.get(player) else {
        return;
    };
    if occ.is_some() || med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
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
    if registry.active_uavs[uav_idx].gimbal_destroyed || registry.active_uavs[uav_idx].link_q < 0.05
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
                intel.record_laser_spot(uav.uav_id, uav.team_id, hit_pos);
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
                if segment_intersects_smoke_clouds(gimbal_pos, tgt, &aux.smoke_clouds.0) {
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
                let tel = build_fpv_telemetry(uav, spec, f64::from(GROUND_SURFACE_Y));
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
    blocks: Option<Res<'w, Blocks>>,
    tick_broken: Res<'w, TickBrokenBlocks>,
    ew_jammers: Option<Res<'w, EwJammerRegistry>>,
    smoke_clouds: Res<'w, SmokeClouds>,
    veh_catalog: Res<'w, VehicleCatalog>,
    vehicle_index: Res<'w, VehicleIndex>,
    vehicles: Query<'w, 's, (Entity, &'static mut Vehicle)>,
    seated_players: Query<'w, 's, (Entity, &'static Owner, &'static VehicleOccupant), With<Player>>,
    map_atlas: Option<ResMut<'w, MapSurfaceAtlas>>,
    frag_bursts: ResMut<'w, PendingFragmentBursts>,
    pending_backblasts: Option<ResMut<'w, PendingBackblasts>>,
}

#[allow(clippy::too_many_arguments)]
fn step_launchers_and_uavs(
    catalog: Res<UavCatalog>,
    mut registry: ResMut<UavRegistry>,
    players: Query<(Entity, &Owner, &Transform, Option<&VehicleOccupant>), With<Player>>,
    mut ctx: UavStepContext<'_, '_>,
    mut explosions: MessageWriter<ExplosionRequest>,
    mut med_damage: MessageWriter<PlayerMedicalDamageEvent>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    let dt = FIXED_TICK_DT_S;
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
            if l.deploy_remaining_s <= 0.0 {
                l.dirty = true;
            }
        }
        if l.reload_remaining_s > 0.0 {
            l.reload_remaining_s = (l.reload_remaining_s - dt).max(0.0);
            if l.reload_remaining_s <= 0.0 {
                l.loaded_drone = true;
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
            if let Some((_, _, _, ref order)) = l.pending_launch {
                let tol = spec.operation.auto_turn_tolerance_deg.to_radians();
                if wrap_angle_rad(first_waypoint_yaw(l.pos, order) - l.yaw_rad).abs() <= tol {
                    ready_to_fire.push(idx);
                }
            }
        }
    }
    for idx in ready_to_fire {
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
        if let UavFlightDynamics::FixedWing(fw) = &mut uav.dynamics {
            fw.jammer_intensity_01 = jammer_int;
        }
        let op_entity = uav.operator_live.or(uav.owner_entity);
        if let Some((op_pos, op_enclosed)) = op_entity.and_then(|e| operator_poses.get(&e).copied())
        {
            let fiber_intact = uav.fiber_track.as_ref().is_some_and(|f| !f.snapped);
            let op_eye = op_pos + DVec3::Y * 1.62;
            let op_dist_m = uav.pos().distance(op_eye) as f32;
            let n_occ_op = occ_fn(op_eye, uav.pos());
            let (fiber_optic, fiber_snapped) = match &uav.fiber_track {
                Some(f) => (true, f.snapped),
                None => (false, !fiber_intact),
            };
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
        } else {
            uav.jammer_intensity = jammer_int;
        }

        // OpticalTerminalLock tracking + immediate smoke/voxel counterplay break.
        let mut target_vel_opt: Option<DVec3> = None;
        if let UavFlightDynamics::FixedWing(fw) = &mut uav.dynamics
            && fw.phase == UavFlightPhase::OpticalTerminalLock
        {
            let broken = match vehicle_targets.get(&uav.optical_lock_vehicle_id).copied() {
                Some((tpos, tvel, knocked_out)) if !knocked_out => {
                    let smoke_blocked =
                        segment_intersects_smoke_clouds(fw.pos, tpos, &ctx.smoke_clouds.0);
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

        // Step flight kinematics (manual Lancet-3 override vs autonomous fixed-wing).
        let mut step_events_fuel_exhausted = false;
        let mut step_events_ground = false;
        if let UavFlightDynamics::FixedWing(fw) = &mut uav.dynamics {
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

        // First check vehicles along segment `[prev, pos + seg_dir * 0.65]` after leaving launcher.
        let total_t = match &uav.dynamics {
            UavFlightDynamics::FixedWing(fw) => fw.total_flight_s,
            UavFlightDynamics::Quad(q) => q.flight_time_s,
        };
        let mut hit_vehicle: Option<(Entity, u32, f64, Vec3)> = None;
        if total_t > 0.15 {
            let probe_dist = seg_len + 0.65;
            for (v_ent, v_ro) in ctx.vehicles.iter() {
                if v_ro.chassis.pos.distance_squared(pos) > 100.0 {
                    continue;
                }
                let Some(vspec) = ctx.veh_catalog.get(&v_ro.spec_id) else {
                    continue;
                };
                let Some(geo) = ctx.veh_catalog.geo(&v_ro.spec_id) else {
                    continue;
                };
                let bones = compute_vehicle_bones(geo, vspec, v_ro);
                if let Some((t_hit, normal)) =
                    first_vehicle_surface_hit(vspec, &bones, prev, seg_dir)
                {
                    let t = f64::from(t_hit);
                    if t <= probe_dist && hit_vehicle.as_ref().is_none_or(|(_, _, bt, _)| t < *bt) {
                        hit_vehicle = Some((v_ent, v_ro.id, t, normal));
                    }
                }
            }
        }

        if let Some((v_ent, veh_id, t_hit, norm)) = hit_vehicle {
            let entry_world = prev + seg_dir * t_hit.min(seg_len + 0.65);
            let mut detonated = false;
            if let Some(shell) = warhead_to_shell_def(spec) {
                detonated = true;
                if let Ok((_, mut target)) = ctx.vehicles.get_mut(v_ent)
                    && let (Some(vspec), Some(geo)) = (
                        ctx.veh_catalog.get(&target.spec_id),
                        ctx.veh_catalog.geo(&target.spec_id),
                    )
                {
                    let bones = compute_vehicle_bones(geo, vspec, &target);
                    let was_on_fire = target.damage.fuel_fire_active;
                    let seed = u64::from(uav.uav_id) ^ u64::from(veh_id);
                    if let Some(mut outcome) = resolve_vehicle_hit(
                        vspec,
                        &mut target.damage,
                        &bones,
                        &shell,
                        prev,
                        seg_dir,
                        speed_mps,
                        seed,
                    ) {
                        outcome.xray.target_vehicle_id = target.id;
                        broadcast_sector0(
                            &mut packets,
                            sessions.iter().copied(),
                            &ServerMessage::ProjectileImpact(ProjectileImpactMsg {
                                projectile_id: uav.uav_id,
                                pos: entry_world.to_array(),
                                normal: norm.to_array(),
                                kind: outcome.kind,
                                hit_vehicle_id: Some(target.id),
                                in_dir: seg_dir.as_vec3().to_array(),
                                caliber_mm: shell.caliber_mm,
                                tnt_eq_kg: shell.explosive_mass_kg,
                            }),
                        );
                        broadcast_sector0(
                            &mut packets,
                            sessions.iter().copied(),
                            &ServerMessage::VehicleHitDecal(VehicleHitDecalMsg {
                                vehicle_id: target.id,
                                parent_bone: outcome.hit_plate_bone.clone(),
                                local_pos: outcome.hit_local_pos,
                                local_normal: outcome.hit_local_normal,
                                caliber_mm: shell.caliber_mm,
                                kind: outcome.kind,
                                local_dir: outcome.hit_local_dir,
                                shell_style: shell_decal_style(&shell),
                            }),
                        );
                        if let Some(deco) = ctx.veh_catalog.deco_cubes(&target.spec_id) {
                            target.destroyed_deco_mask |= collect_blast_deco_bits(
                                deco,
                                target.destroyed_deco_mask,
                                &bones,
                                entry_world,
                                spec.warhead
                                    .as_ref()
                                    .map_or(1.5, |w| w.blast_radius_m.min(4.5)),
                            );
                        }
                        if let Some(era_pos) = outcome.era_detonated_pos {
                            broadcast_sector0(
                                &mut packets,
                                sessions.iter().copied(),
                                &ServerMessage::VehicleCue(VehicleCueMsg {
                                    vehicle_id: target.id,
                                    kind: VehicleCueKind::EraDetonate,
                                    pos: era_pos.to_array(),
                                    intensity: 1.0,
                                }),
                            );
                        }
                        let victim_sessions: Vec<PlayerSession> = ctx
                            .seated_players
                            .iter()
                            .filter(|(_, _, occ)| occ.vehicle_entity == v_ent)
                            .map(|(_, o, _)| o.0)
                            .collect();
                        if !was_on_fire && target.damage.fuel_fire_active {
                            for &vs in &victim_sessions {
                                send_sector0_to_player(
                                    &mut packets,
                                    vs,
                                    &ServerMessage::VehicleCue(VehicleCueMsg {
                                        vehicle_id: target.id,
                                        kind: VehicleCueKind::CrewVoice(CrewVoiceKind::FireAlert),
                                        pos: target.chassis.pos.to_array(),
                                        intensity: 1.0,
                                    }),
                                );
                            }
                        }
                        if let Some(op) = uav.operator_live.or(uav.owner_entity)
                            && let Some(op_sess) = players
                                .iter()
                                .find(|(e, _, _, _)| *e == op)
                                .map(|(_, o, _, _)| o.0)
                        {
                            send_sector0_to_player(
                                &mut packets,
                                op_sess,
                                &ServerMessage::XRayHit(outcome.xray),
                            );
                        }
                        if outcome.detach_turret {
                            detach_vehicle_turret(
                                &mut target,
                                &ctx.veh_catalog,
                                &mut packets,
                                &sessions,
                                seed,
                            );
                        }
                        if outcome.knocked_out_now || outcome.crew_blast_damage > 0.0 {
                            let dmg = outcome.crew_blast_damage.max(250.0);
                            let impulse = (seg_dir.as_vec3() * 4.0 + Vec3::Y * 3.0).to_array();
                            for (pe, _, occ) in &ctx.seated_players {
                                if occ.vehicle_entity == v_ent {
                                    med_damage.write(PlayerMedicalDamageEvent {
                                        player: pe,
                                        zone: BodyZone::Thorax,
                                        damage: dmg,
                                        is_explosive: true,
                                        impulse,
                                    });
                                }
                            }
                        }
                    }
                }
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

        // Voxel or ground collision.
        let voxel_hit = if total_t > 0.15
            && seg_len > 1e-6
            && let (Some(dv), Some(blocks_ref)) = (view.as_ref(), ctx.blocks.as_deref())
        {
            raycast_voxels(
                dv,
                blocks_ref,
                Some(&ctx.tick_broken.0),
                prev,
                seg_dir,
                seg_len,
            )
        } else {
            None
        };
        if let Some(vhit) = voxel_hit {
            let detonated = spec.warhead.is_some();
            if detonated {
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
            }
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
                    hit_vehicle_id: None,
                    warhead_detonated: detonated,
                },
                detonated,
            ));
            continue;
        }

        if (total_t > 0.25 && (step_events_ground || pos.y <= ground_y + 0.05))
            || step_events_fuel_exhausted
        {
            let impact_pos = DVec3::new(pos.x, pos.y.max(ground_y), pos.z);
            let detonated = !step_events_fuel_exhausted && spec.warhead.is_some();
            if detonated {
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
            }
            let reason = if step_events_fuel_exhausted {
                DESPAWN_REASON_FUEL_EXHAUSTED
            } else if uav.phase() == UavFlightPhase::BurningSpiral || !detonated {
                DESPAWN_REASON_CRASH
            } else {
                DESPAWN_REASON_IMPACT
            };
            despawns.push((
                idx,
                UavDespawnMsg {
                    uav_id: uav.uav_id,
                    reason,
                    pos: impact_pos.to_array(),
                    normal: [0.0, 1.0, 0.0],
                    hit_vehicle_id: None,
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
    let yaw_in = input.yaw.clamp(-1.0, 1.0);
    let pitch_in = input.pitch.clamp(-1.0, 1.0);
    let roll_in = input.roll.clamp(-1.0, 1.0);
    let yaw_rate = -yaw_in * 1.15 - roll_in * 0.65;
    let pitch_rate = pitch_in * 1.05;
    fw.yaw_rad = wrap_angle_rad(fw.yaw_rad + yaw_rate * dt_s);
    fw.pitch_rad = (fw.pitch_rad + pitch_rate * dt_s).clamp(-1.25, 0.85);
    fw.roll_rad = (-yaw_rate * 0.45).clamp(-0.95, 0.95);

    let thr = input.throttle.clamp(0.4, 1.0);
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

#[allow(clippy::too_many_arguments)]
fn uav_post_tick_sync(
    dimension: Single<Entity, With<Dimension>>,
    world_view: WorldView<'_, '_>,
    blocks: Option<Res<Blocks>>,
    tick_broken: Res<TickBrokenBlocks>,
    catalog: Res<UavCatalog>,
    veh_catalog: Res<VehicleCatalog>,
    vehicles: Query<&Vehicle>,
    mut registry: ResMut<UavRegistry>,
    mut prev_hps: ResMut<PlayerPrevHpSnapshot>,
    mut telemetry_timer: ResMut<TelemetryCadenceTimer>,
    players: UavPlayerQuery<'_, '_>,
    mut med_dmg_reader: MessageReader<PlayerMedicalDamageEvent>,
    mut blast_reader: MessageReader<BlastWaveNotification>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    let view = world_view.get(*dimension);
    let sessions: Vec<PlayerSession> = players
        .iter()
        .map(|(_, o, _, _, _, _, _, _, _)| o.0)
        .collect();

    // Track all players who received medical damage this tick (event OR HP delta).
    let mut damaged_players: HashSet<Entity> = med_dmg_reader
        .read()
        .filter(|e| e.damage > 0.0)
        .map(|e| e.player)
        .collect();
    let blasts: Vec<BlastWaveNotification> = blast_reader.read().copied().collect();

    let mut online_map: HashMap<Entity, (PlayerSession, DVec3, bool, bool, bool)> = HashMap::new();
    let mut alive_entities: HashSet<Entity> = HashSet::new();
    for (pe, owner, tf, occ, med, _, _, _, has_marker) in &players {
        alive_entities.insert(pe);
        let cur_hp: f32 = med.map_or(0.0, |m| m.0.zones.iter().map(|z| z.hp).sum());
        if let Some(prev) = prev_hps.0.insert(pe, cur_hp)
            && cur_hp + 1e-4 < prev
        {
            damaged_players.insert(pe);
        }
        let not_alive = med.is_some_and(|m| m.0.life_state != LifeState::Alive);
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
            ),
        );
        let _ = enclosed_seat;
    }
    prev_hps.0.retain(|e, _| alive_entities.contains(e));

    // Check Review Focus #1 forced exit on every player currently attached to a live camera.
    let active_camera_players: Vec<(Entity, u32)> = registry
        .live_cameras
        .iter()
        .map(|(&e, &id)| (e, id))
        .collect();
    for (player, cam_uav_id) in active_camera_players {
        let Some(&(sess, pos, seated, not_alive, has_marker)) = online_map.get(&player) else {
            // Player disconnected.
            registry.detach_operator_camera(player);
            continue;
        };
        let uav_broken = registry
            .find_uav(cam_uav_id)
            .is_none_or(|u| u.gimbal_destroyed);
        let conc_high = !blasts.is_empty() && {
            let occ_enclosed = players.get(player).ok().and_then(|p| p.3).is_some_and(|o| {
                vehicles
                    .get(o.vehicle_entity)
                    .ok()
                    .and_then(|v| veh_catalog.get(&v.spec_id))
                    .and_then(|vs| vs.seats.iter().find(|s| s.id == o.seat_id))
                    .is_none_or(|s| s.is_enclosed)
            });
            if occ_enclosed {
                false
            } else {
                let torso = pos + DVec3::Y * 1.0;
                blasts.iter().any(|bw| {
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
            force_detach_player_camera(
                player,
                Some(sess),
                has_marker,
                &mut registry,
                &mut commands,
                &mut packets,
            );
        }
    }

    // Update StrategicCameraView center dynamically while operator watches live UAV camera.
    let live_pairs: Vec<(Entity, u32)> = registry
        .live_cameras
        .iter()
        .map(|(&e, &id)| (e, id))
        .collect();
    for (player, uav_id) in live_pairs {
        if let Some(uav) = registry.find_uav(uav_id) {
            let focus = uav.ground_lock_pos.unwrap_or_else(|| uav.pos());
            let sec = SectionPos::from(bevy_math::DVec3::new(focus.x, 0.0, focus.z));
            commands.entity(player).insert((
                StrategicCameraView {
                    center: SectionPos::new(
                        sec.x.clamp(-1_875_000, 1_875_000),
                        0,
                        sec.z.clamp(-1_875_000, 1_875_000),
                    ),
                    radius: 10,
                },
                UavCameraStreamActive,
            ));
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
            &ServerMessage::UavStateBatch(UavStateBatchMsg { entries }),
        );
    }

    // Send FpvLinkTelemetry (`0x1E`) at 10 Hz OR immediately when link_q transitions to 0.0.
    telemetry_timer.0 += FIXED_TICK_DT_S;
    let due_10hz = telemetry_timer.0 + TELEMETRY_EPS_S >= TELEMETRY_INTERVAL_S;
    if due_10hz {
        telemetry_timer.0 = (telemetry_timer.0 - TELEMETRY_INTERVAL_S).max(0.0);
    }
    for uav in &mut registry.active_uavs {
        let Some(op_ent) = uav.operator_live else {
            continue;
        };
        let Some(&(sess, _, _, _, _)) = online_map.get(&op_ent) else {
            continue;
        };
        let dropped_to_zero = uav.link_q == 0.0 && uav.last_sent_link_q > 0.0;
        if (due_10hz || dropped_to_zero)
            && let Some(spec) = catalog.get_uav(&uav.spec_id)
        {
            let tel = build_fpv_telemetry(uav, spec, f64::from(GROUND_SURFACE_Y));
            uav.last_sent_link_q = tel.link_q;
            send_sector0_to_player(&mut packets, sess, &ServerMessage::FpvLinkTelemetry(tel));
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
    } else if caliber_mm >= 12.0 {
        32.0
    } else {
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
    if registry.active_uavs.is_empty() || !max_dist.is_finite() || max_dist <= 0.0 {
        return false;
    }
    let mut best: Option<(usize, usize, f64, Vec3)> = None;
    for (u_idx, uav) in registry.active_uavs.iter().enumerate() {
        let Some(spec) = catalog.get_uav(&uav.spec_id) else {
            continue;
        };
        if !ray_hits_sphere(
            prev_pos,
            seg_dir,
            max_dist,
            uav.pos(),
            uav.broadphase_radius_m(spec),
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
                world_ray_hits_obb(prev_pos, seg_dir, max_dist, center, rot, half)
                && best.as_ref().is_none_or(|(_, _, bt, _)| t_hit < *bt)
            {
                best = Some((u_idx, z_idx, t_hit, norm));
            }
        }
    }

    let Some((u_idx, z_idx, t_hit, norm)) = best else {
        return false;
    };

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
        return true;
    };

    let (action, zone_id, destroyed_now, below_half) = {
        let hz = &mut registry.active_uavs[u_idx].hit_zones[z_idx];
        let dmg = aa_projectile_zone_damage(caliber_mm, hz.max_hp);
        hz.hp = (hz.hp - dmg).max(0.0);
        (
            hz.on_destroy,
            hz.id.clone(),
            hz.hp <= 0.0,
            hz.hp < hz.max_hp * 0.5,
        )
    };

    if below_half
        && action == UavHitZoneDestroyAction::FireAndSpiral
        && let UavFlightDynamics::FixedWing(fw) = &mut registry.active_uavs[u_idx].dynamics
    {
        fw.fuel_leak = true;
    }

    if !destroyed_now {
        return true;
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
                });
                mark_atlas_dirty_for_blast(map_atlas, uav_pos, w.blast_power);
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
            if let UavFlightDynamics::FixedWing(fw) = &mut registry.active_uavs[u_idx].dynamics {
                fw.trigger_burning_spiral(false, false, true);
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
    true
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
