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
        // TrackMark: crisp 16x16 chevron / tank-grouser double-bar tread links with subtle edge wear.
        let cx = q.x + 0.03125 - 0.5;
        let cy = q.y + 0.03125 - 0.5;
        let ax = abs(cx);
        let in_track = step(ax, 0.44);
        let center_gap = 1.0 - step(ax, 0.065) * 0.72;
        let chev_y = q.y + ax * 0.36;
        let phase = fract(chev_y * 4.0);
        let primary_lug = step(0.18, phase) * step(phase, 0.52);
        let secondary_rib = step(0.66, phase) * step(phase, 0.86) * 0.72;
        let tread = max(primary_lug, secondary_rib);
        let n = hash2(q * 16.0 + vec2<f32>(d.info.y * 0.73, 4.1));
        let edge_wear = (1.0 - smoothstep(0.30, 0.45, ax) * (0.20 + 0.32 * n))
            * (1.0 - smoothstep(0.36, 0.50, abs(cy)) * 0.38);
        let valley_press = in_track * (1.0 - tread) * 0.22 * (0.75 + 0.25 * n);
        mask = clamp((tread * in_track * center_gap * (0.86 + 0.14 * n) + valley_press) * edge_wear, 0.0, 1.0);
        color = color * mix(1.18, 0.82, primary_lug * (0.75 + 0.25 * n));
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
        // BulletHole: 4 distinct seeded 16x16 bullet-hole / spall silhouettes with dark recessed core & bright spall rim.
        let cc = q + vec2<f32>(0.03125, 0.03125) - vec2<f32>(0.5, 0.5);
        let rr = length(cc) * 2.0;
        let s01 = fract(abs(d.info.y));
        let variant = u32(floor(s01 * 4.0)) & 3u;
        let n = hash2(q * 16.0 + vec2<f32>(s01 * 17.3, 2.3));
        let ang = atan2(cc.y, cc.x);
        if (variant == 0u) {
            // 0: Round crater with 5-ray star cracks.
            let sc = abs(cos(ang * 2.5 + s01 * 6.283));
            let star = sc * sc * sc;
            let bore = 0.28 + (n - 0.5) * 0.08;
            let rim = 0.52 + (n - 0.5) * 0.14;
            let crack_reach = rim + star * 0.34;
            if (rr <= bore) {
                color = color * 0.30;
                mask = 0.96;
            } else if (rr <= rim) {
                color = color * 2.25 + vec3<f32>(0.055, 0.052, 0.048);
                mask = 0.88;
            } else if (rr <= crack_reach && star > 0.42) {
                color = color * 0.55;
                mask = 0.72;
            }
        } else if (variant == 1u) {
            // 1: Oblique gouge / ricochet graze.
            let er = length(vec2<f32>(cc.x * 1.15, cc.y * 2.55)) * 2.0;
            let bore_r = length(vec2<f32>((cc.x + 0.08) * 1.5, cc.y * 3.0)) * 2.0;
            let outer = 0.86 + (n - 0.5) * 0.22;
            if (bore_r <= 0.42 + (n - 0.5) * 0.10) {
                color = color * 0.32;
                mask = 0.94;
            } else if (er <= outer) {
                color = color * 2.35 + vec3<f32>(0.060, 0.056, 0.050);
                mask = select(0.58, 0.86, er < outer - 0.18);
            }
        } else if (variant == 2u) {
            // 2: Jagged asymmetric spall chip.
            let chip_lobe = 0.5 + 0.5 * sin(ang * 3.0 + s01 * 9.1) * cos(ang * 2.0 - s01 * 4.7);
            let outer = 0.56 + chip_lobe * 0.28 + (n - 0.5) * 0.24;
            let bore = 0.24 + chip_lobe * 0.12 + (n - 0.5) * 0.08;
            if (rr <= bore) {
                color = color * 0.28;
                mask = 0.96;
            } else if (rr <= outer) {
                color = color * 2.15 + vec3<f32>(0.050, 0.047, 0.043);
                mask = select(0.64, 0.90, rr < bore + 0.18);
            }
        } else {
            // 3: Multi-crack concrete pit with pulverized spall speckles.
            let cr1 = smoothstep(0.90, 0.98, abs(cos(ang * 2.0 + s01 * 5.3)));
            let cr2 = smoothstep(0.92, 0.99, abs(sin(ang * 3.0 - s01 * 7.1)));
            let cracks = max(cr1, cr2);
            let bore = 0.26 + (n - 0.5) * 0.08;
            let rim = 0.48 + (n - 0.5) * 0.16;
            let halo = 0.82 + (n - 0.5) * 0.18;
            if (rr <= bore) {
                color = color * 0.26;
                mask = 0.98;
            } else if (rr <= rim) {
                color = color * 2.30 + vec3<f32>(0.058, 0.055, 0.050);
                mask = 0.86;
            } else if (rr <= halo && cracks > 0.35) {
                color = color * 0.46;
                mask = 0.76 * cracks;
            } else if (rr <= halo && n > 0.62) {
                color = color * 1.85 + vec3<f32>(0.040, 0.038, 0.035);
                mask = 0.42;
            }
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
