//! The permanent coordinate line anchors a single transient row of inventory cells.
//! The compass and vitals share a narrow strip above it.
use super::{ExtractedHudState, HudBatch, draw_hotbar_item_icon, hotbar::Layout};

type Color = [f32; 4];
const IVORY: Color = [0.98, 0.97, 0.91, 1.];
const MUTED: Color = [0.82, 0.86, 0.85, 0.9];
const SHADE: Color = [0.02, 0.03, 0.04, 0.84];
const ALERT: Color = [1., 0.37, 0.25, 1.];

fn shadow(b: &mut HudBatch, x: f32, y: f32, scale: f32, text: &str, color: Color) {
    let edge = (scale * 0.6).round().max(1.);
    b.text(x + edge, y + edge, scale, text, SHADE);
    b.text(x, y, scale, text, color);
}

fn coordinates(b: &mut HudBatch, l: &Layout, xyz: [i32; 3]) -> f32 {
    let [x, y, z] = xyz;
    let values = [format!("{x:>4}"), format!("{y:>3}"), format!("{z:>4}")];
    let chars = 10 + values.iter().map(String::len).sum::<usize>();
    let scale = (1.7 * l.unit)
        .round()
        .max(1.)
        .min((2. * l.cx - 10.) / (chars as f32 * 6.));
    let advance = scale * 6.;
    let start = (l.cx - chars as f32 * advance / 2.).round();
    let mut px = start;
    for (axis, number) in ["X", "Y", "Z"].into_iter().zip(values) {
        shadow(b, px, l.baseline, scale, axis, MUTED);
        shadow(b, px + 2. * advance, l.baseline, scale, &number, IVORY);
        px += (number.len() + 4) as f32 * advance;
    }
    start
}

fn compass(b: &mut HudBatch, l: &Layout, heading: f32) {
    let unit = l.pitch / 44.;
    let cy = (l.top - 14. * unit).round();
    let scale = (1.6 * unit).max(1.).min(l.pitch / 18.);
    let label = format!("{:03}°", heading.round() as u16 % 360);
    shadow(
        b,
        (l.cx - 12. * scale).round(),
        (cy - 3.5 * scale).round(),
        scale,
        &label,
        IVORY,
    );
    let first = (heading / 5.).floor() as i32;
    for tick in (first - 7)..=(first + 7) {
        let dx = (tick as f32 - heading / 5.) * 10. * unit;
        let x = dx.abs() / unit;
        let strength = ((64. - x) / 22.).clamp(0., 1.) * ((x - 22.) / 6.).clamp(0., 1.);
        if strength <= 0. {
            continue;
        }
        let height = (if tick % 3 == 0 { 8. } else { 4. } * unit).round();
        let width = unit.round().max(1.);
        let tx = (l.cx + dx - width / 2.).round();
        let ty = (cy - height / 2.).round();
        b.rect(
            tx + width,
            ty + width,
            width,
            height,
            [0., 0., 0., 0.75 * strength],
        );
        b.rect(tx, ty, width, height, [0.94, 0.95, 0.88, 0.96 * strength]);
    }
}

