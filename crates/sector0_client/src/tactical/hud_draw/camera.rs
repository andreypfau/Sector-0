//! Screen-space camera panels. The video signal is processed before this HUD pass.
use super::{ClientUavRecord, ExtractedTacticalHud, FpvLinkTelemetryMsg, HudBatch, UavCameraKind};
use sector0_protocol::messages::UAV_FLAG_FLIR_FEED;

type Color = [f32; 4];

const INK: Color = [0.02, 0.035, 0.045, 0.82];
const WHITE: Color = [0.94, 0.98, 0.96, 1.];
const AMBER: Color = [1., 0.77, 0.32, 1.];
const RED: Color = [1., 0.4, 0.28, 1.];

fn thermal(t: &ExtractedTacticalHud, rec: &ClientUavRecord) -> bool {
    // Same sources as sync_uav_render_fx, including a server-selected image mode.
    t.uav_flir || (rec.flags & UAV_FLAG_FLIR_FEED) != 0
}

pub(super) fn accent(t: &ExtractedTacticalHud, rec: &ClientUavRecord) -> Color {
    if thermal(t, rec) {
        return [0.45, 0.91, 1., 1.];
    }
    match UavCameraKind::from_spec_id(&rec.spec_id) {
        UavCameraKind::FpvQuad => WHITE,
        UavCameraKind::MavicGimbal => [0.53, 0.95, 0.86, 1.],
        UavCameraKind::PumaGimbal => [0.95, 0.91, 0.74, 1.],
        _ => [0.75, 0.90, 0.60, 1.],
    }
}

pub(super) fn draw_uav_signal_lost(b: &mut HudBatch, w: f32, h: f32, waiting: bool) {
    // Opaque even with the post chain disabled. Never show the terrain,
    // a stale marker, or the player's view behind an interrupted stream.
    b.rect(0., 0., w, h, [0.009, 0.014, 0.018, 1.]);
    let s = font_scale(w, h);
    let mid = (w * 0.5).round();
    let y = (h * 0.5 - 12. * s).round();
    let width = 148. * s;
    let x = mid - width * 0.5;
    b.rect(x, y, width, 24. * s, [0.026, 0.039, 0.046, 1.]);
    b.rect(x, y, 2. * s, 24. * s, RED);
    for i in 0..4 {
        let bar = (i + 1) as f32 * 2.;
        b.rect(
            x + (12. + 4. * i as f32) * s,
            y + (16. - bar) * s,
            2. * s,
            bar * s,
            RED,
        );
    }
    b.text(x + 38. * s, y + 8. * s, s, "НЕТ ВИДЕОСИГНАЛА", WHITE);
    if waiting {
        let mut screen = Screen {
            batch: b,
            left: 0.,
            right: w,
            s,
        };
        screen.label(
            Edge::Middle,
            y + 28. * s,
            "ОЖИДАНИЕ СВЯЗИ",
            [0.56, 0.66, 0.69, 1.],
        );
        screen.label(Edge::Middle, h - 26. * s, "[I] ВЫХОД", WHITE);
    }
}

// One logical pixel per atlas texel, even on a 320x240 display.
fn font_scale(w: f32, h: f32) -> f32 {
    (w / 640.).min(h / 360.).round().clamp(1., 5.)
}

enum Edge {
    Left,
    Middle,
    Right,
}

struct Screen<'a> {
    batch: &'a mut HudBatch,
    left: f32,
    right: f32,
    s: f32,
}

