#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod ammo;
pub mod armor;
pub mod geo;
pub mod uav;
pub mod validate;
pub mod vehicle;

pub use ammo::{GuidanceDef, GuidanceMode, PropellantChargeDef, RocketMotorDef, ShellKind};
pub use armor::ModuleKind;
pub use uav::{
    FragmentProfileDef, LauncherSpec, OrdnanceKind, OrdnanceSpec, UavClass,
    UavHitZoneDestroyAction, UavSignalMode, UavSpec,
};
pub use vehicle::{
    BackblastDef, CabExclusionZoneDef, CabRadioDef, CabRadioStyle, ChassisKind, DeployBoneAnimDef,
    DeployKind, DeploySpec, IndirectFireSpec, MlrsFireMode, PodReloadDef, PodReloadMode,
    ReticleStyle, RocketPodGridDef, VehicleClass, WeaponRole, WheelDef, WheelSide,
    WheeledChassisDef,
};

use thiserror::Error;

/// Errors returned while parsing `.geo.json` or `.sector0.json` vehicle packs.
#[derive(Debug, Error)]
pub enum DataError {
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("missing `minecraft:geometry` entry in .geo.json")]
    MissingGeometry,
    #[error("invalid data value: {0}")]
    InvalidValue(String),
}
