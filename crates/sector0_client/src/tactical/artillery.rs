use std::collections::HashMap;

use bevy::camera::CameraUpdateSystems;
use bevy::ecs::system::SystemParam;
use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use glam::DVec3;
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
use sector0_data::vehicle::{DeployKind, MlrsFireMode, VehicleSpec};
use sector0_protocol::ClientMessage;
use sector0_protocol::messages::{
    DeployToggleMsg, EXT_FLAG_CAB_HAZARD, EXT_FLAG_DEPLOYED, EXT_FLAG_DEPLOYING,
    EXT_FLAG_FCC_DISABLED, EXT_FLAG_JACK_DISABLED, EXT_FLAG_MRSI_ACTIVE, EXT_FLAG_POD_DISABLED,
    EXT_FLAG_POD_RELOADING, EXT_FLAG_SALVO_ACTIVE, EXT_FLAG_UNDEPLOYING, FLAG_KNOCKED_OUT,
    IndirectAimRequestMsg, IndirectFireOrderMsg, IndirectSolutionMsg, LaserSpotBlip,
    ManualQuadrantInputMsg, MapBlip, MapTileRequestEntry, MapTilesRequestMsg, SpotTargetRequestMsg,
    StrategicViewCenterMsg, TacticalMapSnapshotMsg,
};

use crate::audio::PlaySoundRequest;
use crate::infantry::control::apply_infantry_camera_effects;
use crate::infantry::state::InfantryControlState;
use crate::protocol_bridge::{
    ClientVehicleRecord, DecodedSatTile, Sector0ClientWorldState, send_sector0_client_message,
};
use crate::tactical::gear_ui::GearUiState;
use crate::tactical::radio_ew::RadioEwState;
use crate::tactical::uav::{UavControlState, override_uav_camera};
use crate::tactical::{
    UiBtnStyle, UiRect, compute_required_stream_radius_chunks, cursor_to_ground_plane,
    resolve_strategic_pitch_deg, world_to_screen_px,
};
use crate::vehicle::camera::{dir_to_mc_yaw_pitch, mc_orientation, override_vehicle_camera};
use crate::vehicle::catalog::{VehicleSpecCatalog, active_shell_for_slot};
use crate::vehicle::control::{VehicleControlState, mc_look_dir};

pub const ARTY_ALT_MIN_M: f32 = 24.0;
pub const ARTY_ALT_MAX_M: f32 = 160.0;
pub const ARTY_ALT_DEFAULT_M: f32 = 64.0;
pub const ARTY_STRATEGIC_PITCH_DEG: f32 = 58.0;
pub const ARTY_FOV_DEG: f32 = 52.0;

#[derive(SystemParam)]
pub struct ArtilleryUiGuard<'w> {
    screens: Option<Res<'w, ScreenStack>>,
    screen_state: Option<Res<'w, Screen>>,
    vehicle_ctrl: Res<'w, VehicleControlState>,
    catalog: Res<'w, VehicleSpecCatalog>,
    uav: Res<'w, UavControlState>,
    radio: Res<'w, RadioEwState>,
    gear_ui: Res<'w, GearUiState>,
    inf: Res<'w, InfantryControlState>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArtilleryTheme {
    NatoSuo,
    RuAsuno,
}

impl ArtilleryTheme {
    #[must_use]
    pub fn for_spec(spec_id: &str) -> Self {
        if spec_id.contains("msta")
            || spec_id.contains("grad")
            || spec_id.contains("t90")
            || spec_id.contains("bmp")
            || spec_id.contains("ural")
        {
            Self::RuAsuno
        } else {
            Self::NatoSuo
        }
    }

    #[must_use]
    pub fn accent_rgba(self) -> [f32; 4] {
        match self {
            Self::NatoSuo => [0.85, 0.89, 0.72, 0.96],
            Self::RuAsuno => [0.92, 0.78, 0.34, 0.96],
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::NatoSuo => "НАТО СУО",
            Self::RuAsuno => "АСУНО",
        }
    }
}

/// Real per-vehicle indirect-fire capabilities & live state derived from `VehicleSpec` + `ClientVehicleRecord`.
#[derive(Clone, Debug)]
pub struct ArtyCapabilities {
    pub vehicle_id: u32,
    pub spec_id: String,
    pub display_name: String,
    pub shell_name: String,
    pub ammo_remaining: u16,
    pub reload_progress: f32,
    pub deploy_progress: f32,
    pub mlrs_mode: MlrsFireMode,
    pub allow_high_angle: bool,
    pub mrsi_max_rounds: u8,
    pub charge_count: u8,
    pub salvo_presets: Vec<u8>,
    pub max_targets: u8,
    pub deploy_kind: DeployKind,
    pub can_fire_undeployed: bool,
    pub has_pod_reload: bool,
    pub ext_flags: u16,
    pub knocked_out: bool,
    pub own_pos: [f64; 3],
    pub own_yaw_rad: f32,
}

impl Default for ArtyCapabilities {
    fn default() -> Self {
        Self {
            vehicle_id: 0,
            spec_id: String::new(),
            display_name: "АРТИЛЛЕРИЯ".to_owned(),
            shell_name: "ОФ".to_owned(),
            ammo_remaining: 0,
            reload_progress: 1.0,
            deploy_progress: 0.0,
            mlrs_mode: MlrsFireMode::None,
            allow_high_angle: true,
            mrsi_max_rounds: 0,
            charge_count: 3,
            salvo_presets: Vec::new(),
            max_targets: 1,
            deploy_kind: DeployKind::None,
            can_fire_undeployed: true,
            has_pod_reload: false,
            ext_flags: 0,
            knocked_out: false,
            own_pos: [0.0, -60.0, 0.0],
            own_yaw_rad: 0.0,
        }
    }
}

impl ArtyCapabilities {
    #[must_use]
    pub fn from_vehicle(spec: &VehicleSpec, rec: &ClientVehicleRecord) -> Option<Self> {
        let ind = spec.indirect_fire.as_ref()?;
        if !ind.supports_artillery_map {
            return None;
        }
        let shell = active_shell_for_slot(spec, rec.selected_ammo_slot);
        let charge_count = shell
            .map(|s| s.propellant_charges.len().min(8) as u8)
            .unwrap_or(0);
        let shell_name = shell
            .map(|s| s.display_name.clone())
            .unwrap_or_else(|| "ОФ".to_owned());
        let ammo_remaining = rec
            .per_slot_ammo
            .get(usize::from(rec.selected_ammo_slot))
            .copied()
            .unwrap_or(rec.bustle_ammo_count.saturating_add(rec.hull_ammo_count));
        let mlrs_mode = ind.mlrs_mode;
        // Match Java `ArtilleryMapScreen.java:2179`: Grad uses Zone/Line + Salvo, hiding Arc toggle.
        let allow_high_angle = ind.allow_high_angle && mlrs_mode != MlrsFireMode::AreaCreepingSalvo;
        let deploy_kind = spec.deploy.as_ref().map_or(DeployKind::None, |d| d.kind);
        let can_fire_undeployed = spec.deploy.as_ref().is_none_or(|d| d.can_fire_undeployed);
        Some(Self {
            vehicle_id: rec.vehicle_id,
            spec_id: spec.id.clone(),
            display_name: spec.display_name.to_ascii_uppercase(),
            shell_name,
            ammo_remaining,
            reload_progress: rec.reload_progress.clamp(0.0, 1.0),
            deploy_progress: rec.deploy_progress.clamp(0.0, 1.0),
            mlrs_mode,
            allow_high_angle,
            mrsi_max_rounds: if mlrs_mode == MlrsFireMode::None {
                ind.mrsi_max_rounds
            } else {
                0
            },
            charge_count: if mlrs_mode == MlrsFireMode::None {
                charge_count
            } else {
                0
            },
            salvo_presets: ind.salvo_presets.clone(),
            max_targets: ind.max_targets.max(1),
            deploy_kind,
            can_fire_undeployed,
            has_pod_reload: ind.pod_reload.is_some(),
            ext_flags: rec.ext_flags,
            knocked_out: (rec.flags & FLAG_KNOCKED_OUT) != 0,
            own_pos: rec.pos,
            own_yaw_rad: rec.yaw_rad,
        })
    }

    #[must_use]
    pub fn is_deployed(&self) -> bool {
        (self.ext_flags & EXT_FLAG_DEPLOYED) != 0 || self.deploy_progress > 0.95
    }

    #[must_use]
    pub fn is_deploying(&self) -> bool {
        (self.ext_flags & EXT_FLAG_DEPLOYING) != 0
    }

    #[must_use]
    pub fn is_undeploying(&self) -> bool {
        (self.ext_flags & EXT_FLAG_UNDEPLOYING) != 0
    }

    #[must_use]
    pub fn is_salvo_or_mrsi_active(&self) -> bool {
        (self.ext_flags & (EXT_FLAG_SALVO_ACTIVE | EXT_FLAG_MRSI_ACTIVE)) != 0
    }

    #[must_use]
    pub fn needs_deploy_to_fire(&self) -> bool {
        self.deploy_kind != DeployKind::None && !self.can_fire_undeployed && !self.is_deployed()
    }

    #[must_use]
    pub fn default_fire_mode(&self) -> u8 {
        match self.mlrs_mode {
            MlrsFireMode::None => 0,
            MlrsFireMode::AreaCreepingSalvo => 2,
            MlrsFireMode::MultiTargetGmlrs => 4,
        }
    }

    #[must_use]
    pub fn default_salvo_count(&self) -> u8 {
        self.salvo_presets
            .iter()
            .copied()
            .find(|&n| n >= 6)
            .or_else(|| self.salvo_presets.first().copied())
            .unwrap_or(6)
    }
}

#[derive(Clone, Debug)]
pub struct SavedArtyPlan {
    pub fire_mode: u8,
    pub arc: u8,
    pub charge_index: u8,
    pub mrsi_rounds: u8,
    pub salvo_count: u8,
    pub zone_radius_m: f32,
    pub target_a: Option<[f64; 3]>,
    pub target_b: Option<[f64; 3]>,
    pub extra_targets: Vec<[f64; 3]>,
}

