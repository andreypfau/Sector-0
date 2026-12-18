use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::sync::OnceLock;
use std::time::Instant;

use bevy::prelude::*;
use flate2::read::ZlibDecoder;
use glam::{DVec3, Quat, Vec3};
use mcrs_minecraft_network::client::{ClientConnection, ConnectionEnded};
use mcrs_minecraft_network::event::{Received, Trigger, Triggers};
use mcrs_minecraft_network::metrics::PlayTable;
use mcrs_minecraft_protocol::packets::common;
use mcrs_minecraft_protocol::packets::table::{Decoded, Row, Visit, row_of};
use mcrs_minecraft_protocol::{
    Bounded, ConnectionState, Decode, Packet, PacketSide, RawBytes, WritePacket,
};
use mcrs_minecraft_protocol_game::clientbound::{
    ClientboundLogin, ClientboundRemoveEntities, ClientboundRespawn,
};
use mcrs_minecraft_protocol_game::serverbound::ServerboundCustomPayload;
use mcrs_minecraft_protocol_game::table::game_clientbound;
use mcrs_minecraft_resource::{ResourceLocation, rl};
use sector0_protocol::messages::{
    BackpackContentsSyncMsg, EwJammerEntry, FLAG_BLOWOUT_VENTING, FLAG_FIRE_ACTIVE,
    FLAG_HEADLIGHTS, FLAG_KNOCKED_OUT, FLAG_REPAIRING, FLAG_STABILIZER, FLAG_TURRET_DETACHED,
    FiberFilamentSyncMsg, FpvLinkTelemetryMsg,
    FuelFirePatchEntry, GrenadeEventMsg, IndirectSolutionMsg, MagPackSessionSyncMsg,
    MapTileChunkMsg, MedicalDetailedStateMsg, MedicalInspectSnapshotMsg, MedicalSessionAckMsg,
    MedicalStateMsg, ModuleStatusEntry, PeerMedicalVisualSyncMsg, PeerUavVisualEntry,
    PlayerGearSyncMsg, PlayerStaminaSyncMsg, PlayerStanceSyncMsg, PlayerWeaponVisualSyncMsg,
    RadioScanResultMsg, RadioSpectrumSnapshotMsg, RadioStateSyncMsg, RadioUdpSessionMsg,
    RagdollNpcEntry, SpotFeedbackMsg, TacticalMapSnapshotMsg, TurretDetachMsg,
    UavDropProjectileMsg, UavFlightPhase, UavLauncherStateMsg, UavSpawnMsg, UavStateEntry,
    UavWaypointEntry, WeaponHitFeedbackMsg, WeaponStateSyncMsg, XRayHitMsg,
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

fn sanitize_f32(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

fn sanitize_vec3(v: [f32; 3]) -> [f32; 3] {
    [
        sanitize_f32(v[0], 0.0),
        sanitize_f32(v[1], 0.0),
        sanitize_f32(v[2], 0.0),
    ]
}

fn sanitize_dvec3(v: [f64; 3], fallback: [f64; 3]) -> [f64; 3] {
    if v.iter().all(|c| c.is_finite()) {
        v
    } else {
        fallback
    }
}

mod uav_pose;
pub(crate) use uav_pose::{UavPose, UavTrack};

/// Client-side tracked UAV (spawned via `UavSpawn`, updated via `UavStateBatch`).
#[derive(Clone, Debug)]
pub struct ClientUavRecord {
    pub uav_id: u32,
    pub owner_launcher_id: u32,
    pub owner_entity_id: u32,
    pub team_id: u8,
    pub spec_id: String,
    pub payload_id: String,
    pub pos: [f64; 3],
    pub prev_pos: [f64; 3],
    pub vel: [f32; 3],
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub roll_rad: f32,
    pub gimbal_yaw_rad: f32,
    pub gimbal_pitch_rad: f32,
    pub prop_rpm: f32,
    pub(crate) surface_pose: [f32; 2],
    pub flight_phase: UavFlightPhase,
    pub flags: u16,
    pub remaining_fuel_s: f32,
    pub active_waypoint_idx: u8,
    pub terminal_mode: u8,
    pub orbit_radius_m: f32,
    pub waypoints: Vec<UavWaypointEntry>,
    pub target_pos: [f64; 3],
    pub(crate) track: UavTrack,
}

impl From<&UavSpawnMsg> for ClientUavRecord {
    fn from(m: &UavSpawnMsg) -> Self {
        let pos = sanitize_dvec3(m.pos, [0.0, 0.0, 0.0]);
        Self {
            uav_id: m.uav_id,
            owner_launcher_id: m.owner_launcher_id,
            owner_entity_id: m.owner_entity_id,
            team_id: m.team_id,
            spec_id: m.spec_id.clone(),
            payload_id: m.payload_id.clone(),
            pos,
            prev_pos: pos,
            vel: sanitize_vec3(m.vel),
            yaw_rad: sanitize_f32(m.yaw_rad, 0.0),
            pitch_rad: sanitize_f32(m.pitch_rad, 0.0),
            roll_rad: sanitize_f32(m.roll_rad, 0.0),
            gimbal_yaw_rad: 0.0,
            gimbal_pitch_rad: -0.35,
            prop_rpm: 6000.0,
            surface_pose: [0.; 2],
            flight_phase: UavFlightPhase::Cruise,
            flags: m.flags,
            remaining_fuel_s: 300.0,
            active_waypoint_idx: 0,
            terminal_mode: m.terminal_mode,
            orbit_radius_m: sanitize_f32(m.orbit_radius_m, 120.0),
            waypoints: m.waypoints.clone(),
            target_pos: sanitize_dvec3(m.target_pos, pos),
            track: UavTrack::default(),
        }
    }
}

impl ClientUavRecord {
    pub(crate) fn render_pose(&self) -> UavPose {
        self.track.sampled.unwrap_or_else(|| UavPose::from(self))
    }

    fn apply_entry_at(&mut self, e: &UavStateEntry, tick: u32, now_ns: i64) {
        self.prev_pos = self.pos;
        self.pos = sanitize_dvec3(e.pos, self.pos);
        self.vel = sanitize_vec3(e.vel);
        self.yaw_rad = sanitize_f32(e.yaw_rad, self.yaw_rad);
        self.pitch_rad = sanitize_f32(e.pitch_rad, self.pitch_rad);
        self.roll_rad = sanitize_f32(e.roll_rad, self.roll_rad);
        self.gimbal_yaw_rad = sanitize_f32(e.gimbal_yaw_rad, self.gimbal_yaw_rad);
        self.gimbal_pitch_rad = sanitize_f32(e.gimbal_pitch_rad, self.gimbal_pitch_rad);
        self.prop_rpm = sanitize_f32(e.prop_rpm, self.prop_rpm);
        self.surface_pose = [
            sanitize_f32(e.elevon_left_rad, 0.),
            sanitize_f32(e.elevon_right_rad, 0.),
        ];
        self.flight_phase = e.flight_phase;
        self.flags = e.flags;
        self.remaining_fuel_s = sanitize_f32(e.remaining_fuel_s, self.remaining_fuel_s);
        self.active_waypoint_idx = e.active_waypoint_idx;
        self.track.push(UavPose::from(&*self), tick, now_ns);
    }
}

#[cfg(test)]
mod uav_frame_tests {
    use super::*;

    #[test]
    fn camera_and_model_sample_positions_between_network_ticks() {
        let (mut rec, _) = crate::tactical::uav::sample_qa_uav_preview("rq20_puma", false, 0.0);
        let id = rec.uav_id;
        for (tick, x) in [(1_u32, 1.0), (2, 2.0)] {
            let entry = UavStateEntry {
                uav_id: id,
                pos: [x, 0.0, 0.0],
                vel: [20.0, 0.0, 0.0],
                yaw_rad: 0.0,
                pitch_rad: 0.0,
                roll_rad: 0.0,
                gimbal_yaw_rad: 0.0,
                gimbal_pitch_rad: 0.0,
                elevon_left_rad: 0.0,
                elevon_right_rad: 0.0,
                prop_rpm: 0.0,
                flight_phase: UavFlightPhase::Cruise,
                flags: 0,
                remaining_fuel_s: 30.0,
                active_waypoint_idx: 0,
            };
            rec.apply_entry_at(&entry, tick, i64::from(tick) * SERVER_TICK_NS);
        }
        for ms in [50, 60, 75, 90, 100] {
            rec.track.sample_at(JITTER_BUFFER_NS + ms * 1_000_000);
            assert!((rec.render_pose().pos.x - ms as f64 * 0.02).abs() < 1e-6);
        }
        assert_eq!(rec.pos[0], 2.0);
    }
}

/// Client-side tracked active artillery/tank projectile for 3D rendering, shell whistle, and supersonic crack audio.
#[derive(Clone, Debug)]
pub struct ClientProjectileRecord {
    pub projectile_id: u32,
    pub owner_vehicle_id: u32,
    pub shell_id: String,
    pub projectile_model_id: Option<String>,
    pub render_scale: f32,
    pub origin: [f64; 3],
    pub spin_rad_s: f32,
    pub caliber_mm: f32,
    pub drag_coeff: f32,
    pub motor_burn_s: f32,
    pub motor_accel_mps2: f32,
    pub guidance_mode: u8,
    pub max_age_s: f32,
    pub pos: [f64; 3],
    pub prev_pos: [f64; 3],
    pub vel: [f32; 3],
    pub flight_phase: u8,
    pub crack_played: bool,
    pub whistle_played: bool,
    pub flyby_played: bool,
    pub age_s: f32,
}

impl Default for ClientProjectileRecord {
    fn default() -> Self {
        Self {
            projectile_id: 0,
            owner_vehicle_id: 0,
            shell_id: String::new(),
            projectile_model_id: None,
            render_scale: 1.0,
            origin: [0.0; 3],
            spin_rad_s: 0.0,
            caliber_mm: 0.0,
            drag_coeff: 0.0,
            motor_burn_s: 0.0,
            motor_accel_mps2: 0.0,
            guidance_mode: 0,
            max_age_s: 6.5,
            pos: [0.0; 3],
            prev_pos: [0.0; 3],
            vel: [0.0; 3],
            flight_phase: 0,
            crack_played: false,
            whistle_played: false,
            flyby_played: false,
            age_s: 0.0,
        }
    }
}

fn resolve_projectile_model_and_spin(
    explicit_model_id: &str,
    shell_id: &str,
    caliber_mm: f32,
    motor_burn_s: f32,
    guidance_mode: u8,
) -> (Option<String>, f32) {
    let trimmed = explicit_model_id.trim();
    let model_id = if !trimmed.is_empty() {
        Some(trimmed.to_owned())
    } else if caliber_mm < 40.0 {
        None
    } else {
        let lower = shell_id.to_ascii_lowercase();
        if motor_burn_s > 0.0
            || lower.contains("rocket")
            || lower.contains("gmlrs")
            || lower.contains("grad")
            || lower.contains("9m22")
            || lower.contains("m31")
        {
            if caliber_mm >= 200.0
                || lower.contains("227")
                || lower.contains("gmlrs")
                || lower.contains("m31")
            {
                Some("rocket_227_gmlrs".to_owned())
            } else {
                Some("rocket_122_grad".to_owned())
            }
        } else if caliber_mm >= 140.0
            || guidance_mode != 0
            || lower.contains("155")
            || lower.contains("152")
            || lower.contains("krasnopol")
            || lower.contains("excalibur")
        {
            Some("artillery_155_he".to_owned())
        } else if lower.contains("apfsds")
            || lower.contains("sabot")
            || lower.contains("m829")
            || lower.contains("dm73")
            || lower.contains("3bm")
            || lower.contains("3vb")
        {
            Some("apfsds_120_125".to_owned())
        } else {
            Some("heat_he_120_125".to_owned())
        }
    };
    let spin_rad_s = match model_id.as_deref() {
        Some("rocket_122_grad") => 12.0,
        Some("rocket_227_gmlrs") => 8.0,
        Some("artillery_155_he") => 45.0,
        Some("apfsds_120_125") => 18.0,
        Some("heat_he_120_125") => 32.0,
        _ => 0.0,
    };
    (model_id, spin_rad_s)
}

/// Decoded 64×64 satellite map tile from `MapTileChunkMsg` (`9 B` per cell).
#[derive(Clone, Debug)]
pub struct DecodedSatTile {
    pub tile_x: i32,
    pub tile_z: i32,
    pub revision: u32,
    pub step_blocks: u8,
    pub side_cells: u8,
    /// Row-major `side_cells * side_cells` RGBA pixels (top surface RGB + height-shaded alpha=255).
    pub rgb: Vec<[u8; 3]>,
    pub top_y: Vec<i16>,
    pub surface_flags: Vec<u8>,
}

/// Decompresses a server `MapTileChunkMsg` zlib payload (`side_cells^2 * 9` bytes).
#[must_use]
pub fn decode_map_tile_chunk(msg: &MapTileChunkMsg) -> Option<DecodedSatTile> {
    let side = msg.side_cells.max(1) as usize;
    let cells = side.checked_mul(side)?;
    let expected_bytes = cells.checked_mul(9)?;
    if expected_bytes > 262_144 {
        return None;
    }
    let decoder = ZlibDecoder::new(msg.zlib_payload.as_slice());
    let mut raw = Vec::with_capacity(expected_bytes);
    decoder
        .take((expected_bytes + 1) as u64)
        .read_to_end(&mut raw)
        .ok()?;
    if raw.len() != expected_bytes {
        return None;
    }
    let mut rgb = Vec::with_capacity(cells);
    let mut top_y = Vec::with_capacity(cells);
    let mut surface_flags = Vec::with_capacity(cells);
    for chunk in raw.as_chunks::<9>().0 {
        let y = i16::from_be_bytes([chunk[0], chunk[1]]);
        top_y.push(y);
        rgb.push([chunk[2], chunk[3], chunk[4]]);
        surface_flags.push(chunk[8]);
    }
    Some(DecodedSatTile {
        tile_x: msg.tile_x,
        tile_z: msg.tile_z,
        revision: msg.revision,
        step_blocks: msg.step_blocks.max(1),
        side_cells: msg.side_cells.max(1),
        rgb,
        top_y,
        surface_flags,
    })
}

/// Java `VehicleClientEntity` snapshot interpolation constants.
pub const SERVER_TICK_NS: i64 = 50_000_000;
pub const JITTER_BUFFER_NS: i64 = 100_000_000;
pub const CLOCK_RESET_THRESHOLD_NS: i64 = 250_000_000;
pub const CLOCK_DRIFT_GAIN: f64 = 0.05;
pub const MAX_EXTRAPOLATION_NS: i64 = 35_000_000;
pub const SNAPSHOT_RING_CAP: usize = 8;

/// Process-wide monotonic nanosecond clock shared between packet ingest and frame sampling.
#[must_use]
pub fn monotonic_now_ns() -> i64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let elapsed = EPOCH.get_or_init(Instant::now).elapsed();
    elapsed.as_nanos().min(i64::MAX as u128) as i64
}

pub const MAX_INLINE_WHEELS: usize = 8;

#[inline]
fn pack_inline_wheels(src: &[f32]) -> ([f32; MAX_INLINE_WHEELS], u8) {
    let mut arr = [0.0_f32; MAX_INLINE_WHEELS];
    let n = src.len().min(MAX_INLINE_WHEELS);
    for (dst, &v) in arr.iter_mut().zip(src.iter().take(n)) {
        *dst = if v.is_finite() { v } else { 0.0 };
    }
    (arr, n as u8)
}

#[derive(Clone, Debug)]
pub struct TimedVehicleSnapshot {
    pub server_time_ns: i64,
    /// Frozen monotonic local-clock render timestamp (`server_time_ns + clock_offset_ns` at arrival).
    pub timeline_ns: i64,
    pub pos: [f64; 3],
    pub vel: [f32; 3],
    pub hull_rot: Quat,
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub roll_rad: f32,
    pub turret_yaw_rad: f32,
    pub turret_pitch_rad: f32,
    pub rcws_yaw_rad: f32,
    pub rcws_pitch_rad: f32,
    pub left_track_distance: f32,
    pub right_track_distance: f32,
    pub left_wheel_offsets: [f32; MAX_INLINE_WHEELS],
    pub left_wheel_len: u8,
    pub right_wheel_offsets: [f32; MAX_INLINE_WHEELS],
    pub right_wheel_len: u8,
    pub steer_angle_rad: f32,
    pub deploy_progress: f32,
    pub pod_reload_progress: f32,
}

#[derive(Clone, Debug)]
pub struct SampledVehiclePose {
    pub valid: bool,
    pub pos: [f64; 3],
    pub hull_rot: Quat,
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub roll_rad: f32,
    pub turret_yaw_rad: f32,
    pub turret_pitch_rad: f32,
    pub rcws_yaw_rad: f32,
    pub rcws_pitch_rad: f32,
    pub left_track_distance: f32,
    pub right_track_distance: f32,
    pub left_wheel_offsets: [f32; MAX_INLINE_WHEELS],
    pub left_wheel_len: u8,
    pub right_wheel_offsets: [f32; MAX_INLINE_WHEELS],
    pub right_wheel_len: u8,
    pub steer_angle_rad: f32,
    pub deploy_progress: f32,
    pub pod_reload_progress: f32,
}

impl Default for SampledVehiclePose {
    fn default() -> Self {
        Self {
            valid: false,
            pos: [0.0; 3],
            hull_rot: Quat::IDENTITY,
            yaw_rad: 0.0,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            turret_yaw_rad: 0.0,
            turret_pitch_rad: 0.0,
            rcws_yaw_rad: 0.0,
            rcws_pitch_rad: 0.0,
            left_track_distance: 0.0,
            right_track_distance: 0.0,
            left_wheel_offsets: [0.0; MAX_INLINE_WHEELS],
            left_wheel_len: 0,
            right_wheel_offsets: [0.0; MAX_INLINE_WHEELS],
            right_wheel_len: 0,
            steer_angle_rad: 0.0,
            deploy_progress: 0.0,
            pod_reload_progress: 0.0,
        }
    }
}

/// Per-door client-side pendulum physics state for wheeled cab vehicles (`0..75 deg`).
#[derive(Clone, Copy, Debug)]
pub struct CabDoorState {
    pub latched: bool,
    pub angle_deg: f32,
    pub prev_angle_deg: f32,
    pub ang_vel_deg_s: f32,
}

impl Default for CabDoorState {
    fn default() -> Self {
        Self {
            latched: true,
            angle_deg: 0.0,
            prev_angle_deg: 0.0,
            ang_vel_deg_s: 0.0,
        }
    }
}

impl CabDoorState {
    #[must_use]
    pub fn is_open(&self) -> bool {
        !self.latched && self.angle_deg >= 12.0
    }

    #[must_use]
    pub fn smooth_angle_rad(&self, t: f32) -> f32 {
        let deg = self.prev_angle_deg
            + (self.angle_deg - self.prev_angle_deg) * t.clamp(0.0, 1.0);
        deg.clamp(0.0, 75.0).to_radians()
    }
}

/// Maximum persistent bone-attached armor hit decals retained per vehicle (FIFO).
pub const MAX_VEHICLE_HIT_DECALS: usize = 24;

/// Bone-attached armor impact decal stored on a `ClientVehicleRecord`.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientVehicleHitDecal {
    pub parent_bone: String,
    pub local_pos: [f32; 3],
    pub local_normal: [f32; 3],
    pub shell_style: u8,
    pub impact_time_s: f64,
}

