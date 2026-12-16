use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Commands, Query};
use mcrs_minecraft_engine_item::{RequestSource, Slots};
use mcrs_minecraft_game_mode::PlayerGameMode;
use mcrs_minecraft_item_component::{
    Count, CustomData, ItemModel, ItemName, ItemTemplate, Kind, MaxStackSize,
};
use mcrs_minecraft_item_stack::{ItemStack, NameLookup, NameTable, Prototypes};
use mcrs_minecraft_item_table::ItemTable;
use mcrs_minecraft_nbt::compound::NbtCompound;
use mcrs_minecraft_resource::{ResourceLocation, rl};
use mcrs_minecraft_text::Text;
use sector0_medical::{MedItemKind, ProvisionKind};

use crate::equipment_items::{SECTOR0_ITEM_TAG_KEY, replace_slot_stack};

pub const ITEM_ID_FIELD_PLASTER: &str = "field_plaster";
pub const ITEM_ID_ASEPTIC_BANDAGE: &str = "aseptic_bandage";
pub const ITEM_ID_TOURNIQUET_CAT: &str = "tourniquet_cat";
pub const ITEM_ID_ALU_SPLINT: &str = "alu_splint";
pub const ITEM_ID_IFAK_MEDKIT: &str = "ifak_medkit";
pub const ITEM_ID_CMS_KIT: &str = "cms_kit";
pub const ITEM_ID_ANALGIN_BLISTER: &str = "analgin_blister";
pub const ITEM_ID_CHARCOAL_BLISTER: &str = "charcoal_blister";
pub const ITEM_ID_ADRENALINE_SYRINGE: &str = "adrenaline_syringe";
pub const ITEM_ID_MORPHINE_SYRINGE: &str = "morphine_syringe";

pub const ITEM_ID_CANTEEN_WATER: &str = "canteen_water";
pub const ITEM_ID_WATER_BOTTLE: &str = "water_bottle";
pub const ITEM_ID_MRE_RATION: &str = "mre_ration";
pub const ITEM_ID_TUSHONKA_CAN: &str = "tushonka_can";
pub const ITEM_ID_RATION_BAR: &str = "ration_bar";
pub const ITEM_ID_ENERGY_DRINK: &str = "energy_drink";

pub const ALL_MEDICAL_AND_PROVISION_IDS: &[&str] = &[
    ITEM_ID_FIELD_PLASTER,
    ITEM_ID_ASEPTIC_BANDAGE,
    ITEM_ID_TOURNIQUET_CAT,
    ITEM_ID_ALU_SPLINT,
    ITEM_ID_IFAK_MEDKIT,
    ITEM_ID_CMS_KIT,
    ITEM_ID_ANALGIN_BLISTER,
    ITEM_ID_CHARCOAL_BLISTER,
    ITEM_ID_ADRENALINE_SYRINGE,
    ITEM_ID_MORPHINE_SYRINGE,
    ITEM_ID_CANTEEN_WATER,
    ITEM_ID_WATER_BOTTLE,
    ITEM_ID_MRE_RATION,
    ITEM_ID_TUSHONKA_CAN,
    ITEM_ID_RATION_BAR,
    ITEM_ID_ENERGY_DRINK,
];

pub const SECTOR0_MED_CHARGES_KEY: &str = "sector0_med_charges";
pub const SECTOR0_MED_MAX_CHARGES_KEY: &str = "sector0_med_max_charges";
pub const SECTOR0_BLISTER_MASK_KEY: &str = "sector0_blister_mask";

const MAIN_INVENTORY_SLOTS: u16 = 36;

