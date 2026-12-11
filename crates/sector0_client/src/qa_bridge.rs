use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use bevy::camera::RenderTarget;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_client::camera::PlayerCamera;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::local_player::LookOverride;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_network::client::ClientConnection;
use mcrs_minecraft_protocol::WritePacket;
use mcrs_minecraft_protocol_game::serverbound::ServerboundChatCommand;
use serde::{Deserialize, Serialize};

use sector0_protocol::ClientMessage;
use sector0_protocol::messages::{LrfPingMsg, SeatActionKind};

use crate::audio::{AudioMetrics, PlaySoundRequest};
use crate::protocol_bridge::{Sector0ClientWorldState, send_sector0_client_message};
use crate::render::atmosphere::Sector0AtmosphereState;
use crate::render::config::{OpticsMode, Sector0RenderConfig, Sector0ShaderPreset};
use crate::render::decal_pass::Sector0DecalStore;
use crate::render::light_cluster::{DynamicLightInput, MAX_DYNAMIC_LIGHTS, Sector0DynamicLights};
use crate::render::vfx_pass::Sector0VfxPool;
use crate::vehicle::catalog::VehicleSpecCatalog;
use crate::vehicle::control::{
    VehicleControlState, compute_aim_world, pick_entry_seat, pick_next_seat, send_seat_action,
    sync_player_look_to_server,
};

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
    EnterVehicle {
        vehicle_id: u32,
        #[serde(default)]
        seat_id: Option<String>,
    },
    SwitchSeat {
        #[serde(default = "default_seat_step")]
        step: i32,
        #[serde(default)]
        seat_id: Option<String>,
    },
    ExitVehicle,
    VehicleDrive {
        #[serde(default)]
        active: Option<bool>,
        #[serde(default)]
        throttle: Option<f32>,
        #[serde(default)]
        steer: Option<f32>,
        #[serde(default)]
        brake: Option<bool>,
        #[serde(default)]
        fire_primary: Option<bool>,
        #[serde(default)]
        fire_secondary: Option<bool>,
        #[serde(default)]
        optics_1p: Option<bool>,
        #[serde(default)]
        sensor: Option<String>,
        #[serde(default)]
        zoom_idx: Option<u8>,
        #[serde(default)]
        lrf_ping: Option<bool>,
        #[serde(default)]
        view_yaw: Option<f32>,
        #[serde(default)]
        view_pitch: Option<f32>,
    },
    Quit,
}

fn default_seat_step() -> i32 {
    1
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
    seated_vehicle_id: Option<u32>,
    seated_seat_id: Option<String>,
    camera_mode: String,
    first_person_optics: bool,
    zoom_factor: f32,
    speed_kmh: f32,
    gear: i8,
    reload_progress: f32,
    lrf_distance_m: Option<f32>,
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

#[derive(SystemParam)]
struct QaRenderParams<'w> {
    render_cfg: ResMut<'w, Sector0RenderConfig>,
    lights: ResMut<'w, Sector0DynamicLights>,
    decals: ResMut<'w, Sector0DecalStore>,
    vfx: ResMut<'w, Sector0VfxPool>,
    atm: ResMut<'w, Sector0AtmosphereState>,
}

