struct WaterUniforms {
    clip_from_relative: mat4x4<f32>,
    relative_from_clip: mat4x4<f32>,
    camera_offset_time: vec4<f32>, // xyz = camera_offset, w = time_sec
    sun_dir_day: vec4<f32>,        // xyz = sun_dir, w = day_factor
    sky_color: vec4<f32>,          // rgb = sky reflection tint, w = rain_level
    viewport: vec4<f32>,           // xy = viewport size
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

    let view_dir = normalize(u.camera_offset_time.xyz - in.pos_rel);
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
    let color = mix(deep_tint, sky_refl, fresnel) * mix(0.22, 1.0, in.exposure) + vec3<f32>(1.1, 1.0, 0.85) * glint;

    return vec4<f32>(color, max(shallow_alpha, fresnel * 0.85));
}
