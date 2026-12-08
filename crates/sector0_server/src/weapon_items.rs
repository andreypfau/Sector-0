use std::sync::atomic::{AtomicU64, Ordering};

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
use mcrs_minecraft_nbt::tag::NbtTag;
use mcrs_minecraft_resource::{ResourceLocation, rl};
use mcrs_minecraft_text::Text;
use sector0_weapons::{
    AmmoBoxStack, AttachSlotKind, FireMode, MAX_MAG_CAPACITY, MagazineStack, TacticalMode,
    WeaponCatalog, WeaponInstanceState, WeaponWearState,
};

use crate::equipment_items::{SECTOR0_ITEM_TAG_KEY, replace_slot_stack};

pub const ITEM_ID_AK12_2023: &str = "ak12_2023";
pub const ITEM_ID_M4A1_BLOCK2: &str = "m4a1_block2";

pub const ITEM_ID_OPTIC_1P87: &str = "optic_1p87";
pub const ITEM_ID_OPTIC_EOTECH_EXPS3: &str = "optic_eotech_exps3";
pub const ITEM_ID_OPTIC_1P78_KASHTAN: &str = "optic_1p78_kashtan";
pub const ITEM_ID_OPTIC_ACOG_TA31: &str = "optic_acog_ta31";

pub const ITEM_ID_MUZZLE_AK12_BRAKE: &str = "muzzle_ak12_brake";
pub const ITEM_ID_MUZZLE_AK12_SUPPRESSOR: &str = "muzzle_ak12_suppressor";
pub const ITEM_ID_MUZZLE_M4_SF3P: &str = "muzzle_m4_sf3p";
pub const ITEM_ID_MUZZLE_SOCOM556_RC2: &str = "muzzle_socom556_rc2";

pub const ITEM_ID_GRIP_RK1_VERT: &str = "grip_rk1_vert";
pub const ITEM_ID_GRIP_AFG2_ANGLED: &str = "grip_afg2_angled";

pub const ITEM_ID_TAC_PERST4: &str = "tac_perst4";
pub const ITEM_ID_TAC_PEQ15: &str = "tac_peq15";
pub const ITEM_ID_TAC_KLESH2PS: &str = "tac_klesh2ps";

pub const ITEM_ID_MAG_AK12_30: &str = "mag_ak12_30";
pub const ITEM_ID_MAG_AK_6L31_60: &str = "mag_ak_6l31_60";
pub const ITEM_ID_MAG_PMAG_30: &str = "mag_pmag_30";
pub const ITEM_ID_MAG_SUREFIRE_60: &str = "mag_surefire_60";

pub const ITEM_ID_AMMO_BOX_545: &str = "ammo_box_545";
pub const ITEM_ID_AMMO_BOX_556: &str = "ammo_box_556";

pub const ALL_WEAPON_SYSTEM_ITEM_IDS: &[&str] = &[
    ITEM_ID_AK12_2023,
    ITEM_ID_M4A1_BLOCK2,
    ITEM_ID_OPTIC_1P87,
    ITEM_ID_OPTIC_EOTECH_EXPS3,
    ITEM_ID_OPTIC_1P78_KASHTAN,
    ITEM_ID_OPTIC_ACOG_TA31,
    ITEM_ID_MUZZLE_AK12_BRAKE,
    ITEM_ID_MUZZLE_AK12_SUPPRESSOR,
    ITEM_ID_MUZZLE_M4_SF3P,
    ITEM_ID_MUZZLE_SOCOM556_RC2,
    ITEM_ID_GRIP_RK1_VERT,
    ITEM_ID_GRIP_AFG2_ANGLED,
    ITEM_ID_TAC_PERST4,
    ITEM_ID_TAC_PEQ15,
    ITEM_ID_TAC_KLESH2PS,
    ITEM_ID_MAG_AK12_30,
    ITEM_ID_MAG_AK_6L31_60,
    ITEM_ID_MAG_PMAG_30,
    ITEM_ID_MAG_SUREFIRE_60,
    ITEM_ID_AMMO_BOX_545,
    ITEM_ID_AMMO_BOX_556,
];

pub const SECTOR0_NONCE_KEY: &str = "sector0_nonce";
pub const SECTOR0_CHAMBER_KEY: &str = "sector0_chamber";
pub const SECTOR0_FIRE_MODE_KEY: &str = "sector0_fire_mode";
pub const SECTOR0_TAC_MODE_KEY: &str = "sector0_tac_mode";
pub const SECTOR0_BOLT_OPEN_KEY: &str = "sector0_bolt_open";
pub const SECTOR0_MAG_ID_KEY: &str = "sector0_mag_id";
pub const SECTOR0_MAG_ROUNDS_KEY: &str = "sector0_mag_rounds";
pub const SECTOR0_ATT_OPTIC_KEY: &str = "sector0_att_optic";
pub const SECTOR0_ATT_MUZZLE_KEY: &str = "sector0_att_muzzle";
pub const SECTOR0_ATT_UNDERBARREL_KEY: &str = "sector0_att_underbarrel";
pub const SECTOR0_ATT_TACTICAL_KEY: &str = "sector0_att_tactical";
pub const SECTOR0_SHOTS_TOTAL_KEY: &str = "sector0_shots_total";
pub const SECTOR0_AMMO_ID_KEY: &str = "sector0_ammo_id";
pub const SECTOR0_AMMO_COUNT_KEY: &str = "sector0_ammo_count";

pub const AMMO_ID_545_PP: u8 = 1;
pub const AMMO_ID_545_BS: u8 = 2;
pub const AMMO_ID_545_T: u8 = 3;
pub const AMMO_ID_545_US: u8 = 4;
pub const AMMO_ID_556_M855A1: u8 = 5;
pub const AMMO_ID_556_M995: u8 = 6;
pub const AMMO_ID_556_M856: u8 = 7;

const MAIN_INVENTORY_SLOTS: u16 = 36;
const DEFAULT_AMMO_BOX_CAPACITY: u8 = 30;

static NEXT_ITEM_NONCE: AtomicU64 = AtomicU64::new(1);

