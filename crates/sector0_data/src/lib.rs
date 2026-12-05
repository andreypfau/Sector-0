#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod ammo;
pub mod armor;
pub mod geo;
pub mod validate;
pub mod vehicle;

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
