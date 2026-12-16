//! The permanent coordinate line anchors a single transient row of inventory cells.
//! The compass and vitals share a narrow strip above it.
use super::{ExtractedHudState, HudBatch, draw_hotbar_item_icon, hotbar::Layout};
use crate::tactical::gear_ui::GearPanelKind;
use sector0_protocol::messages::{
    GEAR_ACTION_CLOSE_BACKPACK, GEAR_ACTION_EQUIP_BACKPACK, GEAR_ACTION_EQUIP_HELMET,
    GEAR_ACTION_EQUIP_VEST, GEAR_ACTION_NONE, GEAR_ACTION_OPEN_BACKPACK,
    GEAR_ACTION_REMOVE_BACK_PLATE, GEAR_ACTION_REMOVE_FRONT_PLATE, GEAR_ACTION_SWAP_BACK_PLATE,
    GEAR_ACTION_SWAP_FRONT_PLATE, GEAR_ACTION_UNEQUIP_BACKPACK, GEAR_ACTION_UNEQUIP_HELMET,
    GEAR_ACTION_UNEQUIP_VEST,
};

pub(super) const HELD_GEAR_HINT: &str = "[ПКМ] НАДЕТЬ/ПЛИТА · [E/G] СНАРЯЖЕНИЕ";

pub(super) fn held_gear_hint(st: &ExtractedHudState) -> Option<&'static str> {
    if st.tactical.gear_panel != GearPanelKind::None
        || st.seated_vehicle.is_some()
        || st.infantry_med_inspect_open
    {
        return None;
    }
    let slot = st
        .hotbar_slots
        .get(usize::from(st.selected_hotbar_slot))
        .and_then(Option::as_ref)?;
    let key = slot.item_id.strip_prefix("sector0:").unwrap_or(&slot.item_id);
    sector0_medical::armor_hook::is_gear_item_id(key).then_some(HELD_GEAR_HINT)
}

fn gear_action_label_ru(kind: u8) -> &'static str {
    match kind {
        GEAR_ACTION_EQUIP_HELMET => "НАДЕВАНИЕ ШЛЕМА",
        GEAR_ACTION_UNEQUIP_HELMET => "СНЯТИЕ ШЛЕМА",
        GEAR_ACTION_EQUIP_VEST => "НАДЕВАНИЕ ЖИЛЕТА",
        GEAR_ACTION_UNEQUIP_VEST => "СНЯТИЕ ЖИЛЕТА",
        GEAR_ACTION_SWAP_FRONT_PLATE => "ПЕРЕДНЯЯ ПЛИТА",
        GEAR_ACTION_SWAP_BACK_PLATE => "ЗАДНЯЯ ПЛИТА",
        GEAR_ACTION_REMOVE_FRONT_PLATE => "СНЯТИЕ ПЕР. ПЛИТЫ",
        GEAR_ACTION_REMOVE_BACK_PLATE => "СНЯТИЕ ЗАД. ПЛИТЫ",
        GEAR_ACTION_OPEN_BACKPACK => "ОТКРЫТИЕ РЮКЗАКА",
        GEAR_ACTION_CLOSE_BACKPACK => "ЗАКРЫТИЕ РЮКЗАКА",
        GEAR_ACTION_EQUIP_BACKPACK => "НАДЕВАНИЕ РЮКЗАКА",
        GEAR_ACTION_UNEQUIP_BACKPACK => "СНЯТИЕ РЮКЗАКА",
        _ => "СНАРЯЖЕНИЕ",
    }
}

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

