//! Unified 3D-anchored world interaction callouts (frosted pill + leader line + pulsing anchor).
#![allow(dead_code)]

use glam::{Mat4, Vec3};

use crate::render::hud_2d::HudBatch;
use crate::vehicle::reticle::project_relative_to_screen;

const OPEN_DURATION_S: f32 = 0.130;
const CLOSE_DURATION_S: f32 = 0.090;
const POS_SMOOTH_RATE: f32 = 24.0;

const CALLOUT_BG: [f32; 4] = [0.078, 0.094, 0.068, 0.80];
const CALLOUT_CHIP_BG: [f32; 4] = [0.062, 0.074, 0.056, 0.78];
const CALLOUT_CREAM: [f32; 4] = [0.95, 0.95, 0.89, 1.0];
const CALLOUT_MUTED: [f32; 4] = [0.76, 0.80, 0.70, 0.94];
const CALLOUT_INK: [f32; 4] = [0.07, 0.08, 0.05, 1.0];

#[derive(Clone, Debug)]
pub(crate) struct WorldCallout {
    pub id: u64,
    pub world_pos: [f64; 3],
    pub key: String,
    pub action: String,
    pub subtitle: Option<String>,
    pub secondary: Option<String>,
    pub accent: [f32; 4],
}

#[derive(Clone, Debug, Default)]
pub(crate) struct WorldCalloutAnimator {
    active_id: Option<u64>,
    last_callout: Option<WorldCallout>,
    open_t: f32,
    screen_xy: Option<[f32; 2]>,
    elapsed_s: f32,
}

impl WorldCalloutAnimator {
    pub(crate) fn update(&mut self, current: Option<&WorldCallout>, dt: f32) {
        let dt = dt.clamp(0.0, 0.1);
        self.elapsed_s += dt;
        if let Some(c) = current {
            if self.active_id != Some(c.id) {
                self.active_id = Some(c.id);
                self.open_t = 0.0;
                self.screen_xy = None;
            }
            self.open_t = (self.open_t + dt / OPEN_DURATION_S).min(1.0);
            self.last_callout = Some(c.clone());
        } else {
            self.open_t = (self.open_t - dt / CLOSE_DURATION_S).max(0.0);
            if self.open_t <= 0.001 {
                self.active_id = None;
                self.last_callout = None;
                self.screen_xy = None;
            }
        }
    }

    pub(crate) fn active(&self) -> Option<(&WorldCallout, f32)> {
        self.last_callout
            .as_ref()
            .filter(|_| self.open_t > 0.005)
            .map(|c| (c, self.open_t))
    }

    pub(crate) fn open_t(&self) -> f32 {
        self.open_t
    }

    pub(crate) fn elapsed_s(&self) -> f32 {
        self.elapsed_s
    }

    pub(crate) fn smooth_screen_pos(&mut self, target: [f32; 2], dt: f32) -> [f32; 2] {
        let k = 1.0 - (-POS_SMOOTH_RATE * dt.clamp(0.0, 0.1)).exp();
        let next = match self.screen_xy {
            Some(prev) if (target[0] - prev[0]).hypot(target[1] - prev[1]) <= 240.0 => {
                [prev[0] + (target[0] - prev[0]) * k, prev[1] + (target[1] - prev[1]) * k]
            }
            _ => target,
        };
        self.screen_xy = Some(next);
        next
    }
}

/// Projects a world-space `[x, y, z]` anchor into screen pixels via `project_relative_to_screen`.
#[must_use]
pub(crate) fn project_world_callout(
    world_pos: [f64; 3],
    clip_from_rel: Option<Mat4>,
    cam_sec: [i32; 3],
    w: f32,
    h: f32,
) -> Option<[f32; 2]> {
    if !world_pos.iter().all(|v| v.is_finite()) || w <= 1.0 || h <= 1.0 {
        return None;
    }
    let m = clip_from_rel?;
    let rel = Vec3::new(
        (world_pos[0] - f64::from(cam_sec[0]) * 16.0) as f32,
        (world_pos[1] - f64::from(cam_sec[1]) * 16.0) as f32,
        (world_pos[2] - f64::from(cam_sec[2]) * 16.0) as f32,
    );
    let (px, py) = project_relative_to_screen(rel, m, w, h)?;
    if !px.is_finite()
        || !py.is_finite()
        || px < -48.0
        || px > w + 48.0
        || py < -48.0
        || py > h + 48.0
    {
        return None;
    }
    let margin = 12.0_f32.min(w * 0.25).min(h * 0.25);
    Some([
        px.clamp(margin, (w - margin).max(margin)),
        py.clamp(margin, (h - margin).max(margin)),
    ])
}

