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
pub const ITEM_ID_AWM_338: &str = "awm_338";
pub const ITEM_ID_SVDS: &str = "svds";
pub const ITEM_ID_GLOCK17: &str = "glock17";
pub const ITEM_ID_DEAGLE_50: &str = "deagle_50";
pub const ITEM_ID_S0_NOCTURNE: &str = "s0_nocturne";
pub const ITEM_ID_S0_TAIGA: &str = "s0_taiga";
pub const ITEM_ID_S0_RIFT: &str = "s0_rift";
pub const ITEM_ID_S0_STORM: &str = "s0_storm";
pub const ITEM_ID_S0_CINDER: &str = "s0_cinder";
pub const ITEM_ID_S0_SLATE: &str = "s0_slate";
pub const ITEM_ID_S0_EMBER: &str = "s0_ember";
pub const ITEM_ID_S0_DUNE: &str = "s0_dune";
pub const ITEM_ID_S0_OCHRE: &str = "s0_ochre";
pub const ITEM_ID_S0_PKM: &str = "s0_pkm";
pub const ITEM_ID_S0_M249: &str = "s0_m249";
pub const ITEM_ID_S0_M240B: &str = "s0_m240b";
pub const ITEM_ID_S0_RPK74: &str = "s0_rpk74";
pub const ITEM_ID_S0_SV98: &str = "s0_sv98";
pub const ITEM_ID_S0_M24: &str = "s0_m24";
pub const ITEM_ID_S0_M82: &str = "s0_m82";

pub const ITEM_ID_OPTIC_1P87: &str = "optic_1p87";
pub const ITEM_ID_OPTIC_EOTECH_EXPS3: &str = "optic_eotech_exps3";
pub const ITEM_ID_OPTIC_1P78_KASHTAN: &str = "optic_1p78_kashtan";
pub const ITEM_ID_OPTIC_ACOG_TA31: &str = "optic_acog_ta31";
pub const ITEM_ID_OPTIC_PM2_8X: &str = "optic_pm2_8x";
pub const ITEM_ID_OPTIC_PSO1_4X: &str = "optic_pso1_4x";
pub const ITEM_ID_OPTIC_AIMPOINT_T2: &str = "optic_aimpoint_t2";
pub const ITEM_ID_OPTIC_OKP7: &str = "optic_okp7";
pub const ITEM_ID_OPTIC_VORTEX_RAZOR_6X: &str = "optic_vortex_razor_6x";
pub const ITEM_ID_OPTIC_RMR_PISTOL: &str = "optic_rmr_pistol";

pub const ITEM_ID_MUZZLE_AK12_BRAKE: &str = "muzzle_ak12_brake";
pub const ITEM_ID_MUZZLE_AK12_SUPPRESSOR: &str = "muzzle_ak12_suppressor";
pub const ITEM_ID_MUZZLE_M4_SF3P: &str = "muzzle_m4_sf3p";
pub const ITEM_ID_MUZZLE_SOCOM556_RC2: &str = "muzzle_socom556_rc2";
pub const ITEM_ID_MUZZLE_AWM_BRAKE: &str = "muzzle_awm_brake";
pub const ITEM_ID_MUZZLE_AWM_SUPPRESSOR: &str = "muzzle_awm_suppressor";
pub const ITEM_ID_MUZZLE_SVDS_FLASH: &str = "muzzle_svds_flash";
pub const ITEM_ID_MUZZLE_PISTOL_9MM_SUPP: &str = "muzzle_pistol_9mm_supp";
pub const ITEM_ID_MUZZLE_SALVO12_SUPP: &str = "muzzle_salvo12_supp";
pub const ITEM_ID_MUZZLE_GK02_BRAKE: &str = "muzzle_gk02_brake";
pub const ITEM_ID_MUZZLE_762_PBS_SUPP: &str = "muzzle_762_pbs_supp";
pub const ITEM_ID_MUZZLE_LMG_HEAVY_COMP: &str = "muzzle_lmg_heavy_comp";

pub const ITEM_ID_GRIP_RK1_VERT: &str = "grip_rk1_vert";
pub const ITEM_ID_GRIP_AFG2_ANGLED: &str = "grip_afg2_angled";
pub const ITEM_ID_GRIP_SE5_EXPRESS: &str = "grip_se5_express";
pub const ITEM_ID_GRIP_B25U_CANTED: &str = "grip_b25u_canted";

pub const ITEM_ID_TAC_PERST4: &str = "tac_perst4";
pub const ITEM_ID_TAC_PEQ15: &str = "tac_peq15";
pub const ITEM_ID_TAC_KLESH2PS: &str = "tac_klesh2ps";
pub const ITEM_ID_TAC_X400_ULTRA: &str = "tac_x400_ultra";
pub const ITEM_ID_TAC_DBAL_PL: &str = "tac_dbal_pl";

pub const ITEM_ID_MAG_AK12_30: &str = "mag_ak12_30";
pub const ITEM_ID_MAG_AK_6L31_60: &str = "mag_ak_6l31_60";
pub const ITEM_ID_MAG_PMAG_30: &str = "mag_pmag_30";
pub const ITEM_ID_MAG_SUREFIRE_60: &str = "mag_surefire_60";
pub const ITEM_ID_MAG_AWM_5: &str = "mag_awm_5";
pub const ITEM_ID_MAG_SVDS_10: &str = "mag_svds_10";
pub const ITEM_ID_MAG_GLOCK_17: &str = "mag_glock_17";
pub const ITEM_ID_MAG_DEAGLE_7: &str = "mag_deagle_7";
pub const ITEM_ID_MAG_SHOTGUN_TUBE_8: &str = "mag_shotgun_tube_8";
pub const ITEM_ID_MAG_SAIGA12_8: &str = "mag_saiga12_8";
pub const ITEM_ID_MAG_PKM_100: &str = "mag_pkm_100";
pub const ITEM_ID_MAG_M249_100: &str = "mag_m249_100";
pub const ITEM_ID_MAG_M240B_100: &str = "mag_m240b_100";
pub const ITEM_ID_MAG_RPK74_45: &str = "mag_rpk74_45";
pub const ITEM_ID_MAG_SV98_10: &str = "mag_sv98_10";
pub const ITEM_ID_MAG_M24_5: &str = "mag_m24_5";
pub const ITEM_ID_MAG_M82_10: &str = "mag_m82_10";

pub const ITEM_ID_AMMO_BOX_545: &str = "ammo_box_545";
pub const ITEM_ID_AMMO_BOX_556: &str = "ammo_box_556";
pub const ITEM_ID_AMMO_BOX_338: &str = "ammo_box_338";
pub const ITEM_ID_AMMO_BOX_762X54: &str = "ammo_box_762x54";
pub const ITEM_ID_AMMO_BOX_9X19: &str = "ammo_box_9x19";
pub const ITEM_ID_AMMO_BOX_50AE: &str = "ammo_box_50ae";
pub const ITEM_ID_AMMO_BOX_12G: &str = "ammo_box_12g";
pub const ITEM_ID_AMMO_BOX_762X51: &str = "ammo_box_762x51";
pub const ITEM_ID_AMMO_BOX_127X99: &str = "ammo_box_127x99";

