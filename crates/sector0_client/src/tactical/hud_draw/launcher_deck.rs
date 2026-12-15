//! Pseudo-3D hardware control deck for Lancet-3 and Shahed-136 ground launchers.
//! Uses the same logical-space hardware language as the cab radio (`radio_ui`),
//! reusing the procedural knurled dial sprite strip already packed in `HudBatch`.

use bevy::math::Vec2;
use sector0_protocol::messages::UavLauncherStateMsg;

use crate::render::hud_2d::HudBatch;
use crate::tactical::uav::{LauncherDeckAction, LauncherDeckButton, UavProfile};
use crate::tactical::{UiBtnStyle, UiRect};

type Color = [f32; 4];

pub(crate) const PANEL_W: f32 = 412.0;
pub(crate) const PANEL_H: f32 = 248.0;

const KNOB_SPRITE_W: u32 = 46;
const KNOB_SPRITE_H: u32 = 54;
const KNOB_FRAMES: u32 = 8;
const KNOB_TEETH: f32 = 24.0;
const KNOB_PERIOD: f32 = std::f32::consts::TAU / KNOB_TEETH;

const AMBER: Color = [1.0, 0.698, 0.220, 1.0];
const GREEN: Color = [0.329, 0.949, 0.471, 1.0];
const CYAN: Color = [0.28, 0.88, 0.96, 1.0];
const RED: Color = [1.0, 0.30, 0.18, 1.0];
const OFF_LED: Color = [0.14, 0.17, 0.15, 1.0];

/// Rotary knobs on the launcher control deck.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LauncherKnob {
    Azimuth,
    Altitude,
}

/// Interactive visual animation state for the pseudo-3D launcher deck.
#[derive(Clone, Copy, Debug)]
pub struct LauncherDeckAnim {
    /// Open/close transition progress (`0.0` closed .. `1.0` fully open).
    pub phase: f32,
    pub closing: bool,
    pub last_press: Option<LauncherDeckAction>,
    /// Press sink animation (`1.0` slammed down .. `0.0` released).
    pub press_depth: f32,
    /// Action currently held down by the left mouse button.
    pub held_action: Option<LauncherDeckAction>,
    /// Rotary knob currently dragged by the left mouse button.
    pub drag_knob: Option<LauncherKnob>,
    /// Accumulated horizontal/vertical drag pixels toward the next detent step.
    pub drag_accum_px: f32,
    /// Spring-damped azimuth display angle in degrees (unwrapped so needle spins smoothly).
    pub smooth_azm_deg: f32,
    /// Spring-damped altitude display in meters.
    pub smooth_alt_m: f32,
    /// 4-step mechanical detent counters (`[azimuth, altitude]`) for pitch-varied tick cues.
    pub detents: [u8; 2],
    /// Elapsed UI time in seconds for subtle armed LED breathing.
    pub elapsed_s: f32,
    /// Cached snapshot of the last active launcher so the closing ease-out renders smoothly.
    pub last_launcher_id: Option<u32>,
    /// Short-lived target yaw accumulator `(target_yaw_rad, ttl_s)` so rapid knob turns stack.
    pub commanded_yaw: Option<(f32, f32)>,
}

impl Default for LauncherDeckAnim {
    fn default() -> Self {
        Self {
            phase: 0.0,
            closing: false,
            last_press: None,
            press_depth: 0.0,
            held_action: None,
            drag_knob: None,
            drag_accum_px: 0.0,
            smooth_azm_deg: 0.0,
            smooth_alt_m: 110.0,
            detents: [0, 0],
            elapsed_s: 0.0,
            last_launcher_id: None,
            commanded_yaw: None,
        }
    }
}

/// Clockwise compass azimuth in degrees (`0° = North/-Z`, `90° = East/+X`) matching
/// `uav_server_forward(yaw_rad, 0) = (-sin(yaw), 0, -cos(yaw))`.
#[must_use]
pub(crate) fn launcher_compass_deg(yaw_rad: f32) -> f32 {
    (-yaw_rad).to_degrees().rem_euclid(360.0)
}

impl LauncherDeckAnim {
    pub fn open(&mut self, launcher: &UavLauncherStateMsg, alt_m: f32) {
        self.closing = false;
        self.held_action = None;
        self.drag_knob = None;
        self.drag_accum_px = 0.0;
        self.commanded_yaw = None;
        self.last_launcher_id = Some(launcher.launcher_id);
        let azm = launcher_compass_deg(launcher.yaw_rad);
        if self.phase <= 0.05 {
            self.smooth_azm_deg = azm;
            self.smooth_alt_m = alt_m;
        }
        self.phase = self.phase.max(0.08);
    }

    pub fn reset(&mut self) {
        self.phase = 0.0;
        self.closing = false;
        self.last_press = None;
        self.press_depth = 0.0;
        self.held_action = None;
        self.drag_knob = None;
        self.drag_accum_px = 0.0;
        self.commanded_yaw = None;
    }

    pub fn begin_close(&mut self) {
        self.closing = true;
        self.held_action = None;
        self.drag_knob = None;
        self.drag_accum_px = 0.0;
    }

    pub fn trigger_press(&mut self, action: LauncherDeckAction) {
        self.last_press = Some(action);
        self.press_depth = 1.0;
    }

    pub fn next_detent_rate(&mut self, knob: LauncherKnob) -> f32 {
        let idx = usize::from(knob == LauncherKnob::Altitude);
        self.detents[idx] = (self.detents[idx] + 1) & 3;
        0.94 + f32::from(self.detents[idx]) * 0.04
    }

    /// Steps commanded yaw relative to any in-flight rotation so rapid knob turns stack cleanly.
    pub fn step_commanded_yaw(&mut self, current_yaw_rad: f32, delta_rad: f32) -> f32 {
        let base = self.commanded_yaw.map_or(current_yaw_rad, |(y, _)| y);
        let next = base + delta_rad;
        self.commanded_yaw = Some((next, 1.8));
        next
    }

    /// Cubic ease matching cab radio open/close lift.
    #[must_use]
    pub fn lift(self) -> f32 {
        let p = self.phase.clamp(0.0, 1.0);
        let inv = 1.0 - p;
        1.0 - inv * inv * inv
    }

    /// Advances open/close ease, button spring rebound, and damped dial needles.
    /// Returns `true` when a closing animation has finished and the panel should deactivate.
    pub fn step(&mut self, dt: f32, target_azm_deg: f32, target_alt_m: f32) -> bool {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.1)
        } else {
            0.0
        };
        self.elapsed_s += dt;
        let rate = if self.closing { -6.8 } else { 6.2 };
        self.phase = (self.phase + rate * dt).clamp(0.0, 1.0);
        if self.press_depth > 0.0 {
            self.press_depth = (self.press_depth - dt * 6.5).max(0.0);
            if self.press_depth == 0.0 {
                self.last_press = None;
            }
        }
        if let Some((y, ttl)) = self.commanded_yaw {
            let next_ttl = ttl - dt;
            self.commanded_yaw = (next_ttl > 0.0).then_some((y, next_ttl));
        }
        let k = 1.0 - (-dt * 14.0).exp();
        // Shortest-arc azimuth tracking so 355° -> 10° spins clockwise cleanly.
        let mut diff = (target_azm_deg - self.smooth_azm_deg).rem_euclid(360.0);
        if diff > 180.0 {
            diff -= 360.0;
        }
        self.smooth_azm_deg += diff * k;
        self.smooth_alt_m += (target_alt_m - self.smooth_alt_m) * k;
        self.closing && self.phase <= 0.0
    }
}

