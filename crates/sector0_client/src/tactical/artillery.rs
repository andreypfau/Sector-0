use bevy::camera::CameraUpdateSystems;
use bevy::ecs::system::SystemParam;
use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use glam::DVec3;
use mcrs_minecraft_client::camera::PlayerCamera;
use mcrs_minecraft_client_gui::hud_visibility::HudVisibility;
use mcrs_minecraft_client_world::attack_input::AttackInput;
use mcrs_minecraft_client_world::movement_input::MovementInput;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_client_world::screen::Screen;
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_gui_screen::ScreenStack;
use mcrs_minecraft_network::client::ClientConnection;
use mcrs_minecraft_render::CameraOrigin;
use sector0_protocol::ClientMessage;
use sector0_protocol::messages::{
    DeployToggleMsg, IndirectAimRequestMsg, IndirectFireOrderMsg, IndirectSolutionMsg,
    LaserSpotBlip, ManualQuadrantInputMsg, MapBlip, MapTileRequestEntry, MapTilesRequestMsg,
    SpotTargetRequestMsg, StrategicViewCenterMsg, TacticalMapSnapshotMsg,
};

use crate::audio::PlaySoundRequest;
use crate::infantry::control::apply_infantry_camera_effects;
use crate::infantry::state::InfantryControlState;
use crate::protocol_bridge::{
    DecodedSatTile, Sector0ClientWorldState, send_sector0_client_message,
};
use crate::tactical::cursor_to_ground_plane;
use crate::tactical::gear_ui::GearUiState;
use crate::tactical::radio_ew::RadioEwState;
use crate::tactical::uav::{UavControlState, override_uav_camera};
use crate::vehicle::camera::{dir_to_mc_yaw_pitch, mc_orientation, override_vehicle_camera};
use crate::vehicle::catalog::VehicleSpecCatalog;
use crate::vehicle::control::{VehicleControlState, mc_look_dir};

#[derive(SystemParam)]
pub struct ArtilleryUiGuard<'w> {
    screens: Option<Res<'w, ScreenStack>>,
    screen_state: Option<Res<'w, Screen>>,
    vehicle_ctrl: Res<'w, VehicleControlState>,
    catalog: Res<'w, VehicleSpecCatalog>,
    uav: Res<'w, UavControlState>,
    radio: Res<'w, RadioEwState>,
    gear_ui: Res<'w, GearUiState>,
    inf: Res<'w, InfantryControlState>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArtilleryTheme {
    NatoSuo,
    RuAsuno,
}

impl ArtilleryTheme {
    #[must_use]
    pub fn for_spec(spec_id: &str) -> Self {
        if spec_id.contains("msta")
            || spec_id.contains("grad")
            || spec_id.contains("t90")
            || spec_id.contains("bmp")
            || spec_id.contains("ural")
        {
            Self::RuAsuno
        } else {
            Self::NatoSuo
        }
    }

