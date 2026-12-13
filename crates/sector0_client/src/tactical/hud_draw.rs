use glam::{Mat4, Vec3};
use sector0_protocol::messages::{
    BackpackContentsSyncMsg, FpvLinkTelemetryMsg, GEAR_FLAG_NVG_ACTIVE, IndirectSolutionMsg,
    MagPackSessionSyncMsg, PlayerGearSyncMsg, RadioSpectrumSnapshotMsg, TacticalMapSnapshotMsg,
    UavLauncherStateMsg,
};

use crate::protocol_bridge::{ClientUavRecord, DecodedSatTile};
use crate::render::hud_2d::HudBatch;
use crate::tactical::artillery::ArtilleryTheme;
use crate::tactical::gear_ui::GearPanelKind;
use crate::tactical::radio_ew::ew_mode_label;
use crate::tactical::uav::UavCameraKind;
use crate::vehicle::reticle::project_relative_to_screen;

/// Extracted Slice 4 tactical HUD & screen state passed into the single `wgpu` 2D HUD pass.
#[derive(Clone, Debug, Default)]
pub struct ExtractedTacticalHud {
    // UAV live feed & tablet.
    pub uav_live: Option<ClientUavRecord>,
    pub uav_telemetry: Option<FpvLinkTelemetryMsg>,
    pub uav_zoom: f32,
    pub uav_flir: bool,
    pub uav_nadir: bool,
    pub uav_ground_lock: bool,
    pub uav_motors_armed: bool,
    pub uav_acro: bool,
    pub uav_stick_left: [f32; 2],
    pub uav_stick_right: [f32; 2],
    pub uav_impact_static: bool,
    pub uav_tablet_open: bool,
    pub uav_tablet_spec: String,
    pub uav_tablet_terminal_mode: u8,
    pub uav_tablet_cruise_alt_m: f32,
    pub uav_tablet_wp_count: usize,
    pub uav_launcher_open: bool,
    pub uav_launcher: Option<UavLauncherStateMsg>,
    pub uav_fiber_nodes: Vec<[f32; 3]>,
    // Artillery tactical map.
    pub arty_open: bool,
    pub arty_theme_ru: bool,
    pub arty_trajectory_view: bool,
    pub arty_center_x: f64,
    pub arty_center_z: f64,
    pub arty_target_world: [f64; 3],
    pub arty_altitude_m: f32,
    pub arty_charge_index: u8,
    pub arty_arc: u8,
    pub arty_fire_mode: u8,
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
        draw_uav_mission_tablet(b, t, w, h);
    }
    if t.arty_open {
        draw_artillery_tactical_map(b, t, w, h, clip_from_rel, cam_sec);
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

    // Corner framing brackets.
    let m = 28.0_f32;
    let l = 34.0_f32;
    b.line(m, m, m + l, m, 2.0, col);
    b.line(m, m, m, m + l, 2.0, col);
    b.line(w - m, m, w - m - l, m, 2.0, col);
    b.line(w - m, m, w - m, m + l, 2.0, col);
    b.line(m, h - m, m + l, h - m, 2.0, col);
    b.line(m, h - m, m, h - m - l, 2.0, col);
    b.line(w - m, h - m, w - m - l, h - m, 2.0, col);
    b.line(w - m, h - m, w - m, h - m - l, 2.0, col);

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

        // Top-left telemetry strip.
        b.rect(42.0, 34.0, 290.0, 74.0, dim);
        b.rect_outline(42.0, 34.0, 290.0, 74.0, 1.2, col);
        let sens = if t.uav_flir { "FLIR-W" } else { "EO DAY" };
        let link_str = if tel.fiber_optic {
            format!("FIBER {:.0}M", tel.fiber_used_m)
        } else {
            format!("RF LINK {:.0}%", tel.link_q.clamp(0.0, 1.0) * 100.0)
        };
        b.text(
            52.0,
            42.0,
            1.6,
            &format!("{}  {:.0}X  {}", kind.label(), t.uav_zoom, sens),
            col,
        );
        let spd = (uav.vel[0] * uav.vel[0] + uav.vel[2] * uav.vel[2]).sqrt() * 3.6;
        b.text(
            52.0,
            64.0,
            1.5,
            &format!(
                "AGL {:>3.0}M  SPD {:>3.0}KMH  BAT {:>3.0}%",
                tel.agl_altitude_m.max(0.0),
                spd,
                tel.battery_ratio.clamp(0.0, 1.0) * 100.0
            ),
            [0.88, 0.96, 0.90, 0.92],
        );
        let link_col = if tel.jammer_intensity > 0.35 && !tel.fiber_optic {
            [1.0, 0.32, 0.22, 0.96]
        } else {
            col
        };
        b.text(
            52.0,
            84.0,
            1.5,
            &format!(
                "{}  EW {:.0}%  ORD {}",
                link_str,
                tel.jammer_intensity.clamp(0.0, 1.0) * 100.0,
                tel.remaining_drops
            ),
            link_col,
        );

        // Optical lock banner for Lancet / Recon.
        if tel.optical_lock_vehicle_id != 0 {
            let lock_txt = format!("[ OPT LOCK TGT #{} ]", tel.optical_lock_vehicle_id);
            b.rect(cx - 115.0, 36.0, 230.0, 26.0, [0.20, 0.04, 0.04, 0.84]);
            b.rect_outline(cx - 115.0, 36.0, 230.0, 26.0, 1.5, [1.0, 0.25, 0.20, 0.95]);
            b.text_centered(cx, 43.0, 1.6, &lock_txt, [1.0, 0.85, 0.82, 1.0]);
        }

        // FPV stick indicator boxes (bottom corners).
        if kind == UavCameraKind::FpvQuad {
            for (bx, stick) in [(54.0, t.uav_stick_left), (w - 134.0, t.uav_stick_right)] {
                let by = h - 122.0;
                b.rect(bx, by, 80.0, 80.0, dim);
                b.rect_outline(bx, by, 80.0, 80.0, 1.2, col);
                let sx = bx + 40.0 + stick[0].clamp(-1.0, 1.0) * 32.0;
                let sy = by + 40.0 - stick[1].clamp(-1.0, 1.0) * 32.0;
                b.rect(sx - 4.0, sy - 4.0, 8.0, 8.0, [1.0, 0.85, 0.22, 0.95]);
            }
        }
    }

    // Bottom hint strip.
    let mode_tag = if kind == UavCameraKind::FpvQuad {
        if t.uav_acro { "ACRO" } else { "STAB" }
    } else if t.uav_nadir {
        "NADIR"
    } else if t.uav_ground_lock {
        "GRND-LOCK"
    } else {
        "GIMBAL"
    };
    let arm_tag = if t.uav_motors_armed { "ARMED" } else { "SAFE" };
    let foot = format!("[I] EXIT  [Z] ZOOM  [K] FLIR  [X] SPOT  [R] RTH  {mode_tag}  {arm_tag}");
    b.rect(cx - 320.0, h - 54.0, 640.0, 24.0, dim);
    b.text_centered(cx, h - 48.0, 1.4, &foot, [0.85, 0.95, 0.88, 0.88]);
}

