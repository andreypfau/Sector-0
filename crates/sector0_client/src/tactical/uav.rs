use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};

use bevy::camera::CameraUpdateSystems;
use bevy::ecs::system::SystemParam;
use bevy::input::mouse::{AccumulatedMouseMotion, MouseWheel};
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use glam::{DVec3, Vec3};
use mcrs_minecraft_client::camera::PlayerCamera;
use mcrs_minecraft_client_gui::hud_visibility::HudVisibility;
use mcrs_minecraft_client_world::attack_input::AttackInput;
use mcrs_minecraft_client_world::movement_input::MovementInput;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_client_world::screen::Screen;
use mcrs_minecraft_engine_item::Slots;
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_gui_screen::ScreenStack;
use mcrs_minecraft_item_component::CustomData;
use mcrs_minecraft_network::client::ClientConnection;
use mcrs_minecraft_render::CameraOrigin;
use sector0_protocol::messages::{
    FPV_INPUT_FLAG_DETONATE_MANUAL, FPV_INPUT_FLAG_MOTORS_ARMED, FPV_INPUT_FLAG_RTH_REQUEST,
    FpvControlInputMsg, FpvLinkTelemetryMsg, SpotTargetRequestMsg, StrategicViewCenterMsg,
    UAV_FLAG_FLIR_FEED, UavCameraSwitchMsg, UavCommandMsg, UavEquipmentActionMsg, UavFlightPhase,
    UavGimbalControlMsg, UavLaunchOrderMsg, UavLauncherInteractMsg, UavLauncherStateMsg,
    UavPayloadDropMsg, UavWaypointEntry,
};
use sector0_protocol::{ClientMessage, ServerMessage};

use crate::audio::{InterfaceCue, PlaySoundRequest};
use crate::infantry::control::apply_infantry_camera_effects;
use crate::infantry::state::InfantryControlState;
use crate::protocol_bridge::{
    ClientUavRecord, Sector0ClientWorldState, Sector0ServerEvent, send_sector0_client_message,
};
use crate::render::config::{OpticsMode, Sector0RenderConfig};
use crate::tactical::artillery::{ArtilleryMapState, sample_sat_tile_ground_y};
use crate::tactical::gear_ui::GearUiState;
use crate::tactical::radio_ew::RadioEwState;
use crate::tactical::{
    UiBtnStyle, UiRect, compute_required_stream_radius_chunks, cursor_to_ground_plane,
    resolve_strategic_pitch_deg, world_to_screen_px,
};
use crate::vehicle::camera::{mc_orientation, override_vehicle_camera};
use crate::vehicle::control::{VehicleControlState, mc_look_dir};

pub const UAV_TABLET_ALT_MIN_M: f32 = 36.0;
pub const UAV_TABLET_ALT_MAX_M: f32 = 420.0;
pub const UAV_TABLET_ALT_DEFAULT_M: f32 = 105.0;
pub const UAV_TABLET_PITCH_DEG: f32 = 62.0;
pub const UAV_TABLET_FOV_DEG: f32 = crate::tactical::artillery::ARTY_FOV_DEG;
pub const UAV_SIDEBAR_W: f32 = 316.0;
pub const LAUNCHER_REMOTE_RANGE_M: f64 = 25.0;

const LAUNCHER_HINT_NONE: u8 = 0;
const LAUNCHER_HINT_RMB_LOAD: u8 = 1;
const LAUNCHER_HINT_E_EMPTY: u8 = 2;
const LAUNCHER_HINT_E_DECK: u8 = 3;

static LAUNCHER_CROSSHAIR_HINT: AtomicU8 = AtomicU8::new(LAUNCHER_HINT_NONE);

fn set_launcher_crosshair_hint(code: u8) {
    LAUNCHER_CROSSHAIR_HINT.store(code, Ordering::Relaxed);
}

/// Live on-foot crosshair hint when aiming at a deployed Shahed/Lancet launcher.
#[allow(dead_code)]
#[must_use]
pub(crate) fn live_launcher_crosshair_hint() -> Option<&'static str> {
    match LAUNCHER_CROSSHAIR_HINT.load(Ordering::Relaxed) {
        LAUNCHER_HINT_RMB_LOAD => Some("[ПКМ] ЗАРЯДИТЬ БПЛА"),
        LAUNCHER_HINT_E_EMPTY => Some("[E] КАРТА ПУСКА  [R] ЗАРЯД  [SHFT+E] СВЕРН."),
        LAUNCHER_HINT_E_DECK => Some("[E] КАРТА ПУСКА  [SHFT+E] СВЕРН."),
        _ => None,
    }
}

/// World-space target info for an aimed deployed Shahed/Lancet launcher (for 3D `WorldCallout`).
#[derive(Clone, Debug, PartialEq)]
pub struct AimedLauncherCallout {
    pub id: u32,
    pub pos: [f64; 3],
    pub state: u8,
    pub spec_id: String,
    /// `true` when the player is holding a matching drone item to RMB-load this empty launcher.
    pub holding_matching_drone: bool,
    /// `true` when the launcher is empty (`state == 3`) and has no reserve drones (`reserve_drones == 0`).
    pub needs_drone_item: bool,
}

/// World-space target info for an aimed landed/recoverable UAV (for 3D `WorldCallout`).
#[derive(Clone, Debug, PartialEq)]
pub struct AimedLandedUavCallout {
    pub uav_id: u32,
    pub pos: [f64; 3],
    pub spec_id: String,
}

/// Responsive layout & typography metrics shared identically between `build_uav_tablet_layout`
/// (hit-testing) and `draw_uav_mission_tablet` (`hud_draw.rs`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UavTabletMetrics {
    pub scale: f32,
    pub margin: f32,
    pub top_bar_y: f32,
    pub top_bar_h: f32,
    pub sidebar_y: f32,
    pub sidebar_w: f32,
    pub pad: f32,
    pub gap: f32,
    pub sec_h: f32,
    pub row_h: f32,
    pub row_step: f32,
    pub btn_h: f32,
    pub primary_h: f32,
    pub step_w: f32,
    pub del_w: f32,
    pub warn_h: f32,
    pub hint_bar_h: f32,
    pub font_title: f32,
    pub font_status: f32,
    pub font_section: f32,
    pub font_value: f32,
    pub font_hint: f32,
    pub font_wp_num: f32,
    pub font_wp_alt: f32,
}

#[must_use]
pub fn uav_tablet_metrics(h: f32) -> UavTabletMetrics {
    let safe_h = if h.is_finite() { h.max(360.0) } else { 720.0 };
    let scale = (safe_h / 720.0).clamp(1.0, 1.55);
    let margin = (12.0 * scale).round();
    let top_bar_y = (10.0 * scale).round();
    let top_bar_h = (44.0 * scale).round();
    let sidebar_y = top_bar_y + top_bar_h + (8.0 * scale).round();
    let sidebar_w = (316.0 * scale).clamp(300.0, 440.0).round();
    let pad = (14.0 * scale).round();
    let gap = (6.0 * scale).round();
    let sec_h = (18.0 * scale).round();
    let row_h = (30.0 * scale).round();
    let row_step = row_h + (4.0 * scale).round();
    let btn_h = (34.0 * scale).round();
    let primary_h = (42.0 * scale).round();
    let step_w = (38.0 * scale).round();
    let del_w = (30.0 * scale).round();
    let warn_h = (28.0 * scale).round();
    let hint_bar_h = (30.0 * scale).round();
    UavTabletMetrics {
        scale,
        margin,
        top_bar_y,
        top_bar_h,
        sidebar_y,
        sidebar_w,
        pad,
        gap,
        sec_h,
        row_h,
        row_step,
        btn_h,
        primary_h,
        step_w,
        del_w,
        warn_h,
        hint_bar_h,
        font_title: 1.85 * scale,
        font_status: 1.50 * scale,
        font_section: 1.35 * scale,
        font_value: 1.70 * scale,
        font_hint: 1.30 * scale,
        font_wp_num: 1.40 * scale,
        font_wp_alt: 1.25 * scale,
    }
}

/// Computes deterministic visible `(selector_rows, waypoint_rows)` caps so the top sidebar stack
/// never overlaps the bottom Launch / Reload / PackUp / Warning controls at any viewport height.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn uav_tablet_visible_counts(
    h: f32,
    entries_len: usize,
    show_selector: bool,
    is_in_flight: bool,
    profile: UavProfile,
    terminal_mode: u8,
    waypoints_len: usize,
    has_target: bool,
    has_launcher_action_row: bool,
) -> (usize, usize) {
    let m = uav_tablet_metrics(h);
    let safe_h = if h.is_finite() { h.max(360.0) } else { 720.0 };
    let sh = (safe_h - m.sidebar_y - m.margin).max(360.0);

    let bottom_h = if is_in_flight {
        let mut bh = m.pad + m.gap;
        if profile.supports_rth {
            bh += m.btn_h + m.gap;
        }
        bh += m.btn_h + m.gap;
        if profile.supports_direct_dive {
            bh += m.btn_h + m.gap;
        }
        if profile.supports_camera {
            bh += m.primary_h + m.gap;
        }
        bh
    } else {
        let mut bh = m.pad + m.primary_h + m.gap + m.warn_h + m.gap;
        if has_launcher_action_row {
            bh += m.btn_h + m.gap;
        }
        bh
    };

    let mut fixed_top = m.pad;
    if show_selector {
        fixed_top += m.sec_h + m.gap;
    }
    if !is_in_flight {
        fixed_top += m.sec_h;
        if has_target {
            fixed_top += m.row_step;
        }
        fixed_top += m.sec_h + m.btn_h + m.gap;
        let show_orbit = !profile.supports_direct_dive
            || (terminal_mode == 1 && (profile.max_orbit_r_m - profile.min_orbit_r_m) > 1.0);
        if show_orbit {
            fixed_top += m.sec_h + m.btn_h + m.gap;
        }
        fixed_top += m.btn_h + m.gap;
        if profile.supports_direct_dive {
            fixed_top += m.btn_h + m.gap;
        }
    } else {
        fixed_top += (130.0 * m.scale).round();
    }

    let avail = (sh - fixed_top - bottom_h).max(0.0);
    let total_rows = (avail / m.row_step.max(1.0)).floor().max(0.0) as usize;
    let want_sel = if show_selector { entries_len.min(5) } else { 0 };
    let want_wp = if is_in_flight {
        0
    } else {
        waypoints_len.min(5usize.min(profile.max_waypoints))
    };

    if want_sel + want_wp <= total_rows {
        (want_sel, want_wp)
    } else if is_in_flight {
        (want_sel.min(total_rows.max(usize::from(show_selector))), 0)
    } else {
        let min_sel = usize::from(show_selector && want_sel > 0);
        let sel_cap = want_sel.min(total_rows.saturating_sub(want_wp.min(2)).max(min_sel));
        let wp_cap = want_wp.min(total_rows.saturating_sub(sel_cap));
        (sel_cap, wp_cap)
    }
}

fn required_launcher_spec_for_drone(drone_id: &str) -> Option<&'static str> {
    match drone_id {
        "shahed_136" => Some("shahed_launcher_rail"),
        "lancet_3" => Some("lancet_3_catapult"),
        _ => None,
    }
}

fn resolve_quad_ground_payload_id(
    drone_id: &str,
    bench_item_id: Option<&str>,
    carries_og7v: bool,
    carries_pg7vl: bool,
    is_creative: bool,
) -> String {
    if let Some(item) = bench_item_id {
        return item.to_owned();
    }
    if drone_id == "fpv_quad_10" {
        if carries_og7v {
            return "og7v_warhead".to_owned();
        }
        if carries_pg7vl || is_creative {
            return "pg7vl_warhead".to_owned();
        }
    }
    String::new()
}

fn find_aimed_empty_catapult_launcher(
    world_state: &Sector0ClientWorldState,
    eye: DVec3,
    look: Vec3,
    drone_id: &str,
) -> Option<(u32, f32)> {
    let req_spec = required_launcher_spec_for_drone(drone_id)?;
    if !eye.is_finite() || !look.is_finite() || look.length_squared() < 1e-4 {
        return None;
    }
    let look_n = look.normalize_or_zero();
    world_state
        .uav_launchers
        .values()
        .filter(|l| l.state == 3 && l.spec_id == req_spec)
        .filter_map(|l| {
            let lp = DVec3::from_array(l.pos) + DVec3::Y * 0.6;
            if !lp.is_finite() {
                return None;
            }
            let d = eye.distance(lp);
            let dot = look_n.dot((lp - eye).as_vec3().normalize_or_zero());
            (d.is_finite() && d <= 6.5 && dot.is_finite() && dot > 0.55)
                .then_some((l.launcher_id, l.yaw_rad, d))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(lid, lyaw, _)| (lid, lyaw))
}

fn find_aimed_launcher<'a>(
    world_state: &'a Sector0ClientWorldState,
    eye: DVec3,
    look: Vec3,
) -> Option<&'a UavLauncherStateMsg> {
    if !eye.is_finite() || !look.is_finite() || look.length_squared() < 1e-4 {
        return None;
    }
    let look_n = look.normalize_or_zero();
    world_state
        .uav_launchers
        .values()
        .filter(|l| l.state != 4)
        .filter_map(|l| {
            let lp = DVec3::from_array(l.pos) + DVec3::Y * 0.6;
            if !lp.is_finite() {
                return None;
            }
            let d = eye.distance(lp);
            let dot = look_n.dot((lp - eye).as_vec3().normalize_or_zero());
            (d.is_finite() && d <= 5.5 && dot.is_finite() && dot > 0.72).then_some((l, d))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(l, _)| l)
}

fn find_aimed_landed_uav<'a>(
    world_state: &'a Sector0ClientWorldState,
    ppos: [f64; 3],
    eye: DVec3,
    look: Vec3,
) -> Option<&'a ClientUavRecord> {
    if !eye.is_finite() || !look.is_finite() || look.length_squared() < 1e-4 {
        return None;
    }
    let look_n = look.normalize_or_zero();
    let feet = DVec3::from_array(ppos);
    world_state
        .uavs
        .values()
        .filter(|r| can_pick_up(r, feet))
        .filter_map(|r| {
            let up = DVec3::from_array(r.pos);
            if !up.is_finite() {
                return None;
            }
            let d = eye.distance(up);
            let dot = look_n.dot((up - eye).as_vec3().normalize_or_zero());
            (d.is_finite() && d <= 5.5 && dot.is_finite() && dot > 0.72).then_some((r, d))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(r, _)| r)
}

/// Server UAV / gimbal forward direction (`uav_plugin.rs`: yaw=0 -> -Z, +yaw -> CCW/left).
#[must_use]
pub fn uav_server_forward(yaw_rad: f32, pitch_rad: f32) -> Vec3 {
    let cp = pitch_rad.cos();
    Vec3::new(-yaw_rad.sin() * cp, pitch_rad.sin(), -yaw_rad.cos() * cp).normalize_or_zero()
}

/// Per-spec strategic UAV mission capabilities matching Java `UavMissionScreen.UavProfile`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UavProfile {
    pub spec_id: &'static str,
    pub display_name: &'static str,
    pub max_waypoints: usize,
    pub min_alt_m: f32,
    pub max_alt_m: f32,
    pub default_alt_m: f32,
    pub min_orbit_r_m: f32,
    pub max_orbit_r_m: f32,
    pub default_orbit_r_m: f32,
    pub dive_angle_deg: f32,
    pub supports_direct_dive: bool,
    pub supports_camera: bool,
    pub supports_rth: bool,
}

impl UavProfile {
    #[must_use]
    pub fn for_spec(spec_id: &str) -> Self {
        if spec_id.contains("lancet") {
            Self {
                spec_id: "lancet_3",
                display_name: "LANCET-3",
                max_waypoints: 4,
                min_alt_m: 80.0,
                max_alt_m: 160.0,
                default_alt_m: 110.0,
                min_orbit_r_m: 80.0,
                max_orbit_r_m: 130.0,
                default_orbit_r_m: 95.0,
                dive_angle_deg: 55.0,
                supports_direct_dive: true,
                supports_camera: true,
                supports_rth: true,
            }
        } else if spec_id.contains("puma") || spec_id.contains("rq20") {
            Self {
                spec_id: "rq20_puma",
                display_name: "RQ-20 PUMA",
                max_waypoints: 8,
                min_alt_m: 35.0,
                max_alt_m: 260.0,
                default_alt_m: 75.0,
                min_orbit_r_m: 50.0,
                max_orbit_r_m: 220.0,
                default_orbit_r_m: 90.0,
                dive_angle_deg: 0.0,
                supports_direct_dive: false,
                supports_camera: true,
                supports_rth: true,
            }
        } else {
            Self {
                spec_id: "shahed_136",
                display_name: "SHAHED-136",
                max_waypoints: 8,
                min_alt_m: 40.0,
                max_alt_m: 160.0,
                default_alt_m: 70.0,
                min_orbit_r_m: 120.0,
                max_orbit_r_m: 120.0,
                default_orbit_r_m: 120.0,
                dive_angle_deg: 48.0,
                supports_direct_dive: true,
                supports_camera: false,
                supports_rth: false,
            }
        }
    }
}

#[must_use]
pub fn uav_spec_supports_camera(spec_id: &str) -> bool {
    matches!(
        spec_id,
        "fpv_quad_10" | "mavic_3t" | "rq20_puma" | "lancet_3"
    )
}

#[must_use]
pub fn is_strategic_uav_spec(spec_id: &str) -> bool {
    spec_id.contains("shahed") || spec_id.contains("lancet") || spec_id.contains("puma")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UavCameraKind {
    FpvQuad,
    MavicGimbal,
    PumaGimbal,
    LancetNose,
    ShahedNose,
}

impl UavCameraKind {
    #[must_use]
    pub fn from_spec_id(spec_id: &str) -> Self {
        match spec_id {
            "fpv_quad_10" => Self::FpvQuad,
            "mavic_3t" => Self::MavicGimbal,
            "rq20_puma" => Self::PumaGimbal,
            "lancet_3" => Self::LancetNose,
            _ => Self::ShahedNose,
        }
    }

    #[must_use]
    pub fn zoom_levels(self) -> &'static [f32] {
        match self {
            Self::FpvQuad | Self::ShahedNose => &[1.0],
            Self::MavicGimbal => &[1.0, 4.0, 12.0, 28.0],
            Self::PumaGimbal => &[1.0, 4.0, 8.0, 16.0],
            Self::LancetNose => &[1.0, 2.0, 4.0],
        }
    }

    #[must_use]
    pub fn max_zoom(self) -> f32 {
        self.zoom_levels().last().copied().unwrap_or(1.0)
    }

    /// Snaps to the next quick preset strictly above `current_zoom * 1.05`, or wraps to `1.0`.
    #[must_use]
    pub fn next_zoom_preset(self, current_zoom: f32) -> f32 {
        if self.max_zoom() <= 1.0 {
            return 1.0;
        }
        let threshold = current_zoom.max(1.0) * 1.05;
        self.zoom_levels()
            .iter()
            .copied()
            .find(|&z| z > threshold)
            .unwrap_or(1.0)
    }

    #[must_use]
    pub fn nearest_zoom_index(self, zoom: f32) -> u8 {
        let z = zoom.max(1.0);
        self.zoom_levels()
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| (z / **a).ln().abs().total_cmp(&(z / **b).ln().abs()))
            .map_or(0, |(i, _)| i as u8)
    }

    #[must_use]
    pub fn base_fov_deg(self) -> f32 {
        match self {
            Self::FpvQuad => 110.0,
            Self::LancetNose | Self::MavicGimbal | Self::PumaGimbal => 62.0,
            Self::ShahedNose => 78.0,
        }
    }

    #[must_use]
    pub fn supports_flir(self) -> bool {
        matches!(self, Self::MavicGimbal | Self::PumaGimbal)
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::FpvQuad => "FPV-10",
            Self::MavicGimbal => "MAVIC-3T",
            Self::PumaGimbal => "RQ-20 PUMA",
            Self::LancetNose => "LANCET-3",
            Self::ShahedNose => "SHAHED-136",
        }
    }
}

/// Selected target unit inside the P UAV Mission Tablet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UavTabletSelection {
    HandPuma,
    Launcher(u32),
    ActiveUav(u32),
}

#[derive(Clone, Debug)]
pub struct UavSelectorEntry {
    pub selection: UavTabletSelection,
    pub spec_id: String,
    pub label: String,
    pub ready_or_active: bool,
}

#[derive(Clone, Debug)]
pub struct SavedUavPlan {
    pub terminal_mode: u8,
    pub cruise_alt_m: f32,
    pub orbit_radius_m: f32,
    pub waypoints: Vec<UavWaypointEntry>,
    pub target_pos: Option<[f64; 3]>,
}

