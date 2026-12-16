use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{MessageReader, MessageWriter};
use bevy_ecs::prelude::{IntoScheduleConfigs, Query, Res, ResMut, Resource, Single, With};
use bevy_ecs::system::SystemParam;
use glam::DVec3;
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_item::{Selected, Slots};
use mcrs_minecraft_engine_player::{player_network_id, process_movement};
use mcrs_minecraft_engine_shared::OutboundPlayerPacket;
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::{DimensionView, WorldView};
use mcrs_minecraft_engine_world::world::sub_app::DimensionLabel;
use mcrs_minecraft_item_component::CustomData;
use rand::Rng;
use sector0_data::vehicle::CabRadioStyle;
use sector0_medical::LifeState;
use sector0_protocol::limits::{
    MAX_JAMMED_BANDS, MAX_NEARBY_VEHICLE_RADIOS, MAX_PEER_RADIO_VISUALS, MAX_SPECTRUM_PEAKS,
};
use sector0_protocol::messages::{
    ClientMessage, JammedBand, PeerRadioVisual, RadioDeviceControlMsg, RadioScanResultMsg,
    RadioSpectrumSnapshotMsg, RadioStateSyncMsg, RadioUdpSessionMsg, ServerMessage, SpectrumPeak,
    VehicleRadioVisual,
};
use sector0_radio::jamming::{JammerEmitter, compute_link_quality, compute_radio_jamming};
use sector0_radio::propagation::{compute_station_signal, compute_voice_signal, detune_response};
use sector0_radio::{
    AUDIO_FRAME_MS, AUDIO_SAMPLE_RATE_HZ, EwJamMode, FREQ_MAX_KHZ, FREQ_MIN_KHZ, FREQ_STEP_KHZ,
    PlacementMode, ReceiverKind, STATION_88_KHZ, clamp_freq_khz,
};

use crate::add_dimension_scoped_plugin;
use crate::destruct_plugin::{TickBrokenBlocks, is_block_solid, raycast_voxels};
use crate::equipment_items::{
    ITEM_ID_EW_JAMMER_DOME, ITEM_ID_TACTICAL_RADIO, auto_grant_spawned_equipment,
    player_has_equipment_by_data, player_held_equipment_by_data,
};
use crate::ew_jammer_plugin::{EW_CONFIG_MAX_DIST_M, EwJammerRegistry};
use crate::medical_plugin::PlayerMedical;
use crate::net_bridge::{Sector0ClientPacket, send_sector0_to_player};
use crate::radio_udp::{
    PlayerRoutingSnapshot, RadioRoutingSnapshot, RadioSinkPosKey, RadioSourceKey, RadioUdpHandle,
    RadioUdpStatus, TestTxBeaconSnapshot, VehicleCabRoutingSnapshot, env_radio_stations_dir,
    env_radio_udp_port, start_radio_udp_runtime,
};
use crate::vehicle_plugin::{Vehicle, VehicleCatalog, VehicleOccupant};

const FIXED_TICK_DT_S: f32 = 0.05;
const SPECTRUM_INTERVAL_S: f32 = 0.10;
const SCAN_STEP_INTERVAL_S: f32 = 0.025; // 4.0 MHz/s = 100 kHz / 25 ms
const SCAN_FULL_SWEEP_STEPS: u16 = ((FREQ_MAX_KHZ - FREQ_MIN_KHZ) / FREQ_STEP_KHZ) as u16 + 1;
const SCAN_LOCK_SIGNAL_Q: f32 = 0.25;
const SCAN_CARRIER_HALF_WINDOW_KHZ: u32 = 50;
const NEARBY_CAB_RANGE_M: f64 = 16.0;
const NEARBY_PEER_RANGE_M: f64 = 48.0;
const RECENT_UDP_TX_WINDOW: Duration = Duration::from_millis(180);
const RADIO_BAND_HALF_WIDTH_KHZ: u32 = 240;
const RADIO_OCCLUSION_MAX_DIST_M: f64 = 1_250.0;
const RADIO_OCCLUSION_MAX_DIST_SQ: f64 = RADIO_OCCLUSION_MAX_DIST_M * RADIO_OCCLUSION_MAX_DIST_M;
/// Staggered link occlusion refresh cadence (~2.5 Hz at 20 TPS; invalidated immediately on > 2 m move).
const RADIO_OCC_REFRESH_TICKS: u32 = 8;
const RADIO_OCC_MOVE_INVALIDATE_SQ: f64 = 2.0 * 2.0;
const RADIO_OCC_CACHE_TTL_TICKS: u32 = 40;

const SCAN_STATE_STEPPING: u8 = 0;
const SCAN_STATE_LOCKED: u8 = 1;
const SCAN_STATE_CANCELLED_OR_NOT_FOUND: u8 = 2;

const DEVICE_HANDHELD: u8 = 0;
const DEVICE_VEHICLE: u8 = 1;
const DEVICE_JAMMER: u8 = 2;

const RX_KIND_NONE: u8 = 0;
const RX_KIND_STATION: u8 = 1;
const RX_KIND_VOICE: u8 = 2;

#[derive(Debug, Clone)]
pub struct PlayerRadioState {
    pub entity: Entity,
    pub net_id: u32,
    pub session: PlayerSession,
    pub handheld_present: bool,
    pub power_on: bool,
    pub freq_khz: u32,
    pub vol: f32,
    pub squelch_on: bool,
    pub ptt_active: bool,
    pub scanning: bool,
    pub scan_accum_s: f32,
    pub scan_steps_taken: u16,
    pub udp_session_token: Option<u64>,
    pub udp_stream_id: u32,
    last_state_sync: Option<RadioStateSyncMsg>,
}

#[derive(Debug, Clone)]
pub struct VehicleCabRadioState {
    pub power_on: bool,
    pub freq_khz: u32,
    pub vol: f32,
    pub scanning: bool,
    pub scan_accum_s: f32,
    pub scan_steps_taken: u16,
    pub scan_operator: Option<Entity>,
}

