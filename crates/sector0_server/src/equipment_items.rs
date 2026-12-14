use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::message::Messages;
use bevy_ecs::prelude::{Commands, Query, Res, Resource, With, Without};
use bevy_ecs::world::World;
use mcrs_minecraft_engine_item::{
    HolderCommandsExt, ItemCommandsExt, Request, RequestId, RequestResult, RequestSource, Selected,
    SlotRef, Slots, StackCommandsExt, Stacks,
};
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_item_component::{
    Count, CustomData, Equippable, EquippableSlot, ItemModel, ItemName, Kind, MaxStackSize,
};
use mcrs_minecraft_item_stack::{ItemStack, NameLookup, NameTable, Prototypes};
use mcrs_minecraft_item_table::ItemTable;
use mcrs_minecraft_nbt::compound::NbtCompound;
use mcrs_minecraft_player_holders::PlayerHolders;
use mcrs_minecraft_resource::{ResourceLocation, rl};
use mcrs_minecraft_text::Text;
use mcrs_minecraft_vanilla_inventory::{PlayerInventoryCommandsExt, VanillaInventoryRequests};

pub const ITEM_ID_TACTICAL_RADIO: &str = "tactical_radio";
pub const ITEM_ID_EW_JAMMER_DOME: &str = "ew_jammer_dome";
pub const ITEM_ID_UAV_TABLET: &str = "uav_tablet";
pub const ITEM_ID_FPV_CONTROLLER: &str = "fpv_controller";
pub const ITEM_ID_FPV_GOGGLES: &str = "fpv_goggles";
pub const ITEM_ID_MAVIC_RC: &str = "mavic_rc";
pub const ITEM_ID_M67_FRAG_GRENADE: &str = "m67_frag_grenade";
pub const ITEM_ID_F1_FRAG_GRENADE: &str = "f1_frag_grenade";
pub const ITEM_ID_RQ20_PUMA: &str = "rq20_puma";
pub const ITEM_ID_FPV_QUAD_10: &str = "fpv_quad_10";
pub const ITEM_ID_MAVIC_3T: &str = "mavic_3t";
pub const ITEM_ID_SHAHED_LAUNCHER_RAIL: &str = "shahed_launcher_rail";
pub const ITEM_ID_LANCET_3_CATAPULT: &str = "lancet_3_catapult";
pub const ITEM_ID_PG7VL_WARHEAD: &str = "pg7vl_warhead";
pub const ITEM_ID_OG7V_WARHEAD: &str = "og7v_warhead";
pub const ITEM_ID_FIBER_SPOOL_MODULE: &str = "fiber_spool_module";
pub const ITEM_ID_VOG_17_DROP: &str = "vog_17_drop";
pub const ITEM_ID_HEDP_DROP_MUN: &str = "hedp_drop_mun";
pub const ITEM_ID_UAV_BATTERY: &str = "uav_battery";
pub const ITEM_ID_SHAHED_136: &str = "shahed_136";
pub const ITEM_ID_LANCET_3: &str = "lancet_3";
pub const ITEM_ID_HELMET_6B47: &str = "helmet_6b47";
pub const ITEM_ID_HELMET_OPSCORE_FAST: &str = "helmet_opscore_fast";
pub const ITEM_ID_VEST_6B45: &str = "vest_6b45";
pub const ITEM_ID_VEST_JPC_AVS: &str = "vest_jpc_avs";
pub const ITEM_ID_PLATE_UHMWPE_3: &str = "plate_uhmwpe_3";
pub const ITEM_ID_PLATE_CERAMIC_4: &str = "plate_ceramic_4";
pub const ITEM_ID_PLATE_STEEL_5: &str = "plate_steel_5";
pub const ITEM_ID_BACKPACK_ASSAULT_SMALL: &str = "backpack_assault_small";
pub const ITEM_ID_BACKPACK_TACTICAL_MED: &str = "backpack_tactical_med";
pub const ITEM_ID_BACKPACK_RAID_LARGE: &str = "backpack_raid_large";

pub const ALL_EQUIPMENT_ITEM_IDS: &[&str] = &[
    ITEM_ID_TACTICAL_RADIO,
    ITEM_ID_EW_JAMMER_DOME,
    ITEM_ID_UAV_TABLET,
    ITEM_ID_FPV_CONTROLLER,
    ITEM_ID_FPV_GOGGLES,
    ITEM_ID_MAVIC_RC,
    ITEM_ID_M67_FRAG_GRENADE,
    ITEM_ID_F1_FRAG_GRENADE,
    ITEM_ID_RQ20_PUMA,
    ITEM_ID_FPV_QUAD_10,
    ITEM_ID_MAVIC_3T,
    ITEM_ID_SHAHED_LAUNCHER_RAIL,
    ITEM_ID_LANCET_3_CATAPULT,
    ITEM_ID_PG7VL_WARHEAD,
    ITEM_ID_OG7V_WARHEAD,
    ITEM_ID_FIBER_SPOOL_MODULE,
    ITEM_ID_VOG_17_DROP,
    ITEM_ID_HEDP_DROP_MUN,
    ITEM_ID_UAV_BATTERY,
    ITEM_ID_SHAHED_136,
    ITEM_ID_LANCET_3,
    ITEM_ID_HELMET_6B47,
    ITEM_ID_HELMET_OPSCORE_FAST,
    ITEM_ID_VEST_6B45,
    ITEM_ID_VEST_JPC_AVS,
    ITEM_ID_PLATE_UHMWPE_3,
    ITEM_ID_PLATE_CERAMIC_4,
    ITEM_ID_PLATE_STEEL_5,
    ITEM_ID_BACKPACK_ASSAULT_SMALL,
    ITEM_ID_BACKPACK_TACTICAL_MED,
    ITEM_ID_BACKPACK_RAID_LARGE,
];