impl SavedUavPlan {
    #[must_use]
    pub fn for_profile(p: UavProfile) -> Self {
        Self {
            terminal_mode: if p.supports_direct_dive { 0 } else { 1 },
            cruise_alt_m: p.default_alt_m,
            orbit_radius_m: p.default_orbit_r_m,
            waypoints: Vec::new(),
            target_pos: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UavDragTarget {
    Waypoint(usize),
    TargetPin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UavTabletAction {
    SelectUnit(UavTabletSelection),
    SelectWaypoint(usize),
    DeleteWaypoint(usize),
    SelectTargetPin,
    ClearTargetPin,
    AltMinus,
    AltPlus,
    OrbitMinus,
    OrbitPlus,
    ArmAddWaypoint,
    ArmSetTarget,
    ToggleTerminalMode,
    TakeCamera,
    PrimaryLaunchOrDive,
    RetargetInFlight,
    ReturnHome,
    ResetPlan,
    ReloadLauncher,
    PackUpLauncher,
}

#[derive(Clone, Debug)]
pub struct UavTabletButton {
    pub action: UavTabletAction,
    pub rect: UiRect,
    pub label: String,
    pub sub_label: String,
    pub style: UiBtnStyle,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default)]
pub struct QaUavPreview {
    pub active_uav: Option<ClientUavRecord>,
    pub telemetry: Option<FpvLinkTelemetryMsg>,
}

#[derive(Clone, Debug)]
pub struct FpvFlightPredictor {
    pub uav_id: Option<u32>,
    pub mass_kg: f32,
    pub acro_mode: bool,
    pub mavic_mode: bool,
    pub motors_armed: bool,
    // Mode-2 Acro stick state
    pub throttle01: f32,
    pub yaw_axis: f32,
    roll_axis_raw: f32,
    pitch_axis_raw: f32,
    pub roll_axis: f32,
    pub pitch_axis: f32,
    // Smooth Stabilized / Mavic stick state
    pub forward_axis: f32,
    pub strafe_axis: f32,
    pub vertical_axis: f32,
    stab_yaw_axis_raw: f32,
    pub stab_yaw_axis: f32,
    // 40 ms angular inertia LPF state (deg/s)
    smooth_yaw_rate: f32,
    smooth_pitch_rate: f32,
    smooth_roll_rate: f32,
    // Predicted body orientation (Acro)
    pub body_orientation: glam::Quat,
    pub orientation_initialized: bool,
    // Tick-weighted mouse averages (20 Hz packet fidelity at 144+ Hz render rate)
    tick_roll_sum: f32,
    tick_pitch_sum: f32,
    tick_stab_yaw_sum: f32,
    tick_accum_dt_s: f32,
    // DJI Mavic local yaw & gimbal pitch prediction
    pub target_mavic_yaw_rad: f32,
    pub predicted_mavic_yaw_rad: f32,
    last_server_mavic_yaw_rad: f32,
    pub mavic_yaw_initialized: bool,
    pub target_mavic_pitch_deg: f32,
    pub smooth_mavic_pitch_deg: f32,
    mavic_mouse_idle_s: f32,
    // Lancet-3 manual dive steering state
    pub lancet_yaw_axis: f32,
    pub lancet_pitch_axis: f32,
    pub lancet_manual_engaged: bool,
}

impl Default for FpvFlightPredictor {
    fn default() -> Self {
        Self {
            uav_id: None,
            mass_kg: 1.05,
            acro_mode: true,
            mavic_mode: false,
            motors_armed: false,
            throttle01: 0.0,
            yaw_axis: 0.0,
            roll_axis_raw: 0.0,
            pitch_axis_raw: 0.0,
            roll_axis: 0.0,
            pitch_axis: 0.0,
            forward_axis: 0.0,
            strafe_axis: 0.0,
            vertical_axis: 0.0,
            stab_yaw_axis_raw: 0.0,
            stab_yaw_axis: 0.0,
            smooth_yaw_rate: 0.0,
            smooth_pitch_rate: 0.0,
            smooth_roll_rate: 0.0,
            body_orientation: glam::Quat::IDENTITY,
            orientation_initialized: false,
            tick_roll_sum: 0.0,
            tick_pitch_sum: 0.0,
            tick_stab_yaw_sum: 0.0,
            tick_accum_dt_s: 0.0,
            target_mavic_yaw_rad: 0.0,
            predicted_mavic_yaw_rad: 0.0,
            last_server_mavic_yaw_rad: 0.0,
            mavic_yaw_initialized: false,
            target_mavic_pitch_deg: -25.0,
            smooth_mavic_pitch_deg: -25.0,
            mavic_mouse_idle_s: 0.0,
            lancet_yaw_axis: 0.0,
            lancet_pitch_axis: 0.0,
            lancet_manual_engaged: false,
        }
    }
}

impl FpvFlightPredictor {
    const RC_RATE: f32 = 1.15;
    const SUPER_RATE: f32 = 0.67;
    const ANGULAR_INERTIA_TAU_S: f32 = 0.04;
    const MAX_SUBSTEP_DT_S: f32 = 1.0 / 128.0;
    const THROTTLE_RAMP_SPEED: f32 = 0.40;
    const YAW_RAMP_SPEED: f32 = 2.0;
    const YAW_DECAY_SPEED: f32 = 3.5;
    const MOUSE_AXIS_SCALE: f32 = 0.067;
    const DEFAULT_AIRBORNE_THROTTLE: f32 = 0.45;
    const AUTO_ARM_THROTTLE_THRESHOLD: f32 = 0.10;
    const STAB_MOVE_RAMP_SPEED: f32 = 3.5;
    const STAB_MOVE_DECAY_SPEED: f32 = 5.0;
    const MAVIC_CLIMB_RAMP_SPEED: f32 = 3.5;
    const MAVIC_CLIMB_DECAY_SPEED: f32 = 5.5;
    const MAVIC_LOOK_SENS_DEG_PER_DEG: f32 = 0.55;
    const MAVIC_GIMBAL_SMOOTH_TAU_S: f32 = 0.035;
    const MAVIC_YAW_KP_INV_DEG: f32 = 26.0;
    const MAVIC_MAX_YAW_LEAD_RAD: f32 = std::f32::consts::FRAC_PI_3;
    const ACRO_MOUSE_SMOOTH_TAU_S: f32 = 0.008;
    const STAB_YAW_SMOOTH_TAU_S: f32 = 0.035;
    const REFERENCE_FRAME_DT_S: f32 = 1.0 / 60.0;
    const MAVIC_IDLE_RECONCILE_DELAY_S: f32 = 0.35;
    const MAVIC_IDLE_RECONCILE_TAU_S: f32 = 0.40;
    const MAVIC_DEFAULT_PITCH_DEG: f32 = -25.0;

    fn bf_rate(input: f32) -> f32 {
        if !input.is_finite() {
            return 0.0;
        }
        let abs_in = input.abs();
        let angle_rate = 200.0 * Self::RC_RATE * input;
        let super_factor = 1.0 / (1.0 - abs_in * Self::SUPER_RATE).clamp(0.01, 1.0);
        angle_rate * super_factor
    }

    fn move_toward(current: f32, target: f32, max_delta: f32) -> f32 {
        let diff = target - current;
        if diff.abs() <= max_delta {
            target
        } else {
            current + max_delta.copysign(diff)
        }
    }

    fn wrap_angle_rad(angle: f32) -> f32 {
        if !angle.is_finite() {
            return 0.0;
        }
        (angle + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn reset_for_fpv_attach(
        &mut self,
        uav_id: u32,
        initial_orientation: glam::Quat,
        grounded_idle: bool,
        fiber_optic: bool,
    ) {
        self.reset();
        self.uav_id = Some(uav_id);
        self.acro_mode = true;
        self.mavic_mode = false;
        self.mass_kg = if fiber_optic { 1.85 } else { 1.05 };
        self.throttle01 = if grounded_idle {
            0.0
        } else {
            Self::DEFAULT_AIRBORNE_THROTTLE
        };
        self.motors_armed = !grounded_idle;
        self.body_orientation = initial_orientation.normalize();
        self.orientation_initialized = true;
    }

    pub fn reset_for_mavic_attach(
        &mut self,
        uav_id: u32,
        initial_yaw_rad: f32,
        initial_gimbal_pitch_deg: f32,
        grounded_idle: bool,
    ) {
        self.reset();
        self.uav_id = Some(uav_id);
        self.acro_mode = false;
        self.mavic_mode = true;
        self.motors_armed = !grounded_idle;
        let wrapped = Self::wrap_angle_rad(initial_yaw_rad);
        self.target_mavic_yaw_rad = wrapped;
        self.predicted_mavic_yaw_rad = wrapped;
        self.last_server_mavic_yaw_rad = wrapped;
        self.mavic_yaw_initialized = true;
        let clamped_pitch = if initial_gimbal_pitch_deg.is_finite() {
            initial_gimbal_pitch_deg.clamp(-90.0, 0.0)
        } else {
            Self::MAVIC_DEFAULT_PITCH_DEG
        };
        self.target_mavic_pitch_deg = clamped_pitch;
        self.smooth_mavic_pitch_deg = clamped_pitch;
    }

    pub fn reset_for_other(&mut self, uav_id: u32) {
        self.reset();
        self.uav_id = Some(uav_id);
        self.acro_mode = false;
    }

    pub fn set_acro_mode(
        &mut self,
        acro: bool,
        grounded_idle: bool,
        server_orientation: glam::Quat,
    ) {
        self.acro_mode = acro;
        self.mavic_mode = false;
        if acro {
            self.throttle01 = if grounded_idle {
                0.0
            } else {
                Self::DEFAULT_AIRBORNE_THROTTLE
            };
            self.smooth_yaw_rate = 0.0;
            self.smooth_pitch_rate = 0.0;
            self.smooth_roll_rate = 0.0;
            self.body_orientation = server_orientation.normalize();
            self.orientation_initialized = true;
        } else {
            self.forward_axis = 0.0;
            self.strafe_axis = 0.0;
            self.vertical_axis = 0.0;
            self.stab_yaw_axis_raw = 0.0;
            self.stab_yaw_axis = 0.0;
        }
        self.yaw_axis = 0.0;
        self.roll_axis_raw = 0.0;
        self.pitch_axis_raw = 0.0;
        self.roll_axis = 0.0;
        self.pitch_axis = 0.0;
        self.reset_tick_accumulators();
    }

    pub fn snap_mavic_pitch_deg(&mut self, pitch_deg: f32) {
        let clamped = if pitch_deg.is_finite() {
            pitch_deg.clamp(-90.0, 0.0)
        } else {
            Self::MAVIC_DEFAULT_PITCH_DEG
        };
        self.target_mavic_pitch_deg = clamped;
        self.smooth_mavic_pitch_deg = clamped;
    }

    pub fn consume_mavic_mouse_delta(
        &mut self,
        dx_deg: f32,
        dy_deg: f32,
        zoom_factor: f32,
        nadir_mode: bool,
    ) {
        if !dx_deg.is_finite() || !dy_deg.is_finite() {
            return;
        }
        let sens = Self::MAVIC_LOOK_SENS_DEG_PER_DEG / zoom_factor.max(1.0);
        if dx_deg.abs() > 1e-5 {
            let raw_target =
                Self::wrap_angle_rad(self.target_mavic_yaw_rad - (dx_deg * sens).to_radians());
            let lead = Self::wrap_angle_rad(raw_target - self.last_server_mavic_yaw_rad)
                .clamp(-Self::MAVIC_MAX_YAW_LEAD_RAD, Self::MAVIC_MAX_YAW_LEAD_RAD);
            self.target_mavic_yaw_rad = Self::wrap_angle_rad(self.last_server_mavic_yaw_rad + lead);
            self.mavic_mouse_idle_s = 0.0;
        }
        if !nadir_mode && dy_deg.abs() > 1e-5 {
            self.target_mavic_pitch_deg = (self.target_mavic_pitch_deg - dy_deg * sens).clamp(-90.0, 0.0);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_acro(
        &mut self,
        dt_s: f32,
        dx_deg: f32,
        dy_deg: f32,
        throttle_up: bool,
        throttle_down: bool,
        yaw_left: bool,
        yaw_right: bool,
        grounded_idle: bool,
        angular_locked: bool,
        server_orientation: glam::Quat,
    ) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        let dt = dt_s.min(0.1);
        let frame_scale = Self::REFERENCE_FRAME_DT_S / dt.clamp(1.0 / 480.0, 0.05);
        let mouse_alpha = 1.0 - (-dt / Self::ACRO_MOUSE_SMOOTH_TAU_S).exp();

        let raw_roll = if dx_deg.is_finite() && dx_deg.abs() > 1e-6 {
            (dx_deg * Self::MOUSE_AXIS_SCALE * frame_scale).clamp(-4.0, 4.0)
        } else {
            0.0
        };
        self.roll_axis_raw += mouse_alpha * (raw_roll - self.roll_axis_raw);
        if self.roll_axis_raw.abs() < 0.005 && raw_roll == 0.0 {
            self.roll_axis_raw = 0.0;
        }
        self.roll_axis = self.roll_axis_raw.clamp(-1.0, 1.0);

        let raw_pitch = if dy_deg.is_finite() && dy_deg.abs() > 1e-6 {
            (dy_deg * Self::MOUSE_AXIS_SCALE * frame_scale).clamp(-4.0, 4.0)
        } else {
            0.0
        };
        self.pitch_axis_raw += mouse_alpha * (raw_pitch - self.pitch_axis_raw);
        if self.pitch_axis_raw.abs() < 0.005 && raw_pitch == 0.0 {
            self.pitch_axis_raw = 0.0;
        }
        self.pitch_axis = self.pitch_axis_raw.clamp(-1.0, 1.0);

        if !grounded_idle {
            self.motors_armed = true;
        }
        let thr_dir = f32::from(throttle_up) - f32::from(throttle_down);
        let yaw_target = f32::from(yaw_right) - f32::from(yaw_left);
        let mass_scale = (1.05 / self.mass_kg.max(0.25)).sqrt();

        let sub_steps = ((dt / Self::MAX_SUBSTEP_DT_S).ceil() as usize).max(1);
        let sub_dt = dt / (sub_steps as f32);
        let lpf_alpha = sub_dt / (sub_dt + Self::ANGULAR_INERTIA_TAU_S);
        let lock_ang = grounded_idle || angular_locked;

        for _ in 0..sub_steps {
            self.throttle01 =
                (self.throttle01 + thr_dir * Self::THROTTLE_RAMP_SPEED * sub_dt).clamp(0.0, 1.0);
            if grounded_idle && thr_dir > 0.0 && self.throttle01 > Self::AUTO_ARM_THROTTLE_THRESHOLD {
                self.motors_armed = true;
            }
            let yaw_speed = if yaw_target != 0.0 {
                Self::YAW_RAMP_SPEED
            } else {
                Self::YAW_DECAY_SPEED
            };
            self.yaw_axis = Self::move_toward(self.yaw_axis, yaw_target, yaw_speed * sub_dt);

            if lock_ang {
                self.smooth_yaw_rate = 0.0;
                self.smooth_pitch_rate = 0.0;
                self.smooth_roll_rate = 0.0;
            } else {
                let target_yaw = Self::bf_rate(self.yaw_axis) * mass_scale;
                let target_pitch = Self::bf_rate(self.pitch_axis) * mass_scale;
                let target_roll = Self::bf_rate(self.roll_axis) * mass_scale;
                self.smooth_yaw_rate += lpf_alpha * (target_yaw - self.smooth_yaw_rate);
                self.smooth_pitch_rate += lpf_alpha * (target_pitch - self.smooth_pitch_rate);
                self.smooth_roll_rate += lpf_alpha * (target_roll - self.smooth_roll_rate);

                let delta = Vec3::new(
                    (-self.smooth_pitch_rate).to_radians(),
                    (-self.smooth_yaw_rate).to_radians(),
                    (-self.smooth_roll_rate).to_radians(),
                ) * sub_dt;
                self.body_orientation =
                    (self.body_orientation * glam::Quat::from_scaled_axis(delta)).normalize();
            }
        }

        let srv = server_orientation.normalize();
        if !self.orientation_initialized {
            self.body_orientation = srv;
            self.orientation_initialized = true;
        } else if lock_ang {
            let blend = 1.0 - (-dt / 0.05).exp();
            self.body_orientation = self.body_orientation.slerp(srv, blend).normalize();
        } else {
            let dot = self.body_orientation.dot(srv).abs().clamp(0.0, 1.0);
            let err = 2.0 * dot.acos();
            let tau = if err > 15.0_f32.to_radians() { 0.045 } else { 0.14 };
            let blend = 1.0 - (-dt / tau).exp();
            self.body_orientation = self.body_orientation.slerp(srv, blend).normalize();
        }

        self.tick_roll_sum += self.roll_axis * dt;
        self.tick_pitch_sum += self.pitch_axis * dt;
        self.tick_accum_dt_s += dt;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_stabilized(
        &mut self,
        dt_s: f32,
        dx_deg: f32,
        forward: bool,
        backward: bool,
        left: bool,
        right: bool,
        climb: bool,
        descend: bool,
        grounded_idle: bool,
    ) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        let dt = dt_s.min(0.1);
        let frame_scale = Self::REFERENCE_FRAME_DT_S / dt.clamp(1.0 / 240.0, 0.05);
        let fwd_t = f32::from(forward) - f32::from(backward);
        let str_t = f32::from(right) - f32::from(left);
        let vert_t = f32::from(climb) - f32::from(descend);

        self.forward_axis = Self::move_toward(
            self.forward_axis,
            fwd_t,
            if fwd_t != 0.0 {
                Self::STAB_MOVE_RAMP_SPEED
            } else {
                Self::STAB_MOVE_DECAY_SPEED
            } * dt,
        );
        self.strafe_axis = Self::move_toward(
            self.strafe_axis,
            str_t,
            if str_t != 0.0 {
                Self::STAB_MOVE_RAMP_SPEED
            } else {
                Self::STAB_MOVE_DECAY_SPEED
            } * dt,
        );
        self.vertical_axis = Self::move_toward(
            self.vertical_axis,
            vert_t,
            if vert_t != 0.0 {
                Self::STAB_MOVE_RAMP_SPEED
            } else {
                Self::STAB_MOVE_DECAY_SPEED
            } * dt,
        );
        if !grounded_idle || self.vertical_axis > Self::AUTO_ARM_THROTTLE_THRESHOLD {
            self.motors_armed = true;
        }

        let raw_yaw = if dx_deg.is_finite() && dx_deg.abs() > 1e-6 {
            (dx_deg * Self::MOUSE_AXIS_SCALE * frame_scale).clamp(-4.0, 4.0)
        } else {
            0.0
        };
        let alpha = 1.0 - (-dt / Self::STAB_YAW_SMOOTH_TAU_S).exp();
        self.stab_yaw_axis_raw += alpha * (raw_yaw - self.stab_yaw_axis_raw);
        if self.stab_yaw_axis_raw.abs() < 0.005 && raw_yaw == 0.0 {
            self.stab_yaw_axis_raw = 0.0;
        }
        self.stab_yaw_axis = self.stab_yaw_axis_raw.clamp(-1.0, 1.0);
        self.tick_stab_yaw_sum += self.stab_yaw_axis * dt;
        self.tick_accum_dt_s += dt;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_mavic(
        &mut self,
        dt_s: f32,
        forward: bool,
        backward: bool,
        left: bool,
        right: bool,
        climb: bool,
        descend: bool,
        grounded_idle: bool,
        server_yaw_rad: f32,
        nadir_mode: bool,
        force_snap_yaw: bool,
    ) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        let dt = dt_s.min(0.1);
        let fwd_t = f32::from(forward) - f32::from(backward);
        let str_t = f32::from(right) - f32::from(left);
        let vert_t = f32::from(climb) - f32::from(descend);

        self.forward_axis = Self::move_toward(
            self.forward_axis,
            fwd_t,
            if fwd_t != 0.0 {
                Self::STAB_MOVE_RAMP_SPEED
            } else {
                Self::STAB_MOVE_DECAY_SPEED
            } * dt,
        );
        self.strafe_axis = Self::move_toward(
            self.strafe_axis,
            str_t,
            if str_t != 0.0 {
                Self::STAB_MOVE_RAMP_SPEED
            } else {
                Self::STAB_MOVE_DECAY_SPEED
            } * dt,
        );
        self.vertical_axis = Self::move_toward(
            self.vertical_axis,
            vert_t,
            if vert_t != 0.0 {
                Self::MAVIC_CLIMB_RAMP_SPEED
            } else {
                Self::MAVIC_CLIMB_DECAY_SPEED
            } * dt,
        );
        if !grounded_idle || self.vertical_axis > Self::AUTO_ARM_THROTTLE_THRESHOLD {
            self.motors_armed = true;
        }

        let srv_yaw = Self::wrap_angle_rad(server_yaw_rad);
        self.last_server_mavic_yaw_rad = srv_yaw;
        if !self.mavic_yaw_initialized || force_snap_yaw || grounded_idle {
            self.target_mavic_yaw_rad = srv_yaw;
            self.predicted_mavic_yaw_rad = srv_yaw;
            self.mavic_yaw_initialized = true;
        } else {
            let lead = Self::wrap_angle_rad(self.target_mavic_yaw_rad - srv_yaw)
                .clamp(-Self::MAVIC_MAX_YAW_LEAD_RAD, Self::MAVIC_MAX_YAW_LEAD_RAD);
            self.target_mavic_yaw_rad = Self::wrap_angle_rad(srv_yaw + lead);
            self.mavic_mouse_idle_s += dt;
            if self.mavic_mouse_idle_s >= Self::MAVIC_IDLE_RECONCILE_DELAY_S {
                let rec_tau = if lead.abs() > 20.0_f32.to_radians() {
                    0.12
                } else {
                    Self::MAVIC_IDLE_RECONCILE_TAU_S
                };
                let rec_alpha = 1.0 - (-dt / rec_tau).exp();
                self.target_mavic_yaw_rad =
                    Self::wrap_angle_rad(self.target_mavic_yaw_rad - lead * rec_alpha);
            }
            let cam_alpha = 1.0 - (-dt / Self::MAVIC_GIMBAL_SMOOTH_TAU_S).exp();
            let diff = Self::wrap_angle_rad(self.target_mavic_yaw_rad - self.predicted_mavic_yaw_rad);
            self.predicted_mavic_yaw_rad =
                Self::wrap_angle_rad(self.predicted_mavic_yaw_rad + diff * cam_alpha);
        }

        let desired_pitch = if nadir_mode {
            -90.0
        } else {
            self.target_mavic_pitch_deg
        };
        let p_alpha = 1.0 - (-dt / Self::MAVIC_GIMBAL_SMOOTH_TAU_S).exp();
        self.smooth_mavic_pitch_deg += (desired_pitch - self.smooth_mavic_pitch_deg) * p_alpha;

        if grounded_idle || force_snap_yaw {
            self.stab_yaw_axis = 0.0;
        } else {
            let yaw_err_deg = (-Self::wrap_angle_rad(self.target_mavic_yaw_rad - srv_yaw)).to_degrees();
            self.stab_yaw_axis = if yaw_err_deg.abs() < 1e-4 {
                0.0
            } else {
                (yaw_err_deg / Self::MAVIC_YAW_KP_INV_DEG).clamp(-1.0, 1.0)
            };
        }
        self.tick_accum_dt_s += dt;
    }

    pub fn consume_tick_avg_roll(&self) -> f32 {
        if self.tick_accum_dt_s > 1e-5 {
            (self.tick_roll_sum / self.tick_accum_dt_s).clamp(-1.0, 1.0)
        } else {
            self.roll_axis
        }
    }

    pub fn consume_tick_avg_pitch(&self) -> f32 {
        if self.tick_accum_dt_s > 1e-5 {
            (self.tick_pitch_sum / self.tick_accum_dt_s).clamp(-1.0, 1.0)
        } else {
            self.pitch_axis
        }
    }

    pub fn consume_tick_avg_stab_yaw(&self) -> f32 {
        if self.tick_accum_dt_s > 1e-5 {
            (self.tick_stab_yaw_sum / self.tick_accum_dt_s).clamp(-1.0, 1.0)
        } else {
            self.stab_yaw_axis
        }
    }

    pub fn reset_tick_accumulators(&mut self) {
        self.tick_roll_sum = 0.0;
        self.tick_pitch_sum = 0.0;
        self.tick_stab_yaw_sum = 0.0;
        self.tick_accum_dt_s = 0.0;
    }

    pub fn left_stick_x(&self) -> f32 {
        if self.acro_mode && !self.mavic_mode {
            self.yaw_axis
        } else {
            self.stab_yaw_axis
        }
    }

    pub fn left_stick_y(&self) -> f32 {
        if self.acro_mode && !self.mavic_mode {
            self.throttle01 * 2.0 - 1.0
        } else {
            self.vertical_axis
        }
    }

    pub fn right_stick_x(&self) -> f32 {
        if self.acro_mode && !self.mavic_mode {
            self.roll_axis
        } else {
            self.strafe_axis
        }
    }

    pub fn right_stick_y(&self) -> f32 {
        if self.acro_mode && !self.mavic_mode {
            self.pitch_axis
        } else {
            self.forward_axis
        }
    }
}

#[derive(Resource, Debug)]
pub struct UavControlState {
    pub(crate) lens: super::presentation::Lens,
    pub(crate) held_display: Option<super::presentation::Device>,
    pub(crate) held_model: Option<&'static str>,
    pub(crate) held_launcher: Option<&'static str>,
    pub(crate) held_catapult_drone: Option<&'static str>,
    /// Camera selection is committed at hand contact, cancellable on a slot change.
    pub(crate) camera_press: Option<(u32, f32)>,
    /// Active live camera feed UAV id (`None` when not viewing a UAV feed).
    pub live_feed_uav_id: Option<u32>,
    /// Brief static hold (`0.65 s`) after live UAV detonation/crash.
    pub impact_static_s: f32,
    /// Remaining RQ-20 Puma hand-launch throw animation timer (`0.70 s -> 0.0 s`).
    pub puma_launch_anim_s: f32,
    pub zoom_index: u8,
    pub target_zoom: f32,
    pub flir_active: bool,
    pub nadir_active: bool,
    pub ground_lock: bool,
    pub motors_armed: bool,
    pub acro_mode: bool,
    pub cam_tilt_deg: f32,
    pub gimbal_yaw_rad: f32,
    pub gimbal_pitch_rad: f32,
    pub stick_throttle: f32,
    pub stick_yaw: f32,
    pub stick_pitch: f32,
    pub stick_roll: f32,
    pub predictor: FpvFlightPredictor,
    pub input_seq: u32,
    pub input_accum_s: f32,
    /// UAV Mission Tablet (`P`) — Variant 3 left sidebar + live right map.
    pub tablet_open: bool,
    pub tablet_selection: Option<UavTabletSelection>,
    pub tablet_spec_idx: usize,
    pub tablet_terminal_mode: u8,
    pub tablet_cruise_alt_m: f32,
    pub tablet_orbit_radius_m: f32,
    pub tablet_center_x: f64,
    pub tablet_center_z: f64,
    pub tablet_ground_y: f64,
    pub tablet_cam_alt_m: f32,
    pub tablet_cam_yaw_deg: f32,
    pub tablet_target_pos: Option<[f64; 3]>,
    pub tablet_waypoints: Vec<UavWaypointEntry>,
    pub selected_wp: Option<usize>,
    pub place_target_next: bool,
    pub dragging: Option<UavDragTarget>,
    pub rmb_press_origin: Option<Vec2>,
    pub last_rmb_cursor: Option<Vec2>,
    pub last_mmb_cursor: Option<Vec2>,
    pub last_cursor_px: Option<Vec2>,
    pub saved_plans: HashMap<UavTabletSelection, SavedUavPlan>,
    pub view_center_throttle_s: f32,
    pub last_view_center: Option<(i32, i32, u8)>,
    pub carries_rq20_puma: bool,
    pub carries_uav_tablet: bool,
    pub active_launcher_id: Option<u32>,
    /// Nearest aimed deployed launcher in interact range (for 3D `WorldCallout`).
    pub aimed_launcher: Option<AimedLauncherCallout>,
    /// Nearest aimed landed/recoverable UAV in pickup range (for 3D `WorldCallout`).
    pub aimed_landed_uav: Option<AimedLandedUavCallout>,
    pub qa: QaUavPreview,
}

impl Default for UavControlState {
    fn default() -> Self {
        Self {
            lens: Default::default(),
            held_display: None,
            held_model: None,
            held_launcher: None,
            held_catapult_drone: None,
            camera_press: None,
            live_feed_uav_id: None,
            impact_static_s: 0.0,
            puma_launch_anim_s: 0.0,
            zoom_index: 0,
            target_zoom: 1.0,
            flir_active: false,
            nadir_active: false,
            ground_lock: false,
            motors_armed: true,
            acro_mode: false,
            cam_tilt_deg: 25.0,
            gimbal_yaw_rad: 0.0,
            gimbal_pitch_rad: -0.45,
            stick_throttle: 0.0,
            stick_yaw: 0.0,
            stick_pitch: 0.0,
            stick_roll: 0.0,
            predictor: FpvFlightPredictor::default(),
            input_seq: 0,
            input_accum_s: 0.0,
            tablet_open: false,
            tablet_selection: None,
            tablet_spec_idx: 0,
            tablet_terminal_mode: 0,
            tablet_cruise_alt_m: 70.0,
            tablet_orbit_radius_m: 90.0,
            tablet_center_x: 0.0,
            tablet_center_z: 0.0,
            tablet_ground_y: -60.0,
            tablet_cam_alt_m: UAV_TABLET_ALT_DEFAULT_M,
            tablet_cam_yaw_deg: 180.0,
            tablet_target_pos: None,
            tablet_waypoints: Vec::new(),
            selected_wp: None,
            place_target_next: false,
            dragging: None,
            rmb_press_origin: None,
            last_rmb_cursor: None,
            last_mmb_cursor: None,
            last_cursor_px: None,
            saved_plans: HashMap::new(),
            view_center_throttle_s: 0.0,
            last_view_center: None,
            carries_rq20_puma: false,
            carries_uav_tablet: false,
            active_launcher_id: None,
            aimed_launcher: None,
            aimed_landed_uav: None,
            qa: QaUavPreview::default(),
        }
    }
}

pub const TABLET_DRONE_SPECS: [&str; 3] = ["shahed_136", "lancet_3", "rq20_puma"];

impl UavControlState {
    #[must_use]
    pub fn is_live_feed(&self) -> bool {
        self.live_feed_uav_id.is_some() || self.impact_static_s > 0.0
    }

    /// Starts the `0.70 s` RQ-20 Puma hand-launch animation (RMB or tablet `HandPuma`).
    pub fn start_puma_launch(&mut self) {
        self.puma_launch_anim_s = super::presentation::PUMA_LAUNCH_DUR_S;
    }

    /// Advances the RQ-20 Puma hand-launch countdown by `dt` seconds.
    pub fn advance_puma_launch(&mut self, dt: f32) {
        if self.puma_launch_anim_s > 0.0 {
            self.puma_launch_anim_s = (self.puma_launch_anim_s - dt.clamp(0.0, 0.25)).max(0.0);
        }
    }

    #[must_use]
    pub fn is_puma_launching(&self) -> bool {
        self.puma_launch_anim_s.is_finite() && self.puma_launch_anim_s > 0.0
    }

    /// Normalized RQ-20 Puma hand-launch progress (`0.0` when idle, `(0.0..=1.0]` while active).
    #[must_use]
    pub fn puma_launch_progress_01(&self) -> f32 {
        if !self.is_puma_launching() {
            return 0.0;
        }
        (1.0 - self.puma_launch_anim_s / super::presentation::PUMA_LAUNCH_DUR_S)
            .clamp(0.0001, 1.0)
    }

    #[must_use]
    pub fn current_zoom(&self, kind: UavCameraKind) -> f32 {
        let max_z = kind.max_zoom();
        if max_z <= 1.0 {
            return 1.0;
        }
        if self.target_zoom.is_finite() && self.target_zoom > 1.0 {
            self.target_zoom.clamp(1.0, max_z)
        } else {
            let levels = kind.zoom_levels();
            levels[(self.zoom_index as usize).min(levels.len().saturating_sub(1))]
                .clamp(1.0, max_z)
        }
    }

    #[must_use]
    pub fn live_zoom(&self, uav_id: u32, kind: UavCameraKind) -> f32 {
        let max_z = kind.max_zoom();
        if max_z <= 1.0 {
            return 1.0;
        }
        if let Some(lens) = self.lens.current(uav_id)
            && lens.fov.is_finite()
            && lens.fov > 0.0
        {
            (kind.base_fov_deg() / lens.fov.max(1.0)).clamp(1.0, max_z)
        } else {
            self.current_zoom(kind)
        }
    }

    #[must_use]
    pub fn current_fov_deg(&self, kind: UavCameraKind) -> f32 {
        (kind.base_fov_deg() / self.current_zoom(kind).max(1.0)).clamp(1.0, 170.0)
    }

    #[must_use]
    pub fn tablet_spec_id(&self) -> &'static str {
        TABLET_DRONE_SPECS[self.tablet_spec_idx % TABLET_DRONE_SPECS.len()]
    }

    pub fn set_tablet_spec_by_id(&mut self, spec_id: &str) {
        self.tablet_spec_idx = if spec_id.contains("lancet") {
            1
        } else if spec_id.contains("puma") || spec_id.contains("rq20") {
            2
        } else {
            0
        };
    }

    pub fn save_current_plan(&mut self) {
        if let Some(sel) = self.tablet_selection {
            self.saved_plans.insert(
                sel,
                SavedUavPlan {
                    terminal_mode: self.tablet_terminal_mode,
                    cruise_alt_m: self.tablet_cruise_alt_m,
                    orbit_radius_m: self.tablet_orbit_radius_m,
                    waypoints: self.tablet_waypoints.clone(),
                    target_pos: self.tablet_target_pos,
                },
            );
        }
    }

    pub fn select_tablet_unit(
        &mut self,
        sel: UavTabletSelection,
        spec_id: &str,
        world_state: &Sector0ClientWorldState,
    ) {
        self.save_current_plan();
        self.tablet_selection = Some(sel);
        self.set_tablet_spec_by_id(spec_id);
        let profile = UavProfile::for_spec(spec_id);
        self.selected_wp = None;
        self.dragging = None;
        self.place_target_next = false;

        match sel {
            UavTabletSelection::ActiveUav(uid) => {
                if let Some(rec) = world_state.uavs.get(&uid) {
                    self.tablet_waypoints = rec.waypoints.clone();
                    self.tablet_target_pos = Some(rec.target_pos);
                    self.tablet_terminal_mode = rec.terminal_mode;
                    self.tablet_orbit_radius_m = rec
                        .orbit_radius_m
                        .clamp(profile.min_orbit_r_m, profile.max_orbit_r_m);
                    self.tablet_cruise_alt_m = rec
                        .waypoints
                        .first()
                        .map_or(profile.default_alt_m, |w| w.cruise_alt_m)
                        .clamp(profile.min_alt_m, profile.max_alt_m);
                    self.tablet_center_x = rec.pos[0];
                    self.tablet_center_z = rec.pos[2];
                }
            }
            UavTabletSelection::Launcher(lid) => {
                self.active_launcher_id = Some(lid);
                let plan = self
                    .saved_plans
                    .get(&sel)
                    .cloned()
                    .unwrap_or_else(|| SavedUavPlan::for_profile(profile));
                self.apply_plan(plan, profile);
                if let Some(l) = world_state.uav_launchers.get(&lid) {
                    self.tablet_ground_y = l.pos[1];
                }
            }
            UavTabletSelection::HandPuma => {
                let plan = self
                    .saved_plans
                    .get(&sel)
                    .cloned()
                    .unwrap_or_else(|| SavedUavPlan::for_profile(profile));
                self.apply_plan(plan, profile);
            }
        }
    }

    fn apply_plan(&mut self, mut plan: SavedUavPlan, profile: UavProfile) {
        plan.waypoints.truncate(profile.max_waypoints);
        for wp in &mut plan.waypoints {
            wp.cruise_alt_m = wp.cruise_alt_m.clamp(profile.min_alt_m, profile.max_alt_m);
        }
        self.tablet_waypoints = plan.waypoints;
        self.tablet_target_pos = plan.target_pos;
        self.tablet_cruise_alt_m = plan
            .cruise_alt_m
            .clamp(profile.min_alt_m, profile.max_alt_m);
        self.tablet_orbit_radius_m = plan
            .orbit_radius_m
            .clamp(profile.min_orbit_r_m, profile.max_orbit_r_m);
        self.tablet_terminal_mode = if profile.supports_direct_dive {
            plan.terminal_mode.min(1)
        } else {
            1
        };
    }

    pub fn reset_current_plan(&mut self, profile: UavProfile) {
        self.tablet_waypoints.clear();
        self.tablet_target_pos = None;
        self.selected_wp = None;
        self.place_target_next = false;
        self.dragging = None;
        self.tablet_cruise_alt_m = profile.default_alt_m;
        self.tablet_orbit_radius_m = profile.default_orbit_r_m;
        self.tablet_terminal_mode = if profile.supports_direct_dive { 0 } else { 1 };
    }

    pub fn detach_feed(&mut self) {
        self.camera_press = None;
        self.lens = Default::default();
        self.live_feed_uav_id = None;
        self.impact_static_s = 0.0;
        self.zoom_index = 0;
        self.target_zoom = 1.0;
        self.flir_active = false;
        self.nadir_active = false;
        self.ground_lock = false;
        self.predictor.reset();
    }
}

/// Builds the real ordered selector list: active friendly UAVs first, then carried RQ-20 Puma,
/// then armed launchers, then empty/reloading launchers so airborne UAVs & Puma are never pushed off-list.
#[must_use]
pub fn build_uav_selector_entries(
    world_state: &Sector0ClientWorldState,
    carries_rq20_puma: bool,
) -> Vec<UavSelectorEntry> {
    let mut out = Vec::new();

    let mut active_uavs: Vec<&ClientUavRecord> = world_state
        .uavs
        .values()
        .filter(|r| r.team_id == 1 && is_strategic_uav_spec(&r.spec_id))
        .collect();
    active_uavs.sort_by_key(|r| r.uav_id);
    for r in active_uavs {
        let prof = UavProfile::for_spec(&r.spec_id);
        out.push(UavSelectorEntry {
            selection: UavTabletSelection::ActiveUav(r.uav_id),
            spec_id: r.spec_id.clone(),
            label: format!("{} {} [ПОЛЁТ]", prof.display_name, r.uav_id),
            ready_or_active: true,
        });
    }

    if carries_rq20_puma {
        out.push(UavSelectorEntry {
            selection: UavTabletSelection::HandPuma,
            spec_id: "rq20_puma".to_owned(),
            label: "RQ-20 PUMA (РУЧНОЙ)".to_owned(),
            ready_or_active: true,
        });
    }

    let mut launchers: Vec<&UavLauncherStateMsg> = world_state.uav_launchers.values().collect();
    // Armed launchers first (state == 0), then newest/nearest IDs.
    launchers.sort_by_key(|l| (u8::from(l.state != 0), std::cmp::Reverse(l.launcher_id)));
    for l in launchers {
        let prof = UavProfile::for_spec(&l.spec_id);
        let st_tag = match l.state {
            0 => "ГОТОВА",
            1 => "ПУСК",
            2 => "ЗАРЯДКА",
            _ => "ПУСТА",
        };
        out.push(UavSelectorEntry {
            selection: UavTabletSelection::Launcher(l.launcher_id),
            spec_id: l.spec_id.clone(),
            label: format!("ПУ {} {} ({st_tag})", l.launcher_id, prof.display_name),
            ready_or_active: l.state == 0,
        });
    }

    if out.is_empty() {
        out.push(UavSelectorEntry {
            selection: UavTabletSelection::HandPuma,
            spec_id: "rq20_puma".to_owned(),
            label: "RQ-20 PUMA (РУЧНОЙ)".to_owned(),
            ready_or_active: false,
        });
    }
    out
}

/// Detects sharp route turns (`< 45°` interior angle) matching Java `UavMissionScreen.detectSharpTurns`.
#[must_use]
pub fn detect_sharp_turn_indices(
    origin: Option<[f64; 3]>,
    waypoints: &[UavWaypointEntry],
    target: Option<[f64; 3]>,
) -> Vec<(usize, f32)> {
    let mut pts: Vec<[f64; 2]> = Vec::new();
    let offset = if let Some(o) = origin {
        pts.push([o[0], o[2]]);
        1usize
    } else {
        0usize
    };
    for wp in waypoints {
        pts.push([wp.x, wp.z]);
    }
    if let Some(t) = target {
        pts.push([t[0], t[2]]);
    }
    let mut warnings = Vec::new();
    if pts.len() < 3 {
        return warnings;
    }
    for i in 1..(pts.len() - 1) {
        let v1x = pts[i - 1][0] - pts[i][0];
        let v1z = pts[i - 1][1] - pts[i][1];
        let v2x = pts[i + 1][0] - pts[i][0];
        let v2z = pts[i + 1][1] - pts[i][1];
        let l1 = v1x.hypot(v1z);
        let l2 = v2x.hypot(v2z);
        if l1 < 1.0 || l2 < 1.0 {
            continue;
        }
        let cos_a = ((v1x * v2x + v1z * v2z) / (l1 * l2)).clamp(-1.0, 1.0);
        let deg = (cos_a.acos() as f32).to_degrees();
        if deg < 45.0 && i >= offset && (i - offset) < waypoints.len() {
            warnings.push((i - offset, deg));
        }
    }
    warnings
}

/// Computes the overhead 3D camera for the P UAV Mission Tablet (`62°` pitch, rotatable yaw, `36..420m`).
#[must_use]
pub fn compute_uav_tablet_camera(
    center_x: f64,
    center_z: f64,
    ground_y: f64,
    cam_yaw_deg: f32,
    cam_alt_m: f32,
) -> (DVec3, bevy::math::Quat) {
    let alt = cam_alt_m.clamp(UAV_TABLET_ALT_MIN_M, UAV_TABLET_ALT_MAX_M);
    let pitch_deg = resolve_strategic_pitch_deg(alt);
    let pitch_rad = pitch_deg.to_radians();
    let back_dist = alt / pitch_rad.tan();
    let yaw_rad = cam_yaw_deg.to_radians();
    let fwd_x = -yaw_rad.sin();
    let fwd_z = yaw_rad.cos();
    let pos = DVec3::new(
        center_x - f64::from(fwd_x * back_dist),
        ground_y + f64::from(alt),
        center_z - f64::from(fwd_z * back_dist),
    );
    (pos, mc_orientation(cam_yaw_deg, pitch_deg, 0.0))
}

/// Returns human-readable Russian disabled reason for launching the selected pre-launch UAV, or `None` if ready.
#[must_use]
pub fn uav_launch_disabled_reason(
    selection: Option<UavTabletSelection>,
    launcher: Option<&UavLauncherStateMsg>,
    player_pos: [f64; 3],
    has_target_or_wp: bool,
    carries_puma: bool,
) -> Option<&'static str> {
    match selection {
        Some(UavTabletSelection::ActiveUav(_)) => None,
        Some(UavTabletSelection::HandPuma) => {
            if !carries_puma {
                Some("НЕТ RQ-20 PUMA В ИНВЕНТАРЕ")
            } else if !has_target_or_wp {
                Some("УКАЖИТЕ ТОЧКУ ОРБИТЫ НА КАРТЕ")
            } else {
                None
            }
        }
        Some(UavTabletSelection::Launcher(_)) => {
            let Some(l) = launcher else {
                return Some("ПУСКОВАЯ НЕ НАЙДЕНА");
            };
            let d = (l.pos[0] - player_pos[0]).hypot(l.pos[2] - player_pos[2]);
            if d > LAUNCHER_REMOTE_RANGE_M {
                return Some("ПУ ДАЛЕЕ 25 М — ПОДОЙДИТЕ БЛИЖЕ");
            }
            match l.state {
                0 => {
                    if !has_target_or_wp {
                        Some("УКАЖИТЕ ЦЕЛЬ ИЛИ МАРШРУТ")
                    } else {
                        None
                    }
                }
                1 => Some("ИДЁТ ПУСК..."),
                2 => Some("ИДЁТ ПЕРЕЗАРЯДКА ПУ..."),
                _ => Some("ПУСКОВАЯ ПУСТА — ЗАРЯДИТЕ БПЛА"),
            }
        }
        None => Some("НЕТ ДОСТУПНЫХ ПУ ИЛИ БПЛА"),
    }
}

/// Returns `true` when the selected launcher is Idle/Armed (`0`) or Empty (`3`) and within `5.0 m`.
#[must_use]
pub fn launcher_can_pack_up(launcher: Option<&UavLauncherStateMsg>, player_pos: [f64; 3]) -> bool {
    let Some(l) = launcher else {
        return false;
    };
    if l.state != 0 && l.state != 3 {
        return false;
    }
    let dx = l.pos[0] - player_pos[0];
    let dy = l.pos[1] - player_pos[1];
    let dz = l.pos[2] - player_pos[2];
    let dist_sq = dx * dx + dy * dy + dz * dz;
    dist_sq.is_finite() && dist_sq <= 25.0
}

/// Builds the Variant-3 left sidebar layout (single source of truth for click hit-test + `hud_draw.rs`).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn build_uav_tablet_layout(
    h: f32,
    entries: &[UavSelectorEntry],
    selection: Option<UavTabletSelection>,
    profile: UavProfile,
    waypoints: &[UavWaypointEntry],
    selected_wp: Option<usize>,
    target_pos: Option<[f64; 3]>,
    cruise_alt_m: f32,
    orbit_radius_m: f32,
    terminal_mode: u8,
    place_target_next: bool,
    launcher: Option<&UavLauncherStateMsg>,
    player_pos: [f64; 3],
    carries_puma: bool,
) -> (UiRect, Vec<UavTabletButton>) {
    let m = uav_tablet_metrics(h);
    let safe_h = if h.is_finite() { h.max(360.0) } else { 720.0 };
    let sx = m.margin;
    let sy = m.sidebar_y;
    let sw = m.sidebar_w;
    let sh = (safe_h - sy - m.margin).max(360.0);
    let sidebar = UiRect::new(sx, sy, sw, sh);
    let inner_x = sx + m.pad;
    let inner_w = sw - m.pad * 2.0;
    let mut y = sy + m.pad;
    let mut btns = Vec::new();

    let is_in_flight = matches!(selection, Some(UavTabletSelection::ActiveUav(_)));
    let show_selector = entries.len() > 1
        || matches!(
            selection,
            Some(UavTabletSelection::Launcher(_) | UavTabletSelection::ActiveUav(_))
        );
    let launcher_empty = !is_in_flight && launcher.is_some_and(|l| l.state == 3);
    let can_pack_up = !is_in_flight && launcher_can_pack_up(launcher, player_pos);
    let has_launcher_action_row = launcher_empty || can_pack_up;
    let (vis_sel, vis_wps) = uav_tablet_visible_counts(
        safe_h,
        entries.len(),
        show_selector,
        is_in_flight,
        profile,
        terminal_mode,
        waypoints.len(),
        target_pos.is_some(),
        has_launcher_action_row,
    );

    // 1. Selector list (keep selected unit visible, prioritized: active UAVs -> Puma -> armed launchers).
    if show_selector {
        y += m.sec_h;
        let sel_idx = selection
            .and_then(|s| entries.iter().position(|e| e.selection == s))
            .unwrap_or(0);
        let sel_start = if vis_sel == 0 {
            0
        } else {
            (sel_idx + 1)
                .saturating_sub(vis_sel)
                .min(entries.len().saturating_sub(vis_sel))
        };
        for entry in entries.iter().skip(sel_start).take(vis_sel) {
            let is_sel = selection == Some(entry.selection);
            btns.push(UavTabletButton {
                action: UavTabletAction::SelectUnit(entry.selection),
                rect: UiRect::new(inner_x, y, inner_w, m.row_h),
                label: entry.label.clone(),
                sub_label: String::new(),
                style: if is_sel {
                    UiBtnStyle::PrimaryGreen
                } else {
                    UiBtnStyle::Normal
                },
                enabled: true,
            });
            y += m.row_step;
        }
        y += m.gap;
    }

    // 2. Real Waypoint List (pre-launch route planning) or Active Flight Summary.
    if !is_in_flight {
        y += m.sec_h; // section label "МАРШРУТ"
        let start_idx = waypoints.len().saturating_sub(vis_wps);
        for (idx, wp) in waypoints.iter().enumerate().skip(start_idx) {
            let is_sel = selected_wp == Some(idx);
            btns.push(UavTabletButton {
                action: UavTabletAction::SelectWaypoint(idx),
                rect: UiRect::new(inner_x, y, inner_w - m.del_w - m.gap, m.row_h),
                label: format!("[{}] ТОЧКА {}", idx + 1, idx + 1),
                sub_label: format!("{:.0}М", wp.cruise_alt_m),
                style: if is_sel {
                    UiBtnStyle::PrimaryGreen
                } else {
                    UiBtnStyle::Normal
                },
                enabled: true,
            });
            btns.push(UavTabletButton {
                action: UavTabletAction::DeleteWaypoint(idx),
                rect: UiRect::new(inner_x + inner_w - m.del_w, y, m.del_w, m.row_h),
                label: "X".to_owned(),
                sub_label: String::new(),
                style: UiBtnStyle::Danger,
                enabled: true,
            });
            y += m.row_step;
        }
        if target_pos.is_some() {
            let tgt_lbl = if !profile.supports_direct_dive || terminal_mode == 1 {
                "[О] ЦЕНТР ОРБИТЫ"
            } else {
                "[Ц] ЦЕЛЬ УДАРА"
            };
            btns.push(UavTabletButton {
                action: UavTabletAction::SelectTargetPin,
                rect: UiRect::new(inner_x, y, inner_w - m.del_w - m.gap, m.row_h),
                label: tgt_lbl.to_owned(),
                sub_label: String::new(),
                style: UiBtnStyle::Selected,
                enabled: true,
            });
            btns.push(UavTabletButton {
                action: UavTabletAction::ClearTargetPin,
                rect: UiRect::new(inner_x + inner_w - m.del_w, y, m.del_w, m.row_h),
                label: "X".to_owned(),
                sub_label: String::new(),
                style: UiBtnStyle::Danger,
                enabled: true,
            });
            y += m.row_step;
        }

        // 3. Altitude stepper (edits selected WP alt or route cruise alt).
        y += m.sec_h; // "ВЫСОТА" label drawn above stepper
        let edited_alt = selected_wp
            .and_then(|i| waypoints.get(i))
            .map_or(cruise_alt_m, |w| w.cruise_alt_m);
        btns.push(UavTabletButton {
            action: UavTabletAction::AltMinus,
            rect: UiRect::new(inner_x, y, m.step_w, m.btn_h),
            label: "-".to_owned(),
            sub_label: String::new(),
            style: UiBtnStyle::Normal,
            enabled: edited_alt > profile.min_alt_m + 0.5,
        });
        btns.push(UavTabletButton {
            action: UavTabletAction::AltPlus,
            rect: UiRect::new(inner_x + inner_w - m.step_w, y, m.step_w, m.btn_h),
            label: "+".to_owned(),
            sub_label: String::new(),
            style: UiBtnStyle::Normal,
            enabled: edited_alt < profile.max_alt_m - 0.5,
        });
        y += m.btn_h + m.gap;

        // 4. Orbit radius stepper (RQ-20 Puma always, Lancet when Loiter mode).
        let show_orbit_stepper = !profile.supports_direct_dive
            || (terminal_mode == 1 && (profile.max_orbit_r_m - profile.min_orbit_r_m) > 1.0);
        if show_orbit_stepper {
            y += m.sec_h; // "РАДИУС ОРБИТЫ" label
            btns.push(UavTabletButton {
                action: UavTabletAction::OrbitMinus,
                rect: UiRect::new(inner_x, y, m.step_w, m.btn_h),
                label: "-".to_owned(),
                sub_label: String::new(),
                style: UiBtnStyle::Normal,
                enabled: orbit_radius_m > profile.min_orbit_r_m + 0.5,
            });
            btns.push(UavTabletButton {
                action: UavTabletAction::OrbitPlus,
                rect: UiRect::new(inner_x + inner_w - m.step_w, y, m.step_w, m.btn_h),
                label: "+".to_owned(),
                sub_label: String::new(),
                style: UiBtnStyle::Normal,
                enabled: orbit_radius_m < profile.max_orbit_r_m - 0.5,
            });
            y += m.btn_h + m.gap;
        }

        // 5. Add WP / Set Target mode buttons.
        let half_w = (inner_w - m.gap) * 0.5;
        let can_add_wp = waypoints.len() < profile.max_waypoints;
        btns.push(UavTabletButton {
            action: UavTabletAction::ArmAddWaypoint,
            rect: UiRect::new(inner_x, y, half_w, m.btn_h),
            label: "+ ТОЧКА".to_owned(),
            sub_label: String::new(),
            style: if !can_add_wp {
                UiBtnStyle::Disabled
            } else if !place_target_next {
                UiBtnStyle::Selected
            } else {
                UiBtnStyle::Normal
            },
            enabled: can_add_wp,
        });
        btns.push(UavTabletButton {
            action: UavTabletAction::ArmSetTarget,
            rect: UiRect::new(inner_x + half_w + m.gap, y, half_w, m.btn_h),
            label: if !profile.supports_direct_dive {
                "ОРБИТА".to_owned()
            } else {
                "ЦЕЛЬ [SHFT]".to_owned()
            },
            sub_label: String::new(),
            style: if place_target_next {
                UiBtnStyle::PrimaryGreen
            } else {
                UiBtnStyle::Normal
            },
            enabled: true,
        });
        y += m.btn_h + m.gap;

        // 6. Terminal mode toggle (Shahed / Lancet ONLY — Puma is always Loiter).
        if profile.supports_direct_dive {
            let term_lbl = if terminal_mode == 0 {
                format!("ПИКИРОВАНИЕ {:.0}° [TAB]", profile.dive_angle_deg)
            } else {
                format!("БАРРАЖИР. R{:.0}М [TAB]", orbit_radius_m)
            };
            btns.push(UavTabletButton {
                action: UavTabletAction::ToggleTerminalMode,
                rect: UiRect::new(inner_x, y, inner_w, m.btn_h),
                label: term_lbl,
                sub_label: String::new(),
                style: UiBtnStyle::Normal,
                enabled: true,
            });
        }
    }

    // Bottom pinned action buttons inside left sidebar (matches Variant 3 bottom stack!).
    let mut by = sidebar.y + sidebar.h - m.pad;
    if is_in_flight {
        // In-flight controls (strictly gated by profile!).
        if profile.supports_rth {
            by -= m.btn_h;
            btns.push(UavTabletButton {
                action: UavTabletAction::ReturnHome,
                rect: UiRect::new(inner_x, by, inner_w, m.btn_h),
                label: "ВОЗВРАТ / RTB".to_owned(),
                sub_label: String::new(),
                style: UiBtnStyle::Normal,
                enabled: true,
            });
            by -= m.gap;
        }
        by -= m.btn_h;
        let retarget_lbl = if !profile.supports_direct_dive {
            "ПЕРЕНЕСТИ ОРБИТУ"
        } else {
            "НОВАЯ ЦЕЛЬ"
        };
        btns.push(UavTabletButton {
            action: UavTabletAction::RetargetInFlight,
            rect: UiRect::new(inner_x, by, inner_w, m.btn_h),
            label: retarget_lbl.to_owned(),
            sub_label: String::new(),
            style: if target_pos.is_some() {
                UiBtnStyle::Selected
            } else {
                UiBtnStyle::Normal
            },
            enabled: target_pos.is_some(),
        });
        by -= m.gap;
        if profile.supports_direct_dive {
            by -= m.btn_h;
            btns.push(UavTabletButton {
                action: UavTabletAction::PrimaryLaunchOrDive,
                rect: UiRect::new(inner_x, by, inner_w, m.btn_h),
                label: "АТАКА СЕЙЧАС [ПРОБЕЛ]".to_owned(),
                sub_label: String::new(),
                style: UiBtnStyle::Danger,
                enabled: true,
            });
            by -= m.gap;
        }
        // Camera button ONLY where supported (RQ-20 Puma & Lancet-3, NEVER Shahed-136!).
        if profile.supports_camera {
            by -= m.primary_h;
            btns.push(UavTabletButton {
                action: UavTabletAction::TakeCamera,
                rect: UiRect::new(inner_x, by, inner_w, m.primary_h),
                label: "КАМЕРА [I]".to_owned(),
                sub_label: String::new(),
                style: UiBtnStyle::PrimaryGreen,
                enabled: true,
            });
        }
    } else {
        // Pre-launch bottom stack: Primary Launch + Reset (plus prominent Reload when empty!).
        let has_any = target_pos.is_some() || !waypoints.is_empty();
        let disabled_reason =
            uav_launch_disabled_reason(selection, launcher, player_pos, has_any, carries_puma);
        let can_launch = disabled_reason.is_none();

        by -= m.primary_h;
        let reset_w = (96.0 * m.scale).round();
        let launch_w = (inner_w - reset_w - m.gap).max(80.0);
        let launch_lbl = if matches!(selection, Some(UavTabletSelection::HandPuma)) {
            "ЗАПУСК [ПРОБЕЛ]"
        } else {
            "ПУСК [ПРОБЕЛ]"
        };
        btns.push(UavTabletButton {
            action: UavTabletAction::PrimaryLaunchOrDive,
            rect: UiRect::new(inner_x, by, launch_w, m.primary_h),
            label: launch_lbl.to_owned(),
            sub_label: String::new(),
            style: if can_launch {
                UiBtnStyle::PrimaryGreen
            } else {
                UiBtnStyle::Disabled
            },
            enabled: can_launch,
        });
        btns.push(UavTabletButton {
            action: UavTabletAction::ResetPlan,
            rect: UiRect::new(inner_x + launch_w + m.gap, by, reset_w, m.primary_h),
            label: "СБРОС".to_owned(),
            sub_label: String::new(),
            style: if has_any {
                UiBtnStyle::Normal
            } else {
                UiBtnStyle::Disabled
            },
            enabled: has_any,
        });

        if launcher_empty && can_pack_up {
            by -= m.gap + m.btn_h;
            let pack_w = (108.0 * m.scale).round();
            let reload_w = (inner_w - pack_w - m.gap).max(100.0);
            btns.push(UavTabletButton {
                action: UavTabletAction::ReloadLauncher,
                rect: UiRect::new(inner_x, by, reload_w, m.btn_h),
                label: "ЗАРЯДИТЬ БПЛА [R]".to_owned(),
                sub_label: String::new(),
                style: UiBtnStyle::PrimaryGreen,
                enabled: true,
            });
            btns.push(UavTabletButton {
                action: UavTabletAction::PackUpLauncher,
                rect: UiRect::new(inner_x + reload_w + m.gap, by, pack_w, m.btn_h),
                label: "[СВЕРНУТЬ]".to_owned(),
                sub_label: String::new(),
                style: UiBtnStyle::Normal,
                enabled: true,
            });
        } else if launcher_empty {
            by -= m.gap + m.btn_h;
            btns.push(UavTabletButton {
                action: UavTabletAction::ReloadLauncher,
                rect: UiRect::new(inner_x, by, inner_w, m.btn_h),
                label: "ЗАРЯДИТЬ БПЛА [R]".to_owned(),
                sub_label: String::new(),
                style: UiBtnStyle::PrimaryGreen,
                enabled: true,
            });
        } else if can_pack_up {
            by -= m.gap + m.btn_h;
            btns.push(UavTabletButton {
                action: UavTabletAction::PackUpLauncher,
                rect: UiRect::new(inner_x, by, inner_w, m.btn_h),
                label: "[СВЕРНУТЬ]".to_owned(),
                sub_label: String::new(),
                style: UiBtnStyle::Normal,
                enabled: true,
            });
        }
    }

    (sidebar, btns)
}

/// Computes `uav_signal_noise` (`0.0..=1.0`) from telemetry (fiber-optic stays clean `0.0`).
#[must_use]
pub fn compute_uav_signal_noise(tel: Option<&FpvLinkTelemetryMsg>, impact_static_s: f32) -> f32 {
    if impact_static_s > 0.0 {
        return 1.0;
    }
    let Some(t) = tel else {
        return 0.0;
    };
    if t.fiber_optic {
        return if t.link_q < 0.05 { 1.0 } else { 0.0 };
    }
    let link_loss = (1.0 - t.link_q.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    let jam = t.jammer_intensity.clamp(0.0, 1.0);
    (link_loss * 0.85 + jam * 0.75).clamp(0.0, 1.0)
}

#[must_use]
pub fn active_uav_record<'a>(
    world: &'a Sector0ClientWorldState,
    uav: &'a UavControlState,
) -> Option<&'a ClientUavRecord> {
    if let Some(ref preview) = uav.qa.active_uav {
        return Some(preview);
    }
    let id = uav.live_feed_uav_id?;
    world.uavs.get(&id)
}

#[must_use]
pub fn active_uav_telemetry<'a>(
    world: &'a Sector0ClientWorldState,
    uav: &'a UavControlState,
) -> Option<&'a FpvLinkTelemetryMsg> {
    // A feed change can precede its first telemetry packet. Keep previews
    // isolated even if a real entity happens to have the same numeric id.
    let rec = active_uav_record(world, uav)?;
    let sample = if uav.qa.active_uav.is_some() {
        uav.qa.telemetry.as_ref()
    } else {
        world.fpv_telemetry.as_ref()
    };
    sample.filter(|tel| tel.uav_id != 0 && tel.uav_id == rec.uav_id)
}

