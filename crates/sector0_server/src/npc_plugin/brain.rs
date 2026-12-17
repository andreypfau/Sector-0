//! 10-state utility tactical AI brain, two-phase parallel execution (`Phase 1` read-only across
//! worker threads → `Phase 2` sequential apply on main thread), night/indoor flashlight blinding
//! & discipline, combat vocals, CQB utility actions, and real ballistic firing.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use bevy_ecs::entity::Entity;
use bevy_ecs::message::{MessageCursor, MessageWriter, Messages};
use bevy_ecs::prelude::{Commands, Local, Query, Res, ResMut, Single, With};
use bevy_ecs::system::SystemParam;
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_shared::OutboundPlayerPacket;
use mcrs_minecraft_engine_world::block_update::BlockSetRequest;
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::WorldView;
use mcrs_minecraft_environment::WorldClocks;
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use sector0_medical::{
    AnatomicalHit, BodyZone, DamageCause, LifeState, LimpMode, apply_anatomical_damage,
};
use sector0_protocol::messages::{
    NPC_AI_EXT_HEALING, NPC_AI_EXT_MED_MASK, NPC_AI_EXT_MED_SHIFT, NPC_AI_EXT_PARKOUR_CLIMB_2B,
    NPC_AI_EXT_PARKOUR_MANTLE_1B, NPC_AI_EXT_PARKOUR_MASK, NPC_AI_EXT_PARKOUR_SHIFT,
    NPC_AI_EXT_PARKOUR_VAULT_1B, NPC_AI_EXT_PEEK_LEFT, NPC_AI_EXT_PEEK_RIGHT,
    NPC_AI_EXT_THROW_SMOKE, NPC_AI_EXT_THROWING_GRENADE, NPC_AI_FLAG_AIMING,
    NPC_AI_FLAG_CROUCHING, NPC_AI_FLAG_DOWNED, NPC_AI_FLAG_FIRING, NPC_AI_FLAG_FLASHLIGHT,
    NPC_AI_FLAG_LIMPING, NPC_AI_FLAG_RELOADING, NPC_AI_FLAG_SPRINTING, NpcPosture,
    PlayerCombatFlinchMsg, PlayerVocalEventMsg, ServerMessage, VOCAL_COMBAT_CONTACT,
    VOCAL_COMBAT_DEATH, VOCAL_COMBAT_FLANKING, VOCAL_COMBAT_GRENADE_INCOMING,
    VOCAL_COMBAT_GRENADE_OUT, VOCAL_COMBAT_HEALING, VOCAL_COMBAT_HEARD_SOLO,
    VOCAL_COMBAT_HEARD_SQUAD, VOCAL_COMBAT_HURT, VOCAL_COMBAT_MAN_DOWN, VOCAL_COMBAT_RELOADING,
    VOCAL_COMBAT_SEARCHING, VOCAL_COMBAT_SMOKE_OUT, VOCAL_COMBAT_SUPPRESSING,
    WeaponShotBroadcastMsg,
};
use sector0_weapons::{
    AmmoDef, BulletFlightState, PlayerStance, StaminaStepInput, TacticalMode, WeaponCatalog,
    WeaponDef, sample_pellet_directions, shotgun_barrel_spread_mult,
};

use crate::destruct_plugin::{
    ActiveFuelFirePatches, BlastWaveNotification, TickBrokenBlocks, is_pos_chunk_loaded,
};
use crate::grenade_plugin::{ActiveGrenades, OrdnanceCatalog, spawn_npc_grenade};
use crate::intel_plugin::TEAM_FRIENDLY;
use crate::interact_plugin::{is_openable_door_block, npc_ensure_door_open};
use crate::medical_plugin::{PlayerMedical, PlayerMedicalDamageEvent};
use crate::net_bridge::environment::EnvironmentClock;
use crate::net_bridge::send_sector0_to_player;
use crate::vehicle_plugin::{McrsWorldVoxelQuery, NextIds, SmokeClouds, Vehicle};
use crate::weapon_plugin::{
    ActiveSmallArmsBullet, BULLET_MAX_AGE_S, NpcBulletSource, PlayerWeaponRuntime,
    SHOT_BROADCAST_RANGE_M, WeaponServerRegistry, broadcast_within_range, weapon_kind_wire,
};
use crate::weather_plugin::{ServerWeatherState, WeatherMode};

use super::cover::{
    CoverPeekKind, CoverQueryBudget, NpcCoverState, choose_next_peek, find_cover_slot,
    is_cover_valid,
};
use super::lod::{AiLodTier, NpcAiMetrics, NpcSpatialIndex, SpatialNpcRef, classify_lod};
use super::nav::{
    MAX_EXPANSIONS_PER_SOLVE, NavEdgeKind, NavHazardField, NavPath, NavWaypoint, NpcNavBudget,
    NpcNavState, advance_nav_path, is_path_cache_valid, parkour_stamina_costs, solve_voxel_astar,
};
use super::perception::{
    AiAcousticBus, AiSoundEvent, AiSoundKind, BeliefMap, BulletWhizSegment,
    MAX_OPTICAL_RAYS_PER_TICK, NpcPerceptionState, TargetVisualSample, ThreatBelief,
    ThreatTargetId, VisionContext, compute_night_darkness_01, evaluate_acoustic_hearing,
    evaluate_bullet_suppression_with_source, evaluate_honest_vision, trace_voxel_dda,
};
use super::profile::{NpcBrainProfile, NpcProfileRegistry};
use super::utility_actions::{
    ActiveNpcGrenadeThrow, ActiveNpcMedAction, apply_completed_med_action, can_cqb_melee_bash,
    cqb_melee_damage_and_flinch, is_grenade_release_clear, select_best_med_action,
    should_cancel_med_action, should_swap_to_sidearm, solve_grenade_arc, tagged_npc_net_id,
};
use super::{
    AI_RELOAD_DURATION_S, AI_SQUAD_COMMS_RANGE_M, AI_SQUAD_SEPARATION_M, AI_TURN_RATE_RAD_S,
    FIXED_TICK_DT_S, NpcAiRole, NpcAiState, NpcWeaponPreset, RagdollNpc, angle_of_xz,
    compute_steering_velocity, has_voxel_los, is_point_in_solid_block, is_tile_walkable, rotate_xz,
    turn_yaw_toward, wrap_angle_rad,
};

const STATE_COMMIT_HYSTERESIS: f32 = 0.15;
const FLASHLIGHT_HYSTERESIS_S: f32 = 1.8;
const FLASHLIGHT_ON_MAX_RANGE_M: f64 = 28.0;
const FLASHLIGHT_OFF_MIN_RANGE_M: f64 = 34.0;
const NIGHT_DARK_ENV_THRESHOLD: f32 = 0.70;
const GRENADE_EVADE_RADIUS_M: f64 = 7.5;
const GRENADE_THROW_DURATION_S: f32 = 0.85;
const GRENADE_THROW_RELEASE_FRAC: f32 = 0.65;
const VOCAL_BROADCAST_RANGE_M: f64 = 24.0;
const VOCAL_SOLO_MUTTER_RANGE_M: f64 = 16.0;
const VOCAL_ALLY_NEARBY_RANGE_M: f64 = 20.0;
const VOCAL_HEARD_SQUAD_CD_S: f32 = 7.0;
const VOCAL_GRENADE_INCOMING_CD_S: f32 = 4.0;
const VOCAL_SEARCHING_CD_S: f32 = 6.0;
const VOCAL_HURT_CD_S: f32 = 2.5;
const MAX_CANDIDATE_VISION_CHECKS_PER_BOT: usize = 6;
const PARALLEL_PHASE1_MIN_ACTIVE_BOTS: usize = 8;

/// Center-of-mass aim heights for standing and crouching targets (chest/upper-chest focus).
pub(crate) const NPC_AIM_HEIGHTS_STANDING: [f64; 3] = [1.22, 1.30, 1.56];
pub(crate) const NPC_AIM_HEIGHTS_CROUCHING: [f64; 3] = [0.92, 1.00, 1.22];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(usize)]
pub enum TacticalState {
    #[default]
    Patrol = 0,
    Investigate = 1,
    EngageFromCover = 2,
    FlankReposition = 3,
    SuppressLkp = 4,
    FlushUtility = 5,
    EvadeHazard = 6,
    SuppressedPinned = 7,
    RetreatAndHeal = 8,
    SearchLkp = 9,
}

impl TacticalState {
    pub const ALL: [Self; 10] = [
        Self::Patrol,
        Self::Investigate,
        Self::EngageFromCover,
        Self::FlankReposition,
        Self::SuppressLkp,
        Self::FlushUtility,
        Self::EvadeHazard,
        Self::SuppressedPinned,
        Self::RetreatAndHeal,
        Self::SearchLkp,
    ];

    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }
}

#[derive(Debug, Clone, Default)]
pub struct NpcBrainState {
    pub state: TacticalState,
    pub state_commit_s: f32,
    pub flashlight_on: bool,
    pub flashlight_hysteresis_s: f32,
    pub last_in_dark_env: bool,
    pub last_attacker_team_id: Option<u8>,
    pub vocal_cooldown_s: f32,
    pub hurt_vocal_cooldown_s: f32,
    pub death_vocal_emitted: bool,
    pub was_alive_for_vocal: bool,
    pub last_hp_for_vocal: Option<f32>,
    pub last_announced_state: Option<TacticalState>,
    pub search_waypoints: Vec<glam::DVec3>,
    pub reload_duration_s: f32,
    pub squad_grenade_lockout_s: f32,
    pub primary_ammo_id: Option<String>,
    /// Latched hazard-escape destination so rolling grenades or nearby walls never make NPCs flip-flop in place.
    pub evade_goal: Option<glam::DVec3>,
    pub evade_latch_s: f32,
}

/// Pure utility scorer inputs decoupled from ECS so 10-state transitions, hysteresis,
/// and `EvadeHazard` hard overrides can be verified deterministically in unit tests.
#[derive(Debug, Clone, Copy, Default)]
pub struct UtilityInputs {
    pub alerted: bool,
    pub has_primary: bool,
    pub has_direct_los: bool,
    pub primary_confidence: f32,
    pub primary_age_s: f32,
    pub primary_last_visual_age_s: f32,
    pub threat_dist_m: f64,
    pub pref_max_range_m: f64,
    pub has_valid_cover: bool,
    pub exhausted_cover_peeks: bool,
    pub behind_smoke: bool,
    pub has_weapon_ammo: bool,
    pub is_suppressor_role: bool,
    pub active_throw: bool,
    pub can_throw_frag: bool,
    pub can_throw_smoke: bool,
    pub nearest_grenade_m: f64,
    pub in_fire_hazard: bool,
    pub in_vehicle_corridor: bool,
    pub suppression_01: f32,
    pub needs_med_action: bool,
    pub active_med: bool,
    pub bleeding: bool,
    pub low_vital_hp: bool,
    pub med_cancel_triggered: bool,
    pub courage: f32,
    pub aggression: f32,
    pub cover_discipline: f32,
    pub flank_willingness: f32,
    /// Squad-to-hostile ratio (`>= 2.0` signals clear numerical superiority to push/breach).
    pub outnumber_ratio: f32,
    /// True when this bot is selected to aggressively breach while squadmates hold overwatch.
    pub designated_pusher: bool,
}

/// Evaluates raw utility scores for all 10 tactical states.
/// Normal states live in `[0.0, 1.0]`; `EvadeHazard` returns `1.25..=1.50` as a hard interrupt.
#[must_use]
pub fn score_tactical_states(inp: &UtilityInputs) -> [f32; 10] {
    let mut scores = [0.0_f32; 10];
    let courage = inp.courage.clamp(0.0, 1.0);
    let aggression = inp.aggression.clamp(0.0, 1.0);
    let cover_disc = inp.cover_discipline.clamp(0.0, 1.0);
    let flank_will = inp.flank_willingness.clamp(0.0, 1.0);

    // 7) EvadeHazard — hard interrupt (1.25..=1.50) beats every normal state even with +0.15 commit bias.
    let mut evade_score = 0.0_f32;
    if inp.nearest_grenade_m.is_finite() && inp.nearest_grenade_m < GRENADE_EVADE_RADIUS_M {
        let prox = (1.0 - (inp.nearest_grenade_m / GRENADE_EVADE_RADIUS_M) as f32).clamp(0.0, 1.0);
        evade_score = evade_score.max(1.30 + 0.20 * prox);
    }
    if inp.in_fire_hazard {
        evade_score = evade_score.max(1.35);
    }
    if inp.in_vehicle_corridor {
        evade_score = evade_score.max(1.28);
    }
    scores[TacticalState::EvadeHazard.index()] = evade_score;

    // 1) Patrol
    scores[TacticalState::Patrol.index()] = if !inp.alerted && !inp.has_primary {
        0.70
    } else if !inp.has_primary {
        0.35
    } else {
        0.04
    };

    if !inp.has_primary {
        return scores;
    }

    // 2) Investigate (acoustic/alert lead without direct visual contact yet)
    if !inp.has_direct_los && inp.primary_confidence < 0.78 && inp.primary_age_s < 10.0 {
        scores[TacticalState::Investigate.index()] = 0.62;
    }

    // 3) EngageFromCover
    if (inp.has_direct_los || (inp.has_valid_cover && inp.primary_age_s < 4.5))
        && !inp.exhausted_cover_peeks
    {
        let cover_bonus = if inp.has_valid_cover { 0.12 } else { 0.0 };
        let los_bonus = if inp.has_direct_los { 0.08 } else { 0.0 };
        scores[TacticalState::EngageFromCover.index()] =
            (0.66 + 0.14 * cover_disc + cover_bonus + los_bonus).clamp(0.0, 0.96);
    } else if inp.has_direct_los {
        scores[TacticalState::EngageFromCover.index()] = 0.56;
    }

    // 4) FlankReposition (also serves as coordinated numerical-advantage breach/rush)
    let numerical_rush = inp.designated_pusher
        && inp.outnumber_ratio >= 2.0
        && inp.has_weapon_ammo
        && !inp.needs_med_action
        && inp.suppression_01 < 0.45
        && inp.threat_dist_m.is_finite()
        && inp.threat_dist_m <= 26.0;
    let wants_flank = numerical_rush
        || inp.exhausted_cover_peeks
        || !inp.has_valid_cover
        || (!inp.has_direct_los && inp.primary_age_s >= 2.0 && inp.primary_age_s < 10.0)
        || (inp.threat_dist_m.is_finite() && inp.threat_dist_m > inp.pref_max_range_m * 1.25);
    if wants_flank {
        let peek_push = if inp.exhausted_cover_peeks { 0.25 } else { 0.0 };
        let base = (0.46 + 0.28 * flank_will + 0.14 * aggression + peek_push).clamp(0.0, 0.94);
        let rush_score = if numerical_rush {
            let ratio_bonus = ((inp.outnumber_ratio - 2.0) * 0.04).clamp(0.0, 0.08);
            let close_bonus = if inp.threat_dist_m <= 16.0 || !inp.has_direct_los {
                0.04
            } else {
                0.0
            };
            (0.84 + 0.08 * aggression + ratio_bonus + close_bonus).clamp(0.0, 0.97)
        } else {
            0.0
        };
        scores[TacticalState::FlankReposition.index()] = base.max(rush_score);
    }

    // 5) SuppressLkp (5-8 round suppressive burst at disappeared corner < 4.5 s or smoke edge < 4.0 s)
    let recently_seen =
        inp.primary_last_visual_age_s.is_finite() && inp.primary_last_visual_age_s < 4.5;
    let can_suppress_corner = !inp.has_direct_los
        && inp.has_weapon_ammo
        && recently_seen
        && inp.primary_age_s < 4.5
        && inp.primary_confidence >= 0.50;
    let can_suppress_smoke = !inp.has_direct_los
        && inp.has_weapon_ammo
        && recently_seen
        && inp.behind_smoke
        && inp.primary_age_s < 4.0;
    if can_suppress_corner || can_suppress_smoke {
        let role_bonus = if inp.is_suppressor_role { 0.18 } else { 0.07 };
        let smoke_bonus = if can_suppress_smoke { 0.12 } else { 0.0 };
        scores[TacticalState::SuppressLkp.index()] =
            (0.58_f32 + role_bonus + smoke_bonus).clamp(0.0, 0.88);
    }

    // 6) FlushUtility (frag flush or tactical smoke)
    if inp.active_throw {
        scores[TacticalState::FlushUtility.index()] = 0.95;
    } else if inp.can_throw_frag {
        scores[TacticalState::FlushUtility.index()] = (0.78 + 0.14 * aggression).clamp(0.0, 0.92);
    } else if inp.can_throw_smoke {
        scores[TacticalState::FlushUtility.index()] = 0.86;
    }

    // 8) SuppressedPinned (threshold scales with profile courage: 0.65 * (0.65 + 0.5 * courage))
    let pin_threshold = 0.65 * (0.65 + 0.5 * courage);
    if inp.suppression_01.is_finite() && inp.suppression_01 >= pin_threshold {
        let excess = ((inp.suppression_01 - pin_threshold) / 0.35).clamp(0.0, 1.0);
        scores[TacticalState::SuppressedPinned.index()] = (0.82 + 0.16 * excess).clamp(0.0, 0.98);
    }

    // 9) RetreatAndHeal
    if (inp.needs_med_action || inp.active_med) && !inp.med_cancel_triggered {
        let bleed_b = if inp.bleeding { 0.16 } else { 0.0 };
        let vital_b = if inp.low_vital_hp { 0.12 } else { 0.0 };
        let active_b = if inp.active_med { 0.10 } else { 0.0 };
        scores[TacticalState::RetreatAndHeal.index()] =
            (0.74 + bleed_b + vital_b + active_b - 0.12 * aggression).clamp(0.0, 0.98);
    }

    // 10) SearchLkp
    if !inp.has_direct_los && inp.primary_age_s >= 4.5 {
        scores[TacticalState::SearchLkp.index()] = (0.64 + 0.12 * aggression).clamp(0.0, 0.82);
    }

    scores
}

#[must_use]
fn default_commit_duration_s(state: TacticalState, courage: f32) -> f32 {
    let c = courage.clamp(0.0, 1.0);
    match state {
        TacticalState::Patrol => 1.0,
        TacticalState::Investigate => 1.5,
        TacticalState::EngageFromCover => 1.2,
        TacticalState::FlankReposition => 1.8,
        TacticalState::SuppressLkp => 1.4,
        TacticalState::FlushUtility => 1.1,
        TacticalState::EvadeHazard => 0.75,
        TacticalState::SuppressedPinned => (0.8 + (1.0 - c) * 1.4).clamp(0.8, 2.2),
        TacticalState::RetreatAndHeal => 2.0,
        TacticalState::SearchLkp => 1.5,
    }
}

/// Selects the active tactical state with `+0.15` hysteresis while `state_commit_s > 0.0`
/// and immediate `EvadeHazard` hard-interrupt preemption (`>= 1.25`).
#[must_use]
pub fn select_tactical_state(
    inp: &UtilityInputs,
    current: TacticalState,
    state_commit_s: f32,
) -> (TacticalState, f32) {
    let mut scores = score_tactical_states(inp);
    let commit = if state_commit_s.is_finite() && state_commit_s > 0.0 {
        state_commit_s
    } else {
        0.0
    };
    if commit > 0.0 && current != TacticalState::EvadeHazard {
        scores[current.index()] += STATE_COMMIT_HYSTERESIS;
    }

    let mut best_state = current;
    let mut best_score = scores[current.index()];
    for state in TacticalState::ALL {
        let s = scores[state.index()];
        if s > best_score + 1e-5 {
            best_score = s;
            best_state = state;
        }
    }

    if best_state != current {
        (best_state, default_commit_duration_s(best_state, inp.courage))
    } else {
        (current, commit)
    }
}

/// Computes Phase 1 worker count honoring `MCRS_COMPUTE_THREADS` (sequential fast-path below 8 bots).
#[must_use]
pub fn phase1_worker_thread_count(active_count: usize) -> usize {
    if active_count < PARALLEL_PHASE1_MIN_ACTIVE_BOTS {
        return 1;
    }
    let env_threads = std::env::var("MCRS_COMPUTE_THREADS")
        .ok()
        .and_then(|raw| raw.trim().parse::<usize>().ok())
        .filter(|&n| n >= 1);
    let max_threads = env_threads.unwrap_or_else(|| {
        std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(1)
            .clamp(1, 10)
    });
    max_threads.clamp(1, 20).min(active_count.div_ceil(2))
}