    #[must_use]
    pub fn accent_rgba(self) -> [f32; 4] {
        match self {
            Self::NatoSuo => [0.22, 0.92, 0.96, 0.95],
            Self::RuAsuno => [0.96, 0.72, 0.18, 0.95],
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::NatoSuo => "NATO SUO",
            Self::RuAsuno => "RU ASUNO",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct QaArtilleryPreview {
    pub solution: Option<IndirectSolutionMsg>,
    pub snapshot: Option<TacticalMapSnapshotMsg>,
    pub sample_tile: Option<DecodedSatTile>,
}

#[derive(Resource, Debug)]
pub struct ArtilleryMapState {
    pub open: bool,
    pub deployed: bool,
    /// Strategic camera center in world coordinates `(x, z)`.
    pub center_x: f64,
    pub center_z: f64,
    pub altitude_m: f32,
    /// Cursor aim target `(x, y, z)`.
    pub target_world: [f64; 3],
    /// Optional secondary endpoint for MLRS Creeping Line (`mode == 3`).
    pub target_b: Option<[f64; 3]>,
    /// Multi-target pins for MLRS Multi-Target (`mode == 4`, up to 6).
    pub extra_targets: Vec<[f64; 3]>,
    /// `false` = top-down Strategic (84°), `true` = oblique Trajectory (35°) preview (`G`).
    pub trajectory_view: bool,
    pub last_rmb_cursor: Option<Vec2>,
    /// `0=SpgPoint, 1=SpgMrsi, 2=MlrsArea, 3=MlrsCreepingLine, 4=MlrsMultiTarget`.
    pub fire_mode: u8,
    /// `0=Low, 1=High`.
    pub arc: u8,
    /// `0..=7` or `0xFF` = Auto.
    pub charge_index: u8,
    pub mrsi_rounds: u8,
    pub salvo_count: u8,
    pub zone_radius_m: f32,
    pub aim_throttle_s: f32,
    pub tile_req_throttle_s: f32,
    pub last_center_sent: Option<(i32, i32)>,
    pub qa: QaArtilleryPreview,
}

impl Default for ArtilleryMapState {
    fn default() -> Self {
        Self {
            open: false,
            deployed: false,
            center_x: 0.0,
            center_z: 0.0,
            altitude_m: 180.0,
            target_world: [0.0, -60.0, -80.0],
            target_b: None,
            extra_targets: Vec::new(),
            trajectory_view: false,
            last_rmb_cursor: None,
            fire_mode: 0,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 3,
            salvo_count: 6,
            zone_radius_m: 28.0,
            aim_throttle_s: 0.0,
            tile_req_throttle_s: 0.0,
            last_center_sent: None,
            qa: QaArtilleryPreview::default(),
        }
    }
}

/// Computes visible 64-block satellite tile coordinates around `(center_x, center_z)` (capped at 16).
#[must_use]
pub fn visible_sat_tile_coords(center_x: f64, center_z: f64, radius_tiles: i32) -> Vec<(i32, i32)> {
    let cx = (center_x / 64.0).floor() as i32;
    let cz = (center_z / 64.0).floor() as i32;
    let r = radius_tiles.clamp(0, 2);
    let mut out = Vec::with_capacity(((2 * r + 1) * (2 * r + 1)) as usize);
    for dz in -r..=r {
        for dx in -r..=r {
            if out.len() >= 16 {
                return out;
            }
            out.push((cx + dx, cz + dz));
        }
    }
    out
}

/// Generates a deterministic QA artillery tactical map preview (solution + strict anti-radar blips + synthetic sat tile).
#[must_use]
pub fn sample_qa_artillery_preview() -> QaArtilleryPreview {
    let side = 16usize;
    let mut rgb = Vec::with_capacity(side * side);
    let mut top_y = Vec::with_capacity(side * side);
    let mut surface_flags = Vec::with_capacity(side * side);
    for z in 0..side {
        for x in 0..side {
            let road = x == 7 || x == 8 || z == 8;
            let water = x >= 12 && z <= 5;
            if water {
                rgb.push([28, 72, 118]);
                surface_flags.push(1);
            } else if road {
                rgb.push([84, 82, 78]);
                surface_flags.push(4);
            } else {
                let shade = ((x * 5 + z * 7) % 18) as u8;
                rgb.push([48 + shade, 82 + shade, 42 + shade]);
                surface_flags.push(2);
            }
            top_y.push(-60);
        }
    }
    QaArtilleryPreview {
        solution: Some(IndirectSolutionMsg {
            vehicle_id: 1,
            feasible: true,
            reject_reason: 0,
            resolved_charge: 4,
            target_yaw_rad: 0.14,
            target_pitch_rad: 0.62,
            flight_time_s: 14.8,
            apex_y: 218.0,
            disp_long_m: 18.5,
            disp_lat_m: 9.2,
            aim_bloom: 0.12,
            obstacle_hit: None,
            mrsi_schedule: vec![],
            salvo_first_impact_s: 14.8,
            salvo_last_impact_s: 19.2,
        }),
        snapshot: Some(TacticalMapSnapshotMsg {
            server_tick: 1200,
            blips: vec![
                MapBlip {
                    id: 1,
                    team: 1,      // TEAM_FRIENDLY
                    unit_kind: 1, // SPG friendly
                    pos: [0.0, -60.0, 8.0],
                    yaw_rad: 0.0,
                    remaining_s: 30.0,
                },
                MapBlip {
                    id: 2,
                    team: 2,      // TEAM_ENEMY
                    unit_kind: 0, // MBT spotted hostile
                    pos: [12.0, -60.0, -76.0],
                    yaw_rad: 1.4,
                    remaining_s: 18.0,
                },
                MapBlip {
                    id: 3,
                    team: 2,      // TEAM_ENEMY
                    unit_kind: 6, // EW Jammer
                    pos: [-36.0, -60.0, -52.0],
                    yaw_rad: 0.0,
                    remaining_s: 24.0,
                },
            ],
            laser_spots: vec![LaserSpotBlip {
                spotter_id: 4,
                pos: [12.0, -60.0, -76.0],
                remaining_s: 12.0,
            }],
        }),
        sample_tile: Some(DecodedSatTile {
            tile_x: 0,
            tile_z: -1,
            revision: 1,
            step_blocks: 4,
            side_cells: side as u8,
            rgb,
            top_y,
            surface_flags,
        }),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn poll_artillery_controls(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut wheel: MessageReader<MouseWheel>,
    window_q: Query<&Window, With<PrimaryWindow>>,
    guard: ArtilleryUiGuard,
    world_state: Res<Sector0ClientWorldState>,
    player_q: Query<&PhysicsTransform, With<Player>>,
    mut connections: Query<&mut ClientConnection>,
    mut arty: ResMut<ArtilleryMapState>,
    mut hud_vis: Option<ResMut<HudVisibility>>,
    mut hid_crosshair: Local<bool>,
    mut sound_requests: MessageWriter<PlaySoundRequest>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.25);
    let wheel_y: f32 = wheel.read().map(|e| e.y).sum();

    // Keep deployed state synchronized with live vehicle state.
    if let Some(vid) = guard.vehicle_ctrl.seated_vehicle_id
        && let Some(rec) = world_state.vehicles.get(&vid)
    {
        arty.deployed = rec.deploy_progress > 0.5;
    }
    if arty.open {
        if let Some(vis) = hud_vis.as_mut() {
            vis.set_if_neq(HudVisibility::Hidden);
        }
        *hid_crosshair = true;
    } else if *hid_crosshair {
        if !guard.vehicle_ctrl.is_seated()
            && !guard.uav.is_live_feed()
            && let Some(vis) = hud_vis.as_mut()
        {
            vis.set_if_neq(HudVisibility::Shown);
        }
        *hid_crosshair = false;
    }
    let screen_open = guard.screens.as_ref().is_some_and(|s| !s.is_empty())
        || guard
            .screen_state
            .as_deref()
            .is_some_and(|s| *s != Screen::None);
    if screen_open
        || guard.uav.is_live_feed()
        || guard.uav.tablet_open
        || guard.uav.launcher_panel_open
        || guard.radio.radio_panel_open
        || guard.radio.ew_panel_open
        || guard.gear_ui.is_open()
        || guard.inf.med_inspect_open
    {
        return;
    }

    let seated_vid = guard.vehicle_ctrl.seated_vehicle_id;
    let is_indirect_vehicle = seated_vid
        .and_then(|vid| world_state.vehicles.get(&vid))
        .and_then(|rec| guard.catalog.get(&rec.spec_id))
        .is_some_and(|s| s.indirect_fire.is_some());

    // Spot target (`X`) works both on foot and inside a vehicle.
    if keys.just_pressed(KeyCode::KeyX)
        && let Some(mut conn) = connections.iter_mut().next()
        && let Some(ptf) = player_q.iter().next()
    {
        let dir = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch());
        let _ = send_sector0_client_message(
            &mut conn,
            &ClientMessage::SpotTargetRequest(SpotTargetRequestMsg {
                eye_pos: [
                    ptf.translation.x,
                    ptf.translation.y + 1.62,
                    ptf.translation.z,
                ],
                look_dir: [dir.x, dir.y, dir.z],
                flags: 0,
            }),
        );
    }

    // Deploy toggle (`N`) & Pod Reload (`O`) when seated in an artillery/MLRS vehicle.
    if let (Some(vid), Some(mut conn)) = (seated_vid, connections.iter_mut().next()) {
        if keys.just_pressed(KeyCode::KeyN) {
            arty.deployed = !arty.deployed;
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::DeployToggle(DeployToggleMsg {
                    vehicle_id: vid,
                    deploy: arty.deployed,
                }),
            );
            sound_requests.write(PlaySoundRequest {
                relative_path: "artillery/spade_hydraulics.ogg".to_owned(),
            });
        }
        if keys.just_pressed(KeyCode::KeyO) {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
                    vehicle_id: vid,
                    action: 2,
                }),
            );
            sound_requests.write(PlaySoundRequest {
                relative_path: "mlrs/crane_reload.ogg".to_owned(),
            });
        }
    }

    // Toggle Artillery Tactical Map (`M`).
    if keys.just_pressed(KeyCode::KeyM) {
        arty.open = !arty.open;
        if arty.open {
            if let Some(vid) = seated_vid
                && let Some(rec) = world_state.vehicles.get(&vid)
            {
                arty.center_x = rec.pos[0];
                arty.center_z = rec.pos[2] - 80.0;
                arty.target_world = [arty.center_x, rec.pos[1], arty.center_z];
            } else if let Some(ptf) = player_q.iter().next() {
                arty.center_x = ptf.translation.x;
                arty.center_z = ptf.translation.z - 80.0;
                arty.target_world = [arty.center_x, ptf.translation.y, arty.center_z];
            }
        } else if let Some(mut conn) = connections.iter_mut().next() {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::StrategicViewCenter(StrategicViewCenterMsg {
                    active: false,
                    chunk_x: 0,
                    chunk_z: 0,
                    radius: 0,
                }),
            );
            arty.last_center_sent = None;
        }
        return;
    }

    if !arty.open {
        arty.last_rmb_cursor = None;
        // Direct manual quadrant elevation/azimuth input (Arrow keys ONLY when seated in indirect-fire artillery).
        if is_indirect_vehicle
            && let (Some(vid), Some(mut conn)) = (seated_vid, connections.iter_mut().next())
        {
            let az_step = (if keys.pressed(KeyCode::ArrowRight) {
                1.0
            } else if keys.pressed(KeyCode::ArrowLeft) {
                -1.0
            } else {
                0.0
            }) * 0.25
                * dt;
            let el_step = (if keys.pressed(KeyCode::ArrowUp) {
                1.0
            } else if keys.pressed(KeyCode::ArrowDown) {
                -1.0
            } else {
                0.0
            }) * 0.25
                * dt;
            if az_step.abs() > 1e-5 || el_step.abs() > 1e-5 {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::ManualQuadrantInput(ManualQuadrantInputMsg {
                        vehicle_id: vid,
                        charge_index: arty.charge_index,
                        arc: arty.arc,
                        salvo_count: arty.salvo_count,
                        azimuth_delta_rad: az_step,
                        elevation_delta_rad: el_step,
                    }),
                );
            }
        }
        return;
    }

    if keys.just_pressed(KeyCode::Escape) {
        arty.open = false;
        arty.trajectory_view = false;
        arty.last_rmb_cursor = None;
        if let Some(mut conn) = connections.iter_mut().next() {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::StrategicViewCenter(StrategicViewCenterMsg {
                    active: false,
                    chunk_x: 0,
                    chunk_z: 0,
                    radius: 0,
                }),
            );
        }
        arty.last_center_sent = None;
        return;
    }

    // Pan strategic map (`WASD` / arrows / `RMB` drag) and zoom altitude (scroll / `=` / `-`).
    let pan_speed = f64::from(arty.altitude_m) * 0.65 * f64::from(dt);
    if keys.pressed(KeyCode::KeyW) || keys.pressed(KeyCode::ArrowUp) {
        arty.center_z -= pan_speed;
    }
    if keys.pressed(KeyCode::KeyS) || keys.pressed(KeyCode::ArrowDown) {
        arty.center_z += pan_speed;
    }
    if keys.pressed(KeyCode::KeyA) || keys.pressed(KeyCode::ArrowLeft) {
        arty.center_x -= pan_speed;
    }
    if keys.pressed(KeyCode::KeyD) || keys.pressed(KeyCode::ArrowRight) {
        arty.center_x += pan_speed;
    }
    if wheel_y.abs() > 0.01 {
        arty.altitude_m = (arty.altitude_m - wheel_y * 18.0).clamp(80.0, 560.0);
    }
    if keys.pressed(KeyCode::Equal) {
        arty.altitude_m = (arty.altitude_m - 120.0 * dt).clamp(80.0, 560.0);
    }
    if keys.pressed(KeyCode::Minus) {
        arty.altitude_m = (arty.altitude_m + 120.0 * dt).clamp(80.0, 560.0);
    }

    // Cursor raycast to ground plane & RMB pan drag.
    let mut cursor_hit: Option<[f64; 3]> = None;
    if let Some(win) = window_q.iter().next()
        && let Some(cpos) = win.cursor_position()
    {
        if buttons.pressed(MouseButton::Right) {
            if let Some(prev) = arty.last_rmb_cursor {
                let d = cpos - prev;
                let world_per_px =
                    f64::from(arty.altitude_m) * 1.15 / f64::from(win.height().max(1.0));
                arty.center_x -= f64::from(d.x) * world_per_px;
                arty.center_z -= f64::from(d.y) * world_per_px;
            }
            arty.last_rmb_cursor = Some(cpos);
        } else {
            arty.last_rmb_cursor = None;
        }
        let cam_pos = DVec3::new(
            arty.center_x,
            arty.target_world[1] + f64::from(arty.altitude_m),
            arty.center_z + 18.0,
        );
        let cam_rot = mc_orientation(180.0, 84.0, 0.0);
        if !arty.trajectory_view {
            cursor_hit = cursor_to_ground_plane(
                cpos,
                Vec2::new(win.width(), win.height()),
                cam_pos,
                cam_rot,
                52.0_f32.to_radians(),
                arty.target_world[1],
            );
        }
    } else {
        arty.last_rmb_cursor = None;
    }

    if let Some(hit) = cursor_hit {
        arty.target_world[0] = hit[0];
        arty.target_world[2] = hit[2];
        // Sample decoded tactical map tile elevation (`top_y`) when available instead of flat Y.
        let bx = hit[0].floor() as i32;
        let bz = hit[2].floor() as i32;
        let cx = bx.div_euclid(16);
        let cz = bz.div_euclid(16);
        if let Some(tile) = world_state.map_tiles.get(&(cx, cz)) {
            let lx = (bx - cx * 16).clamp(0, 15) as usize;
            let lz = (bz - cz * 16).clamp(0, 15) as usize;
            let idx = lz * 16 + lx;
            if let Some(&ty) = tile.top_y.get(idx) {
                arty.target_world[1] = f64::from(ty) + 1.0;
            }
        }
    } else {
        arty.target_world[0] = arty.center_x;
        arty.target_world[2] = arty.center_z;
    }

    // Charge (`Y`), Arc (`J`), Fire Mode (`Tab`), Trajectory View (`G`).
    if keys.just_pressed(KeyCode::KeyY) {
        arty.charge_index = if arty.charge_index == 0xFF {
            0
        } else if arty.charge_index >= 7 {
            0xFF
        } else {
            arty.charge_index + 1
        };
    }
    if keys.just_pressed(KeyCode::KeyJ) {
        arty.arc ^= 1;
    }
    if keys.just_pressed(KeyCode::Tab) {
        arty.fire_mode = (arty.fire_mode + 1) % 5;
    }
    if keys.just_pressed(KeyCode::KeyG) {
        arty.trajectory_view = !arty.trajectory_view;
    }

    let Some(mut conn) = connections.iter_mut().next() else {
        return;
    };

    // Cancel Fire Mission (`Backspace`) + clear multi-target / creeping pins.
    if keys.just_pressed(KeyCode::Backspace) {
        arty.target_b = None;
        arty.extra_targets.clear();
        if let Some(vid) = seated_vid {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
                    vehicle_id: vid,
                    action: 1, // Cancel
                }),
            );
        }
    }

    // LMB pin / Fire Mission (`Space`, `Enter`, or `LMB`).
    let lmb_click = buttons.just_pressed(MouseButton::Left) && cursor_hit.is_some();
    if lmb_click && arty.fire_mode == 3 {
        arty.target_b = Some(arty.target_world);
    } else if lmb_click && arty.fire_mode == 4 {
        if arty.extra_targets.len() < 6 {
            let tgt = arty.target_world;
            arty.extra_targets.push(tgt);
        }
    } else if (keys.just_pressed(KeyCode::Space) || keys.just_pressed(KeyCode::Enter) || lmb_click)
        && let Some(vid) = seated_vid
    {
        let _ = send_sector0_client_message(
            &mut conn,
            &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
                vehicle_id: vid,
                action: 0,
            }),
        );
    }

    // 10 Hz `IndirectAimRequest` cursor sync.
    arty.aim_throttle_s += dt;
    if arty.aim_throttle_s >= 0.10
        && let Some(vid) = seated_vid
    {
        arty.aim_throttle_s = 0.0;
        let _ = send_sector0_client_message(
            &mut conn,
            &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
                vehicle_id: vid,
                mode: arty.fire_mode,
                arc: arty.arc,
                charge_index: arty.charge_index,
                mrsi_rounds: arty.mrsi_rounds,
                salvo_count: arty.salvo_count,
                zone_radius_m: arty.zone_radius_m,
                target_a: arty.target_world,
                target_b: arty.target_b,
                extra_targets: arty.extra_targets.clone(),
            }),
        );
    }

    // Request visible satellite tiles + strategic chunk view center every 0.5 s.
    arty.tile_req_throttle_s += dt;
    if arty.tile_req_throttle_s >= 0.50 {
        arty.tile_req_throttle_s = 0.0;
        let cx = (arty.center_x / 16.0).floor() as i32;
        let cz = (arty.center_z / 16.0).floor() as i32;
        if arty.last_center_sent != Some((cx, cz)) {
            arty.last_center_sent = Some((cx, cz));
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::StrategicViewCenter(StrategicViewCenterMsg {
                    active: true,
                    chunk_x: cx,
                    chunk_z: cz,
                    radius: 4,
                }),
            );
        }
        let coords = visible_sat_tile_coords(arty.center_x, arty.center_z, 1);
        let reqs: Vec<MapTileRequestEntry> = coords
            .into_iter()
            .map(|(tx, tz)| MapTileRequestEntry {
                tile_x: tx,
                tile_z: tz,
                known_revision: world_state
                    .map_tiles
                    .get(&(tx, tz))
                    .map(|t| t.revision)
                    .unwrap_or(0),
            })
            .collect();
        if !reqs.is_empty() {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::MapTilesRequest(MapTilesRequestMsg { tiles: reqs }),
            );
        }
    }
}

