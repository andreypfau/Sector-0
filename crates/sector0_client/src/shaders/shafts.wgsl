// Prefix of PostFinalUniforms. Project the actual sun, independent of the
// minimum shadow-casting elevation and night-time switch to the moon.
struct Camera {
    relative_from_clip: mat4x4<f32>,
    camera_world_y_time: vec4<f32>,
    camera_offset_pad: vec4<f32>,
    sun_screen_dir: vec4<f32>,
    sun_shape: vec4<f32>, // xy = projected disc radii, z = shadow integration
};

struct ShadowAtlasUniforms {
    sun_vp: array<mat4x4<f32>, 2>,
    sun_splits: vec4<f32>,         // x = c0_r, y = c1_r, z = cascade_count, w = spot_count
    spot_vp: array<mat4x4<f32>, 4>,
    tile_uv_bounds: array<vec4<f32>, 6>,
    sun_dir_enabled: vec4<f32>,    // xyz = clamped sun_dir, w = enabled
    focus_relative: vec4<f32>,     // xyz = ground focus, w = cached terrain coverage
};

@group(0) @binding(0) var<uniform> u: Camera;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var source_tex: texture_2d<f32>; // HDR in fs_disc, its 1x1 result in fs_main
@group(0) @binding(3) var<uniform> atlas: ShadowAtlasUniforms;
@group(0) @binding(4) var shadow_map: texture_depth_2d;
@group(0) @binding(5) var shadow_cmp: sampler_comparison;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    let uv = vec2<f32>(f32((idx << 1u) & 2u), f32(idx & 2u));
    var out: VsOut;
    out.pos = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    out.uv = uv;
    return out;
}

fn pixel(uv: vec2<f32>) -> vec2<i32> {
    let dim = vec2<i32>(textureDimensions(depth_tex));
    return clamp(vec2<i32>(uv * vec2<f32>(dim)), vec2<i32>(0), dim - 1);
}

// A dense, fixed pattern across the disc averages cutout leaves. Clouds have
// no scene depth, but reduce solar radiance in the HDR colour attachment.
// The entire image shares this value. Evaluate just once, independently
// of viewport size and of the reduced-resolution integration pass.
@fragment
fn fs_disc(in: VsOut) -> @location(0) f32 {
    var total = 0.0;
    var inside = 0.0;
    // 11x11 grid covers the same solar disc aperture 8x faster than 31x31 on a single thread.
    // Ignore out-of-viewport samples so turning slightly away from the sun never clamps onto
    // an arbitrary border wall and pops shafts on/off.
    for (var y = -5; y <= 5; y++) {
        for (var x = -5; x <= 5; x++) {
            let at = u.sun_screen_dir.xy + vec2<f32>(f32(x), f32(y)) * (u.sun_shape.xy * 0.18);
            if (at.x >= 0.0 && at.x <= 1.0 && at.y >= 0.0 && at.y <= 1.0) {
                let xy = pixel(at);
                let col = textureLoad(source_tex, xy, 0);
                // Ignore 1P foreground scope bezel / weapon pixels (`col.a >= 2.0`) so looking
                // at the sun through a magnified optic never crushes disc visibility to zero.
                if (col.a >= 2.0) {
                    continue;
                }
                inside += 1.0;
                if (textureLoad(depth_tex, xy, 0) <= 0.000001) {
                    let radiance = dot(col.rgb, vec3<f32>(0.21, 0.72, 0.07));
                    let trans = clamp(col.a, 0.0, 1.0);
                    total += (0.18 + 0.82 * smoothstep(0.35, 1.1, radiance)) * trans;
                }
            }
        }
    }
    let measured = select(0.58, total / max(inside, 1.0), inside > 0.5);
    let edge = min(
        min(u.sun_screen_dir.x, 1.0 - u.sun_screen_dir.x),
        min(u.sun_screen_dir.y, 1.0 - u.sun_screen_dir.y),
    );
    let on_screen = smoothstep(-0.08, 0.08, edge);
    // Smoothly transition off-screen disc visibility to a soft sky-scattering floor instead of snapping.
    return mix(0.58 * u.sun_shape.w, measured, on_screen);
}

