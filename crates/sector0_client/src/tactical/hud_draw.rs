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
use crate::tactical::gear_ui::GearPanelKind;
use crate::tactical::radio_ew::ew_mode_label;
use crate::tactical::uav::{
    UavCameraKind, UavProfile, UavSelectorEntry, UavTabletSelection, build_launcher_deck_layout,
    build_uav_tablet_layout, detect_sharp_turn_indices, uav_launch_disabled_reason,
};
use crate::tactical::{UiBtnStyle, UiRect};
use crate::vehicle::reticle::project_relative_to_screen;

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
    pub uav_tablet_from_launcher: bool,
    pub uav_tablet_cursor_px: Option<Vec2>,
    pub uav_tablet_player_pos: [f64; 3],
    pub uav_tablet_carries_puma: bool,
    pub uav_all_launchers: Vec<UavLauncherStateMsg>,
    pub uav_all_strategic: Vec<ClientUavRecord>,
    pub uav_launcher_open: bool,
    pub uav_launcher: Option<UavLauncherStateMsg>,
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
    pub radio_power: bool,
    pub radio_squelch: bool,
    pub radio_freq_khz: u32,
    pub radio_vol_01: f32,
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
    pub gear: Option<PlayerGearSyncMsg>,
    pub backpack: Option<BackpackContentsSyncMsg>,
    pub mag_pack: Option<MagPackSessionSyncMsg>,
    pub active_weapon_attachments: [String; 5],
}

