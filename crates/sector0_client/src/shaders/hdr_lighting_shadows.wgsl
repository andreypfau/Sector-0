// Shadow atlas sampling (3-cascade CSM with analytical RPDB + 4 spotlights)
// and screen-space contact shadows (SSCS). Concatenated into hdr_lighting.wgsl.

fn sh_one_texel() -> vec2<f32> {
    let atlas_dim = max(vec2<f32>(textureDimensions(shadow_atlas)), vec2<f32>(1.0));
    return vec2<f32>(1.0) / atlas_dim;
}

// Analytical receiver-plane depth slope (d(ndc.z)/d(ndc.xy)) from the orthographic
// light matrix rows and G-buffer normal, avoiding noisy dpdx/dpdy spikes on 90-degree edges.
fn sh_rpdb_slope(vp: mat4x4<f32>, n: vec3<f32>, cascade_r: f32, z_span: f32) -> vec2<f32> {
    let row0 = vec3<f32>(vp[0].x, vp[1].x, vp[2].x);
    let row1 = vec3<f32>(vp[0].y, vp[1].y, vp[2].y);
    let row2 = vec3<f32>(vp[0].z, vp[1].z, vp[2].z);
    let sx = max(length(row0), 1e-5);
    let sy = max(length(row1), 1e-5);
    let sz = max(length(row2), 1e-5);
    let n0 = dot(row0, n) / sx;
    let n1 = dot(row1, n) / sy;
    let n2 = dot(row2, n) / sz;
    let abs_n2 = abs(n2);
    let grazing_damp = smoothstep(0.04, 0.18, abs_n2);
    let safe_n2 = select(-1.0, 1.0, n2 >= 0.0) * max(abs_n2, 0.04);
    let dz_dndc = vec2<f32>(-(sz / sx) * (n0 / safe_n2), -(sz / sy) * (n1 / safe_n2)) * grazing_damp;
    let max_slope = 2.5 * cascade_r / max(z_span, 1e-5);
    return clamp(dz_dndc, vec2<f32>(-max_slope), vec2<f32>(max_slope));
}

fn sample_shadow_tile_rpdb(
    vp: mat4x4<f32>,
    bounds: vec4<f32>,
    world_pos: vec3<f32>,
    n: vec3<f32>,
    cascade_r: f32,
    z_span: f32,
    base_bias: f32,
    texel_radius: vec2<f32>,
    rot_angle: f32,
    use_rpdb: bool,
) -> f32 {
    let clip = vp * vec4<f32>(world_pos, 1.0);
    if (clip.w <= 1e-4) {
        return 1.0;
    }
    let ndc = clip.xyz / max(clip.w, 1e-5);
    if (ndc.x < -1.0 || ndc.x > 1.0 || ndc.y < -1.0 || ndc.y > 1.0 || ndc.z <= 0.0 || ndc.z >= 1.0) {
        return 1.0;
    }
    let one_texel = sh_one_texel();
    let full_min = bounds.xy - one_texel;
    let full_max = bounds.zw + one_texel;
    let tile_uv_size = max(full_max - full_min, vec2<f32>(1e-5));
    let inv_tile_half = vec2<f32>(2.0, -2.0) / tile_uv_size;
    let local_uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let base_uv = mix(full_min, full_max, local_uv);
    // Thin vertical grass/foliage writes a forced upward G-buffer normal, so
    // horizontal-plane RPDB extrapolation would self-shadow swaying blades.
    let dz_dndc = select(vec2<f32>(0.0), sh_rpdb_slope(vp, n, cascade_r, z_span), use_rpdb);

    let ca = cos(rot_angle);
    let sa = sin(rot_angle);
    let offsets = array<vec2<f32>, 9>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(-0.61, 0.24),
        vec2<f32>(0.53, 0.42),
        vec2<f32>(-0.22, -0.71),
        vec2<f32>(0.76, -0.35),
        vec2<f32>(-0.88, -0.18),
        vec2<f32>(0.15, 0.86),
        vec2<f32>(0.40, -0.82),
        vec2<f32>(-0.46, 0.78),
    );
    var sum = 0.0;
    for (var i = 0u; i < 9u; i = i + 1u) {
        let o = offsets[i];
        let r = vec2<f32>(o.x * ca - o.y * sa, o.x * sa + o.y * ca) * texel_radius;
        let suv = clamp(base_uv + r, bounds.xy, bounds.zw);
        let d_ndc = (suv - base_uv) * inv_tile_half;
        let tap_z = clamp(ndc.z + dot(d_ndc, dz_dndc) - base_bias, 0.0, 1.0);
        sum = sum + textureSampleCompareLevel(shadow_atlas, shadow_cmp, suv, tap_z);
    }
    return sum * (1.0 / 9.0);
}