pub const ALL_WEAPON_SYSTEM_ITEM_IDS: &[&str] = &[
    ITEM_ID_AK12_2023,
    ITEM_ID_M4A1_BLOCK2,
    ITEM_ID_AWM_338,
    ITEM_ID_SVDS,
    ITEM_ID_GLOCK17,
    ITEM_ID_DEAGLE_50,
    ITEM_ID_S0_NOCTURNE,
    ITEM_ID_S0_TAIGA,
    ITEM_ID_S0_RIFT,
    ITEM_ID_S0_STORM,
    ITEM_ID_S0_CINDER,
    ITEM_ID_S0_SLATE,
    ITEM_ID_S0_EMBER,
    ITEM_ID_S0_DUNE,
    ITEM_ID_S0_OCHRE,
    ITEM_ID_S0_PKM,
    ITEM_ID_S0_M249,
    ITEM_ID_S0_M240B,
    ITEM_ID_S0_RPK74,
    ITEM_ID_S0_SV98,
    ITEM_ID_S0_M24,
    ITEM_ID_S0_M82,
    ITEM_ID_OPTIC_1P87,
    ITEM_ID_OPTIC_EOTECH_EXPS3,
    ITEM_ID_OPTIC_1P78_KASHTAN,
    ITEM_ID_OPTIC_ACOG_TA31,
    ITEM_ID_OPTIC_PM2_8X,
    ITEM_ID_OPTIC_PSO1_4X,
    ITEM_ID_OPTIC_AIMPOINT_T2,
    ITEM_ID_OPTIC_OKP7,
    ITEM_ID_OPTIC_VORTEX_RAZOR_6X,
    ITEM_ID_OPTIC_RMR_PISTOL,
    ITEM_ID_MUZZLE_AK12_BRAKE,
    ITEM_ID_MUZZLE_AK12_SUPPRESSOR,
    ITEM_ID_MUZZLE_M4_SF3P,
    ITEM_ID_MUZZLE_SOCOM556_RC2,
    ITEM_ID_MUZZLE_AWM_BRAKE,
    ITEM_ID_MUZZLE_AWM_SUPPRESSOR,
    ITEM_ID_MUZZLE_SVDS_FLASH,
    ITEM_ID_MUZZLE_PISTOL_9MM_SUPP,
    ITEM_ID_MUZZLE_SALVO12_SUPP,
    ITEM_ID_MUZZLE_GK02_BRAKE,
    ITEM_ID_MUZZLE_762_PBS_SUPP,
    ITEM_ID_MUZZLE_LMG_HEAVY_COMP,
    ITEM_ID_GRIP_RK1_VERT,
    ITEM_ID_GRIP_AFG2_ANGLED,
    ITEM_ID_GRIP_SE5_EXPRESS,
    ITEM_ID_GRIP_B25U_CANTED,
    ITEM_ID_TAC_PERST4,
    ITEM_ID_TAC_PEQ15,
    ITEM_ID_TAC_KLESH2PS,
    ITEM_ID_TAC_X400_ULTRA,
    ITEM_ID_TAC_DBAL_PL,
    ITEM_ID_MAG_AK12_30,
    ITEM_ID_MAG_AK_6L31_60,
    ITEM_ID_MAG_PMAG_30,
    ITEM_ID_MAG_SUREFIRE_60,
    ITEM_ID_MAG_AWM_5,
    ITEM_ID_MAG_SVDS_10,
    ITEM_ID_MAG_GLOCK_17,
    ITEM_ID_MAG_DEAGLE_7,
    ITEM_ID_MAG_SHOTGUN_TUBE_8,
    ITEM_ID_MAG_SAIGA12_8,
    ITEM_ID_MAG_PKM_100,
    ITEM_ID_MAG_M249_100,
    ITEM_ID_MAG_M240B_100,
    ITEM_ID_MAG_RPK74_45,
    ITEM_ID_MAG_SV98_10,
    ITEM_ID_MAG_M24_5,
    ITEM_ID_MAG_M82_10,
    ITEM_ID_AMMO_BOX_545,
    ITEM_ID_AMMO_BOX_556,
    ITEM_ID_AMMO_BOX_338,
    ITEM_ID_AMMO_BOX_762X54,
    ITEM_ID_AMMO_BOX_9X19,
    ITEM_ID_AMMO_BOX_50AE,
    ITEM_ID_AMMO_BOX_12G,
    ITEM_ID_AMMO_BOX_762X51,
    ITEM_ID_AMMO_BOX_127X99,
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
pub const AMMO_ID_338_FMJ: u8 = 8;
pub const AMMO_ID_338_AP: u8 = 9;
pub const AMMO_ID_762X54_LPS: u8 = 10;
pub const AMMO_ID_762X54_SNB: u8 = 11;
pub const AMMO_ID_9X19_PST: u8 = 12;
pub const AMMO_ID_9X19_AP63: u8 = 13;
pub const AMMO_ID_50AE_JHP: u8 = 14;
pub const AMMO_ID_50AE_FMJ: u8 = 15;
pub const AMMO_ID_12G_BUCK: u8 = 16;
pub const AMMO_ID_12G_SLUG: u8 = 17;
pub const AMMO_ID_762X51_FMJ: u8 = 18;
pub const AMMO_ID_127X99_FMJ: u8 = 19;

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

/// Canonical static item ID lookup for all 51 firearms, attachments, magazines, and ammo boxes.
pub fn canonical_weapon_item_id(raw: &str) -> Option<&'static str> {
    ALL_WEAPON_SYSTEM_ITEM_IDS.iter().copied().find(|&id| id == raw)
}

pub fn is_weapon_id(item_id: &str) -> bool {
    matches!(
        item_id,
        ITEM_ID_AK12_2023
            | ITEM_ID_M4A1_BLOCK2
            | ITEM_ID_AWM_338
            | ITEM_ID_SVDS
            | ITEM_ID_GLOCK17
            | ITEM_ID_DEAGLE_50
            | ITEM_ID_S0_NOCTURNE
            | ITEM_ID_S0_TAIGA
            | ITEM_ID_S0_RIFT
            | ITEM_ID_S0_STORM
            | ITEM_ID_S0_CINDER
            | ITEM_ID_S0_SLATE
            | ITEM_ID_S0_EMBER
            | ITEM_ID_S0_DUNE
            | ITEM_ID_S0_OCHRE
            | ITEM_ID_S0_PKM
            | ITEM_ID_S0_M249
            | ITEM_ID_S0_M240B
            | ITEM_ID_S0_RPK74
            | ITEM_ID_S0_SV98
            | ITEM_ID_S0_M24
            | ITEM_ID_S0_M82
    )
}

pub fn is_magazine_id(item_id: &str) -> bool {
    matches!(
        item_id,
        ITEM_ID_MAG_AK12_30
            | ITEM_ID_MAG_AK_6L31_60
            | ITEM_ID_MAG_PMAG_30
            | ITEM_ID_MAG_SUREFIRE_60
            | ITEM_ID_MAG_AWM_5
            | ITEM_ID_MAG_SVDS_10
            | ITEM_ID_MAG_GLOCK_17
            | ITEM_ID_MAG_DEAGLE_7
            | ITEM_ID_MAG_SHOTGUN_TUBE_8
            | ITEM_ID_MAG_SAIGA12_8
            | ITEM_ID_MAG_PKM_100
            | ITEM_ID_MAG_M249_100
            | ITEM_ID_MAG_M240B_100
            | ITEM_ID_MAG_RPK74_45
            | ITEM_ID_MAG_SV98_10
            | ITEM_ID_MAG_M24_5
            | ITEM_ID_MAG_M82_10
    )
}