impl SavedArtyPlan {
    #[must_use]
    pub fn for_caps(caps: &ArtyCapabilities) -> Self {
        Self {
            fire_mode: caps.default_fire_mode(),
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: caps.mrsi_max_rounds.clamp(0, 3),
            salvo_count: caps.default_salvo_count(),
            zone_radius_m: 40.0,
            target_a: None,
            target_b: None,
            extra_targets: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArtyBtnAction {
    ToggleView,
    ModePoint,
    ModeMrsi,
    ModeGradArea,
    ModeGradLine,
    ToggleArc,
    StepChargePrev,
    StepChargeNext,
    CycleCharge,
    CycleMrsi,
    StepSalvoPrev,
    StepSalvoNext,
    StepZonePrev,
    StepZoneNext,
    PopHimarsTarget,
    ToggleDeploy,
    ExecuteFire,
    ClearMarkers,
    StopMission,
}

#[derive(Clone, Debug)]
pub struct ArtyUiButton {
    pub action: ArtyBtnAction,
    pub rect: UiRect,
    pub label: String,
    pub key_hint: String,
    pub style: UiBtnStyle,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default)]
pub struct QaArtilleryPreview {
    pub solution: Option<IndirectSolutionMsg>,
    pub snapshot: Option<TacticalMapSnapshotMsg>,
    pub sample_tile: Option<DecodedSatTile>,
}

#[derive(Resource, Debug)]
pub struct ArtilleryMapState {
    pub open: bool,
    pub active_vehicle_id: Option<u32>,
    pub active_spec_id: String,
    pub deployed: bool,
    /// Strategic camera center in world coordinates `(x, z)` and yaw rotation (deg, default 180 = North up).
    pub center_x: f64,
    pub center_z: f64,
    pub cam_yaw_deg: f32,
    pub altitude_m: f32,
    pub ground_y: f64,
    /// Live cursor world point (`[x, y, z]`) when hovering over map.
    pub cursor_world: [f64; 3],
    /// Effective primary aim target (pinned `target_a` when set, otherwise `cursor_world`).
    pub target_world: [f64; 3],
    /// Explicitly pinned primary target (used by Grad Line A->B, HIMARS multi-target, and Space/Button fire).
    pub target_a: Option<[f64; 3]>,
    /// Secondary endpoint for BM-21 Grad Creeping Line (`mode == 3`).
    pub target_b: Option<[f64; 3]>,
    /// Additional targets for HIMARS Multi-Target (`mode == 4`, total with `target_a` <= `max_targets`).
    pub extra_targets: Vec<[f64; 3]>,
    /// `false` = Strategic (`58°`), `true` = Trajectory (`34°` oblique gun->target preview, `G`).
    pub trajectory_view: bool,
    pub dragging_creep_lmb: bool,
    pub rmb_press_origin: Option<Vec2>,
    pub last_rmb_cursor: Option<Vec2>,
    pub last_mmb_cursor: Option<Vec2>,
    pub last_cursor_px: Option<Vec2>,
    /// `0=SpgPoint, 1=SpgMrsi, 2=MlrsArea, 3=MlrsCreepingLine, 4=MlrsMultiTarget`.
    pub fire_mode: u8,
    /// `0=Low, 1=High`.
    pub arc: u8,
    /// `0..=7` or `0xFF` = Auto.
    pub charge_index: u8,
    pub mrsi_rounds: u8,
    pub salvo_count: u8,
    pub zone_radius_m: f32,
    pub aim_throttle_s: f32,
    pub force_aim_sync: bool,
    pub tile_req_throttle_s: f32,
    pub last_center_sent: Option<(i32, i32, u8)>,
    pub saved_plans: HashMap<(u32, String), SavedArtyPlan>,
    pub qa: QaArtilleryPreview,
}

impl Default for ArtilleryMapState {
    fn default() -> Self {
        Self {
            open: false,
            active_vehicle_id: None,
            active_spec_id: String::new(),
            deployed: false,
            center_x: 0.0,
            center_z: 0.0,
            cam_yaw_deg: 180.0,
            altitude_m: ARTY_ALT_DEFAULT_M,
            ground_y: -60.0,
            cursor_world: [0.0, -60.0, -80.0],
            target_world: [0.0, -60.0, -80.0],
            target_a: None,
            target_b: None,
            extra_targets: Vec::new(),
            trajectory_view: false,
            dragging_creep_lmb: false,
            rmb_press_origin: None,
            last_rmb_cursor: None,
            last_mmb_cursor: None,
            last_cursor_px: None,
            fire_mode: 0,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 6,
            zone_radius_m: 40.0,
            aim_throttle_s: 0.0,
            force_aim_sync: false,
            tile_req_throttle_s: 0.0,
            last_center_sent: None,
            saved_plans: HashMap::new(),
            qa: QaArtilleryPreview::default(),
        }
    }
}

impl ArtilleryMapState {
    #[must_use]
    pub fn all_himars_targets(&self) -> Vec<[f64; 3]> {
        let mut out = Vec::with_capacity(1 + self.extra_targets.len());
        if let Some(a) = self.target_a {
            out.push(a);
            out.extend_from_slice(&self.extra_targets);
        }
        out
    }

    pub fn clear_markers(&mut self) {
        self.target_a = None;
        self.target_b = None;
        self.extra_targets.clear();
        self.dragging_creep_lmb = false;
        self.force_aim_sync = true;
    }

    pub fn pop_last_himars_target(&mut self) -> bool {
        if self.extra_targets.pop().is_some() {
            self.force_aim_sync = true;
            return true;
        }
        if self.target_a.take().is_some() {
            self.force_aim_sync = true;
            return true;
        }
        false
    }

    /// Normalizes fire mode, arc, charge, MRSI, salvo, and pins to the active vehicle spec.
    pub fn normalize_for_caps(&mut self, caps: &ArtyCapabilities) {
        match caps.mlrs_mode {
            MlrsFireMode::None => {
                if caps.mrsi_max_rounds < 2 || (caps.ext_flags & EXT_FLAG_FCC_DISABLED) != 0 {
                    self.fire_mode = 0;
                    self.mrsi_rounds = 0;
                } else if self.fire_mode != 0 && self.fire_mode != 1 {
                    self.fire_mode = 0;
                }
                if self.fire_mode == 1 {
                    self.mrsi_rounds = self.mrsi_rounds.clamp(2, caps.mrsi_max_rounds);
                } else {
                    self.mrsi_rounds = 0;
                }
                self.target_b = None;
                self.extra_targets.clear();
            }
            MlrsFireMode::AreaCreepingSalvo => {
                if self.fire_mode != 2 && self.fire_mode != 3 {
                    self.fire_mode = 2;
                }
                if self.fire_mode == 2 {
                    self.target_b = None;
                }
                self.extra_targets.clear();
                self.mrsi_rounds = 0;
                if !caps.salvo_presets.is_empty() && !caps.salvo_presets.contains(&self.salvo_count)
                {
                    self.salvo_count = caps.default_salvo_count();
                }
                self.zone_radius_m = self.zone_radius_m.clamp(25.0, 90.0);
            }
            MlrsFireMode::MultiTargetGmlrs => {
                self.fire_mode = 4;
                self.mrsi_rounds = 0;
                self.target_b = None;
                let max_extra = usize::from(caps.max_targets.saturating_sub(1));
                self.extra_targets.truncate(max_extra);
            }
        }
        if !caps.allow_high_angle {
            self.arc = 0;
        }
        if caps.charge_count == 0
            || (self.charge_index != 0xFF && self.charge_index >= caps.charge_count)
        {
            self.charge_index = 0xFF;
        }
    }

    pub fn save_current_plan(&mut self) {
        if let Some(vid) = self.active_vehicle_id
            && !self.active_spec_id.is_empty()
        {
            self.saved_plans.insert(
                (vid, self.active_spec_id.clone()),
                SavedArtyPlan {
                    fire_mode: self.fire_mode,
                    arc: self.arc,
                    charge_index: self.charge_index,
                    mrsi_rounds: self.mrsi_rounds,
                    salvo_count: self.salvo_count,
                    zone_radius_m: self.zone_radius_m,
                    target_a: self.target_a,
                    target_b: self.target_b,
                    extra_targets: self.extra_targets.clone(),
                },
            );
        }
    }

    pub fn load_plan_for_caps(&mut self, caps: &ArtyCapabilities) {
        self.active_vehicle_id = Some(caps.vehicle_id);
        self.active_spec_id = caps.spec_id.clone();
        let plan = self
            .saved_plans
            .get(&(caps.vehicle_id, caps.spec_id.clone()))
            .cloned()
            .unwrap_or_else(|| SavedArtyPlan::for_caps(caps));
        self.fire_mode = plan.fire_mode;
        self.arc = plan.arc;
        self.charge_index = plan.charge_index;
        self.mrsi_rounds = plan.mrsi_rounds;
        self.salvo_count = plan.salvo_count;
        self.zone_radius_m = plan.zone_radius_m;
        self.target_a = plan.target_a;
        self.target_b = plan.target_b;
        self.extra_targets = plan.extra_targets;
        self.normalize_for_caps(caps);
    }

    #[must_use]
    pub fn build_aim_request(&self, caps: &ArtyCapabilities) -> IndirectAimRequestMsg {
        let target_a = self.target_a.unwrap_or(self.cursor_world);
        let target_b = if self.fire_mode == 3 {
            self.target_b
        } else {
            None
        };
        let extra_targets = if self.fire_mode == 4 && self.target_a.is_some() {
            let cap = usize::from(caps.max_targets.saturating_sub(1));
            self.extra_targets.iter().copied().take(cap).collect()
        } else {
            Vec::new()
        };
        IndirectAimRequestMsg {
            vehicle_id: caps.vehicle_id,
            mode: self.fire_mode,
            arc: if caps.allow_high_angle { self.arc } else { 0 },
            charge_index: if caps.charge_count > 0 {
                self.charge_index
            } else {
                0xFF
            },
            mrsi_rounds: if self.fire_mode == 1 {
                self.mrsi_rounds.clamp(2, caps.mrsi_max_rounds.max(2))
            } else {
                0
            },
            salvo_count: if caps.mlrs_mode == MlrsFireMode::AreaCreepingSalvo {
                self.salvo_count.max(1)
            } else {
                1
            },
            zone_radius_m: self.zone_radius_m.clamp(25.0, 90.0),
            target_a,
            target_b,
            extra_targets,
        }
    }
}

/// Samples decoded 64x64 satellite tile surface height (`top_y + 1.0`) at world `(wx, wz)`.
#[must_use]
pub fn sample_sat_tile_ground_y(
    tiles: &HashMap<(i32, i32), DecodedSatTile>,
    wx: f64,
    wz: f64,
) -> Option<f64> {
    let bx = wx.floor() as i32;
    let bz = wz.floor() as i32;
    let tx = bx.div_euclid(64);
    let tz = bz.div_euclid(64);
    let tile = tiles.get(&(tx, tz))?;
    let side = usize::from(tile.side_cells.max(1));
    let step = i32::from(tile.step_blocks.max(1));
    let lx = ((bx - tx * 64) / step).clamp(0, side.saturating_sub(1) as i32) as usize;
    let lz = ((bz - tz * 64) / step).clamp(0, side.saturating_sub(1) as i32) as usize;
    tile.top_y
        .get(lz * side + lx)
        .map(|&ty| f64::from(ty) + 1.0)
}

/// Human-readable Russian reason explaining why firing is currently blocked, or `None` if ready to fire.
#[must_use]
pub fn artillery_disabled_reason(
    caps: &ArtyCapabilities,
    fire_mode: u8,
    has_target_a: bool,
    has_target_b: bool,
    solution: Option<&IndirectSolutionMsg>,
) -> Option<&'static str> {
    if caps.knocked_out {
        return Some("МАШИНА ВЫВЕДЕНА ИЗ СТРОЯ");
    }
    if caps.is_salvo_or_mrsi_active() {
        return Some("ИДЁТ ОГНЕВАЯ ЗАДАЧА — НАЖМИТЕ СТОП");
    }
    if (caps.ext_flags & EXT_FLAG_POD_RELOADING) != 0 {
        return Some("ПЕРЕЗАРЯДКА ПАКЕТА");
    }
    if (caps.ext_flags & EXT_FLAG_POD_DISABLED) != 0 {
        return Some("ПУСКОВАЯ ПОВРЕЖДЕНА");
    }
    if (caps.ext_flags & EXT_FLAG_CAB_HAZARD) != 0 {
        return Some("УГРОЗА КАБИНЕ — ПОВЕРНИТЕ КОРПУС");
    }
    if (caps.ext_flags & EXT_FLAG_FCC_DISABLED) != 0 && fire_mode == 1 {
        return Some("СУО ПОВРЕЖДЕНО (MRSI НЕДОСТУПЕН)");
    }
    if caps.ammo_remaining == 0 {
        return Some("НЕТ БОЕПРИПАСОВ");
    }
    if caps.is_deploying() {
        return Some("РАЗВЁРТЫВАНИЕ ОПОР...");
    }
    if caps.is_undeploying() {
        return Some("СВЁРТЫВАНИЕ ОПОР...");
    }
    if fire_mode == 3 && (!has_target_a || !has_target_b) {
        return Some("УКАЖИТЕ ТОЧКИ А И Б ЛИНИИ ОГНЯ");
    }
    if fire_mode == 4 && !has_target_a {
        return Some("ОТМЕТЬТЕ МИНИМУМ ОДНУ ЦЕЛЬ (ЛКМ)");
    }
    if caps.needs_deploy_to_fire() {
        if (caps.ext_flags & EXT_FLAG_JACK_DISABLED) != 0 {
            return Some("ОПОРЫ ПОВРЕЖДЕНЫ");
        }
        return Some("НУЖНО РАЗВЕРНУТЬ ОПОРЫ [N]");
    }
    if let Some(sol) = solution
        && !sol.feasible
    {
        return Some(localized_reject_reason(sol.reject_reason));
    }
    if caps.reload_progress < 0.99 && caps.mlrs_mode == MlrsFireMode::None {
        return Some("ПЕРЕЗАРЯДКА ОРУДИЯ");
    }
    None
}

#[must_use]
pub fn localized_reject_reason(code: u8) -> &'static str {
    match code {
        1 => "ЦЕЛЬ ВНЕ МАКС. ДАЛЬНОСТИ",
        2 => "ЦЕЛЬ СЛИШКОМ БЛИЗКО",
        3 => "ПЕРЕКРЫТО РЕЛЬЕФОМ — СМЕНИТЕ ДУГУ",
        4 => "ВНЕ СЕКТОРА ГОРИЗОНТ. НАВЕДЕНИЯ",
        5 => "УГРОЗА КАБИНЕ — ПОВЕРНИТЕ КОРПУС",
        6 => "СУО ПОВРЕЖДЕНО",
        7 => "НУЖНО РАЗВЕРНУТЬ ОПОРЫ [N]",
        _ => "НЕТ РЕШЕНИЯ СТРЕЛЬБЫ",
    }
}

