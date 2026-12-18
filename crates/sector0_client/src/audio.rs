pub(crate) mod arsenal;
pub mod ballistics;
mod environment;
mod listener;
mod output;
mod propagation;
pub mod qa_mix;
pub mod radio_stream;
pub(crate) mod steps;
mod weather;

use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_client_world::column_store::ColumnStore;

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use kira::{
    AudioManager, AudioManagerSettings, Decibels, DefaultBackend, PlaybackRate, Tween,
};
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_network::client::ConnectionEnded;
use sector0_data::ModuleKind;
use sector0_data::ammo::ShellKind;
use sector0_data::vehicle::{ChassisKind, EngineKind, NationId, WeaponRole};
use sector0_protocol::ServerMessage;
use sector0_protocol::messages::{
    CrewVoiceKind, EXT_FLAG_DEPLOYING, EXT_FLAG_POD_RELOADING, EXT_FLAG_UNDEPLOYING, ImpactKind,
    LifeStateKind, NPC_AI_EXT_HEALING, NPC_AI_EXT_MED_BANDAGE, NPC_AI_EXT_MED_MASK,
    NPC_AI_EXT_MED_PAINKILLER, NPC_AI_EXT_MED_SHIFT, NPC_AI_EXT_MED_TOURNIQUET,
    NPC_AI_EXT_THROWING_GRENADE, NPC_AI_FLAG_DOWNED, NPC_AI_FLAG_RELOADING,
    NPC_SKIN_VISUAL_BANDIT, NPC_SKIN_VISUAL_NATO_PMC, NPC_SKIN_VISUAL_RU_RATNIK,
    NPC_WEAPON_VISUAL_AWM, NPC_WEAPON_VISUAL_DEAGLE, NPC_WEAPON_VISUAL_GLOCK17,
    NPC_WEAPON_VISUAL_M4A1, NPC_WEAPON_VISUAL_SVDS, NpcPosture, RagdollNpcEntry,
    UAV_FLAG_EW_LOST_LINK, UavFlightPhase, VOCAL_COMBAT_CONTACT, VOCAL_COMBAT_DEATH,
    VOCAL_COMBAT_FLANKING, VOCAL_COMBAT_GRENADE_INCOMING, VOCAL_COMBAT_GRENADE_OUT,
    VOCAL_COMBAT_HEALING, VOCAL_COMBAT_HEARD_SOLO, VOCAL_COMBAT_HEARD_SQUAD, VOCAL_COMBAT_HURT,
    VOCAL_COMBAT_MAN_DOWN, VOCAL_COMBAT_RELOADING, VOCAL_COMBAT_SEARCHING, VOCAL_COMBAT_SMOKE_OUT,
    VOCAL_COMBAT_SUPPRESSING, VOCAL_EXERTION_BREATH, VOCAL_JUMP_EFFORT, VOCAL_PAIN_BLEED_WEAK,
    VOCAL_PAIN_BURN, VOCAL_PAIN_FRACTURE, VOCAL_PAIN_SHARP_HIT, VOCAL_PAIN_STOMACH_NAUSEA,
    VehicleCueKind,
};
use sector0_radio::adpcm::decode_frame_640;
use sector0_radio::udp_wire::decode_udp;
use sector0_radio::{AUDIO_SAMPLE_RATE_HZ, UdpPacketKind};

use crate::infantry::state::InfantryControlState;
use crate::protocol_bridge::{Sector0ClientWorldState, Sector0ServerEvent};
use crate::tactical::radio_ew::RadioEwState;
use crate::tactical::uav::{
    UavControlState, active_uav_record, active_uav_telemetry, compute_uav_signal_noise,
};
use crate::vehicle::catalog::VehicleSpecCatalog;
use crate::vehicle::control::VehicleControlState;

#[derive(Message, Clone, Debug)]
pub struct PlaySoundRequest {
    /// Relative path under `sounds/`, e.g. `"abrams/cannon_120mm_ext.ogg"`.
    pub relative_path: String,
}

/// Dry UI sounds with authored gain and rate, independent of world attenuation.
#[derive(Message, Clone, Copy, Debug)]
pub struct InterfaceCue {
    pub clip: &'static str,
    pub gain: f32,
    pub rate: f32,
}

/// Exclusive local tank crew voice line (stops any previous active crew line before playing).
#[derive(Message, Clone, Debug)]
pub(crate) struct CrewVoiceRequest {
    pub relative_path: String,
    pub gain: f32,
}

/// Spatial one-shot, emitted at its world position and delayed once at playback.
#[derive(Message, Clone)]
pub struct SpatialSound {
    pub npc_fall: Option<(u32, u16)>,
    pub clip: Cow<'static, str>,
    pub pos: glam::DVec3,
    pub gain: f32,
    pub rate: f32,
}
pub(crate) use SpatialSound as FallSound;

// Sentinel generations inside `SpatialSound::npc_fall` so combat NPC voice lines
// are tracked per-NPC and cut off immediately on death without altering `SpatialSound`.
const NPC_VOCAL_LIVE_GEN: u16 = u16::MAX;
const NPC_VOCAL_DEATH_GEN: u16 = u16::MAX - 1;

fn is_npc_vocal_gen(generation: u16) -> bool {
    generation == NPC_VOCAL_LIVE_GEN || generation == NPC_VOCAL_DEATH_GEN
}

fn npc_posture_is_dead(posture: sector0_protocol::messages::NpcPosture) -> bool {
    use sector0_protocol::messages::NpcPosture;
    matches!(
        posture,
        NpcPosture::DeadIntact | NpcPosture::DeadCrushed | NpcPosture::DeadTornOpen
    )
}

// The decoded object contact peaks above full scale. Keep headroom for
// spatial panning and the room return, without rewriting the recording.
const OBJECT_CONTACT_GAIN: f32 = 0.5;

/// Decoded 16 kHz mono PCM frame (e.g. incoming UDP radio/voice RX) for direct `kira` playback.
#[derive(Message, Clone, Debug)]
pub struct PlayPcmFrameRequest {
    pub samples: Vec<i16>,
    pub sample_rate_hz: u32,
    pub gain: f32,
}

/// Maps all 18 `CrewVoiceKind` variants × `NationId` (`usa`/`ru`/`de`) to exact `.ogg` clip paths.
#[must_use]
pub fn crew_voice_clip_path(nation: NationId, kind: CrewVoiceKind, variant_seed: u32) -> String {
    let dir = match nation {
        NationId::Usa => "usa",
        NationId::Ru => "ru",
        NationId::De => "de",
    };
    let stem = match kind {
        CrewVoiceKind::Penetration => "penetration",
        CrewVoiceKind::Ricochet => "ricochet",
        CrewVoiceKind::NonPen => "non_pen",
        CrewVoiceKind::TargetDestroyed => "target_destroyed",
        CrewVoiceKind::Loaded => "loaded",
        CrewVoiceKind::TrackBroken => "track_broken",
        CrewVoiceKind::FireAlert => "fire_alert",
        CrewVoiceKind::BarrelDamaged => "barrel_damaged",
        CrewVoiceKind::RangeMeasured => "range_measured",
        CrewVoiceKind::RepairStarted => "repair_started",
        CrewVoiceKind::RepairDone => "repair_done",
        CrewVoiceKind::Deploying => "deploying",
        CrewVoiceKind::Deployed => "deployed",
        CrewVoiceKind::SalvoAway => "salvo_away",
        CrewVoiceKind::TargetBlocked => "target_blocked",
        CrewVoiceKind::CabHazard => "cab_hazard",
        CrewVoiceKind::PodReloading => "pod_reloading",
        CrewVoiceKind::TireBlown => "tire_blown",
    };
    let idx = (variant_seed % 5) + 1;
    format!("crew/{dir}/{stem}_{idx}.ogg")
}

/// Full decoded UDP radio RX frame including DSP-processed PCM, signal quality, and EW jammer level.
#[derive(Debug, Clone)]
pub struct DecodedRadioRx {
    pub samples: Vec<i16>,
    pub gain: f32,
    pub signal_q: f32,
    pub jammer_01: f32,
    pub receiver_kind: sector0_radio::ReceiverKind,
    pub receiver_id: u32,
    pub stream_id: u32,
}

/// Decodes a `ServerRadioRx` UDP datagram (`S0` v1 + 320-byte IMA-ADPCM), applies radio DSP
/// soft-clipping and EW jamming static/crackle (including `JAMMER_NOISE_STREAM_ID` packets where
/// `signal_q == 0 && jammer > 0`), and returns the processed frame.
#[must_use]
pub fn decode_udp_radio_rx_frame_ex(bytes: &[u8], rng_seed: &mut u32) -> Option<DecodedRadioRx> {
    decode_radio_rx_for_session(bytes, rng_seed, None)
}

pub(crate) fn decode_radio_rx_for_session(
    bytes: &[u8],
    rng_seed: &mut u32,
    token: Option<u64>,
) -> Option<DecodedRadioRx> {
    let pkt = decode_udp(bytes).ok()?;
    if pkt.packet_kind != UdpPacketKind::ServerRadioRx
        || token.is_some_and(|t| t != pkt.session_token)
    {
        return None;
    }
    let payload = pkt.adpcm_payload.as_ref()?;
    let mut samples = decode_frame_640(payload, pkt.adpcm_predictor, pkt.adpcm_step_index)
        .ok()?
        .to_vec();
    let sig_q = f32::from(pkt.signal_q_u8) / 255.0;
    let jam = f32::from(pkt.jammer_u8) / 255.0;
    let detune = f32::from(pkt.detune_u8) / 255.0;

    // Apply radio DSP: soft saturation + gentle VHF band-passed weak-signal/EW static (~350..3000 Hz).
    let voice_att = (sig_q * (1.0 - jam * 0.72) * (1.0 - detune * 0.55)).clamp(0.0, 1.0);
    let static_amp =
        (jam * 0.42 + (1.0 - sig_q) * sig_q.min(0.25) * 0.25 + detune * 0.22).clamp(0.0, 0.55);
    let mut s = (*rng_seed).max(1);
    let mut bp_lp = 0.0_f32;
    let mut bp_hp_dc = 0.0_f32;
    for (i, sample) in samples.iter_mut().enumerate() {
        let v = (f32::from(*sample) / 32768.0) * 1.15;
        let sat = v.tanh() * voice_att;
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        let white = ((s & 0xFFFF) as f32 / 32768.0) - 1.0;
        // 16 kHz gentle VHF band-pass: 1-pole LP (~3.0 kHz) minus 1-pole DC/sub-bass (~350 Hz).
        bp_lp += (white - bp_lp) * 0.54;
        bp_hp_dc += (bp_lp - bp_hp_dc) * 0.12;
        let band_noise = (bp_lp - bp_hp_dc) * 1.15;
        let pulse = if jam > 0.25 && ((i / 32) % 3 == 0) {
            1.35
        } else {
            0.75
        };
        let mixed = (sat + band_noise * static_amp * pulse).clamp(-0.98, 0.98);
        *sample = (mixed * 32767.0) as i16;
    }
    *rng_seed = s;

    let gain = voice_att.max(if jam >= 0.12 {
        (jam * 0.75).clamp(0.15, 0.85)
    } else {
        0.0
    });
    Some(DecodedRadioRx {
        samples,
        gain,
        signal_q: sig_q,
        jammer_01: jam,
        receiver_kind: pkt.receiver_kind,
        receiver_id: pkt.receiver_id,
        stream_id: pkt.stream_id,
    })
}

/// Decodes a `ServerRadioRx` UDP datagram (`S0` v1 + 320-byte IMA-ADPCM) into 640 PCM samples + linear gain.
#[must_use]
pub fn decode_udp_radio_rx_frame(bytes: &[u8]) -> Option<(Vec<i16>, f32)> {
    let mut seed = 0x5E04_1234;
    let dec = decode_udp_radio_rx_frame_ex(bytes, &mut seed)?;
    Some((dec.samples, dec.gain))
}

const MIC_CAPACITY: usize = sector0_radio::AUDIO_FRAME_SAMPLES * 4;

#[derive(Debug)]
struct MicBuffer {
    rate: u32,
    phase: u32,
    sum: f32,
    reset_partial: bool,
    samples: VecDeque<i16>,
}

impl MicBuffer {
    fn new(rate: u32) -> Self {
        Self {
            rate: rate.max(8_000),
            phase: 0,
            sum: 0.,
            reset_partial: false,
            samples: VecDeque::with_capacity(MIC_CAPACITY),
        }
    }

    fn reset(&mut self) {
        self.reset_partial = true;
        self.samples.clear();
        self.phase = 0;
        self.sum = 0.;
    }

    // Integrate each mono input sample over its share of a 16 kHz sample.
    // Integer phase keeps the packet clock exact across arbitrary callback sizes.
    fn push<T: Copy>(&mut self, data: &[T], channels: usize, convert: impl Fn(T) -> f32) {
        for frame in data.chunks_exact(channels.max(1)) {
            let mono = frame.iter().copied().map(&convert).sum::<f32>() / frame.len() as f32;
            let mono = if mono.is_finite() {
                mono.clamp(-1., 1.)
            } else {
                0.
            };
            let mut left = u32::from(AUDIO_SAMPLE_RATE_HZ);
            while left != 0 {
                let part = left.min(self.rate - self.phase);
                self.sum += mono * part as f32;
                self.phase += part;
                left -= part;
                if self.phase == self.rate {
                    if self.samples.len() >= MIC_CAPACITY {
                        self.samples.pop_front();
                        self.reset_partial = true;
                    }
                    self.samples
                        .push_back((self.sum / self.rate as f32 * 32767.) as i16);
                    self.sum = 0.;
                    self.phase = 0;
                }
            }
        }
    }
}

#[derive(Debug, Default)]
struct MicStreamState {
    buffer: Mutex<Option<MicBuffer>>,
    device_name: std::sync::OnceLock<String>,
    error: std::sync::OnceLock<String>,
    discontinuity: std::sync::atomic::AtomicBool,
}

impl MicStreamState {
    // Never block the audio callback on the game thread or lock per sample.
    fn capture<T: Copy>(&self, data: &[T], channels: usize, convert: impl Fn(T) -> f32) {
        use std::sync::atomic::Ordering;
        let Ok(mut guard) = self.buffer.try_lock() else {
            self.discontinuity.store(true, Ordering::Relaxed);
            return;
        };
        if let Some(buffer) = guard.as_mut() {
            if self.discontinuity.swap(false, Ordering::Relaxed) {
                buffer.reset();
            }
            buffer.push(data, channels, convert);
        }
    }

    fn on_error(&self, err: cpal::Error) {
        match err.kind() {
            cpal::ErrorKind::Xrun | cpal::ErrorKind::DeviceChanged => {
                self.discontinuity
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
            cpal::ErrorKind::RealtimeDenied => tracing::debug!("microphone: {err}"),
            _ => {
                let _ = self.error.set(err.to_string());
            }
        }
    }
}

/// Opening an input device can take hundreds of milliseconds. The worker owns
/// the stream only while push-to-talk is held and never blocks the game loop.
pub struct MicCaptureHandle {
    state: Arc<MicStreamState>,
    _lifetime: std::sync::mpsc::Sender<()>,
}

impl std::fmt::Debug for MicCaptureHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MicCaptureHandle")
            .field("device_name", &self.device_name())
            .finish_non_exhaustive()
    }
}

impl MicCaptureHandle {
    pub fn try_start_default() -> Result<Self, String> {
        let state = Arc::new(MicStreamState::default());
        let worker = Arc::clone(&state);
        let (lifetime, stop) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("sector0-mic-capture".to_owned())
            .spawn(move || {
                if let Err(error) = Self::run(&worker, stop) {
                    let _ = worker.error.set(error);
                }
            })
            .map_err(|e| format!("spawn mic thread: {e}"))?;
        Ok(Self {
            state,
            _lifetime: lifetime,
        })
    }

    fn run(state: &Arc<MicStreamState>, stop: std::sync::mpsc::Receiver<()>) -> Result<(), String> {
        let device = cpal::default_host()
            .default_input_device()
            .ok_or_else(|| "no default input audio device".to_owned())?;
        let name = device
            .description()
            .map(|d| d.name().to_owned())
            .unwrap_or_else(|_| "default_mic".to_owned());
        let supported = device
            .default_input_config()
            .map_err(|e| format!("default_input_config: {e}"))?;
        let channels = usize::from(supported.channels().max(1));
        let format = supported.sample_format();
        state
            .buffer
            .lock()
            .map_err(|_| "mic buffer unavailable")?
            .replace(MicBuffer::new(supported.sample_rate()));
        let config: cpal::StreamConfig = supported.into();
        let data_state = Arc::clone(state);
        let error_state = Arc::clone(state);
        let err_cb = move |err| error_state.on_error(err);
        let stream = match format {
            cpal::SampleFormat::F32 => device.build_input_stream(
                config,
                move |data: &[f32], _| data_state.capture(data, channels, |v| v),
                err_cb,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_input_stream(
                config,
                move |data: &[i16], _| {
                    data_state.capture(data, channels, |v| f32::from(v) / 32768.)
                },
                err_cb,
                None,
            ),
            cpal::SampleFormat::U16 => device.build_input_stream(
                config,
                move |data: &[u16], _| {
                    data_state.capture(data, channels, |v| (f32::from(v) - 32768.) / 32768.)
                },
                err_cb,
                None,
            ),
            other => return Err(format!("unsupported mic format: {other:?}")),
        }
        .map_err(|e| format!("build_input_stream: {e}"))?;
        if matches!(
            stop.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        ) {
            return Ok(());
        }
        stream.play().map_err(|e| format!("mic stream.play: {e}"))?;
        let _ = state.device_name.set(name);
        let _ = stop.recv();
        drop(stream);
        Ok(())
    }

    pub fn device_name(&self) -> Option<&str> {
        self.state.device_name.get().map(String::as_str)
    }

    pub fn error(&self) -> Option<&str> {
        self.state.error.get().map(String::as_str)
    }

    pub fn drain_into(&self, dst: &mut Vec<i16>, max_samples: usize) {
        if let Ok(mut slot) = self.state.buffer.lock()
            && let Some(buffer) = slot.as_mut()
        {
            if self
                .state
                .discontinuity
                .swap(false, std::sync::atomic::Ordering::Relaxed)
            {
                buffer.reset();
            }
            if std::mem::take(&mut buffer.reset_partial) {
                dst.clear();
            }
            let take = buffer.samples.len().min(max_samples);
            dst.extend(buffer.samples.drain(..take));
        }
    }
}

#[derive(Resource, Default, Debug)]
pub struct AudioMetrics {
    pub observer_loops: usize,
    pub loudest_observer_gain: f32,
    pub loudest_observer_pan: f32,
    /// Delay in seconds, playback rate, low-pass cutoff in Hz, wall depth.
    pub observer_acoustics: [f32; 4],
    pub room_openness: f32,
    pub room_reflections: usize,
    pub room_tail: f32,
    /// Average time in the room effect per 10 ms of audio.
    pub room_dsp_us: f32,
    pub backend_ready: bool,
    /// Mono samples accepted by the mixer, distinct from received UDP frames.
    pub pcm_submitted: u64,
    pub pcm_skipped: u64,
    pub sounds_played_total: u64,
    pub thunder_sounds_started: u64,
    pub fall_sounds_started: u64,
    pub last_fall_sound: Option<&'static str>,
    pub steps_started: u64,
    pub last_step: Option<&'static str>,
    pub npc_voices_started: u64,
    pub npc_voices_cancelled: u64,
    pub npc_voices_active: usize,
    pub cached_clips: usize,
    pub active_loops: usize,
    pub last_error: Option<String>,
}

struct VehicleLoopHandles {
    spec_id: String,
    engine_idle: Option<StaticSoundHandle>,
    engine_high: Option<StaticSoundHandle>,
    tracks_roll: Option<StaticSoundHandle>,
    turret_traverse: Option<StaticSoundHandle>,
    blowout_fire: Option<StaticSoundHandle>,
    wreck_fire: Option<StaticSoundHandle>,
    field_repair: Option<StaticSoundHandle>,
    idle_vol: f32,
    idle_pitch: f32,
    high_vol: f32,
    high_pitch: f32,
    roll_vol: f32,
    roll_pitch: f32,
    trav_vol: f32,
    trav_pitch: f32,
    trav_smoothed_ang: f32,
    traverse_active: bool,
    blowout_vol: f32,
    wreck_vol: f32,
    repair_vol: f32,
}

impl VehicleLoopHandles {
    fn stop_all(&mut self) {
        for h in [
            self.engine_idle.as_mut(),
            self.engine_high.as_mut(),
            self.tracks_roll.as_mut(),
            self.turret_traverse.as_mut(),
            self.blowout_fire.as_mut(),
            self.wreck_fire.as_mut(),
            self.field_repair.as_mut(),
        ]
        .into_iter()
        .flatten()
        {
            h.stop(Tween::default());
        }
    }

    fn active_count(&self) -> usize {
        [
            self.engine_idle.is_some(),
            self.engine_high.is_some(),
            self.tracks_roll.is_some(),
            self.turret_traverse.is_some(),
            self.blowout_fire.is_some(),
            self.wreck_fire.is_some(),
            self.field_repair.is_some(),
        ]
        .into_iter()
        .filter(|b| *b)
        .count()
    }
}

#[derive(Default)]
struct TacticalLoopHandles {
    nearby: HashMap<u32, propagation::Channel>,
    uav_spec: String,
    uav_prop: Option<StaticSoundHandle>,
    ew_hum: Option<StaticSoundHandle>,
    radio_static: Option<StaticSoundHandle>,
    nvg_hum: Option<StaticSoundHandle>,
    med_heartbeat: Option<StaticSoundHandle>,
    med_breath: Option<StaticSoundHandle>,
    concussion_ring: Option<StaticSoundHandle>,
}

impl TacticalLoopHandles {
    fn stop_all(&mut self) {
        self.nearby.clear();
        self.uav_spec.clear();
        for slot in [
            &mut self.uav_prop,
            &mut self.ew_hum,
            &mut self.radio_static,
            &mut self.nvg_hum,
            &mut self.med_heartbeat,
            &mut self.med_breath,
            &mut self.concussion_ring,
        ] {
            if let Some(mut h) = slot.take() {
                h.stop(Tween::default());
            }
        }
    }
}

#[derive(Resource, Clone, Debug)]
struct AudioSoundsRoot(PathBuf);

const GRENADE_MECHANISM_MAX_RANGE_M: f32 = 18.0;
const NPC_AUDIO_CULL_RANGE_M: f32 = 38.0;
const ENTITY_VOCAL_COOLDOWN_S: f32 = 1.5;
const MAX_REMOTE_VOCALS_PER_FRAME: usize = 8;

#[must_use]
fn spatial_max_range_m(clip: &str) -> f32 {
    if matches!(clip, "grenade/pin_pull.ogg" | "grenade/spoon_pop.ogg") {
        GRENADE_MECHANISM_MAX_RANGE_M
    } else if matches!(
        clip,
        "uav/shahed_dive_scream.ogg" | "uav/lancet_dive_whine.ogg"
    ) {
        450.0
    } else if clip == "uav/catapult_launch.ogg" {
        90.0
    } else if clip == "uav/drop_servo_click.ogg" {
        75.0
    } else if matches!(clip, "ew/destroyed_sparks.ogg" | "weapon/barrel_hot_sizzle.ogg") {
        65.0
    } else if clip.starts_with("npc/voice/")
        || clip.starts_with("crew/")
        || clip.starts_with("med/voice/")
        || clip.starts_with("player/voice/")
        || clip.starts_with("med/fx/")
        || clip.starts_with("weapon/tarkov_")
        || clip.starts_with("weapon/pistol_")
        || clip.starts_with("weapon/svds_")
        || clip.starts_with("weapon/awm_")
        || clip == "weapon/mag_load_click.ogg"
        || clip.starts_with("player/vault_whoosh_")
        || clip.starts_with("gear/rattle_heavy_")
    {
        NPC_AUDIO_CULL_RANGE_M
    } else {
        28.0
    }
}

#[must_use]
fn is_combat_vocal(vocal_kind: u8) -> bool {
    (VOCAL_COMBAT_CONTACT..=VOCAL_COMBAT_DEATH).contains(&vocal_kind)
}

#[must_use]
fn npc_voice_bank(skin_visual_id: Option<u8>) -> &'static str {
    match skin_visual_id {
        Some(NPC_SKIN_VISUAL_NATO_PMC) => "usa",
        Some(NPC_SKIN_VISUAL_BANDIT) => "scav",
        Some(NPC_SKIN_VISUAL_RU_RATNIK) => "ru",
        _ => "ru",
    }
}

/// Ordered table of all 14 combat vocal tags (`7..=20`) for lazy `read_dir` voice discovery.
/// `grenade_incoming` precedes `grenade` so `grenade_incoming_*.ogg` never matches `grenade_*`.
const COMBAT_VOCAL_SCAN_ORDER: &[(u8, &[&str])] = &[
    (VOCAL_COMBAT_GRENADE_INCOMING, &["grenade_incoming"]),
    (VOCAL_COMBAT_GRENADE_OUT, &["grenade_out", "grenade"]),
    (VOCAL_COMBAT_SMOKE_OUT, &["smoke_out", "smoke"]),
    (VOCAL_COMBAT_HEARD_SQUAD, &["heard_squad"]),
    (VOCAL_COMBAT_HEARD_SOLO, &["heard_solo"]),
    (VOCAL_COMBAT_MAN_DOWN, &["man_down"]),
    (VOCAL_COMBAT_CONTACT, &["contact"]),
    (VOCAL_COMBAT_RELOADING, &["reloading"]),
    (VOCAL_COMBAT_FLANKING, &["flanking"]),
    (VOCAL_COMBAT_SUPPRESSING, &["suppressing"]),
    (VOCAL_COMBAT_HEALING, &["healing"]),
    (VOCAL_COMBAT_SEARCHING, &["searching"]),
    (VOCAL_COMBAT_HURT, &["hurt"]),
    (VOCAL_COMBAT_DEATH, &["death"]),
];

#[must_use]
fn classify_voice_filename(file_name: &str) -> Option<u8> {
    let lower = file_name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".ogg")?;
    for &(vocal_kind, prefixes) in COMBAT_VOCAL_SCAN_ORDER {
        for &prefix in prefixes {
            if stem == prefix
                || stem
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('_'))
            {
                return Some(vocal_kind);
            }
        }
    }
    None
}

#[must_use]
fn classify_voice_subdir(dir_name: &str) -> Option<u8> {
    let lower = dir_name.to_ascii_lowercase();
    for &(vocal_kind, prefixes) in COMBAT_VOCAL_SCAN_ORDER {
        if prefixes.iter().any(|&p| lower == p) {
            return Some(vocal_kind);
        }
    }
    None
}

fn scan_voice_bank_dir(
    root: &Path,
    bank: &'static str,
    out: &mut HashMap<(&'static str, u8), Vec<String>>,
) {
    let bank_dir = root.join("npc").join("voice").join(bank);
    let Ok(entries) = std::fs::read_dir(&bank_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if ft.is_file() {
            if let Some(kind) = classify_voice_filename(&name) {
                out.entry((bank, kind))
                    .or_default()
                    .push(format!("npc/voice/{bank}/{name}"));
            }
        } else if ft.is_dir()
            && let Some(kind) = classify_voice_subdir(&name)
            && let Ok(sub_entries) = std::fs::read_dir(entry.path())
        {
            for sub in sub_entries.flatten() {
                if sub.file_type().is_ok_and(|t| t.is_file())
                    && let Some(sub_name) = sub.file_name().to_str()
                    && sub_name.to_ascii_lowercase().ends_with(".ogg")
                {
                    out.entry((bank, kind))
                        .or_default()
                        .push(format!("npc/voice/{bank}/{name}/{sub_name}"));
                }
            }
        }
    }
}

/// Infantry-only fallback clips when no custom STALKER `.ogg` pack is installed in `npc/voice/`.
/// Never plays tank `crew/` lines; speech-only barks return `None` cleanly until a voice pack is added.
#[must_use]
fn fallback_combat_voice_clip(
    _bank: &str,
    vocal_kind: u8,
    variant_seed: usize,
) -> Option<&'static str> {
    match vocal_kind {
        VOCAL_COMBAT_GRENADE_OUT => Some(
            [
                "player/voice/jump_effort_1.ogg",
                "player/voice/jump_effort_2.ogg",
                "player/voice/jump_effort_3.ogg",
                "player/voice/jump_effort_4.ogg",
            ][variant_seed % 4],
        ),
        VOCAL_COMBAT_SMOKE_OUT => Some(
            [
                "player/vault_whoosh_1.ogg",
                "player/vault_whoosh_2.ogg",
                "player/vault_whoosh_3.ogg",
            ][variant_seed % 3],
        ),
        VOCAL_COMBAT_MAN_DOWN | VOCAL_COMBAT_HURT => Some(
            [
                "med/voice/pain_sharp_hit_1.ogg",
                "med/voice/pain_sharp_hit_2.ogg",
                "med/voice/pain_sharp_hit_3.ogg",
                "med/voice/pain_sharp_hit_4.ogg",
                "med/voice/pain_sharp_hit_5.ogg",
            ][variant_seed % 5],
        ),
        VOCAL_COMBAT_DEATH => Some(
            [
                "med/voice/pain_groan_1.ogg",
                "med/voice/pain_groan_2.ogg",
                "med/voice/pain_groan_3.ogg",
                "med/voice/pain_groan_4.ogg",
            ][variant_seed % 4],
        ),
        VOCAL_COMBAT_RELOADING => Some(
            [
                "weapon/tarkov_mag_check.ogg",
                "weapon/mag_load_click.ogg",
            ][variant_seed % 2],
        ),
        VOCAL_COMBAT_HEALING => Some(
            [
                "player/voice/exertion_breath_1.ogg",
                "player/voice/exertion_breath_2.ogg",
                "player/voice/exertion_breath_3.ogg",
                "med/fx/bandage_tear.ogg",
            ][variant_seed % 4],
        ),
        // Speech barks stay silent rather than playing mismatched tank crew chatter when no voice pack is installed.
        _ => None,
    }
}