pub fn is_ammo_box_id(item_id: &str) -> bool {
    matches!(
        item_id,
        ITEM_ID_AMMO_BOX_545
            | ITEM_ID_AMMO_BOX_556
            | ITEM_ID_AMMO_BOX_338
            | ITEM_ID_AMMO_BOX_762X54
            | ITEM_ID_AMMO_BOX_9X19
            | ITEM_ID_AMMO_BOX_50AE
            | ITEM_ID_AMMO_BOX_12G
            | ITEM_ID_AMMO_BOX_762X51
            | ITEM_ID_AMMO_BOX_127X99
    )
}

pub fn is_non_mag_attachment_id(item_id: &str) -> bool {
    matches!(
        item_id,
        ITEM_ID_OPTIC_1P87
            | ITEM_ID_OPTIC_EOTECH_EXPS3
            | ITEM_ID_OPTIC_1P78_KASHTAN
            | ITEM_ID_OPTIC_ACOG_TA31
            | ITEM_ID_OPTIC_PM2_8X
            | ITEM_ID_OPTIC_PSO1_4X
            | ITEM_ID_OPTIC_AIMPOINT_T2
            | ITEM_ID_OPTIC_OKP7
            | ITEM_ID_OPTIC_VORTEX_RAZOR_6X
            | ITEM_ID_OPTIC_RMR_PISTOL
            | ITEM_ID_MUZZLE_AK12_BRAKE
            | ITEM_ID_MUZZLE_AK12_SUPPRESSOR
            | ITEM_ID_MUZZLE_M4_SF3P
            | ITEM_ID_MUZZLE_SOCOM556_RC2
            | ITEM_ID_MUZZLE_AWM_BRAKE
            | ITEM_ID_MUZZLE_AWM_SUPPRESSOR
            | ITEM_ID_MUZZLE_SVDS_FLASH
            | ITEM_ID_MUZZLE_PISTOL_9MM_SUPP
            | ITEM_ID_MUZZLE_SALVO12_SUPP
            | ITEM_ID_MUZZLE_GK02_BRAKE
            | ITEM_ID_MUZZLE_762_PBS_SUPP
            | ITEM_ID_MUZZLE_LMG_HEAVY_COMP
            | ITEM_ID_GRIP_RK1_VERT
            | ITEM_ID_GRIP_AFG2_ANGLED
            | ITEM_ID_GRIP_SE5_EXPRESS
            | ITEM_ID_GRIP_B25U_CANTED
            | ITEM_ID_TAC_PERST4
            | ITEM_ID_TAC_PEQ15
            | ITEM_ID_TAC_KLESH2PS
            | ITEM_ID_TAC_X400_ULTRA
            | ITEM_ID_TAC_DBAL_PL
    )
}

pub fn weapon_item_translation_key(item_id: &str) -> &'static str {
    match item_id {
        ITEM_ID_AK12_2023 => "item.sector0.ak12_2023",
        ITEM_ID_M4A1_BLOCK2 => "item.sector0.m4a1_block2",
        ITEM_ID_AWM_338 => "item.sector0.awm_338",
        ITEM_ID_SVDS => "item.sector0.svds",
        ITEM_ID_GLOCK17 => "item.sector0.glock17",
        ITEM_ID_DEAGLE_50 => "item.sector0.deagle_50",
        ITEM_ID_S0_NOCTURNE => "item.sector0.s0_nocturne",
        ITEM_ID_S0_TAIGA => "item.sector0.s0_taiga",
        ITEM_ID_S0_RIFT => "item.sector0.s0_rift",
        ITEM_ID_S0_STORM => "item.sector0.s0_storm",
        ITEM_ID_S0_CINDER => "item.sector0.s0_cinder",
        ITEM_ID_S0_SLATE => "item.sector0.s0_slate",
        ITEM_ID_S0_EMBER => "item.sector0.s0_ember",
        ITEM_ID_S0_DUNE => "item.sector0.s0_dune",
        ITEM_ID_S0_OCHRE => "item.sector0.s0_ochre",
        ITEM_ID_S0_PKM => "item.sector0.s0_pkm",
        ITEM_ID_S0_M249 => "item.sector0.s0_m249",
        ITEM_ID_S0_M240B => "item.sector0.s0_m240b",
        ITEM_ID_S0_RPK74 => "item.sector0.s0_rpk74",
        ITEM_ID_S0_SV98 => "item.sector0.s0_sv98",
        ITEM_ID_S0_M24 => "item.sector0.s0_m24",
        ITEM_ID_S0_M82 => "item.sector0.s0_m82",
        ITEM_ID_OPTIC_1P87 => "item.sector0.optic_1p87",
        ITEM_ID_OPTIC_EOTECH_EXPS3 => "item.sector0.optic_eotech_exps3",
        ITEM_ID_OPTIC_1P78_KASHTAN => "item.sector0.optic_1p78_kashtan",
        ITEM_ID_OPTIC_ACOG_TA31 => "item.sector0.optic_acog_ta31",
        ITEM_ID_OPTIC_PM2_8X => "item.sector0.optic_pm2_8x",
        ITEM_ID_OPTIC_PSO1_4X => "item.sector0.optic_pso1_4x",
        ITEM_ID_OPTIC_AIMPOINT_T2 => "item.sector0.optic_aimpoint_t2",
        ITEM_ID_OPTIC_OKP7 => "item.sector0.optic_okp7",
        ITEM_ID_OPTIC_VORTEX_RAZOR_6X => "item.sector0.optic_vortex_razor_6x",
        ITEM_ID_OPTIC_RMR_PISTOL => "item.sector0.optic_rmr_pistol",
        ITEM_ID_MUZZLE_AK12_BRAKE => "item.sector0.muzzle_ak12_brake",
        ITEM_ID_MUZZLE_AK12_SUPPRESSOR => "item.sector0.muzzle_ak12_suppressor",
        ITEM_ID_MUZZLE_M4_SF3P => "item.sector0.muzzle_m4_sf3p",
        ITEM_ID_MUZZLE_SOCOM556_RC2 => "item.sector0.muzzle_socom556_rc2",
        ITEM_ID_MUZZLE_AWM_BRAKE => "item.sector0.muzzle_awm_brake",
        ITEM_ID_MUZZLE_AWM_SUPPRESSOR => "item.sector0.muzzle_awm_suppressor",
        ITEM_ID_MUZZLE_SVDS_FLASH => "item.sector0.muzzle_svds_flash",
        ITEM_ID_MUZZLE_PISTOL_9MM_SUPP => "item.sector0.muzzle_pistol_9mm_supp",
        ITEM_ID_MUZZLE_SALVO12_SUPP => "item.sector0.muzzle_salvo12_supp",
        ITEM_ID_MUZZLE_GK02_BRAKE => "item.sector0.muzzle_gk02_brake",
        ITEM_ID_MUZZLE_762_PBS_SUPP => "item.sector0.muzzle_762_pbs_supp",
        ITEM_ID_MUZZLE_LMG_HEAVY_COMP => "item.sector0.muzzle_lmg_heavy_comp",
        ITEM_ID_GRIP_RK1_VERT => "item.sector0.grip_rk1_vert",
        ITEM_ID_GRIP_AFG2_ANGLED => "item.sector0.grip_afg2_angled",
        ITEM_ID_GRIP_SE5_EXPRESS => "item.sector0.grip_se5_express",
        ITEM_ID_GRIP_B25U_CANTED => "item.sector0.grip_b25u_canted",
        ITEM_ID_TAC_PERST4 => "item.sector0.tac_perst4",
        ITEM_ID_TAC_PEQ15 => "item.sector0.tac_peq15",
        ITEM_ID_TAC_KLESH2PS => "item.sector0.tac_klesh2ps",
        ITEM_ID_TAC_X400_ULTRA => "item.sector0.tac_x400_ultra",
        ITEM_ID_TAC_DBAL_PL => "item.sector0.tac_dbal_pl",
        ITEM_ID_MAG_AK12_30 => "item.sector0.mag_ak12_30",
        ITEM_ID_MAG_AK_6L31_60 => "item.sector0.mag_ak_6l31_60",
        ITEM_ID_MAG_PMAG_30 => "item.sector0.mag_pmag_30",
        ITEM_ID_MAG_SUREFIRE_60 => "item.sector0.mag_surefire_60",
        ITEM_ID_MAG_AWM_5 => "item.sector0.mag_awm_5",
        ITEM_ID_MAG_SVDS_10 => "item.sector0.mag_svds_10",
        ITEM_ID_MAG_GLOCK_17 => "item.sector0.mag_glock_17",
        ITEM_ID_MAG_DEAGLE_7 => "item.sector0.mag_deagle_7",
        ITEM_ID_MAG_SHOTGUN_TUBE_8 => "item.sector0.mag_shotgun_tube_8",
        ITEM_ID_MAG_SAIGA12_8 => "item.sector0.mag_saiga12_8",
        ITEM_ID_MAG_PKM_100 => "item.sector0.mag_pkm_100",
        ITEM_ID_MAG_M249_100 => "item.sector0.mag_m249_100",
        ITEM_ID_MAG_M240B_100 => "item.sector0.mag_m240b_100",
        ITEM_ID_MAG_RPK74_45 => "item.sector0.mag_rpk74_45",
        ITEM_ID_MAG_SV98_10 => "item.sector0.mag_sv98_10",
        ITEM_ID_MAG_M24_5 => "item.sector0.mag_m24_5",
        ITEM_ID_MAG_M82_10 => "item.sector0.mag_m82_10",
        ITEM_ID_AMMO_BOX_545 => "item.sector0.ammo_box_545",
        ITEM_ID_AMMO_BOX_556 => "item.sector0.ammo_box_556",
        ITEM_ID_AMMO_BOX_338 => "item.sector0.ammo_box_338",
        ITEM_ID_AMMO_BOX_762X54 => "item.sector0.ammo_box_762x54",
        ITEM_ID_AMMO_BOX_9X19 => "item.sector0.ammo_box_9x19",
        ITEM_ID_AMMO_BOX_50AE => "item.sector0.ammo_box_50ae",
        ITEM_ID_AMMO_BOX_12G => "item.sector0.ammo_box_12g",
        ITEM_ID_AMMO_BOX_762X51 => "item.sector0.ammo_box_762x51",
        ITEM_ID_AMMO_BOX_127X99 => "item.sector0.ammo_box_127x99",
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
        AMMO_ID_338_FMJ => Some("ammo.sector0.338_fmj"),
        AMMO_ID_338_AP => Some("ammo.sector0.338_ap"),
        AMMO_ID_762X54_LPS => Some("ammo.sector0.762x54_lps"),
        AMMO_ID_762X54_SNB => Some("ammo.sector0.762x54_snb"),
        AMMO_ID_9X19_PST => Some("ammo.sector0.9x19_pst"),
        AMMO_ID_9X19_AP63 => Some("ammo.sector0.9x19_ap63"),
        AMMO_ID_50AE_JHP => Some("ammo.sector0.50ae_jhp"),
        AMMO_ID_50AE_FMJ => Some("ammo.sector0.50ae_fmj"),
        AMMO_ID_12G_BUCK => Some("ammo.sector0.12g_buck"),
        AMMO_ID_12G_SLUG => Some("ammo.sector0.12g_slug"),
        AMMO_ID_762X51_FMJ => Some("ammo.sector0.762x51_fmj"),
        AMMO_ID_127X99_FMJ => Some("ammo.sector0.127x99_fmj"),
        _ => None,
    }
}

