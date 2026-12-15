use std::f32::consts::PI;

use glam::{DVec3, Quat, Vec3};
use sector0_data::vehicle::TurretDef;

use crate::deploy::DeployPhase;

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
        yaw_limits_deg(def),
        deck_clamp,
        dt,
        stab,
        mult,
    );
    turret.yaw_rad = yaw;
    turret.pitch_rad = pitch;
}

/// Slews the main turret smoothly toward explicit hull-relative `(target_hull_yaw, target_hull_pitch)`
/// angles (used for indirect fire solutions and launcher positioning), enforcing yaw arc stops,
/// engine-deck elevation limits, and an optional deployment pitch floor without snapping.
#[allow(clippy::too_many_arguments)]
pub fn step_turret_to_angles(
    turret: &mut TurretState,
    chassis_rot: Quat,
    target_hull_yaw: f32,
    target_hull_pitch: f32,
    spec: &TurretDef,
    deploy_min_pitch_rad: Option<f32>,
    dt: f32,
    stabilizer_on: bool,
    traverse_mult: f32,
) {
    if !dt.is_finite()
        || dt <= 0.0
        || !traverse_mult.is_finite()
        || !chassis_rot.is_finite()
        || chassis_rot.length_squared() <= 1e-8
        || !target_hull_yaw.is_finite()
        || !target_hull_pitch.is_finite()
    {
        return;
    }
    sanitize_turret(turret);

    let rot = chassis_rot.normalize();
    let prev_rot = turret.prev_chassis_rot.unwrap_or(rot);
    turret.prev_chassis_rot = Some(rot);

    let mult = traverse_mult.max(0.0);
    let stab = stabilizer_on && spec.has_stabilizer;
    let limits_deg = yaw_limits_deg(spec);

    let prev_barrel_world = prev_rot
        * Quat::from_rotation_y(turret.yaw_rad)
        * Quat::from_rotation_x(turret.pitch_rad)
        * Vec3::NEG_Z;

    let new_yaw = slew_yaw(
        turret.yaw_rad,
        horizontal_yaw(prev_rot),
        horizontal_yaw(rot),
        target_hull_yaw,
        limits_deg,
        spec.max_traverse_deg_per_sec,
        dt,
        stab,
        mult,
    );

    let base_min = spec.min_pitch_deg.to_radians();
    let base_max = spec.max_pitch_deg.to_radians().max(base_min);
    let deck_clamp = Some((
        spec.engine_deck_min_pitch_deg.to_radians(),
        spec.engine_deck_arc_half_deg.max(0.0).to_radians(),
    ));
    let deck_min = compute_effective_min_pitch(new_yaw, base_min, base_max, deck_clamp);
    let eff_min = match deploy_min_pitch_rad.filter(|v| v.is_finite()) {
        Some(floor) => deck_min.max(floor).min(base_max),
        None => deck_min,
    };

    let target_pitch = target_hull_pitch.clamp(eff_min, base_max);
    let post_yaw_rot = rot * Quat::from_rotation_y(new_yaw);
    let stabilized_pitch = if stab && mult > 0.0 {
        let full_stab = pitch_in_turret_frame(post_yaw_rot, prev_barrel_world);
        let authority = mult.clamp(0.0, 1.0);
        (turret.pitch_rad + (full_stab - turret.pitch_rad) * authority).clamp(eff_min, base_max)
    } else {
        turret.pitch_rad.clamp(eff_min, base_max)
    };

    let manual_step = spec.max_elevation_deg_per_sec.max(0.0).to_radians() * mult * dt;
    let delta_pitch = target_pitch - stabilized_pitch;
    let new_pitch =
        (stabilized_pitch + delta_pitch.clamp(-manual_step, manual_step)).clamp(eff_min, base_max);

    turret.yaw_rad = new_yaw;
    turret.pitch_rad = new_pitch;
}

