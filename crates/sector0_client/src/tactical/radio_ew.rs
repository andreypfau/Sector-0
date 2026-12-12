use std::net::{IpAddr, Ipv4Addr, UdpSocket};

use bevy::ecs::system::SystemParam;
use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use glam::DVec3;
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_client_world::screen::Screen;
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_gui_screen::ScreenStack;
use mcrs_minecraft_network::client::ClientConnection;
use sector0_protocol::ClientMessage;
use sector0_protocol::limits::{RADIO_FREQ_MAX_KHZ, RADIO_FREQ_MIN_KHZ};
use sector0_protocol::messages::{
    EwJammerConfigMsg, EwJammerMountActionMsg, JammedBand, RadioDeviceControlMsg, RadioPttStateMsg,
    RadioSpectrumSnapshotMsg, RadioUdpAuthRequestMsg, SpectrumPeak,
};
use sector0_radio::udp_wire::{UdpAudioPacket, encode_udp};
use sector0_radio::{AUDIO_SAMPLE_RATE_HZ, MAX_UDP_AUDIO_PACKET, ReceiverKind, UdpPacketKind};

use crate::audio::{PlayPcmFrameRequest, PlaySoundRequest, decode_udp_radio_rx_frame};
use crate::infantry::state::InfantryControlState;
use crate::protocol_bridge::{Sector0ClientWorldState, send_sector0_client_message};
use crate::tactical::artillery::ArtilleryMapState;
use crate::tactical::gear_ui::GearUiState;
use crate::tactical::uav::UavControlState;
use crate::vehicle::control::{VehicleControlState, mc_look_dir};

#[derive(SystemParam)]
pub struct RadioUiGuard<'w> {
    screens: Option<Res<'w, ScreenStack>>,
    screen_state: Option<Res<'w, Screen>>,
    vehicle_ctrl: Res<'w, VehicleControlState>,
    uav: Res<'w, UavControlState>,
    arty: Res<'w, ArtilleryMapState>,
    gear_ui: Res<'w, GearUiState>,
    inf: Res<'w, InfantryControlState>,
}

/// Server IP address stored by `main.rs` so Radio UDP keepalives work against remote hosts.
#[derive(Resource, Clone, Copy, Debug)]
pub struct Sector0ServerIp(pub IpAddr);

impl Default for Sector0ServerIp {
    fn default() -> Self {
        Self(IpAddr::V4(Ipv4Addr::LOCALHOST))
    }
}

#[derive(Clone, Debug, Default)]
pub struct QaRadioEwPreview {
    pub spectrum: Option<RadioSpectrumSnapshotMsg>,
}

#[derive(Resource, Debug)]
pub struct RadioEwState {
    pub radio_panel_open: bool,
    pub ew_panel_open: bool,
    pub handheld_power: bool,
    pub handheld_freq_khz: u32,
    pub handheld_vol_01: f32,
    pub handheld_squelch: bool,
    pub ptt_active: bool,
    pub ew_active: bool,
    /// `0=UavOnly, 1=RadioNarrow (1 MHz), 2=RadioWide (24 MHz)`.
    pub ew_jam_mode: u8,
    pub ew_center_freq_khz: u32,
    pub ew_bandwidth_khz: u16,
    pub udp_auth_sent: bool,
    pub udp_keepalive_s: f32,
    pub udp_seq: u32,
    udp_socket: Option<UdpSocket>,
    pub qa: QaRadioEwPreview,
}

impl Default for RadioEwState {
    fn default() -> Self {
        Self {
            radio_panel_open: false,
            ew_panel_open: false,
            handheld_power: true,
            handheld_freq_khz: 88_000,
            handheld_vol_01: 0.75,
            handheld_squelch: true,
            ptt_active: false,
            ew_active: false,
            ew_jam_mode: 1,
            ew_center_freq_khz: 88_000,
            ew_bandwidth_khz: 1_000,
            udp_auth_sent: false,
            udp_keepalive_s: 0.0,
            udp_seq: 0,
            udp_socket: None,
            qa: QaRadioEwPreview::default(),
        }
    }
}

