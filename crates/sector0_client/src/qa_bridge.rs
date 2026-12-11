use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use bevy::camera::RenderTarget;
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use mcrs_minecraft_client::camera::PlayerCamera;
use mcrs_minecraft_client_world::local_player::LookOverride;
use mcrs_minecraft_network::client::ClientConnection;
use mcrs_minecraft_protocol::WritePacket;
use mcrs_minecraft_protocol_game::serverbound::ServerboundChatCommand;
use serde::{Deserialize, Serialize};

use crate::audio::{AudioMetrics, PlaySoundRequest};
use crate::protocol_bridge::Sector0ClientWorldState;
use crate::render::atmosphere::Sector0AtmosphereState;
use crate::render::config::{OpticsMode, Sector0RenderConfig, Sector0ShaderPreset};
use crate::render::decal_pass::Sector0DecalStore;
use crate::render::light_cluster::{DynamicLightInput, MAX_DYNAMIC_LIGHTS, Sector0DynamicLights};
use crate::render::vfx_pass::Sector0VfxPool;

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum QaCommand {
    State,
    Command {
        cmd: String,
    },
    Screenshot {
        path: String,
    },
    PlaySound {
        #[serde(default = "default_sound")]
        sound: String,
    },
    SetPreset {
        preset: String,
    },
    SetOptics {
        optics: String,
    },
    SetStatusFx {
        #[serde(default)]
        concussion: Option<f32>,
        #[serde(default)]
        medical_desat: Option<f32>,
        #[serde(default)]
        uav_signal: Option<f32>,
    },
    ForceHeadlights {
        enabled: bool,
    },
    SpawnTestLights {
        pos: [f64; 3],
        #[serde(default = "default_light_count")]
        count: usize,
        #[serde(default = "default_light_radius")]
        radius: f32,
    },
    ClearTestLights,
    TriggerBlast {
        pos: [f64; 3],
        #[serde(default = "default_blast_radius")]
        radius: f32,
    },
    Look {
        yaw: f32,
        pitch: f32,
    },
    Quit,
}

fn default_sound() -> String {
    "abrams/cannon_120mm_ext.ogg".to_owned()
}
fn default_light_count() -> usize {
    12
}
fn default_light_radius() -> f32 {
    16.0
}
fn default_blast_radius() -> f32 {
    4.5
}

fn qa_err(msg: impl ToString) -> String {
    serde_json::json!({ "ok": false, "error": msg.to_string() }).to_string()
}

#[derive(Serialize)]
struct QaVehicleSummary {
    vehicle_id: u32,
    spec_id: String,
    pos: [f64; 3],
    yaw_rad: f32,
    turret_yaw_rad: f32,
    turret_pitch_rad: f32,
    last_tick: u32,
}

#[derive(Serialize)]
struct QaStateResponse {
    ok: bool,
    connected: bool,
    frames_rendered: u64,
    avg_frame_ms: f32,
    fps_estimate: f32,
    sector0_packets_total: u64,
    sector0_decode_errors: u64,
    vehicle_states_received: u64,
    last_message_kind: String,
    vehicles: Vec<QaVehicleSummary>,
    preset: String,
    optics: String,
    active_particles: usize,
    active_decals: usize,
    active_test_lights: usize,
    headlights_forced: bool,
    audio_backend_ready: bool,
    sounds_played_total: u64,
    cached_clips: usize,
}

struct PendingQaRequest {
    cmd: QaCommand,
    reply: Sender<String>,
}

#[derive(Resource)]
struct QaBridgeInbox {
    rx: Arc<Mutex<Receiver<PendingQaRequest>>>,
    frames_rendered: u64,
    ema_frame_ms: f32,
}

pub struct Sector0QaBridgePlugin {
    pub port: u16,
}

impl Plugin for Sector0QaBridgePlugin {
    fn build(&self, app: &mut App) {
        let (tx, rx) = mpsc::channel::<PendingQaRequest>();
        let port = self.port;
        match TcpListener::bind(("127.0.0.1", port)) {
            Ok(listener) => {
                tracing::info!(port, "sector0_client QA TCP bridge listening on 127.0.0.1");
                thread::spawn(move || {
                    for stream in listener.incoming().flatten() {
                        let tx = tx.clone();
                        thread::spawn(move || {
                            let Ok(mut writer) = stream.try_clone() else {
                                return;
                            };
                            let reader = BufReader::new(stream);
                            for line in reader.lines().map_while(Result::ok) {
                                let trimmed = line.trim();
                                if trimmed.is_empty() {
                                    continue;
                                }
                                let parsed: Result<QaCommand, _> = serde_json::from_str(trimmed);
                                let response = match parsed {
                                    Ok(cmd) => {
                                        let (reply_tx, reply_rx) = mpsc::channel();
                                        if tx
                                            .send(PendingQaRequest {
                                                cmd,
                                                reply: reply_tx,
                                            })
                                            .is_ok()
                                        {
                                            reply_rx.recv().unwrap_or_else(|_| {
                                                r#"{"ok":false,"error":"channel closed"}"#
                                                    .to_owned()
                                            })
                                        } else {
                                            r#"{"ok":false,"error":"client exiting"}"#.to_owned()
                                        }
                                    }
                                    Err(err) => qa_err(err),
                                };
                                let _ = writeln!(writer, "{response}");
                                let _ = writer.flush();
                            }
                        });
                    }
                });
            }
            Err(err) => {
                tracing::warn!(port, %err, "failed to bind QA TCP bridge");
            }
        }

        app.insert_resource(QaBridgeInbox {
            rx: Arc::new(Mutex::new(rx)),
            frames_rendered: 0,
            ema_frame_ms: 16.67,
        })
        .add_systems(Update, process_qa_requests);
    }
}

