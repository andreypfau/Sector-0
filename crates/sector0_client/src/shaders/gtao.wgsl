struct GtaoUniforms {
    relative_from_clip: mat4x4<f32>,
    clip_from_relative: mat4x4<f32>,
    camera_offset_pad: vec4<f32>,  // xyz = camera_offset, w = pad
    params: vec4<f32>,             // x = half_w, y = half_h, z = radius_m, w = full_w / full_h aspect
    quality: vec4<u32>,            // x = num_slices, y = steps_per_dir, z = blur_radius, w = full_w
};

@group(0) @binding(0) var<uniform> u: GtaoUniforms;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var normal_tex: texture_2d<f32>;
@group(0) @binding(3) var raw_tex: texture_2d<f32>;
@group(0) @binding(4) var light_tex: texture_2d<f32>;

const PI: f32 = 3.14159265359;
const HALF_PI: f32 = 1.57079632679;

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((idx << 1u) & 2u), f32(idx & 2u));
    return vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

fn sign_not_zero(v: vec2<f32>) -> vec2<f32> {
    return select(vec2<f32>(-1.0), vec2<f32>(1.0), v >= vec2<f32>(0.0));
}

fn octahedral_decode(e: vec2<f32>) -> vec3<f32> {
    let z = 1.0 - abs(e.x) - abs(e.y);
    let xy = select(e, (1.0 - abs(e.yx)) * sign_not_zero(e), z < 0.0);
    let n = vec3<f32>(xy, z);
    let len = length(n);
    return select(vec3<f32>(0.0, 1.0, 0.0), n / len, len > 1e-5);
}

fn unproject_relative(uv: vec2<f32>, rev_depth: f32) -> vec3<f32> {
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0);
    let p = u.relative_from_clip * vec4<f32>(ndc, rev_depth, 1.0);
    let w_sign = select(-1.0, 1.0, p.w >= 0.0);
    return p.xyz / (max(abs(p.w), 1e-5) * w_sign);
}

