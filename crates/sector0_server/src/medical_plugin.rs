mod persistence;
pub mod pose;
mod provisions;

use std::collections::{HashMap, HashSet};

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{Message, MessageReader, MessageWriter};
use bevy_ecs::prelude::{
    Commands, DetectChanges, DetectChangesMut, IntoScheduleConfigs, Query, Res, ResMut, Resource,
    Single, With,
};
use bevy_ecs::system::SystemParam;
use bevy_math::DVec3;
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_item::Slots;
use mcrs_minecraft_engine_player::{
    PoseSystems, TeleportState, player_network_id, process_movement,
};
use mcrs_minecraft_engine_shared::{OutboundPlayerPacket, PacketPayload, to};
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::{DimensionView, WorldView};
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_item_component::{Count, CustomData};
use mcrs_minecraft_item_table::ItemTable;
use mcrs_minecraft_pose::Pose;
use mcrs_minecraft_protocol_game::clientbound::ClientboundSystemChatPacket;
use mcrs_minecraft_text::{RawText, Text};
use mcrs_minecraft_vanilla_inventory::VanillaInventoryRequests;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, BlockStateId};
use sector0_data::vehicle::WheelSide;
use sector0_medical::armor_hook::evaluate_environmental_armor_mitigation;
use sector0_medical::{
    ActiveSession, ActivityLevel, AnatomicalBatchHit, AnatomicalHit, ArmorLoadout,
    BallisticWoundParams, BodyZone, CabContext, DISMEMBER_CALIBER_MM, DamageCause,
    DismembermentKind, LifeState, LimpMode, MedicalDamageOutcome, PlayerMedicalState,
    ProvisionKind, SessionRejectReason, TargetRef, TreatmentLedger, apply_anatomical_damage_batch,
    apply_anatomical_damage_with_params, apply_blacked_leg_sprint_tick, apply_provision_portion,
    classify_unified_dismemberment, recompute_pain, step_physiology,
};
use sector0_protocol::messages::{
    ArmorImpactEventMsg, BodyZone as ProtoBodyZone, CORPSE_HIT_ZONE_UNKNOWN, ClientMessage,
    CorpseBinding, CorpsePostMortemUpdateMsg, CorpseRagdollMsg, DetailedZoneEntry,
    DismembermentKind as ProtoDismember, LifeStateKind, MUTILATION_STAGE_CRUSHED,
    MUTILATION_STAGE_DESTROYED, MUTILATION_STAGE_PARTIAL, MedicalDetailedStateMsg,
    MedicalHoldSyncMsg, MedicalInspectSnapshotMsg, MedicalSessionAckMsg, MedicalStateMsg,
    NpcPosture, PeerMedicalVisualSyncMsg, PlayerStanceSyncMsg, PlayerVocalEventMsg, ServerMessage,
    VOCAL_PAIN_BLEED_WEAK, VOCAL_PAIN_BURN, VOCAL_PAIN_FRACTURE, VOCAL_PAIN_SHARP_HIT,
    VOCAL_PAIN_STOMACH_NAUSEA, WeaponModsWire, WoundWireEntry, ZoneHealthEntry, mutilation_stage,
    raise_mutilation_stage, set_mutilation_quadrant, sync_destroyed_mask_from_mutilation,
};

use crate::add_dimension_scoped_plugin;
use crate::destruct_plugin::{TickBrokenBlocks, is_block_solid};
use crate::equipment_items::EquipmentRequestSource;
use crate::interact_plugin::is_water_source_block;
use crate::medical_items::{
    ITEM_ID_CANTEEN_WATER, consume_slot_charges, held_medical_item, med_item_id_from_kind,
    provision_kind_from_id, read_slot_medical_item, refill_canteen_slot,
};
use crate::net_bridge::{Sector0ClientPacket, broadcast_sector0, send_sector0_to_player};
use crate::npc_plugin::{
    DeathStaggerInput, RagdollNpc, TrackBand, ZONE_BIT_HEAD, ZONE_BIT_LEFT_ARM, ZONE_BIT_LEFT_LEG,
    ZONE_BIT_OBLITERATED, ZONE_BIT_RIGHT_ARM, ZONE_BIT_RIGHT_LEG, ZONE_BIT_STOMACH,
    ZONE_BIT_THORAX, evaluate_corpse_mutilation_stage, probe_track_crush_zones,
    select_bodycam_stagger,
};
use crate::proving_ground::GROUND_SURFACE_Y;
use crate::vehicle_plugin::{
    Vehicle, VehicleCatalog, VehicleOccupant, build_seat_occupancy_msg_from_lookup,
    find_safe_exit_position,
};
use crate::weapon_plugin::{PlayerArmorLoadout, PlayerStanceServerState};

const FIXED_TICK_DT_S: f32 = 0.05;
const BASE_WALK_SPEED_MPS: f64 = 4.35;
const BASE_PAINKILLER_SPRINT_MPS: f64 = 6.6;
const SPRINT_DETECT_SPEED_MPS: f64 = 5.0;
const WALK_DETECT_SPEED_MPS: f64 = 0.6;
const FALL_DAMAGE_MIN_BLOCKS: f32 = 5.0;
const FALL_TELEPORT_MAX_STEP_Y_M: f64 = 6.0;
const FALL_LANDING_STEADY_TICKS: u8 = 2;
const KNOCKDOWN_MIN_IMPULSE_MPS: f32 = 5.5;
const GETTING_UP_DURATION_S: f32 = 1.1;
const RESPAWN_DELAY_S: f32 = 0.0;
const PLAYER_CORPSE_LIFETIME_S: f32 = 600.0;
const ALLY_TREAT_MAX_DIST_M: f64 = 2.5;
const PEER_VISUAL_RANGE_M: f64 = 48.0;
const TRACK_CRUSH_MIN_SPEED_MPS: f32 = 0.35;
const DETAILED_PERIODIC_SYNC_TICKS: u32 = 20;
const PLAYER_RESPAWN_POS: [f64; 3] = [0.0, GROUND_SURFACE_Y as f64, 2.0];

// Wire status tags for `MedicalSessionAck (0x2A)`.
pub const ACK_ACCEPTED: u8 = 0;
pub const ACK_STEP_OK: u8 = 1;
pub const ACK_COMPLETED: u8 = 2;
pub const ACK_CANCELLED: u8 = 3;
pub const ACK_REJECTED_CAB_CRAMPED: u8 = 4;
pub const ACK_REJECTED_BUSY: u8 = 5;
pub const ACK_REJECTED_OUT_OF_RANGE: u8 = 6;
pub const ACK_REJECTED_INVALID_ITEM: u8 = 7;

// Wire animation tags for `PeerMedicalVisualSync (0x2B)`.
pub const ANIM_NONE: u8 = 0;
pub const ANIM_SELF_BANDAGE: u8 = 1;
pub const ANIM_SELF_INJECT: u8 = 2;
pub const ANIM_SELF_PILLS: u8 = 3;
pub const ANIM_SELF_SURGERY: u8 = 4;
pub const ANIM_SELF_EAT_DRINK: u8 = 5;
pub const ANIM_TREAT_ALLY_KNEEL: u8 = 6;
pub const ANIM_VOMIT_BEND: u8 = 7;

// Wire posture tags for `MedicalDetailedState (0x28)` & `PeerMedicalVisualSync (0x2B)`.
pub const POSTURE_NORMAL: u8 = 0;
pub const POSTURE_KNOCKED_DOWN: u8 = 1;
pub const POSTURE_GETTING_UP: u8 = 2;

#[derive(Component, Debug, Clone, Default)]
pub struct PlayerMedical(pub PlayerMedicalState);

#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
pub enum PlayerPostureState {
    #[default]
    Normal,
    KnockedDown {
        remaining_s: f32,
        impulse: [f32; 3],
    },
    GettingUp {
        remaining_s: f32,
    },
}

impl PlayerPostureState {
    pub fn wire_posture_and_impulse(self) -> (u8, [f32; 3]) {
        match self {
            Self::Normal => (POSTURE_NORMAL, [0.0; 3]),
            Self::KnockedDown { impulse, .. } => (POSTURE_KNOCKED_DOWN, impulse),
            Self::GettingUp { .. } => (POSTURE_GETTING_UP, [0.0; 3]),
        }
    }

    pub const fn is_immobilized(self) -> bool {
        matches!(self, Self::KnockedDown { .. } | Self::GettingUp { .. })
    }
}

#[derive(Component, Debug, Clone, Copy, Default)]
pub(crate) struct LastTrackedPos(pub Option<DVec3>);

#[derive(Component, Debug, Clone, Copy, Default)]
pub struct LastVerticalVelocity {
    pub prev_sim_pos: Option<DVec3>,
    last_step: glam::Vec3,
    pub fall_distance_m: f32,
    pub steady_ground_ticks: u8,
    pub dead_elapsed_s: f32,
}

impl LastVerticalVelocity {
    fn track_step(&mut self, current: DVec3) {
        self.last_step = self.sample_step(current).with_y(0.);
        self.prev_sim_pos = Some(current);
    }

    fn entry_velocity(&self, current: DVec3) -> glam::Vec3 {
        // Input can arrive one tick later than the medical event. Bridge only
        // a single missing sample, never a correction or a change of seat.
        if self.prev_sim_pos == Some(current) && current.is_finite() {
            return self.last_step;
        }
        self.sample_step(current)
    }

    fn sample_step(&self, current: DVec3) -> glam::Vec3 {
        let Some(previous) = self.prev_sim_pos else {
            return glam::Vec3::ZERO;
        };
        let delta = current - previous;
        // A teleport or a correction must not become a launch velocity.
        if !delta.is_finite() || delta.x.hypot(delta.z) > 0.8 || delta.y.abs() > 1.5 {
            return glam::Vec3::ZERO;
        }
        glam::Vec3::from_array(delta.as_vec3().to_array()) / FIXED_TICK_DT_S
    }
}

/// Voxel environment around a player's feet/body affecting fall accumulation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FallSurfaceContext {
    pub in_water: bool,
    pub on_climbable: bool,
    pub on_stairs_or_slab: bool,
}

fn is_fall_reset_water_block(blocks: &Blocks, state_id: BlockStateId) -> bool {
    if state_id == BlockStateId::AIR {
        return false;
    }
    let Some(entry) = blocks.0.owner(state_id) else {
        return false;
    };
    let path = entry.identifier.path();
    path == "water"
        || path == "bubble_column"
        || entry
            .value_of(state_id, "waterlogged")
            .is_some_and(|v| v.renders_to("true"))
}

fn is_climbable_block_name(path: &str) -> bool {
    matches!(
        path,
        "ladder"
            | "vine"
            | "weeping_vines"
            | "weeping_vines_plant"
            | "twisting_vines"
            | "twisting_vines_plant"
            | "cave_vines"
            | "cave_vines_plant"
            | "scaffolding"
    )
}

fn is_stairs_or_slab_block_name(path: &str) -> bool {
    path.ends_with("_stairs") || path.ends_with("_slab")
}

pub(crate) fn sample_fall_surface_context(
    pos: DVec3,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
) -> FallSurfaceContext {
    let (Some(dim_view), Some(blocks_ref)) = (view, blocks) else {
        return FallSurfaceContext::default();
    };
    if !pos.is_finite() {
        return FallSurfaceContext::default();
    }
    let bx = pos.x.floor() as i32;
    let bz = pos.z.floor() as i32;
    let feet_y = pos.y.floor() as i32;
    let body_y = (pos.y + 0.9).floor() as i32;
    let support_y = (pos.y - 0.15).floor() as i32;

    let sample_state = |y: i32| -> Option<BlockStateId> {
        if !tick_broken.is_empty() && tick_broken.contains(&[bx, y, bz]) {
            return None;
        }
        dim_view.block(BlockPos::new(bx, y, bz)).ok()
    };

    let mut ctx = FallSurfaceContext::default();
    for y in [feet_y, body_y] {
        if let Some(st) = sample_state(y) {
            if is_fall_reset_water_block(blocks_ref, st) {
                ctx.in_water = true;
            }
            if let Some(entry) = blocks_ref.0.owner(st)
                && is_climbable_block_name(entry.identifier.path())
            {
                ctx.on_climbable = true;
            }
        }
    }
    for y in [feet_y, support_y] {
        if let Some(st) = sample_state(y)
            && let Some(entry) = blocks_ref.0.owner(st)
            && is_stairs_or_slab_block_name(entry.identifier.path())
        {
            ctx.on_stairs_or_slab = true;
        }
    }
    ctx
}

/// Tracks continuous vertical descent in blocks and returns `Some(fall_blocks)` only upon landing
/// from a drop of at least `5.0` blocks (immune to normal 1.25-block jumps and 1-tick TCP lulls).
/// Resets fall distance when entering water, climbing ladders/vines/scaffolding, or stepping down
/// stairs/slabs without an airborne fall.
pub fn step_fall_impact_blocks_in_env(
    kin: &mut LastVerticalVelocity,
    dy: f64,
    horiz_dist: f64,
    surface: FallSurfaceContext,
) -> Option<f32> {
    if surface.in_water || surface.on_climbable {
        kin.fall_distance_m = 0.0;
        kin.steady_ground_ticks = 0;
        return None;
    }
    // Small step-downs along stairs/slabs without an airborne drop must not accumulate fall distance.
    if surface.on_stairs_or_slab
        && dy.is_finite()
        && dy >= -1.05
        && dy <= 0.02
        && kin.fall_distance_m < 1.25
    {
        kin.fall_distance_m = 0.0;
        kin.steady_ground_ticks = 0;
        return None;
    }
    if !dy.is_finite()
        || !horiz_dist.is_finite()
        || horiz_dist > 3.5
        || dy < -FALL_TELEPORT_MAX_STEP_Y_M
        || dy > 4.0
    {
        kin.fall_distance_m = 0.0;
        kin.steady_ground_ticks = 0;
        return None;
    }
    if dy < -0.005 {
        kin.fall_distance_m = (kin.fall_distance_m + (-dy) as f32).min(128.0);
        kin.steady_ground_ticks = 0;
        return None;
    }
    if dy > 0.02 {
        let impact = (kin.fall_distance_m >= FALL_DAMAGE_MIN_BLOCKS).then_some(kin.fall_distance_m);
        kin.fall_distance_m = 0.0;
        kin.steady_ground_ticks = 0;
        return impact;
    }
    kin.steady_ground_ticks = kin.steady_ground_ticks.saturating_add(1);
    if kin.steady_ground_ticks >= FALL_LANDING_STEADY_TICKS {
        let impact = (kin.fall_distance_m >= FALL_DAMAGE_MIN_BLOCKS).then_some(kin.fall_distance_m);
        kin.fall_distance_m = 0.0;
        kin.steady_ground_ticks = 0;
        return impact;
    }
    None
}

/// Convenience wrapper for `step_fall_impact_blocks_in_env` in open air / solid ground.
pub fn step_fall_impact_blocks(
    kin: &mut LastVerticalVelocity,
    dy: f64,
    horiz_dist: f64,
) -> Option<f32> {
    step_fall_impact_blocks_in_env(kin, dy, horiz_dist, FallSurfaceContext::default())
}

/// Independent resting corpse record tracked for `60 s` so tank tracks, large shells, and heavy
/// blasts can dismember or crush a dead player's body post-mortem without ever affecting the
/// respawned live player.
#[derive(Component, Debug, Clone)]
pub struct PlayerCorpseEntity {
    pub(crate) birth: Option<CorpseRagdollMsg>,
    pub(crate) velocity: glam::Vec3,
    pub(crate) fall_progress: f32,
    pub corpse_id: u32,
    pub owner_entity_id: u32,
    pub pos: DVec3,
    pub lean_dir_rad: f32,
    pub posture: NpcPosture,
    pub destroyed_zones_mask: u8,
    pub mutilation_mask: u16,
    pub corpse_zone_dmg: [f32; 7],
    pub armor: ArmorLoadout,
    pub lifetime_s: f32,
    pub event_seq: u16,
}

impl PlayerCorpseEntity {
    fn advance(
        &mut self,
        world: Option<&crate::vehicle_plugin::McrsWorldVoxelQuery<'_>>,
        probe: bool,
        dt: f32,
    ) -> bool {
        let old = self.pos;
        let mut position = glam::DVec3::from_array(old.to_array());
        let duration = crate::npc_plugin::fall::fall_duration_for_stagger(
            self.birth
                .as_ref()
                .and_then(|b| b.binding)
                .and_then(|k| k.stagger),
        );
        crate::npc_plugin::fall::step_root_with_duration(
            &mut position,
            &mut self.velocity,
            &mut self.fall_progress,
            world,
            probe,
            dt,
            duration,
        );
        self.pos = DVec3::from_array(position.to_array());
        self.pos != old
    }

    fn snapshot(&self) -> Option<CorpseRagdollMsg> {
        let mut frame = self.birth.clone()?;
        let key = frame.binding.as_mut()?;
        key.age_ms = if self.lifetime_s <= 0. {
            60_000
        } else {
            ((PLAYER_CORPSE_LIFETIME_S - self.lifetime_s) * 1000.)
                .round()
                .clamp(1., 59_999.) as u16
        };
        key.event_seq = self.event_seq;
        key.destroyed_mask = self.destroyed_zones_mask;
        key.mutilation_mask = self.mutilation_mask;
        frame.pos = self.pos.to_array();
        Some(frame)
    }
}

#[derive(Debug, Clone)]
struct PeerVisualEntry {
    anim_kind: u8,
    held_item_id: String,
    target_kind: u8,
    target_id: u32,
    expires_at_s: Option<f32>,
    started_tick: u32,
    portion: Option<provisions::Portion>,
    event_seq: u16,
}

impl Default for PeerVisualEntry {
    fn default() -> Self {
        Self {
            anim_kind: ANIM_NONE,
            held_item_id: String::new(),
            target_kind: 0,
            target_id: 0,
            expires_at_s: None,
            started_tick: 0,
            portion: None,
            event_seq: 0,
        }
    }
}

const VOCAL_BROADCAST_RANGE_M: f64 = 18.0;

#[derive(Resource, Debug, Default)]
pub struct MedicalRuntimeState {
    pub ledger: TreatmentLedger,
    pub sim_time_s: f32,
    next_corpse_id: u32,
    last_stagger: HashMap<u32, u8>,
    body_viewers: HashMap<Entity, u8>,
    peer_visuals: HashMap<u32, PeerVisualEntry>,
    impaired_postures: HashMap<u32, u8>,
    vocal_cooldowns_s: HashMap<(u32, u8), f32>,
    sync_tick: u32,
    last_hold_request: HashMap<u32, u32>,
    holds: HashMap<u32, PendingHold>,
    hold_resolutions: Vec<HoldResolution>,
}

impl MedicalRuntimeState {
    // Commands and other systems can set the posture outside the damage tick.
    // Send transitions immediately and repeat active states for new observers.
    fn posture_update(&mut self, id: u32, posture: u8, periodic: bool) -> bool {
        if posture == POSTURE_NORMAL {
            self.impaired_postures.remove(&id).is_some()
        } else {
            self.impaired_postures.insert(id, posture) != Some(posture) || periodic
        }
    }

    fn select_player_stagger(
        &mut self,
        owner: u32,
        corpse_id: u32,
        mut input: DeathStaggerInput,
    ) -> Option<u8> {
        input.seed = owner
            .wrapping_mul(37)
            .wrapping_add(corpse_id.wrapping_mul(13));
        input.last_stagger = self.last_stagger.get(&owner).copied();
        let chosen = select_bodycam_stagger(input);
        if let Some(k) = chosen {
            self.last_stagger.insert(owner, k);
        }
        chosen
    }

    pub fn alloc_corpse_id(&mut self) -> u32 {
        self.next_corpse_id = self.next_corpse_id.wrapping_add(1).max(1);
        self.next_corpse_id
    }

    fn set_peer_visual(
        &mut self,
        entity_id: u32,
        anim_kind: u8,
        held_item_id: impl Into<String>,
        target_kind: u8,
        target_id: u32,
        duration_s: Option<f32>,
    ) -> u16 {
        let now = self.sim_time_s;
        let entry = self.peer_visuals.entry(entity_id).or_default();
        entry.started_tick = self.sync_tick;
        entry.portion = None;
        entry.anim_kind = anim_kind;
        entry.held_item_id = held_item_id.into();
        entry.target_kind = target_kind;
        entry.target_id = target_id;
        entry.expires_at_s = duration_s.map(|d| now + d.max(0.0));
        entry.event_seq = entry.event_seq.wrapping_add(1);
        entry.event_seq
    }

    fn clear_peer_visual(&mut self, entity_id: u32) -> bool {
        let Some(entry) = self.peer_visuals.get_mut(&entity_id) else {
            return false;
        };
        if entry.anim_kind == ANIM_NONE && entry.held_item_id.is_empty() {
            return false;
        }
        entry.anim_kind = ANIM_NONE;
        entry.portion = None;
        entry.held_item_id.clear();
        entry.target_kind = 0;
        entry.target_id = 0;
        entry.expires_at_s = None;
        entry.event_seq = entry.event_seq.wrapping_add(1);
        true
    }

