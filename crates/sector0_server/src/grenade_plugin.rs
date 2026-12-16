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
    ExplosionRequest, SectorRestoreJournalRes, TickBrokenBlocks, raycast_voxels,
};
use crate::equipment_items::{
    ITEM_ID_F1_FRAG_GRENADE, ITEM_ID_M67_FRAG_GRENADE, OFFHAND_SLOT,
    consume_equipment_item_with_overlay, player_count_item_with_overlay,
    stack_equipment_id_from_custom_data,
};
use crate::intel_plugin::TEAM_FRIENDLY;
use crate::medical_plugin::PlayerMedical;
use crate::net_bridge::{Sector0ClientPacket, broadcast_sector0, send_sector0_to_player};
use crate::npc_plugin::{AiAcousticBus, AiSoundEvent, AiSoundKind};
use crate::vehicle_plugin::{
    NextIds, SmokeCloudEntry, SmokeClouds, Vehicle, VehicleCatalog, VehicleOccupant,
    compute_vehicle_bones,
};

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
pub const GRENADE_RESTITUTION: f32 = 0.25;
pub const GRENADE_RESTITUTION_MEDIUM: f32 = 0.17;
pub const GRENADE_RESTITUTION_SOFT: f32 = 0.10;
pub const GRENADE_FRICTION_HARD: f32 = 0.30;
pub const GRENADE_FRICTION_MEDIUM: f32 = 0.42;
pub const GRENADE_FRICTION_SOFT: f32 = 0.62;

const FIXED_TICK_DT_S: f32 = 0.05;
pub const GRENADE_GRAVITY_MPS2: f32 = 9.81;
pub const ITEM_ID_RDG2_SMOKE_GRENADE: &str = "rdg2_smoke_grenade";
pub const SMOKE_GRENADE_FUZE_S: f32 = 2.2;
pub const SMOKE_GRENADE_CLOUD_RADIUS_M: f32 = 6.5;
pub const SMOKE_GRENADE_CLOUD_DURATION_S: f32 = 18.0;
pub const SMOKE_GRENADE_BLOCKS_THERMAL: bool = true;
const GRENADE_BOUNCE_ACOUSTIC_RANGE_M: f32 = 14.0;
const GRENADE_BOUNCE_EVENT_MIN_VN_MPS: f32 = 0.85;
const GRENADE_EYE_TOLERANCE_M: f64 = 2.5;
const GRENADE_HIGH_THROW_LOFT_RAD: f32 = 5.0_f32.to_radians();
const FUZE_DETONATE_EPS_S: f32 = 1e-4;
const DEFAULT_HIGH_THROW_MPS: f32 = 19.5;
const DEFAULT_UNDERHAND_THROW_MPS: f32 = 9.2;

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
  "throw_speed_high_mps": 18.0,
  "throw_speed_underhand_mps": 9.2,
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
                    .before(crate::ballistics_plugin::spawn_fragment_bursts),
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
        Option<&'static VehicleOccupant>,
        Option<&'static PlayerMedical>,
        Option<&'static Slots>,
        Option<&'static Selected>,
    ),
    With<Player>,
>;

#[derive(SystemParam)]
struct GrenadePacketContext<'w, 's> {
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

fn player_eye_pos(tf: &Transform) -> DVec3 {
    DVec3::new(tf.translation.x, tf.translation.y + 1.62, tf.translation.z)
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
    let d = dir.normalize_or_zero();
    if d.length_squared() <= 1e-8 {
        return Vec3::NEG_Z;
    }
    let horiz = (d.x * d.x + d.z * d.z).sqrt();
    if horiz < 0.08 {
        return d;
    }
    (d + Vec3::Y * (loft_rad.tan() * horiz)).normalize_or(d)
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
    let sessions: Vec<PlayerSession> = players.iter().map(|(_, o, _, _, _, _, _)| o.0).collect();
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
    let Ok((_, owner, tf, occ, med, slots, selected)) = players.get(player) else {
        return;
    };
    if med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
        return;
    }
    if let Some(occ) = occ {
        let is_enclosed = ctx
            .vehicles
            .get(occ.vehicle_entity)
            .ok()
            .and_then(|v| ctx.vehicle_catalog.get(&v.spec_id))
            .and_then(|vspec| vspec.seats.iter().find(|s| s.id == occ.seat_id))
            .is_none_or(|s| s.is_enclosed);
        if is_enclosed {
            return;
        }
    }
    let Some(slots) = slots else {
        return;
    };

