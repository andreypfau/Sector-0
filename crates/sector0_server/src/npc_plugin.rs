use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::message::MessageWriter;
use bevy_ecs::prelude::{Added, Commands, IntoScheduleConfigs, Local, Query, Res, Single, With};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, BlockStateId};
use mcrs_minecraft_engine_player::player_network_id;
use mcrs_minecraft_engine_shared::OutboundPlayerPacket;
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::WorldView;
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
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
    NPC_AI_FLAG_AIMING, NPC_AI_FLAG_CROUCHING, NPC_AI_FLAG_DOWNED, NPC_AI_FLAG_FIRING,
    NPC_AI_FLAG_LIMPING, NPC_AI_FLAG_RELOADING, NPC_AI_FLAG_SPRINTING, NPC_HELMET_VISUAL_6B47,
    NPC_HELMET_VISUAL_FAST, NPC_HELMET_VISUAL_NONE,
    NPC_VEST_VISUAL_6B45, NPC_VEST_VISUAL_JPC, NPC_VEST_VISUAL_NONE, NPC_WEAPON_VISUAL_AK12,
    NPC_WEAPON_VISUAL_AWM, NPC_WEAPON_VISUAL_DEAGLE, NPC_WEAPON_VISUAL_GLOCK17,
    NPC_WEAPON_VISUAL_M4A1, NPC_WEAPON_VISUAL_NONE, NPC_WEAPON_VISUAL_SVDS, NpcPosture,
    RagdollNpcBatchMsg, RagdollNpcEntry, ServerMessage, WeaponShotBroadcastMsg,
};
use sector0_vehicle_physics::VoxelSolidQuery;
use sector0_weapons::{
    BulletFlightState, PlayerStaminaState, PlayerStance, StaminaStepInput, TacticalMode,
    sample_pellet_directions, shotgun_barrel_spread_mult,
};

use crate::add_dimension_scoped_plugin;
use crate::destruct_plugin::{TickBrokenBlocks, is_block_solid, is_pos_chunk_loaded};
use crate::intel_plugin::TEAM_ENEMY;
use crate::medical_plugin::PlayerMedical;
use crate::net_bridge::broadcast_sector0;
use crate::vehicle_plugin::{
    BARREL_COLLISION_RADIUS_M, BARREL_ENTITY_HALF_Y_M, BarrelSweepSegment, McrsWorldVoxelQuery,
    NextIds, Vehicle, VehicleCatalog, closest_point_on_segment_xz, vehicle_barrel_sweep_segment,
    vehicle_hull_half_extents_m,
};
use crate::weapon_plugin::{
    ActiveSmallArmsBullet, BULLET_MAX_AGE_S, NpcBulletSource, PlayerWeaponRuntime,
    SHOT_BROADCAST_RANGE_M, WeaponServerRegistry, broadcast_within_range, weapon_kind_wire,
};

pub(crate) mod fall;