/// Computes the exact 3D strategic or trajectory camera `(pos, rot)` shared by rendering and cursor picking.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn compute_artillery_camera(
    center_x: f64,
    center_z: f64,
    ground_y: f64,
    cam_yaw_deg: f32,
    altitude_m: f32,
    trajectory_view: bool,
    gun_pos: [f64; 3],
    target_world: [f64; 3],
) -> (DVec3, bevy::math::Quat) {
    if trajectory_view {
        let gun = DVec3::from_array(gun_pos) + DVec3::Y * 2.2;
        let tgt = DVec3::from_array(target_world);
        let mid = (gun + tgt) * 0.5;
        let to_tgt = (tgt - gun).as_vec3();
        let horiz = Vec3::new(to_tgt.x, 0.0, to_tgt.z);
        let dist = horiz.length().clamp(40.0, 420.0);
        let side = Vec3::new(-horiz.z, 0.0, horiz.x).normalize_or(Vec3::X);
        let back = (-horiz).normalize_or(Vec3::Z);
        let pos = mid
            + DVec3::new(
                f64::from(side.x * dist * 0.52 + back.x * dist * 0.24),
                f64::from((dist * 0.36).clamp(24.0, 145.0)),
                f64::from(side.z * dist * 0.52 + back.z * dist * 0.24),
            );
        let look = glam::Vec3::new(
            (mid.x - pos.x) as f32,
            (mid.y - pos.y) as f32,
            (mid.z - pos.z) as f32,
        )
        .normalize_or(glam::Vec3::NEG_Z);
        let (yaw, pitch) = dir_to_mc_yaw_pitch(look);
        (pos, mc_orientation(yaw, pitch.clamp(8.0, 72.0), 0.0))
    } else {
        let alt = altitude_m.clamp(ARTY_ALT_MIN_M, ARTY_ALT_MAX_M);
        let pitch_deg = resolve_strategic_pitch_deg(alt);
        let pitch_rad = pitch_deg.to_radians();
        let back_dist = alt / pitch_rad.tan();
        let yaw_rad = cam_yaw_deg.to_radians();
        // MC yaw: forward = (-sin(yaw), 0, cos(yaw)); offset camera opposite forward so center sits at screen center.
        let fwd_x = -yaw_rad.sin();
        let fwd_z = yaw_rad.cos();
        let pos = DVec3::new(
            center_x - f64::from(fwd_x * back_dist),
            ground_y + f64::from(alt),
            center_z - f64::from(fwd_z * back_dist),
        );
        (pos, mc_orientation(cam_yaw_deg, pitch_deg, 0.0))
    }
}

/// Samples a clean 3D parabolic ballistic preview arc from `gun_pos` to `target_pos` for HUD projection.
#[must_use]
pub fn sample_ballistic_arc(
    gun_pos: [f64; 3],
    target_pos: [f64; 3],
    apex_y_opt: Option<f64>,
    high_arc: bool,
    steps: usize,
) -> Vec<[f64; 3]> {
    let n = steps.max(4);
    let dx = target_pos[0] - gun_pos[0];
    let dz = target_pos[2] - gun_pos[2];
    let horiz = dx.hypot(dz);
    let base_y = gun_pos[1].max(target_pos[1]);
    let default_h = if high_arc {
        (horiz * 0.42).clamp(18.0, 140.0)
    } else {
        (horiz * 0.16).clamp(8.0, 65.0)
    };
    let apex_y = apex_y_opt
        .filter(|y| y.is_finite() && *y > base_y + 2.0)
        .map(|y| y.min(base_y + 180.0))
        .unwrap_or(base_y + default_h);
    let start_y = gun_pos[1] + 2.4;
    let end_y = target_pos[1] + 0.3;
    let peak_above_mid = (apex_y - 0.5 * (start_y + end_y)).max(4.0);
    let mut out = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let t = i as f64 / n as f64;
        let x = gun_pos[0] + dx * t;
        let z = gun_pos[2] + dz * t;
        let lin_y = start_y + (end_y - start_y) * t;
        let arc_y = 4.0 * t * (1.0 - t) * peak_above_mid;
        out.push([x, lin_y + arc_y, z]);
    }
    out
}

/// Builds the Variant-2 top mode chips (strictly modes supported by THIS vehicle, never a global switcher).
#[must_use]
pub fn build_artillery_top_chips(
    w: f32,
    caps: &ArtyCapabilities,
    fire_mode: u8,
) -> Vec<ArtyUiButton> {
    let mut specs: Vec<(ArtyBtnAction, String, bool, bool)> = Vec::new();
    match caps.mlrs_mode {
        MlrsFireMode::None => {
            specs.push((
                ArtyBtnAction::ModePoint,
                "ТОЧКА".to_owned(),
                fire_mode == 0,
                true,
            ));
            if caps.mrsi_max_rounds >= 2 {
                let fcc_ok = (caps.ext_flags & EXT_FLAG_FCC_DISABLED) == 0;
                specs.push((
                    ArtyBtnAction::ModeMrsi,
                    format!("MRSI X{}", caps.mrsi_max_rounds),
                    fire_mode == 1,
                    fcc_ok,
                ));
            }
        }
        MlrsFireMode::AreaCreepingSalvo => {
            specs.push((
                ArtyBtnAction::ModeGradArea,
                "ЗОНА".to_owned(),
                fire_mode == 2,
                true,
            ));
            specs.push((
                ArtyBtnAction::ModeGradLine,
                "ЛИНИЯ А-Б".to_owned(),
                fire_mode == 3,
                true,
            ));
        }
        MlrsFireMode::MultiTargetGmlrs => {
            specs.push((
                ArtyBtnAction::PopHimarsTarget,
                "GMLRS ЦЕЛИ".to_owned(),
                true,
                true,
            ));
        }
    }
    let btn_h = 26.0;
    let gap = 6.0;
    let widths: Vec<f32> = specs
        .iter()
        .map(|(_, lbl, _, _)| (lbl.chars().count() as f32 * 9.5 + 24.0).clamp(76.0, 128.0))
        .collect();
    let total_w: f32 = widths.iter().sum::<f32>() + gap * (specs.len().saturating_sub(1) as f32);
    let mut x = (w - total_w) * 0.5;
    let y = 44.0;
    specs
        .into_iter()
        .zip(widths)
        .map(|((action, label, selected, enabled), bw)| {
            let rect = UiRect::new(x, y, bw, btn_h);
            x += bw + gap;
            ArtyUiButton {
                action,
                rect,
                label,
                key_hint: String::new(),
                style: if !enabled {
                    UiBtnStyle::Disabled
                } else if selected {
                    UiBtnStyle::Selected
                } else {
                    UiBtnStyle::Normal
                },
                enabled,
            }
        })
        .collect()
}

