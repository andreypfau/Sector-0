use std::collections::HashMap;

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{MessageCursor, MessageWriter, Messages};
use bevy_ecs::query::With;
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_ecs::system::{Commands, Local, Query, Res, ResMut, SystemParam};
use mcrs_minecraft_block::definition::{BlockEntry, Blocks};
use mcrs_minecraft_core::Direction;
use mcrs_minecraft_engine_block::{BlockBreakSet, UseItemOnRequest, in_reach};
use mcrs_minecraft_engine_item::{Selected, Slots};
use mcrs_minecraft_engine_shared::{BlockActionAck, OutboundPlayerPacket, PacketPayload, to};
use mcrs_minecraft_engine_world::block_update::BlockSetRequest;
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::InDimension;
use mcrs_minecraft_engine_world::world::storage::view::{DimensionView, WorldView};
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_item_component::CustomData;
use mcrs_minecraft_item_table::ItemTable;
use mcrs_minecraft_pose::Pose;
use mcrs_minecraft_protocol_game::Hand;
use mcrs_minecraft_protocol_game::clientbound::{
    ClientboundLevelEvent, ClientboundSystemChatPacket,
};
use mcrs_minecraft_simulation::BlockUpdateFlags;
use mcrs_minecraft_text::{RawText, Text};
use mcrs_minecraft_vanilla_inventory::VanillaInventoryRequests;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, BlockStateId};

use crate::add_dimension_scoped_plugin;
use crate::equipment_items::EquipmentRequestSource;
use crate::intel_plugin::TEAM_FRIENDLY;
use crate::medical_items::refill_canteen_slot;
use crate::npc_plugin::{AiAcousticBus, AiSoundEvent, AiSoundKind};

const INTERACT_REACH_M: f64 = 6.0;
const INTERACT_SOUND_RANGE_SQ: f64 = 48.0 * 48.0;
pub const DOOR_TOGGLE_SOUND_RANGE_M: f32 = 16.0;
const OFF_HAND_SLOT: usize = 40;
const FIXED_TICK_DT_S: f32 = 0.05;
const WOOD_BUTTON_HOLD_S: f32 = 1.5;
const STONE_BUTTON_HOLD_S: f32 = 1.0;

// Standard vanilla Minecraft LevelEvent IDs for doors, trapdoors, fence gates & mechanisms.
const LEVEL_EVENT_CLICK_ON: i32 = 1000;
const LEVEL_EVENT_CLICK_OFF: i32 = 1001;
const LEVEL_EVENT_IRON_DOOR_OPEN: i32 = 1005;
const LEVEL_EVENT_WOOD_DOOR_OPEN: i32 = 1006;
const LEVEL_EVENT_WOOD_TRAPDOOR_OPEN: i32 = 1007;
const LEVEL_EVENT_FENCE_GATE_OPEN: i32 = 1008;
const LEVEL_EVENT_IRON_DOOR_CLOSE: i32 = 1011;
const LEVEL_EVENT_WOOD_DOOR_CLOSE: i32 = 1012;
const LEVEL_EVENT_WOOD_TRAPDOOR_CLOSE: i32 = 1013;
const LEVEL_EVENT_FENCE_GATE_CLOSE: i32 = 1014;
const LEVEL_EVENT_IRON_TRAPDOOR_CLOSE: i32 = 1036;
const LEVEL_EVENT_IRON_TRAPDOOR_OPEN: i32 = 1037;

pub(crate) fn door_sound_event(path: &str, open: bool) -> i32 {
    if path == "iron_door" || path.contains("copper_door") {
        if open { LEVEL_EVENT_IRON_DOOR_OPEN } else { LEVEL_EVENT_IRON_DOOR_CLOSE }
    } else if open {
        LEVEL_EVENT_WOOD_DOOR_OPEN
    } else {
        LEVEL_EVENT_WOOD_DOOR_CLOSE
    }
}

pub(crate) fn trapdoor_sound_event(path: &str, open: bool) -> i32 {
    if path == "iron_trapdoor" || path.contains("copper_trapdoor") {
        if open { LEVEL_EVENT_IRON_TRAPDOOR_OPEN } else { LEVEL_EVENT_IRON_TRAPDOOR_CLOSE }
    } else if open {
        LEVEL_EVENT_WOOD_TRAPDOOR_OPEN
    } else {
        LEVEL_EVENT_WOOD_TRAPDOOR_CLOSE
    }
}

fn is_door_or_gate_sound_event(effect: i32) -> bool {
    matches!(
        effect,
        LEVEL_EVENT_IRON_DOOR_OPEN
            | LEVEL_EVENT_WOOD_DOOR_OPEN
            | LEVEL_EVENT_WOOD_TRAPDOOR_OPEN
            | LEVEL_EVENT_FENCE_GATE_OPEN
            | LEVEL_EVENT_IRON_DOOR_CLOSE
            | LEVEL_EVENT_WOOD_DOOR_CLOSE
            | LEVEL_EVENT_WOOD_TRAPDOOR_CLOSE
            | LEVEL_EVENT_FENCE_GATE_CLOSE
            | LEVEL_EVENT_IRON_TRAPDOOR_CLOSE
            | LEVEL_EVENT_IRON_TRAPDOOR_OPEN
    )
}

fn send_level_event_if_in_range(
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    session: PlayerSession,
    listener_pos: [f64; 3],
    pos: BlockPos,
    effect: i32,
) {
    let dx = listener_pos[0] - (f64::from(pos.x) + 0.5);
    let dy = listener_pos[1] - (f64::from(pos.y) + 0.5);
    let dz = listener_pos[2] - (f64::from(pos.z) + 0.5);
    if dx * dx + dy * dy + dz * dz <= INTERACT_SOUND_RANGE_SQ {
        packets.write(to(
            session,
            PacketPayload::LevelEvent(ClientboundLevelEvent {
                effect,
                pos,
                effect_data: 0,
                global: false,
            }),
        ));
    }
}