/// Sample QA UAV record + telemetry for automated Vulkan GPU verification.
#[must_use]
pub fn sample_qa_uav_preview(
    spec_id: &str,
    flir: bool,
    jammer: f32,
) -> (ClientUavRecord, FpvLinkTelemetryMsg) {
    let uav = ClientUavRecord {
        uav_id: 901,
        owner_launcher_id: 0,
        owner_entity_id: 1,
        team_id: 1,
        spec_id: spec_id.to_owned(),
        payload_id: if spec_id == "mavic_3t" {
            "vog_17_drop".to_owned()
        } else {
            "pg7vl_warhead".to_owned()
        },
        pos: [0.0, -32.0, 26.0],
        prev_pos: [0.0, -32.0, 26.0],
        vel: [1.8, -0.2, -6.5],
        yaw_rad: 0.0,
        pitch_rad: -0.18,
        roll_rad: 0.06,
        gimbal_yaw_rad: 0.0,
        gimbal_pitch_rad: -0.95,
        prop_rpm: 8400.0,
        surface_pose: [0.; 2],
        flight_phase: UavFlightPhase::ManualHoverRecon,
        flags: if flir { UAV_FLAG_FLIR_FEED } else { 0 },
        remaining_fuel_s: 412.0,
        active_waypoint_idx: 0,
        terminal_mode: 1,
        orbit_radius_m: 120.0,
        waypoints: vec![],
        target_pos: [0.0, -60.0, 8.0],
        track: Default::default(),
    };
    let tel = FpvLinkTelemetryMsg {
        uav_id: 901,
        signal_mode: if spec_id == "fpv_quad_10" { 1 } else { 2 },
        link_q: (1.0 - jammer * 0.55).clamp(0.15, 1.0),
        jammer_intensity: jammer.clamp(0.0, 1.0),
        fiber_optic: false,
        fiber_used_m: 0.0,
        fiber_max_m: 0.0,
        fiber_tension_01: 0.0,
        battery_ratio: 0.78,
        agl_altitude_m: 28.0,
        drop_fall_time_s: 2.38,
        optical_lock_vehicle_id: 1,
        optical_lock_world_pos: [0.0, -59.0, 8.0],
        remaining_drops: 2,
        loaded_payload_id: uav.payload_id.clone(),
    };
    (uav, tel)
}

