use glam::{Mat4, Vec3, Vec4};

pub const GRAVITY_MPS2: f32 = 9.81;
pub const STEP_DT_S: f32 = 0.005;
pub const MAX_STEPS: usize = 2400;
pub const MAX_RANGE_M: f32 = 6000.0;
pub const RANGE_LADDER_METERS: [f32; 5] = [400.0, 800.0, 1200.0, 1600.0, 2000.0];

/// Integrates projectile drop in meters at horizontal range `distance_m` using the exact
/// trapezoidal drag step shared with `sector0_ballistics` and `BallisticReticleMath.java`.
#[must_use]
pub fn ballistic_drop_meters(distance_m: f32, muzzle_vel_mps: f32, drag_coeff: f32) -> f32 {
    if !distance_m.is_finite()
        || !muzzle_vel_mps.is_finite()
        || !drag_coeff.is_finite()
        || distance_m <= 0.1
        || muzzle_vel_mps <= 1.0
    {
        return 0.0;
    }
    let target_x = distance_m.min(MAX_RANGE_M);
    let k = drag_coeff.max(0.0);
    let mut x = 0.0_f32;
    let mut y = 0.0_f32;
    let mut vx = muzzle_vel_mps;
    let mut vy = 0.0_f32;

    for _ in 0..MAX_STEPS {
        let prev_x = x;
        let prev_y = y;
        let prev_vx = vx;
        let prev_vy = vy;

        let speed = prev_vx.hypot(prev_vy);
        let drag_factor = 1.0 / (1.0 + k * speed * STEP_DT_S);
        vx = prev_vx * drag_factor;
        vy = prev_vy * drag_factor - GRAVITY_MPS2 * STEP_DT_S;
        x += 0.5 * (prev_vx + vx) * STEP_DT_S;
        y += 0.5 * (prev_vy + vy) * STEP_DT_S;

        if x >= target_x {
            let span = (x - prev_x).max(1e-5);
            let frac = ((target_x - prev_x) / span).clamp(0.0, 1.0);
            let y_at = prev_y + (y - prev_y) * frac;
            return (-y_at).max(0.0);
        }
        if vx < 1.0 {
            break;
        }
    }
    (-y).max(0.0)
}

/// Converts ballistic drop at `distance_m` into vertical screen pixels below center crosshair.
#[must_use]
pub fn drop_pixels(
    distance_m: f32,
    muzzle_vel_mps: f32,
    drag_coeff: f32,
    vertical_fov_deg: f32,
    screen_h: f32,
) -> f32 {
    if distance_m <= 0.1 || screen_h <= 1.0 || !vertical_fov_deg.is_finite() {
        return 0.0;
    }
    let drop_m = ballistic_drop_meters(distance_m, muzzle_vel_mps, drag_coeff);
    let half_fov_rad = vertical_fov_deg.clamp(1.0, 170.0).to_radians() * 0.5;
    let focal_y = (screen_h * 0.5) / half_fov_rad.tan().max(1e-4);
    (drop_m / distance_m) * focal_y
}

#[must_use]
pub fn compute_optics_circle_radius(screen_w: f32, screen_h: f32) -> f32 {
    (screen_h * 0.485).min(screen_w * 0.485).max(16.0)
}

/// Projects 1P gunner mouse lead angles (`lead_yaw_deg`, `lead_pitch_deg`) into pixel offsets
/// clamped inside the circular optics aperture.
#[must_use]
pub fn project_gunner_lead_pixels(
    lead_yaw_deg: f32,
    lead_pitch_deg: f32,
    vertical_fov_deg: f32,
    screen_w: f32,
    screen_h: f32,
) -> (f32, f32) {
    if screen_w <= 1.0 || screen_h <= 1.0 {
        return (0.0, 0.0);
    }
    let aspect = (screen_w / screen_h).max(0.1);
    let tan_half_v = (vertical_fov_deg.clamp(1.0, 170.0).to_radians() * 0.5)
        .tan()
        .max(1e-4);
    let dx = (lead_yaw_deg.to_radians().tan() / (tan_half_v * aspect)) * (screen_w * 0.5);
    let dy = (lead_pitch_deg.to_radians().tan() / tan_half_v) * (screen_h * 0.5);

    let max_r = (compute_optics_circle_radius(screen_w, screen_h) - 10.0).max(8.0);
    let len = dx.hypot(dy);
    if len > max_r && len > 1e-4 {
        let s = max_r / len;
        (dx * s, dy * s)
    } else {
        (dx, dy)
    }
}

/// Projects a camera-relative 3D point (`pos - camera_origin`) into screen pixel coordinates
/// `(px, py)` where `(0, 0)` is top-left. Returns `None` if behind the camera.
#[must_use]
pub fn project_relative_to_screen(
    rel_pos: Vec3,
    clip_from_relative: Mat4,
    screen_w: f32,
    screen_h: f32,
) -> Option<(f32, f32)> {
    let clip = clip_from_relative * Vec4::new(rel_pos.x, rel_pos.y, rel_pos.z, 1.0);
    if !clip.w.is_finite() || clip.w <= 1e-4 {
        return None;
    }
    let ndc_x = clip.x / clip.w;
    let ndc_y = clip.y / clip.w;
    if !ndc_x.is_finite() || !ndc_y.is_finite() {
        return None;
    }
    let px = (ndc_x * 0.5 + 0.5) * screen_w;
    let py = (0.5 - ndc_y * 0.5) * screen_h;
    Some((px, py))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ballistic_drop_matches_analytical_gravity_when_drag_is_zero() {
        // At 1000 m with 1000 m/s and 0 drag: t = 1.0 s, drop = 0.5 * 9.81 * 1^2 = 4.905 m.
        let drop = ballistic_drop_meters(1000.0, 1000.0, 0.0);
        assert!(
            (drop - 4.905).abs() < 0.05,
            "expected ~4.905 m drop, got {drop}"
        );
    }

    #[test]
    fn drop_pixels_scales_monotonically_with_range_and_zoom() {
        let d400 = drop_pixels(400.0, 1650.0, 0.00012, 70.0, 720.0);
        let d1600 = drop_pixels(1600.0, 1650.0, 0.00012, 70.0, 720.0);
        let d1600_zoomed = drop_pixels(1600.0, 1650.0, 0.00012, 14.0, 720.0);
        assert!(d400 > 0.0);
        assert!(d1600 > d400 * 3.0);
        assert!(d1600_zoomed > d1600 * 4.0);
    }

    #[test]
    fn gunner_lead_clamps_inside_aperture_radius() {
        let (dx, dy) = project_gunner_lead_pixels(35.0, 35.0, 10.0, 1280.0, 720.0);
        let max_r = compute_optics_circle_radius(1280.0, 720.0) - 10.0;
        assert!(dx.hypot(dy) <= max_r + 0.01);
    }
}
