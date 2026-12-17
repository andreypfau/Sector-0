//! One playback clock for the sender, local prediction and remote interpolation.
//! Movement and body-action identifiers retain their existing wire values.
use crate::{
    BODY_ACTION_CLIMB_2B, BODY_ACTION_MANTLE_1B, BODY_ACTION_VAULT_1B, MOVEMENT_EVENT_CLIMB_2B,
    MOVEMENT_EVENT_MANTLE_1B, MOVEMENT_EVENT_VAULT_1B,
};

/// The check action uses the same normalized playback clock as movement.
pub const MAG_CHECK_DURATION_S: f32 = 2.20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Mantle1B,
    Vault1B,
    Climb2B,
}

impl Move {
    pub const fn from_body_action(id: u8) -> Option<Self> {
        match id {
            BODY_ACTION_MANTLE_1B => Some(Self::Mantle1B),
            BODY_ACTION_VAULT_1B => Some(Self::Vault1B),
            BODY_ACTION_CLIMB_2B => Some(Self::Climb2B),
            _ => None,
        }
    }

    pub const fn protocol_event_kind(self) -> u8 {
        match self {
            Self::Mantle1B => MOVEMENT_EVENT_MANTLE_1B,
            Self::Vault1B => MOVEMENT_EVENT_VAULT_1B,
            Self::Climb2B => MOVEMENT_EVENT_CLIMB_2B,
        }
    }

    pub const fn duration_s(self) -> f32 {
        match self {
            Self::Mantle1B => 1.12,
            Self::Vault1B => 1.04,
            Self::Climb2B => 1.72,
        }
    }

    pub fn duration_with_gear_kg(self, total_gear_kg: f32) -> f32 {
        let safe_kg = if total_gear_kg.is_finite() {
            total_gear_kg.clamp(0.0, 35.0)
        } else {
            0.0
        };
        let scale = match self {
            Self::Climb2B => 1.0 + (safe_kg / 26.0).clamp(0.0, 0.22),
            Self::Mantle1B | Self::Vault1B => 1.0 + (safe_kg / 45.0).clamp(0.0, 0.10),
        };
        self.duration_s() * scale
    }
}
