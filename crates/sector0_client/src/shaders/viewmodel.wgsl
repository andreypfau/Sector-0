// Sector-0 1P Viewmodel shader: renders 48-bone skinned .geo.json weapons, attachments,
// continuous 3-ring tactical arms, and 2-quad pixel-art muzzle flash with isolated reverse-Z depth.

struct ViewmodelUniforms {
    clip_from_model: mat4x4<f32>,
    view_from_model: mat4x4<f32>,
    sun_dir_light: vec4<f32>, // xyz = sun_dir_view * (1.0 + sun_spec_weight), w = sky_light_01
    tint_emissive: vec4<f32>, // rgb = tint, w = emissive_boost
    flags: vec4<f32>,         // x = use_bones (>0.5) or arm tag (<-0.5), y = mode/flash, z = flash_alpha/part, w = field lighting
    lens: vec4<f32>,          // center and clear aperture in physical pixels
    muzzle_light: vec4<f32>,  // xyz = view-space muzzle position, w = flash light strength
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
    @location(3) view_pos: vec3<f32>,
}

@group(0) @binding(0) var<uniform> u: ViewmodelUniforms;
@group(0) @binding(1) var<storage, read> bones: array<mat4x4<f32>, 48>;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

fn safe_normalize(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let len_sq = dot(v, v);
    if (len_sq > 1e-10) {
        return v * inverseSqrt(len_sq);
    }
    return fallback;
}

fn safe_pow(x: f32, p: f32) -> f32 {
    return select(0.0, pow(max(x, 1e-4), p), x > 1e-4);
}

fn compute_muzzle_glint(
    base_col: vec3<f32>,
    n: vec3<f32>,
    view_dir: vec3<f32>,
    view_pos: vec3<f32>,
    f0: vec3<f32>,
    fresnel_base: f32,
    ndv: f32,
    steel: f32,
    is_arm: bool,
) -> vec3<f32> {
    if (u.muzzle_light.w <= 0.005) {
        return vec3<f32>(0.0);
    }
    let to_muzzle = u.muzzle_light.xyz - view_pos;
    let dist_m = length(to_muzzle);
    let mdir = safe_normalize(to_muzzle, vec3<f32>(0.0, 0.0, -1.0));
    let atten = 1.0 / (1.0 + dist_m * dist_m * 4.8 + dist_m * 1.10);
    let raw_ndm = dot(n, mdir);
    let ndm_diff = clamp((raw_ndm + 0.32) / 1.32, 0.0, 1.0);
    let flash_power = atten * u.muzzle_light.w;
    let flash_diff = base_col * vec3<f32>(1.40, 0.70, 0.20) * (0.16 + 0.84 * ndm_diff) * flash_power * 1.65;

    let h_muz = safe_normalize(mdir + view_dir, n);
    let ndh_muz = clamp(dot(n, h_muz), 0.0, 1.0);
    let m_grazing = 0.28 + 0.72 * smoothstep(-0.15, 0.35, raw_ndm);
    let m_fresnel = f0 + (vec3<f32>(1.0) - f0) * safe_pow(1.0 - ndv, 3.0);
    let broad_m = safe_pow(ndh_muz, select(mix(8.0, 10.0, steel), 7.0, is_arm))
        * select(mix(0.18, 1.05, steel), 0.06, is_arm);
    let tight_m = safe_pow(ndh_muz, 28.0) * select(steel * 1.15, 0.0, is_arm);
    let flash_spec = m_fresnel * (broad_m + tight_m) * m_grazing * vec3<f32>(1.85, 0.88, 0.26) * flash_power;
    let flash_rim = m_fresnel * fresnel_base * select(mix(0.06, 0.42, steel), 0.04, is_arm)
        * vec3<f32>(1.55, 0.72, 0.18) * flash_power * m_grazing;
    return flash_diff + flash_spec + flash_rim;
}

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
    out.view_pos = (u.view_from_model * vec4<f32>(local_pos, 1.0)).xyz;
    out.view_normal = safe_normalize((u.view_from_model * vec4<f32>(local_n, 0.0)).xyz, vec3<f32>(0.0, 0.0, 1.0));
    return out;
}

