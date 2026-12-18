mod connections;
mod frame_window;
mod sway_replay;
pub(crate) mod weather;
use sway_replay::SwayReplay;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use bevy::camera::RenderTarget;
use bevy::ecs::system::SystemParam;
use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_client::camera::PlayerCamera;
use mcrs_minecraft_client::config::MAX_VIEW_DISTANCE;
use mcrs_minecraft_client_options::ClientOptions;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_client_world::local_player::LookOverride;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_client_world::player_view::RequestedViewDistance;
use mcrs_minecraft_engine_item::{Selected, Slots};
use mcrs_minecraft_engine_world::entity::physics::{Rotation, Transform as PhysicsTransform};
use mcrs_minecraft_entity_visual::CameraMode;
use mcrs_minecraft_gui_screen::{ScreenStack, close_top_screen};
use mcrs_minecraft_item_component::{Count, CustomData, Kind};
use mcrs_minecraft_nbt::tag::NbtTag;
use mcrs_minecraft_network::client::{ClientConnection, LeaveRequest};
use mcrs_minecraft_protocol::WritePacket;
use mcrs_minecraft_protocol_game::serverbound::{
    ServerboundChatCommand, ServerboundSetCarriedItem,
};
use serde::{Deserialize, Serialize};

use sector0_protocol::ClientMessage;
use sector0_protocol::messages::{
    DeployToggleMsg, EwJammerConfigMsg, GearActionRequestMsg, IndirectAimRequestMsg,
    IndirectFireOrderMsg, LrfPingMsg, MapTileRequestEntry, MapTilesRequestMsg,
    RadioDeviceControlMsg, RadioPttStateMsg, SeatActionKind, UavCameraSwitchMsg,
    UavEquipmentActionMsg, WeaponActionRequestMsg, WeaponFireRequestMsg, WeaponStateSyncMsg,
};
use sector0_weapons::PlayerStance;

use crate::audio::{AudioMetrics, PlaySoundRequest};
use crate::infantry::catalog::ClientWeaponCatalog;
use crate::infantry::control::active_weapon_state;
use crate::infantry::state::{
    InfantryControlState, medical_state_should_show_hud, sample_injured_medical_state,
    tactical_mode_from_u8, tactical_mode_label,
};
use crate::menu::Sector0MenuState;
use crate::protocol_bridge::{Sector0ClientWorldState, send_sector0_client_message};
use crate::render::atmosphere::Sector0AtmosphereState;
use crate::render::config::{OpticsMode, Sector0RenderConfig, Sector0ShaderPreset};
use crate::render::decal_pass::Sector0DecalStore;
use crate::render::flashlight_glare::FlashlightGlareState;
use crate::render::light_cluster::{DynamicLightInput, MAX_DYNAMIC_LIGHTS, Sector0DynamicLights};
use crate::render::vfx_pass::Sector0VfxPool;
use crate::tactical::artillery::{ArtilleryMapState, sample_qa_artillery_preview};
use crate::tactical::gear_ui::{GearPanelKind, GearUiState, sample_qa_gear_preview};
use crate::tactical::physics::{CasingKind, PendingBlastWave, SecondaryPhysicsState};
use crate::tactical::radio_ew::{
    RadioEwState, clamp_radio_freq_khz, ew_bandwidth_for_mode, sample_qa_radio_spectrum,
};
use crate::tactical::uav::{UavControlState, sample_qa_uav_preview};
use crate::vehicle::catalog::VehicleSpecCatalog;
use crate::vehicle::control::{
    VehicleControlState, compute_aim_world, pick_entry_seat, pick_next_seat, send_seat_action,
    sync_player_look_to_server,
};

/// Optional local flat-world preview, in blocks above the test ground at -60.
/// No network messages or changes to the player's position.
#[derive(Debug, Deserialize)]
#[serde(try_from = "[f64; 4]")]
struct FlatCameraPose([f64; 4]);

impl TryFrom<[f64; 4]> for FlatCameraPose {
    type Error = &'static str;

    fn try_from(pose: [f64; 4]) -> Result<Self, Self::Error> {
        let [x, height, z, down] = pose;
        if x.abs() <= 256.
            && z.abs() <= 256.
            && (1.0..=256.).contains(&height)
            && (0.0..=89.9).contains(&down)
        {
            Ok(Self(pose))
        } else {
            Err("invalid flat preview pose [x, height, z, downward degrees]")
        }
    }
}

/// Constrained to the isolated flat-world visual test area.
#[derive(Debug, Deserialize)]
#[serde(try_from = "[f64; 4]")]
struct PreviewCloud([f64; 4]);

impl TryFrom<[f64; 4]> for PreviewCloud {
    type Error = &'static str;

    fn try_from([x, y, z, radius]: [f64; 4]) -> Result<Self, Self::Error> {
        if x.abs() <= 512. && z.abs() <= 512. && (-64.0..=256.).contains(&y)
            && (2.0..=10.).contains(&radius)
        {
            Ok(Self([x, y, z, radius]))
        } else {
            Err("invalid visual test cloud [x,y,z,radius]")
        }
    }
}

/// Only installed by the local offscreen probe. Normal clients use Full.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QaFoliage {
    Off,
    Static,
    #[default]
    Full,
}

/// Each comparison starts from the same complete preset. Only the local QA
/// instances can change these switches. This is separate from the user's
/// saved options and leaves the preset, status and optics intact.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Omit {
    None,
    Shadows,
    Atmosphere,
    Water,
    Lights,
    Foliage,
    All,
}