/// Allocates a strictly non-zero, monotonically increasing item nonce for anti-dupe slot locks.
pub fn next_item_nonce() -> u64 {
    loop {
        let val = NEXT_ITEM_NONCE.fetch_add(1, Ordering::Relaxed);
        if val != 0 {
            return val;
        }
    }
}

/// Canonical static item ID lookup for all 21 firearms, attachments, magazines, and ammo boxes.
pub fn canonical_weapon_item_id(raw: &str) -> Option<&'static str> {
    match raw {
        ITEM_ID_AK12_2023 => Some(ITEM_ID_AK12_2023),
        ITEM_ID_M4A1_BLOCK2 => Some(ITEM_ID_M4A1_BLOCK2),
        ITEM_ID_OPTIC_1P87 => Some(ITEM_ID_OPTIC_1P87),
        ITEM_ID_OPTIC_EOTECH_EXPS3 => Some(ITEM_ID_OPTIC_EOTECH_EXPS3),
        ITEM_ID_OPTIC_1P78_KASHTAN => Some(ITEM_ID_OPTIC_1P78_KASHTAN),
        ITEM_ID_OPTIC_ACOG_TA31 => Some(ITEM_ID_OPTIC_ACOG_TA31),
        ITEM_ID_MUZZLE_AK12_BRAKE => Some(ITEM_ID_MUZZLE_AK12_BRAKE),
        ITEM_ID_MUZZLE_AK12_SUPPRESSOR => Some(ITEM_ID_MUZZLE_AK12_SUPPRESSOR),
        ITEM_ID_MUZZLE_M4_SF3P => Some(ITEM_ID_MUZZLE_M4_SF3P),
        ITEM_ID_MUZZLE_SOCOM556_RC2 => Some(ITEM_ID_MUZZLE_SOCOM556_RC2),
        ITEM_ID_GRIP_RK1_VERT => Some(ITEM_ID_GRIP_RK1_VERT),
        ITEM_ID_GRIP_AFG2_ANGLED => Some(ITEM_ID_GRIP_AFG2_ANGLED),
        ITEM_ID_TAC_PERST4 => Some(ITEM_ID_TAC_PERST4),
        ITEM_ID_TAC_PEQ15 => Some(ITEM_ID_TAC_PEQ15),
        ITEM_ID_TAC_KLESH2PS => Some(ITEM_ID_TAC_KLESH2PS),
        ITEM_ID_MAG_AK12_30 => Some(ITEM_ID_MAG_AK12_30),
        ITEM_ID_MAG_AK_6L31_60 => Some(ITEM_ID_MAG_AK_6L31_60),
        ITEM_ID_MAG_PMAG_30 => Some(ITEM_ID_MAG_PMAG_30),
        ITEM_ID_MAG_SUREFIRE_60 => Some(ITEM_ID_MAG_SUREFIRE_60),
        ITEM_ID_AMMO_BOX_545 => Some(ITEM_ID_AMMO_BOX_545),
        ITEM_ID_AMMO_BOX_556 => Some(ITEM_ID_AMMO_BOX_556),
        _ => None,
    }
}

pub fn is_weapon_id(item_id: &str) -> bool {
    matches!(item_id, ITEM_ID_AK12_2023 | ITEM_ID_M4A1_BLOCK2)
}

pub fn is_magazine_id(item_id: &str) -> bool {
    matches!(
        item_id,
        ITEM_ID_MAG_AK12_30
            | ITEM_ID_MAG_AK_6L31_60
            | ITEM_ID_MAG_PMAG_30
            | ITEM_ID_MAG_SUREFIRE_60
    )
}

pub fn is_ammo_box_id(item_id: &str) -> bool {
    matches!(item_id, ITEM_ID_AMMO_BOX_545 | ITEM_ID_AMMO_BOX_556)
}

pub fn is_non_mag_attachment_id(item_id: &str) -> bool {
    matches!(
        item_id,
        ITEM_ID_OPTIC_1P87
            | ITEM_ID_OPTIC_EOTECH_EXPS3
            | ITEM_ID_OPTIC_1P78_KASHTAN
            | ITEM_ID_OPTIC_ACOG_TA31
            | ITEM_ID_MUZZLE_AK12_BRAKE
            | ITEM_ID_MUZZLE_AK12_SUPPRESSOR
            | ITEM_ID_MUZZLE_M4_SF3P
            | ITEM_ID_MUZZLE_SOCOM556_RC2
            | ITEM_ID_GRIP_RK1_VERT
            | ITEM_ID_GRIP_AFG2_ANGLED
            | ITEM_ID_TAC_PERST4
            | ITEM_ID_TAC_PEQ15
            | ITEM_ID_TAC_KLESH2PS
    )
}

pub fn weapon_item_translation_key(item_id: &str) -> &'static str {
    match item_id {
        ITEM_ID_AK12_2023 => "item.sector0.ak12_2023",
        ITEM_ID_M4A1_BLOCK2 => "item.sector0.m4a1_block2",
        ITEM_ID_OPTIC_1P87 => "item.sector0.optic_1p87",
        ITEM_ID_OPTIC_EOTECH_EXPS3 => "item.sector0.optic_eotech_exps3",
        ITEM_ID_OPTIC_1P78_KASHTAN => "item.sector0.optic_1p78_kashtan",
        ITEM_ID_OPTIC_ACOG_TA31 => "item.sector0.optic_acog_ta31",
        ITEM_ID_MUZZLE_AK12_BRAKE => "item.sector0.muzzle_ak12_brake",
        ITEM_ID_MUZZLE_AK12_SUPPRESSOR => "item.sector0.muzzle_ak12_suppressor",
        ITEM_ID_MUZZLE_M4_SF3P => "item.sector0.muzzle_m4_sf3p",
        ITEM_ID_MUZZLE_SOCOM556_RC2 => "item.sector0.muzzle_socom556_rc2",
        ITEM_ID_GRIP_RK1_VERT => "item.sector0.grip_rk1_vert",
        ITEM_ID_GRIP_AFG2_ANGLED => "item.sector0.grip_afg2_angled",
        ITEM_ID_TAC_PERST4 => "item.sector0.tac_perst4",
        ITEM_ID_TAC_PEQ15 => "item.sector0.tac_peq15",
        ITEM_ID_TAC_KLESH2PS => "item.sector0.tac_klesh2ps",
        ITEM_ID_MAG_AK12_30 => "item.sector0.mag_ak12_30",
        ITEM_ID_MAG_AK_6L31_60 => "item.sector0.mag_ak_6l31_60",
        ITEM_ID_MAG_PMAG_30 => "item.sector0.mag_pmag_30",
        ITEM_ID_MAG_SUREFIRE_60 => "item.sector0.mag_surefire_60",
        ITEM_ID_AMMO_BOX_545 => "item.sector0.ammo_box_545",
        ITEM_ID_AMMO_BOX_556 => "item.sector0.ammo_box_556",
        _ => "item.sector0.ak12_2023",
    }
}

