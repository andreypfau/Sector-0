struct GeoFrameUniforms {
    clip_from_relative: mat4x4<f32>,
    prev_clip_from_relative: mat4x4<f32>,
    sun_dir: vec4<f32>,
};

struct GeoInstanceGpu {
    hull_from_model: mat4x4<f32>,
    prev_hull_from_model: mat4x4<f32>,
    hull_normal_mat: mat4x4<f32>,
    // x = bone_offset, y = deco_lo, z = deco_hi, w = caster_id
    info: vec4<u32>,
    // x = block_light (0..240), y = sky_light (0..240), z = heat_scale, w = flags
    light_heat: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: GeoFrameUniforms;
@group(0) @binding(1) var<storage, read> instances: array<GeoInstanceGpu>;
@group(0) @binding(2) var<storage, read> bones: array<mat4x4<f32>>;
@group(1) @binding(0) var model_tex: texture_2d<f32>;
@group(1) @binding(1) var model_sampler: sampler;

struct VertexIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) bone_idx: u32,
    @location(4) deco_bit: i32,
    @location(5) heat: f32,
};

struct VertexOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) light_xy: vec2<f32>,
    @location(3) heat: f32,
    @location(4) cur_ndc: vec2<f32>,
    @location(5) prev_ndc: vec2<f32>,
    @location(6) charred: f32,
    @location(7) material_class: f32,
    @location(8) @interpolate(flat) trail: f32,
};

struct GBufferHeatOut {
    @location(0) albedo_ao: vec4<f32>,
    @location(1) normal_motion: vec4<f32>,
    @location(2) light: vec4<f32>,
    @location(3) heat: vec4<f32>,
};

fn sign_not_zero(v: vec2<f32>) -> vec2<f32> {
    return select(vec2<f32>(-1.0), vec2<f32>(1.0), v >= vec2<f32>(0.0));
}

// Matches mcrs_minecraft_render::GBUFFER_ENCODE_WGSL bit-for-bit.
fn octahedral_encode(n: vec3<f32>) -> vec2<f32> {
    let nn = normalize(n);
    let denom = max(abs(nn.x) + abs(nn.y) + abs(nn.z), 1e-6);
    let p = nn.xy / denom;
    return select(p, (1.0 - abs(p.yx)) * sign_not_zero(p), nn.z < 0.0);
}

fn is_deco_destroyed(bit: i32, lo: u32, hi: u32) -> bool {
    if (bit < 0 || bit >= 64) {
        return false;
    }
    if (bit < 32) {
        return ((lo >> u32(bit)) & 1u) != 0u;
    }
    return ((hi >> u32(bit - 32)) & 1u) != 0u;
}

@vertex
fn vs_main(v: VertexIn, @builtin(instance_index) inst_idx: u32) -> VertexOut {
    let inst = instances[inst_idx];
    var out: VertexOut;
    // R = 0 is reserved for native, already face-shaded mcrs entities.
    out.material_class = select(1.0, 0.25, (inst.info.w >> 24u) == 0x81u);
    out.trail = 1.0;
    if (v.deco_bit < -1) {
        out.trail = max(0.0, -inst.light_heat.w) * select(0.19, 0.39, v.deco_bit == -2);
    }
    if (is_deco_destroyed(v.deco_bit, inst.info.y, inst.info.z)) {
        out.clip_pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        out.world_normal = vec3<f32>(0.0, 1.0, 0.0);
        out.uv = v.uv;
        out.light_xy = inst.light_heat.xy;
        out.heat = 0.0;
        out.cur_ndc = vec2<f32>(0.0);
        out.prev_ndc = vec2<f32>(0.0);
        out.charred = 0.0;
        return out;
    }

    let bone_mat = bones[inst.info.x + v.bone_idx];
    let posed = bone_mat * vec4<f32>(v.pos, 1.0);
    let rel_pos = inst.hull_from_model * posed;
    let prev_rel = inst.prev_hull_from_model * posed;
    let clip = frame.clip_from_relative * rel_pos;
    let prev_clip = frame.prev_clip_from_relative * prev_rel;

    let bone_norm = (bone_mat * vec4<f32>(v.normal, 0.0)).xyz;
    let world_norm = normalize((inst.hull_normal_mat * vec4<f32>(bone_norm, 0.0)).xyz);

    out.clip_pos = clip;
    out.world_normal = world_norm;
    out.uv = v.uv;
    out.light_xy = inst.light_heat.xy;
    out.heat = clamp(v.heat * inst.light_heat.z, 0.0, 1.0);
    out.cur_ndc = clip.xy / max(abs(clip.w), 1e-5);
    out.prev_ndc = prev_clip.xy / max(abs(prev_clip.w), 1e-5);
    out.charred = clamp(inst.light_heat.w, 0.0, 1.0);
    return out;
}

// Fixed pixel coverage avoids temporal noise and keeps the opaque depth pass.
fn skip_trail(p: vec2<f32>, opacity: f32) -> bool {
    if (opacity >= 1.0) { return false; }
    let q = vec2<u32>(p);
    let grid = array<u32, 16>(0,8,2,10,12,4,14,6,3,11,1,9,15,7,13,5);
    return f32(grid[(q.x & 3u) + 4u * (q.y & 3u)]) + 0.5 > 16.0 * opacity;
}

@fragment
fn fs_gbuffer(in: VertexOut) -> GBufferHeatOut {
    // Texture is uploaded as Rgba8Unorm (sRGB bytes) so albedo matches mcrs targets[0] sRGB space.
    let albedo = textureSample(model_tex, model_sampler, in.uv);
    if (albedo.a < 0.1 || skip_trail(in.clip_pos.xy, in.trail)) {
        discard;
    }
    let motion = (in.cur_ndc - in.prev_ndc) * 0.5;
    let charred_rgb = mix(albedo.rgb, vec3<f32>(0.07, 0.065, 0.06), in.charred * 0.76);
    var out: GBufferHeatOut;
    out.albedo_ao = vec4<f32>(charred_rgb, 1.0);
    out.normal_motion = vec4<f32>(octahedral_encode(in.world_normal), motion.x, motion.y);
    // Entity mark: a = 0.0 (terrain uses 1.0 in mcrs).
    out.light = vec4<f32>(in.material_class, in.light_xy.x, in.light_xy.y, 0.0);
    out.heat = vec4<f32>(in.heat, 0.0, 0.0, 1.0);
    return out;
}

@fragment
fn fs_forward_off(in: VertexOut) -> @location(0) vec4<f32> {
    let srgb = textureSample(model_tex, model_sampler, in.uv);
    if (srgb.a < 0.1 || skip_trail(in.clip_pos.xy, in.trail)) {
        discard;
    }
    let charred_srgb = mix(srgb.rgb, vec3<f32>(0.07, 0.065, 0.06), in.charred * 0.76);
    let linear_albedo = pow(charred_srgb, vec3<f32>(2.2));
    let n = normalize(in.world_normal);
    let l = normalize(frame.sun_dir.xyz);
    let ndotl = max(dot(n, l), 0.0);
    let hemi = mix(vec3<f32>(0.26, 0.28, 0.32), vec3<f32>(0.50, 0.54, 0.60), n.y * 0.5 + 0.5);
    let lit = linear_albedo * (hemi + vec3<f32>(1.02, 0.96, 0.86) * ndotl * 0.82);
    return vec4<f32>(lit, srgb.a);
}
