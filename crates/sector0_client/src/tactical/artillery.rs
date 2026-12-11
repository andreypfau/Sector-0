use bevy::camera::CameraUpdateSystems;
use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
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
    LaserSpotBlip, MapBlip, MapTileRequestEntry, MapTilesRequestMsg, SpotTargetRequestMsg,
    StrategicViewCenterMsg, TacticalMapSnapshotMsg,
};

use crate::audio::PlaySoundRequest;
use crate::infantry::control::apply_infantry_camera_effects;
use crate::protocol_bridge::{
    DecodedSatTile, Sector0ClientWorldState, send_sector0_client_message,
};
use crate::tactical::uav::{UavControlState, override_uav_camera};
use crate::vehicle::camera::{mc_orientation, override_vehicle_camera};
use crate::vehicle::control::{VehicleControlState, mc_look_dir};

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
    /// `0=SpgPoint, 1=SpgMrsi, 2=MlrsArea, 3=MlrsCreepingLine`.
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
    mut wheel: MessageReader<MouseWheel>,
    screens: Option<Res<ScreenStack>>,
    screen_state: Option<Res<Screen>>,
    world_state: Res<Sector0ClientWorldState>,
    vehicle_ctrl: Res<VehicleControlState>,
    uav: Res<UavControlState>,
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
    if let Some(vid) = vehicle_ctrl.seated_vehicle_id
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
        if !vehicle_ctrl.is_seated()
            && !uav.is_live_feed()
            && let Some(vis) = hud_vis.as_mut()
        {
            vis.set_if_neq(HudVisibility::Shown);
        }
        *hid_crosshair = false;
    }
    let screen_open = screens.as_ref().is_some_and(|s| !s.is_empty())
        || screen_state.as_deref().is_some_and(|s| *s != Screen::None);
    if screen_open || uav.is_live_feed() || uav.tablet_open {
        return;
    }

    let seated_vid = vehicle_ctrl.seated_vehicle_id;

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
        return;
    }

    if keys.just_pressed(KeyCode::Escape) {
        arty.open = false;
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

    // Pan strategic map (`WASD` / arrows) and zoom altitude (scroll / `=` / `-`).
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
    arty.target_world[0] = arty.center_x;
    arty.target_world[2] = arty.center_z;

    // Charge (`Y`), Arc (`J`), Fire Mode (`Tab`).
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
        arty.fire_mode = (arty.fire_mode + 1) % 4;
    }

    let Some(mut conn) = connections.iter_mut().next() else {
        return;
    };

    // Execute Fire Mission (`Space` or `Enter`).
    if (keys.just_pressed(KeyCode::Space) || keys.just_pressed(KeyCode::Enter))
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
                target_b: None,
                extra_targets: vec![],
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

/// Top-down 3D strategic artillery camera when `ArtilleryMapState::open` (and not in live UAV feed).
pub fn override_artillery_strategic_camera(
    arty: Res<ArtilleryMapState>,
    uav: Res<UavControlState>,
    mut origin_res: Option<ResMut<CameraOrigin>>,
    mut cam_q: Query<(&mut Transform, &mut GlobalTransform, &mut Projection), With<PlayerCamera>>,
) {
    if !arty.open || uav.is_live_feed() {
        return;
    }
    let Some((mut tf, mut gtf, mut proj)) = cam_q.iter_mut().next() else {
        return;
    };
    let cam_pos = DVec3::new(
        arty.center_x,
        arty.target_world[1] + f64::from(arty.altitude_m),
        arty.center_z + 18.0,
    );
    let origin = CameraOrigin::of(bevy::math::DVec3::new(cam_pos.x, cam_pos.y, cam_pos.z));
    if let Some(ref mut o) = origin_res {
        o.set_if_neq(origin);
    }
    tf.translation = Vec3::new(origin.offset.x, origin.offset.y, origin.offset.z);
    tf.rotation = mc_orientation(180.0, 84.0, 0.0);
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