#[must_use]
fn standard_vocal_clip(vocal_kind: u8, n: usize) -> &'static str {
    match vocal_kind {
        VOCAL_PAIN_SHARP_HIT => [
            "med/voice/pain_sharp_hit_1.ogg",
            "med/voice/pain_sharp_hit_2.ogg",
            "med/voice/pain_sharp_hit_3.ogg",
            "med/voice/pain_sharp_hit_4.ogg",
            "med/voice/pain_sharp_hit_5.ogg",
        ][n % 5],
        VOCAL_PAIN_FRACTURE => [
            "med/voice/pain_fracture_1.ogg",
            "med/voice/pain_fracture_2.ogg",
            "med/voice/pain_fracture_3.ogg",
            "med/voice/pain_fracture_4.ogg",
        ][n % 4],
        VOCAL_PAIN_BLEED_WEAK => [
            "med/voice/pain_bleed_weak_1.ogg",
            "med/voice/pain_bleed_weak_2.ogg",
            "med/voice/pain_bleed_weak_3.ogg",
            "med/voice/pain_bleed_weak_4.ogg",
            "med/voice/pain_bleed_weak_5.ogg",
        ][n % 5],
        VOCAL_PAIN_BURN => [
            "med/voice/pain_burn_1.ogg",
            "med/voice/pain_burn_2.ogg",
            "med/voice/pain_burn_3.ogg",
            "med/voice/pain_burn_4.ogg",
        ][n % 4],
        VOCAL_PAIN_STOMACH_NAUSEA => [
            "med/voice/pain_stomach_nausea_1.ogg",
            "med/voice/pain_stomach_nausea_2.ogg",
            "med/voice/pain_stomach_nausea_3.ogg",
            "med/voice/pain_stomach_nausea_4.ogg",
        ][n % 4],
        VOCAL_EXERTION_BREATH => [
            "player/voice/exertion_breath_1.ogg",
            "player/voice/exertion_breath_2.ogg",
            "player/voice/exertion_breath_3.ogg",
            "player/voice/exertion_breath_4.ogg",
            "player/voice/exertion_breath_5.ogg",
        ][n % 5],
        VOCAL_JUMP_EFFORT => [
            "player/voice/jump_effort_1.ogg",
            "player/voice/jump_effort_2.ogg",
            "player/voice/jump_effort_3.ogg",
            "player/voice/jump_effort_4.ogg",
        ][n % 4],
        _ => [
            "med/voice/pain_groan_1.ogg",
            "med/voice/pain_groan_2.ogg",
            "med/voice/pain_groan_3.ogg",
            "med/voice/pain_groan_4.ogg",
        ][n % 4],
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ResolvedCombatVoice {
    clip: Cow<'static, str>,
    is_dedicated: bool,
}

#[derive(Default)]
struct VocalRouterState {
    counters: [[u32; 32]; 2],
    entity_last_vocal_s: HashMap<u32, f32>,
    cached_root: Option<PathBuf>,
    dedicated_cache: HashMap<(&'static str, u8), Vec<String>>,
}

impl VocalRouterState {
    fn ensure_scanned(&mut self, root: &Path) {
        if self.cached_root.as_deref() == Some(root) {
            return;
        }
        self.cached_root = Some(root.to_path_buf());
        self.dedicated_cache.clear();
        if root.join("npc").join("voice").is_dir() {
            for bank in ["ru", "scav", "usa"] {
                scan_voice_bank_dir(root, bank, &mut self.dedicated_cache);
            }
            for clips in self.dedicated_cache.values_mut() {
                clips.sort();
                clips.dedup();
            }
        }
    }

    fn try_acquire_entity_cooldown(&mut self, entity_id: u32, now_s: f32) -> bool {
        let now_s = if now_s.is_finite() { now_s } else { 0.0 };
        if let Some(&prev_s) = self.entity_last_vocal_s.get(&entity_id)
            && now_s >= prev_s
            && now_s - prev_s < ENTITY_VOCAL_COOLDOWN_S
        {
            return false;
        }
        if self.entity_last_vocal_s.len() > 256 {
            self.entity_last_vocal_s
                .retain(|_, t| now_s >= *t && now_s - *t < 10.0);
        }
        self.entity_last_vocal_s.insert(entity_id, now_s);
        true
    }

    fn resolve_combat_clip(
        &mut self,
        sounds_root: Option<&Path>,
        bank: &'static str,
        vocal_kind: u8,
        variant_seed: usize,
    ) -> Option<ResolvedCombatVoice> {
        if let Some(root) = sounds_root {
            self.ensure_scanned(root);
            if let Some(available) = self.dedicated_cache.get(&(bank, vocal_kind))
                && !available.is_empty()
                && let Some(clip) = available.get(variant_seed % available.len())
            {
                return Some(ResolvedCombatVoice {
                    clip: Cow::Owned(clip.clone()),
                    is_dedicated: true,
                });
            }
        }
        fallback_combat_voice_clip(bank, vocal_kind, variant_seed).map(|clip| ResolvedCombatVoice {
            clip: Cow::Borrowed(clip),
            is_dedicated: false,
        })
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct NpcActionAudioState {
    prev_ai_flags: u8,
    prev_ai_ext_flags: u8,
    prev_anim_progress: f32,
    reload_phases: u8,
    med_phases: u8,
    throw_fired: bool,
    seen: bool,
}

#[must_use]
fn npc_reload_clip(weapon_visual_id: u8, phase: u8, variant_seed: u32) -> &'static str {
    let v2 = (variant_seed & 1) as usize;
    match phase {
        0 => match weapon_visual_id {
            NPC_WEAPON_VISUAL_GLOCK17 | NPC_WEAPON_VISUAL_DEAGLE => "weapon/pistol_mag_out.ogg",
            NPC_WEAPON_VISUAL_SVDS => "weapon/svds_mag_out.ogg",
            NPC_WEAPON_VISUAL_AWM => "weapon/awm_mag_out.ogg",
            _ => ["weapon/tarkov_mag_out_1.ogg", "weapon/tarkov_mag_out_2.ogg"][v2],
        },
        1 => match weapon_visual_id {
            NPC_WEAPON_VISUAL_GLOCK17 | NPC_WEAPON_VISUAL_DEAGLE => "weapon/pistol_mag_in.ogg",
            NPC_WEAPON_VISUAL_SVDS => "weapon/svds_mag_in.ogg",
            NPC_WEAPON_VISUAL_AWM => "weapon/awm_mag_in.ogg",
            _ => ["weapon/tarkov_mag_in_1.ogg", "weapon/tarkov_mag_in_2.ogg"][v2],
        },
        _ => match weapon_visual_id {
            NPC_WEAPON_VISUAL_GLOCK17 | NPC_WEAPON_VISUAL_DEAGLE => {
                "weapon/pistol_slide_release.ogg"
            }
            NPC_WEAPON_VISUAL_SVDS => "weapon/svds_charge.ogg",
            NPC_WEAPON_VISUAL_AWM => "weapon/awm_bolt.ogg",
            NPC_WEAPON_VISUAL_M4A1 => [
                "weapon/tarkov_m4_bolt_release_1.ogg",
                "weapon/tarkov_m4_bolt_release_2.ogg",
            ][v2],
            _ => [
                "weapon/tarkov_ak_bolt_rack_1.ogg",
                "weapon/tarkov_ak_bolt_rack_2.ogg",
            ][v2],
        },
    }
}

fn step_npc_action_foley(
    tracker: &mut HashMap<u32, NpcActionAudioState>,
    npcs: &HashMap<u32, RagdollNpcEntry>,
    listener_ear: Option<glam::DVec3>,
    mut emit: impl FnMut(SpatialSound),
) {
    let max_dist_sq = f64::from(NPC_AUDIO_CULL_RANGE_M) * f64::from(NPC_AUDIO_CULL_RANGE_M);
    for (&npc_id, e) in npcs {
        let is_new = !tracker.contains_key(&npc_id);
        let state = tracker.entry(npc_id).or_default();
        state.seen = true;

        let living_upright = matches!(e.posture, NpcPosture::Standing | NpcPosture::Leaning)
            && (e.ai_flags & NPC_AI_FLAG_DOWNED) == 0;
        let progress = if e.anim_progress.is_finite() {
            e.anim_progress.clamp(0.0, 1.0)
        } else {
            0.0
        };

        if !living_upright {
            state.prev_ai_flags = e.ai_flags;
            state.prev_ai_ext_flags = e.ai_ext_flags;
            state.prev_anim_progress = progress;
            state.reload_phases = 0;
            state.med_phases = 0;
            state.throw_fired = false;
            continue;
        }

        let pos_valid = e.pos.iter().all(|v| v.is_finite());
        let sound_pos = glam::DVec3::from_array(e.pos) + glam::DVec3::Y * 1.25;
        let within_range = pos_valid
            && listener_ear.is_none_or(|ear| sound_pos.distance_squared(ear) <= max_dist_sq);

        let was_reloading = (state.prev_ai_flags & NPC_AI_FLAG_RELOADING) != 0;
        let is_reloading = (e.ai_flags & NPC_AI_FLAG_RELOADING) != 0;
        let was_healing = (state.prev_ai_ext_flags & NPC_AI_EXT_HEALING) != 0;
        let is_healing = (e.ai_ext_flags & NPC_AI_EXT_HEALING) != 0;
        let was_throwing = (state.prev_ai_ext_flags & NPC_AI_EXT_THROWING_GRENADE) != 0;
        let is_throwing = (e.ai_ext_flags & NPC_AI_EXT_THROWING_GRENADE) != 0;
        let progress_wrapped = progress + 0.25 < state.prev_anim_progress;

        // 1. Reload foley: mag-out (~0.10), mag-in (~0.55), bolt/rack (~0.85).
        if is_reloading {
            if is_new && progress >= 0.25 {
                // Entered view already mid-reload: mark past phases so we don't fire stale cues.
                state.reload_phases = u8::from(progress >= 0.10)
                    | (u8::from(progress >= 0.55) << 1)
                    | (u8::from(progress >= 0.85) << 2);
            } else if !was_reloading || progress_wrapped {
                state.reload_phases = 0;
            }
            const RELOAD_THRESHOLDS: [(u8, f32, f32); 3] = [
                (0, 0.10, 0.58),
                (1, 0.55, 0.62),
                (2, 0.85, 0.66),
            ];
            let mut latest_phase = None;
            for (phase, threshold, gain) in RELOAD_THRESHOLDS {
                let bit = 1u8 << phase;
                if (state.reload_phases & bit) == 0 && progress >= threshold {
                    state.reload_phases |= bit;
                    latest_phase = Some((phase, gain));
                }
            }
            if let Some((phase, gain)) = latest_phase
                && within_range
            {
                let seed = npc_id.wrapping_mul(31).wrapping_add(u32::from(phase));
                emit(SpatialSound {
                    npc_fall: None,
                    clip: Cow::Borrowed(npc_reload_clip(e.weapon_visual_id, phase, seed)),
                    pos: sound_pos,
                    gain,
                    rate: 0.96 + ((seed % 5) as f32) * 0.02,
                });
            }
        } else {
            state.reload_phases = 0;
        }

        // 2. Medical foley: Bandage (0), Tourniquet (1), Painkiller (2).
        if is_healing {
            let prev_med = (state.prev_ai_ext_flags & NPC_AI_EXT_MED_MASK) >> NPC_AI_EXT_MED_SHIFT;
            let med_kind = (e.ai_ext_flags & NPC_AI_EXT_MED_MASK) >> NPC_AI_EXT_MED_SHIFT;
            if is_new && progress >= 0.25 {
                state.med_phases = match med_kind {
                    NPC_AI_EXT_MED_BANDAGE => {
                        u8::from(progress >= 0.08) | (u8::from(progress >= 0.50) << 1)
                    }
                    NPC_AI_EXT_MED_TOURNIQUET => {
                        u8::from(progress >= 0.20) | (u8::from(progress >= 0.75) << 1)
                    }
                    NPC_AI_EXT_MED_PAINKILLER => u8::from(progress >= 0.15),
                    _ => 0,
                };
            } else if !was_healing || prev_med != med_kind || progress_wrapped {
                state.med_phases = 0;
            }
            let med_phases: &[(u8, f32, &'static str, f32)] = match med_kind {
                NPC_AI_EXT_MED_BANDAGE => &[
                    (0, 0.08, "med/fx/bandage_tear.ogg", 0.58),
                    (1, 0.50, "med/fx/bandage_wrap_step.ogg", 0.54),
                ],
                NPC_AI_EXT_MED_TOURNIQUET => &[
                    (0, 0.20, "med/fx/tourniquet_ratchet.ogg", 0.60),
                    (1, 0.75, "med/fx/tourniquet_lock.ogg", 0.58),
                ],
                NPC_AI_EXT_MED_PAINKILLER => &[(0, 0.15, "med/fx/blister_pop.ogg", 0.52)],
                _ => &[],
            };
            let mut latest_med = None;
            for &(phase, threshold, clip, gain) in med_phases {
                let bit = 1u8 << phase;
                if (state.med_phases & bit) == 0 && progress >= threshold {
                    state.med_phases |= bit;
                    latest_med = Some((clip, gain));
                }
            }
            if let Some((clip, gain)) = latest_med
                && within_range
            {
                emit(SpatialSound {
                    npc_fall: None,
                    clip: Cow::Borrowed(clip),
                    pos: sound_pos,
                    gain,
                    rate: 0.97 + ((npc_id % 4) as f32) * 0.02,
                });
            }
        } else {
            state.med_phases = 0;
        }

        // 3. Grenade throw whoosh on release phase transition.
        if is_throwing {
            if is_new && progress >= 0.70 {
                state.throw_fired = true;
            } else if !was_throwing || progress_wrapped {
                state.throw_fired = false;
            }
            if !state.throw_fired && progress >= 0.55 {
                state.throw_fired = true;
                if within_range {
                    let clip = [
                        "player/vault_whoosh_1.ogg",
                        "player/vault_whoosh_2.ogg",
                        "player/vault_whoosh_3.ogg",
                    ][(npc_id as usize) % 3];
                    emit(SpatialSound {
                        npc_fall: None,
                        clip: Cow::Borrowed(clip),
                        pos: sound_pos,
                        gain: 0.64,
                        rate: 1.02 + ((npc_id % 4) as f32) * 0.03,
                    });
                }
            }
        } else {
            if was_throwing && !state.throw_fired && within_range {
                let clip = [
                    "player/vault_whoosh_1.ogg",
                    "player/vault_whoosh_2.ogg",
                    "player/vault_whoosh_3.ogg",
                ][(npc_id as usize) % 3];
                emit(SpatialSound {
                    npc_fall: None,
                    clip: Cow::Borrowed(clip),
                    pos: sound_pos,
                    gain: 0.64,
                    rate: 1.02 + ((npc_id % 4) as f32) * 0.03,
                });
            }
            state.throw_fired = false;
        }

        state.prev_ai_flags = e.ai_flags;
        state.prev_ai_ext_flags = e.ai_ext_flags;
        state.prev_anim_progress = progress;
    }

    tracker.retain(|_, s| std::mem::take(&mut s.seen));
}

fn watch_npc_action_audio(
    mut tracker: Local<HashMap<u32, NpcActionAudioState>>,
    world_state: Res<Sector0ClientWorldState>,
    players: Query<&PhysicsTransform, With<Player>>,
    mut spatial: MessageWriter<SpatialSound>,
) {
    let listener_ear = players
        .iter()
        .next()
        .map(|tf| glam::DVec3::from_array(tf.translation.to_array()) + glam::DVec3::Y * 1.62)
        .filter(|p| p.is_finite());
    step_npc_action_foley(
        &mut tracker,
        &world_state.ragdoll_npcs,
        listener_ear,
        |sound| {
            spatial.write(sound);
        },
    );
}

#[derive(Resource)]
struct KiraAudioState(Mutex<KiraAudioInner>);

#[derive(Clone, Copy, Debug)]
pub(super) struct AudioVolumeMix {
    pub master: f32,
    pub weapons: f32,
    pub world: f32,
    pub radio: f32,
}

impl Default for AudioVolumeMix {
    fn default() -> Self {
        Self {
            master: 1.0,
            weapons: 1.0,
            world: 1.0,
            radio: 1.0,
        }
    }
}

impl AudioVolumeMix {
    fn from_percent(pct: u8) -> f32 {
        let t = (f32::from(pct.min(100)) / 100.0).clamp(0.0, 1.0);
        if t <= 0.0001 { 0.0 } else { t.powf(1.35) }
    }

    fn from_hud(hud: crate::menu::HudOptions) -> Self {
        Self {
            master: Self::from_percent(hud.master_volume),
            weapons: Self::from_percent(hud.weapons_volume),
            world: Self::from_percent(hud.world_volume),
            radio: Self::from_percent(hud.radio_volume),
        }
    }

    pub(super) fn for_clip(self, path: &str) -> f32 {
        let p = path.trim_start_matches(['/', '\\']);
        if p.starts_with("weapon/")
            || p.starts_with("weapons/")
            || p.starts_with("gun/")
            || p.starts_with("explosion/")
            || p.starts_with("grenade/")
            || p.starts_with("abrams/cannon")
            || p.starts_with("abrams/mg_")
            || p.starts_with("abrams/reload_")
            || p.starts_with("abrams/impact_")
            || p.starts_with("abrams/era_detonate")
            || p.starts_with("abrams/cookoff_pop")
            || p.starts_with("artillery/howitzer")
            || p.starts_with("artillery/impact_")
            || p.starts_with("artillery/shell_whistle")
            || p.starts_with("artillery/casing_")
            || p.starts_with("mlrs/grad_launch")
            || p.starts_with("mlrs/himars_launch")
            || p.starts_with("mlrs/impact_")
            || p.starts_with("mlrs/rocket_flyby")
            || p.starts_with("uav/rato_launch")
            || p.starts_with("ballistics/")
        {
            self.weapons
        } else if p.starts_with("radio/")
            || p.starts_with("ew/")
            || p.starts_with("ui/")
            || p.starts_with("uav/tablet")
            || p.starts_with("uav/bench")
            || p.starts_with("uav/connect")
        {
            self.radio
        } else {
            self.world
        }
    }
}

/// Maximum decoded PCM frames kept resident (~96 MB stereo f32 frames).
const MAX_CACHED_PCM_FRAMES: usize = 12_000_000;

struct CachedClipEntry {
    data: StaticSoundData,
    last_used_seq: u64,
}

/// LRU decoded PCM cache that evicts oldest clips down to `75%` of budget instead of stalling
/// combat with a full cache wipe.
struct PcmClipCache {
    entries: HashMap<String, CachedClipEntry>,
    total_frames: usize,
    access_seq: u64,
    max_frames: usize,
}

impl PcmClipCache {
    fn new(max_frames: usize) -> Self {
        Self {
            entries: HashMap::new(),
            total_frames: 0,
            access_seq: 0,
            max_frames: max_frames.max(1),
        }
    }

    fn get(&mut self, key: &str) -> Option<StaticSoundData> {
        let entry = self.entries.get_mut(key)?;
        self.access_seq = self.access_seq.wrapping_add(1);
        entry.last_used_seq = self.access_seq;
        Some(entry.data.clone())
    }

    fn insert(&mut self, key: String, data: StaticSoundData) {
        if let Some(old) = self.entries.remove(&key) {
            self.total_frames = self.total_frames.saturating_sub(old.data.frames.len());
        }
        let new_frames = data.frames.len();
        if self.total_frames.saturating_add(new_frames) > self.max_frames
            && !self.entries.is_empty()
        {
            let target_frames = (self.max_frames.saturating_mul(3)) / 4;
            let mut order: Vec<(u64, String)> = self
                .entries
                .iter()
                .map(|(k, v)| (v.last_used_seq, k.clone()))
                .collect();
            order.sort_unstable_by_key(|(seq, _)| *seq);
            for (_, old_key) in order {
                if self.total_frames.saturating_add(new_frames) <= target_frames {
                    break;
                }
                if let Some(removed) = self.entries.remove(&old_key) {
                    self.total_frames = self
                        .total_frames
                        .saturating_sub(removed.data.frames.len());
                }
            }
        }
        self.access_seq = self.access_seq.wrapping_add(1);
        self.total_frames = self.total_frames.saturating_add(new_frames);
        self.entries.insert(
            key,
            CachedClipEntry {
                data,
                last_used_seq: self.access_seq,
            },
        );
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    fn total_frames(&self) -> usize {
        self.total_frames
    }

    #[cfg(test)]
    fn contains_key(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }
}

/// Six persistent LPF band buses shared by all 3D `SpatialSound` and weather thunder layers so
/// busy firefights never spawn transient Kira sub-tracks per sound.
#[derive(Default)]
struct SpatialLpfBuses {
    buses: Option<[kira::track::TrackHandle; 6]>,
    with_room: bool,
}

impl SpatialLpfBuses {
    fn ensure<B: kira::backend::Backend>(
        &mut self,
        mgr: &mut AudioManager<B>,
        room: Option<&environment::Bus>,
    ) -> Option<&mut [kira::track::TrackHandle; 6]> {
        let want_room = room.is_some();
        if self.buses.is_none() || self.with_room != want_room {
            let mut built = Vec::with_capacity(6);
            for (idx, &hz) in ballistics::BALLISTIC_BAND_HZ.iter().enumerate() {
                let mut builder = kira::track::TrackBuilder::new().sound_capacity(64);
                if idx > 0 {
                    builder = builder.with_effect(kira::effect::filter::FilterBuilder::new().cutoff(hz));
                }
                if let Some(bus) = room {
                    builder = bus.route(builder, false);
                }
                match mgr.add_sub_track(builder) {
                    Ok(handle) => built.push(handle),
                    Err(_) => return None,
                }
            }
            if let Ok(arr) = built.try_into() {
                self.buses = Some(arr);
                self.with_room = want_room;
            }
        }
        self.buses.as_mut()
    }
}

struct KiraAudioInner {
    manager: Option<AudioManager<DefaultBackend>>,
    room: Option<environment::Bus>,
    spatial_buses: SpatialLpfBuses,
    radio_pcm: Option<radio_stream::RadioPcmHandle>,
    sounds_root: PathBuf,
    cache: PcmClipCache,
    vehicle_loops: HashMap<u32, VehicleLoopHandles>,
    tactical_loops: TacticalLoopHandles,
    weather: weather::WeatherAudio,
    ballistics: ballistics::BallisticAudio,
    volumes: AudioVolumeMix,
    master_gain_atomic: Arc<std::sync::atomic::AtomicU32>,
    concussion_01_atomic: Arc<std::sync::atomic::AtomicU32>,
    adrenaline_muffle_atomic: Arc<std::sync::atomic::AtomicU32>,
    active_crew_voice: Option<StaticSoundHandle>,
    active_local_vocal: Option<(StaticSoundHandle, u8)>,
    active_local_reload: Option<LocalReloadTrack>,
    last_local_vocal_finished_at: Option<std::time::Instant>,
    foley_pitch_seq: u64,
}

/// Tracked 1P pre-mixed weapon reload audio (`ak12_2023` & `s0_ember` PD3 mixes) so
/// cancel, weapon swap, or disconnect can smoothly stop the track without cutting
/// off normal completion or adding legacy click layers.
#[derive(Message, Clone, Copy, Debug)]
pub enum LocalReloadAudio {
    Start {
        relative_path: &'static str,
        rate: f32,
    },
    Stop {
        fade_ms: u64,
    },
}

struct LocalReloadTrack {
    handle: StaticSoundHandle,
    duration_s: f64,
}

impl LocalReloadTrack {
    fn cancel(&mut self, fade_ms: u64) {
        // Match the controller's completion window on the audio clock. A late frame
        // can still report an early cancel after the mix has reached its tail.
        if self.handle.position() < self.duration_s * 0.94 {
            self.handle.stop(Tween {
                duration: std::time::Duration::from_millis(fade_ms),
                ..Default::default()
            });
        }
    }
}

const LOCAL_VOCAL_LOW_COOLDOWN_S: f32 = 0.65;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VocalGateDecision {
    Play,
    PreemptAndPlay,
    Skip,
}

#[must_use]
pub(crate) fn local_vocal_priority(clip: &str) -> Option<u8> {
    if clip.starts_with("med/voice/pain_sharp_hit_")
        || clip.starts_with("med/voice/pain_fracture_")
        || clip.starts_with("med/voice/vomit_retch_")
    {
        Some(3)
    } else if clip.starts_with("med/voice/cough_stomach_")
        || clip.starts_with("med/voice/pain_bleed_weak_")
        || clip.starts_with("med/voice/pain_burn_")
        || clip.starts_with("med/voice/pain_stomach_nausea_")
    {
        Some(2)
    } else if clip.starts_with("med/voice/pain_groan_")
        || clip.starts_with("med/voice/limp_step_grunt_")
        || clip.starts_with("player/voice/exertion_breath_")
        || clip.starts_with("player/voice/jump_effort_")
        || clip == "player/feedback/winded.ogg"
    {
        Some(1)
    } else {
        None
    }
}

#[must_use]
pub(crate) fn should_play_local_vocal(
    active_playing: Option<u8>,
    new_prio: u8,
    since_last_end_s: f32,
) -> VocalGateDecision {
    if let Some(cur_prio) = active_playing {
        if new_prio > cur_prio {
            VocalGateDecision::PreemptAndPlay
        } else {
            VocalGateDecision::Skip
        }
    } else if new_prio <= 1
        && (since_last_end_s.is_nan() || since_last_end_s < LOCAL_VOCAL_LOW_COOLDOWN_S)
    {
        VocalGateDecision::Skip
    } else {
        VocalGateDecision::Play
    }
}

fn poll_local_vocal(audio: &mut KiraAudioInner) -> Option<u8> {
    if let Some((handle, prio)) = audio.active_local_vocal.as_ref() {
        if handle.state() == kira::sound::PlaybackState::Playing {
            return Some(*prio);
        }
        audio.active_local_vocal = None;
        audio.last_local_vocal_finished_at = Some(std::time::Instant::now());
    }
    None
}

fn check_local_vocal_gate(audio: &mut KiraAudioInner, new_prio: u8) -> VocalGateDecision {
    let active_playing = poll_local_vocal(audio);
    let since_last_end_s = audio
        .last_local_vocal_finished_at
        .map_or(f32::MAX, |t| t.elapsed().as_secs_f32());
    should_play_local_vocal(active_playing, new_prio, since_last_end_s)
}

#[derive(Clone, Copy, Debug, Default)]
struct MedicalHoldAudioState {
    session_id: u32,
    fired_mask: u8,
}

/// Phase-aligned `med/fx/*.ogg` cues for authoritative `MedicalHoldSync` timelines.
#[must_use]
fn medical_hold_phase_cues(item_id: &str) -> &'static [(f32, &'static str, f32)] {
    match item_id {
        "aseptic_bandage" => &[
            (0.05, "med/fx/bandage_tear.ogg", 0.78),
            (0.40, "med/fx/bandage_wrap_step.ogg", 0.74),
            (0.78, "med/fx/bandage_wrap_step.ogg", 0.76),
        ],
        "tourniquet_cat" => &[
            (0.15, "med/fx/tourniquet_ratchet.ogg", 0.80),
            (0.50, "med/fx/tourniquet_ratchet.ogg", 0.82),
            (0.84, "med/fx/tourniquet_lock.ogg", 0.86),
        ],
        "alu_splint" => &[
            (0.12, "med/fx/splint_velcro.ogg", 0.80),
            (0.62, "med/fx/splint_velcro.ogg", 0.82),
        ],
        "ifak_medkit" => &[
            (0.04, "med/fx/ifak_zip.ogg", 0.82),
            (0.38, "med/fx/bandage_tear.ogg", 0.74),
            (0.72, "med/fx/bandage_wrap_step.ogg", 0.76),
        ],
        "cms_kit" => &[
            (0.04, "med/fx/ifak_zip.ogg", 0.80),
            (0.35, "med/fx/cms_forceps_pull.ogg", 0.82),
            (0.68, "med/fx/cms_staple_click.ogg", 0.84),
            (0.88, "med/fx/cms_staple_click.ogg", 0.84),
        ],
        "field_plaster" => &[
            (0.08, "med/fx/plaster_peel.ogg", 0.76),
            (0.72, "med/fx/plaster_stick.ogg", 0.78),
        ],
        "analgin_blister" | "charcoal_blister" => &[
            (0.12, "med/fx/blister_pop.ogg", 0.76),
            (0.68, "med/fx/pill_swallow.ogg", 0.78),
        ],
        "adrenaline_syringe" | "morphine_syringe" => &[
            (0.08, "med/fx/syringe_cap_pop.ogg", 0.78),
            (0.65, "med/fx/syringe_inject.ogg", 0.84),
        ],
        "tushonka_can" => &[
            (0.08, "med/fx/can_pop.ogg", 0.78),
            (0.45, "med/fx/eat_bite.ogg", 0.74),
            (0.78, "med/fx/eat_bite_2.ogg", 0.74),
        ],
        "energy_drink" => &[
            (0.08, "med/fx/can_pop.ogg", 0.78),
            (0.42, "med/fx/drink_sip.ogg", 0.74),
            (0.75, "med/fx/drink_sip_2.ogg", 0.74),
        ],
        "mre_ration" | "ration_bar" => &[
            (0.08, "med/fx/mre_tear.ogg", 0.76),
            (0.45, "med/fx/eat_bite.ogg", 0.74),
            (0.78, "med/fx/eat_bite_2.ogg", 0.74),
        ],
        "canteen_water" | "water_bottle" => &[
            (0.08, "med/fx/canteen_open.ogg", 0.76),
            (0.45, "med/fx/drink_sip.ogg", 0.74),
            (0.78, "med/fx/drink_sip_2.ogg", 0.74),
        ],
        _ => &[],
    }
}

#[must_use]
fn uav_dive_clip(spec_id: &str) -> &'static str {
    if spec_id.contains("shahed") {
        "uav/shahed_dive_scream.ogg"
    } else {
        "uav/lancet_dive_whine.ogg"
    }
}

#[derive(Default)]
struct UavEwBeepWatch {
    ew_lost_active: bool,
    was_live_feed: bool,
    last_jammer_intensity: f32,
    last_beep_s: f32,
}

impl UavEwBeepWatch {
    fn step(&mut self, live_feed: bool, ew_lost_now: bool, jammer_01: f32, now_s: f32) -> bool {
        let now_s = if now_s.is_finite() { now_s } else { 0.0 };
        let mut emit = false;
        if live_feed {
            if ew_lost_now {
                if !self.ew_lost_active || now_s < self.last_beep_s || now_s - self.last_beep_s >= 2.5
                {
                    emit = true;
                    self.last_beep_s = now_s;
                }
            }
            self.ew_lost_active = ew_lost_now;
            self.last_jammer_intensity = if jammer_01.is_finite() {
                jammer_01.clamp(0.0, 1.0)
            } else {
                0.0
            };
        } else {
            // Sudden feed drop while under strong EW jamming also triggers a single link-lost beep.
            if self.was_live_feed
                && !self.ew_lost_active
                && self.last_jammer_intensity >= 0.50
                && (now_s < self.last_beep_s || now_s - self.last_beep_s >= 0.8)
            {
                emit = true;
                self.last_beep_s = now_s;
            }
            self.ew_lost_active = false;
            self.last_jammer_intensity = 0.0;
        }
        self.was_live_feed = live_feed;
        emit
    }
}

#[derive(Resource, Default)]
struct MedAudioWatch {
    last_pain: f32,
    next_pain_groan_s: f32,
    last_cough_seq: u16,
    last_vomit_seq: u16,
    variant: u32,
    hold_states: HashMap<u32, MedicalHoldAudioState>,
}

#[derive(Clone, Copy, Debug)]
struct TrackedProjMeta {
    caliber_mm: f32,
    is_rocket: bool,
    blast_radius_m: f32,
}

#[must_use]
fn crew_voice_priority(kind: CrewVoiceKind) -> u8 {
    match kind {
        CrewVoiceKind::FireAlert
        | CrewVoiceKind::TargetDestroyed
        | CrewVoiceKind::BarrelDamaged
        | CrewVoiceKind::TrackBroken
        | CrewVoiceKind::CabHazard
        | CrewVoiceKind::TireBlown => 2,
        CrewVoiceKind::RepairStarted
        | CrewVoiceKind::RepairDone
        | CrewVoiceKind::Penetration
        | CrewVoiceKind::Ricochet
        | CrewVoiceKind::NonPen
        | CrewVoiceKind::SalvoAway
        | CrewVoiceKind::TargetBlocked
        | CrewVoiceKind::PodReloading => 1,
        CrewVoiceKind::Loaded
        | CrewVoiceKind::RangeMeasured
        | CrewVoiceKind::Deploying
        | CrewVoiceKind::Deployed => 0,
    }
}

#[derive(Resource, Default)]
struct VehicleAudioWatch {
    last_vehicle_id: Option<u32>,
    last_lrf_m: Option<f32>,
    last_reload_progress: f32,
    last_crew_voice_s: Option<f32>,
    last_crew_voice_priority: u8,
    last_mg_sound_s: HashMap<u32, f32>,
    last_smoke_sound_s: HashMap<u32, f32>,
    last_impact_sound_s: Option<f32>,
    shrapnel_times: VecDeque<f32>,
    tracked_projectiles: HashMap<u32, TrackedProjMeta>,
    last_ext_flags: HashMap<u32, u16>,
    last_fpe_charges: HashMap<u32, u8>,
    last_npc_event_seq: HashMap<u32, u16>,
    uav_dive_last_s: HashMap<u32, f32>,
    impact_variant: u32,
    jitter_state: u32,
}

impl VehicleAudioWatch {
    fn next_jitter_01(&mut self) -> f32 {
        let s = if self.jitter_state == 0 {
            0x9E37_79B9
        } else {
            self.jitter_state
        };
        let next = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.jitter_state = next;
        ((next >> 8) as f32) * (1.0 / 16_777_216.0)
    }

    fn try_acquire_crew_voice_slot(&mut self, kind: CrewVoiceKind, now_s: f32) -> bool {
        let prio = crew_voice_priority(kind);
        if let Some(prev_s) = self.last_crew_voice_s
            && now_s - prev_s < 1.8
            && prio <= self.last_crew_voice_priority
        {
            return false;
        }
        self.last_crew_voice_s = Some(now_s);
        self.last_crew_voice_priority = prio;
        true
    }

    fn try_acquire_mg_slot(&mut self, vehicle_id: u32, min_gap_s: f32, now_s: f32) -> bool {
        if let Some(&prev) = self.last_mg_sound_s.get(&vehicle_id)
            && now_s - prev < min_gap_s
        {
            return false;
        }
        if self.last_mg_sound_s.len() > 128 {
            self.last_mg_sound_s.retain(|_, t| now_s - *t < 5.0);
        }
        self.last_mg_sound_s.insert(vehicle_id, now_s);
        true
    }

    fn try_acquire_smoke_slot(&mut self, vehicle_id: u32, now_s: f32) -> bool {
        if let Some(&prev) = self.last_smoke_sound_s.get(&vehicle_id)
            && now_s - prev < 0.12
        {
            return false;
        }
        if self.last_smoke_sound_s.len() > 128 {
            self.last_smoke_sound_s.retain(|_, t| now_s - *t < 5.0);
        }
        self.last_smoke_sound_s.insert(vehicle_id, now_s);
        true
    }

    fn try_acquire_impact_slot(&mut self, kind: ImpactKind, tnt_eq_kg: f32, now_s: f32) -> bool {
        if matches!(
            kind,
            ImpactKind::TerrainBlast | ImpactKind::Blowout | ImpactKind::TurretToss
        ) || (tnt_eq_kg.is_finite() && tnt_eq_kg > 0.0 && kind != ImpactKind::Ricochet)
        {
            return true;
        }
        if let Some(prev) = self.last_impact_sound_s
            && now_s - prev < 0.045
        {
            return false;
        }
        self.last_impact_sound_s = Some(now_s);
        true
    }

    fn try_acquire_shrapnel_ping(&mut self, now_s: f32) -> bool {
        while self
            .shrapnel_times
            .front()
            .is_some_and(|&t| now_s - t > 0.35)
        {
            self.shrapnel_times.pop_front();
        }
        if self.shrapnel_times.len() >= 5 {
            return false;
        }
        if self
            .shrapnel_times
            .back()
            .is_some_and(|&t| now_s - t < 0.018)
        {
            return false;
        }
        self.shrapnel_times.push_back(now_s);
        true
    }
}

/// Java `Sector0AudioEngine.selectImpactSound` / `selectFallbackImpactSound` 1:1 parity.
#[must_use]
fn select_vehicle_impact_sound(
    kind: ImpactKind,
    caliber_mm: f32,
    tnt_eq_kg: f32,
    tracked: Option<TrackedProjMeta>,
    alt: bool,
) -> (&'static str, f32, f32) {
    if kind == ImpactKind::Ricochet {
        return ("abrams/impact_ricochet.ogg", 0.85, 220.0);
    }
    let has_tnt = tnt_eq_kg.is_finite() && tnt_eq_kg > 0.0;
    if kind == ImpactKind::NonPenetration && !has_tnt {
        return ("abrams/impact_nonpen.ogg", 0.72, 180.0);
    }
    let effective_blast = matches!(
        kind,
        ImpactKind::TerrainBlast | ImpactKind::Blowout | ImpactKind::TurretToss
    ) || has_tnt;
    let cal = tracked.map_or(caliber_mm, |m| m.caliber_mm.max(caliber_mm));
    let is_rocket = tracked.map_or(
        (caliber_mm - 122.0).abs() <= 1.2 || caliber_mm >= 200.0,
        |m| m.is_rocket,
    );
    let blast_r = tracked.map_or(0.0, |m| m.blast_radius_m);
    let heavy_blast = (is_rocket && cal >= 200.0)
        || blast_r >= 8.0
        || (tnt_eq_kg.is_finite() && tnt_eq_kg >= 8.0)
        || (blast_r <= 0.0 && !is_rocket && cal >= 145.0);
    if heavy_blast {
        let clip = if alt {
            "artillery/impact_heavy_2.ogg"
        } else {
            "artillery/impact_heavy.ogg"
        };
        return (clip, 1.80, 1_450.0);
    }
    let grad_blast = (is_rocket && cal < 200.0)
        || (blast_r <= 0.0 && tnt_eq_kg.is_finite() && tnt_eq_kg >= 5.0);
    if grad_blast {
        let clip = if alt {
            "mlrs/impact_grad_2.ogg"
        } else {
            "mlrs/impact_grad.ogg"
        };
        return (clip, 1.80, 1_350.0);
    }
    let vol = if effective_blast { 1.45 } else { 0.85 };
    let range = if effective_blast || cal >= 40.0 {
        1_250.0
    } else {
        280.0
    };
    ("abrams/impact_pen.ogg", vol, range)
}

/// Exact Java `Sector0AudioEngine.stepTraverseEnvelope` hysteresis + coast-down envelope.
fn step_traverse_envelope(
    smoothed_ang: &mut f32,
    engaged: &mut bool,
    vol: &mut f32,
    pitch: &mut f32,
    raw_ang_speed: f32,
    is_seated: bool,
    knocked_out: bool,
    dt: f32,
) {
    if knocked_out || !dt.is_finite() || dt <= 0.0 {
        *smoothed_ang = 0.0;
        *engaged = false;
        *vol = 0.0;
        *pitch = 0.86;
        return;
    }
    let safe_dt = dt.min(0.25);
    let safe_raw = if raw_ang_speed.is_finite() {
        raw_ang_speed.abs()
    } else {
        0.0
    };
    let ang_rate = if safe_raw > *smoothed_ang { 14.0 } else { 6.0 };
    let ang_alpha = 1.0 - (-ang_rate * safe_dt).exp();
    *smoothed_ang += (safe_raw - *smoothed_ang) * ang_alpha;

    *engaged = if *engaged {
        *smoothed_ang > 0.055
    } else {
        *smoothed_ang >= 0.11
    };

    let (target_vol, target_pitch) = if *engaged {
        let trav_norm = ((*smoothed_ang - 0.055) / 0.72).clamp(0.0, 1.0);
        let trav_gain = if is_seated { 0.42 } else { 0.30 };
        (trav_norm.powf(0.76) * trav_gain, 0.86 + 0.22 * trav_norm)
    } else {
        (0.0, 0.72)
    };
    let vol_rate = if target_vol > *vol { 5.5 } else { 2.6 };
    let vol_alpha = 1.0 - (-vol_rate * safe_dt).exp();
    *vol += (target_vol - *vol) * vol_alpha;
    if !*engaged && *vol < 0.009 {
        *vol = 0.0;
    }
    let pitch_rate = if *engaged { 7.5 } else { 3.2 };
    let pitch_alpha = 1.0 - (-pitch_rate * safe_dt).exp();
    *pitch += (target_pitch - *pitch) * pitch_alpha;
}

#[inline]
fn ext_linear_atten(dist: f32, att_m: f32) -> f32 {
    if !dist.is_finite() || att_m <= 0.0 {
        0.0
    } else {
        (1.0 - dist / att_m).clamp(0.0, 1.0)
    }
}

/// Tracks local 1P gunshots already played immediately on trigger pull so the echoing
/// server `WeaponShotBroadcast` does not double-play the same shot.
#[derive(Resource, Default, Debug)]
pub struct LocalShotAudioDedupe {
    timestamps_s: std::collections::VecDeque<f32>,
}

impl LocalShotAudioDedupe {
    const WINDOW_S: f32 = 0.40;
    const MAX_PENDING: usize = 8;

    pub fn record(&mut self, now_s: f32) {
        if !now_s.is_finite() {
            return;
        }
        while self
            .timestamps_s
            .front()
            .is_some_and(|&t| now_s - t > Self::WINDOW_S || now_s < t)
        {
            self.timestamps_s.pop_front();
        }
        if self.timestamps_s.len() >= Self::MAX_PENDING {
            self.timestamps_s.pop_front();
        }
        self.timestamps_s.push_back(now_s);
    }

    pub fn consume_if_fresh(&mut self, now_s: f32) -> bool {
        if !now_s.is_finite() {
            return false;
        }
        while let Some(front) = self.timestamps_s.pop_front() {
            let age = now_s - front;
            if (0.0..=Self::WINDOW_S).contains(&age) {
                return true;
            }
        }
        false
    }
}

/// Maps client weapon ID + shotgun class flag to the wire `weapon_kind` index used by gunshot audio.
#[must_use]
pub(crate) fn weapon_kind_for_client(weapon_id: &str, is_shotgun: bool) -> u8 {
    if is_shotgun {
        return 6;
    }
    match weapon_id {
        "ak12_2023" | "s0_slate" | "s0_ember" => 0,
        "m4a1_block2" | "s0_cinder" | "s0_dune" | "s0_m249" => 1,
        "awm_338" | "s0_sv98" | "s0_m24" | "s0_m82" => 2,
        "svds" | "s0_ochre" | "s0_m240b" | "s0_pkm" => 3,
        "glock17" => 4,
        "deagle_50" => 5,
        "s0_nocturne" | "s0_taiga" | "s0_rift" | "s0_storm" => 6,
        _ => {
            if weapon_id.contains("m4") || weapon_id.contains("mk18") || weapon_id.contains("xm7") {
                1
            } else if weapon_id.contains("awm") {
                2
            } else if weapon_id.contains("svd") || weapon_id.contains("scar") {
                3
            } else if weapon_id.contains("glock") {
                4
            } else if weapon_id.contains("deagle") {
                5
            } else if weapon_id.contains("shotgun") {
                6
            } else {
                0
            }
        }
    }
}

/// Resolves the on-disk `.ogg` relative path for an infantry gunshot.
#[must_use]
pub(crate) fn infantry_shot_clip(
    weapon_kind: u8,
    suppressed: bool,
    is_local: bool,
    variant_bit: usize,
) -> &'static str {
    let v2 = variant_bit & 1;
    match (weapon_kind, suppressed, is_local) {
        (0, true, true) => {
            ["weapon/tarkov_ak_silence_1p_1.ogg", "weapon/tarkov_ak_silence_1p_2.ogg"][v2]
        }
        (0, true, false) => "weapon/tarkov_ak_silence_3p.ogg",
        (0, false, true) => {
            ["weapon/tarkov_ak_shot_1p_1.ogg", "weapon/tarkov_ak_shot_1p_2.ogg"][v2]
        }
        (0, false, false) => "weapon/tarkov_ak_shot_3p.ogg",
        (1, true, true) => {
            ["weapon/tarkov_m4_silence_1p_1.ogg", "weapon/tarkov_m4_silence_1p_2.ogg"][v2]
        }
        (1, true, false) => "weapon/tarkov_m4_silence_3p.ogg",
        (1, false, true) => {
            ["weapon/tarkov_m4_shot_1p_1.ogg", "weapon/tarkov_m4_shot_1p_2.ogg"][v2]
        }
        (1, false, false) => "weapon/tarkov_m4_shot_3p.ogg",
        (2, true, true) => "weapon/awm_silence_1p.ogg",
        (2, true, false) => "weapon/awm_silence_3p.ogg",
        (2, false, true) => "weapon/awm_shot_1p.ogg",
        (2, false, false) => "weapon/awm_shot_3p.ogg",
        (3, true, true) => "weapon/svds_silence_1p.ogg",
        (3, true, false) => "weapon/svds_silence_3p.ogg",
        (3, false, true) => "weapon/svds_shot_1p.ogg",
        (3, false, false) => "weapon/svds_shot_3p.ogg",
        (4, true, true) => "weapon/glock17_silence_1p.ogg",
        (4, true, false) => "weapon/glock17_silence_3p.ogg",
        (4, false, true) => "weapon/glock17_shot_1p.ogg",
        (4, false, false) => "weapon/glock17_shot_3p.ogg",
        (5, true, true) => "weapon/deagle_silence_1p.ogg",
        (5, true, false) => "weapon/deagle_silence_3p.ogg",
        (5, false, true) => "weapon/deagle_shot_1p.ogg",
        (5, false, false) => "weapon/deagle_shot_3p.ogg",
        (6, true, true) => "weapon/tarkov_art09/m3_sil_1p.ogg",
        (6, true, false) => "weapon/tarkov_art09/m3_sil_3p.ogg",
        (6, false, true) => [
            "weapon/tarkov_art09/shotgun_shot_1p_1.ogg",
            "weapon/tarkov_art09/shotgun_shot_1p_2.ogg",
        ][v2],
        (6, false, false) => "weapon/tarkov_art09/shotgun_shot_3p.ogg",
        (_, true, _) => "weapon/tarkov_ak_silence_3p.ogg",
        (_, false, true) => "weapon/tarkov_ak_shot_1p_1.ogg",
        (_, false, false) => "weapon/tarkov_ak_shot_3p.ogg",
    }
}

#[must_use]
pub(crate) fn is_premixed_pd3_shot(path: &str) -> bool {
    path.starts_with("weapon/handling24/")
        || path.starts_with("weapon/handling26/")
        || matches!(
            path,
            "weapon/ak12_2023/shot.ogg" | "weapon/s0_ember/shot.ogg"
        )
}

/// Temporary kill-switch for vehicle crew voice lines (keeps TireBlown mechanical SFX and server state intact).
const VEHICLE_CREW_VOICE_ENABLED: bool = false;

/// The studio selects local dry shots by model (restored to Tarkov 1P masters with full tails and punch-EQ).
#[must_use]
pub(crate) fn infantry_shot_clip_for_weapon(
    weapon_id: Option<&str>,
    weapon_kind: u8,
    suppressed: bool,
    is_local: bool,
    variant_bit: usize,
) -> &'static str {
    if !suppressed && is_local && let Some(model) = weapon_id.and_then(arsenal::bank) {
        return model.shot(variant_bit);
    }
    infantry_shot_clip(weapon_kind, suppressed, is_local, variant_bit)
}