pub fn suppress_foot_input_during_artillery_map(
    arty: Res<ArtilleryMapState>,
    mut movement: Option<ResMut<MovementInput>>,
    mut attack: Option<ResMut<AttackInput>>,
) {
    if arty.open {
        if let Some(m) = movement.as_mut() {
            m.set_if_neq(MovementInput::EMPTY);
        }
        if let Some(a) = attack.as_mut() {
            a.down = false;
            a.presses = 0;
        }
    }
}

/// Top-down 3D strategic artillery camera (`84°`) or oblique Trajectory view (`35°` on `G`).
pub fn override_artillery_strategic_camera(
    arty: Res<ArtilleryMapState>,
    uav: Res<UavControlState>,
    world_state: Res<Sector0ClientWorldState>,
    vehicle_ctrl: Res<VehicleControlState>,
    mut origin_res: Option<ResMut<CameraOrigin>>,
    mut cam_q: Query<(&mut Transform, &mut GlobalTransform, &mut Projection), With<PlayerCamera>>,
) {
    if !arty.open || uav.is_live_feed() {
        return;
    }
    let Some((mut tf, mut gtf, mut proj)) = cam_q.iter_mut().next() else {
        return;
    };
    let (cam_pos, cam_rot) = if arty.trajectory_view {
        let tgt = DVec3::from_array(arty.target_world);
        let gun = vehicle_ctrl
            .seated_vehicle_id
            .and_then(|vid| world_state.vehicles.get(&vid))
            .map(|r| DVec3::from_array(r.pos))
            .unwrap_or(tgt + DVec3::new(0.0, 0.0, 120.0));
        let mid = (gun + tgt) * 0.5;
        let to_tgt = (tgt - gun).as_vec3();
        let side = Vec3::new(-to_tgt.z, 0.0, to_tgt.x).normalize_or_zero();
        let side = if side.length_squared() > 0.1 {
            side
        } else {
            Vec3::X
        };
        let span = to_tgt.length().clamp(80.0, 380.0);
        let pos = mid
            + DVec3::new(
                f64::from(side.x * span * 0.65),
                f64::from(span * 0.45),
                f64::from(side.z * span * 0.65),
            );
        let look = glam::Vec3::new(
            (mid.x - pos.x) as f32,
            (mid.y - pos.y) as f32,
            (mid.z - pos.z) as f32,
        )
        .normalize_or_zero();
        let (yaw, pitch) = dir_to_mc_yaw_pitch(look);
        (pos, mc_orientation(yaw, pitch.clamp(-10.0, 75.0), 0.0))
    } else {
        (
            DVec3::new(
                arty.center_x,
                arty.target_world[1] + f64::from(arty.altitude_m),
                arty.center_z + 18.0,
            ),
            mc_orientation(180.0, 84.0, 0.0),
        )
    };
    let origin = CameraOrigin::of(bevy::math::DVec3::new(cam_pos.x, cam_pos.y, cam_pos.z));
    if let Some(ref mut o) = origin_res {
        o.set_if_neq(origin);
    }
    tf.translation = Vec3::new(origin.offset.x, origin.offset.y, origin.offset.z);
    tf.rotation = cam_rot;
    if let Projection::Perspective(ref mut perspective) = *proj {
        perspective.fov = 52.0_f32.to_radians();
    }
    *gtf = GlobalTransform::from(*tf);
}

pub fn register_artillery_camera(app: &mut App) {
    app.add_systems(
        PostUpdate,
        override_artillery_strategic_camera
            .after(override_vehicle_camera)
            .after(apply_infantry_camera_effects)
            .after(override_uav_camera)
            .before(CameraUpdateSystems),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_sat_tile_coords_returns_bounded_grid() {
        let coords = visible_sat_tile_coords(128.0, -64.0, 1);
        assert_eq!(coords.len(), 9);
        assert!(coords.contains(&(2, -1)));
        let large = visible_sat_tile_coords(0.0, 0.0, 5);
        assert!(large.len() <= 16);
    }

    #[test]
    fn theme_selects_nato_and_ru_correctly() {
        assert_eq!(
            ArtilleryTheme::for_spec("m109a7_paladin"),
            ArtilleryTheme::NatoSuo
        );
        assert_eq!(
            ArtilleryTheme::for_spec("2s19m2_msta_s"),
            ArtilleryTheme::RuAsuno
        );
        assert_eq!(
            ArtilleryTheme::for_spec("bm21_grad"),
            ArtilleryTheme::RuAsuno
        );
    }
}
