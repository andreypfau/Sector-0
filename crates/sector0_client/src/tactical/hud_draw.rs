use std::sync::{OnceLock, RwLock};
use std::time::Instant;

use bevy::math::Vec2;
use glam::{Mat4, Vec3};
use sector0_data::vehicle::MlrsFireMode;
use sector0_protocol::messages::{
    BackpackContentsSyncMsg, FiberFilamentSyncMsg, FpvLinkTelemetryMsg, GEAR_FLAG_NVG_ACTIVE,
    IndirectSolutionMsg, MagPackSessionSyncMsg, PlayerGearSyncMsg, RadioSpectrumSnapshotMsg,
    SpotFeedbackMsg, TacticalMapSnapshotMsg, UavLauncherStateMsg, UavWaypointEntry,
};

use crate::protocol_bridge::{ClientUavRecord, DecodedSatTile};
use crate::render::hud_2d::{HotbarSlotVisual, HudBatch};
use crate::tactical::artillery::{
    ArtyBtnAction, ArtyCapabilities, artillery_disabled_reason, arty_map_metrics,
    build_artillery_dock_layout, build_himars_target_delete_rects, sample_ballistic_arc,
};
use crate::tactical::gear_ui::{
    BackpackDepositCheck, CUSTOMIZE_FOOTER_RU, CustomizeHoverStats, CustomizeSlotOption,
    GearPanelKind, attachment_name_ru, compute_backpack_layout, compute_customize_hover_stats,
    compute_customize_rail_layout, compute_mag_pack_layout, compute_plate_carrier_layout,
    customize_empty_label_ru, customize_rail_chip_label_ru, customize_slot_name_ru,
    find_first_empty_backpack_slot, gear_armor_class_badge, gear_display_name_ru,
    icon_id_for_item, live_customize_hud_snapshot, validate_backpack_deposit,
};
use crate::tactical::radio_ew::{ew_mode_label, ew_panel_layout};
use crate::tactical::uav::{
    AimedLandedUavCallout, AimedLauncherCallout, UavCameraKind, UavProfile, UavSelectorEntry,
    UavTabletSelection, build_uav_tablet_layout, detect_sharp_turn_indices, launcher_can_pack_up,
    uav_launch_disabled_reason, uav_tablet_metrics, uav_tablet_visible_counts,
};
use crate::tactical::{UiBtnStyle, UiRect};
use crate::vehicle::reticle::project_relative_to_screen;

mod camera;

const TAC_OLIVE_BG: [f32; 4] = [0.12, 0.14, 0.08, 0.86];
const TAC_OLIVE_DARK: [f32; 4] = [0.08, 0.10, 0.06, 0.90];
const TAC_OLIVE_BORDER: [f32; 4] = [0.62, 0.66, 0.48, 0.84];
const TAC_OLIVE_SEL_BG: [f32; 4] = [0.24, 0.28, 0.16, 0.94];
const TAC_OLIVE_SEL_BORDER: [f32; 4] = [0.88, 0.92, 0.72, 0.98];
const TAC_CREAM: [f32; 4] = [0.93, 0.95, 0.84, 0.98];
const TAC_CREAM_MUTED: [f32; 4] = [0.74, 0.78, 0.64, 0.86];
const TAC_AMBER_BG: [f32; 4] = [0.88, 0.64, 0.18, 0.96];
const TAC_AMBER_BORDER: [f32; 4] = [0.99, 0.88, 0.52, 0.98];
const TAC_DARK_TEXT: [f32; 4] = [0.10, 0.11, 0.06, 1.0];
const TAC_GREEN_BG: [f32; 4] = [0.18, 0.34, 0.14, 0.94];
const TAC_GREEN_BORDER: [f32; 4] = [0.54, 0.88, 0.34, 0.98];
const TAC_DANGER_BG: [f32; 4] = [0.44, 0.14, 0.10, 0.92];
const TAC_DANGER_BORDER: [f32; 4] = [0.96, 0.38, 0.26, 0.98];
const TAC_DISABLED_BG: [f32; 4] = [0.09, 0.11, 0.07, 0.62];
const TAC_DISABLED_BORDER: [f32; 4] = [0.34, 0.36, 0.28, 0.55];
const TAC_DISABLED_TEXT: [f32; 4] = [0.52, 0.54, 0.46, 0.72];

/// Extracted Slice 4 tactical HUD & screen state passed into the single `wgpu` 2D HUD pass.
#[derive(Clone, Debug)]
pub struct ExtractedTacticalHud {
    pub(crate) bench: Option<super::bench::Bench>,
    pub(crate) inspect_hint: Option<&'static str>,
    // UAV live feed & tablet.
    pub uav_live: Option<ClientUavRecord>,
    pub uav_telemetry: Option<FpvLinkTelemetryMsg>,
    pub uav_zoom: f32,
    pub(crate) heading: f32,
    pub uav_flir: bool,
    pub uav_nadir: bool,
    pub uav_ground_lock: bool,
    pub uav_motors_armed: bool,
    pub uav_acro: bool,
    pub uav_stick_left: [f32; 2],
    pub uav_stick_right: [f32; 2],
    pub uav_impact_static: bool,
    pub uav_tablet_open: bool,
    pub uav_tablet_selection: Option<UavTabletSelection>,
    pub uav_tablet_entries: Vec<UavSelectorEntry>,
    pub uav_tablet_spec: String,
    pub uav_tablet_terminal_mode: u8,
    pub uav_tablet_cruise_alt_m: f32,
    pub uav_tablet_orbit_radius_m: f32,
    pub uav_tablet_cam_alt_m: f32,
    pub uav_tablet_ground_y: f64,
    pub uav_tablet_waypoints: Vec<UavWaypointEntry>,
    pub uav_tablet_selected_wp: Option<usize>,
    pub uav_tablet_target_pos: Option<[f64; 3]>,
    pub uav_tablet_place_target: bool,
    pub uav_tablet_cursor_px: Option<Vec2>,
    pub uav_tablet_player_pos: [f64; 3],
    pub uav_tablet_carries_puma: bool,
    pub uav_all_launchers: Vec<UavLauncherStateMsg>,
    pub uav_all_strategic: Vec<ClientUavRecord>,
    pub uav_launcher: Option<UavLauncherStateMsg>,
    pub uav_launcher_out_of_range: bool,
    pub uav_launcher_crosshair_hint: Option<&'static str>,
    pub aimed_launcher: Option<AimedLauncherCallout>,
    pub aimed_landed_uav: Option<AimedLandedUavCallout>,
    pub uav_fiber_filaments: Vec<FiberFilamentSyncMsg>,
    /// Recent (`< 3 s`) manual spotter feedback (`X`) paired with remaining display TTL (s).
    pub spot_feedback: Option<(SpotFeedbackMsg, f32)>,
    // Artillery tactical map.
    pub arty_open: bool,
    pub arty_caps: ArtyCapabilities,
    pub arty_theme_ru: bool,
    pub arty_trajectory_view: bool,
    pub arty_center_x: f64,
    pub arty_center_z: f64,
    pub arty_cam_yaw_deg: f32,
    pub arty_target_world: [f64; 3],
    pub arty_target_a: Option<[f64; 3]>,
    pub arty_target_b: Option<[f64; 3]>,
    pub arty_extra_targets: Vec<[f64; 3]>,
    pub arty_altitude_m: f32,
    pub arty_charge_index: u8,
    pub arty_arc: u8,
    pub arty_fire_mode: u8,
    pub arty_mrsi_rounds: u8,
    pub arty_salvo_count: u8,
    pub arty_zone_radius_m: f32,
    pub arty_cursor_px: Option<Vec2>,
    pub arty_solution: Option<IndirectSolutionMsg>,
    pub arty_snapshot: Option<TacticalMapSnapshotMsg>,
    pub arty_sat_tiles: Vec<DecodedSatTile>,
    // Radio & EW.
    pub radio_panel_open: bool,
    pub ew_panel_open: bool,
    pub ew_cursor_px: Option<Vec2>,
    pub(crate) radio_display: Option<super::radio_ui::Display>,
    pub radio_freq_khz: u32,
    pub radio_rx_freq_khz: u32,
    pub radio_ptt: bool,
    pub radio_rx_active: bool,
    pub radio_jammer_01: f32,
    pub ew_active: bool,
    pub ew_jam_mode: u8,
    pub ew_center_freq_khz: u32,
    pub ew_bandwidth_khz: u16,
    pub radio_spectrum: Option<RadioSpectrumSnapshotMsg>,
    // Tactical Gear / Backpack / Weapon Customize / Mag Packing.
    pub gear_panel: GearPanelKind,
    pub gear_selected_row: usize,
    pub gear_selected_bp_slot: usize,
    pub gear_customize_slot: u8,
    pub gear_customize_candidate_slot: u8,
    pub gear_customize_candidate_name: String,
    pub gear_customize_candidate_count: usize,
    pub gear_cursor_px: Option<Vec2>,
    pub gear_panel_open_t: f32,
    pub gear_transfer_flash_01: f32,
    pub gear_transfer_flash_slot: Option<usize>,
    pub gear: Option<PlayerGearSyncMsg>,
    pub backpack: Option<BackpackContentsSyncMsg>,
    pub(crate) backpack_inv_slots: [Option<HotbarSlotVisual>; 36],
    pub gear_selected_hotbar_slot: u8,
    pub mag_pack: Option<MagPackSessionSyncMsg>,
    pub active_weapon_attachments: [String; 5],
    pub weapon_customize_options: Vec<CustomizeSlotOption>,
    pub weapon_customize_active_idx: usize,
    pub weapon_customize_slot_anchors: [Option<[f32; 2]>; 5],
    pub weapon_customize_mag_rounds: u8,
    pub weapon_customize_mag_cap: u8,
    pub weapon_customize_hovered_slot: Option<u8>,
    pub weapon_customize_hovered_opt: Option<usize>,
    pub weapon_customize_hover_stats: Option<CustomizeHoverStats>,
}

impl Default for ExtractedTacticalHud {
    fn default() -> Self {
        Self {
            bench: None,
            inspect_hint: None,
            uav_live: None,
            uav_telemetry: None,
            uav_zoom: 0.0,
            heading: 0.0,
            uav_flir: false,
            uav_nadir: false,
            uav_ground_lock: false,
            uav_motors_armed: false,
            uav_acro: false,
            uav_stick_left: [0.0; 2],
            uav_stick_right: [0.0; 2],
            uav_impact_static: false,
            uav_tablet_open: false,
            uav_tablet_selection: None,
            uav_tablet_entries: Vec::new(),
            uav_tablet_spec: String::new(),
            uav_tablet_terminal_mode: 0,
            uav_tablet_cruise_alt_m: 0.0,
            uav_tablet_orbit_radius_m: 0.0,
            uav_tablet_cam_alt_m: 0.0,
            uav_tablet_ground_y: 0.0,
            uav_tablet_waypoints: Vec::new(),
            uav_tablet_selected_wp: None,
            uav_tablet_target_pos: None,
            uav_tablet_place_target: false,
            uav_tablet_cursor_px: None,
            uav_tablet_player_pos: [0.0; 3],
            uav_tablet_carries_puma: false,
            uav_all_launchers: Vec::new(),
            uav_all_strategic: Vec::new(),
            uav_launcher: None,
            uav_launcher_out_of_range: false,
            uav_launcher_crosshair_hint: None,
            aimed_launcher: None,
            aimed_landed_uav: None,
            uav_fiber_filaments: Vec::new(),
            spot_feedback: None,
            arty_open: false,
            arty_caps: ArtyCapabilities::default(),
            arty_theme_ru: false,
            arty_trajectory_view: false,
            arty_center_x: 0.0,
            arty_center_z: 0.0,
            arty_cam_yaw_deg: 180.0,
            arty_target_world: [0.0; 3],
            arty_target_a: None,
            arty_target_b: None,
            arty_extra_targets: Vec::new(),
            arty_altitude_m: 0.0,
            arty_charge_index: 0,
            arty_arc: 0,
            arty_fire_mode: 0,
            arty_mrsi_rounds: 0,
            arty_salvo_count: 0,
            arty_zone_radius_m: 0.0,
            arty_cursor_px: None,
            arty_solution: None,
            arty_snapshot: None,
            arty_sat_tiles: Vec::new(),
            radio_panel_open: false,
            ew_panel_open: false,
            ew_cursor_px: None,
            radio_display: None,
            radio_freq_khz: 0,
            radio_rx_freq_khz: 0,
            radio_ptt: false,
            radio_rx_active: false,
            radio_jammer_01: 0.0,
            ew_active: false,
            ew_jam_mode: 0,
            ew_center_freq_khz: 0,
            ew_bandwidth_khz: 0,
            radio_spectrum: None,
            gear_panel: GearPanelKind::None,
            gear_selected_row: 0,
            gear_selected_bp_slot: 0,
            gear_customize_slot: 0,
            gear_customize_candidate_slot: 0,
            gear_customize_candidate_name: String::new(),
            gear_customize_candidate_count: 0,
            gear_cursor_px: None,
            gear_panel_open_t: 1.0,
            gear_transfer_flash_01: 0.0,
            gear_transfer_flash_slot: None,
            gear: None,
            backpack: None,
            backpack_inv_slots: std::array::from_fn(|_| None),
            gear_selected_hotbar_slot: 0,
            mag_pack: None,
            active_weapon_attachments: std::array::from_fn(|_| String::new()),
            weapon_customize_options: Vec::new(),
            weapon_customize_active_idx: 0,
            weapon_customize_slot_anchors: [None; 5],
            weapon_customize_mag_rounds: 0,
            weapon_customize_mag_cap: 0,
            weapon_customize_hovered_slot: None,
            weapon_customize_hovered_opt: None,
            weapon_customize_hover_stats: None,
        }
    }
}

impl ExtractedTacticalHud {
    #[must_use]
    pub fn has_any_overlay(&self) -> bool {
        self.uav_live.is_some()
            || self.uav_impact_static
            || self.uav_tablet_open
            || !self.uav_fiber_filaments.is_empty()
            || self.spot_feedback.is_some()
            || self.arty_open
            || self.radio_panel_open
            || self.ew_panel_open
            || self.radio_ptt
            || self.radio_rx_active
            || self.radio_jammer_01 > 0.05
            || self.gear_panel != GearPanelKind::None
            || self.bench.is_some()
            || self.inspect_hint.is_some()
    }
}

/// Renders active Slice 4 tactical HUDs and screens into the shared `wgpu` 2D `HudBatch`.
pub(crate) fn draw_tactical_hud_2d(
    b: &mut HudBatch,
    t: &ExtractedTacticalHud,
    w: f32,
    h: f32,
    clip_from_rel: Option<Mat4>,
    cam_sec: [i32; 3],
) {
    // Match UavHudOverlay.renderRfLinkWarnings. A poor sample belongs
    // to the current camera only. Missing data on entry isn't signal loss.
    let interrupted = t
        .uav_live
        .as_ref()
        .zip(t.uav_telemetry.as_ref())
        .is_some_and(|(rec, tel)| rec.uav_id == tel.uav_id && tel.link_q < 0.05);
    if t.uav_impact_static || interrupted {
        camera::draw_uav_signal_lost(b, w, h, !t.uav_impact_static);
        return;
    }

    // Translucent 3D-projected fiber-optic filament polylines (all active filaments, visible both in-world and in UAV feed).
    if let Some(m) = clip_from_rel {
        draw_fiber_filaments(b, &t.uav_fiber_filaments, m, w, h, cam_sec);
    }

    if let Some(ref uav) = t.uav_live {
        draw_uav_live_hud(b, t, uav, w, h, clip_from_rel, cam_sec);
        return;
    }
    if t.uav_tablet_open {
        draw_uav_mission_tablet(b, t, w, h, clip_from_rel, cam_sec);
        return;
    }
    if t.arty_open {
        draw_artillery_tactical_map(b, t, w, h, clip_from_rel, cam_sec);
        return;
    }
    if t.ew_panel_open {
        draw_ew_jammer_panel(b, t, w, h);
    }
    match t.gear_panel {
        GearPanelKind::PlateCarrier => draw_plate_carrier_panel(b, t, w, h),
        GearPanelKind::Backpack => draw_backpack_panel(b, t, w, h),
        GearPanelKind::WeaponCustomize => draw_weapon_customize_callout(b, t, w, h),
        GearPanelKind::MagPacking => draw_mag_packing_panel(b, t, w, h),
        GearPanelKind::None => {}
    }
    if t.gear_panel == GearPanelKind::None
        && let Some((fb, ttl)) = t.spot_feedback
    {
        draw_spot_feedback_banner(b, fb, ttl, w, h, 0.0);
    }
    let mut badge_y = 16.0_f32;
    let badge_right_pad = if t.arty_open { 244.0 } else { 16.0 };
    if t.radio_ptt {
        let txt = format!("TX {:.3} MHZ", t.radio_freq_khz as f32 / 1000.0);
        let pw = txt.len() as f32 * 10.5 + 22.0;
        b.rect(
            w - pw - badge_right_pad,
            badge_y,
            pw,
            26.0,
            [0.18, 0.04, 0.03, 0.86],
        );
        b.rect_outline(
            w - pw - badge_right_pad,
            badge_y,
            pw,
            26.0,
            1.5,
            [1.0, 0.30, 0.22, 0.95],
        );
        b.text(
            w - pw - badge_right_pad + 10.0,
            badge_y + 7.0,
            1.6,
            &txt,
            [1.0, 0.88, 0.84, 1.0],
        );
        badge_y += 32.0;
    }
    if t.radio_rx_active {
        let rx_khz = if t.radio_rx_freq_khz > 0 {
            t.radio_rx_freq_khz
        } else {
            t.radio_freq_khz
        };
        let txt = format!("RX {:.3} MHZ", rx_khz as f32 / 1000.0);
        let pw = txt.len() as f32 * 10.5 + 22.0;
        b.rect(
            w - pw - badge_right_pad,
            badge_y,
            pw,
            26.0,
            [0.05, 0.16, 0.08, 0.86],
        );
        b.rect_outline(
            w - pw - badge_right_pad,
            badge_y,
            pw,
            26.0,
            1.5,
            [0.34, 0.94, 0.48, 0.95],
        );
        b.text(
            w - pw - badge_right_pad + 10.0,
            badge_y + 7.0,
            1.6,
            &txt,
            [0.88, 1.0, 0.90, 1.0],
        );
        badge_y += 32.0;
    }
    if t.radio_jammer_01 > 0.05 {
        let pct = (t.radio_jammer_01.clamp(0.0, 1.0) * 100.0).round() as u32;
        let txt = format!("EW JAM {pct}%");
        let pw = txt.len() as f32 * 10.5 + 22.0;
        b.rect(
            w - pw - badge_right_pad,
            badge_y,
            pw,
            26.0,
            [0.20, 0.13, 0.03, 0.88],
        );
        b.rect_outline(
            w - pw - badge_right_pad,
            badge_y,
            pw,
            26.0,
            1.5,
            [1.0, 0.72, 0.18, 0.96],
        );
        b.text(
            w - pw - badge_right_pad + 10.0,
            badge_y + 7.0,
            1.6,
            &txt,
            [1.0, 0.92, 0.72, 1.0],
        );
    }
}

fn draw_uav_live_hud(
    b: &mut HudBatch,
    t: &ExtractedTacticalHud,
    uav: &ClientUavRecord,
    w: f32,
    h: f32,
    clip_from_rel: Option<Mat4>,
    cam_sec: [i32; 3],
) {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let kind = UavCameraKind::from_spec_id(&uav.spec_id);
    let col = camera::accent(t, uav);

    // Center tactical crosshair + Mavic drift-lead drop ring.
    b.line(cx - 28.0, cy, cx - 8.0, cy, 1.5, col);
    b.line(cx + 8.0, cy, cx + 28.0, cy, 1.5, col);
    b.line(cx, cy - 28.0, cx, cy - 8.0, 1.5, col);
    b.line(cx, cy + 8.0, cx, cy + 28.0, 1.5, col);

    // 3D screen-projected recon target boxes for server-authorized spotted ground units (anti-radar safe).
    if let (Some(m), Some(snap)) = (clip_from_rel, t.arty_snapshot.as_ref()) {
        let mut drawn = 0usize;
        for blip in &snap.blips {
            if blip.unit_kind > 3 || drawn >= 12 {
                continue;
            }
            let rel = Vec3::new(
                (blip.pos[0] - f64::from(cam_sec[0]) * 16.0) as f32,
                (blip.pos[1] + 1.4 - f64::from(cam_sec[1]) * 16.0) as f32,
                (blip.pos[2] - f64::from(cam_sec[2]) * 16.0) as f32,
            );
            if let Some((sx, sy)) = project_relative_to_screen(rel, m, w, h)
                && sx > 36.0
                && sx < w - 36.0
                && sy > 36.0
                && sy < h - 36.0
            {
                let dist = ((blip.pos[0] - uav.pos[0]).powi(2)
                    + (blip.pos[1] - uav.pos[1]).powi(2)
                    + (blip.pos[2] - uav.pos[2]).powi(2))
                .sqrt();
                let bcol = match blip.team {
                    1 => [0.25, 0.90, 1.0, 0.85],
                    2 => [1.0, 0.28, 0.20, 0.92],
                    _ => [0.90, 0.90, 0.75, 0.82],
                };
                b.rect_outline(sx - 14.0, sy - 14.0, 28.0, 28.0, 1.4, bcol);
                let tag = match blip.unit_kind {
                    0 => "MBT",
                    1 => "SPG",
                    2 => "MLRS",
                    _ => "INF",
                };
                b.text(
                    sx + 16.0,
                    sy - 12.0,
                    1.15,
                    &format!("{tag} {:.0}M", dist),
                    bcol,
                );
                drawn += 1;
            }
        }
    }

    if let Some(ref tel) = t.uav_telemetry
        && kind == UavCameraKind::MavicGimbal
        && tel.remaining_drops > 0
    {
        // True 3D Mavic drift-lead projection onto ground (`pos + vel * tFall * 0.88`), fallback to heading-rotated screen offset.
        let proj_lead = clip_from_rel.and_then(|m| {
            let impact_x = uav.pos[0] + f64::from(uav.vel[0] * tel.drop_fall_time_s * 0.88);
            let impact_y = uav.pos[1] - f64::from(tel.agl_altitude_m.max(1.0));
            let impact_z = uav.pos[2] + f64::from(uav.vel[2] * tel.drop_fall_time_s * 0.88);
            let rel = Vec3::new(
                (impact_x - f64::from(cam_sec[0]) * 16.0) as f32,
                (impact_y - f64::from(cam_sec[1]) * 16.0) as f32,
                (impact_z - f64::from(cam_sec[2]) * 16.0) as f32,
            );
            project_relative_to_screen(rel, m, w, h)
        });
        let (lx, ly) = proj_lead.unwrap_or_else(|| {
            let cyaw = uav.yaw_rad.cos();
            let syaw = uav.yaw_rad.sin();
            let local_right = uav.vel[0] * cyaw - uav.vel[2] * syaw;
            let local_fwd = -uav.vel[0] * syaw - uav.vel[2] * cyaw;
            let dx = (local_right * tel.drop_fall_time_s * 0.88 * 2.2).clamp(-140.0, 140.0);
            let dy = (-local_fwd * tel.drop_fall_time_s * 0.88 * 2.2).clamp(-110.0, 110.0);
            (cx + dx, cy + dy)
        });
        b.arc(lx, ly, 16.0, 0.0, 360.0, 24, 1.6, [1.0, 0.78, 0.18, 0.92]);
        b.text_centered(
            lx,
            ly + 22.0,
            1.3,
            &format!("TOF {:.1}S", tel.drop_fall_time_s),
            [1.0, 0.86, 0.42, 0.90],
        );
    }
    camera::draw_panels(b, t, uav, w, h);
    let mut top_alert_off = 0.0_f32;
    if t.uav_fiber_filaments
        .iter()
        .any(|f| f.uav_id == uav.uav_id && f.snapped)
    {
        let s = (h / 720.0).clamp(0.78, 1.75);
        let lbl = "ОБРЫВ ОПТОВОЛОКНА";
        let bh = (24.0 * s).clamp(18.0, 38.0).round();
        let max_bw = (w - 16.0).max(80.0);
        let fs = fitted_font(lbl, (1.28 * s).clamp(1.0, 2.0), (max_bw - 22.0 * s).max(24.0))
            .max(0.85);
        let bw = (legible_text_width(lbl, fs) + 24.0 * s)
            .clamp((120.0 * s).min(max_bw), max_bw);
        let bx = ((w - bw) * 0.5)
            .clamp(4.0, (w - bw - 4.0).max(4.0))
            .round();
        let by = (46.0 * s)
            .clamp(4.0, (h - bh - 4.0).max(4.0))
            .round();
        b.chamfered_panel(bx, by, bw, bh, 4.0 * s, TAC_DANGER_BG, TAC_DANGER_BORDER, 1.4);
        b.text_shadow_centered(
            bx + bw * 0.5,
            by + (bh - 7.0 * fs) * 0.5,
            fs,
            lbl,
            [1.0, 0.90, 0.80, 1.0],
        );
        top_alert_off = bh + 6.0 * s;
    }
    if let Some((fb, ttl)) = t.spot_feedback {
        draw_spot_feedback_banner(b, fb, ttl, w, h, top_alert_off);
    }
}

fn draw_fiber_filaments(
    b: &mut HudBatch,
    filaments: &[FiberFilamentSyncMsg],
    clip_from_rel: Mat4,
    w: f32,
    h: f32,
    cam_sec: [i32; 3],
) {
    for fil in filaments {
        if fil.nodes.len() < 2 {
            continue;
        }
        let mut prev: Option<(f32, f32)> = None;
        let mut last_visible: Option<(f32, f32)> = None;
        for pt in &fil.nodes {
            if !pt.iter().all(|v| v.is_finite()) {
                prev = None;
                continue;
            }
            let rel = Vec3::new(
                (f64::from(pt[0]) - f64::from(cam_sec[0]) * 16.0) as f32,
                (f64::from(pt[1]) - f64::from(cam_sec[1]) * 16.0) as f32,
                (f64::from(pt[2]) - f64::from(cam_sec[2]) * 16.0) as f32,
            );
            let cur = project_relative_to_screen(rel, clip_from_rel, w, h);
            if let (Some((x0, y0)), Some((x1, y1))) = (prev, cur) {
                if fil.snapped {
                    draw_dashed_line(
                        b,
                        x0,
                        y0,
                        x1,
                        y1,
                        7.0,
                        5.0,
                        1.6,
                        [1.0, 0.36, 0.20, 0.80],
                    );
                } else {
                    b.line(x0, y0, x1, y1, 1.3, [0.85, 0.96, 1.0, 0.42]);
                }
            }
            if let Some((sx, sy)) = cur
                && sx >= 8.0
                && sx <= w - 8.0
                && sy >= 8.0
                && sy <= h - 8.0
            {
                last_visible = Some((sx, sy));
            }
            prev = cur;
        }
        if fil.snapped
            && let Some((sx, sy)) = last_visible
        {
            let warn_col = [1.0, 0.44, 0.22, 0.96];
            let d = 5.0_f32;
            b.line(sx - d, sy - d, sx + d, sy + d, 1.8, warn_col);
            b.line(sx + d, sy - d, sx - d, sy + d, 1.8, warn_col);
            let lbl = "ОБРЫВ";
            let fs = 1.05_f32;
            let lw = legible_text_width(lbl, fs);
            let bw = lw + 10.0;
            let bh = 15.0;
            let bx = (sx + 8.0).clamp(4.0, (w - bw - 4.0).max(4.0));
            let by = (sy - bh * 0.5).clamp(4.0, (h - bh - 4.0).max(4.0));
            b.chamfered_panel(bx, by, bw, bh, 3.0, TAC_DANGER_BG, TAC_DANGER_BORDER, 1.1);
            b.text_shadow(bx + 5.0, by + 4.0, fs, lbl, [1.0, 0.90, 0.80, 1.0]);
        }
    }
}