/// Compact frosted combat armor indicator (`ШЛМ / ЖИЛ / ПЕР / ЗАД`) anchored bottom-right
/// beside the hotbar (lifts cleanly above `top` on very narrow viewports). Hidden when nothing
/// is worn or when `st.foot.is_none()` (vehicle, start menu, F1 hidden, modals).
fn draw_combat_armor_hud(
    b: &mut HudBatch,
    st: &ExtractedHudState,
    l: &Layout,
    w: f32,
    h: f32,
    top: f32,
) {
    let Some(gear) = st.tactical.gear.as_ref() else {
        return;
    };
    let mut worn = [("", 0u8); 4];
    let mut count = 0usize;
    for (tag, id, dur) in [
        ("ШЛМ", gear.helmet_id.as_str(), gear.helmet_dur_q),
        ("ЖИЛ", gear.vest_id.as_str(), gear.vest_dur_q),
        ("ПЕР", gear.front_plate_id.as_str(), gear.front_plate_dur_q),
        ("ЗАД", gear.back_plate_id.as_str(), gear.back_plate_dur_q),
    ] {
        if !id.is_empty() {
            worn[count] = (tag, dur);
            count += 1;
        }
    }
    if count == 0 {
        return;
    }

    let unit = l.unit;
    let margin = (14.0 * unit).round().max(6.0);
    let pad = (6.0 * unit).round().max(4.0);
    let gap = (4.0 * unit).round().max(2.0);
    let hotbar_right = l.cx + 4.5 * l.pitch;
    let avail_right = w - hotbar_right - margin * 2.0;
    let n = count as f32;
    let gaps_w = (count.saturating_sub(1)) as f32 * gap;
    let desired_cw = (44.0 * unit).round().clamp(26.0, 96.0);
    let desired_ch = (32.0 * unit).round().clamp(22.0, 72.0);
    let min_cw = 24.0_f32;
    let min_card_w = pad * 2.0 + n * min_cw + gaps_w;

    let (cell_w, cell_h, card_w, card_h, x, y) = if avail_right >= min_card_w {
        let cw = desired_cw
            .min(((avail_right - pad * 2.0 - gaps_w) / n).floor())
            .max(min_cw);
        let card_w = pad * 2.0 + n * cw + gaps_w;
        let card_h = desired_ch + pad * 2.0;
        let hi_x = (w - card_w - 4.0).max(4.0);
        let lo_x = (hotbar_right + 4.0).min(hi_x);
        let x = (w - card_w - margin).clamp(lo_x, hi_x).round();
        let hi_y = (h - card_h - 4.0).max(4.0);
        let y = (h - card_h - margin).clamp(4.0, hi_y).round();
        (cw, desired_ch, card_w, card_h, x, y)
    } else {
        let max_w = (w - 12.0).max(72.0);
        let cw = desired_cw
            .min(((max_w - pad * 2.0 - gaps_w) / n).floor())
            .max(16.0);
        let card_w = (pad * 2.0 + n * cw + gaps_w).min(max_w);
        let ch = desired_ch.min(26.0).min((top - pad * 2.0 - 8.0).max(18.0));
        let card_h = ch + pad * 2.0;
        let hi_x = (w - card_w - 4.0).max(4.0);
        let x = (w - card_w - 6.0).clamp(4.0, hi_x).round();
        let hi_y = (h - card_h - 4.0).max(4.0);
        let y = (top - card_h - 6.0).clamp(4.0, hi_y).round();
        (cw, ch, card_w, card_h, x, y)
    };

    let any_broken = worn[..count].iter().any(|(_, dur)| *dur == 0);
    let pulse = 0.5 + 0.5 * (st.elapsed_s * 7.5).sin();
    let panel_tint = if any_broken {
        [0.14 + 0.10 * pulse, 0.045, 0.04, 0.84]
    } else {
        [0.065, 0.082, 0.060, 0.80]
    };
    let panel_border = if any_broken {
        [1.0, 0.22 + 0.16 * pulse, 0.18 + 0.10 * pulse, 0.78 + 0.22 * pulse]
    } else {
        [0.58, 0.66, 0.44, 0.84]
    };
    b.ui_panel(
        x,
        y,
        card_w,
        card_h,
        -5.0 * unit,
        panel_tint,
        panel_border,
        true,
        w,
        h,
    );

    let bar_h = (3.0 * unit).round().clamp(2.0, 6.0);
    for (i, &(tag, dur)) in worn[..count].iter().enumerate() {
        let cx = (x + pad + i as f32 * (cell_w + gap)).round();
        let cy = (y + pad).round();
        let broken = dur == 0;
        let frac = f32::from(dur) / 255.0;
        let pct = if broken {
            0u8
        } else {
            (frac * 100.0).round().max(1.0) as u8
        };
        let cell_fill = if broken {
            [0.34 + 0.22 * pulse, 0.05, 0.04, 0.88]
        } else {
            [0.04, 0.055, 0.042, 0.72]
        };
        b.rect(cx, cy, cell_w, cell_h, cell_fill);
        if broken {
            b.rect_outline(
                cx,
                cy,
                cell_w,
                cell_h,
                1.2,
                [1.0, 0.24 + 0.16 * pulse, 0.18, 0.82 + 0.18 * pulse],
            );
        }

        let lbl_fs = (0.95 * unit)
            .clamp(0.75, 1.9)
            .min((cell_w - 4.0).max(8.0) / (tag.chars().count() as f32 * 6.0))
            .max(0.60);
        let lbl_w = tag.chars().count() as f32 * 6.0 * lbl_fs;
        let lbl_col = if broken {
            [1.0, 0.84, 0.78, 1.0]
        } else {
            MUTED
        };
        shadow(
            b,
            (cx + (cell_w - lbl_w) * 0.5).round(),
            (cy + 2.0 * unit).round(),
            lbl_fs,
            tag,
            lbl_col,
        );

        let pct_txt = format!("{pct}%");
        let pct_fs = (1.05 * unit)
            .clamp(0.78, 2.0)
            .min((cell_w - 4.0).max(8.0) / (pct_txt.len() as f32 * 6.0))
            .max(0.60);
        let pct_w = pct_txt.len() as f32 * 6.0 * pct_fs;
        let (pct_col, bar_col) = if broken {
            let red = [1.0, 0.26 + 0.22 * pulse, 0.20 + 0.14 * pulse, 0.82 + 0.18 * pulse];
            (red, red)
        } else if frac > 0.6 {
            ([0.78, 0.96, 0.76, 1.0], [0.40, 0.90, 0.48, 0.96])
        } else if frac > 0.3 {
            ([1.0, 0.84, 0.38, 1.0], [0.96, 0.74, 0.22, 0.96])
        } else {
            (ALERT, ALERT)
        };
        let pct_y = (cy + (cell_h - bar_h - 3.0 - 7.0 * pct_fs).max(2.0 + 7.0 * lbl_fs) - 1.0)
            .min(cy + cell_h - bar_h - 7.0 * pct_fs - 2.0)
            .max(cy + 2.0)
            .round();
        shadow(
            b,
            (cx + (cell_w - pct_w) * 0.5).round(),
            pct_y,
            pct_fs,
            &pct_txt,
            pct_col,
        );

        let bar_border = if broken {
            [1.0, 0.24 + 0.18 * pulse, 0.18, 0.80 + 0.20 * pulse]
        } else {
            [0.24, 0.30, 0.22, 0.60]
        };
        b.ui_progress_bar(
            cx + 2.5,
            (cy + cell_h - bar_h - 2.0).round(),
            (cell_w - 5.0).max(4.0),
            bar_h,
            frac,
            [0.05, 0.06, 0.05, 0.88],
            bar_col,
            bar_border,
        );
    }
}