    fn try_claim_vocal_slot(
        &mut self,
        entity_id: u32,
        vocal_kind: u8,
        min_interval_s: f32,
    ) -> bool {
        let now = self.sim_time_s;
        let next_allowed = self
            .vocal_cooldowns_s
            .entry((entity_id, vocal_kind))
            .or_insert(-999.0);
        if now < *next_allowed {
            return false;
        }
        *next_allowed = now + min_interval_s.max(0.2);
        true
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_player_vocal_within_range(
    runtime: &mut MedicalRuntimeState,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    peer_positions: &[(PlayerSession, DVec3)],
    entity_id: u32,
    vocal_kind: u8,
    intensity_01: f32,
    pos: DVec3,
    min_interval_s: f32,
) {
    if !runtime.try_claim_vocal_slot(entity_id, vocal_kind, min_interval_s) {
        return;
    }
    let intensity_q = (intensity_01.clamp(0.0, 1.0) * 255.0).round() as u8;
    let msg = ServerMessage::PlayerVocalEvent(PlayerVocalEventMsg {
        entity_id,
        vocal_kind,
        intensity_q,
        pos: [pos.x, pos.y + 1.50, pos.z],
    });
    let max_sq = VOCAL_BROADCAST_RANGE_M * VOCAL_BROADCAST_RANGE_M;
    let targets = peer_positions
        .iter()
        .filter(|(_, p)| (*p - pos).length_squared() <= max_sq)
        .map(|(s, _)| *s);
    broadcast_sector0(packets, targets, &msg);
}

#[derive(Message, Clone, Copy, Debug)]
pub struct PlayerMedicalDamageEvent {
    pub player: Entity,
    pub hit: AnatomicalHit,
    pub damage: f32,
    pub cause: DamageCause,
    pub caliber_mm: f32,
    pub overpressure_kpa: f32,
    pub blast_dist_m: f32,
    pub impulse: [f32; 3],
    pub ballistic_wound: Option<BallisticWoundParams>,
    pub shrapnel_rng_unit: Option<f32>,
}

impl PlayerMedicalDamageEvent {
    pub fn simple(
        player: Entity,
        zone: BodyZone,
        damage: f32,
        cause: DamageCause,
        impulse: [f32; 3],
    ) -> Self {
        Self {
            player,
            hit: AnatomicalHit::default_for(zone),
            damage,
            cause,
            caliber_mm: 0.0,
            overpressure_kpa: 0.0,
            blast_dist_m: 100.0,
            impulse,
            ballistic_wound: None,
            shrapnel_rng_unit: None,
        }
    }
}

#[derive(Clone, Default)]
pub struct Sector0MedicalPlugin;

impl Plugin for Sector0MedicalPlugin {
    fn build(&self, app: &mut App) {
        // Both the host's join reader and each dimension's writer need the key.
        persistence::register(app);
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            let _ = sub_app.try_register_required_components::<Player, PlayerMedical>();
            let _ = sub_app.try_register_required_components::<Player, PlayerPostureState>();
            let _ = sub_app.try_register_required_components::<Player, LastTrackedPos>();
            let _ = sub_app.try_register_required_components::<Player, LastVerticalVelocity>();
            sub_app
                .init_resource::<MedicalRuntimeState>()
                .init_resource::<pose::TreatmentBodies>();
            sub_app.add_message::<PlayerMedicalDamageEvent>();
            sub_app.add_systems(
                FixedUpdate,
                clamp_impaired_player_movement
                    .in_set(TickSet::ClientInput)
                    .after(process_movement),
            );
            sub_app.add_systems(
                FixedUpdate,
                (
                    process_medical_client_packets,
                    step_medical_simulation,
                    advance_medical_holds,
                    pose::sample,
                    pose::moving::sample,
                    publish_medical_holds,
                )
                    .chain()
                    .in_set(TickSet::Simulate)
                    .after(crate::destruct_plugin::process_explosions),
            );
            sub_app.add_systems(
                FixedUpdate,
                override_downed_pose
                    .after(PoseSystems::Select)
                    .before(PoseSystems::Publish),
            );
        });
    }
}

pub(crate) fn impact_cue(
    entity_id: u32,
    corpse_id: u32,
    event_seq: u16,
    hit: AnatomicalHit,
) -> ServerMessage {
    ServerMessage::PlayerImpactCue {
        entity_id,
        corpse_id,
        event_seq,
        zone: to_proto_zone(hit.zone),
        side: hit.surface_side.min(3),
    }
}

pub fn to_proto_zone(z: BodyZone) -> ProtoBodyZone {
    match z {
        BodyZone::Head => ProtoBodyZone::Head,
        BodyZone::Thorax => ProtoBodyZone::Thorax,
        BodyZone::Stomach => ProtoBodyZone::Stomach,
        BodyZone::LeftArm => ProtoBodyZone::LeftArm,
        BodyZone::RightArm => ProtoBodyZone::RightArm,
        BodyZone::LeftLeg => ProtoBodyZone::LeftLeg,
        BodyZone::RightLeg => ProtoBodyZone::RightLeg,
    }
}

pub fn from_proto_zone(z: ProtoBodyZone) -> BodyZone {
    match z {
        ProtoBodyZone::Head => BodyZone::Head,
        ProtoBodyZone::Thorax => BodyZone::Thorax,
        ProtoBodyZone::Stomach => BodyZone::Stomach,
        ProtoBodyZone::LeftArm => BodyZone::LeftArm,
        ProtoBodyZone::RightArm => BodyZone::RightArm,
        ProtoBodyZone::LeftLeg => BodyZone::LeftLeg,
        ProtoBodyZone::RightLeg => BodyZone::RightLeg,
    }
}

pub fn zone_bit_mask_for(z: BodyZone) -> u8 {
    match z {
        BodyZone::Head => ZONE_BIT_HEAD,
        BodyZone::Thorax => ZONE_BIT_THORAX,
        BodyZone::Stomach => ZONE_BIT_STOMACH,
        BodyZone::LeftArm => ZONE_BIT_LEFT_ARM,
        BodyZone::RightArm => ZONE_BIT_RIGHT_ARM,
        BodyZone::LeftLeg => ZONE_BIT_LEFT_LEG,
        BodyZone::RightLeg => ZONE_BIT_RIGHT_LEG,
    }
}

fn detailed_zones_wire(state: &PlayerMedicalState) -> [DetailedZoneEntry; 7] {
    state.zones.map(|z| DetailedZoneEntry {
        zone: to_proto_zone(z.zone),
        hp: z.hp,
        max_hp_cap: z.max_hp,
        base_max_hp: z.base_max_hp,
        dressings_mask: z.dressings_mask,
        wounds: z
            .iter_wounds()
            .map(|w| WoundWireEntry {
                wound_id: w.wound_id,
                kind: w.kind as u8,
                severity_01: w.severity_01,
                surface_side: w.surface_side,
                surface_u: w.surface_u,
                surface_v: w.surface_v,
            })
            .collect(),
    })
}

pub fn build_medical_state_msg(entity_id: u32, state: &PlayerMedicalState) -> MedicalStateMsg {
    let (life_state, bleedout_s) = match state.life_state {
        LifeState::Alive => (LifeStateKind::Alive, 0.0),
        LifeState::Downed { bleedout_s } => (LifeStateKind::Downed, bleedout_s),
        LifeState::Dead => (LifeStateKind::Dead, 0.0),
    };
    let zones = state.zones.map(|z| ZoneHealthEntry {
        zone: to_proto_zone(z.zone),
        hp: z.hp,
        max_hp: z.max_hp,
        fractured: z.fractured,
        bleeding: z.bleeding,
    });
    MedicalStateMsg {
        entity_id,
        life_state,
        bleedout_s,
        movement_speed_mult: state.movement_speed_mult,
        aim_sway_mult: state.aim_sway_mult,
        zones,
    }
}

pub fn build_detailed_state_msg(
    entity_id: u32,
    state: &PlayerMedicalState,
    posture: PlayerPostureState,
    death_elapsed_s: f32,
) -> MedicalDetailedStateMsg {
    let (life_state, bleedout_s) = match state.life_state {
        LifeState::Alive => (LifeStateKind::Alive, 0.0),
        LifeState::Downed { bleedout_s } => (LifeStateKind::Downed, bleedout_s),
        LifeState::Dead => (LifeStateKind::Dead, 0.0),
    };
    let (posture_u8, knockdown_impulse) = posture.wire_posture_and_impulse();
    let impaired_arm_flags = u8::from(state.weapon_mods.left_arm_impaired)
        | (u8::from(state.weapon_mods.right_arm_impaired) << 1);
    MedicalDetailedStateMsg {
        entity_id,
        life_state,
        bleedout_s,
        death_elapsed_s: if state.life_state == LifeState::Dead && death_elapsed_s.is_finite() {
            death_elapsed_s.max(0.0)
        } else {
            0.0
        },
        posture: posture_u8,
        knockdown_impulse,
        energy: state.meta.energy,
        hydration: state.meta.hydration,
        pain_01: state.meta.pain_01,
        effective_pain_01: state.meta.effective_pain_01,
        painkiller_s: state.meta.painkiller_s,
        painkiller_strength: state.meta.painkiller_strength,
        toxicity_01: state.meta.toxicity_01,
        nausea_01: state.meta.nausea_01,
        adrenaline_s: state.meta.adrenaline_s,
        vomit_event_seq: state.meta.vomit_event_seq,
        cough_event_seq: state.meta.cough_event_seq,
        limp_mode: state.limp_mode.wire_tag(),
        movement_speed_mult: state.movement_speed_mult,
        weapon_mods: WeaponModsWire {
            aim_sway_mult: state.weapon_mods.aim_sway_mult,
            recoil_mult: state.weapon_mods.recoil_mult,
            ads_speed_mult: state.weapon_mods.ads_speed_mult,
            reload_speed_mult: state.weapon_mods.reload_speed_mult,
            med_procedure_speed_mult: state.weapon_mods.med_procedure_speed_mult,
            impaired_arm_flags,
        },
        zones: detailed_zones_wire(state),
    }
}

pub fn build_inspect_snapshot_msg(
    target_kind: u8,
    target_id: u32,
    state: &PlayerMedicalState,
) -> MedicalInspectSnapshotMsg {
    let (life_state, bleedout_s) = match state.life_state {
        LifeState::Alive => (LifeStateKind::Alive, 0.0),
        LifeState::Downed { bleedout_s } => (LifeStateKind::Downed, bleedout_s),
        LifeState::Dead => (LifeStateKind::Dead, 0.0),
    };
    MedicalInspectSnapshotMsg {
        target_kind,
        target_id,
        life_state,
        bleedout_s,
        pain_01: state.meta.pain_01,
        toxicity_01: state.meta.toxicity_01,
        zones: detailed_zones_wire(state),
    }
}

fn build_peer_visual_msg(
    entity_id: u32,
    state: &PlayerMedicalState,
    posture: PlayerPostureState,
    entry: Option<&PeerVisualEntry>,
) -> PeerMedicalVisualSyncMsg {
    let (posture_u8, knockdown_impulse) = posture.wire_posture_and_impulse();
    let zone_dressings = state.zones.map(|z| z.dressings_mask);
    match entry {
        Some(e) => PeerMedicalVisualSyncMsg {
            entity_id,
            anim_kind: e.anim_kind,
            held_item_id: e.held_item_id.clone(),
            target_kind: e.target_kind,
            target_id: e.target_id,
            zone_dressings,
            posture: posture_u8,
            knockdown_impulse,
            event_seq: e.event_seq,
        },
        None => PeerMedicalVisualSyncMsg {
            entity_id,
            anim_kind: ANIM_NONE,
            held_item_id: String::new(),
            target_kind: 0,
            target_id: 0,
            zone_dressings,
            posture: posture_u8,
            knockdown_impulse,
            event_seq: 0,
        },
    }
}

fn build_corpse_ragdoll_msg(
    entity_id: u32,
    pos: DVec3,
    impulse: [f32; 3],
    kind: DismembermentKind,
    spawn_blood_pool: bool,
) -> CorpseRagdollMsg {
    let (dismemberment, destroyed_zone) = match kind {
        DismembermentKind::IntactRagdoll => (ProtoDismember::IntactRagdoll, None),
        DismembermentKind::ZoneDestroyed(z) => {
            (ProtoDismember::ZoneDestroyed, Some(to_proto_zone(z)))
        }
        DismembermentKind::FullBlastScatter => (ProtoDismember::FullBlastScatter, None),
        DismembermentKind::Crushed => (ProtoDismember::Crushed, None),
    };
    CorpseRagdollMsg {
        binding: None,
        entity_id,
        pos: pos.to_array(),
        impulse,
        dismemberment,
        destroyed_zone,
        spawn_blood_pool,
    }
}

fn dismember_to_corpse_posture(kind: DismembermentKind, zone: BodyZone) -> (NpcPosture, u8) {
    match kind {
        DismembermentKind::IntactRagdoll => (NpcPosture::DeadIntact, 0),
        DismembermentKind::ZoneDestroyed(z) => (NpcPosture::DeadTornOpen, zone_bit_mask_for(z)),
        DismembermentKind::FullBlastScatter => (NpcPosture::DeadTornOpen, 0x7F),
        DismembermentKind::Crushed => (NpcPosture::DeadCrushed, zone_bit_mask_for(zone)),
    }
}

/// Evaluates post-mortem massive trauma against a resting `PlayerCorpseEntity`.
/// Uses the exact unified strict dismemberment threshold (`>= 30 mm` / `5x` overkill / `>= 600 kPa`
/// within `<= 3.5 m` / `TrackCrush`), raising `mutilation_mask`, syncing `destroyed_zones_mask`,
/// and applying blast/crush root velocity. Returns `Some(CorpsePostMortemUpdateMsg)` when the
/// corpse state escalates or a blast impulse launches the body.
#[allow(clippy::too_many_arguments)]
pub fn apply_postmortem_corpse_damage(
    corpse: &mut PlayerCorpseEntity,
    zone: BodyZone,
    overkill_ratio: f32,
    cause: DamageCause,
    caliber_mm: f32,
    overpressure_kpa: f32,
    blast_dist_m: f32,
    impulse: [f32; 3],
) -> Option<CorpsePostMortemUpdateMsg> {
    if (corpse.destroyed_zones_mask & ZONE_BIT_OBLITERATED) != 0 {
        return None;
    }
    let safe_imp = sanitize_impulse(impulse);
    let kind = if matches!(cause, DamageCause::Blast | DamageCause::Backblast) && blast_dist_m > 3.5 {
        DismembermentKind::IntactRagdoll
    } else {
        classify_unified_dismemberment(
            zone,
            overkill_ratio,
            cause,
            caliber_mm,
            overpressure_kpa,
            blast_dist_m,
        )
    };
    if kind == DismembermentKind::IntactRagdoll {
        if matches!(cause, DamageCause::Blast | DamageCause::Backblast) {
            let imp_vec = glam::Vec3::from_array(safe_imp);
            if imp_vec.length_squared() > 1e-6 {
                corpse.velocity = (corpse.velocity + imp_vec).clamp_length_max(22.0);
                corpse.event_seq = corpse.event_seq.wrapping_add(1);
                return Some(CorpsePostMortemUpdateMsg {
                    corpse_id: corpse.corpse_id,
                    owner_entity_id: corpse.owner_entity_id,
                    posture: corpse.posture,
                    destroyed_zones_mask: corpse.destroyed_zones_mask,
                    impulse: safe_imp,
                    event_seq: corpse.event_seq,
                    mutilation_mask: corpse.mutilation_mask,
                    hit_zone: zone as u8,
                });
            }
        }
        return None;
    }
    let prev_posture = corpse.posture;
    let prev_destroyed = corpse.destroyed_zones_mask;
    let prev_mutilation = corpse.mutilation_mask;

    let (next_posture, add_mask, next_mutilation) = match kind {
        DismembermentKind::IntactRagdoll => (corpse.posture, 0u8, corpse.mutilation_mask),
        DismembermentKind::ZoneDestroyed(z) => {
            let m = raise_mutilation_stage(
                corpse.mutilation_mask,
                to_proto_zone(z),
                MUTILATION_STAGE_DESTROYED,
            );
            let p = if corpse.posture == NpcPosture::DeadCrushed {
                NpcPosture::DeadCrushed
            } else {
                NpcPosture::DeadTornOpen
            };
            (p, zone_bit_mask_for(z), m)
        }
        DismembermentKind::FullBlastScatter => {
            let mut m = corpse.mutilation_mask;
            for z in BodyZone::ALL {
                m = raise_mutilation_stage(m, to_proto_zone(z), MUTILATION_STAGE_DESTROYED);
            }
            // Keep visible torn-open remains shootable (`0x7F`); reserve `0x80` strictly for removal.
            (NpcPosture::DeadTornOpen, 0x7F, m)
        }
        DismembermentKind::Crushed => {
            let m = raise_mutilation_stage(
                corpse.mutilation_mask,
                to_proto_zone(zone),
                MUTILATION_STAGE_CRUSHED,
            );
            (NpcPosture::DeadCrushed, zone_bit_mask_for(zone), m)
        }
    };
    let next_destroyed =
        sync_destroyed_mask_from_mutilation(corpse.destroyed_zones_mask | add_mask, next_mutilation);
    if next_posture == prev_posture
        && next_destroyed == prev_destroyed
        && next_mutilation == prev_mutilation
    {
        return None;
    }
    corpse.posture = next_posture;
    corpse.mutilation_mask = next_mutilation;
    corpse.destroyed_zones_mask = next_destroyed;
    if matches!(
        cause,
        DamageCause::Blast | DamageCause::Backblast | DamageCause::TrackCrush
    ) {
        let imp_vec = glam::Vec3::from_array(safe_imp);
        if imp_vec.length_squared() > 1e-6 {
            corpse.velocity = (corpse.velocity + imp_vec).clamp_length_max(22.0);
        }
    }
    corpse.event_seq = corpse.event_seq.wrapping_add(1);
    Some(CorpsePostMortemUpdateMsg {
        corpse_id: corpse.corpse_id,
        owner_entity_id: corpse.owner_entity_id,
        posture: corpse.posture,
        destroyed_zones_mask: corpse.destroyed_zones_mask,
        impulse: safe_imp,
        event_seq: corpse.event_seq,
        mutilation_mask: corpse.mutilation_mask,
        hit_zone: zone as u8,
    })
}

/// Accumulates post-mortem ballistic damage on a resting `PlayerCorpseEntity`, evaluates Spec §7.1
/// mutilation thresholds (respecting snapshotted `corpse.armor.helmet`), raises `mutilation_mask`,
/// syncs `destroyed_zones_mask`, and returns a `0x48` update whenever mutilation escalated OR
/// kinetic impulse is non-zero.
#[allow(clippy::too_many_arguments)]
pub fn apply_corpse_ballistic_damage(
    corpse: &mut PlayerCorpseEntity,
    zone: BodyZone,
    damage: f32,
    caliber_mm: f32,
    close_shotgun: bool,
    head_pop_unhelmeted: bool,
    quadrant: u8,
    impulse: [f32; 3],
) -> Option<CorpsePostMortemUpdateMsg> {
    if (corpse.destroyed_zones_mask & ZONE_BIT_OBLITERATED) != 0 {
        return None;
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
    let safe_imp = sanitize_impulse(impulse);
    let has_impulse =
        safe_imp[0] * safe_imp[0] + safe_imp[1] * safe_imp[1] + safe_imp[2] * safe_imp[2] > 1e-6;

    let idx = zone as usize;
    corpse.corpse_zone_dmg[idx] = (corpse.corpse_zone_dmg[idx] + safe_dmg).min(100_000.0);
    let total_dmg = corpse.corpse_zone_dmg[idx];
    let proto_zone = to_proto_zone(zone);
    let cur_stage = mutilation_stage(corpse.mutilation_mask, proto_zone);
    let has_helmet = corpse.armor.helmet.is_some();
    let stage = evaluate_corpse_mutilation_stage(
        zone,
        total_dmg,
        cur_stage,
        has_helmet,
        safe_cal,
        close_shotgun,
        head_pop_unhelmeted,
    );

    let prev_mask = corpse.mutilation_mask;
    let prev_destroyed = corpse.destroyed_zones_mask;
    let prev_posture = corpse.posture;

    if stage > 0 {
        let mut next_mask = raise_mutilation_stage(corpse.mutilation_mask, proto_zone, stage);
        if next_mask != corpse.mutilation_mask {
            next_mask = set_mutilation_quadrant(next_mask, quadrant);
        }
        corpse.mutilation_mask = next_mask;
        corpse.destroyed_zones_mask = sync_destroyed_mask_from_mutilation(
            corpse.destroyed_zones_mask,
            corpse.mutilation_mask,
        );
        if stage >= MUTILATION_STAGE_PARTIAL && corpse.posture == NpcPosture::DeadIntact {
            corpse.posture = NpcPosture::DeadTornOpen;
        }
    }

    let escalated = corpse.mutilation_mask != prev_mask
        || corpse.destroyed_zones_mask != prev_destroyed
        || corpse.posture != prev_posture;
    if !escalated && !has_impulse {
        return None;
    }

    corpse.event_seq = corpse.event_seq.wrapping_add(1);
    Some(CorpsePostMortemUpdateMsg {
        corpse_id: corpse.corpse_id,
        owner_entity_id: corpse.owner_entity_id,
        posture: corpse.posture,
        destroyed_zones_mask: corpse.destroyed_zones_mask,
        impulse: safe_imp,
        event_seq: corpse.event_seq,
        mutilation_mask: corpse.mutilation_mask,
        hit_zone: zone as u8,
    })
}

/// Applies a non-dismembering kinetic twitch impulse (e.g. small-arms or shrapnel hit)
/// to an existing resting `PlayerCorpseEntity`, bumping `event_seq` for client ragdoll jolt.
pub fn apply_corpse_kinetic_impulse(
    corpse: &mut PlayerCorpseEntity,
    impulse: [f32; 3],
) -> Option<CorpsePostMortemUpdateMsg> {
    if (corpse.destroyed_zones_mask & ZONE_BIT_OBLITERATED) != 0 {
        return None;
    }
    let safe = sanitize_impulse(impulse);
    if safe[0] * safe[0] + safe[1] * safe[1] + safe[2] * safe[2] <= 1e-6 {
        return None;
    }
    corpse.event_seq = corpse.event_seq.wrapping_add(1);
    Some(CorpsePostMortemUpdateMsg {
        corpse_id: corpse.corpse_id,
        owner_entity_id: corpse.owner_entity_id,
        posture: corpse.posture,
        destroyed_zones_mask: corpse.destroyed_zones_mask,
        impulse: safe,
        event_seq: corpse.event_seq,
        mutilation_mask: corpse.mutilation_mask,
        hit_zone: CORPSE_HIT_ZONE_UNKNOWN,
    })
}

fn sanitize_impulse(v: [f32; 3]) -> [f32; 3] {
    [
        if v[0].is_finite() {
            v[0].clamp(-25.0, 25.0)
        } else {
            0.0
        },
        if v[1].is_finite() {
            v[1].clamp(-25.0, 25.0)
        } else {
            0.0
        },
        if v[2].is_finite() {
            v[2].clamp(-25.0, 25.0)
        } else {
            0.0
        },
    ]
}

fn reject_reason_to_ack(reason: SessionRejectReason) -> u8 {
    match reason {
        SessionRejectReason::CabCramped => ACK_REJECTED_CAB_CRAMPED,
        SessionRejectReason::TargetBusy => ACK_REJECTED_BUSY,
        SessionRejectReason::OutOfRange => ACK_REJECTED_OUT_OF_RANGE,
        SessionRejectReason::InvalidItemOrTarget
        | SessionRejectReason::StepTooFast
        | SessionRejectReason::TargetDead => ACK_REJECTED_INVALID_ITEM,
    }
}

fn anim_kind_for_session(target: TargetRef, item: sector0_medical::MedItemKind) -> u8 {
    if !target.is_self() {
        return ANIM_TREAT_ALLY_KNEEL;
    }
    match item {
        sector0_medical::MedItemKind::AnalginBlister
        | sector0_medical::MedItemKind::CharcoalBlister => ANIM_SELF_PILLS,
        sector0_medical::MedItemKind::AdrenalineSyringe
        | sector0_medical::MedItemKind::MorphineSyringe => ANIM_SELF_INJECT,
        sector0_medical::MedItemKind::CmsKit => ANIM_SELF_SURGERY,
        _ => ANIM_SELF_BANDAGE,
    }
}

#[inline]
pub(crate) fn is_invulnerable_gamemode(gm: Option<&PlayerGameMode>) -> bool {
    matches!(
        gm,
        Some(PlayerGameMode(GameMode::Creative | GameMode::Spectator))
    )
}

type ImpairedPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static PlayerMedical,
        &'static PlayerPostureState,
        Option<&'static PlayerGameMode>,
        Option<&'static VehicleOccupant>,
        Option<&'static PlayerStanceServerState>,
        &'static mut Transform,
        &'static mut TeleportState,
        &'static mut LastTrackedPos,
    ),
    With<Player>,