fn sample_shadow_tile_rpdb_4tap(
    vp: mat4x4<f32>,
    bounds: vec4<f32>,
    world_pos: vec3<f32>,
    n: vec3<f32>,
    cascade_r: f32,
    z_span: f32,
    base_bias: f32,
    texel_radius: vec2<f32>,
    rot_angle: f32,
    use_rpdb: bool,
) -> f32 {
    let clip = vp * vec4<f32>(world_pos, 1.0);
    if (clip.w <= 1e-4) {
        return 1.0;
    }
    let ndc = clip.xyz / max(clip.w, 1e-5);
    if (ndc.x < -1.0 || ndc.x > 1.0 || ndc.y < -1.0 || ndc.y > 1.0 || ndc.z <= 0.0 || ndc.z >= 1.0) {
        return 1.0;
    }
    let one_texel = sh_one_texel();
    let full_min = bounds.xy - one_texel;
    let full_max = bounds.zw + one_texel;
    let tile_uv_size = max(full_max - full_min, vec2<f32>(1e-5));
    let inv_tile_half = vec2<f32>(2.0, -2.0) / tile_uv_size;
    let local_uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let base_uv = mix(full_min, full_max, local_uv);
    let dz_dndc = select(vec2<f32>(0.0), sh_rpdb_slope(vp, n, cascade_r, z_span), use_rpdb);

    let ca = cos(rot_angle);
    let sa = sin(rot_angle);
    let offsets = array<vec2<f32>, 4>(
        vec2<f32>(-0.55, 0.35),
        vec2<f32>(0.45, 0.55),
        vec2<f32>(0.55, -0.45),
        vec2<f32>(-0.45, -0.55),
    );
    var sum = 0.0;
    for (var i = 0u; i < 4u; i = i + 1u) {
        let o = offsets[i];
        let r = vec2<f32>(o.x * ca - o.y * sa, o.x * sa + o.y * ca) * texel_radius;
        let suv = clamp(base_uv + r, bounds.xy, bounds.zw);
        let d_ndc = (suv - base_uv) * inv_tile_half;
        let tap_z = clamp(ndc.z + dot(d_ndc, dz_dndc) - base_bias, 0.0, 1.0);
        sum = sum + textureSampleCompareLevel(shadow_atlas, shadow_cmp, suv, tap_z);
    }
    return sum * 0.25;
}

fn sh_eval_cascade(
    vp: mat4x4<f32>,
    bounds: vec4<f32>,
    world_pos: vec3<f32>,
    n: vec3<f32>,
    sun_dir: vec3<f32>,
    slope: f32,
    cascade_r: f32,
    kernel_texels: f32,
    rot_angle: f32,
    use_9tap: bool,
    is_foliage: bool,
) -> f32 {
    let z_span = max(84.0, cascade_r * 2.3);
    let texel_m = 2.0 * cascade_r * (1.0 / 1024.0);
    let solid_off = n * (texel_m * (0.10 + 0.22 * slope));
    // Push foliage samples slightly toward the sun instead of along forced +Y so vertical
    // swaying blades receive building/tree shadows without self-shadowing across wind sway.
    let foliage_off = sun_dir * (texel_m * 1.45) + vec3<f32>(0.0, texel_m * 0.35, 0.0);
    let receiver_offset = select(solid_off, foliage_off, is_foliage);
    let base_bias = texel_m * select(0.06 + 0.14 * slope, 0.65, is_foliage) / max(z_span, 1e-5);
    let radius = kernel_texels * sh_one_texel();
    if (use_9tap) {
        return sample_shadow_tile_rpdb(
            vp,
            bounds,
            world_pos + receiver_offset,
            n,
            cascade_r,
            z_span,
            base_bias,
            radius,
            rot_angle,
            !is_foliage,
        );
    }
    return sample_shadow_tile_rpdb_4tap(
        vp,
        bounds,
        world_pos + receiver_offset,
        n,
        cascade_r,
        z_span,
        base_bias,
        radius,
        rot_angle,
        !is_foliage,
    );
}

