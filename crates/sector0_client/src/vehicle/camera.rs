use bevy::camera::CameraUpdateSystems;
use bevy::prelude::*;
use glam::{DVec3, Quat, Vec3};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_client::camera::{FovOptions, PlayerCamera};
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::player::{Player, look_direction};
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_entity_visual::CameraMode;
use mcrs_minecraft_render::CameraOrigin;
use sector0_data::vehicle::{SeatRole, VehicleSpec};

use crate::protocol_bridge::{ClientVehicleRecord, Sector0ClientWorldState, monotonic_now_ns};
use crate::vehicle::catalog::{
    VehicleSpecCatalog, find_optic_for_seat, find_seat, is_independent_panoramic_optic,
};
use crate::vehicle::control::{
    MAX_GUNNER_LEAD_PITCH_DEG, MAX_GUNNER_LEAD_YAW_DEG, VehicleCameraMode, VehicleControlState,
    mc_look_dir, raycast_solid_voxels, vehicle_hull_quat,
};

const CAMERA_WALL_PULLBACK_M: f32 = 0.28;

/// Converts a unit world-space direction into Minecraft `(yaw_deg, pitch_deg)` matching
/// `mcrs_minecraft_client_world::player::look_direction`.
#[must_use]
pub fn dir_to_mc_yaw_pitch(dir: Vec3) -> (f32, f32) {
    let d = dir.normalize_or_zero();
    if d.length_squared() < 1e-6 {
        return (0.0, 0.0);
    }
    let yaw_deg = (-d.x).atan2(d.z).to_degrees();
    let pitch_deg = (-d.y.clamp(-1.0, 1.0)).asin().to_degrees();
    (yaw_deg, pitch_deg)
}

#[must_use]
pub fn mc_orientation(yaw_deg: f32, pitch_deg: f32, roll_rad: f32) -> bevy::math::Quat {
    let base = Transform::IDENTITY
        .looking_to(
            look_direction(yaw_deg, pitch_deg),
            look_direction(yaw_deg, pitch_deg - 90.0),
        )
        .rotation;
    if roll_rad.abs() > 1e-5 {
        base * bevy::math::Quat::from_rotation_z(roll_rad)
    } else {
        base
    }
}

#[must_use]
pub fn wrap_deg_180(deg: f32) -> f32 {
    let mut d = (deg + 180.0).rem_euclid(360.0) - 180.0;
    if d < -180.0 {
        d += 360.0;
    }
    d
}

/// Computes live world-space boresight direction and world-space optic origin for a vehicle seat.
#[must_use]
pub fn vehicle_boresight_pose(
    rec: &ClientVehicleRecord,
    spec: Option<&VehicleSpec>,
    seat_id: &str,
    hunter_killer_active: bool,
) -> (DVec3, Vec3, bool) {
    let fallback_pivot = spec
        .and_then(|s| {
            let u = if s.units_per_meter.is_finite() && s.units_per_meter > 0.0 {
                s.units_per_meter
            } else {
                16.0
            };
            s.modules
                .iter()
                .find(|m| m.id == "turret_drive" && m.parent_bone == s.turret.yaw_bone)
                .map(|td| Vec3::new(-td.center[0] / u, td.center[1] / u, td.center[2] / u))
        })
        .unwrap_or(Vec3::new(0.0, 1.45, -0.1875));
    vehicle_boresight_pose_with_pivot(
        rec,
        spec,
        seat_id,
        hunter_killer_active,
        fallback_pivot,
    )
}

