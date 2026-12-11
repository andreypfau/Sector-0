use std::collections::HashMap;

use bevy::prelude::*;
use glam::{DVec3, Vec3};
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
use sector0_protocol::messages::{
    FLAG_FIRE_ACTIVE, FLAG_HEADLIGHTS, FLAG_KNOCKED_OUT, FLAG_STABILIZER, FLAG_TURRET_DETACHED,
    GrenadeEventMsg, MedicalDetailedStateMsg, MedicalStateMsg, ModuleStatusEntry,
    PlayerStaminaSyncMsg, PlayerStanceSyncMsg, PlayerWeaponVisualSyncMsg, TurretDetachMsg,
    WeaponHitFeedbackMsg, WeaponStateSyncMsg,
};
use sector0_protocol::{
    ClientMessage, ServerMessage, VehicleSpawnMsg, VehicleStateMsg, decode_server, encode_client,
};
use sector0_vehicle_physics::DetachedTurretState;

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
    pub prev_pos: [f64; 3],
    pub vel: [f32; 3],
    pub yaw_rad: f32,
    pub prev_yaw_rad: f32,
    pub pitch_rad: f32,
    pub prev_pitch_rad: f32,
    pub roll_rad: f32,
    pub prev_roll_rad: f32,
    pub turret_yaw_rad: f32,
    pub prev_turret_yaw_rad: f32,
    pub turret_pitch_rad: f32,
    pub prev_turret_pitch_rad: f32,
    pub rcws_yaw_rad: f32,
    pub prev_rcws_yaw_rad: f32,
    pub rcws_pitch_rad: f32,
    pub prev_rcws_pitch_rad: f32,
    pub gear: i8,
    pub engine_rpm: f32,
    pub left_wheel_offsets: Vec<f32>,
    pub right_wheel_offsets: Vec<f32>,
    pub left_track_distance: f32,
    pub right_track_distance: f32,
    pub left_slip: f32,
    pub right_slip: f32,
    pub barrel_heat: Vec<f32>,
    pub lrf_distance_m: Option<f32>,
    pub lrf_zero_m: Option<f32>,
    pub reload_progress: f32,
    pub prev_reload_progress: f32,
    pub crew_swap_timer_s: Option<f32>,
    pub flags: u16,
    pub ext_flags: u16,
    pub selected_ammo_slot: u8,
    pub loaded_ammo_slot: u8,
    pub bustle_ammo_count: u16,
    pub hull_ammo_count: u16,
    pub per_slot_ammo: Vec<u16>,
    pub mg_mag_ammo: Vec<u16>,
    pub mg_reserve_ammo: Vec<u16>,
    pub mg_reload_progress: Vec<f32>,
    pub smoke_charges: u8,
    pub fpe_charges: u8,
    pub crew_alive_mask: u8,
    pub module_health: Vec<ModuleStatusEntry>,
    pub repair_progress: f32,
    pub deploy_progress: f32,
    pub steer_angle_rad: f32,
    pub pod_reload_progress: f32,
    pub destructible_deco_mask: u64,
    pub headlights_on: bool,
    pub last_tick: u32,
    pub state_interp_t: f32,
    pub main_recoil_elapsed_s: f32,
    pub rcws_recoil_elapsed_s: f32,
    pub turret_angular_vel_rad_s: f32,
}

