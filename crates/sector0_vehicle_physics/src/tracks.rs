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

/// Computes the rest-pose closed track loop perimeter (in model units `u`) once for a side.
/// Pass the returned value into [`solve_track_links_into`] to avoid rebuilding the neutral loop every frame.
#[must_use]
pub fn compute_rest_track_len(side: &TrackSideDef) -> f32 {
    let spacing = side.link.link_spacing;
    if !spacing.is_finite() || spacing <= 1e-4 {
        return 0.0;
    }
    let geom = TrackSideGeom::from_def(side);
    let mut rest_loop = Vec::with_capacity(side.roadwheel_centers.len() * 3 + 32);
    build_track_loop(&side.roadwheel_centers, &[], &geom, &mut rest_loop);
    let mut total_len = 0.0_f32;
    if let Some(&first) = rest_loop.first() {
        for i in 0..rest_loop.len() {
            let a = rest_loop.get(i).copied().unwrap_or(first);
            let b = rest_loop.get(i + 1).copied().unwrap_or(first);
            total_len += (b.0 - a.0).hypot(b.1 - a.1);
        }
    }
    if total_len.is_finite() && total_len > 1e-4 {
        total_len
    } else {
        0.0
    }
}

/// Returns the constant link count for a side given its neutral rest perimeter.
#[must_use]
pub fn track_link_count(side: &TrackSideDef, rest_total_len: f32) -> usize {
    let spacing = side.link.link_spacing;
    if !spacing.is_finite() || spacing <= 1e-4 || !rest_total_len.is_finite() || rest_total_len <= 1e-4 {
        return 0;
    }
    ((rest_total_len / spacing).round() as usize).clamp(1, MAX_TRACK_LINKS)
}

/// Solves a closed-loop conforming track polyline around the idler, compressed roadwheels,
/// sprocket, and sagged upper return run, placing links at equal arc-length intervals shifted
/// by `travel_distance` (in model units `u`; positive moves forward along the upper run and
/// plants the lower run rearward relative to the hull).
pub fn solve_track_links(
    side: &TrackSideDef,
    wheel_offsets: &[f32],
    travel_distance: f32,
) -> Vec<TrackLinkPose> {
    let rest_len = compute_rest_track_len(side);
    let mut out = Vec::new();
    solve_track_links_into(side, wheel_offsets, travel_distance, rest_len, &mut out);
    out
}

/// Allocation-friendly solver writing link poses into `out`, reusing a cached `rest_total_len`
/// from [`compute_rest_track_len`] (passing `<= 0.0` computes it automatically).
pub fn solve_track_links_into(
    side: &TrackSideDef,
    wheel_offsets: &[f32],
    travel_distance: f32,
    cached_rest_len: f32,
    out: &mut Vec<TrackLinkPose>,
) {
    out.clear();
    let spacing = side.link.link_spacing;
    if !spacing.is_finite() || spacing <= 1e-4 {
        return;
    }

    let geom = TrackSideGeom::from_def(side);
    let rest_total_len = if cached_rest_len.is_finite() && cached_rest_len > 1e-4 {
        cached_rest_len
    } else {
        let l = compute_rest_track_len(side);
        if l <= 1e-4 {
            return;
        }
        l
    };

    let mut loop_pts: Vec<(f32, f32)> = Vec::with_capacity(side.roadwheel_centers.len() * 3 + 32);
    build_track_loop(&side.roadwheel_centers, wheel_offsets, &geom, &mut loop_pts);
    let (cum_len, total_len) = compute_cum_len(&loop_pts);
    if !total_len.is_finite() || total_len <= 1e-4 || loop_pts.is_empty() {
        return;
    }

    // Constant link count and normalized travel phase from neutral rest perimeter eliminate
    // revolution-amplified phase teleportation and dynamic link-count popping.
    let count = ((rest_total_len / spacing).round() as usize).clamp(1, MAX_TRACK_LINKS);
    let u_phase = if travel_distance.is_finite() {
        travel_distance.rem_euclid(rest_total_len) / rest_total_len
    } else {
        0.0
    };
    let half_link = 0.5 * geom.link_len.min(total_len * 0.25);

    out.reserve(count);
    let step_s = total_len / count as f32;
    let start_s = u_phase * total_len;
    let mut cur_center = 0usize;
    let mut cur_prev = 0usize;
    let mut cur_next = 0usize;
    for k in 0..count {
        let s = (start_s + k as f32 * step_s).rem_euclid(total_len);
        let (z, y) = sample_loop_cursor(&loop_pts, &cum_len, total_len, s, &mut cur_center);
        let (z_prev, y_prev) = sample_loop_cursor(
            &loop_pts,
            &cum_len,
            total_len,
            (s - half_link).rem_euclid(total_len),
            &mut cur_prev,
        );
        let (z_next, y_next) = sample_loop_cursor(
            &loop_pts,
            &cum_len,
            total_len,
            (s + half_link).rem_euclid(total_len),
            &mut cur_next,
        );
        let dz = z_next - z_prev;
        let dy = y_next - y_prev;
        let pitch_rad = if dz * dz + dy * dy > 1e-10 {
            dy.atan2(-dz)
        } else {
            0.0
        };

        out.push(TrackLinkPose {
            local_pos: Vec3::new(geom.track_x, y, z),
            pitch_rad,
        });
    }
}

