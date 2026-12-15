use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::net::{SocketAddr, UdpSocket as StdUdpSocket};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use bevy_ecs::entity::Entity;
use glam::DVec3;
use rand::Rng;
use sector0_radio::adpcm::{ImaAdpcmState, encode_frame_640};
use sector0_radio::jamming::compute_link_quality;
use sector0_radio::propagation::{compute_station_signal, compute_voice_signal, detune_response};
use sector0_radio::station::{BeaconGenerator, NonRepeatingShuffler};
use sector0_radio::udp_wire::{
    SOURCE_FLAG_HANDHELD_VOICE, SOURCE_FLAG_PTT_END_EDGE, SOURCE_FLAG_PTT_START_EDGE,
    UdpAudioPacket, decode_udp, encode_udp,
};
use sector0_radio::{
    ADPCM_FRAME_BYTES, AUDIO_FRAME_MS, AUDIO_FRAME_SAMPLES, AUDIO_SAMPLE_RATE_HZ,
    MAX_UDP_AUDIO_PACKET, ReceiverKind, STATION_88_KHZ, UdpPacketKind, is_valid_freq_khz,
};
use symphonia::core::audio::{SampleBuffer, SignalSpec};
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use tokio::net::UdpSocket as TokioUdpSocket;
use tokio::sync::{mpsc, oneshot, watch};

pub const DEFAULT_RADIO_UDP_PORT: u16 = 25565;
pub const DEFAULT_RADIO_STATIONS_DIR: &str = "./radio_stations";
pub const MAX_UDP_PKTS_PER_SEC: u32 = 35;
pub const MAX_TX_QUEUE_FRAMES: usize = 35;
pub const MAX_TRANSMITTERS_PER_SINK: usize = 3;
const CARRIER_GAP_FRAMES: usize = 20; // 20 * 40 ms = 0.8 s
const MAX_STATION_TRACK_SAMPLES: usize = AUDIO_SAMPLE_RATE_HZ as usize * 60 * 30;
// -4.1 dBFS peak headroom avoids 4-bit IMA-ADPCM slope-overload crunch on dense music mixes.
const STATION_PEAK_NORMALIZE_SCALE: f32 = 0.62;
const PEER_IDLE_TIMEOUT: Duration = Duration::from_secs(20);
const JAMMER_NOISE_STREAM_ID: u32 = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StationStatus {
    pub freq_khz: u32,
    pub stream_id: u32,
    pub track_count: usize,
    pub using_beacon: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RadioUdpStatus {
    pub udp_port: u16,
    pub stations_dir: PathBuf,
    pub stations: Vec<StationStatus>,
    pub active_sessions: usize,
    pub bound_clients: usize,
}

#[derive(Debug, Clone)]
pub struct PlayerRoutingSnapshot {
    pub entity: Entity,
    pub net_id: u32,
    pub session_token: u64,
    pub stream_id: u32,
    pub pos: DVec3,
    pub alive: bool,
    pub can_receive: bool,
    pub handheld_present: bool,
    pub handheld_power: bool,
    pub handheld_freq_khz: u32,
    pub handheld_vol: f32,
    pub handheld_squelch: bool,
    pub ptt_active: bool,
    pub enclosure_mult: f32,
    pub seated_vehicle_id: Option<u32>,
    pub overhead_voxels: u32,
    pub j_rx_handheld: f32,
    pub j_tx: f32,
}

#[derive(Debug, Clone)]
pub struct VehicleCabRoutingSnapshot {
    pub vehicle_id: u32,
    pub pos: DVec3,
    pub freq_khz: u32,
    pub vol: f32,
    pub overhead_voxels: u32,
    pub j_rx: f32,
}

#[derive(Debug, Clone)]
pub struct TestTxBeaconSnapshot {
    pub freq_khz: u32,
    pub stream_id: u32,
    pub pos: DVec3,
    pub j_tx: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RadioSourceKey {
    Player(u32),
    Beacon(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RadioSinkPosKey {
    Player(u32),
    Vehicle(u32),
}

#[derive(Debug, Clone, Default)]
pub struct RadioRoutingSnapshot {
    pub players: Vec<PlayerRoutingSnapshot>,
    pub vehicle_cabs: Vec<VehicleCabRoutingSnapshot>,
    pub test_tx_beacons: Vec<TestTxBeaconSnapshot>,
    pub pair_solid_voxels: HashMap<(RadioSourceKey, RadioSinkPosKey), u32>,
}

struct ReloadRequest {
    reply: Option<std::sync::mpsc::SyncSender<Result<Vec<StationStatus>, String>>>,
}

#[derive(Debug, Clone)]
struct SharedMetrics {
    stations: Vec<StationStatus>,
    active_sessions: usize,
    bound_clients: usize,
}

type DimensionRoutes = HashMap<Entity, Arc<RadioRoutingSnapshot>>;
type RecentTransmissions = Arc<Mutex<HashMap<(Entity, u32), Instant>>>;

pub struct RadioUdpHandle {
    dimension: Entity,
    shared: Arc<RadioUdpRuntime>,
}

struct RadioUdpRuntime {
    udp_port: u16,
    stations_dir: PathBuf,
    routing_tx: watch::Sender<DimensionRoutes>,
    reload_tx: mpsc::UnboundedSender<ReloadRequest>,
    metrics: Arc<RwLock<SharedMetrics>>,
    recent_tx: RecentTransmissions,
    shutdown_tx: watch::Sender<bool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for RadioUdpHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RadioUdpHandle")
            .field("dimension", &self.dimension)
            .field("udp_port", &self.shared.udp_port)
            .field("stations_dir", &self.shared.stations_dir)
            .finish()
    }
}

impl Drop for RadioUdpHandle {
    fn drop(&mut self) {
        self.shared.routing_tx.send_modify(|routes| {
            routes.remove(&self.dimension);
        });
    }
}

impl Drop for RadioUdpRuntime {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl RadioUdpHandle {
    pub(crate) fn for_dimension(&self, dimension: Entity) -> Self {
        Self {
            dimension,
            shared: Arc::clone(&self.shared),
        }
    }

    pub fn udp_port(&self) -> u16 {
        self.shared.udp_port
    }

    pub fn update_routing_snapshot(&self, snapshot: RadioRoutingSnapshot) {
        self.shared.routing_tx.send_modify(|routes| {
            routes.insert(self.dimension, Arc::new(snapshot));
        });
    }

    pub fn trigger_reload(&self) {
        let _ = self.shared.reload_tx.send(ReloadRequest { reply: None });
    }

    pub fn reload_blocking(&self) -> Result<Vec<StationStatus>, String> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        self.shared
            .reload_tx
            .send(ReloadRequest { reply: Some(tx) })
            .map_err(|_| "radio runtime stopped".to_owned())?;
        rx.recv_timeout(Duration::from_secs(15))
            .map_err(|err| format!("radio reload failed: {err}"))?
    }

    pub fn status(&self) -> RadioUdpStatus {
        let guard = self.shared.metrics.read().ok();
        let (stations, active_sessions, bound_clients) = guard.map_or_else(
            || (Vec::new(), 0, 0),
            |m| (m.stations.clone(), m.active_sessions, m.bound_clients),
        );
        RadioUdpStatus {
            udp_port: self.shared.udp_port,
            stations_dir: self.shared.stations_dir.clone(),
            stations,
            active_sessions,
            bound_clients,
        }
    }

    pub fn recent_udp_tx_net_ids(&self, max_age: Duration) -> HashSet<u32> {
        let now = Instant::now();
        let Ok(mut map) = self.shared.recent_tx.lock() else {
            return HashSet::new();
        };
        map.retain(|_, ts| now.saturating_duration_since(*ts) <= max_age);
        map.keys()
            .filter_map(|&(dimension, id)| (dimension == self.dimension).then_some(id))
            .collect()
    }
}

pub fn env_radio_udp_port() -> (u16, bool) {
    match std::env::var("MCRS_RADIO_UDP_PORT") {
        Ok(raw) => match raw.trim().parse::<u16>() {
            Ok(port) => (port, true),
            Err(_) => {
                bevy_log::warn!(value = %raw, "invalid MCRS_RADIO_UDP_PORT; falling back to {DEFAULT_RADIO_UDP_PORT}");
                (DEFAULT_RADIO_UDP_PORT, false)
            }
        },
        Err(_) => (DEFAULT_RADIO_UDP_PORT, false),
    }
}

pub fn env_radio_stations_dir() -> PathBuf {
    if let Ok(raw) = std::env::var("SECTOR0_RADIO_DIR") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    resolve_radio_stations_dir(Path::new("."))
}

fn dir_has_station_audio(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name();
        if parse_station_dir_freq_khz(&name.to_string_lossy()).is_none() {
            continue;
        }
        let Ok(tracks) = std::fs::read_dir(&path) else {
            continue;
        };
        if tracks.flatten().any(|t| {
            let p = t.path();
            p.is_file()
                && p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(is_supported_audio_ext)
        }) {
            return true;
        }
    }
    false
}

fn resolve_radio_stations_dir(base: &Path) -> PathBuf {
    let primary = base.join(DEFAULT_RADIO_STATIONS_DIR);
    let mut candidates = vec![
        primary.clone(),
        base.join("../radio_stations"),
        base.join("../../radio_stations"),
        base.join("../../../radio_stations"),
    ];
    // Worktree junctions (e.g. Play/server/radio_stations -> .worktrees/branch/radio_stations)
    // often only contain README.txt while the main repo root holds the real MP3 tracks.
    if let Ok(real_primary) = std::fs::canonicalize(&primary) {
        let mut cursor = real_primary.as_path();
        for _ in 0..4 {
            let Some(parent) = cursor.parent() else {
                break;
            };
            let sibling = parent.join("radio_stations");
            if sibling != real_primary {
                candidates.push(sibling);
            }
            cursor = parent;
        }
    }
    if let Some(populated) = candidates
        .iter()
        .find(|p| p.is_dir() && dir_has_station_audio(p))
    {
        return populated.clone();
    }
    if let Some(existing) = candidates.into_iter().find(|p| p.is_dir()) {
        return existing;
    }
    primary
}

pub fn start_radio_udp_runtime(
    bind_port: u16,
    stations_dir: PathBuf,
) -> Result<RadioUdpHandle, std::io::Error> {
    let ip = std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);
    #[cfg(debug_assertions)]
    let ip = crate::qa_local::Config::from_env().bind_ip(ip);
    let std_sock = StdUdpSocket::bind((ip, bind_port))?;
    std_sock.set_nonblocking(true)?;
    let udp_port = std_sock.local_addr()?.port();

    let initial_stations = build_station_runtimes(&stations_dir);
    let initial_status: Vec<StationStatus> = initial_stations
        .iter()
        .map(StationRuntime::status)
        .collect();
    let tracks_88 = initial_status
        .iter()
        .find(|s| s.freq_khz == STATION_88_KHZ)
        .map_or(0, |s| s.track_count);
    bevy_log::info!(
        udp_port,
        stations_dir = %stations_dir.display(),
        stations = initial_status.len(),
        tracks_88,
        "radio UDP runtime started"
    );

    let (routing_tx, routing_rx) = watch::channel(DimensionRoutes::default());
    let (reload_tx, reload_rx) = mpsc::unbounded_channel();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let metrics = Arc::new(RwLock::new(SharedMetrics {
        stations: initial_status,
        active_sessions: 0,
        bound_clients: 0,
    }));
    let recent_tx = Arc::new(Mutex::new(HashMap::new()));

    let metrics_bg = Arc::clone(&metrics);
    let recent_bg = Arc::clone(&recent_tx);
    let dir_bg = stations_dir.clone();

    let thread = std::thread::Builder::new()
        .name("sector0-radio-udp".to_owned())
        .spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                bevy_log::error!("failed to create Tokio runtime for radio UDP relay");
                return;
            };
            rt.block_on(run_radio_udp_loop(
                std_sock,
                dir_bg,
                initial_stations,
                routing_rx,
                reload_rx,
                shutdown_rx,
                metrics_bg,
                recent_bg,
            ));
        })?;

    Ok(RadioUdpHandle {
        dimension: Entity::PLACEHOLDER,
        shared: Arc::new(RadioUdpRuntime {
            udp_port,
            stations_dir,
            routing_tx,
            reload_tx,
            metrics,
            recent_tx,
            shutdown_tx,
            thread: Some(thread),
        }),
    })
}

