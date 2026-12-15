// Sector-0 1P Viewmodel shader: renders 48-bone skinned .geo.json weapons, attachments,
// continuous 3-ring tactical arms, and 2-quad pixel-art muzzle flash with isolated reverse-Z depth.

struct ViewmodelUniforms {
    clip_from_model: mat4x4<f32>,
    normal_from_model: mat4x4<f32>,
    sun_dir_light: vec4<f32>, // xyz = sun_dir_view, w = sky_light_01
    tint_emissive: vec4<f32>, // rgb = tint, w = emissive_boost
    flags: vec4<f32>,         // x = use_bones, y = is_flash, z = flash_alpha, w = field lighting
    lens: vec4<f32>,          // center and clear aperture in physical pixels
    muzzle_light: vec4<f32>,  // xyz = view-space dir to muzzle flash, w = flash light strength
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
    @location(2) @interpolate(flat) bone: u32,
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
    out.bone = v.bone_idx;
    out.view_normal = normalize((u.normal_from_model * vec4<f32>(local_n, 0.0)).xyz);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let texel = textureSample(tex, samp, in.uv);
    // Workbench uses the signed one-based bone index to isolate a miniature
    // or to hide the same submesh on the central model.
    if (u.flags.y < -0.5) {
        let part = f32(in.bone + 1u);
        if ((u.flags.z < 0.0 && part == -u.flags.z) || (u.flags.z > 0.0 && part != u.flags.z)) {
            discard;
        }
    } else if (u.lens.z > 0.0
        && distance(in.clip_pos.xy, u.lens.xy) < u.lens.z
        && in.clip_pos.z > u.lens.w) {
        discard;
    }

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
    if (u.flags.y < -1.5) {
        // Direct solid snap preview (no hologram scanlines): clean lit mesh with subtle mount rim.
        let albedo_snap = pow(max(texel.rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
        let n_snap = normalize(in.view_normal);
        let ndl_snap = max(dot(n_snap, normalize(u.sun_dir_light.xyz)), 0.0);
        let rim = pow(clamp(1.0 - abs(n_snap.z), 0.0, 1.0), 2.2);
        let lit_snap = mix(albedo_snap, u.tint_emissive.rgb, 0.28 + 0.35 * rim) * (0.62 + 0.42 * ndl_snap);
        return vec4<f32>(lit_snap, 4.0);
    }
    let albedo = pow(max(texel.rgb, vec3<f32>(0.0)), vec3<f32>(2.2)) * u.tint_emissive.rgb;
    let n = normalize(in.view_normal);
    let sun_dir = normalize(u.sun_dir_light.xyz);
    let ndl = max(dot(n, sun_dir), 0.0);
    // The non-flash draw uses flags.z for one highlighted part (one-based).
    if (u.flags.y >= 0.0 && u.flags.z > 0.5 && in.bone + 1u == u32(max(u.flags.z,0.0))) {
        return vec4<f32>(mix(albedo, vec3<f32>(0.95, 0.53, 0.10), 0.65) * (0.72 + 0.38 * ndl), 4.0);
    }
    let hemi = 0.50 + 0.50 * n.y;
    let sky_l = clamp(u.sun_dir_light.w, 0.14, 1.0);

    if (u.flags.w > 0.5) {
        // The atlas uses unorm, so decode the linear toe of sRGB as well.
        // Preserve the difference between black texels and adjacent dark paint.
        let base = select(pow((texel.rgb + 0.055) / 1.055, vec3<f32>(2.4)),
            texel.rgb / 12.92, texel.rgb <= vec3<f32>(0.04045)) * u.tint_emissive.rgb;
        let day = smoothstep(0.0, 0.82, u.sun_dir_light.w);
        let sky = mix(vec3<f32>(0.045, 0.060, 0.095), vec3<f32>(0.96, 0.95, 0.91), day);
        let bounce = mix(vec3<f32>(0.48, 0.46, 0.43), vec3<f32>(0.82, 0.85, 0.82), hemi);
        let diffuse = bounce + vec3<f32>(0.50, 0.48, 0.44) * ndl * (0.22 + 0.78 * day);
        let edge = 1.0 - clamp(abs(n.z), 0.0, 1.0);
        let luma = dot(base, vec3<f32>(0.2126, 0.7152, 0.0722));
        let dark = 1.0 - smoothstep(0.025, 0.17, luma);
        let fill = vec3<f32>(0.99, 1.0, 0.95) * (0.0025 + 0.005 * hemi + 0.004 * edge * edge);
        // The soft fill on dark texels is bounced local light too. Leaving it
        // untinted made hands and objects stay blue in a torch-lit room.
        let shaded = (base * diffuse + dark * fill * u.tint_emissive.rgb) * sky;
        var flash_lit = vec3<f32>(0.0);
        if (u.muzzle_light.w > 0.005) {
            let mdir = normalize(u.muzzle_light.xyz);
            let ndm = max(dot(n, mdir), 0.0) * 0.72 + 0.28;
            flash_lit = base * vec3<f32>(1.18, 0.72, 0.28) * ndm * u.muzzle_light.w * 0.92;
        }
        let vm_alpha = select(4.0, 6.0, u.flags.w > 1.5);
        return vec4<f32>(shaded + flash_lit + base * u.tint_emissive.w, vm_alpha);
    }

    // Retain the original forward and sensor response.
    let rim = pow(clamp(1.0 - abs(n.z), 0.0, 1.0), 3.2) * 0.055 * sky_l * mix(albedo, vec3<f32>(0.18), 0.22);
    let lit = albedo * (sky_l * (0.28 * hemi + 0.78 * ndl) + 0.04) + rim;
    var flash_lit = vec3<f32>(0.0);
    if (u.muzzle_light.w > 0.005) {
        let mdir = normalize(u.muzzle_light.xyz);
        let ndm = max(dot(n, mdir), 0.0) * 0.72 + 0.28;
        flash_lit = albedo * vec3<f32>(1.15, 0.70, 0.28) * ndm * u.muzzle_light.w * 0.78;
    }
    let emissive = albedo * u.tint_emissive.w;
    let vm_alpha = select(4.0, 6.0, u.flags.w > 1.5);
    // Tag alpha = 4.0 (field) or 6.0 (UI radio/bench) in HDR target so post_final matches world exposure on field items.
    return vec4<f32>(lit + flash_lit + emissive, vm_alpha);
}

@vertex
fn vs_glass(@builtin(vertex_index) index:u32) -> @builtin(position) vec4<f32> {
    let p=array<vec2<f32>,3>(vec2<f32>(-1.,-1.),vec2<f32>(3.,-1.),vec2<f32>(-1.,3.));
    return vec4<f32>(p[index],0.,1.);
}

@fragment
fn fs_glass(@builtin(position) pos:vec4<f32>) -> @location(0) vec4<f32> {
    let p=(pos.xy-u.lens.xy)/u.lens.z;
    // Dim in display space, then convert the transmission to linear light.
    var transmission=pow(1.-u.lens.w,2.2);
    var color=vec3<f32>(0.);
    let panel_height=-u.flags.w;
    if (u.lens.z > 0.0 && all(p>=vec2<f32>(0.)) && p.x<64. && p.y<panel_height) {
        transmission*=0.616;
        color=vec3<f32>(0.002,0.004,0.006);
        if (p.x>=8. && p.x<56. && p.y>=20. && (p.y-20.)%53.<48. && p.y<panel_height-8.) {
            transmission*=0.60;
            color=vec3<f32>(0.005,0.009,0.013);
        }
    }
    return vec4<f32>(color,1.-transmission);
}
