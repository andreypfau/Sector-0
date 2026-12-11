use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use bevy::prelude::*;
use kira::sound::static_sound::StaticSoundData;
use kira::{AudioManager, AudioManagerSettings, DefaultBackend};
use sector0_protocol::ServerMessage;

use crate::protocol_bridge::Sector0ServerEvent;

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
    pub last_error: Option<String>,
}

#[derive(Resource)]
struct KiraAudioState(Mutex<KiraAudioInner>);

struct KiraAudioInner {
    manager: Option<AudioManager<DefaultBackend>>,
    sounds_root: PathBuf,
    cache: HashMap<String, StaticSoundData>,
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
            .insert_resource(metrics)
            .insert_resource(KiraAudioState(Mutex::new(KiraAudioInner {
                manager,
                sounds_root: self.sounds_root.clone(),
                cache: HashMap::new(),
            })))
            .add_systems(
                Update,
                (trigger_server_sounds, drain_sound_requests).chain(),
            );
    }
}

fn trigger_server_sounds(
    mut events: MessageReader<Sector0ServerEvent>,
    mut requests: MessageWriter<PlaySoundRequest>,
) {
    for ev in events.read() {
        if matches!(ev.message, ServerMessage::ProjectileSpawn(_)) {
            requests.write(PlaySoundRequest {
                relative_path: "abrams/cannon_120mm_ext.ogg".to_owned(),
            });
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
        let path = resolve_sound_path(&audio.sounds_root, &req.relative_path);
        let clip = if let Some(cached) = audio.cache.get(&req.relative_path) {
            Some(cached.clone())
        } else {
            match StaticSoundData::from_file(&path) {
                Ok(data) => {
                    audio.cache.insert(req.relative_path.clone(), data.clone());
                    metrics.cached_clips = audio.cache.len();
                    Some(data)
                }
                Err(err) => {
                    metrics.last_error = Some(format!("{}: {err}", path.display()));
                    tracing::warn!(path = %path.display(), %err, "failed to load ogg clip");
                    None
                }
            }
        };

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
}
