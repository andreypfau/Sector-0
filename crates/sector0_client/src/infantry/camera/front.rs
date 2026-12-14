//! Keep a close F5 portrait clear of the player's head near a wall.
use bevy::math::DVec3;

/// Only leave the normal camera track if its entire sweep and view to
/// the subject fit inside known air. An unloaded cell is never clear.
pub(crate) fn placement(
    feet: DVec3,
    camera: DVec3,
    forward: DVec3,
    clear: impl Fn(i32, i32, i32) -> bool,
) -> Option<(DVec3, DVec3, DVec3, f32)> {
    let relative = camera - feet;
    let distance = relative.with_y(0.).length();
    if !relative.is_finite()
        || !forward.is_finite()
        || distance >= 1.65
        || !(0.65..=2.4).contains(&relative.y)
        || forward.y.abs() > 0.68
    {
        return None;
    }
    let right = forward.cross(DVec3::Y).try_normalize()?;
    let target = feet + DVec3::Y * 0.96;
    let a = ((1.65 - distance) / 0.92).clamp(0., 1.) as f32;
    // The base camera measures the length to a corner hit, so the lens
    // itself may touch the wall. Retreat along that same viewing ray
    // only as far as needed before allowing any lateral movement.
    let margin = DVec3::splat(0.095);
    for inset in [0., 0.16, 0.28] {
        let anchor = camera + forward * f64::min(inset, distance);
        // In a blind alley prefer a high view to intersecting the head.
        // Never lift the camera through a ceiling, even a non-solid block.
        let front = feet - forward.with_y(0.) * 0.16;
        let level = front + DVec3::Y * 1.31;
        for side in [
            level + right * 1.95,
            level - right * 1.95,
            front + DVec3::Y * 3.36,
        ] {
            let lo = (side.min(anchor).min(target) - margin).floor().as_ivec3();
            let hi = (side.max(anchor).max(target) + margin).floor().as_ivec3();
            if (lo.x..=hi.x).all(|x| (lo.y..=hi.y).all(|y| (lo.z..=hi.z).all(|z| clear(x, y, z)))) {
                return Some((anchor, side, target, a * a * (3. - 2. * a)));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    const FEET: DVec3 = DVec3::new(32.5, -60., 24.62);
    const EYE: DVec3 = DVec3::new(32.5, -58.38, 24.88);

    #[test]
    fn front_wall_clearance_keeps_head_and_knee_in_frame() {
        let (_, eye, target, w) =
            placement(FEET, EYE, -DVec3::Z, |_, _, z| z < 25).expect("free beside wall");
        assert!(eye.distance(FEET + DVec3::Y * 1.62) > 1.65 && eye.z < 24.9);
        assert_eq!(w, 1.);
        for height in [0.12, 1.88] {
            let angle = (target - eye).angle_between(FEET + DVec3::Y * height - eye);
            assert!(angle.to_degrees() < 33.);
        }
    }

    #[test]
    fn front_wall_clearance_accepts_lens_touching_wall_without_crossing_it() {
        let lens = EYE.with_z(25.02);
        let (start, end, _, _) =
            placement(FEET, lens, -DVec3::Z, |_, _, z| z < 25).expect("free beside wall");
        assert!(start.z.max(end.z) + 0.095 < 25.);
    }

    #[test]
    fn front_wall_clearance_preserves_an_already_clear_start() {
        let start = EYE.with_z(FEET.z + 1.15);
        let (anchor, _, _, amount) =
            placement(FEET, start, -DVec3::Z, |_, _, z| z < 26).expect("free camera");
        assert_eq!(anchor, start);
        assert!(amount > 0. && amount < 1.);
    }

    #[test]
    fn front_wall_clearance_respects_corners_and_returns_to_default_in_open_space() {
        let side = |x, _, z| z < 25 && x <= 32;
        let (_, eye, _, _) = placement(FEET, EYE, -DVec3::Z, side).expect("left is open");
        assert!(eye.x < 32.);
        let (_, high, _, _) =
            placement(FEET, EYE, -DVec3::Z, |x, _, z| z < 25 && x == 32).expect("sky visible");
        assert!(high.y > FEET.y + 3.);
        assert!(placement(FEET, EYE, -DVec3::Z, |x, y, z| z < 25 && x == 32 && y < -58).is_none());
        assert!(placement(FEET, EYE + DVec3::Z * 3., -DVec3::Z, |_, _, _| true).is_none());
        assert!(placement(FEET, EYE, -DVec3::Y, |_, _, _| true).is_none());
    }
}
