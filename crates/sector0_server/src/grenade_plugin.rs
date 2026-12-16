use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{MessageReader, MessageWriter};
use bevy_ecs::prelude::{IntoScheduleConfigs, Query, Res, ResMut, Resource, Single, With};
use bevy_ecs::system::SystemParam;
use glam::{DVec3, Vec3};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_item::{Selected, Slots};
use mcrs_minecraft_engine_player::player_network_id;
use mcrs_minecraft_engine_shared::OutboundPlayerPacket;
use mcrs_minecraft_engine_world::block_update::BlockSetRequest;
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::{DimensionView, WorldView};
use mcrs_minecraft_item_component::{Count, CustomData};
use mcrs_minecraft_simulation::BlockUpdateFlags;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, BlockStateId};
use sector0_ballistics::trace_armor_layers;
use sector0_data::geo::{GeoModel, is_destructible_deco_cube};
use sector0_data::uav::{OrdnanceKind, OrdnanceSpec, parse_ordnance_spec};
use sector0_data::vehicle::VehicleSpec;
use sector0_medical::LifeState;
use sector0_protocol::messages::{
    BLAST_SOURCE_GRENADE_BLAST, ClientMessage, GrenadeEventMsg, ServerMessage, SmokeCloudMsg,
    ThrowGrenadeMsg,
};

use crate::add_dimension_scoped_plugin;
use crate::ballistics_plugin::{CustomFragmentBurst, PendingFragmentBursts};
use crate::destruct_plugin::{
    ExplosionRequest, SectorRestoreJournalRes, TickBrokenBlocks, VoxelRayHit, raycast_voxels,
};
use crate::equipment_items::{
    ITEM_ID_F1_FRAG_GRENADE, ITEM_ID_M67_FRAG_GRENADE, OFFHAND_SLOT,
    consume_equipment_item_with_overlay, player_count_item_with_overlay,
    stack_equipment_id_from_custom_data,
};
use crate::intel_plugin::TEAM_FRIENDLY;
use crate::medical_plugin::{LastVerticalVelocity, PlayerMedical};
use crate::net_bridge::{Sector0ClientPacket, broadcast_sector0, send_sector0_to_player};
use crate::npc_plugin::{AiAcousticBus, AiSoundEvent, AiSoundKind};
use crate::vehicle_plugin::{
    NextIds, SmokeCloudEntry, SmokeClouds, Vehicle, VehicleCatalog, VehicleOccupant,
    compute_vehicle_bones,
};
use crate::weapon_plugin::PlayerStanceServerState;

pub const GRENADE_ACTION_START_PIN_PULL: u8 = 0;
pub const GRENADE_ACTION_START_COOK: u8 = 1;
pub const GRENADE_ACTION_THROW_HIGH: u8 = 2;
pub const GRENADE_ACTION_THROW_UNDERHAND: u8 = 3;
pub const GRENADE_ACTION_CANCEL_PIN: u8 = 4;

pub const GRENADE_EVENT_PIN_PULLED: u8 = 0;
pub const GRENADE_EVENT_SPOON_POPPED: u8 = 1;
pub const GRENADE_EVENT_SPAWN_THROWN: u8 = 2;
pub const GRENADE_EVENT_BOUNCE: u8 = 3;
pub const GRENADE_EVENT_DETONATE: u8 = 4;
pub const GRENADE_EVENT_DESPAWN: u8 = 5;
pub const GRENADE_EVENT_PIN_CANCELLED: u8 = 6;

pub const GRENADE_RADIUS_M: f64 = 0.06;
pub const GRENADE_RESTITUTION: f32 = 0.38;
pub const GRENADE_RESTITUTION_MEDIUM: f32 = 0.28;
pub const GRENADE_RESTITUTION_SOFT: f32 = 0.18;
pub const GRENADE_WALL_RESTITUTION_HARD: f32 = 0.54;
pub const GRENADE_WALL_RESTITUTION_MEDIUM: f32 = 0.42;
pub const GRENADE_WALL_RESTITUTION_SOFT: f32 = 0.28;
pub const GRENADE_FRICTION_HARD: f32 = 0.20;
pub const GRENADE_FRICTION_MEDIUM: f32 = 0.30;
pub const GRENADE_FRICTION_SOFT: f32 = 0.42;
pub const GRENADE_WALL_FRICTION_HARD: f32 = 0.10;
pub const GRENADE_WALL_FRICTION_MEDIUM: f32 = 0.16;
pub const GRENADE_WALL_FRICTION_SOFT: f32 = 0.24;
pub const GRENADE_ROLL_DRAG_HARD: f32 = 0.8;
pub const GRENADE_ROLL_DRAG_MEDIUM: f32 = 1.4;
pub const GRENADE_ROLL_DRAG_SOFT: f32 = 2.4;

const FIXED_TICK_DT_S: f32 = 0.05;
pub const GRENADE_GRAVITY_MPS2: f32 = 9.81;
pub const ITEM_ID_RDG2_SMOKE_GRENADE: &str = "rdg2_smoke_grenade";
pub const SMOKE_GRENADE_FUZE_S: f32 = 2.2;
pub const SMOKE_GRENADE_CLOUD_RADIUS_M: f32 = 6.5;
pub const SMOKE_GRENADE_CLOUD_DURATION_S: f32 = 18.0;
pub const SMOKE_GRENADE_BLOCKS_THERMAL: bool = true;
const GRENADE_BOUNCE_ACOUSTIC_RANGE_M: f32 = 14.0;
const GRENADE_GLASS_BREAK_ACOUSTIC_RANGE_M: f32 = 22.0;
const GRENADE_BOUNCE_EVENT_MIN_VN_MPS: f32 = 0.65;
const GRENADE_FLOOR_SETTLE_VY_MPS: f32 = 0.55;
const GRENADE_ROLL_STOP_SPEED_MPS: f32 = 0.12;
const GRENADE_EYE_TOLERANCE_M: f64 = 2.5;
const GRENADE_WALL_CLAMP_MARGIN_M: f64 = GRENADE_RADIUS_M + 0.04;
const GRENADE_HIGH_THROW_LOFT_RAD: f32 = 7.0_f32.to_radians();
const GRENADE_UNDERHAND_THROW_LOFT_RAD: f32 = 2.5_f32.to_radians();
const FUZE_DETONATE_EPS_S: f32 = 1e-4;
const DEFAULT_HIGH_THROW_MPS: f32 = 29.25;
const DEFAULT_UNDERHAND_THROW_MPS: f32 = 13.8;
const THROWER_FOOT_SPEED_MAX_MPS: f32 = 8.0;
const THROWER_INHERIT_SCALE: f32 = 0.60;
const THROWER_INHERIT_Y_SCALE: f32 = 0.35;
const THROWER_TELEPORT_STEP_MAX_M: f64 = 4.0;

const M67_SPEC_FALLBACK: &str =
    include_str!("../../../assets/ordnance/m67_frag_grenade/m67_frag_grenade.ordnance.json");
const F1_SPEC_FALLBACK: &str =
    include_str!("../../../assets/ordnance/f1_frag_grenade/f1_frag_grenade.ordnance.json");
const RDG2_SMOKE_SPEC_FALLBACK: &str = r#"{
  "id": "rdg2_smoke_grenade",
  "display_name": "RDG-2B Smoke Grenade",
  "kind": "frag_grenade",
  "is_smoke": true,
  "caliber_mm": 56.0,
  "explosive_mass_kg": 0.0,
  "blast_energy_frac": 0.0,
  "blast_power": 0.0,
  "blast_radius_m": 0.0,
  "fuze_time_s": 2.2,
  "throw_speed_high_mps": 27.0,
  "throw_speed_underhand_mps": 13.8,
  "drag_coeff": 0.0052,
  "mass_kg": 0.50,
  "max_drops_per_sortie": 1
}"#;

#[derive(Resource, Clone, Debug)]
pub struct OrdnanceCatalog {
    entries: HashMap<String, OrdnanceSpec>,
}

impl OrdnanceCatalog {
    pub fn load_default() -> Self {
        let mut entries = HashMap::new();
        let root = [
            PathBuf::from("assets/ordnance"),
            PathBuf::from("../../assets/ordnance"),
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/ordnance"),
        ]
        .into_iter()
        .find(|p| p.is_dir());

        if let Some(root) = root
            && let Ok(read_dir) = std::fs::read_dir(&root)
        {
            for dir_entry in read_dir.flatten() {
                let path = dir_entry.path();
                if !path.is_dir() {
                    continue;
                }
                let Some(dir_name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let spec_path = {
                    let named = path.join(format!("{dir_name}.ordnance.json"));
                    if named.is_file() {
                        named
                    } else {
                        let generic = path.join("ordnance.json");
                        if !generic.is_file() {
                            continue;
                        }
                        generic
                    }
                };
                if let Ok(raw) = std::fs::read_to_string(&spec_path)
                    && let Ok(spec) = parse_ordnance_spec(&raw)
                {
                    entries.insert(spec.id.clone(), spec);
                }
            }
        }

        for fallback in [
            M67_SPEC_FALLBACK,
            F1_SPEC_FALLBACK,
            RDG2_SMOKE_SPEC_FALLBACK,
        ] {
            if let Ok(spec) = parse_ordnance_spec(fallback) {
                entries.entry(spec.id.clone()).or_insert(spec);
            }
        }

        Self { entries }
    }

    pub fn get(&self, id: &str) -> Option<&OrdnanceSpec> {
        self.entries.get(id)
    }

    pub fn available_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = self.entries.keys().map(String::as_str).collect();
        ids.sort_unstable();
        ids
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum HandGrenadePhase {
    PinPulled,
    Cooking { remaining_fuze_s: f32 },
}

#[derive(Debug, Clone)]
pub struct HeldGrenadeState {
    pub grenade_id: String,
    pub thrower_net_id: u32,
    pub team_id: u8,
    pub held_slot: Option<u8>,
    pub last_pos: DVec3,
    pub last_look_dir: Vec3,
    pub phase: HandGrenadePhase,
}

/// Authoritative per-player in-hand grenade pin/cook state.
#[derive(Resource, Default, Debug)]
pub struct PlayerGrenadeHands(pub HashMap<Entity, HeldGrenadeState>);

/// Active in-flight or resting live frag or smoke grenade stepped at 20 Hz.
#[derive(Debug, Clone)]
pub struct ActiveGrenade {
    pub id: u32,
    pub thrower_entity: Option<Entity>,
    pub thrower_net_id: u32,
    pub team_id: u8,
    pub grenade_id: String,
    pub is_smoke: bool,
    pub pos: DVec3,
    pub vel: Vec3,
    pub remaining_fuze_s: f32,
    pub last_surface_normal: Vec3,
    pub resting: bool,
    pub in_water: bool,
    pub bounce_count: u8,
}

/// Active live grenades in the dimension world.
#[derive(Resource, Default, Debug)]
pub struct ActiveGrenades(pub Vec<ActiveGrenade>);

#[derive(Clone, Default)]
pub struct Sector0GrenadePlugin;

impl Plugin for Sector0GrenadePlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            sub_app.insert_resource(OrdnanceCatalog::load_default());
            sub_app.init_resource::<PlayerGrenadeHands>();
            sub_app.init_resource::<ActiveGrenades>();
            sub_app.add_systems(
                FixedUpdate,
                (
                    send_existing_grenades_to_joined_players,
                    process_grenade_packets,
                    step_grenades,
                )
                    .chain()
                    .in_set(TickSet::Simulate)
                    .after(crate::vehicle_plugin::step_vehicles)
                    .before(crate::ballistics_plugin::spawn_fragment_bursts)
                    .before(crate::destruct_plugin::process_explosions),
            );
            sub_app.add_systems(
                FixedUpdate,
                drop_cooked_grenades_on_incapacitation
                    .in_set(TickSet::Simulate)
                    .after(crate::medical_plugin::step_medical_simulation)
                    .before(crate::ew_jammer_plugin::step_ew_jammers),
            );
        });
    }
}

type GrenadePlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        &'static Transform,
        Option<&'static LastVerticalVelocity>,
        Option<&'static VehicleOccupant>,
        Option<&'static PlayerMedical>,
        Option<&'static Slots>,
        Option<&'static Selected>,
        Option<&'static PlayerStanceServerState>,
    ),
    With<Player>,
>;

#[derive(SystemParam)]
struct GrenadePacketContext<'w, 's> {
    dimensions: Query<'w, 's, Entity, With<Dimension>>,
    world_view: WorldView<'w, 's>,
    blocks: Option<Res<'w, Blocks>>,
    tick_broken: Option<Res<'w, TickBrokenBlocks>>,
    ordnance: Res<'w, OrdnanceCatalog>,
    vehicle_catalog: Res<'w, VehicleCatalog>,
    vehicles: Query<'w, 's, &'static Vehicle>,
    custom_data: Query<'w, 's, &'static CustomData>,
    counts: Query<'w, 's, &'static Count>,
    next_ids: ResMut<'w, NextIds>,
    packets: MessageWriter<'w, OutboundPlayerPacket>,
}

fn is_smoke_grenade_id(id: &str) -> bool {
    id == ITEM_ID_RDG2_SMOKE_GRENADE || id.contains("smoke")
}

fn normalize_npc_grenade_id(raw: &str, is_smoke: bool) -> String {
    if is_smoke {
        match raw {
            "" | "smoke" | "rdg2" | "rdg2_smoke" => ITEM_ID_RDG2_SMOKE_GRENADE.to_owned(),
            other => other.to_owned(),
        }
    } else {
        match raw {
            "" | "f1" | "f1_grenade" => ITEM_ID_F1_FRAG_GRENADE.to_owned(),
            "m67" | "m67_grenade" => ITEM_ID_M67_FRAG_GRENADE.to_owned(),
            other => other.to_owned(),
        }
    }
}

fn canonical_grenade_id(raw: &str) -> Option<&'static str> {
    match raw {
        ITEM_ID_M67_FRAG_GRENADE => Some(ITEM_ID_M67_FRAG_GRENADE),
        ITEM_ID_F1_FRAG_GRENADE => Some(ITEM_ID_F1_FRAG_GRENADE),
        _ => None,
    }
}

