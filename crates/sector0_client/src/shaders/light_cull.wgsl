struct LightCullUniforms {
    view_from_relative: mat4x4<f32>,
    relative_from_clip: mat4x4<f32>,
    // x = viewport_w, y = viewport_h, z = tiles_x, w = tiles_y
    dims: vec4<u32>,
    // x = light_count, y = max_per_tile, z = use_tiled, w = reserved
    counts: vec4<u32>,
};

struct DynamicLightGpu {
    // xyz = section-relative position, w = radius
    pos_radius: vec4<f32>,
    // xyz = normalized direction, w = cos_outer (<= -1.5 => point light)
    dir_cos_outer: vec4<f32>,
    // rgb = linear HDR color, w = intensity
    color_intensity: vec4<f32>,
    // x = cos_inner, y = shadow_tile_idx (-1.0 if none), z = volumetric_strength, w = flags
    extra: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: LightCullUniforms;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var<storage, read> lights: array<DynamicLightGpu>;
@group(0) @binding(3) var<storage, read_write> tile_counts: array<u32>;
@group(0) @binding(4) var<storage, read_write> tile_indices: array<u32>;

var<workgroup> wg_min_depth_bits: atomic<u32>;
var<workgroup> wg_max_depth_bits: atomic<u32>;
var<workgroup> wg_tile_count: atomic<u32>;

fn unproject_relative(uv: vec2<f32>, rev_depth: f32) -> vec3<f32> {
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0);
    let p = u.relative_from_clip * vec4<f32>(ndc, rev_depth, 1.0);
    return p.xyz / max(abs(p.w), 1e-5) * sign(p.w);
}

@compute @workgroup_size(16, 16, 1)
fn cs_main(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_index) local_idx: u32,
    @builtin(global_invocation_id) global_id: vec3<u32>,
) {
    if (wg_id.x >= u.dims.z || wg_id.y >= u.dims.w) {
        return;
    }

    if (local_idx == 0u) {
        atomicStore(&wg_min_depth_bits, 0x3f800000u); // 1.0
        atomicStore(&wg_max_depth_bits, 0u);          // 0.0
        atomicStore(&wg_tile_count, 0u);
    }
    workgroupBarrier();

    if (global_id.x < u.dims.x && global_id.y < u.dims.y) {
        let d = textureLoad(depth_tex, vec2<i32>(global_id.xy), 0);
        if (d > 0.0) {
            let bits = bitcast<u32>(d);
            atomicMin(&wg_min_depth_bits, bits);
            atomicMax(&wg_max_depth_bits, bits);
        }
    }
    workgroupBarrier();

    let tile_idx = wg_id.y * u.dims.z + wg_id.x;
    let light_count = u.counts.x;
    let max_per_tile = u.counts.y;

    let min_d = bitcast<f32>(atomicLoad(&wg_min_depth_bits));
    let max_d = bitcast<f32>(atomicLoad(&wg_max_depth_bits));

    if (max_d <= 0.0 || light_count == 0u) {
        if (local_idx == 0u) {
            tile_counts[tile_idx] = 0u;
        }
        return;
    }

    // Build conservative tile AABB in section-relative space from the 8 frustum corners of [min_d..max_d].
    let inv_dims = vec2<f32>(1.0 / f32(max(u.dims.x, 1u)), 1.0 / f32(max(u.dims.y, 1u)));
    let uv0 = vec2<f32>(f32(wg_id.x * 16u), f32(wg_id.y * 16u)) * inv_dims;
    let uv1 = min(vec2<f32>(f32((wg_id.x + 1u) * 16u), f32((wg_id.y + 1u) * 16u)) * inv_dims, vec2<f32>(1.0));

    let c0 = unproject_relative(vec2<f32>(uv0.x, uv0.y), max_d);
    let c1 = unproject_relative(vec2<f32>(uv1.x, uv0.y), max_d);
    let c2 = unproject_relative(vec2<f32>(uv0.x, uv1.y), max_d);
    let c3 = unproject_relative(vec2<f32>(uv1.x, uv1.y), max_d);
    let c4 = unproject_relative(vec2<f32>(uv0.x, uv0.y), min_d);
    let c5 = unproject_relative(vec2<f32>(uv1.x, uv0.y), min_d);
    let c6 = unproject_relative(vec2<f32>(uv0.x, uv1.y), min_d);
    let c7 = unproject_relative(vec2<f32>(uv1.x, uv1.y), min_d);

    let box_min = min(min(min(c0, c1), min(c2, c3)), min(min(c4, c5), min(c6, c7)));
    let box_max = max(max(max(c0, c1), max(c2, c3)), max(max(c4, c5), max(c6, c7)));

    // Each of the 256 threads tests one light index (supports up to 256 lights in 1 iteration!).
    if (local_idx < light_count) {
        let l = lights[local_idx];
        let p = l.pos_radius.xyz;
        let r = l.pos_radius.w;
        let closest = clamp(p, box_min, box_max);
        let diff = p - closest;
        if (dot(diff, diff) <= r * r) {
            let slot = atomicAdd(&wg_tile_count, 1u);
            if (slot < max_per_tile) {
                tile_indices[tile_idx * max_per_tile + slot] = local_idx;
            }
        }
    }
    workgroupBarrier();

    if (local_idx == 0u) {
        tile_counts[tile_idx] = min(atomicLoad(&wg_tile_count), max_per_tile);
    }
}
