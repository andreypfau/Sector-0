struct VehicleUniforms {
    clip_from_hull: mat4x4<f32>,
    hull_normal_mat: mat4x4<f32>,
    sun_dir: vec4<f32>,
    deco_mask: vec4<u32>, // x = low32, y = high32
    bones: array<mat4x4<f32>, 128>,
};

@group(0) @binding(0) var<uniform> u: VehicleUniforms;
@group(1) @binding(0) var vehicle_tex: texture_2d<f32>;
@group(1) @binding(1) var vehicle_sampler: sampler;

struct VertexIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) bone_idx: u32,
    @location(4) deco_bit: i32,
};

struct VertexOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
};

fn is_deco_destroyed(bit: i32) -> bool {
    if (bit < 0 || bit >= 64) {
        return false;
    }
    if (bit < 32) {
        return ((u.deco_mask.x >> u32(bit)) & 1u) != 0u;
    }
    return ((u.deco_mask.y >> u32(bit - 32)) & 1u) != 0u;
}

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    if (is_deco_destroyed(v.deco_bit)) {
        out.clip_pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        out.world_normal = vec3<f32>(0.0, 1.0, 0.0);
        out.uv = v.uv;
        return out;
    }
    let idx = min(v.bone_idx, 127u);
    let bone_mat = u.bones[idx];
    let posed = bone_mat * vec4<f32>(v.pos, 1.0);
    let bone_norm = (bone_mat * vec4<f32>(v.normal, 0.0)).xyz;
    let world_norm = normalize((u.hull_normal_mat * vec4<f32>(bone_norm, 0.0)).xyz);
    out.clip_pos = u.clip_from_hull * posed;
    out.world_normal = world_norm;
    out.uv = v.uv;
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let albedo = textureSample(vehicle_tex, vehicle_sampler, in.uv);
    if (albedo.a < 0.1) {
        discard;
    }
    let n = normalize(in.world_normal);
    let l = normalize(u.sun_dir.xyz);
    let ndotl = max(dot(n, l), 0.0);
    let hemi = mix(vec3<f32>(0.28, 0.30, 0.34), vec3<f32>(0.52, 0.56, 0.62), n.y * 0.5 + 0.5);
    let sun = vec3<f32>(1.05, 0.98, 0.88) * ndotl;
    let lit = albedo.rgb * (hemi + sun * 0.85);
    return vec4<f32>(lit, albedo.a);
}
