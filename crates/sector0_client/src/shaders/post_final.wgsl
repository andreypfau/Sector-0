struct PostFinalUniforms {
    relative_from_clip: mat4x4<f32>,
    camera_world_y_time: vec4<f32>, // x = cam_world_y, y = ground_mist_base_y, z = time_sec, w = day_factor
    camera_offset_pad: vec4<f32>,   // xyz = camera_offset, w = input_is_hdr (1.0 or 0.0)
    sun_screen_dir: vec4<f32>,      // xy = sun_screen_uv, z = energy, w = elevation
    sun_shape: vec4<f32>,           // xy = projected disc radii, z = csm_flag, w = sun_fwd_dot
    feed_horizon: vec4<f32>,        // xy = horizontal fade interval, zw = shot motion and exposure
    weather_combat: vec4<f32>,      // x = rain, y = combat_haze, z = blast_dust_veil, w = bloom_strength
    status_fx: vec4<f32>,           // x = concussion, y = medical_desat, z = uav_signal, w = scope_dof
    optics_flags: vec4<u32>,        // x = optics_mode (0=none,1=flir_w,2=flir_b,3=nvg), y = bit0:enable_atm | bit1:strategic_map, z = vp_w, w = vp_h
    shock_rings: array<vec4<f32>, 4>, // xyz = 3D world-rel origin, w = floor(radius_m*16) + strength
    feed: vec4<f32>, // x = camera profile, y = loss, z = interference, w = clean fiber
    medical: vec4<f32>, // low health, effective pain, tunnel, analgesic
    stimulant: vec4<f32>, // adrenaline, nausea
    scope: vec4<f32>, // aperture radius in screen heights, signed XY lag, lag magnitude
    scope_center: vec4<f32>, // xy = live projected ocular UV, z = ads_alpha, w = recoil_kick_01
    blizzard: vec4<f32>, // x = face gust dust/streaks, y = edge frost, z = wind_screen_x, w = headwind_01
    weather_fx: vec4<f32>, // x = rain_face, y = pitch_up_01, z = lightning_flash, w = lightning_close
    grade_params: vec4<f32>, // x = exposure, y = gamma_inv, z = saturation, w = cas_sharpness
    grade_tint: vec4<f32>,   // rgb = highlight_split_tint, w = toe_lift
    combat_visor: vec4<f32>, // x = visor_dirt_01, y = visor_dirt_surface_kind, z = heat_shimmer_01, w = visor_dirt_seed
    glare_params: vec4<f32>, // xy = screen_uv, z = shock_blind_01, w = adapted_glare_01
    glare_fx: vec4<f32>,     // x = afterimage_01, y = beam_radius_uv, z = tint_mode, w = on_screen_01
    tank_fire_fx: vec4<f32>, // x = flash_01, y = agc_01, z = sensor_mode_f (0=Day,1=FLIR,2=NVG), w = bloom_kick
    heat_plumes_a: array<vec4<f32>, 8>, // x = uv_x, y = uv_y, z = radius_uv, w = height_uv
    heat_plumes_b: array<vec4<f32>, 8>, // x = strength, y = rev_depth, z = rise_speed, w = active (>0.5)
};

@group(0) @binding(0) var<uniform> u: PostFinalUniforms;
@group(0) @binding(1) var scene_tex: texture_2d<f32>;
@group(0) @binding(2) var bloom_tex: texture_2d<f32>;
@group(0) @binding(3) var depth_tex: texture_depth_2d;
@group(0) @binding(4) var light_gb_tex: texture_2d<f32>;
@group(0) @binding(5) var heat_tex: texture_2d<f32>;
@group(0) @binding(6) var linear_sampler: sampler;
@group(0) @binding(7) var capillary_tex: texture_2d<f32>;
@group(0) @binding(8) var shafts_tex: texture_2d<f32>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    let uv = vec2<f32>(f32((idx << 1u) & 2u), f32(idx & 2u));
    var out: VsOut;
    out.pos = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    out.uv = uv;
    return out;
}

fn unproject_relative(uv: vec2<f32>, rev_depth: f32) -> vec3<f32> {
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0);
    let p = u.relative_from_clip * vec4<f32>(ndc, rev_depth, 1.0);
    return p.xyz / max(abs(p.w), 1e-5) * sign(p.w);
}

fn hash21(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(12.9898, 78.233))) * 43758.5453);
}

fn bliz_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash21(i);
    let b = hash21(i + vec2<f32>(1.0, 0.0));
    let c = hash21(i + vec2<f32>(0.0, 1.0));
    let d = hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn bliz_fbm(p_in: vec2<f32>) -> f32 {
    let rot = mat2x2<f32>(0.80, -0.60, 0.60, 0.80);
    let n0 = bliz_noise(p_in);
    let n1 = bliz_noise(rot * p_in * 2.07 + vec2<f32>(17.3, 9.1));
    return n0 * 0.66 + n1 * 0.34;
}

fn bliz_streak_layer(p_rot: vec2<f32>, freq: vec2<f32>, speed: f32, t: f32, density: f32, seed: vec2<f32>) -> f32 {
    let q = vec2<f32>(p_rot.x * freq.x - t * speed, p_rot.y * freq.y) + seed;
    let cell = floor(q);
    let f = fract(q);
    let h = hash21(cell);
    if (h < density) {
        return 0.0;
    }
    let ox = 0.24 + 0.52 * fract(h * 19.37);
    let oy = 0.22 + 0.56 * fract(h * 43.11);
    let half_len = 0.14 + 0.16 * fract(h * 31.7);
    let half_w = 0.075 + 0.045 * fract(h * 61.3);
    let dx = abs(f.x - ox);
    let dy = abs(f.y - oy);
    if (dx > half_len || dy > half_w) {
        return 0.0;
    }
    // Crisp 2-step pixel snow speck / short wind dash (Minecraft voxel style, zero blurry glow).
    let core = select(0.55, 1.0, dx < half_len * 0.55);
    return core * (0.55 + 0.45 * fract(h * 97.13));
}

fn apply_blizzard_face(
    linear_rgb: vec3<f32>,
    pos_xy: vec2<f32>,
    dims: vec2<i32>,
    aspect: f32,
    day_factor: f32,
    t: f32,
    bliz: vec4<f32>,
) -> vec3<f32> {
    let gust = clamp(bliz.x, 0.0, 1.25);
    let frost = clamp(bliz.y, 0.0, 1.12);
    let wind_x = clamp(bliz.z, -1.0, 1.0);
    let headwind = clamp(bliz.w, 0.0, 1.0);

    // Snap screen-space snow/frost coordinates onto a crisp Minecraft-scaled virtual pixel grid (~240p vertical).
    let dim_f = max(vec2<f32>(dims), vec2<f32>(1.0));
    let px_step = max(2.0, round(dim_f.y / 240.0));
    let pix_id = floor(pos_xy / px_step);
    let pix_uv = (pix_id * px_step + vec2<f32>(px_step * 0.5)) / dim_f;
    let centered = pix_uv - vec2<f32>(0.5);

    var perc = sqrt(clamp(linear_rgb, vec3<f32>(0.0), vec3<f32>(1.0)));
    let day = smoothstep(0.0, 0.78, day_factor);
    let snow_bright = mix(0.44, 1.0, day);
    let fuv = centered * vec2<f32>(aspect, 1.0);
    let rad = length(fuv);

    // 1. Pixel-stepped sweeping snowdust veil + crisp pixel snow flecks whipping across eyes.
    if (gust > 0.002) {
        let base_dir = normalize(vec2<f32>(wind_x * 1.35 + 0.16 * (1.0 - abs(wind_x)), 0.34 + 0.18 * headwind));
        let radial = fuv / max(rad, 0.22);
        let fan_dir = normalize(radial * vec2<f32>(1.0, 0.72) + vec2<f32>(wind_x * 0.45, 0.34));
        let flow_dir = normalize(mix(base_dir, fan_dir, smoothstep(0.60, 0.98, headwind) * 0.34));
        let p_rot = vec2<f32>(
            dot(fuv, flow_dir),
            dot(fuv, vec2<f32>(-flow_dir.y, flow_dir.x)),
        );

        let gust_wave = 0.64 + 0.36 * (0.5 + 0.5 * sin(t * 1.85 + sin(t * 0.71) * 1.3));
        let veil_raw = smoothstep(
            0.38,
            0.88,
            bliz_fbm(vec2<f32>(p_rot.x * 2.1 - t * 3.0, p_rot.y * 5.6 + sin(p_rot.x * 2.1 - t * 1.1) * 0.22)),
        );
        // Subtle 5-step pixel-art veil so snowdust matches the voxel world cleanly.
        let veil_step = round(veil_raw * 5.0) / 5.0;
        let center_relief = mix(0.42, 1.0, smoothstep(0.10, 0.65, rad));
        let veil_amt = clamp(veil_step * gust * gust_wave * center_relief * 0.14, 0.0, 0.18);
        let veil_col = vec3<f32>(0.85, 0.91, 0.98) * snow_bright;
        perc = mix(perc, max(perc, veil_col), veil_amt);

        // Two crisp pixel-snapped layers of fast wind-whipped snow pixels darting past the face.
        let s_near = bliz_streak_layer(p_rot, vec2<f32>(7.5, 30.0), 11.5, t, 0.74, vec2<f32>(1.3, 4.7));
        let s_mid = bliz_streak_layer(p_rot, vec2<f32>(13.0, 50.0), 8.0, t, 0.68, vec2<f32>(17.9, 9.2));
        let streak_relief = mix(0.55, 1.0, smoothstep(0.05, 0.32, rad));
        let streak_amt = clamp((s_near * 0.58 + s_mid * 0.42) * gust * gust_wave * streak_relief * 0.48, 0.0, 0.52);
        let flake_col = vec3<f32>(0.92, 0.96, 1.0) * mix(0.54, 1.0, day);
        perc = perc + flake_col * streak_amt * (1.0 - perc * 0.56);

        let luma = dot(perc, vec3<f32>(0.2126, 0.7152, 0.0722));
        let chill = clamp(gust * gust_wave * 0.07, 0.0, 0.09);
        perc = mix(perc, vec3<f32>(luma) * vec3<f32>(0.91, 0.96, 1.04), chill);
    }

    // 2. Minecraft-style pixelated frost / ice rime creeping from corners & outer border (ordered pixel steps).
    if (frost > 0.002) {
        let edge_r = length(fuv * vec2<f32>(1.03, 1.13));
        let corner_bias = smoothstep(0.55, 1.12, abs(fuv.x) + abs(fuv.y));
        let cloud = bliz_fbm(fuv * 5.8 + vec2<f32>(2.1, -1.7));
        let spike = bliz_fbm(fuv * 13.5 + vec2<f32>(-4.3, 6.2));
        let pix_hash = hash21(pix_id + vec2<f32>(13.7, 29.3));
        let bayer = fract((pix_id.x * 0.5 + pix_id.y * 0.25) + 0.125);
        let raw_rim = smoothstep(0.53, 1.00, edge_r + (cloud - 0.48) * 0.26 + corner_bias * (spike - 0.42) * 0.22)
            * smoothstep(0.44, 0.70, edge_r);
        // Quantized 4-level pixel-art frost edge with crystalline corner teeth (no smooth blur or worms).
        let q_rim = floor(clamp(raw_rim * frost * 4.4 + (bayer - 0.5) * 0.45 + (pix_hash - 0.5) * 0.35, 0.0, 4.0)) * 0.25;
        let frost_amt = clamp(q_rim * 0.38, 0.0, 0.40);
        let glint = select(0.0, 1.0, raw_rim > 0.36 && pix_hash > 0.90);
        let frost_col = mix(vec3<f32>(0.76, 0.87, 0.97), vec3<f32>(0.96, 0.99, 1.0), glint * 0.75 + step(0.6, pix_hash) * 0.25) * mix(0.48, 1.0, day);
        let luma = dot(perc, vec3<f32>(0.2126, 0.7152, 0.0722));
        let chilled = mix(perc, vec3<f32>(luma) * vec3<f32>(0.88, 0.95, 1.05), q_rim * 0.30);
        perc = mix(chilled, max(chilled, frost_col), frost_amt) + vec3<f32>(0.94, 0.98, 1.0) * (glint * frost * 0.18 * snow_bright);
    }

    perc = clamp(perc, vec3<f32>(0.0), vec3<f32>(1.0));
    return perc * perc;
}

