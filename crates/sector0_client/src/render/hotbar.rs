//! Vanilla blocks and 3D items use the same baked model as their inventory slot.
//! Keep GUI-unit icon coordinates aligned with the physical-pixel Sector-0 panel.
use super::{
    ArtilleryMapState, GearUiState, InfantryControlState, Sector0MenuState, UavControlState,
    VehicleControlState,
};
use bevy::prelude::*;
use mcrs_minecraft_client_gui::{health_hud::HealthLayer, hotbar::HotbarLayer};
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_engine_item::Slots;
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_gui_primitives::{ItemIcons, SlotIcon};
use mcrs_minecraft_gui_scene::{GuiBand, GuiLayer, GuiSize};
use mcrs_minecraft_gui_screen::WorldShown;
use mcrs_minecraft_item_component::CustomData;
use mcrs_minecraft_item_icon::Overlays;

#[derive(Resource, Clone, Copy, Debug, Default)]
pub(super) struct NativeIcons {
    pub slots: [bool; 9],
    scale: u32,
}

impl NativeIcons {
    pub fn slot_size(&self, width: f32) -> f32 {
        (width * 0.044)
            .clamp(48., 58.)
            .max(18. * self.scale as f32 + 6.)
    }

    fn origin(&self, gui: GuiSize, slot: usize) -> IVec2 {
        let scale = self.scale.max(1) as f32;
        let size = self.slot_size(gui.width as f32 * scale);
        let x = gui.width as f32 * 0.5 + (slot as f32 - 4.) * size / scale;
        let y = gui.height as f32 - (14. + size * 0.48) / scale;
        IVec2::new(x.round() as i32 - 8, y.round() as i32 - 8)
    }
}

// Sector-0 starts the GUI plugins individually. The vanilla HUD plugin may
// be absent entirely, in particular on the offscreen client.
#[derive(Component, Default)]
#[require(GuiLayer = GuiLayer::new(GuiBand::Hud, 1))]
pub(super) struct ItemLayer;

type Layers = Or<(With<ItemLayer>, With<HotbarLayer>, With<HealthLayer>)>;

#[allow(clippy::too_many_arguments)]
pub(super) fn replace_hud(
    mut layers: Query<(&mut GuiLayer, Has<ItemLayer>), Layers>,
    mut icons: ResMut<NativeIcons>,
    gui: Option<Res<GuiSize>>,
    player: Query<(&Slots, Option<&PlayerGameMode>), With<Player>>,
    stacks: Query<(&SlotIcon, Option<&CustomData>)>,
    shown: Option<Res<WorldShown>>,
    menu: Option<Res<Sector0MenuState>>,
    vehicle: Option<Res<VehicleControlState>>,
    inf: Option<Res<InfantryControlState>>,
    uav: Option<Res<UavControlState>>,
    map: Option<Res<ArtilleryMapState>>,
    gear: Option<Res<GearUiState>>,
) {
    *icons = NativeIcons::default();
    for (mut layer, hotbar) in &mut layers {
        layer.redraw();
        if !hotbar {
            continue;
        }
        let (Some(gui), Ok((slots, mode))) = (gui.as_deref(), player.single()) else {
            continue;
        };
        icons.scale = gui.scale;
        if shown.as_deref().is_some_and(|s| *s != WorldShown::Shown)
            || mode.is_some_and(|m| m.0 == GameMode::Spectator)
            || menu.as_ref().is_some_and(|m| m.visible || m.paused)
            || vehicle
                .as_deref()
                .is_some_and(VehicleControlState::is_seated)
            || inf.as_ref().is_some_and(|i| {
                i.med_inspect_open && i.using.is_none_or(|u| !u.accepted || !u.commit)
            })
            || uav
                .as_ref()
                .is_some_and(|u| u.is_live_feed() || u.tablet_open || u.launcher_panel_open)
            || map.as_ref().is_some_and(|m| m.open)
            || gear.as_ref().is_some_and(|g| g.bench.is_some())
        {
            continue;
        }
        for index in 0..9 {
            let Some((icon, data)) = slots.get(index).and_then(|entity| stacks.get(entity).ok())
            else {
                continue;
            };
            // The authored pixel-art sprites are drawn by the olive HUD itself.
            if let Some(id) = data.and_then(|d| d.0.get_string("sector0_item_id"))
                && !matches!(id, "tactical_radio" | "ew_jammer_dome")
            {
                continue;
            }
            ItemIcons::draw_icon(
                &mut layer,
                icons.origin(*gui, index),
                icon.icon,
                icon.overlay,
                Overlays::Stack,
            );
            icons.slots[index] = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_models_fit_their_cells_at_every_gui_scale() {
        for (w, h) in [
            (854, 480),
            (1280, 720),
            (1920, 1080),
            (2560, 1440),
            (3840, 2160),
        ] {
            let fb = UVec2::new(w, h);
            for scale in 1..=GuiSize::auto_scale(fb) {
                let icons = NativeIcons { scale, ..default() };
                let gui = GuiSize::of(fb, scale);
                let width = icons.slot_size(w as f32);
                for i in 0..9 {
                    let p = icons.origin(gui, i).as_vec2() * scale as f32;
                    let side = 16. * scale as f32;
                    let left = w as f32 / 2. + (i as f32 - 4.5) * width;
                    assert!(p.x >= left && p.x + side <= left + width);
                    assert!(p.y >= h as f32 - 14. - width && p.y + side <= h as f32 - 14.);
                }
            }
        }
    }
}
