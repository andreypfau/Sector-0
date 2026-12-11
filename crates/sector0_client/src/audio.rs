use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use bevy::prelude::*;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use kira::{AudioManager, AudioManagerSettings, Decibels, DefaultBackend, PlaybackRate, Tween};
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use sector0_data::vehicle::{ChassisKind, EngineKind};
use sector0_protocol::ServerMessage;
use sector0_protocol::messages::{
    ImpactKind, VOCAL_EXERTION_BREATH, VOCAL_JUMP_EFFORT, VOCAL_PAIN_BLEED_WEAK, VOCAL_PAIN_BURN,
    VOCAL_PAIN_FRACTURE, VOCAL_PAIN_SHARP_HIT, VOCAL_PAIN_STOMACH_NAUSEA, VehicleCueKind,
};

use crate::protocol_bridge::{Sector0ClientWorldState, Sector0ServerEvent};
use crate::vehicle::catalog::VehicleSpecCatalog;
use crate::vehicle::control::VehicleControlState;

#[derive(Message, Clone, Debug)]
pub struct PlaySoundRequest {
    /// Relative path under `sounds/`, e.g. `"abrams/cannon_120mm_ext.ogg"`.
    pub relative_path: String,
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

#[derive(Resource)]
struct KiraAudioState(Mutex<KiraAudioInner>);

struct KiraAudioInner {
    manager: Option<AudioManager<DefaultBackend>>,
    sounds_root: PathBuf,
    cache: HashMap<String, StaticSoundData>,
    local_loops: Option<VehicleLoopHandles>,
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
            .init_resource::<VehicleAudioWatch>()
            .insert_resource(metrics)
            .insert_resource(KiraAudioState(Mutex::new(KiraAudioInner {
                manager,
                sounds_root: self.sounds_root.clone(),
                cache: HashMap::new(),
                local_loops: None,
            })))
            .add_systems(
                Update,
                (
                    trigger_server_sounds,
                    watch_local_vehicle_audio,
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
    joined: Query<&JoinedGame>,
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
            ServerMessage::VehicleCue(cue) => {
                let path = match cue.kind {
                    VehicleCueKind::BarrelBlockThud => Some("abrams/barrel_thud.ogg"),
                    VehicleCueKind::TrackSnap => Some("abrams/track_snap.ogg"),
                    VehicleCueKind::EraDetonate => Some("abrams/era_detonate.ogg"),
                    VehicleCueKind::CookoffPop => Some("abrams/cookoff_pop.ogg"),
                    VehicleCueKind::ConcussionNonPen if seated_vid == Some(cue.vehicle_id) => {
                        Some("abrams/concussion_ring.ogg")
                    }
                    _ => None,
                };
                if let Some(p) = path {
                    requests.write(PlaySoundRequest {
                        relative_path: p.to_owned(),
                    });
                }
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
            requests.write(PlaySoundRequest {
                relative_path: "abrams/reload_lock.ogg".to_owned(),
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

fn drain_sound_requests(
    mut requests: MessageReader<PlaySoundRequest>,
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
    fn linear_gain_to_db_clamps_safely() {
        assert_eq!(linear_gain_to_db(0.0), -60.0);
        assert_eq!(linear_gain_to_db(f32::NAN), -60.0);
        assert!(linear_gain_to_db(1.0).abs() < 0.01);
        assert!(linear_gain_to_db(0.5) < -5.5 && linear_gain_to_db(0.5) > -6.5);
    }
}
