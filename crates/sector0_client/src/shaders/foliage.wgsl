// Uses the native G-buffer encoder. The overlay never samples the albedo target.
struct Scene {
    clip: mat4x4<f32>,
    inverse: mat4x4<f32>,
    eye_time: vec4<f32>,
    origin: vec4<i32>, // camera origin in blocks, cache radius in sections
    grid: vec4<i32>,   // offset of camera section from mask centre
    wind: vec4<f32>,   // xz direction, strength, detail range
}
@group(0) @binding(0) var<uniform> scene: Scene;
@group(1) @binding(0) var depth: texture_depth_2d;
@group(1) @binding(1) var light: texture_2d<f32>;
@group(1) @binding(2) var<storage, read> mask: array<u32>;

const LEAF = 1u;
const TURF = 2u;
const WHEAT = 6u;

@vertex
fn vs_screen(@builtin(vertex_index) n: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((n << 1u) & 2u), f32(n & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

// Sparse section table, then four cells per word in native x-z-y order.
fn lookup(cell: vec3<i32>) -> u32 {
    let r = scene.origin.w;
    let section = (cell >> vec3<u32>(4u)) + scene.grid.xyz;
    if any(abs(section) > vec3<i32>(r)) { return 0u; }
    let size = r * 2 + 1;
    let p = section + vec3<i32>(r);
    let start = mask[p.x + size * (p.z + size * p.y)];
    if start == 0u { return 0u; }
    let c = vec3<u32>(cell & vec3<i32>(15));
    let i = c.x + 16u * (c.z + 16u * c.y);
    return (mask[start + (i >> 2u)] >> (8u * (i & 3u))) & 255u;
}

struct TintOut {
    @location(0) albedo: vec4<f32>,
    @location(1) normal: vec4<f32>,
}

@fragment
fn fs_tint(@builtin(position) pos: vec4<f32>) -> TintOut {
    let pixel = vec2<i32>(pos.xy);
    let d = textureLoad(depth, pixel, 0);
    if d <= 0.0 || textureLoad(light, pixel, 0).a < 0.5 { discard; }
    let uv = pos.xy / vec2<f32>(textureDimensions(depth));
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let h = scene.inverse * vec4<f32>(ndc, d, 1.0);
    let hit = h.xyz / max(h.w, 1e-6);
    let ray = hit - scene.eye_time.xyz;
    let dist = length(ray);
    if dist > 148.0 { discard; }
    // Sample just inside the surface so touching blocks have unambiguous ownership.
    let inside = hit + ray * (0.004 / max(dist, 0.001));
    let cell = lookup(vec3<i32>(floor(inside)));
    let kind = cell & 7u;
    if kind == 0u || (kind == TURF && fract(inside.y) < 0.80) { discard; }
    let t = f32(cell >> 3u) / 31.0;
    var tint = mix(vec3<f32>(0.88, 0.97, 1.02), vec3<f32>(1.15, 1.03, 0.82), t);
    if kind == LEAF {
        tint = mix(vec3<f32>(0.82, 0.90, 0.94), vec3<f32>(1.20, 1.18, 0.94), t);
    } else if kind == WHEAT {
        tint = mix(vec3<f32>(0.86, 0.80, 0.64), vec3<f32>(1.16, 1.12, 0.92), t);
    }
    // At a section boundary the nearest evicted plane is radius * 16
    // blocks from the eye. Fade on world axes before that plane, keeping
    // diagonal colour patches beyond it until the radial fade takes over.
    let limit = f32(scene.origin.w) * 16.0;
    let extent = max(max(abs(ray.x), abs(ray.y)), abs(ray.z));
    let edge_fade = 1.0 - smoothstep(limit - 16.0, limit, extent);
    let fade = edge_fade * (1.0 - smoothstep(96.0, 148.0, dist));
    // Vertical crop and grass planes transmit sunlight from both sides; orient their
    // G-buffer normal upward so side-lit fields stay golden and match swaying detail tips.
    let crop_up = kind >= 3u;
    var out: TintOut;
    out.albedo = vec4<f32>((tint - 1.0) * fade + 0.5, 0.5);
    out.normal = vec4<f32>(octahedral_encode(vec3<f32>(0.0, 1.0, 0.0)), 0.0, select(0.0, fade, crop_up));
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

    // A phase in integer world pixels avoids a wind jump on render-origin shifts.
    // The gust travels in +wind, with a damped high-frequency response for leaves.
    let phase = f32((root.x * 4 + root.z * 3) & 2047) * (6.2831853 / 2048.0);
    let t = scene.eye_time.w;
    let gust = 0.48 + 0.40 * sin(phase - 1.65 * t);
    let flutter = 0.16 * sin(phase * 3.0 - t * select(4.5, 2.3, leaf) + random);
    let sway = (gust + flutter) * scene.wind.z * uv.y * size * select(0.10, 0.041, leaf);
    p += vec3<f32>(scene.wind.x, 0.0, scene.wind.y) * sway;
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
    var out: GBuffer;
    out.albedo_ao = vec4<f32>(s.rgb * shade, 1.0);
    out.normal_motion = vec4<f32>(octahedral_encode(vec3<f32>(0, 1, 0)), 0.0, 0.0);
    out.light = vec4<f32>(0.0, s.illumination, 1.0);
    return out;
}

@fragment
fn fs_shadow(s: Sprout) {
    if !visible(s) { discard; }
}
