use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

use bevy::ecs::system::SystemParam;
use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use glam::DVec3;
use mcrs_minecraft_client_gui::hud_visibility::HudVisibility;
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_client_world::screen::Screen;
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_gui_screen::ScreenStack;
use mcrs_minecraft_network::client::{ClientConnection, ConnectionEnded};
use sector0_protocol::ClientMessage;
use sector0_protocol::limits::{RADIO_FREQ_MAX_KHZ, RADIO_FREQ_MIN_KHZ};
use sector0_protocol::messages::{
    EwJammerConfigMsg, EwJammerMountActionMsg, JammedBand, RadioPttStateMsg,
    RadioSpectrumSnapshotMsg, RadioUdpAuthRequestMsg, RadioUdpSessionMsg, SpectrumPeak,
};
use sector0_radio::adpcm::{ImaAdpcmState, encode_frame_640};
use sector0_radio::udp_wire::{UdpAudioPacket, encode_udp};
use sector0_radio::{
    AUDIO_FRAME_SAMPLES, AUDIO_SAMPLE_RATE_HZ, MAX_UDP_AUDIO_PACKET, ReceiverKind, UdpPacketKind,
};

pub use super::radio_ui::RadioPointer;
use super::radio_ui::{Frame, RadioUi};
use crate::audio::radio_stream::RadioPcmHandle;
use crate::audio::{
    DecodedRadioRx, MicCaptureHandle, PlayPcmFrameRequest, PlaySoundRequest,
    decode_radio_rx_for_session,
};
use crate::infantry::state::InfantryControlState;
use crate::protocol_bridge::{Sector0ClientWorldState, send_sector0_client_message};
use crate::tactical::UiRect;
use crate::tactical::artillery::ArtilleryMapState;
use crate::tactical::gear_ui::GearUiState;
use crate::tactical::uav::UavControlState;
use crate::vehicle::control::{
    VehicleCameraMode, VehicleControlState, mc_look_dir, vehicle_hull_quat,
};

#[derive(SystemParam)]
pub struct RadioUiGuard<'w, 's> {
    cues: MessageWriter<'w, crate::audio::InterfaceCue>,
    events: MessageReader<'w, 's, crate::protocol_bridge::Sector0ServerEvent>,
    ended: MessageReader<'w, 's, ConnectionEnded>,
    focus: MessageReader<'w, 's, bevy::window::WindowFocused>,
    camera: Query<'w, 's, &'static Transform, With<mcrs_minecraft_client::camera::PlayerCamera>>,
    slots: Query<'w, 's, &'static mcrs_minecraft_engine_item::Slots, With<Player>>,
    selected: Query<'w, 's, &'static mcrs_minecraft_engine_item::Selected, With<Player>>,
    custom: Query<'w, 's, &'static mcrs_minecraft_item_component::CustomData>,
    assets: Option<Res<'w, crate::render::geo_gbuffer::Sector0AssetsRoot>>,
    catalog: Res<'w, crate::vehicle::catalog::VehicleSpecCatalog>,
    menu: Option<Res<'w, crate::menu::Sector0MenuState>>,
    qa_bridge: Option<Res<'w, crate::qa_bridge::QaBridgeInbox>>,
    screens: Option<Res<'w, ScreenStack>>,
    screen_state: Option<Res<'w, Screen>>,
    vehicle_ctrl: Res<'w, VehicleControlState>,
    uav: Res<'w, UavControlState>,
    arty: Res<'w, ArtilleryMapState>,
    gear_ui: Res<'w, GearUiState>,
    inf: Res<'w, InfantryControlState>,
}

/// Keep the native crosshair off the LCD and Sector-0 modals (radio, EW, gear/backpack,
/// medical inspection) throughout open and close. A HUD already hidden by the user (F1)
/// or a vehicle is not ours to show.
pub(super) fn radio_crosshair(
    radio: Res<RadioEwState>,
    vehicle: Res<VehicleControlState>,
    gear_ui: Option<Res<GearUiState>>,
    inf: Option<Res<InfantryControlState>>,
    hud: Option<ResMut<HudVisibility>>,
    mut restore: Local<bool>,
) {
    let Some(mut hud) = hud else {
        return;
    };
    let modal_open = radio.radio_panel_open
        || radio.ew_panel_open
        || gear_ui.is_some_and(|g| g.is_open())
        || inf.is_some_and(|i| i.med_inspect_open);
    if modal_open {
        if *hud == HudVisibility::Shown {
            *restore = true;
            *hud = HudVisibility::Hidden;
        }
    } else if std::mem::take(&mut *restore) && !vehicle.is_seated() {
        hud.set_if_neq(HudVisibility::Shown);
    }
}

/// Server IP address stored by `main.rs` so Radio UDP keepalives work against remote hosts.
#[derive(Resource, Clone, Copy, Debug)]
pub struct Sector0ServerIp(pub IpAddr);

impl Sector0ServerIp {
    fn radio_endpoint(self, session: RadioUdpSessionMsg) -> SocketAddr {
        SocketAddr::new(self.0, session.udp_port)
    }
}

impl Default for Sector0ServerIp {
    fn default() -> Self {
        Self(IpAddr::V4(Ipv4Addr::LOCALHOST))
    }
}

#[derive(Clone, Debug, Default)]
pub struct QaRadioEwPreview {
    pub spectrum: Option<RadioSpectrumSnapshotMsg>,
}

struct RadioLink {
    socket: UdpSocket,
    peer: SocketAddr,
    token: u64,
}

impl std::fmt::Debug for RadioLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RadioLink")
            .field("peer", &self.peer)
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
struct DebugRadioPcmHandle(RadioPcmHandle);

impl std::fmt::Debug for DebugRadioPcmHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RadioPcmHandle(..)")
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CabRadioAimInfo {
    pub vehicle_id: u32,
    pub aimed: bool,
    pub scanning: bool,
    pub powered: bool,
    pub is_green: bool,
    pub anchor_px: [f32; 2],
    pub size_px: f32,
}