/// Screen-space placement of the `412×248` logical chassis.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DeckTransform {
    pub origin: Vec2,
    pub scale: f32,
}

impl DeckTransform {
    #[must_use]
    pub(crate) fn compute(viewport_w: f32, viewport_h: f32, lift: f32) -> Self {
        let w = viewport_w.max(320.0);
        let h = viewport_h.max(240.0);
        let full_scale = ((w * 0.80) / PANEL_W)
            .min((h * 0.72) / PANEL_H)
            .clamp(0.72, 3.2);
        let t = lift.clamp(0.0, 1.0);
        let scale = full_scale * (0.88 + 0.12 * t);
        let drop_y = (1.0 - t) * 28.0;
        let origin = Vec2::new(
            (w - PANEL_W * scale) * 0.5,
            (h - PANEL_H * scale) * 0.5 + drop_y,
        );
        Self { origin, scale }
    }

    #[must_use]
    pub(crate) fn to_screen(self, p: Vec2) -> Vec2 {
        self.origin + p * self.scale
    }

    #[must_use]
    pub(crate) fn to_local(self, p: Vec2) -> Vec2 {
        (p - self.origin) / self.scale.max(0.001)
    }

    #[must_use]
    pub(crate) fn rect_to_screen(self, x: f32, y: f32, w: f32, h: f32) -> UiRect {
        UiRect::new(
            self.origin.x + x * self.scale,
            self.origin.y + y * self.scale,
            w * self.scale,
            h * self.scale,
        )
    }
}

const KNOBS: [(LauncherKnob, Vec2, f32); 2] = [
    (LauncherKnob::Azimuth, Vec2::new(56.0, 152.0), 17.0),
    (LauncherKnob::Altitude, Vec2::new(142.0, 152.0), 17.0),
];

/// Logical button boxes inside `412×248`.
const BTN_SPECS: [(LauncherDeckAction, f32, f32, f32, f32); 10] = [
    (LauncherDeckAction::RotateLeft, 20.0, 177.0, 22.0, 16.0),
    (LauncherDeckAction::RotateRight, 70.0, 177.0, 22.0, 16.0),
    (LauncherDeckAction::AltMinus, 106.0, 177.0, 22.0, 16.0),
    (LauncherDeckAction::AltPlus, 156.0, 177.0, 22.0, 16.0),
    (LauncherDeckAction::ToggleTerminal, 190.0, 134.0, 98.0, 24.0),
    (LauncherDeckAction::OpenTablet, 296.0, 134.0, 98.0, 24.0),
    (LauncherDeckAction::Reload, 190.0, 168.0, 98.0, 24.0),
    (LauncherDeckAction::PackUp, 296.0, 168.0, 98.0, 24.0),
    (LauncherDeckAction::DirectFire, 18.0, 204.0, 274.0, 30.0),
    (LauncherDeckAction::Close, 304.0, 204.0, 90.0, 30.0),
];

/// Returns which rotary knob (if any) lies under a screen-space cursor position.
#[must_use]
pub(crate) fn hit_knob(w: f32, h: f32, lift: f32, cursor_px: Vec2) -> Option<LauncherKnob> {
    let tf = DeckTransform::compute(w, h, lift);
    let local = tf.to_local(cursor_px);
    for (knob, center, radius) in KNOBS {
        if local.distance(center) <= radius + 5.0 {
            return Some(knob);
        }
    }
    None
}

/// Builds screen-space panel rect and clickable buttons matching the pseudo-3D deck geometry.
#[must_use]
pub(crate) fn build_layout(
    w: f32,
    h: f32,
    launcher: &UavLauncherStateMsg,
    alt_m: f32,
    terminal_mode: u8,
    lift: f32,
) -> (UiRect, Vec<LauncherDeckButton>) {
    let tf = DeckTransform::compute(w, h, lift);
    let panel = tf.rect_to_screen(0.0, 0.0, PANEL_W, PANEL_H);
    let can_rot = launcher.state == 0 || launcher.state == 3;
    let can_pack = launcher.state == 0 || launcher.state == 3;
    let can_reload = launcher.state == 3;
    let can_fire = launcher.state == 0;

    let mut btns = Vec::with_capacity(BTN_SPECS.len());
    for (action, x, y, bw, bh) in BTN_SPECS {
        let (label, style, enabled) = match action {
            LauncherDeckAction::RotateLeft => (
                "-".to_owned(),
                if can_rot {
                    UiBtnStyle::Normal
                } else {
                    UiBtnStyle::Disabled
                },
                can_rot,
            ),
            LauncherDeckAction::RotateRight => (
                "+".to_owned(),
                if can_rot {
                    UiBtnStyle::Normal
                } else {
                    UiBtnStyle::Disabled
                },
                can_rot,
            ),
            LauncherDeckAction::AltMinus => ("-".to_owned(), UiBtnStyle::Normal, true),
            LauncherDeckAction::AltPlus => ("+".to_owned(), UiBtnStyle::Normal, true),
            LauncherDeckAction::ToggleTerminal => (
                if terminal_mode == 0 {
                    format!("ПИКИР. {:.0}М", alt_m)
                } else {
                    format!("ОРБИТА {:.0}М", alt_m)
                },
                UiBtnStyle::Selected,
                true,
            ),
            LauncherDeckAction::OpenTablet => {
                ("КАРТА [ENT]".to_owned(), UiBtnStyle::Selected, true)
            }
            LauncherDeckAction::Reload => (
                "ЗАРЯД [R]".to_owned(),
                if can_reload {
                    UiBtnStyle::Normal
                } else {
                    UiBtnStyle::Disabled
                },
                can_reload,
            ),
            LauncherDeckAction::PackUp => (
                "СВЕРН. [P]".to_owned(),
                if can_pack {
                    UiBtnStyle::Normal
                } else {
                    UiBtnStyle::Disabled
                },
                can_pack,
            ),
            LauncherDeckAction::DirectFire => (
                "ПУСК С ПУ [ПРОБЕЛ]".to_owned(),
                if can_fire {
                    UiBtnStyle::PrimaryAmber
                } else {
                    UiBtnStyle::Disabled
                },
                can_fire,
            ),
            LauncherDeckAction::Close => ("ВЫХОД".to_owned(), UiBtnStyle::Normal, true),
        };
        btns.push(LauncherDeckButton {
            action,
            rect: tf.rect_to_screen(x, y, bw, bh),
            label,
            style,
            enabled,
        });
    }
    (panel, btns)
}

#[derive(Clone, Copy)]
struct Theme {
    shahed: bool,
    accent: Color,
    plate: Color,
    plate_dark: Color,
    bevel_light: Color,
    bevel_shadow: Color,
    grain: Color,
    glass_bg: Color,
    rim: Color,
    label: Color,
}