#[must_use]
pub fn clamp_radio_freq_khz(freq_khz: u32) -> u32 {
    freq_khz.clamp(RADIO_FREQ_MIN_KHZ, RADIO_FREQ_MAX_KHZ)
}

#[must_use]
pub fn ew_bandwidth_for_mode(jam_mode: u8) -> u16 {
    match jam_mode {
        2 => 24_000,
        _ => 1_000,
    }
}

#[must_use]
pub fn ew_mode_label(jam_mode: u8) -> &'static str {
    match jam_mode {
        0 => "UAV BAND",
        1 => "RF NARROW 1MHZ",
        _ => "RF WIDE 24MHZ",
    }
}

/// Deterministic QA RF spectrum preview with live signals + active EW jamming curtain.
#[must_use]
pub fn sample_qa_radio_spectrum(center_khz: u32, ew_active: bool) -> RadioSpectrumSnapshotMsg {
    RadioSpectrumSnapshotMsg {
        device_kind: 2,
        signal_q: if ew_active { 0.32 } else { 0.88 },
        detune_01: 0.04,
        jammer_01: if ew_active { 0.85 } else { 0.0 },
        rx_kind: 2,
        peaks: vec![
            SpectrumPeak {
                freq_khz: 48_500,
                strength_u8: 185,
                kind: 1,
            },
            SpectrumPeak {
                freq_khz: 72_250,
                strength_u8: 220,
                kind: 2,
            },
            SpectrumPeak {
                freq_khz: 88_000,
                strength_u8: 245,
                kind: 2,
            },
            SpectrumPeak {
                freq_khz: 96_400,
                strength_u8: 140,
                kind: 1,
            },
        ],
        jammed_bands: if ew_active {
            vec![JammedBand {
                center_khz,
                half_bw_khz: 6_000,
                intensity_u8: 220,
            }]
        } else {
            vec![]
        },
    }
}

