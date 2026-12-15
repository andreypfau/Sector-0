//! Sector-0 title and settings. Input and drawing share physical-pixel rectangles.
use super::{ExtractedMenuHud, HudBatch, MenuAction};
use crate::menu::{MenuRect, Setting, SettingsDraft, build_menu_layout, settings_layout};

type Color = [f32; 4];
const IVORY: Color = [0.958, 0.941, 0.844, 1.];
const MUTED: Color = [0.777, 0.787, 0.675, 1.];
const GOLD: Color = [0.966, 0.723, 0.292, 1.];
const INK: Color = [0.10, 0.113, 0.078, 1.];
const EDGE: Color = [0.743, 0.739, 0.537, 0.46];
const FILL: Color = [0.107, 0.127, 0.095, 0.88];
const HOVER: Color = [0.233, 0.255, 0.169, 0.98];

fn plate(b: &mut HudBatch, r: MenuRect, s: f32, fill: Color, edge: Color) {
    b.chamfered_panel(r.x, r.y, r.w, r.h, 5. * s, fill, edge, s.max(1.));
}
fn center(b: &mut HudBatch, r: MenuRect, scale: f32, text: &str, color: Color) {
    let (x, y) = r.center();
    b.text_centered(x, (y - 3.5 * scale).round(), scale, text, color);
}

fn button(b: &mut HudBatch, r: MenuRect, s: f32, highlight: bool, primary: bool) {
    let (fill, stroke) = match (primary, highlight) {
        (true, true) => ([1., 0.82, 0.41, 1.], IVORY),
        (true, false) => (GOLD, [1., 0.85, 0.52, 1.]),
        (false, true) => (HOVER, GOLD),
        _ => (FILL, EDGE),
    };
    plate(b, r, s, fill, stroke);
}

// Heavy seven-column pixel lettering, drawn independently of the small HUD font.
fn wordmark(b: &mut HudBatch, x: f32, y: f32, width: f32) {
    const LOGO: [[u8; 9]; 8] = [
        [62, 127, 96, 96, 62, 3, 3, 127, 62],
        [127, 127, 96, 96, 126, 96, 96, 127, 127],
        [62, 127, 99, 96, 96, 96, 99, 127, 62],
        [127, 127, 28, 28, 28, 28, 28, 28, 28],
        [62, 127, 99, 99, 99, 99, 99, 127, 62],
        [126, 127, 99, 99, 126, 124, 110, 103, 99],
        [0, 0, 0, 62, 62, 0, 0, 0, 0],
        [62, 127, 99, 103, 107, 115, 99, 127, 62],
    ];
    let p = width / 63.;
    for (i, glyph) in LOGO.iter().enumerate() {
        for (row, &mask) in glyph.iter().enumerate() {
            let mut k = 0;
            while k < 7 {
                let start = k;
                while k < 7 && (mask & (64 >> k)) != 0 {
                    k += 1;
                }
                if k > start {
                    let x0 = (x + (8 * i + start) as f32 * p).round();
                    let x1 = (x + (8 * i + k) as f32 * p).round();
                    let y0 = (y + row as f32 * p).round();
                    b.rect(
                        x0,
                        y0,
                        x1 - x0,
                        (y + (row + 1) as f32 * p).round() - y0,
                        if i < 6 { IVORY } else { GOLD },
                    );
                }
                k += 1;
            }
        }
    }
}

fn chevron(b: &mut HudBatch, x: f32, y: f32, s: f32, color: Color) {
    for dy in [-7., 7.] {
        b.line(x, y + dy * s, x + 7. * s, y, 3. * s, color);
    }
}