fn broadcast_level_event(
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    listeners: &[(PlayerSession, Entity, [f64; 3])],
    dimension: Entity,
    pos: BlockPos,
    effect: i32,
) {
    for &(session, dim, p) in listeners {
        if dim != dimension {
            continue;
        }
        send_level_event_if_in_range(packets, session, p, pos, effect);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DoorIntegrity {
    pub hp: f32,
    pub latch_hp: f32,
    pub is_metal: bool,
}

#[derive(Resource, Default, Debug)]
pub struct DoorIntegrityMap(pub HashMap<BlockPos, DoorIntegrity>);

#[derive(Debug, Clone)]
struct PendingButtonRelease {
    dimension: Entity,
    pos: BlockPos,
    remaining_s: f32,
}

#[derive(Resource, Default)]
struct PendingButtonReleases {
    entries: Vec<PendingButtonRelease>,
}

#[derive(Clone, Default)]
pub struct Sector0BlockInteractPlugin;

impl Plugin for Sector0BlockInteractPlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, Self, |sub_app| {
            sub_app.init_resource::<PendingButtonReleases>();
            sub_app.init_resource::<DoorIntegrityMap>();
            sub_app.add_systems(
                FixedUpdate,
                (
                    // Runs in BlockBreakSet so consumed clicks are stripped before BlockPlacePlugin::place_blocks.
                    handle_block_interactions
                        .in_set(TickSet::ClientInput)
                        .in_set(BlockBreakSet),
                    tick_pending_button_releases.in_set(TickSet::ClientInput),
                ),
            );
        });
    }
}

fn is_openable_door_name(path: &str) -> bool {
    (path.ends_with("_door") && path != "iron_door") || path.ends_with("_fence_gate")
}

/// Pure read-only door/gate classifier for parallel NPC navigation: returns
/// `Some(is_currently_open)` for hand-openable wooden/copper doors and fence gates
/// (explicitly skipping `iron_door` and trapdoors), or `None` for all other blocks.
#[must_use]
pub(crate) fn is_openable_door_block(blocks: &Blocks, state_id: BlockStateId) -> Option<bool> {
    if state_id == BlockStateId::AIR {
        return None;
    }
    let entry = blocks.0.owner(state_id)?;
    if !is_openable_door_name(entry.identifier.path()) {
        return None;
    }
    entry
        .value_of(state_id, "open")
        .map(|v| v.renders_to("true"))
}

pub fn is_interactive_block_name(path: &str) -> bool {
    (path.ends_with("_door") && path != "iron_door")
        || (path.ends_with("_trapdoor") && path != "iron_trapdoor")
        || path.ends_with("_fence_gate")
        || path == "lever"
        || path.ends_with("_button")
        || path == "repeater"
        || path == "comparator"
        || path == "daylight_detector"
        || path == "note_block"
        || path.ends_with("copper_bulb")
}

fn prop_is_true(entry: &BlockEntry, state: BlockStateId, prop: &str) -> bool {
    entry
        .value_of(state, prop)
        .is_some_and(|v| v.renders_to("true"))
}

fn prop_text(entry: &BlockEntry, state: BlockStateId, prop: &str) -> Option<String> {
    entry.value_of(state, prop).map(|v| v.to_text())
}

fn prop_int(entry: &BlockEntry, state: BlockStateId, prop: &str) -> Option<i32> {
    entry
        .value_of(state, prop)
        .and_then(|v| v.to_text().parse::<i32>().ok())
}

#[must_use]
pub(crate) fn door_lower_pos(entry: &BlockEntry, state: BlockStateId, pos: BlockPos) -> BlockPos {
    if prop_text(entry, state, "half").as_deref() == Some("upper") {
        BlockPos::new(pos.x, pos.y - 1, pos.z)
    } else {
        pos
    }
}

#[must_use]
pub(crate) fn door_default_integrity(path: &str) -> DoorIntegrity {
    let path = path.rsplit_once(':').map_or(path, |(_, bare)| bare);
    if path == "iron_door" || path.contains("copper_door") {
        DoorIntegrity {
            hp: 450.0,
            latch_hp: 140.0,
            is_metal: true,
        }
    } else if path == "iron_trapdoor" || path.contains("copper_trapdoor") {
        DoorIntegrity {
            hp: 320.0,
            latch_hp: 110.0,
            is_metal: true,
        }
    } else if path.ends_with("_door") {
        DoorIntegrity {
            hp: 135.0,
            latch_hp: 52.0,
            is_metal: false,
        }
    } else {
        DoorIntegrity {
            hp: 90.0,
            latch_hp: 38.0,
            is_metal: false,
        }
    }
}

#[must_use]
pub(crate) fn is_door_latch_hit(
    entry: &BlockEntry,
    state: BlockStateId,
    lower_pos: BlockPos,
    hit_pos: glam::DVec3,
) -> bool {
    if !hit_pos.is_finite() {
        return false;
    }
    const LATCH_RADIUS_M: f64 = 0.34;
    const HALF_THICK: f64 = 0.09375;

    let base_x = f64::from(lower_pos.x);
    let base_y = f64::from(lower_pos.y);
    let base_z = f64::from(lower_pos.z);

    let (fx, fz) = match prop_text(entry, state, "facing").as_deref() {
        Some("north") => (0.0_f64, -1.0_f64),
        Some("south") => (0.0_f64, 1.0_f64),
        Some("east") => (1.0_f64, 0.0_f64),
        Some("west") => (-1.0_f64, 0.0_f64),
        _ => return false,
    };
    let open = prop_is_true(entry, state, "open");

    if let Some(hinge) = prop_text(entry, state, "hinge") {
        if hit_pos.y < base_y + 0.65 || hit_pos.y > base_y + 1.28 {
            return false;
        }
        // Right vector when looking along `facing`: `fwd x up = (-fz, 0, fx)`.
        let (rx, rz) = (-fz, fx);
        let hinge_sign = if hinge == "right" { 1.0_f64 } else { -1.0_f64 };
        let inset = 0.5 - HALF_THICK;
        let (leaf_cx, leaf_cz, leaf_dx, leaf_dz) = if open {
            (
                0.5 + rx * (hinge_sign * inset),
                0.5 + rz * (hinge_sign * inset),
                fx,
                fz,
            )
        } else {
            (
                0.5 - fx * inset,
                0.5 - fz * inset,
                -hinge_sign * rx,
                -hinge_sign * rz,
            )
        };
        let hinge_x = base_x + leaf_cx - leaf_dx * 0.5;
        let hinge_z = base_z + leaf_cz - leaf_dz * 0.5;
        let along = (hit_pos.x - hinge_x) * leaf_dx + (hit_pos.z - hinge_z) * leaf_dz;
        if !(0.60 - 1e-4..=1.0 + 1e-4).contains(&along) {
            return false;
        }
        let latch_anchor = glam::DVec3::new(
            hinge_x + leaf_dx * 0.8125,
            base_y + 0.965,
            hinge_z + leaf_dz * 0.8125,
        );
        return hit_pos.distance_squared(latch_anchor) <= LATCH_RADIUS_M * LATCH_RADIUS_M;
    }

    // Trapdoors and fence gates have no `hinge` property: check within 0.34 m of center/front latch.
    let path = entry.identifier.path();
    let latch_anchor = if path.ends_with("_trapdoor") {
        if open {
            let inset = 0.5 - HALF_THICK;
            glam::DVec3::new(
                base_x + 0.5 - fx * inset,
                base_y + 0.5,
                base_z + 0.5 - fz * inset,
            )
        } else {
            let y_off = if prop_text(entry, state, "half").as_deref() == Some("top") {
                1.0 - HALF_THICK
            } else {
                HALF_THICK
            };
            glam::DVec3::new(
                base_x + 0.5 + fx * 0.32,
                base_y + y_off,
                base_z + 0.5 + fz * 0.32,
            )
        }
    } else {
        glam::DVec3::new(base_x + 0.5, base_y + 0.55, base_z + 0.5)
    };
    hit_pos.distance_squared(latch_anchor) <= LATCH_RADIUS_M * LATCH_RADIUS_M
}