pub fn ammo_box_id_for_ammo(ammo_id: u8) -> Option<&'static str> {
    match ammo_id {
        AMMO_ID_545_PP | AMMO_ID_545_BS | AMMO_ID_545_T | AMMO_ID_545_US => {
            Some(ITEM_ID_AMMO_BOX_545)
        }
        AMMO_ID_556_M855A1 | AMMO_ID_556_M995 | AMMO_ID_556_M856 => Some(ITEM_ID_AMMO_BOX_556),
        AMMO_ID_338_FMJ | AMMO_ID_338_AP => Some(ITEM_ID_AMMO_BOX_338),
        AMMO_ID_762X54_LPS | AMMO_ID_762X54_SNB => Some(ITEM_ID_AMMO_BOX_762X54),
        AMMO_ID_9X19_PST | AMMO_ID_9X19_AP63 => Some(ITEM_ID_AMMO_BOX_9X19),
        AMMO_ID_50AE_JHP | AMMO_ID_50AE_FMJ => Some(ITEM_ID_AMMO_BOX_50AE),
        AMMO_ID_12G_BUCK | AMMO_ID_12G_SLUG => Some(ITEM_ID_AMMO_BOX_12G),
        AMMO_ID_762X51_FMJ => Some(ITEM_ID_AMMO_BOX_762X51),
        AMMO_ID_127X99_FMJ => Some(ITEM_ID_AMMO_BOX_127X99),
        _ => None,
    }
}

