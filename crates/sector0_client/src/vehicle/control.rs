use bevy::input::mouse::{AccumulatedMouseMotion, MouseWheel};
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use glam::{DVec3, Quat, Vec3};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client_gui::hud_visibility::HudVisibility;
use mcrs_minecraft_client_world::attack_input::AttackInput;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_client_world::local_motion::LocalMotion;
use mcrs_minecraft_client_world::movement_input::MovementInput;
use mcrs_minecraft_client_world::player::{Player, look_direction};
use mcrs_minecraft_client_world::screen::Screen;
use mcrs_minecraft_engine_item::Selected;
use mcrs_minecraft_engine_world::entity::physics::{Rotation, Transform as PhysicsTransform};
use mcrs_minecraft_entity_visual::CameraMode;
use mcrs_minecraft_gui_screen::ScreenStack;
use mcrs_minecraft_network::client::{ClientConnection, ConnectionEnded};
use mcrs_minecraft_protocol::WritePacket;
use mcrs_minecraft_protocol_game::MoveFlags;
use mcrs_minecraft_protocol_game::serverbound::ServerboundMovePlayerRot;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use sector0_ballistics::armor_trace::BonePoseExtras;
use sector0_data::geo::GeoModel;
use sector0_data::vehicle::{ChassisKind, SeatRole, VehicleSpec};
use sector0_protocol::messages::{
    CrewVoiceKind, FLAG_ESS_ACTIVE, FLAG_HEADLIGHTS, FLAG_HUNTER_KILLER, FLAG_IR_SPOTLIGHT,
    FLAG_REPAIRING, FLAG_STABILIZER, LrfPingMsg, OpticMode, SeatActionKind, SeatActionMsg,
    VehicleCueKind, VehicleInputMsg,
};
use sector0_protocol::{ClientMessage, ServerMessage};

use crate::audio::PlaySoundRequest;
use crate::infantry::state::{InfantryControlState, ToastIcon, ToastKind};
use crate::protocol_bridge::{
    ClientVehicleRecord, Sector0ClientWorldState, Sector0ServerEvent, monotonic_now_ns,
    send_sector0_client_message,
};
use crate::render::config::{OpticsMode, Sector0RenderConfig};
use crate::tactical::TacticalInputGuard;
use crate::vehicle::catalog::{
    VehicleSpecCatalog, find_optic_for_seat, find_seat, has_hunter_killer, has_ir_spotlight,
    is_independent_panoramic_optic, main_ammo_slot_count,
};

pub const ENTER_SURFACE_REACH_M: f64 = 2.95;
pub const CAB_DOOR_INTERACT_REACH_M: f64 = 2.0;
pub const MAX_AIM_DISTANCE_M: f32 = 2000.0;
pub const THIRD_PERSON_PARALLAX_NEAR_M: f32 = 6.0;
pub const THIRD_PERSON_PARALLAX_FAR_M: f32 = 18.0;
pub const MIN_ORBIT_DIST_M: f32 = 4.8;
pub const MAX_ORBIT_DIST_M: f32 = 12.5;
pub const DEFAULT_ORBIT_DIST_M: f32 = 8.5;
pub const MAX_GUNNER_LEAD_YAW_DEG: f32 = 18.0;
pub const MAX_GUNNER_LEAD_PITCH_DEG: f32 = 12.0;

const CAB_DOOR_MAX_SWING_DEG: f32 = 75.0;
const CAB_DOOR_MAX_SWING_RAD: f32 = CAB_DOOR_MAX_SWING_DEG * (std::f32::consts::PI / 180.0);
const CAB_DOOR_EFF_LENGTH_M: f32 = 0.73;
const CAB_DOOR_DAMPING_PER_S: f32 = 2.4;
const CAB_DOOR_AERO_COEFF: f32 = 0.045;
const CAB_DOOR_HINGE_RESTITUTION: f32 = 0.28;
const CAB_DOOR_OPEN_IMPULSE_DEG_S: f32 = 190.0;
const CAB_DOOR_CLOSE_IMPULSE_DEG_S: f32 = -240.0;
const CAB_DOOR_OPEN_ASSIST_S: f32 = 0.36;
const CAB_DOOR_OPEN_ASSIST_ACCEL_RAD_S2: f32 = 8.5;
const CAB_DOOR_CLOSE_PULL_ACCEL_RAD_S2: f32 = -16.0;
const CAB_DOOR_SLAM_ANGLE_DEG: f32 = 2.0;
const CAB_DOOR_SLAM_ANGLE_RAD: f32 = CAB_DOOR_SLAM_ANGLE_DEG * (std::f32::consts::PI / 180.0);
const CAB_DOOR_SLAM_VEL_RAD_S: f32 = -0.35;
const CAB_DOOR_MAX_ANG_VEL_RAD_S: f32 = 12.0;
const CAB_DOOR_MAX_ANG_VEL_DEG_S: f32 = CAB_DOOR_MAX_ANG_VEL_RAD_S * (180.0 / std::f32::consts::PI);
const CAB_DOOR_MAX_CHASSIS_ACCEL_MPS2: f32 = 25.0;
const CAB_DOOR_GRAVITY_MPS2: f32 = 9.81;
const CAB_DOOR_MAX_SUBSTEP_S: f32 = 0.02;
const CAB_DOOR_MAX_STEP_S: f32 = 0.5;
const CAB_DOOR_CLOSED_TOAST: &str = "[F] Сначала откройте дверь";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VehicleCameraMode {
    #[default]
    ThirdPersonBack,
    ThirdPersonFront,
    FirstPersonCab,
}

impl VehicleCameraMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ThirdPersonBack => "third_person_back",
            Self::ThirdPersonFront => "third_person_front",
            Self::FirstPersonCab => "first_person_cab",
        }
    }

    pub const fn is_non_aiming(self) -> bool {
        matches!(self, Self::ThirdPersonFront | Self::FirstPersonCab)
    }

    pub const fn cycle(self, has_cab: bool) -> Self {
        match self {
            Self::ThirdPersonBack => Self::ThirdPersonFront,
            Self::ThirdPersonFront => {
                if has_cab {
                    Self::FirstPersonCab
                } else {
                    Self::ThirdPersonBack
                }
            }
            Self::FirstPersonCab => Self::ThirdPersonBack,
        }
    }
}

/// Optional QA override for driving/firing/optics in headless automated tests.
#[derive(Clone, Debug, Default)]
pub struct QaVehicleDriveOverride {
    pub active: bool,
    pub throttle: f32,
    pub steer: f32,
    pub brake: bool,
    pub fire_primary: bool,
    pub fire_secondary: bool,
    pub aim_world: Option<[f32; 3]>,
}

/// Dynamic 1P tank/SPG FCS sight physics: 2nd-order cannon recoil spring, high-frequency MG
/// micro-tremor, elastic aperture squeeze, lagging outer HUD parallax, fire-cycle status lamps,
/// and suspension-rocked horizon angles.
#[derive(Clone, Copy, Debug)]
pub struct TankSightDynamics {
    /// 2nd-order recoil spring displacement (logical 720p pixels) for main cannon.
    pub reticle_off_px: [f32; 2],
    /// 2nd-order recoil spring velocity (px/s).
    pub reticle_vel: [f32; 2],
    /// High-frequency micro-tremor displacement (logical 720p pixels) for coaxial/roof MG.
    pub mg_jitter_px: [f32; 2],
    /// High-frequency MG tremor velocity (px/s).
    pub mg_vel: [f32; 2],
    /// Brief radial aperture compression (`0.0..1.0`) on main cannon shot with elastic recovery.
    pub aperture_squeeze_01: f32,
    pub aperture_squeeze_vel: f32,
    /// Lagging outer HUD parallax offset (logical 720p pixels).
    pub hud_parallax_px: [f32; 2],
    /// Red `ВЫСТРЕЛ` fire-cycle flash timer (`0.0..0.38 s`).
    pub shot_flash_s: f32,
    /// Elapsed seconds since last main cannon shot (drives post-shader flash + AGC recovery).
    pub shot_age_s: f32,
    /// Brief amber stabilizer recovery blink timer (`СТАБ`) after recoil kick.
    pub stab_blink_s: f32,
    /// Emerald-green `ГОТОВ` pulse timer (`0.65 s`) when reload completes (`< 0.995 -> >= 0.995`).
    pub ready_pulse_s: f32,
    /// Previous frame's reload progress for clean breech-lock edge detection.
    pub prev_reload_progress: f32,
    /// Suspension-rocked horizon roll & pitch (radians).
    pub horizon_roll_rad: f32,
    pub horizon_pitch_rad: f32,
    recoil_pitch_kick_rad: f32,
    mg_shot_cooldown_s: f32,
    prev_main_recoil_s: f32,
    prev_mg_mag_sum: Option<u32>,
    tracked_vehicle_id: Option<u32>,
    shot_seq: u32,
}

impl Default for TankSightDynamics {
    fn default() -> Self {
        Self {
            reticle_off_px: [0.0; 2],
            reticle_vel: [0.0; 2],
            mg_jitter_px: [0.0; 2],
            mg_vel: [0.0; 2],
            aperture_squeeze_01: 0.0,
            aperture_squeeze_vel: 0.0,
            hud_parallax_px: [0.0; 2],
            shot_flash_s: 0.0,
            shot_age_s: 10.0,
            stab_blink_s: 0.0,
            ready_pulse_s: 0.0,
            prev_reload_progress: 1.0,
            horizon_roll_rad: 0.0,
            horizon_pitch_rad: 0.0,
            recoil_pitch_kick_rad: 0.0,
            mg_shot_cooldown_s: 0.0,
            prev_main_recoil_s: 10.0,
            prev_mg_mag_sum: None,
            tracked_vehicle_id: None,
            shot_seq: 0,
        }
    }
}

impl TankSightDynamics {
    pub const CANNON_OMEGA: f32 = 18.0;
    pub const CANNON_ZETA: f32 = 0.52;
    pub const MG_OMEGA: f32 = 42.0;
    pub const MG_ZETA: f32 = 0.65;
    pub const SHOT_FLASH_DURATION_S: f32 = 0.38;
    pub const READY_PULSE_DURATION_S: f32 = 0.65;
    pub const RELOAD_READY_THRESHOLD: f32 = 0.995;

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    #[must_use]
    pub fn can_trigger_mg_shot(&self) -> bool {
        self.mg_shot_cooldown_s <= 0.0
    }

    /// Triggers main cannon recoil kick, horizontal twitch, aperture squeeze, fire flash, and stabilizer blink.
    pub fn trigger_main_shot(&mut self) {
        self.shot_seq = self.shot_seq.wrapping_add(1);
        let side = if self.shot_seq & 1 == 0 { 1.0_f32 } else { -1.0_f32 };
        let jitter_scale = 0.65 + 0.35 * ((self.shot_seq.wrapping_mul(37) % 11) as f32 / 10.0);
        self.reticle_vel[1] = (self.reticle_vel[1] - 310.0).clamp(-460.0, 460.0);
        self.reticle_vel[0] = (self.reticle_vel[0] + side * 68.0 * jitter_scale).clamp(-220.0, 220.0);
        self.aperture_squeeze_01 = (self.aperture_squeeze_01 + 0.42).min(1.0);
        self.aperture_squeeze_vel = 5.5;
        self.shot_flash_s = Self::SHOT_FLASH_DURATION_S;
        self.shot_age_s = 0.0;
        self.stab_blink_s = 0.72;
        self.recoil_pitch_kick_rad = (self.recoil_pitch_kick_rad + 0.055).min(0.11);
    }

    /// Triggers high-frequency coaxial/roof MG micro-tremor impulse.
    pub fn trigger_mg_shot(&mut self) {
        self.shot_seq = self.shot_seq.wrapping_add(1);
        let angle = (self.shot_seq as f32) * 2.399_963_2;
        self.mg_vel[0] = (self.mg_vel[0] + angle.cos() * 95.0).clamp(-240.0, 240.0);
        self.mg_vel[1] = (self.mg_vel[1] + angle.sin() * 82.0 - 28.0).clamp(-240.0, 240.0);
        self.mg_shot_cooldown_s = 0.03;
    }

    /// Combined inner reticle displacement (`reticle_off_px + mg_jitter_px`) in logical 720p pixels.
    #[must_use]
    pub fn combined_reticle_offset_px(&self) -> [f32; 2] {
        [
            self.reticle_off_px[0] + self.mg_jitter_px[0],
            self.reticle_off_px[1] + self.mg_jitter_px[1],
        ]
    }

    /// Advances all springs, fire-cycle timers, and suspension horizon tracking by `dt` seconds.
    /// Returns `true` when `reload_progress` transitions `< 0.995 -> >= 0.995` (breech-lock ready).
    pub fn step(
        &mut self,
        dt: f32,
        reload_progress: f32,
        hull_roll_rad: f32,
        hull_pitch_rad: f32,
    ) -> bool {
        let dt = if dt.is_finite() && dt > 0.0 {
            dt.clamp(0.0, 0.25)
        } else {
            0.0
        };
        let reload = if reload_progress.is_finite() {
            reload_progress.clamp(0.0, 1.0)
        } else {
            self.prev_reload_progress
        };
        self.ready_pulse_s = (self.ready_pulse_s - dt).max(0.0);
        let just_loaded =
            self.prev_reload_progress < Self::RELOAD_READY_THRESHOLD
                && reload >= Self::RELOAD_READY_THRESHOLD;
        if just_loaded {
            self.ready_pulse_s = Self::READY_PULSE_DURATION_S;
        }
        self.prev_reload_progress = reload;

        if dt <= 0.0 {
            return just_loaded;
        }

        self.shot_flash_s = (self.shot_flash_s - dt).max(0.0);
        self.shot_age_s = (self.shot_age_s + dt).min(10.0);
        self.stab_blink_s = (self.stab_blink_s - dt).max(0.0);
        self.mg_shot_cooldown_s = (self.mg_shot_cooldown_s - dt).max(0.0);

        // Fixed small substeps keep both 18 rad/s and 42 rad/s 2nd-order springs crisp & stable.
        const MAX_SUBSTEP_S: f32 = 1.0 / 180.0;
        let substeps = ((dt / MAX_SUBSTEP_S).ceil() as u32).max(1);
        let h = dt / substeps as f32;
        let c_k = Self::CANNON_OMEGA * Self::CANNON_OMEGA;
        let c_d = 2.0 * Self::CANNON_ZETA * Self::CANNON_OMEGA;
        let m_k = Self::MG_OMEGA * Self::MG_OMEGA;
        let m_d = 2.0 * Self::MG_ZETA * Self::MG_OMEGA;
        let ap_k = 20.0_f32 * 20.0_f32;
        let ap_d = 2.0 * 0.72 * 20.0;

        for _ in 0..substeps {
            for axis in 0..2 {
                let acc = -c_k * self.reticle_off_px[axis] - c_d * self.reticle_vel[axis];
                self.reticle_vel[axis] += acc * h;
                self.reticle_off_px[axis] =
                    (self.reticle_off_px[axis] + self.reticle_vel[axis] * h).clamp(-28.0, 28.0);

                let m_acc = -m_k * self.mg_jitter_px[axis] - m_d * self.mg_vel[axis];
                self.mg_vel[axis] += m_acc * h;
                self.mg_jitter_px[axis] =
                    (self.mg_jitter_px[axis] + self.mg_vel[axis] * h).clamp(-8.0, 8.0);
            }
            let ap_acc = -ap_k * self.aperture_squeeze_01 - ap_d * self.aperture_squeeze_vel;
            self.aperture_squeeze_vel += ap_acc * h;
            self.aperture_squeeze_01 =
                (self.aperture_squeeze_01 + self.aperture_squeeze_vel * h).clamp(0.0, 1.0);
            if self.aperture_squeeze_01 <= 0.0 && self.aperture_squeeze_vel < 0.0 {
                self.aperture_squeeze_vel = 0.0;
            }
        }

        // Outer HUD parallax lags slightly behind and shifts deeper than inner reticle.
        let parallax_k = 1.0 - (-11.0 * dt).exp();
        for axis in 0..2 {
            let target = (self.reticle_off_px[axis] * 1.38 + self.mg_jitter_px[axis] * 0.45)
                .clamp(-24.0, 24.0);
            self.hud_parallax_px[axis] += (target - self.hud_parallax_px[axis]) * parallax_k;
        }

        // Suspension-rocked horizon angles smoothly follow hull roll/pitch + recoil pitch kick.
        self.recoil_pitch_kick_rad *= (-6.5 * dt).exp();
        let target_roll = if hull_roll_rad.is_finite() {
            hull_roll_rad.clamp(-0.65, 0.65)
        } else {
            0.0
        };
        let target_pitch = if hull_pitch_rad.is_finite() {
            (hull_pitch_rad + self.recoil_pitch_kick_rad).clamp(-0.65, 0.65)
        } else {
            self.recoil_pitch_kick_rad.clamp(-0.65, 0.65)
        };
        let hor_k = 1.0 - (-12.0 * dt).exp();
        self.horizon_roll_rad += (target_roll - self.horizon_roll_rad) * hor_k;
        self.horizon_pitch_rad += (target_pitch - self.horizon_pitch_rad) * hor_k;

        just_loaded
    }