fn with_alpha(c: [f32; 4], a: f32) -> [f32; 4] {
    [c[0], c[1], c[2], (c[3] * a).clamp(0.0, 1.0)]
}

/// Draws a single 3D-anchored frosted callout card with pulsing anchor dot, angled leader line,
/// bright keycap badge, Russian action text, and optional subtitle/secondary chip.
pub(crate) fn draw_world_callout(
    b: &mut HudBatch,
    callout: &WorldCallout,
    open_t: f32,
    elapsed_s: f32,
    screen_anchor: [f32; 2],
    w: f32,
    h: f32,
) {
    let t = open_t.clamp(0.0, 1.0);
    if t <= 0.005 || w <= 8.0 || h <= 8.0 {
        return;
    }
    let s = (h / 720.0).clamp(0.85, 2.0);
    let inv = 1.0 - t;
    let ease = 1.0 - inv * inv * inv;
    let pop = 1.0 + 0.04 * (t * std::f32::consts::PI).sin() * inv;
    let alpha = ease;

    let pad_x = (10.0 * s).round();
    let pad_y = (7.0 * s).round();
    let key_scale = (1.35 * s).clamp(1.0, 2.4);
    let act_scale = (1.45 * s).clamp(1.0, 2.6);
    let sub_scale = (1.08 * s).clamp(1.0, 1.9);

    let key_chars = callout.key.chars().count().max(1) as f32;
    let key_w = (key_chars * 6.0 * key_scale + 12.0 * s).max(22.0 * s);
    let key_h = (7.0 * key_scale + 8.0 * s).max(18.0 * s);
    let gap = (8.0 * s).round();

    let act_w = callout.action.chars().count() as f32 * 6.0 * act_scale;
    let sub_w = callout
        .subtitle
        .as_deref()
        .map_or(0.0, |st| st.chars().count() as f32 * 6.0 * sub_scale);
    let text_col_w = act_w.max(sub_w);
    let max_card_w = (w - 16.0).max(60.0);
    let card_w = ((pad_x * 2.0 + key_w + gap + text_col_w) * pop).min(max_card_w);
    let has_sub = callout.subtitle.as_deref().is_some_and(|st| !st.is_empty());
    let content_h = if has_sub {
        key_h.max(7.0 * act_scale + 4.0 * s + 7.0 * sub_scale)
    } else {
        key_h.max(7.0 * act_scale)
    };
    let card_h = (pad_y * 2.0 + content_h).min((h - 16.0).max(24.0));

    let sec_h = if callout
        .secondary
        .as_deref()
        .is_some_and(|st| !st.is_empty())
    {
        (7.0 * sub_scale + 9.0 * s).round()
    } else {
        0.0
    };
    let total_h = card_h + if sec_h > 0.0 { sec_h + 4.0 * s } else { 0.0 };

    let pulse = 0.5 + 0.5 * (elapsed_s * 5.2).sin();
    let ring_r = ((4.6 + 2.4 * pulse) * s * ease).max(2.0);
    let dot_r = (2.6 * s * ease).max(1.5);
    let edge_pad = (ring_r + 2.0 * s).max(8.0).min(w * 0.45).min(h * 0.45);
    let [ax, ay] = [
        screen_anchor[0].clamp(edge_pad, (w - edge_pad).max(edge_pad)),
        screen_anchor[1].clamp(edge_pad, (h - edge_pad).max(edge_pad)),
    ];

    // Default ~28px up-right offset with automatic flip near right/top screen edges.
    let off = 28.0 * s;
    let dir_x = if ax + off + card_w + 10.0 > w && ax - off - card_w >= 8.0 {
        -1.0
    } else {
        1.0
    };
    let dir_y = if ay - off - total_h < 8.0 && ay + off + total_h + 8.0 <= h {
        1.0
    } else {
        -1.0
    };

    let slide_y = (1.0 - ease) * 6.0 * s * -dir_y;
    let raw_x = if dir_x > 0.0 {
        ax + off
    } else {
        ax - off - card_w
    };
    let raw_y = if dir_y < 0.0 {
        ay - off - card_h + slide_y
    } else {
        ay + off + slide_y
    };
    let card_x = raw_x.clamp(8.0, (w - card_w - 8.0).max(8.0));
    let card_y = raw_y.clamp(8.0, (h - total_h - 8.0).max(8.0));

    // 1. Pulsing world anchor dot.
    let accent = with_alpha(callout.accent, alpha);
    b.sdf_border(
        ax - ring_r,
        ay - ring_r,
        ring_r * 2.0,
        ring_r * 2.0,
        ring_r,
        1.25 * s,
        with_alpha(callout.accent, (0.45 + 0.35 * (1.0 - pulse)) * alpha),
    );
    b.sdf_rect_grad(
        ax - dot_r,
        ay - dot_r,
        dot_r * 2.0,
        dot_r * 2.0,
        dot_r,
        with_alpha(CALLOUT_CREAM, alpha),
        accent,
    );

    // 2. Crisp angled 2-segment leader line from anchor to card side.
    let attach_x = if dir_x > 0.0 { card_x } else { card_x + card_w };
    let attach_y = (card_y + card_h * 0.5).clamp(8.0, (h - 8.0).max(8.0));
    let elbow_x = (ax + dir_x * (off * 0.52)).clamp(8.0, (w - 8.0).max(8.0));
    let elbow_y = attach_y;
    let line_col = with_alpha(callout.accent, 0.85 * alpha);
    let line_sh = [0.01, 0.015, 0.02, 0.65 * alpha];
    b.line(ax, ay, elbow_x, elbow_y, 2.2 * s, line_sh);
    b.line(elbow_x, elbow_y, attach_x, attach_y, 2.2 * s, line_sh);
    b.line(ax, ay, elbow_x, elbow_y, 1.2 * s, line_col);
    b.line(elbow_x, elbow_y, attach_x, attach_y, 1.2 * s, line_col);

    // 3. Frosted main pill panel.
    let corner = -(5.0 * s);
    b.ui_panel(
        card_x,
        card_y,
        card_w,
        card_h,
        corner,
        with_alpha(CALLOUT_BG, alpha),
        with_alpha(callout.accent, 0.88 * alpha),
        true,
        w,
        h,
    );

    // Left accent keycap pill.
    let kx = card_x + pad_x;
    let ky = card_y + (card_h - key_h) * 0.5;
    let key_top = [
        (callout.accent[0] + 0.08).min(1.0),
        (callout.accent[1] + 0.08).min(1.0),
        (callout.accent[2] + 0.06).min(1.0),
        alpha,
    ];
    let key_bot = [
        (callout.accent[0] * 0.82).clamp(0.0, 1.0),
        (callout.accent[1] * 0.82).clamp(0.0, 1.0),
        (callout.accent[2] * 0.82).clamp(0.0, 1.0),
        alpha,
    ];
    let key_r = 3.0 * s;
    b.sdf_rect_grad(kx, ky, key_w, key_h, key_r, key_top, key_bot);
    let k_fit = fit_scale(&callout.key, key_scale, (key_w - 4.0 * s).max(6.0));
    b.text_centered(
        kx + key_w * 0.5,
        ky + (key_h - 7.0 * k_fit) * 0.5,
        k_fit,
        &callout.key,
        with_alpha(CALLOUT_INK, alpha),
    );

    // Action title + optional subtitle.
    let tx = kx + key_w + gap;
    let avail_tw = (card_x + card_w - pad_x - tx).max(12.0);
    let a_fit = fit_scale(&callout.action, act_scale, avail_tw);
    if let Some(sub) = callout.subtitle.as_deref().filter(|st| !st.is_empty()) {
        let s_fit = fit_scale(sub, sub_scale, avail_tw);
        let block_h = 7.0 * a_fit + 4.0 * s + 7.0 * s_fit;
        let ty = card_y + (card_h - block_h) * 0.5;
        b.text_shadow(tx, ty, a_fit, &callout.action, with_alpha(CALLOUT_CREAM, alpha));
        b.text_shadow(
            tx,
            ty + 7.0 * a_fit + 4.0 * s,
            s_fit,
            sub,
            with_alpha(CALLOUT_MUTED, alpha),
        );
    } else {
        let ty = card_y + (card_h - 7.0 * a_fit) * 0.5;
        b.text_shadow(tx, ty, a_fit, &callout.action, with_alpha(CALLOUT_CREAM, alpha));
    }

    // 4. Optional secondary hint chip directly below the primary pill.
    if let Some(sec) = callout.secondary.as_deref().filter(|st| !st.is_empty()) {
        let sy = (card_y + card_h + 4.0 * s).min((h - sec_h - 4.0).max(4.0));
        let sw = (sec.chars().count() as f32 * 6.0 * sub_scale + 16.0 * s).min(max_card_w);
        let sx = if dir_x > 0.0 {
            card_x
        } else {
            (card_x + card_w - sw).max(8.0)
        }
        .clamp(8.0, (w - sw - 8.0).max(8.0));
        b.ui_panel(
            sx,
            sy,
            sw,
            sec_h,
            -(3.5 * s),
            with_alpha(CALLOUT_CHIP_BG, alpha),
            with_alpha([0.54, 0.59, 0.42, 0.72], alpha),
            true,
            w,
            h,
        );
        let sec_fit = fit_scale(sec, sub_scale, (sw - 12.0 * s).max(12.0));
        b.text_shadow(
            sx + 8.0 * s,
            sy + (sec_h - 7.0 * sec_fit) * 0.5,
            sec_fit,
            sec,
            with_alpha(CALLOUT_MUTED, alpha),
        );
    }
}