fn draw_spot_feedback_banner(
    b: &mut HudBatch,
    fb: SpotFeedbackMsg,
    ttl_s: f32,
    w: f32,
    h: f32,
    y_offset: f32,
) {
    let alpha = (ttl_s / 0.45).clamp(0.0, 1.0);
    if !alpha.is_finite() || alpha <= 0.01 {
        return;
    }
    let s = (h / 720.0).clamp(0.78, 1.75);
    let (label, bg, border, fg) = if fb.hit {
        (
            "ЦЕЛЬ ОБНАРУЖЕНА".to_owned(),
            [0.06, 0.16, 0.08, 0.86 * alpha],
            [0.34, 0.94, 0.48, 0.96 * alpha],
            [0.88, 1.0, 0.90, alpha],
        )
    } else if fb.cooldown_s.is_finite() && fb.cooldown_s > 0.05 {
        (
            format!("РАЗВЕДКА: КД {:.1}С", fb.cooldown_s.clamp(0.0, 99.9)),
            [0.18, 0.12, 0.03, 0.86 * alpha],
            [0.98, 0.76, 0.24, 0.96 * alpha],
            [1.0, 0.93, 0.76, alpha],
        )
    } else {
        (
            "ЦЕЛЬ НЕ ОБНАРУЖЕНА".to_owned(),
            [0.14, 0.09, 0.06, 0.84 * alpha],
            [0.78, 0.56, 0.38, 0.90 * alpha],
            [0.94, 0.88, 0.80, alpha],
        )
    };
    let bh = (24.0 * s).clamp(18.0, 38.0).round();
    let max_bw = (w - 16.0).max(80.0);
    let pref_fs = (1.25 * s).clamp(1.0, 2.0);
    let fs = fitted_font(&label, pref_fs, (max_bw - 24.0 * s).max(24.0)).max(0.85);
    let bw = (legible_text_width(&label, fs) + 26.0 * s)
        .clamp((112.0 * s).min(max_bw), max_bw);
    let bx = ((w - bw) * 0.5)
        .clamp(4.0, (w - bw - 4.0).max(4.0))
        .round();
    let by = (46.0 * s + y_offset)
        .clamp(4.0, (h - bh - 4.0).max(4.0))
        .round();
    b.chamfered_panel(bx, by, bw, bh, 4.0 * s, bg, border, 1.25);
    let bar_w = (3.0 * s).clamp(2.0, 4.5);
    b.rect(bx + 2.0, by + 3.0, bar_w, (bh - 6.0).max(2.0), border);
    b.text_shadow_centered(
        bx + bw * 0.5 + bar_w * 0.35,
        by + (bh - 7.0 * fs) * 0.5,
        fs,
        &label,
        fg,
    );
}

fn project_world_pt(
    pt: [f64; 3],
    clip_from_rel: Option<Mat4>,
    cam_sec: [i32; 3],
    w: f32,
    h: f32,
) -> Option<(f32, f32)> {
    let m = clip_from_rel?;
    let rel = Vec3::new(
        (pt[0] - f64::from(cam_sec[0]) * 16.0) as f32,
        (pt[1] - f64::from(cam_sec[1]) * 16.0) as f32,
        (pt[2] - f64::from(cam_sec[2]) * 16.0) as f32,
    );
    project_relative_to_screen(rel, m, w, h)
}

#[allow(clippy::too_many_arguments)]
fn draw_dashed_line(
    b: &mut HudBatch,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    dash_px: f32,
    gap_px: f32,
    thickness: f32,
    color: [f32; 4],
) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len = dx.hypot(dy);
    if len < 1.0 {
        return;
    }
    let step = (dash_px + gap_px).max(2.0);
    let mut t = 0.0_f32;
    while t < len {
        let t1 = (t + dash_px).min(len);
        let f0 = t / len;
        let f1 = t1 / len;
        b.line(
            x0 + dx * f0,
            y0 + dy * f0,
            x0 + dx * f1,
            y0 + dy * f1,
            thickness,
            color,
        );
        t += step;
    }
}

fn draw_corner_bracket(
    b: &mut HudBatch,
    cx: f32,
    cy: f32,
    half: f32,
    arm: f32,
    thick: f32,
    col: [f32; 4],
) {
    let (l, r, t, bt) = (cx - half, cx + half, cy - half, cy + half);
    b.line(l, t, l + arm, t, thick, col);
    b.line(l, t, l, t + arm, thick, col);
    b.line(r, t, r - arm, t, thick, col);
    b.line(r, t, r, t + arm, thick, col);
    b.line(l, bt, l + arm, bt, thick, col);
    b.line(l, bt, l, bt - arm, thick, col);
    b.line(r, bt, r - arm, bt, thick, col);
    b.line(r, bt, r, bt - arm, thick, col);
}

// The HUD font has a fixed six-pixel advance, including for Cyrillic labels.
fn fitted_font(label: &str, preferred: f32, width: f32) -> f32 {
    preferred.min(width.max(1.) / (6. * label.chars().count().max(1) as f32))
}

fn ease_out_cubic(t: f32) -> f32 {
    let c = t.clamp(0.0, 1.0);
    1.0 - (1.0 - c).powi(3)
}

fn truncate_to_width(text: &str, scale: f32, max_w: f32) -> String {
    let s = scale.max(1.0);
    let max_chars = ((max_w + s) / (6.0 * s)).floor().max(0.0) as usize;
    if max_chars == 0 {
        return String::new();
    }
    let count = text.chars().count();
    if count <= max_chars {
        text.to_owned()
    } else if max_chars >= 3 {
        let mut out: String = text.chars().take(max_chars - 1).collect();
        out.push('.');
        out
    } else {
        text.chars().take(max_chars).collect()
    }
}

fn legible_text_width(text: &str, scale: f32) -> f32 {
    let n = text.chars().count();
    if n == 0 {
        0.0
    } else {
        (n as f32 * 6.0 - 1.0) * scale
    }
}

fn rects_overlap(a: UiRect, b: UiRect) -> bool {
    a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y
}

fn armor_badge_colors(badge: &str) -> ([f32; 4], [f32; 4], [f32; 4]) {
    match badge {
        "БР5" => (
            [0.34, 0.14, 0.10, 0.94],
            [0.98, 0.72, 0.24, 0.98],
            [1.0, 0.92, 0.72, 1.0],
        ),
        "БР4" => (
            [0.30, 0.22, 0.08, 0.94],
            [0.94, 0.72, 0.22, 0.96],
            [0.99, 0.92, 0.74, 1.0],
        ),
        "БР3" => (
            [0.10, 0.24, 0.24, 0.92],
            [0.36, 0.86, 0.82, 0.95],
            [0.86, 0.98, 0.96, 1.0],
        ),
        _ => (
            [0.14, 0.18, 0.14, 0.90],
            [0.62, 0.70, 0.56, 0.90],
            TAC_CREAM,
        ),
    }
}

fn draw_tactical_button(
    b: &mut HudBatch,
    rect: UiRect,
    label: &str,
    sub_or_hint: &str,
    style: UiBtnStyle,
    hovered: bool,
) {
    let (mut bg, mut border, text_col) = match style {
        UiBtnStyle::Normal => (TAC_OLIVE_DARK, TAC_OLIVE_BORDER, TAC_CREAM),
        UiBtnStyle::Selected => (TAC_OLIVE_SEL_BG, TAC_OLIVE_SEL_BORDER, TAC_CREAM),
        UiBtnStyle::PrimaryAmber => (TAC_AMBER_BG, TAC_AMBER_BORDER, TAC_DARK_TEXT),
        UiBtnStyle::PrimaryGreen => (TAC_GREEN_BG, TAC_GREEN_BORDER, TAC_CREAM),
        UiBtnStyle::Danger => (TAC_DANGER_BG, TAC_DANGER_BORDER, TAC_CREAM),
        UiBtnStyle::Disabled => (TAC_DISABLED_BG, TAC_DISABLED_BORDER, TAC_DISABLED_TEXT),
    };
    if hovered && style != UiBtnStyle::Disabled {
        bg[0] = (bg[0] + 0.07).min(1.0);
        bg[1] = (bg[1] + 0.08).min(1.0);
        bg[2] = (bg[2] + 0.04).min(1.0);
        border = [
            (border[0] + 0.10).min(1.0),
            (border[1] + 0.10).min(1.0),
            (border[2] + 0.08).min(1.0),
            1.0,
        ];
    }
    // Saturated lines in the map must not bleed into the bitmap captions.
    bg[3] = 1.;
    let chamfer = (rect.h * 0.18).clamp(3.0, 6.0);
    b.chamfered_panel(rect.x, rect.y, rect.w, rect.h, chamfer, bg, border, 1.4);

    let cx = rect.x + rect.w * 0.5;
    let base_scale = (rect.h * 0.044).clamp(1.25, 2.05);
    if sub_or_hint.is_empty() {
        let label_scale = fitted_font(label, base_scale, (rect.w - 6.0).max(6.0));
        b.text_centered(
            cx,
            rect.y + (rect.h - 7.0 * label_scale) * 0.5,
            label_scale,
            label,
            text_col,
        );
    } else if rect.h >= 32.0 && !sub_or_hint.ends_with('М') {
        let hint_y = (rect.y + rect.h - 11.5).round();
        let max_lbl_scale = ((hint_y - (rect.y + 5.0) - 2.0) / 7.0).clamp(1.0, base_scale);
        let label_scale = fitted_font(label, max_lbl_scale, (rect.w - 6.0).max(6.0));
        b.text_centered(cx, rect.y + 5.0, label_scale, label, text_col);
        let hint_col = if style == UiBtnStyle::PrimaryAmber {
            [0.20, 0.18, 0.08, 0.92]
        } else {
            TAC_CREAM_MUTED
        };
        b.text_centered(
            cx.round(),
            hint_y,
            fitted_font(sub_or_hint, 1., (rect.w - 4.0).max(4.0)),
            sub_or_hint,
            hint_col,
        );
    } else {
        let pad = (rect.h * 0.28).clamp(8.0, 14.0);
        let sub_scale = (base_scale * 0.90).clamp(1.15, 1.85);
        let sub_w = sub_or_hint.chars().count() as f32 * 6.0 * sub_scale;
        let avail_lbl_w = (rect.w - sub_w - pad * 2.5).max(16.0);
        let label_scale = fitted_font(label, base_scale, avail_lbl_w);
        b.text(
            rect.x + pad,
            rect.y + (rect.h - 7.0 * label_scale) * 0.5,
            label_scale,
            label,
            text_col,
        );
        b.text_right(
            rect.x + rect.w - pad,
            rect.y + (rect.h - 7.0 * sub_scale) * 0.5,
            sub_scale,
            sub_or_hint,
            TAC_CREAM_MUTED,
        );
    }
}

fn draw_recon_blips_3d(
    b: &mut HudBatch,
    snap: &TacticalMapSnapshotMsg,
    clip_from_rel: Option<Mat4>,
    cam_sec: [i32; 3],
    w: f32,
    h: f32,
    min_x: f32,
) {
    for blip in &snap.blips {
        let Some((bx, by)) = project_world_pt(blip.pos, clip_from_rel, cam_sec, w, h) else {
            continue;
        };
        if bx < min_x || bx > w - 12.0 || by < 48.0 || by > h - 72.0 {
            continue;
        }
        let bcol = match blip.team {
            1 => [0.45, 0.92, 0.72, 0.95],
            2 => [0.98, 0.34, 0.24, 0.96],
            _ => TAC_CREAM,
        };
        draw_corner_bracket(b, bx, by, 9.0, 4.0, 1.6, bcol);
        b.rect(bx - 2.5, by - 2.5, 5.0, 5.0, bcol);
        let kind_tag = match blip.unit_kind {
            0 => "ТАНК",
            1 => "САУ",
            2 => "РСЗО",
            3 => "ПЕХ",
            4 | 5 => "БПЛА",
            _ => "РЭБ",
        };
        let label = if blip.team == 2 && blip.remaining_s > 0.5 {
            format!("{kind_tag} {:.0}С", blip.remaining_s)
        } else {
            kind_tag.to_owned()
        };
        b.text(bx + 12.0, by - 5.0, 1.15, &label, bcol);
        if blip.unit_kind == 6 {
            b.arc(bx, by, 26.0, 0.0, 360.0, 28, 1.3, [0.98, 0.42, 0.22, 0.60]);
        }
    }
    for spot in &snap.laser_spots {
        let Some((sx, sy)) = project_world_pt(spot.pos, clip_from_rel, cam_sec, w, h) else {
            continue;
        };
        if sx < min_x || sx > w - 12.0 || sy < 48.0 || sy > h - 72.0 {
            continue;
        }
        let col = [1.0, 0.26, 0.20, 0.96];
        b.arc(sx, sy, 10.0, 0.0, 360.0, 20, 1.8, col);
        b.text(
            sx + 12.0,
            sy - 5.0,
            1.15,
            &format!("ЛАЗЕР {:.0}С", spot.remaining_s),
            col,
        );
    }
}

/// Variant-3 UAV Mission Tablet (`P`): Top olive header, Left interactive waypoint/settings sidebar,
/// Right free overhead 3D map with projected launchers, UAVs, numbered waypoints, orbit ring & blips.
fn draw_uav_mission_tablet(
    b: &mut HudBatch,
    t: &ExtractedTacticalHud,
    w: f32,
    h: f32,
    clip_from_rel: Option<Mat4>,
    cam_sec: [i32; 3],
) {
    let m = uav_tablet_metrics(h);
    let profile = UavProfile::for_spec(&t.uav_tablet_spec);
    let selected_launcher = match t.uav_tablet_selection {
        Some(UavTabletSelection::Launcher(lid)) => {
            t.uav_all_launchers.iter().find(|l| l.launcher_id == lid)
        }
        _ => None,
    };
    let active_flight_uav = match t.uav_tablet_selection {
        Some(UavTabletSelection::ActiveUav(uid)) => {
            t.uav_all_strategic.iter().find(|r| r.uav_id == uid)
        }
        _ => None,
    };
    let is_in_flight = active_flight_uav.is_some();
    let show_selector = t.uav_tablet_entries.len() > 1
        || matches!(
            t.uav_tablet_selection,
            Some(UavTabletSelection::Launcher(_) | UavTabletSelection::ActiveUav(_))
        );
    let launcher_empty = !is_in_flight && selected_launcher.is_some_and(|l| l.state == 3);
    let can_pack_up =
        !is_in_flight && launcher_can_pack_up(selected_launcher, t.uav_tablet_player_pos);
    let has_launcher_action_row = launcher_empty || can_pack_up;
    let (vis_sel, vis_wps) = uav_tablet_visible_counts(
        h,
        t.uav_tablet_entries.len(),
        show_selector,
        is_in_flight,
        profile,
        t.uav_tablet_terminal_mode,
        t.uav_tablet_waypoints.len(),
        t.uav_tablet_target_pos.is_some(),
        has_launcher_action_row,
    );

    let (sidebar, btns) = build_uav_tablet_layout(
        h,
        &t.uav_tablet_entries,
        t.uav_tablet_selection,
        profile,
        &t.uav_tablet_waypoints,
        t.uav_tablet_selected_wp,
        t.uav_tablet_target_pos,
        t.uav_tablet_cruise_alt_m,
        t.uav_tablet_orbit_radius_m,
        t.uav_tablet_terminal_mode,
        t.uav_tablet_place_target,
        selected_launcher,
        t.uav_tablet_player_pos,
        t.uav_tablet_carries_puma,
    );

    let map_min_x = sidebar.x + sidebar.w + 8.0;

    // 1. Right-side 3D Map Overlays (projected onto live overhead terrain!).
    if let Some(ref snap) = t.arty_snapshot {
        draw_recon_blips_3d(b, snap, clip_from_rel, cam_sec, w, h, map_min_x);
    }

    // Draw all friendly launchers on the map.
    for l in &t.uav_all_launchers {
        if let Some((lx, ly)) = project_world_pt(l.pos, clip_from_rel, cam_sec, w, h)
            && lx >= map_min_x
        {
            let is_sel =
                t.uav_tablet_selection == Some(UavTabletSelection::Launcher(l.launcher_id));
            let col = if is_sel { TAC_GREEN_BORDER } else { TAC_CREAM };
            draw_corner_bracket(b, lx, ly, 12.0 * m.scale, 5.0 * m.scale, 1.8, col);
            b.text(
                lx + 15.0 * m.scale,
                ly - 3.5 * m.font_wp_num,
                m.font_wp_num,
                &format!("ПУ {}", l.launcher_id),
                col,
            );
        }
    }

    // Draw all active friendly strategic UAVs on the map.
    for r in &t.uav_all_strategic {
        if let Some((ux, uy)) = project_world_pt(r.pos, clip_from_rel, cam_sec, w, h)
            && ux >= map_min_x
        {
            let is_sel = t.uav_tablet_selection == Some(UavTabletSelection::ActiveUav(r.uav_id));
            let col = if is_sel {
                TAC_GREEN_BORDER
            } else {
                [0.45, 0.90, 0.96, 0.95]
            };
            draw_corner_bracket(b, ux, uy, 11.0 * m.scale, 4.5 * m.scale, 1.8, col);
            b.rect(ux - 3.0, uy - 3.0, 6.0, 6.0, col);
            let prof = UavProfile::for_spec(&r.spec_id);
            b.text(
                ux + 14.0 * m.scale,
                uy - 3.5 * m.font_wp_alt,
                m.font_wp_alt,
                &format!(
                    "{} {} H{:.0}М",
                    prof.display_name,
                    r.uav_id,
                    r.pos[1] - t.uav_tablet_ground_y
                ),
                col,
            );
        }
    }

    // Route origin: active launcher, active UAV, or player position.
    let origin_world = selected_launcher
        .map(|l| l.pos)
        .or_else(|| active_flight_uav.map(|r| r.pos))
        .unwrap_or(t.uav_tablet_player_pos);
    let sharp_turns = detect_sharp_turn_indices(
        Some(origin_world),
        &t.uav_tablet_waypoints,
        t.uav_tablet_target_pos,
    );

    // Dashed route polyline: origin -> WP1 -> WP2 -> ... -> Target.
    let mut route_world: Vec<[f64; 3]> = Vec::with_capacity(t.uav_tablet_waypoints.len() + 2);
    route_world.push(origin_world);
    for wp in &t.uav_tablet_waypoints {
        route_world.push([wp.x, t.uav_tablet_ground_y + 0.5, wp.z]);
    }
    if let Some(tgt) = t.uav_tablet_target_pos {
        route_world.push(tgt);
    }
    let route_col = [0.64, 0.92, 0.44, 0.90];
    for pair in route_world.windows(2) {
        if let (Some((x0, y0)), Some((x1, y1))) = (
            project_world_pt(pair[0], clip_from_rel, cam_sec, w, h),
            project_world_pt(pair[1], clip_from_rel, cam_sec, w, h),
        ) {
            draw_dashed_line(b, x0, y0, x1, y1, 9.0, 6.0, 2.0, route_col);
        }
    }

    // Numbered waypoint markers on map (Variant 3 style: green halo on selected WP!).
    for (idx, wp) in t.uav_tablet_waypoints.iter().enumerate() {
        if let Some((wx, wy)) = project_world_pt(
            [wp.x, t.uav_tablet_ground_y + 0.5, wp.z],
            clip_from_rel,
            cam_sec,
            w,
            h,
        ) && wx >= map_min_x
        {
            let is_sel = t.uav_tablet_selected_wp == Some(idx);
            let is_sharp = sharp_turns.iter().any(|(wi, _)| *wi == idx);
            if is_sel {
                b.arc(
                    wx,
                    wy,
                    18.0 * m.scale,
                    0.0,
                    360.0,
                    24,
                    2.0,
                    [0.54, 0.88, 0.34, 0.72],
                );
            }
            let dot_col = if is_sharp {
                TAC_AMBER_BORDER
            } else {
                TAC_GREEN_BORDER
            };
            b.arc(wx, wy, 6.5 * m.scale, 0.0, 360.0, 16, 2.0, dot_col);
            b.rect(wx - 2.0, wy - 2.0, 4.0, 4.0, TAC_CREAM);
            let tag = format!("{}", idx + 1);
            let badge_w = (26.0 * m.scale).round();
            let badge_h = (22.0 * m.scale).round();
            let badge_y = wy - badge_h - 10.0 * m.scale;
            b.chamfered_panel(
                wx - badge_w * 0.5,
                badge_y,
                badge_w,
                badge_h,
                3.0 * m.scale,
                if is_sel { TAC_GREEN_BG } else { TAC_OLIVE_DARK },
                dot_col,
                1.4,
            );
            b.text_centered(
                wx,
                badge_y + (badge_h - 7.0 * m.font_wp_num) * 0.5,
                m.font_wp_num,
                &tag,
                TAC_CREAM,
            );
            b.text(
                wx + 12.0 * m.scale,
                wy - 3.5 * m.font_wp_alt,
                m.font_wp_alt,
                &format!("{:.0}М", wp.cruise_alt_m),
                TAC_CREAM_MUTED,
            );
        }
    }

    // Target pin + optional orbit circle (3D projected!).
    if let Some(tgt) = t.uav_tablet_target_pos
        && let Some((tx, ty)) = project_world_pt(tgt, clip_from_rel, cam_sec, w, h)
        && tx >= map_min_x
    {
        let is_orbit = !profile.supports_direct_dive || t.uav_tablet_terminal_mode == 1;
        let tcol = if is_orbit {
            TAC_GREEN_BORDER
        } else {
            TAC_AMBER_BORDER
        };
        draw_corner_bracket(b, tx, ty, 12.0 * m.scale, 5.0 * m.scale, 2.0, tcol);
        b.line(tx - 6.0 * m.scale, ty, tx + 6.0 * m.scale, ty, 1.6, tcol);
        b.line(tx, ty - 6.0 * m.scale, tx, ty + 6.0 * m.scale, 1.6, tcol);
        if is_orbit {
            let r = f64::from(t.uav_tablet_orbit_radius_m);
            let segs = 36usize;
            for i in 0..segs {
                let a0 = (i as f64 / segs as f64) * std::f64::consts::TAU;
                let a1 = ((i + 1) as f64 / segs as f64) * std::f64::consts::TAU;
                let p0 = [tgt[0] + a0.cos() * r, tgt[1] + 0.5, tgt[2] + a0.sin() * r];
                let p1 = [tgt[0] + a1.cos() * r, tgt[1] + 0.5, tgt[2] + a1.sin() * r];
                if let (Some((x0, y0)), Some((x1, y1))) = (
                    project_world_pt(p0, clip_from_rel, cam_sec, w, h),
                    project_world_pt(p1, clip_from_rel, cam_sec, w, h),
                ) && x0 >= map_min_x
                    && x1 >= map_min_x
                {
                    b.line(x0, y0, x1, y1, 1.7, [tcol[0], tcol[1], tcol[2], 0.78]);
                }
            }
            b.text(
                tx + 15.0 * m.scale,
                ty - 3.5 * m.font_wp_num,
                m.font_wp_num,
                &format!("ОРБИТА R{:.0}М", t.uav_tablet_orbit_radius_m),
                tcol,
            );
        } else {
            b.text(
                tx + 15.0 * m.scale,
                ty - 3.5 * m.font_wp_num,
                m.font_wp_num,
                "ЦЕЛЬ УДАРА",
                tcol,
            );
        }
    }

    // 2. Top olive header bar (Variant 3 responsive full-width header!).
    let top_w = (w - m.margin * 2.0).max(120.0);
    b.chamfered_panel(
        m.margin,
        m.top_bar_y,
        top_w,
        m.top_bar_h,
        (6.0 * m.scale).round(),
        TAC_OLIVE_BG,
        TAC_OLIVE_BORDER,
        1.6,
    );
    let header_title = format!("ПЛАНШЕТ БПЛА  -  {}", profile.display_name);
    let title_s = fitted_font(&header_title, m.font_title, (top_w * 0.36).max(80.0));
    let title_x = m.margin + m.pad;
    b.text(
        title_x,
        m.top_bar_y + (m.top_bar_h - 7.0 * title_s) * 0.5,
        title_s,
        &header_title,
        TAC_CREAM,
    );
    let title_end_x = title_x + header_title.chars().count() as f32 * 6.0 * title_s + m.pad;

    let close_hint = format!("H {:.0}М  [P/ESC]", t.uav_tablet_cam_alt_m);
    let close_s = fitted_font(&close_hint, m.font_status, (top_w * 0.24).max(60.0));
    let close_rx = m.margin + top_w - m.pad;
    b.text_right(
        close_rx,
        m.top_bar_y + (m.top_bar_h - 7.0 * close_s) * 0.5,
        close_s,
        &close_hint,
        TAC_CREAM_MUTED,
    );
    let close_start_x = close_rx - close_hint.chars().count() as f32 * 6.0 * close_s - m.pad;

    let status_txt = if let Some(u) = active_flight_uav {
        format!(
            "В ПОЛЁТЕ  ТОПЛИВО {:.0}С  H {:.0}М",
            u.remaining_fuel_s.max(0.0),
            (u.pos[1] - t.uav_tablet_ground_y).max(0.0)
        )
    } else if let Some(l) = selected_launcher {
        match l.state {
            0 => format!(
                "ПУ {} ГОТОВА  РЕЗЕРВ {}  WP {}/{}",
                l.launcher_id,
                l.reserve_drones,
                t.uav_tablet_waypoints.len(),
                profile.max_waypoints
            ),
            1 => format!("ПУ {} ПУСК...  РЕЗЕРВ {}", l.launcher_id, l.reserve_drones),
            2 => format!(
                "ПУ {} ЗАРЯДКА {:.0}%  РЕЗЕРВ {}",
                l.launcher_id,
                l.reload_progress * 100.0,
                l.reserve_drones
            ),
            _ => format!("ПУ {} ПУСТА  РЕЗЕРВ {}", l.launcher_id, l.reserve_drones),
        }
    } else {
        format!(
            "РУЧНОЙ ЗАПУСК  WP {}/{}",
            t.uav_tablet_waypoints.len(),
            profile.max_waypoints
        )
    };
    let status_avail = (close_start_x - title_end_x).max(40.0);
    let status_s = fitted_font(&status_txt, m.font_status, status_avail);
    let status_cx = (title_end_x + close_start_x) * 0.5;
    b.text_centered(
        status_cx,
        m.top_bar_y + (m.top_bar_h - 7.0 * status_s) * 0.5,
        status_s,
        &status_txt,
        TAC_GREEN_BORDER,
    );

    // 3. Left olive translucent sidebar (Variant 3 responsive layout!).
    b.chamfered_panel(
        sidebar.x,
        sidebar.y,
        sidebar.w,
        sidebar.h,
        (7.0 * m.scale).round(),
        TAC_OLIVE_BG,
        TAC_OLIVE_BORDER,
        1.6,
    );
    let inner_x = sidebar.x + m.pad;
    let inner_w = sidebar.w - m.pad * 2.0;
    let mut lbl_y = sidebar.y + m.pad;
    if show_selector {
        let sec_s = fitted_font("АППАРАТ / ПУСКОВАЯ", m.font_section, inner_w);
        b.text(
            inner_x,
            lbl_y + (m.sec_h - 7.0 * sec_s) * 0.35,
            sec_s,
            "АППАРАТ / ПУСКОВАЯ",
            TAC_CREAM_MUTED,
        );
        lbl_y += m.sec_h + (vis_sel as f32) * m.row_step + m.gap;
    }

    if is_in_flight {
        let line_step = (26.0 * m.scale).round();
        let hdr_s = fitted_font("УПРАВЛЕНИЕ В ПОЛЁТЕ", m.font_status, inner_w);
        b.text(
            inner_x,
            lbl_y + 4.0 * m.scale,
            hdr_s,
            "УПРАВЛЕНИЕ В ПОЛЁТЕ",
            TAC_GREEN_BORDER,
        );
        if let Some(u) = active_flight_uav {
            let phase_txt = format!("ФАЗА: {:?}", u.flight_phase);
            let wp_txt = format!("ТОЧЕК МАРШРУТА: {}", u.waypoints.len());
            let cam_txt = if profile.supports_camera {
                "КАМЕРА: ДОСТУПНА [I]"
            } else {
                "КАМЕРА: НЕТ НА ЭТОМ БПЛА"
            };
            let tip_txt = "ЛКМ ПО КАРТЕ: НОВАЯ ЦЕЛЬ/ОРБИТА";
            b.text(
                inner_x,
                lbl_y + line_step,
                fitted_font(&phase_txt, m.font_section, inner_w),
                &phase_txt,
                TAC_CREAM,
            );
            b.text(
                inner_x,
                lbl_y + line_step * 2.0,
                fitted_font(&wp_txt, m.font_section, inner_w),
                &wp_txt,
                TAC_CREAM_MUTED,
            );
            b.text(
                inner_x,
                lbl_y + line_step * 3.0,
                fitted_font(cam_txt, m.font_section, inner_w),
                cam_txt,
                if profile.supports_camera {
                    TAC_GREEN_BORDER
                } else {
                    TAC_CREAM_MUTED
                },
            );
            b.text(
                inner_x,
                lbl_y + line_step * 4.2,
                fitted_font(tip_txt, m.font_hint, inner_w),
                tip_txt,
                TAC_CREAM_MUTED,
            );
        }
    } else {
        let route_hdr = format!(
            "МАРШРУТ ({}/{})",
            t.uav_tablet_waypoints.len(),
            profile.max_waypoints
        );
        let r_s = fitted_font(&route_hdr, m.font_section, inner_w);
        b.text(
            inner_x,
            lbl_y + (m.sec_h - 7.0 * r_s) * 0.35,
            r_s,
            &route_hdr,
            TAC_CREAM_MUTED,
        );
        let mut alt_y = lbl_y + m.sec_h + vis_wps as f32 * m.row_step;
        if t.uav_tablet_target_pos.is_some() {
            alt_y += m.row_step;
        }
        let alt_hdr = if let Some(i) = t.uav_tablet_selected_wp {
            format!("ВЫСОТА ТОЧКИ {} [Q/E]", i + 1)
        } else {
            "ВЫСОТА МАРШРУТА [Q/E]".to_owned()
        };
        let a_s = fitted_font(&alt_hdr, m.font_section, inner_w);
        b.text(
            inner_x,
            alt_y + (m.sec_h - 7.0 * a_s) * 0.35,
            a_s,
            &alt_hdr,
            TAC_CREAM_MUTED,
        );
        let edited_alt = t
            .uav_tablet_selected_wp
            .and_then(|i| t.uav_tablet_waypoints.get(i))
            .map_or(t.uav_tablet_cruise_alt_m, |w| w.cruise_alt_m);
        let step_box_x = inner_x + m.step_w + m.gap;
        let step_box_w = (inner_w - (m.step_w + m.gap) * 2.0).max(40.0);
        let alt_val_y = alt_y + m.sec_h;
        b.chamfered_panel(
            step_box_x,
            alt_val_y,
            step_box_w,
            m.btn_h,
            (4.0 * m.scale).round(),
            TAC_OLIVE_DARK,
            TAC_OLIVE_BORDER,
            1.3,
        );
        let alt_val = format!("{:.0} М", edited_alt);
        let alt_val_s = fitted_font(&alt_val, m.font_value, step_box_w - 8.0);
        b.text_centered(
            inner_x + inner_w * 0.5,
            alt_val_y + (m.btn_h - 7.0 * alt_val_s) * 0.5,
            alt_val_s,
            &alt_val,
            TAC_CREAM,
        );

        let show_orbit_stepper = !profile.supports_direct_dive
            || (t.uav_tablet_terminal_mode == 1
                && (profile.max_orbit_r_m - profile.min_orbit_r_m) > 1.0);
        if show_orbit_stepper {
            let oy = alt_val_y + m.btn_h + m.gap;
            let o_hdr = "РАДИУС ОРБИТЫ [SHFT+КОЛ]";
            let o_s = fitted_font(o_hdr, m.font_section, inner_w);
            b.text(
                inner_x,
                oy + (m.sec_h - 7.0 * o_s) * 0.35,
                o_s,
                o_hdr,
                TAC_CREAM_MUTED,
            );
            let orb_val_y = oy + m.sec_h;
            b.chamfered_panel(
                step_box_x,
                orb_val_y,
                step_box_w,
                m.btn_h,
                (4.0 * m.scale).round(),
                TAC_OLIVE_DARK,
                TAC_OLIVE_BORDER,
                1.3,
            );
            let orb_val = format!("{:.0} М", t.uav_tablet_orbit_radius_m);
            let orb_val_s = fitted_font(&orb_val, m.font_value, step_box_w - 8.0);
            b.text_centered(
                inner_x + inner_w * 0.5,
                orb_val_y + (m.btn_h - 7.0 * orb_val_s) * 0.5,
                orb_val_s,
                &orb_val,
                TAC_CREAM,
            );
        }

        // Readiness / warning banner directly above bottom action stack.
        // Skip the static empty-launcher amber banner when the clickable "ЗАРЯДИТЬ БПЛА [R]" button is shown!
        let has_any = t.uav_tablet_target_pos.is_some() || !t.uav_tablet_waypoints.is_empty();
        let warn_txt = uav_launch_disabled_reason(
            t.uav_tablet_selection,
            selected_launcher,
            t.uav_tablet_player_pos,
            has_any,
            t.uav_tablet_carries_puma,
        )
        .filter(|&msg| !(launcher_empty && msg == "ПУСКОВАЯ ПУСТА — ЗАРЯДИТЕ БПЛА"))
        .or_else(|| (!sharp_turns.is_empty()).then_some("ВНИМАНИЕ: ОСТРЫЙ ПОВОРОТ <45°"));
        if let Some(msg) = warn_txt {
            let bottom_stack_h = m.pad
                + m.primary_h
                + m.gap
                + if has_launcher_action_row {
                    m.btn_h + m.gap
                } else {
                    0.0
                };
            let wy = sidebar.y + sidebar.h - bottom_stack_h - m.warn_h;
            b.chamfered_panel(
                inner_x,
                wy,
                inner_w,
                m.warn_h,
                (4.0 * m.scale).round(),
                [0.24, 0.14, 0.06, 0.90],
                TAC_AMBER_BORDER,
                1.3,
            );
            let ws = fitted_font(msg, m.font_hint, (inner_w - 12.0).max(24.0));
            b.text_centered(
                inner_x + inner_w * 0.5,
                wy + (m.warn_h - 7.0 * ws) * 0.5,
                ws,
                msg,
                TAC_AMBER_BORDER,
            );
        }
    }

    // Draw all interactive sidebar buttons!
    for btn in &btns {
        let hovered = t.uav_tablet_cursor_px.is_some_and(|p| btn.rect.contains(p));
        draw_tactical_button(b, btn.rect, &btn.label, &btn.sub_label, btn.style, hovered);
    }

    // Backblast safety badge when a Shahed launcher is armed and ready to fire.
    if let Some(l) = selected_launcher
        && !is_in_flight
        && l.spec_id.contains("shahed")
        && l.state == 0
    {
        let badge_txt = "ВЫХЛОП 10М!";
        let max_bw = (w - map_min_x - m.margin).max(60.0);
        let badge_s = fitted_font(badge_txt, m.font_status, (max_bw - 20.0 * m.scale).max(40.0));
        let bw = (badge_txt.chars().count() as f32 * 6.0 * badge_s + 22.0 * m.scale).min(max_bw);
        let bh = m.warn_h;
        let bx = map_min_x;
        let by = m.sidebar_y;
        b.chamfered_panel(
            bx,
            by,
            bw,
            bh,
            (4.0 * m.scale).round(),
            TAC_DANGER_BG,
            TAC_AMBER_BORDER,
            1.6,
        );
        b.text_centered(
            bx + bw * 0.5,
            by + (bh - 7.0 * badge_s) * 0.5,
            badge_s,
            badge_txt,
            TAC_AMBER_BORDER,
        );
    }

    // Responsive bottom-right map key hint strip.
    let hint = "ЛКМ: ТОЧКА/ПЕРЕТАСК.  SHIFT+ЛКМ: ЦЕЛЬ  ПКМ: УДАЛ./ПОВОРОТ  КОЛЕСО: МАСШТАБ";
    let max_hw = (w - map_min_x - m.margin - 8.0).max(80.0);
    let hint_s = fitted_font(hint, m.font_hint, (max_hw - 24.0 * m.scale).max(40.0));
    let hw = (hint.chars().count() as f32 * 6.0 * hint_s + 24.0 * m.scale).min(max_hw);
    let hx = w - hw - m.margin;
    let hy = h - m.hint_bar_h - m.margin;
    b.chamfered_panel(
        hx,
        hy,
        hw,
        m.hint_bar_h,
        (4.0 * m.scale).round(),
        TAC_OLIVE_DARK,
        TAC_OLIVE_BORDER,
        1.2,
    );
    b.text_centered(
        hx + hw * 0.5,
        hy + (m.hint_bar_h - 7.0 * hint_s) * 0.5,
        hint_s,
        hint,
        TAC_CREAM_MUTED,
    );
}

