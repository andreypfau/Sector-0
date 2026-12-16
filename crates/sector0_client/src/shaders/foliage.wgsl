@group(1) @binding(0) var depth: texture_depth_2d;
@group(1) @binding(1) var<storage, read> mask: array<u32>;

@vertex
fn vs_screen(@builtin(vertex_index) n: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((n << 1u) & 2u), f32(n & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

// Sparse section table, then four cells per word in native x-z-y order.
fn lookup(cell: vec3<i32>) -> u32 {
    let r_xz = scene.origin.w;
    let r_y = scene.grid.w;
    let section = (cell >> vec3<u32>(4u)) + scene.grid.xyz;
    if abs(section.x) > r_xz || abs(section.z) > r_xz || abs(section.y) > r_y { return 0u; }
    let side_xz = r_xz * 2 + 1;
    let start = mask[(section.x + r_xz) + side_xz * ((section.z + r_xz) + side_xz * (section.y + r_y))];
    if start == 0u { return 0u; }
    let c = vec3<u32>(cell & vec3<i32>(15));
    let i = c.x + 16u * (c.z + 16u * c.y);
    return (mask[start + (i >> 2u)] >> (8u * (i & 3u))) & 255u;
}

struct TintOut {
    @location(0) albedo: vec4<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) sss: vec4<f32>,
}

@fragment
fn fs_tint(@builtin(position) pos: vec4<f32>) -> TintOut {
    let pixel = vec2<i32>(pos.xy);
    let d = textureLoad(depth, pixel, 0);
    if d <= 0.0 { discard; }
    let uv = pos.xy / vec2<f32>(textureDimensions(depth));
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let h = scene.inverse * vec4<f32>(ndc, d, 1.0);
    let hit = h.xyz / max(h.w, 1e-6);
    let ray = hit - scene.eye_time.xyz;
    let fade = foliage_fade(ray);
    if fade <= 0.0 { discard; }
    let dist = length(ray);
    // Sample just inside the surface so touching blocks have unambiguous ownership.
    let inside = hit + ray * (0.004 / max(dist, 0.001));
    let cell = lookup(vec3<i32>(floor(inside)));
    let kind = cell & 7u;
    if kind == 0u || (kind == TURF && fract(inside.y) < 0.80) { discard; }
    let tint = patch_colour(cell);
    // Vertical crop and grass planes transmit sunlight from both sides; write a clean
    // upward +Y G-buffer normal (binary 0/1 alpha — never linearly blend octahedral
    // coordinates, which tilts blades sideways and causes dark speckle).
    let crop_up = kind >= 3u;
    let is_grass = crop_up && kind < WHEAT;
    let turf_lift = select(1.0, 1.0 + 0.10 * smoothstep(22.0, 52.0, dist), is_grass);
    let crop_sss = select(0.70 * select(0.0, fade, crop_up), mix(0.65, 0.70, fade), is_grass);
    let sss = select(crop_sss, 0.85 * fade, kind == LEAF);
    var out: TintOut;
    out.albedo = vec4<f32>((tint * turf_lift - 1.0) * fade + 0.5, 0.5);
    out.normal = vec4<f32>(octahedral_encode(vec3<f32>(0.0, 1.0, 0.0)), 0.0, select(0.0, 1.0, crop_up));
    out.sss = vec4<f32>(sss, 0.0, 0.0, 0.0);
    return out;
}

struct Sprout {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) rgb: vec3<f32>,
    @location(2) illumination: vec2<f32>,
    @location(3) @interpolate(flat) kind: u32,
    @location(4) @interpolate(flat) motif: u32,
}