/// Projects and draws active world callouts, advancing `animator` when provided.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_world_callouts(
    b: &mut HudBatch,
    callouts: &[WorldCallout],
    animator: Option<&mut WorldCalloutAnimator>,
    dt: f32,
    clip_from_rel: Option<Mat4>,
    cam_sec: [i32; 3],
    w: f32,
    h: f32,
) {
    let current = callouts.first();
    if let Some(anim) = animator {
        anim.update(current, dt);
        let Some((active, open_t)) = anim.active() else {
            return;
        };
        let active_clone = active.clone();
        let raw_anchor = if clip_from_rel.is_some() {
            let Some(pt) = project_world_callout(active_clone.world_pos, clip_from_rel, cam_sec, w, h)
            else {
                return;
            };
            pt
        } else {
            [w * 0.5, (h * 0.5 + 32.0).min(h - 24.0)]
        };
        let smooth_anchor = anim.smooth_screen_pos(raw_anchor, dt);
        draw_world_callout(b, &active_clone, open_t, anim.elapsed_s(), smooth_anchor, w, h);
    } else if let Some(active) = current {
        let anchor = if clip_from_rel.is_some() {
            let Some(pt) = project_world_callout(active.world_pos, clip_from_rel, cam_sec, w, h) else {
                return;
            };
            pt
        } else {
            [w * 0.5, (h * 0.5 + 32.0).min(h - 24.0)]
        };
        draw_world_callout(b, active, 1.0, 0.0, anchor, w, h);
    }
}