#[allow(clippy::too_many_arguments)]
pub fn poll_radio_ew_controls(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut wheel: MessageReader<MouseWheel>,
    window_q: Query<&Window, With<PrimaryWindow>>,
    guard: RadioUiGuard,
    world_state: Res<Sector0ClientWorldState>,
    player_q: Query<&PhysicsTransform, With<Player>>,
    joined: Query<&JoinedGame>,
    server_ip: Option<Res<Sector0ServerIp>>,
    mut connections: Query<&mut ClientConnection>,
    mut radio: ResMut<RadioEwState>,
    mut sound_requests: MessageWriter<PlaySoundRequest>,
    mut pcm_requests: MessageWriter<PlayPcmFrameRequest>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.25);
    let wheel_y: f32 = wheel.read().map(|e| e.y).sum();
    let local_id = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());

    // Sync authoritative handheld radio & carried EW jammer state when not actively editing panels.
    if let Some(ref rs) = world_state.radio_state
        && !radio.radio_panel_open
    {
        radio.handheld_power = rs.handheld_power;
        radio.handheld_freq_khz = clamp_radio_freq_khz(rs.handheld_freq_khz);
        radio.handheld_vol_01 = rs.handheld_vol.clamp(0.0, 1.0);
        radio.handheld_squelch = rs.handheld_squelch;
    }
    if !radio.ew_panel_open
        && let Some(pid) = local_id
        && let Some(j) = world_state
            .ew_jammers
            .values()
            .find(|e| e.owner_entity_id == pid && e.placement_mode == 0)
    {
        radio.ew_active = j.active;
        radio.ew_jam_mode = j.jam_mode;
        radio.ew_center_freq_khz = clamp_radio_freq_khz(j.center_freq_khz);
    }

    // Request UDP voice session once Play-state `JoinedGame` exists; only latch on `Ok(())`.
    if local_id.is_some()
        && !radio.udp_auth_sent
        && let Some(mut conn) = connections.iter_mut().next()
        && send_sector0_client_message(
            &mut conn,
            &ClientMessage::RadioUdpAuthRequest(RadioUdpAuthRequestMsg {
                client_nonce: 0x5E04_0001,
            }),
        )
        .is_ok()
    {
        radio.udp_auth_sent = true;
    }
    let ip = server_ip
        .map(|s| s.0)
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    tick_radio_udp_keepalive(dt, ip, &world_state, &mut radio);
    drain_radio_udp_rx(&mut radio, &mut pcm_requests);

    let screen_open = guard.screens.as_ref().is_some_and(|s| !s.is_empty())
        || guard
            .screen_state
            .as_deref()
            .is_some_and(|s| *s != Screen::None);
    if screen_open
        || guard.uav.is_live_feed()
        || guard.uav.tablet_open
        || guard.uav.launcher_panel_open
        || guard.arty.open
        || guard.gear_ui.is_open()
        || guard.inf.med_inspect_open
    {
        return;
    }

    // Push-To-Talk (`LeftAlt`).
    let want_ptt = keys.pressed(KeyCode::AltLeft) && radio.handheld_power;
    if want_ptt != radio.ptt_active {
        radio.ptt_active = want_ptt;
        if let Some(mut conn) = connections.iter_mut().next() {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::RadioPttState(RadioPttStateMsg {
                    transmitting: want_ptt,
                }),
            );
        }
        sound_requests.write(PlaySoundRequest {
            relative_path: if want_ptt {
                "radio/ptt_click_in.ogg".to_owned()
            } else {
                "radio/ptt_click_out.ogg".to_owned()
            },
        });
    }

    // Quick-toggle carried EW Jammer (`;`, on foot only — avoids double-toggling server state).
    if keys.just_pressed(KeyCode::Semicolon) && !guard.vehicle_ctrl.is_seated() {
        radio.ew_active = !radio.ew_active;
        if let Some(mut conn) = connections.iter_mut().next()
            && let Some(ptf) = player_q.iter().next()
        {
            let look = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch());
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
                    action: 3,
                    target_jammer_id: 0,
                    vehicle_id: 0,
                    eye_pos: [
                        ptf.translation.x,
                        ptf.translation.y + 1.62,
                        ptf.translation.z,
                    ],
                    look_dir: [look.x, look.y, look.z],
                }),
            );
        }
        sound_requests.write(PlaySoundRequest {
            relative_path: "radio/toggle_clunk.ogg".to_owned(),
        });
    }

    // On-foot EW Jammer mount / ground-place / pickup (`Shift+F` so it never steals normal keys).
    if !guard.vehicle_ctrl.is_seated()
        && !radio.radio_panel_open
        && !radio.ew_panel_open
        && keys.just_pressed(KeyCode::KeyF)
        && (keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight))
        && let Some(ptf) = player_q.iter().next()
        && let Some(mut conn) = connections.iter_mut().next()
    {
        let eye = DVec3::new(
            ptf.translation.x,
            ptf.translation.y + 1.62,
            ptf.translation.z,
        );
        let look = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch()).normalize_or_zero();
        let aimed_jammer = world_state
            .ew_jammers
            .values()
            .filter(|j| j.placement_mode != 0)
            .filter_map(|j| {
                let jp = DVec3::from_array(j.pos);
                let d = eye.distance(jp);
                let dot = look.dot((jp - eye).as_vec3().normalize_or_zero());
                (d <= 5.5 && dot > 0.72).then_some((j.jammer_id, d))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let aimed_veh = world_state
            .vehicles
            .values()
            .filter_map(|v| {
                let vp = DVec3::from_array(v.pos) + DVec3::Y * 1.4;
                let d = eye.distance(vp);
                let dot = look.dot((vp - eye).as_vec3().normalize_or_zero());
                (d <= 6.0 && dot > 0.65).then_some((v.vehicle_id, d))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let (action, target_jammer_id, vehicle_id) = if let Some((jid, _)) = aimed_jammer {
            (2, jid, 0) // Pickup
        } else if let Some((vid, _)) = aimed_veh {
            (0, 0, vid) // MountVehicle
        } else {
            (1, 0, 0) // PlaceGround
        };
        let _ = send_sector0_client_message(
            &mut conn,
            &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
                action,
                target_jammer_id,
                vehicle_id,
                eye_pos: [eye.x, eye.y, eye.z],
                look_dir: [look.x, look.y, look.z],
            }),
        );
        sound_requests.write(PlaySoundRequest {
            relative_path: "ew/mag_clamp.ogg".to_owned(),
        });
    }

    // Open/close Radio panel (`F6`) and EW Jammer panel (`F7`).
    if keys.just_pressed(KeyCode::F6) {
        radio.radio_panel_open = !radio.radio_panel_open;
        if radio.radio_panel_open {
            radio.ew_panel_open = false;
        }
        sound_requests.write(PlaySoundRequest {
            relative_path: "radio/button_press.ogg".to_owned(),
        });
        return;
    }
    if keys.just_pressed(KeyCode::F7) {
        radio.ew_panel_open = !radio.ew_panel_open;
        if radio.ew_panel_open {
            radio.radio_panel_open = false;
        }
        sound_requests.write(PlaySoundRequest {
            relative_path: "radio/button_press.ogg".to_owned(),
        });
        return;
    }

    if !radio.radio_panel_open && !radio.ew_panel_open {
        return;
    }

    if keys.just_pressed(KeyCode::Escape) {
        radio.radio_panel_open = false;
        radio.ew_panel_open = false;
        return;
    }

    let step_khz: i32 = if keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight) {
        1_000
    } else {
        100
    };
    let wheel_delta = if wheel_y.abs() > 0.01 {
        if wheel_y > 0.0 { step_khz } else { -step_khz }
    } else {
        0
    };
    let freq_delta = if keys.just_pressed(KeyCode::ArrowRight) {
        step_khz
    } else if keys.just_pressed(KeyCode::ArrowLeft) {
        -step_khz
    } else {
        wheel_delta
    };
    let (win_w, win_h, cursor_px) = window_q
        .iter()
        .next()
        .map(|w| {
            (
                w.physical_width() as f32,
                w.physical_height() as f32,
                w.physical_cursor_position(),
            )
        })
        .unwrap_or((1280.0, 720.0, None));
    let lmb_just = buttons.just_pressed(MouseButton::Left);

    if radio.radio_panel_open {
        let mut changed = false;
        let pw = 384.0_f32;
        let ph = 228.0_f32;
        let ox = (win_w - pw) * 0.5;
        let oy = win_h - ph - 32.0;
        // Mouse click directly on spectrum bar tunes frequency (30..108 MHz).
        if lmb_just
            && let Some(cp) = cursor_px
            && cp.x >= ox + 14.0
            && cp.x <= ox + pw - 14.0
            && cp.y >= oy + 92.0
            && cp.y <= oy + 180.0
        {
            let u = ((cp.x - (ox + 14.0)) / (pw - 28.0)).clamp(0.0, 1.0);
            let target_khz = (30_000.0 + u * 78_000.0).round() as u32;
            radio.handheld_freq_khz = clamp_radio_freq_khz((target_khz / 50) * 50);
            changed = true;
            sound_requests.write(PlaySoundRequest {
                relative_path: "radio/knob_tick.ogg".to_owned(),
            });
        }
        if freq_delta != 0 {
            let next = (radio.handheld_freq_khz as i32 + freq_delta)
                .clamp(RADIO_FREQ_MIN_KHZ as i32, RADIO_FREQ_MAX_KHZ as i32)
                as u32;
            radio.handheld_freq_khz = next;
            changed = true;
            sound_requests.write(PlaySoundRequest {
                relative_path: "radio/knob_tick.ogg".to_owned(),
            });
        }
        if keys.just_pressed(KeyCode::ArrowUp) {
            radio.handheld_vol_01 = (radio.handheld_vol_01 + 0.1).clamp(0.0, 1.0);
            changed = true;
        }
        if keys.just_pressed(KeyCode::ArrowDown) {
            radio.handheld_vol_01 = (radio.handheld_vol_01 - 0.1).clamp(0.0, 1.0);
            changed = true;
        }
        if keys.just_pressed(KeyCode::KeyQ) {
            radio.handheld_squelch = !radio.handheld_squelch;
            changed = true;
            sound_requests.write(PlaySoundRequest {
                relative_path: "radio/button_press.ogg".to_owned(),
            });
        }
        let mut scan_req = false;
        if keys.just_pressed(KeyCode::Space) {
            radio.handheld_power = !radio.handheld_power;
            changed = true;
            sound_requests.write(PlaySoundRequest {
                relative_path: if radio.handheld_power {
                    "radio/power_on.ogg".to_owned()
                } else {
                    "radio/power_off.ogg".to_owned()
                },
            });
        }
        if keys.just_pressed(KeyCode::KeyS) {
            scan_req = true;
            changed = true;
        }
        if changed && let Some(mut conn) = connections.iter_mut().next() {
            let target = u8::from(guard.vehicle_ctrl.is_seated());
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::RadioDeviceControl(RadioDeviceControlMsg {
                    target,
                    vehicle_id: guard.vehicle_ctrl.seated_vehicle_id.unwrap_or(0),
                    power_on: radio.handheld_power,
                    freq_khz: radio.handheld_freq_khz,
                    volume_01: radio.handheld_vol_01,
                    squelch_on: radio.handheld_squelch,
                    scan_request: scan_req,
                }),
            );
        }
    } else if radio.ew_panel_open {
        let mut changed = false;
        let pw = 396.0_f32;
        let ph = 236.0_f32;
        let ox = (win_w - pw) * 0.5;
        let oy = win_h - ph - 32.0;
        if lmb_just
            && let Some(cp) = cursor_px
            && cp.x >= ox + 14.0
            && cp.x <= ox + pw - 14.0
            && cp.y >= oy + 90.0
            && cp.y <= oy + 186.0
        {
            let u = ((cp.x - (ox + 14.0)) / (pw - 28.0)).clamp(0.0, 1.0);
            let target_khz = (30_000.0 + u * 78_000.0).round() as u32;
            radio.ew_center_freq_khz = clamp_radio_freq_khz((target_khz / 50) * 50);
            changed = true;
            sound_requests.write(PlaySoundRequest {
                relative_path: "radio/knob_tick.ogg".to_owned(),
            });
        }
        if freq_delta != 0 {
            let next = (radio.ew_center_freq_khz as i32 + freq_delta)
                .clamp(RADIO_FREQ_MIN_KHZ as i32, RADIO_FREQ_MAX_KHZ as i32)
                as u32;
            radio.ew_center_freq_khz = next;
            changed = true;
            sound_requests.write(PlaySoundRequest {
                relative_path: "radio/knob_tick.ogg".to_owned(),
            });
        }
        if keys.just_pressed(KeyCode::Tab) {
            radio.ew_jam_mode = (radio.ew_jam_mode + 1) % 3;
            radio.ew_bandwidth_khz = ew_bandwidth_for_mode(radio.ew_jam_mode);
            changed = true;
            sound_requests.write(PlaySoundRequest {
                relative_path: "radio/button_press.ogg".to_owned(),
            });
        }
        if keys.just_pressed(KeyCode::Space) {
            radio.ew_active = !radio.ew_active;
            changed = true;
            sound_requests.write(PlaySoundRequest {
                relative_path: "radio/toggle_clunk.ogg".to_owned(),
            });
        }
        if changed && let Some(mut conn) = connections.iter_mut().next() {
            // If looking directly at a world/vehicle EW jammer within 6 m, edit that jammer_id; else carried (0).
            let target_jammer_id = player_q
                .iter()
                .next()
                .and_then(|ptf| {
                    let eye = DVec3::new(
                        ptf.translation.x,
                        ptf.translation.y + 1.62,
                        ptf.translation.z,
                    );
                    let look =
                        mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch()).normalize_or_zero();
                    world_state
                        .ew_jammers
                        .values()
                        .filter(|j| j.placement_mode != 0)
                        .filter_map(|j| {
                            let jp = DVec3::from_array(j.pos);
                            let d = eye.distance(jp);
                            let dot = look.dot((jp - eye).as_vec3().normalize_or_zero());
                            (d <= 6.0 && dot > 0.72).then_some((j.jammer_id, d))
                        })
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .map(|(id, _)| id)
                })
                .unwrap_or(0);
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::EwJammerConfig(EwJammerConfigMsg {
                    jammer_id: target_jammer_id,
                    active: radio.ew_active,
                    jam_mode: radio.ew_jam_mode,
                    center_freq_khz: radio.ew_center_freq_khz,
                    bandwidth_khz: radio.ew_bandwidth_khz,
                }),
            );
        }
    }
}

