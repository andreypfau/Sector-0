//! The knobs and keys for the in-cab radio. All coordinates are in the same
//! 384×228 logical space used by the panel hit test.
use super::{Control, Panel, cab};
use crate::render::hud_2d::HudBatch;
use bevy::prelude::Vec2;
use image::{Rgba, RgbaImage};

type Color = [f32; 4];
const W: u32 = 46;
const H: u32 = 54;
const FRAMES: u32 = 8;
const TEETH: f32 = 24.;
const PERIOD: f32 = std::f32::consts::TAU / TEETH;
pub(crate) const HEIGHT: u32 = H * 2;

#[derive(Clone, Copy)]
struct Finish {
    top: [f32; 3],
    edge: [f32; 3],
    skirt: [f32; 3],
}

const BAKELITE: Finish = Finish {
    top: [39., 34., 32.],
    edge: [76., 69., 65.],
    skirt: [17., 15., 14.],
};
const RUBBER: Finish = Finish {
    top: [33., 41., 35.],
    edge: [66., 78., 69.],
    skirt: [14., 19., 16.],
};

fn solid(base: [f32; 3], gain: f32) -> Rgba<u8> {
    let [r, g, b] = base.map(|c| (c * gain).round() as u8);
    Rgba([r, g, b, 255])
}

// The axle stays fixed while the grip moves under the light. The lower
// continuation of the cylinder is visible behind its rotating notches.
fn texel(x: u32, y: u32, phase: f32, mat: Finish) -> Rgba<u8> {
    let p = Vec2::new(x as f32 - 22.5, y as f32 - 22.5);
    let r = p.length();
    let light = -(p.x + p.y) * std::f32::consts::FRAC_1_SQRT_2 / r.max(0.001);
    if r <= 14. {
        let grain = match (x.wrapping_mul(73856093) ^ y.wrapping_mul(19349663)) & 3 {
            0 => 0.96,
            3 => 1.04,
            _ => 1.,
        };
        return solid(mat.top, (1.02 + 0.14 * light - 0.08 * r / 15.4) * grain);
    }
    if r <= 15.4 {
        return solid(mat.edge, 0.85 + 0.48 * light);
    }
    if r <= 19. {
        let ridge = ((p.y.atan2(p.x) - phase) * TEETH).cos() >= 0.;
        if ridge || r <= 17.85 {
            let shine = 0.52 + 0.34 * light + 0.45 * light.max(0.).powi(4);
            let bevel = if r >= 16.6 {
                1.
            } else if light > 0. {
                1.15
            } else {
                0.80
            };
            return solid(mat.edge, shine * bevel * if ridge { 1.16 } else { 0.68 });
        }
    }
    if p.y > 0. && p.x.abs() < 19. {
        let horizon = (361. - p.x * p.x).sqrt();
        if p.y <= horizon + 5. {
            let nx = p.x / 19.;
            let brightness = (0.46 - 0.36 * nx).clamp(0.14, 0.90) * 0.65;
            let surface =
                std::array::from_fn(|i| mat.skirt[i] + (mat.edge[i] - mat.skirt[i]) * brightness);
            let rib = if ((0.85_f32.atan2(nx) + phase) * TEETH).cos() > 0. {
                1.16
            } else {
                0.72
            };
            return solid(
                surface,
                rib * (1. - ((p.y - horizon * 0.45) * 0.10).clamp(0., 0.32)),
            );
        }
    }
    let shadow = (p - Vec2::new(4., 8.5)).length();
    Rgba([
        0,
        0,
        0,
        if shadow <= 17.5 {
            138
        } else if shadow <= 20.5 {
            68
        } else {
            0
        },
    ])
}

/// Packed once into the unused strip below the item sprites. One quad per dial.
pub(crate) fn dial_strip() -> RgbaImage {
    let mut image = RgbaImage::new(W * FRAMES, HEIGHT);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        let material = if y < H { BAKELITE } else { RUBBER };
        *pixel = texel(
            x % W,
            y % H,
            (x / W) as f32 * PERIOD / FRAMES as f32,
            material,
        );
    }
    image
}

fn pointer_angle(part: Control, value: f32) -> f32 {
    let sweep = if part == Control::Volume { 270. } else { 2880. };
    (-135. + value.clamp(0., 1.) * sweep).to_radians()
}

fn direction(angle: f32) -> Vec2 {
    Vec2::new(angle.sin(), -angle.cos())
}

fn frame(angle: f32) -> u32 {
    ((angle.rem_euclid(PERIOD) / PERIOD * FRAMES as f32).round() as u32) % FRAMES
}

fn tint(mut rgb: Color, alpha: f32) -> Color {
    rgb[3] = alpha;
    rgb
}

