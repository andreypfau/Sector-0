struct GeoFrameUniforms {
    clip_from_relative: mat4x4<f32>,
    prev_clip_from_relative: mat4x4<f32>,
    sun_dir: vec4<f32>, // xyz sun, w rain
    eye_day: vec4<f32>,
    cab: vec4<u32>,
};

struct GeoInstanceGpu {
    hull_from_model: mat4x4<f32>,
    prev_hull_from_model: mat4x4<f32>,
    hull_normal_mat: mat4x4<f32>,
    // x = bone_offset, y = deco_lo, z = deco_hi, w = caster_id
    info: vec4<u32>,
    // x = block_light (0..240), y = sky_light (0..240), z = heat_scale, w = flags
    light_heat: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: GeoFrameUniforms;
@group(0) @binding(1) var<storage, read> instances: array<GeoInstanceGpu>;
@group(0) @binding(2) var<storage, read> bones: array<mat4x4<f32>>;
@group(1) @binding(0) var model_tex: texture_2d<f32>;
@group(1) @binding(1) var model_sampler: sampler;

struct VertexIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) bone_idx: u32,
    @location(4) deco_bit: i32,
    @location(5) heat: f32,
};

struct VertexOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) light_xy: vec2<f32>,
    @location(3) heat: f32,
    @location(4) cur_ndc: vec2<f32>,
    @location(5) prev_ndc: vec2<f32>,
    @location(6) charred: f32,
    @location(7) material_class: f32,
    @location(8) @interpolate(flat) trail: f32,
};

struct GBufferHeatOut {
    @location(0) albedo_ao: vec4<f32>,
    @location(1) normal_motion: vec4<f32>,
    @location(2) light: vec4<f32>,
    @location(3) heat: vec4<f32>,
};

fn sign_not_zero(v: vec2<f32>) -> vec2<f32> {
    return select(vec2<f32>(-1.0), vec2<f32>(1.0), v >= vec2<f32>(0.0));
}

// Matches mcrs_minecraft_render::GBUFFER_ENCODE_WGSL bit-for-bit.
fn octahedral_encode(n: vec3<f32>) -> vec2<f32> {
    let nn = normalize(n);
    let denom = max(abs(nn.x) + abs(nn.y) + abs(nn.z), 1e-6);
    let p = nn.xy / denom;
    return select(p, (1.0 - abs(p.yx)) * sign_not_zero(p), nn.z < 0.0);
}

fn is_deco_destroyed(bit: i32, lo: u32, hi: u32) -> bool {
    if (bit < 0 || bit >= 64) {
        return false;
    }
    if (bit < 32) {
        return ((lo >> u32(bit)) & 1u) != 0u;
    }
    return ((hi >> u32(bit - 32)) & 1u) != 0u;
}

@vertex
fn vs_main(v: VertexIn, @builtin(instance_index) inst_idx: u32) -> VertexOut {
    let inst = instances[inst_idx];
    var out: VertexOut;
    // R = 0 is reserved for native, already face-shaded mcrs entities.
    let seated = frame.cab.y != 0u && frame.cab.x == inst.info.w;
    out.material_class = select(select(1.0, 0.75, seated), 0.25, (inst.info.w >> 24u) == 0x81u);
    out.trail = 1.0;
    if (v.deco_bit < -1) {
        out.trail = max(0.0, -inst.light_heat.w) * select(0.19, 0.39, v.deco_bit == -2);
    }
    if (is_deco_destroyed(v.deco_bit, inst.info.y, inst.info.z)) {
        out.clip_pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        out.world_normal = vec3<f32>(0.0, 1.0, 0.0);
        out.uv = v.uv;
        out.light_xy = inst.light_heat.xy;
        out.heat = 0.0;
        out.cur_ndc = vec2<f32>(0.0);
        out.prev_ndc = vec2<f32>(0.0);
        out.charred = 0.0;
        return out;
    }

    let bone_mat = bones[inst.info.x + v.bone_idx];
    let posed = bone_mat * vec4<f32>(v.pos, 1.0);
    let rel_pos = inst.hull_from_model * posed;
    let prev_rel = inst.prev_hull_from_model * posed;
    let clip = frame.clip_from_relative * rel_pos;
    let prev_clip = frame.prev_clip_from_relative * prev_rel;

    let bone_norm = (bone_mat * vec4<f32>(v.normal, 0.0)).xyz;
    let world_norm = normalize((inst.hull_normal_mat * vec4<f32>(bone_norm, 0.0)).xyz);

    out.clip_pos = clip;
    out.world_normal = world_norm;
    out.uv = v.uv;
    out.light_xy = inst.light_heat.xy;
    out.heat = clamp(v.heat * inst.light_heat.z, 0.0, 1.0);
    out.cur_ndc = clip.xy / max(abs(clip.w), 1e-5);
    out.prev_ndc = prev_clip.xy / max(abs(prev_clip.w), 1e-5);
    out.charred = clamp(inst.light_heat.w, 0.0, 1.0);
    return out;
}

