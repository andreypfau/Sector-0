pub(crate) mod environment;
mod join_clock;
mod teleport;
pub(crate) mod trails;

use std::borrow::Cow;

use bevy_app::{App, Plugin, PostUpdate};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{Message, MessageWriter, Messages};
use bevy_ecs::observer::On;
use bevy_ecs::schedule::Schedules;
use bevy_ecs::system::{Query, ResMut};
use bytes::{BufMut, Bytes, BytesMut};
use mcrs_minecraft_engine_edge::HostAnchorRef;
use mcrs_minecraft_engine_shared::{OutboundPlayerPacket, PacketPayload, PacketTarget, to};
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession, Session};
use mcrs_minecraft_engine_world::world::sub_app::DimensionLabel;
use mcrs_minecraft_network::ConnectionState;
use mcrs_minecraft_network::event::Received;
use mcrs_minecraft_protocol::packets::common;
use mcrs_minecraft_protocol::packets::table::row_of;
use mcrs_minecraft_protocol::{Bounded, Encode, RawBytes, VarInt};
use mcrs_minecraft_protocol_game::serverbound::ServerboundCustomPayload;
use mcrs_minecraft_protocol_game::table::game_clientbound;
use mcrs_minecraft_resource::{ResourceLocation, rl};
use sector0_protocol::{ClientMessage, ServerMessage, decode_client, encode_server};

use crate::add_dimension_scoped_plugin;

const AID_CHANNEL: ResourceLocation<'static> = rl!("sector0:aid_pose_v1");

#[derive(bevy_ecs::prelude::Component)]
pub(crate) struct AidSubscriber;

const MOTION_CHANNEL: ResourceLocation<'static> = rl!("sector0:motion_v1");

#[derive(bevy_ecs::prelude::Component)]
pub(crate) struct MotionSubscriber;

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
        if !app.world().contains_resource::<DimensionLabel>() {
            join_clock::install(app);
            if app
                .world()
                .get_resource::<Schedules>()
                .is_some_and(|s| s.contains(PostUpdate))
            {
                app.add_systems(PostUpdate, filter_pre_game_all_players_packets);
            }
        }
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            teleport::install(sub_app);
            sub_app.add_message::<Sector0ClientPacket>();
            sub_app.add_observer(on_serverbound_custom_payload);
        });
    }
}

/// Prevents Host-level `PacketTarget::AllPlayers` Play packets (e.g. MCRS `send_online_count`'s
/// initial `"0 players online"` `TabList`) from reaching connections still in `Login`/`Configuration`.
pub fn filter_pre_game_all_players_packets(
    mut messages: ResMut<Messages<OutboundPlayerPacket>>,
    connections: Query<(&ConnectionState, &HostAnchorRef)>,
    sessions: Query<&Session>,
) {
    if messages.is_empty()
        || !connections
            .iter()
            .any(|(state, _)| *state != ConnectionState::Game)
    {
        return;
    }
    let in_game: Vec<PlayerSession> = connections
        .iter()
        .filter(|(state, _)| **state == ConnectionState::Game)
        .filter_map(|(_, anchor)| sessions.get(anchor.0).ok().map(|s| s.0))
        .collect();
    let drained: Vec<OutboundPlayerPacket> = messages.drain().collect();
    for mut pkt in drained {
        if matches!(pkt.target, PacketTarget::AllPlayers) {
            if in_game.is_empty() {
                continue;
            }
            pkt.target = PacketTarget::PlayerSet(in_game.iter().copied().collect());
        }
        messages.write(pkt);
    }
}

