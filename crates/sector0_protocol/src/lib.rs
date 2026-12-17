#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod aid_pose;
pub mod arsenal;
pub mod codec;
pub mod limits;
pub mod messages;
pub mod motion;
pub mod parkour;

/// Custom payload channel identifier registered by Sector-0 server and client.
pub const CHANNEL: &str = "sector0:v1";

/// Big-endian binary protocol version prefixed to every `sector0:v1` frame.
pub const PROTOCOL_VERSION: u16 = 2;

pub use codec::{ProtocolError, decode_client, decode_server, encode_client, encode_server};
pub use messages::*;
