// Surface material passes concatenated into hdr_lighting.wgsl:
// Multi-bounce Jimenez colored GTAO, foliage subsurface scattering,
// solid-terrain micro-bump/cavity/bevel & saturation roll-off,
// floating-origin-safe macro surface variation + distant micro-turf, and rain puddles with ripples.

struct TerrainMicroSurface {
    n_shade: vec3<f32>,
    cavity: f32,
    rough_delta: f32,
};

fn rolloff_saturated_terrain_albedo(srgb: vec3<f32>) -> vec3<f32> {
    let c = max(srgb, vec3<f32>(0.0));
    let c_max = max(max(c.r, c.g), c.b);
    let c_min = min(min(c.r, c.g), c.b);
    let sat_raw = (c_max - c_min) / max(c_max, 1e-4);
    let pull = smoothstep(0.55, 0.92, sat_raw) * 0.20;
    let luma = dot(c, vec3<f32>(0.299, 0.587, 0.114));
    return mix(c, vec3<f32>(luma), pull);
}

fn eval_micro_tap_luma(
    npx: vec2<i32>,
    rev_depth: f32,
    inv_depth: f32,
    n_geom: vec3<f32>,
    center_luma: f32,
) -> f32 {
    let nb_depth = textureLoad(depth_tex, npx, 0);
    if (nb_depth <= 0.000001) {
        return center_luma;
    }
    let depth_diff = abs(nb_depth - rev_depth) * inv_depth;
    if (depth_diff >= 0.022) {
        return center_luma;
    }
    let nb_light = textureLoad(light_tex, npx, 0);
    if (nb_light.a <= 0.5 || nb_light.r > 0.05) {
        return center_luma;
    }
    let n_nb = octahedral_decode(textureLoad(normal_motion_tex, npx, 0).xy);
    if (dot(n_nb, n_geom) <= 0.95) {
        return center_luma;
    }
    let nb_rgb = textureLoad(albedo_ao_tex, npx, 0).rgb;
    return dot(nb_rgb, vec3<f32>(0.299, 0.587, 0.114));
}