impl Theme {
    fn for_spec(spec_id: &str) -> Self {
        let shahed = spec_id.contains("shahed");
        if shahed {
            // Field olive-green chassis with side rack grab handles and phosphor-green CRT.
            Self {
                shahed: true,
                accent: GREEN,
                plate: [0.145, 0.176, 0.153, 1.0],
                plate_dark: [0.094, 0.118, 0.102, 1.0],
                bevel_light: [0.270, 0.322, 0.282, 1.0],
                bevel_shadow: [0.052, 0.070, 0.058, 1.0],
                grain: [0.180, 0.220, 0.192, 0.42],
                glass_bg: lcd_rgb([8, 17, 11]),
                rim: [0.192, 0.252, 0.210, 1.0],
                label: [0.714, 0.776, 0.722, 1.0],
            }
        } else {
            // Lancet-3 dark graphite-steel chassis with warm amber CRT phosphor.
            Self {
                shahed: false,
                accent: AMBER,
                plate: [0.169, 0.180, 0.200, 1.0],
                plate_dark: [0.112, 0.120, 0.136, 1.0],
                bevel_light: [0.314, 0.337, 0.369, 1.0],
                bevel_shadow: [0.060, 0.068, 0.080, 1.0],
                grain: [0.208, 0.224, 0.247, 0.42],
                glass_bg: lcd_rgb([18, 13, 7]),
                rim: [0.247, 0.231, 0.204, 1.0],
                label: [0.735, 0.718, 0.672, 1.0],
            }
        }
    }
}

fn alpha([r, g, b, _]: Color, a: f32) -> Color {
    [r, g, b, a]
}

fn scale_rgb([r, g, b, a]: Color, k: f32) -> Color {
    [r * k, g * k, b * k, a]
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn lcd_rgb(rgb: [u8; 3]) -> Color {
    let [r, g, b] = rgb.map(|channel| {
        let v = f32::from(channel) / 255.0;
        let linear = if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        };
        linear.powf(1.0 / 2.2)
    });
    [r, g, b, 1.0]
}

fn dir_vec(angle: f32) -> Vec2 {
    Vec2::new(angle.sin(), -angle.cos())
}

fn knob_frame(angle: f32) -> u32 {
    ((angle.rem_euclid(KNOB_PERIOD) / KNOB_PERIOD * KNOB_FRAMES as f32).round() as u32) % KNOB_FRAMES
}

/// 7-segment display matching the cab radio's glowing LED readouts.
fn draw_7seg_digits(
    b: &mut HudBatch,
    center_x: f32,
    y: f32,
    scale: f32,
    text: &str,
    lit: Color,
    dim: Color,
) {
    let mut total_w = 0.0_f32;
    let mut widths = Vec::with_capacity(text.len());
    for ch in text.chars() {
        let cw = if ch == '.' { 3.0 } else { 5.0 * scale + 2.0 };
        widths.push(cw);
        total_w += cw;
    }
    let mut x = (center_x - total_w * 0.5).round();
    for (ch, cw) in text.chars().zip(widths) {
        if ch == '.' {
            b.rect(x, y + 6.0 * scale, scale, scale, lit);
            x += cw;
            continue;
        }
        let mask: u8 = match ch {
            '0' => 0b0111_111,
            '1' => 0b0000_110,
            '2' => 0b1011_011,
            '3' => 0b1001_111,
            '4' => 0b1100_110,
            '5' => 0b1101_101,
            '6' => 0b1111_101,
            '7' => 0b0000_111,
            '8' => 0b1111_111,
            '9' => 0b1101_111,
            '-' => 0b1000_000,
            _ => 0,
        };
        let t = (scale * 0.65).max(1.0);
        let segs = [
            (x + t, y, 3.0 * scale, t),                         // a top
            (x + 3.0 * scale + t, y + t, t, 2.5 * scale),       // b top-right
            (x + 3.0 * scale + t, y + 3.5 * scale + t, t, 2.5 * scale), // c bot-right
            (x + t, y + 6.0 * scale + t, 3.0 * scale, t),       // d bottom
            (x, y + 3.5 * scale + t, t, 2.5 * scale),           // e bot-left
            (x, y + t, t, 2.5 * scale),                         // f top-left
            (x + t, y + 3.0 * scale + t * 0.5, 3.0 * scale, t), // g middle
        ];
        for (i, &(sx, sy, sw, sh)) in segs.iter().enumerate() {
            let on = (mask & (1 << i)) != 0;
            if on {
                b.rect(sx - 0.6, sy - 0.6, sw + 1.2, sh + 1.2, alpha(lit, 0.22));
                b.rect(sx, sy, sw, sh, lit);
            } else {
                b.rect(sx, sy, sw, sh, dim);
            }
        }
        x += cw;
    }
}

fn draw_screw(b: &mut HudBatch, cx: f32, cy: f32, shadow: Color) {
    b.rect(cx - 4.0, cy - 4.0, 9.0, 9.0, shadow);
    b.rect(cx - 3.0, cy - 3.0, 7.0, 7.0, [0.337, 0.361, 0.392, 1.0]);
    b.rect(cx - 3.0, cy - 3.0, 6.0, 1.0, [0.533, 0.565, 0.596, 1.0]);
    b.rect(cx - 3.0, cy - 3.0, 1.0, 6.0, [0.502, 0.533, 0.565, 1.0]);
    b.rect(cx - 2.0, cy, 5.0, 1.0, [0.082, 0.094, 0.110, 1.0]);
    b.rect(cx, cy - 2.0, 1.0, 5.0, [0.082, 0.094, 0.110, 1.0]);
}

fn draw_recessed_glass(b: &mut HudBatch, x: f32, y: f32, w: f32, h: f32, theme: Theme) {
    b.rect(x - 1.0, y - 1.0, w + 2.0, h + 2.0, [0.039, 0.048, 0.052, 1.0]);
    b.rect(x, y, w, h, theme.glass_bg);
    b.rect(x, y, w, 1.0, [0.016, 0.024, 0.027, 1.0]);
    b.rect(x, y, 1.0, h, [0.016, 0.024, 0.027, 1.0]);
    b.rect(x, y + h - 1.0, w, 1.0, theme.rim);
    b.rect(x + w - 1.0, y, 1.0, h, theme.rim);
    // Subtle horizontal CRT scanlines + diagonal corner glare matching cab radio.
    let mut sy = y + 2.0;
    while sy < y + h - 2.0 {
        b.rect(x + 1.0, sy, w - 2.0, 1.0, [0.0, 0.0, 0.0, 0.14]);
        sy += 3.0;
    }
    let glare = (h * 0.25).min(20.0) as i32;
    for i in (0..glare).step_by(2) {
        let fi = i as f32;
        b.rect(
            x + 2.0 + fi,
            y + 1.0,
            1.0,
            (glare as f32 - fi).max(2.0),
            [0.12, 0.13, 0.14, 0.55],
        );
    }
}

