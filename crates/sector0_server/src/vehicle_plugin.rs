use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use bevy_app::{App, FixedPreUpdate, FixedUpdate, Plugin};
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{MessageCursor, MessageReader, MessageWriter, Messages};
use bevy_ecs::prelude::{
    Added, Commands, DetectChangesMut, IntoScheduleConfigs, Local, Query, RemovedComponents, Res,
    ResMut, Resource, Single, With,
};
use bevy_ecs::system::SystemParam;
use bevy_math::DVec3;
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_item::{Selected, Slots};
use mcrs_minecraft_engine_player::{
    InboundDispatch, PoseSystems, TeleportState, player_network_id, process_movement,
};
use mcrs_minecraft_engine_shared::{
    DimInboxDrain, InboundPlayerPacket, OutboundPlayerPacket, PacketPayload, PlayerView,
    ViewerPosition, to,
};
use mcrs_minecraft_engine_world::block_update::BlockSetRequest;
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::entity::player::chunk_view::{
    ChunkTrackingView, PlayerViewDistance, SentChunkView, VIEW_MARGIN,
};
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::{Dimension, DimensionTypeConfig, InDimension};
use mcrs_minecraft_engine_world::world::lifecycle::ticket::SectionEntitySet;
use mcrs_minecraft_engine_world::world::storage::view::{DimensionView, WorldView};
use mcrs_minecraft_item_component::CustomData;
use mcrs_minecraft_pose::Pose;
use mcrs_minecraft_protocol::packets::table::row_of;
use mcrs_minecraft_protocol_game::clientbound::ClientboundLevelEvent;
use mcrs_minecraft_protocol_game::table::game_serverbound;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, BlockStateId, SectionPos};
use sector0_ballistics::armor_trace::BonePoseExtras;
use sector0_ballistics::indirect_solver::aim_dir_from_yaw_pitch;
use sector0_ballistics::{
    BoneWorldTransforms, CANONICAL_DT_S, IndirectArc, IndirectRejectReason, IndirectSolveInput,
    ProjectileState, VehicleDamageState, muzzle_blast_tnt_eq_kg, simulate_ballistic_2d,
    solve_indirect_ballistics, step_damage_timers, step_guided_projectile, trace_armor_layers,
    trigger_fpe,
};
use sector0_data::armor::{ArmorMaterial, ModuleKind};
use sector0_data::geo::{DestructibleDecoCube, GeoModel, parse_geo_json};
use sector0_data::validate::validate_vehicle_against_geo;
use sector0_data::vehicle::{
    ChassisKind, DeployKind, PodReloadMode, SeatRole, VehicleClass, VehicleSpec, WeaponRole,
    WheelSide, parse_vehicle_spec,
};
use sector0_destruct::BlockStrengthClass;
use sector0_medical::{AnatomicalHit, BodyZone, DamageCause, LifeState};
use sector0_protocol::messages::{
    BLAST_SOURCE_CANNON_MUZZLE, BlastWaveEventMsg, CrewVoiceKind, EXT_FLAG_CAB_HAZARD,
    EXT_FLAG_DEPLOYED, EXT_FLAG_DEPLOYING, EXT_FLAG_EW_JAMMER_MOUNTED, EXT_FLAG_FCC_DISABLED,
    EXT_FLAG_JACK_DISABLED, EXT_FLAG_MRSI_ACTIVE, EXT_FLAG_POD_DISABLED, EXT_FLAG_POD_RELOADING,
    EXT_FLAG_SALVO_ACTIVE, EXT_FLAG_UNDEPLOYING, FLAG_ESS_ACTIVE, FLAG_HEADLIGHTS,
    FLAG_HUNTER_KILLER, FLAG_IR_SPOTLIGHT, FLAG_REPAIRING, FLAG_STABILIZER, ImpactKind, OpticMode,
    ProjectileImpactMsg, SeatActionKind, SeatOccupancyMsg, SeatOccupantEntry, ServerMessage,
    SmokeCloudMsg, TurretDetachMsg, VehicleCueKind, VehicleCueMsg, VehicleInputMsg,
    VehicleSpawnMsg, VehicleStateMsg,
};
use sector0_vehicle_physics::{
    BarrelHeatState, DeployPhase, DeployRuntimeState, DeployTransition, DetachedTurretState,
    DriveInput, MobilityModifiers, SurfaceGripClass, TURRET_OBB_CENTER, TURRET_OBB_HALF,
    TurretObstacleObb, TurretState, VehicleChassisState, VoxelSolidQuery, WheeledRuntimeModifiers,
    add_shot_heat, apply_deploy_pitch_floor, apply_recoil_impulse, compute_ballistic_elevation_rad,
    resolve_vehicle_vs_detached_turret, step_chassis_with_modifiers, step_deploy,
    step_detached_turret_with_obstacles, step_heat, step_rcws, step_turret, step_turret_to_angles,
};

use crate::add_dimension_scoped_plugin;
use crate::ballistics_plugin::{PendingBackblast, PendingBackblasts, PendingProjectileSpawn};
use crate::destruct_plugin::{
    BlastWaveNotification, SectorRestoreJournalRes, TickBrokenBlocks, VehicleRamOutcome,
    apply_vehicle_ram, classify_block_strength, is_block_chunk_loaded, is_block_solid,
    is_pos_chunk_loaded, raycast_voxels,
};
use crate::equipment_items::{
    ITEM_ID_EW_JAMMER_DOME, ITEM_ID_FPV_CONTROLLER, ITEM_ID_MAVIC_RC, ITEM_ID_UAV_TABLET,
    player_has_item_anywhere, player_held_equipment_by_data,
};
use crate::ew_jammer_plugin::EwJammerRegistry;
use crate::indirect_fire::{
    ActiveIndirectOrder, CachedIndirectPlan, HIMARS_PIN_INITIAL_BLOOM, MAX_AIM_BLOOM,
    MODE_MLRS_MULTI_TARGET, MODE_SPG_MRSI, MRSI_COOLDOWN_S, ORDER_CANCEL, ORDER_EXECUTE,
    ORDER_RELOAD_POD, QueuedIndirectShot, apply_indirect_dispersion, build_active_guidance,
    build_indirect_order, classify_surface_grip, default_charge_index, default_salvo_count,
    is_in_cab_hazard, is_near_supply_zone, reconcile_himars_pin_locks, rocket_tube_index_for_seq,
    rocket_tube_muzzle_u_by_index, solution_allows_execution, solve_indirect_aim_request,
    unit_kind_for_vehicle,
};
use crate::intel_plugin::{
    SPOT_FLAG_FROM_UAV, SPOT_MAX_RANGE_M, SmokeSphere, SpotCandidate, TEAM_FRIENDLY,
    TacticalIntelState, UNIT_KIND_EW_JAMMER, UNIT_KIND_INFANTRY, UNIT_KIND_LOITERING_UAV,
    UNIT_KIND_MBT, UNIT_KIND_RECON_UAV,
};
use crate::map_atlas::{
    MAX_TILE_BUILDS_PER_TICK, MapSurfaceAtlas, flat_ground_cell, sample_mcrs_column_opt,
};
use crate::medical_plugin::{
    LastVerticalVelocity, PlayerMedical, PlayerMedicalDamageEvent, PlayerPostureState,
};
use crate::net_bridge::{Sector0ClientPacket, broadcast_sector0, send_sector0_to_player};
use crate::npc_plugin::{RagdollNpc, TrackBand};
use crate::proving_ground::SupplyZones;
use crate::uav_plugin::{
    EW_JAMMER_SPOT_ID_BASE, UAV_SPOT_ID_BASE, UavCameraStreamActive, UavCatalog, UavRegistry,
};

const ABRAMS_SPEC_FALLBACK: &str =
    include_str!("../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json");
const ABRAMS_GEO_FALLBACK: &str =
    include_str!("../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.geo.json");
const SEAT_ENTER_OBB_REACH_M: f64 = 2.95;
const CAB_DOOR_ENTER_REACH_M: f64 = 2.25;
const FIXED_TICK_DT_S: f32 = 0.05;
const PLAYER_EYE_HEIGHT_M: f64 = 1.62;
const PLAYER_HALF_WIDTH_M: f32 = 0.30;
pub(crate) const BARREL_COLLISION_RADIUS_M: f32 = 0.16;
pub(crate) const BARREL_ENTITY_HALF_Y_M: f32 = 0.36;
const BARREL_BLOCK_PROBE_RADIUS_M: f32 = 0.14;
const BARREL_THUD_MIN_RATE_RAD_S: f32 = 0.15;
const BARREL_THUD_COOLDOWN_S: f32 = 0.35;
const BARREL_CLEAR_RESET_S: f32 = 0.25;
const BARREL_LOW_PARAPET_MAX_REL_HEIGHT_M: f64 = 2.25;
const LEVEL_EVENT_BLOCK_BREAK: i32 = 2001;
const MAX_RAM_LEVEL_EVENTS_PER_TICK: usize = 8;
const RAM_LEVEL_EVENT_RANGE_M: f64 = 64.0;
const RCWS_BARREL_CLEARANCE_GEO: f32 = 0.45;
const RCWS_FIRE_CHECK_DIST_M: f32 = 3.8;
const ESS_EMIT_INTERVAL_S: f32 = 0.45;
const MAX_ACTIVE_SMOKE_CLOUDS: usize = 48;
const BARREL_PLAYER_KNOCK_MIN_SPEED_MPS: f32 = 2.2;
const PLAYER_BLUNT_MIN_SPEED_MPS: f32 = 2.5;
const PLAYER_IMPACT_COOLDOWN_TICKS: u32 = 10;
const NPC_SPOT_ID_BASE: u32 = 1_000_000;
const INDIRECT_ALIGN_TOL_RAD: f32 = 0.5_f32.to_radians();
const INDIRECT_AIM_LIVE_WINDOW_S: f32 = 1.5;
const INDIRECT_BLOOM_PUSH_INTERVAL_S: f32 = 0.10;
const INDIRECT_BLOOM_PUSH_DELTA: f32 = 0.015;
const TURRET_SLEW_BLOOM_EPS_RAD: f32 = 0.002;
const AIM_ERR_BLOOM_PER_DEG: f32 = 0.035;
const CAB_HAZARD_VOICE_COOLDOWN_S: f32 = 2.0;
const PASSIVE_POD_RELOAD_IDLE_S: f32 = 5.0;
const PASSIVE_POD_RELOAD_MAX_SPEED_MPS: f32 = 1.0;
const PASSIVE_POD_SUPPLY_RADIUS_M: f32 = 12.0;
const SUPPLY_ZONE_RESUPPLY_RADIUS_M: f32 = PASSIVE_POD_SUPPLY_RADIUS_M;
const SUPPLY_RESUPPLY_INTERVAL_S: f32 = 1.5;
const DEFAULT_MAX_FPE_CHARGES: u8 = 2;
const SPOT_EYE_MAX_CLIENT_OFFSET_M: f64 = 2.5;
const STRATEGIC_VIEW_MAX_RANGE_M: f64 = 2_500.0;
const STRATEGIC_VIEW_COOLDOWN_TICKS: u32 = 4;
const STRATEGIC_VIEW_LAUNCHER_PROXIMITY_M: f64 = 30.0;
const MAP_TILES_BUCKET_CAPACITY: f32 = 4.0;
const MAP_TILES_REFILL_PER_TICK: f32 = 0.1;
const LRF_PING_BUCKET_CAPACITY: f32 = 2.0;
const LRF_PING_REFILL_PER_TICK: f32 = 0.2;
const INDIRECT_AIM_BUCKET_CAPACITY: f32 = 3.0;
const INDIRECT_AIM_REFILL_PER_TICK: f32 = 0.75;
const VEHICLE_STATE_SYNC_RANGE_M: f64 = 320.0;

type TurretEnvelopeLocal = (glam::Vec3, glam::Vec3, glam::Vec3);

#[derive(Clone)]
struct VehicleCatalogEntry {
    spec: VehicleSpec,
    geo: GeoModel,
    deco: Vec<DestructibleDecoCube>,
    turret_envelope: Option<TurretEnvelopeLocal>,
}

#[derive(Resource, Clone)]
pub struct VehicleCatalog {
    entries: HashMap<String, VehicleCatalogEntry>,
}

impl VehicleCatalog {
    pub fn load_default() -> Self {
        let mut entries = HashMap::new();
        let vehicles_root = [
            PathBuf::from("assets/vehicles"),
            PathBuf::from("../../assets/vehicles"),
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/vehicles"),
        ]
        .into_iter()
        .find(|p| p.is_dir());
        if let Some(vehicles_root) = vehicles_root
            && let Ok(read_dir) = std::fs::read_dir(&vehicles_root)
        {
            for dir_entry in read_dir.flatten() {
                let path = dir_entry.path();
                if !path.is_dir() {
                    continue;
                }
                let Some(dir_name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let spec_path = path.join(format!("{dir_name}.sector0.json"));
                let geo_path = path.join(format!("{dir_name}.geo.json"));
                if !spec_path.is_file() || !geo_path.is_file() {
                    continue;
                }
                let (Ok(spec_str), Ok(geo_str)) = (
                    std::fs::read_to_string(&spec_path),
                    std::fs::read_to_string(&geo_path),
                ) else {
                    continue;
                };
                match (parse_vehicle_spec(&spec_str), parse_geo_json(&geo_str)) {
                    (Ok(spec), Ok(geo)) => {
                        if let Err(err) = validate_vehicle_against_geo(&spec, &geo) {
                            bevy_log::warn!(
                                ?err,
                                vehicle = dir_name,
                                "skipping vehicle failing geo validation"
                            );
                        } else {
                            let deco = geo.collect_destructible_deco_cubes();
                            let turret_envelope = compute_turret_envelope_local(&spec, &geo);
                            entries.insert(
                                spec.id.clone(),
                                VehicleCatalogEntry {
                                    spec,
                                    geo,
                                    deco,
                                    turret_envelope,
                                },
                            );
                        }
                    }
                    (Err(err), _) | (_, Err(err)) => {
                        bevy_log::warn!(%err, vehicle = dir_name, "skipping malformed vehicle pack");
                    }
                }
            }
        }
        // Always ensure embedded Abrams fallback exists when running from non-repo CWDs (e.g. unit tests).
        if !entries.contains_key("m1a2_sepv3_abrams") {
            match (
                parse_vehicle_spec(ABRAMS_SPEC_FALLBACK),
                parse_geo_json(ABRAMS_GEO_FALLBACK),
            ) {
                (Ok(spec), Ok(geo)) => {
                    let deco = geo.collect_destructible_deco_cubes();
                    let turret_envelope = compute_turret_envelope_local(&spec, &geo);
                    entries.insert(
                        spec.id.clone(),
                        VehicleCatalogEntry {
                            spec,
                            geo,
                            deco,
                            turret_envelope,
                        },
                    );
                }
                (Err(err), _) | (_, Err(err)) => {
                    bevy_log::error!(%err, "failed to load embedded m1a2_sepv3_abrams fallback");
                }
            }
        }
        Self { entries }
    }

    pub fn get(&self, id: &str) -> Option<&VehicleSpec> {
        self.entries.get(id).map(|e| &e.spec)
    }

    pub fn geo(&self, id: &str) -> Option<&GeoModel> {
        self.entries.get(id).map(|e| &e.geo)
    }

    pub fn deco_cubes(&self, id: &str) -> Option<&[DestructibleDecoCube]> {
        self.entries.get(id).map(|e| e.deco.as_slice())
    }

    pub fn turret_envelope(&self, id: &str) -> Option<TurretEnvelopeLocal> {
        self.entries.get(id).and_then(|e| e.turret_envelope)
    }

    pub fn available_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = self.entries.keys().map(String::as_str).collect();
        ids.sort_unstable();
        ids
    }
}

#[derive(Resource)]
pub struct NextIds {
    vehicle: u32,
    projectile: u32,
    smoke: u32,
    npc: u32,
}

impl Default for NextIds {
    fn default() -> Self {
        Self {
            vehicle: 1,
            projectile: 1,
            smoke: 1,
            npc: 1,
        }
    }
}

impl NextIds {
    pub fn alloc_vehicle(&mut self) -> u32 {
        let id = self.vehicle;
        self.vehicle = self.vehicle.wrapping_add(1).max(1);
        id
    }

    pub fn alloc_projectile(&mut self) -> u32 {
        let id = self.projectile;
        self.projectile = self.projectile.wrapping_add(1).max(1);
        id
    }

    pub fn alloc_smoke(&mut self) -> u32 {
        let id = self.smoke;
        self.smoke = self.smoke.wrapping_add(1).max(1);
        id
    }

    pub fn alloc_npc(&mut self) -> u32 {
        let id = self.npc;
        self.npc = self.npc.wrapping_add(1).max(1);
        id
    }
}

#[derive(Resource, Default)]
pub struct VehicleIndex(pub HashMap<u32, Entity>);

#[derive(Debug, Clone)]
pub struct SmokeCloudEntry {
    pub cloud_id: u32,
    pub vehicle_id: u32,
    pub center: glam::DVec3,
    pub velocity: glam::Vec3,
    pub radius_m: f32,
    pub remaining_s: f32,
    pub blocks_thermal: bool,
}

#[derive(Resource, Default)]
pub struct SmokeClouds(pub Vec<SmokeCloudEntry>);

#[derive(Debug, Clone)]
pub struct PlayerControlSnapshot {
    pub player: Entity,
    pub seq: u32,
    pub received_tick: u32,
    pub throttle: f32,
    pub steer: f32,
    pub brake: bool,
    pub aim_world: glam::DVec3,
    pub fire_primary: bool,
    pub fire_secondary: bool,
    pub selected_ammo_slot: u8,
    pub headlights_on: bool,
    pub stabilizer_on: bool,
    pub optic_mode: OpticMode,
    pub optic_zoom_index: u8,
    pub repair_requested: bool,
    pub ess_on: bool,
    pub ir_spotlight_on: bool,
    pub hunter_killer_active: bool,
    pub commander_slew_requested: bool,
    pub commander_aim_world: glam::DVec3,
}

impl PlayerControlSnapshot {
    fn neutral(player: Entity, aim_world: glam::DVec3) -> Self {
        Self {
            player,
            seq: 0,
            received_tick: 0,
            throttle: 0.0,
            steer: 0.0,
            brake: false,
            aim_world,
            fire_primary: false,
            fire_secondary: false,
            selected_ammo_slot: 0,
            headlights_on: false,
            stabilizer_on: true,
            optic_mode: OpticMode::Normal,
            optic_zoom_index: 0,
            repair_requested: false,
            ess_on: false,
            ir_spotlight_on: false,
            hunter_killer_active: false,
            commander_slew_requested: false,
            commander_aim_world: aim_world,
        }
    }
}

#[derive(Component, Debug, Clone)]
pub struct Vehicle {
    pub id: u32,
    pub spec_id: String,
    pub team_id: u8,
    pub chassis: VehicleChassisState,
    pub turret: TurretState,
    pub damage: VehicleDamageState,
    pub deploy: DeployRuntimeState,
    pub want_deploy: bool,
    pub active_charge_index: u8,
    pub indirect_arc: IndirectArc,
    pub manual_salvo_count: u8,
    pub aim_bloom: f32,
    pub himars_pin_locks: Vec<([f64; 3], f32)>,
    pub prev_intact_wheel_count: u8,
    pub pod_reload_active: bool,
    pub pod_reload_progress: f32,
    pub pod_tube_timer_s: f32,
    pub rocket_tube_mask: u64,
    pub last_fire_s: f32,
    pub passive_reload_accum_s: f32,
    pub supply_resupply_accum_s: f32,
    pub mrsi_cooldown_s: f32,
    pub cached_indirect_plan: Option<CachedIndirectPlan>,
    pub active_indirect_order: Option<ActiveIndirectOrder>,
    pub indirect_aim_live_until_s: f32,
    pub indirect_aim_requester: Option<Entity>,
    pub last_pushed_aim_bloom: f32,
    pub last_indirect_solution_push_s: f32,
    pub rocket_fire_seq: usize,
    pub manual_quadrant_target: Option<(f32, f32)>,
    pub manual_quadrant_aim_anchor: Option<glam::DVec3>,
    pub cab_hazard_voice_cd_s: f32,
    pub barrel_heat: Vec<BarrelHeatState>,
    pub weapon_cooldowns_s: Vec<f32>,
    pub loaded_ammo_slot: u8,
    pub selected_ammo_slot: u8,
    pub per_slot_ammo: Vec<u16>,
    pub mg_mag_ammo: Vec<u16>,
    pub mg_reserve_ammo: Vec<u16>,
    pub mg_reload_remaining_s: Vec<f32>,
    pub headlights_on: bool,
    pub stabilizer_on: bool,
    pub ess_active: bool,
    pub ess_emit_timer_s: f32,
    pub ir_spotlight_on: bool,
    pub hunter_killer_active: bool,
    pub hunter_killer_hold_yaw_world: Option<f32>,
    pub hunter_killer_slew_target: Option<glam::DVec3>,
    pub barrel_thud_cooldown_s: f32,
    pub barrel_wall_blocked: bool,
    pub barrel_clear_time_s: f32,
    pub repair_active: bool,
    pub repair_elapsed_s: f32,
    pub repair_duration_s: f32,
    pub wreck_cookoff_timer_s: f32,
    pub optic_mode: OpticMode,
    pub optic_zoom_index: u8,
    pub smoke_charges: u8,
    pub lrf_distance_m: Option<f32>,
    pub lrf_zero_m: Option<f32>,
    pub lrf_target_y: Option<f64>,
    pub lrf_hit_world: Option<glam::DVec3>,
    pub cached_lrf_solution: Option<([i32; 5], f32, u8)>,
    pub seats: BTreeMap<String, Entity>,
    pub driver_control: Option<PlayerControlSnapshot>,
    pub gunner_control: Option<PlayerControlSnapshot>,
    pub rcws_control: Option<PlayerControlSnapshot>,
    pub detached_turret: Option<DetachedTurretState>,
    pub destroyed_deco_mask: u64,
    pub ew_jammer_mounted: bool,
    pub ram_impact_cooldown_s: f32,
    pub turret_yaw_rate_rad_s: f32,
    pub turret_settled: bool,
    pub last_broadcast_hash: u64,
    pub last_broadcast_tick: u32,
    pub tick_counter: u32,
}

impl Vehicle {
    pub(crate) fn remove_occupant(&mut self, player: Entity, seat_id: &str) {
        self.seats.remove(seat_id);
        self.turret_settled = false;
        if self
            .driver_control
            .as_ref()
            .is_some_and(|c| c.player == player)
        {
            self.driver_control = None;
        }
        if self
            .gunner_control
            .as_ref()
            .is_some_and(|c| c.player == player)
        {
            self.gunner_control = None;
        }
        if self
            .rcws_control
            .as_ref()
            .is_some_and(|c| c.player == player)
        {
            self.rcws_control = None;
        }
        if self.indirect_aim_requester == Some(player) || self.seats.is_empty() {
            self.indirect_aim_live_until_s = 0.0;
            self.indirect_aim_requester = None;
            self.himars_pin_locks.clear();
        }
    }

    pub fn new(id: u32, spec: &VehicleSpec, pos: glam::DVec3, yaw_rad: f32) -> Self {
        let n_weapons = spec.weapons.len();
        let smoke_charges = spec.smoke_launchers.iter().map(|s| s.charges).sum();
        let damage = VehicleDamageState::new(spec);
        let total_ammo = damage
            .bustle_ammo_count
            .saturating_add(damage.hull_ammo_count);
        let per_slot_ammo = compute_initial_per_slot_ammo(spec, total_ammo);
        let mg_mag_ammo = spec.weapons.iter().map(|w| w.mag_capacity).collect();
        let mg_reserve_ammo = spec.weapons.iter().map(|w| w.reserve_ammo).collect();
        let wheel_count = spec
            .wheeled
            .as_ref()
            .map_or(0, |w| w.wheels.len().min(usize::from(u8::MAX)) as u8);
        Self {
            id,
            spec_id: spec.id.clone(),
            team_id: TEAM_FRIENDLY,
            chassis: VehicleChassisState::new(spec, pos, yaw_rad),
            turret: TurretState::default(),
            damage,
            deploy: DeployRuntimeState::default(),
            want_deploy: false,
            active_charge_index: default_charge_index(spec),
            indirect_arc: IndirectArc::Low,
            manual_salvo_count: default_salvo_count(spec),
            aim_bloom: 1.0,
            himars_pin_locks: Vec::new(),
            prev_intact_wheel_count: wheel_count,
            pod_reload_active: false,
            pod_reload_progress: 0.0,
            pod_tube_timer_s: 0.0,
            rocket_tube_mask: initial_rocket_tube_mask(spec, total_ammo),
            last_fire_s: 0.0,
            passive_reload_accum_s: 0.0,
            supply_resupply_accum_s: 0.0,
            mrsi_cooldown_s: 0.0,
            cached_indirect_plan: None,
            active_indirect_order: None,
            indirect_aim_live_until_s: 0.0,
            indirect_aim_requester: None,
            last_pushed_aim_bloom: 1.0,
            last_indirect_solution_push_s: 0.0,
            rocket_fire_seq: 0,
            manual_quadrant_target: None,
            manual_quadrant_aim_anchor: None,
            cab_hazard_voice_cd_s: 0.0,
            barrel_heat: vec![BarrelHeatState::default(); n_weapons],
            weapon_cooldowns_s: vec![0.0; n_weapons],
            loaded_ammo_slot: 0,
            selected_ammo_slot: 0,
            per_slot_ammo,
            mg_mag_ammo,
            mg_reserve_ammo,
            mg_reload_remaining_s: vec![0.0; n_weapons],
            headlights_on: false,
            stabilizer_on: true,
            ess_active: false,
            ess_emit_timer_s: 0.0,
            ir_spotlight_on: false,
            hunter_killer_active: false,
            hunter_killer_hold_yaw_world: None,
            hunter_killer_slew_target: None,
            barrel_thud_cooldown_s: 0.0,
            barrel_wall_blocked: false,
            barrel_clear_time_s: 0.0,
            repair_active: false,
            repair_elapsed_s: 0.0,
            repair_duration_s: 0.0,
            wreck_cookoff_timer_s: 3.0,
            optic_mode: OpticMode::Normal,
            optic_zoom_index: 0,
            smoke_charges,
            lrf_distance_m: None,
            lrf_zero_m: None,
            lrf_target_y: None,
            lrf_hit_world: None,
            cached_lrf_solution: None,
            seats: BTreeMap::new(),
            driver_control: None,
            gunner_control: None,
            rcws_control: None,
            detached_turret: None,
            destroyed_deco_mask: 0,
            ew_jammer_mounted: false,
            ram_impact_cooldown_s: 0.0,
            turret_yaw_rate_rad_s: 0.0,
            turret_settled: false,
            last_broadcast_hash: 0,
            last_broadcast_tick: 0,
            tick_counter: 0,
        }
    }

    /// Resets damage, ammo racks, per-slot counts, MG belts, and combat toggles cleanly (for `/s0 repair`).
    pub fn reset_combat_state(&mut self, spec: &VehicleSpec) {
        let n_weapons = spec.weapons.len();
        self.damage = VehicleDamageState::new(spec);
        let total_ammo = self
            .damage
            .bustle_ammo_count
            .saturating_add(self.damage.hull_ammo_count);
        self.per_slot_ammo = compute_initial_per_slot_ammo(spec, total_ammo);
        self.loaded_ammo_slot = 0;
        self.selected_ammo_slot = 0;
        self.deploy = DeployRuntimeState::default();
        self.want_deploy = false;
        self.active_charge_index = default_charge_index(spec);
        self.indirect_arc = IndirectArc::Low;
        self.manual_salvo_count = default_salvo_count(spec);
        self.aim_bloom = 1.0;
        self.himars_pin_locks.clear();
        self.prev_intact_wheel_count = spec
            .wheeled
            .as_ref()
            .map_or(0, |w| w.wheels.len().min(usize::from(u8::MAX)) as u8);
        self.pod_reload_active = false;
        self.pod_reload_progress = 0.0;
        self.pod_tube_timer_s = 0.0;
        self.rocket_tube_mask = initial_rocket_tube_mask(spec, total_ammo);
        self.last_fire_s = (self.tick_counter as f32) * FIXED_TICK_DT_S;
        self.passive_reload_accum_s = 0.0;
        self.supply_resupply_accum_s = 0.0;
        self.mrsi_cooldown_s = 0.0;
        self.cached_indirect_plan = None;
        self.active_indirect_order = None;
        self.indirect_aim_live_until_s = 0.0;
        self.indirect_aim_requester = None;
        self.last_pushed_aim_bloom = 1.0;
        self.last_indirect_solution_push_s = 0.0;
        self.rocket_fire_seq = 0;
        self.manual_quadrant_target = None;
        self.manual_quadrant_aim_anchor = None;
        self.cab_hazard_voice_cd_s = 0.0;
        self.mg_mag_ammo = spec.weapons.iter().map(|w| w.mag_capacity).collect();
        self.mg_reserve_ammo = spec.weapons.iter().map(|w| w.reserve_ammo).collect();
        self.mg_reload_remaining_s = vec![0.0; n_weapons];
        self.barrel_heat = vec![BarrelHeatState::default(); n_weapons];
        self.weapon_cooldowns_s = vec![0.0; n_weapons];
        self.detached_turret = None;
        self.destroyed_deco_mask = 0;
        self.ram_impact_cooldown_s = 0.0;
        self.turret = TurretState::default();
        self.turret_settled = false;
        self.ess_active = false;
        self.ess_emit_timer_s = 0.0;
        self.ir_spotlight_on = false;
        self.hunter_killer_active = false;
        self.hunter_killer_hold_yaw_world = None;
        self.hunter_killer_slew_target = None;
        self.barrel_wall_blocked = false;
        self.barrel_clear_time_s = 0.0;
        self.repair_active = false;
        self.repair_elapsed_s = 0.0;
        self.repair_duration_s = 0.0;
        self.wreck_cookoff_timer_s = 3.0;
        self.lrf_distance_m = None;
        self.lrf_zero_m = None;
        self.lrf_target_y = None;
        self.lrf_hit_world = None;
        self.cached_lrf_solution = None;
        self.last_broadcast_hash = 0;
    }

    pub(crate) fn pick_next_nonempty_slot(&self, preferred: u8) -> Option<u8> {
        let pref = usize::from(preferred);
        if self.per_slot_ammo.get(pref).copied().unwrap_or(0) > 0 {
            return Some(preferred);
        }
        self.per_slot_ammo
            .iter()
            .position(|&count| count > 0)
            .and_then(|idx| u8::try_from(idx).ok())
    }

    pub(crate) fn reconcile_per_slot_ammo(&mut self) {
        let total_racks = self
            .damage
            .bustle_ammo_count
            .saturating_add(self.damage.hull_ammo_count);
        let mut current_sum: u32 = self.per_slot_ammo.iter().map(|&c| u32::from(c)).sum();
        let target = u32::from(total_racks);
        if current_sum <= target {
            return;
        }
        let mut excess = current_sum - target;
        while excess > 0 {
            let mut trimmed_any = false;
            for slot in self.per_slot_ammo.iter_mut().rev() {
                if excess == 0 {
                    break;
                }
                if *slot > 0 {
                    *slot -= 1;
                    excess -= 1;
                    current_sum -= 1;
                    trimmed_any = true;
                }
            }
            if !trimmed_any || current_sum == 0 {
                break;
            }
        }
    }

    pub fn spawn_msg(&self) -> VehicleSpawnMsg {
        VehicleSpawnMsg {
            vehicle_id: self.id,
            spec_id: self.spec_id.clone(),
            pos: self.chassis.pos.to_array(),
            yaw_rad: self.chassis.yaw_rad,
            pitch_rad: self.chassis.pitch_rad,
            roll_rad: self.chassis.roll_rad,
            turret_yaw_rad: self.turret.yaw_rad,
            turret_pitch_rad: self.turret.pitch_rad,
            rcws_yaw_rad: self.turret.rcws_yaw_rad,
            rcws_pitch_rad: self.turret.rcws_pitch_rad,
            team_id: self.team_id,
        }
    }

    pub fn state_msg(&self, spec: &VehicleSpec) -> VehicleStateMsg {
        let reload_progress = spec
            .weapons
            .iter()
            .position(|w| w.role.is_primary())
            .and_then(|idx| {
                let total = (spec.weapons.get(idx)?.reload_time_s
                    * self.damage.firepower_factors().reload_time_mult)
                    .max(0.1);
                let cd = self.weapon_cooldowns_s.get(idx).copied().unwrap_or(0.0);
                Some((1.0 - cd / total).clamp(0.0, 1.0))
            })
            .unwrap_or(1.0);

        let mut flags = self.damage.state_flags();
        if self.headlights_on {
            flags |= FLAG_HEADLIGHTS;
        }
        if self.stabilizer_on {
            flags |= FLAG_STABILIZER;
        }
        if self.ess_active {
            flags |= FLAG_ESS_ACTIVE;
        }
        if self.repair_active {
            flags |= FLAG_REPAIRING;
        }
        if self.ir_spotlight_on {
            flags |= FLAG_IR_SPOTLIGHT;
        }
        if self.hunter_killer_active {
            flags |= FLAG_HUNTER_KILLER;
        }
        let repair_progress = if self.repair_active && self.repair_duration_s > 0.01 {
            (self.repair_elapsed_s / self.repair_duration_s).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mg_reload_progress: Vec<f32> = spec
            .weapons
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let rem = self.mg_reload_remaining_s.get(i).copied().unwrap_or(0.0);
                if rem > 0.0 && w.mag_reload_s > 0.01 {
                    (1.0 - rem / w.mag_reload_s).clamp(0.0, 1.0)
                } else {
                    0.0
                }
            })
            .collect();

        let mut ext_flags = 0_u16;
        match self.deploy.phase {
            DeployPhase::Deploying => ext_flags |= EXT_FLAG_DEPLOYING,
            DeployPhase::Deployed => ext_flags |= EXT_FLAG_DEPLOYED,
            DeployPhase::Undeploying => ext_flags |= EXT_FLAG_UNDEPLOYING,
            DeployPhase::Mobile => {}
        }
        if is_in_cab_hazard(spec, self.turret.yaw_rad, self.turret.pitch_rad) {
            ext_flags |= EXT_FLAG_CAB_HAZARD;
        }
        if let Some(order) = self.active_indirect_order.as_ref() {
            if order.is_mrsi {
                ext_flags |= EXT_FLAG_MRSI_ACTIVE;
            }
            if order.is_salvo {
                ext_flags |= EXT_FLAG_SALVO_ACTIVE;
            }
        }
        if self.pod_reload_active {
            ext_flags |= EXT_FLAG_POD_RELOADING;
        }
        if self.damage.is_fcc_disabled(spec) {
            ext_flags |= EXT_FLAG_FCC_DISABLED;
        }
        if self.damage.is_stabilizer_jack_disabled(spec) {
            ext_flags |= EXT_FLAG_JACK_DISABLED;
        }
        if self.damage.is_rocket_pod_disabled(spec) {
            ext_flags |= EXT_FLAG_POD_DISABLED;
        }
        if self.ew_jammer_mounted {
            ext_flags |= EXT_FLAG_EW_JAMMER_MOUNTED;
        }
        let deploy_progress = if self.deploy.progress.is_finite() {
            self.deploy.progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let steer_angle_rad = if self.chassis.steer_angle_rad.is_finite() {
            self.chassis.steer_angle_rad
        } else {
            0.0
        };
        let pod_reload_progress = if (self.pod_reload_active || self.passive_reload_accum_s > 0.0)
            && self.pod_reload_progress.is_finite()
        {
            self.pod_reload_progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let remaining_salvo_rounds = self
            .active_indirect_order
            .as_ref()
            .map_or(0, ActiveIndirectOrder::remaining_rounds);

        let f32_safe = |x: f32| if x.is_finite() { x } else { 0.0 };
        let f64_safe = |x: f64| if x.is_finite() { x } else { 0.0 };
        VehicleStateMsg {
            vehicle_id: self.id,
            tick: self.tick_counter,
            pos: [
                f64_safe(self.chassis.pos.x),
                f64_safe(self.chassis.pos.y),
                f64_safe(self.chassis.pos.z),
            ],
            vel: [
                f32_safe(self.chassis.vel.x as f32),
                f32_safe(self.chassis.vel.y as f32),
                f32_safe(self.chassis.vel.z as f32),
            ],
            yaw_rad: f32_safe(self.chassis.yaw_rad),
            pitch_rad: f32_safe(self.chassis.pitch_rad),
            roll_rad: f32_safe(self.chassis.roll_rad),
            turret_yaw_rad: f32_safe(self.turret.yaw_rad),
            turret_pitch_rad: f32_safe(self.turret.pitch_rad),
            rcws_yaw_rad: f32_safe(self.turret.rcws_yaw_rad),
            rcws_pitch_rad: f32_safe(self.turret.rcws_pitch_rad),
            gear: self.chassis.gear,
            engine_rpm: f32_safe(self.chassis.rpm),
            left_wheel_offsets: self
                .chassis
                .left_wheel_offsets
                .iter()
                .map(|&v| f32_safe(v))
                .collect(),
            right_wheel_offsets: self
                .chassis
                .right_wheel_offsets
                .iter()
                .map(|&v| f32_safe(v))
                .collect(),
            left_track_distance: f32_safe(self.chassis.left_track_distance),
            right_track_distance: f32_safe(self.chassis.right_track_distance),
            left_slip: f32_safe(self.chassis.left_slip),
            right_slip: f32_safe(self.chassis.right_slip),
            barrel_heat: self.barrel_heat.iter().map(|b| f32_safe(b.heat)).collect(),
            lrf_distance_m: self.lrf_distance_m.filter(|v| v.is_finite()),
            reload_progress,
            crew_swap_timer_s: self.damage.crew_swap_timer_s.filter(|v| v.is_finite()),
            flags,
            selected_ammo_slot: self.selected_ammo_slot,
            bustle_ammo_count: self.damage.bustle_ammo_count,
            hull_ammo_count: self.damage.hull_ammo_count,
            smoke_charges: self.smoke_charges,
            fpe_charges: self.damage.fpe_charges,
            crew_alive_mask: self.damage.crew_alive_mask(),
            module_health: self.damage.module_status_entries(),
            loaded_ammo_slot: self.loaded_ammo_slot,
            per_slot_ammo: self.per_slot_ammo.clone(),
            mg_mag_ammo: self.mg_mag_ammo.clone(),
            mg_reserve_ammo: self.mg_reserve_ammo.clone(),
            mg_reload_progress,
            era_depleted_mask: self.damage.era_depleted_mask(spec),
            repair_progress,
            lrf_zero_m: self.lrf_zero_m.filter(|v| v.is_finite()),
            destroyed_deco_mask: self.destroyed_deco_mask,
            ext_flags,
            deploy_progress,
            steer_angle_rad,
            pod_reload_progress,
            active_charge_index: self.active_charge_index,
            remaining_salvo_rounds,
            rocket_tube_mask: self.rocket_tube_mask,
        }
    }

    pub(crate) fn broadcast_state_hash(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        };
        let qf = |x: f32, s: f32| {
            if x.is_finite() {
                (x * s).round() as i64 as u64
            } else {
                0
            }
        };
        let qd = |x: f64, s: f64| {
            if x.is_finite() {
                (x * s).round() as i64 as u64
            } else {
                0
            }
        };
        mix(qd(self.chassis.pos.x, 1000.0));
        mix(qd(self.chassis.pos.y, 1000.0));
        mix(qd(self.chassis.pos.z, 1000.0));
        mix(qd(self.chassis.vel.x, 200.0));
        mix(qd(self.chassis.vel.y, 200.0));
        mix(qd(self.chassis.vel.z, 200.0));
        mix(qf(self.chassis.yaw_rad, 1000.0));
        mix(qf(self.chassis.pitch_rad, 1000.0));
        mix(qf(self.chassis.roll_rad, 1000.0));
        mix(qf(self.turret.yaw_rad, 1000.0));
        mix(qf(self.turret.pitch_rad, 1000.0));
        mix(qf(self.turret.rcws_yaw_rad, 1000.0));
        mix(qf(self.turret.rcws_pitch_rad, 1000.0));
        mix(qf(self.chassis.steer_angle_rad, 1000.0));
        mix(qf(self.chassis.rpm, 10.0));
        mix(qf(self.deploy.progress, 1000.0));
        mix(qf(self.pod_reload_progress, 1000.0));
        mix(u64::from(self.damage.state_flags()));
        mix(u64::from(self.damage.crew_alive_mask()));
        mix(u64::from(self.damage.bustle_ammo_count));
        mix(u64::from(self.damage.hull_ammo_count));
        mix(self.destroyed_deco_mask);
        mix(self.rocket_tube_mask);
        mix(u64::from(self.smoke_charges));
        mix(u64::from(self.damage.fpe_charges));
        mix(u64::from(self.selected_ammo_slot)
            | (u64::from(self.loaded_ammo_slot) << 8)
            | (u64::from(self.headlights_on) << 16)
            | (u64::from(self.stabilizer_on) << 17)
            | (u64::from(self.ess_active) << 18)
            | (u64::from(self.repair_active) << 19)
            | (u64::from(self.ir_spotlight_on) << 20)
            | (u64::from(self.hunter_killer_active) << 21)
            | (u64::from(self.ew_jammer_mounted) << 22)
            | (u64::from(self.pod_reload_active) << 23)
            | (u64::from(self.detached_turret.is_some()) << 24));
        for m in &self.damage.modules {
            mix(qf(m.hp, 10.0) ^ u64::from(m.destroyed));
        }
        for &cd in &self.weapon_cooldowns_s {
            mix(qf(cd, 20.0));
        }
        for bh in &self.barrel_heat {
            mix(qf(bh.heat, 50.0));
        }
        for &w in &self.chassis.left_wheel_offsets {
            mix(qf(w, 50.0));
        }
        for &w in &self.chassis.right_wheel_offsets {
            mix(qf(w, 50.0));
        }
        h.max(1)
    }
}

fn compute_initial_per_slot_ammo(spec: &VehicleSpec, total_ammo: u16) -> Vec<u16> {
    let Some(main) = spec.weapons.iter().find(|w| w.role.is_primary()) else {
        return Vec::new();
    };
    let n = main
        .ammo_ids
        .len()
        .min(sector0_protocol::limits::MAX_AMMO_SLOTS);
    if n == 0 {
        return Vec::new();
    }
    if main.default_shell_weights.len() == n {
        let weight_sum: u32 = main
            .default_shell_weights
            .iter()
            .map(|&w| u32::from(w))
            .sum();
        if weight_sum == u32::from(total_ammo) {
            return main.default_shell_weights.clone();
        }
        if weight_sum > 0 {
            let mut out = vec![0_u16; n];
            let mut assigned = 0_u16;
            for (i, &w) in main.default_shell_weights.iter().enumerate() {
                let share = (u32::from(total_ammo) * u32::from(w))
                    .checked_div(weight_sum)
                    .unwrap_or(0) as u16;
                out[i] = share;
                assigned = assigned.saturating_add(share);
            }
            out[0] = out[0].saturating_add(total_ammo.saturating_sub(assigned));
            return out;
        }
    }
    let base = total_ammo / (n as u16);
    let rem = total_ammo % (n as u16);
    let mut out = vec![base; n];
    out[0] = out[0].saturating_add(rem);
    out
}

pub(crate) fn build_seat_occupancy_msg_from_lookup(
    v: &Vehicle,
    net_id_of: impl Fn(Entity) -> Option<u32>,
) -> SeatOccupancyMsg {
    let occupants = v
        .seats
        .iter()
        .filter_map(|(seat_id, &player_entity)| {
            let player_entity_id = net_id_of(player_entity)?;
            Some(SeatOccupantEntry {
                seat_id: seat_id.clone(),
                player_entity_id,
            })
        })
        .collect();
    SeatOccupancyMsg {
        vehicle_id: v.id,
        occupants,
    }
}

#[derive(Component, Debug, Clone)]
pub struct VehicleOccupant {
    pub vehicle_entity: Entity,
    pub vehicle_id: u32,
    pub seat_id: String,
    pub role: SeatRole,
}

pub const MAX_STRATEGIC_STREAM_RADIUS: u8 = 24;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrategicCameraView {
    pub center: SectionPos,
    pub radius: u8,
}

#[derive(Component, Debug, Clone, Copy)]
struct StrategicBodyAnchor {
    pos: DVec3,
    grace_ticks: u8,
}

const STRATEGIC_BODY_ANCHOR_GRACE_TICKS: u8 = 40;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct StrategicViewAnchor(Entity);

/// Returns the block's collision top offset `0.0 < h <= 1.0` for solid blocks (supporting slabs,
/// stairs, snow layers, paths), `-2.0` for water, or `-1.0` for air/passable/unloaded/broken blocks.
#[inline]
pub fn block_top_or_water(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: Option<&HashSet<[i32; 3]>>,
    x: i32,
    y: i32,
    z: i32,
) -> f32 {
    if tick_broken.is_some_and(|set| !set.is_empty() && set.contains(&[x, y, z])) {
        return -1.0;
    }
    let Ok(state_id) = view.block(BlockPos::new(x, y, z)) else {
        return -1.0;
    };
    if state_id == BlockStateId::AIR {
        return -1.0;
    }
    let state = blocks.0.state(state_id);
    let boxes = blocks.0.shape(state.collision_shape);
    if !boxes.is_empty() {
        let mut max_y = 0.0_f32;
        for b in boxes {
            max_y = max_y.max(b.max.y as f32);
        }
        if max_y > 1e-3 {
            return max_y.min(1.0);
        }
    }
    if blocks
        .0
        .owner(state_id)
        .is_some_and(|entry| entry.identifier.path() == "water")
    {
        return -2.0;
    }
    -1.0
}

pub struct McrsWorldVoxelQuery<'a> {
    pub view: &'a DimensionView<'a>,
    pub blocks: &'a Blocks,
    pub tick_broken: Option<&'a HashSet<[i32; 3]>>,
}

impl McrsWorldVoxelQuery<'_> {
    #[inline]
    fn top_or_water(&self, x: i32, y: i32, z: i32) -> f32 {
        block_top_or_water(self.view, self.blocks, self.tick_broken, x, y, z)
    }
}

impl VoxelSolidQuery for McrsWorldVoxelQuery<'_> {
    fn surface_height_below(&self, x: f64, y_start: f64, z: f64, max_drop: f64) -> Option<f64> {
        if !x.is_finite()
            || !y_start.is_finite()
            || !z.is_finite()
            || !max_drop.is_finite()
            || max_drop < 0.0
        {
            return None;
        }
        let bx = x.floor() as i32;
        let bz = z.floor() as i32;
        let top_y = y_start.floor() as i32;
        let min_y = (y_start - max_drop).floor() as i32;
        let mut above_solid = self.top_or_water(bx, top_y + 1, bz) > 0.0;
        for by in (min_y..=top_y).rev() {
            let top_off = self.top_or_water(bx, by, bz);
            let cur_solid = top_off > 0.0;
            if cur_solid && !above_solid {
                let col_top = f64::from(by) + f64::from(top_off);
                if col_top <= y_start + 1e-4 && y_start - col_top <= max_drop + 1e-4 {
                    return Some(col_top);
                }
            }
            above_solid = cur_solid;
        }
        None
    }

    fn is_solid(&self, x: i32, y: i32, z: i32) -> bool {
        self.top_or_water(x, y, z) > 0.0
    }

    fn surface_grip(&self, x: i32, y: i32, z: i32) -> SurfaceGripClass {
        if self
            .tick_broken
            .is_some_and(|set| !set.is_empty() && set.contains(&[x, y, z]))
        {
            return SurfaceGripClass::Dirt;
        }
        let Ok(state_id) = self.view.block(BlockPos::new(x, y, z)) else {
            return SurfaceGripClass::Dirt;
        };
        if state_id == BlockStateId::AIR {
            return SurfaceGripClass::Dirt;
        }
        let name = self
            .blocks
            .0
            .owner(state_id)
            .map_or("dirt", |entry| entry.identifier.path());
        classify_surface_grip(name)
    }

    fn water_surface_y(&self, x: f64, y_start: f64, z: f64) -> Option<f64> {
        if !x.is_finite() || !y_start.is_finite() || !z.is_finite() {
            return None;
        }
        let bx = x.floor() as i32;
        let bz = z.floor() as i32;
        let lo = y_start.floor() as i32;
        for by in (lo..=lo + 2).rev() {
            if self.top_or_water(bx, by, bz) == -2.0 {
                return Some(f64::from(by) + 0.88);
            }
        }
        None
    }
}

const SOLID_CACHE_LEN: usize = 2048;
const GRIP_CACHE_LEN: usize = 512;

#[derive(Clone, Copy)]
struct SolidCacheEntry {
    x: i32,
    y: i32,
    z: i32,
    top_y_off: f32,
    generation: u32,
}

impl SolidCacheEntry {
    const EMPTY: Self = Self {
        x: 0,
        y: 0,
        z: 0,
        top_y_off: -1.0,
        generation: 0,
    };
}

#[derive(Clone, Copy)]
struct GripCacheEntry {
    x: i32,
    y: i32,
    z: i32,
    grip: SurfaceGripClass,
    generation: u32,
}

impl GripCacheEntry {
    const EMPTY: Self = Self {
        x: 0,
        y: 0,
        z: 0,
        grip: SurfaceGripClass::Dirt,
        generation: 0,
    };
}

pub struct StepVoxelCaches {
    solid: Vec<SolidCacheEntry>,
    grip: Vec<GripCacheEntry>,
    generation: u32,
}

impl Default for StepVoxelCaches {
    fn default() -> Self {
        Self {
            solid: vec![SolidCacheEntry::EMPTY; SOLID_CACHE_LEN],
            grip: vec![GripCacheEntry::EMPTY; GRIP_CACHE_LEN],
            generation: 1,
        }
    }
}

impl StepVoxelCaches {
    #[inline]
    fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.solid.fill(SolidCacheEntry::EMPTY);
            self.grip.fill(GripCacheEntry::EMPTY);
            self.generation = 1;
        }
    }
}

/// Per-tick generation-stamped direct-mapped cache over [`McrsWorldVoxelQuery`] eliminating
/// duplicate `DimensionView::block` and surface-grip lookups across multi-probe wheel substeps.
struct CachedMcrsVoxelQuery<'a, 'c> {
    inner: McrsWorldVoxelQuery<'a>,
    caches: RefCell<&'c mut StepVoxelCaches>,
}

impl<'a, 'c> CachedMcrsVoxelQuery<'a, 'c> {
    #[inline]
    fn new(inner: McrsWorldVoxelQuery<'a>, caches: &'c mut StepVoxelCaches) -> Self {
        Self {
            inner,
            caches: RefCell::new(caches),
        }
    }

    #[inline]
    fn top_or_water(&self, x: i32, y: i32, z: i32) -> f32 {
        let slot = ((x.wrapping_mul(73_856_093)
            ^ y.wrapping_mul(19_349_663)
            ^ z.wrapping_mul(83_492_791)) as usize)
            & (SOLID_CACHE_LEN - 1);
        let mut caches = self.caches.borrow_mut();
        let cur_gen = caches.generation;
        let entry = caches.solid[slot];
        if entry.generation == cur_gen && entry.x == x && entry.y == y && entry.z == z {
            return entry.top_y_off;
        }
        let top_y_off = self.inner.top_or_water(x, y, z);
        caches.solid[slot] = SolidCacheEntry {
            x,
            y,
            z,
            top_y_off,
            generation: cur_gen,
        };
        top_y_off
    }
}

impl VoxelSolidQuery for CachedMcrsVoxelQuery<'_, '_> {
    fn surface_height_below(&self, x: f64, y_start: f64, z: f64, max_drop: f64) -> Option<f64> {
        if !x.is_finite()
            || !y_start.is_finite()
            || !z.is_finite()
            || !max_drop.is_finite()
            || max_drop < 0.0
        {
            return None;
        }
        let bx = x.floor() as i32;
        let bz = z.floor() as i32;
        let top_y = y_start.floor() as i32;
        let min_y = (y_start - max_drop).floor() as i32;
        let mut above_solid = self.top_or_water(bx, top_y + 1, bz) > 0.0;
        for by in (min_y..=top_y).rev() {
            let top_off = self.top_or_water(bx, by, bz);
            let cur_solid = top_off > 0.0;
            if cur_solid && !above_solid {
                let col_top = f64::from(by) + f64::from(top_off);
                if col_top <= y_start + 1e-4 && y_start - col_top <= max_drop + 1e-4 {
                    return Some(col_top);
                }
            }
            above_solid = cur_solid;
        }
        None
    }

    #[inline]
    fn is_solid(&self, x: i32, y: i32, z: i32) -> bool {
        self.top_or_water(x, y, z) > 0.0
    }

    #[inline]
    fn surface_grip(&self, x: i32, y: i32, z: i32) -> SurfaceGripClass {
        let slot = ((x.wrapping_mul(73_856_093)
            ^ y.wrapping_mul(19_349_663)
            ^ z.wrapping_mul(83_492_791)) as usize)
            & (GRIP_CACHE_LEN - 1);
        let mut caches = self.caches.borrow_mut();
        let cur_gen = caches.generation;
        let entry = caches.grip[slot];
        if entry.generation == cur_gen && entry.x == x && entry.y == y && entry.z == z {
            return entry.grip;
        }
        let grip = self.inner.surface_grip(x, y, z);
        caches.grip[slot] = GripCacheEntry {
            x,
            y,
            z,
            grip,
            generation: cur_gen,
        };
        grip
    }

    #[inline]
    fn water_surface_y(&self, x: f64, y_start: f64, z: f64) -> Option<f64> {
        if !x.is_finite() || !y_start.is_finite() || !z.is_finite() {
            return None;
        }
        let bx = x.floor() as i32;
        let bz = z.floor() as i32;
        let lo = y_start.floor() as i32;
        for by in (lo..=lo + 2).rev() {
            if self.top_or_water(bx, by, bz) == -2.0 {
                return Some(f64::from(by) + 0.88);
            }
        }
        None
    }
}

type VehiclePlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        &'static mut Transform,
        &'static mut TeleportState,
        Option<&'static VehicleOccupant>,
        Option<&'static PlayerMedical>,
    ),
    With<Player>,
>;

type StepVehiclePlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        &'static mut Transform,
        &'static mut TeleportState,
        Option<&'static VehicleOccupant>,
        Option<&'static PlayerMedical>,
        Option<&'static PlayerPostureState>,
        Option<&'static crate::weapon_plugin::PlayerStanceServerState>,
        Option<&'static StrategicCameraView>,
    ),
    With<Player>,
>;

type SeatedPoseQuery<'w, 's> = Query<
    'w,
    's,
    (&'static PlayerMedical, &'static mut Pose),
    (With<Player>, With<VehicleOccupant>),
>;

type StrategicViewPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Option<&'static StrategicCameraView>,
        &'static mut SentChunkView,
        &'static Transform,
        &'static PlayerViewDistance,
        &'static InDimension,
        &'static Owner,
        Option<&'static PlayerMedical>,
    ),
    With<Player>,
>;

#[allow(clippy::too_many_arguments)]
pub fn spawn_vehicle(
    commands: &mut Commands,
    catalog: &VehicleCatalog,
    next_ids: &mut NextIds,
    index: &mut VehicleIndex,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    spec_id: &str,
    pos: glam::DVec3,
    yaw_rad: f32,
) -> Option<u32> {
    spawn_vehicle_with_team(
        commands,
        catalog,
        next_ids,
        index,
        packets,
        sessions,
        spec_id,
        pos,
        yaw_rad,
        TEAM_FRIENDLY,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_vehicle_with_team(
    commands: &mut Commands,
    catalog: &VehicleCatalog,
    next_ids: &mut NextIds,
    index: &mut VehicleIndex,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    spec_id: &str,
    pos: glam::DVec3,
    yaw_rad: f32,
    team_id: u8,
) -> Option<u32> {
    let spec = catalog.get(spec_id)?;
    let id = next_ids.alloc_vehicle();
    let mut vehicle = Vehicle::new(id, spec, pos, yaw_rad);
    vehicle.team_id = team_id;
    let spawn_msg = vehicle.spawn_msg();
    let entity = commands.spawn(vehicle).id();
    index.0.insert(id, entity);
    broadcast_sector0(
        packets,
        sessions.iter().copied(),
        &ServerMessage::VehicleSpawn(spawn_msg),
    );
    Some(id)
}

#[derive(Clone, Default)]
pub struct Sector0VehiclePlugin;

impl Plugin for Sector0VehiclePlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            sub_app.insert_resource(VehicleCatalog::load_default());
            sub_app.init_resource::<NextIds>();
            sub_app.init_resource::<VehicleIndex>();
            sub_app.init_resource::<SmokeClouds>();
            sub_app.init_resource::<crate::net_bridge::environment::EnvironmentClock>();
            sub_app.init_resource::<crate::net_bridge::environment::PendingSmokeRipples>();
            sub_app.init_resource::<crate::net_bridge::trails::Ledger>();
            #[cfg(debug_assertions)]
            if crate::qa_local::Config::from_env().clouds > 0 {
                sub_app.add_systems(
                    FixedUpdate,
                    crate::qa_local::preview
                        .in_set(TickSet::Simulate)
                        .after(clamp_seated_players)
                        .before(step_smoke_clouds),
                );
            }
            sub_app.add_systems(
                FixedPreUpdate,
                filter_seated_player_inbound_packets
                    .after(DimInboxDrain::After)
                    .before(InboundDispatch),
            );
            sub_app.add_systems(
                FixedUpdate,
                guard_strategic_camera_operator_position
                    .in_set(TickSet::ClientInput)
                    .after(process_movement),
            );
            sub_app.add_systems(
                FixedUpdate,
                (
                    send_existing_vehicles_to_joined_players,
                    process_vehicle_client_packets,
                    step_vehicles,
                    clamp_seated_players,
                    step_smoke_clouds,
                    crate::net_bridge::trails::publish,
                    step_tactical_intel,
                )
                    .chain()
                    .in_set(TickSet::Simulate)
                    .after(process_movement),
            );
            sub_app.add_systems(
                FixedUpdate,
                crate::net_bridge::environment::publish
                    .in_set(TickSet::Simulate)
                    .after(step_smoke_clouds)
                    .after(crate::weapon_plugin::step_small_arms_bullets)
                    .after(crate::ballistics_plugin::step_projectiles)
                    .after(crate::destruct_plugin::process_explosions),
            );
            sub_app.add_systems(
                FixedUpdate,
                override_seated_player_pose
                    .after(PoseSystems::Select)
                    .before(PoseSystems::Publish),
            );
            sub_app.add_systems(
                FixedUpdate,
                sync_strategic_view_anchors.in_set(TickSet::WorldWrite),
            );
            sub_app.add_systems(
                FixedUpdate,
                override_strategic_camera_chunk_view
                    .in_set(TickSet::Project)
                    .after(SectionEntitySet),
            );
        });
    }
}

fn blocked_seated_packet_ids() -> &'static [i32; 6] {
    static IDS: OnceLock<[i32; 6]> = OnceLock::new();
    IDS.get_or_init(|| {
        const NAMES: [&str; 6] = [
            "player_action",
            "use_item_on",
            "use_item",
            "attack",
            "interact",
            "punch",
        ];
        let mut ids = [-1_i32; 6];
        for (dst, name) in ids.iter_mut().zip(NAMES) {
            if let Some(id) = row_of(game_serverbound::NAMES, name) {
                *dst = id;
            }
        }
        ids
    })
}

/// Authoritative server-side anti-mining/interaction filter for seated vehicle occupants.
/// Drops vanilla block break/place/use/attack/interact/punch packets before `InboundDispatch`
/// triggers MCRS observers, without forking `mcrs`.
fn filter_seated_player_inbound_packets(
    mut messages: ResMut<Messages<InboundPlayerPacket>>,
    mut cursor: Local<MessageCursor<InboundPlayerPacket>>,
    seated: Query<&Owner, (With<Player>, With<VehicleOccupant>)>,
) {
    if seated.is_empty() {
        let _ = cursor.read(&messages).count();
        return;
    }
    let unread: Vec<InboundPlayerPacket> = cursor.read(&messages).cloned().collect();
    if unread.is_empty() {
        return;
    }
    let seated_sessions: HashSet<PlayerSession> = seated.iter().map(|o| o.0).collect();
    let blocked = blocked_seated_packet_ids();
    let any_blocked = unread
        .iter()
        .any(|p| seated_sessions.contains(&p.session) && blocked.contains(&p.id));
    if !any_blocked {
        return;
    }
    let kept: Vec<InboundPlayerPacket> = unread
        .into_iter()
        .filter(|p| !(seated_sessions.contains(&p.session) && blocked.contains(&p.id)))
        .collect();
    messages.clear();
    messages.write_batch(kept);
    // Advance cursor past re-written packets so they are not re-evaluated on subsequent ticks.
    let _ = cursor.read(&messages).count();
}

fn send_existing_vehicles_to_joined_players(
    joined: Query<&Owner, (With<Player>, Added<Player>)>,
    all_owners: Query<&Owner>,
    catalog: Res<VehicleCatalog>,
    vehicles: Query<&Vehicle>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    for &Owner(session) in &joined {
        for v in &vehicles {
            send_sector0_to_player(
                &mut packets,
                session,
                &ServerMessage::VehicleSpawn(v.spawn_msg()),
            );
            let occ_msg = build_seat_occupancy_msg_from_lookup(v, |e| {
                all_owners
                    .get(e)
                    .ok()
                    .map(|o| player_network_id(o.0) as u32)
            });
            send_sector0_to_player(
                &mut packets,
                session,
                &ServerMessage::SeatOccupancy(occ_msg),
            );
            if let Some(spec) = catalog.get(&v.spec_id) {
                send_sector0_to_player(
                    &mut packets,
                    session,
                    &ServerMessage::VehicleState(v.state_msg(spec)),
                );
            }
            if let Some(detached) = v.detached_turret {
                send_sector0_to_player(
                    &mut packets,
                    session,
                    &ServerMessage::TurretDetach(TurretDetachMsg {
                        vehicle_id: v.id,
                        pos: detached.pos.to_array(),
                        linear_vel: detached.linear_vel.to_array(),
                        angular_vel: detached.angular_vel.to_array(),
                        yaw_rad: detached.yaw_rad,
                        pitch_rad: detached.pitch_rad,
                        roll_rad: detached.roll_rad,
                    }),
                );
            }
        }
    }
}

fn slice_to_wheel_offsets_7(src: &[f32]) -> [f32; 7] {
    let mut out = [0.0_f32; 7];
    for (dst, &val) in out.iter_mut().zip(src.iter()) {
        *dst = if val.is_finite() { val } else { 0.0 };
    }
    out
}

pub(crate) fn compute_vehicle_bones(
    geo: &GeoModel,
    spec: &VehicleSpec,
    v: &Vehicle,
) -> BoneWorldTransforms {
    let mut bones = BoneWorldTransforms::from_vehicle_pose_with_extras(
        geo,
        spec,
        v.chassis.pos,
        v.chassis.rotation(),
        v.turret.yaw_rad,
        v.turret.pitch_rad,
        v.turret.rcws_yaw_rad,
        v.turret.rcws_pitch_rad,
        BonePoseExtras {
            deploy_progress: v.deploy.progress,
            steer_angle_rad: v.chassis.steer_angle_rad,
            wheel_offsets_left_u: slice_to_wheel_offsets_7(&v.chassis.left_wheel_offsets),
            wheel_offsets_right_u: slice_to_wheel_offsets_7(&v.chassis.right_wheel_offsets),
        },
    );
    if v.damage.turret_detached {
        bones.remove_bone_subtree(geo, &spec.turret.yaw_bone);
    }
    bones
}

fn bone_pivot_world(
    geo: &GeoModel,
    bones: &BoneWorldTransforms,
    bone_name: &str,
) -> Option<glam::DVec3> {
    let bone = geo.find_bone(bone_name)?;
    let mat = bones.get(bone_name)?;
    let pt = mat.transform_point3(glam::Vec3::from_array(bone.pivot));
    pt.is_finite()
        .then(|| glam::DVec3::new(f64::from(pt.x), f64::from(pt.y), f64::from(pt.z)))
}

fn optic_sight_world_pos(
    spec: &VehicleSpec,
    bones: &BoneWorldTransforms,
    optic: &sector0_data::vehicle::OpticDef,
) -> Option<glam::DVec3> {
    // Use `yaw_bone` when optic is mounted on `pitch_bone` so FCS gun elevation never shifts the sight anchor.
    let bone_name = if optic.parent_bone == spec.turret.pitch_bone {
        &spec.turret.yaw_bone
    } else {
        &optic.parent_bone
    };
    let pt = bones
        .get(bone_name)
        .or_else(|| bones.get(&optic.parent_bone))?
        .transform_point3(glam::Vec3::from_array(optic.pos));
    pt.is_finite()
        .then(|| glam::DVec3::new(f64::from(pt.x), f64::from(pt.y), f64::from(pt.z)))
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct BarrelSweepSegment {
    pub start: glam::DVec3,
    pub end: glam::DVec3,
    pub turret_pivot: glam::DVec3,
    pub turret_yaw_rate_rad_s: f32,
}

fn wrap_angle_pi(angle: f32) -> f32 {
    if !angle.is_finite() {
        return 0.0;
    }
    let wrapped = (f64::from(angle) + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU)
        - std::f64::consts::PI;
    (wrapped as f32).clamp(-std::f32::consts::PI, std::f32::consts::PI)
}

pub(crate) fn closest_point_on_segment_xz(
    a: glam::DVec3,
    b: glam::DVec3,
    p: glam::DVec3,
) -> (glam::DVec3, f64) {
    let ab_x = b.x - a.x;
    let ab_z = b.z - a.z;
    let denom = ab_x * ab_x + ab_z * ab_z;
    let t = if denom > 1e-8 {
        (((p.x - a.x) * ab_x + (p.z - a.z) * ab_z) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (a.lerp(b, t), t)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn main_barrel_world_segment_at(
    geo: &GeoModel,
    spec: &VehicleSpec,
    chassis_pos: glam::DVec3,
    chassis_rot: glam::Quat,
    turret_yaw_rad: f32,
    turret_pitch_rad: f32,
    rcws_yaw_rad: f32,
    rcws_pitch_rad: f32,
) -> Option<(glam::DVec3, glam::DVec3, glam::DVec3)> {
    let cannon = spec.weapons.iter().find(|w| w.role.has_barrel_recoil())?;
    let extras = BonePoseExtras::default();
    let mat = BoneWorldTransforms::single_bone_world_mat(
        geo,
        spec,
        &cannon.parent_bone,
        chassis_pos,
        chassis_rot,
        turret_yaw_rad,
        turret_pitch_rad,
        rcws_yaw_rad,
        rcws_pitch_rad,
        &extras,
    )?;
    let muzzle = cannon.muzzle_pos;
    // Start barrel collision directly at the barrel bone pivot so long guns (e.g. L/55A1) have zero gap.
    let start_z = geo
        .find_bone(&cannon.parent_bone)
        .map(|b| b.pivot[2])
        .unwrap_or(-28.0);
    let p_start = mat.transform_point3(glam::Vec3::new(muzzle[0], muzzle[1], start_z));
    let p_end = mat.transform_point3(glam::Vec3::from_array(muzzle));
    if !p_start.is_finite() || !p_end.is_finite() {
        return None;
    }
    let turret_pivot = geo
        .find_bone(&spec.turret.yaw_bone)
        .and_then(|yb| {
            BoneWorldTransforms::single_bone_world_mat(
                geo,
                spec,
                &spec.turret.yaw_bone,
                chassis_pos,
                chassis_rot,
                turret_yaw_rad,
                turret_pitch_rad,
                rcws_yaw_rad,
                rcws_pitch_rad,
                &extras,
            )
            .map(|ym| ym.transform_point3(glam::Vec3::from_array(yb.pivot)))
        })
        .filter(|pt| pt.is_finite())
        .map(|pt| glam::DVec3::new(f64::from(pt.x), f64::from(pt.y), f64::from(pt.z)))
        .unwrap_or(chassis_pos);
    Some((p_start.as_dvec3(), p_end.as_dvec3(), turret_pivot))
}

pub(crate) fn vehicle_barrel_sweep_segment(
    geo: &GeoModel,
    spec: &VehicleSpec,
    v: &Vehicle,
) -> Option<BarrelSweepSegment> {
    if v.damage.turret_detached {
        return None;
    }
    let (start, end, turret_pivot) = main_barrel_world_segment_at(
        geo,
        spec,
        v.chassis.pos,
        v.chassis.rotation(),
        v.turret.yaw_rad,
        v.turret.pitch_rad,
        v.turret.rcws_yaw_rad,
        v.turret.rcws_pitch_rad,
    )?;
    Some(BarrelSweepSegment {
        start,
        end,
        turret_pivot,
        turret_yaw_rate_rad_s: v.turret_yaw_rate_rad_s,
    })
}

#[derive(Debug, Clone, Copy)]
struct BarrelObstacleObb {
    /// Owning vehicle ID (`0` for detached turrets so any tank's barrel collides with them).
    owner_vehicle_id: u32,
    center: glam::DVec3,
    inv_rot: glam::Quat,
    half: glam::Vec3,
}

fn point_inside_barrel_obstacles(obstacles: &[BarrelObstacleObb], point: glam::DVec3) -> bool {
    for obs in obstacles {
        let rel = (point - obs.center).as_vec3();
        let loc = obs.inv_rot * rel;
        if loc.x.abs() <= obs.half.x && loc.y.abs() <= obs.half.y && loc.z.abs() <= obs.half.z {
            return true;
        }
    }
    false
}

#[derive(Debug, Clone, Copy)]
struct BarrelHitInfo {
    hits: u32,
    max_obstacle_top_y: f64,
    hit_obb: bool,
}

impl Default for BarrelHitInfo {
    fn default() -> Self {
        Self {
            hits: 0,
            max_obstacle_top_y: f64::NEG_INFINITY,
            hit_obb: false,
        }
    }
}

fn inspect_barrel_block_hits(
    world_query: &impl VoxelSolidQuery,
    nearby_obstacles: &[BarrelObstacleObb],
    start: glam::DVec3,
    end: glam::DVec3,
) -> BarrelHitInfo {
    let seg = end - start;
    let len = seg.length();
    if !len.is_finite() || len < 0.1 {
        return BarrelHitInfo::default();
    }
    let dir = (seg / len).as_vec3();
    let ref_up = if dir.y.abs() < 0.95 {
        glam::Vec3::Y
    } else {
        glam::Vec3::X
    };
    let side = dir.cross(ref_up).normalize_or_zero();
    let perp_up = side.cross(dir).normalize_or_zero();
    let r = f64::from(BARREL_BLOCK_PROBE_RADIUS_M);
    let offsets = [
        glam::DVec3::ZERO,
        side.as_dvec3() * r,
        -side.as_dvec3() * r,
        perp_up.as_dvec3() * r,
        -perp_up.as_dvec3() * r,
    ];

    let steps = ((len / 0.22).ceil() as usize).clamp(8, 28);
    let mut info = BarrelHitInfo::default();
    for i in 1..=steps {
        // Skip t=0 (mantlet face) so the turret cheek never snags against overhead foliage/roof edges.
        let t = 0.08 + 0.92 * (i as f64 / steps as f64);
        let c = start.lerp(end, t);
        for off in &offsets {
            let p = c + *off;
            let bx = p.x.floor() as i32;
            let by = p.y.floor() as i32;
            let bz = p.z.floor() as i32;
            let solid_voxel = world_query.is_solid(bx, by, bz);
            let hit_obb = point_inside_barrel_obstacles(nearby_obstacles, p);
            if solid_voxel || hit_obb {
                info.hits += 1;
                if hit_obb {
                    info.hit_obb = true;
                }
                if solid_voxel {
                    // Walk contiguous solid blocks upward so 1-2 block parapets/berms under an
                    // overhead gap stay distinct from >= 3-block tall building walls.
                    let mut top_by = by.saturating_add(1);
                    let top_limit = by.saturating_add(5);
                    while top_by < top_limit && world_query.is_solid(bx, top_by, bz) {
                        top_by = top_by.saturating_add(1);
                    }
                    info.max_obstacle_top_y = info.max_obstacle_top_y.max(f64::from(top_by));
                }
            }
        }
    }
    info
}

fn count_barrel_block_hits(
    world_query: &impl VoxelSolidQuery,
    nearby_obstacles: &[BarrelObstacleObb],
    start: glam::DVec3,
    end: glam::DVec3,
) -> u32 {
    let seg = end - start;
    let len = seg.length();
    if !len.is_finite() || len < 0.1 {
        return 0;
    }
    let dir = (seg / len).as_vec3();
    let ref_up = if dir.y.abs() < 0.95 {
        glam::Vec3::Y
    } else {
        glam::Vec3::X
    };
    let side = dir.cross(ref_up).normalize_or_zero();
    let perp_up = side.cross(dir).normalize_or_zero();
    let r = f64::from(BARREL_BLOCK_PROBE_RADIUS_M);
    let offsets = [
        glam::DVec3::ZERO,
        side.as_dvec3() * r,
        -side.as_dvec3() * r,
        perp_up.as_dvec3() * r,
        -perp_up.as_dvec3() * r,
    ];

    let steps = ((len / 0.22).ceil() as usize).clamp(8, 28);
    let mut hits = 0_u32;
    for i in 1..=steps {
        // Skip t=0 (mantlet face) so the turret cheek never snags against overhead foliage/roof edges.
        let t = 0.08 + 0.92 * (i as f64 / steps as f64);
        let c = start.lerp(end, t);
        for off in &offsets {
            let p = c + *off;
            let bx = p.x.floor() as i32;
            let by = p.y.floor() as i32;
            let bz = p.z.floor() as i32;
            if world_query.is_solid(bx, by, bz)
                || point_inside_barrel_obstacles(nearby_obstacles, p)
            {
                hits += 1;
            }
        }
    }
    hits
}

#[derive(Debug, Clone, Copy)]
enum BarrelBlockOutcome {
    Clear,
    Blocked { thud: Option<(glam::DVec3, f32)> },
}

#[allow(clippy::too_many_arguments)]
fn resolve_barrel_block_collision(
    world_query: &impl VoxelSolidQuery,
    obstacles: &[BarrelObstacleObb],
    geo: &GeoModel,
    spec: &VehicleSpec,
    v: &mut Vehicle,
    old_yaw: f32,
    old_pitch: f32,
    can_deflect: bool,
) -> BarrelBlockOutcome {
    if v.damage.turret_detached {
        return BarrelBlockOutcome::Clear;
    }
    let self_id = v.id;
    let chassis_pos = v.chassis.pos;
    let chassis_rot = v.chassis.rotation();
    let rcws_yaw = v.turret.rcws_yaw_rad;
    let rcws_pitch = v.turret.rcws_pitch_rad;

    // Pre-filter OBB obstacles once per tank to avoid O(N^2) per-sample quaternion checks in clustered armor.
    let nearby_obstacles: Vec<BarrelObstacleObb> = obstacles
        .iter()
        .copied()
        .filter(|obs| {
            if obs.owner_vehicle_id == self_id {
                return false;
            }
            let max_r = 9.0 + f64::from(obs.half.x.max(obs.half.z));
            let dx = obs.center.x - chassis_pos.x;
            let dz = obs.center.z - chassis_pos.z;
            dx * dx + dz * dz <= max_r * max_r
        })
        .collect();

    const LIFT_CLEARANCE_MARGIN_RAD: f32 = 0.004;
    const PITCH_STEP_HYSTERESIS_RAD: f32 = 0.010;

    let hits_at = |yaw: f32, pitch: f32| -> u32 {
        let Some((s, e, _)) = main_barrel_world_segment_at(
            geo,
            spec,
            chassis_pos,
            chassis_rot,
            yaw,
            pitch,
            rcws_yaw,
            rcws_pitch,
        ) else {
            return 0;
        };
        count_barrel_block_hits(world_query, &nearby_obstacles, s, e)
    };
    let inspect_at = |yaw: f32, pitch: f32| -> BarrelHitInfo {
        let Some((s, e, _)) = main_barrel_world_segment_at(
            geo,
            spec,
            chassis_pos,
            chassis_rot,
            yaw,
            pitch,
            rcws_yaw,
            rcws_pitch,
        ) else {
            return BarrelHitInfo::default();
        };
        inspect_barrel_block_hits(world_query, &nearby_obstacles, s, e)
    };

    // Binary-searches the lowest clear pitch in `[lo, max_hi]` (caller guarantees `hits_at(yaw, max_hi) == 0`)
    // and adds `LIFT_CLEARANCE_MARGIN_RAD` only if that padded angle is still collision-free.
    let find_clear_pitch = |yaw: f32, mut lo: f32, max_hi: f32, iters: usize| -> f32 {
        let mut hi = max_hi;
        for _ in 0..iters {
            let mid = 0.5 * (lo + hi);
            if hits_at(yaw, mid) == 0 {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        let lifted = (hi + LIFT_CLEARANCE_MARGIN_RAD).min(max_hi);
        if hits_at(yaw, lifted) == 0 {
            lifted
        } else {
            hi
        }
    };

    let cand_yaw = v.turret.yaw_rad;
    let cand_pitch = v.turret.pitch_rad;
    if hits_at(cand_yaw, cand_pitch) == 0 {
        return BarrelBlockOutcome::Clear;
    }

    let min_p_lim = spec.turret.min_pitch_deg.to_radians();
    let max_p_lim = spec.turret.max_pitch_deg.to_radians();
    let max_lift_step = (spec.turret.max_elevation_deg_per_sec.to_radians() * FIXED_TICK_DT_S * 2.2)
        .clamp(0.025, 0.045);
    let is_low_parapet = |info: BarrelHitInfo| -> bool {
        info.hits > 0
            && !info.hit_obb
            && info.max_obstacle_top_y <= chassis_pos.y + BARREL_LOW_PARAPET_MAX_REL_HEIGHT_M
    };
    let find_low_parapet_clear_bounds = |yaw: f32, start_pitch: f32| -> Option<(f32, f32)> {
        // Probe progressively upward so an overhead ceiling (e.g. +3 blocks above a 1-block bump)
        // never masks a clear gap above a low parapet.
        let mut prev = start_pitch;
        for step in [0.06_f32, 0.12, 0.20, 0.28] {
            let probe = (start_pitch + step).min(max_p_lim);
            if probe > prev + 1e-4 {
                if hits_at(yaw, probe) == 0 {
                    return Some((prev, probe));
                }
                prev = probe;
            }
        }
        if max_p_lim > prev + 1e-4 && hits_at(yaw, max_p_lim) == 0 {
            return Some((prev, max_p_lim));
        }
        None
    };

    let old_info = inspect_at(old_yaw, old_pitch);
    let old_hits = old_info.hits;

    // 0) Pre-lift before yaw resolution ONLY for low parapets/berms (<= 2.25 m above chassis)
    //    when chassis dip/terrain grazed the depressed barrel, capped to gun elevation drive speed.
    //    Tall building walls (>= 3 blocks, > 2.25 m) never trigger upward pre-lift.
    let (base_pitch, base_hits) = if is_low_parapet(old_info)
        && can_deflect
        && hits_at(cand_yaw, old_pitch) > 0
    {
        let lift_cap = (old_pitch + max_lift_step).min(max_p_lim);
        if lift_cap > old_pitch + 1e-4 && hits_at(old_yaw, lift_cap) == 0 {
            (find_clear_pitch(old_yaw, old_pitch, lift_cap, 10), 0)
        } else {
            (old_pitch, old_hits)
        }
    } else {
        (old_pitch, old_hits)
    };

    // 1) Resolve horizontal yaw independently so vertical elevation can still clear a low wall.
    // When already embedded (`base_hits > 0`), only allow stepping along `delta_yaw` if hits strictly
    // drop immediately OR a tiny local probe (+0.06 rad) drops hits while the opposite side does not
    // (never look 20+ deg ahead, which would leap across a narrow neighboring tank and cause jitter).
    let delta_yaw = wrap_angle_pi(cand_yaw - old_yaw);
    let yaw_hits = hits_at(cand_yaw, base_pitch);
    let yaw_escapes_obstacle = base_hits > 0
        && yaw_hits <= base_hits
        && delta_yaw.abs() > 1e-4
        && hits_at(
            wrap_angle_pi(old_yaw + delta_yaw.signum() * 0.06),
            base_pitch,
        ) < base_hits
        && hits_at(
            wrap_angle_pi(old_yaw - delta_yaw.signum() * 0.06),
            base_pitch,
        ) >= base_hits;
    let mut resolved_yaw =
        if yaw_hits == 0 || (base_hits > 0 && yaw_hits < base_hits) || yaw_escapes_obstacle {
            cand_yaw
        } else if base_hits == 0 {
            let mut lo = 0.0_f32;
            let mut hi = 1.0_f32;
            for _ in 0..6 {
                let mid = 0.5 * (lo + hi);
                let test_yaw = wrap_angle_pi(old_yaw + delta_yaw * mid);
                if hits_at(test_yaw, base_pitch) == 0 {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            // Hold smoothly at the last clear angle with a small hysteresis margin so pressing
            // against walls or neighboring tanks never chatters back and forth.
            if (delta_yaw * lo).abs() < 0.0025 {
                old_yaw
            } else {
                wrap_angle_pi(old_yaw + delta_yaw * lo * 0.88)
            }
        } else {
            old_yaw
        };

    // 2) Resolve gun elevation/depression independently at `resolved_yaw`.
    let base_pitch_hits = hits_at(resolved_yaw, base_pitch);
    let delta_pitch = cand_pitch - base_pitch;
    let pitch_hits = hits_at(resolved_yaw, cand_pitch);
    let pitch_escapes_obstacle = base_pitch_hits > 0
        && pitch_hits <= base_pitch_hits
        && delta_pitch.abs() > 1e-4
        && hits_at(
            resolved_yaw,
            (base_pitch + delta_pitch.signum() * 0.06).clamp(min_p_lim, max_p_lim),
        ) < base_pitch_hits
        && hits_at(
            resolved_yaw,
            (base_pitch - delta_pitch.signum() * 0.06).clamp(min_p_lim, max_p_lim),
        ) >= base_pitch_hits;
    let mut resolved_pitch = if pitch_hits == 0
        || (base_pitch_hits > 0 && pitch_hits < base_pitch_hits)
        || pitch_escapes_obstacle
    {
        cand_pitch
    } else if base_pitch_hits == 0 {
        let mut lo = 0.0_f32;
        let mut hi = 1.0_f32;
        for _ in 0..8 {
            let mid = 0.5 * (lo + hi);
            if hits_at(resolved_yaw, base_pitch + delta_pitch * mid) == 0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let clear_dist = (delta_pitch * lo).abs();
        if clear_dist < PITCH_STEP_HYSTERESIS_RAD {
            base_pitch
        } else if delta_pitch < 0.0 {
            let step = (clear_dist * 0.88).min((clear_dist - LIFT_CLEARANCE_MARGIN_RAD).max(0.0));
            base_pitch - step
        } else {
            base_pitch + delta_pitch * lo * 0.88
        }
    } else {
        base_pitch
    };

    // 3) Smooth passive clearance ONLY when the barrel is currently intersecting geometry:
    //   a) On low parapets/berms (col_top <= chassis_pos.y + 2.25 m), elevate smoothly at
    //      gun-elevation drive speed (`max_lift_step` = 0.025..0.045 rad/tick) into the lowest clear gap.
    //   b) On tall building walls (>= 3 blocks, col_top > chassis_pos.y + 2.25 m) or vehicle OBBs,
    //      apply ZERO upward pitch lift — stop/brace or slide horizontally along the facade azimuth.
    if can_deflect {
        let cur_info = inspect_at(resolved_yaw, resolved_pitch);
        if cur_info.hits > 0 {
            let lifted_over_parapet = if is_low_parapet(cur_info) {
                if let Some((lo, hi)) =
                    find_low_parapet_clear_bounds(resolved_yaw, resolved_pitch)
                {
                    let target = find_clear_pitch(resolved_yaw, lo, hi, 10);
                    resolved_pitch = target.min(resolved_pitch + max_lift_step);
                    true
                } else {
                    false
                }
            } else {
                false
            };
            if !lifted_over_parapet {
                let hull_horiz_moving = v.chassis.vel.x.hypot(v.chassis.vel.z) > 0.35
                    || v.chassis.angular_vel.y.abs() > 0.15;
                if hull_horiz_moving {
                    let mut best_clear_dy: Option<f32> = None;
                    let probe_max = 0.35_f32;
                    for dir in [-1.0_f32, 1.0_f32] {
                        if hits_at(
                            wrap_angle_pi(resolved_yaw + dir * probe_max),
                            resolved_pitch,
                        ) == 0
                        {
                            let mut lo = 0.0_f32;
                            let mut hi = probe_max;
                            for _ in 0..7 {
                                let mid = 0.5 * (lo + hi);
                                if hits_at(
                                    wrap_angle_pi(resolved_yaw + dir * mid),
                                    resolved_pitch,
                                ) == 0
                                {
                                    hi = mid;
                                } else {
                                    lo = mid;
                                }
                            }
                            if best_clear_dy.is_none_or(|prev| hi < prev.abs()) {
                                best_clear_dy = Some(dir * hi);
                            }
                        }
                    }
                    if let Some(dy) = best_clear_dy {
                        // Cap passive yaw slide to normal traverse step so the turret never snaps/oscillates.
                        let step = dy.clamp(-0.035, 0.035);
                        resolved_yaw = wrap_angle_pi(resolved_yaw + step);
                    } else {
                        // Wide tall facade: slide along whichever horizontal direction strictly reduces hits.
                        let neg_hits =
                            hits_at(wrap_angle_pi(resolved_yaw - 0.06), resolved_pitch);
                        let pos_hits =
                            hits_at(wrap_angle_pi(resolved_yaw + 0.06), resolved_pitch);
                        if neg_hits < cur_info.hits && neg_hits < pos_hits {
                            resolved_yaw = wrap_angle_pi(resolved_yaw - 0.035);
                        } else if pos_hits < cur_info.hits && pos_hits < neg_hits {
                            resolved_yaw = wrap_angle_pi(resolved_yaw + 0.035);
                        }
                    }
                }
            }
        }
    }

    v.turret.yaw_rad = resolved_yaw;
    v.turret.pitch_rad = resolved_pitch;

    let arrested_yaw = wrap_angle_pi(cand_yaw - resolved_yaw).abs();
    let arrested_pitch = (cand_pitch - resolved_pitch).abs();
    let desired_rate = (wrap_angle_pi(cand_yaw - old_yaw).abs() + (cand_pitch - old_pitch).abs())
        / FIXED_TICK_DT_S;
    let thud_rate = desired_rate.max((arrested_yaw + arrested_pitch) / FIXED_TICK_DT_S);
    let thud = if (arrested_yaw > 0.002 || arrested_pitch > 0.002)
        && thud_rate >= BARREL_THUD_MIN_RATE_RAD_S
    {
        let muzzle = main_barrel_world_segment_at(
            geo,
            spec,
            chassis_pos,
            chassis_rot,
            resolved_yaw,
            resolved_pitch,
            rcws_yaw,
            rcws_pitch,
        )
        .map(|(_, e, _)| e)
        .unwrap_or(chassis_pos);
        let intensity = (thud_rate / 0.8).clamp(0.35, 1.0);
        Some((muzzle, intensity))
    } else {
        None
    };
    BarrelBlockOutcome::Blocked { thud }
}

/// World-space inverse-transformed cuboid obstacle from non-RCWS `.geo.json` bones
/// (turret roof, gunner sight doghouse, CITV, hatches, hull) for generic multi-tank RCWS clearance.
#[derive(Debug, Clone, Copy)]
struct SelfObstacleBox {
    world_to_cube: glam::Mat4,
    min: glam::Vec3,
    max: glam::Vec3,
}

fn collect_rcws_self_obstacles(
    geo: &GeoModel,
    spec: &VehicleSpec,
    bones: &BoneWorldTransforms,
) -> Vec<SelfObstacleBox> {
    let rcws_yaw_bone = spec.turret.rcws_yaw_bone.as_deref();
    let rcws_pitch_bone = spec.turret.rcws_pitch_bone.as_deref();
    let mut out = Vec::new();
    for bone in &geo.bones {
        if rcws_yaw_bone.is_some_and(|ry| is_descendant_bone(geo, &bone.name, ry))
            || rcws_pitch_bone.is_some_and(|rp| is_descendant_bone(geo, &bone.name, rp))
        {
            continue;
        }
        let lower = bone.name.to_ascii_lowercase();
        if lower.contains("wheel")
            || lower.contains("track")
            || lower.contains("idler")
            || lower.contains("sprocket")
        {
            continue;
        }
        let Some(bone_mat) = bones.get(&bone.name) else {
            continue;
        };
        for cube in &bone.cubes {
            let sx = cube.size[0].abs();
            let sy = cube.size[1].abs();
            let sz = cube.size[2].abs();
            // Skip tiny rivets/bolts and tall thin whip radio antennas.
            if sx.max(sy).max(sz) < 1.5 {
                continue;
            }
            if sx.min(sz) < 1.5 && sy > 4.0 {
                continue;
            }
            // Only upper hull, turret roof, sights, hatches, and barrel can obstruct roof-mounted RCWS.
            let floor_cut_geo = 0.875 * spec.units_per_meter.max(1.0);
            if cube.origin[1] + sy < floor_cut_geo {
                continue;
            }
            let cube_mat = if let Some(rot_deg) = cube.rotation {
                let p = glam::Vec3::from_array(cube.pivot.unwrap_or(bone.pivot));
                let r = sector0_data::geo::bedrock_rotation_to_quat(rot_deg);
                bone_mat
                    * glam::Mat4::from_translation(p)
                    * glam::Mat4::from_quat(r)
                    * glam::Mat4::from_translation(-p)
            } else {
                bone_mat
            };
            let world_to_cube = cube_mat.inverse();
            if !world_to_cube.is_finite() {
                continue;
            }
            let inf = cube.inflate.max(0.0);
            let min = glam::Vec3::new(
                cube.origin[0] - inf,
                cube.origin[1] - inf,
                cube.origin[2] - inf,
            );
            let max = glam::Vec3::new(
                cube.origin[0] + cube.size[0] + inf,
                cube.origin[1] + cube.size[1] + inf,
                cube.origin[2] + cube.size[2] + inf,
            );
            out.push(SelfObstacleBox {
                world_to_cube,
                min,
                max,
            });
        }
    }
    out
}

fn segment_hits_self_obstacles(
    obstacles: &[SelfObstacleBox],
    start_world: glam::Vec3,
    end_world: glam::Vec3,
    pad_geo: f32,
) -> bool {
    let pad = glam::Vec3::splat(pad_geo.max(0.0));
    for obs in obstacles {
        let o = obs.world_to_cube.transform_point3(start_world);
        let e = obs.world_to_cube.transform_point3(end_world);
        let d = e - o;
        let len = d.length();
        if !len.is_finite() || len < 1e-5 {
            continue;
        }
        if ray_aabb_hit_dist(o, d / len, obs.min - pad, obs.max + pad, len).is_some() {
            return true;
        }
    }
    false
}

fn rcws_world_ray_at_pitch(
    geo: &GeoModel,
    spec: &VehicleSpec,
    v: &Vehicle,
    rcws_pitch_rad: f32,
) -> Option<(glam::Vec3, glam::Vec3, glam::Vec3)> {
    let rcws_w = spec.weapons.iter().find(|w| w.role == WeaponRole::RcwsMg)?;
    let mat = BoneWorldTransforms::single_bone_world_mat(
        geo,
        spec,
        &rcws_w.parent_bone,
        v.chassis.pos,
        v.chassis.rotation(),
        v.turret.yaw_rad,
        v.turret.pitch_rad,
        v.turret.rcws_yaw_rad,
        rcws_pitch_rad,
        &BonePoseExtras::default(),
    )?;
    let pivot_geo = spec
        .turret
        .rcws_pitch_bone
        .as_deref()
        .and_then(|n| geo.find_bone(n))
        .or_else(|| geo.find_bone(&rcws_w.parent_bone))
        .map(|b| glam::Vec3::from_array(b.pivot))
        .unwrap_or(glam::Vec3::ZERO);
    let pivot_w = mat.transform_point3(pivot_geo);
    let muzzle_w = mat.transform_point3(glam::Vec3::from_array(rcws_w.muzzle_pos));
    let dir_w = mat
        .transform_vector3(glam::Vec3::from_array(rcws_w.muzzle_dir))
        .normalize_or_zero();
    if !pivot_w.is_finite() || !muzzle_w.is_finite() || dir_w.length_squared() < 1e-6 {
        return None;
    }
    Some((pivot_w, muzzle_w, dir_w))
}

/// Elevates the RCWS gun cleanly over any own-vehicle `.geo.json` roof obstruction (sight doghouse,
/// CITV, hatches, turret cheeks) so the roof MG never clips through its own tank.
/// Returns `true` if the gun had to be pushed upward to clear own-vehicle geometry (inhibiting self-fire).
fn enforce_rcws_self_clearance(
    geo: &GeoModel,
    spec: &VehicleSpec,
    v: &mut Vehicle,
    obstacles: &[SelfObstacleBox],
) -> bool {
    if v.damage.turret_detached || obstacles.is_empty() {
        return false;
    }
    let Some((pivot_w, muzzle_w, dir_w)) =
        rcws_world_ray_at_pitch(geo, spec, v, v.turret.rcws_pitch_rad)
    else {
        return false;
    };
    let barrel_len = (muzzle_w - pivot_w).length().max(0.5);
    // Trace along the true bore centerline ending at `muzzle_w` (not lower trunnion pivot) so -1.3 deg 40m fire clears GPS doghouse cleanly.
    let start_w = muzzle_w - dir_w * (barrel_len - 0.22).max(0.1);
    let check_end_w = muzzle_w + dir_w * 0.28;
    if !segment_hits_self_obstacles(obstacles, start_w, check_end_w, RCWS_BARREL_CLEARANCE_GEO) {
        return false;
    }

    let max_pitch = spec.turret.rcws_max_pitch_deg.to_radians();
    let cur_pitch = v.turret.rcws_pitch_rad;
    if cur_pitch >= max_pitch {
        return true;
    }

    // Find lowest non-clipping elevation above current pitch (coarse 2-deg sweep + 5-step binary refine).
    let step_rad = 2.0_f32.to_radians();
    let mut hi = cur_pitch;
    let mut found_clear = false;
    while hi < max_pitch {
        hi = (hi + step_rad).min(max_pitch);
        if let Some((p, m, d)) = rcws_world_ray_at_pitch(geo, spec, v, hi) {
            let len = (m - p).length().max(0.5);
            if !segment_hits_self_obstacles(
                obstacles,
                m - d * (len - 0.22).max(0.1),
                m + d * 0.28,
                RCWS_BARREL_CLEARANCE_GEO,
            ) {
                found_clear = true;
                break;
            }
        }
    }
    if !found_clear {
        v.turret.rcws_pitch_rad = max_pitch;
        return true;
    }
    let mut lo = (hi - step_rad).max(cur_pitch);
    for _ in 0..5 {
        let mid = 0.5 * (lo + hi);
        if let Some((p, m, d)) = rcws_world_ray_at_pitch(geo, spec, v, mid) {
            let len = (m - p).length().max(0.5);
            if segment_hits_self_obstacles(
                obstacles,
                m - d * (len - 0.22).max(0.1),
                m + d * 0.28,
                RCWS_BARREL_CLEARANCE_GEO,
            ) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
    }
    v.turret.rcws_pitch_rad = hi.clamp(cur_pitch, max_pitch);
    true
}

fn is_rcws_fire_line_blocked_by_self(
    geo: &GeoModel,
    obstacles: &[SelfObstacleBox],
    spec: &VehicleSpec,
    bones: &BoneWorldTransforms,
    pivot_world: glam::DVec3,
    muzzle_world: glam::DVec3,
    dir_d: glam::DVec3,
) -> bool {
    let dir_f = dir_d.as_vec3();
    let barrel_len = (muzzle_world - pivot_world).length().max(0.5);
    let bore_start = muzzle_world - dir_d * (barrel_len - 0.22).max(0.1);
    let start_f = bore_start.as_vec3();
    let end_f = (muzzle_world + dir_d * f64::from(RCWS_FIRE_CHECK_DIST_M)).as_vec3();
    if segment_hits_self_obstacles(obstacles, start_f, end_f, 0.20) {
        return true;
    }
    let max_dist = (muzzle_world - bore_start).length() as f32 + RCWS_FIRE_CHECK_DIST_M;
    let rcws_yaw_bone = spec.turret.rcws_yaw_bone.as_deref();
    let rcws_pitch_bone = spec.turret.rcws_pitch_bone.as_deref();
    trace_armor_layers(spec, bones, bore_start, dir_d)
        .into_iter()
        .find(|hit| {
            // Skip any gun-shield / armored housing plate mounted on the RCWS itself.
            let parent = spec
                .armor_plates
                .get(hit.plate_index)
                .map(|p| p.parent_bone.as_str())
                .unwrap_or("");
            !(rcws_yaw_bone.is_some_and(|ry| is_descendant_bone(geo, parent, ry))
                || rcws_pitch_bone.is_some_and(|rp| is_descendant_bone(geo, parent, rp)))
        })
        .is_some_and(|hit| hit.t_enter <= max_dist && dir_f.length_squared() > 0.5)
}

fn seat_world_pos(geo: &GeoModel, spec: &VehicleSpec, v: &Vehicle, seat_id: &str) -> Option<DVec3> {
    let seat = spec.seats.iter().find(|s| s.id == seat_id)?;
    let extras = BonePoseExtras {
        deploy_progress: v.deploy.progress,
        steer_angle_rad: v.chassis.steer_angle_rad,
        wheel_offsets_left_u: slice_to_wheel_offsets_7(&v.chassis.left_wheel_offsets),
        wheel_offsets_right_u: slice_to_wheel_offsets_7(&v.chassis.right_wheel_offsets),
    };
    let world_pt = if v.damage.turret_detached
        && is_descendant_bone(geo, &seat.parent_bone, &spec.turret.yaw_bone)
    {
        v.chassis.pos.as_vec3() + glam::Vec3::Y * 1.2
    } else {
        BoneWorldTransforms::single_bone_world_mat(
            geo,
            spec,
            &seat.parent_bone,
            v.chassis.pos,
            v.chassis.rotation(),
            v.turret.yaw_rad,
            v.turret.pitch_rad,
            v.turret.rcws_yaw_rad,
            v.turret.rcws_pitch_rad,
            &extras,
        )
        .map(|m| m.transform_point3(glam::Vec3::from_array(seat.seat_pos)))
        .unwrap_or_else(|| v.chassis.pos.as_vec3() + glam::Vec3::Y * 1.2)
    };
    Some(DVec3::new(
        f64::from(world_pt.x),
        f64::from(world_pt.y),
        f64::from(world_pt.z),
    ))
}

fn default_aim_ahead(v: &Vehicle) -> glam::DVec3 {
    let fwd = v.chassis.rotation() * glam::Vec3::NEG_Z;
    v.chassis.pos + fwd.as_dvec3() * 40.0 + glam::DVec3::Y * 1.5
}

fn assign_seat_control(vehicle: &mut Vehicle, player: Entity, role: SeatRole) {
    let aim = default_aim_ahead(vehicle);
    match role {
        SeatRole::DriverMain => {
            vehicle.driver_control = Some(PlayerControlSnapshot::neutral(player, aim));
        }
        SeatRole::GunnerOverride => {
            vehicle.gunner_control = Some(PlayerControlSnapshot::neutral(player, aim));
        }
        SeatRole::RcwsMg => {
            vehicle.rcws_control = Some(PlayerControlSnapshot::neutral(player, aim));
        }
        SeatRole::CommanderSight => {}
    }
}

pub(crate) fn vehicle_hull_half_extents_m(spec: &VehicleSpec) -> glam::Vec3 {
    let u_per_m = spec.units_per_meter.max(1.0);
    let half = glam::Vec3::from_array(spec.mobility.hull_half_extents_u) / u_per_m;
    glam::Vec3::new(
        half.x.abs().max(0.5),
        half.y.abs().max(0.3),
        half.z.abs().max(1.0),
    )
}

fn ray_aabb_hit_dist(
    origin: glam::Vec3,
    dir: glam::Vec3,
    min: glam::Vec3,
    max: glam::Vec3,
    max_t: f32,
) -> Option<f32> {
    let mut tmin = 0.0_f32;
    let mut tmax = max_t;
    for axis in 0..3 {
        let o = origin[axis];
        let d = dir[axis];
        if d.abs() < 1e-6 {
            if o < min[axis] || o > max[axis] {
                return None;
            }
        } else {
            let inv = 1.0 / d;
            let mut t1 = (min[axis] - o) * inv;
            let mut t2 = (max[axis] - o) * inv;
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            tmin = tmin.max(t1);
            tmax = tmax.min(t2);
            if tmin > tmax {
                return None;
            }
        }
    }
    (tmax >= 0.0).then_some(tmin.max(0.0))
}

fn has_clear_los_to_vehicle(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: &HashSet<[i32; 3]>,
    eye_world: glam::DVec3,
    targets: &[glam::DVec3],
) -> bool {
    for &target in targets {
        let delta = target - eye_world;
        let dist = delta.length();
        if dist < 0.25 {
            return true;
        }
        let dir = delta / dist;
        let hit = raycast_voxels(view, blocks, Some(tick_broken), eye_world, dir, dist);
        if hit.is_none_or(|h| h.dist + 0.15 >= dist) {
            return true;
        }
    }
    false
}

fn is_two_block_dismount_clear(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: &HashSet<[i32; 3]>,
    pos: glam::DVec3,
) -> bool {
    let by = pos.y.floor() as i32;
    for dx in [-0.25_f64, 0.0, 0.25] {
        for dz in [-0.25_f64, 0.0, 0.25] {
            let bx = (pos.x + dx).floor() as i32;
            let bz = (pos.z + dz).floor() as i32;
            if is_block_solid(view, blocks, Some(tick_broken), bx, by, bz)
                || is_block_solid(view, blocks, Some(tick_broken), bx, by + 1, bz)
            {
                return false;
            }
        }
    }
    true
}

pub(crate) fn find_safe_exit_position(
    spec: &VehicleSpec,
    v: &Vehicle,
    seat_id: &str,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
) -> DVec3 {
    let half = vehicle_hull_half_extents_m(spec);
    let tipped = v.chassis.roll_rad.abs() > 0.70;
    let rot = if tipped {
        glam::Quat::from_rotation_y(v.chassis.yaw_rad)
    } else {
        v.chassis.rotation()
    };
    let side_off = if tipped {
        half.x.max(half.y) + 1.45
    } else {
        half.x + 1.1
    };
    let end_off = half.z + 1.1;
    let seat_def = spec.seats.iter().find(|s| s.id == seat_id);
    let is_cab = seat_def.is_some_and(|s| s.parent_bone == "cab");
    // `.geo.json` +X maps to hull-local -X (LEFT); cab driver (+X/center) exits LEFT, passenger (-X) exits RIGHT.
    // Non-cab armor keeps the standard RIGHT (+X) default matching `VehicleInputController.computeLocalExitPosition`.
    let prefer_left =
        is_cab && seat_def.is_some_and(|s| !s.seat_pos[0].is_finite() || s.seat_pos[0] >= 0.0);
    let pref_sign = if prefer_left { -1.0_f32 } else { 1.0_f32 };
    let opp_sign = -pref_sign;
    let cab_z = seat_def
        .filter(|s| is_cab && s.seat_pos[2].is_finite())
        .map_or(0.0_f32, |s| s.seat_pos[2] / spec.units_per_meter.max(1.0));
    let candidates_local = [
        glam::Vec3::new(pref_sign * side_off, 0.0, cab_z), // preferred door side at cab
        glam::Vec3::new(pref_sign * side_off, 0.0, 0.0),   // preferred side mid-hull
        glam::Vec3::new(opp_sign * side_off, 0.0, cab_z),  // opposite door side at cab
        glam::Vec3::new(opp_sign * side_off, 0.0, 0.0),    // opposite side mid-hull
        glam::Vec3::new(0.0, 0.0, -end_off),               // front
        glam::Vec3::new(0.0, 0.0, end_off),                // rear
    ];

    if let (Some(dim_view), Some(blocks_ref)) = (view, blocks) {
        let query = McrsWorldVoxelQuery {
            view: dim_view,
            blocks: blocks_ref,
            tick_broken: Some(tick_broken),
        };
        for local in candidates_local {
            let off = rot * local;
            let wx = v.chassis.pos.x + f64::from(off.x);
            let wz = v.chassis.pos.z + f64::from(off.z);
            let wy = query
                .surface_height_below(wx, v.chassis.pos.y + 1.2, wz, 2.5)
                .unwrap_or(v.chassis.pos.y);
            let candidate = glam::DVec3::new(wx, wy, wz);
            if is_two_block_dismount_clear(dim_view, blocks_ref, tick_broken, candidate) {
                return DVec3::new(candidate.x, candidate.y, candidate.z);
            }
        }
        // Roof hatch fallback (+2.5 m above hull base).
        let roof_off = rot * glam::Vec3::new(0.0, 2.5, 0.0);
        return DVec3::new(
            v.chassis.pos.x + f64::from(roof_off.x),
            v.chassis.pos.y + f64::from(roof_off.y).max(2.5),
            v.chassis.pos.z + f64::from(roof_off.z),
        );
    }

    let fallback =
        v.chassis.pos + (rot * glam::Vec3::new(pref_sign * side_off, 0.0, cab_z)).as_dvec3();
    DVec3::new(fallback.x, v.chassis.pos.y, fallback.z)
}

#[derive(SystemParam)]
pub(crate) struct VehiclePacketAux<'w, 's> {
    intel: Option<ResMut<'w, TacticalIntelState>>,
    map_atlas: Option<ResMut<'w, MapSurfaceAtlas>>,
    supply_zones: Option<Res<'w, SupplyZones>>,
    ragdoll_npcs: Query<'w, 's, &'static RagdollNpc>,
    player_slots: Query<
        'w,
        's,
        (
            Option<&'static Slots>,
            Option<&'static Selected>,
            Option<&'static crate::weapon_plugin::PlayerStanceServerState>,
        ),
        With<Player>,
    >,
    stack_data: Query<'w, 's, &'static CustomData>,
    uavs: Option<Res<'w, UavRegistry>>,
    uav_catalog: Option<Res<'w, UavCatalog>>,
    ew_jammers: Option<Res<'w, EwJammerRegistry>>,
    env_clock: Option<Res<'w, crate::net_bridge::environment::EnvironmentClock>>,
    uav_streams: Query<'w, 's, &'static UavCameraStreamActive>,
}

#[derive(Debug, Clone, Copy)]
struct TokenBucketState {
    tokens: f32,
    last_tick: u32,
}

#[derive(Default)]
pub(crate) struct VehiclePacketRateLimits {
    tick_seq: u32,
    strategic_view_last: HashMap<Entity, u32>,
    map_tiles: HashMap<Entity, TokenBucketState>,
    lrf_ping: HashMap<Entity, TokenBucketState>,
    indirect_aim: HashMap<Entity, TokenBucketState>,
}

impl VehiclePacketRateLimits {
    fn advance_tick(&mut self) -> u32 {
        self.tick_seq = self.tick_seq.wrapping_add(1).max(1);
        let now = self.tick_seq;
        if now.is_multiple_of(200) {
            self.strategic_view_last
                .retain(|_, &mut t| now.wrapping_sub(t) < 200);
            self.map_tiles
                .retain(|_, b| now.wrapping_sub(b.last_tick) < 200);
            self.lrf_ping
                .retain(|_, b| now.wrapping_sub(b.last_tick) < 200);
            self.indirect_aim
                .retain(|_, b| now.wrapping_sub(b.last_tick) < 200);
        }
        now
    }

    fn consume_bucket(
        buckets: &mut HashMap<Entity, TokenBucketState>,
        entity: Entity,
        now: u32,
        capacity: f32,
        refill_per_tick: f32,
    ) -> bool {
        let entry = buckets.entry(entity).or_insert(TokenBucketState {
            tokens: capacity,
            last_tick: now,
        });
        let elapsed = now.wrapping_sub(entry.last_tick) as f32;
        entry.tokens = (entry.tokens + elapsed * refill_per_tick).min(capacity);
        entry.last_tick = now;
        if entry.tokens + 1e-4 >= 1.0 {
            entry.tokens = (entry.tokens - 1.0).max(0.0);
            true
        } else {
            false
        }
    }

    fn allow_strategic_view(&mut self, entity: Entity, now: u32) -> bool {
        if let Some(&last) = self.strategic_view_last.get(&entity)
            && now.wrapping_sub(last) < STRATEGIC_VIEW_COOLDOWN_TICKS
        {
            return false;
        }
        self.strategic_view_last.insert(entity, now);
        true
    }

    fn allow_map_tiles(&mut self, entity: Entity, now: u32) -> bool {
        Self::consume_bucket(
            &mut self.map_tiles,
            entity,
            now,
            MAP_TILES_BUCKET_CAPACITY,
            MAP_TILES_REFILL_PER_TICK,
        )
    }

    fn allow_lrf_ping(&mut self, entity: Entity, now: u32) -> bool {
        Self::consume_bucket(
            &mut self.lrf_ping,
            entity,
            now,
            LRF_PING_BUCKET_CAPACITY,
            LRF_PING_REFILL_PER_TICK,
        )
    }

    fn allow_indirect_aim(&mut self, entity: Entity, now: u32) -> bool {
        Self::consume_bucket(
            &mut self.indirect_aim,
            entity,
            now,
            INDIRECT_AIM_BUCKET_CAPACITY,
            INDIRECT_AIM_REFILL_PER_TICK,
        )
    }
}

fn vehicle_spot_eye_anchor(
    catalog: &VehicleCatalog,
    v: &Vehicle,
    seat_id: &str,
) -> glam::DVec3 {
    if let (Some(spec), Some(geo)) = (catalog.get(&v.spec_id), catalog.geo(&v.spec_id)) {
        let bones = compute_vehicle_bones(geo, spec, v);
        if let Some(seat) = spec.seats.iter().find(|s| s.id == seat_id) {
            if let Some(optic_pos) = seat
                .optic_id
                .as_deref()
                .and_then(|oid| spec.optics.iter().find(|o| o.id == oid))
                .and_then(|op| optic_sight_world_pos(spec, &bones, op))
            {
                return optic_pos;
            }
            if let Some(mat) = bones.get(&seat.parent_bone) {
                let pt = mat.transform_point3(glam::Vec3::from_array(seat.eye_pos));
                if pt.is_finite() {
                    return glam::DVec3::new(f64::from(pt.x), f64::from(pt.y), f64::from(pt.z));
                }
            }
        }
    }
    v.chassis.pos + glam::DVec3::Y * 2.0
}

fn resolve_authoritative_spot_eye(
    anchor: glam::DVec3,
    client_eye: glam::DVec3,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
) -> glam::DVec3 {
    if client_eye.is_finite()
        && (client_eye - anchor).length_squared()
            <= SPOT_EYE_MAX_CLIENT_OFFSET_M * SPOT_EYE_MAX_CLIENT_OFFSET_M
        && voxel_segment_hit(view, blocks, tick_broken, anchor, client_eye).is_none()
    {
        client_eye
    } else {
        anchor
    }
}

fn clamp_strategic_chunk_to_range(
    anchor: glam::DVec3,
    chunk_x: i32,
    chunk_z: i32,
    max_range_m: f64,
) -> (i32, i32) {
    let req_cx = chunk_x.clamp(-1_875_000, 1_875_000);
    let req_cz = chunk_z.clamp(-1_875_000, 1_875_000);
    if !anchor.x.is_finite()
        || !anchor.z.is_finite()
        || !max_range_m.is_finite()
        || max_range_m <= 0.0
    {
        return (req_cx, req_cz);
    }
    let req_x = f64::from(req_cx) * 16.0 + 8.0;
    let req_z = f64::from(req_cz) * 16.0 + 8.0;
    let dx = req_x - anchor.x;
    let dz = req_z - anchor.z;
    let dist = dx.hypot(dz);
    let (clamped_x, clamped_z) = if dist > max_range_m && dist.is_finite() {
        let scale = max_range_m / dist;
        (anchor.x + dx * scale, anchor.z + dz * scale)
    } else {
        (req_x, req_z)
    };
    let cx = (clamped_x / 16.0).floor().clamp(-1_875_000.0, 1_875_000.0) as i32;
    let cz = (clamped_z / 16.0).floor().clamp(-1_875_000.0, 1_875_000.0) as i32;
    (cx, cz)
}

fn resolve_primary_shell<'a>(
    v: &Vehicle,
    spec: &'a VehicleSpec,
) -> Option<&'a sector0_data::ammo::ShellDef> {
    let main = spec.weapons.iter().find(|w| w.role.is_primary())?;
    let shell_id = main
        .ammo_ids
        .get(usize::from(v.loaded_ammo_slot))
        .or_else(|| main.ammo_ids.first())?;
    spec.find_shell(shell_id)
}

fn primary_rocket_pod_grid(spec: &VehicleSpec) -> Option<&sector0_data::vehicle::RocketPodGridDef> {
    spec.weapons
        .iter()
        .find(|w| w.role.is_primary())
        .and_then(|w| w.rocket_pod_grid.as_ref())
}

fn rocket_pod_total_tubes(grid: &sector0_data::vehicle::RocketPodGridDef) -> usize {
    usize::from(grid.rows)
        .saturating_mul(usize::from(grid.cols))
        .min(64)
}

fn initial_rocket_tube_mask(spec: &VehicleSpec, current_ammo: u16) -> u64 {
    let Some(grid) = primary_rocket_pod_grid(spec) else {
        return 0;
    };
    let n = usize::from(current_ammo).min(rocket_pod_total_tubes(grid));
    if n == 0 {
        0
    } else if n >= 64 {
        u64::MAX
    } else {
        (1_u64 << n) - 1
    }
}

fn rocket_pod_ammo_totals(v: &Vehicle) -> (u16, u16) {
    let mut cur = 0_u16;
    let mut cap = 0_u16;
    for m in &v.damage.modules {
        if m.kind == ModuleKind::RocketPod {
            cur = cur.saturating_add(m.current_ammo);
            cap = cap.saturating_add(m.ammo_capacity);
        }
    }
    (cur, cap)
}

fn sync_rocket_tube_mask(v: &mut Vehicle, spec: &VehicleSpec) {
    let Some(grid) = primary_rocket_pod_grid(spec) else {
        v.rocket_tube_mask = 0;
        return;
    };
    let total = rocket_pod_total_tubes(grid);
    if total == 0 {
        v.rocket_tube_mask = 0;
        return;
    }
    let valid_mask = if total >= 64 {
        u64::MAX
    } else {
        (1_u64 << total) - 1
    };
    v.rocket_tube_mask &= valid_mask;
    let (cur, _) = rocket_pod_ammo_totals(v);
    let target = usize::from(cur).min(total);
    let mut ones = v.rocket_tube_mask.count_ones() as usize;
    if ones > target {
        for seq in 0..total {
            if ones <= target {
                break;
            }
            let tube_idx = rocket_tube_index_for_seq(grid, seq);
            if tube_idx < 64 && (v.rocket_tube_mask & (1_u64 << tube_idx)) != 0 {
                v.rocket_tube_mask &= !(1_u64 << tube_idx);
                ones -= 1;
            }
        }
    } else if ones < target {
        for seq in 0..total {
            if ones >= target {
                break;
            }
            let tube_idx = rocket_tube_index_for_seq(grid, seq);
            if tube_idx < 64 && (v.rocket_tube_mask & (1_u64 << tube_idx)) == 0 {
                v.rocket_tube_mask |= 1_u64 << tube_idx;
                ones += 1;
            }
        }
    }
}

fn select_next_loaded_rocket_tube(
    v: &Vehicle,
    grid: &sector0_data::vehicle::RocketPodGridDef,
) -> (usize, usize) {
    let total = rocket_pod_total_tubes(grid).max(1);
    let order_len = if grid.fire_order.is_empty() {
        total
    } else {
        grid.fire_order.len()
    };
    for offset in 0..order_len {
        let seq = v.rocket_fire_seq.wrapping_add(offset);
        let tube_idx = rocket_tube_index_for_seq(grid, seq);
        if tube_idx < 64 && (v.rocket_tube_mask & (1_u64 << tube_idx)) != 0 {
            return (seq, tube_idx);
        }
    }
    let fallback = rocket_tube_index_for_seq(grid, v.rocket_fire_seq);
    (v.rocket_fire_seq, fallback)
}

fn refill_one_rocket_tube(v: &mut Vehicle, spec: &VehicleSpec) -> u16 {
    let added = add_rocket_pod_ammo(v, 1);
    if added > 0
        && let Some(grid) = primary_rocket_pod_grid(spec)
    {
        let total = rocket_pod_total_tubes(grid);
        for seq in 0..total {
            let tube_idx = rocket_tube_index_for_seq(grid, seq);
            if tube_idx < 64 && (v.rocket_tube_mask & (1_u64 << tube_idx)) == 0 {
                v.rocket_tube_mask |= 1_u64 << tube_idx;
                break;
            }
        }
    }
    added
}

fn add_rocket_pod_ammo(v: &mut Vehicle, mut add: u16) -> u16 {
    let mut added = 0_u16;
    for m in &mut v.damage.modules {
        if m.kind == ModuleKind::RocketPod && !m.destroyed && m.hp > 0.0 && add > 0 {
            let space = m.ammo_capacity.saturating_sub(m.current_ammo);
            let take = space.min(add);
            if take > 0 {
                m.current_ammo = m.current_ammo.saturating_add(take);
                if m.blowout_panel {
                    v.damage.bustle_ammo_count = v.damage.bustle_ammo_count.saturating_add(take);
                } else {
                    v.damage.hull_ammo_count = v.damage.hull_ammo_count.saturating_add(take);
                }
                add -= take;
                added = added.saturating_add(take);
            }
        }
    }
    if added > 0 && !v.per_slot_ammo.is_empty() {
        let slot_idx = usize::from(v.selected_ammo_slot);
        let idx = if slot_idx < v.per_slot_ammo.len() {
            slot_idx
        } else {
            0
        };
        if let Some(slot) = v.per_slot_ammo.get_mut(idx) {
            *slot = slot.saturating_add(added);
        }
    }
    added
}

fn voxel_segment_hit(
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
    start: glam::DVec3,
    end: glam::DVec3,
) -> Option<glam::DVec3> {
    let (Some(dim_view), Some(blocks_ref)) = (view, blocks) else {
        return None;
    };
    let delta = end - start;
    let dist = delta.length();
    if !dist.is_finite() || dist <= 1e-4 {
        return None;
    }
    raycast_voxels(
        dim_view,
        blocks_ref,
        Some(tick_broken),
        start,
        delta / dist,
        dist,
    )
    .map(|h| h.pos)
}

fn indirect_origin_world(geo: &GeoModel, spec: &VehicleSpec, v: &Vehicle) -> glam::DVec3 {
    let bones = compute_vehicle_bones(geo, spec, v);
    bone_pivot_world(geo, &bones, &spec.turret.pitch_bone)
        .unwrap_or_else(|| v.chassis.pos + glam::DVec3::Y * 2.0)
}

fn collect_spot_candidates<'a>(
    catalog: &VehicleCatalog,
    vehicles: impl IntoIterator<Item = &'a Vehicle>,
    npcs: impl IntoIterator<Item = &'a RagdollNpc>,
    uavs: Option<&UavRegistry>,
    uav_catalog: Option<&UavCatalog>,
    ew_jammers: Option<&EwJammerRegistry>,
) -> Vec<SpotCandidate> {
    let mut out = Vec::new();
    for v in vehicles {
        let (unit_kind, radius_m) = catalog
            .get(&v.spec_id)
            .map_or((UNIT_KIND_MBT, 2.2), |spec| {
                let half = vehicle_hull_half_extents_m(spec);
                (unit_kind_for_vehicle(spec), f64::from(half.x.max(half.z)))
            });
        out.push(SpotCandidate {
            id: v.id,
            team_id: v.team_id,
            unit_kind,
            pos: v.chassis.pos + glam::DVec3::Y * 1.2,
            yaw_rad: v.chassis.yaw_rad,
            radius_m,
            alive: !v.damage.knocked_out,
            occupied: !v.seats.is_empty(),
        });
    }
    for npc in npcs {
        out.push(SpotCandidate {
            id: NPC_SPOT_ID_BASE.saturating_add(npc.npc_id),
            team_id: npc.team_id,
            unit_kind: UNIT_KIND_INFANTRY,
            pos: npc.pos + glam::DVec3::Y * 1.0,
            yaw_rad: npc.yaw_rad,
            radius_m: 0.85,
            alive: !npc.is_dead(),
            occupied: true,
        });
    }
    if let (Some(reg), Some(ucat)) = (uavs, uav_catalog) {
        for u in &reg.active_uavs {
            let unit_kind = ucat
                .get_uav(&u.spec_id)
                .map_or(UNIT_KIND_LOITERING_UAV, |s| match s.class {
                    sector0_data::uav::UavClass::ReconFixedWing
                    | sector0_data::uav::UavClass::HoverReconBomber => UNIT_KIND_RECON_UAV,
                    _ => UNIT_KIND_LOITERING_UAV,
                });
            out.push(SpotCandidate {
                id: UAV_SPOT_ID_BASE.saturating_add(u.uav_id),
                team_id: u.team_id,
                unit_kind,
                pos: u.pos(),
                yaw_rad: u.yaw_rad(),
                radius_m: 1.6,
                alive: true,
                occupied: true,
            });
        }
    }
    if let Some(jreg) = ew_jammers {
        for j in jreg.jammers() {
            if !j.active || j.just_destroyed || j.hp <= 0.0 {
                continue;
            }
            out.push(SpotCandidate {
                id: EW_JAMMER_SPOT_ID_BASE.saturating_add(j.jammer_id),
                team_id: j.team_id,
                unit_kind: UNIT_KIND_EW_JAMMER,
                pos: j.pos,
                yaw_rad: j.yaw_rad,
                radius_m: 0.7,
                alive: true,
                occupied: true,
            });
        }
    }
    out
}

fn crew_sessions_of(v: &Vehicle, players: &VehiclePlayerQuery<'_, '_>) -> Vec<PlayerSession> {
    v.seats
        .values()
        .filter_map(|&pe| players.get(pe).ok().map(|(_, o, _, _, _, _)| o.0))
        .collect()
}

fn resolve_map_tile_fallback_y(
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    player_pos: DVec3,
    default_ground_y: i16,
) -> i16 {
    if let (Some(dim_view), Some(blocks_ref)) = (view, blocks)
        && player_pos.x.is_finite()
        && player_pos.z.is_finite()
    {
        let px = player_pos.x.floor() as i32;
        let pz = player_pos.z.floor() as i32;
        if let Some(cell) = sample_mcrs_column_opt(dim_view, blocks_ref, px, pz, default_ground_y) {
            return cell.top_y;
        }
    }
    if player_pos.y.is_finite() {
        player_pos
            .y
            .floor()
            .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
    } else {
        default_ground_y
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn process_vehicle_client_packets(
    dimension: Single<Entity, With<Dimension>>,
    mut reader: MessageReader<Sector0ClientPacket>,
    catalog: Res<VehicleCatalog>,
    index: Res<VehicleIndex>,
    mut next_ids: ResMut<NextIds>,
    mut smoke_clouds: ResMut<SmokeClouds>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    tick_broken: Res<TickBrokenBlocks>,
    mut aux: VehiclePacketAux<'_, '_>,
    mut vehicles: Query<&mut Vehicle>,
    mut players: VehiclePlayerQuery<'_, '_>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
    mut rate_limits: Local<VehiclePacketRateLimits>,
) {
    let now_tick = rate_limits.advance_tick();
    let sessions: Vec<PlayerSession> = players.iter().map(|(_, o, _, _, _, _)| o.0).collect();
    let net_ids: HashMap<Entity, u32> = players
        .iter()
        .map(|(e, o, _, _, _, _)| (e, player_network_id(o.0) as u32))
        .collect();
    let view = world.get(*dimension);
    let mut seat_acted_players: HashSet<Entity> = HashSet::new();
    let mut tile_builds_remaining = MAX_TILE_BUILDS_PER_TICK;

    for pkt in reader.read() {
        match &pkt.message {
            sector0_protocol::ClientMessage::VehicleInput(msg) => {
                apply_vehicle_input(msg, pkt.entity, &catalog, &index, &mut vehicles, &players);
            }
            sector0_protocol::ClientMessage::SeatAction(msg) => {
                // At most 1 SeatAction per player per tick prevents deferred-Commands double-seating.
                if !seat_acted_players.insert(pkt.entity) {
                    continue;
                }
                let holding_ew_jammer =
                    aux.player_slots
                        .get(pkt.entity)
                        .ok()
                        .is_some_and(|(slots, selected, _)| {
                            slots.is_some_and(|s| {
                                player_held_equipment_by_data(s, selected, &aux.stack_data)
                                    == Some(ITEM_ID_EW_JAMMER_DOME)
                            })
                        });
                handle_seat_action(
                    pkt.entity,
                    msg,
                    holding_ew_jammer,
                    &catalog,
                    &index,
                    view.as_ref(),
                    blocks.as_deref(),
                    &tick_broken.0,
                    &sessions,
                    &net_ids,
                    &mut vehicles,
                    &mut players,
                    &mut commands,
                    &mut packets,
                );
            }
            sector0_protocol::ClientMessage::LrfPing(msg) => {
                if !msg.aim_world.iter().all(|v| v.is_finite()) {
                    continue;
                }
                let Ok((_, _, _, _, Some(occ), med)) = players.get(pkt.entity) else {
                    continue;
                };
                if med.is_some_and(|m| m.0.life_state != LifeState::Alive)
                    || occ.vehicle_id != msg.vehicle_id
                {
                    continue;
                }
                if !rate_limits.allow_lrf_ping(pkt.entity, now_tick) {
                    continue;
                }
                let (Some(blocks), Some(dim_view)) = (blocks.as_deref(), view.as_ref()) else {
                    continue;
                };
                let mut hit_dist: Option<f32> = None;
                let mut origin_and_dir: Option<(glam::DVec3, glam::DVec3)> = None;
                if let Ok(v) = vehicles.get(occ.vehicle_entity)
                    && !v.damage.knocked_out
                    && let (Some(spec), Some(geo)) =
                        (catalog.get(&v.spec_id), catalog.geo(&v.spec_id))
                {
                    let bones = compute_vehicle_bones(geo, spec, v);
                    let optic = spec
                        .seats
                        .iter()
                        .find(|s| s.id == occ.seat_id)
                        .and_then(|s| s.optic_id.as_deref())
                        .and_then(|oid| spec.optics.iter().find(|o| o.id == oid));
                    let optics_ok = !v.damage.firepower_factors().optics_damaged;
                    if optic.is_some_and(|o| o.has_lrf) && optics_ok {
                        let orig = optic
                            .and_then(|op| optic_sight_world_pos(spec, &bones, op))
                            .unwrap_or_else(|| v.chassis.pos + glam::DVec3::Y * 2.0);
                        let aim = glam::DVec3::new(
                            f64::from(msg.aim_world[0]),
                            f64::from(msg.aim_world[1]),
                            f64::from(msg.aim_world[2]),
                        );
                        let delta = aim - orig;
                        if delta.length_squared() > 1e-8 {
                            origin_and_dir = Some((orig, delta.normalize()));
                        }
                    }
                }
                if let Some((orig, dir)) = origin_and_dir {
                    let mut best =
                        raycast_voxels(dim_view, blocks, Some(&tick_broken.0), orig, dir, 4000.0)
                            .map(|h| h.dist as f32)
                            .unwrap_or(f32::INFINITY);
                    for other in &vehicles {
                        if other.id == occ.vehicle_id {
                            continue;
                        }
                        if let (Some(spec), Some(geo)) =
                            (catalog.get(&other.spec_id), catalog.geo(&other.spec_id))
                        {
                            let bones = compute_vehicle_bones(geo, spec, other);
                            if let Some(first) = trace_armor_layers(spec, &bones, orig, dir).first()
                            {
                                best = best.min(first.t_enter);
                            }
                            let half = vehicle_hull_half_extents_m(spec);
                            let inv_rot = other.chassis.rotation().inverse();
                            let o_local = inv_rot * (orig - other.chassis.pos).as_vec3();
                            let d_local = (inv_rot * dir.as_vec3()).normalize_or_zero();
                            if let Some(t_hull) = ray_aabb_hit_dist(
                                o_local,
                                d_local,
                                glam::Vec3::new(-half.x, 0.0, -half.z),
                                glam::Vec3::new(half.x, half.y * 2.0 + 0.15, half.z),
                                4000.0,
                            ) {
                                best = best.min(t_hull);
                            }
                        }
                    }
                    if let Some(env_clock) = aux.env_clock.as_deref() {
                        if let Some(t_enter) =
                            env_clock.first_smoke_hit(&smoke_clouds, orig, dir, f64::from(best), false)
                        {
                            best = best.min(t_enter as f32);
                        }
                    } else {
                        for cloud in &smoke_clouds.0 {
                            let oc = cloud.center - orig;
                            let proj = oc.dot(dir);
                            if proj < 0.0 {
                                continue;
                            }
                            let closest = orig + dir * proj;
                            let dist_sq = (closest - cloud.center).length_squared();
                            let r_sq = f64::from(cloud.radius_m) * f64::from(cloud.radius_m);
                            if dist_sq <= r_sq {
                                let t_enter = (proj - (r_sq - dist_sq).sqrt()).max(0.0) as f32;
                                best = best.min(t_enter);
                            }
                        }
                    }
                    if best.is_finite() {
                        hit_dist = Some(best);
                    }
                }
                if let Ok(mut v) = vehicles.get_mut(occ.vehicle_entity) {
                    let clamped_dist =
                        hit_dist.filter(|&d| d.is_finite() && (1.0..=4000.0).contains(&d));
                    v.lrf_distance_m = clamped_dist;
                    v.lrf_zero_m = clamped_dist;
                    let hit_world = clamped_dist.and_then(|dist| {
                        origin_and_dir
                            .map(|(orig, dir)| orig + dir * f64::from(dist))
                            .filter(|p| p.is_finite())
                    });
                    v.lrf_target_y = hit_world.map(|p| p.y);
                    v.lrf_hit_world = hit_world;
                    if let Some(hit_pos) = hit_world {
                        if let Some(intel) = aux.intel.as_deref_mut() {
                            intel.record_laser_spot(v.id, v.team_id, hit_pos);
                        }
                        let cue = ServerMessage::VehicleCue(VehicleCueMsg {
                            vehicle_id: v.id,
                            kind: VehicleCueKind::CrewVoice(CrewVoiceKind::RangeMeasured),
                            pos: v.chassis.pos.to_array(),
                            intensity: 1.0,
                        });
                        if let Some(session) =
                            players.get(pkt.entity).ok().map(|(_, o, _, _, _, _)| o.0)
                        {
                            send_sector0_to_player(&mut packets, session, &cue);
                        }
                    }
                }
            }
            sector0_protocol::ClientMessage::SmokeDeploy => {
                let Ok((_, _, _, _, Some(occ), med)) = players.get(pkt.entity) else {
                    continue;
                };
                if med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
                    continue;
                }
                if let Ok(mut v) = vehicles.get_mut(occ.vehicle_entity)
                    && !v.damage.knocked_out
                    && !v.damage.turret_detached
                    && v.smoke_charges > 0
                    && let (Some(spec), Some(geo)) =
                        (catalog.get(&v.spec_id), catalog.geo(&v.spec_id))
                {
                    v.smoke_charges -= 1;
                    let bones = compute_vehicle_bones(geo, spec, &v);
                    for launcher in &spec.smoke_launchers {
                        let mat = bones.get(&launcher.parent_bone).unwrap_or_else(|| {
                            glam::Mat4::from_translation(v.chassis.pos.as_vec3())
                        });
                        let p = mat.transform_point3(glam::Vec3::from_array(launcher.pos));
                        let d = mat
                            .transform_vector3(glam::Vec3::from_array(launcher.dir))
                            .normalize_or_zero();
                        let center = glam::DVec3::new(
                            f64::from(p.x) + f64::from(d.x) * 14.0,
                            (f64::from(p.y) + f64::from(d.y) * 4.0).min(v.chassis.pos.y + 3.5),
                            f64::from(p.z) + f64::from(d.z) * 14.0,
                        );
                        let cloud_id = next_ids.alloc_smoke();
                        let msg = SmokeCloudMsg {
                            cloud_id,
                            vehicle_id: v.id,
                            center: center.to_array(),
                            velocity: [d.x * 2.0, 0.5, d.z * 2.0],
                            radius_m: 6.5,
                            duration_s: 15.0,
                            blocks_thermal: true,
                        };
                        smoke_clouds.0.push(SmokeCloudEntry {
                            cloud_id,
                            vehicle_id: v.id,
                            center,
                            velocity: glam::Vec3::from_array(msg.velocity),
                            radius_m: msg.radius_m,
                            remaining_s: msg.duration_s,
                            blocks_thermal: true,
                        });
                        broadcast_sector0(
                            &mut packets,
                            sessions.iter().copied(),
                            &ServerMessage::SmokeCloud(msg),
                        );
                    }
                }
            }
            sector0_protocol::ClientMessage::FireExtinguisher => {
                let Ok((_, _, _, _, Some(occ), med)) = players.get(pkt.entity) else {
                    continue;
                };
                if med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
                    continue;
                }
                let veh_entity = occ.vehicle_entity;
                if let Ok(mut v) = vehicles.get_mut(veh_entity)
                    && trigger_fpe(&mut v.damage)
                {
                    v.last_broadcast_hash = 0;
                    let crew = crew_sessions_of(&v, &players);
                    send_crew_voice(
                        &mut packets,
                        &crew,
                        v.id,
                        v.chassis.pos,
                        CrewVoiceKind::RepairDone,
                    );
                }
            }
            sector0_protocol::ClientMessage::DeployToggle(msg) => {
                let Ok((_, _, _, _, Some(occ), med)) = players.get(pkt.entity) else {
                    continue;
                };
                if med.is_some_and(|m| m.0.life_state != LifeState::Alive)
                    || occ.vehicle_id != msg.vehicle_id
                {
                    continue;
                }
                if let Ok(mut v) = vehicles.get_mut(occ.vehicle_entity)
                    && !v.damage.knocked_out
                    && (!msg.deploy || v.chassis.roll_rad.abs() <= 0.95)
                    && let Some(spec) = catalog.get(&v.spec_id)
                    && spec
                        .deploy
                        .as_ref()
                        .is_some_and(|d| d.kind != DeployKind::None)
                {
                    v.want_deploy = msg.deploy;
                    if !msg.deploy {
                        v.active_indirect_order = None;
                        v.indirect_aim_live_until_s = 0.0;
                    }
                }
            }
            sector0_protocol::ClientMessage::IndirectAimRequest(msg) => {
                if !msg.zone_radius_m.is_finite()
                    || !msg.target_a.iter().all(|x| x.is_finite())
                    || msg
                        .target_b
                        .is_some_and(|b| !b.iter().all(|x| x.is_finite()))
                    || msg
                        .extra_targets
                        .iter()
                        .any(|t| !t.iter().all(|x| x.is_finite()))
                {
                    continue;
                }
                let Ok((_, owner, _, _, Some(occ), med)) = players.get(pkt.entity) else {
                    continue;
                };
                if med.is_some_and(|m| m.0.life_state != LifeState::Alive)
                    || occ.vehicle_id != msg.vehicle_id
                {
                    continue;
                }
                if !rate_limits.allow_indirect_aim(pkt.entity, now_tick) {
                    continue;
                }
                let requester_session = owner.0;
                if let Ok(mut v) = vehicles.get_mut(occ.vehicle_entity)
                    && !v.damage.knocked_out
                    && let (Some(spec), Some(geo)) =
                        (catalog.get(&v.spec_id), catalog.geo(&v.spec_id))
                    && spec.indirect_fire.is_some()
                    && let Some(shell) = resolve_primary_shell(&v, spec)
                {
                    let sim_time = (v.tick_counter as f32) * FIXED_TICK_DT_S;
                    if msg.mode == MODE_MLRS_MULTI_TARGET {
                        let max_t = spec
                            .indirect_fire
                            .as_ref()
                            .map_or(1, |i| usize::from(i.max_targets.max(1)));
                        v.himars_pin_locks =
                            reconcile_himars_pin_locks(&v.himars_pin_locks, msg, max_t);
                    } else if !v.himars_pin_locks.is_empty() {
                        v.himars_pin_locks.clear();
                    }
                    if let Some(prev_plan) = v.cached_indirect_plan.as_ref() {
                        let prev_target = glam::DVec3::from_array(prev_plan.request.target_a);
                        let new_target = glam::DVec3::from_array(msg.target_a);
                        let move_dist_m = (new_target - prev_target).length() as f32;
                        if move_dist_m.is_finite() && move_dist_m > 3.0 {
                            let cursor_bloom = ((move_dist_m - 3.0) * 0.015).min(1.8);
                            v.aim_bloom = (v.aim_bloom + cursor_bloom).clamp(1.0, MAX_AIM_BLOOM);
                        }
                    }
                    let origin = indirect_origin_world(geo, spec, &v);
                    let is_deployed = spec
                        .deploy
                        .as_ref()
                        .is_none_or(|d| d.kind == DeployKind::None)
                        || v.deploy.phase == DeployPhase::Deployed;
                    let avail_ammo = v
                        .damage
                        .bustle_ammo_count
                        .saturating_add(v.damage.hull_ammo_count);
                    let (mut plan, _) = solve_indirect_aim_request(
                        spec,
                        shell,
                        msg,
                        origin,
                        v.chassis.yaw_rad,
                        is_deployed,
                        v.damage.is_stabilizer_jack_disabled(spec),
                        v.damage.is_fcc_disabled(spec),
                        v.damage.is_mrsi_disabled(spec),
                        v.mrsi_cooldown_s,
                        v.aim_bloom,
                        avail_ammo,
                        |a, b| {
                            voxel_segment_hit(
                                view.as_ref(),
                                blocks.as_deref(),
                                &tick_broken.0,
                                a,
                                b,
                            )
                        },
                    );
                    let yaw_err_deg =
                        wrap_angle_pi(plan.solution.target_hull_yaw_rad - v.turret.yaw_rad)
                            .abs()
                            .to_degrees();
                    let pitch_err_deg = if solution_allows_execution(&plan.solution) {
                        (plan.solution.target_pitch_rad - v.turret.pitch_rad)
                            .abs()
                            .to_degrees()
                    } else {
                        0.0
                    };
                    let err_floor = if yaw_err_deg.is_finite() && pitch_err_deg.is_finite() {
                        (1.0 + (yaw_err_deg + pitch_err_deg) * AIM_ERR_BLOOM_PER_DEG)
                            .clamp(1.0, MAX_AIM_BLOOM)
                    } else {
                        1.0
                    };
                    v.aim_bloom = v.aim_bloom.max(err_floor).clamp(1.0, MAX_AIM_BLOOM);
                    let sol_msg = plan.msg_with_bloom(v.aim_bloom);
                    plan.last_msg = sol_msg.clone();
                    if solution_allows_execution(&plan.solution) {
                        v.active_charge_index = sol_msg.resolved_charge;
                    }
                    v.indirect_arc = if msg.arc == 1
                        && spec
                            .indirect_fire
                            .as_ref()
                            .is_none_or(|i| i.allow_high_angle)
                    {
                        IndirectArc::High
                    } else {
                        IndirectArc::Low
                    };
                    v.cached_indirect_plan = Some(plan);
                    v.indirect_aim_live_until_s = sim_time + INDIRECT_AIM_LIVE_WINDOW_S;
                    v.indirect_aim_requester = Some(pkt.entity);
                    v.manual_quadrant_target = None;
                    v.manual_quadrant_aim_anchor = None;
                    v.last_pushed_aim_bloom = v.aim_bloom;
                    v.last_indirect_solution_push_s = sim_time;
                    // Hover requests omit crew voice warnings (emitted on ORDER_EXECUTE) to prevent 10 Hz audio spam.
                    send_sector0_to_player(
                        &mut packets,
                        requester_session,
                        &ServerMessage::IndirectSolution(sol_msg),
                    );
                }
            }
            sector0_protocol::ClientMessage::IndirectFireOrder(msg) => {
                let Ok((_, owner, _, _, Some(occ), med)) = players.get(pkt.entity) else {
                    continue;
                };
                if med.is_some_and(|m| m.0.life_state != LifeState::Alive)
                    || occ.vehicle_id != msg.vehicle_id
                {
                    continue;
                }
                let requester_session = owner.0;
                let Ok(mut v) = vehicles.get_mut(occ.vehicle_entity) else {
                    continue;
                };
                let (Some(spec), Some(geo)) = (catalog.get(&v.spec_id), catalog.geo(&v.spec_id))
                else {
                    continue;
                };
                let horiz_speed = v.chassis.vel.x.hypot(v.chassis.vel.z) as f32;

                match msg.action {
                    ORDER_CANCEL => {
                        v.active_indirect_order = None;
                        v.indirect_aim_live_until_s = 0.0;
                        v.himars_pin_locks.clear();
                        if v.pod_reload_active {
                            v.pod_reload_active = false;
                            v.pod_reload_progress = 0.0;
                            v.pod_tube_timer_s = 0.0;
                            v.last_fire_s = (v.tick_counter as f32) * FIXED_TICK_DT_S;
                            v.passive_reload_accum_s = 0.0;
                        }
                    }
                    ORDER_RELOAD_POD => {
                        if v.pod_reload_active
                            || v.damage.knocked_out
                            || v.damage.is_rocket_pod_disabled(spec)
                            || horiz_speed > 0.5
                        {
                            continue;
                        }
                        let Some(pod_reload) = spec
                            .indirect_fire
                            .as_ref()
                            .and_then(|i| i.pod_reload.as_ref())
                        else {
                            continue;
                        };
                        let (cur, cap) = rocket_pod_ammo_totals(&v);
                        if cap == 0 || cur >= cap {
                            continue;
                        }
                        let near_supply = aux.supply_zones.as_deref().is_some_and(|sz| {
                            is_near_supply_zone(v.chassis.pos, &sz.0, pod_reload.supply_radius_m)
                        });
                        if !near_supply {
                            continue;
                        }
                        v.active_indirect_order = None;
                        v.pod_reload_active = true;
                        v.pod_tube_timer_s = 0.0;
                        v.passive_reload_accum_s = 0.0;
                        v.pod_reload_progress = match pod_reload.reload_mode {
                            PodReloadMode::PodSwap => 0.0,
                            PodReloadMode::PerTube => {
                                (f32::from(cur) / f32::from(cap)).clamp(0.0, 1.0)
                            }
                        };
                        let crew = crew_sessions_of(&v, &players);
                        send_crew_voice(
                            &mut packets,
                            &crew,
                            v.id,
                            v.chassis.pos,
                            CrewVoiceKind::PodReloading,
                        );
                    }
                    ORDER_EXECUTE => {
                        if v.damage.knocked_out
                            || v.pod_reload_active
                            || v.repair_active
                            || v.damage.is_fcc_disabled(spec)
                            || v.damage.is_rocket_pod_disabled(spec)
                            || !v.damage.firepower_factors().can_fire_main
                        {
                            continue;
                        }
                        let Some(mut plan) = v.cached_indirect_plan.clone() else {
                            continue;
                        };
                        if plan.request.mode == MODE_SPG_MRSI
                            && (v.damage.is_mrsi_disabled(spec) || v.mrsi_cooldown_s > 0.0)
                        {
                            continue;
                        }
                        let Some(shell) = resolve_primary_shell(&v, spec) else {
                            continue;
                        };
                        let avail_ammo = v
                            .damage
                            .bustle_ammo_count
                            .saturating_add(v.damage.hull_ammo_count);
                        if avail_ammo == 0 {
                            continue;
                        }
                        let has_deploy = spec
                            .deploy
                            .as_ref()
                            .is_some_and(|d| d.kind != DeployKind::None);
                        let can_fire_undeployed =
                            spec.deploy.as_ref().is_none_or(|d| d.can_fire_undeployed);
                        let is_deployed = !has_deploy || v.deploy.phase == DeployPhase::Deployed;
                        let can_fire_now = is_deployed
                            || (v.deploy.phase == DeployPhase::Mobile && can_fire_undeployed);
                        let jack_disabled = v.damage.is_stabilizer_jack_disabled(spec);
                        let origin = indirect_origin_world(geo, spec, &v);

                        let awaiting_deploy = if can_fire_now {
                            let (re_plan, re_msg) = solve_indirect_aim_request(
                                spec,
                                shell,
                                &plan.request,
                                origin,
                                v.chassis.yaw_rad,
                                is_deployed,
                                jack_disabled,
                                false,
                                v.damage.is_mrsi_disabled(spec),
                                v.mrsi_cooldown_s,
                                v.aim_bloom,
                                avail_ammo,
                                |a, b| {
                                    voxel_segment_hit(
                                        view.as_ref(),
                                        blocks.as_deref(),
                                        &tick_broken.0,
                                        a,
                                        b,
                                    )
                                },
                            );
                            let reject_reason = re_plan.solution.reject_reason;
                            plan = re_plan;
                            v.cached_indirect_plan = Some(plan.clone());
                            if !solution_allows_execution(&plan.solution) {
                                v.last_pushed_aim_bloom = v.aim_bloom;
                                v.last_indirect_solution_push_s =
                                    (v.tick_counter as f32) * FIXED_TICK_DT_S;
                                send_sector0_to_player(
                                    &mut packets,
                                    requester_session,
                                    &ServerMessage::IndirectSolution(re_msg),
                                );
                                let crew = crew_sessions_of(&v, &players);
                                if reject_reason == IndirectRejectReason::CabHazard {
                                    send_crew_voice(
                                        &mut packets,
                                        &crew,
                                        v.id,
                                        v.chassis.pos,
                                        CrewVoiceKind::CabHazard,
                                    );
                                }
                                continue;
                            }
                            if reject_reason == IndirectRejectReason::ObstacleBlocked {
                                v.last_pushed_aim_bloom = v.aim_bloom;
                                v.last_indirect_solution_push_s =
                                    (v.tick_counter as f32) * FIXED_TICK_DT_S;
                                send_sector0_to_player(
                                    &mut packets,
                                    requester_session,
                                    &ServerMessage::IndirectSolution(re_msg.clone()),
                                );
                                let crew = crew_sessions_of(&v, &players);
                                send_crew_voice(
                                    &mut packets,
                                    &crew,
                                    v.id,
                                    v.chassis.pos,
                                    CrewVoiceKind::TargetBlocked,
                                );
                            }
                            v.active_charge_index = re_msg.resolved_charge;
                            false
                        } else if (v.deploy.phase == DeployPhase::Mobile && horiz_speed <= 0.5)
                            || v.deploy.phase == DeployPhase::Deploying
                            || v.deploy.phase == DeployPhase::Undeploying
                        {
                            let (re_plan, re_msg) = solve_indirect_aim_request(
                                spec,
                                shell,
                                &plan.request,
                                origin,
                                v.chassis.yaw_rad,
                                true,
                                jack_disabled,
                                false,
                                v.damage.is_mrsi_disabled(spec),
                                v.mrsi_cooldown_s,
                                v.aim_bloom,
                                avail_ammo,
                                |a, b| {
                                    voxel_segment_hit(
                                        view.as_ref(),
                                        blocks.as_deref(),
                                        &tick_broken.0,
                                        a,
                                        b,
                                    )
                                },
                            );
                            let reject_reason = re_plan.solution.reject_reason;
                            if solution_allows_execution(&re_plan.solution) {
                                v.active_charge_index = re_msg.resolved_charge;
                            }
                            plan = re_plan;
                            v.cached_indirect_plan = Some(plan.clone());
                            v.last_pushed_aim_bloom = v.aim_bloom;
                            v.last_indirect_solution_push_s =
                                (v.tick_counter as f32) * FIXED_TICK_DT_S;
                            send_sector0_to_player(
                                &mut packets,
                                requester_session,
                                &ServerMessage::IndirectSolution(re_msg),
                            );
                            if !solution_allows_execution(&plan.solution) {
                                let crew = crew_sessions_of(&v, &players);
                                if reject_reason == IndirectRejectReason::CabHazard {
                                    send_crew_voice(
                                        &mut packets,
                                        &crew,
                                        v.id,
                                        v.chassis.pos,
                                        CrewVoiceKind::CabHazard,
                                    );
                                }
                                continue;
                            }
                            if reject_reason == IndirectRejectReason::ObstacleBlocked {
                                let crew = crew_sessions_of(&v, &players);
                                send_crew_voice(
                                    &mut packets,
                                    &crew,
                                    v.id,
                                    v.chassis.pos,
                                    CrewVoiceKind::TargetBlocked,
                                );
                            }
                            v.want_deploy = true;
                            true
                        } else {
                            let (_, re_msg) = solve_indirect_aim_request(
                                spec,
                                shell,
                                &plan.request,
                                origin,
                                v.chassis.yaw_rad,
                                false,
                                jack_disabled,
                                false,
                                v.damage.is_mrsi_disabled(spec),
                                v.mrsi_cooldown_s,
                                v.aim_bloom,
                                avail_ammo,
                                |a, b| {
                                    voxel_segment_hit(
                                        view.as_ref(),
                                        blocks.as_deref(),
                                        &tick_broken.0,
                                        a,
                                        b,
                                    )
                                },
                            );
                            send_sector0_to_player(
                                &mut packets,
                                requester_session,
                                &ServerMessage::IndirectSolution(re_msg),
                            );
                            continue;
                        };

                        let pin_blooms: Vec<f32> = if plan.request.mode == MODE_MLRS_MULTI_TARGET {
                            let max_t = spec
                                .indirect_fire
                                .as_ref()
                                .map_or(1, |i| usize::from(i.max_targets.max(1)));
                            v.himars_pin_locks = reconcile_himars_pin_locks(
                                &v.himars_pin_locks,
                                &plan.request,
                                max_t,
                            );
                            v.himars_pin_locks.iter().map(|(_, b)| *b).collect()
                        } else {
                            Vec::new()
                        };
                        if let Some(order) = build_indirect_order(
                            spec,
                            shell,
                            &plan,
                            origin,
                            v.chassis.yaw_rad,
                            is_deployed,
                            awaiting_deploy,
                            jack_disabled,
                            v.aim_bloom,
                            &pin_blooms,
                            avail_ammo,
                            Some(requester_session),
                            |a, b| {
                                voxel_segment_hit(
                                    view.as_ref(),
                                    blocks.as_deref(),
                                    &tick_broken.0,
                                    a,
                                    b,
                                )
                            },
                        ) {
                            v.active_indirect_order = Some(order);
                            v.manual_quadrant_target = None;
                            v.himars_pin_locks.clear();
                        }
                    }
                    _ => {}
                }
            }
            sector0_protocol::ClientMessage::ManualQuadrantInput(msg) => {
                if !msg.azimuth_delta_rad.is_finite() || !msg.elevation_delta_rad.is_finite() {
                    continue;
                }
                let Ok((_, _, _, _, Some(occ), med)) = players.get(pkt.entity) else {
                    continue;
                };
                if med.is_some_and(|m| m.0.life_state != LifeState::Alive)
                    || occ.vehicle_id != msg.vehicle_id
                {
                    continue;
                }
                if let Ok(mut v) = vehicles.get_mut(occ.vehicle_entity)
                    && !v.damage.knocked_out
                    && let Some(spec) = catalog.get(&v.spec_id)
                {
                    if msg.charge_index != 0xFF
                        && let Some(shell) = resolve_primary_shell(&v, spec)
                    {
                        let max_idx = shell.propellant_charges.len().saturating_sub(1) as u8;
                        v.active_charge_index = msg.charge_index.min(max_idx);
                    }
                    let allow_high = spec
                        .indirect_fire
                        .as_ref()
                        .is_none_or(|i| i.allow_high_angle);
                    v.indirect_arc = if msg.arc == 1 && allow_high {
                        IndirectArc::High
                    } else {
                        IndirectArc::Low
                    };
                    if msg.salvo_count > 0 {
                        v.manual_salvo_count = msg.salvo_count;
                    }
                    if msg.azimuth_delta_rad.abs() > 1e-6 || msg.elevation_delta_rad.abs() > 1e-6 {
                        let (base_yaw, base_pitch) = v
                            .manual_quadrant_target
                            .unwrap_or((v.turret.yaw_rad, v.turret.pitch_rad));
                        let mut target_yaw =
                            wrap_angle_pi(base_yaw - msg.azimuth_delta_rad.clamp(-0.5, 0.5));
                        if let (Some(min_y), Some(max_y)) =
                            (spec.turret.min_yaw_deg, spec.turret.max_yaw_deg)
                        {
                            target_yaw = target_yaw.clamp(min_y.to_radians(), max_y.to_radians());
                        }
                        let min_p = spec.turret.min_pitch_deg.to_radians();
                        let max_p = spec.turret.max_pitch_deg.to_radians().max(min_p);
                        let target_pitch = (base_pitch + msg.elevation_delta_rad.clamp(-0.5, 0.5))
                            .clamp(min_p, max_p);
                        v.manual_quadrant_target = Some((target_yaw, target_pitch));
                        v.manual_quadrant_aim_anchor = v
                            .gunner_control
                            .as_ref()
                            .or(v.driver_control.as_ref())
                            .map(|c| c.aim_world);
                        v.indirect_aim_live_until_s = 0.0;
                    }
                }
            }
            sector0_protocol::ClientMessage::SpotTargetRequest(msg) => {
                if !msg.eye_pos.iter().all(|x| x.is_finite())
                    || !msg.look_dir.iter().all(|x| x.is_finite())
                {
                    continue;
                }
                let Ok((_, owner, player_tf, _, occ_opt, med)) = players.get(pkt.entity) else {
                    continue;
                };
                if med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
                    continue;
                }
                let requester_session = owner.0;
                let spotter_key = u64::from(player_network_id(requester_session) as u32);
                let spotter_own_unit_id = occ_opt.map(|o| o.vehicle_id);
                let spotter_team = occ_opt
                    .and_then(|o| vehicles.get(o.vehicle_entity).ok())
                    .map_or(TEAM_FRIENDLY, |v| v.team_id);

                let live_uav = aux
                    .uavs
                    .as_deref()
                    .and_then(|reg| reg.operator_live_uav(pkt.entity))
                    .and_then(|uav| {
                        aux.uav_catalog
                            .as_deref()
                            .and_then(|cat| cat.get_uav(&uav.spec_id))
                            .and_then(|uspec| uspec.optics.as_ref().map(|opt| (uav, uspec, opt)))
                    });
                let (effective_req, max_range_m, effective_own_id) = match live_uav {
                    Some((uav, uspec, opt))
                        if !uav.gimbal_destroyed
                            && uav.link_q >= 0.05
                            && opt.spot_range_m > 0.0 =>
                    {
                        let mut req = *msg;
                        req.eye_pos = uav.gimbal_world_pos(uspec).to_array();
                        (
                            req,
                            f64::from(opt.spot_range_m).max(SPOT_MAX_RANGE_M),
                            Some(UAV_SPOT_ID_BASE.saturating_add(uav.uav_id)),
                        )
                    }
                    _ if (msg.flags & SPOT_FLAG_FROM_UAV) != 0 => {
                        send_sector0_to_player(
                            &mut packets,
                            requester_session,
                            &ServerMessage::SpotFeedback(
                                sector0_protocol::messages::SpotFeedbackMsg {
                                    hit: false,
                                    cooldown_s: 0.4,
                                    target_id: None,
                                    target_pos: None,
                                },
                            ),
                        );
                        continue;
                    }
                    _ => {
                        let anchor = if let Some(occ) = occ_opt
                            && let Ok(v) = vehicles.get(occ.vehicle_entity)
                        {
                            vehicle_spot_eye_anchor(&catalog, v, &occ.seat_id)
                        } else {
                            let eye_h = aux
                                .player_slots
                                .get(pkt.entity)
                                .ok()
                                .and_then(|(_, _, stance)| stance)
                                .map_or(PLAYER_EYE_HEIGHT_M, |s| {
                                    f64::from(s.controller.current_eye_height_m())
                                });
                            glam::DVec3::new(
                                player_tf.translation.x,
                                player_tf.translation.y + eye_h,
                                player_tf.translation.z,
                            )
                        };
                        let mut req = *msg;
                        req.eye_pos = resolve_authoritative_spot_eye(
                            anchor,
                            glam::DVec3::from_array(msg.eye_pos),
                            view.as_ref(),
                            blocks.as_deref(),
                            &tick_broken.0,
                        )
                        .to_array();
                        (req, SPOT_MAX_RANGE_M, spotter_own_unit_id)
                    }
                };

                if let Some(intel) = aux.intel.as_deref_mut() {
                    let candidates = collect_spot_candidates(
                        &catalog,
                        vehicles.iter(),
                        aux.ragdoll_npcs.iter(),
                        aux.uavs.as_deref(),
                        aux.uav_catalog.as_deref(),
                        aux.ew_jammers.as_deref(),
                    );
                    let smokes: Vec<SmokeSphere> = smoke_clouds
                        .0
                        .iter()
                        .map(|c| SmokeSphere {
                            center: c.center,
                            radius_m: f64::from(c.radius_m),
                        })
                        .collect();
                    let feedback = intel.process_spot_request_with_range(
                        spotter_key,
                        spotter_team,
                        effective_own_id,
                        &effective_req,
                        &candidates,
                        &smokes,
                        max_range_m,
                        |eye, target| {
                            let (Some(dim_view), Some(blocks_ref)) =
                                (view.as_ref(), blocks.as_deref())
                            else {
                                return false;
                            };
                            let delta = target - eye;
                            let dist = delta.length();
                            if !dist.is_finite() || dist <= 0.25 {
                                return false;
                            }
                            raycast_voxels(
                                dim_view,
                                blocks_ref,
                                Some(&tick_broken.0),
                                eye,
                                delta / dist,
                                dist,
                            )
                            .is_some_and(|h| h.dist + 0.35 < dist)
                        },
                    );
                    send_sector0_to_player(
                        &mut packets,
                        requester_session,
                        &ServerMessage::SpotFeedback(feedback),
                    );
                }
            }
            sector0_protocol::ClientMessage::MapTilesRequest(msg) => {
                let Ok((_, owner, player_tf, _, _, _)) = players.get(pkt.entity) else {
                    continue;
                };
                if !rate_limits.allow_map_tiles(pkt.entity, now_tick) {
                    continue;
                }
                let requester_session = owner.0;
                if let Some(atlas) = aux.map_atlas.as_deref_mut() {
                    let crater_ref_y = atlas.default_ground_y();
                    let fallback_y = resolve_map_tile_fallback_y(
                        view.as_ref(),
                        blocks.as_deref(),
                        player_tf.translation,
                        crater_ref_y,
                    );
                    let (chunks, built) = atlas.handle_tiles_request_budgeted(
                        msg,
                        tile_builds_remaining,
                        |wx, wz| {
                            if let (Some(dim_view), Some(blocks_ref)) =
                                (view.as_ref(), blocks.as_deref())
                            {
                                sample_mcrs_column_opt(dim_view, blocks_ref, wx, wz, crater_ref_y)
                                    .unwrap_or_else(|| flat_ground_cell(fallback_y))
                            } else {
                                flat_ground_cell(fallback_y)
                            }
                        },
                    );
                    tile_builds_remaining = tile_builds_remaining.saturating_sub(built);
                    for chunk in chunks {
                        send_sector0_to_player(
                            &mut packets,
                            requester_session,
                            &ServerMessage::MapTileChunk(chunk),
                        );
                    }
                }
            }
            sector0_protocol::ClientMessage::RadioDeviceControl(_)
            | sector0_protocol::ClientMessage::RadioPttState(_)
            | sector0_protocol::ClientMessage::EwJammerConfig(_)
            | sector0_protocol::ClientMessage::EwJammerMountAction(_)
            | sector0_protocol::ClientMessage::RadioUdpAuthRequest(_)
            | sector0_protocol::ClientMessage::UavLauncherInteract(_)
            | sector0_protocol::ClientMessage::UavLaunchOrder(_)
            | sector0_protocol::ClientMessage::UavCommand(_)
            | sector0_protocol::ClientMessage::ThrowGrenade(_)
            | sector0_protocol::ClientMessage::UavEquipmentAction(_)
            | sector0_protocol::ClientMessage::FpvControlInput(_)
            | sector0_protocol::ClientMessage::UavGimbalControl(_)
            | sector0_protocol::ClientMessage::UavPayloadDrop(_)
            | sector0_protocol::ClientMessage::UavCameraSwitch(_)
            | sector0_protocol::ClientMessage::MedicalSessionRequest(_)
            | sector0_protocol::ClientMessage::MedicalHold(_)
            | sector0_protocol::ClientMessage::MedicalActionCommit(_)
            | sector0_protocol::ClientMessage::ProvisionConsumeAction(_)
            | sector0_protocol::ClientMessage::MedicalInspectQuery(_)
            | sector0_protocol::ClientMessage::MedicalRespawnRequest
            | sector0_protocol::ClientMessage::WeaponFireRequest(_)
            | sector0_protocol::ClientMessage::WeaponActionRequest(_)
            | sector0_protocol::ClientMessage::WeaponAttachSwapRequest(_)
            | sector0_protocol::ClientMessage::MagPackAction(_)
            | sector0_protocol::ClientMessage::PlayerStanceRequest(_)
            | sector0_protocol::ClientMessage::WeaponObstructionSync(_)
            | sector0_protocol::ClientMessage::PlayerMovementEvent(_) => {}
            sector0_protocol::ClientMessage::StrategicViewCenter(msg) => {
                let Ok((_, _, player_tf, _, occ_opt, med)) = players.get(pkt.entity) else {
                    continue;
                };
                if !msg.active || med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
                    if med.is_some_and(|m| m.0.life_state != LifeState::Alive)
                        || !aux.uav_streams.contains(pkt.entity)
                    {
                        commands.entity(pkt.entity).remove::<StrategicCameraView>();
                    }
                    continue;
                }
                let indirect_anchor = occ_opt.and_then(|occ| {
                    let v = vehicles.get(occ.vehicle_entity).ok()?;
                    if v.damage.knocked_out {
                        return None;
                    }
                    let spec = catalog.get(&v.spec_id)?;
                    spec.indirect_fire.is_some().then_some(v.chassis.pos)
                });
                let player_pos = glam::DVec3::new(
                    player_tf.translation.x,
                    player_tf.translation.y,
                    player_tf.translation.z,
                );
                let has_uav_auth = aux.uav_streams.contains(pkt.entity)
                    || aux
                        .player_slots
                        .get(pkt.entity)
                        .ok()
                        .and_then(|(slots, _, _)| slots)
                        .is_some_and(|slots| {
                            player_has_item_anywhere(slots, &aux.stack_data, ITEM_ID_UAV_TABLET)
                                || player_has_item_anywhere(
                                    slots,
                                    &aux.stack_data,
                                    ITEM_ID_FPV_CONTROLLER,
                                )
                                || player_has_item_anywhere(
                                    slots,
                                    &aux.stack_data,
                                    ITEM_ID_MAVIC_RC,
                                )
                        })
                    || aux.uavs.as_deref().is_some_and(|reg| {
                        reg.active_uavs.iter().any(|u| {
                            u.owner_entity == Some(pkt.entity)
                                || u.operator_live == Some(pkt.entity)
                        }) || reg.launchers.iter().any(|l| {
                            !l.despawned
                                && (l.owner_entity == Some(pkt.entity)
                                    || (l.pos - player_pos).length_squared()
                                        <= STRATEGIC_VIEW_LAUNCHER_PROXIMITY_M
                                            * STRATEGIC_VIEW_LAUNCHER_PROXIMITY_M)
                        })
                    });
                let Some(anchor) = indirect_anchor.or_else(|| has_uav_auth.then_some(player_pos))
                else {
                    continue;
                };
                if !rate_limits.allow_strategic_view(pkt.entity, now_tick) {
                    continue;
                }
                commands
                    .entity(pkt.entity)
                    .remove::<UavCameraStreamActive>();
                let (cx, cz) = clamp_strategic_chunk_to_range(
                    anchor,
                    msg.chunk_x,
                    msg.chunk_z,
                    STRATEGIC_VIEW_MAX_RANGE_M,
                );
                let radius = msg.radius.clamp(6, MAX_STRATEGIC_STREAM_RADIUS);
                commands.entity(pkt.entity).insert(StrategicCameraView {
                    center: SectionPos::new(cx, 0, cz),
                    radius,
                });
            }
            sector0_protocol::ClientMessage::GearActionRequest(_) => {}
        }
    }
}

fn apply_vehicle_input(
    msg: &VehicleInputMsg,
    player: Entity,
    catalog: &VehicleCatalog,
    index: &VehicleIndex,
    vehicles: &mut Query<&mut Vehicle>,
    players: &VehiclePlayerQuery<'_, '_>,
) {
    // Review Focus #5: guard every incoming float cleanly so non-finite payloads never reach physics.
    if !msg.throttle.is_finite()
        || !msg.steer.is_finite()
        || !msg.aim_world.iter().all(|v| v.is_finite())
        || !msg.commander_aim_world.iter().all(|v| v.is_finite())
    {
        return;
    }
    let Ok((_, _, _, _, Some(occ), med)) = players.get(player) else {
        return;
    };
    if med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
        return;
    }
    if occ.vehicle_id != msg.vehicle_id {
        return;
    }
    let Some(&veh_entity) = index.0.get(&msg.vehicle_id) else {
        return;
    };
    let Ok(mut v) = vehicles.get_mut(veh_entity) else {
        return;
    };
    if v.damage.knocked_out {
        return;
    }
    let spec_opt = catalog.get(&v.spec_id);
    let main_ammo_len = spec_opt
        .and_then(|s| s.weapons.iter().find(|w| w.role.is_primary()))
        .map_or(0, |w| w.ammo_ids.len());
    let valid_ammo_slot = usize::from(msg.selected_ammo_slot) < main_ammo_len;
    let has_ess = spec_opt.is_some_and(|s| s.mobility.has_ess);
    let has_ir_spotlight = spec_opt.is_some_and(|s| s.optics.iter().any(|o| o.has_ir_spotlight));
    let has_hunter_killer = spec_opt.is_some_and(has_hunter_killer);
    let aim_world = glam::DVec3::new(
        f64::from(msg.aim_world[0]),
        f64::from(msg.aim_world[1]),
        f64::from(msg.aim_world[2]),
    );
    let commander_aim_world = glam::DVec3::new(
        f64::from(msg.commander_aim_world[0]),
        f64::from(msg.commander_aim_world[1]),
        f64::from(msg.commander_aim_world[2]),
    );
    let prev_snap = match occ.role {
        SeatRole::DriverMain => v.driver_control.as_ref(),
        SeatRole::GunnerOverride => v.gunner_control.as_ref(),
        SeatRole::RcwsMg => v.rcws_control.as_ref(),
        SeatRole::CommanderSight => None,
    };
    if let Some(prev) = prev_snap
        && prev.player == player
        && msg.seq != 0
        && prev.seq != 0
    {
        let diff = msg.seq.wrapping_sub(prev.seq);
        if diff > 0x8000_0000 {
            return;
        }
    }
    let same_tick_prev = prev_snap.filter(|p| p.player == player && p.received_tick == v.tick_counter);
    let snap = PlayerControlSnapshot {
        player,
        seq: msg.seq,
        received_tick: v.tick_counter.max(1),
        throttle: msg.throttle.clamp(-1.0, 1.0),
        steer: msg.steer.clamp(-1.0, 1.0),
        brake: msg.brake,
        aim_world,
        fire_primary: msg.fire_primary || same_tick_prev.is_some_and(|p| p.fire_primary),
        fire_secondary: msg.fire_secondary || same_tick_prev.is_some_and(|p| p.fire_secondary),
        selected_ammo_slot: msg.selected_ammo_slot,
        headlights_on: msg.headlights_on,
        stabilizer_on: msg.stabilizer_on,
        optic_mode: msg.optic_mode,
        optic_zoom_index: msg.optic_zoom_index,
        repair_requested: msg.repair_requested,
        ess_on: msg.ess_on,
        ir_spotlight_on: msg.ir_spotlight_on,
        hunter_killer_active: msg.hunter_killer_active,
        commander_slew_requested: msg.commander_slew_requested
            || same_tick_prev.is_some_and(|p| p.commander_slew_requested),
        commander_aim_world,
    };
    let gunner_occupied = v.gunner_control.is_some();
    let commander_occupied = spec_opt.is_some_and(|s| {
        v.seats.keys().any(|sid| {
            s.seats
                .iter()
                .any(|sd| sd.id == *sid && sd.role == SeatRole::CommanderSight)
        })
    });
    let controls_main = matches!(occ.role, SeatRole::GunnerOverride)
        || (matches!(occ.role, SeatRole::DriverMain) && !gunner_occupied);
    if matches!(occ.role, SeatRole::DriverMain) {
        v.ess_active = msg.ess_on && has_ess && v.damage.mobility_factors().can_drive;
    }
    if controls_main
        && v.manual_quadrant_target.is_some()
        && v.manual_quadrant_aim_anchor
            .is_some_and(|anchor| anchor.distance_squared(aim_world) > 0.01)
    {
        v.manual_quadrant_target = None;
        v.manual_quadrant_aim_anchor = None;
    }
    if matches!(occ.role, SeatRole::CommanderSight) || (controls_main && !commander_occupied) {
        v.ir_spotlight_on = msg.ir_spotlight_on && has_ir_spotlight;
        let next_hk = msg.hunter_killer_active && has_hunter_killer;
        if next_hk && !v.hunter_killer_active {
            // Latch current world turret azimuth on entering Hunter-Killer mode.
            let world_turret_fwd = v.chassis.rotation()
                * glam::Quat::from_rotation_y(v.turret.yaw_rad)
                * glam::Vec3::NEG_Z;
            let world_yaw = (-world_turret_fwd.x).atan2(-world_turret_fwd.z);
            v.hunter_killer_hold_yaw_world = Some(world_yaw);
            v.hunter_killer_slew_target = None;
        } else if !next_hk {
            v.hunter_killer_hold_yaw_world = None;
            v.hunter_killer_slew_target = None;
        }
        v.hunter_killer_active = next_hk;
        if next_hk && snap.commander_slew_requested {
            v.hunter_killer_slew_target = Some(commander_aim_world);
        }
    }
    match occ.role {
        SeatRole::DriverMain => {
            v.headlights_on = msg.headlights_on;
            if !gunner_occupied {
                if valid_ammo_slot {
                    v.selected_ammo_slot = msg.selected_ammo_slot;
                }
                v.stabilizer_on = msg.stabilizer_on;
                v.optic_mode = msg.optic_mode;
                v.optic_zoom_index = msg.optic_zoom_index;
            }
            v.driver_control = Some(snap);
        }
        SeatRole::GunnerOverride => {
            if valid_ammo_slot {
                v.selected_ammo_slot = msg.selected_ammo_slot;
            }
            v.stabilizer_on = msg.stabilizer_on;
            v.optic_mode = msg.optic_mode;
            v.optic_zoom_index = msg.optic_zoom_index;
            v.gunner_control = Some(snap);
        }
        SeatRole::RcwsMg => {
            v.rcws_control = Some(snap);
        }
        SeatRole::CommanderSight => {
            v.optic_mode = msg.optic_mode;
            v.optic_zoom_index = msg.optic_zoom_index;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_seat_action(
    player: Entity,
    msg: &sector0_protocol::messages::SeatActionMsg,
    holding_ew_jammer: bool,
    catalog: &VehicleCatalog,
    index: &VehicleIndex,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
    sessions: &[PlayerSession],
    net_ids: &HashMap<Entity, u32>,
    vehicles: &mut Query<&mut Vehicle>,
    players: &mut VehiclePlayerQuery<'_, '_>,
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let Ok((_, _, player_tf, _, existing_occ, med)) = players.get(player) else {
        return;
    };
    let player_pos = player_tf.translation;
    let player_rot = player_tf.rotation;

    if msg.kind == SeatActionKind::Exit {
        if let Some(occ) = existing_occ {
            let old_veh = occ.vehicle_entity;
            let old_seat = occ.seat_id.clone();
            let mut exit_pos = player_pos;
            if let Ok(mut v) = vehicles.get_mut(old_veh) {
                if let Some(spec) = catalog.get(&v.spec_id) {
                    exit_pos =
                        find_safe_exit_position(spec, &v, &old_seat, view, blocks, tick_broken);
                } else {
                    let pref_sign = if old_seat == "commander_sight" {
                        1.0_f64
                    } else {
                        -1.0_f64
                    };
                    let right = v.chassis.rotation() * glam::Vec3::X;
                    let hull_exit = v.chassis.pos + right.as_dvec3() * (3.0 * pref_sign);
                    exit_pos = DVec3::new(hull_exit.x, v.chassis.pos.y, hull_exit.z);
                }
                v.remove_occupant(player, &old_seat);
                let occ_msg =
                    build_seat_occupancy_msg_from_lookup(&v, |e| net_ids.get(&e).copied());
                broadcast_sector0(
                    packets,
                    sessions.iter().copied(),
                    &ServerMessage::SeatOccupancy(occ_msg),
                );
            }
            // Authoritative one-shot Exit teleport: omit `tp_state.sync(*tf)` so client receives `ClientboundPlayerPosition`.
            if let Ok((_, _, mut tf, _, _, _)) = players.get_mut(player) {
                tf.set_if_neq(tf.with_translation(exit_pos));
            }
            commands
                .entity(player)
                .remove::<(VehicleOccupant, StrategicCameraView)>();
            commands.queue(move |world: &mut bevy_ecs::world::World| {
                if let Ok(mut ent) = world.get_entity_mut(player) {
                    if let Some(mut stance) =
                        ent.get_mut::<crate::weapon_plugin::PlayerStanceServerState>()
                    {
                        stance.reset_on_vehicle_exit();
                    }
                    if let Some(mut gear) = ent.get_mut::<crate::gear_plugin::PlayerGearRuntime>() {
                        gear.backpack_open = false;
                        gear.active_action = None;
                    }
                }
            });
        }
        return;
    }

    if msg.kind == SeatActionKind::Enter && holding_ew_jammer {
        return;
    }

    if med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
        return;
    }

    let Some(&target_veh_entity) = index.0.get(&msg.vehicle_id) else {
        return;
    };

    if msg.kind == SeatActionKind::SwitchSeat {
        match existing_occ {
            Some(occ) if occ.vehicle_entity == target_veh_entity => {
                if occ.seat_id == msg.seat_id {
                    return;
                }
            }
            _ => return,
        }
    } else if let Some(occ) = existing_occ
        && occ.vehicle_entity == target_veh_entity
        && occ.seat_id == msg.seat_id
    {
        return;
    }

    let seat_role;
    let seat_pos_opt;
    {
        let Ok(v) = vehicles.get(target_veh_entity) else {
            return;
        };
        if v.damage.knocked_out {
            return;
        }
        if v.seats.contains_key(&msg.seat_id) {
            return;
        }
        let Some(spec) = catalog.get(&v.spec_id) else {
            return;
        };
        let Some(geo) = catalog.geo(&v.spec_id) else {
            return;
        };
        let Some(seat_def) = spec.seats.iter().find(|s| s.id == msg.seat_id) else {
            return;
        };

        if msg.kind == SeatActionKind::Enter {
            let half = vehicle_hull_half_extents_m(spec);
            let rot = v.chassis.rotation();
            let inv_rot = rot.inverse();
            let player_pos_g = glam::DVec3::new(player_pos.x, player_pos.y, player_pos.z);
            let rel = (player_pos_g - v.chassis.pos).as_vec3();
            let p_local = inv_rot * rel;

            let (obb_min, obb_max, max_reach_m) = if seat_def.parent_bone == "cab" {
                let units_per_meter =
                    if spec.units_per_meter.is_finite() && spec.units_per_meter > 0.0 {
                        spec.units_per_meter
                    } else {
                        16.0
                    };
                let seat_z = seat_def.seat_pos[2] / units_per_meter;
                (
                    glam::Vec3::new(-half.x, 0.0, (seat_z - 1.05).max(-half.z)),
                    glam::Vec3::new(half.x, 2.35, (seat_z + 1.05).min(half.z)),
                    CAB_DOOR_ENTER_REACH_M,
                )
            } else {
                (
                    glam::Vec3::new(-half.x, 0.0, -half.z),
                    glam::Vec3::new(half.x, 2.4, half.z),
                    SEAT_ENTER_OBB_REACH_M,
                )
            };
            let closest_local = p_local.clamp(obb_min, obb_max);
            let surface_dist = f64::from((p_local - closest_local).length());
            if surface_dist > max_reach_m {
                return;
            }

            let yaw_rad = player_rot.yaw().to_radians();
            let pitch_rad = player_rot.pitch().to_radians();
            let look_dir = glam::Vec3::new(
                -yaw_rad.sin() * pitch_rad.cos(),
                -pitch_rad.sin(),
                yaw_rad.cos() * pitch_rad.cos(),
            )
            .normalize_or_zero();

            let eye_world = player_pos_g + glam::DVec3::Y * PLAYER_EYE_HEIGHT_M;
            let eye_local = inv_rot * (eye_world - v.chassis.pos).as_vec3();
            let look_local = (inv_rot * look_dir).normalize_or_zero();
            // Direct crosshair ray-OBB hit (un-inflated, strictly ahead of eye) OR forward-facing
            // cone to nearest OBB point: no blind 360-degree close-range bypass.
            let ray_hits_obb = ray_aabb_hit_dist(eye_local, look_local, obb_min, obb_max, 4.0)
                .is_some_and(|t| t > 1e-3);

            let nearest_obb_local = eye_local.clamp(obb_min, obb_max);
            let nearest_obb_world = v.chassis.pos + (rot * nearest_obb_local).as_dvec3();
            let hull_center_world =
                v.chassis.pos + (rot * glam::Vec3::new(0.0, 1.25, 0.0)).as_dvec3();
            let to_nearest_raw = (nearest_obb_world - eye_world).as_vec3();
            let to_target = if to_nearest_raw.length_squared() > 1e-6 {
                to_nearest_raw.normalize()
            } else {
                (hull_center_world - eye_world)
                    .as_vec3()
                    .normalize_or_zero()
            };
            let look_cone_ok = look_dir.dot(to_target) >= 0.45;
            if !ray_hits_obb && !look_cone_ok {
                return;
            }

            if let (Some(dim_view), Some(blocks_ref)) = (view, blocks) {
                let surface_mid_local = glam::Vec3::new(
                    closest_local.x,
                    closest_local.y.clamp(1.0, 1.6),
                    closest_local.z,
                );
                let surface_mid_world = v.chassis.pos + (rot * surface_mid_local).as_dvec3();
                if !has_clear_los_to_vehicle(
                    dim_view,
                    blocks_ref,
                    tick_broken,
                    eye_world,
                    &[surface_mid_world, hull_center_world],
                ) {
                    return;
                }
            }
        }

        seat_role = seat_def.role;
        seat_pos_opt = seat_world_pos(geo, spec, v, &msg.seat_id);
    }

    if let Some(occ) = existing_occ {
        let old_veh = occ.vehicle_entity;
        let old_seat = occ.seat_id.clone();
        if let Ok(mut old_v) = vehicles.get_mut(old_veh) {
            old_v.remove_occupant(player, &old_seat);
            if old_veh != target_veh_entity {
                let occ_msg =
                    build_seat_occupancy_msg_from_lookup(&old_v, |e| net_ids.get(&e).copied());
                broadcast_sector0(
                    packets,
                    sessions.iter().copied(),
                    &ServerMessage::SeatOccupancy(occ_msg),
                );
            }
        }
    }

    if let Ok(mut v) = vehicles.get_mut(target_veh_entity) {
        v.seats.insert(msg.seat_id.clone(), player);
        assign_seat_control(&mut v, player, seat_role);
        let occ_msg = build_seat_occupancy_msg_from_lookup(&v, |e| net_ids.get(&e).copied());
        broadcast_sector0(
            packets,
            sessions.iter().copied(),
            &ServerMessage::SeatOccupancy(occ_msg),
        );
    }
    // Authoritative one-shot Enter/SwitchSeat teleport: omit `tp_state.sync(*tf)`.
    if let Some(seat_pos) = seat_pos_opt
        && let Ok((_, _, mut tf, _, _, _)) = players.get_mut(player)
    {
        tf.set_if_neq(tf.with_translation(seat_pos));
    }
    commands.entity(player).insert(VehicleOccupant {
        vehicle_entity: target_veh_entity,
        vehicle_id: msg.vehicle_id,
        seat_id: msg.seat_id.clone(),
        role: seat_role,
    });
}

fn collect_ram_swept_blocks(
    spec: &VehicleSpec,
    chassis: &VehicleChassisState,
    view: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: &HashSet<[i32; 3]>,
    dt: f32,
) -> Vec<[i32; 3]> {
    let horiz_speed = chassis.vel.x.hypot(chassis.vel.z) as f32;
    if !horiz_speed.is_finite() || horiz_speed <= 0.75 || !chassis.pos.is_finite() {
        return Vec::new();
    }
    let half = vehicle_hull_half_extents_m(spec);
    let rot = chassis.rotation();
    let inv_rot = rot.inverse();
    let dir = glam::Vec3::new(
        (chassis.vel.x as f32) / horiz_speed,
        0.0,
        (chassis.vel.z as f32) / horiz_speed,
    );
    if !dir.is_finite() || dir.length_squared() < 0.5 {
        return Vec::new();
    }
    let dir_local = inv_rot * dir;
    let lookahead = (horiz_speed * dt * 0.45).clamp(0.10, 0.45);
    // Include the 0.5 m voxel half-extent ONLY along the forward travel direction so blocks break
    // right at glacis nose contact (within `lookahead` of the block face, never 1.5 m ahead in air)
    // while pit-rim walls behind or alongside the hull remain strictly untouched.
    let forward_reach = lookahead + 0.5;
    let x_min = -half.x
        + if dir_local.x < -1e-3 {
            dir_local.x * forward_reach
        } else {
            0.0
        };
    let x_max = half.x
        + if dir_local.x > 1e-3 {
            dir_local.x * forward_reach
        } else {
            0.0
        };
    let z_min = -half.z
        + if dir_local.z < -1e-3 {
            dir_local.z * forward_reach
        } else {
            0.0
        };
    let z_max = half.z
        + if dir_local.z > 1e-3 {
            dir_local.z * forward_reach
        } else {
            0.0
        };

    let max_reach = f64::from(half.x.hypot(half.z)) + f64::from(lookahead) + 0.75;
    let min_bx = (chassis.pos.x - max_reach).floor() as i32;
    let max_bx = (chassis.pos.x + max_reach).floor() as i32;
    let min_bz = (chassis.pos.z - max_reach).floor() as i32;
    let max_bz = (chassis.pos.z + max_reach).floor() as i32;

    let mut candidates: Vec<(f32, f32, i32, [i32; 3])> = Vec::new();
    for x in min_bx..=max_bx {
        for z in min_bz..=max_bz {
            let rel_horiz = glam::Vec3::new(
                x as f32 + 0.5 - chassis.pos.x as f32,
                0.0,
                z as f32 + 0.5 - chassis.pos.z as f32,
            );
            let progress = rel_horiz.dot(dir);
            if progress <= 0.0 {
                continue;
            }
            let local = inv_rot * rel_horiz;
            if local.x < x_min || local.x > x_max || local.z < z_min || local.z > z_max {
                continue;
            }
            let clamped_local = glam::Vec3::new(
                local.x.clamp(-half.x, half.x),
                0.0,
                local.z.clamp(-half.z, half.z),
            );
            let tread_y = chassis.pos.y + f64::from((rot * clamped_local).y);
            // Compare climb clearance against unpitched/elevated ground reference so nose-down pitch
            // never misclassifies a 1-block stone step as a solid wall and zeroes velocity.
            let climb_ref_y = chassis.pos.y.max(tread_y);
            let min_by = (chassis.pos.y.min(tread_y) + 0.25).floor() as i32;
            let max_by = (climb_ref_y + 1.85).floor() as i32;

            for by in min_by..=max_by {
                if !tick_broken.is_empty() && tick_broken.contains(&[x, by, z]) {
                    continue;
                }
                let Ok(state_id) = view.block(BlockPos::new(x, by, z)) else {
                    continue;
                };
                if state_id == BlockStateId::AIR {
                    continue;
                }
                let state = blocks.0.state(state_id);
                let boxes = blocks.0.shape(state.collision_shape);
                if boxes.is_empty() {
                    continue;
                }
                let max_box_y = boxes.iter().fold(0.0_f64, |acc, b| acc.max(f64::from(b.max.y)));
                if max_box_y <= 1e-3 || f64::from(by) + max_box_y <= chassis.pos.y.min(tread_y) + 0.25
                {
                    continue;
                }
                let strength = classify_block_strength(blocks, state_id);
                if strength == BlockStrengthClass::Air {
                    continue;
                }
                let always_rammable = matches!(
                    strength,
                    BlockStrengthClass::Fragile | BlockStrengthClass::WoodFence
                );
                // 1-block climbable terrain bumps/slabs/ramps & flat ground beneath a nose-down drop are
                // handled by suspension; only genuine multi-block walls engage ramming.
                if !always_rammable {
                    let mut col_top_y = f64::from(by) + max_box_y.min(1.0);
                    let mut next_by = by + 1;
                    let mut blocked_above = false;
                    while next_by < by + 4 {
                        let off = block_top_or_water(view, blocks, Some(tick_broken), x, next_by, z);
                        if off <= 0.0 {
                            break;
                        }
                        col_top_y = f64::from(next_by) + f64::from(off);
                        next_by += 1;
                    }
                    if next_by == by + 4
                        && block_top_or_water(view, blocks, Some(tick_broken), x, next_by, z) > 0.0
                    {
                        blocked_above = true;
                    }
                    if !blocked_above && col_top_y <= climb_ref_y + 1.35 {
                        continue;
                    }
                }
                candidates.push((progress, local.x.abs(), by, [x, by, z]));
            }
        }
    }
    candidates.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then_with(|| a.1.total_cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    candidates.into_iter().map(|(_, _, _, pos)| pos).collect()
}

fn is_descendant_bone(geo: &GeoModel, bone_name: &str, ancestor: &str) -> bool {
    let mut cur = Some(bone_name);
    let max_depth = geo.bones.len();
    for _ in 0..max_depth {
        let Some(name) = cur else {
            return false;
        };
        if name == ancestor {
            return true;
        }
        cur = geo.find_bone(name).and_then(|b| b.parent.as_deref());
    }
    false
}

/// Computes the turret envelope `(pivot_m, min_m, max_m)` in right-handed hull-local meters
/// at `turret_yaw = 0`, matching client `VehicleCollisionHelper.buildTurretEnvelopeObb`.
fn compute_turret_envelope_local(
    spec: &VehicleSpec,
    geo: &GeoModel,
) -> Option<(glam::Vec3, glam::Vec3, glam::Vec3)> {
    let inv_u = 1.0 / spec.units_per_meter.max(1.0);
    let yaw_bone = &spec.turret.yaw_bone;
    let pitch_bone = &spec.turret.pitch_bone;
    let pivot_geo = geo.find_bone(yaw_bone)?.pivot;
    let pivot_m = glam::Vec3::new(
        -pivot_geo[0] * inv_u,
        pivot_geo[1] * inv_u,
        pivot_geo[2] * inv_u,
    );

    let mut min_m = glam::Vec3::splat(f32::INFINITY);
    let mut max_m = glam::Vec3::splat(f32::NEG_INFINITY);
    let mut found = false;

    for plate in &spec.armor_plates {
        if plate.parent_bone == *pitch_bone
            || !is_descendant_bone(geo, &plate.parent_bone, yaw_bone)
        {
            continue;
        }
        let Some(bone_mat) = geo.rest_bone_world_transform(&plate.parent_bone) else {
            continue;
        };
        let c = glam::Vec3::from_array(plate.center);
        let he = glam::Vec3::from_array(plate.half_extents);
        let rot = plate.local_rotation_quat();
        for mask in 0..8_u8 {
            let sx = if (mask & 1) == 0 { -he.x } else { he.x };
            let sy = if (mask & 2) == 0 { -he.y } else { he.y };
            let sz = if (mask & 4) == 0 { -he.z } else { he.z };
            let corner_geo = bone_mat.transform_point3(c + rot * glam::Vec3::new(sx, sy, sz));
            let pt_m = glam::Vec3::new(
                -corner_geo.x * inv_u,
                corner_geo.y * inv_u,
                corner_geo.z * inv_u,
            );
            min_m = min_m.min(pt_m);
            max_m = max_m.max(pt_m);
            found = true;
        }
    }

    found.then_some((pivot_m, min_m, max_m))
}

struct TankRamOutcome {
    clang: Option<(u32, glam::DVec3, f32)>,
    track_snaps: [Option<(u32, glam::DVec3)>; 2],
}

fn apply_ram_kinetic_damage(
    v: &mut Vehicle,
    contact_world: glam::DVec3,
    impact_energy: f32,
    closing_speed: f32,
) -> bool {
    if v.damage.knocked_out || impact_energy <= 1.0 {
        return false;
    }
    let inv_rot = v.chassis.rotation().inverse();
    let local_c = inv_rot * (contact_world - v.chassis.pos).as_vec3();
    let track_id = if local_c.x <= 0.0 {
        "left_track"
    } else {
        "right_track"
    };
    let has_tracks = v.damage.modules.iter().any(|m| m.id == "left_track" || m.id == "right_track");
    let side_tire_suffix = if local_c.x <= 0.0 { "l" } else { "r" };
    let mut track_snapped = false;
    let mut hit_one_tire = false;
    for m in &mut v.damage.modules {
        if m.id == track_id && !m.destroyed && m.hp > 0.0 {
            let was_intact = !m.destroyed && m.hp > 0.0;
            m.hp = (m.hp - impact_energy).max(0.0);
            if m.hp <= 0.0 {
                m.destroyed = true;
                if was_intact {
                    track_snapped = true;
                }
            }
        } else if !has_tracks
            && !hit_one_tire
            && m.kind == ModuleKind::WheelTire
            && m.id.ends_with(side_tire_suffix)
            && !m.destroyed
            && m.hp > 0.0
        {
            hit_one_tire = true;
            m.hp = (m.hp - impact_energy).max(0.0);
            if m.hp <= 0.0 {
                m.destroyed = true;
            }
        } else if matches!(m.kind, ModuleKind::Transmission | ModuleKind::Engine)
            && m.id != "left_track"
            && m.id != "right_track"
            && !m.destroyed
            && m.hp > 0.0
        {
            let drivetrain_dmg = impact_energy * 0.30;
            m.hp = (m.hp - drivetrain_dmg).max(0.0);
            if m.hp <= 0.0 {
                m.destroyed = true;
            }
        } else if closing_speed >= 10.0 && m.kind.is_crew() && !m.destroyed && m.hp > 0.0 {
            let shock = ((closing_speed - 9.0) * 4.5).clamp(4.0, 28.0);
            m.hp = (m.hp - shock).max(1.0);
        }
    }
    track_snapped
}

/// War Thunder-style tank-vs-tank ramming & shoving:
/// - Smooth capped Baumgarte separation (`<= 0.28 m/tick`) to eliminate jitter/teleport spikes
/// - Heavy-steel inelastic impulse (`e = 0.08`) + tangential scraping friction + yaw spin
/// - Sustained throttle bulldozing shove so heavy tanks push wrecks and lighter vehicles smoothly
/// - High-speed (`>= 5.0 m/s`) mass-weighted ram damage to tracks/transmission/crew + hull rock
fn resolve_tank_pair_obb_collision(
    a: &mut Vehicle,
    spec_a: &VehicleSpec,
    b: &mut Vehicle,
    spec_b: &VehicleSpec,
    view: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: &HashSet<[i32; 3]>,
    dt: f32,
) -> Option<TankRamOutcome> {
    let half_a = vehicle_hull_half_extents_m(spec_a);
    let half_b = vehicle_hull_half_extents_m(spec_b);

    let max_r = f64::from(half_a.x + half_a.z + half_b.x + half_b.z);
    let dx_bp = b.chassis.pos.x - a.chassis.pos.x;
    let dz_bp = b.chassis.pos.z - a.chassis.pos.z;
    if dx_bp * dx_bp + dz_bp * dz_bp > max_r * max_r {
        return None;
    }

    let a_min_y = a.chassis.pos.y;
    let a_max_y = a.chassis.pos.y + f64::from(half_a.y.max(half_a.x) * 2.0);
    let b_min_y = b.chassis.pos.y;
    let b_max_y = b.chassis.pos.y + f64::from(half_b.y.max(half_b.x) * 2.0);
    if a_max_y <= b_min_y || b_max_y <= a_min_y {
        return None;
    }

    let rot_a = a.chassis.rotation();
    let rot_b = b.chassis.rotation();
    let horiz_axis = |v: glam::Vec3| glam::Vec2::new(v.x, v.z).normalize_or_zero();
    let extract_axes = |rot: glam::Quat, half: glam::Vec3| -> Option<(glam::Vec2, glam::Vec2, f32, f32)> {
        let mut ax_r = horiz_axis(rot * glam::Vec3::X);
        let mut ext_r = half.x;
        if ax_r.length_squared() < 0.5 {
            // Overturned vehicle (~90° roll): hull roof-up axis becomes its horizontal width.
            ax_r = horiz_axis(rot * glam::Vec3::Y);
            ext_r = half.y;
        }
        let mut ax_f = horiz_axis(rot * glam::Vec3::NEG_Z);
        let mut ext_f = half.z;
        if ax_f.length_squared() < 0.5 {
            ax_f = glam::Vec2::new(-ax_r.y, ax_r.x);
            ext_f = half.y;
        }
        (ax_r.length_squared() >= 0.5 && ax_f.length_squared() >= 0.5)
            .then_some((ax_r, ax_f, ext_r, ext_f))
    };
    let (a_r, a_f, a_hx, a_hz) = extract_axes(rot_a, half_a)?;
    let (b_r, b_f, b_hx, b_hz) = extract_axes(rot_b, half_b)?;

    let c_a = glam::Vec2::new(a.chassis.pos.x as f32, a.chassis.pos.z as f32);
    let c_b = glam::Vec2::new(b.chassis.pos.x as f32, b.chassis.pos.z as f32);
    let delta = c_b - c_a;

    let axes = [a_r, a_f, b_r, b_f];
    let mut min_overlap = f32::INFINITY;
    let mut best_axis = glam::Vec2::X;
    for axis in axes {
        let proj_a = a_hx * a_r.dot(axis).abs() + a_hz * a_f.dot(axis).abs();
        let proj_b = b_hx * b_r.dot(axis).abs() + b_hz * b_f.dot(axis).abs();
        let d = delta.dot(axis);
        let overlap = proj_a + proj_b - d.abs();
        if overlap <= 0.0 {
            return None;
        }
        if overlap < min_overlap {
            min_overlap = overlap;
            best_axis = if d < 0.0 { -axis } else { axis };
        }
    }

    let mass_a = spec_a.mobility.mass_tons.max(1.0);
    let mass_b = spec_b.mobility.mass_tons.max(1.0);
    let inv_ma = 1.0 / mass_a;
    let inv_mb = 1.0 / mass_b;
    let inv_sum = inv_ma + inv_mb;

    let n = glam::Vec3::new(best_axis.x, 0.0, best_axis.y);
    const SLOP: f32 = 0.015;
    let sep = ((min_overlap - SLOP).max(0.0) * 0.72).min(0.28);
    if sep > 0.0 {
        let pos_safe = |p: glam::DVec3| -> bool {
            is_pos_chunk_loaded(view, p)
                && !is_block_solid(
                    view,
                    blocks,
                    Some(tick_broken),
                    p.x.floor() as i32,
                    (p.y + 0.85).floor() as i32,
                    p.z.floor() as i32,
                )
        };
        let next_a = a.chassis.pos - n.as_dvec3() * f64::from(sep * (inv_ma / inv_sum));
        let next_b = b.chassis.pos + n.as_dvec3() * f64::from(sep * (inv_mb / inv_sum));
        let a_ok = pos_safe(next_a);
        let b_ok = pos_safe(next_b);
        if a_ok && b_ok {
            a.chassis.pos = next_a;
            b.chassis.pos = next_b;
        } else if a_ok {
            let full_a = a.chassis.pos - n.as_dvec3() * f64::from(sep);
            if pos_safe(full_a) {
                a.chassis.pos = full_a;
            }
        } else if b_ok {
            let full_b = b.chassis.pos + n.as_dvec3() * f64::from(sep);
            if pos_safe(full_b) {
                b.chassis.pos = full_b;
            }
        }
    }

    let clamp_to_obb =
        |pt: glam::Vec2, c: glam::Vec2, ax_r: glam::Vec2, ax_f: glam::Vec2, hw: f32, hl: f32| {
            let rel = pt - c;
            let lr = rel.dot(ax_r).clamp(-hw, hw);
            let lf = rel.dot(ax_f).clamp(-hl, hl);
            c + ax_r * lr + ax_f * lf
        };
    let q_a = clamp_to_obb(c_b, c_a, a_r, a_f, a_hx, a_hz);
    let q_b = clamp_to_obb(c_a, c_b, b_r, b_f, b_hx, b_hz);
    let contact = (q_a + q_b) * 0.5;
    let contact_world = glam::DVec3::new(
        f64::from(contact.x),
        (a.chassis.pos.y + b.chassis.pos.y) * 0.5 + 1.0,
        f64::from(contact.y),
    );
    let r_a = glam::Vec3::new(contact.x - c_a.x, 0.0, contact.y - c_a.y);
    let r_b = glam::Vec3::new(contact.x - c_b.x, 0.0, contact.y - c_b.y);

    let i_yy_a = ((mass_a / 12.0) * (4.0 * a_hx * a_hx + 4.0 * a_hz * a_hz)).max(1.0);
    let i_yy_b = ((mass_b / 12.0) * (4.0 * b_hx * b_hx + 4.0 * b_hz * b_hz)).max(1.0);

    let v_a =
        a.chassis.vel.as_vec3() + glam::Vec3::new(0.0, a.chassis.angular_vel.y, 0.0).cross(r_a);
    let v_b =
        b.chassis.vel.as_vec3() + glam::Vec3::new(0.0, b.chassis.angular_vel.y, 0.0).cross(r_b);
    let rel_v = v_b - v_a;
    let v_n = rel_v.dot(n);
    let closing_speed = (-v_n).max(0.0);

    if v_n < 0.0 {
        const RESTITUTION: f32 = 0.08;
        let ra_xn_y = r_a.cross(n).y;
        let rb_xn_y = r_b.cross(n).y;
        let denom = inv_ma + inv_mb + (ra_xn_y * ra_xn_y) / i_yy_a + (rb_xn_y * rb_xn_y) / i_yy_b;
        if denom > 1e-6 {
            let j_n = -(1.0 + RESTITUTION) * v_n / denom;
            a.chassis.vel -= n.as_dvec3() * f64::from(j_n * inv_ma);
            b.chassis.vel += n.as_dvec3() * f64::from(j_n * inv_mb);
            a.chassis.angular_vel.y =
                (a.chassis.angular_vel.y - (ra_xn_y * j_n) / i_yy_a).clamp(-1.8, 1.8);
            b.chassis.angular_vel.y =
                (b.chassis.angular_vel.y + (rb_xn_y * j_n) / i_yy_b).clamp(-1.8, 1.8);

            // Tangential steel-on-steel scraping friction resists sideways sliding cleanly.
            let t_vec = glam::Vec3::new(-n.z, 0.0, n.x);
            let v_t = rel_v.dot(t_vec);
            let ra_xt_y = r_a.cross(t_vec).y;
            let rb_xt_y = r_b.cross(t_vec).y;
            let denom_t =
                inv_ma + inv_mb + (ra_xt_y * ra_xt_y) / i_yy_a + (rb_xt_y * rb_xt_y) / i_yy_b;
            if denom_t > 1e-6 {
                let j_t = (-v_t / denom_t).clamp(-0.32 * j_n, 0.32 * j_n);
                a.chassis.vel -= t_vec.as_dvec3() * f64::from(j_t * inv_ma);
                b.chassis.vel += t_vec.as_dvec3() * f64::from(j_t * inv_mb);
                a.chassis.angular_vel.y =
                    (a.chassis.angular_vel.y - (ra_xt_y * j_t) / i_yy_a).clamp(-1.8, 1.8);
                b.chassis.angular_vel.y =
                    (b.chassis.angular_vel.y + (rb_xt_y * j_t) / i_yy_b).clamp(-1.8, 1.8);
            }
        }
    }

    // Sustained War Thunder bulldozing: only mobile, unbraked, track-intact vehicles push.
    let can_bulldoze = |v: &Vehicle| -> f32 {
        let mob = v.damage.mobility_factors();
        let left_ok = !v
            .damage
            .find_module("left_track")
            .is_some_and(|m| m.destroyed || m.hp <= 0.0);
        let right_ok = !v
            .damage
            .find_module("right_track")
            .is_some_and(|m| m.destroyed || m.hp <= 0.0);
        if v.damage.knocked_out
            || v.repair_active
            || v.pod_reload_active
            || v.deploy.phase != DeployPhase::Mobile
            || !mob.can_drive
            || !left_ok
            || !right_ok
        {
            return 0.0;
        }
        v.driver_control
            .as_ref()
            .filter(|c| !c.brake)
            .map_or(0.0, |c| c.throttle)
            * mob.engine_power_mult
    };
    let thr_a = can_bulldoze(a);
    let thr_b = can_bulldoze(b);
    let drive_a_along_n = (thr_a * a_f.dot(best_axis)).max(0.0);
    let drive_b_along_n = (thr_b * b_f.dot(-best_axis)).max(0.0);
    let net_push = drive_a_along_n * (spec_a.mobility.engine_power_hp.max(200.0) / 1500.0)
        - drive_b_along_n * (spec_b.mobility.engine_power_hp.max(200.0) / 1500.0);
    if net_push.abs() > 0.12 {
        let shove_accel = (net_push * 4.8).clamp(-5.0, 5.0);
        let dv = shove_accel * dt;
        // Pusher advances at reduced bulldoze speed while target yields proportionally to mass.
        let total_m = mass_a + mass_b;
        let clamp_horiz = |vel: &mut glam::DVec3, max_spd: f64| {
            let h = vel.x.hypot(vel.z);
            if h > max_spd && h > 1e-6 {
                let s = max_spd / h;
                vel.x *= s;
                vel.z *= s;
            }
        };
        let cap_spd = f64::from(
            spec_a
                .mobility
                .max_forward_speed_mps
                .max(spec_b.mobility.max_forward_speed_mps)
                .max(6.0),
        );
        if net_push > 0.0 {
            let dv_a = dv * (mass_a / total_m) * 0.55;
            let dv_b = dv * (mass_a / total_m);
            a.chassis.vel += n.as_dvec3() * f64::from(dv_a);
            b.chassis.vel += n.as_dvec3() * f64::from(dv_b);
        } else {
            let dv_a2 = dv * (mass_b / total_m);
            let dv_b2 = dv * (mass_b / total_m) * 0.55;
            a.chassis.vel += n.as_dvec3() * f64::from(dv_a2);
            b.chassis.vel += n.as_dvec3() * f64::from(dv_b2);
        }
        clamp_horiz(&mut a.chassis.vel, cap_spd);
        clamp_horiz(&mut b.chassis.vel, cap_spd);
    }

    let mut out = TankRamOutcome {
        clang: None,
        track_snaps: [None, None],
    };
    if closing_speed >= 1.4 && (a.ram_impact_cooldown_s <= 0.0 || b.ram_impact_cooldown_s <= 0.0) {
        // Subtle heavy-steel suspension rock along the collision axis.
        let rock_a = (closing_speed * 0.022 * (mass_b / (mass_a + mass_b))).min(0.22);
        let rock_b = (closing_speed * 0.022 * (mass_a / (mass_a + mass_b))).min(0.22);
        let n_loc_a = rot_a.inverse() * n;
        let n_loc_b = rot_b.inverse() * (-n);
        a.chassis.angular_vel.x = (a.chassis.angular_vel.x + n_loc_a.z * rock_a).clamp(-0.6, 0.6);
        a.chassis.angular_vel.z = (a.chassis.angular_vel.z - n_loc_a.x * rock_a).clamp(-0.6, 0.6);
        b.chassis.angular_vel.x = (b.chassis.angular_vel.x + n_loc_b.z * rock_b).clamp(-0.6, 0.6);
        b.chassis.angular_vel.z = (b.chassis.angular_vel.z - n_loc_b.x * rock_b).clamp(-0.6, 0.6);

        let intensity = (closing_speed / 8.0).clamp(0.35, 1.0);
        out.clang = Some((a.id, contact_world, intensity));
        a.ram_impact_cooldown_s = 0.55;
        b.ram_impact_cooldown_s = 0.55;

        // High-speed kinetic ramming damage (>= 5.0 m/s): heavier tank inflicts heavier track/drivetrain shock.
        if closing_speed >= 5.0 {
            let total_m = mass_a + mass_b;
            let excess = closing_speed - 4.0;
            let dmg_to_b = (mass_a / total_m) * excess * 18.0;
            let dmg_to_a = (mass_b / total_m) * excess * 18.0;
            if apply_ram_kinetic_damage(a, contact_world, dmg_to_a, closing_speed) {
                out.track_snaps[0] = Some((a.id, contact_world));
            }
            if apply_ram_kinetic_damage(b, contact_world, dmg_to_b, closing_speed) {
                out.track_snaps[1] = Some((b.id, contact_world));
            }
        }
    }
    Some(out)
}

struct VehicleCollisionSnapshot {
    pos: glam::DVec3,
    rot: glam::Quat,
    vel: glam::Vec3,
    angular_vel: glam::Vec3,
    half: glam::Vec3,
    left_track: TrackBand,
    right_track: TrackBand,
    turret_yaw_rad: f32,
    turret_detached: bool,
    turret_envelope: Option<(glam::Vec3, glam::Vec3, glam::Vec3)>,
    barrel: Option<BarrelSweepSegment>,
    detached_turret: Option<DetachedTurretState>,
}

#[derive(SystemParam)]
pub struct VehicleStepAux<'w> {
    journal: ResMut<'w, SectorRestoreJournalRes>,
    tick_broken: ResMut<'w, TickBrokenBlocks>,
    next_ids: ResMut<'w, NextIds>,
    smoke_clouds: ResMut<'w, SmokeClouds>,
    pending_backblasts: Option<ResMut<'w, PendingBackblasts>>,
    supply_zones: Option<Res<'w, SupplyZones>>,
    blast_waves: MessageWriter<'w, BlastWaveNotification>,
    door_integrity: Option<ResMut<'w, crate::interact_plugin::DoorIntegrityMap>>,
    map_atlas: Option<ResMut<'w, MapSurfaceAtlas>>,
    uavs: Option<Res<'w, UavRegistry>>,
}

#[allow(clippy::too_many_arguments)]
fn apply_vehicle_ram_effects(
    v: &mut Vehicle,
    spec: &VehicleSpec,
    half: glam::Vec3,
    rot: glam::Quat,
    ram_horiz_speed: f32,
    ram_dir: glam::Vec3,
    swept: &[[i32; 3]],
    outcome: &VehicleRamOutcome,
    voxel_caches: &mut StepVoxelCaches,
    step_aux: &mut VehicleStepAux<'_>,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    crew_sessions: &[PlayerSession],
    peer_positions: &[(PlayerSession, DVec3)],
) {
    if !outcome.broken_blocks.is_empty() {
        voxel_caches.invalidate();
        let mut dirty_bounds: Option<(i32, i32, i32, i32)> = None;
        let max_sq = RAM_LEVEL_EVENT_RANGE_M * RAM_LEVEL_EVENT_RANGE_M;
        for (idx, &(pos, old_state, _)) in outcome.broken_blocks.iter().enumerate() {
            let bpos = BlockPos::new(pos[0], pos[1], pos[2]);
            if let Some(integrity) = step_aux.door_integrity.as_deref_mut() {
                integrity.0.remove(&bpos);
                integrity
                    .0
                    .remove(&BlockPos::new(pos[0], pos[1].saturating_sub(1), pos[2]));
            }
            dirty_bounds = Some(match dirty_bounds {
                Some((lo_x, lo_z, hi_x, hi_z)) => (
                    lo_x.min(pos[0]),
                    lo_z.min(pos[2]),
                    hi_x.max(pos[0]),
                    hi_z.max(pos[2]),
                ),
                None => (pos[0], pos[2], pos[0], pos[2]),
            });
            if idx < MAX_RAM_LEVEL_EVENTS_PER_TICK && old_state != BlockStateId::AIR {
                let cx = f64::from(bpos.x) + 0.5;
                let cy = f64::from(bpos.y) + 0.5;
                let cz = f64::from(bpos.z) + 0.5;
                for &(session, p) in peer_positions {
                    let dx = p.x - cx;
                    let dy = p.y - cy;
                    let dz = p.z - cz;
                    if p.is_finite() && dx * dx + dy * dy + dz * dz <= max_sq {
                        packets.write(to(
                            session,
                            PacketPayload::LevelEvent(ClientboundLevelEvent {
                                effect: LEVEL_EVENT_BLOCK_BREAK,
                                pos: bpos,
                                effect_data: i32::from(old_state.number()),
                                global: false,
                            }),
                        ));
                    }
                }
            }
        }
        if let (Some(atlas), Some((lo_x, lo_z, hi_x, hi_z))) =
            (step_aux.map_atlas.as_deref_mut(), dirty_bounds)
        {
            atlas.mark_dirty_rect(lo_x, lo_z, hi_x, hi_z);
        }
    }

    let loss = outcome.speed_loss_mps;
    let mut applied_glancing = false;
    if loss > 0.0 {
        // Glancing side-skirt graze on an unbreakable wall slides along the wall instead of dead-stopping.
        if outcome.broken_blocks.is_empty()
            && loss >= ram_horiz_speed - 0.05
            && let Some(&blk) = swept.first()
        {
            let to_blk = glam::Vec3::new(
                blk[0] as f32 + 0.5 - v.chassis.pos.x as f32,
                0.0,
                blk[2] as f32 + 0.5 - v.chassis.pos.z as f32,
            );
            let loc = rot.inverse() * to_blk;
            if (loc.x.abs() / half.x.max(0.5)) > (loc.z.abs() / half.z.max(1.0)) {
                let side_n = (rot * glam::Vec3::new(loc.x.signum(), 0.0, 0.0))
                    .with_y(0.0)
                    .normalize_or_zero();
                let into = ram_dir.dot(side_n);
                if side_n.length_squared() > 0.5 && into > 0.0 && into < 0.55 {
                    let vn = v.chassis.vel.x * f64::from(side_n.x)
                        + v.chassis.vel.z * f64::from(side_n.z);
                    if vn > 0.0 {
                        v.chassis.vel.x -= f64::from(side_n.x) * vn;
                        v.chassis.vel.z -= f64::from(side_n.z) * vn;
                    }
                    v.chassis.vel.x *= 0.85;
                    v.chassis.vel.z *= 0.85;
                    applied_glancing = true;
                }
            }
        }
        if !applied_glancing {
            let keep = ((ram_horiz_speed - loss).max(0.0) / ram_horiz_speed) as f64;
            v.chassis.vel.x *= keep;
            v.chassis.vel.z *= keep;
        }
    }

    let trigger_heavy_feedback = outcome.structural_broken > 0
        || (outcome.hit_hard_obstacle && !applied_glancing && ram_horiz_speed >= 2.2);
    if trigger_heavy_feedback && v.ram_impact_cooldown_s <= 0.0 {
        let contact_world = if !outcome.broken_blocks.is_empty() {
            let mut sum = glam::DVec3::ZERO;
            for &(pos, _, _) in &outcome.broken_blocks {
                sum += glam::DVec3::new(
                    f64::from(pos[0]) + 0.5,
                    f64::from(pos[1]) + 0.5,
                    f64::from(pos[2]) + 0.5,
                );
            }
            sum / (outcome.broken_blocks.len() as f64)
        } else if let Some(&blk) = swept.first() {
            glam::DVec3::new(
                f64::from(blk[0]) + 0.5,
                f64::from(blk[1]) + 0.5,
                f64::from(blk[2]) + 0.5,
            )
        } else {
            v.chassis.pos + (rot * glam::Vec3::new(0.0, 0.75, -half.z)).as_dvec3()
        };

        let heaviest_broken = outcome
            .broken_blocks
            .iter()
            .map(|&(_, _, s)| s)
            .max()
            .unwrap_or(BlockStrengthClass::Air);
        let ram_intensity = if outcome.hit_hard_obstacle && outcome.broken_blocks.is_empty() {
            (ram_horiz_speed / 8.0).clamp(0.45, 1.0)
        } else {
            match heaviest_broken {
                BlockStrengthClass::ReinforcedConcrete => {
                    (0.65 + ram_horiz_speed * 0.03).clamp(0.65, 1.0)
                }
                BlockStrengthClass::BrickWall => (0.45 + ram_horiz_speed * 0.03).clamp(0.45, 0.90),
                _ => (0.30 + ram_horiz_speed * 0.025).clamp(0.30, 0.65),
            }
        };

        broadcast_sector0(
            packets,
            sessions.iter().copied(),
            &ServerMessage::VehicleCue(VehicleCueMsg {
                vehicle_id: v.id,
                kind: VehicleCueKind::BarrelBlockThud,
                pos: contact_world.to_array(),
                intensity: ram_intensity,
            }),
        );
        let shake_intensity = (ram_intensity * 0.85).clamp(0.25, 0.95);
        for &cs in crew_sessions {
            send_sector0_to_player(
                packets,
                cs,
                &ServerMessage::VehicleCue(VehicleCueMsg {
                    vehicle_id: v.id,
                    kind: VehicleCueKind::ConcussionNonPen,
                    pos: contact_world.to_array(),
                    intensity: shake_intensity,
                }),
            );
        }
        if ram_dir.length_squared() > 0.5 {
            // Apply subtle below-CG nose-dip impulse via `apply_recoil_impulse` while preserving
            // horizontal post-ram speed on hard wall stops so the tank never rebounds backward.
            let dir_local = rot.inverse() * ram_dir;
            let z_sign = if dir_local.z > 0.05 { 1.0 } else { -1.0 };
            let dip_point =
                v.chassis.pos + (rot * glam::Vec3::new(0.0, 0.30, z_sign * half.z * 0.85)).as_dvec3();
            let dip_impulse = (spec.mobility.mass_tons * 0.30 * ram_intensity).clamp(5.0, 26.0);
            let saved_vel = v.chassis.vel;
            apply_recoil_impulse(&mut v.chassis, spec, dip_point, ram_dir, dip_impulse);
            if outcome.hit_hard_obstacle && outcome.broken_blocks.is_empty() {
                v.chassis.vel.x = saved_vel.x;
                v.chassis.vel.z = saved_vel.z;
            }
        }
        v.ram_impact_cooldown_s = 0.25;
    }
}

/// Advances rocket-pod resupply: manual `O` reload (`PodSwap` or `PerTube`) AND
/// automatic timed replenishment (`5.0 s` after last shot when slow `< 1.0 m/s`),
/// returning `true` when the launcher reaches full capacity.
fn tick_pod_reload(
    v: &mut Vehicle,
    spec: &VehicleSpec,
    horiz_speed: f32,
    supply_zones: Option<&SupplyZones>,
    dt: f32,
) -> bool {
    sync_rocket_tube_mask(v, spec);
    let Some(pod_reload) = spec
        .indirect_fire
        .as_ref()
        .and_then(|i| i.pod_reload.as_ref())
    else {
        v.pod_reload_active = false;
        v.pod_reload_progress = 0.0;
        v.pod_tube_timer_s = 0.0;
        v.passive_reload_accum_s = 0.0;
        return false;
    };

    if v.pod_reload_active {
        let in_supply = supply_zones.is_some_and(|sz| {
            is_near_supply_zone(v.chassis.pos, &sz.0, pod_reload.supply_radius_m)
        });
        if v.damage.knocked_out
            || v.damage.is_rocket_pod_disabled(spec)
            || horiz_speed > 0.5
            || !in_supply
        {
            v.pod_reload_active = false;
            v.pod_reload_progress = 0.0;
            v.pod_tube_timer_s = 0.0;
            v.passive_reload_accum_s = 0.0;
            return false;
        }
        let (cur, cap) = rocket_pod_ammo_totals(v);
        if cap == 0 || cur >= cap {
            v.pod_reload_active = false;
            v.pod_reload_progress = 0.0;
            v.pod_tube_timer_s = 0.0;
            v.passive_reload_accum_s = 0.0;
            v.rocket_fire_seq = 0;
            v.rocket_tube_mask = initial_rocket_tube_mask(spec, cap);
            return true;
        }
        match pod_reload.reload_mode {
            PodReloadMode::PodSwap => {
                let dur = pod_reload.pod_reload_s.max(0.1);
                v.pod_reload_progress = (v.pod_reload_progress + dt / dur).min(1.0);
                if v.pod_reload_progress >= 1.0 - 1e-5 {
                    let _ = add_rocket_pod_ammo(v, cap.saturating_sub(cur));
                    let new_cur = rocket_pod_ammo_totals(v).0;
                    v.rocket_tube_mask = initial_rocket_tube_mask(spec, new_cur);
                    v.pod_reload_active = false;
                    v.pod_reload_progress = 0.0;
                    v.pod_tube_timer_s = 0.0;
                    v.passive_reload_accum_s = 0.0;
                    v.rocket_fire_seq = 0;
                    return true;
                }
            }
            PodReloadMode::PerTube => {
                let tube_s = pod_reload.pod_reload_s.max(0.1);
                v.pod_tube_timer_s += dt;
                while v.pod_tube_timer_s + 1e-5 >= tube_s {
                    v.pod_tube_timer_s = (v.pod_tube_timer_s - tube_s).max(0.0);
                    if refill_one_rocket_tube(v, spec) == 0 {
                        break;
                    }
                }
                let (new_cur, new_cap) = rocket_pod_ammo_totals(v);
                v.pod_reload_progress = if new_cap > 0 {
                    (f32::from(new_cur) / f32::from(new_cap)).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                if new_cur >= new_cap {
                    v.pod_reload_active = false;
                    v.pod_reload_progress = 0.0;
                    v.pod_tube_timer_s = 0.0;
                    v.passive_reload_accum_s = 0.0;
                    v.rocket_fire_seq = 0;
                    return true;
                }
            }
        }
        return false;
    }

    // Automatic timed replenishment (does not lock movement or block firing).
    if primary_rocket_pod_grid(spec).is_none() {
        return false;
    }
    let (cur, cap) = rocket_pod_ammo_totals(v);
    if v.damage.knocked_out
        || v.damage.is_rocket_pod_disabled(spec)
        || cap == 0
        || cur >= cap
        || horiz_speed >= PASSIVE_POD_RELOAD_MAX_SPEED_MPS
        || v.active_indirect_order.is_some()
    {
        v.passive_reload_accum_s = 0.0;
        v.pod_reload_progress = 0.0;
        return false;
    }

    let now_s = (v.tick_counter as f32) * FIXED_TICK_DT_S;
    if !v.last_fire_s.is_finite() || v.last_fire_s > now_s {
        v.last_fire_s = now_s;
    }
    if (now_s - v.last_fire_s) + 1e-4 < PASSIVE_POD_RELOAD_IDLE_S {
        v.passive_reload_accum_s = 0.0;
        v.pod_reload_progress = 0.0;
        return false;
    }

    let near_supply = supply_zones
        .is_some_and(|sz| is_near_supply_zone(v.chassis.pos, &sz.0, PASSIVE_POD_SUPPLY_RADIUS_M));
    let per_rocket_s = match pod_reload.reload_mode {
        PodReloadMode::PerTube => {
            let supply_rate = pod_reload.pod_reload_s.max(0.5);
            if near_supply {
                supply_rate
            } else {
                (supply_rate * 5.0).max(4.0)
            }
        }
        PodReloadMode::PodSwap => {
            if near_supply {
                4.0
            } else {
                12.0
            }
        }
    };

    v.passive_reload_accum_s += dt;
    while v.passive_reload_accum_s + 1e-5 >= per_rocket_s {
        v.passive_reload_accum_s = (v.passive_reload_accum_s - per_rocket_s).max(0.0);
        if refill_one_rocket_tube(v, spec) == 0 {
            break;
        }
    }
    let (new_cur, new_cap) = rocket_pod_ammo_totals(v);
    if new_cur >= new_cap {
        v.passive_reload_accum_s = 0.0;
        v.pod_reload_progress = 0.0;
        v.rocket_fire_seq = 0;
        true
    } else {
        v.pod_reload_progress = (v.passive_reload_accum_s / per_rocket_s).clamp(0.0, 1.0);
        false
    }
}

fn max_smoke_charges(spec: &VehicleSpec) -> u8 {
    spec.smoke_launchers
        .iter()
        .map(|s| s.charges)
        .fold(0_u8, u8::saturating_add)
}

fn vehicle_needs_general_resupply(v: &Vehicle, spec: &VehicleSpec) -> bool {
    let needs_cannon_ammo = v.damage.modules.iter().any(|m| {
        m.kind == ModuleKind::AmmoRack
            && !m.destroyed
            && m.hp > 0.0
            && m.current_ammo < m.ammo_capacity
    });
    let needs_mg_ammo = spec.weapons.iter().enumerate().any(|(i, w)| {
        !w.role.is_primary()
            && ((w.reserve_ammo > 0
                && v.mg_reserve_ammo.get(i).copied().unwrap_or(0) < w.reserve_ammo)
                || (w.mag_capacity > 0
                    && v.mg_mag_ammo.get(i).copied().unwrap_or(0) < w.mag_capacity))
    });
    let needs_smoke = v.smoke_charges < max_smoke_charges(spec);
    let needs_fpe = v.damage.fpe_charges < DEFAULT_MAX_FPE_CHARGES;
    let needs_era = spec.armor_plates.iter().any(|plate| {
        plate.material == ArmorMaterial::Era
            && plate.era_charges > 0
            && v.damage.era_charges(&plate.id) < plate.era_charges
    });
    needs_cannon_ammo || needs_mg_ammo || needs_smoke || needs_fpe || needs_era
}

fn refill_one_cannon_ammo_round(v: &mut Vehicle, spec: &VehicleSpec) -> bool {
    let target_idx = v
        .damage
        .modules
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            m.kind == ModuleKind::AmmoRack
                && !m.destroyed
                && m.hp > 0.0
                && m.current_ammo < m.ammo_capacity
        })
        .min_by_key(|(idx, m)| (u8::from(!m.is_ready_rack), u8::from(!m.blowout_panel), *idx))
        .map(|(idx, _)| idx);
    let Some(idx) = target_idx else {
        return false;
    };
    let Some(rack) = v.damage.modules.get_mut(idx) else {
        return false;
    };
    rack.current_ammo = rack.current_ammo.saturating_add(1);
    if rack.blowout_panel {
        v.damage.bustle_ammo_count = v.damage.bustle_ammo_count.saturating_add(1);
    } else {
        v.damage.hull_ammo_count = v.damage.hull_ammo_count.saturating_add(1);
    }

    if !v.per_slot_ammo.is_empty() {
        let total_cap: u16 = v
            .damage
            .modules
            .iter()
            .filter(|m| m.kind == ModuleKind::AmmoRack)
            .fold(0_u16, |acc, m| acc.saturating_add(m.ammo_capacity));
        let target_slots = compute_initial_per_slot_ammo(spec, total_cap);
        let slot_idx = target_slots
            .iter()
            .enumerate()
            .filter_map(|(i, &cap_i)| {
                let cur = v.per_slot_ammo.get(i).copied().unwrap_or(0);
                (cur < cap_i).then_some((i, cap_i - cur))
            })
            .max_by_key(|&(i, deficit)| {
                (deficit, usize::from(i == usize::from(v.selected_ammo_slot)))
            })
            .map(|(i, _)| i)
            .unwrap_or_else(|| {
                let sel = usize::from(v.selected_ammo_slot);
                if sel < v.per_slot_ammo.len() { sel } else { 0 }
            });
        if let Some(slot) = v.per_slot_ammo.get_mut(slot_idx) {
            *slot = slot.saturating_add(1);
        }
    }
    true
}

/// Gradually resupplies MBTs, SPGs, and IFVs parked inside a `SupplyZones` pad:
/// main cannon ammo racks, coax/HMG belts, smoke dischargers, FPE charges, and depleted ERA plates.
/// Returns `(replenished_any, reached_full)`.
fn tick_supply_zone_resupply(
    v: &mut Vehicle,
    spec: &VehicleSpec,
    horiz_speed: f32,
    supply_zones: Option<&SupplyZones>,
    dt: f32,
) -> (bool, bool) {
    let in_supply = supply_zones.is_some_and(|sz| {
        is_near_supply_zone(v.chassis.pos, &sz.0, SUPPLY_ZONE_RESUPPLY_RADIUS_M)
    });
    if !in_supply
        || v.damage.knocked_out
        || v.damage.fuel_fire_active
        || horiz_speed >= PASSIVE_POD_RELOAD_MAX_SPEED_MPS
        || !vehicle_needs_general_resupply(v, spec)
    {
        v.supply_resupply_accum_s = 0.0;
        return (false, false);
    }

    v.supply_resupply_accum_s += dt;
    let mut replenished_any = false;
    while v.supply_resupply_accum_s + 1e-5 >= SUPPLY_RESUPPLY_INTERVAL_S {
        v.supply_resupply_accum_s = (v.supply_resupply_accum_s - SUPPLY_RESUPPLY_INTERVAL_S).max(0.0);
        let mut step_changed = false;

        if refill_one_cannon_ammo_round(v, spec) {
            step_changed = true;
        }

        for (i, w) in spec.weapons.iter().enumerate() {
            if w.role.is_primary() {
                continue;
            }
            if let Some(res) = v.mg_reserve_ammo.get_mut(i)
                && *res < w.reserve_ammo
            {
                let step_rounds = w.mag_capacity.max(50);
                *res = res.saturating_add(step_rounds).min(w.reserve_ammo);
                step_changed = true;
            }
            if let Some(mag) = v.mg_mag_ammo.get_mut(i)
                && *mag < w.mag_capacity
                && v.mg_reload_remaining_s.get(i).copied().unwrap_or(0.0) <= 0.0
            {
                let step_rounds = (w.mag_capacity / 2).max(25);
                *mag = mag.saturating_add(step_rounds).min(w.mag_capacity);
                step_changed = true;
            }
        }

        let max_smoke = max_smoke_charges(spec);
        if v.smoke_charges < max_smoke {
            v.smoke_charges = v.smoke_charges.saturating_add(1).min(max_smoke);
            step_changed = true;
        }

        if v.damage.fpe_charges < DEFAULT_MAX_FPE_CHARGES {
            v.damage.fpe_charges = v
                .damage
                .fpe_charges
                .saturating_add(1)
                .min(DEFAULT_MAX_FPE_CHARGES);
            step_changed = true;
        }

        for plate in &spec.armor_plates {
            if plate.material == ArmorMaterial::Era
                && plate.era_charges > 0
                && v.damage.era_charges(&plate.id) < plate.era_charges
            {
                v.damage
                    .plate_era_charges
                    .insert(plate.id.clone(), plate.era_charges);
                step_changed = true;
                break;
            }
        }

        if !step_changed {
            break;
        }
        replenished_any = true;
        if !vehicle_needs_general_resupply(v, spec) {
            v.supply_resupply_accum_s = 0.0;
            break;
        }
    }

    let reached_full = replenished_any && !vehicle_needs_general_resupply(v, spec);
    (replenished_any, reached_full)
}

struct VehicleStateRecipient {
    session: PlayerSession,
    pos: DVec3,
    seated_vehicle: Option<Entity>,
    strategic_center_xz: Option<(f64, f64, f64)>,
    uav_pos_xz: Option<(f64, f64)>,
}

fn should_send_vehicle_state_to_recipient(
    veh_entity: Entity,
    veh_pos: glam::DVec3,
    recipient: &VehicleStateRecipient,
) -> bool {
    if recipient.seated_vehicle == Some(veh_entity) {
        return true;
    }
    let max_sq = VEHICLE_STATE_SYNC_RANGE_M * VEHICLE_STATE_SYNC_RANGE_M;
    let dx = veh_pos.x - recipient.pos.x;
    let dz = veh_pos.z - recipient.pos.z;
    if dx * dx + dz * dz <= max_sq {
        return true;
    }
    if let Some((cx, cz, cam_range)) = recipient.strategic_center_xz {
        let cdx = veh_pos.x - cx;
        let cdz = veh_pos.z - cz;
        if cdx * cdx + cdz * cdz <= cam_range * cam_range {
            return true;
        }
    }
    if let Some((ux, uz)) = recipient.uav_pos_xz {
        let udx = veh_pos.x - ux;
        let udz = veh_pos.z - uz;
        if udx * udx + udz * udz <= max_sq {
            return true;
        }
    }
    false
}

/// Solves exact drag-aware low-angle direct-fire pitch (`[-5 deg .. +45 deg]`) for a single
/// muzzle velocity `v0`, accounting for barrel length offset and uphill/downhill `target_y`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn solve_direct_ballistic_pitch_for_v0(
    v0: f32,
    drag_coeff: f32,
    motor: Option<&sector0_data::ammo::RocketMotorDef>,
    pivot_y: f32,
    barrel_len_m: f32,
    target_range_xz: f32,
    target_y: f32,
    max_time_s: f32,
) -> Option<f32> {
    if !v0.is_finite()
        || v0 <= 1.0
        || !drag_coeff.is_finite()
        || drag_coeff < 0.0
        || !pivot_y.is_finite()
        || !barrel_len_m.is_finite()
        || !target_range_xz.is_finite()
        || target_range_xz < 1.0
        || !target_y.is_finite()
    {
        return None;
    }
    let min_pitch = (-5.0_f32).to_radians();
    let max_pitch = 45.0_f32.to_radians();
    let max_time = max_time_s.clamp(12.0, 65.0);
    let b_len = barrel_len_m.max(0.0);

    let eval_range = |pitch: f32| -> Option<f32> {
        let start_y = pivot_y + b_len * pitch.sin();
        let sample = simulate_ballistic_2d(
            v0,
            pitch,
            drag_coeff,
            motor,
            start_y,
            target_y,
            max_time,
            CANONICAL_DT_S,
        )?;
        Some(b_len * pitch.cos() + sample.range_m)
    };

    const INV_PHI: f32 = 0.618_034;
    let mut g_lo = min_pitch;
    let mut g_hi = max_pitch;
    let mut c = g_hi - INV_PHI * (g_hi - g_lo);
    let mut d = g_lo + INV_PHI * (g_hi - g_lo);
    let mut fc = eval_range(c).unwrap_or(-1.0);
    let mut fd = eval_range(d).unwrap_or(-1.0);
    for _ in 0..14 {
        if fc < 0.0 && fd < 0.0 {
            g_lo = c;
            c = d;
            fc = fd;
            d = g_lo + INV_PHI * (g_hi - g_lo);
            fd = eval_range(d).unwrap_or(-1.0);
        } else if fc > fd {
            g_hi = d;
            d = c;
            fd = fc;
            c = g_hi - INV_PHI * (g_hi - g_lo);
            fc = eval_range(c).unwrap_or(-1.0);
        } else {
            g_lo = c;
            c = d;
            fc = fd;
            d = g_lo + INV_PHI * (g_hi - g_lo);
            fd = eval_range(d).unwrap_or(-1.0);
        }
    }
    let theta_opt = 0.5 * (g_lo + g_hi);
    let max_range = eval_range(theta_opt)?;
    if target_range_xz > max_range + 0.5 {
        return None;
    }
    if (max_range - target_range_xz).abs() <= 0.1 {
        return Some(theta_opt);
    }

    if target_y > pivot_y + 0.05 {
        let eval_y_at_target_x = |pitch: f32| -> Option<f32> {
            let start_y = pivot_y + b_len * pitch.sin();
            let req_r = f64::from((target_range_xz - b_len * pitch.cos()).max(0.5));
            let p = f64::from(pitch);
            let s0 = f64::from(v0);
            let mut state = ProjectileState::new(
                glam::DVec3::new(0.0, f64::from(start_y), 0.0),
                glam::DVec3::new(0.0, s0 * p.sin(), -s0 * p.cos()),
                drag_coeff,
            );
            if let Some(m) = motor {
                state = state.with_rocket_motor(m.burn_time_s, m.thrust_accel_mps2);
            }
            let max_steps = (f64::from(max_time) / f64::from(CANONICAL_DT_S)).ceil() as usize;
            for _ in 0..max_steps {
                let (prev, cur) = step_guided_projectile(&mut state, CANONICAL_DT_S, None);
                let r_prev = -prev.z;
                let r_cur = -cur.z;
                if r_cur >= req_r && r_cur > r_prev {
                    let alpha = ((req_r - r_prev) / (r_cur - r_prev)).clamp(0.0, 1.0);
                    return Some((prev.y + alpha * (cur.y - prev.y)) as f32);
                }
            }
            None
        };
        let mut lo = min_pitch;
        let mut hi = theta_opt;
        for _ in 0..20 {
            let mid = 0.5 * (lo + hi);
            match eval_y_at_target_x(mid) {
                Some(y) if (y - target_y).abs() <= 0.05 => return Some(mid),
                Some(y) if y < target_y => lo = mid,
                Some(_) => hi = mid,
                None => lo = mid,
            }
        }
        return Some(0.5 * (lo + hi));
    }

    let mut lo = min_pitch;
    let mut hi = theta_opt;
    if let Some(r_lo) = eval_range(lo)
        && target_range_xz <= r_lo
    {
        return Some(lo);
    }
    for _ in 0..20 {
        let mid = 0.5 * (lo + hi);
        match eval_range(mid) {
            Some(r) if (r - target_range_xz).abs() <= 0.05 => return Some(mid),
            Some(r) if r < target_range_xz => lo = mid,
            Some(_) => hi = mid,
            None => lo = mid,
        }
    }
    Some(0.5 * (lo + hi))
}

/// Solves direct-fire LRF pitch and effective propellant charge index, preferring the active
/// charge and automatically stepping to the lowest reachable charge when outranged.
pub(crate) fn solve_lrf_direct_fire(
    shell: &sector0_data::ammo::ShellDef,
    active_charge_index: u8,
    pivot_y: f32,
    barrel_len_m: f32,
    target_range_xz: f32,
    target_y: f32,
) -> Option<(f32, u8)> {
    let max_time = if shell.max_flight_time_s.is_finite() && shell.max_flight_time_s > 0.0 {
        shell.max_flight_time_s.max(25.0)
    } else {
        45.0
    };
    if !shell.propellant_charges.is_empty() {
        let cur_idx =
            usize::from(active_charge_index).min(shell.propellant_charges.len().saturating_sub(1));
        if let Some(cur_charge) = shell.propellant_charges.get(cur_idx)
            && let Some(pitch) = solve_direct_ballistic_pitch_for_v0(
                cur_charge.muzzle_velocity_mps,
                shell.drag_coeff,
                shell.rocket_motor.as_ref(),
                pivot_y,
                barrel_len_m,
                target_range_xz,
                target_y,
                max_time,
            )
        {
            return Some((pitch, cur_idx as u8));
        }
        for (idx, charge) in shell.propellant_charges.iter().enumerate() {
            if idx == cur_idx {
                continue;
            }
            if let Some(pitch) = solve_direct_ballistic_pitch_for_v0(
                charge.muzzle_velocity_mps,
                shell.drag_coeff,
                shell.rocket_motor.as_ref(),
                pivot_y,
                barrel_len_m,
                target_range_xz,
                target_y,
                max_time,
            ) {
                return Some((pitch, idx as u8));
            }
        }
        return None;
    }

    let v0 = shell
        .rocket_motor
        .as_ref()
        .map(|m| m.exit_velocity_mps)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(shell.muzzle_velocity_mps);
    let pitch = solve_direct_ballistic_pitch_for_v0(
        v0,
        shell.drag_coeff,
        shell.rocket_motor.as_ref(),
        pivot_y,
        barrel_len_m,
        target_range_xz,
        target_y,
        max_time,
    )?;
    Some((pitch, active_charge_index))
}

#[allow(clippy::too_many_arguments)]
pub fn step_vehicles(
    dimension: Single<Entity, With<Dimension>>,
    catalog: Res<VehicleCatalog>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    mut step_aux: VehicleStepAux<'_>,
    mut sets: MessageWriter<BlockSetRequest>,
    mut projectiles: MessageWriter<PendingProjectileSpawn>,
    mut med_damage: MessageWriter<PlayerMedicalDamageEvent>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
    mut players: StepVehiclePlayerQuery<'_, '_>,
    mut vehicles: Query<(Entity, &mut Vehicle)>,
    mut impact_cooldowns: Local<HashMap<Entity, u32>>,
    mut tick_seq: Local<u32>,
    mut voxel_caches: Local<StepVoxelCaches>,
) {
    let dt = FIXED_TICK_DT_S;
    *tick_seq = tick_seq.wrapping_add(1);
    if tick_seq.is_multiple_of(200) || impact_cooldowns.len() > 128 {
        let now = *tick_seq;
        impact_cooldowns.retain(|_, ready_tick| {
            let remaining = ready_tick.wrapping_sub(now);
            remaining > 0 && remaining <= PLAYER_IMPACT_COOLDOWN_TICKS
        });
    }
    voxel_caches.invalidate();
    let (Some(blocks), Some(view)) = (blocks.as_deref(), world.get(*dimension)) else {
        return;
    };

    let mut sessions = Vec::new();
    let mut peer_positions: Vec<(PlayerSession, DVec3)> = Vec::new();
    let mut state_recipients: Vec<VehicleStateRecipient> = Vec::new();
    let mut owner_sessions: HashMap<Entity, PlayerSession> = HashMap::new();
    let mut net_ids: HashMap<Entity, u32> = HashMap::new();
    let mut seated_entities: HashMap<Entity, Entity> = HashMap::new();
    for (pe, owner, tf, _, occ, _, _, _, cam_opt) in &players {
        sessions.push(owner.0);
        peer_positions.push((owner.0, tf.translation));
        owner_sessions.insert(pe, owner.0);
        net_ids.insert(pe, player_network_id(owner.0) as u32);
        let seated_vehicle = occ.map(|o| o.vehicle_entity);
        if let Some(veh_ent) = seated_vehicle {
            seated_entities.insert(pe, veh_ent);
        }
        let strategic_center_xz = cam_opt.map(|cam| {
            let cx = f64::from(cam.center.x) * 16.0 + 8.0;
            let cz = f64::from(cam.center.z) * 16.0 + 8.0;
            let cam_range = VEHICLE_STATE_SYNC_RANGE_M
                .max(f64::from(cam.radius.clamp(6, MAX_STRATEGIC_STREAM_RADIUS)) * 16.0);
            (cx, cz, cam_range)
        });
        let uav_pos_xz = step_aux
            .uavs
            .as_deref()
            .and_then(|reg| reg.operator_live_uav(pe))
            .map(|u| {
                let p = u.pos();
                (p.x, p.z)
            });
        state_recipients.push(VehicleStateRecipient {
            session: owner.0,
            pos: tf.translation,
            seated_vehicle,
            strategic_center_xz,
            uav_pos_xz,
        });
    }

    // 0) Pre-collect world OBBs for barrel-vs-tank/detached-turret and detached-turret-vs-hull collisions.
    let mut barrel_obstacles: Vec<BarrelObstacleObb> = Vec::new();
    let mut hull_obstacles: Vec<TurretObstacleObb> = Vec::new();
    for (_, v) in vehicles.iter() {
        let Some(spec) = catalog.get(&v.spec_id) else {
            continue;
        };
        let rot = v.chassis.rotation();
        let half = vehicle_hull_half_extents_m(spec);
        let hull_center = v.chassis.pos + (rot * glam::Vec3::new(0.0, half.y, 0.0)).as_dvec3();
        hull_obstacles.push(TurretObstacleObb {
            center: hull_center,
            rot,
            half,
        });
        barrel_obstacles.push(BarrelObstacleObb {
            owner_vehicle_id: v.id,
            center: hull_center,
            inv_rot: rot.inverse(),
            half,
        });
        if !v.damage.turret_detached
            && let Some((t_pivot, t_min, t_max)) = catalog.turret_envelope(&v.spec_id)
        {
            let t_half = (t_max - t_min) * 0.5;
            let t_local_c = (t_min + t_max) * 0.5 - t_pivot;
            let t_world_rot = rot * glam::Quat::from_rotation_y(v.turret.yaw_rad);
            let t_center = v.chassis.pos + (rot * t_pivot + t_world_rot * t_local_c).as_dvec3();
            barrel_obstacles.push(BarrelObstacleObb {
                owner_vehicle_id: v.id,
                center: t_center,
                inv_rot: t_world_rot.inverse(),
                half: t_half,
            });
        }
        if let Some(dt_state) = v.detached_turret {
            let dt_rot = dt_state.rotation();
            let dt_center = dt_state.pos + (dt_rot * TURRET_OBB_CENTER).as_dvec3();
            barrel_obstacles.push(BarrelObstacleObb {
                owner_vehicle_id: 0,
                center: dt_center,
                inv_rot: dt_rot.inverse(),
                half: TURRET_OBB_HALF,
            });
        }
    }

    // 1) Per-vehicle simulation: ramming, chassis suspension/drivetrain, turret, weapons, timers.
    for (veh_entity, mut v) in &mut vehicles {
        let prev_seat_count = v.seats.len();
        v.seats.retain(|_, pe| seated_entities.contains_key(pe));
        if v.driver_control
            .as_ref()
            .is_some_and(|c| !seated_entities.contains_key(&c.player))
        {
            v.driver_control = None;
        }
        if v.gunner_control
            .as_ref()
            .is_some_and(|c| !seated_entities.contains_key(&c.player))
        {
            v.gunner_control = None;
        }
        if v.rcws_control
            .as_ref()
            .is_some_and(|c| !seated_entities.contains_key(&c.player))
        {
            v.rcws_control = None;
        }
        if v.indirect_aim_requester
            .is_some_and(|e| seated_entities.get(&e) != Some(&veh_entity))
        {
            v.indirect_aim_live_until_s = 0.0;
            v.indirect_aim_requester = None;
            v.himars_pin_locks.clear();
        }
        if v.seats.is_empty() && !v.himars_pin_locks.is_empty() {
            v.himars_pin_locks.clear();
        }
        if v.seats.len() != prev_seat_count {
            let occ_msg = build_seat_occupancy_msg_from_lookup(&v, |e| net_ids.get(&e).copied());
            broadcast_sector0(
                &mut packets,
                sessions.iter().copied(),
                &ServerMessage::SeatOccupancy(occ_msg),
            );
        }

        let Some(spec) = catalog.get(&v.spec_id) else {
            continue;
        };
        let Some(geo) = catalog.geo(&v.spec_id) else {
            continue;
        };

        v.tick_counter = v.tick_counter.wrapping_add(1);
        const STALE_INPUT_TICKS: u32 = 30;
        let expire_stale_input = |slot: &mut Option<PlayerControlSnapshot>, now_tick: u32| {
            if let Some(c) = slot.as_mut()
                && c.received_tick != 0
                && now_tick.wrapping_sub(c.received_tick) > STALE_INPUT_TICKS
            {
                c.throttle = 0.0;
                c.steer = 0.0;
                c.brake = true;
                c.fire_primary = false;
                c.fire_secondary = false;
                c.commander_slew_requested = false;
            }
        };
        let now_tick = v.tick_counter;
        expire_stale_input(&mut v.driver_control, now_tick);
        expire_stale_input(&mut v.gunner_control, now_tick);
        expire_stale_input(&mut v.rcws_control, now_tick);

        // Freeze vehicles over unloaded chunks BEFORE ramming or physics so chunk-edge hulls never
        // ram or drop into the void.
        let half = vehicle_hull_half_extents_m(spec);
        let rot = v.chassis.rotation();
        let support_y = (v.chassis.pos.y - 0.15).floor() as i32;
        let corner_offsets = [
            (-half.x * 0.7, -half.z * 0.7),
            (half.x * 0.7, -half.z * 0.7),
            (-half.x * 0.7, half.z * 0.7),
            (half.x * 0.7, half.z * 0.7),
        ];
        let mut unloaded_freeze = !is_pos_chunk_loaded(&view, v.chassis.pos);
        if !unloaded_freeze {
            for (sx, sz) in corner_offsets {
                let c = v.chassis.pos + (rot * glam::Vec3::new(sx, 0.0, sz)).as_dvec3();
                if !is_block_chunk_loaded(&view, c.x.floor() as i32, support_y, c.z.floor() as i32)
                {
                    unloaded_freeze = true;
                    break;
                }
            }
        }

        let crew_sessions: Vec<PlayerSession> = v
            .seats
            .values()
            .filter_map(|pe| owner_sessions.get(pe).copied())
            .collect();

        let pre_ram_vel = v.chassis.vel;
        let ram_horiz_speed = v.chassis.vel.x.hypot(v.chassis.vel.z) as f32;
        let pre_ram_dir = if ram_horiz_speed > 1e-4 {
            glam::Vec3::new(
                v.chassis.vel.x as f32 / ram_horiz_speed,
                0.0,
                v.chassis.vel.z as f32 / ram_horiz_speed,
            )
            .normalize_or_zero()
        } else {
            glam::Vec3::ZERO
        };
        let mut pre_ram_had_swept = false;
        let mut pre_ram_hit_cap = false;
        let mut pre_ram_post_speed = 0.0_f32;
        if !unloaded_freeze
            && !v.damage.knocked_out
            && ram_horiz_speed.is_finite()
            && ram_horiz_speed > 0.75
        {
            let swept = collect_ram_swept_blocks(
                spec,
                &v.chassis,
                &view,
                blocks,
                &step_aux.tick_broken.0,
                dt,
            );
            pre_ram_had_swept = !swept.is_empty();
            if pre_ram_had_swept {
                let outcome = apply_vehicle_ram(
                    *dimension,
                    &view,
                    blocks,
                    &mut step_aux.journal.0,
                    &mut step_aux.tick_broken,
                    &mut sets,
                    spec.mobility.mass_tons,
                    ram_horiz_speed,
                    &swept,
                );
                pre_ram_hit_cap = outcome.hit_structural_cap;
                apply_vehicle_ram_effects(
                    &mut v,
                    spec,
                    half,
                    rot,
                    ram_horiz_speed,
                    pre_ram_dir,
                    &swept,
                    &outcome,
                    &mut voxel_caches,
                    &mut step_aux,
                    &mut packets,
                    &sessions,
                    &crew_sessions,
                    &peer_positions,
                );
                pre_ram_post_speed = v.chassis.vel.x.hypot(v.chassis.vel.z) as f32;
            }
        }

        let mob_factors = v.damage.mobility_factors();
        let left_track_intact = !v
            .damage
            .find_module("left_track")
            .is_some_and(|m| m.destroyed || m.hp <= 0.0);
        let right_track_intact = !v
            .damage
            .find_module("right_track")
            .is_some_and(|m| m.destroyed || m.hp <= 0.0);

        let mobility = MobilityModifiers {
            engine_power_mult: mob_factors.engine_power_mult,
            max_speed_mult: mob_factors.max_speed_mult,
            left_track_intact,
            right_track_intact,
        };

        let driver_snap = if !v.damage.knocked_out {
            v.driver_control.clone()
        } else {
            None
        };
        let gunner_snap = if !v.damage.knocked_out {
            v.gunner_control.clone().or_else(|| driver_snap.clone())
        } else {
            None
        };

        let horiz_speed = v.chassis.vel.x.hypot(v.chassis.vel.z) as f32;
        let jack_disabled = v.damage.is_stabilizer_jack_disabled(spec);
        let want_deploy = v.want_deploy;
        let deploy_outcome = step_deploy(
            &mut v.deploy,
            spec,
            want_deploy,
            horiz_speed,
            jack_disabled,
            dt,
        );
        if !v.damage.knocked_out {
            match deploy_outcome.transition {
                DeployTransition::StartedDeploying => send_crew_voice(
                    &mut packets,
                    &crew_sessions,
                    v.id,
                    v.chassis.pos,
                    CrewVoiceKind::Deploying,
                ),
                DeployTransition::FinishedDeploying => send_crew_voice(
                    &mut packets,
                    &crew_sessions,
                    v.id,
                    v.chassis.pos,
                    CrewVoiceKind::Deployed,
                ),
                _ => {}
            }
        }

        let wheeled_dmg = v.damage.wheeled_damage_state(spec);
        let wheeled_count_changed = spec.chassis_kind == ChassisKind::Wheeled
            && wheeled_dmg.intact_count != v.prev_intact_wheel_count;
        if spec.chassis_kind == ChassisKind::Wheeled {
            if !v.damage.knocked_out && wheeled_dmg.intact_count < v.prev_intact_wheel_count {
                send_crew_voice(
                    &mut packets,
                    &crew_sessions,
                    v.id,
                    v.chassis.pos,
                    CrewVoiceKind::TireBlown,
                );
            }
            v.prev_intact_wheel_count = wheeled_dmg.intact_count;
        }

        if tick_pod_reload(
            &mut v,
            spec,
            horiz_speed,
            step_aux.supply_zones.as_deref(),
            dt,
        ) {
            send_crew_voice(
                &mut packets,
                &crew_sessions,
                v.id,
                v.chassis.pos,
                CrewVoiceKind::Loaded,
            );
        }

        let (resupplied_any, resupply_complete) = tick_supply_zone_resupply(
            &mut v,
            spec,
            horiz_speed,
            step_aux.supply_zones.as_deref(),
            dt,
        );
        if resupplied_any {
            v.last_broadcast_hash = 0;
        }
        if resupply_complete {
            send_crew_voice(
                &mut packets,
                &crew_sessions,
                v.id,
                v.chassis.pos,
                CrewVoiceKind::Loaded,
            );
        }

        // Field repair (`R`) state machine: requires stopped vehicle and damaged repairable modules;
        // locks movement while active and cancels cleanly on untoggle (`R`), knockout, or empty seats without leaking HP.
        let any_repair_req = driver_snap.as_ref().is_some_and(|s| s.repair_requested)
            || gunner_snap.as_ref().is_some_and(|s| s.repair_requested)
            || v.rcws_control.as_ref().is_some_and(|s| s.repair_requested);
        let wants_move = driver_snap
            .as_ref()
            .is_some_and(|s| s.throttle.abs() > 0.1 || s.steer.abs() > 0.1);
        if v.repair_active {
            if v.damage.knocked_out || v.seats.is_empty() || !any_repair_req || horiz_speed > 0.8 {
                v.repair_active = false;
                v.repair_elapsed_s = 0.0;
                v.repair_duration_s = 0.0;
            } else {
                v.repair_elapsed_s += dt;
                if v.repair_elapsed_s >= v.repair_duration_s {
                    v.damage.repair_damaged_modules();
                    if v.chassis.roll_rad.abs() > 0.85 {
                        v.chassis.roll_rad = 0.0;
                        v.chassis.pitch_rad = 0.0;
                        v.chassis.angular_vel = glam::Vec3::ZERO;
                        v.chassis.pos.y += 0.35;
                    }
                    v.repair_active = false;
                    v.repair_elapsed_s = 0.0;
                    v.repair_duration_s = 0.0;
                    send_crew_voice(
                        &mut packets,
                        &crew_sessions,
                        v.id,
                        v.chassis.pos,
                        CrewVoiceKind::RepairDone,
                    );
                }
            }
        } else if !v.damage.knocked_out
            && !v.pod_reload_active
            && !v.seats.is_empty()
            && any_repair_req
            && !wants_move
            && horiz_speed < 0.5
        {
            let broken = v.damage.damaged_repairable_count();
            let tipped = v.chassis.roll_rad.abs() > 0.85;
            if broken > 0 || tipped {
                v.repair_active = true;
                v.repair_elapsed_s = 0.0;
                v.repair_duration_s = if broken > 0 {
                    (10.0 + broken as f32 * 4.0).clamp(10.0, 26.0)
                } else {
                    6.0
                };
                send_crew_voice(
                    &mut packets,
                    &crew_sessions,
                    v.id,
                    v.chassis.pos,
                    CrewVoiceKind::RepairStarted,
                );
            }
        }

        let drive_input = if mob_factors.can_drive && !v.repair_active {
            driver_snap.as_ref().map_or(
                DriveInput {
                    throttle: 0.0,
                    steer: 0.0,
                    brake: true,
                },
                |s| DriveInput {
                    throttle: s.throttle,
                    steer: s.steer,
                    brake: s.brake,
                },
            )
        } else {
            DriveInput {
                throttle: 0.0,
                steer: 0.0,
                brake: true,
            }
        };

        let pre_chassis_pos = v.chassis.pos;
        let pre_chassis_yaw = v.chassis.yaw_rad;
        let pre_chassis_pitch = v.chassis.pitch_rad;
        let pre_chassis_roll = v.chassis.roll_rad;
        let pre_steer_angle = v.chassis.steer_angle_rad;
        let pre_deploy_prog = v.deploy.progress;
        let deploy_moving = matches!(
            v.deploy.phase,
            DeployPhase::Deploying | DeployPhase::Undeploying
        );
        let mut chassis_sleeping = v.tick_counter > 20
            && !deploy_moving
            && !wheeled_count_changed
            && drive_input.throttle.abs() < 1e-4
            && drive_input.steer.abs() < 1e-4
            && v.chassis.steer_angle_rad.abs() < 1e-3
            && v.chassis.vel.length_squared() < 1e-4
            && v.chassis.angular_vel.length_squared() < 1e-4
            && v.chassis.pitch_rad.abs() < 0.08
            && (v.chassis.roll_rad.abs() < 0.08 || v.chassis.roll_rad.abs() > 1.35)
            && v.chassis.shift_timer_s <= 0.0
            && v.chassis.turbine_spool <= 0.001
            && v.chassis.rpm <= 760.0
            && v.chassis.left_slip.abs() < 1e-3
            && v.chassis.right_slip.abs() < 1e-3
            && step_aux.tick_broken.0.is_empty();

        if unloaded_freeze && (chassis_sleeping || v.chassis.vel.length_squared() < 1e-4) {
            v.chassis.vel = glam::DVec3::ZERO;
        }

        // Periodically verify 4-corner ground support on sleeping hulls so manually mined pits wake immediately.
        if !unloaded_freeze
            && chassis_sleeping
            && v.tick_counter.wrapping_add(v.id).is_multiple_of(4)
        {
            let probe_query = CachedMcrsVoxelQuery::new(
                McrsWorldVoxelQuery {
                    view: &view,
                    blocks,
                    tick_broken: Some(&step_aux.tick_broken.0),
                },
                &mut voxel_caches,
            );
            for (sx, sz) in corner_offsets {
                let c = v.chassis.pos + (rot * glam::Vec3::new(sx, 0.0, sz)).as_dvec3();
                if !probe_query.is_solid(c.x.floor() as i32, support_y, c.z.floor() as i32) {
                    chassis_sleeping = false;
                    break;
                }
            }
        }

        if !unloaded_freeze && !chassis_sleeping {
            {
                let query = CachedMcrsVoxelQuery::new(
                    McrsWorldVoxelQuery {
                        view: &view,
                        blocks,
                        tick_broken: Some(&step_aux.tick_broken.0),
                    },
                    &mut voxel_caches,
                );
                let runtime_mods = WheeledRuntimeModifiers {
                    intact_wheel_mask: wheeled_dmg.intact_wheel_mask,
                    steer_pull_rad: wheeled_dmg.steer_pull_rad,
                    deploy_damping_mult: deploy_outcome.pitch_roll_damping_mult,
                    movement_locked: deploy_outcome.movement_locked
                        || v.pod_reload_active
                        || v.repair_active,
                };
                step_chassis_with_modifiers(
                    &mut v.chassis,
                    &drive_input,
                    spec,
                    &query,
                    dt,
                    4,
                    mobility,
                    runtime_mods,
                );
            }

            // Narrow contact lookahead keeps blocks intact until nose touch; if `step_chassis` just
            // closed a mid-tick gap into a wall or stopped against deferred blocks from the 6-block
            // progressive cap, resolve the contact ram at the touching pose cleanly.
            if !v.damage.knocked_out && pre_ram_dir.length_squared() > 0.5 {
                let post_fwd = (v.chassis.vel.x as f32) * pre_ram_dir.x
                    + (v.chassis.vel.z as f32) * pre_ram_dir.z;
                if pre_ram_hit_cap
                    && pre_ram_post_speed > 1.2
                    && post_fwd < pre_ram_post_speed * 0.75
                {
                    let carry = f64::from(pre_ram_post_speed * 0.85);
                    v.chassis.vel.x = f64::from(pre_ram_dir.x) * carry;
                    v.chassis.vel.z = f64::from(pre_ram_dir.z) * carry;
                } else if !pre_ram_had_swept
                    && !drive_input.brake
                    && ram_horiz_speed > 1.2
                    && post_fwd < ram_horiz_speed * 0.45
                    && ram_horiz_speed - post_fwd > 0.8
                {
                    let mut probe_chassis = v.chassis.clone();
                    probe_chassis.vel = pre_ram_vel;
                    let contact_swept = collect_ram_swept_blocks(
                        spec,
                        &probe_chassis,
                        &view,
                        blocks,
                        &step_aux.tick_broken.0,
                        dt,
                    );
                    if !contact_swept.is_empty() {
                        let outcome = apply_vehicle_ram(
                            *dimension,
                            &view,
                            blocks,
                            &mut step_aux.journal.0,
                            &mut step_aux.tick_broken,
                            &mut sets,
                            spec.mobility.mass_tons,
                            ram_horiz_speed,
                            &contact_swept,
                        );
                        if !outcome.broken_blocks.is_empty() {
                            v.chassis.vel.x = pre_ram_vel.x;
                            v.chassis.vel.z = pre_ram_vel.z;
                        }
                        let post_rot = v.chassis.rotation();
                        apply_vehicle_ram_effects(
                            &mut v,
                            spec,
                            half,
                            post_rot,
                            ram_horiz_speed,
                            pre_ram_dir,
                            &contact_swept,
                            &outcome,
                            &mut voxel_caches,
                            &mut step_aux,
                            &mut packets,
                            &sessions,
                            &crew_sessions,
                            &peer_positions,
                        );
                    }
                }
            }
        }
        let chassis_changed = !unloaded_freeze
            && !chassis_sleeping
            && ((v.chassis.pos - pre_chassis_pos).length_squared() > 1e-8
                || (v.chassis.yaw_rad - pre_chassis_yaw).abs() > 1e-5
                || (v.chassis.pitch_rad - pre_chassis_pitch).abs() > 1e-5
                || (v.chassis.roll_rad - pre_chassis_roll).abs() > 1e-5
                || (v.chassis.steer_angle_rad - pre_steer_angle).abs() > 1e-5
                || (v.deploy.progress - pre_deploy_prog).abs() > 1e-5);

        v.reconcile_per_slot_ammo();
        v.barrel_thud_cooldown_s = (v.barrel_thud_cooldown_s - dt).max(0.0);
        v.ram_impact_cooldown_s = (v.ram_impact_cooldown_s - dt).max(0.0);
        v.mrsi_cooldown_s = (v.mrsi_cooldown_s - dt).max(0.0);
        v.cab_hazard_voice_cd_s = (v.cab_hazard_voice_cd_s - dt).max(0.0);
        if !mob_factors.can_drive || v.damage.knocked_out {
            v.ess_active = false;
        }

        let sim_time = (v.tick_counter as f32) * FIXED_TICK_DT_S;
        let post_horiz_speed = v.chassis.vel.x.hypot(v.chassis.vel.z) as f32;
        let hull_yaw_rate = v.chassis.angular_vel.y.abs();
        let hull_moving = post_horiz_speed > 0.35 || hull_yaw_rate > 0.08;
        if hull_moving {
            v.indirect_aim_live_until_s = 0.0;
        }

        let firepower = v.damage.firepower_factors();
        if firepower.optics_damaged {
            v.lrf_zero_m = None;
            v.lrf_target_y = None;
            v.lrf_hit_world = None;
        }

        // Maintain active indirect-fire execution order (auto-deploy wait, MRSI/salvo clock, cancel guards).
        let total_main_ammo = v
            .damage
            .bustle_ammo_count
            .saturating_add(v.damage.hull_ammo_count);
        let cancel_live_aim = v.damage.knocked_out
            || v.damage.turret_detached
            || v.repair_active
            || v.pod_reload_active
            || v.damage.is_fcc_disabled(spec)
            || v.deploy.phase == DeployPhase::Undeploying;
        let cancel_indirect = cancel_live_aim
            || v.damage.is_rocket_pod_disabled(spec)
            || !firepower.can_fire_main
            || total_main_ammo == 0;
        if cancel_indirect {
            v.active_indirect_order = None;
        }
        if cancel_live_aim {
            v.indirect_aim_live_until_s = 0.0;
        }
        let mut indirect_slew_target: Option<(f32, f32)> = None;
        let deploy_phase = v.deploy.phase;
        let want_deploy_now = v.want_deploy;
        if let Some(order) = v.active_indirect_order.as_mut()
            && order.awaiting_deploy
        {
            if deploy_outcome.can_fire && deploy_phase == DeployPhase::Deployed {
                order.awaiting_deploy = false;
                order.elapsed_s = 0.0;
            } else if !want_deploy_now {
                v.active_indirect_order = None;
            }
        }
        if let Some(order) = v.active_indirect_order.as_mut() {
            if order.current_shot().is_none() {
                v.active_indirect_order = None;
            } else {
                if !order.awaiting_deploy && order.first_shot_fired {
                    order.elapsed_s += dt;
                }
                if let Some(shot) = order.current_shot() {
                    indirect_slew_target = Some((shot.target_hull_yaw_rad, shot.target_pitch_rad));
                }
            }
        } else if v.indirect_aim_live_until_s > sim_time
            && let Some(plan) = v.cached_indirect_plan.as_ref()
            && (plan.solution.feasible
                || plan.solution.reject_reason == IndirectRejectReason::ObstacleBlocked)
        {
            // Live cursor-tracking artillery slew: follow the player's map aim continuously before ORDER_EXECUTE.
            indirect_slew_target = Some((
                plan.solution.target_hull_yaw_rad,
                plan.solution.target_pitch_rad,
            ));
        }
        let base_turret_aim = gunner_snap
            .as_ref()
            .map_or_else(|| default_aim_ahead(&v), |s| s.aim_world);
        let mut turret_aim = if v.hunter_killer_active {
            if let Some(slew_target) = v.hunter_killer_slew_target {
                slew_target
            } else if let Some(hold_yaw) = v.hunter_killer_hold_yaw_world {
                let dir =
                    glam::DVec3::new(-f64::from(hold_yaw.sin()), 0.0, -f64::from(hold_yaw.cos()));
                v.chassis.pos + dir * 100.0 + glam::DVec3::Y * 2.0
            } else {
                base_turret_aim
            }
        } else {
            base_turret_aim
        };
        let rcws_occupied = v.seats.iter().any(|(sid, _)| {
            spec.seats
                .iter()
                .any(|s| s.id == *sid && s.role == SeatRole::RcwsMg)
        });
        let rcws_snap = if !v.damage.knocked_out && rcws_occupied {
            v.rcws_control.clone()
        } else {
            None
        };
        let rcws_aim = rcws_snap.as_ref().map_or(base_turret_aim, |s| s.aim_world);

        let chassis_rot = v.chassis.rotation();
        let chassis_pos = v.chassis.pos;
        let stabilizer_on = v.stabilizer_on;
        let rcws_mult = if v.damage.knocked_out || v.damage.turret_detached {
            0.0
        } else if rcws_occupied {
            1.0
        } else {
            firepower.turret_traverse_mult
        };

        // Use turret-ring pivot (`yaw_bone`) lifted along chassis-up to gun trunnion height so
        // azimuth aiming never suffers mantlet-orbit wobble while vertical parallax stays exact.
        let mut aligned_lrf_hit: Option<glam::DVec3> = None;
        let old_turret_yaw = v.turret.yaw_rad;
        let old_turret_pitch = v.turret.pitch_rad;
        let old_rcws_yaw = v.turret.rcws_yaw_rad;
        let old_rcws_pitch = v.turret.rcws_pitch_rad;
        let unmanned_quiescent = v.seats.is_empty()
            && !v.hunter_killer_active
            && indirect_slew_target.is_none()
            && v.manual_quadrant_target.is_none()
            && v.lrf_zero_m.is_none()
            && !chassis_changed
            && !deploy_moving
            && !v.barrel_wall_blocked
            && step_aux.tick_broken.0.is_empty()
            && deploy_outcome
                .deploy_min_pitch_rad
                .is_none_or(|f| v.turret.pitch_rad >= f - 1e-4)
            && v.tick_counter > 2;
        let turret_idle = v.damage.knocked_out
            || v.damage.turret_detached
            || (unmanned_quiescent && v.turret_settled);

        if !turret_idle {
            let pre_bones = compute_vehicle_bones(geo, spec, &v);
            let turret_pivot = bone_pivot_world(geo, &pre_bones, &spec.turret.yaw_bone)
                .map(|yaw_p| {
                    let pitch_p =
                        bone_pivot_world(geo, &pre_bones, &spec.turret.pitch_bone).unwrap_or(yaw_p);
                    let up = chassis_rot * glam::Vec3::Y;
                    let delta_h = (pitch_p - yaw_p).as_vec3().dot(up);
                    yaw_p + (up * delta_h).as_dvec3()
                })
                .unwrap_or(chassis_pos);

            // Apply LRF FCS automatic ballistic elevation lead for the currently chambered main shell.
            if let Some(zero_m) = v.lrf_zero_m
                && !firepower.optics_damaged
                && indirect_slew_target.is_none()
                && v.manual_quadrant_target.is_none()
                && let Some(primary_w) = spec.weapons.iter().find(|w| w.role.is_primary())
                && let Some(loaded_shell) = primary_w
                    .ammo_ids
                    .get(usize::from(v.loaded_ammo_slot))
                    .or_else(|| primary_w.ammo_ids.first())
                    .and_then(|id| spec.find_shell(id))
            {
                let d = turret_aim - turret_pivot;
                let delta_xz = d.x.hypot(d.z).max(1.0);
                let los_pitch = (d.y / delta_xz).atan() as f32;
                let use_drag_solver = !loaded_shell.propellant_charges.is_empty()
                    || spec.vehicle_class != VehicleClass::Mbt
                    || loaded_shell.rocket_motor.is_some();
                if use_drag_solver {
                    let active_optic = gunner_snap
                        .as_ref()
                        .and_then(|snap| {
                            v.seats
                                .iter()
                                .find(|(_, pe)| **pe == snap.player)
                                .and_then(|(sid, _)| spec.seats.iter().find(|s| s.id == *sid))
                                .and_then(|seat| seat.optic_id.as_deref())
                                .and_then(|oid| spec.optics.iter().find(|o| o.id == oid))
                        })
                        .or_else(|| spec.optics.iter().find(|o| o.has_lrf))
                        .or_else(|| spec.optics.first());
                    let sight_pos = active_optic
                        .and_then(|op| optic_sight_world_pos(spec, &pre_bones, op))
                        .unwrap_or(turret_pivot);
                    let pitch_pivot_world =
                        bone_pivot_world(geo, &pre_bones, &spec.turret.pitch_bone)
                            .unwrap_or(turret_pivot);
                    let pitch_pivot_u = geo
                        .find_bone(&spec.turret.pitch_bone)
                        .map(|b| glam::Vec3::from_array(b.pivot))
                        .unwrap_or(glam::Vec3::ZERO);
                    let barrel_len_m =
                        (glam::Vec3::from_array(primary_w.muzzle_pos) - pitch_pivot_u).length()
                            / spec.units_per_meter.max(1.0);
                    let d_sight = turret_aim - sight_pos;
                    let sight_xz = d_sight.x.hypot(d_sight.z).max(1.0);
                    let sight_los_pitch = (d_sight.y / sight_xz).atan() as f32;
                    let near_lrf_hit = v.lrf_hit_world.filter(|hit| {
                        if !hit.is_finite() {
                            return false;
                        }
                        let hit_vec = *hit - sight_pos;
                        let hit_dist = hit_vec.length();
                        if !hit_dist.is_finite()
                            || hit_dist < 1.0
                            || (hit_dist - f64::from(zero_m)).abs() > 5.0
                        {
                            return false;
                        }
                        let aim_dir = d_sight.normalize_or_zero();
                        let hit_dir = hit_vec / hit_dist;
                        aim_dir.length_squared() > 0.5
                            && aim_dir.dot(hit_dir) >= 3.0_f64.to_radians().cos()
                    });
                    let (target_range_xz, target_y) = if let Some(hit) = near_lrf_hit {
                        aligned_lrf_hit = Some(hit);
                        let range_xz = (hit.x - pitch_pivot_world.x)
                            .hypot(hit.z - pitch_pivot_world.z)
                            .max(1.0) as f32;
                        let exact_y =
                            v.lrf_target_y.filter(|y| y.is_finite()).unwrap_or(hit.y) as f32;
                        (range_xz, exact_y)
                    } else {
                        let range_xz = (zero_m * sight_los_pitch.cos()).max(1.0);
                        let est_y = sight_pos.y as f32 + zero_m * sight_los_pitch.sin();
                        (range_xz, est_y)
                    };
                    let lrf_key = [
                        i32::from(v.loaded_ammo_slot),
                        (pitch_pivot_world.y * 100.0).round() as i32,
                        (target_range_xz * 10.0).round() as i32,
                        (target_y * 100.0).round() as i32,
                        i32::from(v.active_charge_index),
                    ];
                    let solved_opt = match v.cached_lrf_solution {
                        Some((k, p, ch)) if k == lrf_key => Some((p, ch)),
                        _ => {
                            let res = solve_lrf_direct_fire(
                                loaded_shell,
                                v.active_charge_index,
                                pitch_pivot_world.y as f32,
                                barrel_len_m,
                                target_range_xz,
                                target_y,
                            );
                            v.cached_lrf_solution = res.map(|(p, ch)| (lrf_key, p, ch));
                            res
                        }
                    };
                    if let Some((solved_pitch, chosen_charge)) = solved_opt
                        && solved_pitch.is_finite()
                    {
                        if !loaded_shell.propellant_charges.is_empty() {
                            v.active_charge_index = chosen_charge;
                        }
                        turret_aim.y = turret_pivot.y + delta_xz * f64::from(solved_pitch.tan());
                    }
                } else {
                    let elev_rad = compute_ballistic_elevation_rad(
                        zero_m,
                        loaded_shell.muzzle_velocity_mps,
                        9.81,
                    );
                    if elev_rad > 1e-5 {
                        let solved_pitch = (los_pitch + elev_rad).clamp(-0.9, 1.2);
                        turret_aim.y = turret_pivot.y + delta_xz * f64::from(solved_pitch.tan());
                    }
                }
            }

            if let Some((target_yaw, target_pitch)) =
                indirect_slew_target.or(v.manual_quadrant_target)
            {
                step_turret_to_angles(
                    &mut v.turret,
                    chassis_rot,
                    target_yaw,
                    target_pitch,
                    &spec.turret,
                    deploy_outcome.deploy_min_pitch_rad,
                    dt,
                    stabilizer_on,
                    firepower.turret_traverse_mult,
                );
            } else {
                step_turret(
                    &mut v.turret,
                    chassis_rot,
                    turret_pivot,
                    turret_aim,
                    &spec.turret,
                    dt,
                    stabilizer_on,
                    firepower.turret_traverse_mult,
                );
                // Prevent ground-level direct aim from cancelling HIMARS launcher_boom deploy lift/stow.
                if let Some(floor) = deploy_outcome.deploy_min_pitch_rad {
                    match v.deploy.phase {
                        DeployPhase::Deploying | DeployPhase::Deployed => {
                            v.turret.pitch_rad =
                                v.turret.pitch_rad.max(old_turret_pitch.min(floor));
                        }
                        DeployPhase::Undeploying => {
                            v.turret.pitch_rad = old_turret_pitch;
                        }
                        DeployPhase::Mobile => {}
                    }
                }
            }
            apply_deploy_pitch_floor(
                &mut v.turret,
                &spec.turret,
                deploy_phase,
                deploy_outcome.deploy_min_pitch_rad,
                dt,
            );
        }
        let turret_changed = wrap_angle_pi(v.turret.yaw_rad - old_turret_yaw).abs() > 1e-5
            || (v.turret.pitch_rad - old_turret_pitch).abs() > 1e-5;
        let check_barrel_block = !v.damage.turret_detached
            && (chassis_changed
                || turret_changed
                || v.barrel_wall_blocked
                || !step_aux.tick_broken.0.is_empty()
                || v.tick_counter <= 2);
        let can_deflect = !v.damage.knocked_out && firepower.turret_traverse_mult > 0.0;
        if check_barrel_block {
            let barrel_query = CachedMcrsVoxelQuery::new(
                McrsWorldVoxelQuery {
                    view: &view,
                    blocks,
                    tick_broken: Some(&step_aux.tick_broken.0),
                },
                &mut voxel_caches,
            );
            match resolve_barrel_block_collision(
                &barrel_query,
                &barrel_obstacles,
                geo,
                spec,
                &mut v,
                old_turret_yaw,
                old_turret_pitch,
                can_deflect,
            ) {
                BarrelBlockOutcome::Clear => {
                    if v.barrel_wall_blocked {
                        v.barrel_clear_time_s += dt;
                        if v.barrel_clear_time_s >= BARREL_CLEAR_RESET_S {
                            v.barrel_wall_blocked = false;
                            v.barrel_clear_time_s = 0.0;
                        }
                    }
                }
                BarrelBlockOutcome::Blocked { thud } => {
                    v.barrel_clear_time_s = 0.0;
                    // Rising-edge thud only: holding barrel pressed against a wall stays silent & steady.
                    if !v.barrel_wall_blocked {
                        v.barrel_wall_blocked = true;
                        if let Some((thud_pos, thud_intensity)) = thud
                            && v.barrel_thud_cooldown_s <= 0.0
                        {
                            v.barrel_thud_cooldown_s = BARREL_THUD_COOLDOWN_S;
                            broadcast_sector0(
                                &mut packets,
                                sessions.iter().copied(),
                                &ServerMessage::VehicleCue(VehicleCueMsg {
                                    vehicle_id: v.id,
                                    kind: VehicleCueKind::BarrelBlockThud,
                                    pos: thud_pos.to_array(),
                                    intensity: thud_intensity,
                                }),
                            );
                        }
                    }
                }
            }
        }
        v.turret_yaw_rate_rad_s = if v.damage.turret_detached {
            0.0
        } else {
            wrap_angle_pi(v.turret.yaw_rad - old_turret_yaw) / dt
        };
        let turret_slew_delta = if v.damage.turret_detached {
            0.0
        } else {
            wrap_angle_pi(v.turret.yaw_rad - old_turret_yaw).abs()
                + (v.turret.pitch_rad - old_turret_pitch).abs()
        };
        let turret_slewing = turret_slew_delta > TURRET_SLEW_BLOOM_EPS_RAD;
        let settle_s = spec
            .indirect_fire
            .as_ref()
            .map_or(2.0, |i| i.aim_settle_time_s)
            .max(0.25);
        if !v.himars_pin_locks.is_empty() {
            let pin_decay = ((HIMARS_PIN_INITIAL_BLOOM - 1.0) / settle_s) * dt;
            for (_, bloom) in &mut v.himars_pin_locks {
                if !bloom.is_finite() {
                    *bloom = 1.0;
                } else {
                    *bloom = (*bloom - pin_decay).max(1.0);
                }
            }
        }
        let indirect_err_floor = indirect_slew_target.map(|(ty, tp)| {
            let yaw_err_deg = wrap_angle_pi(ty - v.turret.yaw_rad).abs().to_degrees();
            let pitch_err_deg = (tp - v.turret.pitch_rad).abs().to_degrees();
            if yaw_err_deg.is_finite() && pitch_err_deg.is_finite() {
                (1.0 + (yaw_err_deg + pitch_err_deg) * AIM_ERR_BLOOM_PER_DEG)
                    .clamp(1.0, MAX_AIM_BLOOM)
            } else {
                1.0
            }
        });
        if hull_moving {
            let hull_rise = (post_horiz_speed * 0.25 + hull_yaw_rate * 1.2) * dt;
            v.aim_bloom = (v.aim_bloom + hull_rise)
                .max(indirect_err_floor.unwrap_or(1.0))
                .clamp(1.0, MAX_AIM_BLOOM);
        } else if let Some(err_floor) = indirect_err_floor {
            let decay = ((MAX_AIM_BLOOM - 1.0) / settle_s) * dt;
            v.aim_bloom = (v.aim_bloom - decay)
                .max(err_floor)
                .clamp(1.0, MAX_AIM_BLOOM);
        } else if turret_slewing {
            let slew_rise = turret_slew_delta * 3.5;
            v.aim_bloom = (v.aim_bloom + slew_rise).clamp(1.0, MAX_AIM_BLOOM);
        } else {
            let decay = ((MAX_AIM_BLOOM - 1.0) / settle_s) * dt;
            v.aim_bloom = (v.aim_bloom - decay).clamp(1.0, MAX_AIM_BLOOM);
        }
        if v.indirect_aim_live_until_s > sim_time
            && !v.damage.knocked_out
            && let Some(requester_entity) = v.indirect_aim_requester
            && let Some(&requester_session) = owner_sessions.get(&requester_entity)
            && let Some(plan) = v.cached_indirect_plan.as_ref()
            && solution_allows_execution(&plan.solution)
        {
            let bloom_delta = (v.aim_bloom - v.last_pushed_aim_bloom).abs();
            let settled_snap = v.aim_bloom <= 1.0001 && v.last_pushed_aim_bloom > 1.0001;
            let interval_ok =
                sim_time - v.last_indirect_solution_push_s >= INDIRECT_BLOOM_PUSH_INTERVAL_S - 1e-4;
            if (bloom_delta >= INDIRECT_BLOOM_PUSH_DELTA || settled_snap) && interval_ok {
                let refreshed = plan.msg_with_bloom(v.aim_bloom);
                send_sector0_to_player(
                    &mut packets,
                    requester_session,
                    &ServerMessage::IndirectSolution(refreshed),
                );
                v.last_pushed_aim_bloom = v.aim_bloom;
                v.last_indirect_solution_push_s = sim_time;
            }
        }
        let has_rcws = spec.weapons.iter().any(|w| w.role == WeaponRole::RcwsMg);
        let rcws_active = has_rcws && rcws_mult > 0.0 && !(unmanned_quiescent && v.turret_settled);
        let mut rcws_obstacles = Vec::new();
        let rcws_clamped_by_self = if rcws_active {
            let rcws_bones = compute_vehicle_bones(geo, spec, &v);
            let rcws_pivot = spec
                .turret
                .rcws_yaw_bone
                .as_deref()
                .or(spec.turret.rcws_pitch_bone.as_deref())
                .and_then(|name| bone_pivot_world(geo, &rcws_bones, name))
                .map(|yaw_p| {
                    let pitch_p = spec
                        .turret
                        .rcws_pitch_bone
                        .as_deref()
                        .and_then(|n| bone_pivot_world(geo, &rcws_bones, n))
                        .unwrap_or(yaw_p);
                    let up = chassis_rot * glam::Vec3::Y;
                    let delta_h = (pitch_p - yaw_p).as_vec3().dot(up);
                    yaw_p + (up * delta_h).as_dvec3()
                })
                .unwrap_or(chassis_pos);
            step_rcws(
                &mut v.turret,
                chassis_rot,
                rcws_pivot,
                rcws_aim,
                &spec.turret,
                dt,
                stabilizer_on,
                rcws_mult,
            );
            let rcws_moved = wrap_angle_pi(v.turret.rcws_yaw_rad - old_rcws_yaw).abs() > 1e-5
                || (v.turret.rcws_pitch_rad - old_rcws_pitch).abs() > 1e-5;
            if rcws_moved || turret_changed || chassis_changed || v.tick_counter <= 2 {
                rcws_obstacles = collect_rcws_self_obstacles(geo, spec, &rcws_bones);
                enforce_rcws_self_clearance(geo, spec, &mut v, &rcws_obstacles)
            } else {
                false
            }
        } else {
            false
        };

        let rcws_changed = wrap_angle_pi(v.turret.rcws_yaw_rad - old_rcws_yaw).abs() > 1e-5
            || (v.turret.rcws_pitch_rad - old_rcws_pitch).abs() > 1e-5;
        v.turret_settled = unmanned_quiescent && !turret_changed && !rcws_changed;

        let mut post_bones: Option<BoneWorldTransforms> = None;

        // ESS (Engine Smoke System): periodic white non-thermal exhaust smoke clouds.
        if v.ess_active {
            v.ess_emit_timer_s = (v.ess_emit_timer_s - dt).max(0.0);
            if v.ess_emit_timer_s <= 0.0 && step_aux.smoke_clouds.0.len() < MAX_ACTIVE_SMOKE_CLOUDS
            {
                v.ess_emit_timer_s = ESS_EMIT_INTERVAL_S;
                let (center, vel) = if let Some(ex) = spec.exhausts.first() {
                    let bones =
                        post_bones.get_or_insert_with(|| compute_vehicle_bones(geo, spec, &v));
                    let mat = bones
                        .get(&ex.parent_bone)
                        .unwrap_or_else(|| glam::Mat4::from_translation(v.chassis.pos.as_vec3()));
                    let p = mat.transform_point3(glam::Vec3::from_array(ex.pos));
                    let d = mat
                        .transform_vector3(glam::Vec3::from_array(ex.dir))
                        .normalize_or_zero();
                    (
                        glam::DVec3::new(f64::from(p.x), f64::from(p.y) + 0.4, f64::from(p.z)),
                        glam::Vec3::new(d.x * 1.4, 0.45, d.z * 1.4),
                    )
                } else {
                    let back = v.chassis.rotation() * glam::Vec3::Z;
                    let half = vehicle_hull_half_extents_m(spec);
                    (
                        v.chassis.pos + (back * (half.z + 0.4)).as_dvec3() + glam::DVec3::Y * 1.2,
                        glam::Vec3::new(back.x * 1.4, 0.45, back.z * 1.4),
                    )
                };
                let cloud_id = step_aux.next_ids.alloc_smoke();
                let msg = SmokeCloudMsg {
                    cloud_id,
                    vehicle_id: v.id,
                    center: center.to_array(),
                    velocity: vel.to_array(),
                    radius_m: 3.4,
                    duration_s: 7.5,
                    blocks_thermal: false,
                };
                step_aux.smoke_clouds.0.push(SmokeCloudEntry {
                    cloud_id,
                    vehicle_id: v.id,
                    center,
                    velocity: vel,
                    radius_m: msg.radius_m,
                    remaining_s: msg.duration_s,
                    blocks_thermal: false,
                });
                broadcast_sector0(
                    &mut packets,
                    sessions.iter().copied(),
                    &ServerMessage::SmokeCloud(msg),
                );
            }
        } else {
            v.ess_emit_timer_s = 0.0;
        }

        let msta_moving_lock = spec.vehicle_class == VehicleClass::Spg
            && spec
                .deploy
                .as_ref()
                .is_some_and(|d| d.kind == DeployKind::RearSpade)
            && post_horiz_speed > 2.0;

        for (idx, w) in spec.weapons.iter().enumerate() {
            let prev_cd = v.weapon_cooldowns_s.get(idx).copied().unwrap_or(0.0);
            if let Some(cd) = v.weapon_cooldowns_s.get_mut(idx) {
                *cd = (*cd - dt).max(0.0);
            }
            let new_cd = v.weapon_cooldowns_s.get(idx).copied().unwrap_or(0.0);
            // Honest ammo reload completion: chamber queued non-empty slot when main reload finishes.
            if w.role.is_primary()
                && prev_cd > 0.0
                && new_cd <= 0.0
                && let Some(next_slot) = v.pick_next_nonempty_slot(v.selected_ammo_slot)
            {
                v.loaded_ammo_slot = next_slot;
                v.selected_ammo_slot = next_slot;
                send_crew_voice(
                    &mut packets,
                    &crew_sessions,
                    v.id,
                    v.chassis.pos,
                    CrewVoiceKind::Loaded,
                );
            }

            // Advance MG belt reload timers and load fresh belt from reserve on completion.
            if w.mag_capacity > 0
                && let Some(rem) = v.mg_reload_remaining_s.get_mut(idx)
                && *rem > 0.0
            {
                *rem = (*rem - dt).max(0.0);
                if *rem <= 0.0 {
                    let reserve = v.mg_reserve_ammo.get(idx).copied().unwrap_or(0);
                    let take = w.mag_capacity.min(reserve);
                    if let Some(mag) = v.mg_mag_ammo.get_mut(idx) {
                        *mag = take;
                    }
                    if let Some(res_slot) = v.mg_reserve_ammo.get_mut(idx) {
                        *res_slot = res_slot.saturating_sub(take);
                    }
                }
            }

            if let Some(heat) = v.barrel_heat.get_mut(idx) {
                step_heat(heat, w.cool_rate_per_sec, dt);
            }

            let indirect_shot = if w.role.is_primary() {
                v.active_indirect_order.as_ref().and_then(|order| {
                    if order.awaiting_deploy {
                        return None;
                    }
                    let shot = order.current_shot()?;
                    let yaw_err = wrap_angle_pi(v.turret.yaw_rad - shot.target_hull_yaw_rad).abs();
                    let pitch_err = (v.turret.pitch_rad - shot.target_pitch_rad).abs();
                    let aligned =
                        yaw_err <= INDIRECT_ALIGN_TOL_RAD && pitch_err <= INDIRECT_ALIGN_TOL_RAD;
                    let time_ready = !order.first_shot_fired
                        || order.elapsed_s + 1e-4 >= shot.delay_from_start_s;
                    (aligned && time_ready).then(|| (shot.clone(), order.shooter_player))
                })
            } else {
                None
            };

            let (wants_fire, can_fire, shooter_entity) = match w.role {
                WeaponRole::MainCannon
                | WeaponRole::ArtilleryHowitzer
                | WeaponRole::MlrsLauncher => (
                    indirect_shot.is_some() || gunner_snap.as_ref().is_some_and(|s| s.fire_primary),
                    firepower.can_fire_main && deploy_outcome.can_fire && !v.pod_reload_active,
                    gunner_snap.as_ref().map(|s| s.player),
                ),
                // Prefer roof/RCWS MG on SPACE; fall back to Coax MG only when the vehicle has no RCWS mount (e.g. Leopard 2A7V).
                WeaponRole::CoaxMg => {
                    let has_rcws = spec.weapons.iter().any(|mw| mw.role == WeaponRole::RcwsMg);
                    if !has_rcws {
                        (
                            gunner_snap.as_ref().is_some_and(|s| s.fire_secondary),
                            firepower.can_fire_secondary,
                            gunner_snap.as_ref().map(|s| s.player),
                        )
                    } else {
                        (false, false, None)
                    }
                }
                WeaponRole::RcwsMg => {
                    if rcws_occupied {
                        (
                            rcws_snap.as_ref().is_some_and(|s| s.fire_primary),
                            !v.damage.knocked_out && !v.damage.turret_detached,
                            rcws_snap.as_ref().map(|s| s.player),
                        )
                    } else {
                        (
                            w.fire_with_secondary_when_unmanned
                                && gunner_snap.as_ref().is_some_and(|s| s.fire_secondary),
                            firepower.can_fire_secondary,
                            gunner_snap.as_ref().map(|s| s.player),
                        )
                    }
                }
            };
            let shooter_player = indirect_shot
                .as_ref()
                .and_then(|(_, sp)| *sp)
                .or_else(|| shooter_entity.and_then(|pe| owner_sessions.get(&pe).copied()));

            let ready_cd = new_cd <= 0.0;
            let ready_heat = v
                .barrel_heat
                .get(idx)
                .is_some_and(BarrelHeatState::can_fire);
            if v.repair_active
                || v.chassis.roll_rad.abs() > 0.95
                || !wants_fire
                || !can_fire
                || !ready_cd
                || !ready_heat
            {
                continue;
            }
            if w.role.is_primary() {
                if msta_moving_lock {
                    continue;
                }
                if is_in_cab_hazard(spec, v.turret.yaw_rad, v.turret.pitch_rad) {
                    if v.cab_hazard_voice_cd_s <= 0.0 {
                        v.cab_hazard_voice_cd_s = CAB_HAZARD_VOICE_COOLDOWN_S;
                        send_crew_voice(
                            &mut packets,
                            &crew_sessions,
                            v.id,
                            v.chassis.pos,
                            CrewVoiceKind::CabHazard,
                        );
                    }
                    continue;
                }
            }
            if !w.role.is_primary() && w.mag_capacity > 0 {
                if v.mg_reload_remaining_s.get(idx).copied().unwrap_or(0.0) > 0.0 {
                    continue;
                }
                let mag_cur = v.mg_mag_ammo.get(idx).copied().unwrap_or(0);
                if mag_cur == 0 {
                    let reserve = v.mg_reserve_ammo.get(idx).copied().unwrap_or(0);
                    if reserve > 0
                        && let Some(rem) = v.mg_reload_remaining_s.get_mut(idx)
                    {
                        *rem = w.mag_reload_s.max(0.5);
                    }
                    continue;
                }
            }
            // Check muzzle transform & RCWS own-tank fire-inhibit BEFORE consuming ammo or starting cooldown.
            let bones = post_bones.get_or_insert_with(|| compute_vehicle_bones(geo, spec, &v));
            let Some(bmat) = bones.get(&w.parent_bone) else {
                continue;
            };
            let fired_rocket_slot = w
                .rocket_pod_grid
                .as_ref()
                .map(|grid| select_next_loaded_rocket_tube(&v, grid));
            let muzzle_local_u = match (w.rocket_pod_grid.as_ref(), fired_rocket_slot) {
                (Some(grid), Some((_, tube_idx))) => rocket_tube_muzzle_u_by_index(grid, tube_idx),
                _ => w.muzzle_pos,
            };
            let origin_f = bmat.transform_point3(glam::Vec3::from_array(muzzle_local_u));
            let dir_f = bmat
                .transform_vector3(glam::Vec3::from_array(w.muzzle_dir))
                .normalize_or_zero();
            if !origin_f.is_finite() || !dir_f.is_finite() || dir_f.length_squared() < 1e-8 {
                continue;
            }
            let muzzle_world = glam::DVec3::new(
                f64::from(origin_f.x),
                f64::from(origin_f.y),
                f64::from(origin_f.z),
            );
            let dir_d =
                glam::DVec3::new(f64::from(dir_f.x), f64::from(dir_f.y), f64::from(dir_f.z));
            let pivot_bone = match w.role {
                WeaponRole::RcwsMg => spec
                    .turret
                    .rcws_pitch_bone
                    .as_deref()
                    .or(spec.turret.rcws_yaw_bone.as_deref())
                    .unwrap_or(&w.parent_bone),
                WeaponRole::MainCannon
                | WeaponRole::CoaxMg
                | WeaponRole::ArtilleryHowitzer
                | WeaponRole::MlrsLauncher => &spec.turret.pitch_bone,
            };
            let pivot_world_opt = bone_pivot_world(geo, bones, pivot_bone);
            if w.role == WeaponRole::RcwsMg {
                if rcws_obstacles.is_empty() {
                    rcws_obstacles = collect_rcws_self_obstacles(geo, spec, bones);
                }
                if rcws_clamped_by_self
                    || pivot_world_opt.is_some_and(|pw| {
                        is_rcws_fire_line_blocked_by_self(
                            geo,
                            &rcws_obstacles,
                            spec,
                            bones,
                            pw,
                            muzzle_world,
                            dir_d,
                        )
                    })
                {
                    continue;
                }
            }

            let fired_main_slot = if w.role.is_primary() {
                let mut slot = v.loaded_ammo_slot;
                if v.per_slot_ammo.get(usize::from(slot)).copied().unwrap_or(0) == 0 {
                    let Some(fallback) = v.pick_next_nonempty_slot(v.selected_ammo_slot) else {
                        continue;
                    };
                    slot = fallback;
                    v.loaded_ammo_slot = fallback;
                }
                if !v.damage.consume_main_ammo() {
                    continue;
                }
                if let Some(count) = v.per_slot_ammo.get_mut(usize::from(slot)) {
                    *count = count.saturating_sub(1);
                }
                slot
            } else {
                if w.mag_capacity > 0
                    && let Some(mag) = v.mg_mag_ammo.get_mut(idx)
                {
                    *mag = mag.saturating_sub(1);
                    if *mag == 0
                        && v.mg_reserve_ammo.get(idx).copied().unwrap_or(0) > 0
                        && let Some(rem) = v.mg_reload_remaining_s.get_mut(idx)
                    {
                        *rem = w.mag_reload_s.max(0.5);
                    }
                }
                0
            };
            let shell_id = match w.role {
                WeaponRole::MainCannon
                | WeaponRole::ArtilleryHowitzer
                | WeaponRole::MlrsLauncher => w
                    .ammo_ids
                    .get(usize::from(fired_main_slot))
                    .or_else(|| w.ammo_ids.first()),
                WeaponRole::CoaxMg | WeaponRole::RcwsMg => w.ammo_ids.first(),
            };
            let Some(shell) = shell_id.and_then(|id| spec.find_shell(id)) else {
                continue;
            };

            if let Some((fired_seq, tube_idx)) = fired_rocket_slot {
                if tube_idx < 64 {
                    v.rocket_tube_mask &= !(1_u64 << tube_idx);
                }
                v.rocket_fire_seq = fired_seq.wrapping_add(1);
                v.last_fire_s = (v.tick_counter as f32) * FIXED_TICK_DT_S;
                v.passive_reload_accum_s = 0.0;
                if !v.pod_reload_active {
                    v.pod_reload_progress = 0.0;
                }
            }

            // Barrel-in-wall guard: raycast from gun pivot to muzzle so barrels poked into solid
            // walls detonate at the wall entry face instead of shooting through walls.
            let mut spawn_origin = muzzle_world;
            if let Some(pivot_world) = pivot_world_opt {
                let seg = muzzle_world - pivot_world;
                let seg_len = seg.length();
                if seg_len > 0.1 {
                    let seg_dir = seg / seg_len;
                    if let Some(hit) = raycast_voxels(
                        &view,
                        blocks,
                        Some(&step_aux.tick_broken.0),
                        pivot_world,
                        seg_dir,
                        seg_len,
                    ) {
                        spawn_origin = hit.pos - seg_dir * hit.dist.min(0.05);
                    }
                }
            }

            let mrsi_burst_cd = if w.role.is_primary()
                && indirect_shot.is_some()
                && v.active_indirect_order
                    .as_ref()
                    .is_some_and(|o| o.is_mrsi && o.has_more_after_current())
                && let Some(ind) = spec.indirect_fire.as_ref()
                && ind.mrsi_burst_reload_s > 0.0
            {
                Some((ind.mrsi_burst_reload_s * firepower.reload_time_mult).max(0.5))
            } else {
                None
            };
            let cooldown = match w.role {
                WeaponRole::MainCannon
                | WeaponRole::ArtilleryHowitzer
                | WeaponRole::MlrsLauncher => mrsi_burst_cd.unwrap_or_else(|| {
                    (w.reload_time_s * firepower.reload_time_mult).max(60.0 / w.rpm.max(1.0))
                }),
                WeaponRole::CoaxMg | WeaponRole::RcwsMg => 60.0 / w.rpm.max(1.0),
            };
            if let Some(cd) = v.weapon_cooldowns_s.get_mut(idx) {
                *cd = cooldown;
            }
            if let Some(heat) = v.barrel_heat.get_mut(idx) {
                add_shot_heat(heat, w.heat_per_shot);
            }

            let shot_seed = u64::from(v.id)
                .wrapping_mul(1024)
                .wrapping_add(u64::from(v.tick_counter))
                .wrapping_add(v.rocket_fire_seq as u64);
            let mut spawn_shell = shell.clone();
            let mut fire_dir = dir_d;
            let mut charge_recoil_scale = 1.0_f32;
            if w.role.is_primary() && !spawn_shell.propellant_charges.is_empty() {
                let charge_idx = if let Some((ref s, _)) = indirect_shot {
                    s.charge_index
                } else if spawn_shell.rocket_motor.is_some() {
                    // Direct manual MLRS fire always uses the full-boost rocket stage (last).
                    spawn_shell.propellant_charges.len().saturating_sub(1) as u8
                } else {
                    v.active_charge_index
                };
                if let Some(charge) = spawn_shell
                    .propellant_charges
                    .get(usize::from(charge_idx))
                    .or_else(|| spawn_shell.propellant_charges.last())
                {
                    let charge_v0 = charge.muzzle_velocity_mps;
                    spawn_shell.muzzle_velocity_mps = charge_v0;
                    spawn_shell.rocket_motor =
                        sector0_ballistics::indirect_solver::scaled_rocket_motor(shell, charge_v0);
                    charge_recoil_scale = charge.recoil_scale.clamp(0.1, 2.0);
                    v.active_charge_index = charge_idx
                        .min(spawn_shell.propellant_charges.len().saturating_sub(1) as u8);
                }
            }
            // Stabilize unguided indirect salvo launch direction against chassis suspension recoil rock.
            if w.role.is_primary()
                && let Some((ref shot, _)) = indirect_shot
                && !shot.guided
            {
                let base_world_yaw = if shot.target_world_yaw_rad.is_finite() {
                    shot.target_world_yaw_rad
                } else {
                    v.chassis.yaw_rad + shot.target_hull_yaw_rad
                };
                let (launch_yaw, launch_pitch) =
                    refine_indirect_muzzle_angles(spec, shell, spawn_origin, shot, base_world_yaw);
                fire_dir = aim_dir_from_yaw_pitch(launch_yaw, launch_pitch);
            }

            if w.role.has_barrel_recoil() {
                if firepower.barrel_ruptured {
                    spawn_shell.muzzle_velocity_mps *= 0.15;
                    spawn_shell.pen_0deg_mm *= 0.12;
                    spawn_shell.pen_60deg_mm *= 0.12;
                    fire_dir = apply_barrel_scatter(fire_dir, 12.0, shot_seed);
                    // Ruptured barrel misfire damages our own breech (-45 HP).
                    for m in &mut v.damage.modules {
                        if m.kind == ModuleKind::Breech && m.hp > 0.0 {
                            m.hp = (m.hp - 45.0).max(0.0);
                            if m.hp <= 0.0 {
                                m.destroyed = true;
                            }
                            break;
                        }
                    }
                    broadcast_sector0(
                        &mut packets,
                        sessions.iter().copied(),
                        &ServerMessage::VehicleCue(VehicleCueMsg {
                            vehicle_id: v.id,
                            kind: VehicleCueKind::BarrelBlockThud,
                            pos: muzzle_world.to_array(),
                            intensity: 1.0,
                        }),
                    );
                    send_crew_voice(
                        &mut packets,
                        &crew_sessions,
                        v.id,
                        v.chassis.pos,
                        CrewVoiceKind::BarrelDamaged,
                    );
                } else if firepower.barrel_hp_ratio < 0.5 {
                    fire_dir = apply_barrel_scatter(fire_dir, 1.8, shot_seed);
                }
            }

            if w.role.is_primary() {
                if let Some((ref shot, _)) = indirect_shot
                    && !shot.guided
                    && let Some(ind) = spec.indirect_fire.as_ref()
                {
                    if let Some((az_mrad, el_mrad)) = shot.disp_scale_override {
                        fire_dir =
                            apply_indirect_dispersion(fire_dir, az_mrad, el_mrad, 1.0, shot_seed);
                    } else {
                        let locked_bloom = v
                            .active_indirect_order
                            .as_ref()
                            .map_or(v.aim_bloom, |o| o.locked_aim_bloom);
                        let disp_mult = locked_bloom * deploy_outcome.dispersion_mult;
                        fire_dir = apply_indirect_dispersion(
                            fire_dir,
                            ind.base_dispersion_mrad[0],
                            ind.base_dispersion_mrad[1],
                            disp_mult,
                            shot_seed,
                        );
                    }
                }
                if indirect_shot.is_none() {
                    v.aim_bloom = (v.aim_bloom + 0.65).clamp(1.0, MAX_AIM_BLOOM);
                }

                let base_recoil = w.recoil_impulse_kn_s.unwrap_or_else(|| {
                    (spawn_shell.mass_kg * spawn_shell.muzzle_velocity_mps * 1.45 / 1000.0)
                        .clamp(12.0, 48.0)
                });
                // MLRS rocket booster ignition kicks the launcher frame noticeably even on short-range rings.
                let eff_charge_recoil = if matches!(w.role, WeaponRole::MlrsLauncher) {
                    charge_recoil_scale.max(0.75)
                } else {
                    charge_recoil_scale
                };
                let recoil_kn_s =
                    (base_recoil * eff_charge_recoil * (1.0 - deploy_outcome.recoil_reduction))
                        .max(0.0);
                if recoil_kn_s > 0.01 {
                    apply_recoil_impulse(&mut v.chassis, spec, muzzle_world, dir_f, recoil_kn_s);
                }

                if let Some(bb_def) = spec
                    .indirect_fire
                    .as_ref()
                    .and_then(|i| i.backblast.as_ref())
                {
                    let bb_local_pos = if w.rocket_pod_grid.is_some() {
                        [muzzle_local_u[0], muzzle_local_u[1], bb_def.pos[2]]
                    } else {
                        bb_def.pos
                    };
                    if let Some(bb) =
                        PendingBackblast::from_def_with_pos(v.id, bones, bb_def, bb_local_pos, 1.0)
                        && let Some(pending_bb) = step_aux.pending_backblasts.as_deref_mut()
                    {
                        pending_bb.0.push(bb);
                    }
                }
            }

            // Only arm guided-shell autopilot for an actual indirect fire order or valid LRF lock —
            // never guide direct-fire artillery shots toward an arbitrary 400 m sky projection point.
            let active_guidance = if spawn_shell.guidance.is_some() {
                let guided_target = if let Some((ref shot, _)) = indirect_shot {
                    Some((shot.target_world, shot.expected_flight_time_s))
                } else if let Some(lrf_hit) = aligned_lrf_hit {
                    let est_tof = ((lrf_hit - spawn_origin).length() as f32
                        / spawn_shell.muzzle_velocity_mps.max(20.0))
                    .clamp(1.0, 45.0);
                    Some((lrf_hit, est_tof))
                } else {
                    None
                };
                guided_target.and_then(|(target_world, expected_tof)| {
                    let pin_bloom = indirect_shot
                        .as_ref()
                        .map_or(1.0, |(shot, _)| shot.pin_bloom);
                    build_active_guidance(
                        &spawn_shell,
                        target_world,
                        expected_tof,
                        shot_seed,
                        pin_bloom,
                    )
                })
            } else {
                None
            };

            let shell_caliber_mm = spawn_shell.caliber_mm;
            let mut spawn_req = PendingProjectileSpawn::from_shell(
                v.id,
                shooter_player,
                spawn_shell,
                spawn_origin,
                fire_dir,
                shot_seed,
            );
            spawn_req.owner_team_id = v.team_id;
            spawn_req.guidance = active_guidance;
            projectiles.write(spawn_req);

            if w.role.is_primary()
                && w.role != WeaponRole::MlrsLauncher
                && shell_caliber_mm >= 100.0
            {
                let has_muzzle_brake = w.role == WeaponRole::ArtilleryHowitzer;
                let base_tnt = muzzle_blast_tnt_eq_kg(shell_caliber_mm, has_muzzle_brake);
                let tnt_eq_kg = (base_tnt * charge_recoil_scale.clamp(0.35, 1.0)).max(0.05);
                broadcast_sector0(
                    &mut packets,
                    sessions.iter().copied(),
                    &ServerMessage::BlastWaveEvent(BlastWaveEventMsg {
                        origin: spawn_origin.to_array(),
                        tnt_eq_kg,
                        dir: dir_f.to_array(),
                        directivity: 0.65,
                        source_kind: BLAST_SOURCE_CANNON_MUZZLE,
                        max_radius_m: 95.0,
                        emitted_tick: v.tick_counter,
                    }),
                );
                step_aux.blast_waves.write(BlastWaveNotification {
                    origin: spawn_origin,
                    tnt_eq_kg,
                    dir: dir_f,
                    directivity: 0.65,
                    source_kind: BLAST_SOURCE_CANNON_MUZZLE,
                    max_radius_m: 95.0,
                });
            }

            if w.role.is_primary() && indirect_shot.is_some() {
                let mut emit_salvo_away = false;
                let mut completed_mrsi = false;
                let mut clear_order = false;
                if let Some(order) = v.active_indirect_order.as_mut() {
                    if !order.first_shot_fired {
                        order.first_shot_fired = true;
                        order.elapsed_s = 0.0;
                        emit_salvo_away = order.is_mrsi || order.is_salvo;
                    }
                    order.next_shot_index += 1;
                    if let Some(next_s) = order.current_shot() {
                        order.next_shot_delay_s = next_s.delay_from_start_s;
                    } else {
                        completed_mrsi = order.is_mrsi;
                        clear_order = true;
                    }
                }
                if emit_salvo_away {
                    send_crew_voice(
                        &mut packets,
                        &crew_sessions,
                        v.id,
                        v.chassis.pos,
                        CrewVoiceKind::SalvoAway,
                    );
                }
                if completed_mrsi {
                    v.mrsi_cooldown_s = MRSI_COOLDOWN_S;
                }
                if clear_order {
                    v.active_indirect_order = None;
                    v.aim_bloom = (v.aim_bloom + 0.65).clamp(1.0, MAX_AIM_BLOOM);
                }
            }
        }

        // Burning knocked-out wrecks periodically pop/cook-off with spark fountains every 2.5..5.0 s.
        if v.damage.knocked_out && v.damage.fuel_fire_active {
            v.wreck_cookoff_timer_s = (v.wreck_cookoff_timer_s - dt).max(0.0);
            if v.wreck_cookoff_timer_s <= 0.0 {
                let hash = u64::from(v.id)
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(u64::from(v.tick_counter));
                let frac = ((hash >> 24) & 0xFF) as f32 / 255.0;
                v.wreck_cookoff_timer_s = 2.5 + frac * 2.5;
                let pop_pos = v.chassis.pos + glam::DVec3::new(0.0, 1.9, 0.0);
                broadcast_sector0(
                    &mut packets,
                    sessions.iter().copied(),
                    &ServerMessage::VehicleCue(VehicleCueMsg {
                        vehicle_id: v.id,
                        kind: VehicleCueKind::CookoffPop,
                        pos: pop_pos.to_array(),
                        intensity: 0.85,
                    }),
                );
            }
        }

        let damage_events = step_damage_timers(&mut v.damage, dt);
        if damage_events.detach_turret {
            let cookoff_seed = u64::from(v.id)
                .wrapping_mul(4099)
                .wrapping_add(u64::from(v.tick_counter));
            crate::ballistics_plugin::detach_vehicle_turret(
                &mut v,
                &catalog,
                &mut packets,
                &sessions,
                cookoff_seed,
            );
            let ring_pos = v.chassis.pos + glam::DVec3::new(0.0, 1.85, 0.0);
            broadcast_sector0(
                &mut packets,
                sessions.iter().copied(),
                &ServerMessage::ProjectileImpact(ProjectileImpactMsg {
                    projectile_id: 0,
                    pos: ring_pos.to_array(),
                    normal: [0.0, 1.0, 0.0],
                    kind: ImpactKind::TurretToss,
                    hit_vehicle_id: Some(v.id),
                    in_dir: [0.0, 1.0, 0.0],
                    caliber_mm: 125.0,
                    tnt_eq_kg: 12.0,
                }),
            );
        }
        if damage_events.knocked_out_now {
            for (&player_entity, &occ_veh) in &seated_entities {
                if occ_veh == veh_entity {
                    med_damage.write(PlayerMedicalDamageEvent {
                        player: player_entity,
                        hit: AnatomicalHit::default_for(BodyZone::Thorax),
                        damage: if damage_events.detach_turret {
                            220.0
                        } else {
                            85.0
                        },
                        cause: if damage_events.detach_turret {
                            DamageCause::Blast
                        } else {
                            DamageCause::VehicleInterior
                        },
                        caliber_mm: 0.0,
                        overpressure_kpa: if damage_events.detach_turret {
                            800.0
                        } else {
                            0.0
                        },
                        blast_dist_m: if damage_events.detach_turret {
                            1.0
                        } else {
                            10.0
                        },
                        impulse: [
                            0.0,
                            if damage_events.detach_turret {
                                6.5
                            } else {
                                2.0
                            },
                            0.0,
                        ],
                        ballistic_wound: None,
                        shrapnel_rng_unit: None,
                    });
                }
            }
        }
        if let Some(mut detached) = v.detached_turret {
            if !is_pos_chunk_loaded(&view, detached.pos) {
                continue;
            }
            let was_resting = detached.resting;
            // Wake perched turret immediately when its own knocked-out hull is shoved/bulldozed.
            if detached.resting && v.chassis.vel.length_squared() > 0.04 {
                detached.resting = false;
            }
            let query = CachedMcrsVoxelQuery::new(
                McrsWorldVoxelQuery {
                    view: &view,
                    blocks,
                    tick_broken: Some(&step_aux.tick_broken.0),
                },
                &mut voxel_caches,
            );
            step_detached_turret_with_obstacles(&mut detached, &query, &hull_obstacles, dt);
            v.detached_turret = Some(detached);
            // Periodically sync moving detached turret pose after hull/obstacle bounces or on landing.
            if (!was_resting && (detached.resting || (*tick_seq).is_multiple_of(4)))
                || (!detached.resting && (*tick_seq).is_multiple_of(4))
            {
                broadcast_sector0(
                    &mut packets,
                    sessions.iter().copied(),
                    &ServerMessage::TurretDetach(TurretDetachMsg {
                        vehicle_id: v.id,
                        pos: detached.pos.to_array(),
                        linear_vel: detached.linear_vel.to_array(),
                        angular_vel: detached.angular_vel.to_array(),
                        yaw_rad: detached.yaw_rad,
                        pitch_rad: detached.pitch_rad,
                        roll_rad: detached.roll_rad,
                    }),
                );
            }
        }
    }

    // 2) Pairwise Tank-vs-Tank OBB SAT ramming + Tank-vs-Detached-Turret pushing.
    let mut synced_turrets: Vec<(u32, DetachedTurretState)> = Vec::new();
    let mut combos = vehicles.iter_combinations_mut();
    while let Some([(_, mut va), (_, mut vb)]) = combos.fetch_next() {
        if let (Some(spec_a), Some(spec_b)) = (catalog.get(&va.spec_id), catalog.get(&vb.spec_id)) {
            if let Some(ram) = resolve_tank_pair_obb_collision(
                &mut va,
                spec_a,
                &mut vb,
                spec_b,
                &view,
                blocks,
                &step_aux.tick_broken.0,
                dt,
            ) {
                if let Some((veh_id, pos, intensity)) = ram.clang {
                    broadcast_sector0(
                        &mut packets,
                        sessions.iter().copied(),
                        &ServerMessage::VehicleCue(VehicleCueMsg {
                            vehicle_id: veh_id,
                            kind: VehicleCueKind::BarrelBlockThud,
                            pos: pos.to_array(),
                            intensity,
                        }),
                    );
                }
                for (veh_id, pos) in ram.track_snaps.into_iter().flatten() {
                    broadcast_sector0(
                        &mut packets,
                        sessions.iter().copied(),
                        &ServerMessage::VehicleCue(VehicleCueMsg {
                            vehicle_id: veh_id,
                            kind: VehicleCueKind::TrackSnap,
                            pos: pos.to_array(),
                            intensity: 1.0,
                        }),
                    );
                }
            }
            // Live/moving tank A vs tank B's detached turret.
            if let Some(mut dt_b) = vb.detached_turret {
                let ca = &mut va.chassis;
                let rot_a = ca.rotation();
                let half_a = vehicle_hull_half_extents_m(spec_a);
                if resolve_vehicle_vs_detached_turret(
                    &mut ca.pos,
                    rot_a,
                    half_a,
                    spec_a.mobility.mass_tons,
                    &mut ca.vel,
                    &mut ca.angular_vel,
                    &mut dt_b,
                ) {
                    vb.detached_turret = Some(dt_b);
                    synced_turrets.push((vb.id, dt_b));
                }
            }
            // Live/moving tank B vs tank A's detached turret.
            if let Some(mut dt_a) = va.detached_turret {
                let cb = &mut vb.chassis;
                let rot_b = cb.rotation();
                let half_b = vehicle_hull_half_extents_m(spec_b);
                if resolve_vehicle_vs_detached_turret(
                    &mut cb.pos,
                    rot_b,
                    half_b,
                    spec_b.mobility.mass_tons,
                    &mut cb.vel,
                    &mut cb.angular_vel,
                    &mut dt_a,
                ) {
                    va.detached_turret = Some(dt_a);
                    synced_turrets.push((va.id, dt_a));
                }
            }
        }
    }
    for (veh_id, dt_state) in synced_turrets {
        broadcast_sector0(
            &mut packets,
            sessions.iter().copied(),
            &ServerMessage::TurretDetach(TurretDetachMsg {
                vehicle_id: veh_id,
                pos: dt_state.pos.to_array(),
                linear_vel: dt_state.linear_vel.to_array(),
                angular_vel: dt_state.angular_vel.to_array(),
                yaw_rad: dt_state.yaw_rad,
                pitch_rad: dt_state.pitch_rad,
                roll_rad: dt_state.roll_rad,
            }),
        );
    }

    // 3) Tank-vs-Walking-Player OBB collision (synced hull deck heights + strictly horizontal turret pushout).
    let walking_player_positions: Vec<glam::DVec3> = players
        .iter()
        .filter(|(_, _, _, _, occ, med, _, _, _)| {
            occ.is_none() && !med.is_some_and(|m| m.0.life_state == LifeState::Dead)
        })
        .map(|(_, _, tf, _, _, _, _, _, _)| {
            glam::DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z)
        })
        .collect();

    if !walking_player_positions.is_empty() {
        let vehicle_snapshots: Vec<VehicleCollisionSnapshot> = vehicles
            .iter()
            .filter_map(|(_, v)| {
                let near_player = walking_player_positions.iter().any(|p| {
                    let dx = v.chassis.pos.x - p.x;
                    let dz = v.chassis.pos.z - p.z;
                    if dx * dx + dz * dz <= 18.0 * 18.0 {
                        return true;
                    }
                    v.detached_turret.is_some_and(|dt_s| {
                        let ddx = dt_s.pos.x - p.x;
                        let ddz = dt_s.pos.z - p.z;
                        ddx * ddx + ddz * ddz <= 14.0 * 14.0
                    })
                });
                if !near_player {
                    return None;
                }
                let spec = catalog.get(&v.spec_id)?;
                let geo = catalog.geo(&v.spec_id);
                let turret_envelope = catalog.turret_envelope(&v.spec_id);
                let barrel = geo.and_then(|g| vehicle_barrel_sweep_segment(g, spec, v));
                let u_per_m = spec.units_per_meter.max(1.0);
                Some(VehicleCollisionSnapshot {
                    pos: v.chassis.pos,
                    rot: v.chassis.rotation(),
                    vel: v.chassis.vel.as_vec3(),
                    angular_vel: v.chassis.angular_vel,
                    half: vehicle_hull_half_extents_m(spec),
                    left_track: TrackBand::from_spec_side(spec, WheelSide::Left, u_per_m),
                    right_track: TrackBand::from_spec_side(spec, WheelSide::Right, u_per_m),
                    turret_yaw_rad: v.turret.yaw_rad,
                    turret_detached: v.damage.turret_detached,
                    turret_envelope,
                    barrel,
                    detached_turret: v.detached_turret,
                })
            })
            .collect();

        for (p_entity, _, mut tf, _, occ, med, posture, stance, _) in &mut players {
            if occ.is_some() || med.is_some_and(|m| m.0.life_state == LifeState::Dead) {
                continue;
            }
            let is_prone_or_down = med
                .is_some_and(|m| matches!(m.0.life_state, LifeState::Downed { .. }))
                || posture.is_some_and(|p| p.is_immobilized())
                || stance.is_some_and(|s| s.controller.current == sector0_weapons::PlayerStance::Prone);
            let player_h = if is_prone_or_down { 0.65_f32 } else { 1.80_f32 };

            for snap in &vehicle_snapshots {
                // 3a) Physical cannon barrel collision runs BEFORE hull-OBB early-out because the main
                // barrel protrudes ~2.2 m beyond the hull bounding box.
                if let Some(barrel) = snap.barrel {
                    let p_cur =
                        glam::DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z);
                    let (q, _) = closest_point_on_segment_xz(barrel.start, barrel.end, p_cur);
                    let half_y = if player_h >= 1.5 {
                        f64::from(BARREL_ENTITY_HALF_Y_M)
                    } else {
                        f64::from(BARREL_COLLISION_RADIUS_M)
                    };
                    if q.y + half_y >= p_cur.y && q.y - half_y <= p_cur.y + f64::from(player_h) {
                        let dx = p_cur.x - q.x;
                        let dz = p_cur.z - q.z;
                        let dist = dx.hypot(dz);
                        let contact_r = f64::from(BARREL_COLLISION_RADIUS_M + PLAYER_HALF_WIDTH_M);
                        if dist < contact_r {
                            let r_chassis = (q - snap.pos).as_vec3();
                            let r_turret = (q - barrel.turret_pivot).as_vec3();
                            let turret_up = snap.rot * glam::Vec3::Y;
                            let v_barrel = snap.vel
                                + snap.angular_vel.cross(r_chassis)
                                + (turret_up * barrel.turret_yaw_rate_rad_s).cross(r_turret);
                            let v_horiz = glam::Vec3::new(v_barrel.x, 0.0, v_barrel.z);
                            let sweep_speed = v_horiz.length();

                            let push_n = if dist > 1e-4 {
                                glam::Vec3::new((dx / dist) as f32, 0.0, (dz / dist) as f32)
                            } else if sweep_speed > 0.05 {
                                v_horiz / sweep_speed
                            } else {
                                let b_dir = (barrel.end - barrel.start).as_vec3();
                                glam::Vec3::new(-b_dir.z, 0.0, b_dir.x).normalize_or(glam::Vec3::X)
                            };
                            let sweep_dir = if sweep_speed > 0.25 {
                                let v_dir = v_horiz / sweep_speed;
                                (v_dir * 0.72 + push_n * 0.28).normalize_or(push_n)
                            } else {
                                push_n
                            };
                            let push_out = (contact_r - dist + 0.04)
                                + f64::from((sweep_speed * dt * 1.35).min(0.42));
                            let pushed = glam::DVec3::new(
                                p_cur.x + f64::from(sweep_dir.x) * push_out,
                                p_cur.y,
                                p_cur.z + f64::from(sweep_dir.z) * push_out,
                            );
                            if is_two_block_dismount_clear(
                                &view,
                                blocks,
                                &step_aux.tick_broken.0,
                                pushed,
                            ) {
                                tf.set_if_neq(
                                    tf.with_translation(DVec3::new(pushed.x, pushed.y, pushed.z)),
                                );
                            }
                            if sweep_speed >= BARREL_PLAYER_KNOCK_MIN_SPEED_MPS {
                                let ready_tick =
                                    impact_cooldowns.get(&p_entity).copied().unwrap_or(0);
                                if *tick_seq >= ready_tick {
                                    impact_cooldowns.insert(
                                        p_entity,
                                        tick_seq.wrapping_add(PLAYER_IMPACT_COOLDOWN_TICKS),
                                    );
                                    med_damage.write(PlayerMedicalDamageEvent {
                                        player: p_entity,
                                        hit: AnatomicalHit::default_for(BodyZone::Thorax),
                                        damage: (sweep_speed * 4.5).clamp(8.0, 20.0),
                                        cause: DamageCause::BluntImpact,
                                        caliber_mm: 0.0,
                                        overpressure_kpa: 0.0,
                                        blast_dist_m: 100.0,
                                        impulse: (sweep_dir * sweep_speed.clamp(2.5, 6.0)
                                            + glam::Vec3::Y * 1.2)
                                            .to_array(),
                                        ballistic_wound: None,
                                        shrapnel_rng_unit: None,
                                    });
                                }
                            }
                        }
                    }
                }

                // 3a-bis) Solid detached blown-off turret OBB collision for walking players.
                if let Some(dt_state) = snap.detached_turret {
                    let p_cur =
                        glam::DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z);
                    let dt_rot = dt_state.rotation();
                    let dt_center = dt_state.pos + (dt_rot * TURRET_OBB_CENTER).as_dvec3();
                    let p_dt = dt_rot.inverse() * (p_cur - dt_center).as_vec3();
                    let ex_dt = TURRET_OBB_HALF.x + PLAYER_HALF_WIDTH_M;
                    let ez_dt = TURRET_OBB_HALF.z + PLAYER_HALF_WIDTH_M;
                    if p_dt.x.abs() < ex_dt
                        && p_dt.z.abs() < ez_dt
                        && p_dt.y < TURRET_OBB_HALF.y + 0.15
                        && p_dt.y + player_h > -TURRET_OBB_HALF.y
                    {
                        let pen_x = ex_dt - p_dt.x.abs();
                        let pen_z = ez_dt - p_dt.z.abs();
                        let (loc_n, push_d) = if pen_x <= pen_z {
                            let sx = if p_dt.x >= 0.0 { 1.0 } else { -1.0 };
                            (glam::Vec3::new(sx, 0.0, 0.0), pen_x + 0.02)
                        } else {
                            let sz = if p_dt.z >= 0.0 { 1.0 } else { -1.0 };
                            (glam::Vec3::new(0.0, 0.0, sz), pen_z + 0.02)
                        };
                        let world_n = dt_rot * loc_n;
                        let horiz_n =
                            glam::Vec3::new(world_n.x, 0.0, world_n.z).normalize_or_zero();
                        if horiz_n.length_squared() > 0.5 {
                            tf.set_if_neq(tf.with_translation(DVec3::new(
                                p_cur.x + f64::from(horiz_n.x * push_d),
                                p_cur.y,
                                p_cur.z + f64::from(horiz_n.z * push_d),
                            )));
                        }
                    }
                }

                let hull_base_top = snap.half.y * 2.0 + 0.15;
                let p_world =
                    glam::DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z);
                let inv_rot = snap.rot.inverse();
                let p_local = inv_rot * (p_world - snap.pos).as_vec3();

                let ex = snap.half.x + PLAYER_HALF_WIDTH_M;
                let ez = snap.half.z + PLAYER_HALF_WIDTH_M;
                if p_local.x.abs() >= ex
                    || p_local.z.abs() >= ez
                    || p_local.y > 2.95
                    || p_local.y + player_h <= -0.1
                {
                    continue;
                }

                // Dynamic stepped deck support heights proportional to spec hull height (matching client VehicleCollisionHelper).
                let support_y = if p_local.z < -0.60 * snap.half.z {
                    hull_base_top * 0.72
                } else if p_local.z > 0.53 * snap.half.z {
                    hull_base_top * 1.02
                } else {
                    hull_base_top * 0.88
                };
                let on_hull_deck = p_local.y >= support_y - 0.16 && p_local.y <= support_y + 0.35;

                // Evaluate turret envelope separately: players pushing against the turret side from
                // the hull deck are pushed STRICTLY HORIZONTALLY (never lifted vertically onto the turret).
                let mut on_turret_roof = false;
                let mut turret_horiz_push: Option<glam::Vec3> = None;
                if !snap.turret_detached
                    && let Some((t_pivot, t_min, t_max)) = snap.turret_envelope
                {
                    let t_rot = glam::Quat::from_rotation_y(snap.turret_yaw_rad);
                    let p_turret = t_rot.inverse() * (p_local - t_pivot) + t_pivot;
                    let tx_min = t_min.x - PLAYER_HALF_WIDTH_M;
                    let tx_max = t_max.x + PLAYER_HALF_WIDTH_M;
                    let tz_min = t_min.z - PLAYER_HALF_WIDTH_M;
                    let tz_max = t_max.z + PLAYER_HALF_WIDTH_M;
                    let in_turret_xz = p_turret.x > tx_min
                        && p_turret.x < tx_max
                        && p_turret.z > tz_min
                        && p_turret.z < tz_max;
                    if in_turret_xz {
                        if p_local.y >= t_max.y - 0.16 && p_local.y <= t_max.y + 0.40 {
                            on_turret_roof = true;
                        } else if p_local.y < t_max.y - 0.16
                            && p_local.y + player_h > t_min.y + 0.05
                        {
                            let pen_neg_x = p_turret.x - tx_min;
                            let pen_pos_x = tx_max - p_turret.x;
                            let pen_neg_z = p_turret.z - tz_min;
                            let pen_pos_z = tz_max - p_turret.z;
                            let candidates = [
                                (pen_neg_x, glam::Vec3::NEG_X),
                                (pen_pos_x, glam::Vec3::X),
                                (pen_neg_z, glam::Vec3::NEG_Z),
                                (pen_pos_z, glam::Vec3::Z),
                            ];
                            if let Some((min_pen, local_axis)) =
                                candidates.into_iter().min_by(|a, b| a.0.total_cmp(&b.0))
                            {
                                let world_n = snap.rot * (t_rot * local_axis);
                                let horiz_n =
                                    glam::Vec3::new(world_n.x, 0.0, world_n.z).normalize_or_zero();
                                if horiz_n.length_squared() > 0.5 {
                                    turret_horiz_push = Some(horiz_n * (min_pen + 0.02));
                                }
                            }
                        }
                    }
                }

                if on_hull_deck || on_turret_roof {
                    let mut target_x = tf.translation.x;
                    let mut target_y = tf.translation.y;
                    let mut target_z = tf.translation.z;
                    if on_hull_deck && turret_horiz_push.is_none() && p_local.y < support_y {
                        let deck_world = snap.pos
                            + (snap.rot * glam::Vec3::new(p_local.x, support_y, p_local.z))
                                .as_dvec3();
                        target_x = deck_world.x;
                        target_y = deck_world.y;
                        target_z = deck_world.z;
                    }
                    if let Some(push) = turret_horiz_push {
                        target_x += f64::from(push.x);
                        target_z += f64::from(push.z);
                    }
                    let carry_dx = f64::from(snap.vel.x * dt);
                    let carry_dz = f64::from(snap.vel.z * dt);
                    if carry_dx.hypot(carry_dz) > 1e-4 {
                        let carried =
                            glam::DVec3::new(target_x + carry_dx, target_y, target_z + carry_dz);
                        if is_two_block_dismount_clear(
                            &view,
                            blocks,
                            &step_aux.tick_broken.0,
                            carried,
                        ) {
                            target_x = carried.x;
                            target_z = carried.z;
                        }
                    }
                    tf.set_if_neq(tf.with_translation(DVec3::new(target_x, target_y, target_z)));
                } else if let Some(push) = turret_horiz_push {
                    // Mid-air alongside turret wall: push strictly horizontally, never upward onto turret roof.
                    let pushed = DVec3::new(
                        tf.translation.x + f64::from(push.x),
                        tf.translation.y,
                        tf.translation.z + f64::from(push.z),
                    );
                    tf.set_if_neq(tf.with_translation(pushed));
                } else if p_local.y < support_y - 0.16 {
                    let veh_speed = snap.vel.length();
                    let margin = if is_prone_or_down {
                        PLAYER_HALF_WIDTH_M
                    } else {
                        0.18
                    };
                    let in_y = p_local.y >= -0.80 && p_local.y <= 1.25;
                    let hit_left = in_y && snap.left_track.contains_xz(p_local.x, p_local.z, margin);
                    let hit_right =
                        in_y && snap.right_track.contains_xz(p_local.x, p_local.z, margin);
                    let in_track = hit_left || hit_right;
                    if in_track
                        && ((is_prone_or_down && veh_speed >= 0.35)
                            || (veh_speed >= 2.0 && p_local.y < 0.85))
                    {
                        let ready_tick = impact_cooldowns.get(&p_entity).copied().unwrap_or(0);
                        if *tick_seq >= ready_tick {
                            impact_cooldowns.insert(
                                p_entity,
                                tick_seq.wrapping_add(PLAYER_IMPACT_COOLDOWN_TICKS),
                            );
                            let is_left_track = hit_left && (!hit_right || p_local.x < 0.0);
                            let outward = TrackBand::outward_lateral_dir(snap.rot, is_left_track);
                            let crush_impulse =
                                (outward * 2.8 + snap.vel.with_y(0.0) * 0.25).to_array();
                            med_damage.write(PlayerMedicalDamageEvent {
                                player: p_entity,
                                hit: AnatomicalHit::default_for(BodyZone::Thorax),
                                damage: 220.0,
                                cause: DamageCause::TrackCrush,
                                caliber_mm: 0.0,
                                overpressure_kpa: 0.0,
                                blast_dist_m: 0.0,
                                impulse: crush_impulse,
                                ballistic_wound: None,
                                shrapnel_rng_unit: None,
                            });
                            continue;
                        }
                    }
                    // Allow a crawling/downed player to slide underneath the high tank belly
                    // between the tracks (or get caught by a track) instead of bulldozing them away.
                    if is_prone_or_down && p_local.y < 0.70 {
                        continue;
                    }

                    let pen_x = ex - p_local.x.abs();
                    let pen_z = ez - p_local.z.abs();
                    let (local_n, push_dist) = if pen_x <= pen_z {
                        let sx = if p_local.x >= 0.0 { 1.0 } else { -1.0 };
                        (glam::Vec3::new(sx, 0.0, 0.0), pen_x + 0.02)
                    } else {
                        let sz = if p_local.z >= 0.0 { 1.0 } else { -1.0 };
                        (glam::Vec3::new(0.0, 0.0, sz), pen_z + 0.02)
                    };

                    let world_n = snap.rot * local_n;
                    let horiz_n = glam::Vec3::new(world_n.x, 0.0, world_n.z).normalize_or_zero();
                    if horiz_n.length_squared() > 0.5 {
                        let pushed = DVec3::new(
                            tf.translation.x + f64::from(horiz_n.x * push_dist),
                            tf.translation.y,
                            tf.translation.z + f64::from(horiz_n.z * push_dist),
                        );
                        tf.set_if_neq(tf.with_translation(pushed));

                        let r_contact = (p_world - snap.pos).as_vec3();
                        let v_tank = snap.vel + snap.angular_vel.cross(r_contact);
                        let closing = v_tank.dot(horiz_n);
                        if closing >= PLAYER_BLUNT_MIN_SPEED_MPS {
                            let ready_tick = impact_cooldowns.get(&p_entity).copied().unwrap_or(0);
                            if *tick_seq >= ready_tick {
                                impact_cooldowns.insert(
                                    p_entity,
                                    tick_seq.wrapping_add(PLAYER_IMPACT_COOLDOWN_TICKS),
                                );
                                med_damage.write(PlayerMedicalDamageEvent {
                                    player: p_entity,
                                    hit: AnatomicalHit::default_for(BodyZone::Thorax),
                                    damage: (closing * 14.0).clamp(25.0, 120.0),
                                    cause: DamageCause::BluntImpact,
                                    caliber_mm: 0.0,
                                    overpressure_kpa: 0.0,
                                    blast_dist_m: 100.0,
                                    impulse: (horiz_n * closing.min(12.0) + glam::Vec3::Y * 2.5)
                                        .to_array(),
                                    ballistic_wound: None,
                                    shrapnel_rng_unit: None,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    // 4) Broadcast post-collision VehicleState snapshots (20 Hz active/changed/crewed, 2 Hz idle keepalive),
    //    culled beyond 320 m XZ unless seated or within StrategicCameraView / live UAV range.
    for (veh_entity, mut v) in &mut vehicles {
        let Some(spec) = catalog.get(&v.spec_id) else {
            continue;
        };
        let state_hash = v.broadcast_state_hash();
        let active_or_changed = state_hash != v.last_broadcast_hash
            || !v.seats.is_empty()
            || v.tick_counter <= 25
            || v.tick_counter.wrapping_sub(v.last_broadcast_tick) >= 10;
        if active_or_changed {
            v.last_broadcast_hash = state_hash;
            v.last_broadcast_tick = v.tick_counter;
            let targets: Vec<PlayerSession> = state_recipients
                .iter()
                .filter(|r| should_send_vehicle_state_to_recipient(veh_entity, v.chassis.pos, r))
                .map(|r| r.session)
                .collect();
            if !targets.is_empty() {
                broadcast_sector0(
                    &mut packets,
                    targets,
                    &ServerMessage::VehicleState(v.state_msg(spec)),
                );
            }
        }
    }
}

#[allow(clippy::type_complexity)]
fn guard_strategic_camera_operator_position(
    mut commands: Commands,
    world_view: WorldView<'_, '_>,
    blocks: Option<Res<Blocks>>,
    tick_broken: Option<Res<TickBrokenBlocks>>,
    dims: Query<&DimensionTypeConfig>,
    mut players: Query<
        (
            Entity,
            &mut Transform,
            Option<&StrategicCameraView>,
            Option<&mut StrategicBodyAnchor>,
            Option<&mut LastVerticalVelocity>,
            Option<&PlayerViewDistance>,
            Option<&InDimension>,
            Option<&VehicleOccupant>,
        ),
        With<Player>,
    >,
) {
    let broken_set = tick_broken.as_ref().map(|tb| &tb.0);
    for (entity, mut tf, cam_opt, anchor_opt, mut kin_opt, dist_opt, dim_opt, occ_opt) in
        &mut players
    {
        if occ_opt.is_some() {
            if anchor_opt.is_some() {
                commands.entity(entity).remove::<StrategicBodyAnchor>();
            }
            continue;
        }
        let dim_view = dim_opt.and_then(|d| world_view.get(d.0));
        let min_y = dim_opt
            .and_then(|d| dims.get(d.0).ok())
            .map_or(-64.0, |cfg| f64::from(cfg.min_y));
        // Sample knee height (y + 0.55) so stepping onto half-slabs, stairs, or carpets never false-triggers rubber-banding!
        let body_embedded = |pos: DVec3| -> bool {
            let (Some(v), Some(blks)) = (dim_view.as_ref(), blocks.as_deref()) else {
                return false;
            };
            let bx = pos.x.floor() as i32;
            let by = (pos.y + 0.55).floor() as i32;
            let bz = pos.z.floor() as i32;
            is_block_solid(v, blks, broken_set, bx, by, bz)
        };

        if let Some(&cam) = cam_opt {
            let Some(mut anchor) = anchor_opt else {
                commands.entity(entity).insert(StrategicBodyAnchor {
                    pos: tf.translation,
                    grace_ticks: STRATEGIC_BODY_ANCHOR_GRACE_TICKS,
                });
                continue;
            };
            anchor.grace_ticks = STRATEGIC_BODY_ANCHOR_GRACE_TICKS;
            let horiz_sq = (tf.translation.x - anchor.pos.x).powi(2)
                + (tf.translation.z - anchor.pos.z).powi(2);
            if horiz_sq > 16.0 && !body_embedded(tf.translation) && tf.translation.y > min_y + 1.0 {
                // Legitimate teleport/respawn far from anchor: re-anchor cleanly instead of rubber-banding!
                anchor.pos = tf.translation;
                continue;
            }
            let view_dist = dist_opt.map_or(16_u8, |d| d.distance);
            let eff_radius = cam
                .radius
                .clamp(6, MAX_STRATEGIC_STREAM_RADIUS)
                .min(view_dist.max(16));
            let reach = i32::from(eff_radius.saturating_add(VIEW_MARGIN));
            let body_sec = SectionPos::from(anchor.pos);
            let body_in_cam_view =
                (body_sec.x - cam.center.x).abs().max((body_sec.z - cam.center.z).abs()) <= reach;
            let sank_below_anchor = tf.translation.y < anchor.pos.y - 0.05;
            if sank_below_anchor && (!body_in_cam_view || body_embedded(tf.translation)) {
                // Leave TeleportState unsynced so mcrs emits authoritative ClientboundPlayerPosition back to surface.
                tf.set_if_neq(tf.with_translation(anchor.pos));
                if let Some(kin) = kin_opt.as_deref_mut() {
                    kin.fall_distance_m = 0.0;
                    kin.steady_ground_ticks = 0;
                    kin.prev_sim_pos = Some(anchor.pos);
                }
            } else if body_in_cam_view && !body_embedded(tf.translation) {
                anchor.pos = tf.translation;
            }
        } else if let Some(mut anchor) = anchor_opt {
            let horiz_sq = (tf.translation.x - anchor.pos.x).powi(2)
                + (tf.translation.z - anchor.pos.z).powi(2);
            if horiz_sq > 16.0 {
                // Player teleported or respawned elsewhere during grace window: drop stale anchor immediately.
                commands.entity(entity).remove::<StrategicBodyAnchor>();
                continue;
            }
            let sank_below_anchor = tf.translation.y < anchor.pos.y - 0.05;
            if sank_below_anchor
                && (body_embedded(tf.translation) || tf.translation.y <= min_y + 1.0)
            {
                tf.set_if_neq(tf.with_translation(anchor.pos));
                if let Some(kin) = kin_opt.as_deref_mut() {
                    kin.fall_distance_m = 0.0;
                    kin.steady_ground_ticks = 0;
                    kin.prev_sim_pos = Some(anchor.pos);
                }
            }
            anchor.grace_ticks = anchor.grace_ticks.saturating_sub(1);
            if anchor.grace_ticks == 0 {
                commands.entity(entity).remove::<StrategicBodyAnchor>();
            }
        }
    }
}

fn clamp_seated_players(
    catalog: Res<VehicleCatalog>,
    vehicles: Query<&Vehicle>,
    mut seated: Query<(Entity, &VehicleOccupant, &mut Transform, &mut TeleportState), With<Player>>,
) {
    for (player_entity, occ, mut tf, mut tp_state) in &mut seated {
        let Ok(v) = vehicles.get(occ.vehicle_entity) else {
            continue;
        };
        // Skip players already removed from v.seats this tick (Exit/Downed) before Commands apply.
        if v.seats.get(&occ.seat_id).copied() != Some(player_entity) {
            continue;
        }
        let (Some(spec), Some(geo)) = (catalog.get(&v.spec_id), catalog.geo(&v.spec_id)) else {
            continue;
        };
        if let Some(seat_pos) = seat_world_pos(geo, spec, v, &occ.seat_id) {
            tf.set_if_neq(tf.with_translation(seat_pos));
            tp_state.sync(*tf);
        }
    }
}

fn override_seated_player_pose(mut seated: SeatedPoseQuery<'_, '_>) {
    for (med, mut pose) in &mut seated {
        if med.0.life_state == LifeState::Alive {
            pose.set_if_neq(Pose::Crouching);
        }
    }
}

fn build_strategic_chunk_view(
    cam: &StrategicCameraView,
    distance: &PlayerViewDistance,
    type_config: &DimensionTypeConfig,
) -> ChunkTrackingView {
    let min_section_y = type_config.min_y >> SectionPos::BITS;
    let max_section_y = min_section_y + type_config.section_count as i32 - 1;
    // Honor the client's requested strategic chunk radius (up to MAX_STRATEGIC_STREAM_RADIUS)
    // immediately on zoom-out without throttling to the on-foot 16-chunk ceiling.
    let eff_radius = cam.radius.clamp(6, MAX_STRATEGIC_STREAM_RADIUS);
    ChunkTrackingView::with_y_bounds(
        cam.center,
        eff_radius.saturating_add(VIEW_MARGIN),
        distance.vert_distance + 1,
        min_section_y,
        max_section_y,
    )
}

#[allow(clippy::type_complexity)]
fn sync_strategic_view_anchors(
    mut commands: Commands,
    dims: Query<&DimensionTypeConfig>,
    players: Query<
        (
            Entity,
            &StrategicCameraView,
            &PlayerViewDistance,
            &InDimension,
            Option<&PlayerMedical>,
        ),
        With<Player>,
    >,
    mut anchors: Query<(Entity, &StrategicViewAnchor, &mut SentChunkView)>,
) {
    let mut desired: HashMap<Entity, ChunkTrackingView> = HashMap::new();
    for (entity, cam, distance, in_dim, med) in &players {
        if med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
            continue;
        }
        let Ok(type_config) = dims.get(in_dim.0) else {
            continue;
        };
        desired.insert(
            entity,
            build_strategic_chunk_view(cam, distance, type_config),
        );
    }

    let mut seen: HashSet<Entity> = HashSet::new();
    for (anchor_entity, anchor, sent_view) in &mut anchors {
        if let Some(&view) = desired.get(&anchor.0)
            && seen.insert(anchor.0)
        {
            sent_view.map_unchanged(|s| &mut s.0).set_if_neq(Some(view));
        } else {
            commands.entity(anchor_entity).despawn();
        }
    }

    for (player_entity, view) in desired {
        if !seen.contains(&player_entity) {
            commands.spawn((
                StrategicViewAnchor(player_entity),
                SentChunkView(Some(view)),
            ));
        }
    }
}

fn override_strategic_camera_chunk_view(
    mut commands: Commands,
    mut removed_strategic: RemovedComponents<StrategicCameraView>,
    mut removed_occ: RemovedComponents<VehicleOccupant>,
    dims: Query<&DimensionTypeConfig>,
    mut players: StrategicViewPlayerQuery<'_, '_>,
    player_views: Option<ResMut<Messages<PlayerView>>>,
    viewer_positions: Option<ResMut<Messages<ViewerPosition>>>,
) {
    let unseated: HashSet<Entity> = removed_occ.read().collect();
    let removed_cam: HashSet<Entity> = removed_strategic.read().collect();

    let mut desired: Vec<(PlayerSession, ChunkTrackingView, DVec3, bool)> = Vec::new();
    let mut overridden_sessions: HashSet<PlayerSession> = HashSet::new();
    let mut any_view_changed = false;

    for (entity, cam_opt, sent_view, transform, distance, in_dim, owner, med) in &mut players {
        let Ok(type_config) = dims.get(in_dim.0) else {
            continue;
        };
        let min_section_y = type_config.min_y >> SectionPos::BITS;
        let max_section_y = min_section_y + type_config.section_count as i32 - 1;

        match cam_opt {
            Some(&cam) => {
                let downed_or_unseated = unseated.contains(&entity)
                    || med.is_some_and(|m| m.0.life_state != LifeState::Alive);
                if downed_or_unseated {
                    commands.entity(entity).remove::<StrategicCameraView>();
                    let body_view = ChunkTrackingView::with_y_bounds(
                        SectionPos::from(transform.translation),
                        distance.distance.saturating_add(VIEW_MARGIN),
                        distance.vert_distance + 1,
                        min_section_y,
                        max_section_y,
                    );
                    let changed = sent_view
                        .map_unchanged(|s| &mut s.0)
                        .set_if_neq(Some(body_view));
                    any_view_changed |= changed;
                    overridden_sessions.insert(owner.0);
                    desired.push((owner.0, body_view, transform.translation, changed));
                } else {
                    let cam_view = build_strategic_chunk_view(&cam, distance, type_config);
                    let cam_pos = DVec3::new(
                        (i64::from(cam.center.x) * 16 + 8) as f64,
                        64.0,
                        (i64::from(cam.center.z) * 16 + 8) as f64,
                    );
                    let changed = sent_view
                        .map_unchanged(|s| &mut s.0)
                        .set_if_neq(Some(cam_view));
                    any_view_changed |= changed;
                    overridden_sessions.insert(owner.0);
                    desired.push((owner.0, cam_view, cam_pos, changed));
                }
            }
            None if removed_cam.contains(&entity) => {
                let body_view = ChunkTrackingView::with_y_bounds(
                    SectionPos::from(transform.translation),
                    distance.distance.saturating_add(VIEW_MARGIN),
                    distance.vert_distance + 1,
                    min_section_y,
                    max_section_y,
                );
                let changed = sent_view
                    .map_unchanged(|s| &mut s.0)
                    .set_if_neq(Some(body_view));
                any_view_changed |= changed;
                overridden_sessions.insert(owner.0);
                desired.push((owner.0, body_view, transform.translation, changed));
            }
            None => {}
        }
    }

    if overridden_sessions.is_empty() {
        return;
    }

    let mut stripped_views: HashSet<PlayerSession> = HashSet::new();
    if let Some(mut views) = player_views
        && (any_view_changed || !views.is_empty())
    {
        let mut kept: Vec<PlayerView> = Vec::new();
        for msg in views.drain() {
            if msg.view.is_some() && overridden_sessions.contains(&msg.session) {
                stripped_views.insert(msg.session);
            } else {
                kept.push(msg);
            }
        }
        views.write_batch(kept);
        for &(session, view, _, changed) in &desired {
            if changed || stripped_views.contains(&session) {
                views.write(PlayerView {
                    session,
                    view: Some(view),
                });
            }
        }
    }

    if let Some(mut positions) = viewer_positions
        && (any_view_changed || !stripped_views.is_empty() || !positions.is_empty())
    {
        let mut stripped_pos: HashSet<PlayerSession> = HashSet::new();
        let mut kept: Vec<ViewerPosition> = Vec::new();
        for msg in positions.drain() {
            if overridden_sessions.contains(&msg.session) {
                stripped_pos.insert(msg.session);
            } else {
                kept.push(msg);
            }
        }
        positions.write_batch(kept);
        for &(session, _, position, changed) in &desired {
            if changed || stripped_views.contains(&session) || stripped_pos.contains(&session) {
                positions.write(ViewerPosition { session, position });
            }
        }
    }
}

fn refine_indirect_muzzle_angles(
    spec: &VehicleSpec,
    shell: &sector0_data::ammo::ShellDef,
    spawn_origin: glam::DVec3,
    shot: &QueuedIndirectShot,
    fallback_world_yaw: f32,
) -> (f32, f32) {
    let fallback = (fallback_world_yaw, shot.target_pitch_rad);
    if !spawn_origin.is_finite()
        || !shot.target_world.is_finite()
        || !fallback_world_yaw.is_finite()
        || !shot.target_pitch_rad.is_finite()
    {
        return fallback;
    }
    let hull_yaw_ref = fallback_world_yaw - shot.target_hull_yaw_rad;
    let try_arc = |arc: IndirectArc| -> Option<(f32, f32, f32)> {
        let input = IndirectSolveInput {
            origin: spawn_origin,
            target: shot.target_world,
            hull_yaw_rad: hull_yaw_ref,
            arc,
            charge_index: Some(shot.charge_index),
            is_deployed: true,
            jack_disabled: false,
            fcc_disabled: false,
            aim_bloom: 1.0,
        };
        let sol = solve_indirect_ballistics(spec, shell, &input, |_, _| None);
        if sol.feasible && sol.target_world_yaw_rad.is_finite() && sol.target_pitch_rad.is_finite()
        {
            let pitch_err = (sol.target_pitch_rad - shot.target_pitch_rad).abs();
            if pitch_err < 0.08 {
                return Some((sol.target_world_yaw_rad, sol.target_pitch_rad, pitch_err));
            }
        }
        None
    };

    let primary = try_arc(shot.arc);
    let allow_high = spec
        .indirect_fire
        .as_ref()
        .is_none_or(|i| i.allow_high_angle);
    let alt = if shot.arc == IndirectArc::Low && allow_high {
        try_arc(IndirectArc::High)
    } else {
        None
    };
    match (primary, alt) {
        (Some(a), Some(b)) => {
            if b.2 < a.2 {
                (b.0, b.1)
            } else {
                (a.0, a.1)
            }
        }
        (Some(a), None) => (a.0, a.1),
        (None, Some(b)) => (b.0, b.1),
        (None, None) => fallback,
    }
}

fn step_smoke_clouds(mut clouds: ResMut<SmokeClouds>) {
    let dt = FIXED_TICK_DT_S;
    for cloud in &mut clouds.0 {
        cloud.center += cloud.velocity.as_dvec3() * f64::from(dt);
        cloud.velocity *= (1.0 - 1.2 * dt).clamp(0.0, 1.0);
        cloud.remaining_s -= dt;
    }
    clouds.0.retain(|c| c.remaining_s > 0.0);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn step_tactical_intel(
    mut intel: Option<ResMut<TacticalIntelState>>,
    catalog: Res<VehicleCatalog>,
    vehicles: Query<&Vehicle>,
    ragdoll_npcs: Query<&RagdollNpc>,
    uavs: Option<Res<UavRegistry>>,
    uav_catalog: Option<Res<UavCatalog>>,
    ew_jammers: Option<Res<EwJammerRegistry>>,
    players: Query<(&Owner, Option<&VehicleOccupant>), With<Player>>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    let Some(intel) = intel.as_deref_mut() else {
        return;
    };
    if !intel.tick(FIXED_TICK_DT_S) {
        return;
    }
    let mut grouped_sessions: HashMap<(u8, Option<u32>), Vec<PlayerSession>> = HashMap::new();
    for (owner, occ_opt) in &players {
        let own_veh = occ_opt.map(|o| o.vehicle_id);
        let team = occ_opt
            .and_then(|o| vehicles.get(o.vehicle_entity).ok())
            .map_or(TEAM_FRIENDLY, |v| v.team_id);
        grouped_sessions
            .entry((team, own_veh))
            .or_default()
            .push(owner.0);
    }
    if grouped_sessions.is_empty() {
        return;
    }
    let live_units = collect_spot_candidates(
        &catalog,
        vehicles.iter(),
        ragdoll_npcs.iter(),
        uavs.as_deref(),
        uav_catalog.as_deref(),
        ew_jammers.as_deref(),
    );
    for ((team, own_veh), sessions) in grouped_sessions {
        let snapshot = intel.build_tactical_snapshot(team, own_veh, &live_units);
        broadcast_sector0(
            &mut packets,
            sessions,
            &ServerMessage::TacticalMapSnapshot(snapshot),
        );
    }
}

fn send_crew_voice(
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    crew_sessions: &[PlayerSession],
    vehicle_id: u32,
    pos: glam::DVec3,
    voice: CrewVoiceKind,
) {
    let msg = ServerMessage::VehicleCue(VehicleCueMsg {
        vehicle_id,
        kind: VehicleCueKind::CrewVoice(voice),
        pos: pos.to_array(),
        intensity: 1.0,
    });
    for &session in crew_sessions {
        send_sector0_to_player(packets, session, &msg);
    }
}

fn has_hunter_killer(spec: &VehicleSpec) -> bool {
    let seat_hk = spec.seats.iter().any(|s| {
        s.role == SeatRole::CommanderSight
            && s.optic_id.as_deref().is_some_and(|oid| {
                spec.optics
                    .iter()
                    .find(|o| o.id == oid)
                    .is_some_and(|o| o.has_flir || o.has_lrf)
            })
    });
    if seat_hk {
        return true;
    }
    spec.optics.iter().any(|o| {
        let lower = o.id.to_ascii_lowercase();
        (lower.starts_with("commander")
            || lower.contains("citv")
            || lower.contains("peri")
            || lower.contains("kalina"))
            && (o.has_flir || o.has_lrf)
    })
}

fn apply_barrel_scatter(dir: glam::DVec3, max_deg: f32, seed: u64) -> glam::DVec3 {
    let h1 = seed
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(0xBF58_476D_1CE4_E5B9);
    let h2 = h1
        .wrapping_mul(0x94D0_49BB_1331_11EB)
        .wrapping_add(0x517C_C1B7_2722_0A95);
    let u_yaw = ((((h1 >> 32) & 0xFFFF) as f32 / 65535.0) * 2.0 - 1.0) * max_deg.to_radians();
    let u_pitch = ((((h2 >> 32) & 0xFFFF) as f32 / 65535.0) * 2.0 - 1.0) * max_deg.to_radians();
    let fwd = dir.as_vec3().normalize_or_zero();
    let up_ref = if fwd.y.abs() < 0.95 {
        glam::Vec3::Y
    } else {
        glam::Vec3::X
    };
    let right = fwd.cross(up_ref).normalize_or_zero();
    let up = right.cross(fwd).normalize_or_zero();
    let scattered = (fwd + right * u_yaw.tan() + up * u_pitch.tan()).normalize_or(fwd);
    glam::DVec3::new(
        f64::from(scattered.x),
        f64::from(scattered.y),
        f64::from(scattered.z),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_hunter_killer_matches_java_optics_state_predicate() {
        let catalog = VehicleCatalog::load_default();
        assert!(has_hunter_killer(
            catalog.get("m1a2_sepv3_abrams").expect("abrams")
        ));
        assert!(has_hunter_killer(catalog.get("t90m_proryv").expect("t90m")));
        assert!(has_hunter_killer(
            catalog.get("leopard_2a7v").expect("leopard")
        ));
        assert!(!has_hunter_killer(catalog.get("t72b3").expect("t72b3")));
        let base = catalog.get("t55am").expect("t55am");
        assert!(!has_hunter_killer(base));

        // Matches non-"commander" PERI optic by name when FLIR or LRF is present.
        let mut with_peri = base.clone();
        let mut peri = with_peri.optics[0].clone();
        peri.id = "peri_r17".to_string();
        peri.has_flir = true;
        peri.has_lrf = false;
        with_peri.optics.push(peri);
        assert!(has_hunter_killer(&with_peri));

        // Matches arbitrary optic referenced by a CommanderSight seat when LRF/FLIR is present.
        let mut with_seat_optic = base.clone();
        let mut custom = with_seat_optic.optics[0].clone();
        custom.id = "roof_panoramic".to_string();
        custom.has_flir = false;
        custom.has_lrf = true;
        with_seat_optic.optics.push(custom);
        let cmdr_seat = with_seat_optic
            .seats
            .iter_mut()
            .find(|s| s.role == SeatRole::CommanderSight)
            .expect("t55am commander seat");
        cmdr_seat.optic_id = Some("roof_panoramic".to_string());
        assert!(has_hunter_killer(&with_seat_optic));
    }

    #[test]
    fn catalog_loads_all_nine_vehicles_and_encodes_v2_messages() {
        let catalog = VehicleCatalog::load_default();
        let expected = [
            "m1a2_sepv3_abrams",
            "t90m_proryv",
            "leopard_2a7v",
            "t72b3",
            "t55am",
            "pzh_2000",
            "msta_s_2s19m2",
            "bm21_grad",
            "m142_himars",
        ];
        assert_eq!(catalog.available_ids().len(), expected.len());
        for id in expected {
            let spec = catalog.get(id).expect("spec loaded");
            assert!(catalog.geo(id).is_some(), "geo loaded for {id}");
            let v = Vehicle::new(1, spec, glam::DVec3::new(0.0, 64.0, 0.0), 0.0);
            assert!(
                !v.per_slot_ammo.is_empty(),
                "primary ammo slots initialized for {id}"
            );
            let spawn = sector0_protocol::ServerMessage::VehicleSpawn(v.spawn_msg());
            let state = sector0_protocol::ServerMessage::VehicleState(v.state_msg(spec));
            assert!(sector0_protocol::encode_server(&spawn).is_ok());
            assert!(sector0_protocol::encode_server(&state).is_ok());
        }
    }

    #[test]
    fn strategic_camera_view_overrides_chunk_view_without_dropping_other_players() {
        let mut app = App::new();
        app.add_message::<PlayerView>();
        app.add_message::<ViewerPosition>();
        app.add_systems(FixedUpdate, override_strategic_camera_chunk_view);

        let dim = app
            .world_mut()
            .spawn(DimensionTypeConfig {
                min_y: -64,
                height: 384,
                section_count: 24,
            })
            .id();
        let s_artillery = PlayerSession(1);
        let s_other = PlayerSession(2);

        let p_artillery = app
            .world_mut()
            .spawn((
                Player,
                Owner(s_artillery),
                InDimension(dim),
                Transform::from_translation(DVec3::new(0.0, 64.0, 0.0)),
                PlayerViewDistance {
                    distance: 10,
                    vert_distance: 8,
                },
                SentChunkView(None),
                StrategicCameraView {
                    center: SectionPos::new(120, 0, -240),
                    radius: 8,
                },
            ))
            .id();
        let _p_other = app
            .world_mut()
            .spawn((
                Player,
                Owner(s_other),
                InDimension(dim),
                Transform::from_translation(DVec3::new(32.0, 64.0, 32.0)),
                PlayerViewDistance {
                    distance: 10,
                    vert_distance: 8,
                },
                SentChunkView(None),
            ))
            .id();

        // Simulate report_player_views emitting body views for both players on this tick.
        let other_view =
            ChunkTrackingView::with_y_bounds(SectionPos::new(2, 4, 2), 10 + VIEW_MARGIN, 9, -4, 19);
        let stale_body_view =
            ChunkTrackingView::with_y_bounds(SectionPos::new(0, 4, 0), 10 + VIEW_MARGIN, 9, -4, 19);
        app.world_mut()
            .resource_mut::<Messages<PlayerView>>()
            .write_batch([
                PlayerView {
                    session: s_other,
                    view: Some(other_view),
                },
                PlayerView {
                    session: s_artillery,
                    view: Some(stale_body_view),
                },
            ]);

        app.world_mut().run_schedule(FixedUpdate);

        let sent_cam = app
            .world()
            .get::<SentChunkView>(p_artillery)
            .expect("SentChunkView")
            .0
            .expect("cam view set");
        assert_eq!(sent_cam.center, SectionPos::new(120, 0, -240));
        assert_eq!(sent_cam.distance, 8 + VIEW_MARGIN);

        let views: Vec<PlayerView> = app
            .world_mut()
            .resource_mut::<Messages<PlayerView>>()
            .drain()
            .collect();
        assert_eq!(
            views.len(),
            2,
            "must keep other player + emit strategic view"
        );
        assert!(views.contains(&PlayerView {
            session: s_other,
            view: Some(other_view),
        }));
        assert!(views.contains(&PlayerView {
            session: s_artillery,
            view: Some(sent_cam),
        }));
        let positions: Vec<ViewerPosition> = app
            .world_mut()
            .resource_mut::<Messages<ViewerPosition>>()
            .drain()
            .collect();
        assert!(positions.iter().any(|p| {
            p.session == s_artillery
                && (p.position - DVec3::new(120.0 * 16.0 + 8.0, 64.0, -240.0 * 16.0 + 8.0)).length()
                    < 1e-6
        }));

        // Removing StrategicCameraView restores the player's body Transform chunk view!
        app.world_mut()
            .entity_mut(p_artillery)
            .remove::<StrategicCameraView>();
        app.world_mut().run_schedule(FixedUpdate);

        let restored = app
            .world()
            .get::<SentChunkView>(p_artillery)
            .expect("SentChunkView")
            .0
            .expect("restored body view");
        assert_eq!(restored.center, SectionPos::new(0, 4, 0));
        assert_eq!(restored.distance, 10 + VIEW_MARGIN);
    }

    #[test]
    fn strategic_view_anchor_survives_report_player_views_overwrite() {
        let mut app = App::new();
        app.add_message::<PlayerView>();
        app.add_message::<ViewerPosition>();
        app.add_systems(
            FixedUpdate,
            (
                sync_strategic_view_anchors,
                override_strategic_camera_chunk_view,
            )
                .chain(),
        );

        let dim = app
            .world_mut()
            .spawn(DimensionTypeConfig {
                min_y: -64,
                height: 384,
                section_count: 24,
            })
            .id();
        let session = PlayerSession(7);
        let cam_center = SectionPos::new(150, 0, -210);
        let p_artillery = app
            .world_mut()
            .spawn((
                Player,
                Owner(session),
                InDimension(dim),
                Transform::from_translation(DVec3::new(0.0, 64.0, 0.0)),
                PlayerViewDistance {
                    distance: 24,
                    vert_distance: 8,
                },
                SentChunkView(None),
                StrategicCameraView {
                    center: cam_center,
                    radius: 20,
                },
            ))
            .id();

        app.world_mut().run_schedule(FixedUpdate);

        // Anchor exists with cam_view (radius 20 + VIEW_MARGIN) and NO Owner/Transform/PlayerViewDistance.
        let mut anchor_q = app
            .world_mut()
            .query::<(Entity, &StrategicViewAnchor, &SentChunkView)>();
        let anchors: Vec<(Entity, Entity, Option<ChunkTrackingView>)> = anchor_q
            .iter(app.world())
            .map(|(e, a, s)| (e, a.0, s.0))
            .collect();
        assert_eq!(anchors.len(), 1);
        let (anchor_entity, anchor_owner, anchor_view) = anchors[0];
        assert_eq!(anchor_owner, p_artillery);
        let expected_cam_view = anchor_view.expect("anchor SentChunkView populated");
        assert_eq!(expected_cam_view.center, cam_center);
        assert_eq!(expected_cam_view.distance, 20 + VIEW_MARGIN);
        assert!(app.world().get::<Owner>(anchor_entity).is_none());
        assert!(app.world().get::<Transform>(anchor_entity).is_none());
        assert!(
            app.world()
                .get::<PlayerViewDistance>(anchor_entity)
                .is_none()
        );

        // Simulate MCRS report_player_views overwriting the player's SentChunkView back to body_view
        // on Changed<Transform> right before advance_production queries Query<&SentChunkView>.
        let body_view =
            ChunkTrackingView::with_y_bounds(SectionPos::new(0, 4, 0), 24 + VIEW_MARGIN, 9, -4, 19);
        app.world_mut()
            .get_mut::<SentChunkView>(p_artillery)
            .expect("player SentChunkView")
            .0 = Some(body_view);

        let all_views: Vec<ChunkTrackingView> = app
            .world_mut()
            .query::<&SentChunkView>()
            .iter(app.world())
            .filter_map(|s| s.0)
            .collect();
        assert!(
            all_views.contains(&expected_cam_view),
            "anchor must keep strategic cam_view alive in Query<&SentChunkView> even when player SentChunkView is overwritten to body_view"
        );

        // Removing StrategicCameraView despawns the anchor cleanly.
        app.world_mut()
            .entity_mut(p_artillery)
            .remove::<StrategicCameraView>();
        app.world_mut().run_schedule(FixedUpdate);

        let remaining_anchors = app
            .world_mut()
            .query::<&StrategicViewAnchor>()
            .iter(app.world())
            .count();
        assert_eq!(
            remaining_anchors, 0,
            "StrategicViewAnchor must despawn cleanly when StrategicCameraView is removed"
        );
    }

    #[test]
    fn strategic_body_anchor_prevents_underground_sink_on_remote_uav_and_detach() {
        let mut app = App::new();
        let dim = app
            .world_mut()
            .spawn(DimensionTypeConfig {
                min_y: -64,
                height: 384,
                section_count: 24,
            })
            .id();
        app.add_systems(FixedUpdate, guard_strategic_camera_operator_position);

        let surface_pos = DVec3::new(10.5, -60.0, 20.5);
        let operator = app
            .world_mut()
            .spawn((
                Player,
                InDimension(dim),
                Transform::from_translation(surface_pos),
                LastVerticalVelocity::default(),
                PlayerViewDistance {
                    distance: 12,
                    vert_distance: 8,
                },
                StrategicCameraView {
                    center: SectionPos::new(25, 0, 25), // 400m away -> operator chunk unloaded on client
                    radius: 7,
                },
            ))
            .id();

        // Tick 1: snapshots surface anchor at Y = -60.0
        app.world_mut().run_schedule(FixedUpdate);
        assert!(app.world().get::<StrategicBodyAnchor>(operator).is_some());

        // Tick 2: simulate client sinking underground to Y = -63.5 through unloaded chunk
        app.world_mut()
            .get_mut::<Transform>(operator)
            .expect("tf")
            .translation
            .y = -63.5;
        app.world_mut()
            .get_mut::<LastVerticalVelocity>(operator)
            .expect("kin")
            .fall_distance_m = 3.5;
        app.world_mut().run_schedule(FixedUpdate);

        let restored = app.world().get::<Transform>(operator).expect("tf").translation;
        assert!(
            (restored.y - surface_pos.y).abs() < 1e-6,
            "operator must be snapped back to surface Y={} while UAV is out of chunk view, got {}",
            surface_pos.y,
            restored.y
        );
        assert_eq!(
            app.world()
                .get::<LastVerticalVelocity>(operator)
                .expect("kin")
                .fall_distance_m,
            0.0,
            "bogus fall distance must be cleared"
        );

        // Detach UAV camera (shoot-down / signal loss) and simulate sinking during post-detach chunk reload grace window
        app.world_mut()
            .entity_mut(operator)
            .remove::<StrategicCameraView>();
        app.world_mut()
            .get_mut::<Transform>(operator)
            .expect("tf")
            .translation
            .y = -63.9;
        app.world_mut().run_schedule(FixedUpdate);
        let after_detach = app.world().get::<Transform>(operator).expect("tf").translation;
        assert!(
            (after_detach.y - surface_pos.y).abs() < 1e-6,
            "post-detach grace guard must prevent sinking to min_y during chunk reload, got {}",
            after_detach.y
        );
    }

    fn build_packet_test_app() -> App {
        let mut app = App::new();
        app.world_mut().spawn(Dimension);
        app.insert_resource(VehicleCatalog::load_default());
        app.init_resource::<VehicleIndex>();
        app.init_resource::<NextIds>();
        app.init_resource::<SmokeClouds>();
        app.init_resource::<TickBrokenBlocks>();
        app.init_resource::<TacticalIntelState>();
        app.add_message::<Sector0ClientPacket>();
        app.add_message::<OutboundPlayerPacket>();
        app.add_systems(FixedUpdate, process_vehicle_client_packets);
        app
    }

    fn spawn_test_vehicle(
        app: &mut App,
        spec_id: &str,
        pos: glam::DVec3,
        team_id: u8,
    ) -> (Entity, u32) {
        let spec = app
            .world()
            .resource::<VehicleCatalog>()
            .get(spec_id)
            .expect("vehicle spec")
            .clone();
        let vid = app.world_mut().resource_mut::<NextIds>().alloc_vehicle();
        let mut v = Vehicle::new(vid, &spec, pos, 0.0);
        v.team_id = team_id;
        let entity = app.world_mut().spawn(v).id();
        app.world_mut()
            .resource_mut::<VehicleIndex>()
            .0
            .insert(vid, entity);
        (entity, vid)
    }

    fn drain_test_sector0_messages(app: &mut App) -> Vec<(PlayerSession, ServerMessage)> {
        use mcrs_minecraft_protocol::{Decode, VarInt, packets::common};
        use mcrs_minecraft_protocol_game::table::game_clientbound;
        use mcrs_minecraft_resource::rl;

        let custom_payload_id = row_of(game_clientbound::NAMES, "custom_payload")
            .expect("custom_payload clientbound ID");
        let packets: Vec<OutboundPlayerPacket> = app
            .world_mut()
            .resource_mut::<Messages<OutboundPlayerPacket>>()
            .drain()
            .collect();
        let mut out = Vec::new();
        for pkt in packets {
            if let PacketPayload::OwnEntityState(bytes) = &pkt.data {
                let mut slice = bytes.as_ref();
                if let Ok(id) = VarInt::decode(&mut slice)
                    && id.0 == custom_payload_id
                    && let Ok(common::clientbound::Payload::Raw(raw)) =
                        common::clientbound::Payload::decode(&mut slice)
                    && raw.channel == rl!("sector0:v1")
                    && let Ok(msg) = sector0_protocol::decode_server(raw.data.0.0)
                {
                    let sess = match &pkt.target {
                        mcrs_minecraft_engine_shared::PacketTarget::SinglePlayer(s) => *s,
                        _ => pkt.session,
                    };
                    out.push((sess, msg));
                }
            }
        }
        out
    }

    #[test]
    fn switch_seat_rejects_unseated_and_cross_vehicle_and_caps_one_seat_action_per_tick() {
        use sector0_protocol::ClientMessage;
        use sector0_protocol::messages::SeatActionMsg;

        let mut app = build_packet_test_app();
        let (veh_a, vid_a) = spawn_test_vehicle(
            &mut app,
            "m1a2_sepv3_abrams",
            glam::DVec3::new(0.0, 0.0, 0.0),
            TEAM_FRIENDLY,
        );
        let (veh_b, vid_b) = spawn_test_vehicle(
            &mut app,
            "m1a2_sepv3_abrams",
            glam::DVec3::new(500.0, 0.0, 0.0),
            TEAM_FRIENDLY,
        );
        let session = PlayerSession(11);
        let player = app
            .world_mut()
            .spawn((
                Player,
                Owner(session),
                Transform::from_translation(DVec3::new(1000.0, 0.0, 0.0)),
                TeleportState::default(),
                PlayerMedical::default(),
            ))
            .id();

        // 1) Unseated player attempting SwitchSeat across the map must be rejected.
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::SeatAction(SeatActionMsg {
                    kind: SeatActionKind::SwitchSeat,
                    vehicle_id: vid_a,
                    seat_id: "driver_main".into(),
                }),
            });
        app.world_mut().run_schedule(FixedUpdate);
        assert!(
            app.world().get::<VehicleOccupant>(player).is_none(),
            "unseated player must never teleport into a seat via SwitchSeat"
        );
        assert!(
            app.world()
                .get::<Vehicle>(veh_a)
                .expect("veh_a")
                .seats
                .is_empty()
        );

        // 2) Seat player legitimately in veh_a, then reject SwitchSeat targeting veh_b.
        app.world_mut()
            .get_mut::<Vehicle>(veh_a)
            .expect("veh_a")
            .seats
            .insert("driver_main".into(), player);
        app.world_mut().entity_mut(player).insert(VehicleOccupant {
            vehicle_entity: veh_a,
            vehicle_id: vid_a,
            seat_id: "driver_main".into(),
            role: SeatRole::DriverMain,
        });
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::SeatAction(SeatActionMsg {
                    kind: SeatActionKind::SwitchSeat,
                    vehicle_id: vid_b,
                    seat_id: "driver_main".into(),
                }),
            });
        app.world_mut().run_schedule(FixedUpdate);
        assert!(
            app.world()
                .get::<Vehicle>(veh_b)
                .expect("veh_b")
                .seats
                .is_empty(),
            "SwitchSeat into a different vehicle must be rejected"
        );
        assert_eq!(
            app.world()
                .get::<VehicleOccupant>(player)
                .expect("still seated in veh_a")
                .vehicle_id,
            vid_a
        );

        // 3) Sending 2 SeatActions for the same player in 1 tick only processes the first one.
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write_batch([
                Sector0ClientPacket {
                    entity: player,
                    session,
                    message: ClientMessage::SeatAction(SeatActionMsg {
                        kind: SeatActionKind::SwitchSeat,
                        vehicle_id: vid_a,
                        seat_id: "gunner_override".into(),
                    }),
                },
                Sector0ClientPacket {
                    entity: player,
                    session,
                    message: ClientMessage::SeatAction(SeatActionMsg {
                        kind: SeatActionKind::SwitchSeat,
                        vehicle_id: vid_a,
                        seat_id: "commander_sight".into(),
                    }),
                },
            ]);
        app.world_mut().run_schedule(FixedUpdate);
        let seats_after = &app.world().get::<Vehicle>(veh_a).expect("veh_a").seats;
        assert_eq!(seats_after.len(), 1, "player must occupy at most 1 seat");
        assert_eq!(seats_after.get("gunner_override").copied(), Some(player));
        assert!(!seats_after.contains_key("commander_sight"));
        assert_eq!(
            app.world()
                .get::<VehicleOccupant>(player)
                .expect("occupant")
                .seat_id,
            "gunner_override"
        );
    }

    #[test]
    fn strategic_view_center_gates_auth_clamps_radius_and_range_and_rate_limits() {
        use sector0_protocol::ClientMessage;
        use sector0_protocol::messages::StrategicViewCenterMsg;

        assert!(
            MAX_STRATEGIC_STREAM_RADIUS <= 24,
            "MAX_STRATEGIC_STREAM_RADIUS must be <= 24"
        );

        let mut app = build_packet_test_app();
        let (spg_ent, spg_id) = spawn_test_vehicle(
            &mut app,
            "pzh_2000",
            glam::DVec3::new(0.0, 0.0, 0.0),
            TEAM_FRIENDLY,
        );
        let session = PlayerSession(12);
        let player = app
            .world_mut()
            .spawn((
                Player,
                Owner(session),
                Transform::from_translation(DVec3::new(0.0, 0.0, 0.0)),
                TeleportState::default(),
                PlayerMedical::default(),
            ))
            .id();

        // 1) Unauthorized unseated player cannot activate StrategicCameraView.
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::StrategicViewCenter(StrategicViewCenterMsg {
                    active: true,
                    chunk_x: 10,
                    chunk_z: 10,
                    radius: 64,
                }),
            });
        app.world_mut().run_schedule(FixedUpdate);
        assert!(
            app.world().get::<StrategicCameraView>(player).is_none(),
            "unauthorized unseated player must not gain StrategicCameraView"
        );

        // 2) Authorized indirect-fire occupant gets radius clamped <= 24 and center clamped <= 2500 m.
        app.world_mut().entity_mut(player).insert(VehicleOccupant {
            vehicle_entity: spg_ent,
            vehicle_id: spg_id,
            seat_id: "driver_main".into(),
            role: SeatRole::DriverMain,
        });
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::StrategicViewCenter(StrategicViewCenterMsg {
                    active: true,
                    chunk_x: 1000,
                    chunk_z: 0,
                    radius: 64,
                }),
            });
        app.world_mut().run_schedule(FixedUpdate);
        let cam1 = app
            .world()
            .get::<StrategicCameraView>(player)
            .copied()
            .expect("authorized indirect-fire player gets StrategicCameraView");
        assert_eq!(cam1.radius, MAX_STRATEGIC_STREAM_RADIUS);
        assert!(
            cam1.center.x <= 157 && cam1.center.x >= 155,
            "remote center must be clamped near 2500 m (~156 chunks), got {}",
            cam1.center.x
        );

        // 3) Immediate rapid update within < 4 ticks is rate-limited (keeps previous center).
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::StrategicViewCenter(StrategicViewCenterMsg {
                    active: true,
                    chunk_x: 20,
                    chunk_z: 20,
                    radius: 12,
                }),
            });
        app.world_mut().run_schedule(FixedUpdate);
        assert_eq!(
            app.world().get::<StrategicCameraView>(player).copied(),
            Some(cam1),
            "StrategicViewCenter updates faster than 4 ticks must be rate-limited"
        );

        // 4) Closing (active = false) is always allowed immediately without rate-limit blocking.
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::StrategicViewCenter(StrategicViewCenterMsg {
                    active: false,
                    chunk_x: 0,
                    chunk_z: 0,
                    radius: 0,
                }),
            });
        app.world_mut().run_schedule(FixedUpdate);
        assert!(
            app.world().get::<StrategicCameraView>(player).is_none(),
            "closing StrategicViewCenter must always take effect immediately"
        );

        // 5) After >= 4 ticks from the accepted update, a new active update succeeds.
        for _ in 0..3 {
            app.world_mut().run_schedule(FixedUpdate);
        }
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::StrategicViewCenter(StrategicViewCenterMsg {
                    active: true,
                    chunk_x: 20,
                    chunk_z: -15,
                    radius: 14,
                }),
            });
        app.world_mut().run_schedule(FixedUpdate);
        let cam2 = app
            .world()
            .get::<StrategicCameraView>(player)
            .copied()
            .expect("update after cooldown must succeed");
        assert_eq!(cam2.center, SectionPos::new(20, 0, -15));
        assert_eq!(cam2.radius, 14);
    }

    #[test]
    fn wrap_angle_pi_handles_extreme_and_non_finite_values_in_o1() {
        let pi = std::f32::consts::PI;
        for &x in &[
            1e9_f32,
            -1e9_f32,
            f32::MAX,
            f32::MIN,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            0.0,
            0.5,
            -0.5,
            3.0 * pi,
            -3.0 * pi,
        ] {
            let w = wrap_angle_pi(x);
            assert!(
                w.is_finite() && (-pi..=pi).contains(&w),
                "wrap_angle_pi({x}) = {w} must be finite and in [-PI, PI]"
            );
        }
        assert_eq!(wrap_angle_pi(f32::NAN), 0.0);
        assert_eq!(wrap_angle_pi(f32::INFINITY), 0.0);
        assert!((wrap_angle_pi(0.75) - 0.75).abs() < 1e-6);
        assert!((wrap_angle_pi(-0.75) + 0.75).abs() < 1e-6);
    }

    #[test]
    fn spot_target_request_ignores_spoofed_distant_eye_pos() {
        use sector0_protocol::ClientMessage;
        use sector0_protocol::messages::SpotTargetRequestMsg;

        let mut app = build_packet_test_app();
        let (_, enemy_id) = spawn_test_vehicle(
            &mut app,
            "m1a2_sepv3_abrams",
            glam::DVec3::new(0.0, 0.0, -50.0),
            crate::intel_plugin::TEAM_ENEMY,
        );
        let session = PlayerSession(13);
        let player = app
            .world_mut()
            .spawn((
                Player,
                Owner(session),
                Transform::from_translation(DVec3::new(200.0, 0.0, 200.0)),
                TeleportState::default(),
                PlayerMedical::default(),
            ))
            .id();

        let spoofed_eye = [0.0_f64, 1.62, -40.0];
        let to_enemy = (glam::DVec3::new(0.0, 1.2, -50.0) - glam::DVec3::from_array(spoofed_eye))
            .normalize()
            .as_vec3();

        // 1) Spoofed eye_pos 250 m away from server player position must be ignored (misses enemy).
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::SpotTargetRequest(SpotTargetRequestMsg {
                    eye_pos: spoofed_eye,
                    look_dir: to_enemy.to_array(),
                    flags: 0,
                }),
            });
        app.world_mut().run_schedule(FixedUpdate);
        let msgs = drain_test_sector0_messages(&mut app);
        let fb = msgs
            .iter()
            .find_map(|(_, m)| match m {
                ServerMessage::SpotFeedback(f) => Some(*f),
                _ => None,
            })
            .expect("SpotFeedback emitted");
        assert!(
            !fb.hit,
            "spoofed distant msg.eye_pos must NOT spot enemy vehicle across the map"
        );

        // 2) Move player genuinely to (0, 0, -40) and reset cooldown -> spotting succeeds.
        app.world_mut()
            .get_mut::<Transform>(player)
            .expect("player tf")
            .translation = DVec3::new(0.0, 0.0, -40.0);
        *app.world_mut().resource_mut::<TacticalIntelState>() = TacticalIntelState::default();
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::SpotTargetRequest(SpotTargetRequestMsg {
                    eye_pos: spoofed_eye,
                    look_dir: to_enemy.to_array(),
                    flags: 0,
                }),
            });
        app.world_mut().run_schedule(FixedUpdate);
        let msgs2 = drain_test_sector0_messages(&mut app);
        let fb2 = msgs2
            .iter()
            .find_map(|(_, m)| match m {
                ServerMessage::SpotFeedback(f) => Some(*f),
                _ => None,
            })
            .expect("SpotFeedback emitted at genuine position");
        assert!(fb2.hit && fb2.target_id == Some(enemy_id));
    }

    #[test]
    fn smoke_and_fpe_require_alive_and_fpe_emits_crew_cue() {
        use sector0_protocol::ClientMessage;

        let mut app = build_packet_test_app();
        let (veh_ent, vid) = spawn_test_vehicle(
            &mut app,
            "m1a2_sepv3_abrams",
            glam::DVec3::new(0.0, 0.0, 0.0),
            TEAM_FRIENDLY,
        );
        let session = PlayerSession(14);
        let mut downed_med = PlayerMedical::default();
        downed_med.0.life_state = LifeState::Downed { bleedout_s: 30.0 };
        let player = app
            .world_mut()
            .spawn((
                Player,
                Owner(session),
                Transform::from_translation(DVec3::ZERO),
                TeleportState::default(),
                downed_med,
                VehicleOccupant {
                    vehicle_entity: veh_ent,
                    vehicle_id: vid,
                    seat_id: "driver_main".into(),
                    role: SeatRole::DriverMain,
                },
            ))
            .id();
        {
            let mut v = app.world_mut().get_mut::<Vehicle>(veh_ent).expect("veh");
            v.seats.insert("driver_main".into(), player);
            v.damage.fuel_fire_active = true;
            v.damage.fpe_charges = 2;
        }
        let initial_smoke = app
            .world()
            .get::<Vehicle>(veh_ent)
            .expect("veh")
            .smoke_charges;

        // 1) Downed player: both SmokeDeploy and FireExtinguisher are blocked.
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write_batch([
                Sector0ClientPacket {
                    entity: player,
                    session,
                    message: ClientMessage::SmokeDeploy,
                },
                Sector0ClientPacket {
                    entity: player,
                    session,
                    message: ClientMessage::FireExtinguisher,
                },
            ]);
        app.world_mut().run_schedule(FixedUpdate);
        let v_downed = app.world().get::<Vehicle>(veh_ent).expect("veh");
        assert_eq!(v_downed.smoke_charges, initial_smoke);
        assert!(v_downed.damage.fuel_fire_active);
        assert_eq!(v_downed.damage.fpe_charges, 2);
        assert!(app.world().resource::<SmokeClouds>().0.is_empty());

        // 2) Dead player: both SmokeDeploy and FireExtinguisher are blocked.
        app.world_mut()
            .get_mut::<PlayerMedical>(player)
            .expect("med")
            .0
            .life_state = LifeState::Dead;
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write_batch([
                Sector0ClientPacket {
                    entity: player,
                    session,
                    message: ClientMessage::SmokeDeploy,
                },
                Sector0ClientPacket {
                    entity: player,
                    session,
                    message: ClientMessage::FireExtinguisher,
                },
            ]);
        app.world_mut().run_schedule(FixedUpdate);
        let v_dead = app.world().get::<Vehicle>(veh_ent).expect("veh");
        assert_eq!(v_dead.smoke_charges, initial_smoke);
        assert!(v_dead.damage.fuel_fire_active);
        assert_eq!(v_dead.damage.fpe_charges, 2);
        let _ = drain_test_sector0_messages(&mut app);

        // 3) Alive player: both succeed and FireExtinguisher emits crew VehicleCue.
        app.world_mut()
            .get_mut::<PlayerMedical>(player)
            .expect("med")
            .0
            .life_state = LifeState::Alive;
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write_batch([
                Sector0ClientPacket {
                    entity: player,
                    session,
                    message: ClientMessage::SmokeDeploy,
                },
                Sector0ClientPacket {
                    entity: player,
                    session,
                    message: ClientMessage::FireExtinguisher,
                },
            ]);
        app.world_mut().run_schedule(FixedUpdate);
        let v_alive = app.world().get::<Vehicle>(veh_ent).expect("veh");
        assert_eq!(v_alive.smoke_charges, initial_smoke - 1);
        assert!(!v_alive.damage.fuel_fire_active);
        assert_eq!(v_alive.damage.fpe_charges, 1);
        assert!(!app.world().resource::<SmokeClouds>().0.is_empty());

        let msgs = drain_test_sector0_messages(&mut app);
        assert!(
            msgs.iter().any(|(s, m)| {
                *s == session
                    && matches!(
                        m,
                        ServerMessage::VehicleCue(c)
                            if c.vehicle_id == vid
                                && c.kind == VehicleCueKind::CrewVoice(CrewVoiceKind::RepairDone)
                    )
            }),
            "FireExtinguisher activation must emit a crew VehicleCue confirmation, got msgs={msgs:?}"
        );
    }

    #[test]
    fn supply_zones_replenish_mbt_and_spg_ammo_mg_smoke_fpe_and_era() {
        let catalog = VehicleCatalog::load_default();
        let abrams_spec = catalog.get("m1a2_sepv3_abrams").expect("abrams spec");
        let pad = glam::DVec3::new(14.0, -60.0, 8.0);
        let zones = SupplyZones(vec![pad]);

        let mut abrams = Vehicle::new(1, abrams_spec, pad + glam::DVec3::new(3.0, 0.0, 0.0), 0.0);
        let full_total = abrams
            .damage
            .bustle_ammo_count
            .saturating_add(abrams.damage.hull_ammo_count);
        let full_smoke = abrams.smoke_charges;

        // Deplete 2 main shells, coax/HMG reserve, 2 smokes, 1 FPE, and 2 ERA plates.
        assert!(abrams.damage.consume_main_ammo());
        assert!(abrams.damage.consume_main_ammo());
        if let Some(s0) = abrams.per_slot_ammo.first_mut() {
            *s0 = s0.saturating_sub(2);
        }
        let mg_idx = abrams_spec
            .weapons
            .iter()
            .position(|w| !w.role.is_primary() && w.reserve_ammo > 0)
            .expect("abrams coax/HMG weapon");
        abrams.mg_reserve_ammo[mg_idx] = 0;
        abrams.smoke_charges = full_smoke.saturating_sub(2);
        abrams.damage.fpe_charges = 0;
        let era_plates: Vec<String> = abrams_spec
            .armor_plates
            .iter()
            .filter(|p| p.material == ArmorMaterial::Era && p.era_charges > 0)
            .take(2)
            .map(|p| p.id.clone())
            .collect();
        assert_eq!(era_plates.len(), 2, "Abrams spec must define ERA plates");
        for pid in &era_plates {
            abrams.damage.plate_era_charges.insert(pid.clone(), 0);
        }
        assert_eq!(abrams.damage.era_depleted_mask(abrams_spec).count_ones(), 2);

        // Moving too fast inside supply zone must NOT resupply.
        let (moved_any, _) = tick_supply_zone_resupply(&mut abrams, abrams_spec, 3.0, Some(&zones), 2.0);
        assert!(!moved_any);

        // First 1.5 s pulse restores +1 shell, MG ammo, +1 smoke, +1 FPE, and 1 of 2 ERA plates.
        let (p1_any, p1_done) =
            tick_supply_zone_resupply(&mut abrams, abrams_spec, 0.0, Some(&zones), SUPPLY_RESUPPLY_INTERVAL_S);
        assert!(p1_any);
        assert!(!p1_done);
        assert_eq!(
            abrams
                .damage
                .bustle_ammo_count
                .saturating_add(abrams.damage.hull_ammo_count),
            full_total - 1
        );
        assert!(abrams.mg_reserve_ammo[mg_idx] > 0);
        assert_eq!(abrams.smoke_charges, full_smoke - 1);
        assert_eq!(abrams.damage.fpe_charges, 1);
        assert_eq!(abrams.damage.era_depleted_mask(abrams_spec).count_ones(), 1);

        // Additional pulses top everything back to full capacity and clear era_depleted_mask.
        for _ in 0..20 {
            let (_, done) = tick_supply_zone_resupply(
                &mut abrams,
                abrams_spec,
                0.0,
                Some(&zones),
                SUPPLY_RESUPPLY_INTERVAL_S,
            );
            if done {
                break;
            }
        }
        assert_eq!(
            abrams
                .damage
                .bustle_ammo_count
                .saturating_add(abrams.damage.hull_ammo_count),
            full_total
        );
        assert_eq!(
            abrams.per_slot_ammo.iter().copied().sum::<u16>(),
            full_total
        );
        assert_eq!(
            abrams.mg_reserve_ammo[mg_idx],
            abrams_spec.weapons[mg_idx].reserve_ammo
        );
        assert_eq!(abrams.smoke_charges, full_smoke);
        assert_eq!(abrams.damage.fpe_charges, DEFAULT_MAX_FPE_CHARGES);
        assert_eq!(abrams.damage.era_depleted_mask(abrams_spec), 0);

        // Verify SPG (PzH 2000) also replenishes its 155 mm AmmoRack in SupplyZones.
        if let Some(pzh_spec) = catalog.get("pzh_2000") {
            let mut pzh = Vehicle::new(2, pzh_spec, pad, 0.0);
            let pzh_full = pzh
                .damage
                .bustle_ammo_count
                .saturating_add(pzh.damage.hull_ammo_count);
            assert!(pzh.damage.consume_main_ammo());
            if let Some(s0) = pzh.per_slot_ammo.first_mut() {
                *s0 = s0.saturating_sub(1);
            }
            pzh.damage.fpe_charges = 1;
            let (spg_any, spg_done) = tick_supply_zone_resupply(
                &mut pzh,
                pzh_spec,
                0.0,
                Some(&zones),
                SUPPLY_RESUPPLY_INTERVAL_S,
            );
            assert!(spg_any && spg_done);
            assert_eq!(
                pzh.damage
                    .bustle_ammo_count
                    .saturating_add(pzh.damage.hull_ammo_count),
                pzh_full
            );
            assert_eq!(pzh.damage.fpe_charges, DEFAULT_MAX_FPE_CHARGES);
        }
    }

    #[test]
    fn vehicle_state_distance_culling_respects_320m_seated_and_strategic_camera() {
        let mut world = bevy_ecs::world::World::new();
        let veh_a = world.spawn_empty().id();
        let veh_b = world.spawn_empty().id();
        let veh_pos = glam::DVec3::new(0.0, -60.0, 0.0);

        let near = VehicleStateRecipient {
            session: PlayerSession(1),
            pos: DVec3::new(319.0, -60.0, 0.0),
            seated_vehicle: None,
            strategic_center_xz: None,
            uav_pos_xz: None,
        };
        assert!(should_send_vehicle_state_to_recipient(veh_a, veh_pos, &near));

        let far = VehicleStateRecipient {
            session: PlayerSession(2),
            pos: DVec3::new(321.0, -60.0, 0.0),
            seated_vehicle: None,
            strategic_center_xz: None,
            uav_pos_xz: None,
        };
        assert!(!should_send_vehicle_state_to_recipient(veh_a, veh_pos, &far));

        let seated_far = VehicleStateRecipient {
            session: PlayerSession(3),
            pos: DVec3::new(1000.0, -60.0, 0.0),
            seated_vehicle: Some(veh_a),
            strategic_center_xz: None,
            uav_pos_xz: None,
        };
        assert!(should_send_vehicle_state_to_recipient(
            veh_a,
            veh_pos,
            &seated_far
        ));
        assert!(!should_send_vehicle_state_to_recipient(
            veh_b,
            veh_pos,
            &seated_far
        ));

        let strategic_in_range = VehicleStateRecipient {
            session: PlayerSession(4),
            pos: DVec3::new(1200.0, -60.0, 0.0),
            seated_vehicle: None,
            strategic_center_xz: Some((200.0, 0.0, VEHICLE_STATE_SYNC_RANGE_M)),
            uav_pos_xz: None,
        };
        assert!(should_send_vehicle_state_to_recipient(
            veh_a,
            veh_pos,
            &strategic_in_range
        ));

        let strategic_out_of_range = VehicleStateRecipient {
            session: PlayerSession(5),
            pos: DVec3::new(1200.0, -60.0, 0.0),
            seated_vehicle: None,
            strategic_center_xz: Some((600.0, 0.0, VEHICLE_STATE_SYNC_RANGE_M)),
            uav_pos_xz: None,
        };
        assert!(!should_send_vehicle_state_to_recipient(
            veh_a,
            veh_pos,
            &strategic_out_of_range
        ));

        let uav_in_range = VehicleStateRecipient {
            session: PlayerSession(6),
            pos: DVec3::new(1500.0, -60.0, 0.0),
            seated_vehicle: None,
            strategic_center_xz: None,
            uav_pos_xz: Some((100.0, 100.0)),
        };
        assert!(should_send_vehicle_state_to_recipient(
            veh_a,
            veh_pos,
            &uav_in_range
        ));
    }

    #[test]
    fn rate_limits_cap_map_tiles_lrf_ping_and_indirect_aim_sustained_rates() {
        let mut world = bevy_ecs::world::World::new();
        let p = world.spawn_empty().id();
        let mut rl = VehiclePacketRateLimits::default();

        // MapTilesRequest: allows burst of 4, rejects 5th immediately, refills after 10 ticks (500 ms).
        for _ in 0..4 {
            assert!(rl.allow_map_tiles(p, 1));
        }
        assert!(!rl.allow_map_tiles(p, 1));
        assert!(!rl.allow_map_tiles(p, 9));
        assert!(rl.allow_map_tiles(p, 11));

        // LrfPing: allows burst of 2, rejects 3rd immediately, refills after 5 ticks (250 ms).
        assert!(rl.allow_lrf_ping(p, 1));
        assert!(rl.allow_lrf_ping(p, 1));
        assert!(!rl.allow_lrf_ping(p, 1));
        assert!(!rl.allow_lrf_ping(p, 5));
        assert!(rl.allow_lrf_ping(p, 6));

        // IndirectAimRequest: allows burst of 3, rejects 4th immediately, refills at 0.75/tick (15 Hz).
        for _ in 0..3 {
            assert!(rl.allow_indirect_aim(p, 1));
        }
        assert!(!rl.allow_indirect_aim(p, 1));
        assert!(!rl.allow_indirect_aim(p, 2));
        assert!(rl.allow_indirect_aim(p, 3));

        // Sustained 10 Hz (every 2 ticks) must pass continuously with zero drops.
        for step in 1..=10 {
            assert!(
                rl.allow_indirect_aim(p, 3 + step * 2),
                "10 Hz IndirectAimRequest must not be rate-limited"
            );
        }

        // Sustained 20 Hz spam from empty bucket is capped to 15 packets / 20 ticks (15 Hz).
        let p2 = world.spawn_empty().id();
        for _ in 0..3 {
            assert!(rl.allow_indirect_aim(p2, 1));
        }
        assert!(!rl.allow_indirect_aim(p2, 1));
        let mut allowed_in_1s = 0_u32;
        for tick in 2..=21 {
            if rl.allow_indirect_aim(p2, tick) {
                allowed_in_1s += 1;
            }
        }
        assert_eq!(allowed_in_1s, 15);

        // Smooth bloom re-push delta threshold (0.015 vs previous jerky 0.04).
        assert!((INDIRECT_BLOOM_PUSH_DELTA - 0.015).abs() < 1e-6);

        // Map-tile unloaded fallback tracks player elevation when world chunks are unloaded.
        assert_eq!(
            resolve_map_tile_fallback_y(None, None, DVec3::new(10.0, 64.4, -20.0), -60),
            64
        );
        assert_eq!(
            resolve_map_tile_fallback_y(None, None, DVec3::new(0.0, -60.0, 0.0), -60),
            -60
        );
        assert_eq!(
            resolve_map_tile_fallback_y(None, None, DVec3::new(0.0, f64::NAN, 0.0), -60),
            -60
        );
    }
}