/// Canonical static item ID lookup for all 10 medical and 6 provision items.
pub fn canonical_medical_or_provision_id(raw: &str) -> Option<&'static str> {
    match raw {
        ITEM_ID_FIELD_PLASTER => Some(ITEM_ID_FIELD_PLASTER),
        ITEM_ID_ASEPTIC_BANDAGE => Some(ITEM_ID_ASEPTIC_BANDAGE),
        ITEM_ID_TOURNIQUET_CAT => Some(ITEM_ID_TOURNIQUET_CAT),
        ITEM_ID_ALU_SPLINT => Some(ITEM_ID_ALU_SPLINT),
        ITEM_ID_IFAK_MEDKIT => Some(ITEM_ID_IFAK_MEDKIT),
        ITEM_ID_CMS_KIT => Some(ITEM_ID_CMS_KIT),
        ITEM_ID_ANALGIN_BLISTER => Some(ITEM_ID_ANALGIN_BLISTER),
        ITEM_ID_CHARCOAL_BLISTER => Some(ITEM_ID_CHARCOAL_BLISTER),
        ITEM_ID_ADRENALINE_SYRINGE => Some(ITEM_ID_ADRENALINE_SYRINGE),
        ITEM_ID_MORPHINE_SYRINGE => Some(ITEM_ID_MORPHINE_SYRINGE),
        ITEM_ID_CANTEEN_WATER => Some(ITEM_ID_CANTEEN_WATER),
        ITEM_ID_WATER_BOTTLE => Some(ITEM_ID_WATER_BOTTLE),
        ITEM_ID_MRE_RATION => Some(ITEM_ID_MRE_RATION),
        ITEM_ID_TUSHONKA_CAN => Some(ITEM_ID_TUSHONKA_CAN),
        ITEM_ID_RATION_BAR => Some(ITEM_ID_RATION_BAR),
        ITEM_ID_ENERGY_DRINK => Some(ITEM_ID_ENERGY_DRINK),
        _ => None,
    }
}

pub fn med_item_kind_from_id(item_id: &str) -> Option<MedItemKind> {
    match item_id {
        ITEM_ID_FIELD_PLASTER => Some(MedItemKind::FieldPlaster),
        ITEM_ID_ASEPTIC_BANDAGE => Some(MedItemKind::AsepticBandage),
        ITEM_ID_TOURNIQUET_CAT => Some(MedItemKind::TourniquetCat),
        ITEM_ID_ALU_SPLINT => Some(MedItemKind::AluSplint),
        ITEM_ID_IFAK_MEDKIT => Some(MedItemKind::IfakMedkit),
        ITEM_ID_CMS_KIT => Some(MedItemKind::CmsKit),
        ITEM_ID_ANALGIN_BLISTER => Some(MedItemKind::AnalginBlister),
        ITEM_ID_CHARCOAL_BLISTER => Some(MedItemKind::CharcoalBlister),
        ITEM_ID_ADRENALINE_SYRINGE => Some(MedItemKind::AdrenalineSyringe),
        ITEM_ID_MORPHINE_SYRINGE => Some(MedItemKind::MorphineSyringe),
        _ => None,
    }
}

pub fn med_item_id_from_kind(kind: MedItemKind) -> &'static str {
    match kind {
        MedItemKind::FieldPlaster => ITEM_ID_FIELD_PLASTER,
        MedItemKind::AsepticBandage => ITEM_ID_ASEPTIC_BANDAGE,
        MedItemKind::TourniquetCat => ITEM_ID_TOURNIQUET_CAT,
        MedItemKind::AluSplint => ITEM_ID_ALU_SPLINT,
        MedItemKind::IfakMedkit => ITEM_ID_IFAK_MEDKIT,
        MedItemKind::CmsKit => ITEM_ID_CMS_KIT,
        MedItemKind::AnalginBlister => ITEM_ID_ANALGIN_BLISTER,
        MedItemKind::CharcoalBlister => ITEM_ID_CHARCOAL_BLISTER,
        MedItemKind::AdrenalineSyringe => ITEM_ID_ADRENALINE_SYRINGE,
        MedItemKind::MorphineSyringe => ITEM_ID_MORPHINE_SYRINGE,
    }
}

pub fn provision_kind_from_id(item_id: &str) -> Option<ProvisionKind> {
    match item_id {
        ITEM_ID_CANTEEN_WATER => Some(ProvisionKind::CanteenWater),
        ITEM_ID_WATER_BOTTLE => Some(ProvisionKind::WaterBottle),
        ITEM_ID_MRE_RATION => Some(ProvisionKind::MreRation),
        ITEM_ID_TUSHONKA_CAN => Some(ProvisionKind::TushonkaCan),
        ITEM_ID_RATION_BAR => Some(ProvisionKind::RationBar),
        ITEM_ID_ENERGY_DRINK => Some(ProvisionKind::EnergyDrink),
        _ => None,
    }
}