/// Applies the deployment pitch-bone elevation floor (e.g., HIMARS `launcher_boom`), smoothly
/// lifting `pitch_rad` to `>= floor` during `Deploying`/`Deployed` and stowing back toward
/// `spec.min_pitch_deg` during `Undeploying`.
pub fn apply_deploy_pitch_floor(
    turret: &mut TurretState,
    spec: &TurretDef,
    deploy_phase: DeployPhase,
    deploy_min_pitch_rad: Option<f32>,
    dt: f32,
) {
    if !dt.is_finite() || dt <= 0.0 {
        return;
    }
    let Some(floor_rad) = deploy_min_pitch_rad.filter(|v| v.is_finite()) else {
        return;
    };
    sanitize_turret(turret);

    let base_min = if spec.min_pitch_deg.is_finite() {
        spec.min_pitch_deg.to_radians()
    } else {
        0.0
    };
    let base_max = if spec.max_pitch_deg.is_finite() {
        spec.max_pitch_deg.to_radians().max(base_min)
    } else {
        base_min
    };
    let elev_rate = if spec.max_elevation_deg_per_sec.is_finite() {
        spec.max_elevation_deg_per_sec.max(0.0).to_radians()
    } else {
        0.0
    };
    let max_step = elev_rate * dt;
    let clamped_floor = floor_rad.clamp(base_min, base_max);

    match deploy_phase {
        DeployPhase::Deploying | DeployPhase::Deployed => {
            if turret.pitch_rad < clamped_floor {
                turret.pitch_rad = (turret.pitch_rad + max_step).min(clamped_floor);
            }
        }
        DeployPhase::Undeploying | DeployPhase::Mobile => {
            if turret.pitch_rad > base_min + 1e-4 {
                let target = if deploy_phase == DeployPhase::Undeploying {
                    clamped_floor.max(base_min)
                } else {
                    base_min
                };
                if turret.pitch_rad > target {
                    let delta = (target - turret.pitch_rad).clamp(-max_step, max_step);
                    turret.pitch_rad = (turret.pitch_rad + delta).clamp(base_min, base_max);
                }
            }
        }
    }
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
    yaw_limits_deg: Option<(f32, f32)>,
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
    let world_horiz_sq = world_dir.x * world_dir.x + world_dir.z * world_dir.z;
    let desired_yaw = if world_horiz_sq > 1e-6 {
        let world_aim_yaw = (-world_dir.x).atan2(-world_dir.z);
        wrap_angle_pi(world_aim_yaw - cur_parent_yaw)
    } else if stabilizer_on && mult > 0.0 {
        let yaw_delta = wrap_angle_pi(cur_parent_yaw - prev_parent_yaw);
        wrap_angle_pi(cur_yaw - yaw_delta * mult.clamp(0.0, 1.0))
    } else {
        cur_yaw
    };

    let new_yaw = slew_yaw(
        cur_yaw,
        prev_parent_yaw,
        cur_parent_yaw,
        desired_yaw,
        yaw_limits_deg,
        traverse_deg_s,
        dt,
        stabilizer_on,
        mult,
    );

    let base_min = min_pitch_deg.to_radians();
    let base_max = max_pitch_deg.to_radians().max(base_min);
    let eff_min = compute_effective_min_pitch(new_yaw, base_min, base_max, deck_clamp);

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

fn yaw_limits_deg(def: &TurretDef) -> Option<(f32, f32)> {
    match (def.min_yaw_deg, def.max_yaw_deg) {
        (Some(min_d), Some(max_d)) if min_d.is_finite() && max_d.is_finite() => {
            let (lo, hi) = if min_d <= max_d {
                (min_d, max_d)
            } else {
                (max_d, min_d)
            };
            if hi - lo >= 360.0 - 1e-3 {
                None
            } else {
                Some((lo, hi))
            }
        }
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn slew_yaw(
    cur_yaw: f32,
    prev_parent_yaw: f32,
    cur_parent_yaw: f32,
    desired_yaw: f32,
    yaw_limits_deg: Option<(f32, f32)>,
    traverse_deg_s: f32,
    dt: f32,
    stabilizer_on: bool,
    mult: f32,
) -> f32 {
    let max_yaw_step = traverse_deg_s.max(0.0).to_radians() * mult * dt;
    let yaw_delta = wrap_angle_pi(cur_parent_yaw - prev_parent_yaw);
    let authority = mult.clamp(0.0, 1.0);

    let limits_rad = yaw_limits_deg.and_then(|(a, b)| {
        if a.is_finite() && b.is_finite() {
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            (hi - lo < 360.0 - 1e-3).then_some((lo.to_radians(), hi.to_radians()))
        } else {
            None
        }
    });

    if let Some((min_yaw, max_yaw)) = limits_rad {
        // Stay strictly within the permitted arc [min_yaw, max_yaw] — never wrap across the deadzone.
        let mid = 0.5 * (min_yaw + max_yaw);
        let cur_clamped = (mid + wrap_angle_pi(cur_yaw - mid)).clamp(min_yaw, max_yaw);
        let stabilized_yaw = if stabilizer_on && mult > 0.0 {
            (cur_clamped - yaw_delta * authority).clamp(min_yaw, max_yaw)
        } else {
            cur_clamped
        };
        let clamped_desired = (mid + wrap_angle_pi(desired_yaw - mid)).clamp(min_yaw, max_yaw);
        let yaw_err = clamped_desired - stabilized_yaw;
        let yaw_step = compute_yaw_step(yaw_err, max_yaw_step, dt);
        (stabilized_yaw + yaw_step).clamp(min_yaw, max_yaw)
    } else {
        let stabilized_yaw = if stabilizer_on && mult > 0.0 {
            wrap_angle_pi(cur_yaw - yaw_delta * authority)
        } else {
            cur_yaw
        };
        let yaw_err = wrap_angle_pi(desired_yaw - stabilized_yaw);
        let yaw_step = compute_yaw_step(yaw_err, max_yaw_step, dt);
        wrap_angle_pi(stabilized_yaw + yaw_step)
    }
}

fn compute_yaw_step(yaw_err: f32, max_yaw_step: f32, dt: f32) -> f32 {
    if yaw_err.abs() <= YAW_DEADBAND_RAD {
        yaw_err.clamp(-max_yaw_step, max_yaw_step)
    } else if yaw_err.abs() < YAW_SMOOTH_ZONE_RAD {
        let alpha = (dt * 14.0).clamp(0.25, 0.85);
        let mag = (yaw_err.abs() * alpha).max(0.0005).min(yaw_err.abs());
        (yaw_err.signum() * mag).clamp(-max_yaw_step, max_yaw_step)
    } else {
        yaw_err.clamp(-max_yaw_step, max_yaw_step)
    }
}

fn compute_effective_min_pitch(
    new_yaw: f32,
    base_min: f32,
    base_max: f32,
    deck_clamp: Option<(f32, f32)>,
) -> f32 {
    let ramp_rad = ENGINE_DECK_RAMP_DEG.to_radians();
    match deck_clamp {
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
    }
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
