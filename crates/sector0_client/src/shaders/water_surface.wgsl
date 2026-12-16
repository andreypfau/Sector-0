struct WaterUniforms {
    clip_from_relative: mat4x4<f32>,
    relative_from_clip: mat4x4<f32>,
    camera_offset_time: vec4<f32>, // xyz = camera_offset, w = time_sec
    sun_dir_day: vec4<f32>,        // xyz = sun_dir, w = day_factor
    sky_color: vec4<f32>,          // rgb = sky reflection tint, w = rain_level
    viewport: vec4<f32>,           // xy = viewport size
    fog_color_density: vec4<f32>,  // rgb = linear fog horizon tint, w = base fog density (0 = off)
    fog_horizon_tint: vec4<f32>,   // rgb = linear Rayleigh horizon tint, w = snow_veil (0..1)
    fog_params: vec4<f32>,         // x = cam_world_y, y = ground_mist_base_y, z = combat_haze, w = live_feed
    fog_rim_mist: vec4<f32>,       // x = rim_start, y = rim_end, z = eff_ground_mist, w = eff_altitude_mist
    fog_scatter: vec4<f32>,        // rgb = pre-scaled Mie halo tint, w = Mie g
};

@group(0) @binding(0) var<uniform> u: WaterUniforms;
@group(0) @binding(1) var depth_tex: texture_depth_2d;

struct VsIn {
    @location(0) pos_rel: vec3<f32>,
    @location(1) world_xz: vec2<f32>,
    @location(2) exposure: f32,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) pos_rel: vec3<f32>,
    @location(1) world_xz: vec2<f32>,
    @location(2) exposure: f32,
};

@vertex
fn vs_main(v: VsIn) -> VsOut {
    var out: VsOut;
    out.clip_pos = u.clip_from_relative * vec4<f32>(v.pos_rel, 1.0);
    out.pos_rel = v.pos_rel;
    out.world_xz = v.world_xz;
    out.exposure = v.exposure;
    return out;
}

fn unproject_relative(uv: vec2<f32>, rev_depth: f32) -> vec3<f32> {
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0);
    let p = u.relative_from_clip * vec4<f32>(ndc, rev_depth, 1.0);
    return p.xyz / max(abs(p.w), 1e-5) * sign(p.w);
}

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

fn eval_aerial_color(ray: vec3<f32>, sun_dir: vec3<f32>, dist_m: f32) -> vec3<f32> {
    let ray_len = length(ray);
    let dir = select(vec3<f32>(0.0, 0.0, 1.0), ray / max(ray_len, 1e-5), ray_len > 1e-5);
    let g = clamp(u.fog_scatter.w, 0.2, 0.88);
    let cos_theta = clamp(dot(dir, sun_dir), -1.0, 1.0);
    let denom = max(1.0 + g * g - 2.0 * g * cos_theta, 0.02);
    let mie_phase = (1.0 - g * g) / (12.56637 * pow(denom, 1.5));

    let inv_y = max(1.0 - clamp(abs(dir.y), 0.0, 1.0), 0.0);
    let horiz = inv_y * inv_y * inv_y;

    let base_fog = max(u.fog_color_density.rgb, vec3<f32>(0.0));
    let tint_rgb = max(u.fog_horizon_tint.rgb, vec3<f32>(0.0));
    var col = base_fog;
    if (dot(tint_rgb, tint_rgb) > 0.000001) {
        col = mix(base_fog, tint_rgb, 0.55 + 0.35 * horiz);
    }

    let mie = max(u.fog_scatter.rgb, vec3<f32>(0.0))
        * min(mie_phase, 1.8)
        * (0.35 + 0.65 * horiz)
        * smoothstep(28.0, 140.0, max(dist_m, 0.0));
    col += mie;

    let snow_veil = clamp(u.fog_horizon_tint.w, 0.0, 1.0);
    if (snow_veil > 0.001) {
        col = mix(col, base_fog, smoothstep(0.0, 0.85, snow_veil));
    }
    return max(col, vec3<f32>(0.0));
}