fn aligned_gate_facing(
    entry: &BlockEntry,
    state: BlockStateId,
    player_x: f64,
    player_z: f64,
    pos: BlockPos,
) -> Option<&'static str> {
    let cur = prop_text(entry, state, "facing")?;
    let dx = player_x - (f64::from(pos.x) + 0.5);
    let dz = player_z - (f64::from(pos.z) + 0.5);
    match cur.as_str() {
        "north" | "south" => Some(if dz >= 0.0 { "north" } else { "south" }),
        "east" | "west" => Some(if dx >= 0.0 { "west" } else { "east" }),
        _ => None,
    }
}

fn queue_block_set(
    sets: &mut MessageWriter<BlockSetRequest>,
    dimension: Entity,
    pos: BlockPos,
    new_state: BlockStateId,
) {
    sets.write(BlockSetRequest {
        dimension,
        pos,
        new_state,
        flags: BlockUpdateFlags::CLIENTS,
        recursion_left: 0,
    });
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn toggle_door_pair(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    dimension: Entity,
    pos: BlockPos,
    state: BlockStateId,
    entry: &BlockEntry,
    target_open: bool,
    sets: &mut MessageWriter<BlockSetRequest>,
) -> bool {
    let open_txt = if target_open { "true" } else { "false" };
    let Some(next_state) = entry.with_text(state, "open", open_txt) else {
        return false;
    };
    queue_block_set(sets, dimension, pos, next_state);

    let pair_pos = match prop_text(entry, state, "half").as_deref() {
        Some("lower") => Some(BlockPos::new(pos.x, pos.y + 1, pos.z)),
        Some("upper") => Some(BlockPos::new(pos.x, pos.y - 1, pos.z)),
        _ => None,
    };
    if let Some(other_pos) = pair_pos
        && let Ok(other_state) = view.block(other_pos)
        && let Some(other_entry) = blocks.0.owner(other_state)
        && other_entry.identifier == entry.identifier
        && let Some(other_next) = other_entry.with_text(other_state, "open", open_txt)
    {
        queue_block_set(sets, dimension, other_pos, other_next);
    }
    true
}

/// Strictly idempotent NPC door/gate opener: if the block at `door_pos` is a closed
/// hand-openable wooden/copper door or fence gate (explicitly skipping iron doors/trapdoors),
/// opens it (`open = true`, syncing both halves for doors), broadcasts the block update and
/// level sound event to nearby players, and emits `AiSoundKind::DoorToggle` (`16 m`) on
/// `acoustic_bus`. Returns `false` if already open or not an openable door/gate.
#[allow(clippy::too_many_arguments)]
pub(crate) fn npc_ensure_door_open(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    dimension: Entity,
    door_pos: BlockPos,
    npc_pos: glam::DVec3,
    npc_team_id: Option<u8>,
    npc_entity: Option<Entity>,
    listeners: &[(PlayerSession, glam::DVec3)],
    sets: &mut MessageWriter<BlockSetRequest>,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    acoustic_bus: Option<&mut AiAcousticBus>,
) -> bool {
    let Ok(state) = view.block(door_pos) else {
        return false;
    };
    if state == BlockStateId::AIR {
        return false;
    }
    let Some(entry) = blocks.0.owner(state) else {
        return false;
    };
    let path = entry.identifier.path();
    if !is_openable_door_name(path) {
        return false;
    }
    // Strictly idempotent: never accidentally close an already-open door/gate.
    let Some(is_open) = entry.value_of(state, "open").map(|v| v.renders_to("true")) else {
        return false;
    };
    if is_open {
        return false;
    }

    let effect = if path.ends_with("_door") && path != "iron_door" {
        if !toggle_door_pair(view, blocks, dimension, door_pos, state, entry, true, sets) {
            return false;
        }
        door_sound_event(path, true)
    } else if path.ends_with("_fence_gate") {
        let Some(mut next_state) = entry.with_text(state, "open", "true") else {
            return false;
        };
        if npc_pos.is_finite()
            && let Some(facing) =
                aligned_gate_facing(entry, next_state, npc_pos.x, npc_pos.z, door_pos)
            && let Some(aligned) = entry.with_text(next_state, "facing", facing)
        {
            next_state = aligned;
        }
        queue_block_set(sets, dimension, door_pos, next_state);
        LEVEL_EVENT_FENCE_GATE_OPEN
    } else {
        return false;
    };

    for &(session, p) in listeners {
        if p.is_finite() {
            send_level_event_if_in_range(packets, session, p.to_array(), door_pos, effect);
        }
    }
    if let Some(bus) = acoustic_bus {
        bus.push_sound(AiSoundEvent {
            pos: glam::DVec3::new(
                f64::from(door_pos.x) + 0.5,
                f64::from(door_pos.y) + 0.5,
                f64::from(door_pos.z) + 0.5,
            ),
            kind: AiSoundKind::DoorToggle,
            source_team_id: npc_team_id,
            source_entity: npc_entity,
            base_range_m: DOOR_TOGGLE_SOUND_RANGE_M,
        });
    }
    true
}

/// Propagates lever/button redstone power to immediately adjacent doors (including iron),
/// trapdoors, fence gates, and redstone lamps so mechanisms work cleanly in maps.
#[allow(clippy::too_many_arguments)]
fn propagate_adjacent_power(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    dimension: Entity,
    source_pos: BlockPos,
    powered: bool,
    sets: &mut MessageWriter<BlockSetRequest>,
    sound_events: &mut Vec<(BlockPos, i32)>,
    mut door_integrity: Option<&mut DoorIntegrityMap>,
) {
    let mut visited: HashMap<BlockPos, ()> = HashMap::new();
    let offsets = [
        (1, 0, 0),
        (-1, 0, 0),
        (0, 1, 0),
        (0, -1, 0),
        (0, 0, 1),
        (0, 0, -1),
        // Also reach one block through the supporting wall for wall-mounted buttons/levers.
        (2, 0, 0),
        (-2, 0, 0),
        (0, 0, 2),
        (0, 0, -2),
        (1, 0, 1),
        (1, 0, -1),
        (-1, 0, 1),
        (-1, 0, -1),
    ];
    let val_txt = if powered { "true" } else { "false" };
    for (dx, dy, dz) in offsets {
        let p = BlockPos::new(source_pos.x + dx, source_pos.y + dy, source_pos.z + dz);
        if visited.contains_key(&p) {
            continue;
        }
        let Ok(st) = view.block(p) else {
            continue;
        };
        if st == BlockStateId::AIR {
            continue;
        }
        let Some(entry) = blocks.0.owner(st) else {
            continue;
        };
        let path = entry.identifier.path();
        if path.ends_with("_door") {
            let pair_y = match prop_text(entry, st, "half").as_deref() {
                Some("lower") => p.y + 1,
                Some("upper") => p.y - 1,
                _ => p.y,
            };
            visited.insert(p, ());
            visited.insert(BlockPos::new(p.x, pair_y, p.z), ());
            if prop_is_true(entry, st, "open") != powered
                && toggle_door_pair(view, blocks, dimension, p, st, entry, powered, sets)
            {
                if let Some(integrity) = door_integrity.as_deref_mut() {
                    integrity.0.remove(&door_lower_pos(entry, st, p));
                }
                sound_events.push((p, door_sound_event(path, powered)));
            }
        } else if path.ends_with("_trapdoor") || path.ends_with("_fence_gate") {
            visited.insert(p, ());
            if prop_is_true(entry, st, "open") != powered
                && let Some(next_st) = entry.with_text(st, "open", val_txt)
            {
                queue_block_set(sets, dimension, p, next_st);
                if let Some(integrity) = door_integrity.as_deref_mut() {
                    integrity.0.remove(&p);
                }
                let ev = if path.ends_with("_trapdoor") {
                    trapdoor_sound_event(path, powered)
                } else if powered {
                    LEVEL_EVENT_FENCE_GATE_OPEN
                } else {
                    LEVEL_EVENT_FENCE_GATE_CLOSE
                };
                sound_events.push((p, ev));
            }
        } else if path == "redstone_lamp" {
            visited.insert(p, ());
            if let Some(next_st) = entry.with_text(st, "lit", val_txt) {
                queue_block_set(sets, dimension, p, next_st);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn try_interact_block(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    dimension: Entity,
    pos: BlockPos,
    player_x: f64,
    player_z: f64,
    sets: &mut MessageWriter<BlockSetRequest>,
    buttons: &mut PendingButtonReleases,
    sound_events: &mut Vec<(BlockPos, i32)>,
    mut door_integrity: Option<&mut DoorIntegrityMap>,
) -> bool {
    let Ok(state) = view.block(pos) else {
        return false;
    };
    if state == BlockStateId::AIR {
        return false;
    }
    let Some(entry) = blocks.0.owner(state) else {
        return false;
    };
    let path = entry.identifier.path();
    if !is_interactive_block_name(path) {
        return false;
    }

    if path.ends_with("_door") && path != "iron_door" {
        let next_open = !prop_is_true(entry, state, "open");
        if toggle_door_pair(view, blocks, dimension, pos, state, entry, next_open, sets) {
            if let Some(integrity) = door_integrity.as_deref_mut() {
                integrity.0.remove(&door_lower_pos(entry, state, pos));
            }
            sound_events.push((pos, door_sound_event(path, next_open)));
            return true;
        }
        return false;
    }

    if path.ends_with("_trapdoor") && path != "iron_trapdoor" {
        let next_open = !prop_is_true(entry, state, "open");
        let txt = if next_open { "true" } else { "false" };
        if let Some(next_state) = entry.with_text(state, "open", txt) {
            queue_block_set(sets, dimension, pos, next_state);
            if let Some(integrity) = door_integrity.as_deref_mut() {
                integrity.0.remove(&pos);
            }
            sound_events.push((pos, trapdoor_sound_event(path, next_open)));
            return true;
        }
        return false;
    }

    if path.ends_with("_fence_gate") {
        let next_open = !prop_is_true(entry, state, "open");
        let txt = if next_open { "true" } else { "false" };
        if let Some(mut next_state) = entry.with_text(state, "open", txt) {
            if next_open
                && let Some(facing) = aligned_gate_facing(entry, next_state, player_x, player_z, pos)
                && let Some(aligned) = entry.with_text(next_state, "facing", facing)
            {
                next_state = aligned;
            }
            queue_block_set(sets, dimension, pos, next_state);
            if let Some(integrity) = door_integrity.as_deref_mut() {
                integrity.0.remove(&pos);
            }
            sound_events.push((
                pos,
                if next_open {
                    LEVEL_EVENT_FENCE_GATE_OPEN
                } else {
                    LEVEL_EVENT_FENCE_GATE_CLOSE
                },
            ));
            return true;
        }
        return false;
    }

    if path == "lever" {
        let next_powered = !prop_is_true(entry, state, "powered");
        let txt = if next_powered { "true" } else { "false" };
        if let Some(next_state) = entry.with_text(state, "powered", txt) {
            queue_block_set(sets, dimension, pos, next_state);
            sound_events.push((
                pos,
                if next_powered {
                    LEVEL_EVENT_CLICK_ON
                } else {
                    LEVEL_EVENT_CLICK_OFF
                },
            ));
            propagate_adjacent_power(
                view,
                blocks,
                dimension,
                pos,
                next_powered,
                sets,
                sound_events,
                door_integrity.as_mut().map(|r| &mut **r),
            );
            return true;
        }
        return false;
    }

    if path.ends_with("_button") {
        if !prop_is_true(entry, state, "powered")
            && let Some(next_state) = entry.with_text(state, "powered", "true")
        {
            queue_block_set(sets, dimension, pos, next_state);
            sound_events.push((pos, LEVEL_EVENT_CLICK_ON));
            propagate_adjacent_power(
                view,
                blocks,
                dimension,
                pos,
                true,
                sets,
                sound_events,
                door_integrity.as_mut().map(|r| &mut **r),
            );
            let hold_s = if path.contains("stone") || path.contains("blackstone") {
                STONE_BUTTON_HOLD_S
            } else {
                WOOD_BUTTON_HOLD_S
            };
            buttons.entries.retain(|e| !(e.dimension == dimension && e.pos == pos));
            buttons.entries.push(PendingButtonRelease {
                dimension,
                pos,
                remaining_s: hold_s,
            });
        }
        return true;
    }

    if path == "repeater" {
        let cur = prop_int(entry, state, "delay").unwrap_or(1);
        let next = if cur >= 4 { 1 } else { cur + 1 };
        let next_txt = next.to_string();
        if let Some(next_state) = entry.with_text(state, "delay", &next_txt) {
            queue_block_set(sets, dimension, pos, next_state);
            sound_events.push((pos, LEVEL_EVENT_CLICK_ON));
            return true;
        }
        return false;
    }

    if path == "comparator" {
        let next_mode = match prop_text(entry, state, "mode").as_deref() {
            Some("subtract") => "compare",
            _ => "subtract",
        };
        if let Some(next_state) = entry.with_text(state, "mode", next_mode) {
            queue_block_set(sets, dimension, pos, next_state);
            sound_events.push((pos, LEVEL_EVENT_CLICK_ON));
            return true;
        }
        return false;
    }

    if path == "daylight_detector" {
        let next_inv = !prop_is_true(entry, state, "inverted");
        let txt = if next_inv { "true" } else { "false" };
        if let Some(next_state) = entry.with_text(state, "inverted", txt) {
            queue_block_set(sets, dimension, pos, next_state);
            sound_events.push((pos, LEVEL_EVENT_CLICK_ON));
            return true;
        }
        return false;
    }

    if path == "note_block" {
        let cur = prop_int(entry, state, "note").unwrap_or(0);
        let next_txt = ((cur + 1) % 25).to_string();
        if let Some(next_state) = entry.with_text(state, "note", &next_txt) {
            queue_block_set(sets, dimension, pos, next_state);
            sound_events.push((pos, LEVEL_EVENT_CLICK_ON));
            return true;
        }
        return false;
    }

    if path.ends_with("copper_bulb") {
        let next_lit = !prop_is_true(entry, state, "lit");
        let txt = if next_lit { "true" } else { "false" };
        if let Some(next_state) = entry.with_text(state, "lit", txt) {
            queue_block_set(sets, dimension, pos, next_state);
            sound_events.push((
                pos,
                if next_lit {
                    LEVEL_EVENT_CLICK_ON
                } else {
                    LEVEL_EVENT_CLICK_OFF
                },
            ));
            return true;
        }
        return false;
    }

    false
}

/// Returns `true` when `state_id` is water, a bubble column, a water cauldron, or waterlogged.
#[must_use]
pub(crate) fn is_water_source_block(blocks: &Blocks, state_id: BlockStateId) -> bool {
    if state_id == BlockStateId::AIR {
        return false;
    }
    let Some(entry) = blocks.0.owner(state_id) else {
        return false;
    };
    let path = entry.identifier.path();
    path == "water"
        || path == "bubble_column"
        || path == "water_cauldron"
        || prop_is_true(entry, state_id, "waterlogged")
}

fn can_refill_canteen_at(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    block_pos: BlockPos,
    face: Direction,
    player_pos: bevy_math::DVec3,
) -> bool {
    let n = face.normal();
    let adjacent = BlockPos::new(block_pos.x + n.x, block_pos.y + n.y, block_pos.z + n.z);
    if view
        .block(block_pos)
        .ok()
        .is_some_and(|st| is_water_source_block(blocks, st))
        || view
            .block(adjacent)
            .ok()
            .is_some_and(|st| is_water_source_block(blocks, st))
    {
        return true;
    }
    if !player_pos.is_finite() {
        return false;
    }
    let px = player_pos.x.floor() as i32;
    let pz = player_pos.z.floor() as i32;
    let feet_y = player_pos.y.floor() as i32;
    let body_y = (player_pos.y + 0.9).floor() as i32;
    [BlockPos::new(px, feet_y, pz), BlockPos::new(px, body_y, pz)]
        .into_iter()
        .any(|p| {
            view.block(p)
                .ok()
                .is_some_and(|st| is_water_source_block(blocks, st))
        })
}

#[derive(SystemParam)]
struct CanteenRefillResources<'w> {
    table: Option<Res<'w, ItemTable>>,
    vanilla_requests: Option<Res<'w, VanillaInventoryRequests>>,
    fallback_source: Option<Res<'w, EquipmentRequestSource>>,
}

type InteractPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Owner,
        &'static PlayerGameMode,
        &'static InDimension,
        &'static Transform,
        Option<&'static Pose>,
        Option<&'static Slots>,
        Option<&'static Selected>,
    ),
    With<Player>,
>;

#[allow(clippy::too_many_arguments)]
fn handle_block_interactions(
    mut requests: ResMut<Messages<UseItemOnRequest>>,
    mut cursor: Local<MessageCursor<UseItemOnRequest>>,
    players: InteractPlayerQuery,
    custom_data_q: Query<&CustomData>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    mut sets: MessageWriter<BlockSetRequest>,
    mut acks: MessageWriter<BlockActionAck>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
    mut buttons: ResMut<PendingButtonReleases>,
    mut acoustic_bus: Option<ResMut<AiAcousticBus>>,
    mut door_integrity: Option<ResMut<DoorIntegrityMap>>,
    refill_res: CanteenRefillResources,
    mut commands: Commands,
) {
    let unread: Vec<UseItemOnRequest> = cursor.read(&requests).copied().collect();
    if unread.is_empty() {
        return;
    }
    let Some(blocks) = blocks.as_deref() else {
        return;
    };

    let listeners: Vec<(PlayerSession, Entity, [f64; 3])> = players
        .iter()
        .map(|(owner, _, dim, tf, _, _, _)| (owner.0, dim.0, tf.translation.to_array()))
        .collect();
    let mut sound_events: Vec<(BlockPos, i32)> = Vec::new();
    let mut kept: Vec<UseItemOnRequest> = Vec::with_capacity(unread.len());
    let mut consumed_any = false;

    for req in unread {
        if req.sequence.0 < 0 {
            kept.push(req);
            continue;
        }
        let Ok((owner, gm, in_dim, tf, pose, slots, selected)) = players.get(req.entity) else {
            kept.push(req);
            continue;
        };
        if gm.0 == GameMode::Spectator {
            kept.push(req);
            continue;
        }

        // Sneaking with a vanilla placeable block bypasses block activation so players can place
        // blocks on doors/levers, but Sector-0 firearms/gear still open doors while crouched.
        let crouching = matches!(pose, Some(Pose::Crouching));
        let hand_has_vanilla_item = slots.is_some_and(|s| {
            let slot_idx = match req.hand {
                Hand::Main => selected.map_or(0, |sel| usize::from(sel.0)),
                Hand::Off => OFF_HAND_SLOT,
            };
            s.get(slot_idx).is_some_and(|item_ent| {
                custom_data_q
                    .get(item_ent)
                    .ok()
                    .and_then(|cd| cd.0.get_string("sector0_item_id"))
                    .is_none()
            })
        });
        if crouching && hand_has_vanilla_item {
            kept.push(req);
            continue;
        }

        let eye_h = match pose {
            Some(Pose::Swimming) => 0.42,
            Some(Pose::Crouching) => 1.27,
            _ => 1.62,
        };
        let eye = bevy_math::DVec3::new(tf.translation.x, tf.translation.y + eye_h, tf.translation.z);
        if !in_reach(eye, req.block_pos, INTERACT_REACH_M) {
            kept.push(req);
            continue;
        }

        let Some(view) = world.get(in_dim.0) else {
            kept.push(req);
            continue;
        };

        // Only act on Main hand; swallow secondary Off hand click on interactive blocks so it never double-toggles or places items.
        sound_events.clear();
        let mut interacted = if req.hand == Hand::Main {
            try_interact_block(
                &view,
                blocks,
                in_dim.0,
                req.block_pos,
                tf.translation.x,
                tf.translation.z,
                &mut sets,
                &mut buttons,
                &mut sound_events,
                door_integrity.as_deref_mut(),
            )
        } else {
            // Swallow secondary OffHand click on interactive blocks so it doesn't double-trigger or place offhand items.
            view.block(req.block_pos)
                .ok()
                .and_then(|st| blocks.0.owner(st))
                .is_some_and(|entry| is_interactive_block_name(entry.identifier.path()))
        };

        // Refill a partially empty or empty `canteen_water` when right-clicking water or standing in water.
        if !interacted
            && req.hand == Hand::Main
            && let Some(slots) = slots
            && let Some(selected) = selected
            && selected.0 < 9
            && can_refill_canteen_at(&view, blocks, req.block_pos, req.face, tf.translation)
            && refill_canteen_slot(
                req.entity,
                u16::from(selected.0),
                slots,
                Some(gm),
                &custom_data_q,
                refill_res.table.as_deref(),
                refill_res.vanilla_requests.is_some(),
                refill_res.fallback_source.as_deref().map(|r| r.0),
                &mut commands,
            )
        {
            interacted = true;
            sound_events.push((req.block_pos, LEVEL_EVENT_CLICK_ON));
            if let Ok(content) = RawText::from_text::<mcrs_minecraft_text::ItemHover>(&Text::from("Canteen refilled (4/4)")) {
                packets.write(to(
                    owner.0,
                    PacketPayload::SystemChat(ClientboundSystemChatPacket {
                        content,
                        overlay: true,
                    }),
                ));
            }
        }

        if interacted {
            consumed_any = true;
            for (spos, ev) in sound_events.drain(..) {
                broadcast_level_event(&mut packets, &listeners, in_dim.0, spos, ev);
                if is_door_or_gate_sound_event(ev)
                    && let Some(bus) = acoustic_bus.as_deref_mut()
                {
                    bus.push_sound(AiSoundEvent {
                        pos: glam::DVec3::new(
                            f64::from(spos.x) + 0.5,
                            f64::from(spos.y) + 0.5,
                            f64::from(spos.z) + 0.5,
                        ),
                        kind: AiSoundKind::DoorToggle,
                        source_team_id: Some(TEAM_FRIENDLY),
                        source_entity: Some(req.entity),
                        base_range_m: DOOR_TOGGLE_SOUND_RANGE_M,
                    });
                }
            }
            acks.write(BlockActionAck {
                session: owner.0,
                sequence: req.sequence.0,
            });
        } else {
            kept.push(req);
        }
    }

    if consumed_any {
        requests.clear();
        requests.write_batch(kept);
        let _ = cursor.read(&requests).count();
    }
}

#[allow(clippy::too_many_arguments)]
fn tick_pending_button_releases(
    mut buttons: ResMut<PendingButtonReleases>,
    players: Query<(&Owner, &InDimension, &Transform), With<Player>>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    mut sets: MessageWriter<BlockSetRequest>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
    mut door_integrity: Option<ResMut<DoorIntegrityMap>>,
) {
    if buttons.entries.is_empty() {
        return;
    }
    let Some(blocks) = blocks.as_deref() else {
        return;
    };
    let listeners: Vec<(PlayerSession, Entity, [f64; 3])> = players
        .iter()
        .map(|(owner, dim, tf)| (owner.0, dim.0, tf.translation.to_array()))
        .collect();
    let mut sound_events: Vec<(BlockPos, i32)> = Vec::new();
    let mut i = 0;
    while i < buttons.entries.len() {
        buttons.entries[i].remaining_s -= FIXED_TICK_DT_S;
        if buttons.entries[i].remaining_s <= 0.0 {
            let entry_rel = buttons.entries.swap_remove(i);
            if let Some(view) = world.get(entry_rel.dimension)
                && let Ok(st) = view.block(entry_rel.pos)
                && let Some(b_entry) = blocks.0.owner(st)
                && b_entry.identifier.path().ends_with("_button")
                && let Some(off_state) = b_entry.with_text(st, "powered", "false")
            {
                sound_events.clear();
                queue_block_set(&mut sets, entry_rel.dimension, entry_rel.pos, off_state);
                sound_events.push((entry_rel.pos, LEVEL_EVENT_CLICK_OFF));
                propagate_adjacent_power(
                    &view,
                    blocks,
                    entry_rel.dimension,
                    entry_rel.pos,
                    false,
                    &mut sets,
                    &mut sound_events,
                    door_integrity.as_deref_mut(),
                );
                for (spos, ev) in sound_events.drain(..) {
                    broadcast_level_event(&mut packets, &listeners, entry_rel.dimension, spos, ev);
                }
            }
        } else {
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interactive_block_name_classifier_covers_doors_trapdoors_gates_and_mechanisms() {
        for ok in [
            "oak_door",
            "spruce_door",
            "copper_door",
            "oak_trapdoor",
            "spruce_trapdoor",
            "exposed_copper_trapdoor",
            "oak_fence_gate",
            "dark_oak_fence_gate",
            "lever",
            "stone_button",
            "oak_button",
            "repeater",
            "comparator",
            "daylight_detector",
            "note_block",
            "copper_bulb",
        ] {
            assert!(
                is_interactive_block_name(ok),
                "{ok} must be recognized as interactive"
            );
        }
        for blocked in ["iron_door", "iron_trapdoor", "stone", "oak_planks", "grass_block"] {
            assert!(
                !is_interactive_block_name(blocked),
                "{blocked} must NOT be manually toggled by hand"
            );
        }
    }

    #[test]
    fn openable_door_name_classifier_allows_wood_doors_and_gates_but_rejects_iron() {
        for ok in ["oak_door", "spruce_door", "copper_door", "oak_fence_gate", "dark_oak_fence_gate"] {
            assert!(is_openable_door_name(ok), "{ok} should be NPC-openable");
        }
        for blocked in ["iron_door", "iron_trapdoor", "oak_trapdoor", "stone", "lever"] {
            assert!(!is_openable_door_name(blocked), "{blocked} must not be NPC-openable");
        }
    }

    #[test]
    fn door_default_integrity_classifies_metal_wood_trapdoors_and_gates() {
        let iron = door_default_integrity("iron_door");
        assert_eq!(
            iron,
            DoorIntegrity {
                hp: 450.0,
                latch_hp: 140.0,
                is_metal: true
            }
        );
        assert_eq!(door_default_integrity("exposed_copper_door"), iron);

        let iron_trap = door_default_integrity("iron_trapdoor");
        assert_eq!(
            iron_trap,
            DoorIntegrity {
                hp: 320.0,
                latch_hp: 110.0,
                is_metal: true
            }
        );
        assert_eq!(door_default_integrity("waxed_copper_trapdoor"), iron_trap);

        assert_eq!(
            door_default_integrity("oak_door"),
            DoorIntegrity {
                hp: 135.0,
                latch_hp: 52.0,
                is_metal: false
            }
        );
        let gate_or_trap = DoorIntegrity {
            hp: 90.0,
            latch_hp: 38.0,
            is_metal: false,
        };
        assert_eq!(door_default_integrity("oak_trapdoor"), gate_or_trap);
        assert_eq!(door_default_integrity("oak_fence_gate"), gate_or_trap);
    }

    #[test]
    fn door_latch_hit_distinguishes_latch_side_from_hinge_and_height_for_closed_and_open_doors() {
        let (blocks, _) = mcrs_minecraft_engine_registries::test_corpus();
        let door_default = blocks.default_state("minecraft:oak_door").unwrap();
        let entry = blocks.0.owner(door_default).unwrap();
        let lower_pos = BlockPos::new(10, 64, 20);

        // Closed north-facing left-hinge door: slab sits on south edge z=0.8125..1.0,
        // hinge at x=0.0 (west), latch/handle near x=0.8125 (east), y=64.965.
        let closed_left = entry
            .with_text(door_default, "facing", "north")
            .and_then(|s| entry.with_text(s, "hinge", "left"))
            .and_then(|s| entry.with_text(s, "open", "false"))
            .and_then(|s| entry.with_text(s, "half", "lower"))
            .unwrap();
        let upper_left = entry.with_text(closed_left, "half", "upper").unwrap();
        assert_eq!(
            door_lower_pos(entry, upper_left, BlockPos::new(10, 65, 20)),
            lower_pos
        );
        assert_eq!(door_lower_pos(entry, closed_left, lower_pos), lower_pos);

        // Direct hit on handle (latch side) must register.
        assert!(is_door_latch_hit(
            entry,
            closed_left,
            lower_pos,
            glam::DVec3::new(10.82, 64.96, 20.82)
        ));
        // Hit on hinge side at same height must NOT register.
        assert!(!is_door_latch_hit(
            entry,
            closed_left,
            lower_pos,
            glam::DVec3::new(10.18, 64.96, 20.82)
        ));
        // Hit on latch X but too low (kickplate) or too high (top panel) must NOT register.
        assert!(!is_door_latch_hit(
            entry,
            closed_left,
            lower_pos,
            glam::DVec3::new(10.82, 64.30, 20.82)
        ));
        assert!(!is_door_latch_hit(
            entry,
            closed_left,
            lower_pos,
            glam::DVec3::new(10.82, 65.50, 20.82)
        ));

        // Flip hinge to right: latch moves to west side (x ~ 10.18), east side is now hinge.
        let closed_right = entry.with_text(closed_left, "hinge", "right").unwrap();
        assert!(is_door_latch_hit(
            entry,
            closed_right,
            lower_pos,
            glam::DVec3::new(10.18, 64.96, 20.82)
        ));
        assert!(!is_door_latch_hit(
            entry,
            closed_right,
            lower_pos,
            glam::DVec3::new(10.82, 64.96, 20.82)
        ));

        // Open north-facing left-hinge door: swings onto west edge (x ~ 10.09), latch near z ~ 20.19.
        let open_left = entry.with_text(closed_left, "open", "true").unwrap();
        assert!(is_door_latch_hit(
            entry,
            open_left,
            lower_pos,
            glam::DVec3::new(10.10, 64.96, 20.19)
        ));
        assert!(!is_door_latch_hit(
            entry,
            open_left,
            lower_pos,
            glam::DVec3::new(10.10, 64.96, 20.85)
        ));

        // Trapdoor without hinge: front/center latch registers, rear hinge edge rejects.
        let trap_default = blocks.default_state("minecraft:oak_trapdoor").unwrap();
        let trap_entry = blocks.0.owner(trap_default).unwrap();
        let trap_closed = trap_entry
            .with_text(trap_default, "facing", "north")
            .and_then(|s| trap_entry.with_text(s, "half", "bottom"))
            .and_then(|s| trap_entry.with_text(s, "open", "false"))
            .unwrap();
        assert!(is_door_latch_hit(
            trap_entry,
            trap_closed,
            lower_pos,
            glam::DVec3::new(10.5, 64.12, 20.15)
        ));
        assert!(!is_door_latch_hit(
            trap_entry,
            trap_closed,
            lower_pos,
            glam::DVec3::new(10.5, 64.12, 20.95)
        ));
    }

    #[test]
    fn water_interact_refills_empty_canteen_to_full_and_leaves_full_canteen_unconsumed() {
        use crate::equipment_items::replace_slot_stack;
        use crate::medical_items::{
            ITEM_ID_CANTEEN_WATER, build_medical_or_provision_stack, read_slot_medical_item,
        };
        use bevy_app::Update;
        use bevy_ecs::system::RunSystemOnce;
        use mcrs_minecraft_engine_item::{ItemAppExt, ItemPlugin};
        use mcrs_minecraft_engine_registries::{test_corpus, test_item_table};
        use mcrs_minecraft_engine_world::palette::{ChunkBlocks, SectionStates};
        use mcrs_minecraft_engine_world::world::dimension::{Dimension, DimensionTypeConfig};
        use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;
        use mcrs_minecraft_protocol::VarInt;
        use mcrs_voxel::{LocalPos, SectionPos};

        let (blocks, _) = test_corpus();
        let water = blocks.default_state("minecraft:water").unwrap();
        let stone = blocks.default_state("minecraft:stone").unwrap();
        let cauldron = blocks.default_state("minecraft:water_cauldron").unwrap();
        assert!(is_water_source_block(blocks, water));
        assert!(is_water_source_block(blocks, cauldron));
        assert!(!is_water_source_block(blocks, stone));

        let mut app = App::new();
        app.add_plugins(ItemPlugin::default().in_schedule(Update));
        let source = app
            .allocate_request_source()
            .expect("allocate request source");
        app.insert_resource(EquipmentRequestSource(source));
        app.insert_resource(test_item_table());
        app.insert_resource(blocks.clone());
        app.init_resource::<PendingButtonReleases>();
        app.add_message::<UseItemOnRequest>();
        app.add_message::<BlockSetRequest>();
        app.add_message::<BlockActionAck>();
        app.add_message::<OutboundPlayerPacket>();
        app.add_systems(FixedUpdate, handle_block_interactions);
        app.finish();
        app.cleanup();

        let mut states = SectionStates::homogeneous(BlockStateId::AIR);
        states.set(LocalPos::new(5, 1, 5), stone);
        states.set(LocalPos::new(5, 2, 5), water);
        let pos = SectionPos::new(0, 0, 0);
        let mut index = SectionIndex::new();
        let section = app.world_mut().spawn_empty().id();
        index.insert(pos, section);
        index.land(pos, section, ChunkBlocks::new(states), None, false);
        let dim = app
            .world_mut()
            .spawn((Dimension, index, DimensionTypeConfig::new(0, 16)))
            .id();

        let session = PlayerSession(7);
        let player = app
            .world_mut()
            .spawn((
                Player,
                Owner(session),
                PlayerGameMode(GameMode::Survival),
                InDimension(dim),
                Transform::from_xyz(5.5, 2.0, 4.2),
                Slots::new(36),
                Selected(0),
            ))
            .id();

        // Give player an empty 0/4 canteen_water in hotbar slot 0.
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<ItemTable>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(player).unwrap();
                    let empty =
                        build_medical_or_provision_stack(ITEM_ID_CANTEEN_WATER, 0, &table).unwrap();
                    assert!(replace_slot_stack(
                        player,
                        0,
                        Some((empty, 1)),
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

        // Right-clicking the riverbed stone under water (face = Up -> adjacent is water) refills 0/4 -> 4/4.
        app.world_mut().write_message(UseItemOnRequest {
            entity: player,
            hand: Hand::Main,
            block_pos: BlockPos::new(5, 1, 5),
            face: Direction::Up,
            cursor: bevy_math::Vec3::new(0.5, 1.0, 0.5),
            sequence: VarInt(1),
        });
        app.world_mut().run_schedule(FixedUpdate);
        app.update();

        app.world_mut()
            .run_system_once(move |players: Query<&Slots>, cd: Query<&CustomData>| {
                let slots = players.get(player).unwrap();
                assert_eq!(
                    read_slot_medical_item(slots, 0, &cd),
                    Some((ITEM_ID_CANTEEN_WATER, 4, 4))
                );
            })
            .unwrap();
        let acks: Vec<BlockActionAck> = app
            .world_mut()
            .resource_mut::<Messages<BlockActionAck>>()
            .drain()
            .collect();
        assert_eq!(acks.len(), 1);
        assert_eq!(acks[0].sequence, 1);
        let pkts: Vec<OutboundPlayerPacket> = app
            .world_mut()
            .resource_mut::<Messages<OutboundPlayerPacket>>()
            .drain()
            .collect();
        assert!(
            pkts.iter()
                .any(|p| matches!(p.data, PacketPayload::SystemChat(ref c) if c.overlay)),
            "expected actionbar refill feedback toast"
        );

        // Right-clicking water again with an already-full 4/4 canteen must NOT consume the request.
        app.world_mut().write_message(UseItemOnRequest {
            entity: player,
            hand: Hand::Main,
            block_pos: BlockPos::new(5, 1, 5),
            face: Direction::Up,
            cursor: bevy_math::Vec3::new(0.5, 1.0, 0.5),
            sequence: VarInt(2),
        });
        app.world_mut().run_schedule(FixedUpdate);
        app.update();

        let acks2: Vec<BlockActionAck> = app
            .world_mut()
            .resource_mut::<Messages<BlockActionAck>>()
            .drain()
            .collect();
        assert!(
            acks2.is_empty(),
            "already-full canteen must not hijack water interact"
        );
        let remaining_reqs: Vec<UseItemOnRequest> = app
            .world_mut()
            .resource_mut::<Messages<UseItemOnRequest>>()
            .drain()
            .collect();
        assert_eq!(remaining_reqs.len(), 1);
    }
}