@fragment
fn fs_main(in: VsOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4<f32> {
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

    if (texel.a < 0.47) {
        discard;
    }
    let n_raw = safe_normalize(in.view_normal, vec3<f32>(0.0, 0.0, 1.0));
    let n = select(-n_raw, n_raw, front_facing);
    let sun_raw = u.sun_dir_light.xyz;
    let sun_len = length(sun_raw);
    let sun_dir = safe_normalize(sun_raw, vec3<f32>(0.34915, 0.84793, 0.39903));
    let sun_spec_weight = clamp(sun_len - 1.0, 0.0, 1.0);
    if (u.flags.y < -1.5) {
        // Direct solid snap preview (no hologram scanlines): clean lit mesh with subtle mount rim.
        let albedo_snap = pow(max(texel.rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
        let ndl_snap = max(dot(n, sun_dir), 0.0);
        let rim = safe_pow(clamp(1.0 - abs(n.z), 0.0, 1.0), 2.2);
        let lit_snap = mix(albedo_snap, u.tint_emissive.rgb, 0.28 + 0.35 * rim) * (0.62 + 0.42 * ndl_snap);
        return vec4<f32>(lit_snap, 4.0);
    }
    let albedo = pow(max(texel.rgb, vec3<f32>(0.0)), vec3<f32>(2.2)) * u.tint_emissive.rgb;
    let ndl = max(dot(n, sun_dir), 0.0);
    // The non-flash draw uses flags.z for one highlighted part (one-based).
    if (u.flags.y >= 0.0 && u.flags.z > 0.5 && in.bone + 1u == u32(max(u.flags.z, 0.0))) {
        return vec4<f32>(mix(albedo, vec3<f32>(0.95, 0.53, 0.10), 0.65) * (0.72 + 0.38 * ndl), 4.0);
    }

    let hemi = 0.50 + 0.50 * n.y;
    let sky_l = clamp(u.sun_dir_light.w, 0.14, 1.0);
    let is_arm = u.flags.x < -0.5;
    let is_persp = (in.view_pos.z < -0.01) && (u.flags.w >= 0.0) && (u.flags.w < 1.5);
    let view_dir = select(
        vec3<f32>(0.0, 0.0, 1.0),
        safe_normalize(-in.view_pos, vec3<f32>(0.0, 0.0, 1.0)),
        is_persp,
    );
    let ndv = clamp(dot(n, view_dir), 0.0, 1.0);
    let fresnel_base = safe_pow(1.0 - ndv, 4.0);

    // Dark-gunmetal / machined-steel heuristic from raw sRGB texel: cool low-saturation tones read as
    // blued/parkerized steel, while warm skin/wood/tan/olive polymer and tagged arms stay matte/satin.
    let c_max = max(texel.r, max(texel.g, texel.b));
    let c_min = min(texel.r, min(texel.g, texel.b));
    let sat = (c_max - c_min) / max(c_max, 0.001);
    let srgb_luma = dot(texel.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let low_sat = 1.0 - smoothstep(0.10, 0.28, sat);
    let cool_neutral = 1.0 - smoothstep(0.03, 0.11, texel.r - texel.b);
    let dark_gunmetal = smoothstep(0.04, 0.13, srgb_luma)
        * (1.0 - smoothstep(0.38, 0.65, srgb_luma))
        * low_sat
        * cool_neutral;
    let bright_steel = (1.0 - smoothstep(0.04, 0.13, sat))
        * smoothstep(0.34, 0.56, srgb_luma)
        * (1.0 - smoothstep(0.84, 0.96, srgb_luma));
    let steel = select(clamp(max(dark_gunmetal, bright_steel * 0.92), 0.0, 1.0), 0.0, is_arm);

    // Subtle cavity contrast: deepen downward ledges and painted grooves while keeping crests crisp.
    let recess = (1.0 - smoothstep(0.03, 0.22, srgb_luma)) * (1.0 - 0.5 * hemi);
    let under_occ = clamp(-n.y, 0.0, 1.0) * 0.14;
    let cavity = select(1.0 - under_occ - recess * 0.14, 1.0, is_arm);

    let h_sun = safe_normalize(sun_dir + view_dir, n);
    let ndh_sun = clamp(dot(n, h_sun), 0.0, 1.0);
    let sun_vis = smoothstep(0.0, 0.18, ndl);
    let broad_sun = safe_pow(ndh_sun, select(mix(9.0, 14.0, steel), 8.0, is_arm))
        * select(mix(0.048, 0.34, steel), 0.010, is_arm);
    let tight_sun = safe_pow(ndh_sun, 48.0) * select(steel * 0.42, 0.0, is_arm);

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
        let shaded = (base * diffuse * cavity + dark * fill * u.tint_emissive.rgb) * sky;

        let f0_steel = mix(vec3<f32>(0.16, 0.18, 0.21), base * 1.45 + vec3<f32>(0.05), 0.50);
        let f0 = select(mix(vec3<f32>(0.04), f0_steel, steel), vec3<f32>(0.02), is_arm);
        let fresnel = f0 + (vec3<f32>(1.0) - f0) * fresnel_base;
        let sun_spec_col = vec3<f32>(1.06, 1.00, 0.90) * sun_spec_weight * (0.15 + 0.85 * day);
        let direct_spec = fresnel * (broad_sun + tight_sun) * sun_vis * sun_spec_col;
        let sky_hemi_w = 0.32 + 0.68 * hemi;
        let rim_tint = mix(u.tint_emissive.rgb, vec3<f32>(0.86, 0.93, 1.04), sun_spec_weight * 0.72);
        let rim_gain = select(mix(0.024, 0.16, steel), 0.005, is_arm);
        let grazing_rim = fresnel * fresnel_base * rim_gain * sky_hemi_w * rim_tint * sky * (0.28 + 0.72 * sun_spec_weight);

        let flash_lit = compute_muzzle_glint(base, n, view_dir, in.view_pos, f0, fresnel_base, ndv, steel, is_arm);
        let vm_alpha = select(4.0, 6.0, u.flags.w > 1.5);
        return vec4<f32>(shaded + direct_spec + grazing_rim + flash_lit + base * u.tint_emissive.w, vm_alpha);
    }

    // Retain the original forward and sensor response with gunmetal specular & point-light muzzle glint.
    let f0_steel = mix(vec3<f32>(0.16, 0.18, 0.21), albedo * 1.45 + vec3<f32>(0.05), 0.50);
    let f0 = select(mix(vec3<f32>(0.04), f0_steel, steel), vec3<f32>(0.02), is_arm);
    let fresnel = f0 + (vec3<f32>(1.0) - f0) * fresnel_base;
    let direct_spec = fresnel * (broad_sun + tight_sun) * sun_vis * sky_l * sun_spec_weight * vec3<f32>(1.04, 0.98, 0.90);
    let grazing_rim = fresnel * fresnel_base * select(mix(0.024, 0.14, steel), 0.005, is_arm)
        * (0.35 + 0.65 * hemi) * sky_l * (0.30 + 0.70 * sun_spec_weight);
    let lit = albedo * (sky_l * (0.28 * hemi + 0.78 * ndl) * cavity + 0.04) + direct_spec + grazing_rim;
    let flash_lit = compute_muzzle_glint(albedo, n, view_dir, in.view_pos, f0, fresnel_base, ndv, steel, is_arm);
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