pub fn default_initial_charges(item_id: &str) -> u16 {
    match item_id {
        ITEM_ID_FIELD_PLASTER | ITEM_ID_TOURNIQUET_CAT | ITEM_ID_ALU_SPLINT => 1,
        ITEM_ID_ASEPTIC_BANDAGE
        | ITEM_ID_TUSHONKA_CAN
        | ITEM_ID_RATION_BAR
        | ITEM_ID_ENERGY_DRINK => 2,
        ITEM_ID_WATER_BOTTLE | ITEM_ID_MRE_RATION => 3,
        ITEM_ID_CHARCOAL_BLISTER | ITEM_ID_CANTEEN_WATER => 4,
        ITEM_ID_CMS_KIT => 5,
        ITEM_ID_ANALGIN_BLISTER => 6,
        ITEM_ID_ADRENALINE_SYRINGE | ITEM_ID_MORPHINE_SYRINGE => 100, // hundredths of 1.00 ml
        ITEM_ID_IFAK_MEDKIT => 300,
        _ => 0,
    }
}

pub fn default_blister_mask(item_id: &str) -> Option<u8> {
    match item_id {
        ITEM_ID_ANALGIN_BLISTER => Some(0b0011_1111),
        ITEM_ID_CHARCOAL_BLISTER => Some(0b0000_1111),
        _ => None,
    }
}

pub fn medical_item_max_stack(item_id: &str) -> u8 {
    match item_id {
        ITEM_ID_FIELD_PLASTER => 6,
        ITEM_ID_ASEPTIC_BANDAGE => 3,
        ITEM_ID_TOURNIQUET_CAT | ITEM_ID_ALU_SPLINT => 2,
        _ => 1,
    }
}

pub fn medical_item_translation_key(item_id: &str) -> &'static str {
    match item_id {
        ITEM_ID_FIELD_PLASTER => "item.sector0.field_plaster",
        ITEM_ID_ASEPTIC_BANDAGE => "item.sector0.aseptic_bandage",
        ITEM_ID_TOURNIQUET_CAT => "item.sector0.tourniquet_cat",
        ITEM_ID_ALU_SPLINT => "item.sector0.alu_splint",
        ITEM_ID_IFAK_MEDKIT => "item.sector0.ifak_medkit",
        ITEM_ID_CMS_KIT => "item.sector0.cms_kit",
        ITEM_ID_ANALGIN_BLISTER => "item.sector0.analgin_blister",
        ITEM_ID_CHARCOAL_BLISTER => "item.sector0.charcoal_blister",
        ITEM_ID_ADRENALINE_SYRINGE => "item.sector0.adrenaline_syringe",
        ITEM_ID_MORPHINE_SYRINGE => "item.sector0.morphine_syringe",
        ITEM_ID_CANTEEN_WATER => "item.sector0.canteen_water",
        ITEM_ID_WATER_BOTTLE => "item.sector0.water_bottle",
        ITEM_ID_MRE_RATION => "item.sector0.mre_ration",
        ITEM_ID_TUSHONKA_CAN => "item.sector0.tushonka_can",
        ITEM_ID_RATION_BAR => "item.sector0.ration_bar",
        ITEM_ID_ENERGY_DRINK => "item.sector0.energy_drink",
        _ => "item.sector0.field_plaster",
    }
}