    /// Reconciles shot detectors (`main_recoil_elapsed_s`, `mg_mag_ammo` sum) for `vehicle_id` and steps dynamics.
    #[allow(clippy::too_many_arguments)]
    pub fn sync_and_step(
        &mut self,
        vehicle_id: u32,
        dt: f32,
        main_recoil_elapsed_s: f32,
        mg_mag_sum: u32,
        reload_progress: f32,
        hull_roll_rad: f32,
        hull_pitch_rad: f32,
    ) -> bool {
        let recoil_s = if main_recoil_elapsed_s.is_finite() {
            main_recoil_elapsed_s
        } else {
            10.0
        };
        if self.tracked_vehicle_id != Some(vehicle_id) {
            self.reset();
            self.tracked_vehicle_id = Some(vehicle_id);
            self.prev_reload_progress = if reload_progress.is_finite() {
                reload_progress.clamp(0.0, 1.0)
            } else {
                1.0
            };
            self.prev_main_recoil_s = recoil_s;
            self.prev_mg_mag_sum = Some(mg_mag_sum);
            self.horizon_roll_rad = if hull_roll_rad.is_finite() {
                hull_roll_rad.clamp(-0.65, 0.65)
            } else {
                0.0
            };
            self.horizon_pitch_rad = if hull_pitch_rad.is_finite() {
                hull_pitch_rad.clamp(-0.65, 0.65)
            } else {
                0.0
            };
            return false;
        }

        if recoil_s + 0.02 < self.prev_main_recoil_s && self.shot_age_s > 0.04 {
            self.trigger_main_shot();
        }
        self.prev_main_recoil_s = recoil_s;

        if let Some(prev_mg) = self.prev_mg_mag_sum
            && mg_mag_sum < prev_mg
            && self.mg_shot_cooldown_s <= 0.0
        {
            self.trigger_mg_shot();
        }
        self.prev_mg_mag_sum = Some(mg_mag_sum);

        self.step(dt, reload_progress, hull_roll_rad, hull_pitch_rad)
    }

    /// Packs `[flash_01, agc_01, sensor_mode_f, bloom_kick]` for `PostFinalUniforms::tank_fire_fx`.
    #[must_use]
    pub fn post_fire_fx(&self, sensor_mode: OpticsMode) -> [f32; 4] {
        let sensor_mode_f = match sensor_mode {
            OpticsMode::None => 0.0_f32,
            OpticsMode::FlirWhiteHot | OpticsMode::FlirBlackHot => 1.0_f32,
            OpticsMode::Nvg => 2.0_f32,
        };
        let t = self.shot_age_s;
        if t.is_finite() && t >= 0.0 && t < 1.25 {
            let flash_t = 1.0 - (t / 0.22).clamp(0.0, 1.0);
            let flash_01 = flash_t * flash_t;
            let bloom_t = 1.0 - (t / 0.32).clamp(0.0, 1.0);
            let bloom_kick = bloom_t.powf(1.8);
            let agc_rise = ((t - 0.03) / 0.11).clamp(0.0, 1.0);
            let agc_rise_s = agc_rise * agc_rise * (3.0 - 2.0 * agc_rise);
            let agc_fall = (1.0 - ((t - 0.14) / 0.86).clamp(0.0, 1.0)).powf(1.5);
            let agc_01 = (agc_rise_s * agc_fall).clamp(0.0, 1.0);
            [flash_01, agc_01, sensor_mode_f, bloom_kick]
        } else if self.shot_flash_s.is_finite() && self.shot_flash_s > 0.001 {
            let f = (self.shot_flash_s / Self::SHOT_FLASH_DURATION_S).clamp(0.0, 1.0);
            [f * f, ((1.0 - f) * 0.5).clamp(0.0, 1.0), sensor_mode_f, f]
        } else {
            [0.0, 0.0, sensor_mode_f, 0.0]
        }
    }
}

#[derive(Resource, Debug)]
pub struct VehicleControlState {
    pub seated_vehicle_id: Option<u32>,
    pub seated_seat_id: Option<String>,
    pub pending_confirm_timer_s: f32,
    pub camera_mode: VehicleCameraMode,
    /// Cab view temporarily suspended while outside this vehicle's cabin.
    pub(crate) suspended_cab: Option<u32>,
    pub first_person_optics: bool,
    pub sensor_mode: OpticsMode,
    pub zoom_index: u8,
    pub third_person_orbit_dist_m: f32,
    /// Player view angles while seated (degrees, MC convention: yaw 0=+Z, pitch negative=up).
    pub view_yaw_deg: f32,
    pub view_pitch_deg: f32,
    /// Previous hull yaw (degrees) while in `FirstPersonCab` so turning rotates the cab view with the hull.
    pub prev_cab_hull_yaw_deg: Option<f32>,
    /// Gunner lead offset relative to live boresight when in 1P gunner optics.
    pub gunner_lead_yaw_deg: f32,
    pub gunner_lead_pitch_deg: f32,
    pub selected_ammo_slot: u8,
    pub headlights_on: bool,
    pub stabilizer_on: bool,
    pub repair_requested: bool,
    pub ess_on: bool,
    pub ir_spotlight_on: bool,
    pub hunter_killer_active: bool,
    pub free_look_active: bool,
    pub last_aim_world: [f32; 3],
    pub input_seq: u32,
    pub pending_commander_slew: bool,
    /// Latched one-frame clicks from `Update` so brief taps are never missed by 20 Hz `FixedUpdate`.
    pub latched_fire_primary: bool,
    pub latched_fire_secondary: bool,
    pub optic_recoil_kick_rad: f32,
    pub optic_smoke_veil_s: f32,
    pub sight_dynamics: TankSightDynamics,
    pub camera_shake_trauma: f32,
    pub shake_time_s: f32,
    /// Active damped 3P orbit pivot in world coordinates.
    pub damped_orbit_pivot: Option<DVec3>,
    /// Live FOV vertical degrees computed by vehicle camera for HUD projection.
    pub active_fov_deg: f32,
    /// Latest camera-relative view-projection matrix computed by vehicle camera for 3P reticle.
    pub last_camera_world_pos: DVec3,
    pub last_camera_forward: Vec3,
    /// Snapshot of on-foot `mcrs` `CameraMode` preserved across seated `F5` presses.
    pub saved_on_foot_camera_mode: Option<CameraMode>,
    /// Snapshot of on-foot hotbar `Selected` slot preserved across seated wheel/`1-4`/`6` inputs.
    pub saved_on_foot_hotbar_slot: Option<u8>,
    /// Fixed-tick grace window on vehicle exit so queued `PerspectivePresses` drain harmlessly.
    pub on_foot_restore_grace_ticks: u8,
    pub qa_drive: QaVehicleDriveOverride,
}

impl Default for VehicleControlState {
    fn default() -> Self {
        Self {
            seated_vehicle_id: None,
            seated_seat_id: None,
            pending_confirm_timer_s: 0.0,
            camera_mode: VehicleCameraMode::ThirdPersonBack,
            suspended_cab: None,
            first_person_optics: false,
            sensor_mode: OpticsMode::None,
            zoom_index: 0,
            third_person_orbit_dist_m: DEFAULT_ORBIT_DIST_M,
            view_yaw_deg: 0.0,
            view_pitch_deg: 0.0,
            prev_cab_hull_yaw_deg: None,
            gunner_lead_yaw_deg: 0.0,
            gunner_lead_pitch_deg: 0.0,
            selected_ammo_slot: 0,
            headlights_on: false,
            stabilizer_on: true,
            repair_requested: false,
            ess_on: false,
            ir_spotlight_on: false,
            hunter_killer_active: false,
            free_look_active: false,
            last_aim_world: [0.0, 0.0, -200.0],
            input_seq: 0,
            pending_commander_slew: false,
            latched_fire_primary: false,
            latched_fire_secondary: false,
            optic_recoil_kick_rad: 0.0,
            optic_smoke_veil_s: 0.0,
            sight_dynamics: TankSightDynamics::default(),
            camera_shake_trauma: 0.0,
            shake_time_s: 0.0,
            damped_orbit_pivot: None,
            active_fov_deg: 70.0,
            last_camera_world_pos: DVec3::ZERO,
            last_camera_forward: Vec3::NEG_Z,
            saved_on_foot_camera_mode: None,
            saved_on_foot_hotbar_slot: None,
            on_foot_restore_grace_ticks: 0,
            qa_drive: QaVehicleDriveOverride::default(),
        }
    }
}

impl VehicleControlState {
    #[cfg(test)]
    pub(crate) fn view_pitch_limits(&self, commander: bool) -> (f32, f32) {
        self.view_pitch_limits_for_spec(commander, None, false)
    }

    pub(crate) fn view_pitch_limits_for_spec(
        &self,
        commander: bool,
        spec: Option<&VehicleSpec>,
        panoramic_optic: bool,
    ) -> (f32, f32) {
        // Both front seats need the actual cab view arc to look down at the
        // dashboard. The independent camera limits only apply outside that view.
        if !self.first_person_optics && self.camera_mode == VehicleCameraMode::FirstPersonCab {
            (-45.0, 50.0)
        } else if self.first_person_optics && panoramic_optic {
            let max_elev = spec
                .map(|s| s.turret.max_pitch_deg)
                .filter(|v| v.is_finite())
                .unwrap_or(78.0)
                .clamp(60.0, 82.0);
            (-max_elev, 20.0)
        } else if self.hunter_killer_active || commander {
            (-60.0, 15.0)
        } else if !self.first_person_optics {
            (-75.0, 75.0)
        } else {
            (-85.0, 85.0)
        }
    }

    #[must_use]
    pub const fn is_aim_frozen(&self) -> bool {
        self.free_look_active || (!self.first_person_optics && self.camera_mode.is_non_aiming())
    }

    #[must_use]
    pub(crate) fn mouse_look_sensitivity(&self, zoom: f32, panoramic_optic: bool) -> f32 {
        if self.first_person_optics {
            if panoramic_optic {
                0.15 / zoom.max(1.0).powf(0.85)
            } else {
                0.15 * (0.48 / zoom.max(1.0).powf(0.96))
            }
        } else {
            0.15
        }
    }

    pub fn is_seated(&self) -> bool {
        self.seated_vehicle_id.is_some()
    }

    fn cycle_camera(&mut self, has_cab: bool) {
        self.suspended_cab = None;
        self.camera_mode = self.camera_mode.cycle(has_cab);
    }

    pub fn unseat_and_reset(&mut self) {
        self.seated_vehicle_id = None;
        self.seated_seat_id = None;
        self.on_foot_restore_grace_ticks = 2;
        self.pending_confirm_timer_s = 0.0;
        self.camera_mode = VehicleCameraMode::ThirdPersonBack;
        self.suspended_cab = None;
        self.first_person_optics = false;
        self.sensor_mode = OpticsMode::None;
        self.zoom_index = 0;
        self.prev_cab_hull_yaw_deg = None;
        self.gunner_lead_yaw_deg = 0.0;
        self.gunner_lead_pitch_deg = 0.0;
        self.repair_requested = false;
        self.hunter_killer_active = false;
        self.free_look_active = false;
        self.pending_commander_slew = false;
        self.latched_fire_primary = false;
        self.latched_fire_secondary = false;
        self.damped_orbit_pivot = None;
        self.sight_dynamics.reset();
        self.qa_drive = QaVehicleDriveOverride::default();
    }

    pub fn seed_toggles_from_vehicle(&mut self, rec: &ClientVehicleRecord) {
        self.headlights_on = (rec.flags & FLAG_HEADLIGHTS) != 0;
        self.stabilizer_on = (rec.flags & FLAG_STABILIZER) != 0;
        self.ess_on = (rec.flags & FLAG_ESS_ACTIVE) != 0;
        self.ir_spotlight_on = (rec.flags & FLAG_IR_SPOTLIGHT) != 0;
        self.hunter_killer_active = (rec.flags & FLAG_HUNTER_KILLER) != 0;
        self.selected_ammo_slot = rec.selected_ammo_slot;
    }

    pub fn protocol_optic_mode(&self) -> OpticMode {
        if !self.first_person_optics {
            return OpticMode::Normal;
        }
        match self.sensor_mode {
            OpticsMode::None => OpticMode::Normal,
            OpticsMode::Nvg => OpticMode::Nvg,
            OpticsMode::FlirWhiteHot | OpticsMode::FlirBlackHot => OpticMode::Flir,
        }
    }

    pub fn current_zoom_factor(&self, catalog: &VehicleSpecCatalog, spec_id: &str) -> f32 {
        if !self.first_person_optics {
            return 1.0;
        }
        let Some(spec) = catalog.get(spec_id) else {
            return 1.0;
        };
        let seat_id = self.seated_seat_id.as_deref().unwrap_or("driver_main");
        let Some(optic) = find_optic_for_seat(spec, seat_id, self.hunter_killer_active) else {
            return 1.0;
        };
        optic
            .zoom_levels
            .get(usize::from(self.zoom_index))
            .or_else(|| optic.zoom_levels.first())
            .copied()
            .filter(|z| z.is_finite() && *z >= 1.0)
            .unwrap_or(1.0)
    }

    pub fn sanitize_for_seat(&mut self, spec: Option<&VehicleSpec>) {
        let seat_id = self.seated_seat_id.as_deref().unwrap_or("driver_main");
        if let Some(s) = spec {
            let seat = find_seat(s, seat_id);
            let is_rcws = seat.is_some_and(|sd| sd.role == SeatRole::RcwsMg);
            let is_cab = seat.is_some_and(|sd| sd.parent_bone == "cab");
            if is_rcws {
                self.hunter_killer_active = false;
            }
            if is_cab {
                if let Some(vehicle) = self.suspended_cab.take()
                    && self.seated_vehicle_id == Some(vehicle)
                    && self.camera_mode == VehicleCameraMode::ThirdPersonBack
                {
                    self.camera_mode = VehicleCameraMode::FirstPersonCab;
                }
            } else if self.camera_mode == VehicleCameraMode::FirstPersonCab {
                self.suspended_cab = self.seated_vehicle_id;
                self.camera_mode = VehicleCameraMode::ThirdPersonBack;
            } else if self.suspended_cab != self.seated_vehicle_id {
                self.suspended_cab = None;
            }
            if let Some(optic) = find_optic_for_seat(s, seat_id, self.hunter_killer_active) {
                match self.sensor_mode {
                    OpticsMode::Nvg if !optic.has_nvg => self.sensor_mode = OpticsMode::None,
                    OpticsMode::FlirWhiteHot | OpticsMode::FlirBlackHot if !optic.has_flir => {
                        self.sensor_mode = if optic.has_nvg {
                            OpticsMode::Nvg
                        } else {
                            OpticsMode::None
                        };
                    }
                    _ => {}
                }
                let max_z = optic.zoom_levels.len().saturating_sub(1) as u8;
                self.zoom_index = self.zoom_index.min(max_z);
            }
        }
    }

    pub fn cycle_sensor_mode(&mut self, has_nvg: bool, has_flir: bool) {
        let mut modes = vec![OpticsMode::None];
        if has_nvg {
            modes.push(OpticsMode::Nvg);
        }
        if has_flir {
            modes.push(OpticsMode::FlirWhiteHot);
            modes.push(OpticsMode::FlirBlackHot);
        }
        let idx = modes
            .iter()
            .position(|m| *m == self.sensor_mode)
            .map(|i| (i + 1) % modes.len())
            .unwrap_or(0);
        self.sensor_mode = modes[idx];
    }
}

pub fn vehicle_hull_half_extents_m(spec: Option<&VehicleSpec>) -> Vec3 {
    if let Some(spec) = spec {
        let u = if spec.units_per_meter.is_finite() && spec.units_per_meter > 0.0 {
            spec.units_per_meter
        } else {
            16.0
        };
        Vec3::new(
            (spec.mobility.hull_half_extents_u[0] / u).max(1.2),
            (spec.mobility.hull_half_extents_u[1] / u).max(0.9),
            (spec.mobility.hull_half_extents_u[2] / u).max(2.0),
        )
    } else {
        Vec3::new(1.85, 1.25, 3.85)
    }
}

pub fn vehicle_hull_quat(rec: &ClientVehicleRecord) -> Quat {
    rec.smooth_hull_quat()
}

/// Deploy, steering and suspension inputs of the sampled pose, as the server poses its bones.
#[must_use]
pub fn vehicle_bone_extras(rec: &ClientVehicleRecord) -> BonePoseExtras {
    let offsets = |src: &[f32]| {
        let mut out = [0.0_f32; 7];
        for (dst, &val) in out.iter_mut().zip(src) {
            *dst = val;
        }
        out
    };
    BonePoseExtras {
        deploy_progress: rec.smooth_deploy_progress(),
        steer_angle_rad: rec.smooth_steer_angle_rad(),
        wheel_offsets_left_u: offsets(rec.smooth_left_wheel_offsets()),
        wheel_offsets_right_u: offsets(rec.smooth_right_wheel_offsets()),
    }
}