fn eval_surface_fog(
    hdr_in: vec3<f32>,
    pos_rel: vec3<f32>,
    cam_pos: vec3<f32>,
    to_cam: vec3<f32>,
    dist_cam: f32,
    sun_dir: vec3<f32>,
    day_factor: f32,
    rain: f32,
) -> vec3<f32> {
    if (u.fog_color_density.w <= 0.00001 || dist_cam <= 1.25) {
        return hdr_in;
    }

    let y0 = u.fog_params.x;
    let y1 = y0 + (pos_rel.y - cam_pos.y);
    let base_y = u.fog_params.y;
    let combat = clamp(u.fog_params.z, 0.0, 1.0);
    let is_live_feed = u.fog_params.w > 0.5;
    let snow_veil = clamp(u.fog_horizon_tint.w, 0.0, 1.0);
    let storm = clamp((snow_veil - 0.42) / 0.58, 0.0, 1.0);

    let fog_path = select(dist_cam, length(to_cam * vec3<f32>(1.0, 0.44, 1.0)), is_live_feed);

    let opt1 = height_fog_integral(y0, y1, base_y, 0.095, max(fog_path - 14.0, 0.0))
        * max(u.fog_rim_mist.z, 0.0);
    let opt2 = height_fog_integral(y0, y1, base_y, 0.022, max(fog_path - 24.0, 0.0))
        * max(u.fog_rim_mist.w, 0.0);

    let weather = clamp(max(rain * 0.85 + combat * 0.55, snow_veil), 0.0, 1.0);
    let fog_start = mix(28.0, mix(9.0, 3.2, snow_veil), weather);
    let opt_base = max(fog_path - fog_start, 0.0) * max(u.fog_color_density.w, 0.0);

    var opt_snow = 0.0;
    if (snow_veil > 0.001) {
        let snow_path = max(fog_path - mix(14.0, 3.5, snow_veil), 0.0);
        let snow_col = height_fog_integral(y0, y1, base_y, 0.045, snow_path);
        opt_snow = mix(snow_col, snow_path, 0.35 + 0.50 * storm)
            * snow_veil
            * (0.006 + 0.014 * snow_veil + 0.010 * storm);
    }

    let opt_total = clamp(opt_base + opt1 + opt2 + opt_snow, 0.0, 20.0);
    let atmos_fog = 1.0 - exp(-opt_total);
    let dust = (1.0 - exp(-min(max(dist_cam - 5.0, 0.0) * 0.014 * combat, 20.0))) * 0.44 * combat;
    let fog_amt = clamp(atmos_fog + dust, 0.0, mix(0.76, 0.93, snow_veil));

    let ray_len = length(to_cam);
    let ray = -to_cam / max(ray_len, 1e-5);
    let aerial_col = eval_aerial_color(ray, sun_dir, dist_cam);
    let combat_col = mix(vec3<f32>(0.008, 0.009, 0.012), vec3<f32>(0.42, 0.40, 0.37), clamp(day_factor, 0.0, 1.0));
    let fog_col = mix(aerial_col, combat_col, combat * 0.55);
    var hdr = mix(hdr_in, fog_col, fog_amt);

    if (u.fog_rim_mist.y > 0.0) {
        let fade_end = max(u.fog_rim_mist.y, u.fog_rim_mist.x + 1.0);
        let rim_fade = smoothstep(u.fog_rim_mist.x, fade_end, length(to_cam.xz));
        hdr = mix(hdr, eval_aerial_color(ray, sun_dir, u.fog_rim_mist.y), rim_fade);
    }
    return hdr;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // Keep block texels up close. From above a pixel covers several ripple
    // cells, so integrate towards the mean normal instead of flashing white.
    let footprint = max(length(dpdx(in.world_xz)), length(dpdy(in.world_xz)));
    let far = smoothstep(0.025, 0.095, footprint);
    let q = mix(floor(in.world_xz * 16.0) / 16.0, in.world_xz, far);
    let t = u.camera_offset_time.w;
    let w1 = sin(q.x * 4.5 + t * 2.1) * cos(q.y * 4.2 - t * 1.7);
    let w2 = sin((q.x + q.y) * 7.0 - t * 3.0) * 0.5;
    let ripple_amp = mix(0.018, mix(0.047, 0.068, u.sky_color.w), in.exposure) * (1.0 - 0.88 * far);
    let n = normalize(vec3<f32>((w1 + w2) * ripple_amp, 1.0, (w1 - w2) * ripple_amp));

    let to_cam = u.camera_offset_time.xyz - in.pos_rel;
    let dist_cam = length(to_cam);
    let view_dir = to_cam / max(dist_cam, 1e-5);
    let ndotv = max(dot(n, view_dir), 0.0);
    let fresnel = clamp(0.04 + 0.92 * pow(1.0 - ndotv, 4.0), 0.04, 0.95);

    // Measure water column thickness from Sector0DepthCopy for shallow shoreline transparency.
    let px = clamp(vec2<i32>(in.clip_pos.xy), vec2<i32>(0), vec2<i32>(u.viewport.xy) - vec2<i32>(1));
    let bed_depth = textureLoad(depth_tex, px, 0);
    var thickness = 2.0;
    if (bed_depth > 0.00001) {
        let uv = in.clip_pos.xy / max(u.viewport.xy, vec2<f32>(1.0));
        let bed_pos = unproject_relative(uv, bed_depth);
        thickness = clamp(length(bed_pos - in.pos_rel), 0.05, 12.0);
    }
    let shallow_alpha = clamp(0.32 + (1.0 - exp(-thickness * 0.45)) * 0.56, 0.30, 0.90);

    let sun_dir = normalize(u.sun_dir_day.xyz);
    let half_v = normalize(sun_dir + view_dir);
    let glint = pow(clamp(dot(n, half_v), 0.0, 1.0), mix(96.0, 32.0, far))
        * mix(1.05, 0.105, far) * u.sun_dir_day.w * in.exposure * (1.0 - 0.89 * u.sky_color.w);

    let deep_tint = vec3<f32>(0.03, 0.14, 0.22) * mix(0.25, 1.0, u.sun_dir_day.w);
    let sky_refl = u.sky_color.rgb * mix(0.35, 1.15, u.sun_dir_day.w) * (1.0 - 0.48 * u.sky_color.w);
    var color = mix(deep_tint, sky_refl, fresnel) * mix(0.22, 1.0, in.exposure) + vec3<f32>(1.1, 1.0, 0.85) * glint;
    color = eval_surface_fog(
        color,
        in.pos_rel,
        u.camera_offset_time.xyz,
        to_cam,
        dist_cam,
        sun_dir,
        clamp(u.sun_dir_day.w, 0.0, 1.0),
        clamp(u.sky_color.w, 0.0, 1.0),
    );

    return vec4<f32>(color, max(shallow_alpha, fresnel * 0.85));
}
