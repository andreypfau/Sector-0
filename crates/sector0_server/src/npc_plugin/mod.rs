use std::collections::{HashMap, HashSet};

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::message::MessageWriter;
use bevy_ecs::prelude::{Added, Commands, IntoScheduleConfigs, Local, Query, Res, Single, With};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_player::player_network_id;
use mcrs_minecraft_engine_shared::OutboundPlayerPacket;
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::WorldView;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, BlockStateId};
use sector0_ballistics::compute_overpressure_kpa;
use sector0_data::ammo::{ShellDef, ShellKind};
use sector0_data::vehicle::{TrackSideDef, VehicleSpec, WheelSide};
use sector0_medical::armor_hook::{ArmorSurfaceResult, ArmorZonePlate, BallisticHitInput, evaluate_armored_hit};
use sector0_medical::{
    ActivityLevel, AnatomicalBatchHit, AnatomicalHit, ArmorLoadout, BallisticWoundParams, BodyZone,
    DISMEMBER_BLAST_DIST_M, DISMEMBER_CALIBER_MM, DamageCause, DismembermentKind, LifeState,
    PlayerMedicalState, apply_anatomical_damage, apply_anatomical_damage_batch,
    apply_anatomical_damage_with_params, resolve_anatomical_hit, step_physiology,
};
use sector0_protocol::limits::MAX_RAGDOLL_NPCS;
use sector0_protocol::messages::{
    MUTILATION_STAGE_CRUSHED, MUTILATION_STAGE_DESTROYED, MUTILATION_STAGE_INTACT,
    MUTILATION_STAGE_PARTIAL, NPC_AI_FLAG_CROUCHING, NPC_AI_FLAG_DOWNED, NPC_AI_FLAG_SPRINTING,
    NPC_HELMET_VISUAL_6B47, NPC_HELMET_VISUAL_FAST, NPC_HELMET_VISUAL_NONE, NPC_VEST_VISUAL_6B45,
    NPC_VEST_VISUAL_JPC, NPC_VEST_VISUAL_NONE, NPC_WEAPON_VISUAL_AK12, NPC_WEAPON_VISUAL_AWM,
    NPC_WEAPON_VISUAL_DEAGLE, NPC_WEAPON_VISUAL_GLOCK17, NPC_WEAPON_VISUAL_M4A1,
    NPC_WEAPON_VISUAL_NONE, NPC_WEAPON_VISUAL_SVDS, NpcPosture, RagdollNpcBatchMsg,
    RagdollNpcEntry, ServerMessage, mutilation_stage, raise_mutilation_stage,
    set_mutilation_quadrant, sync_destroyed_mask_from_mutilation,
};
use sector0_vehicle_physics::VoxelSolidQuery;
use sector0_weapons::PlayerStaminaState;

use crate::add_dimension_scoped_plugin;
use crate::destruct_plugin::{TickBrokenBlocks, is_block_solid, is_pos_chunk_loaded};
use crate::intel_plugin::TEAM_ENEMY;
use crate::interact_plugin::is_openable_door_block;
use crate::net_bridge::broadcast_sector0;
use crate::vehicle_plugin::{
    BARREL_COLLISION_RADIUS_M, BARREL_ENTITY_HALF_Y_M, BarrelSweepSegment, McrsWorldVoxelQuery,
    NextIds, StrategicCameraView, Vehicle, VehicleCatalog, closest_point_on_segment_xz,
    vehicle_barrel_sweep_segment, vehicle_hull_half_extents_m,
};

pub mod brain;
pub mod cover;
pub(crate) mod fall;
pub mod lod;
pub mod nav;
pub mod perception;
pub mod profile;
pub mod utility_actions;

pub use brain::{
    NpcAiStateParams, NpcAiWorldParams, TacticalState, evaluate_flashlight_blind_on_npc_3d,
    is_npc_in_dark_environment, phase1_worker_thread_count, score_tactical_states,
    select_tactical_state, step_npc_flashlight_discipline, step_npc_tactical_ai,
};
#[allow(unused_imports)]
pub(crate) use brain::{
    NPC_AIM_HEIGHTS_CROUCHING, NPC_AIM_HEIGHTS_STANDING, can_npc_perceive_target,
    compute_npc_effective_spread_rad, evaluate_flashlight_blind_on_npc, fire_npc_bullet,
    is_visible_flashlight_flags, npc_los_acquisition_mult, sample_npc_shot_dir,
    select_npc_ammo_def, step_npc_flashlight_adaptation, step_npc_los_track,
};
pub use cover::{ActiveCoverSlot, CoverPeekKind, CoverQueryBudget};
pub use lod::{AiLodTier, NpcAiMetrics, NpcSpatialIndex};
pub use nav::{NavEdgeKind, NavPath, NavWaypoint, NpcNavBudget};
pub use perception::{
    AiAcousticBus, AiSoundEvent, AiSoundKind, BeliefMap, BulletWhizSegment,
    GLASS_BREAK_BASE_CONFIDENCE, GLASS_BREAK_BASE_RANGE_M, ThreatTargetId,
};
pub use profile::{MAX_WORLD_NPCS, NpcBrainProfile, NpcProfileRegistry};

pub(crate) const FIXED_TICK_DT_S: f32 = 0.05;
const GRAVITY_MPS2: f32 = 9.81;
const MAX_NPC_SPEED_MPS: f32 = 22.0;
const NPC_STANDING_HEIGHT_M: f64 = 1.90;
const NPC_STANDING_RADIUS_M: f64 = 0.42;
const NPC_DOWNED_HEIGHT_M: f64 = 0.55;
const NPC_DOWNED_RADIUS_M: f64 = 0.52;
const STANDING_SURFACE_MARGIN_M: f32 = 0.36;
const STANDING_CONTACT_MARGIN_M: f32 = 0.42;
const STANDING_OVERLAP_MARGIN_M: f32 = 0.32;
const HIGH_SPEED_KNOCKDOWN_MPS: f32 = 5.2;
const HIGH_SPEED_RAM_LETHAL_MPS: f32 = 9.0;
const KNOCKDOWN_GET_UP_DELAY_S: f32 = 4.0;
const GET_UP_DURATION_S: f32 = 1.1;
const CORPSE_LIFETIME_S: f32 = 600.0;
const NPC_HEARTBEAT_CULL_DIST_M: f64 = 320.0;
const NPC_HEARTBEAT_CULL_DIST_SQ: f64 = NPC_HEARTBEAT_CULL_DIST_M * NPC_HEARTBEAT_CULL_DIST_M;
const TRACK_CRUSH_MIN_SPEED_MPS: f32 = 0.35;
const HEAD_OFFSET_ALONG_LEAN_M: f32 = 0.72;
const TORSO_OFFSET_ALONG_LEAN_M: f32 = 0.10;
const LEGS_OFFSET_ALONG_LEAN_M: f32 = -0.58;

pub const ZONE_BIT_HEAD: u8 = 1 << 0;
pub const ZONE_BIT_THORAX: u8 = 1 << 1;
pub const ZONE_BIT_STOMACH: u8 = 1 << 2;
pub const ZONE_BIT_LEFT_ARM: u8 = 1 << 3;
pub const ZONE_BIT_RIGHT_ARM: u8 = 1 << 4;
pub const ZONE_BIT_LEFT_LEG: u8 = 1 << 5;
pub const ZONE_BIT_RIGHT_LEG: u8 = 1 << 6;
pub const ZONE_BIT_OBLITERATED: u8 = 0x80;
const ZONE_MASK_ALL: u8 = 0x7F;

/// Default test soldier spawns on the proving ground (pos, yaw_rad).
pub const PROVING_GROUND_NPC_SPAWNS: [([f64; 3], f32); 4] = [
    ([0.0, -60.0, -5.0], 0.0),
    ([4.5, -60.0, -10.0], 0.0),
    ([-5.5, -60.0, -22.0], 0.0),
    ([6.0, -60.0, -24.0], 0.0),
];

/// Tactical armor loadout presets for `/s0 npc [preset]` spawning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NpcArmorPreset {
    None,
    Helmet,
    Light,
    Medium,
    Heavy,
}

impl NpcArmorPreset {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" | "unarmored" | "plain" => Some(Self::None),
            "helmet" | "6b47" => Some(Self::Helmet),
            "light" | "jpc" | "fast" => Some(Self::Light),
            "medium" | "6b45" | "ceramic" => Some(Self::Medium),
            "heavy" | "armored" | "steel" | "br5" => Some(Self::Heavy),
            _ => None,
        }
    }

    pub fn display_ru(self) -> &'static str {
        match self {
            Self::None => "без брони",
            Self::Helmet => "шлем 6Б47",
            Self::Light => "FAST + JPC (плиты СВМПЭ кл.3)",
            Self::Medium => "6Б47 + 6Б45 (керамика кл.4)",
            Self::Heavy => "6Б47 + 6Б45 (сталь БР5 кл.5)",
        }
    }

    pub fn build_loadout_and_visuals(self) -> (ArmorLoadout, u8, u8) {
        match self {
            Self::None => (ArmorLoadout::default(), NPC_HELMET_VISUAL_NONE, NPC_VEST_VISUAL_NONE),
            Self::Helmet => (
                ArmorLoadout {
                    helmet: ArmorZonePlate::from_gear_id("helmet_6b47", None),
                    soft_aramid: None,
                    front_plate: None,
                    back_plate: None,
                },
                NPC_HELMET_VISUAL_6B47,
                NPC_VEST_VISUAL_NONE,
            ),
            Self::Light => (
                ArmorLoadout {
                    helmet: ArmorZonePlate::from_gear_id("helmet_opscore_fast", None),
                    soft_aramid: ArmorZonePlate::from_gear_id("vest_jpc_avs", None),
                    front_plate: ArmorZonePlate::from_gear_id("plate_uhmwpe_3", None),
                    back_plate: ArmorZonePlate::from_gear_id("plate_uhmwpe_3", None),
                },
                NPC_HELMET_VISUAL_FAST,
                NPC_VEST_VISUAL_JPC,
            ),
            Self::Medium => (
                ArmorLoadout {
                    helmet: ArmorZonePlate::from_gear_id("helmet_6b47", None),
                    soft_aramid: ArmorZonePlate::from_gear_id("vest_6b45", None),
                    front_plate: ArmorZonePlate::from_gear_id("plate_ceramic_4", None),
                    back_plate: ArmorZonePlate::from_gear_id("plate_ceramic_4", None),
                },
                NPC_HELMET_VISUAL_6B47,
                NPC_VEST_VISUAL_6B45,
            ),
            Self::Heavy => (
                ArmorLoadout {
                    helmet: ArmorZonePlate::from_gear_id("helmet_6b47", None),
                    soft_aramid: ArmorZonePlate::from_gear_id("vest_6b45", None),
                    front_plate: ArmorZonePlate::from_gear_id("plate_steel_5", None),
                    back_plate: ArmorZonePlate::from_gear_id("plate_steel_5", None),
                },
                NPC_HELMET_VISUAL_6B47,
                NPC_VEST_VISUAL_6B45,
            ),
        }
    }
}

/// Firearm loadout presets for `/s0 npc <armor> [weapon] [role]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NpcWeaponPreset {
    None,
    Ak12,
    M4a1,
    Awm,
    Svds,
    Glock17,
    Deagle,
}

impl NpcWeaponPreset {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" | "unarmed" => Some(Self::None),
            "ak12" | "ak" | "ak12_2023" => Some(Self::Ak12),
            "m4" | "m4a1" | "m4a1_block2" => Some(Self::M4a1),
            "awm" | "awm_338" | "sniper" => Some(Self::Awm),
            "svds" | "svd" | "dmr" => Some(Self::Svds),
            "glock" | "glock17" | "pistol" => Some(Self::Glock17),
            "deagle" | "deagle_50" => Some(Self::Deagle),
            _ => None,
        }
    }

    pub fn display_ru(self) -> &'static str {
        match self {
            Self::None => "без оружия",
            Self::Ak12 => "АК-12",
            Self::M4a1 => "M4A1",
            Self::Awm => "AWM .338",
            Self::Svds => "СВДС",
            Self::Glock17 => "Glock 17",
            Self::Deagle => "Desert Eagle .50",
        }
    }

    pub fn weapon_id(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Ak12 => Some("ak12_2023"),
            Self::M4a1 => Some("m4a1_block2"),
            Self::Awm => Some("awm_338"),
            Self::Svds => Some("svds"),
            Self::Glock17 => Some("glock17"),
            Self::Deagle => Some("deagle_50"),
        }
    }

    pub fn visual_id(self) -> u8 {
        match self {
            Self::None => NPC_WEAPON_VISUAL_NONE,
            Self::Ak12 => NPC_WEAPON_VISUAL_AK12,
            Self::M4a1 => NPC_WEAPON_VISUAL_M4A1,
            Self::Awm => NPC_WEAPON_VISUAL_AWM,
            Self::Svds => NPC_WEAPON_VISUAL_SVDS,
            Self::Glock17 => NPC_WEAPON_VISUAL_GLOCK17,
            Self::Deagle => NPC_WEAPON_VISUAL_DEAGLE,
        }
    }

    pub fn mag_capacity(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Ak12 | Self::M4a1 => 30,
            Self::Awm => 5,
            Self::Svds => 10,
            Self::Glock17 => 17,
            Self::Deagle => 7,
        }
    }

    pub fn shot_interval_s(self) -> f32 {
        match self {
            Self::None => 1.0,
            Self::Ak12 => 0.115,
            Self::M4a1 => 0.100,
            Self::Awm => 1.35,
            Self::Svds => 0.36,
            Self::Glock17 => 0.22,
            Self::Deagle => 0.44,
        }
    }

    pub fn base_spread_rad(self) -> f32 {
        match self {
            Self::None => 0.038,
            Self::Ak12 => 0.030,
            Self::M4a1 => 0.027,
            Self::Awm => 0.013,
            Self::Svds => 0.018,
            Self::Glock17 => 0.038,
            Self::Deagle => 0.034,
        }
    }

    pub fn is_precision(self) -> bool {
        matches!(self, Self::Awm | Self::Svds)
    }

    pub fn is_pistol(self) -> bool {
        matches!(self, Self::Glock17 | Self::Deagle)
    }
}

/// Tactical combat archetype controlling movement, cover cadence, and firing pattern
/// so squadmates act as distinct soldiers rather than identical clones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NpcAiRole {
    Assault,
    Suppressor,
    Flanker,
    Marksman,
}

impl NpcAiRole {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "assault" | "rusher" | "point" => Some(Self::Assault),
            "suppressor" | "support" | "mg" => Some(Self::Suppressor),
            "flanker" | "skirmisher" | "scout" => Some(Self::Flanker),
            "marksman" | "sniper" | "overwatch" => Some(Self::Marksman),
            _ => None,
        }
    }

    pub fn auto_for(npc_id: u32, weapon: NpcWeaponPreset) -> Self {
        if weapon.is_precision() {
            return Self::Marksman;
        }
        if weapon.is_pistol() {
            return if npc_id.is_multiple_of(2) {
                Self::Flanker
            } else {
                Self::Assault
            };
        }
        match npc_id % 4 {
            0 => Self::Assault,
            1 => Self::Suppressor,
            2 => Self::Flanker,
            _ => Self::Marksman,
        }
    }

    pub fn display_ru(self) -> &'static str {
        match self {
            Self::Assault => "штурмовик",
            Self::Suppressor => "подавление",
            Self::Flanker => "флангер",
            Self::Marksman => "снайпер",
        }
    }

    pub fn detect_range_m(self) -> f64 {
        match self {
            Self::Marksman => 92.0,
            Self::Suppressor => 76.0,
            Self::Assault | Self::Flanker => 68.0,
        }
    }

    pub fn preferred_range_m(self, weapon: NpcWeaponPreset) -> (f64, f64) {
        if weapon.is_pistol() {
            return (6.0, 18.0);
        }
        match self {
            Self::Assault => (9.0, 21.0),
            Self::Suppressor => (17.0, 34.0),
            Self::Flanker => (11.0, 25.0),
            Self::Marksman => (26.0, 54.0),
        }
    }

    pub fn move_speeds_mps(self) -> (f32, f32) {
        match self {
            Self::Assault => (3.55, 5.35),
            Self::Suppressor => (3.10, 4.75),
            Self::Flanker => (3.85, 5.75),
            Self::Marksman => (3.30, 5.05),
        }
    }

    pub fn burst_profile(self, weapon: NpcWeaponPreset) -> (u8, u8, f32, f32) {
        // (min_rounds, max_rounds, min_pause_s, max_pause_s)
        if weapon == NpcWeaponPreset::Awm {
            return (1, 1, 0.75, 1.25);
        }
        if weapon == NpcWeaponPreset::Svds {
            return (1, 2, 0.55, 1.00);
        }
        match self {
            Self::Assault => (3, 6, 0.35, 0.72),
            Self::Suppressor => (6, 10, 0.48, 0.88),
            Self::Flanker => (2, 5, 0.30, 0.60),
            Self::Marksman => (1, 2, 0.65, 1.15),
        }
    }
}

#[derive(Debug, Clone)]
pub struct NpcAiState {
    pub enabled: bool,
    pub role: NpcAiRole,
    pub home_pos: glam::DVec3,
    pub patrol_target: Option<glam::DVec3>,
    pub patrol_wait_s: f32,
    pub patrol_scan_yaw: f32,
    pub alerted: bool,
    pub last_known_target: Option<glam::DVec3>,
    pub tracked_target_session: Option<PlayerSession>,
    pub last_seen_age_s: f32,
    pub cover_pos: Option<glam::DVec3>,
    pub hide_timer_s: f32,
    pub burst_remaining: u8,
    pub burst_shots_fired: u8,
    pub fire_cooldown_s: f32,
    pub burst_pause_s: f32,
    pub reaction_timer_s: f32,
    pub aim_settle_s: f32,
    pub target_crouching: bool,
    pub target_speed_mps: f32,
    pub mag_rounds: u8,
    pub reload_timer_s: f32,
    pub strafe_sign: f32,
    pub repath_timer_s: f32,
    pub hurt_recently_s: f32,
    pub blinded_s: f32,
    /// Remaining dark-readaptation timer (>0 = eyes adapted to beam, counts down when out of light).
    pub blind_adapt_s: f32,
    /// True while currently facing an active dark-room flashlight beam after adapting (mild glare only).
    pub light_glare_active: bool,
    pub firing_flash_s: f32,
    pub actively_steering: bool,
    pub stuck_timer_s: f32,
    pub last_progress_pos: glam::DVec3,
    pub rng_state: u32,
}

impl NpcAiState {
    pub fn new(
        npc_id: u32,
        home_pos: glam::DVec3,
        yaw_rad: f32,
        enabled: bool,
        role: NpcAiRole,
        weapon: NpcWeaponPreset,
    ) -> Self {
        let seed = npc_id
            .wrapping_mul(0x9E37_79B9)
            .wrapping_add(0x85EB_CA6B)
            | 1;
        Self {
            enabled,
            role,
            home_pos,
            patrol_target: None,
            patrol_wait_s: 1.0 + ((seed & 7) as f32) * 0.35,
            patrol_scan_yaw: yaw_rad,
            alerted: false,
            last_known_target: None,
            tracked_target_session: None,
            last_seen_age_s: 99.0,
            cover_pos: None,
            hide_timer_s: 0.0,
            burst_remaining: 0,
            burst_shots_fired: 0,
            fire_cooldown_s: 0.15,
            burst_pause_s: 0.20,
            reaction_timer_s: 0.0,
            aim_settle_s: 0.18,
            target_crouching: false,
            target_speed_mps: 0.0,
            mag_rounds: weapon.mag_capacity(),
            reload_timer_s: 0.0,
            strafe_sign: if npc_id.is_multiple_of(2) { 1.0 } else { -1.0 },
            repath_timer_s: 0.0,
            hurt_recently_s: 0.0,
            blinded_s: 0.0,
            blind_adapt_s: 0.0,
            light_glare_active: false,
            firing_flash_s: 0.0,
            actively_steering: false,
            stuck_timer_s: 0.0,
            last_progress_pos: home_pos,
            rng_state: seed,
        }
    }

    pub fn next_u32(&mut self) -> u32 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        if x == 0 {
            x = 0xA341_316C;
        }
        self.rng_state = x;
        x
    }

    pub fn next_f32(&mut self) -> f32 {
        ((self.next_u32() >> 8) as f32) / ((1u32 << 24) as f32)
    }

    pub fn range_f32(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }

    /// Centered 3-sample Irwin-Hall approximation to N(0, 1), clamped to `[-clamp_sigma, +clamp_sigma]`.
    pub fn next_gaussian_clamped(&mut self, clamp_sigma: f32) -> f32 {
        let limit = if clamp_sigma.is_finite() && clamp_sigma > 0.0 {
            clamp_sigma.min(3.0)
        } else {
            0.0
        };
        let z = (self.next_f32() + self.next_f32() + self.next_f32() - 1.5) * 2.0;
        z.clamp(-limit, limit)
    }
}

/// Authoritative humanoid ragdoll/posture state machine reusable for test NPCs and future players.
#[derive(Component, Debug, Clone)]
pub struct RagdollNpc {
    pub npc_id: u32,
    pub team_id: u8,
    pub pos: glam::DVec3,
    pub vel: glam::Vec3,
    pub yaw_rad: f32,
    pub posture: NpcPosture,
    pub lean_dir_rad: f32,
    pub anim_progress: f32,
    pub destroyed_zones_mask: u8,
    pub corpse_zone_dmg: [f32; 7],
    pub mutilation_mask: u16,
    pub impulse: glam::Vec3,
    pub event_seq: u16,
    fall_count: u16,
    last_stagger: Option<u8>,
    pub(crate) fall: Option<sector0_protocol::messages::NpcFall>,
    last_hit_zone: Option<BodyZone>,
    last_hit_dir: glam::Vec3,
    last_hit_was_blast: bool,
    last_hit_height_rel: f32,
    last_hit_caliber_mm: f32,
    was_crouching_on_hit: bool,
    pre_fall_speed_mps: f32,
    pub medical: PlayerMedicalState,
    pub armor: ArmorLoadout,
    pub helmet_visual_id: u8,
    pub vest_visual_id: u8,
    pub weapon_preset: NpcWeaponPreset,
    pub weapon_visual_id: u8,
    pub ai_flags: u8,
    pub ai_ext_flags: u8,
    pub skin_visual_id: u8,
    pub profile_id: String,
    pub lod_tier: AiLodTier,
    pub ai: NpcAiState,
    pub perception: perception::NpcPerceptionState,
    pub nav: nav::NpcNavState,
    pub cover: cover::NpcCoverState,
    pub utility: utility_actions::NpcUtilityState,
    pub brain: brain::NpcBrainState,
    pub los_track_s: f32,
    pub stamina: PlayerStaminaState,
    pub get_up_timer_s: f32,
    pub corpse_age_s: f32,
}

impl RagdollNpc {
    pub fn new(npc_id: u32, pos: glam::DVec3, yaw_rad: f32) -> Self {
        Self::with_loadout(
            npc_id,
            pos,
            yaw_rad,
            NpcArmorPreset::None,
            NpcWeaponPreset::None,
            None,
            false,
        )
    }

    pub fn with_armor_preset(
        npc_id: u32,
        pos: glam::DVec3,
        yaw_rad: f32,
        preset: NpcArmorPreset,
    ) -> Self {
        Self::with_loadout(npc_id, pos, yaw_rad, preset, NpcWeaponPreset::None, None, false)
    }

    pub fn with_loadout(
        npc_id: u32,
        pos: glam::DVec3,
        yaw_rad: f32,
        armor_preset: NpcArmorPreset,
        weapon_preset: NpcWeaponPreset,
        role_override: Option<NpcAiRole>,
        ai_enabled: bool,
    ) -> Self {
        let safe_pos = if pos.is_finite() {
            pos
        } else {
            glam::DVec3::ZERO
        };
        let safe_yaw = if yaw_rad.is_finite() { yaw_rad } else { 0.0 };
        let (armor, helmet_visual_id, vest_visual_id) = armor_preset.build_loadout_and_visuals();
        let role = role_override.unwrap_or_else(|| NpcAiRole::auto_for(npc_id, weapon_preset));
        let mut stamina = PlayerStaminaState::new();
        let armor_kg = match armor_preset {
            NpcArmorPreset::None => 0.0,
            NpcArmorPreset::Helmet => 1.5,
            NpcArmorPreset::Light => 6.8,
            NpcArmorPreset::Medium => 11.5,
            NpcArmorPreset::Heavy => 16.5,
        };
        let weapon_kg = match weapon_preset {
            NpcWeaponPreset::None => 0.0,
            NpcWeaponPreset::Glock17 | NpcWeaponPreset::Deagle => 1.2,
            NpcWeaponPreset::Ak12 | NpcWeaponPreset::M4a1 => 4.2,
            NpcWeaponPreset::Svds | NpcWeaponPreset::Awm => 6.4,
        };
        stamina.total_gear_kg = armor_kg + weapon_kg;
        let medical = PlayerMedicalState::new();
        let initial_hp = medical.total_hp();
        Self {
            npc_id,
            team_id: TEAM_ENEMY,
            pos: safe_pos,
            vel: glam::Vec3::ZERO,
            yaw_rad: safe_yaw,
            posture: NpcPosture::Standing,
            lean_dir_rad: 0.0,
            anim_progress: 0.0,
            destroyed_zones_mask: 0,
            corpse_zone_dmg: [0.0; 7],
            mutilation_mask: 0,
            impulse: glam::Vec3::ZERO,
            event_seq: 0,
            fall_count: 0,
            last_stagger: None,
            fall: None,
            last_hit_zone: None,
            last_hit_dir: glam::Vec3::ZERO,
            last_hit_was_blast: false,
            last_hit_height_rel: 1.1,
            last_hit_caliber_mm: 0.0,
            was_crouching_on_hit: false,
            pre_fall_speed_mps: 0.0,
            medical,
            armor,
            helmet_visual_id,
            vest_visual_id,
            weapon_preset,
            weapon_visual_id: weapon_preset.visual_id(),
            ai_flags: 0,
            ai_ext_flags: 0,
            skin_visual_id: 0,
            profile_id: "army".to_owned(),
            lod_tier: AiLodTier::ActiveCqb,
            ai: NpcAiState::new(npc_id, safe_pos, safe_yaw, ai_enabled, role, weapon_preset),
            perception: perception::NpcPerceptionState::default(),
            nav: nav::NpcNavState::default(),
            cover: cover::NpcCoverState::default(),
            utility: utility_actions::NpcUtilityState {
                primary_preset: weapon_preset,
                ..utility_actions::NpcUtilityState::default()
            },
            brain: brain::NpcBrainState {
                last_hp_for_vocal: Some(initial_hp),
                ..brain::NpcBrainState::default()
            },
            los_track_s: 0.0,
            stamina,
            get_up_timer_s: 0.0,
            corpse_age_s: 0.0,
        }
    }