/// World-space bones of the sampled pose, without the turret subtree once it is detached.
#[must_use]
pub fn vehicle_bone_transforms(
    rec: &ClientVehicleRecord,
    spec: &VehicleSpec,
    geo: &GeoModel,
) -> sector0_ballistics::BoneWorldTransforms {
    let mut bones = sector0_ballistics::BoneWorldTransforms::from_vehicle_pose_with_extras(
        geo,
        spec,
        DVec3::from_array(rec.smooth_pos()),
        vehicle_hull_quat(rec),
        rec.smooth_turret_yaw_rad(),
        rec.smooth_turret_pitch_rad(),
        rec.smooth_rcws_yaw_rad(),
        rec.smooth_rcws_pitch_rad(),
        vehicle_bone_extras(rec),
    );
    if rec.is_turret_detached() {
        bones.remove_bone_subtree(geo, &spec.turret.yaw_bone);
    }
    bones
}

/// Returns `true` if the vehicle has hinged cab doors (BM-21 Grad, M142 HIMARS, or any vehicle
/// whose `.geo.json` declares `door_left`/`door_right` bones).
#[must_use]
pub fn vehicle_has_cab_doors(spec_id: &str, catalog: &VehicleSpecCatalog) -> bool {
    if let Some(geo) = catalog.geo(spec_id) {
        return geo.find_bone("door_left").is_some()
            || geo.find_bone("door_right").is_some()
            || geo.find_bone("cab_door_left").is_some()
            || geo.find_bone("cab_door_right").is_some();
    }
    catalog
        .get(spec_id)
        .is_some_and(|s| s.chassis_kind == ChassisKind::Wheeled || s.cab_radio.is_some())
}

/// Returns `true` when `world_pos` lies on the vehicle's left (`door_left`, hull-local `X <= 0`) side.
#[must_use]
pub fn is_player_on_left_door_side(rec: &ClientVehicleRecord, world_pos: DVec3) -> bool {
    let hull_pos = DVec3::from_array(rec.smooth_pos());
    let inv_rot = vehicle_hull_quat(rec).inverse();
    let local = inv_rot * (world_pos - hull_pos).as_vec3();
    local.x <= 0.0
}

/// Returns `true` when a cab seat belongs to the left (`driver_main`) door rather than right door.
#[must_use]
pub fn is_left_cab_door_seat(spec: Option<&VehicleSpec>, seat_id: &str) -> bool {
    if let Some(seat) = spec.and_then(|s| find_seat(s, seat_id)) {
        return seat.seat_pos[0] >= 0.0;
    }
    seat_id != "commander_sight" && !seat_id.contains("passenger")
}

/// Returns `true` when exiting `seat_id` requires an open cab door (enclosed cab seat on an upright wheeled vehicle).
#[must_use]
pub fn seat_requires_open_cab_door(
    rec: &ClientVehicleRecord,
    spec: Option<&VehicleSpec>,
    seat_id: &str,
    catalog: &VehicleSpecCatalog,
) -> bool {
    if !vehicle_has_cab_doors(&rec.spec_id, catalog) || rec.smooth_roll_rad().abs() > 0.85 {
        return false;
    }
    match spec.and_then(|s| find_seat(s, seat_id)) {
        Some(seat) => seat.parent_bone == "cab" && seat.is_enclosed,
        None => true,
    }
}

#[derive(Clone, Copy)]
struct CabDoorGeomLocal {
    hinge_m: Vec3,
    live_tip_m: Vec3,
    bot_y_m: f32,
    top_y_m: f32,
}

fn cab_door_geom_local(
    rec: &ClientVehicleRecord,
    left: bool,
    catalog: &VehicleSpecCatalog,
) -> CabDoorGeomLocal {
    let spec = catalog.get(&rec.spec_id);
    let upm = spec
        .map(|s| s.units_per_meter)
        .filter(|u| u.is_finite() && *u > 0.0)
        .unwrap_or(16.0);
    let bone = catalog.geo(&rec.spec_id).and_then(|g| {
        if left {
            g.find_bone("door_left")
                .or_else(|| g.find_bone("cab_door_left"))
                .or_else(|| g.find_bone("door_l"))
        } else {
            g.find_bone("door_right")
                .or_else(|| g.find_bone("cab_door_right"))
                .or_else(|| g.find_bone("door_r"))
        }
    });
    let (hinge_m, leaf_len_m, bot_y_m, top_y_m) = if let Some(b) = bone {
        let hinge = Vec3::new(-b.pivot[0], b.pivot[1], b.pivot[2]) / upm;
        if let Some(c) = b.cubes.first() {
            let len = (c.size[2] / upm).clamp(0.70, 1.45);
            let bot = c.origin[1] / upm;
            let top = (c.origin[1] + c.size[1]) / upm;
            (hinge, len, bot, top)
        } else {
            (hinge, 0.95, hinge.y - 0.35, hinge.y + 0.35)
        }
    } else {
        let half = vehicle_hull_half_extents_m(spec);
        let side_sign = if left { -1.0 } else { 1.0 };
        let hinge = Vec3::new(side_sign * (half.x * 0.85), 1.70, -half.z * 0.55);
        (hinge, 0.95, 1.35, 2.05)
    };
    let door = if left { &rec.left_door } else { &rec.right_door };
    let angle_rad = door.angle_deg.clamp(0.0, CAB_DOOR_MAX_SWING_DEG).to_radians();
    let rot_y = Quat::from_rotation_y(if left { -angle_rad } else { angle_rad });
    let live_tip_m = hinge_m + rot_y * Vec3::new(0.0, 0.0, leaf_len_m);
    CabDoorGeomLocal {
        hinge_m,
        live_tip_m,
        bot_y_m,
        top_y_m,
    }
}