fn ign(p: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

fn integrate_arc(h: f32, n: f32) -> f32 {
    return 0.5 * (-cos(2.0 * h - n) + cos(n) + 2.0 * h * sin(n));
}

fn full_resolution_dims() -> vec2<i32> {
    let depth_dims = vec2<i32>(textureDimensions(depth_tex));
    return max(vec2<i32>(i32(max(u.quality.w, 1u)), depth_dims.y), vec2<i32>(1));
}

fn is_foliage_px(full_px: vec2<i32>) -> bool {
    let lg = textureLoad(light_tex, full_px, 0);
    return lg.a > 0.5 && lg.r > 0.05;
}

@fragment
fn fs_gtao(@builtin(position) frag_pos: vec4<f32>) -> @location(0) f32 {
    let px = vec2<i32>(frag_pos.xy);
    let full_dims = full_resolution_dims();
    let full_px = clamp(px * 2, vec2<i32>(0), full_dims - vec2<i32>(1));
    let rev_depth = textureLoad(depth_tex, full_px, 0);
    if (rev_depth <= 0.000001 || is_foliage_px(full_px)) {
        return 1.0;
    }

    let full_dims_f = vec2<f32>(full_dims);
    let uv = (vec2<f32>(full_px) + vec2<f32>(0.5)) / full_dims_f;
    let pos = unproject_relative(uv, rev_depth);
    let cam_pos = u.camera_offset_pad.xyz;
    let to_cam = cam_pos - pos;
    let dist_cam = length(to_cam);
    if (dist_cam <= 0.01 || dist_cam >= 135.0) {
        return 1.0;
    }
    let v = to_cam / dist_cam;

    var n = octahedral_decode(textureLoad(normal_tex, full_px, 0).xy);
    if (dot(n, v) < 0.0) {
        n = -n;
    }

    let row0 = vec3<f32>(
        u.clip_from_relative[0].x,
        u.clip_from_relative[1].x,
        u.clip_from_relative[2].x,
    );
    let row1 = vec3<f32>(
        u.clip_from_relative[0].y,
        u.clip_from_relative[1].y,
        u.clip_from_relative[2].y,
    );
    let f_x = length(row0);
    let f_y = length(row1);
    if (f_x <= 1e-5 || f_y <= 1e-5) {
        return 1.0;
    }
    let cam_right = row0 / f_x;
    let cam_up = row1 / f_y;

    let z_view = max(abs((u.clip_from_relative * vec4<f32>(pos, 1.0)).w), 0.15);
    let half_dims_f = max(u.params.xy, vec2<f32>(1.0));
    let radius_m = u.params.z;
    let aspect = max(u.params.w, 0.25);
    let radius_px = clamp(0.5 * radius_m * f_y / z_view * half_dims_f.y, 2.0, 42.0);
    let radius_uv = vec2<f32>(
        radius_px / (half_dims_f.y * aspect),
        radius_px / half_dims_f.y,
    );

    let px_clamped = clamp(vec2<f32>(px), vec2<f32>(0.0), half_dims_f - vec2<f32>(1.0));
    let num_slices = clamp(u.quality.x, 1u, 4u);
    let steps = clamp(u.quality.y, 1u, 6u);
    let noise_angle = ign(px_clamped) * (PI / f32(num_slices));
    let noise_step = ign(px_clamped + vec2<f32>(17.0, 31.0));

    var vis_sum = 0.0;
    var weight_sum = 0.0;

    for (var s: u32 = 0u; s < num_slices; s = s + 1u) {
        let phi = (f32(s) * PI) / f32(num_slices) + noise_angle;
        let dir_screen = vec2<f32>(cos(phi), sin(phi));
        let uv_step_dir = vec2<f32>(dir_screen.x, -dir_screen.y) * radius_uv;

        let slice_dir = cam_right * dir_screen.x + cam_up * dir_screen.y;
        let ortho_dir = slice_dir - dot(slice_dir, v) * v;
        let ortho_len = length(ortho_dir);
        if (ortho_len <= 1e-4) {
            continue;
        }
        let slice_tangent = ortho_dir / ortho_len;
        let plane_n = cross(slice_tangent, v);
        let proj_n = n - plane_n * dot(n, plane_n);
        let proj_n_len = length(proj_n);
        if (proj_n_len <= 1e-4) {
            continue;
        }
        let proj_n_unit = proj_n / proj_n_len;
        let n_angle = clamp(
            atan2(dot(proj_n_unit, slice_tangent), max(dot(proj_n_unit, v), 0.0)),
            -HALF_PI,
            HALF_PI,
        );

        let cos_tan_pos = clamp(-sin(n_angle), -1.0, 1.0);
        let cos_tan_neg = clamp(sin(n_angle), -1.0, 1.0);
        var max_cos_pos = cos_tan_pos;
        var max_cos_neg = cos_tan_neg;

        for (var k: u32 = 1u; k <= steps; k = k + 1u) {
            let t_lin = clamp(
                (f32(k) - 0.35 + (noise_step - 0.5) * 0.55) / f32(steps),
                0.08,
                1.0,
            );
            let t_dist = mix(t_lin, t_lin * t_lin, 0.45);
            let uv_off = uv_step_dir * t_dist;

            // March +dir
            let uv_pos = uv + uv_off;
            if (uv_pos.x >= 0.0 && uv_pos.x <= 1.0 && uv_pos.y >= 0.0 && uv_pos.y <= 1.0) {
                let spx = clamp(
                    vec2<i32>(uv_pos * full_dims_f),
                    vec2<i32>(0),
                    full_dims - vec2<i32>(1),
                );
                if (spx.x != full_px.x || spx.y != full_px.y) {
                    let sd = textureLoad(depth_tex, spx, 0);
                    if (sd > 0.000001 && !is_foliage_px(spx)) {
                        let spos = unproject_relative(
                            (vec2<f32>(spx) + vec2<f32>(0.5)) / full_dims_f,
                            sd,
                        );
                        let delta = spos - pos;
                        let dist = length(delta);
                        if (dist > 0.015) {
                            let falloff = 1.0 - smoothstep(radius_m * 0.65, radius_m * 1.4, dist);
                            if (falloff > 0.001) {
                                let h_cos = dot(delta, v) / dist - 0.025;
                                let weighted = mix(cos_tan_pos, h_cos, falloff);
                                max_cos_pos = max(max_cos_pos, weighted);
                            }
                        }
                    }
                }
            }

            // March -dir
            let uv_neg = uv - uv_off;
            if (uv_neg.x >= 0.0 && uv_neg.x <= 1.0 && uv_neg.y >= 0.0 && uv_neg.y <= 1.0) {
                let spx = clamp(
                    vec2<i32>(uv_neg * full_dims_f),
                    vec2<i32>(0),
                    full_dims - vec2<i32>(1),
                );
                if (spx.x != full_px.x || spx.y != full_px.y) {
                    let sd = textureLoad(depth_tex, spx, 0);
                    if (sd > 0.000001 && !is_foliage_px(spx)) {
                        let spos = unproject_relative(
                            (vec2<f32>(spx) + vec2<f32>(0.5)) / full_dims_f,
                            sd,
                        );
                        let delta = spos - pos;
                        let dist = length(delta);
                        if (dist > 0.015) {
                            let falloff = 1.0 - smoothstep(radius_m * 0.65, radius_m * 1.4, dist);
                            if (falloff > 0.001) {
                                let h_cos = dot(delta, v) / dist - 0.025;
                                let weighted = mix(cos_tan_neg, h_cos, falloff);
                                max_cos_neg = max(max_cos_neg, weighted);
                            }
                        }
                    }
                }
            }
        }

        let h1 = clamp(-acos(clamp(max_cos_neg, -1.0, 1.0)), n_angle - HALF_PI, 0.0);
        let h2 = clamp(acos(clamp(max_cos_pos, -1.0, 1.0)), 0.0, n_angle + HALF_PI);
        let slice_vis = 0.5 * (integrate_arc(h1, n_angle) + integrate_arc(h2, n_angle));
        let slice_unocc = 0.5 * (
            integrate_arc(n_angle - HALF_PI, n_angle) + integrate_arc(n_angle + HALF_PI, n_angle)
        );
        vis_sum = vis_sum + proj_n_len * slice_vis;
        weight_sum = weight_sum + proj_n_len * slice_unocc;
    }

    let raw_vis = select(1.0, vis_sum / weight_sum, weight_sum > 1e-4);
    let dist_fade = smoothstep(85.0, 135.0, dist_cam);
    return mix(clamp(raw_vis, 0.12, 1.0), 1.0, dist_fade);
}

@fragment
fn fs_blur(@builtin(position) frag_pos: vec4<f32>) -> @location(0) f32 {
    let px = vec2<i32>(frag_pos.xy);
    let half_dims = max(vec2<i32>(textureDimensions(raw_tex)), vec2<i32>(1));
    let full_dims = full_resolution_dims();
    let full_dims_f = vec2<f32>(full_dims);

    let c_px = clamp(px, vec2<i32>(0), half_dims - vec2<i32>(1));
    let c_full = clamp(c_px * 2, vec2<i32>(0), full_dims - vec2<i32>(1));
    let c_depth = textureLoad(depth_tex, c_full, 0);
    if (c_depth <= 0.000001 || is_foliage_px(c_full)) {
        return 1.0;
    }

    let c_uv = (vec2<f32>(c_full) + vec2<f32>(0.5)) / full_dims_f;
    let c_pos = unproject_relative(c_uv, c_depth);
    let cam_pos = u.camera_offset_pad.xyz;
    let c_dist = length(c_pos - cam_pos);
    let c_n = octahedral_decode(textureLoad(normal_tex, c_full, 0).xy);

    let radius = i32(clamp(u.quality.z, 1u, 2u));
    let sigma_sq = 2.0 * f32(radius * radius) + 0.5;
    let depth_sigma = max(0.08 + c_dist * 0.012, 0.08);

    var acc = 0.0;
    var w_sum = 0.0;

    for (var dy: i32 = -radius; dy <= radius; dy = dy + 1) {
        for (var dx: i32 = -radius; dx <= radius; dx = dx + 1) {
            let spx = clamp(c_px + vec2<i32>(dx, dy), vec2<i32>(0), half_dims - vec2<i32>(1));
            let s_full = clamp(spx * 2, vec2<i32>(0), full_dims - vec2<i32>(1));
            let s_depth = textureLoad(depth_tex, s_full, 0);
            if (s_depth <= 0.000001 || is_foliage_px(s_full)) {
                continue;
            }
            let s_uv = (vec2<f32>(s_full) + vec2<f32>(0.5)) / full_dims_f;
            let s_pos = unproject_relative(s_uv, s_depth);
            let s_n = octahedral_decode(textureLoad(normal_tex, s_full, 0).xy);

            let w_spatial = exp(-f32(dx * dx + dy * dy) / sigma_sq);
            let plane_err = abs(dot(s_pos - c_pos, c_n));
            let dist_err = abs(length(s_pos - cam_pos) - c_dist);
            let w_depth = exp(-(plane_err * 2.0 + dist_err * 0.35) / depth_sigma);
            let n_dot = max(dot(c_n, s_n), 0.0);
            let n2 = n_dot * n_dot;
            let w_normal = n2 * n2 * n2;

            let w = w_spatial * w_depth * w_normal;
            acc = acc + textureLoad(raw_tex, spx, 0).r * w;
            w_sum = w_sum + w;
        }
    }

    let center_ao = textureLoad(raw_tex, c_px, 0).r;
    return clamp(select(center_ao, acc / w_sum, w_sum > 1e-4), 0.12, 1.0);
}