fn sky_coverage(uv: vec2<f32>) -> f32 {
    let p = max(pixel(uv) - vec2<i32>(1), vec2<i32>(0));
    let far = vec2<i32>(textureDimensions(depth_tex)) - 1;
    let a = textureLoad(depth_tex, p, 0);
    let b = textureLoad(depth_tex, min(p + vec2<i32>(2,0), far), 0);
    let c = textureLoad(depth_tex, min(p + vec2<i32>(0,2), far), 0);
    let d = textureLoad(depth_tex, min(p + vec2<i32>(2), far), 0);
    return dot(select(vec4<f32>(0.0), vec4<f32>(0.25), vec4<f32>(a,b,c,d) <= vec4<f32>(0.000001)), vec4<f32>(1.0));
}

fn ign_shaft(px: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(px, vec2<f32>(0.06711056, 0.00583715))));
}

fn projected_beam(uv: vec2<f32>, to_sun: vec2<f32>, jitter: f32) -> f32 {
    var energy = 0.0;
    var weight_sum = 0.0;
    for (var i = 0; i < 10; i++) {
        let t = (f32(i) + jitter) / 10.0;
        let p = uv + to_sun * (t * 0.93);
        let w = 1.4 - 0.8 * t;
        // Treat samples outside the screen softly as open sky rather than border-clamped walls.
        let in_screen = p.x >= 0.0 && p.x <= 1.0 && p.y >= 0.0 && p.y <= 1.0;
        let sky = select(0.45, sky_coverage(p), in_screen);
        energy += sky * w;
        weight_sum += w;
    }
    return energy / max(weight_sum, 1.0);
}

// Integrate only the air between the eye and the first visible surface.
// Stop inside the near cascade, before its moving boundary.
fn scattered(uv: vec2<f32>, jitter: f32) -> f32 {
    let d = textureLoad(depth_tex, pixel(uv), 0);
    let h = u.relative_from_clip * vec4<f32>(uv*vec2<f32>(2.0,-2.0)+vec2<f32>(-1.0,1.0),d,1.0);
    let offset = h.xyz - u.camera_offset_pad.xyz * h.w;
    let ray = normalize(offset);
    let limit = min(32.0, atlas.sun_splits.x * 0.72);
    let distance = min(limit, length(offset) / max(abs(h.w),0.00001));
    let bounds = atlas.tile_uv_bounds[0];
    let texel = 1.0 / vec2<f32>(textureDimensions(shadow_map));
    let base = atlas.sun_vp[0] * vec4<f32>(u.camera_offset_pad.xyz,1.0);
    let step = atlas.sun_vp[0] * vec4<f32>(ray * distance,0.0);
    var lit = 0.0;
    for (var i = 0; i < 10; i++) {
        let f = (f32(i) + jitter) / 10.0;
        let pos = base + step*f;
        let ndc = pos.xyz / pos.w;
        let local = ndc.xy*vec2<f32>(0.5,-0.5)+0.5;
        let coord = clamp(mix(bounds.xy-texel,bounds.zw+texel,local),bounds.xy,bounds.zw);
        let edge = max(abs(ndc.x), abs(ndc.y));
        let sample = textureSampleCompareLevel(shadow_map,shadow_cmp,coord,ndc.z-0.0003);
        lit += mix(sample,1.0,smoothstep(0.85,1.0,edge)) * (1.4-0.8*f);
    }
    return lit * (1.0-exp(-distance*0.085)) / 10.0;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) f32 {
    let to_sun = u.sun_screen_dir.xy - in.uv;
    let dims = vec2<f32>(textureDimensions(depth_tex));
    let radius = length(to_sun * vec2<f32>(dims.x / dims.y, 1.0));
    let disc_vis = textureLoad(source_tex, vec2<i32>(0), 0).r;
    let radial_gate = disc_vis * exp(-1.35 * radius);
    let csm_enabled = u.sun_shape.z > 0.5 && atlas.sun_dir_enabled.w > 0.5 && atlas.sun_splits.z > 0.5;
    let csm_gate = select(0.0, 0.55 * u.sun_shape.w * exp(-0.85 * radius), csm_enabled);
    if (max(radial_gate, csm_gate) < 0.001) { return 0.0; }
    let jitter = ign_shaft(in.pos.xy);
    let proj = radial_gate * projected_beam(in.uv, to_sun, jitter);
    if (csm_enabled) {
        let vol = max(radial_gate, csm_gate) * scattered(in.uv, jitter);
        return mix(proj, vol, 0.72);
    }
    return proj;
}
