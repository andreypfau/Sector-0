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
const GREEN: Color = [0.329, 0.949, 0.471, 1.];
const AMBER: Color = [1., 0.698, 0.220, 1.];
const RED: Color = [1., 0.29, 0.15, 1.];
const CYAN: Color = [0.259, 0.941, 1., 1.];
const LABEL: Color = [0.77, 0.80, 0.74, 1.];
const VOICE_WAVE: Color = [0.337, 0.965, 0.816, 1.];
const LOCK_RED: Color = [1., 0.204, 0.157, 1.];
const LOCK_OFF: Color = [0.157, 0.188, 0.165, 1.];
const SCALE_MARKS: [(u32, &str); 5] = [
    (30_000, "30"),
    (50_000, "50"),
    (70_000, "70"),
    (88_000, "88"),
    (108_000, "108"),
];

const LED_IDLE: Color = [0.180, 0.784, 0.345, 1.];
const LED_RX: Color = [0.361, 1.0, 0.518, 1.];
const LED_TX: Color = [1.0, 0.204, 0.165, 1.];
const LED_JAM_HI: Color = [1.0, 0.596, 0.125, 1.];
const LED_JAM_LO: Color = [0.392, 0.204, 0.031, 1.];

fn alpha([r, g, b, _]: Color, a: f32) -> Color {
    [r, g, b, a]
}

fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0., 1.);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

fn bar(b: &mut HudBatch, x: f32, y: f32, w: f32, h: f32, ratio: f32, color: Color) {
    bar_warn(b, x, y, w, h, ratio, color, None);
}

#[allow(clippy::too_many_arguments)]
fn bar_warn(
    b: &mut HudBatch,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    ratio: f32,
    color: Color,
    warn: Option<Color>,
) {
    let r = if ratio.is_finite() {
        ratio.clamp(0., 1.)
    } else {
        0.
    };
    let lit_count = if r <= 0.01 {
        0
    } else {
        (r * 6.).round().max(1.) as usize
    };
    for i in 0..6 {
        let lit = i < lit_count;
        let seg_col = if lit {
            if i == 5 { warn.unwrap_or(color) } else { color }
        } else {
            OFF
        };
        let sx = x + i as f32 * (w + 1.5);
        if lit {
            b.rect(sx - 0.8, y - 0.8, w + 1.6, h + 1.6, alpha(seg_col, 0.24));
        }
        b.rect(sx, y, w, h, seg_col);
    }
}

