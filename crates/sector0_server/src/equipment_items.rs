use std::sync::atomic::{AtomicU32, Ordering};

use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::message::Messages;
use bevy_ecs::prelude::{Commands, Query, Res, Resource, With, Without};
use bevy_ecs::world::World;
use mcrs_minecraft_engine_item::{
    HolderCommandsExt, ItemCommandsExt, Request, RequestId, RequestResult, RequestSource, Selected,
    SlotRef, Slots, Stacks,
};
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_item_component::{Count, CustomData, ItemModel, ItemName, Kind, MaxStackSize};
use mcrs_minecraft_item_stack::{ItemStack, NameLookup, NameTable, Prototypes};
use mcrs_minecraft_item_table::ItemTable;
use mcrs_minecraft_nbt::compound::NbtCompound;
use mcrs_minecraft_player_holders::PlayerHolders;
use mcrs_minecraft_resource::{ResourceLocation, rl};
use mcrs_minecraft_text::Text;
use mcrs_minecraft_vanilla_inventory::{PlayerInventoryCommandsExt, VanillaInventoryRequests};

pub const ITEM_ID_TACTICAL_RADIO: &str = "tactical_radio";
pub const ITEM_ID_EW_JAMMER_DOME: &str = "ew_jammer_dome";
pub const SECTOR0_ITEM_TAG_KEY: &str = "sector0_item_id";

const PROXY_KIND_TACTICAL_RADIO: u16 = 1041;
const PROXY_KIND_EW_JAMMER_DOME: u16 = 897;
const HOTBAR_SLOTS: usize = 9;
const MAIN_INVENTORY_SLOTS: u16 = 36;

/// Marker inserted once a spawned player has been granted starting equipment.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct SpawnedEquipmentGranted;

/// Fallback `RequestSource` for non-creative inventory grants when `VanillaInventoryPlugin` declines Survival writes.
#[derive(Resource, Clone, Copy, Debug)]
pub struct EquipmentRequestSource(pub RequestSource);

pub fn canonical_equipment_id(raw: &str) -> Option<&'static str> {
    match raw {
        ITEM_ID_TACTICAL_RADIO => Some(ITEM_ID_TACTICAL_RADIO),
        ITEM_ID_EW_JAMMER_DOME => Some(ITEM_ID_EW_JAMMER_DOME),
        _ => None,
    }
}

pub fn equipment_display_name(item_id: &str) -> &'static str {
    match item_id {
        ITEM_ID_TACTICAL_RADIO => "Тактическая рация",
        ITEM_ID_EW_JAMMER_DOME => "Купол РЭБ",
        _ => "Снаряжение Sector-0",
    }
}

pub fn equipment_translation_key(item_id: &str) -> &'static str {
    match item_id {
        ITEM_ID_TACTICAL_RADIO => "item.sector0.tactical_radio",
        ITEM_ID_EW_JAMMER_DOME => "item.sector0.ew_jammer_dome",
        _ => "item.sector0.tactical_radio",
    }
}

pub fn equipment_item_model(item_id: &str) -> ResourceLocation<'static> {
    match item_id {
        ITEM_ID_EW_JAMMER_DOME => rl!("sector0:ew_jammer_dome"),
        _ => rl!("sector0:tactical_radio"),
    }
}

fn default_proxy_kind(item_id: &str) -> Kind {
    match item_id {
        ITEM_ID_EW_JAMMER_DOME => Kind(PROXY_KIND_EW_JAMMER_DOME),
        _ => Kind(PROXY_KIND_TACTICAL_RADIO),
    }
}

fn resolve_proxy_kind(item_id: &str, table: &ItemTable) -> Kind {
    let name = match item_id {
        ITEM_ID_EW_JAMMER_DOME => rl!("minecraft:heavy_weighted_pressure_plate"),
        _ => rl!("minecraft:iron_ingot"),
    };
    if let Some(id) = table.id(NameTable::Item, name) {
        return Kind(id);
    }
    let fallback = default_proxy_kind(item_id);
    if table.prototypes().prototype(fallback).is_some() {
        return fallback;
    }
    if table.prototypes().prototype(Kind(1)).is_some() {
        return Kind(1);
    }
    fallback
}

