struct VfxUniforms {
    clip_from_relative: mat4x4<f32>,
    relative_from_clip: mat4x4<f32>,
    cam_right: vec4<f32>,
    cam_up: vec4<f32>,
    viewport: vec4<f32>,
};

struct ParticleInstanceGpu {
    // xyz = section-relative position, w = radius
    pos_size: vec4<f32>,
    // rgb = linear HDR color (> 1.0 triggers bloom!), w = alpha
    color_alpha: vec4<f32>,
    // x = kind (0=smoke, 1=fireball, 2=ring, 3=spark, 4=voxel_clod), y = rot_rad, z = age_01, w = soft_fade_m
    info: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: VfxUniforms;
@group(0) @binding(1) var<storage, read> particles: array<ParticleInstanceGpu>;
@group(0) @binding(2) var depth_tex: texture_depth_2d;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color_alpha: vec4<f32>,
    @location(2) @interpolate(flat) info: vec4<f32>,
    @location(3) world_rel: vec3<f32>,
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
    let p = particles[inst_idx];
    let ca = cos(p.info.y);
    let sa = sin(p.info.y);
    let rc = vec2<f32>(c.x * ca - c.y * sa, c.x * sa + c.y * ca);
    let world_rel = p.pos_size.xyz + (u.cam_right.xyz * rc.x + u.cam_up.xyz * rc.y) * p.pos_size.w;

    var out: VsOut;
    out.clip_pos = u.clip_from_relative * vec4<f32>(world_rel, 1.0);
    out.uv = c * 0.5 + vec2<f32>(0.5, 0.5);
    out.color_alpha = p.color_alpha;
    out.info = p.info;
    out.world_rel = world_rel;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // Semi-pixelated 16x16 sprite quantization (Sector-0 pixel-art aesthetic).
    let q = (floor(in.uv * 16.0) + 0.5) / 16.0;
    let d = length((q - vec2<f32>(0.5, 0.5)) * 2.0);
    let kind = u32(in.info.x + 0.5);

    var shape = 0.0;
    var col = in.color_alpha.rgb;
    if (kind == 0u) {
        // Smoke puff
        shape = clamp((1.0 - d) * 1.45, 0.0, 1.0);
    } else if (kind == 1u) {
        // Fireball / muzzle flash: hot white-yellow core -> orange edge
        shape = clamp((1.0 - d * d) * 1.3, 0.0, 1.0);
        col = mix(col, col * 1.8, clamp(1.0 - d * 1.4, 0.0, 1.0));
    } else if (kind == 2u) {
        // Shockwave ring
        let ring = 1.0 - abs(d - 0.78) * 6.5;
        shape = clamp(ring, 0.0, 1.0);
    } else if (kind == 3u) {
        // Spark / tracer streak
        let ax = abs(q.x - 0.5) * 2.0;
        let ay = abs(q.y - 0.5) * 2.0;
        shape = clamp((1.0 - ax * 2.5) * (1.0 - ay), 0.0, 1.0);
    } else {
        // Voxel dirt clod: crisp pixel square
        shape = 1.0;
    }

    if (shape < 0.04) {
        discard;
    }

    // Soft depth fade in real world meters using inverse projection of Sector0DepthCopy.
    let dims = vec2<i32>(i32(u.viewport.x), i32(u.viewport.y));
    let px = clamp(vec2<i32>(in.clip_pos.xy), vec2<i32>(0), dims - vec2<i32>(1));
    let scene_d = textureLoad(depth_tex, px, 0);
    var soft = 1.0;
    if (scene_d > 0.00001 && in.info.w > 0.01) {
        let suv = in.clip_pos.xy / max(u.viewport.xy, vec2<f32>(1.0));
        let sndc = vec2<f32>(suv.x * 2.0 - 1.0, (1.0 - suv.y) * 2.0 - 1.0);
        let sp = u.relative_from_clip * vec4<f32>(sndc, scene_d, 1.0);
        let scene_rel = sp.xyz / max(abs(sp.w), 1e-5) * sign(sp.w);
        let sep_m = length(scene_rel - in.world_rel);
        soft = clamp(sep_m / max(in.info.w, 0.25), 0.0, 1.0);
    }

    let alpha = clamp(shape * in.color_alpha.w * soft, 0.0, 1.0);
    if (alpha < 0.02) {
        discard;
    }
    return vec4<f32>(col, alpha);
}
