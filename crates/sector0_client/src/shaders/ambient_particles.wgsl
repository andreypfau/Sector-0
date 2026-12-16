struct AmbientParticleUniforms {
    clip_from_relative: mat4x4<f32>,
    relative_from_clip: mat4x4<f32>,
    cam_right_mote: vec4<f32>, // xyz = cam_right, w = mote_alpha_scale
    cam_up_sec_y: vec4<f32>,   // xyz = cam_up, w = camera_section.y * 16
    cam_pos_time: vec4<f32>,   // xyz = camera_offset, w = time_sec
    cam_mod_travel: vec4<f32>, // xyz = cam_world mod 3360, w = wind_travel mod 3360
    wind_weather: vec4<f32>,   // x = wind_x, y = wind_z, z = wind_sec, w = snow_cover
    env_params: vec4<f32>,     // x = day_factor, y = rain, z = bird_base_y, w = combat_intensity
    roof_vp: vec4<f32>,        // x = roof_rel_origin_x, y = roof_rel_origin_z, z = vp_w, w = vp_h
    fog_cell: vec4<f32>,       // rgb = linear fog/horizon tint, w = roof_cell_blocks
    layer_ends: vec4<u32>,     // [end0, end1, end2, end3]
};

struct ShadowAtlasUniforms {
    sun_vp: array<mat4x4<f32>, 3>,
    sun_splits: vec4<f32>,
    spot_vp: array<mat4x4<f32>, 4>,
    tile_uv_bounds: array<vec4<f32>, 7>,
    sun_dir_enabled: vec4<f32>,
    focus_relative: vec4<f32>,
    far_params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: AmbientParticleUniforms;
@group(0) @binding(1) var<uniform> shadow_u: ShadowAtlasUniforms;
@group(0) @binding(2) var depth_tex: texture_depth_2d;
@group(0) @binding(3) var roof_tex: texture_2d<f32>;
@group(0) @binding(4) var shadow_atlas: texture_depth_2d;
@group(0) @binding(5) var shadow_cmp: sampler_comparison;
@group(0) @binding(6) var smoke_occl_tex: texture_2d<f32>;
@group(0) @binding(7) var smoke_occl_samp: sampler;

const TAU: f32 = 6.28318530718;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color_alpha: vec4<f32>,
    @location(2) world_rel: vec3<f32>,
    @location(3) @interpolate(flat) layer: u32,
    @location(4) @interpolate(flat) misc: vec3<f32>, // x = flap/variant, y = soft_fade_m, z = seed
};

fn collapsed_vertex() -> VsOut {
    var out: VsOut;
    out.clip_pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    out.uv = vec2<f32>(0.0);
    out.color_alpha = vec4<f32>(0.0);
    out.world_rel = vec3<f32>(0.0);
    out.layer = 0u;
    out.misc = vec3<f32>(0.0);
    return out;
}