fn build_equipment_template(
    kind: Kind,
    item_id: &str,
) -> mcrs_minecraft_item_component::ItemTemplate {
    let mut nbt = NbtCompound::new();
    nbt.put_string(SECTOR0_ITEM_TAG_KEY, item_id.to_owned());
    mcrs_minecraft_item_component::ItemTemplate::new(kind, Count::ONE)
        .set(CustomData(nbt))
        .set(MaxStackSize(1))
        .set(ItemName(Text::translate(
            equipment_translation_key(item_id),
            Vec::new(),
        )))
        .set(ItemModel::from_static(equipment_item_model(item_id)))
}

/// Builds a tagged proxy `ItemStack` for a Sector-0 equipment ID (`tactical_radio` or `ew_jammer_dome`).
pub fn build_equipment_stack(item_id: &str) -> ItemStack {
    let template = build_equipment_template(default_proxy_kind(item_id), item_id);
    ItemStack::normalize(template, &[][..])
}

/// Builds a tagged proxy `ItemStack` resolving its vanilla item `Kind` against `table`.
pub fn build_equipment_stack_for_table(item_id: &str, table: &ItemTable) -> ItemStack {
    let kind = resolve_proxy_kind(item_id, table);
    let template = build_equipment_template(kind, item_id);
    ItemStack::normalize(template, table)
}

pub fn stack_equipment_id_from_custom_data(data: &CustomData) -> Option<&'static str> {
    data.0
        .get_string(SECTOR0_ITEM_TAG_KEY)
        .and_then(canonical_equipment_id)
}

/// Reads the Sector-0 equipment ID in the player's active hotbar slot via live `Slots`/`Selected`/`Stacks`.
pub fn player_held_equipment(
    slots: &Slots,
    selected: Option<&Selected>,
    stacks: &mut Stacks<'_, '_>,
) -> Option<&'static str> {
    let slot = usize::from(selected.map_or(0, |s| s.0));
    if slot >= HOTBAR_SLOTS {
        return None;
    }
    let stack = slots.get(slot)?;
    let data = stacks.get::<CustomData>(stack)?;
    stack_equipment_id_from_custom_data(data)
}

/// Returns `true` if any slot in `slots` holds the requested Sector-0 equipment item.
pub fn player_has_equipment(slots: &Slots, stacks: &mut Stacks<'_, '_>, item_id: &str) -> bool {
    slots.occupied().any(|stack| {
        stacks
            .get::<CustomData>(stack)
            .and_then(stack_equipment_id_from_custom_data)
            == Some(item_id)
    })
}

/// Reads the Sector-0 equipment ID in the player's active hotbar slot from `CustomData` components.
pub fn player_held_equipment_by_data(
    slots: &Slots,
    selected: Option<&Selected>,
    custom_data: &Query<&CustomData>,
) -> Option<&'static str> {
    let slot = usize::from(selected.map_or(0, |s| s.0));
    if slot >= HOTBAR_SLOTS {
        return None;
    }
    let stack = slots.get(slot)?;
    let data = custom_data.get(stack).ok()?;
    stack_equipment_id_from_custom_data(data)
}

/// Returns `true` if any slot in `slots` holds `item_id`, reading `CustomData` components directly.
pub fn player_has_equipment_by_data(
    slots: &Slots,
    custom_data: &Query<&CustomData>,
    item_id: &str,
) -> bool {
    slots.occupied().any(|stack| {
        custom_data
            .get(stack)
            .ok()
            .and_then(stack_equipment_id_from_custom_data)
            == Some(item_id)
    })
}

/// Finds the requested hotbar slot (if empty) or the first empty main inventory slot (`0..36`),
/// consulting `is_slot_occupied` so callers can account for pending same-tick slot writes.
pub fn find_available_equipment_slot(
    requested_hotbar_slot: Option<u8>,
    is_slot_occupied: impl Fn(u16) -> bool,
) -> Option<u16> {
    if let Some(req) = requested_hotbar_slot.filter(|&s| usize::from(s) < HOTBAR_SLOTS) {
        let idx = u16::from(req);
        if !is_slot_occupied(idx) {
            return Some(idx);
        }
    }
    (0..MAIN_INVENTORY_SLOTS).find(|&idx| !is_slot_occupied(idx))
}

