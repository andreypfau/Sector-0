struct VfxUniforms {
    clip_from_relative: mat4x4<f32>,
    relative_from_clip: mat4x4<f32>,
    cam_right: vec4<f32>,
    cam_up: vec4<f32>,
    cam_pos_time: vec4<f32>,       // xyz = camera_offset, w = time_sec
    viewport: vec4<f32>,           // x = vp_w, y = vp_h
    fog_color_density: vec4<f32>,  // rgb = linear fog color, w = effective smoke fog density
};

struct ParticleInstanceGpu {
    // xyz = section-relative position, w = radius (half-width for directional ribbons)
    pos_size: vec4<f32>,
    // rgb = linear HDR color (> 1.0 triggers bloom), w = alpha
    color_alpha: vec4<f32>,
    // x = kind (0=smoke, 1=fireball, 2=ring, 3=spark, 4=voxel_clod, 5=tracer, 6=flame_jet),
    // y = rot_rad, z = age_01, w = soft_fade_m
    info: vec4<f32>,
    // xyz = world unit axis for directional ribbons (tracer / flame_jet), w = half_length_m (>0 enables ribbon)
    axis_len: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: VfxUniforms;
@group(0) @binding(1) var<storage, read> particles: array<ParticleInstanceGpu>;
@group(0) @binding(2) var depth_tex: texture_depth_2d;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color_alpha: vec4<f32>,
    @location(2) @interpolate(flat) info: vec4<f32>,
    @location(3) world_rel: vec3<f32>,
    @location(4) @interpolate(flat) streak: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, @builtin(instance_index) inst_idx: u32) -> VsOut {
    let corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    let c = corners[vid % 6u];
    let p = particles[inst_idx];

    var world_rel: vec3<f32>;
    if (p.info.x == 9.0) {
        world_rel = p.pos_size.xyz + vec3<f32>(c.x, 0.0, c.y) * p.pos_size.w;
    } else if (p.axis_len.w > 0.001) {
        // View-aligned directional ribbon along axis_len.xyz (tracer streaks & muzzle flame fins).
        let axis_len_v = length(p.axis_len.xyz);
        let axis = select(vec3<f32>(0.0, 0.0, -1.0), p.axis_len.xyz / max(axis_len_v, 0.0001), axis_len_v > 0.0001);
        let to_cam_raw = u.cam_pos_time.xyz - p.pos_size.xyz;
        let to_cam_len = length(to_cam_raw);
        let to_cam = select(vec3<f32>(0.0, 0.0, 1.0), to_cam_raw / max(to_cam_len, 0.0001), to_cam_len > 0.0001);
        var side = cross(to_cam, axis);
        let side_len = length(side);
        if (side_len < 0.001) {
            side = u.cam_right.xyz;
        } else {
            side = side / side_len;
        }
        var half_w = p.pos_size.w;
        var along_vec = axis * p.axis_len.w;
        if (p.info.x > 4.5 && p.info.x < 5.5) {
            // Keep tracer/bullet ribbons at >= 1.65 px half-width across mid-range distances (15-150 m)
            // without bloating close-range shots or distant trajectories.
            let center_clip = u.clip_from_relative * vec4<f32>(p.pos_size.xyz, 1.0);
            if (center_clip.w > 0.05) {
                let side_clip = u.clip_from_relative * vec4<f32>(side, 0.0);
                let inv_w = 1.0 / center_clip.w;
                let d_ndc = (side_clip.xy - center_clip.xy * (side_clip.w * inv_w)) * inv_w;
                let vp = max(u.viewport.xy, vec2<f32>(1.0, 1.0));
                let px_per_m = length(d_ndc * (0.5 * vp));
                if (px_per_m > 0.001) {
                    let min_half_w = clamp(1.65 / px_per_m, 0.0, 0.36);
                    half_w = max(half_w, min_half_w);
                }
            }
            // Keep end-on downrange shots visible instead of collapsing to sub-pixel length.
            let view_axis_raw = cross(side, to_cam);
            let view_axis_len = length(view_axis_raw);
            let view_axis = select(u.cam_up.xyz, view_axis_raw / max(view_axis_len, 0.0001), view_axis_len > 0.001);
            let end_on = clamp(abs(dot(to_cam, axis)), 0.0, 1.0);
            along_vec = along_vec + view_axis * (half_w * 1.45 * end_on * end_on);
        }
        world_rel = p.pos_size.xyz + along_vec * c.x + side * (c.y * half_w);
    } else {
        let ca = cos(p.info.y);
        let sa = sin(p.info.y);
        let rc = vec2<f32>(c.x * ca - c.y * sa, c.x * sa + c.y * ca);
        world_rel = p.pos_size.xyz + (u.cam_right.xyz * rc.x + u.cam_up.xyz * rc.y) * p.pos_size.w;
    }

    var out: VsOut;
    out.clip_pos = u.clip_from_relative * vec4<f32>(world_rel, 1.0);
    out.uv = c * 0.5 + vec2<f32>(0.5, 0.5);
    out.color_alpha = p.color_alpha;
    out.info = p.info;
    out.world_rel = world_rel;
    out.streak = select(0.0, 1.0, p.axis_len.w > 0.001);
    return out;
}