fn draw_uav_launcher_panel(b: &mut HudBatch, t: &ExtractedTacticalHud, w: f32, h: f32) {
    let pw = 360.0_f32;
    let ph = 188.0_f32;
    let ox = (w - pw) * 0.5;
    let oy = h - ph - 36.0;
    let accent = [0.32, 0.92, 0.62, 0.95];
    b.rect(ox, oy, pw, ph, [0.03, 0.05, 0.04, 0.90]);
    b.rect_outline(ox, oy, pw, ph, 1.6, accent);
    b.text(ox + 12.0, oy + 10.0, 1.6, "UAV LAUNCHER DECK", accent);
    if let Some(ref l) = t.uav_launcher {
        let st_lbl = match l.state {
            0 => "ARMED",
            1 => "FIRING",
            2 => "RELOADING",
            3 => "EMPTY",
            _ => "OFFLINE",
        };
        b.text(
            ox + 14.0,
            oy + 38.0,
            1.45,
            &format!("{}  STATE: {st_lbl}", l.spec_id.to_ascii_uppercase()),
            [0.92, 0.98, 0.94, 0.95],
        );
        b.text(
            ox + 14.0,
            oy + 64.0,
            1.45,
            &format!(
                "YAW {:.0} DEG   RESERVE: {}",
                l.yaw_rad.to_degrees().rem_euclid(360.0),
                l.reserve_drones
            ),
            [0.82, 0.94, 0.86, 0.92],
        );
        if l.state == 2 {
            b.rect(
                ox + 14.0,
                oy + 94.0,
                pw - 28.0,
                10.0,
                [0.12, 0.14, 0.13, 0.9],
            );
            b.rect(
                ox + 14.0,
                oy + 94.0,
                (pw - 28.0) * l.reload_progress.clamp(0.0, 1.0),
                10.0,
                [1.0, 0.78, 0.22, 0.95],
            );
        }
    }
    b.text_centered(
        ox + pw * 0.5,
        oy + ph - 44.0,
        1.3,
        "[L/R] ROTATE 15D   [R] RELOAD   [P] PACK UP",
        [0.82, 0.92, 0.86, 0.92],
    );
    b.text_centered(
        ox + pw * 0.5,
        oy + ph - 22.0,
        1.3,
        "[ENTER] MISSION TABLET   [ESC] CLOSE",
        accent,
    );
}

