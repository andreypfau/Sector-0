use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle, StaticSoundSettings};
use kira::{
    AudioManager, AudioManagerSettings, Decibels, DefaultBackend, Frame, PlaybackRate, Tween,
};
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use sector0_data::vehicle::{ChassisKind, EngineKind, NationId};
use sector0_protocol::ServerMessage;
use sector0_protocol::messages::{
    ARMOR_IMPACT_RICOCHETED, CrewVoiceKind, ImpactKind, LifeStateKind, VOCAL_EXERTION_BREATH,
    VOCAL_JUMP_EFFORT, VOCAL_PAIN_BLEED_WEAK, VOCAL_PAIN_BURN, VOCAL_PAIN_FRACTURE,
    VOCAL_PAIN_SHARP_HIT, VOCAL_PAIN_STOMACH_NAUSEA, VehicleCueKind,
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
    pub stream_id: u32,
}

/// Decodes a `ServerRadioRx` UDP datagram (`S0` v1 + 320-byte IMA-ADPCM), applies radio DSP
/// soft-clipping and EW jamming static/crackle (including `JAMMER_NOISE_STREAM_ID` packets where
/// `signal_q == 0 && jammer > 0`), and returns the processed frame.
#[must_use]
pub fn decode_udp_radio_rx_frame_ex(bytes: &[u8], rng_seed: &mut u32) -> Option<DecodedRadioRx> {
    let pkt = decode_udp(bytes).ok()?;
    if pkt.packet_kind != UdpPacketKind::ServerRadioRx {
        return None;
    }
    let payload = pkt.adpcm_payload.as_ref()?;
    let mut samples = decode_frame_640(payload, pkt.adpcm_predictor, pkt.adpcm_step_index)
        .ok()?
        .to_vec();
    let sig_q = f32::from(pkt.signal_q_u8) / 255.0;
    let jam = f32::from(pkt.jammer_u8) / 255.0;
    let detune = f32::from(pkt.detune_u8) / 255.0;

    // Apply radio DSP: soft saturation + weak-signal/detune hiss + EW jamming broadband crackle.
    let voice_att = (sig_q * (1.0 - jam * 0.72) * (1.0 - detune * 0.55)).clamp(0.0, 1.0);
    let static_amp =
        (jam * 0.42 + (1.0 - sig_q) * sig_q.min(0.25) * 0.25 + detune * 0.22).clamp(0.0, 0.55);
    let mut s = (*rng_seed).max(1);
    for (i, sample) in samples.iter_mut().enumerate() {
        let v = (f32::from(*sample) / 32768.0) * 1.15;
        let sat = v.tanh() * voice_att;
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        let white = ((s & 0xFFFF) as f32 / 32768.0) - 1.0;
        let pulse = if jam > 0.25 && ((i / 32) % 3 == 0) {
            1.35
        } else {
            0.75
        };
        let mixed = (sat + white * static_amp * pulse).clamp(-0.98, 0.98);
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

/// Lightweight 16 kHz mono microphone ring-buffer capture backed by `cpal` on a background thread.
/// Fails gracefully with `Err` when no input audio device is available on the host.
pub struct MicCaptureHandle {
    pub device_name: String,
    ring: Arc<Mutex<VecDeque<i16>>>,
}

impl std::fmt::Debug for MicCaptureHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MicCaptureHandle")
            .field("device_name", &self.device_name)
            .finish()
    }
}