/// Returns the pre-mixed PD3 reload track for `ak12_2023` / `s0_ember` tactical or
/// empty reloads (leaving all other actions and weapons including `s0_slate` untouched).
#[must_use]
pub(crate) fn premixed_reload_clip(weapon_id: &str, phase: u8) -> Option<&'static str> {
    use sector0_protocol::messages::{RELOAD_PHASE_DRY, RELOAD_PHASE_TACTICAL};
    match (weapon_id, phase) {
        ("ak12_2023", RELOAD_PHASE_TACTICAL) => Some("weapon/ak12_2023/reload_tactical.ogg"),
        ("ak12_2023", RELOAD_PHASE_DRY) => Some("weapon/ak12_2023/reload_empty.ogg"),
        ("s0_ember", RELOAD_PHASE_TACTICAL) => Some("weapon/s0_ember/reload_tactical.ogg"),
        ("s0_ember", RELOAD_PHASE_DRY) => Some("weapon/s0_ember/reload_empty.ogg"),
        _ => None,
    }
}

/// Peak headroom ceiling for shaped 1P gunshots, strictly below `output::Output`'s `0.80` limiter knee.
pub(crate) const GUNSHOT_PUNCH_LIMITER_CEILING: f32 = 0.795;
const GUNSHOT_PUNCH_SOFT_KNEE: f32 = 0.68;

#[must_use]
pub(crate) fn is_1p_gunshot_clip(path: &str) -> bool {
    let p = path.trim_start_matches(['/', '\\']);
    p.starts_with("weapon/") && p.contains("_shot_1p")
}

/// Shapes unsuppressed 1P gunshot PCM with a musical low-mid chest-punch peaking EQ
/// followed by a C1-continuous stereo-linked soft ceiling strictly below the `0.80` limiter knee.
pub(crate) fn shape_gunshot_low_mid_punch_frames(
    frames: &mut [kira::Frame],
    sample_rate: u32,
    center_hz: f64,
    boost_db: f64,
    q: f64,
) {
    let fs = f64::from(sample_rate.clamp(8_000, 384_000));
    let w0 = std::f64::consts::TAU * (center_hz / fs).clamp(0.0005, 0.45);
    let (sin_w0, cos_w0) = w0.sin_cos();
    let a = 10.0_f64.powf(boost_db / 40.0);
    let alpha = sin_w0 / (2.0 * q.max(0.1));

    let a0 = 1.0 + alpha / a;
    let b0 = (1.0 + alpha * a) / a0;
    let b1 = (-2.0 * cos_w0) / a0;
    let b2 = (1.0 - alpha * a) / a0;
    let a1 = (-2.0 * cos_w0) / a0;
    let a2 = (1.0 - alpha / a) / a0;

    let mut z1_l = 0.0_f64;
    let mut z2_l = 0.0_f64;
    let mut z1_r = 0.0_f64;
    let mut z2_r = 0.0_f64;

    const KNEE: f32 = GUNSHOT_PUNCH_SOFT_KNEE;
    const HEADROOM: f32 = GUNSHOT_PUNCH_LIMITER_CEILING - GUNSHOT_PUNCH_SOFT_KNEE;

    for frame in frames {
        let xl = if frame.left.is_finite() {
            f64::from(frame.left)
        } else {
            0.0
        };
        let xr = if frame.right.is_finite() {
            f64::from(frame.right)
        } else {
            0.0
        };

        let yl = b0 * xl + z1_l;
        z1_l = b1 * xl - a1 * yl + z2_l;
        z2_l = b2 * xl - a2 * yl;

        let yr = b0 * xr + z1_r;
        z1_r = b1 * xr - a1 * yr + z2_r;
        z2_r = b2 * xr - a2 * yr;

        let mut l = if yl.is_finite() { yl as f32 } else { 0.0 };
        let mut r = if yr.is_finite() { yr as f32 } else { 0.0 };

        let peak = l.abs().max(r.abs());
        if peak > KNEE {
            let excess = peak - KNEE;
            let target = KNEE + HEADROOM * (excess / (HEADROOM + excess));
            let gain = target / peak;
            l *= gain;
            r *= gain;
        }
        frame.left = l;
        frame.right = r;
    }
}

fn shape_gunshot_punch_if_applicable(
    relative_path: &str,
    mut data: StaticSoundData,
) -> StaticSoundData {
    if !is_1p_gunshot_clip(relative_path) || data.frames.is_empty() {
        return data;
    }
    // Heavy calibers (.338, 7.62x54, .50 AE, 12g) get deeper chest punch; 5.45/5.56/9mm stay crisp.
    let heavy = relative_path.contains("shotgun_")
        || relative_path.contains("svds_")
        || relative_path.contains("awm_")
        || relative_path.contains("deagle_");
    let (center_hz, boost_db, q) = if heavy {
        (140.0, 3.0, 0.85)
    } else {
        (165.0, 2.2, 0.95)
    };
    let mut frames = data.frames.to_vec();
    shape_gunshot_low_mid_punch_frames(&mut frames, data.sample_rate, center_hz, boost_db, q);
    data.frames = Arc::from(frames);
    data
}

pub struct Sector0AudioPlugin {
    pub sounds_root: PathBuf,
    pub muted: bool,
}

impl Plugin for Sector0AudioPlugin {
    fn build(&self, app: &mut App) {
        let mut metrics = AudioMetrics::default();
        let master_gain_atomic = Arc::new(std::sync::atomic::AtomicU32::new(1.0_f32.to_bits()));
        let concussion_01_atomic = Arc::new(std::sync::atomic::AtomicU32::new(0.0_f32.to_bits()));
        let adrenaline_muffle_atomic =
            Arc::new(std::sync::atomic::AtomicU32::new(0.0_f32.to_bits()));
        let mut manager = if self.muted {
            tracing::info!("sector0 audio initialized in muted mode");
            None
        } else {
            let mut settings = AudioManagerSettings::default();
            settings.capacities.sub_track_capacity = 256;
            settings.main_track_builder = settings.main_track_builder.sound_capacity(256);
            settings
                .main_track_builder
                .add_built_effect(Box::new(output::Output::with_effects(
                    Arc::clone(&master_gain_atomic),
                    Arc::clone(&concussion_01_atomic),
                    Arc::clone(&adrenaline_muffle_atomic),
                )));
            if let Some(probe) = app.world().get_resource::<qa_mix::Probe>() {
                settings.main_track_builder.add_built_effect(probe.effect());
            }
            match AudioManager::<DefaultBackend>::new(settings) {
                Ok(mgr) => {
                    metrics.backend_ready = true;
                    tracing::info!("kira audio backend initialized");
                    Some(mgr)
                }
                Err(err) => {
                    metrics.last_error = Some(err.to_string());
                    tracing::warn!(%err, "kira audio device unavailable; continuing muted");
                    None
                }
            }
        };

        let room = manager.as_mut().and_then(|manager| {
            if std::env::var("SECTOR0_ROOM_AUDIO").as_deref() == Ok("0") {
                return None;
            }
            environment::Bus::install(manager)
                .inspect_err(|err| {
                    tracing::warn!(%err, "room effects unavailable; keeping direct audio");
                    metrics.last_error = Some(err.clone());
                })
                .ok()
        });
        // Pre-warm latency-sensitive 1P weapon and UAV launch clips so first playback never stalls on Vorbis decode.
        let mut initial_cache = PcmClipCache::new(MAX_CACHED_PCM_FRAMES);
        for prewarm in [
            "weapon/tarkov_art09/m3_sil_1p.ogg",
            "weapon/svds_draw.ogg",
            "weapon/ak12_2023/reload_tactical.ogg",
            "weapon/ak12_2023/reload_empty.ogg",
            "weapon/s0_ember/reload_tactical.ogg",
            "weapon/s0_ember/reload_empty.ogg",
            "uav/rato_launch.ogg",
            "uav/catapult_launch.ogg",
        ].into_iter().chain(arsenal::prewarm()) {
            let p = resolve_sound_path(&self.sounds_root, prewarm);
            if p.is_file()
                && let Ok(data) = StaticSoundData::from_file(&p)
            {
                initial_cache.insert(
                    prewarm.to_owned(),
                    shape_gunshot_punch_if_applicable(prewarm, data),
                );
            }
        }
        metrics.cached_clips = initial_cache.len();

        app.add_message::<PlaySoundRequest>()
            .add_message::<LocalReloadAudio>()
            .add_message::<InterfaceCue>()
            .add_message::<CrewVoiceRequest>()
            .add_message::<SpatialSound>()
            .add_message::<ballistics::BallisticSound>()
            .add_message::<ballistics::CasingBounceSound>()
            .add_message::<crate::tactical::physics::BlastWaveArrivalEvent>()
            .add_message::<PlayPcmFrameRequest>()
            .init_resource::<VehicleAudioWatch>()
            .init_resource::<MedAudioWatch>()
            .init_resource::<LocalShotAudioDedupe>()
            .insert_resource(AudioSoundsRoot(self.sounds_root.clone()))
            .insert_resource(metrics)
            .insert_resource(KiraAudioState(Mutex::new(KiraAudioInner {
                manager,
                room,
                spatial_buses: SpatialLpfBuses::default(),
                radio_pcm: None,
                sounds_root: self.sounds_root.clone(),
                cache: initial_cache,
                vehicle_loops: HashMap::new(),
                tactical_loops: TacticalLoopHandles::default(),
                weather: weather::WeatherAudio::default(),
                ballistics: ballistics::BallisticAudio::default(),
                volumes: AudioVolumeMix::default(),
                master_gain_atomic,
                concussion_01_atomic,
                adrenaline_muffle_atomic,
                active_crew_voice: None,
                active_local_vocal: None,
                active_local_reload: None,
                last_local_vocal_finished_at: None,
                foley_pitch_seq: 0,
            })))
            .add_systems(
                Update,
                (
                    sync_audio_volumes,
                    trigger_server_sounds,
                    watch_npc_action_audio,
                    watch_local_vehicle_audio,
                    watch_tactical_and_medical_loops
                        .after(crate::tactical::physics::step_secondary_physics),
                    weather::update_weather_audio,
                    ballistics::play_ballistic_audio
                        .after(crate::tactical::physics::step_secondary_physics)
                        .after(crate::infantry::control::poll_infantry_controls),
                    steps::emit.after(crate::infantry::control::poll_infantry_controls),
                    drain_sound_requests,
                )
                    .chain(),
            );
    }
}

fn sync_audio_volumes(
    menu: Option<Res<crate::menu::Sector0MenuState>>,
    audio_res: Res<KiraAudioState>,
    mut frame_seq: Local<u64>,
) {
    *frame_seq = frame_seq.wrapping_add(1);
    if let Ok(mut inner) = audio_res.0.lock() {
        inner.ballistics.cover_cache.begin_frame(*frame_seq);
        if let Some(menu) = menu {
            let hud = menu.settings.as_ref().map_or(menu.hud, |draft| draft.hud);
            let mix = AudioVolumeMix::from_hud(hud);
            inner.volumes = mix;
            inner
                .master_gain_atomic
                .store(mix.master.to_bits(), std::sync::atomic::Ordering::Relaxed);
        }
    }
}

#[must_use]
pub fn linear_gain_to_db(gain: f32) -> f32 {
    if !gain.is_finite() || gain <= 0.0005 {
        -60.0
    } else {
        (20.0 * gain.clamp(0.0005, 2.0).log10()).clamp(-60.0, 6.0)
    }
}

#[must_use]
fn safe_playback_rate(pitch: f32) -> PlaybackRate {
    let clamped = if pitch.is_finite() {
        pitch.clamp(0.25, 4.0)
    } else {
        1.0
    };
    PlaybackRate(f64::from(clamped))
}

// A late snapshot can shorten the remaining stage. Speeding up a complete
// mix to catch up would also raise the pitch and shorten its decay.
fn premixed_reload_rate(rate: f32) -> PlaybackRate {
    safe_playback_rate(rate.min(1.0))
}

/// Returns `true` for non-looping `weapon/` and `player/` foley clips eligible for `±3%`
/// micro-pitch randomization when triggered through `PlaySoundRequest`.
#[must_use]
pub(crate) fn is_foley_micro_pitch_eligible(path: &str) -> bool {
    let p = path.trim_start_matches(['/', '\\']);
    if p.contains("_loop") || p.ends_with("loop.ogg") || is_premixed_pd3_shot(p) {
        return false;
    }
    if p.starts_with("weapon/") {
        return !p.starts_with("weapon/nvg_") && !p.starts_with("weapon/shot_tail_");
    }
    if let Some(rest) = p.strip_prefix("player/") {
        return !rest.starts_with("voice/")
            && rest != "feedback/helmet_ring.ogg"
            && rest != "feedback/winded.ogg";
    }
    false
}

/// Deterministic-hash `±3%` (`0.97..=1.03`) playback rate multiplier for non-looping `weapon/`
/// and `player/` foley so consecutive reloads, footsteps, dry-fire clicks, and mag hits never
/// sound robotic. Returns `1.0` unchanged for ineligible clips.
#[must_use]
pub(crate) fn foley_micro_pitch_rate(path: &str, seq: &mut u64) -> f32 {
    if !is_foley_micro_pitch_eligible(path) {
        return 1.0;
    }
    *seq = seq.wrapping_add(1);
    let mut h: u64 = 0xcbf2_9ce4_8422_2325_u64 ^ seq.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    for b in path.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 31;
    let u = ((h >> 40) as f32) / ((1_u32 << 24) - 1) as f32;
    (0.97 + u * 0.06).clamp(0.97, 1.03)
}