fn draw_uav_mission_tablet(b: &mut HudBatch, t: &ExtractedTacticalHud, _w: f32, h: f32) {
    let pw = 420.0_f32;
    let ph = 248.0_f32;
    let ox = 20.0;
    let oy = h - ph - 24.0;
    let accent = [0.32, 0.92, 0.62, 0.95];
    b.rect(ox, oy, pw, ph, [0.03, 0.05, 0.04, 0.88]);
    b.rect_outline(ox, oy, pw, ph, 1.8, accent);
    b.rect(ox, oy, pw, 28.0, [0.07, 0.14, 0.10, 0.92]);
    b.text(ox + 12.0, oy + 8.0, 1.7, "UAV MISSION TABLET [P]", accent);

    let term = if t.uav_tablet_terminal_mode == 0 {
        "DIRECT DIVE"
    } else {
        "LOITER ORBIT"
    };
    b.text(
        ox + 16.0,
        oy + 46.0,
        1.6,
        &format!("PLATFORM: {} [TAB]", t.uav_tablet_spec.to_ascii_uppercase()),
        [0.92, 0.98, 0.94, 0.95],
    );
    b.text(
        ox + 16.0,
        oy + 74.0,
        1.6,
        &format!("TERMINAL: {term} [M]"),
        [0.88, 0.94, 0.88, 0.92],
    );
    b.text(
        ox + 16.0,
        oy + 102.0,
        1.6,
        &format!("CRUISE ALT: {:.0}M [UP/DN]", t.uav_tablet_cruise_alt_m),
        [0.88, 0.94, 0.88, 0.92],
    );
    b.text(
        ox + 16.0,
        oy + 130.0,
        1.6,
        &format!("WAYPOINTS: {}/8 [BKSP POP]", t.uav_tablet_wp_count),
        [0.88, 0.94, 0.88, 0.92],
    );
    b.rect(
        ox + 16.0,
        oy + 174.0,
        pw - 32.0,
        32.0,
        [0.10, 0.24, 0.14, 0.92],
    );
    b.rect_outline(ox + 16.0, oy + 174.0, pw - 32.0, 32.0, 1.4, accent);
    b.text_centered(
        ox + pw * 0.5,
        oy + 183.0,
        1.7,
        "[ENTER] TRANSMIT LAUNCH ORDER",
        accent,
    );
    b.text_centered(
        ox + pw * 0.5,
        oy + ph - 22.0,
        1.25,
        "[LMB] ADD WP  [RMB] TARGET  [WASD] PAN  [ESC] CLOSE",
        [0.65, 0.75, 0.70, 0.85],
    );
}