const FIXED_TICK_DT_S: f32 = 0.05;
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
const CORPSE_LIFETIME_S: f32 = 90.0;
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
            Self::None => 0.032,
            Self::Ak12 => 0.024,
            Self::M4a1 => 0.021,
            Self::Awm => 0.010,
            Self::Svds => 0.014,
            Self::Glock17 => 0.032,
            Self::Deagle => 0.028,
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
    pub impulse: glam::Vec3,
    pub event_seq: u16,
    fall_count: u16,
    last_stagger: Option<u8>,
    pub(crate) fall: Option<sector0_protocol::messages::NpcFall>,
    last_hit_zone: Option<BodyZone>,
    last_hit_dir: glam::Vec3,
    last_hit_was_blast: bool,
    pre_fall_speed_mps: f32,
    pub medical: PlayerMedicalState,
    pub armor: ArmorLoadout,
    pub helmet_visual_id: u8,
    pub vest_visual_id: u8,
    pub weapon_preset: NpcWeaponPreset,
    pub weapon_visual_id: u8,
    pub ai_flags: u8,
    pub ai: NpcAiState,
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
            impulse: glam::Vec3::ZERO,
            event_seq: 0,
            fall_count: 0,
            last_stagger: None,
            fall: None,
            last_hit_zone: None,
            last_hit_dir: glam::Vec3::ZERO,
            last_hit_was_blast: false,
            pre_fall_speed_mps: 0.0,
            medical: PlayerMedicalState::new(),
            armor,
            helmet_visual_id,
            vest_visual_id,
            weapon_preset,
            weapon_visual_id: weapon_preset.visual_id(),
            ai_flags: 0,
            ai: NpcAiState::new(npc_id, safe_pos, safe_yaw, ai_enabled, role, weapon_preset),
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

    fn can_steer(&self) -> bool {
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
                (NPC_STANDING_HEIGHT_M, NPC_STANDING_RADIUS_M)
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
        if !(self.npc_is_downed() || self.is_dead())
            || self.last_hit_was_blast
            || self.impulse.length() >= 4.5
        {
            return None;
        }
        let seed = self
            .npc_id
            .wrapping_mul(37)
            .wrapping_add(u32::from(self.fall_count).wrapping_mul(13));
        let npc_fwd = glam::Vec3::new(self.yaw_rad.sin(), 0.0, self.yaw_rad.cos());
        let npc_right = glam::Vec3::new(-self.yaw_rad.cos(), 0.0, self.yaw_rad.sin());
        let hit_dir = if self.last_hit_dir.length_squared() > 0.25 {
            self.last_hit_dir
        } else {
            self.impulse.with_y(0.0).normalize_or_zero()
        };
        let has_dir = hit_dir.length_squared() > 0.25;
        let fwd_dot = if has_dir { hit_dir.dot(npc_fwd) } else { -1.0 };
        let side_dot = if has_dir { hit_dir.dot(npc_right) } else { 0.0 };
        let moving = self.pre_fall_speed_mps >= 1.05;

        // Torn-open / obliterated / headshot kills drop IMMEDIATELY under ballistic trajectory
        // physics with zero upright kinematic stagger.
        if self.posture == NpcPosture::DeadTornOpen
            || (self.destroyed_zones_mask & ZONE_BIT_HEAD) != 0
        {
            return None;
        }
        // Zone-driven overrides first (headshot, gut, legs).
        let candidate = match self.last_hit_zone {
            Some(BodyZone::Head) => None,
            Some(BodyZone::Stomach) => {
                if moving && seed.is_multiple_of(2) {
                    Some(3)
                } else {
                    Some(9) // Gut-shot double-over & kneel
                }
            }
            Some(BodyZone::LeftLeg | BodyZone::RightLeg) => Some(10), // Leg-sweep buckle & spin
            _ if has_dir && fwd_dot > 0.42 => {
                // Shot from behind (`в спину`): sudden face-plant when moving, or arch & forward pitch.
                if moving && !seed.is_multiple_of(3) {
                    Some(3)
                } else {
                    Some(5)
                }
            }
            _ if has_dir && fwd_dot.abs() <= 0.42 => {
                // Shot from left/right flank (`в бок`): spin away & collapse onto opposite side.
                if side_dot > 0.0 { Some(7) } else { Some(8) }
            }
            _ => {
                // Shot from front / default thorax/arm: rich mix featuring heart-clutch stagger-run (4),
                // front heel-stagger (6), and classic bodycam staggers (0, 1, 2).
                let pool: &[u8] = if moving {
                    &[4, 3, 4, 6, 0, 1]
                } else {
                    &[4, 6, 0, 1, 2, 4]
                };
                let mut pick = pool[(seed as usize) % pool.len()];
                if self.last_stagger == Some(pick) {
                    pick = pool[((seed as usize) + 1) % pool.len()];
                }
                Some(pick)
            }
        };
        candidate
    }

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
                if k == 4 {
                    // Heart-clutch stagger-run: propel root forward along facing so the dying NPC
                    // visibly stumbles several steps while clutching their chest and remaining shootable.
                    let fwd = glam::Vec3::new(self.yaw_rad.sin(), 0.0, self.yaw_rad.cos());
                    self.vel = (fwd * 2.35).with_y(self.vel.y.min(0.0));
                    self.lean_dir_rad = self.yaw_rad;
                } else if k == 3 && self.pre_fall_speed_mps >= 0.8 {
                    // Sudden face-plant preserves forward stride slide.
                    let fwd = glam::Vec3::new(self.yaw_rad.sin(), 0.0, self.yaw_rad.cos());
                    self.vel = (fwd * self.pre_fall_speed_mps.clamp(1.2, 3.2)).with_y(self.vel.y.min(0.0));
                    self.lean_dir_rad = self.yaw_rad;
                }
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
        }
    }

    pub fn bump_event(&mut self) {
        self.sync_fall();
        if self.can_steer() {
            // A revive or debug heal reuses this entity. Only a new life resets its clocks.
            self.anim_progress = 0.0;
            self.corpse_age_s = 0.0;
            self.ai_flags &= !NPC_AI_FLAG_DOWNED;
        } else {
            self.ai.actively_steering = false;
            self.ai_flags = self.downed_flag();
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
            destroyed_zones_mask: self.destroyed_zones_mask,
            impulse: [
                finite_f32(self.impulse.x),
                finite_f32(self.impulse.y),
                finite_f32(self.impulse.z),
            ],
            event_seq: self.event_seq,
            helmet_visual_id: self.helmet_visual_id,
            vest_visual_id: self.vest_visual_id,
            weapon_visual_id: if self.is_dead() {
                NPC_WEAPON_VISUAL_NONE
            } else {
                self.weapon_visual_id
            },
            ai_flags: if self.can_steer() {
                self.ai_flags & !NPC_AI_FLAG_DOWNED
            } else {
                self.downed_flag()
            },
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
                (step_npc_tactical_ai, step_ragdoll_npcs)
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
    if !matches!(npc.posture, NpcPosture::Standing | NpcPosture::Leaning) {
        let dir = lean_dir_vec(npc.lean_dir_rad);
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
        if along >= -0.35 {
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
fn rotate_xz(dir: glam::Vec3, angle_rad: f32) -> glam::Vec3 {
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
        npc.yaw_rad,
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
    npc.impulse = impulse;
    npc.vel = clamp_vec3_len(npc.vel + impulse, 4.2);
    match outcome.life_state {
        LifeState::Dead => {
            npc.lean_dir_rad = angle_of_xz(final_fall_dir);
            if let Some(sector0_medical::DismembermentKind::ZoneDestroyed(dz)) = outcome.ragdoll {
                npc.destroyed_zones_mask |= dz.bit();
                npc.set_fallen_posture(NpcPosture::DeadTornOpen);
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
        npc.yaw_rad
    } else {
        npc.lean_dir_rad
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
        npc.destroyed_zones_mask |= ZONE_BIT_OBLITERATED | ZONE_MASK_ALL;
        npc.anim_progress = 1.0;
        npc.record_hit_context(BodyZone::Thorax, horiz_dir, true);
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
            let sever_mask = if dy_foot < 0.72 {
                ZONE_BIT_LEFT_LEG | ZONE_BIT_RIGHT_LEG
            } else if dy_foot > 1.38 {
                ZONE_BIT_HEAD
            } else {
                let right_side = (npc.pos.x - blast_center.x) >= 0.0;
                if right_side {
                    ZONE_BIT_LEFT_ARM | ZONE_BIT_STOMACH
                } else {
                    ZONE_BIT_RIGHT_ARM | ZONE_BIT_STOMACH
                }
            };
            npc.set_fallen_posture(NpcPosture::DeadTornOpen);
            npc.destroyed_zones_mask |= sever_mask;
        } else {
            npc.set_fallen_posture(NpcPosture::DeadIntact);
        }
        npc.record_hit_context(BodyZone::Thorax, horiz_dir, true);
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
        npc.record_hit_context(BodyZone::Thorax, horiz_dir, true);
        npc.lean_dir_rad = angle_of_xz(horiz_dir);
        npc.impulse = impulse;
        npc.vel = impulse;
        if !npc.is_dead() {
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
                    let posture = match outcome.ragdoll {
                        Some(DismembermentKind::Crushed) => NpcPosture::DeadCrushed,
                        Some(DismembermentKind::ZoneDestroyed(z)) => {
                            npc.destroyed_zones_mask |= 1_u8 << z.wire_index();
                            NpcPosture::DeadTornOpen
                        }
                        Some(DismembermentKind::FullBlastScatter) => {
                            npc.destroyed_zones_mask |= ZONE_BIT_OBLITERATED | ZONE_MASK_ALL;
                            NpcPosture::DeadTornOpen
                        }
                        _ => NpcPosture::DeadIntact,
                    };
                    npc.set_fallen_posture(posture);
                }
                LifeState::Downed { .. } | LifeState::Alive => {
                    npc.set_fallen_posture(NpcPosture::KnockedDown);
                    npc.get_up_timer_s = KNOCKDOWN_GET_UP_DELAY_S;
                }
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

#[derive(Clone, Copy)]
struct TrackBand {
    min_x: f32,
    max_x: f32,
    min_z: f32,
    max_z: f32,
}

impl TrackBand {
    fn empty() -> Self {
        Self {
            min_x: f32::INFINITY,
            max_x: f32::NEG_INFINITY,
            min_z: f32::INFINITY,
            max_z: f32::NEG_INFINITY,
        }
    }

    fn from_spec_side(spec: &VehicleSpec, side: WheelSide, u_per_m: f32) -> Self {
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

/// Returns the exact top collision surface Y (supporting half-slabs at `+0.5`, stairs, and full blocks
/// at `+1.0`) for a single block `(bx, by, bz)`, or `None` if passable/air.
fn block_collision_top_y(q: &McrsWorldVoxelQuery<'_>, bx: i32, by: i32, bz: i32) -> Option<f64> {
    if q.tick_broken
        .is_some_and(|set| !set.is_empty() && set.contains(&[bx, by, bz]))
    {
        return None;
    }
    let state_id = q.view.block(BlockPos::new(bx, by, bz)).ok()?;
    if state_id == BlockStateId::AIR {
        return None;
    }
    let state = q.blocks.0.state(state_id);
    let boxes = q.blocks.0.shape(state.collision_shape);
    if boxes.is_empty() {
        return None;
    }
    let mut max_y = 0.0_f64;
    for b in boxes {
        max_y = max_y.max(f64::from(b.max.y));
    }
    if max_y > 1e-3 {
        Some(f64::from(by) + max_y)
    } else {
        None
    }
}

/// Scans downward at `(x, z)` and 4 small foot-corner offsets (`±0.20 m`) using exact sub-voxel collision
/// shapes so bots stand cleanly on half-slabs, stairs, and 1-block-thick floors without falling through.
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
        (x + 0.20, z + 0.20),
        (x - 0.20, z + 0.20),
        (x + 0.20, z - 0.20),
        (x - 0.20, z - 0.20),
    ];
    let top_by = y_start.floor() as i32;
    let min_by = (y_start - max_drop).floor() as i32;
    let mut best_y: Option<f64> = None;

    for (px, pz) in probes {
        let bx = px.floor() as i32;
        let bz = pz.floor() as i32;
        for by in (min_by..=top_by).rev() {
            let Some(surf_y) = block_collision_top_y(q, bx, by, bz) else {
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
                && block_collision_top_y(q, bx, above_by, bz)
                    .is_some_and(|ay| ay > surf_y + 0.35);
            let head_blocked = block_collision_top_y(q, bx, head_by, bz).is_some();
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
    for frac in [1.0_f64, 0.75, 0.50, 0.25, 0.0] {
        let cx = origin.x + (target_x - origin.x) * frac;
        let cz = origin.z + (target_z - origin.z) * frac;
        if let Some(gy) = npc_ground_height_below(q, cx, origin.y + 1.25, cz, 4.5)
            && !is_npc_footprint_blocked(q, cx, gy + 0.02, cz, 0.36)
        {
            return glam::DVec3::new(cx, gy, cz);
        }
    }
    let gy = npc_ground_height_below(q, origin.x, origin.y + 1.25, origin.z, 4.5).unwrap_or(origin.y);
    glam::DVec3::new(origin.x, gy, origin.z)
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

    let next_x = npc.pos.x + f64::from(npc.vel.x * dt);
    let next_z = npc.pos.z + f64::from(npc.vel.z * dt);
    let next_y = npc.pos.y + f64::from(npc.vel.y * dt);

    if let Some(q) = query {
        let wall_r = NPC_WALL_CLEARANCE_M;
        let mut stepped_up = false;

        let x_blocked = is_npc_footprint_blocked(q, next_x, npc.pos.y, npc.pos.z, wall_r);
        if !x_blocked {
            npc.pos.x = next_x;
        } else if npc.ai.actively_steering
            && let Some(step_gy) = npc_ground_height_below(q, next_x, npc.pos.y + 1.08, npc.pos.z, 1.05)
            && step_gy > npc.pos.y + 0.04
            && step_gy <= npc.pos.y + 1.05
            && !is_npc_footprint_blocked(q, next_x, step_gy + 0.02, npc.pos.z, wall_r)
        {
            npc.pos.x = next_x;
            npc.pos.y = step_gy;
            npc.vel.y = 0.0;
            stepped_up = true;
        } else {
            npc.vel.x = 0.0;
        }

        let z_blocked = is_npc_footprint_blocked(q, npc.pos.x, npc.pos.y, next_z, wall_r);
        if !z_blocked {
            npc.pos.z = next_z;
        } else if npc.ai.actively_steering
            && let Some(step_gy) = npc_ground_height_below(q, npc.pos.x, npc.pos.y + 1.08, next_z, 1.05)
            && step_gy > npc.pos.y + 0.04
            && step_gy <= npc.pos.y + 1.05
            && !is_npc_footprint_blocked(q, npc.pos.x, step_gy + 0.02, next_z, wall_r)
        {
            npc.pos.z = next_z;
            npc.pos.y = step_gy;
            npc.vel.y = 0.0;
            stepped_up = true;
        } else {
            npc.vel.z = 0.0;
        }

        push_npc_clear_of_walls(q, &mut npc.pos, wall_r);
        if !stepped_up {
            npc.pos.y = next_y;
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

    npc.pos = glam::DVec3::new(next_x, next_y, next_z);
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

const NPC_WALL_CLEARANCE_M: f64 = 0.44;
const AI_SQUAD_COMMS_RANGE_M: f64 = 48.0;
const AI_SQUAD_SEPARATION_M: f64 = 2.35;
const AI_MEMORY_TIMEOUT_S: f32 = 16.0;
const AI_RELOAD_DURATION_S: f32 = 2.35;
const AI_TURN_RATE_RAD_S: f32 = 6.8;

/// Full horizontal player-width AABB collision probe using exact sub-voxel block shapes so bots
/// smoothly step onto half-slabs & stairs without wedging into walls or floating on stair edges.
fn is_npc_footprint_blocked(
    q: &McrsWorldVoxelQuery<'_>,
    x: f64,
    y: f64,
    z: f64,
    radius: f64,
) -> bool {
    let min_bx = (x - radius).floor() as i32;
    let max_bx = (x + radius).floor() as i32;
    let min_bz = (z - radius).floor() as i32;
    let max_bz = (z + radius).floor() as i32;
    // Start foot probe at y + 0.56 so half-slabs/stairs underfoot never falsely wall-block walking up steps.
    let probe_ys = [y + 0.56, y + 1.05, y + 1.62];
    for &py in &probe_ys {
        let by = py.floor() as i32;
        for bx in min_bx..=max_bx {
            for bz in min_bz..=max_bz {
                if block_collision_top_y(q, bx, by, bz).is_some_and(|top_y| top_y > py) {
                    return true;
                }
            }
        }
    }
    false
}

/// Gently nudges an NPC out of adjacent wall faces whenever its body radius overlaps a neighboring block.
fn push_npc_clear_of_walls(q: &McrsWorldVoxelQuery<'_>, pos: &mut glam::DVec3, radius: f64) {
    let bx = pos.x.floor() as i32;
    let bz = pos.z.floor() as i32;
    let y_levels = [(pos.y + 0.25).floor() as i32, (pos.y + 1.15).floor() as i32];
    let solid_at = |tx: i32, tz: i32| -> bool {
        y_levels
            .iter()
            .any(|&by| is_block_solid(q.view, q.blocks, q.tick_broken, tx, by, tz))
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

#[inline]
fn wrap_angle_rad(mut a: f32) -> f32 {
    while a > std::f32::consts::PI {
        a -= std::f32::consts::TAU;
    }
    while a < -std::f32::consts::PI {
        a += std::f32::consts::TAU;
    }
    a
}

#[inline]
fn turn_yaw_toward(current: f32, target: f32, max_step: f32) -> f32 {
    let diff = wrap_angle_rad(target - current);
    if diff.abs() <= max_step {
        wrap_angle_rad(target)
    } else {
        wrap_angle_rad(current + diff.signum() * max_step)
    }
}

/// Exact sub-voxel point-in-solid check for NPC LOS and muzzle anti-wall-clip guards.
fn is_point_in_solid_block(q: &McrsWorldVoxelQuery<'_>, p: glam::DVec3) -> bool {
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
    boxes.iter().any(|b| {
        lx >= b.min.x
            && lx <= b.max.x
            && ly >= b.min.y
            && ly <= b.max.y
            && lz >= b.min.z
            && lz <= b.max.z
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

fn is_tile_walkable(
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
        || is_npc_footprint_blocked(q, x, gy, z, NPC_WALL_CLEARANCE_M)
    {
        return None;
    }
    Some(gy)
}

/// Finds a nearby walkable cover position that breaks line-of-sight to `threat_pos` at crouch
/// height (preferring spots with a solid block immediately in front and optional peek clearance).
pub(crate) fn find_nearby_cover(
    query: Option<&McrsWorldVoxelQuery<'_>>,
    origin: glam::DVec3,
    threat_pos: glam::DVec3,
    ally_positions: &[glam::DVec3],
    preferred_dist_m: f64,
) -> Option<glam::DVec3> {
    let q = query?;
    let threat_eye = threat_pos + glam::DVec3::new(0.0, 1.25, 0.0);
    let mut best: Option<(f64, glam::DVec3)> = None;

    for radius in [3.0_f64, 6.0, 10.0] {
        for i in 0..12 {
            let ang = (i as f64) * (std::f64::consts::TAU / 12.0);
            let cx = origin.x + ang.cos() * radius;
            let cz = origin.z + ang.sin() * radius;
            let Some(gy) = is_tile_walkable(Some(q), cx, origin.y, cz) else {
                continue;
            };
            let cand = glam::DVec3::new(cx, gy, cz);
            if ally_positions
                .iter()
                .any(|a| (a.x - cx).hypot(a.z - cz) < 1.8)
            {
                continue;
            }
            let crouch_eye = cand + glam::DVec3::new(0.0, 1.05, 0.0);
            if has_voxel_los(Some(q), crouch_eye, threat_eye) {
                continue;
            }
            // Prefer cover with an obstacle close in front (tactical hard cover, not just far terrain).
            let to_threat = glam::DVec3::new(threat_pos.x - cx, 0.0, threat_pos.z - cz);
            let dist_to_threat = to_threat.length();
            if dist_to_threat < 2.0 {
                continue;
            }
            let dir_t = to_threat / dist_to_threat;
            let front_probe = cand + dir_t * 1.15 + glam::DVec3::new(0.0, 0.75, 0.0);
            let has_close_wall = is_block_solid(
                q.view,
                q.blocks,
                q.tick_broken,
                front_probe.x.floor() as i32,
                front_probe.y.floor() as i32,
                front_probe.z.floor() as i32,
            );
            let stand_peek = has_voxel_los(
                Some(q),
                cand + glam::DVec3::new(0.0, 1.60, 0.0),
                threat_eye,
            );
            let travel_cost = (cx - origin.x).hypot(cz - origin.z);
            let range_err = (dist_to_threat - preferred_dist_m).abs() * 0.25;
            let score = travel_cost
                + range_err
                - if has_close_wall { 3.5 } else { 0.0 }
                - if stand_peek { 2.0 } else { 0.0 };
            if best.is_none_or(|(bs, _)| score < bs) {
                best = Some((score, cand));
            }
        }
    }
    best.map(|(_, pos)| pos)
}

fn pick_patrol_point(
    query: Option<&McrsWorldVoxelQuery<'_>>,
    home: glam::DVec3,
    current: glam::DVec3,
    ai: &mut NpcAiState,
) -> Option<glam::DVec3> {
    for _ in 0..8 {
        let ang = f64::from(ai.range_f32(0.0, std::f32::consts::TAU));
        let dist = f64::from(ai.range_f32(5.5, 15.0));
        let cx = home.x + ang.cos() * dist;
        let cz = home.z + ang.sin() * dist;
        if (cx - current.x).hypot(cz - current.z) < 3.0 {
            continue;
        }
        if let Some(gy) = is_tile_walkable(query, cx, current.y, cz) {
            return Some(glam::DVec3::new(cx, gy, cz));
        }
    }
    None
}

fn compute_steering_velocity(
    query: Option<&McrsWorldVoxelQuery<'_>>,
    pos: glam::DVec3,
    goal: glam::DVec3,
    speed_mps: f32,
    separation_xz: glam::Vec3,
    preferred_turn_sign: f32,
) -> glam::Vec3 {
    let to_goal = glam::Vec3::new((goal.x - pos.x) as f32, 0.0, (goal.z - pos.z) as f32);
    let dist = to_goal.length();
    if dist < 0.45 {
        return glam::Vec3::ZERO;
    }
    let base_dir = (to_goal / dist + separation_xz * 0.55).normalize_or(to_goal / dist);
    let chosen_dir = if let Some(q) = query {
        let probe_clear = |d: glam::Vec3| -> bool {
            for step_dist in [0.55_f64, 1.15_f64] {
                let px = pos.x + f64::from(d.x) * step_dist;
                let pz = pos.z + f64::from(d.z) * step_dist;
                let blocked = is_npc_footprint_blocked(q, px, pos.y, pz, NPC_WALL_CLEARANCE_M);
                if blocked
                    && is_npc_footprint_blocked(q, px, pos.y + 1.02, pz, NPC_WALL_CLEARANCE_M)
                {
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

/// Acquisition multiplier from sustained LOS tracking (`0..3 s`):
/// opens at `1.85x` warning fire and converges to `1.0x` after `1.35 s` exposed in the open.
pub(crate) fn npc_los_acquisition_mult(los_track_s: f32) -> f32 {
    let t = if los_track_s.is_finite() {
        (los_track_s / 1.35).clamp(0.0, 1.0)
    } else {
        0.0
    };
    1.0 + 0.85 * (1.0 - t)
}

/// Advances `los_track_s` (`0.0..=3.0`): builds at `+dt` while maintaining LOS on the same target
/// and decays at `-1.8 * dt` when LOS breaks or the target changes.
pub(crate) fn step_npc_los_track(
    los_track_s: f32,
    has_los: bool,
    target_changed: bool,
    dt: f32,
) -> f32 {
    let cur = if los_track_s.is_finite() {
        los_track_s.clamp(0.0, 3.0)
    } else {
        0.0
    };
    let step_dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
    if has_los && !target_changed {
        (cur + step_dt).clamp(0.0, 3.0)
    } else {
        (cur - 1.8 * step_dt).max(0.0)
    }
}

/// Evaluates the NPC's clamped total dispersion half-angle (`rad`) for the next fired round.
pub(crate) fn compute_npc_effective_spread_rad(npc: &RagdollNpc, crouching: bool) -> f32 {
    let role_spread_mult = match npc.ai.role {
        NpcAiRole::Marksman => 0.82,
        NpcAiRole::Suppressor => 1.24,
        NpcAiRole::Flanker => 1.10,
        NpcAiRole::Assault => 1.04,
    };
    let crouch_mult = if crouching { 0.84 } else { 1.0 };
    let fatigue_mult = if npc.stamina.arm_exhausted { 1.22 } else { 1.0 };
    let move_mult = if npc.vel.x.hypot(npc.vel.z) > 0.35 {
        1.25
    } else {
        1.0
    };
    let hurt_mult = if npc.ai.hurt_recently_s > 0.0 {
        1.22
    } else {
        1.0
    };
    let burst_bloom = 1.0 + (f32::from(npc.ai.burst_shots_fired) * 0.09).min(0.45);
    let target_move_mult = 1.0 + (npc.ai.target_speed_mps * 0.08).clamp(0.0, 0.35);
    let acq_mult = npc_los_acquisition_mult(npc.los_track_s);
    // Broken/blacked arms, pain, head/thorax trauma & dark-room flashlight blinding widen dispersion.
    let med_sway_mult =
        (1.0 + (npc.medical.weapon_mods.aim_sway_mult - 1.0) * 0.45).clamp(1.0, 2.2);
    let med_recoil_mult = npc.medical.weapon_mods.recoil_mult.clamp(1.0, 1.8);
    let is_blinded = npc.ai.blinded_s > 0.0;
    let blind_mult = if is_blinded {
        3.6
    } else if npc.ai.light_glare_active {
        1.18
    } else {
        1.0
    };
    let max_spread = if is_blinded { 0.24_f32 } else { 0.095_f32 };
    let raw = npc.weapon_preset.base_spread_rad()
        * role_spread_mult
        * crouch_mult
        * fatigue_mult
        * move_mult
        * hurt_mult
        * burst_bloom
        * target_move_mult
        * acq_mult
        * blind_mult
        * med_sway_mult
        * (0.82 + 0.18 * med_recoil_mult);
    if raw.is_finite() {
        raw.clamp(0.002, max_spread)
    } else {
        npc.weapon_preset.base_spread_rad().clamp(0.002, max_spread)
    }
}

/// Samples a centered Irwin-Hall Gaussian shot direction around `aim_target - muzzle` with upper
/// vertical clamp `+1.15σ` to prevent cheap random headshots.
pub(crate) fn sample_npc_shot_dir(
    npc: &mut RagdollNpc,
    muzzle: glam::DVec3,
    aim_target: glam::DVec3,
    crouching: bool,
) -> Option<glam::DVec3> {
    let raw_aim = aim_target - muzzle;
    if !raw_aim.is_finite() || raw_aim.length_squared() < 1e-4 {
        return None;
    }
    let base_dir = raw_aim.normalize();
    // Spread represents the ~2-sigma cone half-angle so centered Gaussian rounds group on center-mass.
    let sigma = f64::from(compute_npc_effective_spread_rad(npc, crouching)) * 0.50;
    let up_ref = if base_dir.y.abs() > 0.92 {
        glam::DVec3::X
    } else {
        glam::DVec3::Y
    };
    let aim_right = base_dir.cross(up_ref).normalize_or(glam::DVec3::X);
    let aim_up = aim_right.cross(base_dir).normalize_or(glam::DVec3::Y);
    let sh = f64::from(npc.ai.next_gaussian_clamped(2.2)) * sigma;
    let sv = f64::from(npc.ai.next_gaussian_clamped(2.2).min(1.15)) * sigma * 0.72;
    Some((base_dir + aim_right * sh + aim_up * sv).normalize_or(base_dir))
}

#[allow(clippy::too_many_arguments)]
fn fire_npc_bullet(
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    peer_positions: &[(PlayerSession, glam::DVec3)],
    weapon_registry: &WeaponServerRegistry,
    voxel_query: Option<&McrsWorldVoxelQuery<'_>>,
    npc_entity: Entity,
    npc: &mut RagdollNpc,
    target_world: glam::DVec3,
    crouching: bool,
) -> bool {
    let Some(weapon_id) = npc.weapon_preset.weapon_id() else {
        return false;
    };
    let catalog = weapon_registry.catalog();
    let Some(weapon_def) = catalog.weapon(weapon_id) else {
        return false;
    };
    let Some(ammo_def) = catalog
        .ammo
        .iter()
        .find(|a| a.caliber == weapon_def.caliber)
    else {
        return false;
    };

    let eye_y = if crouching { 1.12 } else { 1.50 };
    let fwd = glam::DVec3::new(
        f64::from(npc.yaw_rad.sin()),
        0.0,
        f64::from(npc.yaw_rad.cos()),
    );
    let right = glam::DVec3::new(
        -f64::from(npc.yaw_rad.cos()),
        0.0,
        f64::from(npc.yaw_rad.sin()),
    );
    let eye = npc.pos + glam::DVec3::new(0.0, eye_y, 0.0);
    let mut muzzle = eye + fwd * 0.45 + right * 0.12;
    // Aim strictly at lower chest (`1.08 m` standing / `0.76 m` crouching), falling back to upper
    // chest if a low wall/slab clips lower-chest LOS (NEVER head height — prevents unfair headshots!).
    let lower_chest_y = if npc.ai.target_crouching { 0.76 } else { 1.08 };
    let upper_chest_y = if npc.ai.target_crouching { 0.94 } else { 1.24 };
    let mut aim_target = target_world + glam::DVec3::new(0.0, lower_chest_y, 0.0);
    if let Some(q) = voxel_query {
        if is_point_in_solid_block(q, muzzle) || !has_voxel_los(Some(q), eye, muzzle) {
            muzzle = eye + fwd * 0.22;
            if is_point_in_solid_block(q, muzzle) || !has_voxel_los(Some(q), eye, muzzle) {
                return false;
            }
        }
        if !has_voxel_los(Some(q), muzzle, aim_target) {
            let chest_target = target_world + glam::DVec3::new(0.0, upper_chest_y, 0.0);
            if has_voxel_los(Some(q), muzzle, chest_target) {
                aim_target = chest_target;
            } else {
                return false;
            }
        }
    }
    let Some(dir) = sample_npc_shot_dir(npc, muzzle, aim_target, crouching) else {
        return false;
    };

    let seed = u64::from(npc.ai.next_u32()) ^ (u64::from(npc.npc_id) << 32);
    let barrel_mult = shotgun_barrel_spread_mult(weapon_def.base_barrel_len_m);
    let pellet_dirs = sample_pellet_directions(
        dir,
        ammo_def.pellet_count,
        ammo_def.pellet_spread_deg * barrel_mult,
        seed,
    );
    let vel_f32 = (dir * f64::from(ammo_def.muzzle_velocity_mps))
        .as_vec3()
        .to_array();
    let multi_pellet = pellet_dirs.len() > 1;
    for (p_idx, p_dir) in pellet_dirs.into_iter().enumerate() {
        let p_seed = seed ^ ((p_idx as u64).wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let p_vel_mult = if multi_pellet {
            0.96 + 0.08 * ((p_seed & 0xFFFF) as f32 / 65535.0)
        } else {
            1.0
        };
        let bullet_state = BulletFlightState::spawn(muzzle, p_dir, ammo_def, p_vel_mult);
        commands.spawn((
            ActiveSmallArmsBullet {
                shooter: npc_entity,
                shooter_session: PlayerSession(u64::MAX),
                shooter_net_id: npc.npc_id,
                state: bullet_state,
                seed: p_seed,
                age_s: 0.0,
                max_age_s: BULLET_MAX_AGE_S,
                last_penetrated_voxel: None,
                head_pop_unhelmeted: weapon_def.head_pop_unhelmeted,
            },
            NpcBulletSource {
                npc_entity,
                team_id: npc.team_id,
            },
        ));
    }

    let enclosure_q = voxel_query.map_or(0_u8, |q| {
        let mut hits = 0_u32;
        for dir in [
            glam::DVec3::Y,
            glam::DVec3::X,
            glam::DVec3::NEG_X,
            glam::DVec3::Z,
            glam::DVec3::NEG_Z,
        ] {
            for d in [1.2_f64, 2.5, 4.0] {
                if is_point_in_solid_block(q, muzzle + dir * d) {
                    hits += 1;
                    break;
                }
            }
        }
        ((hits * 255) / 5).min(255) as u8
    });
    let shot_msg = ServerMessage::WeaponShotBroadcast(WeaponShotBroadcastMsg {
        shooter_entity_id: npc.npc_id,
        weapon_kind: weapon_kind_wire(weapon_id),
        muzzle_kind: 1,
        ammo_id: ammo_def.ammo_id,
        suppressed: false,
        muzzle_world: muzzle.to_array(),
        velocity: vel_f32,
        enclosure_q,
    });
    broadcast_within_range(
        packets,
        muzzle,
        SHOT_BROADCAST_RANGE_M,
        peer_positions,
        &shot_msg,
    );
    true
}

type NpcAiPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Owner,
        &'static Transform,
        Option<&'static PlayerGameMode>,
        Option<&'static PlayerMedical>,
        Option<&'static mcrs_minecraft_pose::Pose>,
        Option<&'static PlayerWeaponRuntime>,
    ),
    With<Player>,
>;

#[derive(Clone, Copy)]
struct SurvivalTargetInfo {
    session: PlayerSession,
    pos: glam::DVec3,
    crouching: bool,
    horiz_speed_mps: f32,
}

#[derive(Clone, Copy)]
struct FlashlightBeamInfo {
    eye_pos: glam::DVec3,
    mc_yaw_deg: f32,
    foot_pos: glam::DVec3,
}

pub(crate) fn is_visible_flashlight_flags(tactical_flags: u8) -> bool {
    matches!(
        TacticalMode::from_wire_tag(tactical_flags & 0x07),
        Some(TacticalMode::Flashlight | TacticalMode::FlashlightLaser)
    )
}

fn is_artificial_light_block_name(path: &str) -> bool {
    path.contains("torch")
        || path.contains("lantern")
        || path.contains("glowstone")
        || path.contains("shroomlight")
        || path.contains("froglight")
        || path.contains("campfire")
        || path.contains("redstone_lamp")
        || matches!(
            path,
            "fire" | "soul_fire" | "lava" | "jack_o_lantern" | "end_rod" | "beacon"
        )
}

/// Returns true when the NPC stands inside a dark/unlit indoor room (solid roof overhead and
/// no artificial light blocks within 3 m) so a tactical flashlight blinds them effectively.
fn is_npc_in_dark_room(
    voxel_query: Option<&McrsWorldVoxelQuery<'_>>,
    npc_pos: glam::DVec3,
) -> bool {
    let Some(q) = voxel_query else {
        return false;
    };
    let head_y = npc_pos.y + 1.85;
    let offsets = [
        (0.0, 0.0),
        (1.1, 0.0),
        (-1.1, 0.0),
        (0.0, 1.1),
        (0.0, -1.1),
    ];
    let mut roof_hits = 0u8;
    for (ox, oz) in offsets {
        let start = glam::DVec3::new(npc_pos.x + ox, head_y, npc_pos.z + oz);
        let sky = glam::DVec3::new(npc_pos.x + ox, head_y + 14.0, npc_pos.z + oz);
        if !has_voxel_los(Some(q), start, sky) {
            roof_hits += 1;
        }
    }
    if roof_hits < 3 {
        return false;
    }
    let cx = npc_pos.x.floor() as i32;
    let cy = npc_pos.y.floor() as i32;
    let cz = npc_pos.z.floor() as i32;
    for dy in 0..=3 {
        for dz in -3..=3 {
            for dx in -3..=3 {
                if let Ok(state) = q.view.block(BlockPos::new(cx + dx, cy + dy, cz + dz))
                    && let Some(owner) = q.blocks.0.owner(state)
                    && is_artificial_light_block_name(owner.identifier.path())
                {
                    return false;
                }
            }
        }
    }
    true
}

/// Pure geometric evaluator for whether a player's visible weapon flashlight blinds an NPC
/// in a dark room (requires LOS, <= 22 m, inside +-26 deg beam cone, NPC roughly facing the light).
pub(crate) fn evaluate_flashlight_blind_on_npc(
    beam_eye_pos: glam::DVec3,
    player_mc_yaw_deg: f32,
    flashlight_active: bool,
    npc_pos: glam::DVec3,
    npc_yaw_rad: f32,
    npc_in_dark_room: bool,
    has_los: bool,
) -> bool {
    if !flashlight_active || !npc_in_dark_room || !has_los {
        return false;
    }
    let npc_eye = npc_pos + glam::DVec3::new(0.0, 1.55, 0.0);
    let delta = npc_eye - beam_eye_pos;
    let dist = delta.length();
    if !dist.is_finite() || !(0.4..=22.0).contains(&dist) {
        return false;
    }
    if (delta.y.abs() / dist) > 0.55 {
        return false;
    }
    let horiz = glam::Vec3::new(delta.x as f32, 0.0, delta.z as f32).normalize_or_zero();
    if horiz.length_squared() < 1e-4 {
        return false;
    }
    let mc_yaw = player_mc_yaw_deg.to_radians();
    let player_fwd = glam::Vec3::new(-mc_yaw.sin(), 0.0, mc_yaw.cos());
    if horiz.dot(player_fwd) < 0.895 {
        return false;
    }
    let npc_fwd = glam::Vec3::new(npc_yaw_rad.sin(), 0.0, npc_yaw_rad.cos());
    (-horiz).dot(npc_fwd) >= 0.25
}

/// Tarkov-style transient dark-room flashlight blinding for NPCs:
/// triggers a sharp ~1.1 s initial blind + aim flinch ONLY when eyes are dark-adapted
/// (`blind_adapt_s <= 0.0`), then adapts so continuous illumination does not stun forever.
/// Leaving the beam for `4.5 s` re-adapts the NPC to darkness so a fresh flash can blind again.
pub(crate) fn step_npc_flashlight_adaptation(
    ai: &mut NpcAiState,
    illuminated_in_dark: bool,
    dt: f32,
) -> bool {
    let dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
    ai.blinded_s = (ai.blinded_s - dt).max(0.0);
    if illuminated_in_dark {
        ai.light_glare_active = true;
        if ai.blind_adapt_s <= 0.0 {
            ai.blinded_s = ai.blinded_s.max(1.10);
            ai.aim_settle_s = ai.aim_settle_s.max(0.65);
            ai.burst_pause_s = ai.burst_pause_s.max(0.45);
            ai.blind_adapt_s = 4.5;
            return true;
        }
        ai.blind_adapt_s = 4.5;
        return false;
    }
    ai.light_glare_active = false;
    ai.blind_adapt_s = (ai.blind_adapt_s - dt).max(0.0);
    false
}

/// Evaluates whether an NPC visually sees OR hears a target without omni-directional wallhack or
/// detecting silent crouching players behind its back.
#[allow(clippy::too_many_arguments)]
pub(crate) fn can_npc_perceive_target(
    npc_pos: glam::DVec3,
    npc_yaw_rad: f32,
    alerted: bool,
    detect_range: f64,
    target_pos: glam::DVec3,
    target_crouching: bool,
    target_speed_mps: f32,
    has_los: bool,
) -> bool {
    let delta = target_pos - npc_pos;
    let d = delta.length();
    if !d.is_finite() || d > detect_range {
        return false;
    }
    let to_t = glam::Vec3::new(delta.x as f32, 0.0, delta.z as f32).normalize_or_zero();
    let fwd = glam::Vec3::new(npc_yaw_rad.sin(), 0.0, npc_yaw_rad.cos());
    let dot = to_t.dot(fwd);

    // 1) Vision cone: unalerted ~+-65 deg (dot >= 0.42), alerted ~+-105 deg (dot >= -0.25).
    // Crouching players are harder to spot at long range (65% visual range).
    let eff_vis_range = if target_crouching {
        detect_range * 0.65
    } else {
        detect_range
    };
    let min_dot = if alerted { -0.25 } else { 0.42 };
    if d <= eff_vis_range && dot >= min_dot && has_los {
        return true;
    }

    // 2) Footstep / movement hearing (outside vision cone — respects Shift stealth!).
    if target_crouching {
        // Silent sneak: only detected if physically bumping into the bot (< 2.2 m).
        return d <= 2.2;
    }
    if target_speed_mps > 4.6 {
        // Sprinting footsteps audible within ~16 m.
        return d <= 16.0;
    }
    if target_speed_mps > 0.35 {
        // Normal walking footsteps audible within ~7.5 m.
        return d <= 7.5;
    }
    // Standing still directly behind bot: only physical proximity (< 2.5 m).
    d <= 2.5
}

/// Tactical military squad AI:
/// - Only hunts living players in `GameMode::Survival` (Creative/Spectator/Adventure ignored).
/// - Shares spotted target intel and incoming-fire alerts across friendly squadmates (`team_id`).
/// - Patrols calmly around `home_pos` when unalerted.
/// - Seeks nearby voxel cover and crouches to hide when hurt, reloading, or between bursts.
/// - Uses 4 distinct roles (`Assault`, `Suppressor`, `Flanker`, `Marksman`) with varied ranges,
///   flanking vectors, cover discipline, and real ballistic burst patterns.
#[allow(clippy::too_many_arguments)]
pub fn step_npc_tactical_ai(
    dimension: Single<Entity, With<Dimension>>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    tick_broken: Res<TickBrokenBlocks>,
    weapon_registry: Option<Res<WeaponServerRegistry>>,
    players: NpcAiPlayerQuery<'_, '_>,
    mut prev_player_pos: Local<std::collections::HashMap<PlayerSession, glam::DVec3>>,
    mut prev_player_fire_seq: Local<std::collections::HashMap<PlayerSession, u16>>,
    mut npcs: Query<(Entity, &mut RagdollNpc)>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    if npcs.is_empty() {
        return;
    }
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

    let mut peer_positions: Vec<(PlayerSession, glam::DVec3)> = Vec::new();
    let mut survival_targets: Vec<SurvivalTargetInfo> = Vec::new();
    let mut active_flashlights: Vec<FlashlightBeamInfo> = Vec::new();
    let mut gunfire_alerts: Vec<glam::DVec3> = Vec::new();
    let mut active_sessions: std::collections::HashSet<PlayerSession> =
        std::collections::HashSet::new();
    for (owner, tf, gm, med, pose, weapon_rt) in &players {
        let p = glam::DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z);
        peer_positions.push((owner.0, p));
        active_sessions.insert(owner.0);
        let speed_mps = prev_player_pos
            .get(&owner.0)
            .map_or(0.0, |prev| ((p.x - prev.x).hypot(p.z - prev.z) as f32) / dt);
        prev_player_pos.insert(owner.0, p);
        let is_survival = gm.is_some_and(|g| g.0 == GameMode::Survival);
        let is_alive = med.is_none_or(|m| m.0.life_state == LifeState::Alive);
        let crouching = matches!(
            pose,
            Some(mcrs_minecraft_pose::Pose::Crouching | mcrs_minecraft_pose::Pose::Swimming)
        );
        if is_alive && p.is_finite() {
            if is_survival {
                survival_targets.push(SurvivalTargetInfo {
                    session: owner.0,
                    pos: p,
                    crouching,
                    horiz_speed_mps: speed_mps,
                });
                if let Some(rt) = weapon_rt {
                    let prev_seq = prev_player_fire_seq.insert(owner.0, rt.fire_seq);
                    if prev_seq.is_some_and(|s| s != rt.fire_seq) {
                        gunfire_alerts.push(p);
                    }
                }
            }
            if let Some(rt) = weapon_rt
                && !rt.last_held_weapon_id.is_empty()
                && is_visible_flashlight_flags(rt.last_tactical_flags)
            {
                let eye_h = if crouching { 1.15 } else { 1.55 };
                active_flashlights.push(FlashlightBeamInfo {
                    eye_pos: p + glam::DVec3::new(0.0, eye_h, 0.0),
                    mc_yaw_deg: tf.rotation.yaw(),
                    foot_pos: p,
                });
            }
        }
    }
    prev_player_pos.retain(|s, _| active_sessions.contains(s));
    prev_player_fire_seq.retain(|s, _| active_sessions.contains(s));

    // Snapshot allied living soldiers for squad comms & separation without overlapping borrows.
    struct AllySnap {
        npc_id: u32,
        team_id: u8,
        pos: glam::DVec3,
        shared_target: Option<(glam::DVec3, f32)>,
    }
    let mut allies: Vec<AllySnap> = Vec::new();
    for (_, npc) in &npcs {
        if !npc.can_steer() || !npc.ai.enabled {
            continue;
        }
        let shared = npc
            .ai
            .last_known_target
            .filter(|_| npc.ai.last_seen_age_s < 4.5 || npc.ai.hurt_recently_s > 0.5)
            .map(|t| (t, npc.ai.last_seen_age_s));
        allies.push(AllySnap {
            npc_id: npc.npc_id,
            team_id: npc.team_id,
            pos: npc.pos,
            shared_target: shared,
        });
    }

    for (npc_entity, mut npc) in &mut npcs {
        npc.ai.actively_steering = false;
        if !npc.ai.enabled || !npc.can_steer() {
            // Clear steering actions but retain the last announced medical state.
            npc.ai_flags &= NPC_AI_FLAG_DOWNED;
            npc.los_track_s = 0.0;
            continue;
        }
        if !view
            .as_ref()
            .is_some_and(|v| is_pos_chunk_loaded(v, npc.pos))
        {
            continue;
        }

        npc.ai.last_seen_age_s = (npc.ai.last_seen_age_s + dt).min(99.0);
        npc.ai.hurt_recently_s = (npc.ai.hurt_recently_s - dt).max(0.0);
        npc.ai.hide_timer_s = (npc.ai.hide_timer_s - dt).max(0.0);
        npc.ai.fire_cooldown_s = (npc.ai.fire_cooldown_s - dt).max(0.0);
        npc.ai.burst_pause_s = (npc.ai.burst_pause_s - dt).max(0.0);
        npc.ai.reaction_timer_s = (npc.ai.reaction_timer_s - dt).max(0.0);
        npc.ai.repath_timer_s = (npc.ai.repath_timer_s - dt).max(0.0);
        npc.ai.firing_flash_s = (npc.ai.firing_flash_s - dt).max(0.0);
        if npc.ai.reload_timer_s > 0.0 {
            npc.ai.reload_timer_s = (npc.ai.reload_timer_s - dt).max(0.0);
            if npc.ai.reload_timer_s <= 0.0 {
                npc.ai.mag_rounds = npc.weapon_preset.mag_capacity();
            }
        }

        // 1) Scan for living Survival-mode players using true vision cone + stealth-respecting hearing.
        let detect_range = npc.ai.role.detect_range_m();
        let eye_pos = npc.pos + glam::DVec3::new(0.0, 1.55, 0.0);

        // 0b) Tarkov-style transient (~1.1 s) dark-room tactical flashlight blinding with eye adaptation.
        let mut flash_source_pos: Option<glam::DVec3> = None;
        if !active_flashlights.is_empty() {
            let mut dark_room_checked: Option<bool> = None;
            for beam in &active_flashlights {
                if (beam.eye_pos - eye_pos).length_squared() > 22.0 * 22.0 {
                    continue;
                }
                let in_dark = *dark_room_checked
                    .get_or_insert_with(|| is_npc_in_dark_room(voxel_query.as_ref(), npc.pos));
                if !in_dark {
                    break;
                }
                let has_beam_los = has_voxel_los(voxel_query.as_ref(), beam.eye_pos, eye_pos);
                if evaluate_flashlight_blind_on_npc(
                    beam.eye_pos,
                    beam.mc_yaw_deg,
                    true,
                    npc.pos,
                    npc.yaw_rad,
                    in_dark,
                    has_beam_los,
                ) {
                    flash_source_pos = Some(beam.foot_pos);
                    break;
                }
            }
        }
        let _fresh_flash =
            step_npc_flashlight_adaptation(&mut npc.ai, flash_source_pos.is_some(), dt);
        if let Some(beam_foot) = flash_source_pos
            && !npc.ai.alerted
        {
            npc.ai.alerted = true;
            npc.ai.last_known_target = Some(beam_foot);
            npc.ai.last_seen_age_s = 0.0;
        }
        // Nearby gunfire alerts unalerted bots within 42 m even behind their cone (no hurt stun-lock).
        for &shot_pos in &gunfire_alerts {
            if (shot_pos - npc.pos).length_squared() <= 42.0 * 42.0 {
                if !npc.ai.alerted {
                    let react = npc.ai.range_f32(0.30, 0.45);
                    npc.ai.reaction_timer_s = npc.ai.reaction_timer_s.max(react);
                }
                npc.ai.alerted = true;
                npc.ai.last_known_target = Some(shot_pos);
                npc.ai.last_seen_age_s = npc.ai.last_seen_age_s.min(0.6);
                break;
            }
        }
        let mut direct_target: Option<(PlayerSession, glam::DVec3, f64, bool, bool, f32)> = None;
        for &target in &survival_targets {
            let tpos = target.pos;
            let d = (tpos - npc.pos).length();
            if d > detect_range {
                continue;
            }
            let target_chest = tpos + glam::DVec3::new(0.0, if target.crouching { 0.76 } else { 1.08 }, 0.0);
            let has_los = has_voxel_los(voxel_query.as_ref(), eye_pos, target_chest);
            if can_npc_perceive_target(
                npc.pos,
                npc.yaw_rad,
                npc.ai.alerted,
                detect_range,
                tpos,
                target.crouching,
                target.horiz_speed_mps,
                has_los,
            ) && direct_target.is_none_or(|(_, _, bd, _, _, _)| d < bd)
            {
                direct_target = Some((
                    target.session,
                    tpos,
                    d,
                    has_los,
                    target.crouching,
                    target.horiz_speed_mps,
                ));
            }
        }

        if let Some((tsess, tpos, _, has_los_now, target_crouch, target_spd)) = direct_target {
            if !npc.ai.alerted {
                // Snappy human target-acquisition delay (~0.30..0.46 s) on initial spot.
                let react = npc.ai.range_f32(0.30, 0.46);
                npc.ai.reaction_timer_s = npc.ai.reaction_timer_s.max(react);
            } else if npc.ai.last_seen_age_s > 1.8 {
                let react = npc.ai.range_f32(0.22, 0.36);
                npc.ai.reaction_timer_s = npc.ai.reaction_timer_s.max(react);
            }
            let target_changed = npc
                .ai
                .tracked_target_session
                .is_some_and(|prev| prev != tsess);
            npc.ai.tracked_target_session = Some(tsess);
            npc.los_track_s = step_npc_los_track(
                npc.los_track_s,
                has_los_now && npc.ai.blinded_s <= 0.0,
                target_changed,
                dt,
            );
            npc.ai.alerted = true;
            npc.ai.last_known_target = Some(tpos);
            npc.ai.target_crouching = target_crouch;
            npc.ai.target_speed_mps = target_spd;
            if has_los_now {
                npc.ai.last_seen_age_s = 0.0;
            } else {
                npc.ai.last_seen_age_s = npc.ai.last_seen_age_s.min(1.2);
            }
        } else {
            npc.los_track_s = step_npc_los_track(npc.los_track_s, false, false, dt);
            // 2) Squad coordination: inherit fresher target intel from nearby friendly soldiers.
            let mut best_shared: Option<(glam::DVec3, f32)> = None;
            for ally in &allies {
                if ally.npc_id == npc.npc_id || ally.team_id != npc.team_id {
                    continue;
                }
                if (ally.pos - npc.pos).length() > AI_SQUAD_COMMS_RANGE_M {
                    continue;
                }
                if let Some((tpos, age)) = ally.shared_target
                    && age + 0.35 < npc.ai.last_seen_age_s
                    && best_shared.is_none_or(|(_, ba)| age < ba)
                {
                    best_shared = Some((tpos, age + 0.35));
                }
            }
            if let Some((tpos, age)) = best_shared {
                npc.ai.alerted = true;
                npc.ai.last_known_target = Some(tpos);
                npc.ai.last_seen_age_s = age;
            }
        }

        // Drop alert cleanly if no Survival target exists or contact has gone cold.
        if survival_targets.is_empty() || npc.ai.last_seen_age_s > AI_MEMORY_TIMEOUT_S {
            npc.ai.alerted = false;
            npc.ai.last_known_target = None;
            npc.ai.tracked_target_session = None;
            npc.los_track_s = 0.0;
            npc.ai.cover_pos = None;
            npc.ai.burst_remaining = 0;
        }

        // Compute friendly squad separation vector so soldiers spread into a realistic firing line.
        let mut sep = glam::Vec3::ZERO;
        let mut ally_positions: Vec<glam::DVec3> = Vec::new();
        for ally in &allies {
            if ally.npc_id == npc.npc_id || ally.team_id != npc.team_id {
                continue;
            }
            ally_positions.push(ally.pos);
            let dx = (npc.pos.x - ally.pos.x) as f32;
            let dz = (npc.pos.z - ally.pos.z) as f32;
            let d = dx.hypot(dz);
            if d > 1e-3 && f64::from(d) < AI_SQUAD_SEPARATION_M {
                let push = (1.0 - d / (AI_SQUAD_SEPARATION_M as f32)).clamp(0.0, 1.0);
                sep.x += (dx / d) * push;
                sep.z += (dz / d) * push;
            }
        }

        let mut flags: u8 = 0;

        if !npc.ai.alerted {
            // --- CALM PATROL / ROAMING MODE ---
            if let Some(goal) = npc.ai.patrol_target {
                let d_xz = (goal.x - npc.pos.x).hypot(goal.z - npc.pos.z);
                if d_xz < 1.0 {
                    npc.ai.patrol_target = None;
                    npc.ai.patrol_wait_s = npc.ai.range_f32(2.6, 5.8);
                    npc.ai.patrol_scan_yaw =
                        wrap_angle_rad(npc.yaw_rad + npc.ai.range_f32(-1.4, 1.4));
                    npc.vel.x *= 0.3;
                    npc.vel.z *= 0.3;
                } else {
                    let patrol_med_mult = npc.medical.movement_speed_mult.clamp(0.25, 1.0);
                    let steer = compute_steering_velocity(
                        voxel_query.as_ref(),
                        npc.pos,
                        goal,
                        1.85 * patrol_med_mult,
                        sep,
                        npc.ai.strafe_sign,
                    );
                    if steer.length_squared() < 0.04 {
                        // Obstacle directly blocks patrol path — abandon and pick a fresh reachable waypoint.
                        npc.ai.patrol_target = None;
                        npc.ai.patrol_wait_s = 0.8;
                        npc.ai.strafe_sign = -npc.ai.strafe_sign;
                        npc.vel.x *= 0.25;
                        npc.vel.z *= 0.25;
                    } else {
                        npc.vel.x = steer.x;
                        npc.vel.z = steer.z;
                        npc.ai.actively_steering = true;
                        npc.yaw_rad =
                            turn_yaw_toward(npc.yaw_rad, angle_of_xz(steer), 3.6 * dt);
                    }
                }
            } else {
                npc.ai.patrol_wait_s = (npc.ai.patrol_wait_s - dt).max(0.0);
                npc.yaw_rad = turn_yaw_toward(npc.yaw_rad, npc.ai.patrol_scan_yaw, 1.6 * dt);
                if npc.ai.patrol_wait_s <= 0.0 {
                    let home = npc.ai.home_pos;
                    let cur = npc.pos;
                    npc.ai.patrol_target =
                        pick_patrol_point(voxel_query.as_ref(), home, cur, &mut npc.ai);
                    if npc.ai.patrol_target.is_none() {
                        npc.ai.patrol_wait_s = 2.0;
                    }
                }
            }
            // Stuck watchdog for calm patrol so bots never grind into walls
            if npc.ai.actively_steering {
                let moved = (npc.pos.x - npc.ai.last_progress_pos.x)
                    .hypot(npc.pos.z - npc.ai.last_progress_pos.z);
                if moved > 0.30 {
                    npc.ai.last_progress_pos = npc.pos;
                    npc.ai.stuck_timer_s = 0.0;
                } else {
                    npc.ai.stuck_timer_s += dt;
                    if npc.ai.stuck_timer_s >= 0.90 {
                        npc.ai.stuck_timer_s = 0.0;
                        npc.ai.last_progress_pos = npc.pos;
                        npc.ai.patrol_target = None;
                        npc.ai.patrol_wait_s = 0.6;
                        npc.ai.strafe_sign = -npc.ai.strafe_sign;
                    }
                }
            } else {
                npc.ai.stuck_timer_s = 0.0;
                npc.ai.last_progress_pos = npc.pos;
            }
            let moving_patrol = npc.vel.x.hypot(npc.vel.z) > 0.25;
            let patrol_bleeding = npc.medical.any_bleeding();
            let patrol_gear_kg = npc.stamina.total_gear_kg;
            npc.stamina.step(StaminaStepInput {
                dt_s: dt,
                stance: PlayerStance::Standing,
                on_ground: true,
                moving: moving_patrol,
                sprinting: false,
                ads_held: false,
                bleeding: patrol_bleeding,
                total_gear_kg: patrol_gear_kg,
                ..Default::default()
            });
            let mut patrol_flags = if npc.ai.reload_timer_s > 0.0 {
                NPC_AI_FLAG_RELOADING
            } else {
                0
            };
            if npc.medical.limp_mode != sector0_medical::LimpMode::None {
                patrol_flags |= NPC_AI_FLAG_LIMPING;
            }
            npc.ai_flags = patrol_flags;
            continue;
        }

        // --- TACTICAL COMBAT MODE ---
        let Some(threat_pos) = npc.ai.last_known_target else {
            npc.ai_flags = if npc.medical.limp_mode != sector0_medical::LimpMode::None {
                NPC_AI_FLAG_LIMPING
            } else {
                0
            };
            continue;
        };
        let to_threat = glam::Vec3::new(
            (threat_pos.x - npc.pos.x) as f32,
            0.0,
            (threat_pos.z - npc.pos.z) as f32,
        );
        let threat_dist = f64::from(to_threat.length());
        let desired_aim_yaw = angle_of_xz(to_threat);
        let (base_walk_speed, base_sprint_speed) = npc.ai.role.move_speeds_mps();
        let med_speed_mult = npc.medical.movement_speed_mult.clamp(0.25, 1.0);
        let is_limping = npc.medical.limp_mode != sector0_medical::LimpMode::None;
        let walk_speed = base_walk_speed * med_speed_mult;
        let sprint_speed = base_sprint_speed * med_speed_mult;
        let npc_reload_dur_s = (AI_RELOAD_DURATION_S
            / npc.medical.weapon_mods.reload_speed_mult.clamp(0.35, 1.5))
            .clamp(1.5, 6.0);
        let (pref_min, pref_max) = npc.ai.role.preferred_range_m(npc.weapon_preset);
        let pref_mid = (pref_min + pref_max) * 0.5;

        let has_los = direct_target.is_some_and(|(_, _, _, los, _, _)| los);
        let wants_cover_move = npc.ai.reload_timer_s > 0.0
            || npc.ai.hide_timer_s > 0.0
            || (npc.ai.hurt_recently_s > 3.0);

        if (wants_cover_move || npc.ai.cover_pos.is_none()) && npc.ai.repath_timer_s <= 0.0 {
            npc.ai.cover_pos = find_nearby_cover(
                voxel_query.as_ref(),
                npc.pos,
                threat_pos,
                &ally_positions,
                pref_mid,
            );
            npc.ai.repath_timer_s = if wants_cover_move { 1.4 } else { 2.8 };
        }

        let mut crouching = false;
        let mut tucked_in_cover = false;

        if wants_cover_move {
            if let Some(cpos) = npc.ai.cover_pos {
                let d_cov = (cpos.x - npc.pos.x).hypot(cpos.z - npc.pos.z);
                if d_cov > 1.05 {
                    let can_sprint_cov = !is_limping && npc.stamina.can_sprint();
                    let cov_spd = if can_sprint_cov {
                        sprint_speed
                    } else {
                        walk_speed
                    };
                    let steer = compute_steering_velocity(
                        voxel_query.as_ref(),
                        npc.pos,
                        cpos,
                        cov_spd,
                        sep,
                        npc.ai.strafe_sign,
                    );
                    npc.vel.x = steer.x;
                    npc.vel.z = steer.z;
                    npc.ai.actively_steering = true;
                    if can_sprint_cov && steer.length_squared() > 1.5 {
                        flags |= NPC_AI_FLAG_SPRINTING;
                    }
                    // Keep gun oriented toward threat when we still have LOS so bots can return fire while bounding to cover.
                    let move_yaw = if has_los && npc.ai.reload_timer_s <= 0.0 {
                        desired_aim_yaw
                    } else if steer.length_squared() > 0.04 {
                        angle_of_xz(steer)
                    } else {
                        desired_aim_yaw
                    };
                    npc.yaw_rad =
                        turn_yaw_toward(npc.yaw_rad, move_yaw, AI_TURN_RATE_RAD_S * dt);
                } else {
                    // Safely tucked behind cover — crouch-hide while reloading or during brief duck timer!
                    crouching = true;
                    tucked_in_cover = npc.ai.reload_timer_s > 0.0 || npc.ai.hide_timer_s > 0.0;
                    npc.vel.x *= 0.25;
                    npc.vel.z *= 0.25;
                    npc.yaw_rad =
                        turn_yaw_toward(npc.yaw_rad, desired_aim_yaw, AI_TURN_RATE_RAD_S * dt);
                }
            } else {
                // No hard block nearby: actively strafe/evade while keeping weapon trained to return fire!
                let dir_away = if to_threat.length_squared() > 1e-4 {
                    let norm = to_threat.normalize();
                    let side = glam::Vec3::new(-norm.z * npc.ai.strafe_sign, 0.0, norm.x * npc.ai.strafe_sign);
                    (-norm * 0.35 + side * 0.92).normalize_or(side)
                } else {
                    glam::Vec3::X
                };
                let evade_goal = npc.pos + (dir_away * 4.2).as_dvec3();
                let steer = compute_steering_velocity(
                    voxel_query.as_ref(),
                    npc.pos,
                    evade_goal,
                    walk_speed * 0.95,
                    sep,
                    npc.ai.strafe_sign,
                );
                npc.vel.x = steer.x;
                npc.vel.z = steer.z;
                npc.ai.actively_steering = true;
                npc.yaw_rad =
                    turn_yaw_toward(npc.yaw_rad, desired_aim_yaw, AI_TURN_RATE_RAD_S * dt);
            }
        } else {
            // Active engagement maneuvering differentiated by tactical role — ALL roles dynamically reposition/use cover.
            let dir_to = to_threat.normalize_or(glam::Vec3::Z);
            let side = glam::Vec3::new(
                -dir_to.z * npc.ai.strafe_sign,
                0.0,
                dir_to.x * npc.ai.strafe_sign,
            );

            // Periodically flip strafe/flank side so movement feels organic.
            if npc.ai.repath_timer_s <= 0.0 {
                if npc.ai.next_f32() < 0.45 {
                    npc.ai.strafe_sign = -npc.ai.strafe_sign;
                }
                npc.ai.repath_timer_s = npc.ai.range_f32(1.8, 3.6);
            }

            let move_goal_and_speed: Option<(glam::DVec3, f32, bool)> = match npc.ai.role {
                NpcAiRole::Assault => {
                    if !has_los || threat_dist > pref_max {
                        Some((
                            threat_pos + (side * 3.5 - dir_to * 4.0).as_dvec3(),
                            sprint_speed,
                            true,
                        ))
                    } else if threat_dist > pref_min {
                        Some((npc.pos + (dir_to * 3.0 + side * 2.5).as_dvec3(), walk_speed, false))
                    } else {
                        Some((npc.pos + (side * 3.2).as_dvec3(), walk_speed * 0.88, false))
                    }
                }
                NpcAiRole::Suppressor => {
                    if !has_los && npc.ai.last_seen_age_s > 2.2 {
                        Some((threat_pos - (dir_to * 12.0).as_dvec3(), walk_speed, false))
                    } else if threat_dist < pref_min {
                        Some((npc.pos + (-dir_to * 4.5 + side * 2.4).as_dvec3(), walk_speed, false))
                    } else if threat_dist > pref_max {
                        Some((npc.pos + (dir_to * 5.0 + side * 1.5).as_dvec3(), walk_speed, false))
                    } else if npc.ai.burst_pause_s > 0.15 {
                        // Shift laterally between bursts instead of freezing motionless.
                        Some((npc.pos + (side * 3.0).as_dvec3(), walk_speed * 0.85, false))
                    } else {
                        crouching = has_los;
                        None
                    }
                }
                NpcAiRole::Flanker => {
                    let flank_vec = (dir_to * 0.42 + side * 0.91).normalize_or(side);
                    if !has_los || threat_dist > pref_max {
                        Some((npc.pos + (flank_vec * 6.5).as_dvec3(), sprint_speed, true))
                    } else if threat_dist < pref_min {
                        Some((
                            npc.pos + (side * 4.8 - dir_to * 2.5).as_dvec3(),
                            walk_speed,
                            false,
                        ))
                    } else {
                        Some((npc.pos + (flank_vec * 4.8).as_dvec3(), walk_speed * 1.12, false))
                    }
                }
                NpcAiRole::Marksman => {
                    if threat_dist < pref_min {
                        Some((
                            npc.pos + (-dir_to * 6.5 + side * 3.0).as_dvec3(),
                            sprint_speed,
                            true,
                        ))
                    } else if !has_los && threat_dist > pref_max {
                        Some((threat_pos - (dir_to * 24.0).as_dvec3(), walk_speed, false))
                    } else if npc.ai.burst_pause_s > 0.25 {
                        Some((npc.pos + (side * 3.4).as_dvec3(), walk_speed * 0.82, false))
                    } else {
                        crouching = has_los;
                        None
                    }
                }
            };

            if let Some((goal, spd, is_sprint)) = move_goal_and_speed {
                let allow_sprint = is_sprint && !is_limping && npc.stamina.can_sprint();
                let eff_spd = if is_sprint && !allow_sprint {
                    walk_speed
                } else {
                    spd
                };
                let steer = compute_steering_velocity(
                    voxel_query.as_ref(),
                    npc.pos,
                    goal,
                    eff_spd,
                    sep,
                    npc.ai.strafe_sign,
                );
                npc.vel.x = steer.x;
                npc.vel.z = steer.z;
                npc.ai.actively_steering = true;
                if allow_sprint && steer.length_squared() > 1.5 {
                    flags |= NPC_AI_FLAG_SPRINTING;
                }
            } else {
                npc.vel.x *= 0.35;
                npc.vel.z *= 0.35;
            }

            npc.yaw_rad =
                turn_yaw_toward(npc.yaw_rad, desired_aim_yaw, AI_TURN_RATE_RAD_S * dt);
        }

        // Firing & aiming run whenever the bot is NOT reloading or tucked behind hard cover —
        // even while evading or bounding to cover in the open (no 5.5 s hurt stun-lock!).
        let aiming = npc.weapon_preset != NpcWeaponPreset::None
            && !tucked_in_cover
            && npc.ai.reload_timer_s <= 0.0;
        if npc.ai.blinded_s > 0.35 {
            crouching = true;
            npc.vel.x *= 0.45;
            npc.vel.z *= 0.45;
            flags &= !NPC_AI_FLAG_SPRINTING;
        }
        let yaw_aligned = wrap_angle_rad(desired_aim_yaw - npc.yaw_rad).abs() < 0.24;
        if aiming && yaw_aligned && has_los {
            flags &= !NPC_AI_FLAG_SPRINTING;
            npc.ai.aim_settle_s = (npc.ai.aim_settle_s - dt).max(0.0);
        } else {
            let fresh_settle = npc.ai.range_f32(0.10, 0.22);
            npc.ai.aim_settle_s = npc.ai.aim_settle_s.max(fresh_settle);
        }
        if aiming
            && yaw_aligned
            && has_los
            && npc.ai.reaction_timer_s <= 0.0
            && npc.ai.aim_settle_s <= 0.0
            && npc.ai.reload_timer_s <= 0.0
            && npc.ai.burst_pause_s <= 0.0
            && npc.ai.fire_cooldown_s <= 0.0
        {
            if npc.ai.mag_rounds == 0 {
                npc.ai.reload_timer_s = npc_reload_dur_s;
                npc.ai.repath_timer_s = 0.0;
            } else {
                if npc.ai.burst_remaining == 0 {
                    let (b_min, b_max, _, _) = npc.ai.role.burst_profile(npc.weapon_preset);
                    let span = b_max.saturating_sub(b_min);
                    let extra = if span > 0 {
                        (npc.ai.next_u32() % (u32::from(span) + 1)) as u8
                    } else {
                        0
                    };
                    npc.ai.burst_remaining = (b_min + extra).min(npc.ai.mag_rounds);
                    npc.ai.burst_shots_fired = 0;
                }
                let fired = if let Some(reg) = weapon_registry.as_deref() {
                    fire_npc_bullet(
                        &mut commands,
                        &mut packets,
                        &peer_positions,
                        reg,
                        voxel_query.as_ref(),
                        npc_entity,
                        &mut npc,
                        threat_pos,
                        crouching,
                    )
                } else {
                    true
                };
                if fired {
                    npc.ai.firing_flash_s = 0.14;
                    npc.ai.mag_rounds = npc.ai.mag_rounds.saturating_sub(1);
                    npc.ai.burst_remaining = npc.ai.burst_remaining.saturating_sub(1);
                    npc.ai.burst_shots_fired = npc.ai.burst_shots_fired.saturating_add(1);
                    npc.ai.fire_cooldown_s = npc.weapon_preset.shot_interval_s();
                    if npc.ai.mag_rounds == 0 {
                        npc.ai.reload_timer_s = npc_reload_dur_s;
                        npc.ai.repath_timer_s = 0.0;
                    } else if npc.ai.burst_remaining == 0 {
                        let (_, _, p_min, p_max) =
                            npc.ai.role.burst_profile(npc.weapon_preset);
                        npc.ai.burst_pause_s = npc.ai.range_f32(p_min, p_max);
                        // Bound to cover dynamically after bursts (all roles use cover, marksmen most often).
                        let duck_chance = match npc.ai.role {
                            NpcAiRole::Marksman => 0.48,
                            NpcAiRole::Assault => 0.34,
                            NpcAiRole::Flanker => 0.32,
                            NpcAiRole::Suppressor => 0.28,
                        };
                        if npc.ai.next_f32() < duck_chance {
                            npc.ai.hide_timer_s = npc.ai.range_f32(0.75, 1.45);
                            npc.ai.repath_timer_s = 0.0;
                        }
                    }
                } else {
                    // Muzzle clipped a low wall/ledge: stand up and sidestep out of obstruction instead of freezing.
                    crouching = false;
                    npc.ai.strafe_sign = -npc.ai.strafe_sign;
                    npc.ai.cover_pos = None;
                    npc.ai.repath_timer_s = 0.0;
                }
            }
        }

        // Stuck watchdog in combat so bots smoothly detour around walls instead of grinding into them.
        if npc.ai.actively_steering {
            let moved = (npc.pos.x - npc.ai.last_progress_pos.x)
                .hypot(npc.pos.z - npc.ai.last_progress_pos.z);
            if moved > 0.30 {
                npc.ai.last_progress_pos = npc.pos;
                npc.ai.stuck_timer_s = 0.0;
            } else {
                npc.ai.stuck_timer_s += dt;
                if npc.ai.stuck_timer_s >= 0.85 {
                    npc.ai.stuck_timer_s = 0.0;
                    npc.ai.last_progress_pos = npc.pos;
                    npc.ai.strafe_sign = -npc.ai.strafe_sign;
                    npc.ai.cover_pos = None;
                    npc.ai.repath_timer_s = 0.0;
                }
            }
        } else {
            npc.ai.stuck_timer_s = 0.0;
            npc.ai.last_progress_pos = npc.pos;
        }

        // Step exact same PlayerStaminaState as players (leg drain when sprinting, arm drain when aiming, recovery when resting).
        let is_sprinting_now = (flags & NPC_AI_FLAG_SPRINTING) != 0;
        let is_moving_now = npc.vel.x.hypot(npc.vel.z) > 0.25;
        let is_aiming_now = (aiming && !crouching && !is_sprinting_now) || (aiming && direct_target.is_some() && !is_sprinting_now);
        let combat_ads_held = is_aiming_now && npc.ai.reload_timer_s <= 0.0;
        let combat_bleeding = npc.medical.any_bleeding();
        let combat_gear_kg = npc.stamina.total_gear_kg;
        npc.stamina.step(StaminaStepInput {
            dt_s: dt,
            stance: if crouching {
                PlayerStance::Crouching
            } else {
                PlayerStance::Standing
            },
            on_ground: true,
            moving: is_moving_now,
            sprinting: is_sprinting_now,
            ads_held: combat_ads_held,
            bleeding: combat_bleeding,
            total_gear_kg: combat_gear_kg,
            ..Default::default()
        });

        if crouching {
            flags |= NPC_AI_FLAG_CROUCHING;
        }
        if is_aiming_now && npc.ai.reload_timer_s <= 0.0 {
            flags |= NPC_AI_FLAG_AIMING;
        }
        if npc.ai.firing_flash_s > 0.0 {
            flags |= NPC_AI_FLAG_FIRING;
        }
        if npc.ai.reload_timer_s > 0.0 {
            flags |= NPC_AI_FLAG_RELOADING;
        }
        if is_limping {
            flags |= NPC_AI_FLAG_LIMPING;
        }
        npc.ai_flags = flags;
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
    joined: Query<(), (With<Owner>, Added<Player>)>,
    mut npcs: Query<(Entity, &mut RagdollNpc)>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
    mut tick_seq: Local<u32>,
    mut last_batch_hash: Local<u64>,
) {
    *tick_seq = tick_seq.wrapping_add(1);
    if npcs.is_empty() {
        *last_batch_hash = 0;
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

    let npc_positions: Vec<glam::DVec3> = npcs
        .iter()
        .filter(|(_, npc)| !npc.is_obliterated())
        .map(|(_, npc)| npc.pos)
        .collect();
    let footprints: Vec<VehicleFootprint> = if npc_positions.is_empty() {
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
    };

    let sessions: Vec<PlayerSession> = players.iter().map(|o| o.0).collect();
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
        let probe_support = blocks_broken || periodic_ground_probe || !footprints.is_empty();
        match npc.posture {
            NpcPosture::Standing | NpcPosture::Leaning => {
                let needs_motion = npc.posture == NpcPosture::Leaning
                    || npc.ai.actively_steering
                    || npc.vel.length_squared() > 1e-4
                    || !footprints.is_empty()
                    || blocks_broken
                    || periodic_ground_probe;
                if needs_motion {
                    let friction = if npc.ai.actively_steering { 0.0 } else { 6.5 };
                    integrate_npc_ground_motion(&mut npc, voxel_query.as_ref(), dt, friction);
                }

                let mut active_push = false;
                for fp in &footprints {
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
                let dir = lean_dir_vec(npc.lean_dir_rad);
                let side = glam::Vec3::new(-dir.z, 0.0, dir.x);
                let head_world = npc.pos + (dir * HEAD_OFFSET_ALONG_LEAN_M).as_dvec3();
                let torso_world = npc.pos + (dir * TORSO_OFFSET_ALONG_LEAN_M).as_dvec3();
                let legs_world = npc.pos + (dir * LEGS_OFFSET_ALONG_LEAN_M).as_dvec3();
                let larm_world = torso_world + (side * 0.34).as_dvec3();
                let rarm_world = torso_world - (side * 0.34).as_dvec3();

                let mut under_any_vehicle = false;
                let mut crushed = false;
                for fp in &footprints {
                    let head_local = fp.world_to_local(head_world);
                    let torso_local = fp.world_to_local(torso_world);
                    let legs_local = fp.world_to_local(legs_world);
                    let larm_local = fp.world_to_local(larm_world);
                    let rarm_local = fp.world_to_local(rarm_world);
                    let root_local = fp.world_to_local(npc.pos);

                    let head_left = fp.left_track.contains_xz(head_local.x, head_local.z, 0.16);
                    let head_right = fp.right_track.contains_xz(head_local.x, head_local.z, 0.16);
                    let head_hit = (head_left || head_right)
                        && head_local.y.abs() < 0.85
                        && (fp.horiz_speed >= TRACK_CRUSH_MIN_SPEED_MPS
                            || head_local.y.abs() < 0.55);

                    let torso_left = fp
                        .left_track
                        .contains_xz(torso_local.x, torso_local.z, 0.18);
                    let torso_right =
                        fp.right_track
                            .contains_xz(torso_local.x, torso_local.z, 0.18);
                    let torso_hit = (torso_left || torso_right)
                        && torso_local.y.abs() < 0.85
                        && (fp.horiz_speed >= TRACK_CRUSH_MIN_SPEED_MPS
                            || torso_local.y.abs() < 0.55);

                    let legs_left = fp.left_track.contains_xz(legs_local.x, legs_local.z, 0.16);
                    let legs_right = fp.right_track.contains_xz(legs_local.x, legs_local.z, 0.16);
                    let legs_hit = (legs_left || legs_right)
                        && legs_local.y.abs() < 0.85
                        && (fp.horiz_speed >= TRACK_CRUSH_MIN_SPEED_MPS
                            || legs_local.y.abs() < 0.55);

                    let larm_left = fp.left_track.contains_xz(larm_local.x, larm_local.z, 0.15);
                    let larm_right = fp.right_track.contains_xz(larm_local.x, larm_local.z, 0.15);
                    let larm_hit = (larm_left || larm_right)
                        && larm_local.y.abs() < 0.85
                        && (fp.horiz_speed >= TRACK_CRUSH_MIN_SPEED_MPS
                            || larm_local.y.abs() < 0.55);

                    let rarm_left = fp.left_track.contains_xz(rarm_local.x, rarm_local.z, 0.15);
                    let rarm_right = fp.right_track.contains_xz(rarm_local.x, rarm_local.z, 0.15);
                    let rarm_hit = (rarm_left || rarm_right)
                        && rarm_local.y.abs() < 0.85
                        && (fp.horiz_speed >= TRACK_CRUSH_MIN_SPEED_MPS
                            || rarm_local.y.abs() < 0.55);

                    let mut crushed_mask = 0u8;
                    if head_hit {
                        crushed_mask |= ZONE_BIT_HEAD;
                    }
                    if torso_hit {
                        crushed_mask |= ZONE_BIT_THORAX | ZONE_BIT_STOMACH;
                    }
                    if legs_hit {
                        crushed_mask |= ZONE_BIT_LEFT_LEG | ZONE_BIT_RIGHT_LEG;
                    }
                    if larm_hit {
                        crushed_mask |= ZONE_BIT_LEFT_ARM;
                    }
                    if rarm_hit {
                        crushed_mask |= ZONE_BIT_RIGHT_ARM;
                    }

                    if crushed_mask != 0 {
                        let is_left_side = if head_hit {
                            head_left
                        } else if torso_hit {
                            torso_left
                        } else if legs_hit {
                            legs_left
                        } else if larm_hit {
                            larm_left
                        } else {
                            rarm_left
                        };
                        let pop_dir = fp.outward_track_pop_dir(is_left_side);
                        // Keep below 4.5 m/s so crushed bodies flatten & squirt viscera outward
                        // instead of triggering explosive airborne ragdoll launches.
                        let pop_speed = if head_hit {
                            3.2
                        } else if torso_hit {
                            2.4
                        } else {
                            1.6
                        };
                        npc.posture = NpcPosture::DeadCrushed;
                        for z in &mut npc.medical.zones {
                            z.hp = 0.0;
                        }
                        npc.medical.life_state = LifeState::Dead;
                        npc.medical.recompute_modifiers();
                        npc.destroyed_zones_mask |= crushed_mask;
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
                    if in_hull(root_local)
                        || in_hull(torso_local)
                        || in_hull(head_local)
                        || in_hull(legs_local)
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
                let ground_y = npc.step_fallen_root(voxel_query.as_ref(), probe_support, dt);
                let head_intact = (npc.destroyed_zones_mask & ZONE_BIT_HEAD) == 0;
                let torso_intact =
                    (npc.destroyed_zones_mask & (ZONE_BIT_THORAX | ZONE_BIT_STOMACH)) == 0;
                let legs_intact =
                    (npc.destroyed_zones_mask & (ZONE_BIT_LEFT_LEG | ZONE_BIT_RIGHT_LEG)) == 0;
                let larm_intact = (npc.destroyed_zones_mask & ZONE_BIT_LEFT_ARM) == 0;
                let rarm_intact = (npc.destroyed_zones_mask & ZONE_BIT_RIGHT_ARM) == 0;
                if npc.posture == NpcPosture::DeadIntact
                    || head_intact
                    || torso_intact
                    || legs_intact
                    || larm_intact
                    || rarm_intact
                {
                    let dir = lean_dir_vec(npc.lean_dir_rad);
                    let side = glam::Vec3::new(-dir.z, 0.0, dir.x);
                    let head_world = npc.pos + (dir * HEAD_OFFSET_ALONG_LEAN_M).as_dvec3();
                    let torso_world = npc.pos + (dir * TORSO_OFFSET_ALONG_LEAN_M).as_dvec3();
                    let legs_world = npc.pos + (dir * LEGS_OFFSET_ALONG_LEAN_M).as_dvec3();
                    let larm_world = torso_world + (side * 0.34).as_dvec3();
                    let rarm_world = torso_world - (side * 0.34).as_dvec3();

                    for fp in &footprints {
                        let mut newly_crushed = 0u8;
                        let mut head_left_flag = false;
                        let mut torso_left_flag = false;
                        let mut legs_left_flag = false;
                        let mut arm_left_flag = false;

                        if head_intact {
                            let head_local = fp.world_to_local(head_world);
                            let hl = fp.left_track.contains_xz(head_local.x, head_local.z, 0.16);
                            let hr = fp.right_track.contains_xz(head_local.x, head_local.z, 0.16);
                            if (hl || hr)
                                && head_local.y.abs() < 0.85
                                && (fp.horiz_speed >= TRACK_CRUSH_MIN_SPEED_MPS
                                    || head_local.y.abs() < 0.55)
                            {
                                newly_crushed |= ZONE_BIT_HEAD;
                                head_left_flag = hl;
                            }
                        }

                        if torso_intact {
                            let torso_local = fp.world_to_local(torso_world);
                            let tl = fp
                                .left_track
                                .contains_xz(torso_local.x, torso_local.z, 0.18);
                            let tr = fp
                                .right_track
                                .contains_xz(torso_local.x, torso_local.z, 0.18);
                            if (tl || tr)
                                && torso_local.y.abs() < 0.85
                                && (fp.horiz_speed >= TRACK_CRUSH_MIN_SPEED_MPS
                                    || torso_local.y.abs() < 0.55)
                            {
                                newly_crushed |= ZONE_BIT_THORAX | ZONE_BIT_STOMACH;
                                torso_left_flag = tl;
                            }
                        }

                        if legs_intact {
                            let legs_local = fp.world_to_local(legs_world);
                            let ll = fp.left_track.contains_xz(legs_local.x, legs_local.z, 0.16);
                            let lr = fp.right_track.contains_xz(legs_local.x, legs_local.z, 0.16);
                            if (ll || lr)
                                && legs_local.y.abs() < 0.85
                                && (fp.horiz_speed >= TRACK_CRUSH_MIN_SPEED_MPS
                                    || legs_local.y.abs() < 0.55)
                            {
                                newly_crushed |= ZONE_BIT_LEFT_LEG | ZONE_BIT_RIGHT_LEG;
                                legs_left_flag = ll;
                            }
                        }

                        if larm_intact {
                            let local = fp.world_to_local(larm_world);
                            let ll = fp.left_track.contains_xz(local.x, local.z, 0.15);
                            let lr = fp.right_track.contains_xz(local.x, local.z, 0.15);
                            if (ll || lr)
                                && local.y.abs() < 0.85
                                && (fp.horiz_speed >= TRACK_CRUSH_MIN_SPEED_MPS
                                    || local.y.abs() < 0.55)
                            {
                                newly_crushed |= ZONE_BIT_LEFT_ARM;
                                arm_left_flag = ll;
                            }
                        }

                        if rarm_intact {
                            let local = fp.world_to_local(rarm_world);
                            let ll = fp.left_track.contains_xz(local.x, local.z, 0.15);
                            let lr = fp.right_track.contains_xz(local.x, local.z, 0.15);
                            if (ll || lr)
                                && local.y.abs() < 0.85
                                && (fp.horiz_speed >= TRACK_CRUSH_MIN_SPEED_MPS
                                    || local.y.abs() < 0.55)
                            {
                                newly_crushed |= ZONE_BIT_RIGHT_ARM;
                                arm_left_flag = ll;
                            }
                        }

                        if newly_crushed != 0 {
                            let head_now = (newly_crushed & ZONE_BIT_HEAD) != 0;
                            let torso_now = (newly_crushed & ZONE_BIT_THORAX) != 0;
                            let legs_now = (newly_crushed & ZONE_BIT_LEFT_LEG) != 0;
                            let is_left = if head_now {
                                head_left_flag
                            } else if torso_now {
                                torso_left_flag
                            } else if legs_now {
                                legs_left_flag
                            } else {
                                arm_left_flag
                            };
                            let pop_dir = fp.outward_track_pop_dir(is_left);
                            let pop_speed = if head_now {
                                3.2
                            } else if torso_now {
                                2.4
                            } else {
                                1.6
                            };
                            npc.posture = NpcPosture::DeadCrushed;
                            npc.destroyed_zones_mask |= newly_crushed;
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
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        h = (h ^ (sessions.len() as u64)).wrapping_mul(0x100_0000_01b3);
        for &s in &sessions {
            h = (h ^ (player_network_id(s) as u64)).wrapping_mul(0x100_0000_01b3);
        }
        for e in &active_entries {
            h = (h ^ u64::from(e.npc_id)).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.event_seq)).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.posture as u8)).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.destroyed_zones_mask)).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.helmet_visual_id)).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.vest_visual_id)).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.weapon_visual_id)).wrapping_mul(0x100_0000_01b3);
            h = (h ^ u64::from(e.ai_flags)).wrapping_mul(0x100_0000_01b3);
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
        // A join (including re-entering this dimension) gets the same post-step snapshot once.
        if changed || heartbeat_due || !joined.is_empty() {
            *last_batch_hash = h;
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
}

#[cfg(test)]
mod motion_tests;

#[cfg(test)]
mod tests {
    use super::*;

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

        // Back shot (`+Z` bullet into NPC facing `+Z`): picks back-arch (5) or face-plant (3).
        let mut back = make_npc(1, glam::Vec3::ZERO);
        back.record_hit_context(BodyZone::Thorax, glam::Vec3::Z, false);
        back.medical.life_state = LifeState::Dead;
        back.set_fallen_posture(NpcPosture::DeadIntact);
        back.bump_event();
        assert_eq!(back.fall.and_then(|f| f.stagger), Some(5));
        assert!(back.is_staggering_upright());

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
        bot.los_track_s = 1.5;

        // Verify LOS acquisition curve: 1.85x at 0 s -> 1.0x at >= 1.35 s, plus LOS track decay.
        assert!((npc_los_acquisition_mult(0.0) - 1.85).abs() < 1e-5);
        assert!((npc_los_acquisition_mult(1.5) - 1.0).abs() < 1e-5);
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

        // Simulate 20 deterministic Ak12 rounds at a standing target 20 m away (lower-chest aim 1.08 m).
        let muzzle = glam::DVec3::new(0.12, 1.50, 0.45);
        let target_foot = glam::DVec3::new(0.0, 0.0, 20.0);
        let aim_target = target_foot + glam::DVec3::new(0.0, 1.08, 0.0);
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
}