fn draw_button_icon(b: &mut HudBatch, action: LauncherDeckAction, cx: f32, cy: f32, c: Color) {
    match action {
        LauncherDeckAction::ToggleTerminal => {
            // Dive chevron / trajectory icon.
            b.rect(cx - 4.0, cy - 3.0, 4.0, 1.0, c);
            b.line(cx, cy - 3.0, cx + 4.0, cy + 3.0, 1.2, c);
            b.rect(cx + 2.0, cy + 2.0, 3.0, 1.0, c);
            b.rect(cx + 4.0, cy, 1.0, 3.0, c);
        }
        LauncherDeckAction::OpenTablet => {
            // Tactical 3x3 map crosshair icon.
            b.rect_outline(cx - 4.0, cy - 4.0, 9.0, 9.0, 1.0, c);
            b.rect(cx, cy - 3.0, 1.0, 7.0, alpha(c, 0.55));
            b.rect(cx - 3.0, cy, 7.0, 1.0, alpha(c, 0.55));
            b.rect(cx - 1.0, cy - 1.0, 3.0, 3.0, c);
        }
        LauncherDeckAction::Reload => {
            // Circular reload arrow icon.
            b.rect(cx - 3.0, cy - 4.0, 6.0, 1.0, c);
            b.rect(cx - 4.0, cy - 3.0, 1.0, 6.0, c);
            b.rect(cx - 3.0, cy + 3.0, 6.0, 1.0, c);
            b.rect(cx + 3.0, cy - 3.0, 1.0, 3.0, c);
            b.rect(cx + 1.0, cy - 2.0, 3.0, 1.0, c);
        }
        LauncherDeckAction::PackUp => {
            // Downward stow/fold arrow into base tray.
            b.rect(cx, cy - 4.0, 1.0, 5.0, c);
            b.rect(cx - 2.0, cy - 1.0, 5.0, 1.0, c);
            b.rect(cx - 1.0, cy, 3.0, 1.0, c);
            b.rect(cx - 4.0, cy + 3.0, 9.0, 1.5, c);
        }
        LauncherDeckAction::DirectFire => {
            // Bold launch play/rocket chevron.
            for col in 0..5 {
                let half = 5.0 - col as f32;
                b.rect(cx - 2.0 + col as f32, cy - half, 1.2, half * 2.0, c);
            }
        }
        LauncherDeckAction::Close => {
            // Crisp X icon.
            for i in 0..7 {
                let d = i as f32 - 3.0;
                b.rect(cx + d, cy + d, 1.2, 1.2, c);
                b.rect(cx + d, cy - d, 1.2, 1.2, c);
            }
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_3d_key(
    b: &mut HudBatch,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    label: &str,
    action: LauncherDeckAction,
    theme: Theme,
    accent: Color,
    enabled: bool,
    hovered: bool,
    latched: bool,
    pulse_led: bool,
    sink_depth: f32,
    time: f32,
    is_fire: bool,
) {
    let alpha_k = if enabled { 1.0 } else { 0.62 };
    let pulse = if pulse_led {
        0.65 + 0.35 * (time * std::f32::consts::TAU * 1.1).sin()
    } else {
        1.0
    };
    let lit = enabled && (latched || pulse_led || is_fire);
    let shine = if lit { pulse } else { 0.0 };
    let sink = sink_depth.clamp(0.0, 1.0).max(if latched && !is_fire {
        0.55
    } else {
        0.0
    });
    let max_ext = if is_fire { 4.0 } else { 3.0 };
    let x0 = x - 1.0 + sink.round();
    let y0 = y - 2.0 + (sink * max_ext).round();
    let extrusion = ((1.0 - sink) * max_ext).round();

    // Recessed cutout well + outline.
    b.rect(
        x - 2.0,
        y - 2.0,
        w + 4.0,
        h + max_ext + 3.0,
        [0.036, 0.044, 0.050, alpha_k],
    );
    b.rect_outline(
        x - 2.0,
        y - 2.0,
        w + 4.0,
        h + max_ext + 3.0,
        1.0,
        alpha(mix(theme.bevel_shadow, accent, 0.32 * shine), alpha_k),
    );

    // 3D bottom extrusion skirt + cast drop shadow.
    if extrusion > 0.0 {
        b.rect(
            x0 + 1.0,
            y0 + h + extrusion - 1.0,
            w,
            extrusion,
            [0.0, 0.0, 0.0, 0.56 * alpha_k],
        );
        b.rect(
            x0,
            y0 + h - 1.0,
            w,
            extrusion,
            alpha(
                if is_fire && enabled {
                    scale_rgb(accent, 0.36)
                } else {
                    scale_rgb(theme.plate_dark, 0.72)
                },
                alpha_k,
            ),
        );
    }

    // Button cap face + top/left bevel highlight + right edge shade.
    let base_face = if is_fire && enabled {
        mix(theme.plate, accent, 0.28)
    } else {
        theme.plate
    };
    let face = if enabled && hovered {
        scale_rgb(base_face, 1.16)
    } else {
        base_face
    };
    let face = if sink > 0.45 {
        scale_rgb(face, 0.90)
    } else {
        face
    };
    b.rect(
        x0,
        y0,
        w,
        h,
        alpha(mix(face, accent, shine * if is_fire { 0.22 } else { 0.14 }), alpha_k),
    );
    let bevel = scale_rgb(
        if is_fire && enabled {
            mix(theme.bevel_light, accent, 0.45)
        } else {
            theme.bevel_light
        },
        1.0 - 0.35 * sink,
    );
    b.rect(x0, y0, w - 1.0, 1.0, alpha(bevel, alpha_k));
    b.rect(x0, y0 + 1.0, 1.0, h - 2.0, alpha(bevel, alpha_k * 0.85));
    b.rect(x0 + w - 1.0, y0, 1.0, h, alpha(theme.bevel_shadow, alpha_k));

    // Top LED status slit (skip on compact 22x16 step buttons).
    if w >= 60.0 {
        if lit {
            b.rect(
                x0 + 6.0,
                y0 + 1.0,
                w - 12.0,
                6.0,
                alpha(accent, 0.12 * shine),
            );
        }
        b.rect(
            x0 + 8.0,
            y0 + 3.0,
            w - 16.0,
            2.0,
            alpha(mix([0.12, 0.14, 0.16, 1.0], accent, shine), alpha_k),
        );
    }

    let ink = alpha(
        if !enabled {
            [0.44, 0.47, 0.49, 1.0]
        } else if is_fire {
            mix([0.96, 0.95, 0.90, 1.0], accent, 0.25)
        } else {
            mix([0.74, 0.77, 0.79, 1.0], accent, 0.65 * shine)
        },
        alpha_k,
    );

    if w < 30.0 {
        // Compact +/- step button: centered glyph.
        b.text_centered(x0 + w * 0.5, y0 + (h - 8.0) * 0.5, 1.0, label, ink);
    } else if is_fire {
        let icon_x = x0 + 74.0;
        draw_button_icon(b, action, icon_x, y0 + h * 0.5 + 1.0, ink);
        b.text_centered(x0 + w * 0.5 + 8.0, y0 + (h - 8.0) * 0.5 + 2.0, 1.0, label, ink);
    } else {
        draw_button_icon(b, action, x0 + 11.0, y0 + h * 0.5 + 2.0, ink);
        b.text(x0 + 21.0, y0 + (h - 8.0) * 0.5 + 2.0, 1.0, label, ink);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_rotary_knob(
    b: &mut HudBatch,
    knob: LauncherKnob,
    center: Vec2,
    radius: f32,
    angle_rad: f32,
    norm_01: f32,
    shahed_rubber: bool,
    enabled: bool,
    hovered: bool,
    dragging: bool,
    theme: Theme,
) {
    let a_k = if enabled { 1.0 } else { 0.68 };
    // Outer tick ring around the dial (13 detents across 270°).
    for i in 0..=12 {
        let f = i as f32 / 12.0;
        let v = dir_vec((-135.0 + 270.0 * f).to_radians());
        let outer = (center + v * (radius + 6.5)).round();
        let inner = (center + v * (radius + 3.5)).round();
        let start = outer.min(inner);
        let len = (inner - outer).abs() + Vec2::splat(1.5);
        let lit = enabled
            && match knob {
                LauncherKnob::Altitude => norm_01 > 0.01 && f <= norm_01 + 0.02,
                LauncherKnob::Azimuth => i % 3 == 0,
            };
        let col = if lit {
            alpha(theme.accent, 0.90)
        } else {
            [0.33, 0.36, 0.39, a_k * 0.65]
        };
        b.rect(start.x, start.y, len.x, len.y, col);
    }

    // Procedural knurled 3D dial sprite packed in HudBatch atlas (row 0 = Bakelite, row 1 = Rubber).
    let ratio = radius / 19.0;
    let size = (Vec2::new(KNOB_SPRITE_W as f32, KNOB_SPRITE_H as f32) * ratio).round();
    let start = (center - Vec2::new(0.5 * size.x, 23.0 * ratio)).round();
    b.hardware_sprite(
        start.to_array(),
        size.to_array(),
        [
            knob_frame(angle_rad) * KNOB_SPRITE_W,
            if shahed_rubber { KNOB_SPRITE_H } else { 0 },
        ],
        [KNOB_SPRITE_W, KNOB_SPRITE_H],
        a_k,
    );

    if enabled && (hovered || dragging) {
        for i in 0..24 {
            let p = (center + dir_vec(i as f32 * KNOB_PERIOD) * (radius + 1.0)).round();
            b.rect(p.x, p.y, 1.0, 1.0, alpha(theme.accent, 0.62));
        }
    }

    // Glowing etched pointer line on the knob face.
    let axis = dir_vec(angle_rad);
    let marker = if enabled {
        theme.accent
    } else {
        [0.35, 0.38, 0.40, 1.0]
    };
    for i in 0..=9 {
        let p = (center + axis * radius * (0.24 + 0.056 * i as f32)).round();
        b.rect(p.x + 1.0, p.y + 1.0, 1.0, 1.0, [0.0, 0.0, 0.0, a_k * 0.65]);
        b.rect(p.x - 1.0, p.y - 1.0, 3.0, 3.0, alpha(marker, a_k * 0.18));
        b.rect(p.x, p.y, 1.0, 1.0, alpha(marker, a_k));
    }
}

fn draw_compass_and_profile(
    b: &mut HudBatch,
    launcher: &UavLauncherStateMsg,
    profile: UavProfile,
    anim: LauncherDeckAnim,
    terminal_mode: u8,
    out_of_range: bool,
    theme: Theme,
) {
    draw_recessed_glass(b, 18.0, 29.0, 206.0, 95.0, theme);

    // Subtle oscilloscope-style graticule inside CRT.
    let grid = alpha(theme.accent, 0.10);
    for i in 1..6 {
        b.rect(18.0 + i as f32 * 34.0, 31.0, 1.0, 91.0, grid);
    }
    for j in 1..4 {
        b.rect(20.0, 29.0 + j as f32 * 24.0, 202.0, 1.0, grid);
    }
    // Etched vertical divider between compass rose and flight profile.
    b.rect(112.0, 33.0, 1.0, 87.0, alpha(theme.rim, 0.65));

    // 1. Left Compass Rose + Rotating Launcher Vector.
    let c = Vec2::new(65.0, 77.0);
    let r = 30.0;
    for i in 0..36 {
        let ang = (i as f32 * 10.0).to_radians();
        let p = c + dir_vec(ang) * r;
        b.rect(p.x, p.y, 1.0, 1.0, alpha(theme.accent, 0.35));
    }
    for i in 0..12 {
        let ang = (i as f32 * 30.0).to_radians();
        let major = i % 3 == 0;
        let p0 = c + dir_vec(ang) * (r - if major { 5.0 } else { 2.5 });
        let p1 = c + dir_vec(ang) * r;
        b.line(
            p0.x,
            p0.y,
            p1.x,
            p1.y,
            1.0,
            alpha(theme.accent, if major { 0.80 } else { 0.42 }),
        );
    }
    let card_col = alpha(theme.label, 0.82);
    b.text_centered(c.x, c.y - r - 10.0, 1.0, "С", card_col);
    b.text_centered(c.x, c.y + r + 3.0, 1.0, "Ю", card_col);
    b.text(c.x + r + 4.0, c.y - 4.0, 1.0, "В", card_col);
    b.text(c.x - r - 9.0, c.y - 4.0, 1.0, "З", card_col);

    // Launcher heading arrow (damped angle).
    let head_rad = anim.smooth_azm_deg.to_radians();
    let fwd = dir_vec(head_rad);
    let side = Vec2::new(-fwd.y, fwd.x);
    let tip = c + fwd * (r - 5.0);
    let tail = c - fwd * 11.0;
    b.line(tail.x, tail.y, tip.x, tip.y, 3.0, alpha(theme.accent, 0.24));
    b.line(tail.x, tail.y, tip.x, tip.y, 1.5, theme.accent);
    let wing_l = tip - fwd * 7.0 + side * 4.5;
    let wing_r = tip - fwd * 7.0 - side * 4.5;
    b.line(tip.x, tip.y, wing_l.x, wing_l.y, 1.5, theme.accent);
    b.line(tip.x, tip.y, wing_r.x, wing_r.y, 1.5, theme.accent);
    b.rect(c.x - 2.0, c.y - 2.0, 4.0, 4.0, theme.accent);

    // 2. Right Flight Profile Scope + Status / Reload Bar.
    b.text(119.0, 35.0, 1.0, "ПРОФИЛЬ ПУ", alpha(theme.label, 0.82));
    let ground_y = 95.0;
    b.rect(119.0, ground_y, 98.0, 1.0, alpha(theme.accent, 0.40));
    let alt_ratio = ((anim.smooth_alt_m - profile.min_alt_m)
        / (profile.max_alt_m - profile.min_alt_m).max(1.0))
    .clamp(0.0, 1.0);
    let cruise_y = 80.0 - alt_ratio * 24.0;
    // Launch ramp + cruise path.
    b.line(122.0, ground_y, 142.0, cruise_y, 1.6, theme.accent);
    if terminal_mode == 0 {
        // Direct dive onto target.
        b.line(142.0, cruise_y, 186.0, cruise_y, 1.6, theme.accent);
        b.line(186.0, cruise_y, 208.0, ground_y - 2.0, 1.8, RED);
        // Target reticle cross at impact.
        b.rect(205.0, ground_y - 5.0, 7.0, 1.0, RED);
        b.rect(208.0, ground_y - 8.0, 1.0, 7.0, RED);
    } else {
        // Loiter orbit loop at cruise altitude.
        b.line(142.0, cruise_y, 174.0, cruise_y, 1.6, theme.accent);
        let oc = Vec2::new(192.0, cruise_y + 7.0);
        for i in 0..16 {
            let a0 = (i as f32 / 16.0) * std::f32::consts::TAU;
            let a1 = ((i + 1) as f32 / 16.0) * std::f32::consts::TAU;
            let p0 = oc + Vec2::new(a0.cos() * 14.0, a0.sin() * 6.5);
            let p1 = oc + Vec2::new(a1.cos() * 14.0, a1.sin() * 6.5);
            b.line(p0.x, p0.y, p1.x, p1.y, 1.4, CYAN);
        }
    }
    // Live glowing launch-pulse beacon racing along the trajectory curve while firing (`state == 1`).
    if launcher.state == 1 {
        let u = (anim.elapsed_s * 1.45).fract();
        let pt = if u < 0.35 {
            let k = u / 0.35;
            Vec2::new(122.0 + 20.0 * k, ground_y + (cruise_y - ground_y) * k)
        } else if u < 0.78 {
            let k = (u - 0.35) / 0.43;
            let end_x = if terminal_mode == 0 { 186.0 } else { 174.0 };
            Vec2::new(142.0 + (end_x - 142.0) * k, cruise_y)
        } else if terminal_mode == 0 {
            let k = (u - 0.78) / 0.22;
            Vec2::new(186.0 + 22.0 * k, cruise_y + (ground_y - 2.0 - cruise_y) * k)
        } else {
            let ang = ((u - 0.78) / 0.22) * std::f32::consts::TAU;
            Vec2::new(192.0 + ang.cos() * 14.0, cruise_y + 7.0 + ang.sin() * 6.5)
        };
        b.rect(pt.x - 4.0, pt.y - 4.0, 8.0, 8.0, alpha(AMBER, 0.30));
        b.rect(pt.x - 2.0, pt.y - 2.0, 4.0, 4.0, [1.0, 0.94, 0.78, 1.0]);
    }

    // Bottom info strip inside CRT: Launching flash, Reload bar, Out-of-range warning, Shahed backblast, or mode.
    if launcher.state == 1 {
        let blink = 0.65 + 0.35 * (anim.elapsed_s * 14.0).sin();
        b.rect(119.0, 104.0, 98.0, 12.0, alpha(RED, 0.28 * blink));
        b.text_centered(168.0, 106.0, 1.0, "ПУСК БПЛА!", alpha(AMBER, blink));
    } else if launcher.state == 2 {
        let prog = launcher.reload_progress.clamp(0.0, 1.0);
        let segs = 10usize;
        let lit_n = (prog * segs as f32).round() as usize;
        for i in 0..segs {
            let sx = 119.0 + i as f32 * 7.2;
            let on = i < lit_n;
            b.rect(
                sx,
                106.0,
                5.5,
                8.0,
                if on { AMBER } else { lcd_rgb([28, 30, 32]) },
            );
        }
        b.text(
            193.0,
            106.0,
            1.0,
            &format!("{:3.0}%", prog * 100.0),
            AMBER,
        );
    } else if out_of_range {
        let warn_a = 0.70 + 0.30 * (anim.elapsed_s * 7.5).sin();
        b.rect(119.0, 104.0, 98.0, 12.0, alpha(AMBER, 0.20 * warn_a));
        b.text_centered(168.0, 106.0, 1.0, "БЛИЖЕ 5 М", alpha(AMBER, warn_a));
    } else if theme.shahed && launcher.state == 0 {
        let warn_a = 0.72 + 0.28 * (anim.elapsed_s * 6.0).sin();
        b.rect(119.0, 104.0, 98.0, 12.0, alpha(RED, 0.16 * warn_a));
        b.text_centered(168.0, 106.0, 1.0, "ВЫХЛОП 10М!", alpha(AMBER, warn_a));
    } else {
        let mode_txt = if terminal_mode == 0 {
            "РЕЖИМ: ПИКИР."
        } else {
            "РЕЖИМ: ОРБИТА"
        };
        b.text(119.0, 106.0, 1.0, mode_txt, alpha(theme.accent, 0.90));
    }
}

fn draw_telemetry_stack(
    b: &mut HudBatch,
    profile: UavProfile,
    anim: LauncherDeckAnim,
    theme: Theme,
) {
    let dim_seg = mix(theme.glass_bg, theme.accent, 0.12);

    // 1. Upper 7-segment Azimuth window (`232..394, 29..73`).
    draw_recessed_glass(b, 232.0, 29.0, 162.0, 44.0, theme);
    b.text(238.0, 33.0, 1.0, "АЗМ", alpha(theme.label, 0.78));
    let azm_i = anim.smooth_azm_deg.round().rem_euclid(360.0) as u32;
    draw_7seg_digits(
        b,
        318.0,
        40.0,
        3.0,
        &format!("{azm_i:03}"),
        theme.accent,
        dim_seg,
    );
    b.text(355.0, 38.0, 1.0, "°", theme.accent);

    // 2. Lower 7-segment Altitude window (`232..394, 79..124`).
    draw_recessed_glass(b, 232.0, 79.0, 162.0, 45.0, theme);
    b.text(238.0, 83.0, 1.0, "ВЫС", alpha(theme.label, 0.78));
    let alt_i = anim.smooth_alt_m.round().max(0.0) as u32;
    draw_7seg_digits(
        b,
        318.0,
        90.0,
        3.0,
        &format!("{alt_i:03}"),
        theme.accent,
        dim_seg,
    );
    b.text(355.0, 108.0, 1.0, "М", alpha(theme.label, 0.85));

    // Recessed 6-segment altitude bar under "ВЫС" label.
    let alt_ratio = ((anim.smooth_alt_m - profile.min_alt_m)
        / (profile.max_alt_m - profile.min_alt_m).max(1.0))
    .clamp(0.0, 1.0);
    let lit_n = if alt_ratio <= 0.01 {
        1
    } else {
        (alt_ratio * 6.0).round().clamp(1.0, 6.0) as usize
    };
    b.rect(238.0, 103.0, 44.0, 10.0, lcd_rgb([12, 14, 16]));
    b.rect_outline(238.0, 103.0, 44.0, 10.0, 1.0, lcd_rgb([46, 52, 58]));
    for i in 0..6 {
        let sx = 240.0 + i as f32 * 7.0;
        let col = if i < lit_n {
            if i == 5 { RED } else { theme.accent }
        } else {
            lcd_rgb([27, 32, 36])
        };
        b.rect(sx, 105.0, 5.0, 6.0, col);
    }
}

/// Renders the complete centered pseudo-3D hardware launcher deck into `HudBatch`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw(
    b: &mut HudBatch,
    w: f32,
    h: f32,
    launcher: &UavLauncherStateMsg,
    alt_m: f32,
    terminal_mode: u8,
    cursor_px: Option<Vec2>,
    out_of_range: bool,
    anim: LauncherDeckAnim,
) {
    let lift = anim.lift();
    if lift <= 0.005 {
        return;
    }
    // Subtle viewport dim matching cab radio so the hardware console stands out cleanly.
    b.rect(0.0, 0.0, w, h, [0.0, 0.0, 0.0, lift * 0.44]);

    let tf = DeckTransform::compute(w, h, lift);
    let local_cursor = cursor_px.map(|p| tf.to_local(p));
    let theme = Theme::for_spec(&launcher.spec_id);
    let profile = UavProfile::for_spec(&launcher.spec_id);

    let base = b.verts.len();

    // Side protective rack grab handles on Shahed-136 field launch rail console.
    if theme.shahed {
        for (hx, left_side) in [(-10.0, true), (PANEL_W, false)] {
            let hy = 28.0;
            let hw = 10.0;
            let hh = 192.0;
            let mount_h = 13.0;
            let bar_w = 4.0;
            let bar_x = if left_side { hx } else { hx + hw - bar_w };
            b.rect(hx, hy, hw, mount_h, theme.plate_dark);
            b.rect(hx, hy + hh - mount_h, hw, mount_h, theme.plate_dark);
            b.rect(hx, hy, hw, 1.0, theme.bevel_light);
            b.rect(hx, hy + hh - mount_h, hw, 1.0, theme.bevel_light);
            b.rect(
                bar_x,
                hy + 2.0,
                bar_w,
                hh - 4.0,
                alpha(theme.bevel_light, 0.92),
            );
            b.rect(bar_x, hy + 2.0, 1.0, hh - 4.0, [0.44, 0.49, 0.45, 1.0]);
            b.rect(bar_x + bar_w - 1.0, hy + 2.0, 1.0, hh - 4.0, theme.bevel_shadow);
        }
    }

    // Hardware chassis drop shadow, outer bevel, brushed metal grain, recessed plate, 4 corner screws.
    b.rect(4.0, 6.0, PANEL_W + 1.0, PANEL_H + 1.0, [0.0, 0.0, 0.0, 0.50]);
    b.rect(0.0, 0.0, PANEL_W, PANEL_H, theme.bevel_shadow);
    b.rect(1.0, 1.0, PANEL_W - 2.0, PANEL_H - 2.0, theme.bevel_light);
    b.rect(2.0, 2.0, PANEL_W - 4.0, PANEL_H - 4.0, theme.plate);
    let mut gy = 4.0;
    while gy < PANEL_H - 4.0 {
        b.rect(4.0, gy, PANEL_W - 8.0, 2.0, theme.grain);
        gy += 6.0;
    }
    b.rect(
        6.0,
        6.0,
        PANEL_W - 12.0,
        PANEL_H - 12.0,
        alpha(theme.plate_dark, 0.48),
    );
    b.rect_outline(
        6.0,
        6.0,
        PANEL_W - 12.0,
        PANEL_H - 12.0,
        1.0,
        alpha(theme.bevel_shadow, 0.85),
    );
    for sx in [12.0, PANEL_W - 12.0] {
        for sy in [12.0, PANEL_H - 12.0] {
            draw_screw(b, sx, sy, theme.bevel_shadow);
        }
    }

    // Header bar: status LED + state tag, engraved launcher title, reserve ammo LED pips.
    let (st_lbl, st_col, st_glow) = match launcher.state {
        0 => ("ГОТОВ", GREEN, true),
        1 => (
            "ПУСК!",
            if (anim.elapsed_s * 12.0).sin() > 0.0 {
                RED
            } else {
                AMBER
            },
            true,
        ),
        2 => ("ЗАРЯД", AMBER, true),
        3 => ("ПУСТО", RED, true),
        _ => ("БЛОК", OFF_LED, false),
    };
    if st_glow {
        let glow_a = 0.24 + 0.14 * (anim.elapsed_s * 4.5).sin();
        b.rect(22.0, 13.0, 9.0, 9.0, alpha(st_col, glow_a));
    }
    b.rect(24.0, 15.0, 5.0, 5.0, st_col);
    b.text(33.0, 14.0, 1.0, st_lbl, st_col);

    let title = format!("ПУЛЬТ ПУ: {} [{}]", profile.display_name, launcher.launcher_id);
    b.text_centered(PANEL_W * 0.5, 14.0, 1.0, &title, theme.label);

    b.text(298.0, 14.0, 1.0, "РЕЗЕРВ", alpha(theme.label, 0.84));
    let cap_pips = if theme.shahed { 3u8 } else { 2u8 }.max(launcher.reserve_drones.min(4));
    for i in 0..cap_pips {
        let px = 340.0 + f32::from(i) * 11.0;
        let loaded = i < launcher.reserve_drones;
        b.rect(px - 1.0, 13.0, 10.0, 9.0, lcd_rgb([12, 14, 16]));
        b.rect_outline(px - 1.0, 13.0, 10.0, 9.0, 1.0, lcd_rgb([46, 52, 58]));
        if loaded {
            b.rect(px, 14.0, 8.0, 7.0, alpha(theme.accent, 0.24));
        }
        b.rect(
            px + 1.0,
            15.0,
            6.0,
            5.0,
            if loaded {
                theme.accent
            } else {
                lcd_rgb([27, 32, 36])
            },
        );
    }

    // Recessed dual CRT/LCD instrument windows.
    draw_compass_and_profile(
        b,
        launcher,
        profile,
        anim,
        terminal_mode,
        out_of_range,
        theme,
    );
    draw_telemetry_stack(b, profile, anim, theme);

    // Rotary hardware dials (Azimuth + Altitude) reusing HudBatch::hardware_sprite.
    let can_rot = launcher.state == 0 || launcher.state == 3;
    let alt_norm = ((anim.smooth_alt_m - profile.min_alt_m)
        / (profile.max_alt_m - profile.min_alt_m).max(1.0))
    .clamp(0.0, 1.0);
    let hovered_knob = local_cursor.and_then(|p| {
        KNOBS
            .iter()
            .find(|(_, c, r)| p.distance(*c) <= r + 5.0)
            .map(|(k, _, _)| *k)
    });
    for (knob, center, radius) in KNOBS {
        let (angle, norm, enabled) = match knob {
            LauncherKnob::Azimuth => (anim.smooth_azm_deg.to_radians(), 0.0, can_rot),
            LauncherKnob::Altitude => ((-135.0 + 270.0 * alt_norm).to_radians(), alt_norm, true),
        };
        draw_rotary_knob(
            b,
            knob,
            center,
            radius,
            angle,
            norm,
            theme.shahed,
            enabled,
            hovered_knob == Some(knob),
            anim.drag_knob == Some(knob),
            theme,
        );
    }
    b.text_centered(56.0, 181.0, 1.0, "АЗМ", theme.label);
    b.text_centered(142.0, 181.0, 1.0, "ВЫС", theme.label);

    // Hazard safety collar around primary Launch button when armed (`state == 0`).
    let can_fire = launcher.state == 0;
    let hx0 = 14.0;
    let hy0 = 200.0;
    let hw = 282.0;
    let hh = 38.0;
    b.rect(hx0, hy0, hw, hh, [0.045, 0.050, 0.055, 1.0]);
    let stripe_col = if can_fire {
        alpha(AMBER, 0.85)
    } else {
        [0.24, 0.24, 0.22, 0.55]
    };
    let mut sx = hx0 + 3.0;
    while sx < hx0 + hw - 6.0 {
        b.rect(sx, hy0 + 1.0, 6.0, 2.0, stripe_col);
        b.rect(sx + 3.0, hy0 + hh - 3.0, 6.0, 2.0, stripe_col);
        sx += 12.0;
    }

    // All 10 tactile 3D extruded keys with hover, latch, and press sink animations.
    let (_, screen_btns) = build_layout(w, h, launcher, alt_m, terminal_mode, lift);
    for (btn, &(action, bx, by, bw, bh)) in screen_btns.iter().zip(&BTN_SPECS) {
        let hovered = local_cursor
            .is_some_and(|p| p.x >= bx && p.x <= bx + bw && p.y >= by && p.y <= by + bh);
        let mut sink: f32 = if anim.held_action == Some(action) && hovered {
            1.0
        } else {
            0.0
        };
        if anim.last_press == Some(action) {
            sink = sink.max(anim.press_depth);
        }
        let (key_accent, latched, pulse, is_fire, short_label) = match action {
            LauncherDeckAction::ToggleTerminal => (
                if terminal_mode == 0 { AMBER } else { CYAN },
                true,
                false,
                false,
                if terminal_mode == 0 {
                    "ПИКИР [TAB]"
                } else {
                    "ОРБИТА [TAB]"
                },
            ),
            LauncherDeckAction::OpenTablet => (CYAN, false, false, false, "КАРТА [ENT]"),
            LauncherDeckAction::Reload => (AMBER, false, launcher.state == 3, false, "ЗАРЯД [R]"),
            LauncherDeckAction::PackUp => (theme.accent, false, false, false, "СВЕРН [P]"),
            LauncherDeckAction::DirectFire => {
                (AMBER, false, can_fire, true, "ПУСК С ПУ [ПРОБЕЛ]")
            }
            LauncherDeckAction::Close => (theme.label, false, false, false, "ВЫХОД"),
            LauncherDeckAction::RotateLeft | LauncherDeckAction::AltMinus => {
                (theme.accent, false, false, false, "-")
            }
            LauncherDeckAction::RotateRight | LauncherDeckAction::AltPlus => {
                (theme.accent, false, false, false, "+")
            }
        };
        draw_3d_key(
            b,
            bx,
            by,
            bw,
            bh,
            short_label,
            action,
            theme,
            key_accent,
            btn.enabled,
            hovered,
            latched,
            pulse,
            sink,
            anim.elapsed_s,
            is_fire,
        );
    }

    // Transform logical chassis vertices into screen space + apply open/close alpha fade.
    if let Some(verts) = b.verts.get_mut(base..) {
        let alpha_fade = 0.35 + 0.65 * lift;
        for v in verts {
            let sp = tf.to_screen(Vec2::from(v.pos_px));
            v.pos_px = [sp.x, sp.y];
            if lift < 0.999 {
                v.color[3] *= alpha_fade;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_launcher(spec: &str, state: u8) -> UavLauncherStateMsg {
        UavLauncherStateMsg {
            launcher_id: 2,
            spec_id: spec.to_owned(),
            pos: [58.0, -60.0, 172.0],
            yaw_rad: (-90.0_f32).to_radians(),
            state,
            reload_progress: if state == 2 { 0.62 } else { 0.0 },
            reserve_drones: 2,
            team_id: 1,
        }
    }

    #[test]
    fn launcher_deck_draws_legible_non_overlapping_glyphs_for_lancet_and_shahed() {
        for spec in ["lancet_3_catapult", "shahed_launcher_rail"] {
            for state in [0_u8, 1, 2, 3] {
                for terminal in [0_u8, 1] {
                    let launcher = sample_launcher(spec, state);
                    let mut anim = LauncherDeckAnim::default();
                    anim.open(&launcher, 110.0);
                    anim.phase = 1.0;
                    anim.trigger_press(LauncherDeckAction::DirectFire);
                    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (3440.0, 1440.0)] {
                        let mut b = HudBatch::new();
                        draw(&mut b, w, h, &launcher, 110.0, terminal, None, false, anim);
                        assert!(!b.verts.is_empty());
                        assert!(b.verts.iter().all(|v| {
                            v.pos_px[0].is_finite()
                                && v.pos_px[1].is_finite()
                                && v.color.iter().all(|c| c.is_finite())
                        }));
                        // Check all text glyphs stay in viewport, readable, and non-overlapping.
                        let text_verts: Vec<_> =
                            b.verts.iter().filter(|v| v.mode == 1.0).copied().collect();
                        assert!(!text_verts.is_empty());
                        let mut boxes = Vec::new();
                        for glyph in text_verts.chunks_exact(6) {
                            let [x, y] = glyph[0].pos_px;
                            let [r, bot] = glyph[2].pos_px;
                            assert!(
                                x >= 4.0 && y >= 4.0 && r <= w - 4.0 && bot <= h - 4.0,
                                "{spec} s={state} t={terminal} {w}x{h}: clipped glyph {x},{y}..{r},{bot}"
                            );
                            assert!(
                                bot - y >= 7.0,
                                "{spec} {w}x{h}: too small glyph {}px",
                                bot - y
                            );
                            for &(x0, y0, r0, b0) in &boxes {
                                assert!(
                                    x >= r0 - 0.1 || y >= b0 - 0.1 || r <= x0 + 0.1 || bot <= y0 + 0.1,
                                    "{spec} s={state} t={terminal} {w}x{h}: overlapping glyphs ({x:.1},{y:.1}..{r:.1},{bot:.1}) vs ({x0:.1},{y0:.1}..{r0:.1},{b0:.1})"
                                );
                            }
                            boxes.push((x, y, r, bot));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn launcher_deck_anim_opens_presses_rebounds_and_closes_cleanly() {
        let launcher = sample_launcher("lancet_3_catapult", 0);
        let mut anim = LauncherDeckAnim::default();
        anim.open(&launcher, 110.0);
        for _ in 0..20 {
            assert!(!anim.step(0.016, 120.0, 130.0));
        }
        assert!((anim.phase - 1.0).abs() < 1e-4);
        assert!((anim.smooth_azm_deg - 120.0).abs() < 3.0);
        assert!((anim.smooth_alt_m - 130.0).abs() < 3.0);

        anim.trigger_press(LauncherDeckAction::ToggleTerminal);
        assert_eq!(anim.press_depth, 1.0);
        for _ in 0..20 {
            anim.step(0.016, 120.0, 130.0);
        }
        assert_eq!(anim.press_depth, 0.0);
        assert!(anim.last_press.is_none());

        let step = 15.0_f32.to_radians();
        let y1 = anim.step_commanded_yaw(0.0, -step);
        let y2 = anim.step_commanded_yaw(0.0, -step);
        let y3 = anim.step_commanded_yaw(0.0, -step);
        assert!((y1 + step).abs() < 1e-4);
        assert!((y2 + 2.0 * step).abs() < 1e-4);
        assert!((y3 + 3.0 * step).abs() < 1e-4);

        anim.begin_close();
        let mut finished = false;
        for _ in 0..20 {
            if anim.step(0.016, 120.0, 130.0) {
                finished = true;
                break;
            }
        }
        assert!(finished);
        assert_eq!(anim.phase, 0.0);
    }

    #[test]
    fn knob_hit_test_and_button_layout_align_in_screen_space() {
        let launcher = sample_launcher("shahed_launcher_rail", 0);
        let (panel, btns) = build_layout(1280.0, 720.0, &launcher, 70.0, 0, 1.0);
        // Panel is centered horizontally and vertically.
        assert!(((panel.x + panel.w * 0.5) - 640.0).abs() < 1.0);
        assert!(((panel.y + panel.h * 0.5) - 360.0).abs() < 1.0);
        // Every button lies strictly inside the panel.
        for btn in &btns {
            assert!(btn.rect.x >= panel.x && btn.rect.x + btn.rect.w <= panel.x + panel.w);
            assert!(btn.rect.y >= panel.y && btn.rect.y + btn.rect.h <= panel.y + panel.h);
        }
        // Rotary knob centers hit cleanly.
        let tf = DeckTransform::compute(1280.0, 720.0, 1.0);
        assert_eq!(
            hit_knob(1280.0, 720.0, 1.0, tf.to_screen(KNOBS[0].1)),
            Some(LauncherKnob::Azimuth)
        );
        assert_eq!(
            hit_knob(1280.0, 720.0, 1.0, tf.to_screen(KNOBS[1].1)),
            Some(LauncherKnob::Altitude)
        );
        // Server yaw convention (-sin(yaw), 0, -cos(yaw)): 0 = North, -90° = East (90°), +90° = West (270°).
        assert!((launcher_compass_deg(0.0) - 0.0).abs() < 1e-3);
        assert!((launcher_compass_deg((-90.0_f32).to_radians()) - 90.0).abs() < 1e-3);
        assert!((launcher_compass_deg(90.0_f32.to_radians()) - 270.0).abs() < 1e-3);
    }
}
