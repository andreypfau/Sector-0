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
use mcrs_minecraft_network::client::ClientConnection;
use mcrs_minecraft_protocol::WritePacket;
use mcrs_minecraft_protocol_game::MoveFlags;
use mcrs_minecraft_protocol_game::serverbound::ServerboundMovePlayerRot;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use sector0_data::vehicle::{ChassisKind, SeatRole, VehicleSpec};
use sector0_protocol::messages::{
    FLAG_ESS_ACTIVE, FLAG_HEADLIGHTS, FLAG_HUNTER_KILLER, FLAG_IR_SPOTLIGHT, FLAG_STABILIZER,
    LrfPingMsg, OpticMode, SeatActionKind, SeatActionMsg, VehicleInputMsg,
};
use sector0_protocol::{ClientMessage, ServerMessage};

use crate::audio::PlaySoundRequest;
use crate::protocol_bridge::{
    ClientVehicleRecord, Sector0ClientWorldState, Sector0ServerEvent, send_sector0_client_message,
};
use crate::render::config::{OpticsMode, Sector0RenderConfig};
use crate::tactical::TacticalInputGuard;
use crate::vehicle::catalog::{
    VehicleSpecCatalog, find_optic_for_seat, find_seat, has_hunter_killer, has_ir_spotlight,
    main_ammo_slot_count,
};

