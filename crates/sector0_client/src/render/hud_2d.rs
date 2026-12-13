use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::ViewTarget;
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Mat4, Vec3};
use mcrs_minecraft_client_gui::health_hud::HealthLayer;
use mcrs_minecraft_client_gui::hotbar::HotbarLayer;
use mcrs_minecraft_client_options::{ClientOptions, VIEW_DISTANCE_DEFAULT};
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_engine_item::{Selected, Slots};
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_gui_scene::{GuiLayer, GuiPhase};
use mcrs_minecraft_gui_screen::WorldShown;
use mcrs_minecraft_item_component::{Count, CustomData, Kind};
use mcrs_minecraft_nbt::tag::NbtTag;
use mcrs_minecraft_render::FrameView;
use sector0_data::ShellKind;
use sector0_data::vehicle::{ReticleStyle, VehicleSpec};
use sector0_protocol::messages::{
    FLAG_FIRE_ACTIVE, ImpactKind, LifeStateKind, MedicalDetailedStateMsg,
    MedicalInspectSnapshotMsg, MedicalSessionAckMsg, MedicalStateMsg, XRayHitMsg,
};

use crate::infantry::catalog::ClientWeaponCatalog;
use crate::infantry::control::{MED_TREATMENT_ITEMS, active_weapon_state};
use crate::infantry::state::{InfantryControlState, medical_state_should_show_hud};
use crate::menu::{MenuAction, MenuFocusField, Sector0MenuState, build_menu_layout};
use crate::protocol_bridge::{ClientVehicleRecord, Sector0ClientWorldState};
use crate::render::config::OpticsMode;
use crate::render::post_chain::run_post_chain;
use crate::render::xray_pip::{XRayPipTargets, has_any_body_injury};
use crate::tactical::artillery::{ArtilleryMapState, ArtilleryTheme};
use crate::tactical::gear_ui::{GearUiState, active_backpack, active_local_gear, active_mag_pack};
use crate::tactical::hud_draw::{ExtractedTacticalHud, draw_tactical_hud_2d};
use crate::tactical::radio_ew::RadioEwState;
use crate::tactical::uav::{
    UavCameraKind, UavControlState, active_uav_record, active_uav_telemetry,
};
use crate::vehicle::camera::vehicle_boresight_pose;
use crate::vehicle::catalog::{
    VehicleSpecCatalog, active_shell_for_slot, find_optic_for_seat, primary_weapon,
};
use crate::vehicle::control::{
    VehicleCameraMode, VehicleControlState, find_boardable_vehicle, mc_look_dir,
};
use crate::vehicle::reticle::{
    RANGE_LADDER_METERS, compute_optics_circle_radius, drop_pixels, project_gunner_lead_pixels,
    project_relative_to_screen,
};

const MAX_HUD_VERTS: usize = 32_768;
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

#[derive(Clone, Debug)]
struct HotbarSlotVisual {
    item_id: String,
    count: u8,
    mag_rounds: Option<i32>,
    med_charges: Option<i32>,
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
}

#[derive(Clone, Debug)]
struct ExtractedMenuHud {
    server_input: String,
    username_input: String,
    view_distance: u8,
    focus_server: bool,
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
    gunner_lead_yaw_deg: f32,
    gunner_lead_pitch_deg: f32,
    last_aim_world: [f32; 3],
    selected_ammo_slot: u8,
    headlights_on: bool,
    stabilizer_on: bool,
    ess_on: bool,
    hunter_killer_active: bool,
    optic_smoke_veil_s: f32,
    boarding_prompt: Option<String>,
    infantry_toast: Option<(String, [f32; 4], f32)>,
    infantry_mounted_ads: bool,
    infantry_ads_progress: f32,
    infantry_optic_id: String,
    infantry_optic_mag: f32,
    infantry_nvg_active: bool,
    infantry_medical: Option<MedicalStateMsg>,
    infantry_medical_detailed: Option<MedicalDetailedStateMsg>,
    infantry_med_inspect_open: bool,
    infantry_med_selected_zone: usize,
    infantry_med_selected_item_idx: usize,
    infantry_med_inspect: Option<MedicalInspectSnapshotMsg>,
    infantry_med_session: Option<MedicalSessionAckMsg>,
    hotbar_slots: [Option<HotbarSlotVisual>; 9],
    selected_hotbar_slot: u8,
    player_connected: bool,
    is_spectator: bool,
    latest_xray_hit: Option<(XRayHitMsg, f32)>,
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
            gunner_lead_yaw_deg: 0.0,
            gunner_lead_pitch_deg: 0.0,
            last_aim_world: [0.0; 3],
            selected_ammo_slot: 0,
            headlights_on: false,
            stabilizer_on: true,
            ess_on: false,
            hunter_killer_active: false,
            optic_smoke_veil_s: 0.0,
            boarding_prompt: None,
            infantry_toast: None,
            infantry_mounted_ads: false,
            infantry_ads_progress: 0.0,
            infantry_optic_id: String::new(),
            infantry_optic_mag: 1.0,
            infantry_nvg_active: false,
            infantry_medical: None,
            infantry_medical_detailed: None,
            infantry_med_inspect_open: false,
            infantry_med_selected_zone: 1,
            infantry_med_selected_item_idx: 0,
            infantry_med_inspect: None,
            infantry_med_session: None,
            hotbar_slots: std::array::from_fn(|_| None),
            selected_hotbar_slot: 0,
            player_connected: false,
            is_spectator: false,
            latest_xray_hit: None,
            tactical: ExtractedTacticalHud::default(),
        }
    }
}

#[derive(Resource, Default)]
pub(crate) struct ExtractedHudRes(ExtractedHudState);

#[derive(Resource)]
pub(crate) struct Hud2dPipeline {
    pipeline: wgpu::RenderPipeline,
    format: wgpu::TextureFormat,
    bgl: wgpu::BindGroupLayout,
    uniform_buf: wgpu::Buffer,
    vb: wgpu::Buffer,
    font_view: wgpu::TextureView,
    med_icons_view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    pip_sampler: wgpu::Sampler,
    empty_pip_view: wgpu::TextureView,
    _empty_pip_tex: wgpu::Texture,
    _med_icons_tex: wgpu::Texture,
}

pub struct Sector0Hud2dPlugin;