fn grenade_fuze_s(spec: &OrdnanceSpec) -> f32 {
    spec.fuze_time_s
        .filter(|t| t.is_finite() && *t > 0.0)
        .unwrap_or(4.0)
}

fn player_hand_drop_pos(tf: &Transform) -> DVec3 {
    DVec3::new(tf.translation.x, tf.translation.y + 1.15, tf.translation.z)
}

fn player_eye_pos_for_stance(tf: &Transform, stance: Option<&PlayerStanceServerState>) -> DVec3 {
    let eye_h = stance.map_or(1.62_f64, |s| f64::from(s.controller.current.eye_height_m()));
    DVec3::new(tf.translation.x, tf.translation.y + eye_h, tf.translation.z)
}

/// Clamps a client-requested grenade eye/spawn position strictly before any solid voxel
/// blocking `server_eye -> requested_eye` so players cannot throw grenades through walls.
fn clamp_throw_eye_pos(
    server_eye: DVec3,
    requested_eye: DVec3,
    ray_hit: impl FnOnce(DVec3, DVec3, f64) -> Option<VoxelRayHit>,
) -> DVec3 {
    if !server_eye.is_finite() {
        return requested_eye;
    }
    if !requested_eye.is_finite() {
        return server_eye;
    }
    let delta = requested_eye - server_eye;
    let dist = delta.length();
    if !dist.is_finite() || dist <= 1e-4 {
        return server_eye;
    }
    let dir = delta / dist;
    let Some(hit) = ray_hit(server_eye, dir, dist + GRENADE_RADIUS_M) else {
        return requested_eye;
    };
    if !hit.dist.is_finite() || hit.dist <= 1e-4 {
        return server_eye;
    }
    let safe_dist = (hit.dist - GRENADE_WALL_CLAMP_MARGIN_M).clamp(0.0, dist);
    server_eye + dir * safe_dist
}