/// Builds the Variant-2 compact bottom olive control bar (single source of truth for click + draw).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn build_artillery_bar_buttons(
    w: f32,
    h: f32,
    caps: &ArtyCapabilities,
    fire_mode: u8,
    arc: u8,
    charge_index: u8,
    mrsi_rounds: u8,
    salvo_count: u8,
    zone_radius_m: f32,
    trajectory_view: bool,
    target_count: usize,
    has_target_a: bool,
    has_target_b: bool,
    solution: Option<&IndirectSolutionMsg>,
) -> (UiRect, Vec<ArtyUiButton>) {
    let bar_h = 54.0;
    let bar_y = h - bar_h - 14.0;
    let btn_h = 34.0;
    let btn_y = bar_y + (bar_h - btn_h) * 0.5;
    let gap = 7.0;

    let mut items: Vec<(ArtyBtnAction, String, String, UiBtnStyle, bool, f32)> = Vec::new();

    // 1. Platform-specific fire-control buttons (left group).
    match caps.mlrs_mode {
        MlrsFireMode::None => {
            if caps.allow_high_angle {
                let lbl = if arc == 0 {
                    "ДУГА НИЗК"
                } else {
                    "ДУГА ВЫС"
                };
                items.push((
                    ArtyBtnAction::ToggleArc,
                    lbl.to_owned(),
                    "J".to_owned(),
                    if arc == 1 {
                        UiBtnStyle::Selected
                    } else {
                        UiBtnStyle::Normal
                    },
                    true,
                    112.0,
                ));
            }
            if caps.charge_count > 1 {
                let lbl = if charge_index == 0xFF {
                    "ЗАРЯД АВТО".to_owned()
                } else {
                    format!("ЗАРЯД {}/{}", charge_index + 1, caps.charge_count)
                };
                items.push((
                    ArtyBtnAction::CycleCharge,
                    lbl,
                    "Q/E".to_owned(),
                    if charge_index != 0xFF {
                        UiBtnStyle::Selected
                    } else {
                        UiBtnStyle::Normal
                    },
                    true,
                    124.0,
                ));
            }
            if caps.mrsi_max_rounds >= 2 {
                let fcc_ok = (caps.ext_flags & EXT_FLAG_FCC_DISABLED) == 0;
                let lbl = if fire_mode == 1 && mrsi_rounds >= 2 {
                    format!("MRSI X{mrsi_rounds}")
                } else {
                    "MRSI ВЫКЛ".to_owned()
                };
                items.push((
                    ArtyBtnAction::CycleMrsi,
                    lbl,
                    "TAB".to_owned(),
                    if !fcc_ok {
                        UiBtnStyle::Disabled
                    } else if fire_mode == 1 {
                        UiBtnStyle::Selected
                    } else {
                        UiBtnStyle::Normal
                    },
                    fcc_ok,
                    108.0,
                ));
            }
        }
        MlrsFireMode::AreaCreepingSalvo => {
            items.push((
                ArtyBtnAction::StepSalvoPrev,
                "-".to_owned(),
                String::new(),
                UiBtnStyle::Normal,
                true,
                30.0,
            ));
            items.push((
                ArtyBtnAction::StepSalvoNext,
                format!("ЗАЛП {salvo_count}"),
                "Q/E".to_owned(),
                UiBtnStyle::Selected,
                true,
                98.0,
            ));
            items.push((
                ArtyBtnAction::StepSalvoNext,
                "+".to_owned(),
                String::new(),
                UiBtnStyle::Normal,
                true,
                30.0,
            ));
            let mode_lbl = if fire_mode == 3 {
                "ЛИНИЯ А-Б".to_owned()
            } else {
                format!("ЗОНА R{:.0}М", zone_radius_m)
            };
            let mode_act = if fire_mode == 3 {
                ArtyBtnAction::ModeGradArea
            } else {
                ArtyBtnAction::ModeGradLine
            };
            items.push((
                mode_act,
                mode_lbl,
                "TAB".to_owned(),
                UiBtnStyle::Selected,
                true,
                118.0,
            ));
            if fire_mode == 2 {
                items.push((
                    ArtyBtnAction::StepZonePrev,
                    "R-".to_owned(),
                    String::new(),
                    UiBtnStyle::Normal,
                    zone_radius_m > 25.5,
                    34.0,
                ));
                items.push((
                    ArtyBtnAction::StepZoneNext,
                    "R+".to_owned(),
                    String::new(),
                    UiBtnStyle::Normal,
                    zone_radius_m < 89.5,
                    34.0,
                ));
            }
        }
        MlrsFireMode::MultiTargetGmlrs => {
            items.push((
                ArtyBtnAction::PopHimarsTarget,
                format!("ЦЕЛИ {}/{} [-1]", target_count, caps.max_targets),
                String::new(),
                if target_count > 0 {
                    UiBtnStyle::Normal
                } else {
                    UiBtnStyle::Disabled
                },
                target_count > 0,
                142.0,
            ));
            if caps.allow_high_angle {
                let lbl = if arc == 0 {
                    "ДУГА НИЗК"
                } else {
                    "ДУГА ВЫС"
                };
                items.push((
                    ArtyBtnAction::ToggleArc,
                    lbl.to_owned(),
                    "J".to_owned(),
                    if arc == 1 {
                        UiBtnStyle::Selected
                    } else {
                        UiBtnStyle::Normal
                    },
                    true,
                    110.0,
                ));
            }
        }
    }

    if caps.deploy_kind != DeployKind::None {
        let jack_broken = (caps.ext_flags & EXT_FLAG_JACK_DISABLED) != 0;
        let lbl = if jack_broken {
            "ОПОРЫ ПОВР.".to_owned()
        } else if caps.is_deploying() || caps.is_undeploying() {
            format!("ОПОРЫ {:.0}%", caps.deploy_progress * 100.0)
        } else if caps.is_deployed() {
            "ОПОРЫ ОК".to_owned()
        } else {
            "ОПОРЫ".to_owned()
        };
        let style = if jack_broken {
            UiBtnStyle::Disabled
        } else if caps.is_deployed() {
            UiBtnStyle::Selected
        } else {
            UiBtnStyle::Normal
        };
        items.push((
            ArtyBtnAction::ToggleDeploy,
            lbl,
            "N".to_owned(),
            style,
            !jack_broken,
            106.0,
        ));
    }

    // 2. View mode toggle (Variant 2 center: КАРТА / ТРАЕКТОРИЯ).
    items.push((
        ArtyBtnAction::ToggleView,
        if trajectory_view {
            "ТРАЕКТОРИЯ".to_owned()
        } else {
            "КАРТА 58°".to_owned()
        },
        "G".to_owned(),
        if trajectory_view {
            UiBtnStyle::Selected
        } else {
            UiBtnStyle::Normal
        },
        true,
        118.0,
    ));

    // 3. Separate Primary Fire button (Amber) + separate Clear Markers & Stop Mission buttons!
    let disabled_reason =
        artillery_disabled_reason(caps, fire_mode, has_target_a, has_target_b, solution);
    let can_fire = disabled_reason.is_none();
    let salvo_active = caps.is_salvo_or_mrsi_active();
    let fire_lbl = if caps.mlrs_mode != MlrsFireMode::None {
        "ПУСК"
    } else {
        "ОГОНЬ"
    };
    items.push((
        ArtyBtnAction::ExecuteFire,
        fire_lbl.to_owned(),
        "ПРОБЕЛ".to_owned(),
        if can_fire {
            UiBtnStyle::PrimaryAmber
        } else {
            UiBtnStyle::Disabled
        },
        can_fire,
        126.0,
    ));
    let has_any_marker = has_target_a || has_target_b || target_count > 0;
    items.push((
        ArtyBtnAction::ClearMarkers,
        "СБРОС".to_owned(),
        "C".to_owned(),
        if has_any_marker {
            UiBtnStyle::Normal
        } else {
            UiBtnStyle::Disabled
        },
        has_any_marker,
        82.0,
    ));
    items.push((
        ArtyBtnAction::StopMission,
        "СТОП".to_owned(),
        "BKSP".to_owned(),
        if salvo_active {
            UiBtnStyle::Danger
        } else {
            UiBtnStyle::Disabled
        },
        salvo_active,
        84.0,
    ));

    let raw_w: f32 = items.iter().map(|i| i.5).sum::<f32>()
        + gap * (items.len().saturating_sub(1) as f32)
        + 24.0;
    let max_bar_w = (w - 28.0).max(400.0);
    let scale = (max_bar_w / raw_w).min(1.0);
    let bar_w = (raw_w * scale).min(max_bar_w);
    let bar_x = (w - bar_w) * 0.5;
    let bar_rect = UiRect::new(bar_x, bar_y, bar_w, bar_h);

    let mut x = bar_x + 12.0 * scale;
    let mut out = Vec::with_capacity(items.len());
    for (action, label, key_hint, style, enabled, bw) in items {
        let sw = bw * scale;
        out.push(ArtyUiButton {
            action,
            rect: UiRect::new(x, btn_y, sw, btn_h),
            label,
            key_hint,
            style,
            enabled,
        });
        x += sw + gap * scale;
    }
    (bar_rect, out)
}

/// Computes visible 64-block satellite tile coordinates around `(center_x, center_z)` (capped at 16).
#[must_use]
pub fn visible_sat_tile_coords(center_x: f64, center_z: f64, radius_tiles: i32) -> Vec<(i32, i32)> {
    let cx = (center_x / 64.0).floor() as i32;
    let cz = (center_z / 64.0).floor() as i32;
    let r = radius_tiles.clamp(0, 2);
    let mut out = Vec::with_capacity(((2 * r + 1) * (2 * r + 1)) as usize);
    for dz in -r..=r {
        for dx in -r..=r {
            if out.len() >= 16 {
                return out;
            }
            out.push((cx + dx, cz + dz));
        }
    }
    out
}