#[derive(Clone, Copy)]
struct ArtyC2Theme {
    title: &'static str,
    panel_bg: [f32; 4],
    card_inner_bg: [f32; 4],
    border: [f32; 4],
    accent: [f32; 4],
    btn_bg: [f32; 4],
    btn_sel_bg: [f32; 4],
    text_main: [f32; 4],
    text_muted: [f32; 4],
    grid_line: [f32; 4],
}

fn arty_c2_theme(ru: bool) -> ArtyC2Theme {
    if ru {
        // RU ASUNO: deep olive-graphite + warm amber/gold accents.
        ArtyC2Theme {
            title: "АСУНО",
            panel_bg: [0.085, 0.098, 0.064, 0.84],
            card_inner_bg: [0.055, 0.066, 0.044, 0.88],
            border: [0.74, 0.64, 0.34, 0.88],
            accent: [0.96, 0.76, 0.24, 0.98],
            btn_bg: [0.095, 0.112, 0.072, 0.96],
            btn_sel_bg: [0.22, 0.24, 0.12, 0.98],
            text_main: [0.95, 0.95, 0.86, 0.98],
            text_muted: [0.76, 0.78, 0.64, 0.90],
            grid_line: [0.84, 0.76, 0.44, 0.14],
        }
    } else {
        // NATO SUO: slate-sage tactical dark + cyan/mint accents.
        ArtyC2Theme {
            title: "НАТО СУО",
            panel_bg: [0.060, 0.092, 0.092, 0.84],
            card_inner_bg: [0.040, 0.064, 0.066, 0.88],
            border: [0.36, 0.70, 0.66, 0.88],
            accent: [0.38, 0.92, 0.82, 0.98],
            btn_bg: [0.072, 0.112, 0.116, 0.96],
            btn_sel_bg: [0.12, 0.25, 0.25, 0.98],
            text_main: [0.92, 0.97, 0.95, 0.98],
            text_muted: [0.68, 0.82, 0.78, 0.90],
            grid_line: [0.42, 0.84, 0.78, 0.14],
        }
    }
}

/// Server `aim_bloom` spans `[1.0..=4.5]` (`1.0` = 100% converged, `4.5` = 0% converged).
const ARTY_MAX_AIM_BLOOM: f32 = 4.5;
const ARTY_SMOOTH_RATE: f32 = 14.0;
const ARTY_BLOOM_PREDICT_MAX_WINDOW_S: f32 = 0.35;
const ARTY_CEP_SEGMENTS: usize = 72;