fn protection_feedback(local: bool, zone: u8, outcome: u8) -> Option<&'static str> {
    if !local {
        return None;
    }
    match (zone, outcome) {
        (0, _) => Some("player/feedback/helmet_ring.ogg"),
        (1 | 2, 0 | 1) => Some("player/feedback/winded.ogg"),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_ballistic(
    ballistic: &mut Option<MessageWriter<ballistics::BallisticSound>>,
    requests: &mut MessageWriter<PlaySoundRequest>,
    msg: ballistics::BallisticSound,
) {
    if let Some(bw) = ballistic.as_mut() {
        bw.write(msg);
    } else {
        requests.write(PlaySoundRequest {
            relative_path: msg.clip.to_owned(),
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn trigger_server_sounds(
    time: Res<Time>,
    mut next_feedback: Local<[f32; 2]>,
    (mut events, mut ended): (
        MessageReader<Sector0ServerEvent>,
        Option<MessageReader<ConnectionEnded>>,
    ),
    ctrl: Option<Res<VehicleControlState>>,
    world_state: Res<Sector0ClientWorldState>,
    (catalog, sounds_root): (Option<Res<VehicleSpecCatalog>>, Option<Res<AudioSoundsRoot>>),
    (joined, listener_tf): (
        Query<&JoinedGame>,
        Query<&PhysicsTransform, With<Player>>,
    ),
    (mut watch, mut med_watch): (
        Option<ResMut<VehicleAudioWatch>>,
        Option<ResMut<MedAudioWatch>>,
    ),
    mut voice_counter: Local<u32>,
    mut vocal_state: Local<VocalRouterState>,
    mut requests: MessageWriter<PlaySoundRequest>,
    mut spatial: MessageWriter<SpatialSound>,
    (mut ballistic, mut local_shot_dedupe): (
        Option<MessageWriter<ballistics::BallisticSound>>,
        Option<ResMut<LocalShotAudioDedupe>>,
    ),
    mut cues: Option<MessageWriter<InterfaceCue>>,
    mut crew_voices: Option<MessageWriter<CrewVoiceRequest>>,
) {
    if ended
        .as_mut()
        .is_some_and(|r| r.read().next().is_some())
    {
        if let Some(w) = watch.as_deref_mut() {
            *w = VehicleAudioWatch::default();
        }
        if let Some(mw) = med_watch.as_deref_mut() {
            *mw = MedAudioWatch::default();
        }
        vocal_state.entity_last_vocal_s.clear();
        for _ in events.read() {}
        return;
    }
    let now_s = time.elapsed_secs();
    let seated_vid = ctrl.as_deref().and_then(|c| c.seated_vehicle_id);
    let inside_1p_optics = ctrl.as_deref().is_some_and(|c| c.first_person_optics);
    let local_player_id = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());
    let listener_ear = listener_tf
        .iter()
        .next()
        .map(|tf| glam::DVec3::from_array(tf.translation.to_array()) + glam::DVec3::Y * 1.62)
        .filter(|p| p.is_finite());
    let mut impact_sfx_this_frame = 0usize;
    let mut remote_vocals_this_frame = 0usize;
    for ev in events.read() {
        match &ev.message {
            ServerMessage::ProjectileSpawn(proj) => {
                let is_local = seated_vid == Some(proj.owner_vehicle_id);
                let owner_spec = world_state
                    .vehicles
                    .get(&proj.owner_vehicle_id)
                    .and_then(|r| catalog.as_deref().and_then(|c| c.get(&r.spec_id)));
                let shell_def = owner_spec.and_then(|s| s.shells.iter().find(|sh| sh.id == proj.shell_id));
                let primary_role = owner_spec.and_then(|s| {
                    s.weapons
                        .iter()
                        .find(|w| w.ammo_ids.iter().any(|id| id == &proj.shell_id))
                        .or_else(|| s.weapons.iter().find(|w| w.role.is_primary()))
                        .map(|w| w.role)
                });
                let is_rocket = proj.motor_burn_s > 0.0
                    || matches!(primary_role, Some(WeaponRole::MlrsLauncher))
                    || shell_def.is_some_and(|sh| matches!(sh.kind, ShellKind::Rocket | ShellKind::GuidedRocket));
                let is_howitzer = !is_rocket
                    && (matches!(primary_role, Some(WeaponRole::ArtilleryHowitzer))
                        || proj.caliber_mm >= 145.0);
                let blast_radius_m = shell_def.map_or(0.0, |sh| sh.blast_radius_m);

                // Record metadata for accurate impact clip selection (Java trackedProjectiles).
                if let Some(w) = watch.as_deref_mut() {
                    if w.tracked_projectiles.len() > 512 {
                        w.tracked_projectiles
                            .retain(|id, _| world_state.projectiles.contains_key(id));
                    }
                    w.tracked_projectiles.insert(
                        proj.projectile_id,
                        TrackedProjMeta {
                            caliber_mm: proj.caliber_mm,
                            is_rocket,
                            blast_radius_m,
                        },
                    );
                }

                // Per-vehicle coax/RCWS MG throttle (75ms / 115ms) matching Java cadence.
                if proj.caliber_mm < 40.0
                    && let Some(w) = watch.as_deref_mut()
                {
                    let min_gap = if proj.caliber_mm <= 9.0 { 0.075 } else { 0.115 };
                    if !w.try_acquire_mg_slot(proj.owner_vehicle_id, min_gap, now_s) {
                        continue;
                    }
                }
                let (alt, j) = if let Some(w) = watch.as_deref_mut() {
                    w.impact_variant = w.impact_variant.wrapping_add(1);
                    ((w.impact_variant & 1) == 1, w.next_jitter_01())
                } else {
                    (false, 0.5)
                };
                let (path, base_gain, rate, max_range_m) = if is_rocket {
                    let clip = if proj.caliber_mm >= 200.0 {
                        "mlrs/himars_launch.ogg"
                    } else if alt {
                        "mlrs/grad_launch_2.ogg"
                    } else {
                        "mlrs/grad_launch.ogg"
                    };
                    (
                        clip,
                        if is_local { 1.20 } else { 1.55 },
                        0.97 + j * 0.06,
                        1_450.0,
                    )
                } else if is_howitzer {
                    let ext_clip = if alt {
                        "artillery/howitzer_155_ext_2.ogg"
                    } else {
                        "artillery/howitzer_155_ext.ogg"
                    };
                    if is_local && inside_1p_optics {
                        // Inside closed SPG optics: layer punchy deep breech/cabin boom (pitched to 152/155 mm)
                        // with exterior howitzer crack bleed (howitzer_155_int.ogg alone is a dry quiet clack).
                        emit_ballistic(&mut ballistic, &mut requests, ballistics::BallisticSound {
                            clip: ext_clip,
                            pos: glam::DVec3::from_array(proj.origin),
                            max_range_m: 1_450.0,
                            base_gain: 1.05,
                            rate: 0.96 + j * 0.06,
                            enclosure_01: 0.55,
                            is_local: true,
                        });
                        (
                            "abrams/cannon_120mm_int.ogg",
                            1.36,
                            0.80 + j * 0.05,
                            1_450.0,
                        )
                    } else {
                        // 3P external camera, Artillery Map view, or bystander: full booming 155 mm exterior report.
                        (
                            ext_clip,
                            if is_local { 1.48 } else { 1.65 },
                            0.96 + j * 0.07,
                            1_450.0,
                        )
                    }
                } else if proj.caliber_mm >= 40.0 {
                    let clip = if is_local {
                        "abrams/cannon_120mm_int.ogg"
                    } else {
                        "abrams/cannon_120mm_ext.ogg"
                    };
                    let cal_pitch = (120.0 / proj.caliber_mm.max(40.0)).clamp(0.90, 1.12);
                    (
                        clip,
                        if is_local { 1.15 } else { 1.45 },
                        (0.97 + j * 0.06) * cal_pitch,
                        1_250.0,
                    )
                } else if proj.caliber_mm <= 9.0 {
                    (
                        "abrams/mg_coax.ogg",
                        if is_local { 0.90 } else { 0.95 },
                        0.96 + j * 0.08,
                        620.0,
                    )
                } else {
                    (
                        "abrams/mg_crows.ogg",
                        if is_local { 1.02 } else { 1.12 },
                        0.96 + j * 0.08,
                        680.0,
                    )
                };
                emit_ballistic(&mut ballistic, &mut requests, ballistics::BallisticSound {
                    clip: path,
                    pos: glam::DVec3::from_array(proj.origin),
                    max_range_m,
                    base_gain,
                    rate,
                    enclosure_01: 0.0,
                    is_local,
                });
            }
            ServerMessage::ProjectileImpact(imp) => {
                let tracked = watch
                    .as_deref_mut()
                    .and_then(|w| w.tracked_projectiles.remove(&imp.projectile_id));
                let is_shrapnel = tracked.is_none()
                    && imp.hit_vehicle_id.is_some()
                    && matches!(imp.kind, ImpactKind::Ricochet | ImpactKind::NonPenetration)
                    && imp.caliber_mm <= 0.1
                    && imp.tnt_eq_kg <= 0.001;
                if is_shrapnel {
                    if let Some(w) = watch.as_deref_mut()
                        && !w.try_acquire_shrapnel_ping(now_s)
                    {
                        continue;
                    }
                    let j = watch.as_deref_mut().map_or(0.5, VehicleAudioWatch::next_jitter_01);
                    emit_ballistic(&mut ballistic, &mut requests, ballistics::BallisticSound {
                        clip: "ballistics/shrapnel_armor_ping.ogg",
                        pos: glam::DVec3::from_array(imp.pos),
                        max_range_m: 95.0,
                        base_gain: 0.88,
                        rate: 0.90 + j * 0.22,
                        enclosure_01: 0.0,
                        is_local: false,
                    });
                    continue;
                }
                if let Some(w) = watch.as_deref_mut()
                    && !w.try_acquire_impact_slot(imp.kind, imp.tnt_eq_kg, now_s)
                {
                    continue;
                }
                let (alt, j) = if let Some(w) = watch.as_deref_mut() {
                    w.impact_variant = w.impact_variant.wrapping_add(1);
                    ((w.impact_variant & 1) == 1, w.next_jitter_01())
                } else {
                    (false, 0.5)
                };
                let (path, base_gain, max_range_m) = select_vehicle_impact_sound(
                    imp.kind,
                    imp.caliber_mm,
                    imp.tnt_eq_kg,
                    tracked,
                    alt,
                );
                emit_ballistic(&mut ballistic, &mut requests, ballistics::BallisticSound {
                    clip: path,
                    pos: glam::DVec3::from_array(imp.pos),
                    max_range_m,
                    base_gain,
                    rate: 0.94 + j * 0.12,
                    enclosure_01: 0.0,
                    is_local: false,
                });
            }
            ServerMessage::SmokeCloud(smoke) if smoke.blocks_thermal => {
                if smoke.radius_m < 10.0
                    && let Some(w) = watch.as_deref_mut()
                    && !w.try_acquire_smoke_slot(smoke.vehicle_id, now_s)
                {
                    continue;
                }
                let j = watch.as_deref_mut().map_or(0.5, VehicleAudioWatch::next_jitter_01);
                let (clip, base_gain, max_range_m) = if smoke.radius_m >= 10.0 {
                    ("artillery/smoke_burst.ogg", 1.15, 420.0)
                } else {
                    ("abrams/smoke_launch.ogg", 0.92, 180.0)
                };
                emit_ballistic(&mut ballistic, &mut requests, ballistics::BallisticSound {
                    clip,
                    pos: glam::DVec3::from_array(smoke.center),
                    max_range_m,
                    base_gain,
                    rate: 0.96 + j * 0.08,
                    enclosure_01: 0.0,
                    is_local: false,
                });
            }
            ServerMessage::VehicleDespawn(vehicle_id) => {
                if let Some(w) = watch.as_deref_mut() {
                    w.last_ext_flags.remove(vehicle_id);
                    w.last_fpe_charges.remove(vehicle_id);
                    w.last_mg_sound_s.remove(vehicle_id);
                    w.last_smoke_sound_s.remove(vehicle_id);
                }
            }
            ServerMessage::VehicleState(st) => {
                if let Some(w) = watch.as_deref_mut() {
                    if w.last_ext_flags.len() > 256 {
                        w.last_ext_flags
                            .retain(|id, _| world_state.vehicles.contains_key(id));
                    }
                    if w.last_fpe_charges.len() > 256 {
                        w.last_fpe_charges
                            .retain(|id, _| world_state.vehicles.contains_key(id));
                    }
                    let is_local = seated_vid == Some(st.vehicle_id);
                    let prev_fpe = w.last_fpe_charges.insert(st.vehicle_id, st.fpe_charges);
                    if let Some(prev_charges) = prev_fpe
                        && st.fpe_charges < prev_charges
                    {
                        if is_local {
                            if let Some(cw) = cues.as_mut() {
                                cw.write(InterfaceCue {
                                    clip: "artillery/smoke_burst.ogg",
                                    gain: 0.68,
                                    rate: 1.35,
                                });
                                cw.write(InterfaceCue {
                                    clip: "weapon/barrel_hot_sizzle.ogg",
                                    gain: 0.85,
                                    rate: 0.84,
                                });
                            } else {
                                requests.write(PlaySoundRequest {
                                    relative_path: "weapon/barrel_hot_sizzle.ogg".to_owned(),
                                });
                            }
                        } else if st.pos.iter().all(|v| v.is_finite()) {
                            spatial.write(SpatialSound {
                                npc_fall: None,
                                clip: Cow::Borrowed("weapon/barrel_hot_sizzle.ogg"),
                                pos: glam::DVec3::from_array(st.pos),
                                gain: 0.82,
                                rate: 0.84,
                            });
                        }
                    }
                    let prev = w.last_ext_flags.insert(st.vehicle_id, st.ext_flags);
                    if let Some(prev_flags) = prev {
                        let deploy_bits = EXT_FLAG_DEPLOYING | EXT_FLAG_UNDEPLOYING;
                        if (prev_flags & deploy_bits) == 0 && (st.ext_flags & deploy_bits) != 0 {
                            if is_local {
                                if let Some(cw) = cues.as_mut() {
                                    cw.write(InterfaceCue {
                                        clip: "artillery/spade_hydraulics.ogg",
                                        gain: 0.90,
                                        rate: 1.0,
                                    });
                                }
                            } else {
                                emit_ballistic(&mut ballistic, &mut requests, ballistics::BallisticSound {
                                    clip: "artillery/spade_hydraulics.ogg",
                                    pos: glam::DVec3::from_array(st.pos),
                                    max_range_m: 96.0,
                                    base_gain: 0.95,
                                    rate: 1.0,
                                    enclosure_01: 0.0,
                                    is_local: false,
                                });
                            }
                        }
                        if (prev_flags & EXT_FLAG_POD_RELOADING) == 0
                            && (st.ext_flags & EXT_FLAG_POD_RELOADING) != 0
                        {
                            if is_local {
                                if let Some(cw) = cues.as_mut() {
                                    cw.write(InterfaceCue {
                                        clip: "mlrs/crane_reload.ogg",
                                        gain: 0.90,
                                        rate: 1.0,
                                    });
                                }
                            } else {
                                emit_ballistic(&mut ballistic, &mut requests, ballistics::BallisticSound {
                                    clip: "mlrs/crane_reload.ogg",
                                    pos: glam::DVec3::from_array(st.pos),
                                    max_range_m: 84.0,
                                    base_gain: 0.95,
                                    rate: 1.0,
                                    enclosure_01: 0.0,
                                    is_local: false,
                                });
                            }
                        }
                    }
                }
            }
            ServerMessage::RagdollNpcDespawn(npc_id) => {
                if let Some(w) = watch.as_deref_mut() {
                    w.last_npc_event_seq.remove(npc_id);
                }
                vocal_state
                    .entity_last_vocal_s
                    .remove(&(npc_id | 0x8000_0000));
            }
            ServerMessage::RagdollNpcBatch(batch) => {
                if let Some(w) = watch.as_deref_mut() {
                    if w.last_npc_event_seq.len() > 256 {
                        w.last_npc_event_seq
                            .retain(|id, _| world_state.ragdoll_npcs.contains_key(id));
                    }
                    for npc in &batch.npcs {
                        let prev = w.last_npc_event_seq.insert(npc.npc_id, npc.event_seq);
                        if prev == Some(npc.event_seq) {
                            continue;
                        }
                        let (gain, rate_lo) = match npc.posture {
                            NpcPosture::DeadCrushed => (0.62, 0.68),
                            NpcPosture::DeadTornOpen => (0.80, 0.84),
                            _ => continue,
                        };
                        let j = w.next_jitter_01();
                        emit_ballistic(&mut ballistic, &mut requests, ballistics::BallisticSound {
                            clip: "abrams/impact_pen.ogg",
                            pos: glam::DVec3::from_array(npc.pos),
                            max_range_m: 64.0,
                            base_gain: gain,
                            rate: rate_lo + j * 0.10,
                            enclosure_01: 0.0,
                            is_local: false,
                        });
                    }
                }
            }
            ServerMessage::VehicleCue(cue) => {
                let is_local = seated_vid == Some(cue.vehicle_id);
                let j = watch.as_deref_mut().map_or(0.5, VehicleAudioWatch::next_jitter_01);
                match cue.kind {
                    VehicleCueKind::BarrelBlockThud => {
                        emit_ballistic(&mut ballistic, &mut requests, ballistics::BallisticSound {
                            clip: "abrams/barrel_thud.ogg",
                            pos: glam::DVec3::from_array(cue.pos),
                            max_range_m: 95.0,
                            base_gain: if is_local { 0.95 } else { 0.90 },
                            rate: 0.92 + j * 0.14,
                            enclosure_01: 0.0,
                            is_local,
                        });
                    }
                    VehicleCueKind::TrackSnap => {
                        emit_ballistic(&mut ballistic, &mut requests, ballistics::BallisticSound {
                            clip: "abrams/track_snap.ogg",
                            pos: glam::DVec3::from_array(cue.pos),
                            max_range_m: 120.0,
                            base_gain: if is_local { 1.02 } else { 1.05 },
                            rate: 0.95 + j * 0.10,
                            enclosure_01: 0.0,
                            is_local,
                        });
                    }
                    VehicleCueKind::EraDetonate => {
                        emit_ballistic(&mut ballistic, &mut requests, ballistics::BallisticSound {
                            clip: "abrams/era_detonate.ogg",
                            pos: glam::DVec3::from_array(cue.pos),
                            max_range_m: 380.0,
                            base_gain: 1.18,
                            rate: 0.95 + j * 0.10,
                            enclosure_01: 0.0,
                            is_local: false,
                        });
                    }
                    VehicleCueKind::CookoffPop => {
                        emit_ballistic(&mut ballistic, &mut requests, ballistics::BallisticSound {
                            clip: "abrams/cookoff_pop.ogg",
                            pos: glam::DVec3::from_array(cue.pos),
                            max_range_m: 340.0,
                            base_gain: 1.00,
                            rate: 0.90 + j * 0.20,
                            enclosure_01: 0.0,
                            is_local: false,
                        });
                    }
                    VehicleCueKind::ConcussionNonPen if is_local => {
                        let intensity = if cue.intensity.is_finite() {
                            cue.intensity.clamp(0.25, 2.0)
                        } else {
                            0.65
                        };
                        let vol = (0.75 + 0.30 * intensity).clamp(0.70, 1.0);
                        if let Some(cw) = cues.as_mut() {
                            cw.write(InterfaceCue {
                                clip: "abrams/concussion_ring.ogg",
                                gain: vol,
                                rate: 0.96 + j * 0.08,
                            });
                        } else {
                            requests.write(PlaySoundRequest {
                                relative_path: "abrams/concussion_ring.ogg".to_owned(),
                            });
                        }
                    }
                    VehicleCueKind::CrewVoice(cv) => {
                        // Wheeled tire blowout plays for BOTH seated crew and exterior observers!
                        if cv == CrewVoiceKind::TireBlown {
                            let j_tire = watch
                                .as_deref_mut()
                                .map_or(0.5, VehicleAudioWatch::next_jitter_01);
                            if is_local {
                                if let Some(cw) = cues.as_mut() {
                                    cw.write(InterfaceCue {
                                        clip: "wheeled/tire_blowout.ogg",
                                        gain: 0.98,
                                        rate: 0.95 + j_tire * 0.10,
                                    });
                                } else {
                                    requests.write(PlaySoundRequest {
                                        relative_path: "wheeled/tire_blowout.ogg".to_owned(),
                                    });
                                }
                            } else {
                                emit_ballistic(&mut ballistic, &mut requests, ballistics::BallisticSound {
                                    clip: "wheeled/tire_blowout.ogg",
                                    pos: glam::DVec3::from_array(cue.pos),
                                    max_range_m: 120.0,
                                    base_gain: 1.05,
                                    rate: 0.95 + j_tire * 0.10,
                                    enclosure_01: 0.0,
                                    is_local: false,
                                });
                            }
                        }
                        if VEHICLE_CREW_VOICE_ENABLED && is_local {
                            let allow_voice = match watch.as_deref_mut() {
                                Some(w) => w.try_acquire_crew_voice_slot(cv, now_s),
                                None => true,
                            };
                            if allow_voice {
                                let nation = world_state
                                    .vehicles
                                    .get(&cue.vehicle_id)
                                    .and_then(|r| catalog.as_deref().and_then(|c| c.get(&r.spec_id)))
                                    .map(|s| s.nation)
                                    .unwrap_or(NationId::Usa);
                                *voice_counter = voice_counter.wrapping_add(1);
                                let clip_path = crew_voice_clip_path(nation, cv, *voice_counter);
                                if let Some(cvw) = crew_voices.as_mut() {
                                    cvw.write(CrewVoiceRequest {
                                        relative_path: clip_path,
                                        gain: 0.95,
                                    });
                                } else {
                                    requests.write(PlaySoundRequest {
                                        relative_path: clip_path,
                                    });
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            ServerMessage::ArmorImpactEvent(ai) => {
                if ai.pos.iter().all(|v| v.is_finite()) {
                    let is_local_victim = local_player_id == Some(ai.target_entity_id);
                    let hash = (ai.pos[0].to_bits() as u32)
                        ^ (ai.pos[2].to_bits() as u32).rotate_left(9)
                        ^ u32::from(ai.body_zone).wrapping_mul(17);
                    let variant = (hash as usize) % 3;
                    let jitter = ((hash >> 4) & 15) as f32 / 15.0;
                    if ai.outcome == 2 {
                        // Ricochet off helmet or steel chest plate: crisp audible zing for both victim & nearby witnesses.
                        let clip = if ai.body_zone == 0 {
                            [
                                "gear/ricochet_helmet_1.ogg",
                                "gear/ricochet_helmet_2.ogg",
                                "gear/ricochet_helmet_3.ogg",
                            ][variant]
                        } else {
                            [
                                "weapon/ricochet_metal_1.ogg",
                                "weapon/ricochet_metal_2.ogg",
                                "weapon/ricochet_metal_3.ogg",
                            ][variant]
                        };
                        let rate = 0.94 + jitter * 0.14;
                        if is_local_victim {
                            if let Some(cues) = cues.as_mut() {
                                cues.write(InterfaceCue {
                                    clip,
                                    gain: 0.92,
                                    rate,
                                });
                            }
                        } else if let Some(bal) = ballistic.as_mut() {
                            bal.write(ballistics::BallisticSound {
                                clip,
                                pos: glam::DVec3::from_array(ai.pos),
                                max_range_m: 120.0,
                                base_gain: 1.25,
                                rate,
                                enclosure_01: 0.0,
                                is_local: false,
                            });
                        }
                    } else if let Some(bal) = ballistic.as_mut() {
                        let (clip, base_gain, rate) = if ai.material == 3 {
                            ("ballistics/shrapnel_armor_ping.ogg", 0.42, 0.92)
                        } else if ai.material == 2 {
                            ("weapon/impact_stone.ogg", 0.36, 1.12)
                        } else {
                            ("weapon/impact_dirt.ogg", 0.32, 0.95)
                        };
                        bal.write(ballistics::BallisticSound {
                            clip,
                            pos: glam::DVec3::from_array(ai.pos),
                            max_range_m: 48.0,
                            base_gain: if is_local_victim {
                                base_gain * 0.85
                            } else {
                                base_gain
                            },
                            rate,
                            enclosure_01: 0.0,
                            is_local: false,
                        });
                    }
                }
                let slot = usize::from(ai.body_zone != 0);
                let now = time.elapsed_secs();
                if let Some(path) = protection_feedback(
                    local_player_id == Some(ai.target_entity_id),
                    ai.body_zone,
                    ai.outcome,
                ) && now >= next_feedback[slot]
                {
                    next_feedback[slot] = now + if slot == 0 { 1.65 } else { 1.15 };
                    if let Some(cues) = cues.as_mut() {
                        cues.write(InterfaceCue {
                            clip: path,
                            gain: 0.62,
                            rate: 0.94,
                        });
                    } else {
                        requests.write(PlaySoundRequest {
                            relative_path: path.into(),
                        });
                    }
                }
            }
            ServerMessage::PlayerImpactCue {
                entity_id,
                zone,
                ..
            } if local_player_id == Some(*entity_id) => {
                // Direct unarmored hit on the local player: play punchy dry flesh thud + head/chest cue.
                let is_head = *zone == sector0_protocol::BodyZone::Head;
                if let Some(cues) = cues.as_mut() {
                    cues.write(InterfaceCue {
                        clip: "weapon/impact_flesh.ogg",
                        gain: if is_head { 0.95 } else { 0.78 },
                        rate: if is_head { 0.86 } else { 0.96 },
                    });
                    if is_head {
                        cues.write(InterfaceCue {
                            clip: "player/feedback/helmet_ring.ogg",
                            gain: 0.65,
                            rate: 0.88,
                        });
                    } else if matches!(
                        zone,
                        sector0_protocol::BodyZone::Thorax | sector0_protocol::BodyZone::Stomach
                    ) {
                        cues.write(InterfaceCue {
                            clip: "player/feedback/winded.ogg",
                            gain: 0.56,
                            rate: 0.96,
                        });
                    }
                } else {
                    requests.write(PlaySoundRequest {
                        relative_path: "weapon/impact_flesh.ogg".to_owned(),
                    });
                }
            }
            ServerMessage::WeaponShotBroadcast(shot) => {
                let is_local = local_player_id == Some(shot.shooter_entity_id);
                if is_local
                    && local_shot_dedupe
                        .as_deref_mut()
                        .is_some_and(|d| d.consume_if_fresh(now_s))
                {
                    // Local 1P gunshot + bolt clack already fired with 0 ms delay on trigger pull.
                    continue;
                }
                let hash = shot
                    .shooter_entity_id
                    .wrapping_mul(73856093)
                    ^ shot.muzzle_world[0].to_bits() as u32
                    ^ shot.muzzle_world[2].to_bits() as u32
                    ^ (time.elapsed_secs() * 1000.0) as u32;
                let v2 = (hash & 1) as usize;
                let shooter_weapon_id = if is_local {
                    world_state
                        .local_weapon
                        .as_ref()
                        .map(|w| w.weapon_id.as_str())
                } else {
                    world_state
                        .remote_weapon_visuals
                        .get(&shot.shooter_entity_id)
                        .map(|v| v.weapon_id.as_str())
                };
                let path = infantry_shot_clip_for_weapon(
                    shooter_weapon_id,
                    shot.weapon_kind,
                    shot.suppressed,
                    is_local,
                    v2,
                );
                let studio = shooter_weapon_id
                    .filter(|_| is_local && !shot.suppressed)
                    .and_then(arsenal::bank);
                let authored = is_premixed_pd3_shot(path);
                let jitter = ((hash >> 4) & 31) as f32 / 31.0;
                let rate = if authored {
                    1.0
                } else {
                    0.965 + jitter * 0.07
                };
                emit_ballistic(
                    &mut ballistic,
                    &mut requests,
                    ballistics::BallisticSound {
                        clip: path,
                        pos: glam::DVec3::from_array(shot.muzzle_world),
                        max_range_m: ballistics::infantry_shot_range_m(
                            shot.weapon_kind,
                            shot.suppressed,
                        ),
                        base_gain: studio.map_or(1.0, |model| model.gain),
                        rate,
                        enclosure_01: f32::from(shot.enclosure_q) / 255.0,
                        is_local,
                    },
                );
                if is_local
                    && !authored
                    && shot.weapon_kind != 2
                    && let Some(cues) = cues.as_mut()
                {
                    let clack = [
                        "weapon/bolt_clack_1.ogg",
                        "weapon/bolt_clack_2.ogg",
                        "weapon/bolt_clack_3.ogg",
                    ][(hash as usize) % 3];
                    cues.write(InterfaceCue {
                        clip: clack,
                        gain: if shot.suppressed { 0.36 } else { 0.24 },
                        rate: 0.96 + jitter * 0.08,
                    });
                }
            }
            ServerMessage::WeaponBulletImpact(imp) => {
                // Bullets passing cleanly through leaves/foliage should not play a solid wood thud.
                if imp.material_class == sector0_weapons::VoxelMaterialClass::Foliage.wire_tag() {
                    continue;
                }
                // Cap simultaneous multi-pellet buckshot impacts to 3 layered hits per frame to avoid clipping.
                if impact_sfx_this_frame >= 3 {
                    continue;
                }
                let gain = [0.55_f32, 0.33, 0.22][impact_sfx_this_frame];
                let rate = [1.00_f32, 1.07, 0.94][impact_sfx_this_frame];
                impact_sfx_this_frame += 1;
                let path = impact_sound(imp.material_class);
                emit_ballistic(&mut ballistic, &mut requests, ballistics::BallisticSound {
                    clip: path,
                    pos: glam::DVec3::from_array(imp.pos),
                    max_range_m: 140.0,
                    base_gain: gain,
                    rate,
                    enclosure_01: 0.0,
                    is_local: false,
                });
            }
            ServerMessage::WeaponBulletBounce(bounce) => {
                let hash = (bounce.pos[0].to_bits() as u32)
                    ^ (bounce.pos[2].to_bits() as u32).rotate_left(7)
                    ^ u32::from(bounce.bounce_index).wrapping_mul(31);
                let variant = (hash as usize) % 3;
                let is_metal = bounce.material_class
                    == sector0_weapons::VoxelMaterialClass::MetalArmor.wire_tag();
                let path = if is_metal {
                    [
                        "weapon/ricochet_metal_1.ogg",
                        "weapon/ricochet_metal_2.ogg",
                        "weapon/ricochet_metal_3.ogg",
                    ][variant]
                } else {
                    [
                        "weapon/ricochet_stone_1.ogg",
                        "weapon/ricochet_stone_2.ogg",
                        "weapon/ricochet_stone_3.ogg",
                    ][variant]
                };
                let jitter = ((hash >> 4) & 15) as f32 / 15.0;
                let rate = (1.06 - f32::from(bounce.bounce_index) * 0.09 - jitter * 0.10)
                    .clamp(0.74, 1.14);
                // Offset 0.14 m along surface normal so grazing bounces never falsely occlude into
                // the struck block and lose their high-frequency ricochet zing.
                let n = glam::Vec3::from_array(bounce.normal).normalize_or(glam::Vec3::Y);
                let emit_pos = glam::DVec3::from_array(bounce.pos) + n.as_dvec3() * 0.14;
                emit_ballistic(
                    &mut ballistic,
                    &mut requests,
                    ballistics::BallisticSound {
                        clip: path,
                        pos: emit_pos,
                        max_range_m: 260.0,
                        // A close wall can send a bounce and a solid impact together.
                        // Keep the grazing ping below the muzzle instead of saturating it.
                        base_gain: (if is_metal { 0.50 } else { 0.37 })
                            / (1.0 + 0.45 * f32::from(bounce.bounce_index)),
                        rate,
                        enclosure_01: 0.0,
                        is_local: false,
                    },
                );
            }
            ServerMessage::GrenadeEvent(g) => {
                let is_local = local_player_id == Some(g.thrower_entity_id);
                match g.event_kind {
                    0 | 1 => {
                        let clip = if g.event_kind == 0 {
                            "grenade/pin_pull.ogg"
                        } else {
                            "grenade/spoon_pop.ogg"
                        };
                        if is_local {
                            requests.write(PlaySoundRequest {
                                relative_path: clip.to_owned(),
                            });
                        } else if g.pos.iter().all(|v| v.is_finite()) {
                            let pos = glam::DVec3::from_array(g.pos);
                            let in_range = listener_ear.is_none_or(|ear| {
                                pos.distance_squared(ear)
                                    <= f64::from(GRENADE_MECHANISM_MAX_RANGE_M).powi(2)
                            });
                            if in_range {
                                spatial.write(SpatialSound {
                                    npc_fall: None,
                                    clip: Cow::Borrowed(clip),
                                    pos,
                                    gain: if g.event_kind == 0 { 0.72 } else { 0.80 },
                                    rate: 1.0,
                                });
                            }
                        }
                    }
                    3 => {
                        spatial.write(SpatialSound {
                            npc_fall: None,
                            clip: Cow::Borrowed("grenade/bounce.ogg"),
                            pos: glam::DVec3::from_array(g.pos),
                            gain: OBJECT_CONTACT_GAIN,
                            rate: 1.,
                        });
                    }
                    // Detonation (`event_kind == 4`) is voiced by the 3-layer spatial `BlastWaveEvent` pipeline.
                    _ => {}
                }
            }
            ServerMessage::MedicalHoldSync(sync) => {
                if let Some(mw) = med_watch.as_deref_mut() {
                    if sync.status == 2 {
                        mw.hold_states.remove(&sync.entity_id);
                        continue;
                    }
                    let phase_cues = medical_hold_phase_cues(&sync.item_id);
                    if phase_cues.is_empty() {
                        continue;
                    }
                    if mw.hold_states.len() > 128 {
                        mw.hold_states
                            .retain(|id, _| world_state.medical_timelines.contains_key(id));
                    }
                    let is_local = local_player_id == Some(sync.entity_id);
                    let progress = if sync.status == 1 {
                        1.0
                    } else {
                        (f32::from(sync.elapsed_ticks) / f32::from(sync.duration_ticks.max(1)))
                            .clamp(0.0, 1.0)
                    };
                    let state = mw.hold_states.entry(sync.entity_id).or_default();
                    if state.session_id != sync.session_id {
                        state.session_id = sync.session_id;
                        state.fired_mask = 0;
                        // Late observer seeing an already-completed hold only hears the final cue.
                        if sync.status == 1 && phase_cues.len() > 1 {
                            for idx in 0..(phase_cues.len() - 1) {
                                state.fired_mask |= 1u8 << idx;
                            }
                        }
                    }
                    let mut latest: Option<(&'static str, f32)> = None;
                    for (idx, &(threshold, clip, gain)) in phase_cues.iter().enumerate() {
                        if idx >= 8 {
                            break;
                        }
                        let bit = 1u8 << idx;
                        if (state.fired_mask & bit) == 0 && progress >= threshold {
                            state.fired_mask |= bit;
                            latest = Some((clip, gain));
                        }
                    }
                    if sync.status != 0 {
                        mw.hold_states.remove(&sync.entity_id);
                    }
                    if let Some((clip, gain)) = latest {
                        mw.variant = mw.variant.wrapping_add(1);
                        let rate = 0.97 + ((mw.variant % 5) as f32) * 0.015;
                        if is_local {
                            if let Some(cw) = cues.as_mut() {
                                cw.write(InterfaceCue { clip, gain, rate });
                            } else {
                                requests.write(PlaySoundRequest {
                                    relative_path: clip.to_owned(),
                                });
                            }
                        } else if sync.target_kind == 2
                            && let Some(npc) = world_state.ragdoll_npcs.get(&sync.target_id)
                            && npc.pos.iter().all(|v| v.is_finite())
                        {
                            spatial.write(SpatialSound {
                                npc_fall: None,
                                clip: Cow::Borrowed(clip),
                                pos: glam::DVec3::from_array(npc.pos) + glam::DVec3::Y * 1.1,
                                gain: gain * 0.85,
                                rate,
                            });
                        }
                    }
                }
            }
            ServerMessage::PlayerVocalEvent(v) => {
                let is_local = local_player_id == Some(v.entity_id);
                let is_combat = is_combat_vocal(v.vocal_kind);
                if !is_local {
                    if !v.pos.iter().all(|c| c.is_finite()) {
                        continue;
                    }
                    let pos = glam::DVec3::from_array(v.pos);
                    if let Some(ear) = listener_ear
                        && pos.distance_squared(ear) > f64::from(NPC_AUDIO_CULL_RANGE_M).powi(2)
                    {
                        continue;
                    }
                    if remote_vocals_this_frame >= MAX_REMOTE_VOCALS_PER_FRAME {
                        continue;
                    }
                }
                let bucket = usize::from(is_local);
                let slot = usize::from(v.vocal_kind).min(31);
                let n = vocal_state.counters[bucket][slot] as usize;
                let (path, gain_scale): (Cow<'static, str>, f32) = if is_combat {
                    let npc_entry = world_state.ragdoll_npcs.get(&(v.entity_id & 0x7FFF_FFFF));
                    // Never start full combat speech on an NPC that is already dead.
                    if !is_local
                        && v.vocal_kind != VOCAL_COMBAT_DEATH
                        && npc_entry.is_some_and(|e| npc_posture_is_dead(e.posture))
                    {
                        continue;
                    }
                    let bank = npc_voice_bank(npc_entry.map(|e| e.skin_visual_id));
                    let root = sounds_root.as_deref().map(|r| r.0.as_path());
                    let Some(resolved) =
                        vocal_state.resolve_combat_clip(root, bank, v.vocal_kind, n)
                    else {
                        continue;
                    };
                    // Skip fallback mechanical click when active reload phase foley already triggered.
                    if !resolved.is_dedicated
                        && v.vocal_kind == VOCAL_COMBAT_RELOADING
                        && npc_entry.is_some_and(|e| {
                            (e.ai_flags & NPC_AI_FLAG_RELOADING) != 0 && e.anim_progress >= 0.10
                        })
                    {
                        continue;
                    }
                    let scale = if resolved.is_dedicated {
                        1.0
                    } else if matches!(v.vocal_kind, VOCAL_COMBAT_RELOADING | VOCAL_COMBAT_HEALING)
                    {
                        0.55
                    } else {
                        0.82
                    };
                    (resolved.clip, scale)
                } else {
                    (Cow::Borrowed(standard_vocal_clip(v.vocal_kind, n)), 1.0)
                };
                if !is_local
                    && v.vocal_kind != VOCAL_COMBAT_DEATH
                    && !vocal_state.try_acquire_entity_cooldown(v.entity_id, now_s)
                {
                    continue;
                }
                vocal_state.counters[bucket][slot] =
                    vocal_state.counters[bucket][slot].wrapping_add(1);
                if is_local {
                    requests.write(PlaySoundRequest {
                        relative_path: path.into_owned(),
                    });
                    if let Some(mw) = med_watch.as_mut()
                        && now_s.is_finite()
                    {
                        mw.next_pain_groan_s = mw.next_pain_groan_s.max(now_s + 3.5);
                    }
                } else {
                    remote_vocals_this_frame += 1;
                    let npc_tag = if is_combat {
                        let vocal_gen = if v.vocal_kind == VOCAL_COMBAT_DEATH {
                            NPC_VOCAL_DEATH_GEN
                        } else {
                            NPC_VOCAL_LIVE_GEN
                        };
                        Some((v.entity_id & 0x7FFF_FFFF, vocal_gen))
                    } else {
                        None
                    };
                    let world_scale = if is_combat { 0.78 } else { 1.0 };
                    spatial.write(SpatialSound {
                        npc_fall: npc_tag,
                        clip: path,
                        pos: glam::DVec3::from_array(v.pos),
                        gain: ((f32::from(v.intensity_q) / 255.) * gain_scale * world_scale)
                            .clamp(0.0, 1.0),
                        rate: 1.,
                    });
                }
            }
            ServerMessage::UavSpawn(spawn) => {
                // Only play launch propulsion cues for catapult/RATO launchers; quad ground placement stays silent
                // (connect beep fires exclusively on live camera connection in `tactical/uav.rs`).
                if spawn.pos.iter().all(|v| v.is_finite()) {
                    match spawn.spec_id.as_str() {
                        "shahed_136" => {
                            // Route RATO booster roar via weapons/ballistics (~350 m) instead of fast-attenuating SpatialSound.
                            emit_ballistic(&mut ballistic, &mut requests, ballistics::BallisticSound {
                                clip: "uav/rato_launch.ogg",
                                pos: glam::DVec3::from_array(spawn.pos),
                                max_range_m: 350.0,
                                base_gain: 1.25,
                                rate: 1.0,
                                enclosure_01: 0.0,
                                is_local: false,
                            });
                        }
                        "lancet_3" => {
                            spatial.write(SpatialSound {
                                npc_fall: None,
                                clip: Cow::Borrowed("uav/catapult_launch.ogg"),
                                pos: glam::DVec3::from_array(spawn.pos),
                                gain: 0.92,
                                rate: 1.0,
                            });
                        }
                        _ => {}
                    }
                }
            }
            ServerMessage::UavStateBatch(batch) => {
                if let Some(w) = watch.as_deref_mut() {
                    if w.uav_dive_last_s.len() > 128 {
                        w.uav_dive_last_s
                            .retain(|id, _| world_state.uavs.contains_key(id));
                    }
                    for entry in &batch.entries {
                        if matches!(
                            entry.flight_phase,
                            UavFlightPhase::TerminalDive | UavFlightPhase::BurningSpiral
                        ) {
                            let should_fire = match w.uav_dive_last_s.get(&entry.uav_id) {
                                Some(&prev_s) => {
                                    !now_s.is_finite() || now_s < prev_s || now_s - prev_s >= 2.8
                                }
                                None => true,
                            };
                            if should_fire && entry.pos.iter().all(|v| v.is_finite()) {
                                w.uav_dive_last_s.insert(entry.uav_id, now_s);
                                let spec_id = world_state
                                    .uavs
                                    .get(&entry.uav_id)
                                    .map_or("", |r| r.spec_id.as_str());
                                let clip = uav_dive_clip(spec_id);
                                let rate = if entry.flight_phase == UavFlightPhase::BurningSpiral {
                                    0.88
                                } else {
                                    1.0
                                };
                                spatial.write(SpatialSound {
                                    npc_fall: None,
                                    clip: Cow::Borrowed(clip),
                                    pos: glam::DVec3::from_array(entry.pos),
                                    gain: if spec_id.contains("shahed") { 1.0 } else { 0.92 },
                                    rate,
                                });
                            }
                        } else {
                            w.uav_dive_last_s.remove(&entry.uav_id);
                        }
                    }
                }
            }
            ServerMessage::UavDespawn(d) => {
                if let Some(w) = watch.as_deref_mut() {
                    w.uav_dive_last_s.remove(&d.uav_id);
                }
                if d.pos.iter().all(|v| v.is_finite()) && !d.warhead_detonated && d.reason <= 2 {
                    let pos = glam::DVec3::from_array(d.pos);
                    spatial.write(SpatialSound {
                        npc_fall: None,
                        clip: Cow::Borrowed("player/helmet_bump.ogg"),
                        pos,
                        gain: 0.78,
                        rate: 0.88,
                    });
                    spatial.write(SpatialSound {
                        npc_fall: None,
                        clip: Cow::Borrowed("ew/destroyed_sparks.ogg"),
                        pos,
                        gain: 0.55,
                        rate: 1.0,
                    });
                }
            }
            ServerMessage::UavDropProjectile(drop) => {
                // Impact/airburst detonations (`event_kind 1|2`) are voiced by the 3-layer `BlastWaveEvent` pipeline.
                if drop.event_kind == 0 && drop.pos.iter().all(|v| v.is_finite()) {
                    spatial.write(SpatialSound {
                        npc_fall: None,
                        clip: Cow::Borrowed("uav/drop_servo_click.ogg"),
                        pos: glam::DVec3::from_array(drop.pos),
                        gain: 0.75,
                        rate: 1.0,
                    });
                }
            }
            ServerMessage::SpotFeedback(fb) => {
                let clip = if fb.hit {
                    "ui/spot_hit.ogg"
                } else {
                    "ui/spot_miss.ogg"
                };
                if let Some(cw) = cues.as_mut() {
                    cw.write(InterfaceCue {
                        clip,
                        gain: 0.85,
                        rate: 1.0,
                    });
                } else {
                    requests.write(PlaySoundRequest {
                        relative_path: clip.to_owned(),
                    });
                }
            }
            ServerMessage::RadioScanResult(scan) if scan.state == 1 => {
                requests.write(PlaySoundRequest {
                    relative_path: "radio/button_press.ogg".to_owned(),
                });
            }
            ServerMessage::EwJammerRadioSync(sync) => {
                for j in &sync.jammers {
                    if j.just_destroyed && j.pos.iter().all(|v| v.is_finite()) {
                        spatial.write(SpatialSound {
                            npc_fall: None,
                            clip: Cow::Borrowed("ew/destroyed_sparks.ogg"),
                            pos: glam::DVec3::from_array(j.pos),
                            gain: 0.85,
                            rate: 1.0,
                        });
                    }
                }
            }
            _ => {}
        }
    }
}

fn load_or_cache_clip(
    inner: &mut KiraAudioInner,
    relative_path: &str,
    metrics: &mut AudioMetrics,
) -> Option<StaticSoundData> {
    if let Some(cached) = inner.cache.get(relative_path) {
        return Some(cached);
    }
    let path = resolve_sound_path(&inner.sounds_root, relative_path);
    match StaticSoundData::from_file(&path) {
        Ok(raw_data) => {
            let data = shape_gunshot_punch_if_applicable(relative_path, raw_data);
            inner.cache.insert(relative_path.to_owned(), data.clone());
            metrics.cached_clips = inner.cache.len();
            Some(data)
        }
        Err(err) => {
            metrics.last_error = Some(format!("{}: {err}", path.display()));
            tracing::warn!(path = %path.display(), %err, "failed to load ogg clip");
            None
        }
    }
}

fn spawn_loop_handle(
    inner: &mut KiraAudioInner,
    relative_path: &str,
    metrics: &mut AudioMetrics,
) -> Option<StaticSoundHandle> {
    let data = load_or_cache_clip(inner, relative_path, metrics)?
        .loop_region(..)
        .volume(Decibels(-60.0));
    let mgr = inner.manager.as_mut()?;
    match mgr.play(data) {
        Ok(h) => Some(h),
        Err(err) => {
            metrics.last_error = Some(err.to_string());
            None
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn watch_local_vehicle_audio(
    time: Res<Time>,
    ctrl: Option<Res<VehicleControlState>>,
    uav: Option<Res<UavControlState>>,
    phys: Option<Res<crate::tactical::physics::SecondaryPhysicsState>>,
    listener: listener::Listener<'_, '_>,
    joined: Query<&JoinedGame>,
    mut ended: Option<MessageReader<ConnectionEnded>>,
    world_state: Res<Sector0ClientWorldState>,
    catalog: Option<Res<VehicleSpecCatalog>>,
    audio_res: Res<KiraAudioState>,
    mut watch: ResMut<VehicleAudioWatch>,
    mut metrics: ResMut<AudioMetrics>,
    mut cues: MessageWriter<InterfaceCue>,
) {
    let disconnected = ended
        .as_mut()
        .is_some_and(|r| r.read().next().is_some())
        || joined.is_empty();
    if disconnected {
        *watch = VehicleAudioWatch::default();
        if let Ok(mut inner) = audio_res.0.lock() {
            for (_, mut old) in inner.vehicle_loops.drain() {
                old.stop_all();
            }
            if let Some(mut h) = inner.active_crew_voice.take() {
                h.stop(Tween::default());
            }
        }
        metrics.active_loops = 0;
        return;
    }

    let dt = time.delta_secs().clamp(0.0, 0.2);
    let seated_vid = ctrl.as_deref().and_then(|c| c.seated_vehicle_id);
    // Only treat the local player as seated once the authoritative vehicle record exists so
    // disconnect/spawn races never oscillate `last_vehicle_id` and spam `hatch_clank.ogg`.
    let resolved_seated_vid = seated_vid.filter(|vid| world_state.vehicles.contains_key(vid));

    // 1. Seated-only one-shots (authoritative seat enter/exit hatch clank, LRF ping, reload lock/autoloader).
    if watch.last_vehicle_id != resolved_seated_vid {
        let j = watch.next_jitter_01();
        cues.write(InterfaceCue {
            clip: "abrams/hatch_clank.ogg",
            gain: 0.90,
            rate: 0.97 + j * 0.06,
        });
    }
    if let Some(rec) = resolved_seated_vid.and_then(|vid| world_state.vehicles.get(&vid)) {
        if watch.last_vehicle_id != Some(rec.vehicle_id) {
            watch.last_vehicle_id = Some(rec.vehicle_id);
            watch.last_lrf_m = rec.lrf_distance_m;
            watch.last_reload_progress = rec.reload_progress;
        } else {
            let prev_lrf = watch.last_lrf_m;
            watch.last_lrf_m = rec.lrf_distance_m;
            if let Some(lrf) = rec.lrf_distance_m
                && lrf.is_finite()
                && lrf > 0.0
                && prev_lrf.is_none_or(|prev| (prev - lrf).abs() > 0.05)
            {
                cues.write(InterfaceCue {
                    clip: "abrams/lrf_ping.ogg",
                    gain: 0.75,
                    rate: 1.0,
                });
            }
            if watch.last_reload_progress < 0.95 && rec.reload_progress >= 0.95 {
                let has_human_loader = catalog
                    .as_deref()
                    .and_then(|c| c.get(&rec.spec_id))
                    .is_none_or(|s| {
                        s.modules.iter().any(|m| {
                            m.kind == ModuleKind::Loader
                                || (m.id.contains("loader") && !m.id.contains("auto"))
                        })
                    });
                cues.write(InterfaceCue {
                    clip: if has_human_loader {
                        "abrams/reload_lock.ogg"
                    } else {
                        "abrams/reload_autoloader.ogg"
                    },
                    gain: 0.88,
                    rate: 1.0,
                });
            }
            watch.last_reload_progress = rec.reload_progress;
        }
    } else {
        watch.last_vehicle_id = None;
        watch.last_lrf_m = None;
        watch.last_reload_progress = 1.0;
    }

    let Ok(mut inner) = audio_res.0.lock() else {
        return;
    };
    if inner.manager.is_none() {
        return;
    }

    let conc = phys.as_deref().map_or(0.0, |p| {
        if p.concussion_trauma.is_finite() {
            p.concussion_trauma.clamp(0.0, 1.0)
        } else {
            0.0
        }
    });
    let uav_duck = if uav.as_deref().is_some_and(UavControlState::is_live_feed) {
        0.25
    } else {
        1.0
    };
    let world_duck = (1.0 - 0.65 * conc) * uav_duck;

    // 2. Collect up to 6 nearest audible vehicles within 130 m (always prioritizing seated vehicle),
    // matching Java `Sector0AudioEngine` per-loop linear attenuation distances (`sounds.json`).
    const MAX_VEHICLE_AUDIO_DIST_M: f32 = 130.0;
    let listener_pose = listener.pose();
    let mut candidates: Vec<(u32, f32, f32)> = Vec::new();
    for (&vid, rec) in &world_state.vehicles {
        let is_seated = seated_vid == Some(vid);
        let (dist, pan) = if is_seated {
            (0.0_f32, 0.0_f32)
        } else if let Some((ear, yaw_deg)) = listener_pose {
            let offset = glam::DVec3::from_array(rec.smooth_pos()) + glam::DVec3::Y * 1.4 - ear;
            let d = offset.length() as f32;
            if !d.is_finite() || d > MAX_VEHICLE_AUDIO_DIST_M {
                continue;
            }
            (d, propagation::pan(offset, yaw_deg))
        } else {
            continue;
        };
        candidates.push((vid, dist, pan));
    }
    candidates.sort_by(|a, b| {
        let a_seated = seated_vid == Some(a.0);
        let b_seated = seated_vid == Some(b.0);
        b_seated
            .cmp(&a_seated)
            .then_with(|| a.1.total_cmp(&b.1))
    });
    candidates.truncate(6);

    let keep_ids: std::collections::HashSet<u32> = candidates.iter().map(|c| c.0).collect();
    let stale_ids: Vec<u32> = inner
        .vehicle_loops
        .keys()
        .copied()
        .filter(|id| !keep_ids.contains(id))
        .collect();
    for id in stale_ids {
        if let Some(mut old) = inner.vehicle_loops.remove(&id) {
            old.stop_all();
        }
    }

    // Java VehicleLoopSound: VOLUME_LERP = 0.35 / 20Hz (~8.6/s), PITCH_LERP = 0.30 / 20Hz (~7.1/s).
    let alpha_v = 1.0 - (-dt * 8.6).exp();
    let alpha_p = 1.0 - (-dt * 7.1).exp();
    let world_scale = inner.volumes.world * world_duck;
    let mut total_loops = 0usize;

    for (vid, dist, pan) in candidates {
        let Some(rec) = world_state.vehicles.get(&vid) else {
            continue;
        };
        let is_seated = seated_vid == Some(vid);
        let spec = catalog.as_deref().and_then(|c| c.get(&rec.spec_id));
        let engine_kind = spec
            .map(|s| s.mobility.engine_kind)
            .unwrap_or(EngineKind::Turbine);
        let chassis_kind = spec.map(|s| s.chassis_kind).unwrap_or(ChassisKind::Tracked);

        let needs_init = inner
            .vehicle_loops
            .get(&vid)
            .is_none_or(|l| l.spec_id != rec.spec_id);
        if needs_init {
            if let Some(mut old) = inner.vehicle_loops.remove(&vid) {
                old.stop_all();
            }
            let handles = VehicleLoopHandles {
                spec_id: rec.spec_id.clone(),
                engine_idle: None,
                engine_high: None,
                tracks_roll: None,
                turret_traverse: None,
                blowout_fire: None,
                wreck_fire: None,
                field_repair: None,
                idle_vol: 0.0,
                idle_pitch: 0.88,
                high_vol: 0.0,
                high_pitch: 0.78,
                roll_vol: 0.0,
                roll_pitch: 0.85,
                trav_vol: 0.0,
                trav_pitch: 0.86,
                trav_smoothed_ang: 0.0,
                traverse_active: false,
                blowout_vol: 0.0,
                wreck_vol: 0.0,
                repair_vol: 0.0,
            };
            inner.vehicle_loops.insert(vid, handles);
        }

        let (idle_p, high_p) = match engine_kind {
            EngineKind::Turbine => ("abrams/turbine_idle.ogg", "abrams/turbine_high.ogg"),
            EngineKind::Diesel => ("diesel/diesel_idle.ogg", "diesel/diesel_high.ogg"),
        };
        let roll_p = match chassis_kind {
            ChassisKind::Tracked => "abrams/tracks_roll.ogg",
            ChassisKind::Wheeled => "wheeled/tires_roll.ogg",
        };

        let ko = rec.is_knocked_out();
        let interior_gain = if is_seated { 0.55 } else { 1.0 };
        let loop_atten = |att_m: f32| -> f32 {
            if is_seated {
                world_scale
            } else {
                ext_linear_atten(dist, att_m) * world_scale
            }
        };

        let (t_idle_v, t_idle_p, t_high_v, t_high_p, t_roll_v, t_roll_p, ang_v) = if ko {
            (0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0)
        } else {
            let rpm_norm = ((rec.engine_rpm - 750.0) / 2250.0).clamp(0.0, 1.0);
            let idle_vol = (0.85 * (1.0 - 0.72 * rpm_norm) * interior_gain) * loop_atten(42.0);
            let idle_pitch = 0.88 + 0.34 * rpm_norm;
            let high_vol =
                (0.95 * (0.55 * rpm_norm * rpm_norm + 0.45 * rpm_norm) * interior_gain)
                    * loop_atten(56.0);
            let high_pitch = 0.78 + 0.56 * rpm_norm;
            let spd = rec.speed_mps();
            let slip = rec.left_slip.abs().max(rec.right_slip.abs());
            let (roll_vol, roll_pitch) = if spd < 0.35 && slip < 0.12 {
                (0.0, 0.85)
            } else {
                let t = (spd / 14.0).max(slip * 0.85).clamp(0.0, 1.0);
                ((0.18 + 0.78 * t) * interior_gain * loop_atten(44.0), 0.78 + 0.52 * t)
            };
            (
                idle_vol,
                idle_pitch,
                high_vol,
                high_pitch,
                roll_vol,
                roll_pitch,
                rec.turret_angular_vel_rad_s,
            )
        };

        // Authoritative Java flags: blowout venting (1<<3) even when KO, fire active (1<<2) alive or KO,
        // repairing (1<<11) while !KO — each with its own sounds.json attenuation distance.
        let t_blowout_v = if rec.is_blowout_venting() {
            (if is_seated { 0.55 } else { 0.85 }) * loop_atten(48.0)
        } else {
            0.0
        };
        let t_wreck_v = if rec.is_on_fire() {
            (if is_seated { 0.48 } else { 0.74 }) * loop_atten(44.0)
        } else {
            0.0
        };
        let t_repair_v = if rec.is_repairing() && !ko {
            (if is_seated { 0.62 } else { 0.72 }) * loop_atten(28.0)
        } else {
            0.0
        };

        let (
            mut h_idle,
            mut h_high,
            mut h_roll,
            mut h_trav,
            mut h_blowout,
            mut h_wreck,
            mut h_repair,
            idle_v,
            idle_pitch,
            high_v,
            high_pitch,
            roll_v,
            roll_pitch,
            trav_v,
            trav_pitch,
            blowout_v,
            wreck_v,
            repair_v,
        ) = {
            let Some(loops) = inner.vehicle_loops.get_mut(&vid) else {
                continue;
            };
            loops.idle_vol += (t_idle_v - loops.idle_vol) * alpha_v;
            loops.idle_pitch += (t_idle_p - loops.idle_pitch) * alpha_p;
            loops.high_vol += (t_high_v - loops.high_vol) * alpha_v;
            loops.high_pitch += (t_high_p - loops.high_pitch) * alpha_p;
            loops.roll_vol += (t_roll_v - loops.roll_vol) * alpha_v;
            loops.roll_pitch += (t_roll_p - loops.roll_pitch) * alpha_p;
            loops.blowout_vol += (t_blowout_v - loops.blowout_vol) * alpha_v;
            loops.wreck_vol += (t_wreck_v - loops.wreck_vol) * alpha_v;
            loops.repair_vol += (t_repair_v - loops.repair_vol) * alpha_v;
            step_traverse_envelope(
                &mut loops.trav_smoothed_ang,
                &mut loops.traverse_active,
                &mut loops.trav_vol,
                &mut loops.trav_pitch,
                ang_v,
                is_seated,
                ko,
                dt,
            );
            let scaled_trav_v = loops.trav_vol * loop_atten(20.0);
            (
                loops.engine_idle.take(),
                loops.engine_high.take(),
                loops.tracks_roll.take(),
                loops.turret_traverse.take(),
                loops.blowout_fire.take(),
                loops.wreck_fire.take(),
                loops.field_repair.take(),
                loops.idle_vol,
                loops.idle_pitch,
                loops.high_vol,
                loops.high_pitch,
                loops.roll_vol,
                loops.roll_pitch,
                scaled_trav_v,
                loops.trav_pitch,
                loops.blowout_vol,
                loops.wreck_vol,
                loops.repair_vol,
            )
        };

        // Stop silent loops cleanly (Java LOOP_ACTIVE_EPS = 0.012) instead of burning voices at -60 dB.
        const LOOP_EPS: f32 = 0.012;
        update_optional_loop(
            &mut inner,
            &mut h_idle,
            idle_p,
            if idle_v > LOOP_EPS { idle_v } else { 0.0 },
            idle_pitch,
            &mut metrics,
        );
        update_optional_loop(
            &mut inner,
            &mut h_high,
            high_p,
            if high_v > LOOP_EPS { high_v } else { 0.0 },
            high_pitch,
            &mut metrics,
        );
        update_optional_loop(
            &mut inner,
            &mut h_roll,
            roll_p,
            if roll_v > LOOP_EPS { roll_v } else { 0.0 },
            roll_pitch,
            &mut metrics,
        );
        update_optional_loop(
            &mut inner,
            &mut h_trav,
            "abrams/turret_traverse.ogg",
            if trav_v > 0.009 { trav_v } else { 0.0 },
            trav_pitch,
            &mut metrics,
        );
        update_optional_loop(
            &mut inner,
            &mut h_blowout,
            "abrams/blowout_fire.ogg",
            if blowout_v > LOOP_EPS { blowout_v } else { 0.0 },
            1.0,
            &mut metrics,
        );
        update_optional_loop(
            &mut inner,
            &mut h_wreck,
            "abrams/wreck_fire.ogg",
            if wreck_v > LOOP_EPS { wreck_v } else { 0.0 },
            1.0,
            &mut metrics,
        );
        update_optional_loop(
            &mut inner,
            &mut h_repair,
            "abrams/field_repair.ogg",
            if repair_v > LOOP_EPS { repair_v } else { 0.0 },
            1.0,
            &mut metrics,
        );

        let panning = kira::Panning(pan.clamp(-0.9, 0.9));
        for h in [
            h_idle.as_mut(),
            h_high.as_mut(),
            h_roll.as_mut(),
            h_trav.as_mut(),
            h_blowout.as_mut(),
            h_wreck.as_mut(),
            h_repair.as_mut(),
        ]
        .into_iter()
        .flatten()
        {
            h.set_panning(panning, Tween::default());
        }

        if let Some(loops) = inner.vehicle_loops.get_mut(&vid) {
            loops.engine_idle = h_idle;
            loops.engine_high = h_high;
            loops.tracks_roll = h_roll;
            loops.turret_traverse = h_trav;
            loops.blowout_fire = h_blowout;
            loops.wreck_fire = h_wreck;
            loops.field_repair = h_repair;
            total_loops += loops.active_count();
        }
    }
    metrics.active_loops = total_loops;
}

fn update_optional_loop(
    inner: &mut KiraAudioInner,
    handle_slot: &mut Option<StaticSoundHandle>,
    path: &str,
    target_gain: f32,
    pitch: f32,
    metrics: &mut AudioMetrics,
) {
    if target_gain <= 0.002 {
        if let Some(mut h) = handle_slot.take() {
            h.stop(Tween::default());
        }
        return;
    }
    if handle_slot.is_none() {
        *handle_slot = spawn_loop_handle(inner, path, metrics);
    }
    if let Some(h) = handle_slot.as_mut() {
        let transition = if path.starts_with("uav/rotor_") {
            rotor_transition()
        } else {
            Tween::default()
        };
        h.set_volume(Decibels(linear_gain_to_db(target_gain)), transition);
        h.set_playback_rate(safe_playback_rate(pitch), transition);
    }
}

fn rotor_mix(id: &str, rpm: f32) -> (f32, f32) {
    if !rpm.is_finite() || rpm <= 0. {
        return (0., 1.);
    }
    let (reference, level, spread) = match id {
        "mavic_3t" => (6600., 0.27, 0.42),
        "fpv_quad_10" => (9000., 0.30, 0.58),
        "rq20_puma" => (7500., 0.25, 0.39),
        "shahed_136" => (4200., 0.54, 0.56),
        "lancet_3" => (3600., 0.44, 0.72),
        _ => (7200., 0.26, 0.38),
    };
    let load = (rpm / reference).min(1.85);
    let vol = level * (load * 2.).min(1.) * (0.62 + 0.38 * load);
    (vol, (1. + (load - 1.) * spread).clamp(0.65, 1.55))
}

fn rotor_clip(id: &str) -> &'static str {
    match id {
        "mavic_3t" => "uav/rotor_compact.ogg",
        "fpv_quad_10" => "uav/rotor_sport.ogg",
        "rq20_puma" => "uav/rotor_glider.ogg",
        "shahed_136" => "uav/shahed_engine_loop.ogg",
        "lancet_3" => "uav/lancet_dive_whine.ogg",
        _ => "uav/rotor_motor.ogg",
    }
}

fn rotor_transition() -> Tween {
    Tween {
        duration: std::time::Duration::from_millis(115),
        ..Default::default()
    }
}

fn update_observer_sounds(
    inner: &mut KiraAudioInner,
    voices: &[propagation::Voice],
    metrics: &mut AudioMetrics,
) {
    let mut sounds = std::mem::take(&mut inner.tactical_loops.nearby);
    sounds.retain(|id, ch| voices.iter().any(|v| v.id == *id && v.clip == ch.clip));
    metrics.loudest_observer_gain = 0.;
    metrics.loudest_observer_pan = 0.;
    metrics.observer_acoustics = [0.; 4];
    for &voice in voices {
        if let std::collections::hash_map::Entry::Vacant(slot) = sounds.entry(voice.id)
            && let Some(data) = load_or_cache_clip(inner, voice.clip, metrics)
            && let Some(mgr) = inner.manager.as_mut()
        {
            match propagation::Channel::start(mgr, &data, voice, inner.room.as_ref()) {
                Ok(ch) => {
                    slot.insert(ch);
                }
                Err(e) => {
                    metrics.last_error = Some(e);
                    continue;
                }
            }
        }
        if let Some(ch) = sounds.get_mut(&voice.id) {
            ch.apply(voice);
            if voice.gain > metrics.loudest_observer_gain {
                metrics.loudest_observer_gain = voice.gain;
                metrics.loudest_observer_pan = voice.pan;
                metrics.observer_acoustics =
                    [voice.delay, voice.pitch, voice.cutoff as f32, voice.cover];
            }
        }
    }
    metrics.observer_loops = sounds.len();
    inner.tactical_loops.nearby = sounds;
}

/// Local audio-only fixture for repeatable offscreen listener tests.
#[derive(Resource)]
pub(crate) struct AcousticPreview {
    pub spec: String,
    pub pos: glam::DVec3,
    pub velocity: glam::DVec3,
    pub rpm: f32,
    pub start: f64,
}

/// Manages continuous UAV propulsion, EW hum, RF static, NVG hum, and medical heartbeat/breathing loops.
#[allow(clippy::too_many_arguments)]
fn watch_tactical_and_medical_loops(
    time: Res<Time>,
    (columns, blocks): (Option<Res<ColumnStore>>, Option<Res<Blocks>>),
    (mut changes, mut ended): (
        MessageReader<mcrs_minecraft_client_world::column_change::ColumnChange>,
        Option<MessageReader<ConnectionEnded>>,
    ),
    preview: Option<Res<AcousticPreview>>,
    mut field: Local<propagation::Field>,
    (mut med_watch, mut uav_ew_watch): (ResMut<MedAudioWatch>, Local<UavEwBeepWatch>),
    ears: listener::Listener,
    world_state: Res<Sector0ClientWorldState>,
    (uav, radio, phys): (
        Option<Res<UavControlState>>,
        Option<Res<RadioEwState>>,
        Option<Res<crate::tactical::physics::SecondaryPhysicsState>>,
    ),
    joined: Query<&JoinedGame>,
    audio_res: Res<KiraAudioState>,
    mut metrics: ResMut<AudioMetrics>,
    mut cues: MessageWriter<InterfaceCue>,
) {
    let Ok(mut inner) = audio_res.0.lock() else {
        return;
    };
    let terrain = propagation::Terrain(columns.as_deref().zip(blocks.as_deref()));
    let now = time.elapsed_secs_f64();
    let disconnected = ended
        .as_mut()
        .is_some_and(|r| r.read().next().is_some())
        || joined.is_empty();
    if disconnected {
        inner
            .concussion_01_atomic
            .store(0.0_f32.to_bits(), std::sync::atomic::Ordering::Relaxed);
        inner
            .adrenaline_muffle_atomic
            .store(0.0_f32.to_bits(), std::sync::atomic::Ordering::Relaxed);
        inner.tactical_loops.stop_all();
        if let Some(mut h) = inner.active_crew_voice.take() {
            h.stop(Tween::default());
        }
        if let Some((mut h, _)) = inner.active_local_vocal.take() {
            h.stop(Tween::default());
        }
        if let Some(stream) = inner.radio_pcm.as_ref() {
            stream.clear();
        }
        inner.radio_pcm = None;
        if let Some(room) = &mut inner.room {
            room.listen(now, None, terrain, &mut changes, &mut metrics);
        } else {
            for _ in changes.read() {}
        }
        *field = propagation::Field::default();
        *med_watch = MedAudioWatch::default();
        *uav_ew_watch = UavEwBeepWatch::default();
        metrics.observer_loops = 0;
        metrics.loudest_observer_gain = 0.0;
        metrics.loudest_observer_pan = 0.0;
        metrics.observer_acoustics = [0.0; 4];
        return;
    }

    let local_id = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());
    let inf = ears.infantry.as_deref();
    let med = inf
        .and_then(|i| i.qa.medical_override.as_ref())
        .or_else(|| local_id.and_then(|pid| world_state.player_medical.get(&pid)));
    let det = local_id.and_then(|pid| world_state.player_medical_detailed.get(&pid));
    let is_dead = med.is_some_and(|m| m.life_state == LifeStateKind::Dead);

    let conc = if is_dead {
        0.0
    } else {
        phys.as_deref().map_or(0.0, |p| {
            if p.audio_concussion_delay_s > 0.0 {
                0.0
            } else if p.concussion_trauma.is_finite() {
                p.concussion_trauma.clamp(0.0, 1.0)
            } else {
                0.0
            }
        })
    };
    inner
        .concussion_01_atomic
        .store(conc.to_bits(), std::sync::atomic::Ordering::Relaxed);

    // Subtle warm LPF muffling during adrenaline rush or strong morphine/painkiller analgesia.
    let adrenaline_muffle = if is_dead {
        0.0
    } else if let Some(d) = det {
        let adr_s = if d.adrenaline_s.is_finite() {
            d.adrenaline_s.max(0.0)
        } else {
            0.0
        };
        let adr_norm = (adr_s / 15.0).clamp(0.0, 1.0);
        let pk_s = if d.painkiller_s.is_finite() {
            d.painkiller_s.max(0.0)
        } else {
            0.0
        };
        let pk_str = if d.painkiller_strength.is_finite() {
            d.painkiller_strength.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let pk_norm = if pk_s > 0.0 && pk_str >= 0.55 {
            ((pk_str - 0.50) / 0.50).clamp(0.0, 1.0) * (pk_s / 10.0).clamp(0.0, 1.0) * 0.75
        } else {
            0.0
        };
        adr_norm.max(pk_norm).clamp(0.0, 1.0)
    } else {
        0.0
    };
    inner
        .adrenaline_muffle_atomic
        .store(adrenaline_muffle.to_bits(), std::sync::atomic::Ordering::Relaxed);

    if inner.manager.is_none() {
        return;
    }

    let now_s = time.elapsed_secs();

    // 1. UAV propulsion + RF static loops + EW link-lost beep (stop cleanly on death).
    let (uav_spec, uav_gain, uav_pitch, static_gain, live_feed, ew_lost_now, uav_jam) = if is_dead {
        (String::new(), 0.0, 1.0, 0.0, false, false, 0.0)
    } else if let Some(u) = uav.as_deref() {
        if u.is_live_feed()
            && let Some(rec) = active_uav_record(&world_state, u)
        {
            let tel = active_uav_telemetry(&world_state, u);
            let noise = compute_uav_signal_noise(tel, u.impact_static_s);
            let feed_rpm = if rec.prop_rpm > 0.0 {
                rec.prop_rpm
            } else if rec.spec_id == "shahed_136" {
                4200.0
            } else if rec.spec_id == "lancet_3" {
                3600.0
            } else {
                0.0
            };
            let (gain, rpm_n) = rotor_mix(&rec.spec_id, feed_rpm);
            let jam = tel.map_or(0.0, |t| t.jammer_intensity.clamp(0.0, 1.0));
            let ew_lost = (rec.flags & UAV_FLAG_EW_LOST_LINK) != 0
                || tel.is_some_and(|t| {
                    !t.fiber_optic
                        && ((t.link_q <= 0.15 && t.jammer_intensity >= 0.50)
                            || t.jammer_intensity >= 0.85)
                });
            (
                rec.spec_id.clone(),
                gain,
                rpm_n,
                (noise * 0.45).clamp(0.0, 0.5),
                true,
                ew_lost,
                jam,
            )
        } else if u.impact_static_s > 0.01 {
            (
                String::new(),
                0.0,
                1.0,
                (u.impact_static_s / 0.65).clamp(0.0, 1.0) * 0.42,
                false,
                false,
                0.0,
            )
        } else {
            (String::new(), 0.0, 1.0, 0.0, false, false, 0.0)
        }
    } else {
        (String::new(), 0.0, 1.0, 0.0, false, false, 0.0)
    };
    if !is_dead && uav_ew_watch.step(live_feed, ew_lost_now, uav_jam, now_s) {
        cues.write(InterfaceCue {
            clip: "ew/signal_lost_beep.ogg",
            gain: 0.64,
            rate: 1.0,
        });
    } else if is_dead {
        *uav_ew_watch = UavEwBeepWatch::default();
    }
    if inner.tactical_loops.uav_spec != uav_spec {
        if let Some(mut old) = inner.tactical_loops.uav_prop.take() {
            old.stop(Tween::default());
        }
        inner.tactical_loops.uav_spec = uav_spec.clone();
    }
    let world_vol = inner.volumes.world;
    let radio_vol = inner.volumes.radio;
    let uav_clip = rotor_clip(&uav_spec);
    let mut uav_h = inner.tactical_loops.uav_prop.take();
    update_optional_loop(
        &mut inner,
        &mut uav_h,
        uav_clip,
        uav_gain * world_vol,
        uav_pitch,
        &mut metrics,
    );
    inner.tactical_loops.uav_prop = uav_h;
    let listener = ears.pose().filter(|_| uav_spec.is_empty() && !joined.is_empty());
    if let Some(room) = &mut inner.room {
        room.listen(now, listener, terrain, &mut changes, &mut metrics);
    }
    let mut voices = if let Some((ear, yaw)) = listener {
        for (&id, rec) in &world_state.uavs {
            if rec.flight_phase == sector0_protocol::messages::UavFlightPhase::GroundedIdle {
                continue;
            }
            let engine_dead =
                (rec.flags & sector0_protocol::messages::UAV_FLAG_ENGINE_DAMAGED) != 0;
            let effective_rpm = if rec.prop_rpm > 0. {
                rec.prop_rpm
            } else if engine_dead
                || matches!(
                    rec.flight_phase,
                    sector0_protocol::messages::UavFlightPhase::RatoBoost
                        | sector0_protocol::messages::UavFlightPhase::BurningSpiral
                )
            {
                // Shot-out engine or RATO boost: let the moped engine genuinely go silent.
                continue;
            } else if rec.spec_id == "shahed_136" {
                4200.0
            } else if rec.spec_id == "lancet_3" {
                3600.0
            } else {
                continue;
            };
            let pos = rec.render_pose().pos;
            let pre_cull = propagation::max_range(&rec.spec_id) + 35.0;
            if pos.distance_squared(ear) < pre_cull * pre_cull {
                field.emit(
                    now,
                    id,
                    &rec.spec_id,
                    pos,
                    glam::DVec3::from_array(rec.vel.map(f64::from)),
                    effective_rpm,
                );
            }
        }
        if let Some(p) = preview {
            field.emit(
                now,
                u32::MAX,
                &p.spec,
                p.pos + p.velocity * (now - p.start),
                p.velocity,
                p.rpm,
            );
        }
        field.listen(now, ear, yaw, ears.seated(), |a, b| {
            inner
                .ballistics
                .cover_cache
                .get_or_trace(a, b, |a, b| terrain.cover(a, b))
        })
    } else {
        *field = propagation::Field::default();
        Vec::new()
    };
    for v in &mut voices {
        v.gain *= world_vol;
    }
    update_observer_sounds(&mut inner, &voices, &mut metrics);

    let mut static_h = inner.tactical_loops.radio_static.take();
    update_optional_loop(
        &mut inner,
        &mut static_h,
        "ew/radio_static_loop.ogg",
        static_gain * radio_vol,
        1.0,
        &mut metrics,
    );
    inner.tactical_loops.radio_static = static_h;

    // 2. Active EW Jammer hum (stops cleanly on death or loss/destruction of carried EW jammer).
    let has_active_carried_ew = local_id.is_some_and(|pid| {
        world_state.ew_jammers.values().any(|e| {
            e.owner_entity_id == pid && e.placement_mode == 0 && e.active && !e.just_destroyed
        })
    });
    let ew_gain = if !is_dead
        && has_active_carried_ew
        && radio.as_deref().is_some_and(|r| r.ew_active)
    {
        0.18 * radio_vol
    } else {
        0.0
    };
    let mut ew_h = inner.tactical_loops.ew_hum.take();
    update_optional_loop(
        &mut inner,
        &mut ew_h,
        "ew/jammer_hum_loop.ogg",
        ew_gain,
        1.0,
        &mut metrics,
    );
    inner.tactical_loops.ew_hum = ew_h;

    // 3. Infantry NVG transformer hum (stops cleanly on death).
    let nvg_gain = if !is_dead && inf.is_some_and(|i| i.infantry_nvg_active) {
        0.14 * world_vol
    } else {
        0.0
    };
    let mut nvg_h = inner.tactical_loops.nvg_hum.take();
    update_optional_loop(
        &mut inner,
        &mut nvg_h,
        "gear/nvg_hum_loop.ogg",
        nvg_gain,
        1.0,
        &mut metrics,
    );
    inner.tactical_loops.nvg_hum = nvg_h;

    // 4. Medical heartbeat, heavy breathing & detailed pain/cough/vomit cues.
    let (hb_gain, hb_pitch, breath_gain) = if let Some(m) = med {
        if m.life_state == LifeStateKind::Dead {
            med_watch.last_pain = 0.0;
            (0.0, 1.0, 0.0)
        } else {
            let hp: f32 = m.zones.iter().map(|z| z.hp.max(0.0)).sum();
            let max_hp: f32 = m.zones.iter().map(|z| z.max_hp.max(1.0)).sum();
            let loss = (1.0 - hp / max_hp).clamp(0.0, 1.0);
            let bleeding = m.zones.iter().any(|z| z.bleeding);
            let (eff_pain, limp, fractured, pk_suppressed, adr) = if let Some(d) = det {
                let p = if d.effective_pain_01.is_finite() {
                    d.effective_pain_01.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let frac = d.limp_mode > 0
                    || d.weapon_mods.impaired_arm_flags != 0
                    || d.zones.iter().any(|z| z.hp <= 0.01);
                let pk = d.painkiller_strength >= 0.70 || d.adrenaline_s > 0.0;
                (p, d.limp_mode, frac, pk, d.adrenaline_s.max(0.0))
            } else {
                (0.0, 0, false, false, 0.0)
            };
            // Event-driven detailed medical vocals: pain spikes, periodic severe pain, cough & vomit.
            if let Some(d) = det {
                if d.cough_event_seq != 0 && d.cough_event_seq != med_watch.last_cough_seq {
                    med_watch.last_cough_seq = d.cough_event_seq;
                    med_watch.variant = med_watch.variant.wrapping_add(1);
                    let clip = [
                        "med/voice/cough_stomach_1.ogg",
                        "med/voice/cough_stomach_2.ogg",
                        "med/voice/cough_stomach_3.ogg",
                    ][(med_watch.variant as usize) % 3];
                    cues.write(InterfaceCue {
                        clip,
                        gain: 0.65,
                        rate: 1.0,
                    });
                    if now_s.is_finite() {
                        med_watch.next_pain_groan_s =
                            med_watch.next_pain_groan_s.max(now_s + 3.5);
                    }
                }
                if d.vomit_event_seq != 0 && d.vomit_event_seq != med_watch.last_vomit_seq {
                    med_watch.last_vomit_seq = d.vomit_event_seq;
                    med_watch.variant = med_watch.variant.wrapping_add(1);
                    let clip = [
                        "med/voice/vomit_retch_1.ogg",
                        "med/voice/vomit_retch_2.ogg",
                    ][(med_watch.variant as usize) % 2];
                    cues.write(InterfaceCue {
                        clip,
                        gain: 0.72,
                        rate: 1.0,
                    });
                    if now_s.is_finite() {
                        med_watch.next_pain_groan_s =
                            med_watch.next_pain_groan_s.max(now_s + 3.5);
                    }
                }
                let pain_delta = eff_pain - med_watch.last_pain;
                med_watch.last_pain = eff_pain;
                if !pk_suppressed
                    && ((pain_delta >= 0.14 && eff_pain >= 0.22)
                        || (eff_pain >= 0.30 && now_s >= med_watch.next_pain_groan_s))
                {
                    med_watch.variant = med_watch.variant.wrapping_add(1);
                    let clip = [
                        "med/voice/pain_groan_1.ogg",
                        "med/voice/pain_groan_2.ogg",
                        "med/voice/pain_groan_3.ogg",
                        "med/voice/pain_groan_4.ogg",
                    ][(med_watch.variant as usize) % 4];
                    cues.write(InterfaceCue {
                        clip,
                        gain: (0.34 + eff_pain * 0.44).clamp(0.34, 0.78),
                        rate: 0.95 + ((med_watch.variant % 5) as f32) * 0.025,
                    });
                    med_watch.next_pain_groan_s = now_s + (9.5 - eff_pain * 4.5).clamp(4.5, 9.5);
                }
            }
            let stress = loss
                .max(eff_pain * 0.85)
                .max(if fractured || limp > 0 { 0.42 } else { 0.0 })
                .max(if adr > 0.0 { 0.45 } else { 0.0 });
            let hb = if stress > 0.24 || bleeding || m.life_state == LifeStateKind::Downed {
                (stress * 0.48 + if bleeding { 0.14 } else { 0.0 }).clamp(0.0, 0.56)
            } else {
                0.0
            };
            let br = if stress > 0.20 || bleeding || limp > 0 {
                (stress * 0.38 + if bleeding { 0.10 } else { 0.0 }).clamp(0.0, 0.44)
            } else {
                0.0
            };
            let pitch = (0.90 + stress * 0.52 + if adr > 0.0 { 0.14 } else { 0.0 }).clamp(0.85, 1.55);
            (hb, pitch, br)
        }
    } else {
        med_watch.last_pain = 0.0;
        (0.0, 1.0, 0.0)
    };
    // Boost low-frequency heartbeat during blast concussion (`conc > 0.12`) so it pulses through the LPF.
    let conc_hb = if conc > 0.12 {
        (0.28 + 0.48 * ((conc - 0.12) / 0.88)).clamp(0.0, 0.76)
    } else {
        0.0
    };
    let hb_gain = hb_gain.max(conc_hb);
    let hb_pitch = if conc > 0.12 {
        hb_pitch.min(0.88 + 0.14 * conc)
    } else {
        hb_pitch
    };
    let mut hb_h = inner.tactical_loops.med_heartbeat.take();
    update_optional_loop(
        &mut inner,
        &mut hb_h,
        "med/voice/heartbeat_loop.ogg",
        hb_gain * world_vol,
        hb_pitch,
        &mut metrics,
    );
    inner.tactical_loops.med_heartbeat = hb_h;

    // Never overlap continuous heavy breathing on top of an active wounded groan, gasp, cough, or hit cue.
    let vocal_busy = poll_local_vocal(&mut inner).is_some()
        || inner
            .last_local_vocal_finished_at
            .is_some_and(|t| t.elapsed().as_secs_f32() < 0.45);
    let eff_breath_gain = if vocal_busy {
        0.0
    } else {
        breath_gain * world_vol
    };
    let mut br_h = inner.tactical_loops.med_breath.take();
    update_optional_loop(
        &mut inner,
        &mut br_h,
        "med/voice/heavy_breath_loop.ogg",
        eff_breath_gain,
        1.0,
        &mut metrics,
    );
    inner.tactical_loops.med_breath = br_h;

    // 5. Severe blast trauma subtle tinnitus ONLY when `conc > 0.72` (strictly `<= 0.05` gain);
    // primary concussion feel is the real-time 2-pole LPF + ear-ducking in `audio::output::Output`.
    let tinnitus_gain = if conc > 0.72 {
        (((conc - 0.72) / 0.28).clamp(0.0, 1.0) * 0.048).min(0.05) * world_vol
    } else {
        0.0
    };
    let mut conc_h = inner.tactical_loops.concussion_ring.take();
    update_optional_loop(
        &mut inner,
        &mut conc_h,
        "audio/tinnitus_mild.ogg",
        tinnitus_gain,
        1.0,
        &mut metrics,
    );
    inner.tactical_loops.concussion_ring = conc_h;
}

struct ActiveNpcVoice {
    handle: StaticSoundHandle,
    pos: glam::DVec3,
    base_gain: f32,
    max_range: f32,
    clip_vol: f32,
    is_speech: bool,
}

#[allow(clippy::too_many_arguments)]
fn drain_sound_requests(
    world: Res<Sector0ClientWorldState>,
    mut voices: Local<HashMap<(u32, u16), ActiveNpcVoice>>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    ears: listener::Listener,
    mut ended: Option<MessageReader<ConnectionEnded>>,
    mut spatial: MessageReader<SpatialSound>,
    mut requests: MessageReader<PlaySoundRequest>,
    mut reload_audio: MessageReader<LocalReloadAudio>,
    mut cues: MessageReader<InterfaceCue>,
    mut crew_voices: MessageReader<CrewVoiceRequest>,
    mut pcm_requests: MessageReader<PlayPcmFrameRequest>,
    audio_res: Res<KiraAudioState>,
    mut metrics: ResMut<AudioMetrics>,
) {
    let Ok(mut audio) = audio_res.0.lock() else {
        return;
    };
    if ended
        .as_mut()
        .is_some_and(|r| r.read().next().is_some())
    {
        for (_, mut v) in voices.drain() {
            v.handle.stop(Tween::default());
        }
        if let Some(mut h) = audio.active_crew_voice.take() {
            h.stop(Tween::default());
        }
        if let Some((mut h, _)) = audio.active_local_vocal.take() {
            h.stop(Tween::default());
        }
        if let Some(mut h) = audio.active_local_reload.take() {
            h.handle.stop(Tween::default());
        }
        if let Some(stream) = audio.radio_pcm.as_ref() {
            stream.clear();
        }
        audio.radio_pcm = None;
        audio.ballistics.reset_active_state();
        metrics.npc_voices_active = 0;
        for _ in spatial.read() {}
        for _ in reload_audio.read() {}
        for _ in crew_voices.read() {}
        for _ in pcm_requests.read() {}
        return;
    }
    let current = |(id, generation): (u32, u16)| {
        use sector0_protocol::messages::{NPC_AI_FLAG_DOWNED, NpcPosture};
        if generation == NPC_VOCAL_LIVE_GEN {
            return world
                .ragdoll_npcs
                .get(&id)
                .is_none_or(|e| !npc_posture_is_dead(e.posture));
        }
        if generation == NPC_VOCAL_DEATH_GEN {
            return true;
        }
        world.ragdoll_npcs.get(&id).is_some_and(|e| {
            e.posture == NpcPosture::KnockedDown
                && e.ai_flags & NPC_AI_FLAG_DOWNED != 0
                && e.fall.is_some_and(|f| f.generation == generation)
        })
    };
    let live_ear = ears.pose();
    let live_seated = ears.seated();
    let live_terrain = propagation::Terrain(columns.as_deref().zip(blocks.as_deref()));
    voices.retain(|key, voice| {
        if voice.handle.state() == kira::sound::PlaybackState::Stopped {
            return false;
        }
        if !current(*key) {
            voice.handle.stop(Tween {
                duration: std::time::Duration::from_millis(60),
                ..Tween::default()
            });
            metrics.npc_voices_cancelled = metrics.npc_voices_cancelled.saturating_add(1);
            return false;
        }
        // Continuously update 3D distance attenuation, wall occlusion, and stereo pan as the
        // player walks away, turns, or the speaking NPC moves.
        if let Some((ear, yaw)) = live_ear {
            if let Some(npc) = world.ragdoll_npcs.get(&key.0)
                && npc.pos.iter().all(|c| c.is_finite())
            {
                voice.pos = glam::DVec3::from_array(npc.pos) + glam::DVec3::Y * 1.5;
            }
            let offset = voice.pos - ear;
            let d = offset.length() as f32;
            let gain = if !d.is_finite() || d >= voice.max_range {
                0.0
            } else {
                let cover = audio
                    .ballistics
                    .cover_cache
                    .get_or_trace(ear, voice.pos, |a, b| live_terrain.cover(a, b));
                let mix = if voice.is_speech {
                    propagation::path_with_profile(d, cover, live_seated, voice.max_range, 2.5, 24.0)
                } else {
                    propagation::path(d, cover, live_seated)
                };
                voice.base_gain
                    * mix.gain
                    * (1.0 - d / voice.max_range).powi(2)
                    * voice.clip_vol
            };
            let pan = propagation::pan(offset, yaw);
            let tween = Tween {
                duration: std::time::Duration::from_millis(45),
                ..Tween::default()
            };
            voice
                .handle
                .set_volume(Decibels(linear_gain_to_db(gain)), tween);
            voice.handle.set_panning(
                kira::Panning(if pan.is_finite() {
                    pan.clamp(-0.95, 0.95)
                } else {
                    0.0
                }),
                tween,
            );
        }
        true
    });
    for event in spatial.read() {
        if let Some(key) = event.npc_fall {
            if is_npc_vocal_gen(key.1) {
                if !current(key) {
                    continue;
                }
                // New combat line or death groan immediately cuts off any previous line from this NPC.
                if let Some(mut prev) = voices.remove(&(key.0, NPC_VOCAL_LIVE_GEN)) {
                    prev.handle.stop(Tween {
                        duration: std::time::Duration::from_millis(50),
                        ..Tween::default()
                    });
                }
            } else if !current(key) || voices.contains_key(&key) {
                continue;
            }
        }
        let Some((ear, yaw)) = ears.pose() else {
            continue;
        };
        let clip_str = event.clip.as_ref();
        let is_speech = clip_str.starts_with("npc/voice/");
        let offset = event.pos - ear;
        let d = offset.length() as f32;
        let max_range = spatial_max_range_m(clip_str);
        if d >= max_range
            || !d.is_finite()
            || !event.gain.is_finite()
            || event.gain <= 0.
        {
            continue;
        }
        let pan = propagation::pan(offset, yaw);
        let terrain = propagation::Terrain(columns.as_deref().zip(blocks.as_deref()));
        let cover = audio
            .ballistics
            .cover_cache
            .get_or_trace(ear, event.pos, |a, b| terrain.cover(a, b));
        let mix = if is_speech {
            propagation::path_with_profile(d, cover, ears.seated(), max_range, 2.5, 24.0)
        } else {
            propagation::path(d, cover, ears.seated())
        };
        let clip_vol = audio.volumes.for_clip(clip_str);
        // Real-time cotton-ears LPF + ear-ducking runs on `audio::output::Output`.
        let gain = event.gain
            * mix.gain
            * (1. - d / max_range).powi(2)
            * clip_vol;
        if gain <= 0.001 {
            continue;
        }
        let cutoff = mix.cutoff.clamp(220.0, 14_500.0);
        if let Some(clip) = load_or_cache_clip(&mut audio, clip_str, &mut metrics) {
            let clip = clip
                .start_time(std::time::Duration::from_secs_f32(
                    d / crate::tactical::physics::SPEED_OF_SOUND_MPS,
                ))
                .volume(Decibels(linear_gain_to_db(gain)))
                .panning(kira::Panning(if pan.is_finite() {
                    pan.clamp(-0.95, 0.95)
                } else {
                    0.0
                }))
                .playback_rate(safe_playback_rate(event.rate));
            let band_idx = ballistics::select_ballistic_band(cutoff);
            let audio = &mut *audio;
            if let Some(mgr) = audio.manager.as_mut() {
                let result = if let Some(buses) =
                    audio.spatial_buses.ensure(mgr, audio.room.as_ref())
                {
                    buses[band_idx].play(clip).map_err(|e| e.to_string())
                } else {
                    mgr.play(clip).map_err(|e| e.to_string())
                };
                match result {
                    Ok(handle) => {
                        if clip_str.starts_with("player/steps/")
                            || clip_str.starts_with("player/crawl_")
                        {
                            metrics.steps_started = metrics.steps_started.saturating_add(1);
                            if let Cow::Borrowed(s) = &event.clip {
                                metrics.last_step = Some(*s);
                            }
                        }
                        if clip_str.starts_with("player/feedback/fall_") {
                            metrics.fall_sounds_started =
                                metrics.fall_sounds_started.saturating_add(1);
                            if let Cow::Borrowed(s) = &event.clip {
                                metrics.last_fall_sound = Some(*s);
                            }
                        }
                        if let Some(key) = event.npc_fall {
                            voices.insert(
                                key,
                                ActiveNpcVoice {
                                    handle,
                                    pos: event.pos,
                                    base_gain: event.gain,
                                    max_range,
                                    clip_vol,
                                    is_speech,
                                },
                            );
                            metrics.npc_voices_started =
                                metrics.npc_voices_started.saturating_add(1);
                        }
                    }
                    Err(e) => {
                        metrics.last_error = Some(e);
                        continue;
                    }
                }
            }
            metrics.sounds_played_total = metrics.sounds_played_total.saturating_add(1);
        }
    }
    metrics.npc_voices_active = voices.len();
    poll_local_vocal(&mut audio);
    for ev in reload_audio.read() {
        match *ev {
            LocalReloadAudio::Stop { fade_ms } => {
                if let Some(prev) = audio.active_local_reload.as_mut() {
                    prev.cancel(fade_ms);
                }
            }
            LocalReloadAudio::Start {
                relative_path,
                rate,
            } => {
                if let Some(mut prev) = audio.active_local_reload.take() {
                    prev.cancel(45);
                }
                let cat_vol = audio.volumes.for_clip(relative_path);
                if cat_vol <= 0.001 {
                    continue;
                }
                if let Some(clip) = load_or_cache_clip(&mut audio, relative_path, &mut metrics) {
                    let duration_s = clip.duration().as_secs_f64();
                    let clip = clip
                        .volume(Decibels(linear_gain_to_db(cat_vol)))
                        .playback_rate(premixed_reload_rate(rate));
                    let audio = &mut *audio;
                    if let Some(mgr) = audio.manager.as_mut() {
                        let result = if let Some(track) = audio
                            .room
                            .as_mut()
                            .and_then(|room| room.local_contact(relative_path))
                        {
                            track.play(clip)
                        } else {
                            mgr.play(clip)
                        };
                        match result {
                            Ok(handle) => {
                                audio.active_local_reload =
                                    Some(LocalReloadTrack { handle, duration_s });
                                metrics.sounds_played_total =
                                    metrics.sounds_played_total.saturating_add(1);
                            }
                            Err(err) => {
                                metrics.last_error = Some(err.to_string());
                            }
                        }
                    }
                }
            }
        }
    }
    let local = requests.read().map(|r| (r.relative_path.as_str(), None));
    let controls = cues.read().map(|cue| (cue.clip, Some(*cue)));
    for (path, cue) in local.chain(controls) {
        let cat_vol = audio.volumes.for_clip(path);
        let gain = cue.map_or(1.0, |c| c.gain) * cat_vol;
        if gain <= 0.001 {
            continue;
        }
        let vocal_gate = if let Some(prio) = local_vocal_priority(path) {
            let decision = check_local_vocal_gate(&mut audio, prio);
            if decision == VocalGateDecision::Skip {
                continue;
            }
            Some((prio, decision))
        } else {
            None
        };
        let clip = load_or_cache_clip(&mut audio, path, &mut metrics);
        if let Some(clip) = clip {
            let clip = if let Some(cue) = cue {
                clip.volume(Decibels(linear_gain_to_db(gain)))
                    .playback_rate(safe_playback_rate(cue.rate))
            } else {
                let rate = foley_micro_pitch_rate(path, &mut audio.foley_pitch_seq);
                let clip = if (cat_vol - 1.0).abs() > 0.002 {
                    clip.volume(Decibels(linear_gain_to_db(gain)))
                } else {
                    clip
                };
                if (rate - 1.0).abs() > 1e-4 {
                    clip.playback_rate(safe_playback_rate(rate))
                } else {
                    clip
                }
            };
            let audio = &mut *audio;
            if let Some(mgr) = audio.manager.as_mut() {
                if let Some((_, VocalGateDecision::PreemptAndPlay)) = vocal_gate
                    && let Some((mut prev, _)) = audio.active_local_vocal.take()
                {
                    prev.stop(Tween {
                        duration: std::time::Duration::from_millis(45),
                        ..Default::default()
                    });
                }
                let result = if let Some(track) = audio
                    .room
                    .as_mut()
                    .and_then(|room| room.local_contact(path))
                {
                    track.play(clip)
                } else {
                    mgr.play(clip)
                };
                match result {
                    Ok(handle) => {
                        if let Some((prio, _)) = vocal_gate {
                            audio.active_local_vocal = Some((handle, prio));
                        }
                        metrics.sounds_played_total = metrics.sounds_played_total.saturating_add(1);
                    }
                    Err(err) => {
                        metrics.last_error = Some(err.to_string());
                        tracing::warn!(%err, "failed to play clip via kira");
                    }
                }
            } else {
                // Muted/headless still validates decoding via StaticSoundData::from_file.
                metrics.sounds_played_total = metrics.sounds_played_total.saturating_add(1);
            }
        }
    }
    for cv in crew_voices.read() {
        let gain = (cv.gain * audio.volumes.world).clamp(0.0, 1.0);
        if gain <= 0.001 {
            continue;
        }
        if let Some(clip) = load_or_cache_clip(&mut audio, &cv.relative_path, &mut metrics) {
            if let Some(mut prev) = audio.active_crew_voice.take() {
                prev.stop(Tween::default());
            }
            let clip = clip.volume(Decibels(linear_gain_to_db(gain)));
            if let Some(mgr) = audio.manager.as_mut() {
                match mgr.play(clip) {
                    Ok(h) => {
                        audio.active_crew_voice = Some(h);
                        metrics.sounds_played_total = metrics.sounds_played_total.saturating_add(1);
                    }
                    Err(err) => {
                        metrics.last_error = Some(err.to_string());
                    }
                }
            } else {
                metrics.sounds_played_total = metrics.sounds_played_total.saturating_add(1);
            }
        }
    }
    for pcm in pcm_requests.read() {
        if pcm.samples.is_empty() {
            continue;
        }
        let count = pcm.samples.len() as u64;
        if audio.radio_pcm.is_none()
            && let Some(mgr) = audio.manager.as_mut()
        {
            match mgr.play(radio_stream::RadioPcmStreamData) {
                Ok(handle) => audio.radio_pcm = Some(handle),
                Err(err) => {
                    metrics.last_error = Some(err.to_string());
                }
            }
        }
        if let Some(stream) = audio.radio_pcm.as_ref() {
            stream.push(&pcm.samples, pcm.sample_rate_hz, pcm.gain * audio.volumes.radio);
            metrics.pcm_submitted = metrics.pcm_submitted.saturating_add(count);
            metrics.sounds_played_total = metrics.sounds_played_total.saturating_add(1);
        } else {
            metrics.pcm_skipped = metrics.pcm_skipped.saturating_add(count);
        }
    }
}

fn impact_sound(tag: u8) -> &'static str {
    use sector0_weapons::VoxelMaterialClass::*;
    match sector0_weapons::VoxelMaterialClass::from_wire_tag(tag) {
        Some(Glass) => "weapon/impact_glass.ogg",
        Some(Foliage | Wood) => "weapon/impact_wood.ogg",
        Some(DirtSand | Water) => "weapon/impact_dirt.ogg",
        Some(MetalArmor) => "weapon/impact_metal.ogg",
        None if tag == 8 => "weapon/impact_flesh.ogg",
        _ => "weapon/impact_stone.ogg",
    }
}

fn resolve_sound_path(root: &Path, relative: &str) -> PathBuf {
    let clean = relative.trim_start_matches(['/', '\\']);
    root.join(clean)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_volume_mix_routes_categories_and_scales_cleanly() {
        let mut hud = crate::menu::HudOptions::default();
        assert_eq!(hud.master_volume, 100);
        assert_eq!(hud.weapons_volume, 75);
        hud.weapons_volume = 50;
        hud.world_volume = 80;
        hud.radio_volume = 25;
        let mix = AudioVolumeMix::from_hud(hud);
        assert!((mix.master - 1.0).abs() < 1e-5);
        assert!((mix.for_clip("weapon/ak12_fire.ogg") - mix.weapons).abs() < 1e-5);
        assert!((mix.for_clip("abrams/cannon_fire.ogg") - mix.weapons).abs() < 1e-5);
        assert!((mix.for_clip("radio/ptt_click.ogg") - mix.radio).abs() < 1e-5);
        assert!((mix.for_clip("abrams/engine_idle.ogg") - mix.world).abs() < 1e-5);
        assert!(mix.weapons > 0.25 && mix.weapons < 0.50);
        assert_eq!(AudioVolumeMix::from_percent(0), 0.0);
    }

    #[test]
    fn radio_mic_callback_is_bounded_and_recovers_after_a_discontinuity() {
        for rate in [8_000, 16_000, 44_100, 48_000] {
            let mut capture = MicBuffer::new(rate);
            for _ in 0..4 {
                let data = vec![0.5_f32; (rate as usize / 100) * 2];
                capture.push(&data, 2, |v| v);
            }
            assert_eq!(capture.samples.len(), sector0_radio::AUDIO_FRAME_SAMPLES);
            assert!(capture.samples.iter().all(|&s| (s - 16_383).abs() <= 1));
            let overflow = vec![-0.5_f32; rate as usize];
            capture.push(&overflow, 1, |v| v);
            assert!(capture.samples.len() <= sector0_radio::AUDIO_FRAME_SAMPLES * 4);
            assert!(capture.samples.iter().all(|&s| s < 0));
            capture.reset();
            assert!(capture.samples.is_empty());
        }
    }

    #[test]
    fn radio_mic_recovers_from_xrun_and_releases_the_worker_on_drop() {
        let state = Arc::new(MicStreamState {
            buffer: Mutex::new(Some(MicBuffer::new(16_000))),
            ..Default::default()
        });
        let (lifetime, stop) = std::sync::mpsc::channel();
        let handle = MicCaptureHandle {
            state: Arc::clone(&state),
            _lifetime: lifetime,
        };
        state.capture(&[0.2; 100], 1, |v| v);
        state.on_error(cpal::ErrorKind::Xrun.into());
        state.capture(&[-0.2; 100], 1, |v| v);
        let mut out = vec![1; 16];
        handle.drain_into(&mut out, MIC_CAPACITY);
        assert_eq!(out.len(), 100);
        assert!(out.iter().all(|&sample| sample < 0));
        assert!(handle.error().is_none());
        state.on_error(cpal::ErrorKind::DeviceNotAvailable.into());
        assert!(handle.error().is_some());
        drop(handle);
        assert!(matches!(
            stop.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        ));
    }

    #[test]
    fn armor_events_route_to_the_local_listener_and_throttle_each_cue_separately() {
        let mut app = App::new();
        app.add_message::<Sector0ServerEvent>()
            .add_message::<PlaySoundRequest>()
            .add_message::<SpatialSound>()
            .init_resource::<Time>()
            .init_resource::<Sector0ClientWorldState>()
            .add_systems(Update, trigger_server_sounds);
        app.world_mut().spawn(JoinedGame {
            player_id: 7,
            dimensions: vec![],
        });
        let mut send = |dt, events: &[(u32, u8)]| {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(dt));
            for &(target_entity_id, body_zone) in events {
                app.world_mut().write_message(Sector0ServerEvent {
                    message: ServerMessage::ArmorImpactEvent(
                        sector0_protocol::messages::ArmorImpactEventMsg {
                            target_entity_id,
                            body_zone,
                            outcome: 0,
                            material: 0,
                            pos: [0.; 3],
                            normal: [0., 1., 0.],
                        },
                    ),
                });
            }
            app.update();
            app.world_mut()
                .resource_mut::<Messages<PlaySoundRequest>>()
                .drain()
                .map(|r| r.relative_path)
                .collect::<Vec<_>>()
        };
        assert!(send(0, &[(9, 0), (9, 1)]).is_empty());
        let ring = "player/feedback/helmet_ring.ogg";
        let breath = "player/feedback/winded.ogg";
        assert_eq!(send(10, &[(7, 0), (7, 0), (7, 1), (7, 2)]), [ring, breath]);
        assert_eq!(send(1200, &[(7, 0), (7, 2)]), [breath]);
        assert_eq!(send(500, &[(7, 0), (7, 1)]), [ring]);
    }

    #[test]
    fn protection_sounds_are_local_and_rotors_stop_at_rest() {
        assert!(protection_feedback(false, 0, 0).is_none());
        assert!(protection_feedback(true, 3, 0).is_none());
        assert_ne!(
            protection_feedback(true, 0, 0),
            protection_feedback(true, 1, 0)
        );
        assert_eq!(rotor_mix("mavic_3t", 0.).0, 0.);
        for id in ["mavic_3t", "fpv_quad_10", "rq20_puma"] {
            let (g, p) = rotor_mix(id, 4700.);
            let (g2, p2) = rotor_mix(id, 10500.);
            assert!(g > 0. && g2 > g && p2 > p && p > 0.65 && p2 < 1.46);
        }
    }

    #[test]
    fn impact_audio_matches_java_for_all_materials() {
        let samples = [
            "glass", "wood", "wood", "dirt", "stone", "stone", "metal", "dirt", "flesh",
        ];
        for (tag, sample) in samples.into_iter().enumerate() {
            assert_eq!(
                impact_sound(tag as u8),
                format!("weapon/impact_{sample}.ogg")
            );
        }
    }

    #[test]
    fn listener_mix_respects_distance_direction_and_cabin() {
        let sound = |x: f64, yaw, cabin| {
            (
                propagation::path(x.abs() as f32, 0., cabin).gain,
                propagation::pan(glam::DVec3::new(x, 0., 0.), yaw),
            )
        };
        let (near, right) = sound(-4., 0., false);
        assert!(near > sound(-55., 0., false).0 && near > sound(-4., 0., true).0);
        assert_eq!(sound(155., 0., false).0, 0.);
        assert!(right > 0. && sound(-4., 180., false).1 < 0.);
        assert_eq!(sound(0., 0., false).1, 0.);
        assert_eq!(rotor_mix("mavic_3t", 0.).0, 0.);
    }

    #[test]
    fn decodes_real_abrams_cannon_ogg_with_kira() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("client")
            .join("src")
            .join("main")
            .join("resources")
            .join("assets")
            .join("sector0")
            .join("sounds")
            .join("abrams")
            .join("cannon_120mm_ext.ogg");
        let clip = StaticSoundData::from_file(&path).expect("decode cannon_120mm_ext.ogg");
        assert!(clip.duration().as_secs_f64() > 0.1);
    }

    #[test]
    fn decodes_real_ak12_shot_ogg_with_kira() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("client")
            .join("src")
            .join("main")
            .join("resources")
            .join("assets")
            .join("sector0")
            .join("sounds")
            .join("weapon")
            .join("ak12_shot_near_1.ogg");
        let clip = StaticSoundData::from_file(&path).expect("decode ak12_shot_near_1.ogg");
        assert!(clip.duration().as_secs_f64() > 0.1);
    }

    #[test]
    fn decodes_real_slice4_uav_and_artillery_oggs_with_kira() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("client")
            .join("src")
            .join("main")
            .join("resources")
            .join("assets")
            .join("sector0")
            .join("sounds");
        for rel in [
            "player/feedback/fall_earth.ogg",
            "player/feedback/fall_stone.ogg",
            "player/feedback/fall_wood.ogg",
            "player/feedback/fall_metal.ogg",
            "player/feedback/fall_water.ogg",
            "player/feedback/helmet_ring.ogg",
            "player/feedback/winded.ogg",
            rotor_clip("mavic_3t"),
            rotor_clip("fpv_quad_10"),
            rotor_clip("rq20_puma"),
            rotor_clip("lancet_3"),
            rotor_clip("shahed_136"),
            "uav/mavic_buzz_loop.ogg",
            "artillery/shell_whistle.ogg",
            "ew/jammer_hum_loop.ogg",
            "radio/ptt_click_in.ogg",
            "gear/backpack_zip_open_1.ogg",
        ] {
            let clip = StaticSoundData::from_file(root.join(rel))
                .unwrap_or_else(|e| panic!("decode {rel}: {e}"));
            assert!(clip.duration().as_secs_f64() > 0.02);
        }
    }

    #[test]
    fn crew_voice_paths_resolve_real_files_and_udp_radio_rx_decodes_adpcm() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("client")
            .join("src")
            .join("main")
            .join("resources")
            .join("assets")
            .join("sector0")
            .join("sounds");
        for (nat, kind) in [
            (NationId::Usa, CrewVoiceKind::Penetration),
            (NationId::Ru, CrewVoiceKind::Loaded),
            (NationId::De, CrewVoiceKind::TireBlown),
        ] {
            let rel = crew_voice_clip_path(nat, kind, 0);
            assert!(root.join(&rel).is_file(), "missing crew clip {rel}");
        }

        let mut enc_state = sector0_radio::adpcm::ImaAdpcmState::default();
        let src = [1200i16; sector0_radio::AUDIO_FRAME_SAMPLES];
        let (adpcm, pred, step) = sector0_radio::adpcm::encode_frame_640(&src, &mut enc_state);
        let pkt = sector0_radio::udp_wire::UdpAudioPacket {
            packet_kind: UdpPacketKind::ServerRadioRx,
            session_token: 42,
            stream_id: 1,
            seq: 7,
            freq_khz: 88_000,
            signal_q_u8: 230,
            detune_u8: 0,
            jammer_u8: 0,
            source_flags: 0,
            receiver_kind: sector0_radio::ReceiverKind::OwnHandheld,
            adpcm_step_index: step,
            adpcm_predictor: pred,
            receiver_id: 0,
            adpcm_payload: Some(adpcm),
        };
        let wire = sector0_radio::udp_wire::encode_udp(&pkt).expect("encode_udp");
        let mut seed = 12;
        assert!(decode_radio_rx_for_session(&wire, &mut seed, Some(41)).is_none());
        assert!(decode_radio_rx_for_session(&wire, &mut seed, Some(42)).is_some());
        let (pcm, gain) = decode_udp_radio_rx_frame(&wire).expect("decode rx");
        assert_eq!(pcm.len(), sector0_radio::AUDIO_FRAME_SAMPLES);
        assert!(gain > 0.8);
    }

    #[test]
    fn linear_gain_to_db_clamps_safely() {
        assert_eq!(linear_gain_to_db(0.0), -60.0);
        assert_eq!(linear_gain_to_db(f32::NAN), -60.0);
        assert!(linear_gain_to_db(1.0).abs() < 0.01);
        assert!(linear_gain_to_db(0.5) < -5.5 && linear_gain_to_db(0.5) > -6.5);
    }

    #[test]
    fn java_tank_audio_parity_rules_match_for_impacts_traverse_and_crew_priority() {
        let mut hud = crate::menu::HudOptions::default();
        hud.weapons_volume = 50;
        hud.world_volume = 100;
        let mix = AudioVolumeMix::from_hud(hud);
        for clip in [
            "abrams/mg_coax.ogg",
            "abrams/mg_crows.ogg",
            "abrams/reload_autoloader.ogg",
            "abrams/impact_pen.ogg",
            "artillery/impact_heavy.ogg",
            "mlrs/himars_launch.ogg",
            "uav/rato_launch.ogg",
            "ballistics/supersonic_crack.ogg",
        ] {
            assert!((mix.for_clip(clip) - mix.weapons).abs() < 1e-5, "{clip}");
        }
        // HIMARS 227mm rocket plays heavy artillery impact, Grad 122mm plays grad impact, 152mm ricochet plays ricochet.
        let himars = Some(TrackedProjMeta { caliber_mm: 227.0, is_rocket: true, blast_radius_m: 12.0 });
        assert_eq!(select_vehicle_impact_sound(ImpactKind::TerrainBlast, 227.0, 23.0, himars, false).0, "artillery/impact_heavy.ogg");
        let grad = Some(TrackedProjMeta { caliber_mm: 122.0, is_rocket: true, blast_radius_m: 6.5 });
        assert_eq!(select_vehicle_impact_sound(ImpactKind::Penetration, 122.0, 6.4, grad, false).0, "mlrs/impact_grad.ogg");
        assert_eq!(select_vehicle_impact_sound(ImpactKind::Ricochet, 152.0, 7.0, None, false).0, "abrams/impact_ricochet.ogg");

        // Crew voice priority preemption: FireAlert (prio 2) preempts Loaded (prio 0) inside 1.8s window.
        let mut w = VehicleAudioWatch::default();
        assert!(w.try_acquire_crew_voice_slot(CrewVoiceKind::Loaded, 10.0));
        assert!(!w.try_acquire_crew_voice_slot(CrewVoiceKind::RangeMeasured, 10.5));
        assert!(w.try_acquire_crew_voice_slot(CrewVoiceKind::FireAlert, 10.6));
        assert!(!w.try_acquire_crew_voice_slot(CrewVoiceKind::TrackBroken, 11.0));
        assert!(w.try_acquire_crew_voice_slot(CrewVoiceKind::TrackBroken, 12.5));

        // Traverse envelope engages >=0.11 rad/s and coasts smoothly down on stop instead of snapping to 0.
        let (mut sm, mut eng, mut vol, mut pitch) = (0.0, false, 0.0, 0.86);
        for _ in 0..10 {
            step_traverse_envelope(&mut sm, &mut eng, &mut vol, &mut pitch, 0.6, true, false, 0.05);
        }
        assert!(eng && vol > 0.20 && pitch > 0.92);
        step_traverse_envelope(&mut sm, &mut eng, &mut vol, &mut pitch, 0.0, true, false, 0.05);
        assert!(vol > 0.15, "traverse must coast down smoothly, got {vol}");
    }

    #[test]
    fn shotgun_shot_and_draw_clips_decode_with_prompt_onset() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("client")
            .join("src")
            .join("main")
            .join("resources")
            .join("assets")
            .join("sector0")
            .join("sounds");
        for rel in [
            "weapon/tarkov_art09/shotgun_shot_1p_1.ogg",
            "weapon/tarkov_art09/shotgun_shot_1p_2.ogg",
            "weapon/tarkov_art09/shotgun_shot_3p.ogg",
            "weapon/tarkov_art09/m3_sil_1p.ogg",
            "weapon/svds_draw.ogg",
            "weapon/tarkov_ak_shot_1p_1.ogg",
            "weapon/tarkov_ak_draw.ogg",
            "player/prone_drop.ogg",
            "uav/rato_launch.ogg",
            "uav/catapult_launch.ogg",
        ] {
            let clip = StaticSoundData::from_file(root.join(rel))
                .unwrap_or_else(|e| panic!("decode {rel}: {e}"));
            let peak = clip
                .frames
                .iter()
                .map(|f| f.left.abs().max(f.right.abs()))
                .fold(0.0_f32, f32::max);
            let thr = (peak * 0.10).max(0.02);
            let onset_idx = clip
                .frames
                .iter()
                .position(|f| f.left.abs().max(f.right.abs()) >= thr)
                .unwrap_or(clip.frames.len());
            let onset_ms = (onset_idx as f64 / f64::from(clip.sample_rate)) * 1000.0;
            eprintln!(
                "{rel}: sr={} dur={:.3}s peak={peak:.3} onset_ms={onset_ms:.1}",
                clip.sample_rate,
                clip.duration().as_secs_f64()
            );
            if rel.contains("shotgun_shot")
                || rel.contains("m3_sil_1p")
                || rel == "uav/rato_launch.ogg"
                || rel == "uav/catapult_launch.ogg"
            {
                assert!(
                    onset_ms < 20.0,
                    "{rel} must have crisp onset (<20 ms), got {onset_ms:.1} ms"
                );
            }
            assert!(peak > 0.05, "{rel} is nearly silent (peak={peak})");
        }

        // Local shot dedupe consumes a fresh local trigger pull once and expires stale entries.
        let mut dedupe = LocalShotAudioDedupe::default();
        assert!(!dedupe.consume_if_fresh(1.0));
        dedupe.record(1.0);
        assert!(dedupe.consume_if_fresh(1.08));
        assert!(!dedupe.consume_if_fresh(1.10));
        dedupe.record(2.0);
        assert!(!dedupe.consume_if_fresh(2.60));
        assert_eq!(weapon_kind_for_client("s0_taiga", true), 6);
        assert_eq!(
            infantry_shot_clip(6, false, true, 0),
            "weapon/tarkov_art09/shotgun_shot_1p_1.ogg"
        );
    }

    #[test]
    fn local_vocal_priority_and_gate_prevent_overlapping_groans() {
        for clip in [
            "med/voice/pain_sharp_hit_1.ogg",
            "med/voice/pain_fracture_4.ogg",
            "med/voice/vomit_retch_2.ogg",
        ] {
            assert_eq!(local_vocal_priority(clip), Some(3), "{clip}");
        }
        for clip in [
            "med/voice/cough_stomach_1.ogg",
            "med/voice/pain_bleed_weak_3.ogg",
            "med/voice/pain_burn_2.ogg",
            "med/voice/pain_stomach_nausea_4.ogg",
        ] {
            assert_eq!(local_vocal_priority(clip), Some(2), "{clip}");
        }
        for clip in [
            "med/voice/pain_groan_1.ogg",
            "med/voice/limp_step_grunt_2.ogg",
            "player/voice/exertion_breath_5.ogg",
            "player/voice/jump_effort_1.ogg",
        ] {
            assert_eq!(local_vocal_priority(clip), Some(1), "{clip}");
        }
        for non_vocal in [
            "weapon/ak12_shot_near_1.ogg",
            "ui/click.ogg",
            "player/prone_drop.ogg",
            "med/voice/heartbeat_loop.ogg",
            "med/voice/heavy_breath_loop.ogg",
            "abrams/cannon_120mm_ext.ogg",
        ] {
            assert_eq!(local_vocal_priority(non_vocal), None, "{non_vocal}");
        }

        // Active vocal blocks equal/lower priority and preempts only on strictly higher priority.
        assert_eq!(should_play_local_vocal(Some(1), 1, 10.0), VocalGateDecision::Skip);
        assert_eq!(should_play_local_vocal(Some(2), 1, 10.0), VocalGateDecision::Skip);
        assert_eq!(should_play_local_vocal(Some(2), 2, 10.0), VocalGateDecision::Skip);
        assert_eq!(should_play_local_vocal(Some(3), 2, 10.0), VocalGateDecision::Skip);
        assert_eq!(should_play_local_vocal(Some(3), 3, 10.0), VocalGateDecision::Skip);
        assert_eq!(
            should_play_local_vocal(Some(1), 2, 0.0),
            VocalGateDecision::PreemptAndPlay
        );
        assert_eq!(
            should_play_local_vocal(Some(1), 3, 0.0),
            VocalGateDecision::PreemptAndPlay
        );
        assert_eq!(
            should_play_local_vocal(Some(2), 3, 0.0),
            VocalGateDecision::PreemptAndPlay
        );

        // Idle low-priority vocals enforce the 0.65 s cooldown; medium/acute vocals play immediately.
        assert_eq!(should_play_local_vocal(None, 1, 0.0), VocalGateDecision::Skip);
        assert_eq!(should_play_local_vocal(None, 1, 0.64), VocalGateDecision::Skip);
        assert_eq!(should_play_local_vocal(None, 1, f32::NAN), VocalGateDecision::Skip);
        assert_eq!(should_play_local_vocal(None, 1, 0.65), VocalGateDecision::Play);
        assert_eq!(should_play_local_vocal(None, 1, f32::MAX), VocalGateDecision::Play);
        assert_eq!(should_play_local_vocal(None, 2, 0.0), VocalGateDecision::Play);
        assert_eq!(should_play_local_vocal(None, 3, 0.0), VocalGateDecision::Play);
    }

    fn test_sounds_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("client")
            .join("src")
            .join("main")
            .join("resources")
            .join("assets")
            .join("sector0")
            .join("sounds")
    }

    fn test_npc_entry(
        npc_id: u32,
        pos: [f64; 3],
        weapon_visual_id: u8,
        ai_flags: u8,
        ai_ext_flags: u8,
        anim_progress: f32,
    ) -> RagdollNpcEntry {
        RagdollNpcEntry {
            fall: None,
            npc_id,
            pos,
            vel: [0.0; 3],
            yaw_rad: 0.0,
            posture: NpcPosture::Standing,
            lean_dir_rad: 0.0,
            anim_progress,
            destroyed_zones_mask: 0,
            impulse: [0.0; 3],
            event_seq: 1,
            helmet_visual_id: 0,
            vest_visual_id: 0,
            weapon_visual_id,
            ai_flags,
            ai_ext_flags,
            skin_visual_id: NPC_SKIN_VISUAL_RU_RATNIK,
            mutilation_mask: 0,
        }
    }

    #[test]
    fn remote_and_npc_grenade_pin_and_spoon_route_to_spatial_while_local_stays_2d() {
        use sector0_protocol::messages::GrenadeEventMsg;

        let mut app = App::new();
        app.add_message::<Sector0ServerEvent>()
            .add_message::<PlaySoundRequest>()
            .add_message::<SpatialSound>()
            .init_resource::<Time>()
            .init_resource::<Sector0ClientWorldState>()
            .add_systems(Update, trigger_server_sounds);
        app.world_mut().spawn((
            JoinedGame {
                player_id: 7,
                dimensions: vec![],
            },
            Player,
            PhysicsTransform::default(),
        ));

        let send_grenade = |app: &mut App, thrower: u32, kind: u8, pos: [f64; 3]| {
            app.world_mut().write_message(Sector0ServerEvent {
                message: ServerMessage::GrenadeEvent(GrenadeEventMsg {
                    grenade_entity_id: 100,
                    thrower_entity_id: thrower,
                    grenade_id: "f1_frag".to_owned(),
                    event_kind: kind,
                    pos,
                    vel: [0.0; 3],
                    normal: [0.0, 1.0, 0.0],
                    remaining_fuze_s: 3.5,
                }),
            });
        };

        // Local player pin pull & spoon pop stay dry 2D.
        send_grenade(&mut app, 7, 0, [0.0, 1.5, 0.0]);
        send_grenade(&mut app, 7, 1, [0.0, 1.5, 0.0]);
        app.update();
        let dry: Vec<_> = app
            .world_mut()
            .resource_mut::<Messages<PlaySoundRequest>>()
            .drain()
            .map(|r| r.relative_path)
            .collect();
        let spatial_hits: Vec<_> = app
            .world_mut()
            .resource_mut::<Messages<SpatialSound>>()
            .drain()
            .collect();
        assert_eq!(dry, ["grenade/pin_pull.ogg", "grenade/spoon_pop.ogg"]);
        assert!(spatial_hits.is_empty());

        // Remote player and NPC (bit 31 set) route to 3D SpatialSound at g.pos; >18 m is culled.
        send_grenade(&mut app, 9, 0, [8.0, 1.0, 0.0]);
        send_grenade(&mut app, 0x8000_0001, 0, [6.0, 1.0, 2.0]);
        send_grenade(&mut app, 0x8000_0001, 1, [6.0, 1.0, 2.0]);
        send_grenade(&mut app, 0x8000_0002, 0, [30.0, 1.0, 0.0]);
        app.update();
        let dry_remote: Vec<_> = app
            .world_mut()
            .resource_mut::<Messages<PlaySoundRequest>>()
            .drain()
            .collect();
        let spatial_remote: Vec<_> = app
            .world_mut()
            .resource_mut::<Messages<SpatialSound>>()
            .drain()
            .map(|s| (s.clip.into_owned(), s.pos.to_array()))
            .collect();
        assert!(dry_remote.is_empty());
        assert_eq!(
            spatial_remote,
            [
                ("grenade/pin_pull.ogg".to_owned(), [8.0, 1.0, 0.0]),
                ("grenade/pin_pull.ogg".to_owned(), [6.0, 1.0, 2.0]),
                ("grenade/spoon_pop.ogg".to_owned(), [6.0, 1.0, 2.0]),
            ]
        );
        assert_eq!(spatial_max_range_m("grenade/pin_pull.ogg"), 18.0);
        assert_eq!(spatial_max_range_m("grenade/spoon_pop.ogg"), 18.0);
    }

    #[test]
    fn combat_voice_barks_never_use_crew_fallbacks_and_support_dynamic_stalker_packs() {
        use sector0_protocol::messages::PlayerVocalEventMsg;
        use std::collections::HashSet;

        assert_eq!(npc_voice_bank(None), "ru");
        assert_eq!(npc_voice_bank(Some(0)), "ru");
        assert_eq!(npc_voice_bank(Some(NPC_SKIN_VISUAL_RU_RATNIK)), "ru");
        assert_eq!(npc_voice_bank(Some(NPC_SKIN_VISUAL_NATO_PMC)), "usa");
        assert_eq!(npc_voice_bank(Some(NPC_SKIN_VISUAL_BANDIT)), "scav");

        // 1. ZERO `crew/` paths across ALL vocal_kind = 0..=20 and all 3 banks.
        let root = test_sounds_root();
        let mut unique_clips = HashSet::new();
        for vocal_kind in 0..=VOCAL_COMBAT_DEATH {
            for bank in ["ru", "usa", "scav"] {
                for seed in 0..8 {
                    if let Some(clip) = fallback_combat_voice_clip(bank, vocal_kind, seed) {
                        assert!(
                            !clip.contains("crew/"),
                            "infantry fallback must NEVER reference crew/: kind={vocal_kind} bank={bank} clip={clip}"
                        );
                        assert!(clip.ends_with(".ogg"), "invalid clip {clip}");
                        assert!(
                            resolve_sound_path(&root, clip).is_file(),
                            "missing fallback clip on disk: {clip}"
                        );
                        unique_clips.insert(clip);
                    }
                }
            }
        }
        // Speech barks stay cleanly silent (`None`) when no STALKER pack is installed.
        for speech_kind in [
            VOCAL_COMBAT_CONTACT,
            VOCAL_COMBAT_FLANKING,
            VOCAL_COMBAT_SUPPRESSING,
            VOCAL_COMBAT_HEARD_SQUAD,
            VOCAL_COMBAT_HEARD_SOLO,
            VOCAL_COMBAT_GRENADE_INCOMING,
            VOCAL_COMBAT_SEARCHING,
        ] {
            for bank in ["ru", "usa", "scav"] {
                assert!(
                    fallback_combat_voice_clip(bank, speech_kind, 0).is_none(),
                    "speech tag {speech_kind} ({bank}) should return None without voice pack"
                );
            }
        }
        for rel in unique_clips {
            let clip = StaticSoundData::from_file(resolve_sound_path(&root, rel))
                .unwrap_or_else(|e| panic!("decode combat fallback {rel}: {e}"));
            assert!(clip.duration().as_secs_f64() > 0.01, "{rel}");
        }

        // 2. Dynamic lazy `read_dir` scan discovers BOTH `<tag>_01.ogg` and `<tag>/02.ogg`
        // across ALL 14 combat vocal tags (7..=20) with zero prefix collision on grenade_incoming.
        let tmp_root = std::env::temp_dir()
            .join(format!("sector0_npc_voice_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_root);
        let ru_dir = tmp_root.join("npc").join("voice").join("ru");
        std::fs::create_dir_all(&ru_dir).expect("create temp npc voice dir");

        let all_14_tags: [(u8, &str); 14] = [
            (VOCAL_COMBAT_CONTACT, "contact"),
            (VOCAL_COMBAT_RELOADING, "reloading"),
            (VOCAL_COMBAT_GRENADE_OUT, "grenade"),
            (VOCAL_COMBAT_SMOKE_OUT, "smoke"),
            (VOCAL_COMBAT_FLANKING, "flanking"),
            (VOCAL_COMBAT_SUPPRESSING, "suppressing"),
            (VOCAL_COMBAT_MAN_DOWN, "man_down"),
            (VOCAL_COMBAT_HEALING, "healing"),
            (VOCAL_COMBAT_HEARD_SQUAD, "heard_squad"),
            (VOCAL_COMBAT_HEARD_SOLO, "heard_solo"),
            (VOCAL_COMBAT_GRENADE_INCOMING, "grenade_incoming"),
            (VOCAL_COMBAT_SEARCHING, "searching"),
            (VOCAL_COMBAT_HURT, "hurt"),
            (VOCAL_COMBAT_DEATH, "death"),
        ];
        for &(kind, tag) in &all_14_tags {
            assert!(is_combat_vocal(kind), "kind={kind} must be combat vocal");
            std::fs::write(ru_dir.join(format!("{tag}_01.ogg")), b"OggS")
                .expect("write flat voice file");
            let sub = ru_dir.join(tag);
            std::fs::create_dir_all(&sub).expect("create tag subdir");
            std::fs::write(sub.join("02.ogg"), b"OggS").expect("write subdir voice file");
        }
        let mut router = VocalRouterState::default();
        for &(kind, tag) in &all_14_tags {
            let v0 = router
                .resolve_combat_clip(Some(&tmp_root), "ru", kind, 0)
                .unwrap_or_else(|| panic!("missing dedicated clip for {tag} (seed 0)"));
            let v1 = router
                .resolve_combat_clip(Some(&tmp_root), "ru", kind, 1)
                .unwrap_or_else(|| panic!("missing dedicated clip for {tag} (seed 1)"));
            assert!(v0.is_dedicated && v1.is_dedicated, "{tag}");
            let expected_sub = format!("npc/voice/ru/{tag}/02.ogg");
            let expected_flat = format!("npc/voice/ru/{tag}_01.ogg");
            let pair: HashSet<&str> = [v0.clip.as_ref(), v1.clip.as_ref()].into_iter().collect();
            assert!(
                pair.contains(expected_sub.as_str()) && pair.contains(expected_flat.as_str()),
                "tag={tag}: expected both flat ({expected_flat}) and subdir ({expected_sub}), got {pair:?}"
            );
        }
        // `grenade` must only have 2 variants (not polluted by `grenade_incoming_01.ogg`).
        assert_eq!(
            router
                .dedicated_cache
                .get(&("ru", VOCAL_COMBAT_GRENADE_OUT))
                .map(Vec::len),
            Some(2)
        );
        // Unpopulated bank speech tag returns None cleanly (no crew fallback!).
        assert!(
            router
                .resolve_combat_clip(Some(&tmp_root), "usa", VOCAL_COMBAT_FLANKING, 0)
                .is_none()
        );

        // 3. Live trigger_server_sounds routing: faction lookup, dedicated STALKER pack, 1.5 s cooldown, >38 m cull.
        let mut app = App::new();
        app.add_message::<Sector0ServerEvent>()
            .add_message::<PlaySoundRequest>()
            .add_message::<SpatialSound>()
            .init_resource::<Time>()
            .init_resource::<Sector0ClientWorldState>()
            .insert_resource(AudioSoundsRoot(tmp_root.clone()))
            .add_systems(Update, trigger_server_sounds);
        app.world_mut().spawn((
            JoinedGame {
                player_id: 7,
                dimensions: vec![],
            },
            Player,
            PhysicsTransform::default(),
        ));
        let mut ru_npc = test_npc_entry(5, [10.0, 0.0, 0.0], 2, 0, 0, 0.0);
        ru_npc.skin_visual_id = NPC_SKIN_VISUAL_RU_RATNIK;
        app.world_mut()
            .resource_mut::<Sector0ClientWorldState>()
            .ragdoll_npcs
            .insert(5, ru_npc);

        let mut fire_bark = |dt_ms: u64, entity_id: u32, vocal_kind: u8, pos: [f64; 3]| {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(dt_ms));
            app.world_mut().write_message(Sector0ServerEvent {
                message: ServerMessage::PlayerVocalEvent(PlayerVocalEventMsg {
                    entity_id,
                    vocal_kind,
                    intensity_q: 220,
                    pos,
                }),
            });
            app.update();
            app.world_mut()
                .resource_mut::<Messages<SpatialSound>>()
                .drain()
                .map(|s| s.clip.into_owned())
                .collect::<Vec<_>>()
        };

        let first = fire_bark(0, 0x8000_0005, VOCAL_COMBAT_CONTACT, [10.0, 1.0, 0.0]);
        assert_eq!(first.len(), 1);
        assert!(first[0].starts_with("npc/voice/ru/contact"), "got {first:?}");
        // Same NPC inside 1.5 s cooldown is suppressed.
        assert!(fire_bark(500, 0x8000_0005, VOCAL_COMBAT_CONTACT, [10.0, 1.0, 0.0]).is_empty());
        // Death vocal (20) bypasses bark cooldown and exercises counter slot > 15 cleanly.
        let death = fire_bark(100, 0x8000_0005, VOCAL_COMBAT_DEATH, [10.0, 1.0, 0.0]);
        assert_eq!(death.len(), 1);
        assert!(death[0].starts_with("npc/voice/ru/death"), "got {death:?}");
        // Distant NPC (> 38 m) is culled.
        assert!(fire_bark(0, 0x8000_0009, VOCAL_COMBAT_CONTACT, [50.0, 1.0, 0.0]).is_empty());
        // After 1.5 s total elapsed, NPC 5 can bark again with the next variant.
        let second = fire_bark(1500, 0x8000_0005, VOCAL_COMBAT_CONTACT, [10.0, 1.0, 0.0]);
        assert_eq!(second.len(), 1);
        assert!(second[0].starts_with("npc/voice/ru/contact"), "got {second:?}");
        assert_ne!(second[0], first[0]);

        let _ = std::fs::remove_dir_all(&tmp_root);
    }

    #[test]
    fn pcm_clip_cache_evicts_lru_down_to_75_percent_instead_of_clearing_to_zero() {
        let mk_clip = |len: usize| StaticSoundData {
            sample_rate: 44_100,
            frames: Arc::from(vec![kira::Frame::ZERO; len]),
            settings: Default::default(),
            slice: None,
        };
        let mut cache = PcmClipCache::new(1_000);
        for i in 0..10 {
            cache.insert(format!("clip_{i}.ogg"), mk_clip(100));
        }
        assert_eq!(cache.len(), 10);
        assert_eq!(cache.total_frames(), 1_000);

        // Touch clip_0 and clip_1 so they become the hottest (most recently used) entries.
        assert!(cache.get("clip_0.ogg").is_some());
        assert!(cache.get("clip_1.ogg").is_some());

        // Inserting a new 100-frame clip pushes past 1000 -> LRU evicts down to <= 750 frames (75%).
        cache.insert("clip_new.ogg".to_owned(), mk_clip(100));
        assert!(
            cache.total_frames() <= 750,
            "cache must evict to <= 75% budget (750), got {}",
            cache.total_frames()
        );
        assert!(cache.len() >= 6, "cache must NOT wipe to 0, got {}", cache.len());
        // Touched clips & newest clip remain resident; oldest untouched clips were evicted first.
        assert!(cache.contains_key("clip_0.ogg"));
        assert!(cache.contains_key("clip_1.ogg"));
        assert!(cache.contains_key("clip_new.ogg"));
        assert!(!cache.contains_key("clip_2.ogg"));
        assert!(!cache.contains_key("clip_3.ogg"));
    }

    #[test]
    fn world_events_route_3d_spatial_and_med_hold_dive_fpe_ew_clips_exist_on_disk() {
        use sector0_protocol::messages::{
            BodyZone, EwJammerEntry, EwJammerRadioSyncMsg, MedicalHoldSyncMsg,
            UavDropProjectileMsg, UavSpawnMsg, UavStateBatchMsg, UavStateEntry, VehicleStateMsg,
        };

        let root = test_sounds_root();
        // Verify every newly wired .ogg path exists on disk.
        let med_items = [
            "aseptic_bandage",
            "tourniquet_cat",
            "alu_splint",
            "ifak_medkit",
            "cms_kit",
            "field_plaster",
            "analgin_blister",
            "charcoal_blister",
            "adrenaline_syringe",
            "morphine_syringe",
            "tushonka_can",
            "energy_drink",
            "mre_ration",
            "canteen_water",
        ];
        for item in med_items {
            let cues = medical_hold_phase_cues(item);
            assert!(!cues.is_empty(), "empty medical_hold_phase_cues for {item}");
            for &(_, clip, _) in cues {
                assert!(
                    resolve_sound_path(&root, clip).is_file(),
                    "missing med/fx clip {clip} for {item}"
                );
            }
        }
        for rel in [
            "uav/shahed_dive_scream.ogg",
            "uav/lancet_dive_whine.ogg",
            "uav/rato_launch.ogg",
            "uav/catapult_launch.ogg",
            "uav/drop_servo_click.ogg",
            "ew/signal_lost_beep.ogg",
            "ew/destroyed_sparks.ogg",
            "artillery/smoke_burst.ogg",
            "weapon/barrel_hot_sizzle.ogg",
        ] {
            assert!(resolve_sound_path(&root, rel).is_file(), "missing wired clip {rel}");
        }

        // Verify UAV EW link-loss beep fires on loss edge, throttles, and fires on jammed feed drop.
        let mut ew_beep = UavEwBeepWatch::default();
        assert!(!ew_beep.step(true, false, 0.2, 1.0));
        assert!(ew_beep.step(true, true, 0.9, 1.2));
        assert!(!ew_beep.step(true, true, 0.9, 2.0));
        assert!(ew_beep.step(true, true, 0.9, 4.0));
        assert!(!ew_beep.step(true, false, 0.65, 5.0));
        assert!(ew_beep.step(false, false, 0.0, 5.5));

        // Verify UavSpawn (Shahed RATO -> BallisticSound ~350 m, Lancet catapult -> 3D SpatialSound),
        // UavDropProjectile, EwJammer destroyed, UavStateBatch dive, and MedicalHoldSync + FPE cues.
        let mut app = App::new();
        app.add_message::<Sector0ServerEvent>()
            .add_message::<PlaySoundRequest>()
            .add_message::<SpatialSound>()
            .add_message::<ballistics::BallisticSound>()
            .add_message::<InterfaceCue>()
            .add_message::<ConnectionEnded>()
            .init_resource::<Time>()
            .init_resource::<Sector0ClientWorldState>()
            .init_resource::<VehicleAudioWatch>()
            .init_resource::<MedAudioWatch>()
            .add_systems(Update, trigger_server_sounds);
        app.world_mut().spawn((
            JoinedGame {
                player_id: 7,
                dimensions: vec![],
            },
            Player,
            PhysicsTransform::default(),
        ));

        let shahed_spawn = UavSpawnMsg {
            uav_id: 55,
            owner_launcher_id: 1,
            owner_entity_id: 9,
            team_id: 1,
            spec_id: "shahed_136".to_owned(),
            payload_id: String::new(),
            flags: 0,
            pos: [40.0, 12.0, 0.0],
            vel: [0.0; 3],
            yaw_rad: 0.0,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            terminal_mode: 0,
            orbit_radius_m: 100.0,
            waypoints: Vec::new(),
            target_pos: [0.0; 3],
        };
        app.world_mut()
            .resource_mut::<Sector0ClientWorldState>()
            .uavs
            .insert(55, crate::protocol_bridge::ClientUavRecord::from(&shahed_spawn));
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::UavSpawn(shahed_spawn),
        });
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::UavSpawn(UavSpawnMsg {
                uav_id: 56,
                owner_launcher_id: 2,
                owner_entity_id: 9,
                team_id: 1,
                spec_id: "lancet_3".to_owned(),
                payload_id: String::new(),
                flags: 0,
                pos: [25.0, 12.0, 0.0],
                vel: [0.0; 3],
                yaw_rad: 0.0,
                pitch_rad: 0.0,
                roll_rad: 0.0,
                terminal_mode: 0,
                orbit_radius_m: 100.0,
                waypoints: Vec::new(),
                target_pos: [0.0; 3],
            }),
        });
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::UavDropProjectile(UavDropProjectileMsg {
                drop_id: 1,
                source_uav_id: 55,
                ordnance_id: "vog25".to_owned(),
                event_kind: 0,
                pos: [12.0, 20.0, 3.0],
                vel: [0.0; 3],
                remaining_fuze_s: 3.0,
            }),
        });
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::EwJammerRadioSync(EwJammerRadioSyncMsg {
                jammers: vec![EwJammerEntry {
                    jammer_id: 3,
                    owner_entity_id: 9,
                    team_id: 1,
                    placement_mode: 1,
                    active: false,
                    jam_mode: 1,
                    center_freq_khz: 88_000,
                    half_bw_khz: 500,
                    pos: [15.0, 4.0, -5.0],
                    yaw_rad: 0.0,
                    attach_vehicle_id: 0,
                    attach_bone: String::new(),
                    attach_local_pos: [0.0; 3],
                    attach_local_normal: [0.0; 3],
                    radius_m: 30.0,
                    battery_ratio: 0.0,
                    hp_ratio: 0.0,
                    just_destroyed: true,
                }],
            }),
        });
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::UavStateBatch(UavStateBatchMsg {
                server_tick: 10,
                entries: vec![UavStateEntry {
                    uav_id: 55,
                    pos: [35.0, 30.0, 0.0],
                    vel: [0.0, -30.0, 0.0],
                    yaw_rad: 0.0,
                    pitch_rad: -0.7,
                    roll_rad: 0.0,
                    elevon_left_rad: 0.0,
                    elevon_right_rad: 0.0,
                    gimbal_yaw_rad: 0.0,
                    gimbal_pitch_rad: 0.0,
                    prop_rpm: 6000.0,
                    flight_phase: UavFlightPhase::TerminalDive,
                    flags: 0,
                    remaining_fuel_s: 60.0,
                    active_waypoint_idx: 0,
                }],
            }),
        });
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::MedicalHoldSync(MedicalHoldSyncMsg {
                entity_id: 7,
                session_id: 1,
                request_id: 1,
                status: 0,
                target_kind: 0,
                target_id: 7,
                zone: BodyZone::Thorax,
                elapsed_ticks: 10,
                duration_ticks: 20,
                steps: 2,
                item_id: "cms_kit".to_owned(),
            }),
        });
        // Prime vehicle FPE count at 2, then decrement to 1.
        let mk_veh = |fpe_charges: u8| VehicleStateMsg {
            vehicle_id: 10,
            tick: 1,
            pos: [14.0, 4.0, 0.0],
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
            left_wheel_offsets: Vec::new(),
            right_wheel_offsets: Vec::new(),
            left_track_distance: 0.0,
            right_track_distance: 0.0,
            left_slip: 0.0,
            right_slip: 0.0,
            barrel_heat: Vec::new(),
            lrf_distance_m: None,
            reload_progress: 1.0,
            crew_swap_timer_s: None,
            flags: 0,
            selected_ammo_slot: 0,
            bustle_ammo_count: 10,
            hull_ammo_count: 10,
            smoke_charges: 2,
            fpe_charges,
            crew_alive_mask: 0x0F,
            module_health: Vec::new(),
            loaded_ammo_slot: 0,
            per_slot_ammo: Vec::new(),
            mg_mag_ammo: Vec::new(),
            mg_reserve_ammo: Vec::new(),
            mg_reload_progress: Vec::new(),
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
        };
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::VehicleState(mk_veh(2)),
        });
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::VehicleState(mk_veh(1)),
        });
        app.update();

        let dry: Vec<_> = app
            .world_mut()
            .resource_mut::<Messages<PlaySoundRequest>>()
            .drain()
            .map(|r| r.relative_path)
            .collect();
        let spatial_clips: Vec<_> = app
            .world_mut()
            .resource_mut::<Messages<SpatialSound>>()
            .drain()
            .map(|s| s.clip.into_owned())
            .collect();
        let ballistic_events: Vec<_> = app
            .world_mut()
            .resource_mut::<Messages<ballistics::BallisticSound>>()
            .drain()
            .collect();
        let ui_cues: Vec<_> = app
            .world_mut()
            .resource_mut::<Messages<InterfaceCue>>()
            .drain()
            .map(|c| c.clip)
            .collect();

        assert!(dry.is_empty(), "world events must NOT emit 2D PlaySoundRequest: {dry:?}");
        assert!(
            ballistic_events
                .iter()
                .any(|b| b.clip == "uav/rato_launch.ogg" && (b.max_range_m - 350.0).abs() < 1e-3),
            "shahed RATO launch must route through BallisticSound (~350 m): {ballistic_events:?}"
        );
        assert!(
            spatial_clips.contains(&"uav/catapult_launch.ogg".to_owned()),
            "{spatial_clips:?}"
        );
        assert!(spatial_clips.contains(&"uav/drop_servo_click.ogg".to_owned()), "{spatial_clips:?}");
        assert!(spatial_clips.contains(&"ew/destroyed_sparks.ogg".to_owned()), "{spatial_clips:?}");
        assert!(
            spatial_clips.contains(&"uav/shahed_dive_scream.ogg".to_owned()),
            "{spatial_clips:?}"
        );
        assert!(
            spatial_clips.contains(&"weapon/barrel_hot_sizzle.ogg".to_owned()),
            "{spatial_clips:?}"
        );
        assert_eq!(ui_cues, ["med/fx/cms_forceps_pull.ogg"]);
    }

    #[test]
    fn watch_local_vehicle_audio_does_not_spam_hatch_clank_on_disconnect_or_missing_vehicle() {
        let mut app = App::new();
        app.add_message::<InterfaceCue>()
            .add_message::<ConnectionEnded>()
            .init_resource::<Time>()
            .init_resource::<Time<Fixed>>()
            .init_resource::<Sector0ClientWorldState>()
            .init_resource::<VehicleAudioWatch>()
            .init_resource::<AudioMetrics>()
            .insert_resource(VehicleControlState {
                seated_vehicle_id: Some(42),
                ..Default::default()
            })
            .insert_resource(KiraAudioState(Mutex::new(KiraAudioInner {
                manager: None,
                room: None,
                spatial_buses: SpatialLpfBuses::default(),
                radio_pcm: None,
                sounds_root: test_sounds_root(),
                cache: PcmClipCache::new(MAX_CACHED_PCM_FRAMES),
                vehicle_loops: HashMap::new(),
                tactical_loops: TacticalLoopHandles::default(),
                weather: weather::WeatherAudio::default(),
                ballistics: ballistics::BallisticAudio::default(),
                volumes: AudioVolumeMix::default(),
                master_gain_atomic: Arc::new(std::sync::atomic::AtomicU32::new(1.0_f32.to_bits())),
                concussion_01_atomic: Arc::new(std::sync::atomic::AtomicU32::new(
                    0.0_f32.to_bits(),
                )),
                adrenaline_muffle_atomic: Arc::new(std::sync::atomic::AtomicU32::new(
                    0.0_f32.to_bits(),
                )),
                active_crew_voice: None,
                active_local_vocal: None,
                active_local_reload: None,
                last_local_vocal_finished_at: None,
                foley_pitch_seq: 0,
            })))
            .add_systems(Update, watch_local_vehicle_audio);

        // 1. Disconnected (no JoinedGame): zero hatch_clank cues over multiple frames.
        for _ in 0..5 {
            app.update();
        }
        assert!(
            app.world_mut()
                .resource_mut::<Messages<InterfaceCue>>()
                .drain()
                .next()
                .is_none(),
            "disconnected menu must emit ZERO hatch_clank cues"
        );

        // 2. Connected, seated_vehicle_id=Some(42), but vehicle 42 not in world_state.vehicles yet:
        // must NOT spam hatch_clank every frame!
        app.world_mut().spawn(JoinedGame {
            player_id: 7,
            dimensions: vec![],
        });
        for _ in 0..5 {
            app.update();
        }
        assert!(
            app.world_mut()
                .resource_mut::<Messages<InterfaceCue>>()
                .drain()
                .next()
                .is_none(),
            "missing vehicle record must NOT oscillate last_vehicle_id and spam hatch_clank"
        );

        // 3. ConnectionEnded resets watch cleanly without emitting hatch_clank.
        app.world_mut()
            .resource_mut::<VehicleAudioWatch>()
            .last_vehicle_id = Some(42);
        app.world_mut().write_message(ConnectionEnded {
            reason: mcrs_minecraft_network::client::ConnectionEnd::Left,
        });
        app.update();
        assert_eq!(app.world().resource::<VehicleAudioWatch>().last_vehicle_id, None);
        assert!(
            app.world_mut()
                .resource_mut::<Messages<InterfaceCue>>()
                .drain()
                .next()
                .is_none()
        );
    }

    #[test]
    fn npc_reload_med_and_throw_foley_trigger_once_per_phase_and_clean_up_stale_npcs() {
        use sector0_protocol::messages::NPC_WEAPON_VISUAL_AK12;

        // Verify every hardcoded reload, medical, and throw foley path exists on disk.
        let root = test_sounds_root();
        for wid in 0..=6 {
            for phase in 0..=2 {
                for seed in 0..=1 {
                    let rel = npc_reload_clip(wid, phase, seed);
                    assert!(
                        resolve_sound_path(&root, rel).is_file(),
                        "missing reload foley clip {rel}"
                    );
                }
            }
        }
        for rel in [
            "grenade/pin_pull.ogg",
            "grenade/spoon_pop.ogg",
            "grenade/bounce.ogg",
            "med/fx/bandage_tear.ogg",
            "med/fx/bandage_wrap_step.ogg",
            "med/fx/tourniquet_ratchet.ogg",
            "med/fx/tourniquet_lock.ogg",
            "med/fx/blister_pop.ogg",
            "player/vault_whoosh_1.ogg",
            "player/vault_whoosh_2.ogg",
            "player/vault_whoosh_3.ogg",
        ] {
            assert!(
                resolve_sound_path(&root, rel).is_file(),
                "missing NPC/grenade foley clip {rel}"
            );
        }

        let mut tracker = HashMap::new();
        let mut npcs = HashMap::new();
        let ear = Some(glam::DVec3::new(0.0, 1.62, 0.0));

        let step = |tracker: &mut HashMap<u32, NpcActionAudioState>,
                    npcs: &HashMap<u32, RagdollNpcEntry>| {
            let mut out = Vec::new();
            step_npc_action_foley(tracker, npcs, ear, |s| out.push(s.clip.into_owned()));
            out
        };

        // 1. Reload phase crossings fire exactly once per phase (0.10, 0.55, 0.85).
        npcs.insert(
            1,
            test_npc_entry(1, [8.0, 0.0, 0.0], NPC_WEAPON_VISUAL_AK12, 0, 0, 0.0),
        );
        assert!(step(&mut tracker, &npcs).is_empty());

        let reload_steps: &[(f32, Option<&str>)] = &[
            (0.05, None),
            (0.12, Some("weapon/tarkov_mag_out_")),
            (0.12, None),
            (0.40, None),
            (0.58, Some("weapon/tarkov_mag_in_")),
            (0.62, None),
            (0.88, Some("weapon/tarkov_ak_bolt_rack_")),
            (0.96, None),
        ];
        for &(prog, expected_prefix) in reload_steps {
            npcs.insert(
                1,
                test_npc_entry(
                    1,
                    [8.0, 0.0, 0.0],
                    NPC_WEAPON_VISUAL_AK12,
                    NPC_AI_FLAG_RELOADING,
                    0,
                    prog,
                ),
            );
            let emitted = step(&mut tracker, &npcs);
            match expected_prefix {
                Some(prefix) => {
                    assert_eq!(emitted.len(), 1, "prog={prog}");
                    assert!(emitted[0].starts_with(prefix), "got {}", emitted[0]);
                }
                None => assert!(emitted.is_empty(), "unexpected at prog={prog}: {emitted:?}"),
            }
        }

        // 2. Medical foley: Bandage (0), Tourniquet (1), Painkiller (2).
        let med_ext = |kind: u8| NPC_AI_EXT_HEALING | (kind << NPC_AI_EXT_MED_SHIFT);
        for (kind, progress_seq, expected) in [
            (
                NPC_AI_EXT_MED_BANDAGE,
                &[0.04, 0.10, 0.10, 0.52, 0.52][..],
                &["med/fx/bandage_tear.ogg", "med/fx/bandage_wrap_step.ogg"][..],
            ),
            (
                NPC_AI_EXT_MED_TOURNIQUET,
                &[0.05, 0.25, 0.25, 0.80, 0.80][..],
                &["med/fx/tourniquet_ratchet.ogg", "med/fx/tourniquet_lock.ogg"][..],
            ),
            (
                NPC_AI_EXT_MED_PAINKILLER,
                &[0.05, 0.20, 0.20, 0.80][..],
                &["med/fx/blister_pop.ogg"][..],
            ),
        ] {
            let mut heard = Vec::new();
            for &prog in progress_seq {
                npcs.insert(
                    1,
                    test_npc_entry(1, [8.0, 0.0, 0.0], NPC_WEAPON_VISUAL_AK12, 0, med_ext(kind), prog),
                );
                heard.extend(step(&mut tracker, &npcs));
            }
            assert_eq!(heard, expected, "med_kind={kind}");
        }

        // 3. Grenade throw whoosh fires once on release (>= 0.55) and on fast falling-edge release.
        let mut throw_clips = Vec::new();
        for &(ext, prog) in &[
            (NPC_AI_EXT_THROWING_GRENADE, 0.20),
            (NPC_AI_EXT_THROWING_GRENADE, 0.60),
            (NPC_AI_EXT_THROWING_GRENADE, 0.90),
            (0, 0.0),
            (NPC_AI_EXT_THROWING_GRENADE, 0.25),
            (0, 0.0),
        ] {
            npcs.insert(
                1,
                test_npc_entry(1, [8.0, 0.0, 0.0], NPC_WEAPON_VISUAL_AK12, 0, ext, prog),
            );
            throw_clips.extend(step(&mut tracker, &npcs));
        }
        assert_eq!(throw_clips.len(), 2);
        assert!(throw_clips.iter().all(|c| c.starts_with("player/vault_whoosh_")));

        // 4. Downed/dead NPCs and distant NPCs (> 38 m) emit zero foley.
        let mut downed = test_npc_entry(
            2,
            [5.0, 0.0, 0.0],
            NPC_WEAPON_VISUAL_M4A1,
            NPC_AI_FLAG_RELOADING | NPC_AI_FLAG_DOWNED,
            0,
            0.15,
        );
        downed.posture = NpcPosture::KnockedDown;
        npcs.insert(2, downed);
        npcs.insert(
            3,
            test_npc_entry(
                3,
                [45.0, 0.0, 0.0],
                NPC_WEAPON_VISUAL_M4A1,
                NPC_AI_FLAG_RELOADING,
                0,
                0.15,
            ),
        );
        assert!(step(&mut tracker, &npcs).is_empty());

        // 5. Despawn/disconnect cleans up stale tracker entries.
        assert_eq!(tracker.len(), 3);
        npcs.remove(&1);
        assert!(step(&mut tracker, &npcs).is_empty());
        assert!(!tracker.contains_key(&1));
        assert_eq!(tracker.len(), 2);
        npcs.clear();
        assert!(step(&mut tracker, &npcs).is_empty());
        assert!(tracker.is_empty());
    }

    #[test]
    fn weapon_kind_for_client_maps_all_s0_and_legacy_weapons_by_caliber() {
        let root = test_sounds_root();
        let cases: &[(&str, bool, u8)] = &[
            ("ak12_2023", false, 0),
            ("s0_slate", false, 0),
            ("s0_ember", false, 0),
            ("m4a1_block2", false, 1),
            ("s0_cinder", false, 1),
            ("s0_dune", false, 1),
            ("awm_338", false, 2),
            ("svds", false, 3),
            ("s0_ochre", false, 3),
            ("glock17", false, 4),
            ("deagle_50", false, 5),
            ("s0_nocturne", false, 6),
            ("s0_nocturne", true, 6),
            ("s0_taiga", false, 6),
            ("s0_taiga", true, 6),
            ("s0_rift", false, 6),
            ("s0_rift", true, 6),
            ("s0_storm", false, 6),
            ("s0_storm", true, 6),
        ];
        for &(id, is_shotgun, expected) in cases {
            let kind = weapon_kind_for_client(id, is_shotgun);
            assert_eq!(kind, expected, "weapon_id={id} is_shotgun={is_shotgun}");
            for suppressed in [false, true] {
                for is_local in [true, false] {
                    let clip = infantry_shot_clip(kind, suppressed, is_local, 0);
                    assert!(
                        resolve_sound_path(&root, clip).is_file(),
                        "missing shot clip {clip} for {id} (kind={kind})"
                    );
                }
            }
        }
        assert_eq!(
            infantry_shot_clip(weapon_kind_for_client("s0_ochre", false), false, true, 0),
            "weapon/svds_shot_1p.ogg"
        );
        assert_eq!(
            infantry_shot_clip(weapon_kind_for_client("s0_cinder", false), false, true, 0),
            "weapon/tarkov_m4_shot_1p_1.ogg"
        );
        assert_eq!(
            infantry_shot_clip(weapon_kind_for_client("s0_dune", false), false, true, 0),
            "weapon/tarkov_m4_shot_1p_1.ogg"
        );
        assert_eq!(
            infantry_shot_clip(weapon_kind_for_client("s0_slate", false), false, true, 0),
            "weapon/tarkov_ak_shot_1p_1.ogg"
        );
        assert_eq!(
            infantry_shot_clip(weapon_kind_for_client("s0_ember", false), false, true, 0),
            "weapon/tarkov_ak_shot_1p_1.ogg"
        );
    }

    #[test]
    fn foley_micro_pitch_varies_within_three_percent_and_skips_loops_and_ui() {
        let mut seq = 0_u64;
        for path in [
            "weapon/tarkov_dry_fire.ogg",
            "weapon/tarkov_mag_in_1.ogg",
            "weapon/tarkov_art09/ak74_mag_hit.ogg",
            "player/steps/stone_1.ogg",
            "player/prone_drop.ogg",
        ] {
            let mut rates = Vec::with_capacity(32);
            for _ in 0..32 {
                let r = foley_micro_pitch_rate(path, &mut seq);
                assert!(
                    r.is_finite() && (0.97..=1.03).contains(&r),
                    "{path}: rate {r} out of [0.97, 1.03]"
                );
                rates.push(r);
            }
            for w in rates.windows(2) {
                assert!(
                    (w[0] - w[1]).abs() > 1e-6,
                    "{path}: consecutive micro-pitch repeated ({})",
                    w[0]
                );
            }
            let min = rates.iter().copied().fold(f32::INFINITY, f32::min);
            let max = rates.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            assert!(
                min < 0.995 && max > 1.005,
                "{path}: expected spread across [0.97, 1.03], got [{min}, {max}]"
            );
        }

        let before = seq;
        for skip in [
            "weapon/ak12_2023/shot.ogg",
            "weapon/s0_ember/shot.ogg",
            "ui/spot_hit.ogg",
            "radio/button_press.ogg",
            "med/voice/heartbeat_loop.ogg",
            "weapon/nvg_toggle_on.ogg",
            "weapon/shot_tail_indoor_1.ogg",
            "weapon/custom_loop.ogg",
            "player/voice/exertion_breath_1.ogg",
            "player/feedback/helmet_ring.ogg",
            "player/breath_loop.ogg",
        ] {
            assert_eq!(
                foley_micro_pitch_rate(skip, &mut seq),
                1.0,
                "ineligible clip must stay at 1.0: {skip}"
            );
        }
        assert_eq!(seq, before, "ineligible clips must not advance foley_pitch_seq");
    }

    #[test]
    fn gunshot_low_mid_punch_boosts_chest_band_and_stays_below_limiter_ceiling() {
        let sr = 44_100_u32;
        let measure_ratio = |freq_hz: f32| -> f32 {
            let n = 4_410_usize;
            let orig: Vec<kira::Frame> = (0..n)
                .map(|i| {
                    let s = (std::f32::consts::TAU * freq_hz * (i as f32 / sr as f32)).sin() * 0.25;
                    kira::Frame::from_mono(s)
                })
                .collect();
            let mut shaped = orig.clone();
            shape_gunshot_low_mid_punch_frames(&mut shaped, sr, 150.0, 2.5, 0.9);
            let rms = |buf: &[kira::Frame]| {
                (buf[n / 2..].iter().map(|f| f.left * f.left).sum::<f32>() / (n / 2) as f32).sqrt()
            };
            rms(&shaped) / rms(&orig)
        };
        let low_mid_ratio = measure_ratio(150.0);
        let treble_ratio = measure_ratio(6_000.0);
        assert!(
            low_mid_ratio > 1.28 && low_mid_ratio < 1.39,
            "expected ~+2.5 dB (1.33x) low-mid chest boost at 150 Hz, got {low_mid_ratio}"
        );
        assert!(
            (treble_ratio - 1.0).abs() < 0.03,
            "expected 6 kHz crack near unity, got {treble_ratio}"
        );

        // Hot stereo + corrupt samples stay finite, stereo-balanced, and strictly below 0.80 limiter knee.
        let mut hot = vec![
            kira::Frame { left: f32::NAN, right: f32::INFINITY },
            kira::Frame { left: 1.4, right: -0.7 },
            kira::Frame { left: -1.6, right: 0.8 },
        ];
        shape_gunshot_low_mid_punch_frames(&mut hot, sr, 140.0, 3.0, 0.85);
        for f in &hot {
            assert!(f.left.is_finite() && f.right.is_finite());
            let pk = f.left.abs().max(f.right.abs());
            assert!(
                pk <= GUNSHOT_PUNCH_LIMITER_CEILING && pk < 0.80,
                "shaped peak must stay strictly below 0.80 limiter knee, got {pk}"
            );
        }

        // Verify real on-disk 1P gunshot clips keep crisp onset and peak strictly < 0.80.
        let root = test_sounds_root();
        let onset_ms_of = |clip: &StaticSoundData| -> f64 {
            let pk = clip
                .frames
                .iter()
                .map(|f| f.left.abs().max(f.right.abs()))
                .fold(0.0_f32, f32::max);
            let thr = (pk * 0.10).max(0.02);
            let idx = clip
                .frames
                .iter()
                .position(|f| f.left.abs().max(f.right.abs()) >= thr)
                .unwrap_or(clip.frames.len());
            (idx as f64 / f64::from(clip.sample_rate)) * 1000.0
        };
        for rel in [
            "weapon/tarkov_ak_shot_1p_1.ogg",
            "weapon/tarkov_m4_shot_1p_1.ogg",
            "weapon/svds_shot_1p.ogg",
            "weapon/tarkov_art09/shotgun_shot_1p_1.ogg",
        ] {
            let raw = StaticSoundData::from_file(resolve_sound_path(&root, rel))
                .unwrap_or_else(|e| panic!("decode {rel}: {e}"));
            let raw_onset_ms = onset_ms_of(&raw);
            let shaped = shape_gunshot_punch_if_applicable(rel, raw);
            let peak = shaped
                .frames
                .iter()
                .map(|f| f.left.abs().max(f.right.abs()))
                .fold(0.0_f32, f32::max);
            assert!(
                peak > 0.35 && peak <= GUNSHOT_PUNCH_LIMITER_CEILING && peak < 0.80,
                "{rel}: shaped peak={peak}"
            );
            let shaped_onset_ms = onset_ms_of(&shaped);
            assert!(
                shaped_onset_ms <= raw_onset_ms + 1.0,
                "{rel}: onset regressed from {raw_onset_ms:.1} ms to {shaped_onset_ms:.1} ms"
            );
            if rel.contains("shotgun_shot") {
                assert!(shaped_onset_ms < 20.0, "{rel}: onset={shaped_onset_ms:.1} ms");
            }
        }
    }

    #[test]
    fn premixed_reload_preserves_original_speed_and_finishes_only_late_cancels() {
        use kira::backend::mock::{MockBackend, MockBackendSettings};
        use kira::sound::PlaybackState;

        let mut mgr = AudioManager::<MockBackend>::new(AudioManagerSettings {
            backend_settings: MockBackendSettings {
                sample_rate: 44_100,
            },
            internal_buffer_size: 441,
            ..Default::default()
        })
        .unwrap();
        let clip = StaticSoundData::from_file(resolve_sound_path(
            &test_sounds_root(),
            "weapon/ak12_2023/reload_empty.ogg",
        ))
        .unwrap();
        let duration_s = clip.duration().as_secs_f64();
        let mut early = LocalReloadTrack {
            handle: mgr
                .play(clip.playback_rate(premixed_reload_rate(0.8)))
                .unwrap(),
            duration_s,
        };
        let mut late = LocalReloadTrack {
            handle: mgr
                .play(clip.playback_rate(premixed_reload_rate(1.65)))
                .unwrap(),
            duration_s,
        };
        // Each mock buffer advances the output clock by 10 ms.
        let mut advance = |buffers: usize| {
            for _ in 0..buffers {
                mgr.backend_mut().on_start_processing();
                mgr.backend_mut().process();
            }
        };
        advance(50);
        assert!((early.handle.position() - 0.4).abs() < 0.02);
        assert!((late.handle.position() - 0.5).abs() < 0.02);
        early.cancel(60);
        advance((duration_s * 95.0).round() as usize - 50);
        assert_eq!(early.handle.state(), PlaybackState::Stopped);
        late.cancel(45);
        advance(8);
        assert_eq!(late.handle.state(), PlaybackState::Playing);
        advance(25);
        assert_eq!(late.handle.state(), PlaybackState::Stopped);
    }

    #[test]
    fn arsenal_local_audio_decodes_all_studio_clips() {
        let root = test_sounds_root();
        assert!(arsenal::prewarm().count() >= 20);
        for rel in arsenal::prewarm() {
            let path = resolve_sound_path(&root, rel);
            let data = StaticSoundData::from_file(&path)
                .unwrap_or_else(|e| panic!("failed to decode {rel}: {e}"));
            assert!(!data.frames.is_empty(), "{rel}");
        }
    }

    #[test]
    fn range10_pd3_audio_routes_by_exact_id_and_decodes_all_six_tracks() {
        use sector0_protocol::messages::{
            RELOAD_PHASE_DRY, RELOAD_PHASE_IDLE, RELOAD_PHASE_TACTICAL,
        };

        assert_eq!(weapon_kind_for_client("ak12_2023", false), 0);
        assert_eq!(weapon_kind_for_client("s0_ember", false), 0);
        assert_eq!(weapon_kind_for_client("s0_slate", false), 0);

        // Restored Tarkov 1P/3P gunshot routing (keeps punch-EQ + smooth outdoor/indoor tails).
        assert_eq!(
            infantry_shot_clip_for_weapon(Some("ak12_2023"), 0, false, true, 0),
            "weapon/tarkov_ak_shot_1p_1.ogg"
        );
        assert_eq!(
            infantry_shot_clip_for_weapon(Some("s0_ember"), 0, false, false, 1),
            "weapon/tarkov_ak_shot_3p.ogg"
        );
        assert_eq!(
            infantry_shot_clip_for_weapon(Some("s0_slate"), 0, false, true, 0),
            "weapon/tarkov_ak_shot_1p_1.ogg"
        );
        assert_eq!(
            infantry_shot_clip_for_weapon(Some("s0_slate"), 0, false, false, 0),
            "weapon/tarkov_ak_shot_3p.ogg"
        );
        assert_eq!(
            infantry_shot_clip_for_weapon(Some("ak12_2023"), 0, true, true, 0),
            "weapon/tarkov_ak_silence_1p_1.ogg"
        );
        assert_eq!(
            infantry_shot_clip_for_weapon(None, 0, false, false, 0),
            "weapon/tarkov_ak_shot_3p.ogg"
        );

        // Pre-mixed reload routing strictly for ak12_2023 & s0_ember tactical/dry reloads.
        assert_eq!(
            premixed_reload_clip("ak12_2023", RELOAD_PHASE_TACTICAL),
            Some("weapon/ak12_2023/reload_tactical.ogg")
        );
        assert_eq!(
            premixed_reload_clip("ak12_2023", RELOAD_PHASE_DRY),
            Some("weapon/ak12_2023/reload_empty.ogg")
        );
        assert_eq!(
            premixed_reload_clip("s0_ember", RELOAD_PHASE_TACTICAL),
            Some("weapon/s0_ember/reload_tactical.ogg")
        );
        assert_eq!(
            premixed_reload_clip("s0_ember", RELOAD_PHASE_DRY),
            Some("weapon/s0_ember/reload_empty.ogg")
        );
        assert_eq!(
            premixed_reload_clip("s0_slate", RELOAD_PHASE_TACTICAL),
            None
        );
        assert_eq!(premixed_reload_clip("ak12_2023", RELOAD_PHASE_IDLE), None);

        // Decode all 6 PD3 .ogg tracks via Kira and confirm non-empty stereo 44.1 kHz audio.
        let root = test_sounds_root();
        for (rel, min_s, max_s) in [
            ("weapon/ak12_2023/shot.ogg", 2.40, 2.50),
            ("weapon/ak12_2023/reload_tactical.ogg", 2.65, 2.85),
            ("weapon/ak12_2023/reload_empty.ogg", 3.30, 3.45),
            ("weapon/s0_ember/shot.ogg", 2.40, 2.50),
            ("weapon/s0_ember/reload_tactical.ogg", 2.10, 2.25),
            ("weapon/s0_ember/reload_empty.ogg", 2.60, 2.75),
        ] {
            let p = resolve_sound_path(&root, rel);
            let data = StaticSoundData::from_file(&p)
                .unwrap_or_else(|e| panic!("failed to decode {rel} at {}: {e}", p.display()));
            let dur = data.frames.len() as f64 / f64::from(data.sample_rate);
            assert!(
                (min_s..=max_s).contains(&dur),
                "{rel}: expected duration in [{min_s}, {max_s}]s, got {dur:.3}s"
            );
            assert!(
                !environment::is_weapon_handling_foley("weapon/ak12_2023/shot.ogg"),
                "shot.ogg must not be classified as handling foley"
            );
            assert!(
                environment::is_weapon_handling_foley("weapon/ak12_2023/reload_empty.ogg"),
                "reload_empty.ogg must route through weapon_foley room bus"
            );
        }
    }
}