fn slots(b: &mut HudBatch, st: &ExtractedHudState, l: &Layout) {
    let size = l.size;
    let unit = size / 44.;
    let line = unit.round().max(1.);
    let digit = l.caption;
    for (i, slot) in st.hotbar_slots.iter().enumerate() {
        let center = l.center(i);
        let x = (center.x - size / 2.).round();
        let y = l.top;
        let active = usize::from(st.selected_hotbar_slot) == i;
        let fill = if active {
            [0.16, 0.18, 0.19, 0.74]
        } else {
            [0.055, 0.068, 0.082, 0.57]
        };
        b.rect(x, y, size, l.height, fill);
        if active {
            b.rect_outline(x, y, size, l.height, line, IVORY);
            b.rect(
                (center.x - size * 0.31).round(),
                y + l.height + 2. * line,
                (size * 0.62).round(),
                2. * line,
                IVORY,
            );
        } else {
            b.rect(x, y, size, line, [0.88, 0.91, 0.91, 0.16]);
        }
        if let Some(slot) = slot {
            // The dark device mesh loses its outline against graphite.
            // Fade a cool highlight to zero at the edges, below the icon.
            if matches!(slot.item_id.as_str(), "tactical_radio" | "ew_jammer_dome") {
                let x1 = x + size;
                let y1 = y + l.height;
                let corners = [[x, y], [x1, y], [x1, y1], [x, y1], [x, y]];
                for (a, c) in corners.into_iter().zip(corners.into_iter().skip(1)) {
                    let start = b.verts.len();
                    b.push_tri(center.to_array(), a, c, [0.71, 0.79, 0.82, 0.]);
                    if let Some(v) = b.verts.get_mut(start) {
                        v.color[3] = 0.46;
                    }
                }
            }
            if let Some(native) = &slot.native {
                if let Some(wear) = native.overlay.durability.filter(|d| d.max_damage > 0) {
                    let ratio = (1. - wear.damage as f32 / wear.max_damage as f32).clamp(0., 1.);
                    b.rect(
                        x + size * 0.15,
                        y + l.height - 4. * line,
                        size * 0.7 * ratio,
                        2. * line,
                        [1. - ratio, ratio, 0.19, 1.],
                    );
                }
            } else {
                draw_hotbar_item_icon(b, center.x, center.y, l.symbol * 0.5, &slot.item_id, IVORY);
            }
            if let Some(quantity) = slot.quantity() {
                let text = quantity.to_string();
                let scale = digit.min((size - line * 4.).max(1.) / (text.len() as f32 * 6.));
                shadow(
                    b,
                    (x + size - 2. * line - text.len() as f32 * 6. * scale).round(),
                    (y + l.height - 2. * line - 7. * scale).round(),
                    scale,
                    &text,
                    IVORY,
                );
            }
        }
        shadow(
            b,
            x + 3. * line,
            y + 2. * line,
            digit,
            &(i + 1).to_string(),
            if active { IVORY } else { MUTED },
        );
    }
}

// Seven-pixel glyphs have the same rhythm as the slot numerals.
const PULSE: [u8; 7] = [
    0b0011100, 0b0011100, 0b1111111, 0b1111111, 0b1111111, 0b0011100, 0b0011100,
];
const DROP: [u8; 7] = [8, 8, 28, 62, 62, 62, 28];
const RATION: [u8; 7] = [0, 62, 127, 0, 127, 62, 0];

struct Gauge {
    mask: [u8; 7],
    color: Color,
    amount: f32,
    cap: f32,
    critical: f32,
    left: f32,
    right: f32,
}

impl Gauge {
    fn draw(&self, b: &mut HudBatch, l: &Layout, alpha: f32) {
        let ratio = (self.amount / self.cap.max(1.)).clamp(0., 1.);
        let danger = ratio < self.critical;
        if !danger && alpha <= 0. {
            return;
        }
        let start = b.verts.len();
        let color = if danger { ALERT } else { self.color };
        let unit = l.pitch / 44.;
        let left = (l.cx + l.pitch * self.left).round();
        let right = (l.cx + l.pitch * self.right).round();
        let y = (l.top - 22. * unit).round();
        let scale = (1.3 * unit).max(1.).min((right - left) / 30.);
        let line = (1.6 * unit).round().max(1.);
        if danger {
            b.rect(
                left - 3. * unit,
                y - 3. * unit,
                right - left + 6. * unit,
                22. * unit,
                [0.22, 0.035, 0.025, 0.82],
            );
        }
        for (row, &bits) in self.mask.iter().enumerate() {
            for column in 0..7 {
                if bits & (1 << column) != 0 {
                    b.rect(
                        left + column as f32 * scale,
                        y + row as f32 * scale,
                        scale,
                        scale,
                        color,
                    );
                }
            }
        }
        let value = format!("{:.0}", self.amount.max(0.));
        shadow(
            b,
            left + 10. * scale,
            y,
            scale,
            &value,
            if danger { ALERT } else { IVORY },
        );
        let bar_y = (y + 13. * unit).round();
        b.rect(left, bar_y, right - left, line + 1., SHADE);
        b.rect(left, bar_y, ((right - left) * ratio).round(), line, color);
        if !danger {
            fade(b, start, alpha);
        }
    }
}

