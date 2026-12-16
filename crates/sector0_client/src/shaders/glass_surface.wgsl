struct GlassUniforms {
    clip_from_relative: mat4x4<f32>,
    camera_offset_day: vec4<f32>, // xyz = cam_off, w = day_factor
    sun_dir_rain: vec4<f32>,      // xyz = sun_dir, w = rain_level
    sky_color: vec4<f32>,         // rgb = linear sky tint, w = optics_code
    fog_color_density: vec4<f32>, // rgb = linear fog horizon tint, w = base fog density (0 = off)
    fog_horizon_tint: vec4<f32>,  // rgb = linear Rayleigh horizon tint, w = snow_veil (0..1)
    fog_params: vec4<f32>,        // x = cam_world_y, y = ground_mist_base_y, z = combat_haze, w = live_feed
    fog_rim_mist: vec4<f32>,      // x = rim_start, y = rim_end, z = eff_ground_mist, w = eff_altitude_mist
    fog_scatter: vec4<f32>,       // rgb = pre-scaled Mie halo tint, w = Mie g
};

@group(0) @binding(0) var<uniform> u: GlassUniforms;

struct VsIn {
    @location(0) pos_rel: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color_alpha: vec4<f32>, // linear rgb, base alpha
    @location(4) light_kind: vec4<f32>,  // x = sky_01, y = block_01, z = kind (0=clear, 1=stained, 2=tinted, 3=ice), w = (crack_code << 1) | pane_flag
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) rel_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color_alpha: vec4<f32>,
    @location(4) light_kind: vec4<f32>,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out: VsOut;
    out.clip_pos = u.clip_from_relative * vec4<f32>(in.pos_rel, 1.0);
    out.rel_pos = in.pos_rel;
    out.normal = in.normal;
    out.uv = in.uv;
    out.color_alpha = in.color_alpha;
    out.light_kind = in.light_kind;
    return out;
}