/// Sleek frosted gear equip/remove progress bar on the main combat HUD even when `G` is closed.
fn draw_gear_action_progress(
    b: &mut HudBatch,
    st: &ExtractedHudState,
    l: &Layout,
    w: f32,
    h: f32,
    top: &mut f32,
) {
    let Some(gear) = st.tactical.gear.as_ref() else {
        return;
    };
    if gear.active_action_kind == GEAR_ACTION_NONE || gear.active_action_progress_q == 0 {
        return;
    }
    let unit = l.unit;
    let frac = (f32::from(gear.active_action_progress_q) / 255.0).clamp(0.0, 1.0);
    let pct = (frac * 100.0).round() as u32;
    let lbl = gear_action_label_ru(gear.active_action_kind);
    let max_w = (w - 12.0).max(80.0);
    let bar_w = (220.0 * unit).round().clamp(140.0_f32.min(max_w), max_w);
    let bar_h = (26.0 * unit).round().clamp(20.0, 44.0);
    *top = (*top - bar_h - (6.0 * unit).round()).max(6.0);
    let hi_x = (w - bar_w - 4.0).max(4.0);
    let bx = (l.cx - bar_w * 0.5).clamp(4.0, hi_x).round();
    let hi_y = (h - bar_h - 4.0).max(4.0);
    let by = (*top).clamp(4.0, hi_y).round();

    b.ui_panel(
        bx,
        by,
        bar_w,
        bar_h,
        -5.0 * unit,
        [0.065, 0.082, 0.060, 0.84],
        [0.88, 0.72, 0.26, 0.90],
        true,
        w,
        h,
    );

    let pad_x = (8.0 * unit).round().max(5.0);
    let pct_txt = format!("{pct}%");
    let text_avail = (bar_w - pad_x * 2.0).max(32.0);
    let total_chars = (lbl.chars().count() + pct_txt.len() + 2) as f32;
    let fs = (1.02 * unit)
        .clamp(0.75, 1.8)
        .min(text_avail / (total_chars * 6.0))
        .max(0.62);
    let ty = (by + 4.0 * unit).round();
    shadow(b, bx + pad_x, ty, fs, lbl, IVORY);
    let pct_w = pct_txt.len() as f32 * 6.0 * fs;
    shadow(
        b,
        (bx + bar_w - pad_x - pct_w).round(),
        ty,
        fs,
        &pct_txt,
        [0.98, 0.84, 0.36, 1.0],
    );

    let pb_h = (4.0 * unit).round().clamp(3.0, 7.0);
    b.ui_progress_bar(
        bx + pad_x,
        (by + bar_h - pb_h - 4.0 * unit).round(),
        (bar_w - pad_x * 2.0).max(16.0),
        pb_h,
        frac,
        [0.05, 0.06, 0.05, 0.90],
        [0.94, 0.76, 0.26, 1.0],
        [0.36, 0.42, 0.28, 0.65],
    );
}

