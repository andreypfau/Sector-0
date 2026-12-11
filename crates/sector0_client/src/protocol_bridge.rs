use std::collections::HashMap;

use bevy::prelude::*;
use mcrs_minecraft_network::client::ClientConnection;
use mcrs_minecraft_network::event::{Received, Trigger, Triggers};
use mcrs_minecraft_network::metrics::PlayTable;
use mcrs_minecraft_protocol::packets::common;
use mcrs_minecraft_protocol::packets::table::{Decoded, Row, Visit, row_of};
use mcrs_minecraft_protocol::{
    Bounded, ConnectionState, Decode, Packet, PacketSide, RawBytes, WritePacket,
};
use mcrs_minecraft_protocol_game::serverbound::ServerboundCustomPayload;
use mcrs_minecraft_protocol_game::table::game_clientbound;
use mcrs_minecraft_resource::{ResourceLocation, rl};
use sector0_protocol::{
    ClientMessage, ServerMessage, VehicleSpawnMsg, VehicleStateMsg, decode_server, encode_client,
};

pub const SECTOR0_CHANNEL: ResourceLocation<'static> = rl!("sector0:v1");

pub const CLIENTBOUND_CUSTOM_PAYLOAD_ID: i32 =
    match row_of(game_clientbound::NAMES, "custom_payload") {
        Some(id) => id,
        None => -1,
    };

#[derive(Debug)]
pub struct Sector0PlayCustomPayloadPacket<'a>(pub common::clientbound::Payload<'a>);

impl<'a> Decode<'a> for Sector0PlayCustomPayloadPacket<'a> {
    fn decode(r: &mut &'a [u8]) -> mcrs_minecraft_protocol::Result<Self> {
        Ok(Self(common::clientbound::Payload::decode(r)?))
    }
}

impl Packet for Sector0PlayCustomPayloadPacket<'_> {
    const ID: i32 = CLIENTBOUND_CUSTOM_PAYLOAD_ID;
    const NAME: &'static str = "custom_payload";
    const SIDE: PacketSide = PacketSide::Clientbound;
    const STATE: ConnectionState = ConnectionState::Game;
}

pub struct Sector0PlayCustomPayload;

impl Row for Sector0PlayCustomPayload {
    type Packet<'a> = Sector0PlayCustomPayloadPacket<'a>;
}

fn sector0_game_clientbound_visit(
    id: i32,
    r: &mut &[u8],
    triggers: &mut Triggers,
) -> mcrs_minecraft_protocol::Result<Decoded<Trigger>> {
    if id == CLIENTBOUND_CUSTOM_PAYLOAD_ID && CLIENTBOUND_CUSTOM_PAYLOAD_ID >= 0 {
        let _ = common::clientbound::Payload::decode(r)?;
        return Ok(Decoded::Packet(triggers.row::<Sector0PlayCustomPayload>()));
    }
    game_clientbound::visit::<Triggers>(id, r, triggers)
}

/// Drop-in replacement for `mcrs_minecraft_client_world::game_packets::GAME_CLIENTBOUND`
/// that additionally dispatches Play-state `custom_payload` packets without forking `mcrs`.
pub const SECTOR0_GAME_CLIENTBOUND: PlayTable =
    PlayTable::new(&game_clientbound::TABLE, sector0_game_clientbound_visit);

#[derive(Message, Clone, Debug)]
pub struct Sector0ServerEvent {
    pub message: ServerMessage,
}

#[derive(Clone, Debug)]
pub struct ClientVehicleRecord {
    pub vehicle_id: u32,
    pub spec_id: String,
    pub pos: [f64; 3],
    pub vel: [f32; 3],
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub roll_rad: f32,
    pub turret_yaw_rad: f32,
    pub turret_pitch_rad: f32,
    pub rcws_yaw_rad: f32,
    pub rcws_pitch_rad: f32,
    pub destructible_deco_mask: u64,
    pub headlights_on: bool,
    pub last_tick: u32,
}