struct StationTrackList {
    paths: Vec<PathBuf>,
}

type DecodedFrames = Vec<[i16; AUDIO_FRAME_SAMPLES]>;

struct StationRuntime {
    freq_khz: u32,
    stream_id: u32,
    track_paths: Vec<PathBuf>,
    shuffler: NonRepeatingShuffler,
    current_frames: Option<DecodedFrames>,
    current_frame: usize,
    next_frames: Option<DecodedFrames>,
    pending_decode: Option<oneshot::Receiver<Option<DecodedFrames>>>,
    failed_streak: usize,
    gap_frames_remaining: usize,
    beacon: BeaconGenerator,
    adpcm: ImaAdpcmState,
    noise_rng: u64,
}

impl StationRuntime {
    fn new(freq_khz: u32, stream_id: u32, track_paths: Vec<PathBuf>) -> Self {
        let seed: u64 = rand::rng().random::<u64>().max(1);
        let track_count = track_paths.len();
        Self {
            freq_khz,
            stream_id,
            track_paths,
            shuffler: NonRepeatingShuffler::new(track_count, seed),
            current_frames: None,
            current_frame: 0,
            next_frames: None,
            pending_decode: None,
            failed_streak: 0,
            gap_frames_remaining: 0,
            beacon: BeaconGenerator::new(),
            adpcm: ImaAdpcmState::default(),
            noise_rng: seed ^ 0xA5A5_5A5A_1234_5678,
        }
    }

    fn status(&self) -> StationStatus {
        let all_failed = !self.track_paths.is_empty()
            && self.current_frames.is_none()
            && self.next_frames.is_none()
            && self.failed_streak >= self.track_paths.len();
        StationStatus {
            freq_khz: self.freq_khz,
            stream_id: self.stream_id,
            track_count: self.track_paths.len(),
            using_beacon: self.track_paths.is_empty() || all_failed,
        }
    }

    fn pump_decode(&mut self) {
        if let Some(rx) = self.pending_decode.as_mut() {
            match rx.try_recv() {
                Ok(Some(frames)) if !frames.is_empty() => {
                    self.pending_decode = None;
                    self.failed_streak = 0;
                    if self.current_frames.is_none() {
                        self.current_frames = Some(frames);
                        self.current_frame = 0;
                    } else {
                        self.next_frames = Some(frames);
                    }
                }
                Ok(_) | Err(oneshot::error::TryRecvError::Closed) => {
                    self.pending_decode = None;
                    self.failed_streak = self.failed_streak.saturating_add(1);
                }
                Err(oneshot::error::TryRecvError::Empty) => return,
            }
        }

        if self.pending_decode.is_some()
            || self.track_paths.is_empty()
            || self.failed_streak >= self.track_paths.len()
        {
            return;
        }

        let need_initial = self.current_frames.is_none();
        let need_prefetch = self.track_paths.len() > 1 && self.next_frames.is_none();
        if !need_initial && !need_prefetch {
            return;
        }

        let Some(track_idx) = self.shuffler.next_index() else {
            return;
        };
        let Some(path) = self.track_paths.get(track_idx).cloned() else {
            return;
        };
        let (tx, rx) = oneshot::channel();
        tokio::task::spawn_blocking(move || match decode_audio_track_16khz_mono(&path) {
            Ok(frames) if !frames.is_empty() => {
                let _ = tx.send(Some(frames));
            }
            Ok(_) => {
                bevy_log::warn!(path = %path.display(), "skipping empty decoded audio track");
                let _ = tx.send(None);
            }
            Err(reason) => {
                bevy_log::warn!(path = %path.display(), %reason, "skipping unreadable/corrupt audio track");
                let _ = tx.send(None);
            }
        });
        self.pending_decode = Some(rx);
    }

    fn next_noise_sample(&mut self) -> i16 {
        let mut x = self.noise_rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.noise_rng = x.max(1);
        let norm = ((x & 0xFFFF) as i32) - 32768;
        ((norm * 220) >> 15) as i16
    }

