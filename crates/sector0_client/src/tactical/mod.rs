pub mod artillery;
pub(crate) mod bench;
pub mod gear_ui;
pub mod hud_draw;
pub mod physics;
pub(crate) mod presentation;
pub mod radio_ew;
pub(crate) mod radio_ui;
pub mod uav;

pub use gear_ui::{CustomizeSlotOption, project_weapon_customize_slots};
pub use uav::{AimedLandedUavCallout, AimedLauncherCallout, UavTabletMetrics, uav_tablet_metrics};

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

/// Visual tone for clickable tactical buttons shared by M map and P UAV tablet.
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
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_client_world::player_view::RequestedViewDistance;
use mcrs_minecraft_client_world::screen::Screen;
use mcrs_minecraft_engine_item::Selected;
use mcrs_minecraft_gui_screen::ScreenStack;

/// Matches Java `ArtilleryStrategicCamera.resolveStrategicPitchDeg`: smoothly steepens
/// overhead camera pitch from `58°` (at `<= 72 m`) up to `85°` (at `340 m+`) so zoomed-out
/// map/tablet views stay compact and covered by loaded chunks without horizon void corners.
#[must_use]
pub fn resolve_strategic_pitch_deg(altitude_m: f32) -> f32 {
    if !altitude_m.is_finite() || altitude_m <= 72.0 {
        return 58.0;
    }
    let u = ((altitude_m - 72.0) / 268.0).clamp(0.0, 1.0);
    let smooth = u * u * (3.0 - 2.0 * u);
    58.0 + (85.0 - 58.0) * smooth
}

/// Matches Java `ArtilleryStrategicCamera.computeRequiredStreamRadiusChunks`: computes the
/// chunk radius (+3 chunk safety margin) needed to keep all four strategic viewport corners
/// covered by loaded terrain at the given altitude, pitch, and aspect ratio.
#[must_use]
pub fn compute_required_stream_radius_chunks(altitude_m: f32, pitch_deg: f32, aspect: f32) -> u8 {
    let alt = if altitude_m.is_finite() {
        altitude_m.max(24.0)
    } else {
        64.0
    };
    let pitch_rad = if pitch_deg.is_finite() {
        pitch_deg.clamp(20.0, 89.0).to_radians()
    } else {
        58.0_f32.to_radians()
    };
    let asp = if aspect.is_finite() {
        aspect.clamp(1.0, 2.5)
    } else {
        16.0 / 9.0
    };
    let sin_p = pitch_rad.sin();
    let cos_p = pitch_rad.cos();
    let tan_half_v = (55.0_f32 * 0.5).to_radians().tan();
    let tan_half_h = tan_half_v * asp;
    let top_ray_y = -sin_p + tan_half_v * cos_p;
    let top_ray_z = cos_p + tan_half_v * sin_p;
    let t = alt / (-top_ray_y).max(0.10);
    let horiz_from_cam = t * tan_half_h.hypot(top_ray_z);
    let cam_back = if sin_p > 1e-4 {
        alt * cos_p / sin_p
    } else {
        0.0
    };
    let horiz_from_focus = (t * tan_half_h).hypot(t * top_ray_z - cam_back);
    let worst_horiz_m = horiz_from_cam.max(horiz_from_focus);
    let chunks = (worst_horiz_m / 16.0).ceil() as i32 + 3;
    chunks.clamp(12, 32) as u8
}

