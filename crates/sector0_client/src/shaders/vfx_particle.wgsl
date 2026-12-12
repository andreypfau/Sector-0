struct VfxUniforms {
    clip_from_relative: mat4x4<f32>,
    relative_from_clip: mat4x4<f32>,
    cam_right: vec4<f32>,
    cam_up: vec4<f32>,
    cam_pos_time: vec4<f32>,       // xyz = camera_offset, w = time_sec
    viewport: vec4<f32>,           // x = vp_w, y = vp_h
    fog_color_density: vec4<f32>,  // rgb = linear fog color, w = effective smoke fog density
};

struct ParticleInstanceGpu {
    // xyz = section-relative position, w = radius (half-width for directional ribbons)
    pos_size: vec4<f32>,
    // rgb = linear HDR color (> 1.0 triggers bloom), w = alpha
    color_alpha: vec4<f32>,
    // x = kind (0=smoke, 1=fireball, 2=ring, 3=spark, 4=voxel_clod, 5=tracer, 6=flame_jet),
    // y = rot_rad, z = age_01, w = soft_fade_m
    info: vec4<f32>,
    // xyz = world unit axis for directional ribbons (tracer / flame_jet), w = half_length_m (>0 enables ribbon)
    axis_len: vec4<f32>,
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

    var world_rel: vec3<f32>;
    if (p.axis_len.w > 0.001) {
        // View-aligned directional ribbon along axis_len.xyz (tracer streaks & muzzle flame fins).
        let axis = normalize(p.axis_len.xyz);
        let to_cam = normalize(u.cam_pos_time.xyz - p.pos_size.xyz);
        var side = cross(to_cam, axis);
        let side_len = length(side);
        if (side_len < 0.001) {
            side = u.cam_right.xyz;
        } else {
            side = side / side_len;
        }
        world_rel = p.pos_size.xyz + axis * (c.x * p.axis_len.w) + side * (c.y * p.pos_size.w);
    } else {
        let ca = cos(p.info.y);
        let sa = sin(p.info.y);
        let rc = vec2<f32>(c.x * ca - c.y * sa, c.x * sa + c.y * ca);
        world_rel = p.pos_size.xyz + (u.cam_right.xyz * rc.x + u.cam_up.xyz * rc.y) * p.pos_size.w;
    }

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
    let kind = u32(in.info.x + 0.5);
    let p = (in.uv - vec2<f32>(0.5, 0.5)) * 2.0;
    let d = length(p);
    let rot = in.info.y;
    let age_01 = in.info.z;

    var shape = 0.0;
    var col = in.color_alpha.rgb;

