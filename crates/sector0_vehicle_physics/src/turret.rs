use std::f32::consts::PI;

use glam::{DVec3, Quat, Vec3};
use sector0_data::vehicle::TurretDef;

/// Hull-relative yaw/pitch angles (radians) and stabilizer frame history for main turret & RCWS.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TurretState {
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub rcws_yaw_rad: f32,
    pub rcws_pitch_rad: f32,
    /// Previous chassis rotation seen by `step_turret` for 2-axis pitch/roll disturbance rejection.
    pub prev_chassis_rot: Option<Quat>,
    /// Previous turret-mounted parent rotation seen by `step_rcws`.
    pub prev_rcws_parent_rot: Option<Quat>,
}

/// Steps ONLY the main turret (`yaw_rad`, `pitch_rad`) toward `desired_aim` in world space using
/// War Thunder decoupled slew limits, 2-axis pitch/roll stabilization, and engine-deck clamp.
/// Call [`step_rcws`] explicitly for the RCWS cupola.
#[allow(clippy::too_many_arguments)]
pub fn step_turret(
    turret: &mut TurretState,
    chassis_rot: Quat,
    chassis_pos: DVec3,
    desired_aim: DVec3,
    def: &TurretDef,
    dt: f32,
    stabilizer_on: bool,
    traverse_mult: f32,
) {
    if !inputs_valid(chassis_rot, chassis_pos, desired_aim, dt, traverse_mult) {
        return;
    }
    sanitize_turret(turret);

    let rot = chassis_rot.normalize();
    let mult = traverse_mult.max(0.0);
    let stab = stabilizer_on && def.has_stabilizer;
    let deck_clamp = Some((
        def.engine_deck_min_pitch_deg.to_radians(),
        def.engine_deck_arc_half_deg.max(0.0).to_radians(),
    ));

    let (yaw, pitch) = step_gimbal(
        turret.yaw_rad,
        turret.pitch_rad,
        &mut turret.prev_chassis_rot,
        rot,
        chassis_pos,
        desired_aim,
        def.max_traverse_deg_per_sec,
        def.max_elevation_deg_per_sec,
        def.min_pitch_deg,
        def.max_pitch_deg,
        deck_clamp,
        dt,
        stab,
        mult,
    );
    turret.yaw_rad = yaw;
    turret.pitch_rad = pitch;
}

/// Steps the RCWS cupola (`rcws_yaw_rad`, `rcws_pitch_rad`) toward `rcws_desired_aim`
/// (passing driver aim when unmanned or 2nd-player aim when manned).
#[allow(clippy::too_many_arguments)]
pub fn step_rcws(
    turret: &mut TurretState,
    chassis_rot: Quat,
    chassis_pos: DVec3,
    rcws_desired_aim: DVec3,
    def: &TurretDef,
    dt: f32,
    stabilizer_on: bool,
    traverse_mult: f32,
) {
    if !inputs_valid(
        chassis_rot,
        chassis_pos,
        rcws_desired_aim,
        dt,
        traverse_mult,
    ) {
        return;
    }
    if def.rcws_yaw_bone.is_none() && def.rcws_pitch_bone.is_none() {
        return;
    }
    sanitize_turret(turret);

    let rot = chassis_rot.normalize();
    let stab = stabilizer_on && def.rcws_stabilized;
    // In `.geo.json`, `rcws_mount` is a child of `turret`.
    let turret_world_rot = rot * Quat::from_rotation_y(turret.yaw_rad);
    let elev_rate = def
        .rcws_traverse_deg_per_sec
        .max(def.max_elevation_deg_per_sec);
    let (ryaw, rpitch) = step_gimbal(
        turret.rcws_yaw_rad,
        turret.rcws_pitch_rad,
        &mut turret.prev_rcws_parent_rot,
        turret_world_rot,
        chassis_pos,
        rcws_desired_aim,
        def.rcws_traverse_deg_per_sec,
        elev_rate,
        def.rcws_min_pitch_deg,
        def.rcws_max_pitch_deg,
        None,
        dt,
        stab,
        traverse_mult.max(0.0),
    );
    turret.rcws_yaw_rad = ryaw;
    turret.rcws_pitch_rad = rpitch;
}