/// Resolves the fragmentation hemisphere normal on detonation.
/// Resting or ground-adjacent grenades always use an upward ground normal (`Vec3::Y` fallback),
/// never a horizontal wall collision normal that would drive half the shrapnel into the floor.
fn resolve_detonation_surface_normal(
    resting: bool,
    airborne: bool,
    last_surface_normal: Vec3,
) -> Vec3 {
    if resting || !airborne {
        if last_surface_normal.is_finite() && last_surface_normal.y > 0.5 {
            last_surface_normal.normalize()
        } else {
            Vec3::Y
        }
    } else if last_surface_normal.is_finite() && last_surface_normal.length_squared() > 1e-8 {
        last_surface_normal.normalize()
    } else {
        Vec3::Y
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_grenade_event(
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    grenade_entity_id: u32,
    thrower_entity_id: u32,
    grenade_id: &str,
    event_kind: u8,
    pos: DVec3,
    vel: Vec3,
    normal: Vec3,
    remaining_fuze_s: f32,
) {
    let safe_pos = if pos.is_finite() {
        pos.to_array()
    } else {
        [0.0; 3]
    };
    let safe_vel = if vel.is_finite() {
        vel.to_array()
    } else {
        [0.0; 3]
    };
    let safe_normal = if normal.is_finite() && normal.length_squared() > 1e-8 {
        normal.normalize().to_array()
    } else {
        [0.0, 1.0, 0.0]
    };
    broadcast_sector0(
        packets,
        sessions.iter().copied(),
        &ServerMessage::GrenadeEvent(GrenadeEventMsg {
            grenade_entity_id,
            thrower_entity_id,
            grenade_id: grenade_id.to_owned(),
            event_kind,
            pos: safe_pos,
            vel: safe_vel,
            normal: safe_normal,
            remaining_fuze_s: if remaining_fuze_s.is_finite() {
                remaining_fuze_s.max(0.0)
            } else {
                0.0
            },
        }),
    );
}

fn preferred_slot_for_grenade(
    slots: &Slots,
    selected: Option<&Selected>,
    custom_data: &Query<&CustomData>,
    grenade_id: &str,
) -> Option<u16> {
    if let Some(sel) = selected.filter(|s| s.0 < 9)
        && let Some(stack) = slots.get(usize::from(sel.0))
        && custom_data
            .get(stack)
            .ok()
            .and_then(stack_equipment_id_from_custom_data)
            == Some(grenade_id)
    {
        return Some(u16::from(sel.0));
    }
    if let Some(stack) = slots.get(OFFHAND_SLOT)
        && custom_data
            .get(stack)
            .ok()
            .and_then(stack_equipment_id_from_custom_data)
            == Some(grenade_id)
    {
        return Some(OFFHAND_SLOT as u16);
    }
    None
}

fn apply_throw_loft(dir: Vec3, loft_rad: f32) -> Vec3 {
    if !dir.is_finite() || !loft_rad.is_finite() {
        return Vec3::NEG_Z;
    }
    let d = dir.normalize_or_zero();
    if d.length_squared() <= 1e-8 {
        return Vec3::NEG_Z;
    }
    let horiz = d.x.hypot(d.z);
    if horiz < 0.08 || loft_rad.abs() <= 1e-6 {
        return d;
    }
    // Smoothly fade loft toward 0 when aiming steeply down (d.y < -0.35) or near vertical up.
    let down_fade = if d.y < -0.35 {
        let t = ((-0.35 - d.y) / 0.50).clamp(0.0, 1.0);
        1.0 - t * t * (3.0 - 2.0 * t)
    } else {
        1.0
    };
    let up_fade = if d.y > 0.55 {
        let t = ((d.y - 0.55) / 0.40).clamp(0.0, 1.0);
        1.0 - t * t * (3.0 - 2.0 * t)
    } else {
        1.0
    };
    let eff_loft = loft_rad * down_fade * up_fade;
    if eff_loft.abs() <= 1e-6 {
        return d;
    }
    (d + Vec3::Y * (eff_loft.tan() * horiz)).normalize_or(d)
}

fn is_occupant_enclosed(
    occ: &VehicleOccupant,
    vehicles: &Query<&Vehicle>,
    vehicle_catalog: &VehicleCatalog,
) -> bool {
    vehicles
        .get(occ.vehicle_entity)
        .ok()
        .and_then(|v| vehicle_catalog.get(&v.spec_id))
        .and_then(|vspec| vspec.seats.iter().find(|s| s.id == occ.seat_id))
        .is_none_or(|s| s.is_enclosed)
}

fn estimate_on_foot_thrower_velocity(
    current_pos: DVec3,
    prev_sim_pos: Option<DVec3>,
    current_hand_pos: DVec3,
    held_last_pos: DVec3,
    dt: f32,
) -> Vec3 {
    if !dt.is_finite() || dt <= 1e-5 {
        return Vec3::ZERO;
    }
    let inv_dt = 1.0 / dt;
    let max_step_sq = THROWER_TELEPORT_STEP_MAX_M * THROWER_TELEPORT_STEP_MAX_M;
    let delta_vel = |curr: DVec3, prev: DVec3| -> Option<Vec3> {
        if !curr.is_finite() || !prev.is_finite() {
            return None;
        }
        let d = curr - prev;
        if !d.is_finite() || d.length_squared() > max_step_sq {
            return None;
        }
        let v = d.as_vec3() * inv_dt;
        v.is_finite().then_some(v)
    };
    let raw = prev_sim_pos
        .and_then(|prev| delta_vel(current_pos, prev))
        .filter(|v| v.length_squared() > 1e-6)
        .or_else(|| delta_vel(current_hand_pos, held_last_pos))
        .unwrap_or(Vec3::ZERO);
    raw.clamp_length_max(THROWER_FOOT_SPEED_MAX_MPS)
}

fn add_thrower_momentum(base_vel: Vec3, thrower_vel: Vec3, from_vehicle: bool) -> Vec3 {
    if !base_vel.is_finite() {
        return Vec3::ZERO;
    }
    if !thrower_vel.is_finite() {
        return base_vel;
    }
    let clamped = if from_vehicle {
        thrower_vel.clamp_length_max(60.0)
    } else {
        thrower_vel.clamp_length_max(THROWER_FOOT_SPEED_MAX_MPS)
    };
    let inherited = clamped.with_y(clamped.y * THROWER_INHERIT_Y_SCALE) * THROWER_INHERIT_SCALE;
    if inherited.is_finite() {
        base_vel + inherited
    } else {
        base_vel
    }
}

#[allow(clippy::too_many_arguments)]
fn consume_one_grenade_in_tick(
    player: Entity,
    grenade_id: &'static str,
    slots: &Slots,
    selected: Option<&Selected>,
    custom_data: &Query<&CustomData>,
    counts: &Query<&Count>,
    stack_remaining: &mut HashMap<Entity, u8>,
    commands: &mut bevy_ecs::prelude::Commands,
) -> bool {
    let pref = preferred_slot_for_grenade(slots, selected, custom_data, grenade_id);
    consume_equipment_item_with_overlay(
        player,
        grenade_id,
        1,
        pref,
        slots,
        custom_data,
        counts,
        stack_remaining,
        commands,
    )
}

fn process_grenade_packets(
    mut reader: MessageReader<Sector0ClientPacket>,
    mut hands: ResMut<PlayerGrenadeHands>,
    mut active: ResMut<ActiveGrenades>,
    players: GrenadePlayerQuery<'_, '_>,
    mut ctx: GrenadePacketContext<'_, '_>,
    mut commands: bevy_ecs::prelude::Commands,
) {
    let sessions: Vec<PlayerSession> = players.iter().map(|(_, o, ..)| o.0).collect();
    let mut stack_remaining: HashMap<Entity, u8> = HashMap::new();

    for pkt in reader.read() {
        let ClientMessage::ThrowGrenade(msg) = &pkt.message else {
            continue;
        };
        handle_throw_grenade_packet(
            pkt.entity,
            msg,
            &sessions,
            &mut hands,
            &mut active,
            &players,
            &mut ctx,
            &mut stack_remaining,
            &mut commands,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_throw_grenade_packet(
    player: Entity,
    msg: &ThrowGrenadeMsg,
    sessions: &[PlayerSession],
    hands: &mut PlayerGrenadeHands,
    active: &mut ActiveGrenades,
    players: &GrenadePlayerQuery<'_, '_>,
    ctx: &mut GrenadePacketContext<'_, '_>,
    stack_remaining: &mut HashMap<Entity, u8>,
    commands: &mut bevy_ecs::prelude::Commands,
) {
    let Some(canonical) = canonical_grenade_id(&msg.grenade_id) else {
        return;
    };
    let Some(spec) = ctx
        .ordnance
        .get(canonical)
        .filter(|s| s.kind == OrdnanceKind::FragGrenade)
    else {
        return;
    };
    let Ok((_, owner, tf, kin, occ, med, slots, selected, stance_opt)) = players.get(player) else {
        return;
    };
    if med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
        return;
    }
    if let Some(occ) = occ
        && is_occupant_enclosed(occ, &ctx.vehicles, &ctx.vehicle_catalog)
    {
        return;
    }
    let Some(slots) = slots else {
        return;
    };

    let requested_eye = DVec3::from_array(msg.eye_pos);
    let throw_raw = Vec3::from_array(msg.throw_dir);
    if !requested_eye.is_finite() || !throw_raw.is_finite() {
        return;
    }
    let server_eye = player_eye_pos_for_stance(tf, stance_opt);
    let near_server_eye = requested_eye.distance(server_eye) <= GRENADE_EYE_TOLERANCE_M;
    let veh_anchor = occ
        .and_then(|o| ctx.vehicles.get(o.vehicle_entity).ok())
        .filter(|v| requested_eye.distance(v.chassis.pos) <= 4.5)
        .map(|v| v.chassis.pos + DVec3::new(0.0, 1.5, 0.0));
    if !near_server_eye && veh_anchor.is_none() {
        return;
    }
    let anchor_eye = if near_server_eye {
        server_eye
    } else {
        veh_anchor.unwrap_or(server_eye)
    };
    let dim_view = ctx
        .dimensions
        .iter()
        .next()
        .and_then(|dim| ctx.world_view.get(dim));
    let tick_broken_ref = ctx.tick_broken.as_deref().map(|tb| &tb.0);
    let eye = if let (Some(dv), Some(blocks_ref)) = (dim_view.as_ref(), ctx.blocks.as_deref()) {
        clamp_throw_eye_pos(anchor_eye, requested_eye, |origin, dir, max_dist| {
            raycast_voxels(dv, blocks_ref, tick_broken_ref, origin, dir, max_dist)
        })
    } else {
        requested_eye
    };

    let net_id = player_network_id(owner.0) as u32;
    let full_fuze = grenade_fuze_s(spec);

    match msg.action {
        GRENADE_ACTION_START_PIN_PULL => {
            if hands.0.contains_key(&player) {
                return;
            }
            let available = player_count_item_with_overlay(
                slots,
                &ctx.custom_data,
                &ctx.counts,
                canonical,
                stack_remaining,
            );
            if available == 0 {
                return;
            }
            let look = throw_raw.normalize_or(Vec3::NEG_Z);
            // Record active hotbar slot when player holds this grenade directly so slot-switch cancels PinPulled.
            let held_slot = selected.and_then(|sel| {
                let idx = usize::from(sel.0);
                let stack = slots.get(idx)?;
                let cd = ctx.custom_data.get(stack).ok()?;
                let id = stack_equipment_id_from_custom_data(cd)?;
                (id == canonical).then_some(sel.0)
            });
            hands.0.insert(
                player,
                HeldGrenadeState {
                    grenade_id: canonical.to_owned(),
                    thrower_net_id: net_id,
                    team_id: TEAM_FRIENDLY,
                    held_slot,
                    last_pos: player_hand_drop_pos(tf),
                    last_look_dir: look,
                    phase: HandGrenadePhase::PinPulled,
                },
            );
            emit_grenade_event(
                &mut ctx.packets,
                sessions,
                0,
                net_id,
                canonical,
                GRENADE_EVENT_PIN_PULLED,
                eye,
                Vec3::ZERO,
                Vec3::Y,
                full_fuze,
            );
        }
        GRENADE_ACTION_CANCEL_PIN => {
            let Some(held) = hands.0.get(&player) else {
                return;
            };
            if held.grenade_id != canonical || held.phase != HandGrenadePhase::PinPulled {
                return;
            }
            hands.0.remove(&player);
            emit_grenade_event(
                &mut ctx.packets,
                sessions,
                0,
                net_id,
                canonical,
                GRENADE_EVENT_PIN_CANCELLED,
                eye,
                Vec3::ZERO,
                Vec3::Y,
                full_fuze,
            );
        }
        GRENADE_ACTION_START_COOK => {
            let is_pin_pulled = hands.0.get(&player).is_some_and(|h| {
                h.grenade_id == canonical && h.phase == HandGrenadePhase::PinPulled
            });
            if !is_pin_pulled {
                return;
            }
            if !consume_one_grenade_in_tick(
                player,
                canonical,
                slots,
                selected,
                &ctx.custom_data,
                &ctx.counts,
                stack_remaining,
                commands,
            ) {
                hands.0.remove(&player);
                return;
            }
            if let Some(held) = hands.0.get_mut(&player) {
                held.last_pos = player_hand_drop_pos(tf);
                held.phase = HandGrenadePhase::Cooking {
                    remaining_fuze_s: full_fuze,
                };
            }
            emit_grenade_event(
                &mut ctx.packets,
                sessions,
                0,
                net_id,
                canonical,
                GRENADE_EVENT_SPOON_POPPED,
                eye,
                Vec3::ZERO,
                Vec3::Y,
                full_fuze,
            );
        }
        GRENADE_ACTION_THROW_HIGH | GRENADE_ACTION_THROW_UNDERHAND => {
            if throw_raw.length_squared() <= 1e-8 {
                return;
            }
            let Some(held) = hands.0.get(&player).cloned() else {
                return;
            };
            if held.grenade_id != canonical {
                return;
            }
            let remaining_fuze_s = match held.phase {
                HandGrenadePhase::PinPulled => {
                    if !consume_one_grenade_in_tick(
                        player,
                        canonical,
                        slots,
                        selected,
                        &ctx.custom_data,
                        &ctx.counts,
                        stack_remaining,
                        commands,
                    ) {
                        hands.0.remove(&player);
                        return;
                    }
                    emit_grenade_event(
                        &mut ctx.packets,
                        sessions,
                        0,
                        net_id,
                        canonical,
                        GRENADE_EVENT_SPOON_POPPED,
                        eye,
                        Vec3::ZERO,
                        Vec3::Y,
                        full_fuze,
                    );
                    full_fuze
                }
                HandGrenadePhase::Cooking { remaining_fuze_s } => remaining_fuze_s.max(0.0),
            };
            hands.0.remove(&player);

            let raw_dir = throw_raw.normalize();
            let (dir, speed) = if msg.action == GRENADE_ACTION_THROW_HIGH {
                let s = if spec.throw_speed_high_mps.is_finite() && spec.throw_speed_high_mps > 0.0
                {
                    spec.throw_speed_high_mps
                } else {
                    DEFAULT_HIGH_THROW_MPS
                };
                (apply_throw_loft(raw_dir, GRENADE_HIGH_THROW_LOFT_RAD), s)
            } else {
                let s = if spec.throw_speed_underhand_mps.is_finite()
                    && spec.throw_speed_underhand_mps > 0.0
                {
                    spec.throw_speed_underhand_mps
                } else {
                    DEFAULT_UNDERHAND_THROW_MPS
                };
                (
                    apply_throw_loft(raw_dir, GRENADE_UNDERHAND_THROW_LOFT_RAD),
                    s,
                )
            };
            let (thrower_vel, from_vehicle) = match occ
                .and_then(|o| ctx.vehicles.get(o.vehicle_entity).ok())
            {
                Some(v) => (v.chassis.vel.as_vec3(), true),
                None => (
                    estimate_on_foot_thrower_velocity(
                        DVec3::from_array(tf.translation.to_array()),
                        kin.and_then(|k| k.prev_sim_pos)
                            .map(|p| DVec3::from_array(p.to_array())),
                        player_hand_drop_pos(tf),
                        held.last_pos,
                        FIXED_TICK_DT_S,
                    ),
                    false,
                ),
            };
            let vel = add_thrower_momentum(dir * speed, thrower_vel, from_vehicle);
            let spawn_dir = vel.normalize_or(dir);
            let grenade_id_num = ctx.next_ids.alloc_projectile();
            active.0.push(ActiveGrenade {
                id: grenade_id_num,
                thrower_entity: Some(player),
                thrower_net_id: net_id,
                team_id: TEAM_FRIENDLY,
                grenade_id: canonical.to_owned(),
                is_smoke: spec.is_smoke,
                pos: eye,
                vel,
                remaining_fuze_s,
                last_surface_normal: Vec3::Y,
                resting: false,
                in_water: false,
                bounce_count: 0,
            });
            emit_grenade_event(
                &mut ctx.packets,
                sessions,
                grenade_id_num,
                net_id,
                canonical,
                GRENADE_EVENT_SPAWN_THROWN,
                eye,
                vel,
                spawn_dir,
                remaining_fuze_s,
            );
        }
        _ => {}
    }
}

#[derive(SystemParam)]
struct GrenadeSimContext<'w, 's> {
    dimension: Single<'w, 's, Entity, With<Dimension>>,
    world_view: WorldView<'w, 's>,
    blocks: Option<Res<'w, Blocks>>,
    tick_broken: ResMut<'w, TickBrokenBlocks>,
    restore_journal: Option<ResMut<'w, SectorRestoreJournalRes>>,
    block_sets: MessageWriter<'w, BlockSetRequest>,
    ordnance: Res<'w, OrdnanceCatalog>,
    vehicle_catalog: Res<'w, VehicleCatalog>,
    vehicles: Query<'w, 's, &'static Vehicle>,
    next_ids: ResMut<'w, NextIds>,
    explosions: MessageWriter<'w, ExplosionRequest>,
    fragment_bursts: ResMut<'w, PendingFragmentBursts>,
    packets: MessageWriter<'w, OutboundPlayerPacket>,
}

#[allow(clippy::too_many_arguments)]
fn spawn_dropped_cooked_grenade(
    active: &mut ActiveGrenades,
    next_ids: &mut NextIds,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    thrower_entity: Option<Entity>,
    held: &HeldGrenadeState,
    drop_pos: DVec3,
    remaining_fuze_s: f32,
) {
    let grenade_id_num = next_ids.alloc_projectile();
    let drop_vel = Vec3::new(0.0, 0.2, 0.0);
    active.0.push(ActiveGrenade {
        id: grenade_id_num,
        thrower_entity,
        thrower_net_id: held.thrower_net_id,
        team_id: held.team_id,
        grenade_id: held.grenade_id.clone(),
        is_smoke: is_smoke_grenade_id(&held.grenade_id),
        pos: drop_pos,
        vel: drop_vel,
        remaining_fuze_s: remaining_fuze_s.max(0.0),
        last_surface_normal: Vec3::Y,
        resting: false,
        in_water: false,
        bounce_count: 0,
    });
    emit_grenade_event(
        packets,
        sessions,
        grenade_id_num,
        held.thrower_net_id,
        &held.grenade_id,
        GRENADE_EVENT_SPAWN_THROWN,
        drop_pos,
        drop_vel,
        Vec3::Y,
        remaining_fuze_s.max(0.0),
    );
}

/// Spawns a live frag or smoke grenade thrown by an NPC, tagging `thrower_net_id` with bit 31
/// (`0x8000_0000 | npc_id`) so client audio/FX never confuse an NPC throw with the local player.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_npc_grenade(
    active: &mut ActiveGrenades,
    ordnance: Option<&OrdnanceCatalog>,
    next_ids: &mut NextIds,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    thrower_entity: Option<Entity>,
    npc_id: u32,
    team_id: u8,
    grenade_id: &str,
    is_smoke: bool,
    origin: DVec3,
    vel: DVec3,
) -> Option<u32> {
    if !origin.is_finite() || !vel.is_finite() || vel.length_squared() <= 1e-6 {
        return None;
    }
    let canonical_id = normalize_npc_grenade_id(grenade_id, is_smoke);
    let spec = ordnance.and_then(|cat| cat.get(&canonical_id));
    let effective_is_smoke =
        is_smoke || spec.is_some_and(|s| s.is_smoke) || is_smoke_grenade_id(&canonical_id);
    let remaining_fuze_s = if effective_is_smoke {
        spec.map_or(SMOKE_GRENADE_FUZE_S, grenade_fuze_s)
    } else {
        spec.map_or(3.8, grenade_fuze_s)
    };
    let thrower_net_id = crate::npc_plugin::utility_actions::tagged_npc_net_id(npc_id);
    let grenade_entity_id = next_ids.alloc_projectile();
    let vel_f32 = vel.as_vec3();
    let dir = vel_f32.normalize_or(Vec3::Y);

    active.0.push(ActiveGrenade {
        id: grenade_entity_id,
        thrower_entity,
        thrower_net_id,
        team_id,
        grenade_id: canonical_id.clone(),
        is_smoke: effective_is_smoke,
        pos: origin,
        vel: vel_f32,
        remaining_fuze_s,
        last_surface_normal: Vec3::Y,
        resting: false,
        in_water: false,
        bounce_count: 0,
    });
    emit_grenade_event(
        packets,
        sessions,
        grenade_entity_id,
        thrower_net_id,
        &canonical_id,
        GRENADE_EVENT_SPAWN_THROWN,
        origin,
        vel_f32,
        dir,
        remaining_fuze_s,
    );
    Some(grenade_entity_id)
}

fn build_smoke_grenade_cloud(
    next_ids: &mut NextIds,
    pos: DVec3,
) -> Option<(SmokeCloudEntry, SmokeCloudMsg)> {
    if !pos.is_finite() {
        return None;
    }
    let cloud_id = next_ids.alloc_smoke();
    let velocity = Vec3::new(0.0, 0.35, 0.0);
    let msg = SmokeCloudMsg {
        cloud_id,
        vehicle_id: 0,
        center: pos.to_array(),
        velocity: velocity.to_array(),
        radius_m: SMOKE_GRENADE_CLOUD_RADIUS_M,
        duration_s: SMOKE_GRENADE_CLOUD_DURATION_S,
        blocks_thermal: SMOKE_GRENADE_BLOCKS_THERMAL,
    };
    let entry = SmokeCloudEntry {
        cloud_id,
        vehicle_id: 0,
        center: pos,
        velocity,
        radius_m: msg.radius_m,
        remaining_s: msg.duration_s,
        blocks_thermal: msg.blocks_thermal,
    };
    Some((entry, msg))
}

#[allow(clippy::too_many_arguments)]
fn trigger_smoke_grenade(
    id: u32,
    thrower_net_id: u32,
    grenade_id: &str,
    pos: DVec3,
    surface_normal: Vec3,
    sessions: &[PlayerSession],
    next_ids: &mut NextIds,
    smoke_clouds: Option<&mut SmokeClouds>,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let norm = if surface_normal.is_finite() && surface_normal.length_squared() > 1e-8 {
        surface_normal.normalize()
    } else {
        Vec3::Y
    };
    // Smoke grenades emit DESPAWN (5), NEVER DETONATE (4), so clients do not render a fiery blast.
    emit_grenade_event(
        packets,
        sessions,
        id,
        thrower_net_id,
        grenade_id,
        GRENADE_EVENT_DESPAWN,
        pos,
        Vec3::ZERO,
        norm,
        0.0,
    );
    let Some((entry, msg)) = build_smoke_grenade_cloud(next_ids, pos) else {
        return;
    };
    if let Some(clouds) = smoke_clouds {
        clouds.0.push(entry);
    }
    broadcast_sector0(
        packets,
        sessions.iter().copied(),
        &ServerMessage::SmokeCloud(msg),
    );
}

#[allow(clippy::too_many_arguments)]
fn detonate_grenade(
    id: u32,
    thrower_entity: Option<Entity>,
    thrower_net_id: u32,
    team_id: u8,
    grenade_id: &str,
    pos: DVec3,
    vel: Vec3,
    surface_normal: Vec3,
    airborne: bool,
    spec: &OrdnanceSpec,
    sessions: &[PlayerSession],
    explosions: &mut MessageWriter<ExplosionRequest>,
    fragment_bursts: &mut PendingFragmentBursts,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let norm = resolve_detonation_surface_normal(!airborne, airborne, surface_normal);
    emit_grenade_event(
        packets,
        sessions,
        id,
        thrower_net_id,
        grenade_id,
        GRENADE_EVENT_DETONATE,
        pos,
        vel,
        norm,
        0.0,
    );
    let tnt_eq_kg = (spec.explosive_mass_kg * spec.blast_energy_frac).max(0.005);
    let seed = u64::from(id)
        ^ pos.x.to_bits().wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ pos.z.to_bits().rotate_left(17);
    explosions.write(ExplosionRequest {
        center: pos,
        in_dir: Vec3::NEG_Y,
        seed,
        blast_power: spec.blast_power,
        blast_radius_m: spec.blast_radius_m,
        max_crater_depth: i32::from(spec.max_crater_depth),
        exclude_player: None,
        tnt_eq_kg_override: Some(tnt_eq_kg),
        blast_source_kind: BLAST_SOURCE_GRENADE_BLAST,
        overpressure_plate_max_mm: 0.0,
        overpressure_reach_m: 0.0,
        spawn_fuel_fire_count: 0,
        max_crater_depth_override: Some(i32::from(spec.max_crater_depth)),
        smoke_tnt_kg: None,
    });
    if let Some(profile) = spec.fragments.clone() {
        fragment_bursts.0.push(CustomFragmentBurst {
            origin: pos,
            normal: norm,
            spherical: airborne,
            profile,
            owner_entity: thrower_entity,
            team_id,
        });
    }
}

fn send_existing_grenades_to_joined_players(
    joined: Query<&Owner, (With<Player>, bevy_ecs::prelude::Added<Player>)>,
    active: Res<ActiveGrenades>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    if active.0.is_empty() {
        return;
    }
    for &Owner(session) in &joined {
        for g in &active.0 {
            send_sector0_to_player(
                &mut packets,
                session,
                &ServerMessage::GrenadeEvent(GrenadeEventMsg {
                    grenade_entity_id: g.id,
                    thrower_entity_id: g.thrower_net_id,
                    grenade_id: g.grenade_id.clone(),
                    event_kind: GRENADE_EVENT_SPAWN_THROWN,
                    pos: g.pos.to_array(),
                    vel: g.vel.to_array(),
                    normal: g.last_surface_normal.normalize_or(Vec3::Y).to_array(),
                    remaining_fuze_s: g.remaining_fuze_s.max(0.0),
                }),
            );
        }
    }
}

type StepGrenadePlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        &'static Transform,
        Option<&'static PlayerMedical>,
        Option<&'static VehicleOccupant>,
        Option<&'static Slots>,
        Option<&'static Selected>,
    ),
    With<Player>,
>;

fn step_grenades(
    mut hands: ResMut<PlayerGrenadeHands>,
    mut active: ResMut<ActiveGrenades>,
    players: StepGrenadePlayerQuery<'_, '_>,
    custom_data: Query<&CustomData>,
    mut sim: GrenadeSimContext<'_, '_>,
    mut smoke_clouds: Option<ResMut<SmokeClouds>>,
    mut acoustic_bus: Option<ResMut<AiAcousticBus>>,
) {
    let dt = FIXED_TICK_DT_S;
    let sessions: Vec<PlayerSession> = players.iter().map(|(_, o, ..)| o.0).collect();
    let view = sim.world_view.get(*sim.dimension);

    // 1) Advance cooking timers and handle disconnects, slot switches, vehicle entry, or overcook.
    let hand_keys: Vec<Entity> = hands.0.keys().copied().collect();
    for p_ent in hand_keys {
        let Some(mut held) = hands.0.remove(&p_ent) else {
            continue;
        };
        let player_info = players.get(p_ent).ok();
        let (alive, in_vehicle, slot_still_valid, live_pos) = match player_info {
            Some((_, owner, tf, med, occ, slots, selected)) => {
                held.thrower_net_id = player_network_id(owner.0) as u32;
                let pos = player_hand_drop_pos(tf);
                held.last_pos = pos;
                let is_alive = med.is_none_or(|m| m.0.life_state == LifeState::Alive);
                let slot_ok = held.held_slot.is_none_or(|req_slot| {
                    selected.is_some_and(|sel| sel.0 == req_slot)
                        && slots
                            .and_then(|s| s.get(usize::from(req_slot)))
                            .and_then(|st| custom_data.get(st).ok())
                            .and_then(stack_equipment_id_from_custom_data)
                            == Some(held.grenade_id.as_str())
                });
                let in_enclosed = occ
                    .is_some_and(|o| is_occupant_enclosed(o, &sim.vehicles, &sim.vehicle_catalog));
                (is_alive, in_enclosed, slot_ok, pos)
            }
            None => (false, false, false, held.last_pos),
        };

        match held.phase {
            HandGrenadePhase::PinPulled => {
                if alive && !in_vehicle && slot_still_valid {
                    hands.0.insert(p_ent, held);
                } else {
                    emit_grenade_event(
                        &mut sim.packets,
                        &sessions,
                        0,
                        held.thrower_net_id,
                        &held.grenade_id,
                        GRENADE_EVENT_PIN_CANCELLED,
                        live_pos,
                        Vec3::ZERO,
                        Vec3::Y,
                        0.0,
                    );
                }
            }
            HandGrenadePhase::Cooking { remaining_fuze_s } => {
                if !alive || in_vehicle {
                    spawn_dropped_cooked_grenade(
                        &mut active,
                        &mut sim.next_ids,
                        &mut sim.packets,
                        &sessions,
                        player_info.map(|(e, ..)| e),
                        &held,
                        live_pos,
                        remaining_fuze_s,
                    );
                    continue;
                }
                let next_fuze = remaining_fuze_s - dt;
                if next_fuze <= FUZE_DETONATE_EPS_S {
                    let spec = sim.ordnance.get(&held.grenade_id);
                    if spec.is_some_and(|s| s.is_smoke) || is_smoke_grenade_id(&held.grenade_id) {
                        let gid = sim.next_ids.alloc_projectile();
                        trigger_smoke_grenade(
                            gid,
                            held.thrower_net_id,
                            &held.grenade_id,
                            live_pos,
                            Vec3::Y,
                            &sessions,
                            &mut sim.next_ids,
                            smoke_clouds.as_deref_mut(),
                            &mut sim.packets,
                        );
                    } else if let Some(spec) = spec {
                        let gid = sim.next_ids.alloc_projectile();
                        let airborne = is_pos_airborne(
                            live_pos,
                            false,
                            view.as_ref(),
                            sim.blocks.as_deref(),
                            &sim.tick_broken.0,
                        );
                        detonate_grenade(
                            gid,
                            Some(p_ent),
                            held.thrower_net_id,
                            held.team_id,
                            &held.grenade_id,
                            live_pos,
                            Vec3::ZERO,
                            Vec3::Y,
                            airborne,
                            spec,
                            &sessions,
                            &mut sim.explosions,
                            &mut sim.fragment_bursts,
                            &mut sim.packets,
                        );
                    }
                } else {
                    held.phase = HandGrenadePhase::Cooking {
                        remaining_fuze_s: next_fuze,
                    };
                    hands.0.insert(p_ent, held);
                }
            }
        }
    }

    if active.0.is_empty() {
        return;
    }

    // 2) Pre-compute vehicle bone transforms once for this tick if any active grenades exist.
    let cached_vehicles: Vec<(
        &VehicleSpec,
        &GeoModel,
        sector0_ballistics::BoneWorldTransforms,
        DVec3,
    )> = sim
        .vehicles
        .iter()
        .filter_map(|v| {
            let spec = sim.vehicle_catalog.get(&v.spec_id)?;
            let geo = sim.vehicle_catalog.geo(&v.spec_id)?;
            let bones = compute_vehicle_bones(geo, spec, v);
            Some((spec, geo, bones, v.chassis.pos))
        })
        .collect();

    // 3) Integrate active grenades, resolve block/vehicle bounces, and detonate on fuze expiry.
    let mut idx = 0;
    while idx < active.0.len() {
        let drag_coeff = sim
            .ordnance
            .get(&active.0[idx].grenade_id)
            .map_or(0.0048, |s| s.drag_coeff.max(0.0));

        let mut shattered_glass: Vec<[i32; 3]> = Vec::new();
        step_active_grenade_kinematics(
            &mut active.0[idx],
            dt,
            drag_coeff,
            view.as_ref(),
            sim.blocks.as_deref(),
            &mut sim.tick_broken.0,
            &mut shattered_glass,
            &cached_vehicles,
            &sessions,
            &mut sim.packets,
            acoustic_bus.as_deref_mut(),
        );
        let g_team = active.0[idx].team_id;
        let g_thrower = active.0[idx].thrower_entity;
        for gpos in shattered_glass {
            if let (Some(dv), Some(j)) = (view.as_ref(), sim.restore_journal.as_deref_mut())
                && let Ok(old_state) = dv.block(BlockPos::new(gpos[0], gpos[1], gpos[2]))
            {
                j.0.record_block(gpos, u32::from(old_state.number()));
            }
            sim.block_sets.write(BlockSetRequest {
                dimension: *sim.dimension,
                pos: BlockPos::new(gpos[0], gpos[1], gpos[2]),
                new_state: BlockStateId::AIR,
                flags: BlockUpdateFlags::CLIENTS,
                recursion_left: 0,
            });
            if let Some(bus) = acoustic_bus.as_deref_mut() {
                bus.push_sound(AiSoundEvent {
                    pos: DVec3::new(
                        f64::from(gpos[0]) + 0.5,
                        f64::from(gpos[1]) + 0.5,
                        f64::from(gpos[2]) + 0.5,
                    ),
                    kind: AiSoundKind::GlassBreak,
                    source_team_id: Some(g_team),
                    source_entity: g_thrower,
                    base_range_m: GRENADE_GLASS_BREAK_ACOUSTIC_RANGE_M,
                });
            }
        }

        active.0[idx].remaining_fuze_s -= dt;
        if active.0[idx].remaining_fuze_s <= FUZE_DETONATE_EPS_S {
            let g = active.0.swap_remove(idx);
            let spec = sim.ordnance.get(&g.grenade_id);
            if g.is_smoke || spec.is_some_and(|s| s.is_smoke) {
                trigger_smoke_grenade(
                    g.id,
                    g.thrower_net_id,
                    &g.grenade_id,
                    g.pos,
                    g.last_surface_normal,
                    &sessions,
                    &mut sim.next_ids,
                    smoke_clouds.as_deref_mut(),
                    &mut sim.packets,
                );
            } else if let Some(spec) = spec {
                let airborne = is_pos_airborne(
                    g.pos,
                    g.resting,
                    view.as_ref(),
                    sim.blocks.as_deref(),
                    &sim.tick_broken.0,
                );
                let det_normal =
                    resolve_detonation_surface_normal(g.resting, airborne, g.last_surface_normal);
                detonate_grenade(
                    g.id,
                    g.thrower_entity,
                    g.thrower_net_id,
                    g.team_id,
                    &g.grenade_id,
                    g.pos,
                    g.vel,
                    det_normal,
                    airborne,
                    spec,
                    &sessions,
                    &mut sim.explosions,
                    &mut sim.fragment_bursts,
                    &mut sim.packets,
                );
            }
        } else {
            idx += 1;
        }
    }
}

fn drop_cooked_grenades_on_incapacitation(
    mut hands: ResMut<PlayerGrenadeHands>,
    mut active: ResMut<ActiveGrenades>,
    players: Query<(Entity, &Owner, &Transform, Option<&PlayerMedical>), With<Player>>,
    mut next_ids: ResMut<NextIds>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    if hands.0.is_empty() {
        return;
    }
    let sessions: Vec<PlayerSession> = players.iter().map(|(_, o, _, _)| o.0).collect();
    let keys: Vec<Entity> = hands.0.keys().copied().collect();
    for p_ent in keys {
        let Some(held) = hands.0.get(&p_ent) else {
            continue;
        };
        let (incapacitated, drop_pos) = match players.get(p_ent) {
            Ok((_, _, tf, med)) => {
                let down_or_dead = med.is_some_and(|m| m.0.life_state != LifeState::Alive);
                (down_or_dead, player_hand_drop_pos(tf))
            }
            Err(_) => (true, held.last_pos),
        };
        if !incapacitated {
            continue;
        }
        let Some(held) = hands.0.remove(&p_ent) else {
            continue;
        };
        match held.phase {
            HandGrenadePhase::Cooking { remaining_fuze_s } => {
                spawn_dropped_cooked_grenade(
                    &mut active,
                    &mut next_ids,
                    &mut packets,
                    &sessions,
                    players.get(p_ent).ok().map(|(e, _, _, _)| e),
                    &held,
                    drop_pos,
                    remaining_fuze_s,
                );
            }
            HandGrenadePhase::PinPulled => {
                emit_grenade_event(
                    &mut packets,
                    &sessions,
                    0,
                    held.thrower_net_id,
                    &held.grenade_id,
                    GRENADE_EVENT_PIN_CANCELLED,
                    drop_pos,
                    Vec3::ZERO,
                    Vec3::Y,
                    0.0,
                );
            }
        }
    }
}

fn is_pos_airborne(
    pos: DVec3,
    resting: bool,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &std::collections::HashSet<[i32; 3]>,
) -> bool {
    if resting {
        return false;
    }
    let Some((dim_view, blocks_ref)) = view.zip(blocks) else {
        return true;
    };
    raycast_voxels(
        dim_view,
        blocks_ref,
        Some(tick_broken),
        pos,
        DVec3::NEG_Y,
        0.35,
    )
    .is_none()
}

#[derive(Clone, Copy, Debug)]
struct GrenadeSurfaceMaterial {
    floor_restitution: f32,
    wall_restitution: f32,
    floor_friction: f32,
    wall_friction: f32,
    roll_drag: f32,
}

impl GrenadeSurfaceMaterial {
    const HARD: Self = Self {
        floor_restitution: GRENADE_RESTITUTION,
        wall_restitution: GRENADE_WALL_RESTITUTION_HARD,
        floor_friction: GRENADE_FRICTION_HARD,
        wall_friction: GRENADE_WALL_FRICTION_HARD,
        roll_drag: GRENADE_ROLL_DRAG_HARD,
    };

    const MEDIUM: Self = Self {
        floor_restitution: GRENADE_RESTITUTION_MEDIUM,
        wall_restitution: GRENADE_WALL_RESTITUTION_MEDIUM,
        floor_friction: GRENADE_FRICTION_MEDIUM,
        wall_friction: GRENADE_WALL_FRICTION_MEDIUM,
        roll_drag: GRENADE_ROLL_DRAG_MEDIUM,
    };

    const SOFT: Self = Self {
        floor_restitution: GRENADE_RESTITUTION_SOFT,
        wall_restitution: GRENADE_WALL_RESTITUTION_SOFT,
        floor_friction: GRENADE_FRICTION_SOFT,
        wall_friction: GRENADE_WALL_FRICTION_SOFT,
        roll_drag: GRENADE_ROLL_DRAG_SOFT,
    };

    fn restitution_for(self, is_wall: bool) -> f32 {
        if is_wall {
            self.wall_restitution
        } else {
            self.floor_restitution
        }
    }

    fn friction_for(self, is_wall: bool) -> f32 {
        if is_wall {
            self.wall_friction
        } else {
            self.floor_friction
        }
    }
}

fn block_surface_material(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    voxel: [i32; 3],
) -> GrenadeSurfaceMaterial {
    let Ok(state) = view.block(BlockPos::new(voxel[0], voxel[1], voxel[2])) else {
        return GrenadeSurfaceMaterial::HARD;
    };
    let Some(owner) = blocks.0.owner(state) else {
        return GrenadeSurfaceMaterial::HARD;
    };
    let name = owner.identifier.path();
    if matches!(
        name,
        "dirt"
            | "grass_block"
            | "coarse_dirt"
            | "podzol"
            | "rooted_dirt"
            | "mud"
            | "mycelium"
            | "sand"
            | "red_sand"
            | "snow"
            | "snow_block"
            | "moss_block"
            | "farmland"
            | "hay_block"
    ) || name.contains("leaves")
        || name.contains("wool")
        || name.contains("carpet")
    {
        GrenadeSurfaceMaterial::SOFT
    } else if matches!(name, "gravel" | "clay" | "soul_sand" | "soul_soil")
        || name.contains("planks")
        || name.contains("log")
        || name.contains("wood")
        || name.contains("oak")
        || name.contains("spruce")
        || name.contains("birch")
        || name.contains("jungle")
        || name.contains("acacia")
        || name.contains("cherry")
        || name.contains("mangrove")
        || name.contains("bamboo")
    {
        GrenadeSurfaceMaterial::MEDIUM
    } else {
        GrenadeSurfaceMaterial::HARD
    }
}

/// Computes realistic heavy cast-iron grenade rebound velocity with distinct wall/floor
/// restitution & friction, successive-impact energy loss, and subtle irregular-body tumble.
pub(crate) fn compute_grenade_bounce_velocity(
    vel: Vec3,
    normal: Vec3,
    restitution: f32,
    friction: f32,
    bounce_count: u8,
    grenade_id: u32,
) -> Vec3 {
    if !vel.is_finite() {
        return Vec3::ZERO;
    }
    if !normal.is_finite() || normal.length_squared() <= 1e-8 {
        return vel;
    }
    let v_n = vel.dot(normal);
    if v_n >= 0.0 {
        return vel;
    }
    let impact_vn = -v_n;
    let v_t = vel - normal * v_n;
    let is_wall = normal.y.abs() < 0.5;
    let steep_ratio = (impact_vn / vel.length().max(0.1)).clamp(0.0, 1.0);

    // Walls preserve crisper ricochets (softer repeat_decay >= 0.65 and lower tangential scrub),
    // while floor impacts shed vertical bounce energy faster across successive hops.
    let (eff_restitution, eff_friction) = if is_wall {
        let repeat_decay = (1.0 - 0.09 * f32::from(bounce_count.min(4))).clamp(0.65, 1.0);
        let low_speed_damp = (impact_vn / 1.8).clamp(0.50, 1.0);
        let eff_r = (restitution * repeat_decay * low_speed_damp).clamp(0.06, 0.60);
        let eff_f = (friction + 0.06 * steep_ratio).clamp(0.06, 0.65);
        (eff_r, eff_f)
    } else {
        let repeat_decay = (1.0 - 0.18 * f32::from(bounce_count.min(4))).clamp(0.32, 1.0);
        let low_speed_damp = (impact_vn / 2.2).clamp(0.35, 1.0);
        let eff_r = (restitution * repeat_decay * low_speed_damp).clamp(0.04, 0.42);
        let eff_f = (friction + 0.12 * steep_ratio).clamp(0.12, 0.85);
        (eff_r, eff_f)
    };
    let mut out = v_t * (1.0 - eff_friction) - normal * (eff_restitution * v_n);

    // Subtle deterministic irregular-casing lateral tumble scatter on bounces (never robotic billiard reflection).
    let h = grenade_id
        .wrapping_mul(0x9E37_79B9)
        .wrapping_add(u32::from(bounce_count).wrapping_mul(0x85EB_CA6B));
    let jitter_a = (((h & 0xFF) as f32) / 127.5) - 1.0;
    let jitter_b = ((((h >> 8) & 0xFF) as f32) / 127.5) - 1.0;
    let ref_axis = if normal.y.abs() > 0.9 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let t1 = normal.cross(ref_axis).normalize_or_zero();
    let t2 = normal.cross(t1).normalize_or_zero();
    let scatter_mag = (impact_vn * 0.055).min(0.45);
    out += (t1 * jitter_a + t2 * jitter_b) * scatter_mag;
    if out.is_finite() { out } else { Vec3::ZERO }
}

struct BounceSurfaceHit {
    dist: f64,
    normal: Vec3,
    material: GrenadeSurfaceMaterial,
    voxel: Option<[i32; 3]>,
}

fn ray_aabb_hit_with_normal(
    origin: DVec3,
    dir: DVec3,
    bmin: DVec3,
    bmax: DVec3,
    max_dist: f64,
) -> Option<(f64, Vec3)> {
    if !origin.is_finite() || !dir.is_finite() || !max_dist.is_finite() || max_dist < 0.0 {
        return None;
    }
    let mut tmin = 0.0_f64;
    let mut tmax = max_dist;
    let mut hit_normal: Option<Vec3> = None;
    for axis in 0..3 {
        let o = origin[axis];
        let d = dir[axis];
        let lo = bmin[axis];
        let hi = bmax[axis];
        if d.abs() < 1e-12 {
            if o < lo || o > hi {
                return None;
            }
            continue;
        }
        let inv = 1.0 / d;
        let mut t1 = (lo - o) * inv;
        let mut t2 = (hi - o) * inv;
        let mut n = Vec3::ZERO;
        if t1 > t2 {
            std::mem::swap(&mut t1, &mut t2);
            n[axis] = 1.0;
        } else {
            n[axis] = -1.0;
        }
        if t1 > tmin {
            tmin = t1;
            hit_normal = Some(n);
        }
        tmax = tmax.min(t2);
        if tmin > tmax {
            return None;
        }
    }
    let normal = hit_normal.unwrap_or_else(|| {
        // Origin starts inside or on the boundary of an expanded AABB (e.g. concave corner):
        // return the signed axis normal with the smallest exit distance, never hardcoded Vec3::Y.
        let mut best_dist = f64::INFINITY;
        let mut best_dot = f64::INFINITY;
        let mut best_normal = Vec3::X;
        for axis in 0..3 {
            let candidates = [
                ((origin[axis] - bmin[axis]).max(0.0), -1.0_f32),
                ((bmax[axis] - origin[axis]).max(0.0), 1.0_f32),
            ];
            for (exit_dist, sign) in candidates {
                let mut n = Vec3::ZERO;
                n[axis] = sign;
                let dot = f64::from(sign) * dir[axis];
                if exit_dist + 1e-9 < best_dist
                    || ((exit_dist - best_dist).abs() <= 1e-9 && dot < best_dot)
                {
                    best_dist = exit_dist;
                    best_dot = dot;
                    best_normal = n;
                }
            }
        }
        best_normal
    });
    Some((tmin, normal))
}

fn is_water_voxel(dv: &DimensionView<'_>, blocks: &Blocks, pos: DVec3) -> bool {
    let bp = BlockPos::new(
        pos.x.floor() as i32,
        pos.y.floor() as i32,
        pos.z.floor() as i32,
    );
    let Ok(sid) = dv.block(bp) else {
        return false;
    };
    let Some(owner) = blocks.0.owner(sid) else {
        return false;
    };
    let name = owner.identifier.as_str();
    name.contains("water") || name.contains("bubble_column")
}

/// Swept-sphere (`GRENADE_RADIUS_M`) sub-voxel collision query against actual `Blocks::shape`
/// AABBs (handles stairs, slabs, fences, thin walls, corners, and passes through open doors/foliage).
fn raycast_subvoxel_grenade(
    dv: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: &std::collections::HashSet<[i32; 3]>,
    origin: DVec3,
    dir: DVec3,
    max_dist: f64,
) -> Option<BounceSurfaceHit> {
    let end = origin + dir * max_dist;
    let pad = GRENADE_RADIUS_M + 0.05;
    let min_x = (origin.x.min(end.x) - pad).floor() as i32;
    let max_x = (origin.x.max(end.x) + pad).floor() as i32;
    let min_y = (origin.y.min(end.y) - pad).floor() as i32;
    let max_y = (origin.y.max(end.y) + pad).floor() as i32;
    let min_z = (origin.z.min(end.z) - pad).floor() as i32;
    let max_z = (origin.z.max(end.z) + pad).floor() as i32;
    // Cap traversal volume for extreme velocities.
    if (max_x - min_x + 1) * (max_y - min_y + 1) * (max_z - min_z + 1) > 256 {
        return raycast_voxels(dv, blocks, Some(tick_broken), origin, dir, max_dist + GRENADE_RADIUS_M)
            .map(|vh| {
                let mat = block_surface_material(dv, blocks, vh.voxel);
                BounceSurfaceHit {
                    dist: (vh.dist - GRENADE_RADIUS_M).max(0.0),
                    normal: vh.normal.normalize_or(Vec3::Y),
                    material: mat,
                    voxel: Some(vh.voxel),
                }
            });
    }
    let r = DVec3::splat(GRENADE_RADIUS_M);
    let mut best: Option<BounceSurfaceHit> = None;
    for y in min_y..=max_y {
        for z in min_z..=max_z {
            for x in min_x..=max_x {
                if tick_broken.contains(&[x, y, z]) {
                    continue;
                }
                let bp = BlockPos::new(x, y, z);
                let Ok(sid) = dv.block(bp) else {
                    continue;
                };
                let state = blocks.0.state(sid);
                let shapes = blocks.0.shape(state.collision_shape);
                if shapes.is_empty() {
                    continue;
                }
                let cell = DVec3::new(f64::from(x), f64::from(y), f64::from(z));
                let mut cell_hit: Option<(f64, Vec3)> = None;
                for shape in shapes {
                    let bmin = cell + DVec3::from_array(shape.min.to_array().map(f64::from)) - r;
                    let bmax = cell + DVec3::from_array(shape.max.to_array().map(f64::from)) + r;
                    if let Some((t, n)) = ray_aabb_hit_with_normal(origin, dir, bmin, bmax, max_dist)
                        && cell_hit.is_none_or(|(bt, _)| t < bt)
                    {
                        cell_hit = Some((t, n));
                    }
                }
                if let Some((t, n)) = cell_hit
                    && best.as_ref().is_none_or(|b| t < b.dist)
                {
                    let mat = block_surface_material(dv, blocks, [x, y, z]);
                    best = Some(BounceSurfaceHit {
                        dist: t,
                        normal: n,
                        material: mat,
                        voxel: Some([x, y, z]),
                    });
                }
            }
        }
    }
    best
}

fn emit_grenade_bounce_sound(bus: Option<&mut AiAcousticBus>, g: &ActiveGrenade) {
    if let Some(bus) = bus {
        bus.push_sound(AiSoundEvent {
            pos: g.pos,
            kind: AiSoundKind::GrenadeBounce,
            source_team_id: Some(g.team_id),
            source_entity: g.thrower_entity,
            base_range_m: GRENADE_BOUNCE_ACOUSTIC_RANGE_M,
        });
    }
}

/// Applies dt-independent exponential rolling drag + Coulomb friction on supported ground.
/// Returns `(next_vel, stopped_now)` where `stopped_now` is true only on the tick a moving
/// grenade transitions to complete rest (`Vec3::ZERO`).
fn step_grenade_rolling_velocity(
    vel: Vec3,
    mat: GrenadeSurfaceMaterial,
    dt: f32,
) -> (Vec3, bool) {
    if !vel.is_finite() || !dt.is_finite() || dt <= 0.0 {
        return (Vec3::ZERO, false);
    }
    let prev_horiz = vel.x.hypot(vel.z);
    if prev_horiz <= 0.0 {
        return (Vec3::ZERO, false);
    }
    let exp_damp = (-mat.roll_drag * dt).exp();
    let vx = vel.x * exp_damp;
    let vz = vel.z * exp_damp;
    let horiz_spd = vx.hypot(vz);
    let coulomb_decel = (1.1 + mat.floor_friction * 2.2) * dt;
    if horiz_spd <= coulomb_decel || horiz_spd <= GRENADE_ROLL_STOP_SPEED_MPS {
        return (Vec3::ZERO, true);
    }
    let scale = (horiz_spd - coulomb_decel) / horiz_spd;
    (Vec3::new(vx * scale, 0.0, vz * scale), false)
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct GrenadeBounceEmission {
    pos: DVec3,
    vel: Vec3,
    normal: Vec3,
    audible: bool,
}

trait GrenadeWorldQuery {
    fn is_water(&self, pos: DVec3) -> bool;
    fn sweep_surface(&self, origin: DVec3, dir: DVec3, max_dist: f64) -> Option<BounceSurfaceHit>;
    fn try_shatter_glass(&mut self, voxel: [i32; 3], speed_mps: f32) -> Option<f32>;
}

struct LiveGrenadeWorldQuery<'a, 'v, 'c> {
    view: Option<&'a DimensionView<'v>>,
    blocks: Option<&'a Blocks>,
    tick_broken: &'a mut std::collections::HashSet<[i32; 3]>,
    shattered_glass: &'a mut Vec<[i32; 3]>,
    cached_vehicles: &'a [(
        &'c VehicleSpec,
        &'c GeoModel,
        sector0_ballistics::BoneWorldTransforms,
        DVec3,
    )],
}