/// Distance in meters from an on-foot player's upper body (`feet + 1.25 m`) to the live cab door leaf.
#[must_use]
pub fn cab_door_distance_m(
    rec: &ClientVehicleRecord,
    left: bool,
    player_feet: DVec3,
    catalog: &VehicleSpecCatalog,
) -> f64 {
    let hull_pos = DVec3::from_array(rec.smooth_pos());
    let hull_rot = vehicle_hull_quat(rec);
    let geom = cab_door_geom_local(rec, left, catalog);
    let hinge_world = hull_pos + (hull_rot * geom.hinge_m).as_dvec3();
    let tip_world = hull_pos + (hull_rot * geom.live_tip_m).as_dvec3();
    let chest = player_feet + DVec3::Y * 1.25;
    let seg = tip_world - hinge_world;
    let len_sq = seg.length_squared();
    let t = if len_sq > 1e-6 {
        ((chest - hinge_world).dot(seg) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let closest = hinge_world + seg * t;
    chest.distance(closest)
}

/// Finds the nearest cab door (`(vehicle_id, is_left)`) within `CAB_DOOR_INTERACT_REACH_M` (`2.0 m`).
#[must_use]
pub fn find_nearest_cab_door(
    player_feet: DVec3,
    world_state: &Sector0ClientWorldState,
    catalog: &VehicleSpecCatalog,
) -> Option<(u32, bool)> {
    let mut best: Option<(u32, bool, f64)> = None;
    for (&vid, rec) in &world_state.vehicles {
        if rec.is_knocked_out() || !vehicle_has_cab_doors(&rec.spec_id, catalog) {
            continue;
        }
        let left_side = is_player_on_left_door_side(rec, player_feet);
        let dist = cab_door_distance_m(rec, left_side, player_feet, catalog);
        if dist <= CAB_DOOR_INTERACT_REACH_M && best.is_none_or(|(_, _, bd)| dist < bd) {
            best = Some((vid, left_side, dist));
        }
    }
    best.map(|(vid, is_left, _)| (vid, is_left))
}

/// Returns `true` when an on-foot player may board a cab-door vehicle (their side door is open,
/// or the opposite cab door is open and within reach).
#[must_use]
pub fn cab_boarding_door_open(
    rec: &ClientVehicleRecord,
    player_feet: DVec3,
    catalog: &VehicleSpecCatalog,
) -> bool {
    let left_side = is_player_on_left_door_side(rec, player_feet);
    let side_open = if left_side {
        rec.left_door.is_open()
    } else {
        rec.right_door.is_open()
    };
    if side_open {
        return true;
    }
    let other_left = !left_side;
    let other_open = if other_left {
        rec.left_door.is_open()
    } else {
        rec.right_door.is_open()
    };
    other_open && cab_door_distance_m(rec, other_left, player_feet, catalog) <= 2.2
}

/// Returns `true` when the cab door corresponding to `seat_id` is open for exiting.
#[must_use]
pub fn cab_exit_door_open(
    rec: &ClientVehicleRecord,
    spec: Option<&VehicleSpec>,
    seat_id: &str,
) -> bool {
    if let Some(seat) = spec.and_then(|s| find_seat(s, seat_id))
        && seat.seat_pos[0].abs() < 1e-3
    {
        return rec.left_door.is_open() || rec.right_door.is_open();
    }
    if is_left_cab_door_seat(spec, seat_id) {
        rec.left_door.is_open()
    } else {
        rec.right_door.is_open()
    }
}

fn sync_cab_doors_open_flag(rec: &mut ClientVehicleRecord) {
    rec.cab_doors_open = rec.left_door.is_open() || rec.right_door.is_open();
}

/// Toggles a single cab door (`left` vs `right`) with Java-parity opening/closing impulses.
/// Returns `true` when the door is commanded open, `false` when commanded closed.
pub fn toggle_cab_door(rec: &mut ClientVehicleRecord, left: bool) -> bool {
    let currently_open = if left {
        !rec.left_door.latched && !rec.left_door_closing
    } else {
        !rec.right_door.latched && !rec.right_door_closing
    };
    let next_open = !currently_open;
    set_cab_door_open(rec, left, next_open);
    next_open
}

/// Commands a single cab door open (unlatch + `190 deg/s` outward impulse) or closed (`-240 deg/s` inward slam).
pub fn set_cab_door_open(rec: &mut ClientVehicleRecord, left: bool, open: bool) {
    let (door, closing, open_assist) = if left {
        (
            &mut rec.left_door,
            &mut rec.left_door_closing,
            &mut rec.left_door_open_assist_s,
        )
    } else {
        (
            &mut rec.right_door,
            &mut rec.right_door_closing,
            &mut rec.right_door_open_assist_s,
        )
    };
    if open {
        door.latched = false;
        *closing = false;
        *open_assist = CAB_DOOR_OPEN_ASSIST_S;
        if door.angle_deg < CAB_DOOR_SLAM_ANGLE_DEG {
            door.angle_deg = CAB_DOOR_SLAM_ANGLE_DEG;
        }
        door.ang_vel_deg_s = door
            .ang_vel_deg_s
            .max(CAB_DOOR_OPEN_IMPULSE_DEG_S)
            .clamp(-CAB_DOOR_MAX_ANG_VEL_DEG_S, CAB_DOOR_MAX_ANG_VEL_DEG_S);
    } else if !door.latched {
        *open_assist = 0.0;
        if door.angle_deg <= CAB_DOOR_SLAM_ANGLE_DEG {
            door.angle_deg = 0.0;
            door.prev_angle_deg = 0.0;
            door.ang_vel_deg_s = 0.0;
            door.latched = true;
            *closing = false;
            rec.door_pending_slam_sound = true;
        } else {
            *closing = true;
            door.ang_vel_deg_s = door
                .ang_vel_deg_s
                .min(CAB_DOOR_CLOSE_IMPULSE_DEG_S)
                .clamp(-CAB_DOOR_MAX_ANG_VEL_DEG_S, CAB_DOOR_MAX_ANG_VEL_DEG_S);
        }
    }
    sync_cab_doors_open_flag(rec);
}

/// Gently nudges an open cab door wider when exiting the cab (matches Java `swingCabDoorForExit`).
pub fn swing_cab_door_for_exit(rec: &mut ClientVehicleRecord, left: bool) {
    let (door, closing) = if left {
        (&mut rec.left_door, &mut rec.left_door_closing)
    } else {
        (&mut rec.right_door, &mut rec.right_door_closing)
    };
    if door.latched {
        set_cab_door_open(rec, left, true);
        return;
    }
    *closing = false;
    if door.angle_deg < CAB_DOOR_MAX_SWING_DEG * 0.75 {
        door.ang_vel_deg_s = door
            .ang_vel_deg_s
            .max(126.0)
            .clamp(-CAB_DOOR_MAX_ANG_VEL_DEG_S, CAB_DOOR_MAX_ANG_VEL_DEG_S);
    }
    sync_cab_doors_open_flag(rec);
}

/// Applies an angular velocity impulse (`deg/s`) to an unlatched cab door (e.g., player body push).
pub fn apply_cab_door_impulse_deg_s(
    rec: &mut ClientVehicleRecord,
    left: bool,
    delta_omega_deg_s: f32,
) {
    if !delta_omega_deg_s.is_finite() || delta_omega_deg_s.abs() < 0.01 {
        return;
    }
    let (door, closing, open_assist) = if left {
        (
            &mut rec.left_door,
            &mut rec.left_door_closing,
            &mut rec.left_door_open_assist_s,
        )
    } else {
        (
            &mut rec.right_door,
            &mut rec.right_door_closing,
            &mut rec.right_door_open_assist_s,
        )
    };
    if door.latched {
        return;
    }
    *open_assist = 0.0;
    if delta_omega_deg_s > 0.0 {
        *closing = false;
    }
    door.ang_vel_deg_s = (door.ang_vel_deg_s + delta_omega_deg_s)
        .clamp(-CAB_DOOR_MAX_ANG_VEL_DEG_S, CAB_DOOR_MAX_ANG_VEL_DEG_S);
    sync_cab_doors_open_flag(rec);
}

#[allow(clippy::too_many_arguments)]
fn step_single_cab_door(
    door: &mut crate::protocol_bridge::CabDoorState,
    closing: &mut bool,
    open_assist: &mut f32,
    pending_slam: &mut bool,
    left: bool,
    dt: f32,
    ax: f32,
    az: f32,
    gx: f32,
    gz: f32,
    forward_speed_mps: f32,
    yaw_rate: f32,
) {
    let mut angle = door.angle_deg.clamp(0.0, CAB_DOOR_MAX_SWING_DEG).to_radians();
    let mut omega = door
        .ang_vel_deg_s
        .to_radians()
        .clamp(-CAB_DOOR_MAX_ANG_VEL_RAD_S, CAB_DOOR_MAX_ANG_VEL_RAD_S);
    let side_sign = if left { -1.0_f32 } else { 1.0_f32 };
    let sin_t = angle.sin();
    let cos_t = angle.cos();

    // Inertial (-a_hull) + gravity (+g_hull) projected onto door opening tangent (side_sign*cosT, 0, -sinT).
    let alpha_inertial = (-side_sign * ax * cos_t + az * sin_t) / CAB_DOOR_EFF_LENGTH_M;
    let alpha_gravity = (side_sign * gx * cos_t - gz * sin_t) / CAB_DOOR_EFF_LENGTH_M;
    let alpha_aero = -CAB_DOOR_AERO_COEFF
        * forward_speed_mps
        * forward_speed_mps.abs()
        * sin_t
        * sin_t.abs();
    let alpha_yaw_centrifugal = 0.12 * yaw_rate * yaw_rate * cos_t;
    let alpha_manual = if *closing {
        CAB_DOOR_CLOSE_PULL_ACCEL_RAD_S2
    } else if *open_assist > 0.0 {
        *open_assist = (*open_assist - dt).max(0.0);
        CAB_DOOR_OPEN_ASSIST_ACCEL_RAD_S2
    } else {
        0.0
    };

    let mut alpha = alpha_inertial
        + alpha_gravity
        + alpha_aero
        + alpha_yaw_centrifugal
        + alpha_manual
        - CAB_DOOR_DAMPING_PER_S * omega;
    if !alpha.is_finite() {
        alpha = 0.0;
    }
    omega = (omega + alpha * dt).clamp(-CAB_DOOR_MAX_ANG_VEL_RAD_S, CAB_DOOR_MAX_ANG_VEL_RAD_S);
    angle += omega * dt;

    if angle >= CAB_DOOR_MAX_SWING_RAD {
        angle = CAB_DOOR_MAX_SWING_RAD;
        *open_assist = 0.0;
        if omega > 0.0 {
            omega = -omega * CAB_DOOR_HINGE_RESTITUTION;
        }
    } else if angle <= CAB_DOOR_SLAM_ANGLE_RAD {
        if *closing || omega < CAB_DOOR_SLAM_VEL_RAD_S {
            door.angle_deg = 0.0;
            door.ang_vel_deg_s = 0.0;
            door.latched = true;
            *closing = false;
            *open_assist = 0.0;
            *pending_slam = true;
            return;
        } else if angle < 0.0 {
            angle = 0.0;
            omega = (-omega * 0.2).max(0.0);
        }
    } else if !*closing && *open_assist <= 0.0 && omega.abs() < 0.03 && alpha.abs() < 0.12 {
        omega = 0.0;
    }

    door.angle_deg = angle.to_degrees().clamp(0.0, CAB_DOOR_MAX_SWING_DEG);
    door.ang_vel_deg_s = omega.to_degrees();
}

/// Steps Java-parity pendulum door physics (`0..75 deg`) for a single vehicle.
/// Returns `true` if either door slammed shut and latched during this step.
pub fn step_cab_doors_for_vehicle(
    rec: &mut ClientVehicleRecord,
    dt_s: f32,
    now_ns: i64,
) -> bool {
    if !dt_s.is_finite() || dt_s <= 0.0 {
        return false;
    }
    if rec.left_door.latched {
        rec.left_door.prev_angle_deg = 0.0;
        rec.left_door.angle_deg = 0.0;
        rec.left_door.ang_vel_deg_s = 0.0;
    } else {
        rec.left_door.prev_angle_deg = rec.left_door.angle_deg;
    }
    if rec.right_door.latched {
        rec.right_door.prev_angle_deg = 0.0;
        rec.right_door.angle_deg = 0.0;
        rec.right_door.ang_vel_deg_s = 0.0;
    } else {
        rec.right_door.prev_angle_deg = rec.right_door.angle_deg;
    }
    if rec.left_door.latched && rec.right_door.latched {
        rec.cab_doors_open = false;
        return std::mem::take(&mut rec.door_pending_slam_sound);
    }

    let total_dt = dt_s.min(CAB_DOOR_MAX_STEP_S);
    if rec.last_state_arrival_ns > 0
        && now_ns.saturating_sub(rec.last_state_arrival_ns) > 150_000_000
    {
        let decay = (-8.0 * total_dt).exp();
        for c in &mut rec.chassis_accel_world {
            *c *= decay;
        }
        rec.chassis_yaw_rate_rad_s *= decay;
    }

    let inv_rot = vehicle_hull_quat(rec).inverse();
    let accel_hull = inv_rot * Vec3::from_array(rec.chassis_accel_world);
    let ax = if accel_hull.x.is_finite() {
        accel_hull
            .x
            .clamp(-CAB_DOOR_MAX_CHASSIS_ACCEL_MPS2, CAB_DOOR_MAX_CHASSIS_ACCEL_MPS2)
    } else {
        0.0
    };
    let az = if accel_hull.z.is_finite() {
        accel_hull
            .z
            .clamp(-CAB_DOOR_MAX_CHASSIS_ACCEL_MPS2, CAB_DOOR_MAX_CHASSIS_ACCEL_MPS2)
    } else {
        0.0
    };
    let grav_hull = inv_rot * Vec3::new(0.0, -CAB_DOOR_GRAVITY_MPS2, 0.0);
    let gx = if grav_hull.x.is_finite() { grav_hull.x } else { 0.0 };
    let gz = if grav_hull.z.is_finite() { grav_hull.z } else { 0.0 };
    let vel_w = Vec3::from_array(rec.vel);
    let vel_hull = inv_rot * if vel_w.is_finite() { vel_w } else { Vec3::ZERO };
    let forward_speed_mps = if vel_hull.z.is_finite() { -vel_hull.z } else { 0.0 };
    let yaw_rate = if rec.chassis_yaw_rate_rad_s.is_finite() {
        rec.chassis_yaw_rate_rad_s
    } else {
        0.0
    };

    let substeps = ((total_dt / CAB_DOOR_MAX_SUBSTEP_S).ceil() as u32).max(1);
    let h = total_dt / substeps as f32;
    for _ in 0..substeps {
        if !rec.left_door.latched {
            step_single_cab_door(
                &mut rec.left_door,
                &mut rec.left_door_closing,
                &mut rec.left_door_open_assist_s,
                &mut rec.door_pending_slam_sound,
                true,
                h,
                ax,
                az,
                gx,
                gz,
                forward_speed_mps,
                yaw_rate,
            );
        }
        if !rec.right_door.latched {
            step_single_cab_door(
                &mut rec.right_door,
                &mut rec.right_door_closing,
                &mut rec.right_door_open_assist_s,
                &mut rec.door_pending_slam_sound,
                false,
                h,
                ax,
                az,
                gx,
                gz,
                forward_speed_mps,
                yaw_rate,
            );
        }
    }
    sync_cab_doors_open_flag(rec);
    std::mem::take(&mut rec.door_pending_slam_sound)
}

/// Applies gentle angular velocity nudges to unlatched open cab doors when an on-foot player brushes past them.
pub fn apply_body_push_to_cab_doors(
    rec: &mut ClientVehicleRecord,
    catalog: &VehicleSpecCatalog,
    player_feet: DVec3,
    player_move: Vec3,
) {
    if (rec.left_door.latched && rec.right_door.latched)
        || rec.is_knocked_out()
        || !vehicle_has_cab_doors(&rec.spec_id, catalog)
    {
        return;
    }
    let hull_pos = DVec3::from_array(rec.smooth_pos());
    if player_feet.distance_squared(hull_pos) > 64.0 {
        return;
    }
    let hull_rot = vehicle_hull_quat(rec);
    let hull_up = (hull_rot * Vec3::Y).normalize_or(Vec3::Y);
    let foot_y = player_feet.y as f32;
    let head_y = foot_y + 1.8;

    for left in [true, false] {
        let latched = if left {
            rec.left_door.latched
        } else {
            rec.right_door.latched
        };
        if latched {
            continue;
        }
        let geom = cab_door_geom_local(rec, left, catalog);
        let hinge_w = hull_pos + (hull_rot * geom.hinge_m).as_dvec3();
        let tip_w = hull_pos + (hull_rot * geom.live_tip_m).as_dvec3();
        let door_bot_y = hull_pos.y as f32 + geom.bot_y_m;
        let door_top_y = hull_pos.y as f32 + geom.top_y_m;
        if foot_y >= door_top_y + 0.15 || head_y <= door_bot_y - 0.15 {
            continue;
        }
        // Horizontal closest point on the door leaf segment.
        let sx = tip_w.x - hinge_w.x;
        let sz = tip_w.z - hinge_w.z;
        let seg_len_sq = sx * sx + sz * sz;
        if seg_len_sq < 1e-4 {
            continue;
        }
        let t = (((player_feet.x - hinge_w.x) * sx + (player_feet.z - hinge_w.z) * sz)
            / seg_len_sq)
            .clamp(0.15, 1.0);
        let cx = hinge_w.x + sx * t;
        let cz = hinge_w.z + sz * t;
        let dx = cx - player_feet.x;
        let dz = cz - player_feet.z;
        let horiz_dist = dx.hypot(dz);
        if horiz_dist > 0.55 {
            continue;
        }
        let lever = Vec3::new((cx - hinge_w.x) as f32, 0.0, (cz - hinge_w.z) as f32);
        let move_h = player_move.x.hypot(player_move.z);
        let (push_vec, gain) = if move_h > 1e-4 {
            (Vec3::new(player_move.x, 0.0, player_move.z), 14.0_f32)
        } else if horiz_dist > 1e-4 {
            (
                Vec3::new((dx / horiz_dist) as f32 * 0.06, 0.0, (dz / horiz_dist) as f32 * 0.06),
                7.0_f32,
            )
        } else {
            continue;
        };
        let side_sign = if left { -1.0_f32 } else { 1.0_f32 };
        let tau_open = side_sign * lever.cross(push_vec).dot(hull_up);
        let impulse_rad_s = (tau_open * gain).clamp(-3.2, 3.2);
        if impulse_rad_s.abs() > 0.05 {
            apply_cab_door_impulse_deg_s(rec, left, impulse_rad_s.to_degrees());
        }
    }
}

#[must_use]
pub fn mc_look_dir(yaw_deg: f32, pitch_deg: f32) -> Vec3 {
    Vec3::from_array(look_direction(yaw_deg, pitch_deg).to_array())
}

/// Finds the closest boardable vehicle matching server `SEAT_ENTER_OBB_REACH_M` & forward cone.
#[must_use]
pub fn find_boardable_vehicle(
    player_pos: DVec3,
    look_dir: Vec3,
    world_state: &Sector0ClientWorldState,
    catalog: &VehicleSpecCatalog,
) -> Option<u32> {
    let eye = player_pos + DVec3::Y * 1.62;
    let look = look_dir.normalize_or_zero();
    let mut best: Option<(u32, f64)> = None;

    for (&vid, rec) in &world_state.vehicles {
        if rec.is_knocked_out() {
            continue;
        }
        let half = vehicle_hull_half_extents_m(catalog.get(&rec.spec_id));
        let rot = vehicle_hull_quat(rec);
        let inv_rot = rot.inverse();
        let vpos = DVec3::from_array(rec.pos);
        let p_local = inv_rot * (player_pos - vpos).as_vec3();
        let obb_min = Vec3::new(-half.x, 0.0, -half.z);
        let obb_max = Vec3::new(half.x, 2.4, half.z);
        let closest_local = p_local.clamp(obb_min, obb_max);
        let surface_dist = f64::from((p_local - closest_local).length());
        if surface_dist > ENTER_SURFACE_REACH_M {
            continue;
        }

        let eye_local = inv_rot * (eye - vpos).as_vec3();
        let nearest_world = vpos + (rot * eye_local.clamp(obb_min, obb_max)).as_dvec3();
        let to_target = (nearest_world - eye).as_vec3().normalize_or_zero();
        if look.dot(to_target) < 0.45 && surface_dist > 1.2 {
            continue;
        }

        if best.is_none_or(|(_, d)| surface_dist < d) {
            best = Some((vid, surface_dist));
        }
    }
    best.map(|(id, _)| id)
}

/// Picks the preferred unoccupied seat when boarding (`shift_held` prefers `RcwsMg`).
#[must_use]
pub fn pick_entry_seat(
    vehicle_id: u32,
    spec_id: &str,
    shift_held: bool,
    world_state: &Sector0ClientWorldState,
    catalog: &VehicleSpecCatalog,
) -> Option<String> {
    let order = catalog.seat_order(spec_id);
    let spec = catalog.get(spec_id);
    let preferred_role = if shift_held {
        SeatRole::RcwsMg
    } else {
        SeatRole::DriverMain
    };

    if let Some(spec) = spec
        && let Some(seat) = spec.seats.iter().find(|s| {
            s.role == preferred_role && world_state.seat_occupant(vehicle_id, &s.id).is_none()
        })
    {
        return Some(seat.id.clone());
    }
    order
        .into_iter()
        .find(|seat_id| world_state.seat_occupant(vehicle_id, seat_id).is_none())
        .map(str::to_owned)
}

/// Picks the next unoccupied seat in `step` (`-1` or `+1`) order without exiting the vehicle.
#[must_use]
pub fn pick_next_seat(
    vehicle_id: u32,
    spec_id: &str,
    current_seat_id: &str,
    step: i32,
    world_state: &Sector0ClientWorldState,
    catalog: &VehicleSpecCatalog,
) -> Option<String> {
    let order = catalog.seat_order(spec_id);
    let len = order.len();
    if len <= 1 {
        return None;
    }
    let cur = order
        .iter()
        .position(|s| *s == current_seat_id)
        .unwrap_or(0);
    for offset in 1..len {
        let idx = if step >= 0 {
            (cur + offset) % len
        } else {
            (cur + len - offset) % len
        };
        let cand = order[idx];
        if world_state.seat_occupant(vehicle_id, cand).is_none() {
            return Some(cand.to_owned());
        }
    }
    None
}

/// Sends a `ServerboundMovePlayerRot` packet so the server immediately knows the player's
/// current look angles before validating `SeatAction(Enter)` look-cone checks.
pub fn sync_player_look_to_server(conn: &mut ClientConnection, yaw_deg: f32, pitch_deg: f32) {
    if !yaw_deg.is_finite() || !pitch_deg.is_finite() {
        return;
    }
    let rot = Rotation::new(yaw_deg, pitch_deg.clamp(-90.0, 90.0));
    let _ = conn.write_packet_fallible(&ServerboundMovePlayerRot {
        look: rot.into(),
        flags: MoveFlags::new().with_on_ground(true),
    });
}

/// Sends a `SeatActionMsg` (Enter / SwitchSeat / Exit) and updates optimistic local seat state.
#[allow(clippy::too_many_arguments)]
pub fn send_seat_action(
    conn: &mut ClientConnection,
    ctrl: &mut VehicleControlState,
    world_state: &Sector0ClientWorldState,
    catalog: &VehicleSpecCatalog,
    kind: SeatActionKind,
    vehicle_id: u32,
    seat_id: String,
    _sound_requests: &mut MessageWriter<PlaySoundRequest>,
) -> Result<(), String> {
    if kind == SeatActionKind::Enter {
        sync_player_look_to_server(conn, ctrl.view_yaw_deg, ctrl.view_pitch_deg);
    }
    let msg = ClientMessage::SeatAction(SeatActionMsg {
        kind,
        vehicle_id,
        seat_id: seat_id.clone(),
    });
    send_sector0_client_message(conn, &msg)?;
    let spec = world_state
        .vehicles
        .get(&vehicle_id)
        .and_then(|r| catalog.get(&r.spec_id));
    match kind {
        SeatActionKind::Enter => {
            ctrl.seated_vehicle_id = Some(vehicle_id);
            ctrl.seated_seat_id = Some(seat_id);
            ctrl.pending_confirm_timer_s = 0.75;
            ctrl.camera_mode = VehicleCameraMode::ThirdPersonBack;
            ctrl.suspended_cab = None;
            ctrl.first_person_optics = false;
            ctrl.sensor_mode = OpticsMode::None;
            ctrl.zoom_index = 0;
            ctrl.repair_requested = false;
            if let Some(rec) = world_state.vehicles.get(&vehicle_id) {
                ctrl.seed_toggles_from_vehicle(rec);
                let aim_fwd = vehicle_hull_quat(rec) * Vec3::NEG_Z;
                let p = DVec3::from_array(rec.pos) + DVec3::Y * 2.2 + aim_fwd.as_dvec3() * 400.0;
                ctrl.last_aim_world = [p.x as f32, p.y as f32, p.z as f32];
            }
            ctrl.sanitize_for_seat(spec);
        }
        SeatActionKind::SwitchSeat => {
            ctrl.seated_vehicle_id = Some(vehicle_id);
            ctrl.seated_seat_id = Some(seat_id.clone());
            ctrl.pending_confirm_timer_s = 0.75;
            ctrl.zoom_index = 0;
            ctrl.gunner_lead_yaw_deg = 0.0;
            ctrl.gunner_lead_pitch_deg = 0.0;
            ctrl.sanitize_for_seat(spec);
            if ctrl.first_person_optics
                && let Some(rec) = world_state.vehicles.get(&vehicle_id)
            {
                let turret_pivot = catalog.turret_pivot_local_m(&rec.spec_id);
                let (_, bore_dir, coupled) = crate::vehicle::camera::vehicle_boresight_pose_with_pivot(
                    rec,
                    spec,
                    catalog.geo(&rec.spec_id),
                    &seat_id,
                    ctrl.hunter_killer_active,
                    turret_pivot,
                );
                if coupled {
                    let (by, bp) = crate::vehicle::camera::dir_to_mc_yaw_pitch(bore_dir);
                    ctrl.view_yaw_deg = by;
                    ctrl.view_pitch_deg = bp;
                }
            }
        }
        SeatActionKind::Exit => {
            ctrl.unseat_and_reset();
            // Hold unseated optimistic state briefly until server broadcasts cleared SeatOccupancy.
            ctrl.pending_confirm_timer_s = 0.75;
        }
    }
    Ok(())
}

/// Raycasts through loaded `ColumnStore` solid blocks up to `max_dist_m`.
/// Uses fine `0.15 m` stepping for near camera anti-clipping (`<= 24 m`) and `0.5 m` for long aim rays.
pub fn raycast_solid_voxels(
    origin: DVec3,
    dir: Vec3,
    max_dist_m: f32,
    columns: &ColumnStore,
    blocks: &Blocks,
) -> Option<DVec3> {
    let d = dir.normalize_or_zero();
    if d.length_squared() < 1e-6 {
        return None;
    }
    let step = if max_dist_m <= 24.0 { 0.15_f32 } else { 0.5_f32 };
    let mut t = step;
    while t <= max_dist_m {
        let p = origin + (d * t).as_dvec3();
        let bp = BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
        if columns.block(bp).is_ok_and(|state_id| {
            let state = blocks.state(state_id);
            let flags = state.flags;
            let name = blocks.owner(state_id).map_or("", |e| e.identifier.path());
            !flags.contains(BlockStateFlags::IS_AIR)
                && !matches!(name, "water" | "lava")
                && (flags.contains(BlockStateFlags::IS_SOLID_RENDER)
                    || (!blocks.shape(state.collision_shape).is_empty()
                        && !crate::infantry::world_interact::is_foliage_block_name(name)))
        }) {
            return Some(p);
        }
        t += step;
    }
    None
}

/// Raycasts enemy alive vehicles' posed armor/exterior surfaces, returning the nearest world hit.
pub fn raycast_enemy_vehicles(
    origin: DVec3,
    dir: Vec3,
    max_dist_m: f32,
    exclude_vehicle_id: u32,
    vehicles: &std::collections::HashMap<u32, ClientVehicleRecord>,
    catalog: &VehicleSpecCatalog,
) -> Option<DVec3> {
    let d = dir.normalize_or_zero();
    if d.length_squared() < 1e-6 {
        return None;
    }
    let dir_d = d.as_dvec3();
    let mut best_t = max_dist_m;
    let mut best_pos: Option<DVec3> = None;

    for (&vid, other) in vehicles {
        if vid == exclude_vehicle_id || other.is_knocked_out() {
            continue;
        }
        let hull_pos = DVec3::from_array(other.smooth_pos());
        let center = hull_pos + DVec3::Y * 1.5;
        let to_c = center - origin;
        let proj = to_c.dot(dir_d);
        if proj < -7.5 || proj > f64::from(best_t) + 7.5 {
            continue;
        }
        let perp_sq = to_c.length_squared() - proj * proj;
        if perp_sq > 7.5 * 7.5 {
            continue;
        }
        let (Some(spec), Some(geo)) = (catalog.get(&other.spec_id), catalog.geo(&other.spec_id))
        else {
            continue;
        };
        let bones = vehicle_bone_transforms(other, spec, geo);
        if let Some((hit_t, _)) =
            sector0_ballistics::first_vehicle_surface_hit(spec, &bones, origin, dir_d)
            && hit_t >= 0.0
            && hit_t < best_t
        {
            best_t = hit_t;
            best_pos = Some(origin + dir_d * f64::from(hit_t));
        }
    }
    best_pos
}

/// Computes `aim_world` matching `Sector0Keybinds.computeAimWorld` (1P boresight / 3P parallax blend).
pub fn compute_aim_world(
    rec: &ClientVehicleRecord,
    ctrl: &VehicleControlState,
    columns: Option<&ColumnStore>,
    blocks: Option<&Blocks>,
) -> [f32; 3] {
    compute_aim_world_with_targets(rec, ctrl, columns, blocks, None, None)
}

/// Computes `aim_world` including enemy vehicle armor surfaces in 3P parallax aiming so aiming at a
/// tank converges on its hull/turret rather than shooting through into the ground behind it.
pub fn compute_aim_world_with_targets(
    rec: &ClientVehicleRecord,
    ctrl: &VehicleControlState,
    columns: Option<&ColumnStore>,
    blocks: Option<&Blocks>,
    vehicles: Option<&std::collections::HashMap<u32, ClientVehicleRecord>>,
    catalog: Option<&VehicleSpecCatalog>,
) -> [f32; 3] {
    let dir = mc_look_dir(ctrl.view_yaw_deg, ctrl.view_pitch_deg).normalize_or_zero();
    let dir = if dir.length_squared() > 1e-6 {
        dir
    } else {
        Vec3::NEG_Z
    };
    let hull_pos = DVec3::from_array(rec.smooth_pos());
    let hull_rot = vehicle_hull_quat(rec);
    let turret_pivot_local = if ctrl.first_person_optics {
        catalog
            .map(|cat| cat.turret_pivot_local_m(&rec.spec_id))
            .unwrap_or(Vec3::new(0.0, 2.25, 0.0))
    } else {
        Vec3::new(0.0, 2.25, 0.0)
    };
    let turret_pivot = hull_pos + (hull_rot * turret_pivot_local).as_dvec3();

    if ctrl.first_person_optics {
        let end = turret_pivot + (dir * MAX_AIM_DISTANCE_M).as_dvec3();
        return [end.x as f32, end.y as f32, end.z as f32];
    }

    let ray_origin = if ctrl.last_camera_world_pos.is_finite()
        && ctrl.last_camera_world_pos.distance_squared(hull_pos) < 400.0
    {
        ctrl.last_camera_world_pos
    } else {
        ctrl.damped_orbit_pivot
            .unwrap_or_else(|| hull_pos + (hull_rot * Vec3::new(0.0, 3.35, 0.0)).as_dvec3())
    };
    let start_offset = (ray_origin.distance(hull_pos) as f32 + 1.5).clamp(1.5, 16.0);
    let ray_start = ray_origin + (dir * start_offset).as_dvec3();
    let voxel_hit = if let (Some(cols), Some(blks)) = (columns, blocks) {
        raycast_solid_voxels(ray_start, dir, 400.0, cols, blks)
    } else {
        None
    };
    let max_veh_dist = voxel_hit
        .map(|p| p.distance(ray_start) as f32)
        .unwrap_or(400.0);
    let veh_hit = if let (Some(vehs), Some(cat)) = (vehicles, catalog) {
        raycast_enemy_vehicles(ray_start, dir, max_veh_dist, rec.vehicle_id, vehs, cat)
    } else {
        None
    };
    let hit = veh_hit.or(voxel_hit);

    let aim_dir = if let Some(hit_pos) = hit {
        let delta = (hit_pos - turret_pivot).as_vec3();
        let horiz = delta.x.hypot(delta.z);
        let hit_dir = delta.normalize_or_zero();
        if hit_dir.length_squared() < 1e-6 || horiz <= THIRD_PERSON_PARALLAX_NEAR_M {
            dir
        } else if horiz >= THIRD_PERSON_PARALLAX_FAR_M {
            hit_dir
        } else {
            let u = ((horiz - THIRD_PERSON_PARALLAX_NEAR_M)
                / (THIRD_PERSON_PARALLAX_FAR_M - THIRD_PERSON_PARALLAX_NEAR_M))
                .clamp(0.0, 1.0);
            let s = u * u * (3.0 - 2.0 * u);
            dir.lerp(hit_dir, s).normalize_or_zero()
        }
    } else {
        dir
    };
    let end = turret_pivot + (aim_dir * MAX_AIM_DISTANCE_M).as_dvec3();
    [end.x as f32, end.y as f32, end.z as f32]
}

/// Reconciles local seat state with authoritative server `SeatOccupancy` & vehicle lifecycle,
/// and steps client-side cab door pendulum physics + on-foot body push nudges.
#[allow(clippy::too_many_arguments)]
pub fn reconcile_seat_state(
    time: Res<Time>,
    mut ended: MessageReader<ConnectionEnded>,
    mut ctrl: ResMut<VehicleControlState>,
    mut world_state: ResMut<Sector0ClientWorldState>,
    catalog: Res<VehicleSpecCatalog>,
    joined: Query<&JoinedGame>,
    player_q: Query<&PhysicsTransform, With<Player>>,
    mut prev_player_feet: Local<Option<DVec3>>,
    mut prev_repairing: Local<Option<(u32, bool)>>,
    mut sound_requests: MessageWriter<PlaySoundRequest>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.25);
    if ctrl.pending_confirm_timer_s > 0.0 {
        ctrl.pending_confirm_timer_s = (ctrl.pending_confirm_timer_s - dt).max(0.0);
    }
    ctrl.optic_recoil_kick_rad *= (-8.5 * dt).exp();
    ctrl.optic_smoke_veil_s = (ctrl.optic_smoke_veil_s - dt).max(0.0);
    ctrl.camera_shake_trauma = (ctrl.camera_shake_trauma - dt * 1.8).max(0.0);
    ctrl.shake_time_s += dt;

    let on_foot_pose = if ctrl.seated_vehicle_id.is_none() {
        player_q
            .iter()
            .next()
            .map(|ptf| DVec3::new(ptf.translation.x, ptf.translation.y, ptf.translation.z))
    } else {
        None
    };
    let player_move = match (on_foot_pose, *prev_player_feet) {
        (Some(cur), Some(prev)) => {
            let delta = (cur - prev).as_vec3();
            if delta.is_finite() && delta.length_squared() < 4.0 {
                delta
            } else {
                Vec3::ZERO
            }
        }
        _ => Vec3::ZERO,
    };
    *prev_player_feet = on_foot_pose;

    let now_ns = monotonic_now_ns();
    for rec in world_state.vehicles.values_mut() {
        if let Some(feet) = on_foot_pose {
            apply_body_push_to_cab_doors(rec, &catalog, feet, player_move);
        }
        if step_cab_doors_for_vehicle(rec, dt, now_ns) {
            sound_requests.write(PlaySoundRequest {
                relative_path: "abrams/hatch_clank.ogg".to_owned(),
            });
        }
    }

    let disconnected = ended.read().next().is_some();
    let local_player_id = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());
    if disconnected || local_player_id.is_none() {
        if ctrl.is_seated() || ctrl.repair_requested || ctrl.pending_confirm_timer_s > 0.0 {
            ctrl.unseat_and_reset();
        }
        *prev_repairing = None;
        return;
    }
    let Some(local_player_id) = local_player_id else {
        return;
    };

    let auth = world_state
        .find_player_seat(local_player_id)
        .filter(|(vid, _)| {
            world_state
                .vehicles
                .get(vid)
                .is_some_and(|rec| !rec.is_knocked_out())
        });

    let optimistic_matches_auth = match (
        &auth,
        ctrl.seated_vehicle_id,
        ctrl.seated_seat_id.as_deref(),
    ) {
        (Some((av, as_id)), Some(ov), Some(os_id)) => *av == ov && as_id == os_id,
        (None, None, None) => true,
        _ => false,
    };

    if optimistic_matches_auth {
        ctrl.pending_confirm_timer_s = 0.0;
    } else if ctrl.pending_confirm_timer_s <= 0.0 {
        match auth {
            Some((auth_vid, auth_seat)) => {
                ctrl.seated_vehicle_id = Some(auth_vid);
                ctrl.seated_seat_id = Some(auth_seat);
                if let Some(rec) = world_state.vehicles.get(&auth_vid) {
                    ctrl.seed_toggles_from_vehicle(rec);
                    ctrl.sanitize_for_seat(catalog.get(&rec.spec_id));
                }
            }
            None => {
                if ctrl.seated_vehicle_id.is_some() {
                    ctrl.unseat_and_reset();
                }
            }
        }
    }

    if let Some(vid) = ctrl.seated_vehicle_id {
        match world_state.vehicles.get(&vid) {
            None => {
                ctrl.unseat_and_reset();
                *prev_repairing = None;
            }
            Some(rec) if rec.is_knocked_out() => {
                ctrl.unseat_and_reset();
                *prev_repairing = None;
            }
            Some(rec) => {
                let repairing_now = (rec.flags & FLAG_REPAIRING) != 0;
                if let Some((prev_vid, true)) = *prev_repairing
                    && prev_vid == vid
                    && !repairing_now
                {
                    ctrl.repair_requested = false;
                }
                *prev_repairing = Some((vid, repairing_now));
                let mg_sum: u32 = rec.mg_mag_ammo.iter().map(|&m| u32::from(m)).sum();
                let roll = rec.smooth_roll_rad();
                let pitch = rec.smooth_pitch_rad();
                let reload_locked = ctrl.sight_dynamics.sync_and_step(
                    vid,
                    dt,
                    rec.main_recoil_elapsed_s,
                    mg_sum,
                    rec.reload_progress,
                    roll,
                    pitch,
                );
                if reload_locked {
                    sound_requests.write(PlaySoundRequest {
                        relative_path: "abrams/reload_lock.ogg".to_owned(),
                    });
                }
            }
        }
    } else {
        *prev_repairing = None;
        ctrl.sight_dynamics.reset();
    }
}