fn fit_scale(text: &str, preferred: f32, max_w: f32) -> f32 {
    let chars = text.chars().count().max(1) as f32;
    preferred.min((max_w / (chars * 6.0)).max(0.75))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_callout(id: u64) -> WorldCallout {
        WorldCallout {
            id,
            world_pos: [0.0, 1.5, -4.0],
            key: "F".to_owned(),
            action: "ОТКРЫТЬ ДВЕРЬ".to_owned(),
            subtitle: Some("ВОДИТЕЛЬ".to_owned()),
            secondary: Some("[ПКМ/E] СЕСТЬ · [F] ЗАКРЫТЬ".to_owned()),
            accent: [0.96, 0.74, 0.28, 1.0],
        }
    }

    #[test]
    fn animator_pops_in_over_130ms_fades_out_over_90ms_and_smooths_xy() {
        let mut anim = WorldCalloutAnimator::default();
        let c = sample_callout(42);
        anim.update(Some(&c), 0.065);
        assert!((anim.open_t() - 0.5).abs() < 0.02);
        anim.update(Some(&c), 0.08);
        assert_eq!(anim.open_t(), 1.0);

        let p0 = anim.smooth_screen_pos([400.0, 300.0], 0.016);
        assert_eq!(p0, [400.0, 300.0]);
        let p1 = anim.smooth_screen_pos([450.0, 300.0], 0.016);
        assert!(p1[0] > 400.0 && p1[0] < 450.0);

        anim.update(None, 0.045);
        assert!((anim.open_t() - 0.5).abs() < 0.02);
        assert!(anim.active().is_some());
        anim.update(None, 0.06);
        assert_eq!(anim.open_t(), 0.0);
        assert!(anim.active().is_none());
    }

    #[test]
    fn world_callout_flips_near_edges_and_stays_strictly_in_bounds() {
        let c = sample_callout(7);
        for (w, h) in [(320.0, 240.0), (1280.0, 720.0), (2560.0, 1440.0)] {
            for anchor in [
                [w * 0.5, h * 0.5],
                [w - 20.0, 20.0],
                [20.0, h - 20.0],
                [w - 20.0, h - 20.0],
            ] {
                let mut b = HudBatch::new();
                draw_world_callout(&mut b, &c, 1.0, 0.4, anchor, w, h);
                assert!(!b.verts.is_empty());
                assert!(b.verts.iter().any(|v| v.mode == 14.0));
                assert!(b.verts.iter().any(|v| v.mode == 1.0));
                assert!(b.verts.iter().any(|v| v.mode == 1.25));
                assert!(
                    b.verts.iter().all(|v| {
                        v.pos_px[0].is_finite()
                            && v.pos_px[1].is_finite()
                            && v.pos_px[0] >= 0.0
                            && v.pos_px[0] <= w
                            && v.pos_px[1] >= 0.0
                            && v.pos_px[1] <= h
                    }),
                    "out-of-bounds vertex for {w}x{h} anchor={anchor:?}"
                );
            }
        }
    }
}
