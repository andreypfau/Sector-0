pub mod artillery;
pub mod gear_ui;
pub mod hud_draw;
pub mod physics;
pub mod radio_ew;
pub mod uav;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use mcrs_minecraft_client_world::attack_input::AttackInput;
use mcrs_minecraft_client_world::movement_input::MovementInput;

use crate::infantry::control::sync_infantry_visuals_and_fx;
use crate::tactical::artillery::{
    ArtilleryMapState, poll_artillery_controls, register_artillery_camera,
    suppress_foot_input_during_artillery_map,
};
use crate::tactical::gear_ui::{GearUiState, poll_gear_ui_controls};
use crate::tactical::physics::{
    SecondaryPhysicsState, handle_secondary_physics_events, step_secondary_physics,
};
use crate::tactical::radio_ew::{RadioEwState, poll_radio_ew_controls};
use crate::tactical::uav::{
    UavControlState, handle_uav_server_events, poll_uav_controls, register_uav_camera,
    suppress_foot_input_during_uav, sync_uav_render_fx,
};

#[derive(SystemParam)]
pub struct TacticalInputGuard<'w> {
    uav: Option<Res<'w, UavControlState>>,
    arty: Option<Res<'w, ArtilleryMapState>>,
    radio: Option<Res<'w, RadioEwState>>,
    gear_ui: Option<Res<'w, GearUiState>>,
}

impl TacticalInputGuard<'_> {
    /// Returns `true` whenever a Slice 4 tactical modal or UAV feed owns keyboard/mouse controls.
    #[must_use]
    pub fn captures_input(&self) -> bool {
        self.uav
            .as_deref()
            .is_some_and(|u| u.is_live_feed() || u.tablet_open)
            || self.arty.as_deref().is_some_and(|a| a.open)
            || self
                .radio
                .as_deref()
                .is_some_and(|r| r.radio_panel_open || r.ew_panel_open)
            || self.gear_ui.as_deref().is_some_and(GearUiState::is_open)
    }
}

fn suppress_foot_input_during_modals(
    radio: Res<RadioEwState>,
    gear_ui: Res<GearUiState>,
    mut movement: Option<ResMut<MovementInput>>,
    mut attack: Option<ResMut<AttackInput>>,
) {
    if radio.radio_panel_open || radio.ew_panel_open || gear_ui.is_open() {
        if let Some(m) = movement.as_mut() {
            m.set_if_neq(MovementInput::EMPTY);
        }
        if let Some(a) = attack.as_mut() {
            a.down = false;
            a.presses = 0;
        }
    }
}

pub struct Sector0TacticalPlugin;

impl Plugin for Sector0TacticalPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<UavControlState>()
            .init_resource::<ArtilleryMapState>()
            .init_resource::<RadioEwState>()
            .init_resource::<GearUiState>()
            .init_resource::<SecondaryPhysicsState>()
            .add_systems(
                Update,
                (
                    handle_uav_server_events,
                    poll_uav_controls,
                    poll_artillery_controls,
                    poll_radio_ew_controls,
                    poll_gear_ui_controls,
                    handle_secondary_physics_events,
                    step_secondary_physics,
                    sync_uav_render_fx,
                )
                    .chain()
                    .after(sync_infantry_visuals_and_fx),
            )
            .add_systems(
                FixedPreUpdate,
                (
                    suppress_foot_input_during_uav,
                    suppress_foot_input_during_artillery_map,
                    suppress_foot_input_during_modals,
                ),
            );

        register_uav_camera(app);
        register_artillery_camera(app);
    }
}