impl GrenadeWorldQuery for LiveGrenadeWorldQuery<'_, '_, '_> {
    fn is_water(&self, pos: DVec3) -> bool {
        self.view
            .zip(self.blocks)
            .is_some_and(|(dv, b)| is_water_voxel(dv, b, pos))
    }

    fn sweep_surface(&self, origin: DVec3, dir: DVec3, max_dist: f64) -> Option<BounceSurfaceHit> {
        let mut best_hit: Option<BounceSurfaceHit> = None;
        if let Some((dv, b)) = self.view.zip(self.blocks)
            && let Some(vh) =
                raycast_subvoxel_grenade(dv, b, self.tick_broken, origin, dir, max_dist)
        {
            best_hit = Some(vh);
        }
        let veh_max_dist = max_dist + GRENADE_RADIUS_M;
        for (spec, geo, bones, veh_pos) in self.cached_vehicles {
            if veh_pos.distance_squared(origin) > 144.0 {
                continue;
            }
            if let Some(mut vh) =
                raycast_vehicle_bounce_surface(spec, geo, bones, origin, dir, veh_max_dist)
            {
                vh.dist = (vh.dist - GRENADE_RADIUS_M).max(0.0);
                if best_hit.as_ref().is_none_or(|b| vh.dist < b.dist) {
                    best_hit = Some(vh);
                }
            }
        }
        best_hit
    }

    fn try_shatter_glass(&mut self, voxel: [i32; 3], speed_mps: f32) -> Option<f32> {
        if speed_mps < 2.6 {
            return None;
        }
        let (dv, b) = self.view.zip(self.blocks)?;
        let sid = dv.block(BlockPos::new(voxel[0], voxel[1], voxel[2])).ok()?;
        let owner = b.0.owner(sid)?;
        if !owner.identifier.as_str().contains("glass") {
            return None;
        }
        let is_pane = owner.identifier.as_str().contains("pane");
        self.tick_broken.insert(voxel);
        self.shattered_glass.push(voxel);
        Some(if is_pane { 0.85 } else { 0.72 })
    }
}