fn tick_radio_udp_keepalive(
    dt: f32,
    server_ip: IpAddr,
    world_state: &Sector0ClientWorldState,
    radio: &mut RadioEwState,
) {
    let Some(sess) = world_state.radio_udp_session else {
        return;
    };
    radio.udp_keepalive_s += dt;
    if radio.udp_keepalive_s < 2.0 {
        return;
    }
    radio.udp_keepalive_s = 0.0;
    if radio.udp_socket.is_none()
        && let Ok(sock) = UdpSocket::bind("0.0.0.0:0")
    {
        let _ = sock.set_nonblocking(true);
        radio.udp_socket = Some(sock);
    }
    let Some(ref sock) = radio.udp_socket else {
        return;
    };
    radio.udp_seq = radio.udp_seq.wrapping_add(1);
    let pkt = UdpAudioPacket {
        packet_kind: UdpPacketKind::KeepAlive,
        session_token: sess.session_token,
        stream_id: 0,
        seq: radio.udp_seq,
        freq_khz: radio.handheld_freq_khz,
        signal_q_u8: 255,
        detune_u8: 0,
        jammer_u8: 0,
        source_flags: 0,
        receiver_kind: ReceiverKind::OwnHandheld,
        adpcm_step_index: 0,
        adpcm_predictor: 0,
        receiver_id: 0,
        adpcm_payload: None,
    };
    if let Ok(bytes) = encode_udp(&pkt) {
        let _ = sock.send_to(&bytes, (server_ip, sess.udp_port));
    }
}