impl MicCaptureHandle {
    pub fn try_start_default() -> Result<Self, String> {
        let host = cpal::default_host();
        let device = host
            .default_input_device()
            .ok_or_else(|| "no default input audio device".to_owned())?;
        let device_name = device
            .description()
            .map(|d| d.name().to_owned())
            .unwrap_or_else(|_| "default_mic".to_owned());
        let supported = device
            .default_input_config()
            .map_err(|e| format!("default_input_config: {e}"))?;
        let channels = usize::from(supported.channels().max(1));
        let in_rate = supported.sample_rate().max(8_000);
        let sample_format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let ring = Arc::new(Mutex::new(VecDeque::<i16>::with_capacity(6400)));
        let ring_bg = Arc::clone(&ring);

        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);
        std::thread::Builder::new()
            .name("sector0-mic-capture".to_owned())
            .spawn(move || {
                let target_rate = u32::from(AUDIO_SAMPLE_RATE_HZ);
                let step = f64::from(in_rate) / f64::from(target_rate);
                let mut frac = 0.0_f64;
                let mut push_mono = move |mono: f32| {
                    frac += 1.0;
                    if frac >= step {
                        frac -= step;
                        let s16 = (mono.clamp(-1.0, 1.0) * 32767.0) as i16;
                        if let Ok(mut q) = ring_bg.lock() {
                            if q.len() >= 6400 {
                                let _ = q.pop_front();
                            }
                            q.push_back(s16);
                        }
                    }
                };
                let err_cb = |err| {
                    tracing::warn!("sector0 mic stream error: {err}");
                };
                let stream_res = match sample_format {
                    cpal::SampleFormat::F32 => device.build_input_stream(
                        config,
                        move |data: &[f32], _| {
                            for frame in data.chunks(channels) {
                                let sum: f32 = frame.iter().copied().sum();
                                push_mono(sum / channels as f32);
                            }
                        },
                        err_cb,
                        None,
                    ),
                    cpal::SampleFormat::I16 => device.build_input_stream(
                        config,
                        move |data: &[i16], _| {
                            for frame in data.chunks(channels) {
                                let sum: f32 = frame.iter().map(|&v| f32::from(v) / 32768.0).sum();
                                push_mono(sum / channels as f32);
                            }
                        },
                        err_cb,
                        None,
                    ),
                    cpal::SampleFormat::U16 => device.build_input_stream(
                        config,
                        move |data: &[u16], _| {
                            for frame in data.chunks(channels) {
                                let sum: f32 = frame
                                    .iter()
                                    .map(|&v| (f32::from(v) - 32768.0) / 32768.0)
                                    .sum();
                                push_mono(sum / channels as f32);
                            }
                        },
                        err_cb,
                        None,
                    ),
                    other => {
                        let _ = ready_tx.send(Err(format!("unsupported mic format: {other:?}")));
                        return;
                    }
                };
                match stream_res {
                    Ok(stream) => {
                        if let Err(e) = stream.play() {
                            let _ = ready_tx.send(Err(format!("mic stream.play: {e}")));
                            return;
                        }
                        let _ = ready_tx.send(Ok(()));
                        loop {
                            std::thread::sleep(std::time::Duration::from_secs(60));
                            let _ = &stream;
                        }
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("build_input_stream: {e}")));
                    }
                }
            })
            .map_err(|e| format!("spawn mic thread: {e}"))?;

        match ready_rx.recv_timeout(std::time::Duration::from_secs(2)) {
            Ok(Ok(())) => Ok(Self { device_name, ring }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("mic init timed out".to_owned()),
        }
    }

    pub fn drain_into(&self, dst: &mut Vec<i16>, max_samples: usize) {
        if let Ok(mut q) = self.ring.lock() {
            let take = q.len().min(max_samples);
            for _ in 0..take {
                if let Some(s) = q.pop_front() {
                    dst.push(s);
                }
            }
        }
    }

    pub fn clear(&self) {
        if let Ok(mut q) = self.ring.lock() {
            q.clear();
        }
    }
}

#[derive(Resource, Default, Debug)]
pub struct AudioMetrics {
    pub backend_ready: bool,
    pub sounds_played_total: u64,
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
}

#[derive(Default)]
struct TacticalLoopHandles {
    uav_spec: String,
    uav_prop: Option<StaticSoundHandle>,
    ew_hum: Option<StaticSoundHandle>,
    radio_static: Option<StaticSoundHandle>,
    nvg_hum: Option<StaticSoundHandle>,
    med_heartbeat: Option<StaticSoundHandle>,
    med_breath: Option<StaticSoundHandle>,
}

#[derive(Resource)]
struct KiraAudioState(Mutex<KiraAudioInner>);

struct KiraAudioInner {
    manager: Option<AudioManager<DefaultBackend>>,
    sounds_root: PathBuf,
    cache: HashMap<String, StaticSoundData>,
    local_loops: Option<VehicleLoopHandles>,
    tactical_loops: TacticalLoopHandles,
}

#[derive(Resource, Default)]
struct VehicleAudioWatch {
    last_vehicle_id: Option<u32>,
    last_lrf_m: Option<f32>,
    last_reload_progress: f32,
    traverse_envelope: f32,
    traverse_active: bool,
}