pub fn medical_item_model(item_id: &str) -> ResourceLocation<'static> {
    match item_id {
        ITEM_ID_FIELD_PLASTER => rl!("sector0:field_plaster"),
        ITEM_ID_ASEPTIC_BANDAGE => rl!("sector0:aseptic_bandage"),
        ITEM_ID_TOURNIQUET_CAT => rl!("sector0:tourniquet_cat"),
        ITEM_ID_ALU_SPLINT => rl!("sector0:alu_splint"),
        ITEM_ID_IFAK_MEDKIT => rl!("sector0:ifak_medkit"),
        ITEM_ID_CMS_KIT => rl!("sector0:cms_kit"),
        ITEM_ID_ANALGIN_BLISTER => rl!("sector0:analgin_blister"),
        ITEM_ID_CHARCOAL_BLISTER => rl!("sector0:charcoal_blister"),
        ITEM_ID_ADRENALINE_SYRINGE => rl!("sector0:adrenaline_syringe"),
        ITEM_ID_MORPHINE_SYRINGE => rl!("sector0:morphine_syringe"),
        ITEM_ID_CANTEEN_WATER => rl!("sector0:canteen_water"),
        ITEM_ID_WATER_BOTTLE => rl!("sector0:water_bottle"),
        ITEM_ID_MRE_RATION => rl!("sector0:mre_ration"),
        ITEM_ID_TUSHONKA_CAN => rl!("sector0:tushonka_can"),
        ITEM_ID_RATION_BAR => rl!("sector0:ration_bar"),
        ITEM_ID_ENERGY_DRINK => rl!("sector0:energy_drink"),
        _ => rl!("sector0:field_plaster"),
    }
}

pub fn proxy_item_resource(item_id: &str) -> Option<ResourceLocation<'static>> {
    match item_id {
        ITEM_ID_FIELD_PLASTER => Some(rl!("minecraft:paper")),
        ITEM_ID_ASEPTIC_BANDAGE => Some(rl!("minecraft:white_wool")),
        ITEM_ID_TOURNIQUET_CAT => Some(rl!("minecraft:lead")),
        ITEM_ID_ALU_SPLINT => Some(rl!("minecraft:stick")),
        ITEM_ID_IFAK_MEDKIT => Some(rl!("minecraft:red_dye")),
        ITEM_ID_CMS_KIT => Some(rl!("minecraft:shears")),
        ITEM_ID_ANALGIN_BLISTER => Some(rl!("minecraft:sugar")),
        ITEM_ID_CHARCOAL_BLISTER => Some(rl!("minecraft:charcoal")),
        ITEM_ID_ADRENALINE_SYRINGE => Some(rl!("minecraft:blaze_rod")),
        ITEM_ID_MORPHINE_SYRINGE => Some(rl!("minecraft:breeze_rod")),
        ITEM_ID_CANTEEN_WATER => Some(rl!("minecraft:potion")),
        ITEM_ID_WATER_BOTTLE => Some(rl!("minecraft:glass_bottle")),
        ITEM_ID_MRE_RATION => Some(rl!("minecraft:cooked_beef")),
        ITEM_ID_TUSHONKA_CAN => Some(rl!("minecraft:rabbit_stew")),
        ITEM_ID_RATION_BAR => Some(rl!("minecraft:cookie")),
        ITEM_ID_ENERGY_DRINK => Some(rl!("minecraft:honey_bottle")),
        _ => None,
    }
}

fn fallback_proxy_kind(item_id: &str) -> Kind {
    let idx = ALL_MEDICAL_AND_PROVISION_IDS
        .iter()
        .position(|&id| id == item_id)
        .unwrap_or(0);
    Kind(1100 + idx as u16)
}

fn resolve_proxy_kind(item_id: &str, table: &ItemTable) -> Kind {
    if let Some(rl) = proxy_item_resource(item_id)
        && let Some(id) = table.id(NameTable::Item, rl)
    {
        return Kind(id);
    }
    let fallback = fallback_proxy_kind(item_id);
    if table.prototypes().prototype(fallback).is_some() {
        return fallback;
    }
    if table.prototypes().prototype(Kind(1)).is_some() {
        return Kind(1);
    }
    fallback
}