pub fn weapon_item_model(item_id: &str) -> ResourceLocation<'static> {
    match item_id {
        ITEM_ID_AK12_2023 => rl!("sector0:ak12_2023"),
        ITEM_ID_M4A1_BLOCK2 => rl!("sector0:m4a1_block2"),
        ITEM_ID_AWM_338 => rl!("sector0:awm_338"),
        ITEM_ID_SVDS => rl!("sector0:svds"),
        ITEM_ID_GLOCK17 => rl!("sector0:glock17"),
        ITEM_ID_DEAGLE_50 => rl!("sector0:deagle_50"),
        ITEM_ID_S0_NOCTURNE => rl!("sector0:s0_nocturne"),
        ITEM_ID_S0_TAIGA => rl!("sector0:s0_taiga"),
        ITEM_ID_S0_RIFT => rl!("sector0:s0_rift"),
        ITEM_ID_S0_STORM => rl!("sector0:s0_storm"),
        ITEM_ID_S0_CINDER => rl!("sector0:s0_cinder"),
        ITEM_ID_S0_SLATE => rl!("sector0:s0_slate"),
        ITEM_ID_S0_EMBER => rl!("sector0:s0_ember"),
        ITEM_ID_S0_DUNE => rl!("sector0:s0_dune"),
        ITEM_ID_S0_OCHRE => rl!("sector0:s0_ochre"),
        ITEM_ID_S0_PKM => rl!("sector0:s0_pkm"),
        ITEM_ID_S0_M249 => rl!("sector0:s0_m249"),
        ITEM_ID_S0_M240B => rl!("sector0:s0_m240b"),
        ITEM_ID_S0_RPK74 => rl!("sector0:s0_rpk74"),
        ITEM_ID_S0_SV98 => rl!("sector0:s0_sv98"),
        ITEM_ID_S0_M24 => rl!("sector0:s0_m24"),
        ITEM_ID_S0_M82 => rl!("sector0:s0_m82"),
        ITEM_ID_OPTIC_1P87 => rl!("sector0:optic_1p87"),
        ITEM_ID_OPTIC_EOTECH_EXPS3 => rl!("sector0:optic_eotech_exps3"),
        ITEM_ID_OPTIC_1P78_KASHTAN => rl!("sector0:optic_1p78_kashtan"),
        ITEM_ID_OPTIC_ACOG_TA31 => rl!("sector0:optic_acog_ta31"),
        ITEM_ID_OPTIC_PM2_8X => rl!("sector0:optic_pm2_8x"),
        ITEM_ID_OPTIC_PSO1_4X => rl!("sector0:optic_pso1_4x"),
        ITEM_ID_OPTIC_AIMPOINT_T2 => rl!("sector0:optic_aimpoint_t2"),
        ITEM_ID_OPTIC_OKP7 => rl!("sector0:optic_okp7"),
        ITEM_ID_OPTIC_VORTEX_RAZOR_6X => rl!("sector0:optic_vortex_razor_6x"),
        ITEM_ID_OPTIC_RMR_PISTOL => rl!("sector0:optic_rmr_pistol"),
        ITEM_ID_MUZZLE_AK12_BRAKE => rl!("sector0:muzzle_ak12_brake"),
        ITEM_ID_MUZZLE_AK12_SUPPRESSOR => rl!("sector0:muzzle_ak12_suppressor"),
        ITEM_ID_MUZZLE_M4_SF3P => rl!("sector0:muzzle_m4_sf3p"),
        ITEM_ID_MUZZLE_SOCOM556_RC2 => rl!("sector0:muzzle_socom556_rc2"),
        ITEM_ID_MUZZLE_AWM_BRAKE => rl!("sector0:muzzle_awm_brake"),
        ITEM_ID_MUZZLE_AWM_SUPPRESSOR => rl!("sector0:muzzle_awm_suppressor"),
        ITEM_ID_MUZZLE_SVDS_FLASH => rl!("sector0:muzzle_svds_flash"),
        ITEM_ID_MUZZLE_PISTOL_9MM_SUPP => rl!("sector0:muzzle_pistol_9mm_supp"),
        ITEM_ID_MUZZLE_SALVO12_SUPP => rl!("sector0:muzzle_salvo12_supp"),
        ITEM_ID_MUZZLE_GK02_BRAKE => rl!("sector0:muzzle_gk02_brake"),
        ITEM_ID_MUZZLE_762_PBS_SUPP => rl!("sector0:muzzle_762_pbs_supp"),
        ITEM_ID_MUZZLE_LMG_HEAVY_COMP => rl!("sector0:muzzle_lmg_heavy_comp"),
        ITEM_ID_GRIP_RK1_VERT => rl!("sector0:grip_rk1_vert"),
        ITEM_ID_GRIP_AFG2_ANGLED => rl!("sector0:grip_afg2_angled"),
        ITEM_ID_GRIP_SE5_EXPRESS => rl!("sector0:grip_se5_express"),
        ITEM_ID_GRIP_B25U_CANTED => rl!("sector0:grip_b25u_canted"),
        ITEM_ID_TAC_PERST4 => rl!("sector0:tac_perst4"),
        ITEM_ID_TAC_PEQ15 => rl!("sector0:tac_peq15"),
        ITEM_ID_TAC_KLESH2PS => rl!("sector0:tac_klesh2ps"),
        ITEM_ID_TAC_X400_ULTRA => rl!("sector0:tac_x400_ultra"),
        ITEM_ID_TAC_DBAL_PL => rl!("sector0:tac_dbal_pl"),
        ITEM_ID_MAG_AK12_30 => rl!("sector0:mag_ak12_30"),
        ITEM_ID_MAG_AK_6L31_60 => rl!("sector0:mag_ak_6l31_60"),
        ITEM_ID_MAG_PMAG_30 => rl!("sector0:mag_pmag_30"),
        ITEM_ID_MAG_SUREFIRE_60 => rl!("sector0:mag_surefire_60"),
        ITEM_ID_MAG_AWM_5 => rl!("sector0:mag_awm_5"),
        ITEM_ID_MAG_SVDS_10 => rl!("sector0:mag_svds_10"),
        ITEM_ID_MAG_GLOCK_17 => rl!("sector0:mag_glock_17"),
        ITEM_ID_MAG_DEAGLE_7 => rl!("sector0:mag_deagle_7"),
        ITEM_ID_MAG_SHOTGUN_TUBE_8 => rl!("sector0:mag_shotgun_tube_8"),
        ITEM_ID_MAG_SAIGA12_8 => rl!("sector0:mag_saiga12_8"),
        ITEM_ID_MAG_PKM_100 => rl!("sector0:mag_pkm_100"),
        ITEM_ID_MAG_M249_100 => rl!("sector0:mag_m249_100"),
        ITEM_ID_MAG_M240B_100 => rl!("sector0:mag_m240b_100"),
        ITEM_ID_MAG_RPK74_45 => rl!("sector0:mag_rpk74_45"),
        ITEM_ID_MAG_SV98_10 => rl!("sector0:mag_sv98_10"),
        ITEM_ID_MAG_M24_5 => rl!("sector0:mag_m24_5"),
        ITEM_ID_MAG_M82_10 => rl!("sector0:mag_m82_10"),
        ITEM_ID_AMMO_BOX_545 => rl!("sector0:ammo_box_545"),
        ITEM_ID_AMMO_BOX_556 => rl!("sector0:ammo_box_556"),
        ITEM_ID_AMMO_BOX_338 => rl!("sector0:ammo_box_338"),
        ITEM_ID_AMMO_BOX_762X54 => rl!("sector0:ammo_box_762x54"),
        ITEM_ID_AMMO_BOX_9X19 => rl!("sector0:ammo_box_9x19"),
        ITEM_ID_AMMO_BOX_50AE => rl!("sector0:ammo_box_50ae"),
        ITEM_ID_AMMO_BOX_12G => rl!("sector0:ammo_box_12g"),
        ITEM_ID_AMMO_BOX_762X51 => rl!("sector0:ammo_box_762x51"),
        ITEM_ID_AMMO_BOX_127X99 => rl!("sector0:ammo_box_127x99"),
        _ => rl!("sector0:ak12_2023"),
    }
}