pub struct Sector0AudioPlugin {
    pub sounds_root: PathBuf,
    pub muted: bool,
}

impl Plugin for Sector0AudioPlugin {
    fn build(&self, app: &mut App) {
        let mut metrics = AudioMetrics::default();
        let manager = if self.muted {
            tracing::info!("sector0 audio initialized in muted mode");
            None
        } else {
            match AudioManager::<DefaultBackend>::new(AudioManagerSettings::default()) {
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

        app.add_message::<PlaySoundRequest>()
            .add_message::<PlayPcmFrameRequest>()
            .init_resource::<VehicleAudioWatch>()
            .insert_resource(metrics)
            .insert_resource(KiraAudioState(Mutex::new(KiraAudioInner {
                manager,
                sounds_root: self.sounds_root.clone(),
                cache: HashMap::new(),
                local_loops: None,
                tactical_loops: TacticalLoopHandles::default(),
            })))
            .add_systems(
                Update,
                (
                    trigger_server_sounds,
                    watch_local_vehicle_audio,
                    watch_tactical_and_medical_loops,
                    drain_sound_requests,
                )
                    .chain(),
            );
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

fn trigger_server_sounds(
    mut events: MessageReader<Sector0ServerEvent>,
    ctrl: Option<Res<VehicleControlState>>,
    world_state: Res<Sector0ClientWorldState>,
    catalog: Option<Res<VehicleSpecCatalog>>,
    joined: Query<&JoinedGame>,
    mut voice_counter: Local<u32>,
    mut requests: MessageWriter<PlaySoundRequest>,
) {
    let seated_vid = ctrl.and_then(|c| c.seated_vehicle_id);
    let local_player_id = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());
    for ev in events.read() {
        match &ev.message {
            ServerMessage::ProjectileSpawn(proj) => {
                let is_local = seated_vid == Some(proj.owner_vehicle_id);
                let path = if proj.shell_id.contains("227") || proj.shell_id.contains("gmlrs") {
                    "mlrs/himars_launch.ogg"
                } else if proj.shell_id.contains("122") || proj.shell_id.contains("grad") {
                    "mlrs/grad_launch.ogg"
                } else if proj.caliber_mm >= 145.0 {
                    if is_local {
                        "artillery/howitzer_155_int.ogg"
                    } else {
                        "artillery/howitzer_155_ext.ogg"
                    }
                } else if proj.caliber_mm >= 40.0 {
                    if is_local {
                        "abrams/cannon_120mm_int.ogg"
                    } else {
                        "abrams/cannon_120mm_ext.ogg"
                    }
                } else if proj.caliber_mm <= 9.0 {
                    "abrams/mg_coax.ogg"
                } else {
                    "abrams/mg_crows.ogg"
                };
                requests.write(PlaySoundRequest {
                    relative_path: path.to_owned(),
                });
            }
            ServerMessage::ProjectileImpact(imp) => {
                let path = if imp.caliber_mm >= 145.0 {
                    "artillery/impact_heavy.ogg"
                } else if imp.caliber_mm >= 120.0 && imp.kind == ImpactKind::TerrainBlast {
                    "mlrs/impact_grad.ogg"
                } else {
                    match imp.kind {
                        ImpactKind::Ricochet => "abrams/impact_ricochet.ogg",
                        ImpactKind::NonPenetration => "abrams/impact_nonpen.ogg",
                        _ => "abrams/impact_pen.ogg",
                    }
                };
                requests.write(PlaySoundRequest {
                    relative_path: path.to_owned(),
                });
            }
            ServerMessage::SmokeCloud(smoke) if smoke.blocks_thermal => {
                requests.write(PlaySoundRequest {
                    relative_path: "abrams/smoke_launch.ogg".to_owned(),
                });
            }
            ServerMessage::VehicleCue(cue) => match cue.kind {
                VehicleCueKind::BarrelBlockThud => {
                    requests.write(PlaySoundRequest {
                        relative_path: "abrams/barrel_thud.ogg".to_owned(),
                    });
                }
                VehicleCueKind::TrackSnap => {
                    requests.write(PlaySoundRequest {
                        relative_path: "abrams/track_snap.ogg".to_owned(),
                    });
                }
                VehicleCueKind::EraDetonate => {
                    requests.write(PlaySoundRequest {
                        relative_path: "abrams/era_detonate.ogg".to_owned(),
                    });
                }
                VehicleCueKind::CookoffPop => {
                    requests.write(PlaySoundRequest {
                        relative_path: "abrams/cookoff_pop.ogg".to_owned(),
                    });
                }
                VehicleCueKind::ConcussionNonPen if seated_vid == Some(cue.vehicle_id) => {
                    requests.write(PlaySoundRequest {
                        relative_path: "abrams/concussion_ring.ogg".to_owned(),
                    });
                }
                VehicleCueKind::CrewVoice(cv) if seated_vid == Some(cue.vehicle_id) => {
                    let nation = world_state
                        .vehicles
                        .get(&cue.vehicle_id)
                        .and_then(|r| catalog.as_deref().and_then(|c| c.get(&r.spec_id)))
                        .map(|s| s.nation)
                        .unwrap_or(NationId::Usa);
                    *voice_counter = voice_counter.wrapping_add(1);
                    requests.write(PlaySoundRequest {
                        relative_path: crew_voice_clip_path(nation, cv, *voice_counter),
                    });
                    if cv == CrewVoiceKind::TireBlown {
                        requests.write(PlaySoundRequest {
                            relative_path: "wheeled/tire_blowout.ogg".to_owned(),
                        });
                    }
                }
                _ => {}
            },
            ServerMessage::ArmorImpactEvent(ai) => {
                let path = if ai.outcome == ARMOR_IMPACT_RICOCHETED {
                    "gear/ricochet_helmet_1.ogg"
                } else {
                    "gear/plate_slide_ceramic_1.ogg"
                };
                requests.write(PlaySoundRequest {
                    relative_path: path.to_owned(),
                });
            }
            ServerMessage::WeaponShotBroadcast(shot) => {
                let is_local = local_player_id == Some(shot.shooter_entity_id);
                let path = match (shot.weapon_kind, shot.suppressed, is_local) {
                    (0, true, true) => "weapon/tarkov_ak_silence_1p_1.ogg",
                    (0, true, false) => "weapon/ak12_shot_suppressed_1.ogg",
                    (0, false, true) => "weapon/tarkov_ak_shot_1p_1.ogg",
                    (0, false, false) => "weapon/ak12_shot_near_1.ogg",
                    (1, true, true) => "weapon/tarkov_m4_silence_1p_1.ogg",
                    (1, true, false) => "weapon/m4a1_shot_suppressed_1.ogg",
                    (1, false, true) => "weapon/tarkov_m4_shot_1p_1.ogg",
                    (1, false, false) => "weapon/m4a1_shot_near_1.ogg",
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
                    (_, true, _) => "weapon/ak12_shot_suppressed_1.ogg",
                    (_, false, true) => "weapon/tarkov_ak_shot_1p_1.ogg",
                    (_, false, false) => "weapon/ak12_shot_near_1.ogg",
                };
                requests.write(PlaySoundRequest {
                    relative_path: path.to_owned(),
                });
            }
            ServerMessage::WeaponBulletImpact(imp) => {
                let path = match imp.material_class {
                    0 => "weapon/impact_glass.ogg",
                    2 => "weapon/impact_wood.ogg",
                    3 => "weapon/impact_dirt.ogg",
                    6 => "weapon/impact_metal.ogg",
                    _ => "weapon/impact_stone.ogg",
                };
                requests.write(PlaySoundRequest {
                    relative_path: path.to_owned(),
                });
            }
            ServerMessage::WeaponBulletBounce(_) => {
                requests.write(PlaySoundRequest {
                    relative_path: "weapon/ricochet_metal_1.ogg".to_owned(),
                });
            }
            ServerMessage::GrenadeEvent(g) => {
                let path = match g.event_kind {
                    0 => Some("grenade/pin_pull.ogg"),
                    1 => Some("grenade/spoon_pop.ogg"),
                    3 => Some("grenade/bounce.ogg"),
                    4 => Some("grenade/frag_blast.ogg"),
                    _ => None,
                };
                if let Some(p) = path {
                    requests.write(PlaySoundRequest {
                        relative_path: p.to_owned(),
                    });
                }
            }
            ServerMessage::PlayerVocalEvent(v) => {
                let path = match v.vocal_kind {
                    VOCAL_PAIN_SHARP_HIT => "med/voice/pain_sharp_hit_1.ogg",
                    VOCAL_PAIN_FRACTURE => "med/voice/pain_fracture_1.ogg",
                    VOCAL_PAIN_BLEED_WEAK => "med/voice/pain_bleed_weak_1.ogg",
                    VOCAL_PAIN_BURN => "med/voice/pain_burn_1.ogg",
                    VOCAL_PAIN_STOMACH_NAUSEA => "med/voice/pain_stomach_nausea_1.ogg",
                    VOCAL_EXERTION_BREATH => "player/voice/exertion_breath_1.ogg",
                    VOCAL_JUMP_EFFORT => "player/voice/jump_effort_1.ogg",
                    _ => "med/voice/pain_groan_1.ogg",
                };
                requests.write(PlaySoundRequest {
                    relative_path: path.to_owned(),
                });
            }
            ServerMessage::UavSpawn(spawn) => {
                let path = match spawn.spec_id.as_str() {
                    "shahed_136" => "uav/rato_launch.ogg",
                    "lancet_3" => "uav/catapult_launch.ogg",
                    _ => "ui/uav_launch_beep.ogg",
                };
                requests.write(PlaySoundRequest {
                    relative_path: path.to_owned(),
                });
            }
            ServerMessage::UavDropProjectile(drop) => {
                let path = if drop.event_kind == 0 {
                    "uav/drop_servo_click.ogg"
                } else {
                    "grenade/frag_blast.ogg"
                };
                requests.write(PlaySoundRequest {
                    relative_path: path.to_owned(),
                });
            }
            ServerMessage::SpotFeedback(fb) => {
                requests.write(PlaySoundRequest {
                    relative_path: if fb.hit {
                        "ui/spot_hit.ogg".to_owned()
                    } else {
                        "ui/spot_miss.ogg".to_owned()
                    },
                });
            }
            ServerMessage::RadioScanResult(scan) if scan.state == 1 => {
                requests.write(PlaySoundRequest {
                    relative_path: "radio/button_press.ogg".to_owned(),
                });
            }
            ServerMessage::EwJammerRadioSync(sync)
                if sync.jammers.iter().any(|j| j.just_destroyed) =>
            {
                requests.write(PlaySoundRequest {
                    relative_path: "ew/destroyed_sparks.ogg".to_owned(),
                });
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
        return Some(cached.clone());
    }
    let path = resolve_sound_path(&inner.sounds_root, relative_path);
    match StaticSoundData::from_file(&path) {
        Ok(data) => {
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
    world_state: Res<Sector0ClientWorldState>,
    catalog: Option<Res<VehicleSpecCatalog>>,
    audio_res: Res<KiraAudioState>,
    mut watch: ResMut<VehicleAudioWatch>,
    mut metrics: ResMut<AudioMetrics>,
    mut requests: MessageWriter<PlaySoundRequest>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.2);
    let seated_rec = ctrl
        .as_deref()
        .and_then(|c| c.seated_vehicle_id)
        .and_then(|vid| world_state.vehicles.get(&vid));

    let Some(rec) = seated_rec else {
        watch.last_vehicle_id = None;
        watch.last_lrf_m = None;
        watch.last_reload_progress = 1.0;
        watch.traverse_envelope = 0.0;
        watch.traverse_active = false;
        if let Ok(mut inner) = audio_res.0.lock()
            && let Some(mut loops) = inner.local_loops.take()
        {
            for h in [
                loops.engine_idle.as_mut(),
                loops.engine_high.as_mut(),
                loops.tracks_roll.as_mut(),
                loops.turret_traverse.as_mut(),
            ]
            .into_iter()
            .flatten()
            {
                h.stop(Tween::default());
            }
            metrics.active_loops = 0;
        }
        return;
    };

    // Seed baseline on first frame in a vehicle so boarding never fires spurious LRF/reload audio.
    if watch.last_vehicle_id != Some(rec.vehicle_id) {
        watch.last_vehicle_id = Some(rec.vehicle_id);
        watch.last_lrf_m = rec.lrf_distance_m;
        watch.last_reload_progress = rec.reload_progress;
        watch.traverse_envelope = 0.0;
        watch.traverse_active = false;
    } else {
        // One-shot LRF ping & reload completion lock sounds.
        if let Some(lrf) = rec.lrf_distance_m
            && watch
                .last_lrf_m
                .is_none_or(|prev| (prev - lrf).abs() > 0.05)
        {
            watch.last_lrf_m = Some(lrf);
            requests.write(PlaySoundRequest {
                relative_path: "abrams/lrf_ping.ogg".to_owned(),
            });
        }
        if watch.last_reload_progress < 0.95 && rec.reload_progress >= 0.95 {
            let has_human_loader = catalog
                .as_deref()
                .and_then(|c| c.get(&rec.spec_id))
                .is_none_or(|s| {
                    s.modules
                        .iter()
                        .any(|m| m.id.contains("loader") && !m.id.contains("auto"))
                });
            requests.write(PlaySoundRequest {
                relative_path: if has_human_loader {
                    "abrams/reload_lock.ogg".to_owned()
                } else {
                    "abrams/reload_autoloader.ogg".to_owned()
                },
            });
        }
        watch.last_reload_progress = rec.reload_progress;
    }

    // Turret traverse hysteresis envelope matching Java `stepTraverseEnvelope`.
    let ang_v = rec.turret_angular_vel_rad_s;
    if ang_v >= 0.11 {
        watch.traverse_active = true;
    } else if ang_v <= 0.055 {
        watch.traverse_active = false;
    }
    if watch.traverse_active {
        watch.traverse_envelope = (watch.traverse_envelope + dt * 5.5).min(1.0);
    } else {
        watch.traverse_envelope = (watch.traverse_envelope - dt * 2.6).max(0.0);
    }

    let Ok(mut inner) = audio_res.0.lock() else {
        return;
    };
    if inner.manager.is_none() {
        return;
    }

    let spec = catalog.as_deref().and_then(|c| c.get(&rec.spec_id));
    let engine_kind = spec
        .map(|s| s.mobility.engine_kind)
        .unwrap_or(EngineKind::Turbine);
    let chassis_kind = spec.map(|s| s.chassis_kind).unwrap_or(ChassisKind::Tracked);

    let needs_init = inner
        .local_loops
        .as_ref()
        .is_none_or(|l| l.spec_id != rec.spec_id);
    if needs_init {
        if let Some(mut old) = inner.local_loops.take() {
            for h in [
                old.engine_idle.as_mut(),
                old.engine_high.as_mut(),
                old.tracks_roll.as_mut(),
                old.turret_traverse.as_mut(),
            ]
            .into_iter()
            .flatten()
            {
                h.stop(Tween::default());
            }
        }
        let (idle_p, high_p) = match engine_kind {
            EngineKind::Turbine => ("abrams/turbine_idle.ogg", "abrams/turbine_high.ogg"),
            EngineKind::Diesel => ("diesel/diesel_idle.ogg", "diesel/diesel_high.ogg"),
        };
        let roll_p = match chassis_kind {
            ChassisKind::Tracked => "abrams/tracks_roll.ogg",
            ChassisKind::Wheeled => "wheeled/tires_roll.ogg",
        };
        let handles = VehicleLoopHandles {
            spec_id: rec.spec_id.clone(),
            engine_idle: spawn_loop_handle(&mut inner, idle_p, &mut metrics),
            engine_high: spawn_loop_handle(&mut inner, high_p, &mut metrics),
            tracks_roll: spawn_loop_handle(&mut inner, roll_p, &mut metrics),
            turret_traverse: spawn_loop_handle(
                &mut inner,
                "abrams/turret_traverse.ogg",
                &mut metrics,
            ),
        };
        metrics.active_loops = [
            handles.engine_idle.is_some(),
            handles.engine_high.is_some(),
            handles.tracks_roll.is_some(),
            handles.turret_traverse.is_some(),
        ]
        .into_iter()
        .filter(|b| *b)
        .count();
        inner.local_loops = Some(handles);
    }

    if let Some(loops) = inner.local_loops.as_mut() {
        let rpm_norm = ((rec.engine_rpm - 750.0) / 2250.0).clamp(0.0, 1.0);
        let interior = 0.55_f32;
        let idle_vol = 0.85 * (1.0 - 0.72 * rpm_norm) * interior;
        let idle_pitch = 0.88 + 0.34 * rpm_norm;
        let high_vol = 0.95 * (0.55 * rpm_norm * rpm_norm + 0.45 * rpm_norm) * interior;
        let high_pitch = 0.78 + 0.56 * rpm_norm;

        let spd = rec.speed_mps();
        let slip = rec.left_slip.max(rec.right_slip);
        let (roll_vol, roll_pitch) = if spd < 0.35 && slip < 0.12 {
            (0.0, 0.78)
        } else {
            let t = (spd / 14.0).max(slip * 0.85).clamp(0.0, 1.0);
            ((0.18 + 0.78 * t) * interior, 0.78 + 0.52 * t)
        };

        let trav_norm = ((ang_v - 0.055) / 0.72).clamp(0.0, 1.0);
        let trav_vol = watch.traverse_envelope * trav_norm.powf(0.76) * 0.42;
        let trav_pitch = if watch.traverse_active {
            0.86 + 0.22 * trav_norm
        } else {
            0.72
        };

        if let Some(h) = loops.engine_idle.as_mut() {
            h.set_volume(Decibels(linear_gain_to_db(idle_vol)), Tween::default());
            h.set_playback_rate(safe_playback_rate(idle_pitch), Tween::default());
        }
        if let Some(h) = loops.engine_high.as_mut() {
            h.set_volume(Decibels(linear_gain_to_db(high_vol)), Tween::default());
            h.set_playback_rate(safe_playback_rate(high_pitch), Tween::default());
        }
        if let Some(h) = loops.tracks_roll.as_mut() {
            h.set_volume(Decibels(linear_gain_to_db(roll_vol)), Tween::default());
            h.set_playback_rate(safe_playback_rate(roll_pitch), Tween::default());
        }
        if let Some(h) = loops.turret_traverse.as_mut() {
            h.set_volume(Decibels(linear_gain_to_db(trav_vol)), Tween::default());
            h.set_playback_rate(safe_playback_rate(trav_pitch), Tween::default());
        }
    }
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
        h.set_volume(Decibels(linear_gain_to_db(target_gain)), Tween::default());
        h.set_playback_rate(safe_playback_rate(pitch), Tween::default());
    }
}

/// Manages continuous UAV propulsion, EW hum, RF static, NVG hum, and medical heartbeat/breathing loops.
#[allow(clippy::too_many_arguments)]
fn watch_tactical_and_medical_loops(
    world_state: Res<Sector0ClientWorldState>,
    uav: Option<Res<UavControlState>>,
    radio: Option<Res<RadioEwState>>,
    inf: Option<Res<InfantryControlState>>,
    joined: Query<&JoinedGame>,
    audio_res: Res<KiraAudioState>,
    mut metrics: ResMut<AudioMetrics>,
) {
    let Ok(mut inner) = audio_res.0.lock() else {
        return;
    };
    if inner.manager.is_none() {
        return;
    }

    // 1. UAV propulsion + RF static loops.
    let (uav_spec, uav_gain, uav_pitch, static_gain) = if let Some(u) = uav.as_deref()
        && u.is_live_feed()
        && let Some(rec) = active_uav_record(&world_state, u)
    {
        let tel = active_uav_telemetry(&world_state, u);
        let noise = compute_uav_signal_noise(tel, u.impact_static_s);
        let rpm_n = (rec.prop_rpm / 9000.0).clamp(0.4, 1.45);
        (
            rec.spec_id.clone(),
            0.22,
            rpm_n,
            (noise * 0.45).clamp(0.0, 0.5),
        )
    } else {
        (String::new(), 0.0, 1.0, 0.0)
    };
    if inner.tactical_loops.uav_spec != uav_spec {
        if let Some(mut old) = inner.tactical_loops.uav_prop.take() {
            old.stop(Tween::default());
        }
        inner.tactical_loops.uav_spec = uav_spec.clone();
    }
    let uav_clip = match uav_spec.as_str() {
        "fpv_quad_10" => "uav/fpv_scream_loop.ogg",
        "mavic_3t" => "uav/mavic_buzz_loop.ogg",
        "rq20_puma" => "uav/puma_motor_loop.ogg",
        _ => "uav/shahed_engine_loop.ogg",
    };
    let mut uav_h = inner.tactical_loops.uav_prop.take();
    update_optional_loop(
        &mut inner,
        &mut uav_h,
        uav_clip,
        uav_gain,
        uav_pitch,
        &mut metrics,
    );
    inner.tactical_loops.uav_prop = uav_h;

    let mut static_h = inner.tactical_loops.radio_static.take();
    update_optional_loop(
        &mut inner,
        &mut static_h,
        "ew/radio_static_loop.ogg",
        static_gain,
        1.0,
        &mut metrics,
    );
    inner.tactical_loops.radio_static = static_h;

    // 2. Active EW Jammer hum.
    let ew_gain = if radio.as_deref().is_some_and(|r| r.ew_active) {
        0.18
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

    // 3. Infantry NVG transformer hum.
    let nvg_gain = if inf.as_deref().is_some_and(|i| i.infantry_nvg_active) {
        0.14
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

    // 4. Medical heartbeat & heavy breathing loops when injured/bleeding.
    let local_id = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());
    let med = inf
        .as_deref()
        .and_then(|i| i.qa.medical_override.as_ref())
        .or_else(|| local_id.and_then(|pid| world_state.player_medical.get(&pid)));
    let (hb_gain, hb_pitch, breath_gain) = if let Some(m) = med {
        if m.life_state == LifeStateKind::Dead {
            (0.0, 1.0, 0.0)
        } else {
            let hp: f32 = m.zones.iter().map(|z| z.hp.max(0.0)).sum();
            let max_hp: f32 = m.zones.iter().map(|z| z.max_hp.max(1.0)).sum();
            let loss = (1.0 - hp / max_hp).clamp(0.0, 1.0);
            let bleeding = m.zones.iter().any(|z| z.bleeding);
            let hb = if loss > 0.35 || bleeding || m.life_state == LifeStateKind::Downed {
                (loss * 0.45 + if bleeding { 0.15 } else { 0.0 }).clamp(0.0, 0.55)
            } else {
                0.0
            };
            let br = if loss > 0.25 || bleeding {
                (loss * 0.35 + if bleeding { 0.1 } else { 0.0 }).clamp(0.0, 0.42)
            } else {
                0.0
            };
            (hb, 0.9 + loss * 0.55, br)
        }
    } else {
        (0.0, 1.0, 0.0)
    };
    let mut hb_h = inner.tactical_loops.med_heartbeat.take();
    update_optional_loop(
        &mut inner,
        &mut hb_h,
        "med/voice/heartbeat_loop.ogg",
        hb_gain,
        hb_pitch,
        &mut metrics,
    );
    inner.tactical_loops.med_heartbeat = hb_h;

    let mut br_h = inner.tactical_loops.med_breath.take();
    update_optional_loop(
        &mut inner,
        &mut br_h,
        "med/voice/heavy_breath_loop.ogg",
        breath_gain,
        1.0,
        &mut metrics,
    );
    inner.tactical_loops.med_breath = br_h;
}

fn drain_sound_requests(
    mut requests: MessageReader<PlaySoundRequest>,
    mut pcm_requests: MessageReader<PlayPcmFrameRequest>,
    audio_res: Res<KiraAudioState>,
    mut metrics: ResMut<AudioMetrics>,
) {
    let Ok(mut audio) = audio_res.0.lock() else {
        return;
    };
    for req in requests.read() {
        let clip = load_or_cache_clip(&mut audio, &req.relative_path, &mut metrics);
        if let Some(clip) = clip {
            if let Some(mgr) = audio.manager.as_mut() {
                if let Err(err) = mgr.play(clip) {
                    metrics.last_error = Some(err.to_string());
                    tracing::warn!(%err, "failed to play clip via kira");
                } else {
                    metrics.sounds_played_total = metrics.sounds_played_total.saturating_add(1);
                }
            } else {
                // Muted/headless still validates decoding via StaticSoundData::from_file.
                metrics.sounds_played_total = metrics.sounds_played_total.saturating_add(1);
            }
        }
    }
    for pcm in pcm_requests.read() {
        if pcm.samples.is_empty() {
            continue;
        }
        let frames: Arc<[Frame]> = pcm
            .samples
            .iter()
            .map(|&s| Frame::from_mono(f32::from(s) / 32768.0))
            .collect();
        let data = StaticSoundData {
            sample_rate: pcm.sample_rate_hz.max(u32::from(AUDIO_SAMPLE_RATE_HZ)),
            frames,
            settings: StaticSoundSettings::new().volume(Decibels(linear_gain_to_db(pcm.gain))),
            slice: None,
        };
        if let Some(mgr) = audio.manager.as_mut() {
            let _ = mgr.play(data);
        }
        metrics.sounds_played_total = metrics.sounds_played_total.saturating_add(1);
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
}