pub fn ammo_translation_key(ammo_id: u8) -> Option<&'static str> {
    match ammo_id {
        AMMO_ID_545_PP => Some("ammo.sector0.545_pp"),
        AMMO_ID_545_BS => Some("ammo.sector0.545_bs"),
        AMMO_ID_545_T => Some("ammo.sector0.545_t"),
        AMMO_ID_545_US => Some("ammo.sector0.545_us"),
        AMMO_ID_556_M855A1 => Some("ammo.sector0.556_m855a1"),
        AMMO_ID_556_M995 => Some("ammo.sector0.556_m995"),
        AMMO_ID_556_M856 => Some("ammo.sector0.556_m856"),
        _ => None,
    }
}

pub fn ammo_box_id_for_ammo(ammo_id: u8) -> Option<&'static str> {
    match ammo_id {
        AMMO_ID_545_PP | AMMO_ID_545_BS | AMMO_ID_545_T | AMMO_ID_545_US => {
            Some(ITEM_ID_AMMO_BOX_545)
        }
        AMMO_ID_556_M855A1 | AMMO_ID_556_M995 | AMMO_ID_556_M856 => Some(ITEM_ID_AMMO_BOX_556),
        _ => None,
    }
}

pub fn weapon_item_model(item_id: &str) -> ResourceLocation<'static> {
    match item_id {
        ITEM_ID_AK12_2023 => rl!("sector0:ak12_2023"),
        ITEM_ID_M4A1_BLOCK2 => rl!("sector0:m4a1_block2"),
        ITEM_ID_OPTIC_1P87 => rl!("sector0:optic_1p87"),
        ITEM_ID_OPTIC_EOTECH_EXPS3 => rl!("sector0:optic_eotech_exps3"),
        ITEM_ID_OPTIC_1P78_KASHTAN => rl!("sector0:optic_1p78_kashtan"),
        ITEM_ID_OPTIC_ACOG_TA31 => rl!("sector0:optic_acog_ta31"),
        ITEM_ID_MUZZLE_AK12_BRAKE => rl!("sector0:muzzle_ak12_brake"),
        ITEM_ID_MUZZLE_AK12_SUPPRESSOR => rl!("sector0:muzzle_ak12_suppressor"),
        ITEM_ID_MUZZLE_M4_SF3P => rl!("sector0:muzzle_m4_sf3p"),
        ITEM_ID_MUZZLE_SOCOM556_RC2 => rl!("sector0:muzzle_socom556_rc2"),
        ITEM_ID_GRIP_RK1_VERT => rl!("sector0:grip_rk1_vert"),
        ITEM_ID_GRIP_AFG2_ANGLED => rl!("sector0:grip_afg2_angled"),
        ITEM_ID_TAC_PERST4 => rl!("sector0:tac_perst4"),
        ITEM_ID_TAC_PEQ15 => rl!("sector0:tac_peq15"),
        ITEM_ID_TAC_KLESH2PS => rl!("sector0:tac_klesh2ps"),
        ITEM_ID_MAG_AK12_30 => rl!("sector0:mag_ak12_30"),
        ITEM_ID_MAG_AK_6L31_60 => rl!("sector0:mag_ak_6l31_60"),
        ITEM_ID_MAG_PMAG_30 => rl!("sector0:mag_pmag_30"),
        ITEM_ID_MAG_SUREFIRE_60 => rl!("sector0:mag_surefire_60"),
        ITEM_ID_AMMO_BOX_545 => rl!("sector0:ammo_box_545"),
        ITEM_ID_AMMO_BOX_556 => rl!("sector0:ammo_box_556"),
        _ => rl!("sector0:ak12_2023"),
    }
}

pub fn weapon_proxy_item_resource(item_id: &str) -> Option<ResourceLocation<'static>> {
    match item_id {
        ITEM_ID_AK12_2023 => Some(rl!("minecraft:iron_hoe")),
        ITEM_ID_M4A1_BLOCK2 => Some(rl!("minecraft:golden_hoe")),
        ITEM_ID_OPTIC_1P87
        | ITEM_ID_OPTIC_EOTECH_EXPS3
        | ITEM_ID_OPTIC_1P78_KASHTAN
        | ITEM_ID_OPTIC_ACOG_TA31 => Some(rl!("minecraft:amethyst_shard")),
        ITEM_ID_MUZZLE_AK12_BRAKE | ITEM_ID_MUZZLE_AK12_SUPPRESSOR | ITEM_ID_TAC_PERST4 => {
            Some(rl!("minecraft:iron_nugget"))
        }
        ITEM_ID_MUZZLE_M4_SF3P
        | ITEM_ID_MUZZLE_SOCOM556_RC2
        | ITEM_ID_TAC_PEQ15
        | ITEM_ID_TAC_KLESH2PS => Some(rl!("minecraft:gold_nugget")),
        ITEM_ID_GRIP_RK1_VERT
        | ITEM_ID_GRIP_AFG2_ANGLED
        | ITEM_ID_MAG_AK12_30
        | ITEM_ID_MAG_AK_6L31_60
        | ITEM_ID_MAG_PMAG_30
        | ITEM_ID_MAG_SUREFIRE_60 => Some(rl!("minecraft:flint")),
        ITEM_ID_AMMO_BOX_545 => Some(rl!("minecraft:brick")),
        ITEM_ID_AMMO_BOX_556 => Some(rl!("minecraft:nether_brick")),
        _ => None,
    }
}

