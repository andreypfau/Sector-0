use std::f32::consts::PI;

use glam::{DVec3, Quat};
use sector0_data::vehicle::TurretDef;

/// Hull-relative yaw/pitch angles (radians) for the main turret and RCWS cupola.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TurretState {
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub rcws_yaw_rad: f32,
    pub rcws_pitch_rad: f32,
}

/// Steps both main turret (`yaw_rad`, `pitch_rad`) and RCWS (`rcws_yaw_rad`, `rcws_pitch_rad`)
/// toward `desired_aim` in world space using War Thunder decoupled slew limits, 2-axis pitch/roll
/// stabilization, and rear engine-deck depression clamping.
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

    if def.rcws_yaw_bone.is_some() || def.rcws_pitch_bone.is_some() {
        step_rcws_internal(turret, rot, chassis_pos, desired_aim, def, dt, stab, mult);
    }
}

/// Independently aims the RCWS gimbal (`rcws_yaw_rad`, `rcws_pitch_rad`) toward
/// `rcws_desired_aim` (used when a 2nd crew member occupies `rcws_mg`).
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
    let stab = stabilizer_on && def.has_stabilizer;
    step_rcws_internal(
        turret,
        rot,
        chassis_pos,
        rcws_desired_aim,
        def,
        dt,
        stab,
        traverse_mult.max(0.0),
    );
}

#[allow(clippy::too_many_arguments)]
fn step_rcws_internal(
    turret: &mut TurretState,
    chassis_rot: Quat,
    chassis_pos: DVec3,
    desired_aim: DVec3,
    def: &TurretDef,
    dt: f32,
    stabilizer_on: bool,
    mult: f32,
) {
    // In `.geo.json`, `rcws_mount` is a child of `turret`.
    let turret_world_rot = chassis_rot * Quat::from_rotation_y(turret.yaw_rad);
    let elev_rate = def
        .rcws_traverse_deg_per_sec
        .max(def.max_elevation_deg_per_sec);
    let (ryaw, rpitch) = step_gimbal(
        turret.rcws_yaw_rad,
        turret.rcws_pitch_rad,
        turret_world_rot,
        chassis_pos,
        desired_aim,
        def.rcws_traverse_deg_per_sec,
        elev_rate,
        def.rcws_min_pitch_deg,
        def.rcws_max_pitch_deg,
        None,
        dt,
        stabilizer_on,
        mult,
    );
    turret.rcws_yaw_rad = ryaw;
    turret.rcws_pitch_rad = rpitch;
}

#[allow(clippy::too_many_arguments)]
fn step_gimbal(
    cur_yaw: f32,
    cur_pitch: f32,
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
    let to_target = desired_aim - origin_pos;
    if to_target.length_squared() < 1e-8 {
        return (cur_yaw, cur_pitch);
    }

    let world_dir = to_target.normalize().as_vec3();
    let local_dir = (parent_rot.inverse() * world_dir).normalize_or_zero();
    if local_dir.length_squared() < 1e-6 {
        return (cur_yaw, cur_pitch);
    }

    let desired_yaw = (-local_dir.x).atan2(-local_dir.z);
    let horiz = (local_dir.x * local_dir.x + local_dir.z * local_dir.z).sqrt();
    let desired_pitch = local_dir.y.atan2(horiz);

    let max_yaw_step = traverse_deg_s.max(0.0).to_radians() * mult * dt;
    let yaw_err = wrap_angle_pi(desired_yaw - cur_yaw);
    let new_yaw = wrap_angle_pi(cur_yaw + yaw_err.clamp(-max_yaw_step, max_yaw_step));

    let base_min = min_pitch_deg.to_radians();
    let base_max = max_pitch_deg.to_radians().max(base_min);
    let eff_min = match deck_clamp {
        Some((deck_min, half_arc)) => {
            let rear_dist = wrap_angle_pi(new_yaw - PI).abs();
            if rear_dist <= half_arc {
                base_min.max(deck_min).min(base_max)
            } else {
                base_min
            }
        }
        None => base_min,
    };

    let target_pitch = desired_pitch.clamp(eff_min, base_max);
    let manual_step = elev_deg_s.max(0.0).to_radians() * mult * dt;
    let delta_pitch = target_pitch - cur_pitch;

    // 2-axis gyro stabilizer rejects arbitrary hull pitch/roll cycles within gimbal limits,
    // while unstabilized mode (or damaged traverse mult < 1) slews at bounded elevation speed.
    let new_pitch = if stabilizer_on && mult >= 0.999 {
        target_pitch
    } else if stabilizer_on && mult > 0.0 {
        let gyro_step = (elev_deg_s.max(0.0).to_radians() * 12.0) * mult * dt;
        (cur_pitch + delta_pitch.clamp(-gyro_step, gyro_step)).clamp(eff_min, base_max)
    } else {
        (cur_pitch + delta_pitch.clamp(-manual_step, manual_step)).clamp(eff_min, base_max)
    };

    (new_yaw, new_pitch)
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