#[allow(clippy::too_many_arguments)]
fn process_qa_requests(
    mut commands: Commands,
    time: Res<Time>,
    mut inbox: ResMut<QaBridgeInbox>,
    world_state: Res<Sector0ClientWorldState>,
    mut render: QaRenderParams,
    mut ctrl: ResMut<VehicleControlState>,
    catalog: Res<VehicleSpecCatalog>,
    audio_metrics: Res<AudioMetrics>,
    mut sound_requests: MessageWriter<PlaySoundRequest>,
    mut connections: Query<&mut ClientConnection>,
    cameras: Query<&RenderTarget, With<PlayerCamera>>,
    player_q: Query<&PhysicsTransform, With<Player>>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    mut exit: MessageWriter<AppExit>,
) {
    let render_cfg = &mut render.render_cfg;
    let lights = &mut render.lights;
    let decals = &mut render.decals;
    let vfx = &mut render.vfx;
    let atm = &mut render.atm;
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
                    seated_vehicle_id: ctrl.seated_vehicle_id,
                    seated_seat_id: ctrl.seated_seat_id.clone(),
                    camera_mode: ctrl.camera_mode.as_str().to_owned(),
                    first_person_optics: ctrl.first_person_optics,
                    zoom_factor: ctrl
                        .seated_vehicle_id
                        .and_then(|vid| world_state.vehicles.get(&vid))
                        .map(|r| ctrl.current_zoom_factor(&catalog, &r.spec_id))
                        .unwrap_or(1.0),
                    speed_kmh: ctrl
                        .seated_vehicle_id
                        .and_then(|vid| world_state.vehicles.get(&vid))
                        .map(|r| r.speed_kmh())
                        .unwrap_or(0.0),
                    gear: ctrl
                        .seated_vehicle_id
                        .and_then(|vid| world_state.vehicles.get(&vid))
                        .map(|r| r.gear)
                        .unwrap_or(0),
                    reload_progress: ctrl
                        .seated_vehicle_id
                        .and_then(|vid| world_state.vehicles.get(&vid))
                        .map(|r| r.reload_progress)
                        .unwrap_or(1.0),
                    lrf_distance_m: ctrl
                        .seated_vehicle_id
                        .and_then(|vid| world_state.vehicles.get(&vid))
                        .and_then(|r| r.lrf_distance_m),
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
                    vfx.spawn_explosion(pos, r, Some(&mut *lights), Some(&mut *decals));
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
                    ctrl.view_yaw_deg = yaw;
                    ctrl.view_pitch_deg = pitch;
                    if let Some(mut conn) = connections.iter_mut().next() {
                        sync_player_look_to_server(&mut conn, yaw, pitch);
                    }
                    r#"{"ok":true}"#.to_owned()
                } else {
                    r#"{"ok":false,"error":"non-finite look"}"#.to_owned()
                }
            }
            QaCommand::EnterVehicle {
                vehicle_id,
                seat_id,
            } => {
                if let Some(mut conn) = connections.iter_mut().next() {
                    if let Some(ptf) = player_q.iter().next() {
                        ctrl.view_yaw_deg = ptf.rotation.yaw();
                        ctrl.view_pitch_deg = ptf.rotation.pitch();
                    }
                    let chosen_seat = seat_id.or_else(|| {
                        world_state.vehicles.get(&vehicle_id).and_then(|rec| {
                            pick_entry_seat(vehicle_id, &rec.spec_id, false, &world_state, &catalog)
                        })
                    });
                    match chosen_seat {
                        Some(seat) => match send_seat_action(
                            &mut conn,
                            &mut ctrl,
                            &world_state,
                            &catalog,
                            SeatActionKind::Enter,
                            vehicle_id,
                            seat.clone(),
                            &mut sound_requests,
                        ) {
                            Ok(()) => serde_json::json!({
                                "ok": true,
                                "vehicle_id": vehicle_id,
                                "seat_id": seat
                            })
                            .to_string(),
                            Err(err) => qa_err(err),
                        },
                        None => qa_err("no available seat on vehicle"),
                    }
                } else {
                    qa_err("not connected")
                }
            }
            QaCommand::SwitchSeat { step, seat_id } => {
                if let Some(mut conn) = connections.iter_mut().next() {
                    let Some(vid) = ctrl.seated_vehicle_id else {
                        let _ = req.reply.send(qa_err("not seated in vehicle"));
                        continue;
                    };
                    let cur_seat = ctrl
                        .seated_seat_id
                        .clone()
                        .unwrap_or_else(|| "driver_main".to_owned());
                    let next_seat = seat_id.or_else(|| {
                        world_state.vehicles.get(&vid).and_then(|rec| {
                            pick_next_seat(
                                vid,
                                &rec.spec_id,
                                &cur_seat,
                                step,
                                &world_state,
                                &catalog,
                            )
                        })
                    });
                    match next_seat {
                        Some(seat) => match send_seat_action(
                            &mut conn,
                            &mut ctrl,
                            &world_state,
                            &catalog,
                            SeatActionKind::SwitchSeat,
                            vid,
                            seat.clone(),
                            &mut sound_requests,
                        ) {
                            Ok(()) => serde_json::json!({
                                "ok": true,
                                "vehicle_id": vid,
                                "seat_id": seat
                            })
                            .to_string(),
                            Err(err) => qa_err(err),
                        },
                        None => qa_err("no other free seat"),
                    }
                } else {
                    qa_err("not connected")
                }
            }
            QaCommand::ExitVehicle => {
                if let Some(mut conn) = connections.iter_mut().next() {
                    if let (Some(vid), Some(seat)) =
                        (ctrl.seated_vehicle_id, ctrl.seated_seat_id.clone())
                    {
                        match send_seat_action(
                            &mut conn,
                            &mut ctrl,
                            &world_state,
                            &catalog,
                            SeatActionKind::Exit,
                            vid,
                            seat,
                            &mut sound_requests,
                        ) {
                            Ok(()) => r#"{"ok":true}"#.to_owned(),
                            Err(err) => qa_err(err),
                        }
                    } else {
                        qa_err("not seated")
                    }
                } else {
                    qa_err("not connected")
                }
            }
            QaCommand::VehicleDrive {
                active,
                throttle,
                steer,
                brake,
                fire_primary,
                fire_secondary,
                optics_1p,
                sensor,
                zoom_idx,
                lrf_ping,
                view_yaw,
                view_pitch,
            } => {
                if let Some(a) = active {
                    ctrl.qa_drive.active = a;
                }
                if let Some(t) = throttle
                    && t.is_finite()
                {
                    ctrl.qa_drive.throttle = t.clamp(-1.0, 1.0);
                    ctrl.qa_drive.active = true;
                }
                if let Some(s) = steer
                    && s.is_finite()
                {
                    ctrl.qa_drive.steer = s.clamp(-1.0, 1.0);
                    ctrl.qa_drive.active = true;
                }
                if let Some(b) = brake {
                    ctrl.qa_drive.brake = b;
                    ctrl.qa_drive.active = true;
                }
                if let Some(fp) = fire_primary {
                    ctrl.qa_drive.fire_primary = fp;
                    ctrl.qa_drive.active = true;
                }
                if let Some(fs) = fire_secondary {
                    ctrl.qa_drive.fire_secondary = fs;
                    ctrl.qa_drive.active = true;
                }
                if let Some(o1p) = optics_1p {
                    ctrl.first_person_optics = o1p;
                    if !o1p {
                        ctrl.sensor_mode = OpticsMode::None;
                    }
                }
                if let Some(sm) = sensor
                    && let Some(parsed) = OpticsMode::parse(&sm)
                {
                    ctrl.sensor_mode = parsed;
                }
                if let Some(z) = zoom_idx {
                    ctrl.zoom_index = z;
                }
                if let Some(y) = view_yaw
                    && y.is_finite()
                {
                    ctrl.view_yaw_deg = y;
                }
                if let Some(p) = view_pitch
                    && p.is_finite()
                {
                    ctrl.view_pitch_deg = p.clamp(-85.0, 85.0);
                }
                if lrf_ping == Some(true)
                    && let (Some(vid), Some(mut conn)) =
                        (ctrl.seated_vehicle_id, connections.iter_mut().next())
                {
                    let live_aim = world_state
                        .vehicles
                        .get(&vid)
                        .map(|rec| {
                            compute_aim_world(rec, &ctrl, columns.as_deref(), blocks.as_deref())
                        })
                        .unwrap_or(ctrl.last_aim_world);
                    let _ = send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::LrfPing(LrfPingMsg {
                            vehicle_id: vid,
                            aim_world: live_aim,
                        }),
                    );
                }
                r#"{"ok":true}"#.to_owned()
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