// Fixed pixel coverage avoids temporal noise and keeps the opaque depth pass.
fn skip_trail(p: vec2<f32>, opacity: f32) -> bool {
    if (opacity >= 1.0) { return false; }
    let q = vec2<u32>(p);
    let grid = array<u32, 16>(0,8,2,10,12,4,14,6,3,11,1,9,15,7,13,5);
    return f32(grid[(q.x & 3u) + 4u * (q.y & 3u)]) + 0.5 > 16.0 * opacity;
}


struct GlassVarying {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) eye: vec3<f32>,
    @location(3) sky: f32,
    @location(4) pane_m: vec2<f32>,
};

@vertex
fn vs_glass(v: VertexIn, @builtin(instance_index) index: u32) -> GlassVarying {
    let inst = instances[index];
    let bone = bones[inst.info.x + v.bone_idx];
    let world = inst.hull_from_model * (bone * vec4<f32>(v.pos, 1.0));
    var out: GlassVarying;
    out.clip_pos = frame.clip_from_relative * world;
    out.normal = normalize((inst.hull_normal_mat * (bone * vec4<f32>(v.normal, 0.0))).xyz);
    out.uv = v.uv;
    out.eye = frame.eye_day.xyz - world.xyz;
    out.pane_m = vec2<f32>(select(v.pos.x, v.pos.z, abs(v.normal.x) > 0.5), -v.pos.y);
    out.sky = clamp(inst.light_heat.y / 240., 0., 1.);
    return out;
}

fn glass_hash(cell: vec2<i32>) -> vec3<f32> {
    let c = bitcast<vec2<u32>>(cell);
    var h = (c.x * 1597334677u) ^ (c.y * 3812015801u);
    h = (h ^ (h >> 16u)) * 2246822519u;
    h = h ^ (h >> 13u);
    return vec3<f32>(vec3<u32>(h, h >> 8u, h >> 16u) & vec3<u32>(255u)) / 255.0;
}

