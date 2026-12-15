use bevy_app::{App, Plugin, Update};
use bevy_ecs::message::MessageWriter;
use bevy_ecs::prelude::{Added, Query, Res, ResMut, Resource, With};
use bevy_math::DVec3;
use bytes::{BufMut, Bytes, BytesMut};
use mcrs_minecraft_engine_shared::{OutboundPlayerPacket, PacketPayload, to};
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_entity::entity_type_keys::EntityType;
use mcrs_minecraft_protocol::uuid::Uuid;
use mcrs_minecraft_protocol::{Packet, VarInt};
use mcrs_minecraft_protocol_game::clientbound::{ClientboundAddEntity, ClientboundGameEvent};
use mcrs_minecraft_protocol_game::game_event::GameEventKind;
use mcrs_minecraft_protocol_game::{ByteAngle, LpVec3};

use crate::add_dimension_scoped_plugin;

const LIGHTNING_ENTITY_ID_BASE: i32 = 1_950_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WeatherMode {
    #[default]
    Clear,
    Rain,
    Thunder,
}

impl WeatherMode {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Clear => "ясно",
            Self::Rain => "дождь",
            Self::Thunder => "гроза",
        }
    }
}

#[derive(Resource, Debug)]
pub struct ServerWeatherState {
    mode: WeatherMode,
    next_lightning_seq: u32,
    auto_lightning_cooldown_s: f32,
    lightning_rng: u64,
}

impl Default for ServerWeatherState {
    fn default() -> Self {
        Self {
            mode: WeatherMode::Clear,
            next_lightning_seq: 1,
            auto_lightning_cooldown_s: 4.5,
            lightning_rng: 0x5E00_7A1B_C3D9_1047,
        }
    }
}

impl ServerWeatherState {
    pub fn mode(&self) -> WeatherMode {
        self.mode
    }

    pub fn rain_level(&self) -> f32 {
        match self.mode {
            WeatherMode::Clear => 0.0,
            WeatherMode::Rain | WeatherMode::Thunder => 1.0,
        }
    }

    pub fn thunder_level(&self) -> f32 {
        match self.mode {
            WeatherMode::Thunder => 1.0,
            WeatherMode::Clear | WeatherMode::Rain => 0.0,
        }
    }

    pub fn set_mode(&mut self, mode: WeatherMode) {
        self.mode = mode;
        if mode == WeatherMode::Thunder {
            self.auto_lightning_cooldown_s = 3.5;
        }
    }

    fn next_rand_unit(&mut self) -> f64 {
        self.lightning_rng = self
            .lightning_rng
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.lightning_rng >> 11) as f64) / ((1u64 << 53) as f64)
    }

    pub fn build_sync_events(&self) -> [GameEventKind; 3] {
        let rain_edge = match self.mode {
            WeatherMode::Clear => GameEventKind::EndRaining,
            WeatherMode::Rain | WeatherMode::Thunder => GameEventKind::BeginRaining,
        };
        [
            rain_edge,
            GameEventKind::RainLevelChange(self.rain_level()),
            GameEventKind::ThunderLevelChange(self.thunder_level()),
        ]
    }

    pub fn encode_lightning_bolt(&mut self, x: f64, y: f64, z: f64) -> Option<Bytes> {
        if !x.is_finite() || !y.is_finite() || !z.is_finite() {
            return None;
        }
        let seq = self.next_lightning_seq;
        self.next_lightning_seq = self.next_lightning_seq.wrapping_add(1).max(1);
        let entity_id = LIGHTNING_ENTITY_ID_BASE.wrapping_add((seq & 0x00FF_FFFF) as i32);
        let uuid = Uuid::from_u128(0x5E00_1194_7000_0000_0000_0000_0000_0000u128 | u128::from(seq));
        let packet = ClientboundAddEntity {
            id: VarInt(entity_id),
            uuid,
            kind: EntityType::LightningBolt,
            pos: DVec3::new(x, y, z),
            movement: LpVec3::default(),
            pitch: ByteAngle(0),
            yaw: ByteAngle(0),
            head_yaw: ByteAngle(0),
            data: VarInt(0),
        };
        let mut buf = BytesMut::new().writer();
        if let Err(err) = packet.encode_with_id(&mut buf) {
            bevy_log::warn!(%err, "failed to encode lightning bolt packet");
            return None;
        }
        Some(buf.into_inner().freeze())
    }
}