impl Default for ClientVehicleRecord {
    fn default() -> Self {
        Self {
            vehicle_id: 0,
            spec_id: String::new(),
            pos: [0.0; 3],
            prev_pos: [0.0; 3],
            vel: [0.0; 3],
            yaw_rad: 0.0,
            prev_yaw_rad: 0.0,
            pitch_rad: 0.0,
            prev_pitch_rad: 0.0,
            roll_rad: 0.0,
            prev_roll_rad: 0.0,
            turret_yaw_rad: 0.0,
            prev_turret_yaw_rad: 0.0,
            turret_pitch_rad: 0.0,
            prev_turret_pitch_rad: 0.0,
            rcws_yaw_rad: 0.0,
            prev_rcws_yaw_rad: 0.0,
            rcws_pitch_rad: 0.0,
            prev_rcws_pitch_rad: 0.0,
            gear: 0,
            engine_rpm: 750.0,
            left_wheel_offsets: Vec::new(),
            right_wheel_offsets: Vec::new(),
            left_track_distance: 0.0,
            right_track_distance: 0.0,
            left_slip: 0.0,
            right_slip: 0.0,
            barrel_heat: Vec::new(),
            lrf_distance_m: None,
            lrf_zero_m: None,
            reload_progress: 1.0,
            prev_reload_progress: 1.0,
            crew_swap_timer_s: None,
            flags: FLAG_STABILIZER,
            ext_flags: 0,
            selected_ammo_slot: 0,
            loaded_ammo_slot: 0,
            bustle_ammo_count: 0,
            hull_ammo_count: 0,
            per_slot_ammo: Vec::new(),
            mg_mag_ammo: Vec::new(),
            mg_reserve_ammo: Vec::new(),
            mg_reload_progress: Vec::new(),
            smoke_charges: 0,
            fpe_charges: 0,
            crew_alive_mask: 0x0F,
            module_health: Vec::new(),
            repair_progress: 0.0,
            deploy_progress: 0.0,
            steer_angle_rad: 0.0,
            pod_reload_progress: 0.0,
            destructible_deco_mask: 0,
            headlights_on: false,
            last_tick: 0,
            state_interp_t: 1.0,
            main_recoil_elapsed_s: 10.0,
            rcws_recoil_elapsed_s: 10.0,
            turret_angular_vel_rad_s: 0.0,
        }
    }
}