fn step_active_grenade_kinematics_core(
    g: &mut ActiveGrenade,
    dt: f32,
    drag_coeff: f32,
    world: &mut impl GrenadeWorldQuery,
    events: &mut Vec<GrenadeBounceEmission>,
) {
    // Check water immersion (strong hydrodynamic drag + sinking buoyancy + entry splash event).
    let water_now = world.is_water(g.pos);
    if water_now && !g.in_water {
        g.in_water = true;
        g.vel *= 0.36;
        g.vel.y = g.vel.y.max(-2.6);
        events.push(GrenadeBounceEmission {
            pos: g.pos,
            vel: g.vel,
            normal: Vec3::Y,
            audible: true,
        });
    } else if !water_now {
        g.in_water = false;
    }

    if g.resting {
        let support_hit = world
            .sweep_surface(g.pos, DVec3::NEG_Y, 0.08)
            .filter(|h| h.normal.y > 0.5);
        if let Some(support) = support_hit {
            g.last_surface_normal = support.normal;
            let (next_vel, stopped_now) =
                step_grenade_rolling_velocity(g.vel, support.material, dt);
            g.vel = next_vel;
            if stopped_now {
                events.push(GrenadeBounceEmission {
                    pos: g.pos,
                    vel: Vec3::ZERO,
                    normal: support.normal,
                    audible: false,
                });
                return;
            }
            if g.vel.length_squared() <= 1e-8 {
                return;
            }
        } else {
            g.resting = false;
        }
    }

    let eff_drag = if g.in_water { drag_coeff.max(5.8) } else { drag_coeff };
    let eff_grav = if g.in_water { 3.2_f32 } else { GRENADE_GRAVITY_MPS2 };

    let mut rem_dt = dt;
    for _ in 0..3 {
        if rem_dt <= 1e-5 {
            break;
        }
        let speed = g.vel.length();
        // Implicitly stabilized quadratic drag rate prevents water-entry overshoot at high throw speeds.
        let drag_rate = (eff_drag * speed) / (1.0 + eff_drag * speed * rem_dt);
        let drag = -drag_rate * g.vel;
        let accel = if g.resting {
            drag
        } else {
            drag + Vec3::new(0.0, -eff_grav, 0.0)
        };

        let avg_vel = g.vel + accel * (0.5 * rem_dt);
        let seg = avg_vel * rem_dt;
        let seg_len = f64::from(seg.length());
        if seg_len <= 1e-6 || !seg_len.is_finite() {
            g.vel += accel * rem_dt;
            break;
        }
        let seg_dir = seg.as_dvec3() / seg_len;

        let Some(hit) = world.sweep_surface(g.pos, seg_dir, seg_len) else {
            g.pos += seg.as_dvec3();
            g.vel += accel * rem_dt;
            // Never clear g.resting here: rolling off a ledge is handled by the downward support probe.
            break;
        };

        let travel = hit.dist.max(0.0);
        let frac = (travel / seg_len).clamp(0.0, 1.0) as f32;
        g.pos += seg_dir * travel + hit.normal.as_dvec3() * 0.002;
        g.vel += accel * (rem_dt * frac);

        // Shatter glass blocks and window panes on grenade impact (>= 2.6 m/s) so thrown
        // grenades smash cleanly through windows instead of bouncing off like concrete.
        if let Some(vpos) = hit.voxel
            && let Some(vel_scale) = world.try_shatter_glass(vpos, g.vel.length())
        {
            g.vel *= vel_scale;
            g.pos += seg_dir * 0.08;
            events.push(GrenadeBounceEmission {
                pos: g.pos,
                vel: g.vel,
                normal: hit.normal,
                audible: true,
            });
            rem_dt *= (1.0 - frac).max(0.0);
            continue;
        }

        let v_n = g.vel.dot(hit.normal);
        if v_n < 0.0 {
            let impact_vn = -v_n;
            let is_wall = hit.normal.y.abs() < 0.5;
            let restitution = hit.material.restitution_for(is_wall);
            let friction = hit.material.friction_for(is_wall);
            g.vel = compute_grenade_bounce_velocity(
                g.vel,
                hit.normal,
                restitution,
                friction,
                g.bounce_count,
                g.id,
            );
            g.bounce_count = g.bounce_count.saturating_add(1);

            let settled_now = hit.normal.y > 0.7 && g.vel.y.abs() < GRENADE_FLOOR_SETTLE_VY_MPS;
            let mut stopped_now = false;
            if settled_now {
                g.resting = true;
                g.last_surface_normal = hit.normal;
                g.vel.y = 0.0;
                if g.vel.x.hypot(g.vel.z) <= GRENADE_ROLL_STOP_SPEED_MPS {
                    g.vel = Vec3::ZERO;
                    stopped_now = true;
                }
            } else if g.resting {
                if g.vel.y > GRENADE_FLOOR_SETTLE_VY_MPS {
                    g.resting = false;
                    g.last_surface_normal = hit.normal;
                } else {
                    g.vel.y = 0.0;
                    // Preserve upward ground support normal when rolling into a vertical wall.
                    if g.last_surface_normal.y <= 0.5 {
                        g.last_surface_normal = Vec3::Y;
                    }
                }
            } else {
                g.last_surface_normal = hit.normal;
            }

            let emit_bounce = impact_vn > GRENADE_BOUNCE_EVENT_MIN_VN_MPS;
            if emit_bounce || stopped_now {
                events.push(GrenadeBounceEmission {
                    pos: g.pos,
                    vel: g.vel,
                    normal: hit.normal,
                    audible: emit_bounce,
                });
            }
            if settled_now {
                break;
            }
        }
        rem_dt *= (1.0 - frac).max(0.0);
    }
}