impl Default for VehicleCabRadioState {
    fn default() -> Self {
        Self {
            power_on: false,
            freq_khz: STATION_88_KHZ,
            vol: 0.75,
            scanning: false,
            scan_accum_s: 0.0,
            scan_steps_taken: 0,
            scan_operator: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TestTxBeacon {
    pub freq_khz: u32,
    pub stream_id: u32,
    pub pos: DVec3,
}

#[derive(Debug, Clone, Copy)]
struct CachedPairOcclusion {
    src_pos: DVec3,
    dst_pos: DVec3,
    solid_voxels: u32,
    last_tick: u32,
}

#[derive(Resource, Debug, Default)]
pub struct RadioServerState {
    players: HashMap<Entity, PlayerRadioState>,
    vehicle_radios: HashMap<u32, VehicleCabRadioState>,
    test_tx_beacons: HashMap<u32, TestTxBeacon>,
    pair_occ_cache: HashMap<(RadioSourceKey, RadioSinkPosKey), CachedPairOcclusion>,
    sim_tick: u32,
    spectrum_accum_s: f32,
    udp_handle: Option<RadioUdpHandle>,
}

impl RadioServerState {
    pub fn udp_port(&self) -> Option<u16> {
        self.udp_handle.as_ref().map(RadioUdpHandle::udp_port)
    }

    pub fn udp_handle(&self) -> Option<&RadioUdpHandle> {
        self.udp_handle.as_ref()
    }

    pub fn udp_status(&self) -> Option<RadioUdpStatus> {
        self.udp_handle.as_ref().map(RadioUdpHandle::status)
    }

    /// Replaces the UDP runtime (primarily for isolated test ports and temporary station folders).
    pub fn rebind_udp_runtime(
        &mut self,
        bind_port: u16,
        stations_dir: PathBuf,
    ) -> Result<u16, std::io::Error> {
        self.udp_handle = None;
        let handle = start_radio_udp_runtime(bind_port, stations_dir)?;
        let port = handle.udp_port();
        self.udp_handle = Some(handle);
        Ok(port)
    }

    pub fn set_test_tx(&mut self, freq_khz: u32, pos: DVec3) -> u32 {
        let freq = clamp_freq_khz(freq_khz);
        let safe_pos = if pos.is_finite() { pos } else { DVec3::ZERO };
        if let Some(existing) = self.test_tx_beacons.get_mut(&freq) {
            existing.pos = safe_pos;
            return existing.stream_id;
        }
        let stream_id = self.alloc_opaque_stream_id(0, 0);
        self.test_tx_beacons.insert(
            freq,
            TestTxBeacon {
                freq_khz: freq,
                stream_id,
                pos: safe_pos,
            },
        );
        stream_id
    }

    pub fn stop_test_tx(&mut self, freq_khz: u32) -> bool {
        self.test_tx_beacons
            .remove(&clamp_freq_khz(freq_khz))
            .is_some()
    }

    pub fn clear_test_tx(&mut self) -> usize {
        let count = self.test_tx_beacons.len();
        self.test_tx_beacons.clear();
        count
    }

    pub fn active_test_tx(&self) -> Vec<(u32, DVec3)> {
        let mut out: Vec<(u32, DVec3)> = self
            .test_tx_beacons
            .values()
            .map(|b| (b.freq_khz, b.pos))
            .collect();
        out.sort_by_key(|(f, _)| *f);
        out
    }

    pub fn player_state(&self, player: Entity) -> Option<&PlayerRadioState> {
        self.players.get(&player)
    }

    pub fn vehicle_radio_state(&self, vehicle_id: u32) -> Option<&VehicleCabRadioState> {
        self.vehicle_radios.get(&vehicle_id)
    }

    fn alloc_opaque_stream_id(&self, avoid_a: u32, avoid_b: u32) -> u32 {
        let mut rng = rand::rng();
        loop {
            let candidate = rng.random_range(10_000..=u32::MAX);
            if candidate == avoid_a || candidate == avoid_b {
                continue;
            }
            if self.players.values().any(|p| p.udp_stream_id == candidate) {
                continue;
            }
            if self
                .test_tx_beacons
                .values()
                .any(|b| b.stream_id == candidate)
            {
                continue;
            }
            return candidate;
        }
    }

    fn alloc_session_token(&self) -> u64 {
        let mut rng = rand::rng();
        loop {
            let tok = rng.random::<u64>();
            if tok != 0
                && !self
                    .players
                    .values()
                    .any(|p| p.udp_session_token == Some(tok))
            {
                return tok;
            }
        }
    }
}

#[derive(Clone, Default)]
pub struct Sector0RadioPlugin;

// The host clones this plugin for every dimension. Keep the socket and station
// clock on the host while each world owns (and revokes) its own routing table.
#[derive(Clone)]
struct DimensionRadioPlugin(Option<Arc<RadioUdpHandle>>);

impl Plugin for Sector0RadioPlugin {
    fn build(&self, app: &mut App) {
        let (bind_port, explicit_port) = env_radio_udp_port();
        let stations_dir = env_radio_stations_dir();
        let udp_handle = match start_radio_udp_runtime(bind_port, stations_dir.clone()) {
            Ok(h) => Some(h),
            Err(err) if !explicit_port && err.kind() == std::io::ErrorKind::AddrInUse => {
                bevy_log::warn!(
                    port = bind_port,
                    "radio UDP port already in use; falling back to ephemeral port 0"
                );
                start_radio_udp_runtime(0, stations_dir)
                    .map_err(|e| {
                        bevy_log::error!(%e, "failed to bind fallback radio UDP socket");
                        e
                    })
                    .ok()
            }
            Err(err) => {
                bevy_log::error!(port = bind_port, %err, "failed to bind radio UDP socket");
                None
            }
        };
        let plugin = DimensionRadioPlugin(udp_handle.map(Arc::new));
        add_dimension_scoped_plugin(app, plugin.clone(), |world| plugin.build(world));
    }
}

impl Plugin for DimensionRadioPlugin {
    fn build(&self, sub_app: &mut App) {
        let udp_handle = self
            .0
            .as_ref()
            .zip(sub_app.world().get_resource::<DimensionLabel>())
            .map(|(host, label)| host.for_dimension(label.0));
        sub_app.insert_resource(RadioServerState {
            udp_handle,
            ..Default::default()
        });
        sub_app.add_systems(
            FixedUpdate,
            process_radio_client_packets
                .in_set(TickSet::Simulate)
                .after(auto_grant_spawned_equipment)
                .after(process_movement),
        );
        sub_app.add_systems(
            FixedUpdate,
            step_radio_simulation
                .in_set(TickSet::Simulate)
                .after(process_radio_client_packets)
                .after(crate::medical_plugin::step_medical_simulation)
                .after(crate::ew_jammer_plugin::step_ew_jammers)
                .after(crate::vehicle_plugin::step_vehicles),
        );
    }
}

type RadioPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        &'static Transform,
        Option<&'static VehicleOccupant>,
        Option<&'static PlayerMedical>,
        Option<&'static Slots>,
        Option<&'static Selected>,
    ),
    With<Player>,
>;

#[derive(SystemParam)]
struct RadioSimWorld<'w, 's> {
    dimension: Single<'w, 's, Entity, With<Dimension>>,
    world_view: WorldView<'w, 's>,
    blocks: Option<Res<'w, Blocks>>,
    tick_broken: Res<'w, TickBrokenBlocks>,
    catalog: Res<'w, VehicleCatalog>,
    vehicles: Query<'w, 's, &'static Vehicle>,
    jammers: Res<'w, EwJammerRegistry>,
    custom_data: Query<'w, 's, &'static CustomData>,
    packets: MessageWriter<'w, OutboundPlayerPacket>,
}

fn ensure_player_entry(
    state: &mut RadioServerState,
    entity: Entity,
    session: PlayerSession,
    alive: bool,
    not_dead: bool,
    handheld_present: bool,
    mut packets: Option<&mut MessageWriter<OutboundPlayerPacket>>,
) {
    let net_id = player_network_id(session) as u32;
    if let Some(existing) = state.players.get_mut(&entity) {
        existing.net_id = net_id;
        existing.session = session;
        existing.handheld_present = handheld_present;
        if let Some(pkts) = packets.as_deref_mut()
            && existing.udp_session_token.is_none()
            && alive
        {
            let tok = state.alloc_session_token();
            if let Some(p) = state.players.get_mut(&entity) {
                p.udp_session_token = Some(tok);
            }
            if let Some(port) = state.udp_port() {
                send_udp_session_msg(pkts, session, port, tok);
            }
        }
        return;
    }

    let stream_id = state.alloc_opaque_stream_id(net_id, entity.index_u32());
    let token = (packets.is_some() && not_dead).then(|| state.alloc_session_token());
    state.players.insert(
        entity,
        PlayerRadioState {
            entity,
            net_id,
            session,
            handheld_present,
            power_on: false,
            freq_khz: STATION_88_KHZ,
            vol: 0.75,
            squelch_on: true,
            ptt_active: false,
            scanning: false,
            scan_accum_s: 0.0,
            scan_steps_taken: 0,
            udp_session_token: token,
            udp_stream_id: stream_id,
            last_state_sync: None,
        },
    );
    if let (Some(pkts), Some(tok), Some(port)) = (packets, token, state.udp_port()) {
        send_udp_session_msg(pkts, session, port, tok);
    }
}

fn send_udp_session_msg(
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    session: PlayerSession,
    udp_port: u16,
    session_token: u64,
) {
    send_sector0_to_player(
        packets,
        session,
        &ServerMessage::RadioUdpSession(RadioUdpSessionMsg {
            udp_port,
            session_token,
            sample_rate_hz: AUDIO_SAMPLE_RATE_HZ,
            frame_ms: AUDIO_FRAME_MS,
        }),
    );
}

#[allow(clippy::too_many_arguments)]
fn process_radio_client_packets(
    mut reader: MessageReader<Sector0ClientPacket>,
    mut state: ResMut<RadioServerState>,
    players: RadioPlayerQuery<'_, '_>,
    custom_data: Query<&CustomData>,
    vehicles: Query<&Vehicle>,
    catalog: Res<VehicleCatalog>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    for pkt in reader.read() {
        let Ok((entity, owner, _, occ, med, slots, _)) = players.get(pkt.entity) else {
            continue;
        };
        let life = med.map_or(LifeState::Alive, |m| m.0.life_state);
        let alive = life == LifeState::Alive;
        let not_dead = life != LifeState::Dead;
        let handheld_present = slots
            .is_some_and(|s| player_has_equipment_by_data(s, &custom_data, ITEM_ID_TACTICAL_RADIO));

        match &pkt.message {
            ClientMessage::RadioUdpAuthRequest(_) => {
                if !not_dead {
                    continue;
                }
                ensure_player_entry(
                    &mut state,
                    entity,
                    owner.0,
                    alive,
                    not_dead,
                    handheld_present,
                    None,
                );
                let tok = state.alloc_session_token();
                if let Some(p) = state.players.get_mut(&entity) {
                    p.udp_session_token = Some(tok);
                }
                if let Some(port) = state.udp_port() {
                    send_udp_session_msg(&mut packets, owner.0, port, tok);
                }
            }
            ClientMessage::RadioDeviceControl(msg) => {
                if !alive {
                    continue;
                }
                ensure_player_entry(
                    &mut state,
                    entity,
                    owner.0,
                    alive,
                    not_dead,
                    handheld_present,
                    Some(&mut packets),
                );
                handle_device_control(
                    entity,
                    owner.0,
                    handheld_present,
                    occ,
                    msg,
                    &mut state,
                    &vehicles,
                    &catalog,
                    &mut packets,
                );
            }
            ClientMessage::RadioPttState(msg) => {
                ensure_player_entry(
                    &mut state,
                    entity,
                    owner.0,
                    alive,
                    not_dead,
                    handheld_present,
                    Some(&mut packets),
                );
                if let Some(pr) = state.players.get_mut(&entity) {
                    pr.ptt_active = msg.transmitting && alive && handheld_present && pr.power_on;
                }
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_device_control(
    player: Entity,
    session: PlayerSession,
    handheld_present: bool,
    occ: Option<&VehicleOccupant>,
    msg: &RadioDeviceControlMsg,
    state: &mut RadioServerState,
    vehicles: &Query<&Vehicle>,
    catalog: &VehicleCatalog,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let freq_khz = clamp_freq_khz(msg.freq_khz);
    let vol = if msg.volume_01.is_finite() {
        msg.volume_01.clamp(0.0, 1.0)
    } else {
        0.75
    };

    match msg.target {
        DEVICE_HANDHELD => {
            if !handheld_present {
                return;
            }
            let Some(pr) = state.players.get_mut(&player) else {
                return;
            };
            pr.power_on = msg.power_on;
            pr.vol = vol;
            pr.squelch_on = msg.squelch_on;
            if !pr.power_on {
                pr.ptt_active = false;
                if pr.scanning {
                    pr.scanning = false;
                    pr.scan_accum_s = 0.0;
                    pr.scan_steps_taken = 0;
                }
            }
            if freq_khz != pr.freq_khz {
                pr.freq_khz = freq_khz;
                if pr.scanning {
                    pr.scanning = false;
                    pr.scan_accum_s = 0.0;
                    pr.scan_steps_taken = 0;
                    send_sector0_to_player(
                        packets,
                        session,
                        &ServerMessage::RadioScanResult(RadioScanResultMsg {
                            target: DEVICE_HANDHELD,
                            state: SCAN_STATE_CANCELLED_OR_NOT_FOUND,
                            current_freq_khz: pr.freq_khz,
                        }),
                    );
                }
            }
            if msg.scan_request && pr.power_on {
                if pr.scanning {
                    pr.scanning = false;
                    pr.scan_accum_s = 0.0;
                    pr.scan_steps_taken = 0;
                    send_sector0_to_player(
                        packets,
                        session,
                        &ServerMessage::RadioScanResult(RadioScanResultMsg {
                            target: DEVICE_HANDHELD,
                            state: SCAN_STATE_CANCELLED_OR_NOT_FOUND,
                            current_freq_khz: pr.freq_khz,
                        }),
                    );
                } else {
                    pr.scanning = true;
                    pr.scan_accum_s = 0.0;
                    pr.scan_steps_taken = 0;
                }
            }
        }
        DEVICE_VEHICLE => {
            let Some(occ) = occ else {
                return;
            };
            if occ.vehicle_id != msg.vehicle_id {
                return;
            }
            let Ok(v) = vehicles.get(occ.vehicle_entity) else {
                return;
            };
            if v.damage.knocked_out
                || catalog
                    .get(&v.spec_id)
                    .is_none_or(|spec| spec.cab_radio.is_none())
            {
                return;
            }
            let vr = state.vehicle_radios.entry(v.id).or_default();
            vr.power_on = msg.power_on;
            vr.vol = vol;
            if !vr.power_on {
                vr.scanning = false;
                vr.scan_accum_s = 0.0;
                vr.scan_steps_taken = 0;
                vr.scan_operator = None;
            }
            if freq_khz != vr.freq_khz {
                vr.freq_khz = freq_khz;
                if vr.scanning {
                    vr.scanning = false;
                    vr.scan_accum_s = 0.0;
                    vr.scan_steps_taken = 0;
                    vr.scan_operator = None;
                    send_sector0_to_player(
                        packets,
                        session,
                        &ServerMessage::RadioScanResult(RadioScanResultMsg {
                            target: DEVICE_VEHICLE,
                            state: SCAN_STATE_CANCELLED_OR_NOT_FOUND,
                            current_freq_khz: vr.freq_khz,
                        }),
                    );
                }
            }
            if msg.scan_request && vr.power_on {
                if vr.scanning {
                    vr.scanning = false;
                    vr.scan_accum_s = 0.0;
                    vr.scan_steps_taken = 0;
                    vr.scan_operator = None;
                    send_sector0_to_player(
                        packets,
                        session,
                        &ServerMessage::RadioScanResult(RadioScanResultMsg {
                            target: DEVICE_VEHICLE,
                            state: SCAN_STATE_CANCELLED_OR_NOT_FOUND,
                            current_freq_khz: vr.freq_khz,
                        }),
                    );
                } else {
                    vr.scanning = true;
                    vr.scan_accum_s = 0.0;
                    vr.scan_steps_taken = 0;
                    vr.scan_operator = Some(player);
                }
            }
        }
        _ => {}
    }
}

struct LivePlayerCtx {
    entity: Entity,
    net_id: u32,
    session: PlayerSession,
    pos: DVec3,
    alive: bool,
    not_dead: bool,
    handheld_present: bool,
    held_item: Option<&'static str>,
    seated_vehicle_id: Option<u32>,
    enclosure_mult: f32,
}

struct LiveVehicleCtx {
    pos: DVec3,
    knocked_out: bool,
    has_cab_radio: bool,
    seats: Vec<Entity>,
}

struct StationCarrier {
    freq_khz: u32,
}

struct VoiceCarrier {
    source_key: RadioSourceKey,
    owner_entity: Option<Entity>,
    freq_khz: u32,
    pos: DVec3,
    enclosure_mult: f32,
    j_tx: f32,
}

#[allow(clippy::too_many_arguments)]
fn step_radio_simulation(
    mut state: ResMut<RadioServerState>,
    players: RadioPlayerQuery<'_, '_>,
    mut sim: RadioSimWorld<'_, '_>,
) {
    if players.is_empty() && state.players.is_empty() && state.vehicle_radios.is_empty() {
        state.pair_occ_cache.clear();
        return;
    }
    state.sim_tick = state.sim_tick.wrapping_add(1);
    let sim_tick = state.sim_tick;
    let view = sim.world_view.get(*sim.dimension);
    let blocks = sim.blocks.as_deref();
    let tick_broken = &sim.tick_broken.0;

    // 1) Collect live vehicles with cab_radio and live players.
    let mut live_vehicles: HashMap<u32, LiveVehicleCtx> = HashMap::new();
    let mut vehicle_spec_map: HashMap<u32, String> = HashMap::new();
    for v in &sim.vehicles {
        vehicle_spec_map.insert(v.id, v.spec_id.clone());
        let has_cab_radio = sim
            .catalog
            .get(&v.spec_id)
            .is_some_and(|spec| spec.cab_radio.is_some());
        if has_cab_radio {
            live_vehicles.insert(
                v.id,
                LiveVehicleCtx {
                    pos: v.chassis.pos,
                    knocked_out: v.damage.knocked_out,
                    has_cab_radio,
                    seats: v.seats.values().copied().collect(),
                },
            );
        }
    }

    // Prune knocked-out or despawned vehicle cab states.
    state
        .vehicle_radios
        .retain(|vid, _| live_vehicles.contains_key(vid));
    for (vid, lv) in &live_vehicles {
        if lv.knocked_out
            && let Some(vr) = state.vehicle_radios.get_mut(vid)
        {
            vr.power_on = false;
            vr.scanning = false;
            vr.scan_accum_s = 0.0;
            vr.scan_steps_taken = 0;
            vr.scan_operator = None;
        }
    }

    let mut live_players: Vec<LivePlayerCtx> = Vec::new();
    let mut live_entities: HashSet<Entity> = HashSet::new();
    let mut player_sessions: HashMap<Entity, PlayerSession> = HashMap::new();
    for (entity, owner, tf, occ, med, slots, selected) in &players {
        live_entities.insert(entity);
        player_sessions.insert(entity, owner.0);
        let life = med.map_or(LifeState::Alive, |m| m.0.life_state);
        let alive = life == LifeState::Alive;
        let not_dead = life != LifeState::Dead;
        let handheld_present = slots.is_some_and(|s| {
            player_has_equipment_by_data(s, &sim.custom_data, ITEM_ID_TACTICAL_RADIO)
        });
        let held_item =
            slots.and_then(|s| player_held_equipment_by_data(s, selected, &sim.custom_data));

        let enclosure_mult = occ.map_or(1.0, |o| {
            let spec_id = vehicle_spec_map.get(&o.vehicle_id).map(String::as_str);
            let spec = spec_id.and_then(|id| sim.catalog.get(id));
            let is_enclosed = spec
                .and_then(|s| s.seats.iter().find(|sd| sd.id == o.seat_id))
                .is_none_or(|sd| sd.is_enclosed);
            if !is_enclosed {
                1.0
            } else if let Some(cab) = spec.and_then(|s| s.cab_radio.as_ref()) {
                match cab.style {
                    CabRadioStyle::RuAnalogAmber => 0.85,
                    CabRadioStyle::UsaTacticalGreen => 0.78,
                }
            } else {
                0.55
            }
        });

        let pos = DVec3::new(tf.translation.x, tf.translation.y + 1.5, tf.translation.z);
        live_players.push(LivePlayerCtx {
            entity,
            net_id: player_network_id(owner.0) as u32,
            session: owner.0,
            pos,
            alive,
            not_dead,
            handheld_present,
            held_item,
            seated_vehicle_id: occ.map(|o| o.vehicle_id),
            enclosure_mult,
        });
    }

    // Remove disconnected players immediately (revokes UDP tokens and stops PTT/scanning).
    state.players.retain(|ent, _| live_entities.contains(ent));

    // Ensure every live player has an initialized RadioState + enforce Downed/Dead/missing-item cleanup.
    for lp in &live_players {
        ensure_player_entry(
            &mut state,
            lp.entity,
            lp.session,
            lp.alive,
            lp.not_dead,
            lp.handheld_present,
            Some(&mut sim.packets),
        );
        if let Some(pr) = state.players.get_mut(&lp.entity) {
            pr.handheld_present = lp.handheld_present;
            if !lp.handheld_present {
                pr.power_on = false;
                pr.ptt_active = false;
                pr.scanning = false;
                pr.scan_accum_s = 0.0;
                pr.scan_steps_taken = 0;
            }
            if !lp.alive {
                pr.ptt_active = false;
                pr.scanning = false;
                pr.scan_accum_s = 0.0;
                pr.scan_steps_taken = 0;
            }
            if !lp.not_dead {
                pr.udp_session_token = None;
            }
        }
    }

    // 2) Gather active emitters, stations, and active voice/test_tx carriers.
    let jammer_emitters = sim.jammers.active_emitters();
    let recent_udp_speakers = state
        .udp_handle
        .as_ref()
        .map(|h| h.recent_udp_tx_net_ids(RECENT_UDP_TX_WINDOW))
        .unwrap_or_default();

    let station_freqs: Vec<StationCarrier> = state
        .udp_handle
        .as_ref()
        .map(|h| {
            h.status()
                .stations
                .into_iter()
                .map(|s| StationCarrier {
                    freq_khz: s.freq_khz,
                })
                .collect()
        })
        .unwrap_or_else(|| {
            vec![StationCarrier {
                freq_khz: STATION_88_KHZ,
            }]
        });

    let occlusion_cache: RefCell<HashMap<(DVec3Key, DVec3Key), u32>> = RefCell::new(HashMap::new());
    let occ_ray = |a: DVec3, b: DVec3, max_hits: u32| -> u32 {
        count_solid_voxels_cached(
            &occlusion_cache,
            view.as_ref(),
            blocks,
            tick_broken,
            a,
            b,
            max_hits,
        )
    };

    let mut voice_carriers: Vec<VoiceCarrier> = Vec::new();
    for beacon in state.test_tx_beacons.values() {
        let j_tx = compute_radio_jamming(beacon.pos, beacon.freq_khz, &jammer_emitters, |a, b| {
            count_solid_voxels_ray(view.as_ref(), blocks, tick_broken, a, b, 10)
        });
        voice_carriers.push(VoiceCarrier {
            source_key: RadioSourceKey::Beacon(beacon.freq_khz),
            owner_entity: None,
            freq_khz: beacon.freq_khz,
            pos: beacon.pos,
            enclosure_mult: 1.0,
            j_tx,
        });
    }
    for lp in &live_players {
        let Some(pr) = state.players.get(&lp.entity) else {
            continue;
        };
        let is_tx = lp.alive
            && lp.handheld_present
            && pr.power_on
            && (pr.ptt_active || recent_udp_speakers.contains(&lp.net_id));
        if !is_tx {
            continue;
        }
        let j_tx = compute_radio_jamming(lp.pos, pr.freq_khz, &jammer_emitters, |a, b| {
            count_solid_voxels_ray(view.as_ref(), blocks, tick_broken, a, b, 10)
        });
        voice_carriers.push(VoiceCarrier {
            source_key: RadioSourceKey::Player(lp.net_id),
            owner_entity: Some(lp.entity),
            freq_khz: pr.freq_khz,
            pos: lp.pos,
            enclosure_mult: lp.enclosure_mult,
            j_tx,
        });
    }

    // 3) Advance SCAN timers at 4.0 MHz/s (+100 kHz every 25 ms = +200 kHz per 50 ms tick).
    for lp in &live_players {
        let Some(pr) = state.players.get_mut(&lp.entity) else {
            continue;
        };
        if !pr.scanning || !pr.power_on || !lp.alive || !lp.handheld_present {
            continue;
        }
        pr.scan_accum_s += FIXED_TICK_DT_S;
        let overhead = count_overhead_voxels(view.as_ref(), blocks, tick_broken, lp.pos, 5);
        let mut locked = false;
        let mut exhausted = false;

        while pr.scan_accum_s >= SCAN_STEP_INTERVAL_S - 1e-6 {
            pr.scan_accum_s -= SCAN_STEP_INTERVAL_S;
            pr.freq_khz = next_scan_freq_khz(pr.freq_khz);
            pr.scan_steps_taken = pr.scan_steps_taken.saturating_add(1);

            let best_q = max_carrier_signal_q_at_channel(
                lp.pos,
                pr.freq_khz,
                ReceiverKind::OwnHandheld,
                lp.enclosure_mult,
                overhead,
                Some(lp.entity),
                &station_freqs,
                &voice_carriers,
                &jammer_emitters,
                &occlusion_cache,
                view.as_ref(),
                blocks,
                tick_broken,
            );
            if best_q >= SCAN_LOCK_SIGNAL_Q {
                locked = true;
                break;
            }
            if pr.scan_steps_taken >= SCAN_FULL_SWEEP_STEPS {
                exhausted = true;
                break;
            }
        }

        if locked {
            pr.scanning = false;
            pr.scan_accum_s = 0.0;
            pr.scan_steps_taken = 0;
            send_sector0_to_player(
                &mut sim.packets,
                lp.session,
                &ServerMessage::RadioScanResult(RadioScanResultMsg {
                    target: DEVICE_HANDHELD,
                    state: SCAN_STATE_LOCKED,
                    current_freq_khz: pr.freq_khz,
                }),
            );
        } else if exhausted {
            pr.scanning = false;
            pr.scan_accum_s = 0.0;
            pr.scan_steps_taken = 0;
            send_sector0_to_player(
                &mut sim.packets,
                lp.session,
                &ServerMessage::RadioScanResult(RadioScanResultMsg {
                    target: DEVICE_HANDHELD,
                    state: SCAN_STATE_CANCELLED_OR_NOT_FOUND,
                    current_freq_khz: pr.freq_khz,
                }),
            );
        } else {
            send_sector0_to_player(
                &mut sim.packets,
                lp.session,
                &ServerMessage::RadioScanResult(RadioScanResultMsg {
                    target: DEVICE_HANDHELD,
                    state: SCAN_STATE_STEPPING,
                    current_freq_khz: pr.freq_khz,
                }),
            );
        }
    }

    for (vid, lv) in &live_vehicles {
        let Some(vr) = state.vehicle_radios.get_mut(vid) else {
            continue;
        };
        if !vr.scanning || !vr.power_on || lv.knocked_out {
            continue;
        }
        if lv.seats.is_empty() {
            vr.scanning = false;
            vr.scan_accum_s = 0.0;
            vr.scan_steps_taken = 0;
            vr.scan_operator = None;
            continue;
        }

        vr.scan_accum_s += FIXED_TICK_DT_S;
        let overhead = count_overhead_voxels(view.as_ref(), blocks, tick_broken, lv.pos, 5);
        let mut locked = false;
        let mut exhausted = false;

        while vr.scan_accum_s >= SCAN_STEP_INTERVAL_S - 1e-6 {
            vr.scan_accum_s -= SCAN_STEP_INTERVAL_S;
            vr.freq_khz = next_scan_freq_khz(vr.freq_khz);
            vr.scan_steps_taken = vr.scan_steps_taken.saturating_add(1);

            let best_q = max_carrier_signal_q_at_channel(
                lv.pos,
                vr.freq_khz,
                ReceiverKind::VehicleCab,
                1.0,
                overhead,
                None,
                &station_freqs,
                &voice_carriers,
                &jammer_emitters,
                &occlusion_cache,
                view.as_ref(),
                blocks,
                tick_broken,
            );
            if best_q >= SCAN_LOCK_SIGNAL_Q {
                locked = true;
                break;
            }
            if vr.scan_steps_taken >= SCAN_FULL_SWEEP_STEPS {
                exhausted = true;
                break;
            }
        }

        let scan_state = if locked {
            vr.scanning = false;
            vr.scan_accum_s = 0.0;
            vr.scan_steps_taken = 0;
            vr.scan_operator = None;
            SCAN_STATE_LOCKED
        } else if exhausted {
            vr.scanning = false;
            vr.scan_accum_s = 0.0;
            vr.scan_steps_taken = 0;
            vr.scan_operator = None;
            SCAN_STATE_CANCELLED_OR_NOT_FOUND
        } else {
            SCAN_STATE_STEPPING
        };

        let msg = ServerMessage::RadioScanResult(RadioScanResultMsg {
            target: DEVICE_VEHICLE,
            state: scan_state,
            current_freq_khz: vr.freq_khz,
        });
        for &seat_ent in &lv.seats {
            if let Some(&sess) = player_sessions.get(&seat_ent) {
                send_sector0_to_player(&mut sim.packets, sess, &msg);
            }
        }
    }

    // 4) Emit 10 Hz RadioSpectrumSnapshot (0x23) per active device.
    state.spectrum_accum_s += FIXED_TICK_DT_S;
    if state.spectrum_accum_s >= SPECTRUM_INTERVAL_S - 1e-5 {
        state.spectrum_accum_s -= SPECTRUM_INTERVAL_S;
        let all_jammers = sim.jammers.jammers();

        for lp in &live_players {
            let Some(pr) = state.players.get(&lp.entity) else {
                continue;
            };

            // 4a) device_kind = 0 (Handheld): peaks MUST ALWAYS BE EMPTY (`vec![]`)!
            if lp.handheld_present && pr.power_on {
                let overhead = count_overhead_voxels(view.as_ref(), blocks, tick_broken, lp.pos, 5);
                let mut snap = build_spectrum_snapshot(
                    DEVICE_HANDHELD,
                    lp.pos,
                    pr.freq_khz,
                    ReceiverKind::OwnHandheld,
                    lp.enclosure_mult,
                    overhead,
                    Some(lp.entity),
                    false, // ANTI-CHEAT: never include peaks for handheld
                    &station_freqs,
                    &voice_carriers,
                    &jammer_emitters,
                    &occlusion_cache,
                    view.as_ref(),
                    blocks,
                    tick_broken,
                );
                snap.peaks.clear();
                send_sector0_to_player(
                    &mut sim.packets,
                    lp.session,
                    &ServerMessage::RadioSpectrumSnapshot(snap),
                );
            }

            // 4b) device_kind = 1 (Seated Vehicle Cab Radio)
            if let Some(vid) = lp.seated_vehicle_id
                && let Some(lv) = live_vehicles.get(&vid)
                && !lv.knocked_out
                && lv.has_cab_radio
                && let Some(vr) = state.vehicle_radios.get(&vid)
                && vr.power_on
            {
                let overhead = count_overhead_voxels(view.as_ref(), blocks, tick_broken, lv.pos, 5);
                let snap = build_spectrum_snapshot(
                    DEVICE_VEHICLE,
                    lv.pos,
                    vr.freq_khz,
                    ReceiverKind::VehicleCab,
                    1.0,
                    overhead,
                    None,
                    true,
                    &station_freqs,
                    &voice_carriers,
                    &jammer_emitters,
                    &occlusion_cache,
                    view.as_ref(),
                    blocks,
                    tick_broken,
                );
                send_sector0_to_player(
                    &mut sim.packets,
                    lp.session,
                    &ServerMessage::RadioSpectrumSnapshot(snap),
                );
            }

            // 4c) device_kind = 2 (Held or Targeted EW Jammer in RF mode)
            let targeted_jammer =
                if lp.seated_vehicle_id.is_none() && lp.held_item == Some(ITEM_ID_EW_JAMMER_DOME) {
                    all_jammers.iter().find(|j| {
                        j.placement == PlacementMode::Carried && j.owner_entity == lp.entity
                    })
                } else {
                    all_jammers
                        .iter()
                        .filter(|j| {
                            j.placement != PlacementMode::Carried
                                && !j.just_destroyed
                                && j.hp > 0.0
                                && j.pos.distance(lp.pos) <= EW_CONFIG_MAX_DIST_M + 0.6
                        })
                        .min_by(|a, b| a.pos.distance(lp.pos).total_cmp(&b.pos.distance(lp.pos)))
                };

            if let Some(j) = targeted_jammer
                && matches!(j.mode, EwJamMode::RadioNarrow | EwJamMode::RadioWide)
            {
                let rx_kind = match j.placement {
                    PlacementMode::VehicleMounted => ReceiverKind::VehicleCab, // 1162.5 m
                    PlacementMode::Carried | PlacementMode::GroundDeployed => {
                        ReceiverKind::OwnHandheld // 750 m
                    }
                };
                let overhead = count_overhead_voxels(view.as_ref(), blocks, tick_broken, j.pos, 5);
                let snap = build_spectrum_snapshot(
                    DEVICE_JAMMER,
                    j.pos,
                    clamp_freq_khz(j.center_freq_khz),
                    rx_kind,
                    1.0,
                    overhead,
                    None,
                    true,
                    &station_freqs,
                    &voice_carriers,
                    &jammer_emitters,
                    &occlusion_cache,
                    view.as_ref(),
                    blocks,
                    tick_broken,
                );
                send_sector0_to_player(
                    &mut sim.packets,
                    lp.session,
                    &ServerMessage::RadioSpectrumSnapshot(snap),
                );
            }
        }
    }

    // 5) Build & send RadioStateSync (0x22) on change.
    let mut pending_syncs: Vec<(Entity, PlayerSession, RadioStateSyncMsg)> = Vec::new();
    for lp in &live_players {
        let Some(pr) = state.players.get(&lp.entity) else {
            continue;
        };

        let mut nearby_cabs: Vec<(bool, f64, VehicleRadioVisual)> = Vec::new();
        for (vid, lv) in &live_vehicles {
            if lv.knocked_out || !lv.has_cab_radio {
                continue;
            }
            let is_seated = lp.seated_vehicle_id == Some(*vid);
            let dist = lv.pos.distance(lp.pos);
            if !is_seated && dist > NEARBY_CAB_RANGE_M {
                continue;
            }
            let vr = state.vehicle_radios.get(vid).cloned().unwrap_or_default();
            nearby_cabs.push((
                is_seated,
                dist,
                VehicleRadioVisual {
                    vehicle_id: *vid,
                    power_on: vr.power_on,
                    freq_khz: vr.freq_khz,
                    vol_01: vr.vol,
                    scanning: vr.scanning,
                },
            ));
        }
        nearby_cabs.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.total_cmp(&b.1)));
        nearby_cabs.truncate(MAX_NEARBY_VEHICLE_RADIOS);

        let mut peers: Vec<(f64, PeerRadioVisual)> = Vec::new();
        for other in &live_players {
            if other.entity == lp.entity || !other.not_dead {
                continue;
            }
            let dist = other.pos.distance(lp.pos);
            if dist > NEARBY_PEER_RANGE_M {
                continue;
            }
            let Some(other_pr) = state.players.get(&other.entity) else {
                continue;
            };
            let radio_power = other.handheld_present && other_pr.power_on;
            let tx_active = other.alive
                && radio_power
                && (other_pr.ptt_active || recent_udp_speakers.contains(&other.net_id));
            peers.push((
                dist,
                PeerRadioVisual {
                    entity_id: other.net_id,
                    radio_held: other.held_item == Some(ITEM_ID_TACTICAL_RADIO),
                    radio_power,
                    handheld_vol_u8: (other_pr.vol.clamp(0.0, 1.0) * 255.0).round() as u8,
                    tx_active,
                    jammer_held: other.held_item == Some(ITEM_ID_EW_JAMMER_DOME),
                },
            ));
        }
        peers.sort_by(|a, b| a.0.total_cmp(&b.0));
        peers.truncate(MAX_PEER_RADIO_VISUALS);

        let msg = RadioStateSyncMsg {
            handheld_present: lp.handheld_present,
            handheld_power: pr.power_on && lp.handheld_present,
            handheld_freq_khz: pr.freq_khz,
            handheld_vol: pr.vol,
            handheld_squelch: pr.squelch_on,
            handheld_tx: pr.ptt_active && lp.alive && lp.handheld_present && pr.power_on,
            handheld_scanning: pr.scanning,
            nearby_vehicle_radios: nearby_cabs.into_iter().map(|(_, _, v)| v).collect(),
            active_peers_tx: peers.into_iter().map(|(_, p)| p).collect(),
        };
        if pr.last_state_sync.as_ref() != Some(&msg) {
            pending_syncs.push((lp.entity, lp.session, msg));
        }
    }
    for (ent, sess, msg) in pending_syncs {
        send_sector0_to_player(
            &mut sim.packets,
            sess,
            &ServerMessage::RadioStateSync(msg.clone()),
        );
        if let Some(pr) = state.players.get_mut(&ent) {
            pr.last_state_sync = Some(msg);
        }
    }

    // 6) Publish RadioRoutingSnapshot to the UDP relay runtime.
    if state.udp_handle.is_some() {
        let mut snap_players = Vec::with_capacity(live_players.len());
        for lp in &live_players {
            let Some(pr) = state.players.get(&lp.entity) else {
                continue;
            };
            let Some(token) = pr.udp_session_token else {
                continue;
            };
            let overhead = count_overhead_voxels(view.as_ref(), blocks, tick_broken, lp.pos, 5);
            let j_rx = compute_radio_jamming(lp.pos, pr.freq_khz, &jammer_emitters, |a, b| {
                occ_ray(a, b, 10)
            });
            let j_tx = voice_carriers
                .iter()
                .find(|v| v.source_key == RadioSourceKey::Player(lp.net_id))
                .map_or(j_rx, |v| v.j_tx);
            snap_players.push(PlayerRoutingSnapshot {
                entity: lp.entity,
                net_id: lp.net_id,
                session_token: token,
                stream_id: pr.udp_stream_id,
                pos: lp.pos,
                alive: lp.alive,
                can_receive: lp.not_dead,
                handheld_present: lp.handheld_present,
                handheld_power: pr.power_on,
                handheld_freq_khz: pr.freq_khz,
                handheld_vol: pr.vol,
                handheld_squelch: pr.squelch_on,
                ptt_active: pr.ptt_active,
                enclosure_mult: lp.enclosure_mult,
                seated_vehicle_id: lp.seated_vehicle_id,
                overhead_voxels: overhead,
                j_rx_handheld: j_rx,
                j_tx,
            });
        }

        let mut snap_cabs = Vec::new();
        for (vid, lv) in &live_vehicles {
            if lv.knocked_out || !lv.has_cab_radio {
                continue;
            }
            let Some(vr) = state.vehicle_radios.get(vid) else {
                continue;
            };
            if !vr.power_on {
                continue;
            }
            let overhead = count_overhead_voxels(view.as_ref(), blocks, tick_broken, lv.pos, 5);
            let j_rx = compute_radio_jamming(lv.pos, vr.freq_khz, &jammer_emitters, |a, b| {
                occ_ray(a, b, 10)
            });
            snap_cabs.push(VehicleCabRoutingSnapshot {
                vehicle_id: *vid,
                pos: lv.pos,
                freq_khz: vr.freq_khz,
                vol: vr.vol,
                overhead_voxels: overhead,
                j_rx,
            });
        }

        let snap_beacons: Vec<TestTxBeaconSnapshot> = state
            .test_tx_beacons
            .values()
            .map(|b| {
                let j_tx = voice_carriers
                    .iter()
                    .find(|v| v.source_key == RadioSourceKey::Beacon(b.freq_khz))
                    .map_or(0.0, |v| v.j_tx);
                TestTxBeaconSnapshot {
                    freq_khz: b.freq_khz,
                    stream_id: b.stream_id,
                    pos: b.pos,
                    j_tx,
                }
            })
            .collect();

        let mut pair_solid_voxels: HashMap<(RadioSourceKey, RadioSinkPosKey), u32> = HashMap::new();
        for vc in &voice_carriers {
            for p in &snap_players {
                if !should_trace_player_radio_pair(vc, p) {
                    continue;
                }
                let key = (vc.source_key, RadioSinkPosKey::Player(p.net_id));
                let hits = resolve_cached_pair_occlusion(
                    &mut state.pair_occ_cache,
                    key,
                    vc.pos,
                    p.pos,
                    sim_tick,
                    |a, b| occ_ray(a, b, 16),
                );
                pair_solid_voxels.insert(key, hits);
            }
            for cab in &snap_cabs {
                if !should_trace_cab_radio_pair(vc, cab) {
                    continue;
                }
                let key = (vc.source_key, RadioSinkPosKey::Vehicle(cab.vehicle_id));
                let hits = resolve_cached_pair_occlusion(
                    &mut state.pair_occ_cache,
                    key,
                    vc.pos,
                    cab.pos,
                    sim_tick,
                    |a, b| occ_ray(a, b, 16),
                );
                pair_solid_voxels.insert(key, hits);
            }
        }
        if voice_carriers.is_empty() {
            state.pair_occ_cache.clear();
        } else {
            state.pair_occ_cache.retain(|_, entry| {
                sim_tick.wrapping_sub(entry.last_tick) <= RADIO_OCC_CACHE_TTL_TICKS
            });
        }

        if let Some(handle) = state.udp_handle.as_ref() {
            handle.update_routing_snapshot(RadioRoutingSnapshot {
                players: snap_players,
                vehicle_cabs: snap_cabs,
                test_tx_beacons: snap_beacons,
                pair_solid_voxels,
            });
        }
    }
}

fn should_trace_player_radio_pair(vc: &VoiceCarrier, p: &PlayerRoutingSnapshot) -> bool {
    if vc.owner_entity == Some(p.entity) {
        return false;
    }
    if !p.handheld_present
        || !p.handheld_power
        || (!p.can_receive && !(p.alive && p.handheld_vol > 0.35))
    {
        return false;
    }
    if p.handheld_freq_khz.abs_diff(vc.freq_khz) > RADIO_BAND_HALF_WIDTH_KHZ {
        return false;
    }
    vc.pos.is_finite()
        && p.pos.is_finite()
        && p.pos.distance_squared(vc.pos) <= RADIO_OCCLUSION_MAX_DIST_SQ
}

fn should_trace_cab_radio_pair(vc: &VoiceCarrier, cab: &VehicleCabRoutingSnapshot) -> bool {
    if cab.freq_khz.abs_diff(vc.freq_khz) > RADIO_BAND_HALF_WIDTH_KHZ {
        return false;
    }
    vc.pos.is_finite()
        && cab.pos.is_finite()
        && cab.pos.distance_squared(vc.pos) <= RADIO_OCCLUSION_MAX_DIST_SQ
}

fn radio_pair_stagger(key: (RadioSourceKey, RadioSinkPosKey)) -> u32 {
    let a = match key.0 {
        RadioSourceKey::Player(id) => id.wrapping_mul(0x9E37_79B9) ^ 0x1357_9BDF,
        RadioSourceKey::Beacon(freq) => freq.wrapping_mul(0x85EB_CA6B) ^ 0x2468_ACE0,
    };
    let b = match key.1 {
        RadioSinkPosKey::Player(id) => id.wrapping_mul(0xC2B2_AE35),
        RadioSinkPosKey::Vehicle(id) => id.wrapping_mul(0x27D4_EB2F) ^ 0x5555_AAAA,
    };
    let mut h = a ^ b.rotate_left(13);
    h ^= h >> 16;
    h = h.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    h % RADIO_OCC_REFRESH_TICKS
}

fn resolve_cached_pair_occlusion(
    cache: &mut HashMap<(RadioSourceKey, RadioSinkPosKey), CachedPairOcclusion>,
    key: (RadioSourceKey, RadioSinkPosKey),
    src_pos: DVec3,
    dst_pos: DVec3,
    sim_tick: u32,
    trace_fn: impl FnOnce(DVec3, DVec3) -> u32,
) -> u32 {
    if let Some(entry) = cache.get(&key) {
        let moved = entry.src_pos.distance_squared(src_pos) > RADIO_OCC_MOVE_INVALIDATE_SQ
            || entry.dst_pos.distance_squared(dst_pos) > RADIO_OCC_MOVE_INVALIDATE_SQ;
        let age = sim_tick.wrapping_sub(entry.last_tick);
        let stagger = radio_pair_stagger(key);
        let periodic_due = age >= RADIO_OCC_REFRESH_TICKS
            || (age >= 1 && sim_tick.wrapping_add(stagger).is_multiple_of(RADIO_OCC_REFRESH_TICKS));
        if !moved && !periodic_due {
            return entry.solid_voxels;
        }
    }
    let hits = trace_fn(src_pos, dst_pos);
    cache.insert(
        key,
        CachedPairOcclusion {
            src_pos,
            dst_pos,
            solid_voxels: hits,
            last_tick: sim_tick,
        },
    );
    hits
}

fn next_scan_freq_khz(freq_khz: u32) -> u32 {
    let next = freq_khz.saturating_add(FREQ_STEP_KHZ);
    if next > FREQ_MAX_KHZ {
        FREQ_MIN_KHZ
    } else {
        next
    }
}

#[allow(clippy::too_many_arguments)]
fn max_carrier_signal_q_at_channel(
    rx_pos: DVec3,
    rx_freq_khz: u32,
    rx_kind: ReceiverKind,
    rx_enc: f32,
    rx_overhead: u32,
    self_entity: Option<Entity>,
    stations: &[StationCarrier],
    voice_carriers: &[VoiceCarrier],
    jammers: &[JammerEmitter],
    occ_cache: &RefCell<HashMap<(DVec3Key, DVec3Key), u32>>,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
) -> f32 {
    let j_rx = compute_radio_jamming(rx_pos, rx_freq_khz, jammers, |a, b| {
        count_solid_voxels_cached(occ_cache, view, blocks, tick_broken, a, b, 10)
    });
    let mut best_q = 0.0_f32;

    for st in stations {
        if rx_freq_khz.abs_diff(st.freq_khz) > SCAN_CARRIER_HALF_WINDOW_KHZ {
            continue;
        }
        let s = compute_station_signal(rx_overhead);
        let (_, tune_gain) = detune_response(rx_freq_khz, st.freq_khz);
        let (q, _) = compute_link_quality(s, tune_gain, j_rx);
        best_q = best_q.max(q);
    }

    for vc in voice_carriers {
        if self_entity.is_some() && vc.owner_entity == self_entity {
            continue;
        }
        if rx_freq_khz.abs_diff(vc.freq_khz) > SCAN_CARRIER_HALF_WINDOW_KHZ {
            continue;
        }
        let solid =
            count_solid_voxels_cached(occ_cache, view, blocks, tick_broken, vc.pos, rx_pos, 16);
        let enc = (rx_enc * vc.enclosure_mult).clamp(0.0, 1.0);
        let s = compute_voice_signal(vc.pos, rx_pos, rx_kind, enc, solid);
        if s <= 0.01 {
            continue;
        }
        let (_, tune_gain) = detune_response(rx_freq_khz, vc.freq_khz);
        let j_eff = j_rx.max(0.75 * vc.j_tx);
        let (q, _) = compute_link_quality(s, tune_gain, j_eff);
        best_q = best_q.max(q);
    }
    best_q
}

#[allow(clippy::too_many_arguments)]
fn build_spectrum_snapshot(
    device_kind: u8,
    rx_pos: DVec3,
    rx_freq_khz: u32,
    rx_kind_phys: ReceiverKind,
    rx_enc: f32,
    rx_overhead: u32,
    self_entity: Option<Entity>,
    include_peaks: bool,
    stations: &[StationCarrier],
    voice_carriers: &[VoiceCarrier],
    jammers: &[JammerEmitter],
    occ_cache: &RefCell<HashMap<(DVec3Key, DVec3Key), u32>>,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
) -> RadioSpectrumSnapshotMsg {
    let j_rx = compute_radio_jamming(rx_pos, rx_freq_khz, jammers, |a, b| {
        count_solid_voxels_cached(occ_cache, view, blocks, tick_broken, a, b, 10)
    });

    let mut best_q = 0.0_f32;
    let mut best_s = 0.0_f32;
    let mut best_detune = 0.0_f32;
    let mut best_jam = (j_rx / (j_rx + 2.4)).clamp(0.0, 1.0);
    let mut best_rx_kind = RX_KIND_NONE;

    let mut peak_map: HashMap<u32, (u8, u8)> = HashMap::new();

    for st in stations {
        let s = compute_station_signal(rx_overhead);
        if include_peaks {
            let su8 = unit_to_u8(s);
            if su8 > 0 {
                peak_map
                    .entry(st.freq_khz)
                    .and_modify(|entry| {
                        if su8 > entry.0 {
                            *entry = (su8, RX_KIND_STATION);
                        }
                    })
                    .or_insert((su8, RX_KIND_STATION));
            }
        }
        if rx_freq_khz.abs_diff(st.freq_khz) <= 240 {
            let (detune, tune_gain) = detune_response(rx_freq_khz, st.freq_khz);
            let (q, jam) = compute_link_quality(s, tune_gain, j_rx);
            let eff_s = s * tune_gain;
            if q > best_q || (q == best_q && eff_s > best_s) {
                best_q = q;
                best_s = eff_s;
                best_detune = detune;
                best_jam = jam;
                best_rx_kind = RX_KIND_STATION;
            }
        }
    }

    for vc in voice_carriers {
        if self_entity.is_some() && vc.owner_entity == self_entity {
            continue;
        }
        if !include_peaks && rx_freq_khz.abs_diff(vc.freq_khz) > RADIO_BAND_HALF_WIDTH_KHZ {
            continue;
        }
        let solid =
            count_solid_voxels_cached(occ_cache, view, blocks, tick_broken, vc.pos, rx_pos, 16);
        let enc = (rx_enc * vc.enclosure_mult).clamp(0.0, 1.0);
        let s = compute_voice_signal(vc.pos, rx_pos, rx_kind_phys, enc, solid);
        if s <= 0.01 {
            continue;
        }
        if include_peaks {
            let su8 = unit_to_u8(s);
            if su8 > 0 {
                peak_map
                    .entry(vc.freq_khz)
                    .and_modify(|entry| {
                        if su8 > entry.0 {
                            *entry = (su8, RX_KIND_VOICE);
                        }
                    })
                    .or_insert((su8, RX_KIND_VOICE));
            }
        }
        if rx_freq_khz.abs_diff(vc.freq_khz) <= 240 {
            let (detune, tune_gain) = detune_response(rx_freq_khz, vc.freq_khz);
            let j_eff = j_rx.max(0.75 * vc.j_tx);
            let (q, jam) = compute_link_quality(s, tune_gain, j_eff);
            let eff_s = s * tune_gain;
            if q > best_q || (q == best_q && eff_s > best_s) {
                best_q = q;
                best_s = eff_s;
                best_detune = detune;
                best_jam = jam;
                best_rx_kind = RX_KIND_VOICE;
            }
        }
    }

    // ANTI-CHEAT INVARIANT: device_kind == 0 (Handheld) MUST NEVER emit spectrum peaks.
    let peaks = if include_peaks && device_kind != DEVICE_HANDHELD {
        let mut list: Vec<SpectrumPeak> = peak_map
            .into_iter()
            .map(|(freq_khz, (strength_u8, kind))| SpectrumPeak {
                freq_khz,
                strength_u8,
                kind,
            })
            .collect();
        list.sort_by(|a, b| {
            b.strength_u8
                .cmp(&a.strength_u8)
                .then_with(|| a.freq_khz.cmp(&b.freq_khz))
        });
        list.truncate(MAX_SPECTRUM_PEAKS);
        list
    } else {
        Vec::new()
    };

    let mut jammed_bands: Vec<JammedBand> = jammers
        .iter()
        .filter(|j| j.active && matches!(j.mode, EwJamMode::RadioNarrow | EwJamMode::RadioWide))
        .filter_map(|j| {
            let j_at_center = compute_radio_jamming(rx_pos, j.center_freq_khz, &[*j], |a, b| {
                count_solid_voxels_cached(occ_cache, view, blocks, tick_broken, a, b, 10)
            });
            let intensity_01 = (j_at_center / (j_at_center + 2.4)).clamp(0.0, 1.0);
            let intensity_u8 = unit_to_u8(intensity_01);
            (intensity_u8 > 0).then_some(JammedBand {
                center_khz: clamp_freq_khz(j.center_freq_khz),
                half_bw_khz: j.half_bw_khz,
                intensity_u8,
            })
        })
        .collect();
    jammed_bands.sort_by_key(|a| std::cmp::Reverse(a.intensity_u8));
    jammed_bands.truncate(MAX_JAMMED_BANDS);

    RadioSpectrumSnapshotMsg {
        device_kind,
        signal_q: sanitize_unit(best_q),
        detune_01: sanitize_unit(best_detune),
        jammer_01: sanitize_unit(best_jam),
        rx_kind: best_rx_kind,
        peaks,
        jammed_bands,
    }
}

fn sanitize_unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn unit_to_u8(v: f32) -> u8 {
    (sanitize_unit(v) * 255.0).round() as u8
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct DVec3Key([i64; 3]);

impl From<DVec3> for DVec3Key {
    fn from(v: DVec3) -> Self {
        Self([
            (v.x * 4.0).round() as i64,
            (v.y * 4.0).round() as i64,
            (v.z * 4.0).round() as i64,
        ])
    }
}

fn count_solid_voxels_cached(
    cache: &RefCell<HashMap<(DVec3Key, DVec3Key), u32>>,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
    a: DVec3,
    b: DVec3,
    max_hits: u32,
) -> u32 {
    let ka = DVec3Key::from(a);
    let kb = DVec3Key::from(b);
    let key = if ka <= kb { (ka, kb) } else { (kb, ka) };
    if let Ok(guard) = cache.try_borrow()
        && let Some(&cached) = guard.get(&key)
    {
        return cached.min(max_hits);
    }
    let hits = count_solid_voxels_ray(view, blocks, tick_broken, a, b, max_hits);
    if let Ok(mut guard) = cache.try_borrow_mut() {
        guard.insert(key, hits);
    }
    hits.min(max_hits)
}

fn count_solid_voxels_ray(
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
    from: DVec3,
    to: DVec3,
    max_hits: u32,
) -> u32 {
    let (Some(view), Some(blocks)) = (view, blocks) else {
        return 0;
    };
    if !from.is_finite() || !to.is_finite() || max_hits == 0 {
        return 0;
    }
    let delta = to - from;
    let total_dist = delta.length();
    if !total_dist.is_finite() || total_dist <= 0.6 {
        return 0;
    }
    let dir = delta / total_dist;
    let mut cursor = from + dir * 0.25;
    let end = to - dir * 0.25;
    let mut hits = 0_u32;

    for _ in 0..max_hits {
        let rem = (end - cursor).dot(dir);
        if !rem.is_finite() || rem <= 0.05 {
            break;
        }
        let Some(hit) = raycast_voxels(view, blocks, Some(tick_broken), cursor, dir, rem) else {
            break;
        };
        hits += 1;
        if hits >= max_hits {
            break;
        }
        cursor = hit.pos + dir * 1.0;
    }
    hits
}

fn count_overhead_voxels(
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
    pos: DVec3,
    max_hits: u32,
) -> u32 {
    let (Some(view), Some(blocks)) = (view, blocks) else {
        return 0;
    };
    if !pos.is_finite() || max_hits == 0 {
        return 0;
    }
    let bx = pos.x.floor() as i32;
    let bz = pos.z.floor() as i32;
    let start_y = (pos.y + 0.4).floor() as i32;
    let mut hits = 0_u32;
    for dy in 0..32_i32 {
        if is_block_solid(view, blocks, Some(tick_broken), bx, start_y + dy, bz) {
            hits += 1;
            if hits >= max_hits {
                break;
            }
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_app::SubApp;
    use mcrs_minecraft_engine_world::world::sub_app::{DimensionLabel, DimensionPlugins};
    use mcrs_minecraft_resource::{ResourceKeyBuf, rl};
    use sector0_radio::UdpPacketKind;
    use sector0_radio::udp_wire::{UdpAudioPacket, decode_udp, encode_udp};
    use std::net::UdpSocket;
    use std::time::Instant;

    #[test]
    fn radio_dimensions_share_a_port_but_never_mix_their_audio() {
        let mut host = App::new();
        host.add_plugins(Sector0RadioPlugin);
        let plugins = host.world().resource::<DimensionPlugins>();
        let dimension = |id| {
            let mut app = SubApp::new();
            app.insert_resource(DimensionLabel(Entity::from_raw_u32(id).unwrap()));
            plugins.build(
                &ResourceKeyBuf::from_location(rl!("minecraft:overworld").into()),
                &mut app,
            );
            app
        };
        let first = dimension(1);
        let second = dimension(2);
        let a = first
            .world()
            .resource::<RadioServerState>()
            .udp_handle()
            .unwrap();
        let b = second
            .world()
            .resource::<RadioServerState>()
            .udp_handle()
            .unwrap();
        assert_eq!(a.udp_port(), b.udp_port());
        let radio = |token, stream| RadioRoutingSnapshot {
            players: vec![PlayerRoutingSnapshot {
                entity: Entity::from_raw_u32(7).unwrap(),
                net_id: 7,
                session_token: token,
                stream_id: stream + 1,
                pos: DVec3::ZERO,
                alive: true,
                can_receive: true,
                handheld_present: true,
                handheld_power: true,
                handheld_freq_khz: 47_300,
                handheld_vol: 0.75,
                handheld_squelch: true,
                ptt_active: false,
                enclosure_mult: 1.0,
                seated_vehicle_id: None,
                overhead_voxels: 0,
                j_rx_handheld: 0.0,
                j_tx: 0.0,
            }],
            test_tx_beacons: vec![TestTxBeaconSnapshot {
                freq_khz: 47_300,
                stream_id: stream,
                pos: DVec3::X,
                j_tx: 0.0,
            }],
            ..Default::default()
        };
        a.update_routing_snapshot(radio(123, 10_000));
        b.update_routing_snapshot(radio(456, 20_000));
        let wait_for = |count| {
            let until = Instant::now() + Duration::from_secs(2);
            while a.status().active_sessions != count && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(a.status().active_sessions, count);
        };
        wait_for(2);
        for (token, stream) in [(123, 10_000), (456, 20_000)] {
            let client = UdpSocket::bind("127.0.0.1:0").unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let packet = UdpAudioPacket {
                packet_kind: UdpPacketKind::KeepAlive,
                session_token: token,
                seq: 1,
                stream_id: 0,
                freq_khz: 47_300,
                signal_q_u8: 0,
                detune_u8: 0,
                jammer_u8: 0,
                source_flags: 0,
                receiver_kind: ReceiverKind::OwnHandheld,
                adpcm_step_index: 0,
                adpcm_predictor: 0,
                receiver_id: 0,
                adpcm_payload: None,
            };
            client
                .send_to(&encode_udp(&packet).unwrap(), ("127.0.0.1", a.udp_port()))
                .unwrap();
            let mut data = [0; 512];
            for _ in 0..3 {
                let (size, _) = client.recv_from(&mut data).unwrap();
                let rx = decode_udp(&data[..size]).unwrap();
                assert_eq!((rx.session_token, rx.stream_id), (token, stream));
            }
        }
        drop(second);
        wait_for(1);
    }

    #[test]
    fn pair_filter_skips_off_missing_and_out_of_band_radios_before_raycast() {
        let tx_entity = Entity::from_raw_u32(10).unwrap();
        let rx_entity = Entity::from_raw_u32(11).unwrap();
        let vc = VoiceCarrier {
            source_key: RadioSourceKey::Player(10),
            owner_entity: Some(tx_entity),
            freq_khz: 47_300,
            pos: DVec3::new(0.0, 1.5, 0.0),
            enclosure_mult: 1.0,
            j_tx: 0.0,
        };
        let make_rx = |entity, present, power, freq_khz, x| PlayerRoutingSnapshot {
            entity,
            net_id: 11,
            session_token: 1,
            stream_id: 100,
            pos: DVec3::new(x, 1.5, 0.0),
            alive: true,
            can_receive: true,
            handheld_present: present,
            handheld_power: power,
            handheld_freq_khz: freq_khz,
            handheld_vol: 0.8,
            handheld_squelch: true,
            ptt_active: false,
            enclosure_mult: 1.0,
            seated_vehicle_id: None,
            overhead_voxels: 0,
            j_rx_handheld: 0.0,
            j_tx: 0.0,
        };

        assert!(!should_trace_player_radio_pair(&vc, &make_rx(tx_entity, true, true, 47_300, 0.0)));
        assert!(!should_trace_player_radio_pair(&vc, &make_rx(rx_entity, false, true, 47_300, 100.0)));
        assert!(!should_trace_player_radio_pair(&vc, &make_rx(rx_entity, true, false, 47_300, 100.0)));
        assert!(!should_trace_player_radio_pair(&vc, &make_rx(rx_entity, true, true, 47_600, 100.0)));
        assert!(!should_trace_player_radio_pair(&vc, &make_rx(rx_entity, true, true, 47_300, 1_300.0)));
        assert!(should_trace_player_radio_pair(&vc, &make_rx(rx_entity, true, true, 47_540, 1_200.0)));

        let cab_far_freq = VehicleCabRoutingSnapshot {
            vehicle_id: 1,
            pos: DVec3::new(200.0, 1.5, 0.0),
            freq_khz: 48_000,
            vol: 0.8,
            overhead_voxels: 0,
            j_rx: 0.0,
        };
        assert!(!should_trace_cab_radio_pair(&vc, &cab_far_freq));
        let cab_in_band = VehicleCabRoutingSnapshot {
            freq_khz: 47_400,
            ..cab_far_freq
        };
        assert!(should_trace_cab_radio_pair(&vc, &cab_in_band));
    }

    #[test]
    fn pair_occlusion_cache_throttles_and_invalidates_on_movement() {
        let mut cache: HashMap<(RadioSourceKey, RadioSinkPosKey), CachedPairOcclusion> =
            HashMap::new();
        let key = (RadioSourceKey::Player(1), RadioSinkPosKey::Player(2));
        let src = DVec3::new(0.0, 1.5, 0.0);
        let mut dst = DVec3::new(100.0, 1.5, 0.0);
        let mut rays = 0_u32;

        // First call traces once and caches.
        let hits0 = resolve_cached_pair_occlusion(&mut cache, key, src, dst, 1, |_, _| {
            rays += 1;
            3
        });
        assert_eq!(hits0, 3);
        assert_eq!(rays, 1);

        // Over 16 ticks (~0.8 s) with stationary endpoints, throttled to ~2.5 Hz (<= 3 rays, far below 16).
        for tick in 2..=17_u32 {
            let h = resolve_cached_pair_occlusion(&mut cache, key, src, dst, tick, |_, _| {
                rays += 1;
                3
            });
            assert_eq!(h, 3);
        }
        assert!(
            rays <= 4,
            "expected throttled occlusion rays (<= 4 over 17 ticks), got {rays}"
        );

        // Moving endpoint by > 2.0 m invalidates cache immediately on the very next tick.
        let rays_before_move = rays;
        dst.x += 2.5;
        let hits_moved = resolve_cached_pair_occlusion(&mut cache, key, src, dst, 18, |_, _| {
            rays += 1;
            7
        });
        assert_eq!(hits_moved, 7);
        assert_eq!(rays, rays_before_move + 1);
    }
}