fn sh_eval_c2(
    world_pos: vec3<f32>,
    n: vec3<f32>,
    sun_dir: vec3<f32>,
    slope: f32,
    dist_cam: f32,
    rot_angle: f32,
    c2_r: f32,
    c2_eff: f32,
    is_foliage: bool,
) -> f32 {
    if (c2_eff <= 1e-4 || dist_cam >= c2_eff * 0.98) {
        return 1.0;
    }
    let s2 = sh_eval_cascade(
        shadow_u.sun_vp[2],
        shadow_u.tile_uv_bounds[2],
        world_pos,
        n,
        sun_dir,
        slope,
        c2_r,
        1.15,
        rot_angle,
        false,
        is_foliage,
    );
    return mix(s2, 1.0, smoothstep(c2_eff * 0.86, c2_eff * 0.98, dist_cam));
}

fn sh_eval_c1_c2(
    world_pos: vec3<f32>,
    n: vec3<f32>,
    sun_dir: vec3<f32>,
    slope: f32,
    dist_cam: f32,
    rot_angle: f32,
    c1_r: f32,
    c1_eff: f32,
    c2_r: f32,
    c2_eff: f32,
    is_high: bool,
    has_c2: bool,
    is_foliage: bool,
) -> f32 {
    if (c1_eff > 1e-4 && dist_cam < c1_eff * 0.95) {
        let s1 = sh_eval_cascade(
            shadow_u.sun_vp[1],
            shadow_u.tile_uv_bounds[1],
            world_pos,
            n,
            sun_dir,
            slope,
            c1_r,
            1.25,
            rot_angle,
            is_high,
            is_foliage,
        );
        let blend = smoothstep(c1_eff * 0.78, c1_eff * 0.95, dist_cam);
        if (blend > 0.0) {
            var tail = 1.0;
            if (has_c2) {
                tail = sh_eval_c2(world_pos, n, sun_dir, slope, dist_cam, rot_angle, c2_r, c2_eff, is_foliage);
            }
            return mix(s1, tail, blend);
        }
        return s1;
    }
    if (has_c2) {
        return sh_eval_c2(world_pos, n, sun_dir, slope, dist_cam, rot_angle, c2_r, c2_eff, is_foliage);
    }
    return 1.0;
}

fn eval_sun_shadow(
    world_pos: vec3<f32>,
    n: vec3<f32>,
    dist_cam: f32,
    rot_angle: f32,
    is_foliage: bool,
) -> f32 {
    if (shadow_u.sun_dir_enabled.w < 0.5 || shadow_u.sun_splits.z < 0.5) {
        return 1.0;
    }
    let sun_dir = shadow_u.sun_dir_enabled.xyz / max(length(shadow_u.sun_dir_enabled.xyz), 1e-5);
    let slope = 1.0 - max(dot(n, sun_dir), 0.0);

    let c0_r = max(shadow_u.sun_splits.x, 1.0);
    let c1_r = max(shadow_u.sun_splits.y, c0_r);
    let cascades = shadow_u.sun_splits.z;
    let c1_cov = shadow_u.focus_relative.w;
    let c2_r = shadow_u.far_params.x;
    let c2_cov = shadow_u.far_params.y;

    let is_high = cascades >= 2.5;
    let has_c1 = cascades >= 1.5;
    let c1_eff = min(c1_r, c1_cov);
    let has_c2 = is_high && c2_r > 1.0 && c2_cov > c1_r * 0.5;
    let c2_eff = min(c2_r, c2_cov);

    if (dist_cam < c0_r * 0.92) {
        if (!has_c1) {
            let s0 = sh_eval_cascade(
                shadow_u.sun_vp[0],
                shadow_u.tile_uv_bounds[0],
                world_pos,
                n,
                sun_dir,
                slope,
                c0_r,
                1.35,
                rot_angle,
                false,
                is_foliage,
            );
            return mix(s0, 1.0, smoothstep(c0_r * 0.76, c0_r * 0.92, dist_cam));
        }
        let s0 = sh_eval_cascade(
            shadow_u.sun_vp[0],
            shadow_u.tile_uv_bounds[0],
            world_pos,
            n,
            sun_dir,
            slope,
            c0_r,
            1.35,
            rot_angle,
            true,
            is_foliage,
        );
        let blend = smoothstep(c0_r * 0.76, c0_r * 0.92, dist_cam);
        if (blend > 0.0) {
            let next_s = sh_eval_c1_c2(
                world_pos,
                n,
                sun_dir,
                slope,
                dist_cam,
                rot_angle,
                c1_r,
                c1_eff,
                c2_r,
                c2_eff,
                is_high,
                has_c2,
                is_foliage,
            );
            return mix(s0, next_s, blend);
        }
        return s0;
    }
    if (!has_c1) {
        return 1.0;
    }
    return sh_eval_c1_c2(
        world_pos,
        n,
        sun_dir,
        slope,
        dist_cam,
        rot_angle,
        c1_r,
        c1_eff,
        c2_r,
        c2_eff,
        is_high,
        has_c2,
        is_foliage,
    );
}