#[derive(Clone, Debug)]
pub struct ClientVehicleRecord {
    pub vehicle_id: u32,
    pub spec_id: String,
    pub team_id: u8,
    pub hit_decals: Vec<ClientVehicleHitDecal>,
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
    pub prev_left_track_distance: f32,
    pub right_track_distance: f32,
    pub prev_right_track_distance: f32,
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
    pub prev_deploy_progress: f32,
    pub steer_angle_rad: f32,
    pub prev_steer_angle_rad: f32,
    pub pod_reload_progress: f32,
    pub prev_pod_reload_progress: f32,
    pub destructible_deco_mask: u64,
    pub era_depleted_mask: u32,
    pub headlights_on: bool,
    pub cab_doors_open: bool,
    pub left_door: CabDoorState,
    pub right_door: CabDoorState,
    pub(crate) left_door_closing: bool,
    pub(crate) right_door_closing: bool,
    pub(crate) left_door_open_assist_s: f32,
    pub(crate) right_door_open_assist_s: f32,
    pub(crate) chassis_accel_world: [f32; 3],
    pub(crate) chassis_yaw_rate_rad_s: f32,
    pub(crate) last_state_arrival_ns: i64,
    pub(crate) door_pending_slam_sound: bool,
    pub rocket_tube_mask: u64,
    pub tube_reload_anim: [f32; 64],
    pub active_charge_index: u8,
    pub remaining_salvo_rounds: u8,
    pub last_tick: u32,
    pub state_interp_t: f32,
    pub main_recoil_elapsed_s: f32,
    pub rcws_recoil_elapsed_s: f32,
    pub turret_angular_vel_rad_s: f32,
    pub snapshots: VecDeque<TimedVehicleSnapshot>,
    pub clock_offset_ns: Option<i64>,
    pub last_render_server_ns: Option<i64>,
    pub sampled: SampledVehiclePose,
}

