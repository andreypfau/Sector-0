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
    let link_len = if side.link.size[2].is_finite() && side.link.size[2] > 1e-4 {
        side.link.size[2]
    } else {
        spacing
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

    let rest_loop = build_track_loop(
        &side.roadwheel_centers,
        &[],
        front_z,
        front_y,
        r_front,
        rear_z,
        rear_y,
        r_rear,
        r_wheel,
        travel_up,
        travel_down,
        upper_sag,
    );
    let (_, rest_total_len) = compute_cum_len(&rest_loop);
    if !rest_total_len.is_finite() || rest_total_len <= 1e-4 {
        return Vec::new();
    }

    let loop_pts = build_track_loop(
        &side.roadwheel_centers,
        wheel_offsets,
        front_z,
        front_y,
        r_front,
        rear_z,
        rear_y,
        r_rear,
        r_wheel,
        travel_up,
        travel_down,
        upper_sag,
    );
    let (cum_len, total_len) = compute_cum_len(&loop_pts);
    if !total_len.is_finite() || total_len <= 1e-4 || loop_pts.is_empty() {
        return Vec::new();
    }

    // Constant link count and normalized travel phase from neutral rest perimeter eliminate
    // revolution-amplified phase teleportation and dynamic link-count popping.
    let count = ((rest_total_len / spacing).round() as usize).clamp(1, MAX_TRACK_LINKS);
    let u_phase = if travel_distance.is_finite() {
        travel_distance.rem_euclid(rest_total_len) / rest_total_len
    } else {
        0.0
    };
    let half_link = 0.5 * link_len.min(total_len * 0.25);

    let mut poses = Vec::with_capacity(count);
    for k in 0..count {
        let u_link = (k as f32 / count as f32 + u_phase).rem_euclid(1.0);
        let s = u_link * total_len;
        let (z, y) = sample_loop(&loop_pts, &cum_len, total_len, s);
        let (z_prev, y_prev) = sample_loop(&loop_pts, &cum_len, total_len, s - half_link);
        let (z_next, y_next) = sample_loop(&loop_pts, &cum_len, total_len, s + half_link);
        let dz = z_next - z_prev;
        let dy = y_next - y_prev;
        let pitch_rad = if dz * dz + dy * dy > 1e-10 {
            dy.atan2(-dz)
        } else {
            0.0
        };

        poses.push(TrackLinkPose {
            local_pos: Vec3::new(track_x, y, z),
            pitch_rad,
        });
    }

    poses
}