/// Computes live world-space boresight pose using the vehicle's real `.geo.json` turret yaw pivot.
#[must_use]
pub fn vehicle_boresight_pose_with_pivot(
    rec: &ClientVehicleRecord,
    spec: Option<&VehicleSpec>,
    seat_id: &str,
    hunter_killer_active: bool,
    turret_pivot_local: Vec3,
) -> (DVec3, Vec3, bool) {
    let hull_pos = DVec3::from_array(rec.smooth_pos());
    let hull_rot = vehicle_hull_quat(rec);
    let u = spec
        .map(|s| s.units_per_meter)
        .filter(|u| u.is_finite() && *u > 0.0)
        .unwrap_or(16.0);

    let seat_role = spec
        .and_then(|s| find_seat(s, seat_id))
        .map(|s| s.role)
        .unwrap_or(SeatRole::DriverMain);

    let is_rcws = seat_role == SeatRole::RcwsMg && !hunter_killer_active;
    let is_commander = seat_role == SeatRole::CommanderSight || hunter_killer_active;

    let turret_yaw = rec.smooth_turret_yaw_rad();
    let turret_pitch = rec.smooth_turret_pitch_rad();
    // World-space right-handed turret rotation matching `sector0_vehicle_physics::turret`.
    let turret_rel_rot = Quat::from_rotation_y(turret_yaw);
    let turret_rot = hull_rot * turret_rel_rot;
    let gun_rot = turret_rot * Quat::from_rotation_x(turret_pitch);

    if let Some(optic) = spec.and_then(|s| find_optic_for_seat(s, seat_id, hunter_killer_active)) {
        let local_m = Vec3::new(-optic.pos[0] / u, optic.pos[1] / u, optic.pos[2] / u);
        let hull_mounted = optic.parent_bone == "hull" || optic.parent_bone == "cab";
        let posed_local = if hull_mounted {
            local_m
        } else {
            turret_pivot_local + turret_rel_rot * (local_m - turret_pivot_local)
        };
        let pos = hull_pos + (hull_rot * posed_local).as_dvec3();
        if is_independent_panoramic_optic(optic) {
            return (pos, gun_rot * Vec3::NEG_Z, false);
        }
        if is_commander {
            return (pos, turret_rot * Vec3::NEG_Z, false);
        }
        if is_rcws {
            let rcws_rot = turret_rot
                * Quat::from_rotation_y(rec.smooth_rcws_yaw_rad())
                * Quat::from_rotation_x(rec.smooth_rcws_pitch_rad());
            return (pos, rcws_rot * Vec3::NEG_Z, true);
        }
        return (pos, gun_rot * Vec3::NEG_Z, true);
    }

    let fallback_local = Vec3::new(0.0, 2.35, -0.4);
    let posed_local = turret_pivot_local + turret_rel_rot * (fallback_local - turret_pivot_local);
    let pos = hull_pos + (hull_rot * posed_local).as_dvec3();
    let dir = if is_rcws {
        (turret_rot
            * Quat::from_rotation_y(rec.smooth_rcws_yaw_rad())
            * Quat::from_rotation_x(rec.smooth_rcws_pitch_rad()))
            * Vec3::NEG_Z
    } else {
        gun_rot * Vec3::NEG_Z
    };
    (pos, dir, !is_commander)
}

/// Computes deterministic procedural camera shake offsets `(yaw_deg, pitch_deg, roll_rad)` from trauma.
#[must_use]
pub fn evaluate_camera_shake(trauma: f32, time_s: f32) -> (f32, f32, f32) {
    let t = trauma.clamp(0.0, 1.0);
    let amp = t * t;
    if amp < 1e-4 {
        return (0.0, 0.0, 0.0);
    }
    let yaw = ((time_s * 37.3).sin() * 0.6 + (time_s * 73.1).cos() * 0.4) * 1.4 * amp;
    let pitch = ((time_s * 43.7).cos() * 0.65 + (time_s * 89.2).sin() * 0.35) * 1.8 * amp;
    let roll = ((time_s * 29.5).sin() * 0.7 + (time_s * 61.9).cos() * 0.3) * 0.025 * amp;
    (yaw, pitch, roll)
}

/// Freezes all vehicles' jitter-buffered render poses once per frame before camera placement and
/// render extraction so the camera and hull mesh read the exact same timestamp.
pub fn sample_vehicles_for_frame(mut world_state: ResMut<Sector0ClientWorldState>) {
    let now_ns = monotonic_now_ns();
    for rec in world_state.vehicles.values_mut() {
        rec.sample_at(now_ns);
    }
    for rec in world_state.uavs.values_mut() {
        rec.track.sample_at(now_ns);
    }
}

