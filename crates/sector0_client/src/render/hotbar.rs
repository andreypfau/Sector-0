//! Shared physical-pixel layout, reveal animation and native inventory models.
use super::{ExtractedHudState, HotbarSlotVisual, HudBatch};
use crate::menu::{HotbarMode, Sector0MenuState};
use crate::tactical::UiRect;
use crate::tactical::gear_ui::GearPanelKind;
use bevy::prelude::*;
use mcrs_minecraft_client_gui::hud_visibility::HudVisibility;
use mcrs_minecraft_client_gui::{health_hud::HealthLayer, hotbar::HotbarLayer};
use mcrs_minecraft_gui_render::{GuiBatch, GuiDraw, GuiDrawKind};
use mcrs_minecraft_gui_scene::{GuiLayer, GuiQuad, GuiSize};
use mcrs_minecraft_gui_screen::ScreenStack;
use mcrs_minecraft_item_icon::{GuiVertex, IconMeshes};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Identity {
    Vanilla(u16),
    Sector0(String),
}

impl HotbarSlotVisual {
    // Network refreshes can replace stack entities or update their mutable NBT.
    fn identity(&self) -> Identity {
        if self.item_id.is_empty() {
            Identity::Vanilla(self.kind)
        } else {
            Identity::Sector0(self.item_id.clone())
        }
    }

    pub(super) fn quantity(&self) -> Option<i32> {
        self.mag_rounds
            .or_else(|| self.med_charges.filter(|n| *n > 1))
            .or_else(|| (self.count > 1).then_some(i32::from(self.count)))
    }
}

#[derive(Default)]
pub(super) struct Reveal {
    previous: Option<(u8, Identity)>,
    change: Option<(u64, f32)>,
}

fn ease(t: f32) -> f32 {
    let v = t.clamp(0., 1.);
    v * v * (3. - 2. * v)
}

impl Reveal {
    fn sample(&self, now: u64) -> f32 {
        let Some((start, alpha)) = self.change else {
            return 0.;
        };
        let elapsed = now.saturating_sub(start) as f32;
        if elapsed < 140. {
            alpha + (1. - alpha) * ease(elapsed / 140.)
        } else {
            1. - ease((elapsed - 1800.) / 300.)
        }
    }

    fn opacity(&mut self, now: u64, index: u8, id: Identity, mode: HotbarMode) -> f32 {
        let current = (index, id);
        let alpha = self.sample(now);
        if self.previous.as_ref().is_some_and(|last| *last != current) {
            self.change = Some((now, alpha));
        }
        self.previous = Some(current);
        if mode == HotbarMode::Always {
            1.
        } else {
            alpha
        }
    }

    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct FootHud {
    pub xyz: [i32; 3],
    pub heading: Option<f32>,
    pub alpha: f32,
    pub gui_scale: u32,
    native: Vec<GuiVertex>,
}

impl FootHud {
    #[cfg(test)]
    pub(super) fn visible() -> Self {
        Self {
            alpha: 1.,
            gui_scale: 2,
            heading: Some(126.),
            ..default()
        }
    }