#[allow(clippy::too_many_arguments)]
fn build_track_loop(
    roadwheel_centers: &[[f32; 3]],
    wheel_offsets: &[f32],
    front_z: f32,
    front_y: f32,
    r_front: f32,
    rear_z: f32,
    rear_y: f32,
    r_rear: f32,
    r_wheel: f32,
    travel_up: f32,
    travel_down: f32,
    upper_sag: f32,
) -> Vec<(f32, f32)> {
    // Closed loop in (z, y) order:
    // 1. Lower roadwheel run (front -Z -> rear +Z)
    // 2. Rear drum arc (bottom -> rear -> top)
    // 3. Upper sagged return run (rear +Z -> front -Z)
    // 4. Front drum arc (top -> front -> bottom)
    let mut loop_pts: Vec<(f32, f32)> = Vec::with_capacity(roadwheel_centers.len() * 3 + 24);

    let mut wheel_pts: Vec<(f32, f32, f32)> = roadwheel_centers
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
            let wy_center = sanitize_coord(c[1], 6.0) + off;
            (wz, wy_center, off)
        })
        .collect();
    wheel_pts.sort_by(|a, b| a.0.total_cmp(&b.0));

    if wheel_pts.is_empty() {
        push_unique_pt(&mut loop_pts, (front_z, front_y - r_front));
        push_unique_pt(&mut loop_pts, (rear_z, rear_y - r_rear));
    } else {
        // Threshold-free circle-to-circle external lower tangent on the lower wheel plus
        // smoothstepped catenary sag taper so adjacent wheel height changes are C0/C1 smooth.
        let droop_norm_denom = travel_down.max(1.0);
        for k in 0..wheel_pts.len() {
            let (za, cya, off_a) = wheel_pts[k];
            let pt_a = (za, cya - r_wheel);
            push_unique_pt(&mut loop_pts, pt_a);
            if k + 1 < wheel_pts.len() {
                let (zb, cyb, off_b) = wheel_pts[k + 1];
                let pt_b = (zb, cyb - r_wheel);
                let dz = zb - za;
                let dy = cyb - cya;
                let abs_dy = dy.abs();
                let droop_a = (-off_a).max(0.0) / droop_norm_denom;
                let droop_b = (-off_b).max(0.0) / droop_norm_denom;
                let span_sag = droop_a.min(droop_b).max(0.35 * droop_a.max(droop_b)) * 1.35;
                let sag_taper = smoothstep(3.0, 0.5, abs_dy);
                let effective_sag = span_sag * sag_taper;

                if dz > 1e-4 {
                    let span_len = dz.hypot(dy);
                    let tan_dz = (r_wheel * abs_dy / span_len).min(dz * 0.45);
                    let tan_dy = (r_wheel * r_wheel - tan_dz * tan_dz).max(0.0).sqrt();
                    if dy < 0.0 {
                        let tan_b = (zb - tan_dz, cyb - tan_dy);
                        push_unique_pt(
                            &mut loop_pts,
                            (
                                0.5 * (pt_a.0 + tan_b.0),
                                0.5 * (pt_a.1 + tan_b.1) - effective_sag,
                            ),
                        );
                        push_unique_pt(&mut loop_pts, tan_b);
                    } else {
                        let tan_a = (za + tan_dz, cya - tan_dy);
                        push_unique_pt(&mut loop_pts, tan_a);
                        push_unique_pt(
                            &mut loop_pts,
                            (
                                0.5 * (tan_a.0 + pt_b.0),
                                0.5 * (tan_a.1 + pt_b.1) - effective_sag,
                            ),
                        );
                    }
                } else {
                    push_unique_pt(
                        &mut loop_pts,
                        (
                            0.5 * (pt_a.0 + pt_b.0),
                            0.5 * (pt_a.1 + pt_b.1) - effective_sag,
                        ),
                    );
                }
            }
        }
    }

    // Rear end-drum arc: angle 0 = +Z rear, +PI/2 = +Y top, -PI/2 = -Y bottom.
    const SPROCKET_STEPS: usize = 6;
    for step in 0..=SPROCKET_STEPS {
        let t = step as f32 / SPROCKET_STEPS as f32;
        let angle = -0.35 * std::f32::consts::PI + t * (0.85 * std::f32::consts::PI);
        push_unique_pt(
            &mut loop_pts,
            (rear_z + r_rear * angle.cos(), rear_y + r_rear * angle.sin()),
        );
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
        push_unique_pt(&mut loop_pts, (z, y));
    }

    // Front end-drum arc: +PI/2 (top) -> PI (-Z front) -> +1.35*PI (lower-front tangent).
    const IDLER_STEPS: usize = 7;
    for step in 0..=IDLER_STEPS {
        let t = step as f32 / IDLER_STEPS as f32;
        let angle = 0.5 * std::f32::consts::PI + t * (0.85 * std::f32::consts::PI);
        push_unique_pt(
            &mut loop_pts,
            (
                front_z + r_front * angle.cos(),
                front_y + r_front * angle.sin(),
            ),
        );
    }

    loop_pts
}

fn push_unique_pt(pts: &mut Vec<(f32, f32)>, pt: (f32, f32)) {
    if let Some(&last) = pts.last()
        && (pt.0 - last.0).hypot(pt.1 - last.1) <= 1e-4
    {
        return;
    }
    pts.push(pt);
}