fn is_uav_hard_landing(prev_phase: u8, phase: u8, prev_v: Vec3) -> bool {
    let grounded = UavFlightPhase::GroundedIdle as u8;
    prev_phase != grounded && phase == grounded && prev_v.is_finite() && prev_v.length() >= 1.2
}

#[allow(clippy::too_many_arguments)]
pub fn handle_uav_server_events(
    mut events: MessageReader<Sector0ServerEvent>,
    mut uav: ResMut<UavControlState>,
    mut last_vel: Local<std::collections::HashMap<u32, (glam::Vec3, u8)>>,
    mut cues: Option<MessageWriter<InterfaceCue>>,
    mut spatial: Option<MessageWriter<crate::audio::SpatialSound>>,
) {
    for ev in events.read() {
        match &ev.message {
            ServerMessage::FpvLinkTelemetry(tel) => {
                if tel.uav_id == 0 {
                    if uav.live_feed_uav_id.is_some() && uav.qa.active_uav.is_none() {
                        uav.detach_feed();
                    }
                } else if uav.qa.active_uav.is_none() {
                    let newly_connected = uav.live_feed_uav_id != Some(tel.uav_id);
                    uav.live_feed_uav_id = Some(tel.uav_id);
                    if newly_connected && let Some(ref mut c) = cues {
                        c.write(InterfaceCue {
                            clip: "ui/uav_launch_beep.ogg",
                            gain: 0.34,
                            rate: 1.0,
                        });
                    }
                }
            }
            ServerMessage::UavStateBatch(batch) => {
                for entry in &batch.entries {
                    let vel = glam::Vec3::from_array(entry.vel);
                    if !vel.is_finite() {
                        continue;
                    }
                    let phase = entry.flight_phase as u8;
                    if let Some((prev_v, prev_phase)) = last_vel.insert(entry.uav_id, (vel, phase)) {
                        let dv = (vel - prev_v).length();
                        let landed_hard = is_uav_hard_landing(prev_phase, phase, prev_v);
                        if dv >= 2.4 || landed_hard {
                            let impact = dv.max(prev_v.length());
                            let gain = ((impact - 1.0) / 8.0).clamp(0.28, 0.78);
                            let rate = (0.86 + (impact * 0.025)).clamp(0.84, 1.18);
                            if entry.pos.iter().all(|v| v.is_finite())
                                && let Some(ref mut sp) = spatial
                            {
                                sp.write(crate::audio::SpatialSound {
                                    npc_fall: None,
                                    clip: ("player/helmet_bump.ogg").into(),
                                    pos: glam::DVec3::from_array(entry.pos),
                                    gain,
                                    rate,
                                });
                            }
                            if uav.live_feed_uav_id == Some(entry.uav_id)
                                && let Some(ref mut c) = cues
                            {
                                c.write(InterfaceCue {
                                    clip: "player/helmet_bump.ogg",
                                    gain: (gain * 0.92).clamp(0.28, 0.74),
                                    rate,
                                });
                            }
                        }
                    }
                }
            }
            ServerMessage::UavDespawn(d) if uav.live_feed_uav_id == Some(d.uav_id) => {
                last_vel.remove(&d.uav_id);
                uav.detach_feed();
                if d.warhead_detonated || d.reason <= 2 {
                    uav.impact_static_s = 0.65;
                    if let Some(ref mut c) = cues {
                        if d.warhead_detonated {
                            c.write(InterfaceCue {
                                clip: "grenade/frag_blast.ogg",
                                gain: 0.76,
                                rate: 0.94,
                            });
                        } else {
                            c.write(InterfaceCue {
                                clip: "player/helmet_bump.ogg",
                                gain: 0.72,
                                rate: 0.88,
                            });
                            c.write(InterfaceCue {
                                clip: "ew/destroyed_sparks.ogg",
                                gain: 0.45,
                                rate: 1.0,
                            });
                        }
                    }
                }
            }
            ServerMessage::UavDespawn(d) => {
                last_vel.remove(&d.uav_id);
            }
            _ => {}
        }
    }
}

#[derive(SystemParam)]
pub struct UavOtherUiGuard<'w, 's> {
    joined: Query<'w, 's, &'static mcrs_minecraft_client_world::joined_game::JoinedGame>,
    vehicle_ctrl: Res<'w, VehicleControlState>,
    arty: Res<'w, ArtilleryMapState>,
    radio: Res<'w, RadioEwState>,
    gear_ui: Res<'w, GearUiState>,
    inf: Res<'w, InfantryControlState>,
    player_slots: Query<'w, 's, &'static Slots, With<Player>>,
    selected: Query<'w, 's, &'static mcrs_minecraft_engine_item::Selected, With<Player>>,
    game_mode: Query<'w, 's, &'static mcrs_minecraft_game_mode::PlayerGameMode, With<Player>>,
    custom_data: Query<'w, 's, &'static CustomData>,
}

fn close_uav_tablet(uav: &mut UavControlState, conn: Option<&mut ClientConnection>) {
    uav.save_current_plan();
    uav.tablet_open = false;
    uav.dragging = None;
    uav.rmb_press_origin = None;
    uav.last_rmb_cursor = None;
    uav.last_mmb_cursor = None;
    uav.last_view_center = None;
    if let Some(c) = conn {
        let _ = send_sector0_client_message(
            c,
            &ClientMessage::StrategicViewCenter(StrategicViewCenterMsg {
                active: false,
                chunk_x: 0,
                chunk_z: 0,
                radius: 0,
            }),
        );
    }
}

/// Opens the UAV Mission Map (`P`) directly focused on a deployed Shahed/Lancet launcher.
pub fn open_uav_tablet_for_launcher(
    uav: &mut UavControlState,
    launcher: &UavLauncherStateMsg,
    world_state: &Sector0ClientWorldState,
) {
    uav.tablet_open = true;
    uav.active_launcher_id = Some(launcher.launcher_id);
    uav.select_tablet_unit(
        UavTabletSelection::Launcher(launcher.launcher_id),
        &launcher.spec_id,
        world_state,
    );
    uav.tablet_center_x = launcher.pos[0];
    uav.tablet_center_z = launcher.pos[2];
    uav.tablet_ground_y = launcher.pos[1];
    uav.tablet_cam_alt_m = UAV_TABLET_ALT_DEFAULT_M;
    uav.tablet_cam_yaw_deg = 180.0;
    uav.dragging = None;
    uav.rmb_press_origin = None;
    uav.last_rmb_cursor = None;
    uav.last_mmb_cursor = None;
    uav.last_view_center = None;
}

fn send_uav_launch_from_plan(
    uav: &UavControlState,
    selection: UavTabletSelection,
    profile: UavProfile,
    ppos: [f64; 3],
    launcher: Option<&UavLauncherStateMsg>,
    conn: &mut ClientConnection,
) {
    let target = uav
        .tablet_target_pos
        .or_else(|| uav.tablet_waypoints.last().map(|w| [w.x, ppos[1], w.z]))
        .unwrap_or_else(|| {
            if let Some(l) = launcher {
                let dist = if profile.spec_id == "lancet_3" {
                    180.0
                } else {
                    240.0
                };
                [
                    l.pos[0] - f64::from(l.yaw_rad.sin()) * dist,
                    l.pos[1],
                    l.pos[2] - f64::from(l.yaw_rad.cos()) * dist,
                ]
            } else {
                [uav.tablet_center_x, ppos[1], uav.tablet_center_z]
            }
        });
    let launcher_id = match selection {
        UavTabletSelection::Launcher(lid) => lid,
        _ => 0,
    };
    let _ = send_sector0_client_message(
        conn,
        &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id,
            uav_spec_id: profile.spec_id.to_owned(),
            terminal_mode: if profile.supports_direct_dive {
                uav.tablet_terminal_mode.min(1)
            } else {
                1
            },
            default_cruise_alt_m: uav
                .tablet_cruise_alt_m
                .clamp(profile.min_alt_m, profile.max_alt_m),
            dive_angle_deg: profile.dive_angle_deg.clamp(20.0, 80.0),
            orbit_radius_m: uav
                .tablet_orbit_radius_m
                .clamp(profile.min_orbit_r_m, profile.max_orbit_r_m),
            waypoints: uav.tablet_waypoints.clone(),
            target_pos: target,
        }),
    );
}