impl Default for ClientVehicleRecord {
    fn default() -> Self {
        Self {
            vehicle_id: 0,
            spec_id: String::new(),
            team_id: 0,
            hit_decals: Vec::new(),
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
            prev_left_track_distance: 0.0,
            right_track_distance: 0.0,
            prev_right_track_distance: 0.0,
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
            prev_deploy_progress: 0.0,
            steer_angle_rad: 0.0,
            prev_steer_angle_rad: 0.0,
            pod_reload_progress: 0.0,
            prev_pod_reload_progress: 0.0,
            destructible_deco_mask: 0,
            era_depleted_mask: 0,
            headlights_on: false,
            cab_doors_open: false,
            left_door: CabDoorState::default(),
            right_door: CabDoorState::default(),
            left_door_closing: false,
            right_door_closing: false,
            left_door_open_assist_s: 0.0,
            right_door_open_assist_s: 0.0,
            chassis_accel_world: [0.0; 3],
            chassis_yaw_rate_rad_s: 0.0,
            last_state_arrival_ns: 0,
            door_pending_slam_sound: false,
            rocket_tube_mask: 0,
            tube_reload_anim: [1.0; 64],
            active_charge_index: 0,
            remaining_salvo_rounds: 0,
            last_tick: 0,
            state_interp_t: 1.0,
            main_recoil_elapsed_s: 10.0,
            rcws_recoil_elapsed_s: 10.0,
            turret_angular_vel_rad_s: 0.0,
            snapshots: VecDeque::with_capacity(SNAPSHOT_RING_CAP),
            clock_offset_ns: None,
            last_render_server_ns: None,
            sampled: SampledVehiclePose::default(),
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
            team_id: msg.team_id,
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
    /// Appends a bone-attached armor hit decal, maintaining a FIFO cap of `MAX_VEHICLE_HIT_DECALS` (`24`).
    pub fn push_hit_decal(&mut self, decal: ClientVehicleHitDecal) {
        if !decal.local_pos.iter().all(|v| v.is_finite())
            || !decal.local_normal.iter().all(|v| v.is_finite())
            || !decal.impact_time_s.is_finite()
        {
            return;
        }
        if self.hit_decals.len() >= MAX_VEHICLE_HIT_DECALS {
            let overflow = self.hit_decals.len() + 1 - MAX_VEHICLE_HIT_DECALS;
            self.hit_decals.drain(..overflow);
        }
        self.hit_decals.push(decal);
    }

    pub fn apply_state(&mut self, msg: &VehicleStateMsg) {
        self.apply_state_at(msg, monotonic_now_ns());
    }

    pub fn apply_state_at(&mut self, msg: &VehicleStateMsg, now_ns: i64) {
        let server_time_ns = i64::from(msg.tick).saturating_mul(SERVER_TICK_NS);
        // Drop strictly older out-of-order snapshots (unless a large tick reset occurred).
        if let Some(back) = self.snapshots.back()
            && server_time_ns < back.server_time_ns
            && (back.server_time_ns - server_time_ns) < CLOCK_RESET_THRESHOLD_NS
        {
            return;
        }
        let prev_tyaw = self.turret_yaw_rad;
        let prev_tpitch = self.turret_pitch_rad;
        let old_pos = self.pos;
        let old_vel = self.vel;
        let old_yaw = self.yaw_rad;
        let old_tick = self.last_tick;
        let old_arrival_ns = self.last_state_arrival_ns;
        self.prev_pos = self.pos;
        self.prev_yaw_rad = self.yaw_rad;
        self.prev_pitch_rad = self.pitch_rad;
        self.prev_roll_rad = self.roll_rad;
        self.prev_turret_yaw_rad = self.turret_yaw_rad;
        self.prev_turret_pitch_rad = self.turret_pitch_rad;
        self.prev_rcws_yaw_rad = self.rcws_yaw_rad;
        self.prev_rcws_pitch_rad = self.rcws_pitch_rad;
        self.prev_left_track_distance = self.left_track_distance;
        self.prev_right_track_distance = self.right_track_distance;
        self.prev_deploy_progress = self.deploy_progress;
        self.prev_steer_angle_rad = self.steer_angle_rad;
        self.prev_pod_reload_progress = self.pod_reload_progress;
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
        let dp = shortest_angle_diff(prev_tpitch, self.turret_pitch_rad);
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
        self.era_depleted_mask = msg.era_depleted_mask;
        self.headlights_on = (msg.flags & FLAG_HEADLIGHTS) != 0;
        self.active_charge_index = msg.active_charge_index;
        self.remaining_salvo_rounds = msg.remaining_salvo_rounds;
        let newly_loaded = msg.rocket_tube_mask & !self.rocket_tube_mask;
        if newly_loaded != 0 {
            for (i, anim) in self.tube_reload_anim.iter_mut().enumerate() {
                if (newly_loaded & (1_u64 << i)) != 0 {
                    *anim = 0.0;
                }
            }
        }
        self.rocket_tube_mask = msg.rocket_tube_mask;
        // Track world-space chassis acceleration & yaw rate for cab door pendulum physics.
        let dt_state_s = if old_tick > 0 && msg.tick > old_tick {
            (msg.tick - old_tick) as f32 * 0.05
        } else if old_arrival_ns > 0 && now_ns > old_arrival_ns {
            (now_ns - old_arrival_ns) as f32 * 1e-9
        } else {
            0.0
        };
        let jump_sq = (self.pos[0] - old_pos[0]).powi(2)
            + (self.pos[1] - old_pos[1]).powi(2)
            + (self.pos[2] - old_pos[2]).powi(2);
        if !dt_state_s.is_finite()
            || dt_state_s < 0.015
            || dt_state_s > 0.5
            || !jump_sq.is_finite()
            || jump_sq > 36.0
        {
            self.chassis_accel_world = [0.0; 3];
            self.chassis_yaw_rate_rad_s = 0.0;
        } else {
            self.chassis_accel_world = [
                ((self.vel[0] - old_vel[0]) / dt_state_s).clamp(-25.0, 25.0),
                ((self.vel[1] - old_vel[1]) / dt_state_s).clamp(-25.0, 25.0),
                ((self.vel[2] - old_vel[2]) / dt_state_s).clamp(-25.0, 25.0),
            ];
            self.chassis_yaw_rate_rad_s =
                (shortest_angle_diff(old_yaw, self.yaw_rad) / dt_state_s).clamp(-6.0, 6.0);
        }
        self.last_state_arrival_ns = now_ns;
        self.last_tick = msg.tick;
        self.state_interp_t = 0.0;

        let offset = match self.clock_offset_ns {
            None => {
                let init = now_ns.saturating_sub(server_time_ns);
                self.clock_offset_ns = Some(init);
                init
            }
            Some(offset) => {
                let est_local_ns = server_time_ns.saturating_add(offset);
                let err = now_ns.saturating_sub(est_local_ns);
                if err.abs() > CLOCK_RESET_THRESHOLD_NS {
                    let reset = now_ns.saturating_sub(server_time_ns);
                    self.clock_offset_ns = Some(reset);
                    // Keep the newest snapshot re-anchored instead of emptying the ring
                    // so brief packet hiccups never blank or micro-freeze vehicle interpolation.
                    if let Some(mut last) = self.snapshots.pop_back() {
                        last.timeline_ns = last.server_time_ns.saturating_add(reset);
                        self.snapshots.clear();
                        self.snapshots.push_back(last);
                    }
                    self.last_render_server_ns = None;
                    reset
                } else {
                    let drift = (err as f64 * CLOCK_DRIFT_GAIN).round() as i64;
                    let next = offset.saturating_add(drift);
                    self.clock_offset_ns = Some(next);
                    next
                }
            }
        };
        let mut timeline_ns = server_time_ns.saturating_add(offset);
        if let Some(back) = self.snapshots.back() {
            if back.server_time_ns == server_time_ns {
                timeline_ns = timeline_ns.max(back.timeline_ns);
            } else {
                timeline_ns = timeline_ns.max(back.timeline_ns.saturating_add(1_000_000));
            }
        }

        let hull_rot = Quat::from_euler(
            glam::EulerRot::YXZ,
            self.yaw_rad,
            self.pitch_rad,
            self.roll_rad,
        )
        .normalize();
        let (left_wheel_offsets, left_wheel_len) = pack_inline_wheels(&self.left_wheel_offsets);
        let (right_wheel_offsets, right_wheel_len) = pack_inline_wheels(&self.right_wheel_offsets);
        let snap = TimedVehicleSnapshot {
            server_time_ns,
            timeline_ns,
            pos: self.pos,
            vel: self.vel,
            hull_rot,
            yaw_rad: self.yaw_rad,
            pitch_rad: self.pitch_rad,
            roll_rad: self.roll_rad,
            turret_yaw_rad: self.turret_yaw_rad,
            turret_pitch_rad: self.turret_pitch_rad,
            rcws_yaw_rad: self.rcws_yaw_rad,
            rcws_pitch_rad: self.rcws_pitch_rad,
            left_track_distance: self.left_track_distance,
            right_track_distance: self.right_track_distance,
            left_wheel_offsets,
            left_wheel_len,
            right_wheel_offsets,
            right_wheel_len,
            steer_angle_rad: self.steer_angle_rad,
            deploy_progress: self.deploy_progress,
            pod_reload_progress: self.pod_reload_progress,
        };
        if let Some(back) = self.snapshots.back_mut()
            && back.server_time_ns == server_time_ns
        {
            *back = snap;
        } else {
            self.snapshots.push_back(snap);
            while self.snapshots.len() > SNAPSHOT_RING_CAP {
                self.snapshots.pop_front();
            }
        }
    }

    /// Samples this vehicle's snapshot ring at a single per-frame monotonic local-clock render
    /// timestamp against frozen snapshot `timeline_ns`, matching Java `VehicleClientEntity` so
    /// packet jitter never freezes frames or snaps backward from extrapolation overshoot.
    pub fn sample_at(&mut self, now_ns: i64) {
        if self.snapshots.is_empty() {
            self.sampled.valid = false;
            return;
        }
        let render_ns = now_ns.saturating_sub(JITTER_BUFFER_NS);
        self.last_render_server_ns = Some(render_ns);

        let first = &self.snapshots[0];
        let last = &self.snapshots[self.snapshots.len() - 1];

        if render_ns <= first.timeline_ns || self.snapshots.len() == 1 {
            self.sampled = Self::sampled_from_snapshot(first, None, 0.0);
            return;
        }
        if render_ns >= last.timeline_ns {
            // Short bounded extrapolation (<= 35 ms) bridges normal arrival jitter smoothly so
            // driving tanks never freeze for 1-3 frames and ghost/smear against the camera.
            let prev = (self.snapshots.len() >= 2).then(|| &self.snapshots[self.snapshots.len() - 2]);
            let extra_s =
                (render_ns - last.timeline_ns).clamp(0, MAX_EXTRAPOLATION_NS) as f64 * 1e-9;
            self.sampled = Self::sampled_from_snapshot(last, prev, extra_s);
            return;
        }

        // Find bracketing snapshots [a, b] where a.timeline_ns <= render_ns <= b.timeline_ns.
        let mut idx = 0usize;
        while idx + 2 < self.snapshots.len()
            && self.snapshots[idx + 1].timeline_ns <= render_ns
        {
            idx += 1;
        }
        let a = &self.snapshots[idx];
        let b = &self.snapshots[idx + 1];
        let span = (b.timeline_ns - a.timeline_ns).max(1) as f64;
        let alpha_f64 = ((render_ns - a.timeline_ns) as f64 / span).clamp(0.0, 1.0);
        let alpha = alpha_f64 as f32;

        let pos = [
            a.pos[0] + (b.pos[0] - a.pos[0]) * alpha_f64,
            a.pos[1] + (b.pos[1] - a.pos[1]) * alpha_f64,
            a.pos[2] + (b.pos[2] - a.pos[2]) * alpha_f64,
        ];
        let b_rot = if a.hull_rot.dot(b.hull_rot) < 0.0 {
            -b.hull_rot
        } else {
            b.hull_rot
        };
        let hull_rot = a.hull_rot.slerp(b_rot, alpha).normalize();
        let lerp_inline = |sa: &[f32; MAX_INLINE_WHEELS],
                           la: u8,
                           sb: &[f32; MAX_INLINE_WHEELS],
                           lb: u8|
         -> ([f32; MAX_INLINE_WHEELS], u8) {
            let n = usize::from(la.max(lb)).min(MAX_INLINE_WHEELS);
            let mut out = [0.0_f32; MAX_INLINE_WHEELS];
            for i in 0..n {
                let va = if i < usize::from(la) { sa[i] } else { 0.0 };
                let vb = if i < usize::from(lb) { sb[i] } else { va };
                out[i] = va + (vb - va) * alpha;
            }
            (out, n as u8)
        };
        let (left_wheel_offsets, left_wheel_len) = lerp_inline(
            &a.left_wheel_offsets,
            a.left_wheel_len,
            &b.left_wheel_offsets,
            b.left_wheel_len,
        );
        let (right_wheel_offsets, right_wheel_len) = lerp_inline(
            &a.right_wheel_offsets,
            a.right_wheel_len,
            &b.right_wheel_offsets,
            b.right_wheel_len,
        );

        self.sampled = SampledVehiclePose {
            valid: true,
            pos,
            hull_rot,
            yaw_rad: lerp_angle(a.yaw_rad, b.yaw_rad, alpha),
            pitch_rad: lerp_angle(a.pitch_rad, b.pitch_rad, alpha),
            roll_rad: lerp_angle(a.roll_rad, b.roll_rad, alpha),
            turret_yaw_rad: lerp_angle(a.turret_yaw_rad, b.turret_yaw_rad, alpha),
            turret_pitch_rad: lerp_angle(a.turret_pitch_rad, b.turret_pitch_rad, alpha),
            rcws_yaw_rad: lerp_angle(a.rcws_yaw_rad, b.rcws_yaw_rad, alpha),
            rcws_pitch_rad: lerp_angle(a.rcws_pitch_rad, b.rcws_pitch_rad, alpha),
            left_track_distance: a.left_track_distance
                + (b.left_track_distance - a.left_track_distance) * alpha,
            right_track_distance: a.right_track_distance
                + (b.right_track_distance - a.right_track_distance) * alpha,
            left_wheel_offsets,
            left_wheel_len,
            right_wheel_offsets,
            right_wheel_len,
            steer_angle_rad: a.steer_angle_rad + (b.steer_angle_rad - a.steer_angle_rad) * alpha,
            deploy_progress: a.deploy_progress + (b.deploy_progress - a.deploy_progress) * alpha,
            pod_reload_progress: a.pod_reload_progress
                + (b.pod_reload_progress - a.pod_reload_progress) * alpha,
        };
    }

    fn sampled_from_snapshot(
        snap: &TimedVehicleSnapshot,
        prev: Option<&TimedVehicleSnapshot>,
        extra_s: f64,
    ) -> SampledVehiclePose {
        let speed_sq =
            snap.vel[0] * snap.vel[0] + snap.vel[1] * snap.vel[1] + snap.vel[2] * snap.vel[2];
        let pos = if extra_s > 0.0 && speed_sq < 3600.0 {
            [
                snap.pos[0] + f64::from(snap.vel[0]) * extra_s,
                snap.pos[1] + f64::from(snap.vel[1]) * extra_s,
                snap.pos[2] + f64::from(snap.vel[2]) * extra_s,
            ]
        } else {
            snap.pos
        };
        let mut yaw_rad = snap.yaw_rad;
        let mut pitch_rad = snap.pitch_rad;
        let mut roll_rad = snap.roll_rad;
        let mut hull_rot = snap.hull_rot;
        let mut turret_yaw_rad = snap.turret_yaw_rad;
        let mut turret_pitch_rad = snap.turret_pitch_rad;
        let mut left_track_distance = snap.left_track_distance;
        let mut right_track_distance = snap.right_track_distance;
        let mut steer_angle_rad = snap.steer_angle_rad;
        if extra_s > 0.0
            && let Some(p) = prev
        {
            let span_s = (snap.server_time_ns - p.server_time_ns) as f64 * 1e-9;
            if span_s > 0.01 && span_s <= 0.25 {
                let ratio = (extra_s / span_s).clamp(0.0, 1.0) as f32;
                yaw_rad = snap.yaw_rad + shortest_angle_diff(p.yaw_rad, snap.yaw_rad) * ratio;
                pitch_rad =
                    snap.pitch_rad + shortest_angle_diff(p.pitch_rad, snap.pitch_rad) * ratio;
                roll_rad = snap.roll_rad + shortest_angle_diff(p.roll_rad, snap.roll_rad) * ratio;
                hull_rot =
                    Quat::from_euler(glam::EulerRot::YXZ, yaw_rad, pitch_rad, roll_rad).normalize();
                turret_yaw_rad = snap.turret_yaw_rad
                    + shortest_angle_diff(p.turret_yaw_rad, snap.turret_yaw_rad) * ratio;
                turret_pitch_rad = snap.turret_pitch_rad
                    + shortest_angle_diff(p.turret_pitch_rad, snap.turret_pitch_rad) * ratio;
                let dl = snap.left_track_distance - p.left_track_distance;
                let dr = snap.right_track_distance - p.right_track_distance;
                if dl.abs() < 120.0 {
                    left_track_distance += dl * ratio;
                }
                if dr.abs() < 120.0 {
                    right_track_distance += dr * ratio;
                }
                steer_angle_rad =
                    (snap.steer_angle_rad + (snap.steer_angle_rad - p.steer_angle_rad) * ratio)
                        .clamp(-1.2, 1.2);
            }
        }
        SampledVehiclePose {
            valid: true,
            pos,
            hull_rot,
            yaw_rad,
            pitch_rad,
            roll_rad,
            turret_yaw_rad,
            turret_pitch_rad,
            rcws_yaw_rad: snap.rcws_yaw_rad,
            rcws_pitch_rad: snap.rcws_pitch_rad,
            left_track_distance,
            right_track_distance,
            left_wheel_offsets: snap.left_wheel_offsets,
            left_wheel_len: snap.left_wheel_len,
            right_wheel_offsets: snap.right_wheel_offsets,
            right_wheel_len: snap.right_wheel_len,
            steer_angle_rad,
            deploy_progress: snap.deploy_progress,
            pod_reload_progress: snap.pod_reload_progress,
        }
    }

    pub fn advance_timers(&mut self, dt_s: f32) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        // Server ticks at 20 Hz (0.05s); advance fallback interpolation fraction toward 1.0.
        self.state_interp_t = (self.state_interp_t + dt_s * 20.0).min(1.0);
        self.main_recoil_elapsed_s = (self.main_recoil_elapsed_s + dt_s).min(10.0);
        self.rcws_recoil_elapsed_s = (self.rcws_recoil_elapsed_s + dt_s).min(10.0);
        let tube_anim_step = dt_s / 0.25;
        for anim in &mut self.tube_reload_anim {
            if *anim < 1.0 {
                *anim = (*anim + tube_anim_step).clamp(0.0, 1.0);
            }
        }
        self.cab_doors_open = self.left_door.is_open() || self.right_door.is_open();
        if self.state_interp_t >= 1.0 {
            self.turret_angular_vel_rad_s *= (-6.0 * dt_s).exp();
            if self.turret_angular_vel_rad_s < 1e-3 {
                self.turret_angular_vel_rad_s = 0.0;
            }
        }
    }

    pub fn smooth_pos(&self) -> [f64; 3] {
        if self.sampled.valid {
            return self.sampled.pos;
        }
        let t = f64::from(self.state_interp_t.clamp(0.0, 1.0));
        [
            self.prev_pos[0] + (self.pos[0] - self.prev_pos[0]) * t,
            self.prev_pos[1] + (self.pos[1] - self.prev_pos[1]) * t,
            self.prev_pos[2] + (self.pos[2] - self.prev_pos[2]) * t,
        ]
    }

    pub fn smooth_hull_quat(&self) -> Quat {
        if self.sampled.valid {
            return self.sampled.hull_rot;
        }
        Quat::from_euler(
            glam::EulerRot::YXZ,
            self.smooth_yaw_rad(),
            self.smooth_pitch_rad(),
            self.smooth_roll_rad(),
        )
        .normalize()
    }

    pub fn smooth_yaw_rad(&self) -> f32 {
        if self.sampled.valid {
            return self.sampled.yaw_rad;
        }
        lerp_angle(self.prev_yaw_rad, self.yaw_rad, self.state_interp_t)
    }

    pub fn smooth_pitch_rad(&self) -> f32 {
        if self.sampled.valid {
            return self.sampled.pitch_rad;
        }
        lerp_angle(self.prev_pitch_rad, self.pitch_rad, self.state_interp_t)
    }

    pub fn smooth_roll_rad(&self) -> f32 {
        if self.sampled.valid {
            return self.sampled.roll_rad;
        }
        lerp_angle(self.prev_roll_rad, self.roll_rad, self.state_interp_t)
    }

    pub fn smooth_turret_yaw_rad(&self) -> f32 {
        if self.sampled.valid {
            return self.sampled.turret_yaw_rad;
        }
        lerp_angle(
            self.prev_turret_yaw_rad,
            self.turret_yaw_rad,
            self.state_interp_t,
        )
    }

    pub fn smooth_turret_pitch_rad(&self) -> f32 {
        if self.sampled.valid {
            return self.sampled.turret_pitch_rad;
        }
        lerp_angle(
            self.prev_turret_pitch_rad,
            self.turret_pitch_rad,
            self.state_interp_t,
        )
    }

    pub fn smooth_rcws_yaw_rad(&self) -> f32 {
        if self.sampled.valid {
            return self.sampled.rcws_yaw_rad;
        }
        lerp_angle(
            self.prev_rcws_yaw_rad,
            self.rcws_yaw_rad,
            self.state_interp_t,
        )
    }

    pub fn smooth_rcws_pitch_rad(&self) -> f32 {
        if self.sampled.valid {
            return self.sampled.rcws_pitch_rad;
        }
        lerp_angle(
            self.prev_rcws_pitch_rad,
            self.rcws_pitch_rad,
            self.state_interp_t,
        )
    }

    pub fn smooth_left_track_distance(&self) -> f32 {
        if self.sampled.valid {
            self.sampled.left_track_distance
        } else {
            let t = self.state_interp_t.clamp(0.0, 1.0);
            self.prev_left_track_distance
                + (self.left_track_distance - self.prev_left_track_distance) * t
        }
    }

    pub fn smooth_right_track_distance(&self) -> f32 {
        if self.sampled.valid {
            self.sampled.right_track_distance
        } else {
            let t = self.state_interp_t.clamp(0.0, 1.0);
            self.prev_right_track_distance
                + (self.right_track_distance - self.prev_right_track_distance) * t
        }
    }

    pub fn smooth_left_wheel_offsets(&self) -> &[f32] {
        if self.sampled.valid {
            &self.sampled.left_wheel_offsets[..usize::from(self.sampled.left_wheel_len)]
        } else {
            &self.left_wheel_offsets
        }
    }

    pub fn smooth_right_wheel_offsets(&self) -> &[f32] {
        if self.sampled.valid {
            &self.sampled.right_wheel_offsets[..usize::from(self.sampled.right_wheel_len)]
        } else {
            &self.right_wheel_offsets
        }
    }

    pub fn smooth_steer_angle_rad(&self) -> f32 {
        if self.sampled.valid {
            self.sampled.steer_angle_rad
        } else {
            let t = self.state_interp_t.clamp(0.0, 1.0);
            self.prev_steer_angle_rad + (self.steer_angle_rad - self.prev_steer_angle_rad) * t
        }
    }

    pub fn smooth_deploy_progress(&self) -> f32 {
        if self.sampled.valid {
            self.sampled.deploy_progress
        } else {
            let t = self.state_interp_t.clamp(0.0, 1.0);
            self.prev_deploy_progress + (self.deploy_progress - self.prev_deploy_progress) * t
        }
    }

    pub fn smooth_pod_reload_progress(&self) -> f32 {
        if self.sampled.valid {
            self.sampled.pod_reload_progress
        } else {
            let t = self.state_interp_t.clamp(0.0, 1.0);
            self.prev_pod_reload_progress
                + (self.pod_reload_progress - self.prev_pod_reload_progress) * t
        }
    }

    pub fn is_module_destroyed(&self, id: &str) -> bool {
        self.module_health
            .iter()
            .any(|m| m.id == id && (m.destroyed || m.hp_ratio <= 0.0))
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

    pub fn is_blowout_venting(&self) -> bool {
        (self.flags & FLAG_BLOWOUT_VENTING) != 0
    }

    pub fn is_repairing(&self) -> bool {
        (self.flags & FLAG_REPAIRING) != 0
    }

    /// Resolves the live rocket tube occupancy bitmask, falling back to the lowest `ammo.min(tube_count)`
    /// bits when `rocket_tube_mask == 0` while total ammo is still non-zero.
    #[must_use]
    pub fn resolve_effective_rocket_tube_mask(&self, tube_count: usize) -> u64 {
        if self.rocket_tube_mask != 0 {
            return self.rocket_tube_mask;
        }
        let total_ammo = usize::from(self.bustle_ammo_count.saturating_add(self.hull_ammo_count))
            .max(self.per_slot_ammo.iter().map(|&n| usize::from(n)).sum::<usize>());
        let count = total_ammo.min(tube_count).min(64);
        if count == 0 {
            0
        } else if count >= 64 {
            u64::MAX
        } else {
            (1_u64 << count) - 1
        }
    }
}

#[derive(Clone, Debug)]
pub struct DetachedTurretRecord {
    pub vehicle_id: u32,
    pub spec_id: String,
    pub destroyed_deco_mask: u64,
    pub state: DetachedTurretState,
}

impl DetachedTurretRecord {
    pub fn from_msg(msg: &TurretDetachMsg, spec_id: String, destroyed_deco_mask: u64) -> Self {
        let pos = finite_pos(msg.pos);
        Self {
            vehicle_id: msg.vehicle_id,
            spec_id,
            destroyed_deco_mask,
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

/// A single server timeline sampled by the local camera, F5 and remote avatars.
#[derive(Clone, Copy, Debug)]
pub struct MedicalPose<'a> {
    pub item_id: &'a str,
    pub zone: sector0_protocol::BodyZone,
    pub target_kind: u8,
    pub target_id: u32,
    pub session_id: u32,
    pub duration_ticks: u16,
    pub steps: u8,
    pub progress_01: f32,
    pub weight_01: f32,
    pub completed: bool,
}

#[derive(Debug)]
pub struct MedicalTimeline {
    sync: sector0_protocol::MedicalHoldSyncMsg,
    contact: aid_pose::Track,
    received_ns: i64,
    // Preserve the last visible phase when the previous pair of ticks
    // arrived early. Pay it back within the next two ticks.
    carried_ticks: f32,
    stopped: Option<MedicalStop>,
}

impl MedicalTimeline {
    pub(crate) fn snapshot(&self) -> &sector0_protocol::MedicalHoldSyncMsg {
        &self.sync
    }
}

/// The owner freezes the action immediately. Give the observer at most
/// 40 ms to catch up while the hands start to relax at 10% speed. After
/// acknowledgement both play the same return curve. Worst case 246 ms.
#[derive(Debug, Clone, Copy)]
struct MedicalStop {
    at: i64,
    progress: Option<f32>,
    settle_ns: i64,
}
impl MedicalStop {
    const SETTLE_NS: i64 = 40_000_000;
    fn age(self, now: i64) -> i64 {
        let age = now.saturating_sub(self.at).max(0);
        age - age.min(self.settle_ns) * 9 / 10
    }
}

/// Maximum queued bullet/projectile smoke-carve ray events before dropping oldest.
pub const MAX_SMOKE_CARVE_RAYS: usize = 128;
/// Maximum queued explosion smoke-carve sphere events before dropping oldest.
pub const MAX_SMOKE_CARVE_SPHERES: usize = 32;
/// Maximum smooth convergence offset applied on authoritative grenade bounce correction (m).
pub const MAX_GRENADE_VISUAL_OFFSET_M: f64 = 0.6;

/// World-space bullet/projectile segment that carves a temporary tunnel through smoke clouds.
#[derive(Debug, Clone, Copy)]
pub struct SmokeCarveRayEvent {
    pub p0: [f32; 3],
    pub p1: [f32; 3],
    pub radius_m: f32,
    pub max_age_s: f32,
    pub flash_strength: f32,
    pub seed: f32,
}

/// World-space detonation sphere that blows out smoke clouds with an inner blast glow.
#[derive(Debug, Clone, Copy)]
pub struct SmokeCarveSphereEvent {
    pub center: [f32; 3],
    pub radius_m: f32,
    pub max_age_s: f32,
    pub flash_glow: f32,
    pub seed: f32,
}

/// Main-world queue bridging gameplay ballistics/explosions into GPU volumetric smoke carving.
#[derive(Resource, Default, Debug)]
pub struct SmokeCarveQueue {
    pub rays: Vec<SmokeCarveRayEvent>,
    pub spheres: Vec<SmokeCarveSphereEvent>,
}

impl SmokeCarveQueue {
    pub fn push_ray(&mut self, ev: SmokeCarveRayEvent) {
        if !ev.p0.iter().all(|v| v.is_finite())
            || !ev.p1.iter().all(|v| v.is_finite())
            || !ev.radius_m.is_finite()
            || ev.radius_m <= 0.0
            || !ev.max_age_s.is_finite()
            || ev.max_age_s <= 0.0
            || !ev.flash_strength.is_finite()
            || !ev.seed.is_finite()
        {
            return;
        }
        let seg_len_sq = (ev.p1[0] - ev.p0[0]).powi(2)
            + (ev.p1[1] - ev.p0[1]).powi(2)
            + (ev.p1[2] - ev.p0[2]).powi(2);
        if seg_len_sq < 1e-4 {
            return;
        }
        if self.rays.len() >= MAX_SMOKE_CARVE_RAYS {
            let overflow = self.rays.len() + 1 - MAX_SMOKE_CARVE_RAYS;
            self.rays.drain(..overflow);
        }
        self.rays.push(ev);
    }

    pub fn push_sphere(&mut self, ev: SmokeCarveSphereEvent) {
        if !ev.center.iter().all(|v| v.is_finite())
            || !ev.radius_m.is_finite()
            || ev.radius_m <= 0.0
            || !ev.max_age_s.is_finite()
            || ev.max_age_s <= 0.0
            || !ev.flash_glow.is_finite()
            || !ev.seed.is_finite()
        {
            return;
        }
        // Merge coincident same-frame detonations (e.g. GrenadeEvent(4) + BlastWaveEvent).
        if let Some(existing) = self.spheres.iter_mut().rev().take(4).find(|s| {
            let dx = s.center[0] - ev.center[0];
            let dy = s.center[1] - ev.center[1];
            let dz = s.center[2] - ev.center[2];
            dx * dx + dy * dy + dz * dz < 0.25 * 0.25
        }) {
            existing.radius_m = existing.radius_m.max(ev.radius_m);
            existing.max_age_s = existing.max_age_s.max(ev.max_age_s);
            existing.flash_glow = existing.flash_glow.max(ev.flash_glow);
            return;
        }
        if self.spheres.len() >= MAX_SMOKE_CARVE_SPHERES {
            let overflow = self.spheres.len() + 1 - MAX_SMOKE_CARVE_SPHERES;
            self.spheres.drain(..overflow);
        }
        self.spheres.push(ev);
    }
}

/// Returns quadratic air-drag coefficient matching server `assets/ordnance/*.ordnance.json`
/// and `grenade_plugin.rs` (`RDG2_SMOKE_SPEC_FALLBACK`).
#[must_use]
pub fn grenade_drag_coeff_for_id(grenade_id: &str) -> f32 {
    let lower = grenade_id.to_ascii_lowercase();
    if lower.contains("rdg2") || lower.contains("smoke") {
        0.0052
    } else if lower.contains("f1") {
        0.0050
    } else if lower.contains("vog") {
        0.0045
    } else if lower.contains("hedp") {
        0.0042
    } else {
        0.0048
    }
}

/// Maximum lifetime for tracked active grenades if a detonation/despawn packet is missed (s).
pub const ACTIVE_GRENADE_TTL_S: f32 = 18.0;
/// Maximum lifetime for falling dropped UAV munitions if a detonation packet is missed (s).
pub const UAV_DROP_TTL_S: f32 = 20.0;
/// Capacity of the recently despawned UAV `(uav_id, spec_id)` ring buffer.
pub const MAX_RECENT_DESPAWNED_UAVS: usize = 32;
const UAV_DROP_GRAVITY_MPS2: f32 = 9.81;

fn uav_drop_orientation_from_vel(
    vel: [f32; 3],
    fallback_yaw: f32,
    fallback_pitch: f32,
) -> (f32, f32) {
    let horiz = vel[0].hypot(vel[2]);
    let yaw = if horiz > 1e-3 {
        (-vel[0]).atan2(-vel[2])
    } else {
        fallback_yaw
    };
    let pitch = if horiz > 1e-3 || vel[1].abs() > 1e-3 {
        vel[1].atan2(horiz)
    } else {
        fallback_pitch
    };
    (yaw, pitch)
}

/// Client-side tracked falling UAV drop munition with ballistic integration and `20 s` TTL.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientUavDropRecord {
    pub drop_id: u32,
    pub source_uav_id: u32,
    pub ordnance_id: String,
    pub event_kind: u8,
    pub pos: [f64; 3],
    pub prev_pos: [f64; 3],
    pub vel: [f32; 3],
    pub remaining_fuze_s: f32,
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub age_s: f32,
}

impl From<&UavDropProjectileMsg> for ClientUavDropRecord {
    fn from(msg: &UavDropProjectileMsg) -> Self {
        let pos = sanitize_dvec3(msg.pos, [0.0; 3]);
        let vel = sanitize_vec3(msg.vel);
        let (yaw_rad, pitch_rad) =
            uav_drop_orientation_from_vel(vel, 0.0, -std::f32::consts::FRAC_PI_2);
        Self {
            drop_id: msg.drop_id,
            source_uav_id: msg.source_uav_id,
            ordnance_id: msg.ordnance_id.clone(),
            event_kind: msg.event_kind,
            pos,
            prev_pos: pos,
            vel,
            remaining_fuze_s: sanitize_f32(msg.remaining_fuze_s, 0.0).max(0.0),
            yaw_rad,
            pitch_rad,
            age_s: 0.0,
        }
    }
}

impl From<UavDropProjectileMsg> for ClientUavDropRecord {
    fn from(msg: UavDropProjectileMsg) -> Self {
        Self::from(&msg)
    }
}

/// Client-side tracked in-flight or resting thrown grenade with continuous swept sub-voxel
/// stepping between authoritative server spawn/bounce events (zero bounce snap or wall teleport).
#[derive(Debug, Clone)]
pub struct ClientActiveGrenade {
    pub msg: GrenadeEventMsg,
    pub updated_ns: i64,
    pub age_s: f32,
    pub pos: [f64; 3],
    pub vel: [f32; 3],
    pub visual_offset: [f64; 3],
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub roll_rad: f32,
    pub roll_axis: [f32; 3],
    pub roll_angle_rad: f32,
    pub drag_coeff: f32,
    pub bounce_count: u8,
    pub in_water: bool,
    pub resting: bool,
}

impl ClientActiveGrenade {
    pub fn from_msg(mut msg: GrenadeEventMsg, now_ns: i64, resting: bool) -> Self {
        let pos = sanitize_dvec3(msg.pos, [0.0; 3]);
        let vel = sanitize_vec3(msg.vel);
        msg.pos = pos;
        msg.vel = vel;
        msg.normal = sanitize_vec3(msg.normal);
        let yaw = if vel[0].abs() + vel[2].abs() > 0.05 {
            vel[0].atan2(vel[2])
        } else {
            0.0
        };
        let drag_coeff = grenade_drag_coeff_for_id(&msg.grenade_id);
        Self {
            pos,
            vel,
            visual_offset: [0.0; 3],
            yaw_rad: yaw,
            pitch_rad: 0.0,
            roll_rad: if resting { std::f32::consts::FRAC_PI_2 } else { 0.0 },
            roll_axis: [1.0, 0.0, 0.0],
            roll_angle_rad: 0.0,
            drag_coeff,
            bounce_count: 0,
            in_water: false,
            msg,
            updated_ns: now_ns,
            age_s: 0.0,
            resting,
        }
    }

    /// Reconciles an authoritative server `BOUNCE` event while absorbing positional correction
    /// into `visual_offset` (clamped `<= 0.6 m`) so the rendered grenade never teleports on impact.
    pub fn apply_bounce(&mut self, mut msg: GrenadeEventMsg, now_ns: i64) {
        let new_pos = sanitize_dvec3(msg.pos, self.pos);
        let new_vel = sanitize_vec3(msg.vel);
        let normal = sanitize_vec3(msg.normal);
        msg.pos = new_pos;
        msg.vel = new_vel;
        msg.normal = normal;

        let old_render_pos =
            DVec3::from_array(self.pos) + DVec3::from_array(self.visual_offset);
        let mut delta = old_render_pos - DVec3::from_array(new_pos);
        let delta_len = delta.length();
        if !delta.is_finite() {
            delta = DVec3::ZERO;
        } else if delta_len > MAX_GRENADE_VISUAL_OFFSET_M {
            delta *= MAX_GRENADE_VISUAL_OFFSET_M / delta_len;
        }

        let v = Vec3::from_array(new_vel);
        let resting = v.length_squared() < 0.01 || (normal[1] > 0.7 && v.y.abs() < 0.08);
        self.drag_coeff = grenade_drag_coeff_for_id(&msg.grenade_id);
        self.msg = msg;
        self.pos = new_pos;
        self.vel = new_vel;
        self.visual_offset = delta.to_array();
        self.updated_ns = now_ns;
        self.resting = resting;
        self.bounce_count = self.bounce_count.saturating_add(1);
        if v.x.abs() + v.z.abs() > 0.2 {
            self.yaw_rad = v.x.atan2(v.z);
        }
    }

    pub fn predicted_pose(&self, _now_ns: i64) -> ([f64; 3], f32, f32, f32) {
        (
            [
                self.pos[0] + self.visual_offset[0],
                self.pos[1] + self.visual_offset[1],
                self.pos[2] + self.visual_offset[2],
            ],
            self.yaw_rad,
            self.pitch_rad,
            self.roll_rad,
        )
    }
}

#[derive(Resource, Default, Debug)]
pub struct Sector0ClientWorldState {
    pub(crate) environment: environment::EnvironmentState,
    pub(crate) trails: trails::TrailState,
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
    /// Peer medical visual animations/dressings (`entity_id -> peer medical visual`).
    pub peer_medical_visuals: HashMap<u32, PeerMedicalVisualSyncMsg>,
    pub medical_timelines: HashMap<u32, MedicalTimeline>,
    pub(crate) motion_poses: HashMap<u32, motion::Track>,
    pub released_medical_request: Option<(u32, u32)>,
    /// Live thrown grenades tracked by `grenade_entity_id`.
    pub active_grenades: HashMap<u32, ClientActiveGrenade>,
    /// Live UAVs (`uav_id -> record`).
    pub uavs: HashMap<u32, ClientUavRecord>,
    /// Recently despawned `(uav_id, spec_id)` ring buffer (capped at `32`) for downstream explosion sizing.
    pub recent_despawned_uavs: VecDeque<(u32, String)>,
    /// Live UAV launchers (`launcher_id -> state`).
    pub uav_launchers: HashMap<u32, UavLauncherStateMsg>,
    /// Active operator FPV/gimbal telemetry (`uav_id == 0` means detached).
    pub fpv_telemetry: Option<FpvLinkTelemetryMsg>,
    /// Active dropped UAV ordnance (`drop_id -> falling record`).
    pub uav_drops: HashMap<u32, ClientUavDropRecord>,
    /// Active burning fuel patches from downed UAVs/vehicles.
    pub fuel_fire_patches: Vec<FuelFirePatchEntry>,
    /// Fiber-optic spool filaments (`uav_id -> nodes`).
    pub fiber_filaments: HashMap<u32, FiberFilamentSyncMsg>,
    /// Peer UAV operator visuals (`entity_id -> visual`).
    pub peer_uav_visuals: HashMap<u32, PeerUavVisualEntry>,
    pub bench_snapshot: Option<sector0_protocol::messages::BenchSnapshotMsg>,
    /// Latest indirect artillery fire solution.
    pub indirect_solution: Option<IndirectSolutionMsg>,
    /// Latest server-authorized tactical map snapshot (strict anti-radar).
    pub tactical_map: Option<TacticalMapSnapshotMsg>,
    /// Decoded satellite surface tiles (`(tile_x, tile_z) -> tile`).
    pub map_tiles: HashMap<(i32, i32), DecodedSatTile>,
    /// Live artillery/cannon projectiles (`projectile_id -> record`).
    pub projectiles: HashMap<u32, ClientProjectileRecord>,
    /// Latest spotter feedback (`X`).
    pub latest_spot_feedback: Option<SpotFeedbackMsg>,
    /// Radio devices & peer TX state.
    pub radio_state: Option<RadioStateSyncMsg>,
    /// Radio/EW RF spectrum snapshot.
    pub radio_spectrum: Option<RadioSpectrumSnapshotMsg>,
    /// Latest radio scanner result.
    pub radio_scan: Option<RadioScanResultMsg>,
    /// UDP voice session grant from server.
    pub radio_udp_session: Option<RadioUdpSessionMsg>,
    /// Active EW jammers (`jammer_id -> entry`).
    pub ew_jammers: HashMap<u32, EwJammerEntry>,
    /// Tactical gear per player (`entity_id -> gear`).
    pub player_gear: HashMap<u32, PlayerGearSyncMsg>,
    /// Local backpack contents (`BackpackContentsSync`).
    pub backpack: Option<BackpackContentsSyncMsg>,
    /// Active magazine packing session (`MagPackSessionSync`).
    pub mag_pack: Option<MagPackSessionSyncMsg>,
    /// Active ragdoll NPCs (`npc_id -> entry`).
    pub ragdoll_npcs: HashMap<u32, RagdollNpcEntry>,
    /// NPC ids are monotonic for one connection. A delayed batch must not
    /// bring back an evicted actor. Reset together with the world.
    pub(crate) removed_npcs: VecDeque<u32>,
    pub(crate) npc_dimension: String,
    /// Count transitions on receipt so multiple snapshots in one frame
    /// cannot carry a previous life's skeleton into a new fall.
    pub(crate) npc_falls: HashMap<u32, u32>,
    /// Latest armor penetration X-Ray hitcam payload with remaining display TTL (s).
    pub latest_xray_hit: Option<(XRayHitMsg, f32)>,
    /// Cached normalized incoming projectile direction in target vehicle hull-local space (`vehicle_id -> dir`).
    pub latest_impact_in_dir_local: HashMap<u32, [f32; 3]>,
    /// Only the target of an outstanding inspection can supply HUD data.
    pub expected_medical_inspect: Option<(u8, u32)>,
    /// Latest medical inspection snapshot (self or ally/NPC).
    pub latest_medical_inspect: Option<MedicalInspectSnapshotMsg>,
    /// Active medical treatment session acknowledgement.
    pub active_medical_session: Option<MedicalSessionAckMsg>,
    pub received_packets_total: u64,
    pub decode_errors_total: u64,
    pub vehicle_states_received: u64,
    pub projectile_spawns_received: u64,
    pub last_message_kind: String,
}

impl Sector0ClientWorldState {
    fn clear_session(&mut self) {
        let mut environment = std::mem::take(&mut self.environment);
        environment.end();
        *self = Self { environment, ..Self::default() };
    }

    pub(crate) fn set_npc_dimension(&mut self, dimension: &str) {
        if self.npc_dimension == dimension {
            return;
        }
        self.npc_dimension = dimension.to_owned();
        self.clear_dimension_world_entities();
    }

    fn clear_dimension_world_entities(&mut self) {
        self.vehicles.clear();
        self.seat_occupancy.clear();
        self.detached_turrets.clear();
        self.latest_hit_feedback = None;
        self.remote_weapon_visuals.clear();
        self.player_stances.clear();
        self.player_medical.clear();
        self.player_medical_detailed.clear();
        self.peer_medical_visuals.clear();
        self.medical_timelines.clear();
        self.motion_poses.clear();
        self.released_medical_request = None;
        self.active_grenades.clear();
        self.uavs.clear();
        self.recent_despawned_uavs.clear();
        self.uav_launchers.clear();
        self.fpv_telemetry = None;
        self.uav_drops.clear();
        self.fuel_fire_patches.clear();
        self.fiber_filaments.clear();
        self.peer_uav_visuals.clear();
        self.bench_snapshot = None;
        self.indirect_solution = None;
        self.tactical_map = None;
        self.map_tiles.clear();
        self.projectiles.clear();
        self.latest_spot_feedback = None;
        self.ew_jammers.clear();
        self.player_gear.clear();
        self.ragdoll_npcs.clear();
        self.removed_npcs.clear();
        self.npc_falls.clear();
        self.latest_xray_hit = None;
        self.latest_impact_in_dir_local.clear();
        self.expect_medical_inspection(None);
        self.active_medical_session = None;
    }

    /// Resolves a recently despawned UAV's `spec_id` (capped ring of `32` entries).
    #[must_use]
    pub fn recent_uav_spec_id(&self, uav_id: u32) -> Option<&str> {
        self.recent_despawned_uavs
            .iter()
            .rev()
            .find(|(id, _)| *id == uav_id)
            .map(|(_, spec)| spec.as_str())
    }

    /// Integrates active dropped UAV munitions under `-9.81 m/s^2` gravity, updates orientation
    /// along velocity, and evicts entries older than `UAV_DROP_TTL_S` (`20 s`).
    pub fn step_uav_drops(&mut self, dt_s: f32) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        self.uav_drops.retain(|_, dr| {
            dr.age_s += dt_s;
            if !dr.age_s.is_finite()
                || dr.age_s >= UAV_DROP_TTL_S
                || !dr.pos.iter().all(|v| v.is_finite())
                || !dr.vel.iter().all(|v| v.is_finite())
            {
                return false;
            }
            dr.prev_pos = dr.pos;
            dr.vel[1] -= UAV_DROP_GRAVITY_MPS2 * dt_s;
            dr.pos[0] += f64::from(dr.vel[0] * dt_s);
            dr.pos[1] += f64::from(dr.vel[1] * dt_s);
            dr.pos[2] += f64::from(dr.vel[2] * dt_s);
            let (yaw, pitch) = uav_drop_orientation_from_vel(dr.vel, dr.yaw_rad, dr.pitch_rad);
            dr.yaw_rad = yaw;
            dr.pitch_rad = pitch;
            dr.pos.iter().all(|v| v.is_finite()) && dr.vel.iter().all(|v| v.is_finite())
        });
    }

    /// Advances `age_s` on active grenades and evicts entries older than `ACTIVE_GRENADE_TTL_S` (`18 s`).
    pub fn advance_grenade_ttls(&mut self, dt_s: f32) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        self.active_grenades.retain(|_, g| {
            g.age_s += dt_s;
            g.age_s.is_finite() && g.age_s < ACTIVE_GRENADE_TTL_S
        });
    }

    pub(crate) fn expect_medical_inspection(&mut self, target: Option<(u8, u32)>) {
        self.expected_medical_inspect = target;
        self.latest_medical_inspect = None;
    }

    pub(crate) fn medical_inspect_for(
        &self,
        target: (u8, u32),
    ) -> Option<&MedicalInspectSnapshotMsg> {
        self.latest_medical_inspect
            .as_ref()
            .filter(|snap| (snap.target_kind, snap.target_id) == target)
    }

    pub fn medical_pose(&self, entity_id: u32) -> Option<MedicalPose<'_>> {
        self.sample_medical_pose(entity_id, monotonic_now_ns())
    }