/// Generates a deterministic QA artillery tactical map preview (solution + strict anti-radar blips + synthetic sat tile).
#[must_use]
pub fn sample_qa_artillery_preview() -> QaArtilleryPreview {
    let side = 16usize;
    let mut rgb = Vec::with_capacity(side * side);
    let mut top_y = Vec::with_capacity(side * side);
    let mut surface_flags = Vec::with_capacity(side * side);
    for z in 0..side {
        for x in 0..side {
            let road = x == 7 || x == 8 || z == 8;
            let water = x >= 12 && z <= 5;
            if water {
                rgb.push([28, 72, 118]);
                surface_flags.push(1);
            } else if road {
                rgb.push([84, 82, 78]);
                surface_flags.push(4);
            } else {
                let shade = ((x * 5 + z * 7) % 18) as u8;
                rgb.push([48 + shade, 82 + shade, 42 + shade]);
                surface_flags.push(2);
            }
            top_y.push(-60);
        }
    }
    QaArtilleryPreview {
        solution: Some(IndirectSolutionMsg {
            vehicle_id: 1,
            feasible: true,
            reject_reason: 0,
            resolved_charge: 2,
            target_yaw_rad: 0.14,
            target_pitch_rad: 0.62,
            flight_time_s: 14.8,
            apex_y: 28.0,
            disp_long_m: 18.5,
            disp_lat_m: 9.2,
            aim_bloom: 0.12,
            obstacle_hit: None,
            mrsi_schedule: vec![],
            salvo_first_impact_s: 14.8,
            salvo_last_impact_s: 19.2,
        }),
        snapshot: Some(TacticalMapSnapshotMsg {
            server_tick: 1200,
            blips: vec![
                MapBlip {
                    id: 1,
                    team: 1,
                    unit_kind: 1,
                    pos: [0.0, -60.0, 8.0],
                    yaw_rad: 0.0,
                    remaining_s: 30.0,
                },
                MapBlip {
                    id: 2,
                    team: 2,
                    unit_kind: 0,
                    pos: [12.0, -60.0, -76.0],
                    yaw_rad: 1.4,
                    remaining_s: 18.0,
                },
            ],
            laser_spots: vec![LaserSpotBlip {
                spotter_id: 4,
                pos: [12.0, -60.0, -76.0],
                remaining_s: 12.0,
            }],
        }),
        sample_tile: Some(DecodedSatTile {
            tile_x: 0,
            tile_z: -1,
            revision: 1,
            step_blocks: 4,
            side_cells: side as u8,
            rgb,
            top_y,
            surface_flags,
        }),
    }
}

fn close_artillery_map(arty: &mut ArtilleryMapState, conn: Option<&mut ClientConnection>) {
    arty.save_current_plan();
    arty.open = false;
    arty.trajectory_view = false;
    arty.dragging_creep_lmb = false;
    arty.rmb_press_origin = None;
    arty.last_rmb_cursor = None;
    arty.last_mmb_cursor = None;
    arty.last_center_sent = None;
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

fn step_salvo_preset(presets: &[u8], current: u8, delta: i32) -> u8 {
    if presets.is_empty() {
        return current.clamp(1, 40);
    }
    let idx = presets.iter().position(|&p| p == current).unwrap_or(0) as i32;
    let len = presets.len() as i32;
    let next = (idx + delta).rem_euclid(len) as usize;
    presets[next]
}

fn step_charge(current: u8, count: u8, delta: i32) -> u8 {
    if count <= 1 {
        return 0xFF;
    }
    // Sequence: [0xFF (Auto), 0, 1, ..., count - 1]
    let total = i32::from(count) + 1;
    let cur_pos = if current == 0xFF {
        0
    } else {
        (i32::from(current) + 1).clamp(1, total - 1)
    };
    let next = (cur_pos + delta).rem_euclid(total);
    if next == 0 { 0xFF } else { (next - 1) as u8 }
}

#[allow(clippy::too_many_arguments)]
fn apply_artillery_action(
    action: ArtyBtnAction,
    arty: &mut ArtilleryMapState,
    caps: &ArtyCapabilities,
    solution: Option<&IndirectSolutionMsg>,
    conn: &mut ClientConnection,
    sound_requests: &mut MessageWriter<PlaySoundRequest>,
) {
    match action {
        ArtyBtnAction::ToggleView => {
            if !arty.trajectory_view && arty.target_a.is_none() {
                arty.target_a = Some(arty.cursor_world);
                arty.target_world = arty.cursor_world;
                arty.force_aim_sync = true;
            }
            arty.trajectory_view = !arty.trajectory_view;
        }
        ArtyBtnAction::ModePoint => {
            if caps.mlrs_mode == MlrsFireMode::None {
                arty.fire_mode = 0;
                arty.mrsi_rounds = 0;
                arty.force_aim_sync = true;
            }
        }
        ArtyBtnAction::ModeMrsi => {
            if caps.mlrs_mode == MlrsFireMode::None
                && caps.mrsi_max_rounds >= 2
                && (caps.ext_flags & EXT_FLAG_FCC_DISABLED) == 0
            {
                arty.fire_mode = 1;
                arty.mrsi_rounds = caps.mrsi_max_rounds;
                arty.force_aim_sync = true;
            }
        }
        ArtyBtnAction::CycleMrsi => {
            if caps.mlrs_mode == MlrsFireMode::None
                && caps.mrsi_max_rounds >= 2
                && (caps.ext_flags & EXT_FLAG_FCC_DISABLED) == 0
            {
                if arty.fire_mode != 1 {
                    arty.fire_mode = 1;
                    arty.mrsi_rounds = 2;
                } else if arty.mrsi_rounds < caps.mrsi_max_rounds {
                    arty.mrsi_rounds += 1;
                } else {
                    arty.fire_mode = 0;
                    arty.mrsi_rounds = 0;
                }
                arty.force_aim_sync = true;
            }
        }
        ArtyBtnAction::ModeGradArea => {
            if caps.mlrs_mode == MlrsFireMode::AreaCreepingSalvo {
                arty.fire_mode = 2;
                arty.target_b = None;
                arty.dragging_creep_lmb = false;
                arty.force_aim_sync = true;
            }
        }
        ArtyBtnAction::ModeGradLine => {
            if caps.mlrs_mode == MlrsFireMode::AreaCreepingSalvo {
                arty.fire_mode = 3;
                arty.force_aim_sync = true;
            }
        }
        ArtyBtnAction::ToggleArc => {
            if caps.allow_high_angle {
                arty.arc ^= 1;
                arty.force_aim_sync = true;
            }
        }
        ArtyBtnAction::StepChargePrev => {
            if caps.charge_count > 1 {
                arty.charge_index = step_charge(arty.charge_index, caps.charge_count, -1);
                arty.force_aim_sync = true;
            }
        }
        ArtyBtnAction::StepChargeNext | ArtyBtnAction::CycleCharge => {
            if caps.charge_count > 1 {
                arty.charge_index = step_charge(arty.charge_index, caps.charge_count, 1);
                arty.force_aim_sync = true;
            }
        }
        ArtyBtnAction::StepSalvoPrev => {
            if !caps.salvo_presets.is_empty() {
                arty.salvo_count = step_salvo_preset(&caps.salvo_presets, arty.salvo_count, -1);
                arty.force_aim_sync = true;
            }
        }
        ArtyBtnAction::StepSalvoNext => {
            if !caps.salvo_presets.is_empty() {
                arty.salvo_count = step_salvo_preset(&caps.salvo_presets, arty.salvo_count, 1);
                arty.force_aim_sync = true;
            }
        }
        ArtyBtnAction::StepZonePrev => {
            arty.zone_radius_m = (arty.zone_radius_m - 5.0).clamp(25.0, 90.0);
            arty.force_aim_sync = true;
        }
        ArtyBtnAction::StepZoneNext => {
            arty.zone_radius_m = (arty.zone_radius_m + 5.0).clamp(25.0, 90.0);
            arty.force_aim_sync = true;
        }
        ArtyBtnAction::PopHimarsTarget => {
            arty.pop_last_himars_target();
        }
        ArtyBtnAction::ToggleDeploy => {
            if caps.deploy_kind != DeployKind::None
                && (caps.ext_flags & EXT_FLAG_JACK_DISABLED) == 0
            {
                let want_deploy = !(caps.is_deployed() || caps.is_deploying());
                arty.deployed = want_deploy;
                let _ = send_sector0_client_message(
                    conn,
                    &ClientMessage::DeployToggle(DeployToggleMsg {
                        vehicle_id: caps.vehicle_id,
                        deploy: want_deploy,
                    }),
                );
                sound_requests.write(PlaySoundRequest {
                    relative_path: "artillery/spade_hydraulics.ogg".to_owned(),
                });
            }
        }
        ArtyBtnAction::ClearMarkers => {
            arty.clear_markers();
        }
        ArtyBtnAction::StopMission => {
            let _ = send_sector0_client_message(
                conn,
                &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
                    vehicle_id: caps.vehicle_id,
                    action: 1, // Cancel active mission ONLY (does not wipe markers)
                }),
            );
        }
        ArtyBtnAction::ExecuteFire => {
            if arty.target_a.is_none() && matches!(arty.fire_mode, 0..=2) {
                arty.target_a = Some(arty.cursor_world);
                arty.target_world = arty.cursor_world;
            }
            let reason = artillery_disabled_reason(
                caps,
                arty.fire_mode,
                arty.target_a.is_some(),
                arty.target_b.is_some(),
                solution,
            );
            if reason.is_none() {
                let aim = arty.build_aim_request(caps);
                let _ = send_sector0_client_message(conn, &ClientMessage::IndirectAimRequest(aim));
                let _ = send_sector0_client_message(
                    conn,
                    &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
                        vehicle_id: caps.vehicle_id,
                        action: 0,
                    }),
                );
                arty.aim_throttle_s = 0.0;
                arty.force_aim_sync = false;
            }
        }
    }
    sound_requests.write(PlaySoundRequest {
        relative_path: "radio/button_press.ogg".to_owned(),
    });
}