fn vitals(b: &mut HudBatch, st: &ExtractedHudState, l: &Layout, alpha: f32) {
    let (hp, cap, hydration, energy) = if let Some(m) = &st.infantry_medical_detailed {
        let hp = m.zones.iter().map(|z| z.hp.max(0.)).sum::<f32>();
        let cap = m
            .zones
            .iter()
            .map(|z| z.max_hp_cap.max(z.base_max_hp))
            .sum::<f32>();
        (hp, cap, m.hydration, m.energy)
    } else if let Some(m) = &st.infantry_medical {
        let hp = m.zones.iter().map(|z| z.hp.max(0.)).sum::<f32>();
        let cap = m.zones.iter().map(|z| z.max_hp.max(1.)).sum::<f32>();
        (hp, cap, 100., 100.)
    } else {
        (440., 440., 100., 100.)
    };
    for gauge in [
        Gauge {
            mask: PULSE,
            color: [0.65, 0.92, 0.78, 1.],
            amount: hp,
            cap,
            critical: 0.30,
            left: -4.4,
            right: -1.62,
        },
        Gauge {
            mask: DROP,
            color: [0.54, 0.83, 0.99, 1.],
            amount: hydration,
            cap: 100.,
            critical: 0.20,
            left: 1.62,
            right: 2.87,
        },
        Gauge {
            mask: RATION,
            color: [0.99, 0.82, 0.55, 1.],
            amount: energy,
            cap: 100.,
            critical: 0.20,
            left: 3.15,
            right: 4.4,
        },
    ] {
        gauge.draw(b, l, alpha);
    }
}

fn fade(b: &mut HudBatch, first: usize, alpha: f32) {
    for v in b.verts.iter_mut().skip(first) {
        let [r, g, blue, a] = v.color;
        v.color = [r, g, blue, a * alpha];
    }
}