impl Plugin for Sector0Hud2dPlugin {
    fn build(&self, app: &mut App) {
        // Suppress vanilla mcrs hearts/hotbar so Sector-0 olive infantry bottom HUD owns them
        // cleanly without disabling crosshair or chat.
        app.add_systems(
            PostUpdate,
            suppress_vanilla_mcrs_hud
                .after(GuiPhase::Draw)
                .before(GuiPhase::Batch),
        );

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedHudRes>()
            .add_systems(ExtractSchedule, extract_hud_state)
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

type VanillaHudLayerFilter = Or<(With<HotbarLayer>, With<HealthLayer>)>;

fn suppress_vanilla_mcrs_hud(mut layers: Query<&mut GuiLayer, VanillaHudLayerFilter>) {
    for mut layer in &mut layers {
        layer.redraw();
    }
}

fn extract_hud_state(main: Res<MainWorld>, mut out: ResMut<ExtractedHudRes>) {
    let mut state = ExtractedHudState::default();
    if main
        .get_resource::<WorldShown>()
        .is_some_and(|s| *s != WorldShown::Shown)
    {
        if let Some(menu) = main.get_resource::<Sector0MenuState>()
            && menu.visible
        {
            let vd = main
                .get_resource::<ClientOptions>()
                .and_then(|o| o.view_distance)
                .unwrap_or(VIEW_DISTANCE_DEFAULT);
            state.menu_overlay = Some(ExtractedMenuHud {
                server_input: menu.server_input.clone(),
                username_input: menu.username_input.clone(),
                view_distance: vd,
                focus_server: menu.focus == MenuFocusField::Server,
                status_text: menu.status_text.clone(),
                status_is_error: menu.status_is_error,
                connecting: menu.connecting,
                hovered: menu.hovered,
            });
        }
        out.0 = state;
        return;
    }
    let Some(ctrl) = main.get_resource::<VehicleControlState>() else {
        out.0 = state;
        return;
    };
    let Some(world_state) = main.get_resource::<Sector0ClientWorldState>() else {
        out.0 = state;
        return;
    };
    let catalog = main.get_resource::<VehicleSpecCatalog>();
    state.latest_xray_hit = world_state.latest_xray_hit.clone();
    state.infantry_med_inspect = world_state.latest_medical_inspect.clone();
    state.infantry_med_session = world_state.active_medical_session;

    // Resolve local player network id once (lives on the Connection entity, not the Player entity).
    let mut local_pid = None;
    for entity in main.iter_entities() {
        if let Some(j) = entity.get::<JoinedGame>() {
            local_pid = u32::try_from(j.player_id).ok();
            break;
        }
    }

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
        state.gunner_lead_yaw_deg = ctrl.gunner_lead_yaw_deg;
        state.gunner_lead_pitch_deg = ctrl.gunner_lead_pitch_deg;
        state.last_aim_world = ctrl.last_aim_world;
        state.selected_ammo_slot = ctrl.selected_ammo_slot;
        state.headlights_on = ctrl.headlights_on;
        state.stabilizer_on = ctrl.stabilizer_on;
        state.ess_on = ctrl.ess_on;
        state.hunter_killer_active = ctrl.hunter_killer_active;
        state.optic_smoke_veil_s = ctrl.optic_smoke_veil_s;
    } else {
        // On-foot player state: boarding prompt, real 9-slot hotbar inventory, medical X-Ray & metabolism.
        let mut ptf_opt = None;
        for entity in main.iter_entities() {
            if entity.contains::<Player>() {
                state.player_connected = true;
                if let Some(ptf) = entity.get::<PhysicsTransform>() {
                    ptf_opt = Some(*ptf);
                }
                if let Some(sel) = entity.get::<Selected>() {
                    state.selected_hotbar_slot = sel.0.min(8);
                }
                if let Some(gm) = entity.get::<PlayerGameMode>() {
                    state.is_spectator = gm.0 == GameMode::Spectator;
                }
                if let Some(slots) = entity.get::<Slots>() {
                    for (i, slot_out) in state.hotbar_slots.iter_mut().enumerate() {
                        if let Some(stack_ent) = slots.get(i)
                            && let Ok(ent_ref) = main.get_entity(stack_ent)
                        {
                            let count = ent_ref.get::<Count>().map_or(1, |c| c.get());
                            let kind_id = ent_ref.get::<Kind>().map_or(0, |k| k.0);
                            let mut item_id = String::new();
                            let mut mag_rounds = None;
                            let mut med_charges = None;
                            if let Some(cd) = ent_ref.get::<CustomData>() {
                                if let Some(s) = cd.0.get_string("sector0_item_id") {
                                    item_id = s.to_owned();
                                }
                                if let Some(NbtTag::ByteArray(bytes)) =
                                    cd.0.get("sector0_mag_rounds")
                                {
                                    mag_rounds =
                                        Some(bytes.iter().filter(|&&b| b > 0).count() as i32);
                                } else if let Some(r) = cd.0.get_int("sector0_mag_rounds") {
                                    mag_rounds = Some(r);
                                } else if let Some(r) = cd.0.get_int("sector0_ammo_count") {
                                    mag_rounds = Some(r);
                                }
                                if let Some(ch) = cd.0.get_int("sector0_med_charges") {
                                    med_charges = Some(ch);
                                }
                            }
                            if item_id.is_empty() && kind_id != 0 {
                                item_id = format!("vanilla_{kind_id}");
                            }
                            if !item_id.is_empty() {
                                *slot_out = Some(HotbarSlotVisual {
                                    item_id,
                                    count,
                                    mag_rounds,
                                    med_charges,
                                });
                            }
                        }
                    }
                }
                break;
            }
        }
        if let (Some(cat), Some(ptf)) = (catalog, ptf_opt) {
            let ppos = DVec3::new(ptf.translation.x, ptf.translation.y, ptf.translation.z);
            let look = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch());
            if let Some(vid) = find_boardable_vehicle(ppos, look, world_state, cat)
                && let Some(rec) = world_state.vehicles.get(&vid)
            {
                let name = cat
                    .get(&rec.spec_id)
                    .map(|s| s.display_name.to_ascii_uppercase())
                    .unwrap_or_else(|| rec.spec_id.to_ascii_uppercase());
                state.boarding_prompt = Some(format!("[E] ENTER {name}"));
            }
        }
        if let Some(inf) = main.get_resource::<InfantryControlState>() {
            if let Some(ref toast) = inf.toast {
                let alpha = (toast.remaining_s / 0.45).clamp(0.0, 1.0);
                state.infantry_toast = Some((toast.text.clone(), toast.color, alpha));
            }
            state.infantry_mounted_ads = inf.mounted && inf.ads_progress_01 > 0.5;
            state.infantry_ads_progress = inf.ads_progress_01;
            state.infantry_nvg_active = inf.infantry_nvg_active;
            state.infantry_med_inspect_open = inf.med_inspect_open;
            state.infantry_med_selected_zone = inf.med_selected_zone;
            state.infantry_med_selected_item_idx = inf.med_selected_item_idx;
            if let Some(ws) = active_weapon_state(world_state, inf) {
                state.infantry_optic_id = ws.equipped_attachments[0].clone();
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
            state.tactical.uav_zoom = uav.current_zoom(kind);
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
        state.tactical.uav_tablet_from_launcher = uav.opened_from_launcher_id.is_some();
        state.tactical.uav_tablet_cursor_px = uav.last_cursor_px;
        state.tactical.uav_tablet_carries_puma = uav.carries_rq20_puma;
        for entity in main.iter_entities() {
            if entity.contains::<mcrs_minecraft_client_world::player::Player>()
                && let Some(ptf) =
                    entity.get::<mcrs_minecraft_engine_world::entity::physics::Transform>()
            {
                state.tactical.uav_tablet_player_pos =
                    [ptf.translation.x, ptf.translation.y, ptf.translation.z];
                break;
            }
        }
        state.tactical.uav_all_launchers = world_state.uav_launchers.values().cloned().collect();
        state.tactical.uav_all_strategic = world_state
            .uavs
            .values()
            .filter(|r| r.team_id == 1 && crate::tactical::uav::is_strategic_uav_spec(&r.spec_id))
            .cloned()
            .collect();
        state.tactical.uav_launcher_open = uav.launcher_panel_open;
        state.tactical.uav_launcher = uav
            .active_launcher_id
            .and_then(|id| world_state.uav_launchers.get(&id).cloned());
        if let Some(ref live) = state.tactical.uav_live
            && let Some(fib) = world_state.fiber_filaments.get(&live.uav_id)
        {
            state.tactical.uav_fiber_nodes = fib.nodes.clone();
        } else if let Some(fib) = world_state.fiber_filaments.values().next() {
            state.tactical.uav_fiber_nodes = fib.nodes.clone();
        }
    }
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
        if let Some(ref sample) = arty.qa.sample_tile {
            state.tactical.arty_sat_tiles.push(sample.clone());
        } else {
            let cx = (arty.center_x / 64.0).floor() as i32;
            let cz = (arty.center_z / 64.0).floor() as i32;
            for dz in -1..=1 {
                for dx in -1..=1 {
                    if let Some(tile) = world_state.map_tiles.get(&(cx + dx, cz + dz)) {
                        state.tactical.arty_sat_tiles.push(tile.clone());
                    }
                }
            }
        }
    }
    if let Some(radio) = main.get_resource::<RadioEwState>() {
        state.tactical.radio_panel_open = radio.radio_panel_open;
        state.tactical.ew_panel_open = radio.ew_panel_open;
        state.tactical.radio_power = radio.handheld_power;
        state.tactical.radio_squelch = radio.handheld_squelch;
        state.tactical.radio_freq_khz = radio.handheld_freq_khz;
        state.tactical.radio_vol_01 = radio.handheld_vol_01;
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
        state.tactical.gear_selected_row = gear_ui.selected_row;
        state.tactical.gear_selected_bp_slot = gear_ui.selected_bp_slot;
        state.tactical.gear_customize_slot = gear_ui.customize_slot;
        state.tactical.gear_customize_candidate_slot = gear_ui.customize_candidate_slot;
        state.tactical.gear = active_local_gear(world_state, gear_ui, local_pid).cloned();
        state.tactical.backpack = active_backpack(world_state, gear_ui).cloned();
        state.tactical.mag_pack = active_mag_pack(world_state, gear_ui).cloned();
        if let Some(inf) = main.get_resource::<InfantryControlState>()
            && let Some(ws) = active_weapon_state(world_state, inf)
        {
            state.tactical.active_weapon_attachments = ws.equipped_attachments.clone();
        }
    }

    out.0 = state;
}

/// Maps ASCII `32..96`, Cyrillic `'А'..='Я'`, `'Ё'`, `'°'`, `'—'` into the 16×8 glyph atlas.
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
    } else if up == 'Ё' {
        Some(96)
    } else if up == '°' {
        Some(97)
    } else if up == '—' || up == '–' {
        Some(98)
    } else {
        None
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
    bytes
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
        if self.verts.len() + 6 > MAX_HUD_VERTS {
            return;
        }
        let v0 = HudVertex {
            pos_px: [x0, y0],
            uv: uv0,
            color,
            mode,
        };
        let v1 = HudVertex {
            pos_px: [x1, y0],
            uv: [uv1[0], uv0[1]],
            color,
            mode,
        };
        let v2 = HudVertex {
            pos_px: [x1, y1],
            uv: uv1,
            color,
            mode,
        };
        let v3 = HudVertex {
            pos_px: [x0, y1],
            uv: [uv0[0], uv1[1]],
            color,
            mode,
        };
        self.verts.extend_from_slice(&[v0, v1, v2, v0, v2, v3]);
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

    fn push_tri(&mut self, p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], color: [f32; 4]) {
        if self.verts.len() + 3 > MAX_HUD_VERTS {
            return;
        }
        let mk = |pos_px| HudVertex {
            pos_px,
            uv: [0.0, 0.0],
            color,
            mode: 0.0,
        };
        self.verts.extend_from_slice(&[mk(p0), mk(p1), mk(p2)]);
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
        // Octagonal chamfered fill: center band + top/bottom strips + 4 corner triangles.
        self.rect(x, y + c, w, (h - 2.0 * c).max(0.0), fill);
        if c > 0.2 {
            self.rect(x + c, y, (w - 2.0 * c).max(0.0), c, fill);
            self.rect(x + c, y + h - c, (w - 2.0 * c).max(0.0), c, fill);
            self.push_tri([x + c, y], [x + c, y + c], [x, y + c], fill);
            self.push_tri([x + w - c, y], [x + w, y + c], [x + w - c, y + c], fill);
            self.push_tri([x, y + h - c], [x + c, y + h - c], [x + c, y + h], fill);
            self.push_tri(
                [x + w - c, y + h - c],
                [x + w, y + h - c],
                [x + w - c, y + h],
                fill,
            );
        }
        // Crisp chamfered perimeter border.
        let pts = [
            [x + c, y],
            [x + w - c, y],
            [x + w, y + c],
            [x + w, y + h - c],
            [x + w - c, y + h],
            [x + c, y + h],
            [x, y + h - c],
            [x, y + c],
        ];
        for i in 0..8 {
            let a = pts[i];
            let b = pts[(i + 1) % 8];
            self.line(a[0], a[1], b[0], b[1], border_w, border);
        }
    }

    pub(crate) fn text(&mut self, mut x: f32, y: f32, scale: f32, text: &str, color: [f32; 4]) {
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
                self.push_quad(x, y, x + gw, y + gh, [u0, v0], [u1, v1], color, 1.0);
            }
            x += adv;
        }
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
        _ => spec_id.replace('_', " ").to_ascii_uppercase(),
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

