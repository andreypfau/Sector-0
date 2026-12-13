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
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_gui_screen::ScreenStack;
use mcrs_minecraft_network::client::ClientConnection;
use mcrs_minecraft_render::CameraOrigin;
use sector0_protocol::messages::{
    FPV_INPUT_FLAG_DETONATE_MANUAL, FPV_INPUT_FLAG_MOTORS_ARMED, FPV_INPUT_FLAG_RTH_REQUEST,
    FpvControlInputMsg, FpvLinkTelemetryMsg, SpotTargetRequestMsg, UAV_FLAG_FLIR_FEED,
    UavCameraSwitchMsg, UavCommandMsg, UavEquipmentActionMsg, UavFlightPhase, UavGimbalControlMsg,
    UavLaunchOrderMsg, UavLauncherInteractMsg, UavPayloadDropMsg, UavWaypointEntry,
};
use sector0_protocol::{ClientMessage, ServerMessage};

use crate::audio::PlaySoundRequest;
use crate::infantry::control::apply_infantry_camera_effects;
use crate::infantry::state::InfantryControlState;
use crate::protocol_bridge::{
    ClientUavRecord, Sector0ClientWorldState, Sector0ServerEvent, send_sector0_client_message,
};
use crate::render::config::{OpticsMode, Sector0RenderConfig};
use crate::tactical::artillery::ArtilleryMapState;
use crate::tactical::cursor_to_ground_plane;
use crate::tactical::gear_ui::GearUiState;
use crate::tactical::radio_ew::RadioEwState;
use crate::vehicle::camera::{dir_to_mc_yaw_pitch, mc_orientation, override_vehicle_camera};
use crate::vehicle::control::{VehicleControlState, mc_look_dir};