pub(super) fn draw(b: &mut HudBatch, st: &ExtractedHudState, w: f32, h: f32) -> f32 {
    let Some(foot) = &st.foot else {
        return h - 100.;
    };
    let l = Layout::new(w, h, foot.gui_scale);
    let left = coordinates(b, &l, foot.xyz);
    let mut top = l.top - 0.62 * l.pitch;
    if let Some(hint) = st.tactical.inspect_hint {
        let width = hint.chars().count() as f32 * 6.;
        let padding = 12. * l.unit;
        let size = ((left - 2. * padding) / width).min(1.7 * l.unit);
        if size >= 1. {
            shadow(b, padding, l.baseline, size, hint, IVORY);
        } else {
            let size = ((w - 2. * padding) / width).min(1.3);
            top -= 13. * size;
            shadow(b, l.cx - width * size / 2., top, size, hint, IVORY);
        }
    }
    if foot.alpha > 0. {
        let start = b.verts.len();
        slots(b, st, &l);
        if let Some(heading) = foot.heading {
            compass(b, &l, heading);
        }
        fade(b, start, foot.alpha);
    }
    vitals(b, st, &l, foot.alpha);
    top
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::hud_2d::{HotbarSlotVisual, HudVertex, hotbar::FootHud};
    use bevy::math::UVec2;
    use mcrs_minecraft_gui_scene::GuiSize;

    fn render(st: &ExtractedHudState, w: f32, h: f32) -> Vec<HudVertex> {
        let mut batch = HudBatch::new();
        draw(&mut batch, st, w, h);
        batch.verts
    }

    #[test]
    fn hotbar_fades_all_sprites_numbers_and_fallbacks_but_never_moves_xyz() {
        let mut foot = FootHud::visible();
        foot.xyz = [143, 68, -217];
        let mut st = ExtractedHudState::default();
        for (i, id) in [
            "bandage",
            "tactical_radio",
            "unknown",
            crate::item_pack::ICONS[0].0,
        ]
        .into_iter()
        .enumerate()
        {
            st.hotbar_slots[i] = Some(HotbarSlotVisual {
                item_id: id.into(),
                count: 37,
                ..Default::default()
            });
        }
        let mut frame = |alpha| {
            foot.alpha = alpha;
            st.foot = Some(foot.clone());
            render(&st, 1280., 720.)
        };
        let empty = frame(0.);
        let mid = frame(0.5);
        let full = frame(1.);
        assert!(!empty.is_empty());
        assert!(empty.iter().all(|v| v.mode == 1. && v.pos_px[1] >= 690.));
        assert!(full.iter().any(|v| v.mode == 9.));
        assert_eq!(mid.len(), full.len());
        assert!(full.len() > empty.len());
        for (i, (a, b)) in mid.iter().zip(full.iter()).enumerate() {
            assert_eq!(a.pos_px, b.pos_px);
            if let Some(v) = empty.get(i) {
                assert_eq!(v.pos_px, b.pos_px);
                assert_eq!(v.color, b.color);
            } else {
                assert_eq!(a.color[3], b.color[3] * 0.5);
            }
        }
    }

    #[test]
    fn dark_radio_has_a_light_backdrop_confined_to_its_slot() {
        let mut st = ExtractedHudState::default();
        let layout = Layout::new(1280., 720., 2);
        let center = layout.center(1);
        st.hotbar_slots[1] = Some(HotbarSlotVisual {
            item_id: "tactical_radio".into(),
            ..Default::default()
        });
        let mut batch = HudBatch::new();
        slots(&mut batch, &st, &layout);
        let lit = batch.verts.iter().filter(|v| {
            v.pos_px == center.to_array() && v.mode == 0. && v.color[0] > 0.6 && v.color[3] > 0.3
        });
        assert!(lit.count() >= 4);
        assert!(
            !batch
                .verts
                .iter()
                .any(|v| v.pos_px == layout.center(0).to_array())
        );
    }

    #[test]
    fn hotbar_danger_survives_auto_hide_and_fullscreen_suppresses_it() {
        let mut foot = FootHud::visible();
        foot.alpha = 0.;
        let mut st = ExtractedHudState {
            foot: Some(foot),
            ..Default::default()
        };
        let idle = render(&st, 1280., 720.);
        let mut medical = crate::infantry::state::sample_injured_medical_state();
        for zone in &mut medical.zones {
            zone.hp = 0.;
        }
        st.infantry_medical = Some(medical);
        let warning = render(&st, 1280., 720.);
        assert!(warning.len() > idle.len());
        assert!(warning.iter().any(|v| v.color[0] > 0.9 && v.color[1] < 0.5));
        st.foot = None;
        assert!(render(&st, 1280., 720.).is_empty());
    }

    #[test]
    fn hotbar_never_covers_map_labels() {
        use super::super::build_vehicle_hud_vertices;
        for (w, h) in [(640., 360.), (1280., 720.), (2560., 1080.)] {
            let mut st = ExtractedHudState::default();
            st.tactical.arty_open = true;
            st.tactical.inspect_hint = Some("[C]  ВЕРСТАК");
            let frame = |st: &ExtractedHudState| {
                build_vehicle_hud_vertices(st, w, h, None, [0; 3], false, false, false).0
            };
            let map = frame(&st);
            assert!(map.iter().any(|v| v.mode == 1.
                && v.color[3] > 0.8
                && (0.0..w).contains(&v.pos_px[0])
                && (0.0..h).contains(&v.pos_px[1])));
            st.foot = Some(FootHud::visible());
            let resumed = frame(&st);
            assert_eq!(map.len(), resumed.len());
            assert!(map.iter().zip(resumed).all(|(a, b)| a.pos_px == b.pos_px
                && a.uv == b.uv
                && a.color == b.color
                && a.mode == b.mode));
        }
    }

    #[test]
    fn hotbar_and_long_xyz_fit_small_and_ultrawide_viewports() {
        for (w, h) in [
            (320, 240),
            (640, 360),
            (855, 480),
            (1280, 720),
            (1920, 1080),
            (3440, 1440),
            (3840, 2160),
        ] {
            for scale in 1..=GuiSize::auto_scale(UVec2::new(w, h)) {
                let mut foot = FootHud::visible();
                foot.gui_scale = scale;
                foot.xyz = [-30_000_000, -2048, 29_999_999];
                let mut st = ExtractedHudState {
                    foot: Some(foot),
                    ..Default::default()
                };
                st.tactical.inspect_hint = Some("[ПКМ] ПОСТАВИТЬ    [C] ВЕРСТАК");
                let vertices = render(&st, w as f32, h as f32);
                assert!(
                    vertices
                        .iter()
                        .all(|v| (0.0..=w as f32).contains(&v.pos_px[0])
                            && (0.0..=h as f32).contains(&v.pos_px[1]))
                );
            }
        }
    }
}
