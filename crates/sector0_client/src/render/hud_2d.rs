use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::ViewTarget;
use bevy::render::{ExtractSchedule, MainWorld, Render, RenderApp, RenderSystems};
use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Mat4, Quat, Vec3};
#[path = "foot_panel.rs"]
mod foot_panel;
#[path = "hotbar.rs"]
mod hotbar;
use mcrs_minecraft_client_options::{ClientOptions, VIEW_DISTANCE_DEFAULT};
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_engine_item::{Selected, Slots};
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_gui_scene::GuiPhase;
use mcrs_minecraft_gui_screen::WorldShown;
use mcrs_minecraft_item_component::{Count, CustomData, Kind};
use mcrs_minecraft_nbt::tag::NbtTag;
use mcrs_minecraft_render::FrameView;
use sector0_data::ShellKind;
use sector0_data::ammo::ShellDef;
use sector0_data::vehicle::{DeployKind, NationId, ReticleStyle, VehicleSpec};
use sector0_protocol::messages::{
    EXT_FLAG_CAB_HAZARD, EXT_FLAG_DEPLOYED, EXT_FLAG_DEPLOYING, EXT_FLAG_FCC_DISABLED,
    EXT_FLAG_JACK_DISABLED, EXT_FLAG_POD_DISABLED, EXT_FLAG_POD_RELOADING, EXT_FLAG_SALVO_ACTIVE,
    FLAG_BARREL_RUPTURED, FLAG_FIRE_ACTIVE, ImpactKind, LifeStateKind, MedicalDetailedStateMsg,
    MedicalInspectSnapshotMsg, MedicalStateMsg, SpotFeedbackMsg, XRayHitMsg,
};

use crate::infantry::catalog::ClientWeaponCatalog;
use crate::infantry::control::active_weapon_state;
use crate::infantry::state::{
    InfantryControlState, ToastIcon, ToastKind, compute_med_inspect_layout,
    medical_state_should_show_hud,
};
use crate::menu::{MenuAction, MenuFocusField, Sector0MenuState};
#[path = "title.rs"]
mod title;
use crate::protocol_bridge::{ClientVehicleRecord, Sector0ClientWorldState};
use crate::render::config::{OpticsMode, Sector0RenderConfig, Sector0ShaderPreset};
use crate::render::post_chain::run_post_chain;
use crate::render::world_callout::{
    WorldCallout, WorldCalloutAnimator, draw_world_callout, draw_world_callouts,
    project_world_callout,
};
use crate::render::xray_pip::{XRayPipTargets, has_any_body_injury};
use crate::tactical::artillery::{ArtilleryMapState, ArtilleryTheme};
use crate::tactical::gear_ui::{
    GearPanelKind, GearUiState, active_backpack, active_local_gear, active_mag_pack,
};
use crate::tactical::hud_draw::{ExtractedTacticalHud, draw_tactical_hud_2d};
use crate::tactical::radio_ew::{AimedEwJammerInfo, CabRadioAimInfo, RadioEwState};
use crate::tactical::uav::{
    UavCameraKind, UavControlState, active_uav_record, active_uav_telemetry,
};
use crate::vehicle::camera::{vehicle_boresight_pose, wrap_deg_180};
use crate::vehicle::catalog::{
    VehicleSpecCatalog, active_shell_for_slot, find_optic_for_seat, primary_weapon,
};
use crate::vehicle::control::{
    TankSightDynamics, VehicleCameraMode, VehicleControlState, find_boardable_vehicle, mc_look_dir,
};
use crate::vehicle::reticle::{
    RANGE_LADDER_METERS, compute_optics_circle_radius, drop_pixels, project_gunner_lead_pixels,
    project_relative_to_screen,
};

#[allow(unused_imports)]
pub(crate) use hotbar::modal_hotbar_slot_rects;

const MAX_HUD_VERTS: usize = 32_768;
const UI_BLUR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const FONT_COLS: usize = 16;
const FONT_ROWS: usize = 8;
const CELL_W: usize = 6;
const CELL_H: usize = 8;
const ATLAS_W: usize = FONT_COLS * CELL_W;
const ATLAS_H: usize = FONT_ROWS * CELL_H;
const MED_ICONS_PNG: &[u8] = include_bytes!(
    "../../../../client/src/main/resources/assets/sector0/textures/hud/med_icons.png"
);

// Approved tactical olive military HUD palette (`01-tank-approved.png` & `02-infantry-bottom-hud-only.png`).
const OLIVE_BG: [f32; 4] = [0.145, 0.165, 0.092, 0.84];
const OLIVE_BG_DARK: [f32; 4] = [0.095, 0.112, 0.064, 0.88];
const OLIVE_BG_SEL: [f32; 4] = [0.225, 0.252, 0.148, 0.90];
const OLIVE_BORDER: [f32; 4] = [0.54, 0.59, 0.42, 0.92];
const OLIVE_BORDER_SEL: [f32; 4] = [0.86, 0.89, 0.74, 1.0];
const OLIVE_DIVIDER: [f32; 4] = [0.46, 0.51, 0.36, 0.80];
const CREAM_TEXT: [f32; 4] = [0.95, 0.95, 0.89, 1.0];
const CREAM_MUTED: [f32; 4] = [0.76, 0.78, 0.67, 0.94];
const XRAY_TERRACOTTA: [f32; 4] = [0.90, 0.36, 0.22, 1.0];

#[derive(Clone, Debug, Default)]
pub(crate) struct HotbarSlotVisual {
    pub(crate) item_id: String,
    pub(crate) kind: u16,
    pub(crate) native: Option<mcrs_minecraft_gui_primitives::SlotIcon>,
    pub(crate) count: u8,
    pub(crate) mag_rounds: Option<i32>,
    pub(crate) med_charges: Option<i32>,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct HudUniforms {
    viewport: [f32; 4],
    aperture: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct HudVertex {
    pub pos_px: [f32; 2],
    pub uv: [f32; 2],
    pub color: [f32; 4],
    pub mode: f32,
    pub params: [f32; 4],
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct PanelAnim {
    pub open_t: f32,
    pub closing: bool,
    pub press_t: f32,
    pub elapsed_s: f32,
}

impl Default for PanelAnim {
    fn default() -> Self {
        Self {
            open_t: 1.0,
            closing: false,
            press_t: 0.0,
            elapsed_s: 0.0,
        }
    }
}

#[allow(dead_code)]
impl PanelAnim {
    pub(crate) const fn closed() -> Self {
        Self {
            open_t: 0.0,
            closing: false,
            press_t: 0.0,
            elapsed_s: 0.0,
        }
    }

    pub(crate) fn advance(&mut self, open: bool, dt: f32) {
        let dt = dt.clamp(0.0, 0.1);
        self.elapsed_s += dt;
        self.closing = !open && self.open_t > 0.0;
        if open {
            self.open_t = (self.open_t + dt / 0.130).min(1.0);
        } else {
            self.open_t = (self.open_t - dt / 0.100).max(0.0);
        }
        self.press_t = (self.press_t - dt / 0.120).max(0.0);
    }

    pub(crate) fn trigger_press(&mut self) {
        self.press_t = 1.0;
    }

    pub(crate) fn ease_out(&self) -> f32 {
        let t = self.open_t.clamp(0.0, 1.0);
        let inv = 1.0 - t;
        1.0 - inv * inv * inv
    }

    pub(crate) fn scale(&self) -> f32 {
        0.95 + 0.05 * self.ease_out()
    }

    pub(crate) fn offset_y(&self) -> f32 {
        10.0 * (1.0 - self.ease_out())
    }

    pub(crate) fn is_visible(&self) -> bool {
        self.open_t > 0.005
    }
}

#[allow(dead_code)]
#[derive(Resource, Clone, Debug, Default)]
pub(crate) struct UiMotionState {
    pub backpack: PanelAnim,
    pub plate_carrier: PanelAnim,
    pub mag_pack: PanelAnim,
    pub ew_panel: PanelAnim,
    pub med_inspect: PanelAnim,
    pub customize: PanelAnim,
    pub arty_map: PanelAnim,
    pub uav_tablet: PanelAnim,
    pub hover_id: Option<u64>,
    pub hover_t: f32,
    pub hover_values: std::collections::HashMap<u64, f32>,
}

#[allow(dead_code)]
impl UiMotionState {
    pub(crate) fn smooth_hover(&mut self, active_id: Option<u64>, dt: f32) {
        let k = 1.0 - (-18.0 * dt.clamp(0.0, 0.1)).exp();
        if self.hover_id != active_id {
            self.hover_id = active_id;
            self.hover_t = active_id
                .and_then(|id| self.hover_values.get(&id).copied())
                .unwrap_or(0.0);
        }
        if let Some(id) = active_id {
            self.hover_t += (1.0 - self.hover_t) * k;
            let entry = self.hover_values.entry(id).or_insert(0.0);
            *entry += (1.0 - *entry) * k;
        } else {
            self.hover_t += (0.0 - self.hover_t) * k;
        }
        self.hover_values.retain(|&id, v| {
            if Some(id) != active_id {
                *v += (0.0 - *v) * k;
            }
            *v > 0.004
        });
    }

    pub(crate) fn hover_alpha(&self, id: u64) -> f32 {
        self.hover_values.get(&id).copied().unwrap_or(0.0)
    }
}

#[derive(Clone, Debug)]
struct ExtractedMenuHud {
    paused: bool,
    settings: Option<crate::menu::SettingsDraft>,
    server_input: String,
    username_input: String,
    view_distance: u8,
    focus_server: bool,
    edit: crate::menu::editor::Editor,
    status_text: String,
    status_is_error: bool,
    connecting: bool,
    hovered: Option<MenuAction>,
}

#[derive(Clone, Debug)]
struct ExtractedHudState {
    menu_overlay: Option<ExtractedMenuHud>,
    seated_vehicle: Option<ClientVehicleRecord>,
    seated_spec: Option<VehicleSpec>,
    seated_seat_id: String,
    camera_mode: VehicleCameraMode,
    first_person_optics: bool,
    sensor_mode: OpticsMode,
    zoom_factor: f32,
    active_fov_deg: f32,
    view_yaw_deg: f32,
    view_pitch_deg: f32,
    gunner_lead_yaw_deg: f32,
    gunner_lead_pitch_deg: f32,
    last_aim_world: [f32; 3],
    selected_ammo_slot: u8,
    headlights_on: bool,
    stabilizer_on: bool,
    ess_on: bool,
    hunter_killer_active: bool,
    optic_smoke_veil_s: f32,
    sight_dynamics: TankSightDynamics,
    #[allow(dead_code)]
    boarding_prompt: Option<String>,
    nearest_vehicle_callout: Option<WorldCallout>,
    cab_aim: Option<CabRadioAimInfo>,
    aimed_ew_jammer: Option<AimedEwJammerInfo>,
    hdr_preset_off: bool,
    frame_dt: f32,
    elapsed_s: f32,
    infantry_toasts: Vec<crate::infantry::state::DiegeticToast>,
    infantry_mag_check: Option<MagCheckBadge>,
    mag_world: Option<(super::geo_gbuffer::FxSockets, u32, f32)>,
    infantry_held_med_id: Option<String>,
    infantry_held_med_name: Option<String>,
    infantry_held_med_charges: Option<i32>,
    infantry_mounted_ads: bool,
    infantry_ads_progress: f32,
    infantry_optic_id: String,
    infantry_optic_mag: f32,
    infantry_nvg_active: bool,
    infantry_medical: Option<MedicalStateMsg>,
    infantry_medical_detailed: Option<MedicalDetailedStateMsg>,
    infantry_med_inspect_open: bool,
    infantry_med_inspect_waiting: bool,
    infantry_med_selected_zone: usize,
    infantry_med_hovered_zone: Option<usize>,
    infantry_med_open_t: f32,
    infantry_med_zone_explicit: bool,
    infantry_syringe_id: Option<String>,
    infantry_syringe_dose: u8,
    infantry_med_inspect: Option<MedicalInspectSnapshotMsg>,
    infantry_med_preparing: bool,
    infantry_med_motion: Option<(usize, f32, f32)>,
    foot: Option<hotbar::FootHud>,
    modal_hotbar: Option<hotbar::ModalHotbarDock>,
    pub(crate) hotbar_slots: [Option<HotbarSlotVisual>; 9],
    pub(crate) selected_hotbar_slot: u8,
    player_connected: bool,
    is_spectator: bool,
    latest_xray_hit: Option<(XRayHitMsg, f32)>,
    pen_preview: Option<sector0_ballistics::ArmorPenPreview>,
    muzzle_occluded_world: Option<[f64; 3]>,
    tactical: ExtractedTacticalHud,
}

impl Default for ExtractedHudState {
    fn default() -> Self {
        Self {
            menu_overlay: None,
            seated_vehicle: None,
            seated_spec: None,
            seated_seat_id: String::new(),
            camera_mode: VehicleCameraMode::ThirdPersonBack,
            first_person_optics: false,
            sensor_mode: OpticsMode::None,
            zoom_factor: 1.0,
            active_fov_deg: 70.0,
            view_yaw_deg: 0.0,
            view_pitch_deg: 0.0,
            gunner_lead_yaw_deg: 0.0,
            gunner_lead_pitch_deg: 0.0,
            last_aim_world: [0.0; 3],
            selected_ammo_slot: 0,
            headlights_on: false,
            stabilizer_on: true,
            ess_on: false,
            hunter_killer_active: false,
            optic_smoke_veil_s: 0.0,
            sight_dynamics: TankSightDynamics::default(),
            boarding_prompt: None,
            nearest_vehicle_callout: None,
            cab_aim: None,
            aimed_ew_jammer: None,
            hdr_preset_off: false,
            frame_dt: 1.0 / 60.0,
            elapsed_s: 0.0,
            infantry_toasts: Vec::new(),
            infantry_mag_check: None,
            mag_world: None,
            infantry_held_med_id: None,
            infantry_held_med_name: None,
            infantry_held_med_charges: None,
            infantry_mounted_ads: false,
            infantry_ads_progress: 0.0,
            infantry_optic_id: String::new(),
            infantry_optic_mag: 1.0,
            infantry_nvg_active: false,
            infantry_medical: None,
            infantry_medical_detailed: None,
            infantry_med_inspect_open: false,
            infantry_med_inspect_waiting: false,
            infantry_med_selected_zone: 1,
            infantry_med_hovered_zone: None,
            infantry_med_open_t: 1.0,
            infantry_med_zone_explicit: false,
            infantry_syringe_id: None,
            infantry_syringe_dose: 50,
            infantry_med_inspect: None,
            infantry_med_preparing: false,
            infantry_med_motion: None,
            foot: None,
            modal_hotbar: None,
            hotbar_slots: std::array::from_fn(|_| None),
            selected_hotbar_slot: 0,
            player_connected: false,
            is_spectator: false,
            latest_xray_hit: None,
            pen_preview: None,
            muzzle_occluded_world: None,
            tactical: ExtractedTacticalHud::default(),
        }
    }
}

#[derive(Resource, Default)]
pub(crate) struct ExtractedHudRes(ExtractedHudState);

impl ExtractedHudRes {
    // The text and the PIP must use the same snapshot. In particular, never
    // show the operator's body while waiting for the inspected player.
    pub(super) fn medical_body(&self) -> Option<super::xray_pip::MedicalBody<'_>> {
        let st = &self.0;
        if st.seated_vehicle.is_some() || st.infantry_med_inspect_waiting {
            return None;
        }
        let selected_zone = st
            .infantry_med_inspect_open
            .then_some(st.infantry_med_selected_zone);
        let hovered_zone = st.infantry_med_hovered_zone;
        if st.infantry_med_inspect_open
            && let Some(target) = &st.infantry_med_inspect
        {
            return Some(super::xray_pip::MedicalBody {
                zones: &target.zones,
                life_state: target.life_state,
                // On-demand inspection packets don't carry gait information.
                limp_mode: 0,
                selected_zone,
                hovered_zone,
            });
        }
        let det = st.infantry_medical_detailed.as_ref()?;
        (st.infantry_med_inspect_open || has_any_body_injury(det)).then(|| {
            let mut body: super::xray_pip::MedicalBody<'_> = det.into();
            body.selected_zone = selected_zone;
            body.hovered_zone = hovered_zone;
            body
        })
    }
}

#[derive(Resource)]
pub(crate) struct Hud2dPipeline {
    pipeline: wgpu::RenderPipeline,
    format: wgpu::TextureFormat,
    bgl: wgpu::BindGroupLayout,
    uniform_buf: wgpu::Buffer,
    vb: wgpu::Buffer,
    font_view: wgpu::TextureView,
    item_icons_view: wgpu::TextureView,
    med_icons_view: wgpu::TextureView,
    title_view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    pip_sampler: wgpu::Sampler,
    empty_pip_view: wgpu::TextureView,
    _empty_pip_tex: wgpu::Texture,
    // Lazy quarter-res dual-Kawase blur resources for frosted-glass panels (mode 14).
    blur_down_pipe: wgpu::RenderPipeline,
    blur_up_pipe: wgpu::RenderPipeline,
    blur_bgl: wgpu::BindGroupLayout,
    blur_u_buf_a: wgpu::Buffer,
    blur_u_buf_b: wgpu::Buffer,
    blur_size: [u32; 2],
    ui_blur_a: Option<(wgpu::Texture, wgpu::TextureView)>,
    ui_blur_b: Option<(wgpu::Texture, wgpu::TextureView)>,
}

pub struct Sector0Hud2dPlugin;

impl Plugin for Sector0Hud2dPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<UiMotionState>();
        // Suppress vanilla hearts/hotbar without disabling the crosshair or chat.
        app.add_systems(
            PostUpdate,
            (hotbar::replace_hud, hotbar::place_passive_chat)
                .after(GuiPhase::Draw)
                .before(GuiPhase::Batch),
        );

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedHudRes>()
            .add_systems(ExtractSchedule, extract_hud_state)
            .add_systems(Render, hotbar::append_native.before(RenderSystems::Prepare))
            .add_systems(
                Core3d,
                draw_vehicle_hud_2d
                    .in_set(Core3dSystems::MainPass)
                    .after(run_post_chain)
                    .after(mcrs_minecraft_render::PanoramaPass)
                    .before(mcrs_minecraft_gui_render::draw_gui),
            );
    }
}

fn extract_slot_visual(main: &World, slots: &Slots, idx: usize) -> Option<HotbarSlotVisual> {
    let stack_ent = slots.get(idx)?;
    let ent_ref = main.get_entity(stack_ent).ok()?;
    let count = ent_ref.get::<Count>().map_or(1, |c| c.get());
    let kind_id = ent_ref.get::<Kind>().map_or(0, |k| k.0);
    let mut item_id = String::new();
    let mut mag_rounds = None;
    let mut med_charges = None;
    if let Some(cd) = ent_ref.get::<CustomData>() {
        if let Some(s) = cd.0.get_string("sector0_item_id") {
            item_id = s.to_owned();
        }
        if let Some(NbtTag::ByteArray(bytes)) = cd.0.get("sector0_mag_rounds") {
            mag_rounds = Some(bytes.iter().filter(|&&b| b > 0).count() as i32);
        } else if let Some(r) = cd.0.get_int("sector0_mag_rounds") {
            mag_rounds = Some(r);
        } else if let Some(r) = cd.0.get_int("sector0_ammo_count") {
            mag_rounds = Some(r);
        }
        if let Some(ch) = cd.0.get_int("sector0_med_charges") {
            med_charges = Some(ch);
        }
    }
    if item_id.is_empty() && kind_id == 0 {
        return None;
    }
    let native = match item_id.as_str() {
        "" | "tactical_radio" | "ew_jammer_dome" => ent_ref
            .get::<mcrs_minecraft_gui_primitives::SlotIcon>()
            .copied(),
        _ => None,
    };
    Some(HotbarSlotVisual {
        item_id,
        kind: kind_id,
        native,
        count,
        mag_rounds,
        med_charges,
    })
}

const SPOT_FEEDBACK_TTL_S: f32 = 3.0;

#[derive(Default)]
struct SpotFeedbackTracker {
    last_msg: Option<SpotFeedbackMsg>,
    last_packets_total: u64,
    shown_at_s: f32,
    active: Option<SpotFeedbackMsg>,
}

impl SpotFeedbackTracker {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn update(
        &mut self,
        msg: Option<SpotFeedbackMsg>,
        last_message_kind: &str,
        received_packets_total: u64,
        now_s: f32,
    ) -> Option<(SpotFeedbackMsg, f32)> {
        let packet_retriggered = msg.is_some()
            && received_packets_total != self.last_packets_total
            && last_message_kind.starts_with("SpotFeedback(");
        if msg != self.last_msg || packet_retriggered {
            self.last_msg = msg;
            self.active = msg;
            self.shown_at_s = now_s;
        }
        self.last_packets_total = received_packets_total;
        let fb = self.active?;
        let age_s = (now_s - self.shown_at_s).max(0.0);
        if !age_s.is_finite() || age_s >= SPOT_FEEDBACK_TTL_S {
            self.active = None;
            return None;
        }
        Some((fb, SPOT_FEEDBACK_TTL_S - age_s))
    }
}

fn extract_hud_state(
    main: Res<MainWorld>,
    joined: bevy::render::Extract<Query<&JoinedGame>>,
    players: bevy::render::Extract<
        Query<
            (
                Option<&PhysicsTransform>,
                Option<&Selected>,
                Option<&PlayerGameMode>,
                Option<&Slots>,
            ),
            With<Player>,
        >,
    >,
    mut out: ResMut<ExtractedHudRes>,
    mut reveal: Local<hotbar::Reveal>,
    mut spot_tracker: Local<SpotFeedbackTracker>,
) {
    let mut state = ExtractedHudState::default();
    let mut foot_pose = None;
    let active_menu = main
        .get_resource::<Sector0MenuState>()
        .filter(|m| m.visible || m.paused);
    if active_menu.is_some()
        || main
            .get_resource::<WorldShown>()
            .is_some_and(|s| *s != WorldShown::Shown)
    {
        if let Some(menu) = active_menu {
            let vd = main
                .get_resource::<ClientOptions>()
                .and_then(|o| o.view_distance)
                .unwrap_or(VIEW_DISTANCE_DEFAULT);
            state.menu_overlay = Some(ExtractedMenuHud {
                paused: menu.paused,
                settings: menu.settings,
                server_input: menu.server_input.clone(),
                username_input: menu.username_input.clone(),
                view_distance: vd,
                focus_server: menu.focus == MenuFocusField::Server,
                edit: menu.edit,
                status_text: menu.status_text.clone(),
                status_is_error: menu.status_is_error,
                connecting: menu.connecting,
                hovered: menu.hovered,
            });
        }
        reveal.reset();
        spot_tracker.reset();
        out.0 = state;
        return;
    }
    let Some(ctrl) = main.get_resource::<VehicleControlState>() else {
        reveal.reset();
        spot_tracker.reset();
        out.0 = state;
        return;
    };
    let Some(world_state) = main.get_resource::<Sector0ClientWorldState>() else {
        reveal.reset();
        spot_tracker.reset();
        out.0 = state;
        return;
    };
    let catalog = main.get_resource::<VehicleSpecCatalog>();
    if let Some(time) = main.get_resource::<Time>() {
        state.frame_dt = time.delta_secs().clamp(0.0, 0.1);
        state.elapsed_s = time.elapsed_secs();
    }
    state.hdr_preset_off = main
        .get_resource::<Sector0RenderConfig>()
        .is_some_and(|cfg| cfg.preset == Sector0ShaderPreset::Off);
    state.latest_xray_hit = world_state.latest_xray_hit.clone();
    state.infantry_med_motion = None;
    if let Some(inf) = main.get_resource::<InfantryControlState>() {
        state.infantry_toasts = inf.toasts.clone();
    }

    // Resolve local player network id once (lives on the Connection entity, not the Player entity).
    let local_pid = joined.iter().next().and_then(|j| u32::try_from(j.player_id).ok());

    if let Some(vid) = ctrl.seated_vehicle_id
        && let Some(rec) = world_state.vehicles.get(&vid)
    {
        state.seated_spec = catalog.and_then(|c| c.get(&rec.spec_id).cloned());
        state.seated_vehicle = Some(rec.clone());
        state.seated_seat_id = ctrl
            .seated_seat_id
            .clone()
            .unwrap_or_else(|| "driver_main".to_owned());
        state.camera_mode = ctrl.camera_mode;
        state.first_person_optics = ctrl.first_person_optics;
        state.sensor_mode = ctrl.sensor_mode;
        state.zoom_factor = catalog
            .map(|c| ctrl.current_zoom_factor(c, &rec.spec_id))
            .unwrap_or(1.0);
        state.active_fov_deg = ctrl.active_fov_deg;
        state.view_yaw_deg = ctrl.view_yaw_deg;
        state.view_pitch_deg = ctrl.view_pitch_deg;
        state.gunner_lead_yaw_deg = ctrl.gunner_lead_yaw_deg;
        state.gunner_lead_pitch_deg = ctrl.gunner_lead_pitch_deg;
        state.last_aim_world = ctrl.last_aim_world;
        state.selected_ammo_slot = ctrl.selected_ammo_slot;
        state.headlights_on = ctrl.headlights_on;
        state.stabilizer_on = ctrl.stabilizer_on;
        state.ess_on = ctrl.ess_on;
        state.hunter_killer_active = ctrl.hunter_killer_active;
        state.optic_smoke_veil_s = ctrl.optic_smoke_veil_s;
        state.sight_dynamics = ctrl.sight_dynamics;

        // Live Green/Yellow/Red armor penetration indicator + 3P muzzle occlusion check along gun boresight.
        if let Some(cat) = catalog {
            let own_spec = state.seated_spec.as_ref();
            let turret_pivot = cat.turret_pivot_local_m(&rec.spec_id);
            let (bore_origin, bore_dir, _) = crate::vehicle::camera::vehicle_boresight_pose_with_pivot(
                rec,
                own_spec,
                &state.seated_seat_id,
                state.hunter_killer_active,
                turret_pivot,
            );
            let bore_dir = bore_dir.normalize_or_zero();
            if bore_dir.length_squared() > 0.5 {
                let bore_d = bore_dir.as_dvec3();
                let voxel_hit = main
                    .get_resource::<mcrs_minecraft_client_world::column_store::ColumnStore>()
                    .zip(main.get_resource::<mcrs_minecraft_block::definition::Blocks>())
                    .and_then(|(cols, blks)| {
                        crate::vehicle::control::raycast_solid_voxels(
                            bore_origin + bore_d * 2.2,
                            bore_dir,
                            650.0,
                            cols,
                            blks,
                        )
                    });
                let voxel_dist = voxel_hit
                    .map(|p| p.distance(bore_origin) as f32)
                    .unwrap_or(650.0);
                if let Some(vp) = voxel_hit
                    && voxel_dist < 180.0
                {
                    state.muzzle_occluded_world = Some(vp.to_array());
                }
                if let Some(shell) = own_spec.and_then(|s| active_shell_for_slot(s, rec.loaded_ammo_slot)) {
                    let mut best_preview: Option<sector0_ballistics::ArmorPenPreview> = None;
                    for (&other_id, other) in &world_state.vehicles {
                        if other_id == vid || other.is_knocked_out() {
                            continue;
                        }
                        let other_pos = glam::DVec3::from_array(other.smooth_pos());
                        let to_c = (other_pos + glam::DVec3::Y * 1.5) - bore_origin;
                        let proj = to_c.dot(bore_d);
                        let max_d = best_preview
                            .map_or(voxel_dist, |bp| bp.distance_m)
                            .min(650.0);
                        if proj < 0.0 || proj > f64::from(max_d) + 7.5 {
                            continue;
                        }
                        if to_c.length_squared() - proj * proj > 7.5 * 7.5 {
                            continue;
                        }
                        let (Some(tspec), Some(tgeo)) =
                            (cat.get(&other.spec_id), cat.geo(&other.spec_id))
                        else {
                            continue;
                        };
                        let bones = sector0_ballistics::BoneWorldTransforms::from_vehicle_pose(
                            tgeo,
                            tspec,
                            other_pos,
                            crate::vehicle::control::vehicle_hull_quat(other),
                            other.smooth_turret_yaw_rad(),
                            other.smooth_turret_pitch_rad(),
                            other.smooth_rcws_yaw_rad(),
                            other.smooth_rcws_pitch_rad(),
                        );
                        // Approximate impact velocity at target distance with shell drag.
                        let dist_est = proj.max(0.0) as f32;
                        let v0 = shell.muzzle_velocity_mps.max(1.0);
                        let impact_v = (v0 * (-shell.drag_coeff.max(0.0) * dist_est).exp()).max(10.0);
                        if let Some(prev) = sector0_ballistics::preview_armor_penetration(
                            tspec,
                            &bones,
                            shell,
                            other.era_depleted_mask,
                            bore_origin,
                            bore_d,
                            impact_v,
                        ) && prev.distance_m < max_d
                        {
                            best_preview = Some(prev);
                        }
                    }
                    state.pen_preview = best_preview;
                    if best_preview.is_some() {
                        state.muzzle_occluded_world = None;
                    }
                }
            }
        }
    } else {
        // On-foot player state: boarding prompt, real 9-slot hotbar inventory, medical X-Ray & metabolism.
        let mut ptf_opt = None;
        if let Some((ptf_comp, sel_comp, gm_comp, slots_comp)) = players.iter().next() {
            state.player_connected = true;
            if let Some(ptf) = ptf_comp {
                ptf_opt = Some(*ptf);
                foot_pose = Some((
                    [ptf.translation.x, ptf.translation.y, ptf.translation.z],
                    ptf.rotation.yaw(),
                ));
            }
            if let Some(sel) = sel_comp {
                state.selected_hotbar_slot = sel.0.min(8);
                state.tactical.gear_selected_hotbar_slot = state.selected_hotbar_slot;
            }
            if let Some(gm) = gm_comp {
                state.is_spectator = gm.0 == GameMode::Spectator;
            }
            if let Some(slots) = slots_comp {
                for (i, slot_out) in state.hotbar_slots.iter_mut().enumerate() {
                    *slot_out = extract_slot_visual(&main, slots, i);
                }
                if main
                    .get_resource::<GearUiState>()
                    .is_some_and(|g| g.active_panel == GearPanelKind::Backpack)
                {
                    for i in 0..9usize {
                        state.tactical.backpack_inv_slots[i] = state.hotbar_slots[i].clone();
                    }
                    for i in 9..36usize {
                        state.tactical.backpack_inv_slots[i] =
                            extract_slot_visual(&main, slots, i);
                    }
                }
            }
        }
        if let Some(slot) = state
            .hotbar_slots
            .get(usize::from(state.selected_hotbar_slot))
            .and_then(Option::as_ref)
        {
            let key = slot.item_id.strip_prefix("sector0:").unwrap_or(&slot.item_id);
            if let Some(name) = localize_med_item_ru(key) {
                state.infantry_held_med_id = Some(key.to_owned());
                state.infantry_held_med_name = Some(name.to_owned());
                state.infantry_held_med_charges = slot
                    .med_charges
                    .or_else(|| (slot.count > 0).then_some(i32::from(slot.count)));
            }
        }
        if let (Some(cat), Some(ptf)) = (catalog, ptf_opt) {
            let ppos = DVec3::new(ptf.translation.x, ptf.translation.y, ptf.translation.z);
            let look = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch());
            if let Some(vid) = find_boardable_vehicle(ppos, look, world_state, cat)
                && let Some(rec) = world_state.vehicles.get(&vid)
            {
                state.nearest_vehicle_callout =
                    Some(build_nearest_vehicle_callout(vid, rec, ppos, world_state, cat));
            }
        }
        if let Some(inf) = main.get_resource::<InfantryControlState>() {
            state.infantry_med_hovered_zone = inf.med_hovered_zone;
            state.infantry_med_open_t = inf.med_panel_open_t;
            state.infantry_mounted_ads = inf.mounted && inf.ads_progress_01 > 0.5;
            state.infantry_ads_progress = if main
                .get_resource::<mcrs_minecraft_entity_visual::CameraMode>()
                .is_none_or(|m| *m == mcrs_minecraft_entity_visual::CameraMode::FirstPerson)
            {
                inf.ads_progress_01
            } else {
                0.
            };
            state.infantry_nvg_active = inf.infantry_nvg_active;
            state.infantry_med_inspect_open =
                inf.med_inspect_open && inf.using.is_none_or(|u| !u.accepted || !u.commit);
            state.infantry_med_inspect = inf
                .med_inspect_target
                .filter(|(kind, _)| *kind != 0)
                .and_then(|target| world_state.medical_inspect_for(target))
                .cloned();
            state.infantry_med_inspect_waiting =
                inf.med_inspect_target.is_some_and(|(kind, _)| kind != 0)
                    && state.infantry_med_inspect.is_none();
            state.infantry_med_selected_zone = inf.med_selected_zone;
            state.infantry_med_zone_explicit = inf.med_zone_explicit;
            state.infantry_syringe_id = inf.syringe_held_id.clone();
            state.infantry_syringe_dose = inf.syringe_dose_units;
            let motion = local_pid.and_then(|pid| world_state.medical_pose(pid));
            state.infantry_med_preparing =
                motion.is_some_and(|a| preparing(a.progress_01, a.duration_ticks));
            state.infantry_med_motion =
                motion.map(|a| (a.zone as usize, a.progress_01, a.weight_01));
            // Keep selection and the inspected target alive. During the hold
            // only the compact progress strip belongs in front of the hands.
            if state.infantry_med_motion.is_some() {
                state.infantry_med_inspect_open = false;
            }
            if let Some(ws) = active_weapon_state(world_state, inf) {
                state.infantry_mag_check =
                    MagCheckBadge::new(inf.mag_check_elapsed_s, ws.mag_count, ws.mag_cap);
                if state.infantry_mag_check.is_some()
                    && main
                        .get_resource::<mcrs_minecraft_entity_visual::CameraMode>()
                        .is_some_and(|mode| !mode.is_first_person())
                    && let (Some(sockets), Some(id), Some(time)) = (
                        main.get_resource::<super::geo_gbuffer::FxSockets>(),
                        local_pid,
                        inf.mag_check_elapsed_s,
                    )
                {
                    state.mag_world = Some((sockets.clone(), id, time));
                }
                state.infantry_optic_id = main.get_resource::<ClientWeaponCatalog>()
                    .map_or_else(||ws.equipped_attachments[0].clone(),|cat|
                        cat.view_optic(&ws.weapon_id,&ws.equipped_attachments[0]).to_owned());
                state.infantry_optic_mag = main
                    .get_resource::<ClientWeaponCatalog>()
                    .and_then(|c| c.attachment_def(&state.infantry_optic_id))
                    .map(|a| a.magnification)
                    .unwrap_or(1.0);
            }
            state.infantry_medical = inf.qa.medical_override.clone().or_else(|| {
                local_pid.and_then(|pid| world_state.player_medical.get(&pid).cloned())
            });
            state.infantry_medical_detailed =
                local_pid.and_then(|pid| world_state.player_medical_detailed.get(&pid).cloned());
        }
    }

    // Extract Slice 4 Tactical HUD state (UAV, Artillery Map, Radio/EW, Gear/Backpack/MagPack).
    if let Some(uav) = main.get_resource::<UavControlState>() {
        if let Some(rec) = active_uav_record(world_state, uav) {
            let kind = UavCameraKind::from_spec_id(&rec.spec_id);
            state.tactical.uav_live = Some(rec.clone());
            state.tactical.uav_telemetry = active_uav_telemetry(world_state, uav).cloned();
            let (_, rot) = crate::tactical::uav::feed_pose(rec, uav);
            let forward = rot * bevy::math::Vec3::NEG_Z;
            state.tactical.heading = forward.x.atan2(-forward.z).to_degrees().rem_euclid(360.);
            state.tactical.uav_zoom = uav.lens.current(rec.uav_id).map_or_else(
                || uav.current_zoom(kind),
                |l| kind.base_fov_deg() / l.fov.max(1.),
            );
            state.tactical.uav_flir = uav.flir_active;
            state.tactical.uav_nadir = uav.nadir_active;
            state.tactical.uav_ground_lock = uav.ground_lock;
            state.tactical.uav_motors_armed = uav.motors_armed;
            state.tactical.uav_acro = uav.acro_mode;
            state.tactical.uav_stick_left = [uav.stick_yaw, uav.stick_throttle];
            state.tactical.uav_stick_right = [uav.stick_roll, uav.stick_pitch];
        }
        state.tactical.uav_impact_static = uav.impact_static_s > 0.0;
        state.tactical.uav_tablet_open = uav.tablet_open;
        state.tactical.uav_tablet_selection = uav.tablet_selection;
        state.tactical.uav_tablet_entries =
            crate::tactical::uav::build_uav_selector_entries(world_state, uav.carries_rq20_puma);
        state.tactical.uav_tablet_spec = uav
            .tablet_selection
            .and_then(|sel| {
                state
                    .tactical
                    .uav_tablet_entries
                    .iter()
                    .find(|e| e.selection == sel)
                    .map(|e| e.spec_id.clone())
            })
            .unwrap_or_else(|| uav.tablet_spec_id().to_owned());
        state.tactical.uav_tablet_terminal_mode = uav.tablet_terminal_mode;
        state.tactical.uav_tablet_cruise_alt_m = uav.tablet_cruise_alt_m;
        state.tactical.uav_tablet_orbit_radius_m = uav.tablet_orbit_radius_m;
        state.tactical.uav_tablet_cam_alt_m = uav.tablet_cam_alt_m;
        state.tactical.uav_tablet_ground_y = uav.tablet_ground_y;
        state.tactical.uav_tablet_waypoints = uav.tablet_waypoints.clone();
        state.tactical.uav_tablet_selected_wp = uav.selected_wp;
        state.tactical.uav_tablet_target_pos = uav.tablet_target_pos;
        state.tactical.uav_tablet_place_target = uav.place_target_next;
        state.tactical.uav_tablet_cursor_px = uav.last_cursor_px;
        state.tactical.uav_tablet_carries_puma = uav.carries_rq20_puma;
        if let Some((Some(ptf), _, _, _)) = players.iter().next() {
            state.tactical.uav_tablet_player_pos =
                [ptf.translation.x, ptf.translation.y, ptf.translation.z];
        }
        state.tactical.uav_all_launchers = world_state.uav_launchers.values().cloned().collect();
        state.tactical.uav_all_strategic = world_state
            .uavs
            .values()
            .filter(|r| r.team_id == 1 && crate::tactical::uav::is_strategic_uav_spec(&r.spec_id))
            .cloned()
            .collect();
        state.tactical.uav_launcher = uav
            .active_launcher_id
            .and_then(|id| world_state.uav_launchers.get(&id).cloned());
        state.tactical.uav_launcher_out_of_range =
            state.tactical.uav_launcher.as_ref().is_some_and(|l| {
                let p = state.tactical.uav_tablet_player_pos;
                let dx = p[0] - l.pos[0];
                let dy = p[1] - l.pos[1];
                let dz = p[2] - l.pos[2];
                dx * dx + dy * dy + dz * dz > 24.5
            });
        state.tactical.aimed_launcher = uav.aimed_launcher.clone();
        state.tactical.aimed_landed_uav = uav.aimed_landed_uav.clone();
    }
    if !world_state.fiber_filaments.is_empty() {
        let mut filaments: Vec<_> = world_state.fiber_filaments.values().cloned().collect();
        filaments.sort_by_key(|f| f.uav_id);
        state.tactical.uav_fiber_filaments = filaments;
    }
    state.tactical.spot_feedback = spot_tracker.update(
        world_state.latest_spot_feedback,
        &world_state.last_message_kind,
        world_state.received_packets_total,
        state.elapsed_s,
    );
    if let Some(arty) = main.get_resource::<ArtilleryMapState>() {
        state.tactical.arty_open = arty.open;
        if let (Some(rec), Some(spec)) = (&state.seated_vehicle, &state.seated_spec)
            && let Some(caps) =
                crate::tactical::artillery::ArtyCapabilities::from_vehicle(spec, rec)
        {
            state.tactical.arty_caps = caps;
        }
        state.tactical.arty_theme_ru = state
            .seated_vehicle
            .as_ref()
            .is_some_and(|v| ArtilleryTheme::for_spec(&v.spec_id) == ArtilleryTheme::RuAsuno);
        state.tactical.arty_trajectory_view = arty.trajectory_view;
        state.tactical.arty_cam_yaw_deg = arty.cam_yaw_deg;
        state.tactical.arty_center_x = arty.center_x;
        state.tactical.arty_center_z = arty.center_z;
        state.tactical.arty_target_world = arty.target_world;
        state.tactical.arty_target_a = arty.target_a;
        state.tactical.arty_target_b = arty.target_b;
        state.tactical.arty_extra_targets = arty.extra_targets.clone();
        state.tactical.arty_altitude_m = arty.altitude_m;
        state.tactical.arty_charge_index = arty.charge_index;
        state.tactical.arty_arc = arty.arc;
        state.tactical.arty_fire_mode = arty.fire_mode;
        state.tactical.arty_mrsi_rounds = arty.mrsi_rounds;
        state.tactical.arty_salvo_count = arty.salvo_count;
        state.tactical.arty_zone_radius_m = arty.zone_radius_m;
        state.tactical.arty_cursor_px = arty.last_cursor_px;
        state.tactical.arty_solution = arty
            .qa
            .solution
            .clone()
            .or_else(|| world_state.indirect_solution.clone());
        state.tactical.arty_snapshot = arty
            .qa
            .snapshot
            .clone()
            .or_else(|| world_state.tactical_map.clone());
    }
    if let Some(radio) = main.get_resource::<RadioEwState>() {
        state.tactical.radio_panel_open = radio.radio_panel_open;
        state.tactical.ew_panel_open = radio.ew_panel_open;
        if radio.ew_panel_open {
            state.tactical.ew_cursor_px = radio.ew_cursor_px.or_else(|| {
                main.try_query_filtered::<&Window, With<bevy::window::PrimaryWindow>>()
                    .and_then(|mut q| q.single(&main).ok())
                    .and_then(Window::physical_cursor_position)
            });
        }
        state.cab_aim = radio.cab_aim();
        state.aimed_ew_jammer = radio.aimed_ew_jammer();
        state.tactical.radio_display = radio.display(
            main.get_resource::<Time>()
                .map_or(0., |time| time.elapsed_secs()),
        );
        state.tactical.radio_freq_khz = radio.handheld_freq_khz;
        state.tactical.radio_rx_freq_khz = radio.active_rx_freq_khz();
        state.tactical.radio_ptt = radio.ptt_active;
        state.tactical.radio_rx_active = radio.rx_active_s > 0.0;
        state.tactical.radio_jammer_01 = radio.rx_jammer_01;
        state.tactical.ew_active = radio.ew_active;
        state.tactical.ew_jam_mode = radio.ew_jam_mode;
        state.tactical.ew_center_freq_khz = radio.ew_center_freq_khz;
        state.tactical.ew_bandwidth_khz = radio.ew_bandwidth_khz;
        state.tactical.radio_spectrum = radio
            .qa
            .spectrum
            .clone()
            .or_else(|| world_state.radio_spectrum.clone());
    }
    if let Some(gear_ui) = main.get_resource::<GearUiState>() {
        state.tactical.gear_panel = gear_ui.active_panel;
        state.tactical.bench = gear_ui.bench;
        state.tactical.gear_cursor_px = gear_ui.cursor_px;
        state.tactical.gear_panel_open_t = gear_ui.panel_open_t;
        state.tactical.gear_transfer_flash_01 = gear_ui.transfer_flash_01;
        state.tactical.gear_transfer_flash_slot = gear_ui.transfer_flash_slot;
        state.tactical.weapon_customize_hovered_slot = gear_ui.customize_hovered_slot;
        state.tactical.weapon_customize_hovered_opt = gear_ui.customize_hovered_opt;
        state.tactical.weapon_customize_hover_stats = gear_ui.customize_hover_stats.clone();
        state.tactical.inspect_hint = main
            .get_resource::<UavControlState>()
            .filter(|u| !gear_ui.is_open() && !u.is_live_feed() && !u.tablet_open)
            .and_then(|u| match (u.held_model, u.held_launcher, u.held_display) {
                (Some("mavic_3t" | "fpv_quad_10"), _, _) => {
                    Some("[ПКМ] ПОСТАВИТЬ    [C] ВЕРСТАК")
                }
                (Some("rq20_puma"), _, _) => Some("[ПКМ] ЗАПУСК    [C] ВЕРСТАК"),
                (_, Some(_), _) => Some("[ПКМ] ПОСТАВИТЬ ПУ"),
                (_, _, Some(d)) if matches!(d.id(), "mavic_rc" | "fpv_controller") => {
                    Some("[ПКМ] КАМЕРА    [E] ЗАБРАТЬ")
                }
                (_, _, Some(d)) if d.id() == "tactical_radio" => Some("[ПКМ / F6]  РАЦИЯ"),
                (_, _, Some(_)) => Some("[C]  3D-ОСМОТР"),
                _ => None,
            });
        if state.tactical.inspect_hint.is_none() {
            state.tactical.inspect_hint = foot_panel::held_gear_hint(&state);
        }
        state.tactical.gear_selected_row = gear_ui.selected_row;
        state.tactical.gear_selected_bp_slot = gear_ui.selected_bp_slot;
        state.tactical.gear_customize_slot = gear_ui.customize_slot;
        state.tactical.gear_customize_candidate_slot = gear_ui.customize_candidate_slot;
        state
            .tactical
            .gear_customize_candidate_name
            .clone_from(&gear_ui.customize_candidate_name);
        state.tactical.gear_customize_candidate_count = gear_ui.customize_candidate_count;
        state.tactical.gear = active_local_gear(world_state, gear_ui, local_pid).cloned();
        state.tactical.backpack = active_backpack(world_state, gear_ui).cloned();
        state.tactical.mag_pack = active_mag_pack(world_state, gear_ui).cloned();
        if let Some(inf) = main.get_resource::<InfantryControlState>()
            && let Some(ws) = active_weapon_state(world_state, inf)
        {
            state.tactical.active_weapon_attachments = ws.equipped_attachments.clone();
        }
        if gear_ui.active_panel == GearPanelKind::WeaponCustomize {
            let live_anchors = crate::render::viewmodel_pass::latest_customize_rail_anchors();
            if live_anchors.iter().any(Option::is_some) {
                state.tactical.weapon_customize_slot_anchors = live_anchors;
            }
        }
    }

    if let Some((position, yaw)) = foot_pose {
        state.foot = hotbar::FootHud::extract(&main, &mut state, &mut reveal, position, yaw);
        state.modal_hotbar = hotbar::ModalHotbarDock::extract(&main, &mut state, position);
    } else {
        reveal.reset();
    }
    out.0 = state;
}

/// Maps ASCII `32..96`, Cyrillic `'А'..='Я'`, `'Ё'`, `'°'`, `'—'`, and UI symbols into the 16×8 glyph atlas.
fn glyph_index(ch: char) -> Option<usize> {
    let up = match ch {
        'a'..='z' => ch.to_ascii_uppercase(),
        'а'..='я' => char::from_u32(ch as u32 - 32).unwrap_or(ch),
        'ё' => 'Ё',
        other => other,
    };
    let u = up as u32;
    if (32..96).contains(&u) {
        Some((u - 32) as usize)
    } else if ('А'..='Я').contains(&up) {
        Some(64 + (u - 'А' as u32) as usize)
    } else {
        match up {
            'Ё' => Some(96),
            '°' => Some(97),
            '—' | '–' => Some(98),
            '·' | '•' => Some(100),
            '←' => Some(101),
            '→' => Some(102),
            '«' => Some(103),
            '»' => Some(104),
            '×' => Some(105),
            '∅' => Some(106),
            '↑' => Some(107),
            '↓' => Some(108),
            _ => None,
        }
    }
}

/// Compact 5x7 uppercase bitmap font (ASCII + Cyrillic `'А'..='Я'`, `'Ё'`, `'°'`, `'—'`).
fn glyph_rows_5x7(ch: char) -> [u8; 7] {
    match ch {
        'A' | 'А' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' | 'В' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' | 'С' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' | 'Е' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'Ё' => [0x0A, 0x1F, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' | 'Н' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C],
        'K' | 'К' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' | 'М' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' | 'О' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' | 'Р' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' | 'Т' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' | 'Х' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        // Cyrillic-specific letters
        'Б' => [0x1F, 0x10, 0x10, 0x1E, 0x11, 0x11, 0x1E],
        'Г' => [0x1F, 0x10, 0x10, 0x10, 0x10, 0x10, 0x10],
        'Д' => [0x06, 0x0A, 0x0A, 0x0A, 0x0A, 0x1F, 0x11],
        'Ж' => [0x15, 0x15, 0x0E, 0x04, 0x0E, 0x15, 0x15],
        'З' => [0x0E, 0x11, 0x01, 0x06, 0x01, 0x11, 0x0E],
        'И' => [0x11, 0x11, 0x13, 0x15, 0x19, 0x11, 0x11],
        'Й' => [0x0A, 0x04, 0x11, 0x13, 0x15, 0x19, 0x11],
        'Л' => [0x07, 0x09, 0x09, 0x09, 0x09, 0x09, 0x11],
        'П' => [0x1F, 0x11, 0x11, 0x11, 0x11, 0x11, 0x11],
        'У' => [0x11, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        'Ф' => [0x04, 0x0E, 0x15, 0x15, 0x15, 0x0E, 0x04],
        'Ц' => [0x12, 0x12, 0x12, 0x12, 0x12, 0x1F, 0x01],
        'Ч' => [0x11, 0x11, 0x11, 0x0F, 0x01, 0x01, 0x01],
        'Ш' => [0x15, 0x15, 0x15, 0x15, 0x15, 0x15, 0x1F],
        'Щ' => [0x15, 0x15, 0x15, 0x15, 0x15, 0x1F, 0x01],
        'Ъ' => [0x18, 0x08, 0x08, 0x0E, 0x09, 0x09, 0x0E],
        'Ы' => [0x11, 0x11, 0x11, 0x1D, 0x13, 0x13, 0x1D],
        'Ь' => [0x10, 0x10, 0x10, 0x1E, 0x11, 0x11, 0x1E],
        'Э' => [0x0E, 0x11, 0x01, 0x07, 0x01, 0x11, 0x0E],
        'Ю' => [0x16, 0x19, 0x19, 0x1D, 0x19, 0x19, 0x16],
        'Я' => [0x0F, 0x11, 0x11, 0x0F, 0x05, 0x09, 0x11],
        '°' => [0x0C, 0x12, 0x12, 0x0C, 0x00, 0x00, 0x00],
        '—' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x0E, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x06, 0x04, 0x08],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '%' => [0x19, 0x19, 0x02, 0x04, 0x08, 0x13, 0x13],
        '[' => [0x0E, 0x08, 0x08, 0x08, 0x08, 0x08, 0x0E],
        ']' => [0x0E, 0x02, 0x02, 0x02, 0x02, 0x02, 0x0E],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F],
        '<' => [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02],
        '>' => [0x08, 0x04, 0x02, 0x01, 0x02, 0x04, 0x08],
        '?' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04],
        '·' | '•' => [0x00, 0x00, 0x04, 0x0E, 0x04, 0x00, 0x00],
        '←' => [0x00, 0x04, 0x08, 0x1F, 0x08, 0x04, 0x00],
        '→' => [0x00, 0x04, 0x02, 0x1F, 0x02, 0x04, 0x00],
        '«' => [0x00, 0x05, 0x0A, 0x14, 0x0A, 0x05, 0x00],
        '»' => [0x00, 0x14, 0x0A, 0x05, 0x0A, 0x14, 0x00],
        '×' => [0x00, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x00],
        '∅' => [0x01, 0x0E, 0x13, 0x15, 0x19, 0x0E, 0x10],
        '↑' => [0x04, 0x0E, 0x15, 0x04, 0x04, 0x04, 0x04],
        '↓' => [0x04, 0x04, 0x04, 0x04, 0x15, 0x0E, 0x04],
        _ => [0x00; 7],
    }
}

fn build_font_atlas_bytes() -> Vec<u8> {
    let mut bytes = vec![0u8; ATLAS_W * ATLAS_H];
    let mut blit = |code: usize, ch: char| {
        let rows = glyph_rows_5x7(ch);
        let col = code % FONT_COLS;
        let row = code / FONT_COLS;
        let ox = col * CELL_W;
        let oy = row * CELL_H;
        for (y, &bits) in rows.iter().enumerate() {
            for x in 0..5 {
                if (bits & (1 << (4 - x))) != 0 {
                    bytes[(oy + y) * ATLAS_W + (ox + x)] = 255;
                }
            }
        }
    };
    for code in 0u8..64u8 {
        blit(code as usize, (code + 32) as char);
    }
    for (i, ch) in ('А'..='Я').enumerate() {
        blit(64 + i, ch);
    }
    blit(96, 'Ё');
    blit(97, '°');
    blit(98, '—');
    blit(100, '·');
    blit(101, '←');
    blit(102, '→');
    blit(103, '«');
    blit(104, '»');
    blit(105, '×');
    blit(106, '∅');
    blit(107, '↑');
    blit(108, '↓');
    bytes
}

fn lift_srgb(col: [f32; 4], delta: f32) -> [f32; 4] {
    [
        (col[0] + delta).clamp(0.0, 1.0),
        (col[1] + delta).clamp(0.0, 1.0),
        (col[2] + delta).clamp(0.0, 1.0),
        col[3],
    ]
}

fn lerp_srgb(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

pub(crate) fn scale_verts_from(verts: &mut [HudVertex], start: usize, scale: f32) {
    if let Some(slice) = verts.get_mut(start..) {
        for v in slice {
            v.pos_px[0] *= scale;
            v.pos_px[1] *= scale;
            if v.mode >= 11.0 {
                v.uv[0] *= scale;
                v.uv[1] *= scale;
                v.params[0] *= scale;
                v.params[1] *= scale;
                v.params[2] *= scale;
                v.params[3] *= scale;
            }
        }
    }
}

pub(crate) struct HudBatch {
    pub(crate) verts: Vec<HudVertex>,
}

impl HudBatch {
    pub(crate) fn new() -> Self {
        Self {
            verts: Vec::with_capacity(4096),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_quad(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        uv0: [f32; 2],
        uv1: [f32; 2],
        color: [f32; 4],
        mode: f32,
    ) {
        self.push_quad_sdf(x0, y0, x1, y1, uv0, uv1, color, color, mode, [0.0; 4]);
    }

    #[allow(clippy::too_many_arguments)]
    fn push_quad_sdf(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        uv0: [f32; 2],
        uv1: [f32; 2],
        top_color: [f32; 4],
        bot_color: [f32; 4],
        mode: f32,
        params: [f32; 4],
    ) {
        if self.verts.len() + 6 > MAX_HUD_VERTS {
            return;
        }
        let v0 = HudVertex {
            pos_px: [x0, y0],
            uv: uv0,
            color: top_color,
            mode,
            params,
        };
        let v1 = HudVertex {
            pos_px: [x1, y0],
            uv: [uv1[0], uv0[1]],
            color: top_color,
            mode,
            params,
        };
        let v2 = HudVertex {
            pos_px: [x1, y1],
            uv: uv1,
            color: bot_color,
            mode,
            params,
        };
        let v3 = HudVertex {
            pos_px: [x0, y1],
            uv: [uv0[0], uv1[1]],
            color: bot_color,
            mode,
            params,
        };
        self.verts.extend_from_slice(&[v0, v1, v2, v0, v2, v3]);
    }

    // Share endpoints between adjacent segments so thick rings have no radial gaps.
    pub(crate) fn annulus(&mut self, center: [f32; 2], inner: f32, outer: f32, color: [f32; 4]) {
        const STEPS: usize = 96;
        if self.verts.len() + 6 * STEPS > MAX_HUD_VERTS {
            return;
        }
        let edge = |step: usize| {
            let a = std::f32::consts::TAU * (step % STEPS) as f32 / STEPS as f32;
            let (s, c) = a.sin_cos();
            [inner, outer].map(|r| HudVertex {
                pos_px: [center[0] + r * c, center[1] + r * s],
                uv: [0.; 2],
                color,
                mode: 0.,
                params: [0.; 4],
            })
        };
        let mut last = edge(0);
        for i in 1..=STEPS {
            let next = edge(i);
            self.verts
                .extend_from_slice(&[last[0], last[1], next[1], last[0], next[1], next[0]]);
            last = next;
        }
    }

    pub(crate) fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) {
        self.push_quad(x, y, x + w, y + h, [0.0, 0.0], [0.0, 0.0], color, 0.0);
    }

    pub(crate) fn rect_outline(&mut self, x: f32, y: f32, w: f32, h: f32, t: f32, color: [f32; 4]) {
        self.rect(x, y, w, t, color);
        self.rect(x, y + h - t, w, t, color);
        self.rect(x, y + t, t, (h - 2.0 * t).max(0.0), color);
        self.rect(x + w - t, y + t, t, (h - 2.0 * t).max(0.0), color);
    }

    pub(crate) fn shadow_line(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        thick: f32,
        col: [f32; 4],
    ) {
        self.line(x0, y0, x1, y1, thick + 2.0, [0.01, 0.015, 0.02, 0.82]);
        self.line(x0, y0, x1, y1, thick, col);
    }

    pub(crate) fn line(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        thickness: f32,
        color: [f32; 4],
    ) {
        if self.verts.len() + 6 > MAX_HUD_VERTS {
            return;
        }
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len = dx.hypot(dy);
        if len < 0.01 {
            return;
        }
        let nx = (-dy / len) * (thickness * 0.5);
        let ny = (dx / len) * (thickness * 0.5);
        let p0 = [x0 + nx, y0 + ny];
        let p1 = [x1 + nx, y1 + ny];
        let p2 = [x1 - nx, y1 - ny];
        let p3 = [x0 - nx, y0 - ny];
        let mk = |pos_px| HudVertex {
            pos_px,
            uv: [0.0, 0.0],
            color,
            mode: 0.0,
            params: [0.0; 4],
        };
        self.verts
            .extend_from_slice(&[mk(p0), mk(p1), mk(p2), mk(p0), mk(p2), mk(p3)]);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn arc(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        start_deg: f32,
        end_deg: f32,
        segments: usize,
        thickness: f32,
        color: [f32; 4],
    ) {
        let segs = segments.max(2);
        let a0 = start_deg.to_radians();
        let a1 = end_deg.to_radians();
        for i in 0..segs {
            let t0 = i as f32 / segs as f32;
            let t1 = (i + 1) as f32 / segs as f32;
            let ang0 = a0 + (a1 - a0) * t0;
            let ang1 = a0 + (a1 - a0) * t1;
            self.line(
                cx + ang0.cos() * radius,
                cy + ang0.sin() * radius,
                cx + ang1.cos() * radius,
                cy + ang1.sin() * radius,
                thickness,
                color,
            );
        }
    }

    pub(crate) fn push_tri(&mut self, p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], color: [f32; 4]) {
        if self.verts.len() + 3 > MAX_HUD_VERTS {
            return;
        }
        let mk = |pos_px| HudVertex {
            pos_px,
            uv: [0.0, 0.0],
            color,
            mode: 0.0,
            params: [0.0; 4],
        };
        self.verts.extend_from_slice(&[mk(p0), mk(p1), mk(p2)]);
    }

    /// AA SDF filled rectangle with vertical top->bottom gradient (`corner >= 0` rounded, `< 0` 45° chamfer).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sdf_rect_grad(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        corner: f32,
        top_col: [f32; 4],
        bot_col: [f32; 4],
    ) {
        if w <= 0.0 || h <= 0.0 || (top_col[3] <= 0.001 && bot_col[3] <= 0.001) {
            return;
        }
        let hw = w * 0.5;
        let hh = h * 0.5;
        self.push_quad_sdf(
            x,
            y,
            x + w,
            y + h,
            [-hw, -hh],
            [hw, hh],
            top_col,
            bot_col,
            11.0,
            [hw, hh, corner, 0.0],
        );
    }

    /// AA SDF perimeter border with subtle 1px top highlight (`corner >= 0` rounded, `< 0` 45° chamfer).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sdf_border(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        corner: f32,
        border_px: f32,
        col: [f32; 4],
    ) {
        if w <= 0.0 || h <= 0.0 || border_px <= 0.0 || col[3] <= 0.001 {
            return;
        }
        let hw = w * 0.5;
        let hh = h * 0.5;
        self.push_quad_sdf(
            x,
            y,
            x + w,
            y + h,
            [-hw, -hh],
            [hw, hh],
            col,
            col,
            12.0,
            [hw, hh, corner, border_px],
        );
    }

    /// Soft SDF drop shadow padded by `blur_px * 1.5` and strictly clamped into `[0..vp_w, 0..vp_h]`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sdf_shadow_clamped(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        corner: f32,
        blur_px: f32,
        offset_y: f32,
        col: [f32; 4],
        vp_w: f32,
        vp_h: f32,
    ) {
        if w <= 0.0 || h <= 0.0 || blur_px <= 0.0 || col[3] <= 0.001 || vp_w <= 0.0 || vp_h <= 0.0 {
            return;
        }
        let hw = w * 0.5;
        let hh = h * 0.5;
        let cx = x + hw;
        let cy = y + hh + offset_y;
        let pad = blur_px * 1.5;
        let qx0 = (x - pad).clamp(0.0, vp_w);
        let qy0 = (y + offset_y - pad).clamp(0.0, vp_h);
        let qx1 = (x + w + pad).clamp(0.0, vp_w);
        let qy1 = (y + h + offset_y + pad).clamp(0.0, vp_h);
        if qx1 <= qx0 || qy1 <= qy0 {
            return;
        }
        self.push_quad_sdf(
            qx0,
            qy0,
            qx1,
            qy1,
            [qx0 - cx, qy0 - cy],
            [qx1 - cx, qy1 - cy],
            col,
            col,
            13.0,
            [hw, hh, corner, blur_px],
        );
    }

    /// Frosted-glass blurred backdrop masked by SDF (`mode = 14.0`, zero GPU cost when unused).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sdf_frosted(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        corner: f32,
        tint: [f32; 4],
    ) {
        if w <= 0.0 || h <= 0.0 || tint[3] <= 0.001 {
            return;
        }
        let hw = w * 0.5;
        let hh = h * 0.5;
        self.push_quad_sdf(
            x,
            y,
            x + w,
            y + h,
            [-hw, -hh],
            [hw, hh],
            tint,
            tint,
            14.0,
            [hw, hh, corner, 0.0],
        );
    }

    /// Unified tactical UI panel: clamped drop shadow + frosted/gradient SDF body + AA top-sheen border.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ui_panel(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        corner: f32,
        tint: [f32; 4],
        border: [f32; 4],
        frosted: bool,
        vp_w: f32,
        vp_h: f32,
    ) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let shadow_a = 0.42 * tint[3].clamp(0.0, 1.0);
        if shadow_a > 0.005 {
            self.sdf_shadow_clamped(
                x,
                y,
                w,
                h,
                corner,
                10.0,
                3.0,
                [0.0, 0.0, 0.0, shadow_a],
                vp_w,
                vp_h,
            );
        }
        if frosted {
            self.sdf_frosted(x, y, w, h, corner, tint);
        } else {
            self.sdf_rect_grad(
                x,
                y,
                w,
                h,
                corner,
                lift_srgb(tint, 0.025),
                lift_srgb(tint, -0.015),
            );
        }
        if border[3] > 0.001 {
            self.sdf_border(x, y, w, h, corner, 1.25, border);
        }
    }

    /// Unified tactical interactive button with hover/active SDF shading and crisp shadowed label.
    #[allow(clippy::too_many_arguments, dead_code)]
    pub(crate) fn ui_button(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        corner: f32,
        label: &str,
        scale: f32,
        hovered: bool,
        active: bool,
        accent: [f32; 4],
    ) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let (top_col, bot_col, border_col, border_w, fg) = if active {
            let base = lerp_srgb(OLIVE_BG_SEL, accent, 0.28);
            (
                lift_srgb(base, 0.04),
                lift_srgb(base, -0.03),
                [accent[0], accent[1], accent[2], 0.98],
                1.5,
                CREAM_TEXT,
            )
        } else if hovered {
            let base = lerp_srgb(OLIVE_BG, accent, 0.14);
            (
                lift_srgb(base, 0.05),
                lift_srgb(base, -0.01),
                lerp_srgb(OLIVE_BORDER, accent, 0.55),
                1.35,
                CREAM_TEXT,
            )
        } else {
            (
                lift_srgb(OLIVE_BG, 0.02),
                lift_srgb(OLIVE_BG_DARK, -0.01),
                OLIVE_BORDER,
                1.15,
                CREAM_MUTED,
            )
        };
        self.sdf_rect_grad(x, y, w, h, corner, top_col, bot_col);
        self.sdf_border(x, y, w, h, corner, border_w, border_col);
        if active {
            let inset = corner.abs().min(w * 0.25).max(3.0);
            let bar_w = (w - inset * 2.0).max(4.0);
            self.rect(
                x + (w - bar_w) * 0.5,
                y + h - 2.5,
                bar_w,
                2.5,
                [accent[0], accent[1], accent[2], 0.96],
            );
        }
        let chars = label.chars().count().max(1) as f32;
        let fit = scale.min(((w - 10.0).max(6.0) / (chars * 6.0)).max(0.75));
        let tw = chars * 6.0 * fit;
        self.text_shadow(x + (w - tw) * 0.5, y + (h - 7.0 * fit) * 0.5, fit, label, fg);
    }

    /// Compact SDF status/key pill badge with centered shadowed text.
    #[allow(clippy::too_many_arguments, dead_code)]
    pub(crate) fn ui_pill(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        text: &str,
        scale: f32,
        bg: [f32; 4],
        border: [f32; 4],
        fg: [f32; 4],
    ) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let corner = (h * 0.35).min(6.0);
        self.sdf_rect_grad(x, y, w, h, corner, lift_srgb(bg, 0.02), lift_srgb(bg, -0.015));
        if border[3] > 0.001 {
            self.sdf_border(x, y, w, h, corner, 1.1, border);
        }
        let chars = text.chars().count().max(1) as f32;
        let fit = scale.min(((w - 8.0).max(6.0) / (chars * 6.0)).max(0.75));
        let tw = chars * 6.0 * fit;
        self.text_shadow(x + (w - tw) * 0.5, y + (h - 7.0 * fit) * 0.5, fit, text, fg);
    }

    /// Rounded AA SDF progress bar (`frac` clamped to `0..=1`).
    #[allow(clippy::too_many_arguments, dead_code)]
    pub(crate) fn ui_progress_bar(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        frac: f32,
        bg: [f32; 4],
        fill: [f32; 4],
        border: [f32; 4],
    ) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let r = (h * 0.45).min(4.0);
        self.sdf_rect_grad(x, y, w, h, r, bg, bg);
        let fw = w * frac.clamp(0.0, 1.0);
        if fw > 0.5 {
            self.sdf_rect_grad(
                x,
                y,
                fw,
                h,
                r.min(fw * 0.5),
                lift_srgb(fill, 0.05),
                lift_srgb(fill, -0.04),
            );
        }
        if border[3] > 0.001 {
            self.sdf_border(x, y, w, h, r, 1.0, border);
        }
    }

    /// Draws an authored 32×32 GPU item sprite from `item_pack::ICONS` (`mode = 9`) or fallback icon.
    pub(crate) fn item_icon(&mut self, item_id: &str, x: f32, y: f32, size: f32, alpha: f32) {
        let a = alpha.clamp(0.0, 1.0);
        if size <= 0.0 || a <= 0.001 {
            return;
        }
        let radius = size * 0.5;
        draw_hotbar_item_icon(
            self,
            x + radius,
            y + radius,
            radius,
            item_id,
            [CREAM_TEXT[0], CREAM_TEXT[1], CREAM_TEXT[2], a],
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn chamfered_panel(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        cut: f32,
        fill: [f32; 4],
        border: [f32; 4],
        border_w: f32,
    ) {
        let c = cut.min(w * 0.35).min(h * 0.35).max(0.0);
        let corner = -c;
        self.sdf_rect_grad(
            x,
            y,
            w,
            h,
            corner,
            lift_srgb(fill, 0.022),
            lift_srgb(fill, -0.014),
        );
        if border[3] > 0.001 && border_w > 0.0 {
            self.sdf_border(x, y, w, h, corner, border_w.max(1.0), border);
        }
    }

    fn text_with_mode(
        &mut self,
        mut x: f32,
        y: f32,
        scale: f32,
        text: &str,
        color: [f32; 4],
        mode: f32,
    ) {
        let adv = 6.0 * scale;
        let gw = 5.0 * scale;
        let gh = 7.0 * scale;
        for ch in text.chars() {
            if ch != ' '
                && let Some(code) = glyph_index(ch)
            {
                let col = code % FONT_COLS;
                let row = code / FONT_COLS;
                let u0 = (col * CELL_W) as f32 / ATLAS_W as f32;
                let v0 = (row * CELL_H) as f32 / ATLAS_H as f32;
                let u1 = (col * CELL_W + 5) as f32 / ATLAS_W as f32;
                let v1 = (row * CELL_H + 7) as f32 / ATLAS_H as f32;
                self.push_quad(x, y, x + gw, y + gh, [u0, v0], [u1, v1], color, mode);
            }
            x += adv;
        }
    }

    pub(crate) fn text(&mut self, x: f32, y: f32, scale: f32, text: &str, color: [f32; 4]) {
        self.text_with_mode(x, y, scale, text, color, 1.0);
    }

    /// Draws text with a drop shadow emitted in `mode = 1.25` (keeps `v.mode == 1.0` legibility tests exact).
    pub(crate) fn text_shadow(&mut self, x: f32, y: f32, scale: f32, text: &str, color: [f32; 4]) {
        let off = (scale * 0.6).round().max(1.0);
        let sh = [0.02, 0.03, 0.04, (0.78 * color[3]).clamp(0.0, 1.0)];
        self.text_with_mode(x + off, y + off, scale, text, sh, 1.25);
        self.text_with_mode(x, y, scale, text, color, 1.0);
    }

    #[allow(dead_code)]
    pub(crate) fn text_shadow_centered(
        &mut self,
        cx: f32,
        y: f32,
        scale: f32,
        text: &str,
        color: [f32; 4],
    ) {
        let w = text.chars().count() as f32 * 6.0 * scale;
        self.text_shadow(cx - w * 0.5, y, scale, text, color);
    }

    #[allow(dead_code)]
    pub(crate) fn text_shadow_right(
        &mut self,
        rx: f32,
        y: f32,
        scale: f32,
        text: &str,
        color: [f32; 4],
    ) {
        let w = text.chars().count() as f32 * 6.0 * scale;
        self.text_shadow(rx - w, y, scale, text, color);
    }

    pub(crate) fn text_centered(
        &mut self,
        cx: f32,
        y: f32,
        scale: f32,
        text: &str,
        color: [f32; 4],
    ) {
        let w = text.chars().count() as f32 * 6.0 * scale;
        self.text(cx - w * 0.5, y, scale, text, color);
    }

    pub(crate) fn text_right(&mut self, rx: f32, y: f32, scale: f32, text: &str, color: [f32; 4]) {
        let w = text.chars().count() as f32 * 6.0 * scale;
        self.text(rx - w, y, scale, text, color);
    }
}

fn localize_module_ru(id: &str) -> &'static str {
    let lo = id.to_ascii_lowercase();
    if lo.contains("right_track") {
        "ПРАВАЯ ГУСЕНИЦА"
    } else if lo.contains("left_track") {
        "ЛЕВАЯ ГУСЕНИЦА"
    } else if lo.contains("track") {
        "ГУСЕНИЦА"
    } else if lo.contains("engine") {
        "ДВИГАТЕЛЬ"
    } else if lo.contains("transmission") {
        "ТРАНСМИССИЯ"
    } else if lo.contains("breech") {
        "КАЗЕННИК"
    } else if lo.contains("barrel") {
        "СТВОЛ"
    } else if lo.contains("turret_ring") || lo.contains("turret_drive") {
        "ПОГОН БАШНИ"
    } else if lo.contains("ammo") {
        "БОЕУКЛАДКА"
    } else if lo.contains("fuel") {
        "ТОПЛИВНЫЙ БАК"
    } else if lo.contains("gunner") {
        "НАВОДЧИК"
    } else if lo.contains("driver") {
        "МЕХВОД"
    } else if lo.contains("commander") {
        "КОМАНДИР"
    } else if lo.contains("loader") {
        "ЗАРЯЖАЮЩИЙ"
    } else if lo.contains("optic") || lo.contains("sight") {
        "ОПТИКА"
    } else {
        "МОДУЛЬ"
    }
}

fn format_vehicle_short_name(spec_id: &str) -> String {
    match spec_id {
        "m1a2_sepv3_abrams" => "M1A2 SEP V3".to_owned(),
        "t90m_proryv" => "Т-90М".to_owned(),
        "leopard_2a7v" => "LEOPARD 2A7V".to_owned(),
        "bradley_m2a4" => "M2A4 BRADLEY".to_owned(),
        "bmp3m" => "БМП-3М".to_owned(),
        "bm21_grad" => "БМ-21 ГРАД".to_owned(),
        "m142_himars" => "M142 HIMARS".to_owned(),
        "m109a7_paladin" => "M109A7 PALADIN".to_owned(),
        "msta_s_2s19" => "2С19 МСТА-С".to_owned(),
        _ => spec_id.replace('_', " ").to_ascii_uppercase(),
    }
}

fn format_uav_short_name(spec_id: &str) -> String {
    let lo = spec_id.to_ascii_lowercase();
    if lo.contains("mavic") {
        "MAVIC 3T".to_owned()
    } else if lo.contains("fpv") {
        "FPV-ДРОН".to_owned()
    } else if lo.contains("puma") {
        "RQ-20 PUMA".to_owned()
    } else if lo.contains("lancet") {
        "ЛАНЦЕТ-3".to_owned()
    } else if lo.contains("shahed") {
        "ШАХЕД-136".to_owned()
    } else {
        spec_id.replace('_', " ").to_ascii_uppercase()
    }
}

fn localize_med_item_ru(id: &str) -> Option<&'static str> {
    match id {
        "field_plaster" => Some("ПОЛЕВОЙ ПЛАСТЫРЬ"),
        "aseptic_bandage" | "bandage_field" => Some("АСЕПТИЧЕСКИЙ БИНТ"),
        "tourniquet_cat" => Some("ЖГУТ CAT"),
        "hemostatic_gauze" => Some("ГЕМОСТАТИК"),
        "alu_splint" | "splint_sam" => Some("ШИНА SAM"),
        "ifak_medkit" | "ifak_kit" => Some("АПТЕЧКА IFAK"),
        "cms_kit" => Some("ХИРУРГ. НАБОР CMS"),
        "analgin_blister" | "painkiller_tabs" => Some("АНАЛЬГИН"),
        "charcoal_blister" => Some("АКТИВИР. УГОЛЬ"),
        "adrenaline_syringe" => Some("ШПРИЦ АДРЕНАЛИНА"),
        "morphine_syringe" => Some("ШПРИЦ МОРФИНА"),
        "water_bottle" | "canteen_water" => Some("ВОДА"),
        "energy_drink" => Some("ЭНЕРГЕТИК"),
        "tushonka_can" => Some("ТУШЁНКА"),
        "ration_bar" | "mre_ration" => Some("СУХПАЁК"),
        _ => None,
    }
}

fn fit_text_scale(text: &str, preferred: f32, max_w: f32, max_h: f32) -> f32 {
    let chars = text.chars().count().max(1) as f32;
    let by_w = (max_w - 2.0).max(1.0) / (chars * 6.0);
    let by_h = (max_h - 2.0).max(1.0) / 7.0;
    preferred.min(by_w).min(by_h).max(0.32)
}

fn text_shadow_right_clamped(
    b: &mut HudBatch,
    rx: f32,
    y: f32,
    scale: f32,
    text: &str,
    color: [f32; 4],
    min_x: f32,
) {
    let off = (scale * 0.6).round().max(1.0);
    let tw = text.chars().count() as f32 * 6.0 * scale;
    let x = (rx - tw - off).max(min_x);
    b.text_shadow(x, y, scale, text, color);
}

fn build_nearest_vehicle_callout(
    vid: u32,
    rec: &ClientVehicleRecord,
    player_pos: DVec3,
    world_state: &Sector0ClientWorldState,
    catalog: &VehicleSpecCatalog,
) -> WorldCallout {
    let spec = catalog.get(&rec.spec_id);
    let geo = catalog.geo(&rec.spec_id);
    let vehicle_name = match rec.spec_id.as_str() {
        "m1a2_sepv3_abrams"
        | "t90m_proryv"
        | "leopard_2a7v"
        | "bradley_m2a4"
        | "bmp3m"
        | "bm21_grad"
        | "m142_himars"
        | "m109a7_paladin"
        | "msta_s_2s19" => format_vehicle_short_name(&rec.spec_id),
        _ => spec
            .map(|s| s.display_name.to_ascii_uppercase())
            .unwrap_or_else(|| format_vehicle_short_name(&rec.spec_id)),
    };
    let upm = spec
        .map(|s| s.units_per_meter)
        .filter(|u| u.is_finite() && *u > 0.0)
        .unwrap_or(16.0);
    let hull_pos = DVec3::from_array(rec.smooth_pos());
    let hull_quat = rec.smooth_hull_quat();

    // Check MLRS/wheeled cab doors first (tracks live rotated door leaf pivot).
    if let Some(g) = geo {
        let door_candidates = [
            (
                true,
                g.find_bone("door_left")
                    .or_else(|| g.find_bone("cab_door_left"))
                    .or_else(|| g.find_bone("door_l")),
            ),
            (
                false,
                g.find_bone("door_right")
                    .or_else(|| g.find_bone("cab_door_right"))
                    .or_else(|| g.find_bone("door_r")),
            ),
        ];
        let mut best_door: Option<(bool, bool, DVec3, f64)> = None;
        for (is_left, bone_opt) in door_candidates {
            let Some(bone) = bone_opt else {
                continue;
            };
            let door = if is_left {
                &rec.left_door
            } else {
                &rec.right_door
            };
            let pivot_m = Vec3::new(-bone.pivot[0], bone.pivot[1], bone.pivot[2]) / upm;
            let rest_mid_m = bone.cubes.first().map_or(
                pivot_m + Vec3::new(0.0, 0.0, 0.45),
                |c| {
                    let cx = c.origin[0] + c.size[0] * 0.5;
                    let cy = c.origin[1] + c.size[1] * 0.5;
                    let cz = c.origin[2] + c.size[2] * 0.5;
                    Vec3::new(-cx, cy, cz) / upm
                },
            );
            let angle_rad = door.smooth_angle_rad(rec.state_interp_t);
            let open_rad = if angle_rad.is_finite() {
                if is_left { -angle_rad } else { angle_rad }
            } else {
                0.0
            };
            let live_local = pivot_m + Quat::from_rotation_y(open_rad) * (rest_mid_m - pivot_m);
            let world_pt = hull_pos + (hull_quat * live_local).as_dvec3();
            let dist_sq = world_pt.distance_squared(player_pos);
            if best_door.is_none_or(|(_, _, _, d)| dist_sq < d) {
                best_door = Some((is_left, door.is_open(), world_pt, dist_sq));
            }
        }
        if let Some((is_left, door_is_open, door_world, _)) = best_door {
            let id = (u64::from(vid) << 8) | if is_left { 0x11 } else { 0x12 };
            return if door_is_open {
                WorldCallout {
                    id,
                    world_pos: door_world.to_array(),
                    key: "ПКМ/E".to_owned(),
                    action: "СЕСТЬ (ВОДИТЕЛЬ)".to_owned(),
                    subtitle: Some(vehicle_name),
                    secondary: Some("[F] ЗАКРЫТЬ".to_owned()),
                    accent: [0.56, 0.92, 0.44, 1.0],
                }
            } else {
                WorldCallout {
                    id,
                    world_pos: door_world.to_array(),
                    key: "F".to_owned(),
                    action: "ОТКРЫТЬ ДВЕРЬ".to_owned(),
                    subtitle: Some(vehicle_name),
                    secondary: None,
                    accent: [0.96, 0.76, 0.28, 1.0],
                }
            };
        }
    }

    // Tanks / SPGs / open-hatch vehicles: anchor to nearest free seat/hatch pivot.
    let mut best_seat: Option<(usize, DVec3, f64)> = None;
    if let Some(s) = spec {
        let turret_piv = catalog.turret_pivot_local_m(&rec.spec_id);
        let turret_rot = Quat::from_rotation_y(rec.smooth_turret_yaw_rad());
        let has_free = s
            .seats
            .iter()
            .any(|seat| world_state.seat_occupant(vid, &seat.id).is_none());
        for (idx, seat) in s.seats.iter().enumerate() {
            if has_free && world_state.seat_occupant(vid, &seat.id).is_some() {
                continue;
            }
            let mut local_m = Vec3::new(-seat.eye_pos[0], seat.eye_pos[1], seat.eye_pos[2]) / upm;
            if !matches!(
                seat.parent_bone.as_str(),
                "hull_body" | "chassis" | "cab" | "root" | ""
            ) {
                local_m = turret_piv + turret_rot * (local_m - turret_piv);
            }
            let world_pt = hull_pos + (hull_quat * local_m).as_dvec3();
            let dist_sq = world_pt.distance_squared(player_pos);
            if best_seat.is_none_or(|(_, _, d)| dist_sq < d) {
                best_seat = Some((idx, world_pt, dist_sq));
            }
        }
    }
    let (seat_idx, hatch_world) = best_seat.map_or_else(
        || (0usize, hull_pos + (hull_quat * Vec3::new(0.0, 1.8, 0.0)).as_dvec3()),
        |(idx, pt, _)| (idx, pt),
    );
    WorldCallout {
        id: (u64::from(vid) << 8) | 0x20 | (seat_idx as u64 & 0x0F),
        world_pos: hatch_world.to_array(),
        key: "E".to_owned(),
        action: "СЕСТЬ".to_owned(),
        subtitle: Some(format!("{vehicle_name} · ЛЮК")),
        secondary: None,
        accent: [0.96, 0.76, 0.28, 1.0],
    }
}

fn has_blocking_callout_modal(st: &ExtractedHudState) -> bool {
    st.infantry_med_inspect_open
        || st.tactical.arty_open
        || st.tactical.uav_tablet_open
        || st.tactical.radio_panel_open
        || st.tactical.ew_panel_open
        || st.tactical.gear_panel != GearPanelKind::None
        || st.tactical.bench.is_some()
}

fn resolve_infantry_world_callout(st: &ExtractedHudState) -> Option<WorldCallout> {
    if has_blocking_callout_modal(st) || st.infantry_ads_progress > 0.35 {
        return None;
    }
    if let Some(ref l) = st.tactical.aimed_launcher {
        let name = if l.spec_id.to_ascii_lowercase().contains("lancet") {
            "ПУ ЛАНЦЕТ-3"
        } else {
            "ПУ ШАХЕД-136"
        };
        let can_pack = l.state == 0 || l.state == 3;
        if l.holding_matching_drone && l.state == 3 {
            return Some(WorldCallout {
                id: 0x4000_0000 | u64::from(l.id),
                world_pos: [l.pos[0], l.pos[1] + 0.85, l.pos[2]],
                key: "ПКМ".to_owned(),
                action: "ЗАРЯДИТЬ БПЛА".to_owned(),
                subtitle: Some(name.to_owned()),
                secondary: Some("[E] КАРТА ПУСКА · [SHFT+E] СВЕРН.".to_owned()),
                accent: [0.46, 0.94, 0.52, 1.0],
            });
        }
        let secondary = if l.state == 3 && !l.needs_drone_item {
            Some("[R] ЗАРЯД · [SHFT+E] СВЕРН.".to_owned())
        } else if l.state == 3 && l.needs_drone_item {
            Some("НУЖЕН БПЛА · [SHFT+E] СВЕРН.".to_owned())
        } else if can_pack {
            Some("[SHFT+E] СВЕРН.".to_owned())
        } else {
            None
        };
        return Some(WorldCallout {
            id: 0x4000_0000 | u64::from(l.id),
            world_pos: [l.pos[0], l.pos[1] + 0.85, l.pos[2]],
            key: "E".to_owned(),
            action: "КАРТА ПУСКА".to_owned(),
            subtitle: Some(name.to_owned()),
            secondary,
            accent: [0.96, 0.76, 0.28, 1.0],
        });
    }
    if let Some(ref r) = st.tactical.aimed_landed_uav {
        return Some(WorldCallout {
            id: 0x5000_0000 | u64::from(r.uav_id),
            world_pos: [r.pos[0], r.pos[1] + 0.25, r.pos[2]],
            key: "E".to_owned(),
            action: "ЗАБРАТЬ БПЛА".to_owned(),
            subtitle: Some(format_uav_short_name(&r.spec_id)),
            secondary: None,
            accent: [0.42, 0.90, 0.80, 1.0],
        });
    }
    if let Some(ref j) = st.aimed_ew_jammer {
        return Some(WorldCallout {
            id: 0x6000_0000 | u64::from(j.jammer_id),
            world_pos: [j.pos[0], j.pos[1] + 0.40, j.pos[2]],
            key: "SHFT+F".to_owned(),
            action: "ЗАБРАТЬ РЭБ".to_owned(),
            subtitle: Some(if j.active {
                "КУПОЛ РЭБ · АКТИВЕН".to_owned()
            } else {
                "КУПОЛ РЭБ · ВЫКЛ.".to_owned()
            }),
            secondary: Some("[F7] НАСТРОЙКА РЭБ".to_owned()),
            accent: if j.active {
                [0.96, 0.58, 0.24, 1.0]
            } else {
                [0.62, 0.84, 0.94, 1.0]
            },
        });
    }
    st.nearest_vehicle_callout.clone()
}

fn resolve_cab_radio_world_pos(st: &ExtractedHudState) -> Option<[f64; 3]> {
    let rec = st.seated_vehicle.as_ref()?;
    let spec = st.seated_spec.as_ref()?;
    let panel = spec.cab_radio.as_ref()?;
    let u = spec.units_per_meter;
    if !u.is_finite() || u <= 0.0 {
        return None;
    }
    let center_local = Vec3::from_array(panel.center_u) * Vec3::new(-1.0, 1.0, 1.0) / u;
    let world = DVec3::from_array(rec.smooth_pos()) + (rec.smooth_hull_quat() * center_local).as_dvec3();
    Some(world.to_array())
}

fn resolve_cab_screen_anchor(cab: CabRadioAimInfo, w: f32, h: f32) -> [f32; 2] {
    let [ax, ay] = cab.anchor_px;
    if !ax.is_finite() || !ay.is_finite() {
        return [w * 0.5, h * 0.5];
    }
    let px = if (0.0..=1.0).contains(&ax) && (0.0..=1.0).contains(&ay) && w > 2.0 && h > 2.0 {
        ax * w
    } else {
        ax
    };
    let py = if (0.0..=1.0).contains(&ax) && (0.0..=1.0).contains(&ay) && w > 2.0 && h > 2.0 {
        ay * h
    } else {
        ay
    };
    [
        px.clamp(8.0, (w - 8.0).max(8.0)),
        py.clamp(8.0, (h - 8.0).max(8.0)),
    ]
}

#[allow(clippy::too_many_arguments)]
fn draw_cab_radio_off_brackets(
    b: &mut HudBatch,
    cab: CabRadioAimInfo,
    radio_world_pos: Option<[f64; 3]>,
    clip_from_rel: Option<Mat4>,
    cam_sec: [i32; 3],
    elapsed_s: f32,
    w: f32,
    h: f32,
) {
    let [ax, ay] = radio_world_pos
        .and_then(|wp| project_world_callout(wp, clip_from_rel, cam_sec, w, h))
        .unwrap_or_else(|| resolve_cab_screen_anchor(cab, w, h));
    let s = (h / 720.0).clamp(0.8, 2.0);
    let raw_sz = if cab.size_px.is_finite() && cab.size_px > 0.0 {
        if cab.size_px <= 1.0 {
            cab.size_px * h
        } else {
            cab.size_px
        }
    } else {
        84.0 * s
    };
    let box_w = raw_sz.clamp(40.0 * s, (w * 0.42).max(40.0));
    let box_h = (box_w * (228.0 / 384.0)).clamp(24.0 * s, (h * 0.36).max(24.0));
    let pulse = 0.72 + 0.28 * (elapsed_s * 5.2).sin();
    let pad = (1.0 - pulse) * 3.0 * s;
    let x0 = (ax - box_w * 0.5 - pad).clamp(4.0, (w - 16.0).max(4.0));
    let y0 = (ay - box_h * 0.5 - pad).clamp(4.0, (h - 16.0).max(4.0));
    let x1 = (ax + box_w * 0.5 + pad).clamp(x0 + 8.0, (w - 4.0).max(x0 + 8.0));
    let y1 = (ay + box_h * 0.5 + pad).clamp(y0 + 8.0, (h - 4.0).max(y0 + 8.0));
    let col = if cab.is_green {
        [0.24, 1.0, 0.46, 0.94 * pulse]
    } else {
        [1.0, 0.62, 0.16, 0.94 * pulse]
    };
    b.sdf_border(
        x0,
        y0,
        x1 - x0,
        y1 - y0,
        3.0 * s,
        1.15 * s,
        [col[0], col[1], col[2], 0.34 * pulse],
    );
    let arm = ((x1 - x0).min(y1 - y0) * 0.26).clamp(6.0, 20.0 * s);
    let thick = (2.0 * s).clamp(1.4, 3.0);
    for (cx_p, cy_p, dx, dy) in [
        (x0, y0, 1.0_f32, 1.0_f32),
        (x1, y0, -1.0, 1.0),
        (x0, y1, 1.0, -1.0),
        (x1, y1, -1.0, -1.0),
    ] {
        b.shadow_line(cx_p, cy_p, cx_p + dx * arm, cy_p, thick, col);
        b.shadow_line(cx_p, cy_p, cx_p, cy_p + dy * arm, thick, col);
    }
}

fn draw_toast_icon(
    b: &mut HudBatch,
    icon: ToastIcon,
    cx: f32,
    cy: f32,
    half: f32,
    col: [f32; 4],
) {
    let r = half.max(3.0);
    match icon {
        ToastIcon::None => {}
        ToastIcon::Ammo => {
            let bw = r * 0.62;
            let bh = r * 1.1;
            b.rect(cx - bw * 0.5, cy - bh * 0.15, bw, bh * 0.78, col);
            b.push_tri(
                [cx - bw * 0.5, cy - bh * 0.15],
                [cx, cy - bh * 0.85],
                [cx + bw * 0.5, cy - bh * 0.15],
                col,
            );
        }
        ToastIcon::FireMode => {
            for (idx, dy) in [-r * 0.52, 0.0, r * 0.52].into_iter().enumerate() {
                let len = r * (1.25 - idx as f32 * 0.16);
                b.rect(cx - len * 0.5, cy + dy - r * 0.14, len, r * 0.28, col);
            }
        }
        ToastIcon::Nvg => {
            let lens_r = r * 0.44;
            let off = r * 0.46;
            b.sdf_border(
                cx - off - lens_r,
                cy - lens_r,
                lens_r * 2.0,
                lens_r * 2.0,
                lens_r,
                (r * 0.22).max(1.2),
                col,
            );
            b.sdf_border(
                cx + off - lens_r,
                cy - lens_r,
                lens_r * 2.0,
                lens_r * 2.0,
                lens_r,
                (r * 0.22).max(1.2),
                col,
            );
            b.rect(cx - off * 0.45, cy - r * 0.14, off * 0.9, r * 0.24, col);
        }
        ToastIcon::Bipod => {
            let th = (r * 0.24).max(1.2);
            b.rect(cx - r * 0.55, cy - r * 0.55, r * 1.1, th, col);
            b.line(cx - r * 0.15, cy - r * 0.45, cx - r * 0.72, cy + r * 0.65, th, col);
            b.line(cx + r * 0.15, cy - r * 0.45, cx + r * 0.72, cy + r * 0.65, th, col);
        }
        ToastIcon::Medical => {
            let arm = r * 1.35;
            let bar = (r * 0.44).max(2.0);
            b.rect(cx - arm * 0.5, cy - bar * 0.5, arm, bar, col);
            b.rect(cx - bar * 0.5, cy - arm * 0.5, bar, arm, col);
        }
        ToastIcon::Radio => {
            let th = (r * 0.22).max(1.2);
            b.line(cx, cy + r * 0.68, cx, cy - r * 0.55, th, col);
            b.arc(cx, cy - r * 0.35, r * 0.45, -45.0, 45.0, 6, th, col);
            b.arc(cx, cy - r * 0.35, r * 0.45, 135.0, 225.0, 6, th, col);
            b.arc(cx, cy - r * 0.35, r * 0.78, -45.0, 45.0, 6, th, col);
            b.arc(cx, cy - r * 0.35, r * 0.78, 135.0, 225.0, 6, th, col);
        }
        ToastIcon::Warning => {
            let th = (r * 0.24).max(1.2);
            b.line(cx, cy - r * 0.72, cx - r * 0.76, cy + r * 0.64, th, col);
            b.line(cx, cy - r * 0.72, cx + r * 0.76, cy + r * 0.64, th, col);
            b.line(cx - r * 0.76, cy + r * 0.64, cx + r * 0.76, cy + r * 0.64, th, col);
            b.rect(cx - th * 0.5, cy - r * 0.28, th, r * 0.48, col);
            b.rect(cx - th * 0.5, cy + r * 0.30, th, th, col);
        }
    }
}

fn draw_med_inspect_modal(
    b: &mut HudBatch,
    st: &ExtractedHudState,
    w: f32,
    h: f32,
    med_pip_active: bool,
) {
    let anim = PanelAnim {
        open_t: st.infantry_med_open_t.clamp(0.0, 1.0),
        ..PanelAnim::default()
    };
    let ease = anim.ease_out();
    if ease <= 0.005 {
        return;
    }
    let alpha = ease;
    let layout = compute_med_inspect_layout(w, h);
    let s = layout.scale;
    let [px, py_base, pw, ph] = layout.panel;
    let dy = ((1.0 - ease) * 10.0 * s).min((h - (py_base + ph)).max(0.0));
    let py = py_base + dy;
    let pad = (12.0 * s).min(pw * 0.08).min(ph * 0.08);
    let header_h = (34.0 * s).min(ph * 0.18);

    // 1. Frosted-glass outer triage panel.
    b.ui_panel(
        px,
        py,
        pw,
        ph,
        -(7.0 * s),
        [0.064, 0.080, 0.058, 0.84 * alpha],
        [0.48, 0.64, 0.44, 0.90 * alpha],
        true,
        w,
        h,
    );

    // Header bar.
    let title = if st.infantry_med_inspect.is_some() || st.infantry_med_inspect_waiting {
        "ОСМОТР БОЙЦА"
    } else {
        "СОСТОЯНИЕ ПЕРСОНАЖА"
    };
    let title_max_w = ((pw - pad * 2.0) * 0.58).max(8.0);
    let title_sc = fit_text_scale(title, 1.48 * s, title_max_w, header_h - 4.0 * s);
    b.text_shadow(
        px + pad,
        py + (header_h - 7.0 * title_sc) * 0.5,
        title_sc,
        title,
        [0.72, 0.96, 0.74, alpha],
    );
    let mode_lbl = if st.infantry_med_zone_explicit {
        "[0] АВТО · [ESC]"
    } else {
        "АВТОВЫБОР · [ESC]"
    };
    let mode_max_w = ((pw - pad * 2.0) * 0.40).max(8.0);
    let mode_sc = fit_text_scale(mode_lbl, 1.05 * s, mode_max_w, header_h - 4.0 * s);
    text_shadow_right_clamped(
        b,
        px + pw - pad,
        py + (header_h - 7.0 * mode_sc) * 0.5,
        mode_sc,
        mode_lbl,
        [CREAM_MUTED[0], CREAM_MUTED[1], CREAM_MUTED[2], 0.90 * alpha],
        px + pad + title_max_w,
    );
    b.rect(
        px + pad,
        py + header_h,
        (pw - pad * 2.0).max(1.0),
        1.0,
        [0.46, 0.60, 0.42, 0.42 * alpha],
    );

    // 2. 7 clickable body-zone cards with HP bar, visible max_hp_cap notch, and med_icons.png sprites.
    let full_names = [
        "ГОЛОВА",
        "ГРУДЬ",
        "ЖИВОТ",
        "ЛЕВАЯ РУКА",
        "ПРАВАЯ РУКА",
        "ЛЕВАЯ НОГА",
        "ПРАВАЯ НОГА",
    ];
    let short_names = [
        "ГОЛОВА",
        "ГРУДЬ",
        "ЖИВОТ",
        "ЛЕВ. РУКА",
        "ПРАВ. РУКА",
        "ЛЕВ. НОГА",
        "ПРАВ. НОГА",
    ];
    let amber = [0.98, 0.76, 0.28, alpha];
    let hover_cyan = [0.72, 0.94, 0.96, 0.86 * alpha];
    for i in 0..7 {
        let [rx, ry_base, rw, rh] = layout.zone_rows[i];
        let ry = ry_base + dy;
        let is_selected = st.infantry_med_motion.map_or(
            !st.infantry_med_inspect_waiting && st.infantry_med_selected_zone == i,
            |m| m.0 == i,
        );
        let is_hovered = st.infantry_med_hovered_zone == Some(i);

        let (card_top, card_bot, card_bd, card_bw) = if is_selected {
            (
                [0.24, 0.20, 0.09, 0.90 * alpha],
                [0.16, 0.13, 0.06, 0.92 * alpha],
                amber,
                (1.5 * s).clamp(1.0, 2.0),
            )
        } else if is_hovered {
            (
                [0.13, 0.17, 0.16, 0.86 * alpha],
                [0.09, 0.12, 0.12, 0.88 * alpha],
                hover_cyan,
                (1.25 * s).clamp(1.0, 1.8),
            )
        } else {
            (
                [0.082, 0.100, 0.074, 0.78 * alpha],
                [0.058, 0.072, 0.054, 0.82 * alpha],
                [0.36, 0.44, 0.32, 0.56 * alpha],
                1.0,
            )
        };
        let row_r = (3.5 * s).min(rh * 0.25);
        b.sdf_rect_grad(rx, ry, rw, rh, row_r, card_top, card_bot);
        b.sdf_border(rx, ry, rw, rh, row_r, card_bw, card_bd);
        if is_selected {
            b.rect(
                rx + 1.0,
                ry + 2.0,
                (2.5 * s).clamp(1.5, 3.5),
                (rh - 4.0).max(2.0),
                amber,
            );
        }

        // [1..7] key pill.
        let kp_x = rx + (5.0 * s).min(rw * 0.04);
        let kp_w = (16.0 * s).clamp(10.0, rw * 0.13);
        let kp_h = (rh - 5.0 * s).clamp(8.0, 16.0 * s);
        let kp_y = ry + (rh - kp_h) * 0.5;
        let kp_bg = if is_selected {
            [0.95, 0.72, 0.24, alpha]
        } else if is_hovered {
            [0.24, 0.34, 0.34, 0.92 * alpha]
        } else {
            [0.12, 0.15, 0.11, 0.88 * alpha]
        };
        let kp_fg = if is_selected {
            [0.07, 0.08, 0.05, alpha]
        } else {
            [CREAM_TEXT[0], CREAM_TEXT[1], CREAM_TEXT[2], alpha]
        };
        let kp_r = (2.5 * s).min(kp_h * 0.3);
        b.sdf_rect_grad(kp_x, kp_y, kp_w, kp_h, kp_r, kp_bg, kp_bg);
        if !is_selected {
            b.sdf_border(kp_x, kp_y, kp_w, kp_h, kp_r, 0.9, card_bd);
        }
        let digit = format!("{}", i + 1);
        let d_sc = fit_text_scale(&digit, 1.10 * s, kp_w - 2.0, kp_h - 1.0);
        b.text_centered(
            kp_x + kp_w * 0.5,
            kp_y + (kp_h - 7.0 * d_sc) * 0.5,
            d_sc,
            &digit,
            kp_fg,
        );

        // Extract zone HP, surgical max_hp_cap, and wound/dressing med_icons.png sprite indices.
        let mut sprites: [Option<usize>; 3] = [None; 3];
        let mut sprite_n = 0usize;
        let mut push_sprite = |idx: usize| {
            if sprite_n < 3 && !sprites[..sprite_n].contains(&Some(idx)) {
                sprites[sprite_n] = Some(idx);
                sprite_n += 1;
            }
        };
        let (hp_frac, cap_frac, hp_str, hp_col): (Option<f32>, f32, String, [f32; 4]) =
            if st.infantry_med_inspect_waiting {
                (None, 1.0, "—".to_owned(), [0.72, 0.79, 0.72, 0.92 * alpha])
            } else if let Some(z) = st
                .infantry_med_inspect
                .as_ref()
                .and_then(|snap| snap.zones.get(i))
                .or_else(|| st.infantry_medical_detailed.as_ref()?.zones.get(i))
            {
                let base = z.base_max_hp.max(1.0);
                let cap_f = (z.max_hp_cap / base).clamp(0.0, 1.0);
                let hp_f = (z.hp / base).clamp(0.0, cap_f);
                let mut has_heavy = false;
                let mut has_light = false;
                let mut has_frac = false;
                let mut has_shrap = false;
                let mut has_burn = false;
                for wnd in &z.wounds {
                    match wnd.kind {
                        1 => has_heavy = true,
                        0 => has_light = true,
                        2 => has_frac = true,
                        3 => has_shrap = true,
                        4 => has_burn = true,
                        _ => {}
                    }
                }
                for (active, idx) in [
                    (has_heavy, 1usize),
                    (has_light, 0),
                    (has_frac, 2),
                    (has_shrap, 3),
                    (has_burn, 4),
                    (z.dressings_mask != 0, 9),
                ] {
                    if active {
                        push_sprite(idx);
                    }
                }
                let col = if z.hp <= 0.01 || has_heavy {
                    [1.0, 0.34, 0.26, alpha]
                } else if !z.wounds.is_empty() || hp_f < 0.65 {
                    [1.0, 0.76, 0.30, alpha]
                } else {
                    [0.64, 0.94, 0.68, alpha]
                };
                (
                    Some(hp_f),
                    cap_f,
                    format!("{:.0}/{:.0}", z.hp.max(0.0), z.max_hp_cap.max(0.0)),
                    col,
                )
            } else if let Some(ref m) = st.infantry_medical {
                let z = m.zones[i];
                let base = z.max_hp.max(1.0);
                let hp_f = (z.hp / base).clamp(0.0, 1.0);
                if z.bleeding {
                    push_sprite(1);
                }
                if z.fractured {
                    push_sprite(2);
                }
                let col = if z.hp <= 0.01 {
                    [1.0, 0.30, 0.24, alpha]
                } else if z.bleeding || z.fractured || hp_f < 0.65 {
                    [1.0, 0.74, 0.26, alpha]
                } else {
                    [0.64, 0.94, 0.68, alpha]
                };
                (
                    Some(hp_f),
                    1.0,
                    format!("{:.0}/{:.0}", z.hp.max(0.0), z.max_hp.max(0.0)),
                    col,
                )
            } else {
                (Some(1.0), 1.0, "OK".to_owned(), [0.74, 0.90, 0.78, alpha])
            };

        let content_x = kp_x + kp_w + (5.0 * s).min(rw * 0.04);
        let content_r = rx + rw - (5.0 * s).min(rw * 0.04);
        let content_w = (content_r - content_x).max(8.0);
        let bar_h = (4.5 * s).clamp(2.5, (rh * 0.22).max(2.5));
        let top_h = (rh - bar_h - 4.0 * s).max(6.0);
        let top_y = ry + 2.0 * s;

        // Right-aligned HP/CAP readout.
        let hp_max_w = (content_w * 0.36).max(10.0);
        let hp_sc = fit_text_scale(&hp_str, 1.08 * s, hp_max_w, top_h);
        let hp_tw = hp_str.chars().count() as f32 * 6.0 * hp_sc + (hp_sc * 0.6).round().max(1.0);
        let hp_x = (content_r - hp_tw).max(content_x + content_w * 0.55);
        b.text_shadow(
            hp_x,
            top_y + (top_h - 7.0 * hp_sc) * 0.5,
            hp_sc,
            &hp_str,
            hp_col,
        );

        // Wound/dressing med_icons.png sprites immediately left of HP/CAP.
        let icon_sz = (11.0 * s).clamp(6.0, (top_h - 1.0).max(6.0));
        let icon_gap = (2.0 * s).max(1.0);
        let mut cursor_x = hp_x - (4.0 * s).max(2.0);
        for sprite_idx in sprites.into_iter().take(sprite_n).flatten() {
            let ix = cursor_x - icon_sz;
            if ix < content_x + content_w * 0.44 {
                break;
            }
            let iy = top_y + (top_h - icon_sz) * 0.5;
            let u0 = sprite_idx as f32 / 10.0;
            let u1 = (sprite_idx + 1) as f32 / 10.0;
            b.push_quad(
                ix,
                iy,
                ix + icon_sz,
                iy + icon_sz,
                [u0, 0.0],
                [u1, 1.0],
                [1.0, 1.0, 1.0, alpha],
                6.0,
            );
            cursor_x = ix - icon_gap;
        }

        // Russian limb name.
        let zname = if rw < 215.0 {
            short_names[i]
        } else {
            full_names[i]
        };
        let name_max_w = (cursor_x - content_x - 2.0).max(8.0);
        let name_sc = fit_text_scale(zname, 1.15 * s, name_max_w, top_h);
        let name_col = if is_selected {
            [1.0, 0.94, 0.74, alpha]
        } else {
            [CREAM_TEXT[0], CREAM_TEXT[1], CREAM_TEXT[2], alpha]
        };
        b.text_shadow(
            content_x,
            top_y + (top_h - 7.0 * name_sc) * 0.5,
            name_sc,
            zname,
            name_col,
        );

        // HP progress bar with dark-crimson hatched lost-cap segment and crisp cap tick/notch.
        let bar_y = (ry + rh - bar_h - 2.5 * s).clamp(ry + 1.0, (ry + rh - bar_h - 1.0).max(ry + 1.0));
        let bar_r = (bar_h * 0.4).min(2.5);
        b.sdf_rect_grad(
            content_x,
            bar_y,
            content_w,
            bar_h,
            bar_r,
            [0.032, 0.042, 0.032, 0.90 * alpha],
            [0.025, 0.032, 0.025, 0.92 * alpha],
        );
        if let Some(hp_f) = hp_frac {
            if cap_frac < 0.995 {
                let cap_x = content_x + content_w * cap_frac;
                let lost_w = (content_x + content_w - cap_x).max(0.0);
                if lost_w > 0.5 {
                    b.rect(
                        cap_x,
                        bar_y,
                        lost_w,
                        bar_h,
                        [0.36, 0.08, 0.10, 0.90 * alpha],
                    );
                    // Subtle hatch stripes inside lost max-HP cap zone.
                    let step = (4.0 * s).max(2.5);
                    let mut hx = cap_x + step * 0.5;
                    while hx + 1.0 < content_x + content_w {
                        b.rect(hx, bar_y, 1.0, bar_h, [0.58, 0.14, 0.16, 0.65 * alpha]);
                        hx += step;
                    }
                }
            }
            let fill_w = content_w * hp_f;
            if fill_w > 0.5 {
                let bar_col = if hp_f <= 0.01 {
                    [0.45, 0.16, 0.16, alpha]
                } else if hp_f < 0.35 {
                    [0.96, 0.28, 0.22, alpha]
                } else if hp_f < 0.70 {
                    [0.96, 0.74, 0.26, alpha]
                } else {
                    [0.44, 0.86, 0.52, alpha]
                };
                b.sdf_rect_grad(
                    content_x,
                    bar_y,
                    fill_w,
                    bar_h,
                    bar_r.min(fill_w * 0.5),
                    lift_srgb(bar_col, 0.06),
                    lift_srgb(bar_col, -0.05),
                );
            }
            if cap_frac < 0.995 {
                let notch_w = (1.6 * s).clamp(1.2, 2.5);
                let notch_x = (content_x + content_w * cap_frac - notch_w * 0.5)
                    .clamp(content_x, (content_x + content_w - notch_w).max(content_x));
                let ny0 = (bar_y - 1.5 * s).max(ry + 1.0);
                let ny1 = (bar_y + bar_h + 1.5 * s).min(ry + rh - 1.0);
                b.rect(
                    notch_x,
                    ny0,
                    notch_w,
                    (ny1 - ny0).max(bar_h),
                    [1.0, 0.78, 0.64, 0.96 * alpha],
                );
            }
        }
    }

    // 3. 3D Mannequin PiP (EXACT 6-vertex mode == 5.0 quad inside layout.pip).
    let [pip_x, pip_y_base, pip_w, pip_h] = layout.pip;
    let pip_y = pip_y_base + dy;
    let pip_r = (4.0 * s).min(pip_w * 0.15).min(pip_h * 0.15);
    b.sdf_rect_grad(
        pip_x,
        pip_y,
        pip_w,
        pip_h,
        pip_r,
        [0.042, 0.058, 0.046, 0.76 * alpha],
        [0.030, 0.042, 0.034, 0.84 * alpha],
    );
    b.sdf_border(
        pip_x,
        pip_y,
        pip_w,
        pip_h,
        pip_r,
        1.0,
        [0.42, 0.64, 0.46, 0.62 * alpha],
    );
    if med_pip_active && !st.infantry_med_inspect_waiting {
        b.push_quad(
            pip_x,
            pip_y,
            pip_x + pip_w,
            pip_y + pip_h,
            [0.0, 0.0],
            [1.0, 1.0],
            [1.0, 1.0, 1.0, alpha],
            5.0,
        );
    } else if st.infantry_med_inspect_waiting {
        let wait_lbl = "ОЖИДАНИЕ...";
        let w_sc = fit_text_scale(wait_lbl, 1.05 * s, pip_w - 6.0, pip_h - 6.0);
        b.text_shadow_centered(
            pip_x + pip_w * 0.5,
            pip_y + (pip_h - 7.0 * w_sc) * 0.5,
            w_sc,
            wait_lbl,
            [0.72, 0.84, 0.74, 0.90 * alpha],
        );
    }

    // 4. Vitals panel below 3D mannequin (hydration, energy, pain, toxicity + status pills).
    let [vx, vy_base, vw, vh] = layout.vitals;
    let vy = vy_base + dy;
    let vr = (4.0 * s).min(vw * 0.12).min(vh * 0.25);
    b.sdf_rect_grad(
        vx,
        vy,
        vw,
        vh,
        vr,
        [0.056, 0.070, 0.052, 0.84 * alpha],
        [0.042, 0.054, 0.040, 0.88 * alpha],
    );
    b.sdf_border(vx, vy, vw, vh, vr, 1.0, [0.38, 0.48, 0.36, 0.64 * alpha]);

    let vpad = (5.0 * s).min(vw * 0.08).min(vh * 0.14);
    let vi_x = vx + vpad;
    let vi_y = vy + vpad;
    let vi_w = (vw - vpad * 2.0).max(8.0);
    let vi_h = (vh - vpad * 2.0).max(6.0);

    if st.infantry_med_inspect_waiting {
        let lbl = "ОЖИДАНИЕ ДАННЫХ";
        let sc = fit_text_scale(lbl, 0.95 * s, vi_w, vi_h);
        b.text_shadow_centered(
            vi_x + vi_w * 0.5,
            vi_y + (vi_h - 7.0 * sc) * 0.5,
            sc,
            lbl,
            [0.70, 0.78, 0.70, 0.88 * alpha],
        );
    } else if let Some(target) = &st.infantry_med_inspect {
        let row_gap = (3.0 * s).min(vi_h * 0.12);
        let cell_h = ((vi_h - row_gap) * 0.5).max(4.0);
        let draw_vital = |b: &mut HudBatch, cx0: f32, cy0: f32, cw: f32, ch: f32, lbl: &str, frac: f32, col: [f32; 4]| {
            let bh = (3.5 * s).clamp(2.0, ch * 0.34);
            let th = (ch - bh - 1.5 * s).max(4.0);
            let val_txt = format!("{:.0}%", (frac.clamp(0.0, 1.0) * 100.0).round());
            let sc = fit_text_scale(lbl, 0.90 * s, cw * 0.58, th);
            b.text_shadow(cx0, cy0, sc, lbl, [CREAM_MUTED[0], CREAM_MUTED[1], CREAM_MUTED[2], alpha]);
            let vsc = fit_text_scale(&val_txt, 0.90 * s, cw * 0.40, th);
            text_shadow_right_clamped(b, cx0 + cw, cy0, vsc, &val_txt, col, cx0 + cw * 0.55);
            b.ui_progress_bar(
                cx0,
                (cy0 + ch - bh).max(cy0),
                cw,
                bh,
                frac,
                [0.03, 0.04, 0.03, 0.90 * alpha],
                col,
                [0.30, 0.36, 0.28, 0.45 * alpha],
            );
        };
        let col_gap = (6.0 * s).min(vi_w * 0.08);
        let col_w = ((vi_w - col_gap) * 0.5).max(8.0);
        draw_vital(b, vi_x, vi_y, col_w, cell_h, "БОЛЬ", target.pain_01, [0.96, 0.36, 0.26, alpha]);
        draw_vital(
            b,
            vi_x + col_w + col_gap,
            vi_y,
            col_w,
            cell_h,
            "ТОКС.",
            target.toxicity_01,
            [0.82, 0.86, 0.26, alpha],
        );
        let state_lbl = match target.life_state {
            LifeStateKind::Downed => format!("НОКАУТ · {:.0}С", target.bleedout_s.max(0.0)),
            LifeStateKind::Dead => "ПОГИБ".to_owned(),
            LifeStateKind::Alive => "СОСТОЯНИЕ: В СТРОЮ".to_owned(),
        };
        let st_col = if target.life_state == LifeStateKind::Alive {
            [0.58, 0.92, 0.64, alpha]
        } else {
            [1.0, 0.36, 0.28, alpha]
        };
        let st_sc = fit_text_scale(&state_lbl, 0.96 * s, vi_w, cell_h);
        b.text_shadow_centered(
            vi_x + vi_w * 0.5,
            vi_y + cell_h + row_gap + (cell_h - 7.0 * st_sc) * 0.5,
            st_sc,
            &state_lbl,
            st_col,
        );
    } else if let Some(det) = &st.infantry_medical_detailed {
        let mut pills: [Option<(&str, [f32; 4])>; 4] = [None; 4];
        let mut pill_n = 0usize;
        if det.painkiller_s > 0.1 {
            pills[pill_n] = Some(("ОБЕЗБОЛ", [0.36, 0.88, 0.78, alpha]));
            pill_n += 1;
        }
        if det.adrenaline_s > 0.1 {
            pills[pill_n] = Some(("АДРЕНАЛИН", [0.98, 0.80, 0.30, alpha]));
            pill_n += 1;
        }
        if det.limp_mode != 0 {
            pills[pill_n] = Some(("ХРОМОТА", [0.98, 0.56, 0.22, alpha]));
            pill_n += 1;
        }
        if det.nausea_01 >= 0.15 {
            pills[pill_n] = Some(("ТОШНОТА", [0.88, 0.74, 0.28, alpha]));
            pill_n += 1;
        }

        let show_pills = pill_n > 0 && vi_h >= 24.0;
        let pill_h = if show_pills {
            (13.0 * s).clamp(7.0, vi_h * 0.28)
        } else {
            0.0
        };
        let pill_gap = if show_pills { (3.0 * s).min(vi_h * 0.08) } else { 0.0 };
        let grid_h = (vi_h - pill_h - pill_gap).max(8.0);
        let row_gap = (3.0 * s).min(grid_h * 0.14);
        let cell_h = ((grid_h - row_gap) * 0.5).max(4.0);
        let col_gap = (6.0 * s).min(vi_w * 0.08);
        let col_w = ((vi_w - col_gap) * 0.5).max(8.0);

        let items = [
            (
                "ВОДА",
                (det.hydration / 100.0).clamp(0.0, 1.0),
                [0.34, 0.78, 0.96, alpha],
            ),
            (
                "ЭНЕРГ.",
                (det.energy / 100.0).clamp(0.0, 1.0),
                [0.95, 0.78, 0.30, alpha],
            ),
            (
                "БОЛЬ",
                det.effective_pain_01.clamp(0.0, 1.0),
                [0.96, 0.34, 0.26, alpha],
            ),
            (
                "ТОКС.",
                det.toxicity_01.clamp(0.0, 1.0),
                if det.toxicity_01 >= 0.78 {
                    [1.0, 0.28, 0.24, alpha]
                } else {
                    [0.76, 0.88, 0.26, alpha]
                },
            ),
        ];
        for (idx, (lbl, frac, col)) in items.into_iter().enumerate() {
            let cx0 = vi_x + (idx % 2) as f32 * (col_w + col_gap);
            let cy0 = vi_y + (idx / 2) as f32 * (cell_h + row_gap);
            let bh = (3.5 * s).clamp(2.0, (cell_h * 0.32).max(2.0));
            let th = (cell_h - bh - 1.5 * s).max(4.0);
            let val_txt = format!("{:.0}%", (frac * 100.0).round());
            let lsc = fit_text_scale(lbl, 0.88 * s, col_w * 0.58, th);
            b.text_shadow(
                cx0,
                cy0,
                lsc,
                lbl,
                [CREAM_MUTED[0], CREAM_MUTED[1], CREAM_MUTED[2], alpha],
            );
            let vsc = fit_text_scale(&val_txt, 0.88 * s, col_w * 0.40, th);
            text_shadow_right_clamped(b, cx0 + col_w, cy0, vsc, &val_txt, col, cx0 + col_w * 0.54);
            b.ui_progress_bar(
                cx0,
                (cy0 + cell_h - bh).max(cy0),
                col_w,
                bh,
                frac,
                [0.03, 0.04, 0.03, 0.90 * alpha],
                col,
                [0.30, 0.36, 0.28, 0.45 * alpha],
            );
        }

        if show_pills {
            let py_row = vi_y + grid_h + pill_gap;
            let p_gap = (3.0 * s).min(vi_w * 0.03);
            let each_w = ((vi_w - p_gap * (pill_n.saturating_sub(1) as f32)) / pill_n as f32).max(8.0);
            let pr = (pill_h * 0.35).min(4.0);
            for (idx, (plbl, pcol)) in pills.into_iter().take(pill_n).flatten().enumerate() {
                let px_p = vi_x + idx as f32 * (each_w + p_gap);
                b.sdf_rect_grad(
                    px_p,
                    py_row,
                    each_w,
                    pill_h,
                    pr,
                    [pcol[0] * 0.22, pcol[1] * 0.22, pcol[2] * 0.22, 0.86 * alpha],
                    [pcol[0] * 0.14, pcol[1] * 0.14, pcol[2] * 0.14, 0.90 * alpha],
                );
                b.sdf_border(px_p, py_row, each_w, pill_h, pr, 0.9, pcol);
                let psc = fit_text_scale(plbl, 0.82 * s, each_w - 3.0, pill_h - 1.0);
                b.text_shadow_centered(
                    px_p + each_w * 0.5,
                    py_row + (pill_h - 7.0 * psc) * 0.5,
                    psc,
                    plbl,
                    pcol,
                );
            }
        }
    } else {
        let lbl = match st.infantry_medical.as_ref().map(|m| m.life_state) {
            Some(LifeStateKind::Downed) => "СОСТОЯНИЕ: НОКАУТ",
            Some(LifeStateKind::Dead) => "СОСТОЯНИЕ: ПОГИБ",
            _ => "ВИТАЛЫ: НОРМА",
        };
        let sc = fit_text_scale(lbl, 0.96 * s, vi_w, vi_h);
        b.text_shadow_centered(
            vi_x + vi_w * 0.5,
            vi_y + (vi_h - 7.0 * sc) * 0.5,
            sc,
            lbl,
            [0.68, 0.88, 0.72, 0.92 * alpha],
        );
    }

    // 5. Bottom held medical item strip (item_icon + Russian name + charges + hints / live progress).
    let [hx, hy_base, hw, hh] = layout.held_strip;
    let hy = hy_base + dy;
    let hr = (4.5 * s).min(hh * 0.25);
    b.sdf_rect_grad(
        hx,
        hy,
        hw,
        hh,
        hr,
        [0.080, 0.100, 0.070, 0.86 * alpha],
        [0.056, 0.072, 0.050, 0.90 * alpha],
    );
    b.sdf_border(hx, hy, hw, hh, hr, 1.1, [0.46, 0.56, 0.40, 0.74 * alpha]);

    let hpad = (6.0 * s).min(hw * 0.05).min(hh * 0.18);
    let ico_sz = (hh - hpad * 2.0).clamp(8.0, 30.0 * s);
    let ix = hx + hpad;
    let iy = hy + (hh - ico_sz) * 0.5;
    b.sdf_rect_grad(
        ix,
        iy,
        ico_sz,
        ico_sz,
        (3.0 * s).min(ico_sz * 0.25),
        [0.045, 0.058, 0.044, 0.88 * alpha],
        [0.032, 0.042, 0.032, 0.92 * alpha],
    );
    b.sdf_border(
        ix,
        iy,
        ico_sz,
        ico_sz,
        (3.0 * s).min(ico_sz * 0.25),
        0.9,
        [0.44, 0.54, 0.38, 0.60 * alpha],
    );
    if let Some(ref med_id) = st.infantry_held_med_id {
        let inset = (2.0 * s).min(ico_sz * 0.15);
        b.item_icon(med_id, ix + inset, iy + inset, (ico_sz - inset * 2.0).max(4.0), alpha);
    } else {
        draw_toast_icon(
            b,
            ToastIcon::Medical,
            ix + ico_sz * 0.5,
            iy + ico_sz * 0.5,
            ico_sz * 0.34,
            [0.52, 0.62, 0.50, 0.65 * alpha],
        );
    }

    let tx = ix + ico_sz + (8.0 * s).min(hw * 0.05);
    let tr = hx + hw - hpad;
    let tw_avail = (tr - tx).max(10.0);
    let inner_h = (hh - hpad * 1.4).max(8.0);
    let top_row_h = (inner_h * 0.54).max(5.0);
    let bot_row_h = (inner_h - top_row_h).max(4.0);
    let top_row_y = hy + hpad * 0.7;
    let bot_row_y = top_row_y + top_row_h;

    let med_name = st
        .infantry_held_med_name
        .as_deref()
        .unwrap_or("НЕТ МЕДИКАМЕНТА В РУКЕ");
    let charges_str = st
        .infantry_held_med_charges
        .filter(|&c| c > 0)
        .map(|c| format!("×{c}"));
    let ch_reserve = if charges_str.is_some() {
        (36.0 * s).min(tw_avail * 0.25)
    } else {
        0.0
    };
    let name_sc = fit_text_scale(med_name, 1.22 * s, (tw_avail - ch_reserve).max(8.0), top_row_h);
    let name_col = if st.infantry_held_med_id.is_some() {
        [CREAM_TEXT[0], CREAM_TEXT[1], CREAM_TEXT[2], alpha]
    } else {
        [CREAM_MUTED[0], CREAM_MUTED[1], CREAM_MUTED[2], 0.85 * alpha]
    };
    b.text_shadow(
        tx,
        top_row_y + (top_row_h - 7.0 * name_sc) * 0.5,
        name_sc,
        med_name,
        name_col,
    );
    if let Some(ref ch_txt) = charges_str {
        let ch_sc = fit_text_scale(ch_txt, 1.15 * s, ch_reserve.max(8.0), top_row_h);
        text_shadow_right_clamped(
            b,
            tr,
            top_row_y + (top_row_h - 7.0 * ch_sc) * 0.5,
            ch_sc,
            ch_txt,
            amber,
            tx + (tw_avail - ch_reserve).max(0.0),
        );
    }

    if let Some((_, progress, _)) = st.infantry_med_motion {
        let bh = (4.0 * s).clamp(2.0, bot_row_h * 0.45);
        b.ui_progress_bar(
            tx,
            (bot_row_y + bot_row_h - bh).max(bot_row_y),
            tw_avail,
            bh,
            progress,
            [0.03, 0.04, 0.03, 0.90 * alpha],
            [0.68, 0.92, 0.52, alpha],
            [0.44, 0.56, 0.38, 0.55 * alpha],
        );
        let prog_lbl = "ЛЕЧЕНИЕ · ОТПУСТИТЕ ПКМ ДЛЯ ОТМЕНЫ";
        let psc = fit_text_scale(prog_lbl, 0.92 * s, tw_avail, (bot_row_h - bh).max(4.0));
        b.text_shadow(tx, bot_row_y, psc, prog_lbl, [0.88, 0.96, 0.72, alpha]);
    } else {
        let hint = if st.infantry_med_inspect_waiting {
            "ОЖИДАНИЕ ДАННЫХ ОСМОТРА"
        } else {
            "[КОЛЕСО/КЛИК] СМЕНИТЬ · [ЛКМ] ЛЕЧИТЬ"
        };
        let hsc = fit_text_scale(hint, 0.96 * s, tw_avail, bot_row_h);
        b.text_shadow(
            tx,
            bot_row_y + (bot_row_h - 7.0 * hsc) * 0.5,
            hsc,
            hint,
            [0.74, 0.82, 0.72, 0.92 * alpha],
        );
    }
}

fn draw_icon_speedo(b: &mut HudBatch, cx: f32, cy: f32, col: [f32; 4]) {
    b.arc(cx, cy + 2.0, 8.0, 195.0, 345.0, 10, 1.5, col);
    b.line(cx, cy + 2.0, cx + 5.0, cy - 3.5, 1.5, col);
    b.rect(cx - 1.5, cy + 0.5, 3.0, 3.0, col);
}

fn draw_icon_gear(b: &mut HudBatch, cx: f32, cy: f32, col: [f32; 4]) {
    b.line(cx - 5.0, cy - 5.0, cx - 5.0, cy + 5.0, 1.4, col);
    b.line(cx, cy - 5.0, cx, cy + 5.0, 1.4, col);
    b.line(cx + 5.0, cy - 5.0, cx + 5.0, cy + 2.0, 1.4, col);
    b.line(cx - 5.0, cy, cx + 5.0, cy, 1.4, col);
    b.rect(cx - 1.5, cy - 6.5, 3.0, 3.0, col);
}

fn draw_icon_crew(b: &mut HudBatch, cx: f32, cy: f32, col: [f32; 4]) {
    // Twin crew silhouettes matching 01-tank-approved.png.
    for dx in [-4.0_f32, 3.5_f32] {
        b.rect(cx + dx - 2.0, cy - 5.5, 4.0, 4.0, col);
        b.rect(cx + dx - 3.5, cy - 0.5, 7.0, 6.0, col);
    }
}

fn draw_icon_shell(b: &mut HudBatch, x: f32, cy: f32, kind: ShellKind, col: [f32; 4]) {
    match kind {
        ShellKind::Apfsds => {
            // Saboted fin-stabilized dart silhouette.
            b.rect(x, cy - 2.5, 14.0, 5.0, col);
            b.rect(x + 14.0, cy - 3.5, 7.0, 7.0, col);
            b.rect(x + 21.0, cy - 1.5, 11.0, 3.0, col);
            b.push_tri(
                [x + 32.0, cy - 1.8],
                [x + 38.0, cy],
                [x + 32.0, cy + 1.8],
                col,
            );
        }
        ShellKind::Heat => {
            // Finned shaped-charge probe round.
            b.rect(x, cy - 3.0, 12.0, 6.0, col);
            b.rect(x + 12.0, cy - 4.0, 14.0, 8.0, col);
            b.push_tri(
                [x + 26.0, cy - 4.0],
                [x + 33.0, cy - 1.2],
                [x + 26.0, cy + 4.0],
                col,
            );
            b.rect(x + 31.0, cy - 1.0, 6.0, 2.0, col);
        }
        _ => {
            // High-explosive ogive shell.
            b.rect(x, cy - 4.0, 24.0, 8.0, col);
            b.push_tri(
                [x + 24.0, cy - 4.0],
                [x + 36.0, cy],
                [x + 24.0, cy + 4.0],
                col,
            );
        }
    }
}

fn draw_icon_smoke(b: &mut HudBatch, cx: f32, cy: f32, col: [f32; 4]) {
    b.rect(cx - 7.0, cy - 3.0, 14.0, 7.0, col);
    b.rect(cx - 4.0, cy - 6.5, 9.0, 5.0, col);
    b.rect(cx - 9.0, cy - 1.0, 5.0, 5.0, col);
    b.rect(cx + 4.0, cy - 1.0, 5.0, 5.0, col);
    for dx in [-4.5_f32, 0.0, 4.5] {
        b.rect(cx + dx - 1.0, cy + 6.0, 2.2, 2.2, col);
    }
}

fn draw_icon_fpe(b: &mut HudBatch, cx: f32, cy: f32, col: [f32; 4]) {
    b.rect(cx - 4.5, cy - 3.0, 9.0, 12.0, col);
    b.rect(cx - 3.0, cy - 6.0, 6.0, 3.0, col);
    b.rect(cx - 1.5, cy - 8.5, 3.0, 2.5, col);
    b.line(cx + 1.5, cy - 7.5, cx + 6.5, cy - 9.0, 1.5, col);
    b.line(cx - 4.5, cy - 5.0, cx - 8.0, cy + 1.0, 1.5, col);
}

// All authored items occupy a 32x32 tile in the HUD atlas.
const ICON_COLS: u32 = 16;
const ICON_SIZE: u32 = 32;
const ITEM_STRIP: u32 = (crate::item_pack::ICONS.len() as u32).div_ceil(ICON_COLS) * ICON_SIZE;
const HUD_ATLAS_HEIGHT: u32 = ITEM_STRIP + crate::tactical::radio_ui::hardware::HEIGHT;

fn hotbar_atlas() -> image::RgbaImage {
    let mut atlas = image::RgbaImage::new(ICON_COLS * ICON_SIZE, HUD_ATLAS_HEIGHT);
    for (i, (id, bytes)) in crate::item_pack::ICONS.iter().enumerate() {
        let Ok(src) = image::load_from_memory(bytes) else {
            tracing::warn!(id, "Invalid hotbar sprite");
            continue;
        };
        let resized = src.resize_exact(ICON_SIZE, ICON_SIZE, image::imageops::FilterType::Nearest);
        let index = i as u32;
        image::imageops::replace(
            &mut atlas,
            &resized,
            i64::from(index % ICON_COLS * ICON_SIZE),
            i64::from(index / ICON_COLS * ICON_SIZE),
        );
    }
    let dials = crate::tactical::radio_ui::hardware::dial_strip();
    image::imageops::replace(&mut atlas, &dials, 0, i64::from(ITEM_STRIP));
    atlas
}

impl HudBatch {
    pub(crate) fn hardware_sprite(
        &mut self,
        [x, y]: [f32; 2],
        [w, h]: [f32; 2],
        [u, v]: [u32; 2],
        [sw, sh]: [u32; 2],
        alpha: f32,
    ) {
        let uv = |a: u32, b: u32| {
            [
                a as f32 / (ICON_COLS * ICON_SIZE) as f32,
                (b + ITEM_STRIP) as f32 / HUD_ATLAS_HEIGHT as f32,
            ]
        };
        self.push_quad(
            x,
            y,
            x + w,
            y + h,
            uv(u, v),
            uv(u + sw, v + sh),
            [1., 1., 1., alpha],
            10.,
        );
    }
}

fn draw_hotbar_item_icon(
    b: &mut HudBatch,
    cx: f32,
    cy: f32,
    radius: f32,
    item_id: &str,
    col: [f32; 4],
) {
    let icons = crate::item_pack::ICONS;
    let key = item_id.strip_prefix("sector0:").unwrap_or(item_id);
    if let Ok(index) = icons.binary_search_by(|(id, _)| id.cmp(&key)) {
        let rows = HUD_ATLAS_HEIGHT as f32 / ICON_SIZE as f32;
        let x = (index as u32 % ICON_COLS) as f32;
        let y = (index as u32 / ICON_COLS) as f32;
        let cols = ICON_COLS as f32;
        b.push_quad(
            cx - radius,
            cy - radius,
            cx + radius,
            cy + radius,
            [x / cols, y / rows],
            [(x + 1.) / cols, (y + 1.) / rows],
            col,
            9.,
        );
    } else {
        // The fallback silhouettes use the same local 32-pixel grid as the atlas.
        let s = radius / 16.;
        let mut tile = |x: f32, y: f32, w: f32, h: f32, tint| {
            b.rect(cx + x * s, cy + y * s, w * s, h * s, tint)
        };
        match item_id {
            "ew_jammer_dome" => {
                for offset in [-9., 0., 9.] {
                    tile(offset - 3., -7., 6., 13., col);
                    tile(offset - 1., -10., 2., 4., col);
                }
                tile(-14., 6., 28., 4., col);
            }
            "tactical_radio" => {
                tile(-6., -3., 12., 14., col);
                tile(3., -14., 2., 11., col);
                tile(-4., -1., 8., 4., OLIVE_BG_DARK);
            }
            _ => {
                tile(-8., -8., 16., 16., OLIVE_BG_DARK);
                tile(-7., -7., 14., 14., col);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
fn build_vehicle_hud_vertices(
    st: &ExtractedHudState,
    w: f32,
    h: f32,
    clip_from_rel: Option<Mat4>,
    cam_sec: [i32; 3],
    own_pip_active: bool,
    hit_pip_active: bool,
    med_pip_active: bool,
) -> (Vec<HudVertex>, [f32; 4]) {
    build_vehicle_hud_vertices_with_scope(
        st,
        w,
        h,
        clip_from_rel,
        cam_sec,
        own_pip_active,
        hit_pip_active,
        med_pip_active,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_vehicle_hud_vertices_with_scope(
    st: &ExtractedHudState,
    w: f32,
    h: f32,
    clip_from_rel: Option<Mat4>,
    cam_sec: [i32; 3],
    own_pip_active: bool,
    hit_pip_active: bool,
    med_pip_active: bool,
    live_scope: Option<super::viewmodel_pass::LiveScopeProjection>,
    mut callout_anim: Option<&mut WorldCalloutAnimator>,
) -> (Vec<HudVertex>, [f32; 4]) {
    let mut b = HudBatch::new();
    let cx = w * 0.5;
    let cy = h * 0.5;
    let mut aperture_u = [cx, cy, compute_optics_circle_radius(w, h), 0.0];

    if let Some(ref m) = st.menu_overlay {
        if let Some(anim) = callout_anim.as_deref_mut() {
            anim.update(None, st.frame_dt);
        }
        title::draw(&mut b, w, h, m);
        return (b.verts, aperture_u);
    }
    if let Some(view) = st.tactical.bench {
        if let Some(anim) = callout_anim.as_deref_mut() {
            anim.update(None, st.frame_dt);
        }
        view.draw(&mut b, w, h);
        return (b.verts, aperture_u);
    }
    if let Some(display) = &st.tactical.radio_display {
        if let Some(anim) = callout_anim.as_deref_mut() {
            anim.update(None, st.frame_dt);
        }
        display.draw(&mut b, w, h);
        return (b.verts, aperture_u);
    }
    // Slice 4 fullscreen tactical modes (live UAV feed, UAV Mission Tablet, or Artillery Map) take precedence.
    if st.tactical.uav_live.is_some()
        || st.tactical.uav_impact_static
        || st.tactical.arty_open
        || st.tactical.uav_tablet_open
    {
        if let Some(anim) = callout_anim.as_deref_mut() {
            anim.update(None, st.frame_dt);
        }
        draw_tactical_hud_2d(&mut b, &st.tactical, w, h, clip_from_rel, cam_sec);
        return (b.verts, aperture_u);
    }

    if st.seated_vehicle.is_none() {
        draw_infantry_hud_2d(
            &mut b,
            st,
            w,
            h,
            clip_from_rel,
            cam_sec,
            med_pip_active,
            live_scope,
            callout_anim,
        );
        if let Some((ref xray, ttl)) = st.latest_xray_hit {
            let ui_scale = (h / 720.0).clamp(1.0, 3.0);
            let start_v = b.verts.len();
            draw_xray_hitcam_card(&mut b, xray, ttl, w / ui_scale, hit_pip_active);
            scale_verts_from(&mut b.verts, start_v, ui_scale);
        }
        if st.tactical.has_any_overlay() {
            draw_tactical_hud_2d(&mut b, &st.tactical, w, h, clip_from_rel, cam_sec);
        }
        if st.modal_hotbar.is_some() {
            hotbar::draw_modal_hotbar_dock(&mut b, st, w, h);
        }
        return (b.verts, aperture_u);
    }

    let Some(rec) = &st.seated_vehicle else {
        return (b.verts, aperture_u);
    };
    // Scale the entire vehicle HUD cleanly to monitor resolution (1.0x at 720p, 1.5x at 1080p, 2.0x at 1440p, 3.0x at 4K).
    let ui_scale = (h / 720.0).clamp(1.0, 3.0);
    let phys_w = w;
    let phys_h = h;
    let w = phys_w / ui_scale;
    let h = phys_h / ui_scale;
    let cx = w * 0.5;
    let cy = h * 0.5;
    aperture_u = [cx, cy, compute_optics_circle_radius(w, h), 0.0];

    let pen_col: Option<[f32; 4]> = st.pen_preview.map(|p| match p.tier {
        2 => [0.22, 1.0, 0.34, 0.98],
        1 => [1.0, 0.84, 0.18, 0.98],
        _ => [1.0, 0.22, 0.22, 0.98],
    });
    let spec = st.seated_spec.as_ref();
    let optic =
        spec.and_then(|s| find_optic_for_seat(s, &st.seated_seat_id, st.hunter_killer_active));
    let shell = spec.and_then(|s| active_shell_for_slot(s, rec.loaded_ammo_slot));
    let muzzle_vel = shell.map(|s| s.muzzle_velocity_mps).unwrap_or(1650.0);
    let drag_coeff = shell.map(|s| s.drag_coeff).unwrap_or(0.00012);
    let is_ru_platform = st.tactical.arty_theme_ru
        || ArtilleryTheme::for_spec(&rec.spec_id) == ArtilleryTheme::RuAsuno
        || spec.is_some_and(|s| s.nation == NationId::Ru);
    let (loaded_tubes, total_tubes) = resolve_mlrs_tube_counts(rec, spec);
    let pod_reload_prog = rec.smooth_pod_reload_progress().clamp(0.0, 1.0);
    let pod_reloading = (pod_reload_prog > 0.001 && pod_reload_prog < 0.999)
        || (rec.ext_flags & EXT_FLAG_POD_RELOADING) != 0;
    let active_1p_mlrs = st.first_person_optics
        && optic.is_some_and(|o| o.reticle_style == ReticleStyle::MlrsQuadrant);

    // 1. 1P Optics Aperture + Ballistic Reticle OR 3P Dual Reticle.
    if st.first_person_optics {
        let scan = match st.sensor_mode {
            OpticsMode::None => 0.0,
            OpticsMode::Nvg | OpticsMode::FlirWhiteHot | OpticsMode::FlirBlackHot => 0.075,
        };
        aperture_u[3] = scan;
        // Draw transient optic smoke veil STRICTLY BEFORE the opaque black aperture mask so the
        // area outside the sight circle stays 100% jet-black even right after firing!
        if st.optic_smoke_veil_s > 0.01 {
            let a = (st.optic_smoke_veil_s / 0.75).clamp(0.0, 1.0) * 0.34;
            let veil_col = match st.sensor_mode {
                OpticsMode::FlirWhiteHot => [0.58, 0.60, 0.62, a * 0.85],
                OpticsMode::FlirBlackHot => [0.14, 0.15, 0.16, a * 0.85],
                OpticsMode::Nvg => [0.06, 0.34, 0.12, a * 0.90],
                OpticsMode::None => [0.22, 0.21, 0.19, a],
            };
            b.rect(0.0, 0.0, w, h, veil_col);
        }
        // Fullscreen 100% opaque jet-black circular aperture mask (mode = 2.0, #020305).
        b.push_quad(
            0.0,
            0.0,
            w,
            h,
            [0.0, 0.0],
            [1.0, 1.0],
            [0.008, 0.012, 0.020, 1.0],
            2.0,
        );

        let style = optic
            .map(|o| o.reticle_style)
            .unwrap_or(ReticleStyle::NatoAbrams);
        let dyn_s = st.sight_dynamics;
        if style != ReticleStyle::MlrsQuadrant && dyn_s.aperture_squeeze_01.is_finite() {
            let squeeze = dyn_s.aperture_squeeze_01.clamp(0.0, 1.0);
            aperture_u[2] *= 1.0 - 0.048 * squeeze;
        }
        let ret_col = match (st.sensor_mode, style) {
            (OpticsMode::FlirWhiteHot, _) => [0.22, 0.96, 0.44, 0.96],
            (OpticsMode::FlirBlackHot, _) => [0.96, 0.34, 0.18, 0.96],
            (OpticsMode::Nvg, _) => [0.35, 1.0, 0.48, 0.95],
            (_, ReticleStyle::RuSosna | ReticleStyle::RuArtillery) => [1.0, 0.36, 0.16, 0.96],
            (_, ReticleStyle::NatoLeopard) => [0.96, 0.98, 1.0, 0.94],
            (_, ReticleStyle::RuTshsm) => [1.0, 0.80, 0.24, 0.96],
            (_, ReticleStyle::MlrsQuadrant) if is_ru_platform => [1.0, 0.62, 0.16, 0.96],
            (_, ReticleStyle::MlrsQuadrant) => [0.24, 0.94, 0.78, 0.96],
            _ => [0.24, 1.0, 0.44, 0.96],
        };
        let sh_col = [0.01, 0.015, 0.02, 0.82];
        let br_col = [ret_col[0], ret_col[1], ret_col[2], 0.58];
        let ap_r = aperture_u[2];

        // Subtle 12/3/6/9 o'clock index notches along the inner aperture rim.
        for (dx, dy) in [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)] {
            b.shadow_line(
                cx + dx * (ap_r - 12.0),
                cy + dy * (ap_r - 12.0),
                cx + dx * (ap_r - 3.0),
                cy + dy * (ap_r - 3.0),
                1.6,
                br_col,
            );
        }

        if style == ReticleStyle::MlrsQuadrant {
            draw_mlrs_quadrant_optic(
                &mut b,
                st,
                rec,
                spec,
                shell,
                cx,
                cy,
                ap_r,
                w,
                h,
                ret_col,
                is_ru_platform,
                loaded_tubes,
                total_tubes,
                pod_reloading,
                pod_reload_prog,
            );
        } else {
        // Dynamic 1P tank/SPG sight offsets: inner reticle recoil + MG tremor, outer HUD parallax.
        let ret_off = dyn_s.combined_reticle_offset_px();
        let rx = cx + if ret_off[0].is_finite() {
            ret_off[0].clamp(-28.0, 28.0)
        } else {
            0.0
        };
        let ry = cy + if ret_off[1].is_finite() {
            ret_off[1].clamp(-28.0, 28.0)
        } else {
            0.0
        };
        let px_off = if dyn_s.hud_parallax_px[0].is_finite() {
            dyn_s.hud_parallax_px[0].clamp(-32.0, 32.0)
        } else {
            0.0
        };
        let py_off = if dyn_s.hud_parallax_px[1].is_finite() {
            dyn_s.hud_parallax_px[1].clamp(-32.0, 32.0)
        } else {
            0.0
        };
        let ox = cx + px_off;
        let oy = cy + py_off;

        // Crisp optical framing brackets inside aperture (outer parallax layer).
        let br_x = ap_r * 0.62;
        let br_y = ap_r * 0.44;
        let br_l = 20.0;
        for (sx, sy) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            let bx = ox + sx * br_x;
            let by = oy + sy * br_y;
            b.shadow_line(bx, by, bx - sx * br_l, by, 1.5, br_col);
            b.shadow_line(bx, by, bx, by - sy * br_l, 1.5, br_col);
        }

        // Suspension-rocked peripheral horizon ticks (tilt with hull roll, shift vertically with pitch).
        let roll_rad = if dyn_s.horizon_roll_rad.is_finite() {
            dyn_s.horizon_roll_rad.clamp(-0.65, 0.65)
        } else {
            0.0
        };
        let pitch_px = if dyn_s.horizon_pitch_rad.is_finite() {
            (dyn_s.horizon_pitch_rad.clamp(-0.45, 0.45) * ap_r * 0.42)
                .clamp(-ap_r * 0.24, ap_r * 0.24)
        } else {
            0.0
        };
        let (sin_r, cos_r) = roll_rad.sin_cos();
        let (ux, uy) = (cos_r, sin_r);
        let (vx, vy) = (-sin_r, cos_r);
        let hcx = rx;
        let hcy = ry + pitch_px;
        let hor_col = [ret_col[0], ret_col[1], ret_col[2], 0.72];
        let hor_dim = [ret_col[0], ret_col[1], ret_col[2], 0.44];
        let r_in = ap_r * 0.56;
        let r_out = ap_r * 0.72;
        let r_tick_in = ap_r * 0.61;
        let r_tick_out = ap_r * 0.69;
        for side in [-1.0_f32, 1.0] {
            let p0x = hcx + side * ux * r_in;
            let p0y = hcy + side * uy * r_in;
            let p1x = hcx + side * ux * r_out;
            let p1y = hcy + side * uy * r_out;
            b.shadow_line(p0x, p0y, p1x, p1y, 1.7, hor_col);
            b.shadow_line(p0x, p0y, p0x + vx * 6.0, p0y + vy * 6.0, 1.5, hor_col);
            for d_pitch in [-15.0_f32, 15.0] {
                let q0x = hcx + side * ux * r_tick_in + vx * d_pitch;
                let q0y = hcy + side * uy * r_tick_in + vy * d_pitch;
                let q1x = hcx + side * ux * r_tick_out + vx * d_pitch;
                let q1y = hcy + side * uy * r_tick_out + vy * d_pitch;
                b.shadow_line(q0x, q0y, q1x, q1y, 1.25, hor_dim);
            }
        }

        let center_col = pen_col.unwrap_or(ret_col);
        match style {
            ReticleStyle::NatoAbrams => {
                // M1A2 GPS: thick outer beams, thin inner stadia, crisp open box center + mil ticks.
                b.shadow_line(rx - ap_r * 0.78, ry, rx - ap_r * 0.34, ry, 3.0, ret_col);
                b.shadow_line(rx + ap_r * 0.34, ry, rx + ap_r * 0.78, ry, 3.0, ret_col);
                b.shadow_line(rx - ap_r * 0.34, ry, rx - 14.0, ry, 1.5, ret_col);
                b.shadow_line(rx + 14.0, ry, rx + ap_r * 0.34, ry, 1.5, ret_col);
                b.shadow_line(rx, ry - ap_r * 0.44, rx, ry - 14.0, 1.6, ret_col);
                // Open center precision cross & flanking GPS brackets.
                b.shadow_line(rx - 11.0, ry, rx - 4.0, ry, 1.9, center_col);
                b.shadow_line(rx + 4.0, ry, rx + 11.0, ry, 1.9, center_col);
                b.shadow_line(rx, ry - 11.0, rx, ry - 4.0, 1.9, center_col);
                b.shadow_line(rx, ry + 4.0, rx, ry + 11.0, 1.9, center_col);
                for m in 1..=5 {
                    let off = m as f32 * 30.0;
                    let th = if m % 2 == 0 { 8.5 } else { 4.5 };
                    b.shadow_line(rx - off, ry - th, rx - off, ry + th, 1.4, ret_col);
                    b.shadow_line(rx + off, ry - th, rx + off, ry + th, 1.4, ret_col);
                }
            }
            ReticleStyle::NatoLeopard => {
                // EMES-15: iconic thick double horizontal bars + crisp central triangle chevron.
                for dy in [-3.5_f32, 3.5] {
                    b.shadow_line(rx - ap_r * 0.76, ry + dy, rx - ap_r * 0.26, ry + dy, 2.2, ret_col);
                    b.shadow_line(rx + ap_r * 0.26, ry + dy, rx + ap_r * 0.76, ry + dy, 2.2, ret_col);
                }
                b.shadow_line(rx - ap_r * 0.26, ry, rx - 15.0, ry, 1.4, ret_col);
                b.shadow_line(rx + 15.0, ry, rx + ap_r * 0.26, ry, 1.4, ret_col);
                b.shadow_line(rx, ry - ap_r * 0.40, rx, ry - 12.0, 1.5, ret_col);
                // Central EMES-15 aiming chevron.
                b.shadow_line(rx - 9.0, ry + 8.0, rx, ry, 2.1, center_col);
                b.shadow_line(rx + 9.0, ry + 8.0, rx, ry, 2.1, center_col);
                for m in 1..=4 {
                    let off = m as f32 * 34.0;
                    b.shadow_line(rx - off, ry - 5.5, rx - off, ry + 5.5, 1.4, ret_col);
                    b.shadow_line(rx + off, ry - 5.5, rx + off, ry + 5.5, 1.4, ret_col);
                }
            }
            ReticleStyle::RuSosna => {
                // Sosna-U (T-90M / T-72B3): wide horizontal lead chevrons + 2.7 m tank stadiametric curve.
                b.shadow_line(rx - ap_r * 0.72, ry, rx - 18.0, ry, 1.6, ret_col);
                b.shadow_line(rx + 18.0, ry, rx + ap_r * 0.72, ry, 1.6, ret_col);
                b.shadow_line(rx, ry - ap_r * 0.36, rx, ry - 12.0, 1.6, ret_col);
                // Main & flanking lead chevrons (`^`).
                b.shadow_line(rx - 9.0, ry + 7.5, rx, ry, 2.2, center_col);
                b.shadow_line(rx + 9.0, ry + 7.5, rx, ry, 2.2, center_col);
                for m in 1..=4 {
                    let off = m as f32 * 38.0;
                    for sx in [-1.0_f32, 1.0] {
                        let px = rx + sx * off;
                        b.shadow_line(px - 4.5, ry + 5.0, px, ry, 1.4, ret_col);
                        b.shadow_line(px + 4.5, ry + 5.0, px, ry, 1.4, ret_col);
                    }
                }
                // Smooth 12-segment 2.7 m stadiametric rangefinder curve in bottom-left quadrant.
                let sx0 = rx - ap_r * 0.56;
                let sy0 = ry + ap_r * 0.36;
                let sw = 88.0;
                b.shadow_line(sx0, sy0, sx0 + sw, sy0, 1.5, br_col);
                let mut prev = (sx0, sy0 - 34.0);
                for k in 1..=12 {
                    let t = k as f32 / 12.0;
                    let nx = sx0 + t * sw;
                    let ny = sy0 - (34.0 / (1.0 + t * 2.8));
                    b.shadow_line(prev.0, prev.1, nx, ny, 1.5, br_col);
                    prev = (nx, ny);
                }
                b.text(sx0, sy0 + 4.0, 1.2, "2.7M", br_col);
                b.text(sx0 + sw - 16.0, sy0 + 4.0, 1.2, "20", br_col);
            }
            ReticleStyle::RuTshsm => {
                // Classic Soviet/Russian TShSM heavy double-post T-reticle + stadiametric curve.
                b.shadow_line(rx - ap_r * 0.78, ry, rx - 22.0, ry, 3.2, ret_col);
                b.shadow_line(rx + 22.0, ry, rx + ap_r * 0.78, ry, 3.2, ret_col);
                b.shadow_line(rx, ry - ap_r * 0.42, rx, ry - 14.0, 2.2, ret_col);
                b.shadow_line(rx - 8.5, ry + 7.5, rx, ry, 2.2, center_col);
                b.shadow_line(rx + 8.5, ry + 7.5, rx, ry, 2.2, center_col);
                for m in 1..=4 {
                    let off = m as f32 * 36.0;
                    let th = if m % 2 == 0 { 9.0 } else { 5.0 };
                    b.shadow_line(rx - off, ry - th, rx - off, ry + th, 1.6, ret_col);
                    b.shadow_line(rx + off, ry - th, rx + off, ry + th, 1.6, ret_col);
                }
                let sx0 = rx - ap_r * 0.54;
                let sy0 = ry + ap_r * 0.34;
                let sw = 80.0;
                b.shadow_line(sx0, sy0, sx0 + sw, sy0, 1.4, br_col);
                let mut prev = (sx0, sy0 - 30.0);
                for k in 1..=10 {
                    let t = k as f32 / 10.0;
                    let nx = sx0 + t * sw;
                    let ny = sy0 - (30.0 / (1.0 + t * 2.5));
                    b.shadow_line(prev.0, prev.1, nx, ny, 1.4, br_col);
                    prev = (nx, ny);
                }
            }
            _ => {
                // Artillery / MLRS / generic high-contrast quadrant crosshair.
                b.shadow_line(rx - ap_r * 0.68, ry, rx - 14.0, ry, 1.8, ret_col);
                b.shadow_line(rx + 14.0, ry, rx + ap_r * 0.68, ry, 1.8, ret_col);
                b.shadow_line(rx, ry - ap_r * 0.48, rx, ry - 12.0, 1.8, ret_col);
                b.shadow_line(rx - 8.0, ry + 7.0, rx, ry, 2.0, center_col);
                b.shadow_line(rx + 8.0, ry + 7.0, rx, ry, 2.0, center_col);
                for m in 1..=4 {
                    let off = m as f32 * 36.0;
                    let th = if m % 2 == 0 { 8.0 } else { 4.5 };
                    b.shadow_line(rx - off, ry - th, rx - off, ry + th, 1.5, ret_col);
                    b.shadow_line(rx + off, ry - th, rx + off, ry + th, 1.5, ret_col);
                }
            }
        }

        // Crisp shadowed penetration cross-pip + armor/penetration readout.
        if let Some(prev) = st.pen_preview {
            b.shadow_line(rx - 4.0, ry, rx + 4.0, ry, 2.0, center_col);
            b.shadow_line(rx, ry - 4.0, rx, ry + 4.0, 2.0, center_col);
            let p_txt = format!(
                "{:.0}/{:.0} MM",
                prev.effective_armor_mm, prev.shell_pen_mm
            );
            b.text(rx + 21.0, ry + 13.0, 1.35, &p_txt, sh_col);
            b.text(rx + 20.0, ry + 12.0, 1.35, &p_txt, center_col);
        }

        // Shadowed ballistic drop ladder (400..2000m).
        let ladder_bottom = (ry + ap_r * 0.80).min(h - 96.0);
        let mut last_y = ry + 14.0;
        for &range_m in &RANGE_LADDER_METERS {
            let dp = drop_pixels(range_m, muzzle_vel, drag_coeff, st.active_fov_deg, h);
            let y = ry + dp;
            if y > ry + 11.0 && y < ladder_bottom {
                let half_tick = if (range_m as i32) % 800 == 0 {
                    18.0
                } else {
                    11.0
                };
                if matches!(style, ReticleStyle::RuTshsm) {
                    b.shadow_line(rx - 6.0, y + 5.0, rx, y, 1.6, ret_col);
                    b.shadow_line(rx + 6.0, y + 5.0, rx, y, 1.6, ret_col);
                } else {
                    b.shadow_line(rx - half_tick, y, rx + half_tick, y, 1.6, ret_col);
                }
                let label = format!("{}", (range_m / 100.0) as i32);
                let lx = if matches!(style, ReticleStyle::NatoLeopard) {
                    rx - half_tick - 22.0
                } else {
                    rx + half_tick + 7.0
                };
                b.text(lx + 1.0, y - 4.0, 1.45, &label, sh_col);
                b.text(lx, y - 5.0, 1.45, &label, ret_col);
                last_y = y;
            }
        }
        b.shadow_line(rx, ry + 9.0, rx, last_y.max(ry + 44.0), 1.4, ret_col);

        // LRF distance marker with drop-shadowed FCS readout.
        if let Some(lrf_m) = rec.lrf_distance_m {
            let zeroed = rec.lrf_zero_m.is_some();
            if zeroed {
                let c = [0.25, 0.94, 1.0, 0.96];
                b.shadow_line(rx - 26.0, ry, rx - 13.0, ry, 2.2, c);
                b.shadow_line(rx + 13.0, ry, rx + 26.0, ry, 2.2, c);
                let lbl = format!("{:.0}M [СУО]", lrf_m);
                b.text(rx + 29.0, ry - 17.0, 1.65, &lbl, sh_col);
                b.text(rx + 28.0, ry - 18.0, 1.65, &lbl, c);
            } else {
                let ly = (ry + drop_pixels(lrf_m, muzzle_vel, drag_coeff, st.active_fov_deg, h))
                    .clamp(ry, ladder_bottom);
                let c = [1.0, 0.80, 0.22, 0.96];
                b.shadow_line(rx - 24.0, ly, rx + 24.0, ly, 2.0, c);
                let lbl = format!("{:.0}M", lrf_m);
                b.text(rx + 27.0, ly - 5.0, 1.65, &lbl, sh_col);
                b.text(rx + 26.0, ly - 6.0, 1.65, &lbl, c);
            }
        }

        // Reload progress arc around center.
        draw_reload_arc(&mut b, rx, ry, 15.0, rec.reload_progress);

        // Gunner mouse lead indicator ring.
        let (ldx, ldy) = project_gunner_lead_pixels(
            st.gunner_lead_yaw_deg,
            st.gunner_lead_pitch_deg,
            st.active_fov_deg,
            w,
            h,
        );
        if ldx.hypot(ldy) > 2.0 {
            let lc = [1.0, 1.0, 1.0, 0.84];
            for (a0, a1) in [(20.0, 70.0), (110.0, 160.0), (200.0, 250.0), (290.0, 340.0)] {
                b.arc(rx + ldx, ry + ldy, 8.5, a0, a1, 5, 1.7, lc);
            }
        }

        // Clean tactical top station pill with bottom accent bar & localized sensor/station tags (outer parallax).
        let station_tag = if st.hunter_killer_active {
            "КОМ. ПАНОРАМА"
        } else {
            match style {
                ReticleStyle::NatoAbrams => "GPS НАВОДЧИК",
                ReticleStyle::NatoLeopard => "EMES-15",
                ReticleStyle::RuSosna => "СОСНА-У",
                ReticleStyle::RuTshsm => "ТШСМ-32ПВ",
                ReticleStyle::NatoArtillery | ReticleStyle::RuArtillery => "ПАНОРАМА САУ",
                ReticleStyle::MlrsQuadrant => "ПРИЦЕЛ РСЗО",
            }
        };
        let sensor_tag = match st.sensor_mode {
            OpticsMode::None => "ДЕНЬ",
            OpticsMode::Nvg => "ПНВ",
            OpticsMode::FlirWhiteHot => "ТПВ-Б",
            OpticsMode::FlirBlackHot => "ТПВ-Ч",
        };
        let header = format!("{station_tag}  |  {:.1}X  |  {sensor_tag}", st.zoom_factor);
        let hw = (header.chars().count() as f32 * 9.5 + 32.0)
            .max(220.0)
            .min((w - 16.0).max(120.0));
        let hx = (ox - hw * 0.5).clamp(8.0, (w - hw - 8.0).max(8.0));
        let hy = (oy - ap_r + 42.0).clamp(42.0, 110.0);
        b.rect(hx, hy, hw, 24.0, [0.02, 0.03, 0.03, 0.82]);
        b.rect(hx, hy + 22.0, hw, 2.0, ret_col);
        b.text_centered(hx + hw * 0.5, hy + 5.5, 1.45, &header, ret_col);

        // Lower tactical aperture telemetry strip (LRF + loaded shell + fire-cycle state, outer parallax).
        let lrf_txt = match (rec.lrf_distance_m, rec.lrf_zero_m) {
            (Some(d), Some(_)) => format!("Д/М {:.0}М [СУО]", d),
            (Some(d), None) => format!("Д/М {:.0}М", d),
            _ => "Д/М ----".to_owned(),
        };
        let shell_txt = shell
            .map(|s| s.id.to_ascii_uppercase())
            .unwrap_or_else(|| "ОРУДИЕ".to_owned());
        let rdy_txt = if dyn_s.shot_flash_s > 0.001 {
            "ВЫСТРЕЛ"
        } else if rec.reload_progress >= 0.995 {
            "ГОТОВ"
        } else {
            "ЗАРЯЖ."
        };
        let footer = format!("{lrf_txt}  |  {shell_txt}  |  {rdy_txt}");
        let fw = (footer.chars().count() as f32 * 8.6 + 28.0)
            .max(220.0)
            .min((w - 16.0).max(120.0));
        let fx = (ox - fw * 0.5).clamp(8.0, (w - fw - 8.0).max(8.0));
        let fy = (oy + ap_r - 86.0).clamp(cy + 58.0, (h - 92.0).max(cy + 58.0));
        b.rect(fx, fy, fw, 22.0, [0.02, 0.03, 0.03, 0.80]);
        b.rect(fx, fy, fw, 1.5, br_col);
        b.text_centered(fx + fw * 0.5, fy + 5.0, 1.35, &footer, ret_col);

        // Live FCS fire-cycle status lamps (ВЫСТРЕЛ / ЗАРЯЖ. / ГОТОВ + blinking СТАБ, outer parallax).
        let lamp_h = 20.0_f32;
        let lamp_gap = 8.0_f32;
        let primary_w = 98.0_f32;
        let stab_w = 68.0_f32;
        let lamps_total_w = primary_w + lamp_gap + stab_w;
        let lamp_x0 = (ox - lamps_total_w * 0.5).clamp(8.0, (w - lamps_total_w - 8.0).max(8.0));
        let lamp_y = (fy - lamp_h - 6.0).clamp(cy + 30.0, (fy - lamp_h - 4.0).max(8.0));

        // 1) Primary fire-cycle lamp: red ВЫСТРЕЛ -> amber ЗАРЯЖ. -> pulsing emerald ГОТОВ.
        if dyn_s.shot_flash_s > 0.001 {
            let pulse = (dyn_s.shot_flash_s / TankSightDynamics::SHOT_FLASH_DURATION_S).clamp(0.0, 1.0);
            let bg = [0.36 + 0.14 * pulse, 0.05, 0.04, 0.90];
            let bd = [1.0, 0.24 + 0.16 * pulse, 0.18, 1.0];
            let fg = [1.0, 0.42 + 0.28 * pulse, 0.34, 1.0];
            b.sdf_rect_grad(lamp_x0, lamp_y, primary_w, lamp_h, -3.0, lift_srgb(bg, 0.04), bg);
            b.sdf_border(lamp_x0, lamp_y, primary_w, lamp_h, -3.0, 1.5, bd);
            b.text_shadow_centered(lamp_x0 + primary_w * 0.5, lamp_y + 5.0, 1.28, "ВЫСТРЕЛ", fg);
        } else if rec.reload_progress < TankSightDynamics::RELOAD_READY_THRESHOLD {
            let bg = [0.24, 0.16, 0.03, 0.88];
            let bd = [1.0, 0.72, 0.20, 0.98];
            let fg = [1.0, 0.84, 0.34, 1.0];
            b.sdf_rect_grad(lamp_x0, lamp_y, primary_w, lamp_h, -3.0, lift_srgb(bg, 0.03), bg);
            b.sdf_border(lamp_x0, lamp_y, primary_w, lamp_h, -3.0, 1.3, bd);
            let fill_w = (primary_w - 6.0) * rec.reload_progress.clamp(0.0, 1.0);
            if fill_w > 0.5 {
                b.rect(lamp_x0 + 3.0, lamp_y + lamp_h - 3.5, fill_w, 2.0, bd);
            }
            b.text_shadow_centered(lamp_x0 + primary_w * 0.5, lamp_y + 4.5, 1.25, "ЗАРЯЖ.", fg);
        } else {
            let p = (dyn_s.ready_pulse_s / TankSightDynamics::READY_PULSE_DURATION_S).clamp(0.0, 1.0);
            let glow = p * (0.55 + 0.45 * (st.elapsed_s * 18.0).sin().abs());
            let bg = [0.05 + 0.14 * glow, 0.24 + 0.24 * glow, 0.12 + 0.14 * glow, 0.88 + 0.10 * glow];
            let bd = [0.22 + 0.30 * glow, 0.96, 0.50 + 0.26 * glow, 0.98];
            let fg = [0.34 + 0.36 * glow, 1.0, 0.60 + 0.26 * glow, 1.0];
            if glow > 0.04 {
                b.rect_outline(
                    (lamp_x0 - 2.0).max(0.0),
                    (lamp_y - 2.0).max(0.0),
                    (primary_w + 4.0).min(w),
                    (lamp_h + 4.0).min(h),
                    1.4,
                    [0.26, 1.0, 0.58, 0.58 * glow],
                );
            }
            b.sdf_rect_grad(lamp_x0, lamp_y, primary_w, lamp_h, -3.0, lift_srgb(bg, 0.04), bg);
            b.sdf_border(lamp_x0, lamp_y, primary_w, lamp_h, -3.0, 1.35 + 0.5 * glow, bd);
            b.text_shadow_centered(lamp_x0 + primary_w * 0.5, lamp_y + 5.0, 1.28, "ГОТОВ", fg);
        }

        // 2) Stabilizer status lamp (`СТАБ`): blinks amber during post-recoil recovery.
        let stab_x = lamp_x0 + primary_w + lamp_gap;
        let (stab_bg, stab_bd, stab_fg) = if dyn_s.stab_blink_s > 0.001 {
            let blink_on =
                ((dyn_s.stab_blink_s * 14.0).floor() as i32 % 2) == 0 || dyn_s.stab_blink_s > 0.56;
            if blink_on {
                (
                    [0.34, 0.22, 0.03, 0.92],
                    [1.0, 0.78, 0.22, 1.0],
                    [1.0, 0.90, 0.42, 1.0],
                )
            } else {
                (
                    [0.14, 0.10, 0.02, 0.80],
                    [0.78, 0.56, 0.16, 0.78],
                    [0.88, 0.68, 0.26, 0.85],
                )
            }
        } else if st.stabilizer_on {
            (
                [0.04, 0.12, 0.06, 0.80],
                [ret_col[0], ret_col[1], ret_col[2], 0.68],
                [ret_col[0], ret_col[1], ret_col[2], 0.94],
            )
        } else {
            (
                [0.05, 0.06, 0.05, 0.70],
                [0.45, 0.48, 0.44, 0.52],
                [0.62, 0.64, 0.60, 0.76],
            )
        };
        b.sdf_rect_grad(stab_x, lamp_y, stab_w, lamp_h, -3.0, lift_srgb(stab_bg, 0.03), stab_bg);
        b.sdf_border(stab_x, lamp_y, stab_w, lamp_h, -3.0, 1.2, stab_bd);
        b.text_shadow_centered(stab_x + stab_w * 0.5, lamp_y + 5.0, 1.25, "СТАБ", stab_fg);

        if pod_reloading {
            draw_pod_reload_progress_bar(
                &mut b,
                ox,
                lamp_y - 36.0,
                w,
                h,
                pod_reload_prog,
                loaded_tubes,
                total_tubes,
                is_ru_platform,
            );
        }
        }
    } else if !st.camera_mode.is_non_aiming() {
        // 3P Dual Reticle: outer desired-aim ring + inner lagging barrel-boresight ring + reload arc.
        let aim_pt = clip_from_rel.and_then(|m| {
            let rel = Vec3::new(
                (f64::from(st.last_aim_world[0]) - f64::from(cam_sec[0]) * 16.0) as f32,
                (f64::from(st.last_aim_world[1]) - f64::from(cam_sec[1]) * 16.0) as f32,
                (f64::from(st.last_aim_world[2]) - f64::from(cam_sec[2]) * 16.0) as f32,
            );
            project_relative_to_screen(rel, m, w, h)
        });
        if let Some((aim_x, aim_y)) = aim_pt.or(if clip_from_rel.is_none() {
            Some((cx, cy))
        } else {
            None
        }) {
            let outer_col = [0.96, 0.98, 1.0, 0.88];
            for (a0, a1) in [(20.0, 70.0), (110.0, 160.0), (200.0, 250.0), (290.0, 340.0)] {
                b.arc(aim_x, aim_y, 20.0, a0, a1, 7, 2.0, outer_col);
            }
            b.rect(aim_x - 1.5, aim_y - 1.5, 3.0, 3.0, outer_col);
        }

        let gun_pt = clip_from_rel.and_then(|m| {
            let target = if let Some(occ) = st.muzzle_occluded_world {
                glam::DVec3::from_array(occ)
            } else {
                let (origin, bore_dir, _) =
                    vehicle_boresight_pose(rec, spec, &st.seated_seat_id, st.hunter_killer_active);
                let dist = st.pen_preview.map_or(320.0, |p| p.distance_m.clamp(5.0, 650.0));
                origin + (bore_dir * dist).as_dvec3()
            };
            let rel = Vec3::new(
                (target.x - f64::from(cam_sec[0]) * 16.0) as f32,
                (target.y - f64::from(cam_sec[1]) * 16.0) as f32,
                (target.z - f64::from(cam_sec[2]) * 16.0) as f32,
            );
            project_relative_to_screen(rel, m, w, h)
        });
        if let Some((gun_x, gun_y)) = gun_pt.or(if clip_from_rel.is_none() {
            Some((cx, cy))
        } else {
            None
        }) {
            let gun_col = pen_col.unwrap_or_else(|| {
                if st.muzzle_occluded_world.is_some() {
                    [1.0, 0.72, 0.20, 0.94]
                } else {
                    [0.35, 1.0, 0.55, 0.92]
                }
            });
            b.arc(gun_x, gun_y, 9.0, 0.0, 360.0, 18, 2.0, gun_col);
            b.line(gun_x - 4.5, gun_y, gun_x + 4.5, gun_y, 1.6, gun_col);
            b.line(gun_x, gun_y - 4.5, gun_x, gun_y + 4.5, 1.6, gun_col);
            draw_reload_arc(&mut b, gun_x, gun_y, 12.5, rec.reload_progress);
        }
    }

    // 2. Top-Center Scrolling Compass Ribbon + Numeric Heading Badge (MLRS 1P optics renders its own azimuth tape).
    if !active_1p_mlrs {
        let cam_heading = (st.view_yaw_deg + 180.0).rem_euclid(360.0);
        let strip_w = 240.0;
        let strip_x = cx - strip_w * 0.5;
        b.rect(
            strip_x,
            12.0,
            strip_w,
            20.0,
            [OLIVE_BG[0], OLIVE_BG[1], OLIVE_BG[2], 0.68],
        );
        let px_per_deg = 2.4_f32;
        let start_deg = ((cam_heading - 50.0) / 15.0).floor() as i32 * 15;
        for step in 0..=8 {
            let deg = start_deg + step * 15;
            let mut diff = deg as f32 - cam_heading;
            if diff > 180.0 {
                diff -= 360.0;
            } else if diff < -180.0 {
                diff += 360.0;
            }
            let tx = cx + diff * px_per_deg;
            if tx < strip_x + 8.0 || tx > strip_x + strip_w - 8.0 || (tx - cx).abs() < 34.0 {
                continue;
            }
            let norm_deg = deg.rem_euclid(360);
            let cardinal = match norm_deg {
                0 => Some("N"),
                45 => Some("NE"),
                90 => Some("E"),
                135 => Some("SE"),
                180 => Some("S"),
                225 => Some("SW"),
                270 => Some("W"),
                315 => Some("NW"),
                _ => None,
            };
            if let Some(lbl) = cardinal {
                b.text_centered(tx, 15.5, 1.25, lbl, CREAM_TEXT);
            } else {
                b.line(tx, 23.0, tx, 29.0, 1.2, OLIVE_BORDER);
            }
        }
        let hdg_txt = format!("{:03}°", cam_heading.round() as i32 % 360);
        let badge_w = 64.0;
        let badge_h = 26.0;
        b.chamfered_panel(
            cx - badge_w * 0.5,
            10.0,
            badge_w,
            badge_h,
            5.0,
            OLIVE_BG,
            OLIVE_BORDER,
            1.4,
        );
        b.text_centered(cx, 16.5, 1.85, &hdg_txt, CREAM_TEXT);
    }

    // 3. Bottom-Left: 3D Own-Tank Olive Hologram (Variant 3) + Compact Telemetry Pill.
    let tele_x = 18.0;
    let tele_y = h - 54.0;
    let tele_w = 278.0;
    let tele_h = 38.0;
    if own_pip_active {
        let holo_w = (h * 0.335).clamp(216.0, 264.0);
        let holo_h = holo_w * (236.0 / 360.0);
        let holo_x = tele_x + 8.0;
        let holo_y = tele_y - holo_h + 12.0;
        // Soft-feathered dark semi-transparent backing directly behind the 3/4 silhouette (no hard box).
        b.push_quad(
            holo_x - 14.0,
            holo_y - 4.0,
            holo_x + holo_w + 14.0,
            tele_y + 10.0,
            [0.0, 0.0],
            [1.0, 1.0],
            [0.04, 0.06, 0.02, 0.72],
            7.0,
        );
        // Subtle vertical left-edge hairline rising from telemetry corner (Variant 3 framing).
        b.line(
            tele_x,
            tele_y - 2.0,
            tele_x,
            tele_y - holo_h * 0.54,
            1.2,
            [OLIVE_BORDER[0], OLIVE_BORDER[1], OLIVE_BORDER[2], 0.58],
        );
        b.push_quad(
            holo_x,
            holo_y,
            holo_x + holo_w,
            holo_y + holo_h,
            [0.0, 0.0],
            [1.0, 1.0],
            [1.0, 1.0, 1.0, 1.0],
            3.0,
        );
    }
    b.chamfered_panel(
        tele_x,
        tele_y,
        tele_w,
        tele_h,
        6.0,
        OLIVE_BG,
        OLIVE_BORDER,
        1.4,
    );
    let mid_y = tele_y + tele_h * 0.5;
    draw_icon_speedo(&mut b, tele_x + 20.0, mid_y, CREAM_MUTED);
    let spd_val = format!("{:02}", rec.speed_kmh().round() as i32);
    b.text(tele_x + 36.0, tele_y + 11.0, 2.2, &spd_val, CREAM_TEXT);
    b.text(tele_x + 68.0, tele_y + 16.0, 1.35, "КМ/Ч", CREAM_MUTED);

    // Divider 1
    b.rect(
        tele_x + 112.0,
        tele_y + 9.0,
        1.2,
        tele_h - 18.0,
        OLIVE_DIVIDER,
    );
    draw_icon_gear(&mut b, tele_x + 132.0, mid_y, CREAM_MUTED);
    let gear_str = if rec.gear < 0 {
        format!("R{}", rec.gear.unsigned_abs())
    } else if rec.gear == 0 {
        "N".to_owned()
    } else {
        format!("{}", rec.gear)
    };
    b.text(tele_x + 148.0, tele_y + 11.0, 2.2, &gear_str, CREAM_TEXT);

    // Divider 2
    b.rect(
        tele_x + 186.0,
        tele_y + 9.0,
        1.2,
        tele_h - 18.0,
        OLIVE_DIVIDER,
    );
    draw_icon_crew(&mut b, tele_x + 206.0, mid_y, CREAM_MUTED);
    let crew_total = spec
        .map(|s| s.modules.iter().filter(|m| m.kind.is_crew()).count().max(1))
        .unwrap_or(4);
    let crew_alive = ((rec.crew_alive_mask & 0x0F).count_ones() as usize).min(crew_total);
    b.text(
        tele_x + 224.0,
        tele_y + 12.0,
        1.9,
        &format!("{crew_alive}/{crew_total}"),
        CREAM_TEXT,
    );

    // Compact tactical subsystem chips directly above telemetry pill (`STAB`, `LGT`, `ESS`, `HK`, `LRF`, `REP`, `SWAP`).
    let mut chip_x = tele_x;
    let chip_y = tele_y - 22.0;
    let mut draw_chip = |label: &str, active: bool, warn: bool| {
        let cw = label.len() as f32 * 7.2 + 12.0;
        let bg = if warn {
            [0.36, 0.14, 0.06, 0.88]
        } else if active {
            OLIVE_BG_SEL
        } else {
            OLIVE_BG
        };
        let bd = if warn {
            [1.0, 0.56, 0.20, 0.96]
        } else if active {
            OLIVE_BORDER_SEL
        } else {
            OLIVE_BORDER
        };
        let tc = if warn {
            [1.0, 0.84, 0.40, 1.0]
        } else if active {
            CREAM_TEXT
        } else {
            CREAM_MUTED
        };
        b.chamfered_panel(chip_x, chip_y, cw, 18.0, 3.0, bg, bd, 1.0);
        b.text_centered(chip_x + cw * 0.5, chip_y + 4.5, 1.15, label, tc);
        chip_x += cw + 4.0;
    };
    draw_chip("STAB", st.stabilizer_on, false);
    if st.headlights_on {
        draw_chip("LGT", true, false);
    }
    if st.ess_on {
        draw_chip("ESS", true, false);
    }
    if st.hunter_killer_active {
        draw_chip("H-K", true, false);
    }
    if let Some(lrf) = rec.lrf_distance_m {
        draw_chip(&format!("{:.0}M", lrf), true, false);
    }
    if rec.repair_progress > 0.01 {
        draw_chip(
            &format!("REP {}%", (rec.repair_progress * 100.0).round() as i32),
            true,
            true,
        );
    }
    if let Some(swap_s) = rec.crew_swap_timer_s
        && swap_s > 0.05
    {
        draw_chip(&format!("SWAP {:.1}S", swap_s), true, true);
    }

    // Critical vehicle damage flags & ERA depletion strip (stacked bottom-left above hologram/chips,
    // using chamfered panels so 1P optics never mixes in frosted mode-14 quads).
    let mut dmg_badges: Vec<(String, bool)> = Vec::new();
    if (rec.flags & FLAG_BARREL_RUPTURED) != 0 {
        dmg_badges.push(("СТВОЛ РАЗОРВАН".to_owned(), true));
    }
    if (rec.ext_flags & EXT_FLAG_FCC_DISABLED) != 0 {
        dmg_badges.push(("СУО ВЫВЕДЕНА".to_owned(), true));
    }
    if (rec.ext_flags & EXT_FLAG_JACK_DISABLED) != 0 {
        dmg_badges.push(("ОПОРЫ ПОВРЕЖД.".to_owned(), true));
    }
    if (rec.ext_flags & EXT_FLAG_POD_DISABLED) != 0 {
        dmg_badges.push(("ПАКЕТ ВЫВЕДЕН".to_owned(), true));
    }
    if (rec.ext_flags & EXT_FLAG_CAB_HAZARD) != 0 && !active_1p_mlrs {
        dmg_badges.push(("УГРОЗА КАБИНЕ".to_owned(), false));
    }
    if rec.era_depleted_mask != 0 {
        dmg_badges.push((
            format!("ДЗ СБИТО: {}", rec.era_depleted_mask.count_ones()),
            false,
        ));
    }
    if !dmg_badges.is_empty() {
        let mut dmg_y = if own_pip_active {
            let holo_w = (h * 0.335).clamp(216.0, 264.0);
            let holo_h = holo_w * (236.0 / 360.0);
            (tele_y - holo_h + 12.0 - 26.0).round()
        } else {
            (chip_y - 22.0).round()
        };
        let max_bw = (w - tele_x - 16.0).max(80.0);
        for (lbl, is_critical) in dmg_badges {
            if dmg_y < 16.0 {
                break;
            }
            let bw = (lbl.chars().count() as f32 * 7.2 + 18.0).min(max_bw);
            let (bg, bd, fg) = if is_critical {
                (
                    [0.34, 0.06, 0.05, 0.90],
                    [1.0, 0.32, 0.24, 0.98],
                    [1.0, 0.88, 0.84, 1.0],
                )
            } else {
                (
                    [0.26, 0.14, 0.04, 0.88],
                    [1.0, 0.68, 0.20, 0.96],
                    [1.0, 0.90, 0.56, 1.0],
                )
            };
            b.chamfered_panel(tele_x, dmg_y, bw, 18.0, 3.0, bg, bd, 1.15);
            b.rect(tele_x + 2.0, dmg_y + 2.5, 3.0, 13.0, bd);
            b.text(tele_x + 9.0, dmg_y + 4.5, 1.15, &lbl, fg);
            dmg_y -= 22.0;
        }
    }

    // 4. Bottom-Center: Selectable Ammo Slots (`1`–`4`) with Shell Pictogram, Type,
    // Remaining Count, Highlighted Selection, and Thin Readiness/Reload Bar.
    let ammo_ids: Vec<&str> = spec
        .and_then(primary_weapon)
        .map(|w| w.ammo_ids.iter().map(String::as_str).collect())
        .unwrap_or_else(|| vec!["m829a4", "m830a1", "m908_he"]);
    let slot_count = ammo_ids.len().clamp(1, 4);
    let slot_w = (w * 0.135).clamp(138.0, 182.0);
    let slot_h = 44.0;
    let slot_gap = 8.0;
    let ammo_total_w = slot_count as f32 * slot_w + (slot_count - 1) as f32 * slot_gap;
    let mut sx = cx - ammo_total_w * 0.5;
    let sy = h - 58.0;

    for (i, ammo_id) in ammo_ids.iter().take(slot_count).enumerate() {
        let count = rec.per_slot_ammo.get(i).copied().unwrap_or(if i == 0 {
            rec.bustle_ammo_count
        } else {
            0
        });
        let is_selected = usize::from(st.selected_ammo_slot) == i
            || (usize::from(st.selected_ammo_slot) >= slot_count
                && usize::from(rec.loaded_ammo_slot) == i);
        let shell_def = spec.and_then(|s| s.find_shell(ammo_id));
        let shell_kind = shell_def.map(|s| s.kind).unwrap_or(match i {
            0 => ShellKind::Apfsds,
            1 => ShellKind::Heat,
            _ => ShellKind::He,
        });
        let short_name: String = if ammo_id.to_ascii_lowercase().ends_with("_he") {
            "HE".to_owned()
        } else {
            ammo_id
                .split('_')
                .next()
                .unwrap_or(ammo_id)
                .to_ascii_uppercase()
                .chars()
                .take(8)
                .collect()
        };

        let fill = if is_selected { OLIVE_BG_SEL } else { OLIVE_BG };
        let border = if is_selected {
            OLIVE_BORDER_SEL
        } else {
            OLIVE_BORDER
        };
        let bw = if is_selected { 2.0 } else { 1.3 };
        b.chamfered_panel(sx, sy, slot_w, slot_h, 6.0, fill, border, bw);

        // Top-left boxed keycap `[1]`..`[3]`.
        b.rect_outline(sx + 7.0, sy + 7.0, 16.0, 16.0, 1.1, border);
        b.text_centered(
            sx + 15.0,
            sy + 10.5,
            1.35,
            &format!("{}", i + 1),
            CREAM_TEXT,
        );

        // Horizontal shell pictogram.
        draw_icon_shell(
            &mut b,
            sx + 30.0,
            sy + 19.0,
            shell_kind,
            if count > 0 { CREAM_TEXT } else { CREAM_MUTED },
        );

        // Shell type + right-aligned remaining count.
        b.text(
            sx + 74.0,
            sy + 14.0,
            1.65,
            &short_name,
            if count > 0 { CREAM_TEXT } else { CREAM_MUTED },
        );
        b.text_right(
            sx + slot_w - 10.0,
            sy + 13.0,
            1.85,
            &format!("{:02}", count),
            if count > 0 {
                CREAM_TEXT
            } else {
                XRAY_TERRACOTTA
            },
        );

        // Thin readiness / reload progress bar along the bottom edge of the selected slot.
        if is_selected {
            let track_x = sx + 10.0;
            let track_w = slot_w - 20.0;
            let track_y = sy + slot_h - 6.5;
            b.rect(track_x, track_y, track_w, 3.0, [0.06, 0.08, 0.04, 0.78]);
            let prog = rec.reload_progress.clamp(0.0, 1.0);
            let bar_col = if prog >= 0.99 {
                [0.93, 0.94, 0.84, 0.98]
            } else {
                [0.96, 0.78, 0.28, 0.96]
            };
            b.rect(track_x, track_y, track_w * prog, 3.0, bar_col);
        }
        sx += slot_w + slot_gap;
    }
    if !st.first_person_optics && pod_reloading {
        draw_pod_reload_progress_bar(
            &mut b,
            cx,
            sy - 38.0,
            w,
            h,
            pod_reload_prog,
            loaded_tubes,
            total_tubes,
            is_ru_platform,
        );
    }

    // 5. Bottom-Right: ONLY Smoke (`[G]`) and Fire Extinguisher (`[6]`) Cards (`01-tank-approved.png`).
    let fpe_w = 94.0;
    let smk_w = 104.0;
    let util_h = 44.0;
    let util_y = h - 58.0;
    let fpe_x = w - fpe_w - 18.0;
    let smk_x = fpe_x - smk_w - 8.0;

    // Smoke card [G]
    b.chamfered_panel(
        smk_x,
        util_y,
        smk_w,
        util_h,
        6.0,
        OLIVE_BG,
        OLIVE_BORDER,
        1.4,
    );
    b.rect_outline(smk_x + 8.0, util_y + 8.0, 16.0, 16.0, 1.1, OLIVE_BORDER);
    b.text_centered(smk_x + 16.0, util_y + 11.5, 1.35, "G", CREAM_TEXT);
    draw_icon_smoke(&mut b, smk_x + 48.0, util_y + 22.0, CREAM_TEXT);
    b.text_right(
        smk_x + smk_w - 10.0,
        util_y + 14.0,
        1.9,
        &format!("{}", rec.smoke_charges),
        CREAM_TEXT,
    );

    // FPE card [6]
    let fpe_fire = (rec.flags & FLAG_FIRE_ACTIVE) != 0;
    let fpe_border = if fpe_fire {
        [1.0, 0.30, 0.22, 1.0]
    } else {
        OLIVE_BORDER
    };
    b.chamfered_panel(
        fpe_x,
        util_y,
        fpe_w,
        util_h,
        6.0,
        if fpe_fire {
            [0.34, 0.08, 0.06, 0.90]
        } else {
            OLIVE_BG
        },
        fpe_border,
        if fpe_fire { 2.0 } else { 1.4 },
    );
    b.rect_outline(fpe_x + 8.0, util_y + 8.0, 16.0, 16.0, 1.1, fpe_border);
    b.text_centered(fpe_x + 16.0, util_y + 11.5, 1.35, "6", CREAM_TEXT);
    draw_icon_fpe(&mut b, fpe_x + 46.0, util_y + 22.0, CREAM_TEXT);
    b.text_right(
        fpe_x + fpe_w - 10.0,
        util_y + 14.0,
        1.9,
        &format!("{}", rec.fpe_charges),
        CREAM_TEXT,
    );

    // Authoritative secondary MG ammo pill (compact olive strip directly above [G]/[6], keeping
    // the exact 01-tank-approved.png 3-slot cannon & utility layout intact).
    let mg_idx = if rec.mg_mag_ammo.len() > 2
        && (st.seated_seat_id == "rcws_mg"
            || rec.mg_mag_ammo[2] > 0
            || rec.mg_reserve_ammo.get(2).copied().unwrap_or(0) > 0)
    {
        Some(2usize)
    } else if rec.mg_mag_ammo.len() > 1
        && (rec.mg_mag_ammo[1] > 0 || rec.mg_reserve_ammo.get(1).copied().unwrap_or(0) > 0)
    {
        Some(1usize)
    } else {
        None
    };
    if let Some(idx) = mg_idx {
        let mag = rec.mg_mag_ammo.get(idx).copied().unwrap_or(0);
        let res = rec.mg_reserve_ammo.get(idx).copied().unwrap_or(0);
        let mg_prog = rec
            .mg_reload_progress
            .get(idx)
            .copied()
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        let mg_label = spec
            .and_then(|s| s.weapons.get(idx))
            .map(|w| {
                let lo = w.id.to_ascii_lowercase();
                if lo.contains("m2") || lo.contains("crows") {
                    "M2HB"
                } else if lo.contains("kord") || lo.contains("nsvt") {
                    "KORD"
                } else if lo.contains("pkt") {
                    "PKT"
                } else {
                    "MG"
                }
            })
            .unwrap_or("MG");
        let mg_w = smk_w + 8.0 + fpe_w;
        let mg_h = 26.0;
        let mg_y = util_y - mg_h - 6.0;
        let active_rcws = st.seated_seat_id == "rcws_mg";
        b.chamfered_panel(
            smk_x,
            mg_y,
            mg_w,
            mg_h,
            5.0,
            if active_rcws { OLIVE_BG_SEL } else { OLIVE_BG },
            if active_rcws {
                OLIVE_BORDER_SEL
            } else {
                OLIVE_BORDER
            },
            if active_rcws { 1.8 } else { 1.2 },
        );
        b.text(smk_x + 10.0, mg_y + 7.0, 1.4, mg_label, CREAM_MUTED);
        let count_txt = format!("{mag:03}/{res:03}");
        let count_col = if mag == 0 && res == 0 {
            XRAY_TERRACOTTA
        } else if mg_prog < 0.99 {
            [0.96, 0.78, 0.28, 0.98]
        } else {
            CREAM_TEXT
        };
        b.text_right(smk_x + mg_w - 10.0, mg_y + 6.5, 1.55, &count_txt, count_col);
        if mg_prog < 0.99 {
            let tx = smk_x + 10.0;
            let tw = mg_w - 20.0;
            b.rect(tx, mg_y + mg_h - 4.0, tw, 2.5, [0.06, 0.08, 0.04, 0.80]);
            b.rect(
                tx,
                mg_y + mg_h - 4.0,
                tw * mg_prog,
                2.5,
                [0.96, 0.78, 0.28, 0.96],
            );
        }
    }

    if let Some((ref xray, ttl)) = st.latest_xray_hit {
        draw_xray_hitcam_card(&mut b, xray, ttl, w, hit_pip_active);
    }

    // Transform logical 720p vehicle HUD vertices + aperture uniform to physical framebuffer pixels.
    if (ui_scale - 1.0).abs() > 1e-4 {
        scale_verts_from(&mut b.verts, 0, ui_scale);
        aperture_u[0] *= ui_scale;
        aperture_u[1] *= ui_scale;
        aperture_u[2] *= ui_scale;
    }

    // Seated cab radio 3D WorldCallout + Preset::Off pulsing 2D corner target brackets.
    if !st.first_person_optics && !has_blocking_callout_modal(st) {
        if let Some(cab) = st.cab_aim
            && cab.aimed
            && !st.tactical.radio_panel_open
        {
            let radio_world_pos = resolve_cab_radio_world_pos(st);
            if st.hdr_preset_off {
                draw_cab_radio_off_brackets(
                    &mut b,
                    cab,
                    radio_world_pos,
                    clip_from_rel,
                    cam_sec,
                    st.elapsed_s,
                    phys_w,
                    phys_h,
                );
            }
            let accent = if cab.is_green {
                [0.24, 0.96, 0.44, 1.0]
            } else {
                [0.98, 0.66, 0.20, 1.0]
            };
            let callout = WorldCallout {
                id: 0x3000_0000 | u64::from(cab.vehicle_id),
                world_pos: radio_world_pos.unwrap_or([0.0, 0.0, 0.0]),
                key: "ПКМ / F6".to_owned(),
                action: "РАЦИЯ".to_owned(),
                subtitle: Some("КАБИННАЯ РАДИОСТАНЦИЯ".to_owned()),
                secondary: None,
                accent,
            };
            if radio_world_pos.is_some() && clip_from_rel.is_some() {
                draw_world_callouts(
                    &mut b,
                    &[callout],
                    callout_anim,
                    st.frame_dt,
                    clip_from_rel,
                    cam_sec,
                    phys_w,
                    phys_h,
                );
            } else {
                let raw_anchor = resolve_cab_screen_anchor(cab, phys_w, phys_h);
                if let Some(anim) = callout_anim {
                    anim.update(Some(&callout), st.frame_dt);
                    if let Some((active, open_t)) = anim.active() {
                        let active_clone = active.clone();
                        let smooth = anim.smooth_screen_pos(raw_anchor, st.frame_dt);
                        draw_world_callout(
                            &mut b,
                            &active_clone,
                            open_t,
                            anim.elapsed_s(),
                            smooth,
                            phys_w,
                            phys_h,
                        );
                    }
                } else {
                    draw_world_callout(
                        &mut b,
                        &callout,
                        1.0,
                        st.elapsed_s,
                        raw_anchor,
                        phys_w,
                        phys_h,
                    );
                }
            }
        } else {
            draw_world_callouts(
                &mut b,
                &[],
                callout_anim,
                st.frame_dt,
                clip_from_rel,
                cam_sec,
                phys_w,
                phys_h,
            );
        }
    } else if let Some(anim) = callout_anim {
        anim.update(None, st.frame_dt);
    }

    // Seated vehicle toasts (e.g., blocked cab exit "[F] Сначала откройте дверь") outside 1P optics.
    if !st.first_person_optics && !st.infantry_toasts.is_empty() {
        let veh_toast_y = (phys_h - 104.0 * ui_scale).clamp(24.0, (phys_h - 44.0).max(24.0));
        draw_diegetic_toasts(&mut b, &st.infantry_toasts, veh_toast_y, phys_w, phys_h);
    }

    if st.tactical.has_any_overlay() {
        draw_tactical_hud_2d(&mut b, &st.tactical, phys_w, phys_h, clip_from_rel, cam_sec);
    }

    (b.verts, aperture_u)
}

fn draw_xray_hitcam_card(
    b: &mut HudBatch,
    xray: &XRayHitMsg,
    ttl: f32,
    w: f32,
    hit_pip_active: bool,
) {
    let alpha = (ttl / 0.55).clamp(0.0, 1.0);
    let pip_w = 340.0;
    let pip_h = if hit_pip_active { 166.0 } else { 0.0 };
    let cw = pip_w + 18.0;
    let ch = 60.0 + pip_h;
    let x = w - cw - 16.0;
    let y = 14.0;
    let (verdict, vcol) = if xray.target_knocked_out {
        ("УНИЧТОЖЕН", [1.0, 0.34, 0.24, alpha])
    } else if xray.overpressure_kill {
        ("ИЗБ. ДАВЛЕНИЕ", [1.0, 0.56, 0.22, alpha])
    } else {
        match xray.impact_kind {
            ImpactKind::Penetration | ImpactKind::Blowout | ImpactKind::TurretToss => {
                ("ПРОБИТИЕ", [0.88, 0.92, 0.78, alpha])
            }
            ImpactKind::Ricochet => ("РИКОШЕТ", [0.96, 0.82, 0.30, alpha]),
            ImpactKind::NonPenetration => ("НЕ ПРОБИТО", [0.92, 0.64, 0.30, alpha]),
            _ => ("ПОПАДАНИЕ", [0.88, 0.90, 0.80, alpha]),
        }
    };
    b.chamfered_panel(
        x,
        y,
        cw,
        ch,
        8.0,
        [
            OLIVE_BG_DARK[0],
            OLIVE_BG_DARK[1],
            OLIVE_BG_DARK[2],
            0.90 * alpha,
        ],
        [
            OLIVE_BORDER[0],
            OLIVE_BORDER[1],
            OLIVE_BORDER[2],
            0.95 * alpha,
        ],
        1.6,
    );
    // Header: verdict left, target vehicle name right (`ПРОБИТИЕ   M1A2 SEP V3`).
    b.text(x + 12.0, y + 10.0, 1.55, verdict, vcol);
    let target_lbl = format_vehicle_short_name(&xray.target_spec_id);
    b.text_right(
        x + cw - 12.0,
        y + 10.0,
        1.45,
        &target_lbl,
        [CREAM_MUTED[0], CREAM_MUTED[1], CREAM_MUTED[2], alpha],
    );

    // 3D X-Ray Hitcam viewport (mode = 4.0).
    let mut cur_y = y + 28.0;
    if hit_pip_active {
        let px = x + 9.0;
        b.push_quad(
            px,
            cur_y,
            px + pip_w,
            cur_y + pip_h,
            [0.0, 0.0],
            [1.0, 1.0],
            [1.0, 1.0, 1.0, alpha],
            4.0,
        );
        cur_y += pip_h + 7.0;
    }

    // Bottom footer: `БРОНЯ 32 / ПРОБ 710 ММ` left (Java armor / pen order), primary damaged module + % right.
    b.text(
        x + 12.0,
        cur_y,
        1.45,
        &format!(
            "{:.0} / {:.0} ММ",
            xray.effective_armor_mm, xray.penetration_mm
        ),
        [CREAM_TEXT[0], CREAM_TEXT[1], CREAM_TEXT[2], alpha],
    );
    if let Some(m) = xray.module_deltas.iter().min_by(|a, b| {
        let ra = if a.max_hp > 0.01 {
            a.new_hp / a.max_hp
        } else {
            0.0
        };
        let rb = if b.max_hp > 0.01 {
            b.new_hp / b.max_hp
        } else {
            0.0
        };
        ra.total_cmp(&rb)
    }) {
        let pct = if m.destroyed || m.new_hp <= 0.01 {
            0
        } else if m.max_hp > 0.01 {
            ((m.new_hp / m.max_hp).clamp(0.0, 1.0) * 100.0).round() as i32
        } else {
            0
        };
        let m_col = if pct <= 0 {
            [
                XRAY_TERRACOTTA[0],
                XRAY_TERRACOTTA[1],
                XRAY_TERRACOTTA[2],
                alpha,
            ]
        } else if pct < 50 {
            [0.98, 0.56, 0.20, alpha]
        } else {
            [0.96, 0.84, 0.30, alpha]
        };
        let label = format!("{} {}%", localize_module_ru(&m.id), pct);
        b.text_right(x + cw - 12.0, cur_y, 1.4, &label, m_col);
    }
}

fn draw_reload_arc(b: &mut HudBatch, cx: f32, cy: f32, radius: f32, progress: f32) {
    let p = progress.clamp(0.0, 1.0);
    let col = if p >= 0.99 {
        [0.3, 1.0, 0.5, 0.9]
    } else if p >= 0.5 {
        [1.0, 0.72, 0.2, 0.92]
    } else {
        [1.0, 0.28, 0.22, 0.92]
    };
    if p > 0.01 {
        b.arc(cx, cy, radius, -90.0, -90.0 + 360.0 * p, 20, 2.2, col);
    }
}

fn resolve_mlrs_tube_counts(
    rec: &ClientVehicleRecord,
    spec: Option<&VehicleSpec>,
) -> (usize, usize) {
    let total = spec
        .and_then(primary_weapon)
        .and_then(|w| w.rocket_pod_grid.as_ref())
        .map(|g| (usize::from(g.rows) * usize::from(g.cols)).clamp(1, 64))
        .unwrap_or_else(|| match rec.spec_id.as_str() {
            "bm21_grad" => 40,
            "m142_himars" => 6,
            _ => 0,
        });
    if total == 0 {
        return (0, 0);
    }
    let mask = rec.resolve_effective_rocket_tube_mask(total);
    let loaded = (mask.count_ones() as usize).min(total);
    (loaded, total)
}

#[allow(clippy::too_many_arguments)]
fn draw_pod_reload_progress_bar(
    b: &mut HudBatch,
    cx: f32,
    y: f32,
    w: f32,
    h: f32,
    progress: f32,
    loaded_tubes: usize,
    total_tubes: usize,
    is_ru: bool,
) {
    let prog = progress.clamp(0.0, 1.0);
    let pct = (prog * 100.0).round() as i32;
    let pw = 236.0_f32.min((w - 24.0).max(140.0));
    let ph = 30.0_f32;
    let px = (cx - pw * 0.5).clamp(8.0, (w - pw - 8.0).max(8.0));
    let py = y.clamp(8.0, (h - ph - 8.0).max(8.0));
    let (bg, border, fill) = if is_ru {
        (
            [0.095, 0.075, 0.038, 0.86],
            [0.98, 0.72, 0.22, 0.96],
            [1.0, 0.76, 0.24, 0.98],
        )
    } else {
        (
            [0.038, 0.082, 0.086, 0.86],
            [0.32, 0.90, 0.78, 0.96],
            [0.36, 0.96, 0.82, 0.98],
        )
    };
    b.ui_panel(px, py, pw, ph, -5.0, bg, border, true, w, h);
    let lbl = format!("ПОПОЛН. {pct}%");
    b.text_shadow(px + 10.0, py + 5.5, 1.25, &lbl, fill);
    if total_tubes > 0 {
        let count_txt = format!("{loaded_tubes}/{total_tubes}");
        b.text_shadow_right(px + pw - 10.0, py + 5.5, 1.25, &count_txt, CREAM_TEXT);
    }
    b.ui_progress_bar(
        px + 10.0,
        py + ph - 9.0,
        pw - 20.0,
        4.5,
        prog,
        [0.04, 0.05, 0.04, 0.85],
        fill,
        [border[0], border[1], border[2], 0.55],
    );
}

/// Complete panoramic MLRS quadrant fire-control optic (`ReticleStyle::MlrsQuadrant`):
/// top azimuth tape with cab danger zone + launcher/target markers, right 0..+60° elevation scale
/// with cab clearance threshold, convergence laying readout, contextual frosted alerts, and clean
/// `АЗ/УГ` telemetry free of tank penetration/drop clutter.
#[allow(clippy::too_many_arguments)]
fn draw_mlrs_quadrant_optic(
    b: &mut HudBatch,
    st: &ExtractedHudState,
    rec: &ClientVehicleRecord,
    spec: Option<&VehicleSpec>,
    shell: Option<&ShellDef>,
    cx: f32,
    cy: f32,
    ap_r: f32,
    w: f32,
    h: f32,
    ret_col: [f32; 4],
    is_ru: bool,
    loaded_tubes: usize,
    total_tubes: usize,
    pod_reloading: bool,
    pod_reload_prog: f32,
) {
    let br_col = [ret_col[0], ret_col[1], ret_col[2], 0.54];
    let panel_bg = if is_ru {
        [0.062, 0.046, 0.022, 0.82]
    } else {
        [0.022, 0.056, 0.060, 0.82]
    };
    let panel_border = [ret_col[0], ret_col[1], ret_col[2], 0.68];
    let accent_bright = if is_ru {
        [1.0, 0.82, 0.34, 0.98]
    } else {
        [0.44, 1.0, 0.86, 0.98]
    };
    let launcher_col = if is_ru {
        [1.0, 0.88, 0.36, 0.98]
    } else {
        [0.34, 1.0, 0.56, 0.98]
    };
    let target_col = [1.0, 0.34, 0.22, 0.98];
    let danger_bright = [1.0, 0.32, 0.18, 0.98];
    let warn_amber = [1.0, 0.76, 0.22, 0.98];
    let ready_green = [0.30, 0.96, 0.48, 0.98];

    // Normalized panoramic sight azimuth (`000.0..359.9°`, North=0°, East=90°) & elevation (positive UP).
    let raw_sight_az = if st.view_yaw_deg.is_finite() {
        (st.view_yaw_deg + 180.0).rem_euclid(360.0)
    } else {
        0.0
    };
    let sight_az_deg = if (raw_sight_az * 10.0).round() >= 3600.0 {
        0.0
    } else {
        raw_sight_az
    };
    let sight_pitch_deg = if st.view_pitch_deg.is_finite() {
        -st.view_pitch_deg
    } else {
        0.0
    };

    // Live hull heading and launcher pack azimuth/elevation from authoritative smooth pose.
    let hull_rot = rec.smooth_hull_quat();
    let hull_fwd = hull_rot * Vec3::NEG_Z;
    let hull_az_deg = if hull_fwd.x.is_finite()
        && hull_fwd.z.is_finite()
        && hull_fwd.x.hypot(hull_fwd.z) > 1e-4
    {
        hull_fwd.x.atan2(-hull_fwd.z).to_degrees().rem_euclid(360.0)
    } else {
        (-rec.smooth_yaw_rad()).to_degrees().rem_euclid(360.0)
    };
    let turret_yaw_rad = rec.smooth_turret_yaw_rad();
    let turret_rot = hull_rot * Quat::from_rotation_y(turret_yaw_rad);
    let launcher_fwd = turret_rot * Vec3::NEG_Z;
    let launcher_az_deg = if launcher_fwd.x.is_finite()
        && launcher_fwd.z.is_finite()
        && launcher_fwd.x.hypot(launcher_fwd.z) > 1e-4
    {
        launcher_fwd
            .x
            .atan2(-launcher_fwd.z)
            .to_degrees()
            .rem_euclid(360.0)
    } else {
        (-(rec.smooth_yaw_rad() + turret_yaw_rad))
            .to_degrees()
            .rem_euclid(360.0)
    };
    let raw_lp = rec.smooth_turret_pitch_rad().to_degrees();
    let launcher_pitch_deg = if raw_lp.is_finite() { raw_lp } else { 0.0 };

    let (cab_yaw_half_deg, cab_min_pitch_deg) = spec
        .and_then(|s| s.indirect_fire.as_ref())
        .and_then(|i| i.cab_exclusion_zone.as_ref())
        .map(|z| {
            let yh = if z.yaw_half_deg.is_finite() {
                z.yaw_half_deg.clamp(5.0, 90.0)
            } else {
                20.0
            };
            let mp = if z.min_pitch_deg.is_finite() {
                z.min_pitch_deg.clamp(1.0, 55.0)
            } else {
                12.0
            };
            (yh, mp)
        })
        .unwrap_or((20.0, 12.0));

    let sol_for_veh = st
        .tactical
        .arty_solution
        .as_ref()
        .filter(|s| s.vehicle_id == rec.vehicle_id || s.vehicle_id == 0);
    let own_pos = rec.smooth_pos();
    let map_target_az_deg: Option<f32> = st
        .tactical
        .arty_target_a
        .and_then(|tgt| {
            let dx = (tgt[0] - own_pos[0]) as f32;
            let dz = (tgt[2] - own_pos[2]) as f32;
            (dx.is_finite() && dz.is_finite() && dx.hypot(dz) > 1.0)
                .then(|| dx.atan2(-dz).to_degrees().rem_euclid(360.0))
        })
        .or_else(|| {
            sol_for_veh
                .filter(|s| s.target_yaw_rad.is_finite())
                .map(|s| (-s.target_yaw_rad).to_degrees().rem_euclid(360.0))
        });
    let map_target_pitch_deg: Option<f32> = sol_for_veh
        .filter(|s| {
            (s.feasible || s.reject_reason == 3) && s.target_pitch_rad.is_finite()
        })
        .map(|s| s.target_pitch_rad.to_degrees());

    let min_pitch_deg = spec
        .map(|s| s.turret.min_pitch_deg)
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);
    let max_pitch_deg = spec
        .map(|s| s.turret.max_pitch_deg)
        .filter(|v| v.is_finite())
        .unwrap_or(60.0)
        .max(min_pitch_deg + 1.0);
    let (cmd_az_deg, cmd_pitch_deg) = if (rec.ext_flags & EXT_FLAG_SALVO_ACTIVE) != 0
        && let (Some(taz), Some(tp)) = (map_target_az_deg, map_target_pitch_deg)
    {
        (taz, tp.clamp(min_pitch_deg, max_pitch_deg))
    } else {
        (
            sight_az_deg,
            sight_pitch_deg.clamp(min_pitch_deg, max_pitch_deg),
        )
    };
    let yaw_err_deg = wrap_deg_180(cmd_az_deg - launcher_az_deg).abs();
    let pitch_err_deg = (cmd_pitch_deg - launcher_pitch_deg).abs();
    let ang_err_deg = yaw_err_deg.hypot(pitch_err_deg);
    let convergence_01 = (1.0 - ((ang_err_deg - 0.35).max(0.0) / 36.0)).clamp(0.0, 1.0);
    let conv_pct = (convergence_01 * 100.0).round() as i32;

    let sight_in_cab_az = wrap_deg_180(sight_az_deg - hull_az_deg).abs() <= cab_yaw_half_deg;
    let launcher_in_cab_az =
        wrap_deg_180(launcher_az_deg - hull_az_deg).abs() <= cab_yaw_half_deg;
    let sight_in_cab = sight_in_cab_az && sight_pitch_deg < cab_min_pitch_deg;
    let launcher_in_cab = launcher_in_cab_az && launcher_pitch_deg < cab_min_pitch_deg;
    let cab_zone_alert =
        sight_in_cab || launcher_in_cab || (rec.ext_flags & EXT_FLAG_CAB_HAZARD) != 0;

    let deploy_progress = rec.smooth_deploy_progress().clamp(0.0, 1.0);
    let deploy_required = spec
        .and_then(|s| s.deploy.as_ref())
        .is_some_and(|d| d.kind != DeployKind::None && !d.can_fire_undeployed);
    let outriggers_alert = deploy_required
        && (rec.ext_flags & EXT_FLAG_DEPLOYED) == 0
        && deploy_progress < 0.99;

    // 1. Clean panoramic quadrant crosshair (zero tank pen-pip / ballistic drop clutter).
    b.shadow_line(cx - 76.0, cy, cx - 10.0, cy, 1.6, ret_col);
    b.shadow_line(cx + 10.0, cy, cx + 76.0, cy, 1.6, ret_col);
    b.shadow_line(cx, cy - 54.0, cx, cy - 10.0, 1.6, ret_col);
    b.shadow_line(cx, cy + 10.0, cx, cy + 54.0, 1.6, ret_col);
    for (idx, off) in [24.0_f32, 48.0, 72.0].iter().enumerate() {
        let th = if idx == 1 { 7.5 } else { 4.5 };
        b.shadow_line(cx - off, cy - th, cx - off, cy + th, 1.3, ret_col);
        b.shadow_line(cx + off, cy - th, cx + off, cy + th, 1.3, ret_col);
    }
    for off in [20.0_f32, 40.0] {
        b.shadow_line(cx - 4.5, cy - off, cx + 4.5, cy - off, 1.2, ret_col);
        b.shadow_line(cx - 4.5, cy + off, cx + 4.5, cy + off, 1.2, ret_col);
    }
    for (a0, a1) in [(20.0, 70.0), (110.0, 160.0), (200.0, 250.0), (290.0, 340.0)] {
        b.arc(cx, cy, 26.0, a0, a1, 6, 1.2, br_col);
    }
    b.rect(cx - 1.2, cy - 1.2, 2.4, 2.4, accent_bright);

    // 2. Top station header strip.
    let station_tag = if is_ru {
        "ПРИЦЕЛ РСЗО · АСУНО"
    } else {
        "ПРИЦЕЛ РСЗО · СУО"
    };
    let sensor_tag = match st.sensor_mode {
        OpticsMode::None => "ДЕНЬ",
        OpticsMode::Nvg => "ПНВ",
        OpticsMode::FlirWhiteHot => "ТПВ-Б",
        OpticsMode::FlirBlackHot => "ТПВ-Ч",
    };
    let header = format!("{station_tag} · {:.1}X · {sensor_tag}", st.zoom_factor);
    let max_hw = (ap_r * 0.94).min((w - 24.0).max(160.0));
    let hw = (header.chars().count() as f32 * 8.0 + 26.0).clamp(210.0, max_hw);
    let hy = (cy - ap_r + 34.0).clamp(16.0, 82.0);
    let hx = (cx - hw * 0.5).clamp(8.0, (w - hw - 8.0).max(8.0));
    b.sdf_rect_grad(hx, hy, hw, 22.0, -3.5, lift_srgb(panel_bg, 0.02), panel_bg);
    b.sdf_border(hx, hy, hw, 22.0, -3.5, 1.0, panel_border);
    b.rect(hx + 4.0, hy + 20.0, (hw - 8.0).max(4.0), 1.8, ret_col);
    let h_scale = fit_text_scale(&header, 1.32, hw - 16.0, 13.0);
    b.text_shadow_centered(cx, hy + (21.0 - 7.0 * h_scale) * 0.5, h_scale, &header, accent_bright);

    // 3. Top Azimuth Tape: panoramic heading, cardinal/10° ticks, ±cab danger zone, launcher caret, map target marker.
    let tape_w = (ap_r * 1.04)
        .clamp(220.0, 368.0)
        .min((w - 24.0).max(120.0));
    let tape_h = 34.0_f32;
    let tape_x = (cx - tape_w * 0.5).clamp(8.0, (w - tape_w - 8.0).max(8.0));
    let tape_y = (hy + 27.0).clamp(16.0, (h - tape_h - 8.0).max(16.0));
    let half_span_deg = 55.0_f32;
    let px_per_deg = (tape_w * 0.5) / half_span_deg;
    b.sdf_rect_grad(
        tape_x,
        tape_y,
        tape_w,
        tape_h,
        -4.0,
        lift_srgb(panel_bg, 0.015),
        panel_bg,
    );
    b.sdf_border(tape_x, tape_y, tape_w, tape_h, -4.0, 1.15, panel_border);

    // Translucent red/amber cab danger zone (`±cab_yaw_half_deg` around hull forward heading).
    let hull_diff = wrap_deg_180(hull_az_deg - sight_az_deg);
    for shift in [-360.0_f32, 0.0, 360.0] {
        let d0 = (hull_diff + shift - cab_yaw_half_deg).max(-half_span_deg);
        let d1 = (hull_diff + shift + cab_yaw_half_deg).min(half_span_deg);
        if d1 > d0 + 0.25 {
            let zx0 = (cx + d0 * px_per_deg).clamp(tape_x + 1.5, tape_x + tape_w - 1.5);
            let zx1 = (cx + d1 * px_per_deg).clamp(tape_x + 1.5, tape_x + tape_w - 1.5);
            if zx1 > zx0 + 1.0 {
                let danger_a = if cab_zone_alert { 0.40 } else { 0.24 };
                b.rect(
                    zx0,
                    tape_y + 2.0,
                    zx1 - zx0,
                    tape_h - 4.0,
                    [0.92, 0.20, 0.14, danger_a],
                );
                b.rect(zx0, tape_y + 1.5, zx1 - zx0, 2.0, danger_bright);
                b.rect(zx0, tape_y + tape_h - 3.5, zx1 - zx0, 2.0, danger_bright);
                if zx1 - zx0 >= 32.0 {
                    b.text_centered(
                        (zx0 + zx1) * 0.5,
                        tape_y + 16.0,
                        0.92,
                        "КАБ",
                        [1.0, 0.82, 0.68, 0.92],
                    );
                }
            }
        }
    }

    // 10° azimuth ticks & cardinal/30° labels.
    let start_deg = ((sight_az_deg - half_span_deg) / 10.0).floor() as i32 * 10;
    for step in 0..=13 {
        let deg = start_deg + step * 10;
        let diff = wrap_deg_180(deg as f32 - sight_az_deg);
        if diff.abs() > half_span_deg - 1.5 {
            continue;
        }
        let tx = cx + diff * px_per_deg;
        if tx < tape_x + 8.0 || tx > tape_x + tape_w - 8.0 {
            continue;
        }
        let norm = deg.rem_euclid(360);
        let is_cardinal = norm % 90 == 0;
        let is_major = norm % 30 == 0;
        let tick_h = if is_cardinal {
            9.0
        } else if is_major {
            7.0
        } else {
            4.5
        };
        b.line(
            tx,
            tape_y + tape_h - tick_h - 1.5,
            tx,
            tape_y + tape_h - 1.5,
            if is_major { 1.4 } else { 1.0 },
            if is_cardinal { accent_bright } else { ret_col },
        );
        if is_cardinal {
            let lbl = if is_ru {
                match norm {
                    0 => "С",
                    90 => "В",
                    180 => "Ю",
                    _ => "З",
                }
            } else {
                match norm {
                    0 => "N",
                    90 => "E",
                    180 => "S",
                    _ => "W",
                }
            };
            b.text_shadow_centered(tx, tape_y + 5.5, 1.2, lbl, accent_bright);
        } else if is_major {
            let lbl = format!("{norm:03}");
            b.text_centered(tx, tape_y + 6.5, 1.0, &lbl, ret_col);
        }
    }

    // Center sight index caret at top edge of tape.
    b.push_tri(
        [cx, tape_y + 7.0],
        [cx - 4.5, tape_y + 0.5],
        [cx + 4.5, tape_y + 0.5],
        accent_bright,
    );

    // Bright launcher pack azimuth caret (actual turret_yaw_rad heading).
    let l_diff = wrap_deg_180(launcher_az_deg - sight_az_deg);
    let l_col = if launcher_in_cab {
        danger_bright
    } else {
        launcher_col
    };
    if l_diff.abs() <= half_span_deg - 2.0 {
        let lx = (cx + l_diff * px_per_deg).clamp(tape_x + 7.0, tape_x + tape_w - 7.0);
        b.line(lx, tape_y + 13.0, lx, tape_y + tape_h - 8.0, 1.6, l_col);
        b.push_tri(
            [lx, tape_y + tape_h - 9.0],
            [lx - 5.5, tape_y + tape_h - 0.5],
            [lx + 5.5, tape_y + tape_h - 0.5],
            l_col,
        );
    } else if l_diff < 0.0 {
        let ex = tape_x + 3.0;
        let ey = tape_y + tape_h * 0.5;
        b.push_tri([ex, ey], [ex + 7.0, ey - 4.5], [ex + 7.0, ey + 4.5], l_col);
    } else {
        let ex = tape_x + tape_w - 3.0;
        let ey = tape_y + tape_h * 0.5;
        b.push_tri([ex, ey], [ex - 7.0, ey - 4.5], [ex - 7.0, ey + 4.5], l_col);
    }

    // Map target azimuth diamond marker (when an artillery map target / solution is set).
    if let Some(tgt_az) = map_target_az_deg {
        let t_diff = wrap_deg_180(tgt_az - sight_az_deg);
        if t_diff.abs() <= half_span_deg - 2.0 {
            let tx = (cx + t_diff * px_per_deg).clamp(tape_x + 7.0, tape_x + tape_w - 7.0);
            b.line(tx, tape_y + 9.0, tx, tape_y + tape_h - 3.0, 1.4, target_col);
            b.push_tri(
                [tx, tape_y + 0.5],
                [tx - 4.5, tape_y + 5.0],
                [tx + 4.5, tape_y + 5.0],
                target_col,
            );
            b.push_tri(
                [tx, tape_y + 9.5],
                [tx - 4.5, tape_y + 5.0],
                [tx + 4.5, tape_y + 5.0],
                target_col,
            );
        } else if t_diff < 0.0 {
            let ex = tape_x + 3.0;
            let ey = tape_y + 7.0;
            b.push_tri([ex, ey], [ex + 6.0, ey - 3.5], [ex + 6.0, ey + 3.5], target_col);
        } else {
            let ex = tape_x + tape_w - 3.0;
            let ey = tape_y + 7.0;
            b.push_tri([ex, ey], [ex - 6.0, ey - 3.5], [ex - 6.0, ey + 3.5], target_col);
        }
    }

    // 4. Contextual bold frosted alert pills (`ЗОНА КАБИНЫ`, `ОПОРЫ [N]`).
    let mut alert_y = tape_y + tape_h + 10.0;
    if cab_zone_alert {
        let aw = 168.0_f32.min((w - 24.0).max(110.0));
        let ax = (cx - aw * 0.5).clamp(8.0, (w - aw - 8.0).max(8.0));
        b.ui_panel(
            ax,
            alert_y,
            aw,
            24.0,
            -4.0,
            [0.42, 0.08, 0.06, 0.88],
            danger_bright,
            true,
            w,
            h,
        );
        b.rect(ax + 3.0, alert_y + 4.0, 3.0, 16.0, danger_bright);
        b.text_shadow_centered(
            ax + aw * 0.5 + 2.0,
            alert_y + 6.5,
            1.35,
            "ЗОНА КАБИНЫ",
            [1.0, 0.90, 0.72, 1.0],
        );
        alert_y += 30.0;
    }
    if outriggers_alert {
        let lbl = if (rec.ext_flags & EXT_FLAG_DEPLOYING) != 0 || deploy_progress > 0.02 {
            format!("ОПОРЫ [N] {}%", (deploy_progress * 100.0).round() as i32)
        } else {
            "ОПОРЫ [N]".to_owned()
        };
        let aw = (lbl.chars().count() as f32 * 8.4 + 30.0)
            .clamp(138.0, 210.0)
            .min((w - 24.0).max(110.0));
        let ax = (cx - aw * 0.5).clamp(8.0, (w - aw - 8.0).max(8.0));
        b.ui_panel(
            ax,
            alert_y,
            aw,
            24.0,
            -4.0,
            [0.34, 0.20, 0.04, 0.88],
            warn_amber,
            true,
            w,
            h,
        );
        b.rect(ax + 3.0, alert_y + 4.0, 3.0, 16.0, warn_amber);
        b.text_shadow_centered(
            ax + aw * 0.5 + 2.0,
            alert_y + 6.5,
            1.32,
            &lbl,
            [1.0, 0.94, 0.76, 1.0],
        );
    }

    // 5. Right Elevation Scale (`0°..+60°`) with red cab clearance zone/threshold + sight & launcher markers.
    let scale_h = (ap_r * 0.68).clamp(150.0, 240.0);
    let el_top = (cy - scale_h * 0.5).clamp(tape_y + tape_h + 12.0, (cy - 30.0).max(24.0));
    let el_bot = (el_top + scale_h).min(h - 96.0);
    let eff_scale_h = (el_bot - el_top).max(60.0);
    let el_panel_w = 68.0_f32;
    let el_panel_x = (cx + ap_r * 0.52).clamp(cx + 84.0, (w - el_panel_w - 8.0).max(8.0));
    let rail_x = el_panel_x + 24.0;
    let y_for_deg = |deg: f32| -> f32 { el_bot - (deg / 60.0).clamp(0.0, 1.0) * eff_scale_h };

    b.sdf_rect_grad(
        el_panel_x,
        el_top - 18.0,
        el_panel_w,
        eff_scale_h + 36.0,
        -4.0,
        lift_srgb(panel_bg, 0.015),
        panel_bg,
    );
    b.sdf_border(
        el_panel_x,
        el_top - 18.0,
        el_panel_w,
        eff_scale_h + 36.0,
        -4.0,
        1.1,
        panel_border,
    );
    b.text_centered(
        el_panel_x + el_panel_w * 0.5,
        el_top - 13.0,
        1.05,
        "УГ°",
        accent_bright,
    );

    // Red cab interference band (`0°..cab_min_pitch_deg`) and clearance threshold line.
    let cab_y = y_for_deg(cab_min_pitch_deg);
    let cab_band_h = (el_bot - cab_y).max(0.0);
    if cab_band_h > 1.0 {
        let band_a = if sight_in_cab_az || launcher_in_cab_az {
            0.34
        } else {
            0.18
        };
        b.rect(
            el_panel_x + 4.0,
            cab_y,
            el_panel_w - 8.0,
            cab_band_h,
            [0.92, 0.20, 0.14, band_a],
        );
    }
    b.line(
        el_panel_x + 3.0,
        cab_y,
        el_panel_x + el_panel_w - 3.0,
        cab_y,
        1.8,
        danger_bright,
    );
    b.text(
        el_panel_x + 5.0,
        (cab_y - 9.0).max(el_top + 1.0),
        0.85,
        "КАБ",
        danger_bright,
    );

    // Vertical scale spine & 5°/10° ticks (`0..=60`).
    b.line(rail_x, el_top, rail_x, el_bot, 1.4, ret_col);
    for deg in (0..=60).step_by(5) {
        let ty = y_for_deg(deg as f32);
        let major = deg % 10 == 0;
        let tick_w = if major { 9.0 } else { 5.0 };
        b.line(
            rail_x,
            ty,
            rail_x + tick_w,
            ty,
            if major { 1.4 } else { 1.0 },
            if major { ret_col } else { br_col },
        );
        if major {
            let lbl = format!("{deg}");
            b.text(rail_x + 12.5, ty - 3.5, 1.0, &lbl, ret_col);
        }
    }

    // Optional map target elevation tick on the scale.
    if let Some(tp) = map_target_pitch_deg {
        let tpy = y_for_deg(tp);
        b.line(rail_x - 6.0, tpy, rail_x + 12.0, tpy, 1.8, target_col);
    }

    // Panoramic sight pitch pointer on left side of rail.
    let sy_el = y_for_deg(sight_pitch_deg);
    b.line(rail_x - 10.0, sy_el, rail_x + 2.0, sy_el, 1.6, accent_bright);
    b.line(rail_x - 10.0, sy_el - 3.5, rail_x - 10.0, sy_el + 3.5, 1.4, accent_bright);

    // Live launcher pod pitch wedge marker on the elevation rail.
    let ly_el = y_for_deg(launcher_pitch_deg);
    b.push_tri(
        [rail_x, ly_el],
        [rail_x - 9.0, ly_el - 4.5],
        [rail_x - 9.0, ly_el + 4.5],
        l_col,
    );
    b.line(rail_x, ly_el, rail_x + 10.0, ly_el, 1.6, l_col);

    // Bottom live mechanical pod pitch readout inside elevation panel footer.
    let pod_el_lbl = format!(
        "П {}{:.0}°",
        if launcher_pitch_deg >= -0.5 { "+" } else { "-" },
        launcher_pitch_deg.abs()
    );
    b.text_centered(
        el_panel_x + el_panel_w * 0.5,
        el_bot + 6.0,
        1.0,
        &pod_el_lbl,
        l_col,
    );

    // 6. Left Convergence / Laying Readout (`СВЕДЕНИЕ XX%` + slim progress bar + tube/salvo status).
    let conv_w = 148.0_f32;
    let conv_h = 56.0_f32;
    let conv_x = (cx - ap_r * 0.72).clamp(12.0, (cx - 86.0 - conv_w).max(12.0));
    let conv_y = (cy - conv_h * 0.5).clamp(tape_y + tape_h + 10.0, (h - conv_h - 96.0).max(16.0));
    b.sdf_rect_grad(
        conv_x,
        conv_y,
        conv_w,
        conv_h,
        -4.0,
        lift_srgb(panel_bg, 0.015),
        panel_bg,
    );
    b.sdf_border(conv_x, conv_y, conv_w, conv_h, -4.0, 1.15, panel_border);
    let conv_col = if conv_pct >= 98 {
        ready_green
    } else if conv_pct >= 60 {
        accent_bright
    } else {
        warn_amber
    };
    b.text_shadow(conv_x + 8.0, conv_y + 8.0, 1.15, "СВЕДЕНИЕ", CREAM_MUTED);
    b.text_shadow_right(
        conv_x + conv_w - 8.0,
        conv_y + 7.5,
        1.25,
        &format!("{conv_pct}%"),
        conv_col,
    );
    b.ui_progress_bar(
        conv_x + 8.0,
        conv_y + 24.5,
        conv_w - 16.0,
        5.5,
        convergence_01,
        [0.04, 0.05, 0.04, 0.85],
        conv_col,
        panel_border,
    );
    if rec.remaining_salvo_rounds > 0 {
        b.text(conv_x + 8.0, conv_y + 38.0, 1.1, "ЗАЛП", CREAM_MUTED);
        b.text_right(
            conv_x + conv_w - 8.0,
            conv_y + 38.0,
            1.15,
            &format!("{} ШТ", rec.remaining_salvo_rounds),
            warn_amber,
        );
    } else if total_tubes > 0 {
        b.text(conv_x + 8.0, conv_y + 38.0, 1.1, "ПАКЕТ", CREAM_MUTED);
        b.text_right(
            conv_x + conv_w - 8.0,
            conv_y + 38.0,
            1.15,
            &format!("{loaded_tubes}/{total_tubes}"),
            if loaded_tubes > 0 {
                CREAM_TEXT
            } else {
                danger_bright
            },
        );
    } else {
        b.text(conv_x + 8.0, conv_y + 38.0, 1.1, "ПАКЕТ", CREAM_MUTED);
        b.text_right(
            conv_x + conv_w - 8.0,
            conv_y + 38.0,
            1.15,
            &format!("{launcher_az_deg:05.1}°"),
            l_col,
        );
    }

    // 7. Lower Angle Telemetry Strip: `АЗ XXX.X°  УГ +XX.X°` (replaces tank `Д/М ----`).
    let el_sign = if sight_pitch_deg >= -0.05 { "+" } else { "-" };
    let angle_txt = format!(
        "АЗ {:05.1}°  УГ {}{:04.1}°",
        sight_az_deg,
        el_sign,
        sight_pitch_deg.abs()
    );
    let shell_txt = shell
        .map(|s| {
            s.id.split('_')
                .next()
                .unwrap_or(&s.id)
                .to_ascii_uppercase()
        })
        .unwrap_or_else(|| "РСЗО".to_owned());
    let rdy_txt = if cab_zone_alert {
        "БЛОК КАБ"
    } else if outriggers_alert {
        "НЕТ ОПОР"
    } else if (rec.ext_flags & EXT_FLAG_SALVO_ACTIVE) != 0 {
        "ЗАЛП"
    } else if rec.reload_progress >= 0.99 {
        "ГОТОВ"
    } else {
        "ЗАРЯЖ."
    };
    let footer = format!("{angle_txt}  ·  {shell_txt}  ·  {rdy_txt}");
    let max_fw = (ap_r * 1.28).min((w - 24.0).max(180.0));
    let fw = (footer.chars().count() as f32 * 8.0 + 28.0).clamp(240.0, max_fw);
    let fy = (cy + ap_r - 86.0).min(h - 92.0).max(cy + 68.0);
    let fx = (cx - fw * 0.5).clamp(8.0, (w - fw - 8.0).max(8.0));
    b.sdf_rect_grad(fx, fy, fw, 24.0, -3.5, lift_srgb(panel_bg, 0.02), panel_bg);
    b.sdf_border(fx, fy, fw, 24.0, -3.5, 1.0, panel_border);
    b.rect(fx + 4.0, fy + 1.0, (fw - 8.0).max(4.0), 1.6, ret_col);
    let f_scale = fit_text_scale(&footer, 1.28, fw - 16.0, 13.0);
    b.text_shadow_centered(
        cx,
        fy + (24.0 - 7.0 * f_scale) * 0.5,
        f_scale,
        &footer,
        accent_bright,
    );

    // 8. Frosted pod reload / tube resupply progress bar inside 1P MLRS optics when active.
    if pod_reloading {
        draw_pod_reload_progress_bar(
            b,
            cx,
            fy - 36.0,
            w,
            h,
            pod_reload_prog,
            loaded_tubes,
            total_tubes,
            is_ru,
        );
    }
}

fn create_hud_pipeline(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
) -> Hud2dPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_hud_2d_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/hud_2d.wgsl").into()),
    });
    let tex_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_hud_2d_bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            tex_entry(1),
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            tex_entry(3),
            tex_entry(4),
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            tex_entry(6),
            tex_entry(7),
            tex_entry(8),
            tex_entry(9),
            tex_entry(10),
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_hud_2d_layout"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_hud_2d_pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<HudVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &[
                    wgpu::VertexAttribute {
                        format: wgpu::VertexFormat::Float32x2,
                        offset: 0,
                        shader_location: 0,
                    },
                    wgpu::VertexAttribute {
                        format: wgpu::VertexFormat::Float32x2,
                        offset: 8,
                        shader_location: 1,
                    },
                    wgpu::VertexAttribute {
                        format: wgpu::VertexFormat::Float32x4,
                        offset: 16,
                        shader_location: 2,
                    },
                    wgpu::VertexAttribute {
                        format: wgpu::VertexFormat::Float32,
                        offset: 32,
                        shader_location: 3,
                    },
                    wgpu::VertexAttribute {
                        format: wgpu::VertexFormat::Float32x4,
                        offset: 36,
                        shader_location: 4,
                    },
                ],
            })],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    let font_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sector0_hud_font_atlas"),
        size: wgpu::Extent3d {
            width: ATLAS_W as u32,
            height: ATLAS_H as u32,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let atlas_bytes = build_font_atlas_bytes();
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &font_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &atlas_bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(ATLAS_W as u32),
            rows_per_image: Some(ATLAS_H as u32),
        },
        wgpu::Extent3d {
            width: ATLAS_W as u32,
            height: ATLAS_H as u32,
            depth_or_array_layers: 1,
        },
    );
    let font_view = font_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("sector0_hud_font_sampler"),
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Nearest,
        ..Default::default()
    });
    let pip_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("sector0_hud_pip_sampler"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let empty_pip_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sector0_hud_empty_pip"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &empty_pip_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &[0u8, 0, 0, 0],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    let empty_pip_view = empty_pip_tex.create_view(&wgpu::TextureViewDescriptor::default());

    let load_png = |bytes: &[u8]| {
        image::load_from_memory(bytes)
            .map(|img| img.into_rgba8())
            .unwrap_or_else(|_| image::RgbaImage::new(1, 1))
    };
    let upload_srgb = |label: &str, rgba: image::RgbaImage| {
        let (width, height) = rgba.dimensions();
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            texture.as_image_copy(),
            rgba.as_raw(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            size,
        );
        texture.create_view(&wgpu::TextureViewDescriptor::default())
    };
    let item_icons_view = upload_srgb("sector0_hotbar_icons", hotbar_atlas());
    let med_icons_view = upload_srgb("sector0_hud_med_icons", load_png(MED_ICONS_PNG));
    let title_view = upload_srgb(
        "sector0_outpost",
        load_png(include_bytes!("../../../../assets/ui/outpost.png")),
    );

    let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_hud_2d_uniforms"),
        size: std::mem::size_of::<HudUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let vb = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_hud_2d_vb"),
        size: (MAX_HUD_VERTS * std::mem::size_of::<HudVertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let blur_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_hud_blur_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/bloom.wgsl").into()),
    });
    let blur_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_hud_blur_bgl"),
        entries: &[
            tex_entry(0),
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });
    let blur_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_hud_blur_layout"),
        bind_group_layouts: &[Some(&blur_bgl)],
        immediate_size: 0,
    });
    let mk_blur_pipe = |label: &str, entry: &str| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&blur_layout),
            vertex: wgpu::VertexState {
                module: &blur_shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &blur_shader,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: UI_BLUR_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let blur_down_pipe = mk_blur_pipe("sector0_hud_blur_down", "fs_down");
    let blur_up_pipe = mk_blur_pipe("sector0_hud_blur_up", "fs_up");
    let blur_u_buf_a = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_hud_blur_u_a"),
        size: std::mem::size_of::<[f32; 4]>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let blur_u_buf_b = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_hud_blur_u_b"),
        size: std::mem::size_of::<[f32; 4]>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    Hud2dPipeline {
        pipeline,
        format,
        bgl,
        uniform_buf,
        vb,
        font_view,
        med_icons_view,
        item_icons_view,
        sampler,
        pip_sampler,
        empty_pip_view,
        _empty_pip_tex: empty_pip_tex,
        title_view,
        blur_down_pipe,
        blur_up_pipe,
        blur_bgl,
        blur_u_buf_a,
        blur_u_buf_b,
        blur_size: [0, 0],
        ui_blur_a: None,
        ui_blur_b: None,
    }
}

// Show the authoritative selection during the initial opening clip. This is
// part of the server timeline, never an extra wait on the local clock.
fn preparing(progress: f32, duration_ticks: u16) -> bool {
    progress * f32::from(duration_ticks) < 8.
}

#[cfg(test)]
fn injury_label(kinds: impl IntoIterator<Item = u8>, mask: u8) -> String {
    use sector0_medical::{
        DRESS_BANDAGE, DRESS_PLASTER, DRESS_SPLINT, DRESS_STAPLES, DRESS_TAMPONADE,
        DRESS_TOURNIQUET,
    };
    let mut count = 0;
    let top = kinds
        .into_iter()
        .inspect(|_| count += 1)
        .min_by_key(|k| match k {
            1 => 0,
            0 => 1,
            _ => *k,
        });
    let text = match top {
        Some(1) => "СИЛ. КРОВЬ",
        Some(0) => "КРОВОТЕЧ.",
        Some(2) => "ПЕРЕЛОМ",
        Some(3) => "ОСКОЛОК",
        Some(4) => "ОЖОГ",
        Some(_) => "РАНА",
        None if mask & DRESS_TOURNIQUET != 0 => "ЖГУТ",
        None if mask & DRESS_SPLINT != 0 => "ШИНА",
        None if mask & DRESS_STAPLES != 0 => "СКОБЫ",
        None if mask & DRESS_TAMPONADE != 0 => "ТАМПОНАДА",
        None if mask & DRESS_BANDAGE != 0 => "БИНТ",
        None if mask & DRESS_PLASTER != 0 => "ПЛАСТЫРЬ",
        None => "",
    };
    if count > 1 {
        format!("{text} +{}", count - 1)
    } else {
        text.to_owned()
    }
}

/// Clips segment `p0..p1` against the interior of disk `(cx, cy, clip_r)` and draws it.
#[allow(clippy::too_many_arguments)]
fn push_clipped_line(
    b: &mut HudBatch,
    cx: f32,
    cy: f32,
    clip_r: f32,
    p0: [f32; 2],
    p1: [f32; 2],
    thickness: f32,
    color: [f32; 4],
) {
    let x0 = p0[0] - cx;
    let y0 = p0[1] - cy;
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let a = dx * dx + dy * dy;
    if a < 1e-6 {
        return;
    }
    let b_coef = 2.0 * (x0 * dx + y0 * dy);
    let c = x0 * x0 + y0 * y0 - clip_r * clip_r;
    let disc = b_coef * b_coef - 4.0 * a * c;
    if disc <= 0.0 {
        return;
    }
    let sqrt_d = disc.sqrt();
    let t0 = ((-b_coef - sqrt_d) / (2.0 * a)).clamp(0.0, 1.0);
    let t1 = ((-b_coef + sqrt_d) / (2.0 * a)).clamp(0.0, 1.0);
    if t1 - t0 < 1e-4 {
        return;
    }
    b.line(
        p0[0] + dx * t0,
        p0[1] + dy * t0,
        p0[0] + dx * t1,
        p0[1] + dy * t1,
        thickness,
        color,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_infantry_hud_2d(
    b: &mut HudBatch,
    st: &ExtractedHudState,
    w: f32,
    h: f32,
    clip_from_rel: Option<Mat4>,
    cam_sec: [i32; 3],
    med_pip_active: bool,
    live_scope: Option<super::viewmodel_pass::LiveScopeProjection>,
    callout_anim: Option<&mut WorldCalloutAnimator>,
) {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let live = live_scope.filter(|l| l.active);

    // 1. Infantry ADS optical eyepiece & reticle (pixel-locked to live 3D optic projection).
    let show_optic = !st.infantry_optic_id.is_empty()
        && (live.is_some_and(|l| l.ads_alpha > 0.01) || st.infantry_ads_progress > 0.66);
    if show_optic {
        let a = live.map_or_else(
            || {
                let fade = ((st.infantry_ads_progress - 0.66) / 0.20).clamp(0.0, 1.0);
                fade * fade * (3.0 - 2.0 * fade)
            },
            |l| l.ads_alpha,
        );
        let (cx, cy) = live.map_or((cx, cy), |l| {
            (l.center_uv[0] * w, l.center_uv[1] * h)
        });
        let (rcx, rcy) = live.map_or((cx, cy), |l| {
            (l.reticle_uv[0] * w, l.reticle_uv[1] * h)
        });
        let ex = live.map_or([1.0_f32, 0.0], |l| l.screen_right);
        let ey = [-ex[1], ex[0]];
        let pt = |ox: f32, oy: f32, lx: f32, ly: f32| -> [f32; 2] {
            [ox + ex[0] * lx + ey[0] * ly, oy + ex[1] * lx + ey[1] * ly]
        };

        let ret_col = if st.infantry_nvg_active {
            [0.35, 1.0, 0.52, 0.94 * a]
        } else {
            [1.0, 0.16, 0.14, 0.94 * a]
        };
        let glow_col = [ret_col[0], ret_col[1], ret_col[2], 0.24 * a];

        if st.infantry_optic_mag <= 1.5 {
            // 1x holographic / collimator reticle locked to the live 3D holographic glass plane.
            match st.infantry_optic_id.as_str() {
                "optic_okp7" => {
                    // Iconic OKP-7 bright emerald chevron + horizontal rangefinder wings.
                    let grn = [0.22, 1.0, 0.44, 0.96 * a];
                    let grn_glow = [0.22, 1.0, 0.44, 0.24 * a];
                    let p_top = pt(rcx, rcy, 0.0, 0.0);
                    let p_l = pt(rcx, rcy, -8.5, 9.0);
                    let p_r = pt(rcx, rcy, 8.5, 9.0);
                    b.line(p_l[0], p_l[1], p_top[0], p_top[1], 3.4, grn_glow);
                    b.line(p_r[0], p_r[1], p_top[0], p_top[1], 3.4, grn_glow);
                    b.line(p_l[0], p_l[1], p_top[0], p_top[1], 1.7, grn);
                    b.line(p_r[0], p_r[1], p_top[0], p_top[1], 1.7, grn);
                    for s in [-1.0_f32, 1.0] {
                        let w0 = pt(rcx, rcy, s * 13.0, 0.0);
                        let w1 = pt(rcx, rcy, s * 22.0, 0.0);
                        b.line(w0[0], w0[1], w1[0], w1[1], 1.4, grn);
                    }
                    let d0 = pt(rcx, rcy, 0.0, 13.0);
                    let d1 = pt(rcx, rcy, 0.0, 21.0);
                    b.line(d0[0], d0[1], d1[0], d1[1], 1.4, grn);
                }
                "optic_aimpoint_t2" | "optic_rmr_pistol" => {
                    // Crisp 2 MOA micro red dot without an outer ring.
                    let sz = if st.infantry_optic_id == "optic_rmr_pistol" { 3.2 } else { 2.8 };
                    b.rect(rcx - sz * 1.15, rcy - sz * 1.15, sz * 2.3, sz * 2.3, glow_col);
                    b.rect(rcx - sz * 0.5, rcy - sz * 0.5, sz, sz, ret_col);
                }
                _ => {
                    let is_eotech = st.infantry_optic_id == "optic_eotech_exps3";
                    b.rect(rcx - 2.5, rcy - 2.5, 5.0, 5.0, glow_col);
                    b.rect(rcx - 1.3, rcy - 1.3, 2.6, 2.6, ret_col);
                    let ring_r = if is_eotech { 18.0 } else { 15.0 };
                    b.arc(
                        rcx,
                        rcy,
                        ring_r,
                        0.0,
                        360.0,
                        36,
                        1.35,
                        [ret_col[0], ret_col[1], ret_col[2], 0.72 * a],
                    );
                    let inner_t = ring_r - 3.5;
                    let outer_t = ring_r + 5.0;
                    for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                        let p0 = pt(rcx, rcy, dx * inner_t, dy * inner_t);
                        let p1 = pt(rcx, rcy, dx * outer_t, dy * outer_t);
                        b.line(p0[0], p0[1], p1[0], p1[1], 1.4, ret_col);
                    }
                }
            }
        } else {
            // Magnified rifle optic: physical layered ocular housing + optic-specific reticle.
            let r = live
                .filter(|l| l.magnified && l.radius_h > 0.01)
                .map_or_else(
                    || super::viewmodel_pass::scope_radius(h, st.infantry_optic_mag),
                    |l| l.radius_h * h,
                );
            let clip_r = (r - 2.0).max(8.0);
            let dark = [0.03, 0.035, 0.038, 0.94 * a];
            let post_col = [0.018, 0.020, 0.024, 0.97 * a];
            let scale = (r / 180.0).clamp(0.55, 1.55);

            // Reticle first, strictly clipped inside the clear optical aperture.
            let line = |b: &mut HudBatch, a0: [f32; 2], a1: [f32; 2], thick: f32, col: [f32; 4]| {
                push_clipped_line(b, cx, cy, clip_r, a0, a1, thick, col);
            };
            let dot = |b: &mut HudBatch, p: [f32; 2], sz: f32, col: [f32; 4]| {
                if (p[0] - cx).hypot(p[1] - cy) <= clip_r - sz {
                    b.rect(p[0] - sz * 0.5, p[1] - sz * 0.5, sz, sz, col);
                }
            };

            match st.infantry_optic_id.as_str() {
                "optic_vortex_razor_6x" => {
                    // Vortex Razor HD Gen II JM-1 BDC 6x LPVO: crisp illuminated center dot + clean BDC hashmarks.
                    let post_in = r * 0.56;
                    let post_out = r * 1.02;
                    line(b, pt(rcx, rcy, -post_out, 0.0), pt(rcx, rcy, -post_in, 0.0), 3.0 * scale, post_col);
                    line(b, pt(rcx, rcy, post_in, 0.0), pt(rcx, rcy, post_out, 0.0), 3.0 * scale, post_col);
                    line(b, pt(rcx, rcy, 0.0, post_in), pt(rcx, rcy, 0.0, post_out), 3.0 * scale, post_col);
                    line(b, pt(rcx, rcy, -post_in, 0.0), pt(rcx, rcy, post_in, 0.0), 1.15, dark);
                    line(b, pt(rcx, rcy, 0.0, -r * 0.42), pt(rcx, rcy, 0.0, post_in), 1.15, dark);
                    for (step, half_w) in [(1.0_f32, 8.5), (2.1, 13.5), (3.4, 18.0), (4.9, 22.0)] {
                        let dy = step * 16.5 * scale;
                        let hw = half_w * scale;
                        line(b, pt(rcx, rcy, -hw, dy), pt(rcx, rcy, hw, dy), 1.35, dark);
                    }
                    dot(b, pt(rcx, rcy, 0.0, 0.0), 4.6 * scale, glow_col);
                    dot(b, pt(rcx, rcy, 0.0, 0.0), 2.5 * scale, ret_col);
                }
                "optic_pm2_8x" => {
                    // Schmidt & Bender PM II 8x sniper FFP mil-dot + BDC Christmas-tree reticle.
                    let mil = 18.0 * scale;
                    let post_in = r * 0.48;
                    let post_out = r * 1.02;
                    // Heavy outer duplex posts (L / R / Bottom) + medium top post.
                    line(b, pt(rcx, rcy, -post_out, 0.0), pt(rcx, rcy, -post_in, 0.0), 3.4 * scale, post_col);
                    line(b, pt(rcx, rcy, post_in, 0.0), pt(rcx, rcy, post_out, 0.0), 3.4 * scale, post_col);
                    line(b, pt(rcx, rcy, 0.0, post_in), pt(rcx, rcy, 0.0, post_out), 3.4 * scale, post_col);
                    line(b, pt(rcx, rcy, 0.0, -post_out), pt(rcx, rcy, 0.0, -post_in * 1.12), 2.4 * scale, post_col);
                    // Hair-thin central stadia crosshairs.
                    line(b, pt(rcx, rcy, -post_in, 0.0), pt(rcx, rcy, post_in, 0.0), 1.1, dark);
                    line(b, pt(rcx, rcy, 0.0, -post_in * 1.12), pt(rcx, rcy, 0.0, post_in), 1.1, dark);
                    // 0.5-mil & 1-mil ticks along horizontal and upper/lower vertical axes.
                    for i in 1..=8 {
                        let d = (i as f32) * 0.5 * mil;
                        let hlen = if i % 2 == 0 { 5.2 * scale } else { 2.8 * scale };
                        let th = if i % 2 == 0 { 1.3 } else { 1.0 };
                        line(b, pt(rcx, rcy, -d, -hlen), pt(rcx, rcy, -d, hlen), th, dark);
                        line(b, pt(rcx, rcy, d, -hlen), pt(rcx, rcy, d, hlen), th, dark);
                        line(b, pt(rcx, rcy, -hlen, d), pt(rcx, rcy, hlen, d), th, dark);
                        if i <= 6 {
                            line(b, pt(rcx, rcy, -hlen * 0.75, -d), pt(rcx, rcy, hlen * 0.75, -d), th, dark);
                        }
                    }
                    // Lower sniper windage hold Christmas-tree dots (1..4 mil drop).
                    for row in 1..=4 {
                        let dy = (row as f32) * mil;
                        for col_i in 1..=row {
                            let dx = (col_i as f32) * 0.5 * mil;
                            dot(b, pt(rcx, rcy, -dx, dy), 2.3 * scale, dark);
                            dot(b, pt(rcx, rcy, dx, dy), 2.3 * scale, dark);
                        }
                    }
                    // Illuminated precision central mil cross + glowing center dot.
                    let ic = 8.5 * scale;
                    line(b, pt(rcx, rcy, -ic, 0.0), pt(rcx, rcy, ic, 0.0), 1.6, ret_col);
                    line(b, pt(rcx, rcy, 0.0, -ic), pt(rcx, rcy, 0.0, ic), 1.6, ret_col);
                    dot(b, pt(rcx, rcy, 0.0, 0.0), 5.2 * scale, glow_col);
                    dot(b, pt(rcx, rcy, 0.0, 0.0), 2.4 * scale, ret_col);
                }
                "optic_pso1_4x" => {
                    // Soviet PSO-1 4x: horizontal mil stadia, 4 stacked chevrons, 1.7m rangefinder parabola.
                    let mil = 16.0 * scale;
                    let gap = 11.0 * scale;
                    line(b, pt(rcx, rcy, -r * 0.92, 0.0), pt(rcx, rcy, -gap, 0.0), 1.4, dark);
                    line(b, pt(rcx, rcy, gap, 0.0), pt(rcx, rcy, r * 0.92, 0.0), 1.4, dark);
                    line(b, pt(rcx, rcy, 0.0, 74.0 * scale), pt(rcx, rcy, 0.0, r * 0.94), 2.4 * scale, post_col);
                    for i in 1..=7 {
                        let d = gap + (i as f32) * mil * 0.72;
                        let hlen = if i % 2 == 0 { 6.0 * scale } else { 3.5 * scale };
                        line(b, pt(rcx, rcy, -d, 0.0), pt(rcx, rcy, -d, hlen), 1.2, dark);
                        line(b, pt(rcx, rcy, d, 0.0), pt(rcx, rcy, d, hlen), 1.2, dark);
                    }
                    // Primary illuminated chevron + 3 ballistic drop chevrons.
                    let ch_w = 6.5 * scale;
                    let ch_h = 6.0 * scale;
                    line(b, pt(rcx, rcy, -ch_w, ch_h), pt(rcx, rcy, 0.0, 0.0), 1.8, ret_col);
                    line(b, pt(rcx, rcy, 0.0, 0.0), pt(rcx, rcy, ch_w, ch_h), 1.8, ret_col);
                    dot(b, pt(rcx, rcy, 0.0, 0.0), 4.0 * scale, glow_col);
                    for dy in [21.0 * scale, 41.0 * scale, 61.0 * scale] {
                        let w2 = 5.2 * scale;
                        let h2 = 4.6 * scale;
                        line(b, pt(rcx, rcy, -w2, dy + h2), pt(rcx, rcy, 0.0, dy), 1.4, dark);
                        line(b, pt(rcx, rcy, 0.0, dy), pt(rcx, rcy, w2, dy + h2), 1.4, dark);
                    }
                    // Iconic bottom-left stadiametric rangefinder (1.7m base + curve).
                    let rf_x0 = -r * 0.56;
                    let rf_x1 = -r * 0.14;
                    let rf_y = r * 0.44;
                    line(b, pt(rcx, rcy, rf_x0, rf_y), pt(rcx, rcy, rf_x1, rf_y), 1.2, dark);
                    let mut prev = pt(rcx, rcy, rf_x0, rf_y - 34.0 * scale);
                    for step in 1..=8 {
                        let t = step as f32 / 8.0;
                        let lx = rf_x0 + (rf_x1 - rf_x0) * t;
                        let ly = rf_y - (34.0 * scale) / (1.0 + t * 3.2);
                        let cur = pt(rcx, rcy, lx, ly);
                        line(b, prev, cur, 1.2, dark);
                        prev = cur;
                    }
                }
                "optic_1p78_kashtan" => {
                    // Russian 1P78 Kashtan 2.8x: hanging inverted-T / chevron + side stadia.
                    let post_in = r * 0.42;
                    line(b, pt(rcx, rcy, -r * 0.96, 0.0), pt(rcx, rcy, -post_in, 0.0), 2.8 * scale, post_col);
                    line(b, pt(rcx, rcy, post_in, 0.0), pt(rcx, rcy, r * 0.96, 0.0), 2.8 * scale, post_col);
                    line(b, pt(rcx, rcy, -post_in, 0.0), pt(rcx, rcy, -12.0 * scale, 0.0), 1.3, dark);
                    line(b, pt(rcx, rcy, 12.0 * scale, 0.0), pt(rcx, rcy, post_in, 0.0), 1.3, dark);
                    line(b, pt(rcx, rcy, 0.0, 12.0 * scale), pt(rcx, rcy, 0.0, r * 0.94), 1.4, dark);
                    let cw = 6.8 * scale;
                    let ch = 6.2 * scale;
                    line(b, pt(rcx, rcy, -cw, ch), pt(rcx, rcy, 0.0, 0.0), 1.8, ret_col);
                    line(b, pt(rcx, rcy, 0.0, 0.0), pt(rcx, rcy, cw, ch), 1.8, ret_col);
                    for (idx, dy) in [24.0 * scale, 48.0 * scale, 74.0 * scale].into_iter().enumerate() {
                        let hw = (11.0 - idx as f32 * 2.5).max(4.0) * scale;
                        line(b, pt(rcx, rcy, -hw, dy), pt(rcx, rcy, hw, dy), 1.35, dark);
                    }
                }
                _ => {
                    // Trijicon ACOG TA31 4x (and fallback magnified optics): glowing chevron + BDC tree + bold posts.
                    let post_in = r * 0.44;
                    line(b, pt(rcx, rcy, -r * 0.98, 0.0), pt(rcx, rcy, -post_in, 0.0), 3.0 * scale, post_col);
                    line(b, pt(rcx, rcy, post_in, 0.0), pt(rcx, rcy, r * 0.98, 0.0), 3.0 * scale, post_col);
                    line(b, pt(rcx, rcy, -post_in, 0.0), pt(rcx, rcy, -13.0 * scale, 0.0), 1.3, dark);
                    line(b, pt(rcx, rcy, 13.0 * scale, 0.0), pt(rcx, rcy, post_in, 0.0), 1.3, dark);
                    line(b, pt(rcx, rcy, 0.0, 10.0 * scale), pt(rcx, rcy, 0.0, r * 0.92), 1.4, dark);
                    let cw = 7.0 * scale;
                    let ch = 6.5 * scale;
                    line(b, pt(rcx, rcy, -cw, ch), pt(rcx, rcy, 0.0, 0.0), 1.9, ret_col);
                    line(b, pt(rcx, rcy, 0.0, 0.0), pt(rcx, rcy, cw, ch), 1.9, ret_col);
                    dot(b, pt(rcx, rcy, 0.0, 0.0), 4.5 * scale, glow_col);
                    for (idx, dy) in [22.0 * scale, 42.0 * scale, 64.0 * scale, 88.0 * scale]
                        .into_iter()
                        .enumerate()
                    {
                        let hw = (12.0 - idx as f32 * 2.2).max(4.0) * scale;
                        line(b, pt(rcx, rcy, -hw, dy), pt(rcx, rcy, hw, dy), 1.35, dark);
                    }
                }
            }

            // Physical multi-layered 3D-shaded ocular housing bezel (seals the 3D ocular_rim cleanly).
            // 1. Deep matte-black inner optical baffle lip.
            b.annulus([cx, cy], r - 2.4, r * 1.048, [0.012, 0.014, 0.018, 0.98 * a]);
            // 2. Dark anodized gunmetal chamfer ring.
            b.annulus([cx, cy], r * 1.045, r * 1.092, [0.052, 0.058, 0.064, 0.96 * a]);
            // 3. Outer matte rubber eyecup flange.
            b.annulus([cx, cy], r * 1.089, r * 1.132, [0.018, 0.020, 0.024, 0.92 * a]);
            // 4. Directional bevel specular catchlight (upper-left) & underside shadow (lower-right).
            b.arc(
                cx,
                cy,
                r * 1.066,
                210.0,
                325.0,
                32,
                1.6,
                [0.24, 0.27, 0.30, 0.52 * a],
            );
            b.arc(
                cx,
                cy,
                r * 1.066,
                35.0,
                145.0,
                32,
                1.6,
                [0.008, 0.010, 0.012, 0.80 * a],
            );
            // 5. Delicate coated-glass inner edge glint (upper-left arc inside aperture).
            b.arc(
                cx,
                cy,
                r - 1.5,
                205.0,
                295.0,
                28,
                1.2,
                [0.34, 0.56, 0.58, 0.22 * a],
            );
        }
    }

    // 2. Top-left Original Java 3D Player Medical X-Ray (`03-java-original-player-xray.png`).
    // Shown strictly when injured/wounded/dressed/downed (hidden while healthy or during inspect).
    if !st.infantry_med_inspect_open
        && let Some(det) = st.infantry_medical_detailed.as_ref()
        && has_any_body_injury(det)
    {
        let gui_scale = (h / 360.0).clamp(1.5, 3.0);
        let holo_w = 62.0 * gui_scale;
        let holo_h = 88.0 * gui_scale;
        let x0 = (6.0 * gui_scale).max(10.0);
        let y0 = (6.0 * gui_scale).max(10.0);

        if med_pip_active {
            b.push_quad(
                x0,
                y0,
                x0 + holo_w,
                y0 + holo_h,
                [0.0, 0.0],
                [1.0, 1.0],
                [1.0, 1.0, 1.0, 1.0],
                5.0,
            );
        }

        // Original Java `med_icons.png` priority icon grid (2 columns × up to 4 rows, 10x10 GUI px).
        let mut has_heavy = false;
        let mut has_light = false;
        let mut has_frac = false;
        let mut has_shrap = false;
        let mut has_burn = false;
        let mut has_dress = false;
        for z in &det.zones {
            if z.dressings_mask != 0 {
                has_dress = true;
            }
            for wnd in &z.wounds {
                match wnd.kind {
                    0 => has_light = true,
                    1 => has_heavy = true,
                    2 => has_frac = true,
                    3 => has_shrap = true,
                    4 => has_burn = true,
                    _ => {}
                }
            }
        }
        let mut icon_indices: Vec<usize> = Vec::with_capacity(8);
        let candidates = [
            (has_heavy, 1usize),
            (has_light, 0),
            (has_frac, 2),
            (has_shrap, 3),
            (has_burn, 4),
            (det.effective_pain_01 >= 0.15, 5),
            (det.painkiller_s > 0.1, 6),
            (det.adrenaline_s > 0.1, 7),
            (det.nausea_01 >= 0.15, 8),
            (has_dress, 9),
        ];
        for (active, idx) in candidates {
            if active && icon_indices.len() < 8 {
                icon_indices.push(idx);
            }
        }
        let icon_sz = 10.0 * gui_scale;
        let icon_step = 12.0 * gui_scale;
        let ix_base = x0 + holo_w + 2.0 * gui_scale;
        for (i, sprite_idx) in icon_indices.iter().enumerate() {
            let ix = ix_base + (i % 2) as f32 * icon_step;
            let iy = y0 + 6.0 * gui_scale + (i / 2) as f32 * icon_step;
            let u0 = (*sprite_idx as f32) / 10.0;
            let u1 = ((*sprite_idx + 1) as f32) / 10.0;
            b.push_quad(
                ix,
                iy,
                ix + icon_sz,
                iy + icon_sz,
                [u0, 0.0],
                [u1, 1.0],
                [1.0, 1.0, 1.0, 1.0],
                6.0,
            );
        }

        if det.life_state != LifeStateKind::Alive {
            let title = if det.life_state == LifeStateKind::Downed {
                "НОКАУТ — ТРЕБУЕТСЯ ПОМОЩЬ"
            } else {
                "ПОГИБ  [ENTER] ВОЗРОДИТЬСЯ"
            };
            let sub = format!("КРОВОПОТЕРЯ: {:.1} С", det.bleedout_s.max(0.0));
            let bw = 320.0;
            let bh = 46.0;
            b.rect(cx - bw * 0.5, cy - 96.0, bw, bh, [0.18, 0.03, 0.03, 0.84]);
            b.rect_outline(
                cx - bw * 0.5,
                cy - 96.0,
                bw,
                bh,
                1.6,
                [0.92, 0.26, 0.26, 0.96],
            );
            b.text_centered(cx, cy - 88.0, 1.5, title, [1.0, 0.88, 0.86, 1.0]);
            if det.life_state == LifeStateKind::Downed {
                b.text_centered(cx, cy - 68.0, 1.35, &sub, [1.0, 0.56, 0.42, 1.0]);
            }
        }
    } else if !st.infantry_med_inspect_open
        && let Some(med) = st.infantry_medical.as_ref()
        && medical_state_should_show_hud(med)
        && med.life_state != LifeStateKind::Alive
    {
        let banner = if med.life_state == LifeStateKind::Downed {
            format!("НОКАУТ — КРОВОПОТЕРЯ {:.1} С", med.bleedout_s.max(0.0))
        } else {
            "ПОГИБ  [ENTER] ВОЗРОДИТЬСЯ".to_owned()
        };
        let bw = banner.chars().count() as f32 * 12.0 + 30.0;
        b.rect(cx - bw * 0.5, 42.0, bw, 32.0, [0.22, 0.03, 0.03, 0.88]);
        b.rect_outline(cx - bw * 0.5, 42.0, bw, 32.0, 1.8, [1.0, 0.22, 0.18, 0.95]);
        b.text_centered(cx, 50.0, 1.8, &banner, [1.0, 0.88, 0.85, 1.0]);
    }

    let panel_top = foot_panel::draw(b, st, w, h);
    let toast_y = (panel_top - 34.).min(h - 74.);

    // 2a. Unified 3D-anchored WorldCallout for launchers, landed UAVs, EW jammers, MLRS doors & tank hatches.
    if !has_blocking_callout_modal(st) {
        let active_callout = resolve_infantry_world_callout(st);
        let callout_slice: &[WorldCallout] =
            active_callout.as_ref().map_or(&[], std::slice::from_ref);
        draw_world_callouts(
            b,
            callout_slice,
            callout_anim,
            st.frame_dt,
            clip_from_rel,
            cam_sec,
            w,
            h,
        );
        if st.player_connected
            && !st.is_spectator
            && st.modal_hotbar.is_none()
            && let Some(badge) = st.infantry_mag_check
        {
            // Read after the model pass so the label follows the current frame.
            if let Some((sockets, id, time)) = &st.mag_world {
                if let Some(anchor) = sockets.check_anchor(*id, *time).and_then(|pin| {
                    project_world_callout(pin.to_array(), clip_from_rel, cam_sec, w, h)
                }) {
                    badge.draw(b, w, h, Some(anchor));
                }
            } else {
                let anchors = super::viewmodel_pass::latest_customize_rail_anchors();
                let slot = sector0_weapons::AttachSlotKind::Mag.index();
                badge.draw(b, w, h, anchors.get(slot).copied().flatten());
            }
        }
    } else if let Some(anim) = callout_anim {
        anim.update(None, st.frame_dt);
    }

    // Keep progress visible when the inspection panel is closed.
    let zone_names = [
        "ГОЛОВА",
        "ГРУДЬ",
        "ЖИВОТ",
        "ЛЕВАЯ РУКА",
        "ПРАВАЯ РУКА",
        "ЛЕВАЯ НОГА",
        "ПРАВАЯ НОГА",
    ];
    if let Some((zone, progress, alpha)) = st
        .infantry_med_motion
        .filter(|_| !st.infantry_med_inspect_open)
    {
        let visible_toast_count = st
            .infantry_toasts
            .iter()
            .filter(|t| t.remaining_s > 0.01)
            .count()
            .min(3) as u8;
        let occupied = visible_toast_count + u8::from(st.infantry_mounted_ads);
        let y = (toast_y - 32. * f32::from(occupied)).max(0.);
        b.rect(cx - 74., y, 148., 24., [0.035, 0.048, 0.043, 0.76 * alpha]);
        b.rect(
            cx - 74.,
            y + 21.,
            148. * progress.clamp(0., 1.),
            3.,
            [0.74, 0.83, 0.60, alpha],
        );
        let text = zone_names.get(zone).copied().unwrap_or("ПОМОЩЬ");
        if st.infantry_med_preparing {
            b.rect(cx - 74., y, 3., 20., [0.94, 0.78, 0.41, alpha]);
            b.text_centered(cx, y + 4., 1.6, text, [1., 0.88, 0.59, alpha]);
            b.text_centered(
                cx,
                y - 14.,
                1.22,
                "ОТПУСТИТЕ ПКМ ДЛЯ ОТМЕНЫ",
                [0.98, 0.97, 0.89, alpha],
            );
        } else {
            b.text_centered(cx, y + 5., 1.24, text, [0.95, 0.94, 0.84, alpha]);
        }
    }
    if st.infantry_med_inspect_open {
        draw_med_inspect_modal(b, st, w, h, med_pip_active);
    }

    // 2b. Java-parity Syringe Dose Dialer card when holding adrenaline/morphine syringe.
    if st.infantry_med_motion.is_none()
        && let Some(ref syr_id) = st.infantry_syringe_id
    {
        let is_morphine = syr_id == "morphine_syringe";
        let title = if is_morphine {
            "ШПРИЦ · МОРФИН"
        } else {
            "ШПРИЦ · АДРЕНАЛИН"
        };
        let dose_u = st.infantry_syringe_dose.clamp(25, 100);
        let dose_ml = f32::from(dose_u) * 0.01;
        let cur_tox = st
            .infantry_medical_detailed
            .as_ref()
            .map_or(0.0, |m| m.toxicity_01);
        let delta_tox = dose_ml * if is_morphine { 0.36 } else { 0.28 };
        let proj_tox = (cur_tox + delta_tox).clamp(0.0, 1.5);
        let pw = 292.0;
        let ph = 114.0;
        let x0 = (w - pw - 22.0).max(16.0);
        let y0 = (h - ph - 98.0).max(16.0);
        b.chamfered_panel(x0, y0, pw, ph, 6.0, OLIVE_BG, OLIVE_BORDER, 1.4);
        b.text(x0 + 12.0, y0 + 10.0, 1.35, title, CREAM_TEXT);
        let dose_txt = format!("{dose_ml:.2} МЛ");
        b.text(x0 + pw - 86.0, y0 + 10.0, 1.45, &dose_txt, [0.96, 0.86, 0.45, 1.0]);

        // 4 graduated Java dose buttons (`0.25 / 0.50 / 0.75 / 1.00 ml`).
        let pill_w = 62.0;
        let pill_gap = 6.0;
        for (idx, step) in [25u8, 50, 75, 100].into_iter().enumerate() {
            let px = x0 + 12.0 + idx as f32 * (pill_w + pill_gap);
            let py = y0 + 34.0;
            let active = dose_u == step;
            let fill = if active {
                [0.34, 0.44, 0.26, 0.96]
            } else {
                [0.12, 0.15, 0.13, 0.85]
            };
            let border = if active {
                [0.84, 0.92, 0.56, 1.0]
            } else {
                OLIVE_BORDER
            };
            b.chamfered_panel(px, py, pill_w, 22.0, 3.0, fill, border, 1.0);
            let lbl = format!("{:.2}", f32::from(step) * 0.01);
            b.text_centered(
                px + pill_w * 0.5,
                py + 5.0,
                1.2,
                &lbl,
                if active { CREAM_TEXT } else { CREAM_MUTED },
            );
        }

        // Projected toxicity warning bar (Java threshold >= 0.78).
        let tox_col = if proj_tox >= 0.78 {
            [1.0, 0.30, 0.24, 1.0]
        } else if proj_tox >= 0.52 {
            [1.0, 0.74, 0.26, 1.0]
        } else {
            [0.64, 0.90, 0.68, 0.95]
        };
        let tox_lbl = if proj_tox >= 0.78 {
            format!("ТОКСИЧНОСТЬ: {:.0}%  ПЕРЕДОЗИРОВКА!", proj_tox * 100.0)
        } else {
            format!(
                "ТОКСИЧНОСТЬ: +{:.0}% -> {:.0}%",
                delta_tox * 100.0,
                proj_tox * 100.0
            )
        };
        b.text(x0 + 12.0, y0 + 64.0, 1.15, &tox_lbl, tox_col);
        b.rect(x0 + 12.0, y0 + 82.0, pw - 24.0, 4.0, [0.10, 0.12, 0.10, 0.9]);
        b.rect(
            x0 + 12.0,
            y0 + 82.0,
            (pw - 24.0) * proj_tox.clamp(0.0, 1.0),
            4.0,
            tox_col,
        );
        b.text(
            x0 + 12.0,
            y0 + 93.0,
            1.02,
            "[←/→] или [[/]] ОТМЕРИТЬ   ·   [ПКМ] ВКОЛОТЬ",
            CREAM_MUTED,
        );
    }

    // 3. `[ УПОР ]` frosted pill when weapon is stabilized on cover & ADS, floating above toasts.
    let visible_toasts: Vec<&crate::infantry::state::DiegeticToast> = st
        .infantry_toasts
        .iter()
        .rev()
        .filter(|t| t.remaining_s > 0.01)
        .take(3)
        .collect();
    let toast_s = (h / 720.0).clamp(0.78, 1.75);
    let toast_h = (28.0 * toast_s).clamp(20.0, 44.0);
    let toast_gap = (5.0 * toast_s).round().max(3.0);
    let toast_step = toast_h + toast_gap;

    if !st.infantry_med_inspect_open && st.infantry_mounted_ads {
        let txt = "[ УПОР ]";
        let mh = (22.0 * toast_s).clamp(16.0, 34.0);
        let pref_sc = (1.35 * toast_s).clamp(0.95, 2.2);
        let mw = (txt.chars().count() as f32 * 6.0 * pref_sc + 22.0 * toast_s)
            .min((w - 16.0).max(48.0));
        let mount_y = if !visible_toasts.is_empty() {
            toast_y - (visible_toasts.len() as f32) * toast_step - 2.0 * toast_s
        } else {
            toast_y
        }
        .clamp(8.0, (h - mh - 8.0).max(8.0));
        let mount_x = (cx - mw * 0.5).clamp(8.0, (w - mw - 8.0).max(8.0));
        b.ui_panel(
            mount_x,
            mount_y,
            mw,
            mh,
            -(4.0 * toast_s),
            [0.082, 0.102, 0.070, 0.84],
            [0.88, 0.90, 0.72, 0.94],
            true,
            w,
            h,
        );
        let fit_sc = fit_text_scale(txt, pref_sc, mw - 8.0 * toast_s, mh - 4.0 * toast_s);
        b.text_shadow_centered(
            mount_x + mw * 0.5,
            mount_y + (mh - 7.0 * fit_sc) * 0.5,
            fit_sc,
            txt,
            CREAM_TEXT,
        );
    }

    // 4. Stacked frosted Russian toast cards (up to 3, slide-in 140ms, fade-out 260ms, repeat pill + pulse).
    draw_diegetic_toasts(b, &st.infantry_toasts, toast_y, w, h);
}

#[derive(Clone, Copy, Debug)]
struct MagCheckBadge {
    count: u8,
    capacity: u8,
    alpha: f32,
}

impl MagCheckBadge {
    fn new(elapsed: Option<f32>, count: u8, capacity: u8) -> Option<Self> {
        let alpha = crate::infantry::mag_inspect::label_alpha(elapsed);
        (capacity > 0 && alpha > 0.).then_some(Self {
            count,
            capacity,
            alpha,
        })
    }

    fn draw(self, b: &mut HudBatch, w: f32, h: f32, anchor: Option<[f32; 2]>) {
        let label = format!("{}/{}", self.count, self.capacity);
        let scale = (h / 1080.).clamp(0.75, 2.);
        let font = 2.4 * scale;
        let stroke = scale.round().max(1.);
        let text_w = (label.len() as f32 * 6. - 1.) * font + stroke;
        let width = (text_w + 24. * scale).round();
        let height = (42. * scale).round();
        let (x, y) = anchor
            .filter(|[x, y]| x.is_finite() && y.is_finite())
            .map_or((w * 0.5 + h * 0.07, h * 0.56), |[x, y]| {
                (x, y - 36. * scale)
            });
        let left = (x - width * 0.5)
            .round()
            .clamp(4., (w - width - 4.).max(4.));
        let top = (y - height * 0.5)
            .round()
            .clamp(4., (h - height - 4.).max(4.));
        let ink = [0.894, 0.376, 0.153, self.alpha];
        b.rect(
            left,
            top,
            width,
            height,
            [0.02, 0.02, 0.025, 0.58 * self.alpha],
        );
        b.rect_outline(
            left,
            top,
            width,
            height,
            stroke,
            [ink[0], ink[1], ink[2], 0.4 * self.alpha],
        );
        // Thicken the bitmap glyphs by one physical pixel at 1080p.
        let x = left + (width - text_w) * 0.5;
        let y = top + (height - 7. * font) * 0.5;
        b.text_shadow(x, y, font, &label, ink);
        b.text(x + stroke, y, font, &label, ink);
    }
}

fn draw_diegetic_toasts(
    b: &mut HudBatch,
    toasts: &[crate::infantry::state::DiegeticToast],
    toast_y: f32,
    w: f32,
    h: f32,
) {
    let cx = w * 0.5;
    let visible_toasts: Vec<&crate::infantry::state::DiegeticToast> = toasts
        .iter()
        .rev()
        .filter(|t| t.remaining_s > 0.01)
        .take(3)
        .collect();
    if visible_toasts.is_empty() {
        return;
    }
    let toast_s = (h / 720.0).clamp(0.78, 1.75);
    let toast_h = (28.0 * toast_s).clamp(20.0, 44.0);
    let toast_gap = (5.0 * toast_s).round().max(3.0);
    let toast_step = toast_h + toast_gap;

    for (idx, toast) in visible_toasts.iter().enumerate() {
        let exit_alpha = (toast.remaining_s / 0.26).clamp(0.0, 1.0);
        if exit_alpha <= 0.01 {
            continue;
        }
        let enter_t = (toast.age_s / 0.14).clamp(0.0, 1.0);
        let enter_ease = 1.0 - (1.0 - enter_t).powi(3);
        let alpha = (0.35 + 0.65 * enter_ease) * exit_alpha;
        let pulse = toast.pulse_t.clamp(0.0, 1.0);
        let shake_x = if pulse > 0.01 {
            (pulse * std::f32::consts::TAU * 2.0).sin() * 3.5 * toast_s * pulse
        } else {
            0.0
        };
        let slide_x = (1.0 - enter_ease) * 14.0 * toast_s;
        let slide_y = (1.0 - enter_ease) * 6.0 * toast_s;

        let sev = match toast.kind {
            ToastKind::Info => [0.46, 0.78, 0.92, alpha],
            ToastKind::Mode => [0.96, 0.76, 0.28, alpha],
            ToastKind::Warning => [0.98, 0.56, 0.20, alpha],
            ToastKind::Danger => [0.98, 0.28, 0.24, alpha],
        };
        let has_icon = toast.icon != ToastIcon::None;
        let icon_slot = if has_icon { 16.0 * toast_s } else { 0.0 };
        let rep_txt = (toast.repeat_count > 1).then(|| format!("×{}", toast.repeat_count));
        let rep_scale = (1.12 * toast_s * (1.0 + 0.08 * pulse)).clamp(0.85, 2.0);
        let rep_w = rep_txt.as_deref().map_or(0.0, |rt| {
            (rt.chars().count() as f32 * 6.0 * rep_scale + 12.0 * toast_s).max(24.0 * toast_s)
        });
        let text_sc = (1.42 * toast_s).clamp(0.95, 2.2);
        let text_w = toast.text.chars().count() as f32 * 6.0 * text_sc;
        let pad_l = 12.0 * toast_s + if has_icon { icon_slot + 5.0 * toast_s } else { 0.0 };
        let pad_r = 10.0 * toast_s + if rep_w > 0.0 { rep_w + 6.0 * toast_s } else { 0.0 };
        let tw = (pad_l + text_w + pad_r)
            .max(118.0 * toast_s)
            .min((w - 16.0).max(56.0));
        let x0 = (cx - tw * 0.5 + slide_x + shake_x).clamp(8.0, (w - tw - 8.0).max(8.0));
        let y0 = (toast_y - idx as f32 * toast_step + slide_y)
            .clamp(8.0, (h - toast_h - 8.0).max(8.0));

        b.ui_panel(
            x0,
            y0,
            tw,
            toast_h,
            -(4.5 * toast_s),
            [0.068, 0.084, 0.060, 0.82 * alpha],
            [sev[0], sev[1], sev[2], (0.68 + 0.28 * pulse).min(1.0) * alpha],
            true,
            w,
            h,
        );
        // Colored left severity accent bar.
        let bar_w = (3.5 * toast_s).clamp(2.5, 5.0);
        let bar_inset = (2.5 * toast_s).min(toast_h * 0.2);
        b.rect(
            x0 + 1.5,
            y0 + bar_inset,
            bar_w,
            (toast_h - bar_inset * 2.0).max(2.0),
            sev,
        );
        if has_icon {
            draw_toast_icon(
                b,
                toast.icon,
                x0 + 8.0 * toast_s + icon_slot * 0.5,
                y0 + toast_h * 0.5,
                (icon_slot * 0.44).max(3.5),
                sev,
            );
        }
        let avail_tw = (tw - pad_l - pad_r).max(12.0);
        let fit_sc = fit_text_scale(&toast.text, text_sc, avail_tw, toast_h - 6.0 * toast_s);
        let text_x = if has_icon || rep_w > 0.0 {
            x0 + pad_l
        } else {
            let rendered_w = toast.text.chars().count() as f32 * 6.0 * fit_sc;
            x0 + (tw - rendered_w) * 0.5
        };
        b.text_shadow(
            text_x,
            y0 + (toast_h - 7.0 * fit_sc) * 0.5,
            fit_sc,
            &toast.text,
            [CREAM_TEXT[0], CREAM_TEXT[1], CREAM_TEXT[2], alpha],
        );
        if let Some(ref rt) = rep_txt {
            let pop_h = (toast_h - 8.0 * toast_s).clamp(12.0, toast_h - 4.0)
                * (1.0 + 0.06 * pulse);
            let ph_clamped = pop_h.min(toast_h - 2.0);
            let rx = (x0 + tw - rep_w - 6.0 * toast_s).max(x0 + pad_l);
            let ry = y0 + (toast_h - ph_clamped) * 0.5;
            let pr = (ph_clamped * 0.35).min(5.0);
            b.sdf_rect_grad(
                rx,
                ry,
                rep_w,
                ph_clamped,
                pr,
                [
                    sev[0] * (0.28 + 0.22 * pulse),
                    sev[1] * (0.28 + 0.22 * pulse),
                    sev[2] * (0.28 + 0.22 * pulse),
                    0.92 * alpha,
                ],
                [sev[0] * 0.18, sev[1] * 0.18, sev[2] * 0.18, 0.94 * alpha],
            );
            b.sdf_border(rx, ry, rep_w, ph_clamped, pr, 1.0, sev);
            let r_fit = fit_text_scale(rt, rep_scale, rep_w - 4.0, ph_clamped - 2.0);
            b.text_shadow_centered(
                rx + rep_w * 0.5,
                ry + (ph_clamped - 7.0 * r_fit) * 0.5,
                r_fit,
                rt,
                [1.0, 0.98, 0.92, alpha],
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_vehicle_hud_2d(
    mut commands: Commands,
    view: ViewQuery<&ViewTarget>,
    extracted: Res<ExtractedHudRes>,
    viewmodel: Option<Res<super::viewmodel_pass::ExtractedViewmodelRes>>,
    frame_view: Option<Res<FrameView>>,
    xray_pip: Option<Res<XRayPipTargets>>,
    geometry: Option<Res<super::geo_gbuffer::ExtractedGeoFrame>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipe_opt: Option<ResMut<Hud2dPipeline>>,
    mut callout_anim: Local<WorldCalloutAnimator>,
    mut details: super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    let live_scope = viewmodel.as_deref().map(|vm| vm.1);
    let has_infantry_hud = (extracted.0.player_connected && !extracted.0.is_spectator)
        || !extracted.0.infantry_toasts.is_empty()
        || extracted.0.infantry_mounted_ads
        || extracted.0.infantry_med_inspect_open
        || extracted.0.modal_hotbar.is_some()
        || (extracted.0.infantry_ads_progress > 0.64 && !extracted.0.infantry_optic_id.is_empty())
        || live_scope.is_some_and(|l| l.active && l.ads_alpha > 0.01)
        || extracted
            .0
            .infantry_medical_detailed
            .as_ref()
            .is_some_and(has_any_body_injury)
        || extracted
            .0
            .infantry_medical
            .as_ref()
            .is_some_and(medical_state_should_show_hud);
    let has_tactical = extracted.0.tactical.has_any_overlay();
    let has_world_callout = extracted.0.nearest_vehicle_callout.is_some()
        || extracted.0.cab_aim.is_some_and(|c| c.aimed)
        || extracted.0.aimed_ew_jammer.is_some()
        || extracted.0.tactical.aimed_launcher.is_some()
        || extracted.0.tactical.aimed_landed_uav.is_some()
        || callout_anim.active().is_some();
    if extracted.0.menu_overlay.is_none()
        && extracted.0.seated_vehicle.is_none()
        && extracted.0.latest_xray_hit.is_none()
        && !has_infantry_hud
        && !has_tactical
        && !has_world_callout
    {
        return;
    }
    let target = view.into_inner();
    let format = target.main_texture_format();
    let size = target.main_texture().size();
    let w = size.width.max(1) as f32;
    let h = size.height.max(1) as f32;

    let wgpu_dev = device.wgpu_device();
    let wgpu_queue: &wgpu::Queue = &queue;
    if pipe_opt.as_ref().is_none_or(|p| p.format != format) {
        commands.insert_resource(create_hud_pipeline(wgpu_dev, wgpu_queue, format));
        return;
    }
    let Some(mut pipe) = pipe_opt else {
        return;
    };
    let pipe = &mut *pipe;

    let (clip_from_rel, cam_sec) = match frame_view.as_deref() {
        Some(fv) => (
            Some(Mat4::from_cols_array(
                &fv.clip_from_relative.to_cols_array(),
            )),
            [
                fv.camera_section.x,
                fv.camera_section.y,
                fv.camera_section.z,
            ],
        ),
        None => (None, [0, 0, 0]),
    };

    let own_pip_active = xray_pip.as_deref().is_some_and(|p| p.own_active);
    let hit_pip_active = xray_pip.as_deref().is_some_and(|p| p.hit_active);
    let med_pip_active = xray_pip.as_deref().is_some_and(|p| p.med_active);
    let (mut verts, aperture_u) = build_vehicle_hud_vertices_with_scope(
        &extracted.0,
        w,
        h,
        clip_from_rel,
        cam_sec,
        own_pip_active,
        hit_pip_active,
        med_pip_active,
        live_scope,
        Some(&mut *callout_anim),
    );
    if let Some(probe) = geometry.as_deref().and_then(|geo| geo.probe.as_ref()) {
        let mut batch = HudBatch { verts };
        probe.draw(&mut batch, w, h);
        verts = batch.verts;
    }
    if verts.is_empty() {
        return;
    }

    let u = HudUniforms {
        viewport: [w, h, 1.0 / w, 1.0 / h],
        aperture: aperture_u,
    };
    wgpu_queue.write_buffer(&pipe.uniform_buf, 0, bytemuck::bytes_of(&u));
    wgpu_queue.write_buffer(&pipe.vb, 0, bytemuck::cast_slice(&verts));

    let needs_blur = verts.iter().any(|v| v.mode > 13.5);
    if needs_blur {
        let bw = (size.width / 4).max(1);
        let bh = (size.height / 4).max(1);
        if pipe.blur_size != [bw, bh] || pipe.ui_blur_a.is_none() || pipe.ui_blur_b.is_none() {
            let mk_blur_tex = |label: &str| {
                let tex = wgpu_dev.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: bw,
                        height: bh,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: UI_BLUR_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
                let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
                (tex, view)
            };
            pipe.ui_blur_a = Some(mk_blur_tex("sector0_ui_blur_a"));
            pipe.ui_blur_b = Some(mk_blur_tex("sector0_ui_blur_b"));
            pipe.blur_size = [bw, bh];
        }
        if let (Some((_, view_a)), Some((_, view_b))) = (&pipe.ui_blur_a, &pipe.ui_blur_b) {
            let u_down: [f32; 4] = [1.0 / w, 1.0 / h, 0.0, 1.75];
            let u_up: [f32; 4] = [1.0 / bw as f32, 1.0 / bh as f32, 0.0, 1.45];
            wgpu_queue.write_buffer(&pipe.blur_u_buf_a, 0, bytemuck::bytes_of(&u_down));
            wgpu_queue.write_buffer(&pipe.blur_u_buf_b, 0, bytemuck::bytes_of(&u_up));

            let bg_a = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sector0_hud_blur_bg_a"),
                layout: &pipe.blur_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(target.main_texture_view()),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&pipe.pip_sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: pipe.blur_u_buf_a.as_entire_binding(),
                    },
                ],
            });
            let bg_b = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sector0_hud_blur_bg_b"),
                layout: &pipe.blur_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(view_a),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&pipe.pip_sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: pipe.blur_u_buf_b.as_entire_binding(),
                    },
                ],
            });
            {
                let mut blur_pass_a =
                    ctx.command_encoder()
                        .begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("sector0_hud_ui_blur_a"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: view_a,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            depth_stencil_attachment: None,
                            timestamp_writes: None,
                            occlusion_query_set: None,
                            multiview_mask: None,
                        });
                blur_pass_a.set_pipeline(&pipe.blur_down_pipe);
                blur_pass_a.set_bind_group(0, &bg_a, &[]);
                blur_pass_a.draw(0..3, 0..1);
            }
            {
                let mut blur_pass_b =
                    ctx.command_encoder()
                        .begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("sector0_hud_ui_blur_b"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: view_b,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            depth_stencil_attachment: None,
                            timestamp_writes: None,
                            occlusion_query_set: None,
                            multiview_mask: None,
                        });
                blur_pass_b.set_pipeline(&pipe.blur_up_pipe);
                blur_pass_b.set_bind_group(0, &bg_b, &[]);
                blur_pass_b.draw(0..3, 0..1);
            }
        }
    }

    let own_view = xray_pip
        .as_deref()
        .map(|p| &p.own_view)
        .unwrap_or(&pipe.empty_pip_view);
    let hit_view = xray_pip
        .as_deref()
        .map(|p| &p.hit_view)
        .unwrap_or(&pipe.empty_pip_view);
    let med_view = xray_pip
        .as_deref()
        .map(|p| &p.med_view)
        .unwrap_or(&pipe.empty_pip_view);
    let blur_view = if needs_blur {
        pipe.ui_blur_b
            .as_ref()
            .map_or(&pipe.empty_pip_view, |(_, v)| v)
    } else {
        &pipe.empty_pip_view
    };

    let bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_hud_2d_bg"),
        layout: &pipe.bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: pipe.uniform_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&pipe.font_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&pipe.sampler),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(own_view),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(hit_view),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::Sampler(&pipe.pip_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::TextureView(med_view),
            },
            wgpu::BindGroupEntry {
                binding: 7,
                resource: wgpu::BindingResource::TextureView(&pipe.med_icons_view),
            },
            wgpu::BindGroupEntry {
                binding: 8,
                resource: wgpu::BindingResource::TextureView(&pipe.title_view),
            },
            wgpu::BindGroupEntry {
                binding: 9,
                resource: wgpu::BindingResource::TextureView(&pipe.item_icons_view),
            },
            wgpu::BindGroupEntry {
                binding: 10,
                resource: wgpu::BindingResource::TextureView(blur_view),
            },
        ],
    });

    let gpu_time = details.begin(wgpu_dev, "hud_2d");
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_vehicle_hud_2d"),
            color_attachments: &[Some(target.get_color_attachment())],
            depth_stencil_attachment: None,
            timestamp_writes: gpu_time.as_ref().map(|sample| sample.writes()),
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(&pipe.pipeline);
    pass.set_bind_group(0, &bg, &[]);
    pass.set_vertex_buffer(
        0,
        pipe.vb
            .slice(0..(verts.len() * std::mem::size_of::<HudVertex>()) as u64),
    );
    pass.draw(0..verts.len() as u32, 0..1);
    drop(pass);
    if let Some(sample) = gpu_time {
        sample.finish(ctx.command_encoder());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_builds_non_empty_finite_vertices_for_3p_and_1p_optics() {
        let mut st = ExtractedHudState {
            seated_vehicle: Some(ClientVehicleRecord {
                vehicle_id: 1,
                spec_id: "m1a2_sepv3_abrams".to_owned(),
                lrf_distance_m: Some(850.0),
                reload_progress: 0.65,
                smoke_charges: 4,
                fpe_charges: 2,
                ..ClientVehicleRecord::default()
            }),
            seated_seat_id: "driver_main".to_owned(),
            ..ExtractedHudState::default()
        };

        let (v3p, _) =
            build_vehicle_hud_vertices(&st, 1280.0, 720.0, None, [0, 0, 0], true, false, false);
        assert!(v3p.len() > 200);
        assert!(
            v3p.iter()
                .all(|v| v.pos_px[0].is_finite() && v.pos_px[1].is_finite())
        );

        st.first_person_optics = true;
        st.sensor_mode = OpticsMode::FlirWhiteHot;
        st.zoom_factor = 4.0;
        st.active_fov_deg = 17.5;
        let (v1p, ap) =
            build_vehicle_hud_vertices(&st, 1280.0, 720.0, None, [0, 0, 0], true, false, false);
        assert!(v1p.len() > 300);
        assert!(ap[2] > 200.0);
        assert!(ap[3] > 0.0);
    }

    #[test]
    fn font_atlas_has_nonzero_pixels_for_ascii_cyrillic_and_degree() {
        let atlas = build_font_atlas_bytes();
        assert_eq!(atlas.len(), ATLAS_W * ATLAS_H);
        assert!(atlas.iter().filter(|&&b| b == 255).count() > 600);
        for ch in [
            'П', 'я', 'Ё', '°', ',', '·', '←', '→', '<', '>', '«', '»', '?', '×', '∅',
        ] {
            let code = glyph_index(ch).expect("glyph mapped");
            let ox = (code % FONT_COLS) * CELL_W;
            let oy = (code / FONT_COLS) * CELL_H;
            let atlas_ref = &atlas;
            let lit = (0..7)
                .flat_map(|y| (0..5).map(move |x| atlas_ref[(oy + y) * ATLAS_W + (ox + x)]))
                .filter(|&b| b == 255)
                .count();
            assert!(lit > 0, "glyph {ch:?} (slot {code}) has no lit pixels");
        }
    }

    #[test]
    fn treatment_preview_uses_server_ticks_and_status_fits_the_row() {
        for duration in [24, 73, 100] {
            assert!(preparing(7.5 / f32::from(duration), duration));
            assert!(!preparing(8.5 / f32::from(duration), duration));
        }
        assert_eq!(injury_label([1, 0, 3], 0), "СИЛ. КРОВЬ +2");
        assert_eq!(injury_label([2, 0], 0), "КРОВОТЕЧ. +1");
        assert_eq!(injury_label([2], 0), "ПЕРЕЛОМ");
        assert_eq!(injury_label([], 0), "");
        assert_eq!(injury_label([], 1), "ПЛАСТЫРЬ");
        assert!(injury_label([7; 255], 0).chars().count() <= 15);
    }

    #[test]
    fn treatment_chip_keeps_the_character_clear_and_leaves_room_for_toasts() {
        for alpha in [0., 0.5, 1.] {
            let mut foot = hotbar::FootHud::visible();
            foot.alpha = alpha;
            let mut state = ExtractedHudState {
                foot: Some(foot),
                player_connected: true,
                infantry_med_motion: Some((6, 0.54, 1.)),
                ..Default::default()
            };
            let top = |st: &ExtractedHudState| {
                let (vertices, _) =
                    build_vehicle_hud_vertices(st, 1280., 720., None, [0; 3], false, false, false);
                vertices
                    .iter()
                    .filter(|v| v.color == [0.035, 0.048, 0.043, 0.76])
                    .map(|v| v.pos_px[1])
                    .reduce(f32::min)
                    .expect("progress panel")
            };
            let y = top(&state);
            assert!(y > 0.67 * 720. && y + 24. < 695., "{y}");
            let mut inf = InfantryControlState::default();
            inf.show_toast("status", [1.; 4]);
            state.infantry_toasts = inf.toasts;
            assert!(top(&state) + 28. <= y);
        }
    }

    #[test]
    fn inspect_fits_the_original_xray_and_preempts_boarding() {
        let mut st = ExtractedHudState {
            player_connected: true,
            infantry_med_inspect_open: true,
            ..default()
        };
        for (w, h) in [(320., 240.), (640., 360.), (1280., 720.), (2520., 1080.)] {
            let draw = |st: &ExtractedHudState| {
                build_vehicle_hud_vertices(st, w, h, None, [0; 3], false, false, true).0
            };
            let vertices = draw(&st);
            assert_eq!(vertices.iter().filter(|v| v.mode == 5.).count(), 6);
            assert!(
                vertices
                    .iter()
                    .all(|v| (0.0..=w).contains(&v.pos_px[0]) && (0.0..=h).contains(&v.pos_px[1]))
            );
            st.boarding_prompt = Some("[E] ENTER".into());
            assert_eq!(draw(&st).len(), vertices.len());
            st.boarding_prompt = None;
            st.infantry_med_inspect_waiting = true;
            assert!(draw(&st).iter().all(|v| v.mode != 5.));
            st.infantry_med_inspect_waiting = false;
        }
    }

    #[test]
    fn inspect_xray_borrows_the_displayed_ally_snapshot_only() {
        let mut hud = ExtractedHudRes::default();
        hud.0.infantry_med_inspect_open = true;
        hud.0.infantry_med_inspect = Some(MedicalInspectSnapshotMsg {
            target_kind: 1,
            target_id: 7,
            life_state: LifeStateKind::Downed,
            bleedout_s: 4.,
            pain_01: 0.,
            toxicity_01: 0.,
            zones: std::array::from_fn(|i| sector0_protocol::DetailedZoneEntry {
                zone: sector0_protocol::BodyZone::try_from(i as u8).unwrap(),
                hp: 40.,
                max_hp_cap: 60.,
                base_max_hp: 60.,
                dressings_mask: 0,
                wounds: Vec::new(),
            }),
        });
        let body = hud.medical_body().unwrap();
        assert_eq!(body.life_state, LifeStateKind::Downed);
        assert!(std::ptr::eq(
            body.zones,
            &hud.0.infantry_med_inspect.as_ref().unwrap().zones,
        ));
        hud.0.infantry_med_inspect_waiting = true;
        assert!(hud.medical_body().is_none());
        hud.0.infantry_med_inspect_waiting = false;
        hud.0.infantry_med_inspect_open = false;
        assert!(hud.medical_body().is_none());
    }

    #[test]
    fn medical_inspect_waiting_for_ally_never_draws_local_health() {
        let mut st = ExtractedHudState {
            player_connected: true,
            infantry_med_inspect_open: true,
            infantry_med_inspect_waiting: true,
            ..ExtractedHudState::default()
        };
        let draw = |st: &ExtractedHudState| {
            let (vertices, _) =
                build_vehicle_hud_vertices(st, 1280., 720., None, [0; 3], false, false, false);
            bytemuck::cast_slice::<HudVertex, u8>(&vertices).to_vec()
        };
        let waiting = draw(&st);
        st.infantry_medical = Some(crate::infantry::state::sample_injured_medical_state());
        assert!(draw(&st) == waiting);
        st.infantry_med_inspect_waiting = false;
        assert!(draw(&st) != waiting);
    }

    #[test]
    fn mag_check_badge_fades_with_the_gesture_and_uses_live_counts() {
        let duration = crate::infantry::state::COUNT_GESTURE_S;
        for elapsed in [
            None,
            Some(-1.),
            Some(0.),
            Some(0.4),
            Some(duration),
            Some(f32::NAN),
        ] {
            assert!(MagCheckBadge::new(elapsed, 2, 30).is_none());
        }
        assert!(MagCheckBadge::new(Some(1.), 0, 0).is_none());
        let alpha = |t| MagCheckBadge::new(Some(t), 2, 30).unwrap().alpha;
        assert!(0.0 < alpha(0.63) && alpha(0.63) < alpha(0.75));
        assert_eq!(alpha(1.1), 1.0);
        assert!(alpha(duration - 0.75) > alpha(duration - 0.63));
        assert!(MagCheckBadge::new(Some(duration - 0.4), 2, 30).is_none());

        for (count, capacity, label) in [(2, 30, "2/30"), (0, 30, "0/30"), (71, 100, "71/100")] {
            let mut b = HudBatch::new();
            let badge = MagCheckBadge::new(Some(1.), count, capacity).unwrap();
            badge.draw(&mut b, 1920., 1080., Some([880., 600.]));
            let mut expected = HudBatch::new();
            expected.text(0., 0., 1., label, [1.; 4]);
            let glyphs: Vec<_> = b
                .verts
                .iter()
                .filter(|v| v.mode == 1.)
                .map(|v| v.uv)
                .collect();
            assert!(glyphs.starts_with(&expected.verts.iter().map(|v| v.uv).collect::<Vec<_>>()));
            let (min_x, max_x) = b.verts.iter().fold((1920_f32, 0_f32), |(l, r), v| {
                (l.min(v.pos_px[0]), r.max(v.pos_px[0]))
            });
            assert!(((min_x + max_x) * 0.5 - 880.).abs() <= 1.);
            assert!(b.verts.iter().all(|v| v.pos_px[1] < 600.));
            if count == 2 {
                assert!((max_x - min_x - 80.).abs() <= 1.);
            }
        }
    }

    #[test]
    fn mag_check_badge_stays_in_bounds_and_hides_behind_panels() {
        let badge = MagCheckBadge::new(Some(1.), 2, 30).unwrap();
        for anchor in [
            None,
            Some([500., 320.]),
            Some([-80., -40.]),
            Some([f32::NAN, 1.]),
        ] {
            let mut b = HudBatch::new();
            badge.draw(&mut b, 320., 240., anchor);
            assert!(b.verts.iter().all(
                |v| (0.0..=320.).contains(&v.pos_px[0]) && (0.0..=240.).contains(&v.pos_px[1])
            ));
        }
        let mut st = ExtractedHudState {
            player_connected: true,
            ..default()
        };
        let draw = |st: &ExtractedHudState| {
            build_vehicle_hud_vertices(st, 1280., 720., None, [0; 3], false, false, false)
                .0
                .len()
        };
        let idle = draw(&st);
        st.infantry_mag_check = Some(badge);
        assert!(draw(&st) > idle);
        st.infantry_med_inspect_open = true;
        let modal = draw(&st);
        st.infantry_mag_check = None;
        assert_eq!(draw(&st), modal);
    }

    #[test]
    fn infantry_hud_builds_bottom_hotbar_and_java_3d_medical_xray() {
        let mut inf = InfantryControlState::default();
        inf.show_toast("МАГАЗИН ПОЛОН", [0.9, 0.95, 0.9, 1.0]);
        let mut st = ExtractedHudState {
            foot: Some(hotbar::FootHud::visible()),
            player_connected: true,
            selected_hotbar_slot: 0,
            infantry_ads_progress: 1.0,
            infantry_optic_id: "optic_acog_ta31".to_owned(),
            infantry_optic_mag: 4.0,
            infantry_mounted_ads: true,
            infantry_toasts: inf.toasts,
            infantry_medical: Some(crate::infantry::state::sample_injured_medical_state()),
            ..ExtractedHudState::default()
        };
        st.hotbar_slots[0] = Some(HotbarSlotVisual {
            item_id: "ak12_2023".to_owned(),
            kind: 0,
            native: None,
            count: 1,
            mag_rounds: None,
            med_charges: None,
        });
        st.hotbar_slots[1] = Some(HotbarSlotVisual {
            item_id: "mag_ak12_30".to_owned(),
            kind: 0,
            native: None,
            count: 1,
            mag_rounds: Some(30),
            med_charges: None,
        });
        let (verts, ap) =
            build_vehicle_hud_vertices(&st, 1280.0, 720.0, None, [0, 0, 0], false, false, true);
        assert!(verts.len() > 400);
        // Infantry ADS never enables the fullscreen black vehicle aperture mask.
        assert_eq!(ap[3], 0.0);
        assert!(
            verts
                .iter()
                .all(|v| v.pos_px[0].is_finite() && v.pos_px[1].is_finite())
        );
    }

    #[test]
    fn hotbar_sprites_have_distinct_cells_and_visible_pixels() {
        let atlas = hotbar_atlas();
        let items = crate::item_pack::ICONS;
        assert!(items.windows(2).all(|pair| pair[0].0 < pair[1].0));
        for (i, (id, _)) in items.iter().enumerate() {
            let row = i as u32 / ICON_COLS;
            let col = i as u32 % ICON_COLS;
            assert!(
                (0..ICON_SIZE).any(|x| (0..ICON_SIZE)
                    .any(|y| atlas.get_pixel(col * ICON_SIZE + x, row * ICON_SIZE + y)[3] > 0)),
                "{id}"
            );
        }
    }

    #[test]
    fn start_menu_overlay_builds_finite_in_bounds_vertices() {
        let st = ExtractedHudState {
            menu_overlay: Some(ExtractedMenuHud {
                paused: false,
                settings: None,
                server_input: "127.0.0.1:25593".to_owned(),
                username_input: "QaBot1".to_owned(),
                view_distance: 50,
                focus_server: true,
                edit: Default::default(),
                status_text: "CONNECT FAILED: connection refused — ready to retry".to_owned(),
                status_is_error: true,
                connecting: false,
                hovered: Some(MenuAction::Connect),
            }),
            ..ExtractedHudState::default()
        };
        let (verts, ap) =
            build_vehicle_hud_vertices(&st, 1280.0, 720.0, None, [0, 0, 0], false, false, false);
        assert!(verts.len() > 400);
        assert_eq!(ap[3], 0.0);
        assert!(verts.iter().all(|v| {
            v.pos_px[0].is_finite()
                && v.pos_px[1].is_finite()
                && v.pos_px[0] >= 0.0
                && v.pos_px[0] <= 1280.0
                && v.pos_px[1] >= 0.0
                && v.pos_px[1] <= 720.0
        }));
    }

    #[test]
    fn sdf_ui_engine_layout_clamping_scaling_shadow_mode_and_motion_work() {
        assert_eq!(std::mem::size_of::<HudVertex>(), 52);

        let mut b = HudBatch::new();
        b.ui_panel(
            2.0,
            2.0,
            180.0,
            80.0,
            -6.0,
            OLIVE_BG,
            OLIVE_BORDER,
            true,
            200.0,
            100.0,
        );
        b.ui_button(10.0, 10.0, 120.0, 28.0, 4.0, "ТЕСТ", 1.4, true, true, [0.95, 0.72, 0.25, 1.0]);
        b.ui_pill(10.0, 44.0, 80.0, 18.0, "БР4", 1.2, OLIVE_BG_DARK, OLIVE_BORDER, CREAM_TEXT);
        b.ui_progress_bar(10.0, 68.0, 100.0, 6.0, 0.65, OLIVE_BG_DARK, [0.4, 0.9, 0.5, 1.0], OLIVE_BORDER);
        let sample_icon = crate::item_pack::ICONS.first().map_or("ak12", |(id, _)| *id);
        b.item_icon(sample_icon, 136.0, 12.0, 28.0, 1.0);

        assert!(b.verts.iter().any(|v| v.mode == 14.0));
        assert!(b.verts.iter().any(|v| v.mode == 13.0));
        assert!(b.verts.iter().any(|v| v.mode == 12.0));
        assert!(b.verts.iter().any(|v| v.mode == 11.0));
        assert!(b.verts.iter().any(|v| v.mode == 1.0));
        assert!(b.verts.iter().any(|v| v.mode == 1.25));
        assert!(b.verts.iter().any(|v| v.mode == 9.0));
        assert!(b.verts.iter().all(|v| {
            v.pos_px[0].is_finite()
                && v.pos_px[1].is_finite()
                && v.pos_px[0] >= 0.0
                && v.pos_px[0] <= 200.0
                && v.pos_px[1] >= 0.0
                && v.pos_px[1] <= 100.0
        }));

        // Post-scaling scales uv and params for mode >= 11.0 while keeping font UVs intact.
        let mut scaled = b.verts.clone();
        scale_verts_from(&mut scaled, 0, 2.0);
        for (orig, s) in b.verts.iter().zip(&scaled) {
            assert_eq!(s.pos_px, [orig.pos_px[0] * 2.0, orig.pos_px[1] * 2.0]);
            if orig.mode >= 11.0 {
                assert_eq!(s.uv, [orig.uv[0] * 2.0, orig.uv[1] * 2.0]);
                assert_eq!(s.params, orig.params.map(|p| p * 2.0));
            } else {
                assert_eq!(s.uv, orig.uv);
            }
        }

        // PanelAnim defaults to open_t == 1.0 for unit tests and eases open/closed cleanly.
        assert_eq!(PanelAnim::default().open_t, 1.0);
        assert_eq!(PanelAnim::default().scale(), 1.0);
        assert_eq!(PanelAnim::default().offset_y(), 0.0);
        let mut anim = PanelAnim::closed();
        assert!(!anim.is_visible());
        anim.advance(true, 0.065);
        assert!(anim.open_t > 0.45 && anim.open_t < 0.55);
        assert!(anim.scale() > 0.95 && anim.scale() < 1.0);
        assert!(anim.offset_y() > 0.0 && anim.offset_y() < 10.0);
        anim.advance(true, 0.1);
        assert_eq!(anim.open_t, 1.0);
        anim.advance(false, 0.05);
        assert!(anim.closing && anim.open_t < 0.6);

        let mut motion = UiMotionState::default();
        motion.smooth_hover(Some(7), 0.05);
        assert!(motion.hover_alpha(7) > 0.5 && motion.hover_alpha(7) < 1.0);
        motion.smooth_hover(None, 0.05);
        assert!(motion.hover_alpha(7) < 0.5);
    }

    #[test]
    fn med_inspect_draws_vitals_cap_notch_and_held_med_and_keeps_toasts_on_top() {
        let mut inf = InfantryControlState::default();
        inf.push_toast(
            "ЩЕЛЧОК — ПУСТО",
            [1.0, 0.4, 0.25, 1.0],
            ToastKind::Warning,
            ToastIcon::Ammo,
        );
        inf.push_toast(
            "ЩЕЛЧОК — ПУСТО",
            [1.0, 0.4, 0.25, 1.0],
            ToastKind::Warning,
            ToastIcon::Ammo,
        );
        inf.push_toast(
            "РЕЖИМ: АВТО",
            [0.96, 0.76, 0.28, 1.0],
            ToastKind::Mode,
            ToastIcon::FireMode,
        );
        let mut zones = std::array::from_fn(|i| sector0_protocol::DetailedZoneEntry {
            zone: sector0_protocol::BodyZone::try_from(i as u8).unwrap(),
            hp: 55.0,
            max_hp_cap: 70.0,
            base_max_hp: 70.0,
            dressings_mask: 0,
            wounds: Vec::new(),
        });
        zones[1].hp = 38.0;
        zones[1].max_hp_cap = 54.0;
        zones[1].base_max_hp = 85.0;
        zones[1].dressings_mask = 1;
        zones[1].wounds.push(sector0_protocol::WoundWireEntry {
            wound_id: 1,
            kind: 1,
            severity_01: 0.8,
            surface_side: 0,
            surface_u: 0.5,
            surface_v: 0.5,
        });
        let det = MedicalDetailedStateMsg {
            entity_id: 1,
            life_state: LifeStateKind::Alive,
            bleedout_s: 0.0,
            death_elapsed_s: 0.0,
            posture: 0,
            knockdown_impulse: [0.0; 3],
            energy: 68.0,
            hydration: 54.0,
            pain_01: 0.45,
            effective_pain_01: 0.35,
            painkiller_s: 40.0,
            painkiller_strength: 0.5,
            toxicity_01: 0.22,
            nausea_01: 0.20,
            adrenaline_s: 15.0,
            vomit_event_seq: 0,
            cough_event_seq: 0,
            limp_mode: 1,
            movement_speed_mult: 0.85,
            weapon_mods: sector0_protocol::WeaponModsWire {
                aim_sway_mult: 1.0,
                recoil_mult: 1.0,
                ads_speed_mult: 1.0,
                reload_speed_mult: 1.0,
                med_procedure_speed_mult: 1.0,
                impaired_arm_flags: 0,
            },
            zones,
        };
        let mut st = ExtractedHudState {
            player_connected: true,
            infantry_med_inspect_open: true,
            infantry_med_selected_zone: 1,
            infantry_med_hovered_zone: Some(3),
            infantry_med_open_t: 1.0,
            infantry_medical_detailed: Some(det),
            infantry_held_med_id: Some("ifak_medkit".to_owned()),
            infantry_held_med_name: Some("АПТЕЧКА IFAK".to_owned()),
            infantry_held_med_charges: Some(3),
            infantry_syringe_id: Some("morphine_syringe".to_owned()),
            infantry_syringe_dose: 50,
            infantry_toasts: inf.toasts,
            ..ExtractedHudState::default()
        };
        for (w, h) in [(320.0, 240.0), (1280.0, 720.0), (2520.0, 1080.0)] {
            let (verts, _) =
                build_vehicle_hud_vertices(&st, w, h, None, [0; 3], false, false, true);
            assert_eq!(verts.iter().filter(|v| v.mode == 5.0).count(), 6);
            assert!(verts.iter().any(|v| v.mode == 14.0));
            assert!(verts.iter().any(|v| v.mode == 6.0));
            assert!(verts.iter().any(|v| v.mode == 9.0));
            assert!(
                verts.iter().all(|v| {
                    v.pos_px[0].is_finite()
                        && v.pos_px[1].is_finite()
                        && (0.0..=w).contains(&v.pos_px[0])
                        && (0.0..=h).contains(&v.pos_px[1])
                }),
                "out-of-bounds med_inspect vertex at {w}x{h}"
            );
            // Verify toasts and syringe dose dialer draw AFTER the med inspect modal (no early return).
            let mut st_no_top = st.clone();
            st_no_top.infantry_toasts.clear();
            st_no_top.infantry_syringe_id = None;
            let (base_verts, _) =
                build_vehicle_hud_vertices(&st_no_top, w, h, None, [0; 3], false, false, true);
            assert!(verts.len() > base_verts.len());
        }
        // Waiting state drops the PiP quad completely.
        st.infantry_med_inspect_waiting = true;
        let (wait_verts, _) =
            build_vehicle_hud_vertices(&st, 1280.0, 720.0, None, [0; 3], false, false, true);
        assert_eq!(wait_verts.iter().filter(|v| v.mode == 5.0).count(), 0);
    }

    #[test]
    fn world_callouts_render_for_all_six_objects_and_cab_off_brackets() {
        let assert_in_bounds = |verts: &[HudVertex], w: f32, h: f32, label: &str| {
            assert!(!verts.is_empty(), "{label} emitted no vertices");
            assert!(
                verts.iter().any(|v| v.mode == 14.0),
                "{label} missing frosted WorldCallout panel"
            );
            assert!(
                verts.iter().all(|v| {
                    v.pos_px[0].is_finite()
                        && v.pos_px[1].is_finite()
                        && (0.0..=w).contains(&v.pos_px[0])
                        && (0.0..=h).contains(&v.pos_px[1])
                }),
                "{label} had out-of-bounds vertices"
            );
        };

        // 1 & 2: MLRS door / Tank hatch via nearest_vehicle_callout.
        let mut st_door = ExtractedHudState {
            player_connected: true,
            nearest_vehicle_callout: Some(WorldCallout {
                id: 0x111,
                world_pos: [0.0, 1.5, -3.0],
                key: "F".to_owned(),
                action: "ОТКРЫТЬ ДВЕРЬ".to_owned(),
                subtitle: Some("БМ-21 ГРАД".to_owned()),
                secondary: None,
                accent: [0.96, 0.76, 0.28, 1.0],
            }),
            ..ExtractedHudState::default()
        };
        let (v_door, _) =
            build_vehicle_hud_vertices(&st_door, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert_in_bounds(&v_door, 1280.0, 720.0, "mlrs_door");

        // Suppressed when medical inspect modal is open.
        let mut st_modal = st_door.clone();
        st_modal.infantry_med_inspect_open = true;
        st_door.nearest_vehicle_callout = None;
        st_door.infantry_med_inspect_open = true;
        let (v_modal_with, _) =
            build_vehicle_hud_vertices(&st_modal, 1280.0, 720.0, None, [0; 3], false, false, false);
        let (v_modal_without, _) =
            build_vehicle_hud_vertices(&st_door, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert_eq!(v_modal_with.len(), v_modal_without.len());

        // 4: Aimed Shahed/Lancet launcher.
        let st_launcher = ExtractedHudState {
            player_connected: true,
            tactical: ExtractedTacticalHud {
                aimed_launcher: Some(crate::tactical::uav::AimedLauncherCallout {
                    id: 9,
                    pos: [2.0, 64.0, -4.0],
                    state: 3,
                    spec_id: "shahed_136".to_owned(),
                    holding_matching_drone: true,
                    needs_drone_item: true,
                }),
                ..ExtractedTacticalHud::default()
            },
            ..ExtractedHudState::default()
        };
        let (v_launcher, _) = build_vehicle_hud_vertices(
            &st_launcher,
            1280.0,
            720.0,
            None,
            [0; 3],
            false,
            false,
            false,
        );
        assert_in_bounds(&v_launcher, 1280.0, 720.0, "aimed_launcher");

        // 5: Aimed landed UAV.
        let st_uav = ExtractedHudState {
            player_connected: true,
            tactical: ExtractedTacticalHud {
                aimed_landed_uav: Some(crate::tactical::uav::AimedLandedUavCallout {
                    uav_id: 14,
                    pos: [1.0, 64.0, -2.5],
                    spec_id: "mavic_3t".to_owned(),
                }),
                ..ExtractedTacticalHud::default()
            },
            ..ExtractedHudState::default()
        };
        let (v_uav, _) =
            build_vehicle_hud_vertices(&st_uav, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert_in_bounds(&v_uav, 1280.0, 720.0, "aimed_landed_uav");

        // 6: Aimed deployed EW jammer.
        let st_ew = ExtractedHudState {
            player_connected: true,
            aimed_ew_jammer: Some(AimedEwJammerInfo {
                jammer_id: 5,
                pos: [-1.5, 64.0, -3.0],
                active: true,
            }),
            ..ExtractedHudState::default()
        };
        let (v_ew, _) =
            build_vehicle_hud_vertices(&st_ew, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert_in_bounds(&v_ew, 1280.0, 720.0, "aimed_ew_jammer");

        // 3: Seated cab radio callout + Preset::Off pulsing 2D brackets.
        let mut st_cab = ExtractedHudState {
            seated_vehicle: Some(ClientVehicleRecord {
                vehicle_id: 3,
                spec_id: "bm21_grad".to_owned(),
                ..ClientVehicleRecord::default()
            }),
            seated_seat_id: "driver_main".to_owned(),
            camera_mode: VehicleCameraMode::FirstPersonCab,
            hdr_preset_off: false,
            cab_aim: Some(CabRadioAimInfo {
                vehicle_id: 3,
                aimed: true,
                scanning: false,
                powered: false,
                is_green: false,
                anchor_px: [640.0, 420.0],
                size_px: 112.0,
            }),
            ..ExtractedHudState::default()
        };
        let (v_cab_hdr, _) =
            build_vehicle_hud_vertices(&st_cab, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert_in_bounds(&v_cab_hdr, 1280.0, 720.0, "cab_radio_hdr");

        st_cab.hdr_preset_off = true;
        let (v_cab_off, _) =
            build_vehicle_hud_vertices(&st_cab, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert_in_bounds(&v_cab_off, 1280.0, 720.0, "cab_radio_off_brackets");
        assert!(v_cab_off.len() > v_cab_hdr.len());

        // Suppressed in 1P vehicle optics.
        st_cab.first_person_optics = true;
        let (v_opt, _) =
            build_vehicle_hud_vertices(&st_cab, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert!(v_opt.iter().all(|v| v.mode != 14.0));
    }

    fn decode_rendered_text(verts: &[HudVertex]) -> String {
        let mut out = String::new();
        let mut last_xy: Option<(f32, f32)> = None;
        let mut i = 0usize;
        while i + 6 <= verts.len() {
            if verts[i].mode == 1.0 && verts[i + 1].mode == 1.0 && verts[i + 5].mode == 1.0 {
                let col = (verts[i].uv[0] * ATLAS_W as f32 / CELL_W as f32).round() as usize;
                let row = (verts[i].uv[1] * ATLAS_H as f32 / CELL_H as f32).round() as usize;
                let code = row * FONT_COLS + col;
                let ch = match code {
                    0..64 => char::from_u32((code + 32) as u32).unwrap_or('?'),
                    64..96 => char::from_u32(('А' as u32) + (code - 64) as u32).unwrap_or('?'),
                    96 => 'Ё',
                    97 => '°',
                    98 => '—',
                    100 => '·',
                    101 => '←',
                    102 => '→',
                    103 => '«',
                    104 => '»',
                    105 => '×',
                    106 => '∅',
                    107 => '↑',
                    108 => '↓',
                    _ => '?',
                };
                let [x, y] = verts[i].pos_px;
                let adv = ((verts[i + 1].pos_px[0] - x).max(1.0) / 5.0) * 6.0;
                if let Some((lx, ly)) = last_xy {
                    if (y - ly).abs() > 2.0 || x < lx - 0.5 {
                        out.push('\n');
                    } else if x - lx > adv * 1.45 {
                        out.push(' ');
                    }
                }
                out.push(ch);
                last_xy = Some((x, y));
                i += 6;
            } else {
                i += 3;
            }
        }
        out
    }

    #[test]
    fn mlrs_quadrant_optic_renders_telemetry_alerts_and_pod_reload_without_tank_clutter() {
        let catalog =
            VehicleSpecCatalog::load_from_assets(&crate::vehicle::catalog::default_assets_root());
        let himars_spec = catalog.get("m142_himars").expect("m142_himars spec").clone();
        let grad_spec = catalog.get("bm21_grad").expect("bm21_grad spec").clone();

        let assert_in_bounds = |verts: &[HudVertex], label: &str| {
            assert!(verts.len() > 300, "{label} emitted too few vertices");
            assert!(
                verts.iter().all(|v| {
                    v.pos_px[0].is_finite()
                        && v.pos_px[1].is_finite()
                        && (0.0..=1280.0).contains(&v.pos_px[0])
                        && (0.0..=720.0).contains(&v.pos_px[1])
                }),
                "{label} emitted out-of-bounds or non-finite vertices"
            );
        };

        // 1. NATO M142 HIMARS 1P MlrsQuadrant with cab hazard, undeployed outriggers, map target, & pod resupply.
        let mut st = ExtractedHudState {
            seated_vehicle: Some(ClientVehicleRecord {
                vehicle_id: 41,
                spec_id: "m142_himars".to_owned(),
                pos: [0.0, 64.0, 0.0],
                prev_pos: [0.0, 64.0, 0.0],
                yaw_rad: 0.0,
                prev_yaw_rad: 0.0,
                turret_yaw_rad: -15.0_f32.to_radians(),
                prev_turret_yaw_rad: -15.0_f32.to_radians(),
                turret_pitch_rad: 8.0_f32.to_radians(),
                prev_turret_pitch_rad: 8.0_f32.to_radians(),
                deploy_progress: 0.0,
                prev_deploy_progress: 0.0,
                pod_reload_progress: 0.45,
                prev_pod_reload_progress: 0.45,
                reload_progress: 1.0,
                per_slot_ammo: vec![3],
                bustle_ammo_count: 3,
                rocket_tube_mask: 0b00_0111,
                ..ClientVehicleRecord::default()
            }),
            seated_spec: Some(himars_spec),
            seated_seat_id: "driver_main".to_owned(),
            first_person_optics: true,
            view_yaw_deg: -170.0, // compass heading 010.0° (inside ±20° cab zone)
            view_pitch_deg: -6.0, // +06.0° elevation (below HIMARS 18° cab clearance)
            zoom_factor: 1.0,
            active_fov_deg: 70.0,
            tactical: ExtractedTacticalHud {
                arty_target_a: Some([120.0, 64.0, -180.0]),
                ..ExtractedTacticalHud::default()
            },
            ..ExtractedHudState::default()
        };

        let (v_base, ap) =
            build_vehicle_hud_vertices(&st, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert_in_bounds(&v_base, "himars_mlrs_quadrant");
        assert!(ap[2] > 200.0);
        assert!(
            v_base.iter().any(|v| v.mode == 14.0),
            "expected frosted alert/reload panels in MlrsQuadrant"
        );

        let txt = decode_rendered_text(&v_base);
        assert!(txt.contains("АЗ 010.0°"), "missing azimuth readout in:\n{txt}");
        assert!(txt.contains("УГ +06.0°"), "missing elevation readout in:\n{txt}");
        assert!(txt.contains("СВЕДЕНИЕ"), "missing convergence readout in:\n{txt}");
        assert!(txt.contains("ЗОНА КАБИНЫ"), "missing cab hazard alert in:\n{txt}");
        assert!(txt.contains("ОПОРЫ [N]"), "missing outriggers alert in:\n{txt}");
        assert!(txt.contains("ПОПОЛН. 45%"), "missing pod reload progress in:\n{txt}");
        assert!(txt.contains("3/6"), "missing loaded tube count in:\n{txt}");
        assert!(!txt.contains("Д/М"), "tank LRF readout leaked into MlrsQuadrant:\n{txt}");

        // Tank armor penetration preview pip must be completely suppressed in MlrsQuadrant.
        st.pen_preview = Some(sector0_ballistics::ArmorPenPreview {
            distance_m: 420.0,
            effective_armor_mm: 240.0,
            shell_pen_mm: 680.0,
            will_ricochet: false,
            tier: 2,
        });
        let (v_pen, _) =
            build_vehicle_hud_vertices(&st, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert_eq!(
            bytemuck::cast_slice::<HudVertex, u8>(&v_base),
            bytemuck::cast_slice::<HudVertex, u8>(&v_pen),
            "tank pen_preview must be suppressed in ReticleStyle::MlrsQuadrant"
        );

        // Clearing cab hazard, deploying outriggers, aligning launcher, and finishing pod reload clears alerts.
        st.view_yaw_deg = -90.0; // East 090.0°
        st.view_pitch_deg = -30.0; // +30.0° elevation
        if let Some(rec) = st.seated_vehicle.as_mut() {
            rec.turret_yaw_rad = -90.0_f32.to_radians();
            rec.prev_turret_yaw_rad = rec.turret_yaw_rad;
            rec.turret_pitch_rad = 30.0_f32.to_radians();
            rec.prev_turret_pitch_rad = rec.turret_pitch_rad;
            rec.deploy_progress = 1.0;
            rec.prev_deploy_progress = 1.0;
            rec.ext_flags = EXT_FLAG_DEPLOYED;
            rec.pod_reload_progress = 0.0;
            rec.prev_pod_reload_progress = 0.0;
        }
        let (v_clear, _) =
            build_vehicle_hud_vertices(&st, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert_in_bounds(&v_clear, "himars_mlrs_quadrant_clear");
        let txt_clear = decode_rendered_text(&v_clear);
        assert!(txt_clear.contains("АЗ 090.0°"), "{txt_clear}");
        assert!(txt_clear.contains("УГ +30.0°"), "{txt_clear}");
        assert!(txt_clear.contains("СВЕДЕНИЕ 100%"), "{txt_clear}");
        assert!(!txt_clear.contains("ЗОНА КАБИНЫ"), "{txt_clear}");
        assert!(!txt_clear.contains("ОПОРЫ [N]"), "{txt_clear}");
        assert!(!txt_clear.contains("ПОПОЛН."), "{txt_clear}");

        // 2. RU BM-21 Grad: verify 1P MlrsQuadrant + 3P/cab HUD pod resupply bar and tube count (`18/40`).
        let mut st_grad = ExtractedHudState {
            seated_vehicle: Some(ClientVehicleRecord {
                vehicle_id: 42,
                spec_id: "bm21_grad".to_owned(),
                pod_reload_progress: 0.60,
                prev_pod_reload_progress: 0.60,
                per_slot_ammo: vec![18],
                bustle_ammo_count: 18,
                rocket_tube_mask: (1u64 << 18) - 1,
                ..ClientVehicleRecord::default()
            }),
            seated_spec: Some(grad_spec),
            seated_seat_id: "driver_main".to_owned(),
            first_person_optics: true,
            view_yaw_deg: 180.0,
            view_pitch_deg: -25.0,
            tactical: ExtractedTacticalHud {
                arty_theme_ru: true,
                ..ExtractedTacticalHud::default()
            },
            ..ExtractedHudState::default()
        };
        let (v_grad_1p, _) =
            build_vehicle_hud_vertices(&st_grad, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert_in_bounds(&v_grad_1p, "grad_1p");
        let txt_grad_1p = decode_rendered_text(&v_grad_1p);
        assert!(txt_grad_1p.contains("ПОПОЛН. 60%"), "{txt_grad_1p}");
        assert!(txt_grad_1p.contains("18/40"), "{txt_grad_1p}");

        st_grad.first_person_optics = false;
        let (v_grad_3p, _) =
            build_vehicle_hud_vertices(&st_grad, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert_in_bounds(&v_grad_3p, "grad_3p");
        assert!(
            v_grad_3p.iter().any(|v| v.mode == 14.0),
            "expected frosted pod resupply bar on 3P/cab vehicle HUD"
        );
        let txt_grad_3p = decode_rendered_text(&v_grad_3p);
        assert!(txt_grad_3p.contains("ПОПОЛН. 60%"), "{txt_grad_3p}");
        assert!(txt_grad_3p.contains("18/40"), "{txt_grad_3p}");
    }

    #[test]
    fn tank_dynamic_fcs_sight_renders_fire_cycle_lamps_horizon_ticks_and_seated_toasts() {
        let mut st = ExtractedHudState {
            seated_vehicle: Some(ClientVehicleRecord {
                vehicle_id: 55,
                spec_id: "m1a2_sepv3_abrams".to_owned(),
                reload_progress: 1.0,
                ..ClientVehicleRecord::default()
            }),
            seated_seat_id: "driver_main".to_owned(),
            first_person_optics: true,
            zoom_factor: 4.0,
            active_fov_deg: 17.5,
            stabilizer_on: true,
            ..ExtractedHudState::default()
        };

        let assert_in_bounds = |verts: &[HudVertex], label: &str| {
            assert!(verts.len() > 300, "{label} emitted too few vertices");
            assert!(
                verts.iter().all(|v| {
                    v.pos_px[0].is_finite()
                        && v.pos_px[1].is_finite()
                        && (0.0..=1280.0).contains(&v.pos_px[0])
                        && (0.0..=720.0).contains(&v.pos_px[1])
                }),
                "{label} emitted out-of-bounds or non-finite vertices"
            );
        };

        // 1. Loaded state with ready pulse -> emerald pulsing ГОТОВ + СТАБ.
        st.sight_dynamics.ready_pulse_s = 0.55;
        let (v_ready, ap_ready) =
            build_vehicle_hud_vertices(&st, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert_in_bounds(&v_ready, "tank_fcs_ready");
        let txt_ready = decode_rendered_text(&v_ready);
        assert!(txt_ready.contains("ГОТОВ"), "{txt_ready}");
        assert!(txt_ready.contains("СТАБ"), "{txt_ready}");

        // 2. Active shot flash -> red ВЫСТРЕЛ + blinking СТАБ + squeezed aperture + horizon tilt.
        st.sight_dynamics.ready_pulse_s = 0.0;
        st.sight_dynamics.shot_flash_s = 0.30;
        st.sight_dynamics.stab_blink_s = 0.50;
        st.sight_dynamics.aperture_squeeze_01 = 0.85;
        st.sight_dynamics.reticle_off_px = [2.5, -10.0];
        st.sight_dynamics.hud_parallax_px = [3.5, -13.0];
        st.sight_dynamics.horizon_roll_rad = 0.22;
        st.sight_dynamics.horizon_pitch_rad = -0.10;
        let (v_fire, ap_fire) =
            build_vehicle_hud_vertices(&st, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert_in_bounds(&v_fire, "tank_fcs_shot_flash");
        assert!(
            ap_fire[2] < ap_ready[2] - 4.0,
            "aperture_squeeze_01 must contract optics aperture radius: ready={} fire={}",
            ap_ready[2],
            ap_fire[2]
        );
        let txt_fire = decode_rendered_text(&v_fire);
        assert!(txt_fire.contains("ВЫСТРЕЛ"), "{txt_fire}");
        assert!(txt_fire.contains("СТАБ"), "{txt_fire}");

        // 3. Reloading state -> amber ЗАРЯЖ. lamp.
        st.sight_dynamics.shot_flash_s = 0.0;
        st.sight_dynamics.aperture_squeeze_01 = 0.0;
        if let Some(rec) = st.seated_vehicle.as_mut() {
            rec.reload_progress = 0.45;
        }
        let (v_reload, _) =
            build_vehicle_hud_vertices(&st, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert_in_bounds(&v_reload, "tank_fcs_reloading");
        let txt_reload = decode_rendered_text(&v_reload);
        assert!(txt_reload.contains("ЗАРЯЖ."), "{txt_reload}");

        // 4. Horizon ticks visibly shift geometry when hull roll/pitch changes.
        let mut st_flat = st.clone();
        st_flat.sight_dynamics.horizon_roll_rad = 0.0;
        st_flat.sight_dynamics.horizon_pitch_rad = 0.0;
        let (v_flat, _) =
            build_vehicle_hud_vertices(&st_flat, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert_ne!(
            bytemuck::cast_slice::<HudVertex, u8>(&v_reload),
            bytemuck::cast_slice::<HudVertex, u8>(&v_flat),
            "suspension horizon roll/pitch must visibly tilt/shift horizon ticks"
        );

        // 5. Seated cab/3P toasts render outside 1P optics and stay suppressed in 1P optics.
        let mut inf = InfantryControlState::default();
        inf.push_toast(
            "[F] Сначала откройте дверь",
            [0.98, 0.78, 0.30, 1.0],
            ToastKind::Warning,
            ToastIcon::Warning,
        );
        st.infantry_toasts = inf.toasts;
        let (v_opt_toast, _) =
            build_vehicle_hud_vertices(&st, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert!(
            !decode_rendered_text(&v_opt_toast).contains("СНАЧАЛА ОТКРОЙТЕ ДВЕРЬ"),
            "seated toasts must stay hidden inside 1P tank optics"
        );
        st.first_person_optics = false;
        st.camera_mode = VehicleCameraMode::FirstPersonCab;
        let (v_cab_toast, _) =
            build_vehicle_hud_vertices(&st, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert_in_bounds(&v_cab_toast, "seated_cab_toast");
        let txt_cab = decode_rendered_text(&v_cab_toast);
        assert!(
            txt_cab.contains("СНАЧАЛА ОТКРОЙТЕ ДВЕРЬ"),
            "expected blocked cab door toast on seated HUD, got:\n{txt_cab}"
        );
    }

    #[test]
    fn vehicle_damage_flags_era_summary_and_spot_feedback_tracker() {
        let assert_in_bounds = |verts: &[HudVertex], label: &str| {
            assert!(verts.len() > 300, "{label} emitted too few vertices");
            assert!(
                verts.iter().all(|v| {
                    v.pos_px[0].is_finite()
                        && v.pos_px[1].is_finite()
                        && (0.0..=1280.0).contains(&v.pos_px[0])
                        && (0.0..=720.0).contains(&v.pos_px[1])
                }),
                "{label} emitted out-of-bounds or non-finite vertices"
            );
        };

        let mut st = ExtractedHudState {
            seated_vehicle: Some(ClientVehicleRecord {
                vehicle_id: 61,
                spec_id: "m1a2_sepv3_abrams".to_owned(),
                reload_progress: 1.0,
                flags: FLAG_BARREL_RUPTURED,
                ext_flags: EXT_FLAG_FCC_DISABLED
                    | EXT_FLAG_JACK_DISABLED
                    | EXT_FLAG_POD_DISABLED
                    | EXT_FLAG_CAB_HAZARD,
                era_depleted_mask: 0b101101,
                ..ClientVehicleRecord::default()
            }),
            seated_seat_id: "driver_main".to_owned(),
            first_person_optics: true,
            zoom_factor: 4.0,
            active_fov_deg: 17.5,
            ..ExtractedHudState::default()
        };
        let (v_opt, _) =
            build_vehicle_hud_vertices(&st, 1280.0, 720.0, None, [0; 3], true, false, false);
        assert_in_bounds(&v_opt, "tank_damage_flags_1p_optics");
        assert!(
            v_opt.iter().all(|v| v.mode != 14.0),
            "vehicle damage flags in 1P optics must not emit mode-14 frosted quads"
        );
        let txt_opt = decode_rendered_text(&v_opt);
        for expected in [
            "СТВОЛ РАЗОРВАН",
            "СУО ВЫВЕДЕНА",
            "ОПОРЫ ПОВРЕЖД.",
            "ПАКЕТ ВЫВЕДЕН",
            "УГРОЗА КАБИНЕ",
            "ДЗ СБИТО: 4",
        ] {
            assert!(
                txt_opt.contains(expected),
                "missing vehicle damage flag `{expected}` in:\n{txt_opt}"
            );
        }

        // Inside 1P MLRS quadrant optics, EXT_FLAG_CAB_HAZARD stays deduplicated (MlrsQuadrant shows ЗОНА КАБИНЫ).
        let catalog =
            VehicleSpecCatalog::load_from_assets(&crate::vehicle::catalog::default_assets_root());
        let grad_spec = catalog.get("bm21_grad").expect("bm21_grad spec").clone();
        let st_mlrs = ExtractedHudState {
            seated_vehicle: Some(ClientVehicleRecord {
                vehicle_id: 62,
                spec_id: "bm21_grad".to_owned(),
                ext_flags: EXT_FLAG_CAB_HAZARD | EXT_FLAG_POD_DISABLED,
                reload_progress: 1.0,
                ..ClientVehicleRecord::default()
            }),
            seated_spec: Some(grad_spec),
            seated_seat_id: "driver_main".to_owned(),
            first_person_optics: true,
            zoom_factor: 1.0,
            active_fov_deg: 70.0,
            ..ExtractedHudState::default()
        };
        let (v_mlrs, _) =
            build_vehicle_hud_vertices(&st_mlrs, 1280.0, 720.0, None, [0; 3], false, false, false);
        assert_in_bounds(&v_mlrs, "mlrs_damage_flags_1p");
        let txt_mlrs = decode_rendered_text(&v_mlrs);
        assert!(txt_mlrs.contains("ПАКЕТ ВЫВЕДЕН"), "{txt_mlrs}");
        assert!(txt_mlrs.contains("ЗОНА КАБИНЫ"), "{txt_mlrs}");
        assert!(
            !txt_mlrs.contains("УГРОЗА КАБИНЕ"),
            "1P MLRS optic must not duplicate cab hazard badge:\n{txt_mlrs}"
        );

        // Combat armor HUD stays cleanly suppressed while seated in a vehicle.
        st.tactical.gear = Some(sector0_protocol::messages::PlayerGearSyncMsg {
            entity_id: 1,
            helmet_id: "helmet_6b47".to_owned(),
            helmet_dur_q: 0,
            vest_id: "vest_6b45".to_owned(),
            vest_dur_q: 200,
            front_plate_id: "plate_ceramic_4".to_owned(),
            front_plate_dur_q: 0,
            back_plate_id: String::new(),
            back_plate_dur_q: 0,
            backpack_id: String::new(),
            gear_flags: 0,
            active_action_kind: sector0_protocol::messages::GEAR_ACTION_NONE,
            active_action_progress_q: 0,
            total_gear_kg_q: 500,
        });
        let (v_seated, _) =
            build_vehicle_hud_vertices(&st, 1280.0, 720.0, None, [0; 3], false, false, false);
        let txt_seated = decode_rendered_text(&v_seated);
        assert!(!txt_seated.contains("ШЛМ"), "combat armor HUD leaked into vehicle HUD");

        // SpotFeedbackTracker: < 3s active, >= 3s expires, re-triggers on identical repeat packet.
        let mut tracker = SpotFeedbackTracker::default();
        assert!(tracker.update(None, "", 0, 1.0).is_none());
        let miss = SpotFeedbackMsg {
            hit: false,
            cooldown_s: 0.0,
            target_id: None,
            target_pos: None,
        };
        let (fb, ttl) = tracker
            .update(Some(miss), "SpotFeedback(hit=false)", 1, 10.0)
            .expect("first spot feedback must show");
        assert_eq!(fb, miss);
        assert!((ttl - 3.0).abs() < 1e-4);
        assert!(tracker.update(Some(miss), "VehicleTelemetry", 2, 12.5).is_some());
        assert!(tracker.update(Some(miss), "VehicleTelemetry", 3, 13.1).is_none());
        // Identical repeat miss packet re-triggers banner cleanly.
        assert!(
            tracker
                .update(Some(miss), "SpotFeedback(hit=false)", 4, 15.0)
                .is_some()
        );
        tracker.reset();
        assert!(tracker.update(None, "", 4, 15.1).is_none());
    }
}