/// Overrides `PlayerCamera` strictly after `mcrs::camera::place_camera` and `TransformSystems::Propagate`
/// (and strictly before `CameraUpdateSystems`) when the local player is seated in a vehicle.
#[allow(clippy::too_many_arguments)]
pub fn override_vehicle_camera(
    time: Res<Time>,
    fov_options: Option<Res<FovOptions>>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    world_state: Res<Sector0ClientWorldState>,
    catalog: Res<VehicleSpecCatalog>,
    mut ctrl: ResMut<VehicleControlState>,
    mut cam_mode: Option<ResMut<CameraMode>>,
    mut origin_res: Option<ResMut<CameraOrigin>>,
    mut cam_q: Query<(&mut Transform, &mut GlobalTransform, &mut Projection), With<PlayerCamera>>,
    mut player_q: Query<&mut PhysicsTransform, With<Player>>,
) {
    let base_fov = fov_options.map(|o| f32::from(o.fov)).unwrap_or(70.0);
    let Some(vid) = ctrl.seated_vehicle_id else {
        if let Some(saved) = ctrl.saved_on_foot_camera_mode
            && let Some(mode) = cam_mode.as_mut()
        {
            mode.set_if_neq(saved);
        }
        ctrl.active_fov_deg = base_fov;
        return;
    };
    // Lock mcrs CameraMode during PostUpdate too so FixedUpdate F5 presses never leak into on-foot view.
    if let Some(mode) = cam_mode.as_mut() {
        let saved = *ctrl.saved_on_foot_camera_mode.get_or_insert(**mode);
        mode.set_if_neq(saved);
    }
    let Some(rec) = world_state.vehicles.get(&vid) else {
        ctrl.active_fov_deg = base_fov;
        return;
    };
    let Some((mut tf, mut gtf, mut proj)) = cam_q.iter_mut().next() else {
        return;
    };

    let spec = catalog.get(&rec.spec_id);
    let seat_id = ctrl
        .seated_seat_id
        .clone()
        .unwrap_or_else(|| "driver_main".to_owned());
    // Keep seated player PhysicsTransform aligned with the sampled vehicle pose every frame
    // so audio listener, light volume, and next-frame place_camera stay anchored to the vehicle.
    if let Some(mut ptf) = player_q.iter_mut().next() {
        let feet = crate::vehicle::control::seated_player_feet_world(rec, spec, Some(&seat_id));
        if feet.is_finite() {
            ptf.translation = feet;
        }
    }
    let (shake_yaw, shake_pitch, shake_roll) =
        evaluate_camera_shake(ctrl.camera_shake_trauma, ctrl.shake_time_s);

    let (cam_pos, cam_yaw, cam_pitch, cam_roll, out_fov_deg) = if ctrl.first_person_optics {
        ctrl.prev_cab_hull_yaw_deg = None;
        let turret_pivot = catalog.turret_pivot_local_m(&rec.spec_id);
        let (optic_pos, bore_dir, boresight_coupled) = vehicle_boresight_pose_with_pivot(
            rec,
            spec,
            &seat_id,
            ctrl.hunter_killer_active,
            turret_pivot,
        );
        let zoom = ctrl.current_zoom_factor(&catalog, &rec.spec_id);
        let fov = (base_fov / zoom.max(1.0)).clamp(1.0, 170.0);

        if boresight_coupled {
            let (bore_yaw, bore_pitch) = dir_to_mc_yaw_pitch(bore_dir);
            let lead_y = wrap_deg_180(ctrl.view_yaw_deg - bore_yaw)
                .clamp(-MAX_GUNNER_LEAD_YAW_DEG, MAX_GUNNER_LEAD_YAW_DEG);
            let lead_p = (ctrl.view_pitch_deg - bore_pitch)
                .clamp(-MAX_GUNNER_LEAD_PITCH_DEG, MAX_GUNNER_LEAD_PITCH_DEG);
            ctrl.gunner_lead_yaw_deg = lead_y;
            ctrl.gunner_lead_pitch_deg = lead_p;
            let recoil_deg = ctrl.optic_recoil_kick_rad.to_degrees();
            (
                optic_pos,
                bore_yaw + shake_yaw * 0.35,
                (bore_pitch - recoil_deg + shake_pitch * 0.35).clamp(-89.0, 89.0),
                shake_roll * 0.35,
                fov,
            )
        } else {
            ctrl.gunner_lead_yaw_deg = 0.0;
            ctrl.gunner_lead_pitch_deg = 0.0;
            let is_panoramic = spec
                .and_then(|s| find_optic_for_seat(s, &seat_id, ctrl.hunter_killer_active))
                .is_some_and(is_independent_panoramic_optic);
            let (min_p, max_p) = if is_panoramic {
                let max_elev = spec
                    .map(|s| s.turret.max_pitch_deg)
                    .filter(|v| v.is_finite())
                    .unwrap_or(78.0)
                    .clamp(60.0, 82.0);
                (-max_elev, 20.0)
            } else {
                (-60.0, 15.0)
            };
            (
                optic_pos,
                ctrl.view_yaw_deg + shake_yaw * 0.35,
                (ctrl.view_pitch_deg.clamp(min_p, max_p) + shake_pitch * 0.35).clamp(-89.0, 89.0),
                shake_roll * 0.35,
                fov,
            )
        }
    } else if ctrl.camera_mode == VehicleCameraMode::FirstPersonCab {
        let hull_pos = DVec3::from_array(rec.smooth_pos());
        let hull_rot = vehicle_hull_quat(rec);
        let u = spec
            .map(|s| s.units_per_meter)
            .filter(|u| u.is_finite() && *u > 0.0)
            .unwrap_or(16.0);
        let eye_local = spec
            .and_then(|s| find_seat(s, &seat_id))
            .map(|s| Vec3::new(-s.eye_pos[0] / u, s.eye_pos[1] / u, s.eye_pos[2] / u))
            .unwrap_or(Vec3::new(0.0, 2.0, -1.0));
        let pos = hull_pos + (hull_rot * eye_local).as_dvec3();
        let hull_fwd = hull_rot * Vec3::NEG_Z;
        let (hull_yaw, _) = dir_to_mc_yaw_pitch(hull_fwd);
        if let Some(prev_hy) = ctrl.prev_cab_hull_yaw_deg {
            let d_hull = wrap_deg_180(hull_yaw - prev_hy);
            ctrl.view_yaw_deg = (ctrl.view_yaw_deg + d_hull).rem_euclid(360.0);
        }
        ctrl.prev_cab_hull_yaw_deg = Some(hull_yaw);
        let rel_yaw = wrap_deg_180(ctrl.view_yaw_deg - hull_yaw).clamp(-110.0, 110.0);
        ctrl.view_yaw_deg = (hull_yaw + rel_yaw).rem_euclid(360.0);
        let rel_rad = rel_yaw.to_radians();
        let cab_roll = rec.smooth_roll_rad() * rel_rad.cos()
            - rec.smooth_pitch_rad() * rel_rad.sin()
            + shake_roll;
        (
            pos,
            hull_yaw + rel_yaw + shake_yaw,
            (ctrl.view_pitch_deg.clamp(-45.0, 50.0) + shake_pitch).clamp(-89.0, 89.0),
            cab_roll,
            base_fov,
        )
    } else {
        ctrl.prev_cab_hull_yaw_deg = None;
        // 3P Orbit with smooth roll upright blend (eliminates teleport jumps) & 18 Hz exponential pivot damping.
        let hull_pos = DVec3::from_array(rec.smooth_pos());
        let hull_rot = vehicle_hull_quat(rec);
        let hull_pivot = hull_pos + (hull_rot * Vec3::new(0.0, 3.35, -0.1875)).as_dvec3();
        let upright_pivot = hull_pos + DVec3::Y * 2.8;
        let roll_t = ((rec.smooth_roll_rad().abs() - 0.35) / 0.60).clamp(0.0, 1.0);
        let roll_blend = f64::from(roll_t * roll_t * (3.0 - 2.0 * roll_t));
        let target_pivot = hull_pivot.lerp(upright_pivot, roll_blend);
        let dt = time.delta_secs().clamp(0.0, 0.15);
        // Lock horizontal XZ pivot directly to the sampled vehicle hull so steady driving never
        // introduces camera-vs-hull phase lag (which visually smears/ghosts the moving silhouette),
        // while still damping vertical Y suspension bumps smoothly at 18 Hz.
        let pivot = match ctrl.damped_orbit_pivot {
            Some(prev) if prev.is_finite() && (prev.y - target_pivot.y).abs() < 8.0 => {
                let alpha = f64::from(1.0 - (-18.0 * dt).exp());
                DVec3::new(
                    target_pivot.x,
                    prev.y + (target_pivot.y - prev.y) * alpha,
                    target_pivot.z,
                )
            }
            _ => target_pivot,
        };
        ctrl.damped_orbit_pivot = Some(pivot);

        let (orbit_yaw, orbit_pitch) = match ctrl.camera_mode {
            VehicleCameraMode::ThirdPersonFront => (
                (ctrl.view_yaw_deg + 180.0).rem_euclid(360.0),
                (-ctrl.view_pitch_deg).clamp(-75.0, 75.0),
            ),
            _ => (ctrl.view_yaw_deg, ctrl.view_pitch_deg.clamp(-75.0, 75.0)),
        };
        let look = mc_look_dir(orbit_yaw, orbit_pitch).normalize_or_zero();
        let desired_dist = ctrl.third_person_orbit_dist_m;
        let back_dir = -look;
        let clipped_dist = if let (Some(cols), Some(blks)) = (columns.as_deref(), blocks.as_deref())
        {
            let right = look.cross(Vec3::Y).normalize_or(Vec3::X);
            let up = right.cross(look).normalize_or(Vec3::Y);
            let margin = 0.22_f32;
            let offsets = [
                Vec3::ZERO,
                (right + up) * margin,
                (right - up) * margin,
                (-right + up) * margin,
                (-right - up) * margin,
            ];
            let mut min_d = desired_dist;
            for off in offsets {
                let o = pivot + off.as_dvec3();
                if let Some(hit) = raycast_solid_voxels(o, back_dir, min_d, cols, blks) {
                    let d = (hit.distance(o) as f32 - CAMERA_WALL_PULLBACK_M).max(1.2);
                    min_d = min_d.min(d);
                }
            }
            min_d
        } else {
            desired_dist
        };
        let pos = pivot + (back_dir * clipped_dist).as_dvec3();
        (
            pos,
            orbit_yaw + shake_yaw,
            (orbit_pitch + shake_pitch).clamp(-88.0, 88.0),
            shake_roll,
            base_fov,
        )
    };

    if !cam_pos.is_finite() || !cam_yaw.is_finite() || !cam_pitch.is_finite() {
        return;
    }

    let placed = Transform {
        translation: bevy::math::Vec3::new(cam_pos.x as f32, cam_pos.y as f32, cam_pos.z as f32),
        rotation: mc_orientation(cam_yaw, cam_pitch, cam_roll),
        scale: bevy::math::Vec3::ONE,
    };
    *tf = placed;
    *gtf = GlobalTransform::from(placed);
    if let Some(ref mut origin) = origin_res {
        origin.set_if_neq(CameraOrigin::of(bevy::math::DVec3::new(
            cam_pos.x, cam_pos.y, cam_pos.z,
        )));
    }
    if let Projection::Perspective(ref mut perspective) = *proj {
        perspective.fov = out_fov_deg.to_radians();
    }

    ctrl.active_fov_deg = out_fov_deg;
    ctrl.last_camera_world_pos = cam_pos;
    ctrl.last_camera_forward = mc_look_dir(cam_yaw, cam_pitch).normalize_or_zero();
}