/// Acquisition multiplier from sustained LOS tracking (`0..3 s`):
/// opens at `2.05x` warning fire and converges smoothly to `1.0x` after `1.75 s` exposed in the open.
pub(crate) fn npc_los_acquisition_mult(los_track_s: f32) -> f32 {
    let t = if los_track_s.is_finite() {
        (los_track_s / 1.75).clamp(0.0, 1.0)
    } else {
        0.0
    };
    1.0 + 1.05 * (1.0 - t)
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
    // Broken/blacked arms, pain, head/thorax trauma & dark-environment flashlight blinding widen dispersion.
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
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn sample_npc_shot_dir(
    npc: &mut RagdollNpc,
    muzzle: glam::DVec3,
    aim_target: glam::DVec3,
    crouching: bool,
) -> Option<glam::DVec3> {
    sample_npc_shot_dir_scaled(npc, muzzle, aim_target, crouching, 1.0)
}

fn sample_npc_shot_dir_scaled(
    npc: &mut RagdollNpc,
    muzzle: glam::DVec3,
    aim_target: glam::DVec3,
    crouching: bool,
    extra_spread_mult: f32,
) -> Option<glam::DVec3> {
    let raw_aim = aim_target - muzzle;
    if !raw_aim.is_finite() || raw_aim.length_squared() < 1e-4 {
        return None;
    }
    let base_dir = raw_aim.normalize();
    let mult = if extra_spread_mult.is_finite() {
        extra_spread_mult.clamp(0.35, 3.0)
    } else {
        1.0
    };
    let max_spread = if npc.ai.blinded_s > 0.0 {
        0.26_f32
    } else {
        0.16_f32
    };
    let total_spread = (compute_npc_effective_spread_rad(npc, crouching) * mult).clamp(0.002, max_spread);
    // Spread represents the ~2-sigma cone half-angle so centered Gaussian rounds group on center-mass.
    let sigma = f64::from(total_spread) * 0.50;
    let up_ref = if base_dir.y.abs() > 0.92 {
        glam::DVec3::X
    } else {
        glam::DVec3::Y
    };
    let aim_right = base_dir.cross(up_ref).normalize_or(glam::DVec3::X);
    let aim_up = aim_right.cross(base_dir).normalize_or(glam::DVec3::Y);
    let sh = f64::from(npc.ai.next_gaussian_clamped(2.2)) * sigma;
    let sv = f64::from(npc.ai.next_gaussian_clamped(2.2).min(1.15)) * sigma * 0.85;
    Some((base_dir + aim_right * sh + aim_up * sv).normalize_or(base_dir))
}

/// Resolves the ammo definition fired by an NPC: uses explicit profile loadout `primary_ammo_id`
/// on the primary weapon, otherwise standard/tracer rounds for rank-and-file bots and AP for `specops`.
pub(crate) fn select_npc_ammo_def<'a>(
    catalog: &'a WeaponCatalog,
    npc: &RagdollNpc,
    weapon_def: &WeaponDef,
) -> Option<&'a AmmoDef> {
    if !npc.utility.using_sidearm
        && let Some(ammo_id) = npc.brain.primary_ammo_id.as_deref()
        && let Some(found) = catalog
            .ammo
            .iter()
            .find(|a| a.id == ammo_id && a.caliber == weapon_def.caliber)
    {
        return Some(found);
    }
    let preferred_id = if npc.profile_id.eq_ignore_ascii_case("specops") {
        match weapon_def.caliber.as_str() {
            "5.56x45" => Some("556_m995"),
            "5.45x39" => Some("545_bs"),
            "8.6x70" => Some("338_ap"),
            "7.62x54" => Some("762x54_snb"),
            "9x19" => Some("9x19_ap63"),
            "12.7x33" => Some("50ae_fmj"),
            _ => None,
        }
    } else {
        match weapon_def.caliber.as_str() {
            "5.45x39" => Some("545_t"),
            "5.56x45" => Some("556_m856"),
            "7.62x54" => Some("762x54_lps"),
            "8.6x70" => Some("338_fmj"),
            "9x19" => Some("9x19_pst"),
            "12.7x33" => Some("50ae_jhp"),
            _ => None,
        }
    };
    if let Some(id) = preferred_id
        && let Some(found) = catalog
            .ammo
            .iter()
            .find(|a| a.id == id && a.caliber == weapon_def.caliber)
    {
        return Some(found);
    }
    catalog
        .ammo
        .iter()
        .find(|a| a.caliber == weapon_def.caliber)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn fire_npc_bullet(
    commands: &mut Commands,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    peer_positions: &[(PlayerSession, glam::DVec3)],
    weapon_registry: &WeaponServerRegistry,
    voxel_query: Option<&McrsWorldVoxelQuery<'_>>,
    npc_entity: Entity,
    npc: &mut RagdollNpc,
    target_world: glam::DVec3,
    crouching: bool,
    suppressed: bool,
    extra_spread_mult: f32,
    _suppressive_blind: bool,
    acoustic_bus: Option<&mut AiAcousticBus>,
) -> bool {
    let Some(weapon_id) = npc.weapon_preset.weapon_id() else {
        return false;
    };
    let catalog = weapon_registry.catalog();
    let Some(weapon_def) = catalog.weapon(weapon_id) else {
        return false;
    };
    let Some(ammo_def) = select_npc_ammo_def(catalog, npc, weapon_def) else {
        return false;
    };

    let eye_y = if crouching { 1.16 } else { 1.56 };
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
    let horiz_dist = (target_world.x - npc.pos.x).hypot(target_world.z - npc.pos.z);
    let muzzle_fwd = if horiz_dist.is_finite() {
        (horiz_dist * 0.45).min(0.45)
    } else {
        0.45
    };
    let muzzle_right = 0.12 * (muzzle_fwd / 0.45);
    let mut muzzle = eye + fwd * muzzle_fwd + right * muzzle_right;
    // Prefer center-mass chest (`1.22 m` / `1.30 m` standing; `0.92 m` / `1.00 m` crouching);
    // only escalate to upper shoulder/head if low cover/half-slabs occlude both chest points.
    let aim_heights: &[f64] = if npc.ai.target_crouching {
        &NPC_AIM_HEIGHTS_CROUCHING
    } else {
        &NPC_AIM_HEIGHTS_STANDING
    };
    let mut aim_target = target_world + glam::DVec3::new(0.0, aim_heights[0], 0.0);
    if let Some(q) = voxel_query {
        if is_point_in_solid_block(q, muzzle) || !trace_voxel_dda(q, eye, muzzle).clear {
            muzzle = eye + fwd * muzzle_fwd.min(0.22);
            if is_point_in_solid_block(q, muzzle) || !trace_voxel_dda(q, eye, muzzle).clear {
                return false;
            }
        }
        // Strictly verify exact 3D DDA clearance even during suppressive fire (smoke does not
        // occlude voxel DDA, while solid walls must never be shot through).
        let Some(clear_target) = aim_heights
            .iter()
            .map(|&h| target_world + glam::DVec3::new(0.0, h, 0.0))
            .find(|&cand| trace_voxel_dda(q, muzzle, cand).clear)
        else {
            return false;
        };
        aim_target = clear_target;
    }
    // Never fire backwards or outside ±45 deg of facing (prevents 180 deg point-blank inversion).
    if (aim_target - muzzle)
        .with_y(0.0)
        .normalize_or_zero()
        .dot(fwd)
        < 0.70
    {
        return false;
    }
    let Some(dir) = sample_npc_shot_dir_scaled(npc, muzzle, aim_target, crouching, extra_spread_mult)
    else {
        return false;
    };
    if dir.dot(fwd) <= 0.0 {
        return false;
    }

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
        for probe_dir in [
            glam::DVec3::Y,
            glam::DVec3::X,
            glam::DVec3::NEG_X,
            glam::DVec3::Z,
            glam::DVec3::NEG_Z,
        ] {
            for d in [1.2_f64, 2.5, 4.0] {
                if is_point_in_solid_block(q, muzzle + probe_dir * d) {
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
        muzzle_kind: if suppressed { 2 } else { 1 },
        ammo_id: ammo_def.ammo_id,
        suppressed,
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

    if let Some(bus) = acoustic_bus {
        let is_rifle = !npc.weapon_preset.is_pistol();
        let base_range_m = if suppressed {
            18.0
        } else if is_rifle {
            75.0
        } else {
            48.0
        };
        bus.push_sound(AiSoundEvent {
            pos: muzzle,
            kind: AiSoundKind::Gunshot {
                suppressed,
                is_rifle,
            },
            source_team_id: Some(npc.team_id),
            source_entity: Some(npc_entity),
            base_range_m,
        });
    }
    true
}

pub(crate) fn is_visible_flashlight_flags(tactical_flags: u8) -> bool {
    matches!(
        TacticalMode::from_wire_tag(tactical_flags & 0x07),
        Some(TacticalMode::Flashlight | TacticalMode::FlashlightLaser)
    )
}

fn has_nearby_artificial_light(q: &McrsWorldVoxelQuery<'_>, npc_pos: glam::DVec3) -> bool {
    let cx = npc_pos.x.floor() as i32;
    let cy = npc_pos.y.floor() as i32;
    let cz = npc_pos.z.floor() as i32;
    let eye = npc_pos + glam::DVec3::new(0.0, 1.50, 0.0);
    // Expanding XZ rings so well-lit rooms early-exit on the closest visible ceiling/wall lamp.
    for ring in 0..=6_i32 {
        for dy in -1..=5_i32 {
            for dz in -ring..=ring {
                for dx in -ring..=ring {
                    if dx.abs().max(dz.abs()) != ring {
                        continue;
                    }
                    let bx = cx + dx;
                    let by = cy + dy;
                    let bz = cz + dz;
                    let Ok(state_id) = q.view.block(BlockPos::new(bx, by, bz)) else {
                        continue;
                    };
                    if state_id == mcrs_voxel::BlockStateId::AIR {
                        continue;
                    }
                    let emission = q.blocks.0.state(state_id).light_emission;
                    if emission < 8 {
                        continue;
                    }
                    let manhattan = dx.abs() + (dy - 1).abs() + dz.abs();
                    if i32::from(emission) - manhattan < 7 {
                        continue;
                    }
                    let light_center = glam::DVec3::new(
                        f64::from(bx) + 0.5,
                        f64::from(by) + 0.5,
                        f64::from(bz) + 0.5,
                    );
                    let to_eye = eye - light_center;
                    let dist = to_eye.length();
                    let probe = if dist > 0.65 {
                        light_center + (to_eye / dist) * 0.60
                    } else {
                        eye
                    };
                    if has_voxel_los(Some(q), eye, probe) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Returns `true` when daytime sunlight reaches an indoor position through nearby windows,
/// glass panes, open doorways, or an open porch/skylight (`has_voxel_los` passes through glass).
fn has_daytime_window_or_door_light(q: &McrsWorldVoxelQuery<'_>, npc_pos: glam::DVec3) -> bool {
    let eye = npc_pos + glam::DVec3::new(0.0, 1.55, 0.0);
    let d = std::f64::consts::FRAC_1_SQRT_2;
    let dirs: [(f64, f64); 8] = [
        (1.0, 0.0),
        (-1.0, 0.0),
        (0.0, 1.0),
        (0.0, -1.0),
        (d, d),
        (d, -d),
        (-d, d),
        (-d, -d),
    ];
    for &(dx, dz) in &dirs {
        // 1) Angled-up sky probe (~35°): catches open doorways, porches, and bright windows.
        let sky_end = glam::DVec3::new(eye.x + dx * 6.5, eye.y + 4.5, eye.z + dz * 6.5);
        if is_pos_chunk_loaded(q.view, sky_end)
            && has_voxel_los(Some(q), eye, sky_end)
            && has_voxel_los(
                Some(q),
                sky_end,
                glam::DVec3::new(sky_end.x, sky_end.y + 12.0, sky_end.z),
            )
        {
            return true;
        }
        // 2) Horizontal probe through glass/doorway out to sunlit exterior within 5.5 m.
        for dist in [3.0_f64, 5.5_f64] {
            let out = glam::DVec3::new(eye.x + dx * dist, eye.y, eye.z + dz * dist);
            if is_pos_chunk_loaded(q.view, out)
                && has_voxel_los(Some(q), eye, out)
                && has_voxel_los(Some(q), out, glam::DVec3::new(out.x, out.y + 14.0, out.z))
            {
                return true;
            }
        }
    }
    false
}

/// Returns `true` ONLY when the NPC is genuinely in a dark environment — either at night
/// (`night_darkness_01 >= 0.70`) or in an enclosed, windowless interior room — with no visible
/// emissive blocks (`light_emission - manhattan >= 7`) lighting the space.
#[must_use]
pub fn is_npc_in_dark_environment(
    voxel_query: Option<&McrsWorldVoxelQuery<'_>>,
    npc_pos: glam::DVec3,
    night_darkness_01: f32,
) -> bool {
    if !npc_pos.is_finite() {
        return false;
    }
    let is_night = night_darkness_01.is_finite() && night_darkness_01 >= NIGHT_DARK_ENV_THRESHOLD;
    let Some(q) = voxel_query else {
        return is_night;
    };
    if has_nearby_artificial_light(q, npc_pos) {
        return false;
    }
    if is_night {
        return true;
    }
    let head_y = npc_pos.y + 1.85;
    let offsets = [
        (0.0, 0.0),
        (1.1, 0.0),
        (-1.1, 0.0),
        (0.0, 1.1),
        (0.0, -1.1),
    ];
    let mut roof_hits = 0_u8;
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
    !has_daytime_window_or_door_light(q, npc_pos)
}

/// 3D geometric evaluator for whether a visible weapon flashlight blinds an NPC in a dark
/// room or at night (requires LOS, `0.4..=22 m`, inside full 3D `±26°` beam cone honoring
/// player pitch so aiming at the floor never blinds, and NPC roughly facing the beam).
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn evaluate_flashlight_blind_on_npc_3d(
    beam_eye_pos: glam::DVec3,
    player_mc_yaw_deg: f32,
    player_mc_pitch_deg: f32,
    flashlight_active: bool,
    npc_pos: glam::DVec3,
    npc_yaw_rad: f32,
    npc_in_dark_env: bool,
    has_los: bool,
) -> bool {
    if !flashlight_active
        || !npc_in_dark_env
        || !has_los
        || !beam_eye_pos.is_finite()
        || !npc_pos.is_finite()
        || !player_mc_yaw_deg.is_finite()
        || !player_mc_pitch_deg.is_finite()
        || !npc_yaw_rad.is_finite()
    {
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
    let to_npc_3d = (delta / dist).as_vec3();
    let yaw_rad = player_mc_yaw_deg.to_radians();
    let pitch_rad = player_mc_pitch_deg.clamp(-90.0, 90.0).to_radians();
    let cos_p = pitch_rad.cos();
    let beam_dir_3d = glam::Vec3::new(
        -yaw_rad.sin() * cos_p,
        -pitch_rad.sin(),
        yaw_rad.cos() * cos_p,
    )
    .normalize_or_zero();
    if beam_dir_3d.length_squared() < 1e-4 || to_npc_3d.dot(beam_dir_3d) < 0.895 {
        return false;
    }
    let horiz = glam::Vec3::new(delta.x as f32, 0.0, delta.z as f32).normalize_or_zero();
    if horiz.length_squared() < 1e-4 {
        return false;
    }
    let npc_fwd = glam::Vec3::new(npc_yaw_rad.sin(), 0.0, npc_yaw_rad.cos());
    (-horiz).dot(npc_fwd) >= 0.25
}

/// Legacy horizontal-beam wrapper preserved for existing dark-room blinding unit tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn evaluate_flashlight_blind_on_npc(
    beam_eye_pos: glam::DVec3,
    player_mc_yaw_deg: f32,
    flashlight_active: bool,
    npc_pos: glam::DVec3,
    npc_yaw_rad: f32,
    npc_in_dark_room: bool,
    has_los: bool,
) -> bool {
    evaluate_flashlight_blind_on_npc_3d(
        beam_eye_pos,
        player_mc_yaw_deg,
        0.0,
        flashlight_active,
        npc_pos,
        npc_yaw_rad,
        npc_in_dark_room,
        has_los,
    )
}

/// Tarkov-style transient dark-environment flashlight blinding for NPCs:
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

/// Tactical weapon flashlight discipline with `1.8 s` anti-flicker hysteresis:
/// - Turns ON in dark/night environments when patrolling/searching or engaging `<= 28 m`.
/// - Turns OFF when tucked in cover, pinned, reloading, healing/retreating, or at `> 34 m`.
#[allow(clippy::too_many_arguments)]
pub fn step_npc_flashlight_discipline(
    brain: &mut NpcBrainState,
    has_flashlight: bool,
    in_dark_env: bool,
    state: TacticalState,
    tucked_in_cover: bool,
    reloading: bool,
    target_dist_m: Option<f64>,
    dt: f32,
) -> bool {
    let safe_dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
    brain.flashlight_hysteresis_s = (brain.flashlight_hysteresis_s - safe_dt).max(0.0);
    if !has_flashlight {
        brain.flashlight_on = false;
        return false;
    }
    let stealth_off = tucked_in_cover
        || reloading
        || matches!(
            state,
            TacticalState::SuppressedPinned | TacticalState::RetreatAndHeal
        );
    let desired = if !in_dark_env || stealth_off {
        false
    } else if let Some(dist) = target_dist_m.filter(|d| d.is_finite()) {
        if dist <= FLASHLIGHT_ON_MAX_RANGE_M {
            true
        } else if dist > FLASHLIGHT_OFF_MIN_RANGE_M {
            false
        } else {
            brain.flashlight_on
        }
    } else {
        matches!(
            state,
            TacticalState::Patrol | TacticalState::Investigate | TacticalState::SearchLkp
        )
    };
    if desired != brain.flashlight_on && brain.flashlight_hysteresis_s <= 0.0 {
        brain.flashlight_on = desired;
        brain.flashlight_hysteresis_s = FLASHLIGHT_HYSTERESIS_S;
    }
    brain.flashlight_on
}

/// Evaluates whether an NPC visually sees OR hears a target without omni-directional wallhack or
/// detecting silent crouching players behind its back (preserved for existing unit tests).
#[cfg_attr(not(test), allow(dead_code))]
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

    let eff_vis_range = if target_crouching {
        detect_range * 0.65
    } else {
        detect_range
    };
    let min_dot = if alerted { -0.25 } else { 0.42 };
    if d <= eff_vis_range && dot >= min_dot && has_los {
        return true;
    }

    if target_crouching {
        return d <= 2.2;
    }
    if target_speed_mps > 4.6 {
        return d <= 16.0;
    }
    if target_speed_mps > 0.35 {
        return d <= 7.5;
    }
    d <= 2.5
}

pub type NpcAiPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        Option<&'static Transform>,
        Option<&'static PlayerGameMode>,
        Option<&'static PlayerMedical>,
        Option<&'static mcrs_minecraft_pose::Pose>,
        Option<&'static PlayerWeaponRuntime>,
    ),
    With<Player>,
>;

/// Bundled world/cross-plugin resources (15 fields `<= 16` Bevy limit; every cross-plugin resource
/// is `Option<...>` so isolated tests run with zero extra boilerplate).
#[derive(SystemParam)]
pub struct NpcAiWorldParams<'w, 's> {
    dimension: Single<'w, 's, Entity, With<Dimension>>,
    world: WorldView<'w, 's>,
    blocks: Option<Res<'w, Blocks>>,
    tick_broken: Option<Res<'w, TickBrokenBlocks>>,
    weapon_registry: Option<Res<'w, WeaponServerRegistry>>,
    env_clock: Option<Res<'w, EnvironmentClock>>,
    smoke_clouds: Option<Res<'w, SmokeClouds>>,
    active_grenades: Option<ResMut<'w, ActiveGrenades>>,
    fuel_fires: Option<Res<'w, ActiveFuelFirePatches>>,
    weather: Option<Res<'w, ServerWeatherState>>,
    world_clocks: Option<Res<'w, WorldClocks>>,
    ordnance: Option<Res<'w, OrdnanceCatalog>>,
    next_ids: Option<ResMut<'w, NextIds>>,
    blast_waves: Option<Res<'w, Messages<BlastWaveNotification>>>,
    vehicles: Query<'w, 's, &'static Vehicle>,
}

#[derive(Default)]
struct SquadVocalCooldowns {
    heard_squad_cd: HashMap<u8, f32>,
    grenade_incoming_cd: HashMap<u8, f32>,
    searching_cd: HashMap<u8, f32>,
}

impl SquadVocalCooldowns {
    fn tick_down(&mut self, dt: f32) {
        for map in [
            &mut self.heard_squad_cd,
            &mut self.grenade_incoming_cd,
            &mut self.searching_cd,
        ] {
            map.retain(|_, cd| {
                *cd = (*cd - dt).max(0.0);
                *cd > 0.0
            });
        }
    }
}

/// Bundled NPC AI state, budgets, optional cross-plugin writers, and tick locals (15 fields `<= 16`).
#[derive(SystemParam)]
pub struct NpcAiStateParams<'w, 's> {
    profiles: Option<Res<'w, NpcProfileRegistry>>,
    spatial: Option<ResMut<'w, NpcSpatialIndex>>,
    metrics: Option<ResMut<'w, NpcAiMetrics>>,
    acoustic_bus: Option<ResMut<'w, AiAcousticBus>>,
    nav_budget: Option<Res<'w, NpcNavBudget>>,
    cover_budget: Option<Res<'w, CoverQueryBudget>>,
    block_sets: Option<MessageWriter<'w, BlockSetRequest>>,
    med_damage: Option<MessageWriter<'w, PlayerMedicalDamageEvent>>,
    blast_cursor: Local<'s, MessageCursor<BlastWaveNotification>>,
    tick_counter: Local<'s, u32>,
    prev_player_pos: Local<'s, HashMap<PlayerSession, glam::DVec3>>,
    prev_player_fire_seq: Local<'s, HashMap<PlayerSession, u16>>,
    player_muzzle_flash_s: Local<'s, HashMap<PlayerSession, f32>>,
    squad_grenade_cd: Local<'s, HashMap<u8, f32>>,
    squad_vocal_cds: Local<'s, SquadVocalCooldowns>,
}

#[derive(Clone, Copy)]
struct PlayerTargetSnap {
    entity: Entity,
    session: PlayerSession,
    pos: glam::DVec3,
    vel: glam::Vec3,
    crouching: bool,
    horiz_speed_mps: f32,
    muzzle_flash_active: bool,
    flashlight_active: bool,
}

#[derive(Clone, Copy)]
struct FlashlightBeamInfo {
    eye_pos: glam::DVec3,
    mc_yaw_deg: f32,
    mc_pitch_deg: f32,
    foot_pos: glam::DVec3,
}

struct Phase1SharedCtx<'a> {
    tick: u32,
    dt: f32,
    vision: VisionContext<'a>,
    tick_broken: Option<&'a HashSet<[i32; 3]>>,
    spatial: &'a NpcSpatialIndex,
    hazards: &'a NavHazardField,
    sounds: &'a [AiSoundEvent],
    bullets: &'a [BulletWhizSegment],
    players: &'a [PlayerTargetSnap],
    flashlights: &'a [FlashlightBeamInfo],
    nav_budget: &'a NpcNavBudget,
    cover_budget: &'a CoverQueryBudget,
    optical_rays_used: AtomicU32,
    squad_grenade_locked_mask: u32,
}

impl Phase1SharedCtx<'_> {
    fn try_reserve_optical_rays(&self, count: u32) -> bool {
        if count == 0 {
            return true;
        }
        self.optical_rays_used
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                let next = cur.saturating_add(count);
                (next <= MAX_OPTICAL_RAYS_PER_TICK).then_some(next)
            })
            .is_ok()
    }
}

struct NpcPhase1Input<'a> {
    entity: Entity,
    npc_id: u32,
    team_id: u8,
    pos: glam::DVec3,
    yaw_rad: f32,
    lod_tier: AiLodTier,
    weapon_preset: NpcWeaponPreset,
    role: NpcAiRole,
    profile: &'a NpcBrainProfile,
    alerted: bool,
    home_pos: glam::DVec3,
    patrol_target: Option<glam::DVec3>,
    patrol_wait_s: f32,
    patrol_scan_yaw: f32,
    hide_timer_s: f32,
    took_damage_this_tick: bool,
    reload_timer_s: f32,
    mag_rounds: u8,
    burst_pause_s: f32,
    strafe_sign: f32,
    blinded_s: f32,
    rng_state: u32,
    med_speed_mult: f32,
    is_limping: bool,
    can_sprint: bool,
    bleeding: bool,
    low_vital_hp: bool,
    best_med_action: Option<ActiveNpcMedAction>,
    active_med: Option<ActiveNpcMedAction>,
    active_throw: Option<ActiveNpcGrenadeThrow>,
    frag_count: u8,
    smoke_count: u8,
    grenade_cooldown_s: f32,
    perception: NpcPerceptionState,
    nav: NpcNavState,
    cover: NpcCoverState,
    brain: NpcBrainState,
}

struct NpcTickDecision {
    entity: Entity,
    lod_tier: AiLodTier,
    state: TacticalState,
    state_commit_s: f32,
    beliefs: BeliefMap,
    suppression_01: f32,
    last_suppression_dir: glam::Vec3,
    last_ray_check_tick: u32,
    primary_threat: Option<ThreatBelief>,
    has_direct_los: bool,
    acquisition_speed_mult: f32,
    illuminated_in_dark: Option<bool>,
    flash_source_pos: Option<glam::DVec3>,
    in_dark_env: bool,
    cover: NpcCoverState,
    nav_path: Option<NavPath>,
    active_waypoint: Option<NavWaypoint>,
    desired_vel_xz: glam::Vec2,
    actively_steering: bool,
    desired_yaw_rad: f32,
    yaw_turn_rate: f32,
    wants_sprint: bool,
    wants_crouch: bool,
    tucked_in_cover: bool,
    wants_aim: bool,
    wants_fire: bool,
    suppressive_fire: bool,
    suppressive_smoke: bool,
    fire_target_pos: Option<glam::DVec3>,
    start_throw: Option<ActiveNpcGrenadeThrow>,
    start_med: Option<ActiveNpcMedAction>,
    cancel_med: bool,
    patrol_target: Option<glam::DVec3>,
    patrol_wait_s: f32,
    patrol_scan_yaw: f32,
    search_waypoints: Vec<glam::DVec3>,
    drop_alert: bool,
    strafe_sign: f32,
    rng_state: u32,
    nearby_allies_count: u8,
    heard_sound_kind: Option<AiSoundKind>,
    evade_goal: Option<glam::DVec3>,
    evade_latch_s: f32,
}

#[derive(Clone, Copy)]
struct PendingNpcMeleeHit {
    target: Entity,
    dir: glam::Vec3,
    damage: f32,
    attacker_pos: glam::DVec3,
    attacker_team_id: u8,
}

fn default_profile_registry() -> &'static NpcProfileRegistry {
    static FALLBACK: OnceLock<NpcProfileRegistry> = OnceLock::new();
    FALLBACK.get_or_init(NpcProfileRegistry::default)
}

#[inline]
fn next_rng_u32(state: &mut u32) -> u32 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    if x == 0 {
        x = 0xA341_316C;
    }
    *state = x;
    x
}

#[inline]
fn next_rng_f32(state: &mut u32) -> f32 {
    ((next_rng_u32(state) >> 8) as f32) / ((1_u32 << 24) as f32)
}

#[inline]
fn range_rng_f32(state: &mut u32, lo: f32, hi: f32) -> f32 {
    lo + (hi - lo) * next_rng_f32(state)
}