impl Screen<'_> {
    fn label(&mut self, edge: Edge, y: f32, text: &str, color: Color) {
        let s = self.s;
        let width = (text.chars().count() as f32 * 6. + 10.) * s;
        let x = match edge {
            Edge::Left => self.left,
            Edge::Middle => ((self.left + self.right - width) * 0.5).round(),
            Edge::Right => self.right - width,
        };
        self.batch.rect(x, y, width, 15. * s, INK);
        self.batch.text(x + 5. * s, y + 4. * s, s, text, color);
    }

    #[allow(clippy::too_many_arguments)]
    fn sensor_with_zoom(
        &mut self,
        edge: Edge,
        y: f32,
        text: &str,
        color: Color,
        kind: UavCameraKind,
        live_zoom: f32,
        stripe: Option<Edge>,
    ) {
        let max_z = kind.max_zoom();
        let has_bar = max_z > 1.0 && live_zoom.is_finite() && live_zoom > 0.0;
        let s = self.s;
        let width = (text.chars().count() as f32 * 6. + 10.) * s;
        let x = match edge {
            Edge::Left => self.left,
            Edge::Middle => ((self.left + self.right - width) * 0.5).round(),
            Edge::Right => self.right - width,
        };
        self.batch.rect(x, y, width, 15. * s, INK);
        if let Some(side) = stripe {
            let sx = match side {
                Edge::Right => x + width - 2. * s,
                Edge::Left | Edge::Middle => x,
            };
            self.batch.rect(sx, y, 2. * s, 15. * s, color);
        }
        let text_y = if has_bar { y + 3. * s } else { y + 4. * s };
        self.batch.text(x + 5. * s, text_y, s, text, color);
        if has_bar {
            let track_x = x + 5. * s;
            let track_w = (width - 10. * s).max(4. * s);
            let track_y = y + 12. * s;
            let track_h = 2. * s;
            self.batch
                .rect(track_x, track_y, track_w, track_h, [0.22, 0.28, 0.32, 0.88]);
            let log_max = max_z.ln().max(1e-4);
            let ratio = (live_zoom.clamp(1.0, max_z).ln() / log_max).clamp(0.0, 1.0);
            let fill_w = (track_w * ratio).round();
            if fill_w > 0.0 {
                self.batch.rect(track_x, track_y, fill_w, track_h, color);
            }
            for &preset in kind.zoom_levels() {
                if preset <= 1.0 || preset >= max_z {
                    continue;
                }
                let frac = (preset.ln() / log_max).clamp(0.0, 1.0);
                let tx = (track_x + (track_w - s) * frac).round();
                self.batch
                    .rect(tx, track_y, s, track_h, [0.70, 0.78, 0.80, 0.75]);
            }
            let pip_x = (track_x + (track_w - 2. * s) * ratio).round();
            self.batch.rect(pip_x, y + 11. * s, 2. * s, 3. * s, WHITE);
        }
    }

    fn meters(&mut self, y: f32, tel: Option<&FpvLinkTelemetryMsg>, accent: Color) {
        let Some(tel) = tel else { return };
        let s = self.s;
        for (battery, amount) in [(false, tel.link_q), (true, tel.battery_ratio)] {
            if !amount.is_finite() {
                continue;
            }
            let x = self.right - if battery { 47. } else { 96. } * s;
            let v = amount.clamp(0., 1.);
            let tone = if v < 0.17 {
                RED
            } else if v < 0.35 {
                AMBER
            } else {
                accent
            };
            let b = &mut self.batch;
            b.rect(x, y, 47. * s, 15. * s, INK);
            b.text_right(
                x + 43. * s,
                y + 4. * s,
                s,
                &format!("{:.0}%", 100. * v),
                tone,
            );
            if battery {
                b.rect_outline(x + 4. * s, y + 4. * s, 11. * s, 7. * s, s, WHITE);
                b.rect(x + 15. * s, y + 6. * s, s, 3. * s, WHITE);
                b.rect(x + 6. * s, y + 6. * s, (7. * v).round() * s, 3. * s, tone);
            } else {
                for i in 0..4 {
                    let bar = (i + 1) as f32 * 2.;
                    let color = if (i as f32) < v * 4. {
                        tone
                    } else {
                        [0.36, 0.42, 0.46, 1.]
                    };
                    b.rect(
                        x + (4. + 3. * i as f32) * s,
                        y + (11. - bar) * s,
                        2. * s,
                        bar * s,
                        color,
                    );
                }
            }
        }
    }

    fn stick(&mut self, x: f32, y: f32, [u, v]: [f32; 2]) {
        if !u.is_finite() || !v.is_finite() {
            return;
        }
        let s = self.s;
        let line = [0.88, 0.96, 0.9, 0.55];
        self.batch
            .rect(x, y, 33. * s, 33. * s, [0.02, 0.03, 0.04, 0.48]);
        self.batch.rect(x, y + 16. * s, 33. * s, s, line);
        self.batch.rect(x + 16. * s, y, s, 33. * s, line);
        self.batch.rect(
            x + (15. + u.clamp(-1., 1.) * 14.).round() * s,
            y + (15. - v.clamp(-1., 1.) * 14.).round() * s,
            3. * s,
            3. * s,
            AMBER,
        );
    }
}