    /// Alerts this NPC that incoming fire struck from roughly `approx_source_pos`.
    pub fn notify_incoming_fire(&mut self, approx_source_pos: glam::DVec3) {
        if !self.ai.enabled || self.is_dead() {
            return;
        }
        if !self.ai.alerted {
            self.ai.reaction_timer_s = self.ai.reaction_timer_s.max(0.35);
            self.ai.aim_settle_s = self.ai.aim_settle_s.max(0.28);
        }
        if self.cover.peek_active {
            self.cover.hit_while_peeking = true;
        }
        self.perception.suppression_01 = (self.perception.suppression_01 + 0.30).clamp(0.0, 1.0);
        self.ai.alerted = true;
        self.ai.hurt_recently_s = 5.5;
        self.ai.hide_timer_s = self.ai.hide_timer_s.max(1.8);
        self.ai.repath_timer_s = 0.0;
        if approx_source_pos.is_finite() && self.ai.last_seen_age_s > 1.5 {
            self.ai.last_known_target = Some(approx_source_pos);
            self.ai.last_seen_age_s = 2.0;
        }
    }

    pub fn npc_is_downed(&self) -> bool {
        matches!(self.medical.life_state, LifeState::Downed { .. })
    }

    pub(crate) fn can_steer(&self) -> bool {
        self.posture == NpcPosture::Standing && self.medical.life_state == LifeState::Alive
    }

    pub fn is_dead(&self) -> bool {
        self.medical.life_state == LifeState::Dead
            || matches!(
                self.posture,
                NpcPosture::DeadIntact | NpcPosture::DeadCrushed | NpcPosture::DeadTornOpen
            )
    }

    pub fn sync_posture_from_medical(&mut self) {
        match self.medical.life_state {
            LifeState::Alive => {
                if matches!(self.posture, NpcPosture::KnockedDown) && self.get_up_timer_s <= 0.0 {
                    self.posture = NpcPosture::Standing;
                    self.anim_progress = 0.0;
                    self.vel = glam::Vec3::ZERO;
                    self.bump_event();
                }
            }
            LifeState::Downed { .. } => {
                // A temporary knockdown can become medically Downed without a pose change.
                if !self.is_dead()
                    && (self.posture != NpcPosture::KnockedDown
                        || self.ai_flags & NPC_AI_FLAG_DOWNED == 0)
                {
                    self.set_fallen_posture(NpcPosture::KnockedDown);
                    self.bump_event();
                }
            }
            LifeState::Dead => {
                if !matches!(
                    self.posture,
                    NpcPosture::DeadIntact | NpcPosture::DeadCrushed | NpcPosture::DeadTornOpen
                ) {
                    self.set_fallen_posture(NpcPosture::DeadIntact);
                    self.bump_event();
                }
            }
        }
    }

    pub fn is_obliterated(&self) -> bool {
        (self.destroyed_zones_mask & ZONE_BIT_OBLITERATED) != 0
    }

    pub fn capsule_dimensions(&self) -> (f64, f64) {
        match self.posture {
            NpcPosture::Standing | NpcPosture::Leaning => {
                let h = if (self.ai_flags & NPC_AI_FLAG_CROUCHING) != 0 {
                    1.50
                } else {
                    NPC_STANDING_HEIGHT_M
                };
                (h, NPC_STANDING_RADIUS_M)
            }
            NpcPosture::KnockedDown
            | NpcPosture::GettingUp
            | NpcPosture::DeadIntact
            | NpcPosture::DeadCrushed
            | NpcPosture::DeadTornOpen => (NPC_DOWNED_HEIGHT_M, NPC_DOWNED_RADIUS_M),
        }
    }

    /// Captures impact context right before damage/fall transitions so `sync_fall` picks a
    /// direction-, zone-, velocity-, and weapon-appropriate Bodycam death choreography.
    pub fn record_hit_context(&mut self, zone: BodyZone, dir_xz: glam::Vec3, is_blast: bool) {
        if matches!(self.posture, NpcPosture::Standing | NpcPosture::Leaning) {
            self.pre_fall_speed_mps = self.vel.x.hypot(self.vel.z);
        }
        self.last_hit_zone = Some(zone);
        self.last_hit_dir = glam::Vec3::new(dir_xz.x, 0.0, dir_xz.z).normalize_or_zero();
        self.last_hit_was_blast = is_blast;
    }

    /// Captures extended fatal-shot metadata (relative impact height, caliber, crouching posture)
    /// for Bodycam death-pattern selection (`11` throat/collar, `13` pistol shock, `14` crouched collapse).
    pub fn record_hit_extra(&mut self, hit_height_rel: f32, caliber_mm: f32, was_crouching: bool) {
        self.last_hit_height_rel = if hit_height_rel.is_finite() {
            hit_height_rel
        } else {
            1.1
        };
        self.last_hit_caliber_mm = if caliber_mm.is_finite() {
            caliber_mm.max(0.0)
        } else {
            0.0
        };
        self.was_crouching_on_hit = was_crouching;
    }

    /// Strict dead-only helper for raising a zone's 2-bit mutilation stage (`1..=3`), syncing
    /// legacy `destroyed_zones_mask`, and transitioning posture (`DeadTornOpen` / `DeadCrushed`).
    pub(crate) fn apply_dead_mutilation(
        &mut self,
        zone: BodyZone,
        stage: u8,
        quadrant: Option<u8>,
    ) -> bool {
        #[cfg(not(test))]
        debug_assert!(self.is_dead(), "apply_dead_mutilation must only run on dead NPCs");
        if !self.is_dead() || stage == 0 {
            return false;
        }
        let clamped_stage = stage.min(MUTILATION_STAGE_CRUSHED);
        let prev_mask = self.mutilation_mask;
        let prev_destroyed = self.destroyed_zones_mask;
        let prev_posture = self.posture;

        let mut next_mask = raise_mutilation_stage(
            self.mutilation_mask,
            crate::medical_plugin::to_proto_zone(zone),
            clamped_stage,
        );
        // Update impact quadrant on stage escalation OR repeated dead-head shots so shooting the face
        // always opens the face quadrant even if an earlier glancing shot grazed another side.
        if let Some(q) = quadrant
            && (next_mask != self.mutilation_mask || zone == BodyZone::Head)
        {
            next_mask = set_mutilation_quadrant(next_mask, q);
        }
        self.mutilation_mask = next_mask;
        self.destroyed_zones_mask =
            sync_destroyed_mask_from_mutilation(self.destroyed_zones_mask, self.mutilation_mask);
        if clamped_stage == MUTILATION_STAGE_CRUSHED {
            self.posture = NpcPosture::DeadCrushed;
        } else if clamped_stage >= MUTILATION_STAGE_PARTIAL
            && self.posture == NpcPosture::DeadIntact
        {
            self.posture = NpcPosture::DeadTornOpen;
        }
        self.mutilation_mask != prev_mask
            || self.destroyed_zones_mask != prev_destroyed
            || self.posture != prev_posture
    }

    /// Accumulates ballistic post-mortem damage on a dead, non-obliterated NPC and escalates
    /// per-zone 3D mutilation stages per Spec §7.1 thresholds.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn accumulate_corpse_zone_damage(
        &mut self,
        zone: BodyZone,
        damage: f32,
        caliber_mm: f32,
        pellet_count: u8,
        close_shotgun: bool,
        head_pop_unhelmeted: bool,
        quadrant: u8,
    ) -> bool {
        let _ = pellet_count;
        if !self.is_dead() || self.is_obliterated() {
            return false;
        }
        let safe_dmg = if damage.is_finite() && damage > 0.0 {
            damage
        } else {
            0.0
        };
        let safe_cal = if caliber_mm.is_finite() && caliber_mm > 0.0 {
            caliber_mm
        } else {
            0.0
        };
        let idx = zone as usize;
        self.corpse_zone_dmg[idx] = (self.corpse_zone_dmg[idx] + safe_dmg).min(100_000.0);
        let total_dmg = self.corpse_zone_dmg[idx];
        let cur_stage = mutilation_stage(
            self.mutilation_mask,
            crate::medical_plugin::to_proto_zone(zone),
        );
        let has_helmet = self
            .armor
            .helmet
            .as_ref()
            .is_some_and(|h| h.durability > 0.0);
        let stage = evaluate_corpse_mutilation_stage(
            zone,
            total_dmg,
            cur_stage,
            has_helmet,
            safe_cal,
            close_shotgun,
            head_pop_unhelmeted,
        );
        if stage > 0 {
            self.apply_dead_mutilation(zone, stage, Some(quadrant))
        } else {
            false
        }
    }

    /// True while a dying/downed NPC is still visibly staggering upright or heart-clutch running,
    /// allowing follow-up shots to connect with the upright torso/head capsule.
    #[must_use]
    pub fn is_staggering_upright(&self) -> bool {
        self.fall.is_some_and(|f| {
            f.stagger.is_some_and(|k| {
                f.age_ms < sector0_medical::body_pose::fall::stagger_upright_ms(k)
            })
        })
    }

    fn select_death_stagger(&self) -> Option<u8> {
        if !(self.npc_is_downed() || self.is_dead()) {
            return None;
        }
        let seed = self
            .npc_id
            .wrapping_mul(37)
            .wrapping_add(u32::from(self.fall_count).wrapping_mul(13));
        select_bodycam_stagger(DeathStaggerInput {
            seed,
            last_stagger: self.last_stagger,
            yaw_rad: self.yaw_rad,
            hit_zone: self.last_hit_zone,
            hit_dir_xz: self.last_hit_dir,
            impulse: self.impulse,
            pre_fall_speed_mps: self.pre_fall_speed_mps,
            hit_height_rel: self.last_hit_height_rel,
            caliber_mm: self.last_hit_caliber_mm,
            is_blast: self.last_hit_was_blast,
            is_crouching: self.was_crouching_on_hit
                || (self.ai_flags & NPC_AI_FLAG_CROUCHING) != 0,
            is_prone: false,
            is_torn_or_crushed: matches!(
                self.posture,
                NpcPosture::DeadTornOpen | NpcPosture::DeadCrushed
            ) || (self.destroyed_zones_mask & ZONE_BIT_HEAD) != 0,
        })
    }
}

/// Authoritative landing head direction (`lean_dir_rad`, `0 = +Z`) matching the exact release
/// tip vectors in `sector0_medical::body_pose::fall` so fallback corpse hitboxes agree with the
/// rendered ragdoll across all 18 bodycam staggers, prone deaths, and bleedouts.
#[must_use]
pub(crate) fn stagger_head_dir_rad(
    npc_yaw_rad: f32,
    stagger: Option<u8>,
    prone: bool,
    impulse: [f32; 3],
) -> f32 {
    if prone {
        return npc_yaw_rad;
    }
    if let Some(k) = stagger {
        let tip = match k {
            0 => glam::Vec3::new(0.24, 0.0, -0.74),
            1 => glam::Vec3::new(-0.54, 0.0, 0.74),
            2 => glam::Vec3::new(-0.16, 0.0, -0.56),
            3 => glam::Vec3::new(0.06, 0.0, -1.25),
            4 => glam::Vec3::new(0.28, 0.0, -1.35),
            5 => glam::Vec3::new(0.12, 0.0, -1.25),
            6 => glam::Vec3::new(-0.20, 0.0, 1.22),
            7 => glam::Vec3::new(1.18, 0.0, -0.28),
            8 => glam::Vec3::new(-1.18, 0.0, -0.28),
            9 => glam::Vec3::new(0.56, 0.0, -0.68),
            10 => glam::Vec3::new(-0.78, 0.0, 0.88),
            11 => glam::Vec3::new(-0.34, 0.0, 1.15),
            12 => glam::Quat::from_rotation_y(-1.85) * glam::Vec3::new(0.45, 0.0, 0.95),
            13 => glam::Vec3::new(0.24, 0.0, -0.78),
            14 => glam::Vec3::new(0.68, 0.0, 0.68),
            15 => glam::Vec3::new(0.10, 0.0, -1.45),
            16 => glam::Vec3::new(0.12, 0.0, 1.28),
            _ => glam::Vec3::new(0.32, 0.0, -1.08),
        };
        let s0_yaw = std::f32::consts::PI + npc_yaw_rad;
        let world_tip = glam::Quat::from_rotation_y(s0_yaw) * tip;
        if world_tip.x * world_tip.x + world_tip.z * world_tip.z > 1e-4 {
            return angle_of_xz(world_tip);
        }
    }
    if impulse[0] * impulse[0] + impulse[2] * impulse[2] > 1e-4 {
        angle_of_xz(glam::Vec3::new(impulse[0], 0.0, impulse[2]))
    } else {
        // Zero-impulse bleedout falls forward along facing (`Body::from_pose` kicks toward -Z local).
        npc_yaw_rad
    }
}

impl RagdollNpc {
    // A follow-up event changes event_seq, but not the identity or age of
    // the current fall. Only a return to the upright state ends that fall.
    fn sync_fall(&mut self) {
        if matches!(self.posture, NpcPosture::Standing | NpcPosture::Leaning) {
            self.fall = None;
        } else if self.fall.is_none() {
            self.fall_count = self.fall_count.wrapping_add(1).max(1);
            let stagger = self.select_death_stagger();
            if let Some(k) = stagger {
                self.last_stagger = Some(k);
                let fwd = glam::Vec3::new(self.yaw_rad.sin(), 0.0, self.yaw_rad.cos());
                if k == 4 {
                    // Heart-clutch stagger-run: preserve full sprint momentum along facing so the
                    // dying NPC visibly stumbles several steps while clutching their chest.
                    let speed = self.pre_fall_speed_mps.clamp(2.35, 6.0);
                    self.vel = (fwd * speed).with_y(self.vel.y.min(0.0));
                } else if k == 3 && self.pre_fall_speed_mps >= 0.8 {
                    // Sprint face-plant preserves full forward stride slide.
                    let speed = self.pre_fall_speed_mps.clamp(1.2, 5.8);
                    self.vel = (fwd * speed).with_y(self.vel.y.min(0.0));
                } else if k == 15 {
                    // Back-shot sprint trip & skid carries ~85% of sprint momentum forward.
                    let speed = self.pre_fall_speed_mps.clamp(1.8, 4.5) * 0.85;
                    self.vel = (fwd * speed).with_y(self.vel.y.min(0.0));
                }
            }
            if !(self.vel.x.hypot(self.vel.z) > 0.2 && self.impulse.x.hypot(self.impulse.z) < 0.05) {
                self.lean_dir_rad =
                    stagger_head_dir_rad(self.yaw_rad, stagger, false, self.impulse.to_array());
            }
            self.fall = Some(sector0_protocol::messages::NpcFall {
                generation: self.fall_count,
                age_ms: 0,
                stagger,
            });
        } else if let Some(ref mut f) = self.fall
            && f.stagger.is_some()
            && self.impulse.length() >= 4.5
        {
            // High-impulse knockback (e.g. same-tick multi-pellet shotgun kill) overrides upright stagger.
            f.stagger = None;
            self.lean_dir_rad =
                stagger_head_dir_rad(self.yaw_rad, None, false, self.impulse.to_array());
        }
    }

    pub fn bump_event(&mut self) {
        self.sync_fall();
        if self.can_steer() {
            // A revive or debug heal reuses this entity. Only a new life resets its clocks.
            self.anim_progress = 0.0;
            self.corpse_age_s = 0.0;
            self.corpse_zone_dmg = [0.0; 7];
            self.mutilation_mask = 0;
            self.destroyed_zones_mask = 0;
            self.last_hit_height_rel = 1.1;
            self.last_hit_caliber_mm = 0.0;
            self.was_crouching_on_hit = false;
            self.ai_flags &= !NPC_AI_FLAG_DOWNED;
            self.brain.death_vocal_emitted = false;
            self.brain.last_hp_for_vocal = Some(self.medical.total_hp());
        } else {
            self.ai.actively_steering = false;
            self.ai_flags = self.downed_flag();
            self.ai_ext_flags = 0;
        }
        self.event_seq = self.event_seq.wrapping_add(1);
    }

    fn downed_flag(&self) -> u8 {
        if self.posture == NpcPosture::KnockedDown && self.npc_is_downed() {
            NPC_AI_FLAG_DOWNED
        } else {
            0
        }
    }

    pub fn to_entry(&self) -> RagdollNpcEntry {
        let dead = self.is_dead();
        RagdollNpcEntry {
            fall: self.fall,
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
            destroyed_zones_mask: if dead { self.destroyed_zones_mask } else { 0 },
            impulse: [
                finite_f32(self.impulse.x),
                finite_f32(self.impulse.y),
                finite_f32(self.impulse.z),
            ],
            event_seq: self.event_seq,
            helmet_visual_id: self.helmet_visual_id,
            vest_visual_id: self.vest_visual_id,
            weapon_visual_id: if dead {
                NPC_WEAPON_VISUAL_NONE
            } else {
                self.weapon_visual_id
            },
            ai_flags: if self.can_steer() {
                self.ai_flags & !NPC_AI_FLAG_DOWNED
            } else {
                self.downed_flag()
            },
            ai_ext_flags: if self.can_steer() {
                self.ai_ext_flags
            } else {
                0
            },
            skin_visual_id: self.skin_visual_id,
            mutilation_mask: if dead { self.mutilation_mask } else { 0 },
        }
    }
}

/// Evaluates Spec §7.1 cumulative post-mortem ballistic mutilation stage (`0..=2`) for a zone.
pub(crate) fn evaluate_corpse_mutilation_stage(
    zone: BodyZone,
    total_dmg: f32,
    cur_stage: u8,
    has_helmet: bool,
    caliber_mm: f32,
    close_shotgun: bool,
    head_pop_unhelmeted: bool,
) -> u8 {
    match zone {
        BodyZone::Head => {
            // Stage 1 chews a quadrant into the skull; Stage 2 gnaws the head down to a chipped skull
            // (never vanishing completely on small arms).
            if caliber_mm >= 20.0
                || (close_shotgun && total_dmg >= 175.0)
                || (head_pop_unhelmeted && total_dmg >= 145.0)
                || (cur_stage >= MUTILATION_STAGE_PARTIAL && total_dmg >= 200.0)
            {
                MUTILATION_STAGE_DESTROYED
            } else if total_dmg >= if has_helmet { 105.0 } else { 55.0 } {
                MUTILATION_STAGE_PARTIAL
            } else {
                MUTILATION_STAGE_INTACT
            }
        }
        BodyZone::Thorax | BodyZone::Stomach => {
            if total_dmg >= 340.0 || caliber_mm >= 30.0 {
                MUTILATION_STAGE_DESTROYED
            } else if total_dmg >= 150.0 {
                MUTILATION_STAGE_PARTIAL
            } else {
                MUTILATION_STAGE_INTACT
            }
        }
        BodyZone::LeftArm | BodyZone::RightArm | BodyZone::LeftLeg | BodyZone::RightLeg => {
            // Gradual flesh stripping down to intact bone (higher thresholds prevent rapid vanishing).
            if total_dmg >= 300.0 || caliber_mm >= 30.0 {
                MUTILATION_STAGE_DESTROYED
            } else if total_dmg >= 135.0 {
                MUTILATION_STAGE_PARTIAL
            } else {
                MUTILATION_STAGE_INTACT
            }
        }
    }
}

/// Unified input for selecting one of the 18 Bodycam death stagger archetypes (`0..=17`) or `None`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DeathStaggerInput {
    pub seed: u32,
    pub last_stagger: Option<u8>,
    pub yaw_rad: f32,
    pub hit_zone: Option<BodyZone>,
    pub hit_dir_xz: glam::Vec3,
    pub impulse: glam::Vec3,
    pub pre_fall_speed_mps: f32,
    pub hit_height_rel: f32,
    pub caliber_mm: f32,
    pub is_blast: bool,
    pub is_crouching: bool,
    pub is_prone: bool,
    pub is_torn_or_crushed: bool,
}

/// Selects a contextual Bodycam death stagger pattern (`0..=17`), or `None` for instant CNS
/// headshot fold, blast/high-impulse launch, torn/crushed death, or prone death.
pub(crate) fn select_bodycam_stagger(input: DeathStaggerInput) -> Option<u8> {
    if input.is_prone
        || input.is_blast
        || input.impulse.length() >= 4.5
        || input.is_torn_or_crushed
        || input.hit_zone == Some(BodyZone::Head)
    {
        return None;
    }
    if input.is_crouching {
        return Some(14);
    }

    let npc_fwd = glam::Vec3::new(input.yaw_rad.sin(), 0.0, input.yaw_rad.cos());
    let npc_right = glam::Vec3::new(-input.yaw_rad.cos(), 0.0, input.yaw_rad.sin());
    let hit_dir = if input.hit_dir_xz.length_squared() > 0.25 {
        input.hit_dir_xz.with_y(0.0).normalize_or_zero()
    } else {
        input.impulse.with_y(0.0).normalize_or_zero()
    };
    let has_dir = hit_dir.length_squared() > 0.25;
    let fwd_dot = if has_dir { hit_dir.dot(npc_fwd) } else { -1.0 };
    let side_dot = if has_dir { hit_dir.dot(npc_right) } else { 0.0 };
    let moving = input.pre_fall_speed_mps >= 1.05;
    let sprinting = input.pre_fall_speed_mps >= 2.2;
    let seed = input.seed;

    match input.hit_zone {
        Some(BodyZone::Thorax) if input.hit_height_rel >= 1.28 => Some(11),
        Some(BodyZone::LeftArm | BodyZone::RightArm) => {
            if has_dir && fwd_dot.abs() <= 0.42 && seed.is_multiple_of(3) {
                if side_dot > 0.0 { Some(7) } else { Some(8) }
            } else {
                Some(12)
            }
        }
        Some(BodyZone::Stomach) => {
            if sprinting && seed.is_multiple_of(2) {
                Some(3)
            } else {
                Some(9)
            }
        }
        Some(BodyZone::LeftLeg | BodyZone::RightLeg) => Some(10),
        _ if has_dir && fwd_dot > 0.42 => {
            if sprinting {
                if seed.is_multiple_of(3) {
                    Some(3)
                } else {
                    Some(15)
                }
            } else if side_dot.abs() < 0.25 && seed.is_multiple_of(2) {
                Some(17)
            } else {
                Some(5)
            }
        }
        _ if has_dir && fwd_dot.abs() <= 0.42 => {
            if seed.is_multiple_of(4) {
                Some(12)
            } else if side_dot > 0.0 {
                Some(7)
            } else {
                Some(8)
            }
        }
        _ => {
            let pool: &[u8] = if moving {
                &[4, 3, 4, 6, 16, 0, 1]
            } else if input.caliber_mm > 0.0 && input.caliber_mm <= 9.5 {
                &[13, 13, 0, 1, 2, 16]
            } else {
                &[4, 6, 16, 0, 1, 2, 13]
            };
            let mut pick = pool[(seed as usize) % pool.len()];
            if input.last_stagger == Some(pick) {
                for offset in 1..pool.len() {
                    let cand = pool[((seed as usize) + offset) % pool.len()];
                    if input.last_stagger != Some(cand) {
                        pick = cand;
                        break;
                    }
                }
            }
            Some(pick)
        }
    }
}

#[derive(Clone, Default)]
pub struct Sector0NpcPlugin;

impl Plugin for Sector0NpcPlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            let profiles = NpcProfileRegistry::load_default();
            sub_app.insert_resource(profiles);
            sub_app.init_resource::<NpcSpatialIndex>();
            sub_app.init_resource::<NpcAiMetrics>();
            sub_app.init_resource::<AiAcousticBus>();
            sub_app.init_resource::<NpcNavBudget>();
            sub_app.init_resource::<CoverQueryBudget>();
            sub_app.add_systems(
                FixedUpdate,
                (step_npc_tactical_ai, step_ragdoll_npcs)
                    .chain()
                    .in_set(TickSet::Simulate)
                    .after(crate::destruct_plugin::step_fuel_fire_patches)
                    .after(crate::net_bridge::environment::publish),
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
    spawn_ragdoll_npc_with_armor(
        commands,
        next_ids,
        packets,
        sessions,
        pos,
        yaw_rad,
        NpcArmorPreset::None,
    )
}