#[allow(clippy::too_many_arguments)]
fn apply_uav_tablet_action(
    action: UavTabletAction,
    uav: &mut UavControlState,
    world_state: &Sector0ClientWorldState,
    entries: &[UavSelectorEntry],
    profile: UavProfile,
    ppos: [f64; 3],
    launcher: Option<&UavLauncherStateMsg>,
    conn: &mut ClientConnection,
    sound_requests: &mut MessageWriter<PlaySoundRequest>,
) {
    match action {
        UavTabletAction::SelectUnit(sel) => {
            if let Some(e) = entries.iter().find(|e| e.selection == sel) {
                uav.select_tablet_unit(sel, &e.spec_id, world_state);
            }
        }
        UavTabletAction::SelectWaypoint(idx) => {
            if idx < uav.tablet_waypoints.len() {
                uav.selected_wp = if uav.selected_wp == Some(idx) {
                    None
                } else {
                    Some(idx)
                };
            }
        }
        UavTabletAction::DeleteWaypoint(idx) => {
            if idx < uav.tablet_waypoints.len() {
                uav.tablet_waypoints.remove(idx);
                uav.selected_wp = None;
            }
        }
        UavTabletAction::SelectTargetPin => {
            uav.selected_wp = None;
            if let Some(t) = uav.tablet_target_pos {
                uav.tablet_center_x = t[0];
                uav.tablet_center_z = t[2];
            }
        }
        UavTabletAction::ClearTargetPin => {
            uav.tablet_target_pos = None;
        }
        UavTabletAction::AltMinus => {
            if let Some(i) = uav.selected_wp
                && let Some(wp) = uav.tablet_waypoints.get_mut(i)
            {
                wp.cruise_alt_m =
                    (wp.cruise_alt_m - 10.0).clamp(profile.min_alt_m, profile.max_alt_m);
            } else {
                uav.tablet_cruise_alt_m =
                    (uav.tablet_cruise_alt_m - 10.0).clamp(profile.min_alt_m, profile.max_alt_m);
            }
        }
        UavTabletAction::AltPlus => {
            if let Some(i) = uav.selected_wp
                && let Some(wp) = uav.tablet_waypoints.get_mut(i)
            {
                wp.cruise_alt_m =
                    (wp.cruise_alt_m + 10.0).clamp(profile.min_alt_m, profile.max_alt_m);
            } else {
                uav.tablet_cruise_alt_m =
                    (uav.tablet_cruise_alt_m + 10.0).clamp(profile.min_alt_m, profile.max_alt_m);
            }
        }
        UavTabletAction::OrbitMinus => {
            uav.tablet_orbit_radius_m = (uav.tablet_orbit_radius_m - 10.0)
                .clamp(profile.min_orbit_r_m, profile.max_orbit_r_m);
        }
        UavTabletAction::OrbitPlus => {
            uav.tablet_orbit_radius_m = (uav.tablet_orbit_radius_m + 10.0)
                .clamp(profile.min_orbit_r_m, profile.max_orbit_r_m);
        }
        UavTabletAction::ArmAddWaypoint => {
            uav.place_target_next = false;
        }
        UavTabletAction::ArmSetTarget => {
            uav.place_target_next = true;
        }
        UavTabletAction::ToggleTerminalMode => {
            if profile.supports_direct_dive {
                uav.tablet_terminal_mode ^= 1;
            }
        }
        UavTabletAction::TakeCamera => {
            if let Some(UavTabletSelection::ActiveUav(uid)) = uav.tablet_selection
                && let Some(rec) = world_state.uavs.get(&uid)
                && rec.team_id == 1
                && uav_spec_supports_camera(&rec.spec_id)
            {
                let _ = send_sector0_client_message(
                    conn,
                    &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
                        action: 0,
                        uav_id: uid,
                    }),
                );
                uav.live_feed_uav_id = Some(uid);
                uav.zoom_index = 0;
                uav.target_zoom = 1.0;
                uav.gimbal_yaw_rad = rec.gimbal_yaw_rad;
                uav.gimbal_pitch_rad = rec.gimbal_pitch_rad;
                close_uav_tablet(uav, Some(conn));
            }
        }
        UavTabletAction::PrimaryLaunchOrDive => match uav.tablet_selection {
            Some(UavTabletSelection::ActiveUav(uid)) => {
                if profile.supports_direct_dive {
                    let _ = send_sector0_client_message(
                        conn,
                        &ClientMessage::UavCommand(UavCommandMsg {
                            uav_id: uid,
                            action: 0, // DiveNow
                            new_target_pos: uav.tablet_target_pos,
                        }),
                    );
                }
            }
            Some(sel) => {
                let has_any = uav.tablet_target_pos.is_some() || !uav.tablet_waypoints.is_empty();
                let reason = uav_launch_disabled_reason(
                    Some(sel),
                    launcher,
                    ppos,
                    has_any,
                    uav.carries_rq20_puma,
                );
                if reason.is_none() {
                    send_uav_launch_from_plan(uav, sel, profile, ppos, launcher, conn);
                    if sel == UavTabletSelection::HandPuma {
                        uav.start_puma_launch();
                    }
                    sound_requests.write(PlaySoundRequest {
                        relative_path: "ui/uav_launch_beep.ogg".to_owned(),
                    });
                }
            }
            None => {}
        },
        UavTabletAction::RetargetInFlight => {
            if let Some(UavTabletSelection::ActiveUav(uid)) = uav.tablet_selection
                && let Some(tgt) = uav.tablet_target_pos
            {
                let _ = send_sector0_client_message(
                    conn,
                    &ClientMessage::UavCommand(UavCommandMsg {
                        uav_id: uid,
                        action: 1, // Retarget
                        new_target_pos: Some(tgt),
                    }),
                );
            }
        }
        UavTabletAction::ReturnHome => {
            if let Some(UavTabletSelection::ActiveUav(uid)) = uav.tablet_selection
                && profile.supports_rth
            {
                let _ = send_sector0_client_message(
                    conn,
                    &ClientMessage::UavCommand(UavCommandMsg {
                        uav_id: uid,
                        action: 3, // RTH
                        new_target_pos: None,
                    }),
                );
            }
        }
        UavTabletAction::ResetPlan => {
            uav.reset_current_plan(profile);
        }
        UavTabletAction::ReloadLauncher => {
            if let Some(l) = launcher
                && l.state == 3
            {
                let _ = send_sector0_client_message(
                    conn,
                    &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
                        launcher_id: l.launcher_id,
                        action: 2, // RELOAD_DRONE
                        target_yaw_rad: l.yaw_rad,
                    }),
                );
                sound_requests.write(PlaySoundRequest {
                    relative_path: "uav/drop_servo_click.ogg".to_owned(),
                });
            }
        }
        UavTabletAction::PackUpLauncher => {
            if let Some(l) = launcher
                && launcher_can_pack_up(Some(l), ppos)
            {
                let _ = send_sector0_client_message(
                    conn,
                    &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
                        launcher_id: l.launcher_id,
                        action: 3, // PackUp
                        target_yaw_rad: l.yaw_rad,
                    }),
                );
                sound_requests.write(PlaySoundRequest {
                    relative_path: "uav/drop_servo_click.ogg".to_owned(),
                });
                uav.active_launcher_id = None;
                close_uav_tablet(uav, Some(conn));
            }
        }
    }
    sound_requests.write(PlaySoundRequest {
        relative_path: "radio/button_press.ogg".to_owned(),
    });
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn poll_uav_controls(
    time: Res<Time>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    mouse_motion: Res<AccumulatedMouseMotion>,
    mut wheel: MessageReader<MouseWheel>,
    screens: Option<Res<ScreenStack>>,
    screen_state: Option<Res<Screen>>,
    window_q: Query<(&Window, &CursorOptions), With<PrimaryWindow>>,
    world_state: Res<Sector0ClientWorldState>,
    other_ui: UavOtherUiGuard,
    player_q: Query<&PhysicsTransform, With<Player>>,
    mut connections: Query<&mut ClientConnection>,
    mut uav: ResMut<UavControlState>,
    mut sound_requests: MessageWriter<PlaySoundRequest>,
    mut cues: MessageWriter<InterfaceCue>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.25);
    if uav.impact_static_s > 0.0 {
        uav.impact_static_s = (uav.impact_static_s - dt).max(0.0);
    }
    uav.advance_puma_launch(dt);
    set_launcher_crosshair_hint(LAUNCHER_HINT_NONE);
    uav.aimed_launcher = None;
    uav.aimed_landed_uav = None;

    // Track carried RQ-20 Puma, UAV tablet, warheads & held catapult drones from player inventory.
    let mut carries_puma = false;
    let mut carries_tablet = false;
    let mut carries_uav_battery = false;
    let mut carries_og7v = false;
    let mut carries_pg7vl = false;
    let active_slot = other_ui.selected.iter().next().map(|s| usize::from(s.0));
    uav.held_display = None;
    uav.held_model = None;
    uav.held_launcher = None;
    uav.held_catapult_drone = None;
    if let Some(slots) = other_ui.player_slots.iter().next() {
        for i in 0..36usize {
            if let Some(ent) = slots.get(i)
                && let Ok(cd) = other_ui.custom_data.get(ent)
                && let Some(item_id) = cd.0.get_string("sector0_item_id")
            {
                if Some(i) == active_slot {
                    uav.held_display = super::presentation::Device::for_id(item_id);
                    uav.held_model = match item_id {
                        "rq20_puma" => Some("rq20_puma"),
                        "mavic_3t" => Some("mavic_3t"),
                        "fpv_quad_10" => Some("fpv_quad_10"),
                        _ => None,
                    };
                    uav.held_launcher = match item_id {
                        "shahed_launcher_rail" => Some("shahed_launcher_rail"),
                        "lancet_3_catapult" => Some("lancet_3_catapult"),
                        _ => None,
                    };
                    uav.held_catapult_drone = match item_id {
                        "shahed_136" => Some("shahed_136"),
                        "lancet_3" => Some("lancet_3"),
                        _ => None,
                    };
                }
                if item_id == "rq20_puma" {
                    carries_puma = true;
                } else if item_id == "uav_tablet" {
                    carries_tablet = true;
                } else if item_id == "uav_battery" {
                    carries_uav_battery = true;
                } else if item_id == "og7v_warhead" {
                    carries_og7v = true;
                } else if item_id == "pg7vl_warhead" {
                    carries_pg7vl = true;
                }
            }
        }
    }
    uav.carries_rq20_puma = carries_puma;
    uav.carries_uav_tablet = carries_tablet;

    let wheel_y: f32 = wheel.read().map(|e| e.y).sum();
    let screen_open = screens.as_ref().is_some_and(|s| !s.is_empty())
        || screen_state.as_deref().is_some_and(|s| *s != Screen::None);
    if screen_open
        || other_ui.vehicle_ctrl.is_seated()
        || other_ui.arty.open
        || other_ui.radio.radio_panel_open
        || other_ui.radio.ew_panel_open
        || other_ui.gear_ui.is_open()
        || other_ui.inf.med_inspect_open
    {
        uav.camera_press = None;
        return;
    }

    let (cursor_grabbed, cursor_pos, viewport_px) = window_q
        .iter()
        .next()
        .map(|(w, c)| {
            (
                c.grab_mode != CursorGrabMode::None,
                w.physical_cursor_position(),
                w.physical_size().as_vec2().max(Vec2::ONE),
            )
        })
        .unwrap_or((false, None, Vec2::new(1280.0, 720.0)));
    uav.last_cursor_px = cursor_pos;

    let ppos = player_q
        .iter()
        .next()
        .map(|p| [p.translation.x, p.translation.y, p.translation.z])
        .unwrap_or([0.0, -60.0, 0.0]);

    if cursor_grabbed
        && !uav.is_live_feed()
        && !uav.tablet_open
        && let Some(ptf) = player_q.iter().next()
    {
        let eye = DVec3::new(
            ptf.translation.x,
            ptf.translation.y + 1.62,
            ptf.translation.z,
        );
        let look = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch()).normalize_or_zero();
        if !world_state.uav_launchers.is_empty() {
            if let Some(drone_id) = uav.held_catapult_drone
                && let Some((lid, _)) =
                    find_aimed_empty_catapult_launcher(&world_state, eye, look, drone_id)
                && let Some(l) = world_state.uav_launchers.get(&lid)
            {
                set_launcher_crosshair_hint(LAUNCHER_HINT_RMB_LOAD);
                uav.aimed_launcher = Some(AimedLauncherCallout {
                    id: l.launcher_id,
                    pos: l.pos,
                    state: l.state,
                    spec_id: l.spec_id.clone(),
                    holding_matching_drone: true,
                    needs_drone_item: l.reserve_drones == 0,
                });
            } else if let Some(l) = find_aimed_launcher(&world_state, eye, look) {
                set_launcher_crosshair_hint(if l.state == 3 {
                    LAUNCHER_HINT_E_EMPTY
                } else {
                    LAUNCHER_HINT_E_DECK
                });
                uav.aimed_launcher = Some(AimedLauncherCallout {
                    id: l.launcher_id,
                    pos: l.pos,
                    state: l.state,
                    spec_id: l.spec_id.clone(),
                    holding_matching_drone: false,
                    needs_drone_item: l.state == 3 && l.reserve_drones == 0,
                });
            }
        }
        if !world_state.uavs.is_empty()
            && let Some(r) = find_aimed_landed_uav(&world_state, ppos, eye, look)
        {
            uav.aimed_landed_uav = Some(AimedLandedUavCallout {
                uav_id: r.uav_id,
                pos: r.pos,
                spec_id: r.spec_id.clone(),
            });
        }
    }

    // Allow crouching players (Shift) to place UAV launchers reliably on first RMB click.
    let shift_held = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let use_prop = cursor_grabbed
        && !uav.is_live_feed()
        && !uav.tablet_open
        && buttons.just_pressed(MouseButton::Right)
        && (!shift_held || uav.held_launcher.is_some());
    if use_prop
        && let Some(mut conn) = connections.iter_mut().next()
        && let Some(p) = player_q.iter().next()
    {
        let look = mc_look_dir(p.rotation.yaw(), p.rotation.pitch()).normalize_or_zero();
        let eye_pos = [ppos[0], ppos[1] + 1.62, ppos[2]];
        if let Some(drone_id) = uav.held_catapult_drone
            && let Some((lid, lyaw)) = find_aimed_empty_catapult_launcher(
                &world_state,
                DVec3::from_array(eye_pos),
                look,
                drone_id,
            )
        {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
                    launcher_id: lid,
                    action: 2, // RELOAD_DRONE
                    target_yaw_rad: lyaw,
                }),
            );
            cues.write(InterfaceCue {
                clip: "uav/drop_servo_click.ogg",
                gain: 0.72,
                rate: 1.0,
            });
            return;
        }
        if let Some(id @ ("mavic_3t" | "fpv_quad_10")) = uav.held_model {
            let is_creative = other_ui
                .game_mode
                .iter()
                .next()
                .is_some_and(|m| m.0 == mcrs_minecraft_game_mode::GameMode::Creative);
            let snap = world_state
                .bench_snapshot
                .as_ref()
                .filter(|s| s.drone_id == id);
            let battery_installed = snap.map_or(is_creative || carries_uav_battery, |s| {
                s.battery_installed || is_creative || carries_uav_battery
            });
            let payload_id = resolve_quad_ground_payload_id(
                id,
                snap.map(|s| s.item_id.as_str()),
                carries_og7v,
                carries_pg7vl,
                is_creative,
            );
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
                    action: 6, // UAV_ACTION_PLACE_QUAD_GROUND
                    target_uav_id: 0,
                    eye_pos,
                    look_dir: look.to_array(),
                    drone_id: id.into(),
                    battery_installed,
                    payload_id,
                    fiber_spool: false,
                }),
            );
            cues.write(InterfaceCue {
                clip: "uav/drop_servo_click.ogg",
                gain: 0.24,
                rate: 0.96,
            });
            return;
        }
        if uav.held_model == Some("rq20_puma") {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
                    action: 2, // UAV_ACTION_HAND_LAUNCH_PUMA
                    target_uav_id: 0,
                    eye_pos,
                    look_dir: look.to_array(),
                    drone_id: "rq20_puma".into(),
                    battery_installed: true,
                    payload_id: String::new(),
                    fiber_spool: false,
                }),
            );
            uav.start_puma_launch();
            sound_requests.write(PlaySoundRequest {
                relative_path: "player/melee_punch_air_1.ogg".to_owned(),
            });
            return;
        }
        if let Some(launcher_id) = uav.held_launcher {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
                    action: 1, // UAV_ACTION_PLACE_LAUNCHER
                    target_uav_id: 0,
                    eye_pos,
                    look_dir: look.to_array(),
                    drone_id: launcher_id.into(),
                    battery_installed: false,
                    payload_id: String::new(),
                    fiber_spool: false,
                }),
            );
            cues.write(InterfaceCue {
                clip: "uav/drop_servo_click.ogg",
                gain: 0.24,
                rate: 0.96,
            });
            return;
        }
    }

    // On-foot interaction (`E`, `SHIFT+E`, quick `R` on empty launcher) with nearby UAV Launchers or grounded recoverable UAVs.
    if !uav.is_live_feed()
        && !uav.tablet_open
        && cursor_grabbed
        && let Some(ptf) = player_q.iter().next()
        && let Some(mut conn) = connections.iter_mut().next()
    {
        let eye = DVec3::new(
            ptf.translation.x,
            ptf.translation.y + 1.62,
            ptf.translation.z,
        );
        let look = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch()).normalize_or_zero();
        let holding_firearm =
            crate::infantry::control::active_weapon_state(&world_state, &other_ui.inf).is_some();

        // Quick `[R]` reloads an empty aimed launcher in-world when not holding a firearm.
        if !holding_firearm
            && keys.just_pressed(KeyCode::KeyR)
            && let Some(l) = find_aimed_launcher(&world_state, eye, look)
            && l.state == 3
        {
            keys.clear_just_pressed(KeyCode::KeyR);
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
                    launcher_id: l.launcher_id,
                    action: 2, // RELOAD_DRONE
                    target_yaw_rad: l.yaw_rad,
                }),
            );
            cues.write(InterfaceCue {
                clip: "uav/drop_servo_click.ogg",
                gain: 0.72,
                rate: 1.0,
            });
            return;
        }

        if keys.just_pressed(KeyCode::KeyE) {
            let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
            if let Some(l) = find_aimed_launcher(&world_state, eye, look) {
                keys.clear_just_pressed(KeyCode::KeyE);
                if shift {
                    if l.state == 0 || l.state == 3 {
                        let _ = send_sector0_client_message(
                            &mut conn,
                            &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
                                launcher_id: l.launcher_id,
                                action: 3, // PackUp
                                target_yaw_rad: l.yaw_rad,
                            }),
                        );
                        cues.write(InterfaceCue {
                            clip: "uav/drop_servo_click.ogg",
                            gain: 0.80,
                            rate: 1.0,
                        });
                    }
                } else {
                    let _ = send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
                            launcher_id: l.launcher_id,
                            action: 0, // OpenTablet
                            target_yaw_rad: l.yaw_rad,
                        }),
                    );
                    open_uav_tablet_for_launcher(&mut uav, l, &world_state);
                    cues.write(InterfaceCue {
                        clip: "ui/uav_launch_beep.ogg",
                        gain: 0.78,
                        rate: 1.0,
                    });
                }
                return;
            }

            if let Some(r) = find_aimed_landed_uav(&world_state, ppos, eye, look) {
                keys.clear_just_pressed(KeyCode::KeyE);
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
                        action: 4, // RecoverUav
                        target_uav_id: r.uav_id,
                        eye_pos: [eye.x, eye.y, eye.z],
                        look_dir: [look.x, look.y, look.z],
                        drone_id: r.spec_id.clone(),
                        battery_installed: false,
                        payload_id: String::new(),
                        fiber_spool: false,
                    }),
                );
                sound_requests.write(PlaySoundRequest {
                    relative_path: "ui/uav_launch_beep.ogg".to_owned(),
                });
                return;
            }
        }
    }

    // Toggle UAV Mission Tablet (`P`).
    if keys.just_pressed(KeyCode::KeyP) {
        if uav.tablet_open {
            let mut conn_opt = connections.iter_mut().next();
            close_uav_tablet(&mut uav, conn_opt.as_deref_mut());
            return;
        }
        uav.tablet_open = true;
        uav.tablet_center_x = ppos[0];
        uav.tablet_center_z = ppos[2] - 40.0;
        uav.tablet_ground_y = ppos[1];
        uav.tablet_cam_alt_m = UAV_TABLET_ALT_DEFAULT_M;
        uav.tablet_cam_yaw_deg = 180.0;
        if let Some(uid) = uav.live_feed_uav_id.take() {
            uav.zoom_index = 0;
            uav.target_zoom = 1.0;
            if let Some(mut conn) = connections.iter_mut().next() {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
                        action: 1,
                        uav_id: uid,
                    }),
                );
            }
        }
        let entries = build_uav_selector_entries(&world_state, uav.carries_rq20_puma);
        let keep_sel = uav
            .tablet_selection
            .filter(|s| entries.iter().any(|e| e.selection == *s));
        if let Some(sel) = keep_sel
            && let Some(e) = entries.iter().find(|e| e.selection == sel)
        {
            uav.select_tablet_unit(sel, &e.spec_id, &world_state);
        } else if let Some(first) = entries.first() {
            uav.select_tablet_unit(first.selection, &first.spec_id, &world_state);
        }
        sound_requests.write(PlaySoundRequest {
            relative_path: "ui/uav_launch_beep.ogg".to_owned(),
        });
        return;
    }

    // Mission Tablet interactions (`P` Variant-3 layout: left sidebar + live right map).
    if uav.tablet_open {
        if keys.just_pressed(KeyCode::Escape) {
            keys.clear_just_pressed(KeyCode::Escape);
            let mut conn_opt = connections.iter_mut().next();
            close_uav_tablet(&mut uav, conn_opt.as_deref_mut());
            return;
        }

        let entries = build_uav_selector_entries(&world_state, uav.carries_rq20_puma);
        if uav
            .tablet_selection
            .is_none_or(|s| !entries.iter().any(|e| e.selection == s))
            && let Some(first) = entries.first()
        {
            uav.select_tablet_unit(first.selection, &first.spec_id, &world_state);
        }
        let active_entry = uav
            .tablet_selection
            .and_then(|s| entries.iter().find(|e| e.selection == s));
        let spec_id = active_entry
            .map(|e| e.spec_id.as_str())
            .unwrap_or_else(|| uav.tablet_spec_id());
        let profile = UavProfile::for_spec(spec_id);
        let selected_launcher = match uav.tablet_selection {
            Some(UavTabletSelection::Launcher(lid)) => world_state.uav_launchers.get(&lid),
            _ => None,
        };
        let is_in_flight = matches!(uav.tablet_selection, Some(UavTabletSelection::ActiveUav(_)));

        let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
        let alt_key = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);

        // Pan camera along rotated axes (`WASD`).
        let pan = f64::from(uav.tablet_cam_alt_m) * 0.72 * f64::from(dt);
        let yaw_rad = uav.tablet_cam_yaw_deg.to_radians();
        let fwd_x = f64::from(-yaw_rad.sin());
        let fwd_z = f64::from(yaw_rad.cos());
        let right_x = -fwd_z;
        let right_z = fwd_x;
        if keys.pressed(KeyCode::KeyW) {
            uav.tablet_center_x += fwd_x * pan;
            uav.tablet_center_z += fwd_z * pan;
        }
        if keys.pressed(KeyCode::KeyS) {
            uav.tablet_center_x -= fwd_x * pan;
            uav.tablet_center_z -= fwd_z * pan;
        }
        if keys.pressed(KeyCode::KeyD) {
            uav.tablet_center_x += right_x * pan;
            uav.tablet_center_z += right_z * pan;
        }
        if keys.pressed(KeyCode::KeyA) {
            uav.tablet_center_x -= right_x * pan;
            uav.tablet_center_z -= right_z * pan;
        }

        // Wheel: Alt+Wheel -> per-WP altitude, Shift+Wheel -> orbit radius, plain Wheel -> zoom!
        if wheel_y.abs() > 0.01 {
            if alt_key && !is_in_flight {
                let idx = uav
                    .selected_wp
                    .or_else(|| uav.tablet_waypoints.len().checked_sub(1));
                if let Some(i) = idx
                    && let Some(wp) = uav.tablet_waypoints.get_mut(i)
                {
                    wp.cruise_alt_m = (wp.cruise_alt_m + wheel_y.signum() * 10.0)
                        .clamp(profile.min_alt_m, profile.max_alt_m);
                }
            } else if shift && !is_in_flight {
                uav.tablet_orbit_radius_m = (uav.tablet_orbit_radius_m + wheel_y.signum() * 10.0)
                    .clamp(profile.min_orbit_r_m, profile.max_orbit_r_m);
            } else {
                uav.tablet_cam_alt_m = (uav.tablet_cam_alt_m - wheel_y * 14.0)
                    .clamp(UAV_TABLET_ALT_MIN_M, UAV_TABLET_ALT_MAX_M);
            }
        }

        let (sidebar_rect, sidebar_btns) = build_uav_tablet_layout(
            viewport_px.y,
            &entries,
            uav.tablet_selection,
            profile,
            &uav.tablet_waypoints,
            uav.selected_wp,
            uav.tablet_target_pos,
            uav.tablet_cruise_alt_m,
            uav.tablet_orbit_radius_m,
            uav.tablet_terminal_mode,
            uav.place_target_next,
            selected_launcher,
            ppos,
            uav.carries_rq20_puma,
        );
        let tablet_m = uav_tablet_metrics(viewport_px.y);
        let top_bar_rect = UiRect::new(
            0.0,
            0.0,
            viewport_px.x,
            tablet_m.top_bar_y + tablet_m.top_bar_h + 2.0,
        );
        let over_ui =
            cursor_pos.is_some_and(|p| sidebar_rect.contains(p) || top_bar_rect.contains(p));

        // 1. Sidebar button clicks (never leak onto map!).
        if buttons.just_pressed(MouseButton::Left)
            && let Some(cpos) = cursor_pos
            && let Some(btn) = sidebar_btns.iter().find(|b| b.rect.contains(cpos))
        {
            if btn.enabled
                && let Some(mut conn) = connections.iter_mut().next()
            {
                apply_uav_tablet_action(
                    btn.action,
                    &mut uav,
                    &world_state,
                    &entries,
                    profile,
                    ppos,
                    selected_launcher,
                    &mut conn,
                    &mut sound_requests,
                );
            }
            return;
        }

        // 2. Map camera & interactive waypoint/target picking, dragging, and RMB delete!
        let (cam_pos, cam_rot) = compute_uav_tablet_camera(
            uav.tablet_center_x,
            uav.tablet_center_z,
            uav.tablet_ground_y,
            uav.tablet_cam_yaw_deg,
            uav.tablet_cam_alt_m,
        );
        let fov_rad = UAV_TABLET_FOV_DEG.to_radians();

        if let Some(cpos) = cursor_pos {
            // MMB drag -> pan.
            if buttons.pressed(MouseButton::Middle) {
                if let Some(prev) = uav.last_mmb_cursor {
                    let d = cpos - prev;
                    let wpp =
                        f64::from(uav.tablet_cam_alt_m) * 1.15 / f64::from(viewport_px.y.max(1.0));
                    uav.tablet_center_x -=
                        (right_x * f64::from(d.x) - fwd_x * f64::from(d.y)) * wpp;
                    uav.tablet_center_z -=
                        (right_z * f64::from(d.x) - fwd_z * f64::from(d.y)) * wpp;
                }
                uav.last_mmb_cursor = Some(cpos);
            } else {
                uav.last_mmb_cursor = None;
            }

            // RMB drag -> rotate camera yaw (Shift+RMB pans); RMB tap -> delete hovered WP/Target!
            if buttons.just_pressed(MouseButton::Right) {
                uav.rmb_press_origin = Some(cpos);
                uav.last_rmb_cursor = Some(cpos);
            } else if buttons.pressed(MouseButton::Right) {
                if let Some(prev) = uav.last_rmb_cursor
                    && uav
                        .rmb_press_origin
                        .is_some_and(|orig| cpos.distance(orig) > 4.0)
                {
                    let d = cpos - prev;
                    if shift {
                        let wpp = f64::from(uav.tablet_cam_alt_m) * 1.15
                            / f64::from(viewport_px.y.max(1.0));
                        uav.tablet_center_x -=
                            (right_x * f64::from(d.x) - fwd_x * f64::from(d.y)) * wpp;
                        uav.tablet_center_z -=
                            (right_z * f64::from(d.x) - fwd_z * f64::from(d.y)) * wpp;
                    } else {
                        uav.tablet_cam_yaw_deg =
                            (uav.tablet_cam_yaw_deg + d.x * 0.28).rem_euclid(360.0);
                    }
                }
                uav.last_rmb_cursor = Some(cpos);
            } else if buttons.just_released(MouseButton::Right) {
                if let Some(orig) = uav.rmb_press_origin.take()
                    && cpos.distance(orig) <= 5.0
                    && !over_ui
                    && !is_in_flight
                {
                    let mut deleted = false;
                    // Check target pin first, then waypoints (within 20 px).
                    if let Some(t) = uav.tablet_target_pos
                        && let Some(sp) =
                            world_to_screen_px(t, cam_pos, cam_rot, fov_rad, viewport_px)
                        && sp.distance(cpos) <= 20.0
                    {
                        uav.tablet_target_pos = None;
                        deleted = true;
                    }
                    if !deleted {
                        let mut hit_wp: Option<(usize, f32)> = None;
                        for (i, wp) in uav.tablet_waypoints.iter().enumerate() {
                            if let Some(sp) = world_to_screen_px(
                                [wp.x, uav.tablet_ground_y, wp.z],
                                cam_pos,
                                cam_rot,
                                fov_rad,
                                viewport_px,
                            ) {
                                let d = sp.distance(cpos);
                                if d <= 20.0 && hit_wp.is_none_or(|(_, bd)| d < bd) {
                                    hit_wp = Some((i, d));
                                }
                            }
                        }
                        if let Some((i, _)) = hit_wp {
                            uav.tablet_waypoints.remove(i);
                            if uav.selected_wp == Some(i) {
                                uav.selected_wp = None;
                            }
                        }
                    }
                }
                uav.last_rmb_cursor = None;
            }

            // LMB on map: hit-test existing WP/Target to select & drag, else place WP or Target!
            if !over_ui
                && let Some(mut world_pt) = cursor_to_ground_plane(
                    cpos,
                    viewport_px,
                    cam_pos,
                    cam_rot,
                    fov_rad,
                    uav.tablet_ground_y,
                )
            {
                if let Some(ty) =
                    sample_sat_tile_ground_y(&world_state.map_tiles, world_pt[0], world_pt[2])
                {
                    world_pt[1] = ty;
                }
                if buttons.just_pressed(MouseButton::Left) {
                    if is_in_flight {
                        // In-flight: LMB sets new target/orbit point directly.
                        uav.tablet_target_pos = Some(world_pt);
                        sound_requests.write(PlaySoundRequest {
                            relative_path: "ui/spot_hit.ogg".to_owned(),
                        });
                    } else {
                        let mut picked: Option<UavDragTarget> = None;
                        if let Some(t) = uav.tablet_target_pos
                            && let Some(sp) =
                                world_to_screen_px(t, cam_pos, cam_rot, fov_rad, viewport_px)
                            && sp.distance(cpos) <= 18.0
                        {
                            picked = Some(UavDragTarget::TargetPin);
                        }
                        if picked.is_none() {
                            let mut best: Option<(usize, f32)> = None;
                            for (i, wp) in uav.tablet_waypoints.iter().enumerate() {
                                if let Some(sp) = world_to_screen_px(
                                    [wp.x, uav.tablet_ground_y, wp.z],
                                    cam_pos,
                                    cam_rot,
                                    fov_rad,
                                    viewport_px,
                                ) {
                                    let d = sp.distance(cpos);
                                    if d <= 18.0 && best.is_none_or(|(_, bd)| d < bd) {
                                        best = Some((i, d));
                                    }
                                }
                            }
                            if let Some((i, _)) = best {
                                uav.selected_wp = Some(i);
                                picked = Some(UavDragTarget::Waypoint(i));
                            }
                        }
                        if let Some(drag) = picked {
                            uav.dragging = Some(drag);
                        } else {
                            // Empty ground click: Puma plain LMB sets orbit center (Shift+LMB adds WP);
                            // Strike plain LMB adds WP (Shift+LMB or Target mode sets Target).
                            let set_target = if !profile.supports_direct_dive {
                                !shift || uav.place_target_next
                            } else {
                                shift
                                    || uav.place_target_next
                                    || uav.tablet_waypoints.len() >= profile.max_waypoints
                            };
                            if set_target {
                                uav.tablet_target_pos = Some(world_pt);
                                uav.place_target_next = false;
                                sound_requests.write(PlaySoundRequest {
                                    relative_path: "ui/spot_hit.ogg".to_owned(),
                                });
                            } else if uav.tablet_waypoints.len() < profile.max_waypoints {
                                let alt = uav.tablet_cruise_alt_m;
                                uav.tablet_waypoints.push(UavWaypointEntry {
                                    x: world_pt[0],
                                    z: world_pt[2],
                                    cruise_alt_m: alt,
                                });
                                uav.selected_wp = Some(uav.tablet_waypoints.len() - 1);
                                sound_requests.write(PlaySoundRequest {
                                    relative_path: "radio/button_press.ogg".to_owned(),
                                });
                            }
                        }
                    }
                } else if buttons.pressed(MouseButton::Left)
                    && let Some(drag) = uav.dragging
                {
                    match drag {
                        UavDragTarget::TargetPin => {
                            uav.tablet_target_pos = Some(world_pt);
                        }
                        UavDragTarget::Waypoint(i) => {
                            if let Some(wp) = uav.tablet_waypoints.get_mut(i) {
                                wp.x = world_pt[0];
                                wp.z = world_pt[2];
                            }
                        }
                    }
                }
            }
        }
        if buttons.just_released(MouseButton::Left) {
            uav.dragging = None;
        }

        // Keyboard shortcuts inside P tablet (Java parity: Q/E alt, Tab dive/loiter, Space/Enter launch, I camera, Del/Bksp delete).
        if let Some(mut conn) = connections.iter_mut().next() {
            if keys.just_pressed(KeyCode::KeyQ)
                || keys.just_pressed(KeyCode::Minus)
                || keys.just_pressed(KeyCode::ArrowDown)
            {
                apply_uav_tablet_action(
                    UavTabletAction::AltMinus,
                    &mut uav,
                    &world_state,
                    &entries,
                    profile,
                    ppos,
                    selected_launcher,
                    &mut conn,
                    &mut sound_requests,
                );
            }
            if keys.just_pressed(KeyCode::KeyE)
                || keys.just_pressed(KeyCode::Equal)
                || keys.just_pressed(KeyCode::ArrowUp)
            {
                keys.clear_just_pressed(KeyCode::KeyE);
                apply_uav_tablet_action(
                    UavTabletAction::AltPlus,
                    &mut uav,
                    &world_state,
                    &entries,
                    profile,
                    ppos,
                    selected_launcher,
                    &mut conn,
                    &mut sound_requests,
                );
            }
            if keys.just_pressed(KeyCode::Tab) && profile.supports_direct_dive {
                apply_uav_tablet_action(
                    UavTabletAction::ToggleTerminalMode,
                    &mut uav,
                    &world_state,
                    &entries,
                    profile,
                    ppos,
                    selected_launcher,
                    &mut conn,
                    &mut sound_requests,
                );
            }
            if (keys.just_pressed(KeyCode::Delete) || keys.just_pressed(KeyCode::Backspace))
                && !is_in_flight
            {
                if let Some(i) = uav.selected_wp.take()
                    && i < uav.tablet_waypoints.len()
                {
                    uav.tablet_waypoints.remove(i);
                } else if uav.tablet_waypoints.pop().is_none() {
                    uav.tablet_target_pos = None;
                }
            }
            if keys.just_pressed(KeyCode::KeyI) && is_in_flight && profile.supports_camera {
                apply_uav_tablet_action(
                    UavTabletAction::TakeCamera,
                    &mut uav,
                    &world_state,
                    &entries,
                    profile,
                    ppos,
                    selected_launcher,
                    &mut conn,
                    &mut sound_requests,
                );
                return;
            }
            if keys.just_pressed(KeyCode::KeyR)
                && !is_in_flight
                && selected_launcher.is_some_and(|l| l.state == 3)
            {
                apply_uav_tablet_action(
                    UavTabletAction::ReloadLauncher,
                    &mut uav,
                    &world_state,
                    &entries,
                    profile,
                    ppos,
                    selected_launcher,
                    &mut conn,
                    &mut sound_requests,
                );
            }
            if keys.just_pressed(KeyCode::Space) || keys.just_pressed(KeyCode::Enter) {
                apply_uav_tablet_action(
                    UavTabletAction::PrimaryLaunchOrDive,
                    &mut uav,
                    &world_state,
                    &entries,
                    profile,
                    ppos,
                    selected_launcher,
                    &mut conn,
                    &mut sound_requests,
                );
            }

            // Stream chunks around strategic tablet view immediately on open and on pan/zoom.
            uav.view_center_throttle_s += dt;
            let cx = (uav.tablet_center_x / 16.0).floor() as i32;
            let cz = (uav.tablet_center_z / 16.0).floor() as i32;
            let pitch_deg = resolve_strategic_pitch_deg(uav.tablet_cam_alt_m);
            let aspect = viewport_px.x / viewport_px.y.max(1.0);
            let stream_radius =
                compute_required_stream_radius_chunks(uav.tablet_cam_alt_m, pitch_deg, aspect);
            if uav.last_view_center != Some((cx, cz, stream_radius))
                && (uav.last_view_center.is_none() || uav.view_center_throttle_s >= 0.35)
            {
                uav.view_center_throttle_s = 0.0;
                uav.last_view_center = Some((cx, cz, stream_radius));
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::StrategicViewCenter(StrategicViewCenterMsg {
                        active: true,
                        chunk_x: cx,
                        chunk_z: cz,
                        radius: stream_radius,
                    }),
                );
            }
        }
        return;
    }

    // Enter / exit / cycle live UAV camera feed (`I`, `,`, `.`) — STRICTLY friendly & camera-capable (NEVER Shahed!).
    if let Some(mut conn) = connections.iter_mut().next() {
        let remote = match uav.held_display {
            Some(super::presentation::Device::Remote) => Some("mavic_3t"),
            Some(
                super::presentation::Device::Controller | super::presentation::Device::Goggles,
            ) => Some("fpv_quad_10"),
            _ => None,
        };
        let owner = other_ui
            .joined
            .iter()
            .next()
            .and_then(|p| u32::try_from(p.player_id).ok());
        if let Some((id, t)) = uav.camera_press.take()
            && let Some(rec) = world_state.uavs.get(&id)
            && remote == Some(rec.spec_id.as_str())
            && Some(rec.owner_entity_id) == owner
            && !uav.is_live_feed()
            && !uav.tablet_open
            && cursor_grabbed
            && !keys.just_pressed(KeyCode::Escape)
        {
            let t = t + dt / 0.21;
            if t < 1. {
                uav.camera_press = Some((id, t));
            } else {
                uav.zoom_index = 0;
                uav.target_zoom = 1.0;
                uav.gimbal_yaw_rad = rec.gimbal_yaw_rad;
                uav.gimbal_pitch_rad = rec.gimbal_pitch_rad;
                // Telemetry confirms entry. A rejected request must not leave a phantom camera.
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
                        action: 0,
                        uav_id: id,
                    }),
                );
            }
            return;
        }
        let key_i_pressed = keys.just_pressed(KeyCode::KeyI);
        if key_i_pressed || (use_prop && remote.is_some()) {
            if uav.live_feed_uav_id.is_some() {
                let id = uav.live_feed_uav_id.unwrap_or(0);
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
                        action: 1,
                        uav_id: id,
                    }),
                );
                uav.detach_feed();
                uav.qa.active_uav = None;
                uav.qa.telemetry = None;
            } else if let Some((&first_id, rec)) = world_state
                .uavs
                .iter()
                .filter(|(_, r)| {
                    r.team_id == 1
                        && uav_spec_supports_camera(&r.spec_id)
                        && (key_i_pressed
                            || remote.is_none_or(|id| {
                                r.spec_id == id && Some(r.owner_entity_id) == owner
                            }))
                })
                .min_by_key(|(id, r)| (Some(r.owner_entity_id) != owner, std::cmp::Reverse(**id)))
            {
                if !key_i_pressed && remote.is_some() && use_prop {
                    uav.camera_press = Some((first_id, 0.));
                    return;
                }
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
                        action: 0,
                        uav_id: first_id,
                    }),
                );
                uav.live_feed_uav_id = Some(first_id);
                uav.zoom_index = 0;
                uav.target_zoom = 1.0;
                uav.gimbal_yaw_rad = rec.gimbal_yaw_rad;
                uav.gimbal_pitch_rad = rec.gimbal_pitch_rad;
            }
            return;
        }
        if keys.just_pressed(KeyCode::Comma) || keys.just_pressed(KeyCode::Period) {
            let act = if keys.just_pressed(KeyCode::Period) {
                2
            } else {
                3
            };
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
                    action: act,
                    uav_id: uav.live_feed_uav_id.unwrap_or(0),
                }),
            );
        }
    }

    let Some(active) = active_uav_record(&world_state, &uav).cloned() else {
        return;
    };
    if keys.just_pressed(KeyCode::Escape) {
        keys.clear_just_pressed(KeyCode::Escape);
        if let Some(mut conn) = connections.iter_mut().next() {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
                    action: 1,
                    uav_id: active.uav_id,
                }),
            );
        }
        uav.detach_feed();
        return;
    }
    if !cursor_grabbed {
        return;
    }

    let kind = UavCameraKind::from_spec_id(&active.spec_id);
    let grounded_idle = active.flight_phase == UavFlightPhase::GroundedIdle;
    let server_body_rot = glam::Quat::from_euler(
        glam::EulerRot::YXZ,
        active.yaw_rad,
        active.pitch_rad,
        active.roll_rad,
    );
    if uav.predictor.uav_id != Some(active.uav_id) {
        // Reset per-feed sensor/mode flags on every UAV switch so `,`/`.` cycling never leaks stale zoom/FLIR/nadir.
        uav.zoom_index = 0;
        uav.target_zoom = 1.0;
        uav.flir_active = false;
        uav.nadir_active = false;
        uav.ground_lock = false;
        match kind {
            UavCameraKind::FpvQuad => {
                let g_deg = active.gimbal_pitch_rad.to_degrees();
                uav.cam_tilt_deg = if (-15.0..=55.0).contains(&g_deg) && g_deg.abs() > 0.01 {
                    g_deg
                } else {
                    25.0
                };
                uav.acro_mode = true;
                let fiber = (active.flags & sector0_protocol::messages::UAV_FLAG_FIBER_OPTIC) != 0;
                uav.predictor
                    .reset_for_fpv_attach(active.uav_id, server_body_rot, grounded_idle, fiber);
                uav.motors_armed = uav.predictor.motors_armed;
            }
            UavCameraKind::MavicGimbal => {
                let g_deg = active.gimbal_pitch_rad.to_degrees();
                let init_pitch = if (-90.0..=0.0).contains(&g_deg) && g_deg.abs() > 0.01 {
                    g_deg
                } else {
                    -25.0
                };
                uav.acro_mode = false;
                uav.cam_tilt_deg = init_pitch;
                uav.nadir_active = init_pitch <= -88.0;
                uav.gimbal_yaw_rad = active.yaw_rad;
                uav.gimbal_pitch_rad = init_pitch.to_radians();
                uav.predictor.reset_for_mavic_attach(
                    active.uav_id,
                    active.yaw_rad,
                    init_pitch,
                    grounded_idle,
                );
                uav.motors_armed = uav.predictor.motors_armed;
            }
            UavCameraKind::PumaGimbal => {
                uav.acro_mode = false;
                uav.gimbal_yaw_rad = active.gimbal_yaw_rad;
                uav.gimbal_pitch_rad = active.gimbal_pitch_rad.clamp(-1.55, 0.175);
                uav.predictor.reset_for_other(active.uav_id);
            }
            UavCameraKind::LancetNose | UavCameraKind::ShahedNose => {
                uav.acro_mode = false;
                uav.gimbal_yaw_rad = active.yaw_rad;
                uav.gimbal_pitch_rad = active.pitch_rad;
                uav.predictor.reset_for_other(active.uav_id);
            }
        }
    }

    // Zoom (continuous wheel, motorized `=`/`-`, `Z` quick preset glide) / FPV cam tilt (held PgUp/PgDn).
    if kind == UavCameraKind::FpvQuad {
        if keys.pressed(KeyCode::PageUp) {
            uav.cam_tilt_deg = (uav.cam_tilt_deg + 50.0 * dt).clamp(-15.0, 55.0);
        }
        if keys.pressed(KeyCode::PageDown) {
            uav.cam_tilt_deg = (uav.cam_tilt_deg - 50.0 * dt).clamp(-15.0, 55.0);
        }
    } else {
        let max_z = kind.max_zoom();
        if max_z > 1.0 {
            let mut next_zoom = uav.current_zoom(kind);
            let mut changed = false;
            if keys.just_pressed(KeyCode::KeyZ) {
                next_zoom = kind.next_zoom_preset(next_zoom);
                changed = true;
            }
            if wheel_y.abs() > 1e-3 {
                next_zoom =
                    (next_zoom * 1.22_f32.powf(wheel_y.clamp(-3.0, 3.0))).clamp(1.0, max_z);
                changed = true;
            }
            let zoom_in = keys.pressed(KeyCode::Equal) || keys.pressed(KeyCode::NumpadAdd);
            let zoom_out = keys.pressed(KeyCode::Minus) || keys.pressed(KeyCode::NumpadSubtract);
            let dir = f32::from(zoom_in) - f32::from(zoom_out);
            if dir != 0.0 && dt > 0.0 {
                next_zoom = (next_zoom * (dir * 1.85 * dt).exp()).clamp(1.0, max_z);
                changed = true;
            }
            if changed {
                uav.target_zoom = next_zoom;
                uav.zoom_index = kind.nearest_zoom_index(next_zoom);
            }
        }
    }

    if keys.just_pressed(KeyCode::KeyK) && kind.supports_flir() {
        uav.flir_active = !uav.flir_active;
    }
    if keys.just_pressed(KeyCode::KeyN)
        && matches!(kind, UavCameraKind::FpvQuad | UavCameraKind::MavicGimbal)
    {
        uav.predictor.motors_armed = !uav.predictor.motors_armed;
        uav.motors_armed = uav.predictor.motors_armed;
    }
    let mut gimbal_action: u8 = 0;
    if keys.just_pressed(KeyCode::Tab) {
        if kind == UavCameraKind::FpvQuad {
            uav.acro_mode = !uav.acro_mode;
            let acro = uav.acro_mode;
            uav.predictor
                .set_acro_mode(acro, grounded_idle, server_body_rot);
        } else if kind == UavCameraKind::MavicGimbal {
            uav.nadir_active = !uav.nadir_active;
            uav.cam_tilt_deg = if uav.nadir_active { -90.0 } else { -25.0 };
            let tilt = uav.cam_tilt_deg;
            uav.gimbal_pitch_rad = tilt.to_radians();
            uav.predictor.snap_mavic_pitch_deg(tilt);
            gimbal_action = 2;
        }
    }

    // Java UavCameraState / FpvFlightPredictor parity: logical pixel motion -> screen degrees.
    let (dx_deg, dy_deg) = if mouse_motion.delta.is_finite() {
        (mouse_motion.delta.x * 0.15, mouse_motion.delta.y * 0.15)
    } else {
        (0.0, 0.0)
    };
    let forward_down = keys.pressed(KeyCode::KeyW);
    let backward_down = keys.pressed(KeyCode::KeyS);
    let left_down = keys.pressed(KeyCode::KeyA);
    let right_down = keys.pressed(KeyCode::KeyD);
    let climb_down = keys.pressed(KeyCode::Space);
    let descend_down = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);

    match kind {
        UavCameraKind::FpvQuad => {
            let angular_locked = matches!(
                active.flight_phase,
                UavFlightPhase::GroundedIdle
                    | UavFlightPhase::BurningSpiral
                    | UavFlightPhase::FailsafeRthOrHover
            );
            if uav.acro_mode {
                uav.predictor.step_acro(
                    dt,
                    dx_deg,
                    dy_deg,
                    forward_down,
                    backward_down,
                    left_down,
                    right_down,
                    grounded_idle,
                    angular_locked,
                    server_body_rot,
                );
            } else {
                uav.cam_tilt_deg = (uav.cam_tilt_deg - dy_deg * 0.25).clamp(-15.0, 55.0);
                uav.predictor.step_stabilized(
                    dt,
                    dx_deg,
                    forward_down,
                    backward_down,
                    left_down,
                    right_down,
                    climb_down,
                    descend_down,
                    grounded_idle,
                );
            }
            uav.motors_armed = uav.predictor.motors_armed;
            uav.stick_yaw = uav.predictor.left_stick_x();
            uav.stick_throttle = uav.predictor.left_stick_y();
            uav.stick_roll = uav.predictor.right_stick_x();
            uav.stick_pitch = uav.predictor.right_stick_y();
        }
        UavCameraKind::MavicGimbal => {
            let zoom = uav.live_zoom(active.uav_id, kind);
            let nadir = uav.nadir_active;
            uav.predictor
                .consume_mavic_mouse_delta(dx_deg, dy_deg, zoom, nadir);
            let force_snap = active.flight_phase == UavFlightPhase::FailsafeRthOrHover;
            uav.predictor.step_mavic(
                dt,
                forward_down,
                backward_down,
                left_down,
                right_down,
                climb_down,
                descend_down,
                grounded_idle,
                active.yaw_rad,
                nadir,
                force_snap,
            );
            uav.motors_armed = uav.predictor.motors_armed;
            uav.gimbal_yaw_rad = uav.predictor.predicted_mavic_yaw_rad;
            uav.gimbal_pitch_rad = uav.predictor.smooth_mavic_pitch_deg.to_radians();
            if !uav.nadir_active {
                uav.cam_tilt_deg = uav.predictor.target_mavic_pitch_deg;
            }
            uav.stick_yaw = uav.predictor.left_stick_x();
            uav.stick_throttle = uav.predictor.left_stick_y();
            uav.stick_roll = uav.predictor.right_stick_x();
            uav.stick_pitch = uav.predictor.right_stick_y();
        }
        UavCameraKind::LancetNose => {
            if dx_deg.abs() > 1e-4 || dy_deg.abs() > 1e-4 {
                uav.predictor.lancet_manual_engaged = true;
            }
            uav.predictor.lancet_yaw_axis =
                (uav.predictor.lancet_yaw_axis + dx_deg * 0.09).clamp(-1.0, 1.0);
            // Server step_manual_lancet_kinematics adds pitch_in: mouse UP (-dy) -> +pitch raises nose.
            uav.predictor.lancet_pitch_axis =
                (uav.predictor.lancet_pitch_axis - dy_deg * 0.09).clamp(-1.0, 1.0);
            let roll_key = f32::from(right_down) - f32::from(left_down);
            uav.stick_throttle = if forward_down {
                1.0
            } else if backward_down {
                0.4
            } else {
                0.7
            };
            uav.stick_roll = roll_key;
            uav.stick_yaw = (uav.predictor.lancet_yaw_axis + roll_key * 0.65).clamp(-1.0, 1.0);
            uav.stick_pitch = uav.predictor.lancet_pitch_axis;
        }
        UavCameraKind::PumaGimbal | UavCameraKind::ShahedNose => {
            if kind == UavCameraKind::PumaGimbal && uav.ground_lock {
                uav.gimbal_yaw_rad = active.gimbal_yaw_rad;
                uav.gimbal_pitch_rad = active.gimbal_pitch_rad.clamp(-1.55, 0.175);
                uav.cam_tilt_deg = uav.gimbal_pitch_rad.to_degrees();
            } else if !uav.ground_lock && (dx_deg.abs() > 1e-5 || dy_deg.abs() > 1e-5) {
                let sens_rad = (1.0 / uav.live_zoom(active.uav_id, kind).max(1.0)).to_radians();
                uav.gimbal_yaw_rad =
                    FpvFlightPredictor::wrap_angle_rad(uav.gimbal_yaw_rad - dx_deg * sens_rad);
                uav.gimbal_pitch_rad = (uav.gimbal_pitch_rad - dy_deg * sens_rad).clamp(-1.55, 0.175);
                uav.cam_tilt_deg = uav.gimbal_pitch_rad.to_degrees();
            }
            uav.stick_throttle = 0.0;
            uav.stick_pitch = 0.0;
            uav.stick_roll = 0.0;
            uav.stick_yaw = 0.0;
        }
    }

    let Some(mut conn) = connections.iter_mut().next() else {
        return;
    };

    if (keys.just_pressed(KeyCode::Backslash)
        || (buttons.just_pressed(MouseButton::Left) && kind == UavCameraKind::MavicGimbal))
        && kind == UavCameraKind::MavicGimbal
    {
        let _ = send_sector0_client_message(
            &mut conn,
            &ClientMessage::UavPayloadDrop(UavPayloadDropMsg {
                uav_id: active.uav_id,
                slot_index: 0,
            }),
        );
        sound_requests.write(PlaySoundRequest {
            relative_path: "uav/drop_servo_click.ogg".to_owned(),
        });
    }
    if kind == UavCameraKind::PumaGimbal && keys.just_pressed(KeyCode::Space) {
        uav.ground_lock = !uav.ground_lock;
        gimbal_action = 1;
    }
    if kind == UavCameraKind::PumaGimbal && keys.just_pressed(KeyCode::KeyV) {
        gimbal_action = 5;
    }
    if kind == UavCameraKind::LancetNose
        && (keys.just_pressed(KeyCode::Space) || buttons.just_pressed(MouseButton::Left))
    {
        gimbal_action = 3;
    }
    if kind == UavCameraKind::LancetNose && keys.just_pressed(KeyCode::KeyC) {
        gimbal_action = 4;
    }
    let mavic_rth_tap = kind == UavCameraKind::MavicGimbal && keys.just_pressed(KeyCode::KeyR);
    if keys.just_pressed(KeyCode::KeyX) || buttons.just_pressed(MouseButton::Middle) {
        let (eye, rot) = feed_pose(&active, &uav);
        let look = rot * bevy::math::Vec3::NEG_Z;
        let _ = send_sector0_client_message(
            &mut conn,
            &ClientMessage::SpotTargetRequest(SpotTargetRequestMsg {
                eye_pos: eye.to_array(),
                look_dir: [look.x, look.y, look.z],
                flags: 1,
            }),
        );
    }

    let manual_detonate = kind == UavCameraKind::FpvQuad
        && (buttons.just_pressed(MouseButton::Left) || keys.just_pressed(KeyCode::Backslash));

    uav.input_accum_s += dt;
    if uav.input_accum_s >= 0.05 || gimbal_action != 0 || manual_detonate || mavic_rth_tap {
        uav.input_accum_s = (uav.input_accum_s - 0.05).clamp(0.0, 0.049);
        let (send_fpv, flight_mode, send_thr, send_pitch, send_roll, send_yaw) = match kind {
            UavCameraKind::FpvQuad => {
                if uav.acro_mode {
                    let thr = uav.predictor.throttle01;
                    let yaw = uav.predictor.yaw_axis;
                    let roll = uav.predictor.consume_tick_avg_roll();
                    let pitch = uav.predictor.consume_tick_avg_pitch();
                    uav.predictor.reset_tick_accumulators();
                    (true, 1u8, thr, pitch, roll, yaw)
                } else {
                    let thr = uav.predictor.vertical_axis;
                    let pitch = uav.predictor.forward_axis;
                    let roll = uav.predictor.strafe_axis;
                    let yaw = uav.predictor.consume_tick_avg_stab_yaw();
                    uav.predictor.reset_tick_accumulators();
                    (true, 0u8, thr, pitch, roll, yaw)
                }
            }
            UavCameraKind::MavicGimbal => {
                let thr = uav.predictor.vertical_axis;
                let pitch = uav.predictor.forward_axis;
                let roll = uav.predictor.strafe_axis;
                let yaw = uav.predictor.stab_yaw_axis;
                uav.predictor.reset_tick_accumulators();
                (true, 2u8, thr, pitch, roll, yaw)
            }
            UavCameraKind::LancetNose => {
                let optical_locked = active.flight_phase == UavFlightPhase::OpticalTerminalLock
                    || (active.flags & sector0_protocol::messages::UAV_FLAG_OPTICAL_LOCK) != 0;
                let mouse_yaw = uav.predictor.lancet_yaw_axis;
                let mouse_pitch = uav.predictor.lancet_pitch_axis;
                uav.predictor.lancet_yaw_axis *= 0.25;
                uav.predictor.lancet_pitch_axis *= 0.25;
                if uav.predictor.lancet_yaw_axis.abs() < 0.01 {
                    uav.predictor.lancet_yaw_axis = 0.0;
                }
                if uav.predictor.lancet_pitch_axis.abs() < 0.01 {
                    uav.predictor.lancet_pitch_axis = 0.0;
                }
                if optical_locked {
                    uav.predictor.lancet_manual_engaged = false;
                    (false, 0u8, 0.7, 0.0, 0.0, 0.0)
                } else {
                    if active.flight_phase == UavFlightPhase::ManualFpvFlight {
                        uav.predictor.lancet_manual_engaged = true;
                    }
                    let any_key = forward_down
                        || backward_down
                        || left_down
                        || right_down
                        || climb_down
                        || descend_down;
                    let any_mouse = mouse_yaw.abs() > 0.01 || mouse_pitch.abs() > 0.01;
                    if uav.predictor.lancet_manual_engaged || any_key || any_mouse {
                        uav.predictor.lancet_manual_engaged = true;
                        let thr = if forward_down {
                            1.0
                        } else if backward_down {
                            0.4
                        } else {
                            0.7
                        };
                        let roll = f32::from(right_down) - f32::from(left_down);
                        let yaw = (mouse_yaw + roll * 0.65).clamp(-1.0, 1.0);
                        let pitch = mouse_pitch.clamp(-1.0, 1.0);
                        (true, 0u8, thr, pitch, roll, yaw)
                    } else {
                        (false, 0u8, 0.7, 0.0, 0.0, 0.0)
                    }
                }
            }
            _ => (false, 0u8, 0.0, 0.0, 0.0, 0.0),
        };
        if send_fpv {
            uav.input_seq = uav.input_seq.wrapping_add(1);
            let mut flags = 0u8;
            if matches!(kind, UavCameraKind::FpvQuad | UavCameraKind::MavicGimbal)
                && uav.motors_armed
            {
                flags |= FPV_INPUT_FLAG_MOTORS_ARMED;
            }
            if manual_detonate {
                flags |= FPV_INPUT_FLAG_DETONATE_MANUAL;
            }
            if kind == UavCameraKind::MavicGimbal && (mavic_rth_tap || keys.pressed(KeyCode::KeyR))
            {
                flags |= FPV_INPUT_FLAG_RTH_REQUEST;
            }
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::FpvControlInput(FpvControlInputMsg {
                    uav_id: active.uav_id,
                    seq: uav.input_seq,
                    flight_mode,
                    throttle: send_thr,
                    pitch: send_pitch,
                    roll: send_roll,
                    yaw: send_yaw,
                    cam_tilt_deg: uav.cam_tilt_deg,
                    flags,
                }),
            );
        }
        if kind != UavCameraKind::FpvQuad {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::UavGimbalControl(UavGimbalControlMsg {
                    uav_id: active.uav_id,
                    gimbal_yaw_rad: if kind == UavCameraKind::MavicGimbal {
                        uav.predictor.predicted_mavic_yaw_rad
                    } else {
                        uav.gimbal_yaw_rad
                    },
                    gimbal_pitch_rad: if kind == UavCameraKind::MavicGimbal && uav.nadir_active {
                        -std::f32::consts::FRAC_PI_2
                    } else if kind == UavCameraKind::MavicGimbal {
                        uav.predictor.smooth_mavic_pitch_deg.to_radians()
                    } else {
                        uav.gimbal_pitch_rad
                    },
                    zoom_index: uav.zoom_index,
                    sensor_mode: if uav.flir_active { 2 } else { 0 },
                    action: gimbal_action,
                }),
            );
        }
    }
}