/// War Thunder-style severed track solver: removes the upper return run and idler/sprocket wraps
/// to expose bare roadwheels, laying the snapped belt flat and crumpled beneath the wheels.
pub fn solve_broken_track_links(
    side: &TrackSideDef,
    wheel_offsets: &[f32],
) -> Vec<TrackLinkPose> {
    let mut out = Vec::new();
    solve_broken_track_links_into(side, wheel_offsets, &mut out);
    out
}

/// Allocation-friendly severed track solver writing link poses into `out`.
pub fn solve_broken_track_links_into(
    side: &TrackSideDef,
    wheel_offsets: &[f32],
    out: &mut Vec<TrackLinkPose>,
) {
    out.clear();
    let spacing = side.link.link_spacing;
    if !spacing.is_finite() || spacing <= 1e-4 {
        return;
    }
    let geom = TrackSideGeom::from_def(side);

    let mut wheel_pts: [(f32, f32); 16] = [(0.0, 0.0); 16];
    let mut w_count = 0usize;
    for (i, c) in side.roadwheel_centers.iter().take(16).enumerate() {
        let off = wheel_offsets
            .get(i)
            .copied()
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
            .clamp(-geom.travel_down, geom.travel_up);
        let wz = sanitize_coord(c[2], 0.0);
        let wy = sanitize_coord(c[1], 6.0) + off - geom.r_wheel;
        wheel_pts[w_count] = (wz, wy);
        w_count += 1;
    }
    let mut strip: [(f32, f32); 24] = [(0.0, 0.0); 24];
    let mut s_len = 0usize;
    if w_count == 0 {
        strip[0] = (geom.front_z, geom.half_t);
        strip[1] = (geom.rear_z, geom.half_t);
        s_len = 2;
    } else {
        wheel_pts[..w_count].sort_by(|a, b| a.0.total_cmp(&b.0));
        let front = wheel_pts[0];
        let rear = wheel_pts[w_count - 1];
        strip[s_len] = (front.0 - 12.0, front.1 + 1.1);
        s_len += 1;
        strip[s_len] = (front.0 - 7.5, front.1 + 0.15);
        s_len += 1;
        for &pt in &wheel_pts[..w_count] {
            strip[s_len] = pt;
            s_len += 1;
        }
        strip[s_len] = (rear.0 + 7.5, rear.1 + 0.2);
        s_len += 1;
        strip[s_len] = (rear.0 + 13.0, rear.1 + 1.4);
        s_len += 1;
        strip[s_len] = (rear.0 + 17.5, rear.1 + 0.35);
        s_len += 1;
    }

    let seg_count = s_len.saturating_sub(1);
    if seg_count == 0 {
        return;
    }
    let mut cum_len = [0.0_f32; 24];
    let mut total_len = 0.0_f32;
    for i in 0..seg_count {
        let a = strip[i];
        let b = strip[i + 1];
        total_len += (b.0 - a.0).hypot(b.1 - a.1);
        cum_len[i + 1] = total_len;
    }
    if !total_len.is_finite() || total_len <= 1e-4 {
        return;
    }

    let count = ((total_len / spacing).round() as usize).clamp(1, MAX_TRACK_LINKS);
    let actual_step = if count > 1 {
        total_len / (count - 1) as f32
    } else {
        0.0
    };
    out.reserve(count);
    let mut seg = 0usize;
    for k in 0..count {
        let s = (k as f32 * actual_step).min(total_len);
        while seg + 1 < seg_count && cum_len[seg + 1] < s {
            seg += 1;
        }
        let a = strip[seg];
        let b = strip[seg + 1];
        let s0 = cum_len[seg];
        let seg_len = (cum_len[seg + 1] - s0).max(1e-6);
        let u = ((s - s0) / seg_len).clamp(0.0, 1.0);
        let z = a.0 + (b.0 - a.0) * u;
        let y = a.1 + (b.1 - a.1) * u;
        let dz = (b.0 - a.0) / seg_len;
        let dy = (b.1 - a.1) / seg_len;
        out.push(TrackLinkPose {
            local_pos: Vec3::new(geom.track_x, y, z),
            pitch_rad: dy.atan2(-dz),
        });
    }
}

