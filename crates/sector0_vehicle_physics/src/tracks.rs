use glam::Vec3;
use sector0_data::vehicle::TrackSideDef;

/// Model-space pose for a single instanced track link in `.geo.json` units (`16 u = 1 m`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackLinkPose {
    /// Center position of the track link in vehicle rest-pose model units (`u`).
    pub local_pos: Vec3,
    /// Rotation around the local `+X` axis (`Quat::from_rotation_x(pitch_rad)` places `+Y` outward).
    pub pitch_rad: f32,
}

const MAX_TRACK_LINKS: usize = 4096;

/// Solves a closed-loop conforming track polyline around the idler, compressed roadwheels,
/// sprocket, and sagged upper return run, placing links at equal arc-length intervals shifted
/// by `travel_distance` (in model units `u`; positive moves forward along the upper run and
/// plants the lower run rearward relative to the hull).
pub fn solve_track_links(
    side: &TrackSideDef,
    wheel_offsets: &[f32],
    travel_distance: f32,
) -> Vec<TrackLinkPose> {
    let spacing = side.link.link_spacing;
    if !spacing.is_finite() || spacing <= 1e-4 {
        return Vec::new();
    }

    let track_x = if side.idler_center[0].is_finite() {
        side.idler_center[0]
    } else {
        0.0
    };
    let half_t = if side.link.size[1].is_finite() {
        side.link.size[1].max(0.0) * 0.5
    } else {
        0.0
    };

    let r_idler = sanitize_radius(side.idler_radius) + half_t;
    let r_sprocket = sanitize_radius(side.sprocket_radius) + half_t;
    let r_wheel = sanitize_radius(side.roadwheel_radius) + half_t;

    let iz = sanitize_coord(side.idler_center[2], -50.0);
    let iy = sanitize_coord(side.idler_center[1], 14.0);
    let sz = sanitize_coord(side.sprocket_center[2], 50.0);
    let sy = sanitize_coord(side.sprocket_center[1], 14.0);
    // Order the two end-drums by hull Z (-Z front, +Z rear) so both rear-sprocket hulls
    // and front-sprocket hulls (e.g. PzH 2000) build a non-crossing closed loop.
    let (front_z, front_y, r_front, rear_z, rear_y, r_rear) = if iz <= sz {
        (iz, iy, r_idler, sz, sy, r_sprocket)
    } else {
        (sz, sy, r_sprocket, iz, iy, r_idler)
    };

    let travel_up = if side.suspension_travel_up.is_finite() {
        side.suspension_travel_up.max(0.0)
    } else {
        0.0
    };
    let travel_down = if side.suspension_travel_down.is_finite() {
        side.suspension_travel_down.max(0.0)
    } else {
        0.0
    };
    let upper_sag = if side.upper_sag.is_finite() {
        side.upper_sag.max(0.0)
    } else {
        0.0
    };

    // Build closed loop in (z, y) order:
    // 1. Lower roadwheel run (front -Z -> rear +Z)
    // 2. Rear sprocket arc (bottom -> rear -> top)
    // 3. Upper sagged return run (rear +Z -> front -Z)
    // 4. Front idler arc (top -> front -> bottom)
    let mut loop_pts: Vec<(f32, f32)> = Vec::with_capacity(side.roadwheel_centers.len() * 2 + 24);

    let mut wheel_pts: Vec<(f32, f32, f32)> = side
        .roadwheel_centers
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let off = wheel_offsets
                .get(i)
                .copied()
                .filter(|v| v.is_finite())
                .unwrap_or(0.0)
                .clamp(-travel_down, travel_up);
            let wz = sanitize_coord(c[2], 0.0);
            let wy = sanitize_coord(c[1], 6.0) + off;
            (wz, wy - r_wheel, off)
        })
        .collect();
    wheel_pts.sort_by(|a, b| a.0.total_cmp(&b.0));

    if wheel_pts.is_empty() {
        loop_pts.push((front_z, front_y - r_front));
        loop_pts.push((rear_z, rear_y - r_rear));
    } else {
        // Mirror client TrackSplineSolver: insert catenary sag between drooped roadwheels
        // (gaps, trenches, airborne drops) while keeping the lower run taut on flat ground.
        let droop_norm_denom = travel_down.max(1.0);
        for k in 0..wheel_pts.len() {
            let (za, ya, off_a) = wheel_pts[k];
            loop_pts.push((za, ya));
            if k + 1 < wheel_pts.len() {
                let (zb, yb, off_b) = wheel_pts[k + 1];
                let droop_a = (-off_a).max(0.0) / droop_norm_denom;
                let droop_b = (-off_b).max(0.0) / droop_norm_denom;
                let span_sag = droop_a.min(droop_b).max(0.35 * droop_a.max(droop_b)) * 1.35;
                if span_sag > 0.08 {
                    loop_pts.push((0.5 * (za + zb), 0.5 * (ya + yb) - span_sag));
                }
            }
        }
    }

    // Rear end-drum arc: angle 0 = +Z rear, +PI/2 = +Y top, -PI/2 = -Y bottom.
    const SPROCKET_STEPS: usize = 6;
    for step in 0..=SPROCKET_STEPS {
        let t = step as f32 / SPROCKET_STEPS as f32;
        let angle = -0.35 * std::f32::consts::PI + t * (0.85 * std::f32::consts::PI);
        loop_pts.push((rear_z + r_rear * angle.cos(), rear_y + r_rear * angle.sin()));
    }

    // Upper return run from rear drum top to front drum top with catenary-like sag.
    const UPPER_STEPS: usize = 8;
    let start_y = rear_y + r_rear;
    let end_y = front_y + r_front;
    for step in 1..UPPER_STEPS {
        let t = step as f32 / UPPER_STEPS as f32;
        let z = rear_z + (front_z - rear_z) * t;
        let sag = 4.0 * t * (1.0 - t) * upper_sag;
        let y = start_y + (end_y - start_y) * t - sag;
        loop_pts.push((z, y));
    }

    // Front end-drum arc: +PI/2 (top) -> PI (-Z front) -> +1.35*PI (lower-front tangent).
    const IDLER_STEPS: usize = 7;
    for step in 0..=IDLER_STEPS {
        let t = step as f32 / IDLER_STEPS as f32;
        let angle = 0.5 * std::f32::consts::PI + t * (0.85 * std::f32::consts::PI);
        loop_pts.push((
            front_z + r_front * angle.cos(),
            front_y + r_front * angle.sin(),
        ));
    }

    let Some(first) = loop_pts.first().copied() else {
        return Vec::new();
    };
    let mut cum_len = Vec::with_capacity(loop_pts.len() + 1);
    cum_len.push(0.0_f32);
    let mut total_len = 0.0_f32;
    let mut seg_count = 0usize;

    for i in 0..loop_pts.len() {
        let a = loop_pts.get(i).copied().unwrap_or(first);
        let b = loop_pts.get(i + 1).copied().unwrap_or(first);
        let dz = b.0 - a.0;
        let dy = b.1 - a.1;
        let len = (dz * dz + dy * dy).sqrt();
        total_len += len;
        cum_len.push(total_len);
        seg_count += 1;
    }

    if !total_len.is_finite() || total_len <= 1e-4 || seg_count == 0 {
        return Vec::new();
    }

    let count = ((total_len / spacing).round() as usize).clamp(1, MAX_TRACK_LINKS);
    let actual_step = total_len / count as f32;
    let phase = if travel_distance.is_finite() {
        travel_distance.rem_euclid(total_len)
    } else {
        0.0
    };

    let mut poses = Vec::with_capacity(count);
    for k in 0..count {
        let s = (k as f32 * actual_step + phase).rem_euclid(total_len);
        let idx = cum_len
            .partition_point(|&c| c <= s)
            .saturating_sub(1)
            .min(seg_count - 1);

        let a = loop_pts.get(idx).copied().unwrap_or(first);
        let b = loop_pts.get(idx + 1).copied().unwrap_or(first);
        let s0 = cum_len.get(idx).copied().unwrap_or(0.0);
        let s1 = cum_len.get(idx + 1).copied().unwrap_or(total_len);
        let seg_len = (s1 - s0).max(1e-6);
        let u = ((s - s0) / seg_len).clamp(0.0, 1.0);

        let z = a.0 + (b.0 - a.0) * u;
        let y = a.1 + (b.1 - a.1) * u;
        let dz = (b.0 - a.0) / seg_len;
        let dy = (b.1 - a.1) / seg_len;
        let pitch_rad = dy.atan2(-dz);

        poses.push(TrackLinkPose {
            local_pos: Vec3::new(track_x, y, z),
            pitch_rad,
        });
    }

    poses
}