// Minecraft-scaled (~240p) delicate translucent pixel raindrops & thin sliding water trickles on outer visor.
fn apply_rain_face(
    linear_rgb: vec3<f32>,
    pos_xy: vec2<f32>,
    dims: vec2<i32>,
    aspect: f32,
    day_factor: f32,
    t: f32,
    rain_face: f32,
    wind_x: f32,
) -> vec3<f32> {
    let dim_f = max(vec2<f32>(dims), vec2<f32>(1.0));
    // Crisp fine pixel scale (~360p virtual pixels) so visor drops look delicate, never chunky confetti.
    let px_step = max(2.0, round(dim_f.y / 360.0));
    let pix_id = floor(pos_xy / px_step);
    let pix_uv = (pix_id * px_step + vec2<f32>(px_step * 0.5)) / dim_f;
    let centered = pix_uv - vec2<f32>(0.5);
    let fuv = centered * vec2<f32>(aspect, 1.0);
    let rad = length(fuv);

    // Keep central ~70% of the visor completely crisp & clear; droplets cling near outer borders.
    let edge_mask = smoothstep(0.38, 0.76, rad);
    if (edge_mask < 0.01) {
        return linear_rgb;
    }

    var perc = sqrt(clamp(linear_rgb, vec3<f32>(0.0), vec3<f32>(1.0)));
    let day = smoothstep(0.0, 0.78, day_factor);
    let rain_w = clamp(rain_face, 0.0, 1.25);

    // 1. Slender sliding water rivulets (sparse narrow vertical trickles with slight storm slant).
    let slant = wind_x * 0.12;
    let suv_a = vec2<f32>((fuv.x - fuv.y * slant) * 24.0, fuv.y * 3.8);
    let col_a = floor(suv_a.x);
    let ca_h = hash21(vec2<f32>(col_a, 11.3));
    let scroll_a = t * (0.42 + 0.36 * ca_h) + ca_h * 17.0;
    let cy_a = suv_a.y - scroll_a - 0.09 * sin(scroll_a * 3.14159 + ca_h * 6.0);
    let cell_a = floor(vec2<f32>(suv_a.x, cy_a));
    let fa = fract(vec2<f32>(suv_a.x, cy_a));
    let ha = hash21(cell_a + vec2<f32>(3.1, 7.7));

    var streak_a = 0.0;
    var glint_a = 0.0;
    if (ha > (0.82 - clamp(rain_w * 0.18, 0.0, 0.22))) {
        let dx = abs(fa.x - (0.28 + 0.44 * fract(ha * 19.7)));
        let head_y = 0.78;
        let in_head = (dx < 0.072) && (abs(fa.y - head_y) < 0.042);
        let above = head_y - fa.y;
        let in_tail = (dx < 0.036) && (above > 0.0) && (above < 0.44);
        streak_a = select(0.0, 0.40 * (1.0 - above / 0.44), in_tail);
        streak_a = max(streak_a, select(0.0, 0.85, in_head));
        glint_a = select(0.0, 1.0, in_head && (fa.y > head_y + 0.006));
    }

    // 2. Sparse tiny clinging micro-droplets near the outer edge of the visor.
    let duv = fuv * vec2<f32>(42.0, 32.0) + vec2<f32>(5.3, 2.9);
    let dcell = floor(duv);
    let df = fract(duv);
    let dh = hash21(dcell);
    let life = fract(t * (0.18 + 0.16 * dh) + fract(dh * 37.3));
    let alive = smoothstep(0.0, 0.18, life) * (1.0 - smoothstep(0.75, 1.0, life));
    var bead_a = 0.0;
    var bead_g = 0.0;
    if (dh > (0.90 - clamp(rain_w * 0.10, 0.0, 0.12)) && alive > 0.05) {
        let bx = 0.25 + 0.50 * fract(dh * 13.1);
        let by = 0.22 + 0.44 * fract(dh * 29.7) + life * 0.18;
        let bdx = abs(df.x - bx);
        let bdy = abs(df.y - by);
        if (bdx < 0.105 && bdy < 0.105) {
            bead_a = 0.64 * alive;
            bead_g = select(0.15, 0.90, df.y > by + 0.02);
        }
    }

    let wet = clamp(max(streak_a, bead_a) * edge_mask * rain_w, 0.0, 0.82);
    let glint = clamp(max(glint_a, bead_g * bead_a) * edge_mask * rain_w, 0.0, 1.0);
    if (wet > 0.01) {
        // Translucent wet water refraction sheen + crisp lower meniscus glint (never opaque white squares).
        let cool_refract = perc * vec3<f32>(1.04, 1.11, 1.20) + vec3<f32>(0.02, 0.04, 0.07) * mix(0.35, 1.0, day);
        perc = mix(perc, cool_refract, wet * 0.42);
        let spec_col = vec3<f32>(0.78, 0.90, 1.0) * mix(0.28, 0.82, day);
        perc = perc + spec_col * (glint * 0.26 + wet * 0.04) * (1.0 - perc * 0.55);
    }
    perc = clamp(perc, vec3<f32>(0.0), vec3<f32>(1.0));
    return perc * perc;
}

// Minecraft-scaled (~270p) pixel-art blast dirt/concrete/snow/soot splats on outer visor.
// Keeps central aiming reticle (rad < 0.36) 100% clean.
fn apply_dirt_visor(
    linear_rgb: vec3<f32>,
    pos_xy: vec2<f32>,
    dims: vec2<i32>,
    aspect: f32,
    day_factor: f32,
    visor: vec4<f32>,
) -> vec3<f32> {
    let dirt = clamp(visor.x, 0.0, 1.0);
    let dim_f = max(vec2<f32>(dims), vec2<f32>(1.0));
    let px_step = max(2.0, round(dim_f.y / 270.0));
    let pix_id = floor(pos_xy / px_step);
    let pix_uv = (pix_id * px_step + vec2<f32>(px_step * 0.5)) / dim_f;
    let centered = pix_uv - vec2<f32>(0.5);
    let fuv = centered * vec2<f32>(aspect, 1.0);
    let rad = length(fuv);
    if (rad < 0.36) {
        return linear_rgb;
    }
    let edge_mask = smoothstep(0.36, 0.80, rad);
    let outer_rim = smoothstep(0.46, 0.95, rad);
    let seed = visor.w;
    let seed_v = vec2<f32>(seed * 0.37 + 3.1, seed * 0.73 + 7.9);

    // Surface palette: 0=mud brown, 1=concrete gray, 2=cold white snow, 3=dark soot.
    let kind = u32(round(clamp(visor.y, 0.0, 3.0)));
    var col_dark = vec3<f32>(0.18, 0.13, 0.08);
    var col_light = vec3<f32>(0.36, 0.27, 0.17);
    if (kind == 1u) {
        col_dark = vec3<f32>(0.42, 0.41, 0.38);
        col_light = vec3<f32>(0.64, 0.63, 0.60);
    } else if (kind == 2u) {
        col_dark = vec3<f32>(0.76, 0.83, 0.92);
        col_light = vec3<f32>(0.94, 0.97, 1.00);
    } else if (kind == 3u) {
        col_dark = vec3<f32>(0.05, 0.05, 0.05);
        col_light = vec3<f32>(0.16, 0.15, 0.14);
    }
    let light_scale = mix(0.34, 1.0, smoothstep(0.0, 0.78, day_factor));
    col_dark *= light_scale;
    col_light *= light_scale;

    // 1. Voxel-stepped clod splatter clusters around outer perimeter.
    let clod_uv = fuv * vec2<f32>(11.5, 11.5) + seed_v;
    let clod_cell = floor(clod_uv);
    let clod_f = fract(clod_uv);
    let ch = hash21(clod_cell);
    var clod_cov = 0.0;
    if (ch > (0.78 - dirt * edge_mask * 0.38)) {
        let cx = 0.25 + 0.50 * fract(ch * 17.3);
        let cy = 0.25 + 0.50 * fract(ch * 31.7);
        let jitter = (bliz_noise(pix_id * 0.34 + seed_v) - 0.5) * 0.20;
        let d = max(abs(clod_f.x - cx), abs(clod_f.y - cy)) + jitter;
        let rad_c = (0.14 + 0.16 * fract(ch * 53.1)) * (0.55 + 0.45 * dirt);
        if (d < rad_c) {
            clod_cov = select(0.55, 1.0, d < rad_c * 0.58);
        }
    }

    // 2. Crisp scattered micro-grit specks.
    let grit_uv = fuv * vec2<f32>(34.0, 34.0) + seed_v * 1.9;
    let grit_cell = floor(grit_uv);
    let grit_f = fract(grit_uv);
    let gh = hash21(grit_cell + vec2<f32>(11.7, 5.3));
    var grit_cov = 0.0;
    if (gh > (0.86 - dirt * edge_mask * 0.26)) {
        let gx = 0.24 + 0.52 * fract(gh * 23.9);
        let gy = 0.24 + 0.52 * fract(gh * 41.3);
        if (abs(grit_f.x - gx) < 0.16 && abs(grit_f.y - gy) < 0.16) {
            grit_cov = 0.72;
        }
    }

    // 3. Radial blast smear streaks & quantized perimeter dust film.
    let ang = atan2(fuv.y, fuv.x);
    let streak_n = bliz_noise(vec2<f32>(ang * 9.0 + seed * 0.9, rad * 4.5));
    let streak_q = floor(clamp(smoothstep(0.58, 0.92, streak_n) * outer_rim * dirt * 4.0, 0.0, 3.0)) / 3.0;

    let dust_alpha = clamp(
        max(max(clod_cov * 0.76, grit_cov * 0.62), streak_q * 0.26) * edge_mask * dirt,
        0.0,
        0.80,
    );
    if (dust_alpha < 0.01) {
        return linear_rgb;
    }

    var perc = sqrt(clamp(linear_rgb, vec3<f32>(0.0), vec3<f32>(1.0)));
    let grain_h = hash21(pix_id + seed_v);
    let shade = step(0.48, grain_h) * 0.55 + clamp(clod_cov, 0.0, 1.0) * 0.30;
    let splat_col = mix(col_dark, col_light, clamp(shade, 0.0, 1.0));
    perc = mix(perc, splat_col, dust_alpha);
    perc = clamp(perc, vec3<f32>(0.0), vec3<f32>(1.0));
    return perc * perc;
}