>;

#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_impaired_max_horiz_step_m(
    med_mult: f64,
    enc_mult: f64,
    life_state: LifeState,
    strong_painkiller: bool,
    rolling: bool,
    tac_sprinting: bool,
    leg_exhausted: bool,
    dt: f64,
) -> f64 {
    let safe_enc = enc_mult.clamp(0.45, 1.0);
    let tac_mult = if tac_sprinting && !leg_exhausted {
        1.12
    } else {
        1.0
    };
    let base_step = if med_mult >= 0.999 && life_state == LifeState::Alive {
        if leg_exhausted {
            // Exhausted healthy player on ground can walk freely (4.32 m/s + jitter) without sprinting (5.61 m/s).
            5.15 * safe_enc * dt
        } else {
            // MC 26.4 jumpFromGround adds +0.2 blocks/tick (+4.00 m/s) unscaled sprint-jump takeoff burst;
            // grant full takeoff headroom so encumbered healthy players never rubber-band on sprint-jump.
            (5.65 * safe_enc * tac_mult + 4.30) * dt
        }
    } else if strong_painkiller && life_state == LifeState::Alive && !leg_exhausted {
        BASE_PAINKILLER_SPRINT_MPS * safe_enc * tac_mult * dt
    } else {
        let headroom = if matches!(life_state, LifeState::Downed { .. }) {
            1.28
        } else {
            1.18
        };
        let combined = (med_mult * safe_enc).clamp(0.15, 1.0);
        BASE_WALK_SPEED_MPS * combined * headroom * tac_mult * dt
    };
    if rolling && life_state == LifeState::Alive {
        base_step.max(8.5 * dt)
    } else {
        base_step
    }
}

fn clamp_impaired_player_movement(mut players: ImpairedPlayerQuery<'_, '_>) {
    let dt = f64::from(FIXED_TICK_DT_S);
    for (med, posture, gm, occupant, stance, mut transform, mut tp_state, mut last_pos) in
        &mut players
    {
        if occupant.is_some() || is_invulnerable_gamemode(gm) {
            last_pos.0 = Some(transform.translation);
            continue;
        }
        let Some(prev) = last_pos.0 else {
            last_pos.0 = Some(transform.translation);
            continue;
        };
        if med.0.life_state == LifeState::Dead {
            if (transform.translation - prev).length_squared() > 1e-8 {
                transform.set_if_neq(transform.with_translation(prev));
            }
            last_pos.0 = Some(transform.translation);
            continue;
        }
        if posture.is_immobilized() {
            // Lock horizontal movement during knockdown while still allowing gravity to finish mid-air falls.
            let y = transform.translation.y.min(prev.y);
            let clamped = DVec3::new(prev.x, y, prev.z);
            if (transform.translation - clamped).length_squared() > 1e-8 {
                transform.set_if_neq(transform.with_translation(clamped));
                tp_state.sync(*transform);
            }
            last_pos.0 = Some(transform.translation);
            continue;
        }
        let strong_painkiller =
            med.0.meta.painkiller_strength >= 0.70 || med.0.meta.adrenaline_s > 0.0;
        let med_mult = f64::from(med.0.movement_speed_mult);
        let enc_mult = stance.map_or(1.0, |s| f64::from(s.stamina.encumbrance().move_speed_mult));
        let rolling = stance.is_some_and(PlayerStanceServerState::is_rolling);
        let tac_sprinting = stance.is_some_and(PlayerStanceServerState::is_tac_sprinting);
        let on_ground = stance.is_none_or(|s| s.steady_ground_ticks >= 2);
        let leg_exhausted_grounded = on_ground
            && stance.is_some_and(|s| !s.stamina.creative_exempt && s.stamina.leg_exhausted);
        if med_mult >= 0.999 && enc_mult >= 0.999 && !leg_exhausted_grounded {
            last_pos.0 = Some(transform.translation);
            continue;
        }
        let max_horiz_step = compute_impaired_max_horiz_step_m(
            med_mult,
            enc_mult,
            med.0.life_state,
            strong_painkiller,
            rolling,
            tac_sprinting,
            leg_exhausted_grounded,
            dt,
        );
        let dx = transform.translation.x - prev.x;
        let dz = transform.translation.z - prev.z;
        let horiz_dist = (dx * dx + dz * dz).sqrt();
        if horiz_dist > max_horiz_step + 1e-4 {
            let scale = if horiz_dist > 1e-9 {
                max_horiz_step / horiz_dist
            } else {
                0.0
            };
            let clamped_y = if !strong_painkiller
                && (med.0.limp_mode == LimpMode::BothLegs
                    || matches!(med.0.life_state, LifeState::Downed { .. }))
            {
                transform.translation.y.min(prev.y + 0.08)
            } else {
                transform.translation.y
            };
            let clamped = DVec3::new(prev.x + dx * scale, clamped_y, prev.z + dz * scale);
            transform.set_if_neq(transform.with_translation(clamped));
            tp_state.sync(*transform);
        }
        last_pos.0 = Some(transform.translation);
    }
}

#[derive(SystemParam)]
struct MedPacketInventory<'w, 's> {
    action: Query<'w, 's, &'static crate::weapon_plugin::PlayerWeaponRuntime>,
    selected: Query<'w, 's, &'static mcrs_minecraft_engine_item::Selected>,
    custom_data: Query<'w, 's, &'static CustomData>,
    counts: Query<'w, 's, &'static Count>,
    table: Option<Res<'w, ItemTable>>,
    vanilla_requests: Option<Res<'w, VanillaInventoryRequests>>,
    fallback_source: Option<Res<'w, EquipmentRequestSource>>,
}

type PacketPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        Option<&'static PlayerGameMode>,
        &'static mut Transform,
        &'static mut LastTrackedPos,
        &'static mut LastVerticalVelocity,
        &'static mut PlayerMedical,
        &'static mut PlayerPostureState,
        Option<&'static VehicleOccupant>,
        Option<&'static Slots>,
    ),
    With<Player>,
>;

fn resolve_cab_context(
    occupant: Option<&VehicleOccupant>,
    vehicles: &Query<&Vehicle>,
    catalog: &VehicleCatalog,
) -> (CabContext, bool) {
    let Some(occ) = occupant else {
        return (CabContext::OnFoot, false);
    };
    let Ok(veh) = vehicles.get(occ.vehicle_entity) else {
        return (CabContext::OnFoot, false);
    };
    let hazard = veh.damage.fuel_fire_active || veh.damage.knocked_out;
    let speed_mps = veh.chassis.vel.length() as f32;
    let enclosed = catalog
        .get(&veh.spec_id)
        .and_then(|s| s.seats.iter().find(|seat| seat.id == occ.seat_id))
        .is_none_or(|seat| seat.is_enclosed);
    let ctx = if enclosed {
        CabContext::EnclosedVehicle { speed_mps }
    } else {
        CabContext::OpenVehicle { speed_mps }
    };
    (ctx, hazard)
}

fn broadcast_peer_visual_within_range(
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    actor_pos: DVec3,
    peers: &[(PlayerSession, DVec3)],
    msg: &PeerMedicalVisualSyncMsg,
) {
    let range_sq = PEER_VISUAL_RANGE_M * PEER_VISUAL_RANGE_M;
    let recipients = peers
        .iter()
        .filter(|(_, pos)| (*pos - actor_pos).length_squared() <= range_sq)
        .map(|(sess, _)| *sess);
    broadcast_sector0(
        packets,
        recipients,
        &ServerMessage::PeerMedicalVisualSync(msg.clone()),
    );
}

#[derive(Debug, Clone, Copy)]
struct PendingHold {
    session: ActiveSession,
    request_id: u32,
    pulse: Option<u16>,
    released: bool,
}

#[derive(Debug)]
struct HoldResolution {
    hold: PendingHold,
    actor: Entity,
    already_cancelled: bool,
    payment: Option<MedicalDebit>,
}

#[derive(Debug)]
struct MedicalDebit {
    item: sector0_medical::treatment::HeldMedicalItem,
    cost: u16,
    target: Entity,
    state: PlayerMedicalState,
}

impl MedicalDebit {
    // mcrs enqueues inventory writes in Commands. A queued write can still be
    // denied by an observer, so read back the actual stack after ApplyDeferred.
    fn confirmed(&self, slots: &Slots, inv: &MedPacketInventory<'_, '_>) -> bool {
        let before = self.item;
        let slot = usize::from(before.slot);
        if self.cost == before.charges && before.count == 1 {
            return slots.get(slot).is_none();
        }
        let Some(after) = held_medical_item(
            slots,
            &mcrs_minecraft_engine_item::Selected(before.slot),
            &inv.custom_data,
            &inv.counts,
        ) else {
            return false;
        };
        let (count, charges) = if self.cost == before.charges {
            (
                before.count.saturating_sub(1),
                crate::medical_items::default_initial_charges(med_item_id_from_kind(before.kind)),
            )
        } else {
            (before.count, before.charges.saturating_sub(self.cost))
        };
        after.kind == before.kind && after.count == count && after.charges == charges
    }
}

impl PendingHold {
    fn broadcast(
        &self,
        packets: &mut MessageWriter<OutboundPlayerPacket>,
        position: DVec3,
        peers: &[(PlayerSession, DVec3)],
        tick: u32,
        status: u8,
    ) {
        let s = self.session;
        let msg = MedicalHoldSyncMsg {
            entity_id: s.medic_id,
            session_id: s.session_id,
            request_id: self.request_id,
            status,
            target_kind: s.target.target_kind_wire(),
            target_id: s.target.target_id(),
            zone: to_proto_zone(s.zone),
            elapsed_ticks: s.elapsed_ticks(tick),
            duration_ticks: s.duration_ticks(),
            steps: s.required_steps,
            item_id: med_item_id_from_kind(s.item).to_owned(),
        };
        broadcast_sector0(
            packets,
            peers
                .iter()
                .filter(|(_, pos)| {
                    (*pos - position).length_squared() <= PEER_VISUAL_RANGE_M * PEER_VISUAL_RANGE_M
                })
                .map(|(owner, _)| *owner),
            &ServerMessage::MedicalHoldSync(msg),
        );
    }
}

fn send_medical_ack(
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    recipient: PlayerSession,
    session_id: u32,
    status: u8,
    required_steps: u8,
) {
    send_sector0_to_player(
        packets,
        recipient,
        &ServerMessage::MedicalSessionAck(MedicalSessionAckMsg {
            session_id,
            status,
            required_steps,
            completed_steps: if status == ACK_COMPLETED {
                required_steps
            } else {
                0
            },
        }),
    );
}

fn nearby_treatment_target(
    target: TargetRef,
    origin: DVec3,
    players: &PacketPlayerQuery<'_, '_>,
    entities: &HashMap<u32, Entity>,
    npcs: &Query<(Entity, &mut RagdollNpc)>,
) -> Option<(Entity, PlayerMedicalState)> {
    match target {
        TargetRef::SelfPlayer(id) | TargetRef::AllyPlayer(id) => {
            let ent = *entities.get(&id)?;
            let (_, _, _, tf, _, _, med, _, _, _) = players.get(ent).ok()?;
            ((tf.translation - origin).length() <= ALLY_TREAT_MAX_DIST_M)
                .then(|| (ent, med.0.clone()))
        }
        TargetRef::RagdollNpc(id) => {
            let (ent, npc) = npcs.iter().find(|(_, n)| n.npc_id == id && !n.is_dead())?;
            ((npc.pos - glam::DVec3::new(origin.x, origin.y, origin.z)).length()
                <= ALLY_TREAT_MAX_DIST_M)
                .then(|| (ent, npc.medical.clone()))
        }
    }
}

/// Settle once per simulation tick, after movement, damage, death and input cancellation.
/// No client step or client clock participates in applying the staged effect.
#[allow(clippy::too_many_arguments)]
fn advance_medical_holds(
    mut runtime: ResMut<MedicalRuntimeState>,
    catalog: Res<VehicleCatalog>,
    players: PacketPlayerQuery<'_, '_>,
    npcs: Query<(Entity, &mut RagdollNpc)>,
    vehicles: Query<&Vehicle>,
    inv: MedPacketInventory<'_, '_>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    if runtime.holds.is_empty() {
        return;
    }
    let mut entities = HashMap::new();
    let mut peers = Vec::new();
    for (entity, owner, _, tf, _, _, _, _, _, _) in &players {
        entities.insert(player_network_id(owner.0) as u32, entity);
        peers.push((owner.0, tf.translation));
    }
    let tick = runtime.sync_tick;
    let mut holds: Vec<_> = runtime.holds.values().copied().collect();
    holds.sort_by_key(|h| h.session.session_id);
    let mut settling = HashSet::new();
    for h in holds {
        let s = h.session;
        let Some(&entity) = entities.get(&s.medic_id) else {
            runtime.holds.remove(&s.medic_id);
            runtime.ledger.cancel_session(s.session_id, s.medic_id);
            runtime.peer_visuals.remove(&s.medic_id);
            continue;
        };
        let Ok((_, _, gm, tf, _, _, med, posture, occ, slots)) = players.get(entity) else {
            continue;
        };
        let pos = tf.translation;
        // Two independent medics may finish different zones of the same target.
        // Settle in action order, then stage the next from the committed state.
        let key = (
            matches!(s.target, TargetRef::RagdollNpc(_)),
            s.target.target_id(),
        );
        if !h.released && settling.contains(&key) {
            continue;
        }
        let already_cancelled = runtime.ledger.session(s.session_id).is_none();
        let mut advance = || {
            use SessionRejectReason::InvalidItemOrTarget as Invalid;
            let (cab, hazard) = resolve_cab_context(occ, &vehicles, &catalog);
            if h.released
                || already_cancelled
                || hazard
                || posture.is_immobilized()
                || matches!(gm, Some(PlayerGameMode(GameMode::Spectator)))
            {
                return Err(Invalid);
            }
            let slots = slots.ok_or(Invalid)?;
            let selected = inv.selected.get(entity).map_err(|_| Invalid)?;
            let held =
                held_medical_item(slots, selected, &inv.custom_data, &inv.counts).ok_or(Invalid)?;
            let (target, mut state) =
                nearby_treatment_target(s.target, pos, &players, &entities, &npcs)
                    .ok_or(Invalid)?;
            let cost = runtime.ledger.advance_hold(
                s.session_id,
                s.medic_id,
                &med.0,
                &mut state,
                held,
                cab,
                tick,
                h.pulse,
            )?;
            let Some(cost) = cost else {
                return Ok(None);
            };
            if !consume_slot_charges(
                entity,
                u16::from(s.item_slot),
                cost,
                None,
                slots,
                gm,
                &inv.custom_data,
                &inv.counts,
                inv.table.as_deref(),
                inv.vanilla_requests.is_some(),
                inv.fallback_source.as_deref().map(|r| r.0),
                &mut commands,
            ) {
                return Err(Invalid);
            }
            Ok(Some(MedicalDebit {
                item: held,
                cost,
                target,
                state,
            }))
        };
        let result = advance();
        if let Ok(None) = result {
            if let Some(active) = runtime.holds.get_mut(&s.medic_id) {
                active.pulse = None;
            }
            // Periodic snapshots also give a newly arrived spectator the current phase.
            if tick.is_multiple_of(2) {
                h.broadcast(&mut packets, pos, &peers, tick, 0);
            }
            continue;
        }
        runtime.holds.remove(&s.medic_id);
        runtime.ledger.cancel_session(s.session_id, s.medic_id);
        let payment = result.ok().flatten();
        if payment.is_some() {
            settling.insert(key);
        }
        runtime.hold_resolutions.push(HoldResolution {
            hold: h,
            actor: entity,
            already_cancelled,
            payment,
        });
    }
}

fn publish_medical_holds(
    mut runtime: ResMut<MedicalRuntimeState>,
    mut players: PacketPlayerQuery<'_, '_>,
    mut npcs: Query<(Entity, &mut RagdollNpc)>,
    inv: MedPacketInventory<'_, '_>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    if runtime.hold_resolutions.is_empty() {
        return;
    }
    let peers: Vec<_> = players
        .iter()
        .map(|(_, owner, _, tf, _, _, _, _, _, _)| (owner.0, tf.translation))
        .collect();
    let tick = runtime.sync_tick;
    for HoldResolution {
        hold: h,
        actor: entity,
        already_cancelled,
        payment,
    } in std::mem::take(&mut runtime.hold_resolutions)
    {
        let s = h.session;
        let Ok((_, owner, _, tf, _, _, _, _, _, slots)) = players.get(entity) else {
            continue;
        };
        let recipient = owner.0;
        let pos = tf.translation;
        let confirmed =
            payment.filter(|debit| slots.is_some_and(|slots| debit.confirmed(slots, &inv)));
        let completed = confirmed.is_some();
        if let Some(MedicalDebit { target, state, .. }) = confirmed {
            let id = s.target.target_id();
            if let TargetRef::RagdollNpc(_) = s.target {
                if let Ok((_, mut npc)) = npcs.get_mut(target) {
                    let was_downed = npc.npc_is_downed();
                    npc.medical = state.clone();
                    if was_downed && state.life_state == LifeState::Alive {
                        npc.get_up_timer_s = 0.;
                        npc.posture = NpcPosture::Standing;
                        npc.anim_progress = 0.;
                        npc.vel = glam::Vec3::ZERO;
                        npc.bump_event();
                    } else {
                        npc.sync_posture_from_medical();
                    }
                }
            } else if let Ok((_, target_owner, _, tf, _, kin, mut med, posture, _, _)) =
                players.get_mut(target)
            {
                med.0 = state.clone();
                broadcast_sector0(
                    &mut packets,
                    peers.iter().map(|(session, _)| *session),
                    &ServerMessage::MedicalState(build_medical_state_msg(id, &state)),
                );
                send_sector0_to_player(
                    &mut packets,
                    target_owner.0,
                    &ServerMessage::MedicalDetailedState(build_detailed_state_msg(
                        id,
                        &state,
                        *posture,
                        kin.dead_elapsed_s,
                    )),
                );
                if target != entity {
                    let visual =
                        build_peer_visual_msg(id, &state, *posture, runtime.peer_visuals.get(&id));
                    broadcast_peer_visual_within_range(
                        &mut packets,
                        tf.translation,
                        &peers,
                        &visual,
                    );
                }
            }
            send_sector0_to_player(
                &mut packets,
                recipient,
                &ServerMessage::MedicalInspectSnapshot(build_inspect_snapshot_msg(
                    s.target.target_kind_wire(),
                    id,
                    &state,
                )),
            );
        }
        if !already_cancelled {
            send_medical_ack(
                &mut packets,
                recipient,
                s.session_id,
                if completed {
                    ACK_COMPLETED
                } else {
                    ACK_CANCELLED
                },
                s.required_steps,
            );
        }
        h.broadcast(
            &mut packets,
            pos,
            &peers,
            tick,
            if completed { 1 } else { 2 },
        );
        // Another action, e.g. vomiting, may already own the visual.
        if runtime
            .peer_visuals
            .get(&s.medic_id)
            .is_some_and(|v| v.held_item_id == med_item_id_from_kind(s.item))
            && runtime.clear_peer_visual(s.medic_id)
            && let Ok((_, _, _, _, _, _, med, posture, _, _)) = players.get(entity)
        {
            let visual = build_peer_visual_msg(
                s.medic_id,
                &med.0,
                *posture,
                runtime.peer_visuals.get(&s.medic_id),
            );
            broadcast_peer_visual_within_range(&mut packets, pos, &peers, &visual);
        }
    }
}

fn reset_stance_on_respawn(stance: &mut PlayerStanceServerState) {
    stance.reset_on_vehicle_exit();
    stance.stamina = sector0_weapons::PlayerStaminaState::new();
    stance.steady_ground_ticks = 0;
    stance.last_stamina_sync = None;
}