struct TrackSideGeom {
    track_x: f32,
    half_t: f32,
    link_len: f32,
    front_z: f32,
    front_y: f32,
    r_front: f32,
    rear_z: f32,
    rear_y: f32,
    r_rear: f32,
    r_wheel: f32,
    rest_bot_u: f32,
    travel_up: f32,
    travel_down: f32,
    upper_sag: f32,
}

impl TrackSideGeom {
    fn from_def(side: &TrackSideDef) -> Self {
        let track_x = sanitize_coord(side.idler_center[0], 0.0);
        let half_t = if side.link.size[1].is_finite() {
            side.link.size[1].max(0.0) * 0.5
        } else {
            0.0
        };
        let spacing = side.link.link_spacing;
        let link_len = if side.link.size[2].is_finite() && side.link.size[2] > 1e-4 {
            side.link.size[2]
        } else {
            spacing
        };
        let r_idler = sanitize_radius(side.idler_radius) + half_t;
        let r_sprocket = sanitize_radius(side.sprocket_radius) + half_t;
        let r_wheel = sanitize_radius(side.roadwheel_radius) + half_t;
        let rest_bot_u = side.roadwheel_centers.first().map_or(0.0, |c0| {
            if c0[1].is_finite() {
                c0[1] - (r_wheel + half_t)
            } else {
                0.0
            }
        });

        let iz = sanitize_coord(side.idler_center[2], -50.0);
        let iy = sanitize_coord(side.idler_center[1], 14.0);
        let sz = sanitize_coord(side.sprocket_center[2], 50.0);
        let sy = sanitize_coord(side.sprocket_center[1], 14.0);
        // Order end-drums by hull Z (-Z front, +Z rear) so both rear-sprocket hulls
        // and front-sprocket hulls (e.g. PzH 2000) build a non-crossing closed loop.
        let (front_z, front_y, r_front, rear_z, rear_y, r_rear) = if iz <= sz {
            (iz, iy, r_idler, sz, sy, r_sprocket)
        } else {
            (sz, sy, r_sprocket, iz, iy, r_idler)
        };
        Self {
            track_x,
            half_t,
            link_len,
            front_z,
            front_y,
            r_front,
            rear_z,
            rear_y,
            r_rear,
            r_wheel,
            rest_bot_u,
            travel_up: if side.suspension_travel_up.is_finite() {
                side.suspension_travel_up.max(0.0)
            } else {
                0.0
            },
            travel_down: if side.suspension_travel_down.is_finite() {
                side.suspension_travel_down.max(0.0)
            } else {
                0.0
            },
            upper_sag: if side.upper_sag.is_finite() {
                side.upper_sag.max(0.0)
            } else {
                0.0
            },
        }
    }
}

