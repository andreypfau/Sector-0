#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod adpcm;
pub mod jamming;
pub mod propagation;
pub mod station;
pub mod udp_wire;

use thiserror::Error;

pub const FREQ_MIN_KHZ: u32 = 30_000;
pub const FREQ_MAX_KHZ: u32 = 108_000;
pub const FREQ_STEP_KHZ: u32 = 100;
pub const FREQ_FINE_STEP_KHZ: u32 = 50;
pub const STATION_88_KHZ: u32 = 88_000;

pub const AUDIO_SAMPLE_RATE_HZ: u16 = 16_000;
pub const AUDIO_FRAME_MS: u8 = 40;
pub const AUDIO_FRAME_SAMPLES: usize = 640;
pub const ADPCM_FRAME_BYTES: usize = 320;
pub const UDP_AUDIO_HEADER_BYTES: usize = 36;
pub const MAX_UDP_AUDIO_PACKET: usize = 384;
pub const UDP_MAGIC: [u8; 2] = *b"S0";
pub const UDP_PROTOCOL_VERSION: u8 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RadioError {
    #[error("invalid radio frequency: {0} kHz (valid range {FREQ_MIN_KHZ}..={FREQ_MAX_KHZ})")]
    InvalidFrequency(u32),
    #[error("invalid IMA-ADPCM step index: {0} (must be <= 88)")]
    InvalidStepIndex(u8),
    #[error("invalid UDP magic bytes: {0:02X?}")]
    BadMagic([u8; 2]),
    #[error("unsupported UDP protocol version: {0}")]
    UnsupportedVersion(u8),
    #[error("invalid enum tag for {field}: {value}")]
    InvalidTag { field: &'static str, value: u8 },
    #[error("truncated UDP packet: got {len} bytes, expected at least {expected}")]
    TruncatedPacket { len: usize, expected: usize },
    #[error("oversized UDP packet: got {len} bytes (max {max})")]
    OversizedPacket { len: usize, max: usize },
    #[error("trailing unread bytes in UDP packet: {0}")]
    TrailingBytes(usize),
    #[error("audio UDP packet missing 320-byte ADPCM payload")]
    MissingPayload,
    #[error("keep-alive UDP packet must not carry an ADPCM payload")]
    UnexpectedPayload,
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReceiverKind {
    OwnHandheld = 0,
    VehicleCab = 1,
    PeerHandheld = 2,
}

impl TryFrom<u8> for ReceiverKind {
    type Error = RadioError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::OwnHandheld),
            1 => Ok(Self::VehicleCab),
            2 => Ok(Self::PeerHandheld),
            _ => Err(RadioError::InvalidTag {
                field: "receiver_kind",
                value,
            }),
        }
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EwJamMode {
    UavOnly = 0,
    RadioNarrow = 1,
    RadioWide = 2,
}

impl TryFrom<u8> for EwJamMode {
    type Error = RadioError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::UavOnly),
            1 => Ok(Self::RadioNarrow),
            2 => Ok(Self::RadioWide),
            _ => Err(RadioError::InvalidTag {
                field: "ew_jam_mode",
                value,
            }),
        }
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlacementMode {
    Carried = 0,
    GroundDeployed = 1,
    VehicleMounted = 2,
}

impl TryFrom<u8> for PlacementMode {
    type Error = RadioError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Carried),
            1 => Ok(Self::GroundDeployed),
            2 => Ok(Self::VehicleMounted),
            _ => Err(RadioError::InvalidTag {
                field: "placement_mode",
                value,
            }),
        }
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UdpPacketKind {
    KeepAlive = 0,
    ClientVoiceTx = 1,
    ServerRadioRx = 2,
}

impl TryFrom<u8> for UdpPacketKind {
    type Error = RadioError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::KeepAlive),
            1 => Ok(Self::ClientVoiceTx),
            2 => Ok(Self::ServerRadioRx),
            _ => Err(RadioError::InvalidTag {
                field: "packet_kind",
                value,
            }),
        }
    }
}

pub const fn is_valid_freq_khz(freq_khz: u32) -> bool {
    freq_khz >= FREQ_MIN_KHZ && freq_khz <= FREQ_MAX_KHZ
}

pub const fn clamp_freq_khz(freq_khz: u32) -> u32 {
    if freq_khz < FREQ_MIN_KHZ {
        FREQ_MIN_KHZ
    } else if freq_khz > FREQ_MAX_KHZ {
        FREQ_MAX_KHZ
    } else {
        freq_khz
    }
}