// 16x16 quantized pixel spiderweb fracture: returns vec2(crack_mask, core_intensity).
fn glass_spiderweb_crack(px: vec2<i32>, crack_seed: u32, crack_level: u32) -> vec2<f32> {
    let s = f32(crack_seed);
    let cx = 4.5 + fract(sin(s * 12.9898 + 1.23) * 43758.5453) * 7.0;
    let cy = 4.5 + fract(sin(s * 78.233 + 4.56) * 43758.5453) * 7.0;
    let p = vec2<f32>(f32(px.x) + 0.5, f32(px.y) + 0.5);
    let d = p - vec2<f32>(cx, cy);
    let dist = length(d);
    let safe_dx = d.x + select(0.0, 0.0001, abs(d.x) < 0.0001 && abs(d.y) < 0.0001);
    let ang = atan2(d.y, safe_dx);

    let core = select(0.0, 1.0, dist < 1.35);
    let max_r = 5.2 + f32(crack_level) * 2.2;
    let spoke_count = 5.0 + f32(crack_level);
    let base_rot = fract(sin(s * 39.346) * 19381.1) * 6.2831853;
    let kink = sin(floor(dist * 0.65) * 2.7 + s * 1.3) * 0.22;
    let a_norm = fract((ang + base_rot + kink) / 6.2831853 + 1.0);
    let sector_rad = 6.2831853 / spoke_count;
    let frac_sector = fract(a_norm * spoke_count);
    let spoke_idx = floor(a_norm * spoke_count);
    let perp_px = dist * abs(frac_sector - 0.5) * sector_rad;
    let spoke_len = max_r * (0.62 + 0.38 * fract(sin((spoke_idx + s * 3.7) * 91.7) * 43758.5453));
    let on_spoke = dist <= spoke_len && perp_px <= 0.52;

    let ring_wobble = (fract(sin((spoke_idx + s * 5.3) * 47.1) * 23421.6) - 0.5) * 1.1;
    let r1 = 2.8 + ring_wobble * 0.65;
    let r2 = 5.6 + ring_wobble;
    let on_ring1 = abs(dist - r1) <= 0.48 && dist <= max_r;
    let arc_hash = fract(sin((spoke_idx + s * 2.1) * 73.3) * 18421.3);
    let on_ring2 = abs(dist - r2) <= 0.46 && dist <= max_r && (crack_level >= 2u || arc_hash > 0.42);

    let on_crack = core > 0.5 || on_spoke || on_ring1 || on_ring2;
    let edge_glint = select(0.0, 1.0, on_spoke || on_ring1 || on_ring2);
    return vec2<f32>(select(0.0, 1.0, on_crack), clamp(core + 0.45 * edge_glint, 0.0, 1.0));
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
    let n = normalize(in.normal);
    let to_cam = u.camera_offset_day.xyz - in.rel_pos;
    let dist_cam = length(to_cam);
    let view_dir = to_cam / max(dist_cam, 1e-5);
    let ndotv = abs(dot(n, view_dir));
    let fresnel = pow(clamp(1.0 - ndotv, 0.0, 1.0), 3.0);

    // 16x16 pixel-art Minecraft glass pattern: crisp 1-px border frame + subtle diagonal specular glints.
    let px = clamp(vec2<i32>(floor(fract(in.uv) * 16.0)), vec2<i32>(0), vec2<i32>(15));
    let on_border = (px.x == 0 || px.x == 15 || px.y == 0 || px.y == 15);
    let inner_rim = (px.x == 1 || px.x == 14 || px.y == 1 || px.y == 14);
    let glint_a = (px.x == 2 && px.y == 3) || (px.x == 3 && px.y == 2) || (px.x == 4 && px.y == 2) || (px.x == 2 && px.y == 4);
    let glint_b = (px.x == 11 && px.y == 13) || (px.x == 12 && px.y == 12) || (px.x == 13 && px.y == 11);
    let pixel_streak = select(0.0, 1.0, glint_a || glint_b);

    let kind = u32(in.light_kind.z + 0.5);
    let packed_w = u32(max(in.light_kind.w, 0.0) + 0.5);
    let crack_code = packed_w >> 1u;
    let crack_level = crack_code >> 7u;
    let crack_seed = crack_code & 127u;
    let sky_l = clamp(in.light_kind.x, 0.0, 1.0);
    let blk_l = clamp(in.light_kind.y, 0.0, 1.0);
    let day = clamp(u.camera_offset_day.w, 0.0, 1.0);
    let rain = clamp(u.sun_dir_rain.w, 0.0, 1.0);

    let sky_lit = pow(sky_l, 1.35);
    let blk_lit = pow(blk_l, 1.7) * 0.95;
    let indoor_fill = (1.0 - sky_l) * (0.0025 + 0.014 * day);
    let local_light = vec3<f32>(indoor_fill)
        + u.sky_color.rgb * sky_lit * 1.05
        + vec3<f32>(1.12, 0.84, 0.52) * blk_lit;

    let sun_dir = normalize(u.sun_dir_rain.xyz);
    let half_v = normalize(sun_dir + view_dir);
    let spec = pow(max(abs(dot(n, half_v)), 0.0), 56.0) * (0.14 + 0.86 * day) * sky_l * (1.0 - 0.75 * rain) * 0.55;

    let raw_tint = max(in.color_alpha.rgb, vec3<f32>(0.0));
    var tint = select(
        pow((raw_tint + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4)),
        raw_tint / 12.92,
        raw_tint <= vec3<f32>(0.04045),
    );
    var alpha = in.color_alpha.a;
    if (kind == 0u) {
        // Clear Minecraft glass: mcrs cutout already draws the opaque border/streaks into G-buffer,
        // so keep this HDR sheet crystal-clear with gentle Fresnel reflection and subtle rim catchlight.
        if (on_border) {
            alpha = 0.24;
            tint = mix(tint, vec3<f32>(0.55, 0.68, 0.78), 0.5);
        } else if (pixel_streak > 0.5) {
            alpha = 0.20;
            tint = vec3<f32>(0.72, 0.82, 0.90);
        } else if (inner_rim) {
            alpha = 0.07 + 0.14 * fresnel;
        } else {
            alpha = 0.03 + 0.14 * fresnel;
        }
    } else if (kind == 1u) {
        // Stained glass: clean translucent tinted pane with framed border and subtle corner glint.
        if (on_border) {
            alpha = min(alpha + 0.20, 0.62);
            tint = tint * 0.80;
        } else if (pixel_streak > 0.5) {
            alpha = min(alpha + 0.14, 0.54);
            tint = mix(tint, vec3<f32>(0.85, 0.88, 0.92), 0.35);
        } else {
            alpha = clamp(alpha + 0.16 * fresnel, 0.16, 0.52);
        }
    } else if (kind == 2u) {
        // Tinted glass: dark smoky crystal that stays readable instead of opaque black wall.
        if (on_border) {
            alpha = 0.62;
        } else if (pixel_streak > 0.5) {
            alpha = 0.44;
            tint = mix(tint, vec3<f32>(0.22, 0.20, 0.28), 0.5);
        } else {
            alpha = 0.36 + 0.18 * fresnel;
        }
    } else {
        // Ice: frosted pixel crystal.
        let ice_grain = select(0.0, 0.10, ((px.x + px.y * 3) % 7) == 0);
        alpha = clamp(alpha + 0.16 * fresnel + ice_grain + select(0.0, 0.12, on_border), 0.36, 0.72);
        tint = tint + vec3<f32>(0.05, 0.08, 0.11) * pixel_streak;
    }

    var crack_spec_boost = 0.0;
    if (crack_level > 0u) {
        let crack = glass_spiderweb_crack(px, crack_seed, crack_level);
        if (crack.x > 0.5) {
            let crack_tint = mix(vec3<f32>(0.84, 0.93, 0.98), vec3<f32>(0.98, 0.99, 1.0), crack.y);
            tint = mix(tint, crack_tint, 0.82);
            alpha = clamp(max(alpha + 0.48, 0.62 + 0.22 * crack.y), 0.0, 0.92);
            crack_spec_boost = (0.38 + 0.55 * fresnel) * (0.25 + 0.75 * day) * max(sky_l, blk_l)
                + 0.22 * crack.y;
        }
    }

    let refl = u.sky_color.rgb * sky_l * (0.08 + 0.42 * fresnel) * (1.0 - 0.35 * rain);
    var color = tint * local_light
        + refl
        + vec3<f32>(1.0, 0.97, 0.90) * spec
        + vec3<f32>(0.90, 0.96, 1.0) * crack_spec_boost;

    color = eval_surface_fog(
        color,
        in.rel_pos,
        u.camera_offset_day.xyz,
        to_cam,
        dist_cam,
        sun_dir,
        day,
        rain,
    );

    // In FLIR optics, glass reads as cool/opaque thermal reflector matching real thermal cameras.
    if (u.sky_color.w > 0.5 && u.sky_color.w < 2.5) {
        color = vec3<f32>(0.16, 0.18, 0.20);
        alpha = max(alpha, 0.58);
    }

    let max_alpha = select(0.85, 0.92, crack_level > 0u);
    return vec4<f32>(color, clamp(alpha, 0.02, max_alpha));
}