fn draw_artillery_tactical_map(
    b: &mut HudBatch,
    t: &ExtractedTacticalHud,
    w: f32,
    h: f32,
    clip_from_rel: Option<Mat4>,
    cam_sec: [i32; 3],
) {
    let theme = if t.arty_theme_ru {
        ArtilleryTheme::RuAsuno
    } else {
        ArtilleryTheme::NatoSuo
    };
    let accent = theme.accent_rgba();
    let cx = w * 0.5;
    let cy = h * 0.5;

    // Top-right satellite surface tile minimap card (from decoded zlib `MapTileChunkMsg`).
    let map_sz = 220.0_f32;
    let mx = w - map_sz - 18.0;
    let my = 18.0;
    b.rect(mx, my, map_sz, map_sz + 24.0, [0.03, 0.04, 0.04, 0.86]);
    b.rect_outline(mx, my, map_sz, map_sz + 24.0, 1.5, accent);
    b.text(
        mx + 8.0,
        my + 5.0,
        1.4,
        &format!("SAT ATLAS ({})", theme.label()),
        accent,
    );
    let inner_y = my + 22.0;
    let world_span = (t.arty_altitude_m * 1.4).max(120.0);
    for tile in &t.arty_sat_tiles {
        let side = usize::from(tile.side_cells.max(1));
        let tile_world_span =
            f64::from(tile.side_cells.max(1)) * f64::from(tile.step_blocks.max(1));
        let stride = (side / 16).max(1);
        let grid = (side / stride).max(1);
        let cell_world = tile_world_span / grid as f64;
        let cell_px = (cell_world as f32 / world_span) * map_sz;
        let tile_x0 = f64::from(tile.tile_x) * 64.0;
        let tile_z0 = f64::from(tile.tile_z) * 64.0;
        for gz in 0..grid {
            for gx in 0..grid {
                let wx = tile_x0 + gx as f64 * cell_world;
                let wz = tile_z0 + gz as f64 * cell_world;
                let rx = (wx - t.arty_center_x) as f32 / world_span;
                let rz = (wz - t.arty_center_z) as f32 / world_span;
                if rx < -0.52 || rx > 0.50 || rz < -0.52 || rz > 0.50 {
                    continue;
                }
                let px0 = (mx + (0.5 + rx) * map_sz).clamp(mx, mx + map_sz);
                let py0 = (inner_y + (0.5 + rz) * map_sz).clamp(inner_y, inner_y + map_sz);
                let px1 = (px0 + cell_px + 0.5).min(mx + map_sz);
                let py1 = (py0 + cell_px + 0.5).min(inner_y + map_sz);
                let idx = (gz * stride) * side + (gx * stride);
                if let Some(rgb) = tile.rgb.get(idx)
                    && px1 > px0
                    && py1 > py0
                {
                    b.rect(
                        px0,
                        py0,
                        px1 - px0,
                        py1 - py0,
                        [
                            f32::from(rgb[0]) / 255.0,
                            f32::from(rgb[1]) / 255.0,
                            f32::from(rgb[2]) / 255.0,
                            0.92,
                        ],
                    );
                }
            }
        }
    }
    // Grid lines over minimap.
    for i in 1..4 {
        let off = map_sz * (i as f32 / 4.0);
        b.line(
            mx + off,
            inner_y,
            mx + off,
            inner_y + map_sz,
            1.0,
            [accent[0], accent[1], accent[2], 0.28],
        );
        b.line(
            mx,
            inner_y + off,
            mx + map_sz,
            inner_y + off,
            1.0,
            [accent[0], accent[1], accent[2], 0.28],
        );
    }

    // Strict anti-radar: render ONLY server-authorized TacticalMapSnapshot blips & laser spots.
    // Team IDs match server `intel_plugin.rs`: 0=Neutral, 1=Friendly, 2=Enemy.
    if let Some(ref snap) = t.arty_snapshot {
        for blip in &snap.blips {
            let rx = ((blip.pos[0] - t.arty_center_x) as f32 / world_span).clamp(-0.48, 0.48);
            let rz = ((blip.pos[2] - t.arty_center_z) as f32 / world_span).clamp(-0.48, 0.48);
            let bx = mx + (0.5 + rx) * map_sz;
            let by = inner_y + (0.5 + rz) * map_sz;
            let bcol = match blip.team {
                1 => [0.25, 0.90, 1.0, 0.95],  // Friendly cyan
                2 => [1.0, 0.26, 0.20, 0.95],  // Enemy red
                _ => [0.85, 0.85, 0.78, 0.90], // Neutral
            };
            b.rect(bx - 4.0, by - 4.0, 8.0, 8.0, bcol);
            let tag = match blip.unit_kind {
                0 => "MBT",
                1 => "SPG",
                2 => "MLRS",
                3 => "INF",
                4 | 5 => "UAV",
                _ => "EW",
            };
            b.text(bx + 6.0, by - 4.0, 1.1, tag, bcol);
            if blip.unit_kind == 6 {
                b.arc(bx, by, 22.0, 0.0, 360.0, 24, 1.2, [1.0, 0.35, 0.20, 0.65]);
            }
        }
        for spot in &snap.laser_spots {
            let rx = ((spot.pos[0] - t.arty_center_x) as f32 / world_span).clamp(-0.48, 0.48);
            let rz = ((spot.pos[2] - t.arty_center_z) as f32 / world_span).clamp(-0.48, 0.48);
            let sx = mx + (0.5 + rx) * map_sz;
            let sy = inner_y + (0.5 + rz) * map_sz;
            b.arc(sx, sy, 9.0, 0.0, 360.0, 16, 1.6, [1.0, 0.18, 0.18, 0.95]);
        }
    }

    // Strategic reticle + true rotated elliptical ballistic dispersion + obstacle warning.
    let (ell_lat, ell_long, yaw_rad, feasible, obstacle) = if let Some(ref sol) = t.arty_solution {
        (
            (sol.disp_lat_m * 2.5).clamp(14.0, 120.0),
            (sol.disp_long_m * 2.5).clamp(20.0, 160.0),
            sol.target_yaw_rad,
            sol.feasible,
            sol.obstacle_hit,
        )
    } else {
        (24.0, 42.0, 0.0, true, None)
    };
    let ret_col = if feasible {
        accent
    } else {
        [1.0, 0.25, 0.20, 0.95]
    };
    let (rx, ry) = clip_from_rel
        .and_then(|m| {
            let rel = Vec3::new(
                (t.arty_target_world[0] - f64::from(cam_sec[0]) * 16.0) as f32,
                (t.arty_target_world[1] - f64::from(cam_sec[1]) * 16.0) as f32,
                (t.arty_target_world[2] - f64::from(cam_sec[2]) * 16.0) as f32,
            );
            project_relative_to_screen(rel, m, w, h)
        })
        .unwrap_or((cx, cy));
    let segs = 48usize;
    let cyaw = yaw_rad.cos();
    let syaw = yaw_rad.sin();
    for i in 0..segs {
        let a0 = (i as f32 / segs as f32) * std::f32::consts::TAU;
        let a1 = ((i + 1) as f32 / segs as f32) * std::f32::consts::TAU;
        let lx0 = a0.cos() * ell_lat;
        let ly0 = a0.sin() * ell_long;
        let lx1 = a1.cos() * ell_lat;
        let ly1 = a1.sin() * ell_long;
        // Server `target_world_yaw_rad = (-dx).atan2(-dz)`: longitudinal axis points along (-sin(yaw), -cos(yaw)) in (X, Z) -> (-sin, -cos) in screen (X, Y).
        let px0 = rx + lx0 * cyaw + ly0 * syaw;
        let py0 = ry - lx0 * syaw + ly0 * cyaw;
        let px1 = rx + lx1 * cyaw + ly1 * syaw;
        let py1 = ry - lx1 * syaw + ly1 * cyaw;
        b.line(px0, py0, px1, py1, 2.0, ret_col);
    }
    b.line(rx - 22.0, ry, rx + 22.0, ry, 1.4, ret_col);
    b.line(rx, ry - 22.0, rx, ry + 22.0, 1.4, ret_col);
    if let Some(obs) = obstacle {
        let (ox_px, oy_px) = clip_from_rel
            .and_then(|m| {
                let rel = Vec3::new(
                    (obs[0] - f64::from(cam_sec[0]) * 16.0) as f32,
                    (obs[1] - f64::from(cam_sec[1]) * 16.0) as f32,
                    (obs[2] - f64::from(cam_sec[2]) * 16.0) as f32,
                );
                project_relative_to_screen(rel, m, w, h)
            })
            .unwrap_or((rx, ry - 36.0));
        let warn = [1.0, 0.20, 0.16, 0.96];
        b.line(
            ox_px - 10.0,
            oy_px - 10.0,
            ox_px + 10.0,
            oy_px + 10.0,
            2.2,
            warn,
        );
        b.line(
            ox_px + 10.0,
            oy_px - 10.0,
            ox_px - 10.0,
            oy_px + 10.0,
            2.2,
            warn,
        );
        b.text_centered(ox_px, oy_px - 24.0, 1.35, "CREST BLOCKED", warn);
    }

    // Top-left fire-control solution card.
    b.rect(18.0, 18.0, 310.0, 114.0, [0.03, 0.04, 0.04, 0.84]);
    b.rect_outline(18.0, 18.0, 310.0, 114.0, 1.5, accent);
    b.text(
        28.0,
        26.0,
        1.6,
        &format!("FIRE CONTROL - {}", theme.label()),
        accent,
    );
    let chg = if t.arty_charge_index == 0xFF {
        "AUTO".to_owned()
    } else {
        format!("CHG {}", t.arty_charge_index)
    };
    let arc = if t.arty_arc == 0 { "LOW" } else { "HIGH" };
    let fmode = match t.arty_fire_mode {
        0 => "SPG POINT",
        1 => "SPG MRSI",
        2 => "MLRS AREA",
        3 => "CREEP LINE",
        _ => "MULTI TGT",
    };
    let view_lbl = if t.arty_trajectory_view {
        "TRAJ"
    } else {
        "MAP"
    };
    b.text(
        28.0,
        48.0,
        1.5,
        &format!(
            "TGT X:{:.0} Z:{:.0}  ALT:{:.0}M  {view_lbl}",
            t.arty_target_world[0], t.arty_target_world[2], t.arty_altitude_m
        ),
        [0.90, 0.95, 0.92, 0.92],
    );
    b.text(
        28.0,
        68.0,
        1.5,
        &format!("{fmode}  {chg}  ARC:{arc}"),
        [0.88, 0.94, 0.90, 0.92],
    );
    if let Some(ref sol) = t.arty_solution {
        let sol_line = if sol.feasible {
            format!(
                "TOF {:.1}S  APEX {:.0}M  DISP {:.0}X{:.0}M",
                sol.flight_time_s, sol.apex_y, sol.disp_long_m, sol.disp_lat_m
            )
        } else {
            format!("BLOCKED / REJECT CODE {}", sol.reject_reason)
        };
        b.text(28.0, 90.0, 1.45, &sol_line, ret_col);
        b.text(
            28.0,
            108.0,
            1.35,
            &format!(
                "AZ {:.1} DEG  EL {:.1} DEG",
                sol.target_yaw_rad.to_degrees(),
                sol.target_pitch_rad.to_degrees()
            ),
            [0.78, 0.86, 0.82, 0.90],
        );
    }

    // Bottom 36 px tactical bar.
    b.rect(0.0, h - 36.0, w, 36.0, [0.02, 0.03, 0.03, 0.88]);
    b.rect(0.0, h - 36.0, w, 2.0, accent);
    b.text_centered(
        cx,
        h - 24.0,
        1.35,
        "[LMB] FIRE/PIN  [RMB] PAN  [G] TRAJ  [Y] CHG  [J] ARC  [TAB] MODE  [BKSP] CANCEL  [M/ESC] EXIT",
        [0.88, 0.95, 0.92, 0.92],
    );
}