fn voxel_hash21(p: vec2<f32>) -> f32 {
    let p3 = fract(vec3<f32>(p.xyx) * 0.1031);
    let d = dot(p3, p3.yzx + vec3<f32>(33.33));
    return fract((p3.x + p3.y) * d);
}

fn voxel_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = voxel_hash21(i);
    let b = voxel_hash21(i + vec2<f32>(1.0, 0.0));
    let c = voxel_hash21(i + vec2<f32>(0.0, 1.0));
    let d = voxel_hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn voxel_fbm(p: vec2<f32>) -> f32 {
    return voxel_noise(p * 3.1) * 0.55
        + voxel_noise(p * 6.4 + vec2<f32>(11.3, 7.1)) * 0.30
        + voxel_noise(p * 12.0 + vec2<f32>(4.7, 19.2)) * 0.15;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let kind = u32(in.info.x + 0.5);
    let p = (in.uv - vec2<f32>(0.5, 0.5)) * 2.0;
    let d = length(p);
    let rot = in.info.y;
    let age_01 = in.info.z;

    var shape = 0.0;
    var col = in.color_alpha.rgb;

    if (kind == 7u) {
        // Minecraft / Sector-0 pixel-art raindrop streak: crisp stepped vertical pixels with brighter lower head.
        let px = floor(in.uv * vec2<f32>(8.0, 2.0));
        let u_step = (px.x + 0.5) / 8.0;
        let head = select(0.0, 1.0, px.x >= 5.5);
        let tail = smoothstep(0.0, 0.35, u_step);
        let across = select(0.62, 1.0, abs(p.y) < 0.58);
        let raw_s = clamp((0.36 + 0.64 * u_step) * tail * across + head * 0.18, 0.0, 1.0);
        shape = round(raw_s * 4.0) / 4.0;
        col = col * select(0.88, 1.16, head > 0.5);
        if (u.fog_color_density.w > 0.00001) {
            let part_dist = length(in.world_rel - u.cam_pos_time.xyz);
            let fog_amt = clamp((1.0 - exp(-part_dist * u.fog_color_density.w)) * 0.55, 0.0, 0.60);
            col = mix(col, u.fog_color_density.rgb, fog_amt);
        }
    } else if (kind == 8u) {
        let q = floor(in.uv * 6.0);
        let side = abs(q.x - 2.5);
        shape = select(0.0, 1.0, (side > 1.0 && q.y >= side && q.y < side + 1.0)
            || (side < 1.0 && q.y == 1.0));
    } else if (kind == 9u) {
        let q = (floor(p * 7.0) + vec2<f32>(0.5)) / 7.0;
        shape = 1.0 - smoothstep(0.06, 0.17, abs(length(q) - 0.80));
    } else if (kind == 10u) {
        // Minecraft / Sector-0 pixel-art snow: crisp scattered pixel-grain wind streams (soft_fade > 0.05)
        // and tiny sharp pixel snowflakes / stepped wind dashes (soft_fade <= 0.05).
        if (in.info.w > 0.05) {
            let grid = vec2<f32>(20.0, 5.0);
            let px = floor(in.uv * grid);
            let cell = (px + vec2<f32>(0.5)) / grid;
            let along = smoothstep(0.0, 0.24, cell.x) * smoothstep(1.0, 0.72, cell.x);
            let across = 1.0 - smoothstep(0.15, 1.0, abs(cell.y - 0.5) * 2.0);
            let env = along * across;
            let seed = floor(rot * 19.0);
            // Scramble row offsets so snowdust grains look organic instead of neat horizontal lines.
            let scrambled = vec2<f32>(px.x + floor(px.y * 5.3), px.y + floor(px.x * 0.35));
            let h = voxel_hash21(scrambled + vec2<f32>(seed * 3.7, seed * 7.1));
            // Sparse crisp pixel snow grains clustered along the wind stream (no solid bars or blurry fog).
            let grain = select(0.0, 0.65 + 0.35 * fract(h * 13.7), h > (1.0 - env * 0.76));
            let base_mist = select(0.0, 0.25, env > 0.45 && h > 0.38);
            let raw_s = max(grain * env, base_mist);
            shape = round(clamp(raw_s, 0.0, 1.0) * 4.0) / 4.0;
            let shade = select(0.86, 1.04, fract(h * 29.3) > 0.45);
            col = col * shade;
        } else if (age_01 > 0.15) {
            // Wind-driven blizzard snowflake: slender crisp 5x4 pixel-art dash (tiny core, never a fat rectangle).
            let px = floor(in.uv * vec2<f32>(5.0, 4.0));
            let center_row = (px.y > 0.5) && (px.y < 2.5);
            let thin_row = (px.y > 0.5) && (px.y < 1.5);
            let row_ok = select(thin_row, center_row, (fract(rot * 5.7) > 0.55) && (px.x > 0.5) && (px.x < 3.5));
            let tail = 1.0 - abs((px.x + 0.5) / 5.0 - 0.54) * 1.45;
            let stepped = round(clamp(tail, 0.0, 1.0) * 3.0) / 3.0;
            shape = select(0.0, stepped, row_ok);
            col = col * select(0.88, 1.04, px.x >= 1.5 && px.x <= 3.5);
        } else {
            // Calm falling snow: crisp 4x4 Minecraft pixel-art flake (3 tiny pixel variants, zero giant crosses).
            let px = floor(in.uv * 4.0);
            let dc = abs(px - vec2<f32>(1.5, 1.5));
            let m = dc.x + dc.y;
            let variant = fract(rot * 7.3);
            if (variant < 0.45) {
                // Crisp 2x2 pixel snow speck.
                shape = select(0.0, 1.0, dc.x < 1.0 && dc.y < 1.0);
            } else if (variant < 0.80) {
                // Crisp 3-pixel diamond/plus flake.
                let core = select(0.0, 1.0, m <= 1.1);
                let arm = select(0.0, 0.75, m <= 1.6 && (dc.x < 0.6 || dc.y < 0.6));
                shape = max(core, arm);
            } else {
                // Crisp 4x4 pixel crystal with stepped corners.
                let core = select(0.0, 1.0, dc.x < 1.0 && dc.y < 1.0);
                let tips = select(0.0, 0.65, m <= 2.1 && (dc.x < 0.6 || dc.y < 0.6));
                shape = max(core, tips);
            }
            col = col * select(0.88, 1.04, m <= 1.1);
        }
        // Blend snow particles softly into blizzard atmospheric fog with distance.
        if (u.fog_color_density.w > 0.00001) {
            let part_dist = length(in.world_rel - u.cam_pos_time.xyz);
            let fog_amt = clamp((1.0 - exp(-part_dist * u.fog_color_density.w)) * 0.72, 0.0, 0.75);
            col = mix(col, u.fog_color_density.rgb, fog_amt);
        }
    } else if (kind == 11u) {
        // Pixel-art forked lightning bolt segment: jagged stepped pixel core + electric violet-blue corona + double-flicker.
        let grid = vec2<f32>(10.0, 8.0);
        let px = floor(in.uv * grid);
        let u_step = (px.x + 0.5) / grid.x;
        let v_cell = (px.y + 0.5) / grid.y;
        let jog = (voxel_hash21(vec2<f32>(px.x, floor(rot * 17.0))) - 0.5) * 0.26;
        let dist_c = abs((v_cell - 0.5) * 2.0 + jog);
        let end_taper = smoothstep(0.0, 0.08, u_step) * smoothstep(1.0, 0.92, u_step);
        let core = select(0.0, 1.0, dist_c < 0.36);
        let corona = select(0.0, 0.48, dist_c < 0.78);
        let flicker = select(
            select(max(0.0, 1.0 - (age_01 - 0.56) / 0.44), 0.94, (age_01 >= 0.34) && (age_01 < 0.56)),
            select(0.28, 1.0, age_01 < 0.22),
            age_01 < 0.34,
        );
        shape = max(core, corona) * end_taper * flicker;
        col = mix(col * vec3<f32>(0.55, 0.72, 1.25), col * vec3<f32>(1.35, 1.38, 1.48), core);
    } else if (kind == 0u) {
        // Java-style pixelated 16x16 voxel-grain smoke puff (9 alpha steps, 7 top-left shade steps).
        let cell_uv = (floor(in.uv * 16.0) + vec2<f32>(0.5)) / 16.0;
        let q = (cell_uv - vec2<f32>(0.5)) * 2.0;
        let qd = length(q);
        let ang = atan2(q.y, q.x);
        let seed_off = vec2<f32>(sin(rot * 3.7) * 4.3, cos(rot * 2.9) * 4.3);
        let n = voxel_fbm(cell_uv + seed_off);
        let lobe = clamp(
            0.72
                + 0.12 * sin(ang * 3.0 + rot * 1.3)
                + 0.08 * cos(ang * 5.0 - rot * 1.9)
                + (n - 0.5) * 0.24,
            0.48,
            0.94,
        );
        let rd = qd / lobe;
        if (rd >= 1.0) {
            discard;
        }
        let raw_a = clamp(smoothstep(1.0, 0.14, rd) * (0.74 + 0.36 * n), 0.0, 0.88);
        shape = round(raw_a * 9.0) / 9.0;
        // Top-left directional luminance quantized to 7 discrete voxel levels (0.60..1.05).
        let dir_lit = clamp(0.68 + (0.5 - cell_uv.x) * 0.24 + (cell_uv.y - 0.5) * 0.36 + (n - 0.5) * 0.20, 0.60, 1.05);
        let q_lit = 0.60 + round(((dir_lit - 0.60) / 0.45) * 6.0) / 6.0 * 0.45;
        col = col * q_lit;

        // Analytical per-particle atmospheric fog (continuous across horizon & terrain).
        if (u.fog_color_density.w > 0.00001) {
            let part_dist = length(in.world_rel - u.cam_pos_time.xyz);
            let fog_amt = clamp((1.0 - exp(-part_dist * u.fog_color_density.w)) * 0.78, 0.0, 0.80);
            col = mix(col, u.fog_color_density.rgb, fog_amt);
        }
    } else if (kind == 1u) {
        // Java-style 24x24 jagged pixel flame / explosion core (7 alpha steps, 6 luminance steps).
        let cell_uv = (floor(in.uv * 24.0) + vec2<f32>(0.5)) / 24.0;
        let q = (cell_uv - vec2<f32>(0.5)) * 2.0;
        let qd = length(q);
        let ang = atan2(q.y, q.x);
        let seed_off = vec2<f32>(cos(rot * 4.1) * 3.1, sin(rot * 3.3) * 3.1);
        let n = voxel_fbm(cell_uv * 1.4 + seed_off);
        let petals = clamp(
            0.72
                + 0.14 * sin(ang * 5.0 + rot)
                + 0.09 * cos(ang * 7.0 - rot * 1.6)
                + (n - 0.5) * 0.22,
            0.48,
            0.94,
        );
        let rd = qd / petals;
        if (rd >= 1.0) {
            discard;
        }
        let raw_a = clamp(smoothstep(1.0, 0.08, rd) * (0.78 + 0.32 * n), 0.0, 1.0);
        shape = round(raw_a * 7.0) / 7.0;
        let hot_core = round(clamp(smoothstep(0.68, 0.05, rd), 0.0, 1.0) * 5.0) / 5.0;
        col = mix(col, vec3<f32>(1.45, 1.25, 0.82) * max(col.r * 0.58, 0.9), hot_core);
    } else if (kind == 2u) {
        // 24x24 pixel-stepped expanding shockwave ring (stays strictly inside qd < 0.92 so quad corners never clip).
        let cell_uv = (floor(in.uv * 24.0) + vec2<f32>(0.5)) / 24.0;
        let qd = length((cell_uv - vec2<f32>(0.5)) * 2.0);
        if (qd >= 0.92) {
            discard;
        }
        let ring = exp(-pow((qd - 0.68) * 9.5, 2.0)) * smoothstep(0.92, 0.78, qd);
        shape = round(clamp(ring, 0.0, 1.0) * 6.0) / 6.0;
    } else if (kind == 3u) {
        // Pixel-art incandescent spark: velocity-stretched hot dash when moving, crisp 4x4 pixel dot when static (e.g. laser dot).
        if (in.streak > 0.5) {
            let px = floor(in.uv * vec2<f32>(8.0, 3.0));
            let u_step = (px.x + 0.5) / 8.0;
            let center_row = (px.y > 0.5) && (px.y < 1.5);
            let head = px.x >= 5.5;
            let body = select(center_row && px.x >= 1.5, px.x >= 4.5, head);
            let taper = round(clamp(smoothstep(0.05, 0.72, u_step), 0.0, 1.0) * 4.0) / 4.0;
            shape = select(0.0, select(taper * 0.55, max(taper, 0.35), center_row), body);
            let cool = clamp(age_01, 0.0, 1.0);
            let hot_head = select(0.0, 1.0, head && center_row);
            let cooled = mix(col, col * vec3<f32>(1.05, 0.42, 0.14), cool * 0.65);
            col = mix(cooled, vec3<f32>(1.55, 1.42, 1.15) * max(col.r * 0.55, 1.0), hot_head * (1.0 - cool * 0.5));
        } else {
            let px = floor(in.uv * 4.0);
            let dc = abs(px - vec2<f32>(1.5, 1.5));
            let m = dc.x + dc.y;
            let core = select(0.0, 1.0, dc.x < 1.0 && dc.y < 1.0);
            let cross_px = select(0.0, 0.55, m <= 1.6);
            shape = max(core, cross_px);
            col = mix(col, col * 1.35, core);
        }
    } else if (kind == 5u) {
        // Aerodynamic tracer / flying-bullet streak (u along flight axis, v across width):
        // crisp hot core with tapered supersonic wake and soft antialiased edges.
        let u_t = clamp(in.uv.x, 0.0, 1.0);
        let v_abs = abs(in.uv.y - 0.5) * 2.0;
        let tail_ramp = smoothstep(0.0, 0.78, u_t);
        let nose_taper = 1.0 - smoothstep(0.86, 1.0, u_t);
        let along = (0.18 + 0.82 * tail_ramp * tail_ramp) * smoothstep(0.0, 0.14, u_t) * nose_taper;
        let half_profile = mix(0.45, 1.0, smoothstep(0.0, 0.70, u_t));
        let v_norm = v_abs / max(half_profile, 0.15);
        let core = exp(-v_norm * v_norm * 5.5) * (1.0 - smoothstep(0.18, 1.0, v_norm));
        let sheath = (1.0 - smoothstep(0.08, 1.0, v_abs)) * 0.42;
        shape = clamp(max(core, sheath) * along, 0.0, 1.0);
        let head_hot = smoothstep(0.55, 0.86, u_t) * nose_taper * core;
        let peak_c = max(max(col.r, max(col.g, col.b)), 0.85);
        col = mix(col, vec3<f32>(1.55, 1.44, 1.18) * peak_c, clamp(head_hot * 0.85, 0.0, 0.85));
    } else if (kind == 6u) {
        // Java-style 24x24 pixelated directional muzzle flame jet / brake fin (crisp tapered silhouette).
        let cell_uv = (floor(in.uv * 24.0) + vec2<f32>(0.5)) / 24.0;
        let u_pos = cell_uv.x;
        let v_off = abs(cell_uv.y - 0.5) * 2.0;
        let n = voxel_noise(cell_uv * 9.0 + vec2<f32>(rot * 2.3, rot * 1.7));
        let env = smoothstep(0.0, 0.14, u_pos) * pow(max(1.0 - u_pos, 0.0), 0.95);
        let flutter = 0.88 + 0.28 * n;
        let cross_w = v_off / max(env * flutter, 0.04);
        if (cross_w >= 1.0) {
            discard;
        }
        let raw_a = smoothstep(1.0, 0.12, cross_w) * smoothstep(0.0, 0.08, u_pos);
        shape = round(clamp(raw_a, 0.0, 1.0) * 6.0) / 6.0;
        let hot = round(clamp(smoothstep(0.62, 0.04, cross_w) * smoothstep(0.58, 0.06, u_pos), 0.0, 1.0) * 5.0) / 5.0;
        col = mix(col, vec3<f32>(1.55, 1.38, 0.92) * max(col.r * 0.55, 0.95), hot);
    } else {
        // Voxel dirt/debris clod: crisp pixel cube silhouette with subtle top shade.
        let edge = max(abs(p.x), abs(p.y));
        if (edge > 0.92) {
            discard;
        }
        shape = 1.0;
        col = col * mix(0.75, 1.15, in.uv.y);
    }

    if (shape < 0.015) {
        discard;
    }

    // Soft linear-distance depth fade against opaque geometry (skip depth fetch for hard weather/sparks).
    var soft = 1.0;
    if (in.info.w > 0.01) {
        let dims = vec2<i32>(i32(u.viewport.x), i32(u.viewport.y));
        let px = clamp(vec2<i32>(in.clip_pos.xy), vec2<i32>(0), dims - vec2<i32>(1));
        let scene_d = textureLoad(depth_tex, px, 0);
        if (scene_d > 0.000001) {
            let suv = in.clip_pos.xy / max(u.viewport.xy, vec2<f32>(1.0));
            let sndc = vec2<f32>(suv.x * 2.0 - 1.0, (1.0 - suv.y) * 2.0 - 1.0);
            let sp = u.relative_from_clip * vec4<f32>(sndc, scene_d, 1.0);
            let scene_rel = sp.xyz / max(abs(sp.w), 1e-5) * sign(sp.w);
            let scene_dist = length(scene_rel - u.cam_pos_time.xyz);
            let part_dist = length(in.world_rel - u.cam_pos_time.xyz);
            let sep_m = max(scene_dist - part_dist, 0.0);
            soft = smoothstep(0.0, max(in.info.w, 0.25), sep_m);
        }
    }

    let alpha = clamp(shape * in.color_alpha.w * soft, 0.0, 1.0);
    if (alpha < 0.012) {
        discard;
    }
    return vec4<f32>(col, alpha);
}