    pub(crate) fn sample_medical_pose(&self, id: u32, now: i64) -> Option<MedicalPose<'_>> {
        let timeline = self.medical_timelines.get(&id)?;
        let m = &timeline.sync;
        let age = now.saturating_sub(timeline.received_ns).max(0);
        // Only smooth the gap between snapshots. A stalled stream cannot signal completion.
        let ahead = (age as f32 / SERVER_TICK_NS as f32).min(2.);
        let elapsed =
            f32::from(m.elapsed_ticks) + ahead + timeline.carried_ticks * (1. - 0.5 * ahead);
        // The arm and its contact point must use exactly the same presentation tick.
        let elapsed = if m.target_kind == 1 {
            self.contact_at(id, now).map_or(elapsed, |s| s.elapsed)
        } else {
            elapsed
        };
        let (fade_age, progress) = match timeline.stopped {
            Some(stop) => (stop.age(now), stop.progress?),
            None => (
                age - 600_000_000,
                (elapsed / f32::from(m.duration_ticks.max(1))).min(1.),
            ),
        };
        let weight = sector0_medical::body_pose::release_weight(
            fade_age.max(0) as f32 / SERVER_TICK_NS as f32,
        );
        (weight > 0.).then_some(MedicalPose {
            item_id: &m.item_id,
            zone: m.zone,
            target_kind: m.target_kind,
            target_id: m.target_id,
            session_id: m.session_id,
            duration_ticks: m.duration_ticks,
            steps: m.steps,
            progress_01: progress,
            weight_01: weight,
            completed: m.status == 1,
        })
    }

    // Requests are a wrapping sequence per local actor. A later release
    // supersedes all earlier ones, even if neither start has arrived yet.
    fn medical_request_released(&self, id: u32, request: u32) -> bool {
        self.released_medical_request
            .is_some_and(|(actor, last)| actor == id && (request.wrapping_sub(last) as i32) <= 0)
    }

    pub(crate) fn hold_running(&self, id: u32, request: u32) -> Option<bool> {
        if self.medical_request_released(id, request) {
            return Some(false);
        }
        self.medical_timelines
            .get(&id)
            .filter(|t| t.sync.request_id == request)
            .map(|t| t.stopped.is_none())
    }

    pub(crate) fn release_medical_pose(&mut self, id: u32, request: u32, now: i64) {
        if self.medical_request_released(id, request) {
            return;
        }
        self.released_medical_request = Some((id, request));
        let progress = self.sample_medical_pose(id, now).map(|p| p.progress_01);
        if let Some(t) = self.medical_timelines.get_mut(&id)
            && (t.sync.request_id.wrapping_sub(request) as i32) <= 0
            && t.stopped.is_none()
            && let Some(progress) = progress
        {
            t.stopped = Some(MedicalStop {
                at: now,
                progress: Some(progress),
                settle_ns: MedicalStop::SETTLE_NS,
            });
        }
    }

    fn update_medical_hold(&mut self, m: &sector0_protocol::MedicalHoldSyncMsg, now: i64) {
        if m.status != 1 && self.medical_request_released(m.entity_id, m.request_id) {
            if m.status == 2
                && let Some(local) = self.medical_timelines.get_mut(&m.entity_id)
                && local.sync.request_id == m.request_id
                && local.sync.session_id == m.session_id
                && let Some(stop) = local.stopped.as_mut()
            {
                // A duplicate or late acknowledgement must never restart the fade.
                stop.settle_ns = stop.settle_ns.min(now.saturating_sub(stop.at).max(0));
            }
            return;
        }
        if let Some(prev) = self.medical_timelines.get(&m.entity_id) {
            let d = m.session_id.wrapping_sub(prev.sync.session_id) as i32;
            if d < 0
                || (d == 0
                    && (prev.sync.status != 0
                        || (m.status == 0 && m.elapsed_ticks <= prev.sync.elapsed_ticks)))
            {
                return;
            }
        }
        let shown = self
            .sample_medical_pose(m.entity_id, now)
            .filter(|p| p.session_id == m.session_id)
            .map(|p| p.progress_01);
        let duration = f32::from(m.duration_ticks.max(1));
        let elapsed = f32::from(m.elapsed_ticks);
        let carried_ticks = (shown.unwrap_or_default() * duration - elapsed).clamp(0., 2.);
        // Stop on the displayed frame. A cancellation can be the very
        // first packet seen by a late observer. Keep its sequence number
        // to reject stale starts without inventing a visible animation.
        let stopped = (m.status != 0).then_some(MedicalStop {
            at: now,
            progress: if m.status == 1 { Some(1.) } else { shown },
            settle_ns: 0,
        });
        let contact = self
            .medical_timelines
            .get(&m.entity_id)
            .filter(|t| {
                t.sync.session_id == m.session_id
                    && t.sync.target_id == m.target_id
                    && t.sync.target_kind == m.target_kind
                    && t.sync.request_id == m.request_id
            })
            .map(|t| t.contact)
            .unwrap_or_default();
        self.medical_timelines.insert(
            m.entity_id,
            MedicalTimeline {
                sync: m.clone(),
                contact,
                received_ns: now,
                carried_ticks,
                stopped,
            },
        );
    }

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
                self.latest_impact_in_dir_local.remove(id);
            }
            ServerMessage::VehicleState(state) => {
                self.vehicle_states_received = self.vehicle_states_received.saturating_add(1);
                self.last_message_kind.clear();
                self.last_message_kind.push_str("VehicleState");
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
                let (spec_id, deco_mask) = self
                    .vehicles
                    .get(&td.vehicle_id)
                    .map(|v| (v.spec_id.clone(), v.destructible_deco_mask))
                    .unwrap_or_else(|| ("m1a2_sepv3_abrams".to_owned(), 0));
                if let Some(rec) = self.vehicles.get_mut(&td.vehicle_id) {
                    rec.flags |= FLAG_TURRET_DETACHED;
                }
                if let Some(existing) = self.detached_turrets.get_mut(&td.vehicle_id) {
                    existing.destroyed_deco_mask = deco_mask;
                    existing.sync_from_msg(td);
                } else {
                    self.detached_turrets.insert(
                        td.vehicle_id,
                        DetachedTurretRecord::from_msg(td, spec_id, deco_mask),
                    );
                }
            }
            ServerMessage::XRayHit(xray) => {
                self.last_message_kind = format!(
                    "XRayHit(vid={}, {:?})",
                    xray.target_vehicle_id, xray.impact_kind
                );
                self.latest_xray_hit = Some((xray.clone(), 5.5));
            }
            ServerMessage::VehicleHitDecal(hit) => {
                self.last_message_kind = format!("VehicleHitDecal({})", hit.vehicle_id);
                if let Some(rec) = self.vehicles.get_mut(&hit.vehicle_id) {
                    rec.push_hit_decal(ClientVehicleHitDecal {
                        parent_bone: hit.parent_bone.clone(),
                        local_pos: hit.local_pos,
                        local_normal: hit.local_normal,
                        shell_style: hit.shell_style,
                        impact_time_s: monotonic_now_ns() as f64 * 1e-9,
                    });
                }
            }
            ServerMessage::RagdollNpcBatch(batch) => {
                self.last_message_kind.clear();
                self.last_message_kind.push_str("RagdollNpcBatch");
                for npc in &batch.npcs {
                    if self.removed_npcs.contains(&npc.npc_id)
                        || !npc
                            .pos
                            .iter()
                            .all(|v| v.is_finite() && v.abs() < 32_000_000.)
                        || !npc.yaw_rad.is_finite()
                        || !npc.lean_dir_rad.is_finite()
                        || !npc.anim_progress.is_finite()
                        || !npc.vel.iter().chain(&npc.impulse).all(|v| v.is_finite())
                    {
                        continue;
                    }
                    // Ordinary updates within an event share its sequence.
                    if self.ragdoll_npcs.get(&npc.npc_id).is_some_and(|prev| {
                        use sector0_protocol::messages::NpcPosture::*;
                        npc.event_seq.wrapping_sub(prev.event_seq) >= 0x8000
                            || (npc.event_seq == prev.event_seq
                                && matches!(
                                    npc.posture,
                                    KnockedDown
                                        | GettingUp
                                        | DeadIntact
                                        | DeadCrushed
                                        | DeadTornOpen
                                )
                                && npc.posture == prev.posture
                                && npc.anim_progress < prev.anim_progress)
                    }) {
                        continue;
                    }
                    use sector0_protocol::messages::NpcPosture::{Leaning, Standing};
                    let old = self.ragdoll_npcs.insert(npc.npc_id, *npc);
                    if let Some(f) = npc.fall {
                        self.npc_falls.insert(npc.npc_id, u32::from(f.generation));
                    } else if !matches!(npc.posture, Standing | Leaning)
                        && old.is_none_or(|p| matches!(p.posture, Standing | Leaning))
                    {
                        let count = self.npc_falls.entry(npc.npc_id).or_default();
                        *count = count.wrapping_add(1);
                    }
                }
            }
            ServerMessage::RagdollNpcDespawn(npc_id) => {
                self.last_message_kind = format!("RagdollNpcDespawn({npc_id})");
                self.ragdoll_npcs.remove(npc_id);
                self.npc_falls.remove(npc_id);
                if !self.removed_npcs.contains(npc_id) {
                    const MAX_REMOVED_NPCS: usize = 512;
                    if self.removed_npcs.len() >= MAX_REMOVED_NPCS {
                        self.removed_npcs.pop_front();
                    }
                    self.removed_npcs.push_back(*npc_id);
                }
                if self.expected_medical_inspect == Some((2, *npc_id)) {
                    self.expect_medical_inspection(None);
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
                let origin = sanitize_dvec3(proj.origin, [0.0; 3]);
                let caliber_mm = sanitize_f32(proj.caliber_mm, 120.0).max(0.0);
                let drag_coeff = sanitize_f32(proj.drag_coeff, 0.0).clamp(0.0, 0.05);
                let motor_burn_s = sanitize_f32(proj.motor_burn_s, 0.0).clamp(0.0, 30.0);
                let motor_accel_mps2 = sanitize_f32(proj.motor_accel_mps2, 0.0).clamp(0.0, 2000.0);
                let render_scale = if proj.render_scale.is_finite() && proj.render_scale > 0.0 {
                    proj.render_scale.clamp(0.1, 10.0)
                } else {
                    1.0
                };
                let (projectile_model_id, spin_rad_s) = resolve_projectile_model_and_spin(
                    &proj.projectile_model_id,
                    &proj.shell_id,
                    caliber_mm,
                    motor_burn_s,
                    proj.guidance_mode,
                );
                let max_age_s =
                    if motor_burn_s > 0.0 || proj.guidance_mode != 0 || caliber_mm >= 145.0 {
                        45.0
                    } else {
                        6.5
                    };
                self.projectiles.insert(
                    proj.projectile_id,
                    ClientProjectileRecord {
                        projectile_id: proj.projectile_id,
                        owner_vehicle_id: proj.owner_vehicle_id,
                        shell_id: proj.shell_id.clone(),
                        projectile_model_id,
                        render_scale,
                        origin,
                        spin_rad_s,
                        caliber_mm,
                        drag_coeff,
                        motor_burn_s,
                        motor_accel_mps2,
                        guidance_mode: proj.guidance_mode,
                        max_age_s,
                        pos: origin,
                        prev_pos: origin,
                        vel: sanitize_vec3(proj.velocity),
                        flight_phase: 0,
                        crack_played: false,
                        whistle_played: false,
                        flyby_played: false,
                        age_s: 0.0,
                    },
                );
            }
            ServerMessage::ProjectileUpdateBatch(batch) => {
                self.last_message_kind.clear();
                self.last_message_kind.push_str("ProjectileUpdateBatch");
                for u in &batch.updates {
                    if let Some(p) = self.projectiles.get_mut(&u.projectile_id) {
                        let target = sanitize_dvec3(u.pos, p.pos);
                        let dx = target[0] - p.pos[0];
                        let dy = target[1] - p.pos[1];
                        let dz = target[2] - p.pos[2];
                        let err_sq = dx * dx + dy * dy + dz * dz;
                        p.prev_pos = p.pos;
                        // Smoothly pull moderate 5 Hz prediction drift instead of visibly teleporting
                        // artillery/guided shells every 200 ms.
                        if err_sq < 25.0 {
                            let blend = 0.45;
                            p.pos = [
                                p.pos[0] + dx * blend,
                                p.pos[1] + dy * blend,
                                p.pos[2] + dz * blend,
                            ];
                        } else {
                            p.pos = target;
                        }
                        p.vel = sanitize_vec3(u.vel);
                        p.flight_phase = u.flight_phase;
                    }
                }
            }
            ServerMessage::ProjectileImpact(imp) => {
                self.last_message_kind = format!("ProjectileImpact({})", imp.projectile_id);
                if let Some(vid) = imp.hit_vehicle_id
                    && let Some(rec) = self.vehicles.get(&vid)
                {
                    let in_dir_world = Vec3::from_array(sanitize_vec3(imp.in_dir));
                    if in_dir_world.length_squared() > 1e-6 {
                        let hull_quat = Quat::from_euler(
                            glam::EulerRot::YXZ,
                            rec.yaw_rad,
                            rec.pitch_rad,
                            rec.roll_rad,
                        )
                        .normalize();
                        let local_dir = (hull_quat.inverse() * in_dir_world).normalize_or_zero();
                        if local_dir.length_squared() > 1e-6 {
                            self.latest_impact_in_dir_local
                                .insert(vid, local_dir.to_array());
                        }
                    }
                }
                self.projectiles.remove(&imp.projectile_id);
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
            ServerMessage::MedicalInspectSnapshot(snap) => {
                self.last_message_kind = format!("MedicalInspectSnapshot({})", snap.target_id);
                if self.expected_medical_inspect == Some((snap.target_kind, snap.target_id)) {
                    self.latest_medical_inspect = Some(snap.clone());
                }
            }
            ServerMessage::MedicalHoldSync(sync) => {
                self.update_medical_hold(sync, monotonic_now_ns());
            }
            ServerMessage::MedicalSessionAck(ack) => {
                self.last_message_kind = format!(
                    "MedicalSessionAck({}, status={})",
                    ack.session_id, ack.status
                );
                if matches!(ack.status, 0 | 1) {
                    self.active_medical_session = Some(*ack);
                } else if self
                    .active_medical_session
                    .is_some_and(|active| active.session_id == ack.session_id)
                {
                    self.active_medical_session = None;
                }
            }
            ServerMessage::GrenadeEvent(g) => {
                self.last_message_kind = format!(
                    "GrenadeEvent({}, kind={})",
                    g.grenade_entity_id, g.event_kind
                );
                if g.event_kind == 4 || g.event_kind == 5 || g.event_kind == 6 {
                    self.active_grenades.remove(&g.grenade_entity_id);
                } else if (g.event_kind == 2 || g.event_kind == 3) && g.grenade_entity_id != 0 {
                    // Only track real in-world thrown/bouncing grenades (never pin-pull/cook hand events with id==0!).
                    let now = monotonic_now_ns();
                    if let Some(existing) = self.active_grenades.get_mut(&g.grenade_entity_id)
                        && g.event_kind == 3
                    {
                        existing.apply_bounce(g.clone(), now);
                    } else {
                        let v = glam::Vec3::from_array(sanitize_vec3(g.vel));
                        let normal = sanitize_vec3(g.normal);
                        let resting = g.event_kind == 3
                            && (v.length_squared() < 0.01
                                || (normal[1] > 0.7 && v.y.abs() < 0.08));
                        self.active_grenades.insert(
                            g.grenade_entity_id,
                            ClientActiveGrenade::from_msg(g.clone(), now, resting),
                        );
                    }
                }
            }
            ServerMessage::UavLauncherState(ls) => {
                self.last_message_kind = format!("UavLauncherState({})", ls.launcher_id);
                if ls.state == 4 {
                    self.uav_launchers.remove(&ls.launcher_id);
                } else {
                    self.uav_launchers.insert(ls.launcher_id, ls.clone());
                }
            }
            ServerMessage::UavSpawn(spawn) => {
                self.last_message_kind = format!("UavSpawn({}, {})", spawn.uav_id, spawn.spec_id);
                self.uavs.insert(spawn.uav_id, ClientUavRecord::from(spawn));
            }
            ServerMessage::UavStateBatch(batch) => {
                let now_ns = monotonic_now_ns();
                self.last_message_kind.clear();
                self.last_message_kind.push_str("UavStateBatch");
                for entry in &batch.entries {
                    if let Some(uav) = self.uavs.get_mut(&entry.uav_id) {
                        uav.apply_entry_at(entry, batch.server_tick, now_ns);
                    }
                }
            }
            ServerMessage::UavDespawn(d) => {
                self.last_message_kind = format!("UavDespawn({}, reason={})", d.uav_id, d.reason);
                if let Some(removed) = self.uavs.remove(&d.uav_id) {
                    self.recent_despawned_uavs.retain(|(id, _)| *id != d.uav_id);
                    if self.recent_despawned_uavs.len() >= MAX_RECENT_DESPAWNED_UAVS {
                        self.recent_despawned_uavs.pop_front();
                    }
                    self.recent_despawned_uavs
                        .push_back((d.uav_id, removed.spec_id));
                }
                self.fiber_filaments.remove(&d.uav_id);
            }
            ServerMessage::UavDropProjectile(drop) => {
                self.last_message_kind = format!("UavDropProjectile({})", drop.drop_id);
                if drop.event_kind == 0 {
                    self.uav_drops
                        .insert(drop.drop_id, ClientUavDropRecord::from(drop));
                } else {
                    self.uav_drops.remove(&drop.drop_id);
                }
            }
            ServerMessage::FpvLinkTelemetry(tel) => {
                self.last_message_kind = format!("FpvLinkTelemetry({})", tel.uav_id);
                if tel.uav_id == 0 {
                    self.fpv_telemetry = None;
                } else {
                    self.fpv_telemetry = Some(tel.clone());
                }
            }
            ServerMessage::FuelFirePatchSync(sync) => {
                self.last_message_kind = format!("FuelFirePatchSync({})", sync.patches.len());
                self.fuel_fire_patches = sync.patches.clone();
            }
            ServerMessage::FiberFilamentSync(f) => {
                self.last_message_kind = format!("FiberFilamentSync({})", f.uav_id);
                if self.uavs.contains_key(&f.uav_id) {
                    self.fiber_filaments.insert(f.uav_id, f.clone());
                } else {
                    self.fiber_filaments.remove(&f.uav_id);
                }
                self.fiber_filaments
                    .retain(|uid, _| self.uavs.contains_key(uid));
            }
            ServerMessage::BenchSnapshot(s) => self.bench_snapshot = Some(s.clone()),
            ServerMessage::PeerUavVisualSync(sync) => {
                self.last_message_kind.clear();
                self.last_message_kind.push_str("PeerUavVisualSync");
                self.peer_uav_visuals.clear();
                for p in &sync.peers {
                    self.peer_uav_visuals.insert(p.entity_id, p.clone());
                }
            }
            ServerMessage::IndirectSolution(sol) => {
                self.last_message_kind = format!(
                    "IndirectSolution(vid={}, feasible={})",
                    sol.vehicle_id, sol.feasible
                );
                self.indirect_solution = Some(sol.clone());
            }
            ServerMessage::TacticalMapSnapshot(snap) => {
                self.last_message_kind = format!("TacticalMapSnapshot(blips={})", snap.blips.len());
                self.tactical_map = Some(snap.clone());
            }
            ServerMessage::MapTileChunk(chunk) => {
                self.last_message_kind =
                    format!("MapTileChunk({}, {})", chunk.tile_x, chunk.tile_z);
                if let Some(tile) = decode_map_tile_chunk(chunk) {
                    if self.map_tiles.len() >= 128
                        && let Some(evict) = self.map_tiles.keys().next().copied()
                    {
                        self.map_tiles.remove(&evict);
                    }
                    self.map_tiles.insert((tile.tile_x, tile.tile_z), tile);
                }
            }
            ServerMessage::SpotFeedback(fb) => {
                self.last_message_kind = format!("SpotFeedback(hit={})", fb.hit);
                self.latest_spot_feedback = Some(*fb);
            }
            ServerMessage::RadioUdpSession(sess) => {
                self.last_message_kind = format!("RadioUdpSession(port={})", sess.udp_port);
                self.radio_udp_session = Some(*sess);
            }
            ServerMessage::RadioStateSync(rs) => {
                self.last_message_kind = format!("RadioStateSync({}kHz)", rs.handheld_freq_khz);
                self.radio_state = Some(rs.clone());
            }
            ServerMessage::RadioSpectrumSnapshot(spec) => {
                self.last_message_kind =
                    format!("RadioSpectrumSnapshot(peaks={})", spec.peaks.len());
                self.radio_spectrum = Some(spec.clone());
            }
            ServerMessage::RadioScanResult(scan) => {
                self.last_message_kind = format!("RadioScanResult({}kHz)", scan.current_freq_khz);
                self.radio_scan = Some(*scan);
            }
            ServerMessage::EwJammerRadioSync(sync) => {
                self.last_message_kind = format!("EwJammerRadioSync({})", sync.jammers.len());
                self.ew_jammers.clear();
                for j in &sync.jammers {
                    self.ew_jammers.insert(j.jammer_id, j.clone());
                }
            }
            ServerMessage::PlayerGearSync(g) => {
                self.last_message_kind = format!("PlayerGearSync({})", g.entity_id);
                self.player_gear.insert(g.entity_id, g.clone());
            }
            ServerMessage::BackpackContentsSync(bp) => {
                self.last_message_kind =
                    format!("BackpackContentsSync({}, open={})", bp.backpack_id, bp.open);
                self.backpack = Some(bp.clone());
            }
            ServerMessage::MagPackSessionSync(mp) => {
                self.last_message_kind = format!("MagPackSessionSync(active={})", mp.active);
                if mp.active {
                    self.mag_pack = Some(mp.clone());
                } else {
                    self.mag_pack = None;
                }
            }
            ServerMessage::CorpseRagdoll(c) => {
                self.last_message_kind = format!("CorpseRagdoll({})", c.entity_id);
            }
            ServerMessage::PeerMedicalVisualSync(pm) => {
                self.last_message_kind = format!("PeerMedicalVisualSync({})", pm.entity_id);
                self.peer_medical_visuals.insert(pm.entity_id, pm.clone());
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

mod aid_pose;
pub(crate) mod environment;
pub(crate) mod motion;
pub(crate) mod trails;

pub struct Sector0ProtocolPlugin;

impl Plugin for Sector0ProtocolPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Sector0ClientWorldState>()
            .init_resource::<SmokeCarveQueue>()
            .add_message::<Sector0ServerEvent>()
            .add_observer(on_clientbound_custom_payload)
            .add_observer(on_clientbound_login_reset_world)
            .add_systems(
                PostUpdate,
                (
                    aid_pose::subscribe,
                    environment::subscribe,
                    motion::subscribe,
                ),
            )
            .add_observer(on_respawn_npc_dimension)
            .add_observer(on_clientbound_remove_entities_prune)
            .add_systems(Update, reset_world_on_connection_ended);
    }
}

fn on_clientbound_login_reset_world(
    event: On<Received<ClientboundLogin>>,
    mut commands: Commands,
    mut world_state: ResMut<Sector0ClientWorldState>,
    mut smoke_carve: Option<ResMut<SmokeCarveQueue>>,
) {
    world_state.clear_session();
    if let Some(q) = smoke_carve.as_deref_mut() {
        q.rays.clear();
        q.spheres.clear();
    }
    if let Some(pkt) = event.packet() {
        world_state.npc_dimension = pkt.player_spawn_info.dimension.as_str().to_owned();
        let generation = world_state.environment.begin();
        commands.entity(event.entity).insert((
            aid_pose::Subscribe,
            motion::Subscribe,
            environment::Subscribe(generation),
        ));
    }
}

fn on_respawn_npc_dimension(
    event: On<Received<ClientboundRespawn>>,
    mut commands: Commands,
    mut world_state: ResMut<Sector0ClientWorldState>,
    mut smoke_carve: Option<ResMut<SmokeCarveQueue>>,
) {
    if let Some(pkt) = event.packet() {
        let next_dim = pkt.player_spawn_info.dimension.as_str();
        let changed = world_state.npc_dimension != next_dim;
        world_state.set_npc_dimension(next_dim);
        world_state.motion_poses.clear();
        world_state.trails = trails::TrailState::default();
        if changed && let Some(q) = smoke_carve.as_deref_mut() {
            q.rays.clear();
            q.spheres.clear();
        }
        let generation = world_state.environment.begin();
        commands.entity(event.entity).insert((
            aid_pose::Subscribe,
            motion::Subscribe,
            environment::Subscribe(generation),
        ));
    }
}

fn reset_world_on_connection_ended(
    mut ended: MessageReader<ConnectionEnded>,
    mut world_state: ResMut<Sector0ClientWorldState>,
    mut smoke_carve: Option<ResMut<SmokeCarveQueue>>,
) {
    if ended.read().next().is_some() {
        world_state.clear_session();
        if let Some(q) = smoke_carve.as_deref_mut() {
            q.rays.clear();
            q.spheres.clear();
        }
    }
}

fn on_clientbound_remove_entities_prune(
    event: On<Received<ClientboundRemoveEntities>>,
    mut world_state: ResMut<Sector0ClientWorldState>,
) {
    let Some(pkt) = event.packet() else {
        return;
    };
    for raw_id in &pkt.entity_ids {
        if let Ok(eid) = u32::try_from(raw_id.0) {
            world_state.remote_weapon_visuals.remove(&eid);
            world_state.player_stances.remove(&eid);
            world_state.player_gear.remove(&eid);
            world_state.player_medical.remove(&eid);
            world_state.peer_medical_visuals.remove(&eid);
            world_state.medical_timelines.remove(&eid);
            world_state.motion_poses.remove(&eid);
            if world_state.expected_medical_inspect == Some((1, eid)) {
                world_state.expect_medical_inspection(None);
            }
            world_state.player_medical_detailed.remove(&eid);
        }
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
    if raw.channel == trails::CHANNEL {
        let (generation, _) = state.environment.stamp();
        match sector0_protocol::codec::trails::decode(raw.data.0.0) {
            Ok(frame) => { state.trails.apply(generation, frame); }
            Err(_) => state.decode_errors_total = state.decode_errors_total.saturating_add(1),
        }
        return;
    }
    if raw.channel == environment::CHANNEL {
        match sector0_protocol::codec::environment::decode(raw.data.0.0) {
            Ok(snapshot) => { state.environment.accept(snapshot); }
            Err(_) => state.decode_errors_total = state.decode_errors_total.saturating_add(1),
        }
        return;
    }
    if raw.channel == motion::CHANNEL {
        if let Some(frame) = sector0_protocol::motion::Motion::decode(raw.data.0.0) {
            state.receive_motion(frame, monotonic_now_ns());
        } else {
            state.decode_errors_total = state.decode_errors_total.saturating_add(1);
        }
        return;
    }
    if raw.channel == aid_pose::CHANNEL {
        if let Some(frame) = sector0_protocol::aid_pose::AidPose::decode(raw.data.0.0) {
            state.receive_aid(frame, monotonic_now_ns());
        } else {
            state.decode_errors_total = state.decode_errors_total.saturating_add(1);
        }
        return;
    }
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
    fn cancellation_uses_relay_time_without_restarting_or_advancing_either_pose() {
        let mut sync = sector0_protocol::MedicalHoldSyncMsg {
            entity_id: 21,
            session_id: 42,
            request_id: 6,
            status: 0,
            target_kind: 0,
            target_id: 21,
            zone: sector0_protocol::BodyZone::RightLeg,
            elapsed_ticks: 30,
            duration_ticks: 60,
            steps: 4,
            item_id: "aseptic_bandage".into(),
        };
        let mut owner = Sector0ClientWorldState::default();
        let mut peer = Sector0ClientWorldState::default();
        for w in [&mut owner, &mut peer] {
            w.update_medical_hold(&sync, 0);
        }
        owner.release_medical_pose(21, 6, 12_000_000);
        let frozen = owner
            .sample_medical_pose(21, 12_000_000)
            .unwrap()
            .progress_01;
        assert_eq!(owner.hold_running(21, 6), Some(false));
        let witnessed = peer
            .sample_medical_pose(21, 47_000_000)
            .unwrap()
            .progress_01;
        sync.status = 2;
        sync.elapsed_ticks = 32;
        for w in [&mut owner, &mut peer] {
            w.update_medical_hold(&sync, 47_000_000);
            w.update_medical_hold(&sync, 94_000_000);
        }
        for ms in [50, 70, 100, 150, 200, 248] {
            let a = owner.sample_medical_pose(21, ms * 1_000_000).unwrap();
            let b = peer.sample_medical_pose(21, ms * 1_000_000).unwrap();
            assert!(
                (a.weight_01 - b.weight_01).abs() < 0.025,
                "{ms} {} {}",
                a.weight_01,
                b.weight_01
            );
            assert_eq!(a.progress_01, frozen);
            assert_eq!(b.progress_01, witnessed);
        }
        assert!(owner.sample_medical_pose(21, 262_000_000).is_none());
        assert!(peer.sample_medical_pose(21, 262_000_000).is_none());
    }

    #[test]
    fn cancellation_late_relay_does_not_resurrect_a_finished_pose() {
        let mut sync = sector0_protocol::MedicalHoldSyncMsg {
            entity_id: 21,
            session_id: 42,
            request_id: 6,
            status: 0,
            target_kind: 0,
            target_id: 21,
            zone: sector0_protocol::BodyZone::RightLeg,
            elapsed_ticks: 30,
            duration_ticks: 60,
            steps: 4,
            item_id: "aseptic_bandage".into(),
        };
        let mut owner = Sector0ClientWorldState::default();
        owner.update_medical_hold(&sync, 0);
        owner.release_medical_pose(21, 6, 0);
        let before = owner
            .sample_medical_pose(21, 177_000_000)
            .unwrap()
            .weight_01;
        sync.status = 2;
        owner.update_medical_hold(&sync, 178_000_000);
        assert!(
            owner
                .sample_medical_pose(21, 180_000_000)
                .unwrap()
                .weight_01
                < before
        );
        assert!(owner.sample_medical_pose(21, 250_000_000).is_none());
        let mut late = Sector0ClientWorldState::default();
        late.update_medical_hold(&sync, 0);
        assert!(late.sample_medical_pose(21, 1).is_none());
        sync.status = 0;
        late.update_medical_hold(&sync, 4);
        assert!(late.sample_medical_pose(21, 10).is_none());
    }

    #[test]
    fn medical_observer_never_rewinds_on_an_uneven_tick_or_cancellation() {
        let mut world = Sector0ClientWorldState::default();
        let mut sync = sector0_protocol::MedicalHoldSyncMsg {
            entity_id: 17,
            session_id: 3,
            request_id: 4,
            status: 0,
            target_kind: 0,
            target_id: 17,
            zone: sector0_protocol::BodyZone::LeftArm,
            elapsed_ticks: 0,
            duration_ticks: 60,
            steps: 2,
            item_id: "aseptic_bandage".into(),
        };
        world.update_medical_hold(&sync, 0);
        let sample = |w: &Sector0ClientWorldState, ms| {
            w.sample_medical_pose(17, ms * 1_000_000_i64)
                .unwrap()
                .progress_01
        };
        let before = sample(&world, 90_i64);
        sync.elapsed_ticks = 1;
        world.update_medical_hold(&sync, 90_000_000);
        assert!(sample(&world, 90_i64) >= before);
        assert!(sample(&world, 150_i64) - before > 0.001);
        assert!(sample(&world, 229_i64) <= 3. / 60.);
        sync.elapsed_ticks = 2;
        sync.status = 2;
        let before_end = sample(&world, 230_i64);
        world.update_medical_hold(&sync, 230_000_000);
        assert_eq!(sample(&world, 240_i64), before_end);
        assert_eq!(sample(&world, 396_i64), before_end);
        assert!(world.sample_medical_pose(17, 440_000_000).is_none());
        sync.session_id = 4;
        sync.request_id = 5;
        sync.status = 0;
        sync.elapsed_ticks = 0;
        world.update_medical_hold(&sync, 441_000_000);
        assert_eq!(sample(&world, 441_i64), 0.);
    }

    #[test]
    fn medical_hold_mid_session_sync_stale_packets_and_release() {
        let mut world = Sector0ClientWorldState::default();
        let mut sync = sector0_protocol::MedicalHoldSyncMsg {
            entity_id: 32,
            session_id: 2,
            request_id: 6,
            status: 0,
            target_kind: 1,
            target_id: 9,
            zone: sector0_protocol::BodyZone::RightLeg,
            elapsed_ticks: 40,
            duration_ticks: 80,
            steps: 6,
            item_id: "aseptic_bandage".into(),
        };
        world.update_medical_hold(&sync, 0);
        assert_eq!(world.hold_running(32, 6), Some(true));
        assert_eq!(world.hold_running(32, 7), None);
        let sample = world.sample_medical_pose(32, 50_000_000).unwrap();
        assert_eq!(sample.zone, sector0_protocol::BodyZone::RightLeg);
        assert_eq!(sample.progress_01, 41. / 80.);
        assert_eq!(sample.target_id, 9);
        assert!(world.medical_pose(9).is_none());
        world.release_medical_pose(32, 6, 50_000_000);
        sync.elapsed_ticks = 41;
        world.update_medical_hold(&sync, 90_000_000);
        // No acknowledgement. The frozen pose still relaxes immediately,
        // reaches half weight after 141 ms and clears within 250 ms.
        let early = world.sample_medical_pose(32, 60_000_000).unwrap();
        assert!(early.weight_01 < 1. && early.weight_01 > 0.99);
        let fading = world.sample_medical_pose(32, 191_000_000).unwrap();
        assert_eq!((fading.progress_01, fading.weight_01), (41. / 80., 0.5));
        assert!(world.sample_medical_pose(32, 297_000_000).is_none());
        sync.status = 1;
        sync.elapsed_ticks = 80;
        world.update_medical_hold(&sync, 270_000_000);
        assert!(
            world
                .sample_medical_pose(32, 270_000_000)
                .unwrap()
                .completed
        );
        assert_eq!(world.hold_running(32, 6), Some(false));
        sync.session_id = 1;
        sync.status = 0;
        world.update_medical_hold(&sync, 275_000_000);
        assert!(
            world
                .sample_medical_pose(32, 280_000_000)
                .unwrap()
                .completed
        );
        let mut world = Sector0ClientWorldState::default();
        world.release_medical_pose(32, 6, 0);
        world.release_medical_pose(32, 7, 40_000_000);
        world.update_medical_hold(&sync, 90_000_000);
        assert!(world.sample_medical_pose(32, 90_000_000).is_none());
        assert_ne!(world.hold_running(32, 6), Some(true));

        let mut world = Sector0ClientWorldState::default();
        sync.request_id = u32::MAX;
        world.release_medical_pose(32, u32::MAX, 0);
        world.release_medical_pose(32, 1, 1);
        world.release_medical_pose(32, u32::MAX, 2);
        world.update_medical_hold(&sync, 3);
        assert!(world.sample_medical_pose(32, 3).is_none());
        sync.request_id = 1;
        world.update_medical_hold(&sync, 4);
        assert!(world.sample_medical_pose(32, 4).is_none());
        sync.status = 1;
        world.update_medical_hold(&sync, 5);
        assert!(world.sample_medical_pose(32, 5).unwrap().completed);
        sync.status = 0;
        sync.request_id = 2;
        sync.session_id = 2;
        world.update_medical_hold(&sync, 6);
        assert_eq!(world.hold_running(32, 2), Some(true));
    }

    #[test]
    fn medical_inspect_drops_unrequested_snapshots() {
        let mut world = Sector0ClientWorldState::default();
        world.apply_server_message(&inspect_snapshot(1, 4));
        assert!(world.latest_medical_inspect.is_none());

        world.expect_medical_inspection(Some((1, 4)));
        world.apply_server_message(&inspect_snapshot(1, 4));
        assert!(world.medical_inspect_for((1, 4)).is_some());
        // NPCs and players can share the same numeric id.
        world.expect_medical_inspection(Some((2, 4)));
        assert!(world.medical_inspect_for((1, 4)).is_none());
        for other in [
            inspect_snapshot(1, 4),
            inspect_snapshot(2, 7),
            inspect_snapshot(0, 4),
        ] {
            world.apply_server_message(&other);
            assert!(world.latest_medical_inspect.is_none());
        }
        world.apply_server_message(&inspect_snapshot(2, 4));
        world.apply_server_message(&inspect_snapshot(1, 4));
        assert!(world.medical_inspect_for((2, 4)).is_some());
        assert!(world.medical_inspect_for((1, 4)).is_none());
        world.apply_server_message(&ServerMessage::RagdollNpcDespawn(4));
        world.apply_server_message(&inspect_snapshot(2, 4));
        assert!(world.latest_medical_inspect.is_none());
        world.expect_medical_inspection(Some((0, 5)));
        world.apply_server_message(&inspect_snapshot(0, 5));
        assert!(world.medical_inspect_for((0, 5)).is_some());
        world.expect_medical_inspection(None);
        world.apply_server_message(&inspect_snapshot(0, 5));
        assert!(world.latest_medical_inspect.is_none());
    }

    fn inspect_snapshot(target_kind: u8, target_id: u32) -> ServerMessage {
        ServerMessage::MedicalInspectSnapshot(MedicalInspectSnapshotMsg {
            target_kind,
            target_id,
            life_state: sector0_protocol::LifeStateKind::Alive,
            bleedout_s: 0.,
            pain_01: 0.,
            toxicity_01: 0.,
            zones: std::array::from_fn(|i| sector0_protocol::DetailedZoneEntry {
                zone: sector0_protocol::BodyZone::try_from(i as u8).unwrap(),
                hp: 40.,
                max_hp_cap: 60.,
                base_max_hp: 60.,
                dressings_mask: 0,
                wounds: Vec::new(),
            }),
        })
    }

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

    #[test]
    fn decodes_zlib_map_tile_chunk_and_tracks_uav_lifecycle() {
        use flate2::Compression;
        use flate2::write::ZlibEncoder;
        use std::io::Write;

        let side = 4u8;
        let mut raw = Vec::with_capacity((side as usize) * (side as usize) * 9);
        for i in 0..(side as usize * side as usize) {
            raw.extend_from_slice(&(-60i16).to_be_bytes());
            raw.extend_from_slice(&[30, 90, 40]); // top_rgb
            raw.extend_from_slice(&[20, 60, 25]); // side_rgb
            raw.push((i % 4) as u8);
        }
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
        enc.write_all(&raw).expect("zlib write");
        let compressed = enc.finish().expect("zlib finish");

        let chunk = MapTileChunkMsg {
            tile_x: -2,
            tile_z: 3,
            revision: 5,
            step_blocks: 1,
            side_cells: side,
            zlib_payload: compressed,
        };
        let tile = decode_map_tile_chunk(&chunk).expect("decoded tile");
        assert_eq!(tile.rgb.len(), 16);
        assert_eq!(tile.top_y[0], -60);
        assert_eq!(tile.rgb[0], [30, 90, 40]);

        let mut ws = Sector0ClientWorldState::default();
        ws.apply_server_message(&ServerMessage::UavSpawn(UavSpawnMsg {
            uav_id: 42,
            owner_launcher_id: 0,
            owner_entity_id: 1,
            team_id: 0,
            spec_id: "mavic_3t".to_owned(),
            payload_id: "vog_17_drop".to_owned(),
            flags: 0,
            pos: [10.0, 50.0, -20.0],
            vel: [1.0, 0.0, -2.0],
            yaw_rad: 0.5,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            terminal_mode: 0,
            orbit_radius_m: 80.0,
            waypoints: vec![],
            target_pos: [10.0, 0.0, -20.0],
        }));
        assert!(ws.uavs.contains_key(&42));
        ws.apply_server_message(&ServerMessage::UavDespawn(
            sector0_protocol::messages::UavDespawnMsg {
                uav_id: 42,
                reason: 0,
                pos: [10.0, 0.0, -20.0],
                normal: [0.0, 1.0, 0.0],
                hit_vehicle_id: None,
                warhead_detonated: true,
            },
        ));
        assert!(!ws.uavs.contains_key(&42));
    }

    #[test]
    fn jitter_buffer_smoothly_interpolates_hull_quat_tracks_and_wheels() {
        let mut rec = ClientVehicleRecord {
            vehicle_id: 9,
            spec_id: "m1a2_sepv3_abrams".to_owned(),
            ..ClientVehicleRecord::default()
        };
        let mk_msg = |tick: u32, z: f64, yaw: f32, track: f32, wheel: f32| VehicleStateMsg {
            vehicle_id: 9,
            tick,
            pos: [0.0, -60.0, z],
            vel: [0.0, 0.0, -10.0],
            yaw_rad: yaw,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            turret_yaw_rad: 0.25 * (tick as f32),
            turret_pitch_rad: 0.0,
            rcws_yaw_rad: 0.0,
            rcws_pitch_rad: 0.0,
            gear: 3,
            engine_rpm: 2000.0,
            left_wheel_offsets: vec![wheel],
            right_wheel_offsets: vec![wheel],
            left_track_distance: track,
            right_track_distance: track,
            left_slip: 0.0,
            right_slip: 0.0,
            barrel_heat: vec![],
            lrf_distance_m: None,
            lrf_zero_m: None,
            reload_progress: 1.0,
            crew_swap_timer_s: None,
            flags: 0,
            ext_flags: 0,
            selected_ammo_slot: 0,
            loaded_ammo_slot: 0,
            bustle_ammo_count: 18,
            hull_ammo_count: 0,
            per_slot_ammo: vec![18],
            mg_mag_ammo: vec![],
            mg_reserve_ammo: vec![],
            mg_reload_progress: vec![],
            smoke_charges: 4,
            fpe_charges: 2,
            crew_alive_mask: 0x0F,
            module_health: vec![],
            repair_progress: 0.0,
            deploy_progress: 0.0,
            steer_angle_rad: 0.1 * (tick as f32),
            pod_reload_progress: 0.0,
            destroyed_deco_mask: 0,
            era_depleted_mask: 0,
            active_charge_index: 0,
            remaining_salvo_rounds: 0,
            rocket_tube_mask: 0,
        };
        // Feed 4 ticks spaced 50 ms apart starting at t=1.0 s.
        rec.apply_state_at(&mk_msg(10, 0.0, 0.0, 0.0, 0.0), 1_000_000_000);
        rec.apply_state_at(&mk_msg(11, -0.5, 0.2, 1.0, 0.4), 1_050_000_000);
        rec.apply_state_at(&mk_msg(12, -1.0, 0.4, 2.0, 0.8), 1_100_000_000);
        rec.apply_state_at(&mk_msg(13, -1.5, 0.6, 3.0, 1.2), 1_150_000_000);

        // At now_ns = 1_175_000_000 -> render_server = 13*50ms + 25ms - 100ms = 11.5 * 50ms -> halfway between tick 11 and 12!
        rec.sample_at(1_175_000_000);
        assert!(rec.sampled.valid);
        assert!((rec.smooth_pos()[2] - (-0.75)).abs() < 0.05);
        assert!((rec.smooth_left_track_distance() - 1.5).abs() < 0.1);
        assert!((rec.smooth_left_wheel_offsets()[0] - 0.6).abs() < 0.05);
        let q = rec.smooth_hull_quat();
        assert!(q.is_normalized());
    }

    #[test]
    fn grenade_bounce_visual_offset_preserves_render_pos_and_clamps_to_06m() {
        let mut ws = Sector0ClientWorldState::default();
        let mk_grenade = |kind: u8, grenade_id: &str, pos: [f64; 3], vel: [f32; 3], normal: [f32; 3]| {
            ServerMessage::GrenadeEvent(GrenadeEventMsg {
                grenade_entity_id: 77,
                thrower_entity_id: 1,
                grenade_id: grenade_id.to_owned(),
                event_kind: kind,
                pos,
                vel,
                normal,
                remaining_fuze_s: 3.5,
            })
        };

        ws.apply_server_message(&mk_grenade(
            2,
            "m67_frag_grenade",
            [10.0, 65.0, 5.0],
            [0.0, -1.0, 12.0],
            [0.0, 1.0, 0.0],
        ));
        let g = ws.active_grenades.get(&77).expect("grenade tracked");
        assert_eq!(g.visual_offset, [0.0; 3]);
        assert_eq!(g.roll_axis, [1.0, 0.0, 0.0]);
        assert_eq!(g.roll_angle_rad, 0.0);
        assert!((g.drag_coeff - 0.0048).abs() < 1e-6);
        assert!(!g.resting);

        // Small server bounce correction (0.35 m): render pos stays continuous without snap.
        ws.apply_server_message(&mk_grenade(
            3,
            "m67_frag_grenade",
            [10.0, 65.0, 4.65],
            [0.0, -0.8, -6.5],
            [0.0, 0.0, -1.0],
        ));
        let g = ws.active_grenades.get(&77).expect("grenade after bounce");
        assert!((g.visual_offset[2] - 0.35).abs() < 1e-6);
        let (render_pos, _, _, _) = g.predicted_pose(0);
        assert!((render_pos[2] - 5.0).abs() < 1e-6);
        assert!(!g.resting);

        // Large correction (2.5 m) clamps visual_offset length to <= 0.6 m, and near-zero vel sets resting.
        ws.apply_server_message(&mk_grenade(
            3,
            "rdg2_smoke_grenade",
            [10.0, 65.0, 2.5],
            [0.02, 0.0, 0.01],
            [0.0, 1.0, 0.0],
        ));
        let g = ws.active_grenades.get(&77).expect("grenade after large bounce");
        let off_len = DVec3::from_array(g.visual_offset).length();
        assert!((off_len - MAX_GRENADE_VISUAL_OFFSET_M).abs() < 1e-6);
        assert!(g.resting);
        assert!((g.drag_coeff - 0.0052).abs() < 1e-6);
        assert!((grenade_drag_coeff_for_id("f1_frag_grenade") - 0.0050).abs() < 1e-6);
    }

    #[test]
    fn smoke_carve_queue_enforces_caps_and_merges_coincident_spheres() {
        let mut q = SmokeCarveQueue::default();
        for i in 0..(MAX_SMOKE_CARVE_RAYS + 20) {
            q.push_ray(SmokeCarveRayEvent {
                p0: [i as f32, 1.0, 0.0],
                p1: [i as f32, 1.0, 10.0],
                radius_m: 0.68,
                max_age_s: 1.6,
                flash_strength: 0.7,
                seed: i as f32,
            });
        }
        assert_eq!(q.rays.len(), MAX_SMOKE_CARVE_RAYS);
        assert_eq!(q.rays[0].p0[0], 20.0);

        for i in 0..(MAX_SMOKE_CARVE_SPHERES + 10) {
            q.push_sphere(SmokeCarveSphereEvent {
                center: [i as f32 * 5.0, 2.0, 0.0],
                radius_m: 3.8,
                max_age_s: 2.8,
                flash_glow: 1.0,
                seed: i as f32,
            });
        }
        assert_eq!(q.spheres.len(), MAX_SMOKE_CARVE_SPHERES);
        assert_eq!(q.spheres[0].center[0], 50.0);

        // Coincident detonation sphere merges without consuming a second slot.
        let last_center = q.spheres.last().expect("last sphere").center;
        q.push_sphere(SmokeCarveSphereEvent {
            center: [last_center[0] + 0.05, last_center[1], last_center[2]],
            radius_m: 5.2,
            max_age_s: 4.0,
            flash_glow: 1.0,
            seed: 99.0,
        });
        assert_eq!(q.spheres.len(), MAX_SMOKE_CARVE_SPHERES);
        assert!((q.spheres.last().expect("merged").radius_m - 5.2).abs() < 1e-6);
    }

    #[test]
    fn cab_door_state_open_threshold_and_smooth_angle_clamping() {
        let mut door = CabDoorState::default();
        assert!(door.latched);
        assert!(!door.is_open());
        assert_eq!(door.smooth_angle_rad(0.5), 0.0);

        door.latched = false;
        door.prev_angle_deg = 10.0;
        door.angle_deg = 11.9;
        assert!(!door.is_open());

        door.angle_deg = 12.0;
        assert!(door.is_open());
        let mid_rad = door.smooth_angle_rad(0.5);
        assert!((mid_rad - 11.0_f32.to_radians()).abs() < 1e-5);

        door.prev_angle_deg = 70.0;
        door.angle_deg = 95.0;
        assert!((door.smooth_angle_rad(1.0) - 75.0_f32.to_radians()).abs() < 1e-5);
    }

    #[test]
    fn rocket_tube_mask_fallback_and_reload_anim_transition() {
        let mut rec = ClientVehicleRecord {
            vehicle_id: 5,
            spec_id: "m142_himars".to_owned(),
            bustle_ammo_count: 4,
            ..ClientVehicleRecord::default()
        };
        // Fallback sets lowest ammo.min(tube_count) bits when mask == 0 and ammo > 0.
        assert_eq!(rec.resolve_effective_rocket_tube_mask(6), 0b00_1111);
        assert_eq!(rec.resolve_effective_rocket_tube_mask(2), 0b11);
        rec.bustle_ammo_count = 0;
        assert_eq!(rec.resolve_effective_rocket_tube_mask(6), 0);
        // 64-tube overflow check.
        rec.bustle_ammo_count = 80;
        assert_eq!(rec.resolve_effective_rocket_tube_mask(64), u64::MAX);

        // Explicit mask takes precedence over ammo fallback.
        rec.rocket_tube_mask = 0b10_0101;
        assert_eq!(rec.resolve_effective_rocket_tube_mask(6), 0b10_0101);
        assert!((rec.tube_reload_anim[1] - 1.0).abs() < 1e-6);

        // Apply state flipping bit 1 from 0 -> 1 resets only tube_reload_anim[1] to 0.0.
        let msg = VehicleStateMsg {
            vehicle_id: 5,
            tick: 20,
            pos: [0.0, 64.0, 0.0],
            vel: [0.0; 3],
            yaw_rad: 0.0,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            turret_yaw_rad: 0.0,
            turret_pitch_rad: 0.0,
            rcws_yaw_rad: 0.0,
            rcws_pitch_rad: 0.0,
            gear: 0,
            engine_rpm: 800.0,
            left_wheel_offsets: vec![],
            right_wheel_offsets: vec![],
            left_track_distance: 0.0,
            right_track_distance: 0.0,
            left_slip: 0.0,
            right_slip: 0.0,
            barrel_heat: vec![],
            lrf_distance_m: None,
            reload_progress: 1.0,
            crew_swap_timer_s: None,
            flags: 0,
            selected_ammo_slot: 0,
            bustle_ammo_count: 4,
            hull_ammo_count: 0,
            smoke_charges: 0,
            fpe_charges: 0,
            crew_alive_mask: 0x0F,
            module_health: vec![],
            loaded_ammo_slot: 0,
            per_slot_ammo: vec![4],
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
            active_charge_index: 2,
            remaining_salvo_rounds: 3,
            rocket_tube_mask: 0b10_0111,
        };
        rec.apply_state_at(&msg, 1_000_000_000);
        assert_eq!(rec.active_charge_index, 2);
        assert_eq!(rec.remaining_salvo_rounds, 3);
        assert_eq!(rec.rocket_tube_mask, 0b10_0111);
        assert_eq!(rec.tube_reload_anim[1], 0.0);
        assert_eq!(rec.tube_reload_anim[0], 1.0);
        assert_eq!(rec.tube_reload_anim[2], 1.0);

        rec.advance_timers(0.125);
        assert!((rec.tube_reload_anim[1] - 0.5).abs() < 1e-5);
        rec.advance_timers(0.20);
        assert_eq!(rec.tube_reload_anim[1], 1.0);
    }

    #[test]
    fn projectile_spawn_populates_3d_metadata_and_impact_caches_local_in_dir() {
        let mut ws = Sector0ClientWorldState::default();
        ws.apply_server_message(&ServerMessage::VehicleSpawn(VehicleSpawnMsg {
            vehicle_id: 10,
            spec_id: "m1a2_sepv3_abrams".to_owned(),
            pos: [0.0, 64.0, 0.0],
            yaw_rad: std::f32::consts::FRAC_PI_2,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            turret_yaw_rad: 0.0,
            turret_pitch_rad: 0.0,
            rcws_yaw_rad: 0.0,
            rcws_pitch_rad: 0.0,
            team_id: 1,
        }));
        ws.apply_server_message(&ServerMessage::ProjectileSpawn(
            sector0_protocol::messages::ProjectileSpawnMsg {
                projectile_id: 99,
                owner_vehicle_id: 1,
                shell_id: "m31_227_gmlrs".to_owned(),
                origin: [10.0, 70.0, -5.0],
                velocity: [0.0, 12.0, -28.0],
                caliber_mm: 227.0,
                drag_coeff: 0.00032,
                motor_burn_s: 2.8,
                motor_accel_mps2: 72.0,
                guidance_mode: 1,
                projectile_model_id: "rocket_227_gmlrs".to_owned(),
                render_scale: 1.0,
            },
        ));
        let p = ws.projectiles.get(&99).expect("projectile stored");
        assert_eq!(p.shell_id, "m31_227_gmlrs");
        assert_eq!(p.projectile_model_id.as_deref(), Some("rocket_227_gmlrs"));
        assert!((p.render_scale - 1.0).abs() < 1e-6);
        assert_eq!(p.origin, [10.0, 70.0, -5.0]);
        assert!((p.spin_rad_s - 8.0).abs() < 1e-6);

        // World incoming direction along -X on a vehicle rotated +90 deg around Y maps to +Z in hull-local space.
        ws.apply_server_message(&ServerMessage::ProjectileImpact(
            sector0_protocol::messages::ProjectileImpactMsg {
                projectile_id: 99,
                pos: [0.0, 65.0, 0.0],
                normal: [1.0, 0.0, 0.0],
                kind: sector0_protocol::messages::ImpactKind::Penetration,
                hit_vehicle_id: Some(10),
                in_dir: [-1.0, 0.0, 0.0],
                caliber_mm: 227.0,
                tnt_eq_kg: 23.0,
            },
        ));
        assert!(!ws.projectiles.contains_key(&99));
        let local_in = ws
            .latest_impact_in_dir_local
            .get(&10)
            .copied()
            .expect("cached hull-local in_dir");
        let expected = (Quat::from_rotation_y(std::f32::consts::FRAC_PI_2).inverse()
            * Vec3::NEG_X)
            .normalize();
        assert!((Vec3::from_array(local_in) - expected).length() < 1e-4);

        ws.apply_server_message(&ServerMessage::VehicleDespawn(10));
        assert!(!ws.latest_impact_in_dir_local.contains_key(&10));
    }

    #[test]
    fn uav_drops_integrate_under_gravity_and_expire_after_20s_ttl() {
        let mut ws = Sector0ClientWorldState::default();
        ws.apply_server_message(&ServerMessage::UavDropProjectile(UavDropProjectileMsg {
            drop_id: 77,
            source_uav_id: 5,
            ordnance_id: "vog_17_drop".to_owned(),
            event_kind: 0,
            pos: [10.0, 120.0, -5.0],
            vel: [2.0, 0.0, -4.0],
            remaining_fuze_s: 4.0,
        }));
        ws.step_uav_drops(1.0);
        let dr = ws.uav_drops.get(&77).expect("drop active at 1 s");
        assert!((dr.vel[1] - (-9.81)).abs() < 1e-4);
        assert!((dr.pos[0] - 12.0).abs() < 1e-4);
        assert!((dr.pos[1] - (120.0 - 9.81)).abs() < 1e-4);
        assert!((dr.pos[2] - (-9.0)).abs() < 1e-4);
        assert!(dr.pitch_rad < -0.5, "drop should pitch nose-down as it falls");

        ws.step_uav_drops(18.5);
        assert!(ws.uav_drops.contains_key(&77), "drop should remain below 20 s TTL");

        ws.step_uav_drops(0.6);
        assert!(
            !ws.uav_drops.contains_key(&77),
            "drop older than 20 s TTL must be evicted"
        );
    }

    #[test]
    fn recent_despawned_uavs_retains_last_32_for_shahed_and_lancet_lookup() {
        let mut ws = Sector0ClientWorldState::default();
        for id in 1..=35_u32 {
            let spec_id = if id == 34 {
                "shahed_136"
            } else if id == 35 {
                "lancet_3"
            } else {
                "fpv_quad_10"
            };
            ws.apply_server_message(&ServerMessage::UavSpawn(UavSpawnMsg {
                uav_id: id,
                owner_launcher_id: 0,
                owner_entity_id: 1,
                team_id: 0,
                spec_id: spec_id.to_owned(),
                payload_id: String::new(),
                flags: 0,
                pos: [0.0, 60.0, 0.0],
                vel: [0.0; 3],
                yaw_rad: 0.0,
                pitch_rad: 0.0,
                roll_rad: 0.0,
                terminal_mode: 0,
                orbit_radius_m: 80.0,
                waypoints: vec![],
                target_pos: [0.0; 3],
            }));
            ws.apply_server_message(&ServerMessage::UavDespawn(
                sector0_protocol::messages::UavDespawnMsg {
                    uav_id: id,
                    reason: 0,
                    pos: [0.0, 0.0, 0.0],
                    normal: [0.0, 1.0, 0.0],
                    hit_vehicle_id: None,
                    warhead_detonated: true,
                },
            ));
        }
        assert_eq!(ws.recent_despawned_uavs.len(), MAX_RECENT_DESPAWNED_UAVS);
        assert_eq!(ws.recent_uav_spec_id(1), None);
        assert_eq!(ws.recent_uav_spec_id(3), None);
        assert_eq!(ws.recent_uav_spec_id(4), Some("fpv_quad_10"));
        assert_eq!(ws.recent_uav_spec_id(34), Some("shahed_136"));
        assert_eq!(ws.recent_uav_spec_id(35), Some("lancet_3"));
    }

    #[test]
    fn active_grenades_expire_after_18s_and_fiber_filaments_gate_on_live_uavs() {
        let mut ws = Sector0ClientWorldState::default();
        ws.apply_server_message(&ServerMessage::GrenadeEvent(GrenadeEventMsg {
            grenade_entity_id: 901,
            thrower_entity_id: 1,
            grenade_id: "m67_frag_grenade".to_owned(),
            event_kind: 2,
            pos: [0.0, 2.0, 0.0],
            vel: [0.0, 1.0, 5.0],
            normal: [0.0, 1.0, 0.0],
            remaining_fuze_s: 4.0,
        }));
        ws.advance_grenade_ttls(17.5);
        assert!(ws.active_grenades.contains_key(&901));
        ws.advance_grenade_ttls(0.6);
        assert!(!ws.active_grenades.contains_key(&901));

        // Fiber filament for unknown/despawned UAV must not be stored.
        let mk_fib = |uav_id: u32| {
            ServerMessage::FiberFilamentSync(FiberFilamentSyncMsg {
                uav_id,
                snapped: false,
                total_length_m: 12.0,
                nodes: vec![[0.0, 1.0, 0.0], [0.0, 2.0, -10.0]],
            })
        };
        ws.apply_server_message(&mk_fib(50));
        assert!(!ws.fiber_filaments.contains_key(&50));

        ws.apply_server_message(&ServerMessage::UavSpawn(UavSpawnMsg {
            uav_id: 50,
            owner_launcher_id: 0,
            owner_entity_id: 1,
            team_id: 0,
            spec_id: "fpv_quad_10".to_owned(),
            payload_id: String::new(),
            flags: sector0_protocol::messages::UAV_FLAG_FIBER_OPTIC,
            pos: [0.0, 10.0, 0.0],
            vel: [0.0; 3],
            yaw_rad: 0.0,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            terminal_mode: 0,
            orbit_radius_m: 0.0,
            waypoints: vec![],
            target_pos: [0.0; 3],
        }));
        ws.apply_server_message(&mk_fib(50));
        assert!(ws.fiber_filaments.contains_key(&50));

        ws.apply_server_message(&ServerMessage::UavDespawn(
            sector0_protocol::messages::UavDespawnMsg {
                uav_id: 50,
                reason: 0,
                pos: [0.0; 3],
                normal: [0.0, 1.0, 0.0],
                hit_vehicle_id: None,
                warhead_detonated: false,
            },
        ));
        assert!(!ws.fiber_filaments.contains_key(&50));
        ws.apply_server_message(&mk_fib(50));
        assert!(!ws.fiber_filaments.contains_key(&50));
    }

    #[test]
    fn vehicle_hit_decals_cap_fifo_at_24_and_record_team_id() {
        let mut ws = Sector0ClientWorldState::default();
        ws.apply_server_message(&ServerMessage::VehicleSpawn(VehicleSpawnMsg {
            vehicle_id: 12,
            spec_id: "m1a2_sepv3_abrams".to_owned(),
            pos: [0.0, 64.0, 0.0],
            yaw_rad: 0.0,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            turret_yaw_rad: 0.0,
            turret_pitch_rad: 0.0,
            rcws_yaw_rad: 0.0,
            rcws_pitch_rad: 0.0,
            team_id: 2,
        }));
        let rec = ws.vehicles.get_mut(&12).expect("vehicle spawned");
        assert_eq!(rec.team_id, 2);

        for i in 0..30_u32 {
            rec.push_hit_decal(ClientVehicleHitDecal {
                parent_bone: format!("turret_{i}"),
                local_pos: [i as f32, 1.0, 0.0],
                local_normal: [0.0, 1.0, 0.0],
                shell_style: (i % 4) as u8,
                impact_time_s: f64::from(i),
            });
        }
        assert_eq!(rec.hit_decals.len(), MAX_VEHICLE_HIT_DECALS);
        assert_eq!(rec.hit_decals[0].parent_bone, "turret_6");
        assert_eq!(rec.hit_decals[23].parent_bone, "turret_29");

        ws.apply_server_message(&ServerMessage::VehicleHitDecal(
            sector0_protocol::messages::VehicleHitDecalMsg {
                vehicle_id: 12,
                parent_bone: "hull".to_owned(),
                local_pos: [0.5, 1.2, -2.0],
                local_normal: [0.0, 0.0, -1.0],
                caliber_mm: 120.0,
                kind: sector0_protocol::messages::ImpactKind::Penetration,
                local_dir: [0.0, 0.0, 1.0],
                shell_style: 1,
            },
        ));
        let rec = ws.vehicles.get(&12).expect("vehicle retained");
        assert_eq!(rec.hit_decals.len(), MAX_VEHICLE_HIT_DECALS);
        assert_eq!(rec.hit_decals[0].parent_bone, "turret_7");
        assert_eq!(rec.hit_decals[23].parent_bone, "hull");
        assert_eq!(rec.hit_decals[23].shell_style, 1);
    }

    #[test]
    fn dimension_change_clears_all_world_entity_maps() {
        let mut ws = Sector0ClientWorldState::default();
        ws.set_npc_dimension("minecraft:overworld");
        ws.apply_server_message(&ServerMessage::VehicleSpawn(VehicleSpawnMsg {
            vehicle_id: 1,
            spec_id: "t90m_proryv".to_owned(),
            pos: [0.0, 64.0, 0.0],
            yaw_rad: 0.0,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            turret_yaw_rad: 0.0,
            turret_pitch_rad: 0.0,
            rcws_yaw_rad: 0.0,
            rcws_pitch_rad: 0.0,
            team_id: 1,
        }));
        ws.apply_server_message(&ServerMessage::UavSpawn(UavSpawnMsg {
            uav_id: 2,
            owner_launcher_id: 0,
            owner_entity_id: 1,
            team_id: 1,
            spec_id: "fpv_quad_10".to_owned(),
            payload_id: String::new(),
            flags: 0,
            pos: [0.0, 80.0, 0.0],
            vel: [0.0; 3],
            yaw_rad: 0.0,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            terminal_mode: 0,
            orbit_radius_m: 0.0,
            waypoints: vec![],
            target_pos: [0.0; 3],
        }));
        ws.apply_server_message(&ServerMessage::FiberFilamentSync(FiberFilamentSyncMsg {
            uav_id: 2,
            snapped: false,
            total_length_m: 5.0,
            nodes: vec![[0.0; 3]],
        }));
        ws.apply_server_message(&ServerMessage::UavDropProjectile(UavDropProjectileMsg {
            drop_id: 3,
            source_uav_id: 2,
            ordnance_id: "vog_17_drop".to_owned(),
            event_kind: 0,
            pos: [0.0, 75.0, 0.0],
            vel: [0.0; 3],
            remaining_fuze_s: 3.0,
        }));
        ws.apply_server_message(&ServerMessage::GrenadeEvent(GrenadeEventMsg {
            grenade_entity_id: 4,
            thrower_entity_id: 1,
            grenade_id: "f1_frag_grenade".to_owned(),
            event_kind: 2,
            pos: [1.0, 65.0, 1.0],
            vel: [0.0; 3],
            normal: [0.0, 1.0, 0.0],
            remaining_fuze_s: 3.0,
        }));
        ws.apply_server_message(&ServerMessage::UavLauncherState(UavLauncherStateMsg {
            launcher_id: 5,
            team_id: 1,
            spec_id: "lancet_3_catapult".to_owned(),
            pos: [2.0, 64.0, 2.0],
            yaw_rad: 0.0,
            state: 1,
            reload_progress: 0.0,
            reserve_drones: 1,
        }));
        ws.apply_server_message(&ServerMessage::EwJammerRadioSync(
            sector0_protocol::messages::EwJammerRadioSyncMsg {
                jammers: vec![EwJammerEntry {
                    jammer_id: 6,
                    owner_entity_id: 1,
                    team_id: 1,
                    placement_mode: 1,
                    active: true,
                    jam_mode: 0,
                    center_freq_khz: 2400,
                    half_bw_khz: 500,
                    pos: [3.0, 64.0, 3.0],
                    yaw_rad: 0.0,
                    attach_vehicle_id: 0,
                    attach_bone: String::new(),
                    attach_local_pos: [0.0; 3],
                    attach_local_normal: [0.0, 1.0, 0.0],
                    radius_m: 30.0,
                    battery_ratio: 1.0,
                    hp_ratio: 1.0,
                    just_destroyed: false,
                }],
            },
        ));

        // Same-dimension respawn keeps existing world entities.
        ws.set_npc_dimension("minecraft:overworld");
        assert_eq!(ws.vehicles.len(), 1);
        assert_eq!(ws.uavs.len(), 1);

        // Switching dimension wipes all previous-dimension world maps.
        ws.set_npc_dimension("minecraft:the_nether");
        assert!(ws.vehicles.is_empty());
        assert!(ws.uavs.is_empty());
        assert!(ws.uav_drops.is_empty());
        assert!(ws.active_grenades.is_empty());
        assert!(ws.fiber_filaments.is_empty());
        assert!(ws.uav_launchers.is_empty());
        assert!(ws.ew_jammers.is_empty());
        assert!(ws.recent_despawned_uavs.is_empty());
    }
}