    fn next_encoded_frame(&mut self) -> EncodedRadioFrame {
        let mut pcm = [0_i16; AUDIO_FRAME_SAMPLES];
        let all_failed = !self.track_paths.is_empty()
            && self.current_frames.is_none()
            && self.next_frames.is_none()
            && self.failed_streak >= self.track_paths.len();
        if self.track_paths.is_empty() || all_failed {
            pcm = self.beacon.next_frame();
        } else if self.gap_frames_remaining > 0 {
            let is_first_gap = self.gap_frames_remaining == CARRIER_GAP_FRAMES;
            self.gap_frames_remaining -= 1;
            for (idx, dst) in pcm.iter_mut().enumerate() {
                let mut s = self.next_noise_sample();
                if is_first_gap && idx < 48 {
                    let click = if idx < 24 { 950 } else { -620 };
                    s = s.saturating_add(click);
                }
                *dst = s;
            }
        } else {
            if self.current_frames.is_none()
                && let Some(ready) = self.next_frames.take()
            {
                self.current_frames = Some(ready);
                self.current_frame = 0;
            }
            if let Some(track) = self.current_frames.as_ref()
                && let Some(frame) = track.get(self.current_frame)
            {
                pcm = *frame;
                self.current_frame += 1;
                if self.current_frame >= track.len() {
                    self.current_frame = 0;
                    self.gap_frames_remaining = CARRIER_GAP_FRAMES;
                    if self.track_paths.len() > 1 {
                        self.current_frames = self.next_frames.take();
                    }
                }
            } else {
                // Track #1 is still decoding on a background thread: emit gentle carrier noise instead of stalling.
                for dst in &mut pcm {
                    *dst = self.next_noise_sample();
                }
            }
        }
        let (payload, predictor, step_index) = encode_frame_640(&pcm, &mut self.adpcm);
        EncodedRadioFrame {
            stream_id: self.stream_id,
            freq_khz: self.freq_khz,
            payload,
            predictor,
            step_index,
        }
    }
}

struct EncodedRadioFrame {
    stream_id: u32,
    freq_khz: u32,
    payload: [u8; ADPCM_FRAME_BYTES],
    predictor: i16,
    step_index: u8,
}

#[derive(Default)]
struct SyntheticVoiceBeaconState {
    sample_idx: u64,
    adpcm: ImaAdpcmState,
}

impl SyntheticVoiceBeaconState {
    fn next_encoded_frame(&mut self) -> EncodedRadioFrameMeta {
        const CYCLE_SAMPLES: u64 = AUDIO_SAMPLE_RATE_HZ as u64 * 4; // 4.0 s cycle
        const PIP_SAMPLES: u64 = 2_560; // 160 ms callsign tone
        let mut pcm = [0_i16; AUDIO_FRAME_SAMPLES];
        let sr = f64::from(AUDIO_SAMPLE_RATE_HZ);

        for dst in &mut pcm {
            let pos = self.sample_idx % CYCLE_SAMPLES;
            let t = self.sample_idx as f64 / sr;
            let val = if pos < PIP_SAMPLES {
                let env =
                    (pos as f64 / 320.0).min(1.0) * ((PIP_SAMPLES - pos) as f64 / 320.0).min(1.0);
                (2.0 * std::f64::consts::PI * 1_050.0 * t).sin() * 9_500.0 * env
            } else if pos < (AUDIO_SAMPLE_RATE_HZ as u64 * 3) {
                // Synthetic Russian radio speech-band cadence ("Сектор-Ноль / Заря" formant contour)
                let syll = (2.0 * std::f64::consts::PI * 4.2 * t).sin();
                let gate = if syll > -0.15 {
                    ((syll + 0.15) / 1.15).powf(0.6)
                } else {
                    0.0
                };
                let f0 = 145.0 + 28.0 * (2.0 * std::f64::consts::PI * 1.1 * t).sin();
                let h1 = (2.0 * std::f64::consts::PI * (f0 * 3.0) * t).sin() * 0.55;
                let h2 = (2.0 * std::f64::consts::PI * (f0 * 6.5) * t).sin() * 0.30;
                let h3 = (2.0 * std::f64::consts::PI * (f0 * 10.0) * t).sin() * 0.15;
                (h1 + h2 + h3) * 11_000.0 * gate
            } else {
                0.0
            };
            *dst = val.round().clamp(-32_767.0, 32_767.0) as i16;
            self.sample_idx = self.sample_idx.wrapping_add(1);
        }

        let (payload, predictor, step_index) = encode_frame_640(&pcm, &mut self.adpcm);
        EncodedRadioFrameMeta {
            payload,
            predictor,
            step_index,
        }
    }
}

struct EncodedRadioFrameMeta {
    payload: [u8; ADPCM_FRAME_BYTES],
    predictor: i16,
    step_index: u8,
}

struct QueuedVoiceFrame {
    source_flags: u8,
    adpcm_step_index: u8,
    adpcm_predictor: i16,
    payload: [u8; ADPCM_FRAME_BYTES],
}

struct SessionRuntime {
    dimension: Entity,
    entity: Entity,
    net_id: u32,
    stream_id: u32,
    peer_addr: Option<SocketAddr>,
    last_seen: Instant,
    rate_window_start: Instant,
    rate_window_count: u32,
    tx_queue: VecDeque<QueuedVoiceFrame>,
}