fn draw_icon_water(b: &mut HudBatch, cx: f32, cy: f32, col: [f32; 4]) {
    b.push_tri(
        [cx, cy - 7.0],
        [cx + 5.0, cy + 1.0],
        [cx - 5.0, cy + 1.0],
        col,
    );
    b.rect(cx - 4.5, cy + 0.5, 9.0, 4.5, col);
    b.rect(cx - 3.0, cy + 4.5, 6.0, 2.0, col);
}

fn draw_icon_food(b: &mut HudBatch, cx: f32, cy: f32, col: [f32; 4]) {
    b.rect(cx - 6.0, cy - 5.0, 12.0, 3.0, col);
    b.rect(cx - 6.0, cy - 1.0, 12.0, 3.0, col);
    b.rect(cx - 6.0, cy + 3.0, 12.0, 3.0, col);
}

fn draw_hotbar_item_icon(b: &mut HudBatch, cx: f32, cy: f32, item_id: &str, col: [f32; 4]) {
    let lo = item_id.to_ascii_lowercase();
    // Match magazines and ammo boxes before weapon prefixes (e.g. `mag_ak12_30` contains `ak12`).
    if lo.contains("mag_") || lo.contains("magazine") {
        // Curved tactical magazine silhouette.
        b.line(cx + 2.0, cy - 10.0, cx + 0.5, cy + 1.0, 5.5, col);
        b.line(cx + 0.5, cy + 1.0, cx - 3.5, cy + 10.0, 5.5, col);
    } else if lo.contains("ammo") {
        // Ammo box silhouette.
        b.rect(cx - 9.0, cy - 4.5, 18.0, 12.0, col);
        b.rect(cx - 5.0, cy - 7.0, 10.0, 2.5, col);
        b.rect(cx - 5.5, cy - 0.5, 11.0, 2.0, OLIVE_BG_DARK);
    } else if lo.contains("ak12")
        || lo.contains("m4a1")
        || lo.contains("awm")
        || lo.contains("svds")
    {
        // Assault / sniper rifle silhouette.
        b.rect(cx - 14.0, cy - 2.0, 22.0, 4.0, col);
        b.rect(cx + 8.0, cy - 1.0, 10.0, 2.0, col);
        b.rect(cx - 18.0, cy - 1.5, 5.0, 5.5, col);
        b.line(cx - 3.0, cy + 2.0, cx - 5.5, cy + 8.0, 2.6, col);
        b.line(cx + 2.5, cy + 2.0, cx + 5.0, cy + 9.0, 3.0, col);
        b.rect(cx - 4.0, cy - 4.5, 6.0, 2.5, col);
    } else if lo.contains("glock") || lo.contains("deagle") || lo.contains("pistol") {
        b.rect(cx - 8.0, cy - 4.0, 16.0, 4.5, col);
        b.line(cx - 5.0, cy + 0.5, cx - 7.5, cy + 8.5, 3.6, col);
    } else if lo.contains("ifak")
        || lo.contains("med")
        || lo.contains("cms")
        || lo.contains("bandage")
        || lo.contains("tourniquet")
        || lo.contains("splint")
        || lo.contains("morphine")
        || lo.contains("analgin")
        || lo.contains("adrenaline")
        || lo.contains("plaster")
    {
        // Tactical medkit pouch with carved cross.
        b.rect(cx - 10.0, cy - 6.0, 20.0, 13.0, col);
        b.rect(cx - 4.0, cy - 9.0, 8.0, 3.0, col);
        b.rect(cx - 1.5, cy - 3.5, 3.0, 8.0, OLIVE_BG_DARK);
        b.rect(cx - 4.0, cy - 1.0, 8.0, 3.0, OLIVE_BG_DARK);
    } else if lo.contains("water") || lo.contains("canteen") || lo.contains("drink") {
        // Military water canteen silhouette.
        b.rect(cx - 6.5, cy - 3.5, 13.0, 12.5, col);
        b.rect(cx - 3.0, cy - 8.0, 6.0, 4.5, col);
        b.rect(cx - 4.0, cy - 9.5, 8.0, 2.0, col);
    } else if lo.contains("mre")
        || lo.contains("ration")
        || lo.contains("tushonka")
        || lo.contains("bar")
    {
        // MRE / field ration pouch silhouette.
        b.line(cx - 9.0, cy + 4.0, cx + 9.0, cy - 4.0, 9.0, col);
        b.line(cx - 6.0, cy + 2.5, cx + 6.0, cy - 2.5, 1.5, OLIVE_BG_DARK);
    } else if lo.contains("radio")
        || lo.contains("jammer")
        || lo.contains("uav")
        || lo.contains("fpv")
    {
        // Tactical radio / controller with tall antenna.
        b.rect(cx - 5.5, cy - 3.0, 11.0, 13.0, col);
        b.rect(cx + 2.0, cy - 14.0, 2.2, 11.0, col);
        b.rect(cx - 3.5, cy - 0.5, 7.0, 4.0, OLIVE_BG_DARK);
    } else if lo.contains("grenade") || lo.contains("m67") || lo.contains("f1_") {
        b.rect(cx - 5.0, cy - 3.0, 10.0, 11.0, col);
        b.rect(cx - 2.5, cy - 7.5, 5.0, 4.5, col);
        b.line(cx + 2.5, cy - 6.0, cx + 6.5, cy + 1.0, 1.6, col);
    } else {
        // Generic item / block silhouette.
        b.rect(cx - 7.5, cy - 7.5, 15.0, 15.0, col);
        b.rect_outline(cx - 7.5, cy - 7.5, 15.0, 15.0, 1.4, OLIVE_BG_DARK);
    }
}

