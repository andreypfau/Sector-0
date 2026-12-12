// Sector-0 1P Viewmodel shader: renders pixel-art .geo.json weapons, attachments, and 2-bone IK hands
// into Sector0HdrTarget (linear HDR) or ViewTarget (OFF fallback) with isolated reverse-Z depth.

struct ViewmodelUniforms {
    clip_from_model: mat4x4<f32>,
    normal_from_model: mat4x4<f32>,
    sun_dir_light: vec4<f32>, // xyz = sun_dir_view, w = sky_light_01
    tint_emissive: vec4<f32>, // rgb = tint, w = emissive_boost (HDR muzzle flash / tritium)
    bolt_anim: vec4<f32>,     // x = bolt_bone_idx (<0 disabled), y = bolt_kick_m (+Z rear), zw = 0
}

struct GeoVertexIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) bone_idx: u32,
    @location(4) deco_bit: i32,
    @location(5) heat: f32,
}

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) view_normal: vec3<f32>,
}

@group(0) @binding(0) var<uniform> u: ViewmodelUniforms;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

@vertex
fn vs_main(v: GeoVertexIn) -> VsOut {
    var out: VsOut;
    var local_pos = v.pos;
    if (u.bolt_anim.x >= 0.0 && abs(f32(v.bone_idx) - u.bolt_anim.x) < 0.25) {
        local_pos.z += u.bolt_anim.y;
    }
    out.clip_pos = u.clip_from_model * vec4<f32>(local_pos, 1.0);
    out.uv = v.uv;
    out.view_normal = normalize((u.normal_from_model * vec4<f32>(v.normal, 0.0)).xyz);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let texel = textureSample(tex, samp, in.uv);
    if (texel.a < 0.5) {
        discard;
    }
    let albedo = pow(max(texel.rgb, vec3<f32>(0.0)), vec3<f32>(2.2)) * u.tint_emissive.rgb;
    let n = normalize(in.view_normal);
    let sun_dir = normalize(u.sun_dir_light.xyz);
    let ndl = max(dot(n, sun_dir), 0.0);
    let hemi = 0.55 + 0.45 * n.y;
    let sky_l = clamp(u.sun_dir_light.w, 0.12, 1.0);

    // Subtle crisp metallic specular rim on weapon steel edges.
    let rim = pow(clamp(1.0 - abs(n.z), 0.0, 1.0), 3.0) * 0.12 * sky_l;
    let lit = albedo * (sky_l * (0.34 * hemi + 0.72 * ndl) + 0.08) + vec3<f32>(rim);
    let emissive = albedo * u.tint_emissive.w;
    // Tag alpha = 4.0 in unclamped Rgba16Float HDR target so post_final skips world fog/godrays/refraction on 1P viewmodel.
    return vec4<f32>(lit + emissive, 4.0);
}
