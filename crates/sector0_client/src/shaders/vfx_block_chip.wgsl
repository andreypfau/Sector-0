// Vanilla Minecraft textured block-break particles sampled directly from the
// active terrain sprite atlas + animated frames + biome tint maps.
struct VfxUniforms {
    clip_from_relative: mat4x4<f32>,
    relative_from_clip: mat4x4<f32>,
    cam_right: vec4<f32>,
    cam_up: vec4<f32>,
    cam_pos_time: vec4<f32>,
    viewport: vec4<f32>,
    fog_color_density: vec4<f32>,
};

struct BlockChipInstanceGpu {
    // xyz = section-relative position, w = half-size in meters
    pos_size: vec4<f32>,
    // rgb = linear voxel light tint (or pre-tinted fallback color when sprite == 0xFFFF), w = alpha
    light_alpha: vec4<f32>,
    // x = sprite_id (0xFFFF = fallback solid), y = tint_idx, z = section_origin_x, w = section_origin_z
    atlas_origin: vec4<u32>,
    // xy = 4x4 texel sub-UV origin in [0, 0.75], zw = world block xz for biome tint sampling
    crop_world_xz: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: VfxUniforms;
@group(0) @binding(1) var<storage, read> chips: array<BlockChipInstanceGpu>;
@group(0) @binding(2) var depth_tex: texture_depth_2d;

// Exact mcrs_minecraft_render::Terrain::draw_bind_group() bindings.
@group(1) @binding(3) var atlas_a: texture_2d_array<f32>;
@group(1) @binding(4) var atlas_b: texture_2d_array<f32>;
@group(1) @binding(5) var atlas_c: texture_2d_array<f32>;
@group(1) @binding(6) var atlas_d: texture_2d_array<f32>;
@group(1) @binding(7) var pixels: sampler;
@group(1) @binding(8) var tints: texture_2d_array<f32>;
@group(1) @binding(9) var biome: sampler;
@group(1) @binding(10) var<storage, read> frames: array<vec4<u32>>;
@group(1) @binding(11) var<storage, read> sprites: array<vec2<u32>>;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) light_alpha: vec4<f32>,
    @location(2) @interpolate(flat) atlas_origin: vec4<u32>,
    @location(3) @interpolate(flat) crop_world_xz: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, @builtin(instance_index) inst_idx: u32) -> VsOut {
    let corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    let c = corners[vid % 6u];
    let chip = chips[inst_idx];
    let world_rel = chip.pos_size.xyz
        + (u.cam_right.xyz * c.x + u.cam_up.xyz * c.y) * chip.pos_size.w;

    var out: VsOut;
    out.clip_pos = u.clip_from_relative * vec4<f32>(world_rel, 1.0);
    out.uv = vec2<f32>(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5);
    out.light_alpha = chip.light_alpha;
    out.atlas_origin = chip.atlas_origin;
    out.crop_world_xz = chip.crop_world_xz;
    return out;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(
        pow((x + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4)),
        x / 12.92,
        x <= vec3<f32>(0.04045),
    );
}

fn sample_atlas(which: u32, idx: u32, uv: vec2<f32>) -> vec4<f32> {
    switch which {
        case 0u: { return textureSampleLevel(atlas_a, pixels, uv, idx, 0.0); }
        case 1u: { return textureSampleLevel(atlas_b, pixels, uv, idx, 0.0); }
        case 2u: { return textureSampleLevel(atlas_c, pixels, uv, idx, 0.0); }
        default: { return textureSampleLevel(atlas_d, pixels, uv, idx, 0.0); }
    }
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let sprite_id = in.atlas_origin.x;
    var rgb: vec3<f32>;
    if (sprite_id >= 0xffffu || sprite_id >= arrayLength(&sprites)) {
        rgb = in.light_alpha.rgb * mix(0.82, 1.12, 1.0 - in.uv.y);
        return vec4<f32>(rgb, in.light_alpha.a);
    }

    // Vanilla Minecraft TerrainParticle samples a crisp 4x4 texel patch (0.25 x 0.25 UV).
    let uv = clamp(in.crop_world_xz.xy + in.uv * 0.25, vec2<f32>(0.002), vec2<f32>(0.998));
    let sp = sprites[sprite_id];
    let slot = sp.x >> 16u;
    var tex: vec4<f32>;
    if (sp.y == 0xffffffffu || sp.y >= arrayLength(&frames)) {
        tex = sample_atlas(slot, sp.x & 0xffffu, uv);
    } else {
        let f = frames[sp.y];
        let a = sample_atlas(slot, f.x, uv);
        if (f.z == 0u) {
            tex = a;
        } else {
            tex = mix(a, sample_atlas(slot, f.y, uv), bitcast<f32>(f.z));
        }
    }
    if (tex.a < 0.25) {
        discard;
    }

    var srgb = tex.rgb;
    let tint_idx = in.atlas_origin.y;
    if (tint_idx > 0u && tint_idx <= textureNumLayers(tints)) {
        let size = vec2<i32>(textureDimensions(tints));
        let origin = vec2<i32>(bitcast<i32>(in.atlas_origin.z), bitcast<i32>(in.atlas_origin.w));
        let base = ((origin % size) + size) % size;
        let coord = (in.crop_world_xz.zw + vec2<f32>(base)) / vec2<f32>(size);
        srgb *= textureSampleLevel(tints, biome, coord, tint_idx - 1u, 0.0).rgb;
    }
    rgb = srgb_to_linear(srgb) * in.light_alpha.rgb * mix(0.85, 1.08, 1.0 - in.uv.y);
    return vec4<f32>(rgb, in.light_alpha.a * tex.a);
}