/// Handles server combat events that drive camera shake & optic recoil kick.
pub fn handle_vehicle_feedback_events(
    mut events: MessageReader<Sector0ServerEvent>,
    mut ctrl: ResMut<VehicleControlState>,
    world_state: Res<Sector0ClientWorldState>,
) {
    let seated_vid = ctrl.seated_vehicle_id;
    let listener_pos = seated_vid
        .and_then(|vid| world_state.vehicles.get(&vid))
        .map(|v| DVec3::from_array(v.pos));

    for ev in events.read() {
        match &ev.message {
            ServerMessage::ProjectileSpawn(proj) => {
                if seated_vid == Some(proj.owner_vehicle_id) {
                    if proj.caliber_mm >= 40.0 {
                        ctrl.optic_recoil_kick_rad = 0.032;
                        ctrl.optic_smoke_veil_s = 0.75;
                        ctrl.camera_shake_trauma = (ctrl.camera_shake_trauma + 0.55).min(1.0);
                        if ctrl.sight_dynamics.shot_age_s > 0.04 {
                            ctrl.sight_dynamics.trigger_main_shot();
                        }
                    } else {
                        // Subtle coax / RCWS MG vibration & optic micro-kick.
                        ctrl.optic_recoil_kick_rad = ctrl.optic_recoil_kick_rad.max(0.0022);
                        ctrl.camera_shake_trauma = (ctrl.camera_shake_trauma + 0.075).min(0.45);
                        if ctrl.sight_dynamics.can_trigger_mg_shot() {
                            ctrl.sight_dynamics.trigger_mg_shot();
                        }
                    }
                }
            }
            ServerMessage::BlastWaveEvent(blast) => {
                if let Some(lp) = listener_pos {
                    let dist = lp.distance(DVec3::from_array(blast.origin)) as f32;
                    let radius = (blast.tnt_eq_kg.max(0.5) * 4.0).clamp(8.0, 90.0);
                    if dist < radius {
                        let falloff = (1.0 - dist / radius).clamp(0.0, 1.0);
                        ctrl.camera_shake_trauma =
                            (ctrl.camera_shake_trauma + 0.75 * falloff).min(1.0);
                    }
                }
            }
            ServerMessage::VehicleCue(cue)
                if seated_vid == Some(cue.vehicle_id)
                    && cue.kind == VehicleCueKind::CrewVoice(CrewVoiceKind::RepairDone) =>
            {
                ctrl.repair_requested = false;
            }
            ServerMessage::VehicleCue(cue)
                if seated_vid == Some(cue.vehicle_id)
                    && matches!(
                        cue.kind,
                        VehicleCueKind::ConcussionNonPen | VehicleCueKind::EraDetonate
                    ) =>
            {
                ctrl.camera_shake_trauma = (ctrl.camera_shake_trauma + 0.65).min(1.0);
            }
            _ => {}
        }
    }
}

