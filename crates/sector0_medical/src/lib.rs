#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod armor_hook;
pub mod body_pose;
pub mod damage;
pub mod metabolism;
pub mod treatment;
pub mod zones;

pub use armor_hook::{
    ALL_GEAR_ITEM_IDS, ArmorLoadout, ArmorMaterial, ArmorSurfaceResult, ArmorZonePlate,
    BallisticHitInput, EvaluatedArmorHit, GEAR_ID_BACKPACK_ASSAULT_SMALL,
    GEAR_ID_BACKPACK_RAID_LARGE, GEAR_ID_BACKPACK_TACTICAL_MED, GEAR_ID_HELMET_6B47,
    GEAR_ID_HELMET_OPSCORE_FAST, GEAR_ID_PLATE_CERAMIC_4, GEAR_ID_PLATE_STEEL_5,
    GEAR_ID_PLATE_UHMWPE_3, GEAR_ID_VEST_6B45, GEAR_ID_VEST_JPC_AVS, GEAR_SPECS, GearItemKind,
    GearItemSpec, evaluate_armored_hit, evaluate_armored_hit_with_angle,
    evaluate_environmental_armor_mitigation, is_gear_item_id, lookup_gear_spec,
    opposite_surface_side, resolve_armored_hit, resolve_armored_hit_detailed,
};
pub use damage::{
    AnatomicalBatchHit, AnatomicalHit, BallisticWoundParams, DEFAULT_BLEEDOUT_S,
    DISMEMBER_BLAST_DIST_M, DISMEMBER_CALIBER_MM, DISMEMBER_OVERPRESSURE_KPA, DamageCause,
    MedicalDamageOutcome, OVERKILL_EXPLOSIVE_SCATTER, OVERKILL_INSTANT_DEATH,
    OVERKILL_ZONE_DESTROYED, apply_anatomical_damage, apply_anatomical_damage_batch,
    apply_anatomical_damage_with_params, apply_blacked_leg_sprint_tick, apply_zone_damage,
    classify_unified_dismemberment, resolve_anatomical_hit, step_medical, zone_bleed_dps,
};
pub use metabolism::{
    ActivityLevel, BlisterDrug, MetabolismState, MetabolismStepEvents, ProvisionKind, SyringeDrug,
    apply_blister_pills, apply_provision_portion, apply_syringe_dose, recompute_pain,
    revive_downed_with_adrenaline, revive_downed_with_ifak, step_physiology,
};
pub use treatment::{
    ActiveSession, BLISTER_MASK_FLAG, CabContext, MedItemKind, SessionCommitOutcome, SessionMode,
    SessionRejectReason, StepCommitKind, TargetRef, TreatmentLedger, can_treat_target,
    decode_blister_param, required_min_charges,
};
pub use zones::{
    BodyZone, DRESS_BANDAGE, DRESS_PLASTER, DRESS_SPLINT, DRESS_STAPLES, DRESS_TAMPONADE,
    DRESS_TOURNIQUET, DismembermentKind, LifeState, LimpMode, MAX_WOUNDS_PER_ZONE,
    PlayerMedicalState, WeaponHandlingModifiers, WoundInstance, WoundKind, ZoneHealth,
};