#[allow(clippy::too_many_arguments)]
fn cab_oscilloscope(
    b: &mut HudBatch,
    s: &Station,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    time: f32,
    primary: Color,
) {
    let (signal_q, detune_01, jammer_01, rx_kind) = s
        .spectrum
        .as_ref()
        .map_or((0., 0., 0., 0), |v| {
            (v.signal_q, v.detune_01, v.jammer_01, v.rx_kind)
        });
    let base_col = if rx_kind == 2 { VOICE_WAVE } else { primary };
    let wave_col = if jammer_01 >= 0.22 {
        lerp_color(base_col, RED, jammer_01)
    } else {
        base_col
    };
    let factor = (s.rx * 10.).clamp(0., 1.);
    let rms = if factor > 0.05 {
        let sum_sq: f32 = s.wave.iter().map(|v| v * v).sum();
        (sum_sq / s.wave.len() as f32).sqrt() * factor
    } else {
        0.
    };
    let count = s.wave.len();
    let mut pts = [Vec2::ZERO; 65];
    pts[0] = Vec2::new(x, y);
    for i in 0..count {
        let norm_x = i as f32 / (count - 1).max(1) as f32;
        let mut sample = if rms > 0.008 {
            (s.wave[i] * 2.5).clamp(-1., 1.) * factor
        } else if signal_q > 0.15 && detune_01 > 0.05 {
            let beat = (norm_x * std::f32::consts::PI * (2. + detune_01 * 5.) - time * 8.).cos();
            0.58 * beat * (norm_x * 42. - time * 24.).sin()
        } else {
            let hash = ((i as u32)
                .wrapping_mul(1_103_515_245)
                .wrapping_add(((time * 36.) as u32).wrapping_mul(12_345))
                >> 16)
                & 0xFF;
            ((hash as f32 / 127.5) - 1.) * (0.14 + detune_01 * 0.28)
        };
        if jammer_01 >= 0.20 {
            let saw = (norm_x * 9. + time * 5.5).fract() * 2. - 1.;
            sample = (sample * (1. - jammer_01 * 0.45) + saw * jammer_01 * 0.85).clamp(-1., 1.);
        }
        pts[i + 1] = Vec2::new(
            x + (i + 1) as f32 * w / count as f32,
            y - sample.clamp(-1., 1.) * h,
        );
    }
    let glow = alpha(wave_col, 0.22);
    for pair in pts.windows(2) {
        b.line(pair[0].x, pair[0].y, pair[1].x, pair[1].y, 2.7, glow);
    }
    for pair in pts.windows(2) {
        b.line(pair[0].x, pair[0].y, pair[1].x, pair[1].y, 1.0, wave_col);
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

// Java's little LCD is composited in display RGB. Our HUD shader raises
// each channel to 2.2 before writing to an sRGB attachment.
fn lcd_rgb(rgb: [u8; 3]) -> Color {
    let [r, g, b] = rgb.map(|channel| {
        let v = f32::from(channel) / 255.;
        let linear = if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        };
        linear.powf(1. / 2.2)
    });
    [r, g, b, 1.]
}

fn lcd_digits(b: &mut HudBatch, freq: u32, lit: Color, inactive: Color) {
    let mhz = freq as f32 / 1000.;
    let label = if freq.is_multiple_of(100) {
        format!("{mhz:.1}")
    } else {
        format!("{mhz:.2}")
    };
    digits_str(b, 33., 7., 2., &label, lit, inactive);
}

#[allow(clippy::too_many_arguments)]
fn digits_str(
    b: &mut HudBatch,
    center: f32,
    y: f32,
    scale: f32,
    label: &str,
    lit_color: Color,
    dim_color: Color,
) {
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
                b.rect(x, y + 6. * scale, scale, scale, lit_color);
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
                lit_color
            } else {
                dim_color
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
            b.rect(0., 0., 66., 32., lcd_rgb([19, 25, 20]));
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
        let (glass, phosphor) = if jam {
            ([34, 26, 16], [255, 178, 64])
        } else {
            ([23, 43, 25], [164, 248, 114])
        };
        let color = lcd_rgb(phosphor);
        b.rect(0., 0., 66., 32., lcd_rgb(glass));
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
        // Precompose the inactive segments once. Blending red over the glass
        // in linear space made the unlit strokes of a 7 look powered.
        let mut inactive = glass;
        for (dim, light) in inactive.iter_mut().zip(phosphor) {
            *dim = (0.84 * f32::from(*dim) + 0.16 * f32::from(light)).round() as u8;
        }
        let lit = if self.tx {
            lcd_rgb([255, 104, 76])
        } else {
            color
        };
        lcd_digits(b, s.tune.freq, lit, lcd_rgb(inactive));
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

    fn lock_led_color(&self) -> (Color, bool) {
        let t = self.station.tune;
        if !t.power {
            return (DARK, false);
        }
        let jam = self
            .station
            .spectrum
            .as_ref()
            .is_some_and(|s| s.jammer_01 >= 0.45);
        if jam {
            return (LOCK_RED, true);
        }
        if self.locked() {
            let is_voice = self
                .station
                .spectrum
                .as_ref()
                .is_some_and(|s| s.rx_kind == 2);
            return (if is_voice { CYAN } else { GREEN }, true);
        }
        (LOCK_OFF, false)
    }

    fn dashboard(&self, b: &mut HudBatch, style: CabRadioStyle) {
        let t = self.station.tune;
        let analog = style == CabRadioStyle::RuAnalogAmber;
        let (color, plate, plate_dark, bevel_light, bevel_shadow, grain, glass_bg, rim, label_col) =
            if analog {
                (
                    AMBER,
                    [0.169, 0.180, 0.200, 1.],
                    [0.114, 0.122, 0.137, 1.],
                    [0.310, 0.333, 0.365, 1.],
                    [0.063, 0.071, 0.082, 1.],
                    [0.204, 0.220, 0.243, 0.42],
                    [0.071, 0.051, 0.027, 1.],
                    [0.243, 0.227, 0.200, 1.],
                    [0.722, 0.706, 0.659, 1.],
                )
            } else {
                (
                    GREEN,
                    [0.145, 0.176, 0.153, 1.],
                    [0.098, 0.122, 0.106, 1.],
                    [0.263, 0.314, 0.275, 1.],
                    [0.055, 0.075, 0.063, 1.],
                    [0.176, 0.216, 0.188, 0.42],
                    [0.031, 0.067, 0.043, 1.],
                    [0.184, 0.243, 0.204, 1.],
                    [0.706, 0.769, 0.714, 1.],
                )
            };

        // Side protective rack grab handles distinguish USA_TACTICAL_GREEN (M142 HIMARS).
        if !analog {
            for (hx, left_side) in [(-9., true), (384., false)] {
                let hy = 26.;
                let hw = 9.;
                let hh = 176.;
                let mount_h = 12.;
                let bar_w = 4.;
                let bar_x = if left_side { hx } else { hx + hw - bar_w };
                b.rect(hx, hy, hw, mount_h, plate_dark);
                b.rect(hx, hy + hh - mount_h, hw, mount_h, plate_dark);
                b.rect(hx, hy, hw, 1., bevel_light);
                b.rect(hx, hy + hh - mount_h, hw, 1., bevel_light);
                b.rect(bar_x, hy + 2., bar_w, hh - 4., alpha(bevel_light, 0.92));
                b.rect(bar_x, hy + 2., 1., hh - 4., [0.439, 0.486, 0.447, 1.]);
                b.rect(bar_x + bar_w - 1., hy + 2., 1., hh - 4., bevel_shadow);
            }
        }

        b.rect(4., 6., 385., 229., [0., 0., 0., 0.48]);
        b.rect(0., 0., 384., 228., bevel_shadow);
        b.rect(1., 1., 382., 226., bevel_light);
        b.rect(2., 2., 380., 224., plate);
        // Subtle horizontal brushed-metal bands matching Java Pseudo3DUiToolkit.drawHardwareChassis.
        let mut gy = 4.;
        while gy < 224. {
            b.rect(4., gy, 376., 2., grain);
            gy += 6.;
        }
        b.rect(6., 6., 372., 216., alpha(plate_dark, 0.48));
        b.rect_outline(6., 6., 372., 216., 1., alpha(bevel_shadow, 0.85));
        for x in [11., 373.] {
            for y in [11., 217.] {
                b.rect(x - 4., y - 4., 9., 9., bevel_shadow);
                b.rect(x - 3., y - 3., 7., 7., [0.337, 0.361, 0.392, 1.]);
                b.rect(x - 3., y - 3., 6., 1., [0.533, 0.565, 0.596, 1.]);
                b.rect(x - 3., y - 3., 1., 6., [0.502, 0.533, 0.565, 1.]);
                b.rect(x - 2., y, 5., 1., [0.082, 0.094, 0.110, 1.]);
                b.rect(x, y - 2., 1., 5., [0.082, 0.094, 0.110, 1.]);
            }
        }
        self.analyzer(b, color, glass_bg, rim, label_col);
        let (lock_col, lock_glow) = self.lock_led_color();
        if lock_glow {
            b.rect(292., 17., 9., 9., alpha(lock_col, 0.30));
        }
        b.rect(294., 19., 5., 5., lock_col);
        b.text(303., 18., 1., "LOCK", label_col);
        b.rect(289., 30., 80., 36., bevel_shadow);
        b.rect(290., 31., 78., 34., glass_bg);
        b.rect(290., 64., 78., 1., rim);
        if t.power {
            let mhz = t.freq as f32 / 1000.;
            let freq_txt = if t.freq.is_multiple_of(100) {
                format!("{mhz:.1}")
            } else {
                format!("{mhz:.2}")
            };
            let seg_scale = if freq_txt.len() >= 5 { 2.05 } else { 2.4 };
            let seg_y = if freq_txt.len() >= 5 { 41. } else { 39.5 };
            // Precompose inactive segments in display RGB so the HUD gamma-2.2 pass
            // matches Java's 0.14 sRGB overlay instead of glowing at ~41% brightness.
            digits_str(
                b,
                329.,
                seg_y,
                seg_scale,
                &freq_txt,
                color,
                lerp_color(glass_bg, color, 0.14),
            );
        } else {
            digits_str(
                b,
                329.,
                41.,
                2.05,
                "888.8",
                [0.141, 0.169, 0.157, 1.],
                lerp_color(glass_bg, color, 0.05),
            );
        }
        b.text_centered(
            329.,
            71.,
            1.05,
            if analog { "МГЦ" } else { "MHZ" },
            label_col,
        );
        // Recessed 6-segment volume LED bar with red top warning segment (Java drawLedLevelBar).
        b.rect(19., 139., 48., 11., [0.047, 0.055, 0.063, 1.]);
        b.rect_outline(19., 139., 48., 11., 1., [0.180, 0.204, 0.227, 1.]);
        bar_warn(
            b,
            21.,
            141.,
            6.,
            7.,
            if t.power { t.volume } else { 0. },
            color,
            Some(RED),
        );
        for (c, x, y, w, h) in cab::BUTTONS {
            let (label, on, accent) = match c {
                Control::Power => ("PWR", t.power, color),
                Control::Minus => ("", false, color),
                Control::Plus => ("", false, color),
                Control::Scan => ("SCAN", t.power && t.scanning, CYAN),
                Control::Mute => ("MUTE", t.power && t.volume <= 0.005, AMBER),
                _ => continue,
            };
            let depth = if self.panel.last_press == Some(c) {
                self.panel.press_depth
            } else {
                0.
            };
            let drop = depth * 2.5 + f32::from(on);
            let bright = if self.panel.hover == Some(c) {
                label_col
            } else if on {
                accent
            } else {
                bevel_light
            };
            b.rect(x - 1., y - 1., w + 2., h + 4., bevel_shadow);
            b.rect(x, y + drop, w, h - 2., bright);
            b.rect(
                x + 1.,
                y + 1. + drop,
                w - 2.,
                h - 4.,
                if on {
                    lerp_color(plate_dark, accent, 0.16)
                } else {
                    plate_dark
                },
            );
            let lit = if on {
                accent
            } else if t.power || c == Control::Power {
                label_col
            } else {
                rim
            };
            if on {
                b.rect(x + 6., y + 3. + drop, w - 12., 2., alpha(accent, 0.92));
            }
            if matches!(c, Control::Minus | Control::Plus) {
                let cx = x + w * 0.5;
                let cy = y + (h - 2.) * 0.5 + drop;
                let dir = if c == Control::Plus { 1. } else { -1. };
                for step in 0..5 {
                    let half_h = (5 - step) as f32;
                    let sx = cx + dir * (step as f32 - 2.5);
                    b.rect(sx, cy - half_h, 1.2, half_h * 2., lit);
                }
            } else {
                b.text_centered(
                    x + w * 0.5,
                    y + if on { 8. } else { 6. } + drop,
                    1.3,
                    label,
                    lit,
                );
            }
            b.rect(
                x + w * 0.5 - 5.,
                y + h - 6. + drop,
                10.,
                2.,
                if on { accent } else { OFF },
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
            for i in 0..=12 {
                let frac = i as f32 / 12.;
                let dir = Vec2::from_angle((135. + frac * 270.).to_radians());
                let p = center + dir * (radius + 3.);
                let q = center + dir * (radius + if i % 3 == 0 { 7. } else { 5. });
                let tick_col = if t.power && frac <= value + 0.02 {
                    color
                } else {
                    alpha(label_col, 0.45)
                };
                b.line(p.x, p.y, q.x, q.y, 1.3, tick_col);
            }
            let x = center.x;
            let y = center.y;
            b.annulus([x, y + 2.], 0., radius + 1.5, bevel_shadow);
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
            b.line(
                p.x,
                p.y,
                q.x,
                q.y,
                2.1,
                if t.power { color } else { label_col },
            );
            b.text_centered(
                x,
                y + radius + 7.,
                1.1,
                if part == Control::Volume {
                    "VOL"
                } else {
                    "FREQ"
                },
                label_col,
            );
        }
    }

    fn analyzer(
        &self,
        b: &mut HudBatch,
        color: Color,
        glass_bg: Color,
        rim: Color,
        label_col: Color,
    ) {
        let s = &self.station;
        let power = s.tune.power;
        b.rect(83., 15., 198., 144., [0.039, 0.051, 0.055, 1.]);
        b.rect(84., 16., 196., 142., glass_bg);
        b.rect(84., 16., 196., 1., [0.016, 0.024, 0.027, 1.]);
        b.rect(84., 16., 1., 142., [0.016, 0.024, 0.027, 1.]);
        b.rect(84., 157., 196., 1., rim);
        b.rect(279., 16., 1., 142., rim);
        // Subtle top-left glass glare diagonal.
        for i in (0..24).step_by(2) {
            let fi = i as f32;
            b.rect(
                86. + fi,
                17.,
                1.,
                (24. - fi).max(2.),
                [1., 1., 1., 0.06],
            );
        }
        // Vertical graticule + etched scale divider + oscilloscope center hairline.
        let grid_col = [0.122, 0.157, 0.137, 0.45];
        for i in 0..=10 {
            let gx = 92. + 18. * i as f32;
            b.rect(gx, 21., 0.6, 57., grid_col);
            b.rect(gx, 100., 0.6, 52., grid_col);
        }
        b.rect(88., 96., 188., 1., alpha(rim, 0.72));
        b.rect(92., 125., 180., 0.6, [0.157, 0.204, 0.176, 0.55]);

        // Exact Java frequency scale marks: 30 50 70 88 108 (always visible, dim when OFF).
        let label_alpha = if power { 0.88 } else { 0.42 };
        for (khz, lbl) in SCALE_MARKS {
            let mx = 92. + 180. * normalized(khz);
            b.rect(mx - 0.4, 75., 0.8, 5., alpha(label_col, 0.75));
            let lx = mx.clamp(96., 266.);
            let col = if khz == 88_000 { color } else { label_col };
            b.text_centered(lx, 83., 0.85, lbl, alpha(col, label_alpha));
        }

        let jammer_01 = s.spectrum.as_ref().map_or(0., |v| v.jammer_01);
        if power {
            // Layer 1: Subtle ambient RF floor ripple + EW jam curtains + voice(cyan)/station(amber) peaks.
            for px in (0..180).step_by(3) {
                let n = ((px * 31 + (self.time * 14.) as i32) & 3) as f32;
                if n > 0. {
                    b.rect(92. + px as f32, 78. - n, 2., n, alpha(color, 0.16));
                }
            }
            if let Some(snapshot) = &s.spectrum {
                for band in &snapshot.jammed_bands {
                    let x0 = 92.
                        + normalized(band.center_khz.saturating_sub(u32::from(band.half_bw_khz)))
                            * 180.;
                    let x1 = (92.
                        + normalized(band.center_khz.saturating_add(u32::from(band.half_bw_khz)))
                            * 180.)
                        .max(x0 + 4.);
                    let intensity = (f32::from(band.intensity_u8) / 255.).clamp(0.1, 1.);
                    b.rect(x0, 22., x1 - x0, 56., alpha(LOCK_RED, 0.24 * intensity));
                    b.rect(x0, 22., x1 - x0, 1., alpha(RED, 0.85 * intensity));
                    b.rect(x0, 22., 1., 56., alpha(RED, 0.72 * intensity));
                    b.rect(x1 - 1., 22., 1., 56., alpha(RED, 0.72 * intensity));
                }
                for peak in &snapshot.peaks {
                    let px = 92. + 180. * normalized(peak.freq_khz);
                    let mut strength = (f32::from(peak.strength_u8) / 255.).clamp(0.05, 1.);
                    let is_voice = peak.kind == 2;
                    if is_voice {
                        strength = (strength
                            * (0.78 + 0.22 * (self.time * 9.5 + peak.freq_khz as f32 * 0.01).sin()))
                            .clamp(0.08, 1.);
                    }
                    let peak_col = if is_voice { CYAN } else { AMBER };
                    let peak_h = (strength * 52.).max(3.);
                    let side_h = (peak_h * 0.56).max(2.);
                    let outer_h = (peak_h * 0.28).max(1.);
                    b.rect(px - 3., 78. - outer_h, 7., outer_h, alpha(peak_col, 0.30));
                    b.rect(px - 2., 78. - side_h, 5., side_h, alpha(peak_col, 0.58));
                    b.rect(px - 1., 78. - peak_h, 3., peak_h, alpha(peak_col, 0.94));
                    b.rect(px - 0.5, 78. - peak_h, 1.2, 2., [1., 1., 1., 0.65]);
                }
            }

            // Layer 2: Live phosphor oscilloscope + S-meter + status tag.
            cab_oscilloscope(b, s, 92., 125., 180., 20., self.time, color);
            let signal = s.spectrum.as_ref().map_or(0., |v| v.signal_q);
            bar(b, 92., 147., 5., 3., signal, color);
            b.text_right(
                272.,
                144.,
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
        } else {
            // Unpowered faint flat oscilloscope center line.
            b.rect(92., 125., 180., 1., [0.471, 0.518, 0.541, 0.22]);
        }

        // Layer 3: Spring-damped glowing dial needle + compact carriage LOCK LED.
        let needle = 92. + 180. * self.panel.needle;
        let needle_col = if power {
            if jammer_01 >= 0.35 { RED } else { color }
        } else {
            [0.353, 0.384, 0.408, 1.]
        };
        b.rect(needle + 2., 21., 1., 59., [0., 0., 0., 0.40]);
        if power {
            b.rect(needle - 1.5, 21., 3., 58., alpha(needle_col, 0.25));
        }
        b.rect(
            needle - 0.6,
            21.,
            1.2,
            58.,
            alpha(needle_col, if power { 0.96 } else { 0.45 }),
        );
        b.rect(needle - 2.5, 21., 5., 2., needle_col);
        let (lock_col, lock_glow) = self.lock_led_color();
        if lock_glow && power {
            b.rect(needle - 3.5, 74., 7., 6., alpha(lock_col, 0.32));
        }
        b.rect(needle - 1.5, 76., 3., 3., lock_col);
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
    fn transmitting_changes_lit_digits_without_lighting_inactive_segments() {
        let readout = |tx| {
            let mut station = Station::default();
            station.tune.power = true;
            station.tune.freq = 77_550;
            let display = Display {
                station,
                panel: Panel::new(None, false, false),
                model: None,
                tx,
                time: 0.,
            };
            let mut b = HudBatch::new();
            display.lcd(&mut b);
            b.verts.iter().filter(|v| {
                (7.0..=21.).contains(&v.pos_px[1]) && (4.0..62.).contains(&v.pos_px[0])
            }).map(|v| v.color).collect::<Vec<_>>()
        };
        let idle = readout(false);
        let transmitting = readout(true);
        assert_eq!(idle.len(), transmitting.len());
        let mut lit = 0;
        let mut unlit = 0;
        for (off, on) in idle.into_iter().zip(transmitting) {
            if off[1] > 0.8 && off[3] == 1. {
                assert!(on[0] > 0.95 && on[1] < 0.5);
                lit += 1;
            } else {
                assert_eq!(off, on, "inactive LCD segments should retain the glass tint");
                assert!(on[1] < 0.38 && on[0] < 0.23);
                unlit += 1;
            }
        }
        // 77.55 has 16 active segments, one decimal point and 12 unlit segments.
        assert_eq!((lit, unlit), (17 * 6, 12 * 6));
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

    #[test]
    fn cab_dashboard_matches_java_scale_themes_led_and_off_state() {
        use sector0_protocol::messages::SpectrumPeak;

        let make_panel = |style| {
            let mut p = Panel::new(
                Some(Cab {
                    id: 12,
                    style,
                    anchor: Vec2::splat(0.5),
                    size: 0.25,
                    aimed: true,
                }),
                false,
                false,
            );
            p.phase = 1.;
            p.needle = normalized(88_000);
            p
        };

        // 1. HIMARS emits side grab handles (x < 0 and x > 388); Grad does not.
        let mut grad_off = HudBatch::new();
        Display {
            panel: make_panel(CabRadioStyle::RuAnalogAmber),
            model: None,
            station: Station::default(),
            tx: false,
            time: 1.0,
        }
        .dashboard(&mut grad_off, CabRadioStyle::RuAnalogAmber);

        let mut himars_off = HudBatch::new();
        Display {
            panel: make_panel(CabRadioStyle::UsaTacticalGreen),
            model: None,
            station: Station::default(),
            tx: false,
            time: 1.0,
        }
        .dashboard(&mut himars_off, CabRadioStyle::UsaTacticalGreen);

        assert!(
            !grad_off.verts.iter().any(|v| v.pos_px[0] < -1.0),
            "Grad RuAnalogAmber must not draw left side grab handle"
        );
        assert!(
            himars_off.verts.iter().any(|v| v.pos_px[0] <= -8.0)
                && himars_off.verts.iter().any(|v| v.pos_px[0] >= 390.0),
            "HIMARS UsaTacticalGreen must draw left and right protective side grab handles"
        );

        // 2. Unpowered analyzer still renders dim scale ticks, flat osc center line & needle (not blank black).
        let analyzer_detail_verts = grad_off
            .verts
            .iter()
            .filter(|v| {
                v.pos_px[0] >= 88.0
                    && v.pos_px[0] <= 276.0
                    && v.pos_px[1] >= 20.0
                    && v.pos_px[1] <= 150.0
                    && (v.color[0] > 0.08 || v.color[1] > 0.08 || v.color[2] > 0.08)
            })
            .count();
        assert!(
            analyzer_detail_verts >= 60,
            "Unpowered dashboard analyzer must render dim scale, flat osc line & needle, got {analyzer_detail_verts} verts"
        );

        // 3. Unpowered 7-seg readout renders 4 digits ("888.8") spanning > 34 local units wide.
        let seg_xs: Vec<f32> = grad_off
            .verts
            .iter()
            .filter(|v| {
                v.pos_px[0] >= 292.0
                    && v.pos_px[0] <= 366.0
                    && v.pos_px[1] >= 34.0
                    && v.pos_px[1] <= 61.0
            })
            .map(|v| v.pos_px[0])
            .collect();
        let seg_span = seg_xs.iter().copied().fold(f32::NEG_INFINITY, f32::max)
            - seg_xs.iter().copied().fold(f32::INFINITY, f32::min);
        assert!(
            seg_span >= 40.0,
            "Unpowered 7-seg must render 4-digit ghost '888.8' (span={seg_span:.1})"
        );

        // 4. Station lock LED is GREEN (not cyan), voice lock LED is CYAN, and HIMARS peaks keep amber station vs cyan voice.
        let mut st_station = Station::default();
        st_station.tune.power = true;
        st_station.tune.freq = 88_000;
        st_station.spectrum = Some(Arc::new(RadioSpectrumSnapshotMsg {
            device_kind: 1,
            signal_q: 0.9,
            detune_01: 0.0,
            jammer_01: 0.0,
            rx_kind: 1,
            peaks: vec![
                SpectrumPeak {
                    freq_khz: 50_000,
                    strength_u8: 220,
                    kind: 1,
                },
                SpectrumPeak {
                    freq_khz: 94_200,
                    strength_u8: 220,
                    kind: 2,
                },
            ],
            jammed_bands: vec![],
        }));
        let mut himars_on = HudBatch::new();
        Display {
            panel: make_panel(CabRadioStyle::UsaTacticalGreen),
            model: None,
            station: st_station,
            tx: false,
            time: 1.0,
        }
        .dashboard(&mut himars_on, CabRadioStyle::UsaTacticalGreen);

        // Top-right LOCK LED center is (296.5, 21.5): rx_kind == 1 (station) must be GREEN (g > 0.75, b < 0.65).
        let lock_led = himars_on
            .verts
            .iter()
            .filter(|v| {
                v.pos_px[0] >= 293.9
                    && v.pos_px[0] <= 299.1
                    && v.pos_px[1] >= 18.9
                    && v.pos_px[1] <= 24.1
                    && v.color[3] > 0.85
            })
            .next()
            .expect("LOCK LED vertex");
        assert!(
            lock_led.color[1] > 0.75 && lock_led.color[2] < 0.65,
            "Station lock LED must be GREEN, got {:?}",
            lock_led.color
        );

        // Peak at 50 MHz (x = 92 + 180 * 20/78 = 138.15) is kind=1 -> AMBER even on HIMARS green theme!
        let x50 = 92. + 180. * normalized(50_000);
        let has_amber_peak = himars_on.verts.iter().any(|v| {
            (v.pos_px[0] - x50).abs() <= 2.5
                && v.pos_px[1] >= 25.0
                && v.pos_px[1] <= 73.0
                && v.color[0] > 0.85
                && v.color[1] > 0.55
                && v.color[2] < 0.40
        });
        assert!(
            has_amber_peak,
            "Station spectrum peak (kind=1) must render AMBER even on HIMARS theme"
        );

        // Peak at 94.2 MHz (x = 92 + 180 * 64.2/78 = 240.15) is kind=2 -> CYAN!
        let x942 = 92. + 180. * normalized(94_200);
        let has_cyan_peak = himars_on.verts.iter().any(|v| {
            (v.pos_px[0] - x942).abs() <= 2.5
                && v.pos_px[1] >= 25.0
                && v.pos_px[1] <= 73.0
                && v.color[2] > 0.85
                && v.color[1] > 0.75
                && v.color[0] < 0.45
        });
        assert!(
            has_cyan_peak,
            "Voice spectrum peak (kind=2) must render CYAN"
        );

        // Step buttons (< / >) must emit visible icon geometry inside their button interiors.
        for bx in [84.0_f32, 124.0_f32] {
            let icon_verts = himars_on
                .verts
                .iter()
                .filter(|v| {
                    v.pos_px[0] >= bx + 6.0
                        && v.pos_px[0] <= bx + 28.0
                        && v.pos_px[1] >= 178.0
                        && v.pos_px[1] <= 192.0
                        && v.color[1] > 0.65
                })
                .count();
            assert!(
                icon_verts >= 16,
                "Step button at x={bx} must render visible triangle icon, got {icon_verts} verts"
            );
        }
    }

    #[test]
    fn cab_dashboard_inactive_7seg_segments_are_precomposed_not_linear_alpha() {
        for (style, lit_ch) in [
            (CabRadioStyle::RuAnalogAmber, 0usize),
            (CabRadioStyle::UsaTacticalGreen, 1usize),
        ] {
            let mut panel = Panel::new(
                Some(Cab {
                    id: 7,
                    style,
                    anchor: Vec2::splat(0.5),
                    size: 0.25,
                    aimed: true,
                }),
                false,
                false,
            );
            panel.phase = 1.;
            let mut station = Station::default();
            station.tune.power = true;
            station.tune.freq = 91_100; // "91.1" has both lit and unlit segments.
            let mut batch = HudBatch::new();
            Display {
                panel,
                model: None,
                station,
                tx: false,
                time: 0.,
            }
            .dashboard(&mut batch, style);

            // Vertices strictly inside the recessed 7-seg glass (290..368, 31..64)
            // excluding the full-width glass rectangle itself.
            let seg_verts: Vec<Color> = batch
                .verts
                .iter()
                .filter(|v| {
                    v.pos_px[0] > 292.0
                        && v.pos_px[0] < 366.0
                        && v.pos_px[1] > 33.0
                        && v.pos_px[1] < 62.0
                })
                .map(|v| v.color)
                .collect();
            assert!(!seg_verts.is_empty(), "7-seg display must emit vertices for {style:?}");

            let mut lit = 0usize;
            let mut dim = 0usize;
            for c in seg_verts {
                if c[lit_ch] > 0.85 && c[3] > 0.99 {
                    lit += 1;
                } else {
                    assert!(
                        c[3] >= 0.99,
                        "inactive cab 7-seg segment for {style:?} must be precomposed opaque over glass_bg (not linear alpha {:?}), otherwise gamma 2.2 washes digits into '88.8'",
                        c
                    );
                    let peak = c[0].max(c[1]).max(c[2]);
                    assert!(
                        peak <= 0.25,
                        "inactive cab 7-seg segment for {style:?} too bright ({peak:.3}) in display RGB: {:?}",
                        c
                    );
                    dim += 1;
                }
            }
            // "91.1": '9' has 6 lit + 1 dim, each '1' has 2 lit + 5 dim, '.' has 1 lit => 11 lit + 11 dim quads (6 verts each).
            assert_eq!((lit, dim), (11 * 6, 11 * 6), "unexpected lit/dim segment counts for {style:?}");
        }
    }
}