#[allow(clippy::too_many_arguments)]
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
    let mut b = HudBatch::new();
    let cx = w * 0.5;
    let cy = h * 0.5;
    let mut aperture_u = [cx, cy, compute_optics_circle_radius(w, h), 0.0];

    // Title / Multiplayer Connect Menu overlay rendered directly into the 2D HUD pass over the
    // mcrs panorama whenever the world is hidden. Uses `build_menu_layout(w, h)` 1:1 with `menu.rs`.
    if let Some(ref m) = st.menu_overlay {
        let layout = build_menu_layout(w, h);
        let p = layout.panel;
        b.chamfered_panel(
            p.x,
            p.y,
            p.w,
            p.h,
            10.0,
            [0.085, 0.105, 0.068, 0.90],
            OLIVE_BORDER_SEL,
            2.0,
        );
        b.text_centered(
            p.x + p.w * 0.5,
            p.y + 18.0,
            2.1,
            "SECTOR-0 // MULTIPLAYER CONNECT",
            CREAM_TEXT,
        );
        b.rect(p.x + 20.0, p.y + 44.0, p.w - 40.0, 1.5, OLIVE_DIVIDER);

        // Server input field
        let sf = layout.server_field;
        let srv_hovered = m.hovered == Some(MenuAction::FocusServer);
        let srv_bg = if m.focus_server {
            [0.12, 0.15, 0.085, 0.95]
        } else if srv_hovered {
            [0.11, 0.13, 0.08, 0.92]
        } else {
            OLIVE_BG_DARK
        };
        let srv_border = if m.focus_server || srv_hovered {
            OLIVE_BORDER_SEL
        } else {
            OLIVE_BORDER
        };
        b.chamfered_panel(sf.x, sf.y, sf.w, sf.h, 5.0, srv_bg, srv_border, 1.6);
        b.text(
            sf.x + 12.0,
            sf.y + 13.0,
            1.65,
            &format!(
                "SERVER: {}{}",
                m.server_input,
                if m.focus_server { "_" } else { "" }
            ),
            CREAM_TEXT,
        );

        // Callsign input field
        let uf = layout.username_field;
        let usr_hovered = m.hovered == Some(MenuAction::FocusUsername);
        let usr_bg = if !m.focus_server {
            [0.12, 0.15, 0.085, 0.95]
        } else if usr_hovered {
            [0.11, 0.13, 0.08, 0.92]
        } else {
            OLIVE_BG_DARK
        };
        let usr_border = if !m.focus_server || usr_hovered {
            OLIVE_BORDER_SEL
        } else {
            OLIVE_BORDER
        };
        b.chamfered_panel(uf.x, uf.y, uf.w, uf.h, 5.0, usr_bg, usr_border, 1.6);
        b.text(
            uf.x + 12.0,
            uf.y + 13.0,
            1.65,
            &format!(
                "CALLSIGN: {}{}",
                m.username_input,
                if !m.focus_server { "_" } else { "" }
            ),
            CREAM_TEXT,
        );

        // Render distance row + interactive buttons (-, +, 12, 32, 50)
        let cr = layout.chunks_row;
        b.chamfered_panel(cr.x, cr.y, cr.w, cr.h, 5.0, OLIVE_BG, OLIVE_BORDER, 1.3);
        b.text(
            cr.x + 12.0,
            cr.y + 13.0,
            1.55,
            &format!("CHUNKS: {} (MAX 96)", m.view_distance),
            CREAM_TEXT,
        );
        for btn in &layout.chunk_buttons {
            let active_preset =
                matches!(btn.action, MenuAction::SetViewDist(v) if v == m.view_distance);
            let hovered = m.hovered == Some(btn.action);
            let bg = if active_preset {
                OLIVE_BG_SEL
            } else if hovered {
                [0.20, 0.24, 0.14, 0.95]
            } else {
                OLIVE_BG_DARK
            };
            let border = if active_preset || hovered {
                OLIVE_BORDER_SEL
            } else {
                OLIVE_BORDER
            };
            b.chamfered_panel(
                btn.rect.x, btn.rect.y, btn.rect.w, btn.rect.h, 3.0, bg, border, 1.3,
            );
            b.text_centered(
                btn.rect.x + btn.rect.w * 0.5,
                btn.rect.y + 9.0,
                1.45,
                btn.label,
                CREAM_TEXT,
            );
        }

        // Primary CONNECT button & QUIT button
        let cb = layout.connect_btn;
        let c_hovered = m.hovered == Some(MenuAction::Connect);
        let c_bg = if m.connecting {
            [0.26, 0.24, 0.11, 0.95]
        } else if c_hovered {
            [0.28, 0.36, 0.19, 0.98]
        } else {
            [0.22, 0.30, 0.15, 0.95]
        };
        b.chamfered_panel(
            cb.x,
            cb.y,
            cb.w,
            cb.h,
            6.0,
            c_bg,
            OLIVE_BORDER_SEL,
            if c_hovered { 2.2 } else { 1.7 },
        );
        b.text_centered(
            cb.x + cb.w * 0.5,
            cb.y + 14.0,
            1.8,
            if m.connecting {
                "CONNECTING..."
            } else {
                "CONNECT [ENTER]"
            },
            CREAM_TEXT,
        );

        let qb = layout.quit_btn;
        let q_hovered = m.hovered == Some(MenuAction::Quit);
        let q_bg = if q_hovered {
            [0.34, 0.16, 0.12, 0.96]
        } else {
            OLIVE_BG_DARK
        };
        let q_border = if q_hovered {
            XRAY_TERRACOTTA
        } else {
            OLIVE_BORDER
        };
        b.chamfered_panel(qb.x, qb.y, qb.w, qb.h, 6.0, q_bg, q_border, 1.5);
        b.text_centered(
            qb.x + qb.w * 0.5,
            qb.y + 14.0,
            1.7,
            "QUIT",
            if q_hovered { CREAM_TEXT } else { CREAM_MUTED },
        );

        // Status / Error banner (2-line wrap so long network errors stay inside the panel)
        let sb = layout.status_box;
        let status_bg = if m.status_is_error {
            [0.22, 0.08, 0.06, 0.92]
        } else {
            [0.07, 0.09, 0.055, 0.86]
        };
        let status_border = if m.status_is_error {
            XRAY_TERRACOTTA
        } else {
            OLIVE_DIVIDER
        };
        let status_col = if m.status_is_error {
            [0.98, 0.56, 0.44, 1.0]
        } else if m.connecting {
            [0.95, 0.86, 0.48, 1.0]
        } else {
            CREAM_MUTED
        };
        b.chamfered_panel(sb.x, sb.y, sb.w, sb.h, 4.0, status_bg, status_border, 1.2);
        let max_chars = ((sb.w - 20.0) / (6.0 * 1.3)).floor().max(24.0) as usize;
        let status_chars: Vec<char> = m.status_text.chars().collect();
        if status_chars.len() <= max_chars {
            b.text_centered(
                sb.x + sb.w * 0.5,
                sb.y + 18.0,
                1.3,
                &m.status_text,
                status_col,
            );
        } else {
            let split = status_chars[..max_chars]
                .iter()
                .rposition(|&c| c == ' ')
                .unwrap_or(max_chars);
            let line1: String = status_chars[..split].iter().collect();
            let rest_start = if split < status_chars.len() && status_chars[split] == ' ' {
                split + 1
            } else {
                split
            };
            let line2: String = status_chars[rest_start..].iter().take(max_chars).collect();
            b.text_centered(sb.x + sb.w * 0.5, sb.y + 10.0, 1.25, &line1, status_col);
            b.text_centered(sb.x + sb.w * 0.5, sb.y + 27.0, 1.25, &line2, status_col);
        }

        b.text_centered(
            p.x + p.w * 0.5,
            p.y + p.h - 22.0,
            1.25,
            "[TAB] SWITCH FIELD   [ENTER] CONNECT   [DEL] CLEAR",
            CREAM_MUTED,
        );
        return (b.verts, aperture_u);
    }

    // Slice 4 fullscreen tactical modes (live UAV feed, UAV Mission Tablet, or Artillery Map) take precedence.
    if st.tactical.uav_live.is_some()
        || st.tactical.uav_impact_static
        || st.tactical.arty_open
        || st.tactical.uav_tablet_open
    {
        draw_tactical_hud_2d(&mut b, &st.tactical, w, h, clip_from_rel, cam_sec);
        return (b.verts, aperture_u);
    }

    if st.seated_vehicle.is_none() {
        draw_infantry_hud_2d(&mut b, st, w, h, med_pip_active);
        if st.tactical.has_any_overlay() {
            draw_tactical_hud_2d(&mut b, &st.tactical, w, h, clip_from_rel, cam_sec);
        }
        return (b.verts, aperture_u);
    }

    let Some(rec) = &st.seated_vehicle else {
        return (b.verts, aperture_u);
    };
    let spec = st.seated_spec.as_ref();
    let optic =
        spec.and_then(|s| find_optic_for_seat(s, &st.seated_seat_id, st.hunter_killer_active));
    let shell = spec.and_then(|s| active_shell_for_slot(s, rec.loaded_ammo_slot));
    let muzzle_vel = shell.map(|s| s.muzzle_velocity_mps).unwrap_or(1650.0);
    let drag_coeff = shell.map(|s| s.drag_coeff).unwrap_or(0.00012);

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
        let ret_col = match (st.sensor_mode, style) {
            (OpticsMode::FlirWhiteHot, _) => [0.25, 0.95, 0.45, 0.92],
            (OpticsMode::FlirBlackHot, _) => [0.95, 0.35, 0.20, 0.92],
            (_, ReticleStyle::RuSosna | ReticleStyle::RuArtillery) => [1.0, 0.35, 0.15, 0.92],
            (_, ReticleStyle::NatoLeopard) => [0.95, 0.97, 1.0, 0.90],
            (_, ReticleStyle::RuTshsm) => [1.0, 0.78, 0.22, 0.92],
            _ => [0.22, 1.0, 0.42, 0.92],
        };
        let ap_r = aperture_u[2];
        // Java-parity optical corner framing brackets inside the aperture.
        let br_x = ap_r * 0.58;
        let br_y = ap_r * 0.42;
        let br_l = 18.0;
        let br_col = [ret_col[0], ret_col[1], ret_col[2], 0.48];
        for (sx, sy) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            let bx = cx + sx * br_x;
            let by = cy + sy * br_y;
            b.line(bx, by, bx - sx * br_l, by, 1.4, br_col);
            b.line(bx, by, bx, by - sy * br_l, 1.4, br_col);
        }
        // Horizontal stadia lines & center reticle (Abrams GPS uses open center cross, matching Java).
        b.line(cx - ap_r * 0.65, cy, cx - 14.0, cy, 1.8, ret_col);
        b.line(cx + 14.0, cy, cx + ap_r * 0.65, cy, 1.8, ret_col);
        b.line(cx, cy - ap_r * 0.38, cx, cy - 12.0, 1.8, ret_col);
        if matches!(style, ReticleStyle::NatoAbrams | ReticleStyle::NatoLeopard) {
            b.line(cx - 10.0, cy, cx - 3.5, cy, 1.8, ret_col);
            b.line(cx + 3.5, cy, cx + 10.0, cy, 1.8, ret_col);
            b.line(cx, cy - 10.0, cx, cy - 3.5, 1.8, ret_col);
            b.line(cx, cy + 3.5, cx, cy + 10.0, 1.8, ret_col);
        } else {
            // Russian / generic central aiming chevron.
            b.line(cx - 8.0, cy + 7.0, cx, cy, 2.0, ret_col);
            b.line(cx + 8.0, cy + 7.0, cx, cy, 2.0, ret_col);
        }
        // Stadia ticks
        for m in 1..=4 {
            let off = m as f32 * 36.0;
            let th = if m % 2 == 0 { 8.0 } else { 4.5 };
            b.line(cx - off, cy - th, cx - off, cy + th, 1.5, ret_col);
            b.line(cx + off, cy - th, cx + off, cy + th, 1.5, ret_col);
        }

        // Ballistic drop ladder (400..2000m).
        let ladder_bottom = cy + ap_r * 0.80;
        let mut last_y = cy + 12.0;
        for &range_m in &RANGE_LADDER_METERS {
            let dp = drop_pixels(range_m, muzzle_vel, drag_coeff, st.active_fov_deg, h);
            let y = cy + dp;
            if y > cy + 10.0 && y < ladder_bottom {
                let half_tick = if (range_m as i32) % 800 == 0 {
                    16.0
                } else {
                    10.0
                };
                b.line(cx - half_tick, y, cx + half_tick, y, 1.6, ret_col);
                let label = format!("{}", (range_m / 100.0) as i32);
                b.text(cx + half_tick + 6.0, y - 5.0, 1.5, &label, ret_col);
                last_y = y;
            }
        }
        b.line(cx, cy + 8.0, cx, last_y.max(cy + 40.0), 1.4, ret_col);

        // LRF distance marker.
        if let Some(lrf_m) = rec.lrf_distance_m {
            let zeroed = rec.lrf_zero_m.is_some();
            if zeroed {
                let c = [0.25, 0.92, 1.0, 0.95];
                b.line(cx - 24.0, cy, cx - 12.0, cy, 2.2, c);
                b.line(cx + 12.0, cy, cx + 24.0, cy, 2.2, c);
                b.text(cx + 28.0, cy - 18.0, 1.8, &format!("{:.0}M FCS", lrf_m), c);
            } else {
                let ly = (cy + drop_pixels(lrf_m, muzzle_vel, drag_coeff, st.active_fov_deg, h))
                    .clamp(cy, ladder_bottom);
                let c = [1.0, 0.78, 0.22, 0.95];
                b.line(cx - 22.0, ly, cx + 22.0, ly, 2.0, c);
                b.text(cx + 26.0, ly - 6.0, 1.8, &format!("{:.0}M", lrf_m), c);
            }
        }

        // Reload progress arc around center.
        draw_reload_arc(&mut b, cx, cy, 14.0, rec.reload_progress);

        // Gunner mouse lead indicator ring.
        let (ldx, ldy) = project_gunner_lead_pixels(
            st.gunner_lead_yaw_deg,
            st.gunner_lead_pitch_deg,
            st.active_fov_deg,
            w,
            h,
        );
        if ldx.hypot(ldy) > 2.0 {
            let lc = [1.0, 1.0, 1.0, 0.78];
            for (a0, a1) in [(20.0, 70.0), (110.0, 160.0), (200.0, 250.0), (290.0, 340.0)] {
                b.arc(cx + ldx, cy + ldy, 8.0, a0, a1, 5, 1.6, lc);
            }
        }

        // Top optics station pill.
        let optic_name = optic
            .map(|o| o.id.to_ascii_uppercase())
            .unwrap_or_else(|| "GUNNER OPTIC".to_owned());
        let sensor_tag = match st.sensor_mode {
            OpticsMode::None => "DAY",
            OpticsMode::Nvg => "NVG",
            OpticsMode::FlirWhiteHot => "FLIR-W",
            OpticsMode::FlirBlackHot => "FLIR-B",
        };
        let header = format!("{optic_name}  {:.1}X  {sensor_tag}", st.zoom_factor);
        let hw = header.len() as f32 * 10.0 + 24.0;
        b.rect(cx - hw * 0.5, 58.0, hw, 24.0, [0.03, 0.05, 0.04, 0.78]);
        b.rect_outline(cx - hw * 0.5, 58.0, hw, 24.0, 1.2, ret_col);
        b.text_centered(cx, 64.0, 1.6, &header, ret_col);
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
            let (origin, bore_dir, _) =
                vehicle_boresight_pose(rec, spec, &st.seated_seat_id, st.hunter_killer_active);
            let target = origin + (bore_dir * 320.0).as_dvec3();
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
            let gun_col = [0.35, 1.0, 0.55, 0.92];
            b.arc(gun_x, gun_y, 9.0, 0.0, 360.0, 18, 1.8, gun_col);
            b.line(gun_x - 4.0, gun_y, gun_x + 4.0, gun_y, 1.5, gun_col);
            b.line(gun_x, gun_y - 4.0, gun_x, gun_y + 4.0, 1.5, gun_col);
            draw_reload_arc(&mut b, gun_x, gun_y, 12.5, rec.reload_progress);
        }
    }

    // 2. Top-Center Compact Numeric Heading Badge (`01-tank-approved.png`: `335°`).
    let cam_heading = (st.view_yaw_deg + 180.0).rem_euclid(360.0);
    let hdg_txt = format!("{:03}°", cam_heading.round() as i32 % 360);
    let badge_w = 78.0;
    let badge_h = 30.0;
    b.chamfered_panel(
        cx - badge_w * 0.5,
        12.0,
        badge_w,
        badge_h,
        6.0,
        OLIVE_BG,
        OLIVE_BORDER,
        1.4,
    );
    b.text_centered(cx, 20.0, 2.0, &hdg_txt, CREAM_TEXT);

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

    // 4. Bottom-Center: Exactly 3 Selectable Ammo Slots (`1`–`3`) with Shell Pictogram, Type,
    // Remaining Count, Highlighted Selection, and Thin Readiness/Reload Bar (`01-tank-approved.png`).
    let ammo_ids: Vec<&str> = spec
        .and_then(primary_weapon)
        .map(|w| w.ammo_ids.iter().map(String::as_str).collect())
        .unwrap_or_else(|| vec!["m829a4", "m830a1", "m908_he"]);
    let slot_count = ammo_ids.len().clamp(1, 3);
    let slot_w = (w * 0.145).clamp(156.0, 192.0);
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

    if st.tactical.has_any_overlay() {
        draw_tactical_hud_2d(&mut b, &st.tactical, w, h, clip_from_rel, cam_sec);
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

    // Bottom footer: `710 / 32 ММ` left, primary damaged module + % right in terracotta-red.
    b.text(
        x + 12.0,
        cur_y,
        1.45,
        &format!(
            "{:.0} / {:.0} ММ",
            xray.penetration_mm, xray.effective_armor_mm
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

    // Decode original Java `med_icons.png` (100x10 strip of ten 10x10 pixel-art injury sprites).
    let (icon_w, icon_h, icon_rgba) = image::load_from_memory(MED_ICONS_PNG)
        .map(|img| {
            let rgba = img.to_rgba8();
            let (iw, ih) = rgba.dimensions();
            (iw.max(1), ih.max(1), rgba.into_raw())
        })
        .unwrap_or_else(|_| (1, 1, vec![0u8, 0, 0, 0]));
    let med_icons_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sector0_hud_med_icons"),
        size: wgpu::Extent3d {
            width: icon_w,
            height: icon_h,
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
            texture: &med_icons_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &icon_rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(icon_w * 4),
            rows_per_image: Some(icon_h),
        },
        wgpu::Extent3d {
            width: icon_w,
            height: icon_h,
            depth_or_array_layers: 1,
        },
    );
    let med_icons_view = med_icons_tex.create_view(&wgpu::TextureViewDescriptor::default());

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

    Hud2dPipeline {
        pipeline,
        format,
        bgl,
        uniform_buf,
        vb,
        font_view,
        med_icons_view,
        sampler,
        pip_sampler,
        empty_pip_view,
        _empty_pip_tex: empty_pip_tex,
        _med_icons_tex: med_icons_tex,
    }
}

fn draw_infantry_hud_2d(
    b: &mut HudBatch,
    st: &ExtractedHudState,
    w: f32,
    h: f32,
    med_pip_active: bool,
) {
    let cx = w * 0.5;
    let cy = h * 0.5;

    // 1. Infantry ADS optical reticle (3D/collimator/ocular reticle, NEVER fullscreen black vehicle mask).
    if st.infantry_ads_progress > 0.55 && !st.infantry_optic_id.is_empty() {
        let a = ((st.infantry_ads_progress - 0.55) / 0.35).clamp(0.0, 1.0);
        let ret_col = if st.infantry_nvg_active {
            [0.35, 1.0, 0.52, 0.92 * a]
        } else {
            [1.0, 0.16, 0.14, 0.92 * a]
        };
        if st.infantry_optic_mag <= 1.5 {
            // 1x holographic / collimator reticle (1P87 / EOTech EXPS3): crisp dot + outer circle with 4 ticks.
            b.rect(cx - 1.5, cy - 1.5, 3.0, 3.0, ret_col);
            b.arc(
                cx,
                cy,
                19.0,
                0.0,
                360.0,
                32,
                1.4,
                [ret_col[0], ret_col[1], ret_col[2], 0.72 * a],
            );
            b.line(cx - 24.0, cy, cx - 15.0, cy, 1.4, ret_col);
            b.line(cx + 15.0, cy, cx + 24.0, cy, 1.4, ret_col);
            b.line(cx, cy - 24.0, cx, cy - 15.0, 1.4, ret_col);
            b.line(cx, cy + 15.0, cx, cy + 24.0, 1.4, ret_col);
        } else {
            // Magnified rifle optic (ACOG / PSO-1 / PMII / Kashtan): crisp ocular ring + BDC stadia.
            let r = (h * 0.27).clamp(110.0, 260.0);
            let dark = [0.05, 0.06, 0.06, 0.88 * a];
            b.arc(cx, cy, r, 0.0, 360.0, 64, 3.5, dark);
            b.arc(
                cx,
                cy,
                r + 4.5,
                0.0,
                360.0,
                64,
                5.0,
                [0.02, 0.02, 0.02, 0.65 * a],
            );
            // Fine horizontal/vertical stadia lines leaving center chevron clear.
            b.line(cx - r + 6.0, cy, cx - 14.0, cy, 1.5, dark);
            b.line(cx + 14.0, cy, cx + r - 6.0, cy, 1.5, dark);
            b.line(cx, cy + 14.0, cx, cy + r - 6.0, 1.5, dark);
            // Illuminated center chevron + BDC drop ticks.
            b.line(cx - 7.0, cy + 5.0, cx, cy - 2.0, 1.8, ret_col);
            b.line(cx, cy - 2.0, cx + 7.0, cy + 5.0, 1.8, ret_col);
            for (idx, dy) in [24.0_f32, 46.0, 72.0].into_iter().enumerate() {
                let hw = (10.0 - idx as f32 * 2.0).max(4.0);
                b.line(cx - hw, cy + dy, cx + hw, cy + dy, 1.3, dark);
            }
            let mag_lbl = format!("{:.0}X", st.infantry_optic_mag);
            b.text(
                cx + r - 38.0,
                cy - r + 14.0,
                1.6,
                &mag_lbl,
                [0.85, 0.92, 0.85, 0.78 * a],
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

    // 2c. Bottom Infantry HUD (`02-infantry-bottom-hud-only.png`): single olive container with
    // shared status row (HP bar + hydration + energy) directly above one compact row of 9 hotbar slots.
    if st.player_connected && !st.is_spectator && !st.infantry_med_inspect_open {
        let slot_sz = (w * 0.044).clamp(48.0, 58.0);
        let panel_w = slot_sz * 9.0;
        let status_h = 28.0;
        let slots_h = slot_sz;
        let panel_h = status_h + slots_h;
        let px0 = cx - panel_w * 0.5;
        let py0 = h - panel_h - 14.0;

        b.chamfered_panel(px0, py0, panel_w, panel_h, 7.0, OLIVE_BG, OLIVE_BORDER, 1.5);
        // Horizontal separator between status bar and 9 hotbar slots.
        b.rect(px0 + 1.5, py0 + status_h, panel_w - 3.0, 1.2, OLIVE_DIVIDER);

        // Compute real HP / Hydration / Energy from MedicalDetailedStateMsg (or safe defaults).
        let (total_hp, cap_hp, hydration, energy) =
            if let Some(det) = st.infantry_medical_detailed.as_ref() {
                let hp: f32 = det.zones.iter().map(|z| z.hp.max(0.0)).sum();
                let cap: f32 = det.zones.iter().map(|z| z.max_hp_cap.max(0.0)).sum();
                let base: f32 = det.zones.iter().map(|z| z.base_max_hp.max(1.0)).sum();
                (
                    hp.round() as i32,
                    cap.max(base).round().max(1.0) as i32,
                    det.hydration.clamp(0.0, 100.0).round() as i32,
                    det.energy.clamp(0.0, 100.0).round() as i32,
                )
            } else if let Some(med) = st.infantry_medical.as_ref() {
                let hp: f32 = med.zones.iter().map(|z| z.hp.max(0.0)).sum();
                let max: f32 = med.zones.iter().map(|z| z.max_hp.max(1.0)).sum();
                (hp.round() as i32, max.round().max(1.0) as i32, 100, 100)
            } else {
                (440, 440, 100, 100)
            };

        let hp_col_w = panel_w * 0.56;
        let water_col_w = panel_w * 0.22;
        let water_x = px0 + hp_col_w;
        let food_x = water_x + water_col_w;

        // Vertical dividers inside status strip.
        b.rect(water_x, py0 + 4.0, 1.2, status_h - 8.0, OLIVE_DIVIDER);
        b.rect(food_x, py0 + 4.0, 1.2, status_h - 8.0, OLIVE_DIVIDER);

        // Health bar (left section of status strip).
        let bar_x = px0 + 12.0;
        let bar_y = py0 + 6.5;
        let bar_w = hp_col_w - 24.0;
        let bar_h = 15.0;
        let hp_ratio = (total_hp as f32 / cap_hp.max(1) as f32).clamp(0.0, 1.0);
        b.rect(bar_x, bar_y, bar_w, bar_h, [0.08, 0.10, 0.05, 0.85]);
        let hp_fill = if hp_ratio < 0.30 {
            [0.86, 0.24, 0.22, 0.96]
        } else if hp_ratio < 0.65 {
            [0.88, 0.72, 0.22, 0.96]
        } else {
            [0.42, 0.68, 0.34, 0.96]
        };
        b.rect(bar_x, bar_y, bar_w * hp_ratio, bar_h, hp_fill);
        b.text_centered(
            bar_x + bar_w * 0.5,
            bar_y + 2.5,
            1.45,
            &format!("{total_hp}/{cap_hp}"),
            CREAM_TEXT,
        );

        // Hydration (middle section: water droplet + number).
        let water_col = if hydration < 20 {
            [0.95, 0.28, 0.24, 1.0]
        } else {
            [0.42, 0.78, 0.94, 1.0]
        };
        draw_icon_water(b, water_x + 28.0, py0 + status_h * 0.5, water_col);
        b.text(
            water_x + 42.0,
            py0 + 8.5,
            1.65,
            &format!("{hydration}"),
            if hydration < 20 {
                water_col
            } else {
                CREAM_TEXT
            },
        );

        // Energy / Food (right section: ration icon + number).
        let food_col = if energy < 20 {
            [0.95, 0.28, 0.24, 1.0]
        } else {
            [0.90, 0.86, 0.64, 1.0]
        };
        draw_icon_food(b, food_x + 28.0, py0 + status_h * 0.5, food_col);
        b.text(
            food_x + 42.0,
            py0 + 8.5,
            1.65,
            &format!("{energy}"),
            if energy < 20 { food_col } else { CREAM_TEXT },
        );

        // 9 Hotbar Slots (`1`–`9`) with real inventory items, counts & active selection highlight.
        let sy = py0 + status_h + 1.0;
        for i in 0..9usize {
            let sx = px0 + i as f32 * slot_sz;
            let selected = usize::from(st.selected_hotbar_slot) == i;
            if selected {
                b.rect(
                    sx + 1.0,
                    sy + 1.0,
                    slot_sz - 2.0,
                    slots_h - 3.0,
                    OLIVE_BG_SEL,
                );
                b.rect_outline(
                    sx + 1.0,
                    sy + 1.0,
                    slot_sz - 2.0,
                    slots_h - 2.5,
                    1.6,
                    OLIVE_BORDER_SEL,
                );
                // Crisp bottom accent bar on selected slot matching 02-infantry-bottom-hud-only.png.
                b.rect(
                    sx + 6.0,
                    sy + slots_h - 6.0,
                    slot_sz - 12.0,
                    3.0,
                    [0.94, 0.94, 0.84, 0.98],
                );
            } else if i > 0 {
                b.rect(sx, sy + 2.0, 1.0, slots_h - 5.0, OLIVE_DIVIDER);
            }
            // Top-left slot keycap digit `1`..`9`.
            b.text(
                sx + 5.0,
                sy + 4.0,
                1.25,
                &format!("{}", i + 1),
                if selected { CREAM_TEXT } else { CREAM_MUTED },
            );

            if let Some(ref slot) = st.hotbar_slots[i] {
                let icon_col = if selected {
                    [0.98, 0.96, 0.86, 1.0]
                } else {
                    [0.88, 0.88, 0.78, 0.95]
                };
                draw_hotbar_item_icon(
                    b,
                    sx + slot_sz * 0.5,
                    sy + slots_h * 0.52,
                    &slot.item_id,
                    icon_col,
                );
                let qty = if let Some(rounds) = slot.mag_rounds {
                    Some(rounds)
                } else if let Some(ch) = slot.med_charges {
                    if ch > 1 { Some(ch) } else { None }
                } else if slot.count > 1 {
                    Some(i32::from(slot.count))
                } else {
                    None
                };
                if let Some(q) = qty {
                    b.text_right(
                        sx + slot_sz - 4.0,
                        sy + slots_h - 15.0,
                        1.2,
                        &format!("{q}"),
                        CREAM_TEXT,
                    );
                }
            }
        }
    }

    // 2b. Interactive Medical Inspection & Treatment overlay (`Backquote` / `` ` ``).
    if st.infantry_med_inspect_open {
        let pw = 360.0;
        let ph = 260.0;
        let x0 = cx - pw * 0.5;
        let y0 = cy - ph * 0.5;
        b.rect(x0, y0, pw, ph, [0.03, 0.045, 0.04, 0.90]);
        b.rect_outline(x0, y0, pw, ph, 1.6, [0.42, 0.92, 0.58, 0.92]);
        b.text(
            x0 + 12.0,
            y0 + 10.0,
            1.5,
            "MEDICAL INSPECT / TREATMENT",
            [0.55, 1.0, 0.7, 1.0],
        );
        let zone_names = [
            "1 HEAD",
            "2 THORAX",
            "3 STOMACH",
            "4 L.ARM",
            "5 R.ARM",
            "6 L.LEG",
            "7 R.LEG",
        ];
        for (i, zname) in zone_names.iter().enumerate() {
            let ry = y0 + 38.0 + i as f32 * 24.0;
            let sel = st.infantry_med_selected_zone == i;
            if sel {
                b.rect(
                    x0 + 10.0,
                    ry - 2.0,
                    pw - 20.0,
                    20.0,
                    [0.16, 0.30, 0.20, 0.72],
                );
            }
            let (hp_str, col) = if let Some(ref snap) = st.infantry_med_inspect {
                let z = &snap.zones[i];
                let w_cnt = z.wounds.len();
                let c = if z.hp <= 0.01 {
                    [1.0, 0.25, 0.22, 1.0]
                } else if w_cnt > 0 {
                    [1.0, 0.72, 0.22, 1.0]
                } else {
                    [0.72, 0.94, 0.78, 0.95]
                };
                (format!("{:.0}/{:.0}  W:{}", z.hp, z.max_hp_cap, w_cnt), c)
            } else if let Some(ref m) = st.infantry_medical {
                let z = m.zones[i];
                let c = if z.hp <= 0.01 {
                    [1.0, 0.25, 0.22, 1.0]
                } else if z.bleeding || z.fractured {
                    [1.0, 0.72, 0.22, 1.0]
                } else {
                    [0.72, 0.94, 0.78, 0.95]
                };
                (
                    format!(
                        "{:.0}/{:.0}{}{}",
                        z.hp,
                        z.max_hp,
                        if z.bleeding { " BLD" } else { "" },
                        if z.fractured { " FRC" } else { "" }
                    ),
                    c,
                )
            } else {
                ("OK".to_owned(), [0.75, 0.88, 0.80, 0.9])
            };
            b.text(
                x0 + 16.0,
                ry + 2.0,
                1.3,
                &format!("{zname:<10} {hp_str}"),
                col,
            );
        }
        let item_lbl =
            MED_TREATMENT_ITEMS[st.infantry_med_selected_item_idx % MED_TREATMENT_ITEMS.len()];
        let status_line = if let Some(sess) = st.infantry_med_session {
            format!(
                "SESSION STEP {}/{}  ITEM: {}",
                sess.completed_steps,
                sess.required_steps,
                item_lbl.to_ascii_uppercase()
            )
        } else {
            format!("[L/R] ITEM: {}", item_lbl.to_ascii_uppercase())
        };
        b.text(
            x0 + 12.0,
            y0 + ph - 42.0,
            1.25,
            &status_line,
            [0.45, 0.95, 1.0, 1.0],
        );
        b.text(
            x0 + 12.0,
            y0 + ph - 22.0,
            1.1,
            "[1-7] ZONE [L/R] ITEM [ENT] TREAT [F] MRE [ESC] CLOSE",
            [0.65, 0.78, 0.70, 0.9],
        );
    }

    // 3. Vehicle boarding prompt if looking at an open vehicle (hidden during ADS).
    if st.infantry_ads_progress <= 0.35
        && let Some(prompt) = &st.boarding_prompt
    {
        let pw = prompt.chars().count() as f32 * 12.0 + 24.0;
        b.chamfered_panel(
            cx - pw * 0.5,
            cy + 44.0,
            pw,
            28.0,
            5.0,
            OLIVE_BG,
            OLIVE_BORDER,
            1.4,
        );
        b.text_centered(cx, cy + 51.0, 1.9, prompt, CREAM_TEXT);
    }

    // 4. `[ MOUNT ]` chip when weapon is stabilized on cover & ADS.
    if st.infantry_mounted_ads {
        let txt = "[ MOUNT ]";
        let mw = txt.chars().count() as f32 * 10.0 + 18.0;
        b.chamfered_panel(
            cx - mw * 0.5,
            h - 134.0,
            mw,
            22.0,
            4.0,
            OLIVE_BG,
            OLIVE_BORDER_SEL,
            1.2,
        );
        b.text_centered(cx, h - 129.0, 1.5, txt, CREAM_TEXT);
    }

    // 5. Strictly diegetic transient bottom-center toast (positioned cleanly above olive hotbar).
    if let Some((text, accent, alpha)) = &st.infantry_toast
        && *alpha > 0.01
    {
        let tw = (text.chars().count() as f32 * 11.0 + 28.0).max(120.0);
        let x0 = cx - tw * 0.5;
        let y0 = h - 134.0;
        b.rect(
            x0,
            y0,
            tw,
            28.0,
            [
                OLIVE_BG_DARK[0],
                OLIVE_BG_DARK[1],
                OLIVE_BG_DARK[2],
                0.84 * alpha,
            ],
        );
        b.rect(
            x0,
            y0,
            tw,
            2.5,
            [accent[0], accent[1], accent[2], accent[3] * alpha],
        );
        b.text_centered(
            cx,
            y0 + 8.0,
            1.75,
            text,
            [CREAM_TEXT[0], CREAM_TEXT[1], CREAM_TEXT[2], *alpha],
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_vehicle_hud_2d(
    mut commands: Commands,
    view: ViewQuery<&ViewTarget>,
    extracted: Res<ExtractedHudRes>,
    frame_view: Option<Res<FrameView>>,
    xray_pip: Option<Res<XRayPipTargets>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipe_opt: Option<ResMut<Hud2dPipeline>>,
    mut ctx: RenderContext,
) {
    let has_infantry_hud = (extracted.0.player_connected && !extracted.0.is_spectator)
        || extracted.0.infantry_toast.is_some()
        || extracted.0.infantry_mounted_ads
        || extracted.0.infantry_med_inspect_open
        || (extracted.0.infantry_ads_progress > 0.55 && !extracted.0.infantry_optic_id.is_empty())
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
    if extracted.0.menu_overlay.is_none()
        && extracted.0.seated_vehicle.is_none()
        && extracted.0.boarding_prompt.is_none()
        && !has_infantry_hud
        && !has_tactical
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
    let Some(pipe) = pipe_opt else {
        return;
    };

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
    let (verts, aperture_u) = build_vehicle_hud_vertices(
        &extracted.0,
        w,
        h,
        clip_from_rel,
        cam_sec,
        own_pip_active,
        hit_pip_active,
        med_pip_active,
    );
    if verts.is_empty() {
        return;
    }

    let u = HudUniforms {
        viewport: [w, h, 1.0 / w, 1.0 / h],
        aperture: aperture_u,
    };
    wgpu_queue.write_buffer(&pipe.uniform_buf, 0, bytemuck::bytes_of(&u));
    wgpu_queue.write_buffer(&pipe.vb, 0, bytemuck::cast_slice(&verts));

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
        ],
    });

    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_vehicle_hud_2d"),
            color_attachments: &[Some(target.get_color_attachment())],
            depth_stencil_attachment: None,
            timestamp_writes: None,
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
        assert!(glyph_index('П').is_some());
        assert!(glyph_index('я').is_some());
        assert!(glyph_index('Ё').is_some());
        assert!(glyph_index('°').is_some());
    }

    #[test]
    fn infantry_hud_builds_bottom_hotbar_and_java_3d_medical_xray() {
        let mut st = ExtractedHudState {
            player_connected: true,
            selected_hotbar_slot: 0,
            infantry_ads_progress: 1.0,
            infantry_optic_id: "optic_acog_ta31".to_owned(),
            infantry_optic_mag: 4.0,
            infantry_mounted_ads: true,
            infantry_toast: Some(("MAG FULL".to_owned(), [0.9, 0.95, 0.9, 1.0], 1.0)),
            infantry_medical: Some(crate::infantry::state::sample_injured_medical_state()),
            ..ExtractedHudState::default()
        };
        st.hotbar_slots[0] = Some(HotbarSlotVisual {
            item_id: "ak12_2023".to_owned(),
            count: 1,
            mag_rounds: None,
            med_charges: None,
        });
        st.hotbar_slots[1] = Some(HotbarSlotVisual {
            item_id: "mag_ak12_30".to_owned(),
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
    fn start_menu_overlay_builds_finite_in_bounds_vertices() {
        let st = ExtractedHudState {
            menu_overlay: Some(ExtractedMenuHud {
                server_input: "127.0.0.1:25593".to_owned(),
                username_input: "QaBot1".to_owned(),
                view_distance: 50,
                focus_server: true,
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
}