fn build_medical_template(
    kind: Kind,
    item_id: &'static str,
    charges: u16,
    blister_mask: Option<u8>,
    count: u8,
) -> ItemTemplate {
    let max_charges = default_initial_charges(item_id);
    let clamped_charges = charges.min(max_charges);
    let mut nbt = NbtCompound::new();
    nbt.put_string(SECTOR0_ITEM_TAG_KEY, item_id.to_owned());
    nbt.put_int(SECTOR0_MED_CHARGES_KEY, i32::from(clamped_charges));
    nbt.put_int(SECTOR0_MED_MAX_CHARGES_KEY, i32::from(max_charges));
    if let Some(default_mask) = default_blister_mask(item_id) {
        let mask =
            blister_mask.unwrap_or_else(|| mask_for_charge_count(default_mask, clamped_charges));
        nbt.put_byte(SECTOR0_BLISTER_MASK_KEY, mask as i8);
    }
    let max_stack = medical_item_max_stack(item_id);
    let safe_count = count.clamp(1, max_stack);
    ItemTemplate::new(kind, Count::new(safe_count).unwrap_or(Count::ONE))
        .set(CustomData(nbt))
        .set(MaxStackSize(i32::from(max_stack)))
        .set(ItemName(Text::translate(
            medical_item_translation_key(item_id),
            Vec::new(),
        )))
        .set(ItemModel::from_static(medical_item_model(item_id)))
}

fn mask_for_charge_count(default_mask: u8, charges: u16) -> u8 {
    let mut out = 0u8;
    let mut kept = 0u16;
    for bit in 0..8 {
        if (default_mask & (1 << bit)) != 0 && kept < charges {
            out |= 1 << bit;
            kept += 1;
        }
    }
    out
}

/// Offline stack constructor for unit tests without a loaded `ItemTable`.
pub fn build_medical_or_provision_stack_offline(item_id: &str, charges: u16) -> Option<ItemStack> {
    let canon = canonical_medical_or_provision_id(item_id)?;
    let template = build_medical_template(fallback_proxy_kind(canon), canon, charges, None, 1);
    Some(ItemStack::normalize(template, &[][..]))
}

/// Builds a tagged proxy `ItemStack` resolving its vanilla item `Kind` against `table`.
pub fn build_medical_or_provision_stack(
    item_id: &str,
    charges: u16,
    table: &ItemTable,
) -> Option<ItemStack> {
    build_medical_or_provision_stack_with_details(item_id, charges, None, 1, table)
}

/// Builds a tagged proxy `ItemStack` with explicit blister bitmask and stack count.
pub fn build_medical_or_provision_stack_with_details(
    item_id: &str,
    charges: u16,
    blister_mask: Option<u8>,
    count: u8,
    table: &ItemTable,
) -> Option<ItemStack> {
    let canon = canonical_medical_or_provision_id(item_id)?;
    let kind = resolve_proxy_kind(canon, table);
    let template = build_medical_template(kind, canon, charges, blister_mask, count);
    Some(ItemStack::normalize(template, table))
}

/// Reads `(canonical_id, current_charges, max_charges)` from a stack's `CustomData`.
pub fn read_medical_charges_from_custom_data(
    data: &CustomData,
) -> Option<(&'static str, u16, u16)> {
    let id = data
        .0
        .get_string(SECTOR0_ITEM_TAG_KEY)
        .and_then(canonical_medical_or_provision_id)?;
    let default_max = default_initial_charges(id);
    let max_charges = data
        .0
        .get_int(SECTOR0_MED_MAX_CHARGES_KEY)
        .and_then(|v| u16::try_from(v).ok())
        .filter(|&v| v > 0)
        .unwrap_or(default_max);
    let charges = data
        .0
        .get_int(SECTOR0_MED_CHARGES_KEY)
        .and_then(|v| u16::try_from(v).ok())
        .unwrap_or(max_charges)
        .min(max_charges);
    Some((id, charges, max_charges))
}

/// Reads the blister cell bitmask from `CustomData` (if this stack is a blister pack).
pub fn read_blister_mask_from_custom_data(data: &CustomData) -> Option<u8> {
    let (id, charges, _) = read_medical_charges_from_custom_data(data)?;
    let default_mask = default_blister_mask(id)?;
    Some(
        data.0
            .get_byte(SECTOR0_BLISTER_MASK_KEY)
            .map(|b| (b as u8) & default_mask)
            .unwrap_or_else(|| mask_for_charge_count(default_mask, charges)),
    )
}