fn can_refill_canteen_from_player_view(
    tf: Transform,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
) -> bool {
    let (Some(dim_view), Some(blocks_ref)) = (view, blocks) else {
        return false;
    };
    let pos = tf.translation;
    if !pos.is_finite() {
        return false;
    }
    let bx = pos.x.floor() as i32;
    let bz = pos.z.floor() as i32;
    let feet_y = pos.y.floor() as i32;
    let body_y = (pos.y + 0.9).floor() as i32;
    if [BlockPos::new(bx, feet_y, bz), BlockPos::new(bx, body_y, bz)]
        .into_iter()
        .any(|p| {
            dim_view
                .block(p)
                .ok()
                .is_some_and(|st| is_water_source_block(blocks_ref, st))
        })
    {
        return true;
    }
    let yaw_deg = tf.rotation.yaw();
    let pitch_deg = tf.rotation.pitch();
    if !yaw_deg.is_finite() || !pitch_deg.is_finite() {
        return false;
    }
    let yaw = f64::from(yaw_deg).to_radians();
    let pitch = f64::from(pitch_deg).to_radians();
    let cos_p = pitch.cos();
    let dir = DVec3::new(-yaw.sin() * cos_p, -pitch.sin(), yaw.cos() * cos_p);
    let eye = DVec3::new(pos.x, pos.y + 1.50, pos.z);
    for step in 1..=18 {
        let p = eye + dir * (f64::from(step) * 0.25);
        let bp = BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
        let Ok(st) = dim_view.block(bp) else {
            continue;
        };
        if is_water_source_block(blocks_ref, st) {
            return true;
        }
        if is_block_solid(dim_view, blocks_ref, None, bp.x, bp.y, bp.z) {
            return false;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn process_medical_client_packets(
    mut runtime: ResMut<MedicalRuntimeState>,
    catalog: Res<VehicleCatalog>,
    dimensions: Query<Entity, With<Dimension>>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    mut inbound: MessageReader<Sector0ClientPacket>,
    mut players: PacketPlayerQuery<'_, '_>,
    mut stances: Query<&mut PlayerStanceServerState, With<Player>>,
    npcs: Query<(Entity, &mut RagdollNpc)>,
    vehicles: Query<&Vehicle>,
    inv: MedPacketInventory<'_, '_>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    let incoming: Vec<Sector0ClientPacket> = inbound.read().cloned().collect();
    if incoming.is_empty() {
        return;
    }
    let dim_view = dimensions.iter().next().and_then(|dim| world.get(dim));

    let mut entity_by_net: HashMap<u32, Entity> = HashMap::new();
    let mut peer_positions: Vec<(PlayerSession, DVec3)> = Vec::new();
    for (ent, owner, _, tf, _, _, _, _, _, _) in &players {
        entity_by_net.insert(player_network_id(owner.0) as u32, ent);
        peer_positions.push((owner.0, tf.translation));
    }
    let all_sessions: Vec<PlayerSession> = peer_positions.iter().map(|(s, _)| *s).collect();
    let vanilla_present = inv.vanilla_requests.is_some();
    let fallback_src = inv.fallback_source.as_deref().map(|r| r.0);

    for pkt in incoming {
        let sender_entity = pkt.entity;
        let sender_session = pkt.session;
        let sender_net_id = player_network_id(sender_session) as u32;

        if matches!(
            &pkt.message,
            ClientMessage::SeatAction(_)
                | ClientMessage::ThrowGrenade(_)
                | ClientMessage::WeaponFireRequest(_)
                | ClientMessage::WeaponActionRequest(_)
                | ClientMessage::MagPackAction(_)
                | ClientMessage::ProvisionConsumeAction(_)
                | ClientMessage::PlayerMovementEvent(_)
                | ClientMessage::MedicalRespawnRequest
        ) && let Some(h) = runtime.holds.get_mut(&sender_net_id)
        {
            h.released = true;
        }
        match pkt.message {
            ClientMessage::MedicalSessionRequest(req) => {
                let Ok((_, _, _, tf, _, _, med, _, _, _)) = players.get(sender_entity) else {
                    continue;
                };
                let sender_pos = tf.translation;
                match req.action {
                    0 => {
                        // OpenInspect
                        let target_ref = match req.target_kind {
                            0 => Some(TargetRef::SelfPlayer(sender_net_id)),
                            1 => Some(TargetRef::AllyPlayer(req.target_id)),
                            2 => Some(TargetRef::RagdollNpc(req.target_id)),
                            _ => None,
                        };
                        if let Some(tref) = target_ref {
                            match tref {
                                TargetRef::SelfPlayer(_) => {
                                    let snap = build_inspect_snapshot_msg(0, sender_net_id, &med.0);
                                    send_sector0_to_player(
                                        &mut packets,
                                        sender_session,
                                        &ServerMessage::MedicalInspectSnapshot(snap),
                                    );
                                }
                                TargetRef::AllyPlayer(tid) => {
                                    if let Some(&t_ent) = entity_by_net.get(&tid)
                                        && let Ok((_, _, _, t_tf, _, _, t_med, _, _, _)) =
                                            players.get(t_ent)
                                        && (t_tf.translation - sender_pos).length()
                                            <= ALLY_TREAT_MAX_DIST_M
                                    {
                                        let snap = build_inspect_snapshot_msg(1, tid, &t_med.0);
                                        send_sector0_to_player(
                                            &mut packets,
                                            sender_session,
                                            &ServerMessage::MedicalInspectSnapshot(snap),
                                        );
                                    }
                                }
                                TargetRef::RagdollNpc(nid) => {
                                    if let Some((_, npc)) =
                                        npcs.iter().find(|(_, n)| n.npc_id == nid)
                                        && (glam::DVec3::new(
                                            sender_pos.x,
                                            sender_pos.y,
                                            sender_pos.z,
                                        ) - npc.pos)
                                            .length()
                                            <= ALLY_TREAT_MAX_DIST_M
                                    {
                                        let snap = build_inspect_snapshot_msg(2, nid, &npc.medical);
                                        send_sector0_to_player(
                                            &mut packets,
                                            sender_session,
                                            &ServerMessage::MedicalInspectSnapshot(snap),
                                        );
                                    }
                                }
                            }
                        }
                    }
                    2 => send_medical_ack(
                        &mut packets,
                        sender_session,
                        0,
                        ACK_REJECTED_INVALID_ITEM,
                        0,
                    ),
                    _ => {}
                }
            }
            // Legacy step packets cannot create, advance, or interrupt a hold.
            ClientMessage::MedicalActionCommit(_) => {}
            ClientMessage::MedicalHold(req) => {
                if req.action != 0 {
                    if let Some(h) = runtime.holds.get_mut(&sender_net_id)
                        && h.request_id == req.request_id
                    {
                        if req.action == 2 {
                            h.released = true;
                        } else {
                            h.pulse = Some(h.pulse.unwrap_or_default().max(req.pulse));
                        }
                    }
                    continue;
                }
                if req.request_id == 0
                    || runtime
                        .last_hold_request
                        .get(&sender_net_id)
                        .is_some_and(|&last| (req.request_id.wrapping_sub(last) as i32) <= 0)
                {
                    continue;
                }
                runtime
                    .last_hold_request
                    .insert(sender_net_id, req.request_id);
                let Ok((_, _, gm, tf, _, _, med, posture, occ, slots)) = players.get(sender_entity)
                else {
                    continue;
                };
                let sender_pos = tf.translation;
                // A fresh press immediately following a release may share the same tick.
                if runtime
                    .holds
                    .get(&sender_net_id)
                    .is_some_and(|h| h.released)
                    && let Some(h) = runtime.holds.remove(&sender_net_id)
                {
                    runtime
                        .ledger
                        .cancel_session(h.session.session_id, sender_net_id);
                    send_medical_ack(
                        &mut packets,
                        sender_session,
                        h.session.session_id,
                        ACK_CANCELLED,
                        0,
                    );
                    h.broadcast(
                        &mut packets,
                        sender_pos,
                        &peer_positions,
                        runtime.sync_tick,
                        2,
                    );
                    runtime.clear_peer_visual(sender_net_id);
                }
                let begin = || {
                    use SessionRejectReason::*;
                    if posture.is_immobilized()
                        || matches!(gm, Some(PlayerGameMode(GameMode::Spectator)))
                        || runtime.holds.contains_key(&sender_net_id)
                    {
                        return Err(TargetBusy);
                    }
                    let (cab, hazard) = resolve_cab_context(occ, &vehicles, &catalog);
                    if hazard {
                        return Err(CabCramped);
                    }
                    let held = held_medical_item(
                        slots.ok_or(InvalidItemOrTarget)?,
                        inv.selected
                            .get(sender_entity)
                            .map_err(|_| InvalidItemOrTarget)?,
                        &inv.custom_data,
                        &inv.counts,
                    )
                    .filter(|item| {
                        item.slot == req.item_slot
                            && med_item_id_from_kind(item.kind) == req.item_id
                    })
                    .ok_or(InvalidItemOrTarget)?;
                    let target = match req.target_kind {
                        0 => TargetRef::SelfPlayer(sender_net_id),
                        1 => TargetRef::AllyPlayer(req.target_id),
                        2 => TargetRef::RagdollNpc(req.target_id),
                        _ => return Err(InvalidItemOrTarget),
                    };
                    let (_, state) = nearby_treatment_target(
                        target,
                        sender_pos,
                        &players,
                        &entity_by_net,
                        &npcs,
                    )
                    .ok_or(OutOfRange)?;
                    Ok((target, state, held, cab))
                };
                let result = begin().and_then(|(target, state, held, cab)| {
                    let tick = runtime.sync_tick;
                    let desired_dose = match req.pulse {
                        25 | 50 | 75 | 100 => Some(req.pulse as u8),
                        _ => None,
                    };
                    runtime.ledger.start_hold_with_dose(
                        sender_net_id,
                        &med.0,
                        target,
                        &state,
                        req.zone.map(from_proto_zone),
                        held,
                        cab,
                        tick,
                        desired_dose,
                    )
                });
                match result {
                    Ok(session) => {
                        let hold = PendingHold {
                            session,
                            request_id: req.request_id,
                            pulse: None,
                            released: false,
                        };
                        send_medical_ack(
                            &mut packets,
                            sender_session,
                            session.session_id,
                            ACK_ACCEPTED,
                            session.required_steps,
                        );
                        runtime.set_peer_visual(
                            sender_net_id,
                            anim_kind_for_session(session.target, session.item),
                            req.item_id,
                            session.target.target_kind_wire(),
                            session.target.target_id(),
                            None,
                        );
                        let vis = build_peer_visual_msg(
                            sender_net_id,
                            &med.0,
                            *posture,
                            runtime.peer_visuals.get(&sender_net_id),
                        );
                        broadcast_peer_visual_within_range(
                            &mut packets,
                            sender_pos,
                            &peer_positions,
                            &vis,
                        );
                        hold.broadcast(
                            &mut packets,
                            sender_pos,
                            &peer_positions,
                            runtime.sync_tick,
                            0,
                        );
                        runtime.holds.insert(sender_net_id, hold);
                    }
                    Err(reason) => send_medical_ack(
                        &mut packets,
                        sender_session,
                        0,
                        reject_reason_to_ack(reason),
                        0,
                    ),
                }
            }
            ClientMessage::ProvisionConsumeAction(prov) => {
                let Ok((_, _, gm, tf, _, kin, mut med, posture, occ, slots)) =
                    players.get_mut(sender_entity)
                else {
                    continue;
                };
                let sender_pos = tf.translation;
                let posture_val = *posture;
                let (cab_ctx, cab_hazard) = resolve_cab_context(occ, &vehicles, &catalog);
                let notify = match prov.action {
                    0 | 1 => {
                        let Some(kind) = provision_kind_from_id(&prov.item_id) else {
                            continue;
                        };
                        if med.0.life_state != LifeState::Alive
                            || posture_val.is_immobilized()
                            || cab_hazard
                            || matches!(gm, Some(PlayerGameMode(GameMode::Spectator)))
                            || stances.get(sender_entity).is_ok_and(|s| s.is_rolling())
                            || inv.action.get(sender_entity).is_ok_and(|p| {
                                matches!(
                                    p.active_action_kind,
                                    sector0_protocol::motion::MANTLE
                                        | sector0_protocol::motion::VAULT
                                        | sector0_protocol::motion::CLIMB
                                )
                            })
                            || (matches!(
                                cab_ctx,
                                CabContext::EnclosedVehicle { speed_mps } if speed_mps >= 0.5
                            ) && matches!(
                                kind,
                                sector0_medical::ProvisionKind::MreRation
                                    | sector0_medical::ProvisionKind::TushonkaCan
                            ))
                        {
                            continue;
                        }
                        let Some(slots) = slots else { continue };
                        let slot = prov.item_slot;
                        let Some(stack) = slots.get(usize::from(slot)) else {
                            continue;
                        };
                        if slot > 8
                            || inv.selected.get(sender_entity).map(|s| s.0).ok() != Some(slot)
                        {
                            continue;
                        }
                        // Refill empty/partial `canteen_water` when standing in or aiming at water;
                        // already-full canteens fall through to normal drinking.
                        if prov.action == 0
                            && kind == ProvisionKind::CanteenWater
                            && occ.is_none()
                            && read_slot_medical_item(slots, u16::from(slot), &inv.custom_data)
                                .is_some_and(|(id, charges, max_c)| {
                                    id == ITEM_ID_CANTEEN_WATER && charges < max_c
                                })
                            && can_refill_canteen_from_player_view(
                                *tf,
                                dim_view.as_ref(),
                                blocks.as_deref(),
                            )
                            && refill_canteen_slot(
                                sender_entity,
                                u16::from(slot),
                                slots,
                                gm,
                                &inv.custom_data,
                                inv.table.as_deref(),
                                vanilla_present,
                                fallback_src,
                                &mut commands,
                            )
                        {
                            if let Ok(content) =
                                RawText::from_text::<mcrs_minecraft_text::ItemHover>(&Text::from("Canteen refilled (4/4)"))
                            {
                                packets.write(to(
                                    sender_session,
                                    PacketPayload::SystemChat(ClientboundSystemChatPacket {
                                        content,
                                        overlay: true,
                                    }),
                                ));
                            }
                            continue;
                        }
                        if !read_slot_medical_item(slots, u16::from(slot), &inv.custom_data)
                            .is_some_and(|(id, count, _)| id == prov.item_id && count > 0)
                        {
                            continue;
                        }
                        if prov.action == 0 {
                            runtime.begin_portion(
                                sender_net_id,
                                &prov.item_id,
                                slot,
                                stack.to_bits(),
                            )
                        } else {
                            if !runtime.portion_ready(
                                sender_net_id,
                                &prov.item_id,
                                slot,
                                stack.to_bits(),
                            ) || (!is_invulnerable_gamemode(gm)
                                && !consume_slot_charges(
                                    sender_entity,
                                    u16::from(slot),
                                    1,
                                    None,
                                    slots,
                                    gm,
                                    &inv.custom_data,
                                    &inv.counts,
                                    inv.table.as_deref(),
                                    vanilla_present,
                                    fallback_src,
                                    &mut commands,
                                ))
                            {
                                continue;
                            }
                            runtime.finish_portion(sender_net_id);
                            apply_provision_portion(&mut med.0, kind);
                            send_sector0_to_player(
                                &mut packets,
                                sender_session,
                                &ServerMessage::MedicalDetailedState(build_detailed_state_msg(
                                    sender_net_id,
                                    &med.0,
                                    posture_val,
                                    kin.dead_elapsed_s,
                                )),
                            );
                            // Same timeline after contact, no second start event.
                            false
                        }
                    }
                    2 => runtime.cancel_portion(sender_net_id, &prov.item_id, prov.item_slot),
                    _ => false,
                };
                if notify {
                    let vis = build_peer_visual_msg(
                        sender_net_id,
                        &med.0,
                        posture_val,
                        runtime.peer_visuals.get(&sender_net_id),
                    );
                    broadcast_peer_visual_within_range(
                        &mut packets,
                        sender_pos,
                        &peer_positions,
                        &vis,
                    );
                }
            }
            ClientMessage::MedicalInspectQuery(q) => {
                let Ok((_, _, _, sender_tf, _, _, _, _, _, _)) = players.get(sender_entity) else {
                    continue;
                };
                let sender_pos = sender_tf.translation;
                if q.target_kind == 1
                    && let Some(&t_ent) = entity_by_net.get(&q.target_id)
                    && let Ok((_, _, _, t_tf, _, _, t_med, _, _, _)) = players.get(t_ent)
                    && (t_tf.translation - sender_pos).length() <= ALLY_TREAT_MAX_DIST_M
                {
                    let snap = build_inspect_snapshot_msg(1, q.target_id, &t_med.0);
                    send_sector0_to_player(
                        &mut packets,
                        sender_session,
                        &ServerMessage::MedicalInspectSnapshot(snap),
                    );
                } else if q.target_kind == 2
                    && let Some((_, npc)) = npcs.iter().find(|(_, n)| n.npc_id == q.target_id)
                    && (glam::DVec3::new(sender_pos.x, sender_pos.y, sender_pos.z) - npc.pos)
                        .length()
                        <= ALLY_TREAT_MAX_DIST_M
                {
                    let snap = build_inspect_snapshot_msg(2, q.target_id, &npc.medical);
                    send_sector0_to_player(
                        &mut packets,
                        sender_session,
                        &ServerMessage::MedicalInspectSnapshot(snap),
                    );
                }
            }
            ClientMessage::MedicalRespawnRequest => {
                let Ok((_, _, _, mut tf, mut last_pos, mut kin, mut med, mut posture, _, _)) =
                    players.get_mut(sender_entity)
                else {
                    continue;
                };
                if med.0.life_state != LifeState::Dead || kin.dead_elapsed_s < RESPAWN_DELAY_S {
                    continue;
                }
                // Reset medical & metabolism cleanly while leaving any spawned `PlayerCorpseEntity` untouched.
                med.0 = PlayerMedicalState::new();
                *posture = PlayerPostureState::Normal;
                if let Ok(mut stance) = stances.get_mut(sender_entity) {
                    reset_stance_on_respawn(&mut stance);
                }
                kin.dead_elapsed_s = 0.0;
                kin.fall_distance_m = 0.0;
                kin.steady_ground_ticks = 0;
                let respawn_pos = DVec3::from_array(PLAYER_RESPAWN_POS);
                *tf = tf.with_translation(respawn_pos);
                last_pos.0 = Some(respawn_pos);
                kin.prev_sim_pos = Some(respawn_pos);
                kin.last_step = glam::Vec3::ZERO;
                runtime.ledger.release_medic(sender_net_id);
                let _ = runtime.clear_peer_visual(sender_net_id);

                broadcast_sector0(
                    &mut packets,
                    all_sessions.iter().copied(),
                    &ServerMessage::MedicalState(build_medical_state_msg(sender_net_id, &med.0)),
                );
                broadcast_sector0(
                    &mut packets,
                    all_sessions.iter().copied(),
                    &ServerMessage::PlayerStanceSync(PlayerStanceSyncMsg {
                        entity_id: sender_net_id,
                        stance: sector0_weapons::PlayerStance::Standing.wire_tag(),
                        transition_ms: 0,
                        crawling: false,
                    }),
                );
                send_sector0_to_player(
                    &mut packets,
                    sender_session,
                    &ServerMessage::MedicalDetailedState(build_detailed_state_msg(
                        sender_net_id,
                        &med.0,
                        *posture,
                        0.0,
                    )),
                );
                let respawn_vis = build_peer_visual_msg(
                    sender_net_id,
                    &med.0,
                    *posture,
                    runtime.peer_visuals.get(&sender_net_id),
                );
                broadcast_peer_visual_within_range(
                    &mut packets,
                    respawn_pos,
                    &peer_positions,
                    &respawn_vis,
                );
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn unseat_player(
    commands: &mut Commands,
    catalog: &VehicleCatalog,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
    vehicles: &mut Query<&mut Vehicle>,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    net_ids: &HashMap<Entity, u32>,
    player: Entity,
    occupant: Option<&VehicleOccupant>,
    transform: &mut Transform,
    last_pos: &mut LastTrackedPos,
) -> DVec3 {
    let mut final_pos = transform.translation;
    if let Some(occ) = occupant {
        if let Ok(mut v) = vehicles.get_mut(occ.vehicle_entity) {
            if let Some(spec) = catalog.get(&v.spec_id) {
                final_pos =
                    find_safe_exit_position(spec, &v, &occ.seat_id, view, blocks, tick_broken);
            } else {
                let pref_sign = if occ.seat_id == "commander_sight" {
                    1.0_f64
                } else {
                    -1.0_f64
                };
                let right = v.chassis.rotation() * glam::Vec3::X;
                let hull_exit = v.chassis.pos + right.as_dvec3() * (3.0 * pref_sign);
                final_pos = DVec3::new(hull_exit.x, v.chassis.pos.y, hull_exit.z);
            }
            v.remove_occupant(player, &occ.seat_id);
            let occ_msg = build_seat_occupancy_msg_from_lookup(&v, |e| net_ids.get(&e).copied());
            broadcast_sector0(
                packets,
                sessions.iter().copied(),
                &ServerMessage::SeatOccupancy(occ_msg),
            );
        }
        if transform.translation != final_pos {
            *transform = transform.with_translation(final_pos);
        }
        last_pos.0 = Some(final_pos);
        commands.entity(player).remove::<VehicleOccupant>();
    }
    final_pos
}

struct CorpseSpawnContext {
    fatal_zone: BodyZone,
    hit_surface_side: u8,
    hit_height_rel: f32,
    caliber_mm: f32,
    is_blast: bool,
    is_crouching: bool,
    allow_stagger: bool,
    armor: ArmorLoadout,
}

#[allow(clippy::too_many_arguments)]
fn build_and_broadcast_player_corpse(
    runtime: &mut MedicalRuntimeState,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    owner_entity_id: u32,
    facing: (f32, bool),
    velocity: glam::Vec3,
    pos: DVec3,
    impulse: [f32; 3],
    kind: DismembermentKind,
    spawn_blood_pool: bool,
    ctx: CorpseSpawnContext,
) -> PlayerCorpseEntity {
    let safe_imp = sanitize_impulse(impulse);
    let corpse_id = runtime.alloc_corpse_id();
    let fatal_zone = match kind {
        DismembermentKind::ZoneDestroyed(z) => z,
        _ => ctx.fatal_zone,
    };
    let (posture, raw_mask) = dismember_to_corpse_posture(kind, fatal_zone);
    let initial_mutilation = match kind {
        DismembermentKind::IntactRagdoll => 0,
        DismembermentKind::ZoneDestroyed(z) => {
            raise_mutilation_stage(0, to_proto_zone(z), MUTILATION_STAGE_DESTROYED)
        }
        DismembermentKind::FullBlastScatter => {
            let mut m = 0u16;
            for z in BodyZone::ALL {
                m = raise_mutilation_stage(m, to_proto_zone(z), MUTILATION_STAGE_DESTROYED);
            }
            m
        }
        DismembermentKind::Crushed => {
            raise_mutilation_stage(0, to_proto_zone(fatal_zone), MUTILATION_STAGE_CRUSHED)
        }
    };
    let mask = sync_destroyed_mask_from_mutilation(raw_mask, initial_mutilation);
    let mut birth =
        build_corpse_ragdoll_msg(owner_entity_id, pos, safe_imp, kind, spawn_blood_pool);
    let (yaw, prone) = facing;
    // `yaw_rad` uses Sector-0 convention (`0 = -Z`, matching `CorpseBinding` and `Body::from_pose`),
    // while `npc_yaw_rad` uses NPC convention (`0 = +Z`, matching `DeathStaggerInput` and `lean_dir_rad`).
    let yaw_rad = if yaw.is_finite() {
        std::f32::consts::PI - yaw.to_radians()
    } else {
        0.0
    };
    let npc_yaw_rad = yaw_rad - std::f32::consts::PI;
    let fwd = glam::Vec3::new(npc_yaw_rad.sin(), 0.0, npc_yaw_rad.cos());
    let right = glam::Vec3::new(-npc_yaw_rad.cos(), 0.0, npc_yaw_rad.sin());
    let imp_vec = glam::Vec3::from_array(safe_imp);
    let imp_xz = imp_vec.with_y(0.0);
    let hit_dir_xz = if imp_xz.length_squared() > 0.04 {
        imp_xz.normalize()
    } else {
        match ctx.hit_surface_side {
            1 => fwd,
            2 => {
                if matches!(fatal_zone, BodyZone::LeftArm | BodyZone::LeftLeg) {
                    right
                } else {
                    -right
                }
            }
            3 => {
                if matches!(fatal_zone, BodyZone::LeftArm | BodyZone::LeftLeg) {
                    -right
                } else {
                    right
                }
            }
            _ => -fwd,
        }
    };
    let pre_speed = if prone {
        0.0
    } else {
        velocity.x.hypot(velocity.z)
    };
    let chosen_stagger = if ctx.allow_stagger && !prone {
        runtime.select_player_stagger(
            owner_entity_id,
            corpse_id,
            DeathStaggerInput {
                seed: 0,
                last_stagger: None,
                yaw_rad: npc_yaw_rad,
                hit_zone: Some(fatal_zone),
                hit_dir_xz,
                impulse: imp_vec,
                pre_fall_speed_mps: pre_speed,
                hit_height_rel: ctx.hit_height_rel,
                caliber_mm: ctx.caliber_mm,
                is_blast: ctx.is_blast,
                is_crouching: ctx.is_crouching,
                is_prone: prone,
                is_torn_or_crushed: posture != NpcPosture::DeadIntact,
            },
        )
    } else {
        None
    };
    let mut corpse_vel = if prone { glam::Vec3::ZERO } else { velocity };
    if let Some(k) = chosen_stagger {
        if k == 4 {
            let speed = pre_speed.max(2.35).min(6.0);
            corpse_vel = (fwd * speed).with_y(corpse_vel.y.min(0.0));
        } else if k == 3 && pre_speed >= 0.8 {
            let speed = pre_speed.clamp(1.2, 5.8);
            corpse_vel = (fwd * speed).with_y(corpse_vel.y.min(0.0));
        } else if k == 15 {
            let speed = pre_speed.clamp(1.8, 4.5) * 0.85;
            corpse_vel = (fwd * speed).with_y(corpse_vel.y.min(0.0));
        }
    }
    let lean_dir_rad =
        crate::npc_plugin::stagger_head_dir_rad(npc_yaw_rad, chosen_stagger, prone, safe_imp);
    birth.binding = Some(CorpseBinding {
        corpse_id,
        age_ms: 0,
        event_seq: 1,
        yaw_rad,
        prone,
        stagger: chosen_stagger,
        destroyed_mask: mask,
        mutilation_mask: initial_mutilation,
    });
    broadcast_sector0(
        packets,
        sessions.iter().copied(),
        &ServerMessage::CorpseRagdoll(birth.clone()),
    );
    let corpse = PlayerCorpseEntity {
        birth: Some(birth),
        velocity: corpse_vel,
        fall_progress: 0.,
        corpse_id,
        owner_entity_id,
        pos,
        lean_dir_rad,
        posture,
        destroyed_zones_mask: mask,
        mutilation_mask: initial_mutilation,
        corpse_zone_dmg: [0.0; 7],
        armor: ctx.armor,
        lifetime_s: PLAYER_CORPSE_LIFETIME_S,
        event_seq: 1,
    };
    broadcast_sector0(
        packets,
        sessions.iter().copied(),
        &ServerMessage::CorpsePostMortemUpdate(CorpsePostMortemUpdateMsg {
            corpse_id,
            owner_entity_id,
            posture,
            destroyed_zones_mask: mask,
            impulse: safe_imp,
            event_seq: 1,
            mutilation_mask: initial_mutilation,
            hit_zone: fatal_zone as u8,
        }),
    );
    corpse
}

#[allow(clippy::too_many_arguments)]
fn spawn_player_corpse(
    commands: &mut Commands,
    runtime: &mut MedicalRuntimeState,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    owner_entity_id: u32,
    facing: (f32, bool),
    velocity: glam::Vec3,
    pos: DVec3,
    impulse: [f32; 3],
    kind: DismembermentKind,
    spawn_blood_pool: bool,
    ctx: CorpseSpawnContext,
) {
    let corpse = build_and_broadcast_player_corpse(
        runtime,
        packets,
        sessions,
        owner_entity_id,
        facing,
        velocity,
        pos,
        impulse,
        kind,
        spawn_blood_pool,
        ctx,
    );
    commands.spawn(corpse);
}

fn is_two_block_standing_clear(
    pos: DVec3,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
) -> bool {
    let (Some(dim_view), Some(blocks_ref)) = (view, blocks) else {
        return true;
    };
    let bx = pos.x.floor() as i32;
    let by = pos.y.floor() as i32;
    let bz = pos.z.floor() as i32;
    for dy in 0..=1 {
        if is_block_solid(dim_view, blocks_ref, Some(tick_broken), bx, by + dy, bz) {
            return false;
        }
    }
    true
}

struct AppliedDamageGroup {
    outcome: MedicalDamageOutcome,
    total_damage: f32,
    primary_hit: AnatomicalHit,
    primary_caliber_mm: f32,
    overpressure_kpa: f32,
    blast_dist_m: f32,
    armor_impact_mat: Option<(BodyZone, u8)>,
}

fn resolved_wound_rng_unit(ev: &PlayerMedicalDamageEvent) -> f32 {
    if let Some(wp) = ev.ballistic_wound {
        wp.rng_unit
    } else {
        ev.shrapnel_rng_unit
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(0.25)
    }
}

fn dismember_rank(kind: DismembermentKind) -> u8 {
    match kind {
        DismembermentKind::IntactRagdoll => 0,
        DismembermentKind::ZoneDestroyed(_) => 1,
        DismembermentKind::Crushed => 2,
        DismembermentKind::FullBlastScatter => 3,
    }
}

/// Computes per-zone maximum finite `caliber_mm` across a grouped damage batch.
fn batch_per_zone_max_caliber(group: &[PlayerMedicalDamageEvent]) -> [f32; 7] {
    let mut per_zone = [0.0_f32; 7];
    for e in group {
        if e.caliber_mm.is_finite() && e.caliber_mm > per_zone[e.hit.zone as usize] {
            per_zone[e.hit.zone as usize] = e.caliber_mm;
        }
    }
    per_zone
}

/// Evaluates dismemberment across a grouped damage batch using each zone's own max `caliber_mm`
/// and summed damage, so a high-caliber Head/Thorax hit in the same tick as a smaller-caliber limb
/// hit never loses its `caliber_mm`.
fn resolve_batch_per_zone_dismemberment(
    state: &PlayerMedicalState,
    group: &[PlayerMedicalDamageEvent],
    batch_hits: &[AnatomicalBatchHit],
    cause: DamageCause,
    overpressure_kpa: f32,
    blast_dist_m: f32,
) -> (DismembermentKind, AnatomicalHit, f32) {
    let zone_max_cal = batch_per_zone_max_caliber(group);
    let mut zone_dmg = [0.0_f32; 7];
    let mut zone_hit: [Option<AnatomicalHit>; 7] = [None; 7];
    for (e, bh) in group.iter().zip(batch_hits.iter()) {
        let idx = e.hit.zone as usize;
        if bh.damage.is_finite() && bh.damage > 0.0 {
            zone_dmg[idx] += bh.damage;
            zone_hit[idx].get_or_insert(e.hit);
        }
    }
    let fallback_hit = group
        .first()
        .map_or(AnatomicalHit::default_for(BodyZone::Thorax), |e| e.hit);
    let mut worst_kind = DismembermentKind::IntactRagdoll;
    let mut worst_rank = 0u8;
    let mut worst_cal = 0.0_f32;
    let mut worst_hit = fallback_hit;
    let mut best_dmg_hit = fallback_hit;
    let mut best_dmg = -1.0_f32;
    let mut max_cal_hit = fallback_hit;
    let mut max_cal = 0.0_f32;

    for zone in BodyZone::ALL {
        let idx = zone as usize;
        let dmg = zone_dmg[idx];
        let cal = zone_max_cal[idx];
        let Some(hit) = zone_hit[idx] else {
            continue;
        };
        if cal > max_cal {
            max_cal = cal;
            max_cal_hit = hit;
        }
        if dmg > best_dmg {
            best_dmg = dmg;
            best_dmg_hit = hit;
        }
        let base_hp = state.zone(zone).base_max_hp.max(1.0);
        let kind = classify_unified_dismemberment(
            zone,
            dmg / base_hp,
            cause,
            cal,
            overpressure_kpa,
            blast_dist_m,
        );
        let rank = dismember_rank(kind);
        if rank > worst_rank || (rank == worst_rank && rank > 0 && cal > worst_cal) {
            worst_kind = kind;
            worst_rank = rank;
            worst_cal = cal;
            worst_hit = hit;
        }
    }
    let primary_hit = if worst_rank > 0 {
        worst_hit
    } else if max_cal > 0.0 {
        max_cal_hit
    } else {
        best_dmg_hit
    };
    let primary_cal = if worst_rank > 0 {
        worst_cal.max(zone_max_cal[primary_hit.zone as usize])
    } else {
        max_cal
    };
    (worst_kind, primary_hit, primary_cal)
}

fn apply_damage_group_to_state(
    state: &mut PlayerMedicalState,
    mut armor_opt: Option<&mut ArmorLoadout>,
    group: &[PlayerMedicalDamageEvent],
) -> AppliedDamageGroup {
    let Some(&ev) = group.first() else {
        return AppliedDamageGroup {
            outcome: MedicalDamageOutcome {
                life_state: state.life_state,
                ragdoll: None,
                spawn_blood_pool: false,
            },
            total_damage: 0.0,
            primary_hit: AnatomicalHit::default_for(BodyZone::Thorax),
            primary_caliber_mm: 0.0,
            overpressure_kpa: 0.0,
            blast_dist_m: 100.0,
            armor_impact_mat: None,
        };
    };
    let prev_life = state.life_state;
    let is_env_armor_cause = ev.ballistic_wound.is_none()
        && matches!(
            ev.cause,
            DamageCause::Blast
                | DamageCause::Backblast
                | DamageCause::BluntImpact
                | DamageCause::Fire
        );
    let mut armor_impact_mat: Option<(BodyZone, u8)> = None;

    if group.len() > 1 {
        let batch_hits: Vec<AnatomicalBatchHit> = group
            .iter()
            .map(|e| {
                let dmg = if is_env_armor_cause
                    && let Some(armor) = armor_opt.as_deref_mut()
                {
                    let (mit, mat) = evaluate_environmental_armor_mitigation(
                        armor,
                        e.hit.zone,
                        e.hit.surface_side,
                        e.hit.surface_v,
                        e.cause,
                        e.damage,
                    );
                    if let Some(m) = mat
                        && armor_impact_mat.is_none()
                    {
                        armor_impact_mat = Some((e.hit.zone, m.wire_tag()));
                    }
                    mit
                } else {
                    e.damage
                };
                AnatomicalBatchHit {
                    hit: e.hit,
                    damage: dmg,
                    rng_unit: resolved_wound_rng_unit(e),
                }
            })
            .collect();
        let sum_dmg: f32 = batch_hits
            .iter()
            .filter(|e| e.damage.is_finite() && e.damage > 0.0)
            .map(|e| e.damage)
            .sum();
        let group_op = group
            .iter()
            .filter(|e| e.overpressure_kpa.is_finite())
            .map(|e| e.overpressure_kpa)
            .fold(0.0_f32, f32::max);
        let raw_min_dist = group
            .iter()
            .filter(|e| e.blast_dist_m.is_finite())
            .map(|e| e.blast_dist_m)
            .fold(f32::INFINITY, f32::min);
        let group_dist = if raw_min_dist.is_finite() {
            raw_min_dist
        } else {
            ev.blast_dist_m
        };
        let zone_max_cal = batch_per_zone_max_caliber(group);
        let mut outcome =
            apply_anatomical_damage_batch(state, &batch_hits, ev.cause, 0.0, group_op, group_dist);
        let (per_zone_kind, primary_hit, primary_caliber_mm) = resolve_batch_per_zone_dismemberment(
            state,
            group,
            &batch_hits,
            ev.cause,
            group_op,
            group_dist,
        );
        if prev_life != LifeState::Dead
            && state.life_state != LifeState::Dead
            && state.zone(BodyZone::Head).hp <= 0.0
            && zone_max_cal[BodyZone::Head as usize] >= DISMEMBER_CALIBER_MM
        {
            state.life_state = LifeState::Dead;
            state.recompute_modifiers();
            outcome.life_state = LifeState::Dead;
            outcome.ragdoll = Some(per_zone_kind);
            outcome.spawn_blood_pool = true;
        } else if state.life_state == LifeState::Dead {
            let cur_rank = outcome.ragdoll.map_or(0, dismember_rank);
            let next_rank = dismember_rank(per_zone_kind);
            if prev_life != LifeState::Dead {
                if next_rank > cur_rank {
                    outcome.ragdoll = Some(per_zone_kind);
                }
            } else if next_rank > cur_rank && per_zone_kind != DismembermentKind::IntactRagdoll {
                outcome.ragdoll = Some(per_zone_kind);
                outcome.spawn_blood_pool = true;
            }
        }
        AppliedDamageGroup {
            outcome,
            total_damage: sum_dmg,
            primary_hit,
            primary_caliber_mm,
            overpressure_kpa: group_op,
            blast_dist_m: group_dist,
            armor_impact_mat,
        }
    } else {
        let eff_dmg = if is_env_armor_cause
            && let Some(armor) = armor_opt.as_deref_mut()
        {
            let (mit, mat) = evaluate_environmental_armor_mitigation(
                armor,
                ev.hit.zone,
                ev.hit.surface_side,
                ev.hit.surface_v,
                ev.cause,
                ev.damage,
            );
            if let Some(m) = mat {
                armor_impact_mat = Some((ev.hit.zone, m.wire_tag()));
            }
            mit
        } else {
            ev.damage
        };
        let outcome = apply_anatomical_damage_with_params(
            state,
            ev.hit,
            eff_dmg,
            ev.cause,
            ev.caliber_mm,
            ev.overpressure_kpa,
            ev.blast_dist_m,
            resolved_wound_rng_unit(&ev),
            ev.ballistic_wound,
        );
        AppliedDamageGroup {
            outcome,
            total_damage: eff_dmg,
            primary_hit: ev.hit,
            primary_caliber_mm: ev.caliber_mm,
            overpressure_kpa: ev.overpressure_kpa,
            blast_dist_m: ev.blast_dist_m,
            armor_impact_mat,
        }
    }
}

/// Applies fall impact across both legs in one anatomical batch so a single fall cannot
/// double-transition `Alive -> Downed -> Dead` inside one simulation frame.
pub(crate) fn apply_fall_damage_batch(
    state: &mut PlayerMedicalState,
    fall_blocks: f32,
) -> (MedicalDamageOutcome, f32) {
    let excess_m = (fall_blocks - FALL_DAMAGE_MIN_BLOCKS).clamp(0.0, 30.0);
    let total_fall_dmg = 38.0 + excess_m * 11.0;
    let half = total_fall_dmg * 0.5;
    let hits = [
        AnatomicalBatchHit {
            hit: AnatomicalHit::default_for(BodyZone::LeftLeg),
            damage: half,
            rng_unit: 0.15,
        },
        AnatomicalBatchHit {
            hit: AnatomicalHit::default_for(BodyZone::RightLeg),
            damage: half,
            rng_unit: 0.15,
        },
    ];
    let outcome = apply_anatomical_damage_batch(state, &hits, DamageCause::Fall, 0.0, 0.0, 100.0);
    recompute_pain(state);
    (outcome, total_fall_dmg)
}

#[allow(clippy::too_many_arguments)]
fn cancel_sessions_on_player_death(
    runtime: &mut MedicalRuntimeState,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    owner_session: PlayerSession,
    session_by_net: &HashMap<u32, PlayerSession>,
    net_id: u32,
    entity: Entity,
    dirty_visuals: &mut Vec<Entity>,
) {
    if let Some(h) = runtime.holds.get_mut(&net_id) {
        h.released = true;
    }
    for cancelled_sid in runtime.ledger.release_medic(net_id) {
        send_sector0_to_player(
            packets,
            owner_session,
            &ServerMessage::MedicalSessionAck(MedicalSessionAckMsg {
                session_id: cancelled_sid,
                status: ACK_CANCELLED,
                required_steps: 0,
                completed_steps: 0,
            }),
        );
    }
    for (cancelled_sid, medic_id) in runtime
        .ledger
        .cancel_sessions_for_target(TargetRef::SelfPlayer(net_id))
        .into_iter()
        .chain(
            runtime
                .ledger
                .cancel_sessions_for_target(TargetRef::AllyPlayer(net_id)),
        )
    {
        if let Some(&m_sess) = session_by_net.get(&medic_id) {
            send_sector0_to_player(
                packets,
                m_sess,
                &ServerMessage::MedicalSessionAck(MedicalSessionAckMsg {
                    session_id: cancelled_sid,
                    status: ACK_CANCELLED,
                    required_steps: 0,
                    completed_steps: 0,
                }),
            );
        }
    }
    if runtime.clear_peer_visual(net_id) && !dirty_visuals.contains(&entity) {
        dirty_visuals.push(entity);
    }
}

#[allow(clippy::too_many_arguments)]
fn finalize_player_step_death(
    commands: &mut Commands,
    catalog: &VehicleCatalog,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
    runtime: &mut MedicalRuntimeState,
    vehicles: &mut Query<&mut Vehicle>,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    net_ids: &HashMap<Entity, u32>,
    session_by_net: &HashMap<u32, PlayerSession>,
    entity: Entity,
    owner_session: PlayerSession,
    net_id: u32,
    prev_life: LifeState,
    occupant: Option<&VehicleOccupant>,
    armor_opt: Option<&PlayerArmorLoadout>,
    stance_opt: Option<&PlayerStanceServerState>,
    transform: &mut Transform,
    last_pos: &mut LastTrackedPos,
    kin: &mut LastVerticalVelocity,
    posture: &mut PlayerPostureState,
    entry_velocity: glam::Vec3,
    kind: DismembermentKind,
    fatal_zone: BodyZone,
    caliber_mm: f32,
    impulse: [f32; 3],
    allow_stagger: bool,
    dirty_players: &mut Vec<Entity>,
    dirty_visuals: &mut Vec<Entity>,
) {
    let ragdoll_pos = unseat_player(
        commands,
        catalog,
        view,
        blocks,
        tick_broken,
        vehicles,
        packets,
        sessions,
        net_ids,
        entity,
        occupant,
        transform,
        last_pos,
    );
    last_pos.0 = Some(ragdoll_pos);
    kin.prev_sim_pos = Some(ragdoll_pos);
    kin.dead_elapsed_s = 0.0;
    kin.fall_distance_m = 0.0;
    kin.steady_ground_ticks = 0;
    if *posture != PlayerPostureState::Normal && !dirty_visuals.contains(&entity) {
        dirty_visuals.push(entity);
    }
    let was_immobilized = posture.is_immobilized();
    let is_crouching = stance_opt
        .is_some_and(|s| s.controller.current == sector0_weapons::PlayerStance::Crouching);
    let is_prone = prev_life != LifeState::Alive
        || was_immobilized
        || stance_opt.is_some_and(|s| s.controller.current == sector0_weapons::PlayerStance::Prone);
    let corpse_armor = armor_opt.map_or_else(ArmorLoadout::default, |a| a.0.clone());
    *posture = PlayerPostureState::Normal;
    spawn_player_corpse(
        commands,
        runtime,
        packets,
        sessions,
        net_id,
        (transform.rotation.yaw(), is_prone),
        entry_velocity,
        ragdoll_pos,
        impulse,
        kind,
        true,
        CorpseSpawnContext {
            fatal_zone,
            hit_surface_side: 0,
            hit_height_rel: 1.1,
            caliber_mm,
            is_blast: false,
            is_crouching,
            allow_stagger: allow_stagger
                && prev_life == LifeState::Alive
                && !was_immobilized
                && occupant.is_none(),
            armor: corpse_armor,
        },
    );
    cancel_sessions_on_player_death(
        runtime,
        packets,
        owner_session,
        session_by_net,
        net_id,
        entity,
        dirty_visuals,
    );
    if !dirty_players.contains(&entity) {
        dirty_players.push(entity);
    }
}

type MedicalPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        Option<&'static PlayerGameMode>,
        &'static mut Transform,
        &'static mut LastTrackedPos,
        &'static mut LastVerticalVelocity,
        &'static mut PlayerMedical,
        &'static mut PlayerPostureState,
        Option<&'static VehicleOccupant>,
        Option<&'static mut PlayerArmorLoadout>,
        Option<&'static PlayerStanceServerState>,
    ),
    With<Player>,
>;

#[allow(clippy::too_many_arguments)]
pub(crate) fn step_medical_simulation(
    dimension: Single<Entity, With<Dimension>>,
    catalog: Res<VehicleCatalog>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    tick_broken: Res<TickBrokenBlocks>,
    mut runtime: ResMut<MedicalRuntimeState>,
    mut events: MessageReader<PlayerMedicalDamageEvent>,
    mut players: MedicalPlayerQuery<'_, '_>,
    npcs: Query<&RagdollNpc>,
    mut vehicles: Query<&mut Vehicle>,
    mut corpses: Query<(Entity, &mut PlayerCorpseEntity)>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    let dt = FIXED_TICK_DT_S;
    runtime.sim_time_s += dt;
    runtime.sync_tick = runtime.sync_tick.wrapping_add(1);
    let view = world.get(*dimension);

    let mut sessions: Vec<PlayerSession> = Vec::new();
    let mut net_ids: HashMap<Entity, u32> = HashMap::new();
    let mut entity_by_net: HashMap<u32, Entity> = HashMap::new();
    let mut session_by_net: HashMap<u32, PlayerSession> = HashMap::new();
    let mut pos_by_net: HashMap<u32, DVec3> = HashMap::new();
    let mut peer_positions: Vec<(PlayerSession, DVec3)> = Vec::new();
    for (e, o, _, tf, _, _, _, _, _, _, _) in &players {
        let nid = player_network_id(o.0) as u32;
        sessions.push(o.0);
        net_ids.insert(e, nid);
        entity_by_net.insert(nid, e);
        session_by_net.insert(nid, o.0);
        pos_by_net.insert(nid, tf.translation);
        peer_positions.push((o.0, tf.translation));
    }

    let mut dirty_players: Vec<Entity> = Vec::new();
    let mut dirty_visuals: Vec<Entity> = Vec::new();

    runtime
        .impaired_postures
        .retain(|id, _| entity_by_net.contains_key(id));
    runtime
        .last_hold_request
        .retain(|id, _| entity_by_net.contains_key(id));
    runtime
        .peer_visuals
        .retain(|id, _| entity_by_net.contains_key(id));
    // 0) Expire timed peer animations (vomit bend, quick pills/inject) and prune expired vocal cooldowns.
    let now_s = runtime.sim_time_s;
    if runtime.sync_tick.is_multiple_of(200) {
        runtime
            .vocal_cooldowns_s
            .retain(|_, &mut next_t| next_t > now_s);
    }
    let expired_visual_ids: Vec<u32> = runtime
        .peer_visuals
        .iter()
        .filter_map(|(&nid, e)| {
            let interrupted = e.portion.is_some()
                && entity_by_net.get(&nid).is_some_and(|&entity| {
                    players
                        .get(entity)
                        .is_ok_and(|(_, _, _, _, _, _, med, posture, _, _, _)| {
                            med.0.life_state != LifeState::Alive || posture.is_immobilized()
                        })
                });
            (interrupted || e.expires_at_s.is_some_and(|t| now_s >= t)).then_some(nid)
        })
        .collect();
    for nid in expired_visual_ids {
        if runtime.clear_peer_visual(nid)
            && let Some(&ent) = entity_by_net.get(&nid)
            && !dirty_visuals.contains(&ent)
        {
            dirty_visuals.push(ent);
        }
    }

    // 1) Process incoming anatomical damage events (batching contiguous Blast/Backblast shares per player).
    let raw_events: Vec<PlayerMedicalDamageEvent> = events.read().copied().collect();
    let mut pending_corpses: HashMap<u32, PlayerCorpseEntity> = HashMap::new();
    let mut ev_idx = 0usize;
    while ev_idx < raw_events.len() {
        let ev = raw_events[ev_idx];
        let mut group_end = ev_idx + 1;
        if matches!(ev.cause, DamageCause::Blast | DamageCause::Backblast) {
            while group_end < raw_events.len()
                && raw_events[group_end].player == ev.player
                && raw_events[group_end].cause == ev.cause
            {
                group_end += 1;
            }
        }
        let group = &raw_events[ev_idx..group_end];
        ev_idx = group_end;

        let Ok((
            entity,
            owner,
            gm,
            mut transform,
            mut last_pos,
            mut kin,
            mut med,
            mut posture,
            occupant,
            mut armor_opt,
            stance_opt,
        )) = players.get_mut(ev.player)
        else {
            continue;
        };
        if is_invulnerable_gamemode(gm) {
            continue;
        }
        let prev_life = med.0.life_state;
        let prev_posture = *posture;
        let prev_frac_count: usize = med.0.zones.iter().filter(|z| z.fractured).count();
        let net_id = player_network_id(owner.0) as u32;
        let actor_pos = transform.translation;
        let applied = apply_damage_group_to_state(
            &mut med.0,
            armor_opt.as_deref_mut().map(|a| &mut a.0),
            group,
        );
        let outcome = applied.outcome;
        let total_damage = applied.total_damage;
        let armor_impact_mat = applied.armor_impact_mat;
        if let Some((hit_zone, mat_tag)) = armor_impact_mat
            && ev.cause != DamageCause::Fire
        {
            let impact_y = if hit_zone == BodyZone::Head {
                1.62
            } else {
                1.22
            };
            let impact_pos = [actor_pos.x, actor_pos.y + impact_y, actor_pos.z];
            let msg = ServerMessage::ArmorImpactEvent(ArmorImpactEventMsg {
                target_entity_id: net_id,
                body_zone: hit_zone.wire_index(),
                outcome: 0,
                material: mat_tag,
                pos: impact_pos,
                normal: [0.0, 1.0, 0.0],
            });
            let max_sq = 48.0 * 48.0;
            let targets = peer_positions
                .iter()
                .filter(|(_, p)| (*p - actor_pos).length_squared() <= max_sq)
                .map(|(s, _)| *s);
            broadcast_sector0(&mut packets, targets, &msg);
        }
        if !dirty_players.contains(&entity) {
            dirty_players.push(entity);
        }

        // Broadcast rate-limited 3D Russian pain vocals within 18 m while alive/downed.
        if med.0.life_state != LifeState::Dead && total_damage >= 2.0 {
            let new_frac_count: usize = med.0.zones.iter().filter(|z| z.fractured).count();
            let (vocal_kind, interval_s, intensity) = if ev.cause == DamageCause::Fire {
                (
                    VOCAL_PAIN_BURN,
                    1.80,
                    (total_damage / 16.0).clamp(0.55, 1.0),
                )
            } else if new_frac_count > prev_frac_count
                || (ev.cause == DamageCause::Fall && total_damage >= 8.0)
            {
                (VOCAL_PAIN_FRACTURE, 1.60, 0.88)
            } else if total_damage >= 5.0 {
                (
                    VOCAL_PAIN_SHARP_HIT,
                    0.95,
                    (total_damage / 30.0).clamp(0.45, 1.0),
                )
            } else {
                (u8::MAX, 0.0, 0.0)
            };
            if vocal_kind != u8::MAX {
                emit_player_vocal_within_range(
                    &mut runtime,
                    &mut packets,
                    &peer_positions,
                    net_id,
                    vocal_kind,
                    intensity,
                    transform.translation,
                    interval_s,
                );
            }
        }

        // Cancel active treatment if player takes significant new trauma (>= 5 dmg).
        if total_damage >= 5.0 {
            for cancelled_sid in runtime.ledger.release_medic(net_id) {
                send_sector0_to_player(
                    &mut packets,
                    owner.0,
                    &ServerMessage::MedicalSessionAck(MedicalSessionAckMsg {
                        session_id: cancelled_sid,
                        status: ACK_CANCELLED,
                        required_steps: 0,
                        completed_steps: 0,
                    }),
                );
                if runtime.clear_peer_visual(net_id) && !dirty_visuals.contains(&entity) {
                    dirty_visuals.push(entity);
                }
            }
        }

        // Direct medical events (including the local QA command) have no
        // projectile visual event. Never replay a hit on a respawned player.
        if ev.cause == DamageCause::Ballistic
            && ev.ballistic_wound.is_none()
            && armor_impact_mat.is_none()
            && ev.damage > 0.0
        {
            let target = if prev_life == LifeState::Dead {
                pending_corpses
                    .get(&net_id)
                    .or_else(|| {
                        corpses
                            .iter()
                            .map(|(_, c)| c)
                            .filter(|c| c.owner_entity_id == net_id)
                            .max_by_key(|c| c.corpse_id)
                    })
                    .map(|c| c.corpse_id)
            } else {
                (med.0.life_state != LifeState::Dead).then_some(0)
            };
            if let Some(id) = target {
                broadcast_sector0(
                    &mut packets,
                    sessions.iter().copied(),
                    &impact_cue(net_id, id, 0, ev.hit),
                );
            }
        }
        if let Some(kind) = outcome.ragdoll {
            let velocity = if occupant.is_none() {
                kin.entry_velocity(actor_pos)
            } else {
                glam::Vec3::ZERO
            };
            let ragdoll_pos = unseat_player(
                &mut commands,
                &catalog,
                view.as_ref(),
                blocks.as_deref(),
                &tick_broken.0,
                &mut vehicles,
                &mut packets,
                &sessions,
                &net_ids,
                entity,
                occupant,
                &mut transform,
                &mut last_pos,
            );
            last_pos.0 = Some(ragdoll_pos);
            kin.prev_sim_pos = Some(ragdoll_pos);
            if prev_life != LifeState::Dead {
                kin.dead_elapsed_s = 0.0;
                *posture = PlayerPostureState::Normal;
                if prev_posture != PlayerPostureState::Normal && !dirty_visuals.contains(&entity) {
                    dirty_visuals.push(entity);
                }
                if ev.cause == DamageCause::Ballistic {
                    use sector0_protocol::messages::PlayerFallCueMsg;
                    let coord = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                    broadcast_sector0(
                        &mut packets,
                        sessions.iter().copied(),
                        &ServerMessage::PlayerFallCue(PlayerFallCueMsg {
                            entity_id: net_id,
                            zone: to_proto_zone(ev.hit.zone),
                            side: ev.hit.surface_side.min(3),
                            u: coord(ev.hit.surface_u),
                            v: coord(ev.hit.surface_v),
                            upright: prev_life == LifeState::Alive
                                && prev_posture == PlayerPostureState::Normal
                                && occupant.is_none(),
                        }),
                    );
                }
                let is_crouching = stance_opt
                    .is_some_and(|s| s.controller.current == sector0_weapons::PlayerStance::Crouching);
                let is_prone = prev_life != LifeState::Alive
                    || prev_posture.is_immobilized()
                    || stance_opt.is_some_and(|s| {
                        s.controller.current == sector0_weapons::PlayerStance::Prone
                    });
                let hit_height_rel = if applied.primary_hit.zone == BodyZone::Thorax {
                    1.02 + applied.primary_hit.surface_v.clamp(0.0, 1.0) * 0.40
                } else {
                    1.1
                };
                let corpse_armor = armor_opt
                    .as_deref()
                    .map_or_else(ArmorLoadout::default, |a| a.0.clone());
                let corpse = build_and_broadcast_player_corpse(
                    &mut runtime,
                    &mut packets,
                    &sessions,
                    net_id,
                    (transform.rotation.yaw(), is_prone),
                    velocity,
                    ragdoll_pos,
                    ev.impulse,
                    kind,
                    outcome.spawn_blood_pool,
                    CorpseSpawnContext {
                        fatal_zone: applied.primary_hit.zone,
                        hit_surface_side: applied.primary_hit.surface_side,
                        hit_height_rel,
                        caliber_mm: applied.primary_caliber_mm,
                        is_blast: matches!(
                            ev.cause,
                            DamageCause::Blast | DamageCause::Backblast | DamageCause::TrackCrush
                        ),
                        is_crouching,
                        allow_stagger: matches!(
                            ev.cause,
                            DamageCause::Ballistic | DamageCause::Shrapnel
                        ) && prev_life == LifeState::Alive
                            && prev_posture == PlayerPostureState::Normal
                            && occupant.is_none(),
                        armor: corpse_armor,
                    },
                );
                pending_corpses.insert(net_id, corpse);
            } else if let Some(pending) = pending_corpses.get_mut(&net_id) {
                let pm_overkill =
                    total_damage / med.0.zone(applied.primary_hit.zone).base_max_hp.max(1.0);
                if let Some(upd) = apply_postmortem_corpse_damage(
                    pending,
                    applied.primary_hit.zone,
                    pm_overkill,
                    ev.cause,
                    applied.primary_caliber_mm,
                    applied.overpressure_kpa,
                    applied.blast_dist_m,
                    sanitize_impulse(ev.impulse),
                ) {
                    broadcast_sector0(
                        &mut packets,
                        sessions.iter().copied(),
                        &ServerMessage::CorpsePostMortemUpdate(upd),
                    );
                }
            } else if let Some((_, mut existing_corpse)) = corpses
                .iter_mut()
                .find(|(_, c)| c.owner_entity_id == net_id)
                && let Some(upd) = apply_postmortem_corpse_damage(
                    &mut existing_corpse,
                    applied.primary_hit.zone,
                    total_damage / med.0.zone(applied.primary_hit.zone).base_max_hp.max(1.0),
                    ev.cause,
                    applied.primary_caliber_mm,
                    applied.overpressure_kpa,
                    applied.blast_dist_m,
                    sanitize_impulse(ev.impulse),
                )
            {
                broadcast_sector0(
                    &mut packets,
                    sessions.iter().copied(),
                    &ServerMessage::CorpsePostMortemUpdate(upd),
                );
            }
            for (cancelled_sid, medic_id) in runtime
                .ledger
                .cancel_sessions_for_target(TargetRef::SelfPlayer(net_id))
                .into_iter()
                .chain(
                    runtime
                        .ledger
                        .cancel_sessions_for_target(TargetRef::AllyPlayer(net_id)),
                )
            {
                if let Some(&m_sess) = session_by_net.get(&medic_id) {
                    send_sector0_to_player(
                        &mut packets,
                        m_sess,
                        &ServerMessage::MedicalSessionAck(MedicalSessionAckMsg {
                            session_id: cancelled_sid,
                            status: ACK_CANCELLED,
                            required_steps: 0,
                            completed_steps: 0,
                        }),
                    );
                }
            }
        } else {
            let imp_vec = glam::Vec3::from_array(sanitize_impulse(ev.impulse));
            let imp_len = imp_vec.length();
            if matches!(outcome.life_state, LifeState::Downed { .. }) {
                let _ = unseat_player(
                    &mut commands,
                    &catalog,
                    view.as_ref(),
                    blocks.as_deref(),
                    &tick_broken.0,
                    &mut vehicles,
                    &mut packets,
                    &sessions,
                    &net_ids,
                    entity,
                    occupant,
                    &mut transform,
                    &mut last_pos,
                );
                for cancelled_sid in runtime.ledger.release_medic(net_id) {
                    send_sector0_to_player(
                        &mut packets,
                        owner.0,
                        &ServerMessage::MedicalSessionAck(MedicalSessionAckMsg {
                            session_id: cancelled_sid,
                            status: ACK_CANCELLED,
                            required_steps: 0,
                            completed_steps: 0,
                        }),
                    );
                }
            } else if occupant.is_none() && imp_len >= KNOCKDOWN_MIN_IMPULSE_MPS {
                let dur = (2.6 + (imp_len - KNOCKDOWN_MIN_IMPULSE_MPS) * 0.25).clamp(2.6, 4.0);
                *posture = PlayerPostureState::KnockedDown {
                    remaining_s: dur,
                    impulse: imp_vec.to_array(),
                };
                med.0.meta.pain_01 = (med.0.meta.pain_01 + 0.35).min(1.0);
                recompute_pain(&mut med.0);
                if !dirty_visuals.contains(&entity) {
                    dirty_visuals.push(entity);
                }
            }
        }
    }
    for corpse in pending_corpses.into_values() {
        commands.spawn(corpse);
    }

    // 2) Step per-player kinematics (fall damage, blacked-leg sprint drain), posture timers & physiology.
    for (
        entity,
        owner,
        gm,
        mut transform,
        mut last_pos,
        mut kin,
        mut med,
        mut posture,
        occupant,
        armor_opt,
        stance_opt,
    ) in &mut players
    {
        // A restored life state has no new damage event. Publish both the
        // compact state and owner details, including on the dead-player path.
        if med.is_added() && !dirty_players.contains(&entity) {
            dirty_players.push(entity);
        }
        if is_invulnerable_gamemode(gm) {
            let mut healthy = PlayerMedicalState::new();
            // Preserve & tick active pharma buffs (Adrenaline / Morphine / Analgin) in Creative
            // so players can still experience drug sensory FX while remaining invulnerable.
            let prev_adren = (med.0.meta.adrenaline_s - FIXED_TICK_DT_S).max(0.0);
            let prev_pk = (med.0.meta.painkiller_s - FIXED_TICK_DT_S).max(0.0);
            healthy.meta.adrenaline_s = prev_adren;
            healthy.meta.painkiller_s = prev_pk;
            healthy.meta.painkiller_strength = if prev_pk > 0.0 {
                med.0.meta.painkiller_strength
            } else {
                0.0
            };
            healthy.recompute_modifiers();
            if med.0 != healthy || *posture != PlayerPostureState::Normal {
                med.0 = healthy;
                *posture = PlayerPostureState::Normal;
                kin.dead_elapsed_s = 0.0;
                kin.fall_distance_m = 0.0;
                kin.steady_ground_ticks = 0;
                if !dirty_players.contains(&entity) {
                    dirty_players.push(entity);
                }
            }
            kin.prev_sim_pos = Some(transform.translation);
            kin.last_step = glam::Vec3::ZERO;
            continue;
        }
        let net_id = player_network_id(owner.0) as u32;
        let life_before_kinematics = med.0.life_state;
        if life_before_kinematics == LifeState::Dead {
            kin.fall_distance_m = 0.0;
            kin.steady_ground_ticks = 0;
            kin.track_step(transform.translation);
            if *posture != PlayerPostureState::Normal {
                *posture = PlayerPostureState::Normal;
            }
            kin.dead_elapsed_s += dt;
            continue;
        }

        let entry_velocity = if occupant.is_none() {
            kin.entry_velocity(transform.translation)
        } else {
            glam::Vec3::ZERO
        };
        // Track fall impact & horizontal sprint activity when unseated and alive.
        let mut activity = ActivityLevel::Idle;
        let mut fatal_kinematic_death: Option<(DismembermentKind, BodyZone, f32, [f32; 3], bool)> =
            None;
        let mut downed_from_kinematics = false;
        if occupant.is_some() {
            kin.fall_distance_m = 0.0;
            kin.steady_ground_ticks = 0;
            kin.prev_sim_pos = None;
            kin.last_step = glam::Vec3::ZERO;
        } else {
            if let Some(prev_pos) = kin.prev_sim_pos
                && med.0.life_state == LifeState::Alive
            {
                let dx = transform.translation.x - prev_pos.x;
                let dy = transform.translation.y - prev_pos.y;
                let dz = transform.translation.z - prev_pos.z;
                let horiz_dist = (dx * dx + dz * dz).sqrt();
                let fall_surface = sample_fall_surface_context(
                    transform.translation,
                    view.as_ref(),
                    blocks.as_deref(),
                    &tick_broken.0,
                );
                if let Some(fall_blocks) =
                    step_fall_impact_blocks_in_env(&mut kin, dy, horiz_dist, fall_surface)
                {
                    let (fall_outcome, total_fall_dmg) =
                        apply_fall_damage_batch(&mut med.0, fall_blocks);
                    if !dirty_players.contains(&entity) {
                        dirty_players.push(entity);
                    }
                    if fall_outcome.life_state == LifeState::Dead {
                        fatal_kinematic_death = Some((
                            fall_outcome
                                .ragdoll
                                .unwrap_or(DismembermentKind::IntactRagdoll),
                            BodyZone::LeftLeg,
                            0.0,
                            [0.0, 0.0, 0.0],
                            false,
                        ));
                    } else {
                        if matches!(fall_outcome.life_state, LifeState::Downed { .. }) {
                            downed_from_kinematics = true;
                        }
                        emit_player_vocal_within_range(
                            &mut runtime,
                            &mut packets,
                            &peer_positions,
                            net_id,
                            VOCAL_PAIN_FRACTURE,
                            (total_fall_dmg / 55.0).clamp(0.60, 1.0),
                            transform.translation,
                            1.20,
                        );
                    }
                }

                if med.0.life_state == LifeState::Alive && horiz_dist <= 3.5 {
                    let horiz_mps = horiz_dist / f64::from(dt);
                    if horiz_mps >= SPRINT_DETECT_SPEED_MPS {
                        activity = ActivityLevel::Sprint;
                        if let Some(h) = runtime.holds.get_mut(&net_id) {
                            h.released = true;
                        }
                        if apply_blacked_leg_sprint_tick(&mut med.0, dt) {
                            if !dirty_players.contains(&entity) {
                                dirty_players.push(entity);
                            }
                            match med.0.life_state {
                                LifeState::Dead => {
                                    fatal_kinematic_death = Some((
                                        DismembermentKind::IntactRagdoll,
                                        BodyZone::LeftLeg,
                                        0.0,
                                        [0.0, 0.5, 0.0],
                                        true,
                                    ));
                                }
                                LifeState::Downed { .. } => {
                                    downed_from_kinematics = true;
                                }
                                LifeState::Alive => {}
                            }
                        }
                    } else if horiz_mps >= WALK_DETECT_SPEED_MPS {
                        activity = ActivityLevel::Walk;
                    }
                }
            } else {
                kin.fall_distance_m = 0.0;
                kin.steady_ground_ticks = 0;
            }
            kin.track_step(transform.translation);
        }

        if let Some((kind, fatal_zone, caliber_mm, impulse, allow_stagger)) = fatal_kinematic_death
        {
            finalize_player_step_death(
                &mut commands,
                &catalog,
                view.as_ref(),
                blocks.as_deref(),
                &tick_broken.0,
                &mut runtime,
                &mut vehicles,
                &mut packets,
                &sessions,
                &net_ids,
                &session_by_net,
                entity,
                owner.0,
                net_id,
                life_before_kinematics,
                occupant,
                armor_opt.as_deref(),
                stance_opt,
                &mut transform,
                &mut last_pos,
                &mut kin,
                &mut posture,
                entry_velocity,
                kind,
                fatal_zone,
                caliber_mm,
                impulse,
                allow_stagger,
                &mut dirty_players,
                &mut dirty_visuals,
            );
            continue;
        }
        if downed_from_kinematics {
            if let Some(h) = runtime.holds.get_mut(&net_id) {
                h.released = true;
            }
            for cancelled_sid in runtime.ledger.release_medic(net_id) {
                send_sector0_to_player(
                    &mut packets,
                    owner.0,
                    &ServerMessage::MedicalSessionAck(MedicalSessionAckMsg {
                        session_id: cancelled_sid,
                        status: ACK_CANCELLED,
                        required_steps: 0,
                        completed_steps: 0,
                    }),
                );
            }
            if runtime.clear_peer_visual(net_id) && !dirty_visuals.contains(&entity) {
                dirty_visuals.push(entity);
            }
        }

        // Advance KnockedDown -> GettingUp -> Normal posture state machine.
        match *posture {
            PlayerPostureState::KnockedDown {
                remaining_s,
                impulse,
            } => {
                let next = remaining_s - dt;
                if next <= 0.0 {
                    *posture = PlayerPostureState::GettingUp {
                        remaining_s: GETTING_UP_DURATION_S,
                    };
                    if !dirty_players.contains(&entity) {
                        dirty_players.push(entity);
                    }
                    if !dirty_visuals.contains(&entity) {
                        dirty_visuals.push(entity);
                    }
                } else {
                    *posture = PlayerPostureState::KnockedDown {
                        remaining_s: next,
                        impulse,
                    };
                }
            }
            PlayerPostureState::GettingUp { remaining_s } => {
                let next = remaining_s - dt;
                if next <= 0.0 {
                    *posture = PlayerPostureState::Normal;
                    // Guard against standing up inside a solid wall voxel.
                    if !is_two_block_standing_clear(
                        transform.translation,
                        view.as_ref(),
                        blocks.as_deref(),
                        &tick_broken.0,
                    ) {
                        let safe = DVec3::new(
                            transform.translation.x,
                            (transform.translation.y + 1.0).ceil(),
                            transform.translation.z,
                        );
                        transform.set_if_neq(transform.with_translation(safe));
                        last_pos.0 = Some(safe);
                    }
                    if !dirty_players.contains(&entity) {
                        dirty_players.push(entity);
                    }
                    if !dirty_visuals.contains(&entity) {
                        dirty_visuals.push(entity);
                    }
                } else {
                    *posture = PlayerPostureState::GettingUp { remaining_s: next };
                }
            }
            PlayerPostureState::Normal => {}
        }

        if med.0.life_state == LifeState::Dead {
            kin.dead_elapsed_s += dt;
            continue;
        }

        let prev_life = med.0.life_state;
        let step_ev = step_physiology(&mut med.0, dt, activity);
        if step_ev.vomited {
            for cancelled_sid in runtime.ledger.release_medic(net_id) {
                send_sector0_to_player(
                    &mut packets,
                    owner.0,
                    &ServerMessage::MedicalSessionAck(MedicalSessionAckMsg {
                        session_id: cancelled_sid,
                        status: ACK_CANCELLED,
                        required_steps: 0,
                        completed_steps: 0,
                    }),
                );
            }
            runtime.set_peer_visual(net_id, ANIM_VOMIT_BEND, "", 0, net_id, Some(1.8));
            if !dirty_visuals.contains(&entity) {
                dirty_visuals.push(entity);
            }
            if !dirty_players.contains(&entity) {
                dirty_players.push(entity);
            }
        }
        if med.0.life_state != LifeState::Dead && (step_ev.vomited || step_ev.coughed) {
            emit_player_vocal_within_range(
                &mut runtime,
                &mut packets,
                &peer_positions,
                net_id,
                VOCAL_PAIN_STOMACH_NAUSEA,
                if step_ev.vomited { 0.92 } else { 0.68 },
                transform.translation,
                2.20,
            );
        }
        if step_ev.coughed && !dirty_players.contains(&entity) {
            dirty_players.push(entity);
        }
        if med.0.life_state != LifeState::Dead
            && med.0.any_bleeding()
            && med.0.meta.effective_pain_01 >= 0.25
        {
            emit_player_vocal_within_range(
                &mut runtime,
                &mut packets,
                &peer_positions,
                net_id,
                VOCAL_PAIN_BLEED_WEAK,
                med.0.meta.effective_pain_01.clamp(0.45, 0.90),
                transform.translation,
                5.50,
            );
        }
        if prev_life != LifeState::Dead
            && let Some(kind) = step_ev.died
        {
            finalize_player_step_death(
                &mut commands,
                &catalog,
                view.as_ref(),
                blocks.as_deref(),
                &tick_broken.0,
                &mut runtime,
                &mut vehicles,
                &mut packets,
                &sessions,
                &net_ids,
                &session_by_net,
                entity,
                owner.0,
                net_id,
                prev_life,
                occupant,
                armor_opt.as_deref(),
                stance_opt,
                &mut transform,
                &mut last_pos,
                &mut kin,
                &mut posture,
                entry_velocity,
                kind,
                BodyZone::Thorax,
                9.0,
                [0.0, 0.5, 0.0],
                true,
                &mut dirty_players,
                &mut dirty_visuals,
            );
        } else if step_ev.entered_downed {
            let _ = unseat_player(
                &mut commands,
                &catalog,
                view.as_ref(),
                blocks.as_deref(),
                &tick_broken.0,
                &mut vehicles,
                &mut packets,
                &sessions,
                &net_ids,
                entity,
                occupant,
                &mut transform,
                &mut last_pos,
            );
            if !dirty_players.contains(&entity) {
                dirty_players.push(entity);
            }
        } else if med.0.life_state != prev_life && !dirty_players.contains(&entity) {
            dirty_players.push(entity);
        }
    }

    // 3) Treatment session watchdog: disconnect, range > 2.5 m, dead/downed medic or target, vehicle fire/knockout.
    let active_sessions: Vec<sector0_medical::ActiveSession> =
        runtime.ledger.iter_sessions().copied().collect();
    for sess in active_sessions {
        let Some(&medic_ent) = entity_by_net.get(&sess.medic_id) else {
            runtime.ledger.release_medic(sess.medic_id);
            runtime.peer_visuals.remove(&sess.medic_id);
            continue;
        };
        let Ok((_, medic_owner, _, medic_tf, _, _, medic_med, medic_posture, medic_occ, _, _)) =
            players.get(medic_ent)
        else {
            runtime.ledger.release_medic(sess.medic_id);
            continue;
        };
        let mut should_cancel =
            medic_med.0.life_state != LifeState::Alive || medic_posture.is_immobilized();
        if !should_cancel
            && let Some(occ) = medic_occ
            && vehicles
                .get(occ.vehicle_entity)
                .is_ok_and(|v| v.damage.fuel_fire_active || v.damage.knocked_out)
        {
            should_cancel = true;
        }
        if !should_cancel {
            match sess.target {
                TargetRef::SelfPlayer(_) => {}
                TargetRef::AllyPlayer(tid) => {
                    let Some(&t_ent) = entity_by_net.get(&tid) else {
                        let _ = runtime.ledger.release_medic(sess.medic_id);
                        send_sector0_to_player(
                            &mut packets,
                            medic_owner.0,
                            &ServerMessage::MedicalSessionAck(MedicalSessionAckMsg {
                                session_id: sess.session_id,
                                status: ACK_CANCELLED,
                                required_steps: sess.required_steps,
                                completed_steps: sess.completed_steps,
                            }),
                        );
                        if runtime.clear_peer_visual(sess.medic_id)
                            && !dirty_visuals.contains(&medic_ent)
                        {
                            dirty_visuals.push(medic_ent);
                        }
                        continue;
                    };
                    if let Ok((_, _, _, t_tf, _, _, t_med, _, _, _, _)) = players.get(t_ent) {
                        if t_med.0.life_state == LifeState::Dead
                            || (t_tf.translation - medic_tf.translation).length()
                                > ALLY_TREAT_MAX_DIST_M
                        {
                            should_cancel = true;
                        }
                    } else {
                        should_cancel = true;
                    }
                }
                TargetRef::RagdollNpc(nid) => {
                    let alive_and_near = npcs.iter().find(|n| n.npc_id == nid).is_some_and(|n| {
                        !n.is_dead()
                            && (glam::DVec3::new(
                                medic_tf.translation.x,
                                medic_tf.translation.y,
                                medic_tf.translation.z,
                            ) - n.pos)
                                .length()
                                <= ALLY_TREAT_MAX_DIST_M
                    });
                    if !alive_and_near {
                        should_cancel = true;
                    }
                }
            }
        }
        if should_cancel {
            let _ = runtime.ledger.release_medic(sess.medic_id);
            send_sector0_to_player(
                &mut packets,
                medic_owner.0,
                &ServerMessage::MedicalSessionAck(MedicalSessionAckMsg {
                    session_id: sess.session_id,
                    status: ACK_CANCELLED,
                    required_steps: sess.required_steps,
                    completed_steps: sess.completed_steps,
                }),
            );
            if runtime.clear_peer_visual(sess.medic_id) && !dirty_visuals.contains(&medic_ent) {
                dirty_visuals.push(medic_ent);
            }
        }
    }

    // 4) Step `PlayerCorpseEntity` lifetimes & moving-vehicle track crush post-mortem updates.
    // Send existing bodies once as the viewer joins, then once after
    // initial world loading. Replays are keyed, never new deaths.
    runtime
        .last_stagger
        .retain(|id, _| entity_by_net.contains_key(id));
    runtime.body_viewers.retain(|e, _| net_ids.contains_key(e));
    let mut joining = Vec::new();
    for (e, id) in &net_ids {
        let wait = runtime.body_viewers.entry(*e).or_default();
        if (*wait == 0 || *wait == 20)
            && let Some(viewer) = session_by_net.get(id)
        {
            joining.push(*viewer);
        }
        *wait = wait.saturating_add(1);
    }
    let terrain = view.as_ref().zip(blocks.as_deref()).map(|(view, blocks)| {
        crate::vehicle_plugin::McrsWorldVoxelQuery {
            view,
            blocks,
            tick_broken: Some(&tick_broken.0),
        }
    });
    let probe = !tick_broken.0.is_empty() || runtime.sync_tick.is_multiple_of(10);
    for (c_ent, mut corpse) in &mut corpses {
        corpse.lifetime_s -= dt;
        let moved = corpse.lifetime_s > 0.
            && corpse.destroyed_zones_mask & ZONE_BIT_OBLITERATED == 0
            && corpse.advance(terrain.as_ref(), probe, dt);
        if (moved || !joining.is_empty() || corpse.lifetime_s <= 0.)
            && let Some(snapshot) = corpse.snapshot()
        {
            let viewers = if moved || corpse.lifetime_s <= 0. {
                &sessions
            } else {
                &joining
            };
            broadcast_sector0(
                &mut packets,
                viewers.iter().copied(),
                &ServerMessage::CorpseRagdoll(snapshot),
            );
        }
        if corpse.lifetime_s <= 0.0 {
            commands.entity(c_ent).despawn();
            continue;
        }
        let any_uncrushed = (corpse.destroyed_zones_mask & ZONE_BIT_OBLITERATED) == 0
            && BodyZone::ALL.iter().any(|&z| {
                mutilation_stage(corpse.mutilation_mask, to_proto_zone(z))
                    < MUTILATION_STAGE_CRUSHED
            });
        if !any_uncrushed {
            continue;
        }
        let base_pos = glam::DVec3::new(corpse.pos.x, corpse.pos.y, corpse.pos.z);
        for v in &vehicles {
            let horiz_speed = (v.chassis.vel.x as f32).hypot(v.chassis.vel.z as f32);
            if horiz_speed < TRACK_CRUSH_MIN_SPEED_MPS {
                continue;
            }
            let Some(spec) = catalog.get(&v.spec_id) else {
                continue;
            };
            let u_per_m = spec.units_per_meter.max(1.0);
            let left_track = TrackBand::from_spec_side(spec, WheelSide::Left, u_per_m);
            let right_track = TrackBand::from_spec_side(spec, WheelSide::Right, u_per_m);
            let rot = v.chassis.rotation();
            let (touched, is_left_side) = probe_track_crush_zones(
                base_pos,
                corpse.lean_dir_rad,
                corpse.mutilation_mask,
                v.chassis.pos,
                rot.inverse(),
                horiz_speed,
                left_track,
                right_track,
            );
            if let Some(&first_zone) = touched.first() {
                let pop_dir = TrackBand::outward_lateral_dir(rot, is_left_side);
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
                let imp =
                    (pop_dir * pop_speed + v.chassis.vel.as_vec3().with_y(0.0) * 0.25).to_array();
                for &extra_zone in &touched[1..] {
                    corpse.mutilation_mask = raise_mutilation_stage(
                        corpse.mutilation_mask,
                        to_proto_zone(extra_zone),
                        MUTILATION_STAGE_CRUSHED,
                    );
                }
                corpse.destroyed_zones_mask = sync_destroyed_mask_from_mutilation(
                    corpse.destroyed_zones_mask,
                    corpse.mutilation_mask,
                );
                if let Some(upd) = apply_postmortem_corpse_damage(
                    &mut corpse,
                    first_zone,
                    10.0,
                    DamageCause::TrackCrush,
                    0.0,
                    0.0,
                    0.0,
                    imp,
                ) {
                    broadcast_sector0(
                        &mut packets,
                        sessions.iter().copied(),
                        &ServerMessage::CorpsePostMortemUpdate(upd),
                    );
                }
                break;
            }
        }
    }

    // 5) Broadcast updated `MedicalState (0x0A)`, owner-only `MedicalDetailedState (0x28)`, and `PeerMedicalVisualSync (0x2B)`.
    let periodic_sync = runtime
        .sync_tick
        .is_multiple_of(DETAILED_PERIODIC_SYNC_TICKS);
    for (entity, owner, gm, _, _, kin, med, posture, _, _, _) in &players {
        let net_id = player_network_id(owner.0) as u32;
        let refresh =
            runtime.posture_update(net_id, posture.wire_posture_and_impulse().0, periodic_sync);
        if refresh && !dirty_visuals.contains(&entity) {
            dirty_visuals.push(entity);
        }
        let is_dirty = refresh || dirty_players.contains(&entity);
        if is_dirty {
            broadcast_sector0(
                &mut packets,
                sessions.iter().copied(),
                &ServerMessage::MedicalState(build_medical_state_msg(net_id, &med.0)),
            );
        }
        if is_dirty || (periodic_sync && !is_invulnerable_gamemode(gm)) {
            send_sector0_to_player(
                &mut packets,
                owner.0,
                &ServerMessage::MedicalDetailedState(build_detailed_state_msg(
                    net_id,
                    &med.0,
                    *posture,
                    kin.dead_elapsed_s,
                )),
            );
        }
    }

    // Send persistent layers to observers entering range after a completed treatment.
    if periodic_sync {
        for (entity, _, _, _, _, _, med, _, _, _, _) in &players {
            if med.0.zones.iter().any(|z| z.dressings_mask != 0) && !dirty_visuals.contains(&entity)
            {
                dirty_visuals.push(entity);
            }
        }
    }
    for entity in dirty_visuals {
        if let Ok((_, owner, _, tf, _, _, med, posture, _, _, _)) = players.get(entity) {
            let net_id = player_network_id(owner.0) as u32;
            let vis =
                build_peer_visual_msg(net_id, &med.0, *posture, runtime.peer_visuals.get(&net_id));
            broadcast_peer_visual_within_range(&mut packets, tf.translation, &peer_positions, &vis);
        }
    }
}

fn override_downed_pose(
    mut all_impaired: Query<
        (
            &PlayerMedical,
            &PlayerPostureState,
            Option<&PlayerGameMode>,
            &mut Pose,
        ),
        With<Player>,
    >,
) {
    for (med, posture, gm, mut pose) in &mut all_impaired {
        if is_invulnerable_gamemode(gm) {
            continue;
        }
        match med.0.life_state {
            LifeState::Downed { .. } => {
                pose.set_if_neq(Pose::Swimming);
            }
            LifeState::Dead => {
                pose.set_if_neq(Pose::Dying);
            }
            LifeState::Alive => {
                if posture.is_immobilized() {
                    pose.set_if_neq(Pose::Swimming);
                }
            }
        }
    }
}

#[cfg(test)]
mod fall_threshold_tests {
    use super::*;
    use sector0_medical::{WoundKind, apply_anatomical_damage};

    #[test]
    fn posture_updates_reach_the_peer_even_for_an_external_knockdown() {
        let mut runtime = MedicalRuntimeState::default();
        assert!(!runtime.posture_update(7, 0, false));
        assert!(runtime.posture_update(7, 1, false));
        assert!(!runtime.posture_update(7, 1, false));
        assert!(runtime.posture_update(7, 1, true));
        assert!(!runtime.posture_update(8, 0, true));
        assert!(runtime.posture_update(7, 2, false));
        assert!(runtime.posture_update(7, 0, false));
        assert!(!runtime.posture_update(7, 0, true));
    }

    #[test]
    fn carry_player_step_into_fall_but_ignore_teleports_and_lulls() {
        let start = DVec3::new(1.0, 2.0, 3.0);
        let motion = LastVerticalVelocity {
            prev_sim_pos: Some(start),
            ..Default::default()
        };
        let next = start + DVec3::new(0.18, 0., -0.24);
        assert!((motion.entry_velocity(next).length() - 6.).abs() < 0.001);
        assert_eq!(motion.entry_velocity(start), glam::Vec3::ZERO);
        assert_eq!(
            motion.entry_velocity(next + DVec3::X * 50.),
            glam::Vec3::ZERO
        );
        assert_eq!(motion.entry_velocity(DVec3::NAN), glam::Vec3::ZERO);
        let mut history = motion;
        history.track_step(next);
        assert!((history.entry_velocity(next).length() - 6.).abs() < 0.001);
        history.track_step(next);
        assert_eq!(history.entry_velocity(next), glam::Vec3::ZERO);
        history.track_step(next + DVec3::Z * 40.);
        assert_eq!(
            history.entry_velocity(next + DVec3::Z * 40.),
            glam::Vec3::ZERO
        );
    }

    #[test]
    fn unrelated_falls_do_not_repeat_a_players_last_stagger() {
        let mut runtime = MedicalRuntimeState::default();
        let front_thorax = DeathStaggerInput {
            seed: 0,
            last_stagger: None,
            yaw_rad: 0.0,
            hit_zone: Some(BodyZone::Thorax),
            hit_dir_xz: -glam::Vec3::Z,
            impulse: glam::Vec3::new(0.0, 0.2, -1.5),
            pre_fall_speed_mps: 0.0,
            hit_height_rel: 1.1,
            caliber_mm: 5.45,
            is_blast: false,
            is_crouching: false,
            is_prone: false,
            is_torn_or_crushed: false,
        };
        let mut prev_7 = None;
        for corpse_id in 1..=8 {
            let k = runtime
                .select_player_stagger(7, corpse_id, front_thorax)
                .expect("standing chest hit should pick a stagger");
            assert!(k <= 17);
            assert_ne!(Some(k), prev_7, "consecutive chest staggers must not repeat");
            prev_7 = Some(k);
        }
        // Headshot, blast, and prone deaths MUST return None (no upright stagger).
        let mut head = front_thorax;
        head.hit_zone = Some(BodyZone::Head);
        assert_eq!(runtime.select_player_stagger(7, 20, head), None);
        let mut blast = front_thorax;
        blast.is_blast = true;
        assert_eq!(runtime.select_player_stagger(7, 21, blast), None);
        let mut prone = front_thorax;
        prone.is_prone = true;
        assert_eq!(runtime.select_player_stagger(7, 22, prone), None);
    }

    #[test]
    fn restored_body_carries_current_age_identity_and_single_expiry() {
        let mut corpse = PlayerCorpseEntity {
            velocity: glam::Vec3::ZERO,
            fall_progress: 0.,
            corpse_id: 8,
            owner_entity_id: 3,
            pos: DVec3::ZERO,
            lean_dir_rad: 0.,
            posture: NpcPosture::DeadIntact,
            destroyed_zones_mask: 2,
            mutilation_mask: raise_mutilation_stage(
                0,
                to_proto_zone(BodyZone::Thorax),
                MUTILATION_STAGE_DESTROYED,
            ),
            corpse_zone_dmg: [0.0; 7],
            armor: ArmorLoadout::default(),
            lifetime_s: PLAYER_CORPSE_LIFETIME_S - 11.5,
            event_seq: 4,
            birth: Some(build_corpse_ragdoll_msg(
                3,
                DVec3::ZERO,
                [0.; 3],
                DismembermentKind::IntactRagdoll,
                true,
            )),
        };
        let birth = corpse.birth.as_mut().unwrap();
        birth.binding = Some(CorpseBinding {
            corpse_id: 8,
            age_ms: 0,
            event_seq: 1,
            yaw_rad: 0.6,
            prone: true,
            stagger: None,
            destroyed_mask: 0,
            mutilation_mask: 0,
        });
        let a = corpse.snapshot().unwrap();
        let k = a.binding.unwrap();
        assert_eq!(
            (
                k.corpse_id,
                k.age_ms,
                k.event_seq,
                k.destroyed_mask,
                k.mutilation_mask
            ),
            (8, 11500, 4, 2, corpse.mutilation_mask)
        );
        assert!(k.prone);
        assert_eq!(a, corpse.snapshot().unwrap());
        corpse.lifetime_s = 0.;
        assert_eq!(corpse.snapshot().unwrap().binding.unwrap().age_ms, 60000);
    }

    #[test]
    fn normal_jump_and_short_drop_never_trigger_leg_fracture() {
        let mut kin = LastVerticalVelocity::default();
        // Normal Minecraft jump (~1.25 blocks up, then ~1.25 blocks down with realistic MC gravity ~0.48 m/tick!)
        for dy in [
            0.42, 0.33, 0.25, 0.16, 0.08, -0.08, -0.24, -0.45, -0.48, 0.0, 0.0,
        ] {
            assert_eq!(
                step_fall_impact_blocks(&mut kin, dy, 0.22),
                None,
                "normal jump tick dy={dy} must never trigger fall damage"
            );
        }

        // 4.5-block drop (< 5.0 blocks threshold) must also deal 0 fall damage
        for dy in [-0.5, -0.8, -1.0, -1.1, -1.1, 0.0, 0.0] {
            assert_eq!(
                step_fall_impact_blocks(&mut kin, dy, 0.15),
                None,
                "4.5-block fall must remain below 5-block fracture threshold"
            );
        }
    }

    #[test]
    fn five_block_fall_and_tcp_gap_trigger_leg_fracture_damage() {
        let mut kin = LastVerticalVelocity::default();
        // 5.2-block fall with a 1-tick TCP zero-dy lull mid-air
        let mut triggered = None;
        for dy in [-0.6, -0.9, -1.1, 0.0, -1.3, -1.3, 0.0, 0.0] {
            if let Some(blocks) = step_fall_impact_blocks(&mut kin, dy, 0.15) {
                triggered = Some(blocks);
            }
        }
        let blocks = triggered.expect("5.2-block fall must trigger impact after landing");
        assert!((blocks - 5.2).abs() < 1e-3, "got {blocks}");

        // Verify resulting fall damage fractures legs
        let mut state = PlayerMedicalState::new();
        let half = (38.0 + (blocks - FALL_DAMAGE_MIN_BLOCKS).max(0.0) * 11.0) * 0.5;
        let _ = apply_anatomical_damage(
            &mut state,
            AnatomicalHit::default_for(BodyZone::LeftLeg),
            half,
            DamageCause::Fall,
            0.0,
            0.0,
            100.0,
            0.15,
        );
        assert!(state.zone(BodyZone::LeftLeg).fractured);
        assert!(state.meta.effective_pain_01 >= 0.45);
    }

    #[test]
    fn teleport_drop_resets_without_bogus_fall_damage() {
        let mut kin = LastVerticalVelocity::default();
        assert_eq!(step_fall_impact_blocks(&mut kin, -12.0, 0.0), None);
        assert_eq!(step_fall_impact_blocks(&mut kin, 0.0, 0.0), None);
        assert_eq!(step_fall_impact_blocks(&mut kin, 0.0, 0.0), None);
    }

    #[test]
    fn impaired_movement_clamp_grants_roll_and_tac_sprint_headroom() {
        let dt = f64::from(FIXED_TICK_DT_S);
        let walk_only = compute_impaired_max_horiz_step_m(
            0.85,
            1.0,
            LifeState::Alive,
            false,
            false,
            false,
            false,
            dt,
        );
        let with_tac = compute_impaired_max_horiz_step_m(
            0.85,
            1.0,
            LifeState::Alive,
            false,
            false,
            true,
            false,
            dt,
        );
        let with_roll = compute_impaired_max_horiz_step_m(
            0.85,
            1.0,
            LifeState::Alive,
            false,
            true,
            false,
            false,
            dt,
        );
        let exhausted_no_tac = compute_impaired_max_horiz_step_m(
            1.0,
            1.0,
            LifeState::Alive,
            false,
            false,
            true,
            true,
            dt,
        );
        let healthy_encumbered_jump = compute_impaired_max_horiz_step_m(
            1.0,
            0.94,
            LifeState::Alive,
            false,
            false,
            false,
            false,
            dt,
        );
        assert!(
            with_tac > walk_only * 1.09,
            "tac sprint must grant >= +10% headroom"
        );
        assert!(
            with_roll >= 8.0 * dt,
            "active combat roll must grant impulse headroom without rubber-band"
        );
        assert!(
            exhausted_no_tac >= 4.35 * dt && exhausted_no_tac <= 5.20 * dt,
            "leg exhaustion must permit normal walk without rubber-band while capping sprint"
        );
        let heavy_encumbered_jump = compute_impaired_max_horiz_step_m(
            1.0,
            0.76,
            LifeState::Alive,
            false,
            false,
            false,
            false,
            dt,
        );
        assert!(
            healthy_encumbered_jump >= 9.5 * dt,
            "26 kg encumbered sprint-jump takeoff (~9.27 m/s) must never rubber-band"
        );
        assert!(
            heavy_encumbered_jump >= 8.5 * dt,
            ">42 kg encumbered sprint-jump takeoff (~8.26 m/s) must never rubber-band"
        );
    }

    #[test]
    fn player_corpse_cumulative_mutilation_propagates_to_0x47_and_0x48() {
        let make_corpse = |armor: ArmorLoadout| {
            let mut birth = build_corpse_ragdoll_msg(
                42,
                DVec3::ZERO,
                [0.0; 3],
                DismembermentKind::IntactRagdoll,
                true,
            );
            birth.binding = Some(CorpseBinding {
                corpse_id: 17,
                age_ms: 0,
                event_seq: 1,
                yaw_rad: 0.0,
                prone: false,
                stagger: Some(4),
                destroyed_mask: 0,
                mutilation_mask: 0,
            });
            PlayerCorpseEntity {
                birth: Some(birth),
                velocity: glam::Vec3::ZERO,
                fall_progress: 1.0,
                corpse_id: 17,
                owner_entity_id: 42,
                pos: DVec3::ZERO,
                lean_dir_rad: 0.0,
                posture: NpcPosture::DeadIntact,
                destroyed_zones_mask: 0,
                mutilation_mask: 0,
                corpse_zone_dmg: [0.0; 7],
                armor,
                lifetime_s: 55.0,
                event_seq: 1,
            }
        };

        // 1) Unhelmeted corpse: Head 55 dmg -> Stage 1 (0x48 & 0x47 match); +70 dmg -> Stage 2.
        let mut bare = make_corpse(ArmorLoadout::default());
        let upd1 = apply_corpse_ballistic_damage(
            &mut bare,
            BodyZone::Head,
            55.0,
            7.62,
            false,
            false,
            2,
            [0.0, 0.2, 1.2],
        )
        .expect("Head Stage 1 must emit 0x48");
        assert_eq!(upd1.hit_zone, BodyZone::Head as u8);
        assert_eq!(
            mutilation_stage(upd1.mutilation_mask, to_proto_zone(BodyZone::Head)),
            MUTILATION_STAGE_PARTIAL
        );
        assert_eq!(upd1.posture, NpcPosture::DeadTornOpen);
        assert_eq!(upd1.destroyed_zones_mask & ZONE_BIT_HEAD, 0);
        let snap1 = bare.snapshot().unwrap().binding.unwrap();
        assert_eq!(snap1.mutilation_mask, bare.mutilation_mask);
        assert_eq!(snap1.destroyed_mask, bare.destroyed_zones_mask);

        let upd2 = apply_corpse_ballistic_damage(
            &mut bare,
            BodyZone::Head,
            150.0,
            7.62,
            false,
            false,
            2,
            [0.0, 0.3, 1.5],
        )
        .expect("Head Stage 2 must emit 0x48");
        assert_eq!(
            mutilation_stage(upd2.mutilation_mask, to_proto_zone(BodyZone::Head)),
            MUTILATION_STAGE_DESTROYED
        );
        assert_ne!(upd2.destroyed_zones_mask & ZONE_BIT_HEAD, 0);
        assert_eq!(
            bare.snapshot().unwrap().binding.unwrap().mutilation_mask,
            upd2.mutilation_mask
        );

        // 2) Helmeted corpse requires >= 110 dmg on Head for Stage 1, while non-zero impulse still emits 0x48 twitch.
        let helmet_armor = ArmorLoadout {
            helmet: sector0_medical::armor_hook::ArmorZonePlate::from_gear_id("helmet_6b47", None),
            ..ArmorLoadout::default()
        };
        let mut helmeted = make_corpse(helmet_armor);
        let twitch = apply_corpse_ballistic_damage(
            &mut helmeted,
            BodyZone::Head,
            60.0,
            7.62,
            false,
            false,
            1,
            [0.5, 0.1, 0.0],
        )
        .expect("non-zero impulse must still emit 0x48");
        assert_eq!(twitch.mutilation_mask, 0);
        let st1 = apply_corpse_ballistic_damage(
            &mut helmeted,
            BodyZone::Head,
            55.0,
            7.62,
            false,
            false,
            1,
            [0.0, 0.0, 0.0],
        )
        .expect("cumulative 115 dmg must escalate helmeted Head to Stage 1");
        assert_eq!(
            mutilation_stage(st1.mutilation_mask, to_proto_zone(BodyZone::Head)),
            MUTILATION_STAGE_PARTIAL
        );

        // 3) Per-zone TrackCrush sets Stage 3 ONLY on touched LeftLeg; blast > 3.5 m applies velocity without tearing.
        let mut crushed = make_corpse(ArmorLoadout::default());
        let crush_upd = apply_postmortem_corpse_damage(
            &mut crushed,
            BodyZone::LeftLeg,
            10.0,
            DamageCause::TrackCrush,
            0.0,
            0.0,
            0.0,
            [-2.4, 0.5, 0.0],
        )
        .expect("TrackCrush must emit 0x48");
        assert_eq!(crush_upd.posture, NpcPosture::DeadCrushed);
        assert_eq!(crush_upd.hit_zone, BodyZone::LeftLeg as u8);
        assert_eq!(
            mutilation_stage(crush_upd.mutilation_mask, to_proto_zone(BodyZone::LeftLeg)),
            MUTILATION_STAGE_CRUSHED
        );
        assert_eq!(
            mutilation_stage(crush_upd.mutilation_mask, to_proto_zone(BodyZone::RightLeg)),
            0
        );
        assert_eq!(crushed.destroyed_zones_mask, ZONE_BIT_LEFT_LEG);
        assert!(crushed.velocity.x < -1.0);

        let mut blasted = make_corpse(ArmorLoadout::default());
        let launch_upd = apply_postmortem_corpse_damage(
            &mut blasted,
            BodyZone::Thorax,
            6.0,
            DamageCause::Blast,
            0.0,
            200.0,
            5.0,
            [6.0, 4.5, 0.0],
        )
        .expect("blast > 3.5 m must launch corpse");
        assert_eq!(launch_upd.mutilation_mask, 0);
        assert_eq!(launch_upd.destroyed_zones_mask, 0);
        assert!(blasted.velocity.x >= 5.5 && blasted.velocity.y >= 4.0);
    }

    fn decode_sector0_packets(app: &mut App) -> Vec<ServerMessage> {
        use bevy_ecs::message::Messages;
        use mcrs_minecraft_protocol::{Decode, VarInt, packets::common};

        app.world_mut()
            .resource_mut::<Messages<OutboundPlayerPacket>>()
            .drain()
            .filter_map(|pkt| {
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
                sector0_protocol::decode_server(raw.data.0.0).ok()
            })
            .collect()
    }

    #[test]
    fn per_zone_caliber_is_preserved_across_grouped_blast_events() {
        let player = Entity::from_raw_u32(1).unwrap();
        let group = [
            PlayerMedicalDamageEvent {
                player,
                hit: AnatomicalHit::default_for(BodyZone::LeftLeg),
                damage: 18.0,
                cause: DamageCause::Blast,
                caliber_mm: 5.45,
                overpressure_kpa: 220.0,
                blast_dist_m: 1.0,
                impulse: [0.0; 3],
                ballistic_wound: None,
                shrapnel_rng_unit: None,
            },
            PlayerMedicalDamageEvent {
                player,
                hit: AnatomicalHit::default_for(BodyZone::Thorax),
                damage: 95.0,
                cause: DamageCause::Blast,
                caliber_mm: 0.0,
                overpressure_kpa: 220.0,
                blast_dist_m: 1.0,
                impulse: [0.0; 3],
                ballistic_wound: None,
                shrapnel_rng_unit: None,
            },
            PlayerMedicalDamageEvent {
                player,
                hit: AnatomicalHit::default_for(BodyZone::Head),
                damage: 40.0,
                cause: DamageCause::Blast,
                caliber_mm: 30.0,
                overpressure_kpa: 220.0,
                blast_dist_m: 1.0,
                impulse: [0.0; 3],
                ballistic_wound: None,
                shrapnel_rng_unit: None,
            },
        ];

        let per_zone = batch_per_zone_max_caliber(&group);
        assert_eq!(per_zone[BodyZone::LeftLeg as usize], 5.45);
        assert_eq!(per_zone[BodyZone::Thorax as usize], 0.0);
        assert_eq!(per_zone[BodyZone::Head as usize], 30.0);

        let mut state = PlayerMedicalState::new();
        let applied = apply_damage_group_to_state(&mut state, None, &group);
        assert_eq!(applied.outcome.life_state, LifeState::Dead);
        assert_eq!(
            applied.outcome.ragdoll,
            Some(DismembermentKind::ZoneDestroyed(BodyZone::Head))
        );
        assert_eq!(applied.primary_hit.zone, BodyZone::Head);
        assert_eq!(applied.primary_caliber_mm, 30.0);

        // Even when Thorax survives, a 30 mm Head hit after a 5.45 mm limb hit keeps its caliber.
        let two_zone = [group[0], group[2]];
        let mut state2 = PlayerMedicalState::new();
        let applied2 = apply_damage_group_to_state(&mut state2, None, &two_zone);
        assert_eq!(applied2.outcome.life_state, LifeState::Dead);
        assert_eq!(
            applied2.outcome.ragdoll,
            Some(DismembermentKind::ZoneDestroyed(BodyZone::Head))
        );
        assert_eq!(applied2.primary_hit.zone, BodyZone::Head);
        assert_eq!(applied2.primary_caliber_mm, 30.0);
    }

    #[test]
    fn shrapnel_rng_unit_controls_lodgment_deterministically() {
        let player = Entity::from_raw_u32(2).unwrap();
        let make_ev = |rng: Option<f32>| PlayerMedicalDamageEvent {
            player,
            hit: AnatomicalHit::default_for(BodyZone::RightArm),
            damage: 12.0,
            cause: DamageCause::Shrapnel,
            caliber_mm: 0.0,
            overpressure_kpa: 0.0,
            blast_dist_m: 5.0,
            impulse: [0.0; 3],
            ballistic_wound: None,
            shrapnel_rng_unit: rng,
        };
        let has_lodged = |state: &PlayerMedicalState| {
            state
                .zone(BodyZone::RightArm)
                .iter_wounds()
                .any(|w| w.kind == WoundKind::LodgedShrapnel)
        };

        let mut lodged = PlayerMedicalState::new();
        apply_damage_group_to_state(&mut lodged, None, &[make_ev(Some(0.10))]);
        assert!(has_lodged(&lodged), "rng 0.10 < 0.72 must lodge shrapnel");

        let mut clean = PlayerMedicalState::new();
        apply_damage_group_to_state(&mut clean, None, &[make_ev(Some(0.90))]);
        assert!(
            !has_lodged(&clean),
            "rng 0.90 >= 0.72 must NOT lodge shrapnel"
        );

        let mut default_rng = PlayerMedicalState::new();
        apply_damage_group_to_state(&mut default_rng, None, &[make_ev(None)]);
        assert!(
            has_lodged(&default_rng),
            "None must fall back to 0.25 (< 0.72)"
        );

        let mut nan_rng = PlayerMedicalState::new();
        apply_damage_group_to_state(&mut nan_rng, None, &[make_ev(Some(f32::NAN))]);
        assert!(
            has_lodged(&nan_rng),
            "NaN must fall back to 0.25 (< 0.72)"
        );
    }

    #[test]
    fn water_climbables_and_stairs_reset_fall_distance_while_airborne_drops_still_hurt() {
        use bevy_ecs::system::RunSystemOnce;
        use mcrs_minecraft_engine_registries::test_corpus;
        use mcrs_minecraft_engine_world::palette::{ChunkBlocks, SectionStates};
        use mcrs_minecraft_engine_world::world::dimension::DimensionTypeConfig;
        use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;
        use mcrs_voxel::{LocalPos, SectionPos};

        // 1) Water resets a 10-block fall to 0 damage.
        let mut kin = LastVerticalVelocity::default();
        for dy in [-1.5, -2.0, -2.0, -2.0, -2.5] {
            assert_eq!(step_fall_impact_blocks(&mut kin, dy, 0.0), None);
        }
        assert!(kin.fall_distance_m >= 9.5);
        assert_eq!(
            step_fall_impact_blocks_in_env(
                &mut kin,
                -0.3,
                0.0,
                FallSurfaceContext {
                    in_water: true,
                    ..Default::default()
                },
            ),
            None
        );
        assert_eq!(kin.fall_distance_m, 0.0);
        assert_eq!(step_fall_impact_blocks(&mut kin, 0.0, 0.0), None);
        assert_eq!(step_fall_impact_blocks(&mut kin, 0.0, 0.0), None);

        // 2) Climbing down a 12-block ladder deals 0 fall damage.
        let climb = FallSurfaceContext {
            on_climbable: true,
            ..Default::default()
        };
        for _ in 0..24 {
            assert_eq!(step_fall_impact_blocks_in_env(&mut kin, -0.5, 0.0, climb), None);
        }
        assert_eq!(kin.fall_distance_m, 0.0);
        assert_eq!(step_fall_impact_blocks(&mut kin, 0.0, 0.0), None);
        assert_eq!(step_fall_impact_blocks(&mut kin, 0.0, 0.0), None);

        // 3) Walking down 16 stair steps deals 0 fall damage.
        let stairs = FallSurfaceContext {
            on_stairs_or_slab: true,
            ..Default::default()
        };
        for _ in 0..16 {
            assert_eq!(step_fall_impact_blocks_in_env(&mut kin, -0.5, 0.22, stairs), None);
            assert_eq!(step_fall_impact_blocks_in_env(&mut kin, 0.0, 0.22, stairs), None);
        }
        assert_eq!(kin.fall_distance_m, 0.0);

        // 4) Falling 8 blocks through open air and landing on stairs STILL triggers fall impact.
        for dy in [-1.5, -2.0, -2.0, -2.5] {
            assert_eq!(step_fall_impact_blocks(&mut kin, dy, 0.1), None);
        }
        assert_eq!(step_fall_impact_blocks_in_env(&mut kin, 0.0, 0.0, stairs), None);
        let impact = step_fall_impact_blocks_in_env(&mut kin, 0.0, 0.0, stairs)
            .expect("8-block airborne drop onto stairs must still trigger fall damage");
        assert!((impact - 8.0).abs() < 1e-3);

        // 5) Real voxel sampler detects water, ladder/vines/scaffolding, and stairs/slabs.
        let (blocks, _) = test_corpus();
        let mut states = SectionStates::homogeneous(BlockStateId::AIR);
        states.set(
            LocalPos::new(1, 2, 1),
            blocks.default_state("minecraft:water").unwrap(),
        );
        states.set(
            LocalPos::new(2, 2, 1),
            blocks.default_state("minecraft:ladder").unwrap(),
        );
        states.set(
            LocalPos::new(3, 2, 1),
            blocks.default_state("minecraft:scaffolding").unwrap(),
        );
        states.set(
            LocalPos::new(4, 2, 1),
            blocks.default_state("minecraft:vine").unwrap(),
        );
        states.set(
            LocalPos::new(5, 2, 1),
            blocks.default_state("minecraft:weeping_vines").unwrap(),
        );
        states.set(
            LocalPos::new(6, 2, 1),
            blocks.default_state("minecraft:twisting_vines").unwrap(),
        );
        states.set(
            LocalPos::new(7, 2, 1),
            blocks.default_state("minecraft:oak_stairs").unwrap(),
        );
        states.set(
            LocalPos::new(8, 2, 1),
            blocks.default_state("minecraft:stone_slab").unwrap(),
        );

        let mut app = App::new();
        let pos = SectionPos::new(0, 0, 0);
        let mut index = SectionIndex::new();
        let section = app.world_mut().spawn_empty().id();
        index.insert(pos, section);
        index.land(pos, section, ChunkBlocks::new(states), None, false);
        let dim = app
            .world_mut()
            .spawn((Dimension, index, DimensionTypeConfig::new(0, 16)))
            .id();
        app.insert_resource(blocks.clone());
        app.world_mut()
            .run_system_once(move |world: WorldView, blocks: Res<Blocks>| {
                let view = world.get(dim);
                let broken = HashSet::new();
                assert!(
                    sample_fall_surface_context(
                        DVec3::new(1.5, 2.0, 1.5),
                        view.as_ref(),
                        Some(&blocks),
                        &broken,
                    )
                    .in_water
                );
                for x in [2.5, 3.5, 4.5, 5.5, 6.5] {
                    assert!(
                        sample_fall_surface_context(
                            DVec3::new(x, 2.0, 1.5),
                            view.as_ref(),
                            Some(&blocks),
                            &broken,
                        )
                        .on_climbable,
                        "expected climbable at x={x}"
                    );
                }
                for (x, y) in [(7.5, 3.0), (8.5, 2.5)] {
                    assert!(
                        sample_fall_surface_context(
                            DVec3::new(x, y, 1.5),
                            view.as_ref(),
                            Some(&blocks),
                            &broken,
                        )
                        .on_stairs_or_slab,
                        "expected stairs/slab at ({x}, {y})"
                    );
                }
            })
            .unwrap();
    }

    #[test]
    fn fall_batches_both_legs_and_lethal_fall_or_broken_leg_sprint_spawns_corpse() {
        use mcrs_minecraft_engine_world::world::dimension::DimensionTypeConfig;
        use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;

        // 1) Batched single fall onto surgery-capped legs transitions Alive -> Downed ONCE (not Dead).
        let mut batched = PlayerMedicalState::new();
        batched.zone_mut(BodyZone::LeftLeg).max_hp = 32.0;
        batched.zone_mut(BodyZone::LeftLeg).hp = 32.0;
        batched.zone_mut(BodyZone::RightLeg).max_hp = 32.0;
        batched.zone_mut(BodyZone::RightLeg).hp = 32.0;
        let (outcome, _) = apply_fall_damage_batch(&mut batched, 17.0);
        assert!(
            matches!(outcome.life_state, LifeState::Downed { .. }),
            "single batched fall must enter Downed instead of double-hitting to Dead, got {:?}",
            outcome.life_state
        );

        // 2) Lethal fall AND broken-leg sprint death in `step_medical_simulation` both spawn corpses.
        let mut app = App::new();
        app.insert_resource(VehicleCatalog::load_default());
        app.init_resource::<TickBrokenBlocks>();
        app.init_resource::<MedicalRuntimeState>();
        app.add_message::<PlayerMedicalDamageEvent>();
        app.add_message::<OutboundPlayerPacket>();
        app.add_systems(FixedUpdate, step_medical_simulation);
        app.world_mut()
            .spawn((Dimension, SectionIndex::new(), DimensionTypeConfig::new(0, 16)));

        let fall_session = PlayerSession(21);
        let fall_player = app
            .world_mut()
            .spawn((
                Player,
                Owner(fall_session),
                PlayerGameMode(GameMode::Survival),
                Transform::from_xyz(0.0, 2.0, 0.0),
                LastTrackedPos(Some(DVec3::new(0.0, 2.0, 0.0))),
                LastVerticalVelocity {
                    prev_sim_pos: Some(DVec3::new(0.0, 2.0, 0.0)),
                    last_step: glam::Vec3::ZERO,
                    fall_distance_m: 34.0,
                    steady_ground_ticks: 1,
                    dead_elapsed_s: 0.0,
                },
                PlayerMedical::default(),
                PlayerPostureState::Normal,
            ))
            .id();

        let sprint_session = PlayerSession(22);
        let mut sprint_med = PlayerMedical::default();
        sprint_med.0.zone_mut(BodyZone::LeftLeg).hp = 0.0;
        sprint_med.0.zone_mut(BodyZone::RightLeg).hp = 0.0;
        sprint_med.0.zone_mut(BodyZone::Stomach).hp = 0.0;
        sprint_med.0.zone_mut(BodyZone::LeftArm).hp = 0.0;
        sprint_med.0.zone_mut(BodyZone::RightArm).hp = 0.0;
        sprint_med.0.zone_mut(BodyZone::Head).hp = 1.0;
        sprint_med.0.zone_mut(BodyZone::Thorax).hp = 0.01;
        sprint_med.0.prior_knockout_zones_mask = BodyZone::Thorax.bit();
        sprint_med.0.sprint_trauma_accum_s = 0.72;
        let sprint_player = app
            .world_mut()
            .spawn((
                Player,
                Owner(sprint_session),
                PlayerGameMode(GameMode::Survival),
                Transform::from_xyz(0.35, 2.0, 0.0),
                LastTrackedPos(Some(DVec3::new(0.0, 2.0, 0.0))),
                LastVerticalVelocity {
                    prev_sim_pos: Some(DVec3::new(0.0, 2.0, 0.0)),
                    last_step: glam::Vec3::ZERO,
                    fall_distance_m: 0.0,
                    steady_ground_ticks: 2,
                    dead_elapsed_s: 0.0,
                },
                sprint_med,
                PlayerPostureState::Normal,
            ))
            .id();

        app.world_mut().run_schedule(FixedUpdate);

        assert_eq!(
            app.world().get::<PlayerMedical>(fall_player).unwrap().0.life_state,
            LifeState::Dead
        );
        assert_eq!(
            app.world().get::<PlayerMedical>(sprint_player).unwrap().0.life_state,
            LifeState::Dead
        );

        let fall_net = player_network_id(fall_session) as u32;
        let sprint_net = player_network_id(sprint_session) as u32;
        let mut corpse_q = app.world_mut().query::<&PlayerCorpseEntity>();
        let corpse_owners: Vec<u32> = corpse_q
            .iter(app.world())
            .map(|c| c.owner_entity_id)
            .collect();
        assert!(
            corpse_owners.contains(&fall_net),
            "lethal fall must spawn a PlayerCorpseEntity"
        );
        assert!(
            corpse_owners.contains(&sprint_net),
            "broken-leg sprint death must spawn a PlayerCorpseEntity"
        );

        let msgs = decode_sector0_packets(&mut app);
        assert!(
            msgs.iter()
                .any(|m| matches!(m, ServerMessage::CorpseRagdoll(c) if c.entity_id == fall_net)),
            "lethal fall must broadcast CorpseRagdoll"
        );
        assert!(
            msgs.iter()
                .any(|m| matches!(m, ServerMessage::CorpseRagdoll(c) if c.entity_id == sprint_net)),
            "broken-leg sprint death must broadcast CorpseRagdoll"
        );
    }

    #[test]
    fn respawn_resets_prone_and_crouch_stance_and_broadcasts_standing_sync() {
        use sector0_weapons::PlayerStance;

        for start_stance in [PlayerStance::Prone, PlayerStance::Crouching] {
            let mut app = App::new();
            app.insert_resource(VehicleCatalog::load_default());
            app.init_resource::<MedicalRuntimeState>();
            app.add_message::<Sector0ClientPacket>();
            app.add_message::<OutboundPlayerPacket>();
            app.add_systems(FixedUpdate, process_medical_client_packets);

            let session = PlayerSession(33);
            let mut med = PlayerMedical::default();
            med.0.life_state = LifeState::Dead;
            let mut stance = PlayerStanceServerState::default();
            stance.controller.current = start_stance;
            stance.controller.previous = start_stance;
            stance.controller.crawling = start_stance == PlayerStance::Prone;
            stance.controller.mounted = true;
            stance.rolling_duration_s = 0.6;
            stance.rolling_elapsed_s = 0.1;

            let player = app
                .world_mut()
                .spawn((
                    Player,
                    Owner(session),
                    PlayerGameMode(GameMode::Survival),
                    Transform::from_xyz(12.0, 4.0, -8.0),
                    LastTrackedPos(Some(DVec3::new(12.0, 4.0, -8.0))),
                    LastVerticalVelocity::default(),
                    med,
                    PlayerPostureState::Normal,
                    stance,
                ))
                .id();

            app.world_mut().write_message(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::MedicalRespawnRequest,
            });
            app.world_mut().run_schedule(FixedUpdate);

            assert_eq!(
                app.world().get::<PlayerMedical>(player).unwrap().0.life_state,
                LifeState::Alive
            );
            let after_stance = app.world().get::<PlayerStanceServerState>(player).unwrap();
            assert_eq!(after_stance.controller.current, PlayerStance::Standing);
            assert!(!after_stance.controller.crawling);
            assert!(!after_stance.controller.mounted);
            assert!(!after_stance.is_rolling());

            let net_id = player_network_id(session) as u32;
            let msgs = decode_sector0_packets(&mut app);
            assert!(
                msgs.iter().any(|m| matches!(
                    m,
                    ServerMessage::PlayerStanceSync(s)
                        if s.entity_id == net_id
                            && s.stance == PlayerStance::Standing.wire_tag()
                            && !s.crawling
                )),
                "respawn from {start_stance:?} must send PlayerStanceSync(Standing)"
            );
        }
    }
}
