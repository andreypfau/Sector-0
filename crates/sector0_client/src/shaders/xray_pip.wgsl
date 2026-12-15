// Sector-0 3D X-Ray Hitcam & Own-Tank Module Status Hologram offscreen PiP shader.

struct XRayUniforms {
    view_proj: mat4x4<f32>,
    view: mat4x4<f32>,
    tint_hull: vec4<f32>,   // rgb = hull Fresnel rim color, a = base interior alpha
    tint_turret: vec4<f32>, // rgb = turret Fresnel rim color, a = fresnel boost
    turret_bone_range: vec4<u32>, // x..z legacy, w = is_hitcam
    turret_mask: vec4<u32>,       // 128-bit mask covering the full turret bone subtree
};

fn is_turret_bone(bone_idx: u32) -> bool {
    if (bone_idx < 128u) {
        let word = u.turret_mask[bone_idx >> 5u];
        if (((word >> (bone_idx & 31u)) & 1u) != 0u) {
            return true;
        }
    }
    return bone_idx == u.turret_bone_range.x
        || bone_idx == u.turret_bone_range.y
        || bone_idx == u.turret_bone_range.z;
}

@group(0) @binding(0) var<uniform> u: XRayUniforms;
@group(0) @binding(1) var<storage, read> bones: array<mat4x4<f32>>;

// ---------- Pass A: Translucent Fresnel Exterior .geo.json Armor Shell ----------

struct ShellVert {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) bone_idx: u32,
    @location(4) deco_bit: i32,
    @location(5) heat: f32,
};

struct ShellVsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) view_normal: vec3<f32>,
    @location(1) view_pos: vec3<f32>,
    @location(2) @interpolate(flat) is_turret: f32,
};

@vertex
fn vs_shell(v: ShellVert) -> ShellVsOut {
    let max_idx = max(arrayLength(&bones), 1u) - 1u;
    let b = bones[min(v.bone_idx, max_idx)];
    let local_p = (b * vec4<f32>(v.pos, 1.0)).xyz;
    let raw_n = (b * vec4<f32>(v.normal, 0.0)).xyz;
    let local_n = select(vec3<f32>(0.0, 1.0, 0.0), normalize(raw_n), dot(raw_n, raw_n) > 1e-8);
    let vp = (u.view * vec4<f32>(local_p, 1.0)).xyz;
    let raw_vn = (u.view * vec4<f32>(local_n, 0.0)).xyz;
    let vn = select(vec3<f32>(0.0, 1.0, 0.0), normalize(raw_vn), dot(raw_vn, raw_vn) > 1e-8);

    let is_t = select(0.0, 1.0, is_turret_bone(v.bone_idx));

    var out: ShellVsOut;
    out.clip_pos = u.view_proj * vec4<f32>(local_p, 1.0);
    out.view_normal = vn;
    out.view_pos = vp;
    out.is_turret = is_t;
    return out;
}

@fragment
fn fs_shell(in: ShellVsOut) -> @location(0) vec4<f32> {
    let n = normalize(in.view_normal);
    let view_dir = normalize(-in.view_pos);
    let ndotv = abs(dot(n, view_dir));
    let fresnel = pow(clamp(1.0 - ndotv, 0.0, 1.0), 1.75);
    let key = max(dot(n, normalize(vec3<f32>(0.45, 0.80, 0.35))), 0.0);

    let base_rgb = mix(u.tint_hull.rgb, u.tint_turret.rgb, in.is_turret);
    if (u.turret_bone_range.w != 0u) {
        // Hitcam: clearly readable translucent armor silhouette while damaged modules and shell paths pop inside.
        let rim_col = base_rgb * (0.58 + 0.45 * key + fresnel * u.tint_turret.a);
        let alpha = clamp(u.tint_hull.a + fresnel * 0.24, 0.18, 0.44);
        return vec4<f32>(rim_col, alpha);
    }
    // Own-tank Variant 3: rich dark smoked-olive fill under crisp thin light-olive contours.
    let rim_col = base_rgb * (0.44 + 0.42 * key + fresnel * u.tint_turret.a);
    let alpha = clamp(u.tint_hull.a + fresnel * 0.22, 0.48, 0.78);
    return vec4<f32>(rim_col, alpha);
}