fn cas_reinhard_compress(c: vec3<f32>) -> vec3<f32> {
    let pos = max(c, vec3<f32>(0.0));
    let l = dot(pos, vec3<f32>(0.2126, 0.7152, 0.0722));
    return pos / (1.0 + l);
}

// Minimal AgX inset -> log2 contrast rolloff -> outset curve (returns perceptual sRGB 0..1).
fn agx_lite_srgb(hdr: vec3<f32>) -> vec3<f32> {
    let agx_inset = mat3x3<f32>(
        vec3<f32>(0.84247906, 0.04232824, 0.04237565),
        vec3<f32>(0.07843360, 0.87846864, 0.07843360),
        vec3<f32>(0.07922375, 0.07916613, 0.87914297),
    );
    let agx_outset = mat3x3<f32>(
        vec3<f32>(1.19687900, -0.05289685, -0.05297164),
        vec3<f32>(-0.09802088, 1.15190313, -0.09804345),
        vec3<f32>(-0.09902974, -0.09896118, 1.15107367),
    );
    let min_ev = -12.47393;
    let max_ev = 4.026069;
    let inset = agx_inset * max(hdr, vec3<f32>(0.0));
    let log_v = clamp(
        (log2(max(inset, vec3<f32>(1e-6))) - vec3<f32>(min_ev)) / (max_ev - min_ev),
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
    let x2 = log_v * log_v;
    let x4 = x2 * x2;
    let poly = 15.5 * x4 * x2
        - 40.14 * x4 * log_v
        + 31.96 * x4
        - 6.868 * x2 * log_v
        + 0.4298 * x2
        + 0.1191 * log_v
        - vec3<f32>(0.00232);
    return clamp(
        agx_outset * clamp(poly, vec3<f32>(0.0), vec3<f32>(1.0)),
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
}

// Linear HDR input -> linear display output via AgX-lite filmic curve.
// First-person field items write alpha 4.0 (world exposure/curve parity without vignette);
// diegetic UI viewmodels (radio/bench) write alpha 6.0 (clean crisp UI legibility).
fn field_tonemap(rgb: vec3<f32>, uv: vec2<f32>, fg_mode: u32) -> vec3<f32> {
    let luma_weights = vec3<f32>(0.2126, 0.7152, 0.0722);
    let exposure = clamp(u.grade_params.x, 0.25, 3.0);
    let gamma_inv = clamp(u.grade_params.y, 0.5, 2.0);
    let sat = clamp(u.grade_params.z, 0.3, 1.5);
    let toe_lift = clamp(u.grade_tint.w, 0.0, 0.02);

    let pos = max(rgb, vec3<f32>(0.0));
    if (fg_mode == 2u) {
        let ui_srgb = agx_lite_srgb(pos);
        let ui_luma = dot(ui_srgb, luma_weights);
        let ui_bal = clamp(mix(vec3<f32>(ui_luma), ui_srgb, 0.94), vec3<f32>(0.0), vec3<f32>(1.0));
        return pow(ui_bal, vec3<f32>(2.2 * gamma_inv));
    }

    // Preserve dark indoor toe detail while keeping true black at zero.
    let peak = max(pos.r, max(pos.g, pos.b));
    let lifted = pos + vec3<f32>(toe_lift * smoothstep(0.0, 0.004, peak));
    var srgb = agx_lite_srgb(lifted * exposure);

    // Highlight split-tone tint + calibrated time-of-day saturation.
    let luma_pre = dot(srgb, luma_weights);
    let hi_weight = 0.35 + 0.65 * smoothstep(0.15, 0.85, luma_pre);
    srgb = clamp(
        srgb * mix(vec3<f32>(1.0), u.grade_tint.rgb, hi_weight),
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
    let luma_post = dot(srgb, luma_weights);
    srgb = clamp(mix(vec3<f32>(luma_post), srgb, sat), vec3<f32>(0.0), vec3<f32>(1.0));

    // Convert back to linear for sRGB ViewTarget with brightness slider soft perceptual gamma.
    var lin = pow(srgb, vec3<f32>(2.2 * gamma_inv));
    if (fg_mode == 0u) {
        let centered = (uv - vec2<f32>(0.5)) * vec2<f32>(1.5, 1.0);
        let vig = clamp(1.0 - 0.055 * dot(centered, centered), 0.84, 1.0);
        lin *= vig;
    }
    return clamp(lin, vec3<f32>(0.0), vec3<f32>(1.0));
}

// 3-layer Tarkov-style tactical flashlight glare:
// Layer A: Mie veiling glare + midtone contrast compression (+ triangular anti-banding dither)
// Layer B: Dense hot core + 6-ray aperture diffraction starburst + horizontal lens streak + micro R/B fringe
// Layer C: Retinal afterimage recovery spot
// NVG (optics_mode == 3u): P43 phosphor green-white overexposure + peripheral autogating inside circular tube mask.
fn apply_flashlight_glare(
    color: vec3<f32>,
    uv: vec2<f32>,
    aspect: f32,
    is_viewmodel: bool,
    optics_mode: u32,
    nvg_mask: f32,
) -> vec3<f32> {
    // Belt-and-suspenders thermal immunity: FLIR does not see visible flashlight beams.
    if (optics_mode == 1u || optics_mode == 2u) {
        return color;
    }

    let shock = clamp(u.glare_params.z, 0.0, 1.8);
    let adapted = clamp(u.glare_params.w, 0.0, 1.8);
    let afterimage = clamp(u.glare_fx.x, 0.0, 1.2);
    if (shock <= 0.001 && adapted <= 0.001 && afterimage <= 0.001) {
        return color;
    }

    let glare_uv = u.glare_params.xy;
    let beam_radius = max(u.glare_fx.y, 0.04);
    let tint_mode = clamp(u.glare_fx.z, 0.0, 2.0);
    let on_screen = clamp(u.glare_fx.w, 0.0, 1.0);

    let orig_perc = sqrt(clamp(color, vec3<f32>(0.0), vec3<f32>(1.0)));
    var perc = orig_perc;

    let safe_aspect = clamp(aspect, 0.5, 4.0);
    let d_src = (uv - glare_uv) * vec2<f32>(safe_aspect, 1.0);
    let r_src = length(d_src);
    let r_norm = r_src / beam_radius;

    let veil_center = mix(vec2<f32>(0.5, 0.5), clamp(glare_uv, vec2<f32>(0.0), vec2<f32>(1.0)), on_screen);
    let d_veil = (uv - veil_center) * vec2<f32>(safe_aspect, 1.0);
    let r_veil = length(d_veil);

    // Triangular-PDF dithering (+/-0.008) prevents 8-bit sRGB banding across smooth bright bloom washes.
    let dither_seed = uv * vec2<f32>(u.optics_flags.zw) + vec2<f32>(u.camera_world_y_time.z * 37.0, 11.3);
    let dither = (hash21(dither_seed) - hash21(dither_seed + vec2<f32>(19.7, 43.1))) * 0.008;

    let vm_scale = select(1.0, 0.82, is_viewmodel);

    // Chromaticity: cool-white tactical LED (tint_mode < 0.5) vs warm halogen headlight (~1.0).
    let warm_t = smoothstep(0.25, 0.85, tint_mode) * (1.0 - smoothstep(1.25, 1.75, tint_mode));
    let veil_tint = mix(vec3<f32>(0.93, 0.97, 1.0), vec3<f32>(1.0, 0.91, 0.76), warm_t);
    let core_tint = mix(vec3<f32>(0.98, 0.995, 1.0), vec3<f32>(1.0, 0.96, 0.86), warm_t);

    // 6-ray aperture diffraction starburst + hot core + horizontal anamorphic lens streak + micro R/B fringe.
    let safe_dx = select(d_src.x, 1e-5, abs(d_src.x) < 1e-5 && abs(d_src.y) < 1e-5);
    let angle = atan2(d_src.y, safe_dx);
    let ray_profile = pow(max(abs(cos(3.0 * angle + 0.22)), 0.0001), 14.0);
    let starburst = ray_profile * exp(-min(r_norm * 0.42, 20.0)) * smoothstep(0.08, 0.45, r_norm);
    let core_hot = exp(-min(r_norm * r_norm * 1.15, 24.0));
    let core_halo = exp(-min(r_norm * 0.68, 20.0));
    let lens_streak = exp(-min(abs(d_src.y) / (beam_radius * 0.22), 20.0))
        * exp(-min(abs(d_src.x) / (beam_radius * 3.8), 20.0));

    let rim_ring = smoothstep(0.32, 1.05, r_norm) * exp(-min(r_norm * 0.82, 20.0));
    let fringe_axis = clamp(d_src.x / max(r_src, 0.001), -1.0, 1.0);
    let chroma_fringe = vec3<f32>(
        max(0.0, fringe_axis) * 0.14 + 0.05,
        0.02,
        max(0.0, -fringe_axis) * 0.16 + 0.06,
    ) * rim_ring;

    if (optics_mode == 3u) {
        if (nvg_mask <= 0.001) {
            return color;
        }
        let nvg_veil_drive = clamp(shock * 0.72 + adapted * 0.36, 0.0, 1.15) * vm_scale;
        let nvg_core_drive = clamp(shock * 0.92 + adapted * 0.56, 0.0, 1.25) * on_screen;

        // Gentle peripheral autogating darkening outside the bloom center.
        let gate_zone = smoothstep(0.28, 1.25, r_veil / max(beam_radius * 1.4, 0.16));
        let autogate = clamp(nvg_veil_drive * 0.38 * gate_zone, 0.0, 0.44);
        perc *= (1.0 - autogate);

        // P43 phosphor green-white overexposure wash.
        let mie_nvg = exp(-min(r_veil * (1.25 - 0.45 * min(shock, 1.0)), 16.0));
        let veil_w = clamp(nvg_veil_drive * (0.28 + 0.72 * mie_nvg), 0.0, 0.96);
        let p43_veil = mix(vec3<f32>(0.36, 1.0, 0.52), vec3<f32>(0.78, 1.0, 0.84), clamp(veil_w, 0.0, 1.0));
        let luma_n = dot(perc, vec3<f32>(0.2126, 0.7152, 0.0722));
        perc = mix(perc, vec3<f32>(luma_n * 0.42, luma_n * 0.95, luma_n * 0.52), veil_w * 0.55);
        perc = mix(perc, p43_veil, veil_w * 0.88);

        let nvg_burst = (core_hot * 1.15 + core_halo * 0.42 + starburst * 0.58 + lens_streak * 0.28) * nvg_core_drive;
        let p43_core = mix(vec3<f32>(0.55, 1.0, 0.68), vec3<f32>(0.92, 1.0, 0.94), clamp(core_hot + shock * 0.4, 0.0, 1.0));
        perc += p43_core * (nvg_burst * vm_scale);

        if (afterimage > 0.001) {
            let spot = exp(-min(r_veil * r_veil * 4.5, 20.0)) * clamp(afterimage, 0.0, 1.0);
            perc = mix(perc, perc * vec3<f32>(0.45, 0.52, 0.48), spot * 0.45);
        }

        perc = clamp(perc + vec3<f32>(dither * clamp(nvg_veil_drive + nvg_core_drive, 0.0, 1.0)), vec3<f32>(0.0), vec3<f32>(1.0));
        perc = mix(orig_perc, perc, clamp(nvg_mask, 0.0, 1.0));
        return perc * perc;
    }

    let shock_n = clamp(shock, 0.0, 1.5);
    let adapt_n = clamp(adapted, 0.0, 1.5);
    let shock_t = clamp(shock_n, 0.0, 1.0);
    let veil_drive = clamp(shock_n * 0.82 + adapt_n * 0.14, 0.0, 1.0);
    let core_drive = clamp(shock_n * 1.05 + adapt_n * 0.78, 0.0, 1.25) * on_screen;

    // Layer A: Mie veiling glare + midtone contrast compression + shadow lift.
    // Tightens sharply once shock subsides so dark rooms clear while the emitter stays vivid.
    if (veil_drive > 0.001) {
        let mie_falloff = mix(3.40, 0.95, shock_t);
        let veil_base = mix(0.04, 0.24, shock_t);
        let mie_scatter = veil_base + (1.0 - veil_base) * exp(-min(r_veil * mie_falloff, 16.0));
        let veil_strength = clamp(veil_drive * mie_scatter * vm_scale, 0.0, 0.92);
        let mid_luma = dot(perc, vec3<f32>(0.2126, 0.7152, 0.0722));
        let compressed = mix(perc, vec3<f32>(mix(mid_luma, 0.78, 0.58)), veil_strength * 0.62);
        let shadow_lift = veil_tint * (veil_strength * 0.58 + veil_strength * veil_strength * 0.36);
        perc = mix(compressed, max(compressed, veil_tint * 0.94), veil_strength * 0.66)
            + shadow_lift * (vec3<f32>(1.0) - compressed * 0.65);
    }

    // Layer B: Dense hot white core + 6-ray starburst + horizontal lens streak + micro R/B chromatic fringe.
    if (core_drive > 0.001) {
        let r_adapt = r_norm * mix(1.45, 1.0, shock_t);
        let hot_local = exp(-min(r_adapt * r_adapt * 1.15, 24.0));
        let halo_local = exp(-min(r_adapt * 0.92, 20.0));
        let burst_energy = (hot_local * 1.15 + halo_local * 0.34 + starburst * 0.62 + lens_streak * 0.24)
            * core_drive
            * vm_scale;
        perc += core_tint * burst_energy + chroma_fringe * (core_drive * 0.45 * vm_scale);
    }

    // Layer C: Retinal afterimage — soft dark-violet/magenta complementary spot while recovering.
    if (afterimage > 0.001) {
        let ai = clamp(afterimage, 0.0, 1.0);
        let after_rad = max(beam_radius * 1.35, 0.14);
        let r_ai = r_veil / after_rad;
        let spot_core = exp(-min(r_ai * r_ai * 1.35, 20.0));
        let spot_outer = exp(-min(r_ai * 1.15, 20.0)) * 0.32;
        let spot_w = clamp((spot_core + spot_outer) * ai * 0.52 * vm_scale, 0.0, 0.58);
        let retinal_violet = vec3<f32>(0.14, 0.06, 0.20);
        perc = mix(perc, min(perc * 0.55 + retinal_violet * 0.55, retinal_violet + perc * 0.30), spot_w);
    }

    let dither_w = clamp(veil_drive + core_drive + afterimage * 0.5, 0.0, 1.0);
    perc = clamp(perc + vec3<f32>(dither * dither_w), vec3<f32>(0.0), vec3<f32>(1.0));
    return perc * perc;
}

// Sensor-specific 1P tank cannon shot flash, radial bloom kick, and AGC / auto-gating recovery.
fn apply_tank_fire_fx(
    color: vec3<f32>,
    uv: vec2<f32>,
    aspect: f32,
    optics_mode: u32,
    nvg_mask: f32,
) -> vec3<f32> {
    let flash = clamp(u.tank_fire_fx.x, 0.0, 1.0);
    let agc = clamp(u.tank_fire_fx.y, 0.0, 1.0);
    let sensor = u32(round(clamp(u.tank_fire_fx.z, 0.0, 2.0)));
    let kick = clamp(u.tank_fire_fx.w, 0.0, 1.0);
    if (flash <= 0.001 && agc <= 0.001 && kick <= 0.001) {
        return color;
    }

    let safe_aspect = clamp(aspect, 0.5, 4.0);
    // Muzzle blast originates slightly below optical center (gun barrel sits below gunner sight).
    let d_muzzle = (uv - vec2<f32>(0.5, 0.56)) * vec2<f32>(safe_aspect, 1.0);
    let r_muzzle = length(d_muzzle);
    let radial_core = exp(-min(r_muzzle * r_muzzle * 3.2, 20.0));
    let radial_halo = exp(-min(r_muzzle * 1.45, 16.0));
    let orig_perc = sqrt(clamp(color, vec3<f32>(0.0), vec3<f32>(1.0)));
    var perc = orig_perc;

    if (sensor == 1u || optics_mode == 1u || optics_mode == 2u) {
        // FLIR (White-Hot / Black-Hot): intense thermal bloom flash + realistic AGC auto-gain darken/recovery dip.
        let black_hot = optics_mode == 2u;
        let agc_darken = clamp(agc * 0.46, 0.0, 0.52);
        let agc_target = select(vec3<f32>(0.04, 0.045, 0.05), vec3<f32>(0.88, 0.89, 0.90), black_hot);
        perc = mix(perc, agc_target, agc_darken * (0.65 + 0.35 * (1.0 - radial_halo)));
        let luma_f = dot(perc, vec3<f32>(0.299, 0.587, 0.114));
        perc = mix(perc, vec3<f32>(luma_f * (1.0 - agc * 0.24)), agc * 0.45);
        let flir_bloom = clamp(
            flash * 0.78 + kick * (0.28 + 0.52 * radial_halo) + flash * 0.42 * radial_core,
            0.0,
            0.96,
        );
        let hot_col = select(vec3<f32>(0.96, 0.98, 1.0), vec3<f32>(0.03, 0.035, 0.04), black_hot);
        perc = mix(perc, hot_col, flir_bloom);
    } else if (sensor == 2u || optics_mode == 3u) {
        // NVG: P43 green-phosphor tube bloom + rapid auto-gating clamp/recovery inside circular tube mask.
        if (nvg_mask <= 0.001) {
            return color;
        }
        let gate_dip = clamp(agc * 0.54, 0.0, 0.58);
        perc *= (1.0 - gate_dip);
        let nvg_bloom = clamp(flash * 0.72 + kick * (0.24 + 0.48 * radial_halo), 0.0, 0.95);
        let p43_flash = mix(
            vec3<f32>(0.30, 1.0, 0.46),
            vec3<f32>(0.84, 1.0, 0.88),
            clamp(radial_core * flash + kick * 0.35, 0.0, 1.0),
        );
        perc = mix(perc, max(perc, p43_flash), nvg_bloom * 0.85) + p43_flash * (radial_core * flash * 0.40);
        perc = mix(orig_perc, clamp(perc, vec3<f32>(0.0), vec3<f32>(1.0)), clamp(nvg_mask, 0.0, 1.0));
    } else {
        // Day optical sight: warm muzzle-flash exposure wash + subtle radial golden glare + quick iris recovery.
        let iris_dip = clamp(agc * 0.16, 0.0, 0.18);
        perc *= (1.0 - iris_dip);
        let warm_wash = vec3<f32>(1.0, 0.82, 0.52);
        let golden_core = vec3<f32>(1.0, 0.92, 0.70);
        let wash_amt = clamp(flash * 0.34 + kick * 0.18 * radial_halo, 0.0, 0.54);
        perc = mix(perc, max(perc, warm_wash * 0.95), wash_amt * 0.65);
        perc += golden_core * ((radial_core * 0.42 + radial_halo * 0.18) * (flash * 0.75 + kick * 0.35));
    }

    perc = clamp(perc, vec3<f32>(0.0), vec3<f32>(1.0));
    return perc * perc;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let dims = vec2<i32>(i32(u.optics_flags.z), i32(u.optics_flags.w));
    let sensor_uv = feed_uv(in.uv, in.pos.xy);
    let px = clamp(vec2<i32>(sensor_uv * vec2<f32>(dims)), vec2<i32>(0), dims - vec2<i32>(1));
    let rev_depth = textureLoad(depth_tex, px, 0);

    var dist_m = 2048.0;
    var horizontal_m = 2048.0;
    var world_y = u.camera_world_y_time.x;
    let cam_rel = u.camera_offset_pad.xyz;
    var wp = unproject_relative(sensor_uv, 0.005);
    let view_ray = normalize(wp - cam_rel);
    if (rev_depth > 0.000001) {
        wp = unproject_relative(sensor_uv, rev_depth);
        dist_m = length(wp - cam_rel);
        horizontal_m = length(wp.xz - cam_rel.xz);
        world_y = u.camera_world_y_time.x + (wp.y - cam_rel.y);
    }
    // 1.25 m foreground weapon/scope guard + HDR alpha tag (>2.0) written by 1P viewmodel pass.
    let raw_scene_a = textureLoad(scene_tex, px, 0).a;
    let fg_guard = select(0.0, 1.0, dist_m > 1.25 && raw_scene_a < 2.0);
    let is_strategic = (u.optics_flags.y & 2u) != 0u;

    // 1. True 3D depth-occluded world-space spherical blast pressure front (never a 2D drone overlay):
    //    - Surface ring wraps physically across streets, craters, and walls at |wp - origin| ~= radius_m.
    //    - Atmospheric condensation dome rim only renders where sphere front `t_front < dist_m` (occluded by buildings!).
    var sample_uv = sensor_uv;
    var shock_chroma = vec2<f32>(0.0);
    var shock_sheen = 0.0;
    if (fg_guard > 0.5 && u.feed.x < 0.5 && !is_strategic) {
        for (var i = 0u; i < 4u; i = i + 1u) {
            let ring = u.shock_rings[i];
            let packed = ring.w;
            if (packed > 1.0) {
                let radius_m = floor(packed) * 0.0625;
                let strength = fract(packed);
                let origin_rel = ring.xyz;
                let shell_w = clamp(radius_m * 0.075, 0.35, 1.65);

                // (a) 3D surface pressure wave sweeping over terrain & buildings.
                var surf_band = 0.0;
                if (rev_depth > 0.000001) {
                    let d_surf = length(wp - origin_rel);
                    surf_band = exp(-pow((d_surf - radius_m) / shell_w, 2.0)) * strength * 0.55;
                }

                // (b) 3D atmospheric refraction shell strictly occluded by foreground geometry (`t_front < dist_m`).
                var rim_band = 0.0;
                var warp_dir = vec2<f32>(0.0);
                let oc = cam_rel - origin_rel;
                let b = dot(oc, view_ray);
                let c = dot(oc, oc) - radius_m * radius_m;
                let disc = b * b - c;
                if (disc > 0.0) {
                    let sqrt_d = sqrt(disc);
                    let t_front = -b - sqrt_d;
                    if (t_front > 1.35 && t_front < dist_m) {
                        let cos_th = clamp(sqrt_d / max(radius_m, 0.25), 0.0, 1.0);
                        rim_band = pow(1.0 - cos_th, 5.0) * strength * 0.45;
                        let hit_rel = cam_rel + view_ray * t_front;
                        let n_hit = normalize(hit_rel - origin_rel);
                        let p_off = hit_rel + n_hit * 0.25;
                        let d_off = normalize(p_off - cam_rel) - view_ray;
                        let uv_push = vec2<f32>(d_off.x - d_off.z * 0.35, -d_off.y);
                        let push_len = length(uv_push);
                        if (push_len > 1e-4) {
                            warp_dir = uv_push / push_len;
                        }
                    }
                }

                let total_band = clamp(surf_band + rim_band, 0.0, 0.85);
                if (total_band > 0.003) {
                    sample_uv = clamp(sample_uv + warp_dir * (rim_band * 0.009), vec2<f32>(0.0), vec2<f32>(1.0));
                    shock_chroma += warp_dir * (rim_band * 0.0024);
                    shock_sheen += total_band;
                }
            }
        }
    }

    let t_med = u.camera_world_y_time.z;
    let aspect = min(f32(dims.x) / max(1.0, f32(dims.y)), 1.45);
    let centered = in.uv - vec2<f32>(0.5);
    let rad_med = length(centered * vec2<f32>(aspect, 1.0));
    let pk = u.medical.w;
    let morph = smoothstep(0.84, 0.94, pk);
    let boost = u.stimulant.x;
    let nausea = u.stimulant.y;
    if (nausea > 0.01 || morph > 0.005) {
        let sway = vec2<f32>(sin(in.uv.y*6.0+t_med*2.2)*0.006, cos(in.uv.x*5.0-t_med*1.9)*0.005);
        let swim = vec2<f32>(
            sin(sample_uv.y*5.2+t_med*1.15)*0.0028 + cos(sample_uv.x*3.1-t_med*0.72)*0.0018,
            cos(sample_uv.x*4.7+t_med*0.92)*0.0024 + sin(sample_uv.y*2.9+t_med*0.65)*0.0016);
        sample_uv = clamp(sample_uv + nausea*sway + morph*swim*mix(0.28,1.0,smoothstep(0.04,0.34,rad_med)),
            vec2<f32>(0.002),vec2<f32>(0.998));
    }
    let optics = u.optics_flags.x;
    let enable_atm = (u.optics_flags.y & 1u) != 0u;
    let strategic_map = (u.optics_flags.y & 2u) != 0u;

    // Subtle upward barrel heat shimmer in lower-center muzzle zone (crosshair & edges stay crisp).
    let heat_shimmer = clamp(u.combat_visor.z, 0.0, 1.0);
    if (heat_shimmer > 0.01 && optics == 0u && !strategic_map && u.feed.x < 0.5 && raw_scene_a < 2.0) {
        let reticle_clear = smoothstep(0.06, 0.15, rad_med);
        let x_env = 1.0 - smoothstep(0.06, 0.25, abs(in.uv.x - 0.52));
        let y_env = smoothstep(0.52, 0.64, in.uv.y) * (1.0 - smoothstep(0.86, 0.97, in.uv.y));
        let shimmer_mask = x_env * y_env * reticle_clear * heat_shimmer;
        if (shimmer_mask > 0.001) {
            let w1 = sin(in.uv.y * 54.0 + t_med * 11.5 + sin(in.uv.x * 26.0 - t_med * 3.2) * 1.4);
            let w2 = cos(in.uv.x * 42.0 + in.uv.y * 31.0 + t_med * 8.3);
            let shimmer_off = vec2<f32>(w1 * 0.72 + w2 * 0.28, (w2 - w1 * 0.35) * 0.55) * (0.0028 * shimmer_mask);
            sample_uv = clamp(sample_uv + shimmer_off, vec2<f32>(0.002), vec2<f32>(0.998));
        }
    }

    // 8-slot world-space convective heat haze (turbine exhausts, hot barrels, fires, backblast, blasts).
    // WGPU UV has y=0 at top, y=1 at bottom => pixels ABOVE plume.y have in.uv.y < plume.y => dy = plume.y - in.uv.y > 0.
    // Reverse-Z foreground protection BEFORE and AFTER displacement prevents smearing foreground gun/tank/blocks.
    if (!strategic_map && u.feed.x < 0.5 && raw_scene_a < 2.0) {
        var haze_offset = vec2<f32>(0.0, 0.0);
        var min_plume_rev_depth = 1.0;
        var haze_triggered = false;
        let haze_optic_scale = select(1.0, 0.35, optics != 0u);

        for (var i = 0u; i < 8u; i = i + 1u) {
            let a = u.heat_plumes_a[i];
            let b = u.heat_plumes_b[i];
            if (b.w <= 0.5 || b.x <= 0.001) {
                continue;
            }
            let plume_rev_depth = b.y;
            if (rev_depth > plume_rev_depth + 0.0005) {
                continue;
            }
            let dy = a.y - in.uv.y;
            let height_uv = max(a.w, 0.004);
            let base_pad = height_uv * 0.14;
            if (dy < -base_pad || dy > height_uv) {
                continue;
            }
            let v_t = clamp((dy + base_pad) / (height_uv + base_pad), 0.0, 1.0);
            let spread = 0.72 + 0.68 * v_t;
            let radius_uv = max(a.z * spread, 0.004);
            let dx = in.uv.x - a.x;
            if (abs(dx) > radius_uv) {
                continue;
            }

            let h_env = 1.0 - smoothstep(0.18, 1.0, abs(dx) / radius_uv);
            let v_env = smoothstep(0.0, 0.18, v_t) * (1.0 - smoothstep(0.55, 1.0, v_t));
            let mask = h_env * v_env * clamp(b.x, 0.0, 1.5) * haze_optic_scale;
            if (mask <= 0.001) {
                continue;
            }

            let rise = clamp(b.z, 0.5, 25.0);
            let slot_phase = f32(i) * 1.93;
            let w1 = sin(dy * 92.0 - t_med * (rise * 2.6) + dx * 28.0 + slot_phase);
            let w2 = cos(dy * 158.0 - t_med * (rise * 4.1) - dx * 54.0 + slot_phase * 1.7);
            let w3 = sin((dx * 76.0 + dy * 48.0) - t_med * (rise * 1.9) + slot_phase * 0.7);
            let amp = clamp(0.0022 + 0.0036 * min(b.x, 1.0), 0.0018, 0.0060) * mask;
            haze_offset += vec2<f32>(
                (w1 * 0.55 + w2 * 0.30 + w3 * 0.15) * amp,
                (w2 * 0.50 - w1 * 0.25) * amp * 0.65,
            );
            min_plume_rev_depth = min(min_plume_rev_depth, plume_rev_depth);
            haze_triggered = true;
        }

        if (haze_triggered) {
            let clamped_off = clamp(haze_offset, vec2<f32>(-0.0065), vec2<f32>(0.0065));
            let cand_uv = clamp(sample_uv + clamped_off, vec2<f32>(0.002), vec2<f32>(0.998));
            let cand_px = clamp(vec2<i32>(cand_uv * vec2<f32>(dims)), vec2<i32>(0), dims - vec2<i32>(1));
            let sample_rev_depth = textureLoad(depth_tex, cand_px, 0);
            let sample_scene_a = textureLoad(scene_tex, cand_px, 0).a;
            if (sample_rev_depth <= min_plume_rev_depth + 0.0005 && sample_scene_a < 2.0) {
                sample_uv = cand_uv;
            }
        }
    }

    var color = textureSampleLevel(scene_tex, linear_sampler, sample_uv, 0.0).rgb;
    if (shock_sheen > 0.002) {
        let sc = clamp(shock_sheen, 0.0, 0.75);
        let r_uv = clamp(sample_uv + shock_chroma, vec2<f32>(0.0), vec2<f32>(1.0));
        let b_uv = clamp(sample_uv - shock_chroma, vec2<f32>(0.0), vec2<f32>(1.0));
        color.r = mix(color.r, textureSampleLevel(scene_tex, linear_sampler, r_uv, 0.0).r, 0.35 * sc);
        color.b = mix(color.b, textureSampleLevel(scene_tex, linear_sampler, b_uv, 0.0).b, 0.35 * sc);
        // Subtle 3D dust/condensation highlight along the physical ground/air pressure front.
        color += vec3<f32>(0.030, 0.032, 0.036) * sc * sc;
    }
    let tint_med = select(0.25, 1.0, optics == 0u);
    // 5-tap Reinhard-weighted Luma CAS (combined cleanly with analgesic/stimulant sharpen).
    if (optics == 0u
        && !strategic_map
        && u.feed.x < 0.5
        && u.status_fx.x < 0.05
        && raw_scene_a < 5.0
        && (u.grade_params.w > 0.005 || pk > 0.01 || boost > 0.01))
    {
        let med_sharp = clamp(0.55 * (pk * (1.0 - 0.55 * morph) + boost), 0.0, 1.0);
        let cas_base = clamp(u.grade_params.w, 0.0, 1.0);
        let eff_sharp = clamp(max(cas_base, med_sharp) + min(cas_base, med_sharp) * 0.25, 0.0, 1.0);
        if (eff_sharp > 0.005) {
            let luma_w = vec3<f32>(0.2126, 0.7152, 0.0722);
            let max_px = dims - vec2<i32>(1);
            let cas_px = clamp(vec2<i32>(sample_uv * vec2<f32>(dims)), vec2<i32>(0), max_px);
            let is_vm = raw_scene_a >= 2.0;
            let c_r = cas_reinhard_compress(color);
            let l_c = dot(c_r, luma_w);

            let t_n = textureLoad(scene_tex, clamp(cas_px + vec2<i32>(0, -1), vec2<i32>(0), max_px), 0);
            let t_s = textureLoad(scene_tex, clamp(cas_px + vec2<i32>(0, 1), vec2<i32>(0), max_px), 0);
            let t_e = textureLoad(scene_tex, clamp(cas_px + vec2<i32>(1, 0), vec2<i32>(0), max_px), 0);
            let t_w = textureLoad(scene_tex, clamp(cas_px + vec2<i32>(-1, 0), vec2<i32>(0), max_px), 0);

            let n_r = select(c_r, cas_reinhard_compress(t_n.rgb), (t_n.a >= 2.0) == is_vm);
            let s_r = select(c_r, cas_reinhard_compress(t_s.rgb), (t_s.a >= 2.0) == is_vm);
            let e_r = select(c_r, cas_reinhard_compress(t_e.rgb), (t_e.a >= 2.0) == is_vm);
            let w_r = select(c_r, cas_reinhard_compress(t_w.rgb), (t_w.a >= 2.0) == is_vm);

            let l_n = dot(n_r, luma_w);
            let l_s = dot(s_r, luma_w);
            let l_e = dot(e_r, luma_w);
            let l_w = dot(w_r, luma_w);
            let min_l = min(l_c, min(min(l_n, l_s), min(l_e, l_w)));
            let max_l = max(l_c, max(max(l_n, l_s), max(l_e, l_w)));
            let amp = clamp(min(min_l, 1.0 - max_l) / max(max_l, 1e-4), 0.0, 1.0);
            let w = -sqrt(amp) * mix(0.0, 0.18, eff_sharp);
            let out_r = max((c_r + w * (n_r + s_r + e_r + w_r)) / (1.0 + 4.0 * w), vec3<f32>(0.0));
            let out_luma = clamp(dot(out_r, luma_w), 0.0, 0.999);
            let inv_scale = 1.0 / max(1.0 - out_luma, 0.05);
            color = clamp(out_r * inv_scale, vec3<f32>(0.0), vec3<f32>(64.0));
        }
    }
    // Short, local camera response. Clear sights and HUD; smear only
    // peripheral highlights on the moving frame. No persistent lens filter.
    if (optics == 0u && !strategic_map && u.feed.x < 0.5 && raw_scene_a < 5.0
        && (u.feed_horizon.z > 0.001 || abs(u.feed_horizon.w) > 0.001)) {
        let rim = smoothstep(0.14, 0.74, rad_med);
        let hit = rim * u.feed_horizon.z;
        if (hit > 0.004) {
            let step_uv = (centered * 0.009 + vec2<f32>(0.0, -0.0018)) * hit;
            let inner = textureSampleLevel(scene_tex, linear_sampler, sample_uv - step_uv, 0.0).rgb;
            let outer = textureSampleLevel(scene_tex, linear_sampler, sample_uv + step_uv, 0.0).rgb;
            let smear = mix(inner, outer, vec3<f32>(0.30, 0.50, 0.70));
            color = mix(color, smear, hit * 0.63);
        }
        // Depth-gate gunshot exposure flash so sky & sky clouds (rev_depth == 0) never light up during gunfire.
        let world_flash_mask = select(0.0, 1.0, rev_depth > 0.000001 || raw_scene_a >= 2.0);
        let light = u.feed_horizon.w * smoothstep(0.04, 0.36, rad_med) * world_flash_mask;
        color = color * (1.0 + light - 0.115 * hit) + max(0.0, light) * vec3<f32>(0.068, 0.041, 0.018);
    }
    if (morph > 0.005) {
        let offset = centered / max(0.001, length(centered)) * morph * smoothstep(0.06,0.75,rad_med)*0.0042*tint_med;
        let red = textureSampleLevel(scene_tex,linear_sampler,sample_uv+offset,0.0).r;
        let blue = textureSampleLevel(scene_tex,linear_sampler,sample_uv-offset,0.0).b;
        let halo = vec2<f32>(0.0045,0.0045*aspect)*(0.65+0.35*sin(t_med*0.85));
        let haze = (textureSampleLevel(scene_tex,linear_sampler,sample_uv+halo,0.0).rgb +
            textureSampleLevel(scene_tex,linear_sampler,sample_uv-halo,0.0).rgb +
            textureSampleLevel(scene_tex,linear_sampler,sample_uv+vec2<f32>(halo.x,-halo.y),0.0).rgb +
            textureSampleLevel(scene_tex,linear_sampler,sample_uv+vec2<f32>(-halo.x,halo.y),0.0).rgb)*0.25;
        color = mix(color,vec3<f32>(red,color.g,blue),morph*0.68*tint_med);
        color = mix(color,haze * vec3<f32>(1.10,1.01,0.86)+vec3<f32>(0.035,0.022,0.006),
            morph*(0.14+0.22*smoothstep(0.18,0.85,rad_med))*tint_med);
    }
    let visible_feed = u.feed.x > 0.5 && optics == 0u && u.feed.w < 0.5;

    // 2. Volumetric sun shafts (attenuated by smoke transmittance in scene_tex.a; opaque fog already
    // ran in hdr_lighting.wgsl BEFORE vfx_pass so smoke never clips at the horizon or ghosts tanks).
    // Soften sub-pixel terrain detail in elevated views. Keep silhouettes,
    // entity textures, near geometry and overlays at their native resolution.
    if ((strategic_map || visible_feed) && rev_depth > 0.000001 && dist_m > 20.0 && textureLoad(light_gb_tex, px, 0).a > 0.5) {
        let step_uv = vec2<f32>(0.55) / vec2<f32>(dims);
        let other = vec2<f32>(step_uv.x, -step_uv.y);
        let a = textureSampleLevel(scene_tex, linear_sampler, sample_uv - step_uv, 0.0).rgb;
        let b = textureSampleLevel(scene_tex, linear_sampler, sample_uv + step_uv, 0.0).rgb;
        let c = textureSampleLevel(scene_tex, linear_sampler, sample_uv - other, 0.0).rgb;
        let d = textureSampleLevel(scene_tex, linear_sampler, sample_uv + other, 0.0).rgb;
        let spread = max(max(abs(color - a), abs(color - b)), max(abs(color - c), abs(color - d)));
        let weight = 1.0 - smoothstep(0.05, 0.16, max(spread.r, max(spread.g, spread.b)));
        color = mix(color, (a + b + c + d) * 0.25, 0.62 * weight * smoothstep(20.0, 44.0, dist_m));
    }
    if (visible_feed) {
        color = feed_lens(color, sample_uv);
    }
    let smoke_trans = select(clamp(raw_scene_a, 0.0, 1.0), 1.0, raw_scene_a >= 2.0);
    var atmos_add = vec3<f32>(0.0);
    if (enable_atm && !strategic_map && optics == 0u && u.camera_offset_pad.w > 0.5) {
        let energy = u.sun_screen_dir.z;
        if (energy > 0.0001 && fg_guard > 0.5) {
            // 5-tap smooth tent filter over half-res shafts removes any IGN dither circles/dots.
            let stex = 0.85 / max(vec2<f32>(textureDimensions(shafts_tex)), vec2<f32>(1.0));
            let beam = textureSampleLevel(shafts_tex, linear_sampler, sample_uv, 0.0).r * 0.40
                + textureSampleLevel(shafts_tex, linear_sampler, sample_uv + stex, 0.0).r * 0.15
                + textureSampleLevel(shafts_tex, linear_sampler, sample_uv - stex, 0.0).r * 0.15
                + textureSampleLevel(shafts_tex, linear_sampler, sample_uv + vec2<f32>(stex.x, -stex.y), 0.0).r * 0.15
                + textureSampleLevel(shafts_tex, linear_sampler, sample_uv + vec2<f32>(-stex.x, stex.y), 0.0).r * 0.15;
            let tint = mix(vec3<f32>(1.0,0.63,0.35), vec3<f32>(1.0,0.92,0.78), smoothstep(0.06,0.74,u.sun_screen_dir.w));
            let path = smoothstep(1.25, 16.0, dist_m);
            atmos_add += tint * (beam * energy * path * smoke_trans * 0.34);
        }
    }

    // 3. True HDR Dual-Kawase bloom composite (strongly occluded behind dense smoke and dark scope bezel).
    if (u.weather_combat.w > 0.001 && optics == 0u && u.camera_offset_pad.w > 0.5) {
        let bloom = textureSampleLevel(bloom_tex, linear_sampler, sensor_uv, 0.0).rgb;
        let bloom_vis = mix(0.02, 1.0, smoke_trans * smoke_trans);
        let fire_bloom_boost = select(
            1.0,
            1.0 + clamp(u.tank_fire_fx.w, 0.0, 1.0) * 1.45,
            rev_depth > 0.000001,
        );
        // Prevent bright muzzle-flash bloom from leaking a golden haze onto the opaque black foreground scope bezel.
        let scoped_bezel = select(0.0, clamp(max(u.status_fx.w, u.scope_center.z), 0.0, 1.0), raw_scene_a >= 2.0 && u.scope.x > 0.0);
        let bezel_damp = mix(1.0, 0.10, scoped_bezel);
        atmos_add += bloom * (u.weather_combat.w * bloom_vis * fire_bloom_boost * bezel_damp);
    }
    color += atmos_add;

    // 4. Optics: FLIR (White-Hot / Black-Hot) or P43 NVG (encode perceptual -> linear for sRGB ViewTarget).
    var nvg_mask = 1.0;
    if (optics == 1u || optics == 2u) {
        let flir_lin = max(color, vec3<f32>(0.0));
        let luma = dot(flir_lin / (vec3<f32>(1.0) + flir_lin), vec3<f32>(0.299, 0.587, 0.114));
        let geo_heat = textureLoad(heat_tex, px, 0).r * smoke_trans;
        let gb_light = textureLoad(light_gb_tex, px, 0);
        // Vanilla mcrs entities have light.a == 0.0 while opaque terrain has 1.0.
        let vanilla_entity_heat = select(0.0, 0.82 * smoke_trans, rev_depth > 0.000001 && gb_light.a < 0.5 && geo_heat < 0.01);
        let sky_cold = select(0.03, 0.12 + luma * 0.20, rev_depth > 0.000001);
        let emissive_heat = clamp((dot(color, vec3<f32>(0.33)) - 1.1) * 0.5, 0.0, 1.0);
        var thermal = max(max(geo_heat, vanilla_entity_heat), max(mix(0.45, sky_cold, smoke_trans), emissive_heat));
        // Visible-light fog is bypassed in this palette. Match its horizontal
        // footprint without dimming a high camera looking straight down.
        if (u.feed.x > 0.5) {
            let fade = smoothstep(u.feed_horizon.x, u.feed_horizon.y, horizontal_m);
            thermal = mix(thermal, 0.03, fade);
        }
        let noise = (hash21(in.pos.xy + vec2<f32>(u.camera_world_y_time.z * 60.0, 1.0)) - 0.5) * 0.022;
        let scan = sin(in.pos.y * 1.5) * 0.012;
        thermal = clamp(thermal + noise + scan, 0.0, 1.0);
        if (optics == 2u) {
            thermal = 1.0 - thermal;
        }
        // Convert perceptual thermal gray to linear so hardware sRGB output preserves crisp black sky & bright hot spots.
        let perc = vec3<f32>(thermal * 0.96, thermal * 0.98, thermal);
        color = pow(perc, vec3<f32>(2.2));
    } else if (optics == 3u) {
        // P43 phosphor green NVG with low-light amplification + grain + tube vignette.
        let luma = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
        let amp = clamp(pow(luma * 2.4 + 0.03, 0.75), 0.0, 1.25);
        let grain = (hash21(in.pos.xy + vec2<f32>(u.camera_world_y_time.z * 90.0, 3.0)) - 0.5) * 0.08;
        let g = clamp(amp + grain, 0.0, 1.0);
        let rad = length((in.uv - vec2<f32>(0.5)) * vec2<f32>(1.55, 1.0));
        let tube = 1.0 - smoothstep(0.70, 1.02, rad);
        nvg_mask = tube;
        let perc = clamp(vec3<f32>(g * 0.16, g * 0.98, g * 0.34) * tube, vec3<f32>(0.0), vec3<f32>(1.0));
        color = pow(perc, vec3<f32>(2.2));
    }

    // 5. Status FX chain: concussion -> weapon_fx -> medical_fx -> uav_signal (strict order).
    let conc = u.status_fx.x;
    if (conc > 0.001) {
        let t_c = u.camera_world_y_time.z;
        let wobble = vec2<f32>(sin(t_c * 2.1) * 0.0045, cos(t_c * 1.65) * 0.0035) * conc;
        let c_uv = clamp(sample_uv + wobble, vec2<f32>(0.0), vec2<f32>(1.0));
        let dir = in.uv - vec2<f32>(0.5, 0.5);
        let rad_c = length(dir * vec2<f32>(1.35, 1.0));
        if (optics == 0u) {
            // Double-vision diplopia ghosting + radial peripheral blur + subtle chromatic split.
            let ghost_off = vec2<f32>(0.011 * conc * sin(t_c * 1.3 + 0.5), 0.005 * conc);
            let ghost_a = textureSampleLevel(scene_tex, linear_sampler, clamp(c_uv + ghost_off, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;
            let ghost_b = textureSampleLevel(scene_tex, linear_sampler, clamp(c_uv - ghost_off, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;
            let blur_r = clamp(rad_c * 0.016 * conc, 0.0, 0.022);
            let blur_out = textureSampleLevel(scene_tex, linear_sampler, clamp(c_uv + dir * blur_r, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;
            let blur_in = textureSampleLevel(scene_tex, linear_sampler, clamp(c_uv - dir * blur_r, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;
            let diplopia = mix(color, (ghost_a + ghost_b) * 0.5, clamp(conc * 0.34, 0.0, 0.34));
            let radial = mix(diplopia, (blur_out + blur_in) * 0.5, clamp(rad_c * conc * 0.55, 0.0, 0.50));
            let r = textureSampleLevel(scene_tex, linear_sampler, clamp(c_uv + dir * (0.010 * conc), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).r;
            let g = radial.g;
            let b = textureSampleLevel(scene_tex, linear_sampler, clamp(c_uv - dir * (0.010 * conc), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).b;
            let ca_delta = vec3<f32>(r - g, 0.0, b - g) * clamp(conc * 0.38, 0.0, 0.45);
            color = max(radial + ca_delta, vec3<f32>(0.0));
        }
        // Ear-ringing desaturation + gentle peripheral softness (never blacking out the screen).
        let c_luma = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
        color = mix(color, vec3<f32>(c_luma), clamp(conc * 0.36, 0.0, 0.40));
        let soft_edge = 1.0 - smoothstep(0.56, 1.12, rad_c) * clamp(conc * 0.16, 0.0, 0.16);
        color *= soft_edge;
    }

    // Live 3D-projected rifle scope eyepiece: optical glass refraction/AR coating inside,
    // dynamic recoil+sway eyebox shadow ("scope shadow"), and peripheral DoF blur outside.
    let scope_dof = max(u.status_fx.w, u.scope_center.z);
    if (optics == 0u && !strategic_map && u.feed.x < 0.5 && scope_dof > 0.001 && u.scope.x > 0.0) {
        let size = vec2<f32>(dims);
        let sc_center = select(vec2<f32>(0.5, 0.5), u.scope_center.xy, u.scope_center.z > 0.001);
        let r_px = max(u.scope.x * size.y, 1.0);
        let lens = (in.uv - sc_center) * size / r_px;
        let rad = length(lens);
        let outside = smoothstep(1.015, 1.18, rad);
        let inside = 1.0 - smoothstep(0.96, 1.02, rad);

        // Inside glass: subtle curved-lens edge warp, lateral R/B chromatic fringe, and AR coating sheen.
        // Never overwrite foreground 1P weapon/barrel pixels (`raw_scene_a >= 2.0`) with warped world grass,
        // and preserve sun shafts / bloom (`atmos_add`) inside the glass!
        let is_world_px = 1.0 - step(2.0, raw_scene_a);
        if (inside > 0.01 && rad > 0.66 && is_world_px > 0.5) {
            let edge_t = smoothstep(0.66, 1.00, rad);
            let dir_uv = (lens / max(rad, 1e-4)) * (r_px / size);
            let warp_uv = clamp(sample_uv - dir_uv * (edge_t * edge_t * 0.022 * scope_dof), vec2<f32>(0.0), vec2<f32>(1.0));
            let ca = dir_uv * (edge_t * edge_t * 0.0065 * scope_dof);
            let c_r = textureSampleLevel(scene_tex, linear_sampler, clamp(warp_uv + ca, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).r;
            let c_g = textureSampleLevel(scene_tex, linear_sampler, warp_uv, 0.0).g;
            let c_b = textureSampleLevel(scene_tex, linear_sampler, clamp(warp_uv - ca, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).b;
            color = mix(color, vec3<f32>(c_r, c_g, c_b) + atmos_add, inside * edge_t * 0.78);
        }
        if (inside > 0.01) {
            // Subtle multi-coated optical glass micro-contrast tint before eyebox darkening.
            color = mix(color, color * vec3<f32>(0.965, 1.005, 0.995), 0.28 * inside * scope_dof);
        }

        // Outside ocular: smooth peripheral DoF blur & dimming around the live moving scope tube.
        let blur_w = outside * scope_dof;
        if (blur_w > 0.01) {
            let px_step = clamp(size.y * 0.0052, 2.0, 7.5) * blur_w / size;
            let offsets = array<vec2<f32>, 8>(
                vec2<f32>(1.0, 0.0), vec2<f32>(-1.0, 0.0), vec2<f32>(0.0, 1.0), vec2<f32>(0.0, -1.0),
                vec2<f32>(0.55, 0.55), vec2<f32>(-0.55, 0.55), vec2<f32>(0.55, -0.55), vec2<f32>(-0.55, -0.55)
            );
            var sum = vec3<f32>(0.0);
            for (var i = 0u; i < 8u; i++) {
                let uv = clamp(sample_uv + offsets[i] * px_step, vec2<f32>(0.0), vec2<f32>(1.0));
                let tap_rad = length((uv - sc_center) * size / r_px);
                // Keep bright sky/muzzle-flash pixels inside the ocular glass from bleeding outward onto the dark scope bezel.
                let tap = select(color, textureSampleLevel(scene_tex, linear_sampler, uv, 0.0).rgb, tap_rad >= 1.03);
                sum += tap;
            }
            color = mix(color, sum * 0.125 + atmos_add * 0.85, blur_w * 0.92);
        }

        // Physical baffled tube wall falloff + true-black dynamic eyebox shadow crescent.
        // Crushes linear HDR via pow(..., 2.6) so tube edges read true black even against bright daytime sky.
        let recoil_k = clamp(u.scope_center.w, 0.0, 1.0);
        let lag_mag = clamp(u.scope.w, 0.0, 1.0);
        let inner_tube = smoothstep(0.84, 0.985, rad) * 0.92;
        let eye_shift = u.scope.yz * (0.42 + 0.36 * recoil_k);
        let crescent = smoothstep(0.76 - 0.18 * recoil_k, 0.94, length(lens + eye_shift));
        let crescent_w = mix(0.92, 1.0, clamp(lag_mag * 1.15 + recoil_k * 0.65, 0.0, 1.0));
        let inner_shade = clamp(inner_tube + crescent_w * crescent, 0.0, 1.0);
        let inner_rem = max(1.0 - inner_shade * scope_dof, 0.0);
        let inner_trans = select(0.0, pow(inner_rem, 2.6), inner_rem > 1e-5);
        let outer_trans = 1.0 - 0.56 * scope_dof;
        color *= mix(inner_trans, outer_trans, outside);

        // AR lens coating Fresnel, optical sun ghosts/veiling glare, and eyepiece rim glint
        // applied AFTER inner_shade so the black tube shadow never kills glass surface reflections.
        if (inside > 0.01) {
            let glass_w = inside * scope_dof;
            let day_k = smoothstep(0.04, 0.45, u.camera_world_y_time.w);
            let sun_elev = smoothstep(0.02, 0.22, u.sun_screen_dir.w);
            let sun_fwd = clamp(u.sun_shape.w, 0.0, 1.0);
            let clear_sky = 1.0 - smoothstep(0.15, 0.85, u.weather_combat.x) * 0.78;
            let sun_align = smoothstep(0.55, 0.96, sun_fwd) * sun_elev * clear_sky;

            let sun_delta_raw = (u.sun_screen_dir.xy - sc_center) * size / r_px;
            let sun_delta_len = length(sun_delta_raw);
            let sun_dir_2d = select(
                vec2<f32>(0.0, -1.0),
                sun_delta_raw / max(sun_delta_len, 1e-4),
                sun_delta_len > 1e-3,
            );
            let lens_dir = lens / max(rad, 1e-4);

            // 1. Dynamic emerald/cyan Fresnel AR coating sheen reacting to eye offset.
            let ar_p = lens - u.scope.yz * 0.6;
            let ar_r = clamp(length(ar_p), 0.0, 1.08);
            let ar_sky = 0.45 + 0.55 * clamp(-ar_p.y * 0.8 + 0.35, 0.0, 1.0);
            let ar_fresnel = smoothstep(0.28, 1.02, ar_r) * ar_r * ar_r * ar_sky * (0.14 + 0.86 * day_k);
            let ar_tint = mix(vec3<f32>(0.04, 0.14, 0.12), vec3<f32>(0.06, 0.16, 0.20), clamp(rad, 0.0, 1.0));
            var ar_add = ar_tint * (ar_fresnel * 0.26);

            // 2. Optical internal lens ghosts along -sun_delta plus gentle sun-facing edge veiling glare.
            if (sun_align > 0.001) {
                let sun_lens = sun_dir_2d * min(sun_delta_len, 1.35);
                let g1_d = lens + sun_lens * 0.42;
                let g1 = exp(-min(dot(g1_d, g1_d) * 14.0, 20.0));
                let g2_len = length(lens + sun_lens * 0.78);
                let g2_ring = (g2_len - 0.14) / 0.048;
                let g2 = exp(-min(g2_ring * g2_ring, 20.0)) * 0.75
                    + exp(-min(g2_len * g2_len * 26.0, 20.0)) * 0.30;
                let g3_d = lens - sun_lens * 0.28;
                let g3 = exp(-min(dot(g3_d, g3_d) * 48.0, 20.0));
                let ghosts = vec3<f32>(0.10, 0.28, 0.22) * (g1 * 0.22)
                    + vec3<f32>(0.34, 0.22, 0.10) * (g2 * 0.18)
                    + vec3<f32>(0.22, 0.14, 0.30) * (g3 * 0.18);

                let sun_face = max(dot(lens_dir, sun_dir_2d), 0.0);
                let sun_veil = smoothstep(0.45, 0.99, rad) * sun_face * sun_face * sun_face;
                let sun_col = mix(vec3<f32>(1.0, 0.68, 0.36), vec3<f32>(1.0, 0.94, 0.82), sun_elev);
                ar_add += (ghosts + sun_col * (sun_veil * 0.26)) * sun_align;
            }

            // 3. Crisp thin specular glint along the eyepiece rim facing the sun/zenith.
            let zenith_dir = normalize(vec2<f32>(-0.28, -0.96));
            let rim_raw = mix(zenith_dir, sun_dir_2d, smoothstep(0.08, 0.65, sun_fwd) * sun_elev);
            let rim_len = length(rim_raw);
            let rim_light_dir = select(zenith_dir, rim_raw / max(rim_len, 1e-4), rim_len > 1e-3);
            let rim_align = max(dot(lens_dir, rim_light_dir), 0.0);
            let rim_a2 = rim_align * rim_align;
            let rim_pow = rim_a2 * rim_a2 * rim_a2 * rim_align;
            let rim_d = (rad - 0.955) / 0.024;
            let rim_band = exp(-min(rim_d * rim_d, 20.0));
            let rim_spec = rim_band * rim_pow * (0.20 + 0.80 * day_k + 0.65 * sun_align);
            let rim_col = mix(vec3<f32>(0.22, 0.42, 0.44), vec3<f32>(1.0, 0.93, 0.80), sun_align * 0.78);
            ar_add += rim_col * (rim_spec * 0.18);

            color += ar_add * glass_w;
        }
    }

    // Medical FX: blood-loss desaturation + subtle crimson edge pulse.
    let med = u.status_fx.y;
    if (med > 0.001) {
        let gray = vec3<f32>(dot(color, vec3<f32>(0.299, 0.587, 0.114)));
        color = mix(color, gray, med * 0.65);
        let edge = smoothstep(0.35, 0.95, length((in.uv - vec2<f32>(0.5)) * vec2<f32>(1.4, 1.0)));
        let pulse = 0.7 + 0.3 * sin(u.camera_world_y_time.z * 5.2);
        color = mix(color, vec3<f32>(0.45, 0.02, 0.02), edge * med * 0.45 * pulse);
    }

    // UAV Signal static & EW jamming bars (strictly last before tonemap).
    let uav = u.status_fx.z;
    if (uav > 0.001 && u.feed.x < 0.5) {
        let static_n = hash21(vec2<f32>(floor(in.pos.x * 0.5), floor(in.pos.y * 0.5)) + vec2<f32>(u.camera_world_y_time.z * 120.0, 7.0));
        let bar = step(0.92 - uav * 0.25, fract(in.uv.y * 6.0 + u.camera_world_y_time.z * 1.3));
        color = mix(color, vec3<f32>(static_n), clamp(uav * (0.28 + bar * 0.45), 0.0, 0.85));
    }

    // 6. Tone map before sensor grain. The HUD is drawn separately.
    if (optics == 0u && u.camera_offset_pad.w > 0.5) {
        // The map stays evenly lit. The camera has its own lens falloff below.
        let aerial = strategic_map || u.feed.x > 0.5;
        let grade_uv = select(in.uv, vec2<f32>(0.5), aerial);
        let fg_mode = select(0u, select(1u, 2u, raw_scene_a >= 5.0), !aerial && raw_scene_a >= 2.0);
        color = field_tonemap(max(color, vec3<f32>(0.0)), grade_uv, fg_mode);
    } else {
        color = clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    if (u.feed.x > 0.5) {
        color = feed_finish(color, in.uv, in.pos.xy);
    } else if (optics == 0u && !strategic_map) {
        if (u.blizzard.x > 0.002 || u.blizzard.y > 0.002) {
            color = apply_blizzard_face(
                color,
                in.pos.xy,
                dims,
                aspect,
                u.camera_world_y_time.w,
                u.camera_world_y_time.z,
                u.blizzard,
            );
        }
        if (u.weather_fx.x > 0.004) {
            color = apply_rain_face(
                color,
                in.pos.xy,
                dims,
                aspect,
                u.camera_world_y_time.w,
                u.camera_world_y_time.z,
                u.weather_fx.x,
                u.blizzard.z,
            );
        }
        if (u.combat_visor.x > 0.005) {
            color = apply_dirt_visor(
                color,
                in.pos.xy,
                dims,
                aspect,
                u.camera_world_y_time.w,
                u.combat_visor,
            );
        }
        // Close-range lightning strike electric overexposure flash & smooth eye recovery.
        if (u.weather_fx.w > 0.005) {
            let flash = clamp(u.weather_fx.w, 0.0, 1.0);
            let wash = vec3<f32>(0.76, 0.86, 1.0);
            color = mix(color, max(color, wash), flash * 0.36) + wash * (flash * flash * 0.24);
            color = clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));
        }
    }
    if (!strategic_map && u.feed.x < 0.5) {
        let glare_aspect = f32(dims.x) / max(1.0, f32(dims.y));
        let is_viewmodel = raw_scene_a >= 2.0;
        color = apply_flashlight_glare(
            color,
            in.uv,
            glare_aspect,
            is_viewmodel,
            optics,
            nvg_mask,
        );
        color = apply_tank_fire_fx(
            color,
            in.uv,
            glare_aspect,
            optics,
            nvg_mask,
        );
    }
    // Java medical colors and falloff operate in display space. Keep the
    // capillary pattern independent of lens filtering and camera motion.
    let low_hp = u.medical.x;
    let pain = u.medical.y;
    let tunnel = u.medical.z;
    if (any(u.medical > vec4<f32>(0.0)) || boost > 0.0 || nausea > 0.0) {
        color = sqrt(clamp(color,vec3<f32>(0.0),vec3<f32>(1.0)));
        if (pk > 0.01) {
            let grain = fract(sin(dot(in.pos.xy + vec2<f32>(37.0,17.0)*t_med,vec2<f32>(12.9898,78.233)))*43758.5453);
            color += vec3<f32>((grain-0.5)*0.025*pk*(1.0-0.85*morph)*tint_med);
        }
        let throb = 0.5+0.5*sin(t_med*(4.8+pain*4.5));
        if (pain > 0.04 && optics == 0u) {
            // Peripheral ache radial blur + subtle chromatic fringe when injured/fractured (Java s0_medical_fx parity).
            let dir_p = in.uv - vec2<f32>(0.5, 0.5);
            let edge_p = smoothstep(0.28, 0.92, rad_med) * pain * tint_med;
            let shift_p = dir_p * (0.0085 * edge_p * (0.75 + 0.25 * throb));
            let pr = sqrt(clamp(textureSampleLevel(scene_tex, linear_sampler, clamp(sample_uv + shift_p, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).r, 0.0, 1.0));
            let pb = sqrt(clamp(textureSampleLevel(scene_tex, linear_sampler, clamp(sample_uv - shift_p, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).b, 0.0, 1.0));
            color = mix(color, vec3<f32>(pr, color.g, pb), clamp(edge_p * 0.42, 0.0, 0.42));
        }
        color = mix(color,vec3<f32>(0.42,0.04,0.05),smoothstep(0.22,0.84,rad_med)*pain*(0.58+0.42*throb*throb)*0.46*tint_med);
        let gray = dot(color,vec3<f32>(0.299,0.587,0.114));
        color = mix(color,vec3<f32>(gray),min(0.76,(low_hp*0.52+pain*0.36)*tint_med));
        if (low_hp > 0.01 || pain > 0.04) {
            let size = vec2<i32>(textureDimensions(capillary_tex));
            let coord = clamp(vec2<i32>(in.uv * vec2<f32>(size)),vec2<i32>(0),size-vec2<i32>(1));
            let cap = textureLoad(capillary_tex, coord, 0);
            let pulse = 0.82 + 0.18 * sin(u.camera_world_y_time.z * (5.6 + max(low_hp, pain) * 6.0));
            let alpha = clamp((low_hp * 0.92 + pain * 0.54) * smoothstep(0.055,0.93,cap.a) * pulse * tint_med, 0.0, 0.95);
            let red = mix(vec3<f32>(0.46, 0.03, 0.04), vec3<f32>(0.78, 0.07, 0.08), cap.r);
            color = mix(color, red, alpha);
        }
        color = mix(color,vec3<f32>(0.24,0.34,0.12),smoothstep(0.24,0.78,rad_med)*nausea*0.42*tint_med);
        if (morph > 0.005) {
            color = mix(color,color*vec3<f32>(1.06,1.01,0.90)+vec3<f32>(0.024,0.015,0.003),morph*0.42*tint_med);
            color = mix(color,max(color,vec3<f32>(0.32,0.22,0.09))+vec3<f32>(0.06,0.04,0.012),
                smoothstep(0.30,0.86,rad_med)*morph*0.22*tint_med);
        }
        if (boost>0.01) {
            let s1 = max(0.0,sin(t_med*6.07));
            let s2 = max(0.0,sin(t_med*6.07-0.55));
            let beat = min(1.0,pow(s1,6.0)+0.55*pow(s2,8.0));
            let luma = dot(color,vec3<f32>(0.299,0.587,0.114));
            var steel = mix(color,vec3<f32>(luma),0.28*boost*tint_med);
            steel = mix(steel,steel*steel*(3.0-2.0*steel),0.32*boost*tint_med);
            let cool = steel*vec3<f32>(0.84,1.0,1.15)+vec3<f32>(0.0,0.028,0.052)*max(0.0,1.0-luma*1.15);
            color = mix(color,cool,boost*(0.82+0.14*beat)*tint_med);
            let edge = smoothstep(mix(0.45,0.32,boost*(0.55+0.45*beat)),mix(0.90,0.75,boost*(0.50+0.50*beat)),rad_med)*boost;
            color *= 1.0-edge*(0.34+0.20*beat);
            color = mix(color,vec3<f32>(0.05,0.16,0.24),edge*(0.28+0.20*beat)*tint_med);
        }
        let vig_rad = length((in.uv - vec2<f32>(0.5)) * vec2<f32>(1.18, 1.0));
        let vig = smoothstep(mix(0.64, 0.16, tunnel), mix(0.86, 0.50, tunnel), vig_rad);
        color *= 1.0 - vig * min(tunnel * 1.08, 0.97);
        color = clamp(color,vec3<f32>(0.0),vec3<f32>(1.0));
        color *= color;
    }
    return vec4<f32>(color, 1.0);
}
