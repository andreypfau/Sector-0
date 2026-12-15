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
    @location(7) @interpolate(flat) geom_normal: vec3<f32>,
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
    let p0 = unpack(packed.x);
    let p1 = unpack(packed.y);
    let p2 = unpack(packed.z);
    let p3 = unpack(packed.w);
    let tri0 = cross(p1 - p0, p2 - p0);
    let tri1 = cross(p1 - p0, p3 - p0);
    let raw_n = select(tri1, tri0, dot(tri0, tri0) > 0.0);
    let geom_n = normalize(select(vec3<f32>(0.0, 1.0, 0.0), raw_n, dot(raw_n, raw_n) > 0.0));
    out.pos = scene.clip * vec4<f32>(swayed, 1.0);
    out.uv = vec2<f32>(vec2<u32>(uv, uv >> 10u) & vec2<u32>(1023u)) / 1023.0;
    out.sample_at = original.xz;
    out.light = vec3<f32>(f32((uv >> 20u) & 255u), f32(light >> 24u), f32((light >> 16u) & 255u) / 255.0);
    out.sprite = light & 65535u;
    out.colour = (uv >> 28u) | ((corner >> 30u) << 4u);
    out.variation = patch_colour(style);
    out.ray = swayed - scene.eye_time.xyz;
    out.geom_normal = geom_n;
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

@fragment
fn fs_stem(b: Blade) -> GBuffer {
    let px = blade_texel(b);
    if px.a < 0.5 { discard; }
    let fade = foliage_fade(b.ray);
    var rgb = px.rgb * mix(vec3<f32>(1.0), b.variation, fade);
    if b.colour > 0u && b.colour <= textureNumLayers(tints) {
        let size = vec2<i32>(textureDimensions(tints));
        let base = ((scene.origin.xz % size) + size) % size;
        let coord = (b.sample_at + vec2<f32>(base)) / vec2<f32>(size);
        rgb *= textureSampleLevel(tints, biome, coord, b.colour - 1u, 0.0).rgb;
    }
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let wheat_n = mix(b.geom_normal, up, fade);
    let safe_wheat_n = select(up, wheat_n, dot(wheat_n, wheat_n) > 1e-6);
    let normal = select(up, normalize(safe_wheat_n), b.kind == WHEAT || b.kind == YOUNG);
    let sss = select(0.70, 0.85, b.kind == LEAF) * fade;
    var out: GBuffer;
    out.albedo_ao = vec4<f32>(rgb, b.light.z);
    out.normal_motion = vec4<f32>(octahedral_encode(normal), 0.0, 0.0);
    out.light = vec4<f32>(sss, b.light.xy, 1.0);
    return out;
}

@fragment
fn fs_depth(b: Blade) {
    if blade_texel(b).a < 0.5 { discard; }
}
