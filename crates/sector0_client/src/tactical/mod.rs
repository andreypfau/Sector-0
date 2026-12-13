pub mod artillery;
pub mod gear_ui;
pub mod hud_draw;
pub mod physics;
pub mod radio_ew;
pub mod uav;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use glam::DVec3;

/// Screen-space rectangle shared between interactive tactical hit-testing and `HudBatch` rendering.
#[derive(Clone, Copy, Debug, Default)]
pub struct UiRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl UiRect {
    #[inline]
    #[must_use]
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    #[inline]
    #[must_use]
    pub fn contains(self, p: Vec2) -> bool {
        p.x >= self.x && p.x <= self.x + self.w && p.y >= self.y && p.y <= self.y + self.h
    }
}

/// Visual tone for clickable tactical buttons shared by M map, P UAV tablet, and Launcher Deck.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiBtnStyle {
    Normal,
    Selected,
    PrimaryAmber,
    PrimaryGreen,
    Danger,
    Disabled,
}

/// Projects a world point `[x, y, z]` to screen pixels using the tactical camera's `cam_pos/rot/fov`.
#[must_use]
pub fn world_to_screen_px(
    world_pt: [f64; 3],
    cam_pos: DVec3,
    cam_rot: bevy::math::Quat,
    fov_y_rad: f32,
    viewport_px: Vec2,
) -> Option<Vec2> {
    if viewport_px.x < 1.0 || viewport_px.y < 1.0 {
        return None;
    }
    let rel = bevy::math::Vec3::new(
        (world_pt[0] - cam_pos.x) as f32,
        (world_pt[1] - cam_pos.y) as f32,
        (world_pt[2] - cam_pos.z) as f32,
    );
    let view = bevy::math::Mat4::from_quat(cam_rot).transpose();
    let vp_pt = view.transform_vector3(rel);
    if vp_pt.z >= -0.25 {
        return None;
    }
    let aspect = viewport_px.x / viewport_px.y;
    let tan_half = (fov_y_rad * 0.5).tan();
    let ndc_x = vp_pt.x / (-vp_pt.z * aspect * tan_half);
    let ndc_y = vp_pt.y / (-vp_pt.z * tan_half);
    if !ndc_x.is_finite() || !ndc_y.is_finite() {
        return None;
    }
    Some(Vec2::new(
        (ndc_x * 0.5 + 0.5) * viewport_px.x,
        (0.5 - ndc_y * 0.5) * viewport_px.y,
    ))
}
use mcrs_minecraft_client_world::attack_input::AttackInput;
use mcrs_minecraft_client_world::movement_input::MovementInput;
use mcrs_minecraft_client_world::screen::Screen;
use mcrs_minecraft_gui_screen::ScreenStack;

use crate::infantry::control::sync_infantry_visuals_and_fx;
use crate::infantry::state::InfantryControlState;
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

/// Unprojects a screen-space cursor coordinate onto a horizontal world plane `y = ground_y`.
#[must_use]
pub fn cursor_to_ground_plane(
    cursor_px: Vec2,
    viewport_px: Vec2,
    cam_pos: DVec3,
    cam_rot: bevy::math::Quat,
    fov_y_rad: f32,
    ground_y: f64,
) -> Option<[f64; 3]> {
    if viewport_px.x < 1.0 || viewport_px.y < 1.0 {
        return None;
    }
    let ndc_x = (cursor_px.x / viewport_px.x) * 2.0 - 1.0;
    let ndc_y = 1.0 - (cursor_px.y / viewport_px.y) * 2.0;
    let aspect = viewport_px.x / viewport_px.y;
    let tan_half = (fov_y_rad * 0.5).tan();
    let local_dir = bevy::math::Vec3::new(ndc_x * aspect * tan_half, ndc_y * tan_half, -1.0)
        .normalize_or_zero();
    let world_dir = (cam_rot * local_dir).normalize_or_zero();
    if world_dir.y.abs() < 1e-4 {
        return None;
    }
    let t = (ground_y - cam_pos.y) / f64::from(world_dir.y);
    if !t.is_finite() || t <= 0.0 || t > 4000.0 {
        return None;
    }
    Some([
        cam_pos.x + f64::from(world_dir.x) * t,
        ground_y,
        cam_pos.z + f64::from(world_dir.z) * t,
    ])
}

