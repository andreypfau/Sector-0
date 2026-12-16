struct DecalFrameUniforms {
    clip_from_relative: mat4x4<f32>,
    relative_from_clip: mat4x4<f32>,
    viewport: vec4<f32>,
};

struct DecalInstanceGpu {
    model_from_local: mat4x4<f32>,
    inv_model: mat4x4<f32>,
    // xyz = color tint (linear), w = alpha
    color_alpha: vec4<f32>,
    // x = kind (0=track, 1=scorch, 2=bullet_hole, 3=blood, 4=armor_hit, 5=snow_footprint, 6=bloody_track), y = seed, zw = reserved
    info: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: DecalFrameUniforms;
@group(0) @binding(1) var<storage, read> decals: array<DecalInstanceGpu>;
@group(0) @binding(2) var depth_tex: texture_depth_2d;
@group(0) @binding(3) var normal_tex: texture_2d<f32>;
@group(0) @binding(4) var light_tex: texture_2d<f32>;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) @interpolate(flat) inst_idx: u32,
};

@vertex
fn vs_main(@location(0) unit_pos: vec3<f32>, @builtin(instance_index) inst_idx: u32) -> VsOut {
    let d = decals[inst_idx];
    let rel_pos = d.model_from_local * vec4<f32>(unit_pos, 1.0);
    var out: VsOut;
    out.clip_pos = u.clip_from_relative * rel_pos;
    out.inst_idx = inst_idx;
    return out;
}

fn sign_not_zero(v: vec2<f32>) -> vec2<f32> {
    return select(vec2<f32>(-1.0), vec2<f32>(1.0), v >= vec2<f32>(0.0));
}

fn octahedral_decode(e: vec2<f32>) -> vec3<f32> {
    let z = 1.0 - abs(e.x) - abs(e.y);
    let xy = select(e, (1.0 - abs(e.yx)) * sign_not_zero(e), z < 0.0);
    return normalize(vec3<f32>(xy, z));
}