/// Computes the ballistic elevation lead angle (radians, clamped `[0.0, 0.25]`) needed to compensate
/// gravity drop over horizontal `distance_m` for a projectile with `muzzle_vel_mps`.
pub fn compute_ballistic_elevation_rad(
    distance_m: f32,
    muzzle_vel_mps: f32,
    gravity_mps2: f32,
) -> f32 {
    if !distance_m.is_finite()
        || !muzzle_vel_mps.is_finite()
        || !gravity_mps2.is_finite()
        || distance_m <= 0.0
        || muzzle_vel_mps <= 1.0
        || gravity_mps2 <= 0.0
    {
        return 0.0;
    }
    let sin_2theta =
        ((gravity_mps2 * distance_m) / (muzzle_vel_mps * muzzle_vel_mps)).clamp(0.0, 0.5);
    (0.5 * sin_2theta.asin()).clamp(0.0, 0.25)
}

const YAW_DEADBAND_RAD: f32 = 0.0001;
const YAW_SMOOTH_ZONE_RAD: f32 = 0.025;
const ENGINE_DECK_RAMP_DEG: f32 = 20.0;

#[allow(clippy::too_many_arguments)]
fn step_gimbal(
    cur_yaw: f32,
    cur_pitch: f32,
    prev_parent_rot: &mut Option<Quat>,
    parent_rot: Quat,
    origin_pos: DVec3,
    desired_aim: DVec3,
    traverse_deg_s: f32,
    elev_deg_s: f32,
    min_pitch_deg: f32,
    max_pitch_deg: f32,
    deck_clamp: Option<(f32, f32)>,
    dt: f32,
    stabilizer_on: bool,
    mult: f32,
) -> (f32, f32) {
    let prev_rot = prev_parent_rot.unwrap_or(parent_rot);
    *prev_parent_rot = Some(parent_rot);

    let to_target = desired_aim - origin_pos;
    if to_target.length_squared() < 1e-8 {
        return (cur_yaw, cur_pitch);
    }

    let world_dir = to_target.normalize().as_vec3();
    if !world_dir.is_finite() || world_dir.length_squared() < 1e-6 {
        return (cur_yaw, cur_pitch);
    }

    let prev_barrel_world =
        prev_rot * Quat::from_rotation_y(cur_yaw) * Quat::from_rotation_x(cur_pitch) * Vec3::NEG_Z;

    // Stabilize azimuth using pure horizontal hull-yaw delta so pitch/roll suspension ripples
    // never couple false left/right yaw jitter into stabilized_yaw.
    let prev_parent_yaw = horizontal_yaw(prev_rot);
    let cur_parent_yaw = horizontal_yaw(parent_rot);
    let stabilized_yaw = if stabilizer_on && mult > 0.0 {
        let yaw_delta = wrap_angle_pi(cur_parent_yaw - prev_parent_yaw);
        let authority = mult.clamp(0.0, 1.0);
        wrap_angle_pi(cur_yaw - yaw_delta * authority)
    } else {
        cur_yaw
    };

    let world_horiz_sq = world_dir.x * world_dir.x + world_dir.z * world_dir.z;
    let desired_yaw = if world_horiz_sq > 1e-6 {
        let world_aim_yaw = (-world_dir.x).atan2(-world_dir.z);
        wrap_angle_pi(world_aim_yaw - cur_parent_yaw)
    } else {
        stabilized_yaw
    };

    let max_yaw_step = traverse_deg_s.max(0.0).to_radians() * mult * dt;
    let yaw_err = wrap_angle_pi(desired_yaw - stabilized_yaw);
    let yaw_step = if yaw_err.abs() <= YAW_DEADBAND_RAD {
        yaw_err.clamp(-max_yaw_step, max_yaw_step)
    } else if yaw_err.abs() < YAW_SMOOTH_ZONE_RAD {
        let alpha = (dt * 14.0).clamp(0.25, 0.85);
        let mag = (yaw_err.abs() * alpha).max(0.0005).min(yaw_err.abs());
        (yaw_err.signum() * mag).clamp(-max_yaw_step, max_yaw_step)
    } else {
        yaw_err.clamp(-max_yaw_step, max_yaw_step)
    };
    let new_yaw = wrap_angle_pi(stabilized_yaw + yaw_step);

    let base_min = min_pitch_deg.to_radians();
    let base_max = max_pitch_deg.to_radians().max(base_min);
    let ramp_rad = ENGINE_DECK_RAMP_DEG.to_radians();
    let eff_min = match deck_clamp {
        Some((deck_min, half_arc)) => {
            let deck_lim = base_min.max(deck_min).min(base_max);
            if half_arc > 0.0 && deck_lim > base_min {
                let rear_dist = wrap_angle_pi(new_yaw - PI).abs();
                if rear_dist <= half_arc {
                    deck_lim
                } else if rear_dist < half_arc + ramp_rad {
                    let u = (1.0 - (rear_dist - half_arc) / ramp_rad).clamp(0.0, 1.0);
                    let s = u * u * (3.0 - 2.0 * u);
                    base_min + (deck_lim - base_min) * s
                } else {
                    base_min
                }
            } else {
                base_min
            }
        }
        None => base_min,
    };

    // Evaluate elevation in the post-yaw turret frame so sloped hulls preserve world elevation at new_yaw.
    let post_yaw_rot = parent_rot * Quat::from_rotation_y(new_yaw);
    let target_pitch = pitch_in_turret_frame(post_yaw_rot, world_dir).clamp(eff_min, base_max);

    let stabilized_pitch = if stabilizer_on && mult > 0.0 {
        let full_stab = pitch_in_turret_frame(post_yaw_rot, prev_barrel_world);
        let authority = mult.clamp(0.0, 1.0);
        (cur_pitch + (full_stab - cur_pitch) * authority).clamp(eff_min, base_max)
    } else {
        cur_pitch.clamp(eff_min, base_max)
    };

    let manual_step = elev_deg_s.max(0.0).to_radians() * mult * dt;
    let delta_pitch = target_pitch - stabilized_pitch;
    let new_pitch =
        (stabilized_pitch + delta_pitch.clamp(-manual_step, manual_step)).clamp(eff_min, base_max);

    (new_yaw, new_pitch)
}