/// Outward normal angle (radians, 0 = +Z rear, +PI/2 = +Y top, -PI/2 = -Y bottom) for the lower
/// external tangent from circle `(z1, y1, r1)` to `(z2, y2, r2)` where `z1 < z2`.
#[inline]
fn lower_external_tangent_angle(z1: f32, y1: f32, r1: f32, z2: f32, y2: f32, r2: f32) -> f32 {
    let dz = z2 - z1;
    let dy = y2 - y1;
    let d = dz.hypot(dy);
    if d <= 1e-4 {
        return -std::f32::consts::FRAC_PI_2;
    }
    let phi = dy.atan2(dz);
    let cos_rel = ((r1 - r2) / d).clamp(-0.98, 0.98);
    phi - cos_rel.acos()
}

/// Outward normal angle (radians, 0 = +Z rear, +PI/2 = +Y top) for the upper external tangent
/// from circle `(z1, y1, r1)` to `(z2, y2, r2)` where `z1 < z2`.
#[inline]
fn upper_external_tangent_angle(z1: f32, y1: f32, r1: f32, z2: f32, y2: f32, r2: f32) -> f32 {
    let dz = z2 - z1;
    let dy = y2 - y1;
    let d = dz.hypot(dy);
    if d <= 1e-4 {
        return std::f32::consts::FRAC_PI_2;
    }
    let phi = dy.atan2(dz);
    let cos_rel = ((r1 - r2) / d).clamp(-0.98, 0.98);
    phi + cos_rel.acos()
}