fn hash2(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(127.1, 311.7))) * 43758.5453);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let dims = vec2<i32>(i32(u.viewport.x), i32(u.viewport.y));
    let px = clamp(vec2<i32>(in.clip_pos.xy), vec2<i32>(0), dims - vec2<i32>(1));
    let rev_depth = textureLoad(depth_tex, px, 0);
    if (rev_depth <= 0.00001) {
        discard;
    }

    let uv = in.clip_pos.xy / max(u.viewport.xy, vec2<f32>(1.0));
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0);
    let p = u.relative_from_clip * vec4<f32>(ndc, rev_depth, 1.0);
    let world_rel = p.xyz / max(abs(p.w), 1e-5) * sign(p.w);

    let d = decals[in.inst_idx];
    let local = (d.inv_model * vec4<f32>(world_rel, 1.0)).xyz;
    if (abs(local.x) > 0.5 || abs(local.y) > 0.5 || abs(local.z) > 0.5) {
        discard;
    }

    // Reject steep cliff walls so ground decals never smear vertically.
    let gnorm = octahedral_decode(textureLoad(normal_tex, px, 0).xy);
    let decal_up = normalize((d.model_from_local * vec4<f32>(0.0, 1.0, 0.0, 0.0)).xyz);
    if (dot(gnorm, decal_up) < 0.45) {
        discard;
    }

    // Pixel-art quantized 16x16 procedural decal patterns.
    let duv = local.xz + vec2<f32>(0.5, 0.5);
    let q = floor(duv * 16.0) / 16.0;
    let c = q - vec2<f32>(0.5, 0.5);
    let r = length(c) * 2.0;
    let kind = u32(d.info.x + 0.5);
    var mask = 0.0;
    var color = d.color_alpha.rgb;

    if (kind == 0u) {
        // TrackMark: pixel chevron bars.
        let bar = step(0.35, fract(q.y * 8.0));
        mask = bar * step(abs(c.x), 0.44);
    } else if (kind == 1u) {
        // ScorchCrater: irregular seeded soot patch with radial blast-ray streaks & charred core.
        let n = hash2(q * 16.0 + vec2<f32>(d.info.y, 1.0));
        let ang = atan2(c.y, c.x);
        let rays = 0.5 + 0.5 * sin(ang * 5.0 + d.info.y * 3.1) * cos(ang * 3.0 - d.info.y * 1.9);
        let stretch = 0.78 + 0.32 * rays + 0.24 * n;
        mask = clamp(1.0 - r / stretch, 0.0, 1.0);
        let core = smoothstep(0.55, 0.08, r);
        color = mix(color * (1.25 - 0.35 * n), vec3<f32>(0.010, 0.008, 0.007), core * 0.78);
    } else if (kind == 2u) {
        // BulletHole: jagged seeded 16x16 pixel chip/spall crater with dark bore & cracked rim.
        let n = hash2(q * 16.0 + vec2<f32>(d.info.y * 1.7, 2.3));
        let ang = atan2(c.y, c.x);
        let crack = abs(sin(ang * 3.0 + d.info.y * 2.1)) * abs(cos(ang * 2.0 - d.info.y * 1.3));
        let outer = 0.68 + (n - 0.5) * 0.28 + step(0.62, crack) * 0.18;
        let bore = 0.34 + (n - 0.5) * 0.10;
        mask = step(r, outer);
        if (r > bore) {
            color = color * 2.15 + vec3<f32>(0.045, 0.042, 0.038);
            mask = mask * select(0.68, 0.92, r < bore + 0.16);
        } else {
            color = color * 0.42;
        }
    } else if (kind == 4u) {
        // ArmorHitDecal: dark punched core + raised bright metallic burr & scorched pixel halo.
        let n = hash2(q * 16.0 + vec2<f32>(d.info.y * 2.9, 5.1));
        let outer = 0.74 + (n - 0.5) * 0.22;
        let burr = 0.48 + (n - 0.5) * 0.08;
        let bore = 0.30 + (n - 0.5) * 0.06;
        mask = step(r, outer);
        if (r <= bore) {
            color = vec3<f32>(0.02, 0.02, 0.025);
        } else if (r <= burr) {
            color = vec3<f32>(0.36, 0.34, 0.31) * (0.85 + 0.30 * n);
        } else {
            color = vec3<f32>(0.05, 0.045, 0.04);
            mask = mask * 0.58;
        }
    } else if (kind == 5u) {
        // SnowFootprint: crisp 12x16 pixel-art left/right boot sole (+Z = toe forward).
        let right = select(-1.0, 1.0, d.info.y >= 0.0);
        let sx = select(1.0 - duv.x, duv.x, right > 0.0);
        let gx = floor(sx * 12.0) / 12.0 - 0.5;
        let gy = floor(duv.y * 16.0) / 16.0;
        let heel = step(0.10, gy) * step(gy, 0.38) * step(abs(gx + 0.02), 0.25);
        let arch = step(0.38, gy) * step(gy, 0.52) * step(abs(gx - 0.04), 0.17);
        let fore = step(0.52, gy) * step(gy, 0.80) * step(abs(gx), 0.29);
        let toe = step(0.80, gy) * step(gy, 0.92) * step(abs(gx + 0.02), 0.19);
        let sole = clamp(heel + arch + fore + toe, 0.0, 1.0);
        let tread = 0.82 + 0.18 * step(0.5, fract(gy * 8.0));
        let depth = mix(0.76, 1.0, sole * tread);
        mask = sole * depth;
        color = color * mix(0.85, 1.08, 1.0 - gy * 0.35);
    } else if (kind == 6u) {
        // BloodyTrackMark: 16x16 pixelated tank-track chevron/grouser cleats with jagged
        // wet-to-dried blood smears concentrated along cleat ribs and outer edges.
        let chev_y = q.y + abs(c.x) * 0.28;
        let cleat_rib = step(0.42, fract(chev_y * 4.0));
        let in_track = step(abs(c.x), 0.44);
        let center_split = 1.0 - step(abs(c.x), 0.055) * 0.55;
        let outer_edge = smoothstep(0.24, 0.44, abs(c.x)) * in_track;
        let n1 = hash2(q * 16.0 + vec2<f32>(d.info.y * 3.7, 7.1));
        let n2 = hash2(vec2<f32>(floor(duv.x * 16.0), floor(duv.y * 4.0)) + vec2<f32>(d.info.y * 1.9, 11.3));
        let end_taper = 1.0 - smoothstep(0.42, 0.50, abs(c.y)) * (0.28 + 0.30 * n1);
        let rib_blood = cleat_rib * in_track * center_split * (0.90 + 0.10 * n1);
        let valley_smear = (1.0 - cleat_rib) * in_track * step(0.42, n2 * 0.7 + outer_edge * 0.55) * (0.62 + 0.28 * n1);
        let edge_smear = step(0.32, abs(c.x)) * step(abs(c.x), 0.49) * step(0.38, n1 + cleat_rib * 0.35) * 0.92;
        mask = clamp(max(max(rib_blood, valley_smear), edge_smear) * end_taper, 0.0, 1.0);
        let clot_shade = mix(1.18, 0.94, cleat_rib * (0.45 + 0.45 * n1));
        let smear_lift = mix(1.05, 1.28, outer_edge * (1.0 - cleat_rib * 0.35));
        color = color * clot_shade * smear_lift;
    } else {
        // BloodDecal: pixelated organic splatter.
        let n = hash2(q * 16.0 + vec2<f32>(d.info.y, 3.0));
        mask = step(r + n * 0.45, 0.95);
    }

    let alpha = mask * d.color_alpha.w;
    if (alpha < 0.04) {
        discard;
    }
    // Shade decals with the surface G-buffer lightmap so bullet holes & armor hits blend naturally in dark rooms.
    let light_gb = textureLoad(light_tex, px, 0);
    let block_l = clamp(light_gb.g / 240.0, 0.0, 1.0);
    let sky_l = clamp(light_gb.b / 240.0, 0.0, 1.0);
    let day = clamp(u.viewport.z, 0.0, 1.0);
    let lit = vec3<f32>(0.003)
        + vec3<f32>(0.94, 0.98, 1.04) * pow(sky_l, 1.45) * mix(0.045, 0.96, day)
        + vec3<f32>(1.12, 0.84, 0.52) * pow(block_l, 1.7) * 0.95;
    return vec4<f32>(color * min(lit, vec3<f32>(1.35)), alpha);
}
