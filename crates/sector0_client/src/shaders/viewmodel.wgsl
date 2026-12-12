// Sector-0 1P Viewmodel shader: renders 48-bone skinned .geo.json weapons, attachments,
// continuous 3-ring tactical arms, and 2-quad pixel-art muzzle flash with isolated reverse-Z depth.

struct ViewmodelUniforms {
    clip_from_model: mat4x4<f32>,
    normal_from_model: mat4x4<f32>,
    sun_dir_light: vec4<f32>, // xyz = sun_dir_view, w = sky_light_01
    tint_emissive: vec4<f32>, // rgb = tint, w = emissive_boost
    flags: vec4<f32>,         // x = use_bones (>0.5), y = is_flash (>0.5), z = flash_alpha, w = 0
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
@group(0) @binding(1) var<storage, read> bones: array<mat4x4<f32>, 48>;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

@vertex
fn vs_main(v: GeoVertexIn) -> VsOut {
    var out: VsOut;
    var local_pos = v.pos;
    var local_n = v.normal;
    if (u.flags.x > 0.5) {
        let bm = bones[min(v.bone_idx, 47u)];
        local_pos = (bm * vec4<f32>(v.pos, 1.0)).xyz;
        local_n = (bm * vec4<f32>(v.normal, 0.0)).xyz;
    }
    out.clip_pos = u.clip_from_model * vec4<f32>(local_pos, 1.0);
    out.uv = v.uv;
    out.view_normal = normalize((u.normal_from_model * vec4<f32>(local_n, 0.0)).xyz);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let texel = textureSample(tex, samp, in.uv);

    if (u.flags.y > 0.5) {
        // Additive pixel-art muzzle flash quad from muzzle_flash_pixel_atlas.png.
        let a = texel.a * u.flags.z;
        if (a < 0.03) {
            discard;
        }
        let flash_lin = pow(max(texel.rgb, vec3<f32>(0.0)), vec3<f32>(2.2)) * u.tint_emissive.rgb * u.tint_emissive.w;
        return vec4<f32>(flash_lin, clamp(a, 0.0, 1.0));
    }

    if (texel.a < 0.5) {
        discard;
    }
    let albedo = pow(max(texel.rgb, vec3<f32>(0.0)), vec3<f32>(2.2)) * u.tint_emissive.rgb;
    let n = normalize(in.view_normal);
    let sun_dir = normalize(u.sun_dir_light.xyz);
    let ndl = max(dot(n, sun_dir), 0.0);
    let hemi = 0.50 + 0.50 * n.y;
    let sky_l = clamp(u.sun_dir_light.w, 0.14, 1.0);

    // Subtle metallic rim tinted by albedo so dark gunmetal/polymer stays rich dark charcoal (never washed-out grey).
    let rim = pow(clamp(1.0 - abs(n.z), 0.0, 1.0), 3.2) * 0.055 * sky_l * mix(albedo, vec3<f32>(0.18), 0.22);
    let lit = albedo * (sky_l * (0.28 * hemi + 0.78 * ndl) + 0.04) + rim;
    let emissive = albedo * u.tint_emissive.w;
    // Tag alpha = 4.0 in unclamped Rgba16Float HDR target so post_final skips world fog/godrays/refraction on 1P viewmodel.
    return vec4<f32>(lit + emissive, 4.0);
}