#[allow(clippy::too_many_arguments)]
pub fn poll_artillery_controls(
    time: Res<Time>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut wheel: MessageReader<MouseWheel>,
    window_q: Query<&Window, With<PrimaryWindow>>,
    guard: ArtilleryUiGuard,
    world_state: Res<Sector0ClientWorldState>,
    player_q: Query<&PhysicsTransform, With<Player>>,
    mut connections: Query<&mut ClientConnection>,
    mut arty: ResMut<ArtilleryMapState>,
    mut hud_vis: Option<ResMut<HudVisibility>>,
    mut hid_crosshair: Local<bool>,
    mut sound_requests: MessageWriter<PlaySoundRequest>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.25);
    let wheel_y: f32 = wheel.read().map(|e| e.y).sum();

    let seated_vid = guard.vehicle_ctrl.seated_vehicle_id;
    let active_caps: Option<ArtyCapabilities> = seated_vid
        .and_then(|vid| world_state.vehicles.get(&vid))
        .and_then(|rec| {
            let spec = guard.catalog.get(&rec.spec_id)?;
            ArtyCapabilities::from_vehicle(spec, rec)
        });

    if let Some(ref caps) = active_caps {
        arty.deployed = caps.is_deployed();
    }

    // Auto-close M map if player unseated, vehicle despawned, or vehicle knocked out.
    if arty.open && arty.qa.solution.is_none() {
        let valid = active_caps.as_ref().is_some_and(|c| !c.knocked_out);
        if !valid {
            let mut conn_opt = connections.iter_mut().next();
            close_artillery_map(&mut arty, conn_opt.as_deref_mut());
        }
    }

    if arty.open {
        if let Some(vis) = hud_vis.as_mut() {
            vis.set_if_neq(HudVisibility::Hidden);
        }
        *hid_crosshair = true;
    } else if *hid_crosshair {
        if !guard.vehicle_ctrl.is_seated()
            && !guard.uav.is_live_feed()
            && let Some(vis) = hud_vis.as_mut()
        {
            vis.set_if_neq(HudVisibility::Shown);
        }
        *hid_crosshair = false;
    }

    let screen_open = guard.screens.as_ref().is_some_and(|s| !s.is_empty())
        || guard
            .screen_state
            .as_deref()
            .is_some_and(|s| *s != Screen::None);
    if screen_open
        || guard.uav.is_live_feed()
        || guard.uav.tablet_open
        || guard.uav.launcher_panel_open
        || guard.radio.radio_panel_open
        || guard.radio.ew_panel_open
        || guard.gear_ui.is_open()
        || guard.inf.med_inspect_open
    {
        return;
    }

    // Spot target (`X` or `MMB` outside map) works on foot and in vehicles.
    if (keys.just_pressed(KeyCode::KeyX)
        || (!arty.open && buttons.just_pressed(MouseButton::Middle)))
        && let Some(mut conn) = connections.iter_mut().next()
        && let Some(ptf) = player_q.iter().next()
    {
        let dir = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch());
        let _ = send_sector0_client_message(
            &mut conn,
            &ClientMessage::SpotTargetRequest(SpotTargetRequestMsg {
                eye_pos: [
                    ptf.translation.x,
                    ptf.translation.y + 1.62,
                    ptf.translation.z,
                ],
                look_dir: [dir.x, dir.y, dir.z],
                flags: 0,
            }),
        );
    }

    // Deploy toggle (`N`) & Pod Reload (`O`) strictly gated by active vehicle spec!
    if let (Some(caps), Some(mut conn)) = (active_caps.as_ref(), connections.iter_mut().next()) {
        if keys.just_pressed(KeyCode::KeyN)
            && caps.deploy_kind != DeployKind::None
            && (caps.ext_flags & EXT_FLAG_JACK_DISABLED) == 0
        {
            let want_deploy = !(caps.is_deployed() || caps.is_deploying());
            arty.deployed = want_deploy;
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::DeployToggle(DeployToggleMsg {
                    vehicle_id: caps.vehicle_id,
                    deploy: want_deploy,
                }),
            );
            sound_requests.write(PlaySoundRequest {
                relative_path: "artillery/spade_hydraulics.ogg".to_owned(),
            });
        }
        if keys.just_pressed(KeyCode::KeyO) && caps.has_pod_reload {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
                    vehicle_id: caps.vehicle_id,
                    action: 2,
                }),
            );
            sound_requests.write(PlaySoundRequest {
                relative_path: "mlrs/crane_reload.ogg".to_owned(),
            });
        }
    }

    // Toggle Artillery Tactical Map (`M`): gated strictly by `active_caps` (seated, !knocked_out, supports_artillery_map).
    if keys.just_pressed(KeyCode::KeyM) {
        if arty.open {
            let mut conn_opt = connections.iter_mut().next();
            close_artillery_map(&mut arty, conn_opt.as_deref_mut());
            return;
        }
        if let Some(caps) = active_caps.as_ref()
            && !caps.knocked_out
        {
            arty.open = true;
            arty.load_plan_for_caps(caps);
            let fwd_x = -f64::from(caps.own_yaw_rad.sin());
            let fwd_z = -f64::from(caps.own_yaw_rad.cos());
            arty.center_x = caps.own_pos[0] + fwd_x * 42.0;
            arty.center_z = caps.own_pos[2] + fwd_z * 42.0;
            arty.ground_y = caps.own_pos[1];
            arty.altitude_m = ARTY_ALT_DEFAULT_M;
            arty.cam_yaw_deg = 180.0;
            arty.trajectory_view = false;
            arty.cursor_world = [arty.center_x, arty.ground_y, arty.center_z];
            arty.target_world = arty.target_a.unwrap_or(arty.cursor_world);
            arty.force_aim_sync = true;
        }
        return;
    }

    if !arty.open {
        arty.last_rmb_cursor = None;
        arty.last_mmb_cursor = None;
        // Direct manual quadrant controls outside map (Arrows + Y charge + J arc) when seated in indirect vehicle.
        if let (Some(caps), Some(mut conn)) = (active_caps.as_ref(), connections.iter_mut().next())
        {
            let mut changed = false;
            if keys.just_pressed(KeyCode::KeyY) && caps.charge_count > 1 {
                arty.charge_index = step_charge(arty.charge_index, caps.charge_count, 1);
                changed = true;
            }
            if keys.just_pressed(KeyCode::KeyJ) && caps.allow_high_angle {
                arty.arc ^= 1;
                changed = true;
            }
            let az_step = (if keys.pressed(KeyCode::ArrowRight) {
                1.0
            } else if keys.pressed(KeyCode::ArrowLeft) {
                -1.0
            } else {
                0.0
            }) * 0.25
                * dt;
            let el_step = (if keys.pressed(KeyCode::ArrowUp) {
                1.0
            } else if keys.pressed(KeyCode::ArrowDown) {
                -1.0
            } else {
                0.0
            }) * 0.25
                * dt;
            if changed || az_step.abs() > 1e-5 || el_step.abs() > 1e-5 {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::ManualQuadrantInput(ManualQuadrantInputMsg {
                        vehicle_id: caps.vehicle_id,
                        charge_index: arty.charge_index,
                        arc: arty.arc,
                        salvo_count: arty.salvo_count,
                        azimuth_delta_rad: az_step,
                        elevation_delta_rad: el_step,
                    }),
                );
            }
        }
        return;
    }

    if keys.just_pressed(KeyCode::Escape) {
        keys.clear_just_pressed(KeyCode::Escape);
        let mut conn_opt = connections.iter_mut().next();
        close_artillery_map(&mut arty, conn_opt.as_deref_mut());
        return;
    }

    let caps = active_caps.unwrap_or_default();
    if arty.active_vehicle_id != Some(caps.vehicle_id) && caps.vehicle_id != 0 {
        arty.load_plan_for_caps(&caps);
    } else {
        arty.normalize_for_caps(&caps);
    }
    let live_solution = arty
        .qa
        .solution
        .clone()
        .or_else(|| world_state.indirect_solution.clone());

    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);

    // Pan along camera axes (WASD / Arrows).
    let pan_speed = f64::from(arty.altitude_m) * 0.72 * f64::from(dt);
    let yaw_rad = arty.cam_yaw_deg.to_radians();
    let fwd_x = f64::from(-yaw_rad.sin());
    let fwd_z = f64::from(yaw_rad.cos());
    let right_x = -fwd_z;
    let right_z = fwd_x;
    if keys.pressed(KeyCode::KeyW) || keys.pressed(KeyCode::ArrowUp) {
        arty.center_x += fwd_x * pan_speed;
        arty.center_z += fwd_z * pan_speed;
    }
    if keys.pressed(KeyCode::KeyS) || keys.pressed(KeyCode::ArrowDown) {
        arty.center_x -= fwd_x * pan_speed;
        arty.center_z -= fwd_z * pan_speed;
    }
    if keys.pressed(KeyCode::KeyD) || keys.pressed(KeyCode::ArrowRight) {
        arty.center_x += right_x * pan_speed;
        arty.center_z += right_z * pan_speed;
    }
    if keys.pressed(KeyCode::KeyA) || keys.pressed(KeyCode::ArrowLeft) {
        arty.center_x -= right_x * pan_speed;
        arty.center_z -= right_z * pan_speed;
    }

    // Wheel zoom (or Shift+Wheel zone radius on Grad Area).
    if wheel_y.abs() > 0.01 {
        if shift && caps.mlrs_mode == MlrsFireMode::AreaCreepingSalvo && arty.fire_mode == 2 {
            arty.zone_radius_m = (arty.zone_radius_m + wheel_y.signum() * 5.0).clamp(25.0, 90.0);
            arty.force_aim_sync = true;
        } else {
            arty.altitude_m =
                (arty.altitude_m - wheel_y * 8.0).clamp(ARTY_ALT_MIN_M, ARTY_ALT_MAX_M);
        }
    }
    if keys.pressed(KeyCode::Equal) {
        arty.altitude_m = (arty.altitude_m - 60.0 * dt).clamp(ARTY_ALT_MIN_M, ARTY_ALT_MAX_M);
    }
    if keys.pressed(KeyCode::Minus) {
        arty.altitude_m = (arty.altitude_m + 60.0 * dt).clamp(ARTY_ALT_MIN_M, ARTY_ALT_MAX_M);
    }

    let (viewport_px, cursor_px) = window_q
        .iter()
        .next()
        .map(|w| (Vec2::new(w.width(), w.height()), w.cursor_position()))
        .unwrap_or((Vec2::new(1280.0, 720.0), None));
    arty.last_cursor_px = cursor_px;

    let (bar_rect, bar_buttons) = build_artillery_bar_buttons(
        viewport_px.x,
        viewport_px.y,
        &caps,
        arty.fire_mode,
        arty.arc,
        arty.charge_index,
        arty.mrsi_rounds,
        arty.salvo_count,
        arty.zone_radius_m,
        arty.trajectory_view,
        arty.all_himars_targets().len(),
        arty.target_a.is_some(),
        arty.target_b.is_some(),
        live_solution.as_ref(),
    );
    let top_chips = build_artillery_top_chips(viewport_px.x, &caps, arty.fire_mode);
    let top_header_rect = UiRect::new(viewport_px.x * 0.5 - 320.0, 8.0, 640.0, 68.0);

    // Check clickable UI buttons BEFORE map click handling so UI clicks never leak onto terrain!
    let over_ui = cursor_px.is_some_and(|p| {
        bar_rect.contains(p)
            || top_header_rect.contains(p)
            || bar_buttons.iter().any(|b| b.rect.contains(p))
            || top_chips.iter().any(|b| b.rect.contains(p))
    });

    if buttons.just_pressed(MouseButton::Left)
        && let Some(cpos) = cursor_px
        && let Some(btn) = bar_buttons
            .iter()
            .chain(top_chips.iter())
            .find(|b| b.rect.contains(cpos))
    {
        if btn.enabled
            && let Some(mut conn) = connections.iter_mut().next()
        {
            apply_artillery_action(
                btn.action,
                &mut arty,
                &caps,
                live_solution.as_ref(),
                &mut conn,
                &mut sound_requests,
            );
        }
        return;
    }

    // Compute camera & ground picking.
    let (cam_pos, cam_rot) = compute_artillery_camera(
        arty.center_x,
        arty.center_z,
        arty.ground_y,
        arty.cam_yaw_deg,
        arty.altitude_m,
        arty.trajectory_view,
        caps.own_pos,
        arty.target_world,
    );

    let mut cursor_hit: Option<[f64; 3]> = None;
    if let Some(cpos) = cursor_px {
        // MMB drag -> pan strategic map.
        if buttons.pressed(MouseButton::Middle) {
            if let Some(prev) = arty.last_mmb_cursor {
                let d = cpos - prev;
                let world_per_px =
                    f64::from(arty.altitude_m) * 1.15 / f64::from(viewport_px.y.max(1.0));
                arty.center_x -= (right_x * f64::from(d.x) - fwd_x * f64::from(d.y)) * world_per_px;
                arty.center_z -= (right_z * f64::from(d.x) - fwd_z * f64::from(d.y)) * world_per_px;
            }
            arty.last_mmb_cursor = Some(cpos);
        } else {
            arty.last_mmb_cursor = None;
        }

        // RMB drag -> rotate strategic yaw; RMB tap in HIMARS -> remove nearest pin!
        if buttons.just_pressed(MouseButton::Right) {
            arty.rmb_press_origin = Some(cpos);
            arty.last_rmb_cursor = Some(cpos);
        } else if buttons.pressed(MouseButton::Right) {
            if let Some(prev) = arty.last_rmb_cursor {
                let dx = cpos.x - prev.x;
                if arty
                    .rmb_press_origin
                    .is_some_and(|orig| cpos.distance(orig) > 4.0)
                {
                    arty.cam_yaw_deg = (arty.cam_yaw_deg + dx * 0.28).rem_euclid(360.0);
                }
            }
            arty.last_rmb_cursor = Some(cpos);
        } else if buttons.just_released(MouseButton::Right) {
            if let Some(orig) = arty.rmb_press_origin.take()
                && cpos.distance(orig) <= 5.0
                && !over_ui
                && arty.fire_mode == 4
            {
                // Remove nearest HIMARS pin within 26 px.
                let pins = arty.all_himars_targets();
                let mut best: Option<(usize, f32)> = None;
                for (i, pt) in pins.iter().enumerate() {
                    if let Some(sp) = world_to_screen_px(
                        *pt,
                        cam_pos,
                        cam_rot,
                        ARTY_FOV_DEG.to_radians(),
                        viewport_px,
                    ) {
                        let d = sp.distance(cpos);
                        if d <= 26.0 && best.is_none_or(|(_, bd)| d < bd) {
                            best = Some((i, d));
                        }
                    }
                }
                if let Some((idx, _)) = best {
                    if idx == 0 {
                        arty.target_a = if arty.extra_targets.is_empty() {
                            None
                        } else {
                            Some(arty.extra_targets.remove(0))
                        };
                    } else if idx - 1 < arty.extra_targets.len() {
                        arty.extra_targets.remove(idx - 1);
                    }
                    arty.force_aim_sync = true;
                }
            }
            arty.last_rmb_cursor = None;
        }

        if !over_ui {
            cursor_hit = cursor_to_ground_plane(
                cpos,
                viewport_px,
                cam_pos,
                cam_rot,
                ARTY_FOV_DEG.to_radians(),
                arty.ground_y,
            );
        }
    } else {
        arty.last_rmb_cursor = None;
        arty.last_mmb_cursor = None;
        arty.rmb_press_origin = None;
    }

    if let Some(mut hit) = cursor_hit {
        if let Some(ty) = sample_sat_tile_ground_y(&world_state.map_tiles, hit[0], hit[2]) {
            hit[1] = ty;
        }
        arty.cursor_world = hit;
    } else {
        arty.cursor_world = [arty.center_x, arty.ground_y, arty.center_z];
    }
    arty.target_world = arty.target_a.unwrap_or(arty.cursor_world);

    let Some(mut conn) = connections.iter_mut().next() else {
        return;
    };

    // Keyboard shortcuts matching Java `ArtilleryMapScreen.java`.
    if keys.just_pressed(KeyCode::KeyG) {
        apply_artillery_action(
            ArtyBtnAction::ToggleView,
            &mut arty,
            &caps,
            live_solution.as_ref(),
            &mut conn,
            &mut sound_requests,
        );
    }
    if keys.just_pressed(KeyCode::KeyJ) {
        apply_artillery_action(
            ArtyBtnAction::ToggleArc,
            &mut arty,
            &caps,
            live_solution.as_ref(),
            &mut conn,
            &mut sound_requests,
        );
    }
    if keys.just_pressed(KeyCode::KeyY) && caps.charge_count > 1 {
        apply_artillery_action(
            ArtyBtnAction::CycleCharge,
            &mut arty,
            &caps,
            live_solution.as_ref(),
            &mut conn,
            &mut sound_requests,
        );
    }
    if keys.just_pressed(KeyCode::KeyQ) {
        if caps.mlrs_mode == MlrsFireMode::AreaCreepingSalvo {
            apply_artillery_action(
                ArtyBtnAction::StepSalvoPrev,
                &mut arty,
                &caps,
                live_solution.as_ref(),
                &mut conn,
                &mut sound_requests,
            );
        } else if caps.charge_count > 1 {
            apply_artillery_action(
                ArtyBtnAction::StepChargePrev,
                &mut arty,
                &caps,
                live_solution.as_ref(),
                &mut conn,
                &mut sound_requests,
            );
        }
    }
    if keys.just_pressed(KeyCode::KeyE) {
        keys.clear_just_pressed(KeyCode::KeyE);
        if caps.mlrs_mode == MlrsFireMode::AreaCreepingSalvo {
            apply_artillery_action(
                ArtyBtnAction::StepSalvoNext,
                &mut arty,
                &caps,
                live_solution.as_ref(),
                &mut conn,
                &mut sound_requests,
            );
        } else if caps.charge_count > 1 {
            apply_artillery_action(
                ArtyBtnAction::StepChargeNext,
                &mut arty,
                &caps,
                live_solution.as_ref(),
                &mut conn,
                &mut sound_requests,
            );
        }
    }
    if keys.just_pressed(KeyCode::Tab) {
        match caps.mlrs_mode {
            MlrsFireMode::None => {
                if caps.mrsi_max_rounds >= 2 {
                    apply_artillery_action(
                        ArtyBtnAction::CycleMrsi,
                        &mut arty,
                        &caps,
                        live_solution.as_ref(),
                        &mut conn,
                        &mut sound_requests,
                    );
                } else if caps.allow_high_angle {
                    apply_artillery_action(
                        ArtyBtnAction::ToggleArc,
                        &mut arty,
                        &caps,
                        live_solution.as_ref(),
                        &mut conn,
                        &mut sound_requests,
                    );
                }
            }
            MlrsFireMode::AreaCreepingSalvo => {
                let act = if arty.fire_mode == 3 {
                    ArtyBtnAction::ModeGradArea
                } else {
                    ArtyBtnAction::ModeGradLine
                };
                apply_artillery_action(
                    act,
                    &mut arty,
                    &caps,
                    live_solution.as_ref(),
                    &mut conn,
                    &mut sound_requests,
                );
            }
            MlrsFireMode::MultiTargetGmlrs => {
                if caps.allow_high_angle {
                    apply_artillery_action(
                        ArtyBtnAction::ToggleArc,
                        &mut arty,
                        &caps,
                        live_solution.as_ref(),
                        &mut conn,
                        &mut sound_requests,
                    );
                }
            }
        }
    }
    // 1..5 direct Grad salvo presets.
    if caps.mlrs_mode == MlrsFireMode::AreaCreepingSalvo && !caps.salvo_presets.is_empty() {
        let digit_keys = [
            KeyCode::Digit1,
            KeyCode::Digit2,
            KeyCode::Digit3,
            KeyCode::Digit4,
            KeyCode::Digit5,
        ];
        for (idx, kc) in digit_keys.iter().enumerate() {
            if keys.just_pressed(*kc)
                && let Some(&preset) = caps.salvo_presets.get(idx)
            {
                arty.salvo_count = preset;
                arty.force_aim_sync = true;
            }
        }
    }

    // Distinct Clear Markers (`C` / `Delete`) vs Stop Active Mission (`Backspace`).
    if keys.just_pressed(KeyCode::KeyC) || keys.just_pressed(KeyCode::Delete) {
        apply_artillery_action(
            ArtyBtnAction::ClearMarkers,
            &mut arty,
            &caps,
            live_solution.as_ref(),
            &mut conn,
            &mut sound_requests,
        );
    }
    if keys.just_pressed(KeyCode::Backspace) {
        apply_artillery_action(
            ArtyBtnAction::StopMission,
            &mut arty,
            &caps,
            live_solution.as_ref(),
            &mut conn,
            &mut sound_requests,
        );
    }

    // Map LMB interactions (outside UI).
    if !over_ui && let Some(hit) = cursor_hit {
        if buttons.just_pressed(MouseButton::Left) {
            match arty.fire_mode {
                3 => {
                    // BM-21 Grad Creeping Line A -> B: 1st click pins A & starts drag for B.
                    arty.target_a = Some(hit);
                    arty.target_b = Some(hit);
                    arty.target_world = hit;
                    arty.dragging_creep_lmb = true;
                    arty.force_aim_sync = true;
                }
                4 => {
                    // HIMARS Multi-Target: pin A, then append up to max_targets.
                    if arty.target_a.is_none() {
                        arty.target_a = Some(hit);
                        arty.target_world = hit;
                    } else {
                        let max_extra = usize::from(caps.max_targets.saturating_sub(1));
                        if arty.extra_targets.len() < max_extra {
                            arty.extra_targets.push(hit);
                        } else if let Some(last) = arty.extra_targets.last_mut() {
                            *last = hit;
                        }
                    }
                    arty.force_aim_sync = true;
                    sound_requests.write(PlaySoundRequest {
                        relative_path: "ui/spot_hit.ogg".to_owned(),
                    });
                }
                _ => {
                    // SPG Point / MRSI / Grad Area: pin target, sync aim, and execute if ready & feasible.
                    arty.target_a = Some(hit);
                    arty.target_world = hit;
                    let aim = arty.build_aim_request(&caps);
                    let _ = send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::IndirectAimRequest(aim),
                    );
                    arty.aim_throttle_s = 0.0;
                    arty.force_aim_sync = false;
                    let reason = artillery_disabled_reason(
                        &caps,
                        arty.fire_mode,
                        true,
                        arty.target_b.is_some(),
                        live_solution.as_ref(),
                    );
                    if reason.is_none() {
                        let _ = send_sector0_client_message(
                            &mut conn,
                            &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
                                vehicle_id: caps.vehicle_id,
                                action: 0,
                            }),
                        );
                    }
                }
            }
        } else if arty.dragging_creep_lmb && buttons.pressed(MouseButton::Left) {
            arty.target_b = Some(hit);
            arty.force_aim_sync = true;
        }
    }
    if buttons.just_released(MouseButton::Left) && arty.dragging_creep_lmb {
        arty.dragging_creep_lmb = false;
        arty.force_aim_sync = true;
    }

    // Space / Enter execute fire order.
    if keys.just_pressed(KeyCode::Space) || keys.just_pressed(KeyCode::Enter) {
        apply_artillery_action(
            ArtyBtnAction::ExecuteFire,
            &mut arty,
            &caps,
            live_solution.as_ref(),
            &mut conn,
            &mut sound_requests,
        );
    }

    // 10 Hz or immediate `IndirectAimRequest` sync.
    arty.aim_throttle_s += dt;
    if (arty.force_aim_sync || arty.aim_throttle_s >= 0.10) && caps.vehicle_id != 0 {
        arty.aim_throttle_s = 0.0;
        arty.force_aim_sync = false;
        let aim = arty.build_aim_request(&caps);
        let _ = send_sector0_client_message(&mut conn, &ClientMessage::IndirectAimRequest(aim));
    }

    // Request visible satellite tiles + strategic chunk view center immediately on open/change and every 0.5 s.
    arty.tile_req_throttle_s += dt;
    let cx = (arty.center_x / 16.0).floor() as i32;
    let cz = (arty.center_z / 16.0).floor() as i32;
    let pitch_deg = if arty.trajectory_view {
        34.0
    } else {
        resolve_strategic_pitch_deg(arty.altitude_m)
    };
    let aspect = viewport_px.x / viewport_px.y.max(1.0);
    let stream_radius = compute_required_stream_radius_chunks(arty.altitude_m, pitch_deg, aspect);
    if arty.last_center_sent != Some((cx, cz, stream_radius))
        && (arty.last_center_sent.is_none() || arty.tile_req_throttle_s >= 0.35)
    {
        arty.last_center_sent = Some((cx, cz, stream_radius));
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
    if arty.tile_req_throttle_s >= 0.50 {
        arty.tile_req_throttle_s = 0.0;
        let coords = visible_sat_tile_coords(arty.center_x, arty.center_z, 1);
        let reqs: Vec<MapTileRequestEntry> = coords
            .into_iter()
            .map(|(tx, tz)| MapTileRequestEntry {
                tile_x: tx,
                tile_z: tz,
                known_revision: world_state
                    .map_tiles
                    .get(&(tx, tz))
                    .map(|t| t.revision)
                    .unwrap_or(0),
            })
            .collect();
        if !reqs.is_empty() {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::MapTilesRequest(MapTilesRequestMsg { tiles: reqs }),
            );
        }
    }
}