fn can_pick_up(r: &ClientUavRecord, feet: DVec3) -> bool {
    let d = DVec3::from_array(r.pos) - feet;
    r.flight_phase == UavFlightPhase::GroundedIdle
        || (matches!(r.spec_id.as_str(), "mavic_3t" | "fpv_quad_10")
            && d.length() <= 5.
            && d.y.abs() <= 2.5
            && Vec3::from_array(r.vel).length() <= 3.5)
}

// The native client rebuilds MovementInput inside FixedUpdate. Hide only the
// walking keys for that tick, then give Update the original pilot controls.
#[derive(Resource, Default)]
pub(super) struct FootKeys(Vec<(KeyCode, bool)>);
pub(super) fn isolate_pilot_keys(
    uav: Res<UavControlState>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut hidden: ResMut<FootKeys>,
) {
    if !uav.is_live_feed() && !uav.tablet_open {
        return;
    }
    for k in [
        KeyCode::Space,
        KeyCode::KeyW,
        KeyCode::KeyS,
        KeyCode::KeyA,
        KeyCode::KeyD,
        KeyCode::ShiftLeft,
        KeyCode::ControlLeft,
        KeyCode::KeyE,
        KeyCode::KeyQ,
        KeyCode::KeyF,
        KeyCode::F5,
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ] {
        if keys.pressed(k) {
            hidden.0.push((k, keys.just_pressed(k)));
            keys.reset(k);
        }
    }
}
pub(super) fn restore_pilot_keys(
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut hidden: ResMut<FootKeys>,
) {
    for (k, was_new) in hidden.0.drain(..) {
        keys.press(k);
        if !was_new {
            keys.clear_just_pressed(k);
        }
    }
}