pub fn weapon_proxy_item_resource(item_id: &str) -> Option<ResourceLocation<'static>> {
    match item_id {
        ITEM_ID_AK12_2023 | ITEM_ID_S0_SLATE | ITEM_ID_S0_EMBER => Some(rl!("minecraft:iron_hoe")),
        ITEM_ID_M4A1_BLOCK2 | ITEM_ID_S0_CINDER | ITEM_ID_S0_DUNE => {
            Some(rl!("minecraft:golden_hoe"))
        }
        ITEM_ID_AWM_338 => Some(rl!("minecraft:diamond_hoe")),
        ITEM_ID_S0_PKM | ITEM_ID_S0_M249 | ITEM_ID_S0_M240B | ITEM_ID_S0_RPK74 => {
            Some(rl!("minecraft:iron_hoe"))
        }
        ITEM_ID_S0_SV98 | ITEM_ID_S0_M24 | ITEM_ID_S0_M82 => {
            Some(rl!("minecraft:diamond_hoe"))
        }
        ITEM_ID_SVDS | ITEM_ID_S0_OCHRE => Some(rl!("minecraft:netherite_hoe")),
        ITEM_ID_GLOCK17 => Some(rl!("minecraft:stone_hoe")),
        ITEM_ID_DEAGLE_50 => Some(rl!("minecraft:wooden_hoe")),
        ITEM_ID_S0_NOCTURNE | ITEM_ID_S0_TAIGA | ITEM_ID_S0_RIFT | ITEM_ID_S0_STORM => {
            Some(rl!("minecraft:iron_shovel"))
        }
        ITEM_ID_OPTIC_1P87
        | ITEM_ID_OPTIC_EOTECH_EXPS3
        | ITEM_ID_OPTIC_1P78_KASHTAN
        | ITEM_ID_OPTIC_ACOG_TA31
        | ITEM_ID_OPTIC_PM2_8X
        | ITEM_ID_OPTIC_PSO1_4X
        | ITEM_ID_OPTIC_AIMPOINT_T2
        | ITEM_ID_OPTIC_OKP7
        | ITEM_ID_OPTIC_VORTEX_RAZOR_6X
        | ITEM_ID_OPTIC_RMR_PISTOL => Some(rl!("minecraft:amethyst_shard")),
        ITEM_ID_MUZZLE_AK12_BRAKE
        | ITEM_ID_MUZZLE_AK12_SUPPRESSOR
        | ITEM_ID_MUZZLE_AWM_BRAKE
        | ITEM_ID_MUZZLE_AWM_SUPPRESSOR
        | ITEM_ID_MUZZLE_SVDS_FLASH
        | ITEM_ID_MUZZLE_SALVO12_SUPP
        | ITEM_ID_MUZZLE_GK02_BRAKE
        | ITEM_ID_MUZZLE_762_PBS_SUPP
        | ITEM_ID_MUZZLE_LMG_HEAVY_COMP
        | ITEM_ID_TAC_PERST4 => Some(rl!("minecraft:iron_nugget")),
        ITEM_ID_MUZZLE_M4_SF3P
        | ITEM_ID_MUZZLE_SOCOM556_RC2
        | ITEM_ID_MUZZLE_PISTOL_9MM_SUPP
        | ITEM_ID_TAC_PEQ15
        | ITEM_ID_TAC_KLESH2PS
        | ITEM_ID_TAC_X400_ULTRA
        | ITEM_ID_TAC_DBAL_PL => Some(rl!("minecraft:gold_nugget")),
        ITEM_ID_GRIP_RK1_VERT
        | ITEM_ID_GRIP_AFG2_ANGLED
        | ITEM_ID_GRIP_SE5_EXPRESS
        | ITEM_ID_GRIP_B25U_CANTED
        | ITEM_ID_MAG_AK12_30
        | ITEM_ID_MAG_AK_6L31_60
        | ITEM_ID_MAG_PMAG_30
        | ITEM_ID_MAG_SUREFIRE_60
        | ITEM_ID_MAG_AWM_5
        | ITEM_ID_MAG_SVDS_10
        | ITEM_ID_MAG_GLOCK_17
        | ITEM_ID_MAG_DEAGLE_7
        | ITEM_ID_MAG_SHOTGUN_TUBE_8
        | ITEM_ID_MAG_PKM_100
        | ITEM_ID_MAG_M249_100
        | ITEM_ID_MAG_M240B_100
        | ITEM_ID_MAG_RPK74_45
        | ITEM_ID_MAG_SV98_10
        | ITEM_ID_MAG_M24_5
        | ITEM_ID_MAG_M82_10
        | ITEM_ID_MAG_SAIGA12_8 => Some(rl!("minecraft:flint")),
        ITEM_ID_AMMO_BOX_545
        | ITEM_ID_AMMO_BOX_762X54
        | ITEM_ID_AMMO_BOX_12G
        | ITEM_ID_AMMO_BOX_762X51
        | ITEM_ID_AMMO_BOX_127X99 => {
            Some(rl!("minecraft:brick"))
        }
        ITEM_ID_AMMO_BOX_556
        | ITEM_ID_AMMO_BOX_338
        | ITEM_ID_AMMO_BOX_9X19
        | ITEM_ID_AMMO_BOX_50AE => Some(rl!("minecraft:nether_brick")),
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

fn resolve_proxy_kind_for_resource(
    item_id: &str,
    proxy_rl: Option<ResourceLocation<'_>>,
    table: &ItemTable,
) -> Kind {
    if let Some(rl) = proxy_rl
        && let Some(id) = table.id(NameTable::Item, rl)
    {
        return Kind(id);
    }
    resolve_proxy_kind(item_id, table)
}

fn build_ammo_box_template_owned(
    kind: Kind,
    box_item_id: &str,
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

/// Builds a firearm proxy `ItemStack` resolving any weapon present in `catalog` (no hardcoded IDs).
pub fn build_weapon_stack_catalog(
    state: &WeaponInstanceState,
    nonce: u64,
    catalog: &WeaponCatalog,
    table: &ItemTable,
) -> Option<ItemStack> {
    if let Some(stack) = build_weapon_stack(state, nonce, table) {
        return Some(stack);
    }
    let def = catalog.weapon(&state.weapon_id)?;
    let proxy_rl = weapon_proxy_item_resource(&def.id).or(match def.weapon_class {
        sector0_weapons::WeaponClass::Shotgun => Some(rl!("minecraft:iron_shovel")),
        sector0_weapons::WeaponClass::Pistol => Some(rl!("minecraft:stone_hoe")),
        sector0_weapons::WeaponClass::Sniper => Some(rl!("minecraft:diamond_hoe")),
        sector0_weapons::WeaponClass::Rifle => Some(rl!("minecraft:iron_hoe")),
    });
    let kind = resolve_proxy_kind_for_resource(&def.id, proxy_rl, table);
    Some(ItemStack::normalize(
        build_weapon_template(kind, state, nonce),
        table,
    ))
}

/// Builds a standalone magazine proxy `ItemStack` for any magazine present in `catalog`.
pub fn build_magazine_stack_catalog(
    mag: &MagazineStack,
    nonce: u64,
    catalog: &WeaponCatalog,
    table: &ItemTable,
) -> Option<ItemStack> {
    if let Some(stack) = build_magazine_stack(mag, nonce, table) {
        return Some(stack);
    }
    let att = catalog.attachment(&mag.mag_id)?;
    if att.slot != AttachSlotKind::Mag {
        return None;
    }
    let kind = resolve_proxy_kind_for_resource(&att.id, Some(rl!("minecraft:flint")), table);
    Some(ItemStack::normalize(
        build_magazine_template(kind, mag, nonce),
        table,
    ))
}

/// Builds a standalone ammo box proxy `ItemStack` for any ammo box present in `catalog`.
pub fn build_ammo_box_stack_catalog(
    box_item_id: &str,
    box_stack: AmmoBoxStack,
    nonce: u64,
    catalog: &WeaponCatalog,
    table: &ItemTable,
) -> Option<ItemStack> {
    if let Some(stack) = build_ammo_box_stack(box_item_id, box_stack, nonce, table) {
        return Some(stack);
    }
    let def = catalog.ammo_box(box_item_id)?;
    let kind = resolve_proxy_kind_for_resource(&def.id, Some(rl!("minecraft:brick")), table);
    Some(ItemStack::normalize(
        build_ammo_box_template_owned(kind, &def.id, box_stack, nonce),
        table,
    ))
}

/// Reads any catalog-defined ammo box `(box_id, AmmoBoxStack, nonce)` from an inventory slot `0..36`.
pub fn read_slot_ammo_box_catalog(
    slots: &Slots,
    slot: u16,
    custom_data: &Query<&CustomData>,
    catalog: &WeaponCatalog,
) -> Option<(String, AmmoBoxStack, u64)> {
    if slot >= MAIN_INVENTORY_SLOTS {
        return None;
    }
    let stack = slots.get(usize::from(slot))?;
    let data = custom_data.get(stack).ok()?;
    let nbt = &data.0;
    let raw_id = nbt.get_string(SECTOR0_ITEM_TAG_KEY)?;
    let box_def = catalog.ammo_box(raw_id)?;
    let cap = box_def.capacity;
    let nonce = nbt.get_long(SECTOR0_NONCE_KEY).map_or(0, |v| v as u64);
    let ammo_id = nbt.get_byte(SECTOR0_AMMO_ID_KEY).map_or(0, |b| b as u8);
    let count = nbt
        .get_byte(SECTOR0_AMMO_COUNT_KEY)
        .map_or(0, |b| (b as u8).min(cap));
    Some((
        box_def.id.clone(),
        AmmoBoxStack {
            ammo_id,
            count,
            capacity: cap,
        },
        nonce,
    ))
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

/// Builds the `/s0 give_weapons` proving-ground kit (34 items fitting cleanly in 36 slots:
/// all 6 firearms loaded with default optics/muzzles/mags, key extra attachments, spare mags, and ammo packs).
pub fn build_weapons_loadout_stacks(catalog: &WeaponCatalog, table: &ItemTable) -> Vec<ItemStack> {
    let mut stacks = Vec::with_capacity(34);

    for &(w_id, ammo_id) in &[
        (ITEM_ID_AK12_2023, AMMO_ID_545_PP),
        (ITEM_ID_M4A1_BLOCK2, AMMO_ID_556_M855A1),
        (ITEM_ID_AWM_338, AMMO_ID_338_FMJ),
        (ITEM_ID_SVDS, AMMO_ID_762X54_LPS),
        (ITEM_ID_GLOCK17, AMMO_ID_9X19_PST),
        (ITEM_ID_DEAGLE_50, AMMO_ID_50AE_JHP),
    ] {
        if let Some(w) = WeaponInstanceState::from_catalog_default(catalog, w_id, Some(ammo_id))
            && let Some(s) = build_weapon_stack(&w, next_item_nonce(), table)
        {
            stacks.push(s);
        }
    }

    for &att_id in &[
        ITEM_ID_OPTIC_1P87,
        ITEM_ID_OPTIC_EOTECH_EXPS3,
        ITEM_ID_OPTIC_1P78_KASHTAN,
        ITEM_ID_OPTIC_ACOG_TA31,
        ITEM_ID_MUZZLE_AK12_SUPPRESSOR,
        ITEM_ID_MUZZLE_SOCOM556_RC2,
        ITEM_ID_MUZZLE_AWM_SUPPRESSOR,
        ITEM_ID_MUZZLE_PISTOL_9MM_SUPP,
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

    let mag_specs: [(&str, u8, u8, usize); 8] = [
        (ITEM_ID_MAG_AK12_30, 30, AMMO_ID_545_PP, 30),
        (ITEM_ID_MAG_AK_6L31_60, 60, AMMO_ID_545_BS, 30),
        (ITEM_ID_MAG_PMAG_30, 30, AMMO_ID_556_M855A1, 30),
        (ITEM_ID_MAG_SUREFIRE_60, 60, AMMO_ID_556_M995, 30),
        (ITEM_ID_MAG_AWM_5, 5, AMMO_ID_338_AP, 5),
        (ITEM_ID_MAG_SVDS_10, 10, AMMO_ID_762X54_SNB, 10),
        (ITEM_ID_MAG_GLOCK_17, 17, AMMO_ID_9X19_AP63, 17),
        (ITEM_ID_MAG_DEAGLE_7, 7, AMMO_ID_50AE_FMJ, 7),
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

    for &(box_id, ammo_id) in &[
        (ITEM_ID_AMMO_BOX_545, AMMO_ID_545_PP),
        (ITEM_ID_AMMO_BOX_556, AMMO_ID_556_M855A1),
        (ITEM_ID_AMMO_BOX_338, AMMO_ID_338_FMJ),
        (ITEM_ID_AMMO_BOX_762X54, AMMO_ID_762X54_LPS),
        (ITEM_ID_AMMO_BOX_9X19, AMMO_ID_9X19_PST),
        (ITEM_ID_AMMO_BOX_50AE, AMMO_ID_50AE_JHP),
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

/// Builds a focused combat kit for a single firearm (`/s0 give_weapon <id>`):
/// the loaded weapon + 2 spare loaded mags + 1 ammo box (+ matching suppressor when available).
pub fn build_single_weapon_kit_stacks(
    weapon_id: &str,
    catalog: &WeaponCatalog,
    table: &ItemTable,
) -> Vec<ItemStack> {
    let (primary_ammo, spare_ammo, mag_id, cap, box_id, extra_att): (
        u8,
        u8,
        &str,
        u8,
        &str,
        Option<&str>,
    ) = match weapon_id {
        ITEM_ID_AK12_2023 => (
            AMMO_ID_545_PP,
            AMMO_ID_545_BS,
            ITEM_ID_MAG_AK12_30,
            30,
            ITEM_ID_AMMO_BOX_545,
            Some(ITEM_ID_MUZZLE_AK12_SUPPRESSOR),
        ),
        ITEM_ID_M4A1_BLOCK2 => (
            AMMO_ID_556_M855A1,
            AMMO_ID_556_M995,
            ITEM_ID_MAG_PMAG_30,
            30,
            ITEM_ID_AMMO_BOX_556,
            Some(ITEM_ID_MUZZLE_SOCOM556_RC2),
        ),
        ITEM_ID_AWM_338 => (
            AMMO_ID_338_FMJ,
            AMMO_ID_338_AP,
            ITEM_ID_MAG_AWM_5,
            5,
            ITEM_ID_AMMO_BOX_338,
            Some(ITEM_ID_MUZZLE_AWM_SUPPRESSOR),
        ),
        ITEM_ID_SVDS => (
            AMMO_ID_762X54_LPS,
            AMMO_ID_762X54_SNB,
            ITEM_ID_MAG_SVDS_10,
            10,
            ITEM_ID_AMMO_BOX_762X54,
            None,
        ),
        ITEM_ID_GLOCK17 => (
            AMMO_ID_9X19_PST,
            AMMO_ID_9X19_AP63,
            ITEM_ID_MAG_GLOCK_17,
            17,
            ITEM_ID_AMMO_BOX_9X19,
            Some(ITEM_ID_MUZZLE_PISTOL_9MM_SUPP),
        ),
        ITEM_ID_DEAGLE_50 => (
            AMMO_ID_50AE_JHP,
            AMMO_ID_50AE_FMJ,
            ITEM_ID_MAG_DEAGLE_7,
            7,
            ITEM_ID_AMMO_BOX_50AE,
            None,
        ),
        ITEM_ID_S0_NOCTURNE | ITEM_ID_S0_TAIGA | ITEM_ID_S0_RIFT => (
            AMMO_ID_12G_BUCK,
            AMMO_ID_12G_SLUG,
            ITEM_ID_MAG_SHOTGUN_TUBE_8,
            8,
            ITEM_ID_AMMO_BOX_12G,
            None,
        ),
        ITEM_ID_S0_STORM => (
            AMMO_ID_12G_BUCK,
            AMMO_ID_12G_SLUG,
            ITEM_ID_MAG_SAIGA12_8,
            8,
            ITEM_ID_AMMO_BOX_12G,
            None,
        ),
        ITEM_ID_S0_CINDER | ITEM_ID_S0_DUNE => (
            AMMO_ID_556_M855A1,
            AMMO_ID_556_M995,
            ITEM_ID_MAG_PMAG_30,
            30,
            ITEM_ID_AMMO_BOX_556,
            Some(ITEM_ID_MUZZLE_SOCOM556_RC2),
        ),
        ITEM_ID_S0_SLATE | ITEM_ID_S0_EMBER => (
            AMMO_ID_545_PP,
            AMMO_ID_545_BS,
            ITEM_ID_MAG_AK12_30,
            30,
            ITEM_ID_AMMO_BOX_545,
            Some(ITEM_ID_MUZZLE_AK12_SUPPRESSOR),
        ),
        ITEM_ID_S0_PKM => (
            AMMO_ID_762X54_LPS,
            AMMO_ID_762X54_SNB,
            ITEM_ID_MAG_PKM_100,
            100,
            ITEM_ID_AMMO_BOX_762X54,
            None,
        ),
        ITEM_ID_S0_M249 => (
            AMMO_ID_556_M855A1,
            AMMO_ID_556_M995,
            ITEM_ID_MAG_M249_100,
            100,
            ITEM_ID_AMMO_BOX_556,
            None,
        ),
        ITEM_ID_S0_M240B => (
            AMMO_ID_762X51_FMJ,
            AMMO_ID_762X51_FMJ,
            ITEM_ID_MAG_M240B_100,
            100,
            ITEM_ID_AMMO_BOX_762X51,
            None,
        ),
        ITEM_ID_S0_RPK74 => (
            AMMO_ID_545_PP,
            AMMO_ID_545_BS,
            ITEM_ID_MAG_RPK74_45,
            45,
            ITEM_ID_AMMO_BOX_545,
            None,
        ),
        ITEM_ID_S0_SV98 => (
            AMMO_ID_762X54_LPS,
            AMMO_ID_762X54_SNB,
            ITEM_ID_MAG_SV98_10,
            10,
            ITEM_ID_AMMO_BOX_762X54,
            None,
        ),
        ITEM_ID_S0_M24 => (
            AMMO_ID_762X51_FMJ,
            AMMO_ID_762X51_FMJ,
            ITEM_ID_MAG_M24_5,
            5,
            ITEM_ID_AMMO_BOX_762X51,
            None,
        ),
        ITEM_ID_S0_M82 => (
            AMMO_ID_127X99_FMJ,
            AMMO_ID_127X99_FMJ,
            ITEM_ID_MAG_M82_10,
            10,
            ITEM_ID_AMMO_BOX_127X99,
            None,
        ),
        ITEM_ID_S0_OCHRE => (
            AMMO_ID_762X54_LPS,
            AMMO_ID_762X54_SNB,
            ITEM_ID_MAG_SVDS_10,
            10,
            ITEM_ID_AMMO_BOX_762X54,
            None,
        ),
        _ => return Vec::new(),
    };

    let mut stacks = Vec::with_capacity(5);
    if let Some(w) = WeaponInstanceState::from_catalog_default(catalog, weapon_id, Some(primary_ammo))
        && let Some(s) = build_weapon_stack(&w, next_item_nonce(), table)
    {
        stacks.push(s);
    }
    for &ammo_id in &[primary_ammo, spare_ammo] {
        let mut mag = MagazineStack::new(mag_id, cap);
        for _ in 0..cap {
            let _ = mag.push_round(ammo_id);
        }
        if let Some(s) = build_magazine_stack(&mag, next_item_nonce(), table) {
            stacks.push(s);
        }
    }
    let box_cap = catalog.ammo_box(box_id).map_or(DEFAULT_AMMO_BOX_CAPACITY, |b| b.capacity);
    if let Some(s) = build_ammo_box_stack(
        box_id,
        AmmoBoxStack {
            ammo_id: primary_ammo,
            count: box_cap,
            capacity: box_cap,
        },
        next_item_nonce(),
        table,
    ) {
        stacks.push(s);
    }
    if let Some(att_id) = extra_att
        && let Some(s) = build_attachment_stack(att_id, next_item_nonce(), table)
    {
        stacks.push(s);
    }
    stacks
}

#[allow(clippy::too_many_arguments)]
pub fn give_single_weapon_kit(
    player: Entity,
    weapon_id: &str,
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
    for stack in build_single_weapon_kit_stacks(weapon_id, catalog, table) {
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
    fn all_weapon_system_items_have_valid_proxies_models_and_roundtrips() {
        let catalog = test_catalog();
        assert_eq!(ALL_WEAPON_SYSTEM_ITEM_IDS.len(), 79);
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

        // Round-trip 12g tubular shotgun magazine & ammo box + single-weapon kits for all 9 s0_* firearms.
        let sg_mag = MagazineStack::new_filled(ITEM_ID_MAG_SHOTGUN_TUBE_8, 8, AMMO_ID_12G_BUCK);
        let sg_mag_stack = build_magazine_stack_offline(&sg_mag, next_item_nonce()).expect("sg mag");
        let (parsed_sg_mag, _) =
            read_magazine_from_custom_data(extract_custom_data(&sg_mag_stack), &catalog)
                .expect("sg mag roundtrip");
        assert_eq!(parsed_sg_mag, sg_mag);

        let sg_box_in = AmmoBoxStack {
            ammo_id: AMMO_ID_12G_SLUG,
            count: 20,
            capacity: 20,
        };
        let sg_box_stack =
            build_ammo_box_stack_offline(ITEM_ID_AMMO_BOX_12G, sg_box_in, next_item_nonce())
                .expect("12g box");
        let (sg_box_id, parsed_sg_box, _) =
            read_ammo_box_from_custom_data(extract_custom_data(&sg_box_stack), &catalog)
                .expect("12g box roundtrip");
        assert_eq!(sg_box_id, ITEM_ID_AMMO_BOX_12G);
        assert_eq!(parsed_sg_box, sg_box_in);

        let empty_table = ItemTable::leak([]);
        for &w_id in &[
            ITEM_ID_S0_NOCTURNE,
            ITEM_ID_S0_TAIGA,
            ITEM_ID_S0_RIFT,
            ITEM_ID_S0_STORM,
            ITEM_ID_S0_CINDER,
            ITEM_ID_S0_SLATE,
            ITEM_ID_S0_EMBER,
            ITEM_ID_S0_DUNE,
            ITEM_ID_S0_OCHRE,
            ITEM_ID_S0_PKM,
            ITEM_ID_S0_M249,
            ITEM_ID_S0_M240B,
            ITEM_ID_S0_RPK74,
            ITEM_ID_S0_SV98,
            ITEM_ID_S0_M24,
            ITEM_ID_S0_M82,
        ] {
            let kit = build_single_weapon_kit_stacks(w_id, &catalog, &empty_table);
            assert!(kit.len() >= 4, "expected full combat kit for {w_id}");
            let (weapon, _) =
                read_weapon_from_custom_data(extract_custom_data(&kit[0]), &catalog).unwrap();
            let mag = weapon.mag.as_ref().unwrap();
            assert_eq!(mag.len(), usize::from(mag.capacity));
            assert!(catalog.mag_accepts_ammo(&mag.mag_id, weapon.chamber_ammo.unwrap()));
        }

        // Loadout stays cleanly within the 36-slot main inventory.
        assert!(build_weapons_loadout_stacks(&catalog, &empty_table).len() <= 36);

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