// ---------- Pass A2: Crisp Thin Light-Olive Contour Wireframe on Live .geo.json Bones ----------

struct WireVsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) @interpolate(flat) is_turret: f32,
};

@vertex
fn vs_shell_wire(v: ShellVert) -> WireVsOut {
    let max_idx = max(arrayLength(&bones), 1u) - 1u;
    let b = bones[min(v.bone_idx, max_idx)];
    let local_p = (b * vec4<f32>(v.pos, 1.0)).xyz;
    var clip = u.view_proj * vec4<f32>(local_p, 1.0);
    // Tight depth pull so only front-visible armor edges clear shell depth without interior clutter.
    clip.z = clip.z - 0.00055 * clip.w;
    let is_t = select(0.0, 1.0, is_turret_bone(v.bone_idx));
    var out: WireVsOut;
    out.clip_pos = clip;
    out.is_turret = is_t;
    return out;
}

@fragment
fn fs_shell_wire(in: WireVsOut) -> @location(0) vec4<f32> {
    if (u.turret_bone_range.w != 0u) {
        // Crisp hitcam armor contour wireframe so hull & turret plates read clearly at any resolution.
        let col = mix(vec3<f32>(0.64, 0.74, 0.50), vec3<f32>(0.76, 0.86, 0.60), in.is_turret);
        return vec4<f32>(col, 0.56);
    }
    // Crisp thin light-olive contour matching tank-own-xray-variant-3.png over dark smoked-olive shell.
    let hull_col = vec3<f32>(0.70, 0.78, 0.54);
    let turret_col = vec3<f32>(0.78, 0.86, 0.62);
    let col = mix(hull_col, turret_col, in.is_turret);
    let alpha = mix(0.64, 0.74, in.is_turret);
    return vec4<f32>(col, alpha);
}

// ---------- Pass B: Opaque Internal Modules, Crewmen, Outlines & 3D Ballistics ----------

struct SolidVert {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>, // linear RGBA
    @location(3) unlit: f32,       // 0.0 = 3-point studio lit, 1.0 = emissive unlit (outline / spall / lance)
};

struct SolidVsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) view_normal: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) unlit: f32,
};

@vertex
fn vs_solid(v: SolidVert) -> SolidVsOut {
    var out: SolidVsOut;
    out.clip_pos = u.view_proj * vec4<f32>(v.pos, 1.0);
    out.view_normal = normalize((u.view * vec4<f32>(v.normal, 0.0)).xyz);
    out.color = v.color;
    out.unlit = v.unlit;
    return out;
}

@fragment
fn fs_solid(in: SolidVsOut) -> @location(0) vec4<f32> {
    if (in.unlit > 1.5) {
        // Mode 2: Java MedicalInspectionPipRenderer translucent Fresnel body shell.
        let n = normalize(in.view_normal);
        let key = max(dot(n, normalize(vec3<f32>(-0.40, 0.65, 0.64))), 0.0) * 0.42;
        let fill = max(dot(n, normalize(vec3<f32>(0.60, 0.25, 0.76))), 0.0) * 0.22;
        let fresnel_base = clamp(1.0 - abs(n.z), 0.0, 1.0);
        let rim = fresnel_base * fresnel_base * 0.14;
        let intensity = clamp(0.56 + key + fill + rim, 0.46, 1.15);
        let fresnel = pow(fresnel_base, 1.45);
        let alpha = clamp(in.color.a * (0.55 + 1.35 * fresnel), 0.12, 0.76);
        return vec4<f32>(in.color.rgb * intensity, alpha);
    }
    if (in.unlit > 0.5) {
        return in.color;
    }
    let n = normalize(in.view_normal);
    // 3-point tactical studio lighting matching VehicleXRayPipRenderer & MedicalInspectionPipRenderer.
    let key = max(dot(n, normalize(vec3<f32>(0.42, 0.78, 0.46))), 0.0);
    let fill = max(dot(n, normalize(vec3<f32>(-0.65, 0.25, 0.55))), 0.0);
    let rim = max(dot(n, normalize(vec3<f32>(0.0, 0.35, -0.92))), 0.0);
    let shade = 0.34 + key * 0.66 + fill * 0.22 + rim * 0.26;
    return vec4<f32>(in.color.rgb * shade, in.color.a);
}