static NEXT_REQUEST_SERIAL: AtomicU32 = AtomicU32::new(1);

fn next_request_serial() -> u32 {
    NEXT_REQUEST_SERIAL.fetch_add(1, Ordering::Relaxed)
}

fn despawn_if_rejected(world: &mut World, player: Entity, stack: Entity, id: RequestId) {
    let rejected = world
        .get_resource::<Messages<RequestResult>>()
        .and_then(|results| {
            results
                .iter_current_update_messages()
                .filter(|result| result.holder == player && result.id == id)
                .last()
        })
        .is_some_and(|result| result.outcome.is_err());
    if rejected {
        world.despawn(stack);
    }
}

/// Atomically replaces or clears an inventory slot `0..36` in both Creative and Survival modes.
/// When `replacement` is `Some((stack, count))`, Survival writes use `EquipmentRequestSource` and
/// despawn the staged stack entity if the request is rejected.
#[allow(clippy::too_many_arguments)]
pub fn replace_slot_stack(
    player: Entity,
    target_slot: u16,
    replacement: Option<(ItemStack, u8)>,
    game_mode: Option<&PlayerGameMode>,
    table_present: bool,
    vanilla_requests_present: bool,
    fallback_source: Option<RequestSource>,
    commands: &mut Commands,
) -> bool {
    if target_slot >= MAIN_INVENTORY_SLOTS {
        return false;
    }
    let slot_ref = SlotRef {
        holder: player,
        index: target_slot,
    };
    let use_creative = game_mode.is_some_and(|gm| gm.0 == GameMode::Creative)
        && vanilla_requests_present
        && table_present;
    match replacement {
        Some((stack, count)) => {
            if use_creative {
                commands.entity(player).creative_set(slot_ref, Some(stack));
                return true;
            }
            let Some(source) = fallback_source else {
                return false;
            };
            let spawned = commands.spawn_stack(stack).id();
            let id = RequestId {
                source,
                serial: next_request_serial(),
            };
            commands.entity(player).request(Request::new(id).set(
                slot_ref,
                Some(spawned),
                count.max(1),
            ));
            commands
                .queue(move |world: &mut World| despawn_if_rejected(world, player, spawned, id));
            true
        }
        None => {
            if use_creative {
                commands.entity(player).creative_set(slot_ref, None);
                return true;
            }
            let Some(source) = fallback_source else {
                return false;
            };
            let id = RequestId {
                source,
                serial: next_request_serial(),
            };
            commands
                .entity(player)
                .request(Request::new(id).set(slot_ref, None, 0));
            true
        }
    }
}

/// Places a Sector-0 equipment stack into an explicit slot index `0..36`.
#[allow(clippy::too_many_arguments)]
pub fn place_equipment_in_slot(
    player: Entity,
    item_id: &str,
    target_slot: u16,
    game_mode: Option<&PlayerGameMode>,
    table: Option<&ItemTable>,
    vanilla_requests_present: bool,
    fallback_source: Option<RequestSource>,
    commands: &mut Commands,
) -> bool {
    let Some(table) = table else {
        return false;
    };
    let stack = build_equipment_stack_for_table(item_id, table);
    replace_slot_stack(
        player,
        target_slot,
        Some((stack, 1)),
        game_mode,
        true,
        vanilla_requests_present,
        fallback_source,
        commands,
    )
}