/// Reads `(canonical_id, current_charges, max_charges)` from an explicit player inventory slot.
pub fn read_slot_medical_item(
    slots: &Slots,
    slot: u16,
    custom_data: &Query<&CustomData>,
) -> Option<(&'static str, u16, u16)> {
    if slot >= MAIN_INVENTORY_SLOTS {
        return None;
    }
    let stack = slots.get(usize::from(slot))?;
    let data = custom_data.get(stack).ok()?;
    read_medical_charges_from_custom_data(data)
}

// Inventory reads can display legacy values. A debit must round-trip exactly
// through build_medical_template, which otherwise clamps incompatible counters.
fn checked_charge_stack(
    entity: Entity,
    custom_data: &Query<&CustomData>,
    counts: &Query<&Count>,
) -> Option<(&'static str, u16, u8, Option<u8>)> {
    let data = &custom_data.get(entity).ok()?.0;
    let id = canonical_medical_or_provision_id(data.get_string(SECTOR0_ITEM_TAG_KEY)?)?;
    let charges = u16::try_from(data.get_int(SECTOR0_MED_CHARGES_KEY)?).ok()?;
    let max = u16::try_from(data.get_int(SECTOR0_MED_MAX_CHARGES_KEY)?).ok()?;
    let count = counts.get(entity).ok()?.get();
    if max != default_initial_charges(id) || charges > max || count > medical_item_max_stack(id) {
        return None;
    }
    let cells = if let Some(full) = default_blister_mask(id) {
        let mask = data.get_byte(SECTOR0_BLISTER_MASK_KEY)? as u8;
        if mask & !full != 0 || mask.count_ones() != u32::from(charges) {
            return None;
        }
        Some(mask)
    } else {
        None
    };
    Some((id, charges, count, cells))
}

/// Bind a hold to the actual selected stack, including its ECS generation.
/// Stack identity stays server-side, so two visually identical items cannot be swapped.
pub(crate) fn held_medical_item(
    slots: &Slots,
    selected: &mcrs_minecraft_engine_item::Selected,
    custom_data: &Query<&CustomData>,
    counts: &Query<&Count>,
) -> Option<sector0_medical::treatment::HeldMedicalItem> {
    let slot = selected.0;
    if slot > 8 {
        return None;
    }
    let entity = slots.get(usize::from(slot))?;
    let (id, charges, count, cells) = checked_charge_stack(entity, custom_data, counts)?;
    Some(sector0_medical::treatment::HeldMedicalItem {
        kind: med_item_kind_from_id(id)?,
        slot,
        stack: entity.to_bits(),
        count,
        charges,
        cells,
    })
}

/// Pure charge consumption calculation.
/// Returns `None` if rejected (unknown item, zero amount, or insufficient charges).
/// Returns `Some(None)` if the item is fully depleted and should be removed from the slot.
/// Returns `Some(Some(remaining))` if the item remains with `remaining` charges
/// (including `canteen_water` at `0`, which stays refillable).
pub fn compute_charge_consumption(
    item_id: &str,
    current_charges: u16,
    amount: u16,
) -> Option<Option<u16>> {
    let canon = canonical_medical_or_provision_id(item_id)?;
    if amount == 0 || current_charges < amount {
        return None;
    }
    let remaining = current_charges - amount;
    if remaining == 0 && canon != ITEM_ID_CANTEEN_WATER {
        Some(None)
    } else {
        Some(Some(remaining))
    }
}

/// Clears `amount` lowest set bits in `current_mask` (or removes explicit `taken_mask` if valid).
pub fn update_blister_mask(
    item_id: &str,
    current_mask: Option<u8>,
    remaining_charges: u16,
    taken_mask: Option<u8>,
) -> Option<u8> {
    let default_mask = default_blister_mask(item_id)?;
    let base = current_mask.unwrap_or(default_mask) & default_mask;
    if let Some(tm) = taken_mask {
        let candidate = base & !tm;
        if candidate.count_ones() as u16 == remaining_charges {
            return Some(candidate);
        }
    }
    Some(mask_for_charge_count(base, remaining_charges))
}

