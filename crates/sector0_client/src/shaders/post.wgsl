struct PostUniforms {
    // x = enabled (0/1), y = vignette_strength, z = haze_strength, w = time_sec
    params: vec4<f32>,
    // xyz = combat haze tint, w = concussion_strength
    tint: vec4<f32>,
};

@group(0) @binding(0) var screen_tex: texture_2d<f32>;
@group(0) @binding(1) var screen_sampler: sampler;
@group(0) @binding(2) var depth_tex: texture_depth_2d;
@group(0) @binding(3) var<uniform> u: PostUniforms;

struct FullscreenOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> FullscreenOut {
    let uv = vec2<f32>(f32((idx << 1u) & 2u), f32(idx & 2u));
    var out: FullscreenOut;
    out.pos = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn fs_main(in: FullscreenOut) -> @location(0) vec4<f32> {
    let base = textureSample(screen_tex, screen_sampler, in.uv);
    if (u.params.x < 0.5) {
        return base;
    }

    let dims = vec2<f32>(textureDimensions(depth_tex));
    let px = clamp(vec2<i32>(in.uv * dims), vec2<i32>(0), vec2<i32>(dims) - vec2<i32>(1));
    // mcrs uses reverse-Z depth: 1.0 at near plane, 0.0 at far/sky.
    let rev_depth = textureLoad(depth_tex, px, 0);
    let is_world = select(0.0, 1.0, rev_depth > 0.00001);
    let dist_factor = clamp(1.0 - pow(clamp(rev_depth, 0.0, 1.0), 0.12), 0.0, 1.0) * is_world;

    var color = base.rgb;

    // Subtle combat aerial haze driven by live reverse-Z depth buffer.
    color = mix(color, u.tint.rgb, dist_factor * u.params.z);

    // Optional concussion chromatic offset when concussion_strength > 0.
    let conc = u.tint.w;
    if (conc > 0.001) {
        let dir = in.uv - vec2<f32>(0.5, 0.5);
        let r = textureSample(screen_tex, screen_sampler, in.uv + dir * (0.012 * conc)).r;
        let b = textureSample(screen_tex, screen_sampler, in.uv - dir * (0.012 * conc)).b;
        color = mix(color, vec3<f32>(r, color.g, b), clamp(conc, 0.0, 1.0));
    }

    // Filmic contrast + tactical vignette.
    let centered = (in.uv - vec2<f32>(0.5, 0.5)) * vec2<f32>(1.6, 1.0);
    let vig = 1.0 - dot(centered, centered) * u.params.y;
    color *= clamp(vig, 0.45, 1.0);
    color = color * (2.51 * color + 0.03) / (color * (2.43 * color + 0.59) + 0.14);

    return vec4<f32>(clamp(color, vec3<f32>(0.0), vec3<f32>(1.0)), base.a);
}