fn sh_sample_spot_pcf(
    vp: mat4x4<f32>,
    bounds: vec4<f32>,
    world_pos: vec3<f32>,
    bias: f32,
    texel_radius: vec2<f32>,
    rot_angle: f32,
) -> f32 {
    let clip = vp * vec4<f32>(world_pos, 1.0);
    if (clip.w <= 1e-4) {
        return 1.0;
    }
    let ndc = clip.xyz / max(clip.w, 1e-5);
    if (ndc.x < -1.0 || ndc.x > 1.0 || ndc.y < -1.0 || ndc.y > 1.0 || ndc.z <= 0.0 || ndc.z >= 1.0) {
        return 1.0;
    }
    let one_texel = sh_one_texel();
    let full_min = bounds.xy - one_texel;
    let full_max = bounds.zw + one_texel;
    let local_uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let base_uv = mix(full_min, full_max, local_uv);
    let cmp_z = clamp(ndc.z - bias, 0.0, 1.0);

    let ca = cos(rot_angle);
    let sa = sin(rot_angle);
    let offsets = array<vec2<f32>, 9>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(-0.61, 0.24),
        vec2<f32>(0.53, 0.42),
        vec2<f32>(-0.22, -0.71),
        vec2<f32>(0.76, -0.35),
        vec2<f32>(-0.88, -0.18),
        vec2<f32>(0.15, 0.86),
        vec2<f32>(0.40, -0.82),
        vec2<f32>(-0.46, 0.78),
    );
    var sum = 0.0;
    for (var i = 0u; i < 9u; i = i + 1u) {
        let o = offsets[i];
        let r = vec2<f32>(o.x * ca - o.y * sa, o.x * sa + o.y * ca) * texel_radius;
        let suv = clamp(base_uv + r, bounds.xy, bounds.zw);
        sum = sum + textureSampleCompareLevel(shadow_atlas, shadow_cmp, suv, cmp_z);
    }
    return sum * (1.0 / 9.0);
}

fn sh_sample_spot_1tap(
    vp: mat4x4<f32>,
    bounds: vec4<f32>,
    world_pos: vec3<f32>,
    bias: f32,
) -> f32 {
    let clip = vp * vec4<f32>(world_pos, 1.0);
    if (clip.w <= 1e-4) {
        return 1.0;
    }
    let ndc = clip.xyz / max(clip.w, 1e-5);
    if (ndc.x < -1.0 || ndc.x > 1.0 || ndc.y < -1.0 || ndc.y > 1.0 || ndc.z <= 0.0 || ndc.z >= 1.0) {
        return 1.0;
    }
    let one_texel = sh_one_texel();
    let local_uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let base_uv = clamp(mix(bounds.xy - one_texel, bounds.zw + one_texel, local_uv), bounds.xy, bounds.zw);
    return textureSampleCompareLevel(shadow_atlas, shadow_cmp, base_uv, clamp(ndc.z - bias, 0.0, 1.0));
}

fn eval_spot_shadow(tile_idx: i32, world_pos: vec3<f32>, rot_angle: f32) -> f32 {
    if (tile_idx < 0 || tile_idx >= 4 || f32(tile_idx) >= shadow_u.sun_splits.w) {
        return 1.0;
    }
    return sh_sample_spot_pcf(
        shadow_u.spot_vp[tile_idx],
        shadow_u.tile_uv_bounds[3 + tile_idx],
        world_pos,
        0.0015,
        1.2 * sh_one_texel(),
        rot_angle,
    );
}