// Both colour and all shadow tiles use this vertex entry and the same pixel mask.
@vertex
fn vs_detail(
    @builtin(vertex_index) vertex: u32,
    @location(0) root: vec3<i32>,
    @location(1) style: vec4<u32>,
    @location(2) face: vec4<i32>,
    @location(3) seed: u32
) -> Sprout {
    var out: Sprout;
    let kind = style.x;
    let leaf = kind == LEAF;
    let wheat = kind == WHEAT;
    let anchor = vec3<f32>(root - scene.origin.xyz * 16) / 16.0;
    let dist = distance(anchor, scene.eye_time.xyz);
    let random = f32((seed >> 14u) & 255u) / 255.0;
    let second = vertex >= 6u;
    let radius = scene.wind.w * (0.68 + 0.32 * random) * select(1.0, 0.62, second);
    let size = 1.0 - smoothstep(radius * 0.68, radius, dist);
    if size <= 0.0 {
        out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        return out;
    }
    let corners = array<vec2<f32>, 6>(
        vec2<f32>(0,0), vec2<f32>(1,0), vec2<f32>(0,1),
        vec2<f32>(0,1), vec2<f32>(1,0), vec2<f32>(1,1));
    let uv = corners[vertex % 6u];
    let angle = random * 3.14159265 + select(0.0, 1.57079633, second);
    let across = vec3<f32>(cos(angle), 0.0, sin(angle));
    let axis = vec3<f32>(face.xyz) + select(vec3<f32>(0), vec3<f32>(0,-0.5,0), face.y == 0);
    let height = f32(style.y) / 16.0;
    let width = select(height * 1.18, 0.28, wheat);
    var p = anchor + size * (axis * height * uv.y + across * width * (uv.x - 0.5));

    if kind == 3u || kind == 5u || wheat {
        let tall = kind == 5u;
        let cell = (root >> vec3<u32>(4u)) - vec3<i32>(0, select(0, 1, tall), 0);
        let above = p.y - f32(cell.y - scene.origin.y);
        p += stem_offset(cell, above, tall);
    } else {
        let sway = wind_at(root, random, leaf) * uv.y * size * select(0.10, 0.041, leaf);
        p += vec3<f32>(scene.wind.x, 0.0, scene.wind.y) * sway;
    }
    out.pos = scene.clip * vec4<f32>(p, 1.0);
    out.uv = uv;
    out.kind = kind;
    out.motif = ((seed >> 22u) ^ select(0u, 3u, second)) & 3u;
    out.illumination = vec2<f32>(f32(style.z >> 4u), f32(style.z & 15u)) * 16.0;
    // Match the native grass value in sunlight. Darken the second
    // crossed plane to keep its individual blades readable up close.
    var rgb = select(vec3<f32>(0.30, 0.46, 0.115), vec3<f32>(0.49, 0.45, 0.18), style.w != 0u);
    if leaf { rgb = vec3<f32>(0.20, 0.36, 0.11); }
    if wheat { rgb = vec3<f32>(0.78, 0.63, 0.25); }
    out.rgb = rgb * (0.82 + random * 0.26) * select(1.0, 0.74, face.y < 0) * select(1.,0.78,second);
    return out;
}

// Original eight-pixel silhouettes, anchored along their bottom row.
fn visible(s: Sprout) -> bool {
    let pixel = min(vec2<u32>(s.uv * 8.0), vec2<u32>(7u));
    var rows = array<u32, 8>(60, 126, 118, 82, 147, 145, 16, 8);
    if s.motif >= 2u { rows = array<u32, 8>(60, 124, 110, 106, 73, 72, 36, 4); }
    if s.kind == LEAF {
        rows = array<u32, 8>(60, 126, 255, 247, 126, 110, 38, 4);
        if s.motif >= 2u { rows = array<u32, 8>(24, 62, 123, 94, 252, 216, 112, 16); }
    }
    if s.kind == WHEAT { rows = array<u32, 8>(24, 24, 60, 28, 56, 28, 24, 8); }
    let column = select(pixel.x, 7u - pixel.x, (s.motif & 1u) != 0u);
    return (rows[pixel.y] & (1u << column)) != 0u;
}

@fragment
fn fs_detail(s: Sprout) -> GBuffer {
    if !visible(s) { discard; }
    let texel = min(vec2<u32>(s.uv * 8.0), vec2<u32>(7u));
    let band = (texel.x * 17u + (texel.y / 2u) * 3u + s.motif * 5u) % 7u;
    let shade = 0.59 + f32(texel.y) * 0.054 + f32(band) * 0.036;
    let sss = select(0.70, 0.85, s.kind == LEAF);
    var out: GBuffer;
    out.albedo_ao = vec4<f32>(s.rgb * shade, 1.0);
    out.normal_motion = vec4<f32>(octahedral_encode(vec3<f32>(0, 1, 0)), 0.0, 0.0);
    out.light = vec4<f32>(sss, s.illumination, 1.0);
    return out;
}

@fragment
fn fs_shadow(s: Sprout) {
    if !visible(s) { discard; }
}