fn finite_f32(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

fn finite_opt_f32(v: Option<f32>) -> Option<f32> {
    v.filter(|x| x.is_finite())
}

fn finite_pos(pos: [f64; 3]) -> [f64; 3] {
    if pos.iter().all(|v| v.is_finite()) {
        pos
    } else {
        [0.0; 3]
    }
}

pub fn shortest_angle_diff(from: f32, to: f32) -> f32 {
    let mut d = (to - from) % std::f32::consts::TAU;
    if d > std::f32::consts::PI {
        d -= std::f32::consts::TAU;
    } else if d < -std::f32::consts::PI {
        d += std::f32::consts::TAU;
    }
    d
}

pub fn lerp_angle(a: f32, b: f32, t: f32) -> f32 {
    a + shortest_angle_diff(a, b) * t.clamp(0.0, 1.0)
}

impl From<&VehicleSpawnMsg> for ClientVehicleRecord {
    fn from(msg: &VehicleSpawnMsg) -> Self {
        let pos = finite_pos(msg.pos);
        let yaw = finite_f32(msg.yaw_rad);
        let pitch = finite_f32(msg.pitch_rad);
        let roll = finite_f32(msg.roll_rad);
        let tyaw = finite_f32(msg.turret_yaw_rad);
        let tpitch = finite_f32(msg.turret_pitch_rad);
        let ryaw = finite_f32(msg.rcws_yaw_rad);
        let rpitch = finite_f32(msg.rcws_pitch_rad);
        Self {
            vehicle_id: msg.vehicle_id,
            spec_id: msg.spec_id.clone(),
            pos,
            prev_pos: pos,
            yaw_rad: yaw,
            prev_yaw_rad: yaw,
            pitch_rad: pitch,
            prev_pitch_rad: pitch,
            roll_rad: roll,
            prev_roll_rad: roll,
            turret_yaw_rad: tyaw,
            prev_turret_yaw_rad: tyaw,
            turret_pitch_rad: tpitch,
            prev_turret_pitch_rad: tpitch,
            rcws_yaw_rad: ryaw,
            prev_rcws_yaw_rad: ryaw,
            rcws_pitch_rad: rpitch,
            prev_rcws_pitch_rad: rpitch,
            ..Self::default()
        }
    }
}

impl ClientVehicleRecord {
    pub fn apply_state(&mut self, msg: &VehicleStateMsg) {
        let prev_tyaw = self.turret_yaw_rad;
        let prev_tpitch = self.turret_pitch_rad;
        self.prev_pos = self.pos;
        self.prev_yaw_rad = self.yaw_rad;
        self.prev_pitch_rad = self.pitch_rad;
        self.prev_roll_rad = self.roll_rad;
        self.prev_turret_yaw_rad = self.turret_yaw_rad;
        self.prev_turret_pitch_rad = self.turret_pitch_rad;
        self.prev_rcws_yaw_rad = self.rcws_yaw_rad;
        self.prev_rcws_pitch_rad = self.rcws_pitch_rad;
        self.prev_reload_progress = self.reload_progress;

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

        let dy = shortest_angle_diff(prev_tyaw, self.turret_yaw_rad);
        let dp = self.turret_pitch_rad - prev_tpitch;
        let tick_dt = msg.tick.saturating_sub(self.last_tick).clamp(1, 20) as f32 * 0.05;
        self.turret_angular_vel_rad_s = (dy.hypot(dp) / tick_dt).clamp(0.0, 10.0);

        self.gear = msg.gear;
        if msg.engine_rpm.is_finite() {
            self.engine_rpm = msg.engine_rpm.clamp(0.0, 12000.0);
        }
        self.left_wheel_offsets = msg
            .left_wheel_offsets
            .iter()
            .map(|&v| finite_f32(v))
            .collect();
        self.right_wheel_offsets = msg
            .right_wheel_offsets
            .iter()
            .map(|&v| finite_f32(v))
            .collect();
        if msg.left_track_distance.is_finite() {
            self.left_track_distance = msg.left_track_distance;
        }
        if msg.right_track_distance.is_finite() {
            self.right_track_distance = msg.right_track_distance;
        }
        if msg.left_slip.is_finite() {
            self.left_slip = msg.left_slip.clamp(0.0, 2.0);
        }
        if msg.right_slip.is_finite() {
            self.right_slip = msg.right_slip.clamp(0.0, 2.0);
        }
        self.barrel_heat = msg.barrel_heat.iter().map(|&v| finite_f32(v)).collect();
        self.lrf_distance_m = finite_opt_f32(msg.lrf_distance_m);
        self.lrf_zero_m = finite_opt_f32(msg.lrf_zero_m);
        if msg.reload_progress.is_finite() {
            self.reload_progress = msg.reload_progress.clamp(0.0, 1.0);
        }
        self.crew_swap_timer_s = finite_opt_f32(msg.crew_swap_timer_s);
        self.flags = msg.flags;
        self.ext_flags = msg.ext_flags;
        self.selected_ammo_slot = msg.selected_ammo_slot;
        self.loaded_ammo_slot = msg.loaded_ammo_slot;
        self.bustle_ammo_count = msg.bustle_ammo_count;
        self.hull_ammo_count = msg.hull_ammo_count;
        self.per_slot_ammo = msg.per_slot_ammo.clone();
        self.mg_mag_ammo = msg.mg_mag_ammo.clone();
        self.mg_reserve_ammo = msg.mg_reserve_ammo.clone();
        self.mg_reload_progress = msg
            .mg_reload_progress
            .iter()
            .map(|&v| finite_f32(v).clamp(0.0, 1.0))
            .collect();
        self.smoke_charges = msg.smoke_charges;
        self.fpe_charges = msg.fpe_charges;
        self.crew_alive_mask = msg.crew_alive_mask;
        self.module_health = msg.module_health.clone();
        if msg.repair_progress.is_finite() {
            self.repair_progress = msg.repair_progress.clamp(0.0, 1.0);
        }
        if msg.deploy_progress.is_finite() {
            self.deploy_progress = msg.deploy_progress.clamp(0.0, 1.0);
        }
        if msg.steer_angle_rad.is_finite() {
            self.steer_angle_rad = msg.steer_angle_rad.clamp(-1.2, 1.2);
        }
        if msg.pod_reload_progress.is_finite() {
            self.pod_reload_progress = msg.pod_reload_progress.clamp(0.0, 1.0);
        }
        self.destructible_deco_mask = msg.destroyed_deco_mask;
        self.headlights_on = (msg.flags & FLAG_HEADLIGHTS) != 0;
        self.last_tick = msg.tick;
        self.state_interp_t = 0.0;
    }

    pub fn advance_timers(&mut self, dt_s: f32) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        // Server ticks at 20 Hz (0.05s); advance interpolation fraction smoothly toward 1.0.
        self.state_interp_t = (self.state_interp_t + dt_s * 20.0).min(1.0);
        self.main_recoil_elapsed_s = (self.main_recoil_elapsed_s + dt_s).min(10.0);
        self.rcws_recoil_elapsed_s = (self.rcws_recoil_elapsed_s + dt_s).min(10.0);
        if self.state_interp_t >= 1.0 {
            self.turret_angular_vel_rad_s *= (-6.0 * dt_s).exp();
            if self.turret_angular_vel_rad_s < 1e-3 {
                self.turret_angular_vel_rad_s = 0.0;
            }
        }
    }

    pub fn smooth_pos(&self) -> [f64; 3] {
        let t = f64::from(self.state_interp_t.clamp(0.0, 1.0));
        [
            self.prev_pos[0] + (self.pos[0] - self.prev_pos[0]) * t,
            self.prev_pos[1] + (self.pos[1] - self.prev_pos[1]) * t,
            self.prev_pos[2] + (self.pos[2] - self.prev_pos[2]) * t,
        ]
    }

    pub fn smooth_yaw_rad(&self) -> f32 {
        lerp_angle(self.prev_yaw_rad, self.yaw_rad, self.state_interp_t)
    }

    pub fn smooth_pitch_rad(&self) -> f32 {
        lerp_angle(self.prev_pitch_rad, self.pitch_rad, self.state_interp_t)
    }

    pub fn smooth_roll_rad(&self) -> f32 {
        lerp_angle(self.prev_roll_rad, self.roll_rad, self.state_interp_t)
    }

    pub fn smooth_turret_yaw_rad(&self) -> f32 {
        lerp_angle(
            self.prev_turret_yaw_rad,
            self.turret_yaw_rad,
            self.state_interp_t,
        )
    }

    pub fn smooth_turret_pitch_rad(&self) -> f32 {
        lerp_angle(
            self.prev_turret_pitch_rad,
            self.turret_pitch_rad,
            self.state_interp_t,
        )
    }

    pub fn smooth_rcws_yaw_rad(&self) -> f32 {
        lerp_angle(
            self.prev_rcws_yaw_rad,
            self.rcws_yaw_rad,
            self.state_interp_t,
        )
    }

    pub fn smooth_rcws_pitch_rad(&self) -> f32 {
        lerp_angle(
            self.prev_rcws_pitch_rad,
            self.rcws_pitch_rad,
            self.state_interp_t,
        )
    }

    pub fn speed_mps(&self) -> f32 {
        self.vel[0].hypot(self.vel[2])
    }

    pub fn speed_kmh(&self) -> f32 {
        self.speed_mps() * 3.6
    }

    pub fn is_knocked_out(&self) -> bool {
        (self.flags & FLAG_KNOCKED_OUT) != 0
    }

    pub fn is_turret_detached(&self) -> bool {
        (self.flags & FLAG_TURRET_DETACHED) != 0
    }

    pub fn is_on_fire(&self) -> bool {
        (self.flags & FLAG_FIRE_ACTIVE) != 0
    }
}