fn eval_terrain_micro_surface(
    px: vec2<i32>,
    dims: vec2<i32>,
    rev_depth: f32,
    world_pos: vec3<f32>,
    wp_dx: vec3<f32>,
    wp_dy: vec3<f32>,
    n_geom: vec3<f32>,
    center_luma: f32,
    dist_cam: f32,
    enabled: bool,
) -> TerrainMicroSurface {
    var out: TerrainMicroSurface;
    out.n_shade = n_geom;
    out.cavity = 1.0;
    out.rough_delta = 0.0;
    if (!enabled || dist_cam >= 35.0) {
        return out;
    }

    let micro_fade = 1.0 - smoothstep(10.0, 35.0, dist_cam);
    if (micro_fade <= 0.001) {
        return out;
    }

    let max_px = max(dims - vec2<i32>(1), vec2<i32>(0));
    let inv_depth = 1.0 / max(rev_depth, 1e-5);
    let l_l = eval_micro_tap_luma(clamp(px + vec2<i32>(-1, 0), vec2<i32>(0), max_px), rev_depth, inv_depth, n_geom, center_luma);
    let l_r = eval_micro_tap_luma(clamp(px + vec2<i32>(1, 0), vec2<i32>(0), max_px), rev_depth, inv_depth, n_geom, center_luma);
    let l_u = eval_micro_tap_luma(clamp(px + vec2<i32>(0, -1), vec2<i32>(0), max_px), rev_depth, inv_depth, n_geom, center_luma);
    let l_d = eval_micro_tap_luma(clamp(px + vec2<i32>(0, 1), vec2<i32>(0), max_px), rev_depth, inv_depth, n_geom, center_luma);

    // Tangent basis from uniform-flow screen-space world_pos derivatives, gated to coplanar quads.
    let wp_dx_len = length(wp_dx);
    let wp_dy_len = length(wp_dy);
    let proj_x = wp_dx - n_geom * dot(wp_dx, n_geom);
    let proj_y = wp_dy - n_geom * dot(wp_dy, n_geom);
    let proj_x_len = length(proj_x);
    let proj_y_len = length(proj_y);
    let t_x = select(vec3<f32>(0.0), proj_x / max(proj_x_len, 1e-6), proj_x_len > 1e-6);
    let t_y = select(vec3<f32>(0.0), proj_y / max(proj_y_len, 1e-6), proj_y_len > 1e-6);
    let dx_coplanar = select(
        0.0,
        1.0 - smoothstep(0.35, 0.70, abs(dot(wp_dx, n_geom)) / max(wp_dx_len, 1e-6)),
        wp_dx_len > 1e-6,
    );
    let dy_coplanar = select(
        0.0,
        1.0 - smoothstep(0.35, 0.70, abs(dot(wp_dy, n_geom)) / max(wp_dy_len, 1e-6)),
        wp_dy_len > 1e-6,
    );

    let dl_x = l_r - l_l;
    let dl_y = l_d - l_u;
    let grad_x = clamp(dl_x * 2.2, -1.0, 1.0) * dx_coplanar;
    let grad_y = clamp(dl_y * 2.2, -1.0, 1.0) * dy_coplanar;
    let bump_off = -(t_x * grad_x + t_y * grad_y) * (0.24 * micro_fade);

    // Local groove/crevice cavity AO from the 4 depth/normal-gated luminance taps.
    let avg4 = 0.25 * (l_l + l_r + l_u + l_d);
    let raw_cavity = clamp((center_luma - avg4) * 1.65 + 1.0, 0.72, 1.08);
    var cavity = mix(1.0, raw_cavity, micro_fade);

    // Micro-roughness variation from local luminance gradient magnitude.
    let grad_mag = length(vec2<f32>(dl_x * dx_coplanar, dl_y * dy_coplanar));
    out.rough_delta = (clamp(grad_mag * 3.0, 0.0, 1.0) - 0.25) * 0.14 * micro_fade;

    // Delicate voxel-edge bevel within 0.035 m of block edges, fading cleanly out by 18 m.
    var bevel_off = vec3<f32>(0.0);
    if (dist_cam < 18.0) {
        let px_footprint = max(wp_dx_len, wp_dy_len);
        let bevel_fade = (1.0 - smoothstep(6.0, 18.0, dist_cam))
            * (1.0 - smoothstep(0.014, 0.034, px_footprint));
        if (bevel_fade > 0.001) {
            let f_pos = fract(world_pos);
            let lo_edge = vec3<f32>(1.0) - smoothstep(vec3<f32>(0.0), vec3<f32>(0.035), f_pos);
            let hi_edge = smoothstep(vec3<f32>(0.965), vec3<f32>(1.0), f_pos);
            let axis_mask = clamp(vec3<f32>(1.0) - abs(n_geom) * 1.15, vec3<f32>(0.0), vec3<f32>(1.0));
            let bevel_dir = (hi_edge - lo_edge) * axis_mask;
            bevel_off = bevel_dir * (0.10 * bevel_fade);
            let edge_w = clamp(max(max(abs(bevel_dir.x), abs(bevel_dir.y)), abs(bevel_dir.z)), 0.0, 1.0) * bevel_fade;
            cavity = cavity * (1.0 - 0.04 * edge_w);
        }
    }

    let n_pert = n_geom + bump_off + bevel_off;
    let n_pert_len = length(n_pert);
    out.n_shade = select(n_geom, n_pert / max(n_pert_len, 1e-5), n_pert_len > 1e-5);
    out.cavity = clamp(cavity, 0.68, 1.08);
    return out;
}

fn surf_hash2(cell: vec2<i32>) -> f32 {
    let v = bitcast<vec2<u32>>(cell);
    var h = (v.x * 1597334677u) ^ (v.y * 3812015801u);
    h = (h ^ (h >> 16u)) * 2246822519u;
    h = h ^ (h >> 13u);
    return f32(h & 65535u) * (1.0 / 65535.0);
}

fn macro_noise(p: vec2<f32>) -> f32 {
    let i = vec2<i32>(floor(p));
    let f = fract(p);
    let w = f * f * (vec2<f32>(3.0) - 2.0 * f);
    let a = surf_hash2(i);
    let b = surf_hash2(i + vec2<i32>(1, 0));
    let c = surf_hash2(i + vec2<i32>(0, 1));
    let d = surf_hash2(i + vec2<i32>(1, 1));
    return mix(mix(a, b, w.x), mix(c, d, w.x), w.y);
}