/// Reads vehicle keybinds, mouse look (with 1P optic zoom sensitivity), wheel zoom, and boarding/seat switching.
#[allow(clippy::too_many_arguments)]
pub fn poll_vehicle_controls(
    mut keys: ResMut<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    mouse_motion: Res<AccumulatedMouseMotion>,
    mut wheel: MessageReader<MouseWheel>,
    (screens, screen_state): (Option<Res<ScreenStack>>, Option<Res<Screen>>),
    cursor: Query<&CursorOptions, With<PrimaryWindow>>,
    (columns, blocks): (Option<Res<ColumnStore>>, Option<Res<Blocks>>),
    mut player_q: Query<&mut PhysicsTransform, With<Player>>,
    mut connections: Query<&mut ClientConnection>,
    mut world_state: ResMut<Sector0ClientWorldState>,
    catalog: Res<VehicleSpecCatalog>,
    mut ctrl: ResMut<VehicleControlState>,
    tactical: TacticalInputGuard,
    mut inf: Option<ResMut<InfantryControlState>>,
    mut sound_requests: MessageWriter<PlaySoundRequest>,
) {
    let screen_open = screens.as_ref().is_some_and(|s| !s.is_empty())
        || screen_state.as_deref().is_some_and(|s| *s != Screen::None);
    let cursor_grabbed = cursor
        .iter()
        .next()
        .is_some_and(|c| c.grab_mode != CursorGrabMode::None);
    if screen_open || !cursor_grabbed || tactical.captures_input() {
        ctrl.free_look_active = false;
        wheel.clear();
        return;
    }

    let Some(mut conn) = connections.iter_mut().next() else {
        ctrl.free_look_active = false;
        wheel.clear();
        return;
    };

    // On-foot `[F]` toggles ONLY the nearest cab door within 2.0 m (SwapHands is suppressed in world_interact).
    if !ctrl.is_seated()
        && keys.just_pressed(KeyCode::KeyF)
        && let Some(ptf) = player_q.iter().next()
    {
        let ppos = DVec3::new(ptf.translation.x, ptf.translation.y, ptf.translation.z);
        if let Some((target_vid, is_left)) = find_nearest_cab_door(ppos, &world_state, &catalog)
            && let Some(rec_mut) = world_state.vehicles.get_mut(&target_vid)
        {
            toggle_cab_door(rec_mut, is_left);
            sound_requests.write(PlaySoundRequest {
                relative_path: "abrams/hatch_clank.ogg".to_owned(),
            });
            keys.clear_just_pressed(KeyCode::KeyF);
            wheel.clear();
            return;
        }
    }

    // Boarding / Exit (`E`, plus `RMB` to board an open cab door). Consume `KeyE` only when a
    // vehicle action triggers so pressing `E` on foot in open space opens the 36-slot inventory.
    let pressed_e = keys.just_pressed(KeyCode::KeyE);
    let pressed_rmb_on_foot = !ctrl.is_seated() && buttons.just_pressed(MouseButton::Right);
    if pressed_e || pressed_rmb_on_foot {
        if pressed_e
            && let (Some(vid), Some(seat_id)) = (ctrl.seated_vehicle_id, ctrl.seated_seat_id.clone())
        {
            let exit_blocked = world_state.vehicles.get(&vid).is_some_and(|rec| {
                let spec = catalog.get(&rec.spec_id);
                seat_requires_open_cab_door(rec, spec, &seat_id, &catalog)
                    && !cab_exit_door_open(rec, spec, &seat_id)
            });
            if exit_blocked {
                if let Some(ref mut inf_state) = inf {
                    inf_state.push_toast(
                        CAB_DOOR_CLOSED_TOAST,
                        [0.98, 0.78, 0.30, 1.0],
                        ToastKind::Warning,
                        ToastIcon::Warning,
                    );
                }
                keys.clear_just_pressed(KeyCode::KeyE);
                wheel.clear();
                return;
            }
            if let Some(rec_mut) = world_state.vehicles.get_mut(&vid) {
                let spec = catalog.get(&rec_mut.spec_id);
                if seat_requires_open_cab_door(rec_mut, spec, &seat_id, &catalog) {
                    let left_door = is_left_cab_door_seat(spec, &seat_id);
                    swing_cab_door_for_exit(rec_mut, left_door);
                }
            }
            let exit_yaw = ctrl.view_yaw_deg;
            let exit_pitch = ctrl.view_pitch_deg;
            let _ = send_seat_action(
                &mut conn,
                &mut ctrl,
                &world_state,
                &catalog,
                SeatActionKind::Exit,
                vid,
                seat_id,
                &mut sound_requests,
            );
            if let Some(mut ptf) = player_q.iter_mut().next() {
                ptf.rotation = Rotation::new(exit_yaw, exit_pitch.clamp(-89.0, 89.0));
            }
            keys.clear_just_pressed(KeyCode::KeyE);
            wheel.clear();
            return;
        } else if !ctrl.is_seated() && let Some(ptf) = player_q.iter().next() {
            let ppos = DVec3::new(ptf.translation.x, ptf.translation.y, ptf.translation.z);
            let look = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch());
            if let Some(target_vid) = find_boardable_vehicle(ppos, look, &world_state, &catalog)
                && let Some((spec_id, has_doors, door_open, left_side)) =
                    world_state.vehicles.get(&target_vid).map(|rec| {
                        let hd = vehicle_has_cab_doors(&rec.spec_id, &catalog);
                        let open = !hd || cab_boarding_door_open(rec, ppos, &catalog);
                        let ls = is_player_on_left_door_side(rec, ppos);
                        (rec.spec_id.clone(), hd, open, ls)
                    })
            {
                let near_this_cab_door = has_doors
                    && find_nearest_cab_door(ppos, &world_state, &catalog)
                        .is_some_and(|(vid, _)| vid == target_vid);
                let allow_board_trigger = pressed_e
                    || (near_this_cab_door && (door_open || world_state.local_weapon.is_none()));
                if allow_board_trigger {
                    if has_doors && !door_open {
                        if let Some(ref mut inf_state) = inf {
                            inf_state.push_toast(
                                CAB_DOOR_CLOSED_TOAST,
                                [0.98, 0.78, 0.30, 1.0],
                                ToastKind::Warning,
                                ToastIcon::Warning,
                            );
                        }
                        if pressed_e {
                            keys.clear_just_pressed(KeyCode::KeyE);
                        }
                        wheel.clear();
                        return;
                    }
                    let shift =
                        keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
                    if let Some(seat_id) =
                        pick_entry_seat(target_vid, &spec_id, shift, &world_state, &catalog)
                    {
                        ctrl.view_yaw_deg = ptf.rotation.yaw();
                        ctrl.view_pitch_deg = ptf.rotation.pitch();
                        let res = send_seat_action(
                            &mut conn,
                            &mut ctrl,
                            &world_state,
                            &catalog,
                            SeatActionKind::Enter,
                            target_vid,
                            seat_id,
                            &mut sound_requests,
                        );
                        if res.is_ok()
                            && has_doors
                            && let Some(rec_mut) = world_state.vehicles.get_mut(&target_vid)
                        {
                            let close_left = (left_side && rec_mut.left_door.is_open())
                                || (!left_side && !rec_mut.right_door.is_open());
                            set_cab_door_open(rec_mut, close_left, false);
                        }
                        if pressed_e {
                            keys.clear_just_pressed(KeyCode::KeyE);
                        }
                        wheel.clear();
                        return;
                    }
                }
            }
        }
    }

    let Some(vid) = ctrl.seated_vehicle_id else {
        wheel.clear();
        return;
    };
    let Some(rec) = world_state.vehicles.get(&vid) else {
        wheel.clear();
        return;
    };
    let spec = catalog.get(&rec.spec_id);
    let current_seat = ctrl
        .seated_seat_id
        .clone()
        .unwrap_or_else(|| "driver_main".to_owned());

    // Direct in-vehicle seat switch without exiting (`[` / `]`).
    let seat_step = if keys.just_pressed(KeyCode::BracketLeft) {
        -1
    } else if keys.just_pressed(KeyCode::BracketRight) {
        1
    } else {
        0
    };
    if seat_step != 0
        && let Some(next_seat) = pick_next_seat(
            vid,
            &rec.spec_id,
            &current_seat,
            seat_step,
            &world_state,
            &catalog,
        )
    {
        let _ = send_seat_action(
            &mut conn,
            &mut ctrl,
            &world_state,
            &catalog,
            SeatActionKind::SwitchSeat,
            vid,
            next_seat,
            &mut sound_requests,
        );
        wheel.clear();
        return;
    }

    // Mouse look scaled by optical zoom in 1P optics, clamped to active camera pitch limits.
    let active_optic_for_look =
        spec.and_then(|s| find_optic_for_seat(s, &current_seat, ctrl.hunter_killer_active));
    let is_panoramic = active_optic_for_look.is_some_and(is_independent_panoramic_optic);
    let is_commander_seat = spec
        .and_then(|s| find_seat(s, &current_seat))
        .is_some_and(|s| s.role == SeatRole::CommanderSight);
    let turret_pivot = catalog.turret_pivot_local_m(&rec.spec_id);
    let zoom = ctrl.current_zoom_factor(&catalog, &rec.spec_id);
    let sens = ctrl.mouse_look_sensitivity(zoom, is_panoramic);
    let delta = mouse_motion.delta;
    if delta.x.is_finite() && delta.y.is_finite() {
        let dyaw = (delta.x * sens).clamp(-15.0, 15.0);
        let dpitch = (delta.y * sens).clamp(-10.0, 10.0);
        ctrl.view_yaw_deg = (ctrl.view_yaw_deg + dyaw).rem_euclid(360.0);
        let (min_p, max_p) = ctrl.view_pitch_limits_for_spec(is_commander_seat, spec, is_panoramic);
        ctrl.view_pitch_deg = (ctrl.view_pitch_deg + dpitch).clamp(min_p, max_p);

        // Clamp boresight-coupled 1P gunner/RCWS lead around live boresight so view angles never wind up.
        if ctrl.first_person_optics {
            let (_, bore_dir, coupled) = crate::vehicle::camera::vehicle_boresight_pose_with_pivot(
                rec,
                spec,
                catalog.geo(&rec.spec_id),
                &current_seat,
                ctrl.hunter_killer_active,
                turret_pivot,
            );
            if coupled {
                let (bore_y, bore_p) = crate::vehicle::camera::dir_to_mc_yaw_pitch(bore_dir);
                let dy = crate::vehicle::camera::wrap_deg_180(ctrl.view_yaw_deg - bore_y)
                    .clamp(-MAX_GUNNER_LEAD_YAW_DEG, MAX_GUNNER_LEAD_YAW_DEG);
                let dp = (ctrl.view_pitch_deg - bore_p)
                    .clamp(-MAX_GUNNER_LEAD_PITCH_DEG, MAX_GUNNER_LEAD_PITCH_DEG);
                ctrl.view_yaw_deg = (bore_y + dy).rem_euclid(360.0);
                ctrl.view_pitch_deg = (bore_p + dp).clamp(min_p, max_p);
            }
        }
    }

    // Ammo slot selection (`1`..`4`).
    let max_slots = spec.map(main_ammo_slot_count).unwrap_or(4);
    for (slot_idx, key) in [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
    ]
    .into_iter()
    .enumerate()
    {
        if slot_idx < max_slots && keys.just_pressed(key) {
            ctrl.selected_ammo_slot = slot_idx as u8;
        }
    }

    // 1P Optics toggle (`RMB` or `LShift`).
    if buttons.just_pressed(MouseButton::Right) || keys.just_pressed(KeyCode::ShiftLeft) {
        ctrl.first_person_optics = !ctrl.first_person_optics;
        if ctrl.first_person_optics {
            let (_, bore_dir, coupled) = crate::vehicle::camera::vehicle_boresight_pose_with_pivot(
                rec,
                spec,
                catalog.geo(&rec.spec_id),
                &current_seat,
                ctrl.hunter_killer_active,
                turret_pivot,
            );
            if coupled {
                let (bore_y, bore_p) = crate::vehicle::camera::dir_to_mc_yaw_pitch(bore_dir);
                ctrl.view_yaw_deg = bore_y.rem_euclid(360.0);
                ctrl.view_pitch_deg = bore_p.clamp(-85.0, 85.0);
            } else {
                let (min_p, max_p) =
                    ctrl.view_pitch_limits_for_spec(is_commander_seat, spec, is_panoramic);
                ctrl.view_pitch_deg = ctrl.view_pitch_deg.clamp(min_p, max_p);
            }
            ctrl.gunner_lead_yaw_deg = 0.0;
            ctrl.gunner_lead_pitch_deg = 0.0;
        } else {
            ctrl.sensor_mode = OpticsMode::None;
        }
    }

    // Camera mode cycle (`F5`).
    if keys.just_pressed(KeyCode::F5) {
        let has_cab = spec
            .and_then(|s| find_seat(s, &current_seat))
            .is_some_and(|s| s.parent_bone == "cab");
        if ctrl.first_person_optics {
            ctrl.first_person_optics = false;
            ctrl.sensor_mode = OpticsMode::None;
        } else {
            ctrl.cycle_camera(has_cab);
        }
    }

    // Optic zoom (`Z` cycle + mouse wheel step) / 3P orbit distance (mouse wheel).
    let active_optic =
        spec.and_then(|s| find_optic_for_seat(s, &current_seat, ctrl.hunter_killer_active));
    let zoom_count = active_optic
        .map(|o| o.zoom_levels.len().max(1))
        .unwrap_or(1);
    if keys.just_pressed(KeyCode::KeyZ) && ctrl.first_person_optics {
        ctrl.zoom_index = ((usize::from(ctrl.zoom_index) + 1) % zoom_count) as u8;
    }
    let mut wheel_y = 0.0_f32;
    for ev in wheel.read() {
        wheel_y += ev.y;
    }
    if wheel_y.abs() > 0.01 {
        if ctrl.first_person_optics {
            if wheel_y > 0.0 {
                ctrl.zoom_index = (usize::from(ctrl.zoom_index) + 1).min(zoom_count - 1) as u8;
            } else {
                ctrl.zoom_index = ctrl.zoom_index.saturating_sub(1);
            }
        } else if ctrl.camera_mode != VehicleCameraMode::FirstPersonCab {
            let step = if wheel_y > 0.0 { -0.75 } else { 0.75 };
            ctrl.third_person_orbit_dist_m =
                (ctrl.third_person_orbit_dist_m + step).clamp(MIN_ORBIT_DIST_M, MAX_ORBIT_DIST_M);
        }
    }

    // Sensor mode (`K` while in 1P optics).
    if keys.just_pressed(KeyCode::KeyK) && ctrl.first_person_optics {
        let has_nvg = active_optic.is_none_or(|o| o.has_nvg);
        let has_flir = active_optic.is_none_or(|o| o.has_flir);
        ctrl.cycle_sensor_mode(has_nvg, has_flir);
    }

    // Toggles: Headlights (`L`), Stabilizer (`T`), Repair (`R`), ESS (`H`), HK (`C`), IR (`U`).
    if keys.just_pressed(KeyCode::KeyL) {
        ctrl.headlights_on = !ctrl.headlights_on;
    }
    if keys.just_pressed(KeyCode::KeyT) {
        ctrl.stabilizer_on = !ctrl.stabilizer_on;
    }
    if keys.just_pressed(KeyCode::KeyR) {
        ctrl.repair_requested = !ctrl.repair_requested;
    }
    if keys.just_pressed(KeyCode::KeyH) && spec.is_some_and(|s| s.mobility.has_ess) {
        ctrl.ess_on = !ctrl.ess_on;
    }
    if keys.just_pressed(KeyCode::KeyC) && spec.is_some_and(has_hunter_killer) {
        ctrl.hunter_killer_active = !ctrl.hunter_killer_active;
        ctrl.sanitize_for_seat(spec);
    }
    if keys.just_pressed(KeyCode::KeyU) && spec.is_some_and(has_ir_spotlight) {
        ctrl.ir_spotlight_on = !ctrl.ir_spotlight_on;
    }
    ctrl.free_look_active = !ctrl.first_person_optics && keys.pressed(KeyCode::AltRight);

    // One-shot packets: Smoke (`G`), FPE (`6`), LRF (`V`).
    if keys.just_pressed(KeyCode::KeyG) {
        let _ = send_sector0_client_message(&mut conn, &ClientMessage::SmokeDeploy);
    }
    if keys.just_pressed(KeyCode::Digit6) {
        let _ = send_sector0_client_message(&mut conn, &ClientMessage::FireExtinguisher);
    }
    if keys.just_pressed(KeyCode::KeyV) && active_optic.is_none_or(|o| o.has_lrf) {
        let live_aim = compute_aim_world_with_targets(
            rec,
            &ctrl,
            columns.as_deref(),
            blocks.as_deref(),
            Some(&world_state.vehicles),
            Some(&catalog),
        );
        let _ = send_sector0_client_message(
            &mut conn,
            &ClientMessage::LrfPing(LrfPingMsg {
                vehicle_id: vid,
                aim_world: live_aim,
            }),
        );
        if ctrl.hunter_killer_active {
            ctrl.pending_commander_slew = true;
        }
    }
    if ctrl.hunter_killer_active && buttons.just_pressed(MouseButton::Left) {
        ctrl.pending_commander_slew = true;
    } else if buttons.just_pressed(MouseButton::Left) {
        ctrl.latched_fire_primary = true;
    }
    if keys.just_pressed(KeyCode::Space) {
        ctrl.latched_fire_secondary = true;
    }

    // Seated cab door toggle (`F`): toggles ONLY the seat's corresponding door (`left` for driver, `right` for passenger).
    let has_cab_doors = vehicle_has_cab_doors(&rec.spec_id, &catalog);
    let seated_in_cab = spec
        .and_then(|s| find_seat(s, &current_seat))
        .is_none_or(|s| s.parent_bone == "cab");
    if keys.just_pressed(KeyCode::KeyF) && has_cab_doors && seated_in_cab {
        let left_door = is_left_cab_door_seat(spec, &current_seat);
        if let Some(rec_mut) = world_state.vehicles.get_mut(&vid) {
            toggle_cab_door(rec_mut, left_door);
            sound_requests.write(PlaySoundRequest {
                relative_path: "abrams/hatch_clank.ogg".to_owned(),
            });
        }
    }
}

/// Syncs `Sector0RenderConfig.optics`, hides vanilla `HudVisibility` crosshair while seated,
/// and immediately snapshots/locks `CameraMode` and `Selected` before the next `BeforeFixedMainLoop`.
pub fn sync_vehicle_optics_to_renderer(
    mut ctrl: ResMut<VehicleControlState>,
    mut render_cfg: ResMut<Sector0RenderConfig>,
    mut hud_vis: Option<ResMut<HudVisibility>>,
    mut cam_mode: Option<ResMut<CameraMode>>,
    mut selected_q: Query<&mut Selected, With<Player>>,
    mut was_seated: Local<bool>,
) {
    if ctrl.is_seated() {
        let target = if ctrl.first_person_optics {
            ctrl.sensor_mode
        } else {
            OpticsMode::None
        };
        render_cfg.optics = target;
        if let Some(vis) = hud_vis.as_mut() {
            vis.set_if_neq(HudVisibility::Hidden);
        }
        if let Some(mode) = cam_mode.as_mut() {
            let saved = *ctrl.saved_on_foot_camera_mode.get_or_insert(**mode);
            mode.set_if_neq(saved);
        }
        if let Some(mut sel) = selected_q.iter_mut().next() {
            let saved = *ctrl.saved_on_foot_hotbar_slot.get_or_insert(sel.0);
            sel.set_if_neq(Selected(saved));
        }
        ctrl.on_foot_restore_grace_ticks = 2;
        *was_seated = true;
    } else if *was_seated {
        render_cfg.optics = OpticsMode::None;
        if let Some(vis) = hud_vis.as_mut() {
            vis.set_if_neq(HudVisibility::Shown);
        }
        ctrl.on_foot_restore_grace_ticks = ctrl.on_foot_restore_grace_ticks.max(2);
        *was_seated = false;
    }
}