#[derive(Clone, Debug)]
pub struct DetachedTurretRecord {
    pub vehicle_id: u32,
    pub spec_id: String,
    pub state: DetachedTurretState,
}

impl DetachedTurretRecord {
    pub fn from_msg(msg: &TurretDetachMsg, spec_id: String) -> Self {
        let pos = finite_pos(msg.pos);
        Self {
            vehicle_id: msg.vehicle_id,
            spec_id,
            state: DetachedTurretState {
                pos: DVec3::new(pos[0], pos[1], pos[2]),
                linear_vel: Vec3::new(
                    finite_f32(msg.linear_vel[0]),
                    finite_f32(msg.linear_vel[1]),
                    finite_f32(msg.linear_vel[2]),
                ),
                angular_vel: Vec3::new(
                    finite_f32(msg.angular_vel[0]),
                    finite_f32(msg.angular_vel[1]),
                    finite_f32(msg.angular_vel[2]),
                ),
                yaw_rad: finite_f32(msg.yaw_rad),
                pitch_rad: finite_f32(msg.pitch_rad),
                roll_rad: finite_f32(msg.roll_rad),
                resting: false,
            },
        }
    }

    pub fn sync_from_msg(&mut self, msg: &TurretDetachMsg) {
        let pos = finite_pos(msg.pos);
        self.state.pos = DVec3::new(pos[0], pos[1], pos[2]);
        self.state.linear_vel = Vec3::new(
            finite_f32(msg.linear_vel[0]),
            finite_f32(msg.linear_vel[1]),
            finite_f32(msg.linear_vel[2]),
        );
        self.state.angular_vel = Vec3::new(
            finite_f32(msg.angular_vel[0]),
            finite_f32(msg.angular_vel[1]),
            finite_f32(msg.angular_vel[2]),
        );
        self.state.yaw_rad = finite_f32(msg.yaw_rad);
        self.state.pitch_rad = finite_f32(msg.pitch_rad);
        self.state.roll_rad = finite_f32(msg.roll_rad);
        self.state.resting = self.state.linear_vel.length_squared() < 0.05
            && self.state.angular_vel.length_squared() < 0.08;
    }
}