/// Server UAV / gimbal forward direction (`uav_plugin.rs`: yaw=0 -> -Z, +yaw -> CCW/left).
#[must_use]
pub fn uav_server_forward(yaw_rad: f32, pitch_rad: f32) -> Vec3 {
    let cp = pitch_rad.cos();
    Vec3::new(-yaw_rad.sin() * cp, pitch_rad.sin(), -yaw_rad.cos() * cp).normalize_or_zero()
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
    pub fn base_fov_deg(self) -> f32 {
        match self {
            Self::FpvQuad => 110.0,
            Self::LancetNose => 62.0,
            Self::MavicGimbal | Self::PumaGimbal => 66.0,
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

#[derive(Clone, Debug, Default)]
pub struct QaUavPreview {
    pub active_uav: Option<ClientUavRecord>,
    pub telemetry: Option<FpvLinkTelemetryMsg>,
}

#[derive(Resource, Debug)]
pub struct UavControlState {
    /// Active live camera feed UAV id (`None` when not viewing a UAV feed).
    pub live_feed_uav_id: Option<u32>,
    /// Brief static hold (`0.65 s`) after live UAV detonation/crash.
    pub impact_static_s: f32,
    pub zoom_index: u8,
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
    pub input_seq: u32,
    pub input_accum_s: f32,
    /// UAV Mission Tablet (`P`).
    pub tablet_open: bool,
    pub tablet_spec_idx: usize,
    pub tablet_terminal_mode: u8,
    pub tablet_cruise_alt_m: f32,
    pub tablet_center_x: f64,
    pub tablet_center_z: f64,
    pub tablet_ground_y: f64,
    pub tablet_target_pos: Option<[f64; 3]>,
    pub tablet_waypoints: Vec<UavWaypointEntry>,
    /// Ground Launcher Control Deck (`E` when aiming at a deployed launcher).
    pub launcher_panel_open: bool,
    pub active_launcher_id: Option<u32>,
    pub qa: QaUavPreview,
}

impl Default for UavControlState {
    fn default() -> Self {
        Self {
            live_feed_uav_id: None,
            impact_static_s: 0.0,
            zoom_index: 0,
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
            input_seq: 0,
            input_accum_s: 0.0,
            tablet_open: false,
            tablet_spec_idx: 0,
            tablet_terminal_mode: 1,
            tablet_cruise_alt_m: 100.0,
            tablet_center_x: 0.0,
            tablet_center_z: 0.0,
            tablet_ground_y: -60.0,
            tablet_target_pos: None,
            tablet_waypoints: Vec::new(),
            launcher_panel_open: false,
            active_launcher_id: None,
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

    #[must_use]
    pub fn current_zoom(&self, kind: UavCameraKind) -> f32 {
        let levels = kind.zoom_levels();
        levels[(self.zoom_index as usize).min(levels.len().saturating_sub(1))]
    }

    #[must_use]
    pub fn current_fov_deg(&self, kind: UavCameraKind) -> f32 {
        (kind.base_fov_deg() / self.current_zoom(kind).max(1.0)).clamp(3.0, 120.0)
    }

    #[must_use]
    pub fn tablet_spec_id(&self) -> &'static str {
        TABLET_DRONE_SPECS[self.tablet_spec_idx % TABLET_DRONE_SPECS.len()]
    }

    pub fn detach_feed(&mut self) {
        self.live_feed_uav_id = None;
        self.impact_static_s = 0.0;
        self.zoom_index = 0;
        self.flir_active = false;
        self.nadir_active = false;
        self.ground_lock = false;
    }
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
        // Intact fiber-optic stays immune to RF jamming, but a snapped filament (`link_q < 0.05`)
        // must immediately drop to full link-lost static (matches Java & server `uav_plugin.rs:1820`).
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
    uav.qa.telemetry.as_ref().or(world.fpv_telemetry.as_ref())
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
        yaw_rad: 0.0, // server yaw=0 faces North (-Z), straight toward Abrams #1 at (0,-60,8)
        pitch_rad: -0.18,
        roll_rad: 0.06,
        gimbal_yaw_rad: 0.0,
        gimbal_pitch_rad: -0.95,
        prop_rpm: 8400.0,
        flight_phase: UavFlightPhase::ManualHoverRecon,
        flags: if flir { UAV_FLAG_FLIR_FEED } else { 0 },
        remaining_fuel_s: 412.0,
        active_waypoint_idx: 0,
        terminal_mode: 1,
        orbit_radius_m: 120.0,
        waypoints: vec![],
        target_pos: [0.0, -60.0, 8.0],
        interp_t: 1.0,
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

#[allow(clippy::too_many_arguments)]
pub fn handle_uav_server_events(
    mut events: MessageReader<Sector0ServerEvent>,
    mut uav: ResMut<UavControlState>,
) {
    for ev in events.read() {
        match &ev.message {
            ServerMessage::FpvLinkTelemetry(tel) => {
                if tel.uav_id == 0 {
                    if uav.live_feed_uav_id.is_some() && uav.qa.active_uav.is_none() {
                        uav.live_feed_uav_id = None;
                    }
                } else if uav.qa.active_uav.is_none() {
                    uav.live_feed_uav_id = Some(tel.uav_id);
                }
            }
            ServerMessage::UavDespawn(d) if uav.live_feed_uav_id == Some(d.uav_id) => {
                uav.live_feed_uav_id = None;
                if d.warhead_detonated || d.reason <= 2 {
                    uav.impact_static_s = 0.65;
                }
            }
            _ => {}
        }
    }
}

#[derive(SystemParam)]
pub struct UavOtherUiGuard<'w> {
    vehicle_ctrl: Res<'w, VehicleControlState>,
    arty: Res<'w, ArtilleryMapState>,
    radio: Res<'w, RadioEwState>,
    gear_ui: Res<'w, GearUiState>,
    inf: Res<'w, InfantryControlState>,
}

#[allow(clippy::too_many_arguments)]
pub fn poll_uav_controls(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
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
) {
    let dt = time.delta_secs().clamp(0.0, 0.25);
    if uav.impact_static_s > 0.0 {
        uav.impact_static_s = (uav.impact_static_s - dt).max(0.0);
    }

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
        return;
    }

    let (cursor_grabbed, cursor_pos, viewport_px) = window_q
        .iter()
        .next()
        .map(|(w, c)| {
            (
                c.grab_mode != CursorGrabMode::None,
                w.cursor_position(),
                Vec2::new(w.width(), w.height()),
            )
        })
        .unwrap_or((false, None, Vec2::new(1280.0, 720.0)));

    // On-foot interaction (`E`) with nearby UAV Launchers or grounded recoverable UAVs.
    if !uav.is_live_feed()
        && !uav.tablet_open
        && !uav.launcher_panel_open
        && cursor_grabbed
        && keys.just_pressed(KeyCode::KeyE)
        && let Some(ptf) = player_q.iter().next()
        && let Some(mut conn) = connections.iter_mut().next()
    {
        let eye = DVec3::new(
            ptf.translation.x,
            ptf.translation.y + 1.62,
            ptf.translation.z,
        );
        let look = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch()).normalize_or_zero();
        let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);

        // Check nearby launcher within 5.5 m & look cone.
        let aimed_launcher = world_state
            .uav_launchers
            .values()
            .filter_map(|l| {
                let lp = DVec3::from_array(l.pos) + DVec3::Y * 0.6;
                let d = eye.distance(lp);
                let dot = look.dot((lp - eye).as_vec3().normalize_or_zero());
                (d <= 5.5 && dot > 0.72).then_some((l.launcher_id, l.yaw_rad, d))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2));

        if let Some((lid, lyaw, _)) = aimed_launcher {
            if shift {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
                        launcher_id: lid,
                        action: 3, // PackUp
                        target_yaw_rad: lyaw,
                    }),
                );
            } else {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
                        launcher_id: lid,
                        action: 0, // OpenTablet / Inspect Deck
                        target_yaw_rad: lyaw,
                    }),
                );
                uav.launcher_panel_open = true;
                uav.active_launcher_id = Some(lid);
            }
            sound_requests.write(PlaySoundRequest {
                relative_path: "ui/uav_launch_beep.ogg".to_owned(),
            });
            return;
        }

        // Check nearby grounded UAV within 5.5 m for field recovery (`RecoverUav = 4`).
        let aimed_grounded = world_state
            .uavs
            .values()
            .filter(|r| r.flight_phase == UavFlightPhase::GroundedIdle)
            .filter_map(|r| {
                let up = DVec3::from_array(r.pos);
                let d = eye.distance(up);
                let dot = look.dot((up - eye).as_vec3().normalize_or_zero());
                (d <= 5.5 && dot > 0.72).then_some((r.uav_id, r.spec_id.clone(), d))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2));

        if let Some((uid, spec_id, _)) = aimed_grounded {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
                    action: 4, // RecoverUav
                    target_uav_id: uid,
                    eye_pos: [eye.x, eye.y, eye.z],
                    look_dir: [look.x, look.y, look.z],
                    drone_id: spec_id,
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

    // Ground Launcher Control Deck interactions.
    if uav.launcher_panel_open {
        if keys.just_pressed(KeyCode::Escape) {
            uav.launcher_panel_open = false;
            return;
        }
        if let Some(lid) = uav.active_launcher_id
            && let Some(launcher) = world_state.uav_launchers.get(&lid)
            && let Some(mut conn) = connections.iter_mut().next()
        {
            let step = 15.0_f32.to_radians();
            if keys.just_pressed(KeyCode::ArrowLeft) {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
                        launcher_id: lid,
                        action: 1, // RotateYaw
                        target_yaw_rad: launcher.yaw_rad - step,
                    }),
                );
            } else if keys.just_pressed(KeyCode::ArrowRight) {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
                        launcher_id: lid,
                        action: 1, // RotateYaw
                        target_yaw_rad: launcher.yaw_rad + step,
                    }),
                );
            } else if keys.just_pressed(KeyCode::KeyR) {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
                        launcher_id: lid,
                        action: 2, // ReloadDrone
                        target_yaw_rad: launcher.yaw_rad,
                    }),
                );
            } else if keys.just_pressed(KeyCode::KeyP) {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
                        launcher_id: lid,
                        action: 3, // PackUp
                        target_yaw_rad: launcher.yaw_rad,
                    }),
                );
                uav.launcher_panel_open = false;
                uav.active_launcher_id = None;
            } else if keys.just_pressed(KeyCode::Enter) {
                uav.launcher_panel_open = false;
                uav.tablet_open = true;
                uav.tablet_center_x = launcher.pos[0];
                uav.tablet_center_z = launcher.pos[2] - 80.0;
                uav.tablet_ground_y = launcher.pos[1];
            }
        } else {
            uav.launcher_panel_open = false;
        }
        return;
    }

    // Toggle UAV Mission Tablet (`P`).
    if keys.just_pressed(KeyCode::KeyP) {
        uav.tablet_open = !uav.tablet_open;
        if uav.tablet_open {
            if let Some(ptf) = player_q.iter().next() {
                uav.tablet_center_x = ptf.translation.x;
                uav.tablet_center_z = ptf.translation.z - 80.0;
                uav.tablet_ground_y = ptf.translation.y;
            }
            if let Some(uid) = uav.live_feed_uav_id.take()
                && let Some(mut conn) = connections.iter_mut().next()
            {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
                        action: 1,
                        uav_id: uid,
                    }),
                );
            }
        }
        sound_requests.write(PlaySoundRequest {
            relative_path: "ui/uav_launch_beep.ogg".to_owned(),
        });
        return;
    }

    // Mission Tablet interactions (`P` overlay with live overhead camera + mouse waypoint clicks).
    if uav.tablet_open {
        if keys.just_pressed(KeyCode::Escape) {
            uav.tablet_open = false;
            return;
        }
        let pan = 110.0 * f64::from(dt);
        if keys.pressed(KeyCode::KeyW) {
            uav.tablet_center_z -= pan;
        }
        if keys.pressed(KeyCode::KeyS) {
            uav.tablet_center_z += pan;
        }
        if keys.pressed(KeyCode::KeyA) {
            uav.tablet_center_x -= pan;
        }
        if keys.pressed(KeyCode::KeyD) {
            uav.tablet_center_x += pan;
        }
        if let Some(cpos) = cursor_pos {
            let cam_pos = DVec3::new(
                uav.tablet_center_x,
                uav.tablet_ground_y + 160.0,
                uav.tablet_center_z + 16.0,
            );
            let cam_rot = mc_orientation(180.0, 84.0, 0.0);
            if let Some(world_pt) = cursor_to_ground_plane(
                cpos,
                viewport_px,
                cam_pos,
                cam_rot,
                52.0_f32.to_radians(),
                uav.tablet_ground_y,
            ) {
                if buttons.just_pressed(MouseButton::Left) && uav.tablet_waypoints.len() < 8 {
                    let alt = uav.tablet_cruise_alt_m;
                    uav.tablet_waypoints.push(UavWaypointEntry {
                        x: world_pt[0],
                        z: world_pt[2],
                        cruise_alt_m: alt,
                    });
                    sound_requests.write(PlaySoundRequest {
                        relative_path: "radio/button_press.ogg".to_owned(),
                    });
                } else if buttons.just_pressed(MouseButton::Right) {
                    uav.tablet_target_pos = Some(world_pt);
                    sound_requests.write(PlaySoundRequest {
                        relative_path: "ui/spot_hit.ogg".to_owned(),
                    });
                }
            }
        }
        if keys.just_pressed(KeyCode::Tab) {
            uav.tablet_spec_idx = (uav.tablet_spec_idx + 1) % TABLET_DRONE_SPECS.len();
        }
        if keys.just_pressed(KeyCode::KeyM) {
            uav.tablet_terminal_mode ^= 1;
        }
        if keys.just_pressed(KeyCode::Equal) || keys.just_pressed(KeyCode::ArrowUp) {
            uav.tablet_cruise_alt_m = (uav.tablet_cruise_alt_m + 10.0).clamp(35.0, 260.0);
        }
        if keys.just_pressed(KeyCode::Minus) || keys.just_pressed(KeyCode::ArrowDown) {
            uav.tablet_cruise_alt_m = (uav.tablet_cruise_alt_m - 10.0).clamp(35.0, 260.0);
        }
        if keys.just_pressed(KeyCode::Backspace) {
            uav.tablet_waypoints.pop();
        }
        if keys.just_pressed(KeyCode::Enter)
            && let Some(mut conn) = connections.iter_mut().next()
        {
            let ppos = player_q
                .iter()
                .next()
                .map(|p| [p.translation.x, p.translation.y, p.translation.z])
                .unwrap_or([0.0, -60.0, 0.0]);
            let target = uav
                .tablet_target_pos
                .or_else(|| uav.tablet_waypoints.last().map(|w| [w.x, ppos[1], w.z]))
                .unwrap_or([uav.tablet_center_x, ppos[1], uav.tablet_center_z]);
            let spec_id = uav.tablet_spec_id();
            // Hand-launched Puma requires `launcher_id == 0` on server (`uav_plugin.rs:3761`).
            let launcher_id = if spec_id == "rq20_puma" {
                0
            } else {
                uav.active_launcher_id
                    .or_else(|| world_state.uav_launchers.keys().next().copied())
                    .unwrap_or(0)
            };
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
                    launcher_id,
                    uav_spec_id: spec_id.to_owned(),
                    terminal_mode: uav.tablet_terminal_mode,
                    default_cruise_alt_m: uav.tablet_cruise_alt_m,
                    dive_angle_deg: 35.0,
                    orbit_radius_m: 120.0,
                    waypoints: uav.tablet_waypoints.clone(),
                    target_pos: target,
                }),
            );
            sound_requests.write(PlaySoundRequest {
                relative_path: "ui/uav_launch_beep.ogg".to_owned(),
            });
            uav.tablet_open = false;
        }
        return;
    }

    // Enter / exit / cycle live UAV camera feed (`I`, `,`, `.`).
    if let Some(mut conn) = connections.iter_mut().next() {
        if keys.just_pressed(KeyCode::KeyI) {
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
                .find(|(_, r)| !r.spec_id.contains("shahed"))
                .or_else(|| world_state.uavs.iter().next())
            {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
                        action: 0,
                        uav_id: first_id,
                    }),
                );
                uav.live_feed_uav_id = Some(first_id);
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
    if !cursor_grabbed {
        return;
    }

    let kind = UavCameraKind::from_spec_id(&active.spec_id);
    if keys.just_pressed(KeyCode::Escape) {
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

    // Zoom (`Z` or wheel) / FPV cam tilt.
    if kind == UavCameraKind::FpvQuad {
        if wheel_y.abs() > 0.01 {
            uav.cam_tilt_deg = (uav.cam_tilt_deg + wheel_y * 4.0).clamp(-90.0, 60.0);
        }
        if keys.just_pressed(KeyCode::PageUp) {
            uav.cam_tilt_deg = (uav.cam_tilt_deg + 5.0).clamp(-90.0, 60.0);
        }
        if keys.just_pressed(KeyCode::PageDown) {
            uav.cam_tilt_deg = (uav.cam_tilt_deg - 5.0).clamp(-90.0, 60.0);
        }
    } else if keys.just_pressed(KeyCode::KeyZ) || wheel_y > 0.1 {
        let max_idx = kind.zoom_levels().len().saturating_sub(1) as u8;
        uav.zoom_index = if uav.zoom_index >= max_idx {
            0
        } else {
            uav.zoom_index + 1
        };
    } else if wheel_y < -0.1 && uav.zoom_index > 0 {
        uav.zoom_index -= 1;
    }

    // FLIR toggle (`K`), Arm (`N`), Acro/Nadir (`Tab`).
    if keys.just_pressed(KeyCode::KeyK) && kind.supports_flir() {
        uav.flir_active = !uav.flir_active;
    }
    if keys.just_pressed(KeyCode::KeyN) {
        uav.motors_armed = !uav.motors_armed;
    }
    let mut gimbal_action: u8 = 0;
    if keys.just_pressed(KeyCode::Tab) {
        if kind == UavCameraKind::FpvQuad {
            uav.acro_mode = !uav.acro_mode;
        } else {
            uav.nadir_active = !uav.nadir_active;
            gimbal_action = 2;
        }
    }

    // Gimbal mouse slew for recon/loitering optics (`+yaw` is CCW/left on server, so right-mouse subtracts).
    if kind != UavCameraKind::FpvQuad && mouse_motion.delta.is_finite() {
        let sens = 0.0022 / uav.current_zoom(kind).max(1.0);
        if kind == UavCameraKind::MavicGimbal {
            uav.gimbal_yaw_rad = active.yaw_rad;
        } else {
            uav.gimbal_yaw_rad -= mouse_motion.delta.x * sens;
        }
        uav.gimbal_pitch_rad =
            (uav.gimbal_pitch_rad - mouse_motion.delta.y * sens).clamp(-1.55, 0.25);
    }

    // Flight axes (`WASD` + `Space`/`LShift`).
    let throttle = (if keys.pressed(KeyCode::Space) {
        1.0
    } else {
        0.0
    }) - (if keys.pressed(KeyCode::ShiftLeft) {
        1.0
    } else {
        0.0
    });
    let pitch = (if keys.pressed(KeyCode::KeyW) {
        1.0
    } else {
        0.0
    }) - (if keys.pressed(KeyCode::KeyS) {
        1.0
    } else {
        0.0
    });
    let roll = (if keys.pressed(KeyCode::KeyD) {
        1.0
    } else {
        0.0
    }) - (if keys.pressed(KeyCode::KeyA) {
        1.0
    } else {
        0.0
    });
    let yaw = if kind == UavCameraKind::FpvQuad && mouse_motion.delta.is_finite() {
        (mouse_motion.delta.x * 0.08).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    uav.stick_throttle = throttle;
    uav.stick_pitch = pitch;
    uav.stick_roll = roll;
    uav.stick_yaw = yaw;

    let Some(mut conn) = connections.iter_mut().next() else {
        return;
    };

    // Payload drop (`\` or `LMB` on Mavic), Optical lock (`Space`/`LMB` on Lancet), LRF (`V`), Spot (`X`).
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
    if keys.just_pressed(KeyCode::KeyR) {
        let _ = send_sector0_client_message(
            &mut conn,
            &ClientMessage::UavCommand(UavCommandMsg {
                uav_id: active.uav_id,
                action: 3,
                new_target_pos: None,
            }),
        );
    }
    if keys.just_pressed(KeyCode::KeyX) {
        let look = active_uav_camera_forward(&active, &uav);
        let _ = send_sector0_client_message(
            &mut conn,
            &ClientMessage::SpotTargetRequest(SpotTargetRequestMsg {
                eye_pos: active.pos,
                look_dir: [look.x, look.y, look.z],
                flags: 1,
            }),
        );
    }

    // Check single-frame manual FPV detonation BEFORE the 20 Hz timer so clicks are never dropped.
    let manual_detonate = kind == UavCameraKind::FpvQuad && buttons.just_pressed(MouseButton::Left);
    let stick_active = throttle.abs() > 0.01
        || pitch.abs() > 0.01
        || roll.abs() > 0.01
        || yaw.abs() > 0.01
        || manual_detonate
        || keys.pressed(KeyCode::KeyR);

    // 20 Hz flight & gimbal packet stream (never hijack autonomous Lancet unless stick/command active).
    uav.input_accum_s += dt;
    if uav.input_accum_s >= 0.05 || gimbal_action != 0 || manual_detonate {
        uav.input_accum_s = 0.0;
        let send_fpv = matches!(kind, UavCameraKind::FpvQuad | UavCameraKind::MavicGimbal)
            || (kind == UavCameraKind::LancetNose && stick_active);
        if send_fpv {
            uav.input_seq = uav.input_seq.wrapping_add(1);
            let mut flags = 0u8;
            if uav.motors_armed {
                flags |= FPV_INPUT_FLAG_MOTORS_ARMED;
            }
            if manual_detonate {
                flags |= FPV_INPUT_FLAG_DETONATE_MANUAL;
            }
            if keys.pressed(KeyCode::KeyR) {
                flags |= FPV_INPUT_FLAG_RTH_REQUEST;
            }
            let flight_mode = match kind {
                UavCameraKind::FpvQuad => u8::from(uav.acro_mode),
                UavCameraKind::MavicGimbal => 2,
                _ => 0,
            };
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::FpvControlInput(FpvControlInputMsg {
                    uav_id: active.uav_id,
                    seq: uav.input_seq,
                    flight_mode,
                    throttle,
                    pitch,
                    roll,
                    yaw,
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
                        active.yaw_rad
                    } else {
                        uav.gimbal_yaw_rad
                    },
                    gimbal_pitch_rad: if uav.nadir_active {
                        -std::f32::consts::FRAC_PI_2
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

/// Syncs UAV RF/EW signal noise, FLIR mode, and vanilla HUD visibility into Slice 1 renderer.
pub fn sync_uav_render_fx(
    world_state: Res<Sector0ClientWorldState>,
    vehicle_ctrl: Res<VehicleControlState>,
    uav: Res<UavControlState>,
    mut render_cfg: ResMut<Sector0RenderConfig>,
    mut hud_vis: Option<ResMut<HudVisibility>>,
    mut owned_uav_fx: Local<bool>,
) {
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
        if let Some(vis) = hud_vis.as_mut() {
            vis.set_if_neq(HudVisibility::Hidden);
        }
        *owned_uav_fx = true;
    } else if *owned_uav_fx {
        render_cfg.uav_signal_noise = 0.0;
        if !vehicle_ctrl.is_seated() {
            render_cfg.optics = OpticsMode::None;
            if let Some(vis) = hud_vis.as_mut() {
                vis.set_if_neq(HudVisibility::Shown);
            }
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
            let gpitch = if uav.nadir_active {
                -std::f32::consts::FRAC_PI_2 + 0.02
            } else if uav.qa.active_uav.is_some() {
                rec.gimbal_pitch_rad
            } else {
                uav.gimbal_pitch_rad
            };
            uav_server_forward(rec.yaw_rad, gpitch)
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

/// Overrides `PlayerCamera` + `CameraOrigin` when viewing a live UAV feed (highest camera priority).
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
            let cam_pos = DVec3::new(
                uav.tablet_center_x,
                uav.tablet_ground_y + 160.0,
                uav.tablet_center_z + 16.0,
            );
            let origin = CameraOrigin::of(bevy::math::DVec3::new(cam_pos.x, cam_pos.y, cam_pos.z));
            if let Some(ref mut o) = origin_res {
                o.set_if_neq(origin);
            }
            tf.translation =
                bevy::math::Vec3::new(origin.offset.x, origin.offset.y, origin.offset.z);
            tf.rotation = mc_orientation(180.0, 84.0, 0.0);
            if let Projection::Perspective(ref mut perspective) = *proj {
                perspective.fov = 52.0_f32.to_radians();
            }
            *gtf = GlobalTransform::from(*tf);
        }
        return;
    };
    let kind = UavCameraKind::from_spec_id(&rec.spec_id);
    let cam_pos = DVec3::new(rec.pos[0], rec.pos[1] - 0.18, rec.pos[2]);
    let fwd = active_uav_camera_forward(rec, &uav);
    let (mc_yaw, mc_pitch) = dir_to_mc_yaw_pitch(fwd);
    let roll_rad = match kind {
        UavCameraKind::FpvQuad => rec.roll_rad,
        UavCameraKind::LancetNose | UavCameraKind::ShahedNose => rec.roll_rad * 0.5,
        UavCameraKind::MavicGimbal | UavCameraKind::PumaGimbal => 0.0,
    };

    let origin = CameraOrigin::of(bevy::math::DVec3::new(cam_pos.x, cam_pos.y, cam_pos.z));
    if let Some(ref mut o) = origin_res {
        o.set_if_neq(origin);
    }
    tf.translation = bevy::math::Vec3::new(origin.offset.x, origin.offset.y, origin.offset.z);
    tf.rotation = mc_orientation(mc_yaw, mc_pitch, roll_rad);
    if let Projection::Perspective(ref mut perspective) = *proj {
        perspective.fov = uav.current_fov_deg(kind).to_radians();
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
        st.zoom_index = 3;
        assert!((st.current_zoom(UavCameraKind::MavicGimbal) - 28.0).abs() < 0.01);
        assert!(st.current_fov_deg(UavCameraKind::MavicGimbal) >= 3.0);
    }
}