#[allow(clippy::too_many_arguments)]
fn step_active_grenade_kinematics(
    g: &mut ActiveGrenade,
    dt: f32,
    drag_coeff: f32,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &mut std::collections::HashSet<[i32; 3]>,
    shattered_glass: &mut Vec<[i32; 3]>,
    cached_vehicles: &[(
        &VehicleSpec,
        &GeoModel,
        sector0_ballistics::BoneWorldTransforms,
        DVec3,
    )],
    sessions: &[PlayerSession],
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    mut acoustic_bus: Option<&mut AiAcousticBus>,
) {
    let mut world = LiveGrenadeWorldQuery {
        view,
        blocks,
        tick_broken,
        shattered_glass,
        cached_vehicles,
    };
    let mut bounce_events: Vec<GrenadeBounceEmission> = Vec::new();
    step_active_grenade_kinematics_core(g, dt, drag_coeff, &mut world, &mut bounce_events);
    for ev in bounce_events {
        emit_grenade_event(
            packets,
            sessions,
            g.id,
            g.thrower_net_id,
            &g.grenade_id,
            GRENADE_EVENT_BOUNCE,
            ev.pos,
            ev.vel,
            ev.normal,
            g.remaining_fuze_s,
        );
        if ev.audible {
            emit_grenade_bounce_sound(acoustic_bus.as_deref_mut(), g);
        }
    }
}

fn raycast_vehicle_bounce_surface(
    spec: &VehicleSpec,
    geo: &GeoModel,
    bones: &sector0_ballistics::BoneWorldTransforms,
    origin: DVec3,
    dir: DVec3,
    max_dist: f64,
) -> Option<BounceSurfaceHit> {
    let mut best: Option<BounceSurfaceHit> = None;
    let hits = trace_armor_layers(spec, bones, origin, dir);
    if let Some(hit) = hits.first() {
        let dist = f64::from(hit.t_enter);
        if dist <= max_dist {
            best = Some(BounceSurfaceHit {
                dist,
                normal: hit.normal_world.normalize_or(Vec3::Y),
                material: GrenadeSurfaceMaterial::HARD,
                voxel: None,
            });
        }
    }

    let dir_f = dir.as_vec3();
    for bone in &geo.bones {
        let Some(bone_mat) = bones.get(&bone.name) else {
            continue;
        };
        if !bone_mat.is_finite() || bone_mat.determinant().abs() < 1e-12 {
            continue;
        }
        let inv = bone_mat.inverse();
        let o_bone = inv.transform_point3(origin.as_vec3());
        let d_bone = inv.transform_vector3(dir_f);
        for cube in &bone.cubes {
            if is_destructible_deco_cube(&bone.name, cube) {
                continue;
            }
            let min = Vec3::from_array(cube.origin);
            let max = min + Vec3::from_array(cube.size);
            if let Some((t_hit, n_bone)) = ray_aabb_with_normal(o_bone, d_bone, min, max) {
                let dist = f64::from(t_hit);
                if dist <= max_dist && best.as_ref().is_none_or(|b| dist < b.dist) {
                    let n_world = bone_mat.transform_vector3(n_bone).normalize_or(Vec3::Y);
                    best = Some(BounceSurfaceHit {
                        dist,
                        normal: n_world,
                        material: GrenadeSurfaceMaterial::HARD,
                        voxel: None,
                    });
                }
            }
        }
    }
    best
}