fn fallback_proxy_kind(item_id: &str) -> Kind {
    let idx = ALL_WEAPON_SYSTEM_ITEM_IDS
        .iter()
        .position(|&id| id == item_id)
        .unwrap_or(0);
    Kind(1200 + idx as u16)
}

fn resolve_proxy_kind(item_id: &str, table: &ItemTable) -> Kind {
    if let Some(rl) = weapon_proxy_item_resource(item_id)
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

/// Writes full firearm NBT fields (Spec §9.3) into `nbt`.
pub fn write_weapon_nbt(nbt: &mut NbtCompound, state: &WeaponInstanceState, nonce: u64) {
    let safe_nonce = if nonce == 0 { next_item_nonce() } else { nonce };
    nbt.put_string(SECTOR0_ITEM_TAG_KEY, state.weapon_id.clone());
    nbt.put_long(SECTOR0_NONCE_KEY, safe_nonce as i64);
    nbt.put_byte(SECTOR0_CHAMBER_KEY, state.chamber_ammo.unwrap_or(0) as i8);
    nbt.put_byte(SECTOR0_FIRE_MODE_KEY, state.fire_mode.wire_tag() as i8);
    nbt.put_byte(SECTOR0_TAC_MODE_KEY, state.tactical_mode.wire_tag() as i8);
    nbt.put_bool(SECTOR0_BOLT_OPEN_KEY, state.bolt_locked_open);

    match &state.mag {
        Some(mag) => {
            nbt.put_string(SECTOR0_MAG_ID_KEY, mag.mag_id.clone());
            let capped: Vec<u8> = mag
                .rounds
                .iter()
                .copied()
                .filter(|&r| r > 0)
                .take(mag.effective_capacity())
                .collect();
            nbt.put(
                SECTOR0_MAG_ROUNDS_KEY,
                NbtTag::ByteArray(capped.into_boxed_slice()),
            );
        }
        None => {
            nbt.put_string(SECTOR0_MAG_ID_KEY, String::new());
            nbt.put(
                SECTOR0_MAG_ROUNDS_KEY,
                NbtTag::ByteArray(Vec::<u8>::new().into_boxed_slice()),
            );
        }
    }

    nbt.put_string(
        SECTOR0_ATT_OPTIC_KEY,
        state
            .attachment_id(AttachSlotKind::Optic)
            .unwrap_or("")
            .to_owned(),
    );
    nbt.put_string(
        SECTOR0_ATT_MUZZLE_KEY,
        state
            .attachment_id(AttachSlotKind::Muzzle)
            .unwrap_or("")
            .to_owned(),
    );
    nbt.put_string(
        SECTOR0_ATT_UNDERBARREL_KEY,
        state
            .attachment_id(AttachSlotKind::Underbarrel)
            .unwrap_or("")
            .to_owned(),
    );
    nbt.put_string(
        SECTOR0_ATT_TACTICAL_KEY,
        state
            .attachment_id(AttachSlotKind::TacticalSide)
            .unwrap_or("")
            .to_owned(),
    );
    let shots_i32 = i32::try_from(state.wear.shots_fired_total).unwrap_or(i32::MAX);
    nbt.put_int(SECTOR0_SHOTS_TOTAL_KEY, shots_i32);
}

fn non_empty_string_opt(nbt: &NbtCompound, key: &str) -> Option<String> {
    nbt.get_string(key)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn read_byte_array(nbt: &NbtCompound, key: &str, max_len: usize) -> Vec<u8> {
    match nbt.get(key) {
        Some(NbtTag::ByteArray(bytes)) => bytes
            .iter()
            .copied()
            .filter(|&b| b > 0)
            .take(max_len)
            .collect(),
        _ => Vec::new(),
    }
}

/// Reads a firearm `WeaponInstanceState` and its `sector0_nonce` from `CustomData`.
pub fn read_weapon_from_custom_data(
    data: &CustomData,
    catalog: &WeaponCatalog,
) -> Option<(WeaponInstanceState, u64)> {
    let nbt = &data.0;
    let raw_id = nbt.get_string(SECTOR0_ITEM_TAG_KEY)?;
    let weapon_def = catalog.weapon(raw_id)?;

    let nonce = nbt.get_long(SECTOR0_NONCE_KEY).map_or(0, |v| v as u64);
    let chamber_raw = nbt.get_byte(SECTOR0_CHAMBER_KEY).map_or(0, |b| b as u8);
    let chamber_ammo =
        (chamber_raw > 0 && catalog.ammo(chamber_raw).is_some()).then_some(chamber_raw);

    let default_fire = weapon_def
        .fire_modes
        .first()
        .copied()
        .unwrap_or(FireMode::Semi);
    let fire_mode = nbt
        .get_byte(SECTOR0_FIRE_MODE_KEY)
        .and_then(|b| FireMode::from_wire_tag(b as u8))
        .unwrap_or(default_fire);

    let tactical_mode = nbt
        .get_byte(SECTOR0_TAC_MODE_KEY)
        .and_then(|b| TacticalMode::from_wire_tag(b as u8))
        .unwrap_or(TacticalMode::Off);

    let bolt_locked_open = nbt.get_byte(SECTOR0_BOLT_OPEN_KEY).is_some_and(|b| b != 0);

    let optic = non_empty_string_opt(nbt, SECTOR0_ATT_OPTIC_KEY);
    let muzzle = non_empty_string_opt(nbt, SECTOR0_ATT_MUZZLE_KEY);
    let underbarrel = non_empty_string_opt(nbt, SECTOR0_ATT_UNDERBARREL_KEY);
    let tactical = non_empty_string_opt(nbt, SECTOR0_ATT_TACTICAL_KEY);
    let mag_id = non_empty_string_opt(nbt, SECTOR0_MAG_ID_KEY);

    let mag = mag_id.as_deref().and_then(|id| {
        let att = catalog.attachment(id)?;
        if att.slot != AttachSlotKind::Mag {
            return None;
        }
        let cap = att.capacity.min(MAX_MAG_CAPACITY as u8);
        let rounds = read_byte_array(nbt, SECTOR0_MAG_ROUNDS_KEY, usize::from(cap));
        Some(MagazineStack {
            mag_id: att.id.clone(),
            capacity: cap,
            rounds,
        })
    });

    let shots_fired_total = nbt
        .get_int(SECTOR0_SHOTS_TOTAL_KEY)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);

    let state = WeaponInstanceState {
        weapon_id: weapon_def.id.clone(),
        chamber_ammo,
        mag: mag.clone(),
        attachments: [optic, muzzle, underbarrel, tactical, mag.map(|m| m.mag_id)],
        fire_mode,
        tactical_mode,
        bolt_locked_open,
        heat_01: 0.0,
        last_shot_ms: 0,
        wear: WeaponWearState {
            shots_fired_total,
            ..weapon_def.wear_defaults
        },
    };
    Some((state, nonce))
}

/// Reads a standalone magazine `(MagazineStack, nonce)` from `CustomData`.
pub fn read_magazine_from_custom_data(
    data: &CustomData,
    catalog: &WeaponCatalog,
) -> Option<(MagazineStack, u64)> {
    let nbt = &data.0;
    let raw_id = nbt.get_string(SECTOR0_ITEM_TAG_KEY)?;
    let att = catalog.attachment(raw_id)?;
    if att.slot != AttachSlotKind::Mag {
        return None;
    }
    let nonce = nbt.get_long(SECTOR0_NONCE_KEY).map_or(0, |v| v as u64);
    let cap = att.capacity.min(MAX_MAG_CAPACITY as u8);
    let rounds = read_byte_array(nbt, SECTOR0_MAG_ROUNDS_KEY, usize::from(cap));
    Some((
        MagazineStack {
            mag_id: att.id.clone(),
            capacity: cap,
            rounds,
        },
        nonce,
    ))
}

/// Reads a standalone non-magazine attachment `(canonical_id, nonce)` from `CustomData`.
pub fn read_attachment_from_custom_data(
    data: &CustomData,
    catalog: &WeaponCatalog,
) -> Option<(&'static str, u64)> {
    let nbt = &data.0;
    let raw_id = nbt.get_string(SECTOR0_ITEM_TAG_KEY)?;
    let canon = canonical_weapon_item_id(raw_id)?;
    let att = catalog.attachment(canon)?;
    if att.slot == AttachSlotKind::Mag {
        return None;
    }
    let nonce = nbt.get_long(SECTOR0_NONCE_KEY).map_or(0, |v| v as u64);
    Some((canon, nonce))
}

/// Reads a standalone ammo box `(box_item_id, AmmoBoxStack, nonce)` from `CustomData`.
pub fn read_ammo_box_from_custom_data(
    data: &CustomData,
    catalog: &WeaponCatalog,
) -> Option<(&'static str, AmmoBoxStack, u64)> {
    let nbt = &data.0;
    let raw_id = nbt.get_string(SECTOR0_ITEM_TAG_KEY)?;
    let canon = canonical_weapon_item_id(raw_id)?;
    if !is_ammo_box_id(canon) {
        return None;
    }
    let cap = catalog
        .ammo_box(canon)
        .map_or(DEFAULT_AMMO_BOX_CAPACITY, |b| b.capacity);
    let nonce = nbt.get_long(SECTOR0_NONCE_KEY).map_or(0, |v| v as u64);
    let ammo_id = nbt.get_byte(SECTOR0_AMMO_ID_KEY).map_or(0, |b| b as u8);
    let count = nbt
        .get_byte(SECTOR0_AMMO_COUNT_KEY)
        .map_or(0, |b| (b as u8).min(cap));
    Some((
        canon,
        AmmoBoxStack {
            ammo_id,
            count,
            capacity: cap,
        },
        nonce,
    ))
}

/// Reads the `sector0_nonce` directly from any weapon-system item's `CustomData`.
pub fn read_item_nonce(data: &CustomData) -> u64 {
    data.0.get_long(SECTOR0_NONCE_KEY).map_or(0, |v| v as u64)
}

fn build_weapon_template(kind: Kind, state: &WeaponInstanceState, nonce: u64) -> ItemTemplate {
    let mut nbt = NbtCompound::new();
    write_weapon_nbt(&mut nbt, state, nonce);
    ItemTemplate::new(kind, Count::ONE)
        .set(CustomData(nbt))
        .set(MaxStackSize(1))
        .set(ItemName(Text::translate(
            weapon_item_translation_key(&state.weapon_id),
            Vec::new(),
        )))
        .set(ItemModel::from_static(weapon_item_model(&state.weapon_id)))
}

fn build_attachment_template(kind: Kind, item_id: &'static str, nonce: u64) -> ItemTemplate {
    let safe_nonce = if nonce == 0 { next_item_nonce() } else { nonce };
    let mut nbt = NbtCompound::new();
    nbt.put_string(SECTOR0_ITEM_TAG_KEY, item_id.to_owned());
    nbt.put_long(SECTOR0_NONCE_KEY, safe_nonce as i64);
    ItemTemplate::new(kind, Count::ONE)
        .set(CustomData(nbt))
        .set(MaxStackSize(1))
        .set(ItemName(Text::translate(
            weapon_item_translation_key(item_id),
            Vec::new(),
        )))
        .set(ItemModel::from_static(weapon_item_model(item_id)))
}

fn build_magazine_template(kind: Kind, mag: &MagazineStack, nonce: u64) -> ItemTemplate {
    let safe_nonce = if nonce == 0 { next_item_nonce() } else { nonce };
    let mut nbt = NbtCompound::new();
    nbt.put_string(SECTOR0_ITEM_TAG_KEY, mag.mag_id.clone());
    nbt.put_long(SECTOR0_NONCE_KEY, safe_nonce as i64);
    let capped: Vec<u8> = mag
        .rounds
        .iter()
        .copied()
        .filter(|&r| r > 0)
        .take(mag.effective_capacity())
        .collect();
    nbt.put(
        SECTOR0_MAG_ROUNDS_KEY,
        NbtTag::ByteArray(capped.into_boxed_slice()),
    );
    ItemTemplate::new(kind, Count::ONE)
        .set(CustomData(nbt))
        .set(MaxStackSize(1))
        .set(ItemName(Text::translate(
            weapon_item_translation_key(&mag.mag_id),
            Vec::new(),
        )))
        .set(ItemModel::from_static(weapon_item_model(&mag.mag_id)))
}

fn build_ammo_box_template(
    kind: Kind,
    box_item_id: &'static str,
    box_stack: AmmoBoxStack,
    nonce: u64,
) -> ItemTemplate {
    let safe_nonce = if nonce == 0 { next_item_nonce() } else { nonce };
    let mut nbt = NbtCompound::new();
    nbt.put_string(SECTOR0_ITEM_TAG_KEY, box_item_id.to_owned());
    nbt.put_long(SECTOR0_NONCE_KEY, safe_nonce as i64);
    nbt.put_byte(SECTOR0_AMMO_ID_KEY, box_stack.ammo_id as i8);
    nbt.put_byte(
        SECTOR0_AMMO_COUNT_KEY,
        box_stack.count.min(box_stack.capacity) as i8,
    );
    let name_key = ammo_translation_key(box_stack.ammo_id)
        .unwrap_or_else(|| weapon_item_translation_key(box_item_id));
    ItemTemplate::new(kind, Count::ONE)
        .set(CustomData(nbt))
        .set(MaxStackSize(1))
        .set(ItemName(Text::translate(name_key, Vec::new())))
        .set(ItemModel::from_static(weapon_item_model(box_item_id)))
}

/// Builds a firearm proxy `ItemStack` resolving its vanilla `Kind` against `table`.
pub fn build_weapon_stack(
    state: &WeaponInstanceState,
    nonce: u64,
    table: &ItemTable,
) -> Option<ItemStack> {
    let canon = canonical_weapon_item_id(&state.weapon_id)?;
    if !is_weapon_id(canon) {
        return None;
    }
    let kind = resolve_proxy_kind(canon, table);
    Some(ItemStack::normalize(
        build_weapon_template(kind, state, nonce),
        table,
    ))
}

/// Offline firearm stack constructor for unit tests without a loaded `ItemTable`.
pub fn build_weapon_stack_offline(state: &WeaponInstanceState, nonce: u64) -> Option<ItemStack> {
    let canon = canonical_weapon_item_id(&state.weapon_id)?;
    if !is_weapon_id(canon) {
        return None;
    }
    Some(ItemStack::normalize(
        build_weapon_template(fallback_proxy_kind(canon), state, nonce),
        &[][..],
    ))
}

/// Builds a standalone non-magazine attachment proxy `ItemStack`.
pub fn build_attachment_stack(item_id: &str, nonce: u64, table: &ItemTable) -> Option<ItemStack> {
    let canon = canonical_weapon_item_id(item_id)?;
    if !is_non_mag_attachment_id(canon) {
        return None;
    }
    let kind = resolve_proxy_kind(canon, table);
    Some(ItemStack::normalize(
        build_attachment_template(kind, canon, nonce),
        table,
    ))
}

/// Offline attachment stack constructor for unit tests.
pub fn build_attachment_stack_offline(item_id: &str, nonce: u64) -> Option<ItemStack> {
    let canon = canonical_weapon_item_id(item_id)?;
    if !is_non_mag_attachment_id(canon) {
        return None;
    }
    Some(ItemStack::normalize(
        build_attachment_template(fallback_proxy_kind(canon), canon, nonce),
        &[][..],
    ))
}

/// Builds a standalone magazine proxy `ItemStack` preserving its LIFO rounds.
pub fn build_magazine_stack(
    mag: &MagazineStack,
    nonce: u64,
    table: &ItemTable,
) -> Option<ItemStack> {
    let canon = canonical_weapon_item_id(&mag.mag_id)?;
    if !is_magazine_id(canon) {
        return None;
    }
    let kind = resolve_proxy_kind(canon, table);
    Some(ItemStack::normalize(
        build_magazine_template(kind, mag, nonce),
        table,
    ))
}

/// Offline magazine stack constructor for unit tests.
pub fn build_magazine_stack_offline(mag: &MagazineStack, nonce: u64) -> Option<ItemStack> {
    let canon = canonical_weapon_item_id(&mag.mag_id)?;
    if !is_magazine_id(canon) {
        return None;
    }
    Some(ItemStack::normalize(
        build_magazine_template(fallback_proxy_kind(canon), mag, nonce),
        &[][..],
    ))
}

/// Builds a standalone ammo box proxy `ItemStack`.
pub fn build_ammo_box_stack(
    box_item_id: &str,
    box_stack: AmmoBoxStack,
    nonce: u64,
    table: &ItemTable,
) -> Option<ItemStack> {
    let canon = canonical_weapon_item_id(box_item_id)?;
    if !is_ammo_box_id(canon) {
        return None;
    }
    let kind = resolve_proxy_kind(canon, table);
    Some(ItemStack::normalize(
        build_ammo_box_template(kind, canon, box_stack, nonce),
        table,
    ))
}

/// Offline ammo box stack constructor for unit tests.
pub fn build_ammo_box_stack_offline(
    box_item_id: &str,
    box_stack: AmmoBoxStack,
    nonce: u64,
) -> Option<ItemStack> {
    let canon = canonical_weapon_item_id(box_item_id)?;
    if !is_ammo_box_id(canon) {
        return None;
    }
    Some(ItemStack::normalize(
        build_ammo_box_template(fallback_proxy_kind(canon), canon, box_stack, nonce),
        &[][..],
    ))
}

/// Reads a firearm from an explicit inventory slot `0..36`.
pub fn read_slot_weapon(
    slots: &Slots,
    slot: u16,
    custom_data: &Query<&CustomData>,
    catalog: &WeaponCatalog,
) -> Option<(WeaponInstanceState, u64)> {
    if slot >= MAIN_INVENTORY_SLOTS {
        return None;
    }
    let stack = slots.get(usize::from(slot))?;
    let data = custom_data.get(stack).ok()?;
    read_weapon_from_custom_data(data, catalog)
}

/// Reads a standalone magazine from an explicit inventory slot `0..36`.
pub fn read_slot_magazine(
    slots: &Slots,
    slot: u16,
    custom_data: &Query<&CustomData>,
    catalog: &WeaponCatalog,
) -> Option<(MagazineStack, u64)> {
    if slot >= MAIN_INVENTORY_SLOTS {
        return None;
    }
    let stack = slots.get(usize::from(slot))?;
    let data = custom_data.get(stack).ok()?;
    read_magazine_from_custom_data(data, catalog)
}

/// Reads a standalone non-magazine attachment from an explicit inventory slot `0..36`.
pub fn read_slot_attachment(
    slots: &Slots,
    slot: u16,
    custom_data: &Query<&CustomData>,
    catalog: &WeaponCatalog,
) -> Option<(&'static str, u64)> {
    if slot >= MAIN_INVENTORY_SLOTS {
        return None;
    }
    let stack = slots.get(usize::from(slot))?;
    let data = custom_data.get(stack).ok()?;
    read_attachment_from_custom_data(data, catalog)
}

/// Reads an ammo box from an explicit inventory slot `0..36`.
pub fn read_slot_ammo_box(
    slots: &Slots,
    slot: u16,
    custom_data: &Query<&CustomData>,
    catalog: &WeaponCatalog,
) -> Option<(&'static str, AmmoBoxStack, u64)> {
    if slot >= MAIN_INVENTORY_SLOTS {
        return None;
    }
    let stack = slots.get(usize::from(slot))?;
    let data = custom_data.get(stack).ok()?;
    read_ammo_box_from_custom_data(data, catalog)
}

/// Builds the full `/s0 give_weapons` proving-ground kit (24 items: AK-12, M4A1, all optics,
/// suppressors, grips, tacticals, spare mags, and all 7 ammo box types).
pub fn build_weapons_loadout_stacks(catalog: &WeaponCatalog, table: &ItemTable) -> Vec<ItemStack> {
    let mut stacks = Vec::with_capacity(24);

    if let Some(ak12) =
        WeaponInstanceState::from_catalog_default(catalog, ITEM_ID_AK12_2023, Some(AMMO_ID_545_PP))
        && let Some(s) = build_weapon_stack(&ak12, next_item_nonce(), table)
    {
        stacks.push(s);
    }
    if let Some(m4) = WeaponInstanceState::from_catalog_default(
        catalog,
        ITEM_ID_M4A1_BLOCK2,
        Some(AMMO_ID_556_M855A1),
    ) && let Some(s) = build_weapon_stack(&m4, next_item_nonce(), table)
    {
        stacks.push(s);
    }

    for &att_id in &[
        ITEM_ID_OPTIC_1P87,
        ITEM_ID_OPTIC_EOTECH_EXPS3,
        ITEM_ID_OPTIC_1P78_KASHTAN,
        ITEM_ID_OPTIC_ACOG_TA31,
        ITEM_ID_MUZZLE_AK12_SUPPRESSOR,
        ITEM_ID_MUZZLE_SOCOM556_RC2,
        ITEM_ID_GRIP_RK1_VERT,
        ITEM_ID_GRIP_AFG2_ANGLED,
        ITEM_ID_TAC_PERST4,
        ITEM_ID_TAC_PEQ15,
        ITEM_ID_TAC_KLESH2PS,
    ] {
        if let Some(s) = build_attachment_stack(att_id, next_item_nonce(), table) {
            stacks.push(s);
        }
    }

    // Extra magazines: 30rd combat mags full, 60rd mags half-filled (30/60) for immediate packing or combat.
    let mag_specs: [(&str, u8, u8, usize); 4] = [
        (ITEM_ID_MAG_AK12_30, 30, AMMO_ID_545_PP, 30),
        (ITEM_ID_MAG_AK_6L31_60, 60, AMMO_ID_545_BS, 30),
        (ITEM_ID_MAG_PMAG_30, 30, AMMO_ID_556_M855A1, 30),
        (ITEM_ID_MAG_SUREFIRE_60, 60, AMMO_ID_556_M995, 30),
    ];
    for (mag_id, cap, ammo_id, count) in mag_specs {
        let mut mag = MagazineStack::new(mag_id, cap);
        for _ in 0..count {
            let _ = mag.push_round(ammo_id);
        }
        if let Some(s) = build_magazine_stack(&mag, next_item_nonce(), table) {
            stacks.push(s);
        }
    }

    // All 7 ammo types in 30-round cardboard packs.
    for &(box_id, ammo_id) in &[
        (ITEM_ID_AMMO_BOX_545, AMMO_ID_545_PP),
        (ITEM_ID_AMMO_BOX_545, AMMO_ID_545_BS),
        (ITEM_ID_AMMO_BOX_545, AMMO_ID_545_T),
        (ITEM_ID_AMMO_BOX_545, AMMO_ID_545_US),
        (ITEM_ID_AMMO_BOX_556, AMMO_ID_556_M855A1),
        (ITEM_ID_AMMO_BOX_556, AMMO_ID_556_M995),
        (ITEM_ID_AMMO_BOX_556, AMMO_ID_556_M856),
    ] {
        let cap = catalog
            .ammo_box(box_id)
            .map_or(DEFAULT_AMMO_BOX_CAPACITY, |b| b.capacity);
        let box_stack = AmmoBoxStack {
            ammo_id,
            count: cap,
            capacity: cap,
        };
        if let Some(s) = build_ammo_box_stack(box_id, box_stack, next_item_nonce(), table) {
            stacks.push(s);
        }
    }

    stacks
}

/// Grants the full `/s0 give_weapons` loadout across distinct empty main inventory slots (`0..36`)
/// in both Survival and Creative modes. Returns the number of items actually placed.
#[allow(clippy::too_many_arguments)]
pub fn give_weapons_loadout(
    player: Entity,
    slots: &Slots,
    game_mode: Option<&PlayerGameMode>,
    catalog: &WeaponCatalog,
    table: Option<&ItemTable>,
    vanilla_requests_present: bool,
    fallback_source: Option<RequestSource>,
    commands: &mut Commands,
) -> usize {
    let Some(table) = table else {
        return 0;
    };
    let mut occupied = [false; MAIN_INVENTORY_SLOTS as usize];
    for (idx, used) in occupied.iter_mut().enumerate() {
        *used = slots.get(idx).is_some();
    }
    let mut granted = 0usize;
    for stack in build_weapons_loadout_stacks(catalog, table) {
        let Some(target_idx) = occupied.iter().position(|&used| !used) else {
            break;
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
    use mcrs_minecraft_item_component::{Builtin, PatchEntry};

    fn test_catalog() -> WeaponCatalog {
        WeaponCatalog::load_from_json(include_str!("../../../assets/weapons/weapons_catalog.json"))
            .expect("embedded weapons catalog loads")
    }

    fn extract_custom_data(stack: &ItemStack) -> &CustomData {
        stack
            .patch()
            .iter()
            .find_map(|entry| match entry {
                PatchEntry::Value(Builtin::CustomData(cd)) => Some(cd),
                _ => None,
            })
            .expect("CustomData present on stack")
    }

    #[test]
    fn weapon_nbt_roundtrips_lifo_rounds_attachments_and_wear_counter() {
        let catalog = test_catalog();
        let mut rifle = WeaponInstanceState::from_catalog_default(
            &catalog,
            ITEM_ID_AK12_2023,
            Some(AMMO_ID_545_PP),
        )
        .expect("AK-12 default builds");

        // Configure custom LIFO mixed magazine (3 tracers at bottom, 2 BS on top), attachments, modes, wear.
        let mut mixed_mag = MagazineStack::new(ITEM_ID_MAG_AK_6L31_60, 60);
        for &ammo_id in &[
            AMMO_ID_545_T,
            AMMO_ID_545_T,
            AMMO_ID_545_T,
            AMMO_ID_545_BS,
            AMMO_ID_545_BS,
        ] {
            assert!(mixed_mag.push_round(ammo_id));
        }
        rifle.mag = Some(mixed_mag.clone());
        rifle.attachments[AttachSlotKind::Optic.index()] = Some(ITEM_ID_OPTIC_1P78_KASHTAN.into());
        rifle.attachments[AttachSlotKind::Muzzle.index()] =
            Some(ITEM_ID_MUZZLE_AK12_SUPPRESSOR.into());
        rifle.attachments[AttachSlotKind::Underbarrel.index()] = Some(ITEM_ID_GRIP_RK1_VERT.into());
        rifle.attachments[AttachSlotKind::TacticalSide.index()] = Some(ITEM_ID_TAC_PERST4.into());
        rifle.attachments[AttachSlotKind::Mag.index()] = Some(ITEM_ID_MAG_AK_6L31_60.into());
        rifle.chamber_ammo = Some(AMMO_ID_545_US);
        rifle.fire_mode = FireMode::Auto;
        rifle.tactical_mode = TacticalMode::LaserIr;
        rifle.bolt_locked_open = true;
        rifle.wear.shots_fired_total = 137;

        let nonce = next_item_nonce();
        let stack = build_weapon_stack_offline(&rifle, nonce).expect("offline rifle stack builds");
        let cd = extract_custom_data(&stack);

        // Verify exact NBT keys from Spec §9.3 exist.
        assert_eq!(
            cd.0.get_string(SECTOR0_ITEM_TAG_KEY),
            Some(ITEM_ID_AK12_2023)
        );
        assert_eq!(cd.0.get_long(SECTOR0_NONCE_KEY), Some(nonce as i64));
        assert_eq!(cd.0.get_int(SECTOR0_SHOTS_TOTAL_KEY), Some(137));

        let (parsed, parsed_nonce) =
            read_weapon_from_custom_data(cd, &catalog).expect("rifle roundtrips from NBT");
        assert_eq!(parsed_nonce, nonce);
        assert_eq!(parsed.weapon_id, ITEM_ID_AK12_2023);
        assert_eq!(parsed.chamber_ammo, Some(AMMO_ID_545_US));
        assert_eq!(parsed.fire_mode, FireMode::Auto);
        assert_eq!(parsed.tactical_mode, TacticalMode::LaserIr);
        assert!(parsed.bolt_locked_open);
        assert_eq!(parsed.wear.shots_fired_total, 137);
        assert_eq!(parsed.attachments, rifle.attachments);
        assert_eq!(parsed.mag, Some(mixed_mag));

        // Verify LIFO firing order is strictly preserved after NBT round-trip.
        let mut mag_after = parsed.mag.expect("magazine present");
        assert_eq!(mag_after.pop_round(), Some(AMMO_ID_545_BS));
        assert_eq!(mag_after.pop_round(), Some(AMMO_ID_545_BS));
        assert_eq!(mag_after.pop_round(), Some(AMMO_ID_545_T));
    }

    #[test]
    fn all_21_weapon_system_items_have_valid_proxies_models_and_roundtrips() {
        let catalog = test_catalog();
        assert_eq!(ALL_WEAPON_SYSTEM_ITEM_IDS.len(), 21);
        for &id in ALL_WEAPON_SYSTEM_ITEM_IDS {
            assert_eq!(canonical_weapon_item_id(id), Some(id));
            assert!(
                weapon_proxy_item_resource(id).is_some(),
                "missing proxy item resource for {id}"
            );
        }

        // Round-trip standalone magazine.
        let mut mag = MagazineStack::new(ITEM_ID_MAG_PMAG_30, 30);
        mag.push_round(AMMO_ID_556_M856);
        mag.push_round(AMMO_ID_556_M995);
        let mag_nonce = next_item_nonce();
        let mag_stack = build_magazine_stack_offline(&mag, mag_nonce).expect("mag stack");
        let (parsed_mag, parsed_mag_nonce) =
            read_magazine_from_custom_data(extract_custom_data(&mag_stack), &catalog)
                .expect("mag roundtrip");
        assert_eq!(parsed_mag_nonce, mag_nonce);
        assert_eq!(parsed_mag, mag);

        // Round-trip ammo box.
        let box_nonce = next_item_nonce();
        let box_in = AmmoBoxStack {
            ammo_id: AMMO_ID_545_BS,
            count: 23,
            capacity: 30,
        };
        let box_stack =
            build_ammo_box_stack_offline(ITEM_ID_AMMO_BOX_545, box_in, box_nonce).expect("box");
        let (box_id, parsed_box, parsed_box_nonce) =
            read_ammo_box_from_custom_data(extract_custom_data(&box_stack), &catalog)
                .expect("box roundtrip");
        assert_eq!(box_id, ITEM_ID_AMMO_BOX_545);
        assert_eq!(parsed_box, box_in);
        assert_eq!(parsed_box_nonce, box_nonce);
    }
}