/// Consumes `amount` charges from `slot` (`0..36`) and replaces or clears the `ItemStack` atomically
/// in both Creative and Survival modes (`EquipmentRequestSource`).
#[allow(clippy::too_many_arguments)]
pub fn consume_slot_charges(
    player: Entity,
    slot: u16,
    amount: u16,
    taken_blister_mask: Option<u8>,
    slots: &Slots,
    game_mode: Option<&PlayerGameMode>,
    custom_data: &Query<&CustomData>,
    counts: &Query<&Count>,
    table: Option<&ItemTable>,
    vanilla_requests_present: bool,
    fallback_source: Option<RequestSource>,
    commands: &mut Commands,
) -> bool {
    if slot >= MAIN_INVENTORY_SLOTS {
        return false;
    }
    let Some(table) = table else {
        return false;
    };
    let Some(stack_ent) = slots.get(usize::from(slot)) else {
        return false;
    };
    let Some((item_id, current_charges, stack_count, current_mask)) =
        checked_charge_stack(stack_ent, custom_data, counts)
    else {
        return false;
    };
    let Some(next_charges) = compute_charge_consumption(item_id, current_charges, amount) else {
        return false;
    };

    let replacement = match next_charges {
        None => {
            if stack_count > 1 {
                let fresh = default_initial_charges(item_id);
                let Some(next) = build_medical_or_provision_stack_with_details(
                    item_id,
                    fresh,
                    default_blister_mask(item_id),
                    stack_count - 1,
                    table,
                ) else {
                    return false;
                };
                Some((next, stack_count - 1))
            } else {
                None
            }
        }
        Some(rem) => {
            let next_mask = update_blister_mask(item_id, current_mask, rem, taken_blister_mask);
            let Some(stack) = build_medical_or_provision_stack_with_details(
                item_id,
                rem,
                next_mask,
                stack_count,
                table,
            ) else {
                return false;
            };
            Some((stack, stack_count))
        }
    };

    replace_slot_stack(
        player,
        slot,
        replacement,
        game_mode,
        true,
        vanilla_requests_present,
        fallback_source,
        commands,
    )
}

/// Refills `canteen_water` in `slot` back to its full 4 sips.
#[allow(clippy::too_many_arguments)]
pub fn refill_canteen_slot(
    player: Entity,
    slot: u16,
    slots: &Slots,
    game_mode: Option<&PlayerGameMode>,
    custom_data: &Query<&CustomData>,
    table: Option<&ItemTable>,
    vanilla_requests_present: bool,
    fallback_source: Option<RequestSource>,
    commands: &mut Commands,
) -> bool {
    let Some(table) = table else {
        return false;
    };
    let Some((item_id, charges, max_charges)) = read_slot_medical_item(slots, slot, custom_data)
    else {
        return false;
    };
    if item_id != ITEM_ID_CANTEEN_WATER || charges >= max_charges {
        return false;
    }
    let Some(stack) = build_medical_or_provision_stack(ITEM_ID_CANTEEN_WATER, max_charges, table)
    else {
        return false;
    };
    replace_slot_stack(
        player,
        slot,
        Some((stack, 1)),
        game_mode,
        true,
        vanilla_requests_present,
        fallback_source,
        commands,
    )
}