pub(super) fn knobs(
    b: &mut HudBatch,
    panel: Panel,
    amber: bool,
    power: bool,
    accent: Color,
    label: Color,
) {
    let alpha = if power { 1. } else { 0.78 };
    for (part, center, radius) in cab::KNOBS {
        let volume = part == Control::Volume;
        let value = if volume { panel.knob_vol } else { panel.needle };
        for i in 0..=12 {
            let f = i as f32 / 12.;
            let v = direction((-135. + 270. * f).to_radians());
            let outer = (center + v * (radius + 7.5)).round();
            let inner = (center + v * (radius + 4.)).round();
            let start = outer.min(inner);
            let len = (inner - outer).abs() + 2.;
            let lit = power
                && if volume {
                    value > 0.005 && f <= value + 0.02
                } else {
                    i % 3 == 0
                };
            let tick = if lit {
                tint(accent, 0.92)
            } else {
                [0.33, 0.36, 0.39, alpha * 0.65]
            };
            b.rect(start.x, start.y, len.x, len.y, tick);
        }
        let angle = pointer_angle(part, value);
        let ratio = radius / 19.;
        let size = (Vec2::new(W as f32, H as f32) * ratio).round();
        let start = (center - Vec2::new(0.5 * size.x, 23. * ratio)).round();
        b.hardware_sprite(
            start.to_array(),
            size.to_array(),
            [frame(angle) * W, if amber { 0 } else { H }],
            [W, H],
            alpha,
        );
        if panel.hover == Some(part)
            || matches!(panel.capture,Some(super::Capture::Knob(c,_)) if c==part)
        {
            for i in 0..24 {
                let p = (center + direction(i as f32 * PERIOD) * (radius + 1.)).round();
                b.rect(p.x, p.y, 1., 1., tint(accent, 0.55));
            }
        }
        let bump = if panel.last_press == Some(part) {
            0.04 * panel.press_depth
        } else {
            0.
        };
        let axis = direction(angle + bump);
        let marker = if power {
            accent
        } else {
            [0.34, 0.37, 0.39, 1.]
        };
        for i in 0..=10 {
            let p = (center + axis * radius * (0.25 + 0.053 * i as f32)).round();
            b.rect(p.x + 1., p.y + 1., 1., 1., [0., 0., 0., alpha * 0.67]);
            b.rect(p.x - 1., p.y - 1., 3., 3., tint(marker, alpha * 0.17));
            b.rect(p.x, p.y, 1., 1., tint(marker, alpha));
        }
        b.text_centered(
            center.x,
            center.y + radius + 9.,
            1.,
            if volume { "VOL" } else { "FREQ" },
            label,
        );
    }
}

pub(super) struct KeyColors {
    pub plate: Color,
    pub dark: Color,
    pub light: Color,
    pub edge: Color,
    pub accent: Color,
}