pub(super) fn draw(b: &mut HudBatch, w: f32, h: f32, m: &ExtractedMenuHud) {
    if m.paused {
        b.rect(0., 0., w, h, [0.055, 0.065, 0.045, 0.68]);
    } else {
        let light = if m.settings.is_some() { 0.32 } else { 1. };
        b.push_quad(0., 0., w, h, [0., 0.], [1., 1.], [1., 1., 1., light], 8.);
    }
    if let Some(options) = m.settings {
        settings(b, w, h, m, &options);
        return;
    }
    if m.paused {
        let controls = crate::menu::pause_layout(w, h);
        let r = controls[0].rect;
        let s = r.w / 348.;
        wordmark(b, r.x, r.y - 94. * s, r.w);
        for btn in controls {
            let primary = btn.action == MenuAction::Resume;
            button(b, btn.rect, s, m.hovered == Some(btn.action), primary);
            center(
                b,
                btn.rect,
                2.25 * s,
                btn.label,
                if primary { INK } else { IVORY },
            );
        }
        return;
    }
    let layout = build_menu_layout(w, h);
    let p = layout.panel;
    let s = p.w / 410.;
    let over = |a| m.hovered == Some(a);
    wordmark(b, p.x, p.y, p.w);
    b.rect(p.x, p.y + 82. * s, 48. * s, 3. * s, GOLD);
    b.rect(p.x + 55. * s, p.y + 83. * s, 355. * s, s, EDGE);
    for (r, label, value, focus, action) in [
        (
            layout.server_field,
            "АДРЕС СЕРВЕРА",
            &m.server_input,
            m.focus_server,
            MenuAction::FocusServer,
        ),
        (
            layout.username_field,
            "ПОЗЫВНОЙ",
            &m.username_input,
            !m.focus_server,
            MenuAction::FocusUsername,
        ),
    ] {
        let active = focus && !m.connecting;
        b.text(
            r.x,
            r.y - 24. * s,
            1.65 * s,
            label,
            if active { GOLD } else { MUTED },
        );
        plate(
            b,
            r,
            s,
            if over(action) { HOVER } else { FILL },
            if active { GOLD } else { EDGE },
        );
        let scale = 2.35 * s;
        let edit = if focus { m.edit } else { Default::default() };
        let scroll = edit.scroll(value);
        let text: String = value.chars().skip(scroll).take(26).collect();
        if active {
            let selected = edit.range(value);
            let lo = selected.start.saturating_sub(scroll).min(26);
            let hi = selected.end.saturating_sub(scroll).min(26);
            if hi > lo {
                b.rect(
                    r.x + 16. * s + 6. * scale * lo as f32,
                    r.y + 14. * s,
                    6. * scale * (hi - lo) as f32,
                    23. * s,
                    [0.44, 0.36, 0.15, 0.95],
                );
            }
        }
        b.text(r.x + 16. * s, r.y + 17. * s, scale, &text, IVORY);
        if active {
            b.rect(
                r.x + 16. * s + 6. * scale * (edit.position(value) - scroll) as f32,
                r.y + 15. * s,
                2. * s,
                20. * s,
                GOLD,
            );
        }
    }
    let row = layout.chunks_row;
    b.text(row.x, row.y + 10. * s, 1.8 * s, "ЧАНКИ", MUTED);
    b.text_right(
        row.x + 151. * s,
        row.y + 9. * s,
        2.2 * s,
        &m.view_distance.to_string(),
        IVORY,
    );
    for btn in layout.chunk_buttons {
        let selected = btn.action == MenuAction::SetViewDist(m.view_distance);
        button(b, btn.rect, s, over(btn.action), selected);
        center(
            b,
            btn.rect,
            2. * s,
            btn.label,
            if selected { INK } else { IVORY },
        );
    }

    let join = layout.connect_btn;
    button(b, join, s, over(MenuAction::Connect), !m.connecting);
    if m.connecting {
        center(b, join, 2.35 * s, "ПОДКЛЮЧЕНИЕ...", IVORY);
    } else {
        b.text(
            join.x + 24. * s,
            join.y + 20. * s,
            2.6 * s,
            "ПОДКЛЮЧИТЬСЯ",
            INK,
        );
        for dx in [366., 377.] {
            chevron(b, join.x + dx * s, join.y + 29. * s, s, INK);
        }
    }

    let opts = layout.settings_btn;
    button(b, opts, s, over(MenuAction::Settings), false);
    b.text(
        opts.x + 66. * s,
        opts.y + 17. * s,
        2. * s,
        "НАСТРОЙКИ",
        IVORY,
    );
    for (i, x) in [31., 39., 33.].into_iter().enumerate() {
        let y = opts.y + (16. + 8. * i as f32) * s;
        b.rect(opts.x + 24. * s, y, 22. * s, 2. * s, MUTED);
        b.rect(opts.x + x * s, y - 2. * s, 4. * s, 6. * s, IVORY);
    }
    let quit = layout.quit_btn;
    button(b, quit, s, over(MenuAction::Quit), false);
    b.text(quit.x + 60. * s, quit.y + 17. * s, 2. * s, "ВЫХОД", IVORY);
    let x = quit.x + 24. * s;
    let y = quit.y + 14. * s;
    b.rect(x, y, 2. * s, 20. * s, MUTED);
    for dy in [0., 18.] {
        b.rect(x, y + dy * s, 11. * s, 2. * s, MUTED);
    }
    b.rect(x + 6. * s, y + 9. * s, 14. * s, 2. * s, IVORY);
    chevron(b, x + 14. * s, y + 10. * s, 0.75 * s, IVORY);

    let r = layout.status_box;
    if m.status_text.is_empty() {
        b.text(
            r.x,
            r.y + 4. * s,
            1.47 * s,
            "TAB  СМЕНИТЬ ПОЛЕ     DEL  ОЧИСТИТЬ",
            MUTED,
        );
    } else {
        let color = if m.status_is_error {
            [1., 0.61, 0.46, 1.]
        } else {
            IVORY
        };
        for i in 0..2 {
            let text: String = m.status_text.chars().skip(i * 40).take(40).collect();
            b.text(r.x, r.y + i as f32 * 16. * s, 1.65 * s, &text, color);
        }
    }
}