/// Computes the seated player's live world-space feet position from the vehicle's smoothed pose so
/// `PhysicsTransform`, `PreviousPosition`, `CameraOrigin`, `audio::Listener`, and blast checks
/// never stay pinned at the boarding spot while driving.
pub(crate) fn seated_player_feet_world(
    rec: &ClientVehicleRecord,
    spec: Option<&VehicleSpec>,
    seat_id: Option<&str>,
) -> bevy::math::DVec3 {
    let hull_pos = DVec3::from_array(rec.smooth_pos());
    let hull_rot = vehicle_hull_quat(rec);
    let u = spec
        .map(|s| s.units_per_meter)
        .filter(|u| u.is_finite() && *u > 0.0)
        .unwrap_or(16.0);
    let eye_local = spec
        .and_then(|s| seat_id.and_then(|id| find_seat(s, id)).or_else(|| s.seats.first()))
        .map(|s| Vec3::new(-s.eye_pos[0] / u, s.eye_pos[1] / u, s.eye_pos[2] / u))
        .unwrap_or(Vec3::new(0.0, 1.9, 0.0));
    let eye_world = hull_pos + (hull_rot * eye_local).as_dvec3();
    bevy::math::DVec3::new(eye_world.x, (eye_world.y - 1.62).max(hull_pos.y), eye_world.z)
}

/// Suppresses `AttackInput`, `MovementInput`, `Selected` hotbar drift (from wheel / `1-4` / `6`),
/// and `mcrs` `CameraMode` drift (from `F5`) while seated, syncing the seated player's live world
/// position to the vehicle and restoring exact on-foot state on exit.
#[allow(clippy::too_many_arguments)]
pub fn suppress_on_foot_inputs_when_seated(
    mut ctrl: ResMut<VehicleControlState>,
    world_state: Option<Res<Sector0ClientWorldState>>,
    catalog: Option<Res<VehicleSpecCatalog>>,
    mut movement: Option<ResMut<MovementInput>>,
    mut attack: Option<ResMut<AttackInput>>,
    mut cam_mode: Option<ResMut<CameraMode>>,
    mut selected_q: Query<&mut Selected, With<Player>>,
    mut player_pose_q: Query<(&mut PhysicsTransform, Option<&mut LocalMotion>), With<Player>>,
) {
    if let Some(vid) = ctrl.seated_vehicle_id {
        if let Some(m) = movement.as_mut() {
            m.set_if_neq(MovementInput::EMPTY);
        }
        if let Some(a) = attack.as_mut() {
            a.down = false;
            a.presses = 0;
        }
        if let Some(mode) = cam_mode.as_mut() {
            let saved = *ctrl.saved_on_foot_camera_mode.get_or_insert(**mode);
            mode.set_if_neq(saved);
        }
        if let Some(mut sel) = selected_q.iter_mut().next() {
            let saved = *ctrl.saved_on_foot_hotbar_slot.get_or_insert(sel.0);
            sel.set_if_neq(Selected(saved));
        }
        if let Some(rec) = world_state.as_deref().and_then(|ws| ws.vehicles.get(&vid))
            && let Some((mut tf, motion_opt)) = player_pose_q.iter_mut().next()
        {
            let spec = catalog.as_deref().and_then(|c| c.get(&rec.spec_id));
            let feet = seated_player_feet_world(rec, spec, ctrl.seated_seat_id.as_deref());
            if feet.is_finite() {
                tf.translation = feet;
                if let Some(mut motion) = motion_opt {
                    motion.0.body.position = feet;
                    motion.0.body.velocity = bevy::math::DVec3::ZERO;
                    motion.0.body.flags.on_ground = true;
                }
            }
        }
    } else if ctrl.on_foot_restore_grace_ticks > 0 {
        ctrl.on_foot_restore_grace_ticks -= 1;
        if let Some(saved_mode) = ctrl.saved_on_foot_camera_mode
            && let Some(mode) = cam_mode.as_mut()
        {
            mode.set_if_neq(saved_mode);
        }
        if let Some(saved_slot) = ctrl.saved_on_foot_hotbar_slot
            && let Some(mut sel) = selected_q.iter_mut().next()
        {
            sel.set_if_neq(Selected(saved_slot));
        }
        if ctrl.on_foot_restore_grace_ticks == 0 {
            ctrl.saved_on_foot_camera_mode = None;
            ctrl.saved_on_foot_hotbar_slot = None;
        }
    } else {
        if let Some(saved_mode) = ctrl.saved_on_foot_camera_mode.take()
            && let Some(mode) = cam_mode.as_mut()
        {
            mode.set_if_neq(saved_mode);
        }
        if let Some(saved_slot) = ctrl.saved_on_foot_hotbar_slot.take()
            && let Some(mut sel) = selected_q.iter_mut().next()
        {
            sel.set_if_neq(Selected(saved_slot));
        }
    }
}