fn compute_cum_len(loop_pts: &[(f32, f32)]) -> (Vec<f32>, f32) {
    let Some(&first) = loop_pts.first() else {
        return (Vec::new(), 0.0);
    };
    let mut cum_len = Vec::with_capacity(loop_pts.len() + 1);
    cum_len.push(0.0_f32);
    let mut total_len = 0.0_f32;
    for i in 0..loop_pts.len() {
        let a = loop_pts.get(i).copied().unwrap_or(first);
        let b = loop_pts.get(i + 1).copied().unwrap_or(first);
        total_len += (b.0 - a.0).hypot(b.1 - a.1);
        cum_len.push(total_len);
    }
    (cum_len, total_len)
}

fn sample_loop(loop_pts: &[(f32, f32)], cum_len: &[f32], total_len: f32, s: f32) -> (f32, f32) {
    let Some(&first) = loop_pts.first() else {
        return (0.0, 0.0);
    };
    let seg_count = loop_pts.len();
    let wrapped = s.rem_euclid(total_len);
    let idx = cum_len
        .partition_point(|&c| c <= wrapped)
        .saturating_sub(1)
        .min(seg_count - 1);
    let a = loop_pts.get(idx).copied().unwrap_or(first);
    let b = loop_pts.get(idx + 1).copied().unwrap_or(first);
    let s0 = cum_len.get(idx).copied().unwrap_or(0.0);
    let s1 = cum_len.get(idx + 1).copied().unwrap_or(total_len);
    let seg_len = (s1 - s0).max(1e-6);
    let u = ((wrapped - s0) / seg_len).clamp(0.0, 1.0);
    (a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let span = edge1 - edge0;
    if !span.is_finite() || span.abs() < 1e-6 || !x.is_finite() {
        return 0.0;
    }
    let t = ((x - edge0) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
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

    #[test]
    fn long_travel_and_steep_wheel_deltas_keep_constant_count_and_smooth_pose() {
        let raw = include_str!(
            "../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json"
        );
        let spec = parse_vehicle_spec(raw).expect("parse abrams spec");
        let side = spec.tracks_left.as_ref().expect("abrams tracks_left");

        let neutral = vec![0.0_f32; side.roadwheel_centers.len()];
        let rest = solve_track_links(side, &neutral, 8500.0);
        let bump = [0.0, 2.0, 3.0, 1.5, 0.0, 0.0, 0.0];
        let bumped = solve_track_links(side, &bump, 8500.0);
        assert_eq!(rest.len(), bumped.len());
        let max_upper_shift = rest
            .iter()
            .zip(bumped.iter())
            .filter(|(a, _)| a.local_pos.y > 16.0)
            .map(|(a, b)| (b.local_pos - a.local_pos).length())
            .fold(0.0_f32, f32::max);
        assert!(
            max_upper_shift < 0.5,
            "upper run shifted {max_upper_shift:.3} u at 8500 u travel"
        );

        let mut offsets = [0.0_f32; 7];
        offsets[3] = -2.0;
        offsets[2] = -2.0;
        let mut prev = solve_track_links(side, &offsets, 123.4);
        let mut max_pos_jump = 0.0_f32;
        let mut max_pitch_jump = 0.0_f32;
        for step in 1..=80 {
            offsets[2] = -2.0 + step as f32 * 0.05;
            let cur = solve_track_links(side, &offsets, 123.4);
            assert_eq!(prev.len(), cur.len());
            for (a, b) in prev.iter().zip(cur.iter()) {
                max_pos_jump = max_pos_jump.max((b.local_pos - a.local_pos).length());
                let dp = (b.pitch_rad - a.pitch_rad)
                    .sin()
                    .atan2((b.pitch_rad - a.pitch_rad).cos())
                    .abs();
                max_pitch_jump = max_pitch_jump.max(dp);
            }
            prev = cur;
        }
        assert!(
            max_pos_jump < 0.15,
            "link position jumped {max_pos_jump:.3} u"
        );
        assert!(
            max_pitch_jump < 0.08,
            "link pitch jumped {max_pitch_jump:.4} rad"
        );
    }
}