pub fn suppress_foot_input_during_artillery_map(
    arty: Res<ArtilleryMapState>,
    mut movement: Option<ResMut<MovementInput>>,
    mut attack: Option<ResMut<AttackInput>>,
) {
    if arty.open {
        if let Some(m) = movement.as_mut() {
            m.set_if_neq(MovementInput::EMPTY);
        }
        if let Some(a) = attack.as_mut() {
            a.down = false;
            a.presses = 0;
        }
    }
}

/// Java-matched 3D strategic artillery camera (`58°` pitch, rotatable yaw, `24..160m`) or oblique Trajectory view (`G`).
pub fn override_artillery_strategic_camera(
    arty: Res<ArtilleryMapState>,
    uav: Res<UavControlState>,
    world_state: Res<Sector0ClientWorldState>,
    vehicle_ctrl: Res<VehicleControlState>,
    mut origin_res: Option<ResMut<CameraOrigin>>,
    mut cam_q: Query<(&mut Transform, &mut GlobalTransform, &mut Projection), With<PlayerCamera>>,
) {
    if !arty.open || uav.is_live_feed() {
        return;
    }
    let Some((mut tf, mut gtf, mut proj)) = cam_q.iter_mut().next() else {
        return;
    };
    let gun_pos = vehicle_ctrl
        .seated_vehicle_id
        .and_then(|vid| world_state.vehicles.get(&vid))
        .map(|r| r.pos)
        .unwrap_or([arty.center_x, arty.ground_y, arty.center_z + 40.0]);
    let (cam_pos, cam_rot) = compute_artillery_camera(
        arty.center_x,
        arty.center_z,
        arty.ground_y,
        arty.cam_yaw_deg,
        arty.altitude_m,
        arty.trajectory_view,
        gun_pos,
        arty.target_world,
    );
    let origin = CameraOrigin::of(bevy::math::DVec3::new(cam_pos.x, cam_pos.y, cam_pos.z));
    if let Some(ref mut o) = origin_res {
        o.set_if_neq(origin);
    }
    tf.translation = Vec3::new(origin.offset.x, origin.offset.y, origin.offset.z);
    tf.rotation = cam_rot;
    if let Projection::Perspective(ref mut perspective) = *proj {
        perspective.fov = ARTY_FOV_DEG.to_radians();
    }
    *gtf = GlobalTransform::from(*tf);
}