/// Places a Sector-0 equipment stack into `requested_hotbar_slot` or the first empty inventory slot.
#[allow(clippy::too_many_arguments)]
pub fn give_equipment_item(
    player: Entity,
    item_id: &str,
    requested_hotbar_slot: Option<u8>,
    allow_duplicate: bool,
    slots: &Slots,
    game_mode: Option<&PlayerGameMode>,
    custom_data: &Query<&CustomData>,
    table: Option<&ItemTable>,
    vanilla_requests_present: bool,
    fallback_source: Option<RequestSource>,
    commands: &mut Commands,
) -> bool {
    if !allow_duplicate && player_has_equipment_by_data(slots, custom_data, item_id) {
        return false;
    }
    let Some(target_slot) = find_available_equipment_slot(requested_hotbar_slot, |idx| {
        slots.get(usize::from(idx)).is_some()
    }) else {
        return false;
    };
    place_equipment_in_slot(
        player,
        item_id,
        target_slot,
        game_mode,
        table,
        vanilla_requests_present,
        fallback_source,
        commands,
    )
}

/// Clears an explicit hotbar slot `0..9`. Returns `false` if dispatch preconditions fail.
pub fn clear_equipment_slot(
    player: Entity,
    slot: u8,
    game_mode: Option<&PlayerGameMode>,
    table_present: bool,
    vanilla_requests_present: bool,
    fallback_source: Option<RequestSource>,
    commands: &mut Commands,
) -> bool {
    if usize::from(slot) >= HOTBAR_SLOTS {
        return false;
    }
    replace_slot_stack(
        player,
        u16::from(slot),
        None,
        game_mode,
        table_present,
        vanilla_requests_present,
        fallback_source,
        commands,
    )
}

/// Clears the player's active hotbar slot after mounting or ground-deploying held equipment.
pub fn clear_held_equipment_slot(
    player: Entity,
    slots: &Slots,
    selected: Option<&Selected>,
    game_mode: Option<&PlayerGameMode>,
    vanilla_requests_present: bool,
    fallback_source: Option<RequestSource>,
    commands: &mut Commands,
) -> bool {
    let slot = selected.map_or(0, |s| s.0);
    if usize::from(slot) >= HOTBAR_SLOTS || slots.get(usize::from(slot)).is_none() {
        return false;
    }
    clear_equipment_slot(
        player,
        slot,
        game_mode,
        true,
        vanilla_requests_present,
        fallback_source,
        commands,
    )
}

type UninitializedPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Option<&'static Slots>,
        Option<&'static PlayerHolders>,
        Option<&'static PlayerGameMode>,
    ),
    (With<Player>, Without<SpawnedEquipmentGranted>),
>;

/// Auto-grants `tactical_radio` into hotbar slot `0` once per player join when inventory is ready,
/// and upgrades any legacy persisted Sector-0 equipment stack missing its `ItemModel` component.
pub fn auto_grant_spawned_equipment(
    mut commands: Commands,
    players: UninitializedPlayerQuery<'_, '_>,
    custom_data: Query<&CustomData>,
    item_models: Query<&ItemModel>,
    table: Option<Res<ItemTable>>,
    vanilla_requests: Option<Res<VanillaInventoryRequests>>,
    fallback_source: Option<Res<EquipmentRequestSource>>,
) {
    let Some(table) = table.as_deref() else {
        return;
    };
    let vanilla_present = vanilla_requests.is_some();
    let fallback = fallback_source.map(|s| s.0);
    for (player, slots, holders, game_mode) in &players {
        let (Some(slots), Some(_holders)) = (slots, holders) else {
            continue;
        };
        for idx in 0..MAIN_INVENTORY_SLOTS {
            let Some(stack_ent) = slots.get(usize::from(idx)) else {
                continue;
            };
            let Some(eq_id) = custom_data
                .get(stack_ent)
                .ok()
                .and_then(stack_equipment_id_from_custom_data)
            else {
                continue;
            };
            if item_models.get(stack_ent).is_err() {
                let _ = place_equipment_in_slot(
                    player,
                    eq_id,
                    idx,
                    game_mode,
                    Some(table),
                    vanilla_present,
                    fallback,
                    &mut commands,
                );
            }
        }
        let _ = give_equipment_item(
            player,
            ITEM_ID_TACTICAL_RADIO,
            Some(0),
            false,
            slots,
            game_mode,
            &custom_data,
            Some(table),
            vanilla_present,
            fallback,
            &mut commands,
        );
        commands.entity(player).insert(SpawnedEquipmentGranted);
    }
}