fn settings(b: &mut HudBatch, w: f32, h: f32, m: &ExtractedMenuHud, options: &SettingsDraft) {
    let layout = settings_layout(w, h);
    let p = layout.panel;
    let s = p.w / 960.;
    b.chamfered_panel(
        p.x,
        p.y,
        p.w,
        p.h,
        12. * s,
        [0.077, 0.091, 0.066, 0.965],
        EDGE,
        1.3 * s,
    );
    b.rect(p.x + 34. * s, p.y + 31. * s, 5. * s, 29. * s, GOLD);
    b.text(p.x + 55. * s, p.y + 32. * s, 4. * s, "НАСТРОЙКИ", IVORY);
    wordmark(b, p.x + 785. * s, p.y + 35. * s, 141. * s);
    b.rect(p.x + 34. * s, p.y + 80. * s, 892. * s, s, EDGE);
    for (x, label) in [(34., "ГРАФИКА"), (496., "ЭКРАН И ИНТЕРФЕЙС")] {
        b.text(p.x + x * s, p.y + 94. * s, 1.9 * s, label, GOLD);
    }
    b.text(p.x + 34. * s, p.y + 428. * s, 1.9 * s, "ЗВУК", GOLD);
    for (field, r) in Setting::ALL.into_iter().zip(layout.rows) {
        let over = matches!(m.hovered,Some(MenuAction::Adjust(f,_)) if field==f);
        let x = r.x;
        let y = r.y;
        b.rect(
            x,
            y,
            r.w,
            r.h,
            if over {
                HOVER
            } else {
                [0.162, 0.181, 0.130, 0.88]
            },
        );
        b.text(x + 14. * s, y + 15. * s, 1.85 * s, field.label(), IVORY);
        let value = field.value(options);
        if let Some(active) = field.toggle(options) {
            let tint = if active { GOLD } else { MUTED };
            b.text_right(x + 355. * s, y + 15. * s, 1.85 * s, &value, tint);
            b.rect(
                x + 375. * s,
                y + 12. * s,
                40. * s,
                20. * s,
                if active {
                    GOLD
                } else {
                    [0.33, 0.347, 0.26, 1.]
                },
            );
            let dx = if active { 397. } else { 378. };
            b.rect(
                x + dx * s,
                y + 15. * s,
                15. * s,
                14. * s,
                if active { INK } else { IVORY },
            );
        } else {
            b.text_centered(x + 354. * s, y + 15. * s, 1.95 * s, &value, IVORY);
        }
    }
    for btn in &layout.buttons {
        let hover = m.hovered == Some(btn.action);
        if btn.action == MenuAction::BindPtt {
            let r = btn.rect;
            let active = options.binding_ptt;
            b.rect(
                r.x,
                r.y,
                r.w,
                r.h,
                if active || hover {
                    HOVER
                } else {
                    [0.162, 0.181, 0.130, 0.88]
                },
            );
            let baseline = r.y + 15. * s;
            b.text(r.x + 14. * s, baseline, 1.9 * s, "ПЕРЕДАЧА ПО РАЦИИ", IVORY);
            let hint = if active {
                "DEL  СНЯТЬ     ESC  ОТМЕНА"
            } else {
                "УДЕРЖИВАТЬ ДЛЯ СВЯЗИ"
            };
            b.text(r.x + 276. * s, baseline + s, 1.6 * s, hint, MUTED);
            let key = if active {
                "НАЖМИТЕ КЛАВИШУ"
            } else {
                options.hud.radio_ptt.label()
            };
            b.text_right(r.x + r.w - 16. * s, baseline, 1.9 * s, key, GOLD);
            continue;
        }
        if btn.label.is_empty() {
            continue;
        }
        let primary = btn.action == MenuAction::Apply;
        button(b, btn.rect, s, hover, primary);
        let scale = if matches!(btn.action, MenuAction::Adjust(..)) {
            2.3
        } else {
            2.
        };
        center(
            b,
            btn.rect,
            scale * s,
            btn.label,
            if primary { INK } else { IVORY },
        );
    }
}