pub(super) fn draw(b: &mut HudBatch, st: &ExtractedHudState, w: f32, h: f32) -> f32 {
    let Some(foot) = &st.foot else {
        return h - 100.;
    };
    let l = Layout::new(w, h, foot.gui_scale);
    let left = coordinates(b, &l, foot.xyz);
    let mut top = l.top - 0.62 * l.pitch;
    if let Some(hint) = st.tactical.inspect_hint.or_else(|| held_gear_hint(st)) {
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
    draw_combat_armor_hud(b, st, &l, w, h, top);
    draw_gear_action_progress(b, st, &l, w, h, &mut top);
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

    fn has_text(verts: &[HudVertex], label: &str) -> bool {
        let mut sample = HudBatch::new();
        sample.text(0.0, 0.0, 1.0, label, IVORY);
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
    fn combat_armor_hud_pulses_red_zero_percent_on_broken_piece_and_hides_when_empty() {
        use sector0_protocol::messages::PlayerGearSyncMsg;
        let mut st = ExtractedHudState {
            foot: Some(FootHud::visible()),
            elapsed_s: 0.0,
            ..Default::default()
        };
        let baseline = render(&st, 1280.0, 720.0);
        // Empty gear (nothing worn) must emit zero armor HUD vertices.
        st.tactical.gear = Some(PlayerGearSyncMsg {
            entity_id: 1,
            helmet_id: String::new(),
            helmet_dur_q: 0,
            vest_id: String::new(),
            vest_dur_q: 0,
            front_plate_id: String::new(),
            front_plate_dur_q: 0,
            back_plate_id: String::new(),
            back_plate_dur_q: 0,
            backpack_id: String::new(),
            gear_flags: 0,
            active_action_kind: GEAR_ACTION_NONE,
            active_action_progress_q: 0,
            total_gear_kg_q: 0,
        });
        assert_eq!(render(&st, 1280.0, 720.0).len(), baseline.len());

        // Worn helmet + vest + broken front plate + intact back plate.
        st.tactical.gear = Some(PlayerGearSyncMsg {
            entity_id: 1,
            helmet_id: "helmet_6b47".to_owned(),
            helmet_dur_q: 255,
            vest_id: "vest_6b45".to_owned(),
            vest_dur_q: 180,
            front_plate_id: "plate_ceramic_4".to_owned(),
            front_plate_dur_q: 0,
            back_plate_id: "plate_steel_5".to_owned(),
            back_plate_dur_q: 204,
            backpack_id: String::new(),
            gear_flags: 0,
            active_action_kind: GEAR_ACTION_NONE,
            active_action_progress_q: 0,
            total_gear_kg_q: 840,
        });
        let v_t0 = render(&st, 1280.0, 720.0);
        assert!(v_t0.len() > baseline.len());
        assert!(v_t0.iter().any(|v| v.mode == 14.0), "combat armor card must be frosted");
        for lbl in ["ШЛМ", "ЖИЛ", "ПЕР", "ЗАД", "0%"] {
            assert!(has_text(&v_t0, lbl), "missing combat armor label `{lbl}`");
        }
        assert!(
            v_t0.iter()
                .any(|v| v.color[0] > 0.95 && v.color[1] < 0.50 && v.color[3] > 0.75),
            "broken plate must render red danger highlight"
        );
        // Pulse phase shifts color across elapsed_s.
        st.elapsed_s = 0.21;
        let v_t1 = render(&st, 1280.0, 720.0);
        assert_eq!(v_t0.len(), v_t1.len());
        assert!(
            v_t0.iter().zip(&v_t1).any(|(a, b)| (a.color[1] - b.color[1]).abs() > 0.05),
            "broken armor indicator must pulse over time"
        );
        // Fits in-bounds and clear of hotbar across tiny, standard, and 4K viewports.
        for (w, h) in [(320.0, 240.0), (640.0, 360.0), (1280.0, 720.0), (3840.0, 2160.0)] {
            let verts = render(&st, w, h);
            assert!(
                verts.iter().all(|v| v.pos_px[0].is_finite()
                    && v.pos_px[1].is_finite()
                    && (0.0..=w).contains(&v.pos_px[0])
                    && (0.0..=h).contains(&v.pos_px[1])),
                "{w}x{h}: combat armor HUD clipped outside viewport"
            );
        }
        // Hidden cleanly when foot HUD is suppressed (vehicle / menu / F1 hidden / modal).
        st.foot = None;
        assert!(render(&st, 1280.0, 720.0).is_empty());
    }

    #[test]
    fn gear_equip_progress_bar_and_held_gear_hint_render_on_main_hud() {
        use sector0_protocol::messages::PlayerGearSyncMsg;
        let mut st = ExtractedHudState {
            foot: Some(FootHud::visible()),
            selected_hotbar_slot: 0,
            ..Default::default()
        };
        let mut b_base = HudBatch::new();
        let top_base = draw(&mut b_base, &st, 1280.0, 720.0);

        st.hotbar_slots[0] = Some(HotbarSlotVisual {
            item_id: "plate_ceramic_4".to_owned(),
            count: 1,
            ..Default::default()
        });
        st.tactical.gear = Some(PlayerGearSyncMsg {
            entity_id: 1,
            helmet_id: String::new(),
            helmet_dur_q: 0,
            vest_id: "vest_6b45".to_owned(),
            vest_dur_q: 255,
            front_plate_id: String::new(),
            front_plate_dur_q: 0,
            back_plate_id: String::new(),
            back_plate_dur_q: 0,
            backpack_id: String::new(),
            gear_flags: 0,
            active_action_kind: GEAR_ACTION_SWAP_FRONT_PLATE,
            active_action_progress_q: 128,
            total_gear_kg_q: 360,
        });
        let mut b_act = HudBatch::new();
        let top_act = draw(&mut b_act, &st, 1280.0, 720.0);
        assert!(top_act < top_base, "equip progress bar must shift panel_top upward for toasts");
        assert!(has_text(&b_act.verts, "ПЕРЕДНЯЯ ПЛИТА"));
        assert!(has_text(&b_act.verts, "50%"));
        assert!(has_text(&b_act.verts, HELD_GEAR_HINT));
        assert!(b_act.verts.iter().all(|v| v.pos_px[0].is_finite()
            && v.pos_px[1].is_finite()
            && (0.0..=1280.0).contains(&v.pos_px[0])
            && (0.0..=720.0).contains(&v.pos_px[1])));
    }
}