/// Grants all 16 canonical medical & provision items into distinct free main inventory slots (`0..36`).
/// Returns the number of items actually granted.
#[allow(clippy::too_many_arguments)]
pub fn give_full_medkit(
    player: Entity,
    slots: &Slots,
    game_mode: Option<&PlayerGameMode>,
    table: Option<&ItemTable>,
    vanilla_requests_present: bool,
    fallback_source: Option<RequestSource>,
    commands: &mut Commands,
) -> usize {
    let Some(table) = table else {
        return 0;
    };
    let mut occupied = [false; MAIN_INVENTORY_SLOTS as usize];
    for (idx, slot_used) in occupied.iter_mut().enumerate() {
        *slot_used = slots.get(idx).is_some();
    }
    let mut granted = 0usize;
    for &item_id in ALL_MEDICAL_AND_PROVISION_IDS {
        let Some(target_idx) = occupied.iter().position(|&used| !used) else {
            break;
        };
        let init_charges = default_initial_charges(item_id);
        let Some(stack) = build_medical_or_provision_stack(item_id, init_charges, table) else {
            continue;
        };
        if replace_slot_stack(
            player,
            target_idx as u16,
            Some((stack, 1)),
            game_mode,
            true,
            vanilla_requests_present,
            fallback_source,
            commands,
        ) {
            occupied[target_idx] = true;
            granted += 1;
        }
    }
    granted
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::equipment_items::EquipmentRequestSource;
    use bevy_app::{App, Update};
    use bevy_ecs::prelude::Res;
    use bevy_ecs::system::RunSystemOnce;
    use mcrs_minecraft_engine_item::{ItemAppExt, ItemPlugin};
    use mcrs_minecraft_engine_registries::test_item_table;
    use mcrs_minecraft_game_mode::GameMode;

    #[test]
    fn refill_canteen_slot_refills_empty_and_partial_canteen_to_full() {
        let mut app = App::new();
        app.add_plugins(ItemPlugin::default().in_schedule(Update));
        let source = app
            .allocate_request_source()
            .expect("allocate request source");
        app.insert_resource(EquipmentRequestSource(source));
        app.insert_resource(test_item_table());
        app.finish();
        app.cleanup();

        let player = app
            .world_mut()
            .spawn((Slots::new(36), PlayerGameMode(GameMode::Survival)))
            .id();

        // Place an empty 0/4 canteen in slot 0 and a partially empty water_bottle in slot 1.
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<ItemTable>,
                      eq_src: Res<EquipmentRequestSource>| {
                    let gm = players.get(player).unwrap();
                    let empty_canteen =
                        build_medical_or_provision_stack(ITEM_ID_CANTEEN_WATER, 0, &table).unwrap();
                    assert!(replace_slot_stack(
                        player,
                        0,
                        Some((empty_canteen, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands,
                    ));
                    let bottle =
                        build_medical_or_provision_stack(ITEM_ID_WATER_BOTTLE, 1, &table).unwrap();
                    assert!(replace_slot_stack(
                        player,
                        1,
                        Some((bottle, 1)),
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

        // Refilling empty 0/4 canteen returns true and restores 4/4 charges.
        let refilled = app
            .world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<(&Slots, Option<&PlayerGameMode>)>,
                      cd: Query<&CustomData>,
                      table: Option<Res<ItemTable>>,
                      eq_src: Option<Res<EquipmentRequestSource>>| {
                    let (slots, gm) = players.get(player).unwrap();
                    assert_eq!(
                        read_slot_medical_item(slots, 0, &cd),
                        Some((ITEM_ID_CANTEEN_WATER, 0, 4))
                    );
                    refill_canteen_slot(
                        player,
                        0,
                        slots,
                        gm,
                        &cd,
                        table.as_deref(),
                        false,
                        eq_src.map(|s| s.0),
                        &mut commands,
                    )
                },
            )
            .unwrap();
        assert!(refilled);
        app.update();

        // Already-full 4/4 canteen and non-canteen water_bottle both return false.
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<(&Slots, Option<&PlayerGameMode>)>,
                      cd: Query<&CustomData>,
                      table: Option<Res<ItemTable>>,
                      eq_src: Option<Res<EquipmentRequestSource>>| {
                    let (slots, gm) = players.get(player).unwrap();
                    assert_eq!(
                        read_slot_medical_item(slots, 0, &cd),
                        Some((ITEM_ID_CANTEEN_WATER, 4, 4))
                    );
                    assert!(!refill_canteen_slot(
                        player,
                        0,
                        slots,
                        gm,
                        &cd,
                        table.as_deref(),
                        false,
                        eq_src.as_deref().map(|s| s.0),
                        &mut commands,
                    ));
                    assert!(!refill_canteen_slot(
                        player,
                        1,
                        slots,
                        gm,
                        &cd,
                        table.as_deref(),
                        false,
                        eq_src.as_deref().map(|s| s.0),
                        &mut commands,
                    ));
                },
            )
            .unwrap();
    }
}
