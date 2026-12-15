// Uses the native G-buffer encoder. The overlay never samples the albedo target.
struct Scene {
    clip: mat4x4<f32>,
    inverse: mat4x4<f32>,
    eye_time: vec4<f32>,
    origin: vec4<i32>, // camera origin in blocks, XZ cache radius in sections
    grid: vec4<i32>,   // offset of camera section from mask centre, Y cache radius in sections
    wind: vec4<f32>,   // xz direction, strength, detail range
}
@group(0) @binding(0) var<uniform> scene: Scene;

const LEAF = 1u;
const TURF = 2u;
const WHEAT = 6u;
const YOUNG = 7u;

fn foliage_fade(ray: vec3<f32>) -> f32 {
    let r_xz = f32(scene.origin.w) * 16.0;
    let r_y = f32(scene.grid.w) * 16.0;
    let h = 1.0 - smoothstep(r_xz * 0.45, r_xz * 0.96, length(ray.xz));
    let v = 1.0 - smoothstep(r_y * 0.65, r_y * 0.96, abs(ray.y));
    return h * v;
}

fn wind_at(root: vec3<i32>, random: f32, leaf: bool) -> f32 {
    // A phase in integer world pixels avoids a wind jump on render-origin shifts.
    // The gust travels in +wind, with a damped high-frequency response for leaves.
    let phase = f32((root.x * 4 + root.z * 3) & 2047) * (6.2831853 / 2048.0);
    let t = scene.eye_time.w;
    let gust = 0.48 + 0.40 * sin(phase - 1.65 * t);
    let flutter = 0.16 * sin(phase * 3.0 - t * select(4.5, 2.3, leaf) + random);
    return (gust + flutter) * scene.wind.z;
}

// The extra awns start part-way up an existing cutout. Interpolate the
// actual plane, including its vertical sag, so the two cannot separate.
fn stem_offset(root: vec3<i32>, above: f32, tall: bool) -> vec3<f32> {
    let pivot = vec3<f32>(root - scene.origin.xyz);
    let fade = 1.0 - smoothstep(scene.wind.w * 0.70, scene.wind.w, distance(pivot, scene.eye_time.xyz));
    let local = f32((root.x * 17 + root.z * 31) & 127) / 127.0;
    let bend = select(0.165, 0.285, tall) * wind_at(root * 16, local, false) * fade;
    let tip = vec3<f32>(scene.wind.x * bend, -0.38 * bend * bend, scene.wind.y * bend);
    let height = max(0.0, above);
    if !tall { return tip * height; }
    let joint = tip * vec3<f32>(0.375, 0.140625, 0.375);
    return joint * min(height, 1.0) + (tip - joint) * max(0.0, height - 1.0);
}

fn patch_colour(cell: u32) -> vec3<f32> {
    let kind = cell & 7u;
    let t = f32(cell >> 3u) / 31.0;
    var tint = mix(vec3<f32>(0.88, 0.97, 1.02), vec3<f32>(1.15, 1.03, 0.82), t);
    if kind == LEAF {
        tint = mix(vec3<f32>(0.82, 0.90, 0.94), vec3<f32>(1.20, 1.18, 0.94), t);
    } else if kind == WHEAT {
        tint = mix(vec3<f32>(0.86, 0.80, 0.64), vec3<f32>(1.16, 1.12, 0.92), t);
    }
    return tint;
}