fn eval_spot_shadow_fast(tile_idx: i32, world_pos: vec3<f32>) -> f32 {
    if (tile_idx < 0 || tile_idx >= 4 || f32(tile_idx) >= shadow_u.sun_splits.w) {
        return 1.0;
    }
    return sh_sample_spot_1tap(
        shadow_u.spot_vp[tile_idx],
        shadow_u.tile_uv_bounds[3 + tile_idx],
        world_pos,
        0.0018,
    );
}

fn eval_contact_shadow(
    world_pos: vec3<f32>,
    n: vec3<f32>,
    sun_dir: vec3<f32>,
    dist_cam: f32,
    ign: f32,
) -> f32 {
    if ((u.light_flags.w & 16u) == 0u || shadow_u.sun_dir_enabled.w < 0.5) {
        return 1.0;
    }
    let sdir = sun_dir / max(length(sun_dir), 1e-5);
    if (dot(n, sdir) <= 0.02) {
        return 1.0;
    }
    let high = (u.light_flags.w & 32u) != 0u;
    let steps = select(10u, 14u, high);
    let max_len = select(0.35, 0.45, high);
    let dist_fade = 1.0 - smoothstep(select(24.0, 32.0, high), select(38.0, 48.0, high), dist_cam);
    if (dist_fade <= 0.001) {
        return 1.0;
    }

    let depth_dims_u = textureDimensions(depth_tex);
    let depth_dims_f = max(vec2<f32>(depth_dims_u), vec2<f32>(1.0));
    let depth_max_px = max(vec2<i32>(depth_dims_u) - vec2<i32>(1), vec2<i32>(0));
    let cam_pos = u.camera_offset_time.xyz;
    let start_pos = world_pos + n * 0.015;
    let inv_steps = 1.0 / max(f32(steps), 1.0);
    let jitter = clamp(ign, 0.0, 1.0);

    var occ = 0.0;
    for (var i = 0u; i < steps; i = i + 1u) {
        let u_t = (f32(i) + 0.5 + 0.25 * (jitter - 0.5)) * inv_steps;
        let t = mix(u_t, u_t * u_t, 0.35) * max_len;
        let sample_pos = start_pos + sdir * t;
        let clip = u.clip_from_relative * vec4<f32>(sample_pos, 1.0);
        if (clip.w <= 1e-4) {
            break;
        }
        let ndc = clip.xyz / max(clip.w, 1e-5);
        if (ndc.z <= 0.0 || ndc.z >= 1.0) {
            break;
        }
        let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        if (uv.x <= 0.0 || uv.x >= 1.0 || uv.y <= 0.0 || uv.y >= 1.0) {
            break;
        }

        let spx = clamp(vec2<i32>(uv * depth_dims_f), vec2<i32>(0), depth_max_px);
        let scene_rev_z = textureLoad(depth_tex, spx, 0);
        // Reverse-Z: larger depth value is closer to the camera.
        if (scene_rev_z > ndc.z && scene_rev_z > 1e-6) {
            // Thin swaying grass/foliage blades write SSS into light.r; never let them cast
            // solid screen-space contact shadows into 1-pixel grass gaps or onto nearby turf.
            let occ_light = textureLoad(light_tex, spx, 0);
            if (occ_light.a > 0.5 && occ_light.r > 0.05) {
                continue;
            }
            let scene_pos = unproject_relative(
                (vec2<f32>(spx) + vec2<f32>(0.5)) / depth_dims_f,
                scene_rev_z,
            );
            let ray_vec = sample_pos - cam_pos;
            let ray_dir = ray_vec / max(length(ray_vec), 1e-5);
            let thickness = dot(sample_pos - scene_pos, ray_dir);
            let max_thick = mix(0.28, 0.45, u_t);
            if (thickness > 0.035 && thickness < max_thick) {
                let thick_w = smoothstep(0.035, 0.065, thickness)
                    * (1.0 - smoothstep(max_thick * 0.72, max_thick, thickness));
                let ray_w = 1.0 - smoothstep(0.75, 1.0, u_t);
                let margin = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
                let edge_fade = smoothstep(0.0, 0.05, margin);
                occ = max(occ, thick_w * ray_w * edge_fade);
                if (occ >= 0.99) {
                    break;
                }
            }
        }
    }

    return 1.0 - occ * dist_fade * 0.55;
}