fn ray_aabb_with_normal(o: Vec3, d: Vec3, min: Vec3, max: Vec3) -> Option<(f32, Vec3)> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordnance_catalog_loads_m67_and_f1_with_exact_specs() {
        let cat = OrdnanceCatalog::load_default();
        let m67 = cat.get(ITEM_ID_M67_FRAG_GRENADE).expect("M67 loaded");
        assert_eq!(m67.fuze_time_s, Some(4.2));
        assert_eq!(m67.fragments.as_ref().map(|f| f.ground_count), Some(88));
        assert_eq!(m67.fragments.as_ref().map(|f| f.airburst_count), Some(88));
        assert!((m67.throw_speed_high_mps - 30.8).abs() < 1e-4);
        assert!((m67.throw_speed_underhand_mps - 13.8).abs() < 1e-4);

        let f1 = cat.get(ITEM_ID_F1_FRAG_GRENADE).expect("F-1 loaded");
        assert_eq!(f1.fuze_time_s, Some(3.8));
        assert_eq!(f1.fragments.as_ref().map(|f| f.ground_count), Some(110));
        assert_eq!(f1.fragments.as_ref().map(|f| f.airburst_count), Some(110));
        assert!(!f1.is_smoke);
        assert!((f1.throw_speed_high_mps - 27.0).abs() < 1e-4);
        assert!((f1.throw_speed_underhand_mps - 13.8).abs() < 1e-4);

        let smoke = cat
            .get(ITEM_ID_RDG2_SMOKE_GRENADE)
            .expect("RDG-2 smoke grenade loaded");
        assert_eq!(smoke.fuze_time_s, Some(SMOKE_GRENADE_FUZE_S));
        assert!(smoke.is_smoke);
        assert!((smoke.throw_speed_high_mps - 27.0).abs() < 1e-4);
        assert!((smoke.throw_speed_underhand_mps - 13.8).abs() < 1e-4);
    }

    #[test]
    fn smoke_grenade_cloud_and_bounce_acoustics_match_spec() {
        let mut ids = NextIds::default();
        let pos = DVec3::new(12.0, 64.0, -8.0);
        let (entry, msg) = build_smoke_grenade_cloud(&mut ids, pos).expect("valid cloud");
        assert!((entry.radius_m - 6.5).abs() < 1e-4);
        assert!((entry.remaining_s - 18.0).abs() < 1e-4);
        assert!(entry.blocks_thermal);
        assert_eq!(msg.cloud_id, entry.cloud_id);
        assert!(msg.blocks_thermal);
        assert!((msg.duration_s - 18.0).abs() < 1e-4);

        let mut bus = AiAcousticBus::default();
        let g = ActiveGrenade {
            id: 7,
            thrower_entity: None,
            thrower_net_id: crate::npc_plugin::utility_actions::tagged_npc_net_id(42),
            team_id: 2,
            grenade_id: ITEM_ID_RDG2_SMOKE_GRENADE.to_owned(),
            is_smoke: true,
            pos,
            vel: Vec3::ZERO,
            remaining_fuze_s: 1.5,
            last_surface_normal: Vec3::Y,
            resting: false,
            in_water: false,
            bounce_count: 1,
        };
        emit_grenade_bounce_sound(Some(&mut bus), &g);
        assert_eq!(bus.sounds.len(), 1);
        assert_eq!(bus.sounds[0].kind, AiSoundKind::GrenadeBounce);
        assert!((bus.sounds[0].base_range_m - 14.0).abs() < 1e-4);
        assert_eq!(
            normalize_npc_grenade_id("f1_grenade", false),
            ITEM_ID_F1_FRAG_GRENADE
        );
        assert_eq!(
            normalize_npc_grenade_id("m67_grenade", false),
            ITEM_ID_M67_FRAG_GRENADE
        );
        assert_eq!(
            normalize_npc_grenade_id("rdg2_smoke_grenade", true),
            ITEM_ID_RDG2_SMOKE_GRENADE
        );
    }

    #[test]
    fn apply_throw_loft_raises_horizontal_pitch_and_preserves_vertical_edge() {
        let lofted = apply_throw_loft(Vec3::NEG_Z, GRENADE_HIGH_THROW_LOFT_RAD);
        assert!(
            (lofted.y - 7.0_f32.to_radians().sin()).abs() < 1e-4,
            "expected 7 deg horizontal loft y, got {}",
            lofted.y
        );
        assert!((lofted.z + 7.0_f32.to_radians().cos()).abs() < 1e-4);

        let underhand = apply_throw_loft(Vec3::NEG_Z, GRENADE_UNDERHAND_THROW_LOFT_RAD);
        assert!(
            (underhand.y - 2.5_f32.to_radians().sin()).abs() < 1e-4,
            "expected 2.5 deg underhand loft y, got {}",
            underhand.y
        );

        // Aiming downward past y < -0.35 smoothly fades loft toward 0.
        let mid_down = Vec3::new(0.0, -0.60, -0.80).normalize();
        let lofted_mid_down = apply_throw_loft(mid_down, GRENADE_HIGH_THROW_LOFT_RAD);
        let pitch_delta = lofted_mid_down.y.asin() - mid_down.y.asin();
        assert!(
            pitch_delta > 0.01 && pitch_delta < 4.0_f32.to_radians(),
            "mid-steep downward aim should get partially faded loft, got {} deg",
            pitch_delta.to_degrees()
        );

        let steep_down = Vec3::new(0.0, -0.90, -0.4359).normalize();
        let lofted_steep_down = apply_throw_loft(steep_down, GRENADE_HIGH_THROW_LOFT_RAD);
        assert!(
            (lofted_steep_down - steep_down).length() < 1e-5,
            "steep downward aim must fade loft to zero"
        );

        let steep_up = Vec3::new(0.0, 0.96, -0.28).normalize();
        let lofted_steep_up = apply_throw_loft(steep_up, GRENADE_UNDERHAND_THROW_LOFT_RAD);
        assert!(
            (lofted_steep_up - steep_up).length() < 1e-5,
            "steep upward aim must fade loft to zero"
        );

        let straight_up = apply_throw_loft(Vec3::Y, GRENADE_HIGH_THROW_LOFT_RAD);
        assert!((straight_up - Vec3::Y).length() < 1e-5);
        let straight_down = apply_throw_loft(Vec3::NEG_Y, GRENADE_HIGH_THROW_LOFT_RAD);
        assert!((straight_down - Vec3::NEG_Y).length() < 1e-5);
    }

    #[test]
    fn bounce_impulse_distinguishes_hard_armor_and_soft_ground_friction() {
        let incoming = Vec3::new(10.0, -4.0, 0.0);
        let n = Vec3::Y;
        let hard_out = compute_grenade_bounce_velocity(
            incoming,
            n,
            GRENADE_RESTITUTION,
            GRENADE_FRICTION_HARD,
            0,
            42,
        );
        let medium_out = compute_grenade_bounce_velocity(
            incoming,
            n,
            GRENADE_RESTITUTION_MEDIUM,
            GRENADE_FRICTION_MEDIUM,
            0,
            42,
        );
        let soft_out = compute_grenade_bounce_velocity(
            incoming,
            n,
            GRENADE_RESTITUTION_SOFT,
            GRENADE_FRICTION_SOFT,
            0,
            42,
        );
        let second_hard = compute_grenade_bounce_velocity(
            incoming,
            n,
            GRENADE_RESTITUTION,
            GRENADE_FRICTION_HARD,
            2,
            42,
        );

        assert!((hard_out.y - 4.0 * 0.38).abs() < 1e-3);
        assert!((medium_out.y - 4.0 * 0.28).abs() < 1e-3);
        assert!((soft_out.y - 4.0 * 0.18).abs() < 1e-3);
        assert!(
            soft_out.y < hard_out.y * 0.5,
            "soft dirt/grass must absorb far more rebound than concrete/steel: soft={} hard={}",
            soft_out.y,
            hard_out.y
        );
        assert!(
            hard_out.y < 1.8,
            "even hard steel/concrete floor bounce must feel heavy, got {}",
            hard_out.y
        );
        assert!(
            soft_out.x < medium_out.x && medium_out.x < hard_out.x,
            "softer ground must scrub horizontal speed faster: soft={} med={} hard={}",
            soft_out.x,
            medium_out.x,
            hard_out.x
        );
        assert!(
            second_hard.y < hard_out.y,
            "successive bounces must dissipate vertical energy"
        );
    }

    #[test]
    fn thrower_velocity_inheritance_scales_clamps_and_handles_vehicles() {
        let base = Vec3::new(0.0, 0.0, -30.0);

        // Within 8 m/s on-foot clamp: adds v_thrower.with_y(y * 0.35) * 0.60.
        let running = add_thrower_momentum(base, Vec3::new(6.0, 2.0, 0.0), false);
        assert!((running.x - 3.6).abs() < 1e-4);
        assert!((running.y - (2.0 * 0.35 * 0.60)).abs() < 1e-4);
        assert!((running.z - (-30.0)).abs() < 1e-4);

        // On-foot speeds above 8 m/s clamp total velocity to <= 8.0 m/s before inheritance.
        let fast_horiz = add_thrower_momentum(base, Vec3::new(16.0, 0.0, 0.0), false);
        assert!((fast_horiz.x - (8.0 * 0.60)).abs() < 1e-4);

        let fast_diag = add_thrower_momentum(base, Vec3::new(12.0, 9.0, 0.0), false);
        assert!((fast_diag.x - (6.4 * 0.60)).abs() < 1e-4);
        assert!((fast_diag.y - (4.8 * 0.35 * 0.60)).abs() < 1e-4);

        // Open vehicle seat inherits vehicle.chassis.vel beyond the 8 m/s foot clamp.
        let from_veh = add_thrower_momentum(base, Vec3::new(15.0, 0.0, 0.0), true);
        assert!((from_veh.x - (15.0 * 0.60)).abs() < 1e-4);

        // Non-finite thrower velocity is ignored safely.
        assert_eq!(add_thrower_momentum(base, Vec3::NAN, false), base);
        assert_eq!(add_thrower_momentum(base, Vec3::INFINITY, true), base);

        // Position-delta derivation prefers prev_sim_pos, falls back to held.last_pos, and clamps/rejects teleports.
        let p0 = DVec3::new(10.0, 64.0, 0.0);
        let p1 = DVec3::new(10.3, 64.0, 0.0);
        let hand1 = DVec3::new(10.3, 65.15, 0.0);
        let v_prev = estimate_on_foot_thrower_velocity(p1, Some(p0), hand1, hand1, 0.05);
        assert!((v_prev.x - 6.0).abs() < 1e-3);

        let hand0 = DVec3::new(10.0, 65.15, 0.0);
        let v_hand = estimate_on_foot_thrower_velocity(p1, None, hand1, hand0, 0.05);
        assert!((v_hand.x - 6.0).abs() < 1e-3);

        let p_fast = DVec3::new(10.6, 64.0, 0.0);
        let v_clamped = estimate_on_foot_thrower_velocity(p_fast, Some(p0), hand1, hand1, 0.05);
        assert!((v_clamped.x - 8.0).abs() < 1e-3);

        let p_tp = DVec3::new(60.0, 64.0, 0.0);
        let v_tp = estimate_on_foot_thrower_velocity(p_tp, Some(p0), hand1, hand1, 0.05);
        assert_eq!(v_tp, Vec3::ZERO);
    }

    #[test]
    fn wall_ricochet_preserves_higher_restitution_than_floor() {
        for mat in [
            GrenadeSurfaceMaterial::HARD,
            GrenadeSurfaceMaterial::MEDIUM,
            GrenadeSurfaceMaterial::SOFT,
        ] {
            let wall_0 = compute_grenade_bounce_velocity(
                Vec3::new(10.0, -2.0, 4.0),
                Vec3::NEG_X,
                mat.restitution_for(true),
                mat.friction_for(true),
                0,
                17,
            );
            let floor_0 = compute_grenade_bounce_velocity(
                Vec3::new(4.0, -10.0, 2.0),
                Vec3::Y,
                mat.restitution_for(false),
                mat.friction_for(false),
                0,
                17,
            );
            assert!(
                -wall_0.x > floor_0.y,
                "wall ricochet must preserve higher normal speed than floor: wall={} floor={}",
                -wall_0.x,
                floor_0.y
            );

            // After 4 bounces, wall repeat_decay stays >= 0.65 while floor decays sharply to 0.32.
            let wall_4 = compute_grenade_bounce_velocity(
                Vec3::new(10.0, 0.0, 0.0),
                Vec3::NEG_X,
                mat.restitution_for(true),
                mat.friction_for(true),
                4,
                17,
            );
            let floor_4 = compute_grenade_bounce_velocity(
                Vec3::new(0.0, -10.0, 0.0),
                Vec3::Y,
                mat.restitution_for(false),
                mat.friction_for(false),
                4,
                17,
            );
            let expected_wall_4 = 10.0 * mat.wall_restitution * 0.65;
            let expected_floor_4 = 10.0 * mat.floor_restitution * 0.32;
            assert!((-wall_4.x - expected_wall_4).abs() < 1e-3);
            assert!((floor_4.y - expected_floor_4).abs() < 1e-3);
            assert!(-wall_4.x > floor_4.y * 2.0);
        }
    }

    struct FlatFloorTestWorld {
        floor_min: DVec3,
        floor_max: DVec3,
        mat: GrenadeSurfaceMaterial,
    }

    impl GrenadeWorldQuery for FlatFloorTestWorld {
        fn is_water(&self, _pos: DVec3) -> bool {
            false
        }

        fn sweep_surface(
            &self,
            origin: DVec3,
            dir: DVec3,
            max_dist: f64,
        ) -> Option<BounceSurfaceHit> {
            let r = DVec3::splat(GRENADE_RADIUS_M);
            let (dist, normal) = ray_aabb_hit_with_normal(
                origin,
                dir,
                self.floor_min - r,
                self.floor_max + r,
                max_dist,
            )?;
            Some(BounceSurfaceHit {
                dist,
                normal,
                material: self.mat,
                voxel: None,
            })
        }

        fn try_shatter_glass(&mut self, _voxel: [i32; 3], _speed_mps: f32) -> Option<f32> {
            None
        }
    }

    fn make_test_grenade(pos: DVec3, vel: Vec3, resting: bool) -> ActiveGrenade {
        ActiveGrenade {
            id: 99,
            thrower_entity: None,
            thrower_net_id: 1,
            team_id: TEAM_FRIENDLY,
            grenade_id: ITEM_ID_M67_FRAG_GRENADE.to_owned(),
            is_smoke: false,
            pos,
            vel,
            remaining_fuze_s: 4.2,
            last_surface_normal: Vec3::Y,
            resting,
            in_water: false,
            bounce_count: 1,
        }
    }

    #[test]
    fn rolling_on_flat_floor_does_not_oscillate_resting_or_spam_bounce_events() {
        let mut world = FlatFloorTestWorld {
            floor_min: DVec3::new(-20.0, -1.0, -20.0),
            floor_max: DVec3::new(40.0, 0.0, 20.0),
            mat: GrenadeSurfaceMaterial::HARD,
        };

        // 1) Rolling along a flat floor keeps resting == true every tick and emits exactly 1 stop event.
        let mut g = make_test_grenade(DVec3::new(0.0, 0.062, 0.0), Vec3::new(6.0, 0.0, 0.0), true);
        let mut all_events = Vec::new();
        for tick in 0..80 {
            step_active_grenade_kinematics_core(&mut g, 0.05, 0.0048, &mut world, &mut all_events);
            assert!(
                g.resting,
                "rolling grenade must never oscillate resting=false on flat floor (tick {tick})"
            );
        }
        assert_eq!(g.vel, Vec3::ZERO, "rolling grenade should come to rest cleanly");
        assert!(g.pos.x > 3.0, "rolling grenade should travel smoothly before stopping");
        assert_eq!(
            all_events.len(),
            1,
            "rolling on flat floor must emit exactly one complete-rest event (no 10 Hz bounce spam)"
        );
        assert_eq!(all_events[0].vel, Vec3::ZERO);
        assert!(!all_events[0].audible);

        // 2) Dropped grenade bounces, settles onto floor, rolls smoothly without resting flipping back false.
        let mut g_drop = make_test_grenade(
            DVec3::new(0.0, 1.2, 0.0),
            Vec3::new(5.0, -2.0, 0.0),
            false,
        );
        let mut drop_events = Vec::new();
        let mut ever_settled = false;
        for tick in 0..100 {
            step_active_grenade_kinematics_core(
                &mut g_drop,
                0.05,
                0.0048,
                &mut world,
                &mut drop_events,
            );
            if ever_settled {
                assert!(
                    g_drop.resting,
                    "once settled on flat floor, resting must not oscillate false (tick {tick})"
                );
            }
            if g_drop.resting {
                ever_settled = true;
            }
        }
        assert!(ever_settled, "dropped grenade must settle onto floor");
        assert_eq!(g_drop.vel, Vec3::ZERO);
        assert!(
            drop_events.len() <= 5,
            "expected only real bounces + single rest event, got {} events",
            drop_events.len()
        );

        // 3) Rolling off a ledge clears resting via the downward support probe and falls under gravity.
        let mut ledge_world = FlatFloorTestWorld {
            floor_min: DVec3::new(-5.0, -1.0, -5.0),
            floor_max: DVec3::new(1.0, 0.0, 5.0),
            mat: GrenadeSurfaceMaterial::HARD,
        };
        let mut g_ledge =
            make_test_grenade(DVec3::new(0.5, 0.062, 0.0), Vec3::new(5.0, 0.0, 0.0), true);
        let mut ledge_events = Vec::new();
        for _ in 0..10 {
            step_active_grenade_kinematics_core(
                &mut g_ledge,
                0.05,
                0.0048,
                &mut ledge_world,
                &mut ledge_events,
            );
        }
        assert!(
            !g_ledge.resting && g_ledge.vel.y < -0.5,
            "grenade rolling past ledge must drop off support and fall: resting={} vel={:?}",
            g_ledge.resting,
            g_ledge.vel
        );

        // 4) Rolling damping is dt-independent (two 0.025 s half-steps closely match one 0.05 s step).
        let (v_full, _) =
            step_grenade_rolling_velocity(Vec3::new(4.0, 0.0, 0.0), GrenadeSurfaceMaterial::MEDIUM, 0.05);
        let (v_half1, _) =
            step_grenade_rolling_velocity(Vec3::new(4.0, 0.0, 0.0), GrenadeSurfaceMaterial::MEDIUM, 0.025);
        let (v_half2, _) =
            step_grenade_rolling_velocity(v_half1, GrenadeSurfaceMaterial::MEDIUM, 0.025);
        assert!(
            (v_full.x - v_half2.x).abs() < 0.01,
            "rolling friction must be dt-independent: full={} two_halves={}",
            v_full.x,
            v_half2.x
        );
    }

    #[test]
    fn concave_corner_inside_expanded_aabb_returns_minimum_exit_normal() {
        let r = DVec3::splat(GRENADE_RADIUS_M);
        let bmin = DVec3::new(1.0, 0.0, 0.0) - r; // (0.94, -0.06, -0.06)
        let bmax = DVec3::new(2.0, 2.0, 1.0) + r; // (2.06, 2.06, 1.06)

        // Penetrating near each of the 6 expanded faces must return that face's signed normal, never hardcoded Vec3::Y.
        let cases = [
            (DVec3::new(0.96, 1.0, 0.5), DVec3::X, Vec3::NEG_X),
            (DVec3::new(2.04, 1.0, 0.5), DVec3::NEG_X, Vec3::X),
            (DVec3::new(1.5, 1.0, -0.04), DVec3::Z, Vec3::NEG_Z),
            (DVec3::new(1.5, 1.0, 1.04), DVec3::NEG_Z, Vec3::Z),
            (DVec3::new(1.5, -0.04, 0.5), DVec3::Y, Vec3::NEG_Y),
            (DVec3::new(1.5, 2.04, 0.5), DVec3::NEG_Y, Vec3::Y),
        ];
        for (origin, dir, expected_normal) in cases {
            let (dist, normal) = ray_aabb_hit_with_normal(origin, dir, bmin, bmax, 2.0)
                .expect("origin inside expanded AABB must report hit");
            assert!(dist.abs() < 1e-9);
            assert_eq!(
                normal, expected_normal,
                "origin={origin:?} dir={dir:?} should exit along {expected_normal:?}, got {normal:?}"
            );
        }

        // Exact concave edge tie breaks toward the face opposing motion, never phantom Vec3::Y.
        let (dist, edge_normal) = ray_aabb_hit_with_normal(
            DVec3::new(0.94, 1.0, -0.06),
            DVec3::X,
            bmin,
            bmax,
            2.0,
        )
        .expect("corner boundary hit");
        assert!(dist.abs() < 1e-9);
        assert_eq!(edge_normal, Vec3::NEG_X);
    }

    #[test]
    fn subvoxel_aabb_ray_passes_over_lower_slab_and_hits_lower_half() {
        let r = DVec3::splat(GRENADE_RADIUS_M);
        let slab_min = DVec3::new(1.0, 0.0, 0.0) - r;
        let slab_max = DVec3::new(2.0, 0.5, 1.0) + r;
        // High throw over the upper empty half of a lower slab clears cleanly.
        assert!(
            ray_aabb_hit_with_normal(
                DVec3::new(0.0, 0.72, 0.5),
                DVec3::X,
                slab_min,
                slab_max,
                3.0,
            )
            .is_none()
        );
        // Low roll hits the slab vertical face with normal -X.
        let hit = ray_aabb_hit_with_normal(
            DVec3::new(0.0, 0.25, 0.5),
            DVec3::X,
            slab_min,
            slab_max,
            3.0,
        )
        .expect("should hit lower half of slab");
        assert!((hit.0 - (1.0 - GRENADE_RADIUS_M)).abs() < 1e-5);
        assert_eq!(hit.1, Vec3::NEG_X);
    }

    #[test]
    fn frag_grenade_counts_and_combat_belt_distribution() {
        let cat = OrdnanceCatalog::load_default();
        let mut ids = NextIds::default();
        for (grenade_id, expected_count) in [
            (ITEM_ID_F1_FRAG_GRENADE, 110_usize),
            (ITEM_ID_M67_FRAG_GRENADE, 88_usize),
        ] {
            let spec = cat.get(grenade_id).expect("frag grenade loaded");
            let profile = spec.fragments.as_ref().expect("fragment profile");
            assert_eq!(usize::from(profile.ground_count), expected_count);
            assert_eq!(usize::from(profile.airburst_count), expected_count);

            let shell = crate::ballistics_plugin::default_fragment_shell(profile);
            let mut frags = Vec::new();
            crate::ballistics_plugin::spawn_fragment_burst_entries(
                &mut ids,
                &shell,
                profile,
                0,
                TEAM_FRIENDLY,
                DVec3::new(0.0, 1.0, 0.0),
                Vec3::Y,
                false,
                None,
                0xC0DE_1234,
                &mut frags,
            );
            assert_eq!(frags.len(), expected_count, "{grenade_id} fragment count");

            let in_belt = frags
                .iter()
                .filter(|f| {
                    let dir = f.state.vel.normalize();
                    let elev_deg = dir.y.clamp(-1.0, 1.0).asin().to_degrees();
                    (0.0..=27.05).contains(&elev_deg)
                })
                .count();
            let frac = in_belt as f64 / expected_count as f64;
            assert!(
                (0.80..=0.88).contains(&frac),
                "{grenade_id}: expected ~84% fragments in 0..=27° combat belt, got {in_belt}/{expected_count} ({:.1}%)",
                frac * 100.0
            );
        }
    }

    struct FloorAndWallTestWorld {
        floor_min: DVec3,
        floor_max: DVec3,
        wall_min: DVec3,
        wall_max: DVec3,
    }

    impl GrenadeWorldQuery for FloorAndWallTestWorld {
        fn is_water(&self, _pos: DVec3) -> bool {
            false
        }

        fn sweep_surface(
            &self,
            origin: DVec3,
            dir: DVec3,
            max_dist: f64,
        ) -> Option<BounceSurfaceHit> {
            let r = DVec3::splat(GRENADE_RADIUS_M);
            let mut best: Option<BounceSurfaceHit> = None;
            for (bmin, bmax) in [
                (self.floor_min - r, self.floor_max + r),
                (self.wall_min - r, self.wall_max + r),
            ] {
                if let Some((dist, normal)) =
                    ray_aabb_hit_with_normal(origin, dir, bmin, bmax, max_dist)
                    && best.as_ref().is_none_or(|b| dist < b.dist)
                {
                    best = Some(BounceSurfaceHit {
                        dist,
                        normal,
                        material: GrenadeSurfaceMaterial::HARD,
                        voxel: None,
                    });
                }
            }
            best
        }

        fn try_shatter_glass(&mut self, _voxel: [i32; 3], _speed_mps: f32) -> Option<f32> {
            None
        }
    }

    #[test]
    fn wall_adjacent_resting_grenade_uses_upward_normal_and_wall_blocks_fragments() {
        use bevy_ecs::system::RunSystemOnce;
        use bevy_ecs::world::World;
        use mcrs_minecraft_engine_registries::test_corpus;
        use mcrs_minecraft_engine_world::palette::{ChunkBlocks, SectionStates};
        use mcrs_minecraft_engine_world::world::dimension::{Dimension, DimensionTypeConfig};
        use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;
        use mcrs_voxel::{LocalPos, SectionPos};

        // 1) Rolling along the floor into a vertical wall must keep an upward ground normal,
        // never a horizontal wall collision normal.
        let mut wall_world = FloorAndWallTestWorld {
            floor_min: DVec3::new(-10.0, -1.0, -10.0),
            floor_max: DVec3::new(10.0, 0.0, 10.0),
            wall_min: DVec3::new(2.0, 0.0, -10.0),
            wall_max: DVec3::new(3.0, 4.0, 10.0),
        };
        let mut g = make_test_grenade(DVec3::new(1.5, 0.062, 0.0), Vec3::new(4.0, 0.0, 0.0), true);
        let mut events = Vec::new();
        for _ in 0..40 {
            step_active_grenade_kinematics_core(&mut g, 0.05, 0.0048, &mut wall_world, &mut events);
        }
        assert!(g.bounce_count > 1, "grenade must collide with the vertical wall");
        assert!(
            g.last_surface_normal.y > 0.7,
            "resting grenade against wall must keep upward ground normal, got {:?}",
            g.last_surface_normal
        );
        assert_eq!(
            resolve_detonation_surface_normal(true, false, Vec3::NEG_X),
            Vec3::Y
        );
        assert_eq!(
            resolve_detonation_surface_normal(false, false, Vec3::X),
            Vec3::Y
        );

        // 2) Fragments spawned next to a solid wall with upward ground normal Vec3::Y must be
        // blocked by the solid wall (never passing through to x >= 6.0).
        let (blocks, _) = test_corpus();
        let stone = blocks.default_state("minecraft:stone").unwrap();
        let mut states = SectionStates::homogeneous(BlockStateId::AIR);
        for x in 0..16 {
            for z in 0..16 {
                states.set(LocalPos::new(x, 0, z), stone);
            }
        }
        for y in 1..8 {
            for z in 0..16 {
                states.set(LocalPos::new(5, y, z), stone);
            }
        }
        let mut world = World::new();
        let spos = SectionPos::new(0, 0, 0);
        let mut index = SectionIndex::new();
        let section = world.spawn_empty().id();
        index.insert(spos, section);
        index.land(spos, section, ChunkBlocks::new(states), None, false);
        let dim = world
            .spawn((Dimension, index, DimensionTypeConfig::new(0, 16)))
            .id();
        world.insert_resource(blocks.clone());

        let cat = OrdnanceCatalog::load_default();
        let f1 = cat.get(ITEM_ID_F1_FRAG_GRENADE).expect("F-1 loaded");
        let profile = f1.fragments.as_ref().expect("F-1 profile");
        let shell = crate::ballistics_plugin::default_fragment_shell(profile);
        let mut ids = NextIds::default();
        let mut frags = Vec::new();
        let det_normal = resolve_detonation_surface_normal(true, false, Vec3::NEG_X);
        assert_eq!(det_normal, Vec3::Y);
        crate::ballistics_plugin::spawn_fragment_burst_entries(
            &mut ids,
            &shell,
            profile,
            0,
            TEAM_FRIENDLY,
            DVec3::new(4.93, 1.062, 5.5),
            det_normal,
            false,
            None,
            0x5151_5151,
            &mut frags,
        );
        assert_eq!(frags.len(), 110);

        let (wall_blocked, leaked_through, open_room_passed) = world
            .run_system_once(move |wv: WorldView, blocks: Res<Blocks>| {
                let view = wv.get(dim).unwrap();
                let mut blocked = 0_usize;
                let mut leaked = 0_usize;
                let mut open_ok = 0_usize;
                for frag in &frags {
                    let seg = frag.state.vel * 0.05;
                    let seg_len = seg.length();
                    let dir = seg / seg_len;
                    let hit = crate::destruct_plugin::raycast_voxels_ballistic(
                        &view,
                        &blocks,
                        None,
                        frag.state.pos,
                        dir,
                        seg_len,
                    );
                    if dir.x > 0.05 {
                        if let Some(vh) = hit
                            && vh.voxel[0] == 5
                        {
                            blocked += 1;
                        } else if (frag.state.pos + seg).x >= 6.0 {
                            leaked += 1;
                        }
                    } else if dir.x < -0.05 && hit.is_none_or(|vh| vh.dist > 1.0) {
                        open_ok += 1;
                    }
                }
                (blocked, leaked, open_ok)
            })
            .unwrap();
        assert_eq!(
            leaked_through, 0,
            "fragments next to a solid wall must NEVER pass through the wall"
        );
        assert!(wall_blocked > 30, "wall-facing fragments must impact x=5 wall");
        assert!(
            open_room_passed > 30,
            "room-facing fragments must travel freely away from the wall"
        );
    }

    #[test]
    fn anti_through_wall_grenade_throw_clamps_before_solid_wall() {
        use bevy_ecs::system::RunSystemOnce;
        use bevy_ecs::world::World;
        use mcrs_minecraft_engine_registries::test_corpus;
        use mcrs_minecraft_engine_world::palette::{ChunkBlocks, SectionStates};
        use mcrs_minecraft_engine_world::world::dimension::{Dimension, DimensionTypeConfig};
        use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;
        use mcrs_voxel::{LocalPos, SectionPos};

        let (blocks, _) = test_corpus();
        let stone = blocks.default_state("minecraft:stone").unwrap();
        let mut states = SectionStates::homogeneous(BlockStateId::AIR);
        for y in 0..6 {
            for z in 0..16 {
                states.set(LocalPos::new(5, y, z), stone);
                states.set(LocalPos::new(6, y, z), stone);
            }
        }
        let mut world = World::new();
        let spos = SectionPos::new(0, 0, 0);
        let mut index = SectionIndex::new();
        let section = world.spawn_empty().id();
        index.insert(spos, section);
        index.land(spos, section, ChunkBlocks::new(states), None, false);
        let dim = world
            .spawn((Dimension, index, DimensionTypeConfig::new(0, 16)))
            .id();
        world.insert_resource(blocks.clone());

        let (clamped_1blk, clamped_2blk, open_eye) = world
            .run_system_once(move |wv: WorldView, blocks: Res<Blocks>| {
                let view = wv.get(dim).unwrap();
                let server_eye = DVec3::new(4.4, 2.62, 5.5);
                let through_1 = DVec3::new(6.3, 2.62, 5.5);
                let through_2 = DVec3::new(6.8, 2.62, 5.5);
                let clear_req = DVec3::new(3.8, 2.62, 5.5);
                let c1 = clamp_throw_eye_pos(server_eye, through_1, |o, d, m| {
                    raycast_voxels(&view, &blocks, None, o, d, m)
                });
                let c2 = clamp_throw_eye_pos(server_eye, through_2, |o, d, m| {
                    raycast_voxels(&view, &blocks, None, o, d, m)
                });
                let open = clamp_throw_eye_pos(server_eye, clear_req, |o, d, m| {
                    raycast_voxels(&view, &blocks, None, o, d, m)
                });
                (c1, c2, open)
            })
            .unwrap();

        assert!(
            clamped_1blk.x < 5.0 - GRENADE_RADIUS_M && clamped_1blk.x >= 4.4,
            "through-wall throw must clamp strictly before x=5 wall, got {clamped_1blk:?}"
        );
        assert!(
            clamped_2blk.x < 5.0 - GRENADE_RADIUS_M && clamped_2blk.x >= 4.4,
            "2-block through-wall throw must clamp strictly before x=5 wall, got {clamped_2blk:?}"
        );
        assert!(
            (open_eye - DVec3::new(3.8, 2.62, 5.5)).length() < 1e-6,
            "unobstructed throw eye position must be preserved, got {open_eye:?}"
        );
    }
}