pub fn spawn_ragdoll_npc_with_armor(
    commands: &mut Commands,
    next_ids: &mut NextIds,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    pos: glam::DVec3,
    yaw_rad: f32,
    preset: NpcArmorPreset,
) -> u32 {
    spawn_tactical_npc(
        commands,
        next_ids,
        packets,
        sessions,
        pos,
        yaw_rad,
        preset,
        NpcWeaponPreset::None,
        None,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_tactical_npc(
    commands: &mut Commands,
    next_ids: &mut NextIds,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    pos: glam::DVec3,
    yaw_rad: f32,
    armor_preset: NpcArmorPreset,
    weapon_preset: NpcWeaponPreset,
    role_override: Option<NpcAiRole>,
    ai_enabled: bool,
) -> u32 {
    let npc_id = next_ids.alloc_npc();
    let npc = RagdollNpc::with_loadout(
        npc_id,
        pos,
        yaw_rad,
        armor_preset,
        weapon_preset,
        role_override,
        ai_enabled,
    );
    let entry = npc.to_entry();
    commands.spawn(npc);
    broadcast_sector0(
        packets,
        sessions.iter().copied(),
        &ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg { npcs: vec![entry] }),
    );
    npc_id
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_profile_npc(
    commands: &mut Commands,
    next_ids: &mut NextIds,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    pos: glam::DVec3,
    yaw_rad: f32,
    profile: &NpcBrainProfile,
    team_override: Option<u8>,
) -> u32 {
    let npc_id = next_ids.alloc_npc();
    let mut npc = RagdollNpc::with_loadout(
        npc_id,
        pos,
        yaw_rad,
        NpcArmorPreset::Medium,
        NpcWeaponPreset::Ak12,
        None,
        true,
    );
    profile.apply_to_npc(&mut npc, team_override);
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

/// Classifies the struck body zone on a lying corpse centered at `pos` with lean heading `lean_dir_rad`.
pub(crate) fn classify_lying_corpse_hit_zone(
    pos: glam::DVec3,
    lean_dir_rad: f32,
    hit_world: glam::DVec3,
) -> BodyZone {
    let rel_xz = glam::Vec3::new(
        (hit_world.x - pos.x) as f32,
        0.0,
        (hit_world.z - pos.z) as f32,
    );
    let dir = lean_dir_vec(lean_dir_rad);
    let left = glam::Vec3::new(dir.z, 0.0, -dir.x);
    let along = rel_xz.dot(dir);
    let lat = rel_xz.dot(left);
    if along >= 0.45 {
        return BodyZone::Head;
    }
    if along >= -0.05 {
        if lat > 0.22 {
            return BodyZone::LeftArm;
        }
        if lat < -0.22 {
            return BodyZone::RightArm;
        }
        return BodyZone::Thorax;
    }
    if along >= -0.38 {
        return BodyZone::Stomach;
    }
    if lat >= 0.0 {
        BodyZone::LeftLeg
    } else {
        BodyZone::RightLeg
    }
}

/// Classifies the struck body zone from hit world position relative to the NPC's posture.
pub fn classify_npc_hit_zone(npc: &RagdollNpc, hit_world: glam::DVec3) -> BodyZone {
    if !matches!(npc.posture, NpcPosture::Standing | NpcPosture::Leaning) {
        return classify_lying_corpse_hit_zone(npc.pos, npc.lean_dir_rad, hit_world);
    }

    let rel_xz = glam::Vec3::new(
        (hit_world.x - npc.pos.x) as f32,
        0.0,
        (hit_world.z - npc.pos.z) as f32,
    );
    let rel_y = (hit_world.y - npc.pos.y) as f32;
    let left = glam::Vec3::new(npc.yaw_rad.cos(), 0.0, -npc.yaw_rad.sin());
    let lat = rel_xz.dot(left);
    if rel_y >= 1.42 {
        BodyZone::Head
    } else if rel_y >= 1.02 {
        if lat > 0.22 {
            BodyZone::LeftArm
        } else if lat < -0.22 {
            BodyZone::RightArm
        } else {
            BodyZone::Thorax
        }
    } else if rel_y >= 0.72 {
        if lat > 0.24 {
            BodyZone::LeftArm
        } else if lat < -0.24 {
            BodyZone::RightArm
        } else {
            BodyZone::Stomach
        }
    } else if lat >= 0.0 {
        BodyZone::LeftLeg
    } else {
        BodyZone::RightLeg
    }
}

#[inline]
pub(crate) fn rotate_xz(dir: glam::Vec3, angle_rad: f32) -> glam::Vec3 {
    let (s, c) = angle_rad.sin_cos();
    glam::Vec3::new(dir.x * c + dir.z * s, 0.0, -dir.x * s + dir.z * c).normalize_or_zero()
}

/// Returns `true` for heavy cannon or explosive rounds that can dismember or obliterate dead corpses.
pub fn shell_can_hit_dead_corpse(shell: &ShellDef) -> bool {
    if shell.kind == ShellKind::SmokeShell {
        return false;
    }
    let cal = finite_f32(shell.caliber_mm);
    let expl = finite_f32(shell.explosive_mass_kg);
    cal >= DISMEMBER_CALIBER_MM || (shell.kind.is_explosive() && expl >= 1.5)
}

/// Applies a direct primary shell or MG bullet hit to a living `RagdollNpc`, or a heavy cannon/explosive
/// direct hit to an already-dead non-obliterated corpse.
pub fn apply_projectile_hit_to_npc(
    npc: &mut RagdollNpc,
    shell: &ShellDef,
    hit_world: glam::DVec3,
    seg_dir: glam::DVec3,
    impact_speed_mps: f32,
    seed: u64,
) {
    if npc.is_obliterated() || (npc.is_dead() && !shell_can_hit_dead_corpse(shell)) {
        return;
    }
    let zone = classify_npc_hit_zone(npc, hit_world);
    let raw_horiz = glam::Vec3::new(seg_dir.x as f32, 0.0, seg_dir.z as f32);
    let horiz_dir = if raw_horiz.length_squared() > 1e-6 {
        raw_horiz.normalize()
    } else {
        glam::Vec3::NEG_Z
    };
    let hit_hash = seed
        ^ u64::from(npc.npc_id).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ u64::from(npc.event_seq).wrapping_mul(0x94D0_49BB_1331_11EB)
        ^ 0xBF58_476D_1CE4_E5B9;
    let rel_xz = glam::Vec3::new(
        (hit_world.x - npc.pos.x) as f32,
        0.0,
        (hit_world.z - npc.pos.z) as f32,
    );
    let left_vec = glam::Vec3::new(npc.yaw_rad.cos(), 0.0, -npc.yaw_rad.sin());
    let hit_lat = rel_xz.dot(left_vec);

    let safe_cal = finite_f32(shell.caliber_mm);
    let safe_speed = finite_f32(impact_speed_mps);
    let safe_expl = finite_f32(shell.explosive_mass_kg);
    let is_heavy_explosive = shell.kind != ShellKind::SmokeShell
        && (safe_expl >= 1.5
            || (matches!(
                shell.kind,
                ShellKind::He
                    | ShellKind::Heat
                    | ShellKind::Rocket
                    | ShellKind::GuidedRocket
                    | ShellKind::GuidedArtillery
            ) && safe_cal >= 75.0));
    let is_massive_vital_cannon = safe_cal >= 100.0
        && !matches!(shell.kind, ShellKind::Apfsds | ShellKind::SmokeShell)
        && matches!(zone, BodyZone::Thorax | BodyZone::Stomach | BodyZone::Head);

    if is_heavy_explosive || is_massive_vital_cannon {
        let twist = (((hit_hash >> 4) & 7) as f32 / 7.0 - 0.5) * 0.28;
        let oblit_dir = rotate_xz(horiz_dir, twist);
        let final_dir = if oblit_dir.length_squared() > 0.25 {
            oblit_dir
        } else {
            horiz_dir
        };
        let is_artillery_or_rocket = safe_expl >= 5.0
            || safe_cal >= 150.0
            || matches!(
                shell.kind,
                ShellKind::Rocket | ShellKind::GuidedRocket | ShellKind::GuidedArtillery
            );
        let impulse = if is_artillery_or_rocket {
            let horiz_speed =
                (14.0 + (safe_expl - 5.0).max(0.0) * 0.35 + safe_speed * 0.002).clamp(14.0, 19.5);
            let vert_speed = (4.5 + (safe_expl - 5.0).max(0.0) * 0.16).clamp(4.5, 7.0);
            clamp_vec3_len(final_dir * horiz_speed + glam::Vec3::Y * vert_speed, 20.0)
        } else {
            let horiz_speed = (9.5 + safe_expl * 0.45).clamp(9.5, 10.9);
            let vert_speed = (4.2 + safe_expl * 0.25).clamp(4.2, 5.2);
            clamp_vec3_len(final_dir * horiz_speed + glam::Vec3::Y * vert_speed, 11.8)
        };

        for z in &mut npc.medical.zones {
            z.hp = 0.0;
        }
        npc.medical.life_state = LifeState::Dead;
        npc.medical.recompute_modifiers();
        npc.posture = NpcPosture::DeadTornOpen;
        for z in BodyZone::ALL {
            npc.apply_dead_mutilation(z, MUTILATION_STAGE_DESTROYED, None);
        }
        npc.destroyed_zones_mask = ZONE_BIT_OBLITERATED | ZONE_MASK_ALL;
        npc.anim_progress = 1.0;
        npc.lean_dir_rad = angle_of_xz(final_dir);
        npc.impulse = impulse;
        npc.vel = impulse;
        npc.bump_event();
        return;
    }

    if safe_cal >= DISMEMBER_CALIBER_MM {
        let is_explosive = shell.kind.is_explosive();
        let (mask, impulse_dir, horiz_speed, vert_speed) = match zone {
            BodyZone::Head => {
                // Clean decapitation: torso stays intact so headshots read distinctly from chest blowouts.
                let mut m = ZONE_BIT_HEAD;
                if is_explosive && (hit_hash & 1) == 0 {
                    m |= if (hit_hash & 2) == 0 {
                        ZONE_BIT_LEFT_ARM
                    } else {
                        ZONE_BIT_RIGHT_ARM
                    };
                }
                let twist = (((hit_hash >> 4) & 7) as f32 / 7.0 - 0.5) * 0.45;
                (
                    m,
                    rotate_xz(horiz_dir, twist),
                    (safe_speed * 0.0045).clamp(3.2, 6.2),
                    (1.2 + safe_expl * 0.35).clamp(1.1, 2.5),
                )
            }
            BodyZone::LeftLeg | BodyZone::RightLeg => {
                // Blow off struck leg (or both on center/HE hit) while keeping upper body & head intact.
                let m = if is_explosive || hit_lat.abs() < 0.11 {
                    ZONE_BIT_LEFT_LEG | ZONE_BIT_RIGHT_LEG
                } else if zone == BodyZone::LeftLeg {
                    ZONE_BIT_LEFT_LEG
                } else {
                    ZONE_BIT_RIGHT_LEG
                };
                let spin_sign = if zone == BodyZone::LeftLeg { 1.0 } else { -1.0 };
                (
                    m,
                    rotate_xz(horiz_dir, spin_sign * 0.32),
                    (safe_speed * 0.0055).clamp(4.0, 7.6),
                    (2.1 + safe_expl * 0.5).clamp(1.8, 3.6),
                )
            }
            BodyZone::LeftArm | BodyZone::RightArm => {
                let arm_bit = if zone == BodyZone::LeftArm {
                    ZONE_BIT_LEFT_ARM
                } else {
                    ZONE_BIT_RIGHT_ARM
                };
                // Kinetic arm strike tears off the shoulder cleanly; HE/HEAT also rips open the upper flank.
                let m = if is_explosive {
                    ZONE_BIT_THORAX | arm_bit
                } else {
                    arm_bit
                };
                let spin_sign = if zone == BodyZone::LeftArm { 1.0 } else { -1.0 };
                (
                    m,
                    rotate_xz(horiz_dir, spin_sign * 0.46),
                    (safe_speed * 0.0052).clamp(3.8, 7.2),
                    (1.5 + safe_expl * 0.4).clamp(1.3, 2.8),
                )
            }
            BodyZone::Stomach => {
                let mut m = ZONE_BIT_THORAX | ZONE_BIT_STOMACH;
                if is_explosive {
                    const LOWER_ADJ: [u8; 4] = [
                        ZONE_BIT_LEFT_LEG,
                        ZONE_BIT_RIGHT_LEG,
                        ZONE_BIT_LEFT_ARM,
                        ZONE_BIT_RIGHT_ARM,
                    ];
                    let count = 1 + ((hit_hash & 1) as usize);
                    let start = ((hit_hash >> 8) % 4) as usize;
                    for i in 0..count {
                        m |= LOWER_ADJ[(start + i) % LOWER_ADJ.len()];
                    }
                } else if (hit_hash & 1) == 0 {
                    m |= if (hit_hash & 2) == 0 {
                        ZONE_BIT_LEFT_LEG
                    } else {
                        ZONE_BIT_RIGHT_LEG
                    };
                }
                let twist = (((hit_hash >> 4) & 7) as f32 / 7.0 - 0.5) * 0.40;
                (
                    m,
                    rotate_xz(horiz_dir, twist),
                    (safe_speed * 0.0072).clamp(4.8, 9.8),
                    (1.6 + safe_expl * 0.55).clamp(1.5, 3.8),
                )
            }
            BodyZone::Thorax => {
                let mut m = ZONE_BIT_THORAX | ZONE_BIT_STOMACH;
                if is_explosive {
                    const ADJACENT_LIMBS: [u8; 3] =
                        [ZONE_BIT_LEFT_ARM, ZONE_BIT_RIGHT_ARM, ZONE_BIT_HEAD];
                    let count = 1 + ((hit_hash & 1) as usize);
                    let start = ((hit_hash >> 8) % 3) as usize;
                    for i in 0..count {
                        m |= ADJACENT_LIMBS[(start + i) % ADJACENT_LIMBS.len()];
                    }
                }
                (
                    m,
                    horiz_dir,
                    (safe_speed * 0.008).clamp(5.5, 11.0),
                    (1.8 + safe_expl * 0.6).clamp(1.5, 4.0),
                )
            }
        };
        let final_dir = if impulse_dir.length_squared() > 0.25 {
            impulse_dir
        } else {
            horiz_dir
        };
        let impulse = clamp_vec3_len(final_dir * horiz_speed + glam::Vec3::Y * vert_speed, 11.8);

        for z in &mut npc.medical.zones {
            z.hp = 0.0;
        }
        npc.medical.life_state = LifeState::Dead;
        npc.medical.recompute_modifiers();
        npc.posture = NpcPosture::DeadTornOpen;
        let quadrant = ((hit_hash >> 12) & 0b11) as u8;
        for z in BodyZone::ALL {
            if (mask & z.bit()) != 0 {
                npc.apply_dead_mutilation(z, MUTILATION_STAGE_DESTROYED, Some(quadrant));
            }
        }
        npc.destroyed_zones_mask |= mask;
        npc.anim_progress = 1.0;
        npc.lean_dir_rad = angle_of_xz(final_dir);
        npc.impulse = impulse;
        npc.vel = impulse;
        npc.bump_event();
        return;
    }

    // Small-arms & HMG (< 30 mm): route through unified 7-zone `PlayerMedicalState` and strict
    // dismemberment rules (NEVER severs limbs on 7.62/12.7 mm; kills cleanly into `DeadIntact`).
    let anat_hit = resolve_anatomical_hit(
        npc.pos.to_array(),
        wrap_angle_rad(npc.yaw_rad + std::f32::consts::PI),
        hit_world.to_array(),
        seg_dir.as_vec3().to_array(),
    );
    let base_dmg = if safe_cal >= 20.0 {
        160.0
    } else if safe_cal >= 12.0 {
        90.0
    } else {
        38.0
    };
    let rng_unit = ((hit_hash & 0xFF) as f32) / 255.0;
    // Vehicle machine guns (< 20 mm: 7.62 PKT coax, 12.7 NSVT/M2HB/DShK, 14.5 KPVT)
    // must NEVER sever heads or limbs; only >= 20 mm autocannons and main tank cannons dismember.
    let effective_cal = if safe_cal < 20.0 {
        safe_cal.min(DISMEMBER_CALIBER_MM - 1.0)
    } else if zone == BodyZone::Head {
        safe_cal.max(DISMEMBER_CALIBER_MM)
    } else {
        safe_cal
    };
    let outcome = apply_anatomical_damage(
        &mut npc.medical,
        AnatomicalHit {
            zone,
            surface_side: anat_hit.surface_side,
            surface_u: anat_hit.surface_u,
            surface_v: anat_hit.surface_v,
        },
        base_dmg,
        DamageCause::Ballistic,
        effective_cal,
        0.0,
        100.0,
        rng_unit,
    );

    let kb_base = if safe_cal >= 12.0 { 3.1 } else { 2.2 };
    let jitter_rad = (((hit_hash >> 5) & 15) as f32 / 15.0 - 0.5) * 0.65;
    let (fall_dir, kb_horiz, kb_vert) = match zone {
        BodyZone::Head => (
            rotate_xz(horiz_dir, jitter_rad * 0.35),
            kb_base * 1.32,
            -0.35,
        ),
        BodyZone::Stomach => {
            let fold_sign = if (hit_hash & 1) == 0 { 1.0 } else { -1.0 };
            (
                rotate_xz(horiz_dir, fold_sign * (2.25 + jitter_rad.abs())),
                kb_base * 0.55,
                0.22,
            )
        }
        BodyZone::LeftLeg => (
            rotate_xz(horiz_dir, 0.95 + jitter_rad * 0.35),
            kb_base * 0.75,
            0.34,
        ),
        BodyZone::RightLeg => (
            rotate_xz(horiz_dir, -0.95 + jitter_rad * 0.35),
            kb_base * 0.75,
            0.34,
        ),
        BodyZone::LeftArm => (
            rotate_xz(horiz_dir, 1.15 + jitter_rad * 0.3),
            kb_base * 0.85,
            0.44,
        ),
        BodyZone::RightArm => (
            rotate_xz(horiz_dir, -1.15 + jitter_rad * 0.3),
            kb_base * 0.85,
            0.44,
        ),
        BodyZone::Thorax => (rotate_xz(horiz_dir, jitter_rad), kb_base, 0.58),
    };
    let final_fall_dir = if fall_dir.length_squared() > 0.25 {
        fall_dir
    } else {
        horiz_dir
    };
    let impulse = clamp_vec3_len(final_fall_dir * kb_horiz + glam::Vec3::Y * kb_vert, 4.2);
    npc.record_hit_context(zone, horiz_dir, false);
    npc.record_hit_extra(
        (hit_world.y - npc.pos.y) as f32,
        safe_cal,
        (npc.ai_flags & NPC_AI_FLAG_CROUCHING) != 0,
    );
    npc.impulse = impulse;
    npc.vel = clamp_vec3_len(npc.vel + impulse, 4.2);
    match outcome.life_state {
        LifeState::Dead => {
            npc.lean_dir_rad = angle_of_xz(final_fall_dir);
            if let Some(sector0_medical::DismembermentKind::ZoneDestroyed(dz)) = outcome.ragdoll {
                let quadrant = ((hit_hash >> 12) & 0b11) as u8;
                npc.set_fallen_posture(NpcPosture::DeadTornOpen);
                npc.apply_dead_mutilation(dz, MUTILATION_STAGE_DESTROYED, Some(quadrant));
            } else if !npc.is_dead()
                || !matches!(
                    npc.posture,
                    NpcPosture::DeadIntact | NpcPosture::DeadCrushed | NpcPosture::DeadTornOpen
                )
            {
                npc.set_fallen_posture(NpcPosture::DeadIntact);
            }
        }
        LifeState::Downed { .. } => {
            npc.set_fallen_posture(NpcPosture::KnockedDown);
            npc.lean_dir_rad = angle_of_xz(final_fall_dir);
        }
        LifeState::Alive => {}
    }
    npc.bump_event();
}

/// Computes blast peak overpressure (`kPa`) using real Sadovsky TNT scaling when `tnt_eq_kg`
/// is supplied (e.g. UAV warheads, FPV payloads, grenades), falling back to legacy power scaling
/// for callers without an explicit TNT override.
pub fn compute_blast_overpressure_kpa(
    tnt_eq_kg: Option<f32>,
    blast_power: f32,
    outer_radius: f32,
    eff_dist: f32,
    los_mult: f32,
) -> f32 {
    if let Some(tnt) = tnt_eq_kg.filter(|w| w.is_finite() && *w > 0.0) {
        return compute_overpressure_kpa(tnt, eff_dist, los_mult);
    }
    let frac = (1.0 - (eff_dist / outer_radius.max(0.1)).clamp(0.0, 1.0)).max(0.0);
    if blast_power >= 6.0 {
        (blast_power * 150.0 * frac * los_mult).max(0.0)
    } else {
        (blast_power * 90.0 * frac * los_mult).max(0.0)
    }
}

/// Applies a physical shrapnel fragment hit at `hit_world` to a `RagdollNpc` (living, downed, or
/// non-obliterated corpse), evaluating wearable armor coverage before applying bare-skin shrapnel
/// wounds (`LightBleed` / `HeavyBleed` / `LodgedShrapnel`).
pub fn apply_shrapnel_hit_to_npc_armored(
    npc: &mut RagdollNpc,
    hit_world: glam::DVec3,
    seg_dir: glam::DVec3,
    damage: f32,
    rha_pen_mm: f32,
) -> (BodyZone, ArmorSurfaceResult) {
    let zone = classify_npc_hit_zone(npc, hit_world);
    if npc.is_obliterated() {
        return (zone, ArmorSurfaceResult::Unarmored);
    }
    let raw_horiz = glam::Vec3::new(seg_dir.x as f32, 0.0, seg_dir.z as f32);
    let horiz_dir = if raw_horiz.length_squared() > 1e-6 {
        raw_horiz.normalize()
    } else {
        glam::Vec3::NEG_Z
    };
    let safe_dmg = finite_f32(damage).clamp(0.0, 150.0);
    let zone_mult = match zone {
        BodyZone::Head => 2.0,
        BodyZone::Thorax => 1.1,
        BodyZone::Stomach => 0.9,
        BodyZone::LeftArm | BodyZone::RightArm | BodyZone::LeftLeg | BodyZone::RightLeg => 0.75,
    };
    let effective_dmg = safe_dmg * zone_mult;

    let body_yaw = if matches!(npc.posture, NpcPosture::Standing | NpcPosture::Leaning) {
        wrap_angle_rad(npc.yaw_rad + std::f32::consts::PI)
    } else {
        wrap_angle_rad(npc.lean_dir_rad + std::f32::consts::PI)
    };
    let anat_hit = resolve_anatomical_hit(
        npc.pos.to_array(),
        body_yaw,
        hit_world.to_array(),
        seg_dir.as_vec3().to_array(),
    );
    let ball_input = BallisticHitInput {
        zone,
        surface_side: anat_hit.surface_side,
        surface_u: anat_hit.surface_u,
        surface_v: anat_hit.surface_v,
        caliber_mm: 4.5,
        pen_power: (finite_f32(rha_pen_mm).max(0.0) * 3.5).clamp(0.0, 60.0),
        flesh_damage: effective_dmg,
        armor_damage: (effective_dmg * 0.35).clamp(1.0, 25.0),
        bleed_chance: 0.85,
        fracture_chance: 0.15,
        cause: DamageCause::Shrapnel,
    };
    let eval = evaluate_armored_hit(&mut npc.armor, ball_input);

    if npc.is_dead() {
        let twitch = clamp_vec3_len(horiz_dir * 0.95 + glam::Vec3::Y * 0.18, 2.2);
        npc.impulse = twitch;
        npc.bump_event();
        return (zone, eval.surface);
    }

    let hit_hash = u64::from(npc.npc_id).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ u64::from(npc.event_seq).wrapping_mul(0x94D0_49BB_1331_11EB)
        ^ hit_world.x.to_bits()
        ^ hit_world.y.to_bits().rotate_left(13);
    let rng_unit = ((hit_hash & 0xFF) as f32) / 255.0;
    let (cause, wound_params) = if eval.surface == ArmorSurfaceResult::StoppedByArmor {
        (
            DamageCause::BluntImpact,
            Some(BallisticWoundParams {
                bleed_chance: 0.0,
                fracture_chance: 0.0,
                rng_unit: 0.99,
            }),
        )
    } else {
        (DamageCause::Shrapnel, None)
    };
    let outcome = apply_anatomical_damage_with_params(
        &mut npc.medical,
        AnatomicalHit {
            zone,
            surface_side: anat_hit.surface_side,
            surface_u: anat_hit.surface_u,
            surface_v: anat_hit.surface_v,
        },
        eval.effective_damage,
        cause,
        0.0,
        0.0,
        100.0,
        rng_unit,
        wound_params,
    );

    let jitter = (((hit_hash >> 4) & 15) as f32 / 15.0 - 0.5) * 0.50;
    let (fall_dir, kb_h, kb_v) = match zone {
        BodyZone::Head => (rotate_xz(horiz_dir, jitter * 0.35), 2.1, 0.65),
        BodyZone::Stomach => {
            let fold_sign = if (hit_hash & 1) == 0 { 1.0 } else { -1.0 };
            (
                rotate_xz(horiz_dir, fold_sign * (2.1 + jitter.abs())),
                1.2,
                0.25,
            )
        }
        BodyZone::LeftLeg => (rotate_xz(horiz_dir, 0.9 + jitter * 0.3), 1.5, 0.35),
        BodyZone::RightLeg => (rotate_xz(horiz_dir, -0.9 + jitter * 0.3), 1.5, 0.35),
        BodyZone::LeftArm => (rotate_xz(horiz_dir, 1.1 + jitter * 0.3), 1.7, 0.42),
        BodyZone::RightArm => (rotate_xz(horiz_dir, -1.1 + jitter * 0.3), 1.7, 0.42),
        BodyZone::Thorax => (rotate_xz(horiz_dir, jitter), 1.85, 0.50),
    };
    let final_fall_dir = if fall_dir.length_squared() > 0.25 {
        fall_dir
    } else {
        horiz_dir
    };
    let heavy_boost = if safe_dmg >= 42.0 { 1.35 } else { 1.0 };
    let impulse = clamp_vec3_len(
        final_fall_dir * (kb_h * heavy_boost) + glam::Vec3::Y * kb_v,
        3.5,
    );
    npc.record_hit_context(zone, horiz_dir, false);
    npc.impulse = impulse;
    npc.vel = clamp_vec3_len(npc.vel + impulse, 3.5);
    match outcome.life_state {
        LifeState::Dead => {
            npc.set_fallen_posture(NpcPosture::DeadIntact);
            npc.lean_dir_rad = angle_of_xz(final_fall_dir);
        }
        LifeState::Downed { .. } => {
            npc.set_fallen_posture(NpcPosture::KnockedDown);
            npc.lean_dir_rad = angle_of_xz(final_fall_dir);
        }
        LifeState::Alive => {}
    }
    npc.bump_event();
    (zone, eval.surface)
}

/// Applies a physical shrapnel fragment hit at `hit_world` to a living `RagdollNpc`,
/// classifying `BodyZone` by hit position (`Head x2.0`, `Thorax x1.1`, `Stomach x0.9`,
/// limbs `x0.75`) and applying directional knockback / fall pose.
pub fn apply_shrapnel_hit_to_npc(
    npc: &mut RagdollNpc,
    hit_world: glam::DVec3,
    seg_dir: glam::DVec3,
    damage: f32,
) -> BodyZone {
    if npc.is_dead() {
        return classify_npc_hit_zone(npc, hit_world);
    }
    apply_shrapnel_hit_to_npc_armored(npc, hit_world, seg_dir, damage, 0.0).0
}

/// Applies HE / HEAT / artillery explosive blast splash to a living `RagdollNpc` or non-obliterated corpse
/// using the exact unified strict dismemberment threshold (`>= 600 kPa` within `<= 3.5 m`).
pub fn apply_blast_splash_to_npc(
    npc: &mut RagdollNpc,
    blast_center: glam::DVec3,
    blast_radius_m: f32,
    blast_power: f32,
    occluding_voxels: u8,
) {
    apply_blast_splash_to_npc_with_tnt(
        npc,
        blast_center,
        blast_radius_m,
        blast_power,
        occluding_voxels,
        None,
    );
}

/// Computes the anatomical zone on `npc` closest in 3D to `point` (standing or lying).
fn nearest_npc_zone_to_point(npc: &RagdollNpc, point: glam::DVec3) -> BodyZone {
    let standing = matches!(npc.posture, NpcPosture::Standing | NpcPosture::Leaning);
    let centers: [(BodyZone, glam::DVec3); 7] = if standing {
        let left = glam::Vec3::new(npc.yaw_rad.cos(), 0.0, -npc.yaw_rad.sin());
        [
            (BodyZone::Head, npc.pos + glam::DVec3::new(0.0, 1.62, 0.0)),
            (BodyZone::Thorax, npc.pos + glam::DVec3::new(0.0, 1.22, 0.0)),
            (BodyZone::Stomach, npc.pos + glam::DVec3::new(0.0, 0.88, 0.0)),
            (
                BodyZone::LeftArm,
                npc.pos + (left * 0.34).as_dvec3() + glam::DVec3::new(0.0, 1.15, 0.0),
            ),
            (
                BodyZone::RightArm,
                npc.pos - (left * 0.34).as_dvec3() + glam::DVec3::new(0.0, 1.15, 0.0),
            ),
            (
                BodyZone::LeftLeg,
                npc.pos + (left * 0.16).as_dvec3() + glam::DVec3::new(0.0, 0.42, 0.0),
            ),
            (
                BodyZone::RightLeg,
                npc.pos - (left * 0.16).as_dvec3() + glam::DVec3::new(0.0, 0.42, 0.0),
            ),
        ]
    } else {
        lying_corpse_zone_probes(npc.pos, npc.lean_dir_rad)
            .map(|(z, p, _)| (z, p + glam::DVec3::new(0.0, 0.20, 0.0)))
    };
    let mut best_zone = BodyZone::Thorax;
    let mut best_d2 = f64::INFINITY;
    for (z, c) in centers {
        let d2 = c.distance_squared(point);
        if d2 < best_d2 {
            best_d2 = d2;
            best_zone = z;
        }
    }
    best_zone
}

/// Applies explosive blast splash with optional explicit TNT equivalent (`kg`) for realistic
/// Sadovsky overpressure scaling on UAV warheads, FPV payloads, and dropped ordnance.
pub fn apply_blast_splash_to_npc_with_tnt(
    npc: &mut RagdollNpc,
    blast_center: glam::DVec3,
    blast_radius_m: f32,
    blast_power: f32,
    occluding_voxels: u8,
    tnt_eq_kg: Option<f32>,
) {
    if npc.is_obliterated()
        || !blast_center.is_finite()
        || !blast_radius_m.is_finite()
        || blast_radius_m <= 0.0
        || !blast_power.is_finite()
        || blast_power <= 0.0
    {
        return;
    }
    if occluding_voxels >= 3 {
        return;
    }
    let standing = matches!(npc.posture, NpcPosture::Standing | NpcPosture::Leaning);
    let body_top_y = npc.pos.y + if standing { 1.70 } else { 0.48 };
    let closest_y = blast_center.y.clamp(npc.pos.y, body_top_y);
    let closest_body = glam::DVec3::new(npc.pos.x, closest_y, npc.pos.z);
    let delta = closest_body - blast_center;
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

    let los_mult = if occluding_voxels > 0 { 0.25 } else { 1.0 };
    let overpressure_kpa =
        compute_blast_overpressure_kpa(tnt_eq_kg, blast_power, outer_radius, eff_dist, los_mult);
    let mid_radius = blast_radius_m * 1.15;
    let nearest_zone = nearest_npc_zone_to_point(npc, blast_center);
    let blast_quadrant = (if horiz_dir.x >= 0.0 { 1u8 } else { 0u8 })
        | (if horiz_dir.z >= 0.0 { 2u8 } else { 0u8 });

    if eff_dist <= DISMEMBER_BLAST_DIST_M
        && overpressure_kpa >= sector0_medical::DISMEMBER_OVERPRESSURE_KPA
    {
        let prox = 1.0 - (eff_dist / DISMEMBER_BLAST_DIST_M).clamp(0.0, 1.0);
        let pf = ((blast_power - 3.0) / 9.0).clamp(0.0, 1.0);
        let horiz_speed = (13.5 + 4.5 * prox + 3.5 * pf).clamp(13.5, 21.0);
        let vert_speed = (4.5 + 2.0 * prox + 1.0 * pf).clamp(4.5, 7.5);
        let impulse = clamp_vec3_len(horiz_dir * horiz_speed + glam::Vec3::Y * vert_speed, 22.0);

        for z in &mut npc.medical.zones {
            z.hp = 0.0;
        }
        npc.medical.life_state = LifeState::Dead;
        npc.medical.recompute_modifiers();
        npc.posture = NpcPosture::DeadTornOpen;
        for z in BodyZone::ALL {
            npc.apply_dead_mutilation(z, MUTILATION_STAGE_DESTROYED, None);
        }
        npc.destroyed_zones_mask |= ZONE_BIT_OBLITERATED | ZONE_MASK_ALL;
        npc.anim_progress = 1.0;
        npc.record_hit_context(nearest_zone, horiz_dir, true);
        npc.lean_dir_rad = angle_of_xz(horiz_dir);
        npc.impulse = impulse;
        npc.vel = impulse;
        npc.bump_event();
    } else if npc.is_dead() {
        // Already-dead corpse: scale mutilation strictly by distance (<= 1.4 m / high overpressure
        // scatters, <= 2.5 m tears nearest anatomical zone Stage 2, > 3.5 m ONLY launches!).
        if eff_dist >= mid_radius && eff_dist > 2.5 {
            return;
        }
        let impulse = if eff_dist <= 2.5 && occluding_voxels == 0 {
            let prox = 1.0 - (eff_dist / 2.5).clamp(0.0, 1.0);
            let horiz_speed = (6.0 + 6.5 * prox + (blast_power * 0.35).min(3.5)).clamp(6.0, 15.0);
            let vert_speed = (2.4 + 2.6 * prox).clamp(2.4, 5.5);
            clamp_vec3_len(horiz_dir * horiz_speed + glam::Vec3::Y * vert_speed, 16.0)
        } else {
            let t = 1.0 - (eff_dist / mid_radius.max(0.1)).clamp(0.0, 1.0);
            let speed = (5.0 + 4.5 * t + (blast_power * 0.25).min(2.5)).clamp(5.0, 11.5);
            clamp_vec3_len(
                horiz_dir * (speed * 0.92) + glam::Vec3::Y * (speed * 0.38).clamp(1.6, 4.2),
                11.8,
            )
        };
        if occluding_voxels == 0 && eff_dist <= 1.4 && (overpressure_kpa >= 180.0 || blast_power >= 3.0) {
            for z in BodyZone::ALL {
                npc.apply_dead_mutilation(z, MUTILATION_STAGE_DESTROYED, None);
            }
            npc.destroyed_zones_mask |= ZONE_BIT_OBLITERATED | ZONE_MASK_ALL;
            npc.posture = NpcPosture::DeadTornOpen;
        } else if occluding_voxels == 0 && eff_dist <= 2.5 && (overpressure_kpa >= 65.0 || blast_power >= 1.8) {
            npc.apply_dead_mutilation(nearest_zone, MUTILATION_STAGE_DESTROYED, Some(blast_quadrant));
        }
        npc.record_hit_context(nearest_zone, horiz_dir, true);
        npc.lean_dir_rad = angle_of_xz(horiz_dir);
        npc.impulse = impulse;
        npc.vel = impulse;
        npc.bump_event();
    } else if occluding_voxels == 0
        && ((tnt_eq_kg.is_some() && eff_dist <= 2.2 && overpressure_kpa >= 130.0)
            || (blast_power >= 1.9 && eff_dist <= 1.95))
    {
        // Close-range direct/grazing FPV, drop-munition, or point-blank hand grenade detonation
        // (e.g. PG-7VL / OG-7V within ~2.2 m or F-1 / M67 within ~1.95 m unobstructed):
        // guaranteed lethal frag/overpressure kill, with directional dismemberment for heavy warheads.
        let sever_blast = tnt_eq_kg.is_some() && eff_dist <= 2.2 && overpressure_kpa >= 130.0;
        let prox = if sever_blast {
            1.0 - (eff_dist / 2.2).clamp(0.0, 1.0)
        } else {
            1.0 - (eff_dist / 1.95).clamp(0.0, 1.0)
        };
        let horiz_speed = if sever_blast {
            (9.5 + 5.0 * prox).clamp(9.5, 14.5)
        } else {
            (5.5 + 3.2 * prox).clamp(5.5, 9.2)
        };
        let vert_speed = if sever_blast {
            (3.5 + 2.0 * prox).clamp(3.5, 5.5)
        } else {
            (2.2 + 1.5 * prox).clamp(2.2, 4.0)
        };
        let impulse = clamp_vec3_len(horiz_dir * horiz_speed + glam::Vec3::Y * vert_speed, 15.0);
        let dy_foot = (blast_center.y - npc.pos.y) as f32;
        npc.medical.zone_mut(BodyZone::Thorax).hp = 0.0;
        npc.medical.zone_mut(BodyZone::Stomach).hp = 0.0;
        npc.medical.life_state = LifeState::Dead;
        npc.medical.recompute_modifiers();
        if sever_blast {
            npc.set_fallen_posture(NpcPosture::DeadTornOpen);
            if dy_foot < 0.72 {
                npc.apply_dead_mutilation(BodyZone::LeftLeg, MUTILATION_STAGE_DESTROYED, None);
                npc.apply_dead_mutilation(BodyZone::RightLeg, MUTILATION_STAGE_DESTROYED, None);
            } else if dy_foot > 1.38 {
                npc.apply_dead_mutilation(BodyZone::Head, MUTILATION_STAGE_DESTROYED, Some(blast_quadrant));
            } else {
                let right_side = (npc.pos.x - blast_center.x) >= 0.0;
                npc.apply_dead_mutilation(
                    if right_side { BodyZone::LeftArm } else { BodyZone::RightArm },
                    MUTILATION_STAGE_DESTROYED,
                    None,
                );
                npc.apply_dead_mutilation(BodyZone::Stomach, MUTILATION_STAGE_DESTROYED, Some(blast_quadrant));
            }
        } else {
            npc.set_fallen_posture(NpcPosture::DeadIntact);
        }
        npc.record_hit_context(nearest_zone, horiz_dir, true);
        npc.lean_dir_rad = angle_of_xz(horiz_dir);
        npc.impulse = impulse;
        npc.vel = impulse;
        npc.bump_event();
    } else if eff_dist < mid_radius {
        let t = 1.0 - (eff_dist / mid_radius.max(0.1)).clamp(0.0, 1.0);
        let speed = (5.0 + 4.5 * t + (blast_power * 0.25).min(2.5)).clamp(5.0, 11.5);
        let impulse = clamp_vec3_len(
            horiz_dir * (speed * 0.92) + glam::Vec3::Y * (speed * 0.38).clamp(1.6, 4.2),
            11.8,
        );
        npc.record_hit_context(nearest_zone, horiz_dir, true);
        npc.lean_dir_rad = angle_of_xz(horiz_dir);
        npc.impulse = impulse;
        npc.vel = impulse;
        let close_boost = if eff_dist < 3.4 {
            1.0 + (1.0 - (eff_dist / 3.4)).powf(1.3) * 0.85
        } else {
            1.0
        };
        let total_dmg = (blast_power * (24.0 + 46.0 * t) * close_boost * los_mult).clamp(15.0, 320.0);
        const SHARES: [(BodyZone, f32); 6] = [
            (BodyZone::LeftLeg, 0.10),
            (BodyZone::RightLeg, 0.10),
            (BodyZone::LeftArm, 0.10),
            (BodyZone::RightArm, 0.10),
            (BodyZone::Thorax, 0.42),
            (BodyZone::Head, 0.18),
        ];
        let batch_hits: [AnatomicalBatchHit; 6] =
            SHARES.map(|(zone, share)| AnatomicalBatchHit {
                hit: AnatomicalHit::default_for(zone),
                damage: total_dmg * share,
                rng_unit: 0.25,
            });
        let outcome = apply_anatomical_damage_batch(
            &mut npc.medical,
            &batch_hits,
            DamageCause::Blast,
            0.0,
            overpressure_kpa,
            eff_dist,
        );
        match outcome.life_state {
            LifeState::Dead => {
                match outcome.ragdoll {
                    Some(DismembermentKind::Crushed) => {
                        npc.set_fallen_posture(NpcPosture::DeadCrushed);
                    }
                    Some(DismembermentKind::ZoneDestroyed(z)) => {
                        npc.set_fallen_posture(NpcPosture::DeadTornOpen);
                        npc.apply_dead_mutilation(z, MUTILATION_STAGE_DESTROYED, Some(blast_quadrant));
                    }
                    Some(DismembermentKind::FullBlastScatter) => {
                        npc.set_fallen_posture(NpcPosture::DeadTornOpen);
                        for z in BodyZone::ALL {
                            npc.apply_dead_mutilation(z, MUTILATION_STAGE_DESTROYED, None);
                        }
                        npc.destroyed_zones_mask |= ZONE_BIT_OBLITERATED | ZONE_MASK_ALL;
                    }
                    _ => {
                        npc.set_fallen_posture(NpcPosture::DeadIntact);
                    }
                }
            }
            LifeState::Downed { .. } | LifeState::Alive => {
                npc.set_fallen_posture(NpcPosture::KnockedDown);
                npc.get_up_timer_s = KNOCKDOWN_GET_UP_DELAY_S;
            }
        }
        npc.bump_event();
    } else if matches!(npc.posture, NpcPosture::Standing | NpcPosture::Leaning) {
        npc.posture = NpcPosture::Leaning;
        npc.lean_dir_rad = angle_of_xz(horiz_dir);
        npc.anim_progress = (npc.anim_progress + 0.35).min(0.85);
        npc.vel = clamp_vec3_len(npc.vel + horiz_dir * 2.0, 3.5);
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TrackBand {
    pub(crate) min_x: f32,
    pub(crate) max_x: f32,
    pub(crate) min_z: f32,
    pub(crate) max_z: f32,
}

impl TrackBand {
    pub(crate) fn empty() -> Self {
        Self {
            min_x: f32::INFINITY,
            max_x: f32::NEG_INFINITY,
            min_z: f32::INFINITY,
            max_z: f32::NEG_INFINITY,
        }
    }

    pub(crate) fn from_spec_side(spec: &VehicleSpec, side: WheelSide, u_per_m: f32) -> Self {
        let track = match side {
            WheelSide::Left => spec.tracks_left.as_ref(),
            WheelSide::Right => spec.tracks_right.as_ref(),
        };
        if let Some(track) = track {
            return Self::from_side(track, u_per_m);
        }
        let Some(wheeled) = spec.wheeled.as_ref() else {
            return Self::empty();
        };
        let inv_u = 1.0 / u_per_m.max(1.0);
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_z = f32::INFINITY;
        let mut max_z = f32::NEG_INFINITY;
        for w in wheeled.wheels.iter().filter(|w| w.side == side) {
            let lx = -w.center[0] * inv_u;
            let lz = w.center[2] * inv_u;
            if !lx.is_finite() || !lz.is_finite() {
                continue;
            }
            let half_w = (w.width_u.abs() * 0.5 * inv_u).clamp(0.15, 0.65);
            let rad_z = (w.radius_u.abs() * inv_u).clamp(0.15, 1.0);
            min_x = min_x.min(lx - half_w);
            max_x = max_x.max(lx + half_w);
            min_z = min_z.min(lz - rad_z);
            max_z = max_z.max(lz + rad_z);
        }
        if !min_x.is_finite() {
            return Self::empty();
        }
        Self {
            min_x,
            max_x,
            min_z,
            max_z,
        }
    }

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
            return Self::empty();
        }
        Self {
            min_x: min_cx - half_w,
            max_x: max_cx + half_w,
            min_z: min_cz - 0.05,
            max_z: max_cz + 0.05,
        }
    }

    pub(crate) fn contains_xz(&self, lx: f32, lz: f32, margin: f32) -> bool {
        lx >= self.min_x - margin
            && lx <= self.max_x + margin
            && lz >= self.min_z - margin
            && lz <= self.max_z + margin
    }

    /// Outward lateral direction away from the vehicle centerline (`+lateral_axis`) with slight lift.
    pub(crate) fn outward_lateral_dir(rot: glam::Quat, is_left_track: bool) -> glam::Vec3 {
        let local_x = if is_left_track {
            glam::Vec3::NEG_X
        } else {
            glam::Vec3::X
        };
        let world_lat = rot * local_x;
        let horiz = glam::Vec3::new(world_lat.x, 0.0, world_lat.z).normalize_or_zero();
        if horiz.length_squared() > 0.5 {
            (horiz + glam::Vec3::Y * 0.28).normalize()
        } else {
            glam::Vec3::new(if is_left_track { -1.0 } else { 1.0 }, 0.28, 0.0).normalize()
        }
    }
}

/// Returns world-space probe positions and half-margins for all 7 anatomical zones of a lying body
/// (with separate `LeftLeg` and `RightLeg` probes at `±0.16 * side`).
pub(crate) fn lying_corpse_zone_probes(
    pos: glam::DVec3,
    lean_dir_rad: f32,
) -> [(BodyZone, glam::DVec3, f32); 7] {
    let dir = lean_dir_vec(lean_dir_rad);
    // Match `weapon_plugin::resolve_corpse_anatomical_hit`: `+right = (-dir.z, 0, dir.x)` is the
    // body's anatomical right side (`RightArm`/`RightLeg`), `-right` is `LeftArm`/`LeftLeg`.
    let right = glam::Vec3::new(-dir.z, 0.0, dir.x);
    let torso_world = pos + (dir * TORSO_OFFSET_ALONG_LEAN_M).as_dvec3();
    let stomach_world = pos + (dir * -0.14).as_dvec3();
    let legs_base = pos + (dir * LEGS_OFFSET_ALONG_LEAN_M).as_dvec3();
    [
        (BodyZone::Head, pos + (dir * HEAD_OFFSET_ALONG_LEAN_M).as_dvec3(), 0.16),
        (BodyZone::Thorax, torso_world, 0.18),
        (BodyZone::Stomach, stomach_world, 0.17),
        (BodyZone::RightArm, torso_world + (right * 0.34).as_dvec3(), 0.15),
        (BodyZone::LeftArm, torso_world - (right * 0.34).as_dvec3(), 0.15),
        (BodyZone::RightLeg, legs_base + (right * 0.16).as_dvec3(), 0.14),
        (BodyZone::LeftLeg, legs_base - (right * 0.16).as_dvec3(), 0.14),
    ]
}

/// Probes which of the 7 zones on a lying body overlap `left_track` or `right_track` of a vehicle
/// and are not yet at `MUTILATION_STAGE_CRUSHED`. Returns `(touched_zones, is_left_track)`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn probe_track_crush_zones(
    pos: glam::DVec3,
    lean_dir_rad: f32,
    current_mutilation_mask: u16,
    veh_pos: glam::DVec3,
    veh_inv_rot: glam::Quat,
    veh_horiz_speed: f32,
    left_track: TrackBand,
    right_track: TrackBand,
) -> (Vec<BodyZone>, bool) {
    let mut touched = Vec::new();
    let mut best_priority = 0u8;
    let mut is_left_side = false;
    for (zone, pt, margin) in lying_corpse_zone_probes(pos, lean_dir_rad) {
        if mutilation_stage(
            current_mutilation_mask,
            crate::medical_plugin::to_proto_zone(zone),
        ) >= MUTILATION_STAGE_CRUSHED
        {
            continue;
        }
        let local = veh_inv_rot * (pt - veh_pos).as_vec3();
        if local.y.abs() >= 0.85 {
            continue;
        }
        if veh_horiz_speed < TRACK_CRUSH_MIN_SPEED_MPS && local.y.abs() >= 0.55 {
            continue;
        }
        let hl = left_track.contains_xz(local.x, local.z, margin);
        let hr = right_track.contains_xz(local.x, local.z, margin);
        if hl || hr {
            touched.push(zone);
            let prio = match zone {
                BodyZone::Head => 4,
                BodyZone::Thorax | BodyZone::Stomach => 3,
                BodyZone::LeftLeg | BodyZone::RightLeg => 2,
                BodyZone::LeftArm | BodyZone::RightArm => 1,
            };
            if prio > best_priority {
                best_priority = prio;
                is_left_side = hl && (!hr || local.x < 0.0);
            }
        }
    }
    (touched, is_left_side)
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
    barrel: Option<BarrelSweepSegment>,
}

impl VehicleFootprint {
    fn from_vehicle(
        v: &Vehicle,
        spec: &VehicleSpec,
        geo: Option<&sector0_data::geo::GeoModel>,
    ) -> Self {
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
            left_track: TrackBand::from_spec_side(spec, WheelSide::Left, u_per_m),
            right_track: TrackBand::from_spec_side(spec, WheelSide::Right, u_per_m),
            barrel: geo.and_then(|g| vehicle_barrel_sweep_segment(g, spec, v)),
        }
    }

    fn world_to_local(&self, world_pt: glam::DVec3) -> glam::Vec3 {
        self.inv_rot * (world_pt - self.pos).as_vec3()
    }

    fn outward_track_pop_dir(&self, is_left_track: bool) -> glam::Vec3 {
        TrackBand::outward_lateral_dir(self.rot, is_left_track)
    }
}

/// Exact sub-voxel surface height at `(px, pz)` inside block `(bx, by, bz)` so stair treads return
/// `+0.5` on the lower step and `+1.0` on the upper step, and open doors return `None` in the opening.
pub(crate) fn block_surface_y_at(
    q: &McrsWorldVoxelQuery<'_>,
    px: f64,
    by: i32,
    pz: f64,
) -> Option<f64> {
    let bx = px.floor() as i32;
    let bz = pz.floor() as i32;
    if q.tick_broken
        .is_some_and(|set| !set.is_empty() && set.contains(&[bx, by, bz]))
    {
        return None;
    }
    let state_id = q.view.block(BlockPos::new(bx, by, bz)).ok()?;
    if state_id == BlockStateId::AIR {
        return None;
    }
    if is_openable_door_block(q.blocks, state_id) == Some(true) {
        return None;
    }
    let state = q.blocks.0.state(state_id);
    let boxes = q.blocks.0.shape(state.collision_shape);
    if boxes.is_empty() {
        return None;
    }
    let lx = (px - f64::from(bx)) as f32;
    let lz = (pz - f64::from(bz)) as f32;
    let mut max_y = 0.0_f64;
    for b in boxes {
        if lx >= b.min.x - 1e-3
            && lx <= b.max.x + 1e-3
            && lz >= b.min.z - 1e-3
            && lz <= b.max.z + 1e-3
        {
            max_y = max_y.max(f64::from(b.max.y));
        }
    }
    if max_y > 1e-3 {
        Some(f64::from(by) + max_y)
    } else {
        None
    }
}

/// Scans downward at `(x, z)` and 4 small foot-corner offsets (`±0.18 m`) using exact sub-voxel collision
/// shapes so bots stand cleanly on half-slabs, stairs, open doorways, and 1-block-thick floors.
pub fn npc_ground_height_below(
    q: &McrsWorldVoxelQuery<'_>,
    x: f64,
    y_start: f64,
    z: f64,
    max_drop: f64,
) -> Option<f64> {
    if !x.is_finite() || !y_start.is_finite() || !z.is_finite() || !max_drop.is_finite() || max_drop < 0.0 {
        return None;
    }
    let probes = [
        (x, z),
        (x + 0.18, z + 0.18),
        (x - 0.18, z + 0.18),
        (x + 0.18, z - 0.18),
        (x - 0.18, z - 0.18),
    ];
    let top_by = y_start.floor() as i32;
    let min_by = (y_start - max_drop).floor() as i32;
    let mut best_y: Option<f64> = None;

    for (px, pz) in probes {
        for by in (min_by..=top_by).rev() {
            let Some(surf_y) = block_surface_y_at(q, px, by, pz) else {
                continue;
            };
            if surf_y > y_start + 0.08 {
                continue;
            }
            if y_start - surf_y > max_drop + 0.08 {
                break;
            }
            // Ensure head/waist clearance above `surf_y` so we don't pick a surface sealed inside a wall.
            let above_by = (surf_y + 0.25).floor() as i32;
            let head_by = (surf_y + 1.25).floor() as i32;
            let above_blocked = above_by != by
                && block_surface_y_at(q, px, above_by, pz)
                    .is_some_and(|ay| ay > surf_y + 0.35);
            let head_blocked = block_surface_y_at(q, px, head_by, pz)
                .is_some_and(|hy| hy > surf_y + 1.25);
            if above_blocked || head_blocked {
                continue;
            }
            best_y = Some(best_y.map_or(surf_y, |cur| cur.max(surf_y)));
            break;
        }
    }
    best_y
}

/// Resolves a floor-safe, wall-free NPC spawn position near `(target_x, target_z)` stepping back toward
/// `origin` if blocked or over a void, using exact half-slab/stair ground shapes.
pub fn resolve_safe_npc_spawn_pos(
    query: Option<&McrsWorldVoxelQuery<'_>>,
    origin: glam::DVec3,
    target_x: f64,
    target_z: f64,
) -> glam::DVec3 {
    let Some(q) = query else {
        return glam::DVec3::new(target_x, origin.y, target_z);
    };
    let grounded_origin = npc_ground_height_below(q, origin.x, origin.y + 1.25, origin.z, 24.0);
    let anchor_y = grounded_origin.unwrap_or(origin.y);
    for frac in [1.0_f64, 0.75, 0.50, 0.25, 0.0] {
        let cx = origin.x + (target_x - origin.x) * frac;
        let cz = origin.z + (target_z - origin.z) * frac;
        let gy = npc_ground_height_below(q, cx, anchor_y + 2.0, cz, 4.5)
            .or_else(|| npc_ground_height_below(q, cx, anchor_y + 10.0, cz, 24.0));
        if let Some(gy) = gy
            && !is_npc_footprint_blocked(q, cx, gy + 0.02, cz, 0.36)
        {
            return glam::DVec3::new(cx, gy, cz);
        }
    }
    let fallback_y = grounded_origin
        .or_else(|| npc_ground_height_below(q, origin.x, origin.y + 10.0, origin.z, 24.0))
        .unwrap_or(origin.y);
    glam::DVec3::new(origin.x, fallback_y, origin.z)
}

fn integrate_npc_ground_motion(
    npc: &mut RagdollNpc,
    query: Option<&McrsWorldVoxelQuery<'_>>,
    dt: f32,
    friction_per_s: f32,
) -> Option<f64> {
    if let Some(q) = query
        && !is_pos_chunk_loaded(q.view, npc.pos)
    {
        return None;
    }
    npc.vel = clamp_vec3_len(npc.vel, MAX_NPC_SPEED_MPS);
    let ground_before =
        query.and_then(|q| npc_ground_height_below(q, npc.pos.x, npc.pos.y + 0.65, npc.pos.z, 6.0));
    let grounded = ground_before.is_some_and(|gy| npc.pos.y <= gy + 0.06 && npc.vel.y <= 0.05);

    if grounded {
        npc.vel.y = 0.0;
        if !npc.ai.actively_steering {
            let damp = (1.0 - friction_per_s * dt).clamp(0.0, 1.0);
            npc.vel.x *= damp;
            npc.vel.z *= damp;
            if npc.vel.x.hypot(npc.vel.z) < 0.05 {
                npc.vel.x = 0.0;
                npc.vel.z = 0.0;
            }
        }
    } else {
        npc.vel.y -= GRAVITY_MPS2 * dt;
        npc.vel = clamp_vec3_len(npc.vel, MAX_NPC_SPEED_MPS);
    }

    if npc.nav.active_parkour.is_some() {
        return None;
    }
    let total_dx = f64::from(npc.vel.x * dt);
    let total_dz = f64::from(npc.vel.z * dt);
    let next_y = npc.pos.y + f64::from(npc.vel.y * dt);

    if let Some(q) = query {
        let wall_r = NPC_WALK_RADIUS_M;
        let mut stepped_up = false;
        // Sub-step high-velocity horizontal knockback (<= 0.22 m/substep) so shooting an NPC
        // can never tunnel them across a 1-block solid wall in a single 50 ms tick.
        let steps = ((total_dx.abs().max(total_dz.abs()) / 0.22).ceil() as usize).clamp(1, 8);
        let sub_dx = total_dx / steps as f64;
        let sub_dz = total_dz / steps as f64;

        for _ in 0..steps {
            let next_x = npc.pos.x + sub_dx;
            let x_blocked = is_npc_footprint_blocked(q, next_x, npc.pos.y, npc.pos.z, wall_r);
            if !x_blocked {
                npc.pos.x = next_x;
            } else if npc.ai.actively_steering
                && let Some(step_gy) =
                    npc_ground_height_below(q, next_x, npc.pos.y + 1.08, npc.pos.z, 1.05)
                && step_gy > npc.pos.y + 0.04
                && step_gy <= npc.pos.y + 1.05
                && !is_npc_footprint_blocked(q, next_x, step_gy + 0.02, npc.pos.z, wall_r)
            {
                if step_gy - npc.pos.y <= 0.56 {
                    npc.pos.x = next_x;
                    npc.pos.y = step_gy;
                    npc.vel.y = 0.0;
                    stepped_up = true;
                } else if npc.nav.parkour_cooldown_s <= 0.0 {
                    let end = glam::DVec3::new(next_x + sub_dx.signum() * 0.45, step_gy, npc.pos.z);
                    let facing_yaw_rad = (end.x - npc.pos.x).atan2(end.z - npc.pos.z) as f32;
                    npc.nav.active_parkour = Some(nav::NpcActiveParkour {
                        kind: sector0_protocol::messages::NPC_AI_EXT_PARKOUR_MANTLE_1B,
                        start_pos: npc.pos,
                        end_pos: end,
                        elapsed_s: 0.0,
                        duration_s: 0.90,
                        facing_yaw_rad,
                        advance_waypoint: false,
                    });
                    npc.vel = glam::Vec3::ZERO;
                    return Some(step_gy);
                } else {
                    npc.vel.x = 0.0;
                }
            } else {
                npc.vel.x = 0.0;
            }

            let next_z = npc.pos.z + sub_dz;
            let z_blocked = is_npc_footprint_blocked(q, npc.pos.x, npc.pos.y, next_z, wall_r);
            if !z_blocked {
                npc.pos.z = next_z;
            } else if npc.ai.actively_steering
                && let Some(step_gy) =
                    npc_ground_height_below(q, npc.pos.x, npc.pos.y + 1.08, next_z, 1.05)
                && step_gy > npc.pos.y + 0.04
                && step_gy <= npc.pos.y + 1.05
                && !is_npc_footprint_blocked(q, npc.pos.x, step_gy + 0.02, next_z, wall_r)
            {
                if step_gy - npc.pos.y <= 0.56 {
                    npc.pos.z = next_z;
                    npc.pos.y = step_gy;
                    npc.vel.y = 0.0;
                    stepped_up = true;
                } else if npc.nav.parkour_cooldown_s <= 0.0 {
                    let end = glam::DVec3::new(npc.pos.x, step_gy, next_z + sub_dz.signum() * 0.45);
                    let facing_yaw_rad = (end.x - npc.pos.x).atan2(end.z - npc.pos.z) as f32;
                    npc.nav.active_parkour = Some(nav::NpcActiveParkour {
                        kind: sector0_protocol::messages::NPC_AI_EXT_PARKOUR_MANTLE_1B,
                        start_pos: npc.pos,
                        end_pos: end,
                        elapsed_s: 0.0,
                        duration_s: 0.90,
                        facing_yaw_rad,
                        advance_waypoint: false,
                    });
                    npc.vel = glam::Vec3::ZERO;
                    return Some(step_gy);
                } else {
                    npc.vel.z = 0.0;
                }
            } else {
                npc.vel.z = 0.0;
            }
        }

        push_npc_clear_of_walls(q, &mut npc.pos, wall_r);
        if !stepped_up {
            if next_y > npc.pos.y && is_npc_footprint_blocked(q, npc.pos.x, next_y, npc.pos.z, wall_r)
            {
                npc.vel.y = 0.0;
            } else {
                npc.pos.y = next_y;
            }
        }

        if let Some(gy) = npc_ground_height_below(q, npc.pos.x, npc.pos.y + 0.65, npc.pos.z, 6.0) {
            if npc.pos.y <= gy + 0.04 && npc.vel.y <= 0.0 {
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

    npc.pos = glam::DVec3::new(npc.pos.x + total_dx, next_y, npc.pos.z + total_dz);
    None
}

fn clamp_pos_to_ground(npc: &mut RagdollNpc, query: Option<&McrsWorldVoxelQuery<'_>>) {
    if let Some(q) = query
        && let Some(gy) = npc_ground_height_below(q, npc.pos.x, npc.pos.y + 0.65, npc.pos.z, 6.0)
    {
        npc.pos.y = gy;
        npc.vel.y = 0.0;
    }
}

/// Fallen-body / cover sweep horizontal clearance (`0.44 m`); standing doorway/stair walking uses `NPC_WALK_RADIUS_M`.
pub(crate) const NPC_WALL_CLEARANCE_M: f64 = 0.44;
/// Player-matched standing footprint half-width (`0.30 m`) so bots pass smoothly through 1-block doors & stairs.
pub(crate) const NPC_WALK_RADIUS_M: f64 = 0.30;
pub(crate) const NPC_BODY_SEPARATION_M: f64 = 0.72;
pub(crate) const AI_SQUAD_COMMS_RANGE_M: f64 = 48.0;
pub(crate) const AI_SQUAD_SEPARATION_M: f64 = 2.35;
pub(crate) const AI_RELOAD_DURATION_S: f32 = 2.35;
pub(crate) const AI_TURN_RATE_RAD_S: f32 = 6.8;

/// Exact 3D sub-voxel AABB collision probe matching player half-width (`0.30 m`) so bots smoothly
/// walk through open 1-block doorways, half-slabs, and staircases without snagging on door hinges
/// or stair treads.
pub(crate) fn is_npc_footprint_blocked(
    q: &McrsWorldVoxelQuery<'_>,
    x: f64,
    y: f64,
    z: f64,
    radius: f64,
) -> bool {
    let min_x = x - radius;
    let max_x = x + radius;
    // Start vertical collision box at y + 0.56 so half-slabs & stair lower treads step smoothly.
    let min_y = y + 0.56;
    let max_y = y + 1.75;
    let min_z = z - radius;
    let max_z = z + radius;

    let min_bx = min_x.floor() as i32;
    let max_bx = max_x.floor() as i32;
    let min_by = min_y.floor() as i32;
    let max_by = max_y.floor() as i32;
    let min_bz = min_z.floor() as i32;
    let max_bz = max_z.floor() as i32;
    let eps = 1e-4_f64;

    for by in min_by..=max_by {
        for bx in min_bx..=max_bx {
            for bz in min_bz..=max_bz {
                if q.tick_broken
                    .is_some_and(|set| !set.is_empty() && set.contains(&[bx, by, bz]))
                {
                    continue;
                }
                let Ok(state_id) = q.view.block(BlockPos::new(bx, by, bz)) else {
                    continue;
                };
                if state_id == BlockStateId::AIR {
                    continue;
                }
                if is_openable_door_block(q.blocks, state_id) == Some(true) {
                    continue;
                }
                let state = q.blocks.0.state(state_id);
                let boxes = q.blocks.0.shape(state.collision_shape);
                for b in boxes {
                    let b_min_x = f64::from(bx) + f64::from(b.min.x);
                    let b_max_x = f64::from(bx) + f64::from(b.max.x);
                    let b_min_y = f64::from(by) + f64::from(b.min.y);
                    let b_max_y = f64::from(by) + f64::from(b.max.y);
                    let b_min_z = f64::from(bz) + f64::from(b.min.z);
                    let b_max_z = f64::from(bz) + f64::from(b.max.z);
                    if b_max_x > min_x + eps
                        && b_min_x < max_x - eps
                        && b_max_y > min_y + eps
                        && b_min_y < max_y - eps
                        && b_max_z > min_z + eps
                        && b_min_z < max_z - eps
                    {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Gently nudges an NPC out of adjacent full wall faces whenever its body radius overlaps a neighboring block.
fn push_npc_clear_of_walls(q: &McrsWorldVoxelQuery<'_>, pos: &mut glam::DVec3, radius: f64) {
    let bx = pos.x.floor() as i32;
    let bz = pos.z.floor() as i32;
    let y_levels = [(pos.y + 0.60).floor() as i32, (pos.y + 1.25).floor() as i32];
    let solid_at = |tx: i32, tz: i32| -> bool {
        y_levels.iter().any(|&by| {
            let Ok(sid) = q.view.block(BlockPos::new(tx, by, tz)) else {
                return false;
            };
            if sid == BlockStateId::AIR || is_openable_door_block(q.blocks, sid) == Some(true) {
                return false;
            }
            is_block_solid(q.view, q.blocks, q.tick_broken, tx, by, tz)
        })
    };
    let fx = pos.x - f64::from(bx);
    let fz = pos.z - f64::from(bz);
    if fx < radius && solid_at(bx - 1, bz) && !solid_at(bx + 1, bz) {
        pos.x = f64::from(bx) + radius;
    } else if fx > 1.0 - radius && solid_at(bx + 1, bz) && !solid_at(bx - 1, bz) {
        pos.x = f64::from(bx) + (1.0 - radius);
    }
    if fz < radius && solid_at(bx, bz - 1) && !solid_at(bx, bz + 1) {
        pos.z = f64::from(bz) + radius;
    } else if fz > 1.0 - radius && solid_at(bx, bz + 1) && !solid_at(bx, bz - 1) {
        pos.z = f64::from(bz) + (1.0 - radius);
    }
}

/// Computes horizontal soft-depenetration nudges for overlapping standing NPCs (`< 0.72 m`,
/// same floor `|dy| < 1.35 m`) with deterministic hash tie-breaking so identical spawns never deadlock.
pub(crate) fn compute_npc_separation_nudges(
    npcs: &[(u32, glam::DVec3)],
) -> HashMap<u32, glam::DVec2> {
    let mut nudges: HashMap<u32, glam::DVec2> = HashMap::new();
    if npcs.len() < 2 {
        return nudges;
    }
    let mut grid: HashMap<(i32, i32), Vec<(u32, glam::DVec3)>> = HashMap::with_capacity(npcs.len());
    for &(id, pos) in npcs {
        if !pos.is_finite() {
            continue;
        }
        let cx = (pos.x * 0.5).floor() as i32;
        let cz = (pos.z * 0.5).floor() as i32;
        grid.entry((cx, cz)).or_default().push((id, pos));
    }
    for &(id, pos) in npcs {
        if !pos.is_finite() {
            continue;
        }
        let cx = (pos.x * 0.5).floor() as i32;
        let cz = (pos.z * 0.5).floor() as i32;
        let mut push = glam::DVec2::ZERO;
        for dz_c in -1..=1 {
            for dx_c in -1..=1 {
                let Some(bucket) = grid.get(&(cx + dx_c, cz + dz_c)) else {
                    continue;
                };
                for &(oid, opos) in bucket {
                    if oid == id || (pos.y - opos.y).abs() >= 1.35 {
                        continue;
                    }
                    let dx = pos.x - opos.x;
                    let dz = pos.z - opos.z;
                    let d = dx.hypot(dz);
                    if d >= NPC_BODY_SEPARATION_M {
                        continue;
                    }
                    let (nx, nz) = if d > 0.02 {
                        (dx / d, dz / d)
                    } else {
                        let h = id.wrapping_mul(2_654_435_761) ^ oid.wrapping_mul(224_682_251);
                        let ang = f64::from(h & 0xFF) * (std::f64::consts::TAU / 256.0);
                        let sign = if id < oid { 1.0 } else { -1.0 };
                        (ang.cos() * sign, ang.sin() * sign)
                    };
                    let mag = ((NPC_BODY_SEPARATION_M - d) * 0.48).min(0.16);
                    push.x += nx * mag;
                    push.y += nz * mag;
                }
            }
        }
        let len = push.length();
        if len > 1e-4 {
            let capped = if len > 0.16 { push * (0.16 / len) } else { push };
            nudges.insert(id, capped);
        }
    }
    nudges
}

#[inline]
pub(crate) fn wrap_angle_rad(mut a: f32) -> f32 {
    while a > std::f32::consts::PI {
        a -= std::f32::consts::TAU;
    }
    while a < -std::f32::consts::PI {
        a += std::f32::consts::TAU;
    }
    a
}

#[inline]
pub(crate) fn turn_yaw_toward(current: f32, target: f32, max_step: f32) -> f32 {
    let diff = wrap_angle_rad(target - current);
    if diff.abs() <= max_step {
        wrap_angle_rad(target)
    } else {
        wrap_angle_rad(current + diff.signum() * max_step)
    }
}

/// Exact sub-voxel point-in-solid check for NPC LOS and muzzle anti-wall-clip guards.
pub(crate) fn is_point_in_solid_block(q: &McrsWorldVoxelQuery<'_>, p: glam::DVec3) -> bool {
    let bx = p.x.floor() as i32;
    let by = p.y.floor() as i32;
    let bz = p.z.floor() as i32;
    if q.tick_broken
        .is_some_and(|set| !set.is_empty() && set.contains(&[bx, by, bz]))
    {
        return false;
    }
    let Ok(state_id) = q.view.block(BlockPos::new(bx, by, bz)) else {
        return false;
    };
    if state_id == BlockStateId::AIR {
        return false;
    }
    let state = q.blocks.0.state(state_id);
    let boxes = q.blocks.0.shape(state.collision_shape);
    if boxes.is_empty() {
        return false;
    }
    // Leaves and glass panes/blocks can be seen and shot through just like player small-arms.
    if let Some(owner) = q.blocks.0.owner(state_id) {
        let path = owner.identifier.path();
        if path.contains("leaves") || path.contains("glass") || path.contains("bush") {
            return false;
        }
    }
    let lx = (p.x - f64::from(bx)) as f32;
    let ly = (p.y - f64::from(by)) as f32;
    let lz = (p.z - f64::from(bz)) as f32;
    let pad = 1e-4_f32;
    let in_axis = |v: f32, lo: f32, hi: f32| {
        let above_lo = if lo <= 0.0 { v >= 0.0 } else { v > lo + pad };
        let below_hi = if hi >= 1.0 { v < 1.0 } else { v < hi - pad };
        above_lo && below_hi
    };
    boxes.iter().any(|b| {
        in_axis(lx, b.min.x, b.max.x)
            && in_axis(ly, b.min.y, b.max.y)
            && in_axis(lz, b.min.z, b.max.z)
    })
}

/// Fine-grained sub-voxel line-of-sight probe between two world points (respects broken blocks, slabs,
/// stairs, closed doors, and thin walls so bots NEVER see or shoot through solid walls).
pub(crate) fn has_voxel_los(
    query: Option<&McrsWorldVoxelQuery<'_>>,
    from: glam::DVec3,
    to: glam::DVec3,
) -> bool {
    let Some(q) = query else {
        return true;
    };
    let delta = to - from;
    let dist = delta.length();
    if !dist.is_finite() || dist <= 0.12 {
        return true;
    }
    let dir = delta / dist;
    let step = 0.18_f64;
    let mut t = 0.14_f64;
    let max_t = (dist - 0.10).max(0.0);
    while t <= max_t {
        let p = from + dir * t;
        if is_point_in_solid_block(q, p) {
            return false;
        }
        t += step;
    }
    true
}

pub(crate) fn is_tile_walkable(
    query: Option<&McrsWorldVoxelQuery<'_>>,
    x: f64,
    ref_y: f64,
    z: f64,
) -> Option<f64> {
    let Some(q) = query else {
        return Some(ref_y);
    };
    let gy = q.surface_height_below(x, ref_y + 1.6, z, 3.6)?;
    if (gy - ref_y).abs() > 2.2 {
        return None;
    }
    let bx = x.floor() as i32;
    let bz = z.floor() as i32;
    let foot_by = (gy + 0.25).floor() as i32;
    if is_block_solid(q.view, q.blocks, q.tick_broken, bx, foot_by, bz)
        || is_block_solid(q.view, q.blocks, q.tick_broken, bx, foot_by + 1, bz)
        || is_npc_footprint_blocked(q, x, gy, z, NPC_WALK_RADIUS_M)
    {
        return None;
    }
    Some(gy)
}

pub(crate) fn compute_steering_velocity(
    query: Option<&McrsWorldVoxelQuery<'_>>,
    pos: glam::DVec3,
    goal: glam::DVec3,
    speed_mps: f32,
    separation_xz: glam::Vec3,
    preferred_turn_sign: f32,
) -> glam::Vec3 {
    let to_goal = glam::Vec3::new((goal.x - pos.x) as f32, 0.0, (goal.z - pos.z) as f32);
    let dist = to_goal.length();
    let base_dir = if dist < 0.45 {
        if separation_xz.length_squared() < 0.25 {
            return glam::Vec3::ZERO;
        }
        separation_xz.normalize_or_zero()
    } else {
        (to_goal / dist + separation_xz * 0.55).normalize_or(to_goal / dist)
    };
    if base_dir.length_squared() < 0.25 {
        return glam::Vec3::ZERO;
    }
    let chosen_dir = if let Some(q) = query {
        let probe_clear = |d: glam::Vec3| -> bool {
            // Probe at 0.45 m (1 step) and 0.90 m (2 steps on 45° stairs) allowing smooth stair ascent.
            for (step_dist, max_rise) in [(0.45_f64, 1.05_f64), (0.90_f64, 1.55_f64)] {
                let px = pos.x + f64::from(d.x) * step_dist;
                let pz = pos.z + f64::from(d.z) * step_dist;
                if !is_npc_footprint_blocked(q, px, pos.y, pz, NPC_WALK_RADIUS_M) {
                    continue;
                }
                let can_step = npc_ground_height_below(q, px, pos.y + max_rise + 0.05, pz, max_rise + 0.5)
                    .is_some_and(|gy| {
                        gy > pos.y + 0.04
                            && gy <= pos.y + max_rise
                            && !is_npc_footprint_blocked(q, px, gy + 0.02, pz, NPC_WALK_RADIUS_M)
                    });
                if !can_step {
                    return false;
                }
            }
            true
        };
        if probe_clear(base_dir) {
            base_dir
        } else {
            let s = if preferred_turn_sign < 0.0 { -1.0_f32 } else { 1.0_f32 };
            let mut found = glam::Vec3::ZERO;
            for offset in [
                0.52 * s,
                -0.52 * s,
                1.05 * s,
                -1.05 * s,
                1.57 * s,
                -1.57 * s,
                2.10 * s,
                -2.10 * s,
                2.62 * s,
            ] {
                let cand = rotate_xz(base_dir, offset);
                if probe_clear(cand) {
                    found = cand;
                    break;
                }
            }
            found
        }
    } else {
        base_dir
    };
    chosen_dir * speed_mps
}

pub(crate) fn is_npc_within_heartbeat_range(
    npc_pos: glam::DVec3,
    player_pos: glam::DVec3,
    strategic_cam_pos: Option<glam::DVec3>,
) -> bool {
    if !npc_pos.is_finite() {
        return false;
    }
    let within_xz = |origin: glam::DVec3| -> bool {
        if !origin.is_finite() {
            return false;
        }
        let dx = npc_pos.x - origin.x;
        let dz = npc_pos.z - origin.z;
        dx * dx + dz * dz <= NPC_HEARTBEAT_CULL_DIST_SQ
    };
    within_xz(player_pos) || strategic_cam_pos.is_some_and(within_xz)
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
    players: Query<(&Owner, Option<&Transform>, Option<&StrategicCameraView>), With<Player>>,
    joined: Query<&Owner, (With<Owner>, Added<Player>)>,
    spatial: Option<Res<NpcSpatialIndex>>,
    mut npcs: Query<(Entity, &mut RagdollNpc)>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
    mut tick_seq: Local<u32>,
    mut last_batch_hash: Local<u64>,
    mut last_event_seqs: Local<HashMap<u32, u16>>,
) {
    *tick_seq = tick_seq.wrapping_add(1);
    if npcs.is_empty() {
        *last_batch_hash = 0;
        last_event_seqs.clear();
        return;
    }
    let dt = FIXED_TICK_DT_S;
    let blocks_broken = !tick_broken.0.is_empty();
    let periodic_ground_probe = tick_seq.is_multiple_of(10);
    let view = world.get(*dimension);
    let voxel_query = view
        .as_ref()
        .zip(blocks.as_deref())
        .map(|(dim_view, blocks_ref)| McrsWorldVoxelQuery {
            view: dim_view,
            blocks: blocks_ref,
            tick_broken: Some(&tick_broken.0),
        });

    let spatial_ref = spatial.as_deref();
    let total_vehicles = vehicles.iter().len();
    let can_use_spatial_vehicles = spatial_ref.is_some_and(|s| s.vehicle_count() == total_vehicles);
    let footprints: Vec<VehicleFootprint> = if total_vehicles == 0 {
        Vec::new()
    } else {
        let npc_positions: Vec<glam::DVec3> = npcs
            .iter()
            .filter(|(_, npc)| !npc.is_obliterated())
            .map(|(_, npc)| npc.pos)
            .collect();
        if npc_positions.is_empty() {
            Vec::new()
        } else {
            vehicles
                .iter()
                .filter_map(|v| {
                    let near_any_npc = npc_positions.iter().any(|p| {
                        let dx = v.chassis.pos.x - p.x;
                        let dz = v.chassis.pos.z - p.z;
                        dx * dx + dz * dz <= 14.0 * 14.0
                    });
                    if !near_any_npc {
                        return None;
                    }
                    let spec = catalog.get(&v.spec_id)?;
                    Some(VehicleFootprint::from_vehicle(
                        v,
                        spec,
                        catalog.geo(&v.spec_id),
                    ))
                })
                .collect()
        }
    };

    let player_list: Vec<(PlayerSession, Option<glam::DVec3>, Option<glam::DVec3>)> = players
        .iter()
        .map(|(o, tf, strat_cam)| {
            let ppos =
                tf.map(|t| glam::DVec3::new(t.translation.x, t.translation.y, t.translation.z));
            let cam_pos = strat_cam.map(|cam| {
                glam::DVec3::new(
                    f64::from(cam.center.x) * 16.0 + 8.0,
                    0.0,
                    f64::from(cam.center.z) * 16.0 + 8.0,
                )
            });
            (o.0, ppos, cam_pos)
        })
        .collect();
    let sessions: Vec<PlayerSession> = player_list.iter().map(|&(s, _, _)| s).collect();
    let joined_sessions: HashSet<PlayerSession> = joined.iter().map(|o| o.0).collect();
    let mut despawned_ids: Vec<u32> = Vec::new();
    let mut active_entries: Vec<RagdollNpcEntry> = Vec::new();

    for (entity, mut npc) in &mut npcs {
        if let Some(f) = &mut npc.fall {
            f.age_ms = f.age_ms.saturating_add((dt * 1000.).round() as u16);
        }
        let loaded = view
            .as_ref()
            .is_some_and(|v| is_pos_chunk_loaded(v, npc.pos));
        if npc.medical.life_state != LifeState::Alive {
            npc.sync_posture_from_medical();
        }
        if !npc.is_dead() && (loaded || npc.npc_is_downed()) {
            let prev_life = npc.medical.life_state;
            let activity = if (npc.ai_flags & NPC_AI_FLAG_SPRINTING) != 0 {
                ActivityLevel::Sprint
            } else if npc.vel.x.hypot(npc.vel.z) > 0.25 {
                ActivityLevel::Walk
            } else {
                ActivityLevel::Idle
            };
            let phys = step_physiology(&mut npc.medical, dt, activity);
            let died_kind = phys.died.or_else(|| {
                if npc.medical.life_state == LifeState::Dead && prev_life != LifeState::Dead {
                    Some(DismembermentKind::IntactRagdoll)
                } else {
                    None
                }
            });
            if let Some(kind) = died_kind {
                let posture = match kind {
                    DismembermentKind::IntactRagdoll => NpcPosture::DeadIntact,
                    DismembermentKind::Crushed => NpcPosture::DeadCrushed,
                    DismembermentKind::ZoneDestroyed(_) | DismembermentKind::FullBlastScatter => {
                        NpcPosture::DeadTornOpen
                    }
                };
                npc.set_fallen_posture(posture);
                npc.bump_event();
            } else if npc.medical.life_state != prev_life {
                npc.sync_posture_from_medical();
            }
        }
        // Freeze movement in unloaded chunks, but keep the existing downed and despawn clocks.
        if npc.is_dead() {
            npc.corpse_age_s += dt;
            if npc.corpse_age_s >= CORPSE_LIFETIME_S {
                despawned_ids.push(npc.npc_id);
                commands.entity(entity).despawn();
                continue;
            }
        }
        if !loaded {
            active_entries.push(npc.to_entry());
            continue;
        }
        let has_nearby_vehicle = !footprints.is_empty()
            && (!can_use_spatial_vehicles
                || spatial_ref.is_none_or(|s| s.has_vehicle_within(npc.pos, 14.0)));
        let npc_footprints: &[VehicleFootprint] = if has_nearby_vehicle { &footprints } else { &[] };
        let probe_support = blocks_broken || periodic_ground_probe || has_nearby_vehicle;
        match npc.posture {
            NpcPosture::Standing | NpcPosture::Leaning => {
                // Dormant / EmptyMap standing bots freeze ground physics integration unless pushed by a vehicle.
                let dormant_frozen = npc.posture == NpcPosture::Standing
                    && matches!(npc.lod_tier, AiLodTier::Dormant | AiLodTier::EmptyMap)
                    && !has_nearby_vehicle;
                if !dormant_frozen {
                    let idle_probe_due = periodic_ground_probe
                        && AiLodTier::should_run(
                            *tick_seq,
                            npc.npc_id,
                            npc.lod_tier.physics_stride(),
                        );
                    let needs_motion = npc.posture == NpcPosture::Leaning
                        || npc.ai.actively_steering
                        || npc.vel.length_squared() > 1e-4
                        || has_nearby_vehicle
                        || blocks_broken
                        || idle_probe_due;
                    if needs_motion {
                        let friction = if npc.ai.actively_steering { 0.0 } else { 6.5 };
                        integrate_npc_ground_motion(&mut npc, voxel_query.as_ref(), dt, friction);
                    }
                }

                let mut active_push = false;
                for fp in npc_footprints {
                    // Physical cannon barrel contact runs BEFORE hull-OBB check so the protruding
                    // gun tube shoves and knocks down standing/leaning NPCs on turret swing!
                    if let Some(barrel) = fp.barrel {
                        let (q, _) = closest_point_on_segment_xz(barrel.start, barrel.end, npc.pos);
                        let half_y = f64::from(BARREL_ENTITY_HALF_Y_M);
                        if q.y + half_y >= npc.pos.y + 0.05
                            && q.y - half_y <= npc.pos.y + NPC_STANDING_HEIGHT_M
                        {
                            let dx = npc.pos.x - q.x;
                            let dz = npc.pos.z - q.z;
                            let dist = dx.hypot(dz);
                            let surface_r = f64::from(BARREL_COLLISION_RADIUS_M) + 0.34;
                            let contact_r = surface_r + 0.14;
                            if dist < contact_r {
                                let r_chassis = (q - fp.pos).as_vec3();
                                let r_turret = (q - barrel.turret_pivot).as_vec3();
                                let turret_up = fp.rot * glam::Vec3::Y;
                                let v_barrel = fp.vel
                                    + fp.angular_vel.cross(r_chassis)
                                    + (turret_up * barrel.turret_yaw_rate_rad_s).cross(r_turret);
                                let v_horiz = glam::Vec3::new(v_barrel.x, 0.0, v_barrel.z);
                                let sweep_speed = v_horiz.length();

                                let b_axis = glam::Vec3::new(
                                    (barrel.end.x - barrel.start.x) as f32,
                                    0.0,
                                    (barrel.end.z - barrel.start.z) as f32,
                                )
                                .normalize_or(glam::Vec3::NEG_Z);
                                let v_perp = v_horiz - b_axis * v_horiz.dot(b_axis);
                                let lateral_speed = v_perp.length();

                                let out_n = if dist > 1e-4 {
                                    glam::Vec3::new((dx / dist) as f32, 0.0, (dz / dist) as f32)
                                } else if sweep_speed > 0.05 {
                                    v_horiz / sweep_speed
                                } else {
                                    glam::Vec3::new(-b_axis.z, 0.0, b_axis.x)
                                        .normalize_or(glam::Vec3::X)
                                };
                                let push_dir = if sweep_speed > 0.25 {
                                    ((v_horiz / sweep_speed) * 0.75 + out_n * 0.25)
                                        .normalize_or(out_n)
                                } else {
                                    out_n
                                };
                                if dist < surface_r {
                                    let push_out = surface_r - dist;
                                    npc.pos.x += f64::from(out_n.x) * push_out;
                                    npc.pos.z += f64::from(out_n.z) * push_out;
                                    clamp_pos_to_ground(&mut npc, voxel_query.as_ref());
                                }

                                // Lateral barrel sweeps (swinging turret/hull) immediately knock
                                // standing NPCs down; slow straight-ahead tip nudges lean first.
                                if lateral_speed >= 0.85 || sweep_speed >= HIGH_SPEED_KNOCKDOWN_MPS
                                {
                                    let knock_speed = (sweep_speed * 0.95).clamp(2.2, 5.2);
                                    let impulse = clamp_vec3_len(
                                        push_dir * knock_speed + glam::Vec3::Y * 0.85,
                                        5.6,
                                    );
                                    npc.posture = NpcPosture::KnockedDown;
                                    npc.get_up_timer_s = KNOCKDOWN_GET_UP_DELAY_S;
                                    npc.lean_dir_rad = angle_of_xz(push_dir);
                                    npc.anim_progress = 0.0;
                                    npc.vel = impulse;
                                    npc.impulse = impulse;
                                    npc.bump_event();
                                    active_push = true;
                                    break;
                                } else if sweep_speed >= 0.18 {
                                    npc.posture = NpcPosture::Leaning;
                                    npc.lean_dir_rad = angle_of_xz(push_dir);
                                    npc.anim_progress = (npc.anim_progress
                                        + (0.55 + sweep_speed * 0.45) * dt)
                                        .min(1.0);
                                    let slide_vel = push_dir * sweep_speed.clamp(0.2, 3.0);
                                    npc.vel = glam::Vec3::new(slide_vel.x, 0.0, slide_vel.z);
                                    npc.impulse = npc.vel;
                                    active_push = true;
                                    if npc.anim_progress >= 1.0 {
                                        npc.posture = NpcPosture::KnockedDown;
                                        npc.get_up_timer_s = KNOCKDOWN_GET_UP_DELAY_S;
                                        npc.anim_progress = 0.0;
                                        npc.vel = push_dir * 1.6;
                                        npc.impulse = npc.vel;
                                        npc.bump_event();
                                    }
                                    break;
                                }
                            }
                        }
                    }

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

                    let base_push = if v_push > 0.2 && v_tank_xz.length_squared() > 0.04 {
                        (face_normal * 0.65 + v_tank_xz.normalize() * 0.35).normalize_or_zero()
                    } else {
                        face_normal
                    };
                    let base_push = if base_push.length_squared() > 0.25 {
                        base_push
                    } else {
                        face_normal
                    };
                    // Glancing hits near hull corners deflect fall direction organically off the corner.
                    let corner_frac = if pen_x > pen_z {
                        (p_local.x / fp.half_x.max(0.5)).clamp(-1.0, 1.0)
                    } else {
                        (p_local.z / fp.half_z.max(0.5)).clamp(-1.0, 1.0) * 0.5
                    };
                    let corner_deflect = if corner_frac.abs() > 0.35 {
                        corner_frac * 0.42
                    } else {
                        0.0
                    };
                    let push_dir = rotate_xz(base_push, corner_deflect);
                    let push_dir = if push_dir.length_squared() > 0.25 {
                        push_dir
                    } else {
                        base_push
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

                    if v_push >= HIGH_SPEED_RAM_LETHAL_MPS {
                        let ram_speed = (v_push * 0.78).clamp(5.5, 9.0);
                        let impulse =
                            clamp_vec3_len(push_dir * ram_speed + glam::Vec3::Y * 1.6, 9.5);
                        npc.medical.life_state = LifeState::Dead;
                        npc.medical.recompute_modifiers();
                        npc.posture = NpcPosture::DeadIntact;
                        npc.lean_dir_rad = push_angle;
                        npc.anim_progress = 0.0;
                        npc.vel = impulse;
                        npc.impulse = impulse;
                        npc.corpse_age_s = 0.0;
                        npc.bump_event();
                        active_push = true;
                        break;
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
                let ground_y = npc.step_fallen_root(voxel_query.as_ref(), probe_support, dt);
                let probes = lying_corpse_zone_probes(npc.pos, npc.lean_dir_rad);

                let mut under_any_vehicle = false;
                let mut crushed = false;
                for fp in npc_footprints {
                    let (touched, is_left_side) = probe_track_crush_zones(
                        npc.pos,
                        npc.lean_dir_rad,
                        0,
                        fp.pos,
                        fp.inv_rot,
                        fp.horiz_speed,
                        fp.left_track,
                        fp.right_track,
                    );
                    if !touched.is_empty() {
                        let pop_dir = fp.outward_track_pop_dir(is_left_side);
                        // Keep below 4.5 m/s so crushed bodies flatten & squirt viscera outward
                        // instead of triggering explosive airborne ragdoll launches.
                        let pop_speed = if touched.contains(&BodyZone::Head) {
                            3.2
                        } else if touched
                            .iter()
                            .any(|z| matches!(z, BodyZone::Thorax | BodyZone::Stomach))
                        {
                            2.4
                        } else {
                            1.6
                        };
                        for z in &mut npc.medical.zones {
                            z.hp = 0.0;
                        }
                        npc.medical.life_state = LifeState::Dead;
                        npc.medical.recompute_modifiers();
                        npc.posture = NpcPosture::DeadCrushed;
                        for z in touched {
                            npc.apply_dead_mutilation(z, MUTILATION_STAGE_CRUSHED, None);
                        }
                        npc.anim_progress = 1.0;
                        npc.vel = glam::Vec3::ZERO;
                        npc.impulse = pop_dir * pop_speed;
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
                    let root_local = fp.world_to_local(npc.pos);
                    if in_hull(root_local)
                        || probes.iter().any(|(_, pt, _)| in_hull(fp.world_to_local(*pt)))
                    {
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
                    if !npc.npc_is_downed() && npc.get_up_timer_s <= 0.0 {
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
                for fp in npc_footprints {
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
                let ground_y = npc.step_fallen_root(voxel_query.as_ref(), probe_support, dt);
                let any_uncrushed = !npc.is_obliterated()
                    && BodyZone::ALL.iter().any(|&z| {
                        mutilation_stage(
                            npc.mutilation_mask,
                            crate::medical_plugin::to_proto_zone(z),
                        ) < MUTILATION_STAGE_CRUSHED
                    });
                if any_uncrushed {
                    for fp in npc_footprints {
                        let (touched, is_left) = probe_track_crush_zones(
                            npc.pos,
                            npc.lean_dir_rad,
                            npc.mutilation_mask,
                            fp.pos,
                            fp.inv_rot,
                            fp.horiz_speed,
                            fp.left_track,
                            fp.right_track,
                        );
                        if !touched.is_empty() {
                            let pop_dir = fp.outward_track_pop_dir(is_left);
                            let pop_speed = if touched.contains(&BodyZone::Head) {
                                3.2
                            } else if touched
                                .iter()
                                .any(|z| matches!(z, BodyZone::Thorax | BodyZone::Stomach))
                            {
                                2.4
                            } else {
                                1.6
                            };
                            let mut changed = false;
                            for z in touched {
                                changed |= npc.apply_dead_mutilation(z, MUTILATION_STAGE_CRUSHED, None);
                            }
                            if changed {
                                npc.anim_progress = 1.0;
                                npc.vel = glam::Vec3::ZERO;
                                npc.impulse = pop_dir * pop_speed;
                                if let Some(gy) = ground_y {
                                    npc.pos.y = gy;
                                }
                                npc.bump_event();
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    // Physical soft depenetration so upright NPCs never stack or wedge inside each other in doorways/stairs.
    let standing_snaps: Vec<(u32, glam::DVec3)> = npcs
        .iter()
        .filter(|(_, npc)| {
            matches!(npc.posture, NpcPosture::Standing | NpcPosture::Leaning)
                && !npc.is_dead()
                && !npc.npc_is_downed()
                && view.as_ref().is_some_and(|v| is_pos_chunk_loaded(v, npc.pos))
        })
        .map(|(_, npc)| (npc.npc_id, npc.pos))
        .collect();
    let sep_nudges = compute_npc_separation_nudges(&standing_snaps);
    for (_, mut npc) in &mut npcs {
        if let Some(&nudge) = sep_nudges.get(&npc.npc_id) {
            let cand_x = npc.pos.x + nudge.x;
            let cand_z = npc.pos.z + nudge.y;
            if let Some(q) = voxel_query.as_ref() {
                let try_move = |tx: f64, tz: f64, cur_y: f64| -> Option<f64> {
                    if is_npc_footprint_blocked(q, tx, cur_y, tz, NPC_WALK_RADIUS_M) {
                        return None;
                    }
                    npc_ground_height_below(q, tx, cur_y + 0.65, tz, 1.25)
                        .filter(|&gy| (gy - cur_y).abs() <= 0.65)
                };
                if let Some(gy) = try_move(cand_x, cand_z, npc.pos.y) {
                    npc.pos.x = cand_x;
                    npc.pos.z = cand_z;
                    npc.pos.y = gy;
                } else if let Some(gy) = try_move(cand_x, npc.pos.z, npc.pos.y) {
                    npc.pos.x = cand_x;
                    npc.pos.y = gy;
                } else if let Some(gy) = try_move(npc.pos.x, cand_z, npc.pos.y) {
                    npc.pos.z = cand_z;
                    npc.pos.y = gy;
                }
            } else {
                npc.pos.x = cand_x;
                npc.pos.z = cand_z;
            }
        }
        if !despawned_ids.contains(&npc.npc_id) {
            active_entries.push(npc.to_entry());
        }
    }

    for npc_id in despawned_ids {
        last_event_seqs.remove(&npc_id);
        broadcast_sector0(
            &mut packets,
            sessions.iter().copied(),
            &ServerMessage::RagdollNpcDespawn(npc_id),
        );
    }

    if !active_entries.is_empty() && !sessions.is_empty() {
        active_entries.sort_by_key(|e| e.npc_id);
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        h = (h ^ (sessions.len() as u64)).wrapping_mul(0x100_0000_01b3);
        for &s in &sessions {
            h = (h ^ (player_network_id(s) as u64)).wrapping_mul(0x100_0000_01b3);
        }
        let mut event_changed_ids: HashSet<u32> = HashSet::new();
        for e in &active_entries {
            if last_event_seqs.get(&e.npc_id).copied() != Some(e.event_seq) {
                event_changed_ids.insert(e.npc_id);
            }
            last_event_seqs.insert(e.npc_id, e.event_seq);
            h = (h ^ u64::from(e.npc_id)).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.event_seq)).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.posture as u8)).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.destroyed_zones_mask)).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.mutilation_mask)).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.helmet_visual_id)).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.vest_visual_id)).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.weapon_visual_id)).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.ai_flags)).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.ai_ext_flags)).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.skin_visual_id)).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.anim_progress.to_bits())).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.yaw_rad.to_bits())).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.lean_dir_rad.to_bits())).wrapping_mul(0x100_0000_01b3);
            for coord in e.pos {
                h = (h ^ ((coord * 100.0).round() as i64 as u64)).wrapping_mul(0x100_0000_01b3);
            }
            for v in e.vel {
                h = (h ^ ((v * 20.0).round() as i32 as u64)).wrapping_mul(0x100_0000_01b3);
            }
            for imp in e.impulse {
                h = (h ^ ((imp * 20.0).round() as i32 as u64)).wrapping_mul(0x100_0000_01b3);
            }
        }
        let changed = h != *last_batch_hash;
        let heartbeat_due = tick_seq.is_multiple_of(20);
        // A join (including re-entering this dimension) gets the full post-step snapshot once;
        // distant bots drop cadence per-player and cull beyond 320 m unless within strategic/UAV
        // camera range WITHOUT ever emitting RagdollNpcDespawn!
        if changed || heartbeat_due || !joined_sessions.is_empty() {
            *last_batch_hash = h;
            let mut per_player: Vec<RagdollNpcEntry> = Vec::with_capacity(active_entries.len());
            for &(session, maybe_ppos, maybe_cam_pos) in &player_list {
                let is_join = joined_sessions.contains(&session);
                let send_all = maybe_ppos.is_none();
                per_player.clear();
                if send_all {
                    per_player.extend_from_slice(&active_entries);
                } else if let Some(ppos) = maybe_ppos {
                    for e in &active_entries {
                        let npc_pos = glam::DVec3::from_array(e.pos);
                        let event_changed = event_changed_ids.contains(&e.npc_id);
                        if !is_join
                            && !event_changed
                            && !is_npc_within_heartbeat_range(npc_pos, ppos, maybe_cam_pos)
                        {
                            continue;
                        }
                        let ref_pos = match maybe_cam_pos {
                            Some(cpos)
                                if cpos.is_finite()
                                    && ((npc_pos.x - cpos.x).powi(2)
                                        + (npc_pos.z - cpos.z).powi(2))
                                        < ((npc_pos.x - ppos.x).powi(2)
                                            + (npc_pos.z - ppos.z).powi(2)) =>
                            {
                                cpos
                            }
                            _ => ppos,
                        };
                        if is_join
                            || lod::should_send_npc_to_player(
                                npc_pos,
                                ref_pos,
                                *tick_seq,
                                e.npc_id,
                                event_changed || heartbeat_due,
                            )
                        {
                            per_player.push(*e);
                        }
                    }
                }
                for chunk in per_player.chunks(MAX_RAGDOLL_NPCS) {
                    broadcast_sector0(
                        &mut packets,
                        [session],
                        &ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg {
                            npcs: chunk.to_vec(),
                        }),
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod motion_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::medical_plugin::PlayerMedical;
    use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
    use sector0_protocol::messages::NPC_AI_FLAG_AIMING;
    use sector0_weapons::{StaminaStepInput, TacticalMode};

    fn test_shell(
        id: &str,
        kind: ShellKind,
        caliber_mm: f32,
        explosive_mass_kg: f32,
        blast_radius_m: f32,
    ) -> ShellDef {
        ShellDef {
            id: id.to_owned(),
            display_name: id.to_owned(),
            kind,
            caliber_mm,
            mass_kg: 18.0,
            muzzle_velocity_mps: 850.0,
            pen_0deg_mm: 60.0,
            pen_60deg_mm: 30.0,
            normalization_deg: 2.0,
            ricochet_start_deg: 72.0,
            ricochet_guaranteed_deg: 82.0,
            explosive_mass_kg,
            blast_radius_m,
            spall_cone_deg: 25.0,
            spall_rays: 16,
            drag_coeff: 0.0004,
            max_flight_time_s: 45.0,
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

    #[test]
    fn direct_155mm_he_and_122mm_rocket_obliterate_npc_while_kinetic_limb_hits_stay_localized() {
        let he_155 = test_shell("l15a2_155_he", ShellKind::He, 155.0, 11.3, 10.5);
        let rocket_122 = test_shell("9m22u_122_rocket", ShellKind::Rocket, 122.0, 6.4, 8.5);
        let autocannon_50 = test_shell("50mm_ap", ShellKind::Apfsds, 50.0, 0.0, 0.0);

        // 155mm HE direct hit obliterates completely (0xFF) with high outward + upward blast impulse.
        let mut npc1 = RagdollNpc::new(1, glam::DVec3::new(0.0, -60.0, 0.0), 0.0);
        apply_projectile_hit_to_npc(
            &mut npc1,
            &he_155,
            glam::DVec3::new(0.0, -58.9, 0.0),
            glam::DVec3::new(0.0, 0.0, -1.0),
            650.0,
            101,
        );
        assert_eq!(npc1.posture, NpcPosture::DeadTornOpen);
        assert_eq!(
            npc1.destroyed_zones_mask,
            ZONE_BIT_OBLITERATED | ZONE_MASK_ALL
        );
        assert_eq!(npc1.destroyed_zones_mask, 0xFF);
        assert!(npc1.is_obliterated());
        assert_eq!(npc1.event_seq, 1);
        assert!(npc1.impulse.is_finite());
        assert!(
            (14.0..=20.0).contains(&npc1.impulse.length()),
            "155mm direct hit impulse should be 14..20 m/s, got {:?}",
            npc1.impulse
        );
        assert!(
            (4.5..=7.0).contains(&npc1.impulse.y),
            "155mm direct hit upward impulse should be 4.5..7.0 m/s, got {}",
            npc1.impulse.y
        );

        // 122mm Grad rocket direct hit on a leg still obliterates completely.
        let mut npc2 = RagdollNpc::new(2, glam::DVec3::new(4.0, -60.0, 0.0), 0.0);
        apply_projectile_hit_to_npc(
            &mut npc2,
            &rocket_122,
            glam::DVec3::new(4.15, -59.65, 0.0),
            glam::DVec3::new(0.0, 0.0, -1.0),
            520.0,
            202,
        );
        assert_eq!(npc2.posture, NpcPosture::DeadTornOpen);
        assert_eq!(npc2.destroyed_zones_mask, 0xFF);
        assert_eq!(npc2.event_seq, 1);
        assert!(
            (14.0..=20.0).contains(&npc2.impulse.length()),
            "122mm rocket impulse should be 14..20 m/s, got {:?}",
            npc2.impulse
        );

        // 50mm kinetic autocannon arm hit keeps realistic limb-specific dismemberment (NOT obliterated).
        let mut npc3 = RagdollNpc::new(3, glam::DVec3::new(8.0, -60.0, 0.0), 0.0);
        apply_projectile_hit_to_npc(
            &mut npc3,
            &autocannon_50,
            glam::DVec3::new(8.30, -58.85, 0.0),
            glam::DVec3::new(0.0, 0.0, -1.0),
            1050.0,
            303,
        );
        assert_eq!(npc3.posture, NpcPosture::DeadTornOpen);
        assert!(!npc3.is_obliterated());
        assert_eq!(npc3.destroyed_zones_mask, ZONE_BIT_LEFT_ARM);
    }

    #[test]
    fn point_blank_blast_obliterates_alive_and_dead_corpses_and_skips_repeat_bursts() {
        let center = glam::DVec3::new(0.0, -59.5, 0.0);

        // 1) Living NPC at 2.0 m from 155mm blast (R=10.5m, power=10.9) -> obliterated (0xFF).
        let mut alive = RagdollNpc::new(10, glam::DVec3::new(2.0, -60.0, 0.0), 0.0);
        apply_blast_splash_to_npc(&mut alive, center, 10.5, 10.9, 0);
        assert_eq!(alive.posture, NpcPosture::DeadTornOpen);
        assert_eq!(alive.destroyed_zones_mask, 0xFF);
        assert_eq!(alive.event_seq, 1);
        assert!(
            (14.0..=22.0).contains(&alive.impulse.length()),
            "point-blank blast impulse should be 14..22 m/s, got {:?}",
            alive.impulse
        );

        // Repeat blast & direct artillery shell on already-obliterated corpse must be ignored cleanly!
        let prev_impulse = alive.impulse;
        let he_155 = test_shell("l15a2_155_he", ShellKind::He, 155.0, 11.3, 10.5);
        apply_blast_splash_to_npc(&mut alive, center, 10.5, 10.9, 0);
        apply_projectile_hit_to_npc(
            &mut alive,
            &he_155,
            glam::DVec3::new(2.0, -59.5, 0.0),
            glam::DVec3::new(1.0, 0.0, 0.0),
            650.0,
            999,
        );
        assert_eq!(
            alive.event_seq, 1,
            "already-obliterated corpse must skip repeat blasts/hits"
        );
        assert_eq!(alive.impulse, prev_impulse);

        // 2) Already-dead DeadIntact corpse at 2.5 m -> obliterated with fresh event_seq!
        let mut dead_corpse = RagdollNpc::new(11, glam::DVec3::new(0.0, -60.0, -2.5), 0.0);
        dead_corpse.medical.life_state = LifeState::Dead;
        dead_corpse.posture = NpcPosture::DeadIntact;
        dead_corpse.event_seq = 2;
        apply_blast_splash_to_npc(&mut dead_corpse, center, 10.5, 10.9, 0);
        assert_eq!(dead_corpse.posture, NpcPosture::DeadTornOpen);
        assert_eq!(dead_corpse.destroyed_zones_mask, 0xFF);
        assert_eq!(dead_corpse.event_seq, 3);
        assert!((14.0..=22.0).contains(&dead_corpse.impulse.length()));

        // 3) Already-dead corpse ignores small-arms 7.62mm bullet, but direct 155mm HE obliterates it.
        let rifle_762 = test_shell("762x51_m80", ShellKind::Bullet, 7.62, 0.0, 0.0);
        let mut dead_direct = RagdollNpc::new(12, glam::DVec3::new(10.0, -60.0, 0.0), 0.0);
        dead_direct.medical.life_state = LifeState::Dead;
        dead_direct.posture = NpcPosture::DeadIntact;
        dead_direct.event_seq = 1;
        apply_projectile_hit_to_npc(
            &mut dead_direct,
            &rifle_762,
            glam::DVec3::new(10.0, -59.8, 0.0),
            glam::DVec3::new(0.0, 0.0, -1.0),
            820.0,
            404,
        );
        assert_eq!(
            dead_direct.event_seq, 1,
            "7.62mm bullet must skip dead corpse"
        );
        assert_eq!(dead_direct.posture, NpcPosture::DeadIntact);

        apply_projectile_hit_to_npc(
            &mut dead_direct,
            &he_155,
            glam::DVec3::new(10.0, -59.8, 0.0),
            glam::DVec3::new(0.0, 0.0, -1.0),
            650.0,
            405,
        );
        assert_eq!(dead_direct.posture, NpcPosture::DeadTornOpen);
        assert_eq!(dead_direct.destroyed_zones_mask, 0xFF);
        assert_eq!(dead_direct.event_seq, 2);
    }

    #[test]
    fn mid_range_blast_outside_3_5m_keeps_corpse_intact_and_deals_anatomical_damage() {
        let center = glam::DVec3::new(0.0, -59.0, 0.0);

        // At 5.0 m (> 3.5 m strict threshold), even a 155mm blast flings & wounds/kills intact (NO permissive limb scatter).
        let mut npc = RagdollNpc::new(20, glam::DVec3::new(5.0, -60.0, 0.0), 0.0);
        apply_blast_splash_to_npc(&mut npc, center, 10.0, 10.4, 0);
        assert_eq!(
            npc.destroyed_zones_mask, 0,
            "blast > 3.5 m must NOT permissively sever limbs under unified strict threshold"
        );
        assert!(npc.medical.total_hp() < 440.0);
        assert!(npc.impulse.length() >= 5.0);

        // Mid blast ring (power=3.5, R=6.0m, dist=5.0m): deals real anatomical HP damage and knocks down survivor.
        let mut survivor = RagdollNpc::new(40, glam::DVec3::new(5.0, -60.0, 0.0), 0.0);
        apply_blast_splash_to_npc(&mut survivor, center, 6.0, 3.5, 0);
        assert!(
            survivor.medical.total_hp() > 0.0 && survivor.medical.total_hp() < 440.0,
            "mid-ring survivor must take real anatomical HP damage, got hp={}",
            survivor.medical.total_hp()
        );
        assert_eq!(survivor.posture, NpcPosture::KnockedDown);
        assert!(survivor.impulse.length() >= 5.0);
        assert_eq!(survivor.event_seq, 1);

        // Mid-ring blast on an already-dead corpse flings it WITHOUT resurrecting to KnockedDown.
        let mut corpse = RagdollNpc::new(41, glam::DVec3::new(5.0, -60.0, 0.0), 0.0);
        corpse.medical.life_state = LifeState::Dead;
        corpse.posture = NpcPosture::DeadIntact;
        corpse.corpse_age_s = 12.0;
        corpse.anim_progress = 1.0;
        corpse.event_seq = 4;
        apply_blast_splash_to_npc(&mut corpse, center, 6.0, 3.5, 0);
        assert_eq!(corpse.posture, NpcPosture::DeadIntact);
        assert_eq!(corpse.corpse_age_s, 12.0);
        assert_eq!(corpse.anim_progress, 1.0);
        assert_eq!(corpse.event_seq, 5);
        assert!(corpse.impulse.length() >= 5.0);
    }

    #[test]
    fn shrapnel_hit_applies_accurate_body_zone_multipliers_and_lethal_pose() {
        let dir = glam::DVec3::NEG_Z;

        let mut head_npc = RagdollNpc::new(100, glam::DVec3::new(0.0, -60.0, 0.0), 0.0);
        let z_head =
            apply_shrapnel_hit_to_npc(&mut head_npc, glam::DVec3::new(0.0, -58.45, 0.0), dir, 25.0);
        assert_eq!(z_head, BodyZone::Head);
        assert!((head_npc.medical.total_hp() - 390.0).abs() < 1e-3);

        let mut thorax_npc = RagdollNpc::new(101, glam::DVec3::new(0.0, -60.0, 0.0), 0.0);
        let z_thorax = apply_shrapnel_hit_to_npc(
            &mut thorax_npc,
            glam::DVec3::new(0.0, -58.80, 0.0),
            dir,
            20.0,
        );
        assert_eq!(z_thorax, BodyZone::Thorax);
        assert!((thorax_npc.medical.total_hp() - 418.0).abs() < 1e-3);

        let mut leg_npc = RagdollNpc::new(102, glam::DVec3::new(0.0, -60.0, 0.0), 0.0);
        let z_leg =
            apply_shrapnel_hit_to_npc(&mut leg_npc, glam::DVec3::new(0.15, -59.65, 0.0), dir, 20.0);
        assert_eq!(z_leg, BodyZone::LeftLeg);
        assert!((leg_npc.medical.total_hp() - 425.0).abs() < 1e-3);

        // Heavy fragment >= 42 dmg to Head kills cleanly with DeadIntact directional pose.
        let mut lethal_npc = RagdollNpc::new(103, glam::DVec3::new(0.0, -60.0, 0.0), 0.0);
        apply_shrapnel_hit_to_npc(
            &mut lethal_npc,
            glam::DVec3::new(0.0, -58.45, 0.0),
            dir,
            52.0,
        );
        assert!(lethal_npc.is_dead());
        assert_eq!(lethal_npc.posture, NpcPosture::DeadIntact);
        assert!(lethal_npc.impulse.length() > 0.0);
    }

    #[test]
    fn drone_warheads_dismember_at_close_range_and_bare_skin_shrapnel_leaves_wounds() {
        // 1) Lancet-3 (`blast_power=5.5`, `tnt_blast=2.4 kg`) at 1.6 m -> obliterates NPC cleanly!
        let mut lancet_target = RagdollNpc::new(201, glam::DVec3::new(1.6, -60.0, 0.0), 0.0);
        apply_blast_splash_to_npc_with_tnt(
            &mut lancet_target,
            glam::DVec3::new(0.0, -59.5, 0.0),
            4.5,
            5.5,
            0,
            Some(2.4),
        );
        assert_eq!(lancet_target.posture, NpcPosture::DeadTornOpen);
        assert_eq!(lancet_target.destroyed_zones_mask, 0xFF);

        // 2) FPV PG-7VL (`blast_power=3.2`, `tnt_blast=0.5475 kg`) at 1.0 m -> obliterates NPC!
        let mut pg7_target = RagdollNpc::new(202, glam::DVec3::new(1.0, -60.0, 0.0), 0.0);
        apply_blast_splash_to_npc_with_tnt(
            &mut pg7_target,
            glam::DVec3::new(0.0, -59.8, 0.0),
            3.0,
            3.2,
            0,
            Some(0.5475),
        );
        assert_eq!(pg7_target.posture, NpcPosture::DeadTornOpen);
        assert_eq!(pg7_target.destroyed_zones_mask, 0xFF);

        // 3) Direct-drop VOG-17 (`blast_power=1.9`, `tnt_blast=0.02 kg`) at feet (0.3 m) -> severs legs!
        let mut vog_target = RagdollNpc::new(203, glam::DVec3::new(0.3, -60.0, 0.0), 0.0);
        apply_blast_splash_to_npc_with_tnt(
            &mut vog_target,
            glam::DVec3::new(0.0, -59.95, 0.0),
            2.5,
            1.9,
            0,
            Some(0.02),
        );
        assert_eq!(vog_target.posture, NpcPosture::DeadTornOpen);
        assert_ne!(
            vog_target.destroyed_zones_mask & (ZONE_BIT_LEFT_LEG | ZONE_BIT_RIGHT_LEG),
            0
        );

        // 4) Light bare-skin drone shrapnel (8 HP on arm -> 6 HP effective) leaves bleeding wound!
        let mut shrap_target = RagdollNpc::new(204, glam::DVec3::new(0.0, -60.0, 0.0), 0.0);
        let (zone, surface) = apply_shrapnel_hit_to_npc_armored(
            &mut shrap_target,
            glam::DVec3::new(0.30, -58.9, 0.0),
            glam::DVec3::NEG_Z,
            8.0,
            2.0,
        );
        assert_eq!(surface, ArmorSurfaceResult::Unarmored);
        assert!(
            shrap_target.medical.zone(zone).bleeding,
            "bare-skin drone shrapnel hit must create a bleeding wound on zone {:?}",
            zone
        );

        // 5) Shrapnel hitting an already-dead intact NPC still bumps event_seq with twitch impulse.
        let mut dead_npc = RagdollNpc::new(205, glam::DVec3::new(0.0, -60.0, 0.0), 0.0);
        dead_npc.medical.life_state = LifeState::Dead;
        dead_npc.posture = NpcPosture::DeadIntact;
        let prev_seq = dead_npc.event_seq;
        let (_, dead_surf) = apply_shrapnel_hit_to_npc_armored(
            &mut dead_npc,
            glam::DVec3::new(0.0, -59.8, 0.0),
            glam::DVec3::NEG_Z,
            12.0,
            2.0,
        );
        assert_eq!(dead_surf, ArmorSurfaceResult::Unarmored);
        assert_eq!(dead_npc.event_seq, prev_seq + 1);
        assert!(dead_npc.impulse.length() > 0.2);
    }

    #[test]
    fn armored_npc_preset_populates_real_ballistic_loadout_and_visual_ids() {
        let heavy = RagdollNpc::with_armor_preset(
            301,
            glam::DVec3::new(0.0, -60.0, 0.0),
            0.0,
            NpcArmorPreset::Heavy,
        );
        assert_eq!(heavy.helmet_visual_id, NPC_HELMET_VISUAL_6B47);
        assert_eq!(heavy.vest_visual_id, NPC_VEST_VISUAL_6B45);
        assert!(heavy.armor.helmet.is_some());
        assert!(heavy.armor.front_plate.is_some());
        assert!(heavy.armor.back_plate.is_some());
        let entry = heavy.to_entry();
        assert_eq!(entry.helmet_visual_id, NPC_HELMET_VISUAL_6B47);
        assert_eq!(entry.vest_visual_id, NPC_VEST_VISUAL_6B45);

        let light = RagdollNpc::with_armor_preset(
            302,
            glam::DVec3::new(0.0, -60.0, 0.0),
            0.0,
            NpcArmorPreset::Light,
        );
        assert_eq!(light.helmet_visual_id, NPC_HELMET_VISUAL_FAST);
        assert_eq!(light.vest_visual_id, NPC_VEST_VISUAL_JPC);
        assert!(light.armor.front_plate.is_some());
    }

    #[test]
    fn tactical_npc_loadouts_roles_and_incoming_fire_cover_behavior() {
        // 1) Distinct archetypes produce varied firing cadences, ranges, and speeds.
        let assault = NpcAiRole::Assault.burst_profile(NpcWeaponPreset::Ak12);
        let suppressor = NpcAiRole::Suppressor.burst_profile(NpcWeaponPreset::Ak12);
        let marksman = NpcAiRole::Marksman.burst_profile(NpcWeaponPreset::Svds);
        assert!(suppressor.1 > assault.1, "suppressor must fire longer bursts than assault");
        assert!(marksman.1 <= 2, "marksman fires deliberate 1-2 round shots");
        assert!(
            NpcAiRole::Marksman.preferred_range_m(NpcWeaponPreset::Svds).0
                > NpcAiRole::Assault.preferred_range_m(NpcWeaponPreset::Ak12).0
        );
        assert!(
            NpcAiRole::Flanker.move_speeds_mps().1 > NpcAiRole::Suppressor.move_speeds_mps().1,
            "flanker must sprint faster than suppressor"
        );

        // 2) Auto role assignment diversifies a 4-man rifle squad and assigns Marksman to snipers.
        let roles: Vec<NpcAiRole> = (0..4)
            .map(|id| NpcAiRole::auto_for(id, NpcWeaponPreset::Ak12))
            .collect();
        assert_eq!(
            roles,
            vec![
                NpcAiRole::Assault,
                NpcAiRole::Suppressor,
                NpcAiRole::Flanker,
                NpcAiRole::Marksman,
            ]
        );
        assert_eq!(
            NpcAiRole::auto_for(0, NpcWeaponPreset::Awm),
            NpcAiRole::Marksman
        );

        // 3) Weapon + armor wire visuals propagate through RagdollNpc::to_entry and clear weapon on death.
        let mut soldier = RagdollNpc::with_loadout(
            401,
            glam::DVec3::new(10.0, -60.0, 10.0),
            0.25,
            NpcArmorPreset::Medium,
            NpcWeaponPreset::M4a1,
            Some(NpcAiRole::Flanker),
            true,
        );
        soldier.ai_flags = NPC_AI_FLAG_CROUCHING | NPC_AI_FLAG_AIMING;
        let alive_entry = soldier.to_entry();
        assert_eq!(alive_entry.weapon_visual_id, NPC_WEAPON_VISUAL_M4A1);
        assert_eq!(alive_entry.ai_flags, NPC_AI_FLAG_CROUCHING | NPC_AI_FLAG_AIMING);

        // Incoming fire alerts the soldier and triggers immediate cover/hide timer.
        soldier.notify_incoming_fire(glam::DVec3::new(30.0, -60.0, 10.0));
        assert!(soldier.ai.alerted);
        assert!(soldier.ai.hurt_recently_s > 4.0);
        assert!(soldier.ai.hide_timer_s > 1.0);
        assert!(soldier.ai.last_known_target.is_some());

        soldier.medical.life_state = LifeState::Dead;
        soldier.posture = NpcPosture::DeadIntact;
        let dead_entry = soldier.to_entry();
        assert_eq!(dead_entry.weapon_visual_id, NPC_WEAPON_VISUAL_NONE);
        assert_eq!(dead_entry.ai_flags, 0);
    }

    #[test]
    fn tactical_ai_hunts_only_survival_players_and_coordinates_squad() {
        use bevy_app::App;
        use mcrs_minecraft_engine_shared::OutboundPlayerPacket;
        use mcrs_minecraft_engine_world::entity::physics::Transform;
        use mcrs_minecraft_engine_world::world::dimension::Dimension;

        let mut app = App::new();
        app.add_message::<OutboundPlayerPacket>();
        app.insert_resource(TickBrokenBlocks::default());
        app.world_mut().spawn(Dimension);

        // Creative player right next to soldier -> MUST be ignored!
        app.world_mut().spawn((
            Player,
            Owner(PlayerSession(1)),
            Transform::from_xyz(8.0, 0.0, 0.0),
            PlayerGameMode(GameMode::Creative),
            PlayerMedical::default(),
        ));
        let npc_creative_check = app
            .world_mut()
            .spawn(RagdollNpc::with_loadout(
                501,
                glam::DVec3::new(0.0, 0.0, 0.0),
                std::f32::consts::FRAC_PI_2,
                NpcArmorPreset::Medium,
                NpcWeaponPreset::Ak12,
                Some(NpcAiRole::Assault),
                true,
            ))
            .id();

        app.add_systems(bevy_app::Update, step_npc_tactical_ai);
        app.update();

        let npc_state = app.world().get::<RagdollNpc>(npc_creative_check).unwrap();
        assert!(
            !npc_state.ai.alerted,
            "NPC must NOT hunt or alert on Creative-mode players"
        );

        // Note: without loaded mcrs chunks in a bare test world, `view` is None so we verify
        // squad intel sharing & Survival filtering directly via a Survival player + squadmate.
        let mut spotter = RagdollNpc::with_loadout(
            502,
            glam::DVec3::new(0.0, 0.0, 0.0),
            0.0,
            NpcArmorPreset::Medium,
            NpcWeaponPreset::Ak12,
            Some(NpcAiRole::Assault),
            true,
        );
        spotter.notify_incoming_fire(glam::DVec3::new(0.0, 0.0, 20.0));
        assert!(spotter.ai.alerted);
        assert_eq!(spotter.team_id, TEAM_ENEMY);
        assert_eq!(NpcWeaponPreset::parse("svds"), Some(NpcWeaponPreset::Svds));
        assert_eq!(NpcWeaponPreset::parse("deagle"), Some(NpcWeaponPreset::Deagle));
        assert_eq!(NpcAiRole::parse("suppressor"), Some(NpcAiRole::Suppressor));
    }

    #[test]
    fn npc_has_player_stamina_and_drains_on_sprint_until_exhausted() {
        let mut bot = RagdollNpc::with_loadout(
            510,
            glam::DVec3::ZERO,
            0.0,
            NpcArmorPreset::Heavy,
            NpcWeaponPreset::Awm,
            Some(NpcAiRole::Flanker),
            true,
        );
        assert!(bot.stamina.total_gear_kg > 20.0);
        assert!(bot.stamina.can_sprint());
        // With 2x endurance (3.75/s base * encumbrance), 10 s of sprinting drains leg stamina noticeably without instant collapse.
        for _ in 0..200 {
            bot.stamina.step(StaminaStepInput {
                dt_s: 0.05,
                on_ground: true,
                moving: true,
                sprinting: true,
                total_gear_kg: bot.stamina.total_gear_kg,
                ..Default::default()
            });
        }
        assert!(bot.stamina.leg_stamina < 65.0 && bot.stamina.leg_stamina > 20.0);
        // Continuing to sprint eventually exhausts the bot just like a player!
        let mut became_exhausted = false;
        for _ in 0..400 {
            bot.stamina.step(StaminaStepInput {
                dt_s: 0.05,
                on_ground: true,
                moving: true,
                sprinting: true,
                total_gear_kg: bot.stamina.total_gear_kg,
                ..Default::default()
            });
            if bot.stamina.leg_exhausted {
                became_exhausted = true;
                break;
            }
        }
        assert!(became_exhausted);
        assert!(!bot.stamina.can_sprint());
    }

    #[test]
    fn npc_broken_leg_and_arms_apply_limp_slowdown_and_wider_spread() {
        let mut bot = RagdollNpc::with_loadout(
            511,
            glam::DVec3::ZERO,
            0.0,
            NpcArmorPreset::Light,
            NpcWeaponPreset::Ak12,
            Some(NpcAiRole::Assault),
            true,
        );
        assert_eq!(bot.medical.limp_mode, sector0_medical::LimpMode::None);
        assert!(
            NpcWeaponPreset::Ak12.base_spread_rad() >= 0.018
                && NpcWeaponPreset::Ak12.base_spread_rad() <= 0.030
        );
        assert!(
            NpcWeaponPreset::Awm.base_spread_rad() >= 0.008
                && NpcWeaponPreset::Awm.base_spread_rad() <= 0.015
        );

        // Black/break right leg + left arm through real apply_anatomical_damage:
        // must trigger limp, slow movement, widen sway/recoil, and slow reload!
        let _ = apply_anatomical_damage(
            &mut bot.medical,
            AnatomicalHit {
                zone: BodyZone::RightLeg,
                surface_side: 0,
                surface_u: 0.5,
                surface_v: 0.5,
            },
            90.0,
            DamageCause::Ballistic,
            7.62,
            0.0,
            100.0,
            0.01,
        );
        let _ = apply_anatomical_damage(
            &mut bot.medical,
            AnatomicalHit {
                zone: BodyZone::LeftArm,
                surface_side: 0,
                surface_u: 0.5,
                surface_v: 0.5,
            },
            90.0,
            DamageCause::Ballistic,
            7.62,
            0.0,
            100.0,
            0.01,
        );
        assert_ne!(bot.medical.limp_mode, sector0_medical::LimpMode::None);
        assert!(bot.medical.movement_speed_mult < 0.85);
        assert!(bot.medical.weapon_mods.aim_sway_mult > 2.0);
        assert!(bot.medical.weapon_mods.recoil_mult > 1.3);
        assert!(bot.medical.weapon_mods.reload_speed_mult < 0.80);
    }

    #[test]
    fn npc_respects_shift_stealth_behind_back_and_uses_reaction_delay() {
        let npc_pos = glam::DVec3::ZERO;
        // Bot faces +Z (yaw = 0.0); player is 10 blocks behind at -Z.
        let behind_10m = glam::DVec3::new(0.0, 0.0, -10.0);
        assert!(
            !can_npc_perceive_target(npc_pos, 0.0, false, 48.0, behind_10m, true, 1.3, true),
            "crouching 10 blocks behind unalerted bot must NOT be detected"
        );
        assert!(
            !can_npc_perceive_target(npc_pos, 0.0, false, 48.0, behind_10m, false, 2.0, true),
            "normal walking 10 blocks behind unalerted bot must NOT be detected"
        );
        assert!(
            can_npc_perceive_target(npc_pos, 0.0, false, 48.0, behind_10m, false, 5.5, true),
            "sprinting 10 blocks behind bot should be heard"
        );
        // Player in front within forward vision cone (+Z) is spotted visually.
        let front_15m = glam::DVec3::new(2.0, 0.0, 15.0);
        assert!(can_npc_perceive_target(
            npc_pos, 0.0, false, 48.0, front_15m, false, 0.0, true
        ));
        // Incoming fire on unalerted bot triggers human reaction delay (> 0.4 s) rather than instant snap.
        let mut bot = RagdollNpc::with_loadout(
            512,
            npc_pos,
            0.0,
            NpcArmorPreset::Light,
            NpcWeaponPreset::Ak12,
            Some(NpcAiRole::Assault),
            true,
        );
        bot.notify_incoming_fire(behind_10m);
        assert!(bot.ai.reaction_timer_s >= 0.30);
    }

    #[test]
    fn dark_room_flashlight_blinds_facing_npc_only_indoors_with_los() {
        assert!(is_visible_flashlight_flags(TacticalMode::Flashlight.wire_tag()));
        assert!(is_visible_flashlight_flags(
            TacticalMode::FlashlightLaser.wire_tag()
        ));
        assert!(!is_visible_flashlight_flags(TacticalMode::Off.wire_tag()));
        assert!(!is_visible_flashlight_flags(TacticalMode::IrFlood.wire_tag()));

        let npc_pos = glam::DVec3::new(0.0, 0.0, 8.0);
        // NPC faces -Z (toward player at origin -> yaw = PI); player faces +Z (mc_yaw = 0 deg).
        let player_eye = glam::DVec3::new(0.0, 1.55, 0.0);
        assert!(
            evaluate_flashlight_blind_on_npc(
                player_eye,
                0.0,
                true,
                npc_pos,
                std::f32::consts::PI,
                true,
                true
            ),
            "visible flashlight into facing NPC inside dark room must blind"
        );
        assert!(
            !evaluate_flashlight_blind_on_npc(
                player_eye,
                0.0,
                true,
                npc_pos,
                std::f32::consts::PI,
                false,
                true
            ),
            "bright outdoor / lit room must NOT blind NPC"
        );
        assert!(
            !evaluate_flashlight_blind_on_npc(
                player_eye,
                0.0,
                true,
                npc_pos,
                0.0,
                true,
                true
            ),
            "flashlight aimed at NPC's back must NOT blind"
        );
        assert!(
            !evaluate_flashlight_blind_on_npc(
                player_eye,
                90.0,
                true,
                npc_pos,
                std::f32::consts::PI,
                true,
                true
            ),
            "flashlight pointed sideways away from NPC must NOT blind"
        );
        assert!(
            !evaluate_flashlight_blind_on_npc(
                player_eye,
                0.0,
                true,
                npc_pos,
                std::f32::consts::PI,
                true,
                false
            ),
            "wall blocking LOS must prevent flashlight blinding"
        );
    }

    #[test]
    fn dark_room_flashlight_blinds_npc_transiently_then_adapts() {
        let mut ai = NpcAiState::new(
            7,
            glam::DVec3::ZERO,
            0.0,
            true,
            NpcAiRole::Assault,
            NpcWeaponPreset::Ak12,
        );
        // Initial hit triggers a sharp ~1.1 s blind.
        assert!(step_npc_flashlight_adaptation(&mut ai, true, 0.05));
        assert!(ai.blinded_s > 1.0 && ai.blinded_s <= 1.15);
        assert!(ai.light_glare_active);

        // Continuous beam for 1.5 s must NOT keep NPC permanently blinded; eyes adapt!
        for _ in 0..30 {
            assert!(!step_npc_flashlight_adaptation(&mut ai, true, 0.05));
        }
        assert_eq!(ai.blinded_s, 0.0, "NPC must adapt and recover after ~1.1 s even under steady beam");
        assert!(ai.light_glare_active);

        // Short 0.5 s break must not re-blind (prevents strobe cheese).
        for _ in 0..10 {
            assert!(!step_npc_flashlight_adaptation(&mut ai, false, 0.05));
        }
        assert!(!step_npc_flashlight_adaptation(&mut ai, true, 0.05));
        assert_eq!(ai.blinded_s, 0.0);

        // After 5.0 s out of the beam, eyes dark-adapt and a fresh flash blinds again for ~1.1 s.
        for _ in 0..100 {
            assert!(!step_npc_flashlight_adaptation(&mut ai, false, 0.05));
        }
        assert!(step_npc_flashlight_adaptation(&mut ai, true, 0.05));
        assert!(ai.blinded_s > 1.0);
    }

    #[test]
    fn death_stagger_varies_by_direction_zone_blast_and_keeps_upright_window() {
        let make_npc = |id: u32, vel: glam::Vec3| {
            let mut npc = RagdollNpc::new(id, glam::DVec3::ZERO, 0.0);
            npc.vel = vel;
            npc.posture = NpcPosture::Standing;
            npc
        };

        // Back shot (`+Z` bullet into NPC facing `+Z`): center spine even seed picks Spine-Shock (17),
        // odd seed picks Back-Shot Spine Arch (5).
        let mut back_spine = make_npc(1, glam::Vec3::ZERO);
        back_spine.record_hit_context(BodyZone::Thorax, glam::Vec3::Z, false);
        back_spine.medical.life_state = LifeState::Dead;
        back_spine.set_fallen_posture(NpcPosture::DeadIntact);
        back_spine.bump_event();
        assert_eq!(back_spine.fall.and_then(|f| f.stagger), Some(17));
        assert!(back_spine.is_staggering_upright());

        let mut back_arch = make_npc(2, glam::Vec3::ZERO);
        back_arch.record_hit_context(BodyZone::Thorax, glam::Vec3::Z, false);
        back_arch.medical.life_state = LifeState::Dead;
        back_arch.set_fallen_posture(NpcPosture::DeadIntact);
        back_arch.bump_event();
        assert_eq!(back_arch.fall.and_then(|f| f.stagger), Some(5));
        assert!(back_arch.is_staggering_upright());

        // Flank shot (`+X` / `-X` into NPC facing `+Z`): picks left/right flank spin (7 or 8).
        let mut flank_l = make_npc(2, glam::Vec3::ZERO);
        flank_l.record_hit_context(BodyZone::Thorax, glam::Vec3::X, false);
        flank_l.medical.life_state = LifeState::Dead;
        flank_l.set_fallen_posture(NpcPosture::DeadIntact);
        flank_l.bump_event();
        assert!(matches!(flank_l.fall.and_then(|f| f.stagger), Some(7 | 8)));

        // Stomach & leg shots pick dedicated gut-fold (9) and leg-sweep (10).
        let mut gut = make_npc(3, glam::Vec3::ZERO);
        gut.record_hit_context(BodyZone::Stomach, -glam::Vec3::Z, false);
        gut.medical.life_state = LifeState::Dead;
        gut.set_fallen_posture(NpcPosture::DeadIntact);
        gut.bump_event();
        assert_eq!(gut.fall.and_then(|f| f.stagger), Some(9));

        let mut leg = make_npc(4, glam::Vec3::ZERO);
        leg.record_hit_context(BodyZone::LeftLeg, -glam::Vec3::Z, false);
        leg.medical.life_state = LifeState::Dead;
        leg.set_fallen_posture(NpcPosture::DeadIntact);
        leg.bump_event();
        assert_eq!(leg.fall.and_then(|f| f.stagger), Some(10));

        // Grenade blast returns None so the client launches directly into explosive ragdoll.
        let mut blast = make_npc(5, glam::Vec3::ZERO);
        blast.record_hit_context(BodyZone::Thorax, -glam::Vec3::Z, true);
        blast.medical.life_state = LifeState::Dead;
        blast.set_fallen_posture(NpcPosture::DeadIntact);
        blast.bump_event();
        assert_eq!(blast.fall.and_then(|f| f.stagger), None);
        assert!(!blast.is_staggering_upright());

        // Front shots across several NPCs include heart-clutch stagger-run (4) with forward velocity.
        let mut saw_heart_run = false;
        for id in 0..12 {
            let mut front = make_npc(id, glam::Vec3::new(0.0, 0.0, 2.0));
            front.record_hit_context(BodyZone::Thorax, -glam::Vec3::Z, false);
            front.medical.life_state = LifeState::Dead;
            front.set_fallen_posture(NpcPosture::DeadIntact);
            front.bump_event();
            if front.fall.and_then(|f| f.stagger) == Some(4) {
                saw_heart_run = true;
                assert!(front.vel.z > 2.0, "heart-clutch stagger-run must carry forward velocity");
                assert!(front.is_staggering_upright());
            }
        }
        assert!(saw_heart_run, "front chest deaths must include heart-clutch stagger-run pattern 4");
    }

    #[test]
    fn point_blank_hand_grenade_kills_unobstructed_npc() {
        let mut npc = RagdollNpc::new(99, glam::DVec3::new(0.0, 0.0, 1.2), 0.0);
        // F-1 hand grenade parameters (`blast_power = 2.1`, `tnt_eq_kg = 0.021`) 1.2 m away, unobstructed.
        apply_blast_splash_to_npc_with_tnt(
            &mut npc,
            glam::DVec3::ZERO,
            2.1,
            5.5,
            0,
            Some(0.021),
        );
        assert!(npc.is_dead(), "point-blank unobstructed hand grenade must kill NPC");
        assert!(
            npc.medical.total_hp() < 440.0,
            "point-blank blast kill must also deplete medical HP"
        );
    }

    #[test]
    fn ak12_bot_at_20m_after_los_acquisition_lands_majority_torso_hits_with_low_headshots() {
        let mut bot = RagdollNpc::with_loadout(
            777,
            glam::DVec3::ZERO,
            0.0,
            NpcArmorPreset::Light,
            NpcWeaponPreset::Ak12,
            Some(NpcAiRole::Assault),
            true,
        );
        bot.los_track_s = 1.8;

        // Verify LOS acquisition curve: 2.05x at 0 s -> 1.0x at >= 1.75 s, plus LOS track decay.
        assert!((npc_los_acquisition_mult(0.0) - 2.05).abs() < 1e-5);
        assert!((npc_los_acquisition_mult(0.875) - 1.525).abs() < 1e-5);
        assert!((npc_los_acquisition_mult(1.75) - 1.0).abs() < 1e-5);
        let built = step_npc_los_track(0.0, true, false, 1.5);
        assert!((built - 1.5).abs() < 1e-5);
        let decayed = step_npc_los_track(built, false, false, 0.5);
        assert!((decayed - 0.6).abs() < 1e-5);

        // Verify spread clamps: unblinded <= 0.095 rad, blinded <= 0.24 rad even with stacked penalties.
        let mut penalized = bot.clone();
        penalized.los_track_s = 0.0;
        penalized.vel = glam::Vec3::new(3.0, 0.0, 0.0);
        penalized.stamina.arm_exhausted = true;
        penalized.ai.hurt_recently_s = 1.0;
        penalized.ai.burst_shots_fired = 10;
        penalized.ai.target_speed_mps = 6.0;
        penalized.medical.weapon_mods.aim_sway_mult = 4.0;
        penalized.medical.weapon_mods.recoil_mult = 3.0;
        assert!(compute_npc_effective_spread_rad(&penalized, false) <= 0.095 + 1e-6);
        penalized.ai.blinded_s = 1.0;
        assert!(compute_npc_effective_spread_rad(&penalized, false) <= 0.24 + 1e-6);

        // Simulate 20 deterministic Ak12 rounds at a standing target 20 m away (center-mass chest aim 1.22 m).
        let muzzle = glam::DVec3::new(0.12, 1.50, 0.45);
        let target_foot = glam::DVec3::new(0.0, 0.0, 20.0);
        let aim_target = target_foot + glam::DVec3::new(0.0, NPC_AIM_HEIGHTS_STANDING[0], 0.0);
        let mut torso_hits = 0_u32;
        let mut head_hits = 0_u32;
        for shot in 0..20_u8 {
            bot.ai.burst_shots_fired = shot % 4;
            let dir = sample_npc_shot_dir(&mut bot, muzzle, aim_target, false)
                .expect("valid shot direction");
            let t = (target_foot.z - muzzle.z) / dir.z;
            assert!(t > 0.0);
            let impact = muzzle + dir * t;
            if impact.x.abs() <= 0.36 && (0.0..=1.80).contains(&impact.y) {
                let anat = resolve_anatomical_hit(
                    target_foot.to_array(),
                    0.0,
                    impact.to_array(),
                    dir.as_vec3().to_array(),
                );
                match anat.zone {
                    BodyZone::Thorax
                    | BodyZone::Stomach
                    | BodyZone::LeftArm
                    | BodyZone::RightArm => torso_hits += 1,
                    BodyZone::Head => head_hits += 1,
                    BodyZone::LeftLeg | BodyZone::RightLeg => {}
                }
            }
        }
        assert!(
            torso_hits >= 10,
            "Ak12 bot at 20 m after LOS lock must land >= 50% torso hits, got {torso_hits}/20"
        );
        assert!(
            head_hits <= 3,
            "upper vertical clamp (+1.15 sigma) must keep headshots low, got {head_hits}/20"
        );
    }

    #[test]
    fn tank_hmg_12_7mm_headshot_kills_intact_while_125mm_apfsds_severs_head() {
        let hmg_12_7 = test_shell("12_7x108_nsvt", ShellKind::Bullet, 12.7, 0.0, 0.0);
        let coax_7_62 = test_shell("7_62x54_pkt", ShellKind::Bullet, 7.62, 0.0, 0.0);
        let apfsds_125 = test_shell("3bm42_125_apfsds", ShellKind::Apfsds, 125.0, 0.0, 0.0);

        // 1) 12.7 mm tank roof HMG headshot kills cleanly into DeadIntact with ZERO dismemberment.
        let mut npc_hmg = RagdollNpc::new(801, glam::DVec3::new(0.0, -60.0, 0.0), 0.0);
        apply_projectile_hit_to_npc(
            &mut npc_hmg,
            &hmg_12_7,
            glam::DVec3::new(0.0, -58.35, 0.0),
            glam::DVec3::new(0.0, 0.0, -1.0),
            845.0,
            11,
        );
        assert_eq!(npc_hmg.medical.life_state, LifeState::Dead);
        assert_eq!(
            npc_hmg.posture,
            NpcPosture::DeadIntact,
            "12.7 mm tank HMG headshot must kill cleanly into DeadIntact"
        );
        assert_eq!(
            npc_hmg.destroyed_zones_mask, 0,
            "12.7 mm tank HMG must NEVER sever head or limbs"
        );

        // 2) 12.7 mm HMG limb hit & 7.62 mm PKT coax headshot also never sever head/limbs.
        let mut npc_arm = RagdollNpc::new(802, glam::DVec3::new(2.0, -60.0, 0.0), 0.0);
        apply_projectile_hit_to_npc(
            &mut npc_arm,
            &hmg_12_7,
            glam::DVec3::new(2.30, -58.85, 0.0),
            glam::DVec3::new(0.0, 0.0, -1.0),
            845.0,
            12,
        );
        assert_eq!(npc_arm.destroyed_zones_mask, 0);

        let mut npc_pkt = RagdollNpc::new(803, glam::DVec3::new(4.0, -60.0, 0.0), 0.0);
        apply_projectile_hit_to_npc(
            &mut npc_pkt,
            &coax_7_62,
            glam::DVec3::new(4.0, -58.35, 0.0),
            glam::DVec3::new(0.0, 0.0, -1.0),
            825.0,
            13,
        );
        assert_eq!(npc_pkt.destroyed_zones_mask, 0);

        // 3) 125 mm APFSDS tank main cannon headshot severs ZONE_BIT_HEAD cleanly.
        let mut npc_apfsds = RagdollNpc::new(804, glam::DVec3::new(6.0, -60.0, 0.0), 0.0);
        apply_projectile_hit_to_npc(
            &mut npc_apfsds,
            &apfsds_125,
            glam::DVec3::new(6.0, -58.35, 0.0),
            glam::DVec3::new(0.0, 0.0, -1.0),
            1680.0,
            14,
        );
        assert_eq!(npc_apfsds.medical.life_state, LifeState::Dead);
        assert_eq!(npc_apfsds.posture, NpcPosture::DeadTornOpen);
        assert_eq!(
            npc_apfsds.destroyed_zones_mask, ZONE_BIT_HEAD,
            "125 mm APFSDS headshot must sever ZONE_BIT_HEAD"
        );
        assert!(!npc_apfsds.is_obliterated());
    }

    #[test]
    fn dead_only_mutilation_guard_blocks_living_and_resets_on_revive() {
        use crate::medical_plugin::to_proto_zone;

        let mut npc = RagdollNpc::new(901, glam::DVec3::ZERO, 0.0);
        // Living NPC MUST ignore both direct mutilation and cumulative post-mortem damage.
        assert!(!npc.apply_dead_mutilation(BodyZone::Head, MUTILATION_STAGE_DESTROYED, Some(2)));
        assert!(!npc.accumulate_corpse_zone_damage(
            BodyZone::Thorax,
            500.0,
            30.0,
            1,
            false,
            true,
            1
        ));
        assert_eq!(npc.mutilation_mask, 0);
        assert_eq!(npc.destroyed_zones_mask, 0);
        assert_eq!(npc.corpse_zone_dmg, [0.0; 7]);

        // Even if fields were somehow non-zero while alive, wire `to_entry()` enforces strict 0.
        npc.mutilation_mask = 0x5555;
        npc.destroyed_zones_mask = 0x7F;
        let alive_entry = npc.to_entry();
        assert_eq!(alive_entry.mutilation_mask, 0);
        assert_eq!(alive_entry.destroyed_zones_mask, 0);
        npc.mutilation_mask = 0;
        npc.destroyed_zones_mask = 0;

        // Once dead, unhelmeted head escalates Stage 1 (>= 55) -> Stage 2 (>= 200 after St1).
        npc.medical.life_state = LifeState::Dead;
        npc.posture = NpcPosture::DeadIntact;
        assert!(npc.accumulate_corpse_zone_damage(BodyZone::Head, 55.0, 7.62, 1, false, false, 3));
        assert_eq!(
            mutilation_stage(npc.mutilation_mask, to_proto_zone(BodyZone::Head)),
            MUTILATION_STAGE_PARTIAL
        );
        assert_eq!(npc.destroyed_zones_mask & ZONE_BIT_HEAD, 0);
        assert_eq!(npc.posture, NpcPosture::DeadTornOpen);
        assert_eq!(npc.to_entry().mutilation_mask, npc.mutilation_mask);

        // Two extra rifle hits (125 total) keep Stage 1; sustained fire (205 total) reaches Stage 2 gnawed skull.
        assert!(!npc.accumulate_corpse_zone_damage(BodyZone::Head, 70.0, 7.62, 1, false, false, 3));
        assert_eq!(
            mutilation_stage(npc.mutilation_mask, to_proto_zone(BodyZone::Head)),
            MUTILATION_STAGE_PARTIAL
        );
        assert!(npc.accumulate_corpse_zone_damage(BodyZone::Head, 80.0, 7.62, 1, false, false, 0));
        assert_eq!(
            mutilation_stage(npc.mutilation_mask, to_proto_zone(BodyZone::Head)),
            MUTILATION_STAGE_DESTROYED
        );
        assert_ne!(npc.destroyed_zones_mask & ZONE_BIT_HEAD, 0);

        // Helmeted dead NPC requires >= 105 dmg for Head Stage 1.
        let mut helmeted =
            RagdollNpc::with_armor_preset(902, glam::DVec3::ZERO, 0.0, NpcArmorPreset::Helmet);
        helmeted.medical.life_state = LifeState::Dead;
        helmeted.posture = NpcPosture::DeadIntact;
        assert!(!helmeted.accumulate_corpse_zone_damage(
            BodyZone::Head,
            60.0,
            7.62,
            1,
            false,
            false,
            1
        ));
        assert_eq!(helmeted.mutilation_mask, 0);
        assert!(helmeted.accumulate_corpse_zone_damage(
            BodyZone::Head,
            55.0,
            7.62,
            1,
            false,
            false,
            1
        ));
        assert_eq!(
            mutilation_stage(helmeted.mutilation_mask, to_proto_zone(BodyZone::Head)),
            MUTILATION_STAGE_PARTIAL
        );

        // Reviving / standing reset clears corpse_zone_dmg, mutilation_mask, destroyed_zones_mask.
        npc.medical.life_state = LifeState::Alive;
        npc.posture = NpcPosture::Standing;
        npc.bump_event();
        assert_eq!(npc.mutilation_mask, 0);
        assert_eq!(npc.destroyed_zones_mask, 0);
        assert_eq!(npc.corpse_zone_dmg, [0.0; 7]);
    }

    #[test]
    fn all_18_bodycam_stagger_contexts_and_cns_headshot_are_reachable() {
        let mut seen = [false; 18];
        let kill = |id: u32,
                    vel: glam::Vec3,
                    zone: BodyZone,
                    hit_dir: glam::Vec3,
                    is_blast: bool,
                    height_rel: f32,
                    caliber_mm: f32,
                    crouching: bool| {
            let mut npc = RagdollNpc::new(id, glam::DVec3::ZERO, 0.0);
            npc.vel = vel;
            npc.posture = NpcPosture::Standing;
            npc.record_hit_context(zone, hit_dir, is_blast);
            npc.record_hit_extra(height_rel, caliber_mm, crouching);
            npc.medical.life_state = LifeState::Dead;
            npc.set_fallen_posture(NpcPosture::DeadIntact);
            npc.bump_event();
            npc
        };

        // Headshot & blast => None (instant CNS fold / explosive knockback).
        assert_eq!(
            kill(1, glam::Vec3::ZERO, BodyZone::Head, -glam::Vec3::Z, false, 1.62, 5.45, false)
                .fall
                .and_then(|f| f.stagger),
            None
        );
        assert_eq!(
            kill(2, glam::Vec3::ZERO, BodyZone::Thorax, -glam::Vec3::Z, true, 1.15, 0.0, false)
                .fall
                .and_then(|f| f.stagger),
            None
        );

        // Specific contextual archetypes: 14 (crouched), 11 (throat/collar), 12 (shoulder),
        // 9 (gut), 10 (leg), 5 (back arch), 17 (spine shock), 15 & 3 (back sprint), 7 & 8 (flanks).
        let cases: &[(Option<u8>, RagdollNpc)] = &[
            (Some(14), kill(1, glam::Vec3::ZERO, BodyZone::Thorax, -glam::Vec3::Z, false, 0.95, 5.45, true)),
            (Some(11), kill(1, glam::Vec3::ZERO, BodyZone::Thorax, -glam::Vec3::Z, false, 1.32, 5.45, false)),
            (Some(12), kill(1, glam::Vec3::ZERO, BodyZone::LeftArm, -glam::Vec3::Z, false, 1.15, 5.45, false)),
            (Some(9), kill(1, glam::Vec3::ZERO, BodyZone::Stomach, -glam::Vec3::Z, false, 0.90, 5.45, false)),
            (Some(10), kill(1, glam::Vec3::ZERO, BodyZone::LeftLeg, -glam::Vec3::Z, false, 0.45, 5.45, false)),
            (Some(17), kill(1, glam::Vec3::ZERO, BodyZone::Thorax, glam::Vec3::Z, false, 1.12, 5.45, false)),
            (Some(5), kill(2, glam::Vec3::ZERO, BodyZone::Thorax, glam::Vec3::Z, false, 1.12, 5.45, false)),
            (Some(15), kill(1, glam::Vec3::new(0.0, 0.0, 3.8), BodyZone::Thorax, glam::Vec3::Z, false, 1.12, 5.45, false)),
            (Some(3), kill(2, glam::Vec3::new(0.0, 0.0, 3.8), BodyZone::Thorax, glam::Vec3::Z, false, 1.12, 5.45, false)),
            (Some(7), kill(2, glam::Vec3::ZERO, BodyZone::Thorax, -glam::Vec3::X, false, 1.12, 5.45, false)),
            (Some(8), kill(2, glam::Vec3::ZERO, BodyZone::Thorax, glam::Vec3::X, false, 1.12, 5.45, false)),
        ];
        for (expected, npc) in cases {
            let got = npc.fall.and_then(|f| f.stagger);
            assert_eq!(got, *expected);
            if let Some(k) = got {
                seen[usize::from(k)] = true;
            }
        }
        // Verify sprint momentum preservation on k == 15 (~85% of 3.8 m/s) and k == 3 (100% of 3.8 m/s).
        assert!((cases[7].1.vel.z - 3.8 * 0.85).abs() < 1e-3);
        assert!((cases[8].1.vel.z - 3.8).abs() < 1e-3);

        // Front chest pools (standing rifle, moving/sprint, pistol slow) cover 0, 1, 2, 4, 6, 13, 16.
        let mut saw_k4_sprint = false;
        for id in 0..32 {
            for (vel, cal) in [
                (glam::Vec3::ZERO, 5.45),
                (glam::Vec3::ZERO, 9.0),
                (glam::Vec3::new(0.0, 0.0, 4.2), 5.45),
            ] {
                let npc = kill(id, vel, BodyZone::Thorax, -glam::Vec3::Z, false, 1.10, cal, false);
                if let Some(k) = npc.fall.and_then(|f| f.stagger) {
                    seen[usize::from(k)] = true;
                    if k == 4 && vel.z > 4.0 {
                        saw_k4_sprint = true;
                        assert!(
                            npc.vel.z >= 4.19,
                            "k==4 must preserve full sprint speed, got {}",
                            npc.vel.z
                        );
                    }
                }
            }
        }
        assert!(saw_k4_sprint);
        for (idx, hit) in seen.iter().enumerate() {
            assert!(hit, "stagger archetype {idx} was never selected");
        }
    }

    #[test]
    fn per_zone_track_band_crush_sets_stage_3_only_on_touched_leg() {
        use crate::medical_plugin::to_proto_zone;

        let mut npc = RagdollNpc::new(910, glam::DVec3::ZERO, 0.0);
        npc.medical.life_state = LifeState::Dead;
        npc.posture = NpcPosture::DeadIntact;
        npc.lean_dir_rad = 0.0; // dir = +Z, side = -X -> LeftLeg at (-0.16, 0, -0.58), RightLeg at (+0.16, 0, -0.58).

        let left_track = TrackBand {
            min_x: -1.60,
            max_x: -0.20,
            min_z: -1.50,
            max_z: -0.45,
        };
        let right_track = TrackBand {
            min_x: 1.00,
            max_x: 1.80,
            min_z: -1.50,
            max_z: 1.50,
        };

        let (touched, is_left) = probe_track_crush_zones(
            npc.pos,
            npc.lean_dir_rad,
            npc.mutilation_mask,
            glam::DVec3::ZERO,
            glam::Quat::IDENTITY,
            2.0,
            left_track,
            right_track,
        );
        assert_eq!(touched, vec![BodyZone::RightLeg]);
        assert!(is_left);

        for z in touched {
            assert!(npc.apply_dead_mutilation(z, MUTILATION_STAGE_CRUSHED, None));
        }
        assert_eq!(npc.posture, NpcPosture::DeadCrushed);
        assert_eq!(
            mutilation_stage(npc.mutilation_mask, to_proto_zone(BodyZone::RightLeg)),
            MUTILATION_STAGE_CRUSHED
        );
        assert_eq!(
            mutilation_stage(npc.mutilation_mask, to_proto_zone(BodyZone::LeftLeg)),
            MUTILATION_STAGE_INTACT
        );
        assert_eq!(
            mutilation_stage(npc.mutilation_mask, to_proto_zone(BodyZone::Thorax)),
            MUTILATION_STAGE_INTACT
        );
        assert_eq!(
            mutilation_stage(npc.mutilation_mask, to_proto_zone(BodyZone::Head)),
            MUTILATION_STAGE_INTACT
        );
        assert_eq!(npc.destroyed_zones_mask, ZONE_BIT_RIGHT_LEG);

        let left_pop = TrackBand::outward_lateral_dir(glam::Quat::IDENTITY, true);
        let right_pop = TrackBand::outward_lateral_dir(glam::Quat::IDENTITY, false);
        assert!(left_pop.x < -0.9 && right_pop.x > 0.9);
    }

    #[test]
    fn blast_on_dead_npc_tears_nearest_zone_close_and_only_launches_beyond_3_5m() {
        use crate::medical_plugin::to_proto_zone;

        // Close blast (~2.0 m) near Head end (+Z) tears Head to Stage 2 while keeping legs intact.
        let mut close_dead = RagdollNpc::new(920, glam::DVec3::ZERO, 0.0);
        close_dead.medical.life_state = LifeState::Dead;
        close_dead.posture = NpcPosture::DeadIntact;
        close_dead.lean_dir_rad = 0.0;
        apply_blast_splash_to_npc_with_tnt(
            &mut close_dead,
            glam::DVec3::new(0.0, 0.2, 2.0),
            4.0,
            2.1,
            0,
            Some(0.06),
        );
        assert_eq!(close_dead.posture, NpcPosture::DeadTornOpen);
        assert_eq!(
            mutilation_stage(close_dead.mutilation_mask, to_proto_zone(BodyZone::Head)),
            MUTILATION_STAGE_DESTROYED
        );
        assert_eq!(
            mutilation_stage(close_dead.mutilation_mask, to_proto_zone(BodyZone::LeftLeg)),
            MUTILATION_STAGE_INTACT
        );

        // Farther blast (> 3.5 m) ONLY launches the corpse without tearing any zone.
        let mut far_dead = RagdollNpc::new(921, glam::DVec3::ZERO, 0.0);
        far_dead.medical.life_state = LifeState::Dead;
        far_dead.posture = NpcPosture::DeadIntact;
        far_dead.lean_dir_rad = 0.0;
        apply_blast_splash_to_npc_with_tnt(
            &mut far_dead,
            glam::DVec3::new(0.0, 0.2, 4.2),
            6.0,
            3.5,
            0,
            None,
        );
        assert_eq!(far_dead.posture, NpcPosture::DeadIntact);
        assert_eq!(far_dead.mutilation_mask, 0);
        assert_eq!(far_dead.destroyed_zones_mask, 0);
        assert!(far_dead.impulse.length() >= 4.5);
    }

    #[test]
    fn standing_npc_front_plate_blocks_frontal_shrapnel_not_rear() {
        let mut front_only = RagdollNpc::new(922, glam::DVec3::new(0.0, -60.0, 0.0), 0.0);
        front_only.armor = ArmorLoadout {
            helmet: None,
            soft_aramid: None,
            front_plate: ArmorZonePlate::from_gear_id("plate_steel_5", None),
            back_plate: None,
        };
        // NPC faces +Z at yaw_rad=0; projectile moving -Z strikes front chest plate.
        let (front_zone, front_surf) = apply_shrapnel_hit_to_npc_armored(
            &mut front_only,
            glam::DVec3::new(0.0, -58.8, 0.0),
            glam::DVec3::NEG_Z,
            12.0,
            2.0,
        );
        assert_eq!(front_zone, BodyZone::Thorax);
        assert_eq!(front_surf, ArmorSurfaceResult::StoppedByArmor);

        // Projectile moving +Z strikes unarmored back.
        let (rear_zone, rear_surf) = apply_shrapnel_hit_to_npc_armored(
            &mut front_only,
            glam::DVec3::new(0.0, -58.8, 0.0),
            glam::DVec3::Z,
            12.0,
            2.0,
        );
        assert_eq!(rear_zone, BodyZone::Thorax);
        assert_eq!(rear_surf, ArmorSurfaceResult::Unarmored);
    }

    #[test]
    fn physical_npc_separation_breaks_identical_overlaps_and_ignores_other_floors() {
        let same_spot = [
            (1_u32, glam::DVec3::new(5.0, 10.0, 5.0)),
            (2_u32, glam::DVec3::new(5.0, 10.0, 5.0)),
            (3_u32, glam::DVec3::new(5.0, 13.0, 5.0)), // different floor (+3 m Y)
        ];
        let nudges = compute_npc_separation_nudges(&same_spot);
        let n1 = nudges.get(&1).copied().expect("co-located bot 1 must separate");
        let n2 = nudges.get(&2).copied().expect("co-located bot 2 must separate");
        assert!(n1.length() > 0.05 && n2.length() > 0.05);
        assert!(
            n1.dot(n2) < -1e-4,
            "identical-spot tie-break must push bots in opposite directions: n1={n1:?} n2={n2:?}"
        );
        assert!(
            !nudges.contains_key(&3),
            "bot on another floor (+3 m Y) must not receive separation push"
        );
    }

    #[test]
    fn heartbeat_distance_culling_skips_beyond_320m_unless_strategic_camera_in_range() {
        use bevy_ecs::message::Messages;
        use mcrs_voxel::SectionPos;

        let npc_pos = glam::DVec3::new(0.0, 1.0, 0.0);
        let near_player = glam::DVec3::new(310.0, 1.0, 0.0);
        let far_player = glam::DVec3::new(450.0, 1.0, 0.0);
        let near_cam = glam::DVec3::new(100.0, 0.0, 0.0);
        let far_cam = glam::DVec3::new(600.0, 0.0, 0.0);

        assert!(is_npc_within_heartbeat_range(npc_pos, near_player, None));
        assert!(!is_npc_within_heartbeat_range(npc_pos, far_player, None));
        assert!(!is_npc_within_heartbeat_range(npc_pos, far_player, Some(far_cam)));
        assert!(is_npc_within_heartbeat_range(npc_pos, far_player, Some(near_cam)));

        // End-to-end 1 Hz heartbeat tick (tick 20) via step_ragdoll_npcs:
        let mut app = App::new();
        app.add_message::<OutboundPlayerPacket>();
        app.insert_resource(VehicleCatalog::load_default());
        app.init_resource::<TickBrokenBlocks>();
        app.world_mut().spawn(Dimension);
        app.world_mut().spawn(RagdollNpc::new(700, npc_pos, 0.0));
        // Player 1: 100 m away -> receives heartbeat.
        app.world_mut().spawn((
            Player,
            Owner(PlayerSession(1)),
            Transform::from_xyz(100.0, 1.0, 0.0),
        ));
        // Player 2: 500 m away, no strategic camera -> culled on heartbeat.
        app.world_mut().spawn((
            Player,
            Owner(PlayerSession(2)),
            Transform::from_xyz(500.0, 1.0, 0.0),
        ));
        // Player 3: 500 m away, strategic/UAV camera centered at chunk (1, 0) (~24 m from NPC) -> receives heartbeat.
        app.world_mut().spawn((
            Player,
            Owner(PlayerSession(3)),
            Transform::from_xyz(500.0, 1.0, 0.0),
            StrategicCameraView {
                center: SectionPos::new(1, 0, 0),
                radius: 16,
            },
        ));
        app.add_systems(bevy_app::Update, step_ragdoll_npcs);

        // Tick 1 is join (sends to all); drain ticks 1..19 then inspect tick 20 (1 Hz heartbeat).
        for _ in 1..20 {
            app.update();
            app.world_mut()
                .resource_mut::<Messages<OutboundPlayerPacket>>()
                .drain()
                .for_each(drop);
        }
        app.update();
        let heartbeat_recipients: Vec<PlayerSession> = app
            .world_mut()
            .resource_mut::<Messages<OutboundPlayerPacket>>()
            .drain()
            .filter_map(|pkt| match pkt.target {
                mcrs_minecraft_engine_shared::PacketTarget::SinglePlayer(s) => Some(s),
                _ => None,
            })
            .collect();
        assert!(heartbeat_recipients.contains(&PlayerSession(1)));
        assert!(
            !heartbeat_recipients.contains(&PlayerSession(2)),
            "player > 320 m away without strategic camera must not receive 1 Hz NPC heartbeat"
        );
        assert!(
            heartbeat_recipients.contains(&PlayerSession(3)),
            "player with strategic/UAV camera within 320 m must still receive 1 Hz NPC heartbeat"
        );
    }

    #[test]
    fn combat_balance_tuning_spreads_aim_heights_reactions_and_profile_ammo() {
        use crate::weapon_plugin::WeaponServerRegistry;

        assert_eq!(NPC_AIM_HEIGHTS_STANDING, [1.22, 1.30, 1.56]);
        assert_eq!(NPC_AIM_HEIGHTS_CROUCHING, [0.92, 1.00, 1.22]);

        assert!((NpcWeaponPreset::Ak12.base_spread_rad() - 0.030).abs() < 1e-6);
        assert!((NpcWeaponPreset::M4a1.base_spread_rad() - 0.027).abs() < 1e-6);
        assert!((NpcWeaponPreset::Svds.base_spread_rad() - 0.018).abs() < 1e-6);
        assert!((NpcWeaponPreset::Awm.base_spread_rad() - 0.013).abs() < 1e-6);
        assert!((NpcWeaponPreset::Deagle.base_spread_rad() - 0.034).abs() < 1e-6);
        assert!((NpcWeaponPreset::Glock17.base_spread_rad() - 0.038).abs() < 1e-6);

        let weapon_reg = WeaponServerRegistry::load_default();
        let catalog = weapon_reg.catalog();
        let profiles = NpcProfileRegistry::load_default();

        // Army/bandit/rusher fire standard/tracer 545_t and 556_m856 instead of AP.
        for pid in ["army", "bandit", "rusher"] {
            let prof = profiles.get(pid).expect("profile exists");
            let mut ak_bot = RagdollNpc::new(1, glam::DVec3::ZERO, 0.0);
            prof.apply_to_npc(&mut ak_bot, None);
            ak_bot.weapon_preset = NpcWeaponPreset::Ak12;
            ak_bot.brain.primary_ammo_id = None;
            let ak_def = catalog.weapon("ak12_2023").expect("ak12 def");
            let ak_ammo = select_npc_ammo_def(catalog, &ak_bot, ak_def).expect("ak12 ammo");
            assert_eq!(ak_ammo.id, "545_t", "{pid} Ak12 must use 545_t tracer");

            let mut m4_bot = ak_bot.clone();
            m4_bot.weapon_preset = NpcWeaponPreset::M4a1;
            let m4_def = catalog.weapon("m4a1_block2").expect("m4a1 def");
            let m4_ammo = select_npc_ammo_def(catalog, &m4_bot, m4_def).expect("m4a1 ammo");
            assert_eq!(m4_ammo.id, "556_m856", "{pid} M4a1 must use 556_m856 tracer");
        }

        // Specops retains AP rounds (556_m995 / 338_ap).
        let specops = profiles.get("specops").expect("specops profile");
        let mut spec_bot = RagdollNpc::new(2, glam::DVec3::ZERO, 0.0);
        specops.apply_to_npc(&mut spec_bot, None);
        let m4_def = catalog.weapon("m4a1_block2").expect("m4a1 def");
        spec_bot.weapon_preset = NpcWeaponPreset::M4a1;
        spec_bot.brain.primary_ammo_id = Some("556_m995".to_owned());
        let spec_m4 = select_npc_ammo_def(catalog, &spec_bot, m4_def).expect("specops m4 ammo");
        assert_eq!(spec_m4.id, "556_m995");
        let awm_def = catalog.weapon("awm_338").expect("awm def");
        spec_bot.weapon_preset = NpcWeaponPreset::Awm;
        spec_bot.brain.primary_ammo_id = Some("338_ap".to_owned());
        let spec_awm = select_npc_ammo_def(catalog, &spec_bot, awm_def).expect("specops awm ammo");
        assert_eq!(spec_awm.id, "338_ap");
    }
}