#[allow(clippy::too_many_arguments)]
fn process_qa_requests(
    mut commands: Commands,
    time: Res<Time>,
    mut inbox: ResMut<QaBridgeInbox>,
    world_state: Res<Sector0ClientWorldState>,
    mut render_cfg: ResMut<Sector0RenderConfig>,
    mut lights: ResMut<Sector0DynamicLights>,
    mut decals: ResMut<Sector0DecalStore>,
    mut vfx: ResMut<Sector0VfxPool>,
    mut atm: ResMut<Sector0AtmosphereState>,
    audio_metrics: Res<AudioMetrics>,
    mut sound_requests: MessageWriter<PlaySoundRequest>,
    mut connections: Query<&mut ClientConnection>,
    cameras: Query<&RenderTarget, With<PlayerCamera>>,
    mut exit: MessageWriter<AppExit>,
) {
    inbox.frames_rendered = inbox.frames_rendered.saturating_add(1);
    let dt_ms = time.delta_secs() * 1000.0;
    if dt_ms.is_finite() && dt_ms > 0.0 && dt_ms < 500.0 {
        inbox.ema_frame_ms = inbox.ema_frame_ms * 0.9 + dt_ms * 0.1;
    }

    let pending: Vec<PendingQaRequest> = match inbox.rx.lock() {
        Ok(guard) => guard.try_iter().collect(),
        Err(_) => return,
    };

    for req in pending {
        let reply = match req.cmd {
            QaCommand::State => {
                let vehicles: Vec<QaVehicleSummary> = world_state
                    .vehicles
                    .values()
                    .map(|v| QaVehicleSummary {
                        vehicle_id: v.vehicle_id,
                        spec_id: v.spec_id.clone(),
                        pos: v.pos,
                        yaw_rad: v.yaw_rad,
                        turret_yaw_rad: v.turret_yaw_rad,
                        turret_pitch_rad: v.turret_pitch_rad,
                        last_tick: v.last_tick,
                    })
                    .collect();
                let fps = if inbox.ema_frame_ms > 0.01 {
                    1000.0 / inbox.ema_frame_ms
                } else {
                    0.0
                };
                let resp = QaStateResponse {
                    ok: true,
                    connected: !connections.is_empty(),
                    frames_rendered: inbox.frames_rendered,
                    avg_frame_ms: inbox.ema_frame_ms,
                    fps_estimate: fps,
                    sector0_packets_total: world_state.received_packets_total,
                    sector0_decode_errors: world_state.decode_errors_total,
                    vehicle_states_received: world_state.vehicle_states_received,
                    last_message_kind: world_state.last_message_kind.clone(),
                    vehicles,
                    preset: render_cfg.preset.as_str().to_owned(),
                    optics: render_cfg.optics.as_str().to_owned(),
                    active_particles: vfx.particles.len(),
                    active_decals: decals.decals.len(),
                    active_test_lights: lights.test_lights.len(),
                    headlights_forced: lights.force_vehicle_headlights,
                    audio_backend_ready: audio_metrics.backend_ready,
                    sounds_played_total: audio_metrics.sounds_played_total,
                    cached_clips: audio_metrics.cached_clips,
                };
                serde_json::to_string(&resp)
                    .unwrap_or_else(|_| r#"{"ok":false,"error":"serialize"}"#.to_owned())
            }
            QaCommand::Command { cmd } => {
                let clean = cmd.trim_start_matches('/').to_owned();
                if let Some(mut conn) = connections.iter_mut().next() {
                    let pkt = ServerboundChatCommand {
                        command: clean.as_str().into(),
                    };
                    match conn.write_packet_fallible(&pkt) {
                        Ok(()) => r#"{"ok":true}"#.to_owned(),
                        Err(err) => qa_err(err),
                    }
                } else {
                    r#"{"ok":false,"error":"not connected"}"#.to_owned()
                }
            }
            QaCommand::Screenshot { path } => {
                let target_path = PathBuf::from(&path);
                if let Some(parent) = target_path.parent()
                    && !parent.as_os_str().is_empty()
                {
                    let _ = std::fs::create_dir_all(parent);
                }
                let mut entity = match cameras.iter().next() {
                    Some(RenderTarget::Image(img)) => {
                        commands.spawn(Screenshot::image(img.handle.clone()))
                    }
                    _ => commands.spawn(Screenshot::primary_window()),
                };
                entity.observe(save_to_disk(target_path));
                format!(r#"{{"ok":true,"path":{}}}"#, serde_json::json!(path))
            }
            QaCommand::PlaySound { sound } => {
                sound_requests.write(PlaySoundRequest {
                    relative_path: sound,
                });
                r#"{"ok":true}"#.to_owned()
            }
            QaCommand::SetPreset { preset } => match Sector0ShaderPreset::parse(&preset) {
                Some(p) => {
                    render_cfg.preset = p;
                    format!(r#"{{"ok":true,"preset":"{}"}}"#, p.as_str())
                }
                None => qa_err(format!("unknown preset {preset}")),
            },
            QaCommand::SetOptics { optics } => match OpticsMode::parse(&optics) {
                Some(o) => {
                    render_cfg.optics = o;
                    format!(r#"{{"ok":true,"optics":"{}"}}"#, o.as_str())
                }
                None => qa_err(format!("unknown optics {optics}")),
            },
            QaCommand::SetStatusFx {
                concussion,
                medical_desat,
                uav_signal,
            } => {
                if let Some(v) = concussion {
                    render_cfg.concussion_strength = v;
                }
                if let Some(v) = medical_desat {
                    render_cfg.medical_desat = v;
                }
                if let Some(v) = uav_signal {
                    render_cfg.uav_signal_noise = v;
                }
                render_cfg.sanitize();
                r#"{"ok":true}"#.to_owned()
            }
            QaCommand::ForceHeadlights { enabled } => {
                lights.force_vehicle_headlights = enabled;
                r#"{"ok":true}"#.to_owned()
            }
            QaCommand::SpawnTestLights { pos, count, radius } => {
                if !pos.iter().all(|v| v.is_finite()) || !radius.is_finite() {
                    qa_err("non-finite light parameters")
                } else {
                    let n = count.clamp(1, 200);
                    let r = radius.clamp(2.0, 60.0);
                    for i in 0..n {
                        if lights.test_lights.len() >= MAX_DYNAMIC_LIGHTS {
                            break;
                        }
                        let angle = (i as f64 / n as f64) * std::f64::consts::TAU;
                        let ring_r = 4.0 + (i % 4) as f64 * 2.5;
                        let p = [
                            pos[0] + angle.cos() * ring_r,
                            pos[1] + 1.8,
                            pos[2] + angle.sin() * ring_r,
                        ];
                        let color = match i % 3 {
                            0 => [1.0, 0.55, 0.20],
                            1 => [0.25, 0.72, 1.0],
                            _ => [1.0, 0.92, 0.65],
                        };
                        lights
                            .test_lights
                            .push(DynamicLightInput::point(p, r, color, 4.5));
                    }
                    format!(
                        r#"{{"ok":true,"total_test_lights":{}}}"#,
                        lights.test_lights.len()
                    )
                }
            }
            QaCommand::ClearTestLights => {
                lights.test_lights.clear();
                r#"{"ok":true}"#.to_owned()
            }
            QaCommand::TriggerBlast { pos, radius } => {
                if !pos.iter().all(|v| v.is_finite()) || !radius.is_finite() {
                    qa_err("non-finite blast parameters")
                } else {
                    let r = radius.clamp(0.5, 40.0);
                    vfx.spawn_explosion(pos, r, Some(&mut lights), Some(&mut decals));
                    atm.push_shock_ring(pos, r * 2.5);
                    format!(
                        r#"{{"ok":true,"particles":{},"decals":{}}}"#,
                        vfx.particles.len(),
                        decals.decals.len()
                    )
                }
            }
            QaCommand::Look { yaw, pitch } => {
                if yaw.is_finite() && pitch.is_finite() {
                    commands.insert_resource(LookOverride { yaw, pitch });
                    r#"{"ok":true}"#.to_owned()
                } else {
                    r#"{"ok":false,"error":"non-finite look"}"#.to_owned()
                }
            }
            QaCommand::Quit => {
                exit.write(AppExit::Success);
                r#"{"ok":true}"#.to_owned()
            }
        };
        let _ = req.reply.send(reply);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_qa_graphics_commands() {
        let cases = [
            r#"{"op":"set_preset","preset":"high"}"#,
            r#"{"op":"set_optics","optics":"flir_whot"}"#,
            r#"{"op":"force_headlights","enabled":true}"#,
            r#"{"op":"spawn_test_lights","pos":[0.0,-59.0,8.0],"count":48}"#,
            r#"{"op":"trigger_blast","pos":[0.0,-60.0,6.0],"radius":5.0}"#,
            r#"{"op":"set_status_fx","concussion":0.5,"medical_desat":0.3,"uav_signal":0.2}"#,
        ];
        for raw in cases {
            let parsed: Result<QaCommand, _> = serde_json::from_str(raw);
            assert!(parsed.is_ok(), "failed to parse {raw}: {parsed:?}");
        }
    }

    #[test]
    fn qa_err_escapes_quotes_and_newlines() {
        let raw = qa_err("bad \"quote\"\nline2");
        let parsed: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
        assert_eq!(parsed["ok"], false);
        assert_eq!(parsed["error"], "bad \"quote\"\nline2");
    }
}