use crate::infantry::control::sync_infantry_visuals_and_fx;
use crate::infantry::state::InfantryControlState;
use crate::tactical::artillery::{
    ArtilleryMapState, poll_artillery_controls, register_artillery_camera,
    suppress_foot_input_during_artillery_map,
};
use crate::tactical::gear_ui::{GearPanelKind, GearUiState, poll_gear_ui_controls};
use crate::tactical::physics::{
    BulletFlybyEvent, SecondaryPhysicsState, handle_secondary_physics_events,
    step_secondary_physics,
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
            .is_some_and(|u| u.is_live_feed() || u.tablet_open)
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
    let tactical_modal_open = uav.tablet_open || arty.open;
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
    radio: Res<RadioEwState>,
    gear_ui: Res<GearUiState>,
    inf: Option<Res<InfantryControlState>>,
    mut movement: Option<ResMut<MovementInput>>,
    mut attack: Option<ResMut<AttackInput>>,
) {
    if radio.radio_panel_open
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

/// Pins the player's hotbar `Selected` slot while `WeaponCustomize` (`C`), UAV live feed,
/// UAV tablet (`P`), or Artillery map (`M`) is active so scroll wheel or hotbar keys never switch
/// the held item underneath zoom/map controls, and restores/clears the snapshot when closed.
fn lock_weapon_customize_hotbar(
    gear_ui: Res<GearUiState>,
    uav: Option<Res<UavControlState>>,
    arty: Option<Res<ArtilleryMapState>>,
    mut inf: Option<ResMut<InfantryControlState>>,
    mut selected_q: Query<&mut Selected, With<Player>>,
) {
    let Some(ref mut inf) = inf else {
        return;
    };
    let locked = gear_ui.active_panel == GearPanelKind::WeaponCustomize
        || uav
            .as_deref()
            .is_some_and(|u| u.is_live_feed() || u.tablet_open)
        || arty.as_deref().is_some_and(|a| a.open);
    if locked {
        if let Some(mut sel) = selected_q.iter_mut().next() {
            let saved = *inf.customize_saved_slot.get_or_insert(sel.0);
            sel.set_if_neq(Selected(saved));
        }
    } else if let Some(saved) = inf.customize_saved_slot.take()
        && let Some(mut sel) = selected_q.iter_mut().next()
    {
        sel.set_if_neq(Selected(saved));
    }
}

/// Temporarily expand the streamed world for maps and high live cameras.
/// The persistent graphics setting stays unchanged.
fn sync_strategic_view_distance(
    uav: Res<UavControlState>,
    arty: Res<ArtilleryMapState>,
    win_q: Query<&Window, With<PrimaryWindow>>,
    mut req_vd: Option<ResMut<RequestedViewDistance>>,
    world: Res<crate::protocol_bridge::Sector0ClientWorldState>,
    mut saved_vd: Local<Option<(u8, u8)>>,
    mut peak_range: Local<Option<(u32, u8)>>,
) {
    let Some(ref mut req_vd) = req_vd else {
        return;
    };
    let strategic_alt = if arty.open {
        Some((
            arty.altitude_m,
            if arty.trajectory_view {
                34.0
            } else {
                resolve_strategic_pitch_deg(arty.altitude_m)
            },
        ))
    } else if uav.tablet_open {
        Some((
            uav.tablet_cam_alt_m,
            resolve_strategic_pitch_deg(uav.tablet_cam_alt_m),
        ))
    } else {
        None
    };

    let needed = if let Some((alt, pitch)) = strategic_alt {
        let aspect = win_q
            .iter()
            .next()
            .map(|w| w.width() / w.height().max(1.0))
            .unwrap_or(16.0 / 9.0);
        compute_required_stream_radius_chunks(alt, pitch, aspect).min(32)
    } else if let Some(id) = uav.live_feed_uav_id.filter(|_| uav.qa.active_uav.is_none()) {
        // At the default 0.45 rad downward angle, the centre ray lands
        // ~2.07 heights away. Place it before the fog ramp (62% of range).
        // Step by two chunks and keep the peak for this feed so uneven
        // terrain or a missing sample cannot continually churn the cache.
        let height =
            uav::active_uav_telemetry(&world, &uav).map_or(0.0, |sample| sample.agl_altitude_m);
        let chunks = if height.is_finite() && height > 0. {
            2 * (height / (32.0 * 0.62 * 0.45_f32.tan())).ceil().min(8.) as u8
        } else {
            0
        };
        let peak = peak_range
            .filter(|(prev, _)| *prev == id)
            .map_or(0, |(_, r)| r);
        let needed = peak.max(chunks);
        *peak_range = Some((id, needed));
        needed
    } else {
        *peak_range = None;
        0
    };

    // Only undo a distance we set ourselves. A settings change during
    // a camera session becomes the new base, including distances > 32.
    let base = saved_vd
        .filter(|(_, last)| *last == req_vd.0)
        .map_or(req_vd.0, |(base, _)| base);
    let target = base.max(needed);
    *saved_vd = (target != base).then_some((base, target));
    if req_vd.0 != target {
        req_vd.0 = target;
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
            .add_message::<BulletFlybyEvent>()
            // Claim a dashboard right-click before vehicle optics and a held
            // radio click before other item actions see the same input.
            .add_systems(
                Update,
                poll_radio_ew_controls
                    .after(crate::vehicle::control::reconcile_seat_state)
                    .before(crate::vehicle::control::poll_vehicle_controls),
            )
            .add_systems(
                Update,
                (
                    handle_uav_server_events,
                    poll_uav_controls,
                    poll_artillery_controls,
                    poll_gear_ui_controls,
                    lock_weapon_customize_hotbar,
                    handle_secondary_physics_events,
                    step_secondary_physics,
                    uav::advance_lens,
                    sync_uav_render_fx,
                    radio_ew::radio_crosshair,
                    sync_strategic_view_distance,
                )
                    .chain()
                    .after(sync_infantry_visuals_and_fx)
                    // A consumed Escape/E belongs to the active overlay. The
                    // native pause and inventory handlers run after this set.
                    .before_ignore_deferred(mcrs_minecraft_gui_screen::close_top_screen)
                    .before_ignore_deferred(
                        mcrs_minecraft_client_gui::click_state::InventoryClickSystems,
                    ),
            )
            // Schedule cursor unlock in PostUpdate so it runs strictly AFTER mcrs::input::grab_cursor_on_click.
            .add_systems(
                PostUpdate,
                (sync_tactical_cursor_grab, lock_weapon_customize_hotbar).chain(),
            )
            .init_resource::<uav::FootKeys>()
            .add_systems(FixedPreUpdate, uav::isolate_pilot_keys)
            .add_systems(
                FixedPostUpdate,
                (uav::restore_pilot_keys, lock_weapon_customize_hotbar),
            )
            .add_systems(
                FixedPreUpdate,
                (
                    suppress_foot_input_during_uav,
                    suppress_foot_input_during_artillery_map,
                    suppress_foot_input_during_modals,
                    lock_weapon_customize_hotbar,
                )
                    .chain(),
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

    #[test]
    fn aerial_range_follows_the_live_feed_and_restores_player_setting() {
        use crate::protocol_bridge::Sector0ClientWorldState;
        let mut app = App::new();
        app.init_resource::<UavControlState>()
            .init_resource::<ArtilleryMapState>()
            .init_resource::<Sector0ClientWorldState>()
            .insert_resource(RequestedViewDistance(7))
            .add_systems(Update, sync_strategic_view_distance);
        let (rec, mut tel) = uav::sample_qa_uav_preview("rq20_puma", false, 0.);
        let id = rec.uav_id;
        app.world_mut()
            .resource_mut::<UavControlState>()
            .live_feed_uav_id = Some(id);
        app.world_mut()
            .resource_mut::<Sector0ClientWorldState>()
            .uavs
            .insert(id, rec);
        let tick = |app: &mut App| {
            app.update();
            app.world().resource::<RequestedViewDistance>().0
        };
        let mut sample = |app: &mut App, height: f32| {
            tel.agl_altitude_m = height;
            app.world_mut()
                .resource_mut::<Sector0ClientWorldState>()
                .fpv_telemetry = Some(tel.clone());
            tick(app)
        };
        assert_eq!(tick(&mut app), 7);
        assert_eq!(sample(&mut app, f32::NAN), 7);
        assert_eq!(sample(&mut app, 28.), 7);
        assert_eq!(sample(&mut app, 75.), 16);
        assert_eq!(sample(&mut app, 71.), 16);
        assert_eq!(sample(&mut app, 800.), 16);
        app.world_mut()
            .resource_mut::<Sector0ClientWorldState>()
            .fpv_telemetry = None;
        assert_eq!(tick(&mut app), 16);
        app.world_mut()
            .resource_mut::<UavControlState>()
            .detach_feed();
        assert_eq!(tick(&mut app), 7);
        app.world_mut().resource_mut::<RequestedViewDistance>().0 = 50;
        app.world_mut()
            .resource_mut::<UavControlState>()
            .live_feed_uav_id = Some(id);
        assert_eq!(sample(&mut app, 75.), 50);
        app.world_mut()
            .resource_mut::<UavControlState>()
            .detach_feed();
        assert_eq!(tick(&mut app), 50);
    }

    #[test]
    fn strategic_pitch_steepens_and_stream_radius_covers_viewport() {
        assert!((resolve_strategic_pitch_deg(64.0) - 58.0).abs() < 1e-4);
        let p_185 = resolve_strategic_pitch_deg(185.0);
        assert!(p_185 > 65.0 && p_185 < 75.0);
        assert!((resolve_strategic_pitch_deg(400.0) - 85.0).abs() < 1e-4);

        let r_low = compute_required_stream_radius_chunks(64.0, 58.0, 16.0 / 9.0);
        let r_high = compute_required_stream_radius_chunks(185.0, p_185, 16.0 / 9.0);
        assert!(r_low >= 12);
        assert!(r_high >= r_low && r_high <= 32);
    }

    #[test]
    fn weapon_customize_locks_hotbar_selected_slot_and_restores_on_close() {
        let mut app = App::new();
        app.init_resource::<GearUiState>()
            .init_resource::<InfantryControlState>()
            .add_systems(Update, lock_weapon_customize_hotbar);
        let player = app.world_mut().spawn((Player, Selected(2))).id();

        app.world_mut().resource_mut::<GearUiState>().active_panel =
            GearPanelKind::WeaponCustomize;
        app.update();
        assert_eq!(
            app.world().resource::<InfantryControlState>().customize_saved_slot,
            Some(2)
        );

        // Simulate scroll wheel or stray hotbar input mutating Selected while customize is open.
        app.world_mut().entity_mut(player).insert(Selected(6));
        app.update();
        assert_eq!(app.world().entity(player).get::<Selected>(), Some(&Selected(2)));

        // Closing restores the saved slot and clears the lock so normal switching resumes.
        app.world_mut().resource_mut::<GearUiState>().active_panel = GearPanelKind::None;
        app.update();
        assert_eq!(
            app.world().resource::<InfantryControlState>().customize_saved_slot,
            None
        );
        assert_eq!(app.world().entity(player).get::<Selected>(), Some(&Selected(2)));

        app.world_mut().entity_mut(player).insert(Selected(4));
        app.update();
        assert_eq!(app.world().entity(player).get::<Selected>(), Some(&Selected(4)));
    }
}