fn scale([r, g, b, a]: Color, k: f32) -> Color {
    [r * k, g * k, b * k, a]
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn icon(b: &mut HudBatch, part: Control, cx: f32, cy: f32, c: Color) {
    match part {
        Control::Minus | Control::Plus => {
            let sign = if part == Control::Minus { -1. } else { 1. };
            for col in 0..5 {
                let h = 5. - col as f32;
                b.rect(cx + sign * (col as f32 - 2.) - 0.5, cy - h, 1., 2. * h, c);
            }
        }
        Control::Power => {
            for i in 0..20 {
                let v = direction(0.76 + i as f32 * 0.25) * 3.7;
                b.rect(cx + v.x.round(), cy + v.y.round(), 1., 1., c);
            }
            b.rect(cx, cy - 5., 1., 5., c);
        }
        Control::Scan => {
            for i in 0..20 {
                let v = direction(i as f32 * std::f32::consts::TAU / 20.) * 3.4;
                b.rect(cx + v.x.round(), cy + v.y.round(), 1., 1., c);
            }
            for d in [Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y] {
                let at = Vec2::new(cx, cy) + d * 4.;
                b.rect(
                    at.x - d.x.abs(),
                    at.y - d.y.abs(),
                    1. + 2. * d.x.abs(),
                    1. + 2. * d.y.abs(),
                    c,
                );
            }
            b.rect(cx, cy, 1., 1., c);
        }
        Control::Mute => {
            b.rect(cx - 4., cy - 1., 3., 3., c);
            for j in 0..3 {
                let h = j as f32 + 2.;
                b.rect(cx - 1. + j as f32, cy - h, 1., 2. * h + 1., c);
            }
            for i in 0..8 {
                b.rect(
                    cx - 3. + i as f32,
                    cy + 3. - i as f32,
                    1.,
                    1.,
                    [0.76, 0.30, 0.24, c[3]],
                );
            }
        }
        _ => {}
    }
}

pub(super) fn keys(
    b: &mut HudBatch,
    panel: Panel,
    theme: KeyColors,
    power: bool,
    scanning: bool,
    muted: bool,
    time: f32,
) {
    for (part, x, y, w, h) in cab::BUTTONS {
        let (stamp, lit, accent) = match part {
            Control::Power => ("PWR", power, theme.accent),
            Control::Minus | Control::Plus => ("", false, theme.accent),
            Control::Scan => ("SCAN", power && scanning, [0.337, 0.863, 0.949, 1.]),
            Control::Mute => ("", power && muted, [1., 0.698, 0.22, 1.]),
            _ => continue,
        };
        let enabled = power || part == Control::Power;
        let alpha = if enabled { 1. } else { 0.72 };
        let pulse = if part == Control::Scan {
            0.78 + 0.22 * (time * std::f32::consts::TAU).sin()
        } else {
            1.
        };
        let shine = if lit { pulse } else { 0. };
        let held = if panel.last_press == Some(part) {
            panel.press_depth
        } else {
            0.
        };
        let sink = held.max(if lit { 0.75 } else { 0. });
        let x0 = x - 1. + sink.round();
        let y0 = y - 2. + (sink * 3.).round();
        let extrusion = ((1. - sink) * 3.).round();
        let face = if enabled && panel.hover == Some(part) {
            scale(theme.plate, 1.15)
        } else {
            theme.plate
        };
        let face = if sink > 0.5 { scale(face, 0.90) } else { face };
        b.rect(x - 2., y - 2., w + 4., h + 6., [0.039, 0.047, 0.055, alpha]);
        b.rect_outline(
            x - 2.,
            y - 2.,
            w + 4.,
            h + 6.,
            1.,
            tint(mix(theme.edge, accent, 0.29 * shine), alpha),
        );
        if extrusion > 0. {
            b.rect(
                x0 + 1.,
                y0 + h + extrusion - 1.,
                w,
                extrusion,
                [0., 0., 0., 0.55 * alpha],
            );
            b.rect(
                x0,
                y0 + h - 1.,
                w,
                extrusion,
                tint(scale(theme.dark, 0.72), alpha),
            );
        }
        b.rect(x0, y0, w, h, tint(mix(face, accent, shine * 0.14), alpha));
        let bevel = scale(theme.light, 1. - 0.35 * sink);
        b.rect(x0, y0, w - 1., 1., tint(bevel, alpha));
        b.rect(x0, y0 + 1., 1., h - 2., tint(bevel, alpha * 0.85));
        b.rect(x0 + w - 1., y0, 1., h, tint(theme.edge, alpha));
        if lit {
            b.rect(x0 + 4., y0 + 1., w - 8., 6., tint(accent, 0.10 * shine));
        }
        b.rect(
            x0 + 6.,
            y0 + 3.,
            w - 12.,
            2.,
            tint(mix([0.12, 0.14, 0.16, 1.], accent, shine), alpha),
        );
        let ink = tint(mix([0.64, 0.67, 0.71, 1.], accent, 0.7 * shine), alpha);
        let icon_x = if stamp.is_empty() { w * 0.5 } else { 9. };
        icon(b, part, x0 + icon_x, y0 + 13., ink);
        if !stamp.is_empty() {
            b.text_centered(x0 + (w + 14.) * 0.5, y0 + 10., 1., stamp, ink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dials_keep_a_stationary_top_light_and_project_a_shadow_below_the_skirt() {
        let strip = dial_strip();
        for row in [0, H] {
            for i in 0..FRAMES {
                let p = |x, y| strip.get_pixel(i * W + x, row + y).0;
                assert_eq!(p(0, 0)[3], 0);
                assert_eq!(p(22, 45)[3], 255);
                assert!(matches!(p(35, 47)[3], 68 | 138));
                assert!(p(12, 12)[1] > p(33, 33)[1]);
            }
        }
        assert!(strip.get_pixel(23, 23)[0] > strip.get_pixel(23, 23)[1]);
        assert!(strip.get_pixel(23, H + 23)[0] < strip.get_pixel(23, H + 23)[1]);
    }
    #[test]
    fn tuning_makes_eight_turns_volume_only_three_quarters() {
        let arc = |key| pointer_angle(key, 1.) - pointer_angle(key, 0.);
        assert!((arc(Control::Frequency).to_degrees() - 2880.).abs() < 0.001);
        assert!((arc(Control::Volume).to_degrees() - 270.).abs() < 0.001);
        assert_eq!(frame(0.), frame(PERIOD));
    }
}
