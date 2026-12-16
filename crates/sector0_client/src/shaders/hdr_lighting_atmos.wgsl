// Unified Rayleigh + Mie aerial horizon, 2-layer analytical height fog, and horizon cloud shadows.
// Concatenated after hdr_lighting.wgsl; uses shared uniforms `u`, `sky_clouds`, and `sky_dust`.

// Closed-form integral of exp(-k * max(y(t) - base_y, 0)) along a ray from y0 to y1 over path_len.
fn height_fog_integral(y0: f32, y1: f32, base_y: f32, k: f32, path_len: f32) -> f32 {
    if (path_len <= 0.0 || k <= 0.0) {
        return 0.0;
    }
    let h0 = max(y0 - base_y, 0.0);
    let h1 = max(y1 - base_y, 0.0);
    let kdy = k * (h1 - h0);
    if (abs(kdy) < 0.001) {
        return path_len * exp(-min(k * 0.5 * (h0 + h1), 60.0));
    }
    let e0 = exp(-min(k * h0, 60.0));
    let e1 = exp(-min(k * h1, 60.0));
    return max(path_len * (e0 - e1) / kdy, 0.0);
}

fn eval_aerial_color(ray: vec3<f32>, dist_m: f32) -> vec3<f32> {
    let ray_len = length(ray);
    let dir = select(vec3<f32>(0.0, 0.0, 1.0), ray / max(ray_len, 1e-5), ray_len > 1e-5);

    // Unclamped sun direction tracks sunset/sunrise Mie glow even below the shadow elevation clamp.
    let true_sun = normalize(vec3<f32>(-u.world_origin_sun.w, u.world_origin_sun.z, 0.0001));
    let g = clamp(u.atmos_scatter.w, 0.2, 0.88);
    let cos_theta = clamp(dot(dir, true_sun), -1.0, 1.0);
    let denom = max(1.0 + g * g - 2.0 * g * cos_theta, 0.02);
    let mie_phase = (1.0 - g * g) / (12.56637 * pow(denom, 1.5));

    let inv_y = max(1.0 - clamp(abs(dir.y), 0.0, 1.0), 0.0);
    let horiz = inv_y * inv_y * inv_y;

    let base_fog = max(u.fog_color_density.rgb, vec3<f32>(0.0));
    let tint_rgb = max(u.sky_horizon_tint.rgb, vec3<f32>(0.0));
    var col = base_fog;
    if (dot(tint_rgb, tint_rgb) > 0.000001) {
        col = mix(base_fog, tint_rgb, 0.55 + 0.35 * horiz);
    }

    let dusk = clamp(u.mist_layers.w, 0.0, 1.0);
    let rain = clamp(u.fog_params.z, 0.0, 1.0);
    let mie = max(u.atmos_scatter.rgb, vec3<f32>(0.0))
        * min(mie_phase, 1.8)
        * (0.28 + 0.52 * dusk)
        * (0.35 + 0.65 * horiz)
        * smoothstep(28.0, 140.0, max(dist_m, 0.0))
        * (1.0 - 0.65 * rain);
    col += mie;

    let snow_veil = clamp(u.moon.w, 0.0, 1.0);
    if (snow_veil > 0.001) {
        col = mix(col, base_fog, smoothstep(0.0, 0.85, snow_veil));
    }
    return max(col, vec3<f32>(0.0));
}