/// Suppresses vanilla foot movement & block punching while seated, and sends 20 Hz `VehicleInputMsg`.
#[allow(clippy::too_many_arguments)]
pub fn tick_vehicle_input_sender(
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    screens: Option<Res<ScreenStack>>,
    screen_state: Option<Res<Screen>>,
    cursor: Query<&CursorOptions, With<PrimaryWindow>>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    mut movement: Option<ResMut<MovementInput>>,
    mut attack: Option<ResMut<AttackInput>>,
    mut connections: Query<&mut ClientConnection>,
    world_state: Res<Sector0ClientWorldState>,
    catalog: Res<VehicleSpecCatalog>,
    tactical: TacticalInputGuard,
    mut ctrl: ResMut<VehicleControlState>,
) {
    let Some(vid) = ctrl.seated_vehicle_id else {
        return;
    };

    // Suppress vanilla foot movement and block punching while inside a vehicle.
    if let Some(m) = movement.as_mut() {
        m.set_if_neq(MovementInput::EMPTY);
    }
    if let Some(a) = attack.as_mut() {
        a.down = false;
        a.presses = 0;
    }

    let Some(rec) = world_state.vehicles.get(&vid) else {
        return;
    };
    let Some(mut conn) = connections.iter_mut().next() else {
        return;
    };

    let screen_open = screens.as_ref().is_some_and(|s| !s.is_empty())
        || screen_state.as_deref().is_some_and(|s| *s != Screen::None)
        || tactical.captures_input();
    let cursor_grabbed = cursor
        .iter()
        .next()
        .is_some_and(|c| c.grab_mode != CursorGrabMode::None);

    let latched_fp = std::mem::take(&mut ctrl.latched_fire_primary);
    let latched_fs = std::mem::take(&mut ctrl.latched_fire_secondary);
    let (throttle, steer, brake, fire_primary, fire_secondary, raw_aim) = if ctrl.qa_drive.active {
        let aim = ctrl.qa_drive.aim_world.unwrap_or_else(|| {
            compute_aim_world_with_targets(
                rec,
                &ctrl,
                columns.as_deref(),
                blocks.as_deref(),
                Some(&world_state.vehicles),
                Some(&catalog),
            )
        });
        (
            ctrl.qa_drive.throttle.clamp(-1.0, 1.0),
            ctrl.qa_drive.steer.clamp(-1.0, 1.0),
            ctrl.qa_drive.brake,
            ctrl.qa_drive.fire_primary,
            ctrl.qa_drive.fire_secondary,
            aim,
        )
    } else if screen_open || !cursor_grabbed {
        (0.0, 0.0, false, false, false, ctrl.last_aim_world)
    } else {
        let t = (if keys.pressed(KeyCode::KeyW) {
            1.0
        } else {
            0.0
        }) - (if keys.pressed(KeyCode::KeyS) {
            1.0
        } else {
            0.0
        });
        let s = (if keys.pressed(KeyCode::KeyD) {
            1.0
        } else {
            0.0
        }) - (if keys.pressed(KeyCode::KeyA) {
            1.0
        } else {
            0.0
        });
        let b = keys.pressed(KeyCode::KeyB);
        let fp = buttons.pressed(MouseButton::Left) || latched_fp;
        let fs = keys.pressed(KeyCode::Space) || latched_fs;
        let aim = compute_aim_world_with_targets(
            rec,
            &ctrl,
            columns.as_deref(),
            blocks.as_deref(),
            Some(&world_state.vehicles),
            Some(&catalog),
        );
        (t, s, b, fp, fs, aim)
    };

    let slew = ctrl.pending_commander_slew;
    ctrl.pending_commander_slew = false;

    let (aim_world, commander_aim_world, effective_fire_primary) = if ctrl.hunter_killer_active {
        if slew {
            ctrl.last_aim_world = raw_aim;
        }
        (ctrl.last_aim_world, raw_aim, false)
    } else if ctrl.is_aim_frozen() {
        (ctrl.last_aim_world, ctrl.last_aim_world, fire_primary)
    } else {
        ctrl.last_aim_world = raw_aim;
        (raw_aim, raw_aim, fire_primary)
    };

    ctrl.input_seq = ctrl.input_seq.wrapping_add(1);
    let msg = ClientMessage::VehicleInput(VehicleInputMsg {
        vehicle_id: vid,
        seq: ctrl.input_seq,
        throttle,
        steer,
        brake,
        aim_world,
        fire_primary: effective_fire_primary,
        fire_secondary,
        selected_ammo_slot: ctrl.selected_ammo_slot,
        headlights_on: ctrl.headlights_on,
        stabilizer_on: ctrl.stabilizer_on,
        optic_mode: ctrl.protocol_optic_mode(),
        optic_zoom_index: if ctrl.first_person_optics {
            ctrl.zoom_index
        } else {
            0
        },
        repair_requested: ctrl.repair_requested,
        ess_on: ctrl.ess_on,
        ir_spotlight_on: ctrl.ir_spotlight_on,
        hunter_killer_active: ctrl.hunter_killer_active,
        commander_slew_requested: slew,
        commander_aim_world,
    });
    let _ = send_sector0_client_message(&mut conn, &msg);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vehicle::catalog::default_assets_root;

    #[test]
    fn temporary_exterior_seat_preserves_the_cab_view_for_this_vehicle_only() {
        use VehicleCameraMode::{FirstPersonCab, ThirdPersonBack, ThirdPersonFront};
        let catalog = VehicleSpecCatalog::load_from_assets(&default_assets_root());
        let spec = catalog.get("bm21_grad");
        assert!(spec.is_some());
        for (next_vehicle, explicit, expected) in [
            (17, None, FirstPersonCab),
            (17, Some(ThirdPersonFront), ThirdPersonFront),
            (18, None, ThirdPersonBack),
        ] {
            let mut state = VehicleControlState {
                seated_vehicle_id: Some(17),
                seated_seat_id: Some("driver_main".into()),
                camera_mode: FirstPersonCab,
                ..Default::default()
            };
            state.sanitize_for_seat(spec);
            state.seated_seat_id = Some("gunner_override".into());
            state.sanitize_for_seat(spec);
            state.sanitize_for_seat(spec);
            assert_eq!(state.camera_mode, ThirdPersonBack);
            if let Some(chosen) = explicit {
                state.camera_mode = chosen;
            }
            state.seated_vehicle_id = Some(next_vehicle);
            for name in ["commander_sight", "driver_main"] {
                state.seated_seat_id = Some(name.into());
                state.sanitize_for_seat(spec);
                assert_eq!(state.camera_mode, expected);
            }
            state.seated_seat_id = Some("gunner_override".into());
            state.sanitize_for_seat(spec);
            state.unseat_and_reset();
            state.seated_vehicle_id = Some(next_vehicle);
            state.seated_seat_id = Some("driver_main".into());
            state.sanitize_for_seat(spec);
            assert_eq!(state.camera_mode, ThirdPersonBack);
        }
    }

    #[test]
    fn intentional_view_cycle_outside_cancels_the_suspended_view() {
        let catalog = VehicleSpecCatalog::load_from_assets(&default_assets_root());
        let spec = catalog.get("bm21_grad");
        let mut state = VehicleControlState {
            seated_vehicle_id: Some(12),
            seated_seat_id: Some("gunner_override".into()),
            camera_mode: VehicleCameraMode::FirstPersonCab,
            ..Default::default()
        };
        state.sanitize_for_seat(spec);
        assert_eq!(state.suspended_cab, Some(12));
        state.cycle_camera(false);
        state.cycle_camera(false);
        state.seated_seat_id = Some("driver_main".into());
        state.sanitize_for_seat(spec);
        assert_eq!(state.camera_mode, VehicleCameraMode::ThirdPersonBack);
    }

    #[test]
    fn seat_switching_cycles_unoccupied_seats_without_exiting() {
        let catalog = VehicleSpecCatalog::load_from_assets(&default_assets_root());
        let mut world = Sector0ClientWorldState::default();
        // Occupy driver_main with player 1 and rcws_mg with player 2.
        world.seat_occupancy.insert(
            1,
            [("driver_main".to_owned(), 101), ("rcws_mg".to_owned(), 202)]
                .into_iter()
                .collect(),
        );
        let next = pick_next_seat(1, "m1a2_sepv3_abrams", "driver_main", 1, &world, &catalog);
        assert!(next.is_some());
        assert_ne!(next.as_deref(), Some("driver_main"));
        assert_ne!(next.as_deref(), Some("rcws_mg"));
    }

    #[test]
    fn find_boardable_vehicle_requires_proximity_and_forward_cone() {
        let catalog = VehicleSpecCatalog::load_from_assets(&default_assets_root());
        let mut world = Sector0ClientWorldState::default();
        world.vehicles.insert(
            1,
            ClientVehicleRecord {
                vehicle_id: 1,
                spec_id: "m1a2_sepv3_abrams".to_owned(),
                pos: [0.0, -60.0, 0.0],
                ..ClientVehicleRecord::default()
            },
        );
        // Standing 1.5m beside hull, looking toward it.
        let hit = find_boardable_vehicle(
            DVec3::new(3.2, -60.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
            &world,
            &catalog,
        );
        assert_eq!(hit, Some(1));

        // Too far (10 m away).
        let miss_far = find_boardable_vehicle(
            DVec3::new(12.0, -60.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
            &world,
            &catalog,
        );
        assert_eq!(miss_far, None);

        // Looking directly away at 2m surface distance.
        let miss_away = find_boardable_vehicle(
            DVec3::new(3.8, -60.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            &world,
            &catalog,
        );
        assert_eq!(miss_away, None);
    }

    #[test]
    fn sensor_mode_cycles_respecting_optic_capabilities() {
        let mut ctrl = VehicleControlState::default();
        ctrl.cycle_sensor_mode(true, true);
        assert_eq!(ctrl.sensor_mode, OpticsMode::Nvg);
        ctrl.cycle_sensor_mode(true, true);
        assert_eq!(ctrl.sensor_mode, OpticsMode::FlirWhiteHot);
        ctrl.cycle_sensor_mode(true, true);
        assert_eq!(ctrl.sensor_mode, OpticsMode::FlirBlackHot);
        ctrl.cycle_sensor_mode(true, true);
        assert_eq!(ctrl.sensor_mode, OpticsMode::None);
    }

    #[test]
    fn f5_and_wheel_hotbar_do_not_leak_across_vehicle_enter_exit() {
        let mut app = App::new();
        app.init_resource::<VehicleControlState>()
            .insert_resource(CameraMode::FirstPerson)
            .init_resource::<MovementInput>()
            .init_resource::<AttackInput>()
            .add_systems(Update, suppress_on_foot_inputs_when_seated);

        let player_ent = app.world_mut().spawn((Player, Selected(2))).id();

        // Board vehicle: snapshot (FirstPerson, slot 2) and lock against seated F5 + wheel drift.
        app.world_mut()
            .resource_mut::<VehicleControlState>()
            .seated_vehicle_id = Some(1);
        app.update();

        // Simulate mcrs CameraPlugin (F5) and ClientInputPlugin (wheel/hotbar) mutating state while seated.
        *app.world_mut().resource_mut::<CameraMode>() = CameraMode::ThirdPersonBack;
        app.world_mut().entity_mut(player_ent).insert(Selected(6));
        app.update();

        assert_eq!(
            *app.world().resource::<CameraMode>(),
            CameraMode::FirstPerson
        );
        assert_eq!(
            app.world().entity(player_ent).get::<Selected>(),
            Some(&Selected(2))
        );

        // Exit vehicle: simulate a queued F5 PerspectivePresses drain on the exit tick;
        // the 2-tick grace window absorbs it cleanly, then on-foot controls work freely again.
        app.world_mut()
            .resource_mut::<VehicleControlState>()
            .unseat_and_reset();
        *app.world_mut().resource_mut::<CameraMode>() = CameraMode::ThirdPersonBack;
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<CameraMode>(),
            CameraMode::FirstPerson
        );
        assert_eq!(
            app.world().entity(player_ent).get::<Selected>(),
            Some(&Selected(2))
        );

        *app.world_mut().resource_mut::<CameraMode>() = CameraMode::ThirdPersonBack;
        app.world_mut().entity_mut(player_ent).insert(Selected(4));
        app.update();
        assert_eq!(
            *app.world().resource::<CameraMode>(),
            CameraMode::ThirdPersonBack
        );
        assert_eq!(
            app.world().entity(player_ent).get::<Selected>(),
            Some(&Selected(4))
        );
    }

    #[test]
    fn mlrs_cab_door_pendulum_open_stop_aero_close_and_body_push() {
        let catalog = VehicleSpecCatalog::load_from_assets(&default_assets_root());
        let mut rec = ClientVehicleRecord {
            vehicle_id: 11,
            spec_id: "bm21_grad".to_owned(),
            pos: [0.0, 64.0, 0.0],
            state_interp_t: 1.0,
            ..ClientVehicleRecord::default()
        };
        assert!(vehicle_has_cab_doors(&rec.spec_id, &catalog));
        assert!(rec.left_door.latched);
        assert!(!rec.cab_doors_open);

        // Open left door only: right door stays latched.
        assert!(toggle_cab_door(&mut rec, true));
        assert!(!rec.left_door.latched);
        assert!(rec.right_door.latched);
        assert!((rec.left_door.angle_deg - 2.0).abs() < 1e-4);
        assert!((rec.left_door.ang_vel_deg_s - 190.0).abs() < 1e-4);

        // Step 0.6s on stationary vehicle -> door opens wide and clamps <= 75 deg without slamming shut.
        let mut slammed = false;
        for _ in 0..36 {
            slammed |= step_cab_doors_for_vehicle(&mut rec, 1.0 / 60.0, 0);
        }
        assert!(!slammed);
        assert!(rec.left_door.is_open());
        assert!(rec.cab_doors_open);
        assert!(rec.left_door.angle_deg >= 40.0 && rec.left_door.angle_deg <= 75.0);

        // Driving fast forward (22 m/s along -Z) creates aerodynamic drag that slams the open door shut.
        rec.vel = [0.0, 0.0, -22.0];
        let mut aero_slammed = false;
        for _ in 0..120 {
            if step_cab_doors_for_vehicle(&mut rec, 1.0 / 60.0, 0) {
                aero_slammed = true;
                break;
            }
        }
        assert!(aero_slammed, "high forward airspeed must slam open cab door latched");
        assert!(rec.left_door.latched);
        assert_eq!(rec.left_door.angle_deg, 0.0);
        assert!(!rec.cab_doors_open);

        // Manual open -> manual close slam latches cleanly.
        rec.vel = [0.0; 3];
        toggle_cab_door(&mut rec, false);
        for _ in 0..24 {
            step_cab_doors_for_vehicle(&mut rec, 1.0 / 60.0, 0);
        }
        assert!(rec.right_door.is_open());
        assert!(!toggle_cab_door(&mut rec, false));
        assert!(rec.right_door.ang_vel_deg_s <= -240.0 + 1e-3);
        let mut close_slammed = false;
        for _ in 0..60 {
            if step_cab_doors_for_vehicle(&mut rec, 1.0 / 60.0, 0) {
                close_slammed = true;
                break;
            }
        }
        assert!(close_slammed);
        assert!(rec.right_door.latched);
        assert!(!rec.cab_doors_open);

        // Player body push nudges an open left door wider when walking forward (-Z) into the open leaf.
        rec.left_door.latched = false;
        rec.left_door.angle_deg = 40.0;
        rec.left_door.ang_vel_deg_s = 0.0;
        rec.left_door_open_assist_s = 0.0;
        rec.left_door_closing = false;
        apply_body_push_to_cab_doors(
            &mut rec,
            &catalog,
            DVec3::new(-1.35, 64.0, -1.45),
            Vec3::new(0.0, 0.0, -0.15),
        );
        assert!(
            rec.left_door.ang_vel_deg_s > 5.0,
            "walking forward into open left door must push it wider, got {}",
            rec.left_door.ang_vel_deg_s
        );
    }

    #[test]
    fn mlrs_cab_door_proximity_and_boarding_exit_gates() {
        let catalog = VehicleSpecCatalog::load_from_assets(&default_assets_root());
        let mut world = Sector0ClientWorldState::default();
        let rec = ClientVehicleRecord {
            vehicle_id: 21,
            spec_id: "m142_himars".to_owned(),
            pos: [0.0, 64.0, 0.0],
            state_interp_t: 1.0,
            ..ClientVehicleRecord::default()
        };
        world.vehicles.insert(21, rec);

        // Standing beside left cab door (hull-local X < 0, near Z = -2.8 m) -> selects left door.
        let left_feet = DVec3::new(-1.85, 64.0, -2.75);
        assert_eq!(find_nearest_cab_door(left_feet, &world, &catalog), Some((21, true)));
        // Standing beside right cab door (hull-local X > 0) -> selects right door.
        let right_feet = DVec3::new(1.85, 64.0, -2.75);
        assert_eq!(find_nearest_cab_door(right_feet, &world, &catalog), Some((21, false)));
        // Standing far away at rear of truck -> None (SwapHands remains active).
        let rear_feet = DVec3::new(0.0, 64.0, 4.5);
        assert_eq!(find_nearest_cab_door(rear_feet, &world, &catalog), None);

        // Boarding and exit are blocked while doors are closed, allowed once open.
        let himars_spec = catalog.get("m142_himars");
        let rec_ref = world.vehicles.get(&21).expect("himars");
        assert!(!cab_boarding_door_open(rec_ref, left_feet, &catalog));
        assert!(seat_requires_open_cab_door(rec_ref, himars_spec, "driver_main", &catalog));
        assert!(!cab_exit_door_open(rec_ref, himars_spec, "driver_main"));

        let rec_mut = world.vehicles.get_mut(&21).expect("himars mut");
        rec_mut.left_door.latched = false;
        rec_mut.left_door.angle_deg = 45.0;
        sync_cab_doors_open_flag(rec_mut);
        assert!(cab_boarding_door_open(rec_mut, left_feet, &catalog));
        assert!(!cab_boarding_door_open(rec_mut, right_feet, &catalog));
        assert!(cab_exit_door_open(rec_mut, himars_spec, "driver_main"));
        assert!(!cab_exit_door_open(rec_mut, himars_spec, "commander_sight"));

        // Exterior BM-21 gunner seat and tracked tanks are never gated by cab doors.
        let grad_spec = catalog.get("bm21_grad");
        let grad_rec = ClientVehicleRecord {
            vehicle_id: 22,
            spec_id: "bm21_grad".to_owned(),
            ..ClientVehicleRecord::default()
        };
        assert!(!seat_requires_open_cab_door(
            &grad_rec,
            grad_spec,
            "gunner_override",
            &catalog
        ));
        assert!(!vehicle_has_cab_doors("m1a2_sepv3_abrams", &catalog));
    }

    #[test]
    fn mlrs_rmb_panoramic_sight_unfreezes_from_cab_and_uses_full_elevation_and_1x_sens() {
        let catalog = VehicleSpecCatalog::load_from_assets(&default_assets_root());
        let grad = catalog.get("bm21_grad").expect("grad");
        let himars = catalog.get("m142_himars").expect("himars");

        let mut ctrl = VehicleControlState {
            camera_mode: VehicleCameraMode::FirstPersonCab,
            first_person_optics: false,
            ..Default::default()
        };
        assert!(ctrl.is_aim_frozen(), "cab view without optics must freeze turret aim");

        ctrl.first_person_optics = true;
        assert!(
            !ctrl.is_aim_frozen(),
            "RMB into 1P optics from FirstPersonCab must unfreeze launcher aim"
        );
        assert_eq!(
            ctrl.view_pitch_limits_for_spec(false, Some(grad), true),
            (-78.0, 20.0)
        );
        assert_eq!(
            ctrl.view_pitch_limits_for_spec(false, Some(himars), true),
            (-82.0, 20.0)
        );
        assert!((ctrl.mouse_look_sensitivity(1.0, true) - 0.15).abs() < 1e-6);
        assert!(ctrl.mouse_look_sensitivity(4.0, true) < ctrl.mouse_look_sensitivity(1.0, true));
        assert!(ctrl.mouse_look_sensitivity(1.0, false) < 0.10);
    }

    #[test]
    fn tank_sight_dynamics_recoil_spring_mg_tremor_and_reload_ready_pulse() {
        let mut dyn_s = TankSightDynamics::default();
        assert_eq!(dyn_s.reticle_off_px, [0.0, 0.0]);
        assert_eq!(dyn_s.post_fire_fx(OpticsMode::None), [0.0, 0.0, 0.0, 0.0]);

        // 1. Main cannon shot: sharp upward kick, horizontal twitch, aperture squeeze,
        // lagging outer HUD parallax, underdamped recovery overshoot, and post flash -> AGC curve.
        dyn_s.trigger_main_shot();
        assert!((dyn_s.shot_flash_s - TankSightDynamics::SHOT_FLASH_DURATION_S).abs() < 1e-5);
        assert!(dyn_s.stab_blink_s > 0.5);
        assert!(dyn_s.aperture_squeeze_01 > 0.35);

        let fx_start = dyn_s.post_fire_fx(OpticsMode::FlirWhiteHot);
        assert!(fx_start[0] > 0.95 && (fx_start[2] - 1.0).abs() < 1e-5 && fx_start[3] > 0.95);

        let mut min_y = 0.0_f32;
        let mut max_y = 0.0_f32;
        let mut saw_parallax_lag = false;
        let mut peak_agc = 0.0_f32;
        for step in 0..90 {
            let reload = if step < 30 { 0.35 } else { 0.85 };
            let locked = dyn_s.step(1.0 / 60.0, reload, 0.18, -0.09);
            assert!(!locked);
            min_y = min_y.min(dyn_s.reticle_off_px[1]);
            max_y = max_y.max(dyn_s.reticle_off_px[1]);
            if step == 2 && dyn_s.hud_parallax_px[1].abs() < dyn_s.reticle_off_px[1].abs() {
                saw_parallax_lag = true;
            }
            let fx = dyn_s.post_fire_fx(OpticsMode::FlirWhiteHot);
            peak_agc = peak_agc.max(fx[1]);
        }
        assert!(min_y < -6.0, "expected strong upward recoil kick, got min_y={min_y}");
        assert!(max_y > 0.5, "expected underdamped recovery overshoot, got max_y={max_y}");
        assert!(saw_parallax_lag, "outer HUD parallax must lag behind inner reticle on kick");
        assert!(peak_agc > 0.65, "expected FLIR AGC dip after muzzle flash, got {peak_agc}");
        assert!(dyn_s.reticle_off_px[1].abs() < 0.25, "spring must settle cleanly");
        assert!(dyn_s.aperture_squeeze_01 < 0.02);
        assert!((dyn_s.horizon_roll_rad - 0.18).abs() < 0.02);
        assert!((dyn_s.horizon_pitch_rad - (-0.09)).abs() < 0.02);

        // 2. Reload completion (< 0.995 -> >= 0.995) triggers 0.65s ready pulse & breech-lock true once.
        assert!(dyn_s.step(1.0 / 60.0, 0.998, 0.0, 0.0));
        assert!((dyn_s.ready_pulse_s - TankSightDynamics::READY_PULSE_DURATION_S).abs() < 1e-4);
        assert!(!dyn_s.step(1.0 / 60.0, 1.0, 0.0, 0.0));

        // 3. Coaxial / roof MG micro-tremor kicks high-frequency jitter and damps rapidly.
        dyn_s.trigger_mg_shot();
        dyn_s.step(1.0 / 120.0, 1.0, 0.0, 0.0);
        let mag_peak = dyn_s.mg_jitter_px[0].hypot(dyn_s.mg_jitter_px[1]);
        assert!(mag_peak > 0.25, "expected MG micro-tremor impulse, got {mag_peak}");
        for _ in 0..30 {
            dyn_s.step(1.0 / 60.0, 1.0, 0.0, 0.0);
        }
        let mag_rest = dyn_s.mg_jitter_px[0].hypot(dyn_s.mg_jitter_px[1]);
        assert!(mag_rest < 0.05, "MG micro-tremor must damp rapidly, got {mag_rest}");

        // 4. NVG sensor mode maps to 2.0 and Day maps to 0.0.
        assert_eq!(dyn_s.post_fire_fx(OpticsMode::Nvg)[2], 2.0);
        assert_eq!(dyn_s.post_fire_fx(OpticsMode::None)[2], 0.0);

        // 5. sync_and_step detects main recoil reset & MG mag decrement without double-triggering on vehicle seed.
        let mut sync_dyn = TankSightDynamics::default();
        assert!(!sync_dyn.sync_and_step(7, 1.0 / 60.0, 10.0, 200, 1.0, 0.0, 0.0));
        assert_eq!(sync_dyn.shot_flash_s, 0.0);
        assert!(!sync_dyn.sync_and_step(7, 1.0 / 60.0, 0.01, 200, 0.0, 0.0, 0.0));
        assert!(sync_dyn.shot_flash_s > 0.30);
        assert!(!sync_dyn.sync_and_step(7, 1.0 / 60.0, 0.03, 199, 0.1, 0.0, 0.0));
        assert!(sync_dyn.mg_jitter_px[0].hypot(sync_dyn.mg_jitter_px[1]) > 0.1);
    }

    #[test]
    fn disconnect_unseats_and_repair_clears_on_done_cue_or_flag_drop() {
        use mcrs_minecraft_network::client::ConnectionEnd;
        use sector0_protocol::messages::VehicleCueMsg;

        let mut app = App::new();
        app.insert_resource(Time::<()>::default())
            .add_message::<ConnectionEnded>()
            .add_message::<Sector0ServerEvent>()
            .add_message::<PlaySoundRequest>()
            .init_resource::<VehicleSpecCatalog>()
            .init_resource::<Sector0ClientWorldState>()
            .init_resource::<VehicleControlState>()
            .add_systems(Update, (reconcile_seat_state, handle_vehicle_feedback_events).chain());

        app.world_mut().spawn(JoinedGame {
            player_id: 7,
            dimensions: vec![],
        });
        {
            let mut ws = app.world_mut().resource_mut::<Sector0ClientWorldState>();
            ws.vehicles.insert(
                5,
                ClientVehicleRecord {
                    vehicle_id: 5,
                    spec_id: "m1a2_sepv3_abrams".to_owned(),
                    flags: FLAG_STABILIZER | FLAG_REPAIRING,
                    ..ClientVehicleRecord::default()
                },
            );
            ws.seat_occupancy
                .insert(5, [("driver_main".to_owned(), 7)].into_iter().collect());
        }
        {
            let mut ctrl = app.world_mut().resource_mut::<VehicleControlState>();
            ctrl.seated_vehicle_id = Some(5);
            ctrl.seated_seat_id = Some("driver_main".to_owned());
            ctrl.repair_requested = true;
        }
        app.update();
        assert!(app.world().resource::<VehicleControlState>().repair_requested);

        // 1) FLAG_REPAIRING true -> false clears repair_requested cleanly.
        app.world_mut()
            .resource_mut::<Sector0ClientWorldState>()
            .vehicles
            .get_mut(&5)
            .unwrap()
            .flags &= !FLAG_REPAIRING;
        app.update();
        assert!(!app.world().resource::<VehicleControlState>().repair_requested);

        // 2) RepairDone cue also clears repair_requested immediately.
        app.world_mut()
            .resource_mut::<VehicleControlState>()
            .repair_requested = true;
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::VehicleCue(VehicleCueMsg {
                vehicle_id: 5,
                kind: VehicleCueKind::CrewVoice(CrewVoiceKind::RepairDone),
                pos: [0.0; 3],
                intensity: 1.0,
            }),
        });
        app.update();
        assert!(!app.world().resource::<VehicleControlState>().repair_requested);

        // 3) ConnectionEnded while seated unseats and resets cleanly (never stuck in menu).
        {
            let mut ctrl = app.world_mut().resource_mut::<VehicleControlState>();
            ctrl.repair_requested = true;
            ctrl.first_person_optics = true;
        }
        app.world_mut().write_message(ConnectionEnded {
            reason: ConnectionEnd::Left,
        });
        app.update();
        let ctrl = app.world().resource::<VehicleControlState>();
        assert!(!ctrl.is_seated());
        assert!(!ctrl.repair_requested);
        assert!(!ctrl.first_person_optics);
    }
}