fn finite_f32(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

fn finite_pos(pos: [f64; 3]) -> [f64; 3] {
    if pos.iter().all(|v| v.is_finite()) {
        pos
    } else {
        [0.0; 3]
    }
}

impl From<&VehicleSpawnMsg> for ClientVehicleRecord {
    fn from(msg: &VehicleSpawnMsg) -> Self {
        Self {
            vehicle_id: msg.vehicle_id,
            spec_id: msg.spec_id.clone(),
            pos: finite_pos(msg.pos),
            vel: [0.0; 3],
            yaw_rad: finite_f32(msg.yaw_rad),
            pitch_rad: finite_f32(msg.pitch_rad),
            roll_rad: finite_f32(msg.roll_rad),
            turret_yaw_rad: finite_f32(msg.turret_yaw_rad),
            turret_pitch_rad: finite_f32(msg.turret_pitch_rad),
            rcws_yaw_rad: finite_f32(msg.rcws_yaw_rad),
            rcws_pitch_rad: finite_f32(msg.rcws_pitch_rad),
            destructible_deco_mask: 0,
            headlights_on: false,
            last_tick: 0,
        }
    }
}

impl ClientVehicleRecord {
    pub fn apply_state(&mut self, msg: &VehicleStateMsg) {
        if msg.pos.iter().all(|v| v.is_finite()) {
            self.pos = msg.pos;
        }
        if msg.vel.iter().all(|v| v.is_finite()) {
            self.vel = msg.vel;
        }
        if msg.yaw_rad.is_finite() {
            self.yaw_rad = msg.yaw_rad;
        }
        if msg.pitch_rad.is_finite() {
            self.pitch_rad = msg.pitch_rad;
        }
        if msg.roll_rad.is_finite() {
            self.roll_rad = msg.roll_rad;
        }
        if msg.turret_yaw_rad.is_finite() {
            self.turret_yaw_rad = msg.turret_yaw_rad;
        }
        if msg.turret_pitch_rad.is_finite() {
            self.turret_pitch_rad = msg.turret_pitch_rad;
        }
        if msg.rcws_yaw_rad.is_finite() {
            self.rcws_yaw_rad = msg.rcws_yaw_rad;
        }
        if msg.rcws_pitch_rad.is_finite() {
            self.rcws_pitch_rad = msg.rcws_pitch_rad;
        }
        self.destructible_deco_mask = msg.destroyed_deco_mask;
        self.headlights_on = (msg.flags & sector0_protocol::FLAG_HEADLIGHTS) != 0;
        self.last_tick = msg.tick;
    }
}

#[derive(Resource, Default, Debug)]
pub struct Sector0ClientWorldState {
    pub vehicles: HashMap<u32, ClientVehicleRecord>,
    pub received_packets_total: u64,
    pub decode_errors_total: u64,
    pub vehicle_states_received: u64,
    pub projectile_spawns_received: u64,
    pub last_message_kind: String,
}

impl Sector0ClientWorldState {
    pub fn apply_server_message(&mut self, msg: &ServerMessage) {
        self.received_packets_total = self.received_packets_total.saturating_add(1);
        match msg {
            ServerMessage::VehicleSpawn(spawn) => {
                self.last_message_kind =
                    format!("VehicleSpawn({}, {})", spawn.vehicle_id, spawn.spec_id);
                self.vehicles
                    .insert(spawn.vehicle_id, ClientVehicleRecord::from(spawn));
            }
            ServerMessage::VehicleDespawn(id) => {
                self.last_message_kind = format!("VehicleDespawn({id})");
                self.vehicles.remove(id);
            }
            ServerMessage::VehicleState(state) => {
                self.vehicle_states_received = self.vehicle_states_received.saturating_add(1);
                self.last_message_kind =
                    format!("VehicleState({}, tick={})", state.vehicle_id, state.tick);
                if let Some(rec) = self.vehicles.get_mut(&state.vehicle_id) {
                    rec.apply_state(state);
                } else {
                    let mut rec = ClientVehicleRecord {
                        vehicle_id: state.vehicle_id,
                        spec_id: "m1a2_sepv3_abrams".to_owned(),
                        pos: [0.0; 3],
                        vel: [0.0; 3],
                        yaw_rad: 0.0,
                        pitch_rad: 0.0,
                        roll_rad: 0.0,
                        turret_yaw_rad: 0.0,
                        turret_pitch_rad: 0.0,
                        rcws_yaw_rad: 0.0,
                        rcws_pitch_rad: 0.0,
                        destructible_deco_mask: 0,
                        headlights_on: false,
                        last_tick: 0,
                    };
                    rec.apply_state(state);
                    self.vehicles.insert(state.vehicle_id, rec);
                }
            }
            ServerMessage::ProjectileSpawn(proj) => {
                self.projectile_spawns_received = self.projectile_spawns_received.saturating_add(1);
                self.last_message_kind = format!("ProjectileSpawn({})", proj.projectile_id);
            }
            other => {
                self.last_message_kind = format!("{:?}", std::mem::discriminant(other));
            }
        }
    }
}

pub fn send_sector0_client_message(
    conn: &mut ClientConnection,
    msg: &ClientMessage,
) -> Result<(), String> {
    let encoded = encode_client(msg).map_err(|err| format!("sector0 encode_client: {err}"))?;
    let payload = common::serverbound::Payload::Raw(common::serverbound::CustomPayload {
        channel: SECTOR0_CHANNEL,
        data: Bounded(RawBytes(&encoded)),
    });
    let packet = ServerboundCustomPayload(payload);
    conn.write_packet_fallible(&packet)
        .map_err(|err| format!("write ServerboundCustomPayload: {err}"))
}

pub struct Sector0ProtocolPlugin;

impl Plugin for Sector0ProtocolPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Sector0ClientWorldState>()
            .add_message::<Sector0ServerEvent>()
            .add_observer(on_clientbound_custom_payload);
    }
}

