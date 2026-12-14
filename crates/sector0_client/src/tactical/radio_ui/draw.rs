//! HUD output for the LCD plane and the two dashboard themes.

use super::*;
use crate::render::hud_2d::HudBatch;
use sector0_data::vehicle::CabRadioStyle;

#[derive(Clone, Debug)]
pub(crate) struct Display {
    panel: Panel,
    model: Option<Arc<model::Model>>,
    station: Station,
    tx: bool,
    time: f32,
}

impl RadioUi {
    pub fn display(&self, tx: bool, time: f32) -> Option<Display> {
        let panel = self.panel?;
        let station = self.station(panel)?.clone();
        Some(Display {
            panel,
            model: self.model.clone(),
            station,
            tx,
            time,
        })
    }
}

type Color = [f32; 4];
const DARK: Color = [0.025, 0.035, 0.032, 1.];
const OFF: Color = [0.10, 0.14, 0.115, 1.];
const GREEN: Color = [0.64, 0.97, 0.45, 1.];
const AMBER: Color = [1., 0.70, 0.25, 1.];
const RED: Color = [1., 0.29, 0.15, 1.];
const CYAN: Color = [0.37, 0.92, 1., 1.];
const LABEL: Color = [0.77, 0.80, 0.74, 1.];

const LED_IDLE: Color = [0.180, 0.784, 0.345, 1.];
const LED_RX: Color = [0.361, 1.0, 0.518, 1.];
const LED_TX: Color = [1.0, 0.204, 0.165, 1.];
const LED_JAM_HI: Color = [1.0, 0.596, 0.125, 1.];
const LED_JAM_LO: Color = [0.392, 0.204, 0.031, 1.];

fn alpha([r, g, b, _]: Color, a: f32) -> Color {
    [r, g, b, a]
}