fn eval_gtao_multibounce(uv: vec2<f32>, albedo: vec3<f32>) -> vec3<f32> {
    let strength = clamp(u.grade_surface.w, 0.0, 1.0);
    if (strength <= 0.001) {
        return vec3<f32>(1.0);
    }
    let raw_ao = clamp(textureSampleLevel(gtao_tex, linear_sampler, uv, 0.0).r, 0.0, 1.0);
    let vis = mix(1.0, raw_ao, strength);
    let a = 2.0404 * albedo - vec3<f32>(0.3324);
    let b = -4.7951 * albedo + vec3<f32>(0.6417);
    let c = 2.7552 * albedo + vec3<f32>(0.6903);
    return clamp(max(vec3<f32>(vis), ((vis * a + b) * vis + c) * vis), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn eval_foliage_sss(
    albedo: vec3<f32>,
    light_gb: vec4<f32>,
    is_diag_foliage: bool,
    view_dir: vec3<f32>,
    sun_dir: vec3<f32>,
    sun_shadow: f32,
    sky_exposure: f32,
    day_factor: f32,
) -> vec3<f32> {
    let sss_strength = u.sky_horizon_tint.w;
    if (sss_strength <= 0.001 || light_gb.a <= 0.5) {
        return vec3<f32>(0.0);
    }
    let sss_mask = clamp(max(light_gb.r, select(0.0, 0.65, is_diag_foliage)), 0.0, 1.0);
    if (sss_mask <= 0.001) {
        return vec3<f32>(0.0);
    }
    let backlit = pow(max(dot(view_dir, -sun_dir), 0.0), 3.2);
    return albedo
        * vec3<f32>(1.28, 1.38, 0.52)
        * u.sun_color_day.rgb
        * (backlit * 0.72 + 0.14)
        * sss_mask
        * sss_strength
        * (0.28 + 0.72 * sun_shadow)
        * sky_exposure
        * day_factor;
}

fn surf_green_turf_mask(albedo: vec3<f32>) -> f32 {
    let g_diff = max(albedo.g - max(albedo.r, albedo.b), 0.0);
    return clamp(max(g_diff * 4.5, (g_diff / max(albedo.g, 0.08)) * 3.2), 0.0, 1.0);
}

fn eval_macro_variation(
    world_pos: vec3<f32>,
    n: vec3<f32>,
    base_albedo: vec3<f32>,
    is_terrain: bool,
    is_foliage: bool,
) -> vec2<f32> {
    let strength = clamp(u.grade_surface.y, 0.0, 1.0);
    if (!is_terrain || strength <= 0.001) {
        return vec2<f32>(1.0, 0.0);
    }
    let to_cam = u.camera_offset_time.xyz - world_pos;
    let dist_cam = length(to_cam);
    let dist_fade = 1.0 - smoothstep(380.0, 560.0, dist_cam);
    if (dist_fade <= 0.001) {
        return vec2<f32>(1.0, 0.0);
    }
    let view_dir = to_cam / max(dist_cam, 1e-4);
    let ndotv_abs = abs(dot(n, view_dir));
    let grazing_fade = mix(0.50, 1.0, smoothstep(0.05, 0.45, ndotv_abs));
    let world_y = u.fog_params.x + (world_pos.y - u.camera_offset_time.y);
    let wall_shift = vec2<f32>(world_y * 0.43, -world_y * 0.29) * (1.0 - abs(n.y));
    let world_xz = u.world_origin_sun.xy + world_pos.xz + wall_shift;

    // Multi-octave macro landscape variation extending smoothly beyond 450 m without far shimmer.
    let near_oct_w = 1.0 - smoothstep(110.0, 260.0, dist_cam);
    let far_oct_w = smoothstep(50.0, 180.0, dist_cam);
    let o_far = (macro_noise(world_xz * 0.024 + vec2<f32>(7.1, 13.7)) - 0.5) * (0.48 * far_oct_w);
    let o_mid = (macro_noise(world_xz * 0.065) - 0.5) * 0.65;
    let o_near = (macro_noise(world_xz * 0.19) - 0.5) * (0.35 * near_oct_w);
    let n_val = (o_far + o_mid + o_near) * strength * dist_fade * grazing_fade;

    // Procedural fine-scale micro-turf / blade-clump texture on distant top-facing green turf
    // beyond the 3D grass radius (fading in across 22..45 m and attenuating past 200 m).
    var turf_albedo = 0.0;
    var turf_rough = 0.0;
    if (!is_foliage && dist_cam > 22.0 && n.y > 0.72) {
        let turf_in = smoothstep(22.0, 45.0, dist_cam);
        let top_mask = smoothstep(0.72, 0.94, n.y);
        let green_dom = surf_green_turf_mask(base_albedo);
        let turf_mask = turf_in * top_mask * green_dom * strength;
        if (turf_mask > 0.001) {
            let f_oct = (macro_noise(world_xz * 2.15 + vec2<f32>(11.3, 5.7)) - 0.5)
                * (1.0 - smoothstep(85.0, 155.0, dist_cam))
                * smoothstep(0.05, 0.26, ndotv_abs);
            let m_oct = (macro_noise(world_xz * 0.72 + vec2<f32>(23.1, 17.9)) - 0.5)
                * (1.0 - smoothstep(180.0, 310.0, dist_cam))
                * mix(0.35, 1.0, smoothstep(0.03, 0.22, ndotv_abs));
            let c_oct = (macro_noise(world_xz * 0.28 + vec2<f32>(3.7, 31.4)) - 0.5)
                * (1.0 - smoothstep(260.0, 440.0, dist_cam));
            let turf_val = (f_oct * 0.50 + m_oct * 0.38 + c_oct * 0.24) * turf_mask;
            turf_albedo = turf_val * 0.24;
            turf_rough = turf_val * 0.16 + 0.06 * turf_mask * (1.0 - smoothstep(200.0, 380.0, dist_cam));
        }
    }

    let albedo_mul = clamp(1.0 + n_val * 0.15 + turf_albedo, 0.76, 1.24);
    let rough_var = n_val * 0.18 + turf_rough;
    return vec2<f32>(albedo_mul, rough_var);
}

fn surf_ripple_grad(p_xz: vec2<f32>, t: f32, seed_off: vec2<i32>) -> vec2<f32> {
    let cell = vec2<i32>(floor(p_xz));
    let f = fract(p_xz);
    let h0 = surf_hash2(cell + seed_off);
    let h1 = surf_hash2(cell + seed_off + vec2<i32>(17, 53));
    let h2 = surf_hash2(cell + seed_off + vec2<i32>(41, 19));
    // Keep ring center and max radius strictly inside [0, 1]^2 to prevent cell edge seams.
    let center = vec2<f32>(0.34 + 0.32 * h0, 0.34 + 0.32 * h1);
    let phase = fract(t * (0.95 + 0.45 * h2) + h0 * 3.7 + h1 * 2.1);
    let d_vec = f - center;
    let dist = length(d_vec);
    let max_r = 0.33;
    if (dist < 0.004 || dist > max_r) {
        return vec2<f32>(0.0);
    }
    let radius = phase * max_r;
    let ring_dist = dist - radius;
    let envelope = (1.0 - phase)
        * (1.0 - phase)
        * exp(-ring_dist * ring_dist * 180.0)
        * (1.0 - smoothstep(max_r * 0.60, max_r, dist))
        * smoothstep(0.0, 0.08, phase);
    let slope = sin(ring_dist * 64.0) * envelope;
    return (d_vec / dist) * slope;
}

fn eval_rain_puddles(
    hdr_in: vec3<f32>,
    albedo: vec3<f32>,
    world_pos: vec3<f32>,
    n: vec3<f32>,
    view_dir: vec3<f32>,
    sun_dir: vec3<f32>,
    sun_shadow: f32,
    sky_light: f32,
    sky_exposure: f32,
    day_factor: f32,
    wetness: f32,
    rain: f32,
    dist_cam: f32,
    light_gb: vec4<f32>,
    is_diag_foliage: bool,
) -> vec3<f32> {
    if (u.grade_surface.z <= 0.01
        || wetness <= 0.05
        || n.y <= 0.85
        || sky_light <= 0.82
        || light_gb.a <= 0.5
        || is_diag_foliage
        || light_gb.r > 0.05
        || dist_cam >= 130.0) {
        return hdr_in;
    }
    let snow_suppress = 1.0 - smoothstep(0.25, 0.75, clamp(u.moon.w, 0.0, 1.0));
    let env_fade = smoothstep(0.05, 0.35, wetness)
        * clamp(u.grade_surface.z, 0.0, 1.0)
        * (1.0 - smoothstep(85.0, 130.0, dist_cam))
        * snow_suppress;
    if (env_fade <= 0.001) {
        return hdr_in;
    }

    // Detect organic grass/turf in linear albedo (including darker grass texels) so wet grass stays
    // naturally damp instead of flooding with mirror sheets, while stone/asphalt stays 0.0.
    let green_dom = surf_green_turf_mask(albedo);
    let hdr_damp = hdr_in * (1.0 - 0.16 * wetness * green_dom * env_fade);

    let world_xz = u.world_origin_sun.xy + world_pos.xz;
    let p_noise = macro_noise(world_xz * 0.34) * 0.56 + macro_noise(world_xz * 0.85) * 0.44;
    let lo = 0.54 - 0.24 * wetness + 0.26 * green_dom;
    let hi = 0.66 - 0.20 * wetness + 0.28 * green_dom;
    let surface_pool = 1.0 - 0.84 * green_dom;
    let puddle_raw = smoothstep(lo, hi, p_noise) * env_fade;
    let puddle = puddle_raw * surface_pool;
    let rim = smoothstep(lo - 0.12, hi - 0.06, p_noise) * (1.0 - puddle_raw) * env_fade * surface_pool;
    if (puddle <= 0.001 && rim <= 0.001) {
        return hdr_damp;
    }

    let hdr_darkened = hdr_damp * (1.0 - 0.22 * rim) * (1.0 - 0.28 * puddle);
    if (puddle <= 0.001) {
        return hdr_darkened;
    }

    var p_n = normalize(mix(n, vec3<f32>(0.0, 1.0, 0.0), 0.85));
    var ripple_grad = vec2<f32>(0.0);
    let ripple_fade = (1.0 - smoothstep(10.0, 32.0, dist_cam)) * smoothstep(0.05, 0.45, rain);
    if ((u.light_flags.w & 64u) != 0u && ripple_fade > 0.005) {
        let t = u.camera_offset_time.w;
        let g0 = surf_ripple_grad(world_xz * 1.15, t, vec2<i32>(3, 11));
        let g1 = surf_ripple_grad(
            world_xz * 1.85 + vec2<f32>(0.53, 0.41),
            t * 1.13 + 0.37,
            vec2<i32>(71, 29),
        );
        ripple_grad = (g0 + g1 * 0.82) * (0.58 * ripple_fade * puddle);
        p_n = normalize(vec3<f32>(p_n.x + ripple_grad.x, p_n.y, p_n.z + ripple_grad.y));
    }

    let refl_raw = reflect(-view_dir, p_n);
    let refl_ray = normalize(vec3<f32>(refl_raw.x, max(refl_raw.y, 0.02), refl_raw.z));
    let ndotv = clamp(dot(p_n, view_dir), 0.0, 1.0);
    let f0 = 0.045;
    let fresnel = f0 + (1.0 - f0) * pow(1.0 - ndotv, 5.0);

    let ring_slope = dot(ripple_grad, vec2<f32>(0.76, 0.65));
    let ring_ring = length(ripple_grad);
    let cloud = max(u.storm_fx.x, u.feed_horizon.z);
    let sky_base = eval_aerial_color(refl_ray, 220.0) * sky_exposure * (1.0 - 0.14 * cloud)
        + vec3<f32>(0.52, 0.66, 0.98) * (u.storm_fx.y * sky_exposure * 0.38);
    let sky_refl = sky_base * (1.0 + clamp(ring_slope * 1.35, -0.32, 0.48))
        + vec3<f32>(0.34, 0.40, 0.48)
            * smoothstep(0.08, 0.42, ring_ring)
            * sky_exposure
            * (0.25 + 0.75 * day_factor);
    let sun_align = max(dot(refl_ray, sun_dir), 0.0);
    let sun_glint = pow(sun_align, 96.0)
        * u.sun_color_day.rgb
        * sun_shadow
        * sky_exposure
        * day_factor
        * (1.0 - 0.75 * max(cloud, rain));
    let refl_col = sky_refl + sun_glint;

    return mix(hdr_darkened, refl_col, clamp(fresnel * puddle * 0.78, 0.0, 0.68));
}