pub fn send_weather_sync_to_player(
    state: &ServerWeatherState,
    session: PlayerSession,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    for game_event in state.build_sync_events() {
        packets.write(to(
            session,
            PacketPayload::GameEvent(ClientboundGameEvent { game_event }),
        ));
    }
}

pub fn apply_weather_mode(
    state: &mut ServerWeatherState,
    mode: WeatherMode,
    sessions: &[PlayerSession],
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    state.set_mode(mode);
    for &session in sessions {
        send_weather_sync_to_player(state, session, packets);
    }
}

pub fn broadcast_lightning_strike(
    state: &mut ServerWeatherState,
    pos: DVec3,
    sessions: &[PlayerSession],
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) -> bool {
    let Some(encoded) = state.encode_lightning_bolt(pos.x, pos.y, pos.z) else {
        return false;
    };
    for &session in sessions {
        packets.write(to(session, PacketPayload::OwnEntityState(encoded.clone())));
    }
    true
}

fn sync_weather_to_joined_players(
    state: Res<ServerWeatherState>,
    joined: Query<&Owner, (With<Player>, Added<Player>)>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    if state.mode() == WeatherMode::Clear {
        return;
    }
    for &Owner(session) in &joined {
        send_weather_sync_to_player(&state, session, &mut packets);
    }
}

fn tick_thunder_lightning(
    mut state: ResMut<ServerWeatherState>,
    players: Query<(&Owner, &mcrs_minecraft_engine_world::entity::physics::Transform), With<Player>>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    if state.mode() != WeatherMode::Thunder {
        return;
    }
    let list: Vec<(PlayerSession, DVec3)> = players
        .iter()
        .map(|(o, tf)| (o.0, DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z)))
        .collect();
    if list.is_empty() {
        return;
    }
    state.auto_lightning_cooldown_s -= 0.05;
    if state.auto_lightning_cooldown_s > 0.0 {
        return;
    }
    // Schedule next automatic strike 6.5..12.0 s later.
    let next_cd = 6.5 + (state.next_rand_unit() as f32) * 5.5;
    state.auto_lightning_cooldown_s = next_cd;
    let pick = ((state.next_rand_unit() * list.len() as f64) as usize).min(list.len() - 1);
    let anchor = list[pick].1;
    let angle = state.next_rand_unit() * std::f64::consts::TAU;
    let dist = 28.0 + state.next_rand_unit() * 110.0;
    let strike_pos = DVec3::new(
        anchor.x + angle.cos() * dist,
        anchor.y,
        anchor.z + angle.sin() * dist,
    );
    let sessions: Vec<PlayerSession> = list.iter().map(|(s, _)| *s).collect();
    broadcast_lightning_strike(&mut state, strike_pos, &sessions, &mut packets);
}

#[derive(Clone, Default)]
pub struct Sector0WeatherPlugin;

