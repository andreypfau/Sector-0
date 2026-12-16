// The existing full renderer's public terrain group. The marker is checked
// in the vertex stage so a partially uploaded chunk cannot draw twice.
@group(1) @binding(1) var<storage, read> vertices: array<u32>;
@group(1) @binding(3) var atlas_a: texture_2d_array<f32>;
@group(1) @binding(4) var atlas_b: texture_2d_array<f32>;
@group(1) @binding(5) var atlas_c: texture_2d_array<f32>;
@group(1) @binding(6) var atlas_d: texture_2d_array<f32>;
@group(1) @binding(7) var pixels: sampler;
@group(1) @binding(8) var tints: texture_2d_array<f32>;
@group(1) @binding(9) var biome: sampler;
@group(1) @binding(10) var<storage, read> frames: array<vec4<u32>>;
@group(1) @binding(11) var<storage, read> sprites: array<vec2<u32>>;

struct Blade {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) sample_at: vec2<f32>,
    @location(2) light: vec3<f32>,
    @location(3) @interpolate(flat) sprite: u32,
    @location(4) @interpolate(flat) colour: u32,
    @location(5) @interpolate(flat) variation: vec3<f32>,
    @location(6) ray: vec3<f32>,
    @location(7) blade_h: f32,
    @location(8) @interpolate(flat) kind: u32,
}

fn unpack(p: u32) -> vec3<f32> {
    return vec3<f32>(vec3<u32>(p, p >> 10u, p >> 20u) & vec3<u32>(1023u)) / 32.0 - 2.0;
}

@vertex
fn vs_stem(
    @builtin(vertex_index) n: u32,
    @location(0) cell: vec3<i32>,
    @location(1) start: u32,
    @location(2) packed: vec4<u32>,
    @location(3) style: u32,
) -> Blade {
    var out: Blade;
    out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    if start + 11u >= arrayLength(&vertices) || vertices[start] != 0x3fffffffu {
        return out;
    }
    let k = array<u32, 6>(1,2,0,0,2,3)[n];
    let uv = vertices[start + 3u * k + 1u];
    let light = vertices[start + 3u * k + 2u];
    let corner = packed[k];
    let original = vec3<f32>((cell & vec3<i32>(-16)) - scene.origin.xyz) + unpack(corner);
    // Both halves of tall grass share an absolute root and phase. A whole
    // chunk can leave the moving set only beyond the zero-displacement ring.
    let kind = style & 7u;
    let tall = kind == 4u || kind == 5u;
    let root = cell - vec3<i32>(0, select(0, 1, kind == 5u), 0);
    let pivot = vec3<f32>(root - scene.origin.xyz);
    let above = clamp(original.y - pivot.y, 0.0, 2.0);
    let swayed = original + stem_offset(root, above, tall);
    out.pos = scene.clip * vec4<f32>(swayed, 1.0);
    out.uv = vec2<f32>(vec2<u32>(uv, uv >> 10u) & vec2<u32>(1023u)) / 1023.0;
    out.sample_at = original.xz;
    out.light = vec3<f32>(f32((uv >> 20u) & 255u), f32(light >> 24u), f32((light >> 16u) & 255u) / 255.0);
    out.sprite = light & 65535u;
    out.colour = (uv >> 28u) | ((corner >> 30u) << 4u);
    out.variation = patch_colour(style);
    out.ray = swayed - scene.eye_time.xyz;
    out.blade_h = clamp(above * select(1.0, 0.5, tall), 0.0, 1.0);
    out.kind = kind;
    return out;
}

fn layer(which: u32, i: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec4<f32> {
    switch which {
        case 0u: { return textureSampleGrad(atlas_a, pixels, uv, i, dx, dy); }
        case 1u: { return textureSampleGrad(atlas_b, pixels, uv, i, dx, dy); }
        case 2u: { return textureSampleGrad(atlas_c, pixels, uv, i, dx, dy); }
        default: { return textureSampleGrad(atlas_d, pixels, uv, i, dx, dy); }
    }
}

fn blade_texel(b: Blade) -> vec4<f32> {
    let gradient_x = dpdx(b.uv);
    let gradient_y = dpdy(b.uv);
    let sprite = sprites[b.sprite];
    let slot = sprite.x >> 16u;
    if sprite.y == 0xffffffffu {
        return layer(slot, sprite.x & 65535u, b.uv, gradient_x, gradient_y);
    }
    let f = frames[sprite.y];
    let a = layer(slot, f.x, b.uv, gradient_x, gradient_y);
    if f.z == 0u { return a; }
    return mix(a, layer(slot, f.y, b.uv, gradient_x, gradient_y), bitcast<f32>(f.z));
}

fn stem_alpha_cutoff(ray: vec3<f32>, kind: u32) -> f32 {
    let is_grass = kind >= 3u && kind < WHEAT;
    let max_r = max(scene.wind.w, 1.0);
    let far_edge = smoothstep(max_r * 0.72, max_r, length(ray));
    return select(0.5, mix(0.5, 0.42, far_edge), is_grass);
}

@fragment
fn fs_stem(b: Blade) -> GBuffer {
    let px = blade_texel(b);
    if px.a < stem_alpha_cutoff(b.ray, b.kind) { discard; }
    let fade = foliage_fade(b.ray);
    let is_grass = b.kind >= 3u && b.kind < WHEAT;
    // Blend grass base reflectance and AO gently toward turf over 22..52 m to prevent a dark ring.
    let turf_blend = smoothstep(22.0, 52.0, length(b.ray)) * select(0.0, 1.0, is_grass);
    let base_weight = mix(0.60, 0.22, b.blade_h);
    let base_rgb = mix(px.rgb, max(px.rgb, vec3<f32>(0.68)), turf_blend * base_weight);
    var rgb = base_rgb * mix(vec3<f32>(1.0), b.variation, fade);
    if b.colour > 0u && b.colour <= textureNumLayers(tints) {
        let size = vec2<i32>(textureDimensions(tints));
        let base = ((scene.origin.xz % size) + size) % size;
        let coord = (b.sample_at + vec2<f32>(base)) / vec2<f32>(size);
        rgb *= textureSampleLevel(tints, biome, coord, b.colour - 1u, 0.0).rgb;
    }
    let ao = mix(b.light.z, max(b.light.z, 0.94), turf_blend * 0.65);
    let sss = select(select(0.70, 0.85, b.kind == LEAF) * fade, mix(0.65, 0.70, fade), is_grass);
    var out: GBuffer;
    out.albedo_ao = vec4<f32>(rgb, ao);
    out.normal_motion = vec4<f32>(octahedral_encode(vec3<f32>(0.0, 1.0, 0.0)), 0.0, 0.0);
    out.light = vec4<f32>(sss, b.light.xy, 1.0);
    return out;
}

@fragment
fn fs_depth(b: Blade) {
    if blade_texel(b).a < stem_alpha_cutoff(b.ray, b.kind) { discard; }
}