#[inline]
#[must_use]
pub(crate) fn wrap_angle_pi(rad: f32) -> f32 {
    if !rad.is_finite() {
        return 0.0;
    }
    (rad + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

/// Maps server `aim_bloom ∈ [1.0..=4.5]` to convergence fraction `[0.0..=1.0]`
/// (`4.5 -> 0%`, `2.75 -> 50%`, `1.0 -> 100%`).
#[inline]
#[must_use]
pub(crate) fn arty_convergence_frac(aim_bloom: f32) -> f32 {
    if !aim_bloom.is_finite() {
        return 0.0;
    }
    ((ARTY_MAX_AIM_BLOOM - aim_bloom) / (ARTY_MAX_AIM_BLOOM - 1.0)).clamp(0.0, 1.0)
}

/// Sanitizes server-provided CEP semi-axes `(disp_lat_m, disp_long_m)` directly without
/// re-applying `aim_bloom` (the server already multiplies base dispersion by `aim_bloom`).
#[inline]
#[must_use]
pub(crate) fn arty_cep_radii_m(disp_lat_m: f32, disp_long_m: f32) -> (f32, f32) {
    let lat = if disp_lat_m.is_finite() {
        disp_lat_m.clamp(1.0, 180.0)
    } else {
        10.0
    };
    let long = if disp_long_m.is_finite() {
        disp_long_m.clamp(1.0, 240.0)
    } else {
        16.0
    };
    (lat, long)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SmoothedArtySolution {
    pub disp_lat_m: f32,
    pub disp_long_m: f32,
    pub target_yaw_rad: f32,
    pub aim_bloom: f32,
}

#[derive(Clone, Copy, Debug)]
struct LiveArtySmoothSnapshot {
    vehicle_id: u32,
    smoothed: SmoothedArtySolution,
    updated_at: Instant,
}

static LIVE_ARTY_SMOOTH: OnceLock<RwLock<Option<LiveArtySmoothSnapshot>>> = OnceLock::new();

pub(crate) fn publish_arty_smooth_snapshot(vehicle_id: u32, smoothed: SmoothedArtySolution) {
    let lock = LIVE_ARTY_SMOOTH.get_or_init(|| RwLock::new(None));
    if let Ok(mut guard) = lock.write() {
        *guard = Some(LiveArtySmoothSnapshot {
            vehicle_id,
            smoothed,
            updated_at: Instant::now(),
        });
    }
}

pub(crate) fn clear_arty_smooth_snapshot() {
    let Some(lock) = LIVE_ARTY_SMOOTH.get() else {
        return;
    };
    if lock.read().ok().is_some_and(|g| g.is_none()) {
        return;
    }
    if let Ok(mut guard) = lock.write() {
        *guard = None;
    }
}

#[must_use]
fn live_arty_smooth_snapshot(vehicle_id: u32) -> Option<SmoothedArtySolution> {
    let lock = LIVE_ARTY_SMOOTH.get()?;
    let guard = lock.read().ok()?;
    let snap = (*guard)?;
    if snap.vehicle_id == vehicle_id && snap.updated_at.elapsed().as_secs_f32() < 0.25 {
        Some(snap.smoothed)
    } else {
        None
    }
}

/// Frame-rate-independent 60+ FPS smoother & local convergence predictor for artillery CEP/azimuth/bloom.
#[derive(Clone, Debug, Default)]
pub(crate) struct ArtySolutionSmoother {
    initialized: bool,
    vehicle_id: u32,
    last_srv_lat: f32,
    last_srv_long: f32,
    last_srv_yaw: f32,
    last_srv_bloom: f32,
    last_target: [f64; 3],
    pred_bloom: f32,
    since_srv_update_s: f32,
    disp_lat_m: f32,
    disp_long_m: f32,
    disp_yaw_rad: f32,
    disp_bloom: f32,
}

impl ArtySolutionSmoother {
    pub(crate) fn reset(&mut self) {
        self.initialized = false;
    }

    #[must_use]
    pub(crate) fn step(
        &mut self,
        sol: Option<&IndirectSolutionMsg>,
        aim_target: [f64; 3],
        dt: f32,
        settle_time_s: f32,
        stationary_aligned: bool,
    ) -> Option<SmoothedArtySolution> {
        let Some(sol) = sol else {
            self.initialized = false;
            return None;
        };
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.25)
        } else {
            0.0
        };
        let srv_bloom = if sol.aim_bloom.is_finite() {
            sol.aim_bloom.clamp(1.0, ARTY_MAX_AIM_BLOOM)
        } else {
            1.0
        };
        let (srv_lat, srv_long) = arty_cep_radii_m(sol.disp_lat_m, sol.disp_long_m);
        let srv_yaw = wrap_angle_pi(sol.target_yaw_rad);

        if !self.initialized || self.vehicle_id != sol.vehicle_id {
            self.initialized = true;
            self.vehicle_id = sol.vehicle_id;
            self.last_srv_lat = srv_lat;
            self.last_srv_long = srv_long;
            self.last_srv_yaw = srv_yaw;
            self.last_srv_bloom = srv_bloom;
            self.last_target = aim_target;
            self.pred_bloom = srv_bloom;
            self.since_srv_update_s = 0.0;
            self.disp_lat_m = srv_lat;
            self.disp_long_m = srv_long;
            self.disp_yaw_rad = srv_yaw;
            self.disp_bloom = srv_bloom;
            return Some(SmoothedArtySolution {
                disp_lat_m: self.disp_lat_m,
                disp_long_m: self.disp_long_m,
                target_yaw_rad: self.disp_yaw_rad,
                aim_bloom: self.disp_bloom,
            });
        }

        let srv_changed = (srv_bloom - self.last_srv_bloom).abs() > 1e-4
            || (srv_lat - self.last_srv_lat).abs() > 1e-4
            || (srv_long - self.last_srv_long).abs() > 1e-4
            || wrap_angle_pi(srv_yaw - self.last_srv_yaw).abs() > 1e-4;
        let target_moved_sq = (aim_target[0] - self.last_target[0]).powi(2)
            + (aim_target[1] - self.last_target[1]).powi(2)
            + (aim_target[2] - self.last_target[2]).powi(2);
        let target_stationary = target_moved_sq <= 0.04;
        self.last_target = aim_target;

        if srv_changed {
            self.last_srv_lat = srv_lat;
            self.last_srv_long = srv_long;
            self.last_srv_yaw = srv_yaw;
            self.last_srv_bloom = srv_bloom;
            self.since_srv_update_s = 0.0;
            self.pred_bloom = srv_bloom;
        } else {
            self.since_srv_update_s = (self.since_srv_update_s + dt).min(10.0);
            if target_stationary
                && stationary_aligned
                && self.pred_bloom > 1.0
                && self.since_srv_update_s <= ARTY_BLOOM_PREDICT_MAX_WINDOW_S
            {
                let settle_s = if settle_time_s.is_finite() {
                    settle_time_s.clamp(0.5, 12.0)
                } else {
                    2.5
                };
                // Conservative 85% of server decay rate avoids overshooting ahead of the next 10 Hz push.
                let pred_decay = 0.85 * ((ARTY_MAX_AIM_BLOOM - 1.0) / settle_s) * dt;
                self.pred_bloom = (self.pred_bloom - pred_decay).max(1.0);
            }
        }

        let bloom_ratio = if srv_bloom > 1.0 {
            (self.pred_bloom / srv_bloom).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let (target_lat, target_long) =
            arty_cep_radii_m(srv_lat * bloom_ratio, srv_long * bloom_ratio);

        let alpha = 1.0 - (-ARTY_SMOOTH_RATE * dt).exp();
        self.disp_lat_m += (target_lat - self.disp_lat_m) * alpha;
        self.disp_long_m += (target_long - self.disp_long_m) * alpha;
        let yaw_delta = wrap_angle_pi(srv_yaw - self.disp_yaw_rad);
        self.disp_yaw_rad = wrap_angle_pi(self.disp_yaw_rad + yaw_delta * alpha);
        self.disp_bloom += (self.pred_bloom - self.disp_bloom) * alpha;

        Some(SmoothedArtySolution {
            disp_lat_m: self.disp_lat_m,
            disp_long_m: self.disp_long_m,
            target_yaw_rad: self.disp_yaw_rad,
            aim_bloom: self.disp_bloom,
        })
    }
}

fn try_reserve_map_label(
    placed: &mut Vec<UiRect>,
    safe_map: UiRect,
    w: f32,
    h: f32,
    rect: UiRect,
) -> bool {
    if rect.x < safe_map.x.max(4.0)
        || rect.y < safe_map.y.max(4.0)
        || rect.x + rect.w > (safe_map.x + safe_map.w).min(w - 4.0)
        || rect.y + rect.h > (safe_map.y + safe_map.h).min(h - 4.0)
    {
        return false;
    }
    let padded = UiRect::new(rect.x - 1.5, rect.y - 1.5, rect.w + 3.0, rect.h + 3.0);
    if placed.iter().any(|&p| rects_overlap(p, padded)) {
        return false;
    }
    placed.push(padded);
    true
}

#[allow(clippy::too_many_arguments)]
fn draw_arty_c2_button(
    b: &mut HudBatch,
    r: UiRect,
    label: &str,
    key_hint: &str,
    style: UiBtnStyle,
    hovered: bool,
    theme: &ArtyC2Theme,
    progress_fill: Option<f32>,
    scale: f32,
) {
    let (mut bg, mut border, ink) = match style {
        UiBtnStyle::Normal => (theme.btn_bg, theme.border, theme.text_main),
        UiBtnStyle::Selected => (theme.btn_sel_bg, theme.accent, theme.text_main),
        UiBtnStyle::PrimaryAmber => (TAC_AMBER_BG, TAC_AMBER_BORDER, TAC_DARK_TEXT),
        UiBtnStyle::PrimaryGreen => (TAC_GREEN_BG, TAC_GREEN_BORDER, TAC_CREAM),
        UiBtnStyle::Danger => (TAC_DANGER_BG, TAC_DANGER_BORDER, TAC_CREAM),
        UiBtnStyle::Disabled => (TAC_DISABLED_BG, TAC_DISABLED_BORDER, TAC_DISABLED_TEXT),
    };
    if hovered && style != UiBtnStyle::Disabled {
        bg[0] = (bg[0] + 0.06).min(1.0);
        bg[1] = (bg[1] + 0.07).min(1.0);
        bg[2] = (bg[2] + 0.06).min(1.0);
        border = [
            (border[0] + 0.12).min(1.0),
            (border[1] + 0.12).min(1.0),
            (border[2] + 0.12).min(1.0),
            1.0,
        ];
    }
    bg[3] = 1.0;
    let cut = (r.h * 0.16).clamp(3.0, 5.5);
    b.chamfered_panel(r.x, r.y, r.w, r.h, cut, bg, border, 1.35);

    // Optional live outrigger deploy/retract fill bar inside button body.
    if let Some(frac) = progress_fill {
        let f = frac.clamp(0.0, 1.0);
        if f > 0.01 && f < 0.995 {
            let fw = ((r.w - 4.0) * f).max(2.0);
            b.rect(
                r.x + 2.0,
                r.y + 2.0,
                fw,
                (r.h - 4.0).max(2.0),
                [theme.accent[0], theme.accent[1], theme.accent[2], 0.28],
            );
        }
    }

    // 2.5 px active LED indicator bar along bottom edge for selected/primary controls.
    if style == UiBtnStyle::Selected || style == UiBtnStyle::Danger {
        let led_col = if style == UiBtnStyle::Danger {
            TAC_DANGER_BORDER
        } else {
            theme.accent
        };
        let inset = (cut + 2.0).min(r.w * 0.25);
        let led_w = (r.w - inset * 2.0).max(4.0);
        b.rect(r.x + (r.w - led_w) * 0.5, r.y + r.h - 2.5, led_w, 2.5, led_col);
    }

    let inner_w = (r.w - 4.0).max(5.0);
    let cx = (r.x + r.w * 0.5).round();
    let short_hint = if key_hint == "ПРОБЕЛ" && r.w < 68.0 {
        "ПРБ"
    } else {
        key_hint
    };
    let show_hint = !short_hint.is_empty()
        && r.h >= 34.0
        && legible_text_width(short_hint, 1.0) <= inner_w;

    if show_hint {
        let hint_y = (r.y + r.h - 11.0).round();
        let avail_lbl_h = (hint_y - r.y - 4.0).max(7.0);
        let pref_s = (1.15 * scale).min(avail_lbl_h / 7.0).max(1.0);
        let lbl_s = fitted_font(label, pref_s, inner_w).max(1.0);
        let disp = truncate_to_width(label, lbl_s, inner_w);
        let lbl_y = (r.y + 3.0 + (avail_lbl_h - 7.0 * lbl_s) * 0.5).round();
        if !disp.is_empty() && lbl_y + 7.0 * lbl_s <= hint_y - 1.0 {
            let tw = legible_text_width(&disp, lbl_s);
            let tx = (cx - tw * 0.5).clamp(r.x + 2.0, (r.x + r.w - tw - 2.0).max(r.x + 2.0));
            b.text_shadow(tx, lbl_y, lbl_s, &disp, ink);
        }
        let hint_col = if style == UiBtnStyle::PrimaryAmber {
            [0.20, 0.16, 0.06, 0.94]
        } else {
            theme.text_muted
        };
        let hw = legible_text_width(short_hint, 1.0);
        let hx = (cx - hw * 0.5).round().clamp(r.x + 2.0, (r.x + r.w - hw - 2.0).max(r.x + 2.0));
        b.text(hx, hint_y, 1.0, short_hint, hint_col);
    } else {
        let pref_s = (1.18 * scale).min((r.h - 6.0) / 7.0).max(1.0);
        let lbl_s = fitted_font(label, pref_s, inner_w).max(1.0);
        let disp = truncate_to_width(label, lbl_s, inner_w);
        if !disp.is_empty() {
            let tw = legible_text_width(&disp, lbl_s);
            let tx = (cx - tw * 0.5).clamp(r.x + 2.0, (r.x + r.w - tw - 2.0).max(r.x + 2.0));
            let ty = (r.y + (r.h - 7.0 * lbl_s) * 0.5).round();
            b.text_shadow(tx, ty, lbl_s, &disp, ink);
        }
    }
}

/// Full C2 Artillery Tactical Map (`M`): 2 live themes (NATO SUO / RU ASUNO) on frosted SDF glass,
/// 3 non-overlapping zones (Top Header + Live North Compass, Always-Visible Right Ballistic Card,
/// 3-Cluster Bottom Dock) + projected 50/100m grid, dynamic scale bar, heading arrow & MLRS ±20° danger sector.
fn draw_artillery_tactical_map(
    b: &mut HudBatch,
    t: &ExtractedTacticalHud,
    w: f32,
    h: f32,
    clip_from_rel: Option<Mat4>,
    cam_sec: [i32; 3],
) {
    let caps = &t.arty_caps;
    let sol_ref = t.arty_solution.as_ref();
    let theme = arty_c2_theme(t.arty_theme_ru);
    let m = arty_map_metrics(w, h);
    let s = m.scale;
    let mut placed_map_labels: Vec<UiRect> = Vec::with_capacity(24);

    // 1. Cartography layer: projected 50 m / 100 m tactical grid inside safe_map_rect.
    if clip_from_rel.is_some() {
        let grid_step = if t.arty_altitude_m < 65.0 { 50.0 } else { 100.0 };
        let base_x = (t.arty_center_x / grid_step).floor() * grid_step;
        let base_z = (t.arty_center_z / grid_step).floor() * grid_step;
        let gy = caps.own_pos[1];
        let sm = m.safe_map_rect;
        let in_map = |px: f32, py: f32| {
            px >= sm.x && px <= sm.x + sm.w && py >= sm.y && py <= sm.y + sm.h
        };
        for k in -4..=4 {
            let gx = base_x + f64::from(k) * grid_step;
            let mut prev: Option<(f32, f32)> = None;
            for j in -4..=4 {
                let gz = base_z + f64::from(j) * grid_step;
                let cur = project_world_pt([gx, gy, gz], clip_from_rel, cam_sec, w, h);
                if let (Some((x0, y0)), Some((x1, y1))) = (prev, cur)
                    && (in_map(x0, y0) || in_map(x1, y1))
                {
                    b.line(x0, y0, x1, y1, 1.0, theme.grid_line);
                }
                prev = cur;
            }
            let gz = base_z + f64::from(k) * grid_step;
            let mut prev_h: Option<(f32, f32)> = None;
            for j in -4..=4 {
                let gx2 = base_x + f64::from(j) * grid_step;
                let cur = project_world_pt([gx2, gy, gz], clip_from_rel, cam_sec, w, h);
                if let (Some((x0, y0)), Some((x1, y1))) = (prev_h, cur)
                    && (in_map(x0, y0) || in_map(x1, y1))
                {
                    b.line(x0, y0, x1, y1, 1.0, theme.grid_line);
                }
                prev_h = cur;
            }
        }
    }

    // 2. Own vehicle marker + heading arrow (`caps.own_yaw_rad`) + MLRS cab danger sector (±20°).
    if let Some((vx, vy)) = project_world_pt(caps.own_pos, clip_from_rel, cam_sec, w, h)
        && m.safe_map_rect.contains(Vec2::new(vx, vy))
    {
        let yaw = f64::from(caps.own_yaw_rad);
        if caps.mlrs_mode != MlrsFireMode::None {
            let fan_r = 22.0_f64;
            let half_rad = 20.0_f64.to_radians();
            let steps = 8usize;
            let mut rim: Vec<(f32, f32)> = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let a = yaw - half_rad + (2.0 * half_rad) * (i as f64 / steps as f64);
                let pt = [
                    caps.own_pos[0] - a.sin() * fan_r,
                    caps.own_pos[1] + 0.5,
                    caps.own_pos[2] + a.cos() * fan_r,
                ];
                if let Some(sp) = project_world_pt(pt, clip_from_rel, cam_sec, w, h) {
                    rim.push(sp);
                }
            }
            for seg in rim.windows(2) {
                b.push_tri(
                    [vx, vy],
                    [seg[0].0, seg[0].1],
                    [seg[1].0, seg[1].1],
                    [0.96, 0.28, 0.18, 0.22],
                );
            }
            if let (Some(&first), Some(&last)) = (rim.first(), rim.last()) {
                let edge_col = [0.98, 0.44, 0.22, 0.78];
                b.line(vx, vy, first.0, first.1, 1.4, edge_col);
                b.line(vx, vy, last.0, last.1, 1.4, edge_col);
            }
        }
        // Own-vehicle forward heading arrow.
        let fwd_pt = [
            caps.own_pos[0] - yaw.sin() * 18.0,
            caps.own_pos[1] + 0.5,
            caps.own_pos[2] + yaw.cos() * 18.0,
        ];
        if let Some((hx, hy)) = project_world_pt(fwd_pt, clip_from_rel, cam_sec, w, h) {
            let dx = hx - vx;
            let dy = hy - vy;
            let len = dx.hypot(dy);
            if len > 6.0 {
                let ux = dx / len;
                let uy = dy / len;
                let px = -uy;
                let py = ux;
                b.line(vx, vy, hx, hy, 2.0, theme.accent);
                let head = 7.0 * s;
                b.push_tri(
                    [hx, hy],
                    [hx - ux * head + px * head * 0.55, hy - uy * head + py * head * 0.55],
                    [hx - ux * head - px * head * 0.55, hy - uy * head - py * head * 0.55],
                    theme.accent,
                );
            }
        }
        draw_corner_bracket(b, vx, vy, 13.0, 5.0, 2.0, theme.accent);
        let tag = match caps.mlrs_mode {
            MlrsFireMode::None => "САУ",
            _ => "РСЗО",
        };
        let ts = 1.1 * s;
        let tw = legible_text_width(tag, ts);
        let tr = UiRect::new(vx - tw * 0.5, vy + 16.0, tw, 7.0 * ts);
        if try_reserve_map_label(&mut placed_map_labels, m.safe_map_rect, w, h, tr) {
            b.text_shadow(tr.x, tr.y, ts, tag, theme.text_main);
        }
    }

    // 3. 3D-projected recon markers & laser spots strictly inside `safe_map_rect`.
    if let Some(ref snap) = t.arty_snapshot {
        for blip in &snap.blips {
            let Some((bx, by)) = project_world_pt(blip.pos, clip_from_rel, cam_sec, w, h) else {
                continue;
            };
            if !m.safe_map_rect.contains(Vec2::new(bx, by)) {
                continue;
            }
            let bcol = match blip.team {
                1 => [0.42, 0.92, 0.72, 0.95],
                2 => [0.98, 0.34, 0.24, 0.96],
                _ => theme.text_main,
            };
            draw_corner_bracket(b, bx, by, 8.5, 3.8, 1.6, bcol);
            b.rect(bx - 2.5, by - 2.5, 5.0, 5.0, bcol);
            if blip.unit_kind == 6 {
                b.arc(bx, by, 24.0, 0.0, 360.0, 24, 1.2, [0.98, 0.42, 0.22, 0.55]);
            }
            let kind_tag = match blip.unit_kind {
                0 => "ТАНК",
                1 => "САУ",
                2 => "РСЗО",
                3 => "ПЕХ",
                4 | 5 => "БПЛА",
                _ => "РЭБ",
            };
            let lbl = if blip.team == 2 && blip.remaining_s > 0.5 {
                format!("{kind_tag} {:.0}С", blip.remaining_s)
            } else {
                kind_tag.to_owned()
            };
            let ls = 1.05 * s;
            let lr = UiRect::new(bx + 11.0, by - 3.5 * ls, legible_text_width(&lbl, ls), 7.0 * ls);
            if try_reserve_map_label(&mut placed_map_labels, m.safe_map_rect, w, h, lr) {
                b.text_shadow(lr.x, lr.y, ls, &lbl, bcol);
            }
        }
        for spot in &snap.laser_spots {
            let Some((sx, sy)) = project_world_pt(spot.pos, clip_from_rel, cam_sec, w, h) else {
                continue;
            };
            if !m.safe_map_rect.contains(Vec2::new(sx, sy)) {
                continue;
            }
            let col = [1.0, 0.26, 0.20, 0.96];
            b.arc(sx, sy, 9.5, 0.0, 360.0, 20, 1.8, col);
            let lbl = format!("ЛАЗЕР {:.0}С", spot.remaining_s);
            let ls = 1.05 * s;
            let lr = UiRect::new(sx + 12.0, sy - 3.5 * ls, legible_text_width(&lbl, ls), 7.0 * ls);
            if try_reserve_map_label(&mut placed_map_labels, m.safe_map_rect, w, h, lr) {
                b.text_shadow(lr.x, lr.y, ls, &lbl, col);
            }
        }
    }

    // 4. Ballistic trajectory arc + CEP dispersion ellipse + target reticle.
    let display_sol: Option<SmoothedArtySolution> = sol_ref.map(|sol| {
        if let Some(smoothed) = live_arty_smooth_snapshot(sol.vehicle_id) {
            smoothed
        } else {
            let (disp_lat_m, disp_long_m) = arty_cep_radii_m(sol.disp_lat_m, sol.disp_long_m);
            SmoothedArtySolution {
                disp_lat_m,
                disp_long_m,
                target_yaw_rad: wrap_angle_pi(sol.target_yaw_rad),
                aim_bloom: if sol.aim_bloom.is_finite() {
                    sol.aim_bloom
                } else {
                    1.0
                },
            }
        }
    });
    let feasible = sol_ref.is_none_or(super::artillery::solution_allows_fire);
    let ret_col = if feasible {
        theme.accent
    } else {
        TAC_DANGER_BORDER
    };
    let dark_backing = [0.02, 0.03, 0.02, 0.62];
    let aim_target = t.arty_target_a.unwrap_or(t.arty_target_world);
    let apex_opt = sol_ref.map(|sol| f64::from(sol.apex_y));
    let arc_pts = sample_ballistic_arc(caps.own_pos, aim_target, apex_opt, t.arty_arc == 1, 28);
    if let (Some((gx, gy)), Some((tx, ty))) = (
        project_world_pt(caps.own_pos, clip_from_rel, cam_sec, w, h),
        project_world_pt(aim_target, clip_from_rel, cam_sec, w, h),
    ) {
        draw_dashed_line(
            b,
            gx,
            gy,
            tx,
            ty,
            9.0 * s,
            6.0 * s,
            3.6 * s,
            [0.02, 0.03, 0.02, 0.44],
        );
        draw_dashed_line(
            b,
            gx,
            gy,
            tx,
            ty,
            9.0 * s,
            6.0 * s,
            2.2 * s,
            [theme.border[0], theme.border[1], theme.border[2], 0.68],
        );
    }
    let arc_screen: Vec<Option<(f32, f32)>> = arc_pts
        .iter()
        .map(|&pt| project_world_pt(pt, clip_from_rel, cam_sec, w, h))
        .collect();
    for seg in arc_screen.windows(2) {
        if let (Some((x0, y0)), Some((x1, y1))) = (seg[0], seg[1]) {
            b.line(x0, y0, x1, y1, 4.4 * s, [0.02, 0.03, 0.02, 0.56]);
        }
    }
    for seg in arc_screen.windows(2) {
        if let (Some((x0, y0)), Some((x1, y1))) = (seg[0], seg[1]) {
            b.line(x0, y0, x1, y1, 2.8 * s, [ret_col[0], ret_col[1], ret_col[2], 0.92]);
        }
    }

    let (disp_lat, disp_long, yaw_rad, obstacle) = if let Some(dsol) = display_sol {
        (
            f64::from(dsol.disp_lat_m),
            f64::from(dsol.disp_long_m),
            f64::from(dsol.target_yaw_rad),
            sol_ref.and_then(|sol| sol.obstacle_hit),
        )
    } else {
        (10.0, 16.0, 0.0, None)
    };
    let cyaw = yaw_rad.cos();
    let syaw = yaw_rad.sin();
    let mut cep_ring: Vec<Option<(f32, f32)>> = Vec::with_capacity(ARTY_CEP_SEGMENTS + 1);
    for i in 0..=ARTY_CEP_SEGMENTS {
        let a = (i as f64 / ARTY_CEP_SEGMENTS as f64) * std::f64::consts::TAU;
        let lx = a.cos() * disp_lat;
        let lz = a.sin() * disp_long;
        let p = [
            aim_target[0] + lx * cyaw - lz * syaw,
            aim_target[1] + 0.4,
            aim_target[2] + lx * syaw + lz * cyaw,
        ];
        cep_ring.push(project_world_pt(p, clip_from_rel, cam_sec, w, h));
    }
    let mut projected_any_cep = false;
    for seg in cep_ring.windows(2) {
        if let (Some((x0, y0)), Some((x1, y1))) = (seg[0], seg[1]) {
            projected_any_cep = true;
            b.line(x0, y0, x1, y1, 4.6 * s, dark_backing);
        }
    }
    for seg in cep_ring.windows(2) {
        if let (Some((x0, y0)), Some((x1, y1))) = (seg[0], seg[1]) {
            b.line(x0, y0, x1, y1, 3.0 * s, [ret_col[0], ret_col[1], ret_col[2], 0.94]);
        }
    }
    let map_cx = m.safe_map_rect.x + m.safe_map_rect.w * 0.5;
    let map_cy = m.safe_map_rect.y + m.safe_map_rect.h * 0.5;
    let (rx, ry) =
        project_world_pt(aim_target, clip_from_rel, cam_sec, w, h).unwrap_or((map_cx, map_cy));
    if !projected_any_cep && m.safe_map_rect.contains(Vec2::new(rx, ry)) {
        b.arc(rx, ry, 26.0 * s, 0.0, 360.0, 64, 4.6 * s, dark_backing);
        b.arc(rx, ry, 26.0 * s, 0.0, 360.0, 64, 3.0 * s, ret_col);
    }
    if m.safe_map_rect.contains(Vec2::new(rx, ry)) {
        draw_corner_bracket(b, rx, ry, 12.0 * s, 5.0 * s, 3.6 * s, dark_backing);
        b.line(rx - 6.5 * s, ry, rx + 6.5 * s, ry, 3.2 * s, dark_backing);
        b.line(rx, ry - 6.5 * s, rx, ry + 6.5 * s, 3.2 * s, dark_backing);
        draw_corner_bracket(b, rx, ry, 12.0 * s, 5.0 * s, 2.2 * s, ret_col);
        b.line(rx - 6.5 * s, ry, rx + 6.5 * s, ry, 1.8 * s, ret_col);
        b.line(rx, ry - 6.5 * s, rx, ry + 6.5 * s, 1.8 * s, ret_col);
    }

    // 5. Platform-specific pattern overlays (Grad Area, Grad Line A-B, HIMARS numbered pins).
    let mut himars_pins: Vec<[f64; 3]> = Vec::new();
    if let Some(a) = t.arty_target_a {
        himars_pins.push(a);
        himars_pins.extend_from_slice(&t.arty_extra_targets);
    }
    if caps.mlrs_mode == MlrsFireMode::AreaCreepingSalvo {
        if t.arty_fire_mode == 2 {
            let r = f64::from(t.arty_zone_radius_m.max(25.0));
            const ZONE_SEGMENTS: usize = 64;
            let mut zone_ring: Vec<Option<(f32, f32)>> = Vec::with_capacity(ZONE_SEGMENTS + 1);
            for i in 0..=ZONE_SEGMENTS {
                let a = (i as f64 / ZONE_SEGMENTS as f64) * std::f64::consts::TAU;
                let p = [aim_target[0] + a.cos() * r, aim_target[1] + 0.5, aim_target[2] + a.sin() * r];
                zone_ring.push(project_world_pt(p, clip_from_rel, cam_sec, w, h));
            }
            for seg in zone_ring.windows(2) {
                if let (Some((x0, y0)), Some((x1, y1))) = (seg[0], seg[1]) {
                    b.line(x0, y0, x1, y1, 3.6 * s, [0.02, 0.03, 0.02, 0.52]);
                }
            }
            for seg in zone_ring.windows(2) {
                if let (Some((x0, y0)), Some((x1, y1))) = (seg[0], seg[1]) {
                    b.line(x0, y0, x1, y1, 2.2 * s, [0.95, 0.78, 0.28, 0.82]);
                }
            }
        } else if t.arty_fire_mode == 3
            && let Some(pa) = t.arty_target_a
        {
            let pb = t.arty_target_b.unwrap_or(t.arty_target_world);
            if let (Some((ax, ay)), Some((bx, by))) = (
                project_world_pt(pa, clip_from_rel, cam_sec, w, h),
                project_world_pt(pb, clip_from_rel, cam_sec, w, h),
            ) {
                draw_dashed_line(b, ax, ay, bx, by, 10.0 * s, 6.0 * s, 4.0 * s, [0.02, 0.03, 0.02, 0.52]);
                draw_dashed_line(b, ax, ay, bx, by, 10.0 * s, 6.0 * s, 2.6 * s, TAC_AMBER_BORDER);
                for (px, py, ch) in [(ax, ay, "А"), (bx, by, "Б")] {
                    let br = UiRect::new(px - 11.0, py - 24.0, 22.0, 17.0);
                    if try_reserve_map_label(&mut placed_map_labels, m.safe_map_rect, w, h, br) {
                        b.chamfered_panel(br.x, br.y, br.w, br.h, 3.0, TAC_AMBER_BG, TAC_AMBER_BORDER, 1.2);
                        b.text_centered(br.x + br.w * 0.5, br.y + 5.0, 1.1, ch, TAC_DARK_TEXT);
                    }
                }
            }
        }
    } else if caps.mlrs_mode == MlrsFireMode::MultiTargetGmlrs {
        for (i, pt) in himars_pins.iter().enumerate() {
            if let Some((px, py)) = project_world_pt(*pt, clip_from_rel, cam_sec, w, h)
                && m.safe_map_rect.contains(Vec2::new(px, py))
            {
                draw_corner_bracket(b, px, py, 9.5 * s, 4.0 * s, 3.4 * s, dark_backing);
                draw_corner_bracket(b, px, py, 9.5 * s, 4.0 * s, 2.0 * s, TAC_AMBER_BORDER);
                let tag = format!("#{}", i + 1);
                let br = UiRect::new(px - 14.0, py - 24.0, 28.0, 17.0);
                if try_reserve_map_label(&mut placed_map_labels, m.safe_map_rect, w, h, br) {
                    b.chamfered_panel(br.x, br.y, br.w, br.h, 3.0, theme.btn_sel_bg, TAC_AMBER_BORDER, 1.2);
                    b.text_centered(br.x + br.w * 0.5, br.y + 5.0, 1.1, &tag, theme.text_main);
                }
            }
        }
    }

    // Crest obstacle marker.
    if let Some(obs) = obstacle {
        let (ox_px, oy_px) =
            project_world_pt(obs, clip_from_rel, cam_sec, w, h).unwrap_or((rx, ry - 36.0));
        if m.safe_map_rect.contains(Vec2::new(ox_px, oy_px)) {
            let d = 9.0 * s;
            b.line(ox_px - d, oy_px - d, ox_px + d, oy_px + d, 4.0 * s, dark_backing);
            b.line(ox_px + d, oy_px - d, ox_px - d, oy_px + d, 4.0 * s, dark_backing);
            b.line(ox_px - d, oy_px - d, ox_px + d, oy_px + d, 2.4 * s, TAC_DANGER_BORDER);
            b.line(ox_px + d, oy_px - d, ox_px - d, oy_px + d, 2.4 * s, TAC_DANGER_BORDER);
            let lbl = "РЕЛЬЕФ!";
            let ls = 1.1 * s;
            let lw = legible_text_width(lbl, ls);
            let lr = UiRect::new(ox_px - lw * 0.5, oy_px - 22.0, lw, 7.0 * ls);
            if try_reserve_map_label(&mut placed_map_labels, m.safe_map_rect, w, h, lr) {
                b.text_shadow(lr.x, lr.y, ls, lbl, TAC_DANGER_BORDER);
            }
        }
    }

    // Compact target pill near reticle (strictly inside safe_map_rect and never saying ГОТОВ without live solution).
    let dist_m = (aim_target[0] - caps.own_pos[0]).hypot(aim_target[2] - caps.own_pos[2]);
    let ret_tag = if let Some(sol) = sol_ref {
        let st = if sol.feasible {
            "ЦЕЛЬ"
        } else if super::artillery::solution_allows_fire(sol) {
            "ПРЕПЯТСТВИЕ · ПУСК"
        } else {
            "НЕТ РЕШ."
        };
        format!("{dist_m:.0}М · {:.1}С · {st}", sol.flight_time_s)
    } else {
        format!("{dist_m:.0}М")
    };
    let ret_fs = (1.05 * s).max(1.0);
    let ret_w = legible_text_width(&ret_tag, ret_fs) + 12.0;
    let ret_h = (7.0 * ret_fs + 8.0).round();
    let cand_y = if ry + 18.0 + ret_h <= m.safe_map_rect.y + m.safe_map_rect.h {
        ry + 18.0
    } else {
        ry - 18.0 - ret_h
    };
    let pill_r = UiRect::new(
        (rx - ret_w * 0.5).clamp(m.safe_map_rect.x + 2.0, (m.safe_map_rect.x + m.safe_map_rect.w - ret_w - 2.0).max(m.safe_map_rect.x + 2.0)),
        cand_y,
        ret_w,
        ret_h,
    );
    if !m.compact && try_reserve_map_label(&mut placed_map_labels, m.safe_map_rect, w, h, pill_r) {
        b.chamfered_panel(pill_r.x, pill_r.y, pill_r.w, pill_r.h, 3.5, theme.card_inner_bg, ret_col, 1.15);
        b.text_shadow(pill_r.x + 6.0, pill_r.y + 4.0, ret_fs, &ret_tag, theme.text_main);
    }

    // 6. Dynamic Cartography Scale Bar (bottom-left of safe_map_rect).
    if m.safe_map_rect.w >= 150.0 && m.safe_map_rect.h >= 110.0 {
        let px_per_m = match (
            project_world_pt([t.arty_center_x, caps.own_pos[1], t.arty_center_z], clip_from_rel, cam_sec, w, h),
            project_world_pt([t.arty_center_x + 50.0, caps.own_pos[1], t.arty_center_z], clip_from_rel, cam_sec, w, h),
        ) {
            (Some((x0, y0)), Some((x1, y1))) => ((x1 - x0).hypot(y1 - y0) / 50.0).clamp(0.15, 25.0),
            _ => (h / (t.arty_altitude_m.max(24.0) * 1.15)).clamp(0.25, 20.0),
        };
        let mut chosen_m = 100.0_f32;
        for &cand in &[25.0_f32, 50.0, 100.0, 250.0, 500.0] {
            let px = cand * px_per_m;
            if px >= 44.0 * s && px <= 128.0 * s {
                chosen_m = cand;
                break;
            }
        }
        let bar_px = (chosen_m * px_per_m).clamp(40.0 * s, (m.safe_map_rect.w - 24.0).min(132.0 * s));
        let sb_lbl = format!("{chosen_m:.0} М");
        let sb_fs = 1.0 * s;
        let sb_x = m.safe_map_rect.x + 8.0 * s;
        let sb_y = m.safe_map_rect.y + m.safe_map_rect.h - 10.0 * s;
        let lbl_rect = UiRect::new(sb_x, sb_y - 7.0 * sb_fs - 4.0, legible_text_width(&sb_lbl, sb_fs), 7.0 * sb_fs);
        if try_reserve_map_label(&mut placed_map_labels, m.safe_map_rect, w, h, lbl_rect) {
            b.line(sb_x, sb_y, sb_x + bar_px, sb_y, 1.8, theme.text_main);
            b.line(sb_x, sb_y - 4.0 * s, sb_x, sb_y + 1.0, 1.6, theme.text_main);
            b.line(sb_x + bar_px, sb_y - 4.0 * s, sb_x + bar_px, sb_y + 1.0, 1.6, theme.text_main);
            b.text_shadow(lbl_rect.x, lbl_rect.y, sb_fs, &sb_lbl, theme.text_main);
        }
    }

    // ==================== ZONE 1: TOP HEADER STRIP + LIVE NORTH COMPASS ====================
    let hdr = m.top_header_rect;
    b.ui_panel(hdr.x, hdr.y, hdr.w, hdr.h, -5.0 * s, theme.panel_bg, theme.border, true, w, h);
    b.rect(hdr.x + 6.0, hdr.y + 1.0, (hdr.w - 12.0).max(4.0), 1.0, [1.0, 1.0, 1.0, 0.14]);

    // Center: Live North Compass rotated by `t.arty_cam_yaw_deg`.
    let ccx = (hdr.x + hdr.w * 0.5).round();
    let ccy = (hdr.y + hdr.h * 0.5).round();
    let dial_r = (hdr.h * 0.33).clamp(6.5, 13.0);
    let cam_yaw_rad = t.arty_cam_yaw_deg.to_radians();
    let (ndx, ndy) = (cam_yaw_rad.sin(), cam_yaw_rad.cos());
    let hdg_deg = (t.arty_cam_yaw_deg - 180.0).rem_euclid(360.0);
    let dial_cx = if w >= 460.0 { ccx - 22.0 * s } else { ccx - 6.0 };
    b.arc(dial_cx, ccy, dial_r, 0.0, 360.0, 20, 1.2, theme.border);
    let tip = [dial_cx + ndx * (dial_r - 1.5), ccy + ndy * (dial_r - 1.5)];
    let perp = [-ndy, ndx];
    let base_l = [dial_cx - ndx * 2.5 + perp[0] * 3.0, ccy - ndy * 2.5 + perp[1] * 3.0];
    let base_r = [dial_cx - ndx * 2.5 - perp[0] * 3.0, ccy - ndy * 2.5 - perp[1] * 3.0];
    b.push_tri(tip, base_l, base_r, [0.98, 0.36, 0.24, 0.98]);

    let compass_txt = if w >= 460.0 {
        format!("С {:03.0}°", hdg_deg)
    } else {
        "С".to_owned()
    };
    let comp_fs = if m.compact { 1.0 } else { (1.12 * s).max(1.0) };
    let comp_tx = (dial_cx + dial_r + 5.0).round();
    let comp_ty = (ccy - 3.5 * comp_fs).round();
    b.text_shadow(comp_tx, comp_ty, comp_fs, &compass_txt, theme.accent);
    let compass_left_bound = dial_cx - dial_r - 8.0;
    let compass_right_bound = comp_tx + legible_text_width(&compass_txt, comp_fs) + 8.0;

    // Left: Platform name + ammo count + reload/ready micro progress bar.
    let left_x = (hdr.x + (if m.compact { 6.0 } else { 12.0 * s })).round();
    let left_avail = (compass_left_bound - left_x).max(20.0);
    let left_fs = if m.compact { 1.0 } else { (1.20 * s).max(1.0) };
    let left_raw = if w >= 780.0 {
        format!("{} · {} ШТ · {}", caps.display_name, caps.ammo_remaining, caps.shell_name)
    } else {
        format!("{} · {}ШТ", caps.display_name, caps.ammo_remaining)
    };
    let left_txt = truncate_to_width(&left_raw, left_fs, left_avail);
    let left_ty = (hdr.y + (hdr.h - 7.0 * left_fs) * 0.5 - if m.compact { 0.5 } else { 1.5 }).round();
    if !left_txt.is_empty() {
        b.text_shadow(left_x, left_ty, left_fs, &left_txt, theme.text_main);
    }
    let prog_w = left_avail.min(180.0 * s);
    let prog_col = if caps.reload_progress >= 0.99 {
        theme.accent
    } else {
        TAC_AMBER_BORDER
    };
    b.ui_progress_bar(
        left_x,
        hdr.y + hdr.h - 4.5,
        prog_w,
        2.5,
        caps.reload_progress,
        [0.08, 0.10, 0.08, 0.85],
        prog_col,
        [0.0; 4],
    );

    // Right: clickable `[M/ESC]` close button + clickable `КАРТА`/`ТРАЕКТ.` view toggle + altitude.
    let close_hov = t.arty_cursor_px.is_some_and(|p| m.close_btn_rect.contains(p));
    let close_lbl = if m.close_btn_rect.w >= 54.0 { "M/ESC" } else { "M" };
    draw_arty_c2_button(b, m.close_btn_rect, close_lbl, "", UiBtnStyle::Normal, close_hov, &theme, None, s);

    let mut right_bound = m.close_btn_rect.x - 6.0;
    if let Some(vr) = m.view_btn_rect {
        let vhov = t.arty_cursor_px.is_some_and(|p| vr.contains(p));
        let vlbl = if t.arty_trajectory_view { "ТРАЕКТ." } else { "КАРТА" };
        let vstyle = if t.arty_trajectory_view {
            UiBtnStyle::Selected
        } else {
            UiBtnStyle::Normal
        };
        draw_arty_c2_button(b, vr, vlbl, "", vstyle, vhov, &theme, None, s);
        right_bound = vr.x - 8.0;
    }
    let alt_txt = format!("H {:.0}М", t.arty_altitude_m);
    let alt_fs = if m.compact { 1.0 } else { (1.10 * s).max(1.0) };
    let alt_w = legible_text_width(&alt_txt, alt_fs);
    if right_bound - alt_w >= compass_right_bound + 4.0 {
        b.text_shadow(
            (right_bound - alt_w).round(),
            (hdr.y + (hdr.h - 7.0 * alt_fs) * 0.5).round(),
            alt_fs,
            &alt_txt,
            theme.text_muted,
        );
    }

    // ==================== ZONE 2: RIGHT BALLISTIC CARD (ALWAYS VISIBLE!) ====================
    let card = m.right_card_rect;
    b.ui_panel(card.x, card.y, card.w, card.h, -6.0 * s, theme.panel_bg, theme.border, true, w, h);
    b.rect(card.x + 6.0, card.y + 1.0, (card.w - 12.0).max(4.0), 1.0, [1.0, 1.0, 1.0, 0.14]);

    let cpad = if m.compact { 6.0 } else { (10.0 * s).round() };
    let cx0 = card.x + cpad;
    let cw = (card.w - cpad * 2.0).max(40.0);
    let reason = artillery_disabled_reason(
        caps,
        t.arty_fire_mode,
        t.arty_target_a.is_some(),
        t.arty_target_b.is_some(),
        sol_ref,
    );
    let alert_h = if reason.is_some() {
        if m.compact { 22.0 } else { (32.0 * s).round() }
    } else {
        0.0
    };
    let content_max_y = card.y + card.h - cpad - if alert_h > 0.0 { alert_h + 4.0 } else { 0.0 };

    // Card header: Theme badge left + live status right (NEVER says ГОТОВ without a live solution!).
    let mut cy = (card.y + cpad).round();
    let ch_fs = if m.compact { 1.0 } else { (1.12 * s).max(1.0) };
    let (status_txt, status_col) = if sol_ref.is_none() {
        (if m.compact { "—" } else { "ОЖИДАНИЕ" }, theme.text_muted)
    } else if caps.is_salvo_or_mrsi_active() {
        ("ЗАЛП", TAC_AMBER_BORDER)
    } else if reason.is_some() {
        ("БЛОК", TAC_DANGER_BORDER)
    } else {
        ("ГОТОВ", TAC_GREEN_BORDER)
    };
    let st_w = legible_text_width(status_txt, ch_fs);
    let title_disp = truncate_to_width(theme.title, ch_fs, (cw - st_w - 6.0).max(18.0));
    b.text_shadow(cx0, cy, ch_fs, &title_disp, theme.accent);
    b.text_shadow((cx0 + cw - st_w).round(), cy, ch_fs, status_txt, status_col);
    cy += (7.0 * ch_fs + if m.compact { 5.0 } else { 7.0 * s }).round();
    b.rect(cx0, cy - 2.0, cw, 1.0, [theme.border[0], theme.border[1], theme.border[2], 0.45]);
    cy += if m.compact { 3.0 } else { (5.0 * s).round() };

    // Ballistic numbers (always drawn — warnings NEVER overwrite them!).
    let row_fs = if m.compact { 1.0 } else { (1.10 * s).max(1.0) };
    let row_step = if m.compact { 13.0 } else { (19.0 * s).round() };
    let az_val = display_sol.map_or_else(
        || "—".to_owned(),
        |dsol| format!("{:05.1}°", dsol.target_yaw_rad.to_degrees().rem_euclid(360.0)),
    );
    let el_val = sol_ref.map_or_else(
        || "—".to_owned(),
        |sol| format!("{:.1}°", sol.target_pitch_rad.to_degrees()),
    );
    let tof_val = sol_ref.map_or_else(
        || "—".to_owned(),
        |sol| format!("{:.1}С", sol.flight_time_s),
    );
    let apex_val = sol_ref.map_or_else(
        || "—".to_owned(),
        |sol| format!("{:.0}М", sol.apex_y),
    );
    let cep_val = display_sol.map_or_else(
        || "—".to_owned(),
        |dsol| format!("{:.0}×{:.0}М", dsol.disp_long_m, dsol.disp_lat_m),
    );
    for (lbl, val) in [
        ("АЗМ", az_val.as_str()),
        ("УГЛ", el_val.as_str()),
        ("ПОЛЁТ", tof_val.as_str()),
        ("ВЕРШ", apex_val.as_str()),
        ("КВО", cep_val.as_str()),
    ] {
        if cy + 7.0 * row_fs > content_max_y {
            break;
        }
        let val_w = legible_text_width(val, row_fs);
        let lbl_disp = truncate_to_width(lbl, row_fs, (cw - val_w - 6.0).max(12.0));
        b.text_shadow(cx0, cy, row_fs, &lbl_disp, theme.text_muted);
        b.text_shadow((cx0 + cw - val_w).round(), cy, row_fs, val, theme.text_main);
        cy += row_step;
    }

    // Convergence progress bar (`СВЕДЕНИЕ`).
    if cy + 7.0 * row_fs <= content_max_y {
        let conv_lbl = if m.compact { "СВЕД." } else { "СВЕДЕНИЕ" };
        let (conv_frac, conv_txt) = if let Some(dsol) = display_sol {
            let f = arty_convergence_frac(dsol.aim_bloom);
            (f, format!("{:.0}%", f * 100.0))
        } else {
            (0.0, "—".to_owned())
        };
        let lw = legible_text_width(conv_lbl, row_fs);
        let rw = legible_text_width(&conv_txt, row_fs);
        b.text_shadow(cx0, cy, row_fs, conv_lbl, theme.text_muted);
        b.text_shadow((cx0 + cw - rw).round(), cy, row_fs, &conv_txt, theme.text_main);
        let bx = cx0 + lw + 6.0;
        let bw = (cw - lw - rw - 12.0).max(0.0);
        if bw >= 16.0 {
            let bar_col = if conv_frac > 0.85 {
                TAC_GREEN_BORDER
            } else {
                theme.accent
            };
            b.ui_progress_bar(
                bx,
                cy + 1.0,
                bw,
                (5.5 * row_fs).max(5.0),
                conv_frac,
                theme.card_inner_bg,
                bar_col,
                [theme.border[0], theme.border[1], theme.border[2], 0.50],
            );
        }
        cy += row_step + if m.compact { 2.0 } else { (4.0 * s).round() };
    }

    // Mode-specific block: MRSI ×N / Salvo window / HIMARS GMLRS target list `#1..#6` with clickable `[×]`.
    if !m.compact && cy + row_step <= content_max_y {
        b.rect(cx0, cy - 3.0, cw, 1.0, [theme.border[0], theme.border[1], theme.border[2], 0.35]);
        match caps.mlrs_mode {
            MlrsFireMode::None if t.arty_fire_mode == 1 && t.arty_mrsi_rounds >= 2 => {
                let m_lbl = format!("MRSI ×{}", t.arty_mrsi_rounds);
                b.text_shadow(cx0, cy, row_fs, &m_lbl, theme.accent);
                if let Some(sol) = sol_ref
                    && sol.salvo_last_impact_s > 0.1
                {
                    let win = format!("{:.1}-{:.1}С", sol.salvo_first_impact_s, sol.salvo_last_impact_s);
                    let ww = legible_text_width(&win, row_fs);
                    b.text_shadow((cx0 + cw - ww).round(), cy, row_fs, &win, theme.text_main);
                }
            }
            MlrsFireMode::AreaCreepingSalvo => {
                let s_lbl = format!("ЗАЛП {} РАК.", t.arty_salvo_count.max(1));
                b.text_shadow(cx0, cy, row_fs, &s_lbl, theme.accent);
                if let Some(sol) = sol_ref
                    && sol.salvo_last_impact_s > 0.1
                {
                    let win = format!("{:.1}-{:.1}С", sol.salvo_first_impact_s, sol.salvo_last_impact_s);
                    let ww = legible_text_width(&win, row_fs);
                    b.text_shadow((cx0 + cw - ww).round(), cy, row_fs, &win, theme.text_main);
                }
            }
            MlrsFireMode::MultiTargetGmlrs => {
                let hdr_t = format!("ЦЕЛИ GMLRS {}/{}", himars_pins.len(), caps.max_targets);
                b.text_shadow(cx0, cy, row_fs, &hdr_t, theme.accent);
                let del_rects = build_himars_target_delete_rects(&m, himars_pins.len());
                for (idx, del_r) in del_rects {
                    if let Some(pt) = himars_pins.get(idx) {
                        let d_m = (pt[0] - caps.own_pos[0]).hypot(pt[2] - caps.own_pos[2]);
                        let row_txt = format!("#{} · {:.0}М", idx + 1, d_m);
                        let avail = (del_r.x - cx0 - 6.0).max(20.0);
                        let disp = truncate_to_width(&row_txt, row_fs, avail);
                        let ty = (del_r.y + (del_r.h - 7.0 * row_fs) * 0.5).round();
                        b.text_shadow(cx0, ty, row_fs, &disp, theme.text_main);
                        let dhov = t.arty_cursor_px.is_some_and(|p| del_r.contains(p));
                        b.chamfered_panel(
                            del_r.x,
                            del_r.y,
                            del_r.w,
                            del_r.h,
                            2.5,
                            if dhov { TAC_DANGER_BG } else { theme.card_inner_bg },
                            if dhov { TAC_DANGER_BORDER } else { theme.border },
                            1.1,
                        );
                        let xw = legible_text_width("×", 1.0);
                        b.text(
                            (del_r.x + (del_r.w - xw) * 0.5).round(),
                            (del_r.y + (del_r.h - 7.0) * 0.5).round(),
                            1.0,
                            "×",
                            if dhov { TAC_CREAM } else { TAC_DANGER_BORDER },
                        );
                    }
                }
            }
            _ => {}
        }
    }

    // Dedicated Alerts Footer inside the bottom of the right ballistic card.
    if let Some(msg) = reason {
        let ay = (card.y + card.h - cpad - alert_h).round();
        b.chamfered_panel(cx0, ay, cw, alert_h, 4.0, TAC_DANGER_BG, TAC_DANGER_BORDER, 1.25);
        let afs = if m.compact { 1.0 } else { (1.05 * s).max(1.0) };
        let disp = truncate_to_width(msg, afs, (cw - 8.0).max(16.0));
        let aw = legible_text_width(&disp, afs);
        b.text_shadow(
            (cx0 + (cw - aw) * 0.5).round(),
            (ay + (alert_h - 7.0 * afs) * 0.5).round(),
            afs,
            &disp,
            TAC_CREAM,
        );
    }

    // ==================== ZONE 3: BOTTOM 3-CLUSTER DOCK + LEGEND ====================
    let dock = build_artillery_dock_layout(
        w,
        h,
        caps,
        t.arty_fire_mode,
        t.arty_arc,
        t.arty_charge_index,
        t.arty_mrsi_rounds,
        t.arty_salvo_count,
        t.arty_zone_radius_m,
        t.arty_trajectory_view,
        himars_pins.len(),
        t.arty_target_a.is_some(),
        t.arty_target_b.is_some(),
        sol_ref,
    );
    b.ui_panel(
        dock.bar_rect.x,
        dock.bar_rect.y,
        dock.bar_rect.w,
        dock.bar_rect.h,
        -7.0 * s,
        theme.panel_bg,
        theme.border,
        true,
        w,
        h,
    );
    b.rect(
        dock.bar_rect.x + 8.0,
        dock.bar_rect.y + 1.0,
        (dock.bar_rect.w - 16.0).max(4.0),
        1.0,
        [1.0, 1.0, 1.0, 0.14],
    );
    for &dx in &dock.divider_xs {
        b.line(
            dx,
            dock.bar_rect.y + 8.0,
            dx,
            dock.bar_rect.y + dock.bar_rect.h - 8.0,
            1.2,
            [theme.border[0], theme.border[1], theme.border[2], 0.50],
        );
    }
    for btn in &dock.buttons {
        let hovered = t.arty_cursor_px.is_some_and(|p| btn.rect.contains(p));
        let prog = (btn.action == ArtyBtnAction::ToggleDeploy).then_some(caps.deploy_progress);
        draw_arty_c2_button(
            b,
            btn.rect,
            &btn.label,
            &btn.key_hint,
            btn.style,
            hovered,
            &theme,
            prog,
            s,
        );
    }

    // Slim bottom control legend strip when viewport height permits.
    if let Some(lr) = m.legend_rect {
        let legend_raw = "ЛКМ: ЦЕЛЬ · ПКМ: ПОВОРОТ · WASD/СКМ: КАРТА · КОЛЕСО: МАСШТАБ · [G] ВИД · [ПРОБЕЛ] ОГОНЬ";
        let lfs = (1.02 * s).max(1.0);
        let disp = truncate_to_width(legend_raw, lfs, (lr.w - 16.0).max(40.0));
        if !disp.is_empty() {
            let lw = legible_text_width(&disp, lfs);
            let pill_w = (lw + 18.0).min(lr.w);
            let pill_x = ((w - pill_w) * 0.5).round();
            b.chamfered_panel(pill_x, lr.y, pill_w, lr.h, 3.0, theme.card_inner_bg, [theme.border[0], theme.border[1], theme.border[2], 0.45], 1.0);
            b.text_shadow(
                (pill_x + (pill_w - lw) * 0.5).round(),
                (lr.y + (lr.h - 7.0 * lfs) * 0.5).round(),
                lfs,
                &disp,
                theme.text_muted,
            );
        }
    }
}

fn draw_ew_jammer_panel(b: &mut HudBatch, t: &ExtractedTacticalHud, w: f32, h: f32) {
    let layout = ew_panel_layout(w, h);
    let s = layout.scale;
    let p = layout.panel;
    let pad = (14.0 * s).round();
    let accent = if t.ew_active {
        [0.98, 0.36, 0.22, 0.98]
    } else {
        [0.94, 0.76, 0.24, 0.96]
    };
    let border = if t.ew_active {
        [0.96, 0.42, 0.26, 0.92]
    } else {
        TAC_OLIVE_BORDER
    };

    b.ui_panel(p.x, p.y, p.w, p.h, -7.0 * s, [0.085, 0.098, 0.068, 0.84], border, true, w, h);
    b.rect(p.x + 8.0, p.y + 1.0, (p.w - 16.0).max(4.0), 1.0, [1.0, 1.0, 1.0, 0.14]);

    let title_fs = (1.35 * s).max(1.0);
    b.text_shadow(p.x + pad, p.y + (12.0 * s).round(), title_fs, "ПУЛЬТ РЭБ [F7 / ;]", TAC_CREAM);

    // Status pill + clickable close `[×]`.
    let status_txt = if t.ew_active { "ПОДАВЛЕНИЕ ВКЛ" } else { "ОЖИДАНИЕ" };
    let pill_w = (legible_text_width(status_txt, 1.05 * s) + 16.0 * s).min(p.w * 0.42);
    let pill_h = (20.0 * s).round();
    let pill_x = layout.btn_close.x - pill_w - (6.0 * s).round();
    let pill_y = layout.btn_close.y + (layout.btn_close.h - pill_h) * 0.5;
    b.ui_pill(
        pill_x,
        pill_y,
        pill_w,
        pill_h,
        status_txt,
        (1.02 * s).max(1.0),
        if t.ew_active { TAC_DANGER_BG } else { TAC_OLIVE_DARK },
        accent,
        if t.ew_active { [1.0, 0.88, 0.82, 1.0] } else { accent },
    );
    let close_hov = t.ew_cursor_px.is_some_and(|cp| layout.btn_close.contains(cp));
    b.ui_button(
        layout.btn_close.x,
        layout.btn_close.y,
        layout.btn_close.w,
        layout.btn_close.h,
        -3.5 * s,
        "×",
        (1.15 * s).max(1.0),
        close_hov,
        false,
        TAC_DANGER_BORDER,
    );

    let freq_txt = format!("{:.2} МГЦ", t.ew_center_freq_khz as f32 / 1000.0);
    b.text_shadow(p.x + pad, p.y + (38.0 * s).round(), (1.75 * s).max(1.0), &freq_txt, accent);
    let mode_txt = format!(
        "РЕЖИМ: {} · ПОЛОСА {} КГЦ",
        ew_mode_label(t.ew_jam_mode),
        t.ew_bandwidth_khz
    );
    let mode_fs = (1.12 * s).max(1.0);
    let mode_disp = truncate_to_width(&mode_txt, mode_fs, (p.w - pad * 2.0).max(40.0));
    b.text_shadow(p.x + pad, p.y + (62.0 * s).round(), mode_fs, &mode_disp, TAC_CREAM_MUTED);

    draw_spectrum_widget(
        b,
        layout.spectrum.x,
        layout.spectrum.y,
        layout.spectrum.w,
        layout.spectrum.h,
        t.radio_spectrum.as_ref(),
        t.ew_center_freq_khz,
        accent,
    );

    // Clickable interactive control buttons with hover/active feedback.
    let btn_fs = (1.12 * s).max(1.0);
    let hov_minus = t.ew_cursor_px.is_some_and(|cp| layout.btn_freq_minus.contains(cp));
    let hov_plus = t.ew_cursor_px.is_some_and(|cp| layout.btn_freq_plus.contains(cp));
    let hov_mode = t.ew_cursor_px.is_some_and(|cp| layout.btn_mode.contains(cp));
    let hov_power = t.ew_cursor_px.is_some_and(|cp| layout.btn_power.contains(cp));
    b.ui_button(
        layout.btn_freq_minus.x,
        layout.btn_freq_minus.y,
        layout.btn_freq_minus.w,
        layout.btn_freq_minus.h,
        -4.0 * s,
        "-",
        btn_fs,
        hov_minus,
        false,
        TAC_AMBER_BORDER,
    );
    b.ui_button(
        layout.btn_freq_plus.x,
        layout.btn_freq_plus.y,
        layout.btn_freq_plus.w,
        layout.btn_freq_plus.h,
        -4.0 * s,
        "+",
        btn_fs,
        hov_plus,
        false,
        TAC_AMBER_BORDER,
    );
    b.ui_button(
        layout.btn_mode.x,
        layout.btn_mode.y,
        layout.btn_mode.w,
        layout.btn_mode.h,
        -4.0 * s,
        "[TAB] РЕЖИМ",
        btn_fs,
        hov_mode,
        false,
        TAC_AMBER_BORDER,
    );
    b.ui_button(
        layout.btn_power.x,
        layout.btn_power.y,
        layout.btn_power.w,
        layout.btn_power.h,
        -4.0 * s,
        if t.ew_active { "[ПРБ] ВЫКЛ" } else { "[ПРБ] ВКЛ" },
        btn_fs,
        hov_power,
        t.ew_active,
        accent,
    );

    let leg_fs = (0.98 * s).max(1.0);
    let leg = truncate_to_width(
        "[←/→ / КОЛЕСО] ЧАСТОТА · [КЛИК] СПЕКТР · [ESC] ЗАКРЫТЬ",
        leg_fs,
        (p.w - pad * 2.0).max(40.0),
    );
    b.text_shadow_centered(p.x + p.w * 0.5, p.y + p.h - (18.0 * s).round(), leg_fs, &leg, TAC_CREAM_MUTED);
}

#[allow(clippy::too_many_arguments)]
fn draw_spectrum_widget(
    b: &mut HudBatch,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    spec: Option<&RadioSpectrumSnapshotMsg>,
    tuned_khz: u32,
    accent: [f32; 4],
) {
    b.chamfered_panel(x, y, w, h, 3.0, [0.03, 0.04, 0.03, 0.94], [0.32, 0.42, 0.30, 0.80], 1.1);
    let freq_to_x = |khz: u32| -> f32 {
        let u = ((khz.saturating_sub(30_000)) as f32 / 78_000.0).clamp(0.0, 1.0);
        x + u * w
    };
    if let Some(s) = spec {
        for jb in &s.jammed_bands {
            let x0 = freq_to_x(jb.center_khz.saturating_sub(u32::from(jb.half_bw_khz)));
            let x1 = freq_to_x(jb.center_khz.saturating_add(u32::from(jb.half_bw_khz)));
            let alpha = (f32::from(jb.intensity_u8) / 255.0) * 0.42;
            b.rect(
                x0,
                y + 2.0,
                (x1 - x0).max(4.0),
                (h - 4.0).max(2.0),
                [1.0, 0.22, 0.14, alpha],
            );
        }
        for pk in &s.peaks {
            let px = freq_to_x(pk.freq_khz);
            let ph = (f32::from(pk.strength_u8) / 255.0) * (h - 10.0).max(4.0);
            let pcol = if pk.kind == 2 {
                [0.35, 1.0, 0.55, 0.95]
            } else {
                [0.45, 0.80, 1.0, 0.85]
            };
            b.rect(px - 2.0, y + h - ph - 2.0, 4.0, ph, pcol);
        }
    }
    let tx = freq_to_x(tuned_khz);
    b.line(tx, y + 1.0, tx, y + h - 1.0, 1.8, accent);
    b.text(x + 5.0, y + 4.0, 1.0, "30 МГЦ", [0.64, 0.74, 0.62, 0.84]);
    b.text_right(x + w - 5.0, y + 4.0, 1.0, "108 МГЦ", [0.64, 0.74, 0.62, 0.84]);
}

fn draw_plate_carrier_panel(b: &mut HudBatch, t: &ExtractedTacticalHud, w: f32, h: f32) {
    let layout = compute_plate_carrier_layout(w, h);
    let s = layout.scale;
    let ease = ease_out_cubic(t.gear_panel_open_t);
    let dy = ((1.0 - ease) * 10.0 * s).round();
    let p = UiRect::new(layout.panel.x, layout.panel.y + dy, layout.panel.w, layout.panel.h);
    let pad = (12.0 * s).round();
    let accent = [0.94, 0.74, 0.24, 0.96 * ease];
    let border = [0.68, 0.70, 0.46, 0.88 * ease];

    b.ui_panel(
        p.x,
        p.y,
        p.w,
        p.h,
        -7.0 * s,
        [0.085, 0.098, 0.068, 0.82 * ease],
        border,
        true,
        w,
        h,
    );
    b.rect(p.x + 8.0, p.y + 1.0, (p.w - 16.0).max(4.0), 1.0, [1.0, 1.0, 1.0, 0.14 * ease]);

    let title_fs = (1.35 * s).max(1.0);
    b.text_shadow(p.x + pad, p.y + (10.0 * s).round(), title_fs, "СНАРЯЖЕНИЕ [G]", [TAC_CREAM[0], TAC_CREAM[1], TAC_CREAM[2], ease]);

    let close_r = UiRect::new(layout.close_btn.x, layout.close_btn.y + dy, layout.close_btn.w, layout.close_btn.h);
    let close_hov = t.gear_cursor_px.is_some_and(|cp| layout.close_btn.contains(cp));
    b.ui_button(close_r.x, close_r.y, close_r.w, close_r.h, -3.5 * s, "×", (1.15 * s).max(1.0), close_hov, false, TAC_DANGER_BORDER);

    let (rows, kg, nvg_on, action_kind, action_prog_q) = if let Some(ref g) = t.gear {
        (
            [
                ("ШЛЕМ", g.helmet_id.as_str(), g.helmet_dur_q),
                ("ЖИЛЕТ", g.vest_id.as_str(), g.vest_dur_q),
                ("ПЛИТА ПЕРЕД", g.front_plate_id.as_str(), g.front_plate_dur_q),
                ("ПЛИТА ЗАД", g.back_plate_id.as_str(), g.back_plate_dur_q),
                ("РЮКЗАК", g.backpack_id.as_str(), 255),
                ("ПНВ", "", 255),
            ],
            f32::from(g.total_gear_kg_q) * 0.01,
            (g.gear_flags & GEAR_FLAG_NVG_ACTIVE) != 0,
            g.active_action_kind,
            g.active_action_progress_q,
        )
    } else {
        (
            [
                ("ШЛЕМ", "", 0),
                ("ЖИЛЕТ", "", 0),
                ("ПЛИТА ПЕРЕД", "", 0),
                ("ПЛИТА ЗАД", "", 0),
                ("РЮКЗАК", "", 0),
                ("ПНВ", "", 0),
            ],
            0.0,
            false,
            255,
            0,
        )
    };

    for (idx, (slot_lbl, item_id, dur)) in rows.iter().enumerate() {
        let rr = UiRect::new(
            layout.row_rects[idx].x,
            layout.row_rects[idx].y + dy,
            layout.row_rects[idx].w,
            layout.row_rects[idx].h,
        );
        let eq_r = UiRect::new(
            layout.equip_btns[idx].x,
            layout.equip_btns[idx].y + dy,
            layout.equip_btns[idx].w,
            layout.equip_btns[idx].h,
        );
        let un_r = UiRect::new(
            layout.unequip_btns[idx].x,
            layout.unequip_btns[idx].y + dy,
            layout.unequip_btns[idx].w,
            layout.unequip_btns[idx].h,
        );
        let sel = idx == t.gear_selected_row;
        let row_hov = t.gear_cursor_px.is_some_and(|cp| layout.row_rects[idx].contains(cp));
        let broken = idx < 4 && !item_id.is_empty() && *dur == 0;
        let bg = if sel {
            if broken {
                [0.24, 0.08, 0.07, 0.94 * ease]
            } else {
                [0.16, 0.20, 0.12, 0.92 * ease]
            }
        } else if broken {
            [0.16, 0.055, 0.050, 0.88 * ease]
        } else if row_hov {
            [0.12, 0.15, 0.09, 0.88 * ease]
        } else {
            [0.06, 0.08, 0.05, 0.82 * ease]
        };
        let brd = if broken {
            [TAC_DANGER_BORDER[0], TAC_DANGER_BORDER[1], TAC_DANGER_BORDER[2], 0.95 * ease]
        } else if sel {
            accent
        } else if row_hov {
            [0.72, 0.76, 0.54, 0.90 * ease]
        } else {
            [0.34, 0.38, 0.26, 0.72 * ease]
        };
        b.chamfered_panel(rr.x, rr.y, rr.w, rr.h, 4.0 * s, bg, brd, if sel || broken { 1.35 } else { 1.0 });
        if sel {
            b.rect(rr.x + 2.0, rr.y + 4.0, 2.5, (rr.h - 8.0).max(4.0), if broken { TAC_DANGER_BORDER } else { accent });
        }

        // Left item sprite square (`item_pack::ICONS`).
        let icon_box = (rr.h - 10.0 * s).clamp(18.0, 36.0 * s);
        let ix = rr.x + (7.0 * s).round();
        let iy = rr.y + ((rr.h - icon_box) * 0.5).round();
        b.chamfered_panel(ix, iy, icon_box, icon_box, 3.0, [0.04, 0.05, 0.04, 0.90 * ease], [0.36, 0.40, 0.28, 0.75 * ease], 1.0);
        if idx == 5 {
            b.item_icon("fpv_goggles", ix + 2.0, iy + 2.0, (icon_box - 4.0).max(10.0), if nvg_on { ease } else { 0.45 * ease });
        } else if !item_id.is_empty() {
            b.item_icon(icon_id_for_item(item_id), ix + 2.0, iy + 2.0, (icon_box - 4.0).max(10.0), ease);
        }

        let text_x = ix + icon_box + (8.0 * s).round();
        let text_right_limit = eq_r.x - (6.0 * s).round();
        let text_avail = (text_right_limit - text_x).max(24.0);

        // Top line: slot title + optional `БР2..БР5` armor class pill.
        let slot_fs = (0.95 * s).max(1.0);
        let badge = if idx < 4 { gear_armor_class_badge(item_id) } else { None };
        let badge_w = if badge.is_some() { (30.0 * s).round() } else { 0.0 };
        let slot_disp = truncate_to_width(slot_lbl, slot_fs, (text_avail - badge_w - 4.0).max(16.0));
        b.text_shadow(text_x, rr.y + (5.0 * s).round(), slot_fs, &slot_disp, TAC_CREAM_MUTED);
        if let Some(cls) = badge {
            let (bbg, bbd, bfg) = armor_badge_colors(cls);
            let px = (text_x + legible_text_width(&slot_disp, slot_fs) + 5.0 * s).min(text_right_limit - badge_w);
            b.ui_pill(px, rr.y + (3.5 * s).round(), badge_w, (13.0 * s).round(), cls, (0.92 * s).max(1.0), bbg, bbd, bfg);
        }

        // Middle line: localized Russian item name.
        let name_str = if idx == 5 {
            if nvg_on { "ПНВ АКТИВЕН".to_owned() } else { "ПНВ УБРАН".to_owned() }
        } else {
            gear_display_name_ru(item_id)
        };
        let name_fs = (1.06 * s).max(1.0);
        let name_disp = truncate_to_width(&name_str, name_fs, text_avail);
        let name_col = if (idx < 5 && item_id.is_empty()) || (idx == 5 && !nvg_on) {
            TAC_CREAM_MUTED
        } else if broken {
            [1.0, 0.80, 0.76, 1.0]
        } else {
            TAC_CREAM
        };
        b.text_shadow(text_x, rr.y + (18.0 * s).round(), name_fs, &name_disp, name_col);

        // Durability bar (or clear RED `0% РАЗБИТО` badge when `dur == 0`) for worn armor rows (`0..4`).
        if idx < 4 && !item_id.is_empty() {
            if *dur == 0 {
                let broken_lbl = "0% РАЗБИТО";
                if rr.h >= 38.0 {
                    let pill_h = (13.0 * s).round().min((rr.h - 26.0 * s).max(11.0));
                    let pill_y = (rr.y + rr.h - pill_h - 3.0 * s).round();
                    let pill_w = (74.0 * s).round().min(text_avail);
                    b.ui_pill(
                        text_x,
                        pill_y,
                        pill_w,
                        pill_h,
                        broken_lbl,
                        (0.92 * s).max(0.85),
                        [0.44, 0.07, 0.06, 0.96 * ease],
                        [TAC_DANGER_BORDER[0], TAC_DANGER_BORDER[1], TAC_DANGER_BORDER[2], ease],
                        [1.0, 0.88, 0.84, ease],
                    );
                    let bar_x = text_x + pill_w + (6.0 * s).round();
                    let bar_w = text_x + text_avail - bar_x;
                    let bar_h = (4.0 * s).round().max(3.0);
                    if bar_w >= 16.0 {
                        b.ui_progress_bar(
                            bar_x,
                            pill_y + (pill_h - bar_h) * 0.5,
                            bar_w,
                            bar_h,
                            0.0,
                            [0.24, 0.05, 0.05, 0.92 * ease],
                            TAC_DANGER_BORDER,
                            [TAC_DANGER_BORDER[0], TAC_DANGER_BORDER[1], TAC_DANGER_BORDER[2], 0.88 * ease],
                        );
                    }
                } else {
                    let bfs = fitted_font(broken_lbl, (0.90 * s).max(0.75), text_avail);
                    b.text_shadow_right(
                        text_right_limit,
                        rr.y + (4.0 * s).round(),
                        bfs,
                        broken_lbl,
                        [1.0, 0.36, 0.28, ease],
                    );
                }
            } else if rr.h >= 38.0 {
                let frac = f32::from(*dur) / 255.0;
                let bcol = if frac > 0.6 {
                    TAC_GREEN_BORDER
                } else if frac > 0.3 {
                    TAC_AMBER_BORDER
                } else {
                    TAC_DANGER_BORDER
                };
                b.ui_progress_bar(
                    text_x,
                    rr.y + rr.h - (8.0 * s).round(),
                    text_avail,
                    (4.0 * s).round().max(3.0),
                    frac,
                    [0.08, 0.10, 0.08, 0.90],
                    bcol,
                    [0.28, 0.32, 0.24, 0.55],
                );
            }
        }

        // Right clickable action buttons: `[НАДЕТЬ]` / `[СНЯТЬ]` (or `[ВКЛ]` / `[ВЫКЛ]` for NVG).
        let eq_hov = t.gear_cursor_px.is_some_and(|cp| layout.equip_btns[idx].contains(cp));
        let un_hov = t.gear_cursor_px.is_some_and(|cp| layout.unequip_btns[idx].contains(cp));
        let b_fs = (0.95 * s).max(1.0);
        if idx == 5 {
            let comb = UiRect::new(eq_r.x, eq_r.y, un_r.x + un_r.w - eq_r.x, eq_r.h);
            b.ui_button(
                comb.x,
                comb.y,
                comb.w,
                comb.h,
                -3.0 * s,
                if nvg_on { "ВЫКЛ ПНВ" } else { "ВКЛ ПНВ" },
                b_fs,
                eq_hov || un_hov,
                nvg_on,
                TAC_GREEN_BORDER,
            );
        } else {
            b.ui_button(eq_r.x, eq_r.y, eq_r.w, eq_r.h, -3.0 * s, "НАДЕТЬ", b_fs, eq_hov, false, accent);
            b.ui_button(un_r.x, un_r.y, un_r.w, un_r.h, -3.0 * s, "СНЯТЬ", b_fs, un_hov, false, TAC_DANGER_BORDER);
        }
    }

    // Active gear action progress bar (when equipping/swapping plate/vest/helmet) OR weight summary.
    let bp_btn = UiRect::new(
        layout.open_bp_btn.x,
        layout.open_bp_btn.y + dy,
        layout.open_bp_btn.w,
        layout.open_bp_btn.h,
    );
    let info_y = bp_btn.y - (22.0 * s).round();
    if action_kind != 255 && action_prog_q > 0 {
        let frac = f32::from(action_prog_q) / 255.0;
        let lbl = format!("ДЕЙСТВИЕ {:.0}%", frac * 100.0);
        b.text_shadow(p.x + pad, info_y, (1.05 * s).max(1.0), &lbl, accent);
        let bw = (p.w - pad * 2.0 - 110.0 * s).max(40.0);
        b.ui_progress_bar(
            p.x + p.w - pad - bw,
            info_y + 1.0,
            bw,
            (8.0 * s).round(),
            frac,
            TAC_OLIVE_DARK,
            accent,
            border,
        );
    } else {
        let w_txt = format!("ОБЩИЙ ВЕС: {:.1} КГ", kg);
        b.text_shadow(p.x + pad, info_y, (1.10 * s).max(1.0), &w_txt, accent);
        let hint = "[1-9/КЛИК] СЛОТ";
        b.text_shadow_right(p.x + p.w - pad, info_y + 1.0, (0.98 * s).max(1.0), hint, TAC_CREAM_MUTED);
    }

    let bp_hov = t.gear_cursor_px.is_some_and(|cp| layout.open_bp_btn.contains(cp));
    b.ui_button(
        bp_btn.x,
        bp_btn.y,
        bp_btn.w,
        bp_btn.h,
        -4.5 * s,
        "[B] ОТКРЫТЬ РЮКЗАК",
        (1.12 * s).max(1.0),
        bp_hov,
        false,
        accent,
    );
}

fn draw_backpack_panel(b: &mut HudBatch, t: &ExtractedTacticalHud, w: f32, h: f32) {
    let has_bp = t
        .backpack
        .as_ref()
        .is_some_and(|bp| !bp.backpack_id.is_empty() && bp.capacity > 0)
        || t.gear.as_ref().is_some_and(|g| !g.backpack_id.is_empty());
    let cap = t
        .backpack
        .as_ref()
        .map(|bp| usize::from(bp.capacity.clamp(6, 30)))
        .unwrap_or(18);
    let layout = compute_backpack_layout(w, h, cap, has_bp);
    let s = layout.scale;
    let ease = ease_out_cubic(t.gear_panel_open_t);
    let dy = ((1.0 - ease) * 10.0 * s).round();
    let p = UiRect::new(layout.panel.x, layout.panel.y + dy, layout.panel.w, layout.panel.h);
    let pad = (14.0 * s).round();
    let accent = [0.94, 0.74, 0.24, 0.96 * ease];
    let border = [0.64, 0.70, 0.46, 0.88 * ease];

    b.ui_panel(
        p.x,
        p.y,
        p.w,
        p.h,
        -7.0 * s,
        [0.085, 0.098, 0.068, 0.82 * ease],
        border,
        true,
        w,
        h,
    );
    b.rect(p.x + 8.0, p.y + 1.0, (p.w - 16.0).max(4.0), 1.0, [1.0, 1.0, 1.0, 0.14 * ease]);

    let close_r = UiRect::new(layout.close_btn.x, layout.close_btn.y + dy, layout.close_btn.w, layout.close_btn.h);
    let close_hov = t.gear_cursor_px.is_some_and(|cp| layout.close_btn.contains(cp));
    b.ui_button(close_r.x, close_r.y, close_r.w, close_r.h, -3.5 * s, "×", (1.15 * s).max(1.0), close_hov, false, TAC_DANGER_BORDER);

    let gear_btn = UiRect::new(
        layout.open_gear_btn.x,
        layout.open_gear_btn.y + dy,
        layout.open_gear_btn.w,
        layout.open_gear_btn.h,
    );
    let gear_hov = t.gear_cursor_px.is_some_and(|cp| layout.open_gear_btn.contains(cp));

    if !layout.has_backpack {
        b.text_shadow(p.x + pad, p.y + (12.0 * s).round(), (1.30 * s).max(1.0), "РЮКЗАК [B]", accent);
        let msg = "РЮКЗАК НЕ НАДЕТ · [G] СНАРЯЖЕНИЕ";
        let mfs = (1.12 * s).max(1.0);
        let disp = truncate_to_width(msg, mfs, (p.w - pad * 2.0).max(40.0));
        b.text_shadow_centered(p.x + p.w * 0.5, p.y + (48.0 * s).round(), mfs, &disp, TAC_CREAM);
        b.ui_button(
            gear_btn.x,
            gear_btn.y,
            gear_btn.w,
            gear_btn.h,
            -4.5 * s,
            "[G] ОТКРЫТЬ СНАРЯЖЕНИЕ",
            (1.12 * s).max(1.0),
            gear_hov,
            false,
            accent,
        );
        return;
    }

    let pad = layout
        .cell_rects
        .first()
        .map_or((14.0 * s).round(), |r| (r.x - layout.panel.x).max(4.0));
    let bp_x0 = layout.cell_rects.first().map_or(p.x + pad, |r| r.x);
    let bp_y0 = layout
        .cell_rects
        .first()
        .map_or(p.y + pad + 54.0 * s, |r| r.y + dy);
    let bp_cols = layout.cols.max(1);
    let bp_last_col = (bp_cols - 1).min(layout.cell_rects.len().saturating_sub(1));
    let bp_right = layout
        .cell_rects
        .get(bp_last_col)
        .map_or(bp_x0 + 100.0, |r| r.x + r.w);
    let bp_grid_w = (bp_right - bp_x0).max(40.0);
    let inv_x0 = layout.inv_cell_rects[9].x;
    let inv_y0 = layout.inv_cell_rects[9].y + dy;
    let inv_right = layout.inv_cell_rects[17].x + layout.inv_cell_rects[17].w;
    let inv_grid_w = (inv_right - inv_x0).max(40.0);
    let main_inv_bot = layout.inv_cell_rects[27].y + layout.inv_cell_rects[27].h + dy;
    let hotbar_top = layout.inv_cell_rects[0].y + dy;

    let bp_id = t
        .backpack
        .as_ref()
        .map(|bp| bp.backpack_id.as_str())
        .or_else(|| t.gear.as_ref().map(|g| g.backpack_id.as_str()))
        .unwrap_or("");
    let title = gear_display_name_ru(bp_id);
    let title_avail = (gear_btn.x - (p.x + pad) - 6.0).max(24.0);
    let tfs = (1.24 * s).min((close_r.h - 2.0) / 7.0).max(0.85);
    let title_disp = truncate_to_width(&title, tfs, title_avail);
    b.text_shadow(
        p.x + pad,
        close_r.y + ((close_r.h - 7.0 * tfs) * 0.5).max(0.0),
        tfs,
        &title_disp,
        TAC_CREAM,
    );

    b.ui_button(
        gear_btn.x,
        gear_btn.y,
        gear_btn.w,
        gear_btn.h,
        -3.5 * s,
        "[G] СНАРЯЖЕНИЕ",
        (0.98 * s).min((gear_btn.h - 2.0) / 7.0).max(0.75),
        gear_hov,
        false,
        accent,
    );

    // Capacity & weight progress bars + backpack column header strictly above `cell_rects`.
    let used = t.backpack.as_ref().map_or(0, |bp| bp.slots.len());
    let weight_kg = t
        .backpack
        .as_ref()
        .map_or(0.0, |bp| f32::from(bp.total_weight_kg_q) * 0.01);
    let max_weight_kg = (cap as f32 * 0.85).max(12.0);
    let hdr_free_top = close_r.y + close_r.h + (2.0 * s).round();
    let hdr_free_h = (bp_y0 - hdr_free_top).max(0.0);
    let bp_hdr_lbl = "РЮКЗАК (ЛКМ — ЗАБРАТЬ)";
    if hdr_free_h >= 22.0 {
        let stat_y = (hdr_free_top + 1.0).round();
        let half_w = ((p.w - pad * 2.0 - 12.0 * s) * 0.5).max(50.0);
        let cap_txt = format!("{used}/{cap} ЯЧ.");
        let wt_txt = format!("{weight_kg:.1} КГ");
        let s_fs = (0.95 * s).clamp(0.82, 1.2);
        let bar_h = (6.0 * s).clamp(4.0, 7.0).round();
        b.text_shadow(p.x + pad, stat_y, s_fs, &cap_txt, TAC_CREAM_MUTED);
        b.ui_progress_bar(
            p.x + pad + (62.0 * s).round(),
            stat_y + 1.0,
            (half_w - 64.0 * s).max(20.0),
            bar_h,
            used as f32 / cap.max(1) as f32,
            TAC_OLIVE_DARK,
            TAC_GREEN_BORDER,
            [0.36, 0.42, 0.30, 0.65],
        );
        let wt_x = p.x + pad + half_w + (12.0 * s).round();
        b.text_shadow(wt_x, stat_y, s_fs, &wt_txt, accent);
        let wt_frac = (weight_kg / max_weight_kg).clamp(0.0, 1.0);
        let wt_col = if wt_frac > 0.85 {
            TAC_DANGER_BORDER
        } else {
            accent
        };
        b.ui_progress_bar(
            wt_x + (54.0 * s).round(),
            stat_y + 1.0,
            (half_w - 56.0 * s).max(20.0),
            bar_h,
            wt_frac,
            TAC_OLIVE_DARK,
            wt_col,
            [0.36, 0.42, 0.30, 0.65],
        );
        let bp_hdr_fs = (0.98 * s).clamp(0.82, 1.18);
        let bp_hdr_y = (bp_y0 - (7.0 * bp_hdr_fs + 3.0))
            .max(stat_y + 7.0 * s_fs + 2.0)
            .round();
        let bp_hdr_disp = truncate_to_width(bp_hdr_lbl, bp_hdr_fs, bp_grid_w);
        b.text_shadow(bp_x0, bp_hdr_y, bp_hdr_fs, &bp_hdr_disp, accent);
    } else if hdr_free_h >= 6.0 {
        let bp_hdr_fs = ((hdr_free_h - 1.0) / 7.0).clamp(0.68, 0.95);
        let bp_hdr_disp = truncate_to_width(bp_hdr_lbl, bp_hdr_fs, bp_grid_w);
        b.text_shadow(
            bp_x0,
            (hdr_free_top + (hdr_free_h - 7.0 * bp_hdr_fs) * 0.5).round(),
            bp_hdr_fs,
            &bp_hdr_disp,
            accent,
        );
    }

    // Dedicated right-side header directly over the 36-slot player inventory grid.
    let inv_band_h = (inv_y0 - bp_y0).max(7.0);
    let inv_hdr_fs = ((inv_band_h - 2.0) / 7.0).clamp(0.70, (1.02 * s).max(0.70));
    let inv_hdr_disp = truncate_to_width("ИНВЕНТАРЬ (ЛКМ — ПОЛОЖИТЬ)", inv_hdr_fs, inv_grid_w);
    b.text_shadow(
        inv_x0,
        (bp_y0 + (inv_band_h - 7.0 * inv_hdr_fs) * 0.5).round(),
        inv_hdr_fs,
        &inv_hdr_disp,
        TAC_CREAM_MUTED,
    );

    // Subtle vertical divider between backpack and inventory grids + horizontal separator between main 27 & hotbar 9.
    let div_x = ((bp_right + inv_x0) * 0.5).round();
    let insp_top = layout.inspector_rect.y + dy;
    b.rect(
        div_x,
        bp_y0,
        1.0,
        (insp_top - bp_y0 - 4.0).max(4.0),
        [0.46, 0.52, 0.36, 0.52 * ease],
    );
    let sep_y = ((main_inv_bot + hotbar_top) * 0.5).round();
    b.rect(inv_x0, sep_y, inv_grid_w, 1.0, [0.56, 0.62, 0.44, 0.56 * ease]);

    // Left: Backpack item cells (`0..cap`) with GPU `item_icon` sprites, counts, durability & transfer flash.
    let mut hovered_bp_slot: Option<usize> = None;
    for (slot, raw_r) in layout.cell_rects.iter().enumerate() {
        let cr = UiRect::new(raw_r.x, raw_r.y + dy, raw_r.w, raw_r.h);
        let is_hov = t.gear_cursor_px.is_some_and(|cp| raw_r.contains(cp));
        if is_hov {
            hovered_bp_slot = Some(slot);
        }
        let sel = slot == t.gear_selected_bp_slot;
        let flash = if t.gear_transfer_flash_slot == Some(slot) {
            t.gear_transfer_flash_01.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let fill = if flash > 0.02 {
            [
                0.10 + 0.34 * flash,
                0.18 + 0.30 * flash,
                0.10 + 0.12 * flash,
                0.94 * ease,
            ]
        } else if sel {
            [0.16, 0.22, 0.13, 0.92 * ease]
        } else if is_hov {
            [0.12, 0.16, 0.10, 0.88 * ease]
        } else {
            [0.055, 0.070, 0.050, 0.84 * ease]
        };
        let brd = if flash > 0.02 {
            TAC_AMBER_BORDER
        } else if sel {
            accent
        } else if is_hov {
            [0.74, 0.78, 0.56, 0.92 * ease]
        } else {
            [0.30, 0.36, 0.26, 0.74 * ease]
        };
        b.chamfered_panel(
            cr.x,
            cr.y,
            cr.w,
            cr.h,
            (3.5 * s).min(cr.w * 0.22),
            fill,
            brd,
            if sel || flash > 0.02 { 1.45 } else { 1.0 },
        );

        if let Some(entry) = t
            .backpack
            .as_ref()
            .and_then(|bp| bp.slots.iter().find(|sl| usize::from(sl.slot_index) == slot))
        {
            let icon_sz = (cr.w * 0.68).min((cr.w - 2.0).max(6.0)).max(6.0);
            b.item_icon(
                icon_id_for_item(&entry.item_id),
                cr.x + (cr.w - icon_sz) * 0.5,
                cr.y + (cr.h - icon_sz) * 0.42,
                icon_sz,
                ease,
            );
            if entry.count > 1 && cr.w >= 18.0 {
                let cnt = format!("×{}", entry.count);
                let cfs = (1.0_f32).min((cr.w - 4.0) / (cnt.chars().count() as f32 * 6.0));
                b.text_shadow_right(
                    cr.x + cr.w - 2.5,
                    cr.y + cr.h - (7.0 * cfs + 3.5),
                    cfs,
                    &cnt,
                    TAC_AMBER_BORDER,
                );
            }
            if entry.durability_q < 255 {
                let df = f32::from(entry.durability_q) / 255.0;
                let dcol = if df > 0.6 {
                    TAC_GREEN_BORDER
                } else if df > 0.3 {
                    TAC_AMBER_BORDER
                } else {
                    TAC_DANGER_BORDER
                };
                b.ui_progress_bar(
                    cr.x + 2.5,
                    cr.y + cr.h - 4.0,
                    (cr.w - 5.0).max(4.0),
                    2.2,
                    df,
                    [0.06, 0.08, 0.06, 0.90],
                    dcol,
                    [0.0; 4],
                );
            }
        }
    }

    // Right: Full 36-slot player inventory (`9..35` 9×3 main grid + `0..8` 9×1 hotbar row).
    let bp_has_free = t
        .backpack
        .as_ref()
        .is_none_or(|bp| find_first_empty_backpack_slot(bp).is_some());
    let mut hovered_inv_slot: Option<usize> = None;
    let mut hovered_inv_blocked: Option<(UiRect, BackpackDepositCheck)> = None;
    for inv_slot in 0..36usize {
        let raw_r = layout.inv_cell_rects[inv_slot];
        let cr = UiRect::new(raw_r.x, raw_r.y + dy, raw_r.w, raw_r.h);
        let is_hov = t.gear_cursor_px.is_some_and(|cp| raw_r.contains(cp));
        if is_hov {
            hovered_inv_slot = Some(inv_slot);
        }
        let slot_vis = t.backpack_inv_slots[inv_slot].as_ref();
        let check = validate_backpack_deposit(
            slot_vis.is_some(),
            slot_vis.map(|v| v.item_id.as_str()),
            bp_has_free,
        );
        let is_blocked = matches!(
            check,
            BackpackDepositCheck::NestedBackpack | BackpackDepositCheck::NonSector0Item
        );
        if is_hov && is_blocked {
            hovered_inv_blocked = Some((cr, check));
        }
        let is_hotbar = inv_slot < 9;
        let is_active_hb = is_hotbar && usize::from(t.gear_selected_hotbar_slot) == inv_slot;
        let (fill, brd, bw) = if is_blocked && is_hov {
            (
                [0.40, 0.08, 0.07, 0.94 * ease],
                [TAC_DANGER_BORDER[0], TAC_DANGER_BORDER[1], TAC_DANGER_BORDER[2], ease],
                1.65,
            )
        } else if is_blocked {
            (
                [0.14, 0.06, 0.055, 0.86 * ease],
                [0.58, 0.24, 0.20, 0.78 * ease],
                1.05,
            )
        } else if is_hov {
            if check == BackpackDepositCheck::BackpackFull {
                ([0.24, 0.16, 0.06, 0.92 * ease], TAC_AMBER_BORDER, 1.35)
            } else {
                (
                    [0.14, 0.20, 0.12, 0.90 * ease],
                    [0.78, 0.84, 0.56, 0.94 * ease],
                    1.3,
                )
            }
        } else if is_active_hb {
            (
                [0.12, 0.15, 0.09, 0.88 * ease],
                [0.80, 0.66, 0.26, 0.86 * ease],
                1.25,
            )
        } else {
            (
                [0.055, 0.070, 0.050, 0.84 * ease],
                [0.30, 0.36, 0.26, 0.74 * ease],
                1.0,
            )
        };
        b.chamfered_panel(cr.x, cr.y, cr.w, cr.h, (3.5 * s).min(cr.w * 0.22), fill, brd, bw);

        if let Some(vis) = slot_vis {
            let icon_sz = (cr.w * 0.66).min((cr.w - 2.0).max(6.0)).max(6.0);
            if !vis.item_id.is_empty() {
                b.item_icon(
                    icon_id_for_item(&vis.item_id),
                    cr.x + (cr.w - icon_sz) * 0.5,
                    cr.y + (cr.h - icon_sz) * 0.44,
                    icon_sz,
                    if is_blocked && !is_hov { 0.72 * ease } else { ease },
                );
            } else {
                // Non-Sector0 vanilla Minecraft item placeholder so occupancy & rejection are obvious.
                let box_sz = (cr.w * 0.54).max(6.0);
                let bx = cr.x + (cr.w - box_sz) * 0.5;
                let by = cr.y + (cr.h - box_sz) * 0.5;
                b.rect(
                    bx,
                    by,
                    box_sz,
                    box_sz,
                    if is_hov {
                        [0.32, 0.08, 0.07, 0.90 * ease]
                    } else {
                        [0.12, 0.13, 0.11, 0.85 * ease]
                    },
                );
                if cr.w >= 18.0 {
                    let mfs = fitted_font("MC", 0.90, (box_sz - 2.0).max(4.0)).max(0.65);
                    b.text_centered(
                        cr.x + cr.w * 0.5,
                        cr.y + (cr.h - 7.0 * mfs) * 0.5,
                        mfs,
                        "MC",
                        if is_hov { TAC_DANGER_BORDER } else { TAC_CREAM_MUTED },
                    );
                }
            }
            if let Some(qty) = vis.quantity()
                && cr.w >= 18.0
            {
                let qtxt = qty.to_string();
                let qfs = (1.0_f32).min((cr.w - 4.0) / (qtxt.chars().count() as f32 * 6.0));
                b.text_shadow_right(
                    cr.x + cr.w - 2.5,
                    cr.y + cr.h - (7.0 * qfs + 2.5),
                    qfs,
                    &qtxt,
                    if is_blocked && is_hov {
                        [1.0, 0.80, 0.76, ease]
                    } else {
                        TAC_CREAM
                    },
                );
            }
        }
        if is_hotbar && cr.w >= 20.0 {
            let kfs = (0.85 * s).clamp(0.70, 1.0);
            b.text_shadow(
                cr.x + 2.5,
                cr.y + 2.0,
                kfs,
                &(inv_slot + 1).to_string(),
                if is_active_hb { accent } else { TAC_CREAM_MUTED },
            );
        }
    }

    // Hover / selection inspector footer inside the backpack panel.
    let insp = UiRect::new(
        layout.inspector_rect.x,
        layout.inspector_rect.y + dy,
        layout.inspector_rect.w,
        layout.inspector_rect.h,
    );
    let insp_inv_vis = hovered_inv_slot.and_then(|idx| t.backpack_inv_slots[idx].as_ref());
    let insp_inv_check = hovered_inv_slot.map(|_| {
        validate_backpack_deposit(
            insp_inv_vis.is_some(),
            insp_inv_vis.map(|v| v.item_id.as_str()),
            bp_has_free,
        )
    });
    let insp_is_err = matches!(
        insp_inv_check,
        Some(BackpackDepositCheck::NestedBackpack | BackpackDepositCheck::NonSector0Item)
    );
    b.chamfered_panel(
        insp.x,
        insp.y,
        insp.w,
        insp.h,
        4.0 * s,
        if insp_is_err {
            [0.20, 0.055, 0.050, 0.92 * ease]
        } else {
            [0.05, 0.06, 0.045, 0.88 * ease]
        },
        if insp_is_err {
            [TAC_DANGER_BORDER[0], TAC_DANGER_BORDER[1], TAC_DANGER_BORDER[2], 0.90 * ease]
        } else {
            [0.36, 0.42, 0.28, 0.72 * ease]
        },
        if insp_is_err { 1.25 } else { 1.0 },
    );

    if let (Some(vis), Some(check)) = (insp_inv_vis, insp_inv_check) {
        let ic_sz = (insp.h - 8.0 * s)
            .clamp(12.0, 34.0 * s)
            .min((insp.h - 4.0).max(8.0));
        if !vis.item_id.is_empty() {
            b.item_icon(
                icon_id_for_item(&vis.item_id),
                insp.x + 8.0 * s,
                insp.y + (insp.h - ic_sz) * 0.5,
                ic_sz,
                ease,
            );
        } else {
            b.text_shadow_centered(
                insp.x + 8.0 * s + ic_sz * 0.5,
                insp.y + (insp.h - 7.0) * 0.5,
                1.0,
                "∅",
                TAC_DANGER_BORDER,
            );
        }
        let tx = insp.x + ic_sz + 14.0 * s;
        let tw = (insp.x + insp.w - tx - 8.0 * s).max(32.0);
        let title_str = if vis.item_id.is_empty() {
            "ПРЕДМЕТ MINECRAFT (НЕ SECTOR-0)".to_owned()
        } else {
            gear_display_name_ru(&vis.item_id)
        };
        let (sub_str, sub_col) = match check {
            BackpackDepositCheck::NestedBackpack => (
                "ЗАПРЕЩЕНО: НЕЛЬЗЯ ПОЛОЖИТЬ РЮКЗАК В РЮКЗАК",
                TAC_DANGER_BORDER,
            ),
            BackpackDepositCheck::NonSector0Item => (
                "ЗАПРЕЩЕНО: В РЮКЗАК ТОЛЬКО ПРЕДМЕТЫ SECTOR-0",
                TAC_DANGER_BORDER,
            ),
            BackpackDepositCheck::BackpackFull => {
                ("РЮКЗАК ПОЛОН · ОСВОБОДИТЕ ЯЧЕЙКУ", TAC_AMBER_BORDER)
            }
            _ => ("[ЛКМ] ПОЛОЖИТЬ В РЮКЗАК", TAC_GREEN_BORDER),
        };
        if insp.h >= 34.0 {
            let nfs = (1.10 * s).clamp(0.85, 1.35);
            let name_disp = truncate_to_width(&title_str, nfs, (tw - 42.0 * s).max(20.0));
            b.text_shadow(
                tx,
                insp.y + 5.0 * s,
                nfs,
                &name_disp,
                if insp_is_err { [1.0, 0.84, 0.80, 1.0] } else { TAC_CREAM },
            );
            if !vis.item_id.is_empty()
                && let Some(cls) = gear_armor_class_badge(&vis.item_id)
            {
                let (bbg, bbd, bfg) = armor_badge_colors(cls);
                b.ui_pill(
                    insp.x + insp.w - 38.0 * s,
                    insp.y + 4.0 * s,
                    32.0 * s,
                    14.0 * s,
                    cls,
                    1.0,
                    bbg,
                    bbd,
                    bfg,
                );
            }
            let sfs = (0.94 * s).clamp(0.80, 1.18);
            let sub_disp = truncate_to_width(sub_str, sfs, tw);
            b.text_shadow(tx, insp.y + insp.h - (7.0 * sfs + 6.0 * s), sfs, &sub_disp, sub_col);
        } else {
            let line = if insp_is_err { sub_str } else { title_str.as_str() };
            let nfs = ((insp.h - 4.0) / 7.0).clamp(0.70, 1.0);
            let disp = truncate_to_width(line, nfs, tw);
            b.text_shadow(
                tx,
                insp.y + (insp.h - 7.0 * nfs) * 0.5,
                nfs,
                &disp,
                if insp_is_err { TAC_DANGER_BORDER } else { TAC_CREAM },
            );
        }
    } else {
        let insp_slot = hovered_bp_slot.unwrap_or(t.gear_selected_bp_slot);
        let insp_entry = t
            .backpack
            .as_ref()
            .and_then(|bp| bp.slots.iter().find(|sl| usize::from(sl.slot_index) == insp_slot));
        if let Some(entry) = insp_entry {
            let ic_sz = (insp.h - 8.0 * s)
                .clamp(12.0, 34.0 * s)
                .min((insp.h - 4.0).max(8.0));
            b.item_icon(
                icon_id_for_item(&entry.item_id),
                insp.x + 8.0 * s,
                insp.y + (insp.h - ic_sz) * 0.5,
                ic_sz,
                ease,
            );
            let tx = insp.x + ic_sz + 14.0 * s;
            let tw = (insp.x + insp.w - tx - 8.0 * s).max(32.0);
            let full_name = gear_display_name_ru(&entry.item_id);
            if insp.h >= 34.0 {
                let nfs = (1.10 * s).clamp(0.85, 1.35);
                let name_disp = truncate_to_width(&full_name, nfs, (tw - 42.0 * s).max(20.0));
                b.text_shadow(tx, insp.y + 5.0 * s, nfs, &name_disp, TAC_CREAM);
                if let Some(cls) = gear_armor_class_badge(&entry.item_id) {
                    let (bbg, bbd, bfg) = armor_badge_colors(cls);
                    b.ui_pill(
                        insp.x + insp.w - 38.0 * s,
                        insp.y + 4.0 * s,
                        32.0 * s,
                        14.0 * s,
                        cls,
                        1.0,
                        bbg,
                        bbd,
                        bfg,
                    );
                }
                let dur_pct = (f32::from(entry.durability_q) / 255.0 * 100.0).round() as u32;
                let sub = format!(
                    "КОЛ-ВО: {} · ПРОЧН.: {}% · [ЛКМ] ЗАБРАТЬ В ИНВЕНТАРЬ",
                    entry.count, dur_pct
                );
                let sfs = (0.94 * s).clamp(0.80, 1.18);
                let sub_disp = truncate_to_width(&sub, sfs, tw);
                b.text_shadow(
                    tx,
                    insp.y + insp.h - (7.0 * sfs + 6.0 * s),
                    sfs,
                    &sub_disp,
                    TAC_CREAM_MUTED,
                );
            } else {
                let nfs = ((insp.h - 4.0) / 7.0).clamp(0.70, 1.0);
                let disp = truncate_to_width(&full_name, nfs, tw);
                b.text_shadow(tx, insp.y + (insp.h - 7.0 * nfs) * 0.5, nfs, &disp, TAC_CREAM);
            }
        } else {
            let hint = "[ЛКМ] ЗАБРАТЬ ИЗ РЮКЗАКА · [ЛКМ] ПО ИНВЕНТАРЮ — ПОЛОЖИТЬ";
            let hfs = (0.98 * s).min((insp.h - 4.0) / 7.0).clamp(0.70, 1.15);
            let disp = truncate_to_width(hint, hfs, (insp.w - 14.0).max(32.0));
            b.text_shadow_centered(
                insp.x + insp.w * 0.5,
                insp.y + (insp.h - 7.0 * hfs) * 0.5,
                hfs,
                &disp,
                TAC_CREAM_MUTED,
            );
        }
    }

    // Concise floating hover tooltip directly over a blocked nested backpack / non-Sector0 cell.
    if let Some((cell_r, check)) = hovered_inv_blocked {
        let tip = match check {
            BackpackDepositCheck::NestedBackpack => "НЕЛЬЗЯ: РЮКЗАК В РЮКЗАК",
            _ => "ТОЛЬКО ПРЕДМЕТЫ SECTOR-0",
        };
        let t_fs = (0.96 * s).clamp(0.80, 1.30);
        let max_tw = (w - 16.0).max(60.0);
        let disp = truncate_to_width(tip, t_fs, (max_tw - 14.0).max(20.0));
        let tw = (legible_text_width(&disp, t_fs) + 14.0).min(max_tw);
        let th = (7.0 * t_fs + 10.0).round();
        let tx = (cell_r.x + (cell_r.w - tw) * 0.5)
            .clamp(4.0, (w - tw - 4.0).max(4.0))
            .round();
        let ty_above = cell_r.y - th - 4.0;
        let ty = if ty_above >= 4.0 {
            ty_above
        } else {
            (cell_r.y + cell_r.h + 4.0).min((h - th - 4.0).max(4.0))
        }
        .round();
        b.chamfered_panel(tx, ty, tw, th, 3.0 * s, TAC_DANGER_BG, TAC_DANGER_BORDER, 1.3);
        b.text_shadow_centered(
            tx + tw * 0.5,
            ty + (th - 7.0 * t_fs) * 0.5,
            t_fs,
            &disp,
            [1.0, 0.90, 0.84, 1.0],
        );
    }
}

/// Crysis / Tarkov live 3D weapon customization HUD (`C`):
/// 5 always-visible clickable frosted-glass rail chips with 45° leader lines from pulsing 3D rail pins
/// + compact ~295 px frosted slide-out option tray with GPU `item_icon` sprites & 3–4 green/red stat delta bars.
fn draw_weapon_customize_callout(b: &mut HudBatch, t: &ExtractedTacticalHud, w: f32, h: f32) {
    let snap = live_customize_hud_snapshot();
    let use_t_opts = !t.weapon_customize_options.is_empty();
    let (
        slot,
        options,
        active_idx,
        slot_anchors,
        chip_centers,
        equipped_ids,
        cursor_px,
        hovered_slot,
        hovered_opt,
        hover_stats,
        open_t,
        mag_rounds,
        mag_cap,
        elapsed_s,
    ) = if use_t_opts {
        let slot = t.gear_customize_slot.min(4);
        (
            slot,
            t.weapon_customize_options.clone(),
            t.weapon_customize_active_idx,
            t.weapon_customize_slot_anchors,
            None,
            t.active_weapon_attachments.clone(),
            t.gear_cursor_px,
            t.weapon_customize_hovered_slot,
            t.weapon_customize_hovered_opt,
            t.weapon_customize_hover_stats.clone(),
            t.gear_panel_open_t,
            t.weapon_customize_mag_rounds,
            t.weapon_customize_mag_cap,
            0.0_f32,
        )
    } else if snap.active {
        let sx = if snap.viewport_px[0].is_finite() && snap.viewport_px[0] >= 1.0 {
            w / snap.viewport_px[0]
        } else {
            1.0
        };
        let sy = if snap.viewport_px[1].is_finite() && snap.viewport_px[1] >= 1.0 {
            h / snap.viewport_px[1]
        } else {
            1.0
        };
        let scale_pt = |opt: Option<[f32; 2]>| {
            opt.and_then(|[ax, ay]| {
                let px = ax * sx;
                let py = ay * sy;
                (px.is_finite() && py.is_finite()).then_some([px, py])
            })
        };
        let anchors = snap.slot_anchors.map(scale_pt);
        let centers = snap.chip_centers.map(scale_pt);
        let cur = t.gear_cursor_px.or_else(|| {
            snap.cursor_px.and_then(|c| {
                let px = c.x * sx;
                let py = c.y * sy;
                (px.is_finite() && py.is_finite()).then_some(Vec2::new(px, py))
            })
        });
        (
            snap.slot.min(4),
            snap.options,
            snap.active_idx,
            anchors,
            Some(centers),
            snap.equipped_ids,
            cur,
            t.weapon_customize_hovered_slot.or(snap.hovered_slot),
            t.weapon_customize_hovered_opt.or(snap.hovered_opt),
            t.weapon_customize_hover_stats.clone().or(snap.hover_stats),
            if snap.panel_open_t > 0.0 {
                snap.panel_open_t
            } else {
                t.gear_panel_open_t
            },
            snap.mag_rounds,
            snap.mag_cap,
            snap.elapsed_s,
        )
    } else {
        let slot = t.gear_customize_slot.min(4);
        let eq_id = t.active_weapon_attachments[usize::from(slot)].as_str();
        let mut opts = vec![CustomizeSlotOption {
            label_ru: customize_empty_label_ru(slot).to_owned(),
            item_id: String::new(),
            target_inv_slot: -1,
            equipped: eq_id.is_empty(),
            mag_rounds: None,
        }];
        let act = if !eq_id.is_empty() {
            opts.push(CustomizeSlotOption {
                label_ru: attachment_name_ru(eq_id),
                item_id: eq_id.to_owned(),
                target_inv_slot: -1,
                equipped: true,
                mag_rounds: None,
            });
            1
        } else {
            0
        };
        (
            slot,
            opts,
            act,
            t.weapon_customize_slot_anchors,
            None,
            t.active_weapon_attachments.clone(),
            t.gear_cursor_px,
            t.weapon_customize_hovered_slot,
            t.weapon_customize_hovered_opt,
            t.weapon_customize_hover_stats.clone(),
            t.gear_panel_open_t,
            t.weapon_customize_mag_rounds,
            t.weapon_customize_mag_cap,
            0.0_f32,
        )
    };

    let active_idx = active_idx.min(options.len().saturating_sub(1));
    let layout = compute_customize_rail_layout(
        w,
        h,
        slot,
        &options,
        active_idx,
        slot_anchors,
        chip_centers,
    );
    let s = layout.scale;
    let ease = ease_out_cubic(open_t);
    let slide_y = ((1.0 - ease) * 8.0 * s).round();
    let pulse = if elapsed_s.is_finite() {
        0.5 + 0.5 * (elapsed_s * 5.2).sin()
    } else {
        0.5
    };

    let accent = [0.95, 0.76, 0.24, 0.98 * ease];
    let cyan = [0.42, 0.92, 0.86, 0.96 * ease];
    let glass_bg = [0.075, 0.092, 0.072, 0.80 * ease];
    let glass_sel = [0.14, 0.19, 0.13, 0.88 * ease];

    // 1. Pulsing 3D anchor pins + 45° bent leader lines to all 5 clickable frosted rail chips!
    for idx in 0..5usize {
        let [ax, ay] = layout.anchor_pts[idx];
        let chip = UiRect::new(
            layout.chip_rects[idx].x,
            layout.chip_rects[idx].y + slide_y,
            layout.chip_rects[idx].w,
            layout.chip_rects[idx].h,
        );
        let is_sel = idx == usize::from(slot);
        let is_hov = hovered_slot == Some(idx as u8)
            || cursor_px.is_some_and(|cp| layout.chip_rects[idx].contains(cp));
        let has_eq = !equipped_ids[idx].is_empty();

        // Nearest edge attachment point on the chip.
        let cx_mid = chip.x + chip.w * 0.5;
        let cy_mid = chip.y + chip.h * 0.5;
        let (tx, ty) = if ax < chip.x {
            (chip.x, cy_mid)
        } else if ax > chip.x + chip.w {
            (chip.x + chip.w, cy_mid)
        } else if ay < chip.y {
            (cx_mid, chip.y)
        } else {
            (cx_mid, chip.y + chip.h)
        };

        // Crisp 45° leader line: anchor -> 45° elbow -> horizontal/vertical landing on chip.
        let dx = tx - ax;
        let dy = ty - ay;
        let diag = dx.abs().min(dy.abs());
        let ex = ax + dx.signum() * diag;
        let ey = ay + dy.signum() * diag;
        let line_col = if is_sel {
            accent
        } else if is_hov {
            cyan
        } else {
            [0.64, 0.72, 0.62, 0.55 * ease]
        };
        let thick = if is_sel { 1.75 } else { 1.2 };
        b.line(ax, ay, ex, ey, thick, line_col);
        b.line(ex, ey, tx, ty, thick, line_col);

        // Pulsing 3D rail anchor pin with crisp `push_tri` diamond/pointer accent (zero scanline loops!).
        let pin_r = if is_sel { (5.0 + 1.6 * pulse) * s } else { 3.5 * s };
        b.arc(ax, ay, pin_r, 0.0, 360.0, 16, if is_sel { 1.8 } else { 1.2 }, line_col);
        let d = 2.6 * s;
        b.push_tri([ax, ay - d], [ax + d, ay], [ax, ay + d], line_col);
        b.push_tri([ax, ay - d], [ax, ay + d], [ax - d, ay], line_col);

        // Frosted-glass rail chip `[1..5] RAIL_NAME` + equipped indicator dot.
        let chip_brd = if is_sel {
            accent
        } else if is_hov {
            cyan
        } else {
            [0.54, 0.60, 0.44, 0.80 * ease]
        };
        b.ui_panel(
            chip.x,
            chip.y,
            chip.w,
            chip.h,
            -5.0 * s,
            if is_sel { glass_sel } else { glass_bg },
            chip_brd,
            true,
            w,
            h,
        );
        if is_sel {
            b.rect(chip.x + 5.0, chip.y + chip.h - 2.5, (chip.w - 10.0).max(4.0), 2.5, accent);
        }

        // Key pill `[1..5]`.
        let key_s = format!("{}", idx + 1);
        let kp_sz = (18.0 * s).round();
        b.ui_pill(
            chip.x + (6.0 * s).round(),
            chip.y + ((chip.h - kp_sz) * 0.5).round(),
            kp_sz,
            kp_sz,
            &key_s,
            (1.0 * s).max(1.0),
            if is_sel { TAC_AMBER_BG } else { TAC_OLIVE_DARK },
            chip_brd,
            if is_sel { TAC_DARK_TEXT } else { TAC_CREAM },
        );

        let rail_lbl = customize_rail_chip_label_ru(idx as u8);
        let rfs = (1.06 * s).max(1.0);
        let lx = chip.x + kp_sz + (11.0 * s).round();
        let l_avail = (chip.x + chip.w - lx - 16.0 * s).max(20.0);
        let r_disp = truncate_to_width(rail_lbl, rfs, l_avail);
        b.text_shadow(
            lx,
            chip.y + (if has_eq { 6.0 * s } else { (chip.h - 7.0 * rfs) * 0.5 }).round(),
            rfs,
            &r_disp,
            if is_sel { TAC_CREAM } else { TAC_CREAM_MUTED },
        );
        if has_eq {
            let eq_short = truncate_to_width(&attachment_name_ru(&equipped_ids[idx]), (0.85 * s).max(1.0), l_avail);
            b.text(lx, chip.y + chip.h - (12.0 * s).round(), (0.85 * s).max(1.0), &eq_short, [0.70, 0.92, 0.62, 0.92 * ease]);
        }

        // Equipped badge dot on right side of chip.
        let dot_x = chip.x + chip.w - (10.0 * s).round();
        let dot_y = chip.y + chip.h * 0.5;
        let dot_r = (3.4 * s).max(2.5);
        if has_eq {
            b.arc(dot_x, dot_y, dot_r, 0.0, 360.0, 12, dot_r, TAC_GREEN_BORDER);
        } else {
            b.arc(dot_x, dot_y, dot_r, 0.0, 360.0, 12, 1.2, [0.46, 0.52, 0.44, 0.72 * ease]);
        }
    }

    // 2. Compact ~295 px frosted slide-out option tray (NEVER obscures the other 4 rail chips!).
    let tray = UiRect::new(
        layout.tray_rect.x,
        layout.tray_rect.y + slide_y,
        layout.tray_rect.w,
        layout.tray_rect.h,
    );
    b.ui_panel(tray.x, tray.y, tray.w, tray.h, -7.0 * s, glass_bg, accent, true, w, h);
    b.rect(tray.x + 8.0, tray.y + 1.0, (tray.w - 16.0).max(4.0), 1.0, [1.0, 1.0, 1.0, 0.16 * ease]);

    let pad = (10.0 * s).round();
    let inner_w = (tray.w - pad * 2.0).max(40.0);
    let slot_title = customize_slot_name_ru(slot);
    let counter = format!("{}/{}", active_idx + 1, options.len().max(1));
    let hfs = (1.15 * s).max(1.0);
    let cnt_w = legible_text_width(&counter, hfs);
    let st_disp = truncate_to_width(slot_title, hfs, (inner_w - cnt_w - 10.0).max(24.0));
    b.text_shadow(tray.x + pad, tray.y + pad, hfs, &st_disp, accent);
    b.text_shadow_right(tray.x + tray.w - pad, tray.y + pad, hfs, &counter, TAC_CREAM_MUTED);
    b.rect(
        tray.x + pad,
        tray.y + pad + (22.0 * s).round(),
        inner_w,
        1.0,
        [accent[0], accent[1], accent[2], 0.40],
    );

    // Option rows inside the compact tray (`b.item_icon` + Russian name + equipped pill).
    for (i, raw_r) in layout.option_rects.iter().enumerate() {
        let opt_idx = layout.visible_start + i;
        let Some(opt) = options.get(opt_idx) else {
            continue;
        };
        let rr = UiRect::new(raw_r.x, raw_r.y + slide_y, raw_r.w, raw_r.h);
        let is_eq = opt.equipped;
        let is_hov = hovered_opt == Some(opt_idx)
            || cursor_px.is_some_and(|cp| raw_r.contains(cp));
        let row_bg = if is_eq {
            [0.16, 0.24, 0.14, 0.92 * ease]
        } else if is_hov {
            [0.14, 0.22, 0.22, 0.92 * ease]
        } else {
            [0.055, 0.072, 0.056, 0.80 * ease]
        };
        let row_brd = if is_eq {
            TAC_GREEN_BORDER
        } else if is_hov {
            cyan
        } else {
            [0.34, 0.40, 0.30, 0.72 * ease]
        };
        b.chamfered_panel(rr.x, rr.y, rr.w, rr.h, 4.0 * s, row_bg, row_brd, if is_eq || is_hov { 1.35 } else { 1.0 });

        let ic_box = (rr.h - 6.0 * s).clamp(18.0, 28.0 * s);
        let ix = rr.x + (5.0 * s).round();
        let iy = rr.y + ((rr.h - ic_box) * 0.5).round();
        if opt.item_id.is_empty() {
            b.text_centered(ix + ic_box * 0.5, iy + (ic_box - 7.0 * 1.3 * s) * 0.5, (1.3 * s).max(1.0), "∅", TAC_CREAM_MUTED);
        } else {
            b.item_icon(icon_id_for_item(&opt.item_id), ix, iy, ic_box, ease);
        }

        let badge_w = if is_eq { (38.0 * s).round() } else { 0.0 };
        let tx = ix + ic_box + (7.0 * s).round();
        let avail_w = (rr.x + rr.w - tx - badge_w - 8.0 * s).max(20.0);
        let label = if slot == 4 && !opt.item_id.is_empty() {
            if let Some(r) = opt.mag_rounds {
                format!("{} ({r})", opt.label_ru)
            } else if is_eq && mag_cap > 0 {
                format!("{} ({mag_rounds}/{mag_cap})", opt.label_ru)
            } else {
                opt.label_ru.clone()
            }
        } else {
            opt.label_ru.clone()
        };
        let lfs = (1.02 * s).max(1.0);
        let disp = truncate_to_width(&label, lfs, avail_w);
        b.text_shadow(
            tx,
            rr.y + ((rr.h - 7.0 * lfs) * 0.5).round(),
            lfs,
            &disp,
            if is_eq || is_hov { TAC_CREAM } else { TAC_CREAM_MUTED },
        );
        if is_eq {
            let ph = (15.0 * s).round();
            b.ui_pill(
                rr.x + rr.w - badge_w - 4.0 * s,
                rr.y + ((rr.h - ph) * 0.5).round(),
                badge_w,
                ph,
                "УСТ.",
                (0.92 * s).max(1.0),
                TAC_GREEN_BG,
                TAC_GREEN_BORDER,
                TAC_CREAM,
            );
        }
    }

    // 3. Bottom Stat Delta Inspector inside the compact tray (3–4 green/red bars!).
    let stats_r = UiRect::new(
        layout.stats_rect.x,
        layout.stats_rect.y + slide_y,
        layout.stats_rect.w,
        layout.stats_rect.h,
    );
    b.chamfered_panel(
        stats_r.x,
        stats_r.y,
        stats_r.w,
        stats_r.h,
        4.0 * s,
        [0.045, 0.060, 0.048, 0.88 * ease],
        [0.36, 0.44, 0.34, 0.72 * ease],
        1.0,
    );

    let fallback_stats;
    let stats_ref = match hover_stats.as_ref() {
        Some(hs) => Some(hs),
        None => {
            let opt = hovered_opt
                .and_then(|i| options.get(i))
                .or_else(|| options.get(active_idx));
            if let Some(o) = opt {
                fallback_stats = compute_customize_hover_stats(None, "", &equipped_ids, slot, o, false);
                Some(&fallback_stats)
            } else {
                None
            }
        }
    };

    if let Some(st) = stats_ref {
        let sp = (7.0 * s).round();
        let sw = (stats_r.w - sp * 2.0).max(40.0);
        let sub_w = legible_text_width(&st.subtitle, (0.90 * s).max(1.0));
        let t_disp = truncate_to_width(&st.title, (1.02 * s).max(1.0), (sw - sub_w - 8.0).max(20.0));
        b.text_shadow(stats_r.x + sp, stats_r.y + sp, (1.02 * s).max(1.0), &t_disp, TAC_CREAM);
        let sub_col = if st.subtitle.contains("ПРЕДПРОСМ") {
            cyan
        } else {
            TAC_GREEN_BORDER
        };
        b.text_shadow_right(stats_r.x + stats_r.w - sp, stats_r.y + sp, (0.90 * s).max(1.0), &st.subtitle, sub_col);

        let mut by = stats_r.y + sp + (18.0 * s).round();
        let step = (20.0 * s).round();
        let bar_h = (5.0 * s).round().max(4.0);
        for bar in st.bars.iter().take(4) {
            if by + step * 0.6 > stats_r.y + stats_r.h - 2.0 {
                break;
            }
            let bfs = (0.90 * s).max(1.0);
            b.text_shadow(stats_r.x + sp, by, bfs, bar.label, TAC_CREAM_MUTED);
            let val_col = if (bar.preview_01 - bar.base_01).abs() > 0.005 {
                if bar.delta_good {
                    [0.34, 0.96, 0.50, 1.0]
                } else {
                    [0.98, 0.34, 0.26, 1.0]
                }
            } else {
                TAC_CREAM
            };
            b.text_shadow_right(stats_r.x + stats_r.w - sp, by, bfs, &bar.value_text, val_col);

            let bar_y = by + (10.0 * s).round();
            let lo = bar.base_01.min(bar.preview_01).clamp(0.0, 1.0);
            let hi = bar.base_01.max(bar.preview_01).clamp(0.0, 1.0);
            b.ui_progress_bar(
                stats_r.x + sp,
                bar_y,
                sw,
                bar_h,
                lo,
                [0.08, 0.10, 0.08, 0.92],
                [0.64, 0.72, 0.62, 0.92],
                [0.24, 0.30, 0.24, 0.60],
            );
            if hi - lo > 0.005 {
                let dcol = if bar.delta_good {
                    [0.28, 0.92, 0.46, 0.98]
                } else {
                    [0.96, 0.30, 0.22, 0.98]
                };
                b.rect(
                    stats_r.x + sp + sw * lo,
                    bar_y,
                    (sw * (hi - lo)).max(2.0),
                    bar_h,
                    dcol,
                );
            }
            by += step;
        }
    }

    // 4. Slim bottom-center key legend strip.
    let fr = layout.footer_rect;
    b.ui_panel(fr.x, fr.y, fr.w, fr.h, -4.0 * s, [0.06, 0.075, 0.055, 0.78 * ease], [0.46, 0.52, 0.38, 0.75 * ease], true, w, h);
    let ffs = (1.02 * s).max(1.0);
    let f_disp = truncate_to_width(CUSTOMIZE_FOOTER_RU, ffs, (fr.w - 16.0).max(40.0));
    b.text_shadow_centered(fr.x + fr.w * 0.5, fr.y + (fr.h - 7.0 * ffs) * 0.5, ffs, &f_disp, TAC_CREAM_MUTED);
}

fn draw_mag_packing_panel(b: &mut HudBatch, t: &ExtractedTacticalHud, w: f32, h: f32) {
    let Some(ref mp) = t.mag_pack else {
        return;
    };
    let layout = compute_mag_pack_layout(w, h);
    let s = layout.scale;
    let ease = ease_out_cubic(t.gear_panel_open_t);
    let dy = ((1.0 - ease) * 10.0 * s).round();
    let p = UiRect::new(layout.panel.x, layout.panel.y + dy, layout.panel.w, layout.panel.h);
    let pad = (14.0 * s).round();
    let accent = [0.95, 0.76, 0.24, 0.96 * ease];

    b.ui_panel(
        p.x,
        p.y,
        p.w,
        p.h,
        -7.0 * s,
        [0.085, 0.098, 0.068, 0.84 * ease],
        accent,
        true,
        w,
        h,
    );
    b.rect(p.x + 8.0, p.y + 1.0, (p.w - 16.0).max(4.0), 1.0, [1.0, 1.0, 1.0, 0.14 * ease]);

    let icon_sz = (24.0 * s).round();
    b.item_icon(icon_id_for_item(&mp.mag_id), p.x + pad, p.y + (10.0 * s).round(), icon_sz, ease);
    let title = format!("СНАРЯЖЕНИЕ: {}", attachment_name_ru(&mp.mag_id));
    let tfs = (1.22 * s).max(1.0);
    let title_avail = (layout.btn_close.x - (p.x + pad + icon_sz + 8.0 * s) - 8.0).max(40.0);
    let title_disp = truncate_to_width(&title, tfs, title_avail);
    b.text_shadow(p.x + pad + icon_sz + (8.0 * s).round(), p.y + (14.0 * s).round(), tfs, &title_disp, accent);

    let close_r = UiRect::new(layout.btn_close.x, layout.btn_close.y + dy, layout.btn_close.w, layout.btn_close.h);
    let close_hov = t.gear_cursor_px.is_some_and(|cp| layout.btn_close.contains(cp));
    b.ui_button(close_r.x, close_r.y, close_r.w, close_r.h, -3.5 * s, "×", (1.15 * s).max(1.0), close_hov, false, TAC_DANGER_BORDER);

    let stats_txt = format!(
        "В МАГАЗИНЕ: {}/{}  ·  ПАЧКА: {}/{}",
        mp.mag_rounds.len(),
        mp.mag_cap,
        mp.box_count,
        mp.box_cap
    );
    b.text_shadow(p.x + pad, p.y + (42.0 * s).round(), (1.16 * s).max(1.0), &stats_txt, TAC_CREAM);

    // Visual brass cartridge stack bar inside dark recessed tray.
    let cap = usize::from(mp.mag_cap.max(1));
    let bar_x = p.x + pad;
    let bar_y = p.y + (66.0 * s).round();
    let bar_w = (p.w - pad * 2.0).max(60.0);
    let bar_h = (52.0 * s).round();
    b.chamfered_panel(bar_x, bar_y, bar_w, bar_h, 4.0 * s, [0.04, 0.05, 0.04, 0.92 * ease], [0.34, 0.40, 0.28, 0.72 * ease], 1.0);
    let seg_w = ((bar_w - 10.0) / cap as f32).clamp(3.0, 14.0 * s);
    for i in 0..cap {
        let filled = i < mp.mag_rounds.len();
        b.rect(
            bar_x + 5.0 + i as f32 * seg_w,
            bar_y + 6.0,
            (seg_w - 2.0).max(1.5),
            (bar_h - 12.0).max(8.0),
            if filled {
                [0.92, 0.72, 0.22, 0.96 * ease]
            } else {
                [0.12, 0.14, 0.12, 0.78 * ease]
            },
        );
    }

    if mp.reject_reason != 0 {
        let warn = match mp.reject_reason {
            1 => "НЕПОДХОДЯЩИЙ КАЛИБР ПАЧКИ",
            2 => "МАГАЗИН ПОЛОН",
            3 => "ПАЧКА ПАТРОНОВ ПУСТА",
            _ => "НЕТ ДОСТУПНЫХ ПАТРОНОВ",
        };
        b.text_shadow_centered(p.x + p.w * 0.5, bar_y + bar_h + (5.0 * s).round(), (1.0 * s).max(1.0), warn, TAC_DANGER_BORDER);
    }

    let load_r = UiRect::new(layout.btn_load.x, layout.btn_load.y + dy, layout.btn_load.w, layout.btn_load.h);
    let unload_r = UiRect::new(layout.btn_unload.x, layout.btn_unload.y + dy, layout.btn_unload.w, layout.btn_unload.h);
    let box_r = UiRect::new(layout.btn_box.x, layout.btn_box.y + dy, layout.btn_box.w, layout.btn_box.h);
    let bfs = (1.06 * s).max(1.0);
    b.ui_button(
        load_r.x,
        load_r.y,
        load_r.w,
        load_r.h,
        -4.0 * s,
        "[ПРБ] +1 ПАТР.",
        bfs,
        t.gear_cursor_px.is_some_and(|cp| layout.btn_load.contains(cp)),
        false,
        TAC_GREEN_BORDER,
    );
    b.ui_button(
        unload_r.x,
        unload_r.y,
        unload_r.w,
        unload_r.h,
        -4.0 * s,
        "[BKSP] -1 ПАТР.",
        bfs,
        t.gear_cursor_px.is_some_and(|cp| layout.btn_unload.contains(cp)),
        false,
        TAC_DANGER_BORDER,
    );
    b.ui_button(
        box_r.x,
        box_r.y,
        box_r.w,
        box_r.h,
        -4.0 * s,
        "[TAB] ПАЧКА",
        bfs,
        t.gear_cursor_px.is_some_and(|cp| layout.btn_box.contains(cp)),
        false,
        accent,
    );
}

#[cfg(test)]
mod screen_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tactical::artillery::sample_qa_artillery_preview;
    use crate::tactical::gear_ui::sample_qa_gear_preview;
    use crate::tactical::radio_ew::sample_qa_radio_spectrum;
    use crate::tactical::uav::sample_qa_uav_preview;

    #[test]
    fn hotbar_map_labels_stay_inside_narrow_and_ultrawide_viewports() {
        let mut map = ExtractedTacticalHud {
            arty_open: true,
            arty_altitude_m: 180.0,
            ..Default::default()
        };
        map.arty_caps.display_name = "ПОЛЕВАЯ КАРТА ВЫСОТ".into();
        map.arty_caps.shell_name = "ПОДРОБНОЕ НАЗВАНИЕ".into();
        for (w, h) in [
            (320., 240.),
            (360., 640.),
            (399., 300.),
            (400., 300.),
            (640., 360.),
            (1280., 720.),
            (3440., 1440.),
        ] {
            let mut b = HudBatch::new();
            draw_tactical_hud_2d(&mut b, &map, w, h, None, [0; 3]);
            let labels: Vec<_> = b.verts.iter().filter(|v| v.mode == 1.).collect();
            assert!(!labels.is_empty());
            for v in labels {
                let [x, y] = v.pos_px;
                assert!(
                    (0.0..=w).contains(&x) && (0.0..=h).contains(&y),
                    "{w}x{h} label out of bounds at {x},{y}"
                );
            }
        }
    }

    #[test]
    fn tactical_hud_draws_non_empty_finite_verts_for_all_slice4_screens() {
        // 1. UAV live feed.
        let (uav, tel) = sample_qa_uav_preview("mavic_3t", true, 0.45);
        let mut b = HudBatch::new();
        let st_uav = ExtractedTacticalHud {
            uav_live: Some(uav),
            uav_telemetry: Some(tel),
            uav_zoom: 4.0,
            uav_flir: true,
            ..Default::default()
        };
        draw_tactical_hud_2d(&mut b, &st_uav, 1280.0, 720.0, None, [0, 0, 0]);
        assert!(b.verts.len() > 200);

        // 2. Artillery tactical map with sat tile & anti-radar blips.
        let arty = sample_qa_artillery_preview();
        let mut b2 = HudBatch::new();
        let st_arty = ExtractedTacticalHud {
            arty_open: true,
            arty_altitude_m: 180.0,
            arty_solution: arty.solution,
            arty_snapshot: arty.snapshot,
            arty_sat_tiles: arty.sample_tile.into_iter().collect(),
            ..Default::default()
        };
        draw_tactical_hud_2d(&mut b2, &st_arty, 1280.0, 720.0, None, [0, 0, 0]);
        assert!(b2.verts.len() > 400);

        // 3. EW Jammer + Gear + Backpack + Mag Packing.
        let gp = sample_qa_gear_preview();
        let mut b3 = HudBatch::new();
        let st_ew_gear = ExtractedTacticalHud {
            ew_panel_open: true,
            ew_active: true,
            ew_center_freq_khz: 88_000,
            ew_bandwidth_khz: 24_000,
            radio_spectrum: Some(sample_qa_radio_spectrum(88_000, true)),
            gear_panel: GearPanelKind::PlateCarrier,
            gear: gp.gear,
            ..Default::default()
        };
        draw_tactical_hud_2d(&mut b3, &st_ew_gear, 1280.0, 720.0, None, [0, 0, 0]);
        assert!(b3.verts.len() > 300);
        assert!(
            b3.verts
                .iter()
                .all(|v| v.pos_px[0].is_finite() && v.pos_px[1].is_finite())
        );

        // 4. UAV mission tablet with armed nearby Shahed launcher (reserve count, backblast badge, pack-up button).
        let shahed_launcher = UavLauncherStateMsg {
            launcher_id: 3,
            team_id: 1,
            spec_id: "shahed_launcher_rail".to_owned(),
            pos: [0.0, -60.0, 0.0],
            yaw_rad: 0.0,
            state: 0,
            reload_progress: 0.0,
            reserve_drones: 2,
        };
        let mut b4 = HudBatch::new();
        let st_tablet = ExtractedTacticalHud {
            uav_tablet_open: true,
            uav_tablet_selection: Some(UavTabletSelection::Launcher(3)),
            uav_tablet_spec: "shahed_136".to_owned(),
            uav_tablet_cam_alt_m: 105.0,
            uav_tablet_player_pos: [0.0, -60.0, 2.0],
            uav_all_launchers: vec![shahed_launcher],
            ..Default::default()
        };
        draw_tactical_hud_2d(&mut b4, &st_tablet, 1280.0, 720.0, None, [0, 0, 0]);
        assert!(b4.verts.len() > 200);
        assert!(
            b4.verts
                .iter()
                .all(|v| v.pos_px[0].is_finite() && v.pos_px[1].is_finite())
        );

        // 5. Crysis/Tarkov Weapon Customize (`C`), Backpack (`B` filled + empty), Mag Packing (`Shift+R`).
        let mut b5 = HudBatch::new();
        let st_cust = ExtractedTacticalHud {
            gear_panel: GearPanelKind::WeaponCustomize,
            gear_customize_slot: 0,
            weapon_customize_options: vec![
                CustomizeSlotOption {
                    label_ru: "ШТАТНАЯ МЕХАНИКА".to_owned(),
                    item_id: String::new(),
                    target_inv_slot: -1,
                    equipped: true,
                    mag_rounds: None,
                },
                CustomizeSlotOption {
                    label_ru: "1П87 (ВАЛДАЙ)".to_owned(),
                    item_id: "optic_1p87".to_owned(),
                    target_inv_slot: -2,
                    equipped: false,
                    mag_rounds: None,
                },
            ],
            weapon_customize_slot_anchors: [
                Some([540.0, 290.0]),
                Some([320.0, 340.0]),
                Some([440.0, 410.0]),
                Some([390.0, 320.0]),
                Some([580.0, 460.0]),
            ],
            ..Default::default()
        };
        draw_tactical_hud_2d(&mut b5, &st_cust, 1280.0, 720.0, None, [0, 0, 0]);
        assert!(b5.verts.len() > 200);
        assert!(b5.verts.iter().all(|v| v.pos_px[0].is_finite() && v.pos_px[1].is_finite()));

        let mut b6 = HudBatch::new();
        let st_bp_empty = ExtractedTacticalHud {
            gear_panel: GearPanelKind::Backpack,
            ..Default::default()
        };
        draw_tactical_hud_2d(&mut b6, &st_bp_empty, 1280.0, 720.0, None, [0, 0, 0]);
        assert!(b6.verts.len() > 60);

        let mut b7 = HudBatch::new();
        let st_bp_full = ExtractedTacticalHud {
            gear_panel: GearPanelKind::Backpack,
            backpack: gp.backpack,
            gear_transfer_flash_01: 0.8,
            gear_transfer_flash_slot: Some(0),
            ..Default::default()
        };
        draw_tactical_hud_2d(&mut b7, &st_bp_full, 1280.0, 720.0, None, [0, 0, 0]);
        assert!(b7.verts.len() > 200);

        let mut b8 = HudBatch::new();
        let st_mp = ExtractedTacticalHud {
            gear_panel: GearPanelKind::MagPacking,
            mag_pack: gp.mag_pack,
            ..Default::default()
        };
        draw_tactical_hud_2d(&mut b8, &st_mp, 1280.0, 720.0, None, [0, 0, 0]);
        assert!(b8.verts.len() > 150);
    }

    fn has_hud_label(verts: &[crate::render::hud_2d::HudVertex], label: &str) -> bool {
        let mut sample = HudBatch::new();
        sample.text(0.0, 0.0, 1.0, label, TAC_CREAM);
        if sample.verts.is_empty() {
            return false;
        }
        verts.windows(sample.verts.len()).any(|row| {
            row.iter()
                .zip(&sample.verts)
                .all(|(v, s)| v.mode == 1.0 && v.uv == s.uv)
        })
    }

    #[test]
    fn backpack_36_slot_grid_headers_and_invalid_hover_red_highlight() {
        let gp = sample_qa_gear_preview();
        let mut inv_slots: [Option<HotbarSlotVisual>; 36] = std::array::from_fn(|_| None);
        for i in 0..36usize {
            inv_slots[i] = Some(HotbarSlotVisual {
                item_id: "bandage".to_owned(),
                kind: 1,
                count: ((i % 4) + 1) as u8,
                ..Default::default()
            });
        }
        // Slot 12: nested backpack (forbidden); Slot 15: vanilla non-Sector0 item (forbidden).
        inv_slots[12] = Some(HotbarSlotVisual {
            item_id: "backpack_assault_small".to_owned(),
            kind: 2,
            count: 1,
            ..Default::default()
        });
        inv_slots[15] = Some(HotbarSlotVisual {
            item_id: String::new(),
            kind: 4,
            count: 16,
            ..Default::default()
        });

        let cap = gp
            .backpack
            .as_ref()
            .map_or(18, |bp| usize::from(bp.capacity.clamp(6, 30)));
        for (w, h) in [(320.0, 240.0), (640.0, 360.0), (1280.0, 720.0), (3440.0, 1440.0)] {
            let layout = compute_backpack_layout(w, h, cap, true);
            assert_eq!(layout.inv_cell_rects.len(), 36);
            let mut b = HudBatch::new();
            let st = ExtractedTacticalHud {
                gear_panel: GearPanelKind::Backpack,
                backpack: gp.backpack.clone(),
                backpack_inv_slots: inv_slots.clone(),
                gear_selected_hotbar_slot: 2,
                ..Default::default()
            };
            draw_tactical_hud_2d(&mut b, &st, w, h, None, [0, 0, 0]);
            assert!(
                b.verts.len() > 36 * 12,
                "{w}x{h}: expected primitives for all 36 inventory cells, got {}",
                b.verts.len()
            );
            assert!(
                b.verts.iter().all(|v| v.pos_px[0].is_finite()
                    && v.pos_px[1].is_finite()
                    && v.pos_px[0] >= -1.0
                    && v.pos_px[0] <= w + 1.0
                    && v.pos_px[1] >= -1.0
                    && v.pos_px[1] <= h + 1.0),
                "{w}x{h}: backpack vertices out of viewport bounds"
            );
            if w >= 1280.0 {
                assert!(
                    has_hud_label(&b.verts, "РЮКЗАК (ЛКМ — ЗАБРАТЬ)"),
                    "{w}x{h}: missing backpack header"
                );
                assert!(
                    has_hud_label(&b.verts, "ИНВЕНТАРЬ (ЛКМ — ПОЛОЖИТЬ)"),
                    "{w}x{h}: missing inventory header"
                );
            }
            // Verify every one of the 36 inventory cells received draw geometry inside its rect.
            for (slot_idx, cell) in layout.inv_cell_rects.iter().enumerate() {
                let cx = cell.x + cell.w * 0.5;
                let cy = cell.y + cell.h * 0.5;
                assert!(
                    b.verts.iter().any(|v| (v.pos_px[0] - cx).abs() <= cell.w * 0.55
                        && (v.pos_px[1] - cy).abs() <= cell.h * 0.55),
                    "{w}x{h}: inventory cell {slot_idx} emitted no geometry"
                );
            }
        }

        // Hovering nested backpack (slot 12) and vanilla item (slot 15) must draw red border + tooltip.
        let layout = compute_backpack_layout(1280.0, 720.0, cap, true);
        for (slot_idx, expected_tip) in [
            (12usize, "НЕЛЬЗЯ: РЮКЗАК В РЮКЗАК"),
            (15usize, "ТОЛЬКО ПРЕДМЕТЫ SECTOR-0"),
        ] {
            let cell = layout.inv_cell_rects[slot_idx];
            let mut b = HudBatch::new();
            let st = ExtractedTacticalHud {
                gear_panel: GearPanelKind::Backpack,
                backpack: gp.backpack.clone(),
                backpack_inv_slots: inv_slots.clone(),
                gear_cursor_px: Some([cell.x + cell.w * 0.5, cell.y + cell.h * 0.5].into()),
                ..Default::default()
            };
            draw_tactical_hud_2d(&mut b, &st, 1280.0, 720.0, None, [0, 0, 0]);
            assert!(
                has_hud_label(&b.verts, expected_tip),
                "slot {slot_idx}: missing blocked hover tooltip `{expected_tip}`"
            );
            assert!(
                b.verts.iter().any(|v| v.color[0] > 0.90 && v.color[1] <= 0.40 && v.color[2] < 0.30 && v.color[3] > 0.5),
                "slot {slot_idx}: expected red danger highlight on hovered blocked cell"
            );
        }
    }

    #[test]
    fn plate_carrier_renders_red_zero_percent_broken_badge_when_dur_is_zero() {
        let gp = sample_qa_gear_preview();
        let mut gear = gp.gear.expect("sample gear preview must exist");
        gear.helmet_id = "helmet_6b47".to_owned();
        gear.helmet_dur_q = 0;
        gear.front_plate_id = "plate_ceramic_4".to_owned();
        gear.front_plate_dur_q = 0;
        for (w, h) in [(320.0, 240.0), (1280.0, 720.0)] {
            let mut b = HudBatch::new();
            let st = ExtractedTacticalHud {
                gear_panel: GearPanelKind::PlateCarrier,
                gear: Some(gear.clone()),
                ..Default::default()
            };
            draw_tactical_hud_2d(&mut b, &st, w, h, None, [0, 0, 0]);
            assert!(
                has_hud_label(&b.verts, "0% РАЗБИТО"),
                "{w}x{h}: broken worn armor must render `0% РАЗБИТО` badge"
            );
            assert!(
                b.verts
                    .iter()
                    .any(|v| v.color[0] > 0.90 && v.color[1] <= 0.40 && v.color[2] < 0.30 && v.color[3] > 0.5),
                "{w}x{h}: broken worn armor must render red danger vertices"
            );
            assert!(
                b.verts
                    .iter()
                    .all(|v| v.pos_px[0].is_finite() && v.pos_px[1].is_finite()),
                "{w}x{h}: non-finite vertices in plate carrier panel"
            );
        }
    }

    #[test]
    fn all_fiber_filaments_snapped_and_spot_feedback_render() {
        let fil_ok = FiberFilamentSyncMsg {
            uav_id: 10,
            snapped: false,
            total_length_m: 120.0,
            nodes: vec![[-0.3, 0.1, 0.5], [0.0, 0.2, 0.5], [0.25, 0.15, 0.5]],
        };
        let fil_snap = FiberFilamentSyncMsg {
            uav_id: 11,
            snapped: true,
            total_length_m: 180.0,
            nodes: vec![[-0.2, -0.1, 0.5], [0.1, -0.15, 0.5], [0.3, -0.05, 0.5]],
        };

        let mut b_one = HudBatch::new();
        let st_one = ExtractedTacticalHud {
            uav_fiber_filaments: vec![fil_ok.clone()],
            ..Default::default()
        };
        assert!(st_one.has_any_overlay());
        draw_tactical_hud_2d(&mut b_one, &st_one, 1280.0, 720.0, Some(Mat4::IDENTITY), [0; 3]);
        assert!(!b_one.verts.is_empty());

        let mut b_both = HudBatch::new();
        let st_both = ExtractedTacticalHud {
            uav_fiber_filaments: vec![fil_ok, fil_snap.clone()],
            ..Default::default()
        };
        draw_tactical_hud_2d(&mut b_both, &st_both, 1280.0, 720.0, Some(Mat4::IDENTITY), [0; 3]);
        assert!(
            b_both.verts.len() > b_one.verts.len(),
            "all active fiber filaments must render, not just the first one"
        );
        assert!(
            has_hud_label(&b_both.verts, "ОБРЫВ"),
            "snapped filament must render `ОБРЫВ` warning badge"
        );

        // Live UAV feed for a snapped fiber drone must also show the top-center `ОБРЫВ ОПТОВОЛОКНА` alert.
        let (mut uav, mut tel) = sample_qa_uav_preview("fpv_quad_10", false, 0.9);
        uav.uav_id = 11;
        tel.uav_id = 11;
        let mut b_uav = HudBatch::new();
        let st_uav = ExtractedTacticalHud {
            uav_live: Some(uav),
            uav_telemetry: Some(tel),
            uav_fiber_filaments: vec![fil_snap],
            spot_feedback: Some((
                SpotFeedbackMsg {
                    hit: true,
                    cooldown_s: 0.0,
                    target_id: Some(7),
                    target_pos: None,
                },
                2.5,
            )),
            ..Default::default()
        };
        draw_tactical_hud_2d(&mut b_uav, &st_uav, 1280.0, 720.0, Some(Mat4::IDENTITY), [0; 3]);
        assert!(has_hud_label(&b_uav.verts, "ОБРЫВ ОПТОВОЛОКНА"));
        assert!(has_hud_label(&b_uav.verts, "ЦЕЛЬ ОБНАРУЖЕНА"));

        // Spot feedback banners (hit / cooldown / miss) on main HUD.
        for (fb, expected) in [
            (
                SpotFeedbackMsg {
                    hit: true,
                    cooldown_s: 0.0,
                    target_id: Some(1),
                    target_pos: None,
                },
                "ЦЕЛЬ ОБНАРУЖЕНА",
            ),
            (
                SpotFeedbackMsg {
                    hit: false,
                    cooldown_s: 2.5,
                    target_id: None,
                    target_pos: None,
                },
                "РАЗВЕДКА: КД 2.5С",
            ),
            (
                SpotFeedbackMsg {
                    hit: false,
                    cooldown_s: 0.0,
                    target_id: None,
                    target_pos: None,
                },
                "ЦЕЛЬ НЕ ОБНАРУЖЕНА",
            ),
        ] {
            let mut b_sp = HudBatch::new();
            let st_sp = ExtractedTacticalHud {
                spot_feedback: Some((fb, 2.0)),
                ..Default::default()
            };
            assert!(st_sp.has_any_overlay());
            draw_tactical_hud_2d(&mut b_sp, &st_sp, 1280.0, 720.0, None, [0; 3]);
            assert!(
                has_hud_label(&b_sp.verts, expected),
                "expected spot feedback label `{expected}`"
            );
            assert!(b_sp.verts.iter().all(|v| v.pos_px[0].is_finite()
                && v.pos_px[1].is_finite()
                && (0.0..=1280.0).contains(&v.pos_px[0])
                && (0.0..=720.0).contains(&v.pos_px[1])));
        }
    }

    #[test]
    fn artillery_convergence_formula_maps_bloom_range_accurately() {
        assert!((arty_convergence_frac(4.5) - 0.0).abs() < 1e-6);
        assert!((arty_convergence_frac(2.75) - 0.5).abs() < 1e-6);
        assert!((arty_convergence_frac(1.0) - 1.0).abs() < 1e-6);
        assert!((arty_convergence_frac(6.0) - 0.0).abs() < 1e-6);
        assert!((arty_convergence_frac(0.5) - 1.0).abs() < 1e-6);
        assert!((arty_convergence_frac(f32::NAN) - 0.0).abs() < 1e-6);

        let base = sample_qa_artillery_preview().solution.expect("qa solution");
        for (bloom, expected_pct) in [(4.5_f32, "0%"), (2.75_f32, "50%"), (1.0_f32, "100%")] {
            let mut sol = base.clone();
            sol.aim_bloom = bloom;
            let st = ExtractedTacticalHud {
                arty_open: true,
                arty_altitude_m: 80.0,
                arty_solution: Some(sol),
                ..Default::default()
            };
            let mut b = HudBatch::new();
            draw_tactical_hud_2d(&mut b, &st, 1280.0, 720.0, None, [0; 3]);
            assert!(
                has_hud_label(&b.verts, expected_pct),
                "aim_bloom={bloom} must render `{expected_pct}` convergence"
            );
        }
    }

    #[test]
    fn artillery_cep_does_not_double_multiply_aim_bloom() {
        assert_eq!(arty_cep_radii_m(12.0, 24.0), (12.0, 24.0));

        // Linear top-down projection: world (x, _, z) -> ndc (0.01*x, 0.01*z), w = 1.0.
        let clip_from_rel = Mat4::from_cols(
            glam::Vec4::new(0.01, 0.0, 0.0, 0.0),
            glam::Vec4::ZERO,
            glam::Vec4::new(0.0, 0.01, 0.0, 0.0),
            glam::Vec4::W,
        );
        let make_span = |disp_lat_m: f32, disp_long_m: f32, aim_bloom: f32| -> (f32, f32) {
            let mut sol = sample_qa_artillery_preview().solution.expect("qa solution");
            sol.vehicle_id = 77;
            sol.feasible = true;
            sol.target_yaw_rad = 0.0;
            sol.disp_lat_m = disp_lat_m;
            sol.disp_long_m = disp_long_m;
            sol.aim_bloom = aim_bloom;
            let mut st = ExtractedTacticalHud {
                arty_open: true,
                arty_altitude_m: 80.0,
                arty_target_world: [0.0, 0.0, 0.0],
                arty_target_a: Some([0.0, 0.0, 0.0]),
                arty_solution: Some(sol),
                ..Default::default()
            };
            st.arty_caps.own_pos = [0.0, 0.0, -50.0];
            let mut b = HudBatch::new();
            draw_tactical_hud_2d(&mut b, &st, 1280.0, 720.0, Some(clip_from_rel), [0; 3]);
            let accent = arty_c2_theme(false).accent;
            let mut min_x = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            for v in &b.verts {
                // Match the CEP ellipse foreground stroke alpha (0.94).
                if v.mode == 0.0
                    && (v.color[0] - accent[0]).abs() < 1e-3
                    && (v.color[1] - accent[1]).abs() < 1e-3
                    && (v.color[2] - accent[2]).abs() < 1e-3
                    && (v.color[3] - 0.94).abs() < 1e-3
                {
                    min_x = min_x.min(v.pos_px[0]);
                    max_x = max_x.max(v.pos_px[0]);
                    min_y = min_y.min(v.pos_px[1]);
                    max_y = max_y.max(v.pos_px[1]);
                }
            }
            assert!(min_x.is_finite() && max_x > min_x, "CEP ellipse emitted no stroke verts");
            (max_x - min_x, max_y - min_y)
        };

        let (w_bloom_1, h_bloom_1) = make_span(10.0, 20.0, 1.0);
        let (w_bloom_45, h_bloom_45) = make_span(10.0, 20.0, 4.5);
        assert!(
            (w_bloom_1 - w_bloom_45).abs() < 0.05 && (h_bloom_1 - h_bloom_45).abs() < 0.05,
            "CEP ellipse must NOT re-multiply by aim_bloom: bloom=1 -> ({w_bloom_1:.2}, {h_bloom_1:.2}) vs bloom=4.5 -> ({w_bloom_45:.2}, {h_bloom_45:.2})"
        );
        // Expected width for disp_lat=10m: 2 * 10 * 0.005 * 1280 = 128 px (+ ~3px stroke width).
        assert!(
            (w_bloom_1 - 131.0).abs() < 6.0 && (h_bloom_1 - 147.0).abs() < 6.0,
            "unexpected CEP pixel span ({w_bloom_1:.2}, {h_bloom_1:.2})"
        );
    }

    #[test]
    fn artillery_solution_smoother_is_dt_independent_wraps_yaw_and_predicts_without_overshoot() {
        let mut sol = sample_qa_artillery_preview().solution.expect("qa solution");
        sol.vehicle_id = 42;
        sol.disp_lat_m = 10.0;
        sol.disp_long_m = 20.0;
        sol.target_yaw_rad = 3.05;
        sol.aim_bloom = 1.0;

        // 1. dt-independence + shortest-arc yaw wrap across ±PI.
        let mut single = ArtySolutionSmoother::default();
        let mut multi = ArtySolutionSmoother::default();
        let _ = single.step(Some(&sol), [0.0, 64.0, 0.0], 0.016, 2.0, true);
        let _ = multi.step(Some(&sol), [0.0, 64.0, 0.0], 0.016, 2.0, true);

        sol.disp_lat_m = 30.0;
        sol.disp_long_m = 50.0;
        sol.target_yaw_rad = -3.05;
        let out_single = single
            .step(Some(&sol), [0.0, 64.0, 0.0], 0.1, 2.0, true)
            .expect("smoothed");
        let mut out_multi = out_single;
        for _ in 0..6 {
            out_multi = multi
                .step(Some(&sol), [0.0, 64.0, 0.0], 0.1 / 6.0, 2.0, true)
                .expect("smoothed");
        }
        assert!((out_single.disp_lat_m - out_multi.disp_lat_m).abs() < 1e-3);
        assert!((out_single.disp_long_m - out_multi.disp_long_m).abs() < 1e-3);
        assert!(wrap_angle_pi(out_single.target_yaw_rad - out_multi.target_yaw_rad).abs() < 1e-3);
        assert!(
            out_single.target_yaw_rad.abs() > 3.0,
            "yaw must wrap across ±PI, got {}",
            out_single.target_yaw_rad
        );

        // 2. Local convergence prediction gently shrinks bloom toward 1.0 without overshooting below 1.0.
        let mut conv = ArtySolutionSmoother::default();
        sol.aim_bloom = 3.0;
        sol.disp_lat_m = 30.0;
        sol.disp_long_m = 60.0;
        let first = conv
            .step(Some(&sol), [10.0, 64.0, -20.0], 1.0 / 60.0, 2.0, true)
            .expect("first");
        assert!((first.aim_bloom - 3.0).abs() < 1e-5);
        let mut prev = first.aim_bloom;
        for _ in 0..10 {
            let cur = conv
                .step(Some(&sol), [10.0, 64.0, -20.0], 1.0 / 60.0, 2.0, true)
                .expect("step");
            assert!(cur.aim_bloom <= prev + 1e-5 && cur.aim_bloom >= 1.0);
            prev = cur.aim_bloom;
        }
        assert!(prev < 3.0, "stationary aligned aim_bloom must smoothly converge locally");

        // Even near 1.0, local convergence prediction never overshoots below 1.0.
        sol.aim_bloom = 1.05;
        let _ = conv.step(Some(&sol), [10.0, 64.0, -20.0], 1.0 / 60.0, 2.0, true);
        for _ in 0..30 {
            let cur = conv
                .step(Some(&sol), [10.0, 64.0, -20.0], 1.0 / 60.0, 2.0, true)
                .expect("clamp");
            assert!(cur.aim_bloom >= 1.0 - 1e-5);
        }
    }
}