fn sanitize_radius(r: f32) -> f32 {
    if r.is_finite() { r.max(0.1) } else { 0.1 }
}

fn sanitize_coord(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector0_data::vehicle::parse_vehicle_spec;

    #[test]
    fn front_sprocket_track_pzh_2000_does_not_cross_into_figure_eight() {
        let raw = include_str!("../../../assets/vehicles/pzh_2000/pzh_2000.sector0.json");
        let spec = parse_vehicle_spec(raw).expect("parse pzh_2000 spec");
        let tracks = spec.tracks_left.as_ref().expect("pzh_2000 tracks_left");
        let links = solve_track_links(tracks, &[0.0; 7], 0.0);
        // Perimeter around Z=[-54..54], Y=[0.7..19.2] is ~265 u -> ~106 links (a twisted X-loop exceeds 380 u / 150 links).
        assert!(
            (95..=120).contains(&links.len()),
            "unexpected PzH 2000 link count: {}",
            links.len()
        );
        // No adjacent link should jump across the hull diagonally.
        for pair in links.windows(2) {
            let dist = (pair[1].local_pos - pair[0].local_pos).length();
            assert!(dist < 4.5, "adjacent link gap too large: {dist}");
        }
        // Upper run should stay above mid-height (Y > 14 u) between wheels (|Z| < 42 u).
        let mid_links_in_x_band = links
            .iter()
            .filter(|l| l.local_pos.z.abs() < 35.0 && l.local_pos.y > 4.0 && l.local_pos.y < 14.0)
            .count();
        assert_eq!(
            mid_links_in_x_band, 0,
            "found diagonal mid-height links indicating X-crossed track"
        );
    }
}