pub(super) fn draw_panels(
    b: &mut HudBatch,
    t: &ExtractedTacticalHud,
    rec: &ClientUavRecord,
    w: f32,
    h: f32,
) {
    use Edge::{Left, Middle, Right};

    let kind = UavCameraKind::from_spec_id(&rec.spec_id);
    let tel = t.uav_telemetry.as_ref();
    let s = font_scale(w, h);
    let gap = 18. * s;
    let pad = (w.min(h) * 0.035).round().max(8. * s);
    let top = pad;
    let bottom = h - pad - 15. * s;
    let mid = (h * 0.5).round();
    let right = w - pad;
    let mut screen = Screen {
        batch: b,
        left: pad,
        right,
        s,
    };
    let accent = accent(t, rec);
    let mode = if t.uav_nadir {
        "НАДИР"
    } else if t.uav_ground_lock {
        "ФИКСАЦИЯ"
    } else {
        "СВОБОДНАЯ КАМЕРА"
    };
    let mut sensor = if thermal(t, rec) { "FLIR" } else { "EO" }.to_owned();
    if kind.max_zoom() > 1.0 && t.uav_zoom.is_finite() && t.uav_zoom > 0. {
        sensor.push_str(&format!("  {:.1}X", t.uav_zoom.clamp(1.0, kind.max_zoom())));
    }
    let hint = match kind {
        UavCameraKind::MavicGimbal => {
            screen.label(Left, top, kind.label(), WHITE);
            screen.meters(top, tel, accent);
            screen.label(Left, top + gap, mode, WHITE);
            screen.sensor_with_zoom(
                Left,
                mid - 7. * s,
                &sensor,
                accent,
                kind,
                t.uav_zoom,
                Some(Left),
            );
            if w < 640. {
                "[WASD] ПОЛЁТ  [Z] ЗУМ  [I] ВЫХОД"
            } else {
                "[WASD/SPACE] ПОЛЁТ  [Z] ЗУМ  [K] FLIR  [TAB] НАДИР  [ЛКМ] СБРОС  [R] ДОМОЙ  [I] ВЫХОД"
            }
        }
        UavCameraKind::FpvQuad => {
            let mode = if t.uav_acro { "ACRO" } else { "STAB" };
            screen.label(Left, top, &format!("{}  {mode}", kind.label()), WHITE);
            screen.label(
                Left,
                top + gap,
                if t.uav_motors_armed {
                    "АКТИВЕН"
                } else {
                    "ОЖИДАНИЕ"
                },
                WHITE,
            );
            screen.meters(top, tel, WHITE);
            if tel.is_some() {
                let y = bottom - 3. * gap;
                screen.stick(pad, y, t.uav_stick_left);
                screen.stick(right - 33. * s, y, t.uav_stick_right);
            }
            if w < 640. {
                "[W/S] ГАЗ  [A/D] КУРС  [I] ВЫХОД"
            } else {
                "[W/S] ГАЗ  [A/D] КУРС  [МЫШЬ] КРЕН/ТАНГАЖ  [N] МОТОРЫ  [TAB] ACRO/STAB  [ЛКМ] ПОДРЫВ  [I] ВЫХОД"
            }
        }
        UavCameraKind::PumaGimbal => {
            for (x, dx) in [(pad - 4. * s, 20. * s), (right + 4. * s, -20. * s)] {
                for (y, dy) in [(top - 4. * s, 20. * s), (h - top + 4. * s, -20. * s)] {
                    screen.batch.rect(x.min(x + dx), y, dx.abs(), s, accent);
                    screen.batch.rect(x, y.min(y + dy), s, dy.abs(), accent);
                }
            }
            screen.label(Left, top, kind.label(), WHITE);
            screen.sensor_with_zoom(Right, top, &sensor, accent, kind, t.uav_zoom, Some(Right));
            screen.label(Left, bottom - 2. * gap, mode, WHITE);
            screen.meters(bottom - 2. * gap, tel, accent);
            if w < 640. {
                "[SPACE] ФИКС  [Z] ЗУМ  [I] ВЫХОД"
            } else {
                "[SPACE] ФИКС  [Z] ЗУМ  [K] FLIR  [V] ДАЛЬНОМЕР  [X] МЕТКА  [I] ВЫХОД"
            }
        }
        UavCameraKind::LancetNose | UavCameraKind::ShahedNose => {
            screen.label(Left, top, kind.label(), accent);
            screen.label(Left, top + gap, "БОРТОВАЯ КАМЕРА", WHITE);
            screen.meters(top, tel, accent);
            screen.sensor_with_zoom(
                Left,
                bottom - 2. * gap,
                &sensor,
                WHITE,
                kind,
                t.uav_zoom,
                None,
            );
            if kind.max_zoom() > 1.0 {
                "[ЛКМ/SPACE] ЗАХВАТ  [C] СБРОС  [Z] ЗУМ  [I] ВЫХОД"
            } else {
                "[ЛКМ/SPACE] ЗАХВАТ  [C] СБРОС  [I] ВЫХОД"
            }
        }
    };
    if t.heading.is_finite() {
        let hdg = t.heading.round().rem_euclid(360.) as u32;
        screen.label(Middle, top, &format!("{hdg:03}°"), WHITE);
    }
    let pos = rec.render_pose().pos;
    if pos.is_finite() {
        let grid = format!("XYZ  {:.0}  {:.0}  {:.0}", pos.x, pos.y, pos.z);
        screen.label(Left, bottom - gap, &grid, WHITE);
    }
    if let Some(tel) = tel {
        let speed = rec.vel[0].hypot(rec.vel[2]) * 3.6;
        if tel.agl_altitude_m.is_finite() && speed.is_finite() {
            let row = if kind == UavCameraKind::MavicGimbal {
                mid - 7. * s
            } else {
                bottom - gap
            };
            screen.label(
                Right,
                row,
                &format!("{:.0} М  {speed:.0} КМ/Ч", tel.agl_altitude_m.max(0.)),
                WHITE,
            );
        }
        let mut status = if tel.fiber_optic && tel.fiber_used_m.is_finite() {
            format!("КАБЕЛЬ {:.0} М", tel.fiber_used_m)
        } else if !tel.fiber_optic && tel.jammer_intensity.is_finite() && tel.jammer_intensity > 0.
        {
            format!("ПОМЕХИ {:.0}%", 100. * tel.jammer_intensity)
        } else {
            String::new()
        };
        if tel.remaining_drops > 0 {
            status.push_str(&format!("  ОСТ. {}", tel.remaining_drops));
        }
        if !status.is_empty() {
            screen.label(
                Right,
                top + gap,
                status.trim(),
                if tel.jammer_intensity > 0.35 {
                    AMBER
                } else {
                    WHITE
                },
            );
        }
        if tel.optical_lock_vehicle_id != 0 {
            screen.label(
                Middle,
                top + 2. * gap,
                &format!("ФИКСАЦИЯ {}", tel.optical_lock_vehicle_id),
                AMBER,
            );
        }
    }
    screen.label(Middle, bottom, hint, WHITE);
}
