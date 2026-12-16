use bevy::math::Vec2;
use glam::{Mat4, Vec3};
use sector0_data::vehicle::MlrsFireMode;
use sector0_protocol::messages::{
    BackpackContentsSyncMsg, FpvLinkTelemetryMsg, GEAR_FLAG_NVG_ACTIVE, IndirectSolutionMsg,
    MagPackSessionSyncMsg, PlayerGearSyncMsg, RadioSpectrumSnapshotMsg, TacticalMapSnapshotMsg,
    UavLauncherStateMsg, UavWaypointEntry,
};

use crate::protocol_bridge::{ClientUavRecord, DecodedSatTile};
use crate::render::hud_2d::HudBatch;
use crate::tactical::artillery::{
    ArtyCapabilities, artillery_disabled_reason, build_artillery_bar_buttons,
    build_artillery_top_chips, sample_ballistic_arc,
};
use crate::tactical::gear_ui::{
    CUSTOMIZE_FOOTER_RU, CustomizeSlotOption, GearPanelKind, attachment_name_ru,
    compute_customize_card_layout, customize_empty_label_ru, customize_slot_name_ru,
    live_customize_hud_snapshot,
};
use crate::tactical::radio_ew::ew_mode_label;
use crate::tactical::uav::{
    AimedLandedUavCallout, AimedLauncherCallout, UavCameraKind, UavProfile, UavSelectorEntry,
    UavTabletSelection, build_uav_tablet_layout, detect_sharp_turn_indices, launcher_can_pack_up,
    live_launcher_crosshair_hint, uav_launch_disabled_reason, uav_tablet_metrics,
    uav_tablet_visible_counts,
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
#[derive(Clone, Debug, Default)]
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
    pub uav_fiber_nodes: Vec<[f32; 3]>,
    // Artillery tactical map.
    pub arty_open: bool,
    pub arty_caps: ArtyCapabilities,
    pub arty_theme_ru: bool,
    pub arty_trajectory_view: bool,
    pub arty_center_x: f64,
    pub arty_center_z: f64,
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
    pub gear: Option<PlayerGearSyncMsg>,
    pub backpack: Option<BackpackContentsSyncMsg>,
    pub mag_pack: Option<MagPackSessionSyncMsg>,
    pub active_weapon_attachments: [String; 5],
    pub weapon_customize_options: Vec<CustomizeSlotOption>,
    pub weapon_customize_active_idx: usize,
    pub weapon_customize_slot_anchors: [Option<[f32; 2]>; 5],
    pub weapon_customize_mag_rounds: u8,
    pub weapon_customize_mag_cap: u8,
}