#[derive(Clone, Debug)]
pub(crate) struct AimedEwJammerInfo {
    pub jammer_id: u32,
    pub pos: [f64; 3],
    pub active: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct EwPanelLayout {
    pub scale: f32,
    pub panel: UiRect,
    pub spectrum: UiRect,
    pub btn_freq_minus: UiRect,
    pub btn_freq_plus: UiRect,
    pub btn_mode: UiRect,
    pub btn_power: UiRect,
    pub btn_close: UiRect,
}

#[must_use]
pub(crate) fn ew_panel_layout(w: f32, h: f32) -> EwPanelLayout {
    let safe_w = if w.is_finite() { w.max(200.0) } else { 1280.0 };
    let safe_h = if h.is_finite() { h.max(200.0) } else { 720.0 };
    let scale = (safe_h / 720.0).clamp(0.85, 1.45);
    let pw = (420.0 * scale).round().min((safe_w - 16.0).max(200.0));
    let ph = (268.0 * scale).round().min((safe_h - 32.0).max(180.0));
    let ox = ((safe_w - pw) * 0.5).round();
    let oy = radio_panel_top(safe_h, ph).round();
    let pad = (14.0 * scale).round();
    let inner_w = (pw - pad * 2.0).max(60.0);

    let close_sz = (22.0 * scale).round();
    let btn_close = UiRect::new(ox + pw - pad - close_sz, oy + (10.0 * scale).round(), close_sz, close_sz);

    let spec_y = oy + (84.0 * scale).round();
    let spec_h = (92.0 * scale).round().min((ph - (170.0 * scale).round()).max(46.0));
    let spectrum = UiRect::new(ox + pad, spec_y, inner_w, spec_h);

    let btn_y = spec_y + spec_h + (10.0 * scale).round();
    let btn_h = (30.0 * scale).round();
    let gap = (6.0 * scale).round();
    let step_w = (44.0 * scale).round();
    let remain = (inner_w - step_w * 2.0 - gap * 3.0).max(80.0);
    let mode_w = (remain * 0.52).round();
    let power_w = (remain - mode_w).max(40.0);
    let mut x = ox + pad;
    let btn_freq_minus = UiRect::new(x, btn_y, step_w, btn_h);
    x += step_w + gap;
    let btn_freq_plus = UiRect::new(x, btn_y, step_w, btn_h);
    x += step_w + gap;
    let btn_mode = UiRect::new(x, btn_y, mode_w, btn_h);
    x += mode_w + gap;
    let btn_power = UiRect::new(x, btn_y, power_w, btn_h);

    EwPanelLayout {
        scale,
        panel: UiRect::new(ox, oy, pw, ph),
        spectrum,
        btn_freq_minus,
        btn_freq_plus,
        btn_mode,
        btn_power,
        btn_close,
    }
}

#[derive(Resource, Debug)]
pub struct RadioEwState {
    pub qa_input: Option<RadioPointer>,
    ui: RadioUi,
    pub radio_panel_open: bool,
    pub ew_panel_open: bool,
    pub ew_cursor_px: Option<Vec2>,
    cab_aim_cache: Option<CabRadioAimInfo>,
    aimed_ew_jammer: Option<AimedEwJammerInfo>,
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
    /// Target world-deployed EW jammer hydrated when opening `F7` (`0` = own carried jammer).
    pub ew_target_jammer_id: u32,
    pub udp_auth_sent: bool,
    pub udp_keepalive_s: f32,
    pub udp_seq: u32,
    udp_socket: Option<RadioLink>,
    stream_handle: Option<DebugRadioPcmHandle>,
    mic: Option<MicCaptureHandle>,
    pub mic_init_attempted: bool,
    pub mic_device_name: Option<String>,
    pub mic_error: Option<String>,
    tx_pcm_buf: Vec<i16>,
    adpcm_tx: ImaAdpcmState,
    pub tx_packets_sent: u64,
    pub rx_packets_received: u64,
    pub rx_voice_packets: u64,
    pub rx_jammer_packets: u64,
    pub rx_samples_played: u64,
    pub rx_active_s: f32,
    pub rx_jammer_01: f32,
    pub qa_ptt_override: Option<bool>,
    pub qa_test_tone_hz: Option<f32>,
    qa_tone_phase: f32,
    qa_tone_fraction: f32,
    rx_rng_seed: u32,
    pub qa: QaRadioEwPreview,
}

impl Default for RadioEwState {
    fn default() -> Self {
        Self {
            radio_panel_open: false,
            qa_input: None,
            ui: RadioUi::default(),
            ew_panel_open: false,
            ew_cursor_px: None,
            cab_aim_cache: None,
            aimed_ew_jammer: None,
            handheld_power: true,
            handheld_freq_khz: 88_000,
            handheld_vol_01: 0.75,
            handheld_squelch: true,
            ptt_active: false,
            ew_active: false,
            ew_jam_mode: 1,
            ew_center_freq_khz: 88_000,
            ew_bandwidth_khz: 1_000,
            ew_target_jammer_id: 0,
            udp_auth_sent: false,
            udp_keepalive_s: 2.0,
            udp_seq: 0,
            udp_socket: None,
            stream_handle: None,
            mic: None,
            mic_init_attempted: false,
            mic_device_name: None,
            mic_error: None,
            tx_pcm_buf: Vec::with_capacity(AUDIO_FRAME_SAMPLES * 4),
            adpcm_tx: ImaAdpcmState::default(),
            tx_packets_sent: 0,
            rx_packets_received: 0,
            rx_voice_packets: 0,
            rx_jammer_packets: 0,
            rx_samples_played: 0,
            rx_active_s: 0.0,
            rx_jammer_01: 0.0,
            qa_ptt_override: None,
            qa_test_tone_hz: None,
            qa_tone_phase: 0.0,
            qa_tone_fraction: 0.0,
            rx_rng_seed: 0x5E04_7711,
            qa: QaRadioEwPreview::default(),
        }
    }
}

impl RadioEwState {
    pub(crate) fn display(&self, time: f32) -> Option<super::radio_ui::Display> {
        self.ui.display(self.ptt_active, time)
    }

    pub(crate) fn cab_powered(&self, id: u32) -> bool {
        self.ui.cabs.get(&id).is_some_and(|s| s.tune.power)
    }

    pub(crate) fn cab_aim(&self) -> Option<CabRadioAimInfo> {
        let mut info = self.cab_aim_cache?;
        info.powered = self.cab_powered(info.vehicle_id);
        info.scanning = self
            .ui
            .cabs
            .get(&info.vehicle_id)
            .is_some_and(|s| s.tune.power && s.tune.scanning);
        Some(info)
    }

    pub(crate) fn aimed_ew_jammer(&self) -> Option<AimedEwJammerInfo> {
        self.aimed_ew_jammer.clone()
    }

    pub(crate) fn inspection_pose(&self) -> Option<super::radio_ui::model::Pose> {
        self.ui.pose()
    }

    pub fn qa_panel(&self) -> serde_json::Value {
        self.ui.status()
    }

    #[must_use]
    pub fn active_rx_freq_khz(&self) -> u32 {
        if self.ui.hand.tune.power && self.ui.hand.rx > 0.0 {
            return self.ui.hand.tune.freq;
        }
        self.ui
            .cabs
            .values()
            .filter(|c| c.tune.power && c.rx > 0.0)
            .max_by(|a, b| a.rx.total_cmp(&b.rx))
            .map_or(self.handheld_freq_khz, |c| c.tune.freq)
    }

    #[must_use]
    pub fn mic_ready(&self) -> bool {
        self.mic_device_name.is_some()
    }

    fn update_mic(&mut self, transmitting: bool) {
        if !transmitting || self.qa_test_tone_hz.is_some() {
            self.mic = None;
            self.mic_device_name = None;
            self.mic_init_attempted = false;
            return;
        }
        if !self.mic_init_attempted {
            self.mic_init_attempted = true;
            self.mic_error = None;
            match MicCaptureHandle::try_start_default() {
                Ok(mic) => self.mic = Some(mic),
                Err(err) => {
                    tracing::warn!("sector0 radio microphone unavailable: {err}");
                    self.mic_error = Some(err);
                }
            }
        }
        if let Some(mic) = &self.mic {
            if let Some(err) = mic.error() {
                tracing::warn!("sector0 radio microphone unavailable: {err}");
                self.mic_error = Some(err.to_owned());
                self.mic = None;
                self.mic_device_name = None;
            } else if self.mic_device_name.is_none() {
                self.mic_device_name = mic.device_name().map(str::to_owned);
            }
        }
    }
}

/// Keep both the spectrum and its hit region above the infantry hotbar.
pub(super) fn radio_panel_top(height: f32, panel_height: f32) -> f32 {
    // A native 16-unit slot model scales with the GUI on high-DPI displays.
    let clearance = (18. * (height / 240.).floor() + 64.).max(120.);
    (height - panel_height - clearance).max(4.)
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
        0 => "ДИАПАЗОН БПЛА",
        1 => "УЗКИЙ 1 МГЦ",
        _ => "ШИРОКИЙ 24 МГЦ",
    }
}

fn cab_hit_box(eye: glam::Vec3, ray: glam::Vec3, half: glam::Vec3) -> bool {
    if !eye.is_finite() || !ray.is_finite() || !half.is_finite() || ray.length_squared() < 0.9 {
        return false;
    }
    let mut near = 0_f32;
    let mut far = 2.6_f32;
    for ((o, d), h) in eye
        .to_array()
        .into_iter()
        .zip(ray.to_array())
        .zip(half.to_array())
    {
        let extent = h + 0.04;
        if d.abs() < 1e-6 {
            if o.abs() > extent {
                return false;
            }
        } else {
            let a = (-extent - o) / d;
            let b = (extent - o) / d;
            near = near.max(a.min(b));
            far = far.min(a.max(b));
        }
    }
    near <= far
}