pub const SECTOR0_ITEM_TAG_KEY: &str = "sector0_item_id";

const PROXY_KIND_TACTICAL_RADIO: u16 = 1041;
const PROXY_KIND_EW_JAMMER_DOME: u16 = 897;
const HOTBAR_SLOTS: usize = 9;
const MAIN_INVENTORY_SLOTS: u16 = 36;
pub const ARMOR_SLOTS: std::ops::Range<usize> = 36..40;
pub const CHEST_ARMOR_SLOT: usize = 38;
pub const HEAD_ARMOR_SLOT: usize = 39;
pub const OFFHAND_SLOT: usize = 40;
pub const PLAYER_TOTAL_SLOTS: u16 = 41;

struct EquipmentItemMeta {
    id: &'static str,
    display_name: &'static str,
    max_stack: u8,
    fallback_kind: u16,
    vanilla_item: ResourceLocation<'static>,
}

const EQUIPMENT_META: &[EquipmentItemMeta] = &[
    EquipmentItemMeta {
        id: ITEM_ID_TACTICAL_RADIO,
        display_name: "Тактическая рация",
        max_stack: 1,
        fallback_kind: PROXY_KIND_TACTICAL_RADIO,
        vanilla_item: rl!("minecraft:iron_ingot"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_EW_JAMMER_DOME,
        display_name: "Купол РЭБ",
        max_stack: 1,
        fallback_kind: PROXY_KIND_EW_JAMMER_DOME,
        vanilla_item: rl!("minecraft:heavy_weighted_pressure_plate"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_UAV_TABLET,
        display_name: "Планшет БПЛА",
        max_stack: 1,
        fallback_kind: 1042,
        vanilla_item: rl!("minecraft:compass"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_FPV_CONTROLLER,
        display_name: "Пульт FPV",
        max_stack: 1,
        fallback_kind: 1043,
        vanilla_item: rl!("minecraft:clock"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_FPV_GOGGLES,
        display_name: "Видеоочки FPV",
        max_stack: 1,
        fallback_kind: 1044,
        vanilla_item: rl!("minecraft:carved_pumpkin"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_MAVIC_RC,
        display_name: "Пульт Mavic RC",
        max_stack: 1,
        fallback_kind: 1045,
        vanilla_item: rl!("minecraft:spyglass"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_M67_FRAG_GRENADE,
        display_name: "Граната M67",
        max_stack: 16,
        fallback_kind: 1046,
        vanilla_item: rl!("minecraft:slime_ball"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_F1_FRAG_GRENADE,
        display_name: "Граната Ф-1",
        max_stack: 16,
        fallback_kind: 1047,
        vanilla_item: rl!("minecraft:magma_cream"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_RQ20_PUMA,
        display_name: "БПЛА RQ-20 Puma",
        max_stack: 1,
        fallback_kind: 1048,
        vanilla_item: rl!("minecraft:feather"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_FPV_QUAD_10,
        display_name: "FPV-дрон 10\"",
        max_stack: 1,
        fallback_kind: 1049,
        vanilla_item: rl!("minecraft:phantom_membrane"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_MAVIC_3T,
        display_name: "БПЛА Mavic 3T",
        max_stack: 1,
        fallback_kind: 1050,
        vanilla_item: rl!("minecraft:recovery_compass"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_SHAHED_LAUNCHER_RAIL,
        display_name: "Пусковая рельса Shahed-136",
        max_stack: 1,
        fallback_kind: 1051,
        vanilla_item: rl!("minecraft:iron_bars"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_LANCET_3_CATAPULT,
        display_name: "Катапульта Lancet-3",
        max_stack: 1,
        fallback_kind: 1052,
        vanilla_item: rl!("minecraft:tripwire_hook"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_PG7VL_WARHEAD,
        display_name: "БЧ ПГ-7ВЛ",
        max_stack: 8,
        fallback_kind: 1053,
        vanilla_item: rl!("minecraft:fire_charge"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_OG7V_WARHEAD,
        display_name: "БЧ ОГ-7В",
        max_stack: 8,
        fallback_kind: 1054,
        vanilla_item: rl!("minecraft:arrow"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_FIBER_SPOOL_MODULE,
        display_name: "Катушка оптоволокна (1800 м)",
        max_stack: 8,
        fallback_kind: 1055,
        vanilla_item: rl!("minecraft:string"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_VOG_17_DROP,
        display_name: "Сброс ВОГ-17М",
        max_stack: 16,
        fallback_kind: 1056,
        vanilla_item: rl!("minecraft:snowball"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_HEDP_DROP_MUN,
        display_name: "Сброс HEDP 40 мм",
        max_stack: 16,
        fallback_kind: 1057,
        vanilla_item: rl!("minecraft:egg"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_UAV_BATTERY,
        display_name: "Батарея БПЛА",
        max_stack: 8,
        fallback_kind: 1058,
        vanilla_item: rl!("minecraft:redstone"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_SHAHED_136,
        display_name: "БПЛА Shahed-136",
        max_stack: 1,
        fallback_kind: 1059,
        vanilla_item: rl!("minecraft:phantom_membrane"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_LANCET_3,
        display_name: "БПЛА Lancet-3",
        max_stack: 1,
        fallback_kind: 1060,
        vanilla_item: rl!("minecraft:feather"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_HELMET_6B47,
        display_name: "Шлем 6Б47 «Ратник»",
        max_stack: 1,
        fallback_kind: 1061,
        vanilla_item: rl!("minecraft:turtle_scute"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_HELMET_OPSCORE_FAST,
        display_name: "Шлем Ops-Core FAST MT",
        max_stack: 1,
        fallback_kind: 1062,
        vanilla_item: rl!("minecraft:turtle_scute"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_VEST_6B45,
        display_name: "Бронежилет 6Б45",
        max_stack: 1,
        fallback_kind: 1063,
        vanilla_item: rl!("minecraft:leather"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_VEST_JPC_AVS,
        display_name: "Плитник JPC / AVS",
        max_stack: 1,
        fallback_kind: 1064,
        vanilla_item: rl!("minecraft:leather"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_PLATE_UHMWPE_3,
        display_name: "Бронеплита СВМПЭ (3 кл.)",
        max_stack: 1,
        fallback_kind: 1065,
        vanilla_item: rl!("minecraft:brick"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_PLATE_CERAMIC_4,
        display_name: "Бронеплита Керамика (4 кл.)",
        max_stack: 1,
        fallback_kind: 1066,
        vanilla_item: rl!("minecraft:nether_brick"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_PLATE_STEEL_5,
        display_name: "Бронеплита Сталь БР5 (5 кл.)",
        max_stack: 1,
        fallback_kind: 1067,
        vanilla_item: rl!("minecraft:iron_ingot"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_BACKPACK_ASSAULT_SMALL,
        display_name: "Штурмовой рюкзак (12 яч.)",
        max_stack: 1,
        fallback_kind: 1068,
        vanilla_item: rl!("minecraft:rabbit_hide"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_BACKPACK_TACTICAL_MED,
        display_name: "Тактический рюкзак (21 яч.)",
        max_stack: 1,
        fallback_kind: 1069,
        vanilla_item: rl!("minecraft:rabbit_hide"),
    },
    EquipmentItemMeta {
        id: ITEM_ID_BACKPACK_RAID_LARGE,
        display_name: "Рейдовый рюкзак 6Ш118 (30 яч.)",
        max_stack: 1,
        fallback_kind: 1070,
        vanilla_item: rl!("minecraft:rabbit_hide"),
    },
];

fn lookup_meta(item_id: &str) -> Option<&'static EquipmentItemMeta> {
    EQUIPMENT_META.iter().find(|meta| meta.id == item_id)
}

/// Marker inserted once a spawned player has been granted starting equipment.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct SpawnedEquipmentGranted;

/// Fallback `RequestSource` for non-creative inventory grants when `VanillaInventoryPlugin` declines Survival writes.
#[derive(Resource, Clone, Copy, Debug)]
pub struct EquipmentRequestSource(pub RequestSource);

pub fn canonical_equipment_id(raw: &str) -> Option<&'static str> {
    lookup_meta(raw).map(|meta| meta.id)
}

/// Vanilla carrier for generated creative inventory entries.
pub fn equipment_proxy(item_id: &str) -> Option<ResourceLocation<'static>> {
    lookup_meta(item_id).map(|meta| meta.vanilla_item)
}

pub fn equipment_display_name(item_id: &str) -> &'static str {
    lookup_meta(item_id).map_or("Снаряжение Sector-0", |meta| meta.display_name)
}

pub fn equipment_max_stack_size(item_id: &str) -> u8 {
    lookup_meta(item_id).map_or(1, |meta| meta.max_stack)
}

pub fn equipment_translation_key(item_id: &str) -> &'static str {
    match item_id {
        ITEM_ID_TACTICAL_RADIO => "item.sector0.tactical_radio",
        ITEM_ID_EW_JAMMER_DOME => "item.sector0.ew_jammer_dome",
        ITEM_ID_UAV_TABLET => "item.sector0.uav_tablet",
        ITEM_ID_FPV_CONTROLLER => "item.sector0.fpv_controller",
        ITEM_ID_FPV_GOGGLES => "item.sector0.fpv_goggles",
        ITEM_ID_MAVIC_RC => "item.sector0.mavic_rc",
        ITEM_ID_M67_FRAG_GRENADE => "item.sector0.m67_frag_grenade",
        ITEM_ID_F1_FRAG_GRENADE => "item.sector0.f1_frag_grenade",
        ITEM_ID_RQ20_PUMA => "item.sector0.rq20_puma",
        ITEM_ID_FPV_QUAD_10 => "item.sector0.fpv_quad_10",
        ITEM_ID_MAVIC_3T => "item.sector0.mavic_3t",
        ITEM_ID_SHAHED_LAUNCHER_RAIL => "item.sector0.shahed_launcher_rail",
        ITEM_ID_LANCET_3_CATAPULT => "item.sector0.lancet_3_catapult",
        ITEM_ID_PG7VL_WARHEAD => "item.sector0.pg7vl_warhead",
        ITEM_ID_OG7V_WARHEAD => "item.sector0.og7v_warhead",
        ITEM_ID_FIBER_SPOOL_MODULE => "item.sector0.fiber_spool_module",
        ITEM_ID_VOG_17_DROP => "item.sector0.vog_17_drop",
        ITEM_ID_HEDP_DROP_MUN => "item.sector0.hedp_drop_mun",
        ITEM_ID_UAV_BATTERY => "item.sector0.uav_battery",
        ITEM_ID_SHAHED_136 => "item.sector0.shahed_136",
        ITEM_ID_LANCET_3 => "item.sector0.lancet_3",
        ITEM_ID_HELMET_6B47 => "item.sector0.helmet_6b47",
        ITEM_ID_HELMET_OPSCORE_FAST => "item.sector0.helmet_opscore_fast",
        ITEM_ID_VEST_6B45 => "item.sector0.vest_6b45",
        ITEM_ID_VEST_JPC_AVS => "item.sector0.vest_jpc_avs",
        ITEM_ID_PLATE_UHMWPE_3 => "item.sector0.plate_uhmwpe_3",
        ITEM_ID_PLATE_CERAMIC_4 => "item.sector0.plate_ceramic_4",
        ITEM_ID_PLATE_STEEL_5 => "item.sector0.plate_steel_5",
        ITEM_ID_BACKPACK_ASSAULT_SMALL => "item.sector0.backpack_assault_small",
        ITEM_ID_BACKPACK_TACTICAL_MED => "item.sector0.backpack_tactical_med",
        ITEM_ID_BACKPACK_RAID_LARGE => "item.sector0.backpack_raid_large",
        _ => "item.sector0.tactical_radio",
    }
}

pub fn equipment_item_model(item_id: &str) -> ResourceLocation<'static> {
    match item_id {
        ITEM_ID_TACTICAL_RADIO => rl!("sector0:tactical_radio"),
        ITEM_ID_EW_JAMMER_DOME => rl!("sector0:ew_jammer_dome"),
        ITEM_ID_UAV_TABLET => rl!("sector0:uav_tablet"),
        ITEM_ID_FPV_CONTROLLER => rl!("sector0:fpv_controller"),
        ITEM_ID_FPV_GOGGLES => rl!("sector0:fpv_goggles"),
        ITEM_ID_MAVIC_RC => rl!("sector0:mavic_rc"),
        ITEM_ID_M67_FRAG_GRENADE => rl!("sector0:m67_frag_grenade"),
        ITEM_ID_F1_FRAG_GRENADE => rl!("sector0:f1_frag_grenade"),
        ITEM_ID_RQ20_PUMA => rl!("sector0:rq20_puma"),
        ITEM_ID_FPV_QUAD_10 => rl!("sector0:fpv_quad_10"),
        ITEM_ID_MAVIC_3T => rl!("sector0:mavic_3t"),
        ITEM_ID_SHAHED_LAUNCHER_RAIL => rl!("sector0:shahed_launcher_rail"),
        ITEM_ID_LANCET_3_CATAPULT => rl!("sector0:lancet_3_catapult"),
        ITEM_ID_PG7VL_WARHEAD => rl!("sector0:pg7vl_warhead"),
        ITEM_ID_OG7V_WARHEAD => rl!("sector0:og7v_warhead"),
        ITEM_ID_FIBER_SPOOL_MODULE => rl!("sector0:fiber_spool_module"),
        ITEM_ID_VOG_17_DROP => rl!("sector0:vog_17_drop"),
        ITEM_ID_HEDP_DROP_MUN => rl!("sector0:hedp_drop_mun"),
        ITEM_ID_UAV_BATTERY => rl!("sector0:uav_battery"),
        ITEM_ID_SHAHED_136 => rl!("sector0:shahed_136"),
        ITEM_ID_LANCET_3 => rl!("sector0:lancet_3"),
        ITEM_ID_HELMET_6B47 => rl!("sector0:helmet_6b47"),
        ITEM_ID_HELMET_OPSCORE_FAST => rl!("sector0:helmet_opscore_fast"),
        ITEM_ID_VEST_6B45 => rl!("sector0:vest_6b45"),
        ITEM_ID_VEST_JPC_AVS => rl!("sector0:vest_jpc_avs"),
        ITEM_ID_PLATE_UHMWPE_3 => rl!("sector0:plate_uhmwpe_3"),
        ITEM_ID_PLATE_CERAMIC_4 => rl!("sector0:plate_ceramic_4"),
        ITEM_ID_PLATE_STEEL_5 => rl!("sector0:plate_steel_5"),
        ITEM_ID_BACKPACK_ASSAULT_SMALL => rl!("sector0:backpack_assault_small"),
        ITEM_ID_BACKPACK_TACTICAL_MED => rl!("sector0:backpack_tactical_med"),
        ITEM_ID_BACKPACK_RAID_LARGE => rl!("sector0:backpack_raid_large"),
        _ => rl!("sector0:tactical_radio"),
    }
}

fn default_proxy_kind(item_id: &str) -> Kind {
    lookup_meta(item_id).map_or(Kind(PROXY_KIND_TACTICAL_RADIO), |meta| {
        Kind(meta.fallback_kind)
    })
}

fn resolve_proxy_kind(item_id: &str, table: &ItemTable) -> Kind {
    if let Some(meta) = lookup_meta(item_id)
        && let Some(id) = table.id(NameTable::Item, meta.vanilla_item)
    {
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
    count: u8,
) -> mcrs_minecraft_item_component::ItemTemplate {
    let canonical = canonical_equipment_id(item_id).unwrap_or(item_id);
    let max_stack = equipment_max_stack_size(canonical);
    let clamped_count = Count::new(count.clamp(1, max_stack)).unwrap_or(Count::ONE);
    let mut nbt = NbtCompound::new();
    nbt.put_string(SECTOR0_ITEM_TAG_KEY, canonical.to_owned());
    let mut template = mcrs_minecraft_item_component::ItemTemplate::new(kind, clamped_count)
        .set(CustomData(nbt))
        .set(MaxStackSize(i32::from(max_stack)))
        .set(ItemName(Text::translate(
            equipment_translation_key(canonical),
            Vec::new(),
        )))
        .set(ItemModel::from_static(equipment_item_model(canonical)));
    if canonical == ITEM_ID_FPV_GOGGLES {
        template = template.set(Equippable::new(EquippableSlot::Head));
    }
    template
}

/// Builds a tagged proxy `ItemStack` (`Count = 1`) for a Sector-0 equipment ID.
pub fn build_equipment_stack(item_id: &str) -> ItemStack {
    build_equipment_stack_with_count(item_id, 1)
}

/// Builds a tagged proxy `ItemStack` with `count` clamped to the item's `MaxStackSize`.
pub fn build_equipment_stack_with_count(item_id: &str, count: u8) -> ItemStack {
    let template = build_equipment_template(default_proxy_kind(item_id), item_id, count);
    ItemStack::normalize(template, &[][..])
}

/// Builds a tagged proxy `ItemStack` resolving its vanilla item `Kind` against `table`.
pub fn build_equipment_stack_for_table(item_id: &str, table: &ItemTable) -> ItemStack {
    build_equipment_stack_for_table_with_count(item_id, 1, table)
}

/// Builds a tagged proxy `ItemStack` with `count` resolving its vanilla item `Kind` against `table`.
pub fn build_equipment_stack_for_table_with_count(
    item_id: &str,
    count: u8,
    table: &ItemTable,
) -> ItemStack {
    let kind = resolve_proxy_kind(item_id, table);
    let template = build_equipment_template(kind, item_id, count);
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
    player_has_item_anywhere(slots, custom_data, item_id)
}

fn is_valid_equipment_slot_for(idx: usize, canonical: &str) -> bool {
    !(ARMOR_SLOTS.contains(&idx) && (idx != HEAD_ARMOR_SLOT || canonical != ITEM_ID_FPV_GOGGLES))
}

/// Returns `true` if `item_id` is present anywhere in hotbar (`0..9`), main inventory (`9..36`),
/// head armor slot (`39` exclusively for `fpv_goggles`), or offhand (`40`).
pub fn player_has_item_anywhere(
    slots: &Slots,
    custom_data: &Query<&CustomData>,
    item_id: &str,
) -> bool {
    let Some(canonical) = canonical_equipment_id(item_id) else {
        return false;
    };
    let limit = slots.len().min(usize::from(PLAYER_TOTAL_SLOTS));
    (0..limit).any(|idx| {
        if !is_valid_equipment_slot_for(idx, canonical) {
            return false;
        }
        slots.get(idx).is_some_and(|stack| {
            custom_data
                .get(stack)
                .ok()
                .and_then(stack_equipment_id_from_custom_data)
                == Some(canonical)
        })
    })
}

/// Returns total count of `item_id` across valid slots, honoring per-stack pre-flush remaining
/// counts in `stack_remaining` so multiple same-tick consumptions stay consistent.
pub fn player_count_item_with_overlay(
    slots: &Slots,
    custom_data: &Query<&CustomData>,
    counts: &Query<&Count>,
    item_id: &str,
    stack_remaining: &HashMap<Entity, u8>,
) -> u32 {
    let Some(canonical) = canonical_equipment_id(item_id) else {
        return 0;
    };
    let limit = slots.len().min(usize::from(PLAYER_TOTAL_SLOTS));
    let mut total = 0_u32;
    for idx in 0..limit {
        if !is_valid_equipment_slot_for(idx, canonical) {
            continue;
        }
        let Some(stack) = slots.get(idx) else {
            continue;
        };
        let is_match = custom_data
            .get(stack)
            .ok()
            .and_then(stack_equipment_id_from_custom_data)
            == Some(canonical);
        if is_match {
            let stack_count = stack_remaining
                .get(&stack)
                .copied()
                .unwrap_or_else(|| counts.get(stack).map_or(1, |c| c.get()));
            total = total.saturating_add(u32::from(stack_count));
        }
    }
    total
}

/// Returns total count of `item_id` across hotbar, main inventory, head armor slot (`39` for
/// `fpv_goggles`), and offhand.
pub fn player_count_item_anywhere(
    slots: &Slots,
    custom_data: &Query<&CustomData>,
    counts: &Query<&Count>,
    item_id: &str,
) -> u32 {
    let empty = HashMap::new();
    player_count_item_with_overlay(slots, custom_data, counts, item_id, &empty)
}

/// Returns `true` if `fpv_goggles` is actively equipped in the player's helmet slot (`39`).
pub fn player_has_goggles_worn(slots: &Slots, custom_data: &Query<&CustomData>) -> bool {
    slots.get(HEAD_ARMOR_SLOT).is_some_and(|stack| {
        custom_data
            .get(stack)
            .ok()
            .and_then(stack_equipment_id_from_custom_data)
            == Some(ITEM_ID_FPV_GOGGLES)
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

fn can_dispatch_slot_write(
    game_mode: Option<&PlayerGameMode>,
    table: Option<&ItemTable>,
    vanilla_requests_present: bool,
    fallback_source: Option<RequestSource>,
) -> bool {
    if table.is_none() {
        return false;
    }
    if game_mode.is_some_and(|gm| gm.0 == GameMode::Creative) && vanilla_requests_present {
        return true;
    }
    fallback_source.is_some()
}

#[allow(clippy::too_many_arguments)]
fn apply_slot_replacement(
    player: Entity,
    target_slot: u16,
    replacement: Option<(ItemStack, u8)>,
    game_mode: Option<&PlayerGameMode>,
    table_present: bool,
    vanilla_requests_present: bool,
    fallback_source: Option<RequestSource>,
    commands: &mut Commands,
) -> bool {
    apply_holder_slot_replacement(
        player,
        player,
        target_slot,
        replacement,
        game_mode,
        table_present,
        vanilla_requests_present,
        fallback_source,
        commands,
    )
}

#[allow(clippy::too_many_arguments)]
fn apply_holder_slot_replacement(
    player: Entity,
    holder: Entity,
    target_slot: u16,
    replacement: Option<(ItemStack, u8)>,
    game_mode: Option<&PlayerGameMode>,
    table_present: bool,
    vanilla_requests_present: bool,
    fallback_source: Option<RequestSource>,
    commands: &mut Commands,
) -> bool {
    let slot_ref = SlotRef {
        holder,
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

/// Builds a tagged proxy `ItemStack` with extra custom NBT payload (durability, embedded plates, backpack UID).
pub fn build_equipment_stack_with_custom_nbt(
    item_id: &str,
    count: u8,
    mut extra_nbt: NbtCompound,
    table: &ItemTable,
) -> ItemStack {
    let canonical = canonical_equipment_id(item_id).unwrap_or(item_id);
    let max_stack = equipment_max_stack_size(canonical);
    let clamped_count = Count::new(count.clamp(1, max_stack)).unwrap_or(Count::ONE);
    extra_nbt.put_string(SECTOR0_ITEM_TAG_KEY, canonical.to_owned());
    let kind = resolve_proxy_kind(canonical, table);
    let mut template = mcrs_minecraft_item_component::ItemTemplate::new(kind, clamped_count)
        .set(CustomData(extra_nbt))
        .set(MaxStackSize(i32::from(max_stack)))
        .set(ItemName(Text::translate(
            equipment_translation_key(canonical),
            Vec::new(),
        )))
        .set(ItemModel::from_static(equipment_item_model(canonical)));
    if canonical == ITEM_ID_FPV_GOGGLES {
        template = template.set(Equippable::new(EquippableSlot::Head));
    }
    ItemStack::normalize(template, table)
}

/// Atomically replaces or clears a slot on any inventory holder owned by `player`
/// (e.g. `PlayerHolders.cursor` slot `0`).
#[allow(clippy::too_many_arguments)]
pub fn replace_holder_slot_stack(
    player: Entity,
    holder: Entity,
    target_slot: u16,
    replacement: Option<(ItemStack, u8)>,
    game_mode: Option<&PlayerGameMode>,
    table_present: bool,
    vanilla_requests_present: bool,
    fallback_source: Option<RequestSource>,
    commands: &mut Commands,
) -> bool {
    apply_holder_slot_replacement(
        player,
        holder,
        target_slot,
        replacement,
        game_mode,
        table_present,
        vanilla_requests_present,
        fallback_source,
        commands,
    )
}

/// Atomically replaces or clears any player slot (`0..41`, including chest/head armor slots `38`/`39`).
#[allow(clippy::too_many_arguments)]
pub fn replace_any_slot_stack(
    player: Entity,
    target_slot: u16,
    replacement: Option<(ItemStack, u8)>,
    game_mode: Option<&PlayerGameMode>,
    table_present: bool,
    vanilla_requests_present: bool,
    fallback_source: Option<RequestSource>,
    commands: &mut Commands,
) -> bool {
    if target_slot >= PLAYER_TOTAL_SLOTS {
        return false;
    }
    apply_slot_replacement(
        player,
        target_slot,
        replacement,
        game_mode,
        table_present,
        vanilla_requests_present,
        fallback_source,
        commands,
    )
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
    apply_slot_replacement(
        player,
        target_slot,
        replacement,
        game_mode,
        table_present,
        vanilla_requests_present,
        fallback_source,
        commands,
    )
}

/// Places a single Sector-0 equipment item (`Count = 1`) into an explicit slot index (`0..36`, `39` for goggles, or `40` offhand).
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
    place_equipment_in_slot_with_count(
        player,
        item_id,
        1,
        target_slot,
        game_mode,
        table,
        vanilla_requests_present,
        fallback_source,
        commands,
    )
}

/// Places `count` of `item_id` (within its `MaxStackSize`) into an explicit player inventory slot.
#[allow(clippy::too_many_arguments)]
pub fn place_equipment_in_slot_with_count(
    player: Entity,
    item_id: &str,
    count: u8,
    target_slot: u16,
    game_mode: Option<&PlayerGameMode>,
    table: Option<&ItemTable>,
    vanilla_requests_present: bool,
    fallback_source: Option<RequestSource>,
    commands: &mut Commands,
) -> bool {
    let Some(canonical) = canonical_equipment_id(item_id) else {
        return false;
    };
    if target_slot >= PLAYER_TOTAL_SLOTS {
        return false;
    }
    let target_usize = usize::from(target_slot);
    if ARMOR_SLOTS.contains(&target_usize)
        && (target_usize != HEAD_ARMOR_SLOT || canonical != ITEM_ID_FPV_GOGGLES)
    {
        return false;
    }
    let max_stack = equipment_max_stack_size(canonical);
    if count == 0 || count > max_stack {
        return false;
    }
    let Some(table) = table else {
        return false;
    };
    let stack = build_equipment_stack_for_table_with_count(canonical, count, table);
    let actual_count = stack.count().get();
    apply_slot_replacement(
        player,
        target_slot,
        Some((stack, actual_count)),
        game_mode,
        true,
        vanilla_requests_present,
        fallback_source,
        commands,
    )
}

/// Places a single Sector-0 equipment stack into `requested_hotbar_slot` or the first empty inventory slot.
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
    give_equipment_item_with_count(
        player,
        item_id,
        1,
        requested_hotbar_slot,
        allow_duplicate,
        slots,
        game_mode,
        custom_data,
        None,
        table,
        vanilla_requests_present,
        fallback_source,
        commands,
    )
}

/// Places `count` of a Sector-0 equipment item into `requested_hotbar_slot` / main inventory (`0..36`),
/// merging into partial stacks when `counts` is provided and splitting across free slots if needed.
/// Atomically returns `false` without mutating inventory if the full `count` cannot fit.
#[allow(clippy::too_many_arguments)]
pub fn give_equipment_item_with_count(
    player: Entity,
    item_id: &str,
    count: u8,
    requested_hotbar_slot: Option<u8>,
    allow_duplicate: bool,
    slots: &Slots,
    game_mode: Option<&PlayerGameMode>,
    custom_data: &Query<&CustomData>,
    counts: Option<&Query<&Count>>,
    table: Option<&ItemTable>,
    vanilla_requests_present: bool,
    fallback_source: Option<RequestSource>,
    commands: &mut Commands,
) -> bool {
    let Some(canonical) = canonical_equipment_id(item_id) else {
        return false;
    };
    if count == 0
        || !can_dispatch_slot_write(game_mode, table, vanilla_requests_present, fallback_source)
    {
        return false;
    }
    if !allow_duplicate && player_has_item_anywhere(slots, custom_data, canonical) {
        return false;
    }

    let max_stack = equipment_max_stack_size(canonical);
    let mut occupied = [false; MAIN_INVENTORY_SLOTS as usize];
    for (idx, occ) in occupied.iter_mut().enumerate() {
        *occ = slots.get(idx).is_some();
    }

    let mut writes: Vec<(u16, u8)> = Vec::new();
    let mut remaining = count;

    if allow_duplicate
        && max_stack > 1
        && let Some(counts_q) = counts
    {
        let mut merge_order = Vec::with_capacity(MAIN_INVENTORY_SLOTS as usize);
        if let Some(req) = requested_hotbar_slot.filter(|&s| usize::from(s) < HOTBAR_SLOTS) {
            merge_order.push(u16::from(req));
        }
        for idx in 0..MAIN_INVENTORY_SLOTS {
            if Some(idx) != requested_hotbar_slot.map(u16::from) {
                merge_order.push(idx);
            }
        }
        for idx in merge_order {
            if remaining == 0 {
                break;
            }
            let Some(stack) = slots.get(usize::from(idx)) else {
                continue;
            };
            let matches_id = custom_data
                .get(stack)
                .ok()
                .and_then(stack_equipment_id_from_custom_data)
                == Some(canonical);
            if !matches_id {
                continue;
            }
            let cur = counts_q.get(stack).map_or(1, |c| c.get());
            if cur >= max_stack {
                continue;
            }
            let add = remaining.min(max_stack - cur);
            writes.push((idx, cur + add));
            remaining -= add;
        }
    }

    let mut prefer = requested_hotbar_slot;
    while remaining > 0 {
        let Some(target_slot) =
            find_available_equipment_slot(prefer.take(), |idx| occupied[usize::from(idx)])
        else {
            return false;
        };
        occupied[usize::from(target_slot)] = true;
        let put = remaining.min(max_stack);
        writes.push((target_slot, put));
        remaining -= put;
    }

    for (slot_idx, final_count) in writes {
        if !place_equipment_in_slot_with_count(
            player,
            canonical,
            final_count,
            slot_idx,
            game_mode,
            table,
            vanilla_requests_present,
            fallback_source,
            commands,
        ) {
            return false;
        }
    }
    true
}

/// Atomically consumes `count` of `item_id` from the player's slots (`preferred_slot`, hotbar, offhand,
/// main inventory, and head slot for `fpv_goggles`). Returns `false` with zero side effects if fewer
/// than `count` items exist.
#[allow(clippy::too_many_arguments)]
pub fn consume_equipment_item(
    player: Entity,
    item_id: &str,
    count: u8,
    preferred_slot: Option<u16>,
    slots: &Slots,
    custom_data: &Query<&CustomData>,
    counts: &Query<&Count>,
    commands: &mut Commands,
) -> bool {
    let mut empty = HashMap::new();
    consume_equipment_item_with_overlay(
        player,
        item_id,
        count,
        preferred_slot,
        slots,
        custom_data,
        counts,
        &mut empty,
        commands,
    )
}

/// Variant of [`consume_equipment_item`] tracking per-stack pre-flush remaining counts in
/// `stack_remaining`, allowing repeated consumptions across split stacks within the same tick.
#[allow(clippy::too_many_arguments)]
pub fn consume_equipment_item_with_overlay(
    _player: Entity,
    item_id: &str,
    count: u8,
    preferred_slot: Option<u16>,
    slots: &Slots,
    custom_data: &Query<&CustomData>,
    counts: &Query<&Count>,
    stack_remaining: &mut HashMap<Entity, u8>,
    commands: &mut Commands,
) -> bool {
    let Some(canonical) = canonical_equipment_id(item_id) else {
        return false;
    };
    if count == 0 {
        return false;
    }

    let limit = slots.len().min(usize::from(PLAYER_TOTAL_SLOTS));
    let mut search_order: Vec<usize> = Vec::with_capacity(limit);
    let mut seen = [false; PLAYER_TOTAL_SLOTS as usize];
    let mut push_slot = |idx: usize| {
        if idx < limit && !seen[idx] && is_valid_equipment_slot_for(idx, canonical) {
            seen[idx] = true;
            search_order.push(idx);
        }
    };

    if let Some(pref) = preferred_slot {
        push_slot(usize::from(pref));
    }
    for idx in 0..HOTBAR_SLOTS {
        push_slot(idx);
    }
    push_slot(OFFHAND_SLOT);
    for idx in HOTBAR_SLOTS..usize::from(MAIN_INVENTORY_SLOTS) {
        push_slot(idx);
    }
    push_slot(HEAD_ARMOR_SLOT);

    let mut matched: Vec<(Entity, u8)> = Vec::new();
    let mut available = 0_u32;
    for idx in search_order {
        let Some(stack) = slots.get(idx) else {
            continue;
        };
        let is_match = custom_data
            .get(stack)
            .ok()
            .and_then(stack_equipment_id_from_custom_data)
            == Some(canonical);
        if !is_match {
            continue;
        }
        let stack_count = stack_remaining
            .get(&stack)
            .copied()
            .unwrap_or_else(|| counts.get(stack).map_or(1, |c| c.get()));
        if stack_count == 0 {
            continue;
        }
        matched.push((stack, stack_count));
        available = available.saturating_add(u32::from(stack_count));
        if available >= u32::from(count) {
            break;
        }
    }

    if available < u32::from(count) {
        return false;
    }

    let mut rem = count;
    for (stack, stack_count) in matched {
        if rem == 0 {
            break;
        }
        let take = rem.min(stack_count);
        stack_remaining.insert(stack, stack_count - take);
        commands.entity(stack).consume(take);
        rem -= take;
    }
    true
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_31_equipment_ids_resolve_distinct_metadata_and_head_slot_goggles() {
        assert_eq!(ALL_EQUIPMENT_ITEM_IDS.len(), 31);
        assert!(ALL_EQUIPMENT_ITEM_IDS.contains(&ITEM_ID_SHAHED_136));
        assert!(ALL_EQUIPMENT_ITEM_IDS.contains(&ITEM_ID_LANCET_3));
        assert_eq!(equipment_max_stack_size(ITEM_ID_SHAHED_136), 1);
        assert_eq!(equipment_max_stack_size(ITEM_ID_LANCET_3), 1);
        for &id in ALL_EQUIPMENT_ITEM_IDS {
            assert_eq!(canonical_equipment_id(id), Some(id));
            assert_eq!(equipment_translation_key(id), format!("item.sector0.{id}"));
            assert_eq!(
                equipment_item_model(id).to_string(),
                format!("sector0:{id}")
            );
            let stack = build_equipment_stack_with_count(id, 4);
            assert!(stack.count().get() >= 1);
            assert!(stack.count().get() <= equipment_max_stack_size(id));
        }
        assert_eq!(canonical_equipment_id("nonexistent_item"), None);

        let m67 = build_equipment_stack_with_count(ITEM_ID_M67_FRAG_GRENADE, 4);
        let goggles = build_equipment_stack(ITEM_ID_FPV_GOGGLES);
        assert_eq!(goggles.count().get(), 1);
        assert_eq!(m67.count().get(), 4);
        assert_eq!(
            build_equipment_stack_with_count(ITEM_ID_FPV_GOGGLES, 4)
                .count()
                .get(),
            1
        );
        assert_eq!(
            build_equipment_stack_with_count(ITEM_ID_M67_FRAG_GRENADE, 64)
                .count()
                .get(),
            16
        );
        assert_eq!(HEAD_ARMOR_SLOT, 39);
        assert_eq!(OFFHAND_SLOT, 40);
        assert!(ARMOR_SLOTS.contains(&HEAD_ARMOR_SLOT));
    }
}