fn on_clientbound_custom_payload(
    on: On<Received<Sector0PlayCustomPayload>>,
    mut state: ResMut<Sector0ClientWorldState>,
    mut events: MessageWriter<Sector0ServerEvent>,
) {
    let Some(Sector0PlayCustomPayloadPacket(common::clientbound::Payload::Raw(raw))) = on.packet()
    else {
        return;
    };
    if raw.channel != SECTOR0_CHANNEL {
        return;
    }
    match decode_server(raw.data.0.0) {
        Ok(message) => {
            if matches!(
                message,
                ServerMessage::VehicleSpawn(_) | ServerMessage::VehicleDespawn(_)
            ) {
                tracing::info!(?message, "sector0:v1 vehicle lifecycle event");
            }
            state.apply_server_message(&message);
            events.write(Sector0ServerEvent { message });
        }
        Err(err) => {
            state.decode_errors_total = state.decode_errors_total.saturating_add(1);
            tracing::warn!(%err, "failed to decode sector0:v1 server message");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcrs_minecraft_protocol::Encode;
    use sector0_protocol::encode_server;

    #[test]
    fn custom_payload_id_exists_in_game_clientbound_table() {
        const {
            assert!(
                CLIENTBOUND_CUSTOM_PAYLOAD_ID >= 0,
                "game_clientbound must contain custom_payload"
            );
        }
    }

    #[test]
    fn roundtrip_server_vehicle_spawn_through_mcrs_custom_payload() {
        let msg = ServerMessage::VehicleSpawn(VehicleSpawnMsg {
            vehicle_id: 42,
            spec_id: "m1a2_sepv3_abrams".to_owned(),
            pos: [10.5, 64.0, -22.25],
            yaw_rad: 0.75,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            turret_yaw_rad: 0.25,
            turret_pitch_rad: 0.1,
            rcws_yaw_rad: 0.0,
            rcws_pitch_rad: 0.0,
            team_id: 1,
        });
        let s0_bytes = encode_server(&msg).expect("encode_server");
        let payload = common::clientbound::Payload::Raw(common::clientbound::CustomPayload {
            channel: SECTOR0_CHANNEL,
            data: Bounded(std::borrow::Cow::Owned(RawBytes(&s0_bytes))),
        });
        let mut wire = Vec::new();
        payload.encode(&mut wire).expect("encode custom payload");

        let mut slice = wire.as_slice();
        let mut triggers = Triggers;
        let decoded = sector0_game_clientbound_visit(
            CLIENTBOUND_CUSTOM_PAYLOAD_ID,
            &mut slice,
            &mut triggers,
        )
        .expect("visit custom_payload");
        assert!(matches!(decoded, Decoded::Packet(_)));
        assert!(slice.is_empty());

        let mut body = wire.as_slice();
        let packet = Sector0PlayCustomPayloadPacket::decode(&mut body).expect("decode packet");
        let common::clientbound::Payload::Raw(raw) = packet.0 else {
            panic!("expected Raw payload");
        };
        assert_eq!(raw.channel, SECTOR0_CHANNEL);
        let roundtripped = decode_server(raw.data.0.0).expect("decode_server");
        assert_eq!(roundtripped, msg);

        let mut world_state = Sector0ClientWorldState::default();
        world_state.apply_server_message(&roundtripped);
        assert_eq!(world_state.received_packets_total, 1);
        let rec = world_state.vehicles.get(&42).expect("vehicle stored");
        assert_eq!(rec.spec_id, "m1a2_sepv3_abrams");
        assert_eq!(rec.pos, [10.5, 64.0, -22.25]);
    }

    #[test]
    fn sanitizes_non_finite_vehicle_packets_and_tracks_headlights() {
        let mut world_state = Sector0ClientWorldState::default();
        let bad_spawn = ServerMessage::VehicleSpawn(VehicleSpawnMsg {
            vehicle_id: 7,
            spec_id: "m1a2_sepv3_abrams".to_owned(),
            pos: [f64::NAN, 64.0, f64::INFINITY],
            yaw_rad: f32::NAN,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            turret_yaw_rad: f32::INFINITY,
            turret_pitch_rad: 0.0,
            rcws_yaw_rad: 0.0,
            rcws_pitch_rad: 0.0,
            team_id: 0,
        });
        world_state.apply_server_message(&bad_spawn);
        let rec = world_state.vehicles.get(&7).expect("vehicle stored");
        assert!(rec.pos.iter().all(|v| v.is_finite()));
        assert!(rec.yaw_rad.is_finite());
        assert!(rec.turret_yaw_rad.is_finite());
        assert!(!rec.headlights_on);

        let state = ServerMessage::VehicleState(VehicleStateMsg {
            vehicle_id: 7,
            tick: 10,
            pos: [1.0, 2.0, 3.0],
            vel: [0.0; 3],
            yaw_rad: 0.5,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            turret_yaw_rad: 0.2,
            turret_pitch_rad: 0.1,
            rcws_yaw_rad: 0.0,
            rcws_pitch_rad: 0.0,
            gear: 1,
            engine_rpm: 1200.0,
            left_wheel_offsets: vec![],
            right_wheel_offsets: vec![],
            left_track_distance: 0.0,
            right_track_distance: 0.0,
            left_slip: 0.0,
            right_slip: 0.0,
            barrel_heat: vec![],
            lrf_distance_m: None,
            reload_progress: 0.0,
            crew_swap_timer_s: None,
            flags: sector0_protocol::FLAG_HEADLIGHTS,
            selected_ammo_slot: 0,
            bustle_ammo_count: 10,
            hull_ammo_count: 0,
            smoke_charges: 4,
            fpe_charges: 2,
            crew_alive_mask: 0x0F,
            module_health: vec![],
            loaded_ammo_slot: 0,
            per_slot_ammo: vec![],
            mg_mag_ammo: vec![],
            mg_reserve_ammo: vec![],
            mg_reload_progress: vec![],
            era_depleted_mask: 0,
            repair_progress: 0.0,
            lrf_zero_m: None,
            destroyed_deco_mask: 0,
            ext_flags: 0,
            deploy_progress: 0.0,
            steer_angle_rad: 0.0,
            pod_reload_progress: 0.0,
            active_charge_index: 0,
            remaining_salvo_rounds: 0,
            rocket_tube_mask: 0,
        });
        world_state.apply_server_message(&state);
        let rec = world_state.vehicles.get(&7).expect("vehicle updated");
        assert!(rec.headlights_on);
        assert_eq!(rec.pos, [1.0, 2.0, 3.0]);
    }
}