fn project_cab_radio_aim(
    ctrl: &VehicleControlState,
    world: &Sector0ClientWorldState,
    catalog: &crate::vehicle::catalog::VehicleSpecCatalog,
    camera: Quat,
    viewport: Vec2,
    radio: &RadioEwState,
) -> Option<CabRadioAimInfo> {
    if ctrl.camera_mode != VehicleCameraMode::FirstPersonCab || ctrl.first_person_optics {
        return None;
    }
    let id = ctrl.seated_vehicle_id?;
    let vehicle = world.vehicles.get(&id)?;
    if vehicle.is_knocked_out() {
        return None;
    }
    let spec = catalog.get(&vehicle.spec_id)?;
    let panel = spec.cab_radio.as_ref()?;
    let units = spec.units_per_meter;
    if !units.is_finite()
        || units <= 0.0
        || !camera.is_finite()
        || !ctrl.active_fov_deg.is_finite()
        || viewport.x < 1.0
        || viewport.y < 1.0
    {
        return None;
    }
    let hull = vehicle_hull_quat(vehicle);
    let center = glam::Vec3::from(panel.center_u) * glam::Vec3::new(-1.0, 1.0, 1.0) / units;
    let half = glam::Vec3::from(panel.half_extents_u) / units;
    let eye = hull.inverse()
        * (ctrl.last_camera_world_pos - DVec3::from_array(vehicle.smooth_pos())).as_vec3();
    let cam_q = glam::Quat::from_array(camera.to_array());
    let delta = eye - center;
    let view = cam_q.inverse() * (hull * -delta);
    let aimed = cab_hit_box(delta, hull.inverse() * (cam_q * glam::Vec3::NEG_Z), half);
    let mut anchor = Vec2::splat(0.5);
    let mut size = 0.1_f32;
    if view.is_finite() && view.z < -0.02 {
        let focal = 0.5 / (ctrl.active_fov_deg.clamp(1.0, 175.0).to_radians() * 0.5).tan();
        let scale = focal / -view.z;
        anchor += Vec2::new(view.x * viewport.y / viewport.x, -view.y) * scale;
        anchor = anchor.clamp(Vec2::splat(0.08), Vec2::splat(0.92));
        size = (half.x * 2.0 * scale).clamp(0.10, 0.35);
    }
    let powered = radio.cab_powered(id);
    let scanning = radio
        .ui
        .cabs
        .get(&id)
        .is_some_and(|s| s.tune.power && s.tune.scanning);
    Some(CabRadioAimInfo {
        vehicle_id: id,
        aimed,
        scanning,
        powered,
        is_green: panel.style == sector0_data::vehicle::CabRadioStyle::UsaTacticalGreen,
        anchor_px: [anchor.x * viewport.x, anchor.y * viewport.y],
        size_px: size * viewport.y,
    })
}

/// Server-authoritative max reach (meters) for configuring a world-deployed EW jammer via `F7`.
pub const EW_WORLD_CONFIG_MAX_DIST_M: f64 = 3.6;

fn find_aimed_world_ew_entry<'a>(
    world_state: &'a Sector0ClientWorldState,
    ptf: &PhysicsTransform,
    max_dist_m: f64,
) -> Option<&'a sector0_protocol::messages::EwJammerEntry> {
    let eye = DVec3::new(
        ptf.translation.x,
        ptf.translation.y + 1.62,
        ptf.translation.z,
    );
    let look = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch()).normalize_or_zero();
    world_state
        .ew_jammers
        .values()
        .filter(|j| j.placement_mode != 0 && !j.just_destroyed && j.hp_ratio > 0.0)
        .filter_map(|j| {
            let jp = DVec3::from_array(j.pos);
            let d = eye.distance(jp);
            let dot = look.dot((jp - eye).as_vec3().normalize_or_zero());
            (d <= max_dist_m && dot > 0.72).then_some((j, d))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(j, _)| j)
}

fn find_aimed_world_ew_jammer(
    world_state: &Sector0ClientWorldState,
    ptf: &PhysicsTransform,
) -> Option<AimedEwJammerInfo> {
    let j = find_aimed_world_ew_entry(world_state, ptf, EW_WORLD_CONFIG_MAX_DIST_M)?;
    Some(AimedEwJammerInfo {
        jammer_id: j.jammer_id,
        pos: j.pos,
        active: j.active,
    })
}