pub fn register_artillery_camera(app: &mut App) {
    app.add_systems(
        PostUpdate,
        override_artillery_strategic_camera
            .after(override_vehicle_camera)
            .after(apply_infantry_camera_effects)
            .after(override_uav_camera)
            .before(CameraUpdateSystems),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_sat_tile_coords_returns_bounded_grid() {
        let coords = visible_sat_tile_coords(128.0, -64.0, 1);
        assert_eq!(coords.len(), 9);
        assert!(coords.contains(&(2, -1)));
        let large = visible_sat_tile_coords(0.0, 0.0, 5);
        assert!(large.len() <= 16);
    }

    #[test]
    fn theme_selects_nato_and_ru_correctly() {
        assert_eq!(
            ArtilleryTheme::for_spec("pzh_2000"),
            ArtilleryTheme::NatoSuo
        );
        assert_eq!(
            ArtilleryTheme::for_spec("msta_s_2s19m2"),
            ArtilleryTheme::RuAsuno
        );
        assert_eq!(
            ArtilleryTheme::for_spec("bm21_grad"),
            ArtilleryTheme::RuAsuno
        );
    }

    #[test]
    fn sat_tile_ground_y_samples_64m_tile_cells_accurately() {
        let mut tiles = HashMap::new();
        let mut top_y = vec![-60i16; 16 * 16];
        // Cell (3, 2) in tile (1, -1) corresponds to world x=[76..80), z=[-56..-52)
        top_y[2 * 16 + 3] = -42;
        tiles.insert(
            (1, -1),
            DecodedSatTile {
                tile_x: 1,
                tile_z: -1,
                revision: 1,
                step_blocks: 4,
                side_cells: 16,
                rgb: vec![[50, 90, 45]; 16 * 16],
                top_y,
                surface_flags: vec![2; 16 * 16],
            },
        );
        assert_eq!(sample_sat_tile_ground_y(&tiles, 77.5, -55.2), Some(-41.0));
        assert_eq!(sample_sat_tile_ground_y(&tiles, 65.0, -63.0), Some(-59.0));
    }

    #[test]
    fn capabilities_and_buttons_gate_strictly_by_platform() {
        let mut himars = ArtyCapabilities {
            vehicle_id: 10,
            spec_id: "m142_himars".to_owned(),
            mlrs_mode: MlrsFireMode::MultiTargetGmlrs,
            allow_high_angle: true,
            mrsi_max_rounds: 0,
            charge_count: 0,
            max_targets: 6,
            deploy_kind: DeployKind::HydraulicOutriggers,
            can_fire_undeployed: false,
            ammo_remaining: 6,
            ..Default::default()
        };
        let (_, btns) = build_artillery_bar_buttons(
            1280.0, 720.0, &himars, 4, 0, 0xFF, 0, 6, 40.0, false, 2, true, false, None,
        );
        assert!(
            btns.iter()
                .any(|b| b.action == ArtyBtnAction::PopHimarsTarget)
        );
        assert!(!btns.iter().any(|b| b.action == ArtyBtnAction::CycleMrsi));
        assert!(
            !btns
                .iter()
                .any(|b| b.action == ArtyBtnAction::StepSalvoNext)
        );
        // Undeployed HIMARS must disable ExecuteFire with clear reason.
        let fire_btn = btns
            .iter()
            .find(|b| b.action == ArtyBtnAction::ExecuteFire)
            .expect("fire button");
        assert!(!fire_btn.enabled);
        assert!(
            artillery_disabled_reason(&himars, 4, true, false, None)
                .is_some_and(|r| r.contains("ОПОРЫ"))
        );

        himars.ext_flags = EXT_FLAG_DEPLOYED;
        assert!(artillery_disabled_reason(&himars, 4, true, false, None).is_none());
    }
}
