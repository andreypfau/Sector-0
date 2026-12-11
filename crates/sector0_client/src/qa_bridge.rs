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
use crate::post_process::Sector0PostSettings;
use crate::protocol_bridge::Sector0ClientWorldState;

#[derive(Deserialize)]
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
    SetPostFx {
        enabled: bool,
        #[serde(default)]
        concussion: Option<f32>,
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
    post_fx_enabled: bool,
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
                                    Err(err) => {
                                        format!(r#"{{"ok":false,"error":"{err}"}}"#)
                                    }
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
    mut post_fx: ResMut<Sector0PostSettings>,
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
                    post_fx_enabled: post_fx.enabled,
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
                        Err(err) => format!(r#"{{"ok":false,"error":"{err}"}}"#),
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
            QaCommand::SetPostFx {
                enabled,
                concussion,
            } => {
                post_fx.enabled = enabled;
                if let Some(c) = concussion
                    && c.is_finite()
                {
                    post_fx.concussion_strength = c.clamp(0.0, 1.0);
                }
                r#"{"ok":true}"#.to_owned()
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