/// Hydrates `F7` EW panel fields from the aimed world-deployed jammer within `3.6 m` (if any),
/// or from the player's own carried jammer otherwise (never overwriting a world jammer with stale state).
fn hydrate_ew_panel_on_open(
    radio: &mut RadioEwState,
    world_state: &Sector0ClientWorldState,
    ptf: Option<&PhysicsTransform>,
    local_id: Option<u32>,
) {
    if let Some(ptf) = ptf
        && let Some(world_j) =
            find_aimed_world_ew_entry(world_state, ptf, EW_WORLD_CONFIG_MAX_DIST_M)
    {
        radio.ew_target_jammer_id = world_j.jammer_id;
        radio.ew_active = world_j.active;
        radio.ew_jam_mode = world_j.jam_mode;
        radio.ew_center_freq_khz = clamp_radio_freq_khz(world_j.center_freq_khz);
        radio.ew_bandwidth_khz = ew_bandwidth_for_mode(world_j.jam_mode);
        return;
    }
    radio.ew_target_jammer_id = 0;
    if let Some(pid) = local_id
        && let Some(carried) = world_state
            .ew_jammers
            .values()
            .find(|e| e.owner_entity_id == pid && e.placement_mode == 0)
    {
        radio.ew_active = carried.active;
        radio.ew_jam_mode = carried.jam_mode;
        radio.ew_center_freq_khz = clamp_radio_freq_khz(carried.center_freq_khz);
        radio.ew_bandwidth_khz = ew_bandwidth_for_mode(carried.jam_mode);
    } else {
        radio.ew_active = false;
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
    mut keys: ResMut<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut wheel: MessageReader<MouseWheel>,
    window_q: Query<(Entity, &Window), With<PrimaryWindow>>,
    mut guard: RadioUiGuard,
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

    // Decay HUD RX/jammer indicators smoothly (gate spectrum jammer on handheld `device_kind == 0`).
    radio.rx_active_s = (radio.rx_active_s - dt).max(0.0);
    if radio.rx_active_s <= 0.01 {
        let spec_jam = world_state
            .radio_spectrum
            .as_ref()
            .filter(|s| s.device_kind == 0)
            .map(|s| s.jammer_01.clamp(0.0, 1.0))
            .unwrap_or(0.0);
        radio.rx_jammer_01 = spec_jam;
    }

    let binding = guard
        .menu
        .as_deref()
        .map_or_else(crate::menu::HudOptions::default, |m| m.hud)
        .radio_ptt;
    let key_held = binding.held(&keys);
    let disconnected = guard.ended.read().next().is_some();
    if disconnected || local_id.is_none() {
        radio.udp_auth_sent = false;
        radio.udp_socket = None;
        if let Some(handle) = radio.stream_handle.as_ref() {
            handle.0.clear();
        }
        radio.ptt_active = false;
        radio.update_mic(false);
        radio.radio_panel_open = false;
        radio.ew_panel_open = false;
        radio.ew_active = false;
        radio.ew_target_jammer_id = 0;
        radio.ew_cursor_px = None;
        radio.rx_active_s = 0.0;
        radio.rx_jammer_01 = 0.0;
        radio.cab_aim_cache = None;
        radio.aimed_ew_jammer = None;
        radio.ui = RadioUi::default();
        radio.ui.block_ptt = key_held;
        radio.qa_input = None;
        guard.events.clear();
        guard.focus.clear();
        return;
    }

    let preview = radio.radio_panel_open && radio.qa.spectrum.is_some();
    let seat = guard.vehicle_ctrl.seated_vehicle_id;
    if !radio.radio_panel_open {
        radio.ui.panel = None;
    }
    if let Some(rs) = &world_state.radio_state
        && !preview
    {
        radio.ui.sync(rs, dt);
    } else {
        radio.ui.tick_timers(dt);
        radio.ui.hand.tune.power = radio.handheld_power;
        radio.ui.hand.tune.freq = radio.handheld_freq_khz;
        radio.ui.hand.tune.volume = radio.handheld_vol_01;
        radio.ui.hand.tune.squelch = radio.handheld_squelch;
    }
    for event in guard.events.read() {
        radio.ui.packet(&event.message, seat);
    }
    if !radio.ew_panel_open
        && let Some(pid) = local_id
    {
        if let Some(j) = world_state
            .ew_jammers
            .values()
            .find(|e| e.owner_entity_id == pid && e.placement_mode == 0)
        {
            radio.ew_active = j.active;
            radio.ew_jam_mode = j.jam_mode;
            radio.ew_center_freq_khz = clamp_radio_freq_khz(j.center_freq_khz);
            radio.ew_bandwidth_khz = ew_bandwidth_for_mode(j.jam_mode);
        } else {
            radio.ew_active = false;
        }
    }

    // Request UDP voice session once Play-state `JoinedGame` exists; only latch on `Ok(())`.
    if !radio.udp_auth_sent
        && world_state.radio_udp_session.is_none()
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

    // Push-to-talk uses the applied binding, never a draft from the settings menu.
    let screen_open = guard.screens.as_ref().is_some_and(|s| !s.is_empty())
        || guard
            .screen_state
            .as_deref()
            .is_some_and(|s| *s != Screen::None);
    let modal_blocked = screen_open
        || guard.uav.is_live_feed()
        || guard.uav.tablet_open
        || guard.arty.open
        || guard.gear_ui.is_open()
        || guard.inf.med_inspect_open;

    // The server accepts voice only from a powered handheld. Cab radios
    // independently receive audio and must never implicitly open a microphone.
    let radio_present = world_state
        .radio_state
        .as_ref()
        .is_some_and(|rs| rs.handheld_present && rs.handheld_power);
    let primary = window_q.iter().next();
    let window = primary.map(|(_, w)| w);
    let size = window.map_or(Vec2::new(1280., 720.), |w| {
        w.physical_size().as_vec2().max(Vec2::ONE)
    });
    let lost_focus = primary.is_some_and(|(id, _)| {
        guard
            .focus
            .read()
            .any(|ev| ev.window == id && !ev.focused)
    });
    let automated = guard.qa_bridge.is_some() || radio.qa_input.is_some() || preview;
    let focused = window.is_none_or(|w| w.focused) && !lost_focus;
    let alive = local_id
        .and_then(|id| world_state.player_medical.get(&id))
        .is_none_or(|m| m.life_state == sector0_protocol::messages::LifeStateKind::Alive);
    let held_hand = guard.slots.iter().next().and_then(|slots| {
        let is_radio = |slot| {
            slots
                .get(slot)
                .and_then(|e| guard.custom.get(e).ok())
                .is_some_and(|data| data.0.get_string("sector0_item_id") == Some("tactical_radio"))
        };
        if guard
            .selected
            .iter()
            .next()
            .is_some_and(|s| is_radio(usize::from(s.0)))
        {
            Some(false)
        } else {
            is_radio(40).then_some(true)
        }
    });
    let pointer = radio.qa_input.unwrap_or_else(|| RadioPointer {
        cursor: window
            .and_then(Window::physical_cursor_position)
            .unwrap_or(size * 0.5),
        left: buttons.pressed(MouseButton::Left) || buttons.just_pressed(MouseButton::Left),
        right: buttons.pressed(MouseButton::Right) || buttons.just_pressed(MouseButton::Right),
        shift: keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight),
        wheel: wheel_y,
    });
    if let Some(p) = &mut radio.qa_input {
        p.wheel = 0.;
    }
    let cam_rot = guard
        .camera
        .iter()
        .next()
        .map_or(Quat::IDENTITY, |tf| tf.rotation);
    let blocked = modal_blocked || radio.ew_panel_open || !focused || !alive;
    let frame = Frame {
        dt,
        time: time.elapsed_secs(),
        size,
        pointer,
        blocked,
        preview,
        left_hand: held_hand,
        tx: radio.ptt_active,
        asset_root: guard.assets.as_ref().map(|r| r.0.as_path()),
        ctrl: &guard.vehicle_ctrl,
        world: &world_state,
        catalog: &guard.catalog,
        camera: cam_rot,
    };
    if let Some(feedback) = radio.ui.update(frame, &mut keys) {
        guard.cues.write(feedback.cue);
        if let Some(cmd) = feedback.command
            && let Some(mut conn) = connections.iter_mut().next()
        {
            let _ = send_sector0_client_message(&mut conn, &ClientMessage::RadioDeviceControl(cmd));
        }
    }
    let next_cab_aim = project_cab_radio_aim(
        &guard.vehicle_ctrl,
        &world_state,
        &guard.catalog,
        cam_rot,
        size,
        &radio,
    );
    radio.cab_aim_cache = next_cab_aim;
    radio.aimed_ew_jammer = if !guard.vehicle_ctrl.is_seated() && alive {
        player_q
            .iter()
            .next()
            .and_then(|ptf| find_aimed_world_ew_jammer(&world_state, ptf))
    } else {
        None
    };
    radio.radio_panel_open = radio.ui.panel.is_some();
    if preview && !radio.radio_panel_open {
        radio.qa.spectrum = None;
    }
    let tune = radio.ui.hand.tune;
    radio.handheld_power = tune.power;
    radio.handheld_freq_khz = tune.freq;
    radio.handheld_vol_01 = tune.volume;
    radio.handheld_squelch = tune.squelch;
    let requested = radio.qa_ptt_override.unwrap_or(key_held);
    let test_tone = radio.qa_test_tone_hz.is_some();
    let enabled = !blocked && (radio_present || preview);
    let request_ptt = radio.ui.wants_ptt(requested, enabled)
        && radio_present
        && radio.udp_socket.is_some()
        && (test_tone || (!automated && radio.qa_ptt_override.is_none()));
    radio.update_mic(request_ptt);
    let want_ptt = request_ptt && (radio.mic_ready() || radio.qa_test_tone_hz.is_some());
    if want_ptt != radio.ptt_active {
        radio.ptt_active = want_ptt;
        if want_ptt {
            radio.tx_pcm_buf.clear();
            radio.adpcm_tx = ImaAdpcmState::default();
        }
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
    if radio.ptt_active {
        tick_radio_udp_tx(dt, &mut radio);
    }

    if !alive {
        radio.ew_active = false;
        radio.ew_panel_open = false;
        radio.ew_target_jammer_id = 0;
    }
    if modal_blocked || radio.radio_panel_open || !focused || !alive {
        radio.ew_cursor_px = None;
        return;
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

    // The handheld and cab share one modal. F7 belongs to the EW panel.
    if keys.just_pressed(KeyCode::F7) {
        radio.ew_panel_open = !radio.ew_panel_open;
        if radio.ew_panel_open {
            radio.radio_panel_open = false;
            hydrate_ew_panel_on_open(&mut radio, &world_state, player_q.iter().next(), local_id);
        } else {
            radio.ew_target_jammer_id = 0;
        }
        sound_requests.write(PlaySoundRequest {
            relative_path: "radio/button_press.ogg".to_owned(),
        });
        return;
    }

    if !radio.radio_panel_open && !radio.ew_panel_open {
        radio.ew_cursor_px = None;
        return;
    }

    if keys.just_pressed(KeyCode::Escape) {
        keys.clear_just_pressed(KeyCode::Escape);
        radio.radio_panel_open = false;
        radio.ew_panel_open = false;
        radio.ew_target_jammer_id = 0;
        radio.ew_cursor_px = None;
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
        .map(|(_, w)| {
            (
                w.physical_width() as f32,
                w.physical_height() as f32,
                w.physical_cursor_position(),
            )
        })
        .unwrap_or((1280.0, 720.0, None));
    let lmb_just = buttons.just_pressed(MouseButton::Left);

    if radio.ew_panel_open {
        radio.ew_cursor_px = cursor_px;
        let mut changed = false;
        let layout = ew_panel_layout(win_w, win_h);
        if lmb_just && let Some(cp) = cursor_px {
            if layout.btn_close.contains(cp) {
                radio.ew_panel_open = false;
                radio.ew_target_jammer_id = 0;
                radio.ew_cursor_px = None;
                sound_requests.write(PlaySoundRequest {
                    relative_path: "radio/button_press.ogg".to_owned(),
                });
                return;
            } else if layout.btn_power.contains(cp) {
                radio.ew_active = !radio.ew_active;
                changed = true;
                sound_requests.write(PlaySoundRequest {
                    relative_path: "radio/toggle_clunk.ogg".to_owned(),
                });
            } else if layout.btn_mode.contains(cp) {
                radio.ew_jam_mode = (radio.ew_jam_mode + 1) % 3;
                radio.ew_bandwidth_khz = ew_bandwidth_for_mode(radio.ew_jam_mode);
                changed = true;
                sound_requests.write(PlaySoundRequest {
                    relative_path: "radio/button_press.ogg".to_owned(),
                });
            } else if layout.btn_freq_minus.contains(cp) {
                radio.ew_center_freq_khz = (radio.ew_center_freq_khz as i32 - step_khz)
                    .clamp(RADIO_FREQ_MIN_KHZ as i32, RADIO_FREQ_MAX_KHZ as i32)
                    as u32;
                changed = true;
                sound_requests.write(PlaySoundRequest {
                    relative_path: "radio/knob_tick.ogg".to_owned(),
                });
            } else if layout.btn_freq_plus.contains(cp) {
                radio.ew_center_freq_khz = (radio.ew_center_freq_khz as i32 + step_khz)
                    .clamp(RADIO_FREQ_MIN_KHZ as i32, RADIO_FREQ_MAX_KHZ as i32)
                    as u32;
                changed = true;
                sound_requests.write(PlaySoundRequest {
                    relative_path: "radio/knob_tick.ogg".to_owned(),
                });
            } else if layout.spectrum.contains(cp) {
                let u = ((cp.x - layout.spectrum.x) / layout.spectrum.w.max(1.0)).clamp(0.0, 1.0);
                let target_khz = (30_000.0 + u * 78_000.0).round() as u32;
                radio.ew_center_freq_khz = clamp_radio_freq_khz((target_khz / 50) * 50);
                changed = true;
                sound_requests.write(PlaySoundRequest {
                    relative_path: "radio/knob_tick.ogg".to_owned(),
                });
            }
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
            // Restrict world/vehicle EW jammer config strictly to server reach (`3.6 m`),
            // targeting the jammer hydrated on F7 open (or aimed within 3.6 m), else carried (`0`).
            let target_jammer_id = if let Some(ptf) = player_q.iter().next() {
                let eye = DVec3::new(
                    ptf.translation.x,
                    ptf.translation.y + 1.62,
                    ptf.translation.z,
                );
                let hydrated_in_reach = (radio.ew_target_jammer_id != 0)
                    .then(|| world_state.ew_jammers.get(&radio.ew_target_jammer_id))
                    .flatten()
                    .filter(|j| {
                        j.placement_mode != 0
                            && !j.just_destroyed
                            && j.hp_ratio > 0.0
                            && eye.distance(DVec3::from_array(j.pos)) <= EW_WORLD_CONFIG_MAX_DIST_M
                    })
                    .map(|j| j.jammer_id);
                hydrated_in_reach
                    .or_else(|| {
                        find_aimed_world_ew_entry(&world_state, ptf, EW_WORLD_CONFIG_MAX_DIST_M)
                            .map(|j| j.jammer_id)
                    })
                    .unwrap_or(0)
            } else {
                0
            };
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

fn open_radio_link(peer: SocketAddr, token: u64) -> std::io::Result<RadioLink> {
    let socket = UdpSocket::bind(if peer.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    })?;
    socket.connect(peer)?;
    socket.set_nonblocking(true)?;
    Ok(RadioLink {
        socket,
        peer,
        token,
    })
}

fn tick_radio_udp_keepalive(
    dt: f32,
    server_ip: IpAddr,
    world_state: &Sector0ClientWorldState,
    radio: &mut RadioEwState,
) {
    let Some(sess) = world_state.radio_udp_session else {
        if radio.udp_socket.take().is_some() {
            radio.udp_auth_sent = false;
        }
        return;
    };
    let peer = Sector0ServerIp(server_ip).radio_endpoint(sess);
    if radio
        .udp_socket
        .as_ref()
        .is_none_or(|link| link.peer != peer || link.token != sess.session_token)
    {
        radio.udp_socket = open_radio_link(peer, sess.session_token).ok();
        radio.udp_keepalive_s = 1.5;
        radio.udp_seq = 0;
        radio.tx_pcm_buf.clear();
        radio.adpcm_tx = ImaAdpcmState::default();
        radio.update_mic(false);
    }
    radio.udp_keepalive_s += dt;
    if radio.udp_keepalive_s < 1.5 {
        return;
    }
    radio.udp_keepalive_s = 0.0;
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
        let _ = sock.socket.send(&bytes);
    }
}

fn tick_radio_udp_tx(dt: f32, radio: &mut RadioEwState) {
    let Some(link) = radio.udp_socket.as_ref() else {
        return;
    };
    if let Some(tone_hz) = radio.qa_test_tone_hz {
        // Deterministic synthetic PCM voice test tone when exercising automated 2-client voice tests.
        let sr = f32::from(AUDIO_SAMPLE_RATE_HZ);
        let samples = dt * sr + radio.qa_tone_fraction;
        radio.qa_tone_fraction = samples.fract();
        let n = (samples as usize).min(AUDIO_FRAME_SAMPLES * 4);
        let step = std::f32::consts::TAU * tone_hz.clamp(150.0, 3200.0) / sr;
        for _ in 0..n {
            let v = (radio.qa_tone_phase.sin() * 14_000.0) as i16;
            radio.qa_tone_phase = (radio.qa_tone_phase + step) % std::f32::consts::TAU;
            radio.tx_pcm_buf.push(v);
        }
    } else if let Some(ref mic) = radio.mic {
        mic.drain_into(&mut radio.tx_pcm_buf, AUDIO_FRAME_SAMPLES * 4);
    }

    while radio.tx_pcm_buf.len() >= AUDIO_FRAME_SAMPLES {
        let mut frame = [0_i16; AUDIO_FRAME_SAMPLES];
        for (dst, src) in frame
            .iter_mut()
            .zip(radio.tx_pcm_buf.drain(..AUDIO_FRAME_SAMPLES))
        {
            *dst = src;
        }
        let (adpcm, predictor, step_index) = encode_frame_640(&frame, &mut radio.adpcm_tx);
        radio.udp_seq = radio.udp_seq.wrapping_add(1);
        let pkt = UdpAudioPacket {
            packet_kind: UdpPacketKind::ClientVoiceTx,
            session_token: link.token,
            stream_id: 0,
            seq: radio.udp_seq,
            freq_khz: radio.handheld_freq_khz,
            signal_q_u8: 255,
            detune_u8: 0,
            jammer_u8: 0,
            source_flags: 0,
            receiver_kind: ReceiverKind::OwnHandheld,
            adpcm_step_index: step_index,
            adpcm_predictor: predictor,
            receiver_id: 0,
            adpcm_payload: Some(adpcm),
        };
        if let Ok(bytes) = encode_udp(&pkt)
            && link.socket.send(&bytes).is_ok()
        {
            radio.tx_packets_sent = radio.tx_packets_sent.saturating_add(1);
        }
    }
}

/// Pushes one decoded RX frame directly into W4A's keyed multi-stream `RadioPcmHandle` mixer.
fn push_rx_frame_to_stream(handle: &RadioPcmHandle, dec: &DecodedRadioRx, gain: f32) {
    let stream_key = (dec.receiver_kind as u8, dec.receiver_id, dec.stream_id);
    let scale = gain.clamp(0.0, 2.0) / 32768.0;
    let scaled: Vec<f32> = dec.samples.iter().map(|&s| f32::from(s) * scale).collect();
    handle.push_stream_samples(stream_key, &scaled);
}

/// Mixes per-speaker `(receiver_kind, receiver_id, stream_id)` queues simultaneously instead of
/// concatenating concurrent speakers sequentially into one FIFO.
fn mix_keyed_streams_to_i16(per_stream: &HashMap<(u8, u32, u32), Vec<f32>>) -> Vec<i16> {
    let max_len = per_stream.values().map(Vec::len).max().unwrap_or(0);
    if max_len == 0 {
        return Vec::new();
    }
    let mut mixed = vec![0.0_f32; max_len];
    for samples in per_stream.values() {
        for (dst, &src) in mixed.iter_mut().zip(samples.iter()) {
            *dst += src;
        }
    }
    mixed
        .into_iter()
        .map(|x| {
            let clamped = if x.is_finite() {
                let a = x.abs();
                if a <= 0.75 {
                    x
                } else {
                    x.signum() * (0.75 + 0.25 * ((a - 0.75) / 0.25).tanh())
                }
            } else {
                0.0
            };
            (clamped.clamp(-1.0, 1.0) * 32767.0) as i16
        })
        .collect()
}

fn drain_radio_udp_rx(
    radio: &mut RadioEwState,
    pcm_requests: &mut MessageWriter<PlayPcmFrameRequest>,
) {
    let Some(ref sock) = radio.udp_socket else {
        return;
    };
    let mut buf = [0u8; MAX_UDP_AUDIO_PACKET];
    let mut per_stream: HashMap<(u8, u32, u32), Vec<f32>> = HashMap::new();
    let mut rx_any = false;
    for _ in 0..16 {
        let Ok(len) = sock.socket.recv(&mut buf) else {
            break;
        };
        let Some(dec) =
            decode_radio_rx_for_session(&buf[..len], &mut radio.rx_rng_seed, Some(sock.token))
        else {
            continue;
        };
        // Gate only OwnHandheld on handheld power; VehicleCab and PeerHandheld play independently.
        if dec.receiver_kind == ReceiverKind::OwnHandheld && !radio.handheld_power {
            continue;
        }
        radio.rx_packets_received = radio.rx_packets_received.saturating_add(1);
        if dec.jammer_01 >= 0.12 {
            radio.rx_jammer_01 = radio.rx_jammer_01.max(dec.jammer_01);
            if dec.signal_q < 0.05 {
                radio.rx_jammer_packets = radio.rx_jammer_packets.saturating_add(1);
            }
        }
        if dec.signal_q >= 0.05 {
            radio.rx_voice_packets = radio.rx_voice_packets.saturating_add(1);
        }
        // Route each `(receiver_kind, receiver_id, stream_id)` into its own keyed speaker queue
        // so concurrent speakers mix simultaneously instead of concatenating sequentially.
        let gain = radio.ui.gain(&dec);
        if gain > 0.01 {
            if let Some(handle) = radio.stream_handle.as_ref() {
                push_rx_frame_to_stream(&handle.0, &dec, gain);
                radio.rx_samples_played = radio
                    .rx_samples_played
                    .saturating_add(dec.samples.len() as u64);
            } else {
                let key = (dec.receiver_kind as u8, dec.receiver_id, dec.stream_id);
                let scale = gain.clamp(0.0, 2.0) / 32768.0;
                per_stream
                    .entry(key)
                    .or_default()
                    .extend(dec.samples.iter().map(|&s| f32::from(s) * scale));
            }
            rx_any = true;
        }
    }
    if rx_any {
        radio.rx_active_s = 0.35;
    }
    if !per_stream.is_empty() {
        let mixed = mix_keyed_streams_to_i16(&per_stream);
        if !mixed.is_empty() {
            radio.rx_samples_played = radio
                .rx_samples_played
                .saturating_add(mixed.len() as u64);
            pcm_requests.write(PlayPcmFrameRequest {
                samples: mixed,
                sample_rate_hz: u32::from(AUDIO_SAMPLE_RATE_HZ),
                gain: 1.,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radio_hides_crosshair_until_closed_and_preserves_a_hidden_hud() {
        use crate::tactical::gear_ui::GearPanelKind;

        for before in [HudVisibility::Shown, HudVisibility::Hidden] {
            let mut app = App::new();
            app.insert_resource(before)
                .insert_resource(RadioEwState {
                    radio_panel_open: true,
                    ..Default::default()
                })
                .init_resource::<VehicleControlState>()
                .init_resource::<GearUiState>()
                .init_resource::<InfantryControlState>()
                .add_systems(Update, radio_crosshair);
            app.update();
            app.update();
            assert_eq!(
                *app.world().resource::<HudVisibility>(),
                HudVisibility::Hidden
            );
            app.world_mut()
                .resource_mut::<RadioEwState>()
                .radio_panel_open = false;
            app.update();
            assert_eq!(*app.world().resource::<HudVisibility>(), before);

            // EW panel, Backpack, PlateCarrier, and med_inspect_open all hide `+` and restore cleanly.
            app.world_mut().resource_mut::<RadioEwState>().ew_panel_open = true;
            app.update();
            assert_eq!(*app.world().resource::<HudVisibility>(), HudVisibility::Hidden);
            app.world_mut().resource_mut::<RadioEwState>().ew_panel_open = false;
            app.update();
            assert_eq!(*app.world().resource::<HudVisibility>(), before);

            for panel in [GearPanelKind::Backpack, GearPanelKind::PlateCarrier] {
                app.world_mut().resource_mut::<GearUiState>().active_panel = panel;
                app.update();
                assert_eq!(*app.world().resource::<HudVisibility>(), HudVisibility::Hidden);
                app.world_mut().resource_mut::<GearUiState>().active_panel = GearPanelKind::None;
                app.update();
                assert_eq!(*app.world().resource::<HudVisibility>(), before);
            }

            app.world_mut()
                .resource_mut::<InfantryControlState>()
                .med_inspect_open = true;
            app.update();
            assert_eq!(*app.world().resource::<HudVisibility>(), HudVisibility::Hidden);
            app.world_mut()
                .resource_mut::<InfantryControlState>()
                .med_inspect_open = false;
            app.update();
            assert_eq!(*app.world().resource::<HudVisibility>(), before);
        }
    }

    #[test]
    fn spectrum_does_not_cover_the_toolbar() {
        for h in [360., 480., 720., 1080., 1440., 2160.] {
            for panel in [228., 236.] {
                let top = radio_panel_top(h, panel);
                let bar = (18. * (h / 240.).floor() + 48.).max(112.);
                assert!(top > 0. && top + panel <= h - bar);
            }
        }
    }

    #[test]
    fn radio_uses_menu_server_ip_and_port_from_server_handshake() {
        let game = crate::menu::resolve_socket_addr("203.0.113.51:25565").unwrap();
        let server = Sector0ServerIp(game.ip());
        let mut world = Sector0ClientWorldState::default();
        for port in [25_565, 25_566, 49_125] {
            world.apply_server_message(&sector0_protocol::ServerMessage::RadioUdpSession(
                RadioUdpSessionMsg {
                    udp_port: port,
                    session_token: 7,
                    sample_rate_hz: AUDIO_SAMPLE_RATE_HZ,
                    frame_ms: sector0_radio::AUDIO_FRAME_MS,
                },
            ));
            let peer = server.radio_endpoint(world.radio_udp_session.unwrap());
            assert_eq!(peer, SocketAddr::from(([203, 0, 113, 51], port)));
        }
    }

    #[test]
    fn radio_tx_clock_and_keepalive_track_the_active_session() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        server
            .set_read_timeout(Some(std::time::Duration::from_secs(1)))
            .unwrap();
        let ip = server.local_addr().unwrap().ip();
        let mut world = Sector0ClientWorldState::default();
        let mut radio = RadioEwState {
            qa_test_tone_hz: Some(440.),
            ..Default::default()
        };
        let mut data = [0; MAX_UDP_AUDIO_PACKET];
        for token in [123, 456] {
            world.radio_udp_session = Some(sector0_protocol::messages::RadioUdpSessionMsg {
                udp_port: server.local_addr().unwrap().port(),
                session_token: token,
                sample_rate_hz: AUDIO_SAMPLE_RATE_HZ,
                frame_ms: sector0_radio::AUDIO_FRAME_MS,
            });
            tick_radio_udp_keepalive(0., ip, &world, &mut radio);
            let size = server.recv(&mut data).unwrap();
            let packet = sector0_radio::udp_wire::decode_udp(&data[..size]).unwrap();
            assert_eq!(packet.packet_kind, UdpPacketKind::KeepAlive);
            assert_eq!(packet.session_token, token);
        }
        for _ in 0..200 {
            tick_radio_udp_tx(0.005, &mut radio);
        }
        assert_eq!(radio.tx_packets_sent, 25);
        assert!(!radio.mic_ready());
        world.radio_udp_session = None;
        tick_radio_udp_keepalive(0., ip, &world, &mut radio);
        assert!(radio.udp_socket.is_none());
    }

    #[test]
    fn radio_freq_clamps_to_30_108_mhz_and_ew_bw_matches_mode() {
        assert_eq!(clamp_radio_freq_khz(10_000), 30_000);
        assert_eq!(clamp_radio_freq_khz(200_000), 108_000);
        assert_eq!(clamp_radio_freq_khz(88_500), 88_500);
        assert_eq!(ew_bandwidth_for_mode(1), 1_000);
        assert_eq!(ew_bandwidth_for_mode(2), 24_000);
    }

    fn radio_with_test_audio() -> (App, Entity, UdpSocket) {
        use bevy::input::mouse::MouseWheel;
        use bevy::window::{PrimaryWindow, WindowFocused};
        use sector0_protocol::messages::{RadioStateSyncMsg, RadioUdpSessionMsg};

        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let udp_port = server.local_addr().unwrap().port();
        let mut world_state = Sector0ClientWorldState::default();
        world_state.radio_state = Some(RadioStateSyncMsg {
            handheld_present: true,
            handheld_power: true,
            handheld_freq_khz: 88_000,
            handheld_vol: 0.75,
            handheld_squelch: true,
            handheld_tx: false,
            handheld_scanning: false,
            nearby_vehicle_radios: vec![],
            active_peers_tx: vec![],
        });
        world_state.radio_udp_session = Some(RadioUdpSessionMsg {
            udp_port,
            session_token: 42,
            sample_rate_hz: AUDIO_SAMPLE_RATE_HZ,
            frame_ms: sector0_radio::AUDIO_FRAME_MS,
        });

        let mut app = App::new();
        app.insert_resource(Time::<()>::default())
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .add_message::<MouseWheel>()
            .add_message::<WindowFocused>()
            .add_message::<ConnectionEnded>()
            .add_message::<crate::protocol_bridge::Sector0ServerEvent>()
            .add_message::<PlaySoundRequest>()
            .add_message::<crate::audio::InterfaceCue>()
            .add_message::<PlayPcmFrameRequest>()
            .insert_resource(world_state)
            .init_resource::<crate::vehicle::catalog::VehicleSpecCatalog>()
            .init_resource::<VehicleControlState>()
            .init_resource::<UavControlState>()
            .init_resource::<ArtilleryMapState>()
            .init_resource::<GearUiState>()
            .init_resource::<InfantryControlState>()
            .insert_resource(RadioEwState {
                qa_test_tone_hz: Some(440.),
                qa_ptt_override: Some(true),
                qa_input: Some(RadioPointer::default()),
                ..Default::default()
            })
            .add_systems(Update, poll_radio_ew_controls);
        let win_entity = app
            .world_mut()
            .spawn((Window::default(), PrimaryWindow))
            .id();
        app.world_mut().spawn(JoinedGame {
            player_id: 7,
            dimensions: vec![],
        });

        (app, win_entity, server)
    }

    #[test]
    fn saved_binding_replaces_alt_and_can_be_cleared() {
        use crate::menu::Sector0MenuState;
        let (mut app, _, _server) = radio_with_test_audio();
        app.world_mut()
            .resource_mut::<RadioEwState>()
            .qa_ptt_override = None;
        let mut menu = Sector0MenuState::default();
        menu.hud = serde_json::from_str(r#"{"radio_ptt":"KeyK"}"#).unwrap();
        app.insert_resource(menu);
        let tx = |app: &App| app.world().resource::<RadioEwState>().ptt_active;
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::AltLeft);
        app.update();
        assert!(!tx(&app), "old key must not open the microphone");
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyK);
        app.update();
        assert!(tx(&app));
        app.world_mut().resource_mut::<Sector0MenuState>().hud =
            serde_json::from_str(r#"{"radio_ptt":"Unbound"}"#).unwrap();
        app.update();
        assert!(!tx(&app));
    }

    #[test]
    fn focus_loss_drops_ptt_even_with_synthetic_test_tone_and_qa_pointer() {
        use bevy::window::WindowFocused;
        let (mut app, win_entity, _server) = radio_with_test_audio();
        // Frame 1: focused -> PTT activates cleanly with synthetic test tone.
        app.update();
        assert!(app.world().resource::<RadioEwState>().ptt_active);

        // Frame 2: single-frame focus loss event (even if window.focused restored to true) MUST drop PTT!
        app.world_mut()
            .write_message(WindowFocused {
                window: win_entity,
                focused: false,
            });
        app.world_mut()
            .write_message(WindowFocused {
                window: win_entity,
                focused: true,
            });
        app.update();
        assert!(
            !app.world().resource::<RadioEwState>().ptt_active,
            "focus loss must immediately drop PTT even with qa_test_tone_hz/qa_input"
        );

        // Frame 3: still focused, override still true -> must NOT auto-restart until released.
        app.update();
        assert!(!app.world().resource::<RadioEwState>().ptt_active);

        // Frame 4-5: release and re-press -> TX resumes.
        app.world_mut()
            .resource_mut::<RadioEwState>()
            .qa_ptt_override = Some(false);
        app.update();
        app.world_mut()
            .resource_mut::<RadioEwState>()
            .qa_ptt_override = Some(true);
        app.update();
        assert!(app.world().resource::<RadioEwState>().ptt_active);
    }

    #[test]
    fn hud_rx_frequency_tracks_active_cab_radio_not_unowned_handheld() {
        let mut radio = RadioEwState::default();
        radio.handheld_power = false;
        radio.handheld_freq_khz = 88_000;
        let cab = radio.ui.cabs.entry(4).or_default();
        cab.tune.power = true;
        cab.tune.freq = 94_200;
        cab.tune.volume = 0.75;

        let pkt = crate::audio::DecodedRadioRx {
            stream_id: 1,
            signal_q: 0.9,
            jammer_01: 0.0,
            gain: 0.8,
            receiver_kind: ReceiverKind::VehicleCab,
            receiver_id: 4,
            samples: vec![2000; 64],
        };
        let gain = radio.ui.gain(&pkt);
        assert!(gain > 0.1);
        assert_eq!(radio.active_rx_freq_khz(), 94_200);
    }

    #[test]
    fn cab_aim_and_aimed_ew_jammer_export_live_state() {
        use sector0_protocol::messages::EwJammerEntry;

        let mut radio = RadioEwState::default();
        assert!(radio.cab_aim().is_none());
        assert!(radio.aimed_ew_jammer().is_none());

        radio.cab_aim_cache = Some(CabRadioAimInfo {
            vehicle_id: 12,
            aimed: true,
            scanning: false,
            powered: false,
            is_green: true,
            anchor_px: [640.0, 360.0],
            size_px: 120.0,
        });
        let cab = radio.ui.cabs.entry(12).or_default();
        cab.tune.power = true;
        cab.tune.scanning = true;
        let info = radio.cab_aim().expect("cab aim");
        assert_eq!(info.vehicle_id, 12);
        assert!(info.aimed && info.powered && info.scanning && info.is_green);

        let mut world = Sector0ClientWorldState::default();
        world.ew_jammers.insert(
            77,
            EwJammerEntry {
                jammer_id: 77,
                owner_entity_id: 1,
                team_id: 1,
                placement_mode: 1,
                active: true,
                jam_mode: 1,
                center_freq_khz: 88_000,
                half_bw_khz: 500,
                pos: [0.0, 1.62, 3.0],
                yaw_rad: 0.0,
                attach_vehicle_id: 0,
                attach_bone: String::new(),
                attach_local_pos: [0.0; 3],
                attach_local_normal: [0.0, 1.0, 0.0],
                radius_m: 120.0,
                battery_ratio: 1.0,
                hp_ratio: 1.0,
                just_destroyed: false,
            },
        );
        let ptf = PhysicsTransform::default(); // yaw=0 -> looks +Z
        let hit = find_aimed_world_ew_jammer(&world, &ptf).expect("aimed jammer");
        assert_eq!(hit.jammer_id, 77);
        assert!(hit.active);

        let layout = ew_panel_layout(1280.0, 720.0);
        assert!(layout.panel.x >= 0.0 && layout.panel.y >= 0.0);
        assert!(layout.btn_power.w > 40.0 && layout.btn_mode.w > 40.0);
    }

    #[test]
    fn ew_panel_hydrates_world_jammer_within_3_6m_and_gates_spectrum_jammer_on_handheld() {
        use sector0_protocol::messages::EwJammerEntry;

        let mut world = Sector0ClientWorldState::default();
        // World jammer at 3.2 m (inside 3.6 m reach) with distinct settings from carried defaults.
        world.ew_jammers.insert(
            91,
            EwJammerEntry {
                jammer_id: 91,
                owner_entity_id: 99,
                team_id: 2,
                placement_mode: 1,
                active: true,
                jam_mode: 2,
                center_freq_khz: 64_500,
                half_bw_khz: 12_000,
                pos: [0.0, 1.62, 3.2],
                yaw_rad: 0.0,
                attach_vehicle_id: 0,
                attach_bone: String::new(),
                attach_local_pos: [0.0; 3],
                attach_local_normal: [0.0, 1.0, 0.0],
                radius_m: 120.0,
                battery_ratio: 0.8,
                hp_ratio: 1.0,
                just_destroyed: false,
            },
        );
        // Far jammer at 4.5 m (outside 3.6 m server reach) must NOT be targeted.
        let ptf = PhysicsTransform::default();
        let mut radio = RadioEwState::default();
        hydrate_ew_panel_on_open(&mut radio, &world, Some(&ptf), Some(7));
        assert_eq!(radio.ew_target_jammer_id, 91);
        assert!(radio.ew_active);
        assert_eq!(radio.ew_jam_mode, 2);
        assert_eq!(radio.ew_center_freq_khz, 64_500);
        assert_eq!(radio.ew_bandwidth_khz, 24_000);

        world.ew_jammers.get_mut(&91).unwrap().pos = [0.0, 1.62, 4.5];
        hydrate_ew_panel_on_open(&mut radio, &world, Some(&ptf), Some(7));
        assert_eq!(radio.ew_target_jammer_id, 0);
        assert!(!radio.ew_active);

        // Concurrent speaker streams mix simultaneously (len = 640, NOT 1280 concatenated!).
        let mut streams: HashMap<(u8, u32, u32), Vec<f32>> = HashMap::new();
        streams.insert((0, 0, 1), vec![0.25; 640]);
        streams.insert((1, 4, 2), vec![0.25; 640]);
        let mixed = mix_keyed_streams_to_i16(&streams);
        assert_eq!(mixed.len(), 640);
        assert!((f32::from(mixed[0]) / 32767.0 - 0.50).abs() < 0.01);

        // W4A push_stream_samples integration smoke check.
        let (_, handle) = kira::sound::SoundData::into_sound(
            crate::audio::radio_stream::RadioPcmStreamData,
        )
        .unwrap();
        let pkt = DecodedRadioRx {
            samples: vec![8000; 640],
            gain: 1.0,
            signal_q: 1.0,
            jammer_01: 0.0,
            receiver_kind: ReceiverKind::VehicleCab,
            receiver_id: 4,
            stream_id: 2,
        };
        push_rx_frame_to_stream(&handle, &pkt, 1.0);
    }

    #[test]
    fn spectrum_rx_jammer_gated_on_device_kind_zero_and_disconnect_clears_ew_active() {
        use mcrs_minecraft_network::client::ConnectionEnd;

        let (mut app, _, _server) = radio_with_test_audio();
        // Non-handheld spectrum (`device_kind = 2`) must NOT set `rx_jammer_01`.
        app.world_mut()
            .resource_mut::<Sector0ClientWorldState>()
            .radio_spectrum = Some(sample_qa_radio_spectrum(88_000, true));
        app.world_mut().resource_mut::<RadioEwState>().ew_active = true;
        app.update();
        assert_eq!(app.world().resource::<RadioEwState>().rx_jammer_01, 0.0);
        // Missing carried EW jammer resets `ew_active = false`.
        assert!(!app.world().resource::<RadioEwState>().ew_active);

        // Handheld spectrum (`device_kind = 0`) updates `rx_jammer_01` cleanly.
        app.world_mut()
            .resource_mut::<Sector0ClientWorldState>()
            .radio_spectrum = Some(RadioSpectrumSnapshotMsg {
            device_kind: 0,
            signal_q: 0.5,
            detune_01: 0.0,
            jammer_01: 0.65,
            rx_kind: 0,
            peaks: vec![],
            jammed_bands: vec![],
        });
        app.update();
        assert!((app.world().resource::<RadioEwState>().rx_jammer_01 - 0.65).abs() < 1e-4);

        // ConnectionEnded resets `ew_active`, `ew_panel_open`, and `rx_jammer_01`.
        {
            let mut r = app.world_mut().resource_mut::<RadioEwState>();
            r.ew_active = true;
            r.ew_panel_open = true;
        }
        app.world_mut().write_message(ConnectionEnded {
            reason: ConnectionEnd::Left,
        });
        app.update();
        let r = app.world().resource::<RadioEwState>();
        assert!(!r.ew_active);
        assert!(!r.ew_panel_open);
        assert_eq!(r.rx_jammer_01, 0.0);
    }
}