fn bar(b: &mut HudBatch, x: f32, y: f32, w: f32, h: f32, ratio: f32, color: Color) {
    for i in 0..6 {
        let lit = (ratio * 6.).round() > i as f32;
        b.rect(
            x + i as f32 * (w + 1.),
            y,
            w,
            h,
            if lit { color } else { OFF },
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn wave(
    b: &mut HudBatch,
    s: &Station,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    thickness: f32,
    color: Color,
) {
    let factor = (s.rx * 10.).clamp(0., 1.);
    let mut prev = Vec2::new(x, y);
    for (i, sample) in s.wave.iter().enumerate() {
        let next = Vec2::new(
            x + (i + 1) as f32 * w / s.wave.len() as f32,
            y - (sample * 2.7).clamp(-1., 1.) * factor * h,
        );
        b.line(prev.x, prev.y, next.x, next.y, thickness, color);
        prev = next;
    }
}

#[allow(clippy::too_many_arguments)]
fn mini_wave(
    b: &mut HudBatch,
    s: &Station,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    tx: bool,
    jammer_01: f32,
    time: f32,
    primary: Color,
) {
    let trace = if jammer_01 >= 0.35 || tx { RED } else { primary };
    b.rect(x, y - 0.3, w, 0.6, alpha(primary, 0.22));
    let factor = (s.rx * 10.).clamp(0., 1.);
    let count = s.wave.len();
    let mut prev = Vec2::new(x, y);
    for i in 0..count {
        let mut sample = if tx {
            0.55 * (time * 28. + i as f32 * 0.42).sin()
                + 0.25 * (time * 67. + i as f32 * 0.9).sin()
        } else {
            (s.wave[i] * 2.7).clamp(-1., 1.) * factor
        };
        if jammer_01 >= 0.25 {
            let saw = (((i as i32 * 7 + (time * 45.) as i32) & 7) as f32 / 3.5) - 1.;
            sample = (sample * (1. - jammer_01 * 0.45) + saw * jammer_01 * 0.7).clamp(-1., 1.);
        }
        let next = Vec2::new(x + (i + 1) as f32 * w / count as f32, y - sample * h);
        b.line(prev.x, prev.y, next.x, next.y, 0.75, trace);
        prev = next;
    }
}

fn digits(b: &mut HudBatch, center: f32, y: f32, scale: f32, freq: u32, color: Color) {
    let mhz = freq as f32 / 1000.;
    let label = if freq.is_multiple_of(100) {
        format!("{mhz:.1}")
    } else {
        format!("{mhz:.2}")
    };
    let width = label
        .chars()
        .map(|ch| if ch == '.' { 2. } else { 5. })
        .sum::<f32>()
        - 1.;
    let mut x = center - width * scale * 0.5;
    for ch in label.chars() {
        let mask: u8 = match ch {
            '0' => 0x3f,
            '1' => 0x06,
            '2' => 0x5b,
            '3' => 0x4f,
            '4' => 0x66,
            '5' => 0x6d,
            '6' => 0x7d,
            '7' => 0x07,
            '8' => 0x7f,
            '9' => 0x6f,
            _ => {
                b.rect(x, y + 6. * scale, scale, scale, color);
                x += scale * 2.;
                continue;
            }
        };
        let segments = [
            (0.5, 0., 3., 0.9),
            (3., 0.5, 0.9, 2.8),
            (3., 3.7, 0.9, 2.8),
            (0.5, 6.1, 3., 0.9),
            (0., 3.7, 0.9, 2.8),
            (0., 0.5, 0.9, 2.8),
            (0.5, 3.05, 3., 0.9),
        ];
        for (i, (dx, dy, w, h)) in segments.into_iter().enumerate() {
            let ink = if mask & (1 << i) != 0 {
                color
            } else {
                alpha(color, 0.13)
            };
            b.rect(x + dx * scale, y + dy * scale, w * scale, h * scale, ink);
        }
        x += 5. * scale;
    }
}

fn transform(batch: &mut HudBatch, base: usize, f: impl Fn(Vec2) -> Vec2) {
    if let Some(vertices) = batch.verts.get_mut(base..) {
        for v in vertices {
            v.pos_px = f(Vec2::from(v.pos_px)).to_array();
        }
    }
}

impl Display {
    pub(crate) fn draw(&self, b: &mut HudBatch, w: f32, h: f32) {
        let p = self.panel;
        let size = Vec2::new(w, h);
        let t = p.lift();
        if let Some(cab) = p.cab {
            b.rect(0., 0., w, h, [0., 0., 0., t * 0.52]);
            let layout = cab.layout(size, t);
            let base = b.verts.len();
            self.dashboard(b, cab.style);
            transform(b, base, |v| layout.screen(v));
        } else if let Some(model) = self.model.as_deref() {
            if let Some([a, c, d]) = p.pose.lcd(model, size) {
                let base = b.verts.len();
                self.lcd(b);
                transform(b, base, |v| {
                    a + (c - a) * (v.x / 66.) + (d - a) * (v.y / 32.)
                });
            }
            if let Some(pt) = p.pose.led(model, size)
                && self.station.tune.power
            {
                let r = h / 190. * p.zoom;
                let jam = self
                    .station
                    .spectrum
                    .as_ref()
                    .is_some_and(|s| s.jammer_01 >= 0.35);
                let color = if jam {
                    if ((self.time / 0.18) as u32) & 1 == 0 {
                        LED_JAM_HI
                    } else {
                        LED_JAM_LO
                    }
                } else if self.tx {
                    LED_TX
                } else if self.station.receiving() {
                    LED_RX
                } else {
                    LED_IDLE
                };
                b.rect(pt.x - r, pt.y - r, 2. * r, 2. * r, color);
            }
        }
    }

    fn lcd(&self, b: &mut HudBatch) {
        let s = &self.station;
        if !s.tune.power {
            b.rect(0., 0., 66., 32., [0.07, 0.10, 0.08, 1.]);
            for i in 0..6 {
                b.rect(
                    2. + i as f32 * 2.,
                    1.,
                    1.,
                    12. - i as f32 * 2.,
                    alpha(LABEL, 0.08),
                );
            }
            return;
        }
        let jammer = s.spectrum.as_ref().map_or(0., |s| s.jammer_01);
        let jam = jammer >= 0.4;
        let color = if jam { AMBER } else { GREEN };
        b.rect(
            0.,
            0.,
            66.,
            32.,
            if jam {
                [0.13, 0.10, 0.06, 1.]
            } else {
                [0.09, 0.17, 0.10, 1.]
            },
        );
        b.rect_outline(0., 0., 66., 32., 0.6, DARK);
        let rx = s.receiving();
        let status = if self.tx {
            "TX"
        } else if rx {
            "RX"
        } else {
            "--"
        };
        b.text(3., 1.5, 0.68, status, if self.tx { RED } else { color });
        if s.tune.squelch {
            b.rect(14., 3., 5., 3., AMBER);
            b.rect_outline(15., 1., 3., 3., 0.8, AMBER);
        }
        if s.tune.scanning {
            b.text(
                21.,
                1.5,
                0.64,
                "SCAN",
                alpha(CYAN, 0.7 + 0.3 * (self.time * 12.).sin()),
            );
        } else if self.locked() {
            b.text(21., 1.5, 0.64, "LOCK", CYAN);
        }
        if s.vol_timer > 0. {
            bar(b, 39., 2., 3., 4., s.tune.volume, color);
        }
        digits(
            b,
            33.,
            7.5,
            1.9,
            s.tune.freq,
            if self.tx { RED } else { color },
        );
        mini_wave(b, s, 3., 26., 44., 3.4, self.tx, jammer, self.time, color);
        let q = s.spectrum.as_ref().map_or(0., |s| s.signal_q);
        let lit_bars = if self.tx {
            5
        } else if jammer >= 0.55 {
            if ((self.time * 6.) as u32) & 1 == 0 {
                5
            } else {
                1
            }
        } else {
            (q * 5.).round().clamp(0., 5.) as usize
        };
        let bar_col = if self.tx || jammer >= 0.45 {
            RED
        } else {
            color
        };
        for i in 0..5 {
            let h = 2. + i as f32 * 1.4;
            b.rect(
                49. + i as f32 * 3.,
                30. - h,
                2.,
                h,
                if i < lit_bars {
                    bar_col
                } else {
                    alpha(color, 0.15)
                },
            );
        }
    }

    fn locked(&self) -> bool {
        self.station.locked()
    }

    fn dashboard(&self, b: &mut HudBatch, style: CabRadioStyle) {
        let t = self.station.tune;
        let analog = style == CabRadioStyle::RuAnalogAmber;
        let (color, plate, rim) = if analog {
            (AMBER, [0.22, 0.235, 0.18, 1.], [0.44, 0.45, 0.33, 1.])
        } else {
            (GREEN, [0.12, 0.15, 0.15, 1.], [0.27, 0.33, 0.32, 1.])
        };
        b.rect(4., 6., 384., 228., [0., 0., 0., 0.55]);
        b.rect(0., 0., 384., 228., DARK);
        b.rect(2., 2., 380., 222., rim);
        b.rect(4., 4., 376., 218., plate);
        b.rect_outline(6., 6., 372., 214., 1., alpha(DARK, 0.42));
        for x in [9., 375.] {
            for y in [9., 219.] {
                b.rect(x - 3., y - 3., 6., 7., DARK);
                b.rect(x - 2., y - 2., 4., 4., rim);
                b.line(x - 2., y + 1., x + 2., y - 1., 1., DARK);
            }
        }
        for i in 0..6 {
            b.rect(19., 164. + i as f32 * 6., 54., 3., DARK);
            b.rect(19., 167. + i as f32 * 6., 54., 1., rim);
        }
        self.analyzer(b, color, analog);
        let jam = self
            .station
            .spectrum
            .as_ref()
            .is_some_and(|s| s.jammer_01 >= 0.45);
        b.rect(
            294.,
            19.,
            5.,
            5.,
            if !t.power {
                DARK
            } else if jam {
                RED
            } else if self.locked() {
                CYAN
            } else {
                OFF
            },
        );
        b.text(304., 18., 1., "LOCK", LABEL);
        b.rect(289., 30., 80., 36., DARK);
        b.rect(291., 32., 76., 32., alpha(color, 0.045));
        digits(
            b,
            329.,
            39.,
            2.4,
            if t.power { t.freq } else { 88_800 },
            if t.power { color } else { OFF },
        );
        b.text_centered(329., 72., 1.1, if analog { "МГЦ" } else { "MHZ" }, LABEL);
        bar(
            b,
            20.,
            140.,
            6.,
            8.,
            if t.power { t.volume } else { 0. },
            color,
        );
        for (c, x, y, w, h) in cab::BUTTONS {
            let (label, on) = match c {
                Control::Power => ("PWR", t.power),
                Control::Minus => ("-", false),
                Control::Plus => ("+", false),
                Control::Scan => ("SCAN", t.power && t.scanning),
                Control::Mute => ("MUTE", t.power && t.volume <= 0.005),
                _ => continue,
            };
            let depth = if self.panel.last_press == Some(c) {
                self.panel.press_depth
            } else {
                0.
            };
            let drop = depth * 2.5 + f32::from(on);
            let bright = if self.panel.hover == Some(c) {
                LABEL
            } else {
                rim
            };
            b.rect(x - 1., y - 1., w + 2., h + 4., DARK);
            b.rect(x, y + drop, w, h - 2., bright);
            b.rect(
                x + 1.,
                y + 1. + drop,
                w - 2.,
                h - 4.,
                [0.09, 0.11, 0.10, 1.],
            );
            let lit = if on {
                color
            } else if t.power || c == Control::Power {
                LABEL
            } else {
                rim
            };
            b.text_centered(x + w * 0.5, y + 6. + drop, 1.38, label, lit);
            b.rect(
                x + w * 0.5 - 5.,
                y + h - 6. + drop,
                10.,
                2.,
                if on { color } else { OFF },
            );
        }
        for (part, center, radius) in cab::KNOBS {
            let value = if part == Control::Volume {
                self.panel.knob_vol
            } else {
                self.panel.needle
            };
            let outline = if self.panel.hover == Some(part) {
                color
            } else {
                rim
            };
            for i in 0..=18 {
                let dir = Vec2::from_angle((135. + i as f32 * 15.).to_radians());
                let p = center + dir * (radius + 3.);
                let q = center + dir * (radius + if i % 3 == 0 { 7. } else { 5. });
                b.line(p.x, p.y, q.x, q.y, 1., LABEL);
            }
            let x = center.x;
            let y = center.y;
            b.annulus([x, y + 2.], 0., radius + 1.5, DARK);
            b.annulus([x, y], 0., radius, outline);
            b.annulus([x, y], 0., radius - 1.6, [0.085, 0.094, 0.085, 1.]);
            b.annulus([x, y], 0., radius - 6., [0.17, 0.185, 0.17, 1.]);
            b.annulus([x, y + 0.9], 0., radius - 7., [0.12, 0.132, 0.12, 1.]);
            for i in 0..24 {
                let dir = Vec2::from_angle((i as f32 * 15. + value * 270.).to_radians());
                let at = center + dir * (radius - 4.);
                b.rect(at.x - 0.8, at.y - 0.8, 1.6, 1.6, rim);
            }
            let dir = Vec2::from_angle((135. + value * 270.).to_radians());
            let p = center + dir * 3.;
            let q = center + dir * (radius - 2.);
            b.line(p.x, p.y, q.x, q.y, 2.1, if t.power { color } else { LABEL });
            b.text_centered(
                x,
                y + radius + 7.,
                1.1,
                if part == Control::Volume {
                    "VOL"
                } else {
                    "FREQ"
                },
                LABEL,
            );
        }
    }

    fn analyzer(&self, b: &mut HudBatch, color: Color, analog: bool) {
        let s = &self.station;
        b.rect(82., 14., 200., 146., DARK);
        b.rect_outline(84., 16., 196., 142., 1., alpha(LABEL, 0.28));
        if !s.tune.power {
            return;
        }
        b.rect(86., 18., 192., 138., alpha(color, 0.05));
        for i in 0..11 {
            b.rect(92. + 18. * i as f32, 23., 0.45, 125., alpha(color, 0.18));
        }
        for i in 0..8 {
            b.rect(92., 23. + 18. * i as f32, 180., 0.45, alpha(color, 0.18));
        }
        if let Some(snapshot) = &s.spectrum {
            for band in &snapshot.jammed_bands {
                let x = 92.
                    + normalized(band.center_khz.saturating_sub(u32::from(band.half_bw_khz)))
                        * 180.;
                let end = 92.
                    + normalized(band.center_khz.saturating_add(u32::from(band.half_bw_khz)))
                        * 180.;
                b.rect(
                    x,
                    23.,
                    end - x,
                    51.,
                    alpha(RED, 0.35 * f32::from(band.intensity_u8) / 255.),
                );
            }
            for peak in &snapshot.peaks {
                let x = 92. + 180. * normalized(peak.freq_khz);
                let h = 48. * f32::from(peak.strength_u8) / 255.;
                b.rect(x - 2., 74. - h * 0.7, 4., h * 0.7, alpha(color, 0.24));
                b.rect(x - 0.7, 74. - h, 1.4, h, color);
            }
        }
        let needle = 92. + 180. * self.panel.needle;
        b.rect(92., 74., 180., 1., color);
        for i in 0..=40 {
            b.rect(
                92. + i as f32 * 4.5,
                75.,
                0.65,
                if i % 5 == 0 { 6. } else { 3. },
                color,
            );
        }
        for (x, label) in [
            (92., "30"),
            (137., "49.5"),
            (182., "69"),
            (227., "88.5"),
            (272., "108"),
        ] {
            b.text_centered(x, 84., 0.85, label, color);
        }
        b.rect(needle - 0.7, 21., 1.4, 61., if analog { RED } else { CYAN });
        b.rect(needle - 2.5, 21., 5., 2., if analog { RED } else { CYAN });
        b.rect(92., 97., 180., 0.7, alpha(color, 0.7));
        wave(b, s, 92., 123., 180., 20., 2.7, alpha(color, 0.18));
        wave(b, s, 92., 123., 180., 20., 0.9, color);
        let signal = s.spectrum.as_ref().map_or(0., |v| v.signal_q);
        bar(b, 92., 146., 5., 3., signal, color);
        b.text_right(
            272.,
            143.,
            0.85,
            if s.tune.scanning {
                "SCAN"
            } else if self.locked() {
                "LOCK"
            } else if s.rx > 0. {
                "RX"
            } else {
                "---"
            },
            color,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_cab_themes_and_the_lcd_render_bounded_finite_vertices() {
        let size = Vec2::new(1024., 576.);
        let mut ui = RadioUi {
            size,
            ..Default::default()
        };
        ui.model = Some(Arc::new(
            model::Model::load(&crate::vehicle::catalog::default_assets_root()).unwrap(),
        ));
        ui.hand.tune.power = true;
        let mut panel = Panel::new(None, false, false);
        panel.phase = 1.;
        panel
            .pose
            .place(ui.model.as_ref().unwrap(), size, false, 1., Vec2::ZERO, 1.);
        for theme in [
            None,
            Some(CabRadioStyle::RuAnalogAmber),
            Some(CabRadioStyle::UsaTacticalGreen),
        ] {
            panel.cab = theme.map(|style| Cab {
                id: 8,
                style,
                anchor: Vec2::splat(0.5),
                size: 0.25,
                aimed: true,
            });
            ui.panel = Some(panel);
            ui.cabs.insert(8, ui.hand.clone());
            let mut batch = HudBatch::new();
            ui.display(false, 0.)
                .unwrap()
                .draw(&mut batch, size.x, size.y);
            assert!(batch.verts.len() > 200 && batch.verts.len() < 30_000);
            assert!(batch.verts.iter().all(|v| {
                let p = Vec2::from(v.pos_px);
                p.is_finite() && p.min_element() >= 0. && p.cmple(size).all()
            }));
        }
    }

    #[test]
    fn lcd_tx_draws_live_red_wave_and_full_s_meter_and_idle_led_is_green() {
        let size = Vec2::new(1280., 720.);
        let model = Arc::new(
            model::Model::load(&crate::vehicle::catalog::default_assets_root()).unwrap(),
        );
        let mut panel = Panel::new(None, false, false);
        panel.phase = 1.;
        panel.pose.place(&model, size, false, 1., Vec2::ZERO, 1.);

        // 1. Powered idle LED must be steady green (not amber).
        let mut idle_station = Station::default();
        idle_station.tune.power = true;
        let idle_disp = Display {
            panel,
            model: Some(model.clone()),
            station: idle_station,
            tx: false,
            time: 1.0,
        };
        let mut idle_batch = HudBatch::new();
        idle_disp.draw(&mut idle_batch, size.x, size.y);
        let led_pt = panel.pose.led(&model, size).unwrap();
        let led_vert = idle_batch
            .verts
            .iter()
            .find(|v| (Vec2::from(v.pos_px) - led_pt).length() < 8.0)
            .expect("led vertex emitted");
        assert!(
            led_vert.color[1] > 0.65 && led_vert.color[0] < 0.35,
            "powered idle LED should be green, got {:?}",
            led_vert.color
        );

        // 2. TX mode with zero RX samples must draw non-flat red waveform + 5 lit red S-meter bars.
        let mut tx_station = Station::default();
        tx_station.tune.power = true;
        let tx_disp = Display {
            panel,
            model: Some(model),
            station: tx_station,
            tx: true,
            time: 1.25,
        };
        let mut lcd_batch = HudBatch::new();
        tx_disp.lcd(&mut lcd_batch);
        let wave_ys: Vec<f32> = lcd_batch
            .verts
            .iter()
            .filter(|v| v.pos_px[0] >= 2.5 && v.pos_px[0] <= 47.5 && v.pos_px[1] >= 21.0 && v.pos_px[1] <= 31.0 && v.color[0] > 0.85 && v.color[1] < 0.45)
            .map(|v| v.pos_px[1])
            .collect();
        let y_min = wave_ys.iter().copied().fold(f32::INFINITY, f32::min);
        let y_max = wave_ys.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        assert!(
            !wave_ys.is_empty() && (y_max - y_min) > 2.0,
            "TX mini-LCD wave must oscillate in red (y span = {})",
            y_max - y_min
        );
        let red_smeter_verts = lcd_batch
            .verts
            .iter()
            .filter(|v| v.pos_px[0] >= 48.0 && v.pos_px[1] >= 20.0 && v.color[0] > 0.85 && v.color[1] < 0.45 && v.color[3] > 0.9)
            .count();
        assert!(
            red_smeter_verts >= 20,
            "TX must light all 5 S-meter bars in red, got {red_smeter_verts} verts"
        );
    }
}