impl Omit {
    fn apply(self, cfg: &mut Sector0RenderConfig) -> QaFoliage {
        let on = self != Self::All;
        cfg.entity_shadows = on && self != Self::Shadows;
        cfg.dynamic_lights = on && self != Self::Lights;
        cfg.water_reflections = on && self != Self::Water;
        cfg.sun_rays_and_weather = on && self != Self::Atmosphere;
        if on && self != Self::Foliage {
            QaFoliage::Full
        } else {
            QaFoliage::Off
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum QaCommand {
    State,
    SwayReplay,
    SmokePreview { cloud: PreviewCloud },
    CameraSweep {
        degrees_per_s: f32,
        seconds: f32,
    },
    /// Emulate focus changes on the local, offscreen QA window only.
    WindowFocus {
        focused: bool,
        #[serde(default)]
        restore: bool,
    },
    /// Persistent, reproducible locomotion input for offscreen observer runs.
    MotionTest {
        #[serde(default)]
        forward: bool,
        #[serde(default)]
        sprint: bool,
        #[serde(default)]
        jump: bool,
        #[serde(default)]
        crouch: bool,
        #[serde(default)]
        left: bool,
    },
    Command {
        cmd: String,
    },
    Screenshot {
        path: String,
    },
    RecordBurst {
        dir: String,
        #[serde(default = "default_burst_count")]
        count: u32,
        #[serde(default = "default_burst_every")]
        every_n_frames: u32,
    },
    PlaySound {
        #[serde(default = "default_sound")]
        sound: String,
    },
    Foliage {
        mode: QaFoliage,
    },
    SetPreset {
        preset: String,
    },
    SetOptics {
        optics: String,
    },
    SetStatusFx {
        #[serde(default)]
        medical_fx: Option<[[f32;4];2]>,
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
    SpawnTestSpotlight {
        pos: [f64; 3],
        dir: [f32; 3],
        #[serde(default)]
        radius: Option<f32>,
        #[serde(default)]
        intensity: Option<f32>,
        #[serde(default)]
        outer_deg: Option<f32>,
        #[serde(default)]
        inner_deg: Option<f32>,
        #[serde(default)]
        clear: Option<bool>,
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
        ammo_slot: Option<u8>,
        #[serde(default)]
        view_yaw: Option<f32>,
        #[serde(default)]
        view_pitch: Option<f32>,
    },
    SetWeaponPreview {
        #[serde(default)]
        weapon_id: Option<String>,
        #[serde(default)]
        optic: Option<String>,
        #[serde(default)]
        muzzle: Option<String>,
        #[serde(default)]
        underbarrel: Option<String>,
        #[serde(default)]
        tactical: Option<String>,
        #[serde(default)]
        mag: Option<String>,
        #[serde(default)]
        ads: Option<bool>,
        #[serde(default)]
        mounted: Option<bool>,
        #[serde(default)]
        tactical_mode: Option<u8>,
        #[serde(default)]
        trigger_shot: Option<bool>,
        #[serde(default)]
        toast: Option<String>,
        #[serde(default)]
        walk: Option<bool>,
        #[serde(default)]
        sprint: Option<bool>,
        #[serde(default)]
        reload_state: Option<u8>,
        #[serde(default)]
        trigger_draw: Option<bool>,
    },
    PoseFrame,
    SetMedicalPreview {
        injured: bool,
    },
    SetStance {
        stance: String,
    },
    SetSwallowDemo {
        active: bool,
        #[serde(default)]
        speed: Option<f32>,
        #[serde(default)]
        hold_s: Option<f32>,
        #[serde(default)]
        slim: Option<bool>,
        #[serde(default)]
        time_s: Option<f32>,
    },
    SimulateF5Wheel {
        #[serde(default)]
        f5_presses: u32,
        #[serde(default)]
        wheel_notches: i32,
    },
    SetAcousticPreview {
        spec_id: String,
        pos: [f64;3],
        velocity: [f64;3],
        rpm:f32,
    },
    SetUavPreview {
        #[serde(default)]
        spec_id: Option<String>,
        #[serde(default)]
        flir: Option<bool>,
        #[serde(default)]
        jammer: Option<f32>,
        #[serde(default)]
        zoom_idx: Option<u8>,
        #[serde(default)]
        tablet: Option<bool>,
        #[serde(default)]
        hide_telemetry: bool,
        #[serde(default)]
        flat_pose: Option<FlatCameraPose>,
    },
    SetArtilleryPreview {
        open: bool,
        #[serde(default)]
        altitude_m: Option<f32>,
        #[serde(default)]
        ground_y: Option<f64>,
    },
    SetRadioEwPreview {
        #[serde(default)]
        panel: Option<String>,
        #[serde(default)]
        freq_khz: Option<u32>,
        #[serde(default)]
        ew_active: Option<bool>,
        #[serde(default)]
        ew_mode: Option<u8>,
        #[serde(default)]
        ptt: Option<bool>,
    },
    SetGearPreview {
        panel: String,
    },
    TriggerBlastWave {
        pos: [f64; 3],
        #[serde(default = "default_blast_tnt")]
        tnt_kg: f32,
    },
    ResetFrameStats,
    SnowFootprints,
    GpuTiming {
        enabled: bool,
        #[serde(default)]
        detailed: bool,
    },
    ProfileEffects {
        omit: Omit,
    },
    FrameReport,
    BeginMix {
        max_seconds: u32,
    },
    FinishMix {
        tag: String,
    },
    ConnectServer {
        server: String,
        #[serde(default)]
        username: Option<String>,
        #[serde(default)]
        view_distance: Option<u8>,
    },
    Disconnect,
    SetViewDistance {
        chunks: u8,
    },
    SelectSlot {
        slot: u8,
    },
    WeaponFire {
        #[serde(default)]
        ads: Option<bool>,
    },
    WeaponAction {
        action: u8,
        #[serde(default = "default_neg_one")]
        preferred_mag_slot: i8,
    },
    RadioPointer {
        #[serde(default)]
        cursor: Option<[f32;2]>,
        #[serde(default)]
        left: bool,
        #[serde(default)]
        right: bool,
        #[serde(default)]
        shift: bool,
        #[serde(default)]
        wheel: f32,
    },
    RadioControl {
        #[serde(default)]
        freq_khz: Option<u32>,
        #[serde(default)]
        power: Option<bool>,
        #[serde(default)]
        ptt: Option<bool>,
        #[serde(default)]
        test_tone_hz: Option<f32>,
        #[serde(default)]
        ew_active: Option<bool>,
        #[serde(default)]
        ew_mode: Option<u8>,
        #[serde(default)]
        ew_freq_khz: Option<u32>,
    },
    GearAction {
        action_kind: u8,
        #[serde(default)]
        param_a: u8,
        #[serde(default)]
        param_b: u8,
        #[serde(default)]
        flags: u8,
        #[serde(default)]
        open_panel: Option<String>,
    },
    ArtilleryAction {
        action: String,
        #[serde(default)]
        vehicle_id: Option<u32>,
        #[serde(default)]
        target: Option<[f64; 3]>,
        #[serde(default)]
        charge_index: Option<u8>,
        #[serde(default)]
        arc: Option<u8>,
        #[serde(default)]
        mode: Option<u8>,
    },
    UavAction {
        action: String,
        #[serde(default)]
        drone_id: Option<String>,
        #[serde(default)]
        uav_id: Option<u32>,
        #[serde(default)]
        flir: Option<bool>,
        #[serde(default)]
        zoom_idx: Option<u8>,
        #[serde(default)]
        payload_id: Option<String>,
        #[serde(default)]
        fiber_spool: Option<bool>,
    },
    InjectKey {
        key: String,
        #[serde(default)]
        down: Option<bool>,
        #[serde(default)]
        shift: bool,
    },
    TypeText {
        text: String,
    },
    InjectMouse {
        action: String,
        #[serde(default)]
        button: Option<String>,
        x: f32,
        y: f32,
        #[serde(default)]
        shift: bool,
    },
    Quit,
}

fn default_neg_one() -> i8 {
    -1
}

fn default_blast_tnt() -> f32 {
    12.0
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
fn default_burst_count() -> u32 {
    30
}
fn default_burst_every() -> u32 {
    2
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
struct QaHotbarSlotSummary {
    slot: u8,
    item_id: String,
    count: u8,
    mag_rounds: Option<i32>,
    med_charges: Option<i32>,
}

#[derive(Serialize)]
struct QaFlashlightGlareReport {
    shock_blind_01: f32,
    adapted_glare_01: f32,
    afterimage_01: f32,
    pupil_dilation_01: f32,
    adaptation_01: f32,
    total_irradiance: f32,
    los_clear: bool,
    tint_mode: f32,
}

#[derive(Serialize)]
struct QaStateResponse {
    ok: bool,
    connected: bool,
    menu_visible: bool,
    menu_server_input: String,
    menu_username_input: String,
    menu_focus: String,
    menu_status_text: String,
    menu_status_is_error: bool,
    menu_connecting: bool,
    screen_stack_len: usize,
    window_physical_size: [u32; 2],
    window_scale_factor: f32,
    foreground: Option<bool>,
    gui_scale: u32,
    gui_size: [i32; 2],
    base_fov_deg: Option<u8>,
    render_fov_deg: Option<f32>,
    vsync: Option<bool>,
    max_framerate: Option<u16>,
    benchmark_window: bool,
    frames_rendered: u64,
    avg_frame_ms: f32,
    fps_estimate: f32,
    frame_samples: usize,
    frame_ms_mean: f32,
    frame_ms_p99: f32,
    fps_mean: f32,
    fps_1pct_low: f32,
    loaded_chunks: usize,
    game_ticks: Option<i64>,
    // Registry ID, total ticks, partial tick, effective rate, orbit at tick boundary.
    world_clocks: Vec<(u16, i64, f32, f32, Option<f32>)>,
    requested_view_distance: u8,
    sector0_packets_total: u64,
    sector0_decode_errors: u64,
    npcs: Vec<serde_json::Value>,
    player_bodies: Vec<serde_json::Value>,
    life_states: Vec<serde_json::Value>,
    vehicle_states_received: u64,
    last_message_kind: String,
    vehicles: Vec<QaVehicleSummary>,
    preset: String,
    optics: String,
    active_particles: usize,
    active_clouds: usize,
    cloud_samples: Vec<(u32, f32, [f64; 3])>,
    cloud_density: Vec<(u32, u32, u32, usize)>,
    cloud_stamp: (u32, Option<u32>),
    environment_stamp: (u32, Option<u32>),
    decor: Option<u32>,
    active_decals: usize,
    weather_particles: weather::WeatherFrame,
    snow_footprints_lr: [usize; 2],
    weather_levels: [f32; 4],
    active_test_lights: usize,
    headlights_forced: bool,
    audio_backend_ready: bool,
    qa_mix_ready: bool,
    pcm_submitted: u64,
    pcm_skipped: u64,
    observer_loops: usize,
    loudest_observer_gain: f32,
    loudest_observer_pan: f32,
    observer_acoustics: [f32;4],
    room_openness: f32,
    room_reflections: usize,
    room_tail: f32,
    room_dsp_us: f32,
    sounds_played_total: u64,
    fall_sounds_started: u64,
    last_fall_sound: Option<&'static str>,
    steps_started: u64,
    last_step: Option<&'static str>,
    voxel_clods: usize,
    blood_decals: usize,
    bloody_track_decals: usize,
    dropped_weapons: usize,
    npc_voices_started: u64,
    npc_voices_cancelled: u64,
    npc_voices_active: usize,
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
    mg_mag_ammo: Vec<u16>,
    mg_reserve_ammo: Vec<u16>,
    mg_reload_progress: Vec<f32>,
    mcrs_camera_mode: String,
    hotbar_slot: u8,
    hotbar_items: Vec<QaHotbarSlotSummary>,
    active_weapon_id: Option<String>,
    bipod_action: u8,
    bipod_confirmed: bool,
    aim_angles: Option<[f32; 2]>,
    held_lag_deg: [f32; 3],
    weapon_mag_count: u16,
    weapon_chamber: u8,
    weapon_reload_state: u8,
    ads_progress: f32,
    stance: String,
    tactical_mode: String,
    parkour: Option<(String, f32, bool)>,
    roll_progress: Option<f32>,
    medical_injured: bool,
    player_pos: Option<[f64; 3]>,
    medical_detailed_count: usize,
    medical_actions: Vec<serde_json::Value>,
    medical_inspection: bool,
    medical_inspected_actor: Option<(u8, u32)>,
    medical_local_masks: Option<[u8; 7]>,
    medical_total_hp: Option<f32>,
    xray_active: bool,
    flashlight_active: bool,
    flashlight_glare: Option<QaFlashlightGlareReport>,
    uav_count: usize,
    bench_battery: Option<String>,
    uav_owners: Vec<(u32, u32, String)>,
    pilot_pose: Vec<(u32, bool, bool, [f32; 4])>,
    uav_render_positions: Vec<(u32, [f64; 3])>,
    uav_render_fov: Option<f32>,
    uav_render_eye: Option<([f64; 3], [f32; 3])>,
    worst_frame_ms: f32,
    uav_render_tilt: Option<f32>,
    uav_ids: Vec<u32>,
    active_uav_feed_id: Option<u32>,
    camera_link: Option<f32>,
    uav_tablet_open: bool,
    uav_tablet_spec: String,
    uav_tablet_wp_count: usize,
    uav_tablet_target_set: bool,
    artillery_map_open: bool,
    artillery_fire_mode: u8,
    artillery_target_count: usize,
    artillery_trajectory_view: bool,
    artillery_tiles_cached: usize,
    artillery_solution_feasible: Option<bool>,
    cursor_grabbed: bool,
    radio_panel: serde_json::Value,
    radio_freq_khz: u32,
    radio_power: bool,
    radio_mic_ready: bool,
    radio_mic_device: Option<String>,
    radio_tx_packets: u64,
    radio_rx_packets: u64,
    radio_rx_voice_packets: u64,
    radio_rx_jammer_packets: u64,
    radio_rx_samples_played: u64,
    radio_rx_active: bool,
    radio_jammer_01: f32,
    ew_active: bool,
    gear_panel: String,
    worn_helmet: String,
    worn_vest: String,
    worn_backpack: String,
    backpack_items: usize,
    remote_weapons_count: usize,
    remote_gear_count: usize,
    active_casings: usize,
    delayed_sounds_pending: usize,
    swallow_demo: Option<crate::render::geo_gbuffer::swallow::demo::SwallowDemoTelemetry>,
}

struct PendingQaRequest {
    cmd: QaCommand,
    reply: Sender<String>,
}

#[derive(Clone, Debug)]
struct ActiveBurstCapture {
    dir: PathBuf,
    next_index: u32,
    remaining: u32,
    every_n_frames: u32,
    countdown: u32,
}

#[derive(Resource)]
pub(crate) struct QaBridgeInbox {
    gpu: crate::render::gpu_timers::GpuSamples,
    rx: Arc<Mutex<Receiver<PendingQaRequest>>>,
    frames_rendered: u64,
    ema_frame_ms: f32,
    frame_ms_ring: VecDeque<f32>,
    run: frame_window::Window,
    burst_times_ms: Vec<f64>,
    burst_view: Vec<serde_json::Value>,
    burst: Option<ActiveBurstCapture>,
    qa_shot_seq: u32,
    pending_key_releases: Vec<KeyCode>,
    pending_mouse_releases: Vec<MouseButton>,
    sweep: Option<CameraSweep>,
    replay: Option<SwayReplay>,
}

/// Drive an offscreen camera every rendered frame, independent of the rate
/// at which the test harness can ask for screenshots over TCP.
struct CameraSweep {
    speed: f32,
    remaining: f32,
}

impl CameraSweep {
    fn new(speed: f32, seconds: f32) -> Option<Self> {
        (speed.abs() <= 1000. && (0.01..=5.).contains(&seconds)).then_some(Self {
            speed,
            remaining: seconds,
        })
    }

    fn step(&mut self, dt: f32) -> f32 {
        let span = dt.max(0.).min(self.remaining);
        self.remaining -= span;
        span * self.speed
    }
}

#[derive(Resource)]
struct QaMotion([bool; 5]);

fn drive_qa_motion(
    input: Option<Res<QaMotion>>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut commands: Commands,
) {
    let Some(input) = input else { return };
    let codes = [
        KeyCode::KeyW,
        KeyCode::ControlLeft,
        KeyCode::Space,
        KeyCode::ShiftLeft,
        KeyCode::KeyA,
    ];
    for (key, on) in codes.into_iter().zip(input.0) {
        if on {
            keys.press(key);
        } else {
            keys.release(key);
        }
    }
    if !input.0.contains(&true) {
        commands.remove_resource::<QaMotion>();
    }
}

/// A non-interactive, time-bounded window for foreground measurements.
/// Only installed in a local debug process. Never simulate window focus.
#[derive(Resource)]
struct LocalBenchmark;

pub fn install_benchmark(app: &mut App, seconds: u32) {
    app.insert_resource(LocalBenchmark)
        .add_systems(
            PreUpdate,
            (|mut keys: ResMut<ButtonInput<KeyCode>>,
              mut mouse: ResMut<ButtonInput<MouseButton>>,
              mut movement: ResMut<bevy::input::mouse::AccumulatedMouseMotion>| {
                keys.reset_all();
                mouse.reset_all();
                movement.delta = Vec2::ZERO;
            })
            .after(bevy::input::InputSystems)
            .before(drive_qa_motion),
        )
        .add_systems(
            Last,
            move |clock: Res<Time<Real>>,
                  mut cursor: Query<&mut CursorOptions, With<PrimaryWindow>>,
                  mut exit: MessageWriter<AppExit>| {
                for mut c in &mut cursor {
                    c.grab_mode = bevy::window::CursorGrabMode::None;
                    c.visible = true;
                }
                if clock.elapsed_secs_f64() >= f64::from(seconds) {
                    exit.write(AppExit::Success);
                }
            },
        );
}

pub struct Sector0QaBridgePlugin {
    pub port: u16,
}

impl Plugin for Sector0QaBridgePlugin {
    fn build(&self, app: &mut App) {
        // Optional QA fixture for checking skin continuity on offline peers.
        // Never replace a supplied skin or load paths from network messages.
        use mcrs_minecraft_entity_render::{PlayerSkin, SkinImage};
        use mcrs_minecraft_entity_visual::PlayerPoseTicks;
        if let Some(path) = std::env::var_os("SECTOR0_QA_PEER_SKIN")
            && let Ok(bytes) = std::fs::read(path)
            && let Ok(skin) = SkinImage::from_png(&bytes)
        {
            app.add_systems(
                Update,
                move |mut commands: Commands,
                      players: Query<Entity, (With<PlayerPoseTicks>, Without<PlayerSkin>)>| {
                    for peer in &players {
                        commands.entity(peer).try_insert(PlayerSkin(skin.clone()));
                    }
                },
            );
        }
        let (tx, rx) = mpsc::channel::<PendingQaRequest>();
        let port = self.port;
        let status = connections::listen(port, move |line| {
            let cmd = match serde_json::from_str::<QaCommand>(line) {
                Ok(cmd) => cmd,
                Err(err) => return qa_err(err),
            };
            let (reply, result) = mpsc::channel();
            if tx.send(PendingQaRequest { cmd, reply }).is_err() {
                return qa_err("client exiting");
            }
            match result.recv_timeout(std::time::Duration::from_secs(30)) {
                Ok(response) => response,
                Err(mpsc::RecvTimeoutError::Disconnected) => qa_err("channel closed"),
                Err(mpsc::RecvTimeoutError::Timeout) => qa_err("client reply timeout"),
            }
        });
        match status {
            Ok(()) => tracing::info!(port, "sector0_client QA TCP bridge listening on 127.0.0.1"),
            Err(err) => tracing::warn!(port, %err, "could not start QA TCP bridge"),
        }

        let gpu = crate::render::gpu_timers::GpuSamples::default();
        if let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp) {
            render.insert_resource(gpu.clone());
        }
        app.init_resource::<weather::WeatherProbe>();
        app.insert_resource(QaBridgeInbox {
            gpu,
            rx: Arc::new(Mutex::new(rx)),
            frames_rendered: 0,
            ema_frame_ms: 16.67,
            frame_ms_ring: VecDeque::with_capacity(600),
            run: frame_window::Window::default(),
            burst_times_ms: Vec::new(),
            burst_view: Vec::new(),
            burst: None,
            qa_shot_seq: 1,
            pending_key_releases: Vec::new(),
            pending_mouse_releases: Vec::new(),
            sweep: None,
            replay: None,
        })
        .add_systems(
            Update,
            process_qa_requests
                .before(crate::creative::select_group)
                .before(crate::tactical::radio_ew::poll_radio_ew_controls)
                .before(crate::vehicle::control::poll_vehicle_controls)
                .before(crate::infantry::control::poll_infantry_controls)
                .before(crate::tactical::uav::poll_uav_controls)
                .before(close_top_screen),
        )
        .add_systems(PreUpdate, drive_qa_motion.after(bevy::input::InputSystems));
    }
}

#[derive(SystemParam)]
struct QaRenderParams<'w> {
    real_clock: Res<'w, Time<Real>>,
    game_time: Option<Res<'w, mcrs_minecraft_client_world::clock_sync::ClientGameTime>>,
    clocks: Option<Res<'w, mcrs_minecraft_environment::WorldClocks>>,
    render_cfg: ResMut<'w, Sector0RenderConfig>,
    lights: ResMut<'w, Sector0DynamicLights>,
    flashlight_glare: Option<Res<'w, FlashlightGlareState>>,
    decals: ResMut<'w, Sector0DecalStore>,
    dropped_weapons: Option<Res<'w, crate::render::geo_gbuffer::DroppedWeapons>>,
    vfx: ResMut<'w, Sector0VfxPool>,
    weather: Res<'w, weather::WeatherProbe>,
    swallow_demo: Option<ResMut<'w, crate::render::geo_gbuffer::swallow::demo::SwallowDemoState>>,
    visual_events: MessageWriter<'w, crate::protocol_bridge::Sector0ServerEvent>,
    atm: ResMut<'w, Sector0AtmosphereState>,
}

#[derive(SystemParam)]
struct QaInfantryParams<'w, 's> {
    inf: ResMut<'w, InfantryControlState>,
    weapon_catalog: Res<'w, ClientWeaponCatalog>,
    cam_mode: Option<ResMut<'w, CameraMode>>,
    selected_q: Query<'w, 's, &'static mut Selected, With<Player>>,
    uav: ResMut<'w, UavControlState>,
    arty: ResMut<'w, ArtilleryMapState>,
    radio: ResMut<'w, RadioEwState>,
    gear_ui: ResMut<'w, GearUiState>,
    phys: ResMut<'w, SecondaryPhysicsState>,
}

#[derive(SystemParam)]
struct QaWorldExtraParams<'w, 's> {
    pose_probe: Option<Res<'w, crate::render::geo_gbuffer::PoseProbe>>,
    benchmark: Option<Res<'w, LocalBenchmark>>,
    mix: Option<Res<'w, crate::audio::qa_mix::Probe>>,
    server_ip: Option<Res<'w, crate::tactical::radio_ew::Sector0ServerIp>>,
    projections: Query<'w, 's, &'static Projection, With<PlayerCamera>>,
    npcs: Option<Res<'w, crate::render::geo_gbuffer::NpcActors>>,
    bodies: Option<Res<'w, crate::render::geo_gbuffer::PlayerBodies>>,
    columns: Option<Res<'w, ColumnStore>>,
    blocks: Option<Res<'w, Blocks>>,
    options: Option<ResMut<'w, ClientOptions>>,
    req_vd: Option<ResMut<'w, RequestedViewDistance>>,
    menu: Option<ResMut<'w, Sector0MenuState>>,
    screen_stack: Option<Res<'w, ScreenStack>>,
    joined: Query<'w, 's, &'static JoinedGame>,
    player_slots: Query<'w, 's, &'static Slots, With<Player>>,
    stacks: Query<
        'w,
        's,
        (
            Option<&'static Count>,
            Option<&'static Kind>,
            Option<&'static CustomData>,
        ),
    >,
    keys: ResMut<'w, ButtonInput<KeyCode>>,
    key_events: MessageWriter<'w, KeyboardInput>,
    leave_requests: MessageWriter<'w, LeaveRequest>,
    mouse_buttons: ResMut<'w, ButtonInput<MouseButton>>,
    gui_pointer: ResMut<'w,mcrs_minecraft_gui_scene::GuiPointer>,
    gui_size: Res<'w,mcrs_minecraft_gui_scene::GuiSize>,
    cursor_events: MessageWriter<'w, bevy::window::CursorMoved>,
    mouse_events: MessageWriter<'w, bevy::input::mouse::MouseButtonInput>,
    wheel_events: MessageWriter<'w, bevy::input::mouse::MouseWheel>,
    focus_events: MessageWriter<'w, bevy::window::WindowFocused>,
    primary_win:
        Query<'w, 's, (Entity, &'static mut Window, &'static CursorOptions), With<PrimaryWindow>>,
}

#[allow(clippy::too_many_arguments)]
fn process_qa_requests(
    mut commands: Commands,
    time: Res<Time>,
    mut inbox: ResMut<QaBridgeInbox>,
    world_state: Res<Sector0ClientWorldState>,
    mut render: QaRenderParams,
    mut infantry: QaInfantryParams,
    mut ctrl: ResMut<VehicleControlState>,
    catalog: Res<VehicleSpecCatalog>,
    audio_metrics: Res<AudioMetrics>,
    mut sound_requests: MessageWriter<PlaySoundRequest>,
    mut connections: Query<(Entity, &mut ClientConnection)>,
    cameras: Query<&RenderTarget, With<PlayerCamera>>,
    mut player_q: Query<&mut PhysicsTransform, With<Player>>,
    mut extra: QaWorldExtraParams,
    mut exit: MessageWriter<AppExit>,
) {
    let columns = &extra.columns;
    let blocks = &extra.blocks;
    let render_cfg = &mut render.render_cfg;
    let lights = &mut render.lights;
    let decals = &mut render.decals;
    let vfx = &mut render.vfx;
    let atm = &mut render.atm;
    let mix = extra.mix.as_deref().filter(|probe| {
        let local = extra.server_ip.as_ref().is_some_and(|s| s.0.is_loopback())
            && extra.joined.single().is_ok()
            && audio_metrics.backend_ready;
        if !local {
            probe.discard();
        }
        local
    });
    inbox.frames_rendered = inbox.frames_rendered.saturating_add(1);
    if let Some(trace) = &mut inbox.replay
        && !trace.done()
        && let Some(mut ptf) = player_q.iter_mut().next()
    {
        let lag = [infantry.inf.sway_lag_yaw_deg, infantry.inf.sway_lag_roll_deg];
        let delta = trace.next(time.delta_secs(), lag);
        let yaw = (ptf.rotation.yaw() + delta + 180.).rem_euclid(360.) - 180.;
        ptf.rotation = Rotation::new(yaw, ptf.rotation.pitch());
    }
    if let Some(sweep) = &mut inbox.sweep {
        let delta = sweep.step(time.delta_secs());
        if let Some(mut ptf) = player_q.iter_mut().next() {
            let yaw = (ptf.rotation.yaw() + delta + 180.).rem_euclid(360.) - 180.;
            ptf.rotation = Rotation::new(yaw, ptf.rotation.pitch());
        }
        if sweep.remaining <= 0. {
            inbox.sweep = None;
        }
    }
    for kc in inbox.pending_key_releases.drain(..) {
        extra.keys.release(kc);
    }
    for mb in inbox.pending_mouse_releases.drain(..) {
        extra.mouse_buttons.release(mb);
        if let Some((window,_,_))=extra.primary_win.iter().next(){
            extra.mouse_events.write(bevy::input::mouse::MouseButtonInput{window,button:mb,state:ButtonState::Released});
        }
    }
    // Virtual time clamps long frames and may pause when a menu opens.
    let dt = render.real_clock.delta_secs_f64() * 1_000.;
    let focus = match cameras.iter().next() {
        Some(RenderTarget::Window(_)) => extra.primary_win.iter().next().map(|(_, win, _)| win.focused),
        _ => None,
    };
    let fov = extra.projections.iter().find_map(|p| match p {
        Projection::Perspective(lens) => Some(lens.fov.to_degrees()),
        _ => None,
    });
    inbox.run.observe(dt, focus);
    let dt_ms = dt as f32;
    if dt_ms.is_finite() && dt_ms > 0.0 {
        inbox.ema_frame_ms = inbox.ema_frame_ms * 0.9 + dt_ms * 0.1;
        if inbox.frame_ms_ring.len() >= 600 {
            inbox.frame_ms_ring.pop_front();
        }
        inbox.frame_ms_ring.push_back(dt_ms);
    }

    // Step active sequential PNG burst capture (for smooth high-FPS comparison videos).
    if let Some(mut burst) = inbox.burst.take() {
        if burst.countdown == 0 {
            inbox.burst_times_ms.push(render.real_clock.elapsed_secs_f64() * 1_000.);
            let player = player_q.iter().next();
            let frame = inbox.frames_rendered;
            inbox.burst_view.push(serde_json::json!({
                "frame":frame, "game_tick":render.game_time.as_deref().and_then(|t| t.0),
                "unix_us": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                    .ok().map(|v| v.as_micros()),
                "pos":player.map(|p| p.translation.to_array()),
                "look":player.map(|p| [p.rotation.yaw(), p.rotation.pitch()]),
                "fov":fov, "focus":focus,
                "environment":vfx.cloud_stamp,
            }));
            let target_path = burst.dir.join(format!("frame_{:04}.png", burst.next_index));
            let mut entity = match cameras.iter().next() {
                Some(RenderTarget::Image(img)) => {
                    commands.spawn(Screenshot::image(img.handle.clone()))
                }
                _ => commands.spawn(Screenshot::primary_window()),
            };
            entity.observe(save_to_disk(target_path));
            burst.next_index += 1;
            burst.remaining = burst.remaining.saturating_sub(1);
            burst.countdown = burst.every_n_frames.saturating_sub(1);
        } else {
            burst.countdown -= 1;
        }
        if burst.remaining > 0 {
            inbox.burst = Some(burst);
        }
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
                let (frame_ms_mean, frame_ms_p99, fps_mean, fps_1pct_low) =
                    if inbox.frame_ms_ring.is_empty() {
                        (inbox.ema_frame_ms, inbox.ema_frame_ms, fps, fps)
                    } else {
                        let mut sorted: Vec<f32> = inbox.frame_ms_ring.iter().copied().collect();
                        sorted.sort_by(|a, b| a.total_cmp(b));
                        let mean = sorted.iter().sum::<f32>() / sorted.len() as f32;
                        let p99_idx = ((sorted.len() as f32 * 0.99).ceil() as usize)
                            .saturating_sub(1)
                            .min(sorted.len() - 1);
                        let p99 = sorted[p99_idx];
                        let worst_n = (sorted.len() / 100).max(1);
                        let worst_mean =
                            sorted[sorted.len() - worst_n..].iter().sum::<f32>() / worst_n as f32;
                        (
                            mean,
                            p99,
                            if mean > 0.001 { 1000.0 / mean } else { 0.0 },
                            if worst_mean > 0.001 {
                                1000.0 / worst_mean
                            } else {
                                0.0
                            },
                        )
                    };
                let mut hotbar_items = Vec::new();
                if let Some(slots) = extra.player_slots.iter().next() {
                    for i in 0..9usize {
                        if let Some(ent) = slots.get(i)
                            && let Ok((cnt, kind, cd)) = extra.stacks.get(ent)
                        {
                            let mut item_id = String::new();
                            let mut mag_rounds = None;
                            if let Some(cd) = cd {
                                if let Some(s) = cd.0.get_string("sector0_item_id") {
                                    item_id = s.to_owned();
                                }
                                if let Some(NbtTag::ByteArray(bytes)) =
                                    cd.0.get("sector0_mag_rounds")
                                {
                                    mag_rounds =
                                        Some(bytes.iter().filter(|&&b| b > 0).count() as i32);
                                } else if let Some(r) = cd.0.get_int("sector0_ammo_count") {
                                    mag_rounds = Some(r);
                                }
                            }
                            if item_id.is_empty()
                                && let Some(k) = kind
                                && k.0 != 0
                            {
                                item_id = format!("vanilla_{}", k.0);
                            }
                            if !item_id.is_empty() {
                                hotbar_items.push(QaHotbarSlotSummary {
                                    slot: i as u8,
                                    item_id,
                                    count: cnt.map_or(1, |c| c.get()),
                                    mag_rounds,
                                    med_charges: cd.and_then(|data|data.0.get_int("sector0_med_charges")),
                                });
                            }
                        }
                    }
                }
                let local_pid = extra
                    .joined
                    .iter()
                    .next()
                    .and_then(|j| u32::try_from(j.player_id).ok());
                let local_gear = local_pid.and_then(|pid| world_state.player_gear.get(&pid));
                let active_ws = active_weapon_state(&world_state, &infantry.inf);
                let seated_rec = ctrl
                    .seated_vehicle_id
                    .and_then(|vid| world_state.vehicles.get(&vid));
                let (win_phys, win_sf) = extra
                    .primary_win
                    .iter()
                    .next()
                    .map(|(_, w, _)| ([w.physical_width(), w.physical_height()], w.scale_factor()))
                    .unwrap_or(([1280, 720], 1.0));
                let menu_ref = extra.menu.as_deref();
                let resp = QaStateResponse {
                    ok: true,
                    connected: !connections.is_empty(),
                    menu_visible: menu_ref.is_some_and(|m| m.visible),
                    menu_server_input: menu_ref
                        .map_or_else(String::new, |m| m.server_input.clone()),
                    menu_username_input: menu_ref
                        .map_or_else(String::new, |m| m.username_input.clone()),
                    menu_focus: menu_ref.map_or_else(String::new, |m| m.focus.as_str().to_owned()),
                    menu_status_text: menu_ref.map_or_else(String::new, |m| m.status_text.clone()),
                    menu_status_is_error: menu_ref.is_some_and(|m| m.status_is_error),
                    menu_connecting: menu_ref.is_some_and(|m| m.connecting),
                    screen_stack_len: extra
                        .screen_stack
                        .as_deref()
                        .map_or(0, |s| s.iter().count()),
                    window_physical_size: win_phys,
                    window_scale_factor: win_sf,
                    foreground: focus,
                    gui_scale: extra.gui_size.scale,
                    gui_size: [extra.gui_size.width, extra.gui_size.height],
                    base_fov_deg: extra.options.as_deref().map(|o| o.fov),
                    render_fov_deg: fov,
                    vsync: extra.options.as_deref().map(|o| o.vsync),
                    max_framerate: extra.options.as_deref().map(|o| o.max_framerate),
                    benchmark_window: extra.benchmark.is_some(),
                    frames_rendered: inbox.frames_rendered,
                    avg_frame_ms: inbox.ema_frame_ms,
                    fps_estimate: fps,
                    frame_samples: inbox.frame_ms_ring.len(),
                    frame_ms_mean,
                    frame_ms_p99,
                    fps_mean,
                    fps_1pct_low,
                    loaded_chunks: columns.as_deref().map_or(0, |c| c.len()),
                    game_ticks: render.game_time.as_deref().and_then(|time| time.0),
                    world_clocks: render.clocks.as_deref().into_iter()
                        .flat_map(|clocks| clocks.iter())
                        .map(|(id, c)| (
                            id.number(), c.total_ticks, c.partial_tick,
                            if c.paused { 0. } else { c.rate },
                            crate::render::shadow_pass::day_clock_angle(*c, 1.),
                        )).collect(),
                    requested_view_distance: extra.req_vd.as_deref().map_or(0, |v| v.0),
                    sector0_packets_total: world_state.received_packets_total,
                    sector0_decode_errors: world_state.decode_errors_total,
                    npcs: extra.npcs.as_ref().map(|n| n.report()).unwrap_or_default(),
                    player_bodies: extra.bodies.as_ref().map(|b| b.report()).unwrap_or_default(),
                    life_states: world_state.player_medical.iter().map(|(id,m)|serde_json::json!({
                        "id":id,"state":format!("{:?}",m.life_state),"local":local_pid==Some(*id),
                    })).collect(),
                    vehicle_states_received: world_state.vehicle_states_received,
                    last_message_kind: world_state.last_message_kind.clone(),
                    vehicles,
                    preset: render_cfg.preset.as_str().to_owned(),
                    optics: render_cfg.optics.as_str().to_owned(),
                    active_particles: vfx.particles.len(),
                    active_clouds: vfx.smoke_clouds.len(),
                    cloud_samples: vfx.smoke_clouds.iter().map(|cloud| cloud.sample()).collect(),
                    cloud_density: vfx.smoke_clouds.iter().map(|cloud| cloud.density_info()).collect(),
                    cloud_stamp: vfx.cloud_stamp,
                    environment_stamp: world_state.environment.stamp(),
                    decor: world_state.environment.decor(),
                    active_decals: decals.decals.len(),
                    weather_particles: render.weather.snapshot(),
                    snow_footprints_lr: weather::footprints(decals),
                    weather_levels: [atm.rain_level, atm.thunder_level, atm.snow_cover, atm.blizzard_haze],
                    active_test_lights: lights.test_lights.len(),
                    headlights_forced: lights.force_vehicle_headlights,
                    audio_backend_ready: audio_metrics.backend_ready,
                    qa_mix_ready: mix.is_some(),
                    pcm_submitted: audio_metrics.pcm_submitted,
                    pcm_skipped: audio_metrics.pcm_skipped,
                    observer_loops: audio_metrics.observer_loops,
                    loudest_observer_gain: audio_metrics.loudest_observer_gain,
                    loudest_observer_pan: audio_metrics.loudest_observer_pan,
                    observer_acoustics: audio_metrics.observer_acoustics,
                    room_openness: audio_metrics.room_openness,
                    room_reflections: audio_metrics.room_reflections,
                    room_tail: audio_metrics.room_tail,
                    room_dsp_us: audio_metrics.room_dsp_us,
                    sounds_played_total: audio_metrics.sounds_played_total,
                    fall_sounds_started: audio_metrics.fall_sounds_started,
                    last_fall_sound: audio_metrics.last_fall_sound,
                    steps_started: audio_metrics.steps_started,
                    last_step: audio_metrics.last_step,
                    voxel_clods: vfx.particles.iter().filter(|p| {
                        p.kind == crate::render::vfx_pass::ParticleKind::VoxelClod
                    }).count(),
                    blood_decals: decals.decals.iter().filter(|d| {
                        d.kind == crate::render::decal_pass::DecalKind::BloodDecal
                    }).count(),
                    bloody_track_decals: decals.decals.iter().filter(|d| {
                        d.kind == crate::render::decal_pass::DecalKind::BloodyTrackMark
                    }).count(),
                    dropped_weapons: render
                        .dropped_weapons
                        .as_deref()
                        .map_or(0, |d| d.iter_draws().count()),
                    npc_voices_started: audio_metrics.npc_voices_started,
                    npc_voices_cancelled: audio_metrics.npc_voices_cancelled,
                    npc_voices_active: audio_metrics.npc_voices_active,
                    cached_clips: audio_metrics.cached_clips,
                    seated_vehicle_id: ctrl.seated_vehicle_id,
                    seated_seat_id: ctrl.seated_seat_id.clone(),
                    camera_mode: ctrl.camera_mode.as_str().to_owned(),
                    first_person_optics: ctrl.first_person_optics,
                    zoom_factor: seated_rec
                        .map(|r| ctrl.current_zoom_factor(&catalog, &r.spec_id))
                        .unwrap_or(1.0),
                    speed_kmh: seated_rec.map(|r| r.speed_kmh()).unwrap_or(0.0),
                    gear: seated_rec.map(|r| r.gear).unwrap_or(0),
                    reload_progress: seated_rec.map(|r| r.reload_progress).unwrap_or(1.0),
                    lrf_distance_m: seated_rec.and_then(|r| r.lrf_distance_m),
                    mg_mag_ammo: seated_rec
                        .map(|r| r.mg_mag_ammo.clone())
                        .unwrap_or_default(),
                    mg_reserve_ammo: seated_rec
                        .map(|r| r.mg_reserve_ammo.clone())
                        .unwrap_or_default(),
                    mg_reload_progress: seated_rec
                        .map(|r| r.mg_reload_progress.clone())
                        .unwrap_or_default(),
                    mcrs_camera_mode: infantry
                        .cam_mode
                        .as_deref()
                        .map(|m| format!("{m:?}"))
                        .unwrap_or_else(|| "None".to_owned()),
                    hotbar_slot: infantry.selected_q.iter().next().map(|s| s.0).unwrap_or(0),
                    hotbar_items,
                    active_weapon_id: active_ws.map(|w| w.weapon_id.clone()),
                    bipod_action: infantry.inf.bipod.action,
                    bipod_confirmed: infantry.inf.bipod_confirmed,
                    aim_angles: player_q.iter().next().map(|p| [p.rotation.yaw(), p.rotation.pitch()]),
                    held_lag_deg: [
                        infantry.inf.sway_lag_yaw_deg,
                        infantry.inf.sway_lag_pitch_deg,
                        infantry.inf.sway_lag_roll_deg,
                    ],
                    weapon_mag_count: active_ws.map_or(0, |w| u16::from(w.mag_count)),
                    weapon_chamber: active_ws.map_or(0, |w| w.chamber_ammo_id),
                    weapon_reload_state: active_ws.map_or(0, |w| w.reload_state),
                    ads_progress: infantry.inf.ads_progress_01,
                    stance: format!("{:?}", infantry.inf.stance),
                    parkour: infantry
                        .inf
                        .parkour
                        .as_ref()
                        .map(|pk| (format!("{:?}", pk.kind), pk.progress_01(), pk.confirmed)),
                    roll_progress: infantry.inf.roll.map(|r| r.progress()),
                    tactical_mode: tactical_mode_label(infantry.inf.tactical_mode).to_owned(),
                    medical_injured: infantry
                        .inf
                        .qa
                        .medical_override
                        .as_ref()
                        .is_some_and(medical_state_should_show_hud)
                        || world_state.player_medical_detailed.values().any(|d| {
                            d.life_state != sector0_protocol::LifeStateKind::Alive
                                || d.zones
                                    .iter()
                                    .any(|z| !z.wounds.is_empty() || z.hp + 0.5 < z.base_max_hp)
                        }),
                    player_pos: player_q
                        .iter()
                        .next()
                        .map(|ptf| [ptf.translation.x, ptf.translation.y, ptf.translation.z]),
                    medical_detailed_count: world_state.player_medical_detailed.len(),
                    medical_actions: world_state.medical_timelines.keys().filter_map(|&id| {
                        let m=world_state.medical_pose(id)?;
                        Some(serde_json::json!({"actor":id,"local":Some(id)==local_pid,"target":m.target_id,
                            "zone":m.zone as u8,"item":m.item_id,"progress":m.progress_01,"weight":m.weight_01,
                            "completed":m.completed,"duration_ticks":m.duration_ticks,"session":m.session_id}))
                    }).collect(),
                    medical_inspection: infantry.inf.med_inspect_open,
                    medical_inspected_actor: infantry.inf.med_inspect_target
                        .filter(|&target| world_state.medical_inspect_for(target).is_some()),
                    medical_local_masks: local_pid.and_then(|pid|world_state.player_medical_detailed.get(&pid))
                        .map(|s|std::array::from_fn(|i|s.zones[i].dressings_mask)),
                    medical_total_hp: world_state
                        .player_medical_detailed
                        .values()
                        .next()
                        .map(|d| d.zones.iter().map(|z| z.hp.max(0.0)).sum::<f32>()),
                    xray_active: world_state.latest_xray_hit.is_some(),
                    flashlight_active: lights.infantry_flashlight.is_some(),
                    flashlight_glare: render.flashlight_glare.as_deref().map(|g| {
                        QaFlashlightGlareReport {
                            shock_blind_01: g.shock_blind_01,
                            adapted_glare_01: g.adapted_glare_01,
                            afterimage_01: g.afterimage_01,
                            pupil_dilation_01: g.pupil_dilation_01,
                            adaptation_01: g.adaptation_01,
                            total_irradiance: g.total_irradiance,
                            los_clear: g.los_clear,
                            tint_mode: g.tint_mode,
                        }
                    }),
                    uav_count: world_state.uavs.len(),
                    bench_battery: world_state.bench_snapshot.as_ref().map(|s| {
                        if s.battery_installed {
                            s.drone_id.clone()
                        } else {
                            String::new()
                        }
                    }),
                    uav_owners: world_state
                        .uavs
                        .values()
                        .map(|u| (u.uav_id, u.owner_entity_id, format!("{:?}", u.flight_phase)))
                        .collect(),
                    pilot_pose: world_state
                        .peer_uav_visuals
                        .iter()
                        .map(|(&id, p)| {
                            (
                                id,
                                p.goggles_worn,
                                p.goggles_down,
                                [
                                    p.stick_left_x,
                                    p.stick_left_y,
                                    p.stick_right_x,
                                    p.stick_right_y,
                                ],
                            )
                        })
                        .collect(),
                    uav_render_positions: world_state
                        .uavs
                        .values()
                        .map(|u| (u.uav_id, u.render_pose().pos.to_array()))
                        .collect(),
                    uav_render_fov: infantry.uav.is_live_feed().then_some(infantry.uav.lens.fov),
                    uav_render_eye: crate::tactical::uav::active_uav_record(
                        &world_state,
                        &infantry.uav,
                    )
                    .map(|r| {
                        let (pos, rot) = crate::tactical::uav::feed_pose(r, &infantry.uav);
                        (pos.to_array(), (rot * bevy::math::Vec3::NEG_Z).to_array())
                    }),
                    worst_frame_ms: inbox.frame_ms_ring.iter().copied().fold(0., f32::max),
                    uav_render_tilt: infantry
                        .uav
                        .is_live_feed()
                        .then_some(infantry.uav.lens.tilt),
                    camera_link: crate::tactical::uav::active_uav_telemetry(
                        &world_state,
                        &infantry.uav,
                    )
                    .map(|tel| tel.link_q),
                    uav_ids: world_state.uavs.keys().copied().collect(),
                    active_uav_feed_id: infantry
                        .uav
                        .qa
                        .active_uav
                        .as_ref()
                        .map(|u| u.uav_id)
                        .or(infantry.uav.live_feed_uav_id),
                    uav_tablet_open: infantry.uav.tablet_open,
                    uav_tablet_spec: infantry.uav.tablet_spec_id().to_owned(),
                    uav_tablet_wp_count: infantry.uav.tablet_waypoints.len(),
                    uav_tablet_target_set: infantry.uav.tablet_target_pos.is_some(),
                    artillery_map_open: infantry.arty.open,
                    artillery_fire_mode: infantry.arty.fire_mode,
                    artillery_target_count: usize::from(infantry.arty.target_a.is_some())
                        + infantry.arty.extra_targets.len(),
                    artillery_trajectory_view: infantry.arty.trajectory_view,
                    artillery_tiles_cached: world_state.map_tiles.len(),
                    artillery_solution_feasible: world_state
                        .indirect_solution
                        .as_ref()
                        .map(|s| s.feasible),
                    cursor_grabbed: extra
                        .primary_win
                        .iter()
                        .next()
                        .is_some_and(|(_, _, c)| c.grab_mode != CursorGrabMode::None),
                    radio_panel: infantry.radio.qa_panel(),
                    radio_freq_khz: infantry.radio.handheld_freq_khz,
                    radio_power: infantry.radio.handheld_power,
                    radio_mic_ready: infantry.radio.mic_device_name.is_some(),
                    radio_mic_device: infantry.radio.mic_device_name.clone(),
                    radio_tx_packets: infantry.radio.tx_packets_sent,
                    radio_rx_packets: infantry.radio.rx_packets_received,
                    radio_rx_voice_packets: infantry.radio.rx_voice_packets,
                    radio_rx_jammer_packets: infantry.radio.rx_jammer_packets,
                    radio_rx_samples_played: infantry.radio.rx_samples_played,
                    radio_rx_active: infantry.radio.rx_active_s > 0.0,
                    radio_jammer_01: infantry.radio.rx_jammer_01,
                    ew_active: infantry.radio.ew_active,
                    gear_panel: format!("{:?}", infantry.gear_ui.active_panel),
                    worn_helmet: local_gear.map_or_else(String::new, |g| g.helmet_id.clone()),
                    worn_vest: local_gear.map_or_else(String::new, |g| g.vest_id.clone()),
                    worn_backpack: local_gear.map_or_else(String::new, |g| g.backpack_id.clone()),
                    backpack_items: world_state.backpack.as_ref().map_or(0, |b| b.slots.len()),
                    remote_weapons_count: world_state.remote_weapon_visuals.len(),
                    remote_gear_count: world_state.player_gear.len(),
                    active_casings: infantry.phys.casings.len(),
                    delayed_sounds_pending: infantry.phys.delayed_sounds.len(),
                    swallow_demo: render
                        .swallow_demo
                        .as_deref()
                        .map(crate::render::geo_gbuffer::swallow::demo::SwallowDemoState::telemetry),
                };
                serde_json::to_string(&resp)
                    .unwrap_or_else(|_| r#"{"ok":false,"error":"serialize"}"#.to_owned())
            }
            QaCommand::Command { cmd } => {
                let clean = cmd.trim_start_matches('/').to_owned();
                if let Some((_, mut conn)) = connections.iter_mut().next() {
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
            QaCommand::RecordBurst {
                dir,
                count,
                every_n_frames,
            } => {
                let d = PathBuf::from(&dir);
                let _ = std::fs::create_dir_all(&d);
                let c = count.clamp(1, 300);
                let step = every_n_frames.clamp(1, 30);
                inbox.burst_times_ms.clear();
                inbox.burst_view.clear();
                inbox.burst = Some(ActiveBurstCapture {
                    dir: d,
                    next_index: 0,
                    remaining: c,
                    every_n_frames: step,
                    countdown: 0,
                });
                format!(r#"{{"ok":true,"count":{c},"every_n_frames":{step}}}"#)
            }
            QaCommand::PlaySound { sound } => {
                sound_requests.write(PlaySoundRequest {
                    relative_path: sound,
                });
                r#"{"ok":true}"#.to_owned()
            }
            QaCommand::Foliage { mode } => {
                if extra.pose_probe.is_none() {
                    qa_err("requires the local offscreen debug probe")
                } else {
                    commands.insert_resource(mode);
                    r#"{"ok":true}"#.to_owned()
                }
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
                medical_fx,
                concussion,
                medical_desat,
                uav_signal,
            } => {
                if let Some(params) = medical_fx {
                    infantry.inf.qa.medical_fx = (params[0][0] >= 0.).then_some(params);
                }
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
            QaCommand::SpawnTestSpotlight {
                pos,
                dir,
                radius,
                intensity,
                outer_deg,
                inner_deg,
                clear,
            } => {
                let floats_ok = pos.iter().all(|v| v.is_finite())
                    && dir.iter().all(|v| v.is_finite())
                    && radius.is_none_or(f32::is_finite)
                    && intensity.is_none_or(f32::is_finite)
                    && outer_deg.is_none_or(f32::is_finite)
                    && inner_deg.is_none_or(f32::is_finite);
                if !floats_ok {
                    qa_err("non-finite spotlight parameters")
                } else {
                    if clear == Some(true) {
                        lights.test_lights.clear();
                    }
                    let raw_intensity = intensity.unwrap_or(2.6);
                    if raw_intensity <= 0.0 {
                        lights.test_lights.clear();
                        format!(
                            r#"{{"ok":true,"total_test_lights":{}}}"#,
                            lights.test_lights.len()
                        )
                    } else {
                        let d = glam::Vec3::from_array(dir).normalize_or_zero();
                        if d.length_squared() < 0.25 {
                            qa_err("zero spotlight direction")
                        } else if lights.test_lights.len() >= MAX_DYNAMIC_LIGHTS {
                            qa_err("dynamic light limit reached")
                        } else {
                            let r = radius.unwrap_or(28.0).clamp(2.0, 90.0);
                            let inten = raw_intensity.clamp(0.01, 64.0);
                            let outer_d = outer_deg.unwrap_or(26.0).clamp(2.0, 85.0);
                            let inner_d = inner_deg
                                .unwrap_or((outer_d * 0.54).min(14.0))
                                .clamp(1.0, outer_d);
                            lights.test_lights.push(DynamicLightInput {
                                pos_world: pos,
                                radius: r,
                                dir: [d.x, d.y, d.z],
                                cos_outer: outer_d.to_radians().cos(),
                                cos_inner: inner_d.to_radians().cos(),
                                color_hdr: [0.933, 0.961, 1.0],
                                intensity: inten,
                                volumetric_strength: 0.45,
                                cast_shadow: true,
                                exclude_caster_id: crate::render::shadow_pass::NO_EXCLUDED_CASTER,
                                ttl_sec: None,
                                initial_ttl: 0.0,
                            });
                            format!(
                                r#"{{"ok":true,"total_test_lights":{}}}"#,
                                lights.test_lights.len()
                            )
                        }
                    }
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
                    let (yaw, pitch) = infantry.inf.bipod.limit_look(yaw, pitch);
                    commands.insert_resource(LookOverride { yaw, pitch });
                    if let Some(mut ptf) = player_q.iter_mut().next() {
                        ptf.rotation = Rotation::new(yaw, pitch);
                    }
                    ctrl.view_yaw_deg = yaw;
                    ctrl.view_pitch_deg = pitch;
                    if let Some((_, mut conn)) = connections.iter_mut().next() {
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
                if let Some((_, mut conn)) = connections.iter_mut().next() {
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
                if let Some((_, mut conn)) = connections.iter_mut().next() {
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
                if let Some((_, mut conn)) = connections.iter_mut().next() {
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
                ammo_slot,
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
                if let Some(slot) = ammo_slot {
                    ctrl.selected_ammo_slot = slot.min(2);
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
                    && let (Some(vid), Some((_, mut conn))) =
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
            QaCommand::SetWeaponPreview {
                weapon_id,
                optic,
                muzzle,
                underbarrel,
                tactical,
                mag,
                ads,
                mounted,
                tactical_mode,
                trigger_shot,
                toast,
                walk,
                sprint,
                reload_state,
                trigger_draw,
            } => {
                if let Some(wid) = weapon_id {
                    if wid.is_empty() {
                        infantry.inf.qa.weapon_override = None;
                        infantry.inf.qa.force_ads = None;
                        infantry.inf.qa.force_tactical_mode = None;
                    } else {
                        let mut ws = infantry.inf.qa.weapon_override.clone().unwrap_or_else(|| {
                            WeaponStateSyncMsg {
                                weapon_id: wid.clone(),
                                equipped_attachments: [
                                    String::new(),
                                    String::new(),
                                    String::new(),
                                    String::new(),
                                    String::new(),
                                ],
                                mag_id: String::new(),
                                fire_mode: 1,
                                tactical_mode: 0,
                                mag_count: 30,
                                mag_cap: 30,
                                chamber_ammo_id: 1,
                                bolt_locked_open: false,
                                reload_state: 0,
                                reload_remaining_ms: 0,
                                heat_q: 0,
                                reject_reason: 0,
                            }
                        });
                        ws.weapon_id = wid;
                        infantry.inf.qa.weapon_override = Some(ws);
                    }
                }
                if let Some(ref mut ws) = infantry.inf.qa.weapon_override {
                    if let Some(v) = optic {
                        ws.equipped_attachments[0] = v;
                    }
                    if let Some(v) = muzzle {
                        ws.equipped_attachments[1] = v;
                    }
                    if let Some(v) = underbarrel {
                        ws.equipped_attachments[2] = v;
                    }
                    if let Some(v) = tactical {
                        ws.equipped_attachments[3] = v;
                    }
                    if let Some(v) = mag {
                        ws.equipped_attachments[4] = v;
                    }
                }
                if let Some(a) = ads {
                    infantry.inf.qa.force_ads = Some(a);
                }
                if let Some(w) = walk {
                    infantry.inf.qa.force_walk = w;
                }
                if let Some(s) = sprint {
                    infantry.inf.qa.force_sprint = s;
                }
                if let Some(rs) = reload_state
                    && let Some(ref mut ws) = infantry.inf.qa.weapon_override
                {
                    ws.reload_state = rs;
                    if rs != 0 {
                        infantry.inf.reload_elapsed_s = 0.0;
                        infantry.inf.reload_is_empty = rs == 2;
                    }
                }
                if trigger_draw == Some(true) {
                    infantry.inf.draw_elapsed_s = 0.0;
                }
                if let Some(m) = mounted {
                    infantry.inf.mounted = m;
                }
                if let Some(tm) = tactical_mode {
                    infantry.inf.qa.force_tactical_mode = Some(tm);
                    infantry.inf.tactical_mode = tactical_mode_from_u8(tm);
                }
                if let Some(txt) = toast {
                    infantry.inf.show_toast(txt, [0.90, 0.96, 0.88, 1.0]);
                }
                if trigger_shot == Some(true)
                    && let Some(wid) = active_weapon_state(&world_state, &infantry.inf)
                        .map(|w| w.weapon_id.clone())
                {
                    infantry.inf.shot_seq = infantry.inf.shot_seq.wrapping_add(1);
                    infantry.inf.fire_anim_is_last_round = false;
                    infantry
                        .inf
                        .trigger_recoil_kick(&wid, &infantry.weapon_catalog, 1.0);
                    let fire_clip = if infantry.inf.ads_progress_01 > 0.5 {
                        "fire_ads"
                    } else {
                        "fire"
                    };
                    infantry.inf.schedule_clip_foley(
                        0,
                        &wid,
                        fire_clip,
                        &infantry.weapon_catalog,
                        false,
                    );
                    if let Some(ptf) = player_q.iter().next() {
                        let fwd = crate::vehicle::control::mc_look_dir(
                            ptf.rotation.yaw(),
                            ptf.rotation.pitch(),
                        )
                        .normalize_or(glam::Vec3::NEG_Z);
                        let right = fwd.cross(glam::Vec3::Y).normalize_or(glam::Vec3::X);
                        let up = right.cross(fwd).normalize_or(glam::Vec3::Y);
                        let eye = glam::DVec3::new(
                            ptf.translation.x,
                            ptf.translation.y + 1.62 + f64::from(infantry.inf.smooth_eye_offset_m),
                            ptf.translation.z,
                        );
                        let eject_pos = eye + (right * 0.16 + fwd * 0.25 - up * 0.14).as_dvec3();
                        let eject_vel = right * 2.05 + up * 1.32 + fwd * 0.95;
                        infantry
                            .phys
                            .spawn_casing(eject_pos, eject_vel, CasingKind::Rifle545);
                        if let (Some(cols), Some(blks)) = (columns.as_deref(), blocks.as_deref())
                            && let Some(hit) = crate::vehicle::control::raycast_solid_voxels(
                                eye + (fwd * 0.5).as_dvec3(),
                                fwd,
                                90.0,
                                cols,
                                blks,
                            )
                        {
                            decals.push(crate::render::decal_pass::DecalEntry {
                                pos_world: [hit.x, hit.y, hit.z],
                                yaw_rad: 0.0,
                                normal: [-fwd.x, -fwd.y, -fwd.z],
                                half_extents: [0.09, 0.09, 0.09],
                                kind: crate::render::decal_pass::DecalKind::BulletHole,
                                color: [0.035, 0.035, 0.04],
                                alpha: 0.88,
                                seed: 0.5,
                                support_block: None,
                                support_state: None,
                            });
                            for i in 0..5 {
                                let a = (i as f32) * 1.8;
                                let v =
                                    -fwd * 2.2 + right * a.cos() * 1.2 + up * (a.sin() * 1.0 + 0.5);
                                vfx.push(crate::render::vfx_pass::Particle {
                                    pos_world: [hit.x, hit.y, hit.z],
                                    vel: v.to_array(),
                                    size: 0.15,
                                    grow_rate: 0.45,
                                    color_hdr: [0.48, 0.46, 0.43],
                                    alpha: 0.62,
                                    kind: crate::render::vfx_pass::ParticleKind::Smoke,
                                    rot_rad: a,
                                    gravity: 0.5,
                                    drag: 2.0,
                                    age: 0.0,
                                    lifetime: 0.6,
                                    soft_fade: 0.5,
                                });
                            }
                        }
                    }
                    sound_requests.write(PlaySoundRequest {
                        relative_path: "weapon/tarkov_ak_shot_1p_1.ogg".to_owned(),
                    });
                }
                r#"{"ok":true}"#.to_owned()
            }
            QaCommand::SmokePreview { cloud: PreviewCloud([x, y, z, radius]) } => {
                if extra.pose_probe.is_none() {
                    qa_err("requires the local offscreen debug probe")
                } else if vfx.smoke_clouds.len() >= 12 {
                    qa_err("visual test cloud limit reached")
                } else {
                    // Exercise the same presentation path as an incoming event.
                    // Never send the fixture to the server.
                    let msg = sector0_protocol::messages::SmokeCloudMsg {
                        cloud_id: 0x8000_0000 | (inbox.frames_rendered as u32),
                        vehicle_id: 0,
                        center: [x, y, z],
                        velocity: [0.; 3],
                        radius_m: radius as f32,
                        duration_s: 25.,
                        blocks_thermal: false,
                    };
                    render.visual_events.write(crate::protocol_bridge::Sector0ServerEvent {
                        message: sector0_protocol::ServerMessage::SmokeCloud(msg),
                    });
                    r#"{"ok":true}"#.to_owned()
                }
            }
            QaCommand::SwayReplay => {
                if extra.pose_probe.is_none() {
                    qa_err("requires the local offscreen debug probe")
                } else {
                    inbox.sweep = None;
                    inbox.replay = Some(SwayReplay::default());
                    r#"{"ok":true}"#.to_owned()
                }
            }
            QaCommand::CameraSweep {
                degrees_per_s,
                seconds,
            } => {
                if extra.pose_probe.is_none() && extra.benchmark.is_none() {
                    qa_err("requires local debug QA")
                } else if let Some(sweep) = CameraSweep::new(degrees_per_s, seconds).or_else(|| {
                    (extra.benchmark.is_some() && degrees_per_s.abs() <= 120.
                        && (5.0..=120.).contains(&seconds))
                        .then_some(CameraSweep { speed: degrees_per_s, remaining: seconds })
                }) {
                    inbox.replay = None;
                    inbox.sweep = Some(sweep);
                    r#"{"ok":true}"#.to_owned()
                } else {
                    qa_err("invalid sweep speed or duration")
                }
            }
            QaCommand::WindowFocus { focused, restore } => {
                if extra.pose_probe.is_none() {
                    qa_err("requires the local offscreen debug probe")
                } else if let Some((window, mut win, _)) = extra.primary_win.iter_mut().next() {
                    let before = win.focused;
                    for value in [Some(focused), restore.then_some(before)]
                        .into_iter()
                        .flatten()
                    {
                        win.focused = value;
                        extra.focus_events.write(bevy::window::WindowFocused {
                            window,
                            focused: value,
                        });
                    }
                    serde_json::json!({"ok":true,"before":before,"focused":win.focused}).to_string()
                } else {
                    qa_err("no primary window")
                }
            }
            QaCommand::PoseFrame => match extra.pose_probe.as_deref() {
                Some(probe) => serde_json::json!({"ok":true,"actors":probe.snapshot(),"movement":probe.movement()}).to_string(),
                None => qa_err(
                    "pose capture requires a local offscreen debug session with SECTOR0_QA_POSE=1",
                ),
            },
            QaCommand::SetMedicalPreview { injured } => {
                infantry.inf.qa.medical_override = if injured {
                    Some(sample_injured_medical_state())
                } else {
                    None
                };
                if !injured {
                    render_cfg.medical_desat = 0.0;
                }
                r#"{"ok":true}"#.to_owned()
            }
            QaCommand::MotionTest {
                forward,
                sprint,
                jump,
                crouch,
                left,
            } => {
                commands.insert_resource(QaMotion([forward, sprint, jump, crouch, left]));
                r#"{"ok":true}"#.to_owned()
            }
            QaCommand::SetSwallowDemo {
                active,
                speed,
                hold_s,
                slim,
                time_s,
            } => {
                if let Some(ref mut demo) = render.swallow_demo {
                    demo.configure(active, speed, hold_s, slim, time_s);
                    serde_json::json!({
                        "ok": true,
                        "swallow_demo": demo.telemetry(),
                    })
                    .to_string()
                } else {
                    qa_err("swallow demo state unavailable")
                }
            }
            QaCommand::SetStance { stance } => {
                let st = match stance.to_ascii_lowercase().as_str() {
                    "prone" => Some(PlayerStance::Prone),
                    "crouch" => Some(PlayerStance::Crouching),
                    "stand" => Some(PlayerStance::Standing),
                    _ => None,
                };
                match st {
                    Some(s) => {
                        infantry.inf.qa.force_stance = Some(s);
                        infantry.inf.stance = s;
                        infantry.inf.smooth_eye_offset_m = s.eye_height_m() - 1.62;
                        r#"{"ok":true}"#.to_owned()
                    }
                    None if stance.eq_ignore_ascii_case("clear") => {
                        infantry.inf.qa.force_stance = None;
                        r#"{"ok":true}"#.to_owned()
                    }
                    None => qa_err(format!("unknown stance {stance}")),
                }
            }
            QaCommand::SimulateF5Wheel {
                f5_presses,
                wheel_notches,
            } => {
                if let Some(ref mut mode) = infantry.cam_mode {
                    for _ in 0..f5_presses.min(12) {
                        **mode = mode.next();
                    }
                }
                if let Some(mut sel) = infantry.selected_q.iter_mut().next() {
                    let cur = i32::from(sel.0);
                    sel.0 = (cur + wheel_notches).rem_euclid(9) as u8;
                }
                serde_json::json!({
                    "ok": true,
                    "mcrs_camera_mode": infantry.cam_mode.as_deref().map(|m| format!("{m:?}")).unwrap_or_else(|| "None".to_owned()),
                    "hotbar_slot": infantry.selected_q.iter().next().map(|s| s.0).unwrap_or(0),
                })
                .to_string()
            }
            QaCommand::SetAcousticPreview {spec_id,pos,velocity,rpm} => {
                if spec_id.is_empty() || rpm<=0. {
                    commands.remove_resource::<crate::audio::AcousticPreview>();
                }else {
                    commands.insert_resource(crate::audio::AcousticPreview{
                        spec:spec_id,pos:glam::DVec3::from_array(pos),velocity:glam::DVec3::from_array(velocity),
                        rpm,start:time.elapsed_secs_f64()
                    });
                }
                r#"{"ok":true}"#.to_owned()
            }
            QaCommand::SetUavPreview {
                spec_id,
                flir,
                jammer,
                zoom_idx,
                tablet,
                hide_telemetry,
                flat_pose,
            } => {
                if let Some(tb) = tablet {
                    infantry.uav.tablet_open = tb;
                }
                if let Some(sid) = spec_id {
                    if sid.is_empty() {
                        infantry.uav.qa.active_uav = None;
                        infantry.uav.qa.telemetry = None;
                        infantry.uav.detach_feed();
                    } else {
                        let fl = flir.unwrap_or(false);
                        let jm = jammer.unwrap_or(0.0);
                        let (mut rec, mut tel) = sample_qa_uav_preview(&sid, fl, jm);
                        if let Some(FlatCameraPose([x, height, z, down])) = flat_pose {
                            rec.pos = [x, height - 60., z];
                            rec.prev_pos = rec.pos;
                            rec.vel = [0.; 3];
                            rec.gimbal_pitch_rad = -(down as f32).to_radians();
                            tel.agl_altitude_m = height as f32;
                            tel.optical_lock_vehicle_id = 0;
                        }
                        infantry.uav.live_feed_uav_id = Some(rec.uav_id);
                        infantry.uav.flir_active = fl;
                        infantry.uav.zoom_index = zoom_idx.unwrap_or(0);
                        infantry.uav.qa.active_uav = Some(rec);
                        infantry.uav.qa.telemetry = (!hide_telemetry).then_some(tel);
                    }
                }
                r#"{"ok":true}"#.to_owned()
            }
            QaCommand::SetArtilleryPreview {
                open,
                altitude_m,
                ground_y,
            } => {
                if open {
                    infantry.arty.open = true;
                    infantry.arty.center_x = 0.0;
                    infantry.arty.center_z = -40.0;
                    // QA may run on normal terrain as well as the flat test world.
                    infantry.arty.ground_y = ground_y.filter(|v| v.is_finite()).unwrap_or(-60.);
                    infantry.arty.target_world = [0.0, infantry.arty.ground_y, -40.0];
                    if let Some(alt) = altitude_m
                        && alt.is_finite()
                    {
                        infantry.arty.altitude_m = alt.clamp(80.0, 560.0);
                    }
                    infantry.arty.qa = sample_qa_artillery_preview();
                } else {
                    if infantry.arty.open || infantry.arty.last_center_sent.is_some() {
                        // Closing the test view must release the server's expanded cache
                        // just as M does. Otherwise subsequent timings include that area.
                        let mut conn = connections.iter_mut().next().map(|(_, c)| c);
                        crate::tactical::artillery::close_artillery_map(&mut infantry.arty, conn.as_deref_mut());
                    }
                    infantry.arty.qa = Default::default();
                }
                r#"{"ok":true}"#.to_owned()
            }
            QaCommand::SetRadioEwPreview {
                panel,
                freq_khz,
                ew_active,
                ew_mode,
                ptt,
            } => {
                if let Some(f) = freq_khz {
                    let clamped = clamp_radio_freq_khz(f);
                    infantry.radio.handheld_freq_khz = clamped;
                    infantry.radio.ew_center_freq_khz = clamped;
                }
                if let Some(em) = ew_mode {
                    infantry.radio.ew_jam_mode = em.min(2);
                    infantry.radio.ew_bandwidth_khz = ew_bandwidth_for_mode(em);
                }
                if let Some(ea) = ew_active {
                    infantry.radio.ew_active = ea;
                }
                if let Some(p) = ptt {
                    infantry.radio.ptt_active = p;
                }
                if let Some(pan) = panel {
                    match pan.to_ascii_lowercase().as_str() {
                        "radio" => {
                            infantry.radio.radio_panel_open = true;
                            infantry.radio.ew_panel_open = false;
                            infantry.radio.qa.spectrum = Some(sample_qa_radio_spectrum(
                                infantry.radio.handheld_freq_khz,
                                infantry.radio.ew_active,
                            ));
                        }
                        "ew" => {
                            infantry.radio.radio_panel_open = false;
                            infantry.radio.ew_panel_open = true;
                            infantry.radio.qa.spectrum = Some(sample_qa_radio_spectrum(
                                infantry.radio.ew_center_freq_khz,
                                infantry.radio.ew_active,
                            ));
                        }
                        _ => {
                            infantry.radio.radio_panel_open = false;
                            infantry.radio.ew_panel_open = false;
                            infantry.radio.qa.spectrum = None;
                        }
                    }
                }
                r#"{"ok":true}"#.to_owned()
            }
            QaCommand::SetGearPreview { panel } => {
                let kind = match panel.to_ascii_lowercase().as_str() {
                    "plate" | "plate_carrier" | "gear" => GearPanelKind::PlateCarrier,
                    "backpack" | "pack" => GearPanelKind::Backpack,
                    "customize" | "weapon_customize" => GearPanelKind::WeaponCustomize,
                    "mag_pack" | "mag" => GearPanelKind::MagPacking,
                    _ => GearPanelKind::None,
                };
                infantry.gear_ui.active_panel = kind;
                infantry.inf.customize_open = kind == GearPanelKind::WeaponCustomize;
                if kind == GearPanelKind::None {
                    infantry.gear_ui.qa = Default::default();
                } else {
                    infantry.gear_ui.qa = sample_qa_gear_preview();
                }
                r#"{"ok":true}"#.to_owned()
            }
            QaCommand::TriggerBlastWave { pos, tnt_kg } => {
                if pos.iter().all(|v| v.is_finite()) && tnt_kg.is_finite() {
                    infantry.phys.pending_blasts.push(PendingBlastWave {
                        origin: pos,
                        dir: [0.0; 3],
                        directivity: 0.0,
                        tnt_eq_kg: tnt_kg.clamp(0.1, 500.0),
                        max_radius_m: 120.0,
                        remaining_s: 0.05,
                        source_kind: sector0_protocol::messages::BLAST_SOURCE_EXPLOSION,
                    });
                    infantry.phys.spawn_casing(
                        glam::DVec3::from_array(pos),
                        glam::Vec3::new(1.2, 2.0, 0.5),
                        CasingKind::Artillery152,
                    );
                    infantry
                        .phys
                        .enqueue_acoustic_sound("artillery/impact_heavy.ogg", 45.0);
                    r#"{"ok":true}"#.to_owned()
                } else {
                    qa_err("non-finite blast wave")
                }
            }
            QaCommand::SnowFootprints => {
                let boots = decals.decals.iter()
                    .filter(|d| d.kind == crate::render::decal_pass::DecalKind::SnowFootprint)
                    .map(|d| (d.pos_world, d.yaw_rad, d.is_right_foot(), d.alpha))
                    .collect::<Vec<_>>();
                serde_json::json!({"ok":true,"boots":boots, "authority":world_state.trails.sequence,
                    "clock":world_state.trails.clock, "received":world_state.trails.entries.len()}).to_string()
            }
            QaCommand::BeginMix { max_seconds } => {
                match mix.ok_or("local game mixer unavailable").and_then(|m| m.begin(max_seconds)) {
                    Ok(rate) => serde_json::json!({"ok":true,"sample_rate":rate,"channels":2}).to_string(),
                    Err(msg) => qa_err(msg),
                }
            }
            QaCommand::FinishMix { tag } => {
                match mix.ok_or("local game mixer unavailable").and_then(|m| m.finish(&tag)) {
                    Ok((rate, frames)) => serde_json::json!({
                        "ok":true,"sample_rate":rate,"channels":2,"frames":frames,"tag":tag
                    }).to_string(),
                    Err(msg) => qa_err(msg),
                }
            }
            QaCommand::ProfileEffects { omit } => {
                if extra.pose_probe.is_none() && extra.benchmark.is_none() {
                    qa_err("requires local debug QA")
                } else {
                    let cards = omit.apply(render_cfg);
                    commands.insert_resource(cards);
                    let plan = render_cfg.resolve();
                    serde_json::json!({"ok":true, "shadows":plan.cascade_count,
                        "lights":plan.max_dynamic_lights, "water":plan.enable_water_pass,
                        "rays":plan.enable_godrays, "atmosphere":plan.enable_atmosphere,
                        "cards":cards==QaFoliage::Full}).to_string()
                }
            }
            QaCommand::GpuTiming { enabled, detailed } => {
                inbox.gpu.restart(enabled, detailed);
                r#"{"ok":true}"#.to_owned()
            }
            QaCommand::FrameReport => {
                let report = inbox.run.report().map(|r| serde_json::json!({
                    "samples": r.samples,
                    "discarded": r.dropped,
                    "duration_ms": r.elapsed,
                    "frame_ms_median": r.p50,
                    "fps_median": r.median_fps(),
                    "foreground": r.foreground(),
                    "unfocused": r.unfocused,
                    "offscreen": r.offscreen,
                    "frame_ms_p95": r.p95,
                    "frame_ms_p99": r.p99,
                    "worst_frame_ms": r.worst,
                    "frames_over_50_ms": r.slow,
                    "mean_fps": r.avg_fps,
                    "fps_1pct_low": r.low,
                }));
                let (gpu, lost) = inbox.gpu.report();
                serde_json::json!({
                    "ok": true,
                    "run": report,
                    "gpu_ms": gpu,
                    "gpu_lost": lost,
                    "burst_ms": &inbox.burst_times_ms,
                    "burst_view": &inbox.burst_view,
                    "capturing": inbox.burst.is_some(),
                    "sway": inbox.replay.as_ref().map(|trace| &trace.rows),
                }).to_string()
            }
            QaCommand::ResetFrameStats => {
                inbox.run.clear();
                inbox.frame_ms_ring.clear();
                r#"{"ok":true}"#.to_owned()
            }
            QaCommand::ConnectServer {
                server,
                username,
                view_distance,
            } => {
                if let Some(vd) = view_distance {
                    let clamped = vd.clamp(2, MAX_VIEW_DISTANCE);
                    if let Some(opts) = extra.options.as_mut() {
                        opts.view_distance = Some(clamped);
                    }
                    if let Some(req_vd) = extra.req_vd.as_mut() {
                        req_vd.0 = clamped;
                    }
                }
                if let Some(menu) = extra.menu.as_mut() {
                    menu.server_input = server;
                    if let Some(u) = username {
                        menu.username_input = u;
                    }
                    menu.connect_requested = true;
                    r#"{"ok":true}"#.to_owned()
                } else {
                    qa_err("menu state missing")
                }
            }
            QaCommand::Disconnect => {
                let disconnected = connections.iter().count() as u32;
                extra.leave_requests.write(LeaveRequest);
                ctrl.unseat_and_reset();
                format!(r#"{{"ok":true,"disconnected":{disconnected}}}"#)
            }
            QaCommand::SetViewDistance { chunks } => {
                let clamped = chunks.clamp(2, MAX_VIEW_DISTANCE);
                if let Some(opts) = extra.options.as_mut() {
                    opts.view_distance = Some(clamped);
                }
                if let Some(req_vd) = extra.req_vd.as_mut() {
                    req_vd.0 = clamped;
                }
                format!(r#"{{"ok":true,"view_distance":{clamped}}}"#)
            }
            QaCommand::SelectSlot { slot } => {
                let s = slot.min(8);
                if let Some(mut sel) = infantry.selected_q.iter_mut().next() {
                    sel.0 = s;
                }
                if let Some((_, mut conn)) = connections.iter_mut().next() {
                    let _ = conn
                        .write_packet_fallible(&ServerboundSetCarriedItem { slot: u16::from(s) });
                }
                format!(r#"{{"ok":true,"slot":{s}}}"#)
            }
            QaCommand::WeaponFire { ads } => {
                if let Some(a) = ads {
                    infantry.inf.ads_held = a;
                    infantry.inf.qa.force_ads = Some(a);
                    infantry.inf.ads_progress_01 = if a { 1.0 } else { 0.0 };
                }
                if let Some((_, mut conn)) = connections.iter_mut().next() {
                    let (eye, dir) = player_q
                        .iter()
                        .next()
                        .map(|ptf| {
                            let eye = [
                                ptf.translation.x,
                                ptf.translation.y + 1.62,
                                ptf.translation.z,
                            ];
                            let d = crate::vehicle::control::mc_look_dir(
                                ptf.rotation.yaw(),
                                ptf.rotation.pitch(),
                            )
                            .normalize_or(glam::Vec3::NEG_Z);
                            (eye, [d.x, d.y, d.z])
                        })
                        .unwrap_or(([0.0, 0.0, 0.0], [0.0, 0.0, -1.0]));
                    inbox.qa_shot_seq = inbox.qa_shot_seq.wrapping_add(1);
                    let msg = ClientMessage::WeaponFireRequest(WeaponFireRequestMsg {
                        shot_seq: inbox.qa_shot_seq,
                        muzzle_world: eye,
                        aim_dir: dir,
                        ads_active: infantry.inf.ads_held || infantry.inf.ads_progress_01 > 0.5,
                        mounted: infantry.inf.mounted,
                        obstruction_q: 0,
                    });
                    match send_sector0_client_message(&mut conn, &msg) {
                        Ok(()) => {
                            // This path bypasses the mouse input system. Reproduce the
                            // same local visual feedback for recorded QA runs.
                            if let Some((id, suppressed, last_round)) =
                                active_weapon_state(&world_state, &infantry.inf)
                                    .filter(|ws| ws.chamber_ammo_id != 0)
                                    .map(|ws| {
                                        (
                                            ws.weapon_id.clone(),
                                            ws.equipped_attachments[1].contains("supp"),
                                            ws.mag_count == 0,
                                        )
                                    })
                            {
                                infantry.inf.fire_anim_is_last_round = last_round;
                                infantry.inf.trigger_recoil_kick_ex(
                                    &id,
                                    &infantry.weapon_catalog,
                                    1.0,
                                    suppressed,
                                );
                                let fire_clip = if last_round
                                    && infantry.weapon_catalog.has_clip(&id, "fire_last_round")
                                {
                                    "fire_last_round"
                                } else if infantry.inf.ads_held || infantry.inf.ads_progress_01 > 0.5
                                {
                                    "fire_ads"
                                } else {
                                    "fire"
                                };
                                infantry.inf.schedule_clip_foley(
                                    0,
                                    &id,
                                    fire_clip,
                                    &infantry.weapon_catalog,
                                    false,
                                );
                            }
                            r#"{"ok":true}"#.to_owned()
                        }
                        Err(e) => qa_err(e),
                    }
                } else {
                    qa_err("not connected")
                }
            }
            QaCommand::WeaponAction {
                action,
                preferred_mag_slot,
            } => {
                if let Some((_, mut conn)) = connections.iter_mut().next() {
                    let msg = ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                        action,
                        preferred_mag_slot,
                    });
                    match send_sector0_client_message(&mut conn, &msg) {
                        Ok(()) => r#"{"ok":true}"#.to_owned(),
                        Err(e) => qa_err(e),
                    }
                } else {
                    qa_err("not connected")
                }
            }
            QaCommand::RadioPointer { cursor, left, right, shift, wheel } => {
                if !wheel.is_finite() || cursor.is_some_and(|p| !Vec2::from_array(p).is_finite()) {
                    qa_err("non-finite radio input".to_owned())
                } else {
                    infantry.radio.qa_input=cursor.map(|xy| crate::tactical::radio_ew::RadioPointer {
                        cursor: Vec2::from_array(xy), left, right, shift, wheel: wheel.clamp(-120.,120.),
                    });
                    r#"{"ok":true}"#.to_owned()
                }
            }
            QaCommand::RadioControl {
                freq_khz,
                power,
                ptt,
                test_tone_hz,
                ew_active,
                ew_mode,
                ew_freq_khz,
            } => {
                let mut radio_dirty = false;
                if let Some(f) = freq_khz {
                    infantry.radio.handheld_freq_khz = clamp_radio_freq_khz(f);
                    radio_dirty = true;
                }
                if let Some(p) = power {
                    infantry.radio.handheld_power = p;
                    radio_dirty = true;
                }
                if let Some(hz) = test_tone_hz {
                    infantry.radio.qa_test_tone_hz = if hz > 20.0 { Some(hz) } else { None };
                }
                if let Some(tx) = ptt {
                    infantry.radio.qa_ptt_override = Some(tx);
                }
                let mut ew_dirty = false;
                if let Some(em) = ew_mode {
                    infantry.radio.ew_jam_mode = em.min(2);
                    infantry.radio.ew_bandwidth_khz = ew_bandwidth_for_mode(em);
                    ew_dirty = true;
                }
                if let Some(ef) = ew_freq_khz {
                    infantry.radio.ew_center_freq_khz = clamp_radio_freq_khz(ef);
                    ew_dirty = true;
                }
                if let Some(ea) = ew_active {
                    infantry.radio.ew_active = ea;
                    ew_dirty = true;
                }
                if let Some((_, mut conn)) = connections.iter_mut().next() {
                    if radio_dirty {
                        let _ = send_sector0_client_message(
                            &mut conn,
                            &ClientMessage::RadioDeviceControl(RadioDeviceControlMsg {
                                target: 0,
                                vehicle_id: 0,
                                power_on: infantry.radio.handheld_power,
                                freq_khz: infantry.radio.handheld_freq_khz,
                                volume_01: infantry.radio.handheld_vol_01,
                                squelch_on: infantry.radio.handheld_squelch,
                                scan_request: false,
                            }),
                        );
                    }
                    if let Some(tx) = ptt {
                        let _ = send_sector0_client_message(
                            &mut conn,
                            &ClientMessage::RadioPttState(RadioPttStateMsg { transmitting: tx }),
                        );
                    }
                    if ew_dirty {
                        let _ = send_sector0_client_message(
                            &mut conn,
                            &ClientMessage::EwJammerConfig(EwJammerConfigMsg {
                                jammer_id: 0,
                                active: infantry.radio.ew_active,
                                jam_mode: infantry.radio.ew_jam_mode,
                                center_freq_khz: infantry.radio.ew_center_freq_khz,
                                bandwidth_khz: infantry.radio.ew_bandwidth_khz,
                            }),
                        );
                    }
                }
                r#"{"ok":true}"#.to_owned()
            }
            QaCommand::GearAction {
                action_kind,
                param_a,
                param_b,
                flags,
                open_panel,
            } => {
                if let Some(pan) = open_panel {
                    infantry.gear_ui.active_panel = match pan.to_ascii_lowercase().as_str() {
                        "plate" | "gear" => GearPanelKind::PlateCarrier,
                        "backpack" | "pack" => GearPanelKind::Backpack,
                        _ => GearPanelKind::None,
                    };
                    infantry.gear_ui.qa = Default::default();
                }
                if let Some((_, mut conn)) = connections.iter_mut().next() {
                    let msg = ClientMessage::GearActionRequest(GearActionRequestMsg {
                        action_kind,
                        param_a,
                        param_b,
                        flags,
                    });
                    match send_sector0_client_message(&mut conn, &msg) {
                        Ok(()) => r#"{"ok":true}"#.to_owned(),
                        Err(e) => qa_err(e),
                    }
                } else {
                    qa_err("not connected")
                }
            }
            QaCommand::ArtilleryAction {
                action,
                vehicle_id,
                target,
                charge_index,
                arc,
                mode,
            } => {
                let vid = vehicle_id.or(ctrl.seated_vehicle_id).unwrap_or(0);
                if let Some(t) = target {
                    infantry.arty.target_world = t;
                    infantry.arty.center_x = t[0];
                    infantry.arty.center_z = t[2];
                }
                if let Some(c) = charge_index {
                    infantry.arty.charge_index = c;
                }
                if let Some(a) = arc {
                    infantry.arty.arc = a;
                }
                if let Some(m) = mode {
                    infantry.arty.fire_mode = m;
                }
                let Some((_, mut conn)) = connections.iter_mut().next() else {
                    let _ = req.reply.send(qa_err("not connected"));
                    continue;
                };
                let res = match action.as_str() {
                    "open_map" => {
                        infantry.arty.open = true;
                        infantry.arty.qa = Default::default();
                        let cx = (infantry.arty.center_x / 64.0).floor() as i32;
                        let cz = (infantry.arty.center_z / 64.0).floor() as i32;
                        let mut tiles = Vec::new();
                        for dz in -1..=1 {
                            for dx in -1..=1 {
                                tiles.push(MapTileRequestEntry {
                                    tile_x: cx + dx,
                                    tile_z: cz + dz,
                                    known_revision: 0,
                                });
                            }
                        }
                        send_sector0_client_message(
                            &mut conn,
                            &ClientMessage::MapTilesRequest(MapTilesRequestMsg { tiles }),
                        )
                    }
                    "close_map" => {
                        if infantry.arty.open || infantry.arty.last_center_sent.is_some() {
                            crate::tactical::artillery::close_artillery_map(&mut infantry.arty, Some(&mut conn));
                        }
                        Ok(())
                    }
                    "deploy" => send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::DeployToggle(DeployToggleMsg {
                            vehicle_id: vid,
                            deploy: true,
                        }),
                    ),
                    "aim" => send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
                            vehicle_id: vid,
                            mode: infantry.arty.fire_mode,
                            arc: infantry.arty.arc,
                            charge_index: infantry.arty.charge_index,
                            mrsi_rounds: 3,
                            salvo_count: 2,
                            zone_radius_m: 15.0,
                            target_a: infantry.arty.target_world,
                            target_b: None,
                            extra_targets: Vec::new(),
                        }),
                    ),
                    "execute" => send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
                            vehicle_id: vid,
                            action: 0,
                        }),
                    ),
                    "cancel" => send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
                            vehicle_id: vid,
                            action: 1,
                        }),
                    ),
                    other => Err(format!("unknown artillery action {other}")),
                };
                match res {
                    Ok(()) => r#"{"ok":true}"#.to_owned(),
                    Err(e) => qa_err(e),
                }
            }
            QaCommand::UavAction {
                action,
                drone_id,
                uav_id,
                flir,
                zoom_idx,
                payload_id,
                fiber_spool,
            } => {
                if let Some(fl) = flir {
                    infantry.uav.flir_active = fl;
                }
                if let Some(z) = zoom_idx {
                    infantry.uav.zoom_index = z;
                }
                let Some((_, mut conn)) = connections.iter_mut().next() else {
                    let _ = req.reply.send(qa_err("not connected"));
                    continue;
                };
                let (eye, dir) = player_q
                    .iter()
                    .next()
                    .map(|ptf| {
                        let d = crate::vehicle::control::mc_look_dir(
                            ptf.rotation.yaw(),
                            ptf.rotation.pitch(),
                        )
                        .normalize_or(glam::Vec3::NEG_Z);
                        (
                            [
                                ptf.translation.x,
                                ptf.translation.y + 1.62,
                                ptf.translation.z,
                            ],
                            [d.x, d.y, d.z],
                        )
                    })
                    .unwrap_or(([0.0, -58.0, 0.0], [0.0, 0.0, -1.0]));
                let res = match action.as_str() {
                    "hand_launch_puma" => send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
                            action: 2,
                            target_uav_id: 0,
                            eye_pos: eye,
                            look_dir: dir,
                            drone_id: drone_id.unwrap_or_else(|| "rq20_puma".to_owned()),
                            battery_installed: true,
                            payload_id: payload_id.unwrap_or_default(),
                            fiber_spool: fiber_spool.unwrap_or(false),
                        }),
                    ),
                    "launch_quad" => send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
                            action: 3,
                            target_uav_id: 0,
                            eye_pos: eye,
                            look_dir: dir,
                            drone_id: drone_id.unwrap_or_else(|| "mavic_3t".to_owned()),
                            battery_installed: true,
                            payload_id: payload_id.unwrap_or_default(),
                            fiber_spool: fiber_spool.unwrap_or(false),
                        }),
                    ),
                    "attach_feed" => {
                        let target = uav_id.or_else(|| world_state.uavs.keys().next().copied());
                        if let Some(id) = target {
                            infantry.uav.qa = Default::default();
                            infantry.uav.live_feed_uav_id = Some(id);
                            send_sector0_client_message(
                                &mut conn,
                                &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
                                    action: 0,
                                    uav_id: id,
                                }),
                            )
                        } else {
                            Err("no active UAV to attach".to_owned())
                        }
                    }
                    "detach_feed" => {
                        let prev = infantry.uav.live_feed_uav_id.unwrap_or(0);
                        infantry.uav.detach_feed();
                        send_sector0_client_message(
                            &mut conn,
                            &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
                                action: 1,
                                uav_id: prev,
                            }),
                        )
                    }
                    other => Err(format!("unknown uav action {other}")),
                };
                match res {
                    Ok(()) => r#"{"ok":true}"#.to_owned(),
                    Err(e) => qa_err(e),
                }
            }
            // The HUD toggle can run before this system in Update. Send a
            // complete native tap through the next input pass just like chat.
            QaCommand::InjectKey { key, shift: false, down: None }
                if key.eq_ignore_ascii_case("F1")
                    || (extra.pose_probe.is_some()
                        && matches!(key.as_str(), "CHAT" | "INVENTORY")) =>
            {
                let (key_code, logical_key) = match key.as_str() {
                    "CHAT" => (KeyCode::KeyT, Key::Character("t".into())),
                    "INVENTORY" => (KeyCode::KeyE, Key::Character("e".into())),
                    _ => (KeyCode::F1, Key::F1),
                };
                if let Some((window, _, _)) = extra.primary_win.iter().next() {
                    for state in [ButtonState::Pressed, ButtonState::Released] {
                        extra.key_events.write(KeyboardInput {
                            key_code,
                            logical_key: logical_key.clone(),
                            state,
                            text: None,
                            repeat: false,
                            window,
                        });
                    }
                    r#"{"ok":true}"#.to_owned()
                } else {
                    qa_err("no primary QA window")
                }
            }
            QaCommand::InjectKey { key, shift, down } => {
                let parsed = match key.to_ascii_uppercase().as_str() {
                    "M" => Some(KeyCode::KeyM),
                    "P" => Some(KeyCode::KeyP),
                    "G" => Some(KeyCode::KeyG),
                    "J" => Some(KeyCode::KeyJ),
                    "Q" => Some(KeyCode::KeyQ),
                    "F5" => Some(KeyCode::F5),
                    "F6"=>Some(KeyCode::F6),
                    "E" => Some(KeyCode::KeyE),
                    "F" => Some(KeyCode::KeyF),
                    "BACKQUOTE" | "`" => Some(KeyCode::Backquote),
                    "N" => Some(KeyCode::KeyN),
                    "C" => Some(KeyCode::KeyC),
                    "I" => Some(KeyCode::KeyI),
                    "K" => Some(KeyCode::KeyK),
                    "L" => Some(KeyCode::KeyL),
                    "NUMPAD4" => Some(KeyCode::Numpad4),
                    "LALT" => Some(KeyCode::AltLeft),
                    "R" => Some(KeyCode::KeyR),
                    "X" => Some(KeyCode::KeyX),
                    "Z" => Some(KeyCode::KeyZ),
                    "PAGEUP" => Some(KeyCode::PageUp),
                    "PAGEDOWN" => Some(KeyCode::PageDown),
                    "Y" => Some(KeyCode::KeyY),
                    "TAB" => Some(KeyCode::Tab),
                    "SPACE" => Some(KeyCode::Space),
                    "CAPSLOCK" => Some(KeyCode::CapsLock),
                    "ENTER" => Some(KeyCode::Enter),
                    "ESC" | "ESCAPE" => Some(KeyCode::Escape),
                    "BKSP" | "BACKSPACE" => Some(KeyCode::Backspace),
                    "DEL" | "DELETE" => Some(KeyCode::Delete),
                    "0" => Some(KeyCode::Digit0),
                    "1" => Some(KeyCode::Digit1),
                    "2" => Some(KeyCode::Digit2),
                    "3" => Some(KeyCode::Digit3),
                    "4" => Some(KeyCode::Digit4),
                    "5" => Some(KeyCode::Digit5),
                    "6" => Some(KeyCode::Digit6),
                    "7" => Some(KeyCode::Digit7),
                    _ => None,
                };
                if let (Some(kc), Some(held)) = (parsed, down) {
                    if held {
                        extra.keys.press(kc);
                    } else {
                        extra.keys.release(kc);
                    }
                    r#"{"ok":true}"#.to_owned()
                } else if let Some(kc) = parsed {
                    if shift {
                        extra.keys.press(KeyCode::ShiftLeft);
                        inbox.pending_key_releases.push(KeyCode::ShiftLeft);
                    }
                    extra.keys.press(kc);
                    inbox.pending_key_releases.push(kc);
                    if let Some((win_ent, _, _)) = extra.primary_win.iter().next() {
                        let logical_opt = match kc {
                            KeyCode::Backspace => Some(Key::Backspace),
                            KeyCode::Escape => Some(Key::Escape),
                            _ => None,
                        };
                        if let Some(logical_key) = logical_opt {
                            extra.key_events.write(KeyboardInput {
                                key_code: kc,
                                logical_key,
                                state: ButtonState::Pressed,
                                text: None,
                                repeat: false,
                                window: win_ent,
                            });
                        }
                    }
                    r#"{"ok":true}"#.to_owned()
                } else {
                    qa_err(format!("unknown key {key}"))
                }
            }
            QaCommand::TypeText { text } => {
                let win_ent = extra
                    .primary_win
                    .iter()
                    .next()
                    .map(|(e, _, _)| e)
                    .unwrap_or(Entity::PLACEHOLDER);
                for ch in text.chars() {
                    let (key_code, logical_key, text_val) = if ch == '\x08' {
                        (KeyCode::Backspace, Key::Backspace, None)
                    } else {
                        let s = ch.to_string();
                        (
                            KeyCode::Unidentified(
                                bevy::input::keyboard::NativeKeyCode::Unidentified,
                            ),
                            Key::Character(s.as_str().into()),
                            Some(s.as_str().into()),
                        )
                    };
                    extra.key_events.write(KeyboardInput {
                        key_code,
                        logical_key,
                        state: ButtonState::Pressed,
                        text: text_val,
                        repeat: false,
                        window: win_ent,
                    });
                }
                r#"{"ok":true}"#.to_owned()
            }
            QaCommand::InjectMouse {
                action,
                button,
                x,
                y,
                shift,
            } => {
                if let Some((window, mut win, _)) = extra.primary_win.iter_mut().next() {
                    extra.cursor_events.write(bevy::window::CursorMoved{window, position:Vec2::new(x,y),delta:None});
                    let sf = f64::from(win.scale_factor());
                    let logical=Vec2::new(x,y).as_dvec2()*sf/f64::from(extra.gui_size.scale.max(1));
                    *extra.gui_pointer=mcrs_minecraft_gui_scene::GuiPointer::new(logical);
                    win.set_physical_cursor_position(Some(bevy::math::DVec2::new(
                        f64::from(x) * sf,
                        f64::from(y) * sf,
                    )));
                }
                let mb = match button.as_deref().unwrap_or("left") {
                    "right" => MouseButton::Right,
                    "middle" => MouseButton::Middle,
                    _ => MouseButton::Left,
                };
                if shift {
                    extra.keys.press(KeyCode::ShiftLeft);
                    inbox.pending_key_releases.push(KeyCode::ShiftLeft);
                }
                // Native inventory listens to messages, custom HUD reads ButtonInput.
                if matches!(action.as_str(),"down"|"click"|"up")
                    && extra.screen_stack.as_deref().is_some_and(|s|s.iter().next().is_some())
                    && let Some((window,_,_))=extra.primary_win.iter().next(){
                    let state=if action=="up"{ButtonState::Released}else{ButtonState::Pressed};
                    extra.mouse_events.write(bevy::input::mouse::MouseButtonInput{window,button:mb,state});
                }
                match action.as_str() {
                    "move" => {}
                    "wheel_up" | "wheel_down" => {
                        if let Some((window, _, _)) = extra.primary_win.iter().next() {
                            extra.wheel_events.write(bevy::input::mouse::MouseWheel {
                                unit: bevy::input::mouse::MouseScrollUnit::Line,
                                phase: bevy::input::touch::TouchPhase::Moved,
                                x: 0.,
                                y: if action == "wheel_up" { 1. } else { -1. },
                                window,
                            });
                        }
                    }
                    "down" => extra.mouse_buttons.press(mb),
                    "up" => extra.mouse_buttons.release(mb),
                    "click" => {
                        extra.mouse_buttons.press(mb);
                        inbox.pending_mouse_releases.push(mb);
                    }
                    other => {
                        let _ = req
                            .reply
                            .send(qa_err(format!("unknown mouse action {other}")));
                        continue;
                    }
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
    fn replay_integrates_across_the_turn_and_stops_once() {
        for hz in [30, 60, 144] {
            let mut trace = SwayReplay::default();
            let mut total = 0.;
            for _ in 0..5 * hz {
                total += trace.next(1. / hz as f32, [0.; 2]);
            }
            assert!((total - 24_f32).abs() < 0.002);
            assert!(trace.rows.len().abs_diff(4 * hz) <= 1);
            assert!(trace.done());
        }
    }

    #[test]
    fn smoke_fixture_rejects_unbounded_arrays_and_out_of_scene_values() {
        for cloud in ["[40,-59,8,4]", "[0,0,0,2]", "[0,4,0,10]"] {
            let req = format!(r#"{{"op":"smoke_preview","cloud":{cloud}}}"#);
            assert!(serde_json::from_str::<QaCommand>(&req).is_ok(), "{cloud}");
        }
        for cloud in ["[513,2,2,4]", "[0,-65,0,4]", "[0,1,1,0]", "[1,2,3,11]", "[1,2,3]"] {
            let req = format!(r#"{{"op":"smoke_preview","cloud":{cloud}}}"#);
            assert!(serde_json::from_str::<QaCommand>(&req).is_err(), "{cloud}");
        }
    }

    #[test]
    fn flat_camera_fixture_rejects_out_of_scene_poses() {
        for pose in ["[0,-1,0,45]", "[600,8,2,20]", "[0,2,0,180]", "[0,3]"] {
            let msg = format!(r#"{{"op":"set_uav_preview","spec_id":"mavic_3t","flat_pose":{pose}}}"#);
            assert!(serde_json::from_str::<QaCommand>(&msg).is_err(), "{pose}");
        }
        for msg in [
            r#"{"op":"set_uav_preview","spec_id":"mavic_3t"}"#,
            r#"{"op":"set_uav_preview","spec_id":"mavic_3t","flat_pose":[32.2,75,-12,89]}"#,
        ] {
            assert!(serde_json::from_str::<QaCommand>(msg).is_ok());
        }
    }

    #[test]
    fn camera_sweep_ends_without_an_extra_frame() {
        assert!(CameraSweep::new(f32::NAN, 1.).is_none());
        assert!(CameraSweep::new(1., -1.).is_none());
        assert!(CameraSweep::new(120., 60.).is_none());
        let mut sweep = CameraSweep::new(-720., 0.125).unwrap();
        assert_eq!(sweep.step(0.0625), -45.);
        assert_eq!(sweep.step(0.125), -45.);
        assert_eq!(sweep.step(0.125), 0.);
    }

    #[test]
    fn focus_probe_requires_an_explicit_state() {
        assert!(matches!(
            serde_json::from_str::<QaCommand>(
                r#"{"op":"window_focus","focused":false,"restore":true}"#
            ),
            Ok(QaCommand::WindowFocus {
                focused: false,
                restore: true
            })
        ));
        assert!(serde_json::from_str::<QaCommand>(r#"{"op":"window_focus"}"#).is_err());
    }

    #[test]
    fn profiling_toggles_are_explicit_isolated_and_reversible() {
        let old: QaCommand = serde_json::from_str(r#"{"op":"gpu_timing","enabled":true}"#).unwrap();
        assert!(matches!(
            old,
            QaCommand::GpuTiming {
                enabled: true,
                detailed: false
            }
        ));
        assert!(
            serde_json::from_str::<QaCommand>(r#"{"op":"profile_effects","omit":"other"}"#)
                .is_err()
        );
        let mut cfg = Sector0RenderConfig {
            preset: Sector0ShaderPreset::Medium,
            ..Default::default()
        };
        let full = cfg.resolve();
        for (omitted, flags) in [
            (Omit::All, [false; 5]),
            (Omit::Lights, [true, false, true, true, true]),
            (Omit::Water, [true, true, false, true, true]),
            (Omit::Foliage, [true, true, true, true, false]),
            (Omit::Atmosphere, [true, true, true, false, true]),
            (Omit::Shadows, [false, true, true, true, true]),
            (Omit::None, [true; 5]),
        ] {
            let cards = omitted.apply(&mut cfg);
            let plan = cfg.resolve();
            assert_eq!(cfg.preset, Sector0ShaderPreset::Medium);
            assert_eq!(
                [
                    plan.cascade_count != 0,
                    plan.max_dynamic_lights != 0,
                    plan.enable_water_pass,
                    plan.enable_atmosphere,
                    cards == QaFoliage::Full
                ],
                flags
            );
        }
        assert_eq!(cfg.resolve(), full);
    }

    #[test]
    fn parses_all_qa_graphics_commands() {
        let cases = [
            r#"{"op":"set_preset","preset":"high"}"#,
            r#"{"op":"frame_report"}"#,
            r#"{"op":"set_optics","optics":"flir_whot"}"#,
            r#"{"op":"force_headlights","enabled":true}"#,
            r#"{"op":"spawn_test_lights","pos":[0.0,-59.0,8.0],"count":48}"#,
            r#"{"op":"spawn_test_spotlight","pos":[0.0,-58.5,10.0],"dir":[0.0,0.0,-1.0]}"#,
            r#"{"op":"spawn_test_spotlight","pos":[0.0,-58.5,10.0],"dir":[0.0,0.0,-1.0],"radius":28.0,"intensity":2.6,"outer_deg":26.0,"inner_deg":14.0,"clear":true}"#,
            r#"{"op":"trigger_blast","pos":[0.0,-60.0,6.0],"radius":5.0}"#,
            r#"{"op":"set_status_fx","concussion":0.5,"medical_desat":0.3,"uav_signal":0.2}"#,
            r#"{"op":"set_swallow_demo","active":true,"speed":0.5,"hold_s":0.3,"slim":true,"time_s":1.9}"#,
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