/// Suppresses foot movement/attack inputs while piloting a live UAV feed or using the UAV tablet.
pub fn suppress_foot_input_during_uav(
    uav: Res<UavControlState>,
    mut movement: Option<ResMut<MovementInput>>,
    mut attack: Option<ResMut<AttackInput>>,
) {
    if uav.is_live_feed() || uav.tablet_open {
        if let Some(m) = movement.as_mut() {
            m.set_if_neq(MovementInput::EMPTY);
        }
        if let Some(a) = attack.as_mut() {
            a.down = false;
            a.presses = 0;
        }
    }
}

pub(crate) fn advance_lens(
    time: Res<Time>,
    world_state: Res<Sector0ClientWorldState>,
    mut uav: ResMut<UavControlState>,
) {
    if let Some(record) = active_uav_record(&world_state, &uav) {
        let id = record.uav_id;
        let target = uav.current_fov_deg(UavCameraKind::from_spec_id(&record.spec_id));
        let tilt = uav.cam_tilt_deg;
        uav.lens.advance(id, target, tilt, time.delta_secs());
    } else {
        uav.lens = Default::default();
    }
}

/// Syncs UAV RF/EW signal noise, FLIR mode, and vanilla HUD visibility into Slice 1 renderer.
pub fn sync_uav_render_fx(
    gear_ui: Res<GearUiState>,
    world_state: Res<Sector0ClientWorldState>,
    vehicle_ctrl: Res<VehicleControlState>,
    uav: Res<UavControlState>,
    mut render_cfg: ResMut<Sector0RenderConfig>,
    mut hud_vis: Option<ResMut<HudVisibility>>,
    mut owned_uav_fx: Local<bool>,
) {
    if uav.is_live_feed() || uav.tablet_open || gear_ui.bench.is_some() {
        if uav.is_live_feed() {
            let tel = active_uav_telemetry(&world_state, &uav);
            render_cfg.uav_signal_noise = compute_uav_signal_noise(tel, uav.impact_static_s);
            let active = active_uav_record(&world_state, &uav);
            let flir_on =
                uav.flir_active || active.is_some_and(|r| (r.flags & UAV_FLAG_FLIR_FEED) != 0);
            render_cfg.optics = if flir_on {
                OpticsMode::FlirWhiteHot
            } else {
                OpticsMode::None
            };
        } else {
            render_cfg.uav_signal_noise = 0.0;
            render_cfg.optics = OpticsMode::None;
        }
        if let Some(vis) = hud_vis.as_mut() {
            vis.set_if_neq(HudVisibility::Hidden);
        }
        *owned_uav_fx = true;
    } else if *owned_uav_fx {
        render_cfg.uav_signal_noise = 0.0;
        if !(vehicle_ctrl.is_seated() && vehicle_ctrl.first_person_optics) {
            render_cfg.optics = OpticsMode::None;
        }
        if !vehicle_ctrl.is_seated()
            && let Some(vis) = hud_vis.as_mut()
        {
            vis.set_if_neq(HudVisibility::Shown);
        }
        *owned_uav_fx = false;
    }
}

#[must_use]
pub fn active_uav_camera_forward(rec: &ClientUavRecord, uav: &UavControlState) -> Vec3 {
    let kind = UavCameraKind::from_spec_id(&rec.spec_id);
    match kind {
        UavCameraKind::FpvQuad => uav_server_forward(
            rec.yaw_rad,
            (rec.pitch_rad + uav.cam_tilt_deg.to_radians()).clamp(-1.55, 1.55),
        ),
        UavCameraKind::MavicGimbal => {
            let gyaw = if uav.qa.active_uav.is_none()
                && uav.predictor.uav_id == Some(rec.uav_id)
                && uav.predictor.mavic_yaw_initialized
            {
                uav.predictor.predicted_mavic_yaw_rad
            } else {
                rec.yaw_rad
            };
            let gpitch = if uav.nadir_active {
                -std::f32::consts::FRAC_PI_2 + 0.02
            } else if uav.qa.active_uav.is_some() {
                rec.gimbal_pitch_rad
            } else if uav.predictor.uav_id == Some(rec.uav_id) && uav.predictor.mavic_yaw_initialized
            {
                uav.predictor.smooth_mavic_pitch_deg.to_radians()
            } else {
                uav.gimbal_pitch_rad
            };
            uav_server_forward(gyaw, gpitch)
        }
        UavCameraKind::PumaGimbal => {
            let gyaw = if uav.qa.active_uav.is_some() {
                rec.gimbal_yaw_rad
            } else {
                uav.gimbal_yaw_rad
            };
            let gpitch = if uav.nadir_active {
                -std::f32::consts::FRAC_PI_2 + 0.02
            } else if uav.qa.active_uav.is_some() {
                rec.gimbal_pitch_rad
            } else {
                uav.gimbal_pitch_rad
            };
            uav_server_forward(gyaw, gpitch)
        }
        UavCameraKind::LancetNose | UavCameraKind::ShahedNose => {
            uav_server_forward(rec.yaw_rad, rec.pitch_rad)
        }
    }
}

/// Presentation only. Keep the local gimbal responsive between server snapshots.
pub(crate) fn feed_pose(rec: &ClientUavRecord, uav: &UavControlState) -> (DVec3, bevy::math::Quat) {
    let pose = rec.render_pose();
    let kind = UavCameraKind::from_spec_id(&rec.spec_id);
    // Pivot coordinates from the camera bones in assets/uav, as in UavCameraState.
    let eye = match kind {
        UavCameraKind::FpvQuad => Vec3::new(0.0, 1.85, -3.1),
        UavCameraKind::MavicGimbal => Vec3::new(0.0, 1.25, -3.1),
        UavCameraKind::PumaGimbal => Vec3::new(0.0, -2.35, -5.0),
        UavCameraKind::LancetNose => Vec3::new(0.0, 0.0, -12.6),
        UavCameraKind::ShahedNose => Vec3::ZERO,
    } / 16.0;
    let (yaw, _, _) = pose.body.to_euler(glam::EulerRot::YXZ);
    let mavic_pred_active = kind == UavCameraKind::MavicGimbal
        && uav.qa.active_uav.is_none()
        && uav.predictor.uav_id == Some(rec.uav_id)
        && uav.predictor.mavic_yaw_initialized;
    let fpv_pred_active = kind == UavCameraKind::FpvQuad
        && uav.qa.active_uav.is_none()
        && uav.acro_mode
        && uav.predictor.uav_id == Some(rec.uav_id)
        && uav.predictor.orientation_initialized;
    let effective_body = if fpv_pred_active {
        uav.predictor.body_orientation
    } else {
        pose.body
    };
    let effective_mavic_yaw = if mavic_pred_active {
        uav.predictor.predicted_mavic_yaw_rad
    } else {
        yaw
    };
    let mount = if kind == UavCameraKind::MavicGimbal {
        glam::Quat::from_rotation_y(effective_mavic_yaw)
    } else {
        effective_body
    };
    let rotation = match kind {
        UavCameraKind::FpvQuad => {
            let tilt = uav
                .lens
                .current(rec.uav_id)
                .map_or(uav.cam_tilt_deg, |l| l.tilt);
            effective_body * glam::Quat::from_rotation_x(tilt.to_radians())
        }
        UavCameraKind::MavicGimbal | UavCameraKind::PumaGimbal => {
            let tracked = uav.qa.active_uav.is_some()
                || (kind == UavCameraKind::PumaGimbal && uav.ground_lock);
            let y = if kind == UavCameraKind::MavicGimbal {
                effective_mavic_yaw
            } else if tracked {
                pose.gimbal_yaw
            } else {
                uav.gimbal_yaw_rad
            };
            let p = if uav.nadir_active {
                -std::f32::consts::FRAC_PI_2 + 0.02
            } else if tracked {
                pose.gimbal_pitch
            } else if mavic_pred_active {
                uav.predictor.smooth_mavic_pitch_deg.to_radians()
            } else {
                uav.gimbal_pitch_rad
            };
            glam::Quat::from_euler(glam::EulerRot::YXZ, y, p, 0.0)
        }
        _ => pose.body,
    };
    (
        pose.pos + (mount * eye).as_dvec3(),
        bevy::math::Quat::from_array(rotation.to_array()),
    )
}