    if (kind == 0u) {
        // Smooth organic multi-lobe volumetric smoke puff (no blocky 16x16 stair-steps).
        let ang = atan2(p.y, p.x);
        let lobe = 1.0
            + 0.14 * sin(ang * 3.0 + rot * 1.3)
            + 0.09 * cos(ang * 5.0 - rot * 1.9 + age_01 * 2.5)
            + 0.06 * sin((p.x + p.y) * 4.5 + rot);
        let rd = d / max(lobe, 0.65);
        let radial = smoothstep(1.0, 0.12, rd);
        let core_wisp = 0.84 + 0.16 * sin(p.x * 5.2 + rot) * cos(p.y * 4.7 - rot);
        shape = clamp(radial * radial * core_wisp, 0.0, 1.0);
        // Subtle directional top-lit shading so overlapping smoke puffs read volumetrically.
        let top_shade = mix(0.76, 1.14, clamp(in.uv.y * 0.85 + 0.15, 0.0, 1.0));
        col = col * top_shade;

        // Analytical per-particle atmospheric fog (continuous across horizon & terrain).
        if (u.fog_color_density.w > 0.00001) {
            let part_dist = length(in.world_rel - u.cam_pos_time.xyz);
            let fog_amt = clamp((1.0 - exp(-part_dist * u.fog_color_density.w)) * 0.80, 0.0, 0.82);
            col = mix(col, u.fog_color_density.rgb, fog_amt);
        }
    } else if (kind == 1u) {
        // Additive smooth organic fireball / muzzle core glow (no rectangular edges).
        let ang = atan2(p.y, p.x);
        let petals = 1.0 + 0.18 * sin(ang * 5.0 + rot) * cos(ang * 3.0 - rot * 1.4);
        let rd = d / max(petals, 0.72);
        if (rd >= 1.0) {
            discard;
        }
        let edge_fade = smoothstep(1.0, 0.0, rd);
        shape = exp(-rd * rd * 3.4) * edge_fade;
        let hot_core = exp(-rd * rd * 10.0);
        col = mix(col, vec3<f32>(1.9, 1.65, 1.15) * max(col.r * 0.55, 1.0), hot_core);
    } else if (kind == 2u) {
        // Smooth expanding Gaussian shockwave ring (additive).
        let ring = exp(-pow((d - 0.76) * 7.2, 2.0)) * smoothstep(1.0, 0.82, d);
        shape = clamp(ring, 0.0, 1.0);
    } else if (kind == 3u) {
        // Smooth hot propellant spark streak (additive).
        let ax = abs(p.x);
        let ay = abs(p.y);
        shape = exp(-ax * ax * 10.0) * exp(-ay * ay * 3.2) * smoothstep(1.0, 0.75, max(ax, ay));
    } else if (kind == 5u) {
        // Velocity-aligned tracer needle (u along flight axis, v across width).
        let v_off = abs(in.uv.y - 0.5) * 2.0;
        let along = smoothstep(0.0, 0.22, in.uv.x) * smoothstep(1.0, 0.72, in.uv.x);
        let core = exp(-v_off * v_off * 9.0);
        shape = along * core * smoothstep(1.0, 0.65, v_off);
        col = mix(col, vec3<f32>(2.4, 2.1, 1.5) * max(col.r * 0.45, 1.0), exp(-v_off * v_off * 24.0) * along);
    } else if (kind == 6u) {
        // Directional muzzle flame jet / brake petal (teardrop plume along u=0..1, additive).
        let u_pos = in.uv.x;
        let v_off = abs(in.uv.y - 0.5) * 2.0;
        // Width envelope peaks near muzzle throat (u ~ 0.24) and tapers cleanly to tip (u = 1.0).
        let env = smoothstep(0.0, 0.16, u_pos) * pow(max(1.0 - u_pos, 0.0), 0.72);
        let flutter = 1.0 + 0.14 * sin(u_pos * 12.0 + rot) * sin(v_off * 4.0 - rot);
        let cross_w = v_off / max(env * flutter, 0.04);
        if (cross_w >= 1.0) {
            discard;
        }
        shape = exp(-cross_w * cross_w * 3.2) * smoothstep(1.0, 0.15, cross_w) * smoothstep(0.0, 0.10, u_pos);
        let hot = exp(-cross_w * cross_w * 11.0) * smoothstep(0.68, 0.08, u_pos);
        col = mix(col, vec3<f32>(2.2, 1.9, 1.3) * max(col.r * 0.5, 1.0), hot);
    } else {
        // Voxel dirt/debris clod: crisp pixel cube silhouette with subtle top shade.
        let edge = max(abs(p.x), abs(p.y));
        if (edge > 0.92) {
            discard;
        }
        shape = 1.0;
        col = col * mix(0.75, 1.15, in.uv.y);
    }

    if (shape < 0.015) {
        discard;
    }

    // Soft linear-distance depth fade against opaque geometry (continuous at horizon where scene_d == 0).
    let dims = vec2<i32>(i32(u.viewport.x), i32(u.viewport.y));
    let px = clamp(vec2<i32>(in.clip_pos.xy), vec2<i32>(0), dims - vec2<i32>(1));
    let scene_d = textureLoad(depth_tex, px, 0);
    var soft = 1.0;
    if (scene_d > 0.000001 && in.info.w > 0.01) {
        let suv = in.clip_pos.xy / max(u.viewport.xy, vec2<f32>(1.0));
        let sndc = vec2<f32>(suv.x * 2.0 - 1.0, (1.0 - suv.y) * 2.0 - 1.0);
        let sp = u.relative_from_clip * vec4<f32>(sndc, scene_d, 1.0);
        let scene_rel = sp.xyz / max(abs(sp.w), 1e-5) * sign(sp.w);
        let scene_dist = length(scene_rel - u.cam_pos_time.xyz);
        let part_dist = length(in.world_rel - u.cam_pos_time.xyz);
        let sep_m = max(scene_dist - part_dist, 0.0);
        soft = smoothstep(0.0, max(in.info.w, 0.25), sep_m);
    }

    let alpha = clamp(shape * in.color_alpha.w * soft, 0.0, 1.0);
    if (alpha < 0.012) {
        discard;
    }
    return vec4<f32>(col, alpha);
}