#[derive(Resource, Default, Debug)]
pub struct Sector0ClientWorldState {
    pub vehicles: HashMap<u32, ClientVehicleRecord>,
    /// `vehicle_id -> (seat_id -> player_entity_id)` from authoritative `SeatOccupancy` packets.
    pub seat_occupancy: HashMap<u32, HashMap<String, u32>>,
    /// Detached turrets blown off by cookoff (`vehicle_id -> DetachedTurretRecord`).
    pub detached_turrets: HashMap<u32, DetachedTurretRecord>,
    /// Local player's authoritative firearm state (`WeaponStateSync`).
    pub local_weapon: Option<WeaponStateSyncMsg>,
    /// Latest hit confirmation telemetry (`WeaponHitFeedback`, never shown as arcade hitmarker).
    pub latest_hit_feedback: Option<WeaponHitFeedbackMsg>,
    /// Remote players' visible weapons & attachments (`entity_id -> visual`).
    pub remote_weapon_visuals: HashMap<u32, PlayerWeaponVisualSyncMsg>,
    /// Authoritative stance per player (`entity_id -> stance`).
    pub player_stances: HashMap<u32, PlayerStanceSyncMsg>,
    /// Local player stamina sync (`PlayerStaminaSync`).
    pub local_stamina: Option<PlayerStaminaSyncMsg>,
    /// Basic 7-zone medical state per player (`entity_id -> medical`).
    pub player_medical: HashMap<u32, MedicalStateMsg>,
    /// Detailed Tarkov medical state per player (`entity_id -> detailed`).
    pub player_medical_detailed: HashMap<u32, MedicalDetailedStateMsg>,
    /// Live thrown grenades tracked by `grenade_entity_id`.
    pub active_grenades: HashMap<u32, GrenadeEventMsg>,
    pub received_packets_total: u64,
    pub decode_errors_total: u64,
    pub vehicle_states_received: u64,
    pub projectile_spawns_received: u64,
    pub last_message_kind: String,
}

impl Sector0ClientWorldState {
    pub fn find_player_seat(&self, player_entity_id: u32) -> Option<(u32, String)> {
        for (&vehicle_id, seats) in &self.seat_occupancy {
            for (seat_id, &occ_id) in seats {
                if occ_id == player_entity_id {
                    return Some((vehicle_id, seat_id.clone()));
                }
            }
        }
        None
    }