#[allow(clippy::too_many_arguments)]
async fn run_radio_udp_loop(
    std_sock: StdUdpSocket,
    stations_dir: PathBuf,
    mut stations: Vec<StationRuntime>,
    mut routing_rx: watch::Receiver<DimensionRoutes>,
    mut reload_rx: mpsc::UnboundedReceiver<ReloadRequest>,
    mut shutdown_rx: watch::Receiver<bool>,
    metrics: Arc<RwLock<SharedMetrics>>,
    recent_tx: RecentTransmissions,
) {
    let sock = match TokioUdpSocket::from_std(std_sock) {
        Ok(s) => s,
        Err(err) => {
            bevy_log::error!(%err, "failed to wrap radio UDP socket in Tokio");
            return;
        }
    };

    let mut sessions_by_token: HashMap<u64, SessionRuntime> = HashMap::new();
    let mut beacon_states: HashMap<(Entity, u32), SyntheticVoiceBeaconState> = HashMap::new();
    let mut route_seqs: HashMap<(u64, u8, u32, u32), u32> = HashMap::new();
    let mut silence_adpcm = ImaAdpcmState::default();
    let (silent_payload, silent_pred, silent_step) =
        encode_frame_640(&[0_i16; AUDIO_FRAME_SAMPLES], &mut silence_adpcm);

    let mut routes = routing_rx.borrow_and_update().clone();
    sync_sessions(&routes, &mut sessions_by_token, &mut route_seqs);
    let mut recv_buf = [0_u8; MAX_UDP_AUDIO_PACKET + 128];
    let frame_step = Duration::from_millis(u64::from(AUDIO_FRAME_MS));
    let mut next_frame_at = tokio::time::Instant::now() + frame_step;

    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            changed = routing_rx.changed() => {
                if changed.is_ok() {
                    routes = routing_rx.borrow_and_update().clone();
                    sync_sessions(&routes, &mut sessions_by_token, &mut route_seqs);
                    if !sessions_by_token.is_empty() {
                        for st in &mut stations {
                            st.pump_decode();
                        }
                    }
                    update_shared_metrics(&metrics, &stations, &sessions_by_token);
                }
            }
            Some(req) = reload_rx.recv() => {
                let dir = stations_dir.clone();
                let res = tokio::task::spawn_blocking(move || build_station_runtimes(&dir)).await;
                match res {
                    Ok(mut new_stations) => {
                        if !sessions_by_token.is_empty() {
                            for st in &mut new_stations {
                                st.pump_decode();
                            }
                        }
                        stations = new_stations;
                        let st: Vec<StationStatus> = stations.iter().map(StationRuntime::status).collect();
                        let tracks_88 = st
                            .iter()
                            .find(|s| s.freq_khz == STATION_88_KHZ)
                            .map_or(0, |s| s.track_count);
                        bevy_log::info!(
                            stations_dir = %stations_dir.display(),
                            stations = st.len(),
                            tracks_88,
                            "radio stations reloaded"
                        );
                        update_shared_metrics(&metrics, &stations, &sessions_by_token);
                        if let Some(reply) = req.reply {
                            let _ = reply.send(Ok(st));
                        }
                    }
                    Err(err) => {
                        if let Some(reply) = req.reply {
                            let _ = reply.send(Err(format!("reload task failed: {err}")));
                        }
                    }
                }
            }
            recv_res = sock.recv_from(&mut recv_buf) => {
                let Ok((len, src_addr)) = recv_res else {
                    continue;
                };
                let Ok(pkt) = decode_udp(&recv_buf[..len]) else {
                    continue;
                };
                if pkt.packet_kind == UdpPacketKind::ServerRadioRx {
                    continue;
                }
                let now = Instant::now();
                let Some(sess) = sessions_by_token.get_mut(&pkt.session_token) else {
                    continue;
                };
                if now.saturating_duration_since(sess.rate_window_start) >= Duration::from_secs(1) {
                    sess.rate_window_start = now;
                    sess.rate_window_count = 0;
                }
                sess.rate_window_count = sess.rate_window_count.saturating_add(1);
                if sess.rate_window_count > MAX_UDP_PKTS_PER_SEC {
                    continue;
                }
                sess.peer_addr = Some(src_addr);
                sess.last_seen = now;

                if pkt.packet_kind == UdpPacketKind::ClientVoiceTx
                    && let Some(payload) = pkt.adpcm_payload
                {
                    let Some(routing) = routes.get(&sess.dimension) else { continue };
                    let speaker_ok = routing.players.iter().any(|p| {
                        p.session_token == pkt.session_token
                            && p.alive
                            && p.handheld_present
                            && p.handheld_power
                    });
                    if !speaker_ok {
                        continue;
                    }
                    if sess.tx_queue.len() >= MAX_TX_QUEUE_FRAMES {
                        let _ = sess.tx_queue.pop_front();
                    }
                    sess.tx_queue.push_back(QueuedVoiceFrame {
                        source_flags: SOURCE_FLAG_HANDHELD_VOICE
                            | (pkt.source_flags
                                & (SOURCE_FLAG_PTT_START_EDGE | SOURCE_FLAG_PTT_END_EDGE)),
                        adpcm_step_index: pkt.adpcm_step_index,
                        adpcm_predictor: pkt.adpcm_predictor,
                        payload,
                    });
                    if let Ok(mut map) = recent_tx.lock() {
                        map.insert((sess.dimension, sess.net_id), now);
                    }
                }
            }
            _ = tokio::time::sleep_until(next_frame_at) => {
                // Monotonic 40 ms deadline clock: eliminates Windows 15.6 ms timer quantization drift
                // so streams sustain an exact 25.000 frames/s rate instead of under-clocking at ~21 Hz.
                let wake_now = tokio::time::Instant::now();
                let mut frames_due: usize = 0;
                while next_frame_at <= wake_now && frames_due < 3 {
                    next_frame_at += frame_step;
                    frames_due += 1;
                }
                if frames_due == 0 {
                    next_frame_at += frame_step;
                    frames_due = 1;
                } else if wake_now.saturating_duration_since(next_frame_at) > frame_step * 6 {
                    next_frame_at = wake_now + frame_step;
                }

                if routing_rx.has_changed().unwrap_or(false) {
                    routes = routing_rx.borrow_and_update().clone();
                    sync_sessions(&routes, &mut sessions_by_token, &mut route_seqs);
                }

                let now = Instant::now();
                for sess in sessions_by_token.values_mut() {
                    if sess.peer_addr.is_some()
                        && now.saturating_duration_since(sess.last_seen) > PEER_IDLE_TIMEOUT
                    {
                        sess.peer_addr = None;
                    }
                }
                update_shared_metrics(&metrics, &stations, &sessions_by_token);

                let has_sessions = !sessions_by_token.is_empty();
                beacon_states.retain(|(dimension, sid), _| {
                    routes.get(dimension).is_some_and(|r| r.test_tx_beacons.iter().any(|b| b.stream_id == *sid))
                });
                for _ in 0..frames_due {
                    let station_frames: Vec<EncodedRadioFrame> = if has_sessions {
                        stations
                            .iter_mut()
                            .map(|st| {
                                st.pump_decode();
                                st.next_encoded_frame()
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };

                    for (&dimension, routing) in &routes {
                        route_dimension_frame(
                            &sock, dimension, routing, &mut sessions_by_token,
                            &station_frames, &mut beacon_states,
                            (&silent_payload, silent_pred, silent_step), &mut route_seqs,
                        ).await;
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn route_dimension_frame(
    sock: &TokioUdpSocket,
    dimension: Entity,
    routing: &RadioRoutingSnapshot,
    sessions_by_token: &mut HashMap<u64, SessionRuntime>,
    station_frames: &[EncodedRadioFrame],
    beacon_states: &mut HashMap<(Entity, u32), SyntheticVoiceBeaconState>,
    silent_frame: (&[u8; ADPCM_FRAME_BYTES], i16, u8),
    route_seqs: &mut HashMap<(u64, u8, u32, u32), u32>,
) {
    let mut frame_speakers = Vec::new();
    for sp in &routing.players {
        let Some(sess) = sessions_by_token
            .get_mut(&sp.session_token)
            .filter(|s| s.dimension == dimension)
        else {
            continue;
        };
        if !sp.alive || !sp.handheld_present || !sp.handheld_power {
            sess.tx_queue.clear();
            continue;
        }
        if !sess.tx_queue.is_empty() {
            frame_speakers.push((sp, sess.tx_queue.drain(..).collect()));
        }
    }
    let mut beacon_frames: Vec<(&TestTxBeaconSnapshot, EncodedRadioFrameMeta)> =
        Vec::with_capacity(routing.test_tx_beacons.len());
    for b in &routing.test_tx_beacons {
        let st = beacon_states.entry((dimension, b.stream_id)).or_default();
        beacon_frames.push((b, st.next_encoded_frame()));
    }

    // Fan out ServerRadioRx frames to every active receiver sink.
    for rx_player in &routing.players {
        if !rx_player.can_receive {
            continue;
        }
        let Some(peer_addr) = sessions_by_token
            .get(&rx_player.session_token)
            .filter(|s| s.dimension == dimension)
            .and_then(|s| s.peer_addr)
        else {
            continue;
        };

        let mut sinks: Vec<ReceiverSinkSpec> = Vec::new();
        if rx_player.handheld_present && rx_player.handheld_power {
            sinks.push(ReceiverSinkSpec {
                kind: ReceiverKind::OwnHandheld,
                receiver_id: 0,
                pos_key: RadioSinkPosKey::Player(rx_player.net_id),
                pos: rx_player.pos,
                freq_khz: rx_player.handheld_freq_khz,
                enclosure_mult: rx_player.enclosure_mult,
                overhead_voxels: rx_player.overhead_voxels,
                j_rx: rx_player.j_rx_handheld,
                owner_entity: Some(rx_player.entity),
            });
        }
        for cab in &routing.vehicle_cabs {
            let in_range = rx_player.seated_vehicle_id == Some(cab.vehicle_id)
                || cab.pos.distance(rx_player.pos) <= 16.0;
            if in_range {
                sinks.push(ReceiverSinkSpec {
                    kind: ReceiverKind::VehicleCab,
                    receiver_id: cab.vehicle_id,
                    pos_key: RadioSinkPosKey::Vehicle(cab.vehicle_id),
                    pos: cab.pos,
                    freq_khz: cab.freq_khz,
                    enclosure_mult: 1.0,
                    overhead_voxels: cab.overhead_voxels,
                    j_rx: cab.j_rx,
                    owner_entity: None,
                });
            }
        }
        for peer in &routing.players {
            if peer.entity == rx_player.entity
                || !peer.alive
                || !peer.handheld_present
                || !peer.handheld_power
                || peer.handheld_vol <= 0.35
            {
                continue;
            }
            if peer.pos.distance(rx_player.pos) <= 7.0 {
                sinks.push(ReceiverSinkSpec {
                    kind: ReceiverKind::PeerHandheld,
                    receiver_id: peer.net_id,
                    pos_key: RadioSinkPosKey::Player(peer.net_id),
                    pos: peer.pos,
                    freq_khz: peer.handheld_freq_khz,
                    enclosure_mult: peer.enclosure_mult,
                    overhead_voxels: peer.overhead_voxels,
                    j_rx: peer.j_rx_handheld,
                    owner_entity: Some(peer.entity),
                });
            }
        }

        for sink in &sinks {
            route_sink_frames(
                sock,
                peer_addr,
                rx_player.session_token,
                sink,
                routing,
                station_frames,
                &beacon_frames,
                &frame_speakers,
                silent_frame,
                route_seqs,
            )
            .await;
        }
    }
}

struct ReceiverSinkSpec {
    kind: ReceiverKind,
    receiver_id: u32,
    pos_key: RadioSinkPosKey,
    pos: DVec3,
    freq_khz: u32,
    enclosure_mult: f32,
    overhead_voxels: u32,
    j_rx: f32,
    owner_entity: Option<Entity>,
}

enum CandidatePayload<'a> {
    Single {
        freq_khz: u32,
        source_flags: u8,
        step_index: u8,
        predictor: i16,
        payload: &'a [u8; ADPCM_FRAME_BYTES],
    },
    VoiceFrames {
        freq_khz: u32,
        frames: &'a [QueuedVoiceFrame],
    },
}

struct CandidateTx<'a> {
    stream_id: u32,
    signal_q: f32,
    signal_s: f32,
    detune_01: f32,
    jammer_01: f32,
    payload: CandidatePayload<'a>,
}

#[allow(clippy::too_many_arguments)]
async fn route_sink_frames(
    sock: &TokioUdpSocket,
    peer_addr: SocketAddr,
    rx_token: u64,
    sink: &ReceiverSinkSpec,
    routing: &RadioRoutingSnapshot,
    station_frames: &[EncodedRadioFrame],
    beacon_frames: &[(&TestTxBeaconSnapshot, EncodedRadioFrameMeta)],
    speakers: &[(&PlayerRoutingSnapshot, Vec<QueuedVoiceFrame>)],
    silent_frame: (&[u8; ADPCM_FRAME_BYTES], i16, u8),
    route_seqs: &mut HashMap<(u64, u8, u32, u32), u32>,
) {
    let mut candidates: Vec<CandidateTx<'_>> = Vec::new();

    for st in station_frames {
        if sink.freq_khz.abs_diff(st.freq_khz) > 240 {
            continue;
        }
        let signal_s = compute_station_signal(sink.overhead_voxels);
        let (detune_01, tune_gain) = detune_response(sink.freq_khz, st.freq_khz);
        let (signal_q, jammer_01) = compute_link_quality(signal_s, tune_gain, sink.j_rx);
        candidates.push(CandidateTx {
            stream_id: st.stream_id,
            signal_q,
            signal_s,
            detune_01,
            jammer_01,
            payload: CandidatePayload::Single {
                freq_khz: st.freq_khz,
                source_flags: 0,
                step_index: st.step_index,
                predictor: st.predictor,
                payload: &st.payload,
            },
        });
    }

    for (b, meta) in beacon_frames {
        if sink.freq_khz.abs_diff(b.freq_khz) > 240 {
            continue;
        }
        let solid = routing
            .pair_solid_voxels
            .get(&(RadioSourceKey::Beacon(b.freq_khz), sink.pos_key))
            .copied()
            .unwrap_or(0);
        let signal_s = compute_voice_signal(b.pos, sink.pos, sink.kind, sink.enclosure_mult, solid);
        if signal_s <= 0.01 {
            continue;
        }
        let (detune_01, tune_gain) = detune_response(sink.freq_khz, b.freq_khz);
        let j_eff = sink.j_rx.max(0.75 * b.j_tx);
        let (signal_q, jammer_01) = compute_link_quality(signal_s, tune_gain, j_eff);
        candidates.push(CandidateTx {
            stream_id: b.stream_id,
            signal_q,
            signal_s,
            detune_01,
            jammer_01,
            payload: CandidatePayload::Single {
                freq_khz: b.freq_khz,
                source_flags: SOURCE_FLAG_HANDHELD_VOICE,
                step_index: meta.step_index,
                predictor: meta.predictor,
                payload: &meta.payload,
            },
        });
    }

    for (sp, frames) in speakers {
        // A listener can also hear a nearby radio or vehicle speaker. Never
        // send their own transmission back through any of those routes.
        if sp.session_token == rx_token || sink.owner_entity == Some(sp.entity) {
            continue;
        }
        if sink.freq_khz.abs_diff(sp.handheld_freq_khz) > 240 {
            continue;
        }
        let solid = routing
            .pair_solid_voxels
            .get(&(RadioSourceKey::Player(sp.net_id), sink.pos_key))
            .copied()
            .unwrap_or(0);
        let enc = (sink.enclosure_mult * sp.enclosure_mult).clamp(0.0, 1.0);
        let signal_s = compute_voice_signal(sp.pos, sink.pos, sink.kind, enc, solid);
        if signal_s <= 0.01 {
            continue;
        }
        let (detune_01, tune_gain) = detune_response(sink.freq_khz, sp.handheld_freq_khz);
        let j_eff = sink.j_rx.max(0.75 * sp.j_tx);
        let (signal_q, jammer_01) = compute_link_quality(signal_s, tune_gain, j_eff);
        candidates.push(CandidateTx {
            stream_id: sp.stream_id,
            signal_q,
            signal_s,
            detune_01,
            jammer_01,
            payload: CandidatePayload::VoiceFrames {
                freq_khz: sp.handheld_freq_khz,
                frames,
            },
        });
    }

    candidates.sort_by(|a, b| {
        b.signal_q
            .total_cmp(&a.signal_q)
            .then_with(|| b.signal_s.total_cmp(&a.signal_s))
    });
    candidates.truncate(MAX_TRANSMITTERS_PER_SINK);

    if candidates.is_empty() {
        let (_, jammer_01) = compute_link_quality(0.0, 0.0, sink.j_rx);
        if jammer_01 >= 0.15 {
            let seq_entry = route_seqs
                .entry((
                    rx_token,
                    sink.kind as u8,
                    sink.receiver_id,
                    JAMMER_NOISE_STREAM_ID,
                ))
                .or_insert(0);
            *seq_entry = seq_entry.wrapping_add(1);
            let pkt = UdpAudioPacket {
                packet_kind: UdpPacketKind::ServerRadioRx,
                session_token: rx_token,
                stream_id: JAMMER_NOISE_STREAM_ID,
                seq: *seq_entry,
                freq_khz: sink.freq_khz,
                signal_q_u8: 0,
                detune_u8: 0,
                jammer_u8: unit_to_u8(jammer_01),
                source_flags: 0,
                receiver_kind: sink.kind,
                adpcm_step_index: silent_frame.2,
                adpcm_predictor: silent_frame.1,
                receiver_id: sink.receiver_id,
                adpcm_payload: Some(*silent_frame.0),
            };
            if let Ok(bytes) = encode_udp(&pkt) {
                let _ = sock.send_to(&bytes, peer_addr).await;
            }
        }
        return;
    }

    for cand in candidates {
        let signal_q_u8 = unit_to_u8(cand.signal_q);
        let detune_u8 = unit_to_u8(cand.detune_01);
        let jammer_u8 = unit_to_u8(cand.jammer_01);

        match cand.payload {
            CandidatePayload::Single {
                freq_khz,
                source_flags,
                step_index,
                predictor,
                payload,
            } => {
                let seq_entry = route_seqs
                    .entry((rx_token, sink.kind as u8, sink.receiver_id, cand.stream_id))
                    .or_insert(0);
                *seq_entry = seq_entry.wrapping_add(1);
                let pkt = UdpAudioPacket {
                    packet_kind: UdpPacketKind::ServerRadioRx,
                    session_token: rx_token,
                    stream_id: cand.stream_id,
                    seq: *seq_entry,
                    freq_khz,
                    signal_q_u8,
                    detune_u8,
                    jammer_u8,
                    source_flags,
                    receiver_kind: sink.kind,
                    adpcm_step_index: step_index,
                    adpcm_predictor: predictor,
                    receiver_id: sink.receiver_id,
                    adpcm_payload: Some(*payload),
                };
                if let Ok(bytes) = encode_udp(&pkt) {
                    let _ = sock.send_to(&bytes, peer_addr).await;
                }
            }
            CandidatePayload::VoiceFrames { freq_khz, frames } => {
                for frame in frames {
                    let seq_entry = route_seqs
                        .entry((rx_token, sink.kind as u8, sink.receiver_id, cand.stream_id))
                        .or_insert(0);
                    *seq_entry = seq_entry.wrapping_add(1);
                    let pkt = UdpAudioPacket {
                        packet_kind: UdpPacketKind::ServerRadioRx,
                        session_token: rx_token,
                        stream_id: cand.stream_id,
                        seq: *seq_entry,
                        freq_khz,
                        signal_q_u8,
                        detune_u8,
                        jammer_u8,
                        source_flags: frame.source_flags,
                        receiver_kind: sink.kind,
                        adpcm_step_index: frame.adpcm_step_index,
                        adpcm_predictor: frame.adpcm_predictor,
                        receiver_id: sink.receiver_id,
                        adpcm_payload: Some(frame.payload),
                    };
                    if let Ok(bytes) = encode_udp(&pkt) {
                        let _ = sock.send_to(&bytes, peer_addr).await;
                    }
                }
            }
        }
    }
}

fn unit_to_u8(v: f32) -> u8 {
    if !v.is_finite() {
        return 0;
    }
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn sync_sessions(
    routes: &DimensionRoutes,
    sessions: &mut HashMap<u64, SessionRuntime>,
    route_seqs: &mut HashMap<(u64, u8, u32, u32), u32>,
) {
    let active: HashSet<_> = routes
        .iter()
        .flat_map(|(&dimension, routing)| {
            routing
                .players
                .iter()
                .filter(|p| p.can_receive)
                .map(move |p| (dimension, p.session_token))
        })
        .collect();
    sessions.retain(|&token, session| active.contains(&(session.dimension, token)));
    route_seqs.retain(|(tok, _, _, _), _| sessions.contains_key(tok));

    let now = Instant::now();
    for (&dimension, routing) in routes {
        for p in &routing.players {
            if !p.can_receive {
                continue;
            }
            sessions
                .entry(p.session_token)
                .and_modify(|s| {
                    if s.dimension != dimension {
                        return;
                    }
                    s.entity = p.entity;
                    s.net_id = p.net_id;
                    s.stream_id = p.stream_id;
                })
                .or_insert_with(|| SessionRuntime {
                    dimension,
                    entity: p.entity,
                    net_id: p.net_id,
                    stream_id: p.stream_id,
                    peer_addr: None,
                    last_seen: now,
                    rate_window_start: now,
                    rate_window_count: 0,
                    tx_queue: VecDeque::new(),
                });
        }
    }
}

fn update_shared_metrics(
    metrics: &Arc<RwLock<SharedMetrics>>,
    stations: &[StationRuntime],
    sessions: &HashMap<u64, SessionRuntime>,
) {
    let Ok(mut guard) = metrics.write() else {
        return;
    };
    guard.stations = stations.iter().map(StationRuntime::status).collect();
    guard.active_sessions = sessions.len();
    guard.bound_clients = sessions.values().filter(|s| s.peer_addr.is_some()).count();
}

fn parse_station_dir_freq_khz(name: &str) -> Option<u32> {
    let trimmed = name.trim();
    let mhz: f64 = trimmed.parse().ok()?;
    if !mhz.is_finite() || mhz <= 0.0 {
        return None;
    }
    let khz = (mhz * 1000.0).round() as u32;
    is_valid_freq_khz(khz).then_some(khz)
}

fn is_supported_audio_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp3" | "ogg" | "wav" | "flac"
    )
}

fn build_station_runtimes(stations_dir: &Path) -> Vec<StationRuntime> {
    let mut loaded: HashMap<u32, StationTrackList> = HashMap::new();
    loaded.insert(STATION_88_KHZ, StationTrackList { paths: Vec::new() });

    if let Ok(entries) = std::fs::read_dir(stations_dir) {
        let mut subdirs: Vec<(u32, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if !p.is_dir() {
                    return None;
                }
                let name = e.file_name();
                let freq = parse_station_dir_freq_khz(&name.to_string_lossy())?;
                Some((freq, p))
            })
            .collect();
        subdirs.sort_by_key(|(f, _)| *f);

        for (freq_khz, dir_path) in subdirs {
            let paths = scan_station_dir_tracks(&dir_path);
            if freq_khz == STATION_88_KHZ {
                if let Some(entry) = loaded.get_mut(&STATION_88_KHZ) {
                    entry.paths = paths;
                }
            } else if !paths.is_empty() {
                loaded.insert(freq_khz, StationTrackList { paths });
            }
        }
    }

    let mut freqs: Vec<u32> = loaded.keys().copied().collect();
    freqs.sort_unstable();

    let mut out = Vec::with_capacity(freqs.len());
    if let Some(st88) = loaded.remove(&STATION_88_KHZ) {
        out.push(StationRuntime::new(STATION_88_KHZ, 0, st88.paths));
    }
    let mut next_stream_id = 1_u32;
    for freq in freqs {
        if freq == STATION_88_KHZ || next_stream_id > 99 {
            continue;
        }
        if let Some(st) = loaded.remove(&freq) {
            out.push(StationRuntime::new(freq, next_stream_id, st.paths));
            next_stream_id += 1;
        }
    }
    out
}

fn scan_station_dir_tracks(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(is_supported_audio_ext)
        })
        .collect();
    files.sort();

    let mut valid = Vec::new();
    for path in files {
        match probe_audio_track(&path) {
            Ok(()) => valid.push(path),
            Err(reason) => {
                bevy_log::warn!(path = %path.display(), %reason, "skipping unreadable/corrupt audio track");
            }
        }
    }
    valid
}