// Single non-repeating metric-scaled layer of gravity-sliding windshield drops:
// realistic 5-10 mm teardrops, stick-slip descent, glass-anchored wiggle, delicate 2 mm wet trails,
// and crisp translucent glass refraction (zero distortion, zero milky smears, zero dark stones).
fn glass_rain_layer(
    plane: vec2<f32>,
    t: f32,
    intensity: f32,
    scale: vec2<f32>,
    speed: f32,
    offset: vec2<f32>,
    base_rad_m: f32,
) -> vec3<f32> {
    var uv = plane * scale + offset;
    let col_id = floor(uv.x);
    let col_seed = glass_hash(vec2<i32>(i32(col_id), 17));
    // Continuous downward stick-slip flow across tall lanes (zero cell-wrap pops!).
    let base_scroll = t * speed * (0.65 + 0.65 * col_seed.x) + col_seed.y * 19.3;
    let lane_scroll = base_scroll + 0.12 * sin(base_scroll * 3.14159 + col_seed.z * 6.28318);
    uv.y -= lane_scroll;
    let cell = vec2<i32>(floor(uv));
    let f = fract(uv);
    let seed = glass_hash(cell);

    let presence = smoothstep(0.0, 0.28, intensity - seed.z * 0.60);
    if (presence < 0.01) {
        return vec3<f32>(0.0);
    }

    // Glass-anchored horizontal meander so the wet trail follows the exact path the drop ran down.
    let wiggle = sin(plane.y * 10.5 + col_seed.x * 6.28318 + seed.y * 2.4) * 0.10
        + sin(plane.y * 23.0 + col_seed.y * 6.28318) * 0.035;
    let drop_x = clamp(0.24 + 0.52 * seed.x + wiggle, 0.14, 0.86);
    let drop_y = 0.74 + 0.14 * seed.y;

    // Convert cell delta back to exact metres on the pane so drops keep true teardrop proportions!
    let dm = (f - vec2<f32>(drop_x, drop_y)) / scale;
    let rad_m = base_rad_m * (0.78 + 0.52 * seed.y);
    // Natural slightly-elongated raindrop head (height ~ 1.45x width) with crisp glossy edge.
    let dist_head = length(vec2<f32>(dm.x, dm.y * 0.68));
    let head = 1.0 - smoothstep(rad_m * 0.68, rad_m, dist_head);

    // Delicate 1.5-2.5 mm translucent wet trail trailing ABOVE the sliding drop (dm.y < 0).
    let above_m = max(-dm.y, 0.0);
    let trail_len_m = 0.16 + 0.10 * seed.x;
    let in_trail = select(0.0, 1.0, (dm.y < 0.0) && (above_m < trail_len_m));
    let trail_t = clamp(1.0 - above_m / trail_len_m, 0.0, 1.0);
    let trail_w_m = rad_m * (0.28 * trail_t + 0.10);
    let trail = in_trail * (1.0 - smoothstep(trail_w_m * 0.45, trail_w_m, abs(dm.x))) * trail_t * trail_t;

    // Tiny 2-3 mm satellite micro-beads detaching along the fresh wet trail behind the drop.
    let sat_phase = fract(plane.y * 26.0 + seed.z * 5.7) - 0.5;
    let sat_dm = vec2<f32>(dm.x, sat_phase / 26.0);
    let sat_r = rad_m * 0.44;
    let sat = in_trail * (1.0 - smoothstep(sat_r * 0.55, sat_r, length(sat_dm))) * trail_t * 0.72;

    let alpha = presence * clamp(max(head, max(trail * 0.24, sat * 0.62)), 0.0, 1.0);
    // Crisp lower meniscus refraction highlight + thin rim outline (clear water, never milky white or dark stone).
    let rim = smoothstep(rad_m * 0.48, rad_m * 0.94, dist_head) * head;
    let lower_lens = smoothstep(-rad_m * 0.10, rad_m * 0.85, dm.y) * head;
    let spec = clamp(lower_lens * 0.90 + rim * 0.50 + sat * 0.55 + trail * 0.22, 0.0, 1.0);
    return vec3<f32>(alpha, spec, rim);
}

// Fine isotropic 3-4.5 mm clinging micro-droplets scattered between the sliding rivulets.
fn glass_mist_beads(plane: vec2<f32>, t: f32, intensity: f32) -> vec2<f32> {
    let scale = vec2<f32>(22.0, 22.0);
    let uv = plane * scale + vec2<f32>(3.7, 5.3);
    let cell = vec2<i32>(floor(uv));
    let f = fract(uv);
    let seed = glass_hash(cell);
    let life = fract(t * (0.08 + 0.07 * seed.z) + seed.y);
    let is_live = smoothstep(0.0, 0.18, life) * (1.0 - smoothstep(0.75, 1.0, life))
        * smoothstep(0.0, 0.30, intensity - seed.z * 0.68);
    let center = vec2<f32>(0.24 + 0.52 * seed.x, 0.24 + 0.44 * seed.y + life * 0.18);
    let dm = (f - center) / scale;
    let rad_m = 0.0028 + 0.0022 * seed.x;
    let bead = (1.0 - smoothstep(rad_m * 0.60, rad_m, length(dm))) * is_live;
    let spec = smoothstep(-rad_m * 0.15, rad_m * 0.70, dm.y) * bead;
    return vec2<f32>(bead * 0.62, spec);
}

// Three prime-scaled non-repeating metric layers of sliding drops & clinging beads anchored to the pane.
fn glass_rain(plane: vec2<f32>, t: f32, intensity: f32) -> vec3<f32> {
    let a = glass_rain_layer(plane, t, intensity, vec2<f32>(6.7, 2.2), 0.42, vec2<f32>(0.0, 0.0), 0.0085);
    let b = glass_rain_layer(plane, t, intensity * 0.92, vec2<f32>(11.3, 3.1), 0.28, vec2<f32>(4.17, 2.83), 0.0060);
    let m = glass_mist_beads(plane, t, intensity);
    let alpha = clamp(max(max(a.x, b.x * 0.85), m.x), 0.0, 1.0);
    let spec = clamp(max(max(a.y, b.y * 0.85), m.y), 0.0, 1.0);
    let rim = clamp(max(a.z, b.z * 0.80), 0.0, 1.0);
    return vec3<f32>(alpha, spec, rim);
}