    pub fn seat_occupant(&self, vehicle_id: u32, seat_id: &str) -> Option<u32> {
        self.seat_occupancy
            .get(&vehicle_id)
            .and_then(|m| m.get(seat_id).copied())
    }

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
                self.seat_occupancy.remove(id);
                self.detached_turrets.remove(id);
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
                        ..ClientVehicleRecord::default()
                    };
                    rec.apply_state(state);
                    // Avoid flying in from (0,0,0) on first state packet before VehicleSpawn.
                    rec.prev_pos = rec.pos;
                    rec.prev_yaw_rad = rec.yaw_rad;
                    rec.prev_pitch_rad = rec.pitch_rad;
                    rec.prev_roll_rad = rec.roll_rad;
                    rec.prev_turret_yaw_rad = rec.turret_yaw_rad;
                    rec.prev_turret_pitch_rad = rec.turret_pitch_rad;
                    rec.prev_rcws_yaw_rad = rec.rcws_yaw_rad;
                    rec.prev_rcws_pitch_rad = rec.rcws_pitch_rad;
                    rec.state_interp_t = 1.0;
                    self.vehicles.insert(state.vehicle_id, rec);
                }
            }
            ServerMessage::SeatOccupancy(occ) => {
                self.last_message_kind = format!(
                    "SeatOccupancy({}, count={})",
                    occ.vehicle_id,
                    occ.occupants.len()
                );
                let map: HashMap<String, u32> = occ
                    .occupants
                    .iter()
                    .map(|e| (e.seat_id.clone(), e.player_entity_id))
                    .collect();
                self.seat_occupancy.insert(occ.vehicle_id, map);
            }
            ServerMessage::TurretDetach(td) => {
                self.last_message_kind = format!("TurretDetach({})", td.vehicle_id);
                let spec_id = self
                    .vehicles
                    .get(&td.vehicle_id)
                    .map(|v| v.spec_id.clone())
                    .unwrap_or_else(|| "m1a2_sepv3_abrams".to_owned());
                if let Some(rec) = self.vehicles.get_mut(&td.vehicle_id) {
                    rec.flags |= FLAG_TURRET_DETACHED;
                }
                if let Some(existing) = self.detached_turrets.get_mut(&td.vehicle_id) {
                    existing.sync_from_msg(td);
                } else {
                    self.detached_turrets
                        .insert(td.vehicle_id, DetachedTurretRecord::from_msg(td, spec_id));
                }
            }
            ServerMessage::ProjectileSpawn(proj) => {
                self.projectile_spawns_received = self.projectile_spawns_received.saturating_add(1);
                self.last_message_kind = format!("ProjectileSpawn({})", proj.projectile_id);
                if let Some(rec) = self.vehicles.get_mut(&proj.owner_vehicle_id) {
                    if proj.caliber_mm >= 40.0 {
                        rec.main_recoil_elapsed_s = 0.0;
                    } else if proj.caliber_mm >= 10.0 {
                        rec.rcws_recoil_elapsed_s = 0.0;
                    }
                }
            }
            ServerMessage::WeaponStateSync(ws) => {
                self.last_message_kind = format!("WeaponStateSync({})", ws.weapon_id);
                if ws.weapon_id.is_empty() {
                    self.local_weapon = None;
                } else {
                    self.local_weapon = Some(ws.clone());
                }
            }
            ServerMessage::WeaponHitFeedback(hf) => {
                self.last_message_kind = format!("WeaponHitFeedback({})", hf.target_entity_id);
                self.latest_hit_feedback = Some(*hf);
            }
            ServerMessage::PlayerWeaponVisualSync(vis) => {
                self.last_message_kind = format!("PlayerWeaponVisualSync({})", vis.entity_id);
                if vis.weapon_id.is_empty() {
                    self.remote_weapon_visuals.remove(&vis.entity_id);
                } else {
                    self.remote_weapon_visuals
                        .insert(vis.entity_id, vis.clone());
                }
            }
            ServerMessage::PlayerStanceSync(st) => {
                self.last_message_kind = format!("PlayerStanceSync({})", st.entity_id);
                self.player_stances.insert(st.entity_id, *st);
            }
            ServerMessage::PlayerStaminaSync(st) => {
                self.last_message_kind = "PlayerStaminaSync".to_owned();
                self.local_stamina = Some(*st);
            }
            ServerMessage::MedicalState(med) => {
                self.last_message_kind = format!("MedicalState({})", med.entity_id);
                self.player_medical.insert(med.entity_id, med.clone());
            }
            ServerMessage::MedicalDetailedState(med) => {
                self.last_message_kind = format!("MedicalDetailedState({})", med.entity_id);
                self.player_medical_detailed
                    .insert(med.entity_id, med.clone());
            }
            ServerMessage::GrenadeEvent(g) => {
                self.last_message_kind = format!(
                    "GrenadeEvent({}, kind={})",
                    g.grenade_entity_id, g.event_kind
                );
                if g.event_kind == 4 || g.event_kind == 5 || g.event_kind == 6 {
                    self.active_grenades.remove(&g.grenade_entity_id);
                } else {
                    self.active_grenades.insert(g.grenade_entity_id, g.clone());
                }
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