pub const ENTER_SURFACE_REACH_M: f64 = 2.95;
pub const MAX_AIM_DISTANCE_M: f32 = 2000.0;
pub const THIRD_PERSON_PARALLAX_NEAR_M: f32 = 6.0;
pub const THIRD_PERSON_PARALLAX_FAR_M: f32 = 18.0;
pub const MIN_ORBIT_DIST_M: f32 = 4.8;
pub const MAX_ORBIT_DIST_M: f32 = 12.5;
pub const DEFAULT_ORBIT_DIST_M: f32 = 8.5;
pub const MAX_GUNNER_LEAD_YAW_DEG: f32 = 18.0;
pub const MAX_GUNNER_LEAD_PITCH_DEG: f32 = 12.0;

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
    pub(crate) fn view_pitch_limits(&self, commander: bool) -> (f32, f32) {
        // Both front seats need the actual cab view arc to look down at the
        // dashboard. The independent camera limits only apply outside that view.
        if !self.first_person_optics && self.camera_mode == VehicleCameraMode::FirstPersonCab {
            (-45.0, 50.0)
        } else if self.hunter_killer_active || commander {
            (-60.0, 15.0)
        } else if !self.first_person_optics {
            (-75.0, 75.0)
        } else {
            (-85.0, 85.0)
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
    sound_requests: &mut MessageWriter<PlaySoundRequest>,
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
            if let Some(rec) = world_state.vehicles.get(&vehicle_id) {
                ctrl.seed_toggles_from_vehicle(rec);
                let aim_fwd = vehicle_hull_quat(rec) * Vec3::NEG_Z;
                let p = DVec3::from_array(rec.pos) + DVec3::Y * 2.2 + aim_fwd.as_dvec3() * 400.0;
                ctrl.last_aim_world = [p.x as f32, p.y as f32, p.z as f32];
            }
            ctrl.sanitize_for_seat(spec);
            sound_requests.write(PlaySoundRequest {
                relative_path: "abrams/hatch_clank.ogg".to_owned(),
            });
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
                let (_, bore_dir, _) = crate::vehicle::camera::vehicle_boresight_pose(
                    rec,
                    spec,
                    &seat_id,
                    ctrl.hunter_killer_active,
                );
                let (by, bp) = crate::vehicle::camera::dir_to_mc_yaw_pitch(bore_dir);
                ctrl.view_yaw_deg = by;
                ctrl.view_pitch_deg = bp;
            }
        }
        SeatActionKind::Exit => {
            ctrl.unseat_and_reset();
            // Hold unseated optimistic state briefly until server broadcasts cleared SeatOccupancy.
            ctrl.pending_confirm_timer_s = 0.75;
            sound_requests.write(PlaySoundRequest {
                relative_path: "abrams/hatch_clank.ogg".to_owned(),
            });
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
        let bones = sector0_ballistics::BoneWorldTransforms::from_vehicle_pose(
            geo,
            spec,
            hull_pos,
            vehicle_hull_quat(other),
            other.smooth_turret_yaw_rad(),
            other.smooth_turret_pitch_rad(),
            other.smooth_rcws_yaw_rad(),
            other.smooth_rcws_pitch_rad(),
        );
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
    let turret_pivot = hull_pos + (hull_rot * Vec3::new(0.0, 2.25, 0.0)).as_dvec3();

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

/// Reconciles local seat state with authoritative server `SeatOccupancy` & vehicle lifecycle.
pub fn reconcile_seat_state(
    time: Res<Time>,
    mut ctrl: ResMut<VehicleControlState>,
    world_state: Res<Sector0ClientWorldState>,
    catalog: Res<VehicleSpecCatalog>,
    joined: Query<&JoinedGame>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.25);
    if ctrl.pending_confirm_timer_s > 0.0 {
        ctrl.pending_confirm_timer_s = (ctrl.pending_confirm_timer_s - dt).max(0.0);
    }
    ctrl.optic_recoil_kick_rad *= (-8.5 * dt).exp();
    ctrl.optic_smoke_veil_s = (ctrl.optic_smoke_veil_s - dt).max(0.0);
    ctrl.camera_shake_trauma = (ctrl.camera_shake_trauma - dt * 1.8).max(0.0);
    ctrl.shake_time_s += dt;

    let Some(local_player_id) = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok())
    else {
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
            None => ctrl.unseat_and_reset(),
            Some(rec) if rec.is_knocked_out() => ctrl.unseat_and_reset(),
            _ => {}
        }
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
                    } else {
                        // Subtle coax / RCWS MG vibration & optic micro-kick.
                        ctrl.optic_recoil_kick_rad = ctrl.optic_recoil_kick_rad.max(0.0022);
                        ctrl.camera_shake_trauma = (ctrl.camera_shake_trauma + 0.075).min(0.45);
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
                    && matches!(
                        cue.kind,
                        sector0_protocol::messages::VehicleCueKind::ConcussionNonPen
                            | sector0_protocol::messages::VehicleCueKind::EraDetonate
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
    screens: Option<Res<ScreenStack>>,
    screen_state: Option<Res<Screen>>,
    cursor: Query<&CursorOptions, With<PrimaryWindow>>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    mut player_q: Query<&mut PhysicsTransform, With<Player>>,
    mut connections: Query<&mut ClientConnection>,
    mut world_state: ResMut<Sector0ClientWorldState>,
    catalog: Res<VehicleSpecCatalog>,
    mut ctrl: ResMut<VehicleControlState>,
    tactical: TacticalInputGuard,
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

    // Boarding / Exit (`E`). Consume `KeyE` only when a vehicle action triggers so
    // pressing `E` on foot in open space cleanly opens the 36-slot player inventory.
    if keys.just_pressed(KeyCode::KeyE) {
        if let (Some(vid), Some(seat_id)) = (ctrl.seated_vehicle_id, ctrl.seated_seat_id.clone()) {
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
        } else if let Some(ptf) = player_q.iter().next() {
            let ppos = DVec3::new(ptf.translation.x, ptf.translation.y, ptf.translation.z);
            let look = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch());
            if let Some(target_vid) = find_boardable_vehicle(ppos, look, &world_state, &catalog)
                && let Some(rec) = world_state.vehicles.get(&target_vid)
            {
                let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
                if let Some(seat_id) =
                    pick_entry_seat(target_vid, &rec.spec_id, shift, &world_state, &catalog)
                {
                    ctrl.view_yaw_deg = ptf.rotation.yaw();
                    ctrl.view_pitch_deg = ptf.rotation.pitch();
                    let _ = send_seat_action(
                        &mut conn,
                        &mut ctrl,
                        &world_state,
                        &catalog,
                        SeatActionKind::Enter,
                        target_vid,
                        seat_id,
                        &mut sound_requests,
                    );
                    keys.clear_just_pressed(KeyCode::KeyE);
                    wheel.clear();
                    return;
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
    let zoom = ctrl.current_zoom_factor(&catalog, &rec.spec_id);
    let sens = if ctrl.first_person_optics {
        0.15 * (0.48 / zoom.max(1.0).powf(0.96))
    } else {
        0.15
    };
    let delta = mouse_motion.delta;
    if delta.x.is_finite() && delta.y.is_finite() {
        let dyaw = (delta.x * sens).clamp(-15.0, 15.0);
        let dpitch = (delta.y * sens).clamp(-10.0, 10.0);
        ctrl.view_yaw_deg = (ctrl.view_yaw_deg + dyaw).rem_euclid(360.0);
        let (min_p, max_p) = ctrl.view_pitch_limits(
            spec.and_then(|s| find_seat(s, &current_seat))
                .is_some_and(|s| s.role == SeatRole::CommanderSight),
        );
        ctrl.view_pitch_deg = (ctrl.view_pitch_deg + dpitch).clamp(min_p, max_p);

        // Clamp boresight-coupled 1P gunner/RCWS lead around live boresight so view angles never wind up.
        if ctrl.first_person_optics {
            let (_, bore_dir, coupled) = crate::vehicle::camera::vehicle_boresight_pose(
                rec,
                spec,
                &current_seat,
                ctrl.hunter_killer_active,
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
            let (_, bore_dir, coupled) = crate::vehicle::camera::vehicle_boresight_pose(
                rec,
                spec,
                &current_seat,
                ctrl.hunter_killer_active,
            );
            if coupled {
                let (bore_y, bore_p) = crate::vehicle::camera::dir_to_mc_yaw_pitch(bore_dir);
                ctrl.view_yaw_deg = bore_y.rem_euclid(360.0);
                ctrl.view_pitch_deg = bore_p.clamp(-85.0, 85.0);
                ctrl.gunner_lead_yaw_deg = 0.0;
                ctrl.gunner_lead_pitch_deg = 0.0;
            }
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

    // Wheeled vehicle cab door toggle (`F`).
    if keys.just_pressed(KeyCode::KeyF)
        && spec.is_some_and(|s| s.chassis_kind == ChassisKind::Wheeled)
        && let Some(rec_mut) = world_state.vehicles.get_mut(&vid)
    {
        rec_mut.cab_doors_open = !rec_mut.cab_doors_open;
        sound_requests.write(PlaySoundRequest {
            relative_path: "abrams/hatch_clank.ogg".to_owned(),
        });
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
    } else if ctrl.free_look_active || ctrl.camera_mode.is_non_aiming() {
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
}
