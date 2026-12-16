struct ShadowTileUniforms {
    light_vp: mat4x4<f32>,
    // x = exclude_caster_id (0xffffffffu => none; top byte 0xfe => peer low-24 match)
    exclude: vec4<u32>,
};

struct GeoInstanceGpu {
    hull_from_model: mat4x4<f32>,
    prev_hull_from_model: mat4x4<f32>,
    hull_normal_mat: mat4x4<f32>,
    info: vec4<u32>,
    light_heat: vec4<f32>,
};

@group(0) @binding(0) var<uniform> tile: ShadowTileUniforms;
@group(0) @binding(1) var<storage, read> instances: array<GeoInstanceGpu>;
@group(0) @binding(2) var<storage, read> bones: array<mat4x4<f32>>;

struct GeoVertexIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) bone_idx: u32,
    @location(4) deco_bit: i32,
    @location(5) heat: f32,
};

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
fn vs_geo(v: GeoVertexIn, @builtin(instance_index) inst_idx: u32) -> @builtin(position) vec4<f32> {
    let inst = instances[inst_idx];
    let ex = tile.exclude.x;
    let ex_exact = (ex != 0xffffffffu) && (inst.info.w == ex);
    let ex_peer = ((ex >> 24u) == 0xfeu)
        && ((inst.info.w >> 24u) != 0u)
        && ((inst.info.w & 0x00ffffffu) == (ex & 0x00ffffffu));
    if (ex_exact || ex_peer) {
        return vec4<f32>(2.0, 2.0, 2.0, 1.0);
    }
    if (v.deco_bit < -1 || is_deco_destroyed(v.deco_bit, inst.info.y, inst.info.z)) {
        return vec4<f32>(2.0, 2.0, 2.0, 1.0);
    }
    let bone_mat = bones[inst.info.x + v.bone_idx];
    let posed = bone_mat * vec4<f32>(v.pos, 1.0);
    let rel_pos = inst.hull_from_model * posed;
    return tile.light_vp * rel_pos;
}

@vertex
fn vs_block(@location(0) pos_rel: vec3<f32>) -> @builtin(position) vec4<f32> {
    return tile.light_vp * vec4<f32>(pos_rel, 1.0);
}