impl ExtractedTacticalHud {
    #[must_use]
    pub fn has_any_overlay(&self) -> bool {
        self.uav_live.is_some()
            || self.uav_impact_static
            || self.uav_tablet_open
            || self.uav_launcher_open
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

    if t.uav_impact_static {
        draw_uav_signal_lost(b, w, h);
        return;
    }
    if let Some(ref uav) = t.uav_live {
        draw_uav_live_hud(b, t, uav, w, h, clip_from_rel, cam_sec);
        return;
    }
    if t.uav_launcher_open {
        draw_uav_launcher_panel(b, t, w, h);
    }
    if t.uav_tablet_open {
        draw_uav_mission_tablet(b, t, w, h, clip_from_rel, cam_sec);
        return;
    }
    if t.arty_open {
        draw_artillery_tactical_map(b, t, w, h, clip_from_rel, cam_sec);
        return;
    }
    if t.radio_panel_open {
        draw_radio_panel(b, t, w, h);
    } else if t.ew_panel_open {
        draw_ew_jammer_panel(b, t, w, h);
    }
    match t.gear_panel {
        GearPanelKind::PlateCarrier => draw_plate_carrier_panel(b, t, w, h),
        GearPanelKind::Backpack => draw_backpack_panel(b, t, w, h),
        GearPanelKind::WeaponCustomize => draw_weapon_customize_callout(b, t, w, h),
        GearPanelKind::MagPacking => draw_mag_packing_panel(b, t, w, h),
        GearPanelKind::None => {}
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
        let txt = format!("RX {:.3} MHZ", t.radio_freq_khz as f32 / 1000.0);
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

fn draw_uav_signal_lost(b: &mut HudBatch, w: f32, h: f32) {
    b.rect(0.0, 0.0, w, h, [0.04, 0.04, 0.05, 0.55]);
    let msg = "NO VIDEO SIGNAL - LINK LOST";
    let bw = msg.len() as f32 * 13.0 + 36.0;
    b.rect(
        w * 0.5 - bw * 0.5,
        h * 0.5 - 20.0,
        bw,
        40.0,
        [0.16, 0.03, 0.03, 0.90],
    );
    b.rect_outline(
        w * 0.5 - bw * 0.5,
        h * 0.5 - 20.0,
        bw,
        40.0,
        1.8,
        [1.0, 0.24, 0.20, 0.96],
    );
    b.text_centered(w * 0.5, h * 0.5 - 7.0, 2.0, msg, [1.0, 0.88, 0.86, 1.0]);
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
    let col = if t.uav_flir {
        [0.92, 0.96, 0.92, 0.90]
    } else {
        [0.36, 0.98, 0.58, 0.92]
    };
    let dim = [0.03, 0.05, 0.04, 0.70];

    let s = (w / 1180.).min(h / 690.);
    let m = 24. * s;
    let l = 26. * s;
    for (x, dx) in [(m, l), (w - m, -l)] {
        for (y, dy) in [(m, l), (h - m, -l)] {
            b.line(x, y, x + dx, y, 2. * s, col);
            b.line(x, y, x, y + dy, 2. * s, col);
        }
    }
    let pos = uav.render_pose().pos;
    let fg = [0.89, 0.96, 0.87, 1.];
    let amber = [1., 0.78, 0.31, 1.];
    let x = m + 12. * s;
    let y = m + 10. * s;
    let mode = match kind {
        UavCameraKind::FpvQuad => {
            if t.uav_acro {
                "ACRO"
            } else {
                "STAB"
            }
        }
        UavCameraKind::PumaGimbal | UavCameraKind::MavicGimbal => {
            if t.uav_nadir {
                "НАДИР"
            } else if t.uav_ground_lock {
                "ФИКСАЦИЯ"
            } else {
                "СВОБОДНАЯ КАМЕРА"
            }
        }
        _ => "БОРТОВАЯ КАМЕРА",
    };
    b.rect(x, y, 304. * s, 31. * s, dim);
    b.text(x + 10. * s, y + 8. * s, 2.1 * s, kind.label(), fg);
    b.text_right(
        x + 295. * s,
        y + 8. * s,
        2. * s,
        &format!(
            "{:.1}X {}",
            t.uav_zoom,
            if t.uav_flir { "FLIR" } else { "EO" }
        ),
        col,
    );
    b.rect(x, y + 36. * s, 211. * s, 25. * s, dim);
    b.text(x + 10. * s, y + 42. * s, 1.72 * s, mode, fg);
    b.rect(cx - 165. * s, y, 330. * s, 32. * s, dim);
    let hdg = t.heading;
    let first = (hdg / 5.).round() as i32;
    for tick in first - 8..=first + 8 {
        let v = (tick * 5).rem_euclid(360);
        let px = cx + (tick as f32 * 5. - hdg) * 3.76 * s;
        b.rect(
            px,
            y + 23. * s,
            1.4 * s,
            if v % 15 == 0 { 9. * s } else { 5. * s },
            fg,
        );
        if v % 45 == 0 {
            let card = ["С", "СВ", "В", "ЮВ", "Ю", "ЮЗ", "З", "СЗ"]
                .get((v / 45) as usize)
                .copied()
                .unwrap_or("");
            b.text_centered(
                px,
                y + 6. * s,
                1.85 * s,
                card,
                if v == 0 { amber } else { fg },
            );
        }
    }
    b.rect(cx - 1.5 * s, y + 19. * s, 3. * s, 17. * s, amber);
    b.rect(cx - 34. * s, y + 36. * s, 68. * s, 26. * s, dim);
    b.text_centered(
        cx,
        y + 42. * s,
        2. * s,
        &format!("{:03}°", hdg.round() as i32 % 360),
        fg,
    );
    let rx = w - x;
    let grid = format!("XYZ  {:.0}  {:.0}  {:.0}", pos.x, pos.y, pos.z);
    let tw = (grid.len() as f32 * 10.8 + 22.).max(216.) * s;
    b.rect(rx - tw, y, tw, 28. * s, dim);
    b.text_right(rx - 9. * s, y + 8. * s, 1.8 * s, &grid, fg);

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

    if let Some(ref tel) = t.uav_telemetry {
        if kind == UavCameraKind::MavicGimbal && tel.remaining_drops > 0 {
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

        let spd = uav.vel[0].hypot(uav.vel[2]) * 3.6;
        b.rect(rx - 236. * s, y + 33. * s, 236. * s, 28. * s, dim);
        b.text_right(
            rx - 10. * s,
            y + 41. * s,
            1.8 * s,
            &format!("{:.0} М   {:.0} КМ/Ч", tel.agl_altitude_m.max(0.), spd),
            fg,
        );
        let link = if tel.fiber_optic {
            "КАБЕЛЬ"
        } else {
            "СВЯЗЬ"
        };
        let battery_y = h - if kind == UavCameraKind::FpvQuad {
            220. * s
        } else {
            130. * s
        };
        for (idx, (caption, amount)) in [(link, tel.link_q), ("ЗАРЯД", tel.battery_ratio)]
            .into_iter()
            .enumerate()
        {
            let v = amount.clamp(0., 1.);
            let tone = if v < 0.17 {
                [1., 0.34, 0.2, 1.]
            } else if v < 0.35 {
                amber
            } else {
                col
            };
            let yy = battery_y + idx as f32 * 36. * s;
            b.rect(x, yy, 206. * s, 32. * s, dim);
            b.text(x + 9. * s, yy + 6. * s, 1.8 * s, caption, fg);
            b.text_right(
                x + 198. * s,
                yy + 6. * s,
                1.8 * s,
                &format!("{:.0}%", 100. * v),
                tone,
            );
            for k in 0..20 {
                b.rect(
                    x + (9. + k as f32 * 9.5) * s,
                    yy + 23. * s,
                    8. * s,
                    4. * s,
                    if (k as f32) < v * 20. {
                        tone
                    } else {
                        [0.41, 0.5, 0.41, 0.6]
                    },
                );
            }
        }
        let status = if tel.fiber_optic {
            format!("КАБЕЛЬ {:.0} М", tel.fiber_used_m)
        } else {
            format!("ПОМЕХИ {:.0}%", 100. * tel.jammer_intensity)
        };
        b.rect(rx - 236. * s, y + 66. * s, 236. * s, 26. * s, dim);
        b.text_right(
            rx - 9. * s,
            y + 73. * s,
            1.65 * s,
            &format!("{}   ОСТ. {}", status, tel.remaining_drops),
            if tel.jammer_intensity > 0.35 {
                amber
            } else {
                col
            },
        );
        if tel.optical_lock_vehicle_id != 0 {
            b.rect(
                cx - 118. * s,
                y + 74. * s,
                236. * s,
                24. * s,
                [0.15, 0.045, 0.018, 0.84],
            );
            b.text_centered(
                cx,
                y + 80. * s,
                1.64 * s,
                &format!("ФИКСАЦИЯ #{}", tel.optical_lock_vehicle_id),
                amber,
            );
        }
        if kind == UavCameraKind::FpvQuad {
            for (bx, stick) in [(x, t.uav_stick_left), (rx - 78. * s, t.uav_stick_right)] {
                let by = h - 142. * s;
                b.rect(bx, by, 78. * s, 78. * s, dim);
                b.rect_outline(bx, by, 78. * s, 78. * s, s, col);
                b.rect(bx + 39. * s, by, s, 78. * s, [0.58, 0.72, 0.59, 0.48]);
                b.rect(bx, by + 39. * s, 78. * s, s, [0.58, 0.72, 0.59, 0.48]);
                b.rect(
                    bx + (35. + stick[0].clamp(-1., 1.) * 32.) * s,
                    by + (35. - stick[1].clamp(-1., 1.) * 32.) * s,
                    8. * s,
                    8. * s,
                    amber,
                );
            }
        }
    }
    let hint = match kind {
        UavCameraKind::FpvQuad => {
            if t.uav_motors_armed {
                "[I] ВЫХОД    FPV   /   АКТИВЕН"
            } else {
                "[I] ВЫХОД    FPV   /   ОЖИДАНИЕ"
            }
        }
        UavCameraKind::MavicGimbal | UavCameraKind::PumaGimbal => {
            "[I] ВЫХОД    [Z] МАСШТАБ    [K] ТЕПЛОВИЗОР"
        }
        _ => "[I] ВЫХОД    [Z] МАСШТАБ",
    };
    let strip = (hint.chars().count() as f32 * 10.2 + 32.) * s;
    b.rect(cx - strip * 0.5, h - 52. * s, strip, 28. * s, dim);
    b.text_centered(cx, h - 44. * s, 1.7 * s, hint, fg);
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
    let chamfer = (rect.h * 0.18).clamp(3.0, 6.0);
    b.chamfered_panel(rect.x, rect.y, rect.w, rect.h, chamfer, bg, border, 1.4);

    let cx = rect.x + rect.w * 0.5;
    let label_scale = if rect.w < 54.0 {
        1.35
    } else if rect.h >= 34.0 {
        1.45
    } else {
        1.25
    };
    let label_scale = fitted_font(label, label_scale, rect.w - 6.);
    if sub_or_hint.is_empty() {
        b.text_centered(
            cx,
            rect.y + (rect.h - 7.0 * label_scale) * 0.5,
            label_scale,
            label,
            text_col,
        );
    } else if rect.h >= 32.0 {
        b.text_centered(cx, rect.y + 5.0, label_scale, label, text_col);
        let hint_col = if style == UiBtnStyle::PrimaryAmber {
            [0.20, 0.18, 0.08, 0.92]
        } else {
            TAC_CREAM_MUTED
        };
        b.text_centered(
            cx,
            rect.y + rect.h - 11.5,
            fitted_font(sub_or_hint, 1., rect.w - 4.),
            sub_or_hint,
            hint_col,
        );
    } else {
        b.text(
            rect.x + 8.0,
            rect.y + (rect.h - 8.5) * 0.5,
            1.2,
            label,
            text_col,
        );
        let right_x = rect.x + rect.w - (sub_or_hint.chars().count() as f32 * 6.8 + 8.0);
        b.text(
            right_x,
            rect.y + (rect.h - 8.5) * 0.5,
            1.15,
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

fn draw_uav_launcher_panel(b: &mut HudBatch, t: &ExtractedTacticalHud, w: f32, h: f32) {
    let Some(ref l) = t.uav_launcher else {
        return;
    };
    let (panel, btns) = build_launcher_deck_layout(
        w,
        h,
        l,
        t.uav_tablet_cruise_alt_m,
        t.uav_tablet_terminal_mode,
    );
    b.chamfered_panel(
        panel.x,
        panel.y,
        panel.w,
        panel.h,
        8.0,
        TAC_OLIVE_BG,
        TAC_OLIVE_BORDER,
        1.8,
    );
    let title = format!(
        "ПУЛЬТ ПУСКОВОЙ #{} - {}",
        l.launcher_id,
        l.spec_id.to_ascii_uppercase()
    );
    b.text(panel.x + 14.0, panel.y + 12.0, 1.45, &title, TAC_CREAM);
    let (st_lbl, st_col) = match l.state {
        0 => ("ГОТОВА К ПУСКУ", TAC_GREEN_BORDER),
        1 => ("ПУСК...", TAC_AMBER_BORDER),
        2 => ("ПЕРЕЗАРЯДКА", TAC_AMBER_BORDER),
        3 => ("ПУСТАЯ", TAC_DANGER_BORDER),
        _ => ("НЕДОСТУПНА", TAC_DISABLED_TEXT),
    };
    b.text(
        panel.x + 14.0,
        panel.y + 38.0,
        1.35,
        &format!("СТАТУС: {st_lbl}"),
        st_col,
    );
    b.text(
        panel.x + 14.0,
        panel.y + 60.0,
        1.3,
        &format!(
            "АЗИМУТ: {:.0}°   ВЫСОТА: {:.0}М   РЕЗЕРВ: {}",
            l.yaw_rad.to_degrees().rem_euclid(360.0),
            t.uav_tablet_cruise_alt_m,
            l.reserve_drones
        ),
        TAC_CREAM_MUTED,
    );
    if l.state == 2 {
        let bx = panel.x + 14.0;
        let by = panel.y + 84.0;
        let bw = panel.w - 28.0;
        b.rect(bx, by, bw, 10.0, TAC_OLIVE_DARK);
        b.rect(
            bx,
            by,
            bw * l.reload_progress.clamp(0.0, 1.0),
            10.0,
            TAC_AMBER_BG,
        );
    }
    for btn in &btns {
        let hovered = t.uav_tablet_cursor_px.is_some_and(|p| btn.rect.contains(p));
        draw_tactical_button(b, btn.rect, &btn.label, "", btn.style, hovered);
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
        t.uav_tablet_from_launcher,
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
            draw_corner_bracket(b, lx, ly, 12.0, 5.0, 1.8, col);
            b.text(
                lx + 15.0,
                ly - 6.0,
                1.2,
                &format!("ПУ #{}", l.launcher_id),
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
            draw_corner_bracket(b, ux, uy, 11.0, 4.5, 1.8, col);
            b.rect(ux - 3.0, uy - 3.0, 6.0, 6.0, col);
            let prof = UavProfile::for_spec(&r.spec_id);
            b.text(
                ux + 14.0,
                uy - 6.0,
                1.2,
                &format!(
                    "{} #{} H{:.0}М",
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
                b.arc(wx, wy, 18.0, 0.0, 360.0, 24, 2.0, [0.54, 0.88, 0.34, 0.72]);
            }
            let dot_col = if is_sharp {
                TAC_AMBER_BORDER
            } else {
                TAC_GREEN_BORDER
            };
            b.arc(wx, wy, 6.5, 0.0, 360.0, 16, 2.0, dot_col);
            b.rect(wx - 2.0, wy - 2.0, 4.0, 4.0, TAC_CREAM);
            let tag = format!("{}", idx + 1);
            b.chamfered_panel(
                wx - 11.0,
                wy - 28.0,
                22.0,
                18.0,
                3.0,
                if is_sel { TAC_GREEN_BG } else { TAC_OLIVE_DARK },
                dot_col,
                1.3,
            );
            b.text_centered(wx, wy - 23.0, 1.2, &tag, TAC_CREAM);
            b.text(
                wx + 12.0,
                wy - 5.0,
                1.05,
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
        draw_corner_bracket(b, tx, ty, 12.0, 5.0, 2.0, tcol);
        b.line(tx - 6.0, ty, tx + 6.0, ty, 1.6, tcol);
        b.line(tx, ty - 6.0, tx, ty + 6.0, 1.6, tcol);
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
                tx + 15.0,
                ty - 6.0,
                1.2,
                &format!("ОРБИТА R{:.0}М", t.uav_tablet_orbit_radius_m),
                tcol,
            );
        } else {
            b.text(tx + 15.0, ty - 6.0, 1.2, "ЦЕЛЬ УДАРА", tcol);
        }
    }

    // 2. Top olive header bar (Variant 3 full-width header!).
    b.chamfered_panel(
        12.0,
        10.0,
        w - 24.0,
        36.0,
        6.0,
        TAC_OLIVE_BG,
        TAC_OLIVE_BORDER,
        1.5,
    );
    let header_title = format!("ПЛАНШЕТ БПЛА  -  {}", profile.display_name);
    b.text(26.0, 21.0, 1.55, &header_title, TAC_CREAM);
    let status_txt = if let Some(u) = active_flight_uav {
        format!(
            "В ПОЛЁТЕ  ТОПЛИВО {:.0}С  H {:.0}М",
            u.remaining_fuel_s.max(0.0),
            (u.pos[1] - t.uav_tablet_ground_y).max(0.0)
        )
    } else if let Some(l) = selected_launcher {
        match l.state {
            0 => format!(
                "ПУ #{} ГОТОВА  WP {}/{}",
                l.launcher_id,
                t.uav_tablet_waypoints.len(),
                profile.max_waypoints
            ),
            1 => format!("ПУ #{} ПУСК...", l.launcher_id),
            2 => format!(
                "ПУ #{} ЗАРЯДКА {:.0}%",
                l.launcher_id,
                l.reload_progress * 100.0
            ),
            _ => format!("ПУ #{} ПУСТА", l.launcher_id),
        }
    } else {
        format!(
            "РУЧНОЙ ЗАПУСК  WP {}/{}",
            t.uav_tablet_waypoints.len(),
            profile.max_waypoints
        )
    };
    b.text_centered(w * 0.56, 22.0, 1.3, &status_txt, TAC_GREEN_BORDER);
    let close_hint = format!("H {:.0}М  [P/ESC]", t.uav_tablet_cam_alt_m);
    b.text(
        w - (close_hint.chars().count() as f32 * 8.2 + 24.0),
        22.0,
        1.25,
        &close_hint,
        TAC_CREAM_MUTED,
    );

    // 3. Left olive translucent sidebar (Variant 3!).
    b.chamfered_panel(
        sidebar.x,
        sidebar.y,
        sidebar.w,
        sidebar.h,
        7.0,
        TAC_OLIVE_BG,
        TAC_OLIVE_BORDER,
        1.6,
    );
    let inner_x = sidebar.x + 12.0;
    let inner_w = sidebar.w - 24.0;
    let mut lbl_y = sidebar.y + 10.0;
    if t.uav_tablet_from_launcher {
        lbl_y += 30.0;
    }
    if t.uav_tablet_entries.len() > 1
        || matches!(
            t.uav_tablet_selection,
            Some(UavTabletSelection::Launcher(_) | UavTabletSelection::ActiveUav(_))
        )
    {
        b.text(inner_x, lbl_y, 1.1, "АППАРАТ / ПУСКОВАЯ", TAC_CREAM_MUTED);
        lbl_y += 14.0 + (t.uav_tablet_entries.len().min(5) as f32) * 25.0 + 4.0;
    }

    if is_in_flight {
        b.text(
            inner_x,
            lbl_y + 4.0,
            1.25,
            "УПРАВЛЕНИЕ В ПОЛЁТЕ",
            TAC_GREEN_BORDER,
        );
        if let Some(u) = active_flight_uav {
            b.text(
                inner_x,
                lbl_y + 26.0,
                1.2,
                &format!("ФАЗА: {:?}", u.flight_phase),
                TAC_CREAM,
            );
            b.text(
                inner_x,
                lbl_y + 46.0,
                1.15,
                &format!("ТОЧЕК МАРШРУТА: {}", u.waypoints.len()),
                TAC_CREAM_MUTED,
            );
            b.text(
                inner_x,
                lbl_y + 66.0,
                1.15,
                if profile.supports_camera {
                    "КАМЕРА: ДОСТУПНА [I]"
                } else {
                    "КАМЕРА: НЕТ НА ЭТОМ БПЛА"
                },
                if profile.supports_camera {
                    TAC_GREEN_BORDER
                } else {
                    TAC_CREAM_MUTED
                },
            );
            b.text(
                inner_x,
                lbl_y + 92.0,
                1.05,
                "ЛКМ ПО КАРТЕ: НОВАЯ ЦЕЛЬ/ОРБИТА",
                TAC_CREAM_MUTED,
            );
        }
    } else {
        b.text(
            inner_x,
            lbl_y,
            1.1,
            &format!(
                "МАРШРУТ ({}/{})",
                t.uav_tablet_waypoints.len(),
                profile.max_waypoints
            ),
            TAC_CREAM_MUTED,
        );
        let max_rows = 5usize.min(profile.max_waypoints);
        let vis_wps = t.uav_tablet_waypoints.len().min(max_rows);
        let mut alt_y = lbl_y + 16.0 + vis_wps as f32 * 27.0;
        if t.uav_tablet_target_pos.is_some() {
            alt_y += 28.0;
        }
        let alt_hdr = if let Some(i) = t.uav_tablet_selected_wp {
            format!("ВЫСОТА ТОЧКИ {} [Q/E]", i + 1)
        } else {
            "ВЫСОТА МАРШРУТА [Q/E]".to_owned()
        };
        b.text(inner_x, alt_y + 2.0, 1.1, &alt_hdr, TAC_CREAM_MUTED);
        let edited_alt = t
            .uav_tablet_selected_wp
            .and_then(|i| t.uav_tablet_waypoints.get(i))
            .map_or(t.uav_tablet_cruise_alt_m, |w| w.cruise_alt_m);
        b.chamfered_panel(
            inner_x + 38.0,
            alt_y + 18.0,
            inner_w - 76.0,
            28.0,
            4.0,
            TAC_OLIVE_DARK,
            TAC_OLIVE_BORDER,
            1.2,
        );
        b.text_centered(
            inner_x + inner_w * 0.5,
            alt_y + 26.0,
            1.4,
            &format!("{:.0} М", edited_alt),
            TAC_CREAM,
        );

        let show_orbit_stepper = !profile.supports_direct_dive
            || (t.uav_tablet_terminal_mode == 1
                && (profile.max_orbit_r_m - profile.min_orbit_r_m) > 1.0);
        if show_orbit_stepper {
            let oy = alt_y + 54.0;
            b.text(
                inner_x,
                oy,
                1.1,
                "РАДИУС ОРБИТЫ [SHFT+КОЛ]",
                TAC_CREAM_MUTED,
            );
            b.chamfered_panel(
                inner_x + 38.0,
                oy + 16.0,
                inner_w - 76.0,
                26.0,
                4.0,
                TAC_OLIVE_DARK,
                TAC_OLIVE_BORDER,
                1.2,
            );
            b.text_centered(
                inner_x + inner_w * 0.5,
                oy + 23.0,
                1.35,
                &format!("{:.0} М", t.uav_tablet_orbit_radius_m),
                TAC_CREAM,
            );
        }

        // Readiness / warning banner directly above bottom launch button.
        let has_any = t.uav_tablet_target_pos.is_some() || !t.uav_tablet_waypoints.is_empty();
        let warn_txt = uav_launch_disabled_reason(
            t.uav_tablet_selection,
            selected_launcher,
            t.uav_tablet_player_pos,
            has_any,
            t.uav_tablet_carries_puma,
        )
        .or_else(|| (!sharp_turns.is_empty()).then_some("ВНИМАНИЕ: ОСТРЫЙ ПОВОРОТ <45°"));
        if let Some(msg) = warn_txt {
            let wy = sidebar.y + sidebar.h - 76.0;
            b.chamfered_panel(
                inner_x,
                wy,
                inner_w,
                22.0,
                4.0,
                [0.24, 0.14, 0.06, 0.88],
                TAC_AMBER_BORDER,
                1.2,
            );
            b.text_centered(
                inner_x + inner_w * 0.5,
                wy + 6.5,
                1.0,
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

    // Compact bottom-right map key hint strip.
    let hint = "ЛКМ: ТОЧКА/ПЕРЕТАСК.  SHIFT+ЛКМ: ЦЕЛЬ  ПКМ: УДАЛ./ПОВОРОТ  КОЛЕСО: МАСШТАБ";
    let hw = (hint.chars().count() as f32 * 6.8 + 20.0).min(w - map_min_x - 20.0);
    b.chamfered_panel(
        w - hw - 14.0,
        h - 32.0,
        hw,
        22.0,
        4.0,
        TAC_OLIVE_DARK,
        TAC_OLIVE_BORDER,
        1.1,
    );
    b.text_centered(w - hw * 0.5 - 14.0, h - 25.5, 1.0, hint, TAC_CREAM_MUTED);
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
    let state_word = if !feasible {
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
    let tag_w = ret_tag.chars().count() as f32 * 7.8 + 16.0;
    b.chamfered_panel(
        rx - tag_w * 0.5,
        ry + 20.0,
        tag_w,
        20.0,
        4.0,
        TAC_OLIVE_DARK,
        ret_col,
        1.2,
    );
    b.text_centered(rx, ry + 25.0, 1.15, &ret_tag, TAC_CREAM);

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
    b.chamfered_panel(
        (w - hdr_w) * 0.5,
        10.0,
        hdr_w,
        30.0,
        6.0,
        TAC_OLIVE_BG,
        TAC_OLIVE_BORDER,
        1.5,
    );
    let scale = fitted_font(&hdr_txt, 1.35, hdr_w - 16.);
    b.text_centered(cx, 25.0 - 3.5 * scale, scale, &hdr_txt, TAC_CREAM);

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
        let ry0 = bar_rect.y - 28.0;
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
        let scale = fitted_font(&info, 1.05, iw - 12.);
        b.text_centered(cx, iy + 10.0 - 3.5 * scale, scale, &info, TAC_CREAM_MUTED);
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
        draw_tactical_button(b, btn.rect, &btn.label, &btn.key_hint, btn.style, hovered);
    }
}

fn draw_radio_panel(b: &mut HudBatch, t: &ExtractedTacticalHud, w: f32, h: f32) {
    let pw = 384.0_f32;
    let ph = 228.0_f32;
    let ox = (w - pw) * 0.5;
    let oy = super::radio_ew::radio_panel_top(h, ph);
    let accent = [0.36, 0.96, 0.54, 0.95];
    b.rect(ox, oy, pw, ph, [0.04, 0.05, 0.04, 0.90]);
    b.rect_outline(ox, oy, pw, ph, 1.8, accent);
    b.text(
        ox + 14.0,
        oy + 12.0,
        1.7,
        "ТАКТИЧЕСКАЯ РАЦИЯ    [F6]",
        accent,
    );
    let pwr = if t.radio_power { "ВКЛ" } else { "ВЫКЛ" };
    b.text(
        ox + 14.0,
        oy + 38.0,
        2.1,
        &format!("{:.3} МГЦ    {}", t.radio_freq_khz as f32 / 1000.0, pwr),
        [0.90, 1.0, 0.86, 0.98],
    );
    b.text(
        ox + 14.0,
        oy + 66.0,
        1.45,
        &format!(
            "ЗВУК {:.0}%  SQL {}  ГОВОРИТЬ [LALT]",
            t.radio_vol_01 * 100.0,
            if t.radio_squelch { "ON" } else { "OFF" }
        ),
        [0.78, 0.90, 0.82, 0.90],
    );
    draw_spectrum_widget(
        b,
        ox + 14.0,
        oy + 92.0,
        pw - 28.0,
        88.0,
        t.radio_spectrum.as_ref(),
        t.radio_freq_khz,
        accent,
    );
    b.text_centered(
        ox + pw * 0.5,
        oy + ph - 38.0,
        1.25,
        "[ЛКМ] ЧАСТОТА    [ПРОБЕЛ] ПИТАНИЕ",
        [0.82, 0.94, 0.85, 0.98],
    );
    b.text_centered(
        ox + pw * 0.5,
        oy + ph - 21.0,
        1.15,
        "[Q] SQL    [S] СКАН    [ESC] ЗАКРЫТЬ",
        [0.72, 0.82, 0.76, 0.88],
    );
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
    b.text(ox + 12.0, oy + 12.0, 1.65, "TACTICAL GEAR [G]", accent);

    let (rows, kg, nvg_on) = if let Some(ref g) = t.gear {
        (
            [
                ("HELMET", g.helmet_id.as_str(), g.helmet_dur_q),
                ("VEST", g.vest_id.as_str(), g.vest_dur_q),
                ("FRONT PLT", g.front_plate_id.as_str(), g.front_plate_dur_q),
                ("BACK PLT", g.back_plate_id.as_str(), g.back_plate_dur_q),
                ("BACKPACK", g.backpack_id.as_str(), 255),
                (
                    "NVG MOUNT",
                    if (g.gear_flags & GEAR_FLAG_NVG_ACTIVE) != 0 {
                        "ACTIVE"
                    } else {
                        "STOWED"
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
                ("HELMET", "EMPTY", 0),
                ("VEST", "EMPTY", 0),
                ("FRONT PLT", "EMPTY", 0),
                ("BACK PLT", "EMPTY", 0),
                ("BACKPACK", "EMPTY", 0),
                ("NVG MOUNT", "OFF", 0),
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
        let short_item = if item.is_empty() { "EMPTY" } else { item };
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
            "WEIGHT: {:.1} KG  NVG: {}",
            kg,
            if nvg_on { "ON" } else { "OFF" }
        ),
        accent,
    );
    b.text(
        ox + 12.0,
        oy + ph - 20.0,
        1.15,
        "[LMB/ENT] EQUIP  [RMB/BKSP] REMOVE  [B] PACK",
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

fn draw_weapon_customize_callout(b: &mut HudBatch, t: &ExtractedTacticalHud, w: f32, h: f32) {
    let pw = 286.0_f32;
    let ph = 186.0_f32;
    let ox = w - pw - 28.0;
    let oy = h * 0.5 - ph * 0.5;
    let accent = [0.95, 0.78, 0.28, 0.95];
    b.rect(ox, oy, pw, ph, [0.03, 0.04, 0.04, 0.86]);
    b.rect_outline(ox, oy, pw, ph, 1.5, accent);
    b.text(ox + 12.0, oy + 10.0, 1.55, "WEAPON CUSTOMIZE [C]", accent);

    let names = ["OPTIC", "MUZZLE", "UNDERB", "TACTIC", "MAG"];
    for (idx, lbl) in names.iter().enumerate() {
        let ry = oy + 36.0 + idx as f32 * 24.0;
        let sel = idx == usize::from(t.gear_customize_slot);
        if sel {
            b.rect(
                ox + 8.0,
                ry - 2.0,
                pw - 16.0,
                20.0,
                [0.16, 0.14, 0.06, 0.88],
            );
        }
        let val = if t.active_weapon_attachments[idx].is_empty() {
            "NONE"
        } else {
            &t.active_weapon_attachments[idx]
        };
        b.text(
            ox + 14.0,
            ry + 2.0,
            1.25,
            &format!("{lbl}: {}", val.to_ascii_uppercase()),
            if sel {
                accent
            } else {
                [0.86, 0.90, 0.88, 0.90]
            },
        );
    }
    b.text(
        ox + 12.0,
        oy + ph - 20.0,
        1.1,
        &format!(
            "[L/R] INV#{}  [ENT] SWAP  [BKSP] DETACH",
            t.gear_customize_candidate_slot
        ),
        [0.72, 0.78, 0.74, 0.86],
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
    }
}
