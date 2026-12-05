use std::borrow::Cow;

use bevy_app::{App, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{Message, MessageWriter};
use bevy_ecs::observer::On;
use bevy_ecs::system::Query;
use bytes::{BufMut, Bytes, BytesMut};
use mcrs_minecraft_engine_shared::{OutboundPlayerPacket, PacketPayload, PacketTarget, to};
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_network::event::Received;
use mcrs_minecraft_protocol::packets::common;
use mcrs_minecraft_protocol::packets::table::row_of;
use mcrs_minecraft_protocol::{Bounded, Encode, RawBytes, VarInt};
use mcrs_minecraft_protocol_game::serverbound::ServerboundCustomPayload;
use mcrs_minecraft_protocol_game::table::game_clientbound;
use mcrs_minecraft_resource::{ResourceLocation, rl};
use sector0_protocol::{ClientMessage, ServerMessage, decode_client, encode_server};

use crate::add_dimension_scoped_plugin;

const SECTOR0_CHANNEL: ResourceLocation<'static> = rl!("sector0:v1");

#[derive(Message, Clone, Debug)]
pub struct Sector0ClientPacket {
    pub entity: Entity,
    pub session: PlayerSession,
    pub message: ClientMessage,
}

#[derive(Clone, Default)]
pub struct Sector0NetBridgePlugin;

impl Plugin for Sector0NetBridgePlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            sub_app.add_message::<Sector0ClientPacket>();
            sub_app.add_observer(on_serverbound_custom_payload);
        });
    }
}

fn on_serverbound_custom_payload(
    on: On<Received<ServerboundCustomPayload<'static>>>,
    owners: Query<&Owner>,
    mut writer: MessageWriter<Sector0ClientPacket>,
) {
    let Some(ServerboundCustomPayload(common::serverbound::Payload::Raw(raw))) = on.packet() else {
        return;
    };
    if raw.channel != SECTOR0_CHANNEL {
        return;
    }
    let Ok(&Owner(session)) = owners.get(on.entity) else {
        return;
    };
    match decode_client(raw.data.0.0) {
        Ok(message) => {
            writer.write(Sector0ClientPacket {
                entity: on.entity,
                session,
                message,
            });
        }
        Err(err) => {
            bevy_log::debug!(?session, %err, "ignored invalid sector0:v1 client frame");
        }
    }
}

fn encode_play_custom_payload(msg: &ServerMessage) -> Option<Bytes> {
    let Some(custom_payload_id) = row_of(game_clientbound::NAMES, "custom_payload") else {
        bevy_log::error!("clientbound custom_payload packet ID missing");
        return None;
    };
    let s0_bytes = match encode_server(msg) {
        Ok(bytes) => bytes,
        Err(err) => {
            bevy_log::warn!(%err, "failed to encode sector0:v1 server message");
            return None;
        }
    };
    let payload = common::clientbound::Payload::Raw(common::clientbound::CustomPayload {
        channel: SECTOR0_CHANNEL,
        data: Bounded(Cow::Owned(RawBytes(&s0_bytes))),
    });
    let mut out = BytesMut::new();
    if let Err(err) = VarInt(custom_payload_id).encode((&mut out).writer()) {
        bevy_log::warn!(%err, "failed to encode custom_payload packet ID");
        return None;
    }
    if let Err(err) = payload.encode((&mut out).writer()) {
        bevy_log::warn!(%err, "failed to encode custom_payload body");
        return None;
    }
    Some(out.freeze())
}

pub fn send_sector0_to_player(
    writer: &mut MessageWriter<OutboundPlayerPacket>,
    session: PlayerSession,
    msg: &ServerMessage,
) {
    if let Some(packet) = encode_play_custom_payload(msg) {
        writer.write(to(session, PacketPayload::OwnEntityState(packet)));
    }
}

pub fn broadcast_sector0(
    writer: &mut MessageWriter<OutboundPlayerPacket>,
    dimension: Entity,
    msg: &ServerMessage,
) {
    let Some(body) = encode_play_custom_payload(msg) else {
        return;
    };
    let Ok(len) = u32::try_from(body.len()) else {
        bevy_log::warn!(
            len = body.len(),
            "sector0:v1 record too large for 32-bit framing"
        );
        return;
    };
    let mut record = BytesMut::with_capacity(4 + body.len());
    record.put_u32(len);
    record.extend_from_slice(&body);
    writer.write(OutboundPlayerPacket {
        target: PacketTarget::AllInDim(dimension),
        data: PacketPayload::Replication(vec![record.freeze()]),
        session: PlayerSession(0),
        epoch: 0,
    });
}