fn drain_radio_udp_rx(
    radio: &mut RadioEwState,
    pcm_requests: &mut MessageWriter<PlayPcmFrameRequest>,
) {
    let Some(ref sock) = radio.udp_socket else {
        return;
    };
    let mut buf = [0u8; MAX_UDP_AUDIO_PACKET];
    let mut combined_samples: Vec<i16> = Vec::new();
    let mut peak_gain = 0.0_f32;
    for _ in 0..16 {
        let Ok((len, _)) = sock.recv_from(&mut buf) else {
            break;
        };
        if !radio.handheld_power {
            continue;
        }
        if let Some((samples, sig_gain)) = decode_udp_radio_rx_frame(&buf[..len]) {
            if radio.handheld_squelch && sig_gain < 0.15 {
                continue;
            }
            let gain = (sig_gain * radio.handheld_vol_01).clamp(0.0, 1.0);
            if gain > 0.01 {
                combined_samples.extend_from_slice(&samples);
                peak_gain = peak_gain.max(gain);
            }
        }
    }
    // Concatenate burst UDP frames received in the same tick into one sequential PCM clip (no overlapping playback).
    if !combined_samples.is_empty() && peak_gain > 0.01 {
        pcm_requests.write(PlayPcmFrameRequest {
            samples: combined_samples,
            sample_rate_hz: u32::from(AUDIO_SAMPLE_RATE_HZ),
            gain: peak_gain,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radio_freq_clamps_to_30_108_mhz_and_ew_bw_matches_mode() {
        assert_eq!(clamp_radio_freq_khz(10_000), 30_000);
        assert_eq!(clamp_radio_freq_khz(200_000), 108_000);
        assert_eq!(clamp_radio_freq_khz(88_500), 88_500);
        assert_eq!(ew_bandwidth_for_mode(1), 1_000);
        assert_eq!(ew_bandwidth_for_mode(2), 24_000);
    }
}
