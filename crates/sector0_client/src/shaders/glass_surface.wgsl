struct GlassUniforms {
    clip_from_relative: mat4x4<f32>,
    camera_offset_day: vec4<f32>, // xyz = cam_off, w = day_factor
    sun_dir_rain: vec4<f32>,      // xyz = sun_dir, w = rain_level
    sky_color: vec4<f32>,         // rgb = linear sky tint, w = optics_code
};

@group(0) @binding(0) var<uniform> u: GlassUniforms;

struct VsIn {
    @location(0) pos_rel: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color_alpha: vec4<f32>, // linear rgb, base alpha
    @location(4) light_kind: vec4<f32>,  // x = sky_01, y = block_01, z = kind (0=clear, 1=stained, 2=tinted, 3=ice), w = pane_flag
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

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let view_dir = normalize(u.camera_offset_day.xyz - in.rel_pos);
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
    let sky_l = clamp(in.light_kind.x, 0.0, 1.0);
    let blk_l = clamp(in.light_kind.y, 0.0, 1.0);
    let day = clamp(u.camera_offset_day.w, 0.0, 1.0);
    let rain = clamp(u.sun_dir_rain.w, 0.0, 1.0);

    let sky_lit = pow(sky_l, 1.35) * mix(0.20, 1.10, day);
    let blk_lit = pow(blk_l, 1.7) * 0.95;
    let local_light = vec3<f32>(0.04)
        + u.sky_color.rgb * sky_lit * 0.95
        + vec3<f32>(1.12, 0.84, 0.52) * blk_lit;

    let sun_dir = normalize(u.sun_dir_rain.xyz);
    let half_v = normalize(sun_dir + view_dir);
    let spec = pow(max(abs(dot(n, half_v)), 0.0), 48.0) * day * sky_l * (1.0 - 0.75 * rain) * 0.65;

    var tint = in.color_alpha.rgb;
    var alpha = in.color_alpha.a;
    if (kind == 0u) {
        // Clear Minecraft glass: crisp pale border + diagonal corner streaks + subtle sky-reflective sheet.
        if (on_border) {
            alpha = 0.76;
            tint = mix(tint, vec3<f32>(0.78, 0.88, 0.94), 0.7);
        } else if (pixel_streak > 0.5) {
            alpha = 0.62;
            tint = vec3<f32>(0.90, 0.96, 1.0);
        } else if (inner_rim) {
            alpha = 0.24 + 0.28 * fresnel;
        } else {
            alpha = 0.14 + 0.34 * fresnel;
        }
    } else if (kind == 1u) {
        // Stained glass: vivid translucent dye sheet with darker framed edge and crisp streak.
        if (on_border) {
            alpha = min(alpha + 0.26, 0.88);
            tint = tint * 0.82;
        } else if (pixel_streak > 0.5) {
            alpha = min(alpha + 0.18, 0.82);
            tint = mix(tint, vec3<f32>(0.95, 0.97, 1.0), 0.45);
        } else {
            alpha = clamp(alpha + 0.22 * fresnel, 0.28, 0.78);
        }
    } else if (kind == 2u) {
        // Tinted glass: dark smoky crystal with sharp violet-charcoal edge.
        if (on_border) {
            alpha = 0.84;
        } else if (pixel_streak > 0.5) {
            alpha = 0.66;
            tint = mix(tint, vec3<f32>(0.36, 0.32, 0.40), 0.5);
        } else {
            alpha = 0.52 + 0.24 * fresnel;
        }
    } else {
        // Ice: frosted pixel crystal.
        let ice_grain = select(0.0, 0.12, ((px.x + px.y * 3) % 7) == 0);
        alpha = clamp(alpha + 0.18 * fresnel + ice_grain + select(0.0, 0.15, on_border), 0.48, 0.88);
        tint = tint + vec3<f32>(0.08, 0.11, 0.14) * pixel_streak;
    }

    let refl = u.sky_color.rgb * (0.28 + 0.72 * day) * sky_l * (0.16 + 0.58 * fresnel);
    var color = tint * local_light + refl + vec3<f32>(1.0, 0.97, 0.90) * spec;

    // In FLIR optics, glass reads as cool/opaque thermal reflector matching real thermal cameras.
    if (u.sky_color.w > 0.5 && u.sky_color.w < 2.5) {
        color = vec3<f32>(0.16, 0.18, 0.20);
        alpha = max(alpha, 0.58);
    }

    return vec4<f32>(color, clamp(alpha, 0.08, 0.94));
}