impl Plugin for Sector0WeatherPlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            sub_app.init_resource::<ServerWeatherState>();
            sub_app.add_systems(Update, sync_weather_to_joined_players);
            sub_app.add_systems(bevy_app::FixedUpdate, tick_thunder_lightning);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_ecs::message::Messages;
    use bevy_ecs::prelude::World;
    use mcrs_minecraft_protocol::Decode;

    #[test]
    fn weather_mode_levels_and_sync_events_match_vanilla_contract() {
        let mut state = ServerWeatherState::default();
        assert_eq!(state.mode(), WeatherMode::Clear);
        assert_eq!(state.rain_level(), 0.0);
        assert_eq!(state.thunder_level(), 0.0);

        state.set_mode(WeatherMode::Rain);
        assert_eq!(state.rain_level(), 1.0);
        assert_eq!(state.thunder_level(), 0.0);
        assert!(matches!(
            state.build_sync_events(),
            [
                GameEventKind::BeginRaining,
                GameEventKind::RainLevelChange(r),
                GameEventKind::ThunderLevelChange(t),
            ] if (r - 1.0).abs() < 1e-6 && t.abs() < 1e-6
        ));

        state.set_mode(WeatherMode::Thunder);
        assert_eq!(state.rain_level(), 1.0);
        assert_eq!(state.thunder_level(), 1.0);
        assert!(matches!(
            state.build_sync_events(),
            [
                GameEventKind::BeginRaining,
                GameEventKind::RainLevelChange(r),
                GameEventKind::ThunderLevelChange(t),
            ] if (r - 1.0).abs() < 1e-6 && (t - 1.0).abs() < 1e-6
        ));

        state.set_mode(WeatherMode::Clear);
        assert!(matches!(
            state.build_sync_events(),
            [
                GameEventKind::EndRaining,
                GameEventKind::RainLevelChange(r),
                GameEventKind::ThunderLevelChange(t),
            ] if r.abs() < 1e-6 && t.abs() < 1e-6
        ));
    }

    #[test]
    fn lightning_bolt_packet_encodes_valid_entity_and_rejects_non_finite() {
        let mut state = ServerWeatherState::default();
        assert!(state.encode_lightning_bolt(f64::NAN, 0.0, 0.0).is_none());
        assert!(
            state
                .encode_lightning_bolt(0.0, f64::INFINITY, 0.0)
                .is_none()
        );

        let bytes = state
            .encode_lightning_bolt(12.5, -60.0, -34.0)
            .expect("finite lightning strike encodes");
        let mut slice: &[u8] = &bytes;
        let _packet_id = VarInt::decode(&mut slice).expect("packet id");
        let decoded = ClientboundAddEntity::decode(&mut slice).expect("decode AddEntity");
        assert_eq!(decoded.kind, EntityType::LightningBolt);
        assert_eq!(decoded.pos, DVec3::new(12.5, -60.0, -34.0));
    }

    #[test]
    fn apply_weather_mode_broadcasts_three_game_events_per_player() {
        let mut world = World::new();
        world.insert_resource(Messages::<OutboundPlayerPacket>::default());
        let mut state = ServerWeatherState::default();
        let sessions = [PlayerSession(1), PlayerSession(2)];

        let mut system_state =
            bevy_ecs::system::SystemState::<MessageWriter<OutboundPlayerPacket>>::new(&mut world);
        {
            let mut writer = system_state.get_mut(&mut world).expect("writer");
            apply_weather_mode(&mut state, WeatherMode::Thunder, &sessions, &mut writer);
        }
        system_state.apply(&mut world);

        let msgs = world.resource::<Messages<OutboundPlayerPacket>>();
        let collected: Vec<OutboundPlayerPacket> =
            msgs.iter_current_update_messages().cloned().collect();
        assert_eq!(collected.len(), 6);
        assert!(
            collected
                .iter()
                .all(|p| matches!(p.data, PacketPayload::GameEvent(_)))
        );
    }

    #[test]
    fn broadcast_lightning_strike_sends_encoded_add_entity_to_all_players() {
        let mut world = World::new();
        world.insert_resource(Messages::<OutboundPlayerPacket>::default());
        let mut state = ServerWeatherState::default();
        let sessions = [PlayerSession(3), PlayerSession(4)];

        let mut system_state =
            bevy_ecs::system::SystemState::<MessageWriter<OutboundPlayerPacket>>::new(&mut world);
        let ok = {
            let mut writer = system_state.get_mut(&mut world).expect("writer");
            broadcast_lightning_strike(
                &mut state,
                DVec3::new(0.0, -60.0, -25.0),
                &sessions,
                &mut writer,
            )
        };
        system_state.apply(&mut world);
        assert!(ok);

        let msgs = world.resource::<Messages<OutboundPlayerPacket>>();
        let collected: Vec<OutboundPlayerPacket> =
            msgs.iter_current_update_messages().cloned().collect();
        assert_eq!(collected.len(), 2);
        assert!(
            collected
                .iter()
                .all(|p| matches!(p.data, PacketPayload::OwnEntityState(_)))
        );
    }
}