pub fn register_vehicle_camera(app: &mut App) {
    app.add_systems(
        PostUpdate,
        (sample_vehicles_for_frame, override_vehicle_camera)
            .chain()
            .after(TransformSystems::Propagate)
            .before(CameraUpdateSystems),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dir_to_mc_yaw_pitch_roundtrips_with_mcrs_look_direction() {
        for (yaw, pitch) in [
            (0.0_f32, 0.0_f32),
            (45.0, -15.0),
            (-120.0, 25.0),
            (180.0, 0.0),
            (90.0, -45.0),
        ] {
            let dir = mc_look_dir(yaw, pitch).normalize();
            let (ry, rp) = dir_to_mc_yaw_pitch(dir);
            let dir2 = mc_look_dir(ry, rp).normalize();
            assert!(
                (dir - dir2).length() < 1e-4,
                "roundtrip mismatch for ({yaw}, {pitch}): {dir:?} vs {dir2:?}"
            );
        }
    }

    #[test]
    fn camera_shake_is_zero_at_zero_trauma_and_bounded_at_one() {
        assert_eq!(evaluate_camera_shake(0.0, 1.5), (0.0, 0.0, 0.0));
        let (y, p, r) = evaluate_camera_shake(1.0, 2.3);
        assert!(y.abs() <= 1.5);
        assert!(p.abs() <= 1.9);
        assert!(r.abs() <= 0.03);
    }

    #[test]
    fn mlrs_panoramic_optic_is_decoupled_and_uses_real_turret_pivot() {
        let catalog =
            VehicleSpecCatalog::load_from_assets(&crate::vehicle::catalog::default_assets_root());
        for spec_id in ["bm21_grad", "m142_himars"] {
            let spec = catalog.get(spec_id).expect("mlrs spec");
            let pivot = catalog.turret_pivot_local_m(spec_id);
            assert!(
                pivot.z > 1.5,
                "{spec_id} real launcher_turntable pivot must be at rear of chassis, got {pivot:?}"
            );
            let rec0 = ClientVehicleRecord {
                vehicle_id: 1,
                spec_id: spec_id.to_owned(),
                pos: [0.0, 64.0, 0.0],
                turret_yaw_rad: 0.0,
                prev_turret_yaw_rad: 0.0,
                state_interp_t: 1.0,
                ..ClientVehicleRecord::default()
            };
            let (pos0, _, coupled0) =
                vehicle_boresight_pose_with_pivot(&rec0, Some(spec), "driver_main", false, pivot);
            assert!(
                !coupled0,
                "{spec_id} panoramic sight must set boresight_coupled = false"
            );

            let rec90 = ClientVehicleRecord {
                turret_yaw_rad: std::f32::consts::FRAC_PI_2,
                prev_turret_yaw_rad: std::f32::consts::FRAC_PI_2,
                ..rec0
            };
            let (pos90, _, coupled90) =
                vehicle_boresight_pose_with_pivot(&rec90, Some(spec), "driver_main", false, pivot);
            assert!(!coupled90);
            // Rotating 90 deg around real rear pivot keeps optic near the rear turntable Z.
            let pivot_world = DVec3::new(f64::from(pivot.x), 64.0 + f64::from(pivot.y), f64::from(pivot.z));
            let r0 = (pos0 - pivot_world).length();
            let r90 = (pos90 - pivot_world).length();
            assert!(
                (r0 - r90).abs() < 1e-4,
                "{spec_id} optic must orbit real turret pivot cleanly: r0={r0}, r90={r90}"
            );
            assert!(
                (pos90.z - f64::from(pivot.z)).abs() < 1.1,
                "{spec_id} rotated optic must remain anchored near real rear pivot Z={}, got {}",
                pivot.z,
                pos90.z
            );
        }

        // Standard MBT gunner optic remains boresight-coupled.
        let abrams = catalog.get("m1a2_sepv3_abrams").expect("abrams spec");
        let rec = ClientVehicleRecord {
            vehicle_id: 2,
            spec_id: "m1a2_sepv3_abrams".to_owned(),
            ..ClientVehicleRecord::default()
        };
        let (_, _, coupled) = vehicle_boresight_pose_with_pivot(
            &rec,
            Some(abrams),
            "driver_main",
            false,
            catalog.turret_pivot_local_m("m1a2_sepv3_abrams"),
        );
        assert!(coupled);
    }
}