    pub(super) fn extract(
        main: &World,
        st: &mut ExtractedHudState,
        reveal: &mut Reveal,
        position: [f64; 3],
        yaw: f32,
    ) -> Option<Self> {
        let t = &st.tactical;
        let crosshair_only_hidden = main
            .get_resource::<crate::infantry::state::InfantryControlState>()
            .is_some_and(|i| i.crosshair_hidden_by_infantry);
        if st.is_spectator
            || st.infantry_med_inspect_open
            || (main.get_resource::<HudVisibility>() == Some(&HudVisibility::Hidden)
                && !crosshair_only_hidden
                && st.infantry_ads_progress <= 0.35)
            || main
                .get_resource::<ScreenStack>()
                .is_some_and(|s| !s.is_empty())
            || t.uav_live.is_some()
            || t.uav_impact_static
            || t.uav_tablet_open
            || t.arty_open
            || t.bench.is_some()
            || t.gear_panel != GearPanelKind::None
            || t.radio_panel_open
            || t.ew_panel_open
            || !position.iter().all(|v| v.is_finite())
        {
            reveal.reset();
            return None;
        }
        let options = main
            .get_resource::<Sector0MenuState>()
            .map(|m| m.hud)
            .unwrap_or_default();
        let now = main
            .get_resource::<Time<Real>>()
            .map_or(0, |time| time.elapsed().as_millis() as u64);
        let selected = st.selected_hotbar_slot;
        let identity = st
            .hotbar_slots
            .get(usize::from(selected))
            .and_then(Option::as_ref)
            .map_or(Identity::Vanilla(0), HotbarSlotVisual::identity);
        let alpha = reveal.opacity(now, selected, identity, options.hotbar);
        let gui = main.get_resource::<mcrs_minecraft_gui_scene::GuiSize>();
        let mut hud = Self {
            xyz: position.map(|v| v.floor() as i32),
            heading: (options.heading && yaw.is_finite()).then(|| (yaw + 180.).rem_euclid(360.)),
            alpha,
            gui_scale: gui.map_or(1, |g| g.scale.max(1)),
            ..default()
        };
        if alpha > 0.
            && let (Some(gui), Some(meshes)) = (gui, main.get_resource::<IconMeshes>())
        {
            let scale = hud.gui_scale as f32;
            let size = main
                .try_query_filtered::<&Window, With<bevy::window::PrimaryWindow>>()
                .and_then(|mut q| q.single(main).ok())
                .map_or(
                    Vec2::new(gui.width as f32, gui.height as f32) * scale,
                    |w| Vec2::new(w.physical_width() as f32, w.physical_height() as f32),
                );
            let layout = Layout::new(size.x, size.y, hud.gui_scale);
            for (i, slot) in st.hotbar_slots.iter_mut().enumerate() {
                let Some(slot) = slot else { continue };
                let Some(icon) = slot.native else { continue };
                let start = hud.native.len();
                for layer in icon.icon.layers() {
                    for quad in meshes.get(layer.model).into_iter().flatten() {
                        let [a, b, c, d] = quad
                            .tinted(&layer.tints)
                            .map(|v| layout.native_vertex(i, scale, alpha, v));
                        hud.native.extend([a, b, c, a, c, d]);
                    }
                }
                if hud.native.len() == start {
                    slot.native = None;
                }
            }
        } else {
            for slot in st.hotbar_slots.iter_mut().flatten() {
                slot.native = None;
            }
        }
        Some(hud)
    }
}

/// Compact interactive 9-slot hotbar dock kept visible at the bottom of `Backpack` (`B`),
/// `PlateCarrier` (`G`), and Medical Inspect (`` ` ``) modals without showing compass/XYZ/vitals.
#[derive(Clone, Debug, Default)]
pub(super) struct ModalHotbarDock {
    pub gui_scale: u32,
    native: Vec<GuiVertex>,
}

impl ModalHotbarDock {
    pub(super) fn extract(
        main: &World,
        st: &mut ExtractedHudState,
        position: [f64; 3],
    ) -> Option<Self> {
        let t = &st.tactical;
        let dock_modal = st.infantry_med_inspect_open
            || matches!(
                t.gear_panel,
                GearPanelKind::Backpack | GearPanelKind::PlateCarrier
            );
        if !dock_modal
            || st.is_spectator
            || main
                .get_resource::<ScreenStack>()
                .is_some_and(|s| !s.is_empty())
            || t.uav_live.is_some()
            || t.uav_impact_static
            || t.uav_tablet_open
            || t.arty_open
            || t.bench.is_some()
            || t.radio_panel_open
            || t.ew_panel_open
            || !position.iter().all(|v| v.is_finite())
        {
            return None;
        }
        let gui = main.get_resource::<mcrs_minecraft_gui_scene::GuiSize>();
        let gui_scale = gui.map_or(1, |g| g.scale.max(1));
        let mut dock = Self {
            gui_scale,
            native: Vec::new(),
        };
        if let (Some(gui), Some(meshes)) = (gui, main.get_resource::<IconMeshes>()) {
            let scale = gui_scale as f32;
            let size = main
                .try_query_filtered::<&Window, With<bevy::window::PrimaryWindow>>()
                .and_then(|mut q| q.single(main).ok())
                .map_or(
                    Vec2::new(gui.width as f32, gui.height as f32) * scale,
                    |w| Vec2::new(w.physical_width() as f32, w.physical_height() as f32),
                );
            let rects = modal_hotbar_slot_rects(size.x, size.y, gui_scale);
            for (i, slot) in st.hotbar_slots.iter_mut().enumerate() {
                let Some(slot) = slot else { continue };
                let Some(icon) = slot.native else { continue };
                let r = rects[i];
                let center = Vec2::new(r.x + r.w * 0.5, r.y + r.h * 0.5);
                let symbol = (r.w * 0.66).round().max(1.0);
                let start = dock.native.len();
                for layer in icon.icon.layers() {
                    for quad in meshes.get(layer.model).into_iter().flatten() {
                        let [a, b, c, d] = quad.tinted(&layer.tints).map(|mut v| {
                            let [x, y, z] = v.pos;
                            let xy =
                                (center + (Vec2::new(x, y) - Vec2::splat(8.)) * (symbol / 16.))
                                    / scale;
                            v.pos = [xy.x, xy.y, z];
                            v
                        });
                        dock.native.extend([a, b, c, a, c, d]);
                    }
                }
                if dock.native.len() == start {
                    slot.native = None;
                }
            }
        } else {
            for slot in st.hotbar_slots.iter_mut().flatten() {
                slot.native = None;
            }
        }
        Some(dock)
    }
}

/// Shared physical-pixel slot rectangles for the interactive 9-slot modal hotbar dock.
#[must_use]
pub(crate) fn modal_hotbar_slot_rects(w: f32, h: f32, gui_scale: u32) -> [UiRect; 9] {
    let unit = (h / 720.0).min(w / 960.0).clamp(0.65, 2.5);
    let gap = (4.0 * unit).round().max(2.0);
    let pad = (6.0 * unit).round().max(3.0);
    let max_slot = ((w - 2.0 * (pad + 4.0) - 8.0 * gap) / 9.0)
        .floor()
        .max(18.0);
    let cell = (46.0 * unit)
        .max(16.0 * gui_scale.max(1) as f32)
        .min(0.082 * h)
        .min(max_slot)
        .floor()
        .max(18.0);
    let total_w = 9.0 * cell + 8.0 * gap;
    let x0 = ((w - total_w) * 0.5)
        .round()
        .clamp(pad, (w - total_w - pad).max(pad));
    let y0 = (h - cell - (14.0 * unit).round().max(pad + 2.0))
        .round()
        .clamp(pad, (h - cell - pad).max(pad));
    std::array::from_fn(|i| UiRect::new(x0 + i as f32 * (cell + gap), y0, cell, cell))
}

/// Draws the frosted-glass 9-slot interactive hotbar dock at the bottom of `B`/`G`/`` ` `` modals.
pub(super) fn draw_modal_hotbar_dock(b: &mut HudBatch, st: &ExtractedHudState, w: f32, h: f32) {
    let gui_scale = st.modal_hotbar.as_ref().map_or(1, |m| m.gui_scale);
    let unit = (h / 720.0).min(w / 960.0).clamp(0.65, 2.5);
    let pad = (6.0 * unit).round().max(3.0);
    let rects = modal_hotbar_slot_rects(w, h, gui_scale);
    let first = rects[0];
    let last = rects[8];
    let dock_x = (first.x - pad).clamp(0.0, w);
    let dock_y = (first.y - pad).clamp(0.0, h);
    let dock_w = (last.x + last.w + pad - dock_x).clamp(0.0, (w - dock_x).max(0.0));
    let dock_h = (first.h + 2.0 * pad).clamp(0.0, (h - dock_y).max(0.0));

    b.ui_panel(
        dock_x,
        dock_y,
        dock_w,
        dock_h,
        -(5.0 * unit),
        [0.080, 0.096, 0.068, 0.80],
        [0.54, 0.59, 0.42, 0.84],
        true,
        w,
        h,
    );

    let line = unit.round().max(1.0);
    let digit_scale = (1.15 * first.w / 44.0).clamp(0.9, 2.0);
    let ivory = [0.96, 0.95, 0.88, 1.0];
    let muted = [0.76, 0.80, 0.70, 0.90];
    let amber = [0.96, 0.76, 0.30, 1.0];

    for (i, r) in rects.into_iter().enumerate() {
        let active = usize::from(st.selected_hotbar_slot) == i;
        let corner = (3.5 * unit).min(r.w * 0.22);
        let (top_col, bot_col, border_col, bw) = if active {
            (
                [0.245, 0.268, 0.155, 0.92],
                [0.155, 0.172, 0.098, 0.94],
                amber,
                (1.5 * unit).clamp(1.2, 2.4),
            )
        } else {
            (
                [0.062, 0.075, 0.056, 0.78],
                [0.045, 0.055, 0.042, 0.84],
                [0.44, 0.49, 0.36, 0.62],
                1.0,
            )
        };
        b.sdf_rect_grad(r.x, r.y, r.w, r.h, corner, top_col, bot_col);
        b.sdf_border(r.x, r.y, r.w, r.h, corner, bw, border_col);

        if let Some(slot) = &st.hotbar_slots[i] {
            if let Some(native) = &slot.native {
                if let Some(wear) = native.overlay.durability.filter(|d| d.max_damage > 0) {
                    let ratio = (1.0 - wear.damage as f32 / wear.max_damage as f32).clamp(0.0, 1.0);
                    b.rect(
                        r.x + r.w * 0.15,
                        r.y + r.h - 4.0 * line,
                        r.w * 0.70 * ratio,
                        2.0 * line,
                        [1.0 - ratio, ratio, 0.19, 1.0],
                    );
                }
            } else {
                let icon_sz = (r.w * 0.68).round().max(1.0);
                b.item_icon(
                    &slot.item_id,
                    r.x + (r.w - icon_sz) * 0.5,
                    r.y + (r.h - icon_sz) * 0.5,
                    icon_sz,
                    1.0,
                );
            }
            if let Some(qty) = slot.quantity() {
                let text = qty.to_string();
                let sc = digit_scale.min((r.w - 4.0 * line).max(1.0) / (text.len() as f32 * 6.0));
                b.text_shadow(
                    (r.x + r.w - 2.0 * line - text.len() as f32 * 6.0 * sc).round(),
                    (r.y + r.h - 2.0 * line - 7.0 * sc).round(),
                    sc,
                    &text,
                    ivory,
                );
            }
        }
        b.text_shadow(
            (r.x + 3.0 * line).round(),
            (r.y + 2.0 * line).round(),
            digit_scale,
            &(i + 1).to_string(),
            if active { amber } else { muted },
        );
    }
}

pub(super) struct Layout {
    pub cx: f32,
    pub pitch: f32,
    pub top: f32,
    pub size: f32,
    pub height: f32,
    pub caption: f32,
    pub symbol: f32,
    pub unit: f32,
    pub baseline: f32,
}

impl Layout {
    pub fn new(w: f32, h: f32, gui_scale: u32) -> Self {
        let unit = (h / 720.).min(w / 960.).clamp(0.7, 3.);
        let pitch = (44. * unit)
            .max(16. * gui_scale as f32)
            .min(0.078 * h)
            .min((w - 12.).max(9.) / 9.)
            .floor()
            .max(1.);
        let size = (pitch - (2. * unit).round()).max(1.);
        // mcrs draws its 3D items after our HUD. Keep both captions outside
        // the model footprint, even with a large GUI scale or a 3-digit stack.
        let caption = (1.2 * size / 44.).max(1.);
        let symbol = (size * 0.7).round().max(1.);
        let pad = (7. * caption + 3. * (size / 44.).round().max(1.)).ceil();
        let height = symbol + 2. * pad;
        let baseline = (h - 22. * unit).round();
        Self {
            cx: (w * 0.5).round(),
            pitch,
            size,
            symbol,
            caption,
            height,
            top: baseline - (12. * unit).round() - height,
            unit,
            baseline,
        }
    }

