#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod damage;
pub mod zones;

pub use damage::{
    DEFAULT_BLEEDOUT_S, MedicalDamageOutcome, OVERKILL_EXPLOSIVE_SCATTER, OVERKILL_INSTANT_DEATH,
    OVERKILL_ZONE_DESTROYED, apply_zone_damage, step_medical,
};
pub use zones::{BodyZone, DismembermentKind, LifeState, PlayerMedicalState, ZoneHealth};