#[derive(SystemParam)]
pub struct TacticalInputGuard<'w> {
    uav: Option<Res<'w, UavControlState>>,
    arty: Option<Res<'w, ArtilleryMapState>>,
    radio: Option<Res<'w, RadioEwState>>,
    gear_ui: Option<Res<'w, GearUiState>>,
}

impl TacticalInputGuard<'_> {
    /// Returns `true` whenever a Slice 4 tactical modal or UAV feed owns controls.
    /// Note: does NOT hold `Res<InfantryControlState>` so `poll_infantry_controls` (`ResMut<InfantryControlState>`) has no ECS B0002 alias.
    #[must_use]
    pub fn captures_input(&self) -> bool {
        self.uav
            .as_deref()
            .is_some_and(|u| u.is_live_feed() || u.tablet_open || u.launcher_panel_open)
            || self.arty.as_deref().is_some_and(|a| a.open)
            || self
                .radio
                .as_deref()
                .is_some_and(|r| r.radio_panel_open || r.ew_panel_open)
            || self.gear_ui.as_deref().is_some_and(GearUiState::is_open)
    }
}

/// Unlocks and shows the OS cursor whenever any Sector-0 modal UI is open, and restores grab on close.
#[allow(clippy::too_many_arguments)]
fn sync_tactical_cursor_grab(
    uav: Res<UavControlState>,
    arty: Res<ArtilleryMapState>,
    radio: Res<RadioEwState>,
    gear_ui: Res<GearUiState>,
    inf: Option<Res<InfantryControlState>>,
    screens: Option<Res<ScreenStack>>,
    mut screen_state: Option<ResMut<Screen>>,
    mut cursor_q: Query<(&Window, &mut CursorOptions), With<PrimaryWindow>>,
    mut was_modal: Local<bool>,
) {
    let tactical_modal_open = uav.tablet_open || uav.launcher_panel_open || arty.open;
    if *was_modal
        && tactical_modal_open
        && let Some(ref mut st) = screen_state
        && **st != Screen::None
    {
        **st = Screen::None;
    }
    let vanilla_screen = screens.as_ref().is_some_and(|s| !s.is_empty())
        || screen_state.as_deref().is_some_and(|s| *s != Screen::None);
    let modal_open = tactical_modal_open
        || radio.radio_panel_open
        || radio.ew_panel_open
        || gear_ui.is_open()
        || inf.as_deref().is_some_and(|i| i.med_inspect_open);

    if vanilla_screen {
        *was_modal = false;
        return;
    }
    if modal_open {
        if let Some((_, mut cur)) = cursor_q.iter_mut().next() {
            if cur.grab_mode != CursorGrabMode::None {
                cur.grab_mode = CursorGrabMode::None;
            }
            if !cur.visible {
                cur.visible = true;
            }
        }
        *was_modal = true;
    } else if *was_modal {
        if let Some((win, mut cur)) = cursor_q.iter_mut().next()
            && win.focused
        {
            cur.grab_mode = CursorGrabMode::Locked;
            cur.visible = false;
        }
        *was_modal = false;
    }
}

fn suppress_foot_input_during_modals(
    uav: Res<UavControlState>,
    radio: Res<RadioEwState>,
    gear_ui: Res<GearUiState>,
    inf: Option<Res<InfantryControlState>>,
    mut movement: Option<ResMut<MovementInput>>,
    mut attack: Option<ResMut<AttackInput>>,
) {
    if uav.launcher_panel_open
        || radio.radio_panel_open
        || radio.ew_panel_open
        || gear_ui.is_open()
        || inf.as_deref().is_some_and(|i| i.med_inspect_open)
    {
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
            // Schedule cursor unlock in PostUpdate so it runs strictly AFTER mcrs::input::grab_cursor_on_click.
            .add_systems(PostUpdate, sync_tactical_cursor_grab)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vehicle::camera::mc_orientation;

    #[test]
    fn cursor_to_ground_plane_unprojects_center_onto_ground_y() {
        let cam_pos = DVec3::new(10.0, 100.0, -20.0);
        let cam_rot = mc_orientation(180.0, 90.0, 0.0);
        let hit = cursor_to_ground_plane(
            Vec2::new(640.0, 360.0),
            Vec2::new(1280.0, 720.0),
            cam_pos,
            cam_rot,
            52.0_f32.to_radians(),
            -60.0,
        )
        .expect("ground hit");
        assert!((hit[0] - 10.0).abs() < 1e-2);
        assert!((hit[1] - (-60.0)).abs() < 1e-4);
        assert!((hit[2] - (-20.0)).abs() < 1e-2);
    }
}