// Only the inner face of each pane contributes. Preserve the authored pixel
// glints, but let the scene, rain and sun remain visible through those pixels.
@fragment
fn fs_glass(i: GlassVarying) -> @location(0) vec4<f32> {
    let texel = textureSample(model_tex, model_sampler, i.uv);
    let eye = normalize(i.eye);
    let facing = dot(eye, i.normal);
    if (facing <= 0.) { discard; }
    let fresnel = pow(1.0 - clamp(facing, 0., 1.), 3.0);
    let sky = i.sky * frame.eye_day.w;
    let sun = max(dot(-eye, normalize(frame.sun_dir.xyz)), 0.);
    let highlight = pow(sun, 32.) * (1. - frame.sun_dir.w) * sky;
    let streak = texel.a * (0.50 + texel.g * 0.65);
    let color = mix(vec3<f32>(0.016,0.026,0.045), vec3<f32>(0.21,0.32,0.43), sky)
        * (0.74 + 0.26 * texel.a + fresnel * 0.24)
        + vec3<f32>(0.43,0.32,0.18) * highlight;
    let strength = 0.030 + 0.10 * streak + 0.13 * fresnel + 0.052 * highlight
        + frame.sun_dir.w * (0.018 + 0.04 * streak);
    let rain = bitcast<f32>(frame.cab.w);
    if (rain > 0.01) {
        let drop = glass_rain(i.pane_m, bitcast<f32>(frame.cab.z), rain);
        // Clear translucent water lens with crisp specular rim & lower meniscus highlight.
        let water_body = mix(vec3<f32>(0.09, 0.14, 0.20), vec3<f32>(0.36, 0.48, 0.60), sky);
        let water_glint = mix(vec3<f32>(0.28, 0.38, 0.52), vec3<f32>(0.90, 0.96, 1.0), sky);
        let drop_col = mix(water_body, water_glint, clamp(drop.y * 0.85 + drop.z * 0.35, 0.0, 1.0));
        let reflected = mix(color, drop_col, drop.x * 0.88);
        let wet_sheen = rain * 0.016;
        return vec4<f32>(reflected, clamp(strength + wet_sheen + drop.x * (0.11 + 0.28 * drop.y), 0.0, 0.56));
    }
    return vec4<f32>(color, strength);
}

@fragment
fn fs_gbuffer(in: VertexOut, @builtin(front_facing) front_facing: bool) -> GBufferHeatOut {
    // Texture is uploaded as Rgba8Unorm (sRGB bytes) so albedo matches mcrs targets[0] sRGB space.
    let albedo = textureSample(model_tex, model_sampler, in.uv);
    if (albedo.a < 0.1 || skip_trail(in.clip_pos.xy, in.trail)) {
        discard;
    }
    let motion = (in.cur_ndc - in.prev_ndc) * 0.5;
    let charred_rgb = mix(albedo.rgb, vec3<f32>(0.07, 0.065, 0.06), in.charred * 0.76);
    let n_face = select(-in.world_normal, in.world_normal, front_facing);
    var out: GBufferHeatOut;
    out.albedo_ao = vec4<f32>(charred_rgb, 1.0);
    out.normal_motion = vec4<f32>(octahedral_encode(n_face), motion.x, motion.y);
    // Entity mark: a = 0.0 (terrain uses 1.0 in mcrs).
    out.light = vec4<f32>(in.material_class, in.light_xy.x, in.light_xy.y, 0.0);
    out.heat = vec4<f32>(in.heat, 0.0, 0.0, 1.0);
    return out;
}

@fragment
fn fs_forward_off(in: VertexOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4<f32> {
    let srgb = textureSample(model_tex, model_sampler, in.uv);
    if (srgb.a < 0.1 || skip_trail(in.clip_pos.xy, in.trail)) {
        discard;
    }
    let charred_srgb = mix(srgb.rgb, vec3<f32>(0.07, 0.065, 0.06), in.charred * 0.76);
    let linear_albedo = pow(charred_srgb, vec3<f32>(2.2));
    let n_raw = normalize(in.world_normal);
    let n = select(-n_raw, n_raw, front_facing);
    let l = normalize(frame.sun_dir.xyz);
    let ndotl = max(dot(n, l), 0.0);
    let hemi = mix(vec3<f32>(0.26, 0.28, 0.32), vec3<f32>(0.50, 0.54, 0.60), n.y * 0.5 + 0.5);
    let lit = linear_albedo * (hemi + vec3<f32>(1.02, 0.96, 0.86) * ndotl * 0.82);
    return vec4<f32>(lit, srgb.a);
}