/// Validates that a track file is non-empty and yields at least one decodable audio packet
/// without decoding the entire file into RAM during startup or `/s0 radio reload`.
fn probe_audio_track(path: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() == 0 {
        return Err("0-byte file".to_owned());
    }
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("probe failed: {e}"))?;
    let mut format = probed.format;

    let (track_id, codec_params) = {
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or_else(|| "no playable audio track".to_owned())?;
        (track.id, track.codec_params.clone())
    };
    let mut decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|e| format!("decoder init failed: {e}"))?;

    let mut decode_errors = 0_u32;
    for _ in 0..128 {
        let packet = match format.next_packet() {
            Ok(pkt) => pkt,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => break,
            Err(err) => return Err(format!("packet read error: {err}")),
        };
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                if (4_000..=384_000).contains(&spec.rate)
                    && spec.channels.count() > 0
                    && decoded.frames() > 0
                {
                    return Ok(());
                }
            }
            Err(SymphoniaError::DecodeError(_)) => {
                decode_errors += 1;
                if decode_errors > 32 {
                    break;
                }
            }
            Err(err) => return Err(format!("decode error: {err}")),
        }
    }
    Err("no valid PCM frames decoded".to_owned())
}

fn decode_audio_track_16khz_mono(path: &Path) -> Result<Vec<[i16; AUDIO_FRAME_SAMPLES]>, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() == 0 {
        return Err("0-byte file".to_owned());
    }
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("probe failed: {e}"))?;
    let mut format = probed.format;

    let (track_id, codec_params) = {
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or_else(|| "no playable audio track".to_owned())?;
        (track.id, track.codec_params.clone())
    };
    let mut decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|e| format!("decoder init failed: {e}"))?;

    let mut src_rate = codec_params.sample_rate.unwrap_or(0);
    let mut mono_samples: Vec<f32> = Vec::new();
    let mut sample_buf: Option<SampleBuffer<f32>> = None;
    let mut buf_spec: Option<SignalSpec> = None;
    let mut decode_errors = 0_u32;

    loop {
        let packet = match format.next_packet() {
            Ok(pkt) => pkt,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => break,
            Err(err) => {
                if mono_samples.is_empty() {
                    return Err(format!("packet read error: {err}"));
                }
                break;
            }
        };
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                decode_errors = 0;
                let spec = *decoded.spec();
                if spec.rate == 0 || decoded.frames() == 0 {
                    continue;
                }
                if src_rate == 0 {
                    src_rate = spec.rate;
                } else if src_rate != spec.rate {
                    break;
                }
                let channels = spec.channels.count();
                if channels == 0 {
                    continue;
                }
                let needed_frames = (decoded.capacity().max(decoded.frames())) as u64;
                let needs_realloc = buf_spec != Some(spec)
                    || sample_buf
                        .as_ref()
                        .is_none_or(|b| b.capacity() < decoded.frames() * channels);
                if needs_realloc {
                    sample_buf = Some(SampleBuffer::<f32>::new(needed_frames, spec));
                    buf_spec = Some(spec);
                }
                if let Some(buf) = sample_buf.as_mut() {
                    buf.copy_interleaved_ref(decoded);
                    let samples = buf.samples();
                    match channels {
                        1 => {
                            mono_samples.extend(
                                samples.iter().map(|&s| if s.is_finite() { s } else { 0.0 }),
                            );
                        }
                        2 => {
                            let (pairs, _) = samples.as_chunks::<2>();
                            mono_samples.extend(pairs.iter().map(|&[l, r]| {
                                let lf = if l.is_finite() { l } else { 0.0 };
                                let rf = if r.is_finite() { r } else { 0.0 };
                                0.5 * (lf + rf)
                            }));
                        }
                        _ => {
                            let inv_ch = 1.0 / channels as f32;
                            for frame in samples.chunks_exact(channels) {
                                let mut sum = 0.0_f32;
                                for &s in frame {
                                    if s.is_finite() {
                                        sum += s;
                                    }
                                }
                                mono_samples.push(sum * inv_ch);
                            }
                        }
                    }
                    let max_src = (MAX_STATION_TRACK_SAMPLES as u64)
                        .saturating_mul(u64::from(src_rate))
                        / u64::from(AUDIO_SAMPLE_RATE_HZ);
                    if mono_samples.len() as u64 >= max_src {
                        break;
                    }
                }
            }
            Err(SymphoniaError::DecodeError(_)) => {
                decode_errors += 1;
                if decode_errors > 32 {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    if !(4_000..=384_000).contains(&src_rate) || mono_samples.is_empty() {
        return Err("no valid PCM frames decoded".to_owned());
    }

    let resampled = resample_mono_to_16khz(&mono_samples, src_rate);
    if resampled.is_empty() {
        return Err("empty resampled audio".to_owned());
    }
    let normalized = normalize_to_minus_3_dbfs(&resampled);
    Ok(chunk_to_640_frames(&normalized))
}

fn resample_mono_to_16khz(input: &[f32], src_rate: u32) -> Vec<f32> {
    if input.is_empty() {
        return Vec::new();
    }
    let dst_rate = u32::from(AUDIO_SAMPLE_RATE_HZ);
    if src_rate == dst_rate {
        return input.to_vec();
    }

    let ratio = f64::from(src_rate) / f64::from(dst_rate);
    let out_len =
        ((input.len() as f64 / ratio).floor() as usize).clamp(1, MAX_STATION_TRACK_SAMPLES);
    let mut out = Vec::with_capacity(out_len);

    if src_rate > dst_rate {
        // Single-pass 64-phase x 25-tap Blackman-windowed sinc polyphase downsampler with 6.4 kHz cutoff
        // so sharp high-frequency transients don't alias or trigger 4-bit IMA-ADPCM slope overload.
        const PHASES: usize = 64;
        const HALF_TAPS: usize = 12;
        const TAPS: usize = HALF_TAPS * 2 + 1;
        let fc = 6_400.0_f64 / f64::from(src_rate);
        let mut kernels = [[0.0_f32; TAPS]; PHASES];
        for (p, kernel) in kernels.iter_mut().enumerate() {
            let frac = p as f64 / PHASES as f64;
            let mut w_sum = 0.0_f64;
            for (k, slot) in kernel.iter_mut().enumerate() {
                let d = (k as isize - HALF_TAPS as isize) as f64 - frac;
                let sinc = if d.abs() < 1e-9 {
                    2.0 * fc
                } else {
                    let x = std::f64::consts::PI * 2.0 * fc * d;
                    x.sin() / (std::f64::consts::PI * d)
                };
                let u = ((d + HALF_TAPS as f64 + 0.5) / TAPS as f64).clamp(0.0, 1.0);
                let win = 0.42 - 0.50 * (2.0 * std::f64::consts::PI * u).cos()
                    + 0.08 * (4.0 * std::f64::consts::PI * u).cos();
                let v = sinc * win;
                *slot = v as f32;
                w_sum += v;
            }
            if w_sum.abs() > 1e-9 {
                let inv = (1.0 / w_sum) as f32;
                for slot in kernel.iter_mut() {
                    *slot *= inv;
                }
            }
        }

        let len = input.len();
        let len_i = len as isize;
        let last_interior = len.saturating_sub(HALF_TAPS + 1);
        for out_idx in 0..out_len {
            let pos = out_idx as f64 * ratio;
            let base = pos.floor() as usize;
            let phase = (((pos - base as f64) * PHASES as f64) as usize).min(PHASES - 1);
            let Some(kernel) = kernels.get(phase) else {
                out.push(0.0);
                continue;
            };
            let mut acc = 0.0_f32;
            if base >= HALF_TAPS
                && base <= last_interior
                && let Some(window) = input.get(base - HALF_TAPS..base + HALF_TAPS + 1)
            {
                for (&s, &coef) in window.iter().zip(kernel.iter()) {
                    acc += s * coef;
                }
            } else {
                let base_i = base as isize;
                for (k, &coef) in kernel.iter().enumerate() {
                    let src_i =
                        (base_i + k as isize - HALF_TAPS as isize).clamp(0, len_i - 1) as usize;
                    acc += input.get(src_i).copied().unwrap_or(0.0) * coef;
                }
            }
            out.push(if acc.is_finite() { acc } else { 0.0 });
        }
        return out;
    }

    for out_idx in 0..out_len {
        let pos = out_idx as f64 * ratio;
        let i0 = (pos.floor() as usize).min(input.len() - 1);
        let i1 = (i0 + 1).min(input.len() - 1);
        let frac = (pos - i0 as f64) as f32;
        let s0 = input.get(i0).copied().unwrap_or(0.0);
        let s1 = input.get(i1).copied().unwrap_or(s0);
        let interp = s0 + (s1 - s0) * frac;
        out.push(if interp.is_finite() { interp } else { 0.0 });
    }
    out
}

fn normalize_to_minus_3_dbfs(samples: &[f32]) -> Vec<i16> {
    let peak = samples
        .iter()
        .copied()
        .filter(|s| s.is_finite())
        .map(f32::abs)
        .fold(0.0_f32, f32::max);
    let scale = if peak > 1e-6 {
        STATION_PEAK_NORMALIZE_SCALE / peak
    } else {
        0.0
    };
    samples
        .iter()
        .map(|&s| {
            let v = if s.is_finite() {
                s * scale * 32_767.0
            } else {
                0.0
            };
            v.round().clamp(-32_767.0, 32_767.0) as i16
        })
        .collect()
}

fn chunk_to_640_frames(samples: &[i16]) -> Vec<[i16; AUDIO_FRAME_SAMPLES]> {
    let mut frames = Vec::with_capacity(samples.len().div_ceil(AUDIO_FRAME_SAMPLES));
    for chunk in samples.chunks(AUDIO_FRAME_SAMPLES) {
        let mut frame = [0_i16; AUDIO_FRAME_SAMPLES];
        let copy_len = chunk.len().min(AUDIO_FRAME_SAMPLES);
        if let (Some(dst), Some(src)) = (frame.get_mut(..copy_len), chunk.get(..copy_len)) {
            dst.copy_from_slice(src);
        }
        frames.push(frame);
    }
    frames
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rms(samples: &[f32]) -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
        (sum_sq / samples.len() as f64).sqrt() as f32
    }

    #[test]
    fn polyphase_downsampler_preserves_dc_passband_and_rejects_aliasing() {
        let sr = 48_000_u32;
        let len = sr as usize; // 1.0 s

        // 1) Unity DC gain
        let dc = vec![0.5_f32; len];
        let dc_out = resample_mono_to_16khz(&dc, sr);
        assert_eq!(dc_out.len(), AUDIO_SAMPLE_RATE_HZ as usize);
        for &s in &dc_out[32..dc_out.len() - 32] {
            assert!((s - 0.5).abs() < 1e-3, "DC gain drifted: {s}");
        }

        // 2) 1 kHz passband tone preserved vs 12 kHz alias frequency strongly attenuated
        let pass_in: Vec<f32> = (0..len)
            .map(|i| (2.0 * std::f32::consts::PI * 1_000.0 * i as f32 / sr as f32).sin())
            .collect();
        let alias_in: Vec<f32> = (0..len)
            .map(|i| (2.0 * std::f32::consts::PI * 12_000.0 * i as f32 / sr as f32).sin())
            .collect();
        let pass_out = resample_mono_to_16khz(&pass_in, sr);
        let alias_out = resample_mono_to_16khz(&alias_in, sr);
        let pass_rms = rms(&pass_out[64..pass_out.len() - 64]);
        let alias_rms = rms(&alias_out[64..alias_out.len() - 64]);
        assert!(
            pass_rms > 0.65 && pass_rms < 0.75,
            "expected ~0.707 passband RMS, got {pass_rms}"
        );
        assert!(
            alias_rms < pass_rms * 0.08,
            "expected 12 kHz alias attenuated well below passband: alias={alias_rms}, pass={pass_rms}"
        );
    }

    fn write_test_wav(path: &Path, duration_s: f32) {
        let sr = 44_100_u32;
        let frames = (sr as f32 * duration_s) as u32;
        let data_bytes = frames * 2;
        let mut bytes = Vec::with_capacity(44 + data_bytes as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&sr.to_le_bytes());
        bytes.extend_from_slice(&(sr * 2).to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..frames {
            let s = ((2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * 12_000.0)
                as i16;
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(path, bytes).expect("write test wav");
    }

    #[test]
    fn lazy_station_runtime_falls_back_to_beacon_if_probed_file_vanishes() {
        let dir = std::env::temp_dir().join(format!("sector0_lazy_vanish_{}", std::process::id()));
        let dir_88 = dir.join("88.0");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir_88).expect("create temp 88.0");
        let wav = dir_88.join("ephemeral.wav");
        write_test_wav(&wav, 0.25);

        let handle = start_radio_udp_runtime(0, dir.clone()).expect("runtime binds");
        let st = handle
            .status()
            .stations
            .into_iter()
            .find(|s| s.freq_khz == STATION_88_KHZ)
            .expect("88.0 registered");
        assert_eq!(st.track_count, 1);
        assert!(!st.using_beacon);

        // Remove file before first listener joins so background decode hits IO error and falls back cleanly.
        std::fs::remove_file(&wav).expect("remove ephemeral wav");
        handle.update_routing_snapshot(RadioRoutingSnapshot {
            players: vec![PlayerRoutingSnapshot {
                entity: Entity::from_raw_u32(1).expect("entity"),
                net_id: 1,
                session_token: 0xDEAD_BEEF,
                stream_id: 10_001,
                pos: DVec3::ZERO,
                alive: true,
                can_receive: true,
                handheld_present: true,
                handheld_power: true,
                handheld_freq_khz: STATION_88_KHZ,
                handheld_vol: 0.75,
                handheld_squelch: true,
                ptt_active: false,
                enclosure_mult: 1.0,
                seated_vehicle_id: None,
                overhead_voxels: 0,
                j_rx_handheld: 0.0,
                j_tx: 0.0,
            }],
            ..Default::default()
        });

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut fell_back = false;
        while Instant::now() < deadline {
            if handle
                .status()
                .stations
                .iter()
                .any(|s| s.freq_khz == STATION_88_KHZ && s.using_beacon)
            {
                fell_back = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        drop(handle);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            fell_back,
            "missing track file at decode time must gracefully fall back to beacon"
        );
    }

    #[test]
    fn lazy_reload_streams_normalized_audio_over_udp_within_budget() {
        use sector0_radio::adpcm::decode_frame_640;

        let dir = std::env::temp_dir().join(format!("sector0_lazy_reload_{}", std::process::id()));
        let dir_88 = dir.join("88.0");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir_88).expect("create 88.0");
        std::fs::write(dir_88.join("empty.mp3"), b"").expect("write empty");
        std::fs::write(dir_88.join("bad.ogg"), b"NOT_AN_OGG").expect("write bad");

        let handle = start_radio_udp_runtime(0, dir.clone()).expect("runtime binds");
        let port = handle.udp_port();
        let token = 0xAABB_CCDD_1122_3344_u64;
        handle.update_routing_snapshot(RadioRoutingSnapshot {
            players: vec![PlayerRoutingSnapshot {
                entity: Entity::from_raw_u32(7).expect("entity"),
                net_id: 7,
                session_token: token,
                stream_id: 2007,
                pos: DVec3::ZERO,
                alive: true,
                can_receive: true,
                handheld_present: true,
                handheld_power: true,
                handheld_freq_khz: STATION_88_KHZ,
                handheld_vol: 0.75,
                handheld_squelch: true,
                ptt_active: false,
                enclosure_mult: 1.0,
                seated_vehicle_id: None,
                overhead_voxels: 0,
                j_rx_handheld: 0.0,
                j_tx: 0.0,
            }],
            ..Default::default()
        });

        let sock = StdUdpSocket::bind("127.0.0.1:0").expect("client udp");
        sock.set_read_timeout(Some(Duration::from_millis(600)))
            .expect("timeout");
        let ka = encode_udp(&UdpAudioPacket {
            packet_kind: UdpPacketKind::KeepAlive,
            session_token: token,
            stream_id: 0,
            seq: 1,
            freq_khz: 0,
            signal_q_u8: 0,
            detune_u8: 0,
            jammer_u8: 0,
            source_flags: 0,
            receiver_kind: ReceiverKind::OwnHandheld,
            adpcm_step_index: 0,
            adpcm_predictor: 0,
            receiver_id: 0,
            adpcm_payload: None,
        })
        .expect("encode ka");
        sock.send_to(&ka, ("127.0.0.1", port)).expect("send ka");

        // Add quiet 0.20-amp WAV and reload; verify track count & normalized peak (> 14_000).
        write_test_wav(&dir_88.join("track_a.wav"), 1.5);
        let reloaded = handle.reload_blocking().expect("reload succeeds");
        let st88 = reloaded
            .iter()
            .find(|s| s.freq_khz == STATION_88_KHZ)
            .expect("88.0 present");
        assert_eq!(st88.track_count, 1);
        assert!(!st88.using_beacon);

        std::thread::sleep(Duration::from_millis(120));
        let mut buf = [0_u8; 512];
        let mut max_peak = 0_i32;
        for _ in 0..12 {
            if let Ok((len, _)) = sock.recv_from(&mut buf) {
                let pkt = decode_udp(&buf[..len]).expect("decode rx");
                if let Some(payload) = pkt.adpcm_payload.as_ref() {
                    let pcm = decode_frame_640(payload, pkt.adpcm_predictor, pkt.adpcm_step_index)
                        .expect("adpcm");
                    for s in pcm {
                        max_peak = max_peak.max(i32::from(s).abs());
                    }
                }
            }
        }
        drop(handle);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            max_peak > 14_000,
            "normalized lazy-decoded audio must exceed 14000 peak, got {max_peak}"
        );
    }

    #[test]
    fn monotonic_40ms_deadline_sustains_25hz_stream_without_windows_timer_drift() {
        let dir = std::env::temp_dir().join(format!("sector0_pacing_25hz_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let handle = start_radio_udp_runtime(0, dir.clone()).expect("udp runtime");
        let port = handle.udp_port();
        let token = 0x5151_2525_ABCD_0001_u64;

        handle.update_routing_snapshot(RadioRoutingSnapshot {
            players: vec![PlayerRoutingSnapshot {
                entity: Entity::from_raw_u32(11).expect("entity"),
                net_id: 11,
                session_token: token,
                stream_id: 21000,
                pos: DVec3::ZERO,
                alive: true,
                can_receive: true,
                handheld_present: true,
                handheld_power: true,
                handheld_freq_khz: STATION_88_KHZ,
                handheld_vol: 0.75,
                handheld_squelch: true,
                ptt_active: false,
                enclosure_mult: 1.0,
                seated_vehicle_id: None,
                overhead_voxels: 0,
                j_rx_handheld: 0.0,
                j_tx: 0.0,
            }],
            ..Default::default()
        });

        let sock = StdUdpSocket::bind("127.0.0.1:0").expect("client udp");
        sock.set_read_timeout(Some(Duration::from_millis(120)))
            .expect("timeout");
        let ka = encode_udp(&UdpAudioPacket {
            packet_kind: UdpPacketKind::KeepAlive,
            session_token: token,
            stream_id: 0,
            seq: 1,
            freq_khz: 0,
            signal_q_u8: 0,
            detune_u8: 0,
            jammer_u8: 0,
            source_flags: 0,
            receiver_kind: ReceiverKind::OwnHandheld,
            adpcm_step_index: 0,
            adpcm_predictor: 0,
            receiver_id: 0,
            adpcm_payload: None,
        })
        .expect("encode ka");
        sock.send_to(&ka, ("127.0.0.1", port)).expect("send ka");

        // Wait for first packet, then count packets over an exact 600 ms window (expect ~15 frames @ 25 Hz, NOT ~12 @ 21 Hz).
        let mut buf = [0_u8; 512];
        let (first_len, _) = sock.recv_from(&mut buf).expect("first audio frame");
        let first_pkt = decode_udp(&buf[..first_len]).expect("decode first");
        let mut prev_seq = first_pkt.seq;

        let window_start = Instant::now();
        let mut count = 0_usize;
        while window_start.elapsed() < Duration::from_millis(600) {
            if let Ok((len, _)) = sock.recv_from(&mut buf) {
                let pkt = decode_udp(&buf[..len]).expect("decode rx");
                assert_eq!(
                    pkt.seq,
                    prev_seq.wrapping_add(1),
                    "frames must stay sequential"
                );
                prev_seq = pkt.seq;
                count += 1;
            }
        }
        drop(handle);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            (14..=17).contains(&count),
            "expected ~15 frames in 600 ms (25.0 Hz exact), got {count}"
        );
    }

    #[test]
    fn resolve_radio_stations_dir_skips_empty_worktree_dir_for_populated_parent() {
        let root = std::env::temp_dir().join(format!("sector0_radio_resolve_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let parent_tracks = root.join("radio_stations/88.0");
        let worktree = root.join(".worktrees/branch");
        let empty_wt = worktree.join("radio_stations/88.0");
        std::fs::create_dir_all(&parent_tracks).expect("parent dir");
        std::fs::create_dir_all(&empty_wt).expect("worktree dir");
        std::fs::write(empty_wt.join("README.txt"), "empty").expect("readme");
        std::fs::write(parent_tracks.join("track.mp3"), [0_u8; 4]).expect("mp3");

        let resolved = resolve_radio_stations_dir(&worktree);
        assert_eq!(
            std::fs::canonicalize(&resolved).expect("canon resolved"),
            std::fs::canonicalize(root.join("radio_stations")).expect("canon parent")
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