fn build_track_loop(
    roadwheel_centers: &[[f32; 3]],
    wheel_offsets: &[f32],
    g: &TrackSideGeom,
    loop_pts: &mut Vec<(f32, f32)>,
) {
    loop_pts.clear();
    // Closed loop in (z, y) order:
    // 1. Lower roadwheel run (front -Z -> rear +Z) with exact drum-to-wheel external tangents
    // 2. Rear drum arc (lower tangent -> rear -> top)
    // 3. Upper sagged return run (rear +Z -> front -Z)
    // 4. Front drum arc (top -> front -> lower tangent)
    let mut wheel_buf: [(f32, f32, f32); 16] = [(0.0, 0.0, 0.0); 16];
    let w_count = roadwheel_centers.len().min(16);
    for (i, c) in roadwheel_centers.iter().take(w_count).enumerate() {
        let off = wheel_offsets
            .get(i)
            .copied()
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
            .clamp(-g.travel_down, g.travel_up);
        let wz = sanitize_coord(c[2], 0.0);
        let wy_center = sanitize_coord(c[1], 6.0) + off;
        wheel_buf[i] = (wz, wy_center, off);
    }
    let wheel_pts = &mut wheel_buf[..w_count];
    wheel_pts.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut rear_drum_start_angle = -0.35 * std::f32::consts::PI;
    let mut front_drum_end_angle = 1.35 * std::f32::consts::PI;

    if wheel_pts.is_empty() {
        push_unique_pt(loop_pts, (g.front_z, g.front_y - g.r_front));
        push_unique_pt(loop_pts, (g.rear_z, g.rear_y - g.r_rear));
    } else {
        // Compute exact external tangent angles to front/rear end drums so chords never cut into
        // the front/rear roadwheels or end drums at any suspension compression or droop.
        let (z0, cy0, _) = wheel_pts[0];
        let theta_front = lower_external_tangent_angle(
            g.front_z, g.front_y, g.r_front, z0, cy0, g.r_wheel,
        );
        // Normalize into [PI, 1.5*PI] for front drum arc continuation from +PI/2 -> PI -> lower.
        let mut front_end = theta_front;
        while front_end < std::f32::consts::PI {
            front_end += std::f32::consts::TAU;
        }
        front_drum_end_angle = front_end.clamp(1.05 * std::f32::consts::PI, 1.50 * std::f32::consts::PI);

        // Wrap front roadwheel smoothly from front tangent angle down to bottom-dead-center (-PI/2).
        let wheel0_start = front_drum_end_angle - std::f32::consts::TAU;
        let wheel0_end = -std::f32::consts::FRAC_PI_2;
        if wheel0_start < wheel0_end - 0.04 {
            const WRAP_STEPS: usize = 3;
            for step in 0..WRAP_STEPS {
                let t = step as f32 / WRAP_STEPS as f32;
                let a = wheel0_start + (wheel0_end - wheel0_start) * t;
                push_unique_pt(
                    loop_pts,
                    (z0 + g.r_wheel * a.cos(), cy0 + g.r_wheel * a.sin()),
                );
            }
        }

        // Symmetric exact point-to-circle lower tangent wrapping + smart tension/contact-aware
        // catenary sag (zero sag on flat ground and bridged curbs; smooth droop sag over trenches).
        let droop_deadzone = 0.45_f32;
        let droop_norm_denom = (g.travel_down - g.rest_bot_u.max(0.0) - droop_deadzone).max(1.0);
        for k in 0..wheel_pts.len() {
            let (za, cya, off_a) = wheel_pts[k];
            let pt_a = (za, cya - g.r_wheel);
            push_unique_pt(loop_pts, pt_a);
            if k + 1 < wheel_pts.len() {
                let (zb, cyb, off_b) = wheel_pts[k + 1];
                let pt_b = (zb, cyb - g.r_wheel);
                let dz = zb - za;
                let dy = cyb - cya;
                let abs_dy = dy.abs();
                let rel_a = off_a + g.rest_bot_u;
                let rel_b = off_b + g.rest_bot_u;
                let droop_a = (((-rel_a) - droop_deadzone).max(0.0) / droop_norm_denom).clamp(0.0, 1.0);
                let droop_b = (((-rel_b) - droop_deadzone).max(0.0) / droop_norm_denom).clamp(0.0, 1.0);
                let span_sag = droop_a.min(droop_b).max(0.35 * droop_a.max(droop_b)) * 1.35;
                let sag_taper = smoothstep(3.0, 0.5, abs_dy);
                let tension_taper = smoothstep(1.2, 0.0, rel_a.max(rel_b));
                let effective_sag = span_sag * sag_taper * tension_taper;

                if dz > 1e-4 {
                    let max_cos = (dz * 0.90 / g.r_wheel).min(0.92);
                    let ang_guard = max_cos.acos().max(0.15);
                    if dy < 0.0 {
                        let min_theta_b = (-std::f32::consts::PI + ang_guard)
                            .min(-std::f32::consts::FRAC_PI_2);
                        let theta_b =
                            lower_external_tangent_angle(pt_a.0, pt_a.1, 0.0, zb, cyb, g.r_wheel)
                                .clamp(min_theta_b, -std::f32::consts::FRAC_PI_2);
                        let tan_b = (
                            zb + g.r_wheel * theta_b.cos(),
                            cyb + g.r_wheel * theta_b.sin(),
                        );
                        let mid_theta_b = 0.5 * (theta_b - std::f32::consts::FRAC_PI_2);
                        let wrap_b = (
                            zb + g.r_wheel * mid_theta_b.cos(),
                            cyb + g.r_wheel * mid_theta_b.sin(),
                        );
                        push_unique_pt(
                            loop_pts,
                            (
                                0.5 * (pt_a.0 + tan_b.0),
                                0.5 * (pt_a.1 + tan_b.1) - effective_sag,
                            ),
                        );
                        push_unique_pt(loop_pts, tan_b);
                        push_unique_pt(loop_pts, wrap_b);
                    } else {
                        let max_theta_a = (-ang_guard).max(-std::f32::consts::FRAC_PI_2);
                        let theta_a =
                            lower_external_tangent_angle(za, cya, g.r_wheel, pt_b.0, pt_b.1, 0.0)
                                .clamp(-std::f32::consts::FRAC_PI_2, max_theta_a);
                        let tan_a = (
                            za + g.r_wheel * theta_a.cos(),
                            cya + g.r_wheel * theta_a.sin(),
                        );
                        let mid_theta_a = 0.5 * (-std::f32::consts::FRAC_PI_2 + theta_a);
                        let wrap_a = (
                            za + g.r_wheel * mid_theta_a.cos(),
                            cya + g.r_wheel * mid_theta_a.sin(),
                        );
                        push_unique_pt(loop_pts, wrap_a);
                        push_unique_pt(loop_pts, tan_a);
                        push_unique_pt(
                            loop_pts,
                            (
                                0.5 * (tan_a.0 + pt_b.0),
                                0.5 * (tan_a.1 + pt_b.1) - effective_sag,
                            ),
                        );
                    }
                } else {
                    push_unique_pt(
                        loop_pts,
                        (
                            0.5 * (pt_a.0 + pt_b.0),
                            0.5 * (pt_a.1 + pt_b.1) - effective_sag,
                        ),
                    );
                }
            }
        }

        // Wrap rear roadwheel smoothly from bottom-dead-center (-PI/2) up to rear drum tangent angle.
        let (zn, cyn, _) = wheel_pts[wheel_pts.len() - 1];
        let theta_rear = lower_external_tangent_angle(
            zn, cyn, g.r_wheel, g.rear_z, g.rear_y, g.r_rear,
        );
        rear_drum_start_angle =
            theta_rear.clamp(-std::f32::consts::FRAC_PI_2, -0.05 * std::f32::consts::PI);
        if rear_drum_start_angle > -std::f32::consts::FRAC_PI_2 + 0.04 {
            const WRAP_STEPS: usize = 3;
            for step in 1..=WRAP_STEPS {
                let t = step as f32 / WRAP_STEPS as f32;
                let a = -std::f32::consts::FRAC_PI_2
                    + (rear_drum_start_angle + std::f32::consts::FRAC_PI_2) * t;
                push_unique_pt(
                    loop_pts,
                    (zn + g.r_wheel * a.cos(), cyn + g.r_wheel * a.sin()),
                );
            }
        }
    }

    // Symmetric upper external tangent & equal-step end-drum wraps so return-roller geometry
    // stays tangent to both sprocket and idler drums regardless of radius/height differences.
    const END_DRUM_STEPS: usize = 7;
    let upper_angle = upper_external_tangent_angle(
        g.front_z, g.front_y, g.r_front, g.rear_z, g.rear_y, g.r_rear,
    )
    .clamp(0.35 * std::f32::consts::PI, 0.65 * std::f32::consts::PI);

    // Rear end-drum arc: rear_drum_start_angle -> 0 (+Z rear) -> upper_angle (upper tangent).
    let rear_span = upper_angle - rear_drum_start_angle;
    for step in 0..=END_DRUM_STEPS {
        let t = step as f32 / END_DRUM_STEPS as f32;
        let angle = rear_drum_start_angle + t * rear_span;
        push_unique_pt(
            loop_pts,
            (
                g.rear_z + g.r_rear * angle.cos(),
                g.rear_y + g.r_rear * angle.sin(),
            ),
        );
    }

    // Upper return run from rear drum upper tangent to front drum upper tangent with catenary sag.
    const UPPER_STEPS: usize = 8;
    let start_z = g.rear_z + g.r_rear * upper_angle.cos();
    let start_y = g.rear_y + g.r_rear * upper_angle.sin();
    let end_z = g.front_z + g.r_front * upper_angle.cos();
    let end_y = g.front_y + g.r_front * upper_angle.sin();
    for step in 1..UPPER_STEPS {
        let t = step as f32 / UPPER_STEPS as f32;
        let z = start_z + (end_z - start_z) * t;
        let sag = 4.0 * t * (1.0 - t) * g.upper_sag;
        let y = start_y + (end_y - start_y) * t - sag;
        push_unique_pt(loop_pts, (z, y));
    }

    // Front end-drum arc: upper_angle (top) -> PI (-Z front) -> front_drum_end_angle (lower tangent).
    let front_span = front_drum_end_angle - upper_angle;
    for step in 0..=END_DRUM_STEPS {
        let t = step as f32 / END_DRUM_STEPS as f32;
        let angle = upper_angle + t * front_span;
        push_unique_pt(
            loop_pts,
            (
                g.front_z + g.r_front * angle.cos(),
                g.front_y + g.r_front * angle.sin(),
            ),
        );
    }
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

fn sample_loop_cursor(
    loop_pts: &[(f32, f32)],
    cum_len: &[f32],
    total_len: f32,
    wrapped: f32,
    cursor: &mut usize,
) -> (f32, f32) {
    let Some(&first) = loop_pts.first() else {
        return (0.0, 0.0);
    };
    let seg_count = loop_pts.len();
    let mut idx = (*cursor).min(seg_count - 1);
    if cum_len.get(idx).copied().unwrap_or(0.0) > wrapped {
        idx = cum_len
            .partition_point(|&c| c <= wrapped)
            .saturating_sub(1)
            .min(seg_count - 1);
    } else {
        while idx + 1 < seg_count && cum_len.get(idx + 1).copied().unwrap_or(total_len) <= wrapped {
            idx += 1;
        }
    }
    *cursor = idx;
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

    #[test]
    fn all_tracked_specs_wrap_end_wheels_cleanly_and_support_broken_tracks() {
        let specs = [
            ("abrams", include_str!("../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json")),
            ("t90m", include_str!("../../../assets/vehicles/t90m_proryv/t90m_proryv.sector0.json")),
            ("t72b3", include_str!("../../../assets/vehicles/t72b3/t72b3.sector0.json")),
            ("t55am", include_str!("../../../assets/vehicles/t55am/t55am.sector0.json")),
            ("leopard", include_str!("../../../assets/vehicles/leopard_2a7v/leopard_2a7v.sector0.json")),
            ("msta_s", include_str!("../../../assets/vehicles/msta_s_2s19m2/msta_s_2s19m2.sector0.json")),
            ("pzh2000", include_str!("../../../assets/vehicles/pzh_2000/pzh_2000.sector0.json")),
        ];
        for (name, raw) in specs {
            let spec = parse_vehicle_spec(raw).expect("parse spec");
            let side = spec.tracks_left.as_ref().expect("tracks_left");
            let g = TrackSideGeom::from_def(side);
            let rest_len = compute_rest_track_len(side);
            assert!(rest_len > 150.0, "{name}: rest_len={rest_len}");

            for (label, offsets) in [
                ("rest", vec![0.0_f32; side.roadwheel_centers.len()]),
                ("droop", vec![-side.suspension_travel_down; side.roadwheel_centers.len()]),
            ] {
                let mut links = Vec::new();
                solve_track_links_into(side, &offsets, 42.0, rest_len, &mut links);
                assert_eq!(links.len(), track_link_count(side, rest_len));
                // Every link center must stay outside front & rear roadwheel inner radii.
                let first_c = side.roadwheel_centers.first().expect("first wheel");
                let last_c = side.roadwheel_centers.last().expect("last wheel");
                let first_y = first_c[1] + offsets[0];
                let last_y = last_c[1] + offsets[offsets.len() - 1];
                for lp in &links {
                    let df = (lp.local_pos.z - first_c[2]).hypot(lp.local_pos.y - first_y);
                    let dr = (lp.local_pos.z - last_c[2]).hypot(lp.local_pos.y - last_y);
                    assert!(
                        df >= g.r_wheel - 0.18,
                        "{name} ({label}): link penetrated front wheel: dist={df:.2} < {:.2}",
                        g.r_wheel
                    );
                    assert!(
                        dr >= g.r_wheel - 0.18,
                        "{name} ({label}): link penetrated rear wheel: dist={dr:.2} < {:.2}",
                        g.r_wheel
                    );
                }
            }

            let broken = solve_broken_track_links(side, &vec![0.0_f32; side.roadwheel_centers.len()]);
            assert!(
                !broken.is_empty() && broken.len() < track_link_count(side, rest_len),
                "{name}: broken track should have fewer links than intact loop"
            );
            assert!(
                broken.iter().all(|l| l.local_pos.y < 10.0),
                "{name}: broken track links should lie low beneath roadwheels"
            );
        }
    }
}