    let eye = DVec3::from_array(msg.eye_pos);
    let throw_raw = Vec3::from_array(msg.throw_dir);
    if !eye.is_finite() || !throw_raw.is_finite() {
        return;
    }
    let server_eye = player_eye_pos(tf);
    let eye_ok = eye.distance(server_eye) <= GRENADE_EYE_TOLERANCE_M
        || occ
            .and_then(|o| ctx.vehicles.get(o.vehicle_entity).ok())
            .is_some_and(|v| eye.distance(v.chassis.pos) <= 4.5);
    if !eye_ok {
        return;
    }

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
                let s = if spec.throw_speed_high_mps > 0.0 {
                    spec.throw_speed_high_mps
                } else {
                    DEFAULT_HIGH_THROW_MPS
                };
                (apply_throw_loft(raw_dir, GRENADE_HIGH_THROW_LOFT_RAD), s)
            } else {
                let s = if spec.throw_speed_underhand_mps > 0.0 {
                    spec.throw_speed_underhand_mps
                } else {
                    DEFAULT_UNDERHAND_THROW_MPS
                };
                (raw_dir, s)
            };
            let vel = dir * speed;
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
                dir,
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
    let norm = if surface_normal.is_finite() && surface_normal.length_squared() > 1e-8 {
        surface_normal.normalize()
    } else {
        Vec3::Y
    };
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
                (is_alive, occ.is_some(), slot_ok, pos)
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
                detonate_grenade(
                    g.id,
                    g.thrower_entity,
                    g.thrower_net_id,
                    g.team_id,
                    &g.grenade_id,
                    g.pos,
                    g.vel,
                    g.last_surface_normal,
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

#[derive(Clone, Copy)]
struct GrenadeSurfaceMaterial {
    restitution: f32,
    friction: f32,
}

fn block_surface_material(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    voxel: [i32; 3],
) -> GrenadeSurfaceMaterial {
    let Ok(state) = view.block(BlockPos::new(voxel[0], voxel[1], voxel[2])) else {
        return GrenadeSurfaceMaterial {
            restitution: GRENADE_RESTITUTION,
            friction: GRENADE_FRICTION_HARD,
        };
    };
    let Some(owner) = blocks.0.owner(state) else {
        return GrenadeSurfaceMaterial {
            restitution: GRENADE_RESTITUTION,
            friction: GRENADE_FRICTION_HARD,
        };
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
        GrenadeSurfaceMaterial {
            restitution: GRENADE_RESTITUTION_SOFT,
            friction: GRENADE_FRICTION_SOFT,
        }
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
        GrenadeSurfaceMaterial {
            restitution: GRENADE_RESTITUTION_MEDIUM,
            friction: GRENADE_FRICTION_MEDIUM,
        }
    } else {
        GrenadeSurfaceMaterial {
            restitution: GRENADE_RESTITUTION,
            friction: GRENADE_FRICTION_HARD,
        }
    }
}

/// Computes realistic heavy cast-iron grenade rebound velocity with surface-dependent restitution,
/// successive-impact energy loss, grazing spin transfer, and subtle irregular-body tumble deflection.
pub(crate) fn compute_grenade_bounce_velocity(
    vel: Vec3,
    normal: Vec3,
    restitution: f32,
    friction: f32,
    bounce_count: u8,
    grenade_id: u32,
) -> Vec3 {
    let v_n = vel.dot(normal);
    if v_n >= 0.0 {
        return vel;
    }
    let impact_vn = -v_n;
    let v_t = vel - normal * v_n;
    // Heavy steel casing loses vertical rebound energy rapidly across successive bounces and shallow grazing hits.
    let repeat_decay = (1.0 - 0.18 * f32::from(bounce_count.min(4))).clamp(0.32, 1.0);
    let low_speed_damp = (impact_vn / 2.2).clamp(0.35, 1.0);
    let eff_restitution = (restitution * repeat_decay * low_speed_damp).clamp(0.04, 0.30);

    // Extra tangential scrub on steep floor hits (cast-iron ribs/fuse dig into the surface).
    let steep_ratio = (impact_vn / vel.length().max(0.1)).clamp(0.0, 1.0);
    let eff_friction = (friction + 0.12 * steep_ratio).clamp(0.15, 0.85);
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
    out
}

struct BounceSurfaceHit {
    dist: f64,
    normal: Vec3,
    restitution: f32,
    friction: f32,
    voxel: Option<[i32; 3]>,
}

fn ray_aabb_hit_with_normal(
    origin: DVec3,
    dir: DVec3,
    bmin: DVec3,
    bmax: DVec3,
    max_dist: f64,
) -> Option<(f64, Vec3)> {
    let mut tmin = 0.0_f64;
    let mut tmax = max_dist;
    let mut hit_normal = Vec3::Y;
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
            hit_normal = n;
        }
        tmax = tmax.min(t2);
        if tmin > tmax {
            return None;
        }
    }
    Some((tmin, hit_normal))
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
                    restitution: mat.restitution,
                    friction: mat.friction,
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
                        restitution: mat.restitution,
                        friction: mat.friction,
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
    // Check water immersion (strong hydrodynamic drag + sinking buoyancy + entry splash event).
    let water_now = view
        .zip(blocks)
        .is_some_and(|(dv, b)| is_water_voxel(dv, b, g.pos));
    if water_now && !g.in_water {
        g.in_water = true;
        g.vel *= 0.36;
        g.vel.y = g.vel.y.max(-2.6);
        emit_grenade_event(
            packets,
            sessions,
            g.id,
            g.thrower_net_id,
            &g.grenade_id,
            GRENADE_EVENT_BOUNCE,
            g.pos,
            g.vel,
            Vec3::Y,
            g.remaining_fuze_s,
        );
        emit_grenade_bounce_sound(acoustic_bus.as_deref_mut(), g);
    } else if !water_now {
        g.in_water = false;
    }

    if g.resting {
        let support_hit = view.zip(blocks).and_then(|(dv, b)| {
            raycast_subvoxel_grenade(dv, b, tick_broken, g.pos, DVec3::NEG_Y, 0.08)
        });
        if let Some(mat) = support_hit {
            // Realistic ribbed cast-iron rolling friction + Coulomb stop so grenades settle cleanly.
            let damp = (1.0 - mat.friction * 0.65).clamp(0.25, 0.85);
            g.vel.x *= damp;
            g.vel.z *= damp;
            g.vel.y = 0.0;
            let horiz_spd = g.vel.x.hypot(g.vel.z);
            let coulomb_decel = (1.8 + mat.friction * 3.8) * dt;
            if horiz_spd <= coulomb_decel || horiz_spd <= 0.08 {
                if horiz_spd > 0.0 {
                    g.vel = Vec3::ZERO;
                    emit_grenade_event(
                        packets,
                        sessions,
                        g.id,
                        g.thrower_net_id,
                        &g.grenade_id,
                        GRENADE_EVENT_BOUNCE,
                        g.pos,
                        Vec3::ZERO,
                        Vec3::Y,
                        g.remaining_fuze_s,
                    );
                }
                return;
            }
            let scale = (horiz_spd - coulomb_decel) / horiz_spd;
            g.vel.x *= scale;
            g.vel.z *= scale;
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
        let drag = -eff_drag * speed * g.vel;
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

        let mut best_hit: Option<BounceSurfaceHit> = None;

        if let Some((dv, b)) = view.zip(blocks)
            && let Some(vh) = raycast_subvoxel_grenade(dv, b, tick_broken, g.pos, seg_dir, seg_len)
        {
            best_hit = Some(vh);
        }

        let veh_max_dist = seg_len + GRENADE_RADIUS_M;
        for (spec, geo, bones, veh_pos) in cached_vehicles {
            if veh_pos.distance_squared(g.pos) > 144.0 {
                continue;
            }
            if let Some(mut vh) =
                raycast_vehicle_bounce_surface(spec, geo, bones, g.pos, seg_dir, veh_max_dist)
            {
                vh.dist = (vh.dist - GRENADE_RADIUS_M).max(0.0);
                if best_hit.as_ref().is_none_or(|b| vh.dist < b.dist) {
                    best_hit = Some(vh);
                }
            }
        }

        let Some(hit) = best_hit else {
            g.pos += seg.as_dvec3();
            g.vel += accel * rem_dt;
            g.resting = false;
            break;
        };

        let travel = hit.dist.max(0.0);
        let frac = (travel / seg_len).clamp(0.0, 1.0) as f32;
        g.pos += seg_dir * travel + hit.normal.as_dvec3() * 0.002;
        g.vel += accel * (rem_dt * frac);

        // Shatter glass blocks and window panes on grenade impact (>= 2.6 m/s) so thrown
        // grenades smash cleanly through windows instead of bouncing off like concrete!
        if let (Some(vpos), Some(dv), Some(b)) = (hit.voxel, view, blocks)
            && g.vel.length() >= 2.6
            && let Ok(sid) = dv.block(BlockPos::new(vpos[0], vpos[1], vpos[2]))
            && let Some(owner) = b.0.owner(sid)
            && owner.identifier.as_str().contains("glass")
        {
            let is_pane = owner.identifier.as_str().contains("pane");
            tick_broken.insert(vpos);
            shattered_glass.push(vpos);
            g.vel *= if is_pane { 0.85 } else { 0.72 };
            g.pos += seg_dir * 0.08;
            emit_grenade_event(
                packets,
                sessions,
                g.id,
                g.thrower_net_id,
                &g.grenade_id,
                GRENADE_EVENT_BOUNCE,
                g.pos,
                g.vel,
                hit.normal,
                g.remaining_fuze_s,
            );
            emit_grenade_bounce_sound(acoustic_bus.as_deref_mut(), g);
            rem_dt *= (1.0 - frac).max(0.0);
            continue;
        }

        let v_n = g.vel.dot(hit.normal);
        if v_n < 0.0 {
            let impact_vn = -v_n;
            g.vel = compute_grenade_bounce_velocity(
                g.vel,
                hit.normal,
                hit.restitution,
                hit.friction,
                g.bounce_count,
                g.id,
            );
            g.bounce_count = g.bounce_count.saturating_add(1);
            g.last_surface_normal = hit.normal;

            // Settle onto floor cleanly once post-bounce upward velocity is small (< 1.15 m/s, ~6 cm hop)
            // instead of bouncing repeatedly like a rubber ball.
            let settled_now = hit.normal.y > 0.7 && g.vel.y.abs() < 1.15;
            if settled_now {
                g.resting = true;
                g.vel.y = 0.0;
            }
            if impact_vn > GRENADE_BOUNCE_EVENT_MIN_VN_MPS || settled_now {
                emit_grenade_event(
                    packets,
                    sessions,
                    g.id,
                    g.thrower_net_id,
                    &g.grenade_id,
                    GRENADE_EVENT_BOUNCE,
                    g.pos,
                    g.vel,
                    hit.normal,
                    g.remaining_fuze_s,
                );
                emit_grenade_bounce_sound(acoustic_bus.as_deref_mut(), g);
            }
            if settled_now {
                break;
            }
        }
        rem_dt *= (1.0 - frac).max(0.0);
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
                restitution: GRENADE_RESTITUTION,
                friction: GRENADE_FRICTION_HARD,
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
                        restitution: GRENADE_RESTITUTION,
                        friction: GRENADE_FRICTION_HARD,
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
        assert_eq!(m67.fragments.as_ref().map(|f| f.ground_count), Some(55));

        let f1 = cat.get(ITEM_ID_F1_FRAG_GRENADE).expect("F-1 loaded");
        assert_eq!(f1.fuze_time_s, Some(3.8));
        assert_eq!(f1.fragments.as_ref().map(|f| f.ground_count), Some(72));
        assert!(!f1.is_smoke);

        let smoke = cat
            .get(ITEM_ID_RDG2_SMOKE_GRENADE)
            .expect("RDG-2 smoke grenade loaded");
        assert_eq!(smoke.fuze_time_s, Some(SMOKE_GRENADE_FUZE_S));
        assert!(smoke.is_smoke);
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
        assert!(lofted.y > 0.08 && lofted.y < 0.10);
        assert!(lofted.z < -0.99);

        let straight_up = apply_throw_loft(Vec3::Y, GRENADE_HIGH_THROW_LOFT_RAD);
        assert!((straight_up - Vec3::Y).length() < 1e-5);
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

        assert!(
            soft_out.y < hard_out.y * 0.5,
            "soft dirt/grass must absorb far more rebound than concrete/steel: soft={} hard={}",
            soft_out.y,
            hard_out.y
        );
        assert!(
            hard_out.y < 1.1,
            "even hard steel/concrete bounce must feel heavy (no rubber-ball rebound), got {}",
            hard_out.y
        );
        assert!(soft_out.x < hard_out.x, "soft ground must slow horizontal roll faster");
        assert!(
            second_hard.y < hard_out.y,
            "successive bounces must dissipate vertical energy"
        );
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
}
