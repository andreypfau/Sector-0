struct BloomUniforms {
    // xy = 1.0 / src_size, z = threshold, w = radius_scale
    params: vec4<f32>,
};

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var<uniform> u: BloomUniforms;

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

fn extract_sample(uv: vec2<f32>) -> vec3<f32> {
    let c = textureSampleLevel(src_tex, linear_sampler, uv, 0.0).rgb;
    let luma = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    let knee = 0.25;
    let soft = clamp(luma - u.params.z + knee, 0.0, 2.0 * knee);
    let contrib = max(luma - u.params.z, (soft * soft) / max(4.0 * knee, 1e-4));
    let scale = contrib / max(luma, 1e-4);
    return min(c * scale, vec3<f32>(16.0));
}

@fragment
fn fs_extract(in: VsOut) -> @location(0) vec4<f32> {
    // radius_scale > 1.5 enables single-pass 5-tap Kawase extract+blur for Medium preset.
    if (u.params.w > 1.5) {
        let hp = u.params.xy * u.params.w;
        var sum = extract_sample(in.uv) * 4.0;
        sum = sum + extract_sample(in.uv - hp);
        sum = sum + extract_sample(in.uv + hp);
        sum = sum + extract_sample(in.uv + vec2<f32>(hp.x, -hp.y));
        sum = sum + extract_sample(in.uv - vec2<f32>(hp.x, -hp.y));
        return vec4<f32>(sum * 0.125, 1.0);
    }
    return vec4<f32>(extract_sample(in.uv), 1.0);
}

@fragment
fn fs_down(in: VsOut) -> @location(0) vec4<f32> {
    let hp = u.params.xy * u.params.w;
    var sum = textureSampleLevel(src_tex, linear_sampler, in.uv, 0.0).rgb * 4.0;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv - hp, 0.0).rgb;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv + hp, 0.0).rgb;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(hp.x, -hp.y), 0.0).rgb;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv - vec2<f32>(hp.x, -hp.y), 0.0).rgb;
    return vec4<f32>(sum * 0.125, 1.0);
}

@fragment
fn fs_up(in: VsOut) -> @location(0) vec4<f32> {
    let hp = u.params.xy * u.params.w;
    var sum = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(-hp.x * 2.0, 0.0), 0.0).rgb;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(-hp.x, hp.y), 0.0).rgb * 2.0;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(0.0, hp.y * 2.0), 0.0).rgb;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(hp.x, hp.y), 0.0).rgb * 2.0;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(hp.x * 2.0, 0.0), 0.0).rgb;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(hp.x, -hp.y), 0.0).rgb * 2.0;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(0.0, -hp.y * 2.0), 0.0).rgb;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(-hp.x, -hp.y), 0.0).rgb * 2.0;
    return vec4<f32>(sum / 12.0, 1.0);
}