fn horizontal_yaw(rot: Quat) -> f32 {
    let fwd = rot * Vec3::NEG_Z;
    if fwd.x * fwd.x + fwd.z * fwd.z > 1e-6 {
        (-fwd.x).atan2(-fwd.z)
    } else {
        let (yaw, _, _) = rot.to_euler(glam::EulerRot::YXZ);
        yaw
    }
}

fn pitch_in_turret_frame(turret_rot: Quat, world_dir: Vec3) -> f32 {
    let t_fwd = turret_rot * Vec3::NEG_Z;
    let horiz_fwd = Vec3::new(t_fwd.x, 0.0, t_fwd.z);
    let world_horiz = (world_dir.x * world_dir.x + world_dir.z * world_dir.z).sqrt();
    let aligned_world = if horiz_fwd.length_squared() > 1e-6 && world_horiz > 1e-5 {
        horiz_fwd.normalize() * world_horiz + Vec3::Y * world_dir.y
    } else {
        world_dir
    };
    let local = (turret_rot.inverse() * aligned_world).normalize_or_zero();
    if local.length_squared() < 1e-6 {
        0.0
    } else {
        let h = (local.x * local.x + local.z * local.z).sqrt();
        local.y.atan2(h)
    }
}

fn inputs_valid(
    chassis_rot: Quat,
    chassis_pos: DVec3,
    desired_aim: DVec3,
    dt: f32,
    traverse_mult: f32,
) -> bool {
    dt.is_finite()
        && dt > 0.0
        && traverse_mult.is_finite()
        && chassis_rot.is_finite()
        && chassis_rot.length_squared() > 1e-8
        && chassis_pos.is_finite()
        && desired_aim.is_finite()
}

fn sanitize_turret(turret: &mut TurretState) {
    if !turret.yaw_rad.is_finite() {
        turret.yaw_rad = 0.0;
    }
    if !turret.pitch_rad.is_finite() {
        turret.pitch_rad = 0.0;
    }
    if !turret.rcws_yaw_rad.is_finite() {
        turret.rcws_yaw_rad = 0.0;
    }
    if !turret.rcws_pitch_rad.is_finite() {
        turret.rcws_pitch_rad = 0.0;
    }
    if turret
        .prev_chassis_rot
        .is_some_and(|q| !q.is_finite() || q.length_squared() <= 1e-8)
    {
        turret.prev_chassis_rot = None;
    }
    if turret
        .prev_rcws_parent_rot
        .is_some_and(|q| !q.is_finite() || q.length_squared() <= 1e-8)
    {
        turret.prev_rcws_parent_rot = None;
    }
}

fn wrap_angle_pi(angle: f32) -> f32 {
    if !angle.is_finite() {
        return 0.0;
    }
    let two_pi = 2.0 * PI;
    let mut a = (angle + PI).rem_euclid(two_pi) - PI;
    if a <= -PI {
        a += two_pi;
    }
    a
}