/// Overrides `PlayerCamera` + `CameraOrigin` when viewing a live UAV feed or open UAV tablet.
#[allow(clippy::too_many_arguments)]
pub fn override_uav_camera(
    world_state: Res<Sector0ClientWorldState>,
    uav: Res<UavControlState>,
    mut origin_res: Option<ResMut<CameraOrigin>>,
    mut cam_q: Query<(&mut Transform, &mut GlobalTransform, &mut Projection), With<PlayerCamera>>,
) {
    let Some((mut tf, mut gtf, mut proj)) = cam_q.iter_mut().next() else {
        return;
    };
    let Some(rec) = active_uav_record(&world_state, &uav) else {
        if uav.tablet_open {
            let (cam_pos, cam_rot) = compute_uav_tablet_camera(
                uav.tablet_center_x,
                uav.tablet_center_z,
                uav.tablet_ground_y,
                uav.tablet_cam_yaw_deg,
                uav.tablet_cam_alt_m,
            );
            let origin = CameraOrigin::of(bevy::math::DVec3::new(cam_pos.x, cam_pos.y, cam_pos.z));
            if let Some(ref mut o) = origin_res {
                o.set_if_neq(origin);
            }
            tf.translation =
                bevy::math::Vec3::new(origin.offset.x, origin.offset.y, origin.offset.z);
            tf.rotation = cam_rot;
            if let Projection::Perspective(ref mut perspective) = *proj {
                perspective.fov = UAV_TABLET_FOV_DEG.to_radians();
            }
            *gtf = GlobalTransform::from(*tf);
        }
        return;
    };
    let kind = UavCameraKind::from_spec_id(&rec.spec_id);
    let (cam_pos, rot) = feed_pose(rec, &uav);

    let origin = CameraOrigin::of(bevy::math::DVec3::new(cam_pos.x, cam_pos.y, cam_pos.z));
    if let Some(ref mut o) = origin_res {
        o.set_if_neq(origin);
    }
    tf.translation = bevy::math::Vec3::new(origin.offset.x, origin.offset.y, origin.offset.z);
    tf.rotation = rot;
    if let Projection::Perspective(ref mut perspective) = *proj {
        perspective.fov = uav
            .lens
            .current(rec.uav_id)
            .map_or_else(|| uav.current_fov_deg(kind), |l| l.fov)
            .to_radians();
    }
    *gtf = GlobalTransform::from(*tf);
}

pub fn register_uav_camera(app: &mut App) {
    app.add_systems(
        PostUpdate,
        override_uav_camera
            .after(override_vehicle_camera)
            .after(apply_infantry_camera_effects)
            .before(CameraUpdateSystems),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_return_only_accepts_a_stationary_nearby_prop() {
        let (mut rec, _) = sample_qa_uav_preview("fpv_quad_10", false, 0.);
        rec.payload_id.clear();
        rec.vel = [0.; 3];
        rec.pos = [0., 0.8, -2.];
        assert!(can_pick_up(&rec, DVec3::ZERO));
        rec.vel = [0., 5., 0.];
        assert!(!can_pick_up(&rec, DVec3::ZERO));
        rec.vel = [0.; 3];
        rec.pos[1] = 5.;
        assert!(!can_pick_up(&rec, DVec3::ZERO));
    }

    #[test]
    fn mavic_gimbal_keeps_the_horizon_and_eye_stable_under_body_roll() {
        let (mut rec, _) = sample_qa_uav_preview("mavic_3t", false, 0.0);
        let control = UavControlState::default();
        let (pos, rot) = feed_pose(&rec, &control);
        rec.roll_rad += 0.8;
        rec.pitch_rad += 0.5;
        let (tilted_pos, tilted_rot) = feed_pose(&rec, &control);
        assert!(pos.distance(tilted_pos) < 1e-6);
        assert!(rot.dot(tilted_rot).abs() > 0.99999);
        assert!((pos.y - rec.pos[1] - 1.25 / 16.0).abs() < 1e-6);
    }

    #[test]
    fn camera_uses_only_the_current_feed_and_never_blends_preview_data() {
        let mut world = Sector0ClientWorldState::default();
        let mut view = UavControlState::default();
        let (rec, tel) = sample_qa_uav_preview("mavic_3t", false, 0.);
        let id = rec.uav_id;
        world.uavs.insert(id, rec.clone());
        world.fpv_telemetry = Some(tel.clone());
        assert!(active_uav_telemetry(&world, &view).is_none());
        view.live_feed_uav_id = Some(id);
        assert_eq!(active_uav_telemetry(&world, &view), Some(&tel));
        let mut other = rec.clone();
        other.uav_id += 1;
        view.live_feed_uav_id = Some(other.uav_id);
        world.uavs.insert(other.uav_id, other);
        assert!(active_uav_telemetry(&world, &view).is_none());
        view.qa.active_uav = Some(rec);
        assert!(active_uav_telemetry(&world, &view).is_none());
        view.qa.telemetry = Some(tel.clone());
        assert_eq!(active_uav_telemetry(&world, &view), Some(&tel));
        view.qa.active_uav = None;
        assert!(active_uav_telemetry(&world, &view).is_none());
        view.live_feed_uav_id = Some(id);
        world.uavs.remove(&id);
        assert!(active_uav_telemetry(&world, &view).is_none());
    }

    #[test]
    fn uav_signal_noise_is_zero_for_fiber_optic_and_one_on_impact_static() {
        let (_, mut tel) = sample_qa_uav_preview("fpv_quad_10", false, 0.8);
        assert!(compute_uav_signal_noise(Some(&tel), 0.0) > 0.6);
        tel.fiber_optic = true;
        assert_eq!(compute_uav_signal_noise(Some(&tel), 0.0), 0.0);
        assert_eq!(compute_uav_signal_noise(Some(&tel), 0.5), 1.0);
    }

    #[test]
    fn uav_camera_zoom_levels_clamp_fov_cleanly() {
        let mut st = UavControlState::default();
        assert!((st.current_fov_deg(UavCameraKind::FpvQuad) - 110.0).abs() < 0.01);
        assert_eq!(st.current_fov_deg(UavCameraKind::PumaGimbal), 62.0);
        st.zoom_index = 3;
        assert!((st.current_zoom(UavCameraKind::MavicGimbal) - 28.0).abs() < 0.01);
        assert_eq!(st.current_fov_deg(UavCameraKind::MavicGimbal), 62.0 / 28.0);

        // Continuous target_zoom overrides discrete index and clamps to kind.max_zoom().
        st.target_zoom = 6.5;
        assert!((st.current_zoom(UavCameraKind::MavicGimbal) - 6.5).abs() < 1e-4);
        assert!((st.current_zoom(UavCameraKind::LancetNose) - 4.0).abs() < 1e-4);
        assert_eq!(st.current_zoom(UavCameraKind::FpvQuad), 1.0);

        // Quick preset cycling (`Z`) jumps to next preset strictly above target_zoom * 1.05 or wraps.
        assert_eq!(UavCameraKind::MavicGimbal.next_zoom_preset(1.0), 4.0);
        assert_eq!(UavCameraKind::MavicGimbal.next_zoom_preset(3.9), 12.0);
        assert_eq!(UavCameraKind::MavicGimbal.next_zoom_preset(28.0), 1.0);
        assert_eq!(UavCameraKind::PumaGimbal.next_zoom_preset(8.0), 16.0);
        assert_eq!(UavCameraKind::PumaGimbal.next_zoom_preset(16.0), 1.0);
        assert_eq!(UavCameraKind::LancetNose.next_zoom_preset(2.0), 4.0);
        assert_eq!(UavCameraKind::LancetNose.next_zoom_preset(4.0), 1.0);

        // Live zoom reads smoothed lens FOV instead of snapping immediately to target_zoom.
        st.lens.advance(42, 62.0, 0.0, 0.016);
        st.lens.advance(42, 62.0 / 12.0, 0.0, 0.016);
        let live = st.live_zoom(42, UavCameraKind::MavicGimbal);
        assert!(live > 1.05 && live < 12.0, "expected smoothed live zoom, got {live}");

        st.detach_feed();
        assert_eq!(st.target_zoom, 1.0);
        assert_eq!(st.zoom_index, 0);
    }

    #[test]
    fn uav_profiles_gate_camera_rth_and_waypoints_per_spec() {
        let shahed = UavProfile::for_spec("shahed_136");
        let lancet = UavProfile::for_spec("lancet_3");
        let puma = UavProfile::for_spec("rq20_puma");
        assert!(!shahed.supports_camera && !uav_spec_supports_camera("shahed_136"));
        assert!(lancet.supports_camera && lancet.max_waypoints == 4);
        assert!(puma.supports_camera && !puma.supports_direct_dive && puma.supports_rth);

        // In-flight Shahed must NOT expose TakeCamera button; in-flight Puma & Lancet MUST.
        let (_, sh_btns) = build_uav_tablet_layout(
            720.0,
            &[],
            Some(UavTabletSelection::ActiveUav(1)),
            shahed,
            &[],
            None,
            None,
            70.0,
            120.0,
            0,
            false,
            None,
            [0.0; 3],
            false,
        );
        assert!(
            !sh_btns
                .iter()
                .any(|b| b.action == UavTabletAction::TakeCamera)
        );

        let (_, pu_btns) = build_uav_tablet_layout(
            720.0,
            &[],
            Some(UavTabletSelection::ActiveUav(2)),
            puma,
            &[],
            None,
            None,
            75.0,
            90.0,
            1,
            false,
            None,
            [0.0; 3],
            true,
        );
        assert!(
            pu_btns
                .iter()
                .any(|b| b.action == UavTabletAction::TakeCamera)
        );
        assert!(
            pu_btns
                .iter()
                .any(|b| b.action == UavTabletAction::ReturnHome)
        );

        // Every profile must encode a valid UavLaunchOrderMsg (e.g. RQ-20 Puma dive_angle_deg clamp).
        for spec in ["shahed_136", "lancet_3", "rq20_puma"] {
            let p = UavProfile::for_spec(spec);
            let msg = ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
                launcher_id: 0,
                uav_spec_id: p.spec_id.to_owned(),
                terminal_mode: if p.supports_direct_dive { 0 } else { 1 },
                default_cruise_alt_m: p.default_alt_m.clamp(p.min_alt_m, p.max_alt_m),
                dive_angle_deg: p.dive_angle_deg.clamp(20.0, 80.0),
                orbit_radius_m: p.default_orbit_r_m.clamp(p.min_orbit_r_m, p.max_orbit_r_m),
                waypoints: Vec::new(),
                target_pos: [100.0, -60.0, 100.0],
            });
            assert!(
                sector0_protocol::codec::encode_client(&msg).is_ok(),
                "UavLaunchOrderMsg for {spec} must satisfy protocol validation"
            );
        }
    }

    #[test]
    fn sharp_turn_detector_flags_hairpin_waypoints() {
        let wps = vec![
            UavWaypointEntry {
                x: 0.0,
                z: -50.0,
                cruise_alt_m: 70.0,
            },
            UavWaypointEntry {
                x: 5.0,
                z: 0.0,
                cruise_alt_m: 70.0,
            },
        ];
        let warns = detect_sharp_turn_indices(Some([0.0, -60.0, 0.0]), &wps, None);
        assert_eq!(warns.len(), 1);
        assert_eq!(warns[0].0, 0);
    }

    #[test]
    fn fpv_acro_and_mavic_predictor_match_java_controls() {
        let mut pred = FpvFlightPredictor::default();
        pred.reset_for_fpv_attach(10, glam::Quat::IDENTITY, true, false);
        assert!(pred.acro_mode);
        assert!(!pred.motors_armed);
        assert_eq!(pred.throttle01, 0.0);

        // Hold W (throttle up) from ground: sticky throttle ramps up & auto-arms motors.
        for _ in 0..20 {
            pred.step_acro(
                0.02,
                0.0,
                0.0,
                true,
                false,
                false,
                false,
                true,
                true,
                glam::Quat::IDENTITY,
            );
        }
        assert!(pred.throttle01 > 0.14);
        assert!(pred.motors_armed);

        // Airborne: release W (throttle stays sticky), hold D (yaw right), move mouse right & down.
        let thr_before = pred.throttle01;
        pred.step_acro(
            1.0 / 60.0,
            6.0,
            4.0,
            false,
            false,
            false,
            true,
            false,
            false,
            glam::Quat::IDENTITY,
        );
        assert!((pred.throttle01 - thr_before).abs() < 1e-5);
        assert!(pred.yaw_axis > 0.0);
        assert!(pred.roll_axis > 0.0);
        assert!(pred.pitch_axis > 0.0);

        // Mavic 3T: mouse X turns predicted yaw and emits non-zero yaw rate command!
        pred.reset_for_mavic_attach(20, 0.0, -25.0, false);
        assert!(!pred.acro_mode && pred.mavic_mode);
        pred.consume_mavic_mouse_delta(20.0, 10.0, 1.0, false);
        for _ in 0..10 {
            pred.step_mavic(
                0.016, false, false, false, false, false, false, false, 0.0, false, false,
            );
        }
        assert!(
            pred.stab_yaw_axis > 0.25,
            "Mavic mouse X must command right yaw, got {}",
            pred.stab_yaw_axis
        );
        assert!(pred.predicted_mavic_yaw_rad < -0.05);
        assert!(pred.smooth_mavic_pitch_deg < -27.0);
    }

    #[test]
    fn uav_tablet_metrics_scale_responsively_and_empty_launcher_exposes_reload_button() {
        let m720 = uav_tablet_metrics(720.0);
        let m1080 = uav_tablet_metrics(1080.0);
        assert!((m720.scale - 1.0).abs() < 1e-4);
        assert!((m1080.scale - 1.5).abs() < 1e-4);
        assert!(m1080.sidebar_w > m720.sidebar_w && m1080.sidebar_w <= 440.0);
        assert!(m1080.font_title > m720.font_title);
        assert!(m1080.btn_h > m720.btn_h);

        let empty_launcher = UavLauncherStateMsg {
            launcher_id: 7,
            team_id: 1,
            spec_id: "shahed_launcher_rail".to_owned(),
            pos: [0.0, -60.0, 0.0],
            yaw_rad: 0.0,
            state: 3, // Empty
            reload_progress: 0.0,
            reserve_drones: 1,
        };
        let armed_launcher = UavLauncherStateMsg {
            state: 0,
            ..empty_launcher.clone()
        };
        let prof = UavProfile::for_spec("shahed_136");

        let (sb_empty, btns_empty) = build_uav_tablet_layout(
            1080.0,
            &[],
            Some(UavTabletSelection::Launcher(7)),
            prof,
            &[],
            None,
            None,
            70.0,
            120.0,
            0,
            false,
            Some(&empty_launcher),
            [0.0, -60.0, 2.0],
            false,
        );
        assert_eq!(sb_empty.w, m1080.sidebar_w);
        let reload_btn = btns_empty
            .iter()
            .find(|b| b.action == UavTabletAction::ReloadLauncher)
            .expect("empty launcher must show clickable ReloadLauncher button");
        assert!(reload_btn.enabled);
        assert_eq!(reload_btn.label, "ЗАРЯДИТЬ БПЛА [R]");
        let pack_empty = btns_empty
            .iter()
            .find(|b| b.action == UavTabletAction::PackUpLauncher)
            .expect("nearby empty launcher must expose PackUpLauncher button");
        assert!(pack_empty.enabled);
        assert_eq!(pack_empty.label, "[СВЕРНУТЬ]");
        let launch_btn = btns_empty
            .iter()
            .find(|b| b.action == UavTabletAction::PrimaryLaunchOrDive)
            .expect("launch button");
        assert!(reload_btn.rect.y + reload_btn.rect.h < launch_btn.rect.y);
        assert!(pack_empty.rect.y + pack_empty.rect.h < launch_btn.rect.y);

        let (_, btns_armed) = build_uav_tablet_layout(
            1080.0,
            &[],
            Some(UavTabletSelection::Launcher(7)),
            prof,
            &[],
            None,
            None,
            70.0,
            120.0,
            0,
            false,
            Some(&armed_launcher),
            [0.0, -60.0, 2.0],
            false,
        );
        assert!(
            !btns_armed
                .iter()
                .any(|b| b.action == UavTabletAction::ReloadLauncher)
        );
        assert!(
            btns_armed
                .iter()
                .any(|b| b.action == UavTabletAction::PackUpLauncher && b.enabled)
        );

        // Beyond 5 m or while firing/reloading, PackUpLauncher must stay hidden.
        let (_, btns_far) = build_uav_tablet_layout(
            1080.0,
            &[],
            Some(UavTabletSelection::Launcher(7)),
            prof,
            &[],
            None,
            None,
            70.0,
            120.0,
            0,
            false,
            Some(&armed_launcher),
            [0.0, -60.0, 8.0],
            false,
        );
        assert!(
            !btns_far
                .iter()
                .any(|b| b.action == UavTabletAction::PackUpLauncher)
        );

        // Pressing `E` on a launcher opens the UAV tablet directly centered on launcher.pos.
        let mut world = Sector0ClientWorldState::default();
        world.uav_launchers.insert(7, armed_launcher.clone());
        let mut st = UavControlState {
            tablet_cam_alt_m: 310.0,
            tablet_cam_yaw_deg: 45.0,
            ..Default::default()
        };
        open_uav_tablet_for_launcher(&mut st, &armed_launcher, &world);
        assert!(st.tablet_open);
        assert_eq!(st.tablet_selection, Some(UavTabletSelection::Launcher(7)));
        assert_eq!(st.active_launcher_id, Some(7));
        assert_eq!(st.tablet_center_x, armed_launcher.pos[0]);
        assert_eq!(st.tablet_center_z, armed_launcher.pos[2]);
        assert_eq!(st.tablet_cam_alt_m, UAV_TABLET_ALT_DEFAULT_M);
        assert_eq!(st.tablet_cam_yaw_deg, 180.0);
    }

    #[test]
    fn creative_default_fpv_warhead_and_catapult_loading_match_rules() {
        // Explicit bench selection always wins (even empty).
        assert_eq!(
            resolve_quad_ground_payload_id("fpv_quad_10", Some(""), true, true, true),
            ""
        );
        assert_eq!(
            resolve_quad_ground_payload_id("fpv_quad_10", Some("og7v_warhead"), false, false, false),
            "og7v_warhead"
        );
        // Without bench: prefer carried OG-7V, then PG-7VL, then Creative PG-7VL default.
        assert_eq!(
            resolve_quad_ground_payload_id("fpv_quad_10", None, true, true, false),
            "og7v_warhead"
        );
        assert_eq!(
            resolve_quad_ground_payload_id("fpv_quad_10", None, false, true, false),
            "pg7vl_warhead"
        );
        assert_eq!(
            resolve_quad_ground_payload_id("fpv_quad_10", None, false, false, true),
            "pg7vl_warhead"
        );
        assert_eq!(
            resolve_quad_ground_payload_id("fpv_quad_10", None, false, false, false),
            ""
        );
        assert_eq!(
            resolve_quad_ground_payload_id("mavic_3t", None, true, true, true),
            ""
        );

        // Catapult RMB matcher pairs shahed_136 -> shahed_launcher_rail and lancet_3 -> lancet_3_catapult.
        let mut world = Sector0ClientWorldState::default();
        world.uav_launchers.insert(
            11,
            UavLauncherStateMsg {
                launcher_id: 11,
                team_id: 1,
                spec_id: "lancet_3_catapult".to_owned(),
                pos: [0.0, 0.0, -4.0],
                yaw_rad: 0.5,
                state: 3,
                reload_progress: 0.0,
                reserve_drones: 0,
            },
        );
        let eye = DVec3::new(0.0, 1.62, 0.0);
        let look = Vec3::new(0.0, -0.2, -1.0).normalize();
        assert_eq!(
            find_aimed_empty_catapult_launcher(&world, eye, look, "lancet_3"),
            Some((11, 0.5))
        );
        assert_eq!(
            find_aimed_empty_catapult_launcher(&world, eye, look, "shahed_136"),
            None
        );
    }

    #[test]
    fn uav_hard_landing_triggers_on_grounded_idle_phase_11_not_rato_boost_0() {
        let airborne = UavFlightPhase::ManualHoverRecon as u8;
        let rato = UavFlightPhase::RatoBoost as u8;
        let grounded = UavFlightPhase::GroundedIdle as u8;
        assert_eq!(rato, 0);
        assert_eq!(grounded, 11);

        assert!(!is_uav_hard_landing(airborne, rato, Vec3::new(0.0, -2.5, 0.0)));
        assert!(is_uav_hard_landing(airborne, grounded, Vec3::new(0.0, -2.0, 0.0)));
        assert!(!is_uav_hard_landing(grounded, grounded, Vec3::new(0.0, -2.0, 0.0)));
        assert!(!is_uav_hard_landing(airborne, grounded, Vec3::new(0.0, -0.4, 0.0)));
    }

    #[test]
    fn puma_launch_timer_progresses_cleanly_through_release_and_returns_to_idle() {
        let mut st = UavControlState::default();
        assert!(!st.is_puma_launching());
        assert_eq!(st.puma_launch_progress_01(), 0.0);

        st.start_puma_launch();
        assert!(st.is_puma_launching());
        assert!(st.puma_launch_progress_01() > 0.0 && st.puma_launch_progress_01() < 0.01);

        let dt = 1.0 / 60.0;
        let mut prev = 0.0_f32;
        let mut saw_pre_release = false;
        let mut saw_post_release = false;
        for _ in 0..41 {
            st.advance_puma_launch(dt);
            let u = st.puma_launch_progress_01();
            assert!(u > prev && u <= 1.0, "non-monotonic puma_launch u={u} prev={prev}");
            if u < crate::tactical::presentation::PUMA_LAUNCH_RELEASE_U {
                saw_pre_release = true;
            } else {
                saw_post_release = true;
            }
            prev = u;
        }
        assert!(saw_pre_release && saw_post_release);
        // After full 0.70 s (42 * 1/60 = 0.70 s), timer finishes cleanly back to idle 0.0.
        st.advance_puma_launch(dt);
        st.advance_puma_launch(dt);
        assert!(!st.is_puma_launching());
        assert_eq!(st.puma_launch_progress_01(), 0.0);
    }
}