fn eval_atmosphere_fog(
    hdr_in: vec3<f32>,
    world_pos: vec3<f32>,
    cam_pos: vec3<f32>,
    to_cam: vec3<f32>,
    dist_cam: f32,
) -> vec3<f32> {
    if (u.fog_color_density.w <= 0.00001 || dist_cam <= 1.25) {
        return hdr_in;
    }

    let y0 = u.fog_params.x;
    let y1 = y0 + (world_pos.y - cam_pos.y);
    let base_y = u.fog_params.y;
    let rain = clamp(u.fog_params.z, 0.0, 1.0);
    let combat = clamp(u.fog_params.w, 0.0, 1.0);
    let snow_veil = clamp(u.moon.w, 0.0, 1.0);
    let storm = clamp((snow_veil - 0.42) / 0.58, 0.0, 1.0);
    let dusk = clamp(u.mist_layers.w, 0.0, 1.0);

    let is_live_feed = (u.light_flags.w & 8u) != 0u;
    let fog_path = select(dist_cam, length(to_cam * vec3<f32>(1.0, 0.44, 1.0)), is_live_feed);

    let world_xz = u.world_origin_sun.xy + world_pos.xz;
    let drift = vec2<f32>(0.8, 0.6) * (u.camera_offset_time.w * u.mist_layers.z);
    let mist_n = sky_dust(vec3<f32>((world_xz - drift) * 0.032, 0.7));
    let mist_noise = mix(0.72, 1.28, mist_n) * (1.0 + 0.35 * dusk + 0.25 * rain);

    // Layer 1: low-lying drifting ground mist; Layer 2: broad altitude/valley aerial haze.
    let day_factor = clamp(u.sun_color_day.w, 0.0, 1.0);
    let night_mist_scale = mix(0.35, 1.0, day_factor);
    let opt1 = height_fog_integral(y0, y1, base_y, 0.095, max(fog_path - 14.0, 0.0))
        * max(u.mist_layers.x, 0.0)
        * mist_noise
        * night_mist_scale;
    let opt2 = height_fog_integral(y0, y1, base_y, 0.022, max(fog_path - 24.0, 0.0))
        * max(u.mist_layers.y, 0.0)
        * night_mist_scale;

    let weather = clamp(max(rain * 0.85 + combat * 0.55, snow_veil), 0.0, 1.0);
    let fog_start = mix(28.0, mix(9.0, 3.2, snow_veil), weather);
    let gust_wave = 1.0 + 0.14 * storm * sin(u.camera_offset_time.w * 1.65 - dot(world_xz, vec2<f32>(0.09, 0.07)));
    let opt_base = max(fog_path - fog_start, 0.0) * max(u.fog_color_density.w, 0.0) * gust_wave;

    var opt_snow = 0.0;
    if (snow_veil > 0.001) {
        let snow_path = max(fog_path - mix(14.0, 3.5, snow_veil), 0.0);
        let snow_col = height_fog_integral(y0, y1, base_y, 0.045, snow_path);
        opt_snow = mix(snow_col, snow_path, 0.35 + 0.50 * storm)
            * snow_veil
            * (0.006 + 0.014 * snow_veil + 0.010 * storm)
            * gust_wave;
    }

    let opt_total = clamp(opt_base + opt1 + opt2 + opt_snow, 0.0, 20.0);
    let atmos_fog = 1.0 - exp(-opt_total);
    let dust = (1.0 - exp(-min(max(dist_cam - 5.0, 0.0) * 0.014 * combat, 20.0))) * 0.44 * combat;
    let fog_amt = clamp(atmos_fog + dust, 0.0, mix(0.76, 0.93, snow_veil));

    let ray_len = length(to_cam);
    let ray = -to_cam / max(ray_len, 1e-5);
    let aerial_col = eval_aerial_color(ray, dist_cam);
    let combat_col = mix(vec3<f32>(0.008, 0.009, 0.012), vec3<f32>(0.42, 0.40, 0.37), day_factor);
    let fog_col = mix(aerial_col, combat_col, combat * 0.55);
    var hdr = mix(hdr_in, fog_col, fog_amt);

    // Radial horizontal rim fade melts streamed chunk edges into the unified aerial horizon
    // while preserving crisp downward views from high vantage points (infantry & UAV).
    if (u.feed_horizon.y > 0.0) {
        let fade_end = max(u.feed_horizon.y, u.feed_horizon.x + 1.0);
        let rim_fade = smoothstep(u.feed_horizon.x, fade_end, length(to_cam.xz));
        hdr = mix(hdr, eval_aerial_color(ray, u.feed_horizon.y), rim_fade);
    }
    return hdr;
}

fn atmos_cloud_texel(cell: vec2<i32>, mask: vec2<i32>) -> f32 {
    return select(0.0, 1.0, textureLoad(sky_clouds, cell & mask, 0).a >= 0.0392);
}