fn evaluate_immediate_hazards(
    pos: glam::DVec3,
    hazards: &NavHazardField,
) -> (f64, bool, bool, Option<(glam::DVec3, glam::DVec3)>) {
    let mut nearest_grenade_m = f64::INFINITY;
    let mut best_escape_vec = glam::DVec3::ZERO;
    let mut primary_hazard_pos = glam::DVec3::ZERO;
    let mut hazard_priority = 0_u8;

    for &(gpos, _) in &hazards.grenade_centers {
        if !gpos.is_finite() {
            continue;
        }
        let d = pos.distance(gpos);
        if d.is_finite() && d < nearest_grenade_m {
            nearest_grenade_m = d;
            if d < GRENADE_EVADE_RADIUS_M {
                let away = glam::DVec3::new(pos.x - gpos.x, 0.0, pos.z - gpos.z);
                best_escape_vec = if away.length_squared() > 1e-4 {
                    away.normalize()
                } else {
                    glam::DVec3::X
                };
                primary_hazard_pos = gpos;
                hazard_priority = 3;
            }
        }
    }

    let mut in_fire = false;
    for &(fpos, radius) in &hazards.fire_centers {
        if !fpos.is_finite() || !radius.is_finite() || (pos.y - fpos.y).abs() > 2.5 {
            continue;
        }
        let safe_r = f64::from(radius.max(0.5)) + 1.35;
        let dx = pos.x - fpos.x;
        let dz = pos.z - fpos.z;
        if dx * dx + dz * dz <= safe_r * safe_r {
            in_fire = true;
            if hazard_priority < 2 {
                let away = glam::DVec3::new(dx, 0.0, dz);
                best_escape_vec = if away.length_squared() > 1e-4 {
                    away.normalize()
                } else {
                    glam::DVec3::Z
                };
                primary_hazard_pos = fpos;
                hazard_priority = 2;
            }
        }
    }

    let mut in_vehicle_corridor = false;
    for &(vpos, vvel) in &hazards.moving_vehicles {
        if !vpos.is_finite() || !vvel.is_finite() || (pos.y - vpos.y).abs() > 3.5 {
            continue;
        }
        let vx = f64::from(vvel.x);
        let vz = f64::from(vvel.z);
        let speed_sq = vx * vx + vz * vz;
        if speed_sq < 0.5 * 0.5 {
            continue;
        }
        let abx = vx * 1.8;
        let abz = vz * 1.8;
        let len2 = abx * abx + abz * abz;
        let t = if len2 > 1e-6 {
            (((pos.x - vpos.x) * abx + (pos.z - vpos.z) * abz) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let cx = vpos.x + abx * t;
        let cz = vpos.z + abz * t;
        let dx = pos.x - cx;
        let dz = pos.z - cz;
        if dx * dx + dz * dz <= 2.4 * 2.4 {
            in_vehicle_corridor = true;
            if hazard_priority < 1 {
                // Dodge perpendicularly out of the moving hull corridor.
                let speed = speed_sq.sqrt();
                let perp = glam::DVec3::new(-vz / speed, 0.0, vx / speed);
                let side_dot = dx * perp.x + dz * perp.z;
                best_escape_vec = if side_dot >= 0.0 { perp } else { -perp };
                primary_hazard_pos = glam::DVec3::new(cx, vpos.y, cz);
                hazard_priority = 1;
            }
        }
    }

    let escape_hint = (hazard_priority > 0).then_some((best_escape_vec, primary_hazard_pos));
    (nearest_grenade_m, in_fire, in_vehicle_corridor, escape_hint)
}

/// Resolves a stable, walkable escape destination away from an immediate hazard (grenade/fire/vehicle).
/// Reuses the latched `prev_goal` while it remains safe and walkable so rolling grenades or adjacent
/// walls cannot flip-flop the escape vector tick-to-tick and make bots twitch in place.
fn resolve_hazard_escape_goal_with<F>(
    pos: glam::DVec3,
    escape_hint: Option<(glam::DVec3, glam::DVec3)>,
    prev_goal: Option<glam::DVec3>,
    prev_latch_s: f32,
    dt: f32,
    preferred_sign: f32,
    mut walkable: F,
) -> (Option<glam::DVec3>, f32)
where
    F: FnMut(f64, f64, f64) -> Option<f64>,
{
    let Some((away_dir, hazard_pos)) = escape_hint else {
        return (None, 0.0);
    };
    let cur_haz_d = (pos.x - hazard_pos.x).hypot(pos.z - hazard_pos.z);
    let decayed_latch = (prev_latch_s - dt.max(0.0)).max(0.0);
    if let Some(pg) = prev_goal
        && decayed_latch > 0.0
    {
        let dist_to_goal = (pg.x - pos.x).hypot(pg.z - pos.z);
        let goal_haz_d = (pg.x - hazard_pos.x).hypot(pg.z - hazard_pos.z);
        if dist_to_goal > 1.15
            && (goal_haz_d >= cur_haz_d + 1.5 || goal_haz_d >= 5.5)
            && walkable(pg.x, pg.y, pg.z).is_some()
        {
            return (Some(pg), decayed_latch);
        }
    }

    let sign = if preferred_sign < 0.0 { -1.0_f64 } else { 1.0_f64 };
    let angles_deg: [f64; 9] = [
        0.0,
        35.0 * sign,
        -35.0 * sign,
        70.0 * sign,
        -70.0 * sign,
        105.0 * sign,
        -105.0 * sign,
        140.0 * sign,
        -140.0 * sign,
    ];
    let mut best_goal: Option<glam::DVec3> = None;
    let mut best_score = f64::NEG_INFINITY;
    for &deg in &angles_deg {
        let rad = deg.to_radians();
        let (s, c) = rad.sin_cos();
        let dir = glam::DVec3::new(
            away_dir.x * c - away_dir.z * s,
            0.0,
            away_dir.x * s + away_dir.z * c,
        )
        .normalize_or(away_dir);
        let step_clear = walkable(pos.x + dir.x * 1.25, pos.y, pos.z + dir.z * 1.25).is_some();
        for &dist in &[9.5_f64, 7.5, 5.5, 4.0, 2.6] {
            let cx = pos.x + dir.x * dist;
            let cz = pos.z + dir.z * dist;
            let Some(gy) = walkable(cx, pos.y, cz) else {
                continue;
            };
            let cand_haz_d = (cx - hazard_pos.x).hypot(cz - hazard_pos.z);
            if cand_haz_d <= cur_haz_d + 0.5 && cand_haz_d < 4.5 {
                continue;
            }
            let score = cand_haz_d * 2.0 + c * 1.8 + if step_clear { 3.0 } else { 0.0 };
            if score > best_score {
                best_score = score;
                best_goal = Some(glam::DVec3::new(cx, gy, cz));
            }
            break;
        }
    }
    let chosen = best_goal.unwrap_or_else(|| pos + away_dir * 4.5);
    (Some(chosen), 1.10)
}

fn evaluate_npc_phase1(ctx: &Phase1SharedCtx<'_>, input: &NpcPhase1Input<'_>) -> NpcTickDecision {
    let mut rng = input.rng_state;
    let mut strafe_sign = input.strafe_sign;
    let mut beliefs = input.perception.beliefs.clone();
    let mut suppression_01 = input.perception.suppression_01;
    let mut last_suppression_dir = input.perception.last_suppression_dir;
    let mut last_ray_check_tick = input.perception.last_ray_check_tick;
    let mut cover = input.cover.clone();
    let mut nav_state = input.nav.clone();
    let mut patrol_target = input.patrol_target;
    let mut patrol_wait_s = input.patrol_wait_s;
    let mut patrol_scan_yaw = input.patrol_scan_yaw;
    let mut search_waypoints = input.brain.search_waypoints.clone();

    let profile = input.profile;
    let run_los = AiLodTier::should_run(ctx.tick, input.npc_id, input.lod_tier.los_stride());
    let run_brain = AiLodTier::should_run(ctx.tick, input.npc_id, input.lod_tier.brain_stride());

    // 1) Bullet-whiz suppression (always lightweight, runs every brain step).
    let (new_supp, whiz_info) = evaluate_bullet_suppression_with_source(
        input.pos,
        input.team_id,
        profile,
        ctx.bullets,
        suppression_01,
        ctx.dt,
    );
    suppression_01 = new_supp;
    if let Some((dir, shooter_team_id)) = whiz_info {
        last_suppression_dir = dir;
        let approx_pos = input.pos + (dir * 18.0).as_dvec3();
        let synth_id = ThreatTargetId::Npc(input.entity);
        // `age_and_prune` clears `direct_los` before Phase 1, so check recent visual lock too.
        let has_fresh_los = beliefs.entries.iter().any(|e| {
            e.direct_los || (e.last_visual_age_s <= 0.25 && e.confidence >= 0.90)
        });
        if !has_fresh_los {
            beliefs.upsert(ThreatBelief {
                id: synth_id,
                team_id: shooter_team_id,
                last_pos: approx_pos,
                velocity_est: glam::Vec3::ZERO,
                age_s: 0.5,
                confidence: 0.45,
                direct_los: false,
                last_visual_age_s: f32::INFINITY,
                crouching: false,
                speed_mps: 0.0,
                target_session: None,
            });
        }
    }

    // 2) Acoustic hearing across sounds (gunshots, reloads, doors, explosions, bounces, footsteps, glass breaks).
    let mut best_sound: Option<(glam::DVec3, f32, Option<Entity>, u8, AiSoundKind)> = None;
    for sound in ctx.sounds {
        let is_explosion = matches!(sound.kind, AiSoundKind::Explosion { .. });
        if !is_explosion
            && let Some(src_team) = sound.source_team_id
            && !profile.is_hostile_to(input.team_id, src_team)
        {
            continue;
        }
        if let Some((approx_pos, conf)) =
            evaluate_acoustic_hearing(&ctx.vision, input.pos, input.team_id, profile, sound)
            && best_sound.is_none_or(|(_, bc, _, _, _)| conf > bc)
        {
            best_sound = Some((
                approx_pos,
                conf,
                sound.source_entity,
                sound.source_team_id.unwrap_or(TEAM_FRIENDLY),
                sound.kind,
            ));
        }
    }
    let heard_sound_kind = best_sound.map(|(_, _, _, _, kind)| kind);
    if let Some((approx_pos, conf, src_entity, src_team, _)) = best_sound {
        let target_id = match src_entity {
            Some(ent) if ctx.players.iter().any(|p| p.entity == ent) => ThreatTargetId::Player(ent),
            Some(ent) => ThreatTargetId::Npc(ent),
            None => ThreatTargetId::Npc(input.entity),
        };
        let keep_fresher_los = beliefs
            .entries
            .iter()
            .any(|e| e.id == target_id && (e.direct_los || e.age_s < 0.35));
        if !keep_fresher_los {
            beliefs.upsert(ThreatBelief {
                id: target_id,
                team_id: src_team,
                last_pos: approx_pos,
                velocity_est: glam::Vec3::ZERO,
                age_s: 0.25,
                confidence: conf,
                direct_los: false,
                last_visual_age_s: f32::INFINITY,
                crouching: false,
                speed_mps: 0.0,
                target_session: None,
            });
        }
    }

    // 3) Spatial neighbor scan: all-team same-floor separation + squad advantage + ally intel sharing (<= 48 m).
    let mut nearby_buf: Vec<SpatialNpcRef> = Vec::with_capacity(16);
    ctx.spatial
        .query_npcs_within(input.pos, AI_SQUAD_COMMS_RANGE_M, &mut nearby_buf);
    let mut sep = glam::Vec3::ZERO;
    let mut ally_positions: Vec<glam::DVec3> = Vec::with_capacity(12);
    let mut same_floor_neighbors: Vec<glam::DVec3> = Vec::with_capacity(8);
    let mut nearby_combat_allies: u32 = 0;
    let mut nearby_allies_count: u8 = 0;
    let mut nearby_hostiles: u32 = 0;
    for other in &nearby_buf {
        if !other.alive || other.npc_id == input.npc_id {
            continue;
        }
        let dy = (input.pos.y - other.pos.y).abs();
        let dx = (input.pos.x - other.pos.x) as f32;
        let dz = (input.pos.z - other.pos.z) as f32;
        let d = dx.hypot(dz);
        if dy < 1.35 && f64::from(d) < AI_SQUAD_SEPARATION_M {
            same_floor_neighbors.push(other.pos);
            let (nx, nz) = if d > 0.02 {
                (dx / d, dz / d)
            } else {
                let h = input.npc_id.wrapping_mul(2_654_435_761) ^ other.npc_id.wrapping_mul(224_682_251);
                let ang = (h & 0xFF) as f32 * (std::f32::consts::TAU / 256.0);
                let sign = if input.npc_id < other.npc_id { 1.0 } else { -1.0 };
                (ang.cos() * sign, ang.sin() * sign)
            };
            let base_push = (1.0 - d / (AI_SQUAD_SEPARATION_M as f32)).clamp(0.0, 1.0);
            let close_boost = if d < 1.05 { 1.65 } else { 1.0 };
            sep.x += nx * base_push * close_boost;
            sep.z += nz * base_push * close_boost;
        }
        if other.team_id == input.team_id {
            ally_positions.push(other.pos);
            if (other.pos - input.pos).length_squared()
                <= VOCAL_ALLY_NEARBY_RANGE_M * VOCAL_ALLY_NEARBY_RANGE_M
            {
                nearby_allies_count = nearby_allies_count.saturating_add(1);
            }
            if f64::from(d) <= 24.0 && (other.alerted || f64::from(d) <= 12.0) {
                nearby_combat_allies += 1;
            }
            if let Some((shared_pos, shared_team, shared_age)) = other.shared_target
                && profile.is_hostile_to(input.team_id, shared_team)
            {
                beliefs.merge_ally_intel(
                    shared_pos,
                    shared_team,
                    shared_age + 0.35,
                    ThreatTargetId::Npc(other.entity),
                );
            }
        } else if profile.is_hostile_to(input.team_id, other.team_id) && f64::from(d) <= 28.0 {
            nearby_hostiles += 1;
        }
    }
    if profile.is_hostile_to(input.team_id, TEAM_FRIENDLY) {
        for p in ctx.players {
            if (p.pos - input.pos).length_squared() <= 28.0 * 28.0 {
                nearby_hostiles += 1;
            }
        }
    }
    let outnumber_ratio = ((nearby_combat_allies + 1) as f32) / (nearby_hostiles.max(1) as f32);
    // ~2/3 of the squad aggressively pushes/breaches while ~1/3 holds overwatch/cover fire.
    let designated_pusher = (input.npc_id.wrapping_add(ctx.tick / 100)) % 3 != 0
        || profile.aggression >= 0.72
        || matches!(input.role, NpcAiRole::Assault | NpcAiRole::Flanker);

    // 4) Honest optical perception across Survival players AND hostile NPCs (strict ray cap).
    let mut max_smoke_tau_seen = 0.0_f32;
    let mut direct_los_this_tick = false;
    let mut best_acq_speed_mult = 1.0_f32;
    let mut candidate_threats: Vec<(
        f64,
        ThreatTargetId,
        u8,
        Option<PlayerSession>,
        glam::Vec3,
        TargetVisualSample,
    )> = Vec::with_capacity(8);

    let max_vis_range = profile
        .perception
        .vision_range_m
        .max(input.role.detect_range_m());

    if profile.is_hostile_to(input.team_id, TEAM_FRIENDLY) {
        for p in ctx.players {
            let d2 = (p.pos - input.pos).length_squared();
            if d2.is_finite() && d2 <= max_vis_range * max_vis_range {
                candidate_threats.push((
                    d2,
                    ThreatTargetId::Player(p.entity),
                    TEAM_FRIENDLY,
                    Some(p.session),
                    p.vel,
                    TargetVisualSample {
                        pos: p.pos,
                        crouching: p.crouching,
                        muzzle_flash_active: p.muzzle_flash_active,
                        flashlight_active: p.flashlight_active,
                        speed_mps: p.horiz_speed_mps,
                    },
                ));
            }
        }
    }

    let mut hostile_npcs: Vec<SpatialNpcRef> = Vec::with_capacity(12);
    ctx.spatial.query_hostile_npcs_within(
        input.pos,
        max_vis_range,
        Some(input.entity),
        |other_team| profile.is_hostile_to(input.team_id, other_team),
        &mut hostile_npcs,
    );
    for h in hostile_npcs {
        let d2 = (h.pos - input.pos).length_squared();
        if d2.is_finite() {
            candidate_threats.push((
                d2,
                ThreatTargetId::Npc(h.entity),
                h.team_id,
                None,
                glam::Vec3::ZERO,
                TargetVisualSample {
                    pos: h.pos,
                    crouching: h.crouching,
                    muzzle_flash_active: false,
                    flashlight_active: false,
                    speed_mps: h.speed_mps,
                },
            ));
        }
    }

    candidate_threats.sort_by(|a, b| a.0.total_cmp(&b.0));
    candidate_threats.truncate(MAX_CANDIDATE_VISION_CHECKS_PER_BOT);

    for (d2, tid, t_team, t_session, t_vel, sample) in &candidate_threats {
        let dist = d2.sqrt();
        // Close physical bump detection ONLY when colliding/touching (<= 1.15 m unalerted,
        // <= 1.65 m during active CQB) OR when a moving player brushes right behind the NPC,
        // strictly blocked by solid walls AND glass panes so stationary players behind walls stay safe.
        let bump_r = if sample.speed_mps > 0.25 {
            if sample.crouching { 1.45 } else { 2.0 }
        } else if input.alerted || input.brain.state != TacticalState::Patrol {
            1.65
        } else {
            1.15
        };
        if dist <= bump_r {
            let bump_clear = ctx.vision.voxel_query.is_none_or(|q| {
                let eye = input.pos + glam::DVec3::new(0.0, 1.55, 0.0);
                let waist = input.pos + glam::DVec3::new(0.0, 0.85, 0.0);
                let cand_chest = sample.pos
                    + glam::DVec3::new(0.0, if sample.crouching { 0.76 } else { 1.08 }, 0.0);
                // Acoustic/solid ray (`count_occluding_voxels`) treats glass & doors as solid
                // walls so an NPC outside a window never magically senses someone inside.
                super::perception::count_occluding_voxels(q, eye, cand_chest, 1) == 0
                    && super::perception::count_occluding_voxels(q, waist, cand_chest, 1) == 0
            });
            let keep_stronger_belief = beliefs
                .entries
                .iter()
                .any(|e| e.id == *tid && e.confidence > 0.90 && e.age_s <= 0.16);
            if bump_clear && !keep_stronger_belief {
                beliefs.upsert(ThreatBelief {
                    id: *tid,
                    team_id: *t_team,
                    last_pos: sample.pos,
                    velocity_est: *t_vel,
                    age_s: 0.0,
                    confidence: 0.90,
                    direct_los: false,
                    last_visual_age_s: f32::INFINITY,
                    crouching: sample.crouching,
                    speed_mps: sample.speed_mps,
                    target_session: *t_session,
                });
            }
        }
        if !run_los {
            continue;
        }
        if !ctx.try_reserve_optical_rays(2) {
            break;
        }
        last_ray_check_tick = ctx.tick;
        let vis = evaluate_honest_vision(
            &ctx.vision,
            input.pos,
            input.yaw_rad,
            input.alerted,
            profile.perception.has_nvg,
            input.brain.flashlight_on,
            &profile.perception,
            sample,
        );
        if vis.smoke_tau > max_smoke_tau_seen {
            max_smoke_tau_seen = vis.smoke_tau;
        }
        if vis.visible && vis.direct_los {
            if !direct_los_this_tick {
                best_acq_speed_mult = vis.acquisition_speed_mult.clamp(0.1, 1.0);
            } else {
                best_acq_speed_mult = best_acq_speed_mult.max(vis.acquisition_speed_mult.clamp(0.1, 1.0));
            }
            direct_los_this_tick = true;
            beliefs.upsert(ThreatBelief {
                id: *tid,
                team_id: *t_team,
                last_pos: sample.pos,
                velocity_est: *t_vel,
                age_s: 0.0,
                confidence: 1.0,
                direct_los: true,
                last_visual_age_s: 0.0,
                crouching: sample.crouching,
                speed_mps: sample.speed_mps,
                target_session: *t_session,
            });
        }
    }

    // Carry forward direct_los on off-stride T0 ticks (0.05 s gap) if we already had recent visual lock.
    let primary_threat = beliefs.primary().copied();
    let has_direct_los = if run_los {
        direct_los_this_tick && primary_threat.is_some_and(|p| p.direct_los)
    } else {
        primary_threat.is_some_and(|p| p.age_s <= 0.16 && p.last_visual_age_s <= 0.16 && p.confidence >= 0.95)
    };

    // 5) Dark-environment check & 3D-pitch flashlight blinding.
    let in_dark_env = if run_los || !ctx.flashlights.is_empty() {
        is_npc_in_dark_environment(ctx.vision.voxel_query, input.pos, ctx.vision.night_darkness_01)
    } else {
        input.brain.last_in_dark_env
    };
    let mut illuminated_in_dark: Option<bool> = None;
    let mut flash_source_pos: Option<glam::DVec3> = None;
    if !ctx.flashlights.is_empty() && run_los {
        let eye_pos = input.pos + glam::DVec3::new(0.0, 1.55, 0.0);
        let mut lit = false;
        if in_dark_env {
            for beam in ctx.flashlights {
                if (beam.eye_pos - eye_pos).length_squared() > 22.0 * 22.0 {
                    continue;
                }
                if !ctx.try_reserve_optical_rays(1) {
                    break;
                }
                let has_beam_los = ctx
                    .vision
                    .voxel_query
                    .is_some_and(|q| trace_voxel_dda(q, beam.eye_pos, eye_pos).clear);
                if evaluate_flashlight_blind_on_npc_3d(
                    beam.eye_pos,
                    beam.mc_yaw_deg,
                    beam.mc_pitch_deg,
                    true,
                    input.pos,
                    input.yaw_rad,
                    true,
                    has_beam_los,
                ) {
                    lit = true;
                    flash_source_pos = Some(beam.foot_pos);
                    break;
                }
            }
        }
        illuminated_in_dark = Some(lit);
    }

    // 6) Immediate hazards + cover validation/budgeted search + grenade arc feasibility.
    let (nearest_grenade_m, in_fire_hazard, in_vehicle_corridor, evade_hint) =
        evaluate_immediate_hazards(input.pos, ctx.hazards);
    let (evade_goal, next_evade_latch_s) = resolve_hazard_escape_goal_with(
        input.pos,
        evade_hint,
        input.brain.evade_goal,
        input.brain.evade_latch_s,
        ctx.dt,
        strafe_sign,
        |x, ref_y, z| is_tile_walkable(ctx.vision.voxel_query, x, ref_y, z),
    );

    let threat_pos = primary_threat.map(|p| {
        if has_direct_los {
            p.last_pos
        } else {
            beliefs.predicted_lkp(p.id).unwrap_or(p.last_pos)
        }
    });
    let threat_dist_m = threat_pos.map_or(f64::INFINITY, |tp| {
        (tp.x - input.pos.x).hypot(tp.z - input.pos.z)
    });
    let (pref_min, pref_max) = input.role.preferred_range_m(input.weapon_preset);
    let pref_mid = (pref_min + pref_max) * 0.5;

    if let (Some(slot), Some(tp)) = (cover.slot, threat_pos)
        && !is_cover_valid(&slot, tp, ctx.tick_broken)
    {
        cover.slot = None;
        cover.peek_active = false;
        cover.peek_side = 0;
        cover.hit_while_peeking = false;
    }

    if run_brain
        && cover.slot.is_none()
        && cover.search_cooldown_s <= 0.0
        && let (Some(q), Some(tp)) = (ctx.vision.voxel_query, threat_pos)
        && ctx.cover_budget.try_claim_search()
    {
        if let Some((slot, _rays)) = find_cover_slot(q, input.pos, tp, &ally_positions, pref_mid) {
            cover.slot = Some(slot);
            cover.search_cooldown_s = 1.6;
        } else {
            cover.search_cooldown_s = 2.4;
        }
    }

    let exhausted_cover_peeks = cover.slot.is_some_and(|s| {
        if s.peek_kind == CoverPeekKind::None {
            return true;
        }
        let single_side = !matches!(s.peek_kind, CoverPeekKind::Both);
        single_side
            && (cover.hit_while_peeking
                || s.repeat_peek_count >= profile.max_repeat_peeks.max(1))
    });

    let med_cancel_triggered = should_cancel_med_action(
        has_direct_los,
        threat_dist_m,
        input.took_damage_this_tick,
        nearest_grenade_m,
    );
    let needs_med_action = input.best_med_action.is_some();

    let squad_grenade_locked =
        (ctx.squad_grenade_locked_mask & (1_u32 << u32::from(input.team_id.min(31)))) != 0;
    let can_consider_throw = input.active_throw.is_none()
        && input.grenade_cooldown_s <= 0.0
        && !squad_grenade_locked
        && input.reload_timer_s <= 0.0
        && input.active_med.is_none();

    let mut solved_frag_arc: Option<(glam::DVec3, glam::DVec3)> = None;
    let mut solved_smoke_arc: Option<(glam::DVec3, glam::DVec3)> = None;
    if run_brain && can_consider_throw && let Some(tp) = threat_pos {
        let throw_origin = input.pos + glam::DVec3::new(0.0, 1.45, 0.0);
        // Frag grenade: flush entrenched/hidden target or break cover stalemate.
        if input.frag_count > 0
            && (!has_direct_los || exhausted_cover_peeks)
            && primary_threat.is_some_and(|p| p.age_s < 6.0)
            && (8.0..=28.0).contains(&threat_dist_m)
            && let Some(vel) =
                solve_grenade_arc(ctx.vision.voxel_query, throw_origin, tp, &ally_positions, false)
        {
            solved_frag_arc = Some((tp, vel));
        }
        // Smoke grenade: screen retreat-to-heal, pinned-in-open survival, or flank after repeated peeks.
        if input.smoke_count > 0
            && has_direct_los
            && (needs_med_action
                || (suppression_01 >= 0.45 && cover.slot.is_none())
                || exhausted_cover_peeks)
            && threat_dist_m >= 6.0
        {
            let to_t = (tp - input.pos).with_y(0.0).normalize_or_zero();
            let smoke_pt = input.pos + to_t * (threat_dist_m * 0.45).clamp(4.5, 16.0);
            if let Some(vel) = solve_grenade_arc(
                ctx.vision.voxel_query,
                throw_origin,
                smoke_pt,
                &ally_positions,
                true,
            ) {
                solved_smoke_arc = Some((smoke_pt, vel));
            }
        }
    }

    // 7) 10-state utility selection with +0.15 hysteresis & hard EvadeHazard override.
    let utility_inputs = UtilityInputs {
        alerted: input.alerted || primary_threat.is_some(),
        has_primary: primary_threat.is_some(),
        has_direct_los,
        primary_confidence: primary_threat.map_or(0.0, |p| p.confidence),
        primary_age_s: primary_threat.map_or(99.0, |p| p.age_s),
        primary_last_visual_age_s: primary_threat.map_or(f32::INFINITY, |p| p.last_visual_age_s),
        threat_dist_m,
        pref_max_range_m: pref_max,
        has_valid_cover: cover.slot.is_some(),
        exhausted_cover_peeks,
        behind_smoke: max_smoke_tau_seen >= 0.45,
        has_weapon_ammo: input.weapon_preset != NpcWeaponPreset::None && input.mag_rounds > 0,
        is_suppressor_role: input.role == NpcAiRole::Suppressor,
        active_throw: input.active_throw.is_some(),
        can_throw_frag: solved_frag_arc.is_some(),
        can_throw_smoke: solved_smoke_arc.is_some(),
        nearest_grenade_m,
        in_fire_hazard,
        in_vehicle_corridor,
        suppression_01,
        needs_med_action,
        active_med: input.active_med.is_some(),
        bleeding: input.bleeding,
        low_vital_hp: input.low_vital_hp,
        med_cancel_triggered,
        courage: profile.courage,
        aggression: profile.aggression,
        cover_discipline: profile.cover_discipline,
        flank_willingness: profile.flank_willingness,
        outnumber_ratio,
        designated_pusher,
    };
    let (next_state, next_commit_s) = if run_brain || utility_inputs.nearest_grenade_m < GRENADE_EVADE_RADIUS_M || in_fire_hazard || in_vehicle_corridor {
        select_tactical_state(&utility_inputs, input.brain.state, input.brain.state_commit_s)
    } else {
        (input.brain.state, input.brain.state_commit_s)
    };

    // 8) State-driven goal, posture, peeking, firing, and utility intents.
    let walk_speed = profile.walk_speed_mps.max(input.role.move_speeds_mps().0 * 0.85) * input.med_speed_mult;
    let sprint_speed = profile.sprint_speed_mps.max(input.role.move_speeds_mps().1 * 0.85) * input.med_speed_mult;
    let close_cqb = threat_pos.is_some() && threat_dist_m <= 5.0;
    let allow_sprint = !input.is_limping
        && input.can_sprint
        && (!close_cqb || next_state == TacticalState::EvadeHazard);

    let to_threat_xz = threat_pos.map_or(glam::Vec3::Z, |tp| {
        glam::Vec3::new((tp.x - input.pos.x) as f32, 0.0, (tp.z - input.pos.z) as f32)
    });
    let desired_aim_yaw = angle_of_xz(to_threat_xz);

    let mut nav_goal: Option<glam::DVec3> = None;
    let mut move_speed = walk_speed;
    let mut wants_sprint = false;
    let mut wants_crouch = false;
    let mut tucked_in_cover = false;
    let mut wants_aim = false;
    let mut wants_fire = false;
    let mut suppressive_fire = false;
    let mut suppressive_smoke = false;
    let mut fire_target_pos: Option<glam::DVec3> = None;
    let mut desired_yaw_rad = input.yaw_rad;
    let mut yaw_turn_rate = AI_TURN_RATE_RAD_S;
    let mut start_throw: Option<ActiveNpcGrenadeThrow> = None;
    let mut start_med: Option<ActiveNpcMedAction> = None;
    let mut cancel_med = med_cancel_triggered && input.active_med.is_some();
    let mut drop_alert = false;

    if next_state != TacticalState::EngageFromCover {
        cover.peek_active = false;
        cover.peek_side = 0;
    }

    match next_state {
        TacticalState::Patrol => {
            search_waypoints.clear();
            if let Some(goal) = patrol_target {
                let d_xz = (goal.x - input.pos.x).hypot(goal.z - input.pos.z);
                if d_xz < 1.1 {
                    patrol_target = None;
                    patrol_wait_s = range_rng_f32(&mut rng, 2.6, 5.8);
                    patrol_scan_yaw = wrap_angle_rad(input.yaw_rad + range_rng_f32(&mut rng, -1.4, 1.4));
                } else {
                    nav_goal = Some(goal);
                    move_speed = 1.85 * input.med_speed_mult;
                    yaw_turn_rate = 3.6;
                }
            } else {
                patrol_wait_s = (patrol_wait_s - ctx.dt).max(0.0);
                desired_yaw_rad = patrol_scan_yaw;
                yaw_turn_rate = 1.6;
                if patrol_wait_s <= 0.0 && run_brain {
                    patrol_target = pick_patrol_point_rng(
                        ctx.vision.voxel_query,
                        input.home_pos,
                        input.pos,
                        &mut rng,
                    );
                    if patrol_target.is_none() {
                        patrol_wait_s = 2.0;
                    }
                }
            }
        }
        TacticalState::Investigate => {
            if let Some(tp) = threat_pos {
                let stop_dist = if outnumber_ratio >= 2.0 && threat_dist_m <= 18.0 {
                    2.5 + f64::from(input.npc_id % 3) * 0.65
                } else {
                    6.0 + f64::from(input.npc_id % 5)
                };
                wants_aim = input.weapon_preset != NpcWeaponPreset::None;
                if threat_dist_m > stop_dist {
                    nav_goal = Some(tp);
                    wants_sprint = allow_sprint && outnumber_ratio >= 2.0 && threat_dist_m > 7.5;
                    move_speed = if wants_sprint {
                        sprint_speed
                    } else {
                        walk_speed * if outnumber_ratio >= 2.0 { 0.95 } else { 0.75 }
                    };
                    desired_yaw_rad = desired_aim_yaw;
                } else if close_cqb {
                    desired_yaw_rad = desired_aim_yaw;
                } else {
                    // Stopped out: sweep left/right corners cautiously.
                    let scan = ((ctx.tick as f32) * 0.06 + (input.npc_id as f32)).sin() * 0.65;
                    desired_yaw_rad = wrap_angle_rad(desired_aim_yaw + scan);
                    yaw_turn_rate = 3.2;
                }
            }
        }
        TacticalState::EngageFromCover => {
            if let Some(tp) = threat_pos {
                desired_yaw_rad = desired_aim_yaw;
                if let Some(mut slot) = cover.slot {
                    let d_slot = (slot.stand_pos.x - input.pos.x).hypot(slot.stand_pos.z - input.pos.z);
                    let must_tuck = input.reload_timer_s > 0.0 || input.hide_timer_s > 0.0;
                    if d_slot > 1.05 && !cover.peek_active {
                        nav_goal = Some(slot.stand_pos);
                        wants_sprint = allow_sprint && d_slot > 3.0;
                        move_speed = if wants_sprint { sprint_speed } else { walk_speed };
                        if has_direct_los && input.reload_timer_s <= 0.0 {
                            wants_aim = true;
                            wants_fire = true;
                            fire_target_pos = Some(tp);
                        }
                    } else if must_tuck {
                        cover.peek_active = false;
                        cover.peek_side = 0;
                        wants_crouch = true;
                        tucked_in_cover = true;
                        if d_slot > 0.55 {
                            nav_goal = Some(slot.stand_pos);
                            move_speed = walk_speed;
                        }
                    } else if !cover.peek_active && input.burst_pause_s <= 0.0 {
                        if let Some((side, peek_pos)) = choose_next_peek(
                            &mut slot,
                            profile.max_repeat_peeks,
                            cover.hit_while_peeking,
                        ) {
                            cover.peek_active = true;
                            cover.peek_side = side;
                            cover.peek_timer_s = 1.45;
                            cover.hit_while_peeking = false;
                            if side != 0 {
                                nav_goal = Some(peek_pos);
                                move_speed = walk_speed * 0.90;
                            }
                        } else {
                            wants_crouch = true;
                            tucked_in_cover = true;
                        }
                    } else if cover.peek_active {
                        if cover.peek_timer_s <= 0.0 || cover.hit_while_peeking {
                            cover.peek_active = false;
                            cover.peek_side = 0;
                            wants_crouch = true;
                            tucked_in_cover = true;
                            nav_goal = Some(slot.stand_pos);
                        } else {
                            let peek_pos = match cover.peek_side {
                                s if s < 0 => slot.peek_left_pos.unwrap_or(slot.stand_pos),
                                s if s > 0 => slot.peek_right_pos.unwrap_or(slot.stand_pos),
                                _ => slot.stand_pos,
                            };
                            if (peek_pos.x - input.pos.x).hypot(peek_pos.z - input.pos.z) > 0.35 {
                                nav_goal = Some(peek_pos);
                                move_speed = walk_speed * 0.90;
                            }
                            wants_aim = true;
                            if has_direct_los {
                                wants_fire = true;
                                fire_target_pos = Some(tp);
                            }
                        }
                    } else {
                        wants_crouch = true;
                        tucked_in_cover = true;
                    }
                    cover.slot = Some(slot);
                } else {
                    // Open-ground role engagement fallback when no cover voxel exists nearby.
                    let dir_to = to_threat_xz.normalize_or(glam::Vec3::Z);
                    let side = glam::Vec3::new(-dir_to.z * strafe_sign, 0.0, dir_to.x * strafe_sign);
                    match input.role {
                        NpcAiRole::Assault => {
                            if !has_direct_los || threat_dist_m > pref_max {
                                nav_goal = Some(tp + (side * 3.5 - dir_to * 4.0).as_dvec3());
                                wants_sprint = allow_sprint;
                                move_speed = if wants_sprint { sprint_speed } else { walk_speed };
                            } else if threat_dist_m > pref_min {
                                nav_goal = Some(input.pos + (dir_to * 3.0 + side * 2.5).as_dvec3());
                            } else {
                                nav_goal = Some(input.pos + (side * 3.2).as_dvec3());
                                move_speed = walk_speed * 0.88;
                            }
                        }
                        NpcAiRole::Suppressor => {
                            if threat_dist_m < pref_min {
                                nav_goal = Some(input.pos + (-dir_to * 4.5 + side * 2.4).as_dvec3());
                            } else if threat_dist_m > pref_max {
                                nav_goal = Some(input.pos + (dir_to * 5.0 + side * 1.5).as_dvec3());
                            } else if input.burst_pause_s > 0.15 {
                                nav_goal = Some(input.pos + (side * 3.0).as_dvec3());
                                move_speed = walk_speed * 0.85;
                            } else {
                                wants_crouch = has_direct_los;
                            }
                        }
                        NpcAiRole::Flanker => {
                            let flank_vec = (dir_to * 0.42 + side * 0.91).normalize_or(side);
                            nav_goal = Some(input.pos + (flank_vec * 5.5).as_dvec3());
                            wants_sprint = allow_sprint && (!has_direct_los || threat_dist_m > pref_max);
                            move_speed = if wants_sprint { sprint_speed } else { walk_speed * 1.08 };
                        }
                        NpcAiRole::Marksman => {
                            if threat_dist_m < pref_min {
                                nav_goal = Some(input.pos + (-dir_to * 6.5 + side * 3.0).as_dvec3());
                                wants_sprint = allow_sprint;
                                move_speed = if wants_sprint { sprint_speed } else { walk_speed };
                            } else if input.burst_pause_s > 0.25 {
                                nav_goal = Some(input.pos + (side * 3.2).as_dvec3());
                                move_speed = walk_speed * 0.82;
                            } else {
                                wants_crouch = has_direct_los;
                            }
                        }
                    }
                    wants_aim = input.weapon_preset != NpcWeaponPreset::None && input.reload_timer_s <= 0.0;
                    if has_direct_los && wants_aim {
                        wants_fire = true;
                        fire_target_pos = Some(tp);
                    }
                }
            }
        }
        TacticalState::FlankReposition => {
            if let Some(tp) = threat_pos {
                let to_self = glam::Vec3::new(
                    (input.pos.x - tp.x) as f32,
                    0.0,
                    (input.pos.z - tp.z) as f32,
                )
                .normalize_or(glam::Vec3::NEG_Z);
                let breach_rush = (outnumber_ratio >= 2.0 && designated_pusher)
                    || profile.aggression >= 0.78;
                let goal = if breach_rush {
                    // Coordinated CQB breach: collapse directly onto target with angular fan so
                    // multiple rushers pinch from different angles instead of stacking on one voxel.
                    let fan_slot = ((input.npc_id % 5) as f32) - 2.0;
                    let fan_angle = fan_slot * 0.38;
                    let breach_dir = rotate_xz(to_self, fan_angle);
                    let breach_dist = (2.4 + (input.npc_id % 3) as f32 * 0.85).clamp(2.4, 4.4);
                    tp + (breach_dir * breach_dist).as_dvec3()
                } else {
                    // 35°..80° flank arc around target LKP.
                    let flank_angle =
                        strafe_sign * (0.61 + 0.78 * profile.flank_willingness.clamp(0.0, 1.0));
                    let flank_dir = rotate_xz(to_self, flank_angle);
                    let flank_dist = pref_mid.clamp(8.0, 26.0) as f32;
                    tp + (flank_dir * flank_dist).as_dvec3()
                };
                nav_goal = Some(goal);
                wants_sprint = allow_sprint && (!breach_rush || threat_dist_m > 5.5);
                move_speed = if wants_sprint { sprint_speed } else { walk_speed };
                desired_yaw_rad = if has_direct_los || close_cqb || (breach_rush && threat_dist_m < 9.0) {
                    desired_aim_yaw
                } else {
                    angle_of_xz(glam::Vec3::new(
                        (goal.x - input.pos.x) as f32,
                        0.0,
                        (goal.z - input.pos.z) as f32,
                    ))
                };
                if (has_direct_los || close_cqb || (breach_rush && threat_dist_m < 9.0))
                    && input.weapon_preset != NpcWeaponPreset::None
                    && input.reload_timer_s <= 0.0
                {
                    wants_aim = true;
                    if has_direct_los {
                        wants_fire = true;
                        fire_target_pos = Some(tp);
                    }
                }
            }
        }
        TacticalState::SuppressLkp => {
            if let Some(tp) = threat_pos {
                desired_yaw_rad = desired_aim_yaw;
                wants_aim = input.weapon_preset != NpcWeaponPreset::None && input.reload_timer_s <= 0.0;
                wants_crouch = cover.slot.is_none();
                if wants_aim {
                    wants_fire = true;
                    suppressive_fire = true;
                    suppressive_smoke = max_smoke_tau_seen >= 0.45;
                    fire_target_pos = Some(tp);
                }
            }
        }
        TacticalState::FlushUtility => {
            if let Some(th) = input.active_throw {
                desired_yaw_rad = angle_of_xz(glam::Vec3::new(
                    (th.target_pos.x - input.pos.x) as f32,
                    0.0,
                    (th.target_pos.z - input.pos.z) as f32,
                ));
            } else if let Some((target_pos, launch_vel)) = solved_smoke_arc {
                desired_yaw_rad = angle_of_xz(glam::Vec3::new(
                    (target_pos.x - input.pos.x) as f32,
                    0.0,
                    (target_pos.z - input.pos.z) as f32,
                ));
                start_throw = Some(ActiveNpcGrenadeThrow {
                    is_smoke: true,
                    elapsed_s: 0.0,
                    duration_s: GRENADE_THROW_DURATION_S,
                    target_pos,
                    launch_vel,
                    released: false,
                });
            } else if let Some((target_pos, launch_vel)) = solved_frag_arc {
                desired_yaw_rad = angle_of_xz(glam::Vec3::new(
                    (target_pos.x - input.pos.x) as f32,
                    0.0,
                    (target_pos.z - input.pos.z) as f32,
                ));
                start_throw = Some(ActiveNpcGrenadeThrow {
                    is_smoke: false,
                    elapsed_s: 0.0,
                    duration_s: GRENADE_THROW_DURATION_S,
                    target_pos,
                    launch_vel,
                    released: false,
                });
            }
        }
        TacticalState::EvadeHazard => {
            cancel_med = input.active_med.is_some();
            if let Some(goal) = evade_goal {
                nav_goal = Some(goal);
                wants_sprint = allow_sprint;
                move_speed = if wants_sprint { sprint_speed } else { walk_speed };
                desired_yaw_rad = angle_of_xz(glam::Vec3::new(
                    (goal.x - input.pos.x) as f32,
                    0.0,
                    (goal.z - input.pos.z) as f32,
                ));
            }
        }
        TacticalState::SuppressedPinned => {
            wants_crouch = true;
            tucked_in_cover = true;
            if let Some(slot) = cover.slot {
                if (slot.stand_pos.x - input.pos.x).hypot(slot.stand_pos.z - input.pos.z) > 1.0 {
                    nav_goal = Some(slot.stand_pos);
                    wants_sprint = allow_sprint;
                    move_speed = if wants_sprint { sprint_speed } else { walk_speed };
                    wants_crouch = false;
                    tucked_in_cover = false;
                }
            } else if last_suppression_dir.length_squared() > 1e-4 {
                let side = glam::Vec3::new(
                    -last_suppression_dir.z * strafe_sign,
                    0.0,
                    last_suppression_dir.x * strafe_sign,
                );
                let away = (-last_suppression_dir * 0.45 + side * 0.89).normalize_or(side);
                nav_goal = Some(input.pos + (away * 5.0).as_dvec3());
                move_speed = walk_speed * 0.85;
            }
            desired_yaw_rad = desired_aim_yaw;
        }
        TacticalState::RetreatAndHeal => {
            if let Some(slot) = cover.slot {
                let d_slot = (slot.stand_pos.x - input.pos.x).hypot(slot.stand_pos.z - input.pos.z);
                if d_slot > 1.05 {
                    nav_goal = Some(slot.stand_pos);
                    wants_sprint = allow_sprint;
                    move_speed = if wants_sprint { sprint_speed } else { walk_speed };
                } else {
                    wants_crouch = true;
                    tucked_in_cover = true;
                    if !cancel_med && input.active_med.is_none() {
                        start_med = input.best_med_action;
                    }
                }
            } else if has_direct_los && let Some(tp) = threat_pos {
                let away = glam::DVec3::new(input.pos.x - tp.x, 0.0, input.pos.z - tp.z)
                    .normalize_or(glam::DVec3::NEG_Z);
                nav_goal = Some(input.pos + away * 10.0);
                wants_sprint = allow_sprint;
                move_speed = if wants_sprint { sprint_speed } else { walk_speed };
            } else {
                wants_crouch = true;
                tucked_in_cover = true;
                if !cancel_med && input.active_med.is_none() {
                    start_med = input.best_med_action;
                }
            }
            desired_yaw_rad = desired_aim_yaw;
        }
        TacticalState::SearchLkp => {
            wants_aim = input.weapon_preset != NpcWeaponPreset::None;
            if search_waypoints.is_empty() && let Some(tp) = threat_pos {
                let perp = glam::DVec3::new(
                    f64::from(-to_threat_xz.z),
                    0.0,
                    f64::from(to_threat_xz.x),
                )
                .normalize_or(glam::DVec3::X);
                search_waypoints.push(tp);
                search_waypoints.push(tp + perp * 4.5);
                search_waypoints.push(tp - perp * 4.5);
            }
            if let Some(&wp) = search_waypoints.first() {
                if (wp.x - input.pos.x).hypot(wp.z - input.pos.z) < 1.35 {
                    search_waypoints.remove(0);
                    if search_waypoints.is_empty()
                        && primary_threat.is_some_and(|p| p.age_s > profile.perception.memory_s * 0.75)
                    {
                        drop_alert = true;
                    }
                } else {
                    nav_goal = Some(wp);
                    move_speed = walk_speed * 0.80;
                    desired_yaw_rad = if close_cqb {
                        desired_aim_yaw
                    } else {
                        angle_of_xz(glam::Vec3::new(
                            (wp.x - input.pos.x) as f32,
                            0.0,
                            (wp.z - input.pos.z) as f32,
                        ))
                    };
                }
            }
        }
    }

    // 9) Budgeted 3D voxel A* solve + path cache advance + steering.
    let mut active_waypoint: Option<NavWaypoint> = None;
    let mut desired_vel_xz = glam::Vec2::ZERO;
    let mut actively_steering = false;

    if let Some(goal) = nav_goal {
        let goal_dist = (goal.x - input.pos.x).hypot(goal.z - input.pos.z);
        if goal_dist > 1.5
            && !is_path_cache_valid(&nav_state, goal)
            && let Some(q) = ctx.vision.voxel_query
            && ctx.nav_budget.try_claim_solve()
        {
            let max_exp = MAX_EXPANSIONS_PER_SOLVE.min(ctx.nav_budget.remaining_expansions());
            if let Some((path, used)) = solve_voxel_astar(q, input.pos, goal, ctx.hazards, max_exp) {
                ctx.nav_budget.record_expansions(used);
                nav_state.path = Some(path);
            }
        }
        active_waypoint = advance_nav_path(&mut nav_state, input.pos, ctx.dt);
        let steer_target = active_waypoint.map_or(goal, |wp| wp.pos);
        // If another bot directly blocks our narrow corridor/doorway path within 1.25 m, add a
        // deterministic tangent sidestep and ease speed slightly instead of wedging into their back.
        let to_wp = glam::Vec3::new(
            (steer_target.x - input.pos.x) as f32,
            0.0,
            (steer_target.z - input.pos.z) as f32,
        )
        .normalize_or_zero();
        let mut choke_sep = sep;
        let mut choke_speed_mult = 1.0_f32;
        if to_wp.length_squared() > 0.5 {
            for &npos in &same_floor_neighbors {
                let rel = glam::Vec3::new(
                    (npos.x - input.pos.x) as f32,
                    0.0,
                    (npos.z - input.pos.z) as f32,
                );
                let nd = rel.length();
                if nd > 0.02 && nd < 1.25 && (rel / nd).dot(to_wp) > 0.62 {
                    let side_sign = if input.npc_id % 2 == 0 { 1.0 } else { -1.0 };
                    let tangent = glam::Vec3::new(-to_wp.z * side_sign, 0.0, to_wp.x * side_sign);
                    choke_sep += tangent * 0.85;
                    choke_speed_mult = choke_speed_mult.min(0.55);
                }
            }
        }
        let steer = compute_steering_velocity(
            ctx.vision.voxel_query,
            input.pos,
            steer_target,
            move_speed * choke_speed_mult,
            choke_sep,
            strafe_sign,
        );
        if steer.length_squared() >= 0.04 {
            desired_vel_xz = glam::Vec2::new(steer.x, steer.z);
            actively_steering = true;
            if next_state == TacticalState::Patrol
                || next_state == TacticalState::EvadeHazard
                || (next_state == TacticalState::FlankReposition && !has_direct_los && !close_cqb)
            {
                desired_yaw_rad = angle_of_xz(steer);
            }
        } else if next_state == TacticalState::Patrol {
            patrol_target = None;
            patrol_wait_s = 0.8;
            strafe_sign = -strafe_sign;
        }
    } else if sep.length_squared() >= 0.40
        && !tucked_in_cover
        && input.active_med.is_none()
        && input.active_throw.is_none()
    {
        // Step clear when teammates push behind us in a doorway/stairwell choke point.
        let yield_goal = input.pos + (sep.normalize_or_zero() * 1.4).as_dvec3();
        let steer = compute_steering_velocity(
            ctx.vision.voxel_query,
            input.pos,
            yield_goal,
            walk_speed * 0.70,
            glam::Vec3::ZERO,
            strafe_sign,
        );
        if steer.length_squared() >= 0.04 {
            desired_vel_xz = glam::Vec2::new(steer.x, steer.z);
            actively_steering = true;
        }
    }

    if input.blinded_s > 0.35 {
        wants_crouch = true;
        wants_sprint = false;
        desired_vel_xz *= 0.45;
    }

    NpcTickDecision {
        entity: input.entity,
        lod_tier: input.lod_tier,
        state: next_state,
        state_commit_s: next_commit_s,
        beliefs,
        suppression_01,
        last_suppression_dir,
        last_ray_check_tick,
        primary_threat,
        has_direct_los,
        acquisition_speed_mult: best_acq_speed_mult,
        illuminated_in_dark,
        flash_source_pos,
        in_dark_env,
        cover,
        nav_path: nav_state.path,
        active_waypoint,
        desired_vel_xz,
        actively_steering,
        desired_yaw_rad,
        yaw_turn_rate,
        wants_sprint,
        wants_crouch,
        tucked_in_cover,
        wants_aim,
        wants_fire,
        suppressive_fire,
        suppressive_smoke,
        fire_target_pos,
        start_throw,
        start_med,
        cancel_med,
        patrol_target,
        patrol_wait_s,
        patrol_scan_yaw,
        search_waypoints,
        drop_alert,
        strafe_sign,
        rng_state: rng,
        nearby_allies_count,
        heard_sound_kind,
        evade_goal,
        evade_latch_s: next_evade_latch_s,
    }
}

fn pick_patrol_point_rng(
    query: Option<&McrsWorldVoxelQuery<'_>>,
    home: glam::DVec3,
    current: glam::DVec3,
    rng: &mut u32,
) -> Option<glam::DVec3> {
    for _ in 0..8 {
        let ang = f64::from(range_rng_f32(rng, 0.0, std::f32::consts::TAU));
        let dist = f64::from(range_rng_f32(rng, 5.5, 15.0));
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

fn run_phase1_parallel(
    ctx: &Phase1SharedCtx<'_>,
    inputs: &[NpcPhase1Input<'_>],
) -> (Vec<NpcTickDecision>, usize) {
    let worker_threads = phase1_worker_thread_count(inputs.len());
    if worker_threads <= 1 {
        let decisions = inputs.iter().map(|inp| evaluate_npc_phase1(ctx, inp)).collect();
        return (decisions, 1);
    }
    let chunk_size = inputs.len().div_ceil(worker_threads);
    let mut decisions = Vec::with_capacity(inputs.len());
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(worker_threads);
        for chunk in inputs.chunks(chunk_size) {
            handles.push(scope.spawn(move || {
                chunk
                    .iter()
                    .map(|inp| evaluate_npc_phase1(ctx, inp))
                    .collect::<Vec<_>>()
            }));
        }
        for handle in handles {
            if let Ok(part) = handle.join() {
                decisions.extend(part);
            }
        }
    });
    (decisions, worker_threads)
}

#[allow(clippy::too_many_arguments)]
fn broadcast_npc_vocal_event(
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    peer_positions: &[(PlayerSession, glam::DVec3)],
    npc: &RagdollNpc,
    vocal_kind: u8,
    intensity_q: u8,
    range_m: f64,
) -> bool {
    if peer_positions.is_empty() {
        return false;
    }
    let msg = ServerMessage::PlayerVocalEvent(PlayerVocalEventMsg {
        entity_id: tagged_npc_net_id(npc.npc_id),
        vocal_kind,
        intensity_q,
        pos: [npc.pos.x, npc.pos.y + 1.55, npc.pos.z],
    });
    broadcast_within_range(packets, npc.pos, range_m, peer_positions, &msg);
    true
}

#[allow(clippy::too_many_arguments)]
fn emit_npc_combat_vocal_in_range(
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    peer_positions: &[(PlayerSession, glam::DVec3)],
    npc: &mut RagdollNpc,
    vocal_kind: u8,
    cooldown_s: f32,
    intensity_q: u8,
    range_m: f64,
) -> bool {
    if npc.brain.vocal_cooldown_s > 0.0 || peer_positions.is_empty() {
        return false;
    }
    npc.brain.vocal_cooldown_s = cooldown_s;
    broadcast_npc_vocal_event(packets, peer_positions, npc, vocal_kind, intensity_q, range_m)
}

#[allow(clippy::too_many_arguments)]
fn emit_npc_combat_vocal(
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    peer_positions: &[(PlayerSession, glam::DVec3)],
    npc: &mut RagdollNpc,
    vocal_kind: u8,
    cooldown_s: f32,
    intensity_q: u8,
) -> bool {
    emit_npc_combat_vocal_in_range(
        packets,
        peer_positions,
        npc,
        vocal_kind,
        cooldown_s,
        intensity_q,
        VOCAL_BROADCAST_RANGE_M,
    )
}

/// Two-phase parallel tactical military AI (Phase 1 read-only across Xeon cores → Phase 2 main-thread apply):
/// - Honest vision (3D DDA, foliage, smoke, night/NVG/flashlight, weather) + acoustic hearing + bullet suppression.
/// - Multi-faction targeting (`Survival && Alive` players AND hostile NPCs via `profile.is_hostile_to`).
/// - 10-state utility brain with `+0.15` commit hysteresis & `EvadeHazard` hard interrupts.
/// - Budgeted 3D voxel A* (`OpenDoor`, `Vault1B`, `Climb2B`, hazard avoidance) and 2-stage cover/peek system.
/// - Parabolic frag/smoke grenades (`0x8000_0000 | npc_id`), real `PlayerMedicalState` self-healing,
///   CQB sidearm swap/melee bash, night/indoor flashlight blinding & discipline, and combat vocals.
#[allow(clippy::too_many_arguments)]
pub fn step_npc_tactical_ai(
    mut world_params: NpcAiWorldParams<'_, '_>,
    mut ai_params: NpcAiStateParams<'_, '_>,
    players: NpcAiPlayerQuery<'_, '_>,
    mut npcs: Query<(Entity, &mut RagdollNpc)>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    *ai_params.tick_counter = ai_params.tick_counter.wrapping_add(1);
    let tick = *ai_params.tick_counter;

    if npcs.is_empty() {
        if let Some(bus) = ai_params.acoustic_bus.as_deref_mut() {
            bus.clear();
        }
        if let Some(m) = ai_params.metrics.as_deref_mut() {
            m.total_npcs = 0;
            m.alive_npcs = 0;
            m.tier_counts = [0; 5];
            m.state_histogram = [0; 10];
            m.worker_threads_used = 1;
        }
        return;
    }

    let t0 = Instant::now();
    let dt = FIXED_TICK_DT_S;
    let dim_entity = *world_params.dimension;
    let view = world_params.world.get(dim_entity);
    let blocks_ref = world_params.blocks.as_deref();
    let tick_broken_ref = world_params.tick_broken.as_deref().map(|b| &b.0);
    let voxel_query = view
        .as_ref()
        .zip(blocks_ref)
        .map(|(dim_view, blocks)| McrsWorldVoxelQuery {
            view: dim_view,
            blocks,
            tick_broken: tick_broken_ref,
        });

    let profiles: &NpcProfileRegistry = match ai_params.profiles.as_deref() {
        Some(p) => p,
        None => default_profile_registry(),
    };

    // Tick down squad grenade/vocal lockouts & player muzzle flash timers.
    ai_params.squad_grenade_cd.retain(|_, cd| {
        *cd = (*cd - dt).max(0.0);
        *cd > 0.0
    });
    ai_params.squad_vocal_cds.tick_down(dt);
    ai_params.player_muzzle_flash_s.retain(|_, rem| {
        *rem = (*rem - dt).max(0.0);
        *rem > 0.0
    });

    // Consume accumulated acoustic events & bullet whiz segments before Phase 2 pushes NPC sounds.
    let mut tick_sounds: Vec<AiSoundEvent> = Vec::new();
    let mut tick_bullets: Vec<BulletWhizSegment> = Vec::new();
    if let Some(bus) = ai_params.acoustic_bus.as_deref_mut() {
        std::mem::swap(&mut tick_sounds, &mut bus.sounds);
        std::mem::swap(&mut tick_bullets, &mut bus.bullets);
    }
    if let Some(bursts) = world_params.blast_waves.as_deref() {
        for blast in ai_params.blast_cursor.read(bursts) {
            let r = (blast.max_radius_m * 1.5).clamp(40.0, 140.0);
            tick_sounds.push(AiSoundEvent {
                pos: blast.origin,
                kind: AiSoundKind::Explosion { radius_m: r },
                source_team_id: None,
                source_entity: None,
                base_range_m: r,
            });
        }
    }

    // Snapshot players (for LOD, Survival targeting, footsteps, muzzle flashes, 3D flashlights).
    let mut peer_positions: Vec<(PlayerSession, glam::DVec3)> = Vec::new();
    let mut peer_sessions: Vec<PlayerSession> = Vec::new();
    let mut player_positions: Vec<glam::DVec3> = Vec::new();
    let mut survival_targets: Vec<PlayerTargetSnap> = Vec::new();
    let mut active_flashlights: Vec<FlashlightBeamInfo> = Vec::new();
    let mut active_sessions: HashSet<PlayerSession> = HashSet::new();
    let mut player_sessions_by_entity: HashMap<Entity, PlayerSession> = HashMap::new();

    for (p_entity, owner, maybe_tf, gm, med, pose, weapon_rt) in &players {
        peer_sessions.push(owner.0);
        active_sessions.insert(owner.0);
        player_sessions_by_entity.insert(p_entity, owner.0);
        let Some(tf) = maybe_tf else {
            continue;
        };
        let p = glam::DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z);
        if !p.is_finite() {
            continue;
        }
        peer_positions.push((owner.0, p));
        let is_alive = med.is_none_or(|m| m.0.life_state == LifeState::Alive);
        if !is_alive {
            continue;
        }
        player_positions.push(p);
        let prev = ai_params.prev_player_pos.insert(owner.0, p);
        let vel = prev.map_or(glam::Vec3::ZERO, |old| ((p - old) / f64::from(dt)).as_vec3());
        let speed_mps = vel.x.hypot(vel.z);
        let is_survival = gm.is_some_and(|g| g.0 == GameMode::Survival);
        let crouching = matches!(
            pose,
            Some(mcrs_minecraft_pose::Pose::Crouching | mcrs_minecraft_pose::Pose::Swimming)
        );
        let flashlight_active = weapon_rt.is_some_and(|rt| {
            !rt.last_held_weapon_id.is_empty() && is_visible_flashlight_flags(rt.last_tactical_flags)
        });
        if is_survival {
            if flashlight_active {
                let eye_h = if crouching { 1.15 } else { 1.55 };
                active_flashlights.push(FlashlightBeamInfo {
                    eye_pos: p + glam::DVec3::new(0.0, eye_h, 0.0),
                    mc_yaw_deg: tf.rotation.yaw(),
                    mc_pitch_deg: tf.rotation.pitch(),
                    foot_pos: p,
                });
            }
            if let Some(rt) = weapon_rt {
                let prev_seq = ai_params.prev_player_fire_seq.insert(owner.0, rt.fire_seq);
                if prev_seq.is_some_and(|s| s != rt.fire_seq) {
                    let shot_suppressed = tick_sounds.iter().any(|ev| {
                        ev.source_entity == Some(p_entity)
                            && matches!(ev.kind, AiSoundKind::Gunshot { suppressed: true, .. })
                    });
                    if !shot_suppressed {
                        ai_params.player_muzzle_flash_s.insert(owner.0, 0.45);
                        let bus_has_shot = tick_sounds.iter().any(|ev| {
                            ev.source_entity == Some(p_entity)
                                && matches!(ev.kind, AiSoundKind::Gunshot { .. })
                        });
                        if !bus_has_shot {
                            tick_sounds.push(AiSoundEvent {
                                pos: p + glam::DVec3::new(0.0, 1.4, 0.0),
                                kind: AiSoundKind::Gunshot {
                                    suppressed: false,
                                    is_rifle: true,
                                },
                                source_team_id: Some(TEAM_FRIENDLY),
                                source_entity: Some(p_entity),
                                base_range_m: 75.0,
                            });
                        }
                    }
                }
            }
            if !crouching && speed_mps > 4.6 {
                tick_sounds.push(AiSoundEvent {
                    pos: p,
                    kind: AiSoundKind::Footstep { sprinting: true },
                    source_team_id: Some(TEAM_FRIENDLY),
                    source_entity: Some(p_entity),
                    base_range_m: 16.5,
                });
            } else if !crouching && speed_mps > 0.65 {
                tick_sounds.push(AiSoundEvent {
                    pos: p,
                    kind: AiSoundKind::Footstep { sprinting: false },
                    source_team_id: Some(TEAM_FRIENDLY),
                    source_entity: Some(p_entity),
                    base_range_m: 7.5,
                });
            }
            let muzzle_flash_active = ai_params
                .player_muzzle_flash_s
                .get(&owner.0)
                .is_some_and(|&rem| rem > 0.0);
            survival_targets.push(PlayerTargetSnap {
                entity: p_entity,
                session: owner.0,
                pos: p,
                vel,
                crouching,
                horiz_speed_mps: speed_mps,
                muzzle_flash_active,
                flashlight_active,
            });
        }
    }
    ai_params
        .prev_player_pos
        .retain(|s, _| active_sessions.contains(s));
    ai_params
        .prev_player_fire_seq
        .retain(|s, _| active_sessions.contains(s));
    ai_params
        .player_muzzle_flash_s
        .retain(|s, _| active_sessions.contains(s));

    // Check multi-faction skirmish presence for T4 EmptyMap early exit.
    let mut total_npcs = 0_usize;
    let mut alive_npcs = 0_usize;
    let mut first_ai_team: Option<u8> = None;
    let mut multi_team_skirmish = false;
    for (_, npc) in &npcs {
        total_npcs += 1;
        if !npc.is_dead() {
            alive_npcs += 1;
        }
        if npc.ai.enabled && npc.can_steer() {
            match first_ai_team {
                None => first_ai_team = Some(npc.team_id),
                Some(t) if t != npc.team_id => multi_team_skirmish = true,
                _ => {}
            }
        }
    }

    // T4 EmptyMap fast-path (~0.001 ms): 0 players AND no multi-faction NPC skirmish.
    if peer_sessions.is_empty() && !multi_team_skirmish {
        for (_, mut npc) in &mut npcs {
            npc.lod_tier = AiLodTier::EmptyMap;
            npc.ai.actively_steering = false;
            if !npc.can_steer() {
                npc.ai_flags &= NPC_AI_FLAG_DOWNED;
                npc.los_track_s = 0.0;
            }
        }
        if let Some(m) = ai_params.metrics.as_deref_mut() {
            m.total_npcs = total_npcs;
            m.alive_npcs = alive_npcs;
            m.tier_counts = [0, 0, 0, 0, total_npcs];
            m.state_histogram = [0; 10];
            m.astar_solves_last_tick = 0;
            m.astar_expansions_last_tick = 0;
            m.optical_rays_last_tick = 0;
            m.cover_searches_last_tick = 0;
            m.worker_threads_used = 1;
            m.record_tick_us(t0.elapsed().as_micros() as u64, 0);
        }
        return;
    }

    // Build hazard field (fire patches, active frag grenades, moving vehicles).
    let mut hazards = NavHazardField::default();
    if let Some(fires) = world_params.fuel_fires.as_deref() {
        for patch in &fires.patches {
            if patch.remaining_s > 0.0 {
                hazards.fire_centers.push((patch.pos, patch.radius_m));
            }
        }
    }
    if let Some(grens) = world_params.active_grenades.as_deref() {
        for g in &grens.0 {
            if !g.is_smoke {
                hazards.grenade_centers.push((g.pos, 6.5));
            }
        }
    }
    let mut vehicle_positions: Vec<glam::DVec3> = Vec::new();
    for v in &world_params.vehicles {
        vehicle_positions.push(v.chassis.pos);
        hazards
            .moving_vehicles
            .push((v.chassis.pos, v.chassis.vel.as_vec3()));
    }

    // Rebuild 8x8 m spatial index and reset per-tick atomic budgets.
    let mut spatial_entries: Vec<SpatialNpcRef> = Vec::with_capacity(total_npcs);
    for (ent, npc) in &npcs {
        let shared_target = npc
            .perception
            .beliefs
            .primary()
            .filter(|b| b.age_s < 4.5)
            .map(|b| (b.last_pos, b.team_id, b.age_s))
            .or_else(|| {
                npc.ai
                    .last_known_target
                    .filter(|_| npc.ai.last_seen_age_s < 4.5 || npc.ai.hurt_recently_s > 0.5)
                    .and_then(|p| {
                        let team = npc.brain.last_attacker_team_id.unwrap_or(TEAM_FRIENDLY);
                        (team != npc.team_id).then_some((p, team, npc.ai.last_seen_age_s))
                    })
            });
        spatial_entries.push(SpatialNpcRef {
            entity: ent,
            npc_id: npc.npc_id,
            team_id: npc.team_id,
            pos: npc.pos,
            alive: !npc.is_dead() && !npc.npc_is_downed(),
            alerted: npc.ai.alerted,
            crouching: (npc.ai_flags & NPC_AI_FLAG_CROUCHING) != 0,
            speed_mps: npc.vel.x.hypot(npc.vel.z),
            shared_target,
        });
    }
    let mut fallback_spatial = NpcSpatialIndex::default();
    if let Some(sp) = ai_params.spatial.as_deref_mut() {
        sp.clear_and_rebuild_npcs(spatial_entries);
        sp.clear_and_rebuild_vehicles(vehicle_positions);
    } else {
        fallback_spatial.clear_and_rebuild_npcs(spatial_entries);
        fallback_spatial.clear_and_rebuild_vehicles(vehicle_positions);
    }
    let spatial_ref: &NpcSpatialIndex = ai_params
        .spatial
        .as_deref()
        .unwrap_or(&fallback_spatial);

    let fallback_nav_budget = NpcNavBudget::default();
    let nav_budget = ai_params
        .nav_budget
        .as_deref()
        .unwrap_or(&fallback_nav_budget);
    nav_budget.reset_tick();

    let fallback_cover_budget = CoverQueryBudget::default();
    let cover_budget = ai_params
        .cover_budget
        .as_deref()
        .unwrap_or(&fallback_cover_budget);
    cover_budget.reset_tick();

    // Advance continuous per-NPC timers & build Phase 1 read-only input snapshots.
    let mut tier_counts = [0_usize; 5];
    let mut state_histogram = [0_usize; 10];
    let mut phase1_inputs: Vec<NpcPhase1Input<'_>> = Vec::with_capacity(alive_npcs);
    let mut newly_dead_positions: Vec<(u8, glam::DVec3)> = Vec::new();

    for (npc_entity, mut npc) in &mut npcs {
        let profile = profiles.get_or_default(&npc.profile_id);
        let chunk_loaded = view
            .as_ref()
            .is_some_and(|v| is_pos_chunk_loaded(v, npc.pos));
        let near_grenade = hazards
            .grenade_centers
            .iter()
            .any(|(gp, _)| gp.distance_squared(npc.pos) <= 18.0 * 18.0);
        let injured_or_suppressed = npc.ai.hurt_recently_s > 0.0
            || npc.perception.suppression_01 >= 0.20
            || npc.medical.any_bleeding()
            || npc.utility.active_med.is_some();

        let lod_tier = if !player_positions.is_empty() {
            classify_lod(
                npc.pos,
                &player_positions,
                chunk_loaded,
                npc.ai.alerted,
                injured_or_suppressed,
                near_grenade,
            )
        } else if multi_team_skirmish && chunk_loaded {
            AiLodTier::ActiveCqb
        } else {
            AiLodTier::EmptyMap
        };
        npc.lod_tier = lod_tier;
        tier_counts[lod_tier.index()] += 1;

        // Hurt (2.5 s per-NPC cooldown) and one-shot brief Death groans cover all damage sources.
        npc.brain.hurt_vocal_cooldown_s = (npc.brain.hurt_vocal_cooldown_s - dt).max(0.0);
        if npc.is_dead() {
            if !npc.brain.death_vocal_emitted
                && npc.corpse_age_s < 0.15
                && (npc.brain.was_alive_for_vocal || npc.ai.enabled)
            {
                npc.brain.death_vocal_emitted = true;
                // Instant CNS/crushed/obliterated corpses stay silent; intact deaths emit a brief groan.
                if !npc.is_obliterated()
                    && !matches!(
                        npc.posture,
                        NpcPosture::DeadCrushed | NpcPosture::DeadTornOpen
                    )
                {
                    broadcast_npc_vocal_event(
                        &mut packets,
                        &peer_positions,
                        &npc,
                        VOCAL_COMBAT_DEATH,
                        210,
                        VOCAL_BROADCAST_RANGE_M,
                    );
                }
            }
        } else {
            npc.brain.was_alive_for_vocal = true;
            npc.brain.death_vocal_emitted = false;
            let cur_hp = npc.medical.total_hp();
            let hp_dropped = npc
                .brain
                .last_hp_for_vocal
                .is_some_and(|prev_hp| cur_hp + 0.5 < prev_hp);
            npc.brain.last_hp_for_vocal = Some(cur_hp);
            let hurt_signal = npc.ai.hurt_recently_s >= 5.42 || hp_dropped;
            // Only conscious standing/fighting NPCs shout hurt callouts (downed bodies on the floor stay quiet).
            if hurt_signal && npc.can_steer() && npc.brain.hurt_vocal_cooldown_s <= 0.0 {
                npc.brain.hurt_vocal_cooldown_s = VOCAL_HURT_CD_S;
                broadcast_npc_vocal_event(
                    &mut packets,
                    &peer_positions,
                    &npc,
                    VOCAL_COMBAT_HURT,
                    200,
                    VOCAL_BROADCAST_RANGE_M,
                );
            }
        }

        if !npc.ai.enabled || !npc.can_steer() {
            npc.nav.active_parkour = None;
            if npc.is_dead() && npc.corpse_age_s < 0.15 {
                newly_dead_positions.push((npc.team_id, npc.pos));
            }
            npc.ai.actively_steering = false;
            npc.ai_flags &= NPC_AI_FLAG_DOWNED;
            npc.ai_ext_flags = 0;
            npc.los_track_s = 0.0;
            continue;
        }
        if !chunk_loaded || lod_tier == AiLodTier::EmptyMap {
            npc.ai.actively_steering = false;
            continue;
        }

        // Tick down continuous timers every tick regardless of LOD stride.
        let took_damage_this_tick = npc.ai.hurt_recently_s >= 5.42;
        npc.ai.last_seen_age_s = (npc.ai.last_seen_age_s + dt).min(99.0);
        npc.ai.hurt_recently_s = (npc.ai.hurt_recently_s - dt).max(0.0);
        npc.ai.hide_timer_s = (npc.ai.hide_timer_s - dt).max(0.0);
        npc.ai.fire_cooldown_s = (npc.ai.fire_cooldown_s - dt).max(0.0);
        npc.ai.burst_pause_s = (npc.ai.burst_pause_s - dt).max(0.0);
        npc.ai.reaction_timer_s = (npc.ai.reaction_timer_s - dt).max(0.0);
        npc.ai.repath_timer_s = (npc.ai.repath_timer_s - dt).max(0.0);
        npc.ai.firing_flash_s = (npc.ai.firing_flash_s - dt).max(0.0);
        npc.nav.door_cooldown_s = (npc.nav.door_cooldown_s - dt).max(0.0);
        npc.nav.parkour_cooldown_s = (npc.nav.parkour_cooldown_s - dt).max(0.0);
        npc.cover.peek_timer_s = (npc.cover.peek_timer_s - dt).max(0.0);
        npc.cover.search_cooldown_s = (npc.cover.search_cooldown_s - dt).max(0.0);
        npc.utility.grenade_cooldown_s = (npc.utility.grenade_cooldown_s - dt).max(0.0);
        npc.utility.melee_cooldown_s = (npc.utility.melee_cooldown_s - dt).max(0.0);
        npc.brain.state_commit_s = (npc.brain.state_commit_s - dt).max(0.0);
        npc.brain.vocal_cooldown_s = (npc.brain.vocal_cooldown_s - dt).max(0.0);
        npc.brain.squad_grenade_lockout_s = (npc.brain.squad_grenade_lockout_s - dt).max(0.0);
        npc.perception
            .beliefs
            .age_and_prune(dt, profile.perception.memory_s);

        if npc.ai.reload_timer_s > 0.0 {
            npc.ai.reload_timer_s = (npc.ai.reload_timer_s - dt).max(0.0);
            if npc.ai.reload_timer_s <= 0.0 {
                npc.ai.mag_rounds = npc.weapon_preset.mag_capacity();
                npc.brain.reload_duration_s = 0.0;
            }
        }

        // Dormant bots skip Phase 1 on off-stride ticks to keep 100+ bots near zero cost.
        if lod_tier == AiLodTier::Dormant
            && !AiLodTier::should_run(tick, npc.npc_id, lod_tier.brain_stride())
        {
            npc.ai.actively_steering = false;
            state_histogram[npc.brain.state.index()] += 1;
            continue;
        }

        let best_med_action = select_best_med_action(&npc.medical, &npc.utility);
        let low_vital_hp = [BodyZone::Head, BodyZone::Thorax].into_iter().any(|vz| {
            let z = npc.medical.zone(vz);
            z.max_hp > 0.0 && z.hp < z.max_hp * 0.65
        });

        phase1_inputs.push(NpcPhase1Input {
            entity: npc_entity,
            npc_id: npc.npc_id,
            team_id: npc.team_id,
            pos: npc.pos,
            yaw_rad: npc.yaw_rad,
            lod_tier,
            weapon_preset: npc.weapon_preset,
            role: npc.ai.role,
            profile,
            alerted: npc.ai.alerted,
            home_pos: npc.ai.home_pos,
            patrol_target: npc.ai.patrol_target,
            patrol_wait_s: npc.ai.patrol_wait_s,
            patrol_scan_yaw: npc.ai.patrol_scan_yaw,
            hide_timer_s: npc.ai.hide_timer_s,
            took_damage_this_tick,
            reload_timer_s: npc.ai.reload_timer_s,
            mag_rounds: npc.ai.mag_rounds,
            burst_pause_s: npc.ai.burst_pause_s,
            strafe_sign: npc.ai.strafe_sign,
            blinded_s: npc.ai.blinded_s,
            rng_state: npc.ai.rng_state,
            med_speed_mult: npc.medical.movement_speed_mult.clamp(0.25, 1.0),
            is_limping: npc.medical.limp_mode != LimpMode::None,
            can_sprint: npc.stamina.can_sprint(),
            bleeding: npc.medical.any_bleeding(),
            low_vital_hp,
            best_med_action,
            active_med: npc.utility.active_med,
            active_throw: npc.utility.active_throw,
            frag_count: npc.utility.frag_count,
            smoke_count: npc.utility.smoke_count,
            grenade_cooldown_s: npc.utility.grenade_cooldown_s,
            perception: npc.perception.clone(),
            nav: npc.nav.clone(),
            cover: npc.cover.clone(),
            brain: npc.brain.clone(),
        });
    }

    // Compute night darkness & weather mode for Phase 1 read-only VisionContext.
    let day_ticks = world_params
        .world_clocks
        .as_deref()
        .and_then(|clocks| clocks.iter().next().map(|(_, c)| c.total_ticks));
    let night_darkness_01 = compute_night_darkness_01(day_ticks);
    let weather_mode = world_params
        .weather
        .as_deref()
        .map_or(WeatherMode::Clear, ServerWeatherState::mode);

    let mut squad_grenade_locked_mask = 0_u32;
    for (&team, &cd) in ai_params.squad_grenade_cd.iter() {
        if cd > 0.0 {
            squad_grenade_locked_mask |= 1_u32 << u32::from(team.min(31));
        }
    }

    // --- PHASE 1: Parallel Read-Only Perception, Cover, A*, Utility ---
    let (decisions, worker_threads_used, phase1_us, optical_rays_last_tick) = {
        let phase1_ctx = Phase1SharedCtx {
            tick,
            dt,
            vision: VisionContext {
                voxel_query: voxel_query.as_ref(),
                env_clock: world_params.env_clock.as_deref(),
                smoke_clouds: world_params.smoke_clouds.as_deref(),
                night_darkness_01,
                weather_mode,
            },
            tick_broken: tick_broken_ref,
            spatial: spatial_ref,
            hazards: &hazards,
            sounds: &tick_sounds,
            bullets: &tick_bullets,
            players: &survival_targets,
            flashlights: &active_flashlights,
            nav_budget,
            cover_budget,
            optical_rays_used: AtomicU32::new(0),
            squad_grenade_locked_mask,
        };
        let p1_start = Instant::now();
        let (decisions, worker_threads_used) = run_phase1_parallel(&phase1_ctx, &phase1_inputs);
        let phase1_us = p1_start.elapsed().as_micros() as u64;
        let optical_rays_last_tick = phase1_ctx.optical_rays_used.load(Ordering::Relaxed);
        (decisions, worker_threads_used, phase1_us, optical_rays_last_tick)
    };
    drop(phase1_inputs);

    // --- PHASE 2: Fast Sequential Apply on Main Thread ---
    let p2_start = Instant::now();
    let mut pending_npc_melee: Vec<PendingNpcMeleeHit> = Vec::new();
    let mut man_down_announced_teams = 0_u32;

    for dec in decisions {
        let Ok((_, mut npc)) = npcs.get_mut(dec.entity) else {
            continue;
        };
        let profile = profiles.get_or_default(&npc.profile_id);
        let prev_alerted = npc.ai.alerted;
        let prev_state = npc.brain.state;

        npc.lod_tier = dec.lod_tier;
        npc.brain.state = dec.state;
        npc.brain.state_commit_s = dec.state_commit_s;
        npc.brain.evade_goal = dec.evade_goal;
        npc.brain.evade_latch_s = dec.evade_latch_s;
        npc.brain.last_in_dark_env = dec.in_dark_env;
        npc.brain.search_waypoints = dec.search_waypoints;
        npc.perception.beliefs = dec.beliefs;
        npc.perception.suppression_01 = dec.suppression_01;
        npc.perception.last_suppression_dir = dec.last_suppression_dir;
        npc.perception.last_ray_check_tick = dec.last_ray_check_tick;
        npc.cover = dec.cover;
        npc.nav.path = dec.nav_path;
        npc.ai.patrol_target = dec.patrol_target;
        npc.ai.patrol_wait_s = dec.patrol_wait_s;
        npc.ai.patrol_scan_yaw = dec.patrol_scan_yaw;
        npc.ai.strafe_sign = dec.strafe_sign;
        npc.ai.rng_state = dec.rng_state;

        state_histogram[dec.state.index()] += 1;

        // Flashlight blind adaptation.
        if let Some(lit) = dec.illuminated_in_dark {
            let _ = step_npc_flashlight_adaptation(&mut npc.ai, lit, dt);
        } else {
            let cur_lit = npc.ai.light_glare_active;
            let _ = step_npc_flashlight_adaptation(&mut npc.ai, cur_lit, dt);
        }
        if let Some(beam_foot) = dec.flash_source_pos
            && !npc.ai.alerted
        {
            npc.ai.alerted = true;
            npc.ai.last_known_target = Some(beam_foot);
            npc.ai.last_seen_age_s = 0.0;
            npc.brain.last_attacker_team_id = Some(TEAM_FRIENDLY);
        }

        // Sync primary threat & LOS tracking onto legacy NpcAiState fields for full compatibility.
        if let Some(primary) = dec.primary_threat
            && !dec.drop_alert
        {
            if !npc.ai.alerted {
                let react = npc
                    .ai
                    .range_f32(profile.perception.reaction_min_s, profile.perception.reaction_max_s);
                npc.ai.reaction_timer_s = npc.ai.reaction_timer_s.max(react);
            } else if dec.has_direct_los && npc.ai.last_seen_age_s > 1.8 {
                let react = npc.ai.range_f32(
                    profile.perception.reaction_min_s * 0.75,
                    profile.perception.reaction_max_s * 0.85,
                );
                npc.ai.reaction_timer_s = npc.ai.reaction_timer_s.max(react);
            }
            let target_changed = primary
                .target_session
                .is_some_and(|s| npc.ai.tracked_target_session.is_some_and(|prev| prev != s));
            npc.ai.tracked_target_session = primary.target_session;
            let los_dt = if dec.has_direct_los {
                dt * dec.acquisition_speed_mult.clamp(0.1, 1.0)
            } else {
                dt
            };
            npc.los_track_s = step_npc_los_track(
                npc.los_track_s,
                dec.has_direct_los && npc.ai.blinded_s <= 0.0,
                target_changed,
                los_dt,
            );
            npc.ai.alerted = true;
            npc.ai.last_known_target = Some(primary.last_pos);
            npc.brain.last_attacker_team_id = Some(primary.team_id);
            npc.ai.target_crouching = primary.crouching;
            npc.ai.target_speed_mps = primary.speed_mps;
            npc.ai.last_seen_age_s = if dec.has_direct_los {
                0.0
            } else {
                primary.age_s
            };
        } else {
            npc.los_track_s = step_npc_los_track(npc.los_track_s, false, false, dt);
            if dec.drop_alert
                || npc.perception.beliefs.entries.is_empty()
                || npc.ai.last_seen_age_s > profile.perception.memory_s
            {
                npc.ai.alerted = false;
                npc.ai.last_known_target = None;
                npc.brain.last_attacker_team_id = None;
                npc.ai.tracked_target_session = None;
                npc.los_track_s = 0.0;
                npc.ai.cover_pos = None;
                npc.cover.slot = None;
                npc.cover.peek_active = false;
                npc.ai.burst_remaining = 0;
                npc.brain.last_announced_state = None;
            }
        }
        if dec.state == TacticalState::EngageFromCover && dec.has_direct_los {
            npc.brain.last_announced_state = None;
        }
        npc.ai.cover_pos = npc.cover.slot.map(|s| s.stand_pos);

        // Active timed NPC parkour traversal (`Mantle1B` / `Vault1B` / `Climb2B`):
        // smoothly animate over the ledge instead of teleporting in 1 tick.
        if let Some(mut pk) = npc.nav.active_parkour {
            pk.elapsed_s += dt;
            let u = (pk.elapsed_s / pk.duration_s.max(0.1)).clamp(0.0, 1.0);
            let smooth = |x: f32| {
                let c = x.clamp(0.0, 1.0);
                c * c * (3.0 - 2.0 * c)
            };
            let (xz_t, y_pos) = if pk.kind == NPC_AI_EXT_PARKOUR_VAULT_1B {
                let t = smooth(u);
                let crest = pk.start_pos.y.max(pk.end_pos.y) + 0.65;
                let base_y = pk.start_pos.y + (pk.end_pos.y - pk.start_pos.y) * f64::from(t);
                let arch = f64::from((std::f32::consts::PI * u).sin()) * (crest - base_y).max(0.0);
                (t, base_y + arch)
            } else {
                // Rise up alongside the block first, then pull forward over the lip.
                let y_t = smooth((u - 0.10) / 0.60);
                let xz_t = smooth((u - 0.32) / 0.62);
                (
                    xz_t,
                    pk.start_pos.y + (pk.end_pos.y - pk.start_pos.y) * f64::from(y_t),
                )
            };
            npc.pos = glam::DVec3::new(
                pk.start_pos.x + (pk.end_pos.x - pk.start_pos.x) * f64::from(xz_t),
                y_pos,
                pk.start_pos.z + (pk.end_pos.z - pk.start_pos.z) * f64::from(xz_t),
            );
            npc.vel = glam::Vec3::ZERO;
            npc.yaw_rad = pk.facing_yaw_rad;
            npc.ai.actively_steering = false;
            npc.ai_flags &= !(NPC_AI_FLAG_CROUCHING
                | NPC_AI_FLAG_AIMING
                | NPC_AI_FLAG_FIRING
                | NPC_AI_FLAG_SPRINTING
                | NPC_AI_FLAG_RELOADING);
            npc.ai_ext_flags = (pk.kind << NPC_AI_EXT_PARKOUR_SHIFT) & NPC_AI_EXT_PARKOUR_MASK;
            npc.anim_progress = u;
            if u >= 1.0 {
                npc.pos = pk.end_pos;
                npc.nav.active_parkour = None;
                npc.nav.parkour_cooldown_s = 0.65;
                npc.ai_ext_flags = 0;
                npc.anim_progress = 0.0;
                if pk.advance_waypoint
                    && let Some(path) = npc.nav.path.as_mut()
                {
                    path.cursor = path.cursor.saturating_add(1);
                }
            } else {
                npc.nav.active_parkour = Some(pk);
            }
            continue;
        }

        // Steering velocity & yaw smoothing (preserve fresh melee/bullet knockback impulse).
        let fresh_knockback = npc.impulse.x.hypot(npc.impulse.z) > 1.2 && npc.ai.hurt_recently_s > 5.25;
        if fresh_knockback {
            npc.impulse *= (1.0 - 6.0 * dt).clamp(0.0, 1.0);
            npc.ai.actively_steering = false;
        } else if dec.actively_steering {
            npc.vel.x = dec.desired_vel_xz.x;
            npc.vel.z = dec.desired_vel_xz.y;
            npc.ai.actively_steering = true;
        } else {
            npc.vel.x *= 0.30;
            npc.vel.z *= 0.30;
            npc.ai.actively_steering = false;
        }
        npc.yaw_rad = turn_yaw_toward(npc.yaw_rad, dec.desired_yaw_rad, dec.yaw_turn_rate * dt);

        // Waypoint interaction: proactive OpenDoor (waypoint OR directly ahead) & Vault1B / Climb2B parkour.
        let mut opened_door_this_tick = false;
        if let Some(wp) = dec.active_waypoint {
            match wp.edge {
                NavEdgeKind::OpenDoor => {
                    if let Some([dx, dy, dz]) = wp.door_voxel
                        && npc.nav.door_cooldown_s <= 0.0
                        && (wp.pos.x - npc.pos.x).hypot(wp.pos.z - npc.pos.z) <= 2.4
                        && let (Some(dim_view), Some(blocks), Some(sets)) =
                            (view.as_ref(), blocks_ref, ai_params.block_sets.as_mut())
                    {
                        let _ = npc_ensure_door_open(
                            dim_view,
                            blocks,
                            dim_entity,
                            BlockPos::new(dx, dy, dz),
                            npc.pos,
                            Some(npc.team_id),
                            Some(dec.entity),
                            &peer_positions,
                            sets,
                            &mut packets,
                            ai_params.acoustic_bus.as_deref_mut(),
                        );
                        npc.nav.door_cooldown_s = 0.6;
                        opened_door_this_tick = true;
                    }
                }
                NavEdgeKind::Vault1B | NavEdgeKind::Climb2B | NavEdgeKind::StepUp1B => {
                    let trigger_r = match wp.edge {
                        NavEdgeKind::Vault1B => 2.45,
                        NavEdgeKind::Climb2B => 1.65,
                        _ => 1.35,
                    };
                    let dy = wp.pos.y - npc.pos.y;
                    let needs_climb = wp.edge != NavEdgeKind::StepUp1B || dy > 0.56;
                    if needs_climb
                        && npc.nav.parkour_cooldown_s <= 0.0
                        && (wp.pos.x - npc.pos.x).hypot(wp.pos.z - npc.pos.z) <= trigger_r
                    {
                        let (leg_cost, arm_cost) = parkour_stamina_costs(wp.edge);
                        if npc.stamina.try_consume_parkour(leg_cost, arm_cost) {
                            let (kind, duration_s) = match wp.edge {
                                NavEdgeKind::Vault1B => (NPC_AI_EXT_PARKOUR_VAULT_1B, 0.78),
                                NavEdgeKind::Climb2B => (NPC_AI_EXT_PARKOUR_CLIMB_2B, 1.45),
                                _ => (NPC_AI_EXT_PARKOUR_MANTLE_1B, 0.90),
                            };
                            let dx = wp.pos.x - npc.pos.x;
                            let dz = wp.pos.z - npc.pos.z;
                            let facing_yaw_rad = if dx * dx + dz * dz > 1e-4 {
                                (dx as f32).atan2(dz as f32)
                            } else {
                                npc.yaw_rad
                            };
                            npc.nav.active_parkour = Some(super::nav::NpcActiveParkour {
                                kind,
                                start_pos: npc.pos,
                                end_pos: wp.pos,
                                elapsed_s: 0.0,
                                duration_s,
                                facing_yaw_rad,
                                advance_waypoint: true,
                            });
                            npc.vel = glam::Vec3::ZERO;
                        }
                    }
                }
                _ => {}
            }
        }
        // Proactive closed-door detection directly ahead of moving bots (handles look-ahead waypoints & direct chase).
        if !opened_door_this_tick
            && dec.actively_steering
            && npc.nav.door_cooldown_s <= 0.0
            && dec.desired_vel_xz.length_squared() > 0.04
            && let (Some(dim_view), Some(blocks), Some(sets)) =
                (view.as_ref(), blocks_ref, ai_params.block_sets.as_mut())
        {
            let dir_xz = dec.desired_vel_xz.normalize();
            'door_probe: for dist in [0.75_f64, 1.35_f64] {
                let px = (npc.pos.x + f64::from(dir_xz.x) * dist).floor() as i32;
                let pz = (npc.pos.z + f64::from(dir_xz.y) * dist).floor() as i32;
                for y_off in [0.45_f64, 1.25_f64] {
                    let py = (npc.pos.y + y_off).floor() as i32;
                    let bpos = BlockPos::new(px, py, pz);
                    if let Ok(sid) = dim_view.block(bpos)
                        && is_openable_door_block(blocks, sid) == Some(false)
                    {
                        let _ = npc_ensure_door_open(
                            dim_view,
                            blocks,
                            dim_entity,
                            bpos,
                            npc.pos,
                            Some(npc.team_id),
                            Some(dec.entity),
                            &peer_positions,
                            sets,
                            &mut packets,
                            ai_params.acoustic_bus.as_deref_mut(),
                        );
                        npc.nav.door_cooldown_s = 0.6;
                        break 'door_probe;
                    }
                }
            }
        }

        // Stuck watchdog so bots never grind into unforeseen dynamic geometry.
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
                    npc.ai.strafe_sign = -npc.ai.strafe_sign;
                    npc.nav.path = None;
                    npc.brain.evade_goal = None;
                    npc.brain.evade_latch_s = 0.0;
                    if dec.state == TacticalState::Patrol {
                        npc.ai.patrol_target = None;
                        npc.ai.patrol_wait_s = 0.6;
                    }
                }
            }
        } else {
            npc.ai.stuck_timer_s = 0.0;
            npc.ai.last_progress_pos = npc.pos;
        }

        // CQB sidearm swap (< 10 m when primary empty/reloading) and return to primary at distance.
        let threat_dist = dec
            .primary_threat
            .map_or(f64::INFINITY, |p| (p.last_pos.x - npc.pos.x).hypot(p.last_pos.z - npc.pos.z));
        if should_swap_to_sidearm(npc.ai.mag_rounds, npc.ai.reload_timer_s, threat_dist, &npc.utility)
            && let Some(sidearm) = npc.utility.sidearm_preset
        {
            npc.weapon_preset = sidearm;
            npc.weapon_visual_id = sidearm.visual_id();
            npc.utility.using_sidearm = true;
            npc.ai.mag_rounds = sidearm.mag_capacity();
            npc.ai.reload_timer_s = 0.0;
            npc.brain.reload_duration_s = 0.0;
            npc.ai.fire_cooldown_s = npc.ai.fire_cooldown_s.max(0.25);
        } else if npc.utility.using_sidearm
            && ((dec.tucked_in_cover && threat_dist >= 10.0) || threat_dist > 14.0 || !npc.ai.alerted)
            && npc.utility.primary_preset != NpcWeaponPreset::None
        {
            let primary_w = npc.utility.primary_preset;
            let reload_dur = (AI_RELOAD_DURATION_S
                / npc.medical.weapon_mods.reload_speed_mult.clamp(0.35, 1.5))
                .clamp(1.5, 6.0);
            npc.weapon_preset = primary_w;
            npc.weapon_visual_id = primary_w.visual_id();
            npc.utility.using_sidearm = false;
            npc.ai.mag_rounds = 0;
            npc.ai.reload_timer_s = reload_dur;
            npc.brain.reload_duration_s = reload_dur;
        }

        // CQB weapon-stock melee bash (<= 2.0 m when unable to shoot).
        if dec.has_direct_los
            && can_cqb_melee_bash(
                threat_dist,
                npc.ai.mag_rounds,
                npc.ai.reload_timer_s,
                npc.utility.melee_cooldown_s,
            )
            && let Some(primary) = dec.primary_threat
        {
            let (dmg, flinch) = cqb_melee_damage_and_flinch();
            let bash_dir = glam::Vec3::new(
                (primary.last_pos.x - npc.pos.x) as f32,
                0.0,
                (primary.last_pos.z - npc.pos.z) as f32,
            )
            .normalize_or(glam::Vec3::Z);
            npc.utility.melee_cooldown_s = 1.15;
            match primary.id {
                ThreatTargetId::Player(p_ent) => {
                    if let Some(med_dmg) = ai_params.med_damage.as_mut() {
                        med_dmg.write(PlayerMedicalDamageEvent {
                            player: p_ent,
                            hit: AnatomicalHit::default_for(BodyZone::Thorax),
                            damage: dmg,
                            cause: DamageCause::BluntImpact,
                            caliber_mm: 0.0,
                            overpressure_kpa: 0.0,
                            blast_dist_m: 100.0,
                            impulse: (bash_dir * 3.0 + glam::Vec3::Y * 0.35).to_array(),
                            ballistic_wound: None,
                            shrapnel_rng_unit: None,
                        });
                    }
                    if let Some(&victim_session) = player_sessions_by_entity.get(&p_ent) {
                        send_sector0_to_player(
                            &mut packets,
                            victim_session,
                            &ServerMessage::PlayerCombatFlinch(PlayerCombatFlinchMsg {
                                attacker_id: tagged_npc_net_id(npc.npc_id),
                                dir: bash_dir.to_array(),
                                strength_01: flinch,
                                cancel_ads: true,
                            }),
                        );
                    }
                }
                ThreatTargetId::Npc(other_ent) => {
                    pending_npc_melee.push(PendingNpcMeleeHit {
                        target: other_ent,
                        dir: bash_dir,
                        damage: dmg,
                        attacker_pos: npc.pos,
                        attacker_team_id: npc.team_id,
                    });
                }
            }
        }

        // Grenade throw lifecycle (frag / smoke via spawn_npc_grenade with 0x8000_0000 | npc_id).
        if let Some(new_throw) = dec.start_throw
            && npc.utility.active_throw.is_none()
        {
            npc.utility.active_throw = Some(new_throw);
        }
        if let Some(mut th) = npc.utility.active_throw {
            th.elapsed_s += dt;
            if !th.released && th.elapsed_s >= th.duration_s * GRENADE_THROW_RELEASE_FRAC {
                th.released = true;
                let has_stock = if th.is_smoke {
                    npc.utility.smoke_count > 0
                } else {
                    npc.utility.frag_count > 0
                };
                if has_stock {
                    let eye_origin = npc.pos + glam::DVec3::new(0.0, 1.48, 0.0);
                    let throw_dir = th.launch_vel.normalize_or_zero();
                    let hand_origin = eye_origin + throw_dir * 0.30;
                    let mut live_allies: Vec<glam::DVec3> = Vec::new();
                    let mut ally_refs: Vec<SpatialNpcRef> = Vec::new();
                    spatial_ref.query_npcs_within(npc.pos, 10.0, &mut ally_refs);
                    for a in ally_refs {
                        if a.alive && a.npc_id != npc.npc_id && a.team_id == npc.team_id {
                            live_allies.push(a.pos);
                        }
                    }
                    let safe_release = is_grenade_release_clear(
                        voxel_query.as_ref(),
                        eye_origin,
                        hand_origin,
                        th.launch_vel,
                        th.is_smoke,
                        &live_allies,
                    ) && (th.is_smoke || (th.target_pos.x - npc.pos.x).hypot(th.target_pos.z - npc.pos.z) >= 7.5);
                    if safe_release {
                        let grenade_id = if th.is_smoke {
                            npc.utility.smoke_count -= 1;
                            npc.utility.smoke_id.clone()
                        } else {
                            npc.utility.frag_count -= 1;
                            npc.utility.frag_id.clone()
                        };
                        let cd = profile.grenades.throw_cooldown_s.max(12.0);
                        npc.utility.grenade_cooldown_s = cd;
                        npc.brain.squad_grenade_lockout_s = cd;
                        ai_params.squad_grenade_cd.insert(npc.team_id, cd);
                        if let (Some(active_grens), Some(next_ids)) = (
                            world_params.active_grenades.as_deref_mut(),
                            world_params.next_ids.as_deref_mut(),
                        ) {
                            let _ = spawn_npc_grenade(
                                active_grens,
                                world_params.ordnance.as_deref(),
                                next_ids,
                                &mut packets,
                                &peer_sessions,
                                Some(dec.entity),
                                npc.npc_id,
                                npc.team_id,
                                &grenade_id,
                                th.is_smoke,
                                hand_origin,
                                th.launch_vel,
                            );
                        }
                        emit_npc_combat_vocal(
                            &mut packets,
                            &peer_positions,
                            &mut npc,
                            if th.is_smoke {
                                VOCAL_COMBAT_SMOKE_OUT
                            } else {
                                VOCAL_COMBAT_GRENADE_OUT
                            },
                            4.0,
                            230,
                        );
                    } else {
                        // Abort cleanly if bot drifted behind a doorframe/ceiling or an ally stepped ahead.
                        npc.utility.grenade_cooldown_s = 2.0;
                        th.elapsed_s = th.duration_s;
                    }
                }
            }
            npc.utility.active_throw = if th.elapsed_s >= th.duration_s {
                None
            } else {
                Some(th)
            };
        }

        // Medical self-treatment lifecycle (real PlayerMedicalState + safe cancel without item loss).
        if dec.cancel_med {
            npc.utility.active_med = None;
        } else if let Some(new_med) = dec.start_med
            && npc.utility.active_med.is_none()
        {
            npc.utility.active_med = Some(new_med);
            emit_npc_combat_vocal(
                &mut packets,
                &peer_positions,
                &mut npc,
                VOCAL_COMBAT_HEALING,
                5.5,
                190,
            );
        }
        if let Some(mut act) = npc.utility.active_med {
            if dec.state == TacticalState::RetreatAndHeal && dec.tucked_in_cover {
                act.elapsed_s += dt;
                if act.elapsed_s >= act.duration_s {
                    let npc_ref = &mut *npc;
                    let _ = apply_completed_med_action(&mut npc_ref.medical, &mut npc_ref.utility, act);
                    npc_ref.utility.active_med = None;
                } else {
                    npc.utility.active_med = Some(act);
                }
            } else {
                npc.utility.active_med = None;
            }
        }

        // Firing & reloading (supports both Survival Player and hostile NPC targets).
        let npc_reload_dur_s = (AI_RELOAD_DURATION_S
            / npc.medical.weapon_mods.reload_speed_mult.clamp(0.35, 1.5))
            .clamp(1.5, 6.0);
        let busy_action = npc.utility.active_med.is_some() || npc.utility.active_throw.is_some();
        let mut crouching = dec.wants_crouch;
        let mut flags: u8 = 0;
        if dec.wants_sprint && !busy_action && dec.actively_steering && npc.vel.x.hypot(npc.vel.z) > 1.2 {
            flags |= NPC_AI_FLAG_SPRINTING;
        }
        let aiming = dec.wants_aim
            && !busy_action
            && !dec.tucked_in_cover
            && npc.weapon_preset != NpcWeaponPreset::None
            && npc.ai.reload_timer_s <= 0.0;
        let yaw_aligned = wrap_angle_rad(dec.desired_yaw_rad - npc.yaw_rad).abs() < 0.24;
        if aiming && yaw_aligned && (dec.has_direct_los || dec.suppressive_fire) {
            flags &= !NPC_AI_FLAG_SPRINTING;
            npc.ai.aim_settle_s = (npc.ai.aim_settle_s - dt).max(0.0);
        } else {
            let base_settle = profile.marksmanship.aim_settle_s.clamp(0.05, 1.5);
            let fresh_settle = npc.ai.range_f32(base_settle * 0.85, base_settle * 1.15);
            npc.ai.aim_settle_s = npc.ai.aim_settle_s.max(fresh_settle);
        }

        if aiming
            && dec.wants_fire
            && yaw_aligned
            && npc.ai.reaction_timer_s <= 0.0
            && npc.ai.aim_settle_s <= 0.0
            && npc.ai.reload_timer_s <= 0.0
            && npc.ai.burst_pause_s <= 0.0
            && npc.ai.fire_cooldown_s <= 0.0
            && let Some(raw_target_pos) = dec.fire_target_pos
        {
            if npc.ai.mag_rounds == 0 {
                npc.ai.reload_timer_s = npc_reload_dur_s;
                npc.brain.reload_duration_s = npc_reload_dur_s;
                emit_npc_combat_vocal(
                    &mut packets,
                    &peer_positions,
                    &mut npc,
                    VOCAL_COMBAT_RELOADING,
                    4.5,
                    210,
                );
            } else {
                if npc.ai.burst_remaining == 0 {
                    let (b_min, b_max) = if dec.suppressive_fire {
                        (5_u8, 8_u8)
                    } else {
                        let (r_min, r_max, _, _) = npc.ai.role.burst_profile(npc.weapon_preset);
                        (
                            profile.marksmanship.burst_min.min(r_max).max(r_min.min(profile.marksmanship.burst_min)),
                            profile.marksmanship.burst_max.max(r_min),
                        )
                    };
                    let span = b_max.saturating_sub(b_min);
                    let extra = if span > 0 {
                        (npc.ai.next_u32() % (u32::from(span) + 1)) as u8
                    } else {
                        0
                    };
                    npc.ai.burst_remaining = (b_min + extra).min(npc.ai.mag_rounds);
                    npc.ai.burst_shots_fired = 0;
                }

                // Target lead along horizontal velocity based on profile marksmanship skill.
                let lead_pos = if let Some(primary) = dec.primary_threat
                    && !dec.suppressive_fire
                    && primary.velocity_est.length_squared() > 0.25
                {
                    let dist = (raw_target_pos - npc.pos).length();
                    let lead_s =
                        ((dist / 650.0) as f32 * profile.marksmanship.target_lead_skill).clamp(0.0, 0.35);
                    raw_target_pos
                        + glam::DVec3::new(
                            f64::from(primary.velocity_est.x * lead_s),
                            0.0,
                            f64::from(primary.velocity_est.z * lead_s),
                        )
                } else {
                    raw_target_pos
                };

                let suppressive_mult = if dec.suppressive_smoke {
                    1.60
                } else if dec.suppressive_fire {
                    1.45
                } else {
                    1.0
                };
                let spread_mult = profile.marksmanship.spread_mult * suppressive_mult;
                let suppressed = profile.marksmanship.suppressed_weapon && !npc.utility.using_sidearm;

                let fired = if let Some(reg) = world_params.weapon_registry.as_deref() {
                    fire_npc_bullet(
                        &mut commands,
                        &mut packets,
                        &peer_positions,
                        reg,
                        voxel_query.as_ref(),
                        dec.entity,
                        &mut npc,
                        lead_pos,
                        crouching,
                        suppressed,
                        spread_mult,
                        dec.suppressive_fire,
                        ai_params.acoustic_bus.as_deref_mut(),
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
                        npc.brain.reload_duration_s = npc_reload_dur_s;
                        emit_npc_combat_vocal(
                            &mut packets,
                            &peer_positions,
                            &mut npc,
                            VOCAL_COMBAT_RELOADING,
                            4.5,
                            210,
                        );
                    } else if npc.ai.burst_remaining == 0 {
                        let (_, _, r_pmin, r_pmax) = npc.ai.role.burst_profile(npc.weapon_preset);
                        let p_min = profile.marksmanship.burst_pause_min_s.min(r_pmax);
                        let p_max = profile.marksmanship.burst_pause_max_s.max(p_min.max(r_pmin));
                        npc.ai.burst_pause_s = npc.ai.range_f32(p_min, p_max);
                        if npc.cover.peek_active {
                            npc.cover.peek_active = false;
                            npc.cover.peek_side = 0;
                            npc.ai.hide_timer_s = npc.ai.range_f32(0.75, 1.45);
                        } else if npc.ai.next_f32() < (0.25 + 0.30 * profile.cover_discipline) {
                            npc.ai.hide_timer_s = npc.ai.range_f32(0.75, 1.45);
                        }
                    }
                } else {
                    crouching = false;
                    npc.ai.strafe_sign = -npc.ai.strafe_sign;
                    npc.cover.peek_active = false;
                }
            }
        }

        // State-transition, unseen-sound, grenade-incoming & ally-down combat vocals (rate-limited per bot/team).
        let near_enemy_grenade = world_params.active_grenades.as_deref().is_some_and(|grens| {
            grens.0.iter().any(|g| {
                !g.is_smoke
                    && g.team_id != npc.team_id
                    && g.pos.is_finite()
                    && g.pos.distance_squared(npc.pos)
                        < GRENADE_EVADE_RADIUS_M * GRENADE_EVADE_RADIUS_M
            })
        });
        let grenade_alert = (dec.state == TacticalState::EvadeHazard && near_enemy_grenade)
            || dec.heard_sound_kind == Some(AiSoundKind::GrenadeBounce);
        if grenade_alert
            && ai_params
                .squad_vocal_cds
                .grenade_incoming_cd
                .get(&npc.team_id)
                .copied()
                .unwrap_or(0.0)
                <= 0.0
        {
            if broadcast_npc_vocal_event(
                &mut packets,
                &peer_positions,
                &npc,
                VOCAL_COMBAT_GRENADE_INCOMING,
                245,
                VOCAL_BROADCAST_RANGE_M,
            ) {
                npc.brain.vocal_cooldown_s = npc.brain.vocal_cooldown_s.max(2.5);
                ai_params
                    .squad_vocal_cds
                    .grenade_incoming_cd
                    .insert(npc.team_id, VOCAL_GRENADE_INCOMING_CD_S);
            }
        } else if !prev_alerted && npc.ai.alerted && dec.has_direct_los {
            emit_npc_combat_vocal(
                &mut packets,
                &peer_positions,
                &mut npc,
                VOCAL_COMBAT_CONTACT,
                5.5,
                220,
            );
        } else if !prev_alerted
            && npc.ai.alerted
            && !dec.has_direct_los
            && dec.heard_sound_kind.is_some()
        {
            if dec.nearby_allies_count >= 1 {
                if ai_params
                    .squad_vocal_cds
                    .heard_squad_cd
                    .get(&npc.team_id)
                    .copied()
                    .unwrap_or(0.0)
                    <= 0.0
                    && emit_npc_combat_vocal(
                        &mut packets,
                        &peer_positions,
                        &mut npc,
                        VOCAL_COMBAT_HEARD_SQUAD,
                        6.0,
                        210,
                    )
                {
                    npc.brain.last_announced_state = Some(dec.state);
                    ai_params
                        .squad_vocal_cds
                        .heard_squad_cd
                        .insert(npc.team_id, VOCAL_HEARD_SQUAD_CD_S);
                }
            } else if emit_npc_combat_vocal_in_range(
                &mut packets,
                &peer_positions,
                &mut npc,
                VOCAL_COMBAT_HEARD_SOLO,
                6.0,
                155,
                VOCAL_SOLO_MUTTER_RANGE_M,
            ) {
                npc.brain.last_announced_state = Some(dec.state);
            }
        } else if dec.state != prev_state && npc.brain.last_announced_state != Some(dec.state) {
            match dec.state {
                TacticalState::FlankReposition => {
                    npc.brain.last_announced_state = Some(dec.state);
                    emit_npc_combat_vocal(
                        &mut packets,
                        &peer_positions,
                        &mut npc,
                        VOCAL_COMBAT_FLANKING,
                        6.0,
                        200,
                    );
                }
                TacticalState::SuppressLkp => {
                    npc.brain.last_announced_state = Some(dec.state);
                    emit_npc_combat_vocal(
                        &mut packets,
                        &peer_positions,
                        &mut npc,
                        VOCAL_COMBAT_SUPPRESSING,
                        6.0,
                        215,
                    );
                }
                TacticalState::Investigate | TacticalState::SearchLkp if !dec.has_direct_los => {
                    if ai_params
                        .squad_vocal_cds
                        .searching_cd
                        .get(&npc.team_id)
                        .copied()
                        .unwrap_or(0.0)
                        <= 0.0
                        && emit_npc_combat_vocal(
                            &mut packets,
                            &peer_positions,
                            &mut npc,
                            VOCAL_COMBAT_SEARCHING,
                            6.5,
                            195,
                        )
                    {
                        npc.brain.last_announced_state = Some(dec.state);
                        ai_params
                            .squad_vocal_cds
                            .searching_cd
                            .insert(npc.team_id, VOCAL_SEARCHING_CD_S);
                    }
                }
                _ => {}
            }
        }
        let team_bit = 1_u32 << u32::from(npc.team_id.min(31));
        if (man_down_announced_teams & team_bit) == 0
            && newly_dead_positions
                .iter()
                .any(|&(t, p)| t == npc.team_id && p.distance_squared(npc.pos) <= 22.0 * 22.0)
        {
            man_down_announced_teams |= team_bit;
            emit_npc_combat_vocal(
                &mut packets,
                &peer_positions,
                &mut npc,
                VOCAL_COMBAT_MAN_DOWN,
                6.5,
                240,
            );
        }

        // Flashlight discipline (ON in dark CQB <= 28 m or night patrol; OFF in cover/reload/heal/>34 m).
        let target_dist_opt = dec
            .primary_threat
            .map(|p| (p.last_pos.x - npc.pos.x).hypot(p.last_pos.z - npc.pos.z));
        let is_reloading_for_light = npc.ai.reload_timer_s > 0.0;
        let flashlight_on = step_npc_flashlight_discipline(
            &mut npc.brain,
            profile.has_flashlight,
            dec.in_dark_env,
            dec.state,
            dec.tucked_in_cover,
            is_reloading_for_light,
            target_dist_opt,
            dt,
        );

        // Step shared PlayerStaminaState.
        let is_sprinting_now = (flags & NPC_AI_FLAG_SPRINTING) != 0;
        let is_moving_now = npc.vel.x.hypot(npc.vel.z) > 0.25;
        let is_aiming_now = aiming && !is_sprinting_now && npc.ai.reload_timer_s <= 0.0;
        let bleeding_now = npc.medical.any_bleeding();
        let gear_kg = npc.stamina.total_gear_kg;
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
            ads_held: is_aiming_now,
            bleeding: bleeding_now,
            total_gear_kg: gear_kg,
            ..Default::default()
        });

        // Pack ai_flags, ai_ext_flags, and Standing anim_progress (0..1 for reload/med/throw).
        if crouching {
            flags |= NPC_AI_FLAG_CROUCHING;
        }
        if is_aiming_now {
            flags |= NPC_AI_FLAG_AIMING;
        }
        if npc.ai.firing_flash_s > 0.0 {
            flags |= NPC_AI_FLAG_FIRING;
        }
        if npc.ai.reload_timer_s > 0.0 {
            flags |= NPC_AI_FLAG_RELOADING;
        }
        if npc.medical.limp_mode != LimpMode::None {
            flags |= NPC_AI_FLAG_LIMPING;
        }
        if flashlight_on {
            flags |= NPC_AI_FLAG_FLASHLIGHT;
        }
        npc.ai_flags = flags;

        let mut ext_flags: u8 = 0;
        if let Some(act) = npc.utility.active_med {
            ext_flags |= NPC_AI_EXT_HEALING;
            ext_flags |= (act.kind.wire_med_kind() << NPC_AI_EXT_MED_SHIFT) & NPC_AI_EXT_MED_MASK;
        } else if let Some(th) = npc.utility.active_throw {
            ext_flags |= NPC_AI_EXT_THROWING_GRENADE;
            if th.is_smoke {
                ext_flags |= NPC_AI_EXT_THROW_SMOKE;
            }
        }
        if npc.cover.peek_active {
            if npc.cover.peek_side < 0 {
                ext_flags |= NPC_AI_EXT_PEEK_LEFT;
            } else if npc.cover.peek_side > 0 {
                ext_flags |= NPC_AI_EXT_PEEK_RIGHT;
            }
        }
        npc.ai_ext_flags = ext_flags;

        if npc.posture == NpcPosture::Standing {
            npc.anim_progress = if let Some(th) = npc.utility.active_throw {
                (th.elapsed_s / th.duration_s.max(0.1)).clamp(0.0, 1.0)
            } else if let Some(act) = npc.utility.active_med {
                (act.elapsed_s / act.duration_s.max(0.1)).clamp(0.0, 1.0)
            } else if npc.ai.reload_timer_s > 0.0 {
                let dur = npc.brain.reload_duration_s.max(AI_RELOAD_DURATION_S);
                (1.0 - npc.ai.reload_timer_s / dur).clamp(0.0, 1.0)
            } else {
                0.0
            };
        }
    }

    // Apply deferred NPC-vs-NPC CQB melee hits without aliasing borrows.
    for hit in pending_npc_melee {
        if let Ok((_, mut victim)) = npcs.get_mut(hit.target)
            && !victim.is_dead()
        {
            let outcome = apply_anatomical_damage(
                &mut victim.medical,
                AnatomicalHit::default_for(BodyZone::Thorax),
                hit.damage,
                DamageCause::BluntImpact,
                0.0,
                0.0,
                100.0,
                0.5,
            );
            victim.record_hit_context(BodyZone::Thorax, hit.dir, false);
            let bash_imp = hit.dir * 2.4 + glam::Vec3::Y * 0.4;
            victim.impulse = bash_imp;
            victim.vel += bash_imp;
            victim.sync_posture_from_medical();
            if outcome.life_state == LifeState::Alive {
                victim.brain.last_attacker_team_id = Some(hit.attacker_team_id);
                victim.notify_incoming_fire(hit.attacker_pos);
            }
            victim.bump_event();
        }
    }

    let phase2_us = p2_start.elapsed().as_micros() as u64;
    if let Some(m) = ai_params.metrics.as_deref_mut() {
        m.total_npcs = total_npcs;
        m.alive_npcs = alive_npcs;
        m.tier_counts = tier_counts;
        m.state_histogram = state_histogram;
        m.astar_solves_last_tick = nav_budget.solves_this_tick.load(Ordering::Relaxed);
        m.astar_expansions_last_tick = nav_budget.expansions_this_tick.load(Ordering::Relaxed);
        m.optical_rays_last_tick = optical_rays_last_tick;
        m.cover_searches_last_tick = cover_budget.searches_this_tick.load(Ordering::Relaxed);
        m.worker_threads_used = worker_threads_used;
        m.record_tick_us(phase1_us, phase2_us);
    }
    let _ = t0;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intel_plugin::{TEAM_BANDIT, TEAM_ENEMY, TEAM_PMC};
    use crate::npc_plugin::nav::{MAX_ASTAR_EXPANSIONS_PER_TICK, MAX_SOLVES_PER_TICK};
    use crate::npc_plugin::cover::MAX_COVER_SEARCHES_PER_TICK;

    fn test_entity(id: u32) -> Entity {
        Entity::from_raw_u32(id).expect("valid test entity")
    }

    #[test]
    fn phase1_shared_ctx_is_sync() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<Phase1SharedCtx<'_>>();
    }

    #[test]
    fn utility_hysteresis_and_evade_hazard_override() {
        // EngageFromCover holds against a slightly higher FlankReposition during commit window (+0.15).
        let base = UtilityInputs {
            alerted: true,
            has_primary: true,
            has_direct_los: true,
            primary_confidence: 1.0,
            primary_age_s: 0.2,
            threat_dist_m: 18.0,
            pref_max_range_m: 22.0,
            has_valid_cover: false,
            exhausted_cover_peeks: false,
            has_weapon_ammo: true,
            nearest_grenade_m: f64::INFINITY,
            courage: 0.65,
            aggression: 0.85,
            cover_discipline: 0.45,
            flank_willingness: 0.90,
            ..UtilityInputs::default()
        };
        let raw = score_tactical_states(&base);
        let engage_s = raw[TacticalState::EngageFromCover.index()];
        let flank_s = raw[TacticalState::FlankReposition.index()];
        assert!(
            flank_s > engage_s && flank_s < engage_s + STATE_COMMIT_HYSTERESIS,
            "expected flank ({flank_s}) slightly above engage ({engage_s}) within +0.15 hysteresis"
        );
        let (held, _) = select_tactical_state(&base, TacticalState::EngageFromCover, 0.8);
        assert_eq!(
            held,
            TacticalState::EngageFromCover,
            "+0.15 commit hysteresis must prevent state thrashing"
        );
        let (switched, _) = select_tactical_state(&base, TacticalState::EngageFromCover, 0.0);
        assert_eq!(
            switched,
            TacticalState::FlankReposition,
            "once commit timer expires, higher-scoring state must win"
        );

        // EvadeHazard hard override (>= 1.25) MUST preempt EngageFromCover even during commit!
        let gren_vs_engage = UtilityInputs {
            nearest_grenade_m: 3.5,
            ..base
        };
        let gren_scores = score_tactical_states(&gren_vs_engage);
        assert!(gren_scores[TacticalState::EvadeHazard.index()] >= 1.25);
        let (evade_1, _) = select_tactical_state(&gren_vs_engage, TacticalState::EngageFromCover, 1.0);
        assert_eq!(evade_1, TacticalState::EvadeHazard);

        // EvadeHazard hard override MUST also preempt RetreatAndHeal even with bleeding + active med + commit!
        let gren_vs_heal = UtilityInputs {
            needs_med_action: true,
            active_med: true,
            bleeding: true,
            low_vital_hp: true,
            nearest_grenade_m: 4.0,
            ..base
        };
        let (evade_2, _) = select_tactical_state(&gren_vs_heal, TacticalState::RetreatAndHeal, 1.5);
        assert_eq!(evade_2, TacticalState::EvadeHazard);
    }

    #[test]
    fn dark_environment_blinds_at_night_not_noon_and_3d_pitch_checks_floor() {
        let npc_pos = glam::DVec3::new(0.0, 0.0, 8.0);
        assert!(
            is_npc_in_dark_environment(None, npc_pos, 0.85),
            "outdoors at night (darkness >= 0.70) must count as dark environment"
        );
        assert!(
            is_npc_in_dark_environment(None, npc_pos, 0.70),
            "exact 0.70 night darkness threshold must count as dark"
        );
        assert!(
            !is_npc_in_dark_environment(None, npc_pos, 0.0),
            "outdoors at noon must NOT blind"
        );
        assert!(
            !is_npc_in_dark_environment(None, npc_pos, 0.65),
            "twilight below 0.70 must NOT blind outdoors"
        );

        let player_eye = glam::DVec3::new(0.0, 1.55, 0.0);
        // Level beam straight into facing NPC at night blinds.
        assert!(evaluate_flashlight_blind_on_npc_3d(
            player_eye,
            0.0,
            0.0,
            true,
            npc_pos,
            std::f32::consts::PI,
            true,
            true,
        ));
        // Aiming beam downward at the floor (+45 deg MC pitch) must NOT blind!
        assert!(
            !evaluate_flashlight_blind_on_npc_3d(
                player_eye,
                0.0,
                45.0,
                true,
                npc_pos,
                std::f32::consts::PI,
                true,
                true,
            ),
            "flashlight aimed down at the floor must NOT blind NPC"
        );
        // Aiming beam up at the sky (-50 deg MC pitch) must NOT blind!
        assert!(
            !evaluate_flashlight_blind_on_npc_3d(
                player_eye,
                0.0,
                -50.0,
                true,
                npc_pos,
                std::f32::consts::PI,
                true,
                true,
            ),
            "flashlight aimed up into the sky must NOT blind NPC"
        );
    }

    #[test]
    fn flashlight_discipline_cqb_on_cover_reload_heal_far_off_and_hysteresis() {
        let mut brain = NpcBrainState::default();

        // Dark CQB <= 28 m -> turns ON immediately and arms 1.8 s hysteresis.
        assert!(step_npc_flashlight_discipline(
            &mut brain,
            true,
            true,
            TacticalState::EngageFromCover,
            false,
            false,
            Some(18.0),
            0.05,
        ));
        assert!(brain.flashlight_hysteresis_s >= 1.75);

        // Rapid condition flip during < 1.8 s window must NOT flicker off.
        assert!(step_npc_flashlight_discipline(
            &mut brain,
            true,
            true,
            TacticalState::EngageFromCover,
            true,
            false,
            Some(18.0),
            0.50,
        ));
        assert!(brain.flashlight_on, "must hold state during 1.8 s hysteresis");

        // Once 1.8 s elapses: tucked in cover turns OFF.
        assert!(!step_npc_flashlight_discipline(
            &mut brain,
            true,
            true,
            TacticalState::EngageFromCover,
            true,
            false,
            Some(18.0),
            1.40,
        ));

        // Turn back ON after hysteresis expires.
        assert!(step_npc_flashlight_discipline(
            &mut brain,
            true,
            true,
            TacticalState::EngageFromCover,
            false,
            false,
            Some(22.0),
            2.0,
        ));
        // Reloading turns OFF after hysteresis.
        assert!(!step_npc_flashlight_discipline(
            &mut brain,
            true,
            true,
            TacticalState::EngageFromCover,
            false,
            true,
            Some(22.0),
            2.0,
        ));

        // Turn back ON, then verify RetreatAndHeal turns OFF.
        assert!(step_npc_flashlight_discipline(
            &mut brain,
            true,
            true,
            TacticalState::EngageFromCover,
            false,
            false,
            Some(20.0),
            2.0,
        ));
        assert!(!step_npc_flashlight_discipline(
            &mut brain,
            true,
            true,
            TacticalState::RetreatAndHeal,
            false,
            false,
            Some(20.0),
            2.0,
        ));

        // Turn back ON, then verify long range (> 34 m) turns OFF.
        assert!(step_npc_flashlight_discipline(
            &mut brain,
            true,
            true,
            TacticalState::EngageFromCover,
            false,
            false,
            Some(25.0),
            2.0,
        ));
        assert!(!step_npc_flashlight_discipline(
            &mut brain,
            true,
            true,
            TacticalState::EngageFromCover,
            false,
            false,
            Some(36.0),
            2.0,
        ));

        // Bot without flashlight stays OFF always.
        assert!(!step_npc_flashlight_discipline(
            &mut brain,
            false,
            true,
            TacticalState::EngageFromCover,
            false,
            false,
            Some(10.0),
            5.0,
        ));
    }

    fn make_phase1_bot<'a>(
        id: u32,
        team_id: u8,
        pos: glam::DVec3,
        yaw_rad: f32,
        lod_tier: AiLodTier,
        profile: &'a NpcBrainProfile,
    ) -> NpcPhase1Input<'a> {
        NpcPhase1Input {
            entity: test_entity(id),
            npc_id: id,
            team_id,
            pos,
            yaw_rad,
            lod_tier,
            weapon_preset: NpcWeaponPreset::Ak12,
            role: NpcAiRole::auto_for(id, NpcWeaponPreset::Ak12),
            profile,
            alerted: false,
            home_pos: pos,
            patrol_target: None,
            patrol_wait_s: 1.0,
            patrol_scan_yaw: yaw_rad,
            hide_timer_s: 0.0,
            took_damage_this_tick: false,
            reload_timer_s: 0.0,
            mag_rounds: 30,
            burst_pause_s: 0.0,
            strafe_sign: if id.is_multiple_of(2) { 1.0 } else { -1.0 },
            blinded_s: 0.0,
            rng_state: id.wrapping_mul(0x9E37_79B9) | 1,
            med_speed_mult: 1.0,
            is_limping: false,
            can_sprint: true,
            bleeding: false,
            low_vital_hp: false,
            best_med_action: None,
            active_med: None,
            active_throw: None,
            frag_count: profile.grenades.frag_count,
            smoke_count: profile.grenades.smoke_count,
            grenade_cooldown_s: 0.0,
            perception: NpcPerceptionState::default(),
            nav: NpcNavState::default(),
            cover: NpcCoverState::default(),
            brain: NpcBrainState::default(),
        }
    }

    #[test]
    fn multi_faction_skirmish_opposing_npcs_detect_and_engage() {
        let reg = NpcProfileRegistry::default();
        let army = reg.get_or_default("army");
        let specops = reg.get_or_default("specops");
        assert!(army.is_hostile_to(TEAM_ENEMY, TEAM_PMC));
        assert!(specops.is_hostile_to(TEAM_PMC, TEAM_ENEMY));
        assert!(!army.is_hostile_to(TEAM_ENEMY, TEAM_ENEMY));

        let bot_a = make_phase1_bot(
            1,
            TEAM_ENEMY,
            glam::DVec3::new(0.0, 0.0, 0.0),
            0.0, // facing +Z toward bot_b
            AiLodTier::ActiveCqb,
            army,
        );
        let bot_b = make_phase1_bot(
            2,
            TEAM_PMC,
            glam::DVec3::new(0.0, 0.0, 18.0),
            std::f32::consts::PI, // facing -Z toward bot_a
            AiLodTier::ActiveCqb,
            specops,
        );
        let ally_a = make_phase1_bot(
            3,
            TEAM_ENEMY,
            glam::DVec3::new(3.0, 0.0, 2.0),
            0.0,
            AiLodTier::ActiveCqb,
            army,
        );

        let mut spatial = NpcSpatialIndex::default();
        spatial.clear_and_rebuild_npcs([
            SpatialNpcRef {
                entity: bot_a.entity,
                npc_id: bot_a.npc_id,
                team_id: bot_a.team_id,
                pos: bot_a.pos,
                alive: true,
                alerted: false,
                crouching: false,
                speed_mps: 0.0,
                shared_target: None,
            },
            SpatialNpcRef {
                entity: bot_b.entity,
                npc_id: bot_b.npc_id,
                team_id: bot_b.team_id,
                pos: bot_b.pos,
                alive: true,
                alerted: false,
                crouching: false,
                speed_mps: 0.0,
                shared_target: None,
            },
            SpatialNpcRef {
                entity: ally_a.entity,
                npc_id: ally_a.npc_id,
                team_id: ally_a.team_id,
                pos: ally_a.pos,
                alive: true,
                alerted: false,
                crouching: false,
                speed_mps: 0.0,
                shared_target: None,
            },
        ]);

        let hazards = NavHazardField::default();
        let nav_budget = NpcNavBudget::default();
        let cover_budget = CoverQueryBudget::default();
        // Choose tick so `los_stride` (2) fires for both odd id=1 and even id=2 across ticks 1 & 2.
        let ctx_t1 = Phase1SharedCtx {
            tick: 1,
            dt: FIXED_TICK_DT_S,
            vision: VisionContext::default(),
            tick_broken: None,
            spatial: &spatial,
            hazards: &hazards,
            sounds: &[],
            bullets: &[],
            players: &[],
            flashlights: &[],
            nav_budget: &nav_budget,
            cover_budget: &cover_budget,
            optical_rays_used: AtomicU32::new(0),
            squad_grenade_locked_mask: 0,
        };
        let dec_a = evaluate_npc_phase1(&ctx_t1, &bot_a);
        assert!(dec_a.has_direct_los, "army bot must spot hostile specops NPC");
        assert_eq!(
            dec_a.primary_threat.map(|p| p.id),
            Some(ThreatTargetId::Npc(bot_b.entity)),
            "army bot must target specops (NOT its own ally)"
        );
        assert!(dec_a.wants_fire, "army bot must open fire on hostile NPC");

        let ctx_t2 = Phase1SharedCtx {
            tick: 2,
            optical_rays_used: AtomicU32::new(0),
            ..ctx_t1
        };
        let dec_b = evaluate_npc_phase1(&ctx_t2, &bot_b);
        assert!(dec_b.has_direct_los, "specops bot must spot hostile army NPC");
        assert!(matches!(
            dec_b.primary_threat.map(|p| p.id),
            Some(ThreatTargetId::Npc(e)) if e == bot_a.entity || e == ally_a.entity
        ));
        assert!(dec_b.wants_fire, "specops bot must open fire on hostile NPC");
    }

    #[test]
    fn bench_100_bots_parallel_phase1_stays_within_budget() {
        let reg = NpcProfileRegistry::default();
        let profile_ids = ["bandit", "army", "specops", "rusher"];
        let teams = [TEAM_BANDIT, TEAM_ENEMY, TEAM_PMC, TEAM_ENEMY];
        let tiers = [
            AiLodTier::ActiveCqb,
            AiLodTier::MidCombat,
            AiLodTier::FarPatrol,
            AiLodTier::Dormant,
        ];

        let mut inputs: Vec<NpcPhase1Input<'_>> = Vec::with_capacity(100);
        let mut spatial_entries: Vec<SpatialNpcRef> = Vec::with_capacity(100);
        for i in 0..100_u32 {
            let tier = tiers[(i as usize) % tiers.len()];
            let band_dist = match tier {
                AiLodTier::ActiveCqb => 16.0 + f64::from(i % 25),
                AiLodTier::MidCombat => 75.0 + f64::from(i % 30),
                AiLodTier::FarPatrol => 140.0 + f64::from(i % 40),
                AiLodTier::Dormant | AiLodTier::EmptyMap => 220.0 + f64::from(i % 50),
            };
            let angle = f64::from(i) * (std::f64::consts::TAU / 100.0);
            let pos = glam::DVec3::new(angle.cos() * band_dist, 0.0, angle.sin() * band_dist);
            let yaw = wrap_angle_rad((angle as f32) + std::f32::consts::PI);
            let idx = (i as usize) % profile_ids.len();
            let prof = reg.get_or_default(profile_ids[idx]);
            let team = teams[idx];

            let bot = make_phase1_bot(i + 1, team, pos, yaw, tier, prof);
            spatial_entries.push(SpatialNpcRef {
                entity: bot.entity,
                npc_id: bot.npc_id,
                team_id: bot.team_id,
                pos: bot.pos,
                alive: true,
                alerted: tier == AiLodTier::ActiveCqb,
                crouching: false,
                speed_mps: 2.0,
                shared_target: None,
            });
            inputs.push(bot);
        }

        let mut spatial = NpcSpatialIndex::default();
        spatial.clear_and_rebuild_npcs(spatial_entries);
        let hazards = NavHazardField {
            fire_centers: vec![(glam::DVec3::new(10.0, 0.0, 10.0), 2.0)],
            grenade_centers: vec![(glam::DVec3::new(20.0, 0.0, 0.0), 6.5)],
            moving_vehicles: vec![(
                glam::DVec3::new(-15.0, 0.0, 5.0),
                glam::Vec3::new(6.0, 0.0, 0.0),
            )],
        };
        let players = [PlayerTargetSnap {
            entity: test_entity(1000),
            session: PlayerSession(1),
            pos: glam::DVec3::ZERO,
            vel: glam::Vec3::new(1.5, 0.0, 0.0),
            crouching: false,
            horiz_speed_mps: 1.5,
            muzzle_flash_active: false,
            flashlight_active: true,
        }];
        let sounds = [AiSoundEvent {
            pos: glam::DVec3::new(0.0, 1.4, 0.0),
            kind: AiSoundKind::Gunshot {
                suppressed: false,
                is_rifle: true,
            },
            source_team_id: Some(TEAM_FRIENDLY),
            source_entity: Some(test_entity(1000)),
            base_range_m: 75.0,
        }];
        let bullets = [BulletWhizSegment {
            start: glam::DVec3::new(0.0, 1.4, 0.0),
            end: glam::DVec3::new(40.0, 1.4, 0.0),
            shooter_team_id: TEAM_FRIENDLY,
            shooter_entity: Some(test_entity(1000)),
        }];

        let nav_budget = NpcNavBudget::default();
        let cover_budget = CoverQueryBudget::default();
        let mut total_us: u128 = 0;

        for tick in 1..=20_u32 {
            nav_budget.reset_tick();
            cover_budget.reset_tick();
            let ctx = Phase1SharedCtx {
                tick,
                dt: FIXED_TICK_DT_S,
                vision: VisionContext::default(),
                tick_broken: None,
                spatial: &spatial,
                hazards: &hazards,
                sounds: &sounds,
                bullets: &bullets,
                players: &players,
                flashlights: &[],
                nav_budget: &nav_budget,
                cover_budget: &cover_budget,
                optical_rays_used: AtomicU32::new(0),
                squad_grenade_locked_mask: 0,
            };
            let t = Instant::now();
            let (decisions, threads) = run_phase1_parallel(&ctx, &inputs);
            total_us += t.elapsed().as_micros();

            assert_eq!(decisions.len(), 100);
            assert!(threads >= 1);
            assert!(
                ctx.optical_rays_used.load(Ordering::Relaxed) <= MAX_OPTICAL_RAYS_PER_TICK,
                "optical rays exceeded cap"
            );
            assert!(
                nav_budget.solves_this_tick.load(Ordering::Relaxed) <= MAX_SOLVES_PER_TICK,
                "A* solves exceeded cap"
            );
            assert!(
                nav_budget.expansions_this_tick.load(Ordering::Relaxed)
                    <= MAX_ASTAR_EXPANSIONS_PER_TICK,
                "A* expansions exceeded cap"
            );
            assert!(
                cover_budget.searches_this_tick.load(Ordering::Relaxed)
                    <= MAX_COVER_SEARCHES_PER_TICK,
                "cover searches exceeded cap"
            );
            for dec in &decisions {
                assert!(dec.desired_vel_xz.is_finite());
                assert!(dec.desired_yaw_rad.is_finite());
                assert!(dec.suppression_01.is_finite() && (0.0..=1.0).contains(&dec.suppression_01));
            }
        }

        let avg_ms = (total_us as f64) / 20_000.0;
        assert!(
            avg_ms < 25.0,
            "100-bot parallel Phase 1 average tick exceeded budget: {avg_ms:.2} ms"
        );
    }

    fn build_voxel_test_world(
        states: mcrs_minecraft_engine_world::palette::SectionStates,
        blocks: Blocks,
    ) -> (bevy_ecs::world::World, Entity) {
        use mcrs_minecraft_engine_world::palette::ChunkBlocks;
        use mcrs_minecraft_engine_world::world::dimension::DimensionTypeConfig;
        use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;
        use mcrs_voxel::SectionPos;

        let mut world = bevy_ecs::world::World::new();
        let pos = SectionPos::new(0, 0, 0);
        let mut index = SectionIndex::new();
        let section = world.spawn_empty().id();
        index.insert(pos, section);
        index.land(pos, section, ChunkBlocks::new(states), None, false);
        let dim = world
            .spawn((Dimension, index, DimensionTypeConfig::new(0, 16)))
            .id();
        world.insert_resource(blocks);
        world.insert_resource(WeaponServerRegistry::load_default());
        world.init_resource::<Messages<OutboundPlayerPacket>>();
        (world, dim)
    }

    #[test]
    fn solid_wall_blocks_bump_sound_suppression_and_suppressive_fire() {
        use bevy_ecs::system::RunSystemOnce;
        use mcrs_minecraft_engine_registries::test_corpus;
        use mcrs_minecraft_engine_world::palette::SectionStates;
        use mcrs_voxel::{BlockStateId, LocalPos};

        let (blocks, _) = test_corpus();
        let stone = blocks.default_state("minecraft:stone").unwrap();
        let mut states = SectionStates::homogeneous(BlockStateId::AIR);
        for x in 0..16 {
            for z in 0..16 {
                states.set(LocalPos::new(x, 0, z), stone);
            }
            for y in 1..=3 {
                states.set(LocalPos::new(x, y, 6), stone);
            }
        }
        let (mut world, dim) = build_voxel_test_world(states, blocks.clone());
        let reg = NpcProfileRegistry::default();
        let army = reg.get_or_default("army").clone();

        let (bump_has_threat, sound_state, sound_wants_fire, sound_vis_age, blind_fired) = world
            .run_system_once(
                move |mut commands: Commands,
                      mut packets: MessageWriter<OutboundPlayerPacket>,
                      wv: WorldView,
                      blocks: Res<Blocks>,
                      weapon_reg: Res<WeaponServerRegistry>| {
                    let view = wv.get(dim).unwrap();
                    let q = McrsWorldVoxelQuery {
                        view: &view,
                        blocks: &blocks,
                        tick_broken: None,
                    };
                    let spatial = NpcSpatialIndex::default();
                    let hazards = NavHazardField::default();
                    let nav_budget = NpcNavBudget::default();
                    let cover_budget = CoverQueryBudget::default();
                    let player_ent = test_entity(200);
                    let players = [PlayerTargetSnap {
                        entity: player_ent,
                        session: PlayerSession(1),
                        pos: glam::DVec3::new(5.5, 1.0, 7.2),
                        vel: glam::Vec3::ZERO,
                        crouching: false,
                        horiz_speed_mps: 0.0,
                        muzzle_flash_active: false,
                        flashlight_active: false,
                    }];
                    let bot = make_phase1_bot(
                        1,
                        TEAM_ENEMY,
                        glam::DVec3::new(5.5, 1.0, 5.2),
                        0.0,
                        AiLodTier::ActiveCqb,
                        &army,
                    );

                    // 1) Target 2.0 m away across solid wall (<= bump_r): bump MUST be blocked.
                    let ctx_silent = Phase1SharedCtx {
                        tick: 1,
                        dt: FIXED_TICK_DT_S,
                        vision: VisionContext {
                            voxel_query: Some(&q),
                            ..VisionContext::default()
                        },
                        tick_broken: None,
                        spatial: &spatial,
                        hazards: &hazards,
                        sounds: &[],
                        bullets: &[],
                        players: &players,
                        flashlights: &[],
                        nav_budget: &nav_budget,
                        cover_budget: &cover_budget,
                        optical_rays_used: AtomicU32::new(0),
                        squad_grenade_locked_mask: 0,
                    };
                    let dec_silent = evaluate_npc_phase1(&ctx_silent, &bot);

                    // 2) Loud gunshot behind solid wall: heard, but last_visual_age_s is INFINITY
                    //    so bot MUST NOT enter SuppressLkp or shoot through the wall.
                    let sounds = [AiSoundEvent {
                        pos: glam::DVec3::new(5.5, 2.4, 7.2),
                        kind: AiSoundKind::Gunshot {
                            suppressed: false,
                            is_rifle: true,
                        },
                        source_team_id: Some(TEAM_FRIENDLY),
                        source_entity: Some(player_ent),
                        base_range_m: 75.0,
                    }];
                    let ctx_sound = Phase1SharedCtx {
                        sounds: &sounds,
                        optical_rays_used: AtomicU32::new(0),
                        ..ctx_silent
                    };
                    let dec_sound = evaluate_npc_phase1(&ctx_sound, &bot);

                    // 3) Even suppressive_blind = true MUST NOT fire through a solid wall.
                    let mut npc = RagdollNpc::with_loadout(
                        1,
                        glam::DVec3::new(5.5, 1.0, 4.5),
                        0.0,
                        crate::npc_plugin::NpcArmorPreset::Medium,
                        NpcWeaponPreset::Ak12,
                        Some(NpcAiRole::Assault),
                        true,
                    );
                    let fired = fire_npc_bullet(
                        &mut commands,
                        &mut packets,
                        &[],
                        &weapon_reg,
                        Some(&q),
                        test_entity(1),
                        &mut npc,
                        glam::DVec3::new(5.5, 1.0, 8.5),
                        false,
                        false,
                        1.0,
                        true,
                        None,
                    );
                    (
                        dec_silent.primary_threat.is_some(),
                        dec_sound.state,
                        dec_sound.wants_fire,
                        dec_sound
                            .primary_threat
                            .map_or(f32::INFINITY, |p| p.last_visual_age_s),
                        fired,
                    )
                },
            )
            .unwrap();

        assert!(!bump_has_threat, "solid wall must block physical proximity bump");
        assert!(sound_vis_age.is_infinite(), "sound-only belief must have infinite last_visual_age_s");
        assert_ne!(
            sound_state,
            TacticalState::SuppressLkp,
            "sound-only belief behind wall must NOT trigger SuppressLkp"
        );
        assert!(!sound_wants_fire, "bot must not fire at unseen target behind wall");
        assert!(!blind_fired, "fire_npc_bullet must reject solid wall even with suppressive_blind");
        let spawned = world.query::<&ActiveSmallArmsBullet>().iter(&world).count();
        assert_eq!(spawned, 0);
    }

    #[test]
    fn point_blank_cqb_no_deadlock_stays_facing_and_opens_fire() {
        use bevy_app::{App, Update};
        use mcrs_minecraft_engine_registries::test_corpus;
        use mcrs_minecraft_engine_world::palette::{ChunkBlocks, SectionStates};
        use mcrs_minecraft_engine_world::world::dimension::DimensionTypeConfig;
        use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;
        use mcrs_voxel::{BlockStateId, LocalPos, SectionPos};

        let reg = NpcProfileRegistry::default();
        let army = reg.get_or_default("army");
        let spatial = NpcSpatialIndex::default();
        let hazards = NavHazardField::default();
        let nav_budget = NpcNavBudget::default();
        let cover_budget = CoverQueryBudget::default();
        let players = [PlayerTargetSnap {
            entity: test_entity(300),
            session: PlayerSession(2),
            pos: glam::DVec3::new(5.5, 1.0, 6.5),
            vel: glam::Vec3::ZERO,
            crouching: false,
            horiz_speed_mps: 0.0,
            muzzle_flash_active: false,
            flashlight_active: false,
        }];

        // 1) Off-stride !run_los tick at 1.5 m MUST NOT downgrade visual lock (0.90 < 0.95 deadlock).
        let mut bot = make_phase1_bot(
            1,
            TEAM_ENEMY,
            glam::DVec3::new(5.5, 1.0, 5.0),
            0.0,
            AiLodTier::ActiveCqb,
            army,
        );
        let ctx_t1 = Phase1SharedCtx {
            tick: 1, // (1 + 1) % 2 == 0 -> run_los = true
            dt: FIXED_TICK_DT_S,
            vision: VisionContext::default(),
            tick_broken: None,
            spatial: &spatial,
            hazards: &hazards,
            sounds: &[],
            bullets: &[],
            players: &players,
            flashlights: &[],
            nav_budget: &nav_budget,
            cover_budget: &cover_budget,
            optical_rays_used: AtomicU32::new(0),
            squad_grenade_locked_mask: 0,
        };
        let dec1 = evaluate_npc_phase1(&ctx_t1, &bot);
        assert!(dec1.has_direct_los);
        assert!(dec1.wants_fire);

        // Simulate age_and_prune before tick 2 (!run_los).
        bot.perception.beliefs = dec1.beliefs;
        bot.perception
            .beliefs
            .age_and_prune(FIXED_TICK_DT_S, army.perception.memory_s);
        let ctx_t2 = Phase1SharedCtx {
            tick: 2, // (2 + 1) % 2 == 1 -> run_los = false
            optical_rays_used: AtomicU32::new(0),
            ..ctx_t1
        };
        let dec2 = evaluate_npc_phase1(&ctx_t2, &bot);
        assert!(
            dec2.has_direct_los,
            "bump_r on !run_los tick at 1.5 m must NOT clobber visual lock below 0.95"
        );
        assert!(dec2.wants_fire, "bot at 1.5 m must keep firing across !run_los ticks");

        // 2) FlankReposition at <= 5.0 m MUST keep facing target (never turn back or sprint away).
        let mut flank_bot = make_phase1_bot(
            1,
            TEAM_ENEMY,
            glam::DVec3::new(5.5, 1.0, 5.0),
            1.4, // initially turned sideways so no visual LOS yet; bump_r detects at 1.5 m
            AiLodTier::ActiveCqb,
            army,
        );
        flank_bot.brain.state = TacticalState::FlankReposition;
        flank_bot.brain.state_commit_s = 1.5;
        let dec_flank = evaluate_npc_phase1(&ctx_t2, &flank_bot);
        assert_eq!(dec_flank.state, TacticalState::FlankReposition);
        assert!(
            wrap_angle_rad(dec_flank.desired_yaw_rad - 0.0).abs() < 0.20,
            "FlankReposition at 1.5 m must keep facing threat (+Z = 0), got {}",
            dec_flank.desired_yaw_rad
        );
        assert!(
            !dec_flank.wants_sprint,
            "CQB FlankReposition at <= 5 m must backpedal/strafe rather than sprinting away"
        );

        // 3) End-to-end step_npc_tactical_ai over 10 ticks at 1.5 m opens fire cleanly.
        let (blocks, _) = test_corpus();
        let stone = blocks.default_state("minecraft:stone").unwrap();
        let mut states = SectionStates::homogeneous(BlockStateId::AIR);
        for x in 0..16 {
            for z in 0..16 {
                states.set(LocalPos::new(x, 0, z), stone);
            }
        }
        let mut app = App::new();
        app.add_message::<OutboundPlayerPacket>();
        app.insert_resource(blocks.clone());
        app.insert_resource(WeaponServerRegistry::load_default());
        let pos = SectionPos::new(0, 0, 0);
        let mut index = SectionIndex::new();
        let section = app.world_mut().spawn_empty().id();
        index.insert(pos, section);
        index.land(pos, section, ChunkBlocks::new(states), None, false);
        app.world_mut()
            .spawn((Dimension, index, DimensionTypeConfig::new(0, 16)));
        app.world_mut().spawn((
            Player,
            Owner(PlayerSession(2)),
            Transform::from_xyz(5.5, 1.0, 6.5),
            PlayerGameMode(GameMode::Survival),
            PlayerMedical::default(),
        ));
        let mut npc = RagdollNpc::with_loadout(
            1,
            glam::DVec3::new(5.5, 1.0, 5.0),
            0.0,
            crate::npc_plugin::NpcArmorPreset::Medium,
            NpcWeaponPreset::Ak12,
            Some(NpcAiRole::Assault),
            true,
        );
        npc.ai.alerted = true;
        npc.ai.last_seen_age_s = 0.0;
        npc.ai.reaction_timer_s = 0.0;
        npc.ai.aim_settle_s = 0.15;
        npc.ai.fire_cooldown_s = 0.0;
        npc.ai.burst_pause_s = 0.0;
        app.world_mut().spawn(npc);
        app.add_systems(Update, step_npc_tactical_ai);
        for _ in 0..16 {
            app.update();
        }
        let bullets_fired = app
            .world_mut()
            .query::<&ActiveSmallArmsBullet>()
            .iter(app.world())
            .count();
        assert!(
            bullets_fired >= 1,
            "bot at 1.5 m point-blank must open fire without aim_settle_s deadlock"
        );
    }

    #[test]
    fn point_blank_under_35cm_never_shoots_backwards() {
        use bevy_ecs::system::RunSystemOnce;
        use mcrs_minecraft_engine_registries::test_corpus;
        use mcrs_minecraft_engine_world::palette::SectionStates;
        use mcrs_voxel::{BlockStateId, LocalPos};

        let (blocks, _) = test_corpus();
        let stone = blocks.default_state("minecraft:stone").unwrap();
        let mut states = SectionStates::homogeneous(BlockStateId::AIR);
        for x in 0..16 {
            for z in 0..16 {
                states.set(LocalPos::new(x, 0, z), stone);
            }
        }
        let (mut world, dim) = build_voxel_test_world(states, blocks.clone());

        let (front_fired, back_fired) = world
            .run_system_once(
                move |mut commands: Commands,
                      mut packets: MessageWriter<OutboundPlayerPacket>,
                      wv: WorldView,
                      blocks: Res<Blocks>,
                      weapon_reg: Res<WeaponServerRegistry>| {
                    let view = wv.get(dim).unwrap();
                    let q = McrsWorldVoxelQuery {
                        view: &view,
                        blocks: &blocks,
                        tick_broken: None,
                    };
                    let mut npc = RagdollNpc::with_loadout(
                        11,
                        glam::DVec3::new(5.5, 1.0, 5.0),
                        0.0, // facing +Z
                        crate::npc_plugin::NpcArmorPreset::Light,
                        NpcWeaponPreset::Ak12,
                        Some(NpcAiRole::Assault),
                        true,
                    );
                    let f_ok = fire_npc_bullet(
                        &mut commands,
                        &mut packets,
                        &[],
                        &weapon_reg,
                        Some(&q),
                        test_entity(11),
                        &mut npc,
                        glam::DVec3::new(5.5, 1.0, 5.30), // 0.30 m in front
                        false,
                        false,
                        1.0,
                        false,
                        None,
                    );
                    let b_ok = fire_npc_bullet(
                        &mut commands,
                        &mut packets,
                        &[],
                        &weapon_reg,
                        Some(&q),
                        test_entity(11),
                        &mut npc,
                        glam::DVec3::new(5.5, 1.0, 4.70), // 0.30 m behind back
                        false,
                        false,
                        1.0,
                        false,
                        None,
                    );
                    (f_ok, b_ok)
                },
            )
            .unwrap();

        assert!(front_fired, "compressed point-blank muzzle at 0.30 m in front must fire forward");
        assert!(!back_fired, "bot must NEVER shoot behind its own back");
        let bullets: Vec<glam::DVec3> = world
            .query::<&ActiveSmallArmsBullet>()
            .iter(&world)
            .map(|b| b.state.proj.vel)
            .collect();
        assert_eq!(bullets.len(), 1);
        assert!(
            bullets[0].z > 0.0,
            "point-blank 0.30 m bullet must travel forward (+Z), never 180 deg backwards: {:?}",
            bullets[0]
        );
    }

    #[test]
    fn half_slab_wall_fallback_aim_cover_none_active_med_and_indoor_flashlight() {
        use bevy_app::{App, Update};
        use bevy_ecs::system::RunSystemOnce;
        use mcrs_minecraft_engine_registries::test_corpus;
        use mcrs_minecraft_engine_world::palette::{ChunkBlocks, SectionStates};
        use mcrs_minecraft_engine_world::world::dimension::DimensionTypeConfig;
        use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;
        use mcrs_voxel::{BlockStateId, LocalPos, SectionPos};
        use crate::npc_plugin::cover::ActiveCoverSlot;
        use crate::npc_plugin::utility_actions::NpcMedActionKind;

        let (blocks, _) = test_corpus();
        let stone = blocks.default_state("minecraft:stone").unwrap();
        let slab = blocks.default_state("minecraft:stone_slab").unwrap();
        let sea_lantern = blocks.default_state("minecraft:sea_lantern").unwrap();
        let mut states = SectionStates::homogeneous(BlockStateId::AIR);
        for x in 0..16 {
            for z in 0..16 {
                states.set(LocalPos::new(x, 0, z), stone);
                // Solid roof at y=5 above the north side (z <= 5) for indoor daytime test.
                if z <= 5 {
                    states.set(LocalPos::new(x, 5, z), stone);
                }
            }
            // 1.5 m wall at z=6: full block y=1 [1..2] + bottom half-slab y=2 [2..2.5].
            states.set(LocalPos::new(x, 1, 6), stone);
            states.set(LocalPos::new(x, 2, 6), slab);
        }
        // Enclose a windowless dark bunker at x=10..15, z=0..4 (solid walls y=1..4 + roof y=5)
        // AND a brightly lit room with a ceiling sea_lantern at x=0..4, z=0..4 (lantern at (2,4,2)).
        for y in 1..=4 {
            for x in 10..=15 {
                states.set(LocalPos::new(x, y, 0), stone);
                states.set(LocalPos::new(x, y, 4), stone);
            }
            for z in 0..=4 {
                states.set(LocalPos::new(10, y, z), stone);
                states.set(LocalPos::new(15, y, z), stone);
            }
            for x in 0..=4 {
                states.set(LocalPos::new(x, y, 0), stone);
                states.set(LocalPos::new(x, y, 4), stone);
            }
            for z in 0..=4 {
                states.set(LocalPos::new(0, y, z), stone);
                states.set(LocalPos::new(4, y, z), stone);
            }
        }
        states.set(LocalPos::new(2, 4, 2), sea_lantern);
        let (mut world, dim) = build_voxel_test_world(states, blocks.clone());
        let reg = NpcProfileRegistry::default();
        let army = reg.get_or_default("army").clone();

        let (slab_fired, dark_t1, dark_t2, lit_room_dark, day_window_dark) = world
            .run_system_once(
                move |mut commands: Commands,
                      mut packets: MessageWriter<OutboundPlayerPacket>,
                      wv: WorldView,
                      blocks: Res<Blocks>,
                      weapon_reg: Res<WeaponServerRegistry>| {
                    let view = wv.get(dim).unwrap();
                    let q = McrsWorldVoxelQuery {
                        view: &view,
                        blocks: &blocks,
                        tick_broken: None,
                    };
                    // 1) Bot engages standing target behind 1.5 m half-slab wall via shoulder/head fallback.
                    let mut npc = RagdollNpc::with_loadout(
                        21,
                        glam::DVec3::new(5.5, 1.0, 4.0),
                        0.0,
                        crate::npc_plugin::NpcArmorPreset::Light,
                        NpcWeaponPreset::Ak12,
                        Some(NpcAiRole::Assault),
                        true,
                    );
                    let fired = fire_npc_bullet(
                        &mut commands,
                        &mut packets,
                        &[],
                        &weapon_reg,
                        Some(&q),
                        test_entity(21),
                        &mut npc,
                        glam::DVec3::new(5.5, 1.0, 8.5),
                        false,
                        false,
                        1.0,
                        false,
                        None,
                    );

                    // 2) Indoor daytime flashlight stability: windowless bunker is dark & stays true on !run_los;
                    //    brightly lit room (sea_lantern) and daylit open porch are NOT dark!
                    let spatial = NpcSpatialIndex::default();
                    let hazards = NavHazardField::default();
                    let nav_budget = NpcNavBudget::default();
                    let cover_budget = CoverQueryBudget::default();
                    let mut indoor_bot = make_phase1_bot(
                        1,
                        TEAM_ENEMY,
                        glam::DVec3::new(12.5, 1.0, 2.5),
                        0.0,
                        AiLodTier::ActiveCqb,
                        &army,
                    );
                    let ctx_day_t1 = Phase1SharedCtx {
                        tick: 1, // run_los = true
                        dt: FIXED_TICK_DT_S,
                        vision: VisionContext {
                            voxel_query: Some(&q),
                            night_darkness_01: 0.0,
                            ..VisionContext::default()
                        },
                        tick_broken: None,
                        spatial: &spatial,
                        hazards: &hazards,
                        sounds: &[],
                        bullets: &[],
                        players: &[],
                        flashlights: &[],
                        nav_budget: &nav_budget,
                        cover_budget: &cover_budget,
                        optical_rays_used: AtomicU32::new(0),
                        squad_grenade_locked_mask: 0,
                    };
                    let d1 = evaluate_npc_phase1(&ctx_day_t1, &indoor_bot);
                    indoor_bot.brain.last_in_dark_env = d1.in_dark_env;
                    let ctx_day_t2 = Phase1SharedCtx {
                        tick: 2, // run_los = false
                        optical_rays_used: AtomicU32::new(0),
                        ..ctx_day_t1
                    };
                    let d2 = evaluate_npc_phase1(&ctx_day_t2, &indoor_bot);
                    let lit_dark = is_npc_in_dark_environment(Some(&q), glam::DVec3::new(2.5, 1.0, 2.5), 0.0);
                    let porch_dark = is_npc_in_dark_environment(Some(&q), glam::DVec3::new(6.5, 1.0, 3.0), 0.0);
                    (fired, d1.in_dark_env, d2.in_dark_env, lit_dark, porch_dark)
                },
            )
            .unwrap();

        assert!(slab_fired, "bot must engage standing target behind 1.5 m half-slab wall");
        assert!(dark_t1, "windowless enclosed bunker during daytime must detect dark environment");
        assert!(dark_t2, "indoor daytime in_dark_env must stay true on !run_los ticks (no flicker)");
        assert!(!lit_room_dark, "room lit by ceiling sea_lantern must NOT trigger flashlight");
        assert!(!day_window_dark, "daylit indoor area open to sunlit exterior must NOT trigger flashlight");

        // 3) CoverPeekKind::None counts as exhausted_cover_peeks -> escapes EngageFromCover via FlankReposition.
        let spatial = NpcSpatialIndex::default();
        let hazards = NavHazardField::default();
        let nav_budget = NpcNavBudget::default();
        let cover_budget = CoverQueryBudget::default();
        let players = [PlayerTargetSnap {
            entity: test_entity(400),
            session: PlayerSession(4),
            pos: glam::DVec3::new(5.5, 1.0, 14.0),
            vel: glam::Vec3::ZERO,
            crouching: false,
            horiz_speed_mps: 0.0,
            muzzle_flash_active: false,
            flashlight_active: false,
        }];
        let mut cover_bot = make_phase1_bot(
            1,
            TEAM_ENEMY,
            glam::DVec3::new(5.5, 1.0, 5.0),
            0.0,
            AiLodTier::ActiveCqb,
            reg.get_or_default("army"),
        );
        cover_bot.frag_count = 0;
        cover_bot.smoke_count = 0;
        cover_bot.brain.state = TacticalState::EngageFromCover;
        cover_bot.brain.state_commit_s = 0.0;
        cover_bot.cover.slot = Some(ActiveCoverSlot {
            stand_pos: glam::DVec3::new(5.5, 1.0, 5.0),
            cover_block: [5, 1, 6],
            cover_normal_xz: glam::Vec3::Z,
            peek_kind: CoverPeekKind::None,
            peek_left_pos: None,
            peek_right_pos: None,
            repeat_peek_count: 0,
            last_peek_side: 0,
        });
        let ctx_cover = Phase1SharedCtx {
            tick: 1,
            dt: FIXED_TICK_DT_S,
            vision: VisionContext::default(),
            tick_broken: None,
            spatial: &spatial,
            hazards: &hazards,
            sounds: &[],
            bullets: &[],
            players: &players,
            flashlights: &[],
            nav_budget: &nav_budget,
            cover_budget: &cover_budget,
            optical_rays_used: AtomicU32::new(0),
            squad_grenade_locked_mask: 0,
        };
        let dec_cover = evaluate_npc_phase1(&ctx_cover, &cover_bot);
        assert_eq!(
            dec_cover.state,
            TacticalState::FlankReposition,
            "CoverPeekKind::None must mark cover exhausted and trigger FlankReposition"
        );

        // 4) Stuck active_med outside RetreatAndHeal / cover is cleared so busy_action never deadlocks.
        let mut med_states = SectionStates::homogeneous(BlockStateId::AIR);
        for x in 0..16 {
            for z in 0..16 {
                med_states.set(LocalPos::new(x, 0, z), stone);
            }
        }
        let mut app = App::new();
        app.add_message::<OutboundPlayerPacket>();
        app.insert_resource(blocks.clone());
        let pos = SectionPos::new(0, 0, 0);
        let mut index = SectionIndex::new();
        let section = app.world_mut().spawn_empty().id();
        index.insert(pos, section);
        index.land(pos, section, ChunkBlocks::new(med_states), None, false);
        app.world_mut()
            .spawn((Dimension, index, DimensionTypeConfig::new(0, 16)));
        // Spawn a Creative player so T4 EmptyMap doesn't skip the tick while keeping bot unalerted (Patrol).
        app.world_mut().spawn((
            Player,
            Owner(PlayerSession(5)),
            Transform::from_xyz(5.5, 1.0, 2.0),
            PlayerGameMode(GameMode::Creative),
            PlayerMedical::default(),
        ));
        let mut med_npc = RagdollNpc::with_loadout(
            22,
            glam::DVec3::new(5.5, 1.0, 3.0),
            0.0,
            crate::npc_plugin::NpcArmorPreset::Light,
            NpcWeaponPreset::Ak12,
            Some(NpcAiRole::Assault),
            true,
        );
        med_npc.utility.active_med = Some(ActiveNpcMedAction {
            kind: NpcMedActionKind::Bandage,
            zone: BodyZone::Thorax,
            elapsed_s: 0.5,
            duration_s: 3.6,
        });
        let med_ent = app.world_mut().spawn(med_npc).id();
        app.add_systems(Update, step_npc_tactical_ai);
        app.update();
        assert!(
            app.world()
                .get::<RagdollNpc>(med_ent)
                .unwrap()
                .utility
                .active_med
                .is_none(),
            "active_med outside RetreatAndHeal/cover must be cleared to prevent permanent busy_action deadlock"
        );
    }

    #[test]
    fn attacker_team_preserved_on_whiz_and_sound_target_uses_players() {
        let reg = NpcProfileRegistry::default();
        let army = reg.get_or_default("army");
        let spatial = NpcSpatialIndex::default();
        let hazards = NavHazardField::default();
        let nav_budget = NpcNavBudget::default();
        let cover_budget = CoverQueryBudget::default();

        // 1) TEAM_FRIENDLY bot suppressed by TEAM_PMC whiz preserves TEAM_PMC (not TEAM_FRIENDLY).
        let ally_bot = make_phase1_bot(
            1,
            TEAM_FRIENDLY,
            glam::DVec3::new(0.0, 0.0, 0.0),
            0.0,
            AiLodTier::ActiveCqb,
            army,
        );
        let whiz = [BulletWhizSegment {
            start: glam::DVec3::new(0.6, 1.35, 20.0),
            end: glam::DVec3::new(0.6, 1.35, -5.0),
            shooter_team_id: TEAM_PMC,
            shooter_entity: Some(test_entity(70)),
        }];
        let ctx_whiz = Phase1SharedCtx {
            tick: 2,
            dt: FIXED_TICK_DT_S,
            vision: VisionContext::default(),
            tick_broken: None,
            spatial: &spatial,
            hazards: &hazards,
            sounds: &[],
            bullets: &whiz,
            players: &[],
            flashlights: &[],
            nav_budget: &nav_budget,
            cover_budget: &cover_budget,
            optical_rays_used: AtomicU32::new(0),
            squad_grenade_locked_mask: 0,
        };
        let dec_whiz = evaluate_npc_phase1(&ctx_whiz, &ally_bot);
        assert_eq!(
            dec_whiz.primary_threat.map(|p| p.team_id),
            Some(TEAM_PMC),
            "whiz synthetic belief must preserve real shooter_team_id"
        );

        // 2) TEAM_ENEMY bot hearing a TEAM_FRIENDLY NPC (not in ctx.players) classifies it as ThreatTargetId::Npc.
        let enemy_bot = make_phase1_bot(
            2,
            TEAM_ENEMY,
            glam::DVec3::new(0.0, 0.0, 0.0),
            0.0,
            AiLodTier::ActiveCqb,
            army,
        );
        let friendly_npc_ent = test_entity(71);
        let sounds = [AiSoundEvent {
            pos: glam::DVec3::new(0.0, 1.4, 15.0),
            kind: AiSoundKind::Gunshot {
                suppressed: false,
                is_rifle: true,
            },
            source_team_id: Some(TEAM_FRIENDLY),
            source_entity: Some(friendly_npc_ent),
            base_range_m: 75.0,
        }];
        let ctx_sound = Phase1SharedCtx {
            sounds: &sounds,
            bullets: &[],
            optical_rays_used: AtomicU32::new(0),
            ..ctx_whiz
        };
        let dec_sound = evaluate_npc_phase1(&ctx_sound, &enemy_bot);
        assert_eq!(
            dec_sound.primary_threat.map(|p| p.id),
            Some(ThreatTargetId::Npc(friendly_npc_ent)),
            "TEAM_FRIENDLY NPC sound must classify as ThreatTargetId::Npc when not in ctx.players"
        );
    }

    #[test]
    fn outnumbered_target_triggers_coordinated_rush_for_pushers_while_overwatch_holds() {
        let base = UtilityInputs {
            alerted: true,
            has_primary: true,
            has_direct_los: true,
            primary_confidence: 1.0,
            primary_age_s: 0.2,
            primary_last_visual_age_s: 0.0,
            threat_dist_m: 12.0,
            pref_max_range_m: 24.0,
            has_valid_cover: true,
            has_weapon_ammo: true,
            courage: 0.7,
            aggression: 0.65,
            cover_discipline: 0.7,
            flank_willingness: 0.6,
            outnumber_ratio: 3.0,
            designated_pusher: true,
            nearest_grenade_m: f64::INFINITY,
            ..UtilityInputs::default()
        };
        let (pusher_state, _) = select_tactical_state(&base, TacticalState::EngageFromCover, 0.0);
        assert_eq!(
            pusher_state,
            TacticalState::FlankReposition,
            "designated pusher with 3:1 numerical advantage must breach/rush instead of camping cover"
        );

        let overwatch = UtilityInputs {
            designated_pusher: false,
            ..base
        };
        let (overwatch_state, _) =
            select_tactical_state(&overwatch, TacticalState::EngageFromCover, 0.0);
        assert_eq!(
            overwatch_state,
            TacticalState::EngageFromCover,
            "non-pusher overwatch bot holds cover while pushers breach"
        );
    }

    fn drain_vocal_packets(app: &mut bevy_app::App) -> Vec<(PlayerSession, PlayerVocalEventMsg)> {
        use mcrs_minecraft_engine_shared::{PacketPayload, PacketTarget};
        use mcrs_minecraft_protocol::{Decode, VarInt, packets::common};
        app.world_mut()
            .resource_mut::<Messages<OutboundPlayerPacket>>()
            .drain()
            .filter_map(|pkt| {
                let PacketTarget::SinglePlayer(session) = pkt.target else {
                    return None;
                };
                let PacketPayload::OwnEntityState(bytes) = pkt.data else {
                    return None;
                };
                let mut slice = bytes.as_ref();
                let _ = VarInt::decode(&mut slice).ok()?;
                let common::clientbound::Payload::Raw(raw) =
                    common::clientbound::Payload::decode(&mut slice).ok()?
                else {
                    return None;
                };
                match sector0_protocol::decode_server(raw.data.0.0).ok()? {
                    ServerMessage::PlayerVocalEvent(ev) => Some((session, ev)),
                    _ => None,
                }
            })
            .collect()
    }

    fn build_walled_vocal_test_app() -> (bevy_app::App, Entity) {
        use bevy_app::{App, Update};
        use mcrs_minecraft_engine_registries::test_corpus;
        use mcrs_minecraft_engine_world::palette::{ChunkBlocks, SectionStates};
        use mcrs_minecraft_engine_world::world::dimension::DimensionTypeConfig;
        use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;
        use mcrs_voxel::{BlockStateId, LocalPos, SectionPos};

        let (blocks, _) = test_corpus();
        let stone = blocks.default_state("minecraft:stone").unwrap();
        let mut states = SectionStates::homogeneous(BlockStateId::AIR);
        for x in 0..16 {
            for z in 0..16 {
                states.set(LocalPos::new(x, 0, z), stone);
            }
            for y in 1..=3 {
                states.set(LocalPos::new(x, y, 6), stone);
            }
        }
        let mut app = App::new();
        app.add_message::<OutboundPlayerPacket>();
        app.insert_resource(blocks.clone());
        app.init_resource::<AiAcousticBus>();
        app.init_resource::<ActiveGrenades>();
        let pos = SectionPos::new(0, 0, 0);
        let mut index = SectionIndex::new();
        let section = app.world_mut().spawn_empty().id();
        index.insert(pos, section);
        index.land(pos, section, ChunkBlocks::new(states), None, false);
        app.world_mut()
            .spawn((Dimension, index, DimensionTypeConfig::new(0, 16)));
        let listener = app
            .world_mut()
            .spawn((
                Player,
                Owner(PlayerSession(1)),
                Transform::from_xyz(5.5, 1.0, 8.0),
                PlayerGameMode(GameMode::Survival),
                PlayerMedical::default(),
            ))
            .id();
        app.add_systems(Update, step_npc_tactical_ai);
        (app, listener)
    }

    #[test]
    fn stalker_vocals_squad_vs_solo_unseen_sound_respects_7s_team_cd_and_16m_solo_range() {
        use super::super::perception::GLASS_BREAK_BASE_RANGE_M;

        // 1) Squad of 3 TEAM_ENEMY bots behind a wall hearing GlassBreak -> exactly 1 VOCAL_COMBAT_HEARD_SQUAD per 7 s.
        let (mut app, player_ent) = build_walled_vocal_test_app();
        let mut squad_ents = Vec::new();
        for (idx, x) in [(1_u32, 4.5_f64), (2, 5.5), (3, 6.5)] {
            let bot = RagdollNpc::with_loadout(
                idx,
                glam::DVec3::new(x, 1.0, 4.0),
                0.0,
                crate::npc_plugin::NpcArmorPreset::Light,
                NpcWeaponPreset::Ak12,
                Some(NpcAiRole::Assault),
                true,
            );
            squad_ents.push(app.world_mut().spawn(bot).id());
        }

        let push_glass = |app: &mut bevy_app::App| {
            app.world_mut()
                .resource_mut::<AiAcousticBus>()
                .push_sound(AiSoundEvent {
                    pos: glam::DVec3::new(5.5, 1.5, 8.0),
                    kind: AiSoundKind::GlassBreak,
                    source_team_id: Some(TEAM_FRIENDLY),
                    source_entity: Some(player_ent),
                    base_range_m: GLASS_BREAK_BASE_RANGE_M,
                });
        };

        push_glass(&mut app);
        app.update();
        let vocals1 = drain_vocal_packets(&mut app);
        let squad_heard_1 = vocals1
            .iter()
            .filter(|(_, ev)| ev.vocal_kind == VOCAL_COMBAT_HEARD_SQUAD)
            .count();
        assert_eq!(
            squad_heard_1, 1,
            "3-bot squad hearing unseen noise must gate to exactly 1 VOCAL_COMBAT_HEARD_SQUAD speaker"
        );
        assert!(
            vocals1
                .iter()
                .all(|(_, ev)| ev.vocal_kind != VOCAL_COMBAT_HEARD_SOLO),
            "squad bots must not emit solo mutter"
        );

        // Immediately re-triggering within 7.0 s must be suppressed by shared squad cooldown.
        if let Some(mut bot) = app.world_mut().get_mut::<RagdollNpc>(squad_ents[1]) {
            bot.ai.alerted = false;
            bot.perception.beliefs.clear();
            bot.brain.vocal_cooldown_s = 0.0;
        }
        push_glass(&mut app);
        app.update();
        let vocals_cd = drain_vocal_packets(&mut app);
        assert!(
            vocals_cd
                .iter()
                .all(|(_, ev)| ev.vocal_kind != VOCAL_COMBAT_HEARD_SQUAD),
            "shared 7.0 s squad cooldown must block second HEARD_SQUAD speaker"
        );

        // Advance > 7.0 s (142 ticks * 0.05 s = 7.1 s), reset one bot to unalerted, re-trigger -> fires again.
        for _ in 0..142 {
            app.update();
            let _ = drain_vocal_packets(&mut app);
        }
        if let Some(mut bot) = app.world_mut().get_mut::<RagdollNpc>(squad_ents[2]) {
            bot.ai.alerted = false;
            bot.perception.beliefs.clear();
            bot.brain.vocal_cooldown_s = 0.0;
        }
        push_glass(&mut app);
        app.update();
        let vocals_after = drain_vocal_packets(&mut app);
        assert!(
            vocals_after
                .iter()
                .any(|(_, ev)| ev.vocal_kind == VOCAL_COMBAT_HEARD_SQUAD),
            "HEARD_SQUAD must fire again once 7.0 s squad cooldown expires"
        );

        // 2) Solo bot (no allies within 20 m) emits VOCAL_COMBAT_HEARD_SOLO at tighter 16.0 m range.
        let (mut solo_app, solo_player) = build_walled_vocal_test_app();
        // Far Creative listener at 18 m (> 16 m solo mutter range, < 24 m normal range).
        solo_app.world_mut().spawn((
            Player,
            Owner(PlayerSession(2)),
            Transform::from_xyz(5.5, 1.0, 22.0),
            PlayerGameMode(GameMode::Creative),
            PlayerMedical::default(),
        ));
        let solo_bot = RagdollNpc::with_loadout(
            9,
            glam::DVec3::new(5.5, 1.0, 4.0),
            0.0,
            crate::npc_plugin::NpcArmorPreset::Light,
            NpcWeaponPreset::Ak12,
            Some(NpcAiRole::Assault),
            true,
        );
        solo_app.world_mut().spawn(solo_bot);
        solo_app
            .world_mut()
            .resource_mut::<AiAcousticBus>()
            .push_sound(AiSoundEvent {
                pos: glam::DVec3::new(5.5, 1.5, 8.0),
                kind: AiSoundKind::GlassBreak,
                source_team_id: Some(TEAM_FRIENDLY),
                source_entity: Some(solo_player),
                base_range_m: GLASS_BREAK_BASE_RANGE_M,
            });
        solo_app.update();
        let solo_vocals = drain_vocal_packets(&mut solo_app);
        assert!(
            solo_vocals
                .iter()
                .any(|(sess, ev)| *sess == PlayerSession(1) && ev.vocal_kind == VOCAL_COMBAT_HEARD_SOLO),
            "near player (4 m <= 16 m) must hear solo bot VOCAL_COMBAT_HEARD_SOLO mutter"
        );
        assert!(
            !solo_vocals
                .iter()
                .any(|(sess, ev)| *sess == PlayerSession(2) && ev.vocal_kind == VOCAL_COMBAT_HEARD_SOLO),
            "far player (18 m > 16 m) must NOT hear quiet 16 m solo mutter"
        );
    }

    #[test]
    fn stalker_vocals_grenade_incoming_searching_hurt_2_5s_cd_and_death_once() {
        use crate::grenade_plugin::ActiveGrenade;

        let (mut app, player_ent) = build_walled_vocal_test_app();
        let mut bot = RagdollNpc::with_loadout(
            42,
            glam::DVec3::new(5.5, 1.0, 4.0),
            0.0,
            crate::npc_plugin::NpcArmorPreset::Light,
            NpcWeaponPreset::Ak12,
            Some(NpcAiRole::Assault),
            true,
        );
        bot.utility.frag_count = 0;
        bot.utility.smoke_count = 0;
        bot.ai.alerted = true;
        bot.brain.state = TacticalState::EngageFromCover;
        bot.brain.state_commit_s = 0.0;
        bot.perception.beliefs.upsert(ThreatBelief {
            id: ThreatTargetId::Player(player_ent),
            team_id: TEAM_FRIENDLY,
            last_pos: glam::DVec3::new(5.5, 1.0, 8.0),
            velocity_est: glam::Vec3::ZERO,
            age_s: 7.0,
            confidence: 0.65,
            direct_los: false,
            last_visual_age_s: 7.0,
            crouching: false,
            speed_mps: 0.0,
            target_session: Some(PlayerSession(1)),
        });
        let bot_ent = app.world_mut().spawn(bot).id();

        // 1) Transition into SearchLkp without direct LOS -> VOCAL_COMBAT_SEARCHING (18).
        app.update();
        let v_search = drain_vocal_packets(&mut app);
        assert!(
            v_search
                .iter()
                .any(|(_, ev)| ev.vocal_kind == VOCAL_COMBAT_SEARCHING),
            "transitioning into SearchLkp without LOS must emit VOCAL_COMBAT_SEARCHING"
        );

        // 2) Live enemy grenade nearby -> EvadeHazard + VOCAL_COMBAT_GRENADE_INCOMING (17), gated by 4 s cd.
        app.world_mut()
            .resource_mut::<ActiveGrenades>()
            .0
            .push(ActiveGrenade {
                id: 1,
                thrower_entity: Some(player_ent),
                thrower_net_id: 1,
                team_id: TEAM_FRIENDLY,
                grenade_id: "f1_frag_grenade".to_owned(),
                is_smoke: false,
                pos: glam::DVec3::new(5.5, 1.2, 5.0),
                vel: glam::Vec3::ZERO,
                remaining_fuze_s: 2.0,
                last_surface_normal: glam::Vec3::Y,
                resting: true,
                in_water: false,
                bounce_count: 1,
            });
        app.update();
        let v_gren1 = drain_vocal_packets(&mut app);
        assert!(
            v_gren1
                .iter()
                .any(|(_, ev)| ev.vocal_kind == VOCAL_COMBAT_GRENADE_INCOMING),
            "nearby live enemy grenade must emit VOCAL_COMBAT_GRENADE_INCOMING"
        );
        app.update();
        let v_gren2 = drain_vocal_packets(&mut app);
        assert!(
            v_gren2
                .iter()
                .all(|(_, ev)| ev.vocal_kind != VOCAL_COMBAT_GRENADE_INCOMING),
            "grenade incoming squad cooldown must prevent repeat spam"
        );
        app.world_mut().resource_mut::<ActiveGrenades>().0.clear();

        // 3) Taking non-lethal damage emits VOCAL_COMBAT_HURT (19) with 2.5 s per-NPC cooldown.
        if let Some(mut npc) = app.world_mut().get_mut::<RagdollNpc>(bot_ent) {
            let _ = apply_anatomical_damage(
                &mut npc.medical,
                AnatomicalHit::default_for(BodyZone::LeftArm),
                15.0,
                DamageCause::Ballistic,
                5.45,
                0.0,
                100.0,
                0.9,
            );
        }
        app.update();
        let v_hurt1 = drain_vocal_packets(&mut app);
        assert!(
            v_hurt1.iter().any(|(_, ev)| ev.vocal_kind == VOCAL_COMBAT_HURT),
            "non-lethal damage must emit VOCAL_COMBAT_HURT"
        );
        if let Some(mut npc) = app.world_mut().get_mut::<RagdollNpc>(bot_ent) {
            let _ = apply_anatomical_damage(
                &mut npc.medical,
                AnatomicalHit::default_for(BodyZone::RightArm),
                10.0,
                DamageCause::Ballistic,
                5.45,
                0.0,
                100.0,
                0.9,
            );
        }
        app.update();
        let v_hurt_cd = drain_vocal_packets(&mut app);
        assert!(
            v_hurt_cd
                .iter()
                .all(|(_, ev)| ev.vocal_kind != VOCAL_COMBAT_HURT),
            "2.5 s per-NPC cooldown must suppress back-to-back VOCAL_COMBAT_HURT"
        );
        for _ in 0..52 {
            app.update();
            let _ = drain_vocal_packets(&mut app);
        }
        if let Some(mut npc) = app.world_mut().get_mut::<RagdollNpc>(bot_ent) {
            let _ = apply_anatomical_damage(
                &mut npc.medical,
                AnatomicalHit::default_for(BodyZone::LeftLeg),
                10.0,
                DamageCause::Ballistic,
                5.45,
                0.0,
                100.0,
                0.9,
            );
        }
        app.update();
        let v_hurt2 = drain_vocal_packets(&mut app);
        assert!(
            v_hurt2.iter().any(|(_, ev)| ev.vocal_kind == VOCAL_COMBAT_HURT),
            "VOCAL_COMBAT_HURT must emit again after 2.5 s cooldown expires"
        );

        // 4) Transitioning to Dead emits VOCAL_COMBAT_DEATH (20) exactly once (not HURT).
        if let Some(mut npc) = app.world_mut().get_mut::<RagdollNpc>(bot_ent) {
            npc.medical.life_state = LifeState::Dead;
            npc.sync_posture_from_medical();
        }
        app.update();
        let v_death1 = drain_vocal_packets(&mut app);
        assert_eq!(
            v_death1
                .iter()
                .filter(|(_, ev)| ev.vocal_kind == VOCAL_COMBAT_DEATH)
                .count(),
            1,
            "dying NPC must emit VOCAL_COMBAT_DEATH once"
        );
        assert!(
            v_death1
                .iter()
                .all(|(_, ev)| ev.vocal_kind != VOCAL_COMBAT_HURT),
            "fatal transition must emit DEATH rather than HURT"
        );
        for _ in 0..3 {
            app.update();
            let v_after = drain_vocal_packets(&mut app);
            assert!(
                v_after
                    .iter()
                    .all(|(_, ev)| ev.vocal_kind != VOCAL_COMBAT_DEATH),
                "VOCAL_COMBAT_DEATH must never repeat on subsequent ticks"
            );
        }
    }

    #[test]
    fn grenade_evade_goal_latches_past_rolling_grenade_and_avoids_blocking_wall() {
        let npc_pos = glam::DVec3::new(0.0, 64.0, 0.0);
        // Solid wall directly behind the NPC at x <= -2.0 (so straight away from a grenade at +X is blocked).
        let walkable = |x: f64, ref_y: f64, _z: f64| -> Option<f64> {
            (x > -2.0).then_some(ref_y)
        };
        let mut hazards = NavHazardField::default();
        hazards.grenade_centers.push((glam::DVec3::new(0.5, 64.0, 0.0), 8.0));
        let (_, _, _, hint1) = evaluate_immediate_hazards(npc_pos, &hazards);
        let (goal1, latch1) =
            resolve_hazard_escape_goal_with(npc_pos, hint1, None, 0.0, 0.05, 1.0, walkable);
        let g1 = goal1.expect("should pick an unobstructed lateral escape goal");
        assert!(g1.x > -2.0, "escape goal must not land inside blocking wall: {g1:?}");
        assert!(
            g1.distance(glam::DVec3::new(0.5, 64.0, 0.0)) > 4.0,
            "escape goal must move safely away from grenade: {g1:?}"
        );
        assert!(latch1 > 0.8);

        // Grenade rolls right past NPC feet from +0.5 X to -0.4 X: latched goal must NOT flip 180 deg!
        hazards.grenade_centers[0].0 = glam::DVec3::new(-0.4, 64.0, 0.0);
        let (_, _, _, hint2) = evaluate_immediate_hazards(npc_pos, &hazards);
        let (goal2, latch2) =
            resolve_hazard_escape_goal_with(npc_pos, hint2, goal1, latch1, 0.05, 1.0, walkable);
        assert_eq!(
            goal2, goal1,
            "rolling grenade must not flip-flop latched evade goal tick-to-tick"
        );
        assert!(latch2 < latch1 && latch2 > 0.0);
    }
}