impl ExtractedTacticalHud {
    #[must_use]
    pub fn has_any_overlay(&self) -> bool {
        self.uav_live.is_some()
            || self.uav_impact_static
            || self.uav_tablet_open
            || self.uav_launcher_crosshair_hint.is_some()
            || (!self.uav_all_launchers.is_empty() && live_launcher_crosshair_hint().is_some())
            || !self.uav_fiber_nodes.is_empty()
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

    // Translucent 3D-projected fiber-optic filament polyline (visible both in-world and in UAV feed).
    if let Some(m) = clip_from_rel
        && t.uav_fiber_nodes.len() >= 2
    {
        let mut prev: Option<(f32, f32)> = None;
        for pt in &t.uav_fiber_nodes {
            let rel = Vec3::new(
                (f64::from(pt[0]) - f64::from(cam_sec[0]) * 16.0) as f32,
                (f64::from(pt[1]) - f64::from(cam_sec[1]) * 16.0) as f32,
                (f64::from(pt[2]) - f64::from(cam_sec[2]) * 16.0) as f32,
            );
            let cur = project_relative_to_screen(rel, m, w, h);
            if let (Some((x0, y0)), Some((x1, y1))) = (prev, cur) {
                b.line(x0, y0, x1, y1, 1.3, [0.85, 0.96, 1.0, 0.42]);
            }
            prev = cur;
        }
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
    if !t.radio_panel_open
        && !t.ew_panel_open
        && t.gear_panel == GearPanelKind::None
        && t.bench.is_none()
    {
        let launcher_hint = t.uav_launcher_crosshair_hint.or_else(|| {
            (!t.uav_all_launchers.is_empty())
                .then(live_launcher_crosshair_hint)
                .flatten()
        });
        if let Some(hint) = launcher_hint {
            draw_launcher_crosshair_hint(b, w, h, hint);
        }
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

// Conserve the real hit boxes. Split captions at a word boundary before
// resorting to a font smaller than the native 5x7 bitmap.
fn map_caption(b: &mut HudBatch, rect: UiRect, label: &str, preferred: f32, color: [f32; 4]) {
    let cx = rect.x + rect.w * 0.5;
    let cy = rect.y + rect.h * 0.5;
    let scale = fitted_font(label, preferred, rect.w);
    if scale >= 1.0 {
        b.text_centered(cx, cy - 3.5 * scale, scale, label, color);
        return;
    }
    let len = label.chars().count();
    let split = label
        .char_indices()
        .enumerate()
        .filter(|(_, (_, ch))| *ch == ' ')
        .min_by_key(|(i, _)| i.abs_diff(len / 2))
        .map(|(_, (i, _))| i)
        .or_else(|| label.char_indices().nth(len.div_ceil(2)).map(|(i, _)| i));
    if let Some((a, z)) = split.and_then(|idx| label.split_at_checked(idx)) {
        let rows = [a.trim_end(), z.trim_start()];
        let scale = rows.iter().fold(preferred.min(rect.h / 17.), |s, row| {
            fitted_font(row, s, rect.w)
        });
        for (text, offset) in rows.into_iter().zip([-8., 1.]) {
            b.text_centered(cx, cy + offset * scale, scale, text, color);
        }
    } else {
        b.text_centered(cx, cy - 3.5 * scale, scale, label, color);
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

fn draw_launcher_crosshair_hint(b: &mut HudBatch, w: f32, h: f32, hint: &str) {
    let scale = (h / 720.0).clamp(1.0, 1.5);
    let font_s = fitted_font(hint, 1.35 * scale, (w - 48.0).max(60.0));
    let pw = (hint.chars().count() as f32 * 6.0 * font_s + 24.0 * scale).min((w - 24.0).max(60.0));
    let ph = (26.0 * scale).round();
    let x = ((w - pw) * 0.5).clamp(8.0, (w - pw - 8.0).max(8.0));
    let y = (h * 0.5 + 34.0 * scale).clamp(8.0, (h - ph - 8.0).max(8.0));
    b.chamfered_panel(
        x,
        y,
        pw,
        ph,
        (4.0 * scale).round(),
        TAC_OLIVE_DARK,
        TAC_GREEN_BORDER,
        1.4,
    );
    b.text_centered(
        x + pw * 0.5,
        y + (ph - 7.0 * font_s) * 0.5,
        font_s,
        hint,
        TAC_CREAM,
    );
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

/// Variant-2 Artillery Tactical Map (`M`): Free overhead 3D world map, top olive vehicle/mode header,
/// projected ballistic arc + CEP + recon blips + HIMARS/Grad patterns, compact bottom olive control bar.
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
    let cx = w * 0.5;
    let cy = h * 0.5;

    // 1. 3D-projected recon markers & laser spots directly over the free map!
    if let Some(ref snap) = t.arty_snapshot {
        draw_recon_blips_3d(b, snap, clip_from_rel, cam_sec, w, h, 14.0);
    }

    // 2. Own vehicle marker on map.
    if let Some((vx, vy)) = project_world_pt(caps.own_pos, clip_from_rel, cam_sec, w, h) {
        draw_corner_bracket(b, vx, vy, 14.0, 5.5, 2.0, TAC_OLIVE_SEL_BORDER);
        let tag = match caps.mlrs_mode {
            MlrsFireMode::None => "САУ",
            _ => "РСЗО",
        };
        b.text_centered(vx, vy + 18.0, 1.2, tag, TAC_CREAM);
    }

    // 3. Ballistic trajectory arc (3D parabolic curve + ground reference dashed line).
    let feasible = sol_ref.is_none_or(|s| s.feasible);
    let ret_col = if feasible {
        TAC_AMBER_BORDER
    } else {
        TAC_DANGER_BORDER
    };
    let aim_target = t.arty_target_a.unwrap_or(t.arty_target_world);
    let apex_opt = sol_ref.map(|s| f64::from(s.apex_y));
    let arc_pts = sample_ballistic_arc(caps.own_pos, aim_target, apex_opt, t.arty_arc == 1, 28);
    if let (Some((gx, gy)), Some((tx, ty))) = (
        project_world_pt(caps.own_pos, clip_from_rel, cam_sec, w, h),
        project_world_pt(aim_target, clip_from_rel, cam_sec, w, h),
    ) {
        draw_dashed_line(b, gx, gy, tx, ty, 8.0, 6.0, 1.5, [0.85, 0.90, 0.72, 0.45]);
    }
    for seg in arc_pts.windows(2) {
        if let (Some((x0, y0)), Some((x1, y1))) = (
            project_world_pt(seg[0], clip_from_rel, cam_sec, w, h),
            project_world_pt(seg[1], clip_from_rel, cam_sec, w, h),
        ) {
            b.line(
                x0,
                y0,
                x1,
                y1,
                2.2,
                [ret_col[0], ret_col[1], ret_col[2], 0.88],
            );
        }
    }

    // 4. World-projected CEP dispersion ellipse (scaled by live aim_bloom!).
    let (disp_lat, disp_long, yaw_rad, obstacle) = if let Some(sol) = sol_ref {
        let bloom_mult = 1.0 + sol.aim_bloom.clamp(0.0, 2.5);
        (
            f64::from((sol.disp_lat_m * bloom_mult).clamp(3.0, 95.0)),
            f64::from((sol.disp_long_m * bloom_mult).clamp(4.0, 140.0)),
            f64::from(sol.target_yaw_rad),
            sol.obstacle_hit,
        )
    } else {
        (10.0, 16.0, 0.0, None)
    };
    let segs = 40usize;
    let cyaw = yaw_rad.cos();
    let syaw = yaw_rad.sin();
    let mut projected_any_cep = false;
    for i in 0..segs {
        let a0 = (i as f64 / segs as f64) * std::f64::consts::TAU;
        let a1 = ((i + 1) as f64 / segs as f64) * std::f64::consts::TAU;
        let lx0 = a0.cos() * disp_lat;
        let lz0 = a0.sin() * disp_long;
        let lx1 = a1.cos() * disp_lat;
        let lz1 = a1.sin() * disp_long;
        let p0 = [
            aim_target[0] + lx0 * cyaw - lz0 * syaw,
            aim_target[1] + 0.4,
            aim_target[2] + lx0 * syaw + lz0 * cyaw,
        ];
        let p1 = [
            aim_target[0] + lx1 * cyaw - lz1 * syaw,
            aim_target[1] + 0.4,
            aim_target[2] + lx1 * syaw + lz1 * cyaw,
        ];
        if let (Some((x0, y0)), Some((x1, y1))) = (
            project_world_pt(p0, clip_from_rel, cam_sec, w, h),
            project_world_pt(p1, clip_from_rel, cam_sec, w, h),
        ) {
            projected_any_cep = true;
            if i % 2 == 0 {
                b.line(
                    x0,
                    y0,
                    x1,
                    y1,
                    2.0,
                    [ret_col[0], ret_col[1], ret_col[2], 0.90],
                );
            }
        }
    }
    let (rx, ry) = project_world_pt(aim_target, clip_from_rel, cam_sec, w, h).unwrap_or((cx, cy));
    if !projected_any_cep {
        b.arc(rx, ry, 28.0, 0.0, 360.0, 32, 2.0, ret_col);
    }

    // Target crosshair + live distance / TOF / readiness pill.
    draw_corner_bracket(b, rx, ry, 13.0, 5.0, 2.2, ret_col);
    b.line(rx - 7.0, ry, rx + 7.0, ry, 1.6, ret_col);
    b.line(rx, ry - 7.0, rx, ry + 7.0, 1.6, ret_col);
    let dist_m = (aim_target[0] - caps.own_pos[0]).hypot(aim_target[2] - caps.own_pos[2]);
    let conv_pct = sol_ref
        .map(|s| ((1.0 - s.aim_bloom.clamp(0.0, 1.0)) * 100.0).round() as u32)
        .unwrap_or(100);
    let state_word = if sol_ref.is_none() {
        "—"
    } else if !feasible {
        "НЕТ РЕШ."
    } else if caps.reload_progress < 0.99 && caps.mlrs_mode == MlrsFireMode::None {
        "ПЕРЕЗАР."
    } else if conv_pct < 92 {
        "СВЕДЕНИЕ"
    } else {
        "ГОТОВ"
    };
    let ret_tag = if let Some(sol) = sol_ref {
        format!("{dist_m:.0}М  {:.1}С  {state_word}", sol.flight_time_s)
    } else {
        format!("{dist_m:.0}М  {state_word}")
    };

    // 5. Platform-specific pattern overlays: Grad Area circle, Grad Line A->B, HIMARS numbered pins!
    if caps.mlrs_mode == MlrsFireMode::AreaCreepingSalvo {
        if t.arty_fire_mode == 2 {
            // Grad Area circle (`zone_radius_m`).
            let r = f64::from(t.arty_zone_radius_m);
            for i in 0..36usize {
                let a0 = (i as f64 / 36.0) * std::f64::consts::TAU;
                let a1 = ((i + 1) as f64 / 36.0) * std::f64::consts::TAU;
                let p0 = [
                    aim_target[0] + a0.cos() * r,
                    aim_target[1] + 0.5,
                    aim_target[2] + a0.sin() * r,
                ];
                let p1 = [
                    aim_target[0] + a1.cos() * r,
                    aim_target[1] + 0.5,
                    aim_target[2] + a1.sin() * r,
                ];
                if let (Some((x0, y0)), Some((x1, y1))) = (
                    project_world_pt(p0, clip_from_rel, cam_sec, w, h),
                    project_world_pt(p1, clip_from_rel, cam_sec, w, h),
                ) {
                    b.line(x0, y0, x1, y1, 1.8, [0.95, 0.78, 0.28, 0.72]);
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
                draw_dashed_line(b, ax, ay, bx, by, 10.0, 6.0, 2.6, TAC_AMBER_BORDER);
                b.chamfered_panel(
                    ax - 12.0,
                    ay - 26.0,
                    24.0,
                    18.0,
                    3.0,
                    TAC_AMBER_BG,
                    TAC_AMBER_BORDER,
                    1.2,
                );
                b.text_centered(ax, ay - 21.0, 1.2, "А", TAC_DARK_TEXT);
                b.chamfered_panel(
                    bx - 12.0,
                    by - 26.0,
                    24.0,
                    18.0,
                    3.0,
                    TAC_AMBER_BG,
                    TAC_AMBER_BORDER,
                    1.2,
                );
                b.text_centered(bx, by - 21.0, 1.2, "Б", TAC_DARK_TEXT);
            }
        }
    } else if caps.mlrs_mode == MlrsFireMode::MultiTargetGmlrs {
        let mut pins = Vec::new();
        if let Some(a) = t.arty_target_a {
            pins.push(a);
            pins.extend_from_slice(&t.arty_extra_targets);
        }
        for (i, pt) in pins.iter().enumerate() {
            if let Some((px, py)) = project_world_pt(*pt, clip_from_rel, cam_sec, w, h) {
                draw_corner_bracket(b, px, py, 10.0, 4.0, 1.8, TAC_AMBER_BORDER);
                let tag = format!("#{}", i + 1);
                b.chamfered_panel(
                    px - 14.0,
                    py - 26.0,
                    28.0,
                    18.0,
                    3.0,
                    TAC_OLIVE_SEL_BG,
                    TAC_AMBER_BORDER,
                    1.2,
                );
                b.text_centered(px, py - 21.0, 1.2, &tag, TAC_CREAM);
            }
        }
    }

    // Crest obstacle warning marker.
    if let Some(obs) = obstacle {
        let (ox_px, oy_px) =
            project_world_pt(obs, clip_from_rel, cam_sec, w, h).unwrap_or((rx, ry - 40.0));
        b.line(
            ox_px - 10.0,
            oy_px - 10.0,
            ox_px + 10.0,
            oy_px + 10.0,
            2.4,
            TAC_DANGER_BORDER,
        );
        b.line(
            ox_px + 10.0,
            oy_px - 10.0,
            ox_px - 10.0,
            oy_px + 10.0,
            2.4,
            TAC_DANGER_BORDER,
        );
        b.text_centered(
            ox_px,
            oy_px - 24.0,
            1.3,
            "ПЕРЕКРЫТО РЕЛЬЕФОМ",
            TAC_DANGER_BORDER,
        );
    }

    // 6. Top olive header bar + platform-gated mode chips (Variant 2 top bar!).
    let hdr_txt = format!(
        "{}  -  {} ШТ  -  {}  -  H {:.0}М",
        caps.display_name, caps.ammo_remaining, caps.shell_name, t.arty_altitude_m
    );
    let hdr_w = (hdr_txt.chars().count() as f32 * 8.8 + 36.0)
        .max(360.0)
        .min((w - 24.0).max(1.0));
    let mut backing = TAC_OLIVE_BG;
    backing[3] = 1.;
    b.chamfered_panel(
        (w - hdr_w) * 0.5,
        10.0,
        hdr_w,
        30.0,
        6.0,
        backing,
        TAC_OLIVE_BORDER,
        1.5,
    );
    let title_w = hdr_w - 16.;
    map_caption(
        b,
        UiRect::new(cx - title_w * 0.5, 10., title_w, 30.),
        &hdr_txt,
        1.35,
        TAC_CREAM,
    );

    let top_chips = build_artillery_top_chips(w, caps, t.arty_fire_mode);
    for chip in &top_chips {
        let hovered = t.arty_cursor_px.is_some_and(|p| chip.rect.contains(p));
        draw_tactical_button(b, chip.rect, &chip.label, "", chip.style, hovered);
    }

    // 7. Compact Variant-2 bottom olive bar + disabled reason banner directly above it!
    let target_count = usize::from(t.arty_target_a.is_some()) + t.arty_extra_targets.len();
    let (bar_rect, bar_btns) = build_artillery_bar_buttons(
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
        target_count,
        t.arty_target_a.is_some(),
        t.arty_target_b.is_some(),
        sol_ref,
    );

    // Keep the caption in the map area, clear of the header and status banner.
    let header_end = top_chips
        .iter()
        .map(|chip| chip.rect.y + chip.rect.h)
        .fold(40., f32::max);
    let banner_top = bar_rect.y - 28.;
    let tag_w = ret_tag.chars().count() as f32 * 7.8 + 16.;
    let tag_y = if ry + 44. <= banner_top {
        ry + 20.
    } else {
        ry - 40.
    };
    if tag_y >= header_end + 4.
        && tag_y + 24. <= banner_top
        && (0.0..=w).contains(&rx)
        && tag_w + 8. <= w
    {
        let tag_x = (rx - tag_w * 0.5).clamp(4., w - tag_w - 4.);
        b.chamfered_panel(tag_x, tag_y, tag_w, 20., 4., TAC_OLIVE_DARK, ret_col, 1.2);
        b.text_centered(tag_x + tag_w * 0.5, tag_y + 5., 1.15, &ret_tag, TAC_CREAM);
    }

    if let Some(reason) = artillery_disabled_reason(
        caps,
        t.arty_fire_mode,
        t.arty_target_a.is_some(),
        t.arty_target_b.is_some(),
        sol_ref,
    ) {
        let rw = (reason.chars().count() as f32 * 8.2 + 28.0)
            .max(220.0)
            .min(bar_rect.w);
        let rx0 = (w - rw) * 0.5;
        let ry0 = banner_top;
        b.chamfered_panel(
            rx0,
            ry0,
            rw,
            22.0,
            4.0,
            TAC_DANGER_BG,
            TAC_DANGER_BORDER,
            1.3,
        );
        let scale = fitted_font(reason, 1.15, rw - 12.);
        b.text_centered(cx, ry0 + 11.0 - 3.5 * scale, scale, reason, TAC_CREAM);
    } else if let Some(sol) = sol_ref {
        let info = format!(
            "АЗМ {:.1}°  УГЛ {:.1}°  ПОЛЁТ {:.1}С  ВЕРШ. {:.0}М  РАСС. {:.0}X{:.0}М",
            sol.target_yaw_rad.to_degrees(),
            sol.target_pitch_rad.to_degrees(),
            sol.flight_time_s,
            sol.apex_y,
            sol.disp_long_m,
            sol.disp_lat_m
        );
        let iw = (info.chars().count() as f32 * 7.2 + 24.0).min(bar_rect.w);
        let iy = bar_rect.y - 26.0;
        b.chamfered_panel(
            (w - iw) * 0.5,
            iy,
            iw,
            20.0,
            4.0,
            TAC_OLIVE_DARK,
            TAC_OLIVE_BORDER,
            1.1,
        );
        let width = iw - 12.;
        map_caption(
            b,
            UiRect::new(cx - width * 0.5, iy, width, 20.),
            &info,
            1.05,
            TAC_CREAM_MUTED,
        );
    }

    b.chamfered_panel(
        bar_rect.x,
        bar_rect.y,
        bar_rect.w,
        bar_rect.h,
        7.0,
        TAC_OLIVE_BG,
        TAC_OLIVE_BORDER,
        1.6,
    );
    for btn in &bar_btns {
        let hovered = t.arty_cursor_px.is_some_and(|p| btn.rect.contains(p));
        let r = btn.rect;
        if fitted_font(&btn.label, 1., r.w - 6.) >= 1.
            && fitted_font(&btn.key_hint, 1., r.w - 4.) >= 1.
        {
            draw_tactical_button(b, r, &btn.label, &btn.key_hint, btn.style, hovered);
            continue;
        }
        draw_tactical_button(b, r, "", "", btn.style, hovered);
        let ink = if btn.style == UiBtnStyle::PrimaryAmber {
            TAC_DARK_TEXT
        } else {
            TAC_CREAM
        };
        let hint = btn.key_hint.as_str();
        let height = if hint.is_empty() { r.h } else { r.h - 10. };
        // A 6 px advance includes the final blank pixel. Leave one pixel
        // between the actual 5 px glyphs and each edge on compressed buttons.
        map_caption(
            b,
            UiRect::new(r.x + 1., r.y, r.w - 1., height),
            &btn.label,
            1.,
            ink,
        );
        if !hint.is_empty() {
            let hint = if hint == "ПРОБЕЛ" && r.w < 40. {
                "ПРБ"
            } else {
                hint
            };
            b.text_centered(
                (r.x + r.w * 0.5).round(),
                (r.y + r.h - 10.).round(),
                1.,
                hint,
                ink,
            );
        }
    }
}

fn draw_ew_jammer_panel(b: &mut HudBatch, t: &ExtractedTacticalHud, w: f32, h: f32) {
    let pw = 396.0_f32;
    let ph = 236.0_f32;
    let ox = (w - pw) * 0.5;
    let oy = super::radio_ew::radio_panel_top(h, ph);
    let accent = if t.ew_active {
        [1.0, 0.36, 0.20, 0.96]
    } else {
        [0.86, 0.78, 0.32, 0.94]
    };
    b.rect(ox, oy, pw, ph, [0.05, 0.05, 0.04, 0.90]);
    b.rect_outline(ox, oy, pw, ph, 1.8, accent);
    b.text(ox + 14.0, oy + 12.0, 1.7, "EW JAMMER DECK [F7 / ;]", accent);
    let tx_lbl = if t.ew_active { "TX ACTIVE" } else { "STANDBY" };
    b.text(
        ox + 14.0,
        oy + 38.0,
        1.9,
        &format!(
            "{:.2} MHZ  {}",
            t.ew_center_freq_khz as f32 / 1000.0,
            tx_lbl
        ),
        accent,
    );
    b.text(
        ox + 14.0,
        oy + 64.0,
        1.45,
        &format!(
            "MODE: {}  BW {} KHZ",
            ew_mode_label(t.ew_jam_mode),
            t.ew_bandwidth_khz
        ),
        [0.92, 0.92, 0.86, 0.92],
    );
    draw_spectrum_widget(
        b,
        ox + 14.0,
        oy + 90.0,
        pw - 28.0,
        96.0,
        t.radio_spectrum.as_ref(),
        t.ew_center_freq_khz,
        accent,
    );
    b.text_centered(
        ox + pw * 0.5,
        oy + ph - 24.0,
        1.35,
        "[L/R] FREQ  [TAB] MODE  [SPACE] TX  [ESC] CLOSE",
        [0.78, 0.80, 0.72, 0.88],
    );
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
    b.rect(x, y, w, h, [0.02, 0.03, 0.02, 0.94]);
    b.rect_outline(x, y, w, h, 1.0, [0.28, 0.38, 0.30, 0.80]);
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
                h - 4.0,
                [1.0, 0.22, 0.14, alpha],
            );
        }
        for pk in &s.peaks {
            let px = freq_to_x(pk.freq_khz);
            let ph = (f32::from(pk.strength_u8) / 255.0) * (h - 10.0);
            let pcol = if pk.kind == 2 {
                [0.35, 1.0, 0.55, 0.95]
            } else {
                [0.45, 0.80, 1.0, 0.85]
            };
            b.rect(px - 2.0, y + h - ph - 2.0, 4.0, ph, pcol);
        }
    }
    let tx = freq_to_x(tuned_khz);
    b.line(tx, y, tx, y + h, 1.8, accent);
    b.text(x + 4.0, y + 4.0, 1.1, "30M", [0.60, 0.70, 0.62, 0.80]);
    b.text(x + w - 34.0, y + 4.0, 1.1, "108M", [0.60, 0.70, 0.62, 0.80]);
}

fn draw_plate_carrier_panel(b: &mut HudBatch, t: &ExtractedTacticalHud, w: f32, h: f32) {
    let pw = 290.0_f32;
    let ph = 312.0_f32;
    let ox = w - pw - 20.0;
    let oy = (h - ph) * 0.5;
    let accent = [0.42, 0.88, 0.56, 0.94];
    b.rect(ox, oy, pw, ph, [0.03, 0.04, 0.04, 0.86]);
    b.rect_outline(ox, oy, pw, ph, 1.6, accent);
    b.text(ox + 12.0, oy + 12.0, 1.65, "СНАРЯЖЕНИЕ [G]", accent);

    let (rows, kg, nvg_on) = if let Some(ref g) = t.gear {
        (
            [
                ("ШЛЕМ", g.helmet_id.as_str(), g.helmet_dur_q),
                ("ЖИЛЕТ", g.vest_id.as_str(), g.vest_dur_q),
                ("ПЛИТА ПЕРЕД", g.front_plate_id.as_str(), g.front_plate_dur_q),
                ("ПЛИТА ЗАД", g.back_plate_id.as_str(), g.back_plate_dur_q),
                ("РЮКЗАК", g.backpack_id.as_str(), 255),
                (
                    "ПНВ",
                    if (g.gear_flags & GEAR_FLAG_NVG_ACTIVE) != 0 {
                        "ВКЛ"
                    } else {
                        "УБРАН"
                    },
                    255,
                ),
            ],
            f32::from(g.total_gear_kg_q) * 0.01,
            (g.gear_flags & GEAR_FLAG_NVG_ACTIVE) != 0,
        )
    } else {
        (
            [
                ("ШЛЕМ", "ПУСТО", 0),
                ("ЖИЛЕТ", "ПУСТО", 0),
                ("ПЛИТА ПЕРЕД", "ПУСТО", 0),
                ("ПЛИТА ЗАД", "ПУСТО", 0),
                ("РЮКЗАК", "ПУСТО", 0),
                ("ПНВ", "ВЫКЛ", 0),
            ],
            0.0,
            false,
        )
    };

    for (idx, (lbl, item, dur)) in rows.iter().enumerate() {
        let ry = oy + 40.0 + idx as f32 * 38.0;
        let sel = idx == t.gear_selected_row;
        b.rect(
            ox + 10.0,
            ry,
            pw - 20.0,
            32.0,
            if sel {
                [0.10, 0.22, 0.14, 0.90]
            } else {
                [0.06, 0.08, 0.07, 0.78]
            },
        );
        if sel {
            b.rect_outline(ox + 10.0, ry, pw - 20.0, 32.0, 1.2, accent);
        }
        let short_item = if item.is_empty() { "ПУСТО" } else { item };
        b.text(
            ox + 16.0,
            ry + 6.0,
            1.3,
            &format!("{lbl}: {}", short_item.to_ascii_uppercase()),
            [0.92, 0.96, 0.92, 0.95],
        );
        if *dur > 0 && idx < 4 {
            let frac = f32::from(*dur) / 255.0;
            let bar_w = (pw - 36.0) * frac;
            let bcol = if frac > 0.6 {
                [0.30, 0.90, 0.45, 0.90]
            } else if frac > 0.3 {
                [0.95, 0.74, 0.20, 0.92]
            } else {
                [0.96, 0.25, 0.20, 0.95]
            };
            b.rect(
                ox + 16.0,
                ry + 23.0,
                pw - 36.0,
                4.0,
                [0.12, 0.14, 0.13, 0.90],
            );
            b.rect(ox + 16.0, ry + 23.0, bar_w, 4.0, bcol);
        }
    }

    b.text(
        ox + 12.0,
        oy + ph - 38.0,
        1.45,
        &format!(
            "ВЕС: {:.1} КГ  ПНВ: {}",
            kg,
            if nvg_on { "ВКЛ" } else { "ВЫКЛ" }
        ),
        accent,
    );
    b.text(
        ox + 12.0,
        oy + ph - 20.0,
        1.05,
        "[ЛКМ] НАДЕТЬ  [ПКМ] СНЯТЬ  [B] РЮКЗАК",
        [0.70, 0.80, 0.74, 0.86],
    );
}

fn draw_backpack_panel(b: &mut HudBatch, t: &ExtractedTacticalHud, w: f32, _h: f32) {
    let cols = 6usize;
    let cell = 76.0_f32;
    let gap = 6.0_f32;
    let cap = t
        .backpack
        .as_ref()
        .map(|bp| usize::from(bp.capacity.clamp(6, 30)))
        .unwrap_or(18);
    let rows = cap.div_ceil(cols);
    let pw = cols as f32 * (cell + gap) + 24.0;
    let ph = rows as f32 * (38.0 + gap) + 64.0;
    let ox = (w - pw) * 0.5;
    let oy = 20.0;
    let accent = [0.46, 0.86, 0.64, 0.94];

    // Top-docked unblurred grid leaving lower viewport open.
    b.rect(ox, oy, pw, ph, [0.03, 0.04, 0.04, 0.86]);
    b.rect_outline(ox, oy, pw, ph, 1.6, accent);
    let title = t
        .backpack
        .as_ref()
        .map(|bp| {
            format!(
                "BACKPACK: {} ({:.1} KG)",
                bp.backpack_id.to_ascii_uppercase(),
                f32::from(bp.total_weight_kg_q) * 0.01
            )
        })
        .unwrap_or_else(|| "BACKPACK [B]".to_owned());
    b.text(ox + 12.0, oy + 10.0, 1.5, &title, accent);

    for slot in 0..cap {
        let r = slot / cols;
        let c = slot % cols;
        let sx = ox + 12.0 + c as f32 * (cell + gap);
        let sy = oy + 36.0 + r as f32 * (38.0 + gap);
        let sel = slot == t.gear_selected_bp_slot;
        b.rect(
            sx,
            sy,
            cell,
            38.0,
            if sel {
                [0.12, 0.24, 0.16, 0.92]
            } else {
                [0.06, 0.08, 0.07, 0.82]
            },
        );
        b.rect_outline(
            sx,
            sy,
            cell,
            38.0,
            1.1,
            if sel {
                accent
            } else {
                [0.24, 0.30, 0.26, 0.78]
            },
        );
        if let Some(entry) = t
            .backpack
            .as_ref()
            .and_then(|bp| bp.slots.iter().find(|s| usize::from(s.slot_index) == slot))
        {
            let short: String = entry.display_name.chars().take(9).collect();
            b.text(sx + 4.0, sy + 6.0, 1.15, &short, [0.92, 0.96, 0.92, 0.95]);
            b.text(
                sx + 4.0,
                sy + 22.0,
                1.15,
                &format!("X{}", entry.count),
                accent,
            );
        }
    }
    b.text_centered(
        ox + pw * 0.5,
        oy + ph - 18.0,
        1.2,
        "[LMB/ENT] TAKE  [RMB/SHF+ENT] DEPOSIT  [B/ESC] CLOSE",
        [0.72, 0.82, 0.76, 0.86],
    );
}

fn draw_attachment_tile_icon(
    b: &mut HudBatch,
    rect: UiRect,
    slot_kind: u8,
    item_id: &str,
    equipped: bool,
    mag_rounds: Option<u8>,
) {
    let cx = rect.x + rect.w * 0.5;
    let cy = rect.y + rect.h * 0.5;
    let s = (rect.w / 36.0).clamp(0.55, 1.6);
    let fg = if equipped {
        [0.96, 0.98, 1.0, 1.0]
    } else {
        [0.74, 0.81, 0.87, 0.94]
    };
    let dim = [0.46, 0.54, 0.61, 0.90];

    if item_id.is_empty() {
        // Crisp vector `∅` (detach / iron-sight symbol).
        let r = 8.5 * s;
        b.arc(cx, cy, r, 0.0, 360.0, 20, 1.8 * s, fg);
        b.line(cx - r * 0.82, cy + r * 0.82, cx + r * 0.82, cy - r * 0.82, 1.8 * s, fg);
        return;
    }

    match slot_kind {
        0 => {
            // Optic silhouette: 1x holo/red-dot vs magnified scope tube + zoom tag.
            let zoom_tag = if item_id.contains("8x") || item_id.contains("pm2") {
                Some("8X")
            } else if item_id.contains("4x") || item_id.contains("acog") || item_id.contains("pso1")
            {
                Some("4X")
            } else if item_id.contains("1p78") {
                Some("2.8X")
            } else {
                None
            };
            if let Some(tag) = zoom_tag {
                b.rect(cx - 12.0 * s, cy - 6.0 * s, 24.0 * s, 6.0 * s, fg);
                b.rect(cx - 14.0 * s, cy - 7.5 * s, 5.0 * s, 9.0 * s, dim);
                b.rect(cx + 8.0 * s, cy - 7.5 * s, 6.0 * s, 9.0 * s, dim);
                b.rect(cx - 2.0 * s, cy - 9.0 * s, 4.0 * s, 3.0 * s, fg);
                let ts = fitted_font(tag, (1.02 * s).max(1.0), (rect.w - 4.0).max(12.0));
                b.text_centered(cx, rect.y + rect.h - 7.0 * ts - 2.5 * s, ts, tag, fg);
            } else {
                // Compact 1x collimator hood + glowing reticle dot.
                b.rect_outline(cx - 9.0 * s, cy - 8.0 * s, 18.0 * s, 13.0 * s, 1.8 * s, fg);
                b.rect(cx - 10.0 * s, cy + 5.0 * s, 20.0 * s, 3.0 * s, dim);
                b.rect(cx - 1.8 * s, cy - 3.3 * s, 3.6 * s, 3.6 * s, [1.0, 0.24, 0.20, 0.98]);
            }
        }
        1 => {
            // Muzzle: elongated suppressor can vs slotted brake/flash hider.
            if item_id.contains("supp") || item_id.contains("rc2") {
                b.rect(cx - 13.0 * s, cy - 4.0 * s, 26.0 * s, 8.0 * s, fg);
                b.rect(cx - 13.0 * s, cy - 4.0 * s, 4.0 * s, 8.0 * s, dim);
                b.line(cx - 3.0 * s, cy - 4.0 * s, cx - 3.0 * s, cy + 4.0 * s, 1.3 * s, dim);
                b.line(cx + 5.0 * s, cy - 4.0 * s, cx + 5.0 * s, cy + 4.0 * s, 1.3 * s, dim);
            } else {
                b.rect(cx - 11.0 * s, cy - 4.5 * s, 22.0 * s, 9.0 * s, fg);
                for dx in [-4.5_f32, 0.5, 5.5] {
                    b.rect(cx + dx * s, cy - 3.0 * s, 2.5 * s, 6.0 * s, [0.08, 0.11, 0.14, 0.95]);
                }
            }
        }
        2 => {
            // Underbarrel: vertical vs angled foregrip.
            b.rect(cx - 11.0 * s, cy - 9.0 * s, 22.0 * s, 3.5 * s, dim);
            if item_id.contains("afg") || item_id.contains("angled") {
                b.line(cx - 8.0 * s, cy - 5.5 * s, cx + 6.0 * s, cy + 6.0 * s, 5.5 * s, fg);
                b.rect(cx + 3.0 * s, cy + 3.0 * s, 7.0 * s, 4.0 * s, fg);
            } else {
                b.rect(cx - 3.5 * s, cy - 5.5 * s, 7.0 * s, 16.0 * s, fg);
                b.rect(cx - 4.5 * s, cy + 8.5 * s, 9.0 * s, 2.5 * s, dim);
            }
        }
        3 => {
            // Tactical side: laser emitter box vs tactical flashlight.
            if item_id.contains("klesh") {
                b.rect(cx - 11.0 * s, cy - 4.5 * s, 18.0 * s, 9.0 * s, fg);
                b.rect(cx + 7.0 * s, cy - 6.0 * s, 4.5 * s, 12.0 * s, dim);
                b.rect(cx + 11.5 * s, cy - 4.0 * s, 2.5 * s, 8.0 * s, [1.0, 0.96, 0.78, 0.98]);
            } else {
                b.rect(cx - 11.0 * s, cy - 5.5 * s, 18.0 * s, 11.0 * s, fg);
                b.rect(cx - 8.0 * s, cy - 7.5 * s, 6.0 * s, 2.0 * s, dim);
                let beam_col = if item_id.contains("perst") {
                    [0.32, 0.98, 0.48, 0.98]
                } else {
                    [1.0, 0.28, 0.22, 0.98]
                };
                b.rect(cx + 7.0 * s, cy - 2.0 * s, 3.5 * s, 4.0 * s, beam_col);
                b.line(cx + 10.5 * s, cy, cx + 15.0 * s, cy, 1.6 * s, beam_col);
            }
        }
        _ => {
            // Magazine silhouette + live round-count badge in bottom-right corner.
            let wide = item_id.contains("_60");
            let mw = if wide { 13.0 * s } else { 9.5 * s };
            b.rect(cx - mw * 0.5, cy - 11.0 * s, mw, 18.0 * s, fg);
            b.rect(cx - mw * 0.5 + 1.5 * s, cy + 6.0 * s, mw, 4.0 * s, dim);
            b.line(
                cx - mw * 0.35,
                cy - 4.0 * s,
                cx + mw * 0.35,
                cy - 4.0 * s,
                1.2 * s,
                [0.10, 0.13, 0.16, 0.85],
            );
            if let Some(cnt) = mag_rounds {
                let badge = cnt.to_string();
                let bs = (1.05 * s).clamp(1.0, 1.45);
                let bw = badge.chars().count() as f32 * 6.0 * bs + 4.0 * s;
                let bh = 7.0 * bs + 3.0 * s;
                let bx = rect.x + rect.w - bw - 1.5;
                let by = rect.y + rect.h - bh - 1.5;
                b.rect(bx, by, bw, bh, [0.04, 0.06, 0.09, 0.90]);
                let bcol = if cnt > 0 {
                    [0.90, 0.96, 0.91, 1.0]
                } else {
                    [0.92, 0.38, 0.36, 1.0]
                };
                b.text(bx + 2.0 * s, by + 1.5 * s, bs, &badge, bcol);
            }
        }
    }
}

/// Diegetic 3D-anchored weapon customization card matching `WeaponCalloutRenderer.java`.
fn draw_weapon_customize_callout(b: &mut HudBatch, t: &ExtractedTacticalHud, w: f32, h: f32) {
    let (slot, options, active_idx, slot_anchors, cursor_px, mag_rounds, mag_cap, elapsed_s) =
        if !t.weapon_customize_options.is_empty() {
            (
                t.gear_customize_slot.min(4),
                t.weapon_customize_options.clone(),
                t.weapon_customize_active_idx,
                t.weapon_customize_slot_anchors,
                None,
                t.weapon_customize_mag_rounds,
                t.weapon_customize_mag_cap,
                0.0_f32,
            )
        } else {
            let snap = live_customize_hud_snapshot();
            if snap.active {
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
                let anchors = snap.slot_anchors.map(|opt| {
                    opt.and_then(|[ax, ay]| {
                        let px = ax * sx;
                        let py = ay * sy;
                        (px.is_finite() && py.is_finite()).then_some([px, py])
                    })
                });
                let cur = snap.cursor_px.and_then(|c| {
                    let px = c.x * sx;
                    let py = c.y * sy;
                    (px.is_finite() && py.is_finite()).then_some(Vec2::new(px, py))
                });
                (
                    snap.slot.min(4),
                    snap.options,
                    snap.active_idx,
                    anchors,
                    cur,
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
                (slot, opts, act, [None; 5], None, 0, 0, 0.0_f32)
            }
        };

    let active_idx = active_idx.min(options.len().saturating_sub(1));
    let active_opt = options.get(active_idx);
    let mut active_name = match active_opt {
        Some(opt) if !opt.item_id.is_empty() => opt.label_ru.clone(),
        _ => customize_empty_label_ru(slot).to_owned(),
    };
    if slot == 4 && active_opt.is_some_and(|o| !o.item_id.is_empty()) && mag_cap > 0 {
        active_name = format!("{active_name} ({mag_rounds}/{mag_cap})");
    }

    let card = compute_customize_card_layout(
        w,
        h,
        slot,
        &active_name,
        &options,
        active_idx,
        slot_anchors[usize::from(slot)],
    );
    let sc = card.scale;
    let pulse = if elapsed_s.is_finite() {
        0.5 + 0.5 * (elapsed_s * 5.2).sin()
    } else {
        0.5
    };

    // 1. Clickable 3D slot anchor markers directly on the held 3D firearm.
    let card_bg = [0.06, 0.08, 0.10, 0.88];
    let white = [1.0, 1.0, 1.0, 0.98];
    for (idx, anchor_opt) in slot_anchors.iter().enumerate() {
        let Some([nx, ny]) = *anchor_opt else {
            continue;
        };
        if !nx.is_finite() || !ny.is_finite() || nx < 4.0 || nx > w - 4.0 || ny < 4.0 || ny > h - 4.0
        {
            continue;
        }
        let selected = idx == usize::from(slot);
        let hovered = cursor_px
            .is_some_and(|cp| (cp.x - nx).hypot(cp.y - ny) <= 18.0 * sc);
        if selected {
            let r = 6.0 * sc;
            b.rect(nx - r, ny - r, r * 2.0, r * 2.0, [0.06, 0.09, 0.12, 0.86]);
            b.rect_outline(nx - r, ny - r, r * 2.0, r * 2.0, 1.5, white);
            let brk = (10.0 + 2.0 * pulse) * sc;
            draw_corner_bracket(b, nx, ny, brk, 4.5 * sc, 1.7, white);
            b.rect(nx - 2.0 * sc, ny - 2.0 * sc, 4.0 * sc, 4.0 * sc, white);
        } else {
            let r = if hovered { 5.5 * sc } else { 4.2 * sc };
            let col = if hovered {
                white
            } else {
                [0.64, 0.72, 0.78, 0.78]
            };
            b.rect(nx - r, ny - r, r * 2.0, r * 2.0, [0.05, 0.08, 0.10, 0.74]);
            b.rect_outline(nx - r, ny - r, r * 2.0, r * 2.0, 1.2, col);
            b.rect(nx - 1.3 * sc, ny - 1.3 * sc, 2.6 * sc, 2.6 * sc, col);
        }
    }

    // 2. Floating translucent dark-glass card + crisp 1.5 px white frame + bottom triangular pointer.
    let r = card.card_rect;
    let x0 = r.x;
    let y0 = r.y;
    let x1 = r.x + r.w;
    let y1 = r.y + r.h;
    let ph = card.pointer_h;
    let tri_half = (ph - 1.0).max(4.0);
    let tip_x = card.clamped_tip_x;
    let bw = 1.5;

    b.rect(x0, y0, r.w, r.h, card_bg);
    // Top, left, right white frame.
    b.rect(x0, y0, r.w, bw, white);
    b.rect(x0, y0, bw, r.h, white);
    b.rect(x1 - bw, y0, bw, r.h, white);
    // Bottom white frame split cleanly around the pointer base.
    let left_seg = (tip_x - tri_half - x0).max(0.0);
    if left_seg > 0.5 {
        b.rect(x0, y1 - bw, left_seg, bw, white);
    }
    let right_start = (tip_x + tri_half).min(x1);
    let right_seg = (x1 - right_start).max(0.0);
    if right_seg > 0.5 {
        b.rect(right_start, y1 - bw, right_seg, bw, white);
    }
    // Filled downward pointer triangle + crisp white diagonal sides.
    let steps = ph.ceil().max(1.0) as i32;
    for dy in 0..steps {
        let frac = 1.0 - (dy as f32 / ph.max(1.0));
        let half = (tri_half * frac).max(0.0);
        if half > 0.25 {
            b.rect(tip_x - half, y1 + dy as f32, half * 2.0, 1.2, card_bg);
        }
    }
    b.line(tip_x - tri_half, y1 - 0.5, tip_x, y1 + ph, bw, white);
    b.line(tip_x + tri_half, y1 - 0.5, tip_x, y1 + ph, bw, white);

    // 3. Header row: Russian slot name left + k/N counter right.
    let inner_w = (r.w - card.pad_x * 2.0).max(24.0);
    let slot_title = customize_slot_name_ru(slot);
    let counter = format!("{}/{}", active_idx + 1, options.len().max(1));
    let cnt_w = counter.chars().count() as f32 * 6.0 * card.font_hdr;
    let hdr_s = fitted_font(slot_title, card.font_hdr, (inner_w - cnt_w - 12.0).max(24.0));
    b.text(
        x0 + card.pad_x,
        card.hdr_y,
        hdr_s,
        slot_title,
        [0.95, 0.97, 0.99, 1.0],
    );
    b.text_right(
        x1 - card.pad_x,
        card.hdr_y,
        hdr_s,
        &counter,
        [0.64, 0.72, 0.78, 0.95],
    );

    // 4. Active attachment name in crisp Russian.
    let name_s = fitted_font(&active_name, card.font_name, inner_w);
    b.text(
        x0 + card.pad_x,
        card.name_y,
        name_s,
        &active_name,
        [0.85, 0.91, 0.96, 1.0],
    );

    // 5. Visual option tile strip (`∅` + stylized miniature icons + active white border).
    for (i, tile_rect) in card.tile_rects.iter().enumerate() {
        let Some(opt) = options.get(card.visible_start + i) else {
            continue;
        };
        let is_cur = opt.equipped;
        let is_hov = cursor_px.is_some_and(|cp| tile_rect.contains(cp));
        let fill = if is_cur {
            [0.18, 0.24, 0.30, 0.92]
        } else if is_hov {
            [0.14, 0.19, 0.24, 0.88]
        } else {
            [0.10, 0.13, 0.17, 0.78]
        };
        let border = if is_cur {
            white
        } else if is_hov {
            [0.82, 0.88, 0.94, 0.95]
        } else {
            [0.34, 0.40, 0.46, 0.76]
        };
        let thick = if is_cur { 1.8 } else if is_hov { 1.4 } else { 1.1 };
        b.rect(tile_rect.x, tile_rect.y, tile_rect.w, tile_rect.h, fill);
        b.rect_outline(
            tile_rect.x,
            tile_rect.y,
            tile_rect.w,
            tile_rect.h,
            thick,
            border,
        );
        draw_attachment_tile_icon(b, *tile_rect, slot, &opt.item_id, is_cur, opt.mag_rounds);
    }

    // 6. Footer control legend.
    let foot_s = fitted_font(CUSTOMIZE_FOOTER_RU, card.font_footer, inner_w);
    b.text(
        x0 + card.pad_x,
        card.footer_y,
        foot_s,
        CUSTOMIZE_FOOTER_RU,
        [0.64, 0.72, 0.78, 0.92],
    );
}

fn draw_mag_packing_panel(b: &mut HudBatch, t: &ExtractedTacticalHud, w: f32, h: f32) {
    let Some(ref mp) = t.mag_pack else {
        return;
    };
    let pw = 360.0_f32;
    let ph = 180.0_f32;
    let ox = (w - pw) * 0.5;
    let oy = h - ph - 36.0;
    let accent = [0.95, 0.76, 0.24, 0.95];
    b.rect(ox, oy, pw, ph, [0.03, 0.04, 0.04, 0.88]);
    b.rect_outline(ox, oy, pw, ph, 1.6, accent);
    b.text(
        ox + 12.0,
        oy + 10.0,
        1.6,
        &format!("MAG PACK: {}", mp.mag_id.to_ascii_uppercase()),
        accent,
    );
    b.text(
        ox + 12.0,
        oy + 38.0,
        1.6,
        &format!(
            "LOADED {}/{}   BOX {}/{}",
            mp.mag_rounds.len(),
            mp.mag_cap,
            mp.box_count,
            mp.box_cap
        ),
        [0.92, 0.96, 0.90, 0.95],
    );
    // Visual brass cartridge stack bar.
    let cap = usize::from(mp.mag_cap.max(1));
    let seg_w = ((pw - 28.0) / cap as f32).clamp(4.0, 14.0);
    for i in 0..cap {
        let filled = i < mp.mag_rounds.len();
        b.rect(
            ox + 14.0 + i as f32 * seg_w,
            oy + 72.0,
            (seg_w - 2.0).max(2.0),
            44.0,
            if filled {
                [0.92, 0.72, 0.22, 0.94]
            } else {
                [0.12, 0.14, 0.13, 0.80]
            },
        );
    }
    b.text_centered(
        ox + pw * 0.5,
        oy + ph - 26.0,
        1.25,
        "[SPACE/LMB] LOAD  [BKSP/RMB] UNLOAD  [TAB] BOX  [ESC] DONE",
        [0.80, 0.86, 0.82, 0.90],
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
    }
}