    pub fn center(&self, i: usize) -> Vec2 {
        Vec2::new(
            self.cx + (i as f32 - 4.) * self.pitch,
            self.top + self.height * 0.5,
        )
    }

    fn native_vertex(&self, i: usize, scale: f32, alpha: f32, mut vertex: GuiVertex) -> GuiVertex {
        let [x, y, z] = vertex.pos;
        let xy =
            (self.center(i) + (Vec2::new(x, y) - Vec2::splat(8.)) * (self.symbol / 16.)) / scale;
        vertex.pos = [xy.x, xy.y, z];
        let [r, g, b, a] = vertex.color;
        vertex.color = [r, g, b, (f32::from(a) * alpha).round() as u8];
        vertex
    }
}

type Layers = Or<(With<HotbarLayer>, With<HealthLayer>)>;

pub(super) fn replace_hud(mut layers: Query<&mut GuiLayer, Layers>) {
    for mut layer in &mut layers {
        if !layer.is_empty() {
            layer.redraw();
        }
    }
}

// Only reposition a newly drawn passive log. The native editor must retain
// its exact mouse targets, and cached chat must not creep up on every frame.
pub(super) fn place_passive_chat(
    gui: Res<GuiSize>,
    screens: Res<ScreenStack>,
    mut layers: Query<
        &mut GuiLayer,
        (
            With<mcrs_minecraft_client_gui::chat::ChatLayer>,
            Changed<GuiLayer>,
        ),
    >,
    mut scratch: Local<Vec<GuiQuad>>,
) {
    if !screens.is_empty() {
        return;
    }
    let scale = gui.scale.max(1) as f32;
    let layout = Layout::new(
        gui.width as f32 * scale,
        gui.height as f32 * scale,
        gui.scale,
    );
    let left = (layout.cx - 4.5 * layout.pitch) / scale;
    let bottom = ((layout.top - 0.62 * layout.pitch) / scale).floor() as i32 - 4;
    for mut layer in &mut layers {
        if !layer.icons().is_empty() {
            continue;
        }
        let Some(dy) = layer
            .quads()
            .iter()
            .filter_map(|q| match q {
                GuiQuad::Fill { rect, .. } if rect.max.x as f32 >= left && rect.max.y > bottom => {
                    Some(bottom - rect.max.y)
                }
                _ => None,
            })
            .min()
        else {
            continue;
        };
        scratch.extend_from_slice(layer.quads());
        layer.redraw();
        for mut quad in scratch.drain(..) {
            match &mut quad {
                GuiQuad::Glyph { pen, .. } => pen.y += dy as f32,
                GuiQuad::Sprite { rect, .. }
                | GuiQuad::Fill { rect, .. }
                | GuiQuad::Texels { rect, .. }
                | GuiQuad::FillGradient { rect, .. }
                | GuiQuad::Highlight { rect, .. }
                | GuiQuad::Clip { rect }
                | GuiQuad::Figure { rect }
                | GuiQuad::InvertedSprite { rect, .. } => {
                    rect.min.y += dy;
                    rect.max.y += dy;
                }
                GuiQuad::Icon { .. } | GuiQuad::EndClip => {}
            }
            layer.push(quad);
        }
    }
}

// GuiFade skips icons. Keep our tinted vertices in a single trailing draw.
// On a cached frame, remove that exact draw before updating or hiding it.
// When mcrs extracts a fresh batch, all its existing draws belong to mcrs.
pub(super) fn append_native(
    hud: Res<super::ExtractedHudRes>,
    batch: Option<ResMut<GuiBatch>>,
    mut previous: Local<Option<GuiDraw>>,
) {
    let Some(mut batch) = batch else { return };
    if let Some(draw) = previous.take()
        && !batch.is_changed()
        && batch.draws.last() == Some(&draw)
        && batch.vertices.len() == draw.range.end as usize
    {
        batch.draws.pop();
        batch.vertices.truncate(draw.range.start as usize);
    }
    let (gui_scale, native) = if let Some(hud) = &hud.0.foot {
        (hud.gui_scale, hud.native.as_slice())
    } else if let Some(dock) = &hud.0.modal_hotbar {
        (dock.gui_scale, dock.native.as_slice())
    } else {
        return;
    };
    if native.is_empty() || batch.scale != gui_scale {
        return;
    }
    let start = batch.vertices.len() as u32;
    batch.vertices.extend_from_slice(native);
    let end = batch.vertices.len() as u32;
    let draw = GuiDraw {
        range: start..end,
        kind: GuiDrawKind::Item,
    };
    batch.draws.push(draw.clone());
    *previous = Some(draw);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotbar_change_reverses_the_current_fade_without_a_jump() {
        let mut reveal = Reveal::default();
        let mut sample = |millis, slot, kind| {
            reveal.opacity(millis, slot, Identity::Vanilla(kind), HotbarMode::Auto)
        };
        assert_eq!(sample(0, 0, 1), 0.);
        assert_eq!(sample(15, 0, 1), 0.);
        assert_eq!(sample(100, 1, 0), 0.);
        assert_eq!(sample(170, 1, 0), 0.5);
        assert_eq!(sample(240, 1, 0), 1.);
        assert_eq!(sample(1900, 1, 0), 1.);
        assert_eq!(sample(2050, 1, 0), 0.5);
        assert_eq!(sample(2050, 2, 0), 0.5);
        assert!(sample(2100, 2, 0) > 0.5);
        assert_eq!(sample(2190, 2, 0), 1.);
        assert_eq!(sample(4150, 2, 0), 0.);
        assert_eq!(sample(4200, 2, 3), 0.);
        assert_eq!(sample(4340, 2, 3), 1.);
    }

    #[test]
    fn hotbar_item_replacement_ignores_quantity_and_network_refresh() {
        let mut reveal = Reveal::default();
        let mut slot = HotbarSlotVisual {
            item_id: "bandage".into(),
            count: 5,
            ..default()
        };
        assert_eq!(reveal.opacity(0, 1, slot.identity(), HotbarMode::Auto), 0.);
        slot.count = 8;
        slot.med_charges = Some(3);
        let synced = slot.clone();
        assert_eq!(
            reveal.opacity(400, 1, synced.identity(), HotbarMode::Auto),
            0.
        );
        assert_eq!(
            reveal.opacity(600, 1, synced.identity(), HotbarMode::Auto),
            0.
        );
        slot.item_id = "tactical_radio".into();
        assert_eq!(
            reveal.opacity(700, 1, slot.identity(), HotbarMode::Auto),
            0.
        );
        assert_eq!(
            reveal.opacity(840, 1, slot.identity(), HotbarMode::Auto),
            1.
        );
        assert_eq!(
            reveal.opacity(5000, 1, slot.identity(), HotbarMode::Always),
            1.
        );
    }

    #[test]
    fn hotbar_tracks_player_position_heading_and_modal_screens() {
        let mut world = World::new();
        let mut menu = Sector0MenuState::default();
        menu.hud.hotbar = HotbarMode::Always;
        world.insert_resource(menu);
        let mut reveal = Reveal::default();
        let mut st = ExtractedHudState::default();
        let mut extract = |world: &World, state: &mut ExtractedHudState| {
            FootHud::extract(world, state, &mut reveal, [-0.01, 70.99, -217.75], -54.)
        };
        let initial = extract(&world, &mut st).unwrap();
        assert_eq!(initial.alpha, 1.);
        assert_eq!(initial.xyz, [-1, 70, -218]);
        assert_eq!(initial.heading, Some(126.));
        world.resource_mut::<Sector0MenuState>().hud.heading = false;
        assert_eq!(extract(&world, &mut st).unwrap().heading, None);
        st.tactical.arty_open = true;
        assert!(extract(&world, &mut st).is_none());
        st.tactical.arty_open = false;
        st.tactical.uav_impact_static = true;
        assert!(extract(&world, &mut st).is_none());
        st.tactical.uav_impact_static = false;
        st.tactical.uav_tablet_open = true;
        assert!(extract(&world, &mut st).is_none());
        st.tactical.uav_tablet_open = false;
        st.infantry_med_inspect_open = true;
        assert!(extract(&world, &mut st).is_none());
        st.infantry_med_inspect_open = false;
        world.insert_resource(HudVisibility::Hidden);
        assert!(extract(&world, &mut st).is_none());
        world.insert_resource(HudVisibility::Shown);
        assert!(extract(&world, &mut st).is_some());
        st.is_spectator = true;
        assert!(extract(&world, &mut st).is_none());
    }

    #[test]
    fn hotbar_reserves_passive_chat_space_once_per_redraw() {
        use mcrs_minecraft_client_gui::chat::ChatLayer;
        use mcrs_minecraft_gui_screen::{GuiScreenPlugin, ScreenEntry};
        let mut app = App::new();
        app.add_plugins(GuiScreenPlugin)
            .insert_resource(GuiSize::of(UVec2::new(640, 360), 1))
            .add_systems(PostUpdate, place_passive_chat);
        let chat = app.world_mut().spawn(ChatLayer).id();
        let draw = |app: &mut App| {
            let mut layer = app.world_mut().get_mut::<GuiLayer>(chat).unwrap();
            layer.redraw();
            layer.push(GuiQuad::Fill {
                rect: IRect::new(0, 311, 320, 320),
                color: u32::MAX,
            });
        };
        let bottom = |app: &App| match app.world().get::<GuiLayer>(chat).unwrap().quads().first() {
            Some(GuiQuad::Fill { rect, .. }) => rect.max.y,
            _ => panic!("missing passive chat"),
        };
        draw(&mut app);
        app.world_mut().run_schedule(PostUpdate);
        let shifted = bottom(&app);
        assert!(shifted < 283);
        app.world_mut().run_schedule(PostUpdate);
        assert_eq!(bottom(&app), shifted);
        draw(&mut app);
        app.world_mut().run_schedule(PostUpdate);
        assert_eq!(bottom(&app), shifted);
        app.world_mut().spawn(ScreenEntry::default());
        draw(&mut app);
        app.world_mut().run_schedule(PostUpdate);
        assert_eq!(bottom(&app), 320);
    }

    #[test]
    fn hotbar_yields_to_the_native_chat_and_inventory_stack() {
        use mcrs_minecraft_gui_screen::{GuiScreenPlugin, ScreenEntry};
        let mut app = App::new();
        app.add_plugins(GuiScreenPlugin);
        let mut st = ExtractedHudState::default();
        let mut reveal = Reveal::default();
        let mut visible =
            |app: &App| FootHud::extract(app.world(), &mut st, &mut reveal, [0.; 3], 0.).is_some();
        assert!(visible(&app));
        let screen = app.world_mut().spawn(ScreenEntry::default()).id();
        assert!(!visible(&app));
        app.world_mut().despawn(screen);
        assert!(visible(&app));
    }

    #[test]
    fn hotbar_native_batch_leaves_other_gui_draws_alone() {
        let vertex = GuiVertex {
            pos: [1., 2., 3.],
            uv: [0.; 2],
            color: [255; 4],
            sprite: 5,
        };
        let original = GuiDraw {
            range: 0..3,
            kind: GuiDrawKind::Flat,
        };
        let gui = || GuiBatch {
            scale: 2,
            vertices: vec![vertex; 3],
            draws: vec![original.clone()],
        };
        let mut foot = FootHud::visible();
        foot.native = vec![
            GuiVertex {
                color: [255, 255, 255, 128],
                ..vertex
            };
            6
        ];
        let mut app = App::new();
        app.insert_resource(super::super::ExtractedHudRes(ExtractedHudState {
            foot: Some(foot),
            ..default()
        }))
        .insert_resource(gui())
        .add_systems(Update, append_native);
        app.update();
        let batch = app.world().resource::<GuiBatch>();
        assert_eq!(
            batch.draws,
            [
                original.clone(),
                GuiDraw {
                    range: 3..9,
                    kind: GuiDrawKind::Item
                }
            ]
        );
        assert_eq!(&batch.vertices[..3], &[vertex; 3]);
        assert!(batch.vertices[3..].iter().all(|v| v.color[3] == 128));
        // The world can be completely still, so mcrs may reuse the same GUI
        // batch throughout a fade, including the first hidden frame.
        app.update();
        assert_eq!(app.world().resource::<GuiBatch>().vertices.len(), 9);
        app.world_mut()
            .resource_mut::<super::super::ExtractedHudRes>()
            .0
            .foot = None;
        app.update();
        let batch = app.world().resource::<GuiBatch>();
        assert_eq!(batch.vertices, [vertex; 3]);
        assert_eq!(batch.draws, [original]);
    }

    #[test]
    fn native_models_fit_their_cells_at_every_gui_scale() {
        use mcrs_minecraft_gui_scene::GuiSize;
        for (w, h) in [
            (320, 240),
            (640, 360),
            (855, 480),
            (1280, 720),
            (1920, 1080),
            (2560, 1440),
            (3440, 1440),
            (3840, 2160),
        ] {
            let fb = UVec2::new(w, h);
            for scale in 1..=GuiSize::auto_scale(fb) {
                let layout = Layout::new(w as f32, h as f32, scale);
                for i in 0..9 {
                    let center = layout.center(i);
                    for coord in [0., 16.] {
                        let vertex = GuiVertex {
                            pos: [coord, coord, 1.],
                            uv: [0.; 2],
                            color: [255; 4],
                            sprite: 0,
                        };
                        let out = layout.native_vertex(i, scale as f32, 0.5, vertex);
                        assert_eq!(out.color, [255, 255, 255, 128]);
                        let p = Vec2::new(out.pos[0], out.pos[1]) * scale as f32;
                        assert!((p - center).abs().max_element() < layout.size * 0.5);
                        assert!(p.y >= layout.top + layout.caption * 7. + 2.);
                        assert!(p.y <= layout.top + layout.height - layout.caption * 7. - 2.);
                        assert!(p.x > 0. && p.x < w as f32);
                        assert!(p.y > 0. && p.y < layout.baseline);
                    }
                }
            }
        }
    }

    #[test]
    fn modal_hotbar_dock_stays_live_for_backpack_plate_carrier_and_med_inspect() {
        let world = World::new();
        let mut st = ExtractedHudState::default();
        let sample_icon = crate::item_pack::ICONS.first().map_or("ak12", |(id, _)| *id);
        st.hotbar_slots[0] = Some(HotbarSlotVisual {
            item_id: sample_icon.into(),
            count: 3,
            ..default()
        });
        st.selected_hotbar_slot = 0;

        assert!(ModalHotbarDock::extract(&world, &mut st, [0.; 3]).is_none());

        st.tactical.gear_panel = GearPanelKind::Backpack;
        assert!(ModalHotbarDock::extract(&world, &mut st, [0.; 3]).is_some());
        assert!(st.hotbar_slots[0].is_some());

        st.tactical.gear_panel = GearPanelKind::PlateCarrier;
        assert!(ModalHotbarDock::extract(&world, &mut st, [0.; 3]).is_some());

        st.tactical.gear_panel = GearPanelKind::WeaponCustomize;
        assert!(ModalHotbarDock::extract(&world, &mut st, [0.; 3]).is_none());

        st.tactical.gear_panel = GearPanelKind::None;
        st.infantry_med_inspect_open = true;
        st.modal_hotbar = ModalHotbarDock::extract(&world, &mut st, [0.; 3]);
        assert!(st.modal_hotbar.is_some());

        for (w, h) in [(320.0, 240.0), (1280.0, 720.0), (3840.0, 2160.0)] {
            let mut b = HudBatch::new();
            draw_modal_hotbar_dock(&mut b, &st, w, h);
            assert!(b.verts.iter().any(|v| v.mode == 14.0));
            assert!(b.verts.iter().any(|v| v.mode == 9.0));
            assert!(
                b.verts.iter().all(|v| {
                    v.pos_px[0].is_finite()
                        && v.pos_px[1].is_finite()
                        && v.pos_px[0] >= 0.0
                        && v.pos_px[0] <= w
                        && v.pos_px[1] >= 0.0
                        && v.pos_px[1] <= h
                }),
                "out-of-bounds modal hotbar dock vertex at {w}x{h}"
            );
        }
    }
}