fn on_serverbound_custom_payload(
    on: On<Received<ServerboundCustomPayload<'static>>>,
    owners: Query<&Owner>,
    mut commands: bevy_ecs::prelude::Commands,
    mut writer: MessageWriter<Sector0ClientPacket>,
) {
    let Some(ServerboundCustomPayload(common::serverbound::Payload::Raw(raw))) = on.packet() else {
        return;
    };
    let Ok(&Owner(session)) = owners.get(on.entity) else {
        return;
    };
    if raw.channel == trails::CHANNEL {
        if let Ok(generation) = sector0_protocol::codec::environment::decode_subscription(raw.data.0.0) {
            commands.entity(on.entity).insert(trails::TrailSubscriber::new(generation));
        }
        return;
    }
    if raw.channel == environment::CHANNEL {
        if let Ok(generation) = sector0_protocol::codec::environment::decode_subscription(raw.data.0.0) {
            commands.entity(on.entity).insert(environment::Subscriber::new(generation));
        }
        return;
    }
    if raw.channel == MOTION_CHANNEL && raw.data.0.0 == sector0_protocol::motion::SUBSCRIBE {
        commands.entity(on.entity).insert(MotionSubscriber);
        return;
    }
    if raw.channel == AID_CHANNEL && raw.data.0.0 == sector0_protocol::aid_pose::SUBSCRIBE {
        commands.entity(on.entity).insert(AidSubscriber);
        return;
    }
    if raw.channel != SECTOR0_CHANNEL {
        return;
    }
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

static CUSTOM_PAYLOAD_PACKET_ID: std::sync::OnceLock<Option<i32>> = std::sync::OnceLock::new();

fn encode_play_custom_payload(msg: &ServerMessage) -> Option<Bytes> {
    let s0_bytes = match encode_server(msg) {
        Ok(bytes) => bytes,
        Err(err) => {
            bevy_log::warn!(%err, "failed to encode sector0:v1 server message");
            return None;
        }
    };
    wrap_payload(SECTOR0_CHANNEL, &s0_bytes)
}

pub(crate) fn broadcast_motion(
    writer: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: impl IntoIterator<Item = PlayerSession>,
    frame: sector0_protocol::motion::Motion,
) {
    let Some(body) = frame
        .encode()
        .and_then(|b| wrap_payload(MOTION_CHANNEL, &b))
    else {
        return;
    };
    for session in sessions {
        writer.write(to(session, PacketPayload::OwnEntityState(body.clone())));
    }
}

pub(crate) fn broadcast_aid(
    writer: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: impl IntoIterator<Item = PlayerSession>,
    frame: sector0_protocol::aid_pose::AidPose,
) {
    let Some(body) = frame.encode().and_then(|b| wrap_payload(AID_CHANNEL, &b)) else {
        return;
    };
    for session in sessions {
        writer.write(to(session, PacketPayload::OwnEntityState(body.clone())));
    }
}

fn wrap_payload(channel: ResourceLocation<'static>, bytes: &[u8]) -> Option<Bytes> {
    let Some(custom_payload_id) =
        *CUSTOM_PAYLOAD_PACKET_ID.get_or_init(|| row_of(game_clientbound::NAMES, "custom_payload"))
    else {
        bevy_log::error!("clientbound custom_payload packet ID missing");
        return None;
    };
    let payload = common::clientbound::Payload::Raw(common::clientbound::CustomPayload {
        channel,
        data: Bounded(Cow::Owned(RawBytes(bytes))),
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

/// Immediately fans out a pre-encoded `sector0:v1` Play custom payload to each spawned player
/// via `PacketTarget::SinglePlayer` + `PacketPayload::OwnEntityState` (O(1) `Bytes::clone`),
/// bypassing MCRS's deferred replication queue and avoiding `Place::Joining` pre-Login sessions.
pub fn broadcast_sector0(
    writer: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: impl IntoIterator<Item = PlayerSession>,
    msg: &ServerMessage,
) {
    let mut iter = sessions.into_iter().peekable();
    if iter.peek().is_none() {
        return;
    }
    let Some(body) = encode_play_custom_payload(msg) else {
        return;
    };
    for session in iter {
        writer.write(to(session, PacketPayload::OwnEntityState(body.clone())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_ecs::message::Messages;
    use bevy_ecs::world::World;
    use mcrs_minecraft_engine_edge::{HostAnchorRef, SessionBundle};
    use mcrs_minecraft_engine_shared::{PacketTarget, to_target};
    use mcrs_minecraft_network::ConnectionState;
    use mcrs_minecraft_protocol_game::clientbound::ClientboundTabList;
    use mcrs_minecraft_text::{RawText, Text};

    fn tab_list_packet() -> OutboundPlayerPacket {
        let header: Text = Text::from("0 players online");
        let footer: Text = Text::from("");
        to_target(
            PacketTarget::AllPlayers,
            PacketPayload::TabList(ClientboundTabList {
                header: RawText::from_text(&header).unwrap(),
                footer: RawText::from_text(&footer).unwrap(),
            }),
        )
    }

    #[test]
    fn filters_all_players_packets_away_from_pre_game_connections() {
        let mut world = World::new();
        world.init_resource::<Messages<OutboundPlayerPacket>>();

        let login_anchor = world.spawn(SessionBundle::new(PlayerSession(1))).id();
        world.spawn((ConnectionState::Login, HostAnchorRef(login_anchor)));

        let game_anchor = world.spawn(SessionBundle::new(PlayerSession(2))).id();
        world.spawn((ConnectionState::Game, HostAnchorRef(game_anchor)));

        world
            .resource_mut::<Messages<OutboundPlayerPacket>>()
            .write(tab_list_packet());
        world
            .run_system_cached(filter_pre_game_all_players_packets)
            .unwrap();

        let mut msgs = world.resource_mut::<Messages<OutboundPlayerPacket>>();
        let out: Vec<_> = msgs.drain().collect();
        assert_eq!(out.len(), 1);
        match &out[0].target {
            PacketTarget::PlayerSet(set) => assert_eq!(set.as_slice(), &[PlayerSession(2)]),
            other => panic!("expected PlayerSet([2]), got {other:?}"),
        }
    }

    #[test]
    fn drops_all_players_packet_when_only_pre_game_connections_exist() {
        let mut world = World::new();
        world.init_resource::<Messages<OutboundPlayerPacket>>();

        let config_anchor = world.spawn(SessionBundle::new(PlayerSession(1))).id();
        world.spawn((ConnectionState::Configuration, HostAnchorRef(config_anchor)));

        world
            .resource_mut::<Messages<OutboundPlayerPacket>>()
            .write(tab_list_packet());
        world
            .run_system_cached(filter_pre_game_all_players_packets)
            .unwrap();

        assert!(
            world
                .resource::<Messages<OutboundPlayerPacket>>()
                .is_empty()
        );
    }

    #[test]
    fn passes_all_players_through_when_every_connection_is_in_game() {
        let mut world = World::new();
        world.init_resource::<Messages<OutboundPlayerPacket>>();

        let anchor = world.spawn(SessionBundle::new(PlayerSession(7))).id();
        world.spawn((ConnectionState::Game, HostAnchorRef(anchor)));

        world
            .resource_mut::<Messages<OutboundPlayerPacket>>()
            .write(tab_list_packet());
        world
            .run_system_cached(filter_pre_game_all_players_packets)
            .unwrap();

        let mut msgs = world.resource_mut::<Messages<OutboundPlayerPacket>>();
        let out: Vec<_> = msgs.drain().collect();
        assert_eq!(out.len(), 1);
        assert!(matches!(out[0].target, PacketTarget::AllPlayers));
    }
}