fn pcg_u32(v_in: u32) -> u32 {
    let state = v_in * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn hash4_u32(idx: u32, salt: u32) -> vec4<f32> {
    let h0 = pcg_u32(idx ^ (salt * 1597334677u));
    let h1 = pcg_u32(h0 ^ 0x9e3779b9u);
    let h2 = pcg_u32(h1 ^ 0x85ebca6bu);
    let h3 = pcg_u32(h2 ^ 0xc2b2ae35u);
    let inv = 1.0 / 16777216.0;
    return vec4<f32>(
        f32(h0 & 0x00FFFFFFu) * inv,
        f32(h1 & 0x00FFFFFFu) * inv,
        f32(h2 & 0x00FFFFFFu) * inv,
        f32(h3 & 0x00FFFFFFu) * inv,
    );
}

fn wrap_around_cam(world_seed: vec3<f32>, cam_mod: vec3<f32>, box_size: vec3<f32>) -> vec3<f32> {
    let d = world_seed - cam_mod;
    return d - box_size * floor(d / box_size + vec3<f32>(0.5));
}

fn sample_surface_y(pos_rel: vec3<f32>) -> f32 {
    let step = max(u.fog_cell.w, 1.0);
    let g = floor((pos_rel.xz - u.roof_vp.xy) / step);
    if (g.x < 0.0 || g.x >= 32.0 || g.y < 0.0 || g.y >= 32.0) {
        return -1000.0;
    }
    return textureLoad(roof_tex, vec2<i32>(i32(g.x), i32(g.y)), 0).r;
}

fn is_under_roof(pos_rel: vec3<f32>, world_y: f32) -> bool {
    let roof_y = sample_surface_y(pos_rel);
    return roof_y > -500.0 && world_y < roof_y - 0.35;
}

fn sample_sun_c0_1tap(pos_rel: vec3<f32>) -> f32 {
    if (shadow_u.sun_dir_enabled.w < 0.5 || shadow_u.sun_splits.z < 0.5) {
        return 1.0;
    }
    let clip = shadow_u.sun_vp[0] * vec4<f32>(pos_rel, 1.0);
    if (clip.w <= 1e-4) {
        return 1.0;
    }
    let ndc = clip.xyz / clip.w;
    if (ndc.x < -1.0 || ndc.x > 1.0 || ndc.y < -1.0 || ndc.y > 1.0 || ndc.z <= 0.0 || ndc.z >= 1.0) {
        return 1.0;
    }
    let bounds = shadow_u.tile_uv_bounds[0];
    let atlas_dims = max(vec2<f32>(textureDimensions(shadow_atlas)), vec2<f32>(1.0));
    let one_texel = vec2<f32>(1.0) / atlas_dims;
    let local_uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let base_uv = clamp(
        mix(bounds.xy - one_texel, bounds.zw + one_texel, local_uv),
        bounds.xy,
        bounds.zw,
    );
    return textureSampleCompareLevel(
        shadow_atlas,
        shadow_cmp,
        base_uv,
        clamp(ndc.z - 0.0006, 0.0, 1.0),
    );
}

@vertex
fn vs_main(
    @builtin(vertex_index) vid: u32,
    @builtin(instance_index) inst_idx: u32,
) -> VsOut {
    if (inst_idx >= u.layer_ends.w) {
        return collapsed_vertex();
    }

    let corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    let c = corners[vid % 6u];

    let cam_pos = u.cam_pos_time.xyz;
    let time = u.cam_pos_time.w;
    let cam_mod = u.cam_mod_travel.xyz;
    let travel = u.cam_mod_travel.w;
    let wind_vec = u.wind_weather.xy;
    let wind_sec = u.wind_weather.z;
    let snow_cover = u.wind_weather.w;
    let day_factor = u.env_params.x;
    let rain = u.env_params.y;
    let combat_intensity = u.env_params.w;

    var layer = 3u;
    if (inst_idx < u.layer_ends.x) {
        layer = 0u;
    } else if (inst_idx < u.layer_ends.y) {
        layer = 1u;
    } else if (inst_idx < u.layer_ends.z) {
        layer = 2u;
    }

    var pos_rel = vec3<f32>(0.0);
    var half_size = vec2<f32>(0.03);
    var rot_rad = 0.0;
    var color = vec3<f32>(1.0);
    var alpha = 0.0;
    var misc = vec3<f32>(0.0, 0.35, 0.0);

    if (layer == 0u) {
        // Layer 0: Sunbeam dust motes / pollen (24x12x24 m volume, 1-tap C0 sun visibility).
        let day_fade = smoothstep(0.15, 0.42, day_factor);
        let rain_fade = 1.0 - smoothstep(0.15, 0.65, rain);
        let env_vis = day_fade * rain_fade * u.cam_right_mote.w;
        if (env_vis < 0.01) {
            return collapsed_vertex();
        }
        let h = hash4_u32(inst_idx, 101u);
        let box_sz = vec3<f32>(24.0, 12.0, 24.0);
        let drift_xz = vec2<f32>(0.8, 0.6) * (travel * 0.25);
        let bob = vec3<f32>(
            sin(time * 0.65 + h.w * TAU) * 0.35 + wind_vec.x * 0.08,
            sin(time * 0.45 + h.x * TAU) * 0.42 + cos(time * 0.27 + h.z * TAU) * 0.22,
            cos(time * 0.58 + h.y * TAU) * 0.35 + wind_vec.y * 0.08,
        );
        let wrapped = wrap_around_cam(
            h.xyz * box_sz + vec3<f32>(drift_xz.x, 0.0, drift_xz.y),
            cam_mod,
            box_sz,
        ) + bob;
        pos_rel = cam_pos + wrapped;
        let world_y = u.cam_up_sec_y.w + pos_rel.y;
        let surface_y = sample_surface_y(pos_rel);
        if (surface_y > -500.0 && world_y < surface_y - 0.35) {
            return collapsed_vertex();
        }
        // Anchor altitude fade to the cached surface beneath the particle (fallback env_params.z)
        // so high aerial viewpoints (Y+27) never float lens dust in open midair.
        let ground_y = select(u.env_params.z, min(surface_y, u.env_params.z + 4.0), surface_y > -500.0);
        let alt_above = world_y - ground_y;
        let ground_fade = 1.0 - smoothstep(7.0, 13.0, alt_above);
        if (ground_fade < 0.01) {
            return collapsed_vertex();
        }
        let lit = sample_sun_c0_1tap(pos_rel);
        if (lit < 0.5) {
            return collapsed_vertex();
        }
        let dist_cam = length(wrapped);
        let dist_fade = smoothstep(1.2, 2.8, dist_cam) * (1.0 - smoothstep(8.5, 11.8, dist_cam));
        if (dist_fade < 0.01) {
            return collapsed_vertex();
        }
        let sz = 0.020 + 0.018 * h.w;
        half_size = vec2<f32>(sz, sz);
        let shimmer = 0.78 + 0.42 * (0.5 + 0.5 * sin(time * 2.4 + h.w * TAU));
        color = vec3<f32>(1.45, 1.24, 0.78) * shimmer;
        alpha = 0.46 * env_vis * dist_fade * ground_fade;
        misc = vec3<f32>(h.w, 0.35, h.x);
    } else if (layer == 1u) {
        // Layer 1: Wind-advected leaves / dry dust (32x14x32 m volume).
        let h = hash4_u32(inst_idx, 211u);
        let box_sz = vec3<f32>(32.0, 14.0, 32.0);
        let drift_xz = vec2<f32>(0.8, 0.6) * travel;
        let fall_y = -time * (0.36 + 0.26 * h.w);
        let flutter = vec3<f32>(
            sin(wind_sec * 2.1 + h.x * TAU) * (0.45 + 0.12 * abs(wind_vec.x)),
            sin(wind_sec * 1.7 + h.y * TAU) * 0.35,
            cos(wind_sec * 1.9 + h.z * TAU) * (0.45 + 0.12 * abs(wind_vec.y)),
        );
        let wrapped = wrap_around_cam(
            h.xyz * box_sz + vec3<f32>(drift_xz.x, fall_y, drift_xz.y),
            cam_mod,
            box_sz,
        ) + flutter;
        pos_rel = cam_pos + wrapped;
        let world_y = u.cam_up_sec_y.w + pos_rel.y;
        let surface_y = sample_surface_y(pos_rel);
        if (surface_y > -500.0 && world_y < surface_y - 0.35) {
            return collapsed_vertex();
        }
        let ground_y = select(u.env_params.z, min(surface_y, u.env_params.z + 4.0), surface_y > -500.0);
        let alt_above = world_y - ground_y;
        let ground_fade = 1.0 - smoothstep(7.0, 13.0, alt_above);
        if (ground_fade < 0.01) {
            return collapsed_vertex();
        }
        let dist_cam = length(wrapped);
        let dist_fade = smoothstep(1.5, 3.2, dist_cam) * (1.0 - smoothstep(11.5, 15.2, dist_cam));
        if (dist_fade < 0.01) {
            return collapsed_vertex();
        }
        let is_leaf = h.w > 0.45 && snow_cover < 0.65;
        let base_sz = select(0.022 + 0.016 * h.x, 0.040 + 0.028 * h.x, is_leaf);
        let squash = select(1.0, 0.45 + 0.55 * abs(cos(wind_sec * 3.1 + h.y * TAU)), is_leaf);
        half_size = vec2<f32>(base_sz, base_sz * squash);
        rot_rad = wind_sec * (1.6 + 2.0 * h.w) + h.x * TAU;
        let lit_scale = 0.16 + 0.84 * day_factor;
        let leaf_col = mix(vec3<f32>(0.16, 0.24, 0.09), vec3<f32>(0.32, 0.22, 0.10), h.y);
        let dust_col = mix(vec3<f32>(0.28, 0.25, 0.20), vec3<f32>(0.58, 0.62, 0.68), snow_cover);
        let base_col = select(dust_col, leaf_col, is_leaf) * lit_scale;
        color = mix(base_col, u.fog_cell.rgb, clamp(dist_cam / 55.0, 0.0, 0.35));
        alpha = select(0.36, 0.74, is_leaf) * dist_fade * ground_fade * (1.0 - 0.35 * rain);
        misc = vec3<f32>(select(0.2, 0.8, is_leaf), 0.35, h.z);
    } else if (layer == 2u) {
        // Layer 2: Combat ash & glowing HDR embers driven by combat_haze / blast_dust_veil.
        if (combat_intensity < 0.01) {
            return collapsed_vertex();
        }
        let h = hash4_u32(inst_idx, 317u);
        let box_sz = vec3<f32>(28.0, 14.0, 28.0);
        let drift_xz = vec2<f32>(0.8, 0.6) * (travel * 0.5);
        let rise_y = time * (0.65 + 0.85 * h.w);
        let wobble = vec3<f32>(
            sin(time * 2.6 + h.y * TAU) * 0.42 + wind_vec.x * 0.12,
            0.0,
            cos(time * 2.3 + h.z * TAU) * 0.42 + wind_vec.y * 0.12,
        );
        let wrapped = wrap_around_cam(
            h.xyz * box_sz + vec3<f32>(drift_xz.x, rise_y, drift_xz.y),
            cam_mod,
            box_sz,
        ) + wobble;
        pos_rel = cam_pos + wrapped;
        let world_y = u.cam_up_sec_y.w + pos_rel.y;
        if (is_under_roof(pos_rel, world_y)) {
            return collapsed_vertex();
        }
        let dist_cam = length(wrapped);
        let dist_fade = smoothstep(1.2, 2.8, dist_cam) * (1.0 - smoothstep(10.0, 13.8, dist_cam));
        if (dist_fade < 0.01) {
            return collapsed_vertex();
        }
        let is_ember = h.w > 0.58;
        let sz = select(0.032 + 0.024 * h.x, 0.022 + 0.016 * h.x, is_ember);
        half_size = vec2<f32>(sz, sz);
        rot_rad = time * (1.2 + 2.2 * h.y) + h.z * TAU;
        let pulse = 0.72 + 0.48 * sin(time * 8.0 + h.x * TAU);
        let ember_col = vec3<f32>(2.8, 0.95, 0.25) * pulse;
        let ash_col = vec3<f32>(0.08, 0.075, 0.07) * (0.35 + 0.65 * day_factor);
        color = select(ash_col, ember_col, is_ember);
        let intensity_fade = smoothstep(0.01, 0.25, combat_intensity);
        alpha = select(0.72, 0.94, is_ember) * intensity_fade * dist_fade;
        misc = vec3<f32>(select(0.0, 1.0, is_ember), 0.35, h.w);
    } else {
        // Layer 3: Distant pixelated 5-bird V-formation flocks (160x160 m cells, dist 52..115 m).
        let bird_vis = smoothstep(0.25, 0.48, day_factor) * (1.0 - smoothstep(0.20, 0.45, rain));
        if (bird_vis < 0.01) {
            return collapsed_vertex();
        }
        let local_idx = inst_idx - u.layer_ends.z;
        let flock_id = local_idx / 5u;
        let bird_id = local_idx % 5u;
        let fh = hash4_u32(flock_id, 409u);
        let bh = hash4_u32(inst_idx, 613u);

        let flock_base_xz = vec2<f32>(fh.x, fh.y) * 160.0;
        let orbit_r = 12.0 + 18.0 * fh.z;
        let orbit_dir = select(-1.0, 1.0, fh.w > 0.5);
        let omega = orbit_dir * (0.10 + 0.07 * fh.x);
        let theta = time * omega + fh.y * TAU;
        let orbit_off = vec2<f32>(cos(theta), sin(theta)) * orbit_r;
        let tangent = vec2<f32>(-sin(theta), cos(theta)) * orbit_dir;
        let right_f = vec2<f32>(-tangent.y, tangent.x);

        let fd = (flock_base_xz + orbit_off) - cam_mod.xz;
        let flock_rel_xz = fd - 160.0 * floor(fd / 160.0 + vec2<f32>(0.5));

        var side_off = 0.0;
        var back_off = 0.0;
        var alt_off = 0.0;
        if (bird_id == 1u) {
            side_off = -1.7;
            back_off = -1.8;
            alt_off = 0.25;
        } else if (bird_id == 2u) {
            side_off = 1.7;
            back_off = -1.9;
            alt_off = -0.20;
        } else if (bird_id == 3u) {
            side_off = -3.5;
            back_off = -3.7;
            alt_off = 0.45;
        } else if (bird_id == 4u) {
            side_off = 3.6;
            back_off = -3.6;
            alt_off = -0.35;
        }

        let sway = sin(time * 0.9 + f32(bird_id) * 1.7 + bh.x * TAU) * 0.35;
        let bird_rel_xz = flock_rel_xz + right_f * (side_off + sway) + tangent * back_off;
        let bird_base = max(u.env_params.z, u.cam_up_sec_y.w + cam_pos.y - 12.0);
        let bird_world_y = bird_base + 24.0 + fh.z * 44.0 + sin(time * 0.35 + fh.w * TAU) * 3.5 + alt_off;

        pos_rel = vec3<f32>(
            cam_pos.x + bird_rel_xz.x,
            bird_world_y - u.cam_up_sec_y.w,
            cam_pos.z + bird_rel_xz.y,
        );
        let dist_cam = length(pos_rel - cam_pos);
        if (dist_cam < 46.0 || dist_cam > 118.0) {
            return collapsed_vertex();
        }
        let dist_fade = smoothstep(46.0, 54.0, dist_cam) * (1.0 - smoothstep(98.0, 116.0, dist_cam));
        let sz = 0.34 + 0.14 * bh.z;
        half_size = vec2<f32>(sz * 1.45, sz * 0.85);
        let atmo = clamp((dist_cam - 45.0) / 145.0, 0.06, 0.38);
        color = mix(vec3<f32>(0.025, 0.030, 0.042), u.fog_cell.rgb, atmo);
        alpha = 0.88 * bird_vis * dist_fade;
        let flap = sin(time * 7.5 + f32(flock_id) * 2.1 + f32(bird_id) * 1.35 + bh.y * 0.6);
        misc = vec3<f32>(flap, 2.0, bh.w);
    }

    let center_clip = u.clip_from_relative * vec4<f32>(pos_rel, 1.0);
    if (center_clip.w <= 0.05) {
        return collapsed_vertex();
    }

    let ca = cos(rot_rad);
    let sa = sin(rot_rad);
    let rc = vec2<f32>(c.x * ca - c.y * sa, c.x * sa + c.y * ca);
    let world_rel = pos_rel
        + u.cam_right_mote.xyz * (rc.x * half_size.x)
        + u.cam_up_sec_y.xyz * (rc.y * half_size.y);

    var out: VsOut;
    out.clip_pos = u.clip_from_relative * vec4<f32>(world_rel, 1.0);
    out.uv = vec2<f32>(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5);
    out.color_alpha = vec4<f32>(color, clamp(alpha, 0.0, 1.0));
    out.world_rel = world_rel;
    out.layer = layer;
    out.misc = misc;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var shape = 0.0;
    var col = in.color_alpha.rgb;

    if (in.layer == 0u) {
        // Soft tiny 3x3 pixelated sunbeam dust mote.
        let px3 = floor(clamp(in.uv * 3.0, vec2<f32>(0.0), vec2<f32>(2.999)));
        let dc = abs(px3 - vec2<f32>(1.0, 1.0));
        let center = dc.x < 0.5 && dc.y < 0.5;
        let cross_px = (dc.x + dc.y) <= 1.1;
        if (!cross_px) {
            discard;
        }
        shape = select(0.45, 1.0, center);
        col = col * select(0.85, 1.25, center);
    } else if (in.layer == 1u) {
        // Crisp 2x2-3x3 voxel leaf or dry dust silhouette.
        if (in.misc.x > 0.5) {
            let px3 = floor(clamp(in.uv * 3.0, vec2<f32>(0.0), vec2<f32>(2.999)));
            let corner = (px3.x < 0.5 && px3.y < 0.5) || (px3.x > 1.5 && px3.y > 1.5);
            if (corner) {
                discard;
            }
            let center = px3.x > 0.5 && px3.x < 1.5 && px3.y > 0.5 && px3.y < 1.5;
            shape = 1.0;
            col = col * select(0.84, 1.12, center);
        } else {
            let px2 = floor(clamp(in.uv * 2.0, vec2<f32>(0.0), vec2<f32>(1.999)));
            let shade = select(0.88, 1.06, (px2.x + px2.y) < 1.5);
            shape = 0.90;
            col = col * shade;
        }
    } else if (in.layer == 2u) {
        // Combat ash flakes & hot 2x2/3x3 glowing HDR embers.
        if (in.misc.x > 0.5) {
            let px3 = floor(clamp(in.uv * 3.0, vec2<f32>(0.0), vec2<f32>(2.999)));
            let dc = abs(px3 - vec2<f32>(1.0, 1.0));
            if ((dc.x + dc.y) > 1.1) {
                discard;
            }
            let core = dc.x < 0.5 && dc.y < 0.5;
            shape = select(0.55, 1.0, core);
            col = mix(col, col * vec3<f32>(1.30, 1.42, 1.60), select(0.0, 1.0, core));
        } else {
            let px3 = floor(clamp(in.uv * 3.0, vec2<f32>(0.0), vec2<f32>(2.999)));
            let notch = (px3.x > 1.5 && px3.y < 0.5) || (px3.x < 0.5 && px3.y > 1.5);
            if (notch) {
                discard;
            }
            shape = select(0.72, 1.0, px3.x > 0.5 && px3.x < 1.5);
        }
    } else {
        // Crisp 5x3 pixelated bird silhouette with animated wing-flap phase.
        let px5 = vec2<i32>(clamp(floor(in.uv * vec2<f32>(5.0, 3.0)), vec2<f32>(0.0), vec2<f32>(4.0, 2.0)));
        let flap = in.misc.x;
        let tip_y: i32 = select(select(1i, 2i, flap < -0.30), 0i, flap > 0.30);
        let body = (px5.x == 2i && px5.y == 1i);
        let inner_wing = ((px5.x == 1i || px5.x == 3i) && px5.y == 1i);
        let outer_wing = ((px5.x == 0i || px5.x == 4i) && px5.y == tip_y);
        if (!(body || inner_wing || outer_wing)) {
            discard;
        }
        shape = select(0.88, 1.0, body);
    }

    // Reverse-Z occlusion test + soft depth fade against Sector0DepthCopy.
    let dims = max(vec2<i32>(textureDimensions(depth_tex)), vec2<i32>(1));
    let px = clamp(vec2<i32>(in.clip_pos.xy), vec2<i32>(0), dims - vec2<i32>(1));
    let scene_d = textureLoad(depth_tex, px, 0);
    if (in.clip_pos.z <= scene_d) {
        discard;
    }

    let vp = max(u.roof_vp.zw, vec2<f32>(1.0));
    let screen_uv = clamp(in.clip_pos.xy / vp, vec2<f32>(0.0), vec2<f32>(1.0));
    let part_dist_m = length(in.world_rel - u.cam_pos_time.xyz);
    // Near-camera exclusion fade so floating dust/pollen motes never render inside or bleed
    // through held 1P items drawn in `draw_geo_gbuffer` or `draw_viewmodel_1p`.
    let near_fade = smoothstep(0.35, 0.55, part_dist_m);
    if (near_fade <= 0.001) {
        discard;
    }

    var soft = 1.0;
    if (scene_d > 0.000001) {
        let sndc = vec2<f32>(screen_uv.x * 2.0 - 1.0, (1.0 - screen_uv.y) * 2.0 - 1.0);
        let sp = u.relative_from_clip * vec4<f32>(sndc, scene_d, 1.0);
        let w_sign = select(-1.0, 1.0, sp.w >= 0.0);
        let scene_rel = sp.xyz / (max(abs(sp.w), 1e-5) * w_sign);
        let scene_dist = length(scene_rel - u.cam_pos_time.xyz);
        let sep_m = scene_dist - part_dist_m;
        if (sep_m <= 0.0) {
            discard;
        }
        soft = smoothstep(0.0, max(in.misc.y, 0.25), sep_m);
    }

    // 3D occlusion behind volumetric smoke clouds (preserves particles in front or inside CS2 tunnels).
    let occ = textureSampleLevel(smoke_occl_tex, smoke_occl_samp, screen_uv, 0.0);
    let smoke_vis = select(
        1.0,
        mix(1.0, occ.g, smoothstep(occ.r, max(occ.b, occ.r + 0.35), part_dist_m)),
        part_dist_m > occ.r,
    );
    if (in.layer == 2u && in.misc.x > 0.5) {
        col = col * smoke_vis;
    }

    let alpha = clamp(
        shape * in.color_alpha.w * soft * near_fade * (0.94 + 0.06 * in.misc.z) * smoke_vis,
        0.0,
        1.0,
    );
    if (alpha < 0.012) {
        discard;
    }
    return vec4<f32>(col, alpha);
}
