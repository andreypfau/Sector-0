use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{MessageReader, MessageWriter};
use bevy_ecs::prelude::{
    Commands, DetectChangesMut, IntoScheduleConfigs, Query, Res, ResMut, Resource, Single, With,
    Without,
};
use bevy_ecs::system::SystemParam;
use bevy_math::DVec3 as BevyDVec3;
use glam::{DVec3, Vec3};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_item::{RequestSource, Selected, Slots};
use mcrs_minecraft_engine_player::{
    PoseSystems, TeleportState, player_network_id, process_movement,
};
use mcrs_minecraft_engine_shared::{OutboundPlayerPacket, PacketPayload, to};
use mcrs_minecraft_engine_world::block_update::BlockSetRequest;
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::{DimensionView, WorldView};
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_item_component::CustomData;
use mcrs_minecraft_item_table::ItemTable;
use mcrs_minecraft_pose::Pose;
use mcrs_minecraft_protocol_game::clientbound::ClientboundLevelEvent;
use mcrs_minecraft_simulation::BlockUpdateFlags;
use mcrs_minecraft_vanilla_inventory::VanillaInventoryRequests;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, BlockStateId};
use sector0_ballistics::{BoneWorldTransforms, trace_armor_layers, trace_deco_cubes};
use sector0_data::armor::ModuleKind;
use sector0_data::vehicle::VehicleSpec;
use sector0_medical::armor_hook::{
    ArmorLoadout, ArmorSurfaceResult, EvaluatedArmorHit,
    evaluate_armored_hit_with_angle,
};
use sector0_medical::{
    AnatomicalHit, BallisticWoundParams, BodyZone, DISMEMBER_CALIBER_MM, DamageCause,
    DismembermentKind, LifeState, LimpMode, apply_anatomical_damage,
    apply_anatomical_damage_with_params,
};
use sector0_protocol::arsenal::{BipodState, bipod_supported, bipod_timing, cycle_s, draw_s};
use sector0_protocol::messages::{
    ArmorImpactEventMsg, BODY_ACTION_CLIMB_2B, BODY_ACTION_CUSTOMIZE, BODY_ACTION_DRAW,
    BODY_ACTION_DRAW_FIRST, BODY_ACTION_FIRE_MODE, BODY_ACTION_GOGGLES_TOGGLE,
    BODY_ACTION_GRENADE_COOK, BODY_ACTION_GRENADE_PIN, BODY_ACTION_GRENADE_WINDUP_UNDERHAND,
    BODY_ACTION_HOLSTER, BODY_ACTION_INSPECT, BODY_ACTION_ITEM_PLACE, BODY_ACTION_ITEM_RECOVER,
    BODY_ACTION_ITEM_THROW, BODY_ACTION_MAG_CHECK, BODY_ACTION_MAG_PACK, BODY_ACTION_MANTLE_1B,
    BODY_ACTION_MELEE_BASH, BODY_ACTION_MINE_BLOCK, BODY_ACTION_NONE, BODY_ACTION_PUNCH_AIR_L,
    BODY_ACTION_PUNCH_AIR_R, BODY_ACTION_PUNCH_HIT, BODY_ACTION_RELOAD_CANCEL,
    BODY_ACTION_RELOAD_DRY, BODY_ACTION_RELOAD_EMPTY_START, BODY_ACTION_RELOAD_END,
    BODY_ACTION_RELOAD_LOOP, BODY_ACTION_RELOAD_START, BODY_ACTION_RELOAD_TAC,
    BODY_ACTION_TAC_TOGGLE, BODY_FLAG_ADS, BODY_FLAG_AIRBORNE, BODY_FLAG_CRAWLING,
    BODY_FLAG_CROUCHING, BODY_FLAG_LIMP_SHIFT, BODY_FLAG_MOVING, BODY_FLAG_PRONE,
    BODY_FLAG_ROLL_PRONE, BODY_FLAG_ROLLING, BODY_FLAG_SPRINTING, BODY_FLAG_TAC_SPRINTING,
    ClientMessage, MOVEMENT_EVENT_CLIMB_2B, MOVEMENT_EVENT_DRAW_START,
    MOVEMENT_EVENT_GRENADE_CANCEL, MOVEMENT_EVENT_GRENADE_COOK, MOVEMENT_EVENT_GRENADE_PIN,
    MOVEMENT_EVENT_HOLSTER_START, MOVEMENT_EVENT_INSPECT, MOVEMENT_EVENT_JUMP,
    MOVEMENT_EVENT_MANTLE_1B, MOVEMENT_EVENT_MELEE_BASH, MOVEMENT_EVENT_MINE_BLOCK,
    MOVEMENT_EVENT_PUNCH_AIR, MOVEMENT_EVENT_PUNCH_HIT, MOVEMENT_EVENT_ROLL,
    MOVEMENT_EVENT_VAULT_1B, MOVEMENT_FLAG_ADS_HELD, MOVEMENT_FLAG_HOLD_BREATH,
    MOVEMENT_FLAG_MOUNTED, MOVEMENT_FLAG_SPRINTING, MOVEMENT_FLAG_TAC_SPRINTING,
    MUTILATION_STAGE_DESTROYED, MagPackActionMsg, MagPackSessionSyncMsg, NPC_AI_FLAG_CROUCHING,
    NpcPosture, PlayerBodyAnimSyncMsg, PlayerCombatFlinchMsg, PlayerMovementEventMsg,
    PlayerStaminaSyncMsg, PlayerStanceRequestMsg, PlayerStanceSyncMsg, PlayerVocalEventMsg,
    PlayerWeaponVisualSyncMsg, RELOAD_PHASE_CYCLIC_CANCEL, RELOAD_PHASE_CYCLIC_EMPTY_START,
    RELOAD_PHASE_CYCLIC_END, RELOAD_PHASE_CYCLIC_LOOP, RELOAD_PHASE_CYCLIC_START, RELOAD_PHASE_DRY,
    RELOAD_PHASE_IDLE, RELOAD_PHASE_TACTICAL, STAMINA_FLAG_ARM_EXHAUSTED,
    STAMINA_FLAG_CREATIVE_EXEMPT, STAMINA_FLAG_EXERTION_HEAVY, STAMINA_FLAG_LEG_EXHAUSTED,
    ServerMessage, TACTICAL_FLAG_LEAN_MASK, VOCAL_EXERTION_BREATH, VOCAL_JUMP_EFFORT,
    VOCAL_PAIN_FRACTURE, WeaponActionRequestMsg, WeaponAttachSwapRequestMsg, WeaponBulletBounceMsg,
    WeaponBulletImpactMsg, WeaponFireRequestMsg, WeaponHitFeedbackMsg, WeaponObstructionSyncMsg,
    WeaponShotBroadcastMsg, WeaponStateSyncMsg, pack_body_action_cycle,
    pack_reload_state,
};
use sector0_weapons::{
    ActiveMagPackSession, AmmoBoxStack, AmmoDef, AttachSlotKind, BulletFlightState, FireReject,
    MAX_MAG_CAPACITY, MagazineStack, MaterialImpactOutcome, PackReject, PlayerStaminaState,
    PlayerStance, ReloadKind, STAMINA_MAX, StaminaStepInput, StanceControllerState,
    StanceTransitionOutcome, TacticalMode, VoxelMaterialClass, WeaponCatalog, WeaponClass,
    WeaponDef, WeaponDispersionInput, WeaponDispersionModel, WeaponInstanceState,
    apply_dispersion_cone, bump_rapid_bloom, compute_prone_wall_adjustment,
    compute_prone_wall_push_xz, cool_barrel_heat, default_base_moa, is_muzzle_shot_blocked,
    resolve_anatomical_hit_for_stance, resolve_voxel_impact, sample_pellet_directions,
    shotgun_barrel_spread_mult, step_dispersion_dynamics, to_medical_hit_input,
};

use crate::add_dimension_scoped_plugin;
use crate::ballistics_plugin::{
    ActiveProjectile, ActiveProjectiles, MAX_ACTIVE_FRAGMENTS, enforce_fragment_pool_cap,
    is_unloaded_ground_column, next_unit_f32, ray_segment_capsule_hit, segment_hits_vehicle_sphere,
    splitmix64, unloaded_ground_hit,
};
use crate::destruct_plugin::{ExplosionRequest, SectorRestoreJournalRes, TickBrokenBlocks};
use crate::equipment_items::{EquipmentRequestSource, replace_slot_stack};
use crate::intel_plugin::TEAM_FRIENDLY;
use crate::map_atlas::MapSurfaceAtlas;
use crate::medical_plugin::{
    PlayerCorpseEntity, PlayerMedical, PlayerMedicalDamageEvent, PlayerPostureState,
    apply_corpse_ballistic_damage, apply_corpse_kinetic_impulse, is_invulnerable_gamemode,
};
use crate::net_bridge::{Sector0ClientPacket, broadcast_sector0, send_sector0_to_player};
use crate::npc_plugin::lod::SpatialNpcRef;
use crate::npc_plugin::{
    AiAcousticBus, AiSoundEvent, AiSoundKind, BulletWhizSegment, NpcSpatialIndex, RagdollNpc,
    angle_of_xz, wrap_angle_rad,
};
use crate::uav_plugin::{UavCatalog, UavRegistry, resolve_projectile_against_uavs_detailed};
use crate::vehicle_plugin::{
    NextIds, Vehicle, VehicleCatalog, VehicleOccupant, compute_vehicle_bones,
};
use crate::weapon_items::{
    ITEM_ID_AK12_2023, ITEM_ID_AMMO_BOX_556, ITEM_ID_AWM_338, ITEM_ID_DEAGLE_50, ITEM_ID_GLOCK17,
    ITEM_ID_M4A1_BLOCK2, ITEM_ID_MUZZLE_762_PBS_SUPP, ITEM_ID_MUZZLE_AK12_BRAKE,
    ITEM_ID_MUZZLE_AK12_SUPPRESSOR, ITEM_ID_MUZZLE_AWM_BRAKE, ITEM_ID_MUZZLE_AWM_SUPPRESSOR,
    ITEM_ID_MUZZLE_GK02_BRAKE, ITEM_ID_MUZZLE_LMG_HEAVY_COMP, ITEM_ID_MUZZLE_M4_SF3P,
    ITEM_ID_MUZZLE_PISTOL_9MM_SUPP, ITEM_ID_MUZZLE_SALVO12_SUPP, ITEM_ID_MUZZLE_SOCOM556_RC2,
    ITEM_ID_MUZZLE_SVDS_FLASH,
    ITEM_ID_S0_CINDER, ITEM_ID_S0_DUNE, ITEM_ID_S0_EMBER, ITEM_ID_S0_NOCTURNE, ITEM_ID_S0_OCHRE,
    ITEM_ID_S0_RIFT, ITEM_ID_S0_SLATE, ITEM_ID_S0_STORM, ITEM_ID_S0_TAIGA, ITEM_ID_SVDS,
    ammo_box_id_for_ammo, build_ammo_box_stack_catalog, build_attachment_stack,
    build_magazine_stack_catalog, build_weapon_stack_catalog, next_item_nonce, read_item_nonce,
    read_slot_ammo_box_catalog, read_slot_attachment, read_slot_magazine, read_slot_weapon,
};

const EMBEDDED_WEAPONS_CATALOG: &str = include_str!("../../../assets/weapons/weapons_catalog.json");

const FIXED_TICK_DT_S: f32 = 0.05;
const FIXED_TICK_DT_MS: u64 = 50;
const MAIN_INVENTORY_SLOTS: u16 = 36;
const HOTBAR_SLOTS: usize = 9;
const MAX_MUZZLE_EYE_DIST_M: f64 = 2.2;
pub(crate) const SHOT_BROADCAST_RANGE_M: f64 = 450.0;
const IMPACT_BROADCAST_RANGE_M: f64 = 96.0;
const STANCE_BROADCAST_RANGE_M: f64 = 96.0;
const VISUAL_BROADCAST_RANGE_M: f64 = 96.0;
const DRAW_FIRE_LOCKOUT_S: f32 = 0.70;
const DRAW_FIRST_FIRE_LOCKOUT_S: f32 = 1.10;
const ROLL_DURATION_S: f32 = 0.55;
const ROLL_COOLDOWN_S: f32 = 1.15;
const TAC_SPRINT_MAX_DURATION_S: f32 = 4.0;
const MELEE_BASH_COOLDOWN_S: f32 = 0.45;
const MELEE_BASH_RANGE_M: f64 = 2.65;
const MELEE_BASH_HALF_CONE_COS: f64 = 0.82; // ~70 deg cone matching client 1P bash sweep
const MELEE_BASH_DAMAGE_HP: f32 = 34.0; // Heavy rifle-butt strike (3 hits to down thorax)
const BODY_SYNC_HEARTBEAT_TICKS: u32 = 4; // 5 Hz at 20 TPS
pub(crate) const BULLET_MAX_AGE_S: f32 = 4.5;
const MAX_BULLET_SUBSTEPS_PER_TICK: usize = 4;
const TANK_HEAVY_ARMOR_MIN_RHA_MM: f32 = 12.0;
const ENCLOSURE_PROBE_DIST_M: f64 = 8.0;
const TACTICAL_FLAG_NVG_BIT: u8 = 1 << 3;
const TACTICAL_FLAG_CLIENT_MASK: u8 = TACTICAL_FLAG_NVG_BIT | TACTICAL_FLAG_LEAN_MASK;
pub(crate) const NPC_VS_PLAYER_DAMAGE_MULT: f32 = 0.70;
const LEVEL_EVENT_BLOCK_BREAK: i32 = 2001;
const LEVEL_EVENT_FENCE_GATE_OPEN: i32 = 1008;
const DOOR_SOUND_BROADCAST_RANGE_M: f64 = 48.0;
const DOOR_BREACH_AI_SOUND_RANGE_M: f32 = 28.0;
const GLASS_BREAK_AI_SOUND_RANGE_M: f32 = 22.0;
const MAX_DRAWN_NONCES: usize = 128;
const CLOSE_SHOTGUN_RANGE_M: f32 = 7.0;

// Wire reject reasons for `WeaponStateSync (0x30)`.
pub const REJECT_NONE: u8 = 0;
pub const REJECT_RATE_LIMITED: u8 = 1;
pub const REJECT_EMPTY_CHAMBER: u8 = 2;
pub const REJECT_WALL_OBSTRUCTED: u8 = 3;
pub const REJECT_DIVE_OR_CRAWL_LOCKOUT: u8 = 4;
pub const REJECT_RELOADING: u8 = 5;
pub const REJECT_INVALID_WEAPON: u8 = 6;
pub const REJECT_INCOMPATIBLE_ATTACH: u8 = 7;
pub const REJECT_INVENTORY_FULL: u8 = 8;
pub const REJECT_INVALID_SLOT: u8 = 9;
pub const REJECT_NO_COMPATIBLE_MAG: u8 = 10;

// Wire reload states for `WeaponStateSync (0x30)`.
pub const RELOAD_STATE_IDLE: u8 = 0;
pub const RELOAD_STATE_TACTICAL: u8 = 1;
pub const RELOAD_STATE_DRY: u8 = 2;

// Wire action opcodes for `WeaponActionRequest (0x31)`.
pub const ACTION_RELOAD_START: u8 = 0;
pub const ACTION_RELOAD_CANCEL: u8 = 1;
pub const ACTION_CYCLE_FIRE_MODE: u8 = 2;
pub const ACTION_TOGGLE_TACTICAL: u8 = 3;
pub const ACTION_CYCLE_TACTICAL_MODE: u8 = 4;
pub const ACTION_MAG_CHECK: u8 = 5;
pub const ACTION_TOGGLE_CUSTOMIZE_MODE: u8 = 6;

// Wire mag-pack opcodes for `MagPackAction (0x33)`.
pub const MAG_PACK_OPEN: u8 = 0;
pub const MAG_PACK_CLOSE: u8 = 1;
pub const MAG_PACK_SWITCH_BOX: u8 = 2;
pub const MAG_PACK_LOAD_ONE: u8 = 3;
pub const MAG_PACK_UNLOAD_ONE: u8 = 4;

// Wire reject reasons for `MagPackSessionSync (0x34)`.
pub const PACK_REJECT_NONE: u8 = 0;
pub const PACK_REJECT_SESSION_CLOSED: u8 = 1;
pub const PACK_REJECT_TOO_FAST: u8 = 2;
pub const PACK_REJECT_SLOT_TAMPERED: u8 = 3;
pub const PACK_REJECT_INCOMPATIBLE_CALIBER: u8 = 4;
pub const PACK_REJECT_MAG_FULL: u8 = 5;
pub const PACK_REJECT_BOX_EMPTY: u8 = 6;
pub const PACK_REJECT_MAG_EMPTY: u8 = 7;
pub const PACK_REJECT_BOX_FULL: u8 = 8;
pub const PACK_REJECT_AMMO_MISMATCH: u8 = 9;
pub const PACK_REJECT_INVALID_SLOT: u8 = 10;

/// Server-wide firearms catalog loaded from `assets/weapons/weapons_catalog.json` (with embedded fallback).
#[derive(Resource, Debug, Clone)]
pub struct WeaponServerRegistry {
    catalog: WeaponCatalog,
}

impl Default for WeaponServerRegistry {
    fn default() -> Self {
        Self::load_default()
    }
}

impl WeaponServerRegistry {
    pub fn load_default() -> Self {
        for candidate in [
            "assets/weapons/weapons_catalog.json",
            "../assets/weapons/weapons_catalog.json",
            "../../assets/weapons/weapons_catalog.json",
        ] {
            let path = Path::new(candidate);
            if let Ok(raw) = std::fs::read_to_string(path)
                && let Ok(catalog) = WeaponCatalog::load_from_json(&raw)
            {
                return Self { catalog };
            }
        }
        match WeaponCatalog::load_from_json(EMBEDDED_WEAPONS_CATALOG) {
            Ok(catalog) => Self { catalog },
            Err(err) => {
                bevy_log::error!(%err, "failed to load embedded weapons_catalog.json");
                Self {
                    catalog: WeaponCatalog {
                        schema_version: 1,
                        units_per_meter: 32.0,
                        weapons: Vec::new(),
                        ammo: Vec::new(),
                        attachments: Vec::new(),
                        ammo_boxes: Vec::new(),
                        material_ballistics: Vec::new(),
                    },
                }
            }
        }
    }

    pub fn catalog(&self) -> &WeaponCatalog {
        &self.catalog
    }
}

/// Monotonic 20 Hz simulation clock & PRNG state for firearms timing and ricochet rolls.
#[derive(Resource, Debug, Clone)]
pub struct WeaponSimClock {
    pub now_ms: u64,
    pub tick: u32,
    pub rng_state: u64,
}

impl Default for WeaponSimClock {
    fn default() -> Self {
        Self {
            now_ms: 1_000,
            tick: 0,
            rng_state: 0x5EED_C0DE_5450_5560,
        }
    }
}

/// Stage of a shell-by-shell cyclic reload (e.g. tubular-magazine shotguns).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CyclicReloadStage {
    Start,
    EmptyStart,
    Loop { cycle_index: u8 },
    End { cycle_index: u8 },
    Cancel { cycle_index: u8 },
}

impl CyclicReloadStage {
    pub const fn wire_reload_state(self) -> u8 {
        match self {
            Self::Start => pack_reload_state(RELOAD_PHASE_CYCLIC_START, 0),
            Self::EmptyStart => pack_reload_state(RELOAD_PHASE_CYCLIC_EMPTY_START, 0),
            Self::Loop { cycle_index } => pack_reload_state(RELOAD_PHASE_CYCLIC_LOOP, cycle_index),
            Self::End { cycle_index } => pack_reload_state(RELOAD_PHASE_CYCLIC_END, cycle_index),
            Self::Cancel { cycle_index } => {
                pack_reload_state(RELOAD_PHASE_CYCLIC_CANCEL, cycle_index)
            }
        }
    }

    pub const fn body_action_kind(self) -> u8 {
        match self {
            Self::Start => BODY_ACTION_RELOAD_START,
            Self::EmptyStart => BODY_ACTION_RELOAD_EMPTY_START,
            Self::Loop { .. } => BODY_ACTION_RELOAD_LOOP,
            Self::End { .. } => BODY_ACTION_RELOAD_END,
            Self::Cancel { .. } => BODY_ACTION_RELOAD_CANCEL,
        }
    }

    pub const fn cycle_index(self) -> u8 {
        match self {
            Self::Start | Self::EmptyStart => 0,
            Self::Loop { cycle_index }
            | Self::End { cycle_index }
            | Self::Cancel { cycle_index } => cycle_index,
        }
    }

    pub const fn is_exiting(self) -> bool {
        matches!(self, Self::End { .. } | Self::Cancel { .. })
    }
}

/// Active reload architecture mode bound inside `PendingReload`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PendingReloadMode {
    Magazine {
        mag_slot: u8,
        mag_nonce: u64,
        dry: bool,
    },
    Cyclic {
        stage: CyclicReloadStage,
        box_slot: u8,
        box_nonce: u64,
        speed_scale: f32,
        cancel_requested: bool,
    },
}

/// Pending timed reload bound to exact `(weapon_slot, weapon_nonce)` and magazine/shell source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PendingReload {
    pub weapon_slot: u8,
    pub weapon_nonce: u64,
    pub mode: PendingReloadMode,
    pub remaining_s: f32,
    pub creative_infinite: bool,
}

/// Per-player server-authoritative weapon runtime state.
#[derive(Component, Debug, Clone, Default)]
pub struct PlayerWeaponRuntime {
    pub bipod: BipodState,
    pub active_weapon_nonce: u64,
    pub heat_01: f32,
    pub last_shot_ms: u64,
    pub reload: Option<PendingReload>,
    pub mag_pack: Option<ActiveMagPackSession>,
    pub last_obstruction_q: u8,
    pub last_ads_01_q: u8,
    pub last_tactical_flags: u8,
    pub last_held_weapon_id: String,
    pub last_held_weapon_nonce: u64,
    pub last_drawn_sync_nonce: u64,
    pub last_visual_broadcast_tick: u32,
    pub drawn_nonces: HashSet<u64>,
    drawn_nonce_order: VecDeque<u64>,
    pub draw_lockout_s: f32,
    pub melee_cooldown_s: f32,
    pub active_action_kind: u8,
    pub active_action_elapsed_s: f32,
    pub active_action_duration_s: f32,
    pub parkour_support: Option<(DVec3, f32)>,
    pub throw_underhand: bool,
    pub fire_seq: u16,
    pub last_body_sync_tick: u32,
    pub last_body_sync_flags: u16,
    pub last_body_sync_action: u8,
    pub sprint_out_remaining_s: f32,
    pub landing_shock_01: f32,
    pub rapid_bloom_01: f32,
    pub was_sprinting: bool,
    pub was_airborne: bool,
}

impl PlayerWeaponRuntime {
    pub fn start_body_action(&mut self, action_kind: u8, duration_s: f32) {
        self.parkour_support = None;
        self.active_action_kind = action_kind;
        self.active_action_elapsed_s = 0.0;
        self.active_action_duration_s = duration_s.max(0.05);
        self.throw_underhand = false;
    }

    pub fn body_action_progress_q(&self) -> u8 {
        if self.active_action_kind == BODY_ACTION_NONE || self.active_action_duration_s <= 0.0 {
            return 0;
        }
        let frac = (self.active_action_elapsed_s / self.active_action_duration_s).clamp(0.0, 1.0);
        (frac * 255.0).round() as u8
    }
}

/// Per-player server-authoritative tactical posture (`Standing`, `Crouching`, `Prone`) state.
#[derive(Component, Debug, Clone, Default)]
pub struct PlayerStanceServerState {
    pub controller: StanceControllerState,
    pub prev_pos: Option<BevyDVec3>,
    pub last_broadcast_stance: PlayerStance,
    pub last_broadcast_crawling: bool,
    pub movement_flags: u8,
    pub rolling_elapsed_s: f32,
    pub rolling_duration_s: f32,
    pub roll_prone: bool,
    pub roll_heading: f32,
    pub roll_dir_x_q: i8,
    pub roll_dir_z_q: i8,
    pub roll_cooldown_s: f32,
    pub post_roll_crawl_grace_s: f32,
    pub pushback_grace_s: f32,
    pub tac_sprint_elapsed_s: f32,
    pub last_horiz_speed_mps: f32,
    pub last_vert_speed_mps: f32,
    pub steady_ground_ticks: u8,
    pub stamina: PlayerStaminaState,
    pub external_gear_kg: f32,
    pub last_stamina_sync_tick: u32,
    pub last_stamina_sync: Option<PlayerStaminaSyncMsg>,
    pub last_exertion_vocal_tick: u32,
    pub last_fracture_step_vocal_tick: u32,
}

impl PlayerStanceServerState {
    pub fn is_rolling(&self) -> bool {
        self.rolling_duration_s > 0.0 && self.rolling_elapsed_s < self.rolling_duration_s
    }

    pub fn is_tac_sprinting(&self) -> bool {
        (self.movement_flags & MOVEMENT_FLAG_TAC_SPRINTING) != 0
            && self.tac_sprint_elapsed_s < TAC_SPRINT_MAX_DURATION_S
            && self.stamina.can_tac_sprint(true)
    }

    pub fn roll_progress_q(&self) -> u8 {
        if !self.is_rolling() {
            return 0;
        }
        let frac = (self.rolling_elapsed_s / self.rolling_duration_s).clamp(0.0, 1.0);
        (frac * 255.0).round() as u8
    }

    pub fn reset_on_vehicle_exit(&mut self) {
        self.controller.current = PlayerStance::Standing;
        self.controller.previous = PlayerStance::Standing;
        self.controller.transition_elapsed_s = 0.0;
        self.controller.transition_duration_s = 0.0;
        self.controller.fire_lockout_s = 0.0;
        self.controller.crawl_ready_delay_s = 0.0;
        self.controller.crawling = false;
        self.controller.mounted = false;
        self.rolling_elapsed_s = 0.0;
        self.rolling_duration_s = 0.0;
        self.roll_prone = false;
        self.post_roll_crawl_grace_s = 0.0;
        self.movement_flags = 0;
        self.tac_sprint_elapsed_s = 0.0;
        self.last_broadcast_stance = PlayerStance::Standing;
        self.last_broadcast_crawling = false;
    }
}

/// Per-player wearable armor plates evaluated via `sector0_medical::armor_hook::resolve_armored_hit`.
#[derive(Component, Debug, Clone, Default)]
pub struct PlayerArmorLoadout(pub ArmorLoadout);

/// Marks an `ActiveSmallArmsBullet` fired by a `RagdollNpc` so friendly squadmates
/// on the same `team_id` are never hit and no hit-feedback packet is sent to a fake session.
#[derive(Component, Debug, Clone, Copy)]
pub struct NpcBulletSource {
    pub npc_entity: Entity,
    pub team_id: u8,
}

/// Live small-arms bullet entity stepped continuously at 20 Hz.
#[derive(Component, Debug, Clone)]
pub struct ActiveSmallArmsBullet {
    pub shooter: Entity,
    pub shooter_session: PlayerSession,
    pub shooter_net_id: u32,
    pub state: BulletFlightState,
    pub seed: u64,
    pub age_s: f32,
    pub max_age_s: f32,
    pub last_penetrated_voxel: Option<[i32; 3]>,
    pub head_pop_unhelmeted: bool,
}

#[derive(Clone, Default)]
pub struct Sector0WeaponPlugin;

impl Plugin for Sector0WeaponPlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            let _ = sub_app.try_register_required_components::<Player, PlayerWeaponRuntime>();
            let _ = sub_app.try_register_required_components::<Player, PlayerStanceServerState>();
            let _ = sub_app.try_register_required_components::<Player, PlayerArmorLoadout>();
            sub_app.insert_resource(WeaponServerRegistry::load_default());
            sub_app.init_resource::<WeaponSimClock>();
            sub_app.add_systems(
                FixedUpdate,
                step_prone_movement_and_pushback
                    .in_set(TickSet::ClientInput)
                    .after(process_movement),
            );
            sub_app.add_systems(
                FixedUpdate,
                (
                    process_weapon_client_packets,
                    tick_weapon_runtimes,
                    step_small_arms_bullets,
                )
                    .chain()
                    .in_set(TickSet::Simulate)
                    .after(crate::vehicle_plugin::step_vehicles)
                    .before(crate::destruct_plugin::process_explosions),
            );
            sub_app.add_systems(
                FixedUpdate,
                apply_weapon_stance_pose
                    .after(PoseSystems::Select)
                    .before(PoseSystems::Publish),
            );
        });
    }
}

/// Converts Minecraft player yaw degrees (`0° = +Z`, `180° = -Z`) to Sector-0 yaw radians (`0 = -Z`).
#[inline]
pub fn s0_yaw_from_mc_yaw_deg(mc_yaw_deg: f32) -> f32 {
    if !mc_yaw_deg.is_finite() {
        return 0.0;
    }
    std::f32::consts::PI - mc_yaw_deg.to_radians()
}

/// Converts NPC yaw radians (`0 = +Z`, `fwd = (sin y, 0, cos y)`) to Sector-0 yaw radians (`0 = -Z`).
#[inline]
pub(crate) fn npc_s0_yaw(npc_yaw_rad: f32) -> f32 {
    if !npc_yaw_rad.is_finite() {
        return 0.0;
    }
    wrap_angle_rad(npc_yaw_rad + std::f32::consts::PI)
}

/// Quantizes `[0.0, 1.0]` into `0..=255`.
#[inline]
fn quantize_01(v: f32) -> u8 {
    if !v.is_finite() {
        return 0;
    }
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[inline]
fn is_metal_door_or_trapdoor_path(bare_name: &str) -> bool {
    let name = bare_name.rsplit_once(':').map_or(bare_name, |(_, p)| p);
    name.contains("iron_door")
        || name.contains("iron_trapdoor")
        || name.contains("copper_door")
        || name.contains("copper_trapdoor")
}

#[inline]
fn is_breachable_door_path(bare_name: &str) -> bool {
    let name = bare_name.rsplit_once(':').map_or(bare_name, |(_, p)| p);
    name.ends_with("_door") || name.ends_with("_trapdoor") || name.ends_with("_fence_gate")
}

#[inline]
fn is_12g_ammo(ammo: &AmmoDef) -> bool {
    ammo.caliber_mm() >= 18.0 || ammo.id.starts_with("12g") || ammo.pellet_count > 1
}

#[inline]
fn is_12g_slug(ammo: &AmmoDef) -> bool {
    is_12g_ammo(ammo) && ammo.pellet_count <= 1
}

#[inline]
fn compute_door_ballistic_damage(ammo: &AmmoDef, impact_speed_mps: f32) -> f32 {
    if !impact_speed_mps.is_finite() || impact_speed_mps <= 0.0 {
        return 0.0;
    }
    let vel_ratio = (impact_speed_mps / ammo.muzzle_velocity_mps.max(1.0)).clamp(0.0, 1.5);
    let base = (ammo.flesh_damage * 0.32 + ammo.mass_g * 1.35) * vel_ratio.powf(1.5);
    if is_12g_ammo(ammo) { base * 1.5 } else { base }
}

fn broadcast_level_event_within_range(
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    peer_positions: &[(PlayerSession, DVec3)],
    pos: BlockPos,
    effect: i32,
    effect_data: i32,
    range_m: f64,
) {
    let center = DVec3::new(
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    );
    let max_sq = range_m * range_m;
    for &(session, p) in peer_positions {
        if p.is_finite() && p.distance_squared(center) <= max_sq {
            packets.write(to(
                session,
                PacketPayload::LevelEvent(ClientboundLevelEvent {
                    effect,
                    pos,
                    effect_data,
                    global: false,
                }),
            ));
        }
    }
}

/// Maps Minecraft block identifier path to Spec §4.2 `VoxelMaterialClass` and thin-block chord scale.
pub fn classify_block_name_ballistics(
    bare_name: &str,
    has_collision: bool,
) -> Option<(VoxelMaterialClass, f32)> {
    let name = bare_name.rsplit_once(':').map_or(bare_name, |(_, p)| p);
    if matches!(name, "" | "air" | "void_air" | "cave_air" | "lava") {
        return None;
    }
    if name == "water" {
        return Some((VoxelMaterialClass::Water, 1.0));
    }
    if name.contains("leaves")
        || name.contains("bush")
        || name.contains("vine")
        || name.contains("azalea")
        || name == "cobweb"
        || name == "bamboo"
        || name == "cactus"
        || name == "sugar_cane"
        || name.contains("kelp")
    {
        return Some((VoxelMaterialClass::Foliage, 0.45));
    }
    if name.contains("glass") {
        let thickness = if name.contains("pane") { 0.12 } else { 1.0 };
        return Some((VoxelMaterialClass::Glass, thickness));
    }
    if !has_collision {
        return None;
    }
    if is_metal_door_or_trapdoor_path(name) {
        return Some((VoxelMaterialClass::MetalArmor, 0.75));
    }
    if name.contains("iron_bars") || name.contains("chain") {
        return Some((VoxelMaterialClass::MetalArmor, 0.15));
    }
    if name.contains("iron_block")
        || name.contains("raw_iron")
        || name.contains("gold_block")
        || name.contains("copper_block")
        || name.contains("cut_copper")
        || name.contains("netherite_block")
        || name.contains("anvil")
        || name.contains("cauldron")
        || name.contains("hopper")
        || name.contains("heavy_weighted")
        || name.contains("light_weighted")
        || name.contains("blast_furnace")
        || name.contains("lodestone")
        || name == "bell"
    {
        return Some((VoxelMaterialClass::MetalArmor, 1.0));
    }
    if name.contains("plank")
        || name.contains("log")
        || name.contains("wood")
        || name.contains("stem")
        || name.contains("hyphae")
        || name.contains("fence")
        || name.contains("door")
        || name.contains("trapdoor")
        || name.contains("bookshelf")
        || name.contains("barrel")
        || name.contains("chest")
        || name.contains("crafting_table")
        || name.contains("composter")
        || name.contains("lectern")
        || name.contains("loom")
        || name.contains("note_block")
        || name.contains("jukebox")
        || name.contains("beehive")
        || name.contains("bee_nest")
        || name.contains("bamboo_block")
    {
        let thin = name.contains("fence")
            || name.contains("door")
            || name.contains("trapdoor")
            || name.contains("slab");
        return Some((VoxelMaterialClass::Wood, if thin { 0.25 } else { 1.0 }));
    }
    if matches!(
        name,
        "dirt"
            | "grass_block"
            | "coarse_dirt"
            | "rooted_dirt"
            | "podzol"
            | "mycelium"
            | "mud"
            | "sand"
            | "red_sand"
            | "gravel"
            | "clay"
            | "snow"
            | "snow_block"
            | "soul_sand"
            | "soul_soil"
            | "farmland"
            | "dirt_path"
            | "hay_block"
            | "moss_block"
    ) || name.contains("wool")
    {
        return Some((VoxelMaterialClass::DirtSand, 1.0));
    }
    if (name.contains("brick") && !name.contains("stone_brick"))
        || name.contains("terracotta")
        || name.contains("concrete_powder")
        || name.contains("sandstone")
        || name.contains("calcite")
        || name.contains("tuff")
    {
        return Some((VoxelMaterialClass::BrickPlaster, 1.0));
    }
    Some((VoxelMaterialClass::StoneConcrete, 1.0))
}

/// Abstract voxel sampler shared between live `DimensionView` world queries and deterministic tests.
pub trait SmallArmsVoxelQuery {
    /// Returns ballistic material class & thickness scale (`0.0..=1.0`) for a voxel if bullets interact with it.
    fn sample_ballistic(&self, pos: [i32; 3]) -> Option<(VoxelMaterialClass, f32)>;

    /// Returns `true` if `pos` is a solid physical collider (blocking player standing/legs/muzzle).
    fn is_solid_collider(&self, pos: [i32; 3]) -> bool {
        self.sample_ballistic(pos).is_some_and(|(mat, _)| {
            !matches!(mat, VoxelMaterialClass::Water | VoxelMaterialClass::Foliage)
        })
    }

    /// Intersects ray `(origin, unit dir)` over `[t_enter, t_exit]` against the exact sub-voxel
    /// collision shape of `pos` (doors, slabs, stairs, fences, etc.), returning
    /// `(t_enter, t_exit, entry_normal)`. Default treats non-empty voxels as full `[0,1]^3` cubes.
    fn intersect_voxel_shape(
        &self,
        _pos: [i32; 3],
        _origin: DVec3,
        _dir: DVec3,
        t_enter: f64,
        t_exit: f64,
        entry_normal: Vec3,
    ) -> Option<(f64, f64, Vec3)> {
        let enter = t_enter.max(0.0);
        Some((enter, t_exit.max(enter), entry_normal))
    }

    /// Returns `true` if world point `p` lies strictly inside a solid collision AABB (not in the
    /// open upper/side half of a half-slab or stair block).
    fn is_point_in_solid_collider(&self, p: DVec3) -> bool {
        let voxel = [p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32];
        self.is_solid_collider(voxel)
    }
}

/// Ray vs axis-aligned box intersection over `[t_min, t_max]`; returns `(t_enter, t_exit, hit_normal)`.
fn ray_intersect_aabb(
    origin: DVec3,
    dir: DVec3,
    min_b: DVec3,
    max_b: DVec3,
    t_min: f64,
    t_max: f64,
    fallback_normal: Vec3,
) -> Option<(f64, f64, Vec3)> {
    let mut t0 = t_min;
    let mut t1 = t_max;
    let mut hit_normal = fallback_normal;
    let eps = 1e-12;
    for axis in 0..3 {
        let d = dir[axis];
        let o = origin[axis];
        if d.abs() < eps {
            if o < min_b[axis] || o > max_b[axis] {
                return None;
            }
            continue;
        }
        let inv = 1.0 / d;
        let mut ta = (min_b[axis] - o) * inv;
        let mut tb = (max_b[axis] - o) * inv;
        let mut n = Vec3::ZERO;
        if ta <= tb {
            n[axis] = -1.0;
        } else {
            std::mem::swap(&mut ta, &mut tb);
            n[axis] = 1.0;
        }
        if ta > t0 {
            t0 = ta;
            hit_normal = n;
        }
        if tb < t1 {
            t1 = tb;
        }
        if t0 > t1 {
            return None;
        }
    }
    if t0 <= t1 && t1 >= 0.0 {
        let enter = t0.max(0.0);
        Some((enter, t1.max(enter), hit_normal))
    } else {
        None
    }
}

pub struct McrsSmallArmsVoxelQuery<'a> {
    pub view: &'a DimensionView<'a>,
    pub blocks: &'a Blocks,
    pub tick_broken: Option<&'a HashSet<[i32; 3]>>,
}

impl SmallArmsVoxelQuery for McrsSmallArmsVoxelQuery<'_> {
    fn sample_ballistic(&self, pos: [i32; 3]) -> Option<(VoxelMaterialClass, f32)> {
        if self
            .tick_broken
            .is_some_and(|set| !set.is_empty() && set.contains(&pos))
        {
            return None;
        }
        let state_id = self
            .view
            .block(BlockPos::new(pos[0], pos[1], pos[2]))
            .ok()?;
        if state_id == BlockStateId::AIR {
            return None;
        }
        let state = self.blocks.0.state(state_id);
        let has_collision = !self.blocks.0.shape(state.collision_shape).is_empty();
        let name = self
            .blocks
            .0
            .owner(state_id)
            .map_or("stone", |entry| entry.identifier.path());
        classify_block_name_ballistics(name, has_collision)
    }

    fn is_solid_collider(&self, pos: [i32; 3]) -> bool {
        if self
            .tick_broken
            .is_some_and(|set| !set.is_empty() && set.contains(&pos))
        {
            return false;
        }
        let Ok(state_id) = self.view.block(BlockPos::new(pos[0], pos[1], pos[2])) else {
            return false;
        };
        if state_id == BlockStateId::AIR {
            return false;
        }
        let state = self.blocks.0.state(state_id);
        let has_collision = !self.blocks.0.shape(state.collision_shape).is_empty();
        if !has_collision {
            return false;
        }
        let name = self
            .blocks
            .0
            .owner(state_id)
            .map_or("stone", |entry| entry.identifier.path());
        !matches!(
            classify_block_name_ballistics(name, has_collision),
            Some((VoxelMaterialClass::Foliage | VoxelMaterialClass::Water, _))
        )
    }

    fn intersect_voxel_shape(
        &self,
        pos: [i32; 3],
        origin: DVec3,
        dir: DVec3,
        t_enter: f64,
        t_exit: f64,
        entry_normal: Vec3,
    ) -> Option<(f64, f64, Vec3)> {
        if self
            .tick_broken
            .is_some_and(|set| !set.is_empty() && set.contains(&pos))
        {
            return None;
        }
        let enter_clamped = t_enter.max(0.0);
        let Ok(state_id) = self.view.block(BlockPos::new(pos[0], pos[1], pos[2])) else {
            return Some((enter_clamped, t_exit.max(enter_clamped), entry_normal));
        };
        if state_id == BlockStateId::AIR {
            return None;
        }
        let state = self.blocks.0.state(state_id);
        let boxes = self.blocks.0.shape(state.collision_shape);
        if boxes.is_empty() {
            // Non-colliding ballistic voxels (water, foliage) still occupy the full cell.
            return Some((enter_clamped, t_exit.max(enter_clamped), entry_normal));
        }
        let base = DVec3::new(f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2]));
        let mut best: Option<(f64, f64, Vec3)> = None;
        let mut max_exit = f64::NEG_INFINITY;
        for aabb in boxes {
            let min_b = base
                + DVec3::new(
                    f64::from(aabb.min.x),
                    f64::from(aabb.min.y),
                    f64::from(aabb.min.z),
                );
            let max_b = base
                + DVec3::new(
                    f64::from(aabb.max.x),
                    f64::from(aabb.max.y),
                    f64::from(aabb.max.z),
                );
            if let Some((ht_enter, ht_exit, hn)) =
                ray_intersect_aabb(origin, dir, min_b, max_b, t_enter, t_exit, entry_normal)
            {
                max_exit = max_exit.max(ht_exit);
                if best.is_none_or(|(prev_t, _, _)| ht_enter < prev_t) {
                    best = Some((ht_enter, ht_exit, hn));
                }
            }
        }
        best.map(|(enter, exit, norm)| (enter, exit.max(max_exit), norm))
    }

    fn is_point_in_solid_collider(&self, p: DVec3) -> bool {
        let pos = [p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32];
        if self
            .tick_broken
            .is_some_and(|set| !set.is_empty() && set.contains(&pos))
        {
            return false;
        }
        let Ok(state_id) = self.view.block(BlockPos::new(pos[0], pos[1], pos[2])) else {
            return false;
        };
        if state_id == BlockStateId::AIR {
            return false;
        }
        let state = self.blocks.0.state(state_id);
        let boxes = self.blocks.0.shape(state.collision_shape);
        if boxes.is_empty() {
            return false;
        }
        let name = self
            .blocks
            .0
            .owner(state_id)
            .map_or("stone", |entry| entry.identifier.path());
        if matches!(
            classify_block_name_ballistics(name, true),
            Some((VoxelMaterialClass::Foliage | VoxelMaterialClass::Water, _))
        ) {
            return false;
        }
        let lx = (p.x - f64::from(pos[0])) as f32;
        let ly = (p.y - f64::from(pos[1])) as f32;
        let lz = (p.z - f64::from(pos[2])) as f32;
        let pad = 1e-4_f32;
        boxes.iter().any(|b| {
            lx > b.min.x + pad
                && lx < b.max.x - pad
                && ly > b.min.y + pad
                && ly < b.max.y - pad
                && lz > b.min.z + pad
                && lz < b.max.z - pad
        })
    }
}

/// Voxel hit produced by small-arms 3D Amanatides-Woo DDA.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SmallArmsVoxelHit {
    pub dist: f64,
    pub exit_dist: f64,
    pub chord_m: f32,
    pub pos: DVec3,
    pub voxel: [i32; 3],
    pub normal: Vec3,
    pub material: VoxelMaterialClass,
    pub thickness_scale: f32,
}

/// Effective chord passed to `resolve_voxel_impact`: enforces `>= 0.75 m` (`pen_cost >= 90`) on
/// iron/copper doors & trapdoors so all small arms (`<= 72`) are blocked with sparks & ricochets.
#[inline]
fn effective_pen_chord_m(vhit: &SmallArmsVoxelHit, block_path: Option<&str>) -> f32 {
    let is_metal_door = block_path.is_some_and(is_metal_door_or_trapdoor_path)
        || (vhit.material == VoxelMaterialClass::MetalArmor
            && (vhit.thickness_scale - 0.75).abs() < 0.01);
    if is_metal_door {
        vhit.chord_m.max(0.75)
    } else {
        vhit.chord_m
    }
}

/// Exact 3D DDA raycast for small-arms bullets (or solid-only obstruction checks).
pub fn raycast_small_arms_voxels(
    query: &dyn SmallArmsVoxelQuery,
    origin: DVec3,
    dir: DVec3,
    max_dist: f64,
    solid_only: bool,
    ignore_voxel: Option<[i32; 3]>,
) -> Option<SmallArmsVoxelHit> {
    if !origin.is_finite() || !dir.is_finite() || !max_dist.is_finite() || max_dist <= 0.0 {
        return None;
    }
    let dir_len_sq = dir.length_squared();
    if dir_len_sq <= 1e-12 {
        return None;
    }
    let d = dir / dir_len_sq.sqrt();

    let mut vx = origin.x.floor() as i32;
    let mut vy = origin.y.floor() as i32;
    let mut vz = origin.z.floor() as i32;

    let sample_at = |x: i32, y: i32, z: i32| -> Option<(VoxelMaterialClass, f32)> {
        let p = [x, y, z];
        if ignore_voxel == Some(p) {
            return None;
        }
        if solid_only {
            query
                .is_solid_collider(p)
                .then_some((VoxelMaterialClass::StoneConcrete, 1.0))
        } else {
            query.sample_ballistic(p)
        }
    };

    let axis_setup = |o: f64, comp: f64, v: i32| -> (i32, f64, f64) {
        if comp.abs() < 1e-12 {
            (0, f64::INFINITY, f64::INFINITY)
        } else if comp > 0.0 {
            let next_boundary = f64::from(v) + 1.0;
            (1, (next_boundary - o) / comp, 1.0 / comp)
        } else {
            let next_boundary = f64::from(v);
            (-1, (next_boundary - o) / comp, -1.0 / comp)
        }
    };

    let (sx, mut t_max_x, t_dx) = axis_setup(origin.x, d.x, vx);
    let (sy, mut t_max_y, t_dy) = axis_setup(origin.y, d.y, vy);
    let (sz, mut t_max_z, t_dz) = axis_setup(origin.z, d.z, vz);

    // Test the starting voxel against its exact sub-voxel shape (allows shooting from the open
    // upper half of a bottom slab or stair without immediately hitting dist=0!).
    // Keep full cell exit un-clamped by `max_dist` so sub-voxel chord stays exact near segment ends.
    let start_exit = t_max_x.min(t_max_y).min(t_max_z);
    if let Some((material, thickness_scale)) = sample_at(vx, vy, vz)
        && let Some((hit_enter, hit_exit, hit_normal)) = query.intersect_voxel_shape(
            [vx, vy, vz],
            origin,
            d,
            0.0,
            start_exit,
            (-d).as_vec3().normalize_or_zero(),
        )
        && hit_enter <= max_dist
    {
        let chord_m = ((hit_exit - hit_enter) as f32).clamp(0.04, 1.74);
        return Some(SmallArmsVoxelHit {
            dist: hit_enter,
            exit_dist: hit_exit,
            chord_m,
            pos: origin + d * hit_enter,
            voxel: [vx, vy, vz],
            normal: hit_normal,
            material,
            thickness_scale,
        });
    }

    let max_iters = ((max_dist * 3.0) as usize).saturating_add(64).min(8_192);
    for _ in 0..max_iters {
        let (t, nx, ny, nz) = if t_max_x <= t_max_y && t_max_x <= t_max_z {
            let t = t_max_x;
            vx = vx.saturating_add(sx);
            t_max_x += t_dx;
            (t, -sx as f32, 0.0, 0.0)
        } else if t_max_y <= t_max_z {
            let t = t_max_y;
            vy = vy.saturating_add(sy);
            t_max_y += t_dy;
            (t, 0.0, -sy as f32, 0.0)
        } else {
            let t = t_max_z;
            vz = vz.saturating_add(sz);
            t_max_z += t_dz;
            (t, 0.0, 0.0, -sz as f32)
        };
        if t > max_dist {
            break;
        }
        let cell_exit = t_max_x.min(t_max_y).min(t_max_z);
        if let Some((material, thickness_scale)) = sample_at(vx, vy, vz)
            && let Some((hit_enter, hit_exit, hit_normal)) = query.intersect_voxel_shape(
                [vx, vy, vz],
                origin,
                d,
                t.max(0.0),
                cell_exit,
                Vec3::new(nx, ny, nz),
            )
            && hit_enter <= max_dist
        {
            let chord_m = ((hit_exit - hit_enter) as f32).clamp(0.04, 1.74);
            return Some(SmallArmsVoxelHit {
                dist: hit_enter,
                exit_dist: hit_exit,
                chord_m,
                pos: origin + d * hit_enter,
                voxel: [vx, vy, vz],
                normal: hit_normal,
                material,
                thickness_scale,
            });
        }
    }
    None
}

/// Computes exact ray chord distance through voxel `[vx, vy, vz]` starting from `entry` along unit `dir`.
pub fn compute_voxel_chord_m(
    voxel: [i32; 3],
    entry: DVec3,
    dir: DVec3,
    thickness_scale: f32,
) -> f32 {
    let mut t_exit = f64::INFINITY;
    for axis in 0..3 {
        let d = dir[axis];
        if d.abs() < 1e-12 {
            continue;
        }
        let plane = if d > 0.0 {
            f64::from(voxel[axis]) + 1.0
        } else {
            f64::from(voxel[axis])
        };
        let t = (plane - entry[axis]) / d;
        if t > 1e-6 && t < t_exit {
            t_exit = t;
        }
    }
    let scale = if thickness_scale.is_finite() {
        thickness_scale.clamp(0.05, 1.0)
    } else {
        1.0
    };
    let raw = if t_exit.is_finite() {
        t_exit as f32
    } else {
        0.5
    };
    (raw * scale).clamp(0.05, 1.74)
}

/// Checks whether the `eye_pos -> muzzle_world` segment is blocked by any solid wall or out of bounds.
pub fn validate_muzzle_not_wall_clipped(
    query: Option<&dyn SmallArmsVoxelQuery>,
    eye_pos: DVec3,
    muzzle_world: DVec3,
) -> bool {
    if !eye_pos.is_finite() || !muzzle_world.is_finite() {
        return false;
    }
    let delta = muzzle_world - eye_pos;
    let dist = delta.length();
    if !dist.is_finite() || dist > MAX_MUZZLE_EYE_DIST_M {
        return false;
    }
    let Some(q) = query else {
        return true;
    };
    if q.is_point_in_solid_collider(muzzle_world) {
        return !is_muzzle_shot_blocked(Some(0.99));
    }
    if dist <= 1e-5 {
        return true;
    }
    let dir = delta / dist;
    let hit_t = raycast_small_arms_voxels(q, eye_pos, dir, dist, true, None)
        .map(|hit| (hit.dist / dist) as f32);
    !is_muzzle_shot_blocked(hit_t)
}

/// Resolves a safe muzzle spawn origin allowing wall-pressed shots straight out of the barrel
/// while still rejecting forged wall-clipping muzzles deep past solid cover (`pen_depth > 0.45 m`
/// or `dist > MAX_MUZZLE_EYE_DIST_M`).
pub fn resolve_safe_muzzle_origin(
    query: Option<&dyn SmallArmsVoxelQuery>,
    eye_pos: DVec3,
    muzzle_world: DVec3,
) -> Option<DVec3> {
    if !eye_pos.is_finite() || !muzzle_world.is_finite() {
        return None;
    }
    let delta = muzzle_world - eye_pos;
    let dist = delta.length();
    if !dist.is_finite() || dist > MAX_MUZZLE_EYE_DIST_M {
        return None;
    }
    let Some(q) = query else {
        return Some(muzzle_world);
    };
    if dist <= 1e-5 {
        return Some(muzzle_world);
    }
    let dir = delta / dist;
    if let Some(hit) = raycast_small_arms_voxels(q, eye_pos, dir, dist, true, None) {
        let pen_depth = dist - hit.dist;
        if pen_depth > 0.45 {
            return None;
        }
        let safe_dist = (hit.dist - 0.04).max(0.05);
        return Some(eye_pos + dir * safe_dist);
    }
    if q.is_point_in_solid_collider(muzzle_world) {
        if q.is_point_in_solid_collider(eye_pos) {
            return None;
        }
        return Some(eye_pos + dir * 0.05);
    }
    Some(muzzle_world)
}

/// Validates a muzzle origin that may include tactical `Q`/`E` lateral leaning around cover corners.
/// If the direct diagonal `eye_pos -> muzzle_world` clips a corner block, verifies a legal L-path
/// (`eye_pos -> leaned_eye` unobstructed within `0.44 m` lateral, then `leaned_eye -> muzzle_world`),
/// allowing honest corner peeks while strictly blocking wall-leaning or shooting through cover.
pub fn resolve_safe_muzzle_origin_with_aim(
    query: Option<&dyn SmallArmsVoxelQuery>,
    eye_pos: DVec3,
    muzzle_world: DVec3,
    aim_dir: DVec3,
) -> Option<DVec3> {
    resolve_safe_muzzle_origin_with_aim_bounds(query, eye_pos, muzzle_world, aim_dir, 0.44, 0.22)
}

pub fn resolve_safe_muzzle_origin_with_aim_bounds(
    query: Option<&dyn SmallArmsVoxelQuery>,
    eye_pos: DVec3,
    muzzle_world: DVec3,
    aim_dir: DVec3,
    max_lean_lateral_m: f64,
    max_lean_vert_m: f64,
) -> Option<DVec3> {
    if !eye_pos.is_finite() || !muzzle_world.is_finite() {
        return None;
    }
    let delta = muzzle_world - eye_pos;
    let dist = delta.length();
    if !dist.is_finite() || dist > MAX_MUZZLE_EYE_DIST_M {
        return None;
    }
    let Some(q) = query else {
        return Some(muzzle_world);
    };
    if dist <= 1e-5 {
        return Some(muzzle_world);
    }

    // Fast path: direct line-of-sight from un-leaned eye to muzzle is completely clear.
    let dir = delta / dist;
    if raycast_small_arms_voxels(q, eye_pos, dir, dist, true, None).is_none()
        && !q.is_point_in_solid_collider(muzzle_world)
    {
        return Some(muzzle_world);
    }

    // Corner-peek / deployed-bipod L-path: decompose `delta` into forward along `aim_dir` and perpendicular offset.
    if aim_dir.is_finite() && aim_dir.length_squared() > 1e-8 {
        let aim_unit = aim_dir.normalize();
        let fwd_len = delta.dot(aim_unit);
        let lateral = delta - aim_unit * fwd_len;
        let lat_len = lateral.length();
        if fwd_len >= -0.10
            && lat_len > 0.04
            && lat_len <= max_lean_lateral_m
            && lateral.y.abs() <= max_lean_vert_m
        {
            let leaned_eye = eye_pos + lateral;
            let lat_dir = lateral / lat_len;
            let lean_clear =
                raycast_small_arms_voxels(q, eye_pos, lat_dir, lat_len, true, None).is_none()
                    && !q.is_point_in_solid_collider(leaned_eye);
            if lean_clear {
                return resolve_safe_muzzle_origin(Some(q), leaned_eye, muzzle_world);
            }
        }
    }

    resolve_safe_muzzle_origin(Some(q), eye_pos, muzzle_world)
}

/// 6-ray acoustic enclosure probe around `muzzle_world` (`0..=255`).
pub fn compute_enclosure_q(query: Option<&dyn SmallArmsVoxelQuery>, muzzle_world: DVec3) -> u8 {
    let Some(q) = query else {
        return 0;
    };
    if !muzzle_world.is_finite() {
        return 0;
    }
    let diag_up = DVec3::new(0.5, 1.0, 0.5).normalize();
    let dirs = [
        DVec3::Y,
        DVec3::X,
        DVec3::NEG_X,
        DVec3::Z,
        DVec3::NEG_Z,
        diag_up,
    ];
    let mut hits = 0u32;
    for dir in dirs {
        if raycast_small_arms_voxels(q, muzzle_world, dir, ENCLOSURE_PROBE_DIST_M, true, None)
            .is_some()
        {
            hits += 1;
        }
    }
    quantize_01(hits as f32 / dirs.len() as f32)
}

/// Measures vertical headroom above `foot_pos` across a player's `0.6 × 0.6 m` footprint.
pub fn measure_ceiling_clearance_m(query: &dyn SmallArmsVoxelQuery, foot_pos: DVec3) -> f32 {
    if !foot_pos.is_finite() {
        return 0.0;
    }
    let offsets = [
        (0.0, 0.0),
        (0.18, 0.18),
        (-0.18, 0.18),
        (0.18, -0.18),
        (-0.18, -0.18),
    ];
    let base_y = foot_pos.y;
    let start_by = (base_y + 0.06).floor() as i32;
    let max_by = (base_y + 2.5).ceil() as i32;
    let mut min_clearance = 2.5_f32;

    for (ox, oz) in offsets {
        let bx = (foot_pos.x + ox).floor() as i32;
        let bz = (foot_pos.z + oz).floor() as i32;
        for by in start_by..=max_by {
            let cell = [bx, by, bz];
            if !query.is_solid_collider(cell) {
                continue;
            }
            // The feet can rest inside the support voxel on a path, snow
            // layer or lower slab. Start 6 cm above the sole so floor edges never self-intersect.
            let origin = foot_pos + DVec3::new(ox, 0., oz);
            let start = (f64::from(by) - base_y).max(0.06);
            let end = (f64::from(by) + 1. - base_y).min(f64::from(min_clearance));
            if start <= end
                && let Some((height, _, _)) =
                    query.intersect_voxel_shape(cell, origin, DVec3::Y, start, end, Vec3::NEG_Y)
            {
                min_clearance = min_clearance.min(height as f32);
                break;
            }
        }
    }
    min_clearance
}

/// Measures horizontal clearance directly behind a prone player (`-forward_xz` up to `0.95 m`).
pub fn measure_rear_wall_clearance_m(
    query: &dyn SmallArmsVoxelQuery,
    foot_pos: DVec3,
    s0_yaw_rad: f32,
) -> f32 {
    if !foot_pos.is_finite() || !s0_yaw_rad.is_finite() {
        return sector0_weapons::PRONE_REAR_BODY_LEN_M;
    }
    let (sin_y, cos_y) = f64::from(s0_yaw_rad).sin_cos();
    // Forward is (-sin_y, 0, -cos_y); rear leg direction is (+sin_y, 0, +cos_y).
    let rear_dir = DVec3::new(sin_y, 0.0, cos_y);
    let probe_origin = DVec3::new(foot_pos.x, foot_pos.y + 0.25, foot_pos.z);
    let max_d = f64::from(sector0_weapons::PRONE_REAR_BODY_LEN_M) + 0.65;
    raycast_small_arms_voxels(query, probe_origin, rear_dir, max_d, true, None)
        .map_or(max_d as f32, |h| h.dist as f32)
}

/// Measures horizontal clearance directly ahead of a prone player (`+forward_xz` up to `1.30 m`).
pub fn measure_front_wall_clearance_m(
    query: &dyn SmallArmsVoxelQuery,
    foot_pos: DVec3,
    s0_yaw_rad: f32,
) -> f32 {
    if !foot_pos.is_finite() || !s0_yaw_rad.is_finite() {
        return sector0_weapons::PRONE_FRONT_BODY_LEN_M + 0.65;
    }
    let (sin_y, cos_y) = f64::from(s0_yaw_rad).sin_cos();
    let fwd_dir = DVec3::new(-sin_y, 0.0, -cos_y);
    let probe_origin = DVec3::new(foot_pos.x, foot_pos.y + 0.25, foot_pos.z);
    let max_d = f64::from(sector0_weapons::PRONE_FRONT_BODY_LEN_M) + 0.65;
    raycast_small_arms_voxels(query, probe_origin, fwd_dir, max_d, true, None)
        .map_or(max_d as f32, |h| h.dist as f32)
}

/// Ray-segment intersection against a yaw-aligned horizontal prone player OBB
/// (`local_x ∈ [-0.36, +0.36]`, `local_y ∈ [0.0, 0.56]`, `local_fwd ∈ [-0.95, +0.75]`).
pub fn ray_segment_prone_obb_hit(
    origin: DVec3,
    dir: DVec3,
    seg_len: f64,
    foot_pos: DVec3,
    s0_yaw_rad: f32,
) -> Option<f64> {
    if !origin.is_finite()
        || !dir.is_finite()
        || !seg_len.is_finite()
        || seg_len <= 0.0
        || !foot_pos.is_finite()
        || !s0_yaw_rad.is_finite()
    {
        return None;
    }
    let (sin_y, cos_y) = f64::from(s0_yaw_rad).sin_cos();
    let rel = origin - foot_pos;
    let o_local = [
        rel.x * cos_y - rel.z * sin_y,
        rel.y,
        -rel.x * sin_y - rel.z * cos_y,
    ];
    let d_local = [
        dir.x * cos_y - dir.z * sin_y,
        dir.y,
        -dir.x * sin_y - dir.z * cos_y,
    ];
    let b_min = [-0.36_f64, 0.0_f64, -0.95_f64];
    let b_max = [0.36_f64, 0.56_f64, 0.75_f64];

    let mut tmin = 0.0_f64;
    let mut tmax = seg_len;
    for axis in 0..3 {
        let d = d_local[axis];
        let o = o_local[axis];
        if d.abs() < 1e-12 {
            if o < b_min[axis] || o > b_max[axis] {
                return None;
            }
        } else {
            let inv = 1.0 / d;
            let mut t1 = (b_min[axis] - o) * inv;
            let mut t2 = (b_max[axis] - o) * inv;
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
    Some(tmin)
}

/// Resolves anatomical body zone and impact quadrant (`0..=3`) on a fallen/lying corpse or
/// downed/dead NPC whose head lies along `+dir = (sin(lean_dir_rad), 0, cos(lean_dir_rad))`
/// and legs along `-dir`.
pub fn resolve_corpse_anatomical_hit(
    foot_pos: DVec3,
    lean_dir_rad: f32,
    hit_pos: DVec3,
    seg_dir: Vec3,
) -> (BodyZone, u8) {
    if !foot_pos.is_finite() || !lean_dir_rad.is_finite() || !hit_pos.is_finite() {
        return (BodyZone::Thorax, 0);
    }
    let (sin_l, cos_l) = lean_dir_rad.sin_cos();
    let dir = Vec3::new(sin_l, 0.0, cos_l);
    let right = Vec3::new(-cos_l, 0.0, sin_l);
    let rel = (hit_pos - foot_pos).as_vec3();
    let along = rel.dot(dir);
    let lat = rel.dot(right);

    let zone = if along >= 0.38 {
        BodyZone::Head
    } else if (-0.05..0.38).contains(&along) {
        if lat.abs() > 0.24 {
            if lat >= 0.0 {
                BodyZone::RightArm
            } else {
                BodyZone::LeftArm
            }
        } else {
            BodyZone::Thorax
        }
    } else if (-0.38..-0.05).contains(&along) {
        BodyZone::Stomach
    } else if lat >= 0.0 {
        BodyZone::RightLeg
    } else {
        BodyZone::LeftLeg
    };

    let safe_dir = if seg_dir.is_finite() {
        seg_dir
    } else {
        Vec3::ZERO
    };
    // In avatar.rs head coordinates, bit 1 == 0 (`-Z`) is the FRONT FACE and bit 1 == 1 (`+Z`) is
    // the BACK OF THE HEAD. Downward shots onto a face-up lying corpse (or shots arriving from
    // feet -> head into the face/chin) therefore open the FRONT quadrant (`q_face = 0`).
    let q_face = if safe_dir.y < -0.25 {
        0u8
    } else {
        u8::from(safe_dir.dot(dir) < 0.0)
    };
    let q_right = u8::from(safe_dir.dot(right) >= 0.0);
    (zone, (q_face << 1) | q_right)
}

fn corpse_anatomical_hit(
    foot_pos: DVec3,
    lean_dir_rad: f32,
    hit_pos: DVec3,
    seg_dir: Vec3,
) -> (AnatomicalHit, u8) {
    let (zone, quadrant) = resolve_corpse_anatomical_hit(foot_pos, lean_dir_rad, hit_pos, seg_dir);
    let safe_dir = if seg_dir.is_finite() {
        seg_dir
    } else {
        Vec3::NEG_Y
    };
    let (sin_l, cos_l) = if lean_dir_rad.is_finite() {
        lean_dir_rad.sin_cos()
    } else {
        (0.0, 1.0)
    };
    let dir = Vec3::new(sin_l, 0.0, cos_l);
    let right = Vec3::new(-cos_l, 0.0, sin_l);
    let d_along = safe_dir.dot(dir);
    let d_right = safe_dir.dot(right);
    let surface_side = if safe_dir.y.abs() > d_along.abs() && safe_dir.y.abs() > d_right.abs() {
        if safe_dir.y <= 0.0 { 0 } else { 1 }
    } else if d_along.abs() >= d_right.abs() {
        if d_along <= 0.0 { 0 } else { 1 }
    } else {
        let is_left = matches!(zone, BodyZone::LeftArm | BodyZone::LeftLeg);
        let from_right = d_right < 0.0;
        if (is_left && !from_right) || (!is_left && from_right) {
            2
        } else {
            3
        }
    };
    (
        AnatomicalHit {
            zone,
            surface_side,
            surface_u: 0.5,
            surface_v: if zone == BodyZone::Head { 0.75 } else { 0.5 },
        },
        quadrant,
    )
}

/// Encodes exact impact spot on the hit body part into the 2-bit `mutilation_quadrant`:
/// - `Head` / `Thorax` / `Stomach`: `0 = Front-Center`, `1 = Right`, `2 = Back`, `3 = Left`.
/// - `LeftArm` / `RightArm` / `LeftLeg` / `RightLeg`: `0/1 = Upper` (`v >= 0.50`), `2/3 = Lower` (`v < 0.50`).
#[inline]
fn anatomical_hit_quadrant(hit: AnatomicalHit) -> u8 {
    let u = if hit.surface_u.is_finite() {
        hit.surface_u.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let v = if hit.surface_v.is_finite() {
        hit.surface_v.clamp(0.0, 1.0)
    } else {
        0.5
    };
    match hit.zone {
        BodyZone::Head | BodyZone::Thorax | BodyZone::Stomach => match hit.surface_side {
            1 => 2, // Back
            2 => 1, // Right / outer side
            3 => 3, // Left / inner side
            _ => {
                // Front face: center band `[0.32..=0.68]` -> `0` (center crater),
                // outer bands -> `3` (left) or `1` (right).
                if u < 0.32 {
                    3
                } else if u > 0.68 {
                    1
                } else {
                    0
                }
            }
        },
        BodyZone::LeftArm | BodyZone::RightArm | BodyZone::LeftLeg | BodyZone::RightLeg => {
            // `1/2` = Upper limb (`v >= 0.50`, front/back), `0/3` = Lower limb (`v < 0.50`).
            if v >= 0.50 {
                if hit.surface_side == 1 { 2 } else { 1 }
            } else if hit.surface_side == 1 {
                3
            } else {
                0
            }
        }
    }
}

#[inline]
fn is_corpse_zone_destroyed(
    _mutilation_mask: u16,
    destroyed_zones_mask: u8,
    _zone: BodyZone,
) -> bool {
    // Stage 2 heads & limbs retain visible gnawed skulls and skeletonized bones (never vanishing),
    // so only full blast obliteration removes the corpse hitbox.
    (destroyed_zones_mask & crate::npc_plugin::ZONE_BIT_OBLITERATED) != 0
}

fn ray_aabb_interval(
    o: [f64; 3],
    d: [f64; 3],
    seg_len: f64,
    b_min: [f64; 3],
    b_max: [f64; 3],
) -> Option<(f64, f64)> {
    let mut tmin = 0.0_f64;
    let mut tmax = seg_len;
    for axis in 0..3 {
        let da = d[axis];
        let oa = o[axis];
        if da.abs() < 1e-12 {
            if oa < b_min[axis] || oa > b_max[axis] {
                return None;
            }
        } else {
            let inv = 1.0 / da;
            let mut t1 = (b_min[axis] - oa) * inv;
            let mut t2 = (b_max[axis] - oa) * inv;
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
    Some((tmin, tmax))
}

fn ray_segment_corpse_obb_interval(
    origin: DVec3,
    dir: DVec3,
    seg_len: f64,
    foot_pos: DVec3,
    lean_dir_rad: f32,
) -> Option<(f64, f64)> {
    if !origin.is_finite()
        || !dir.is_finite()
        || !seg_len.is_finite()
        || seg_len <= 0.0
        || !foot_pos.is_finite()
        || !lean_dir_rad.is_finite()
    {
        return None;
    }
    let (sin_y, cos_y) = f64::from(lean_dir_rad).sin_cos();
    let rel = origin - foot_pos;
    // Match `resolve_corpse_anatomical_hit`: axis 0 = right, axis 1 = up, axis 2 = +along (head = +).
    let o_local = [
        -rel.x * cos_y + rel.z * sin_y,
        rel.y,
        rel.x * sin_y + rel.z * cos_y,
    ];
    let d_local = [
        -dir.x * cos_y + dir.z * sin_y,
        dir.y,
        dir.x * sin_y + dir.z * cos_y,
    ];
    // Two-tier anatomical lying hitbox: full 0.54 m head box at +along, lower 0.28 m body/limbs box
    // so downward shots aimed at a lying corpse's face never clip invisible empty air over the chest.
    let head_hit = ray_aabb_interval(
        o_local,
        d_local,
        seg_len,
        [-0.34, 0.0, 0.39],
        [0.34, 0.54, 1.02],
    );
    let body_hit = ray_aabb_interval(
        o_local,
        d_local,
        seg_len,
        [-0.54, 0.0, -0.96],
        [0.54, 0.28, 0.39],
    );
    match (head_hit, body_hit) {
        (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))),
        (a, b) => a.or(b),
    }
}

/// Ray-segment intersection against a horizontal lying corpse / downed-NPC OBB
/// (`local_x ∈ [-0.52, +0.52]`, `local_y ∈ [0.0, 0.50]`, `local_fwd ∈ [-0.95, +0.95]`).
pub fn ray_segment_corpse_obb_hit(
    origin: DVec3,
    dir: DVec3,
    seg_len: f64,
    foot_pos: DVec3,
    lean_dir_rad: f32,
) -> Option<f64> {
    ray_segment_corpse_obb_interval(origin, dir, seg_len, foot_pos, lean_dir_rad)
        .map(|(tmin, _)| tmin)
}

/// Corpse OBB hit that skips zones already completely destroyed (`stage >= MUTILATION_STAGE_DESTROYED`)
/// so bullets fly straight through a severed head or limb.
fn ray_segment_corpse_obb_hit_intact(
    origin: DVec3,
    dir: DVec3,
    seg_len: f64,
    foot_pos: DVec3,
    lean_dir_rad: f32,
    mutilation_mask: u16,
    destroyed_zones_mask: u8,
) -> Option<f64> {
    let (tmin, tmax) =
        ray_segment_corpse_obb_interval(origin, dir, seg_len, foot_pos, lean_dir_rad)?;
    if mutilation_mask == 0 && destroyed_zones_mask == 0 {
        return Some(tmin);
    }
    let dir_f32 = dir.as_vec3();
    let mut t = tmin;
    for _ in 0..24 {
        let hit_pos = origin + dir * t;
        let (zone, _) = resolve_corpse_anatomical_hit(foot_pos, lean_dir_rad, hit_pos, dir_f32);
        if !is_corpse_zone_destroyed(mutilation_mask, destroyed_zones_mask, zone) {
            return Some(t);
        }
        if t >= tmax - 1e-6 {
            break;
        }
        t = (t + 0.14).min(tmax);
    }
    None
}

const BODY_EXIT_OFFSET_M: f64 = 0.30;
/// Protocol `WeaponBulletImpact.material_class` wire tag for unarmored flesh hits (`MuzzleBlastPool` / `Sector0AudioEngine` case 8).
pub const MATERIAL_CLASS_FLESH: u8 = 8;

/// Estimates grazing incidence angle (`0°` = parallel tangent skim, `90°` = perpendicular hit)
/// and outward armor surface normal from anatomical sub-zone coordinates and body yaw.
pub(crate) fn estimate_armor_graze_angle_deg(
    zone: BodyZone,
    surface_side: u8,
    surface_u: f32,
    surface_v: f32,
    s0_yaw: f32,
    incoming_dir: Vec3,
) -> (f32, Vec3) {
    let safe_yaw = if s0_yaw.is_finite() { s0_yaw } else { 0.0 };
    let (sin_y, cos_y) = safe_yaw.sin_cos();
    let fwd = Vec3::new(-sin_y, 0.0, -cos_y);
    let right = Vec3::new(cos_y, 0.0, -sin_y);
    // Match `resolve_anatomical_hit`: side 2 = Outer (+right on Head/Torso/Right limbs, -right on Left limbs),
    // side 3 = Inner (opposite); side 0/1 u increases toward +right, side 2/3 u increases toward +fwd.
    let is_left_limb = matches!(zone, BodyZone::LeftArm | BodyZone::LeftLeg);
    let (base, tang_h) = match surface_side {
        0 => (fwd, right),
        1 => (-fwd, right),
        2 => (if is_left_limb { -right } else { right }, fwd),
        _ => (if is_left_limb { right } else { -right }, fwd),
    };
    let safe_u = if surface_u.is_finite() {
        surface_u.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let safe_v = if surface_v.is_finite() {
        surface_v.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let u_off = (safe_u - 0.5) * 2.0;
    let normal = if zone == BodyZone::Head {
        let v_crown = ((safe_v - 0.58) / 0.42).clamp(0.0, 1.0);
        (base + tang_h * (u_off * 0.68) + Vec3::Y * (v_crown * 0.85)).normalize_or_zero()
    } else {
        (base + tang_h * (u_off * 0.22)).normalize_or_zero()
    };
    let dir_n = if incoming_dir.is_finite() {
        incoming_dir.normalize_or_zero()
    } else {
        Vec3::NEG_Z
    };
    let cos_inc = (-dir_n).dot(normal).clamp(0.0, 1.0);
    (
        cos_inc.asin().to_degrees(),
        if normal.length_squared() > 1e-4 {
            normal
        } else {
            -dir_n
        },
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BallisticKnockbackMode {
    NonLethal,
    Lethal,
    DeadCorpse,
}

/// Computes `(horiz_mps, vert_mps)` ballistic knockback from real kinetic energy (buckshot pellets)
/// or impact momentum (single projectiles). Multi-pellet values are accumulated across same-tick hits.
pub(crate) fn compute_ballistic_knockback(
    ammo: &AmmoDef,
    impact_speed_mps: f32,
    zone: BodyZone,
    mode: BallisticKnockbackMode,
) -> (f32, f32) {
    let speed = if impact_speed_mps.is_finite() {
        impact_speed_mps.clamp(40.0, 1200.0)
    } else {
        40.0
    };
    let mass_g = if ammo.mass_g.is_finite() {
        ammo.mass_g.clamp(1.0, 50.0)
    } else {
        4.0
    };
    let pellet_n = f32::from(ammo.pellet_count.max(1));
    if pellet_n > 1.0 {
        let energy_j = 0.5 * (mass_g * 1e-3) * speed * speed;
        if mode == BallisticKnockbackMode::DeadCorpse {
            let per_pellet_h = (energy_j / 650.0).clamp(0.10, 0.35);
            return (per_pellet_h, 0.0);
        }
        let per_pellet_h = (energy_j / 220.0).clamp(0.25, 1.35);
        let per_pellet_v = (energy_j / 950.0).clamp(0.04, 0.30);
        return (per_pellet_h, per_pellet_v);
    }

    let mom = mass_g * speed * 1e-3;
    match mode {
        BallisticKnockbackMode::Lethal => {
            let horiz = (1.6 + mom * 0.42).clamp(2.2, 8.2);
            let vert = if zone == BodyZone::Head {
                -0.20
            } else {
                ((mom - 5.0).max(0.0) * 0.16).clamp(0.15, 1.85)
            };
            (horiz, vert)
        }
        BallisticKnockbackMode::DeadCorpse => {
            // Strictly < 4.5 m/s with zero vertical lift so bullets never trigger `kick_blast`.
            let horiz = (0.55 + mom * 0.14).clamp(0.75, 2.6);
            (horiz, 0.0)
        }
        BallisticKnockbackMode::NonLethal => {
            let horiz = (1.4 + mom * 0.22).clamp(1.8, 3.6);
            let vert = if zone == BodyZone::Head { -0.20 } else { 0.18 };
            (horiz, vert)
        }
    }
}

fn broadcast_armor_impact_event(
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    peer_positions: &[(PlayerSession, DVec3)],
    target_entity_id: u32,
    zone: BodyZone,
    eval: EvaluatedArmorHit,
    hit_pos: DVec3,
    normal: Vec3,
) {
    let Some(outcome) = eval.surface.wire_outcome() else {
        return;
    };
    let material = eval.hit_material.map_or(0, |m| m.wire_tag());
    let msg = ServerMessage::ArmorImpactEvent(ArmorImpactEventMsg {
        target_entity_id,
        body_zone: zone.wire_index(),
        outcome,
        material,
        pos: hit_pos.to_array(),
        normal: normal.to_array(),
    });
    broadcast_within_range(
        packets,
        hit_pos,
        IMPACT_BROADCAST_RANGE_M,
        peer_positions,
        &msg,
    );
}

/// Broadcasts armor-aware bullet impact VFX/audio/blood-stain packets for Player & `RagdollNpc` hits:
/// - `Unarmored`: flesh impact (`material_class = 8`) + through-and-through exit if exit side is unarmored.
/// - `StoppedByArmor`: metallic armor spark (`material_class = 6`, `penetrated = false`), zero blood.
/// - `PenetratedArmor`: metallic entry spark on plate (`6`), plus flesh exit (`8`) only if exit side is unarmored.
fn broadcast_body_bullet_impact(
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    peer_positions: &[(PlayerSession, DVec3)],
    hit_pos: DVec3,
    seg_dir: DVec3,
    ammo_id: u8,
    eval: EvaluatedArmorHit,
) {
    let entry_normal = (-seg_dir).as_vec3().to_array();
    let exit_pos = (hit_pos + seg_dir * BODY_EXIT_OFFSET_M).to_array();
    match eval.surface {
        ArmorSurfaceResult::Unarmored => {
            let msg = ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
                pos: hit_pos.to_array(),
                normal: entry_normal,
                material_class: MATERIAL_CLASS_FLESH,
                ammo_id,
                penetrated: !eval.exit_armored,
                exit_pos: (!eval.exit_armored).then_some(exit_pos),
                break_block: false,
            });
            broadcast_within_range(
                packets,
                hit_pos,
                IMPACT_BROADCAST_RANGE_M,
                peer_positions,
                &msg,
            );
        }
        ArmorSurfaceResult::StoppedByArmor | ArmorSurfaceResult::RicochetedOffArmor => {
            let msg = ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
                pos: hit_pos.to_array(),
                normal: entry_normal,
                material_class: VoxelMaterialClass::MetalArmor.wire_tag(),
                ammo_id,
                penetrated: false,
                exit_pos: None,
                break_block: false,
            });
            broadcast_within_range(
                packets,
                hit_pos,
                IMPACT_BROADCAST_RANGE_M,
                peer_positions,
                &msg,
            );
        }
        ArmorSurfaceResult::PenetratedArmor => {
            let entry_msg = ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
                pos: hit_pos.to_array(),
                normal: entry_normal,
                material_class: VoxelMaterialClass::MetalArmor.wire_tag(),
                ammo_id,
                penetrated: false,
                exit_pos: None,
                break_block: false,
            });
            broadcast_within_range(
                packets,
                hit_pos,
                IMPACT_BROADCAST_RANGE_M,
                peer_positions,
                &entry_msg,
            );
            if !eval.exit_armored {
                let exit_msg = ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
                    pos: exit_pos,
                    normal: seg_dir.as_vec3().to_array(),
                    material_class: MATERIAL_CLASS_FLESH,
                    ammo_id,
                    penetrated: false,
                    exit_pos: None,
                    break_block: false,
                });
                broadcast_within_range(
                    packets,
                    hit_pos,
                    IMPACT_BROADCAST_RANGE_M,
                    peer_positions,
                    &exit_msg,
                );
            }
        }
    }
}

/// Outcome of resolving a small-arms bullet hit on a vehicle (`deco`, `heavy armor`, or `soft skin`).
#[derive(Debug, Clone, PartialEq)]
pub enum SmallArmsVehicleOutcome {
    DecoDestroyed {
        bit: u8,
        pos: DVec3,
        normal: Vec3,
    },
    ArmorRicochet {
        pos: DVec3,
        normal: Vec3,
        new_vel: DVec3,
        bounce_index: u8,
    },
    ArmorStopped {
        pos: DVec3,
        normal: Vec3,
        damaged_module: Option<String>,
    },
}

/// Resolves a small-arms (`5.45 / 5.56`) bullet interaction against a vehicle's deco cubes, armor
/// plates, and exposed fragile modules (`Optics`, `WheelTire`). Heavy armor (`>= 12 mm RHA`)
/// NEVER takes hull/internal damage and triggers ricochets at grazing angles (`<= 28°`).
#[allow(clippy::too_many_arguments)]
pub fn resolve_small_arms_vehicle_hit(
    spec: &VehicleSpec,
    deco_cubes: Option<&[sector0_data::geo::DestructibleDecoCube]>,
    vehicle: &mut Vehicle,
    bones: &BoneWorldTransforms,
    bullet: &mut BulletFlightState,
    ammo: &AmmoDef,
    seg_origin: DVec3,
    seg_dir: DVec3,
    seg_len: f64,
    rng_u01: f32,
    rng_cone_xy: [f32; 2],
) -> Option<SmallArmsVehicleOutcome> {
    let deco_hit = deco_cubes.and_then(|cubes| {
        trace_deco_cubes(
            cubes,
            vehicle.destroyed_deco_mask,
            bones,
            seg_origin,
            seg_dir,
            seg_len as f32,
        )
        .into_iter()
        .next()
    });

    let plate_hits = trace_armor_layers(spec, bones, seg_origin, seg_dir);
    let first_plate = plate_hits
        .into_iter()
        .find(|p| f64::from(p.t_enter) <= seg_len);

    // Deco cube struck before armor plate: snap deco piece and stop bullet.
    if let Some(dc) = deco_hit
        && first_plate.is_none_or(|p| dc.t_enter < p.t_enter)
    {
        vehicle.destroyed_deco_mask |= 1_u64 << dc.bit;
        bullet.proj.alive = false;
        bullet.proj.vel = DVec3::ZERO;
        return Some(SmallArmsVehicleOutcome::DecoDestroyed {
            bit: dc.bit,
            pos: dc.entry_world,
            normal: dc.normal_world,
        });
    }

    let plate_hit = first_plate?;
    let plate = spec.armor_plates.get(plate_hit.plate_index)?;
    let eff_rha_mm = (plate.thickness_mm * plate.ke_mult.max(0.1)).max(0.0);

    // Heavy armor (>= 12 mm RHA): zero hull or internal module damage; bounce at grazing angle!
    if eff_rha_mm >= TANK_HEAVY_ARMOR_MIN_RHA_MM {
        let outcome = resolve_voxel_impact(
            bullet,
            ammo,
            VoxelMaterialClass::MetalArmor,
            plate_hit.normal_world.as_dvec3(),
            1.0,
            rng_u01,
            rng_cone_xy,
        );
        return match outcome {
            MaterialImpactOutcome::Ricochet { new_vel, .. } => {
                Some(SmallArmsVehicleOutcome::ArmorRicochet {
                    pos: plate_hit.entry_world,
                    normal: plate_hit.normal_world,
                    new_vel,
                    bounce_index: bullet.bounces_used,
                })
            }
            MaterialImpactOutcome::Stopped | MaterialImpactOutcome::Penetrated { .. } => {
                bullet.proj.alive = false;
                bullet.proj.vel = DVec3::ZERO;
                Some(SmallArmsVehicleOutcome::ArmorStopped {
                    pos: plate_hit.entry_world,
                    normal: plate_hit.normal_world,
                    damaged_module: None,
                })
            }
        };
    }

    // Soft/thin vehicle skin (< 12 mm RHA, e.g. truck cab/tires/exposed optics): apply light module wear.
    let mut damaged_module = None;
    for (idx, mdef) in spec.modules.iter().enumerate() {
        if !matches!(mdef.kind, ModuleKind::Optics | ModuleKind::WheelTire) {
            continue;
        }
        let Some(bone_mat) = bones.get(&mdef.parent_bone) else {
            continue;
        };
        let center_world = bone_mat
            .transform_point3(Vec3::from_array(mdef.center))
            .as_dvec3();
        let approx_r = f64::from(
            (mdef.half_extents[0]
                .max(mdef.half_extents[1])
                .max(mdef.half_extents[2])
                / spec.units_per_meter.max(1.0))
            .max(0.25),
        );
        if (center_world - plate_hit.entry_world).length() <= approx_r + 0.55
            && let Some(mstate) = vehicle.damage.modules.get_mut(idx)
            && !mstate.destroyed
        {
            let dmg = if mdef.kind == ModuleKind::Optics {
                6.0
            } else {
                10.0
            };
            mstate.hp = (mstate.hp - dmg).max(0.0);
            if mstate.hp <= 0.0 {
                mstate.destroyed = true;
            }
            damaged_module = Some(mstate.id.clone());
            break;
        }
    }

    bullet.proj.alive = false;
    bullet.proj.vel = DVec3::ZERO;
    Some(SmallArmsVehicleOutcome::ArmorStopped {
        pos: plate_hit.entry_world,
        normal: plate_hit.normal_world,
        damaged_module,
    })
}

pub(crate) fn weapon_kind_wire(weapon_id: &str) -> u8 {
    match weapon_id {
        ITEM_ID_AK12_2023 | ITEM_ID_S0_SLATE | ITEM_ID_S0_EMBER => 0,
        ITEM_ID_M4A1_BLOCK2 | ITEM_ID_S0_CINDER | ITEM_ID_S0_DUNE | "s0_m249" => 1,
        ITEM_ID_AWM_338 | "s0_m24" | "s0_sv98" | "s0_m82" => 2,
        ITEM_ID_SVDS | ITEM_ID_S0_OCHRE | "s0_pkm" | "s0_m240b" => 3,
        ITEM_ID_GLOCK17 => 4,
        ITEM_ID_DEAGLE_50 => 5,
        ITEM_ID_S0_NOCTURNE | ITEM_ID_S0_TAIGA | ITEM_ID_S0_RIFT | ITEM_ID_S0_STORM => 6,
        _ => 0,
    }
}

pub(crate) fn weapon_kind_wire_with_catalog(weapon_id: &str, catalog: &WeaponCatalog) -> u8 {
    if let Some(w) = catalog.weapon(weapon_id) {
        let cal_mm = w
            .caliber
            .split(['x', 'X'])
            .next()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .unwrap_or(5.45);
        return match w.weapon_class {
            WeaponClass::Shotgun => 6,
            WeaponClass::Pistol => {
                if cal_mm >= 11.0 {
                    5
                } else {
                    4
                }
            }
            WeaponClass::Sniper => {
                if w.bolt_action || cal_mm >= 8.2 {
                    2
                } else {
                    3
                }
            }
            WeaponClass::Rifle => {
                if cal_mm >= 7.0 {
                    3
                } else if (cal_mm - 5.56).abs() < 0.08 {
                    1
                } else {
                    0
                }
            }
        };
    }
    weapon_kind_wire(weapon_id)
}

fn muzzle_kind_wire(muzzle_id: Option<&str>) -> u8 {
    match muzzle_id {
        None | Some("") => 0,
        Some(
            ITEM_ID_MUZZLE_AK12_BRAKE
            | ITEM_ID_MUZZLE_AWM_BRAKE
            | ITEM_ID_MUZZLE_GK02_BRAKE
            | ITEM_ID_MUZZLE_LMG_HEAVY_COMP,
        ) => 1,
        Some(ITEM_ID_MUZZLE_M4_SF3P | ITEM_ID_MUZZLE_SVDS_FLASH) => 2,
        Some(
            ITEM_ID_MUZZLE_AK12_SUPPRESSOR
            | ITEM_ID_MUZZLE_SOCOM556_RC2
            | ITEM_ID_MUZZLE_AWM_SUPPRESSOR
            | ITEM_ID_MUZZLE_PISTOL_9MM_SUPP
            | ITEM_ID_MUZZLE_SALVO12_SUPP
            | ITEM_ID_MUZZLE_762_PBS_SUPP,
        ) => 3,
        _ => 1,
    }
}

fn equipped_attachments_wire(state: &WeaponInstanceState) -> [String; 5] {
    [
        state.attachments[0].clone().unwrap_or_default(),
        state.attachments[1].clone().unwrap_or_default(),
        state.attachments[2].clone().unwrap_or_default(),
        state.attachments[3].clone().unwrap_or_default(),
        state.attachments[4].clone().unwrap_or_default(),
    ]
}

fn ensure_internal_tube(
    weapon: &mut WeaponInstanceState,
    weapon_def: &WeaponDef,
    catalog: &WeaponCatalog,
) {
    if weapon.mag.is_some() {
        return;
    }
    let Some(mag_id) = weapon_def.default_attachments.mag.as_deref() else {
        return;
    };
    let Some(att) = catalog.attachment(mag_id) else {
        return;
    };
    if att.slot != AttachSlotKind::Mag || att.capacity == 0 {
        return;
    }
    let cap = att.capacity.min(MAX_MAG_CAPACITY as u8);
    weapon.mag = Some(MagazineStack::new(att.id.clone(), cap));
    weapon.attachments[AttachSlotKind::Mag.index()] = Some(att.id.clone());
}

fn weapon_default_ammo_id(
    weapon: &WeaponInstanceState,
    weapon_def: &WeaponDef,
    catalog: &WeaponCatalog,
) -> u8 {
    weapon
        .chamber_ammo
        .or_else(|| weapon.mag.as_ref().and_then(MagazineStack::peek_top))
        .or_else(|| {
            catalog
                .ammo
                .iter()
                .find(|a| a.caliber == weapon_def.caliber)
                .map(|a| a.ammo_id)
        })
        .unwrap_or(1)
}

fn find_compatible_shell_box_masked(
    slots: &Slots,
    held_slot: u8,
    preferred_slot: i8,
    caliber: &str,
    exhausted_mask: u64,
    custom_data: &Query<&CustomData>,
    catalog: &WeaponCatalog,
) -> Option<(u8, String, AmmoBoxStack, u64)> {
    let check_slot = |s: u16| -> Option<(u8, String, AmmoBoxStack, u64)> {
        if s >= MAIN_INVENTORY_SLOTS
            || s == u16::from(held_slot)
            || (exhausted_mask & (1_u64 << s)) != 0
        {
            return None;
        }
        let (box_id, box_stack, nonce) =
            read_slot_ammo_box_catalog(slots, s, custom_data, catalog)?;
        if box_stack.count == 0 || box_stack.ammo_id == 0 {
            return None;
        }
        let ammo = catalog.ammo(box_stack.ammo_id)?;
        (ammo.caliber == caliber).then_some((s as u8, box_id, box_stack, nonce))
    };
    if preferred_slot >= 0
        && let Some(found) = check_slot(preferred_slot as u16)
    {
        return Some(found);
    }
    for s in 0..MAIN_INVENTORY_SLOTS {
        if let Some(found) = check_slot(s) {
            return Some(found);
        }
    }
    None
}

fn find_compatible_shell_box(
    slots: &Slots,
    held_slot: u8,
    preferred_slot: i8,
    caliber: &str,
    custom_data: &Query<&CustomData>,
    catalog: &WeaponCatalog,
) -> Option<(u8, String, AmmoBoxStack, u64)> {
    find_compatible_shell_box_masked(slots, held_slot, preferred_slot, caliber, 0, custom_data, catalog)
}

#[allow(clippy::too_many_arguments)]
fn consume_one_cyclic_shell(
    creative_infinite: bool,
    weapon: &WeaponInstanceState,
    weapon_def: &WeaponDef,
    slots: &Slots,
    weapon_slot: u8,
    box_slot: &mut u8,
    box_nonce: &mut u64,
    exhausted_mask: u64,
    custom_data: &Query<&CustomData>,
    catalog: &WeaponCatalog,
) -> Option<(u8, Option<(u8, String, AmmoBoxStack, u64)>)> {
    if creative_infinite {
        return Some((weapon_default_ammo_id(weapon, weapon_def, catalog), None));
    }
    let locked_candidate = (*box_slot < MAIN_INVENTORY_SLOTS as u8
        && *box_slot != weapon_slot
        && (exhausted_mask & (1_u64 << *box_slot)) == 0)
        .then(|| read_slot_ammo_box_catalog(slots, u16::from(*box_slot), custom_data, catalog))
        .flatten()
        .filter(|(_, bs, bn)| {
            (*box_nonce == 0 || *bn == *box_nonce)
                && bs.count > 0
                && catalog
                    .ammo(bs.ammo_id)
                    .is_some_and(|a| a.caliber == weapon_def.caliber)
        })
        .map(|(bid, bs, bn)| (*box_slot, bid, bs, bn));

    let chosen = locked_candidate.or_else(|| {
        find_compatible_shell_box_masked(
            slots,
            weapon_slot,
            -1,
            &weapon_def.caliber,
            exhausted_mask,
            custom_data,
            catalog,
        )
    })?;
    let (slot_u8, box_id, mut box_stack, nonce) = chosen;
    let ammo_id = box_stack.ammo_id;
    box_stack.count = box_stack.count.saturating_sub(1);
    *box_slot = slot_u8;
    *box_nonce = if box_stack.count > 0 { nonce } else { 0 };
    Some((ammo_id, Some((slot_u8, box_id, box_stack, nonce))))
}

fn has_remaining_cyclic_shell(
    slots: &Slots,
    weapon_slot: u8,
    _box_slot: u8,
    caliber: &str,
    custom_data: &Query<&CustomData>,
    catalog: &WeaponCatalog,
    already_consumed_this_tick: usize,
) -> bool {
    let mut total: usize = 0;
    for s in 0..MAIN_INVENTORY_SLOTS {
        if s == u16::from(weapon_slot) {
            continue;
        }
        if let Some((_, bs, _)) = read_slot_ammo_box_catalog(slots, s, custom_data, catalog)
            && bs.count > 0
            && catalog
                .ammo(bs.ammo_id)
                .is_some_and(|a| a.caliber == caliber)
        {
            total = total.saturating_add(usize::from(bs.count));
            if total > already_consumed_this_tick {
                return true;
            }
        }
    }
    false
}

fn build_weapon_state_sync_msg(
    state: &WeaponInstanceState,
    runtime: &PlayerWeaponRuntime,
    reject_reason: u8,
) -> WeaponStateSyncMsg {
    let (mag_id, mag_count, mag_cap) = match &state.mag {
        Some(mag) => (
            mag.mag_id.clone(),
            mag.len().min(MAX_MAG_CAPACITY) as u8,
            mag.effective_capacity() as u8,
        ),
        None => (String::new(), 0, 0),
    };
    let (reload_state, reload_remaining_ms) = match runtime.reload {
        Some(rel) => {
            let state_byte = match rel.mode {
                PendingReloadMode::Magazine { dry, .. } => {
                    if dry {
                        pack_reload_state(RELOAD_PHASE_DRY, 0)
                    } else {
                        pack_reload_state(RELOAD_PHASE_TACTICAL, 0)
                    }
                }
                PendingReloadMode::Cyclic { stage, .. } => stage.wire_reload_state(),
            };
            (
                state_byte,
                (rel.remaining_s.max(0.0) * 1000.0).round().min(60_000.0) as u16,
            )
        }
        None => (pack_reload_state(RELOAD_PHASE_IDLE, 0), 0),
    };
    WeaponStateSyncMsg {
        weapon_id: state.weapon_id.clone(),
        chamber_ammo_id: state.chamber_ammo.unwrap_or(0),
        mag_id,
        mag_count,
        mag_cap,
        fire_mode: state.fire_mode.wire_tag(),
        tactical_mode: state.tactical_mode.wire_tag(),
        bolt_locked_open: state.bolt_locked_open,
        heat_q: quantize_01(runtime.heat_01),
        reload_state,
        reload_remaining_ms,
        equipped_attachments: equipped_attachments_wire(state),
        reject_reason,
    }
}

fn build_empty_weapon_state_sync_msg(reject_reason: u8) -> WeaponStateSyncMsg {
    WeaponStateSyncMsg {
        weapon_id: String::new(),
        chamber_ammo_id: 0,
        mag_id: String::new(),
        mag_count: 0,
        mag_cap: 0,
        fire_mode: 0,
        tactical_mode: 0,
        bolt_locked_open: false,
        heat_q: 0,
        reload_state: RELOAD_STATE_IDLE,
        reload_remaining_ms: 0,
        equipped_attachments: Default::default(),
        reject_reason,
    }
}

fn build_visual_sync_msg(
    entity_id: u32,
    state: Option<&WeaponInstanceState>,
    runtime: &PlayerWeaponRuntime,
) -> PlayerWeaponVisualSyncMsg {
    match state {
        Some(w) => {
            let tactical_flags = (w.tactical_mode.wire_tag() & 0x07)
                | (runtime.last_tactical_flags & TACTICAL_FLAG_CLIENT_MASK);
            PlayerWeaponVisualSyncMsg {
                entity_id,
                weapon_id: w.weapon_id.clone(),
                equipped_attachments: equipped_attachments_wire(w),
                tactical_flags,
                obstruction_q: runtime.last_obstruction_q,
                ads_01_q: runtime.last_ads_01_q,
                heat_q: quantize_01(runtime.heat_01),
                bolt_locked_open: w.bolt_locked_open,
            }
        }
        None => PlayerWeaponVisualSyncMsg {
            entity_id,
            weapon_id: String::new(),
            equipped_attachments: Default::default(),
            tactical_flags: runtime.last_tactical_flags & TACTICAL_FLAG_NVG_BIT,
            obstruction_q: 0,
            ads_01_q: 0,
            heat_q: 0,
            bolt_locked_open: false,
        },
    }
}

fn pack_reject_to_wire(r: PackReject) -> u8 {
    match r {
        PackReject::SessionClosed => PACK_REJECT_SESSION_CLOSED,
        PackReject::TooFast => PACK_REJECT_TOO_FAST,
        PackReject::SlotTampered => PACK_REJECT_SLOT_TAMPERED,
        PackReject::IncompatibleCaliber => PACK_REJECT_INCOMPATIBLE_CALIBER,
        PackReject::MagFull => PACK_REJECT_MAG_FULL,
        PackReject::BoxEmpty => PACK_REJECT_BOX_EMPTY,
        PackReject::MagEmpty => PACK_REJECT_MAG_EMPTY,
        PackReject::BoxFull => PACK_REJECT_BOX_FULL,
        PackReject::AmmoMismatch => PACK_REJECT_AMMO_MISMATCH,
        PackReject::InvalidAmmo => PACK_REJECT_INVALID_SLOT,
    }
}

fn send_mag_pack_closed(
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    session: PlayerSession,
    mag_slot: u8,
    box_slot: u8,
    reject_reason: u8,
) {
    send_sector0_to_player(
        packets,
        session,
        &ServerMessage::MagPackSessionSync(MagPackSessionSyncMsg {
            active: false,
            mag_slot,
            box_slot,
            mag_id: String::new(),
            mag_cap: 0,
            mag_rounds: Vec::new(),
            box_ammo_id: 0,
            box_count: 0,
            box_cap: 0,
            reject_reason,
        }),
    );
}

pub(crate) fn broadcast_within_range(
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    origin: DVec3,
    range_m: f64,
    peers: &[(PlayerSession, DVec3)],
    msg: &ServerMessage,
) {
    let range_sq = range_m * range_m;
    let recipients = peers
        .iter()
        .filter(|(_, pos)| (*pos - origin).length_squared() <= range_sq)
        .map(|(s, _)| *s);
    broadcast_sector0(packets, recipients, msg);
}

#[derive(SystemParam)]
pub(crate) struct WeaponInventoryParams<'w, 's> {
    custom_data: Query<'w, 's, &'static CustomData>,
    table: Option<Res<'w, ItemTable>>,
    vanilla_requests: Option<Res<'w, VanillaInventoryRequests>>,
    fallback_source: Option<Res<'w, EquipmentRequestSource>>,
}

type WeaponPacketPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        Option<&'static PlayerGameMode>,
        &'static mut Transform,
        Option<&'static TeleportState>,
        &'static PlayerMedical,
        &'static PlayerPostureState,
        Option<&'static VehicleOccupant>,
        Option<&'static Slots>,
        Option<&'static Selected>,
        &'static mut PlayerWeaponRuntime,
        &'static mut PlayerStanceServerState,
    ),
    With<Player>,
>;

fn build_body_anim_sync_msg(
    entity_id: u32,
    med: &PlayerMedical,
    runtime: &PlayerWeaponRuntime,
    stance: &PlayerStanceServerState,
) -> PlayerBodyAnimSyncMsg {
    let mut flags: u16 = 0;
    if (stance.movement_flags & MOVEMENT_FLAG_SPRINTING) != 0 {
        flags |= BODY_FLAG_SPRINTING;
    }
    if stance.is_tac_sprinting() {
        flags |= BODY_FLAG_TAC_SPRINTING;
    }
    match stance.controller.current {
        PlayerStance::Crouching => flags |= BODY_FLAG_CROUCHING,
        PlayerStance::Prone => flags |= BODY_FLAG_PRONE,
        PlayerStance::Standing => {}
    }
    if stance.controller.crawling {
        flags |= BODY_FLAG_CRAWLING;
    }
    if (stance.movement_flags & MOVEMENT_FLAG_ADS_HELD) != 0 || runtime.last_ads_01_q >= 96 {
        flags |= BODY_FLAG_ADS;
    }
    if stance.is_rolling() {
        flags |= BODY_FLAG_ROLLING;
        if stance.roll_prone {
            flags |= BODY_FLAG_ROLL_PRONE;
        }
    }
    let limp_bits: u16 = match med.0.limp_mode {
        LimpMode::None => 0,
        LimpMode::SingleLeg { left_injured: true } => 1,
        LimpMode::SingleLeg {
            left_injured: false,
        } => 2,
        LimpMode::BothLegs => 3,
    };
    flags |= (limp_bits & 0b11) << BODY_FLAG_LIMP_SHIFT;
    if stance.last_horiz_speed_mps > 0.20 {
        flags |= BODY_FLAG_MOVING;
    }
    if stance.last_vert_speed_mps.abs() > 0.65 {
        flags |= BODY_FLAG_AIRBORNE;
    }
    if let Some(PendingReload {
        mode: PendingReloadMode::Cyclic { stage, .. },
        ..
    }) = runtime.reload
    {
        flags = pack_body_action_cycle(flags, stage.cycle_index());
    }
    let (action_kind, action_progress_q) = if runtime.reload.is_some()
        && runtime.active_action_kind != BODY_ACTION_NONE
    {
        (runtime.active_action_kind, runtime.body_action_progress_q())
    } else if runtime.bipod.action != BODY_ACTION_NONE {
        (
            runtime.bipod.action,
            (runtime.bipod.progress * 255.0).round() as u8,
        )
    } else if runtime.active_action_kind != BODY_ACTION_NONE {
        (runtime.active_action_kind, runtime.body_action_progress_q())
    } else if runtime.mag_pack.is_some() {
        (BODY_ACTION_MAG_PACK, 128)
    } else {
        (BODY_ACTION_NONE, 0)
    };
    PlayerBodyAnimSyncMsg {
        entity_id,
        locomotion_flags: flags,
        action_kind,
        action_progress_q,
        roll_dir_x_q: if stance.is_rolling() {
            stance.roll_dir_x_q
        } else if action_kind == BODY_ACTION_ITEM_THROW && runtime.throw_underhand {
            1
        } else {
            0
        },
        roll_dir_z_q: stance.roll_dir_z_q,
        roll_progress_q: stance.roll_progress_q(),
        fire_seq: runtime.fire_seq,
    }
}

/// Handles client packets `0x30..0x36` (fire, actions, atomic attach swap, mag-pack, stance, obstruction, movement/body events).
#[allow(clippy::too_many_arguments)]
pub(crate) fn process_weapon_client_packets(
    dimension: Option<Single<Entity, With<Dimension>>>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    tick_broken: Option<Res<TickBrokenBlocks>>,
    registry: Res<WeaponServerRegistry>,
    mut clock: ResMut<WeaponSimClock>,
    mut inbound: MessageReader<Sector0ClientPacket>,
    mut players: WeaponPacketPlayerQuery<'_, '_>,
    mut ragdoll_npcs: Query<(Entity, &mut RagdollNpc)>,
    inv: WeaponInventoryParams<'_, '_>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
    mut med_damage: MessageWriter<PlayerMedicalDamageEvent>,
    mut acoustic_bus: Option<ResMut<AiAcousticBus>>,
) {
    let catalog = registry.catalog();
    let view = dimension.as_deref().and_then(|dim| world.get(*dim));
    let voxel_query = match (view.as_ref(), blocks.as_deref()) {
        (Some(dim_view), Some(blocks_ref)) => Some(McrsSmallArmsVoxelQuery {
            view: dim_view,
            blocks: blocks_ref,
            tick_broken: tick_broken.as_deref().map(|tb| &tb.0),
        }),
        _ => None,
    };
    let voxel_ref: Option<&dyn SmallArmsVoxelQuery> =
        voxel_query.as_ref().map(|q| q as &dyn SmallArmsVoxelQuery);

    let peer_positions: Vec<(PlayerSession, DVec3)> = players
        .iter()
        .map(|(_, o, _, tf, _, _, _, _, _, _, _, _)| {
            (
                o.0,
                DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z),
            )
        })
        .collect();
    let vanilla_present = inv.vanilla_requests.is_some();
    let fallback_src = inv.fallback_source.as_deref().map(|s| s.0);
    // Validate the original ledge before this tick's shots. Turning the
    // gun within its traverse must not move either ground probe.
    for (_, _, _, tf, _, _, _, _, _, _, mut runtime, stance) in &mut players {
        if runtime.bipod.action != BODY_ACTION_NONE
            && (!runtime
                .bipod
                .at_anchor(tf.translation.to_array(), tf.rotation.yaw())
                || !valid_bipod_contact(
                    &runtime.last_held_weapon_id,
                    &tf,
                    &stance,
                    voxel_ref,
                    Some(&runtime.bipod),
                ))
        {
            runtime.bipod.fold();
        }
    }
    let now_ms = clock.now_ms;
    // Guard against same-tick deferred Commands races (`replace_slot_stack` does not flush mid-tick)
    // and fresh-gun (`shots_fired_total == 0`) 1-tick multi-fire bursts.
    let mut touched_slots: HashSet<(Entity, u16)> = HashSet::new();
    let mut fired_entities: HashSet<Entity> = HashSet::new();

    for pkt in inbound.read() {
        let sender_entity = pkt.entity;
        let sender_session = pkt.session;
        let sender_net_id = player_network_id(sender_session) as u32;

        match &pkt.message {
            ClientMessage::WeaponFireRequest(req) => {
                handle_weapon_fire_request(
                    sender_entity,
                    sender_session,
                    sender_net_id,
                    *req,
                    now_ms,
                    &mut clock.rng_state,
                    catalog,
                    voxel_ref,
                    &mut players,
                    &inv.custom_data,
                    inv.table.as_deref(),
                    vanilla_present,
                    fallback_src,
                    &peer_positions,
                    &mut commands,
                    &mut packets,
                    acoustic_bus.as_deref_mut(),
                    &mut touched_slots,
                    &mut fired_entities,
                );
            }
            ClientMessage::WeaponActionRequest(req) => {
                handle_weapon_action_request(
                    sender_entity,
                    sender_session,
                    sender_net_id,
                    *req,
                    catalog,
                    &mut players,
                    &inv.custom_data,
                    inv.table.as_deref(),
                    vanilla_present,
                    fallback_src,
                    &peer_positions,
                    &mut commands,
                    &mut packets,
                    acoustic_bus.as_deref_mut(),
                    &mut touched_slots,
                );
            }
            ClientMessage::WeaponAttachSwapRequest(req) => {
                handle_weapon_attach_swap_request(
                    sender_entity,
                    sender_session,
                    sender_net_id,
                    *req,
                    catalog,
                    &mut players,
                    &inv.custom_data,
                    inv.table.as_deref(),
                    vanilla_present,
                    fallback_src,
                    &peer_positions,
                    &mut commands,
                    &mut packets,
                    &mut touched_slots,
                );
            }
            ClientMessage::MagPackAction(req) => {
                handle_mag_pack_action(
                    sender_entity,
                    sender_session,
                    *req,
                    now_ms,
                    catalog,
                    &mut players,
                    &inv.custom_data,
                    inv.table.as_deref(),
                    vanilla_present,
                    fallback_src,
                    &mut commands,
                    &mut packets,
                    &mut touched_slots,
                );
            }
            ClientMessage::PlayerStanceRequest(req) => {
                handle_player_stance_request(
                    sender_entity,
                    sender_net_id,
                    *req,
                    voxel_ref,
                    &mut players,
                    &peer_positions,
                    &mut packets,
                );
            }
            ClientMessage::WeaponObstructionSync(req) => {
                handle_weapon_obstruction_sync(
                    sender_entity,
                    sender_net_id,
                    *req,
                    catalog,
                    &mut players,
                    &inv.custom_data,
                    &peer_positions,
                    &mut packets,
                );
            }
            ClientMessage::PlayerMovementEvent(req) => {
                handle_player_movement_event(
                    sender_entity,
                    sender_session,
                    sender_net_id,
                    *req,
                    catalog,
                    voxel_ref,
                    &mut players,
                    &mut ragdoll_npcs,
                    &inv.custom_data,
                    &peer_positions,
                    &mut packets,
                    &mut med_damage,
                );
            }
            ClientMessage::ThrowGrenade(req) => {
                // Verify player owns the grenade before syncing 3P pin/cook/throw body actions.
                let owns_grenade = matches!(
                    req.grenade_id.as_str(),
                    crate::equipment_items::ITEM_ID_M67_FRAG_GRENADE
                        | crate::equipment_items::ITEM_ID_F1_FRAG_GRENADE
                ) && players.get(sender_entity).is_ok_and(
                    |(_, _, _, _, _, _, _, _, slots, _, _, _)| {
                        slots.is_some_and(|s| {
                            (0..41).any(|idx| {
                                s.get(idx)
                                    .and_then(|st| inv.custom_data.get(st).ok())
                                    .and_then(
                                        crate::equipment_items::stack_equipment_id_from_custom_data,
                                    )
                                    == Some(req.grenade_id.as_str())
                            })
                        })
                    },
                );
                match req.action {
                    0 if owns_grenade => trigger_synced_item_body_action(
                        sender_entity,
                        &mut players,
                        BODY_ACTION_GRENADE_PIN,
                        0.52,
                    ),
                    1 if owns_grenade => {
                        let cook_dur =
                            if req.grenade_id == crate::equipment_items::ITEM_ID_F1_FRAG_GRENADE {
                                3.80
                            } else {
                                4.20
                            };
                        if let Ok((_, _, _, _, _, med, posture, occ, _, _, mut runtime, _)) =
                            players.get_mut(sender_entity)
                            && med.0.life_state == LifeState::Alive
                            && !posture.is_immobilized()
                            && occ.is_none()
                        {
                            let kind =
                                if runtime.active_action_kind
                                    == BODY_ACTION_GRENADE_WINDUP_UNDERHAND
                                {
                                    BODY_ACTION_GRENADE_WINDUP_UNDERHAND
                                } else {
                                    BODY_ACTION_GRENADE_COOK
                                };
                            runtime.start_body_action(kind, cook_dur);
                        }
                    }
                    2 | 3 => {
                        let underhand = req.action == 3;
                        if let Ok((_, _, _, _, _, med, posture, occ, _, _, mut runtime, _)) =
                            players.get_mut(sender_entity)
                            && med.0.life_state == LifeState::Alive
                            && !posture.is_immobilized()
                            && occ.is_none()
                            && (owns_grenade
                                || matches!(
                                    runtime.active_action_kind,
                                    BODY_ACTION_GRENADE_PIN
                                        | BODY_ACTION_GRENADE_COOK
                                        | BODY_ACTION_GRENADE_WINDUP_UNDERHAND
                                ))
                        {
                            runtime.start_body_action(BODY_ACTION_ITEM_THROW, 0.56);
                            runtime.throw_underhand = underhand;
                        }
                    }
                    4 => trigger_synced_item_body_action(
                        sender_entity,
                        &mut players,
                        BODY_ACTION_NONE,
                        0.0,
                    ),
                    _ => {}
                }
            }
            ClientMessage::UavEquipmentAction(req) => {
                let act = match req.action {
                    0 | 2 => Some((BODY_ACTION_ITEM_THROW, 0.65)),
                    1 | 3 | 6 => Some((BODY_ACTION_ITEM_PLACE, 0.72)),
                    4 => Some((BODY_ACTION_ITEM_RECOVER, 0.60)),
                    _ => None,
                };
                if let Some((kind, dur)) = act {
                    trigger_synced_item_body_action(sender_entity, &mut players, kind, dur);
                }
            }
            ClientMessage::EwJammerMountAction(req) => {
                let act = match req.action {
                    0 | 1 => Some((BODY_ACTION_ITEM_PLACE, 0.70)),
                    2 => Some((BODY_ACTION_ITEM_RECOVER, 0.60)),
                    _ => None,
                };
                if let Some((kind, dur)) = act {
                    trigger_synced_item_body_action(sender_entity, &mut players, kind, dur);
                }
            }
            ClientMessage::UavLauncherInteract(req) => {
                let act = match req.action {
                    2 => Some((BODY_ACTION_ITEM_PLACE, 0.72)),
                    3 => Some((BODY_ACTION_ITEM_RECOVER, 0.62)),
                    _ => None,
                };
                if let Some((kind, dur)) = act {
                    trigger_synced_item_body_action(sender_entity, &mut players, kind, dur);
                }
            }
            ClientMessage::UavCameraSwitch(req) if matches!(req.action, 0 | 1) => {
                trigger_synced_item_body_action(
                    sender_entity,
                    &mut players,
                    BODY_ACTION_GOGGLES_TOGGLE,
                    0.45,
                );
            }
            _ => {}
        }
    }
}

fn trigger_synced_item_body_action(
    sender_entity: Entity,
    players: &mut WeaponPacketPlayerQuery<'_, '_>,
    action_kind: u8,
    duration_s: f32,
) {
    if let Ok((_, _, _, _, _, med, posture, occ, _, _, mut runtime, _)) =
        players.get_mut(sender_entity)
        && med.0.life_state == LifeState::Alive
        && !posture.is_immobilized()
        && occ.is_none()
    {
        runtime.start_body_action(action_kind, duration_s);
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_weapon_fire_request(
    sender_entity: Entity,
    sender_session: PlayerSession,
    sender_net_id: u32,
    req: WeaponFireRequestMsg,
    now_ms: u64,
    rng_state: &mut u64,
    catalog: &WeaponCatalog,
    voxel_query: Option<&dyn SmallArmsVoxelQuery>,
    players: &mut WeaponPacketPlayerQuery<'_, '_>,
    custom_data: &Query<&CustomData>,
    table: Option<&ItemTable>,
    vanilla_present: bool,
    fallback_src: Option<RequestSource>,
    peer_positions: &[(PlayerSession, DVec3)],
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    acoustic_bus: Option<&mut AiAcousticBus>,
    touched_slots: &mut HashSet<(Entity, u16)>,
    fired_entities: &mut HashSet<Entity>,
) {
    let Ok((_, _, gm, tf, _, med, posture, occ, slots, selected, mut runtime, stance)) =
        players.get_mut(sender_entity)
    else {
        return;
    };

    if med.0.life_state != LifeState::Alive || posture.is_immobilized() || occ.is_some() {
        return;
    }

    let held_slot = selected.map_or(0, |s| s.0);
    if usize::from(held_slot) >= HOTBAR_SLOTS {
        return;
    }
    let Some(slots) = slots else {
        return;
    };
    let Some((mut weapon, nonce)) =
        read_slot_weapon(slots, u16::from(held_slot), custom_data, catalog)
    else {
        send_sector0_to_player(
            packets,
            sender_session,
            &ServerMessage::WeaponStateSync(build_empty_weapon_state_sync_msg(
                REJECT_INVALID_WEAPON,
            )),
        );
        return;
    };

    let slot_key = (sender_entity, u16::from(held_slot));
    if touched_slots.contains(&slot_key) || fired_entities.contains(&sender_entity) {
        send_sector0_to_player(
            packets,
            sender_session,
            &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                &weapon,
                &runtime,
                REJECT_RATE_LIMITED,
            )),
        );
        return;
    }

    if runtime.active_weapon_nonce == nonce && nonce != 0 {
        weapon.heat_01 = runtime.heat_01;
        weapon.last_shot_ms = runtime.last_shot_ms;
    } else {
        runtime.active_weapon_nonce = nonce;
        runtime.heat_01 = 0.0;
        runtime.last_shot_ms = 0;
    }

    if let Some(mut rel) = runtime.reload {
        // Cyclic-reload firearms (e.g. tube shotguns) allow LMB to interrupt into a clean `reload_cancel`
        // whenever a shell is already chambered, preserving all confirmed shells.
        if let PendingReloadMode::Cyclic {
            stage,
            speed_scale,
            ref mut cancel_requested,
            ..
        } = rel.mode
            && !stage.is_exiting()
            && weapon.chamber_ammo.is_some()
            && let Some(wdef) = catalog.weapon(&weapon.weapon_id)
            && wdef.reload_profile.allow_fire_interrupt
        {
            *cancel_requested = true;
            let cancel_s = (wdef.reload_profile.cancel_s * speed_scale).clamp(0.05, 2.0);
            let next_stage = CyclicReloadStage::Cancel {
                cycle_index: stage.cycle_index(),
            };
            rel.mode = PendingReloadMode::Cyclic {
                stage: next_stage,
                box_slot: match rel.mode {
                    PendingReloadMode::Cyclic { box_slot, .. } => box_slot,
                    _ => u8::MAX,
                },
                box_nonce: match rel.mode {
                    PendingReloadMode::Cyclic { box_nonce, .. } => box_nonce,
                    _ => 0,
                },
                speed_scale,
                cancel_requested: true,
            };
            rel.remaining_s = cancel_s;
            runtime.reload = Some(rel);
            runtime.start_body_action(next_stage.body_action_kind(), cancel_s);
        }
        send_sector0_to_player(
            packets,
            sender_session,
            &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                &weapon,
                &runtime,
                REJECT_RELOADING,
            )),
        );
        return;
    }

    if !stance.controller.can_fire()
        || runtime.draw_lockout_s > 0.0
        || runtime.active_action_kind == BODY_ACTION_HOLSTER
        || runtime.bipod.busy()
        // SetCarriedItem can arrive in the same tick as a shot, before the
        // draw timer starts. A never-drawn first weapon is also ineligible.
        || runtime.last_held_weapon_id != weapon.weapon_id
        || runtime.last_held_weapon_nonce != nonce
    {
        send_sector0_to_player(
            packets,
            sender_session,
            &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                &weapon,
                &runtime,
                REJECT_DIVE_OR_CRAWL_LOCKOUT,
            )),
        );
        return;
    }

    let muzzle = DVec3::from_array(req.muzzle_world);
    let aim = DVec3::new(
        f64::from(req.aim_dir[0]),
        f64::from(req.aim_dir[1]),
        f64::from(req.aim_dir[2]),
    );
    if !muzzle.is_finite() || !aim.is_finite() || aim.length_squared() <= 1e-10 {
        send_sector0_to_player(
            packets,
            sender_session,
            &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                &weapon,
                &runtime,
                REJECT_WALL_OBSTRUCTED,
            )),
        );
        return;
    }

    let eye_pos = DVec3::new(
        tf.translation.x,
        tf.translation.y + f64::from(stance.controller.current_eye_height_m()),
        tf.translation.z,
    );
    // If the client's muzzle_world lags vertically during a prone drop/stand transition (0..0.42 s)
    // while still within legal reach, fall back to the server-authoritative eye + aim ray before
    // rejecting WALL_OBSTRUCTED (never bypassing anti-cheat forged-reach or non-transition wall clips).
    let in_stance_transition = stance.controller.transition_duration_s > 0.0
        && stance.controller.transition_elapsed_s < stance.controller.transition_duration_s;
    let (max_lat, max_vert) = if runtime.bipod.resting() {
        (0.78, 0.48)
    } else {
        (0.44, 0.22)
    };
    let safe_muzzle = resolve_safe_muzzle_origin_with_aim_bounds(
        voxel_query,
        eye_pos,
        muzzle,
        aim,
        max_lat,
        max_vert,
    )
    .or_else(|| {
            if !in_stance_transition || muzzle.distance(eye_pos) > MAX_MUZZLE_EYE_DIST_M {
                return None;
            }
            let fallback_muzzle = eye_pos + aim.normalize() * 0.55;
            resolve_safe_muzzle_origin(voxel_query, eye_pos, fallback_muzzle)
        });
    let Some(safe_muzzle) = safe_muzzle else {
        send_sector0_to_player(
            packets,
            sender_session,
            &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                &weapon,
                &runtime,
                REJECT_WALL_OBSTRUCTED,
            )),
        );
        return;
    };

    // The magazine sim enforces RPM. A pump or bolt also has to finish
    // its physical cycle before another round can be fired.
    if weapon.wear.shots_fired_total > 0
        && let Some(s) = cycle_s(&weapon.weapon_id)
        && now_ms.saturating_add(FIXED_TICK_DT_MS / 2)
            < weapon
                .last_shot_ms
                .saturating_add((s * 1000.0).round() as u64)
    {
        send_sector0_to_player(
            packets,
            sender_session,
            &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                &weapon,
                &runtime,
                REJECT_RATE_LIMITED,
            )),
        );
        return;
    }
    let fired = match weapon.cycle_fire_shot(catalog, now_ms) {
        Ok(f) => f,
        Err(err) => {
            let reason = match err {
                FireReject::RateLimited => REJECT_RATE_LIMITED,
                FireReject::EmptyChamber => REJECT_EMPTY_CHAMBER,
                FireReject::UnknownWeapon => REJECT_INVALID_WEAPON,
            };
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                    &weapon, &runtime, reason,
                )),
            );
            return;
        }
    };

    let Some(ammo_def) = catalog.ammo(fired.ammo_id) else {
        return;
    };
    let stats = weapon.effective_stats(catalog);
    let persist_nonce = if nonce == 0 { next_item_nonce() } else { nonce };
    runtime.active_weapon_nonce = persist_nonce;
    runtime.last_held_weapon_nonce = persist_nonce;
    runtime.heat_01 = fired.heat_01;
    runtime.last_shot_ms = weapon.last_shot_ms;
    runtime.last_held_weapon_id = weapon.weapon_id.clone();
    touched_slots.insert(slot_key);
    fired_entities.insert(sender_entity);

    if let Some(table_ref) = table
        && let Some(updated_stack) =
            build_weapon_stack_catalog(&weapon, persist_nonce, catalog, table_ref)
    {
        let _ = replace_slot_stack(
            sender_entity,
            u16::from(held_slot),
            Some((updated_stack, 1)),
            gm,
            true,
            vanilla_present,
            fallback_src,
            commands,
        );
    }

    let weapon_def = catalog.weapon(&weapon.weapon_id);
    let weapon_class = weapon_def.map_or(WeaponClass::Rifle, |w| w.weapon_class);
    let base_moa = weapon_def.map_or_else(|| default_base_moa(weapon_class), |w| w.base_moa);
    let synced_ads = f32::from(runtime.last_ads_01_q) / 255.0;
    let ads_01 = if req.ads_active {
        if runtime.last_ads_01_q > 0 {
            synced_ads.max(0.5)
        } else {
            1.0
        }
    } else {
        synced_ads.min(0.5)
    };
    let support = if bipod_timing(&weapon.weapon_id).is_some() {
        runtime.bipod.resting()
    } else {
        req.mounted
            || stance.controller.mounted
            || stance.movement_flags & MOVEMENT_FLAG_MOUNTED != 0
    };
    let mounted = support && stance.steady_ground_ticks >= 2 && stance.last_horiz_speed_mps < 0.35;
    let stamina_01 = if stance.stamina.creative_exempt {
        1.0
    } else {
        (stance.stamina.arm_stamina / STAMINA_MAX).clamp(0.0, 1.0)
    };
    let dispersion = WeaponDispersionModel::evaluate(&WeaponDispersionInput {
        weapon_class,
        base_moa,
        heat_01: fired.heat_01,
        ads_01,
        speed_mps: stance.last_horiz_speed_mps,
        stance: stance.controller.current,
        mounted,
        steady_ground_ticks: stance.steady_ground_ticks,
        sprint_out_remaining_s: runtime.sprint_out_remaining_s,
        landing_shock_01: runtime.landing_shock_01,
        rapid_bloom_01: runtime.rapid_bloom_01,
        hipfire_spread_mult: stats.hipfire_spread_mult,
        laser_active: weapon.tactical_mode.has_laser(),
        arm_injury_mult: med.0.weapon_mods.aim_sway_mult,
        stamina_01,
    });
    let bullet_seed = splitmix64(rng_state) ^ u64::from(req.shot_seq);
    let aim_dir = DVec3::from_array(apply_dispersion_cone(
        aim.normalize().to_array(),
        dispersion.sigma_rad,
        bullet_seed,
    ));
    let barrel_spread_mult = weapon_def.map_or(1.0, |w| {
        shotgun_barrel_spread_mult(w.base_barrel_len_m)
    });
    let pellet_dirs = sample_pellet_directions(
        aim_dir,
        ammo_def.pellet_count,
        ammo_def.pellet_spread_deg * barrel_spread_mult,
        bullet_seed,
    );
    let vel_f32 = (aim_dir * f64::from(ammo_def.muzzle_velocity_mps * stats.vel_mult))
        .as_vec3()
        .to_array();
    bump_rapid_bloom(&mut runtime.rapid_bloom_01, weapon_class);
    let head_pop_unhelmeted = weapon_def.is_some_and(|w| w.head_pop_unhelmeted);
    let multi_pellet = pellet_dirs.len() > 1;
    for (p_idx, p_dir) in pellet_dirs.into_iter().enumerate() {
        let mut pellet_seed =
            bullet_seed ^ ((p_idx as u64).wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        // Subtle per-pellet velocity variance (±4%) gives buckshot clouds organic depth downrange.
        let pellet_vel_mult = if multi_pellet {
            stats.vel_mult * (0.96 + 0.08 * next_unit_f32(&mut pellet_seed))
        } else {
            stats.vel_mult
        };
        let bullet_state =
            BulletFlightState::spawn(safe_muzzle, p_dir, ammo_def, pellet_vel_mult);
        commands.spawn(ActiveSmallArmsBullet {
            shooter: sender_entity,
            shooter_session: sender_session,
            shooter_net_id: sender_net_id,
            state: bullet_state,
            seed: pellet_seed,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted,
        });
    }

    let enclosure_q = compute_enclosure_q(voxel_query, safe_muzzle);
    if matches!(
        runtime.active_action_kind,
        BODY_ACTION_MAG_CHECK | BODY_ACTION_INSPECT
    ) {
        runtime.start_body_action(BODY_ACTION_NONE, 0.0);
    }
    runtime.fire_seq = runtime.fire_seq.wrapping_add(1);
    let shot_msg = ServerMessage::WeaponShotBroadcast(WeaponShotBroadcastMsg {
        shooter_entity_id: sender_net_id,
        weapon_kind: weapon_kind_wire_with_catalog(&weapon.weapon_id, catalog),
        muzzle_kind: muzzle_kind_wire(weapon.attachment_id(AttachSlotKind::Muzzle)),
        ammo_id: fired.ammo_id,
        suppressed: stats.suppressed,
        muzzle_world: safe_muzzle.to_array(),
        velocity: vel_f32,
        enclosure_q,
    });
    broadcast_within_range(
        packets,
        safe_muzzle,
        SHOT_BROADCAST_RANGE_M,
        peer_positions,
        &shot_msg,
    );
    if let Some(bus) = acoustic_bus {
        let is_rifle = weapon_class != WeaponClass::Pistol;
        let base_range_m = if stats.suppressed {
            18.0
        } else if is_rifle {
            75.0
        } else {
            48.0
        };
        bus.push_sound(AiSoundEvent {
            pos: safe_muzzle,
            kind: AiSoundKind::Gunshot {
                suppressed: stats.suppressed,
                is_rifle,
            },
            source_team_id: Some(TEAM_FRIENDLY),
            source_entity: Some(sender_entity),
            base_range_m,
        });
    }

    send_sector0_to_player(
        packets,
        sender_session,
        &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
            &weapon,
            &runtime,
            REJECT_NONE,
        )),
    );

    if fired.bolt_locked_open {
        let vis = ServerMessage::PlayerWeaponVisualSync(build_visual_sync_msg(
            sender_net_id,
            Some(&weapon),
            &runtime,
        ));
        broadcast_within_range(
            packets,
            eye_pos,
            VISUAL_BROADCAST_RANGE_M,
            peer_positions,
            &vis,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_weapon_action_request(
    sender_entity: Entity,
    sender_session: PlayerSession,
    sender_net_id: u32,
    req: WeaponActionRequestMsg,
    catalog: &WeaponCatalog,
    players: &mut WeaponPacketPlayerQuery<'_, '_>,
    custom_data: &Query<&CustomData>,
    table: Option<&ItemTable>,
    vanilla_present: bool,
    fallback_src: Option<RequestSource>,
    peer_positions: &[(PlayerSession, DVec3)],
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    acoustic_bus: Option<&mut AiAcousticBus>,
    touched_slots: &mut HashSet<(Entity, u16)>,
) {
    let Ok((_, _, gm, tf, _, med, posture, occ, slots, selected, mut runtime, _)) =
        players.get_mut(sender_entity)
    else {
        return;
    };
    if med.0.life_state != LifeState::Alive || posture.is_immobilized() || occ.is_some() {
        return;
    }
    let held_slot = selected.map_or(0, |s| s.0);
    if usize::from(held_slot) >= HOTBAR_SLOTS {
        return;
    }
    let Some(slots) = slots else {
        return;
    };
    let Some((mut weapon, nonce)) =
        read_slot_weapon(slots, u16::from(held_slot), custom_data, catalog)
    else {
        return;
    };
    let Some(weapon_def) = catalog.weapon(&weapon.weapon_id) else {
        return;
    };
    let actor_pos = DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z);
    let slot_key = (sender_entity, u16::from(held_slot));

    match req.action {
        ACTION_RELOAD_START => {
            if runtime.reload.is_some() || runtime.bipod.busy() {
                send_sector0_to_player(
                    packets,
                    sender_session,
                    &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                        &weapon,
                        &runtime,
                        REJECT_RELOADING,
                    )),
                );
                return;
            }
            if touched_slots.contains(&slot_key) {
                send_sector0_to_player(
                    packets,
                    sender_session,
                    &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                        &weapon,
                        &runtime,
                        REJECT_RATE_LIMITED,
                    )),
                );
                return;
            }
            let is_creative = matches!(gm, Some(PlayerGameMode(GameMode::Creative)));
            let effective_weapon_nonce = if nonce != 0 {
                nonce
            } else if runtime.active_weapon_nonce != 0 {
                runtime.active_weapon_nonce
            } else {
                let fresh = next_item_nonce();
                runtime.active_weapon_nonce = fresh;
                if let Some(table_ref) = table
                    && let Some(updated_stack) =
                        build_weapon_stack_catalog(&weapon, fresh, catalog, table_ref)
                {
                    let _ = replace_slot_stack(
                        sender_entity,
                        u16::from(held_slot),
                        Some((updated_stack, 1)),
                        gm,
                        true,
                        vanilla_present,
                        fallback_src,
                        commands,
                    );
                    touched_slots.insert(slot_key);
                }
                fresh
            };
            runtime.active_weapon_nonce = effective_weapon_nonce;
            runtime.last_held_weapon_nonce = effective_weapon_nonce;

            if weapon_def.reload_profile.kind == ReloadKind::CyclicShell {
                ensure_internal_tube(&mut weapon, weapon_def, catalog);
                let tube_full = weapon.mag.as_ref().is_none_or(MagazineStack::is_full);
                if weapon.chamber_ammo.is_some() && tube_full {
                    send_sector0_to_player(
                        packets,
                        sender_session,
                        &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                            &weapon,
                            &runtime,
                            REJECT_NONE,
                        )),
                    );
                    return;
                }
                let chosen_box = find_compatible_shell_box(
                    slots,
                    held_slot,
                    req.preferred_mag_slot,
                    &weapon_def.caliber,
                    custom_data,
                    catalog,
                );
                let (box_slot, box_nonce, creative_infinite) =
                    if let Some((bs, _, _, bn)) = chosen_box {
                        (bs, bn, false)
                    } else if is_creative {
                        (u8::MAX, 0, true)
                    } else {
                        send_sector0_to_player(
                            packets,
                            sender_session,
                            &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                                &weapon,
                                &runtime,
                                REJECT_NO_COMPATIBLE_MAG,
                            )),
                        );
                        return;
                    };
                let stats = weapon.effective_stats(catalog);
                let med_reload_speed = med.0.weapon_mods.reload_speed_mult.clamp(0.35, 2.0);
                let speed_scale = (stats.reload_time_mult / med_reload_speed).clamp(0.4, 2.5);
                let rp = weapon_def.reload_profile;
                let (stage, stage_s) = if weapon.chamber_ammo.is_none() {
                    (
                        CyclicReloadStage::EmptyStart,
                        (rp.empty_start_s * speed_scale).clamp(0.05, 4.0),
                    )
                } else {
                    (
                        CyclicReloadStage::Start,
                        (rp.start_s * speed_scale).clamp(0.05, 4.0),
                    )
                };
                runtime.reload = Some(PendingReload {
                    weapon_slot: held_slot,
                    weapon_nonce: effective_weapon_nonce,
                    mode: PendingReloadMode::Cyclic {
                        stage,
                        box_slot,
                        box_nonce,
                        speed_scale,
                        cancel_requested: false,
                    },
                    remaining_s: stage_s,
                    creative_infinite,
                });
                runtime.start_body_action(stage.body_action_kind(), stage_s);
                if let Some(bus) = acoustic_bus {
                    bus.push_sound(AiSoundEvent {
                        pos: actor_pos,
                        kind: AiSoundKind::Reload,
                        source_team_id: Some(TEAM_FRIENDLY),
                        source_entity: Some(sender_entity),
                        base_range_m: 12.0,
                    });
                }
                send_sector0_to_player(
                    packets,
                    sender_session,
                    &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                        &weapon,
                        &runtime,
                        REJECT_NONE,
                    )),
                );
                return;
            }

            let mag_iface = weapon_def.slot_interfaces.mag.as_str();
            let chosen = if req.preferred_mag_slot >= 0 {
                let s = req.preferred_mag_slot as u16;
                if s < MAIN_INVENTORY_SLOTS && s != u16::from(held_slot) {
                    read_slot_magazine(slots, s, custom_data, catalog).and_then(|(m, mn)| {
                        let att = catalog.attachment(&m.mag_id)?;
                        (att.slot == AttachSlotKind::Mag
                            && att.mount_interface == mag_iface
                            && !m.is_empty())
                        .then_some((s as u8, mn, att.reload_time_mult))
                    })
                } else {
                    None
                }
            } else {
                let mut best: Option<(usize, u8, u64, f32)> = None;
                for s in 0..MAIN_INVENTORY_SLOTS {
                    if s == u16::from(held_slot) {
                        continue;
                    }
                    let Some((m, mn)) = read_slot_magazine(slots, s, custom_data, catalog) else {
                        continue;
                    };
                    let Some(att) = catalog.attachment(&m.mag_id) else {
                        continue;
                    };
                    if att.slot != AttachSlotKind::Mag
                        || att.mount_interface != mag_iface
                        || m.is_empty()
                    {
                        continue;
                    }
                    if best.is_none_or(|(best_len, _, _, _)| m.len() > best_len) {
                        best = Some((m.len(), s as u8, mn, att.reload_time_mult));
                    }
                }
                best.map(|(_, s, mn, mult)| (s, mn, mult))
            };

            let (mag_slot, mag_nonce, mag_reload_mult, creative_infinite) =
                if let Some((ms, mn, mult)) = chosen {
                    (ms, mn, mult, false)
                } else if is_creative {
                    let fallback_mag_id = weapon
                        .mag
                        .as_ref()
                        .map(|m| m.mag_id.as_str())
                        .or(weapon_def.default_attachments.mag.as_deref())
                        .unwrap_or("mag_ak12_30");
                    let mult = catalog
                        .attachment(fallback_mag_id)
                        .map_or(1.0, |a| a.reload_time_mult);
                    (u8::MAX, 0, mult, true)
                } else {
                    send_sector0_to_player(
                        packets,
                        sender_session,
                        &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                            &weapon,
                            &runtime,
                            REJECT_NO_COMPATIBLE_MAG,
                        )),
                    );
                    return;
                };
            let dry = weapon.chamber_ammo.is_none();
            let base_s = if dry {
                weapon_def.reload_dry_s
            } else {
                weapon_def.reload_tactical_s
            };
            let med_reload_speed = med.0.weapon_mods.reload_speed_mult.clamp(0.35, 2.0);
            let remaining_s = (base_s * mag_reload_mult / med_reload_speed).clamp(0.4, 8.0);
            runtime.reload = Some(PendingReload {
                weapon_slot: held_slot,
                weapon_nonce: effective_weapon_nonce,
                mode: PendingReloadMode::Magazine {
                    mag_slot,
                    mag_nonce,
                    dry,
                },
                remaining_s,
                creative_infinite,
            });
            runtime.start_body_action(
                if dry {
                    BODY_ACTION_RELOAD_DRY
                } else {
                    BODY_ACTION_RELOAD_TAC
                },
                remaining_s,
            );
            if let Some(bus) = acoustic_bus {
                bus.push_sound(AiSoundEvent {
                    pos: actor_pos,
                    kind: AiSoundKind::Reload,
                    source_team_id: Some(TEAM_FRIENDLY),
                    source_entity: Some(sender_entity),
                    base_range_m: 12.0,
                });
            }
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                    &weapon,
                    &runtime,
                    REJECT_NONE,
                )),
            );
        }
        ACTION_RELOAD_CANCEL => {
            if let Some(mut rel) = runtime.reload {
                match rel.mode {
                    PendingReloadMode::Magazine { .. } => {
                        runtime.reload = None;
                        if matches!(
                            runtime.active_action_kind,
                            BODY_ACTION_RELOAD_TAC | BODY_ACTION_RELOAD_DRY
                        ) {
                            runtime.active_action_kind = BODY_ACTION_NONE;
                            runtime.active_action_elapsed_s = 0.0;
                            runtime.active_action_duration_s = 0.0;
                        }
                    }
                    PendingReloadMode::Cyclic {
                        stage,
                        box_slot,
                        box_nonce,
                        speed_scale,
                        ..
                    } => {
                        if !stage.is_exiting() {
                            let cancel_s =
                                (weapon_def.reload_profile.cancel_s * speed_scale).clamp(0.05, 2.0);
                            let next_stage = CyclicReloadStage::Cancel {
                                cycle_index: stage.cycle_index(),
                            };
                            rel.mode = PendingReloadMode::Cyclic {
                                stage: next_stage,
                                box_slot,
                                box_nonce,
                                speed_scale,
                                cancel_requested: true,
                            };
                            rel.remaining_s = cancel_s;
                            runtime.reload = Some(rel);
                            runtime.start_body_action(next_stage.body_action_kind(), cancel_s);
                        }
                    }
                }
            }
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                    &weapon,
                    &runtime,
                    REJECT_NONE,
                )),
            );
        }
        ACTION_CYCLE_FIRE_MODE => {
            if touched_slots.contains(&slot_key) {
                send_sector0_to_player(
                    packets,
                    sender_session,
                    &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                        &weapon,
                        &runtime,
                        REJECT_RATE_LIMITED,
                    )),
                );
                return;
            }
            if weapon_def.fire_modes.len() > 1 {
                runtime.start_body_action(BODY_ACTION_FIRE_MODE, 0.28);
                let cur_idx = weapon_def
                    .fire_modes
                    .iter()
                    .position(|&m| m == weapon.fire_mode)
                    .unwrap_or(0);
                weapon.fire_mode =
                    weapon_def.fire_modes[(cur_idx + 1) % weapon_def.fire_modes.len()];
                if let Some(table_ref) = table
                    && let Some(stack) =
                        build_weapon_stack_catalog(&weapon, nonce, catalog, table_ref)
                {
                    let _ = replace_slot_stack(
                        sender_entity,
                        u16::from(held_slot),
                        Some((stack, 1)),
                        gm,
                        true,
                        vanilla_present,
                        fallback_src,
                        commands,
                    );
                }
                touched_slots.insert(slot_key);
            }
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                    &weapon,
                    &runtime,
                    REJECT_NONE,
                )),
            );
        }
        ACTION_TOGGLE_TACTICAL | ACTION_CYCLE_TACTICAL_MODE => {
            if touched_slots.contains(&slot_key) {
                send_sector0_to_player(
                    packets,
                    sender_session,
                    &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                        &weapon,
                        &runtime,
                        REJECT_RATE_LIMITED,
                    )),
                );
                return;
            }
            let modes: Vec<TacticalMode> = weapon
                .attachment_id(AttachSlotKind::TacticalSide)
                .and_then(|id| catalog.attachment(id))
                .map(|att| att.tactical_modes.clone())
                .unwrap_or_default();
            if !modes.is_empty() {
                runtime.start_body_action(BODY_ACTION_TAC_TOGGLE, 0.22);
                weapon.tactical_mode = if req.action == ACTION_TOGGLE_TACTICAL {
                    if weapon.tactical_mode.is_active() {
                        TacticalMode::Off
                    } else {
                        modes
                            .iter()
                            .copied()
                            .find(|m| m.is_active())
                            .unwrap_or(TacticalMode::Off)
                    }
                } else {
                    let cur = modes
                        .iter()
                        .position(|&m| m == weapon.tactical_mode)
                        .unwrap_or(modes.len().saturating_sub(1));
                    modes[(cur + 1) % modes.len()]
                };
                runtime.last_tactical_flags = (weapon.tactical_mode.wire_tag() & 0x07)
                    | (runtime.last_tactical_flags & TACTICAL_FLAG_CLIENT_MASK);
                if let Some(table_ref) = table
                    && let Some(stack) =
                        build_weapon_stack_catalog(&weapon, nonce, catalog, table_ref)
                {
                    let _ = replace_slot_stack(
                        sender_entity,
                        u16::from(held_slot),
                        Some((stack, 1)),
                        gm,
                        true,
                        vanilla_present,
                        fallback_src,
                        commands,
                    );
                }
                touched_slots.insert(slot_key);
                let vis = ServerMessage::PlayerWeaponVisualSync(build_visual_sync_msg(
                    sender_net_id,
                    Some(&weapon),
                    &runtime,
                ));
                broadcast_within_range(
                    packets,
                    actor_pos,
                    VISUAL_BROADCAST_RANGE_M,
                    peer_positions,
                    &vis,
                );
            }
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                    &weapon,
                    &runtime,
                    REJECT_NONE,
                )),
            );
        }
        ACTION_MAG_CHECK => {
            runtime.start_body_action(
                BODY_ACTION_MAG_CHECK,
                sector0_protocol::arsenal::check_s(&weapon.weapon_id)
                    .unwrap_or(sector0_protocol::parkour::MAG_CHECK_DURATION_S),
            );
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                    &weapon,
                    &runtime,
                    REJECT_NONE,
                )),
            );
        }
        ACTION_TOGGLE_CUSTOMIZE_MODE => {
            runtime.reload = None;
            runtime.start_body_action(BODY_ACTION_CUSTOMIZE, 1.05);
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                    &weapon,
                    &runtime,
                    REJECT_NONE,
                )),
            );
        }
        _ => {}
    }
}

/// Atomic attachment/magazine swap or detach (`0x32`). Works in-place even when all 36 slots are full!
#[allow(clippy::too_many_arguments)]
fn handle_weapon_attach_swap_request(
    sender_entity: Entity,
    sender_session: PlayerSession,
    sender_net_id: u32,
    req: WeaponAttachSwapRequestMsg,
    catalog: &WeaponCatalog,
    players: &mut WeaponPacketPlayerQuery<'_, '_>,
    custom_data: &Query<&CustomData>,
    table: Option<&ItemTable>,
    vanilla_present: bool,
    fallback_src: Option<RequestSource>,
    peer_positions: &[(PlayerSession, DVec3)],
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    touched_slots: &mut HashSet<(Entity, u16)>,
) {
    let Ok((_, _, gm, tf, _, med, posture, occ, slots, _, mut runtime, _)) =
        players.get_mut(sender_entity)
    else {
        return;
    };
    if med.0.life_state != LifeState::Alive || posture.is_immobilized() || occ.is_some() {
        return;
    }
    let Some(table_ref) = table else {
        return;
    };
    let Some(slots) = slots else {
        return;
    };
    let Some(slot_kind) = AttachSlotKind::from_wire_tag(req.slot_kind) else {
        return;
    };
    let weapon_slot = u16::from(req.weapon_slot);
    if weapon_slot >= MAIN_INVENTORY_SLOTS {
        return;
    }
    let Some((mut weapon, weapon_nonce)) =
        read_slot_weapon(slots, weapon_slot, custom_data, catalog)
    else {
        send_sector0_to_player(
            packets,
            sender_session,
            &ServerMessage::WeaponStateSync(build_empty_weapon_state_sync_msg(
                REJECT_INVALID_WEAPON,
            )),
        );
        return;
    };

    let weapon_key = (sender_entity, weapon_slot);
    if touched_slots.contains(&weapon_key) {
        send_sector0_to_player(
            packets,
            sender_session,
            &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                &weapon,
                &runtime,
                REJECT_RATE_LIMITED,
            )),
        );
        return;
    }

    // Cancel pending reload on the modified firearm.
    if runtime
        .reload
        .is_some_and(|r| r.weapon_slot == req.weapon_slot)
    {
        runtime.reload = None;
    }

    let actor_pos = DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z);
    let is_creative = matches!(gm, Some(PlayerGameMode(GameMode::Creative)));

    if req.target_inv_slot <= -2 {
        // CREATIVE CATALOG EQUIP: index `(-target_inv_slot - 2)` into sorted compatible attachments.
        if !is_creative {
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                    &weapon,
                    &runtime,
                    REJECT_INVALID_SLOT,
                )),
            );
            return;
        }
        let cat_idx = (-i16::from(req.target_inv_slot) - 2) as usize;
        let Some(weapon_def) = catalog.weapon(&weapon.weapon_id) else {
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                    &weapon,
                    &runtime,
                    REJECT_INVALID_WEAPON,
                )),
            );
            return;
        };
        let iface = weapon_def.slot_interfaces.for_slot(slot_kind);
        let mut compat: Vec<&sector0_weapons::AttachmentDef> = catalog
            .attachments
            .iter()
            .filter(|att| att.slot == slot_kind && !iface.is_empty() && att.mount_interface == iface)
            .collect();
        compat.sort_by(|a, b| a.id.cmp(&b.id));
        let Some(att) = compat.get(cat_idx).copied() else {
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                    &weapon,
                    &runtime,
                    REJECT_INVALID_SLOT,
                )),
            );
            return;
        };

        if slot_kind == AttachSlotKind::Mag {
            let cap = att.capacity.min(MAX_MAG_CAPACITY as u8);
            if cap == 0
                || weapon
                    .validate_attach_swap(catalog, AttachSlotKind::Mag, Some(&att.id))
                    .is_err()
            {
                send_sector0_to_player(
                    packets,
                    sender_session,
                    &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                        &weapon,
                        &runtime,
                        REJECT_INCOMPATIBLE_ATTACH,
                    )),
                );
                return;
            }
            let ammo_id = weapon_default_ammo_id(&weapon, weapon_def, catalog);
            weapon.mag = Some(MagazineStack::new_filled(&att.id, cap, ammo_id));
            weapon.attachments[AttachSlotKind::Mag.index()] = Some(att.id.clone());
        } else if weapon
            .apply_attach_swap(catalog, slot_kind, Some(att.id.clone()))
            .is_err()
        {
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                    &weapon,
                    &runtime,
                    REJECT_INCOMPATIBLE_ATTACH,
                )),
            );
            return;
        }

        let Some(weapon_stack) =
            build_weapon_stack_catalog(&weapon, weapon_nonce, catalog, table_ref)
        else {
            return;
        };
        if !replace_slot_stack(
            sender_entity,
            weapon_slot,
            Some((weapon_stack, 1)),
            gm,
            true,
            vanilla_present,
            fallback_src,
            commands,
        ) {
            return;
        }
        touched_slots.insert(weapon_key);
    } else if req.target_inv_slot == -1 {
        // DETACH: requires an empty slot in 0..36 in Survival; in Creative still detaches if bag is full.
        let free_slot = (0..MAIN_INVENTORY_SLOTS).find(|&idx| {
            idx != weapon_slot
                && !touched_slots.contains(&(sender_entity, idx))
                && slots.get(usize::from(idx)).is_none()
        });
        if free_slot.is_none() && !is_creative {
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                    &weapon,
                    &runtime,
                    REJECT_INVENTORY_FULL,
                )),
            );
            return;
        }

        let detached_stack = if slot_kind == AttachSlotKind::Mag {
            let Some(old_mag) = weapon.mag.take() else {
                send_sector0_to_player(
                    packets,
                    sender_session,
                    &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                        &weapon,
                        &runtime,
                        REJECT_INVALID_SLOT,
                    )),
                );
                return;
            };
            weapon.attachments[AttachSlotKind::Mag.index()] = None;
            free_slot.and_then(|_| {
                build_magazine_stack_catalog(&old_mag, next_item_nonce(), catalog, table_ref)
            })
        } else {
            match weapon.apply_attach_swap(catalog, slot_kind, None) {
                Ok(Some(old_id)) => free_slot
                    .and_then(|_| build_attachment_stack(&old_id, next_item_nonce(), table_ref)),
                Ok(None) => {
                    send_sector0_to_player(
                        packets,
                        sender_session,
                        &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                            &weapon,
                            &runtime,
                            REJECT_INVALID_SLOT,
                        )),
                    );
                    return;
                }
                Err(_) => {
                    send_sector0_to_player(
                        packets,
                        sender_session,
                        &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                            &weapon,
                            &runtime,
                            REJECT_INCOMPATIBLE_ATTACH,
                        )),
                    );
                    return;
                }
            }
        };

        if free_slot.is_some() && detached_stack.is_none() {
            return;
        }
        let Some(weapon_stack) =
            build_weapon_stack_catalog(&weapon, weapon_nonce, catalog, table_ref)
        else {
            return;
        };

        let ok_w = replace_slot_stack(
            sender_entity,
            weapon_slot,
            Some((weapon_stack, 1)),
            gm,
            true,
            vanilla_present,
            fallback_src,
            commands,
        );
        let ok_d = match (free_slot, detached_stack) {
            (Some(dest_slot), Some(stack)) => replace_slot_stack(
                sender_entity,
                dest_slot,
                Some((stack, 1)),
                gm,
                true,
                vanilla_present,
                fallback_src,
                commands,
            ),
            _ => true,
        };
        if !ok_w || !ok_d {
            return;
        }
        touched_slots.insert(weapon_key);
        if let Some(dest_slot) = free_slot {
            touched_slots.insert((sender_entity, dest_slot));
        }
    } else {
        // EQUIP / IN-PLACE SWAP: works even when all 36 slots are full!
        let inv_slot = req.target_inv_slot as u16;
        if inv_slot >= MAIN_INVENTORY_SLOTS || inv_slot == weapon_slot {
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                    &weapon,
                    &runtime,
                    REJECT_INVALID_SLOT,
                )),
            );
            return;
        }
        let inv_key = (sender_entity, inv_slot);
        if touched_slots.contains(&inv_key) {
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                    &weapon,
                    &runtime,
                    REJECT_RATE_LIMITED,
                )),
            );
            return;
        }

        // If a mag-pack session locks `inv_slot`, cleanly cancel it before mutating slots.
        if let Some(sess) = runtime.mag_pack
            && (u16::from(sess.mag_slot) == inv_slot || u16::from(sess.box_slot) == inv_slot)
        {
            runtime.mag_pack = None;
            send_mag_pack_closed(
                packets,
                sender_session,
                sess.mag_slot,
                sess.box_slot,
                PACK_REJECT_SLOT_TAMPERED,
            );
        }

        let inv_replacement = if slot_kind == AttachSlotKind::Mag {
            let Some((new_mag, _)) = read_slot_magazine(slots, inv_slot, custom_data, catalog)
            else {
                send_sector0_to_player(
                    packets,
                    sender_session,
                    &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                        &weapon,
                        &runtime,
                        REJECT_INCOMPATIBLE_ATTACH,
                    )),
                );
                return;
            };
            if weapon
                .validate_attach_swap(catalog, AttachSlotKind::Mag, Some(&new_mag.mag_id))
                .is_err()
            {
                send_sector0_to_player(
                    packets,
                    sender_session,
                    &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                        &weapon,
                        &runtime,
                        REJECT_INCOMPATIBLE_ATTACH,
                    )),
                );
                return;
            }
            let new_mag_id = new_mag.mag_id.clone();
            let old_mag = weapon.mag.replace(new_mag);
            weapon.attachments[AttachSlotKind::Mag.index()] = Some(new_mag_id);
            match old_mag {
                Some(old) => {
                    let Some(old_stack) = build_magazine_stack_catalog(
                        &old,
                        next_item_nonce(),
                        catalog,
                        table_ref,
                    )
                    else {
                        return;
                    };
                    Some((old_stack, 1))
                }
                None => None,
            }
        } else {
            let Some((new_att_id, _)) = read_slot_attachment(slots, inv_slot, custom_data, catalog)
            else {
                send_sector0_to_player(
                    packets,
                    sender_session,
                    &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                        &weapon,
                        &runtime,
                        REJECT_INCOMPATIBLE_ATTACH,
                    )),
                );
                return;
            };
            let old_att =
                match weapon.apply_attach_swap(catalog, slot_kind, Some(new_att_id.to_owned())) {
                    Ok(old) => old,
                    Err(_) => {
                        send_sector0_to_player(
                            packets,
                            sender_session,
                            &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                                &weapon,
                                &runtime,
                                REJECT_INCOMPATIBLE_ATTACH,
                            )),
                        );
                        return;
                    }
                };
            match old_att {
                Some(old_id) => {
                    let Some(old_stack) =
                        build_attachment_stack(&old_id, next_item_nonce(), table_ref)
                    else {
                        return;
                    };
                    Some((old_stack, 1))
                }
                None => None,
            }
        };

        let Some(weapon_stack) =
            build_weapon_stack_catalog(&weapon, weapon_nonce, catalog, table_ref)
        else {
            return;
        };
        let ok_w = replace_slot_stack(
            sender_entity,
            weapon_slot,
            Some((weapon_stack, 1)),
            gm,
            true,
            vanilla_present,
            fallback_src,
            commands,
        );
        let ok_i = replace_slot_stack(
            sender_entity,
            inv_slot,
            inv_replacement,
            gm,
            true,
            vanilla_present,
            fallback_src,
            commands,
        );
        if !ok_w || !ok_i {
            return;
        }
        touched_slots.insert(weapon_key);
        touched_slots.insert(inv_key);
    }

    runtime.last_tactical_flags = (weapon.tactical_mode.wire_tag() & 0x07)
        | (runtime.last_tactical_flags & TACTICAL_FLAG_CLIENT_MASK);
    runtime.start_body_action(BODY_ACTION_CUSTOMIZE, 0.85);
    send_sector0_to_player(
        packets,
        sender_session,
        &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
            &weapon,
            &runtime,
            REJECT_NONE,
        )),
    );
    let vis = ServerMessage::PlayerWeaponVisualSync(build_visual_sync_msg(
        sender_net_id,
        Some(&weapon),
        &runtime,
    ));
    broadcast_within_range(
        packets,
        actor_pos,
        VISUAL_BROADCAST_RANGE_M,
        peer_positions,
        &vis,
    );
}

/// Zero-dupe server slot-locked magazine packing session handler (`0x33`).
#[allow(clippy::too_many_arguments)]
fn handle_mag_pack_action(
    sender_entity: Entity,
    sender_session: PlayerSession,
    req: MagPackActionMsg,
    now_ms: u64,
    catalog: &WeaponCatalog,
    players: &mut WeaponPacketPlayerQuery<'_, '_>,
    custom_data: &Query<&CustomData>,
    table: Option<&ItemTable>,
    vanilla_present: bool,
    fallback_src: Option<RequestSource>,
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    touched_slots: &mut HashSet<(Entity, u16)>,
) {
    let Ok((_, _, gm, _, _, med, posture, occ, slots, _, mut runtime, _)) =
        players.get_mut(sender_entity)
    else {
        return;
    };
    if med.0.life_state != LifeState::Alive || posture.is_immobilized() || occ.is_some() {
        if let Some(sess) = runtime.mag_pack.take() {
            send_mag_pack_closed(
                packets,
                sender_session,
                sess.mag_slot,
                sess.box_slot,
                PACK_REJECT_SESSION_CLOSED,
            );
        }
        return;
    }
    let Some(slots) = slots else {
        return;
    };

    match req.op {
        MAG_PACK_OPEN => {
            let mag_slot = u16::from(req.mag_slot);
            let unload_only = req.box_slot == u8::MAX;
            let box_slot = u16::from(req.box_slot);
            if mag_slot >= MAIN_INVENTORY_SLOTS
                || (!unload_only && (box_slot >= MAIN_INVENTORY_SLOTS || mag_slot == box_slot))
            {
                send_mag_pack_closed(
                    packets,
                    sender_session,
                    req.mag_slot,
                    req.box_slot,
                    PACK_REJECT_INVALID_SLOT,
                );
                return;
            }
            let Some((mag, mag_nonce)) = read_slot_magazine(slots, mag_slot, custom_data, catalog)
            else {
                send_mag_pack_closed(
                    packets,
                    sender_session,
                    req.mag_slot,
                    req.box_slot,
                    PACK_REJECT_INVALID_SLOT,
                );
                return;
            };
            if mag_nonce == 0 {
                send_mag_pack_closed(
                    packets,
                    sender_session,
                    req.mag_slot,
                    req.box_slot,
                    PACK_REJECT_INCOMPATIBLE_CALIBER,
                );
                return;
            }
            if unload_only {
                let session =
                    ActiveMagPackSession::open(req.mag_slot, u8::MAX, mag_nonce, 1, now_ms);
                runtime.mag_pack = Some(session);
                let mag_cap = mag.effective_capacity() as u8;
                send_sector0_to_player(
                    packets,
                    sender_session,
                    &ServerMessage::MagPackSessionSync(MagPackSessionSyncMsg {
                        active: true,
                        mag_slot: req.mag_slot,
                        box_slot: u8::MAX,
                        mag_id: mag.mag_id,
                        mag_cap,
                        mag_rounds: mag.rounds,
                        box_ammo_id: 0,
                        box_count: 0,
                        box_cap: 30,
                        reject_reason: PACK_REJECT_NONE,
                    }),
                );
                return;
            }
            let Some((box_item_id, box_stack, box_nonce)) =
                read_slot_ammo_box_catalog(slots, box_slot, custom_data, catalog)
            else {
                send_mag_pack_closed(
                    packets,
                    sender_session,
                    req.mag_slot,
                    req.box_slot,
                    PACK_REJECT_INVALID_SLOT,
                );
                return;
            };
            let compatible = if box_stack.ammo_id != 0 {
                catalog.mag_accepts_ammo(&mag.mag_id, box_stack.ammo_id)
            } else {
                catalog.ammo_box(&box_item_id).is_some_and(|def| {
                    def.supported_ammo_ids
                        .iter()
                        .any(|&aid| catalog.mag_accepts_ammo(&mag.mag_id, aid))
                })
            };
            if box_nonce == 0 || !compatible {
                send_mag_pack_closed(
                    packets,
                    sender_session,
                    req.mag_slot,
                    req.box_slot,
                    PACK_REJECT_INCOMPATIBLE_CALIBER,
                );
                return;
            }

            let session = ActiveMagPackSession::open(
                req.mag_slot,
                req.box_slot,
                mag_nonce,
                box_nonce,
                now_ms,
            );
            runtime.mag_pack = Some(session);
            let mag_cap = mag.effective_capacity() as u8;
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::MagPackSessionSync(MagPackSessionSyncMsg {
                    active: true,
                    mag_slot: req.mag_slot,
                    box_slot: req.box_slot,
                    mag_id: mag.mag_id,
                    mag_cap,
                    mag_rounds: mag.rounds,
                    box_ammo_id: box_stack.ammo_id,
                    box_count: box_stack.count,
                    box_cap: box_stack.capacity,
                    reject_reason: PACK_REJECT_NONE,
                }),
            );
        }
        MAG_PACK_CLOSE => {
            let (ms, bs) = runtime
                .mag_pack
                .take()
                .map_or((req.mag_slot, req.box_slot), |s| (s.mag_slot, s.box_slot));
            send_mag_pack_closed(packets, sender_session, ms, bs, PACK_REJECT_NONE);
        }
        MAG_PACK_SWITCH_BOX => {
            let Some(mut sess) = runtime.mag_pack else {
                send_mag_pack_closed(
                    packets,
                    sender_session,
                    req.mag_slot,
                    req.box_slot,
                    PACK_REJECT_SESSION_CLOSED,
                );
                return;
            };
            let new_box_slot = u16::from(req.box_slot);
            if new_box_slot >= MAIN_INVENTORY_SLOTS || req.box_slot == sess.mag_slot {
                send_mag_pack_closed(
                    packets,
                    sender_session,
                    sess.mag_slot,
                    req.box_slot,
                    PACK_REJECT_INVALID_SLOT,
                );
                return;
            }
            let Some((mag, cur_mag_nonce)) =
                read_slot_magazine(slots, u16::from(sess.mag_slot), custom_data, catalog)
            else {
                runtime.mag_pack = None;
                send_mag_pack_closed(
                    packets,
                    sender_session,
                    sess.mag_slot,
                    sess.box_slot,
                    PACK_REJECT_SLOT_TAMPERED,
                );
                return;
            };
            if cur_mag_nonce != sess.mag_nonce {
                runtime.mag_pack = None;
                send_mag_pack_closed(
                    packets,
                    sender_session,
                    sess.mag_slot,
                    sess.box_slot,
                    PACK_REJECT_SLOT_TAMPERED,
                );
                return;
            }
            let Some((box_item_id, box_stack, new_box_nonce)) =
                read_slot_ammo_box_catalog(slots, new_box_slot, custom_data, catalog)
            else {
                let mag_cap = mag.effective_capacity() as u8;
                send_sector0_to_player(
                    packets,
                    sender_session,
                    &ServerMessage::MagPackSessionSync(MagPackSessionSyncMsg {
                        active: true,
                        mag_slot: sess.mag_slot,
                        box_slot: sess.box_slot,
                        mag_id: mag.mag_id,
                        mag_cap,
                        mag_rounds: mag.rounds,
                        box_ammo_id: 0,
                        box_count: 0,
                        box_cap: 0,
                        reject_reason: PACK_REJECT_INVALID_SLOT,
                    }),
                );
                return;
            };
            let compat = if box_stack.ammo_id != 0 {
                catalog.mag_accepts_ammo(&mag.mag_id, box_stack.ammo_id)
            } else {
                catalog.ammo_box(&box_item_id).is_some_and(|def| {
                    def.supported_ammo_ids
                        .iter()
                        .any(|&aid| catalog.mag_accepts_ammo(&mag.mag_id, aid))
                })
            };
            if new_box_nonce == 0 || !compat {
                let mag_cap = mag.effective_capacity() as u8;
                send_sector0_to_player(
                    packets,
                    sender_session,
                    &ServerMessage::MagPackSessionSync(MagPackSessionSyncMsg {
                        active: true,
                        mag_slot: sess.mag_slot,
                        box_slot: sess.box_slot,
                        mag_id: mag.mag_id,
                        mag_cap,
                        mag_rounds: mag.rounds,
                        box_ammo_id: box_stack.ammo_id,
                        box_count: box_stack.count,
                        box_cap: box_stack.capacity,
                        reject_reason: PACK_REJECT_INCOMPATIBLE_CALIBER,
                    }),
                );
                return;
            }
            sess.box_slot = req.box_slot;
            sess.box_nonce = new_box_nonce;
            runtime.mag_pack = Some(sess);
            let mag_cap = mag.effective_capacity() as u8;
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::MagPackSessionSync(MagPackSessionSyncMsg {
                    active: true,
                    mag_slot: sess.mag_slot,
                    box_slot: sess.box_slot,
                    mag_id: mag.mag_id,
                    mag_cap,
                    mag_rounds: mag.rounds,
                    box_ammo_id: box_stack.ammo_id,
                    box_count: box_stack.count,
                    box_cap: box_stack.capacity,
                    reject_reason: PACK_REJECT_NONE,
                }),
            );
        }
        MAG_PACK_LOAD_ONE | MAG_PACK_UNLOAD_ONE => {
            let Some(mut sess) = runtime.mag_pack else {
                send_mag_pack_closed(
                    packets,
                    sender_session,
                    req.mag_slot,
                    req.box_slot,
                    PACK_REJECT_SESSION_CLOSED,
                );
                return;
            };
            let Some(table_ref) = table else {
                return;
            };

            // Re-read LIVE inventory slots & nonces every single step (zero-dupe lock!).
            let Some((mut mag, cur_mag_nonce)) =
                read_slot_magazine(slots, u16::from(sess.mag_slot), custom_data, catalog)
            else {
                runtime.mag_pack = None;
                send_mag_pack_closed(
                    packets,
                    sender_session,
                    sess.mag_slot,
                    sess.box_slot,
                    PACK_REJECT_SLOT_TAMPERED,
                );
                return;
            };
            if touched_slots.contains(&(sender_entity, u16::from(sess.mag_slot)))
                || (sess.box_slot != u8::MAX
                    && touched_slots.contains(&(sender_entity, u16::from(sess.box_slot))))
            {
                let mag_cap = mag.effective_capacity() as u8;
                send_sector0_to_player(
                    packets,
                    sender_session,
                    &ServerMessage::MagPackSessionSync(MagPackSessionSyncMsg {
                        active: true,
                        mag_slot: sess.mag_slot,
                        box_slot: sess.box_slot,
                        mag_id: mag.mag_id,
                        mag_cap,
                        mag_rounds: mag.rounds,
                        box_ammo_id: 0,
                        box_count: 0,
                        box_cap: 0,
                        reject_reason: PACK_REJECT_TOO_FAST,
                    }),
                );
                return;
            }

            let mut resolved_box = if sess.box_slot == u8::MAX {
                None
            } else {
                let Some((bid, bs, bn)) =
                    read_slot_ammo_box_catalog(slots, u16::from(sess.box_slot), custom_data, catalog)
                else {
                    runtime.mag_pack = None;
                    send_mag_pack_closed(
                        packets,
                        sender_session,
                        sess.mag_slot,
                        sess.box_slot,
                        PACK_REJECT_SLOT_TAMPERED,
                    );
                    return;
                };
                if bn != sess.box_nonce {
                    runtime.mag_pack = None;
                    send_mag_pack_closed(
                        packets,
                        sender_session,
                        sess.mag_slot,
                        sess.box_slot,
                        PACK_REJECT_SLOT_TAMPERED,
                    );
                    return;
                }
                Some((bid, bs, bn))
            };

            // When unloading, if no box is bound OR the bound box is full / different ammo type,
            // auto-route into an existing non-full matching box or create a fresh box in a free slot!
            if req.op == MAG_PACK_UNLOAD_ONE
                && let Some(top_ammo) = mag.peek_top()
                && resolved_box.as_ref().is_none_or(|(_, bs, _)| {
                    bs.is_full() || (bs.ammo_id != 0 && bs.ammo_id != top_ammo)
                })
            {
                let mut found_partial: Option<(
                    u8,
                    String,
                    sector0_weapons::AmmoBoxStack,
                    u64,
                )> = None;
                let mut free_slot: Option<u8> = None;
                for s in 0..MAIN_INVENTORY_SLOTS {
                    if s == u16::from(sess.mag_slot) || touched_slots.contains(&(sender_entity, s))
                    {
                        continue;
                    }
                    if let Some((bid, bs, bn)) =
                        read_slot_ammo_box_catalog(slots, s, custom_data, catalog)
                    {
                        if bn != 0 && !bs.is_full() && (bs.ammo_id == top_ammo || bs.ammo_id == 0) {
                            found_partial = Some((s as u8, bid, bs, bn));
                            break;
                        }
                    } else if free_slot.is_none() && slots.get(usize::from(s)).is_none() {
                        free_slot = Some(s as u8);
                    }
                }
                if let Some((ns, bid, bs, bn)) = found_partial {
                    sess.box_slot = ns;
                    sess.box_nonce = bn;
                    resolved_box = Some((bid, bs, bn));
                } else if let Some(fs) = free_slot {
                    let new_box_id = catalog
                        .ammo_boxes
                        .iter()
                        .find(|b| b.supported_ammo_ids.contains(&top_ammo))
                        .map(|b| b.id.clone())
                        .unwrap_or_else(|| {
                            ammo_box_id_for_ammo(top_ammo)
                                .unwrap_or(ITEM_ID_AMMO_BOX_556)
                                .to_owned()
                        });
                    let cap = catalog.ammo_box(&new_box_id).map_or(30, |b| b.capacity);
                    let fresh_nonce = next_item_nonce();
                    sess.box_slot = fs;
                    sess.box_nonce = fresh_nonce;
                    resolved_box = Some((
                        new_box_id,
                        sector0_weapons::AmmoBoxStack {
                            ammo_id: top_ammo,
                            count: 0,
                            capacity: cap,
                        },
                        fresh_nonce,
                    ));
                }
            }

            let Some((box_item_id, mut box_stack, cur_box_nonce)) = resolved_box else {
                let mag_cap = mag.effective_capacity() as u8;
                send_sector0_to_player(
                    packets,
                    sender_session,
                    &ServerMessage::MagPackSessionSync(MagPackSessionSyncMsg {
                        active: true,
                        mag_slot: sess.mag_slot,
                        box_slot: sess.box_slot,
                        mag_id: mag.mag_id,
                        mag_cap,
                        mag_rounds: mag.rounds,
                        box_ammo_id: 0,
                        box_count: 0,
                        box_cap: 30,
                        reject_reason: if req.op == MAG_PACK_UNLOAD_ONE {
                            PACK_REJECT_BOX_FULL
                        } else {
                            PACK_REJECT_BOX_EMPTY
                        },
                    }),
                );
                return;
            };

            let step_res = if req.op == MAG_PACK_LOAD_ONE {
                sess.try_load_one(
                    catalog,
                    now_ms,
                    cur_mag_nonce,
                    cur_box_nonce,
                    &mut mag,
                    &mut box_stack,
                )
            } else {
                sess.try_unload_one(
                    catalog,
                    now_ms,
                    cur_mag_nonce,
                    cur_box_nonce,
                    &mut mag,
                    &mut box_stack,
                )
            };

            match step_res {
                Ok(_) => {
                    let Some(new_mag_stack) =
                        build_magazine_stack_catalog(&mag, sess.mag_nonce, catalog, table_ref)
                    else {
                        return;
                    };
                    let box_depleted = box_stack.count == 0;
                    let box_replacement = if box_depleted {
                        None
                    } else {
                        let Some(bs) = build_ammo_box_stack_catalog(
                            &box_item_id,
                            box_stack,
                            sess.box_nonce,
                            catalog,
                            table_ref,
                        ) else {
                            return;
                        };
                        Some((bs, 1))
                    };
                    let ok_m = replace_slot_stack(
                        sender_entity,
                        u16::from(sess.mag_slot),
                        Some((new_mag_stack, 1)),
                        gm,
                        true,
                        vanilla_present,
                        fallback_src,
                        commands,
                    );
                    let ok_b = replace_slot_stack(
                        sender_entity,
                        u16::from(sess.box_slot),
                        box_replacement,
                        gm,
                        true,
                        vanilla_present,
                        fallback_src,
                        commands,
                    );
                    if !ok_m || !ok_b {
                        return;
                    }
                    touched_slots.insert((sender_entity, u16::from(sess.mag_slot)));
                    touched_slots.insert((sender_entity, u16::from(sess.box_slot)));
                    let still_active = !box_depleted;
                    runtime.mag_pack = still_active.then_some(sess);
                    let mag_cap = mag.effective_capacity() as u8;
                    send_sector0_to_player(
                        packets,
                        sender_session,
                        &ServerMessage::MagPackSessionSync(MagPackSessionSyncMsg {
                            active: still_active,
                            mag_slot: sess.mag_slot,
                            box_slot: sess.box_slot,
                            mag_id: mag.mag_id,
                            mag_cap,
                            mag_rounds: mag.rounds,
                            box_ammo_id: box_stack.ammo_id,
                            box_count: box_stack.count,
                            box_cap: box_stack.capacity,
                            reject_reason: PACK_REJECT_NONE,
                        }),
                    );
                }
                Err(reject) => {
                    let still_active = sess.is_active();
                    runtime.mag_pack = still_active.then_some(sess);
                    let mag_cap = mag.effective_capacity() as u8;
                    send_sector0_to_player(
                        packets,
                        sender_session,
                        &ServerMessage::MagPackSessionSync(MagPackSessionSyncMsg {
                            active: still_active,
                            mag_slot: sess.mag_slot,
                            box_slot: sess.box_slot,
                            mag_id: mag.mag_id,
                            mag_cap,
                            mag_rounds: mag.rounds,
                            box_ammo_id: box_stack.ammo_id,
                            box_count: box_stack.count,
                            box_cap: box_stack.capacity,
                            reject_reason: pack_reject_to_wire(reject),
                        }),
                    );
                }
            }
        }
        _ => {}
    }
}

/// Validates and applies `0x34 PlayerStanceRequest` (`Standing`, `Crouching`, `Prone`) with
/// real voxel ceiling clearance (`1.50 / 1.80 m`) and rear-wall `0.95 m` pushback.
fn handle_player_stance_request(
    sender_entity: Entity,
    sender_net_id: u32,
    req: PlayerStanceRequestMsg,
    voxel_query: Option<&dyn SmallArmsVoxelQuery>,
    players: &mut WeaponPacketPlayerQuery<'_, '_>,
    peer_positions: &[(PlayerSession, DVec3)],
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let Some(target) = PlayerStance::from_wire_tag(req.target_stance) else {
        return;
    };
    let Ok((_, _, _, mut tf, tp_state, med, posture, occ, _, _, mut runtime, mut stance)) =
        players.get_mut(sender_entity)
    else {
        return;
    };
    if med.0.life_state != LifeState::Alive || posture.is_immobilized() || occ.is_some() {
        return;
    }

    let foot_pos = DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z);
    let clearance = voxel_query.map_or(2.5, |q| measure_ceiling_clearance_m(q, foot_pos));
    let mut outcome = stance.controller.request_transition(
        target,
        req.from_sprint,
        clearance,
        med.0.movement_speed_mult,
    );
    // If standing up from prone is blocked by a medium ceiling (1.50..1.80 m), fall back to crouch
    // instead of trapping the player on the ground.
    if matches!(outcome, StanceTransitionOutcome::BlockedLowCeiling { .. })
        && stance.controller.current == PlayerStance::Prone
        && target == PlayerStance::Standing
    {
        outcome = stance.controller.request_transition(
            PlayerStance::Crouching,
            false,
            clearance,
            med.0.movement_speed_mult,
        );
    }

    let transition_ms = match outcome {
        StanceTransitionOutcome::Started { to, duration_s, .. } => {
            if to == PlayerStance::Prone {
                // Non-sprint drops settle with residual walk momentum; prevent false crawl lockout.
                if !req.from_sprint {
                    stance.pushback_grace_s = stance.pushback_grace_s.max(0.35);
                }
            }
            if to == PlayerStance::Prone
                && let Some(q) = voxel_query
            {
                let s0_yaw = s0_yaw_from_mc_yaw_deg(tf.rotation.yaw());
                let rear_clear = measure_rear_wall_clearance_m(q, foot_pos, s0_yaw);
                let front_clear = measure_front_wall_clearance_m(q, foot_pos, s0_yaw);
                let adj = compute_prone_wall_adjustment(rear_clear, front_clear);
                let [dx, dz] = compute_prone_wall_push_xz(s0_yaw, adj.push_forward_m);
                if dx.abs() > 1e-4 || dz.abs() > 1e-4 {
                    let pushed = BevyDVec3::new(
                        tf.translation.x + dx,
                        tf.translation.y,
                        tf.translation.z + dz,
                    );
                    let dest_voxel = [
                        pushed.x.floor() as i32,
                        (pushed.y + 0.25).floor() as i32,
                        pushed.z.floor() as i32,
                    ];
                    if !q.is_solid_collider(dest_voxel)
                        && tp_state.is_none_or(|tp| tp.pending().is_none())
                    {
                        // Leave synced_transform untouched. FixedPostUpdate sends
                        // the correction to the owner and waits for acknowledgement.
                        tf.set_if_neq(tf.with_translation(pushed));
                        stance.prev_pos = Some(pushed);
                        stance.pushback_grace_s = 0.25;
                    }
                }
            }
            (duration_s.max(0.0) * 1000.0).round().min(5_000.0) as u16
        }
        StanceTransitionOutcome::BlockedLowCeiling { .. } | StanceTransitionOutcome::Unchanged => 0,
    };

    if stance.controller.current == PlayerStance::Prone {
        runtime.last_tactical_flags &= !TACTICAL_FLAG_LEAN_MASK;
    }

    stance.last_broadcast_stance = stance.controller.current;
    stance.last_broadcast_crawling = stance.controller.crawling;

    let sync = ServerMessage::PlayerStanceSync(PlayerStanceSyncMsg {
        entity_id: sender_net_id,
        stance: stance.controller.current.wire_tag(),
        transition_ms,
        crawling: stance.controller.crawling,
    });
    broadcast_within_range(
        packets,
        foot_pos,
        STANCE_BROADCAST_RANGE_M,
        peer_positions,
        &sync,
    );
}

#[allow(clippy::too_many_arguments)]
fn handle_weapon_obstruction_sync(
    sender_entity: Entity,
    sender_net_id: u32,
    req: WeaponObstructionSyncMsg,
    catalog: &WeaponCatalog,
    players: &mut WeaponPacketPlayerQuery<'_, '_>,
    custom_data: &Query<&CustomData>,
    peer_positions: &[(PlayerSession, DVec3)],
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let Ok((_, _, _, tf, _, med, _, _, slots, selected, mut runtime, stance)) =
        players.get_mut(sender_entity)
    else {
        return;
    };
    let held_weapon = slots.and_then(|s| {
        let slot = selected.map_or(0, |sel| sel.0);
        if usize::from(slot) < HOTBAR_SLOTS {
            read_slot_weapon(s, u16::from(slot), custom_data, catalog).map(|(w, _)| w)
        } else {
            None
        }
    });
    let auth_tac_mode = held_weapon
        .as_ref()
        .map_or(0, |w| w.tactical_mode.wire_tag() & 0x07);
    let mut client_bits = req.tactical_flags & TACTICAL_FLAG_CLIENT_MASK;
    if held_weapon.is_none()
        || stance.controller.current == PlayerStance::Prone
        || med.0.life_state != LifeState::Alive
    {
        client_bits &= !TACTICAL_FLAG_LEAN_MASK;
    }
    runtime.last_obstruction_q = req.obstruction_q;
    runtime.last_ads_01_q = req.ads_01_q;
    runtime.last_tactical_flags = auth_tac_mode | client_bits;

    let actor_pos = DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z);
    let vis = ServerMessage::PlayerWeaponVisualSync(build_visual_sync_msg(
        sender_net_id,
        held_weapon.as_ref(),
        &runtime,
    ));
    broadcast_within_range(
        packets,
        actor_pos,
        VISUAL_BROADCAST_RANGE_M,
        peer_positions,
        &vis,
    );
}

/// Idempotently applies `draw_first` (one-time per weapon nonce) or fast `draw` lockout and 3P action.
/// Prevents `SetCarriedItem` vs `0x36 DRAW_START` packet ordering races from downgrading `DRAW_FIRST`
/// or skipping fire lockout. Returns `true` if a new draw transition was triggered.
pub fn apply_weapon_draw_lockout(runtime: &mut PlayerWeaponRuntime, weapon_nonce: u64) -> bool {
    if weapon_nonce != 0
        && runtime.last_drawn_sync_nonce == weapon_nonce
        && runtime.draw_lockout_s > 0.0
    {
        return false;
    }
    runtime.last_drawn_sync_nonce = weapon_nonce;
    let first_draw = weapon_nonce != 0 && runtime.drawn_nonces.insert(weapon_nonce);
    if first_draw {
        runtime.drawn_nonce_order.push_back(weapon_nonce);
        while runtime.drawn_nonces.len() > MAX_DRAWN_NONCES {
            if let Some(oldest) = runtime.drawn_nonce_order.pop_front() {
                runtime.drawn_nonces.remove(&oldest);
            } else if let Some(&evict) = runtime.drawn_nonces.iter().find(|&&n| n != weapon_nonce) {
                runtime.drawn_nonces.remove(&evict);
            } else {
                break;
            }
        }
        runtime.draw_lockout_s = runtime.draw_lockout_s.max(DRAW_FIRST_FIRE_LOCKOUT_S);
        runtime.start_body_action(BODY_ACTION_DRAW_FIRST, 1.30);
    } else {
        runtime.draw_lockout_s = runtime.draw_lockout_s.max(DRAW_FIRE_LOCKOUT_S);
        runtime.start_body_action(BODY_ACTION_DRAW, 0.70);
    }
    true
}

fn scale_draw_timing_for_weapon(
    runtime: &mut PlayerWeaponRuntime,
    weapon_id: &str,
    catalog: &WeaponCatalog,
) {
    if let Some(duration) = draw_s(weapon_id) {
        runtime.active_action_duration_s = duration;
        runtime.draw_lockout_s = duration;
        return;
    }
    let Some(def) = catalog.weapon(weapon_id) else {
        return;
    };
    let mult = def.handling_feel.equip_speed_mult;
    let scale = if mult.is_finite() {
        (1.0 / mult.clamp(0.4, 2.5)).clamp(0.4, 2.5)
    } else {
        1.0
    };
    // Shotguns share a single 0.70 s authored draw clip (no long first-draw bolt rack), so match
    // the client's `draw_ready_s = 0.70 / equip_mult` minus 1 server tick to avoid silent rejects.
    if def.weapon_class == WeaponClass::Shotgun {
        runtime.draw_lockout_s = (DRAW_FIRE_LOCKOUT_S * scale - FIXED_TICK_DT_S).clamp(0.25, 1.15);
    } else if (scale - 1.0).abs() > 1e-4 {
        runtime.draw_lockout_s = (runtime.draw_lockout_s * scale).clamp(0.15, 3.0);
    }
    if (scale - 1.0).abs() > 1e-4
        && matches!(
            runtime.active_action_kind,
            BODY_ACTION_DRAW | BODY_ACTION_DRAW_FIRST
        )
    {
        runtime.active_action_duration_s =
            (runtime.active_action_duration_s * scale).clamp(0.20, 3.2);
    }
}

/// Returns `true` when solid voxel geometry (walls, closed doors) blocks line-of-sight between
/// a melee attacker's chest origin and the victim's torso center.
pub fn is_melee_target_occluded(
    voxel_query: Option<&dyn SmallArmsVoxelQuery>,
    origin: DVec3,
    target_pos: DVec3,
) -> bool {
    let Some(vq) = voxel_query else {
        return false;
    };
    let delta = target_pos - origin;
    let dist = delta.length();
    if !dist.is_finite() || dist <= 0.15 {
        return false;
    }
    raycast_small_arms_voxels(
        vq,
        origin,
        delta / dist,
        (dist - 0.10).max(0.05),
        true,
        None,
    )
    .is_some()
}

fn build_stamina_sync_msg(stamina: &PlayerStaminaState) -> PlayerStaminaSyncMsg {
    let mut flags = 0u8;
    if stamina.leg_exhausted {
        flags |= STAMINA_FLAG_LEG_EXHAUSTED;
    }
    if stamina.arm_exhausted {
        flags |= STAMINA_FLAG_ARM_EXHAUSTED;
    }
    if stamina.creative_exempt {
        flags |= STAMINA_FLAG_CREATIVE_EXEMPT;
    }
    if stamina.is_heavy_exertion() {
        flags |= STAMINA_FLAG_EXERTION_HEAVY;
    }
    PlayerStaminaSyncMsg {
        leg_stamina_q: stamina.leg_stamina_q(),
        arm_stamina_q: stamina.arm_stamina_q(),
        jump_fatigue_q: stamina.jump_fatigue_q(),
        flags,
        jump_cooldown_ms: (stamina.jump_cooldown_s.clamp(0.0, 65.0) * 1000.0).round() as u16,
        roll_cooldown_ms: (stamina.roll_cooldown_s.clamp(0.0, 65.0) * 1000.0).round() as u16,
        landing_slow_ms: (stamina.landing_slow_remaining_s.clamp(0.0, 65.0) * 1000.0).round()
            as u16,
        landing_slow_mult_q: stamina.landing_slow_mult_q(),
        total_weight_kg_q: stamina.total_weight_kg_q(),
    }
}

fn estimate_held_weapon_mass_kg(weapon: Option<&WeaponInstanceState>) -> f32 {
    let Some(w) = weapon else {
        return 0.0;
    };
    let mut kg = 3.4_f32;
    if w.attachments[AttachSlotKind::Optic.index()].is_some() {
        kg += 0.42;
    }
    if w.attachments[AttachSlotKind::Muzzle.index()].is_some() {
        kg += 0.35;
    }
    if w.attachments[AttachSlotKind::Underbarrel.index()].is_some() {
        kg += 0.20;
    }
    if w.attachments[AttachSlotKind::TacticalSide.index()].is_some() {
        kg += 0.24;
    }
    if let Some(ref mag) = w.mag {
        kg += 0.18 + (mag.len() as f32) * 0.012;
    }
    kg
}

fn valid_bipod_contact(
    id: &str,
    tf: &Transform,
    stance: &PlayerStanceServerState,
    query: Option<&dyn SmallArmsVoxelQuery>,
    seated: Option<&BipodState>,
) -> bool {
    !stance.is_rolling()
        && stance.controller.current != PlayerStance::Prone
        && stance.steady_ground_ticks >= 2
        && stance.last_horiz_speed_mps < 0.35
        && query.is_some_and(|q| {
            if let Some(bipod) = seated {
                return bipod.has_support(id, |p| q.is_point_in_solid_collider(DVec3::from_array(p)));
            }
            bipod_supported(
                id,
                tf.translation.to_array(),
                tf.rotation.yaw(),
                tf.rotation.pitch(),
                |p| q.is_point_in_solid_collider(DVec3::from_array(p)),
            )
        })
}

#[allow(clippy::too_many_arguments)]
fn handle_player_movement_event(
    sender_entity: Entity,
    sender_session: PlayerSession,
    sender_net_id: u32,
    req: PlayerMovementEventMsg,
    catalog: &WeaponCatalog,
    voxel_query: Option<&dyn SmallArmsVoxelQuery>,
    players: &mut WeaponPacketPlayerQuery<'_, '_>,
    ragdoll_npcs: &mut Query<(Entity, &mut RagdollNpc)>,
    custom_data: &Query<&CustomData>,
    peer_positions: &[(PlayerSession, DVec3)],
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    med_damage: &mut MessageWriter<PlayerMedicalDamageEvent>,
) {
    let melee_context: Option<(DVec3, DVec3)> = {
        let Ok((_, _, gm, tf, _, med, posture, occ, slots, selected, mut runtime, mut stance)) =
            players.get_mut(sender_entity)
        else {
            return;
        };
        if med.0.life_state != LifeState::Alive || posture.is_immobilized() || occ.is_some() {
            return;
        }
        stance.stamina.creative_exempt = is_invulnerable_gamemode(gm);
        stance.movement_flags = req.movement_flags;
        let actor_pos = DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z);
        let held_weapon = slots.and_then(|s| {
            let slot = selected.map_or(0, |sel| sel.0);
            if usize::from(slot) < HOTBAR_SLOTS {
                read_slot_weapon(s, u16::from(slot), custom_data, catalog)
            } else {
                None
            }
        });
        let strong_painkiller =
            med.0.meta.painkiller_strength >= 0.70 || med.0.meta.adrenaline_s > 0.0;
        let mut should_broadcast = false;
        let mut should_sync_stamina = false;
        let mut jump_effort_intensity_q: u8 = 0;
        let mut reload_canceled = false;
        let mut melee_ray: Option<(DVec3, DVec3)> = None;

        match req.event_kind {
            sector0_protocol::messages::MOVEMENT_EVENT_BIPOD_DEPLOY => {
                if let Some((ref w, nonce)) = held_weapon
                    && nonce == runtime.last_held_weapon_nonce
                    && w.weapon_id == runtime.last_held_weapon_id
                    && runtime.bipod.action == BODY_ACTION_NONE
                    && runtime.draw_lockout_s <= 0.0
                    && runtime.reload.is_none()
                    && runtime.mag_pack.is_none()
                    && valid_bipod_contact(&w.weapon_id, &tf, &stance, voxel_query, None)
                {
                    runtime.bipod =
                        BipodState::deploy(tf.translation.to_array(), tf.rotation.yaw());
                    should_broadcast = true;
                }
            }
            sector0_protocol::messages::MOVEMENT_EVENT_BIPOD_FOLD => {
                should_broadcast = runtime.bipod.fold();
            }
            MOVEMENT_EVENT_JUMP => {
                runtime.bipod.fold();
                let profile = stance.stamina.try_consume_jump();
                stance.steady_ground_ticks = 0;
                should_sync_stamina = true;
                if profile.allowed && profile.effort_tier >= 1 && !stance.stamina.creative_exempt {
                    jump_effort_intensity_q = if profile.effort_tier >= 2 { 225 } else { 155 };
                }
            }
            MOVEMENT_EVENT_ROLL => {
                let legs_broken_unmedicated =
                    med.0.limp_mode == LimpMode::BothLegs && !strong_painkiller;
                if stance.roll_cooldown_s <= 0.0
                    && !legs_broken_unmedicated
                    && stance.stamina.try_consume_roll()
                {
                    stance.rolling_elapsed_s = 0.0;
                    stance.rolling_duration_s = ROLL_DURATION_S;
                    stance.roll_cooldown_s = ROLL_COOLDOWN_S;
                    stance.post_roll_crawl_grace_s = 0.28;
                    stance.controller.crawling = false;
                    stance.controller.crawl_ready_delay_s = 0.0;
                    stance.roll_prone = stance.controller.current == PlayerStance::Prone;
                    stance.roll_heading = std::f32::consts::PI - tf.rotation.yaw().to_radians();
                    stance.roll_dir_x_q = req.roll_dir_x_q;
                    stance.roll_dir_z_q = req.roll_dir_z_q;
                    if runtime.reload.take().is_some() {
                        reload_canceled = true;
                    }
                    should_broadcast = true;
                    should_sync_stamina = true;
                }
            }
            MOVEMENT_EVENT_INSPECT => {
                if let Some((ref w, _)) = held_weapon
                    && runtime.reload.is_none()
                    && runtime.bipod.action == BODY_ACTION_NONE
                {
                    let duration =
                        sector0_protocol::arsenal::inspect_s(&w.weapon_id).unwrap_or(2.40);
                    runtime.start_body_action(BODY_ACTION_INSPECT, duration);
                    should_broadcast = true;
                }
            }
            MOVEMENT_EVENT_MELEE_BASH => {
                if held_weapon.is_some()
                    && runtime.melee_cooldown_s <= 0.0
                    && !stance.is_rolling()
                    && stance.controller.current != PlayerStance::Prone
                    && runtime.reload.is_none()
                    && runtime.draw_lockout_s <= 0.0
                    && stance.stamina.try_consume_melee_bash()
                {
                    runtime.melee_cooldown_s = MELEE_BASH_COOLDOWN_S;
                    if runtime.reload.take().is_some() {
                        reload_canceled = true;
                    }
                    runtime.start_body_action(BODY_ACTION_MELEE_BASH, MELEE_BASH_COOLDOWN_S);
                    should_broadcast = true;
                    should_sync_stamina = true;
                    let s0_yaw = s0_yaw_from_mc_yaw_deg(tf.rotation.yaw());
                    let (sin_y, cos_y) = f64::from(s0_yaw).sin_cos();
                    let (sin_p, cos_p) =
                        f64::from(tf.rotation.pitch().to_radians()).sin_cos();
                    let look_dir = DVec3::new(-sin_y * cos_p, -sin_p, -cos_y * cos_p)
                        .normalize_or(DVec3::NEG_Z);
                    melee_ray = Some((
                        DVec3::new(
                            actor_pos.x,
                            actor_pos.y
                                + f64::from(stance.controller.current_eye_height_m()) * 0.85,
                            actor_pos.z,
                        ),
                        look_dir,
                    ));
                }
            }
            MOVEMENT_EVENT_HOLSTER_START => {
                runtime.bipod = BipodState::default();
                if runtime.reload.take().is_some() {
                    reload_canceled = true;
                }
                runtime.last_drawn_sync_nonce = 0;
                let holster_s = held_weapon
                    .as_ref()
                    .and_then(|(w, _)| catalog.weapon(&w.weapon_id))
                    .map_or(0.38, |def| {
                        (0.38 / def.handling_feel.equip_speed_mult.clamp(0.4, 2.5))
                            .clamp(0.18, 0.95)
                    });
                let duration = held_weapon
                    .as_ref()
                    .and_then(|(w, _)| sector0_protocol::arsenal::stow_s(&w.weapon_id))
                    .unwrap_or(holster_s);
                runtime.start_body_action(BODY_ACTION_HOLSTER, duration);
                should_broadcast = true;
            }
            MOVEMENT_EVENT_DRAW_START => {
                if let Some((ref w, wn)) = held_weapon {
                    // Ignore early DRAW_START that arrived before SetCarriedItem still pointing at the old weapon.
                    let is_switched_or_holstered = wn != runtime.last_held_weapon_nonce
                        || runtime.active_action_kind == BODY_ACTION_HOLSTER
                        || runtime.last_drawn_sync_nonce == 0;
                    if is_switched_or_holstered && apply_weapon_draw_lockout(&mut runtime, wn) {
                        scale_draw_timing_for_weapon(&mut runtime, &w.weapon_id, catalog);
                        should_broadcast = true;
                    }
                }
            }
            MOVEMENT_EVENT_MANTLE_1B | MOVEMENT_EVENT_VAULT_1B | MOVEMENT_EVENT_CLIMB_2B => {
                if let Some(pk_kind) =
                    crate::parkour::ParkourMoveKind::from_movement_event(req.event_kind)
                    && (req.event_kind != MOVEMENT_EVENT_CLIMB_2B || held_weapon.is_none())
                    && !stance.is_rolling()
                    && stance.controller.current != PlayerStance::Prone
                {
                    let dir_x = f64::from(req.roll_dir_x_q) / 127.0;
                    let dir_z = f64::from(req.roll_dir_z_q) / 127.0;
                    let platform = voxel_query.and_then(|vq| {
                        crate::parkour::validate_parkour_request(
                            pk_kind,
                            actor_pos.x,
                            actor_pos.y,
                            actor_pos.z,
                            dir_x,
                            dir_z,
                            vq,
                        )
                    });
                    let geometry_ok = voxel_query.is_none() || platform.is_some();
                    let (leg_cost, arm_cost) = pk_kind.stamina_costs();
                    if geometry_ok && stance.stamina.try_consume_parkour(leg_cost, arm_cost) {
                        if runtime.reload.take().is_some() {
                            reload_canceled = true;
                        }
                        let gear_kg = f32::from(stance.stamina.total_weight_kg_q()) / 100.0;
                        runtime.start_body_action(
                            pk_kind.body_action_kind(),
                            pk_kind.duration_with_gear_kg(gear_kg),
                        );
                        // Retain the actual contact for later observers even
                        // once the player's feet have passed the block face.
                        runtime.parkour_support = platform.map(|v| {
                            let [x, _, z] = v.block;
                            let f = DVec3::new(dir_x, 0., dir_z).normalize_or_zero();
                            let at = sector0_medical::body_pose::footwork::palm_center(
                                actor_pos,
                                f,
                                x,
                                v.ledge_top_y,
                                z,
                            );
                            (at, (-f.x).atan2(-f.z) as f32)
                        });
                        should_broadcast = true;
                        should_sync_stamina = true;
                    }
                }
            }
            MOVEMENT_EVENT_PUNCH_AIR
                if held_weapon.is_none()
                    && !stance.is_rolling()
                    && !(BODY_ACTION_MANTLE_1B..=BODY_ACTION_CLIMB_2B)
                        .contains(&runtime.active_action_kind) =>
            {
                let kind = if req.roll_dir_x_q < 0 {
                    BODY_ACTION_PUNCH_AIR_L
                } else {
                    BODY_ACTION_PUNCH_AIR_R
                };
                runtime.start_body_action(kind, 0.34);
                should_broadcast = true;
            }
            MOVEMENT_EVENT_PUNCH_HIT
                if held_weapon.is_none()
                    && !stance.is_rolling()
                    && !(BODY_ACTION_MANTLE_1B..=BODY_ACTION_CLIMB_2B)
                        .contains(&runtime.active_action_kind) =>
            {
                runtime.start_body_action(BODY_ACTION_PUNCH_HIT, 0.42);
                should_broadcast = true;
            }
            MOVEMENT_EVENT_MINE_BLOCK
                if held_weapon.is_none()
                    && !stance.is_rolling()
                    && !(BODY_ACTION_MANTLE_1B..=BODY_ACTION_CLIMB_2B)
                        .contains(&runtime.active_action_kind) =>
            {
                runtime.start_body_action(BODY_ACTION_MINE_BLOCK, 0.36);
                should_broadcast = true;
            }
            MOVEMENT_EVENT_GRENADE_PIN => {
                runtime.start_body_action(BODY_ACTION_GRENADE_PIN, 0.40);
                should_broadcast = true;
            }
            MOVEMENT_EVENT_GRENADE_COOK => {
                let kind = if req.roll_dir_x_q != 0 {
                    BODY_ACTION_GRENADE_WINDUP_UNDERHAND
                } else {
                    BODY_ACTION_GRENADE_COOK
                };
                if matches!(
                    runtime.active_action_kind,
                    BODY_ACTION_GRENADE_COOK | BODY_ACTION_GRENADE_WINDUP_UNDERHAND
                ) {
                    // Preserve active fuse duration (e.g. 3.80 s F-1) while toggling live Shift overhand/underhand!
                    runtime.active_action_kind = kind;
                } else {
                    runtime.start_body_action(kind, 4.20);
                }
                should_broadcast = true;
            }
            MOVEMENT_EVENT_GRENADE_CANCEL => {
                if matches!(
                    runtime.active_action_kind,
                    BODY_ACTION_GRENADE_PIN
                        | BODY_ACTION_GRENADE_COOK
                        | BODY_ACTION_GRENADE_WINDUP_UNDERHAND
                ) {
                    runtime.active_action_kind = BODY_ACTION_NONE;
                    runtime.active_action_elapsed_s = 0.0;
                    runtime.active_action_duration_s = 0.0;
                    should_broadcast = true;
                }
            }
            _ => {}
        }

        if should_sync_stamina {
            let sync = build_stamina_sync_msg(&stance.stamina);
            stance.last_stamina_sync = Some(sync);
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::PlayerStaminaSync(sync),
            );
        }
        if jump_effort_intensity_q > 0 {
            let vocal = ServerMessage::PlayerVocalEvent(PlayerVocalEventMsg {
                entity_id: sender_net_id,
                vocal_kind: VOCAL_JUMP_EFFORT,
                intensity_q: jump_effort_intensity_q,
                pos: [actor_pos.x, actor_pos.y + 1.50, actor_pos.z],
            });
            broadcast_within_range(packets, actor_pos, 18.0, peer_positions, &vocal);
        }

        if reload_canceled && let Some((ref w, _)) = held_weapon {
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                    w,
                    &runtime,
                    REJECT_NONE,
                )),
            );
        }

        if should_broadcast {
            let sync = build_body_anim_sync_msg(sender_net_id, med, &runtime, &stance);
            runtime.last_body_sync_flags = sync.locomotion_flags;
            runtime.last_body_sync_action = sync.action_kind;
            broadcast_within_range(
                packets,
                actor_pos,
                VISUAL_BROADCAST_RANGE_M,
                peer_positions,
                &ServerMessage::PlayerBodyAnimSync(sync),
            );
        }
        melee_ray
    };

    // Resolve melee bash hit against nearest unobstructed Player or RagdollNpc inside 3D/horizontal cone.
    if let Some((origin, fwd)) = melee_context {
        let fwd_h = DVec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
        let mut best_player: Option<(Entity, PlayerSession, u32, DVec3, f64, bool)> = None;
        for (ent, owner, _, tf, _, med, _, occ, _, _, _, target_stance) in players.iter() {
            if ent == sender_entity || occ.is_some() || med.0.life_state == LifeState::Dead {
                continue;
            }
            let target_h = match target_stance.controller.current {
                PlayerStance::Prone => 0.38,
                PlayerStance::Crouching => 0.82,
                PlayerStance::Standing => 1.15,
            };
            let target_pos =
                DVec3::new(tf.translation.x, tf.translation.y + target_h, tf.translation.z);
            let delta = target_pos - origin;
            let dist = delta.length();
            if dist <= 1e-4 || dist > MELEE_BASH_RANGE_M {
                continue;
            }
            let dir_3d = delta / dist;
            let horiz = DVec3::new(delta.x, 0.0, delta.z);
            let hlen = horiz.length();
            let in_3d = dir_3d.dot(fwd) >= MELEE_BASH_HALF_CONE_COS;
            let in_horiz = hlen <= 0.35 || (horiz / hlen).dot(fwd_h) >= MELEE_BASH_HALF_CONE_COS;
            if !in_3d && !in_horiz {
                continue;
            }
            if is_melee_target_occluded(voxel_query, origin, target_pos) {
                continue;
            }
            if best_player.as_ref().is_none_or(|b| dist < b.4) {
                let will_down = matches!(med.0.life_state, LifeState::Downed { .. })
                    || med.0.zone(BodyZone::Thorax).hp <= MELEE_BASH_DAMAGE_HP;
                best_player = Some((
                    ent,
                    owner.0,
                    player_network_id(owner.0) as u32,
                    dir_3d,
                    dist,
                    will_down,
                ));
            }
        }

        let mut best_npc: Option<(Entity, DVec3, f64)> = None;
        for (npc_ent, npc) in ragdoll_npcs.iter() {
            if npc.medical.life_state == LifeState::Dead {
                continue;
            }
            let target_h = if npc.posture == NpcPosture::KnockedDown {
                0.38
            } else if (npc.ai_flags & NPC_AI_FLAG_CROUCHING) != 0 {
                0.80
            } else {
                1.10
            };
            let target_pos = DVec3::new(npc.pos.x, npc.pos.y + target_h, npc.pos.z);
            let delta = target_pos - origin;
            let dist = delta.length();
            if dist <= 1e-4 || dist > MELEE_BASH_RANGE_M {
                continue;
            }
            let dir_3d = delta / dist;
            let horiz = DVec3::new(delta.x, 0.0, delta.z);
            let hlen = horiz.length();
            let in_3d = dir_3d.dot(fwd) >= MELEE_BASH_HALF_CONE_COS;
            let in_horiz = hlen <= 0.35 || (horiz / hlen).dot(fwd_h) >= MELEE_BASH_HALF_CONE_COS;
            if !in_3d && !in_horiz {
                continue;
            }
            if is_melee_target_occluded(voxel_query, origin, target_pos) {
                continue;
            }
            if best_npc.as_ref().is_none_or(|b| dist < b.2) {
                best_npc = Some((npc_ent, dir_3d, dist));
            }
        }

        let hit_player_first = match (&best_player, &best_npc) {
            (Some(p), Some(n)) => p.4 <= n.2,
            (Some(_), None) => true,
            _ => false,
        };

        if hit_player_first {
            if let Some((victim_ent, victim_session, victim_net_id, dir, _, will_down)) =
                best_player
            {
                let imp = (dir.as_vec3() * 3.2 + Vec3::Y * 0.4).to_array();
                med_damage.write(PlayerMedicalDamageEvent {
                    player: victim_ent,
                    hit: AnatomicalHit::default_for(BodyZone::Thorax),
                    damage: MELEE_BASH_DAMAGE_HP,
                    cause: DamageCause::BluntImpact,
                    caliber_mm: 0.0,
                    overpressure_kpa: 0.0,
                    blast_dist_m: 100.0,
                    impulse: imp,
                    ballistic_wound: None,
                    shrapnel_rng_unit: None,
                });
                send_sector0_to_player(
                    packets,
                    victim_session,
                    &ServerMessage::PlayerCombatFlinch(PlayerCombatFlinchMsg {
                        attacker_id: sender_net_id,
                        dir: dir.as_vec3().to_array(),
                        strength_01: 0.85,
                        cancel_ads: true,
                    }),
                );
                send_sector0_to_player(
                    packets,
                    sender_session,
                    &ServerMessage::WeaponHitFeedback(WeaponHitFeedbackMsg {
                        target_entity_id: victim_net_id,
                        body_zone: BodyZone::Thorax.wire_index(),
                        penetrated_armor: false,
                        target_downed: will_down,
                    }),
                );
            }
        } else if let Some((npc_ent, dir, _)) = best_npc
            && let Ok((_, mut npc)) = ragdoll_npcs.get_mut(npc_ent)
        {
            let outcome = apply_anatomical_damage(
                &mut npc.medical,
                AnatomicalHit::default_for(BodyZone::Thorax),
                MELEE_BASH_DAMAGE_HP,
                DamageCause::BluntImpact,
                0.0,
                0.0,
                100.0,
                0.5,
            );
            let horiz = Vec3::new(dir.x as f32, 0.0, dir.z as f32).normalize_or_zero();
            let imp = horiz * 4.4 + Vec3::Y * 0.55;
            npc.impulse = imp;
            npc.vel = (npc.vel + imp).clamp_length_max(5.0);
            npc.notify_incoming_fire(origin);
            npc.ai.hurt_recently_s = 5.5;
            if outcome.life_state != LifeState::Alive {
                npc.lean_dir_rad = angle_of_xz(horiz);
            }
            npc.sync_posture_from_medical();
            npc.bump_event();
            send_sector0_to_player(
                packets,
                sender_session,
                &ServerMessage::WeaponHitFeedback(WeaponHitFeedbackMsg {
                    target_entity_id: npc.npc_id,
                    body_zone: BodyZone::Thorax.wire_index(),
                    penetrated_armor: false,
                    target_downed: outcome.life_state != LifeState::Alive,
                }),
            );
            broadcast_within_range(
                packets,
                npc.pos,
                38.0,
                &peer_positions,
                &ServerMessage::PlayerVocalEvent(PlayerVocalEventMsg {
                    entity_id: npc.npc_id | 0x8000_0000,
                    vocal_kind: if outcome.life_state == LifeState::Dead {
                        sector0_protocol::messages::VOCAL_COMBAT_DEATH
                    } else {
                        sector0_protocol::messages::VOCAL_PAIN_SHARP_HIT
                    },
                    pos: [npc.pos.x, npc.pos.y + 1.5, npc.pos.z],
                    intensity_q: 235,
                }),
            );
        }
    }
}

type ProneMovementQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Transform,
        Option<&'static TeleportState>,
        &'static PlayerMedical,
        &'static PlayerPostureState,
        Option<&'static VehicleOccupant>,
        &'static mut PlayerStanceServerState,
    ),
    With<Player>,
>;

/// Advances stance transition / dive-lockout / crawl timers and prevents prone rear legs (`0.95 m`)
/// from poking through solid walls behind the player.
fn step_prone_movement_and_pushback(
    dimension: Option<Single<Entity, With<Dimension>>>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    tick_broken: Option<Res<TickBrokenBlocks>>,
    mut players: ProneMovementQuery<'_, '_>,
) {
    let view = dimension.as_deref().and_then(|dim| world.get(*dim));
    let voxel_query = match (view.as_ref(), blocks.as_deref()) {
        (Some(dim_view), Some(blocks_ref)) => Some(McrsSmallArmsVoxelQuery {
            view: dim_view,
            blocks: blocks_ref,
            tick_broken: tick_broken.as_deref().map(|tb| &tb.0),
        }),
        _ => None,
    };

    for (mut tf, tp_state, med, posture, occ, mut stance) in &mut players {
        if occ.is_some() || med.0.life_state != LifeState::Alive || posture.is_immobilized() {
            if stance.controller.current != PlayerStance::Standing {
                stance.controller.current = PlayerStance::Standing;
                stance.controller.crawling = false;
            }
            stance.prev_pos = Some(tf.translation);
            continue;
        }

        let (horiz_speed_mps, vert_speed_mps) = stance.prev_pos.map_or((0.0, 0.0), |prev| {
            let dx = tf.translation.x - prev.x;
            let dy = tf.translation.y - prev.y;
            let dz = tf.translation.z - prev.z;
            (
                ((dx * dx + dz * dz).sqrt() / f64::from(FIXED_TICK_DT_S)) as f32,
                (dy / f64::from(FIXED_TICK_DT_S)) as f32,
            )
        });
        stance.last_horiz_speed_mps = horiz_speed_mps;
        stance.last_vert_speed_mps = vert_speed_mps;
        if vert_speed_mps.abs() < 0.12 {
            stance.steady_ground_ticks = stance.steady_ground_ticks.saturating_add(1);
        } else {
            stance.steady_ground_ticks = 0;
        }
        stance.pushback_grace_s = (stance.pushback_grace_s - FIXED_TICK_DT_S).max(0.0);
        let crawl_speed_mps = if stance.is_rolling()
            || stance.post_roll_crawl_grace_s > 0.0
            || stance.pushback_grace_s > 0.0
        {
            stance.controller.crawling = false;
            stance.controller.crawl_ready_delay_s = 0.0;
            0.0
        } else {
            horiz_speed_mps
        };
        stance.controller.step(FIXED_TICK_DT_S, crawl_speed_mps);

        if stance.controller.current == PlayerStance::Prone
            && let Some(q) = voxel_query.as_ref()
        {
            let foot_pos = DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z);
            let s0_yaw = s0_yaw_from_mc_yaw_deg(tf.rotation.yaw());
            let rear_clear = measure_rear_wall_clearance_m(q, foot_pos, s0_yaw);
            let front_clear = measure_front_wall_clearance_m(q, foot_pos, s0_yaw);
            let adj = compute_prone_wall_adjustment(rear_clear, front_clear);
            let [dx, dz] = compute_prone_wall_push_xz(s0_yaw, adj.push_forward_m);
            if dx.abs() > 1e-3 || dz.abs() > 1e-3 {
                let pushed = BevyDVec3::new(
                    tf.translation.x + dx,
                    tf.translation.y,
                    tf.translation.z + dz,
                );
                let dest_voxel = [
                    pushed.x.floor() as i32,
                    (pushed.y + 0.25).floor() as i32,
                    pushed.z.floor() as i32,
                ];
                if !q.is_solid_collider(dest_voxel)
                    && tp_state.is_none_or(|tp| tp.pending().is_none())
                {
                    // Leave synced_transform untouched. FixedPostUpdate sends
                    // the correction to the owner and waits for acknowledgement.
                    tf.set_if_neq(tf.with_translation(pushed));
                    stance.pushback_grace_s = 0.25;
                }
            }
        }
        stance.prev_pos = Some(tf.translation);
    }
}

type StancePoseQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static PlayerStanceServerState,
        &'static PlayerMedical,
        &'static PlayerPostureState,
        Option<&'static PlayerGameMode>,
        Option<&'static VehicleOccupant>,
        &'static mut Pose,
    ),
    With<Player>,
>;

/// Applies `Pose::Swimming` (0.6-block prone hitbox), `Pose::Crouching`, or `Pose::Standing`
/// via `mcrs_minecraft_pose::Pose` without forking `mcrs`.
pub(crate) fn apply_weapon_stance_pose(mut players: StancePoseQuery<'_, '_>) {
    for (stance, med, posture, gm, occ, mut pose) in &mut players {
        if occ.is_some() {
            continue;
        }
        if !is_invulnerable_gamemode(gm)
            && (med.0.life_state != LifeState::Alive || posture.is_immobilized())
        {
            continue;
        }
        match stance.controller.current {
            PlayerStance::Prone => {
                pose.set_if_neq(Pose::Swimming);
            }
            PlayerStance::Crouching => {
                pose.set_if_neq(Pose::Crouching);
            }
            PlayerStance::Standing => {
                if *pose == Pose::Swimming {
                    pose.set_if_neq(Pose::Standing);
                }
            }
        }
    }
}

/// Steps per-player barrel heat cooling, reload completion, mag-pack anti-dupe watchdog,
/// hotbar weapon switch sync, and crawl state broadcasts at 20 Hz.
#[allow(clippy::too_many_arguments)]
pub(crate) fn tick_weapon_runtimes(
    registry: Res<WeaponServerRegistry>,
    mut clock: ResMut<WeaponSimClock>,
    mut players: WeaponPacketPlayerQuery<'_, '_>,
    inv: WeaponInventoryParams<'_, '_>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    clock.now_ms = clock.now_ms.saturating_add(FIXED_TICK_DT_MS);
    clock.tick = clock.tick.wrapping_add(1);
    let catalog = registry.catalog();
    let vanilla_present = inv.vanilla_requests.is_some();
    let fallback_src = inv.fallback_source.as_deref().map(|s| s.0);
    let peer_positions: Vec<(PlayerSession, DVec3)> = players
        .iter()
        .map(|(_, o, _, tf, _, _, _, _, _, _, _, _)| {
            (
                o.0,
                DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z),
            )
        })
        .collect();

    for (entity, owner, gm, tf, _, med, posture, occ, slots, selected, mut runtime, mut stance) in
        &mut players
    {
        let net_id = player_network_id(owner.0) as u32;
        let actor_pos = DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z);
        let able =
            med.0.life_state == LifeState::Alive && !posture.is_immobilized() && occ.is_none();

        // 1) Passive barrel heat cooling & Block 2 draw/melee/action/roll timers.
        if runtime.heat_01 > 0.0 {
            runtime.heat_01 = cool_barrel_heat(runtime.heat_01, FIXED_TICK_DT_S, false, false);
        }
        runtime.draw_lockout_s = (runtime.draw_lockout_s - FIXED_TICK_DT_S).max(0.0);
        runtime.melee_cooldown_s = (runtime.melee_cooldown_s - FIXED_TICK_DT_S).max(0.0);
        if runtime.active_action_kind != BODY_ACTION_NONE {
            runtime.active_action_elapsed_s += FIXED_TICK_DT_S;
            if runtime.active_action_elapsed_s >= runtime.active_action_duration_s {
                runtime.active_action_kind = BODY_ACTION_NONE;
                runtime.active_action_elapsed_s = 0.0;
                runtime.active_action_duration_s = 0.0;
                runtime.throw_underhand = false;
            }
        }
        stance.roll_cooldown_s = (stance.roll_cooldown_s - FIXED_TICK_DT_S).max(0.0);
        if stance.is_rolling() {
            stance.rolling_elapsed_s += FIXED_TICK_DT_S;
            if stance.rolling_elapsed_s >= stance.rolling_duration_s {
                stance.rolling_elapsed_s = 0.0;
                stance.rolling_duration_s = 0.0;
                stance.roll_prone = false;
                stance.post_roll_crawl_grace_s = 0.28;
            }
        } else if stance.post_roll_crawl_grace_s > 0.0 {
            stance.post_roll_crawl_grace_s =
                (stance.post_roll_crawl_grace_s - FIXED_TICK_DT_S).max(0.0);
        }
        if !able {
            stance.movement_flags = 0;
            stance.tac_sprint_elapsed_s = 0.0;
        }
        if (stance.movement_flags & MOVEMENT_FLAG_TAC_SPRINTING) != 0 {
            stance.tac_sprint_elapsed_s =
                (stance.tac_sprint_elapsed_s + FIXED_TICK_DT_S).min(TAC_SPRINT_MAX_DURATION_S);
        } else {
            stance.tac_sprint_elapsed_s =
                (stance.tac_sprint_elapsed_s - FIXED_TICK_DT_S * 1.5).max(0.0);
        }

        // 2) Mag-pack anti-dupe watchdog: close immediately on death/downed/vehicle/slot tamper.
        if let Some(sess) = runtime.mag_pack {
            let valid = able
                && slots.is_some_and(|s| {
                    let mag_ok = s
                        .get(usize::from(sess.mag_slot))
                        .and_then(|ent| inv.custom_data.get(ent).ok())
                        .is_some_and(|cd| read_item_nonce(cd) == sess.mag_nonce);
                    let box_ok = sess.box_slot == u8::MAX
                        || s.get(usize::from(sess.box_slot))
                            .and_then(|ent| inv.custom_data.get(ent).ok())
                            .is_some_and(|cd| read_item_nonce(cd) == sess.box_nonce);
                    mag_ok && box_ok
                });
            if !valid {
                runtime.mag_pack = None;
                send_mag_pack_closed(
                    &mut packets,
                    owner.0,
                    sess.mag_slot,
                    sess.box_slot,
                    PACK_REJECT_SLOT_TAMPERED,
                );
            }
        }

        // 3) Advance pending reload timer & commit swap / confirmed cyclic shell cleanly.
        if let Some(mut rel) = runtime.reload {
            let held_slot = selected.map_or(0, |s| s.0);
            let is_creative = matches!(gm, Some(PlayerGameMode(GameMode::Creative)));
            let w_ok = able
                && held_slot == rel.weapon_slot
                && slots.is_some_and(|s| {
                    read_slot_weapon(s, u16::from(rel.weapon_slot), &inv.custom_data, catalog)
                        .is_some_and(|(_, wn)| {
                            wn == rel.weapon_nonce
                                || (wn == 0 && rel.weapon_nonce == runtime.active_weapon_nonce)
                        })
                });
            match rel.mode {
                PendingReloadMode::Magazine {
                    mag_slot,
                    mag_nonce,
                    dry,
                } => {
                    let m_ok = slots.is_some_and(|s| {
                        if rel.creative_infinite {
                            is_creative
                        } else {
                            read_slot_magazine(s, u16::from(mag_slot), &inv.custom_data, catalog)
                                .is_some_and(|(m, mn)| mn == mag_nonce && !m.is_empty())
                        }
                    });
                    if !(w_ok && m_ok) {
                        runtime.reload = None;
                        if let Some(s) = slots
                            && let Some((w, _)) =
                                read_slot_weapon(s, u16::from(held_slot), &inv.custom_data, catalog)
                        {
                            send_sector0_to_player(
                                &mut packets,
                                owner.0,
                                &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                                    &w,
                                    &runtime,
                                    REJECT_NONE,
                                )),
                            );
                        }
                    } else {
                        rel.remaining_s -= FIXED_TICK_DT_S;
                        if rel.remaining_s <= 0.0 {
                            runtime.reload = None;
                            if let (Some(s), Some(table_ref)) = (slots, inv.table.as_deref())
                                && let Some((mut weapon, w_nonce)) = read_slot_weapon(
                                    s,
                                    u16::from(rel.weapon_slot),
                                    &inv.custom_data,
                                    catalog,
                                )
                                && let Some(weapon_def) = catalog.weapon(&weapon.weapon_id)
                            {
                                let next_mag = if rel.creative_infinite {
                                    let mag_id = weapon
                                        .mag
                                        .as_ref()
                                        .map(|m| m.mag_id.clone())
                                        .or_else(|| weapon_def.default_attachments.mag.clone())
                                        .unwrap_or_else(|| "mag_ak12_30".to_owned());
                                    let cap = catalog.attachment(&mag_id).map_or(30u8, |a| {
                                        a.capacity.clamp(1, MAX_MAG_CAPACITY as u8)
                                    });
                                    let ammo_id = weapon_default_ammo_id(&weapon, weapon_def, catalog);
                                    Some(MagazineStack::new_filled(mag_id, cap, ammo_id))
                                } else {
                                    read_slot_magazine(
                                        s,
                                        u16::from(mag_slot),
                                        &inv.custom_data,
                                        catalog,
                                    )
                                    .map(|(m, _)| m)
                                };
                                if let Some(new_mag) = next_mag {
                                    let old_mag = weapon.apply_reload(
                                        new_mag,
                                        dry,
                                        weapon_def.has_bolt_hold_open,
                                    );
                                    if let Some(w_stack) = build_weapon_stack_catalog(
                                        &weapon,
                                        w_nonce,
                                        catalog,
                                        table_ref,
                                    ) {
                                        let _ = replace_slot_stack(
                                            entity,
                                            u16::from(rel.weapon_slot),
                                            Some((w_stack, 1)),
                                            gm,
                                            true,
                                            vanilla_present,
                                            fallback_src,
                                            &mut commands,
                                        );
                                        if !rel.creative_infinite {
                                            let old_mag_replacement = old_mag.and_then(|m| {
                                                build_magazine_stack_catalog(
                                                    &m,
                                                    next_item_nonce(),
                                                    catalog,
                                                    table_ref,
                                                )
                                                .map(|st| (st, 1))
                                            });
                                            let _ = replace_slot_stack(
                                                entity,
                                                u16::from(mag_slot),
                                                old_mag_replacement,
                                                gm,
                                                true,
                                                vanilla_present,
                                                fallback_src,
                                                &mut commands,
                                            );
                                        }
                                    }
                                    send_sector0_to_player(
                                        &mut packets,
                                        owner.0,
                                        &ServerMessage::WeaponStateSync(
                                            build_weapon_state_sync_msg(
                                                &weapon,
                                                &runtime,
                                                REJECT_NONE,
                                            ),
                                        ),
                                    );
                                    let vis = ServerMessage::PlayerWeaponVisualSync(
                                        build_visual_sync_msg(net_id, Some(&weapon), &runtime),
                                    );
                                    broadcast_within_range(
                                        &mut packets,
                                        actor_pos,
                                        VISUAL_BROADCAST_RANGE_M,
                                        &peer_positions,
                                        &vis,
                                    );
                                    runtime.last_visual_broadcast_tick = clock.tick;
                                }
                            }
                        } else {
                            runtime.reload = Some(rel);
                        }
                    }
                }
                PendingReloadMode::Cyclic {
                    stage,
                    mut box_slot,
                    mut box_nonce,
                    speed_scale,
                    cancel_requested,
                } => {
                    if !w_ok || (rel.creative_infinite && !is_creative) {
                        runtime.reload = None;
                        if matches!(
                            runtime.active_action_kind,
                            BODY_ACTION_RELOAD_START
                                | BODY_ACTION_RELOAD_EMPTY_START
                                | BODY_ACTION_RELOAD_LOOP
                                | BODY_ACTION_RELOAD_END
                                | BODY_ACTION_RELOAD_CANCEL
                        ) {
                            runtime.active_action_kind = BODY_ACTION_NONE;
                            runtime.active_action_elapsed_s = 0.0;
                            runtime.active_action_duration_s = 0.0;
                        }
                        if let Some(s) = slots
                            && let Some((w, _)) =
                                read_slot_weapon(s, u16::from(held_slot), &inv.custom_data, catalog)
                        {
                            send_sector0_to_player(
                                &mut packets,
                                owner.0,
                                &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                                    &w,
                                    &runtime,
                                    REJECT_NONE,
                                )),
                            );
                        }
                    } else {
                        rel.remaining_s -= FIXED_TICK_DT_S;
                        if rel.remaining_s > 0.0 {
                            runtime.reload = Some(rel);
                        } else if let (Some(s), Some(table_ref)) = (slots, inv.table.as_deref())
                            && let Some((mut weapon, w_nonce)) = read_slot_weapon(
                                s,
                                u16::from(rel.weapon_slot),
                                &inv.custom_data,
                                catalog,
                            )
                            && let Some(weapon_def) = catalog.weapon(&weapon.weapon_id)
                        {
                            ensure_internal_tube(&mut weapon, weapon_def, catalog);
                            let rp = weapon_def.reload_profile;
                            let mut weapon_dirty = false;
                            let next_stage_opt: Option<(CyclicReloadStage, f32)> = match stage {
                                CyclicReloadStage::End { .. }
                                | CyclicReloadStage::Cancel { .. } => {
                                    // If tube-first empty reload finished with chamber still empty, rack top shell now.
                                    if matches!(stage, CyclicReloadStage::End { .. })
                                        && weapon.chamber_ammo.is_none()
                                        && let Some(ref mut mag) = weapon.mag
                                        && let Some(top) = mag.pop_round()
                                    {
                                        weapon.chamber_ammo = Some(top);
                                        weapon.bolt_locked_open = false;
                                        weapon_dirty = true;
                                    }
                                    None
                                }
                                CyclicReloadStage::EmptyStart => {
                                    if rp.empty_start_loads_chamber && weapon.chamber_ammo.is_none() {
                                        if let Some((ammo_id, used_box)) = consume_one_cyclic_shell(
                                            rel.creative_infinite,
                                            &weapon,
                                            weapon_def,
                                            s,
                                            rel.weapon_slot,
                                            &mut box_slot,
                                            &mut box_nonce,
                                            0,
                                            &inv.custom_data,
                                            catalog,
                                        ) {
                                            weapon.chamber_ammo = Some(ammo_id);
                                            weapon.bolt_locked_open = false;
                                            weapon_dirty = true;
                                            if let Some((b_slot, b_id, b_stack, b_nonce)) = used_box {
                                                let replacement = (b_stack.count > 0)
                                                    .then(|| {
                                                        build_ammo_box_stack_catalog(
                                                            &b_id,
                                                            b_stack,
                                                            b_nonce,
                                                            catalog,
                                                            table_ref,
                                                        )
                                                        .map(|st| (st, 1))
                                                    })
                                                    .flatten();
                                                let _ = replace_slot_stack(
                                                    entity,
                                                    u16::from(b_slot),
                                                    replacement,
                                                    gm,
                                                    true,
                                                    vanilla_present,
                                                    fallback_src,
                                                    &mut commands,
                                                );
                                            }
                                        }
                                    }
                                    let tube_has_space =
                                        weapon.mag.as_ref().is_some_and(|m| !m.is_full());
                                    let has_more_shells = rel.creative_infinite
                                        || has_remaining_cyclic_shell(
                                            s,
                                            rel.weapon_slot,
                                            box_slot,
                                            &weapon_def.caliber,
                                            &inv.custom_data,
                                            catalog,
                                            usize::from(weapon_dirty),
                                        );
                                    if cancel_requested {
                                        Some((
                                            CyclicReloadStage::Cancel { cycle_index: 0 },
                                            (rp.cancel_s * speed_scale).clamp(0.05, 2.0),
                                        ))
                                    } else if tube_has_space && has_more_shells {
                                        Some((
                                            CyclicReloadStage::Loop { cycle_index: 0 },
                                            (rp.loop_s * speed_scale).clamp(0.08, 4.0),
                                        ))
                                    } else {
                                        Some((
                                            CyclicReloadStage::End { cycle_index: 0 },
                                            (rp.end_s * speed_scale).clamp(0.05, 4.0),
                                        ))
                                    }
                                }
                                CyclicReloadStage::Start => {
                                    let tube_has_space =
                                        weapon.mag.as_ref().is_some_and(|m| !m.is_full());
                                    let has_more_shells = rel.creative_infinite
                                        || find_compatible_shell_box(
                                            s,
                                            rel.weapon_slot,
                                            i8::try_from(box_slot).unwrap_or(-1),
                                            &weapon_def.caliber,
                                            &inv.custom_data,
                                            catalog,
                                        )
                                        .is_some();
                                    if cancel_requested {
                                        Some((
                                            CyclicReloadStage::Cancel { cycle_index: 0 },
                                            (rp.cancel_s * speed_scale).clamp(0.05, 2.0),
                                        ))
                                    } else if tube_has_space && has_more_shells {
                                        Some((
                                            CyclicReloadStage::Loop { cycle_index: 0 },
                                            (rp.loop_s * speed_scale).clamp(0.08, 4.0),
                                        ))
                                    } else {
                                        Some((
                                            CyclicReloadStage::End { cycle_index: 0 },
                                            (rp.end_s * speed_scale).clamp(0.05, 4.0),
                                        ))
                                    }
                                }
                                CyclicReloadStage::Loop { cycle_index } => {
                                    // Commit up to `shells_per_loop` shells atomically from verified box -> tube.
                                    let mut shells_committed: usize = 0;
                                    let mut exhausted_mask: u64 = 0;
                                    let mut pending_box_update: Option<(u8, String, AmmoBoxStack, u64)> = None;
                                    let target_batch = usize::from(rp.shells_per_loop.clamp(1, 4));
                                    for _ in 0..target_batch {
                                        let can_push =
                                            weapon.mag.as_ref().is_some_and(|m| !m.is_full());
                                        if !can_push {
                                            break;
                                        }
                                        if rel.creative_infinite {
                                            let ammo_id =
                                                weapon_default_ammo_id(&weapon, weapon_def, catalog);
                                            if let Some(ref mut mag) = weapon.mag
                                                && mag.push_round(ammo_id)
                                            {
                                                shells_committed += 1;
                                                weapon_dirty = true;
                                            }
                                            continue;
                                        }
                                        // Use already-loaded box state first to avoid double-reading pre-command slot.
                                        let taken = if let Some((cur_slot, _, ref mut bs, _)) =
                                            pending_box_update
                                            && bs.count > 0
                                        {
                                            bs.count -= 1;
                                            if bs.count == 0 {
                                                exhausted_mask |= 1_u64 << cur_slot;
                                            }
                                            Some(bs.ammo_id)
                                        } else if let Some((ammo_id, used_box)) =
                                            consume_one_cyclic_shell(
                                                false,
                                                &weapon,
                                                weapon_def,
                                                s,
                                                rel.weapon_slot,
                                                &mut box_slot,
                                                &mut box_nonce,
                                                exhausted_mask,
                                                &inv.custom_data,
                                                catalog,
                                            )
                                        {
                                            // If we switched boxes mid-batch, flush previous box update first.
                                            if let Some((prev_slot, prev_id, prev_bs, prev_n)) =
                                                pending_box_update.take()
                                            {
                                                if prev_bs.count == 0 {
                                                    exhausted_mask |= 1_u64 << prev_slot;
                                                }
                                                let rep = (prev_bs.count > 0)
                                                    .then(|| {
                                                        build_ammo_box_stack_catalog(
                                                            &prev_id,
                                                            prev_bs,
                                                            prev_n,
                                                            catalog,
                                                            table_ref,
                                                        )
                                                        .map(|st| (st, 1))
                                                    })
                                                    .flatten();
                                                let _ = replace_slot_stack(
                                                    entity,
                                                    u16::from(prev_slot),
                                                    rep,
                                                    gm,
                                                    true,
                                                    vanilla_present,
                                                    fallback_src,
                                                    &mut commands,
                                                );
                                            }
                                            if let Some((u_slot, _, ref u_bs, _)) = used_box
                                                && u_bs.count == 0
                                            {
                                                exhausted_mask |= 1_u64 << u_slot;
                                            }
                                            pending_box_update = used_box;
                                            Some(ammo_id)
                                        } else {
                                            None
                                        };
                                        if let Some(ammo_id) = taken
                                            && let Some(ref mut mag) = weapon.mag
                                            && mag.push_round(ammo_id)
                                        {
                                            shells_committed += 1;
                                            weapon_dirty = true;
                                        } else {
                                            break;
                                        }
                                    }
                                    if let Some((b_slot, b_id, b_stack, b_nonce)) = pending_box_update
                                    {
                                        let replacement = (b_stack.count > 0)
                                            .then(|| {
                                                build_ammo_box_stack_catalog(
                                                    &b_id,
                                                    b_stack,
                                                    b_nonce,
                                                    catalog,
                                                    table_ref,
                                                )
                                                .map(|st| (st, 1))
                                            })
                                            .flatten();
                                        let _ = replace_slot_stack(
                                            entity,
                                            u16::from(b_slot),
                                            replacement,
                                            gm,
                                            true,
                                            vanilla_present,
                                            fallback_src,
                                            &mut commands,
                                        );
                                    }
                                    let next_cycle = cycle_index.saturating_add(1);
                                    let tube_has_space =
                                        weapon.mag.as_ref().is_some_and(|m| !m.is_full());
                                    let has_more_shells = rel.creative_infinite
                                        || has_remaining_cyclic_shell(
                                            s,
                                            rel.weapon_slot,
                                            box_slot,
                                            &weapon_def.caliber,
                                            &inv.custom_data,
                                            catalog,
                                            shells_committed,
                                        );
                                    if cancel_requested {
                                        Some((
                                            CyclicReloadStage::Cancel {
                                                cycle_index: next_cycle,
                                            },
                                            (rp.cancel_s * speed_scale).clamp(0.05, 2.0),
                                        ))
                                    } else if shells_committed > 0
                                        && tube_has_space
                                        && has_more_shells
                                    {
                                        Some((
                                            CyclicReloadStage::Loop {
                                                cycle_index: next_cycle,
                                            },
                                            (rp.loop_s * speed_scale).clamp(0.08, 4.0),
                                        ))
                                    } else {
                                        Some((
                                            CyclicReloadStage::End {
                                                cycle_index: next_cycle,
                                            },
                                            (rp.end_s * speed_scale).clamp(0.05, 4.0),
                                        ))
                                    }
                                }
                            };

                            if weapon_dirty
                                && let Some(w_stack) = build_weapon_stack_catalog(
                                    &weapon,
                                    w_nonce,
                                    catalog,
                                    table_ref,
                                )
                            {
                                let _ = replace_slot_stack(
                                    entity,
                                    u16::from(rel.weapon_slot),
                                    Some((w_stack, 1)),
                                    gm,
                                    true,
                                    vanilla_present,
                                    fallback_src,
                                    &mut commands,
                                );
                            }

                            if let Some((next_stage, next_s)) = next_stage_opt {
                                runtime.reload = Some(PendingReload {
                                    weapon_slot: rel.weapon_slot,
                                    weapon_nonce: rel.weapon_nonce,
                                    mode: PendingReloadMode::Cyclic {
                                        stage: next_stage,
                                        box_slot,
                                        box_nonce,
                                        speed_scale,
                                        cancel_requested,
                                    },
                                    remaining_s: next_s,
                                    creative_infinite: rel.creative_infinite,
                                });
                                runtime.start_body_action(next_stage.body_action_kind(), next_s);
                            } else {
                                runtime.reload = None;
                                if matches!(
                                    runtime.active_action_kind,
                                    BODY_ACTION_RELOAD_START
                                        | BODY_ACTION_RELOAD_EMPTY_START
                                        | BODY_ACTION_RELOAD_LOOP
                                        | BODY_ACTION_RELOAD_END
                                        | BODY_ACTION_RELOAD_CANCEL
                                ) {
                                    runtime.active_action_kind = BODY_ACTION_NONE;
                                    runtime.active_action_elapsed_s = 0.0;
                                    runtime.active_action_duration_s = 0.0;
                                }
                            }
                            send_sector0_to_player(
                                &mut packets,
                                owner.0,
                                &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                                    &weapon,
                                    &runtime,
                                    REJECT_NONE,
                                )),
                            );
                            if weapon_dirty {
                                let vis = ServerMessage::PlayerWeaponVisualSync(
                                    build_visual_sync_msg(net_id, Some(&weapon), &runtime),
                                );
                                broadcast_within_range(
                                    &mut packets,
                                    actor_pos,
                                    VISUAL_BROADCAST_RANGE_M,
                                    &peer_positions,
                                    &vis,
                                );
                                runtime.last_visual_broadcast_tick = clock.tick;
                            }
                        } else {
                            runtime.reload = None;
                        }
                    }
                }
            }
        }

        // 4) Sync hotbar switch to/from firearms so owner & nearby peers update 1P/3P models.
        let held_weapon = slots.and_then(|s| {
            let slot = selected.map_or(0, |sel| sel.0);
            if usize::from(slot) < HOTBAR_SLOTS {
                read_slot_weapon(s, u16::from(slot), &inv.custom_data, catalog)
            } else {
                None
            }
        });
        let lean_forbidden = held_weapon.is_none()
            || stance.controller.current == PlayerStance::Prone
            || med.0.life_state != LifeState::Alive;
        let lean_cleared =
            lean_forbidden && (runtime.last_tactical_flags & TACTICAL_FLAG_LEAN_MASK) != 0;
        if lean_cleared {
            runtime.last_tactical_flags &= !TACTICAL_FLAG_LEAN_MASK;
        }
        let held_id = held_weapon
            .as_ref()
            .map_or("", |(w, _)| w.weapon_id.as_str());
        let held_nonce = held_weapon.as_ref().map_or(0, |(_, wn)| *wn);
        if held_id != runtime.last_held_weapon_id || held_nonce != runtime.last_held_weapon_nonce {
            if runtime.bipod.action != BODY_ACTION_NONE {
                stance.movement_flags &= !MOVEMENT_FLAG_MOUNTED;
                stance.controller.mounted = false;
            }
            runtime.bipod = BipodState::default();
            let prev_id = std::mem::replace(&mut runtime.last_held_weapon_id, held_id.to_owned());
            runtime.last_held_weapon_nonce = held_nonce;
            if let Some((ref w, wn)) = held_weapon {
                if (wn != 0 && wn != runtime.active_weapon_nonce) || prev_id != held_id {
                    runtime.active_weapon_nonce = wn;
                    runtime.heat_01 = 0.0;
                    runtime.last_shot_ms = 0;
                }
                if apply_weapon_draw_lockout(&mut runtime, wn) {
                    scale_draw_timing_for_weapon(&mut runtime, &w.weapon_id, catalog);
                }
                send_sector0_to_player(
                    &mut packets,
                    owner.0,
                    &ServerMessage::WeaponStateSync(build_weapon_state_sync_msg(
                        w,
                        &runtime,
                        REJECT_NONE,
                    )),
                );
            } else {
                runtime.last_drawn_sync_nonce = 0;
                runtime.heat_01 = 0.0;
                send_sector0_to_player(
                    &mut packets,
                    owner.0,
                    &ServerMessage::WeaponStateSync(build_empty_weapon_state_sync_msg(REJECT_NONE)),
                );
            }
            let vis = ServerMessage::PlayerWeaponVisualSync(build_visual_sync_msg(
                net_id,
                held_weapon.as_ref().map(|(w, _)| w),
                &runtime,
            ));
            broadcast_within_range(
                &mut packets,
                actor_pos,
                VISUAL_BROADCAST_RANGE_M,
                &peer_positions,
                &vis,
            );
            runtime.last_visual_broadcast_tick = clock.tick;
        } else if lean_cleared {
            let vis = ServerMessage::PlayerWeaponVisualSync(build_visual_sync_msg(
                net_id,
                held_weapon.as_ref().map(|(w, _)| w),
                &runtime,
            ));
            broadcast_within_range(
                &mut packets,
                actor_pos,
                VISUAL_BROADCAST_RANGE_M,
                &peer_positions,
                &vis,
            );
            runtime.last_visual_broadcast_tick = clock.tick;
        } else if clock
            .tick
            .saturating_sub(runtime.last_visual_broadcast_tick)
            >= 20
        {
            // 1 Hz peer-only visual refresh (including empty/holstered state) ensures late-tracking peers
            // see accurate optics/mags and never retain ghost firearms without sending self-packets.
            let max_sq = VISUAL_BROADCAST_RANGE_M * VISUAL_BROADCAST_RANGE_M;
            let mut vis_msg: Option<ServerMessage> = None;
            let mut stance_msg: Option<ServerMessage> = None;
            for &(peer_stream, peer_pos) in &peer_positions {
                if peer_stream == owner.0 {
                    continue;
                }
                if (peer_pos - actor_pos).length_squared() <= max_sq {
                    let msg = vis_msg.get_or_insert_with(|| {
                        ServerMessage::PlayerWeaponVisualSync(build_visual_sync_msg(
                            net_id,
                            held_weapon.as_ref().map(|(w, _)| w),
                            &runtime,
                        ))
                    });
                    send_sector0_to_player(&mut packets, peer_stream, msg);
                    let st_msg = stance_msg.get_or_insert_with(|| {
                        ServerMessage::PlayerStanceSync(PlayerStanceSyncMsg {
                            entity_id: net_id,
                            stance: stance.controller.current.wire_tag(),
                            transition_ms: 0,
                            crawling: stance.controller.crawling,
                        })
                    });
                    send_sector0_to_player(&mut packets, peer_stream, st_msg);
                }
            }
            runtime.last_visual_broadcast_tick = clock.tick;
        }

        if !able {
            runtime.bipod = BipodState::default();
        } else if runtime.bipod.action != BODY_ACTION_NONE {
            if stance.is_rolling() {
                runtime.bipod.fold();
            }
            runtime.bipod.advance(held_id, FIXED_TICK_DT_S);
        }
        if bipod_timing(held_id).is_some() {
            stance.controller.mounted = runtime.bipod.resting();
            stance.movement_flags &= !MOVEMENT_FLAG_MOUNTED;
            if stance.controller.mounted {
                stance.movement_flags |= MOVEMENT_FLAG_MOUNTED;
            }
        }
        // 5) Broadcast crawl/stance changes when moving or transitioning in prone.
        if stance.controller.current != stance.last_broadcast_stance
            || stance.controller.crawling != stance.last_broadcast_crawling
        {
            stance.last_broadcast_stance = stance.controller.current;
            stance.last_broadcast_crawling = stance.controller.crawling;
            let sync = ServerMessage::PlayerStanceSync(PlayerStanceSyncMsg {
                entity_id: net_id,
                stance: stance.controller.current.wire_tag(),
                transition_ms: 0,
                crawling: stance.controller.crawling,
            });
            broadcast_within_range(
                &mut packets,
                actor_pos,
                STANCE_BROADCAST_RANGE_M,
                &peer_positions,
                &sync,
            );
        }

        // 6) Step server-authoritative diegetic dual stamina (exempt in Creative/Spectator) & sync 0x38 to owner.
        let creative_exempt = is_invulnerable_gamemode(gm);
        let weapon_ergo = held_weapon
            .as_ref()
            .map_or(65.0, |(w, _)| w.effective_stats(catalog).ergo);
        let weapon_mass_kg = estimate_held_weapon_mass_kg(held_weapon.as_ref().map(|(w, _)| w));
        let handling = med.0.weapon_mods;
        let left_arm = med.0.zone(BodyZone::LeftArm);
        let right_arm = med.0.zone(BodyZone::RightArm);
        let left_impaired = handling.left_arm_impaired
            || (left_arm.base_max_hp > 0.0 && (left_arm.hp / left_arm.base_max_hp) < 0.50);
        let right_impaired = handling.right_arm_impaired
            || (right_arm.base_max_hp > 0.0 && (right_arm.hp / right_arm.base_max_hp) < 0.50);
        let arm_injury_drain_mult = match (left_impaired, right_impaired) {
            (true, true) => 2.2,
            (true, false) | (false, true) => 1.6,
            (false, false) => 1.0,
        };
        let bleeding = med.0.any_bleeding();
        let stamina_input = StaminaStepInput {
            dt_s: FIXED_TICK_DT_S,
            stance: stance.controller.current,
            on_ground: stance.steady_ground_ticks >= 2,
            moving: stance.last_horiz_speed_mps > 0.35,
            sprinting: able
                && (stance.movement_flags & MOVEMENT_FLAG_SPRINTING) != 0
                && stance.last_horiz_speed_mps > 2.2,
            tac_sprinting: able && stance.is_tac_sprinting() && stance.last_horiz_speed_mps > 2.2,
            ads_held: able
                && held_weapon.is_some()
                && ((stance.movement_flags & MOVEMENT_FLAG_ADS_HELD) != 0
                    || runtime.last_ads_01_q > 64),
            hold_breath: able && (stance.movement_flags & MOVEMENT_FLAG_HOLD_BREATH) != 0,
            mounted: able && (stance.movement_flags & MOVEMENT_FLAG_MOUNTED) != 0,
            weapon_ergo,
            arm_injury_drain_mult,
            hydration_01: (med.0.meta.hydration / 100.0).clamp(0.0, 1.0),
            energy_01: (med.0.meta.energy / 100.0).clamp(0.0, 1.0),
            bleeding,
            adrenaline_boost: med.0.meta.adrenaline_s > 0.0 || med.0.meta.stamina_boost_s > 0.0,
            total_gear_kg: stance.external_gear_kg + weapon_mass_kg,
            creative_exempt,
        };
        stance.stamina.step(stamina_input);
        let held_class = held_weapon
            .as_ref()
            .and_then(|(w, _)| catalog.weapon(&w.weapon_id))
            .map_or(WeaponClass::Rifle, |d| d.weapon_class);
        let rt = runtime.as_mut();
        step_dispersion_dynamics(
            &mut rt.sprint_out_remaining_s,
            &mut rt.landing_shock_01,
            &mut rt.rapid_bloom_01,
            &mut rt.was_sprinting,
            &mut rt.was_airborne,
            stamina_input.sprinting || stamina_input.tac_sprinting,
            !stamina_input.on_ground,
            held_class,
            FIXED_TICK_DT_S,
        );
        let stamina_sync = build_stamina_sync_msg(&stance.stamina);
        let stamina_changed = stance.last_stamina_sync != Some(stamina_sync);
        let stamina_hb_due = clock.tick.wrapping_sub(stance.last_stamina_sync_tick)
            >= BODY_SYNC_HEARTBEAT_TICKS
            && (!stance.stamina.creative_exempt
                && (stance.stamina.leg_stamina < 99.5
                    || stance.stamina.arm_stamina < 99.5
                    || stance.stamina.jump_fatigue_stack > 0.01));
        if stamina_changed || stamina_hb_due {
            stance.last_stamina_sync = Some(stamina_sync);
            stance.last_stamina_sync_tick = clock.tick;
            send_sector0_to_player(
                &mut packets,
                owner.0,
                &ServerMessage::PlayerStaminaSync(stamina_sync),
            );
        }

        // 6b) Broadcast rate-limited 3D Russian exertion breathing & broken-leg stride grunts within 18 m.
        if able && !creative_exempt {
            if stance.stamina.leg_exhausted || stance.stamina.leg_stamina < 38.0 {
                let interval_ticks: u32 = if stance.stamina.leg_exhausted { 36 } else { 52 };
                if clock.tick.wrapping_sub(stance.last_exertion_vocal_tick) >= interval_ticks {
                    stance.last_exertion_vocal_tick = clock.tick;
                    let intensity_01 = if stance.stamina.leg_exhausted {
                        0.92
                    } else {
                        ((38.0 - stance.stamina.leg_stamina) / 38.0).clamp(0.35, 0.80)
                    };
                    let vocal = ServerMessage::PlayerVocalEvent(PlayerVocalEventMsg {
                        entity_id: net_id,
                        vocal_kind: VOCAL_EXERTION_BREATH,
                        intensity_q: (intensity_01 * 255.0).round() as u8,
                        pos: [actor_pos.x, actor_pos.y + 1.50, actor_pos.z],
                    });
                    broadcast_within_range(&mut packets, actor_pos, 18.0, &peer_positions, &vocal);
                }
            }
            if med.0.limp_mode != LimpMode::None
                && stance.controller.current != PlayerStance::Prone
                && stance.last_horiz_speed_mps > 1.0
                && med.0.meta.effective_pain_01 >= 0.20
                && clock
                    .tick
                    .wrapping_sub(stance.last_fracture_step_vocal_tick)
                    >= 56
            {
                stance.last_fracture_step_vocal_tick = clock.tick;
                let intensity_q =
                    (med.0.meta.effective_pain_01.clamp(0.40, 0.90) * 255.0).round() as u8;
                let vocal = ServerMessage::PlayerVocalEvent(PlayerVocalEventMsg {
                    entity_id: net_id,
                    vocal_kind: VOCAL_PAIN_FRACTURE,
                    intensity_q,
                    pos: [actor_pos.x, actor_pos.y + 1.50, actor_pos.z],
                });
                broadcast_within_range(&mut packets, actor_pos, 18.0, &peer_positions, &vocal);
            }
        }

        // 7) Broadcast 0x39 PlayerBodyAnimSync on locomotion/action change or 5 Hz heartbeat while active.
        let body_sync = build_body_anim_sync_msg(net_id, med, &runtime, &stance);
        let active_motion = (body_sync.locomotion_flags
            & (BODY_FLAG_MOVING | BODY_FLAG_ROLLING | BODY_FLAG_CRAWLING | BODY_FLAG_AIRBORNE))
            != 0
            || body_sync.action_kind != BODY_ACTION_NONE;
        let state_changed = body_sync.locomotion_flags != runtime.last_body_sync_flags
            || body_sync.action_kind != runtime.last_body_sync_action;
        let heartbeat_due = active_motion
            && clock.tick.wrapping_sub(runtime.last_body_sync_tick) >= BODY_SYNC_HEARTBEAT_TICKS;
        if state_changed || heartbeat_due {
            runtime.last_body_sync_tick = clock.tick;
            runtime.last_body_sync_flags = body_sync.locomotion_flags;
            runtime.last_body_sync_action = body_sync.action_kind;
            broadcast_within_range(
                &mut packets,
                actor_pos,
                VISUAL_BROADCAST_RANGE_M,
                &peer_positions,
                &ServerMessage::PlayerBodyAnimSync(body_sync),
            );
        }
    }
}

/// Output events produced when stepping one small-arms bullet across a continuous segment.
#[derive(Debug, Default)]
pub struct BulletStepEvents {
    pub impacts: Vec<WeaponBulletImpactMsg>,
    pub bounces: Vec<WeaponBulletBounceMsg>,
    pub glass_breaks: Vec<[i32; 3]>,
}

/// Pure continuous DDA step helper for voxel penetration & ricochets (used by both live server and unit tests).
pub fn step_bullet_against_voxels_segment(
    bullet: &mut BulletFlightState,
    ammo: &AmmoDef,
    query: &dyn SmallArmsVoxelQuery,
    seed: &mut u64,
    dt: f32,
    last_penetrated_voxel: &mut Option<[i32; 3]>,
) -> BulletStepEvents {
    let mut events = BulletStepEvents::default();
    if !bullet.proj.alive {
        return events;
    }

    let (mut seg_start, mut seg_end) = bullet.step(dt);
    let mut remaining_dt = dt;

    for _ in 0..MAX_BULLET_SUBSTEPS_PER_TICK {
        if !bullet.proj.alive || remaining_dt <= 1e-4 {
            break;
        }
        let seg = seg_end - seg_start;
        let seg_len = seg.length();
        if !seg_len.is_finite() || seg_len <= 1e-6 {
            break;
        }
        let seg_dir = seg / seg_len;
        let Some(vhit) = raycast_small_arms_voxels(
            query,
            seg_start,
            seg_dir,
            seg_len,
            false,
            *last_penetrated_voxel,
        ) else {
            break;
        };

        let chord_m = vhit.chord_m;
        let pen_chord_m = effective_pen_chord_m(&vhit, None);
        let rng_u01 = next_unit_f32(seed);
        let rng_cone = [
            next_unit_f32(seed) * 2.0 - 1.0,
            next_unit_f32(seed) * 2.0 - 1.0,
        ];
        let outcome = resolve_voxel_impact(
            bullet,
            ammo,
            vhit.material,
            vhit.normal.as_dvec3(),
            pen_chord_m,
            rng_u01,
            rng_cone,
        );

        let frac_used = (vhit.dist / seg_len).clamp(0.0, 1.0) as f32;
        remaining_dt = (remaining_dt * (1.0 - frac_used)).max(0.0);

        match outcome {
            MaterialImpactOutcome::Stopped => {
                events.impacts.push(WeaponBulletImpactMsg {
                    pos: vhit.pos.to_array(),
                    normal: vhit.normal.to_array(),
                    material_class: vhit.material.wire_tag(),
                    ammo_id: ammo.ammo_id,
                    penetrated: false,
                    exit_pos: None,
                    break_block: false,
                });
                break;
            }
            MaterialImpactOutcome::Penetrated {
                exit_vel,
                break_block,
                ..
            } => {
                let exit_pos = vhit.pos + seg_dir * f64::from(chord_m);
                if break_block {
                    events.glass_breaks.push(vhit.voxel);
                }
                events.impacts.push(WeaponBulletImpactMsg {
                    pos: vhit.pos.to_array(),
                    normal: vhit.normal.to_array(),
                    material_class: vhit.material.wire_tag(),
                    ammo_id: ammo.ammo_id,
                    penetrated: true,
                    exit_pos: Some(exit_pos.to_array()),
                    break_block,
                });
                let exit_dir = exit_vel.normalize_or_zero();
                *last_penetrated_voxel = Some(vhit.voxel);
                seg_start = exit_pos + exit_dir * 0.01;
                bullet.proj.pos = seg_start + exit_vel * f64::from(remaining_dt);
                bullet.proj.prev_pos = seg_start;
                seg_end = bullet.proj.pos;
            }
            MaterialImpactOutcome::Ricochet { new_vel, .. } => {
                events.bounces.push(WeaponBulletBounceMsg {
                    pos: vhit.pos.to_array(),
                    normal: vhit.normal.to_array(),
                    new_vel: new_vel.as_vec3().to_array(),
                    material_class: vhit.material.wire_tag(),
                    ammo_id: ammo.ammo_id,
                    bounce_index: bullet.bounces_used,
                });
                *last_penetrated_voxel = None;
                seg_start = vhit.pos + vhit.normal.as_dvec3() * 0.03;
                bullet.proj.pos = seg_start + new_vel * f64::from(remaining_dt);
                bullet.proj.prev_pos = seg_start;
                seg_end = bullet.proj.pos;
            }
        }
    }

    events
}

type SmallArmsPlayerTargetQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        Option<&'static PlayerGameMode>,
        &'static Transform,
        &'static PlayerMedical,
        &'static PlayerStanceServerState,
        &'static mut PlayerArmorLoadout,
    ),
    (With<Player>, Without<VehicleOccupant>),
>;

struct CachedSmallArmsVehicle {
    entity: Entity,
    spec_id: String,
    center: DVec3,
    bones: Option<BoneWorldTransforms>,
}

#[allow(clippy::too_many_arguments)]
fn ray_hit_ragdoll_npc(
    n_entity: Entity,
    npc: &RagdollNpc,
    npc_src: Option<&NpcBulletSource>,
    seg_start: DVec3,
    seg_dir: DVec3,
    seg_len: f64,
    tick_upright_capsule: Option<(f64, f64)>,
) -> Option<f64> {
    if npc.is_obliterated() {
        return None;
    }
    if let Some(src) = npc_src
        && (n_entity == src.npc_entity || npc.team_id == src.team_id)
    {
        return None;
    }
    if let Some((h, r)) = tick_upright_capsule {
        let foot = BevyDVec3::new(npc.pos.x, npc.pos.y, npc.pos.z);
        ray_segment_capsule_hit(seg_start, seg_dir, seg_len, foot, h, r).filter(|&t| {
            if !npc.is_dead() {
                return true;
            }
            let hp = seg_start + seg_dir * t;
            let zone = resolve_anatomical_hit_for_stance(
                npc.pos.to_array(),
                npc_s0_yaw(npc.yaw_rad),
                PlayerStance::Standing,
                hp.to_array(),
                seg_dir.as_vec3().to_array(),
            )
            .zone;
            !is_corpse_zone_destroyed(npc.mutilation_mask, npc.destroyed_zones_mask, zone)
        })
    } else if matches!(npc.posture, NpcPosture::Standing | NpcPosture::Leaning) {
        let (h, r) = npc.capsule_dimensions();
        let foot = BevyDVec3::new(npc.pos.x, npc.pos.y, npc.pos.z);
        ray_segment_capsule_hit(seg_start, seg_dir, seg_len, foot, h, r)
    } else if npc.is_staggering_upright() {
        // While an NPC is clutching chest / staggering upright, allow follow-up shots
        // to connect with BOTH their stooped upright capsule and the ground hitbox.
        let foot = BevyDVec3::new(npc.pos.x, npc.pos.y, npc.pos.z);
        let upright_t = ray_segment_capsule_hit(seg_start, seg_dir, seg_len, foot, 1.58, 0.42)
            .filter(|&t| {
                if !npc.is_dead() {
                    return true;
                }
                let hp = seg_start + seg_dir * t;
                let zone = resolve_anatomical_hit_for_stance(
                    npc.pos.to_array(),
                    npc_s0_yaw(npc.yaw_rad),
                    PlayerStance::Standing,
                    hp.to_array(),
                    seg_dir.as_vec3().to_array(),
                )
                .zone;
                !is_corpse_zone_destroyed(npc.mutilation_mask, npc.destroyed_zones_mask, zone)
            });
        let ground_t = ray_segment_corpse_obb_hit_intact(
            seg_start,
            seg_dir,
            seg_len,
            npc.pos,
            npc.lean_dir_rad,
            if npc.is_dead() {
                npc.mutilation_mask
            } else {
                0
            },
            if npc.is_dead() {
                npc.destroyed_zones_mask
            } else {
                0
            },
        );
        match (upright_t, ground_t) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    } else {
        ray_segment_corpse_obb_hit_intact(
            seg_start,
            seg_dir,
            seg_len,
            npc.pos,
            npc.lean_dir_rad,
            if npc.is_dead() {
                npc.mutilation_mask
            } else {
                0
            },
            if npc.is_dead() {
                npc.destroyed_zones_mask
            } else {
                0
            },
        )
    }
}

#[derive(SystemParam)]
pub(crate) struct SmallArmsWorldAccess<'w, 's> {
    treatment_bodies: Option<Res<'w, crate::medical_plugin::pose::TreatmentBodies>>,
    dimension: Option<Single<'w, 's, Entity, With<Dimension>>>,
    world: WorldView<'w, 's>,
    blocks: Option<Res<'w, Blocks>>,
    door_integrity: Option<ResMut<'w, crate::interact_plugin::DoorIntegrityMap>>,
    tick_broken: Option<ResMut<'w, TickBrokenBlocks>>,
    journal: Option<ResMut<'w, SectorRestoreJournalRes>>,
    sets: MessageWriter<'w, BlockSetRequest>,
    npc_spatial: Option<Res<'w, NpcSpatialIndex>>,
}

#[derive(SystemParam)]
pub(crate) struct SmallArmsUavAccess<'w> {
    uavs: Option<ResMut<'w, UavRegistry>>,
    uav_catalog: Option<Res<'w, UavCatalog>>,
    next_ids: Option<ResMut<'w, NextIds>>,
    active_projectiles: Option<ResMut<'w, ActiveProjectiles>>,
    map_atlas: Option<ResMut<'w, MapSurfaceAtlas>>,
    explosions: MessageWriter<'w, ExplosionRequest>,
}

type SeatedPlayerPeerQuery<'w, 's> =
    Query<'w, 's, (&'static Owner, &'static Transform), (With<Player>, With<VehicleOccupant>)>;

/// 20 Hz continuous segment small-arms ballistics system:
/// sorts intersections by `t ∈ [0, 1]` across UAVs, voxels, vehicles, players (including Prone horizontal
/// OBB!), and 7-zone `RagdollNpc`s, handling wood penetration, glass shatter, concrete/armor ricochets,
/// UAV shootdowns, and anatomical damage routing.
#[allow(clippy::too_many_arguments)]
pub(crate) fn step_small_arms_bullets(
    weapon_registry: Res<WeaponServerRegistry>,
    vehicle_catalog: Option<Res<VehicleCatalog>>,
    mut world_access: SmallArmsWorldAccess<'_, '_>,
    mut uav_access: SmallArmsUavAccess<'_>,
    mut bullets: Query<(Entity, &mut ActiveSmallArmsBullet, Option<&NpcBulletSource>)>,
    mut vehicles: Query<(Entity, &mut Vehicle)>,
    mut ragdoll_npcs: Query<(Entity, &mut RagdollNpc)>,
    mut player_corpses: Query<(Entity, &mut PlayerCorpseEntity)>,
    mut unseated_players: SmallArmsPlayerTargetQuery<'_, '_>,
    seated_players: SeatedPlayerPeerQuery<'_, '_>,
    mut med_damage: MessageWriter<PlayerMedicalDamageEvent>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
    mut smoke_ripples: Option<ResMut<crate::net_bridge::environment::PendingSmokeRipples>>,
    mut acoustic_bus: Option<ResMut<AiAcousticBus>>,
    mut commands: Commands,
) {
    if bullets.is_empty() {
        return;
    }

    let catalog = weapon_registry.catalog();
    let dim_entity = world_access.dimension.as_deref().copied();
    let peer_positions: Vec<(PlayerSession, DVec3)> = unseated_players
        .iter()
        .map(|(_, o, _, tf, _, _, _)| {
            (
                o.0,
                DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z),
            )
        })
        .chain(seated_players.iter().map(|(o, tf)| {
            (
                o.0,
                DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z),
            )
        }))
        .collect();

    let mut cached_vehicles: Vec<CachedSmallArmsVehicle> = match vehicle_catalog.as_deref() {
        Some(vcat) => vehicles
            .iter()
            .filter_map(|(veh_entity, v)| {
                let _ = (vcat.get(&v.spec_id)?, vcat.geo(&v.spec_id)?);
                Some(CachedSmallArmsVehicle {
                    entity: veh_entity,
                    spec_id: v.spec_id.clone(),
                    center: v.chassis.pos + DVec3::new(0.0, 1.5, 0.0),
                    bones: None,
                })
            })
            .collect(),
        None => Vec::new(),
    };
    let total_npcs = ragdoll_npcs.iter().len();
    let npc_spatial = world_access
        .npc_spatial
        .as_deref()
        .filter(|sp| total_npcs > 0 && sp.npc_count() == total_npcs);
    let mut spatial_npc_candidates: Vec<SpatialNpcRef> = Vec::with_capacity(32);

    let peer_sessions: Vec<PlayerSession> = peer_positions.iter().map(|(s, _)| *s).collect();
    let mut spawned_uav_fragments: Vec<ActiveProjectile> = Vec::new();
    let mut broken_glass_blocks: Vec<[i32; 3]> = Vec::new();
    let mut breached_doors: HashSet<BlockPos> = HashSet::new();
    let dim_view = dim_entity.and_then(|dim| world_access.world.get(dim));
    let mut local_broken: HashSet<[i32; 3]> = world_access
        .tick_broken
        .as_deref()
        .map(|tb| tb.0.clone())
        .unwrap_or_default();

    struct TickNpcImpulseState {
        base_vel: Vec3,
        accum_impulse: Vec3,
        killed_this_tick: bool,
        upright_capsule: Option<(f64, f64)>,
    }
    let mut tick_npc_impulses: HashMap<u32, TickNpcImpulseState> = HashMap::new();

    for (bullet_entity, mut bullet, npc_src) in &mut bullets {
        if !bullet.state.proj.alive {
            commands.entity(bullet_entity).despawn();
            continue;
        }
        let Some(ammo) = catalog.ammo(bullet.state.ammo_id) else {
            commands.entity(bullet_entity).despawn();
            continue;
        };

        bullet.age_s += FIXED_TICK_DT_S;
        let pre_step_speed = bullet.state.current_speed_mps();
        let (mut seg_start, mut seg_end) = bullet.state.step(FIXED_TICK_DT_S);
        let tick_origin = seg_start;
        let mut whiz_end = seg_end;
        let mut remaining_dt = FIXED_TICK_DT_S;
        let mut solid_substeps = 0usize;
        let mut foliage_passes = 0usize;

        while solid_substeps < MAX_BULLET_SUBSTEPS_PER_TICK && foliage_passes < 24 {
            if !bullet.state.proj.alive || remaining_dt <= 1e-4 {
                break;
            }
            let seg = seg_end - seg_start;
            let seg_len = seg.length();
            if !seg_len.is_finite() || seg_len <= 1e-6 {
                break;
            }
            let seg_dir = seg / seg_len;

            // 1) Nearest voxel hit (or unloaded superflat ground fallback).
            let loaded_voxel = match (dim_view.as_ref(), world_access.blocks.as_deref()) {
                (Some(dv), Some(blocks_ref)) => {
                    let vq = McrsSmallArmsVoxelQuery {
                        view: dv,
                        blocks: blocks_ref,
                        tick_broken: Some(&local_broken),
                    };
                    raycast_small_arms_voxels(
                        &vq,
                        seg_start,
                        seg_dir,
                        seg_len,
                        false,
                        bullet.last_penetrated_voxel,
                    )
                }
                _ => None,
            };
            let fallback_ground = unloaded_ground_hit(seg_start, seg_end, seg_len, |bx, bz| {
                is_unloaded_ground_column(dim_view.as_ref(), bx, bz)
            })
            .map(|h| SmallArmsVoxelHit {
                dist: h.dist,
                exit_dist: h.dist + 1.0,
                chord_m: 1.0,
                pos: h.pos,
                voxel: h.voxel,
                normal: h.normal,
                material: VoxelMaterialClass::DirtSand,
                thickness_scale: 1.0,
            });
            let best_voxel = match (loaded_voxel, fallback_ground) {
                (Some(a), Some(b)) => Some(if a.dist <= b.dist { a } else { b }),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            };

            // 2) Nearest vehicle broadphase + lazy per-tick bone cache + OBB hit.
            let mut best_veh: Option<(usize, f64)> = None;
            if let Some(vcat) = vehicle_catalog.as_deref() {
                for (veh_idx, veh) in cached_vehicles.iter_mut().enumerate() {
                    if segment_hits_vehicle_sphere(seg_start, seg_dir, seg_len, veh.center)
                        .is_none()
                    {
                        continue;
                    }
                    let Some(spec) = vcat.get(&veh.spec_id) else {
                        continue;
                    };
                    let Ok((_, v_ro)) = vehicles.get(veh.entity) else {
                        continue;
                    };
                    if veh.bones.is_none() {
                        let Some(geo) = vcat.geo(&veh.spec_id) else {
                            continue;
                        };
                        veh.bones = Some(compute_vehicle_bones(geo, spec, v_ro));
                    }
                    let Some(bones) = veh.bones.as_ref() else {
                        continue;
                    };
                    let mut min_t = f64::INFINITY;
                    if let Some(p) = trace_armor_layers(spec, bones, seg_start, seg_dir)
                        .into_iter()
                        .next()
                        && f64::from(p.t_enter) <= seg_len
                    {
                        min_t = min_t.min(f64::from(p.t_enter));
                    }
                    if let Some(deco) = vcat.deco_cubes(&veh.spec_id)
                        && let Some(d) = trace_deco_cubes(
                            deco,
                            v_ro.destroyed_deco_mask,
                            bones,
                            seg_start,
                            seg_dir,
                            seg_len as f32,
                        )
                        .into_iter()
                        .next()
                    {
                        min_t = min_t.min(f64::from(d.t_enter));
                    }
                    if min_t.is_finite() && best_veh.is_none_or(|(_, bt)| min_t < bt) {
                        best_veh = Some((veh_idx, min_t));
                    }
                }
            }

            // 3) Nearest unseated player hit (honoring Prone horizontal OBB & Creative/Spectator guard).
            let mut posed_surface = None;
            let mut best_player: Option<(Entity, f64)> = None;
            for (p_entity, owner, gm, tf, med, stance, _) in &unseated_players {
                if p_entity == bullet.shooter
                    || med.0.life_state == LifeState::Dead
                    || is_invulnerable_gamemode(gm)
                    || npc_src.is_some_and(|src| src.team_id == TEAM_FRIENDLY)
                {
                    continue;
                }
                let foot = DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z);
                let contact = crate::medical_plugin::pose::avatar_contact(
                    world_access
                        .treatment_bodies
                        .as_deref()
                        .filter(|_| med.0.life_state == LifeState::Alive),
                    player_network_id(owner.0) as u32,
                    foot,
                    seg_start,
                    seg_end,
                    || {
                        if stance.controller.current == PlayerStance::Prone {
                            let s0_yaw = s0_yaw_from_mc_yaw_deg(tf.rotation.yaw());
                            ray_segment_prone_obb_hit(seg_start, seg_dir, seg_len, foot, s0_yaw)
                        } else {
                            let h = if matches!(med.0.life_state, LifeState::Downed { .. }) {
                                0.60
                            } else {
                                f64::from(stance.controller.current.hitbox_height_m())
                            };
                            ray_segment_capsule_hit(
                                seg_start,
                                seg_dir,
                                seg_len,
                                tf.translation,
                                h,
                                0.36,
                            )
                        }
                    },
                );
                if let Some((t, surface)) = contact
                    && best_player.is_none_or(|(_, bt)| t < bt)
                {
                    posed_surface = surface;
                    best_player = Some((p_entity, t));
                }
            }

            // 4) Nearest non-obliterated RagdollNpc hit (narrowed by NpcSpatialIndex when synced).
            let mut best_npc: Option<(Entity, f64, Option<AnatomicalHit>)> = None;
            let dead_npc_contact = |n_entity: Entity,
                                    npc: &RagdollNpc,
                                    tick_cap: Option<(f64, f64)>|
             -> Option<(f64, Option<AnatomicalHit>)> {
                if npc.is_dead()
                    && !npc.is_obliterated()
                    && tick_cap.is_none()
                    && !npc.is_staggering_upright()
                    && let Some(posed) = crate::medical_plugin::pose::corpse_contact(
                        world_access.treatment_bodies.as_deref(),
                        false,
                        npc.npc_id,
                        npc.pos,
                        seg_start,
                        seg_end,
                    )
                {
                    return posed.map(|(t, hit)| (t, Some(hit)));
                }
                ray_hit_ragdoll_npc(
                    n_entity, npc, npc_src, seg_start, seg_dir, seg_len, tick_cap,
                )
                .map(|t| (t, None))
            };
            if total_npcs > 0 {
                if let Some(sp) = npc_spatial {
                    let mid = (seg_start + seg_end) * 0.5;
                    let half_xz =
                        0.5 * (seg_end.x - seg_start.x).hypot(seg_end.z - seg_start.z) + 4.0;
                    sp.query_npcs_within(mid, half_xz, &mut spatial_npc_candidates);
                    for cand in &spatial_npc_candidates {
                        let Ok((_, npc)) = ragdoll_npcs.get(cand.entity) else {
                            continue;
                        };
                        let tick_cap = tick_npc_impulses
                            .get(&npc.npc_id)
                            .and_then(|s| s.upright_capsule);
                        if let Some((t, hit)) = dead_npc_contact(cand.entity, npc, tick_cap)
                            && best_npc.is_none_or(|(_, bt, _)| t < bt)
                        {
                            best_npc = Some((cand.entity, t, hit));
                        }
                    }
                } else {
                    for (n_entity, npc) in &ragdoll_npcs {
                        let tick_cap = tick_npc_impulses
                            .get(&npc.npc_id)
                            .and_then(|s| s.upright_capsule);
                        if let Some((t, hit)) = dead_npc_contact(n_entity, npc, tick_cap)
                            && best_npc.is_none_or(|(_, bt, _)| t < bt)
                        {
                            best_npc = Some((n_entity, t, hit));
                        }
                    }
                }
            }

            // 5) Nearest resting non-obliterated PlayerCorpseEntity hit (using exact posed ragdoll when simulated).
            let mut best_corpse: Option<(Entity, f64, Option<AnatomicalHit>)> = None;
            for (c_entity, corpse) in &player_corpses {
                if (corpse.destroyed_zones_mask & crate::npc_plugin::ZONE_BIT_OBLITERATED) != 0 {
                    continue;
                }
                let corpse_pos = DVec3::new(corpse.pos.x, corpse.pos.y, corpse.pos.z);
                let hit_opt = if let Some(posed) = crate::medical_plugin::pose::corpse_contact(
                    world_access.treatment_bodies.as_deref(),
                    true,
                    corpse.corpse_id,
                    corpse_pos,
                    seg_start,
                    seg_end,
                ) {
                    posed.map(|(t, hit)| (t, Some(hit)))
                } else {
                    ray_segment_corpse_obb_hit_intact(
                        seg_start,
                        seg_dir,
                        seg_len,
                        corpse_pos,
                        corpse.lean_dir_rad,
                        corpse.mutilation_mask,
                        corpse.destroyed_zones_mask,
                    )
                    .map(|t| (t, None))
                };
                if let Some((t, hit)) = hit_opt
                    && best_corpse.is_none_or(|(_, bt, _)| t < bt)
                {
                    best_corpse = Some((c_entity, t, hit));
                }
            }

            // Resolve strictly nearest event by t ∈ [0, seg_len], testing airborne UAV OBBs before terrain/vehicles.
            let tv = best_veh.map_or(f64::INFINITY, |(_, t)| t);
            let tw = best_voxel.map_or(f64::INFINITY, |h| h.dist);
            let tp = best_player.map_or(f64::INFINITY, |(_, t)| t);
            let tn = best_npc.map_or(f64::INFINITY, |(_, t, _)| t);
            let tc = best_corpse.map_or(f64::INFINITY, |(_, t, _)| t);
            let uav_stop = tv.min(tw).min(tp).min(tn).min(tc).min(seg_len);
            if uav_stop > 0.0
                && let (Some(uav_reg), Some(uav_cat), Some(next_ids)) = (
                    uav_access.uavs.as_deref_mut(),
                    uav_access.uav_catalog.as_deref(),
                    uav_access.next_ids.as_deref_mut(),
                )
                && let Some((uav_hit_pos, uav_norm, uav_destroyed)) =
                    resolve_projectile_against_uavs_detailed(
                        uav_reg,
                        uav_cat,
                        next_ids,
                        seg_start,
                        seg_dir,
                        uav_stop,
                        ammo.projectile_caliber_mm(),
                        0,
                        bullet.seed,
                        &mut spawned_uav_fragments,
                        &mut uav_access.explosions,
                        uav_access.map_atlas.as_deref_mut(),
                        &mut packets,
                        &peer_sessions,
                    )
            {
                let imp_msg = ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
                    pos: uav_hit_pos.to_array(),
                    normal: uav_norm.to_array(),
                    material_class: VoxelMaterialClass::MetalArmor.wire_tag(),
                    ammo_id: ammo.ammo_id,
                    penetrated: false,
                    exit_pos: None,
                    break_block: false,
                });
                broadcast_within_range(
                    &mut packets,
                    uav_hit_pos,
                    IMPACT_BROADCAST_RANGE_M,
                    &peer_positions,
                    &imp_msg,
                );
                if npc_src.is_none() {
                    send_sector0_to_player(
                        &mut packets,
                        bullet.shooter_session,
                        &ServerMessage::WeaponHitFeedback(WeaponHitFeedbackMsg {
                            target_entity_id: 0,
                            body_zone: 0,
                            penetrated_armor: true,
                            target_downed: uav_destroyed,
                        }),
                    );
                }
                whiz_end = uav_hit_pos;
                bullet.state.proj.alive = false;
                break;
            }
            let nearest = tv.min(tw).min(tp).min(tn).min(tc);
            if !nearest.is_finite() {
                break;
            }

            if tv <= tw && tv <= tp && tv <= tn && tv <= tc {
                if let Some((veh_idx, t_hit)) = best_veh
                    && let Some(vcat) = vehicle_catalog.as_deref()
                    && let Some(spec) = vcat.get(&cached_vehicles[veh_idx].spec_id)
                    && let Some(bones) = cached_vehicles[veh_idx].bones.as_ref()
                    && let Ok((_, mut vehicle)) = vehicles.get_mut(cached_vehicles[veh_idx].entity)
                {
                    let rng_u01 = next_unit_f32(&mut bullet.seed);
                    let rng_cone = [
                        next_unit_f32(&mut bullet.seed) * 2.0 - 1.0,
                        next_unit_f32(&mut bullet.seed) * 2.0 - 1.0,
                    ];
                    let outcome = resolve_small_arms_vehicle_hit(
                        spec,
                        vcat.deco_cubes(&cached_vehicles[veh_idx].spec_id),
                        &mut vehicle,
                        bones,
                        &mut bullet.state,
                        ammo,
                        seg_start,
                        seg_dir,
                        seg_len,
                        rng_u01,
                        rng_cone,
                    );
                    let frac_used = (t_hit / seg_len).clamp(0.0, 1.0) as f32;
                    remaining_dt = (remaining_dt * (1.0 - frac_used)).max(0.0);

                    match outcome {
                        Some(SmallArmsVehicleOutcome::DecoDestroyed { pos, normal, .. })
                        | Some(SmallArmsVehicleOutcome::ArmorStopped { pos, normal, .. }) => {
                            let msg = ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
                                pos: pos.to_array(),
                                normal: normal.to_array(),
                                material_class: VoxelMaterialClass::MetalArmor.wire_tag(),
                                ammo_id: ammo.ammo_id,
                                penetrated: false,
                                exit_pos: None,
                                break_block: false,
                            });
                            broadcast_within_range(
                                &mut packets,
                                pos,
                                IMPACT_BROADCAST_RANGE_M,
                                &peer_positions,
                                &msg,
                            );
                            whiz_end = pos;
                            break;
                        }
                        Some(SmallArmsVehicleOutcome::ArmorRicochet {
                            pos,
                            normal,
                            new_vel,
                            bounce_index,
                        }) => {
                            let msg = ServerMessage::WeaponBulletBounce(WeaponBulletBounceMsg {
                                pos: pos.to_array(),
                                normal: normal.to_array(),
                                new_vel: new_vel.as_vec3().to_array(),
                                material_class: VoxelMaterialClass::MetalArmor.wire_tag(),
                                ammo_id: ammo.ammo_id,
                                bounce_index,
                            });
                            broadcast_within_range(
                                &mut packets,
                                pos,
                                IMPACT_BROADCAST_RANGE_M,
                                &peer_positions,
                                &msg,
                            );
                            bullet.last_penetrated_voxel = None;
                            seg_start = pos + normal.as_dvec3() * 0.04;
                            bullet.state.proj.pos = seg_start + new_vel * f64::from(remaining_dt);
                            bullet.state.proj.prev_pos = seg_start;
                            seg_end = bullet.state.proj.pos;
                        }
                        None => break,
                    }
                } else {
                    break;
                }
            } else if tp <= tw && tp <= tn && tp <= tc {
                if let Some((p_entity, t_hit)) = best_player
                    && let Ok((_, target_owner, _, tf, med, stance, mut armor)) =
                        unseated_players.get_mut(p_entity)
                {
                    let hit_pos = seg_start + seg_dir * t_hit;
                    let foot = [tf.translation.x, tf.translation.y, tf.translation.z];
                    let s0_yaw = s0_yaw_from_mc_yaw_deg(tf.rotation.yaw());
                    let anat = posed_surface.unwrap_or_else(|| {
                        resolve_anatomical_hit_for_stance(
                            foot,
                            s0_yaw,
                            stance.controller.current,
                            hit_pos.to_array(),
                            seg_dir.as_vec3().to_array(),
                        )
                    });
                    let mut ball_input = to_medical_hit_input(
                        &bullet.state,
                        ammo,
                        anat.zone,
                        anat.surface_side,
                        anat.surface_u,
                        anat.surface_v,
                    );
                    if npc_src.is_some() {
                        ball_input.flesh_damage *= NPC_VS_PLAYER_DAMAGE_MULT;
                        ball_input.armor_damage *= NPC_VS_PLAYER_DAMAGE_MULT;
                        ball_input.fracture_chance *= NPC_VS_PLAYER_DAMAGE_MULT;
                    }
                    let rng_u01 = next_unit_f32(&mut bullet.seed);
                    let rng_ric = next_unit_f32(&mut bullet.seed);
                    let (graze_deg, surf_normal) = estimate_armor_graze_angle_deg(
                        anat.zone,
                        anat.surface_side,
                        anat.surface_u,
                        anat.surface_v,
                        s0_yaw,
                        seg_dir.as_vec3(),
                    );
                    let eval = evaluate_armored_hit_with_angle(
                        &mut armor.0,
                        ball_input,
                        graze_deg,
                        rng_ric,
                    );
                    let target_net_id = player_network_id(target_owner.0) as u32;
                    let penetrated_armor = eval.surface == ArmorSurfaceResult::PenetratedArmor;
                    let zone_hp_before = med.0.zone(anat.zone).hp;
                    let target_downed = eval.surface != ArmorSurfaceResult::RicochetedOffArmor
                        && ((anat.zone.is_vital() && eval.effective_damage >= zone_hp_before)
                            || (matches!(med.0.life_state, LifeState::Downed { .. })
                                && (anat.zone.is_vital()
                                    || eval.effective_damage >= zone_hp_before
                                    || eval.effective_damage >= 20.0))
                            || eval.effective_damage >= med.0.total_hp());

                    // Emit directional combat flinch on EVERY player bullet hit (unarmored, armor-stopped,
                    // armor-penetrated, and ricochet), scaled by hit zone so head/chest hits feel unmistakable.
                    let pellet_scale = 1.0 / f32::from(ammo.pellet_count.max(1)).sqrt();
                    let flinch_strength = match (anat.zone, eval.surface) {
                        (BodyZone::Head, ArmorSurfaceResult::RicochetedOffArmor) => 0.62,
                        (BodyZone::Head, ArmorSurfaceResult::StoppedByArmor) => 0.78,
                        (BodyZone::Head, _) => 0.95,
                        (BodyZone::Thorax | BodyZone::Stomach, ArmorSurfaceResult::RicochetedOffArmor) => 0.36,
                        (BodyZone::Thorax | BodyZone::Stomach, ArmorSurfaceResult::StoppedByArmor) => 0.52,
                        (BodyZone::Thorax | BodyZone::Stomach, _) => 0.72,
                        (_, ArmorSurfaceResult::RicochetedOffArmor | ArmorSurfaceResult::StoppedByArmor) => 0.30,
                        (_, _) => 0.46,
                    } * pellet_scale;
                    send_sector0_to_player(
                        &mut packets,
                        target_owner.0,
                        &ServerMessage::PlayerCombatFlinch(PlayerCombatFlinchMsg {
                            attacker_id: 0,
                            dir: seg_dir.as_vec3().to_array(),
                            strength_01: flinch_strength,
                            cancel_ads: anat.zone == BodyZone::Head || eval.effective_damage >= 22.0,
                        }),
                    );

                    if eval.surface != ArmorSurfaceResult::RicochetedOffArmor {
                        let unhelmeted_head_pop = bullet.head_pop_unhelmeted
                            && anat.zone == BodyZone::Head
                            && armor.0.helmet.is_none()
                            && eval.surface == ArmorSurfaceResult::Unarmored;
                        let effective_caliber_mm = if unhelmeted_head_pop {
                            eval.effective_caliber_mm.max(DISMEMBER_CALIBER_MM)
                        } else {
                            eval.effective_caliber_mm
                        };
                        med_damage.write(PlayerMedicalDamageEvent {
                            player: p_entity,
                            hit: anat,
                            damage: eval.effective_damage,
                            cause: eval.effective_cause,
                            caliber_mm: effective_caliber_mm,
                            overpressure_kpa: 0.0,
                            blast_dist_m: 100.0,
                            impulse: if anat.zone == BodyZone::Head {
                                (seg_dir.as_vec3() * 3.5 - Vec3::Y * 0.35).to_array()
                            } else {
                                (seg_dir.as_vec3() * 2.0 + Vec3::Y * 0.20).to_array()
                            },
                            ballistic_wound: Some(BallisticWoundParams {
                                bleed_chance: eval.bleed_chance,
                                fracture_chance: eval.fracture_chance,
                                rng_unit: if eval.surface == ArmorSurfaceResult::StoppedByArmor {
                                    0.99
                                } else {
                                    rng_u01
                                },
                            }),
                            shrapnel_rng_unit: None,
                        });
                    }

                    // Armored player hits use authoritative 0x3E ArmorImpactEvent (avoids duplicate sparks/metal clank).
                    if eval.surface == ArmorSurfaceResult::Unarmored {
                        if eval.effective_damage > 0.0 {
                            broadcast_within_range(
                                &mut packets,
                                hit_pos,
                                IMPACT_BROADCAST_RANGE_M,
                                &peer_positions,
                                &crate::medical_plugin::impact_cue(target_net_id, 0, 0, anat),
                            );
                        }
                        broadcast_body_bullet_impact(
                            &mut packets,
                            &peer_positions,
                            hit_pos,
                            seg_dir,
                            ammo.ammo_id,
                            eval,
                        );
                    } else if eval.surface == ArmorSurfaceResult::PenetratedArmor
                        && !eval.exit_armored
                    {
                        let exit_pos = (hit_pos + seg_dir * 0.34).to_array();
                        let exit_msg = ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
                            pos: exit_pos,
                            normal: seg_dir.as_vec3().to_array(),
                            material_class: MATERIAL_CLASS_FLESH,
                            ammo_id: ammo.ammo_id,
                            penetrated: false,
                            exit_pos: None,
                            break_block: false,
                        });
                        broadcast_within_range(
                            &mut packets,
                            hit_pos,
                            IMPACT_BROADCAST_RANGE_M,
                            &peer_positions,
                            &exit_msg,
                        );
                    }
                    broadcast_armor_impact_event(
                        &mut packets,
                        &peer_positions,
                        target_net_id,
                        anat.zone,
                        eval,
                        hit_pos,
                        surf_normal,
                    );

                    if npc_src.is_none() {
                        send_sector0_to_player(
                            &mut packets,
                            bullet.shooter_session,
                            &ServerMessage::WeaponHitFeedback(WeaponHitFeedbackMsg {
                                target_entity_id: target_net_id,
                                body_zone: anat.zone.wire_index(),
                                penetrated_armor,
                                target_downed,
                            }),
                        );
                    }
                    whiz_end = hit_pos;
                    bullet.state.proj.alive = false;
                    break;
                }
            } else if tn <= tw && tn <= tc {
                if let Some((n_entity, t_hit, posed_npc_hit)) = best_npc
                    && let Ok((_, mut npc)) = ragdoll_npcs.get_mut(n_entity)
                {
                    let hit_pos = seg_start + seg_dir * t_hit;
                    let post_step_speed = bullet.state.current_speed_mps();
                    let impact_speed = if solid_substeps == 0 && seg_len > 1e-6 {
                        let frac = (t_hit / seg_len).clamp(0.0, 1.0) as f32;
                        pre_step_speed + (post_step_speed - pre_step_speed) * frac
                    } else {
                        post_step_speed
                    };
                    let hit_range_m =
                        (bullet.state.traveled_m - (seg_len - t_hit).max(0.0) as f32).max(0.0);
                    let close_shotgun = is_12g_ammo(ammo) && hit_range_m <= CLOSE_SHOTGUN_RANGE_M;
                    let tick_upright_capsule = tick_npc_impulses
                        .get(&npc.npc_id)
                        .and_then(|s| s.upright_capsule);
                    let is_standing = matches!(npc.posture, NpcPosture::Standing | NpcPosture::Leaning)
                        || npc.is_staggering_upright()
                        || tick_upright_capsule.is_some();
                    let (anat, quadrant, body_yaw) = if let Some(exact) = posed_npc_hit {
                        (
                            exact,
                            anatomical_hit_quadrant(exact),
                            npc.lean_dir_rad + std::f32::consts::PI,
                        )
                    } else if is_standing {
                        let s0_yaw = npc_s0_yaw(npc.yaw_rad);
                        let npc_stance = if (npc.ai_flags & NPC_AI_FLAG_CROUCHING) != 0 {
                            PlayerStance::Crouching
                        } else {
                            PlayerStance::Standing
                        };
                        let anat = resolve_anatomical_hit_for_stance(
                            npc.pos.to_array(),
                            s0_yaw,
                            npc_stance,
                            hit_pos.to_array(),
                            seg_dir.as_vec3().to_array(),
                        );
                        (anat, anatomical_hit_quadrant(anat), s0_yaw)
                    } else {
                        let (anat, _) = corpse_anatomical_hit(
                            npc.pos,
                            npc.lean_dir_rad,
                            hit_pos,
                            seg_dir.as_vec3(),
                        );
                        (
                            anat,
                            anatomical_hit_quadrant(anat),
                            npc.lean_dir_rad + std::f32::consts::PI,
                        )
                    };
                    let ball_input = to_medical_hit_input(
                        &bullet.state,
                        ammo,
                        anat.zone,
                        anat.surface_side,
                        anat.surface_u,
                        anat.surface_v,
                    );
                    let horiz =
                        Vec3::new(seg_dir.x as f32, 0.0, seg_dir.z as f32).normalize_or_zero();
                    let rng_ric = next_unit_f32(&mut bullet.seed);
                    let (graze_deg, surf_normal) = estimate_armor_graze_angle_deg(
                        anat.zone,
                        anat.surface_side,
                        anat.surface_u,
                        anat.surface_v,
                        body_yaw,
                        seg_dir.as_vec3(),
                    );
                    if npc.is_dead() {
                        let eval = evaluate_armored_hit_with_angle(
                            &mut npc.armor,
                            ball_input,
                            graze_deg,
                            rng_ric,
                        );
                        // Repeated shots into a dead NPC's helmet wear it down and knock it off so
                        // follow-up headshots reliably chip & gnaw the skull underneath.
                        let mut corpse_dmg = eval.effective_damage;
                        if anat.zone == BodyZone::Head {
                            if eval.surface == ArmorSurfaceResult::StoppedByArmor {
                                if let Some(h) = npc.armor.helmet.as_mut() {
                                    h.durability = (h.durability - 24.0).max(0.0);
                                }
                                corpse_dmg = corpse_dmg.max(22.0);
                            }
                            let helmet_broken = npc
                                .armor
                                .helmet
                                .as_ref()
                                .is_some_and(|h| h.durability <= 0.0);
                            if helmet_broken || eval.surface == ArmorSurfaceResult::PenetratedArmor {
                                npc.armor.helmet = None;
                                npc.helmet_visual_id = sector0_protocol::NPC_HELMET_VISUAL_NONE;
                            }
                        }
                        let unhelmeted_head_pop = bullet.head_pop_unhelmeted
                            && anat.zone == BodyZone::Head
                            && npc.armor.helmet.is_none()
                            && eval.surface == ArmorSurfaceResult::Unarmored;
                        if eval.surface != ArmorSurfaceResult::RicochetedOffArmor
                            && corpse_dmg > 0.0
                        {
                            let _ = npc.accumulate_corpse_zone_damage(
                                anat.zone,
                                corpse_dmg,
                                eval.effective_caliber_mm,
                                ammo.pellet_count,
                                close_shotgun,
                                unhelmeted_head_pop,
                                quadrant,
                            );
                        }
                        // Repeatable finishing shot impulse (`добивание`): scales with real impact
                        // energy/momentum and accumulates same-tick multi-pellet shotgun blasts.
                        let entry = tick_npc_impulses.entry(npc.npc_id).or_insert_with(|| {
                            TickNpcImpulseState {
                                base_vel: if npc.vel.is_finite() {
                                    npc.vel
                                } else {
                                    Vec3::ZERO
                                },
                                accum_impulse: Vec3::ZERO,
                                killed_this_tick: false,
                                upright_capsule: None,
                            }
                        });
                        let kb_mode = if entry.killed_this_tick {
                            BallisticKnockbackMode::Lethal
                        } else {
                            BallisticKnockbackMode::DeadCorpse
                        };
                        let (kb_h, kb_v) =
                            compute_ballistic_knockback(ammo, impact_speed, anat.zone, kb_mode);
                        let ric_scale = if eval.surface == ArmorSurfaceResult::RicochetedOffArmor {
                            0.25
                        } else {
                            1.0
                        };
                        entry.accum_impulse += (horiz * kb_h + Vec3::Y * kb_v) * ric_scale;
                        if entry.killed_this_tick {
                            let total_imp = entry.accum_impulse.clamp_length_max(8.8);
                            npc.impulse = total_imp;
                            npc.vel = (entry.base_vel + total_imp).clamp_length_max(8.8);
                        } else {
                            let total_imp = entry.accum_impulse.with_y(0.0).clamp_length_max(2.8);
                            npc.impulse = total_imp;
                            npc.vel = (entry.base_vel.with_y(0.0) * 0.20 + total_imp * 0.35)
                                .clamp_length_max(1.2);
                        }
                        // Never let a post-mortem hit invent a fresh upright stagger on a corpse
                        // that already died without an active fall record.
                        if npc.fall.is_none() {
                            npc.fall = Some(sector0_protocol::messages::NpcFall {
                                generation: 1,
                                age_ms: u16::MAX,
                                stagger: None,
                            });
                        }
                        npc.bump_event();

                        if eval.surface == ArmorSurfaceResult::Unarmored {
                            broadcast_body_bullet_impact(
                                &mut packets,
                                &peer_positions,
                                hit_pos,
                                seg_dir,
                                ammo.ammo_id,
                                eval,
                            );
                        } else {
                            broadcast_armor_impact_event(
                                &mut packets,
                                &peer_positions,
                                npc.npc_id,
                                anat.zone,
                                eval,
                                hit_pos,
                                surf_normal,
                            );
                        }
                    } else {
                        let pre_vel = if npc.vel.is_finite() {
                            npc.vel
                        } else {
                            Vec3::ZERO
                        };
                        let upright_cap =
                            matches!(npc.posture, NpcPosture::Standing | NpcPosture::Leaning)
                                .then(|| npc.capsule_dimensions());
                        let rng_u01 = next_unit_f32(&mut bullet.seed);
                        let RagdollNpc { medical, armor, .. } = &mut *npc;
                        let eval =
                            evaluate_armored_hit_with_angle(armor, ball_input, graze_deg, rng_ric);
                        let unhelmeted_head_pop = bullet.head_pop_unhelmeted
                            && anat.zone == BodyZone::Head
                            && armor.helmet.is_none()
                            && eval.surface == ArmorSurfaceResult::Unarmored;
                        let eff_caliber_mm = if unhelmeted_head_pop {
                            eval.effective_caliber_mm.max(DISMEMBER_CALIBER_MM)
                        } else {
                            eval.effective_caliber_mm
                        };
                        let outcome = if eval.surface == ArmorSurfaceResult::RicochetedOffArmor {
                            sector0_medical::MedicalDamageOutcome {
                                life_state: medical.life_state,
                                ragdoll: None,
                                spawn_blood_pool: false,
                            }
                        } else {
                            apply_anatomical_damage_with_params(
                                medical,
                                anat,
                                eval.effective_damage,
                                eval.effective_cause,
                                eff_caliber_mm,
                                0.0,
                                100.0,
                                if eval.surface == ArmorSurfaceResult::StoppedByArmor {
                                    0.99
                                } else {
                                    rng_u01
                                },
                                Some(BallisticWoundParams {
                                    bleed_chance: eval.bleed_chance,
                                    fracture_chance: eval.fracture_chance,
                                    rng_unit: if eval.surface == ArmorSurfaceResult::StoppedByArmor
                                    {
                                        0.99
                                    } else {
                                        rng_u01
                                    },
                                }),
                            )
                        };
                        let hit_rel_y = (hit_pos.y - npc.pos.y) as f32;
                        let was_crouching = (npc.ai_flags & NPC_AI_FLAG_CROUCHING) != 0;
                        npc.record_hit_context(anat.zone, horiz, false);
                        npc.record_hit_extra(hit_rel_y, ammo.caliber_mm(), was_crouching);
                        let incapacitated = outcome.life_state != LifeState::Alive;
                        let kb_mode = if incapacitated {
                            BallisticKnockbackMode::Lethal
                        } else {
                            BallisticKnockbackMode::NonLethal
                        };
                        let (kb_h, kb_v) =
                            compute_ballistic_knockback(ammo, impact_speed, anat.zone, kb_mode);
                        let ric_scale = if eval.surface == ArmorSurfaceResult::RicochetedOffArmor {
                            0.25
                        } else {
                            1.0
                        };
                        let entry = tick_npc_impulses.entry(npc.npc_id).or_insert_with(|| {
                            TickNpcImpulseState {
                                base_vel: pre_vel,
                                accum_impulse: Vec3::ZERO,
                                killed_this_tick: false,
                                upright_capsule: upright_cap,
                            }
                        });
                        entry.accum_impulse += (horiz * kb_h + Vec3::Y * kb_v) * ric_scale;
                        if incapacitated {
                            entry.killed_this_tick = true;
                        }
                        let max_len = if entry.killed_this_tick { 8.8 } else { 3.8 };
                        let total_imp = entry.accum_impulse.clamp_length_max(max_len);
                        npc.impulse = total_imp;
                        // Preserve 100% running momentum on lethal hit for Bodycam stagger-run & sprint face-plant.
                        npc.vel = (entry.base_vel + total_imp).clamp_length_max(max_len);
                        if outcome.life_state != LifeState::Alive {
                            npc.lean_dir_rad = angle_of_xz(horiz);
                        }
                        npc.sync_posture_from_medical();
                        // Strict dead-only mutilation: apply ONLY once the lethal shot has killed the NPC.
                        if npc.is_dead() {
                            if let Some(DismembermentKind::ZoneDestroyed(dz)) = outcome.ragdoll {
                                let _ = npc.apply_dead_mutilation(
                                    dz,
                                    MUTILATION_STAGE_DESTROYED,
                                    Some(quadrant),
                                );
                            }
                            if eval.surface != ArmorSurfaceResult::RicochetedOffArmor
                                && eval.effective_damage > 0.0
                            {
                                let _ = npc.accumulate_corpse_zone_damage(
                                    anat.zone,
                                    eval.effective_damage,
                                    eval.effective_caliber_mm,
                                    ammo.pellet_count,
                                    close_shotgun,
                                    unhelmeted_head_pop,
                                    quadrant,
                                );
                            }
                        }
                        if outcome.life_state == LifeState::Alive {
                            npc.brain.last_attacker_team_id =
                                Some(npc_src.map_or(TEAM_FRIENDLY, |s| s.team_id));
                            npc.notify_incoming_fire(hit_pos - seg_dir * 10.0);
                        }
                        npc.bump_event();

                        if eval.surface == ArmorSurfaceResult::Unarmored {
                            broadcast_body_bullet_impact(
                                &mut packets,
                                &peer_positions,
                                hit_pos,
                                seg_dir,
                                ammo.ammo_id,
                                eval,
                            );
                        } else {
                            if eval.surface == ArmorSurfaceResult::PenetratedArmor
                                && !eval.exit_armored
                            {
                                let exit_pos = (hit_pos + seg_dir * 0.34).to_array();
                                let exit_msg =
                                    ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
                                        pos: exit_pos,
                                        normal: seg_dir.as_vec3().to_array(),
                                        material_class: MATERIAL_CLASS_FLESH,
                                        ammo_id: ammo.ammo_id,
                                        penetrated: false,
                                        exit_pos: None,
                                        break_block: false,
                                    });
                                broadcast_within_range(
                                    &mut packets,
                                    hit_pos,
                                    IMPACT_BROADCAST_RANGE_M,
                                    &peer_positions,
                                    &exit_msg,
                                );
                            }
                            broadcast_armor_impact_event(
                                &mut packets,
                                &peer_positions,
                                npc.npc_id,
                                anat.zone,
                                eval,
                                hit_pos,
                                surf_normal,
                            );
                        }

                        if npc_src.is_none() {
                            send_sector0_to_player(
                                &mut packets,
                                bullet.shooter_session,
                                &ServerMessage::WeaponHitFeedback(WeaponHitFeedbackMsg {
                                    target_entity_id: npc.npc_id,
                                    body_zone: anat.zone.wire_index(),
                                    penetrated_armor: eval.surface
                                        == ArmorSurfaceResult::PenetratedArmor,
                                    target_downed: outcome.life_state != LifeState::Alive,
                                }),
                            );
                        }
                    }
                    whiz_end = hit_pos;
                    bullet.state.proj.alive = false;
                    break;
                }
            } else if tc <= tw {
                if let Some((c_entity, t_hit, posed_corpse_hit)) = best_corpse
                    && let Ok((_, mut corpse)) = player_corpses.get_mut(c_entity)
                {
                    let hit_pos = seg_start + seg_dir * t_hit;
                    let corpse_pos = DVec3::new(corpse.pos.x, corpse.pos.y, corpse.pos.z);
                    let (anat, quadrant) = if let Some(exact) = posed_corpse_hit {
                        (exact, exact.surface_side)
                    } else {
                        corpse_anatomical_hit(
                            corpse_pos,
                            corpse.lean_dir_rad,
                            hit_pos,
                            seg_dir.as_vec3(),
                        )
                    };
                    let ball_input = to_medical_hit_input(
                        &bullet.state,
                        ammo,
                        anat.zone,
                        anat.surface_side,
                        anat.surface_u,
                        anat.surface_v,
                    );
                    let rng_ric = next_unit_f32(&mut bullet.seed);
                    let (graze_deg, surf_normal) = estimate_armor_graze_angle_deg(
                        anat.zone,
                        anat.surface_side,
                        anat.surface_u,
                        anat.surface_v,
                        corpse.lean_dir_rad + std::f32::consts::PI,
                        seg_dir.as_vec3(),
                    );
                    let eval = evaluate_armored_hit_with_angle(
                        &mut corpse.armor,
                        ball_input,
                        graze_deg,
                        rng_ric,
                    );
                    if eval.surface == ArmorSurfaceResult::Unarmored {
                        broadcast_body_bullet_impact(
                            &mut packets,
                            &peer_positions,
                            hit_pos,
                            seg_dir,
                            ammo.ammo_id,
                            eval,
                        );
                    } else {
                        broadcast_armor_impact_event(
                            &mut packets,
                            &peer_positions,
                            corpse.owner_entity_id,
                            anat.zone,
                            eval,
                            hit_pos,
                            surf_normal,
                        );
                    }
                    let post_step_speed = bullet.state.current_speed_mps();
                    let impact_speed = if solid_substeps == 0 && seg_len > 1e-6 {
                        let frac = (t_hit / seg_len).clamp(0.0, 1.0) as f32;
                        pre_step_speed + (post_step_speed - pre_step_speed) * frac
                    } else {
                        post_step_speed
                    };
                    let hit_range_m =
                        (bullet.state.traveled_m - (seg_len - t_hit).max(0.0) as f32).max(0.0);
                    let close_shotgun = is_12g_ammo(ammo) && hit_range_m <= CLOSE_SHOTGUN_RANGE_M;
                    let (kb_h, kb_v) = compute_ballistic_knockback(
                        ammo,
                        impact_speed,
                        anat.zone,
                        BallisticKnockbackMode::DeadCorpse,
                    );
                    let horiz =
                        Vec3::new(seg_dir.x as f32, 0.0, seg_dir.z as f32).normalize_or_zero();
                    let ric_scale = if eval.surface == ArmorSurfaceResult::RicochetedOffArmor {
                        0.25
                    } else {
                        1.0
                    };
                    let imp = ((horiz * kb_h + Vec3::Y * kb_v) * ric_scale).to_array();
                    let head_pop = bullet.head_pop_unhelmeted
                        && anat.zone == BodyZone::Head
                        && corpse.armor.helmet.is_none()
                        && eval.surface == ArmorSurfaceResult::Unarmored;
                    let dmg = if eval.surface == ArmorSurfaceResult::RicochetedOffArmor {
                        0.0
                    } else {
                        eval.effective_damage
                    };
                    let pm_upd = apply_corpse_ballistic_damage(
                        &mut corpse,
                        anat.zone,
                        dmg,
                        eval.effective_caliber_mm,
                        close_shotgun,
                        head_pop,
                        quadrant,
                        imp,
                    )
                    .or_else(|| apply_corpse_kinetic_impulse(&mut corpse, imp));
                    if let Some(upd) = pm_upd {
                        broadcast_within_range(
                            &mut packets,
                            hit_pos,
                            IMPACT_BROADCAST_RANGE_M,
                            &peer_positions,
                            &crate::medical_plugin::impact_cue(
                                corpse.owner_entity_id,
                                corpse.corpse_id,
                                upd.event_seq,
                                anat,
                            ),
                        );
                        broadcast_within_range(
                            &mut packets,
                            hit_pos,
                            IMPACT_BROADCAST_RANGE_M,
                            &peer_positions,
                            &ServerMessage::CorpsePostMortemUpdate(upd),
                        );
                    }
                    whiz_end = hit_pos;
                    bullet.state.proj.alive = false;
                    break;
                }
            } else if let Some(vhit) = best_voxel {
                let hit_bpos = BlockPos::new(vhit.voxel[0], vhit.voxel[1], vhit.voxel[2]);
                let hit_state_id = dim_view
                    .as_ref()
                    .and_then(|dv| dv.block(hit_bpos).ok())
                    .filter(|&st| st != BlockStateId::AIR);
                let hit_entry = match (hit_state_id, world_access.blocks.as_deref()) {
                    (Some(st), Some(blocks_ref)) => blocks_ref.0.owner(st),
                    _ => None,
                };
                let hit_path = hit_entry.map(|e| e.identifier.path());
                let chord_m = vhit.chord_m;
                let pen_chord_m = effective_pen_chord_m(&vhit, hit_path);
                let post_step_speed = bullet.state.current_speed_mps();
                let impact_speed = if solid_substeps == 0 && seg_len > 1e-6 {
                    let frac = (vhit.dist / seg_len).clamp(0.0, 1.0) as f32;
                    pre_step_speed + (post_step_speed - pre_step_speed) * frac
                } else {
                    post_step_speed
                };
                let hit_range_m =
                    (bullet.state.traveled_m - (seg_len - vhit.dist).max(0.0) as f32).max(0.0);
                let rng_u01 = next_unit_f32(&mut bullet.seed);
                let rng_cone = [
                    next_unit_f32(&mut bullet.seed) * 2.0 - 1.0,
                    next_unit_f32(&mut bullet.seed) * 2.0 - 1.0,
                ];
                let outcome = resolve_voxel_impact(
                    &mut bullet.state,
                    ammo,
                    vhit.material,
                    vhit.normal.as_dvec3(),
                    pen_chord_m,
                    rng_u01,
                    rng_cone,
                );

                // Ballistic door/trapdoor/fence-gate breaching & wooden door destruction.
                if let (
                    Some(dv),
                    Some(blocks_ref),
                    Some(dim),
                    Some(state_id),
                    Some(entry),
                    Some(door_map),
                ) = (
                    dim_view.as_ref(),
                    world_access.blocks.as_deref(),
                    dim_entity,
                    hit_state_id,
                    hit_entry,
                    world_access.door_integrity.as_deref_mut(),
                ) && is_breachable_door_path(entry.identifier.path())
                {
                    let path = entry.identifier.path();
                    let lower_pos =
                        crate::interact_plugin::door_lower_pos(entry, state_id, hit_bpos);
                    let dmg = compute_door_ballistic_damage(ammo, impact_speed);
                    let is_12g = is_12g_ammo(ammo);
                    let is_slug = is_12g_slug(ammo);
                    let is_heavy_non_shotgun = !is_12g && ammo.projectile_caliber_mm() >= 12.0;
                    let latch_hit =
                        crate::interact_plugin::is_door_latch_hit(entry, state_id, lower_pos, vhit.pos);

                    let integrity = door_map
                        .0
                        .entry(lower_pos)
                        .or_insert_with(|| crate::interact_plugin::door_default_integrity(path));
                    if integrity.is_metal {
                        if is_heavy_non_shotgun {
                            integrity.hp -= dmg;
                        }
                        if latch_hit && (is_heavy_non_shotgun || (is_slug && hit_range_m < 6.0)) {
                            integrity.latch_hp -= dmg * if is_slug { 1.8 } else { 1.0 };
                        }
                    } else {
                        integrity.hp -= dmg;
                        if latch_hit {
                            integrity.latch_hp -= dmg * if is_12g { 1.8 } else { 1.0 };
                        }
                    }

                    let door_destroyed = integrity.hp <= 0.0;
                    let latch_blown = !door_destroyed && integrity.latch_hp <= 0.0;

                    if door_destroyed {
                        let mut halves: [(BlockPos, BlockStateId); 2] =
                            [(hit_bpos, state_id), (hit_bpos, BlockStateId::AIR)];
                        let mut half_count = 1usize;
                        if path.ends_with("_door") {
                            let lower_state = dv.block(lower_pos).unwrap_or(BlockStateId::AIR);
                            let upper_pos = BlockPos::new(lower_pos.x, lower_pos.y + 1, lower_pos.z);
                            let upper_state = dv.block(upper_pos).unwrap_or(BlockStateId::AIR);
                            half_count = 0;
                            if lower_state != BlockStateId::AIR
                                && blocks_ref
                                    .0
                                    .owner(lower_state)
                                    .is_some_and(|o| o.identifier == entry.identifier)
                            {
                                halves[half_count] = (lower_pos, lower_state);
                                half_count += 1;
                            }
                            if upper_state != BlockStateId::AIR
                                && blocks_ref
                                    .0
                                    .owner(upper_state)
                                    .is_some_and(|o| o.identifier == entry.identifier)
                            {
                                halves[half_count] = (upper_pos, upper_state);
                                half_count += 1;
                            }
                            if half_count == 0 {
                                halves[0] = (hit_bpos, state_id);
                                half_count = 1;
                            }
                        }
                        for &(bpos, half_state) in &halves[..half_count] {
                            let coords = [bpos.x, bpos.y, bpos.z];
                            if let Some(j) = world_access.journal.as_deref_mut() {
                                j.0.record_block(coords, u32::from(half_state.number()));
                            }
                            local_broken.insert(coords);
                            if let Some(tb) = world_access.tick_broken.as_deref_mut() {
                                tb.0.insert(coords);
                            }
                            world_access.sets.write(BlockSetRequest {
                                dimension: dim,
                                pos: bpos,
                                new_state: BlockStateId::AIR,
                                flags: BlockUpdateFlags::CLIENTS,
                                recursion_left: 0,
                            });
                            broadcast_level_event_within_range(
                                &mut packets,
                                &peer_positions,
                                bpos,
                                LEVEL_EVENT_BLOCK_BREAK,
                                i32::from(half_state.number()),
                                DOOR_SOUND_BROADCAST_RANGE_M,
                            );
                        }
                        door_map.0.remove(&lower_pos);
                        if let Some(bus) = acoustic_bus.as_deref_mut() {
                            bus.push_sound(AiSoundEvent {
                                pos: DVec3::new(
                                    f64::from(hit_bpos.x) + 0.5,
                                    f64::from(hit_bpos.y) + 0.5,
                                    f64::from(hit_bpos.z) + 0.5,
                                ),
                                kind: AiSoundKind::DoorToggle,
                                source_team_id: Some(npc_src.map_or(TEAM_FRIENDLY, |s| s.team_id)),
                                source_entity: Some(
                                    npc_src.map_or(bullet.shooter, |s| s.npc_entity),
                                ),
                                base_range_m: DOOR_BREACH_AI_SOUND_RANGE_M,
                            });
                        }
                    } else if latch_blown {
                        let is_currently_open = entry
                            .value_of(state_id, "open")
                            .is_some_and(|v| v.renders_to("true"));
                        if !is_currently_open
                            && breached_doors.insert(lower_pos)
                            && crate::interact_plugin::toggle_door_pair(
                                dv,
                                blocks_ref,
                                dim,
                                hit_bpos,
                                state_id,
                                entry,
                                true,
                                &mut world_access.sets,
                            )
                        {
                            let sound_ev = if path.ends_with("_door") {
                                crate::interact_plugin::door_sound_event(path, true)
                            } else if path.ends_with("_trapdoor") {
                                crate::interact_plugin::trapdoor_sound_event(path, true)
                            } else {
                                LEVEL_EVENT_FENCE_GATE_OPEN
                            };
                            broadcast_level_event_within_range(
                                &mut packets,
                                &peer_positions,
                                hit_bpos,
                                sound_ev,
                                0,
                                DOOR_SOUND_BROADCAST_RANGE_M,
                            );
                            broadcast_level_event_within_range(
                                &mut packets,
                                &peer_positions,
                                hit_bpos,
                                LEVEL_EVENT_BLOCK_BREAK,
                                i32::from(state_id.number()),
                                DOOR_SOUND_BROADCAST_RANGE_M,
                            );
                            if let Some(bus) = acoustic_bus.as_deref_mut() {
                                bus.push_sound(AiSoundEvent {
                                    pos: DVec3::new(
                                        f64::from(hit_bpos.x) + 0.5,
                                        f64::from(hit_bpos.y) + 0.5,
                                        f64::from(hit_bpos.z) + 0.5,
                                    ),
                                    kind: AiSoundKind::DoorToggle,
                                    source_team_id: Some(
                                        npc_src.map_or(TEAM_FRIENDLY, |s| s.team_id),
                                    ),
                                    source_entity: Some(
                                        npc_src.map_or(bullet.shooter, |s| s.npc_entity),
                                    ),
                                    base_range_m: DOOR_BREACH_AI_SOUND_RANGE_M,
                                });
                            }
                        }
                    }
                }

                let frac_used = (vhit.dist / seg_len).clamp(0.0, 1.0) as f32;
                remaining_dt = (remaining_dt * (1.0 - frac_used)).max(0.0);

                match outcome {
                    MaterialImpactOutcome::Stopped => {
                        let msg = ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
                            pos: vhit.pos.to_array(),
                            normal: vhit.normal.to_array(),
                            material_class: vhit.material.wire_tag(),
                            ammo_id: ammo.ammo_id,
                            penetrated: false,
                            exit_pos: None,
                            break_block: false,
                        });
                        broadcast_within_range(
                            &mut packets,
                            vhit.pos,
                            160.0,
                            &peer_positions,
                            &msg,
                        );
                        whiz_end = vhit.pos;
                        break;
                    }
                    MaterialImpactOutcome::Penetrated {
                        exit_vel,
                        break_block,
                        ..
                    } => {
                        let exit_pos = vhit.pos + seg_dir * f64::from(chord_m);
                        if break_block && local_broken.insert(vhit.voxel) {
                            broken_glass_blocks.push(vhit.voxel);
                            if let Some(bus) = acoustic_bus.as_deref_mut() {
                                bus.push_sound(AiSoundEvent {
                                    pos: DVec3::new(
                                        f64::from(vhit.voxel[0]) + 0.5,
                                        f64::from(vhit.voxel[1]) + 0.5,
                                        f64::from(vhit.voxel[2]) + 0.5,
                                    ),
                                    kind: AiSoundKind::GlassBreak,
                                    source_team_id: Some(
                                        npc_src.map_or(TEAM_FRIENDLY, |s| s.team_id),
                                    ),
                                    source_entity: Some(
                                        npc_src.map_or(bullet.shooter, |s| s.npc_entity),
                                    ),
                                    base_range_m: GLASS_BREAK_AI_SOUND_RANGE_M,
                                });
                            }
                        }
                        let is_foliage = vhit.material == VoxelMaterialClass::Foliage;
                        if is_foliage {
                            foliage_passes += 1;
                        } else {
                            solid_substeps += 1;
                        }
                        if !is_foliage || foliage_passes <= 2 {
                            let msg = ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
                                pos: vhit.pos.to_array(),
                                normal: vhit.normal.to_array(),
                                material_class: vhit.material.wire_tag(),
                                ammo_id: ammo.ammo_id,
                                penetrated: true,
                                exit_pos: if is_foliage {
                                    None
                                } else {
                                    Some(exit_pos.to_array())
                                },
                                break_block,
                            });
                            broadcast_within_range(
                                &mut packets,
                                vhit.pos,
                                IMPACT_BROADCAST_RANGE_M,
                                &peer_positions,
                                &msg,
                            );
                        }
                        let exit_dir = exit_vel.normalize_or_zero();
                        bullet.last_penetrated_voxel = Some(vhit.voxel);
                        seg_start = exit_pos + exit_dir * 0.01;
                        bullet.state.proj.pos = seg_start + exit_vel * f64::from(remaining_dt);
                        bullet.state.proj.prev_pos = seg_start;
                        seg_end = bullet.state.proj.pos;
                    }
                    MaterialImpactOutcome::Ricochet { new_vel, .. } => {
                        solid_substeps += 1;
                        let msg = ServerMessage::WeaponBulletBounce(WeaponBulletBounceMsg {
                            pos: vhit.pos.to_array(),
                            normal: vhit.normal.to_array(),
                            new_vel: new_vel.as_vec3().to_array(),
                            material_class: vhit.material.wire_tag(),
                            ammo_id: ammo.ammo_id,
                            bounce_index: bullet.state.bounces_used,
                        });
                        broadcast_within_range(
                            &mut packets,
                            vhit.pos,
                            160.0,
                            &peer_positions,
                            &msg,
                        );
                        bullet.last_penetrated_voxel = None;
                        seg_start = vhit.pos + vhit.normal.as_dvec3() * 0.03;
                        bullet.state.proj.pos = seg_start + new_vel * f64::from(remaining_dt);
                        bullet.state.proj.prev_pos = seg_start;
                        seg_end = bullet.state.proj.pos;
                    }
                }
            }
        }

        let end_pos = if bullet.state.proj.alive {
            bullet.state.proj.pos
        } else {
            whiz_end
        };
        if let Some(ripples) = smoke_ripples.as_deref_mut() {
            ripples.push_streak(tick_origin, end_pos);
        }
        if let Some(bus) = acoustic_bus.as_deref_mut() {
            let shooter_team_id = npc_src.map_or(TEAM_FRIENDLY, |src| src.team_id);
            let shooter_entity = Some(npc_src.map_or(bullet.shooter, |src| src.npc_entity));
            bus.push_bullet_segment(BulletWhizSegment {
                start: tick_origin,
                end: end_pos,
                shooter_team_id,
                shooter_entity,
            });
        }
        if !bullet.state.proj.alive || bullet.age_s >= bullet.max_age_s {
            commands.entity(bullet_entity).despawn();
        }
    }

    if !spawned_uav_fragments.is_empty()
        && let Some(active_projs) = uav_access.active_projectiles.as_deref_mut()
    {
        enforce_fragment_pool_cap(&mut active_projs.0, spawned_uav_fragments.len());
        active_projs
            .0
            .extend(spawned_uav_fragments.into_iter().take(MAX_ACTIVE_FRAGMENTS));
    }

    // Flush shattered glass blocks through BlockSetRequest + restore journal + LevelEvent(2001).
    if !broken_glass_blocks.is_empty()
        && let Some(dim) = dim_entity
    {
        for pos in broken_glass_blocks {
            let bpos = BlockPos::new(pos[0], pos[1], pos[2]);
            if let Some(dv) = dim_view.as_ref()
                && let Ok(old_state) = dv.block(bpos)
                && old_state != BlockStateId::AIR
            {
                if let Some(j) = world_access.journal.as_deref_mut() {
                    j.0.record_block(pos, u32::from(old_state.number()));
                }
                broadcast_level_event_within_range(
                    &mut packets,
                    &peer_positions,
                    bpos,
                    LEVEL_EVENT_BLOCK_BREAK,
                    i32::from(old_state.number()),
                    DOOR_SOUND_BROADCAST_RANGE_M,
                );
            }
            if let Some(tb) = world_access.tick_broken.as_deref_mut() {
                tb.0.insert(pos);
            }
            world_access.sets.write(BlockSetRequest {
                dimension: dim,
                pos: bpos,
                new_state: BlockStateId::AIR,
                flags: BlockUpdateFlags::CLIENTS,
                recursion_left: 0,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_app::Update;
    use bevy_ecs::message::Messages;
    use bevy_ecs::system::RunSystemOnce;
    use mcrs_minecraft_engine_item::{ItemAppExt, ItemPlugin};
    use mcrs_minecraft_engine_registries::test_item_table;
    use mcrs_minecraft_engine_world::entity::physics::Rotation;
    use mcrs_minecraft_game_mode::GameMode;
    use mcrs_minecraft_protocol::packets::common;
    use mcrs_minecraft_protocol::packets::table::row_of;
    use mcrs_minecraft_protocol::{Decode, VarInt};
    use mcrs_minecraft_protocol_game::table::game_clientbound;
    use mcrs_minecraft_resource::rl;
    use sector0_medical::BodyZone;
    use sector0_protocol::decode_server;
    use sector0_weapons::{AmmoBoxStack, MagazineStack};

    use crate::weapon_items::{
        AMMO_ID_545_BS, AMMO_ID_545_PP, ITEM_ID_AMMO_BOX_545, ITEM_ID_GRIP_RK1_VERT,
        ITEM_ID_MAG_AK12_30, ITEM_ID_OPTIC_1P87, ITEM_ID_OPTIC_EOTECH_EXPS3, build_ammo_box_stack,
        build_magazine_stack, build_weapon_stack, read_slot_ammo_box,
    };

    struct MapVoxelQuery {
        voxels: HashMap<[i32; 3], VoxelMaterialClass>,
    }

    impl MapVoxelQuery {
        fn new() -> Self {
            Self {
                voxels: HashMap::new(),
            }
        }

        fn set(&mut self, pos: [i32; 3], mat: VoxelMaterialClass) {
            self.voxels.insert(pos, mat);
        }
    }

    impl SmallArmsVoxelQuery for MapVoxelQuery {
        fn sample_ballistic(&self, pos: [i32; 3]) -> Option<(VoxelMaterialClass, f32)> {
            self.voxels.get(&pos).copied().map(|m| (m, 1.0))
        }
    }

    fn decode_outbound_sector0(app: &mut App) -> Vec<ServerMessage> {
        let custom_payload_id = row_of(game_clientbound::NAMES, "custom_payload").unwrap();
        let mut msgs = app
            .world_mut()
            .resource_mut::<Messages<OutboundPlayerPacket>>();
        let mut out = Vec::new();
        for pkt in msgs.drain() {
            if let mcrs_minecraft_engine_shared::PacketPayload::OwnEntityState(bytes) = &pkt.data {
                let mut slice: &[u8] = bytes.as_ref();
                if let Ok(id) = VarInt::decode(&mut slice)
                    && id.0 == custom_payload_id
                    && let Ok(common::clientbound::Payload::Raw(raw)) =
                        common::clientbound::Payload::decode(&mut slice)
                    && raw.channel == rl!("sector0:v1")
                    && let Ok(s0) = decode_server(raw.data.0.0)
                {
                    out.push(s0);
                }
            }
        }
        out
    }

    fn setup_inventory_test_app() -> (App, Entity, PlayerSession) {
        let mut app = App::new();
        app.add_plugins(ItemPlugin::default().in_schedule(Update));
        let source = app
            .allocate_request_source()
            .expect("allocate request source");
        app.insert_resource(EquipmentRequestSource(source));
        app.insert_resource(test_item_table());
        app.insert_resource(WeaponServerRegistry::load_default());
        app.init_resource::<WeaponSimClock>();
        app.add_message::<Sector0ClientPacket>();
        app.add_message::<OutboundPlayerPacket>();
        app.add_message::<PlayerMedicalDamageEvent>();
        app.add_message::<BlockSetRequest>();
        app.add_message::<ExplosionRequest>();
        app.finish();
        app.cleanup();

        let session = PlayerSession(10);
        let player = app
            .world_mut()
            .spawn((
                Player,
                Owner(session),
                Transform {
                    translation: BevyDVec3::new(0.5, 0.0, 0.5),
                    rotation: Rotation::new(180.0, 0.0), // Facing -Z
                },
                Slots::new(36),
                Selected(0),
                PlayerGameMode(GameMode::Survival),
                PlayerMedical::default(),
                PlayerPostureState::default(),
                PlayerWeaponRuntime::default(),
                PlayerStanceServerState::default(),
                PlayerArmorLoadout::default(),
                Pose::Standing,
            ))
            .id();
        (app, player, session)
    }

    #[test]
    fn attach_swap_succeeds_at_full_inventory_by_swapping_into_vacated_slot() {
        let (mut app, player, session) = setup_inventory_test_app();
        let catalog = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();

        // Fill ALL 36 inventory slots (0 = AK-12 with 1P87, 1 = EOTech EXPS3, 2..36 = filler grips).
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<ItemTable>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(player).expect("player");
                    let mut ak12 = WeaponInstanceState::from_catalog_default(
                        &catalog,
                        ITEM_ID_AK12_2023,
                        Some(AMMO_ID_545_PP),
                    )
                    .expect("ak12");
                    ak12.attachments[AttachSlotKind::Optic.index()] =
                        Some(ITEM_ID_OPTIC_1P87.to_owned());
                    let ak_stack = build_weapon_stack(&ak12, next_item_nonce(), &table).unwrap();
                    assert!(replace_slot_stack(
                        player,
                        0,
                        Some((ak_stack, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands
                    ));

                    let eotech = build_attachment_stack(
                        ITEM_ID_OPTIC_EOTECH_EXPS3,
                        next_item_nonce(),
                        &table,
                    )
                    .unwrap();
                    assert!(replace_slot_stack(
                        player,
                        1,
                        Some((eotech, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands
                    ));

                    for slot in 2..36u16 {
                        let filler = build_attachment_stack(
                            ITEM_ID_GRIP_RK1_VERT,
                            next_item_nonce(),
                            &table,
                        )
                        .unwrap();
                        assert!(replace_slot_stack(
                            player,
                            slot,
                            Some((filler, 1)),
                            gm,
                            true,
                            false,
                            Some(eq_src.0),
                            &mut commands
                        ));
                    }
                },
            )
            .unwrap();
        app.update();

        // Confirm all 36 slots are occupied.
        let occupied_count = app
            .world()
            .get::<Slots>(player)
            .expect("slots")
            .occupied()
            .count();
        assert_eq!(occupied_count, 36);

        // 1) Detaching (-1) at full 36/36 inventory MUST fail with REJECT_INVENTORY_FULL.
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::WeaponAttachSwapRequest(WeaponAttachSwapRequestMsg {
                    weapon_slot: 0,
                    slot_kind: AttachSlotKind::Optic.wire_tag(),
                    target_inv_slot: -1,
                }),
            });
        app.world_mut()
            .run_system_cached(process_weapon_client_packets)
            .unwrap();
        app.update();

        let detach_msgs = decode_outbound_sector0(&mut app);
        assert!(
            detach_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponStateSync(s) if s.reject_reason == REJECT_INVENTORY_FULL
            )),
            "expected REJECT_INVENTORY_FULL on detach with full inventory"
        );

        // 2) Swapping slot 0's 1P87 with slot 1's EOTech MUST succeed atomically at 36/36 full inventory!
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::WeaponAttachSwapRequest(WeaponAttachSwapRequestMsg {
                    weapon_slot: 0,
                    slot_kind: AttachSlotKind::Optic.wire_tag(),
                    target_inv_slot: 1,
                }),
            });
        app.world_mut()
            .run_system_cached(process_weapon_client_packets)
            .unwrap();
        app.update();

        let swap_msgs = decode_outbound_sector0(&mut app);
        assert!(
            swap_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponStateSync(s)
                    if s.reject_reason == REJECT_NONE
                    && s.equipped_attachments[AttachSlotKind::Optic.index()] == ITEM_ID_OPTIC_EOTECH_EXPS3
            )),
            "expected WeaponStateSync confirming EOTech equipped"
        );

        // Verify slot 0 weapon has EOTech and slot 1 received the vacated 1P87.
        let (rifle_optic, slot1_att) = app
            .world_mut()
            .run_system_once(
                move |players: Query<&Slots>,
                      cd: Query<&CustomData>,
                      reg: Res<WeaponServerRegistry>| {
                    let slots = players.get(player).unwrap();
                    let (w, _) = read_slot_weapon(slots, 0, &cd, reg.catalog()).unwrap();
                    let (att, _) = read_slot_attachment(slots, 1, &cd, reg.catalog()).unwrap();
                    (
                        w.attachment_id(AttachSlotKind::Optic).map(str::to_owned),
                        att,
                    )
                },
            )
            .unwrap();
        assert_eq!(rifle_optic.as_deref(), Some(ITEM_ID_OPTIC_EOTECH_EXPS3));
        assert_eq!(slot1_att, ITEM_ID_OPTIC_1P87);
    }

    #[test]
    fn creative_catalog_attach_swap_mounts_without_bag_items_and_survival_rejects() {
        let (mut app, player, session) = setup_inventory_test_app();
        let catalog = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();

        let sorted_compat = |slot_kind: AttachSlotKind| -> Vec<String> {
            let wdef = catalog.weapon(ITEM_ID_AK12_2023).expect("ak12 def");
            let iface = wdef.slot_interfaces.for_slot(slot_kind);
            let mut ids: Vec<String> = catalog
                .attachments
                .iter()
                .filter(|a| a.slot == slot_kind && !iface.is_empty() && a.mount_interface == iface)
                .map(|a| a.id.clone())
                .collect();
            ids.sort();
            ids
        };
        let optics = sorted_compat(AttachSlotKind::Optic);
        let muzzles = sorted_compat(AttachSlotKind::Muzzle);
        let mags = sorted_compat(AttachSlotKind::Mag);
        assert!(!optics.is_empty() && muzzles.len() >= 2 && !mags.is_empty());

        // Equip stock AK-12 in slot 0 with NO attachments anywhere in inventory.
        let catalog_init = catalog.clone();
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<ItemTable>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(player).expect("player");
                    let ak12 = WeaponInstanceState::from_catalog_default(
                        &catalog_init,
                        ITEM_ID_AK12_2023,
                        Some(AMMO_ID_545_PP),
                    )
                    .expect("ak12");
                    let ak_stack = build_weapon_stack(&ak12, next_item_nonce(), &table).unwrap();
                    assert!(replace_slot_stack(
                        player,
                        0,
                        Some((ak_stack, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands
                    ));
                },
            )
            .unwrap();
        app.update();

        let send_swap = |app: &mut App, slot_kind: AttachSlotKind, target_inv_slot: i8| {
            app.world_mut()
                .resource_mut::<Messages<Sector0ClientPacket>>()
                .write(Sector0ClientPacket {
                    entity: player,
                    session,
                    message: ClientMessage::WeaponAttachSwapRequest(WeaponAttachSwapRequestMsg {
                        weapon_slot: 0,
                        slot_kind: slot_kind.wire_tag(),
                        target_inv_slot,
                    }),
                });
            app.world_mut()
                .run_system_cached(process_weapon_client_packets)
                .unwrap();
            app.update();
            decode_outbound_sector0(app)
        };

        let read_ak12 = |app: &mut App| -> WeaponInstanceState {
            app.world_mut()
                .run_system_once(
                    move |players: Query<&Slots>,
                          cd: Query<&CustomData>,
                          reg: Res<WeaponServerRegistry>| {
                        let slots = players.get(player).unwrap();
                        read_slot_weapon(slots, 0, &cd, reg.catalog()).unwrap().0
                    },
                )
                .unwrap()
        };

        // 1) Survival MUST reject catalog index (`<= -2`) with REJECT_INVALID_SLOT.
        let surv_msgs = send_swap(&mut app, AttachSlotKind::Optic, -2);
        assert!(
            surv_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponStateSync(s) if s.reject_reason == REJECT_INVALID_SLOT
            )),
            "Survival mode must reject target_inv_slot <= -2 with REJECT_INVALID_SLOT"
        );
        assert_eq!(read_ak12(&mut app).attachment_id(AttachSlotKind::Optic), None);

        // 2) Switch to Creative -> catalog equip optic (`-2`), muzzle (`-3`), and full mag (`-2`) without bag items!
        app.world_mut()
            .entity_mut(player)
            .insert(PlayerGameMode(GameMode::Creative));

        let optic_msgs = send_swap(&mut app, AttachSlotKind::Optic, -2);
        assert!(
            optic_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponStateSync(s)
                    if s.reject_reason == REJECT_NONE
                    && s.equipped_attachments[AttachSlotKind::Optic.index()] == optics[0]
            )),
            "Creative catalog optic swap (-2) must mount {}",
            optics[0]
        );
        assert!(
            optic_msgs
                .iter()
                .any(|m| matches!(m, ServerMessage::PlayerWeaponVisualSync(_))),
            "Creative catalog swap must broadcast PlayerWeaponVisualSync"
        );

        let muzzle_msgs = send_swap(&mut app, AttachSlotKind::Muzzle, -3);
        assert!(
            muzzle_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponStateSync(s)
                    if s.reject_reason == REJECT_NONE
                    && s.equipped_attachments[AttachSlotKind::Muzzle.index()] == muzzles[1]
            )),
            "Creative catalog muzzle swap (-3) must mount {}",
            muzzles[1]
        );

        let mag_msgs = send_swap(&mut app, AttachSlotKind::Mag, -2);
        assert!(
            mag_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponStateSync(s)
                    if s.reject_reason == REJECT_NONE
                    && s.equipped_attachments[AttachSlotKind::Mag.index()] == mags[0]
            )),
            "Creative catalog mag swap (-2) must mount {}",
            mags[0]
        );
        let equipped_ak = read_ak12(&mut app);
        assert_eq!(
            equipped_ak.attachment_id(AttachSlotKind::Optic),
            Some(optics[0].as_str())
        );
        assert_eq!(
            equipped_ak.attachment_id(AttachSlotKind::Muzzle),
            Some(muzzles[1].as_str())
        );
        assert_eq!(
            equipped_ak.attachment_id(AttachSlotKind::Mag),
            Some(mags[0].as_str())
        );
        assert!(
            equipped_ak.mag.as_ref().is_some_and(MagazineStack::is_full),
            "Creative catalog mag swap must load a full magazine"
        );

        // 3) Creative out-of-bounds (`i8::MIN`) cleanly rejects without overflow panic.
        let oob_msgs = send_swap(&mut app, AttachSlotKind::Optic, i8::MIN);
        assert!(oob_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::WeaponStateSync(s) if s.reject_reason == REJECT_INVALID_SLOT
        )));

        // 4) Creative detach (`-1`) succeeds even when all 36 inventory slots are occupied!
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<ItemTable>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(player).expect("player");
                    for slot in 1..36u16 {
                        let filler = build_attachment_stack(
                            ITEM_ID_GRIP_RK1_VERT,
                            next_item_nonce(),
                            &table,
                        )
                        .unwrap();
                        assert!(replace_slot_stack(
                            player,
                            slot,
                            Some((filler, 1)),
                            gm,
                            true,
                            false,
                            Some(eq_src.0),
                            &mut commands
                        ));
                    }
                },
            )
            .unwrap();
        app.update();

        let detach_msgs = send_swap(&mut app, AttachSlotKind::Optic, -1);
        assert!(
            detach_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponStateSync(s)
                    if s.reject_reason == REJECT_NONE
                    && s.equipped_attachments[AttachSlotKind::Optic.index()].is_empty()
            )),
            "Creative detach (-1) at full 36/36 inventory must still detach cleanly"
        );
        assert_eq!(read_ak12(&mut app).attachment_id(AttachSlotKind::Optic), None);
    }

    #[test]
    fn mag_pack_session_cancels_on_slot_drop_or_move_preserving_exact_round_count() {
        let (mut app, player, session) = setup_inventory_test_app();

        // Give empty AK-12 30rd mag in slot 2 and full 30rd 5.45 BS box in slot 3 (total = 30 rounds).
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<ItemTable>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(player).unwrap();
                    let empty_mag = MagazineStack::new(ITEM_ID_MAG_AK12_30, 30);
                    let mag_stack =
                        build_magazine_stack(&empty_mag, next_item_nonce(), &table).unwrap();
                    let box_stack = build_ammo_box_stack(
                        ITEM_ID_AMMO_BOX_545,
                        AmmoBoxStack {
                            ammo_id: AMMO_ID_545_BS,
                            count: 30,
                            capacity: 30,
                        },
                        next_item_nonce(),
                        &table,
                    )
                    .unwrap();
                    assert!(replace_slot_stack(
                        player,
                        2,
                        Some((mag_stack, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands
                    ));
                    assert!(replace_slot_stack(
                        player,
                        3,
                        Some((box_stack, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands
                    ));
                },
            )
            .unwrap();
        app.update();

        // Open session at t = 1000 ms.
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::MagPackAction(MagPackActionMsg {
                    op: MAG_PACK_OPEN,
                    mag_slot: 2,
                    box_slot: 3,
                }),
            });
        app.world_mut()
            .run_system_cached(process_weapon_client_packets)
            .unwrap();
        let _ = decode_outbound_sector0(&mut app);

        // Advance >= 320 ms and load 1 round (mag = 1, box = 29, total = 30).
        app.world_mut().resource_mut::<WeaponSimClock>().now_ms += 350;
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::MagPackAction(MagPackActionMsg {
                    op: MAG_PACK_LOAD_ONE,
                    mag_slot: 2,
                    box_slot: 3,
                }),
            });
        app.world_mut()
            .run_system_cached(process_weapon_client_packets)
            .unwrap();
        app.update();
        let _ = decode_outbound_sector0(&mut app);

        // Simulate mid-session tamper: player moves ammo box from slot 3 to slot 10 (leaving slot 3 empty).
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<(&Slots, Option<&PlayerGameMode>)>,
                      cd: Query<&CustomData>,
                      table: Res<ItemTable>,
                      reg: Res<WeaponServerRegistry>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let (slots, gm) = players.get(player).unwrap();
                    let (box_id, box_st, nonce) =
                        read_slot_ammo_box(slots, 3, &cd, reg.catalog()).unwrap();
                    let moved = build_ammo_box_stack(box_id, box_st, nonce, &table).unwrap();
                    let _ = replace_slot_stack(
                        player,
                        3,
                        None,
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands,
                    );
                    let _ = replace_slot_stack(
                        player,
                        10,
                        Some((moved, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands,
                    );
                },
            )
            .unwrap();
        app.update();

        // Attempt another LoadOne after moving slot 3: server MUST reject & close with zero dupes!
        app.world_mut().resource_mut::<WeaponSimClock>().now_ms += 400;
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::MagPackAction(MagPackActionMsg {
                    op: MAG_PACK_LOAD_ONE,
                    mag_slot: 2,
                    box_slot: 3,
                }),
            });
        app.world_mut()
            .run_system_cached(process_weapon_client_packets)
            .unwrap();
        app.update();

        let msgs = decode_outbound_sector0(&mut app);
        assert!(
            msgs.iter().any(|m| matches!(
                m,
                ServerMessage::MagPackSessionSync(s)
                    if !s.active && s.reject_reason == PACK_REJECT_SLOT_TAMPERED
            )),
            "expected session cancellation with PACK_REJECT_SLOT_TAMPERED"
        );
        assert!(
            app.world()
                .get::<PlayerWeaponRuntime>(player)
                .unwrap()
                .mag_pack
                .is_none()
        );

        // Verify strict total-round invariant: 1 in mag (slot 2) + 29 in moved box (slot 10) == 30!
        let (mag_rounds, box_count) = app
            .world_mut()
            .run_system_once(
                move |players: Query<&Slots>,
                      cd: Query<&CustomData>,
                      reg: Res<WeaponServerRegistry>| {
                    let slots = players.get(player).unwrap();
                    let (mag, _) = read_slot_magazine(slots, 2, &cd, reg.catalog()).unwrap();
                    let (_, bx, _) = read_slot_ammo_box(slots, 10, &cd, reg.catalog()).unwrap();
                    (mag.len(), usize::from(bx.count))
                },
            )
            .unwrap();
        assert_eq!(mag_rounds, 1);
        assert_eq!(box_count, 29);
        assert_eq!(mag_rounds + box_count, 30);
    }

    // Inventory fixtures bypass the live fixed update schedule. Let the server
    // see the selection before advancing its actual, per-model draw clock.
    fn finish_draw(app: &mut App, player: Entity) {
        for _ in 0..40 {
            app.world_mut()
                .run_system_cached(tick_weapon_runtimes)
                .unwrap();
            app.update();
            let rt = app.world().get::<PlayerWeaponRuntime>(player).unwrap();
            if !rt.last_held_weapon_id.is_empty() && rt.draw_lockout_s <= 0.0 {
                let _ = decode_outbound_sector0(app);
                return;
            }
        }
        panic!("held weapon never completed its draw");
    }

    #[test]
    fn forged_muzzle_past_concrete_wall_is_rejected_by_server() {
        let mut wall = MapVoxelQuery::new();
        wall.set([0, 1, -1], VoxelMaterialClass::StoneConcrete);

        // Eye at (0.5, 1.62, 0.5), concrete wall occupies z in [-1.0, 0.0], forged muzzle at z = -1.35.
        let eye_pos = DVec3::new(0.5, 1.62, 0.5);
        let forged_muzzle = DVec3::new(0.5, 1.62, -1.35);
        assert!(
            !validate_muzzle_not_wall_clipped(Some(&wall), eye_pos, forged_muzzle),
            "forged muzzle across concrete wall must be rejected"
        );

        // Muzzle inside solid wall is also rejected.
        assert!(!validate_muzzle_not_wall_clipped(
            Some(&wall),
            eye_pos,
            DVec3::new(0.5, 1.62, -0.5)
        ));

        // Unobstructed muzzle in front of eye (before wall) is allowed.
        assert!(validate_muzzle_not_wall_clipped(
            Some(&wall),
            eye_pos,
            DVec3::new(0.5, 1.62, 0.1)
        ));

        // End-to-end ECS fire-request rejection when muzzle is > 2.2 m or obstructed (zero ammo consumed, zero bullet spawned).
        let (mut app, player, session) = setup_inventory_test_app();
        let catalog = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<ItemTable>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(player).unwrap();
                    let ak12 = WeaponInstanceState::from_catalog_default(
                        &catalog,
                        ITEM_ID_AK12_2023,
                        Some(AMMO_ID_545_PP),
                    )
                    .unwrap();
                    let stack = build_weapon_stack(&ak12, next_item_nonce(), &table).unwrap();
                    let _ = replace_slot_stack(
                        player,
                        0,
                        Some((stack, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands,
                    );
                },
            )
            .unwrap();
        app.update();
        finish_draw(&mut app, player);

        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::WeaponFireRequest(WeaponFireRequestMsg {
                    shot_seq: 1,
                    muzzle_world: [0.5, 1.62, -3.5], // Forged past max reach / wall
                    aim_dir: [0.0, 0.0, -1.0],
                    ads_active: false,
                    mounted: false,
                    obstruction_q: 0,
                }),
            });
        app.world_mut()
            .run_system_cached(process_weapon_client_packets)
            .unwrap();
        app.update();

        let msgs = decode_outbound_sector0(&mut app);
        assert!(msgs.iter().any(|m| matches!(
            m,
            ServerMessage::WeaponStateSync(s) if s.reject_reason == REJECT_WALL_OBSTRUCTED
        )));
        let bullet_count = app
            .world_mut()
            .query::<&ActiveSmallArmsBullet>()
            .iter(app.world())
            .count();
        assert_eq!(
            bullet_count, 0,
            "rejected wall-clip shot must not spawn a bullet"
        );
        let shots_total = app
            .world_mut()
            .run_system_once(
                move |players: Query<&Slots>,
                      cd: Query<&CustomData>,
                      reg: Res<WeaponServerRegistry>| {
                    let slots = players.get(player).unwrap();
                    let (w, _) = read_slot_weapon(slots, 0, &cd, reg.catalog()).unwrap();
                    (w.wear.shots_fired_total, w.mag.unwrap().len())
                },
            )
            .unwrap();
        assert_eq!(
            shots_total,
            (0, 30),
            "rejected shot must consume 0 rounds and 0 wear"
        );
    }

    #[test]
    fn small_arms_bullet_penetrates_wood_exits_and_ricochets_off_concrete_angle() {
        let catalog = WeaponServerRegistry::load_default().catalog().clone();
        let ammo_bs = catalog.ammo(AMMO_ID_545_BS).expect("5.45 BS ammo");

        // Build a wood wall at x=0..3, y=1, z=-4 and a long concrete corridor wall along x=1 (z=-5..-25)
        // plus a glass pane at z=-2.
        let mut world = MapVoxelQuery::new();
        world.set([0, 1, -2], VoxelMaterialClass::Glass);
        for x in -1..=2 {
            world.set([x, 1, -4], VoxelMaterialClass::Wood);
        }
        for z in -25..=-6 {
            world.set([1, 1, z], VoxelMaterialClass::StoneConcrete);
        }

        // Fire from (0.15, 1.5, 0.0) slightly angled (+X at ~9° grazing angle to the x=1 concrete wall).
        let angle_rad = 9.0_f64.to_radians();
        let dir = DVec3::new(angle_rad.sin(), 0.0, -angle_rad.cos()).normalize();
        let mut bullet = BulletFlightState::spawn(DVec3::new(0.15, 1.5, 0.0), dir, ammo_bs, 1.0);

        // Pick a deterministic seed whose third RNG roll (for concrete ricochet) is < 0.25.
        let mut chosen_seed = 1u64;
        for candidate in 1..200u64 {
            let mut probe = candidate;
            // Glass consumes 3 rolls, Wood consumes 3 rolls, Concrete checks roll #7!
            for _ in 0..6 {
                let _ = next_unit_f32(&mut probe);
            }
            if next_unit_f32(&mut probe) < 0.20 {
                chosen_seed = candidate;
                break;
            }
        }

        let mut last_pen = None;
        let events = step_bullet_against_voxels_segment(
            &mut bullet,
            ammo_bs,
            &world,
            &mut chosen_seed,
            FIXED_TICK_DT_S,
            &mut last_pen,
        );

        assert!(
            events.glass_breaks.contains(&[0, 1, -2]),
            "glass pane must shatter on bullet penetration"
        );
        assert!(
            events.impacts.iter().any(|i| {
                i.material_class == VoxelMaterialClass::Wood.wire_tag()
                    && i.penetrated
                    && i.exit_pos.is_some()
            }),
            "5.45 BS must penetrate wood wall and report exit_pos: {:?}",
            events.impacts
        );
        assert!(
            events.bounces.iter().any(|b| {
                b.material_class == VoxelMaterialClass::StoneConcrete.wire_tag()
                    && b.bounce_index == 1
                    && b.new_vel.iter().all(|v| v.is_finite())
            }),
            "grazing hit on concrete wall after wood penetration must ricochet: {:?}",
            events.bounces
        );
        assert!(bullet.proj.alive, "bullet remains alive after 1st ricochet");
        assert_eq!(bullet.bounces_used, 1);
    }

    #[test]
    fn headroom_uses_partial_support_and_ceiling_shapes_at_negative_heights() {
        struct Room {
            floor: f64,
            ceiling: Option<f64>,
        }
        impl SmallArmsVoxelQuery for Room {
            fn sample_ballistic(&self, _: [i32; 3]) -> Option<(VoxelMaterialClass, f32)> {
                None
            }

            fn is_solid_collider(&self, [_, y, _]: [i32; 3]) -> bool {
                y == -61 || (y == -59 && self.ceiling.is_some())
            }

            fn intersect_voxel_shape(
                &self,
                [_, y, _]: [i32; 3],
                origin: DVec3,
                dir: DVec3,
                start: f64,
                end: f64,
                normal: Vec3,
            ) -> Option<(f64, f64, Vec3)> {
                let (lo, hi) = if y == -61 {
                    (0., self.floor)
                } else {
                    (self.ceiling?, 1.)
                };
                ray_intersect_aabb(
                    origin,
                    dir,
                    DVec3::new(0., f64::from(y) + lo, 0.),
                    DVec3::new(1., f64::from(y) + hi, 1.),
                    start,
                    end,
                    normal,
                )
            }
        }

        for floor in [0.125, 0.5, 0.9375, 1.] {
            let at = DVec3::new(0.5, -61. + floor, 0.5);
            let room = Room {
                floor,
                ceiling: None,
            };
            assert_eq!(measure_ceiling_clearance_m(&room, at), 2.5);
            for h in [0., 0.5] {
                let room = Room {
                    floor,
                    ceiling: Some(h),
                };
                let expected = 2. + h - floor;
                let measured = measure_ceiling_clearance_m(&room, at);
                assert!(
                    (f64::from(measured) - expected).abs() < 0.0001,
                    "{floor} {h} {measured}"
                );
            }
        }
    }

    #[test]
    fn prone_player_blocked_from_standing_under_1block_ceiling_and_front_shot_hits_head() {
        let mut tunnel = MapVoxelQuery::new();
        // Solid ceiling block directly 1 block above feet at y = 1 (feet at y = 0.0 -> 1.0 m headroom).
        for x in -1..=1 {
            for z in -1..=1 {
                tunnel.set([x, 1, z], VoxelMaterialClass::StoneConcrete);
            }
        }

        let foot_pos = DVec3::new(0.5, 0.0, 0.5);
        let clearance = measure_ceiling_clearance_m(&tunnel, foot_pos);
        assert!(
            (clearance - 1.0).abs() < 0.05,
            "expected ~1.0 m headroom under 1-block ceiling, got {clearance}"
        );

        let mut stance = StanceControllerState::new();
        assert!(matches!(
            stance.request_transition(PlayerStance::Prone, false, clearance, 1.0),
            StanceTransitionOutcome::Started {
                to: PlayerStance::Prone,
                ..
            }
        ));
        assert!(matches!(
            stance.request_transition(PlayerStance::Crouching, false, clearance, 1.0),
            StanceTransitionOutcome::BlockedLowCeiling { .. }
        ));
        assert!(matches!(
            stance.request_transition(PlayerStance::Standing, false, clearance, 1.0),
            StanceTransitionOutcome::BlockedLowCeiling { .. }
        ));
        assert_eq!(stance.current, PlayerStance::Prone);

        // Verify Pose::Swimming is applied in ECS for Prone player.
        let (mut app, target_player, target_session) = setup_inventory_test_app();
        app.world_mut()
            .get_mut::<PlayerStanceServerState>(target_player)
            .unwrap()
            .controller = stance;
        app.world_mut()
            .run_system_cached(apply_weapon_stance_pose)
            .unwrap();
        assert_eq!(
            *app.world().get::<Pose>(target_player).unwrap(),
            Pose::Swimming
        );

        // Spawn shooter standing in front (-Z) firing directly toward the prone player's front (+Z).
        let shooter_session = PlayerSession(20);
        let shooter = app
            .world_mut()
            .spawn((
                Player,
                Owner(shooter_session),
                Transform::from_xyz(0.5, 0.0, -5.0),
                PlayerMedical::default(),
                PlayerPostureState::default(),
                PlayerStanceServerState::default(),
                PlayerArmorLoadout::default(),
            ))
            .id();

        let catalog = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();
        let ammo_pp = catalog.ammo(AMMO_ID_545_PP).unwrap();
        let bullet_state =
            BulletFlightState::spawn(DVec3::new(0.5, 0.28, -4.0), DVec3::Z, ammo_pp, 1.0);
        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter,
            shooter_session,
            shooter_net_id: player_network_id(shooter_session) as u32,
            state: bullet_state,
            seed: 42,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: false,
        });

        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();

        let dmg_events: Vec<PlayerMedicalDamageEvent> = app
            .world_mut()
            .resource_mut::<Messages<PlayerMedicalDamageEvent>>()
            .drain()
            .collect();
        assert_eq!(
            dmg_events.len(),
            1,
            "prone player must be hit by front shot"
        );
        assert_eq!(dmg_events[0].player, target_player);
        assert_eq!(
            dmg_events[0].hit.zone,
            BodyZone::Head,
            "front shot at prone player must strike Head first"
        );

        let out_msgs = decode_outbound_sector0(&mut app);
        let target_net = player_network_id(target_session) as u32;
        assert!(out_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::WeaponHitFeedback(fb)
                if fb.target_entity_id == target_net
                && fb.body_zone == BodyZone::Head.wire_index()
                && fb.target_downed
        )));
    }

    #[test]
    fn small_arms_non_pen_on_tank_armor_triggers_ricochet_without_hull_damage() {
        let vcat = VehicleCatalog::load_default();
        let spec = vcat.get("m1a2_sepv3_abrams").expect("Abrams spec");
        let geo = vcat.geo("m1a2_sepv3_abrams").expect("Abrams geo");
        let wcat = WeaponServerRegistry::load_default().catalog().clone();
        let ammo_bs = wcat.ammo(AMMO_ID_545_BS).expect("5.45 BS ammo");

        let mut tank = Vehicle::new(1, spec, DVec3::new(0.0, 0.0, 0.0), 0.0);
        let initial_module_hps: Vec<f32> = tank.damage.modules.iter().map(|m| m.hp).collect();
        let bones = compute_vehicle_bones(geo, spec, &tank);

        // Locate a heavy hull armor plate (>= 12 mm RHA) and aim a grazing 10° ray onto its surface.
        let probe_hit = trace_armor_layers(spec, &bones, DVec3::new(0.0, 1.0, -10.0), DVec3::Z)
            .into_iter()
            .find(|h| {
                spec.armor_plates
                    .get(h.plate_index)
                    .is_some_and(|p| p.thickness_mm * p.ke_mult >= TANK_HEAVY_ARMOR_MIN_RHA_MM)
            })
            .expect("Abrams has heavy front armor plate");

        let n = probe_hit.normal_world.as_dvec3().normalize();
        let ref_axis = if n.y.abs() < 0.9 { DVec3::Y } else { DVec3::X };
        let tangent = n.cross(ref_axis).normalize();
        let graze_rad = 10.0_f64.to_radians();
        // Incoming ray traveling at 10° grazing angle into the armor surface normal.
        let dir = (tangent * graze_rad.cos() - n * graze_rad.sin()).normalize();
        let origin = probe_hit.entry_world - dir * 3.0;

        let mut bullet = BulletFlightState::spawn(origin, dir, ammo_bs, 1.0);
        let outcome = resolve_small_arms_vehicle_hit(
            spec,
            None,
            &mut tank,
            &bones,
            &mut bullet,
            ammo_bs,
            origin,
            dir,
            8.0,
            0.05, // Guaranteed ricochet roll at 10° (< 28° MetalArmor limit)
            [0.0, 0.0],
        )
        .expect("bullet hits tank armor");

        assert!(
            matches!(
                outcome,
                SmallArmsVehicleOutcome::ArmorRicochet {
                    bounce_index: 1,
                    ..
                }
            ),
            "expected grazing small-arms hit on Abrams armor to ricochet, got {outcome:?}"
        );
        assert!(bullet.proj.alive, "ricocheted bullet stays alive");
        assert_eq!(bullet.bounces_used, 1);

        // ZERO internal hull/module damage and NOT knocked out!
        let after_module_hps: Vec<f32> = tank.damage.modules.iter().map(|m| m.hp).collect();
        assert_eq!(
            after_module_hps, initial_module_hps,
            "small-arms non-pen on tank armor must deal zero internal/hull module damage"
        );
        assert!(!tank.damage.knocked_out);
    }

    #[test]
    fn small_arms_body_hits_broadcast_armor_aware_flesh_and_armor_impacts_and_skip_creative() {
        use sector0_medical::ArmorZonePlate;

        let (mut app, _, _) = setup_inventory_test_app();
        let catalog = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();
        let ammo_pp = catalog.ammo(AMMO_ID_545_PP).expect("5.45 PP ammo");
        let ammo_bs = catalog.ammo(AMMO_ID_545_BS).expect("5.45 BS ammo");

        let shooter_session = PlayerSession(30);
        let shooter = app
            .world_mut()
            .spawn((
                Player,
                Owner(shooter_session),
                PlayerGameMode(GameMode::Survival),
                Transform::from_xyz(0.0, 0.0, -5.0),
                PlayerMedical::default(),
                PlayerPostureState::default(),
                PlayerStanceServerState::default(),
                PlayerArmorLoadout::default(),
            ))
            .id();

        // 1) Unarmored NPC standing at (0, 0, 0) -> hit in thorax broadcasts Flesh impact + exitPos & deals wound.
        let npc_unarmored = app
            .world_mut()
            .spawn(RagdollNpc::new(701, DVec3::new(0.0, 0.0, 0.0), 0.0))
            .id();
        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter,
            shooter_session,
            shooter_net_id: player_network_id(shooter_session) as u32,
            state: BulletFlightState::spawn(DVec3::new(0.0, 1.20, -2.5), DVec3::Z, ammo_pp, 1.0),
            seed: 7,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: false,
        });

        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();

        let npc_after = app.world().get::<RagdollNpc>(npc_unarmored).unwrap();
        assert!(
            npc_after.medical.zone(BodyZone::Thorax).hp < 85.0,
            "unarmored NPC must take thorax ballistic damage"
        );
        let msgs_unarmored = decode_outbound_sector0(&mut app);
        assert!(
            msgs_unarmored.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponBulletImpact(imp)
                    if imp.material_class == MATERIAL_CLASS_FLESH
                    && imp.penetrated
                    && imp.exit_pos.is_some()
            )),
            "unarmored NPC hit must broadcast Flesh WeaponBulletImpact with through-and-through exit"
        );

        // 2) Armored NPC (Class 4 front thorax plate, facing -Z toward incoming +Z shot) hit by 5.45 PP -> MetalArmor impact ONLY, zero Flesh, zero bleed!
        let thorax_mask = 1u8 << BodyZone::Thorax.wire_index();
        let mut armored_npc_comp = RagdollNpc::new(702, DVec3::new(10.0, 0.0, 0.0), std::f32::consts::PI);
        armored_npc_comp.armor.front_plate = Some(ArmorZonePlate {
            zone_mask: thorax_mask,
            armor_class: 4,
            durability: 60.0,
            max_durability: 60.0,
            blunt_throughput: 0.15,
            ..ArmorZonePlate::default()
        });
        let npc_armored = app.world_mut().spawn(armored_npc_comp).id();
        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter,
            shooter_session,
            shooter_net_id: player_network_id(shooter_session) as u32,
            state: BulletFlightState::spawn(DVec3::new(10.0, 1.20, -2.5), DVec3::Z, ammo_pp, 1.0),
            seed: 13,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: false,
        });

        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();

        let armored_after = app.world().get::<RagdollNpc>(npc_armored).unwrap();
        assert!(
            !armored_after.medical.zone(BodyZone::Thorax).bleeding,
            "armor-stopped bullet must cause zero bleeding"
        );
        let msgs_stopped = decode_outbound_sector0(&mut app);
        assert!(
            msgs_stopped.iter().any(|m| matches!(
                m,
                ServerMessage::ArmorImpactEvent(imp)
                    if Some(imp.outcome) == ArmorSurfaceResult::StoppedByArmor.wire_outcome()
            )),
            "armor-stopped hit must broadcast ArmorImpactEvent (StoppedByArmor)"
        );
        assert!(
            !msgs_stopped.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponBulletImpact(imp)
                    if imp.material_class == MATERIAL_CLASS_FLESH
            )),
            "armor-stopped hit must NEVER broadcast Flesh blood impact"
        );

        // 3) High-pen 5.45 BS pierces front thorax plate on NPC with unarmored back -> entry ArmorImpactEvent + exit Flesh!
        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter,
            shooter_session,
            shooter_net_id: player_network_id(shooter_session) as u32,
            state: BulletFlightState::spawn(DVec3::new(10.0, 1.20, -2.5), DVec3::Z, ammo_bs, 1.0),
            seed: 19,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: false,
        });
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();

        let msgs_pen = decode_outbound_sector0(&mut app);
        assert!(msgs_pen.iter().any(|m| matches!(
            m,
            ServerMessage::ArmorImpactEvent(imp)
                if Some(imp.outcome) == ArmorSurfaceResult::PenetratedArmor.wire_outcome()
        )));
        assert!(
            msgs_pen.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponBulletImpact(imp)
                    if imp.material_class == MATERIAL_CLASS_FLESH
            )),
            "penetrating front armor with unarmored back must broadcast exit Flesh blood impact"
        );

        // 4) Creative player target is skipped cleanly without medical damage or Flesh blood.
        let creative_session = PlayerSession(31);
        app.world_mut().spawn((
            Player,
            Owner(creative_session),
            PlayerGameMode(GameMode::Creative),
            Transform::from_xyz(20.0, 0.0, 0.0),
            PlayerMedical::default(),
            PlayerPostureState::default(),
            PlayerStanceServerState::default(),
            PlayerArmorLoadout::default(),
        ));
        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter,
            shooter_session,
            shooter_net_id: player_network_id(shooter_session) as u32,
            state: BulletFlightState::spawn(DVec3::new(20.0, 1.20, -2.5), DVec3::Z, ammo_pp, 1.0),
            seed: 23,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: false,
        });
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();

        let dmg_events: Vec<PlayerMedicalDamageEvent> = app
            .world_mut()
            .resource_mut::<Messages<PlayerMedicalDamageEvent>>()
            .drain()
            .collect();
        assert!(
            dmg_events.is_empty(),
            "Creative player must not receive ballistic medical damage events"
        );
    }

    #[test]
    fn resolve_safe_muzzle_origin_clamps_wall_pressed_barrel_and_rejects_deep_wall_clip() {
        struct WallAtZ1;
        impl SmallArmsVoxelQuery for WallAtZ1 {
            fn sample_ballistic(&self, voxel: [i32; 3]) -> Option<(VoxelMaterialClass, f32)> {
                if voxel[2] == 1 {
                    Some((VoxelMaterialClass::StoneConcrete, 1.0))
                } else {
                    None
                }
            }
        }

        let eye = DVec3::new(0.5, 1.6, 0.80);
        // Wall-pressed barrel penetrating only 0.25 m into the z=1 wall -> clamped safely to wall face (z <= 0.98)
        let wall_pressed_muzzle = DVec3::new(0.5, 1.6, 1.25);
        let safe = resolve_safe_muzzle_origin(Some(&WallAtZ1), eye, wall_pressed_muzzle).expect(
            "wall-pressed muzzle within 0.45 m penetration must clamp instead of rejecting",
        );
        assert!(
            safe.z < 1.0 && safe.z > eye.z,
            "clamped muzzle must sit just in front of wall face, got {safe:?}"
        );

        // Forged wall-clip muzzle 0.70 m past wall face (> 0.45 m) -> strictly rejected
        let forged_muzzle = DVec3::new(0.5, 1.6, 1.70);
        assert!(
            resolve_safe_muzzle_origin(Some(&WallAtZ1), eye, forged_muzzle).is_none(),
            "deep wall-clipped forged muzzle must still be rejected"
        );

        // Tactical Q/E lean corner peek: wall occupies Z==1 for X < 1; player at X=0.85 leans right
        // (+0.28 m -> X=1.13) and aims straight +Z past the corner. L-path accepts exact leaned muzzle!
        struct CornerWall;
        impl SmallArmsVoxelQuery for CornerWall {
            fn sample_ballistic(&self, voxel: [i32; 3]) -> Option<(VoxelMaterialClass, f32)> {
                if voxel[2] == 1 && voxel[0] < 1 {
                    Some((VoxelMaterialClass::StoneConcrete, 1.0))
                } else {
                    None
                }
            }
        }
        let corner_eye = DVec3::new(0.85, 1.62, 0.70);
        let leaned_muzzle = DVec3::new(1.13, 1.595, 1.35);
        let accepted = resolve_safe_muzzle_origin_with_aim(
            Some(&CornerWall),
            corner_eye,
            leaned_muzzle,
            DVec3::Z,
        )
        .expect("unobstructed corner lean peek must be accepted");
        assert!(
            (accepted - leaned_muzzle).length() < 1e-6,
            "corner peek must fire from exact leaned muzzle {leaned_muzzle:?}, got {accepted:?}"
        );

        // Leaning through a solid side wall at X==1 (Z==0) must NOT bypass cover.
        struct SideWallAtX1;
        impl SmallArmsVoxelQuery for SideWallAtX1 {
            fn sample_ballistic(&self, voxel: [i32; 3]) -> Option<(VoxelMaterialClass, f32)> {
                if voxel[0] == 1 {
                    Some((VoxelMaterialClass::StoneConcrete, 1.0))
                } else {
                    None
                }
            }
        }
        assert!(
            resolve_safe_muzzle_origin_with_aim(
                Some(&SideWallAtX1),
                DVec3::new(0.85, 1.62, 0.50),
                DVec3::new(1.15, 1.60, 1.15),
                DVec3::Z,
            )
            .is_none_or(|p| p.x < 1.0),
            "leaning through a solid side wall must never place muzzle past X=1"
        );
    }

    #[test]
    fn mag_pack_unload_partial_mag_auto_creates_new_box_when_bound_box_full_or_absent() {
        let (mut app, player, session) = setup_inventory_test_app();

        // Slot 2: partially loaded AK-12 30rd mag (12 rounds). Slot 3: FULL 30/30 5.45 BS box.
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<ItemTable>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(player).unwrap();
                    let mut partial_mag = MagazineStack::new(ITEM_ID_MAG_AK12_30, 30);
                    for _ in 0..12 {
                        assert!(partial_mag.push_round(AMMO_ID_545_PP));
                    }
                    let mag_stack =
                        build_magazine_stack(&partial_mag, next_item_nonce(), &table).unwrap();
                    let full_box = build_ammo_box_stack(
                        ITEM_ID_AMMO_BOX_545,
                        AmmoBoxStack {
                            ammo_id: AMMO_ID_545_BS,
                            count: 30,
                            capacity: 30,
                        },
                        next_item_nonce(),
                        &table,
                    )
                    .unwrap();
                    assert!(replace_slot_stack(
                        player,
                        2,
                        Some((mag_stack, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands
                    ));
                    assert!(replace_slot_stack(
                        player,
                        3,
                        Some((full_box, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands
                    ));
                },
            )
            .unwrap();
        app.update();

        // Open unload-only session with box_slot = 255 (no pre-bound box) -> must succeed!
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::MagPackAction(MagPackActionMsg {
                    op: MAG_PACK_OPEN,
                    mag_slot: 2,
                    box_slot: 255,
                }),
            });
        app.world_mut()
            .run_system_cached(process_weapon_client_packets)
            .unwrap();
        let open_msgs = decode_outbound_sector0(&mut app);
        assert!(
            open_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::MagPackSessionSync(s) if s.active && s.reject_reason == REJECT_NONE
            )),
            "MAG_PACK_OPEN with box_slot=255 must open cleanly, got {open_msgs:?}"
        );

        // Advance >= 320 ms and unload 1 round from partial mag -> must auto-create new 5.45 PP box with count=1!
        app.world_mut().resource_mut::<WeaponSimClock>().now_ms += 350;
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::MagPackAction(MagPackActionMsg {
                    op: MAG_PACK_UNLOAD_ONE,
                    mag_slot: 2,
                    box_slot: 3, // Even pointing at the full 30/30 BS box, server routes to a fresh PP box!
                }),
            });
        app.world_mut()
            .run_system_cached(process_weapon_client_packets)
            .unwrap();
        app.update();
        let unload_msgs = decode_outbound_sector0(&mut app);
        assert!(
            unload_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::MagPackSessionSync(s)
                    if s.active
                    && s.reject_reason == REJECT_NONE
                    && s.mag_rounds.len() == 11
                    && s.box_ammo_id == AMMO_ID_545_PP
                    && s.box_count == 1
                    && s.box_slot != 3
            )),
            "MAG_PACK_UNLOAD_ONE must route unloaded round to a new PP ammo box (11 in mag + 1 in new box), got {unload_msgs:?}"
        );
    }

    #[test]
    fn tactical_reload_partial_magazine_succeeds_even_with_zero_initial_nonce() {
        let (mut app, player, session) = setup_inventory_test_app();
        let catalog = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();

        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<ItemTable>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(player).unwrap();
                    let mut rifle = WeaponInstanceState::from_catalog_default(
                        &catalog,
                        ITEM_ID_AK12_2023,
                        None,
                    )
                    .unwrap();
                    rifle.chamber_ammo = Some(AMMO_ID_545_PP);
                    let mut partial_mag = MagazineStack::new(ITEM_ID_MAG_AK12_30, 30);
                    for _ in 0..17 {
                        assert!(partial_mag.push_round(AMMO_ID_545_PP));
                    }
                    rifle.mag = Some(partial_mag);
                    // Simulate newly given item with nonce = 0!
                    let rifle_stack = build_weapon_stack(&rifle, 0, &table).unwrap();

                    let mut fresh_mag = MagazineStack::new(ITEM_ID_MAG_AK12_30, 30);
                    for _ in 0..30 {
                        assert!(fresh_mag.push_round(AMMO_ID_545_PP));
                    }
                    let spare_stack = build_magazine_stack(&fresh_mag, 0, &table).unwrap();

                    assert!(replace_slot_stack(
                        player,
                        0,
                        Some((rifle_stack, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands
                    ));
                    assert!(replace_slot_stack(
                        player,
                        4,
                        Some((spare_stack, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands
                    ));
                },
            )
            .unwrap();
        app.update();

        // Trigger tactical reload on partial (17/30) magazine
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                    action: ACTION_RELOAD_START,
                    preferred_mag_slot: -1,
                }),
            });
        app.world_mut()
            .run_system_cached(process_weapon_client_packets)
            .unwrap();
        app.update();
        let start_msgs = decode_outbound_sector0(&mut app);
        assert!(
            start_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponStateSync(s) if s.reload_state == 1 && s.reject_reason == REJECT_NONE
            )),
            "tactical reload on 17/30 partial mag must start (reload_state=1), got {start_msgs:?}"
        );

        // Advance past tactical reload duration (~3.75 s = 75 fixed ticks) and tick weapon runtimes
        for _ in 0..85 {
            app.world_mut().resource_mut::<WeaponSimClock>().now_ms += 50;
            app.world_mut()
                .run_system_cached(tick_weapon_runtimes)
                .unwrap();
        }
        app.update();
        let done_msgs = decode_outbound_sector0(&mut app);
        assert!(
            done_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponStateSync(s)
                    if s.reload_state == 0 && s.mag_count == 30 && s.chamber_ammo_id == AMMO_ID_545_PP
            )),
            "tactical reload must complete with 30/30 + 1 in chamber, got {done_msgs:?}"
        );
    }

    #[test]
    fn shooting_dead_npc_and_player_corpse_broadcasts_flesh_blood_and_twitch() {
        let (mut app, shooter, shooter_session) = setup_inventory_test_app();
        let catalog = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();
        let ammo_pp = catalog.ammo(AMMO_ID_545_PP).unwrap();

        // 1) Dead intact RagdollNpc lying with head along +Z (`lean_dir_rad = 0.0`) at (0.5, 0.0, 5.0).
        let mut dead_npc = RagdollNpc::new(77, DVec3::new(0.5, 0.0, 5.0), 0.0);
        dead_npc.medical.life_state = LifeState::Dead;
        dead_npc.posture = NpcPosture::DeadIntact;
        dead_npc.lean_dir_rad = 0.0;
        dead_npc.event_seq = 3;
        let npc_ent = app.world_mut().spawn(dead_npc).id();

        // Shoot from +Z toward -Z into the head end (+dir = +Z) of the fallen corpse.
        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter,
            shooter_session,
            shooter_net_id: player_network_id(shooter_session) as u32,
            state: BulletFlightState::spawn(DVec3::new(0.5, 0.22, 8.0), DVec3::NEG_Z, ammo_pp, 1.0),
            seed: 9001,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: false,
        });
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();
        let npc_msgs = decode_outbound_sector0(&mut app);
        assert!(
            npc_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponBulletImpact(imp) if imp.material_class == MATERIAL_CLASS_FLESH
            )),
            "shooting dead NPC must broadcast MATERIAL_CLASS_FLESH blood impact, got {npc_msgs:?}"
        );
        let npc_after = app.world().get::<RagdollNpc>(npc_ent).unwrap();
        assert_eq!(
            npc_after.event_seq, 4,
            "shooting dead NPC must bump event_seq"
        );
        assert!(
            npc_after.impulse.length() > 0.5,
            "shooting dead NPC must impart twitch impulse"
        );

        // 2) Resting PlayerCorpseEntity at (-4.0, 0.0, 5.0), head along +Z (`lean_dir_rad = 0.0`).
        let corpse_ent = app
            .world_mut()
            .spawn(PlayerCorpseEntity {
                birth: None,
                velocity: glam::Vec3::ZERO,
                fall_progress: 0.,
                corpse_id: 55,
                owner_entity_id: 999,
                pos: BevyDVec3::new(-4.0, 0.0, 5.0),
                lean_dir_rad: 0.0,
                posture: NpcPosture::DeadIntact,
                destroyed_zones_mask: 0,
                mutilation_mask: 0,
                corpse_zone_dmg: [0.0; 7],
                armor: ArmorLoadout::default(),
                lifetime_s: 60.0,
                event_seq: 1,
            })
            .id();
        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter,
            shooter_session,
            shooter_net_id: player_network_id(shooter_session) as u32,
            state: BulletFlightState::spawn(
                DVec3::new(-4.0, 0.22, 8.0),
                DVec3::NEG_Z,
                ammo_pp,
                1.0,
            ),
            seed: 9002,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: false,
        });
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();
        let corpse_msgs = decode_outbound_sector0(&mut app);
        assert!(
            corpse_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponBulletImpact(imp) if imp.material_class == MATERIAL_CLASS_FLESH
            )),
            "shooting dead PlayerCorpseEntity must broadcast MATERIAL_CLASS_FLESH, got {corpse_msgs:?}"
        );
        assert!(
            corpse_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::PlayerImpactCue {
                    corpse_id: 55,
                    zone: sector0_protocol::messages::BodyZone::Head,
                    ..
                }
            )),
            "shooting +dir (+Z) end of lean_dir_rad=0 corpse must resolve to Head, got {corpse_msgs:?}"
        );
        assert!(
            corpse_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::CorpsePostMortemUpdate(u) if u.corpse_id == 55 && u.event_seq == 2
            )),
            "shooting dead PlayerCorpseEntity must emit CorpsePostMortemUpdate twitch, got {corpse_msgs:?}"
        );
        assert_eq!(
            app.world()
                .get::<PlayerCorpseEntity>(corpse_ent)
                .unwrap()
                .event_seq,
            2
        );
    }

    #[test]
    fn small_arms_bullet_shoots_down_active_uav() {
        use crate::equipment_items::ITEM_ID_FPV_QUAD_10;
        use crate::uav_plugin::{ActiveUav, UavFlightDynamics, UavHitZoneRuntime};
        use sector0_ballistics::QuadUavState;
        use sector0_data::uav::UavHitZoneDestroyAction;
        use sector0_protocol::messages::UavFlightPhase;

        let (mut app, shooter, shooter_session) = setup_inventory_test_app();
        let uav_cat = UavCatalog::load_default();
        let spec = uav_cat.get_uav(ITEM_ID_FPV_QUAD_10).expect("fpv_quad_10");
        let uav_pos = DVec3::new(0.5, 10.0, 12.0);
        let mut q = QuadUavState::from_spec(spec, uav_pos, 0.0, false);
        q.flight_time_s = 1.5;
        let uav = ActiveUav {
            uav_id: 42,
            owner_launcher_id: 0,
            owner_entity: None,
            owner_entity_id: 0,
            team_id: 2,
            spec_id: spec.id.clone(),
            payload_id: String::new(),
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
                id: "frame".to_owned(),
                bone: "frame".to_owned(),
                center_u: [0.0, 1.4, 0.0],
                half_extents_u: [5.2, 2.24, 5.2],
                hp: 12.0,
                max_hp: 12.0,
                on_destroy: UavHitZoneDestroyAction::EngineKillSpiral,
            }],
            fiber_track: None,
            rth_latched: false,
            fiber_sync_dirty: false,
            flight_tick: 5,
            cached_occ_op: 0,
            cached_occ_tick: u32::MAX,
        };
        let mut uav_reg = UavRegistry::default();
        uav_reg.active_uavs.push(uav);
        app.insert_resource(uav_cat);
        app.insert_resource(uav_reg);
        app.insert_resource(NextIds::default());

        let w_cat = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();
        let ammo_pp = w_cat.ammo(AMMO_ID_545_PP).unwrap();
        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter,
            shooter_session,
            shooter_net_id: player_network_id(shooter_session) as u32,
            state: BulletFlightState::spawn(DVec3::new(0.5, 10.08, 2.0), DVec3::Z, ammo_pp, 1.0),
            seed: 4242,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: false,
        });
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();
        let msgs = decode_outbound_sector0(&mut app);
        let reg_after = app.world().resource::<UavRegistry>();
        assert_eq!(
            reg_after.active_uavs[0].hit_zones[0].hp, 0.0,
            "5.45 rifle round must destroy fpv_quad_10 12 HP frame"
        );
        assert!(
            matches!(
                &reg_after.active_uavs[0].dynamics,
                UavFlightDynamics::Quad(q) if q.engine_damaged && q.phase == UavFlightPhase::BurningSpiral
            ),
            "destroyed quadrotor frame must kill motors into crash spiral"
        );
        assert!(
            msgs.iter()
                .any(|m| matches!(m, ServerMessage::WeaponHitFeedback(f) if f.target_downed)),
            "shooting down a UAV must send WeaponHitFeedback(target_downed=true), got {msgs:?}"
        );
    }

    #[test]
    fn creative_mode_reloads_infinitely_without_spare_magazines() {
        use crate::weapon_items::AMMO_ID_545_T;

        let (mut app, player, session) = setup_inventory_test_app();
        app.world_mut()
            .entity_mut(player)
            .insert(PlayerGameMode(GameMode::Creative));
        let catalog = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();

        // Equip an AK-12 loaded with only 3 tracer rounds (AMMO_ID_545_T) and ZERO spare magazines anywhere!
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<ItemTable>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(player).expect("player");
                    let mut ak12 = WeaponInstanceState::from_catalog_default(
                        &catalog,
                        ITEM_ID_AK12_2023,
                        Some(AMMO_ID_545_T),
                    )
                    .expect("ak12");
                    ak12.chamber_ammo = None;
                    ak12.mag.as_mut().unwrap().rounds.truncate(3);
                    let stack = build_weapon_stack(&ak12, next_item_nonce(), &table).unwrap();
                    assert!(replace_slot_stack(
                        player,
                        0,
                        Some((stack, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands
                    ));
                },
            )
            .unwrap();
        app.update();

        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                    action: ACTION_RELOAD_START,
                    preferred_mag_slot: -1,
                }),
            });
        app.world_mut()
            .run_system_cached(process_weapon_client_packets)
            .unwrap();
        let start_msgs = decode_outbound_sector0(&mut app);
        assert!(
            start_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponStateSync(s) if s.reload_state == 2 && s.reject_reason == REJECT_NONE
            )),
            "creative dry reload with zero spare mags must start cleanly, got {start_msgs:?}"
        );

        for _ in 0..95 {
            app.world_mut().resource_mut::<WeaponSimClock>().now_ms += 50;
            app.world_mut()
                .run_system_cached(tick_weapon_runtimes)
                .unwrap();
        }
        app.update();
        let done_msgs = decode_outbound_sector0(&mut app);
        assert!(
            done_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponStateSync(s)
                    if s.reload_state == 0 && s.mag_count == 29 && s.chamber_ammo_id == AMMO_ID_545_T
            )),
            "creative reload must chamber 1 + keep 29 tracer rounds (30 total) without spare mags, got {done_msgs:?}"
        );
    }

    #[test]
    fn melee_bash_deals_14hp_emits_flinch_without_fracture_and_draw_lockout_blocks_quickswap() {
        let (mut app, attacker, attacker_session) = setup_inventory_test_app();
        let victim_session = PlayerSession(11);
        let victim = app
            .world_mut()
            .spawn((
                Player,
                Owner(victim_session),
                Transform {
                    translation: BevyDVec3::new(0.5, 0.0, -0.9), // 1.4 m directly ahead (-Z)
                    rotation: Rotation::new(0.0, 0.0),
                },
                Slots::new(36),
                Selected(0),
                PlayerGameMode(GameMode::Survival),
                PlayerMedical::default(),
                PlayerPostureState::default(),
                PlayerWeaponRuntime::default(),
                PlayerStanceServerState::default(),
                PlayerArmorLoadout::default(),
                Pose::Standing,
            ))
            .id();

        let catalog = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<ItemTable>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(attacker).expect("attacker");
                    let ak12 = WeaponInstanceState::from_catalog_default(
                        &catalog,
                        ITEM_ID_AK12_2023,
                        Some(AMMO_ID_545_PP),
                    )
                    .expect("ak12");
                    let stack = build_weapon_stack(&ak12, 9901, &table).unwrap();
                    assert!(replace_slot_stack(
                        attacker,
                        0,
                        Some((stack, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands
                    ));
                },
            )
            .unwrap();
        app.update();

        // First DrawStart on unseen nonce 9901 -> 0.55 s fire lockout & Action=DrawFirst (3)
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: attacker,
                session: attacker_session,
                message: ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
                    movement_flags: 0,
                    event_kind: MOVEMENT_EVENT_DRAW_START,
                    roll_dir_x_q: 0,
                    roll_dir_z_q: 0,
                }),
            });
        app.world_mut()
            .run_system_cached(process_weapon_client_packets)
            .unwrap();
        let draw_msgs = decode_outbound_sector0(&mut app);
        assert!(
            draw_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::PlayerBodyAnimSync(s) if s.action_kind == BODY_ACTION_DRAW_FIRST
            )),
            "first draw must broadcast BODY_ACTION_DRAW_FIRST, got {draw_msgs:?}"
        );

        // Immediate fire attempt during draw_first lockout must be rejected!
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: attacker,
                session: attacker_session,
                message: ClientMessage::WeaponFireRequest(WeaponFireRequestMsg {
                    shot_seq: 1,
                    muzzle_world: [0.5, 1.5, 0.2],
                    aim_dir: [0.0, 0.0, -1.0],
                    ads_active: false,
                    mounted: false,
                    obstruction_q: 0,
                }),
            });
        app.world_mut()
            .run_system_cached(process_weapon_client_packets)
            .unwrap();
        let fire_reject = decode_outbound_sector0(&mut app);
        assert!(
            fire_reject.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponStateSync(s) if s.reject_reason == REJECT_DIVE_OR_CRAWL_LOCKOUT
            )),
            "firing during draw_first lockout must be rejected, got {fire_reject:?}"
        );

        // Melee bash during active draw_first lockout must be blocked; once lockout clears, hits for 14.0 HP + 0x3B flinch
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: attacker,
                session: attacker_session,
                message: ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
                    movement_flags: 0,
                    event_kind: MOVEMENT_EVENT_MELEE_BASH,
                    roll_dir_x_q: 0,
                    roll_dir_z_q: 0,
                }),
            });
        app.world_mut()
            .run_system_cached(process_weapon_client_packets)
            .unwrap();
        let blocked_bash_dmg: Vec<PlayerMedicalDamageEvent> = app
            .world_mut()
            .resource_mut::<Messages<PlayerMedicalDamageEvent>>()
            .drain()
            .collect();
        assert!(
            blocked_bash_dmg.is_empty(),
            "melee bash must be gated while draw_lockout_s > 0.0"
        );
        let _ = decode_outbound_sector0(&mut app);

        // Clear draw lockout and verify melee bash lands for exactly 14.0 HP BluntImpact + 0x3B flinch
        if let Some(mut rt) = app.world_mut().get_mut::<PlayerWeaponRuntime>(attacker) {
            rt.draw_lockout_s = 0.0;
        }
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: attacker,
                session: attacker_session,
                message: ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
                    movement_flags: 0,
                    event_kind: MOVEMENT_EVENT_MELEE_BASH,
                    roll_dir_x_q: 0,
                    roll_dir_z_q: 0,
                }),
            });
        app.world_mut()
            .run_system_cached(process_weapon_client_packets)
            .unwrap();
        let bash_msgs = decode_outbound_sector0(&mut app);
        assert!(
            bash_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::PlayerCombatFlinch(f) if f.cancel_ads && f.strength_01 > 0.5
            )),
            "melee bash must send 0x3B PlayerCombatFlinch to victim, got {bash_msgs:?}"
        );
        let dmg_events: Vec<PlayerMedicalDamageEvent> = app
            .world_mut()
            .resource_mut::<Messages<PlayerMedicalDamageEvent>>()
            .drain()
            .collect();
        assert_eq!(dmg_events.len(), 1);
        assert_eq!(dmg_events[0].player, victim);
        assert!((dmg_events[0].damage - MELEE_BASH_DAMAGE_HP).abs() < 1e-4);
        assert_eq!(dmg_events[0].cause, DamageCause::BluntImpact);
    }

    #[test]
    fn melee_bash_occluded_by_solid_wall_and_draw_lockout_is_idempotent() {
        struct WallAtX1;
        impl SmallArmsVoxelQuery for WallAtX1 {
            fn sample_ballistic(&self, pos: [i32; 3]) -> Option<(VoxelMaterialClass, f32)> {
                if pos[0] == 1 {
                    Some((VoxelMaterialClass::StoneConcrete, 1.0))
                } else {
                    None
                }
            }
            fn is_solid_collider(&self, pos: [i32; 3]) -> bool {
                pos[0] == 1
            }
        }
        let wall = WallAtX1;
        assert!(
            is_melee_target_occluded(
                Some(&wall),
                DVec3::new(0.5, 1.2, 0.5),
                DVec3::new(2.2, 1.2, 0.5)
            ),
            "solid brick wall between attacker and victim must occlude melee bash"
        );
        assert!(
            !is_melee_target_occluded(
                Some(&wall),
                DVec3::new(0.5, 1.2, 0.5),
                DVec3::new(0.5, 1.2, 1.9)
            ),
            "unobstructed target must remain bashable"
        );

        // Idempotent draw_first across SetCarriedItem + DRAW_START race, and distinct identical-rifle nonce switches
        let mut rt = PlayerWeaponRuntime::default();
        assert!(apply_weapon_draw_lockout(&mut rt, 1001));
        assert_eq!(rt.active_action_kind, BODY_ACTION_DRAW_FIRST);
        assert!((rt.draw_lockout_s - DRAW_FIRST_FIRE_LOCKOUT_S).abs() < 1e-4);
        // Duplicate DRAW_START for same weapon nonce during active lockout must NOT downgrade DRAW_FIRST to DRAW!
        assert!(!apply_weapon_draw_lockout(&mut rt, 1001));
        assert_eq!(rt.active_action_kind, BODY_ACTION_DRAW_FIRST);
        // Switching to a second identical rifle with a new nonce triggers DRAW_FIRST cleanly
        rt.draw_lockout_s = 0.0;
        assert!(apply_weapon_draw_lockout(&mut rt, 1002));
        assert_eq!(rt.active_action_kind, BODY_ACTION_DRAW_FIRST);
        // Switching back to already-drawn rifle 1001 triggers fast DRAW
        rt.draw_lockout_s = 0.0;
        assert!(apply_weapon_draw_lockout(&mut rt, 1001));
        assert_eq!(rt.active_action_kind, BODY_ACTION_DRAW);
    }

    #[test]
    fn stamina_jump_roll_bash_gates_in_survival_and_exempts_creative_spectator() {
        // Survival mode: 3 rapid jumps drain leg stamina & block roll when below 26
        let mut st = PlayerStanceServerState::default();
        assert!(!st.stamina.creative_exempt);
        let j1 = st.stamina.try_consume_jump();
        assert!(j1.allowed);
        st.stamina.step(StaminaStepInput {
            dt_s: 0.22,
            on_ground: false,
            ..Default::default()
        });
        let j2 = st.stamina.try_consume_jump();
        assert!(j2.allowed && j2.height_mult < j1.height_mult);
        st.stamina.step(StaminaStepInput {
            dt_s: 0.20,
            on_ground: false,
            ..Default::default()
        });
        st.stamina.step(StaminaStepInput {
            dt_s: 0.20,
            on_ground: false,
            ..Default::default()
        });
        let j3 = st.stamina.try_consume_jump();
        assert!(j3.allowed && j3.height_mult < j2.height_mult);
        // With 2x endurance (12 base leg cost), 3 additional jumps bring legs into exhaustion.
        for _ in 0..3 {
            for _ in 0..4 {
                st.stamina.step(StaminaStepInput {
                    dt_s: 0.20,
                    on_ground: false,
                    ..Default::default()
                });
            }
            let _ = st.stamina.try_consume_jump();
        }
        assert!(
            !st.stamina.try_consume_roll(),
            "exhausted legs must refuse roll"
        );

        // Sync message reports exhaustion & heavy exertion flags cleanly
        let sync = build_stamina_sync_msg(&st.stamina);
        assert_ne!(sync.flags & STAMINA_FLAG_LEG_EXHAUSTED, 0);
        assert_ne!(sync.flags & STAMINA_FLAG_EXERTION_HEAVY, 0);
        assert_eq!(sync.flags & STAMINA_FLAG_CREATIVE_EXEMPT, 0);

        // Creative / Spectator exemption resets stamina to 100/100 and sets CREATIVE_EXEMPT flag
        st.stamina.step(StaminaStepInput {
            dt_s: 0.05,
            creative_exempt: true,
            ..Default::default()
        });
        let creative_sync = build_stamina_sync_msg(&st.stamina);
        assert_eq!(creative_sync.leg_stamina_q, 255);
        assert_eq!(creative_sync.arm_stamina_q, 255);
        assert_ne!(creative_sync.flags & STAMINA_FLAG_CREATIVE_EXEMPT, 0);
        assert_eq!(creative_sync.flags & STAMINA_FLAG_LEG_EXHAUSTED, 0);
    }

    #[test]
    fn vehicle_exit_resets_stance_roll_and_crawl_cleanly() {
        let mut st = PlayerStanceServerState::default();
        st.controller.current = PlayerStance::Prone;
        st.controller.crawling = true;
        st.controller.mounted = true;
        st.rolling_elapsed_s = 0.2;
        st.rolling_duration_s = 0.72;
        st.roll_prone = true;
        st.movement_flags = MOVEMENT_FLAG_SPRINTING | MOVEMENT_FLAG_MOUNTED;
        st.reset_on_vehicle_exit();
        assert_eq!(st.controller.current, PlayerStance::Standing);
        assert!(!st.controller.crawling);
        assert!(!st.controller.mounted);
        assert!(!st.is_rolling());
        assert_eq!(st.movement_flags, 0);
    }

    #[test]
    fn sniper_unhelmeted_headshot_pops_head_but_helmet_prevents_head_pop() {
        use crate::weapon_items::{AMMO_ID_338_FMJ, AMMO_ID_762X54_LPS};
        use sector0_medical::ArmorZonePlate;
        use sector0_medical::armor_hook::ArmorLoadout;
        use sector0_medical::zones::PlayerMedicalState;

        assert_eq!(weapon_kind_wire(ITEM_ID_AK12_2023), 0);
        assert_eq!(weapon_kind_wire(ITEM_ID_M4A1_BLOCK2), 1);
        assert_eq!(weapon_kind_wire(ITEM_ID_AWM_338), 2);
        assert_eq!(weapon_kind_wire(ITEM_ID_SVDS), 3);
        assert_eq!(weapon_kind_wire(ITEM_ID_GLOCK17), 4);
        assert_eq!(weapon_kind_wire(ITEM_ID_DEAGLE_50), 5);

        let (mut app, _, _) = setup_inventory_test_app();
        let catalog = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();
        let ammo_338 = catalog.ammo(AMMO_ID_338_FMJ).expect("338_fmj");
        let ammo_54r = catalog.ammo(AMMO_ID_762X54_LPS).expect("762x54_lps");

        let shooter_session = PlayerSession(81);
        let shooter = app
            .world_mut()
            .spawn((
                Player,
                Owner(shooter_session),
                PlayerGameMode(GameMode::Survival),
                Transform::from_xyz(0.0, 0.0, -4.0),
                PlayerMedical::default(),
                PlayerPostureState::default(),
                PlayerStanceServerState::default(),
                PlayerArmorLoadout::default(),
            ))
            .id();
        let bare_target = app
            .world_mut()
            .spawn((
                Player,
                Owner(PlayerSession(82)),
                PlayerGameMode(GameMode::Survival),
                Transform::from_xyz(0.0, 0.0, 0.0),
                PlayerMedical::default(),
                PlayerPostureState::default(),
                PlayerStanceServerState::default(),
                PlayerArmorLoadout::default(),
            ))
            .id();
        let helmet_loadout = ArmorLoadout {
            helmet: Some(ArmorZonePlate {
                zone_mask: BodyZone::Head.bit(),
                armor_class: 4,
                durability: 50.0,
                max_durability: 50.0,
                blunt_throughput: 0.12,
                ..ArmorZonePlate::default()
            }),
            ..ArmorLoadout::default()
        };
        let helm_target = app
            .world_mut()
            .spawn((
                Player,
                Owner(PlayerSession(83)),
                PlayerGameMode(GameMode::Survival),
                Transform::from_xyz(10.0, 0.0, 0.0),
                PlayerMedical::default(),
                PlayerPostureState::default(),
                PlayerStanceServerState::default(),
                PlayerArmorLoadout(helmet_loadout.clone()),
            ))
            .id();

        // 1) AWM .338 headshot on UNHELMETED player -> escalates caliber_mm >= DISMEMBER_CALIBER_MM!
        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter,
            shooter_session,
            shooter_net_id: player_network_id(shooter_session) as u32,
            state: BulletFlightState::spawn(DVec3::new(0.0, 1.72, -2.5), DVec3::Z, ammo_338, 1.0),
            seed: 701,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: true,
        });
        // 2) SVDS 7.62x54R headshot on HELMET DOME (y=1.74) -> MUST NOT pop head!
        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter,
            shooter_session,
            shooter_net_id: player_network_id(shooter_session) as u32,
            state: BulletFlightState::spawn(DVec3::new(10.0, 1.74, -2.5), DVec3::Z, ammo_54r, 1.0),
            seed: 702,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: true,
        });
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();

        let dmg_events: Vec<PlayerMedicalDamageEvent> = app
            .world_mut()
            .resource_mut::<Messages<PlayerMedicalDamageEvent>>()
            .drain()
            .collect();
        let bare_ev = dmg_events
            .iter()
            .find(|e| e.player == bare_target)
            .expect("unhelmeted head hit emitted");
        assert_eq!(bare_ev.hit.zone, BodyZone::Head);
        assert!(
            bare_ev.caliber_mm >= DISMEMBER_CALIBER_MM,
            "unhelmeted sniper headshot must escalate caliber_mm for head pop, got {}",
            bare_ev.caliber_mm
        );
        let mut bare_med = PlayerMedicalState::default();
        let bare_outcome = apply_anatomical_damage_with_params(
            &mut bare_med,
            bare_ev.hit,
            bare_ev.damage,
            bare_ev.cause,
            bare_ev.caliber_mm,
            0.0,
            100.0,
            0.5,
            bare_ev.ballistic_wound,
        );
        assert_eq!(bare_outcome.life_state, LifeState::Dead);
        assert_eq!(
            bare_outcome.ragdoll,
            Some(DismembermentKind::ZoneDestroyed(BodyZone::Head))
        );

        if let Some(helm_ev) = dmg_events.iter().find(|e| e.player == helm_target) {
            assert!(
                helm_ev.caliber_mm < DISMEMBER_CALIBER_MM,
                "helmeted sniper headshot must NOT pop head, got caliber {}",
                helm_ev.caliber_mm
            );
            let mut helm_med = PlayerMedicalState::default();
            let helm_outcome = apply_anatomical_damage_with_params(
                &mut helm_med,
                helm_ev.hit,
                helm_ev.damage,
                helm_ev.cause,
                helm_ev.caliber_mm,
                0.0,
                100.0,
                0.5,
                helm_ev.ballistic_wound,
            );
            assert_ne!(
                helm_outcome.ragdoll,
                Some(DismembermentKind::ZoneDestroyed(BodyZone::Head)),
                "helmeted headshot must keep head intact"
            );
        }

        // 3) RagdollNpc: unhelmeted AWM headshot -> DeadTornOpen + Head bit destroyed; helmeted NPC -> head intact!
        let bare_npc = app
            .world_mut()
            .spawn(RagdollNpc::new(9001, DVec3::new(20.0, 0.0, 0.0), 0.0))
            .id();
        let mut helm_npc_comp = RagdollNpc::new(9002, DVec3::new(30.0, 0.0, 0.0), std::f32::consts::PI);
        helm_npc_comp.armor = helmet_loadout;
        let helm_npc = app.world_mut().spawn(helm_npc_comp).id();

        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter,
            shooter_session,
            shooter_net_id: player_network_id(shooter_session) as u32,
            state: BulletFlightState::spawn(DVec3::new(20.0, 1.72, -2.5), DVec3::Z, ammo_338, 1.0),
            seed: 703,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: true,
        });
        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter,
            shooter_session,
            shooter_net_id: player_network_id(shooter_session) as u32,
            state: BulletFlightState::spawn(DVec3::new(30.0, 1.74, -2.5), DVec3::Z, ammo_338, 1.0),
            seed: 704,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: true,
        });
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();

        let bare_npc_after = app.world().get::<RagdollNpc>(bare_npc).unwrap();
        assert_eq!(bare_npc_after.posture, NpcPosture::DeadTornOpen);
        assert_ne!(
            bare_npc_after.destroyed_zones_mask & BodyZone::Head.bit(),
            0
        );

        let helm_npc_after = app.world().get::<RagdollNpc>(helm_npc).unwrap();
        assert_eq!(
            helm_npc_after.destroyed_zones_mask & BodyZone::Head.bit(),
            0,
            "helmeted NPC must NOT have head destroyed"
        );

        // 4) Helmeted NPC hit in lower open front face (y=1.56, v<=0.68) still must NOT explode skull/hide 3D helmet!
        let mut face_helm_npc_comp =
            RagdollNpc::new(9003, DVec3::new(40.0, 0.0, 0.0), std::f32::consts::PI);
        face_helm_npc_comp.armor = ArmorLoadout {
            helmet: Some(ArmorZonePlate::from_gear_id("helmet_6b47", None).unwrap()),
            ..ArmorLoadout::default()
        };
        let face_helm_npc = app.world_mut().spawn(face_helm_npc_comp).id();
        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter,
            shooter_session,
            shooter_net_id: player_network_id(shooter_session) as u32,
            state: BulletFlightState::spawn(DVec3::new(40.0, 1.56, -2.5), DVec3::Z, ammo_338, 1.0),
            seed: 705,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: true,
        });
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();
        let face_helm_after = app.world().get::<RagdollNpc>(face_helm_npc).unwrap();
        assert_eq!(
            face_helm_after.destroyed_zones_mask & BodyZone::Head.bit(),
            0,
            "helmeted NPC hit in open front face must keep head/helmet intact"
        );
    }

    #[test]
    fn prone_roll_grace_prevents_server_crawl_lockout() {
        let mut st = PlayerStanceServerState::default();
        st.controller.current = PlayerStance::Prone;
        st.rolling_elapsed_s = 0.0;
        st.rolling_duration_s = ROLL_DURATION_S;
        st.roll_prone = true;
        st.post_roll_crawl_grace_s = 0.28;
        let crawl_speed = if st.is_rolling() || st.post_roll_crawl_grace_s > 0.0 {
            st.controller.crawling = false;
            st.controller.crawl_ready_delay_s = 0.0;
            0.0
        } else {
            4.5
        };
        st.controller.step(FIXED_TICK_DT_S, crawl_speed);
        assert!(!st.controller.crawling);
        assert!(st.controller.can_fire());
    }

    #[test]
    fn bullets_and_prone_muzzle_pass_over_bottom_half_slab() {
        struct BottomSlabQuery;
        impl SmallArmsVoxelQuery for BottomSlabQuery {
            fn sample_ballistic(&self, pos: [i32; 3]) -> Option<(VoxelMaterialClass, f32)> {
                if pos == [0, 0, 0] || pos == [0, 0, 2] {
                    Some((VoxelMaterialClass::StoneConcrete, 0.5))
                } else {
                    None
                }
            }
            fn intersect_voxel_shape(
                &self,
                pos: [i32; 3],
                origin: DVec3,
                dir: DVec3,
                t_enter: f64,
                t_exit: f64,
                entry_normal: Vec3,
            ) -> Option<(f64, f64, Vec3)> {
                let base = DVec3::new(f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2]));
                ray_intersect_aabb(
                    origin,
                    dir,
                    base,
                    base + DVec3::new(1.0, 0.5, 1.0),
                    t_enter,
                    t_exit,
                    entry_normal,
                )
            }
            fn is_point_in_solid_collider(&self, p: DVec3) -> bool {
                let pos = [p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32];
                if pos != [0, 0, 0] && pos != [0, 0, 2] {
                    return false;
                }
                (p.y - f64::from(pos[1])) < 0.5
            }
        }
        let q = BottomSlabQuery;
        // Shot at y=0.75 passes right through the open upper half of the bottom slab at [0, 0, 2].
        assert!(
            raycast_small_arms_voxels(&q, DVec3::new(0.5, 0.75, 0.5), DVec3::Z, 5.0, false, None)
                .is_none(),
            "bullet must fly over open upper half of bottom slab"
        );
        // Shot at y=0.25 hits the solid lower half of [0, 0, 2].
        let low_hit =
            raycast_small_arms_voxels(&q, DVec3::new(0.5, 0.25, 1.2), DVec3::Z, 5.0, false, None)
                .expect("bullet at y=0.25 must hit solid bottom slab");
        assert_eq!(low_hit.voxel, [0, 0, 2]);
        // Prone shooter lying on bottom slab [0, 0, 0] with eye=0.92, muzzle=0.84 must be allowed to shoot!
        let eye = DVec3::new(0.5, 0.92, 0.3);
        let muzzle = DVec3::new(0.5, 0.84, 0.85);
        assert!(validate_muzzle_not_wall_clipped(Some(&q), eye, muzzle));
        assert!(resolve_safe_muzzle_origin(Some(&q), eye, muzzle).is_some());
    }

    #[test]
    fn player_fire_dispersion_stays_moa_tight_in_stationary_ads_and_widens_on_jump_or_sprint_out() {
        let (mut app, player, session) = setup_inventory_test_app();
        let catalog = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<ItemTable>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(player).unwrap();
                    let ak12 = WeaponInstanceState::from_catalog_default(
                        &catalog,
                        ITEM_ID_AK12_2023,
                        Some(AMMO_ID_545_PP),
                    )
                    .unwrap();
                    let stack = build_weapon_stack(&ak12, next_item_nonce(), &table).unwrap();
                    let _ = replace_slot_stack(
                        player,
                        0,
                        Some((stack, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands,
                    );
                },
            )
            .unwrap();
        app.update();

        finish_draw(&mut app, player);
        let mut seen_bullets: HashSet<Entity> = HashSet::new();
        let mut shot_seq: u32 = 1;
        let mut fire_and_measure = |app: &mut App,
                                    ads_active: bool,
                                    ads_q: u8,
                                    ground_ticks: u8,
                                    sprint_out_s: f32|
         -> f64 {
            {
                let mut clock = app.world_mut().resource_mut::<WeaponSimClock>();
                clock.now_ms += 200;
            }
            if let Some(mut st) = app.world_mut().get_mut::<PlayerStanceServerState>(player) {
                st.steady_ground_ticks = ground_ticks;
                st.last_horiz_speed_mps = 0.0;
                st.controller.current = PlayerStance::Standing;
                st.controller.mounted = false;
                st.movement_flags = 0;
            }
            if let Some(mut rt) = app.world_mut().get_mut::<PlayerWeaponRuntime>(player) {
                rt.last_ads_01_q = ads_q;
                rt.sprint_out_remaining_s = sprint_out_s;
                rt.landing_shock_01 = 0.0;
                rt.rapid_bloom_01 = 0.0;
            }
            app.world_mut()
                .resource_mut::<Messages<Sector0ClientPacket>>()
                .write(Sector0ClientPacket {
                    entity: player,
                    session,
                    message: ClientMessage::WeaponFireRequest(WeaponFireRequestMsg {
                        shot_seq,
                        muzzle_world: [0.5, 1.62, 0.0],
                        aim_dir: [0.0, 0.0, -1.0],
                        ads_active,
                        mounted: false,
                        obstruction_q: 0,
                    }),
                });
            shot_seq += 1;
            app.world_mut()
                .run_system_cached(process_weapon_client_packets)
                .unwrap();
            app.update();

            let mut new_angle = None;
            let mut q = app.world_mut().query::<(Entity, &ActiveSmallArmsBullet)>();
            for (ent, bullet) in q.iter(app.world()) {
                if seen_bullets.insert(ent) {
                    let dir = bullet.state.proj.vel.normalize();
                    new_angle = Some(dir.dot(DVec3::NEG_Z).clamp(-1.0, 1.0).acos());
                }
            }
            new_angle.expect("valid fire request must spawn a bullet")
        };

        let mut ads_max = 0.0_f64;
        let mut ads_sum = 0.0_f64;
        for _ in 0..8 {
            let angle = fire_and_measure(&mut app, true, 255, 4, 0.0);
            ads_max = ads_max.max(angle);
            ads_sum += angle;
        }
        assert!(
            app.world()
                .get::<PlayerWeaponRuntime>(player)
                .unwrap()
                .rapid_bloom_01
                > 0.0,
            "firing must accumulate rapid_bloom_01"
        );
        let ads_mean = ads_sum / 8.0;
        assert!(
            ads_max < 0.002,
            "stationary ADS must stay within barrel MOA cone, got max={ads_max:.5} rad"
        );

        let mut jump_sum = 0.0_f64;
        for _ in 0..8 {
            jump_sum += fire_and_measure(&mut app, false, 0, 0, 0.0);
        }
        let jump_mean = jump_sum / 8.0;
        assert!(
            jump_mean > ads_mean * 15.0 && jump_mean > 0.015,
            "airborne jump shots must widen dispersion strongly: jump_mean={jump_mean:.5}, ads_mean={ads_mean:.5}"
        );

        let mut sprint_sum = 0.0_f64;
        for _ in 0..8 {
            sprint_sum += fire_and_measure(&mut app, false, 0, 4, 0.28);
        }
        let sprint_mean = sprint_sum / 8.0;
        assert!(
            sprint_mean > ads_mean * 10.0 && sprint_mean > 0.010,
            "sprint-out shots must widen dispersion strongly: sprint_mean={sprint_mean:.5}, ads_mean={ads_mean:.5}"
        );
    }

    #[test]
    fn cyclic_shotgun_reload_confirms_shells_preserves_progress_on_cancel_slot_switch_and_creative()
    {
        use sector0_protocol::messages::{
            reload_state_cycle, reload_state_phase, unpack_body_action_cycle,
        };

        let shotgun_catalog = WeaponCatalog::load_from_json(include_str!(
            "../../../assets/weapons/shotgun_test_profile.json"
        ))
        .expect("shotgun test profile must parse");

        let (mut app, player, session) = setup_inventory_test_app();
        app.insert_resource(WeaponServerRegistry {
            catalog: shotgun_catalog.clone(),
        });

        let send_client = |app: &mut App, msg: ClientMessage| -> Vec<ServerMessage> {
            app.world_mut()
                .resource_mut::<Messages<Sector0ClientPacket>>()
                .write(Sector0ClientPacket {
                    entity: player,
                    session,
                    message: msg,
                });
            app.world_mut()
                .run_system_cached(process_weapon_client_packets)
                .unwrap();
            let out = decode_outbound_sector0(app);
            app.update();
            out
        };
        let step_ticks = |app: &mut App, n: usize| -> Vec<ServerMessage> {
            let mut all = Vec::new();
            for _ in 0..n {
                app.world_mut()
                    .run_system_cached(tick_weapon_runtimes)
                    .unwrap();
                all.extend(decode_outbound_sector0(app));
                app.update();
            }
            all
        };
        let read_shell_totals = |app: &mut App, catalog: &WeaponCatalog| -> (u8, usize, usize) {
            let world = app.world_mut();
            let mut state = world.query::<(&Slots, &Selected)>();
            let mut cd_q = world.query::<&CustomData>();
            let slots = state.get(world, player).unwrap().0;
            let cd_lens = cd_q.query(world);
            let (w, _) = read_slot_weapon(slots, 0, &cd_lens, catalog).expect("shotgun in slot 0");
            let chamber = u8::from(w.chamber_ammo.is_some());
            let tube = w.mag.as_ref().map_or(0, MagazineStack::len);
            let mut boxes = 0usize;
            for s in 1..MAIN_INVENTORY_SLOTS {
                if let Some((_, bs, _)) = read_slot_ammo_box_catalog(slots, s, &cd_lens, catalog) {
                    boxes += usize::from(bs.count);
                }
            }
            (chamber, tube, boxes)
        };

        // 1) Empty heavy cyclic shotgun (0 chamber, 0/7 tube) + two partial 12g boxes (2 + 4 = 6 shells).
        let cat_init = shotgun_catalog.clone();
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<ItemTable>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(player).unwrap();
                    let mut sg = WeaponInstanceState::from_catalog_default(
                        &cat_init,
                        "shotgun_heavy_test",
                        None,
                    )
                    .expect("shotgun_heavy_test");
                    sg.chamber_ammo = None;
                    sg.bolt_locked_open = true;
                    if let Some(ref mut m) = sg.mag {
                        m.rounds.clear();
                    }
                    let w_stack =
                        build_weapon_stack_catalog(&sg, next_item_nonce(), &cat_init, &table)
                            .unwrap();
                    let b1 = build_ammo_box_stack_catalog(
                        "ammo_box_12g_test",
                        AmmoBoxStack {
                            ammo_id: 201,
                            count: 2,
                            capacity: 20,
                        },
                        next_item_nonce(),
                        &cat_init,
                        &table,
                    )
                    .unwrap();
                    let b2 = build_ammo_box_stack_catalog(
                        "ammo_box_12g_test",
                        AmmoBoxStack {
                            ammo_id: 202,
                            count: 4,
                            capacity: 20,
                        },
                        next_item_nonce(),
                        &cat_init,
                        &table,
                    )
                    .unwrap();
                    assert!(replace_slot_stack(
                        player,
                        0,
                        Some((w_stack, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands,
                    ));
                    assert!(replace_slot_stack(
                        player,
                        1,
                        Some((b1, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands,
                    ));
                    assert!(replace_slot_stack(
                        player,
                        2,
                        Some((b2, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands,
                    ));
                },
            )
            .unwrap();
        app.update();
        let _ = decode_outbound_sector0(&mut app);

        // Start dry cyclic reload -> enters CYCLIC_EMPTY_START; duplicate spam returns REJECT_RELOADING.
        let mut msgs = send_client(
            &mut app,
            ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                action: ACTION_RELOAD_START,
                preferred_mag_slot: -1,
            }),
        );
        msgs.extend(send_client(
            &mut app,
            ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                action: ACTION_RELOAD_START,
                preferred_mag_slot: -1,
            }),
        ));
        assert!(
            msgs.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponStateSync(ws)
                    if reload_state_phase(ws.reload_state) == RELOAD_PHASE_CYCLIC_EMPTY_START
                        && ws.reject_reason == REJECT_NONE
            )),
            "expected CYCLIC_EMPTY_START sync, got: {msgs:?}"
        );
        assert!(
            msgs.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponStateSync(ws) if ws.reject_reason == REJECT_RELOADING
            )),
            "expected REJECT_RELOADING on duplicate start, got: {msgs:?}"
        );

        // Step past empty_start (0.78 s = 16 ticks) -> 1 shell confirmed in chamber, enters Loop(0).
        let _ = step_ticks(&mut app, 17);
        let (ch, tube, boxes) = read_shell_totals(&mut app, &shotgun_catalog);
        assert_eq!((ch, tube, boxes), (1, 0, 5), "empty_start must confirm chamber shell");

        // Step through 2 loops (2 * 0.56 s ≈ 23 ticks) -> crosses box 1 -> box 2 cleanly!
        let loop_msgs = step_ticks(&mut app, 24);
        let (ch, tube, boxes) = read_shell_totals(&mut app, &shotgun_catalog);
        assert_eq!(
            usize::from(ch) + tube + boxes,
            6,
            "strict shell conservation across box rollover"
        );
        assert!(tube >= 2, "expected at least 2 shells confirmed in tube, got {tube}");

        // Verify PlayerBodyAnimSync carried cyclic reload phase & cycle index > 0.
        assert!(
            loop_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::PlayerBodyAnimSync(b)
                    if b.action_kind == BODY_ACTION_RELOAD_LOOP
                        && unpack_body_action_cycle(b.locomotion_flags) >= 1
            )),
            "3P PlayerBodyAnimSync must replicate cyclic reload loop and repeat index"
        );

        // Interrupt mid-loop via ACTION_RELOAD_CANCEL -> enters CYCLIC_CANCEL and preserves confirmed shells!
        let cancel_msgs = send_client(
            &mut app,
            ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                action: ACTION_RELOAD_CANCEL,
                preferred_mag_slot: -1,
            }),
        );
        assert!(cancel_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::WeaponStateSync(ws)
                if reload_state_phase(ws.reload_state) == RELOAD_PHASE_CYCLIC_CANCEL
        )));
        let (ch_pre, tube_pre, boxes_pre) = read_shell_totals(&mut app, &shotgun_catalog);
        let _ = step_ticks(&mut app, 10); // finish cancel_s (0.34 s)
        let (ch_post, tube_post, boxes_post) = read_shell_totals(&mut app, &shotgun_catalog);
        assert_eq!(
            (ch_pre, tube_pre, boxes_pre),
            (ch_post, tube_post, boxes_post),
            "cancel must preserve confirmed shells with zero dupe or loss"
        );
        assert!(
            app.world().get::<PlayerWeaponRuntime>(player).unwrap().reload.is_none(),
            "reload must return to IDLE after cancel_s"
        );

        // 2) Fire-interrupt: start tactical cyclic reload, then fire mid-reload -> transitions to Cancel cleanly.
        let start_msgs = send_client(
            &mut app,
            ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                action: ACTION_RELOAD_START,
                preferred_mag_slot: -1,
            }),
        );
        assert!(start_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::WeaponStateSync(ws)
                if reload_state_phase(ws.reload_state) == RELOAD_PHASE_CYCLIC_START
                    && reload_state_cycle(ws.reload_state) == 0
        )));
        let fire_int_msgs = send_client(
            &mut app,
            ClientMessage::WeaponFireRequest(WeaponFireRequestMsg {
                shot_seq: 1,
                aim_dir: [0.0, 0.0, -1.0],
                muzzle_world: [0.5, 1.5, 0.1],
                ads_active: false,
                mounted: false,
                obstruction_q: 0,
            }),
        );
        assert!(fire_int_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::WeaponStateSync(ws)
                if reload_state_phase(ws.reload_state) == RELOAD_PHASE_CYCLIC_CANCEL
        )));
        let _ = step_ticks(&mut app, 10);

        // 3) Slot-switch abort mid-reload -> zero dupe, zero loss.
        let _ = send_client(
            &mut app,
            ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                action: ACTION_RELOAD_START,
                preferred_mag_slot: -1,
            }),
        );
        app.world_mut().entity_mut(player).insert(Selected(5));
        let _ = step_ticks(&mut app, 2);
        assert!(app.world().get::<PlayerWeaponRuntime>(player).unwrap().reload.is_none());
        let (ch_sw, tube_sw, boxes_sw) = read_shell_totals(&mut app, &shotgun_catalog);
        assert_eq!(usize::from(ch_sw) + tube_sw + boxes_sw, 6);

        // 4) Creative mode infinite cyclic reload with zero ammo boxes in inventory!
        app.world_mut()
            .entity_mut(player)
            .insert((Selected(0), PlayerGameMode(GameMode::Creative)));
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(player).unwrap();
                    for s in 1..4u16 {
                        let _ = replace_slot_stack(
                            player,
                            s,
                            None,
                            gm,
                            true,
                            false,
                            Some(eq_src.0),
                            &mut commands,
                        );
                    }
                },
            )
            .unwrap();
        app.update();
        let _ = send_client(
            &mut app,
            ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                action: ACTION_RELOAD_START,
                preferred_mag_slot: -1,
            }),
        );
        let _ = step_ticks(&mut app, 140); // fill remaining tube slots to 8 + finish End
        let (ch_c, tube_c, _) = read_shell_totals(&mut app, &shotgun_catalog);
        assert_eq!((ch_c, tube_c), (1, 8), "Creative cyclic reload must fill full 8-shell tube");
        assert!(app.world().get::<PlayerWeaponRuntime>(player).unwrap().reload.is_none());

        // 5) Whole-magazine shotgun (`shotgun_magfed_test`) completes normal catalog-driven mag reload!
        let cat_mag = shotgun_catalog.clone();
        app.world_mut()
            .entity_mut(player)
            .insert(PlayerGameMode(GameMode::Survival));
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<ItemTable>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(player).unwrap();
                    let mut mag_sg = WeaponInstanceState::from_catalog_default(
                        &cat_mag,
                        "shotgun_magfed_test",
                        Some(201),
                    )
                    .expect("shotgun_magfed_test");
                    if let Some(ref mut m) = mag_sg.mag {
                        m.rounds.truncate(2);
                    }
                    let spare = MagazineStack::new_filled("mag_shotgun_box_8", 8, 202);
                    let w_stack =
                        build_weapon_stack_catalog(&mag_sg, next_item_nonce(), &cat_mag, &table)
                            .unwrap();
                    let m_stack =
                        build_magazine_stack_catalog(&spare, next_item_nonce(), &cat_mag, &table)
                            .unwrap();
                    assert!(replace_slot_stack(
                        player,
                        0,
                        Some((w_stack, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands,
                    ));
                    assert!(replace_slot_stack(
                        player,
                        1,
                        Some((m_stack, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands,
                    ));
                },
            )
            .unwrap();
        app.update();
        let _ = decode_outbound_sector0(&mut app);
        let mag_start = send_client(
            &mut app,
            ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                action: ACTION_RELOAD_START,
                preferred_mag_slot: 1,
            }),
        );
        assert!(mag_start.iter().any(|m| matches!(
            m,
            ServerMessage::WeaponStateSync(ws)
                if reload_state_phase(ws.reload_state) == RELOAD_PHASE_TACTICAL
        )));
        let _ = step_ticks(&mut app, 60); // > 2.35 s reload_tactical_s
        let (ch_m, tube_m, _) = read_shell_totals(&mut app, &shotgun_catalog);
        assert_eq!((ch_m, tube_m), (1, 8), "box-fed shotgun must swap to full 8-shell magazine");
    }

    #[test]
    fn shotgun_fire_spawns_8_buckshot_pellets_or_1_slug_with_single_shot_broadcast() {
        let (mut app, player, session) = setup_inventory_test_app();
        let catalog = app.world().resource::<WeaponServerRegistry>().catalog().clone();

        let send_client = |app: &mut App, msg: ClientMessage| -> Vec<ServerMessage> {
            app.world_mut()
                .resource_mut::<Messages<Sector0ClientPacket>>()
                .write(Sector0ClientPacket {
                    entity: player,
                    session,
                    message: msg,
                });
            app.world_mut()
                .run_system_cached(process_weapon_client_packets)
                .unwrap();
            let out = decode_outbound_sector0(app);
            app.update();
            out
        };

        let equip_shotgun = |app: &mut App, ammo_id: u8| {
            let cat = catalog.clone();
            app.world_mut()
                .run_system_once(
                    move |mut commands: Commands,
                          table: Res<ItemTable>,
                          eq_src: Res<EquipmentRequestSource>,
                          q: Query<&PlayerGameMode>| {
                        let gm = q.get(player).ok();
                        let w = WeaponInstanceState::from_catalog_default(
                            &cat,
                            "s0_nocturne",
                            Some(ammo_id),
                        )
                        .expect("s0_nocturne");
                        let stack = build_weapon_stack_catalog(&w, next_item_nonce(), &cat, &table)
                            .expect("weapon stack");
                        assert!(replace_slot_stack(
                            player,
                            0,
                            Some((stack, 1)),
                            gm,
                            true,
                            false,
                            Some(eq_src.0),
                            &mut commands,
                        ));
                    },
                )
                .unwrap();
            app.update();
            let _ = decode_outbound_sector0(app);
        };

        // 1) 12g_buck (ammo_id=16) must spawn 8 independent pellets in a cone with 1 shot broadcast.
        equip_shotgun(&mut app, 16);
        finish_draw(&mut app, player);
        let msgs_buck = send_client(
            &mut app,
            ClientMessage::WeaponFireRequest(WeaponFireRequestMsg {
                shot_seq: 1,
                aim_dir: [0.0, 0.0, -1.0],
                muzzle_world: [0.0, 1.62, -0.5],
                ads_active: true,
                mounted: false,
                obstruction_q: 0,
            }),
        );
        let shot_broadcasts = msgs_buck
            .iter()
            .filter(|m| matches!(m, ServerMessage::WeaponShotBroadcast(_)))
            .count();
        assert_eq!(
            shot_broadcasts, 1,
            "buckshot blast must emit exactly one shot broadcast"
        );

        let mut q = app.world_mut().query::<(Entity, &ActiveSmallArmsBullet)>();
        let buck_bullets: Vec<(Entity, DVec3)> = q
            .iter(app.world())
            .map(|(e, b)| (e, b.state.proj.vel.normalize()))
            .collect();
        assert_eq!(buck_bullets.len(), 8, "12g_buck must spawn 8 independent pellets");
        let max_pair_angle = buck_bullets
            .iter()
            .flat_map(|(_, a)| {
                buck_bullets
                    .iter()
                    .map(move |(_, b)| a.dot(*b).clamp(-1.0, 1.0).acos())
            })
            .fold(0.0_f64, f64::max);
        assert!(
            max_pair_angle > 0.015 && max_pair_angle < 0.12,
            "buckshot pellets must form a real spread cone, max_pair_angle={max_pair_angle}"
        );

        // 2) 12g_slug (ammo_id=17) must spawn exactly 1 projectile after the 0.83 s draw.
        for (e, _) in buck_bullets {
            app.world_mut().despawn(e);
        }
        equip_shotgun(&mut app, 17);
        // One selection tick + 16 ticks of presentation must still be locked.
        for _ in 0..17 {
            app.world_mut()
                .run_system_cached(tick_weapon_runtimes)
                .unwrap();
            app.update();
        }
        assert!(
            app.world()
                .get::<PlayerWeaponRuntime>(player)
                .unwrap()
                .draw_lockout_s
                > 0.0
        );
        app.world_mut()
            .run_system_cached(tick_weapon_runtimes)
            .unwrap();
        app.update();
        let _ = decode_outbound_sector0(&mut app);

        let msgs_slug = send_client(
            &mut app,
            ClientMessage::WeaponFireRequest(WeaponFireRequestMsg {
                shot_seq: 2,
                aim_dir: [0.0, 0.0, -1.0],
                muzzle_world: [0.0, 1.62, -0.5],
                ads_active: true,
                mounted: false,
                obstruction_q: 0,
            }),
        );
        let slug_broadcasts = msgs_slug
            .iter()
            .filter(|m| matches!(m, ServerMessage::WeaponShotBroadcast(_)))
            .count();
        assert_eq!(
            slug_broadcasts, 1,
            "first shotgun shot right after client draw_ready_s must not be rejected"
        );
        let slug_count = app
            .world_mut()
            .query::<&ActiveSmallArmsBullet>()
            .iter(app.world())
            .count();
        assert_eq!(slug_count, 1, "12g_slug must spawn exactly 1 projectile");

        // 3) Non-sprint drop into Prone with residual deceleration must not falsely block firing.
        let _ = send_client(
            &mut app,
            ClientMessage::PlayerStanceRequest(PlayerStanceRequestMsg {
                target_stance: PlayerStance::Prone.wire_tag(),
                from_sprint: false,
            }),
        );
        // Advance clock past RPM cooldown (165 RPM -> 364 ms) and verify prone fire succeeds.
        for _ in 0..8 {
            app.world_mut()
                .run_system_cached(tick_weapon_runtimes)
                .unwrap();
            app.update();
        }
        let _ = decode_outbound_sector0(&mut app);
        let msgs_prone = send_client(
            &mut app,
            ClientMessage::WeaponFireRequest(WeaponFireRequestMsg {
                shot_seq: 3,
                aim_dir: [0.0, 0.0, -1.0],
                muzzle_world: [0.0, 0.42, -0.42],
                ads_active: false,
                mounted: false,
                obstruction_q: 0,
            }),
        );
        assert!(
            msgs_prone
                .iter()
                .any(|m| matches!(m, ServerMessage::WeaponShotBroadcast(_))),
            "prone shotgun fire must emit WeaponShotBroadcast without false lockout"
        );
    }

    #[test]
    fn shotgun_buckshot_and_slug_lethal_knockback_scales_with_distance_and_accumulates_pellets() {
        let (mut app, shooter, shooter_session) = setup_inventory_test_app();
        let catalog = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();
        let buck = catalog.ammo(16).expect("12g_buck");
        let slug = catalog.ammo(17).expect("12g_slug");
        let shooter_net = player_network_id(shooter_session) as u32;

        // 1) Point-blank 8-pellet 12g_buck lethal blast accumulates across all pellets (>= 5.5 m/s)
        //    and cancels upright stagger so the ragdoll launches backward off its feet.
        let npc_pb = app
            .world_mut()
            .spawn(RagdollNpc::new(901, DVec3::new(0.0, 0.0, 0.0), 0.0))
            .id();
        let pb_dirs = sample_pellet_directions(
            DVec3::Z,
            buck.pellet_count,
            buck.pellet_spread_deg,
            0x1234_5678,
        );
        for (i, dir) in pb_dirs.into_iter().enumerate() {
            app.world_mut().spawn(ActiveSmallArmsBullet {
                shooter,
                shooter_session,
                shooter_net_id: shooter_net,
                state: BulletFlightState::spawn(DVec3::new(0.0, 1.25, -2.5), dir, buck, 1.0),
                seed: 500 + i as u64,
                age_s: 0.0,
                max_age_s: BULLET_MAX_AGE_S,
                last_penetrated_voxel: None,
                head_pop_unhelmeted: false,
            });
        }
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();
        let pb_after = app.world().get::<RagdollNpc>(npc_pb).unwrap();
        assert!(pb_after.is_dead(), "point-blank 8-pellet 12g_buck must kill NPC");
        assert!(pb_after.impulse.is_finite());
        assert!(
            pb_after.impulse.length() >= 5.5,
            "point-blank 8-pellet 12g_buck lethal hit must impart >= 5.5 m/s knockback, got {:?}",
            pb_after.impulse
        );
        assert_eq!(
            pb_after.fall.and_then(|f| f.stagger),
            None,
            "high-impulse shotgun blast must launch ragdoll instead of upright stagger"
        );

        // 2) Distant 35 m 12g_buck pellets (after aerodynamic drag) impart mild knockback (< 2.5 m/s).
        let npc_far = app
            .world_mut()
            .spawn(RagdollNpc::new(902, DVec3::new(10.0, 0.0, 0.0), 0.0))
            .id();
        let mut far_probe = BulletFlightState::spawn(DVec3::ZERO, DVec3::Z, buck, 1.0);
        for _ in 0..400 {
            far_probe.step(0.01);
            if far_probe.traveled_m >= 35.0 {
                break;
            }
        }
        let vel_mult_35m = far_probe.current_speed_mps() / buck.muzzle_velocity_mps;
        for (i, x_off) in [0.0_f64, 0.12].into_iter().enumerate() {
            app.world_mut().spawn(ActiveSmallArmsBullet {
                shooter,
                shooter_session,
                shooter_net_id: shooter_net,
                state: BulletFlightState::spawn(
                    DVec3::new(10.0 + x_off, 1.22, -1.5),
                    DVec3::Z,
                    buck,
                    vel_mult_35m,
                ),
                seed: 600 + i as u64,
                age_s: 0.0,
                max_age_s: BULLET_MAX_AGE_S,
                last_penetrated_voxel: None,
                head_pop_unhelmeted: false,
            });
        }
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();
        let far_after = app.world().get::<RagdollNpc>(npc_far).unwrap();
        assert!(
            far_after.impulse.length() > 0.2 && far_after.impulse.length() < 2.5,
            "distant 35 m buckshot must produce mild knockback (< 2.5 m/s), got {:?}",
            far_after.impulse
        );

        // 3) Point-blank 12g_slug lethal hit imparts strong knockback (>= 6.0 m/s).
        let npc_slug = app
            .world_mut()
            .spawn(RagdollNpc::new(903, DVec3::new(20.0, 0.0, 0.0), 0.0))
            .id();
        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter,
            shooter_session,
            shooter_net_id: shooter_net,
            state: BulletFlightState::spawn(DVec3::new(20.0, 1.65, -2.5), DVec3::Z, slug, 1.0),
            seed: 700,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: false,
        });
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();
        let slug_after = app.world().get::<RagdollNpc>(npc_slug).unwrap();
        assert!(slug_after.is_dead(), "point-blank 12g_slug headshot must kill NPC");
        assert!(
            slug_after.impulse.length() >= 6.0,
            "point-blank 12g_slug lethal hit must impart >= 6.0 m/s knockback, got {:?}",
            slug_after.impulse
        );

        // 4) Point-blank 8-pellet 12g_buck on already-dead corpse imparts bounded horizontal jolt (no launch).
        let mut dead_corpse = RagdollNpc::new(904, DVec3::new(30.0, 0.0, 0.0), 0.0);
        dead_corpse.medical.life_state = LifeState::Dead;
        dead_corpse.posture = NpcPosture::DeadIntact;
        dead_corpse.lean_dir_rad = 0.0;
        let corpse_ent = app.world_mut().spawn(dead_corpse).id();
        let corpse_dirs = sample_pellet_directions(
            DVec3::Z,
            buck.pellet_count,
            buck.pellet_spread_deg,
            0x5678_1234,
        );
        for (i, dir) in corpse_dirs.into_iter().enumerate() {
            app.world_mut().spawn(ActiveSmallArmsBullet {
                shooter,
                shooter_session,
                shooter_net_id: shooter_net,
                state: BulletFlightState::spawn(DVec3::new(30.0, 0.22, -2.0), dir, buck, 1.0),
                seed: 800 + i as u64,
                age_s: 0.0,
                max_age_s: BULLET_MAX_AGE_S,
                last_penetrated_voxel: None,
                head_pop_unhelmeted: false,
            });
        }
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();
        let corpse_after = app.world().get::<RagdollNpc>(corpse_ent).unwrap();
        assert!(
            corpse_after.impulse.length() >= 1.2
                && corpse_after.impulse.length() <= 2.81
                && corpse_after.impulse.y.abs() < 1e-5,
            "point-blank 12g_buck on dead corpse must impart bounded horizontal impulse (1.2..=2.8 m/s, vy=0), got {:?}",
            corpse_after.impulse
        );
        assert!(
            corpse_after.vel.y.abs() < 1e-5 && corpse_after.vel.length() <= 1.21,
            "dead corpse hit must keep grounded horizontal root velocity (vy=0, len<=1.2 m/s), got {:?}",
            corpse_after.vel
        );
    }

    #[test]
    fn armor_graze_angle_keeps_direct_front_side_and_back_headshots_above_30_deg() {
        // Direct forehead shot (side=0, front face normal -Z, bullet going +Z).
        let (front_deg, _) =
            estimate_armor_graze_angle_deg(BodyZone::Head, 0, 0.5, 0.78, 0.0, Vec3::Z);
        assert!(
            front_deg > 30.0,
            "direct forehead helmet shot must have graze_deg > 30, got {front_deg}"
        );

        // Direct back-of-head shot (side=1, normal +Z, bullet going -Z).
        let (back_deg, _) =
            estimate_armor_graze_angle_deg(BodyZone::Head, 1, 0.5, 0.78, 0.0, Vec3::NEG_Z);
        assert!(
            back_deg > 30.0,
            "direct back-of-head helmet shot must have graze_deg > 30, got {back_deg}"
        );

        // Direct right-side temple shot (side=2 Outer on Head = +X, bullet going -X).
        let (right_deg, right_n) =
            estimate_armor_graze_angle_deg(BodyZone::Head, 2, 0.5, 0.65, 0.0, Vec3::NEG_X);
        assert!(
            right_deg > 30.0 && right_n.x > 0.5,
            "direct right temple shot must have graze_deg > 30 and +X normal, got {right_deg} / {right_n:?}"
        );

        // Direct left-side temple shot (side=3 Inner on Head = -X, bullet going +X).
        let (left_deg, left_n) =
            estimate_armor_graze_angle_deg(BodyZone::Head, 3, 0.5, 0.65, 0.0, Vec3::X);
        assert!(
            left_deg > 30.0 && left_n.x < -0.5,
            "direct left temple shot must have graze_deg > 30 and -X normal, got {left_deg} / {left_n:?}"
        );

        // Shallow grazing skim on helmet outer front edge stays < 20 deg so ricochet still works.
        let (skim_deg, _) = estimate_armor_graze_angle_deg(
            BodyZone::Head,
            0,
            0.85,
            0.85,
            0.0,
            Vec3::new(0.75, 0.0, 0.66).normalize(),
        );
        assert!(
            skim_deg < 20.0,
            "shallow helmet edge skim must remain < 20 deg, got {skim_deg}"
        );
    }

    #[test]
    fn door_subvoxel_chord_is_symmetric_and_exit_pos_sits_on_far_face() {
        struct ThinDoorQuery {
            mat: VoxelMaterialClass,
            thickness_scale: f32,
        }
        impl SmallArmsVoxelQuery for ThinDoorQuery {
            fn sample_ballistic(&self, pos: [i32; 3]) -> Option<(VoxelMaterialClass, f32)> {
                (pos == [0, 1, 2]).then_some((self.mat, self.thickness_scale))
            }
            fn intersect_voxel_shape(
                &self,
                pos: [i32; 3],
                origin: DVec3,
                dir: DVec3,
                t_enter: f64,
                t_exit: f64,
                entry_normal: Vec3,
            ) -> Option<(f64, f64, Vec3)> {
                let base = DVec3::new(f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2]));
                ray_intersect_aabb(
                    origin,
                    dir,
                    base,
                    base + DVec3::new(1.0, 1.0, 0.1875),
                    t_enter,
                    t_exit,
                    entry_normal,
                )
            }
        }

        let catalog = WeaponServerRegistry::load_default().catalog().clone();
        let ammo_556 = catalog.ammo(5).expect("556_m855a1");
        let door = ThinDoorQuery {
            mat: VoxelMaterialClass::Wood,
            thickness_scale: 0.25,
        };

        // Front-to-back (+Z): enters at z=2.0, exits at z=2.1875.
        let hit_fwd =
            raycast_small_arms_voxels(&door, DVec3::new(0.5, 1.5, 0.5), DVec3::Z, 5.0, false, None)
                .expect("forward hit");
        assert!((hit_fwd.chord_m - 0.1875).abs() < 1e-4);
        assert!((hit_fwd.pos.z - 2.0).abs() < 1e-5);
        assert!(((hit_fwd.pos + DVec3::Z * f64::from(hit_fwd.chord_m)).z - 2.1875).abs() < 1e-5);

        // Back-to-front (-Z): enters at z=2.1875, exits at z=2.0 (identical 0.1875 m chord!).
        let hit_rev = raycast_small_arms_voxels(
            &door,
            DVec3::new(0.5, 1.5, 4.0),
            DVec3::NEG_Z,
            5.0,
            false,
            None,
        )
        .expect("reverse hit");
        assert!((hit_rev.chord_m - 0.1875).abs() < 1e-4);
        assert!((hit_rev.pos.z - 2.1875).abs() < 1e-5);
        assert!(((hit_rev.pos + DVec3::NEG_Z * f64::from(hit_rev.chord_m)).z - 2.0).abs() < 1e-5);

        // Even when segment max_dist ends inside the door voxel, chord stays full 0.1875 m.
        let hit_short = raycast_small_arms_voxels(
            &door,
            DVec3::new(0.5, 1.5, 1.5),
            DVec3::Z,
            0.55,
            false,
            None,
        )
        .expect("short-segment hit");
        assert!((hit_short.chord_m - 0.1875).abs() < 1e-4);

        // Full bullet step through wooden door places exit_pos strictly on the far surface (2.1875).
        let mut b = BulletFlightState::spawn(DVec3::new(0.5, 1.5, 0.5), DVec3::Z, ammo_556, 1.0);
        let mut seed = 42u64;
        let mut last_pen = None;
        let ev = step_bullet_against_voxels_segment(
            &mut b,
            ammo_556,
            &door,
            &mut seed,
            FIXED_TICK_DT_S,
            &mut last_pen,
        );
        assert_eq!(ev.impacts.len(), 1);
        assert!(ev.impacts[0].penetrated);
        let exit = ev.impacts[0].exit_pos.expect("wood door exit_pos");
        assert!(
            (exit[2] - 2.1875).abs() < 1e-4,
            "exit_pos must lie strictly on far door face z=2.1875, got {exit:?}"
        );
    }

    #[test]
    fn iron_and_copper_doors_block_all_small_arms_including_338_ap() {
        for name in [
            "iron_door",
            "iron_trapdoor",
            "copper_door",
            "waxed_oxidized_copper_trapdoor",
        ] {
            let (mat, scale) = classify_block_name_ballistics(name, true)
                .expect("metal door must classify");
            assert_eq!(mat, VoxelMaterialClass::MetalArmor, "{name}");
            assert!((scale - 0.75).abs() < 1e-4, "{name} scale={scale}");
        }

        struct IronDoorQuery;
        impl SmallArmsVoxelQuery for IronDoorQuery {
            fn sample_ballistic(&self, pos: [i32; 3]) -> Option<(VoxelMaterialClass, f32)> {
                (pos == [0, 1, 2])
                    .then(|| classify_block_name_ballistics("iron_door", true).unwrap())
            }
            fn intersect_voxel_shape(
                &self,
                pos: [i32; 3],
                origin: DVec3,
                dir: DVec3,
                t_enter: f64,
                t_exit: f64,
                entry_normal: Vec3,
            ) -> Option<(f64, f64, Vec3)> {
                let base = DVec3::new(f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2]));
                ray_intersect_aabb(
                    origin,
                    dir,
                    base,
                    base + DVec3::new(1.0, 1.0, 0.1875),
                    t_enter,
                    t_exit,
                    entry_normal,
                )
            }
        }

        let catalog = WeaponServerRegistry::load_default().catalog().clone();
        // 9x19 Pst (12), 5.56 M995 (6), .338 AP (9, highest pen=72) must ALL be stopped (pen_cost >= 90).
        for ammo_id in [12u8, 6, 9] {
            let ammo = catalog.ammo(ammo_id).expect("ammo");
            let mut b = BulletFlightState::spawn(DVec3::new(0.5, 1.5, 0.5), DVec3::Z, ammo, 1.0);
            let mut seed = 100 + u64::from(ammo_id);
            let mut last_pen = None;
            let ev = step_bullet_against_voxels_segment(
                &mut b,
                ammo,
                &IronDoorQuery,
                &mut seed,
                FIXED_TICK_DT_S,
                &mut last_pen,
            );
            assert!(
                !b.proj.alive,
                "iron_door must stop small arms ammo_id={ammo_id} (pen={})",
                ammo.pen_power
            );
            assert!(
                ev.impacts.iter().any(|i| {
                    i.material_class == VoxelMaterialClass::MetalArmor.wire_tag() && !i.penetrated
                }),
                "iron_door must report non-penetrating MetalArmor impact for ammo_id={ammo_id}"
            );
        }
    }

    #[test]
    fn weapon_kind_wire_maps_all_s0_weapons_accurately() {
        let catalog = WeaponServerRegistry::load_default().catalog().clone();
        assert_eq!(weapon_kind_wire_with_catalog(ITEM_ID_S0_OCHRE, &catalog), 3);
        assert_eq!(weapon_kind_wire_with_catalog(ITEM_ID_S0_CINDER, &catalog), 1);
        assert_eq!(weapon_kind_wire_with_catalog(ITEM_ID_S0_DUNE, &catalog), 1);
        assert_eq!(weapon_kind_wire_with_catalog(ITEM_ID_S0_SLATE, &catalog), 0);
        assert_eq!(weapon_kind_wire_with_catalog(ITEM_ID_S0_EMBER, &catalog), 0);
        for sg in [
            ITEM_ID_S0_NOCTURNE,
            ITEM_ID_S0_TAIGA,
            ITEM_ID_S0_RIFT,
            ITEM_ID_S0_STORM,
        ] {
            assert_eq!(weapon_kind_wire_with_catalog(sg, &catalog), 6, "{sg}");
            assert_eq!(weapon_kind_wire(sg), 6, "{sg}");
        }
        assert_eq!(weapon_kind_wire(ITEM_ID_S0_OCHRE), 3);
        assert_eq!(weapon_kind_wire(ITEM_ID_S0_CINDER), 1);
        assert_eq!(weapon_kind_wire(ITEM_ID_S0_DUNE), 1);
    }

    #[test]
    fn resolve_corpse_anatomical_hit_maps_head_positive_dir_and_legs_negative_dir() {
        let foot = DVec3::new(2.0, 0.0, 5.0);
        // lean_dir_rad = 0.0 -> dir = (0, 0, +1), right = (-1, 0, 0)
        assert_eq!(
            resolve_corpse_anatomical_hit(foot, 0.0, foot + DVec3::new(0.0, 0.2, 0.65), Vec3::NEG_Z).0,
            BodyZone::Head
        );
        assert_eq!(
            resolve_corpse_anatomical_hit(foot, 0.0, foot + DVec3::new(0.0, 0.2, 0.15), Vec3::NEG_Z).0,
            BodyZone::Thorax
        );
        assert_eq!(
            resolve_corpse_anatomical_hit(foot, 0.0, foot + DVec3::new(-0.35, 0.2, 0.15), Vec3::NEG_Z)
                .0,
            BodyZone::RightArm
        );
        assert_eq!(
            resolve_corpse_anatomical_hit(foot, 0.0, foot + DVec3::new(0.35, 0.2, 0.15), Vec3::NEG_Z)
                .0,
            BodyZone::LeftArm
        );
        assert_eq!(
            resolve_corpse_anatomical_hit(foot, 0.0, foot + DVec3::new(0.0, 0.2, -0.20), Vec3::Z).0,
            BodyZone::Stomach
        );
        assert_eq!(
            resolve_corpse_anatomical_hit(foot, 0.0, foot + DVec3::new(-0.15, 0.2, -0.65), Vec3::Z).0,
            BodyZone::RightLeg
        );
        assert_eq!(
            resolve_corpse_anatomical_hit(foot, 0.0, foot + DVec3::new(0.15, 0.2, -0.65), Vec3::Z).0,
            BodyZone::LeftLeg
        );

        // Rotated 90 deg: lean_dir_rad = FRAC_PI_2 -> dir = (+1, 0, 0), right = (0, 0, +1).
        let yaw90 = std::f32::consts::FRAC_PI_2;
        assert_eq!(
            resolve_corpse_anatomical_hit(foot, yaw90, foot + DVec3::new(0.60, 0.2, 0.0), Vec3::NEG_X)
                .0,
            BodyZone::Head
        );
        assert_eq!(
            resolve_corpse_anatomical_hit(foot, yaw90, foot + DVec3::new(-0.60, 0.2, 0.10), Vec3::X)
                .0,
            BodyZone::RightLeg
        );

        // All 4 quadrants (0..=3) are distinct across the 4 horizontal entry signs, and shooting
        // downward at a lying corpse's face always opens the front face quadrant (bit 1 == 0).
        let q0 = resolve_corpse_anatomical_hit(foot, 0.0, foot + DVec3::new(0.0, 0.2, 0.6), Vec3::new(1.0, 0.0, 1.0)).1;
        let q1 = resolve_corpse_anatomical_hit(foot, 0.0, foot + DVec3::new(0.0, 0.2, 0.6), Vec3::new(-1.0, 0.0, 1.0)).1;
        let q2 = resolve_corpse_anatomical_hit(foot, 0.0, foot + DVec3::new(0.0, 0.2, 0.6), Vec3::new(1.0, 0.0, -1.0)).1;
        let q3 = resolve_corpse_anatomical_hit(foot, 0.0, foot + DVec3::new(0.0, 0.2, 0.6), Vec3::new(-1.0, 0.0, -1.0)).1;
        assert_eq!([q0, q1, q2, q3], [0, 1, 2, 3]);
        let q_down_face = resolve_corpse_anatomical_hit(
            foot,
            0.0,
            foot + DVec3::new(0.0, 0.25, 0.72),
            Vec3::new(0.0, -0.8, 0.6).normalize(),
        )
        .1;
        assert_eq!(q_down_face & 0b10, 0, "downward shot onto corpse face must open front face (-Z)");

        // Downward shot from feet side aimed at lying head (y=0.25, along=+0.72) hits Head, NOT Thorax.
        let aim_from = foot + DVec3::new(0.0, 1.62, -1.0);
        let head_target = foot + DVec3::new(0.0, 0.25, 0.72);
        let aim_d = (head_target - aim_from).normalize();
        let t_hit = ray_segment_corpse_obb_hit(aim_from, aim_d, 5.0, foot, 0.0)
            .expect("downward shot at corpse head must hit");
        let hp = aim_from + aim_d * t_hit;
        assert_eq!(
            resolve_corpse_anatomical_hit(foot, 0.0, hp, aim_d.as_vec3()).0,
            BodyZone::Head,
            "downward shot aimed at lying head must not clip empty air above thorax"
        );
    }

    #[test]
    fn cumulative_corpse_mutilation_stages_living_invariant_momentum_and_smoke_clip() {
        use sector0_medical::ArmorZonePlate;
        use sector0_medical::armor_hook::ArmorLoadout;
        use sector0_protocol::messages::{
            BodyZone as ProtoZone, MUTILATION_STAGE_INTACT, MUTILATION_STAGE_PARTIAL,
            mutilation_stage,
        };

        let (mut app, shooter, shooter_session) = setup_inventory_test_app();
        app.insert_resource(crate::net_bridge::environment::PendingSmokeRipples(
            Vec::new(),
        ));
        let catalog = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();
        let ammo_pp = catalog.ammo(AMMO_ID_545_PP).expect("545_pp"); // 46 dmg
        let ammo_snb = catalog.ammo(11).expect("762x54_snb"); // 88 dmg, 62 pen
        let shooter_net = player_network_id(shooter_session) as u32;

        // 1) Living non-lethal shot MUST leave mutilation_mask == 0 and destroyed_zones_mask == 0,
        //    and smoke carve streak MUST stop at impact (never overshoot 44 m past target!).
        let living = app
            .world_mut()
            .spawn(RagdollNpc::new(501, DVec3::new(0.0, 0.0, 4.0), 0.0))
            .id();
        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter,
            shooter_session,
            shooter_net_id: shooter_net,
            state: BulletFlightState::spawn(DVec3::new(0.0, 1.15, 0.0), DVec3::Z, ammo_pp, 1.0),
            seed: 5101,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: false,
        });
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();
        let living_after = app.world().get::<RagdollNpc>(living).unwrap();
        assert!(!living_after.is_dead());
        assert_eq!(living_after.mutilation_mask, 0);
        assert_eq!(living_after.destroyed_zones_mask, 0);
        let ripples = &app
            .world()
            .resource::<crate::net_bridge::environment::PendingSmokeRipples>()
            .0;
        assert_eq!(ripples.len(), 1);
        assert!(
            ripples[0].1.z < 5.0,
            "stopped bullet must clip smoke carve streak at impact, got {:?}",
            ripples[0]
        );

        // 2) Running NPC killed by lethal shot preserves 100% running momentum (no * 0.35 slash).
        let mut runner = RagdollNpc::new(502, DVec3::new(10.0, 0.0, 4.0), 0.0);
        runner.vel = Vec3::new(4.5, 0.0, 0.0);
        let runner_ent = app.world_mut().spawn(runner).id();
        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter,
            shooter_session,
            shooter_net_id: shooter_net,
            state: BulletFlightState::spawn(DVec3::new(10.0, 1.65, 0.0), DVec3::Z, ammo_snb, 1.0),
            seed: 5102,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: false,
        });
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();
        let runner_after = app.world().get::<RagdollNpc>(runner_ent).unwrap();
        assert!(
            runner_after.is_dead() || runner_after.npc_is_downed(),
            "runner expected dead/downed, got posture={:?} life={:?} hp={:?} vel={:?}",
            runner_after.posture,
            runner_after.medical.life_state,
            runner_after.medical.total_hp(),
            runner_after.vel,
        );
        assert!(
            runner_after.vel.x >= 4.0,
            "lethal hit must preserve 100% running velocity (base 4.5 m/s X), got {:?}",
            runner_after.vel
        );

        // 3) Cumulative unhelmeted dead NPC headshots: 1st 5.45 (46 < 55) -> Stage 0;
        //    2nd 5.45 (92 >= 55) -> Stage 1; 5th 5.45 (230 >= 200) -> Stage 2 gnawed skull;
        //    follow-up shot into visible Stage 2 skull still registers impact/jolt (never ghosts through!).
        let mut bare_dead = RagdollNpc::new(503, DVec3::new(20.0, 0.0, 5.0), 0.0);
        bare_dead.medical.life_state = LifeState::Dead;
        bare_dead.posture = NpcPosture::DeadIntact;
        bare_dead.lean_dir_rad = 0.0;
        let bare_ent = app.world_mut().spawn(bare_dead).id();

        let shoot_head = |app: &mut App, x: f64, ammo: &AmmoDef, seed: u64| {
            app.world_mut().spawn(ActiveSmallArmsBullet {
                shooter,
                shooter_session,
                shooter_net_id: shooter_net,
                state: BulletFlightState::spawn(DVec3::new(x, 0.22, 8.0), DVec3::NEG_Z, ammo, 1.0),
                seed,
                age_s: 0.0,
                max_age_s: BULLET_MAX_AGE_S,
                last_penetrated_voxel: None,
                head_pop_unhelmeted: false,
            });
            app.world_mut()
                .run_system_cached(step_small_arms_bullets)
                .unwrap();
        };

        shoot_head(&mut app, 20.0, ammo_pp, 5201);
        assert_eq!(
            mutilation_stage(
                app.world().get::<RagdollNpc>(bare_ent).unwrap().mutilation_mask,
                ProtoZone::Head
            ),
            MUTILATION_STAGE_INTACT
        );
        shoot_head(&mut app, 20.0, ammo_pp, 5202);
        assert_eq!(
            mutilation_stage(
                app.world().get::<RagdollNpc>(bare_ent).unwrap().mutilation_mask,
                ProtoZone::Head
            ),
            MUTILATION_STAGE_PARTIAL
        );
        shoot_head(&mut app, 20.0, ammo_pp, 5203);
        shoot_head(&mut app, 20.0, ammo_pp, 5204);
        assert_eq!(
            mutilation_stage(
                app.world().get::<RagdollNpc>(bare_ent).unwrap().mutilation_mask,
                ProtoZone::Head
            ),
            MUTILATION_STAGE_PARTIAL,
            "4 rifle hits (184 < 200) must stay at Stage 1 before gnawing to Stage 2"
        );
        shoot_head(&mut app, 20.0, ammo_pp, 5205);
        let stage2_seq = {
            let n = app.world().get::<RagdollNpc>(bare_ent).unwrap();
            assert_eq!(
                mutilation_stage(n.mutilation_mask, ProtoZone::Head),
                MUTILATION_STAGE_DESTROYED
            );
            n.event_seq
        };
        // Follow-up shot into visible Stage 2 gnawed skull still jolts the corpse (never ghosts through).
        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter,
            shooter_session,
            shooter_net_id: shooter_net,
            state: BulletFlightState::spawn(DVec3::new(18.0, 0.22, 5.70), DVec3::X, ammo_pp, 1.0),
            seed: 5206,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: false,
        });
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();
        assert!(
            app.world().get::<RagdollNpc>(bare_ent).unwrap().event_seq > stage2_seq,
            "Stage 2 gnawed skull remains physically present and must register follow-up hits"
        );

        // 4) Helmeted dead NPC head: penetrating round knocks helmet off, and follow-up reaches Stage 1.
        let mut helm_dead = RagdollNpc::new(504, DVec3::new(30.0, 0.0, 5.0), 0.0);
        helm_dead.medical.life_state = LifeState::Dead;
        helm_dead.posture = NpcPosture::DeadIntact;
        helm_dead.lean_dir_rad = 0.0;
        helm_dead.helmet_visual_id = sector0_protocol::messages::NPC_HELMET_VISUAL_6B47;
        helm_dead.armor = ArmorLoadout {
            helmet: Some(ArmorZonePlate::from_gear_id("helmet_6b47", None).unwrap()),
            ..ArmorLoadout::default()
        };
        let helm_ent = app.world_mut().spawn(helm_dead).id();
        shoot_head(&mut app, 30.0, ammo_snb, 5301);
        assert_eq!(
            app.world().get::<RagdollNpc>(helm_ent).unwrap().helmet_visual_id,
            sector0_protocol::messages::NPC_HELMET_VISUAL_NONE,
            "penetrating sniper shot into dead NPC head must knock off the helmet"
        );
        shoot_head(&mut app, 30.0, ammo_snb, 5302);
        assert!(
            mutilation_stage(
                app.world().get::<RagdollNpc>(helm_ent).unwrap().mutilation_mask,
                ProtoZone::Head
            ) >= MUTILATION_STAGE_PARTIAL,
            "follow-up shot after knocking off helmet must chip dead NPC head to Stage 1+"
        );
    }

    #[test]
    fn friendly_npc_bullet_skips_survival_player_and_npc_front_plate_uses_pi_flipped_yaw() {
        use sector0_medical::ArmorZonePlate;

        let (mut app, player, shooter_session) = setup_inventory_test_app();
        let catalog = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();
        let ammo_pp = catalog.ammo(AMMO_ID_545_PP).expect("545_pp");

        // 1) TEAM_FRIENDLY NPC bullet passing straight through Survival player at (0.5, 0.0, 0.5) MUST be skipped.
        let friendly_npc = app
            .world_mut()
            .spawn(RagdollNpc::new(801, DVec3::new(0.5, 0.0, 5.0), std::f32::consts::PI))
            .id();
        app.world_mut().spawn((
            ActiveSmallArmsBullet {
                shooter: friendly_npc,
                shooter_session: PlayerSession(u64::MAX),
                shooter_net_id: 801,
                state: BulletFlightState::spawn(DVec3::new(0.5, 1.20, 3.0), DVec3::NEG_Z, ammo_pp, 1.0),
                seed: 6101,
                age_s: 0.0,
                max_age_s: BULLET_MAX_AGE_S,
                last_penetrated_voxel: None,
                head_pop_unhelmeted: false,
            },
            NpcBulletSource {
                npc_entity: friendly_npc,
                team_id: TEAM_FRIENDLY,
            },
        ));
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();
        let friendly_dmg: Vec<PlayerMedicalDamageEvent> = app
            .world_mut()
            .resource_mut::<Messages<PlayerMedicalDamageEvent>>()
            .drain()
            .collect();
        assert!(
            friendly_dmg.is_empty(),
            "TEAM_FRIENDLY NPC bullet must NEVER damage Survival player, got {friendly_dmg:?}"
        );

        // Contrast: TEAM_ENEMY NPC bullet on exact same trajectory DOES hit the Survival player.
        let enemy_npc = app
            .world_mut()
            .spawn(RagdollNpc::new(802, DVec3::new(0.5, 0.0, 6.0), std::f32::consts::PI))
            .id();
        app.world_mut().spawn((
            ActiveSmallArmsBullet {
                shooter: enemy_npc,
                shooter_session: PlayerSession(u64::MAX),
                shooter_net_id: 802,
                state: BulletFlightState::spawn(DVec3::new(0.5, 1.20, 3.0), DVec3::NEG_Z, ammo_pp, 1.0),
                seed: 6102,
                age_s: 0.0,
                max_age_s: BULLET_MAX_AGE_S,
                last_penetrated_voxel: None,
                head_pop_unhelmeted: false,
            },
            NpcBulletSource {
                npc_entity: enemy_npc,
                team_id: crate::intel_plugin::TEAM_ENEMY,
            },
        ));
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();
        let enemy_dmg: Vec<PlayerMedicalDamageEvent> = app
            .world_mut()
            .resource_mut::<Messages<PlayerMedicalDamageEvent>>()
            .drain()
            .collect();
        assert!(
            enemy_dmg.iter().any(|ev| ev.player == player),
            "TEAM_ENEMY NPC bullet must still damage Survival player"
        );

        // 2) NPC yaw_rad = 0.0 faces +Z; npc_s0_yaw(0.0) maps a frontal (-Z) shot to surface_side == 0
        //    and a rear (+Z) shot to surface_side == 1.
        let front_anat = resolve_anatomical_hit_for_stance(
            [0.0, 0.0, 0.0],
            npc_s0_yaw(0.0),
            PlayerStance::Standing,
            [0.0, 1.20, 0.15],
            [0.0, 0.0, -1.0],
        );
        assert_eq!(front_anat.zone, BodyZone::Thorax);
        assert_eq!(
            front_anat.surface_side, 0,
            "frontal shot onto npc.yaw_rad=0 (+Z facing) must resolve to surface_side == 0"
        );
        let back_anat = resolve_anatomical_hit_for_stance(
            [0.0, 0.0, 0.0],
            npc_s0_yaw(0.0),
            PlayerStance::Standing,
            [0.0, 1.20, -0.15],
            [0.0, 0.0, 1.0],
        );
        assert_eq!(back_anat.surface_side, 1);
        let (front_graze, front_n) = estimate_armor_graze_angle_deg(
            BodyZone::Thorax,
            0,
            0.5,
            0.5,
            npc_s0_yaw(0.0),
            Vec3::NEG_Z,
        );
        assert!(front_graze > 80.0 && front_n.z > 0.9);

        // End-to-end plate test: NPC facing +Z (yaw_rad = 0.0) with ONLY a Class 4 front plate.
        let thorax_mask = 1u8 << BodyZone::Thorax.wire_index();
        let mut front_only = RagdollNpc::new(803, DVec3::new(15.0, 0.0, 0.0), 0.0);
        front_only.armor.front_plate = Some(ArmorZonePlate {
            zone_mask: thorax_mask,
            armor_class: 4,
            durability: 60.0,
            max_durability: 60.0,
            blunt_throughput: 0.15,
            ..ArmorZonePlate::default()
        });
        let armored_ent = app.world_mut().spawn(front_only).id();
        let _ = decode_outbound_sector0(&mut app);

        // Frontal shot from +Z heading -Z hits the Class 4 front plate -> StoppedByArmor, zero Flesh.
        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter: player,
            shooter_session,
            shooter_net_id: player_network_id(shooter_session) as u32,
            state: BulletFlightState::spawn(DVec3::new(15.0, 1.20, 2.5), DVec3::NEG_Z, ammo_pp, 1.0),
            seed: 6103,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: false,
        });
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();
        let front_msgs = decode_outbound_sector0(&mut app);
        assert!(
            front_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::ArmorImpactEvent(imp)
                    if Some(imp.outcome) == ArmorSurfaceResult::StoppedByArmor.wire_outcome()
            )),
            "frontal shot on +Z-facing NPC must hit front plate (StoppedByArmor)"
        );
        assert!(
            !front_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponBulletImpact(imp) if imp.material_class == MATERIAL_CLASS_FLESH
            )),
            "stopped frontal shot must not emit Flesh impact"
        );

        // Rear shot from -Z heading +Z bypasses front plate and hits unarmored back -> Flesh impact.
        let hp_before_back = app
            .world()
            .get::<RagdollNpc>(armored_ent)
            .unwrap()
            .medical
            .zone(BodyZone::Thorax)
            .hp;
        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter: player,
            shooter_session,
            shooter_net_id: player_network_id(shooter_session) as u32,
            state: BulletFlightState::spawn(DVec3::new(15.0, 1.20, -2.5), DVec3::Z, ammo_pp, 1.0),
            seed: 6104,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: false,
        });
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();
        let back_msgs = decode_outbound_sector0(&mut app);
        assert!(
            back_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponBulletImpact(imp) if imp.material_class == MATERIAL_CLASS_FLESH
            )),
            "rear shot on +Z-facing NPC with front-only plate must hit unarmored back (Flesh)"
        );
        let hp_after_back = app
            .world()
            .get::<RagdollNpc>(armored_ent)
            .unwrap()
            .medical
            .zone(BodyZone::Thorax)
            .hp;
        assert!(
            hp_after_back < hp_before_back - 25.0,
            "unarmored back shot must deal full flesh thorax damage ({hp_before_back} -> {hp_after_back})"
        );
    }

    #[test]
    fn same_tick_weapon_anti_dupe_and_fresh_gun_rof_guard() {
        let (mut app, player, session) = setup_inventory_test_app();
        let catalog = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();

        // Equip fresh (shots_fired_total == 0) AK-12 with 1P87 optic in slot 0 and EOTech in slot 1.
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<ItemTable>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(player).expect("player");
                    let mut ak12 = WeaponInstanceState::from_catalog_default(
                        &catalog,
                        ITEM_ID_AK12_2023,
                        Some(AMMO_ID_545_PP),
                    )
                    .expect("ak12");
                    ak12.attachments[AttachSlotKind::Optic.index()] =
                        Some(ITEM_ID_OPTIC_1P87.to_owned());
                    let ak_stack = build_weapon_stack(&ak12, next_item_nonce(), &table).unwrap();
                    assert!(replace_slot_stack(
                        player,
                        0,
                        Some((ak_stack, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands,
                    ));
                    let eotech = build_attachment_stack(
                        ITEM_ID_OPTIC_EOTECH_EXPS3,
                        next_item_nonce(),
                        &table,
                    )
                    .unwrap();
                    assert!(replace_slot_stack(
                        player,
                        1,
                        Some((eotech, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands,
                    ));
                },
            )
            .unwrap();
        app.update();
        let _ = decode_outbound_sector0(&mut app);

        finish_draw(&mut app, player);
        // 1) Same tick: 2x Fire on a fresh (shots_fired_total == 0) gun + CycleFireMode overwrite attempt.
        {
            let mut msgs = app
                .world_mut()
                .resource_mut::<Messages<Sector0ClientPacket>>();
            for shot_seq in 1..=2u32 {
                msgs.write(Sector0ClientPacket {
                    entity: player,
                    session,
                    message: ClientMessage::WeaponFireRequest(WeaponFireRequestMsg {
                        shot_seq,
                        muzzle_world: [0.5, 1.62, 0.1],
                        aim_dir: [0.0, 0.0, -1.0],
                        ads_active: false,
                        mounted: false,
                        obstruction_q: 0,
                    }),
                });
            }
            msgs.write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                    action: ACTION_CYCLE_FIRE_MODE,
                    preferred_mag_slot: -1,
                }),
            });
        }
        app.world_mut()
            .run_system_cached(process_weapon_client_packets)
            .unwrap();
        app.update();

        let fire_msgs = decode_outbound_sector0(&mut app);
        let shot_broadcasts = fire_msgs
            .iter()
            .filter(|m| matches!(m, ServerMessage::WeaponShotBroadcast(_)))
            .count();
        assert_eq!(
            shot_broadcasts, 1,
            "fresh-gun 1-tick multi-fire burst must only fire once"
        );
        let rate_limited_count = fire_msgs
            .iter()
            .filter(|m| {
                matches!(
                    m,
                    ServerMessage::WeaponStateSync(s) if s.reject_reason == REJECT_RATE_LIMITED
                )
            })
            .count();
        assert!(
            rate_limited_count >= 2,
            "duplicate fire and same-tick fire-mode toggle must both return REJECT_RATE_LIMITED"
        );
        let bullet_count = app
            .world_mut()
            .query::<&ActiveSmallArmsBullet>()
            .iter(app.world())
            .count();
        assert_eq!(bullet_count, 1);

        let (shots_fired, mag_len) = app
            .world_mut()
            .run_system_once(
                move |players: Query<&Slots>,
                      cd: Query<&CustomData>,
                      reg: Res<WeaponServerRegistry>| {
                    let slots = players.get(player).unwrap();
                    let (w, _) = read_slot_weapon(slots, 0, &cd, reg.catalog()).unwrap();
                    (w.wear.shots_fired_total, w.mag.unwrap().len())
                },
            )
            .unwrap();
        assert_eq!(
            (shots_fired, mag_len),
            (1, 29),
            "same-tick CycleFireMode must not overwrite fired mag back to 30 rounds"
        );

        // 2) Same tick: 3x duplicate AttachSwap DETACH on slot 0 must detach the optic once, never dupe it.
        {
            let mut msgs = app
                .world_mut()
                .resource_mut::<Messages<Sector0ClientPacket>>();
            for _ in 0..3 {
                msgs.write(Sector0ClientPacket {
                    entity: player,
                    session,
                    message: ClientMessage::WeaponAttachSwapRequest(WeaponAttachSwapRequestMsg {
                        weapon_slot: 0,
                        slot_kind: AttachSlotKind::Optic.wire_tag(),
                        target_inv_slot: -1,
                    }),
                });
            }
        }
        app.world_mut()
            .run_system_cached(process_weapon_client_packets)
            .unwrap();
        app.update();

        let detach_msgs = decode_outbound_sector0(&mut app);
        assert!(
            detach_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::WeaponStateSync(s) if s.reject_reason == REJECT_RATE_LIMITED
            )),
            "duplicate same-tick AttachSwap must be rejected with REJECT_RATE_LIMITED"
        );
        let (rifle_optic, detached_1p87_count) = app
            .world_mut()
            .run_system_once(
                move |players: Query<&Slots>,
                      cd: Query<&CustomData>,
                      reg: Res<WeaponServerRegistry>| {
                    let slots = players.get(player).unwrap();
                    let (w, _) = read_slot_weapon(slots, 0, &cd, reg.catalog()).unwrap();
                    let count = (1..MAIN_INVENTORY_SLOTS)
                        .filter(|&s| {
                            read_slot_attachment(slots, s, &cd, reg.catalog())
                                .is_some_and(|(id, _)| id == ITEM_ID_OPTIC_1P87)
                        })
                        .count();
                    (
                        w.attachment_id(AttachSlotKind::Optic).map(str::to_owned),
                        count,
                    )
                },
            )
            .unwrap();
        assert_eq!(rifle_optic, None);
        assert_eq!(
            detached_1p87_count, 1,
            "3x same-tick detach must yield exactly 1 optic in inventory (zero dupe)"
        );
    }

    #[test]
    fn energy_drink_stamina_boost_grants_regen_buff_and_drawn_nonces_capped() {
        let (mut app_base, p_base, _) = setup_inventory_test_app();
        let (mut app_boost, p_boost, _) = setup_inventory_test_app();

        for (app, player, boost_s) in [
            (&mut app_base, p_base, 0.0_f32),
            (&mut app_boost, p_boost, 90.0_f32),
        ] {
            {
                let mut st = app
                    .world_mut()
                    .get_mut::<PlayerStanceServerState>(player)
                    .unwrap();
                st.stamina.leg_stamina = 40.0;
                st.steady_ground_ticks = 4;
            }
            {
                let mut med = app.world_mut().get_mut::<PlayerMedical>(player).unwrap();
                med.0.meta.adrenaline_s = 0.0;
                med.0.meta.stamina_boost_s = boost_s;
            }
            for _ in 0..20 {
                app.world_mut()
                    .run_system_cached(tick_weapon_runtimes)
                    .unwrap();
            }
        }

        let base_gain = app_base
            .world()
            .get::<PlayerStanceServerState>(p_base)
            .unwrap()
            .stamina
            .leg_stamina
            - 40.0;
        let boost_gain = app_boost
            .world()
            .get::<PlayerStanceServerState>(p_boost)
            .unwrap()
            .stamina
            .leg_stamina
            - 40.0;
        assert!(base_gain > 0.5, "baseline regen must be positive");
        assert!(
            boost_gain > base_gain * 1.45 && boost_gain < base_gain * 1.65,
            "stamina_boost_s > 0.0 must apply +55% energy drink regen buff (base={base_gain}, boost={boost_gain})"
        );

        let mut rt = PlayerWeaponRuntime::default();
        for nonce in 1..=200u64 {
            assert!(apply_weapon_draw_lockout(&mut rt, nonce));
        }
        assert_eq!(rt.drawn_nonces.len(), MAX_DRAWN_NONCES);
        assert!(!rt.drawn_nonces.contains(&1));
        assert!(rt.drawn_nonces.contains(&200));
    }

    #[test]
    fn tactical_lean_relays_with_nvg_and_clears_when_unarmed_prone_or_downed() {
        use sector0_protocol::messages::{pack_tactical_lean, unpack_tactical_lean};

        let (mut app, player, session) = setup_inventory_test_app();
        let catalog = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();

        // Equip AK-12 in slot 0 so player has an active weapon.
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<ItemTable>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(player).expect("player");
                    let ak12 = WeaponInstanceState::from_catalog_default(
                        &catalog,
                        ITEM_ID_AK12_2023,
                        Some(AMMO_ID_545_PP),
                    )
                    .expect("ak12");
                    let stack = build_weapon_stack(&ak12, next_item_nonce(), &table).unwrap();
                    assert!(replace_slot_stack(
                        player,
                        0,
                        Some((stack, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands,
                    ));
                },
            )
            .unwrap();
        app.update();
        let _ = decode_outbound_sector0(&mut app);

        let send_obs = |app: &mut App, tactical_flags: u8| -> PlayerWeaponVisualSyncMsg {
            app.world_mut()
                .resource_mut::<Messages<Sector0ClientPacket>>()
                .write(Sector0ClientPacket {
                    entity: player,
                    session,
                    message: ClientMessage::WeaponObstructionSync(WeaponObstructionSyncMsg {
                        obstruction_q: 0,
                        ads_01_q: 128,
                        tactical_flags,
                    }),
                });
            app.world_mut()
                .run_system_cached(process_weapon_client_packets)
                .unwrap();
            decode_outbound_sector0(app)
                .into_iter()
                .rev()
                .find_map(|m| match m {
                    ServerMessage::PlayerWeaponVisualSync(v) => Some(v),
                    _ => None,
                })
                .expect("WeaponObstructionSync must broadcast PlayerWeaponVisualSync")
        };

        // 1) Standing + holding weapon: relays NVG bit + signed lean nibble intact.
        let lean_right = pack_tactical_lean(1.0);
        let vis_stand = send_obs(&mut app, TACTICAL_FLAG_NVG_BIT | lean_right);
        assert_eq!(vis_stand.tactical_flags & TACTICAL_FLAG_NVG_BIT, TACTICAL_FLAG_NVG_BIT);
        assert!((unpack_tactical_lean(vis_stand.tactical_flags) - 1.0).abs() < 1e-5);

        // 2) Entering Prone clears stored lean bits and strips incoming lean while keeping NVG bit.
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::PlayerStanceRequest(PlayerStanceRequestMsg {
                    target_stance: PlayerStance::Prone.wire_tag(),
                    from_sprint: false,
                }),
            });
        app.world_mut()
            .run_system_cached(process_weapon_client_packets)
            .unwrap();
        let _ = decode_outbound_sector0(&mut app);
        let rt_prone = app.world().get::<PlayerWeaponRuntime>(player).unwrap();
        assert_eq!(rt_prone.last_tactical_flags & TACTICAL_FLAG_LEAN_MASK, 0);
        assert_eq!(rt_prone.last_tactical_flags & TACTICAL_FLAG_NVG_BIT, TACTICAL_FLAG_NVG_BIT);
        let vis_prone = send_obs(&mut app, TACTICAL_FLAG_NVG_BIT | lean_right);
        assert_eq!(vis_prone.tactical_flags & TACTICAL_FLAG_NVG_BIT, TACTICAL_FLAG_NVG_BIT);
        assert_eq!(vis_prone.tactical_flags & TACTICAL_FLAG_LEAN_MASK, 0);

        // 3) Standing + Downed clears lean bits while keeping NVG bit (both on packet and tick).
        app.world_mut()
            .get_mut::<PlayerStanceServerState>(player)
            .unwrap()
            .controller
            .current = PlayerStance::Standing;
        let _ = send_obs(&mut app, TACTICAL_FLAG_NVG_BIT | pack_tactical_lean(-1.0));
        app.world_mut()
            .get_mut::<PlayerMedical>(player)
            .unwrap()
            .0
            .life_state = LifeState::Downed { bleedout_s: 30.0 };
        app.world_mut()
            .run_system_cached(tick_weapon_runtimes)
            .unwrap();
        let rt_downed = app.world().get::<PlayerWeaponRuntime>(player).unwrap();
        assert_eq!(rt_downed.last_tactical_flags & TACTICAL_FLAG_LEAN_MASK, 0);
        assert_eq!(rt_downed.last_tactical_flags & TACTICAL_FLAG_NVG_BIT, TACTICAL_FLAG_NVG_BIT);
        let vis_downed = send_obs(&mut app, TACTICAL_FLAG_NVG_BIT | lean_right);
        assert_eq!(vis_downed.tactical_flags & TACTICAL_FLAG_LEAN_MASK, 0);
        assert_eq!(vis_downed.tactical_flags & TACTICAL_FLAG_NVG_BIT, TACTICAL_FLAG_NVG_BIT);

        // 4) Alive + unarmed (empty hotbar slot 1) clears lean bits while keeping NVG bit.
        app.world_mut()
            .get_mut::<PlayerMedical>(player)
            .unwrap()
            .0
            .life_state = LifeState::Alive;
        app.world_mut().get_mut::<Selected>(player).unwrap().0 = 1;
        let vis_unarmed = send_obs(&mut app, TACTICAL_FLAG_NVG_BIT | lean_right);
        assert_eq!(vis_unarmed.tactical_flags & TACTICAL_FLAG_LEAN_MASK, 0);
        assert_eq!(vis_unarmed.tactical_flags & TACTICAL_FLAG_NVG_BIT, TACTICAL_FLAG_NVG_BIT);
    }

    #[test]
    fn npc_vs_player_damage_mult_scales_damage_wear_and_fracture_preserving_pen_and_npc_targets() {
        use sector0_medical::ArmorZonePlate;

        let (mut app, player, _session) = setup_inventory_test_app();
        let catalog = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();
        let ammo_pp = catalog.ammo(AMMO_ID_545_PP).expect("545_pp");
        let other_shooter = app.world_mut().spawn_empty().id();
        let enemy_npc = app
            .world_mut()
            .spawn(RagdollNpc::new(951, DVec3::new(0.5, 0.0, 6.0), std::f32::consts::PI))
            .id();

        let fire_at_player = |app: &mut App, from_npc: bool| -> PlayerMedicalDamageEvent {
            let bullet = ActiveSmallArmsBullet {
                shooter: if from_npc { enemy_npc } else { other_shooter },
                shooter_session: PlayerSession(u64::MAX),
                shooter_net_id: if from_npc { 951 } else { 99 },
                state: BulletFlightState::spawn(
                    DVec3::new(0.5, 1.20, 3.0),
                    DVec3::NEG_Z,
                    ammo_pp,
                    1.0,
                ),
                seed: 7101,
                age_s: 0.0,
                max_age_s: BULLET_MAX_AGE_S,
                last_penetrated_voxel: None,
                head_pop_unhelmeted: false,
            };
            if from_npc {
                app.world_mut().spawn((
                    bullet,
                    NpcBulletSource {
                        npc_entity: enemy_npc,
                        team_id: crate::intel_plugin::TEAM_ENEMY,
                    },
                ));
            } else {
                app.world_mut().spawn(bullet);
            }
            app.world_mut()
                .run_system_cached(step_small_arms_bullets)
                .unwrap();
            let evs: Vec<PlayerMedicalDamageEvent> = app
                .world_mut()
                .resource_mut::<Messages<PlayerMedicalDamageEvent>>()
                .drain()
                .collect();
            evs.into_iter()
                .find(|e| e.player == player)
                .expect("bullet must hit Survival player")
        };

        // 1) Unarmored player: NPC bullet deals 0.70x flesh damage and 0.70x fracture chance.
        let p_unarmored = fire_at_player(&mut app, false);
        let n_unarmored = fire_at_player(&mut app, true);
        assert!(
            (n_unarmored.damage - p_unarmored.damage * NPC_VS_PLAYER_DAMAGE_MULT).abs() < 1e-3,
            "unarmored NPC damage must be 0.70x player damage: p={}, n={}",
            p_unarmored.damage,
            n_unarmored.damage
        );
        let p_frac = p_unarmored.ballistic_wound.unwrap().fracture_chance;
        let n_frac = n_unarmored.ballistic_wound.unwrap().fracture_chance;
        assert!(
            (n_frac - p_frac * NPC_VS_PLAYER_DAMAGE_MULT).abs() < 1e-4,
            "NPC fracture_chance must be 0.70x: p={p_frac}, n={n_frac}"
        );

        // 2) Class 3 UHMWPE (stop 32 < 5.45 PP pen 36): BOTH penetrate; NPC deals 0.70x damage & wear.
        let equip_plate = |app: &mut App, gear_id: &str| -> f32 {
            let plate = ArmorZonePlate::from_gear_id(gear_id, None).unwrap();
            let start_dur = plate.durability;
            let mut armor = app.world_mut().get_mut::<PlayerArmorLoadout>(player).unwrap();
            armor.0.front_plate = Some(plate);
            armor.0.back_plate = Some(plate);
            start_dur
        };
        let plate_wear = |app: &App, start_dur: f32| -> f32 {
            let armor = app.world().get::<PlayerArmorLoadout>(player).unwrap();
            let f_wear = start_dur - armor.0.front_plate.as_ref().unwrap().durability;
            let b_wear = start_dur - armor.0.back_plate.as_ref().unwrap().durability;
            f_wear.max(b_wear)
        };

        let c3_start = equip_plate(&mut app, "plate_uhmwpe_3");
        let p_c3 = fire_at_player(&mut app, false);
        let p_c3_wear = plate_wear(&app, c3_start);
        let c3_start_n = equip_plate(&mut app, "plate_uhmwpe_3");
        let n_c3 = fire_at_player(&mut app, true);
        let n_c3_wear = plate_wear(&app, c3_start_n);
        assert_eq!(p_c3.cause, DamageCause::Ballistic);
        assert_eq!(n_c3.cause, DamageCause::Ballistic, "NPC pen_power must remain 1.0x");
        assert!((n_c3.damage - p_c3.damage * NPC_VS_PLAYER_DAMAGE_MULT).abs() < 1e-3);
        assert!((n_c3_wear - p_c3_wear * NPC_VS_PLAYER_DAMAGE_MULT).abs() < 1e-3);

        // 3) Class 4 Ceramic (stop 44.5 > 5.45 PP pen 36): BOTH stopped; NPC blunt damage & wear 0.70x.
        let c4_start = equip_plate(&mut app, "plate_ceramic_4");
        let p_c4 = fire_at_player(&mut app, false);
        let p_c4_wear = plate_wear(&app, c4_start);
        let c4_start_n = equip_plate(&mut app, "plate_ceramic_4");
        let n_c4 = fire_at_player(&mut app, true);
        let n_c4_wear = plate_wear(&app, c4_start_n);
        assert_eq!(p_c4.cause, DamageCause::BluntImpact);
        assert_eq!(n_c4.cause, DamageCause::BluntImpact);
        assert!((n_c4.damage - p_c4.damage * NPC_VS_PLAYER_DAMAGE_MULT).abs() < 1e-3);
        assert!((n_c4_wear - p_c4_wear * NPC_VS_PLAYER_DAMAGE_MULT).abs() < 1e-3);

        // 4) Player->NPC and NPC->NPC damage remain 1.0x (unaffected by NPC_VS_PLAYER_DAMAGE_MULT).
        let mut target_p = RagdollNpc::new(952, DVec3::new(15.0, 0.0, 0.0), 0.0);
        target_p.team_id = crate::intel_plugin::TEAM_ENEMY;
        let hp_before = target_p.medical.total_hp();
        let ent_p = app.world_mut().spawn(target_p).id();

        let mut target_n = RagdollNpc::new(953, DVec3::new(25.0, 0.0, 0.0), 0.0);
        target_n.team_id = TEAM_FRIENDLY;
        let ent_n = app.world_mut().spawn(target_n).id();

        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter: other_shooter,
            shooter_session: PlayerSession(u64::MAX),
            shooter_net_id: 99,
            state: BulletFlightState::spawn(DVec3::new(15.0, 1.20, 3.0), DVec3::NEG_Z, ammo_pp, 1.0),
            seed: 7102,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: false,
        });
        app.world_mut().spawn((
            ActiveSmallArmsBullet {
                shooter: enemy_npc,
                shooter_session: PlayerSession(u64::MAX),
                shooter_net_id: 951,
                state: BulletFlightState::spawn(DVec3::new(25.0, 1.20, 3.0), DVec3::NEG_Z, ammo_pp, 1.0),
                seed: 7102,
                age_s: 0.0,
                max_age_s: BULLET_MAX_AGE_S,
                last_penetrated_voxel: None,
                head_pop_unhelmeted: false,
            },
            NpcBulletSource {
                npc_entity: enemy_npc,
                team_id: crate::intel_plugin::TEAM_ENEMY,
            },
        ));
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();
        let dmg_p_to_npc = hp_before - app.world().get::<RagdollNpc>(ent_p).unwrap().medical.total_hp();
        let dmg_n_to_npc = hp_before - app.world().get::<RagdollNpc>(ent_n).unwrap().medical.total_hp();
        assert!(dmg_p_to_npc > 30.0);
        assert!(
            (dmg_p_to_npc - dmg_n_to_npc).abs() < 1e-3,
            "NPC->NPC must match Player->NPC 1.0x damage: p={dmg_p_to_npc}, n={dmg_n_to_npc}"
        );
    }

    #[test]
    fn dead_corpse_single_bullet_and_buckshot_stay_bounded_and_grounded() {
        let (mut app, shooter, shooter_session) = setup_inventory_test_app();
        let catalog = app
            .world()
            .resource::<WeaponServerRegistry>()
            .catalog()
            .clone();
        let ammo_pp = catalog.ammo(AMMO_ID_545_PP).expect("545_pp");
        let ammo_338 = catalog.ammo(9).expect("338_ap");
        let ammo_buck = catalog.ammo(16).expect("12g_buck");
        let ammo_slug = catalog.ammo(17).expect("12g_slug");

        // 1) Pure knockback curve bounds for DeadCorpse.
        for ammo in [ammo_pp, ammo_slug, ammo_338] {
            let (h, v) = compute_ballistic_knockback(
                ammo,
                ammo.muzzle_velocity_mps,
                BodyZone::Thorax,
                BallisticKnockbackMode::DeadCorpse,
            );
            assert_eq!(v, 0.0, "dead-corpse single bullet must have zero vertical impulse");
            assert!(
                (0.75..=2.6).contains(&h) && h < 4.5,
                "dead-corpse single bullet {} horiz must be in [0.75, 2.6], got {h}",
                ammo.id
            );
        }
        let (buck_h, buck_v) = compute_ballistic_knockback(
            ammo_buck,
            ammo_buck.muzzle_velocity_mps,
            BodyZone::Thorax,
            BallisticKnockbackMode::DeadCorpse,
        );
        assert_eq!(buck_v, 0.0, "dead-corpse buckshot pellet must have zero vertical impulse");
        assert!(
            (0.10..=0.35).contains(&buck_h),
            "dead-corpse buckshot per-pellet horiz must be in [0.10, 0.35], got {buck_h}"
        );

        // 2) Heavy single-bullet (.338 AP) hit on dead corpse keeps vy=0 and bounded grounded vel.
        let mut dead = RagdollNpc::new(960, DVec3::new(12.0, 0.0, 0.0), 0.0);
        dead.medical.life_state = LifeState::Dead;
        dead.posture = NpcPosture::DeadIntact;
        dead.lean_dir_rad = 0.0;
        dead.vel = Vec3::new(0.5, 1.5, 0.0);
        let dead_ent = app.world_mut().spawn(dead).id();

        app.world_mut().spawn(ActiveSmallArmsBullet {
            shooter,
            shooter_session,
            shooter_net_id: player_network_id(shooter_session) as u32,
            state: BulletFlightState::spawn(DVec3::new(12.0, 0.22, -2.0), DVec3::Z, ammo_338, 1.0),
            seed: 7201,
            age_s: 0.0,
            max_age_s: BULLET_MAX_AGE_S,
            last_penetrated_voxel: None,
            head_pop_unhelmeted: false,
        });
        app.world_mut()
            .run_system_cached(step_small_arms_bullets)
            .unwrap();
        let after = app.world().get::<RagdollNpc>(dead_ent).unwrap();
        assert!(
            after.impulse.y.abs() < 1e-5
                && after.impulse.length() >= 0.75
                && after.impulse.length() <= 2.8 + 1e-4,
            "single-bullet dead corpse impulse must be horizontal and <= 2.8 m/s, got {:?}",
            after.impulse
        );
        assert!(
            after.vel.y.abs() < 1e-5 && after.vel.length() <= 1.2 + 1e-4,
            "single-bullet dead corpse root vel must stay grounded (vy=0, len<=1.2), got {:?}",
            after.vel
        );
    }
}