fn atmos_fair_cloud(world_pos: vec3<f32>, sun_dir: vec3<f32>) -> f32 {
    let drift = vec2<f32>(0.8, 0.6) * (u.camera_offset_time.w * max(u.mist_layers.z, 1.4));
    let sun_proj = (sun_dir.xz / max(sun_dir.y, 0.25)) * 48.0;
    let world_xz = u.world_origin_sun.xy + world_pos.xz + sun_proj - drift;
    let n = sky_dust(vec3<f32>(world_xz * 0.022, 1.0)) * 0.72
        + sky_dust(vec3<f32>(world_xz * 0.048 + vec2<f32>(3.7, 8.9), 4.0)) * 0.28;
    return smoothstep(0.50, 0.78, n);
}

fn atmos_storm_cloud(world_pos: vec3<f32>, sun_dir: vec3<f32>) -> f32 {
    let drift = vec2<f32>(0.8, 0.6) * (u.camera_offset_time.w * max(u.mist_layers.z, 1.4));
    let world_xz = u.world_origin_sun.xy + world_pos.xz + sun_dir.xz * 80.0 - drift;
    let n = sky_dust(vec3<f32>(world_xz * 0.011, 2.3)) * 0.68
        + sky_dust(vec3<f32>(world_xz * 0.024 + vec2<f32>(7.1, 3.4), 5.1)) * 0.32;
    return smoothstep(0.45, 0.78, n);
}

fn eval_cloud_shadow(world_pos: vec3<f32>, sun_dir: vec3<f32>, dist_cam: f32) -> f32 {
    let strength = clamp(u.grade_surface.x, 0.0, 1.0);
    if (strength <= 0.001 || sun_dir.y <= 0.08) {
        return 1.0;
    }

    let dist_fade = 1.0 - smoothstep(420.0, 680.0, max(dist_cam, 0.0));
    if (dist_fade <= 0.001) {
        return 1.0;
    }

    let elev_fade = smoothstep(0.08, 0.20, sun_dir.y);
    let overcast = clamp(u.feed_horizon.z, 0.0, 1.0);
    let cloud_cover = clamp(u.storm_fx.x, 0.0, 1.0);
    var cloud_occ = 0.0;

    if (u.cover.w > 0.0) {
        let h_above = u.cover.z - (world_pos.y - u.camera_offset_time.y);
        let above_fade = smoothstep(-4.0, 0.0, h_above);
        let t = min(max(h_above, 0.0) / max(sun_dir.y, 0.16), 2500.0);
        let rel_xz = (world_pos.xz - u.camera_offset_time.xz) + sun_dir.xz * t;
        let cloud_coord = (u.cover.xy + rel_xz) / 12.0;

        let dims = max(vec2<i32>(textureDimensions(sky_clouds)), vec2<i32>(1));
        let mask = dims - vec2<i32>(1);
        // Offset by half a texel so bilinear centers align with floor() voxel cloud bounds.
        let p = cloud_coord - vec2<f32>(0.5);
        let c0 = vec2<i32>(floor(p));
        let f = fract(p);
        let sf = f * f * (3.0 - 2.0 * f);
        let s00 = atmos_cloud_texel(c0, mask);
        let s10 = atmos_cloud_texel(c0 + vec2<i32>(1, 0), mask);
        let s01 = atmos_cloud_texel(c0 + vec2<i32>(0, 1), mask);
        let s11 = atmos_cloud_texel(c0 + vec2<i32>(1, 1), mask);
        let tex_occ = mix(mix(s00, s10, sf.x), mix(s01, s11, sf.x), sf.y) * above_fade;
        let fair_occ = atmos_fair_cloud(world_pos, sun_dir);
        cloud_occ = max(tex_occ, fair_occ * 0.75 * above_fade) * (1.0 - 0.55 * overcast);

        if (cloud_cover > 0.25) {
            let storm_occ = atmos_storm_cloud(world_pos, sun_dir);
            cloud_occ = mix(cloud_occ, storm_occ, smoothstep(0.25, 0.85, cloud_cover));
        }
    } else {
        let fair_occ = atmos_fair_cloud(world_pos, sun_dir) * 0.75;
        let storm_occ = atmos_storm_cloud(world_pos, sun_dir);
        cloud_occ = mix(fair_occ, storm_occ, smoothstep(0.25, 0.85, cloud_cover));
    }

    let shadow = 1.0 - clamp(cloud_occ, 0.0, 1.0) * strength * dist_fade * elev_fade;
    return clamp(shadow, 1.0 - strength, 1.0);
}