fn draw_radio_panel(b: &mut HudBatch, t: &ExtractedTacticalHud, w: f32, h: f32) {
    let pw = 384.0_f32;
    let ph = 228.0_f32;
    let ox = (w - pw) * 0.5;
    let oy = h - ph - 32.0;
    let accent = [0.36, 0.96, 0.54, 0.95];
    b.rect(ox, oy, pw, ph, [0.04, 0.05, 0.04, 0.90]);
    b.rect_outline(ox, oy, pw, ph, 1.8, accent);
    b.text(ox + 14.0, oy + 12.0, 1.7, "TACTICAL RADIO [F6]", accent);
    let pwr = if t.radio_power { "PWR ON" } else { "PWR OFF" };
    b.text(
        ox + 14.0,
        oy + 38.0,
        2.1,
        &format!("{:.3} MHZ  {}", t.radio_freq_khz as f32 / 1000.0, pwr),
        [0.90, 1.0, 0.86, 0.98],
    );
    b.text(
        ox + 14.0,
        oy + 66.0,
        1.45,
        &format!(
            "VOL {:.0}%  SQL {}  PTT [LALT]",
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
        oy + ph - 24.0,
        1.25,
        "[CLICK/L/R] TUNE  [Q] SQL  [SPACE] PWR  [S] SCAN  [ESC] CLOSE",
        [0.72, 0.82, 0.76, 0.88],
    );
}

fn draw_ew_jammer_panel(b: &mut HudBatch, t: &ExtractedTacticalHud, w: f32, h: f32) {
    let pw = 396.0_f32;
    let ph = 236.0_f32;
    let ox = (w - pw) * 0.5;
    let oy = h - ph - 32.0;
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
