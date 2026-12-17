struct HdrLightingUniforms {
    relative_from_clip: mat4x4<f32>,
    camera_offset_time: vec4<f32>, // xyz = camera_offset, w = time_sec
    viewport_tiles: vec4<u32>,     // x = vp_w, y = vp_h, z = tiles_x, w = tiles_y
    light_flags: vec4<u32>,        // w bits: 0 sRGB sky, 1 map, 2 regular world lighting, 3 live_feed, 4 enable_sscs, 5 sscs_high, 6 enable_puddle_ripples
    sun_color_day: vec4<f32>,      // rgb = linear sun color, w = day_factor (0..1)
    sky_ambient: vec4<f32>,        // rgb = linear sky bounce color, w = wetness (0..1)
    fog_color_density: vec4<f32>,  // rgb = linear fog horizon tint, w = base fog density (0 = off)
    fog_params: vec4<f32>,         // x = cam_world_y, y = ground_mist_base_y, z = rain, w = combat_haze
    feed_horizon: vec4<f32>,       // xy = feed haze start/end, zw = overcast, storm
    stars: vec4<f32>,              // rotation, star brightness and quality
    cover: vec4<f32>,              // camera xz with cloud drift, height above camera, range
    moon: vec4<f32>,               // moon direction
    cab_eye: vec4<f32>,            // relative to panel; w packs base (0 off, 1 dark, 2 amber, 3 green) + 4 aimed + 8 scanning
    cab_x: vec4<f32>,              // local axes in world coordinates, panel X
    cab_y: vec4<f32>,              // panel half width
    cab_z: vec4<f32>,              // panel half height
    storm_fx: vec4<f32>,           // x = cloud_cover, y = lightning_flash, z = lightning_close
    clip_from_relative: mat4x4<f32>,
    world_origin_sun: vec4<f32>,   // xy = camera_section.xz*16 mod 4096, z = true_sun_cos, w = true_sun_sin
    atmos_scatter: vec4<f32>,      // rgb = Mie halo/haze tint, w = Mie g
    mist_layers: vec4<f32>,        // x = ground mist, y = altitude haze, z = wind drift, w = twilight_dusk_01
    grade_surface: vec4<f32>,      // x = cloud_shadow, y = macro_var, z = puddles, w = gtao
    sky_horizon_tint: vec4<f32>,   // rgb = Rayleigh horizon tint, w = foliage SSS
};

struct ShadowAtlasUniforms {
    sun_vp: array<mat4x4<f32>, 3>,
    sun_splits: vec4<f32>,         // x = c0_r, y = c1_r, z = cascade_count, w = spot_count
    spot_vp: array<mat4x4<f32>, 4>,
    tile_uv_bounds: array<vec4<f32>, 7>,
    sun_dir_enabled: vec4<f32>,    // xyz = clamped sun_dir, w = enabled
    focus_relative: vec4<f32>,     // xyz = ground focus, w = cached terrain coverage
    far_params: vec4<f32>,         // x = c2_r, y = c2_coverage, zw = reserved
};

struct DynamicLightGpu {
    pos_radius: vec4<f32>,
    dir_cos_outer: vec4<f32>,
    color_intensity: vec4<f32>,
    extra: vec4<f32>, // x = cos_inner, y = shadow_tile_idx, z = volumetric_strength, w = flags
};

@group(0) @binding(0) var<uniform> u: HdrLightingUniforms;
@group(0) @binding(1) var<uniform> shadow_u: ShadowAtlasUniforms;
@group(0) @binding(2) var albedo_ao_tex: texture_2d<f32>;
@group(0) @binding(3) var normal_motion_tex: texture_2d<f32>;
@group(0) @binding(4) var light_tex: texture_2d<f32>;
@group(0) @binding(5) var depth_tex: texture_depth_2d;
@group(0) @binding(6) var sky_view_tex: texture_2d<f32>;
@group(0) @binding(7) var linear_sampler: sampler;
@group(0) @binding(8) var sky_clouds: texture_2d<f32>;
@group(0) @binding(9) var gtao_tex: texture_2d<f32>;

@group(1) @binding(0) var shadow_atlas: texture_depth_2d;
@group(1) @binding(1) var shadow_cmp: sampler_comparison;
@group(1) @binding(2) var<storage, read> lights: array<DynamicLightGpu>;
@group(1) @binding(3) var<storage, read> tile_counts: array<u32>;
@group(1) @binding(4) var<storage, read> tile_indices: array<u32>;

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

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(
        pow((x + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4)),
        x / 12.92,
        x <= vec3<f32>(0.04045),
    );
}

fn sign_not_zero(v: vec2<f32>) -> vec2<f32> {
    return select(vec2<f32>(-1.0), vec2<f32>(1.0), v >= vec2<f32>(0.0));
}

fn octahedral_decode(e: vec2<f32>) -> vec3<f32> {
    let z = 1.0 - abs(e.x) - abs(e.y);
    let xy = select(e, (1.0 - abs(e.yx)) * sign_not_zero(e), z < 0.0);
    return normalize(vec3<f32>(xy, z));
}

fn unproject_relative(uv: vec2<f32>, rev_depth: f32) -> vec3<f32> {
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0);
    let p = u.relative_from_clip * vec4<f32>(ndc, rev_depth, 1.0);
    return p.xyz / max(abs(p.w), 1e-5) * sign(p.w);
}

// Shadow evaluation functions (eval_sun_shadow, eval_spot_shadow, eval_spot_shadow_fast,
// eval_contact_shadow) are provided by hdr_lighting_shadows.wgsl.

fn eval_spot_volumetric(
    l: DynamicLightGpu,
    cam_pos: vec3<f32>,
    ray_dir: vec3<f32>,
    max_dist: f32,
    ign: f32,
    ambient_bright: f32,
) -> vec3<f32> {
    if (l.dir_cos_outer.w <= -1.5 || l.extra.z <= 0.01) {
        return vec3<f32>(0.0);
    }
    let radius = l.pos_radius.w;
    let oc = cam_pos - l.pos_radius.xyz;
    let b_sph = dot(oc, ray_dir);
    let c_sph = dot(oc, oc) - radius * radius;
    let disc_sph = b_sph * b_sph - c_sph;
    if (disc_sph <= 0.0) {
        return vec3<f32>(0.0);
    }
    let sqrt_sph = sqrt(disc_sph);
    var t_enter = max(-b_sph - sqrt_sph, 0.0);
    var t_exit = min(-b_sph + sqrt_sph, max_dist);
    if (t_exit - t_enter <= 0.01) {
        return vec3<f32>(0.0);
    }

    let spot_dir = normalize(l.dir_cos_outer.xyz);
    let cos_outer = l.dir_cos_outer.w;
    let cos_inner = max(l.extra.x, cos_outer + 0.001);

    // Narrow [t_enter, t_exit] to the spotlight's forward cone so all steps focus inside the beam.
    if (cos_outer > 0.01) {
        let dv = dot(ray_dir, spot_dir);
        let dc = dot(oc, spot_dir);
        if (abs(dv) > 1e-5) {
            let t_plane = -dc / dv;
            if (dv > 0.0) {
                t_enter = max(t_enter, t_plane);
            } else {
                t_exit = min(t_exit, t_plane);
            }
        } else if (dc < 0.0) {
            return vec3<f32>(0.0);
        }
        if (t_exit - t_enter <= 0.01) {
            return vec3<f32>(0.0);
        }

        let cos_clip = max(cos_outer - 0.005, 0.0);
        let cos2 = cos_clip * cos_clip;
        let qa = dv * dv - cos2;
        let qb = dv * dc - cos2 * b_sph;
        let qc = dc * dc - cos2 * dot(oc, oc);
        if (qa < -1e-5) {
            let qdisc = qb * qb - qa * qc;
            if (qdisc <= 0.0) {
                return vec3<f32>(0.0);
            }
            let qsqrt = sqrt(qdisc);
            t_enter = max(t_enter, (-qb + qsqrt) / qa);
            t_exit = min(t_exit, (-qb - qsqrt) / qa);
        } else if (qa > 1e-5) {
            let qdisc = max(qb * qb - qa * qc, 0.0);
            let qsqrt = sqrt(qdisc);
            if (dv > 0.0) {
                t_enter = max(t_enter, (-qb + qsqrt) / qa);
            } else {
                t_exit = min(t_exit, (-qb - qsqrt) / qa);
            }
        } else if (abs(qb) > 1e-5) {
            let t_lin = -qc / (2.0 * qb);
            if (qb > 0.0) {
                t_enter = max(t_enter, t_lin);
            } else {
                t_exit = min(t_exit, t_lin);
            }
        } else if (qc < 0.0) {
            return vec3<f32>(0.0);
        }
    }

    let seg_len = t_exit - t_enter;
    if (seg_len <= 0.01) {
        return vec3<f32>(0.0);
    }

    let steps = 12u;
    let dt = seg_len / f32(steps);
    let shadow_tile = i32(floor(l.extra.y + 0.5));
    let jitter = clamp(ign, 0.0, 1.0);
    var vol = 0.0;
    for (var s = 0u; s < steps; s = s + 1u) {
        let t = t_enter + (f32(s) + jitter) * dt;
        let sample_p = cam_pos + ray_dir * t;
        let v_to = sample_p - l.pos_radius.xyz;
        let vd = length(v_to);
        if (vd > 0.12 && vd < radius) {
            let vcos = dot(v_to / vd, spot_dir);
            let vspot = smoothstep(cos_outer, cos_inner, vcos);
            if (vspot > 0.01) {
                let vsh = eval_spot_shadow_fast(shadow_tile, sample_p);
                let vr = 1.0 - vd / radius;
                // Gentle near-bezel ramp prevents a blinding white cloud right in front of the player's eyes.
                let near_fade = smoothstep(0.45, 2.2, vd);
                let inv_dist = near_fade / (1.0 + 0.24 * vd + 0.022 * vd * vd);
                vol = vol + vspot * vsh * vr * vr * inv_dist * dt;
            }
        }
    }
    // Physical Tyndall visibility: almost invisible in clear daylight, subtle dust cone at night/indoors,
    // stronger in rain/mist/combat haze; strongly damped coaxially along your own sightline so light
    // highlights surfaces where it lands rather than forming a white fog-ball in front of the camera.
    let air_haze = clamp(u.fog_params.z * 0.65 + u.fog_params.w * 0.85 + u.mist_layers.x * 0.55, 0.0, 1.0);
    let darkness_vis = mix(1.0, 0.05, clamp(ambient_bright, 0.0, 1.0));
    let medium_vis = darkness_vis * (0.42 + 1.45 * air_haze) + air_haze * 0.14;
    let cam_to_light = length(oc);
    let align_fwd = dot(ray_dir, spot_dir);
    let coaxial = smoothstep(2.2, 0.85, cam_to_light) * smoothstep(0.42, 0.82, align_fwd);
    let view_atten = mix(1.0, 0.14, coaxial);
    let fwd_scatter = clamp(0.5 - 0.5 * align_fwd, 0.0, 1.0);
    let phase = mix(0.48, 1.85, fwd_scatter * fwd_scatter);
    let vol_gain = min(vol * 0.016, 0.11);
    return l.color_intensity.rgb * l.color_intensity.w * vol_gain * l.extra.z * phase * medium_vis * view_atten;
}

fn eval_single_light_surface(
    l: DynamicLightGpu,
    world_pos: vec3<f32>,
    n: vec3<f32>,
    view_dir: vec3<f32>,
    albedo: vec3<f32>,
    wetness: f32,
    rot_angle: f32,
) -> vec3<f32> {
    let to_light = l.pos_radius.xyz - world_pos;
    let dist_sq = dot(to_light, to_light);
    let radius = l.pos_radius.w;
    if (dist_sq >= radius * radius || dist_sq < 1e-5) {
        return vec3<f32>(0.0);
    }
    let dist = sqrt(dist_sq);
    let ldir = to_light / dist;

    let ratio = dist / radius;
    let win = max(1.0 - ratio * ratio, 0.0);
    let is_spot = l.dir_cos_outer.w > -1.5;
    // Focused tactical spotlights carry much farther onto surfaces than omnidirectional point lights.
    var atten = select(
        (win * win) / (1.0 + 0.18 * dist_sq),
        (win * win) / (1.0 + 0.032 * dist_sq + 0.11 * dist),
        is_spot,
    );

    var spot_factor = 1.0;
    if (is_spot) {
        let cos_theta = dot(-ldir, normalize(l.dir_cos_outer.xyz));
        let cos_outer = l.dir_cos_outer.w;
        let cos_inner = max(l.extra.x, cos_outer + 0.001);
        spot_factor = smoothstep(cos_outer, cos_inner, cos_theta);
        if (spot_factor <= 0.001) {
            return vec3<f32>(0.0);
        }
        atten = atten * spot_factor;
    }

    let shadow_tile = i32(floor(l.extra.y + 0.5));
    let shadow = eval_spot_shadow(shadow_tile, world_pos + n * 0.06, rot_angle);
    let ndotl = max(dot(n, ldir), 0.0);
    let half_v = normalize(ldir + view_dir);
    let spec_pow = mix(16.0, 48.0, wetness);
    let spec = pow(max(dot(n, half_v), 0.0), spec_pow) * mix(0.05, 0.24, wetness);

    return l.color_intensity.rgb * l.color_intensity.w * atten * shadow * (albedo * ndotl + vec3<f32>(spec));
}

// The cell lives on a cube around the celestial sphere. No frame counter,
// pixel coordinate, world seed change or translation enters the star hash.
fn sky_hash(cell: vec3<i32>) -> u32 {
    let v = bitcast<vec3<u32>>(cell);
    var n = (v.x * 1597334677u) ^ (v.y * 3812015801u) ^ (v.z * 2798796415u);
    n = (n ^ (n >> 16u)) * 2246822519u;
    return n ^ (n >> 13u);
}

fn dust_sample(p: vec3<i32>) -> f32 {
    return f32(sky_hash(p) & 255u) / 255.0;
}

fn sky_dust(p: vec3<f32>) -> f32 {
    let a = vec3<i32>(floor(p));
    let f = smoothstep(vec3<f32>(0.0), vec3<f32>(1.0), fract(p));
    let x = vec3<i32>(1,0,0);
    let y = vec3<i32>(0,1,0);
    let b = a + vec3<i32>(0,0,1);
    let lo = mix(mix(dust_sample(a), dust_sample(a+x), f.x), mix(dust_sample(a+y), dust_sample(a+x+y), f.x), f.y);
    let hi = mix(mix(dust_sample(b), dust_sample(b+x), f.x), mix(dust_sample(b+y), dust_sample(b+x+y), f.x), f.y);
    return mix(lo, hi, f.z);
}

// Intersect the actual moving cloud layer, including the sides of each voxel.
// Only upward rays with a visible star or dust to draw reach this function.
fn clear_sky(ray: vec3<f32>) -> f32 {
    if (u.cover.w <= 0.0 || u.cover.z <= -4.0) { return 1.0; }
    let bottom = max(u.cover.z, 0.0);
    // The sky pass interpolates a world-space quad, while here we reconstruct
    // a ray. Cover sub-pixel rounding at entry, exit and shared voxel corners.
    let margin = 0.02;
    let t = max(0.0, bottom / ray.y - margin);
    if (t >= u.cover.w) { return 1.0; }
    let a = (u.cover.xy + ray.xz * t) / 12.0;
    let leave = min((u.cover.z + 4.0) / ray.y + margin, u.cover.w);
    let end = (u.cover.xy + ray.xz * leave) / 12.0;
    let mask = vec2<i32>(textureDimensions(sky_clouds)) - 1;
    var cell = vec2<i32>(floor(a));
    let last = vec2<i32>(floor(end));
    let step_dir = vec2<i32>(sign(ray.xz));
    let per = vec2<f32>(12.0) / max(abs(ray.xz), vec2<f32>(0.00001));
    var gap = select(fract(a), 1.0 - fract(a), ray.xz > vec2<f32>(0.0)) * per;
    // At the lower elevation cutoff a ray crosses at most 8 boundaries.
    for (var i = 0; i < 10; i++) {
        if (textureLoad(sky_clouds, cell & mask, 0).a >= 0.0392) { return 0.0; }
        if (all(cell == last)) { break; }
        if (abs(gap.x - gap.y) < margin && all(cell != last)) {
            let other = cell + select(vec2<i32>(step_dir.x, 0), vec2<i32>(0, step_dir.y), gap.x < gap.y);
            if (textureLoad(sky_clouds, other & mask, 0).a >= 0.0392) { return 0.0; }
        }
        if (gap.x < gap.y) {
            gap.x += per.x;
            cell.x += step_dir.x;
        } else {
            gap.y += per.y;
            cell.y += step_dir.y;
        }
    }
    return 1.0;
}

fn night_emission(uv: vec2<f32>) -> vec3<f32> {
    let p = u.relative_from_clip * vec4<f32>(uv * vec2<f32>(2.0,-2.0) + vec2<f32>(-1.0,1.0), 0.0, 1.0);
    let dir = p.xyz - u.camera_offset_time.xyz * p.w;
    let ray = normalize(dir);
    if (ray.y <= 0.08) { return vec3<f32>(0.0); }
    let moon_clear = 1.0 - smoothstep(0.983, 0.997, dot(ray, u.moon.xyz));
    let sky = u.stars.z * smoothstep(0.08, 0.34, ray.y) * moon_clear;
    if (sky < 0.0001) { return vec3<f32>(0.0); }

    let c = u.stars.x;
    let s = u.stars.y;
    let d = vec3<f32>(ray.z, c * ray.y - s * ray.x, -s * ray.y - c * ray.x);
    let major = max(max(abs(d.x), abs(d.y)), abs(d.z));
    var q = d.xy;
    var face = select(51, 52, d.z > 0.0);
    if (abs(d.x) == major) {
        q = d.yz;
        face = select(53, 54, d.x > 0.0);
    } else if (abs(d.y) == major) {
        q = d.zx;
        face = select(55, 56, d.y > 0.0);
    }
    let grid = atan(q / major) * 48.3831 + 38.0;
    let cell = vec2<i32>(floor(grid));
    let h = sky_hash(vec3<i32>(cell,face));
    let random = vec2<f32>(f32(h & 255u),f32((h >> 8u) & 255u)) / 255.0;
    let offset = abs(fract(grid) - (0.18 + 0.64 * random));
    let plane = dot(d, normalize(vec3<f32>(0.45, -0.58, 0.68)));
    var field = vec3<f32>(0.0);
    var density = select(0.14, 0.069, u.stars.w < 1.5);
    if (u.stars.w >= 1.5) {
        let group = cell / 7;
        let cluster = sky_hash(vec3<i32>(group,face+100));
        if ((cluster & 63u) < 3u) {
            let r = length(vec2<f32>(cell - group * 7) - 3.0);
            density += (1.0 - smoothstep(0.3, 3.7, r)) * 0.66;
        }
    }
    if (u.stars.w > 2.5 && abs(plane) < 0.32) {
        // A faint, broken lane of light with an irregular darker centre.
        let broad = sky_dust(d * 10.0);
        let fine = sky_dust(d * 41.0);
        let latitude = abs(plane + (broad - 0.5) * 0.095);
        let band = (1.0 - smoothstep(0.02, 0.27, latitude)) * (0.33 + 0.67 * broad);
        let split = smoothstep(0.003, 0.05, latitude) * 0.63 + 0.37;
        let dust = band * split * (0.22 + 0.78 * fine);
        field = vec3<f32>(0.016, 0.022, 0.034) * dust;
        density += dust * 0.78;
    }
    if (f32(h >> 24u) < density * 256.0) {
        let rank = f32((h >> 16u) & 255u) / 255.0;
        let bright = rank * rank * rank;
        // A square silhouette with a one-pixel coverage ramp. Account for
        // projection and zoom instead of rounding the point to the screen.
        let dy = u.relative_from_clip[1];
        let pixel = length(dy.xyz - dy.w * u.camera_offset_time.xyz) * 96.7662
            / (f32(u.viewport_tiles.y) * length(dir));
        let footprint = max(vec2<f32>(pixel) / sqrt(major * major + q * q), vec2<f32>(0.0001));
        let half_size = 0.032 + 0.061 * bright;
        let edge = clamp((half_size - offset) / footprint + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
        let tint = mix(vec3<f32>(0.62,0.79,1.0), vec3<f32>(1.0,0.85,0.65), random.x);
        field += tint * edge.x * edge.y * (0.042 + bright * 0.54);
    }
    if (max(field.x,field.z) < 0.0001) { return vec3<f32>(0.0); }
    // Keep the low-energy dusk ramp, but expose small emitters before tone mapping.
    return field * (6.0 * sky * clear_sky(ray));
}

// The basis vectors rotate world deltas, so looking around or crossing a
// section boundary never moves the window light across the instruments.
fn cab_local(v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(v, u.cab_x.xyz), dot(v, u.cab_y.xyz), dot(v, u.cab_z.xyz));
}

fn cabin_lighting(
    hdr: vec3<f32>, albedo: vec3<f32>, n: vec3<f32>, to_cam: vec3<f32>,
    sun_dir: vec3<f32>, sky: f32, day: f32, rain: f32, character: bool,
) -> vec3<f32> {
    let p = u.cab_eye.xyz - cab_local(to_cam);
    // p is relative to the radio, cabin is centred on the chassis instead.
    let x = p.x + u.cab_x.w;
    let edge = (1.0 - smoothstep(0.94,1.10,abs(x)))
        * (1.0 - smoothstep(0.82,1.00,abs(p.y)))
        * smoothstep(-0.34,-0.13,p.z) * (1.0-smoothstep(0.87,1.18,p.z));
    if (edge < 0.001) { return hdr; }
    let normal = cab_local(n);
    let sunlight = cab_local(sun_dir);
    let height = smoothstep(-0.66, 0.24, p.y);
    let dash = 1.0 - smoothstep(0.16, 0.91, p.z);
    let side = smoothstep(0.05, 0.90, abs(x));
    let sun_side = clamp(0.5 + 0.5 * sunlight.x * x, 0.0, 1.0);
    let side_window = side * (0.28 + 0.55 * sun_side) * (0.7 + 0.3 * normal.x * sign(x));
    let windscreen = dash * (0.60 - 0.28 * normal.z) * (0.85 - 0.35 * sunlight.z);
    let diffuse = (0.18 + 0.82 * height) * (0.24 + 0.76 * (windscreen + side_window))
        * (0.62 + 0.38 * max(normal.y,0.0));
    let exposure = sky * sky * (1.0 - 0.27 * rain);
    let sky_tint = mix(vec3<f32>(0.11,0.154,0.21), vec3<f32>(0.86,0.95,1.04), day);
    let warm = max(0.0,1.0 - abs(day-0.42) * 2.4) * (1.0 - rain);
    let bounce = sky_tint + vec3<f32>(0.23,0.095,0.015) * warm;
    let view = normalize(to_cam);
    let rim = pow(1.0 - clamp(abs(dot(view,n)),0.0,1.0), 2.0);
    // Soft daylight on cloth. Matte dashboard panels also pick up a dim
    // reflection of the wide sky, strongest on their more oblique facets.
    let material = select(0.012, 0.002, character);
    let veil = material * (0.54 + 1.40 * rim + 0.53 * max(normal.y,0.0) + 0.62 * (1.0 - day));
    var lit = hdr + exposure * diffuse * bounce * (albedo * 0.82 + vec3<f32>(veil));
    // Rubber and matte plastic pick up the sky even at night. Keep it
    // directional and attenuate it below the dashboard and under roofs.
    if (!character) {
        let moon = (1.0 - day) * (1.0 - day) * exposure * height;
        let reflection = 0.60 + 0.27 * max(normal.y,0.0) + 0.55 * rim;
        lit += vec3<f32>(0.0016,0.0025,0.0038) * moon * reflection;
    }
    let raw_mode = floor(u.cab_eye.w + 0.5);
    let base_mode = raw_mode - floor(raw_mode / 4.0) * 4.0;
    let aimed = (raw_mode - floor(raw_mode / 8.0) * 8.0) >= 3.5;
    let scanning = raw_mode >= 7.5;
    let powered = base_mode > 1.5;
    let is_green = base_mode > 2.5;
    let panel_extent = vec2<f32>(u.cab_y.w, u.cab_z.w);
    let on_panel = all(abs(p.xy) < panel_extent) && abs(p.z) < 0.074;
    let accent = select(vec3<f32>(1.0, 0.42, 0.11), vec3<f32>(0.16, 1.0, 0.38), is_green);
    let t_sec = u.camera_offset_time.w;
    if (on_panel && !character) {
        // Use the physical panel bounds and its own coloured pixels. A painted
        // bezel remains dark. The luminous face follows the actual power state.
        let color = max(albedo.r, albedo.g) - albedo.b;
        let face = smoothstep(0.01, 0.25, normal.z);
        let emit = smoothstep(0.045, 0.13, color) * select(1.0, mix(0.42, 1.0, face), powered);
        let scan_pulse = select(1.0, 0.90 + 0.16 * sin(t_sec * 6.5), scanning);
        let lamp = albedo * (0.95 + 0.35 * (1.0 - day)) * scan_pulse;
        lit = mix(lit, select(lit * 0.28, max(lit, lamp), powered), emit);
        if (!powered && face > 0.1) {
            // Subtle warm standby LED in the bottom-right corner so unpowered radios stay findable in dim cabs.
            let led_pos = vec2<f32>(panel_extent.x * 0.74, -panel_extent.y * 0.66);
            let led_r = max(min(panel_extent.x, panel_extent.y) * 0.10, 0.008);
            let led_d = length(p.xy - led_pos);
            let led_glow = (1.0 - smoothstep(led_r * 0.35, led_r * 1.45, led_d))
                * (0.65 + 0.35 * sin(t_sec * 2.4));
            lit += vec3<f32>(0.96, 0.30, 0.08) * led_glow * (0.55 + 0.45 * (1.0 - day));
        }
    }
    if (aimed && !character && abs(p.z) < 0.085) {
        // Pulsing 3D HDR frame around the radio bezel perimeter when looking at it.
        let d_box = abs(p.xy) - panel_extent;
        let sd_panel = length(max(d_box, vec2<f32>(0.0))) + min(max(d_box.x, d_box.y), 0.0);
        let ring = (1.0 - smoothstep(0.005, 0.013, abs(sd_panel + 0.002)))
            * (1.0 - smoothstep(0.055, 0.085, abs(p.z)));
        if (ring > 0.005) {
            let pulse = 0.78 + 0.22 * sin(t_sec * 5.2);
            let frame_col = select(vec3<f32>(1.0, 0.54, 0.14), vec3<f32>(0.22, 1.0, 0.44), is_green);
            lit = max(lit, frame_col * (1.40 * pulse * ring));
        }
    }
    if (powered) {
        let scan_glow = select(1.0, 0.90 + 0.18 * sin(t_sec * 6.5), scanning);
        let falloff = 1.0 - smoothstep(0.07, 0.44, length(p * vec3<f32>(0.80, 1.4, 1.0)));
        lit += accent * (albedo + vec3<f32>(0.045)) * falloff * falloff * (0.19 - 0.11 * day) * scan_glow;
    }
    return mix(hdr, lit, edge);
}

// Fast 5-tap coplanar normal/depth-aware bilateral filter on (block_light, sky_light)
// smoothing 1-level block/chunk light steps on flat walls without bleeding across 90-deg corners.
fn filter_voxel_light(
    px: vec2<i32>,
    dims: vec2<i32>,
    rev_depth: f32,
    n: vec3<f32>,
    light_gb: vec4<f32>,
    is_foliage: bool,
) -> vec2<f32> {
    let center = clamp(light_gb.gb * (1.0 / 240.0), vec2<f32>(0.0), vec2<f32>(1.0));
    if (light_gb.a <= 0.5 || is_foliage) {
        return center;
    }
    let max_px = max(dims - vec2<i32>(1), vec2<i32>(0));
    let step_px = clamp(dims.y / 360, 1, 3);
    let offsets = array<vec2<i32>, 4>(
        vec2<i32>(-1, 0),
        vec2<i32>(1, 0),
        vec2<i32>(0, -1),
        vec2<i32>(0, 1),
    );
    let inv_depth = 1.0 / max(rev_depth, 1e-5);
    var acc = center * 1.25;
    var w_sum = 1.25;
    for (var i = 0u; i < 4u; i = i + 1u) {
        let npx = clamp(px + offsets[i] * step_px, vec2<i32>(0), max_px);
        let nb_depth = textureLoad(depth_tex, npx, 0);
        if (nb_depth <= 0.000001) {
            continue;
        }
        let depth_diff = abs(nb_depth - rev_depth) * inv_depth;
        if (depth_diff >= 0.04) {
            continue;
        }
        let nb_light = textureLoad(light_tex, npx, 0);
        if (nb_light.a <= 0.5 || nb_light.r > 0.05) {
            continue;
        }
        let n_nb = octahedral_decode(textureLoad(normal_motion_tex, npx, 0).xy);
        let ndot = dot(n, n_nb);
        if (ndot <= 0.95) {
            continue;
        }
        let w_n = smoothstep(0.95, 0.995, ndot);
        let w_d = 1.0 - smoothstep(0.005, 0.04, depth_diff);
        let w = w_n * w_d;
        acc = acc + clamp(nb_light.gb * (1.0 / 240.0), vec2<f32>(0.0), vec2<f32>(1.0)) * w;
        w_sum = w_sum + w;
    }
    return clamp(acc / max(w_sum, 1e-4), vec2<f32>(0.0), vec2<f32>(1.0));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let dims = vec2<i32>(i32(u.viewport_tiles.x), i32(u.viewport_tiles.y));
    let px = clamp(vec2<i32>(in.pos.xy), vec2<i32>(0), dims - vec2<i32>(1));
    let rev_depth = textureLoad(depth_tex, px, 0);
    // Compute screen-space world position derivatives in uniform control flow before the sky return.
    let world_pos = unproject_relative(in.uv, select(0.0001, rev_depth, rev_depth > 0.000001));
    let wp_dx = dpdx(world_pos);
    let wp_dy = dpdy(world_pos);

    // Sky & clouds rendered by mcrs into ViewTarget (hardware sRGB target already decodes to linear!).
    let sky_is_srgb = (u.light_flags.w & 1u) != 0u;
    let strategic_map = (u.light_flags.w & 2u) != 0u;
    let field = (u.light_flags.w & 4u) != 0u;
    if (rev_depth <= 0.000001) {
        let sky_raw = textureSampleLevel(sky_view_tex, linear_sampler, in.uv, 0.0).rgb;
        var sky_lin = select(srgb_to_linear(sky_raw), sky_raw, sky_is_srgb);
        // Keep the native clouds' pixel edges. Attenuate daylight in linear
        // space before blending the horizon, never grade the ground twice.
        let overcast = u.feed_horizon.z;
        let storm = u.feed_horizon.w;
        let clouds = max(u.storm_fx.x, overcast);
        let bolt_flash = u.storm_fx.y;
        if (clouds > 0.0001) {
            let luma = dot(sky_lin, vec3<f32>(0.2126, 0.7152, 0.0722));
            let deck = vec3<f32>(0.88, 0.93, 1.0) * luma;
            sky_lin = mix(sky_lin, deck, 0.91 * clouds)
                * (1.0 - 0.25 * clouds - 0.22 * storm);
        }
        if (clouds > 0.005 && !strategic_map && u.moon.w < 0.65) {
            // Brooding pixel-stepped storm cloud banks rolling across the upper sky dome + rain-curtain horizon haze.
            let ray = normalize(unproject_relative(in.uv, 0.0001) - u.camera_offset_time.xyz);
            let day_f = clamp(u.sun_color_day.w, 0.0, 1.0);
            if (ray.y > -0.02) {
                let sky_proj = ray.xz / max(ray.y + 0.22, 0.14);
                let drift = vec2<f32>(0.8, 0.6) * (u.camera_offset_time.w * (0.045 + 0.055 * storm));
                // Snap cloud coordinates to a coarse voxel-pixel grid so thunderheads match Minecraft's style.
                let q1 = floor((sky_proj * 1.15 - drift) * 6.0) / 6.0;
                let q2 = floor((sky_proj * 2.45 - drift * 1.65) * 6.0) / 6.0;
                let n1 = sky_dust(vec3<f32>(q1.x, 1.3, q1.y));
                let n2 = sky_dust(vec3<f32>(q2.x, 4.7, q2.y));
                let bank = round(clamp(n1 * 0.66 + n2 * 0.34, 0.0, 1.0) * 6.0) / 6.0;
                let dome = smoothstep(0.02, 0.32, ray.y);
                let cover_mask = smoothstep(0.55 - clouds * 0.42 - storm * 0.12, 0.88 - clouds * 0.22, bank);
                let cloud_dark = mix(
                    vec3<f32>(0.015, 0.020, 0.032),
                    mix(vec3<f32>(0.24, 0.28, 0.34), vec3<f32>(0.12, 0.15, 0.21), storm),
                    day_f,
                );
                let cloud_rim = mix(
                    vec3<f32>(0.040, 0.052, 0.075),
                    mix(vec3<f32>(0.46, 0.51, 0.58), vec3<f32>(0.28, 0.33, 0.42), storm),
                    day_f,
                );
                let cloud_col = mix(cloud_dark, cloud_rim, smoothstep(0.35, 0.82, bank));
                let bank_amt = clamp(cover_mask * dome * (0.48 * clouds + 0.34 * storm) * (1.0 - u.moon.w), 0.0, 0.84);
                sky_lin = mix(sky_lin, cloud_col, bank_amt);

                // Subtle rainy mist curtain along the distant horizon during liquid rain/storms.
                let horiz_veil = (1.0 - smoothstep(-0.01, 0.24, ray.y)) * overcast * (1.0 - u.moon.w) * (0.28 + 0.26 * storm);
                let rain_mist = mix(vec3<f32>(0.022, 0.030, 0.044), vec3<f32>(0.30, 0.36, 0.44), day_f);
                sky_lin = mix(sky_lin, rain_mist, clamp(horiz_veil, 0.0, 0.58));

                // Electric lightning illuminates storm clouds dramatically from within.
                if (bolt_flash > 0.001) {
                    let cloud_glow = (0.35 + 0.65 * cover_mask) * dome + 0.25 * (1.0 - dome);
                    sky_lin += vec3<f32>(0.52, 0.66, 0.98) * bolt_flash * cloud_glow * mix(1.35, 0.68, day_f);
                }
            }
        } else if (bolt_flash > 0.001 && !strategic_map) {
            sky_lin += vec3<f32>(0.42, 0.54, 0.82) * bolt_flash * mix(1.25, 0.55, clamp(u.sun_color_day.w, 0.0, 1.0));
        }
        if (strategic_map) {
            // In strategic M/G/P views, replace bright sky void behind unloaded chunks on downward
            // rays with a neutral muted map backdrop (matching Java's dark unloaded tile margin).
            let far_pos = unproject_relative(in.uv, 0.0001);
            let ray_dir = normalize(far_pos - u.camera_offset_time.xyz);
            let below_horizon = 1.0 - smoothstep(-0.05, 0.02, ray_dir.y);
            let day_f = clamp(u.sun_color_day.w, 0.0, 1.0);
            let void_col = vec3<f32>(0.028, 0.044, 0.016) * mix(0.18, 1.0, day_f);
            sky_lin = mix(sky_lin, void_col, below_horizon);
        } else {
            let live_feed = (u.light_flags.w & 8u) != 0u;
            if (!live_feed) {
                let day_clear = clamp(u.sun_color_day.w, 0.0, 1.0) * (1.0 - clamp(u.fog_params.z, 0.0, 1.0) * 0.7);
                let luma = dot(sky_lin, vec3<f32>(0.2126, 0.7152, 0.0722));
                if (luma > 0.86) {
                    let sun_boost = select(2.6, 1.4, field);
                    sky_lin = sky_lin * (1.0 + (luma - 0.86) * sun_boost);
                }
                if (field) {
                    sky_lin *= mix(1.0, 1.03, day_clear);
                }
            }
            if (u.feed_horizon.y > 0.0) {
                let ray = normalize(unproject_relative(in.uv, 0.0001) - u.camera_offset_time.xyz);
                let aerial_horizon = eval_aerial_color(ray, u.feed_horizon.y);
                sky_lin = mix(aerial_horizon, sky_lin, smoothstep(-0.02, 0.18, ray.y));
            }
        }
        if (u.moon.w > 0.001 && !strategic_map) {
            let snow_veil = clamp(u.moon.w, 0.0, 1.0);
            let storm = clamp((snow_veil - 0.42) / 0.58, 0.0, 1.0);
            let ray = normalize(unproject_relative(in.uv, 0.0001) - u.camera_offset_time.xyz);
            let horizon_band = 1.0 - smoothstep(-0.02, 0.62, max(ray.y, 0.0));
            let sky_cover = clamp(snow_veil * (0.34 + 0.54 * horizon_band) + storm * 0.48, 0.0, 0.95);
            let gust_uv = ray.xz / max(ray.y + 0.35, 0.25) * 1.4 - vec2<f32>(0.8, 0.6) * (u.camera_offset_time.w * 0.45);
            let gust = 0.5 + 0.5 * sin(gust_uv.x * 2.1 + gust_uv.y * 1.7) * cos(gust_uv.x * 0.9 - gust_uv.y * 2.3);
            let storm_sky = u.fog_color_density.rgb * (0.94 + 0.10 * gust * storm);
            sky_lin = mix(sky_lin, storm_sky, sky_cover);
        }
        if (u.stars.z > 0.0001 && !strategic_map) {
            sky_lin += night_emission(in.uv);
        }
        let total_lights = u.light_flags.x;
        if (total_lights > 0u && !strategic_map) {
            let cam_pos = u.camera_offset_time.xyz;
            let ray_dir = normalize(unproject_relative(in.uv, 0.0001) - cam_pos);
            let ign = fract(52.9829189 * fract(dot(in.pos.xy, vec2<f32>(0.06711056, 0.00583715))));
            let sky_day = clamp(u.sun_color_day.w, 0.0, 1.0);
            if (u.light_flags.y > 0u) {
                let tx = min(u32(px.x) / 16u, max(u.viewport_tiles.z, 1u) - 1u);
                let ty = min(u32(px.y) / 16u, max(u.viewport_tiles.w, 1u) - 1u);
                let max_per_tile = u.light_flags.z;
                let tile_idx = ty * u.viewport_tiles.z + tx;
                let count = min(tile_counts[tile_idx], max_per_tile);
                let base = tile_idx * max_per_tile;
                for (var i = 0u; i < count; i = i + 1u) {
                    let l_idx = tile_indices[base + i];
                    if (l_idx < total_lights) {
                        sky_lin = sky_lin + eval_spot_volumetric(lights[l_idx], cam_pos, ray_dir, 48.0, ign, sky_day);
                    }
                }
            } else {
                let count = min(total_lights, 32u);
                for (var i = 0u; i < count; i = i + 1u) {
                    sky_lin = sky_lin + eval_spot_volumetric(lights[i], cam_pos, ray_dir, 48.0, ign, sky_day);
                }
            }
        }
        return vec4<f32>(sky_lin, 1.0);
    }

    let albedo_ao = textureLoad(albedo_ao_tex, px, 0);
    let norm_mot = textureLoad(normal_motion_tex, px, 0);
    let light_gb = textureLoad(light_tex, px, 0);

    let ao = clamp(albedo_ao.a, 0.25, 1.0);
    let n_raw = octahedral_decode(norm_mot.xy);
    let is_diag_foliage = light_gb.a > 0.5 && abs(n_raw.y) < 0.12 && abs(n_raw.x) > 0.45 && abs(n_raw.z) > 0.45;
    let is_foliage = light_gb.a > 0.5 && (light_gb.r > 0.05 || is_diag_foliage);
    let is_solid_terrain = light_gb.a > 0.5 && !is_foliage;
    // Force upward normals for grass blades & crops (light_gb.r < 0.78) while preserving
    // shaded normals on tree leaves (light_gb.r >= 0.78, e.g. 0.85).
    let n_geom = select(n_raw, vec3<f32>(0.0, 1.0, 0.0), is_foliage && light_gb.r < 0.78);
    // mcrs entity shading.wgsl applies two fixed lights to the sRGB texel
    // before our HDR pass. Undo that baked factor once, before linearization.
    // Custom avatars and vehicles already supply the original albedo.
    var surface = albedo_ao.rgb;
    if (light_gb.a < 0.5 && light_gb.r < 0.125) {
        let l0 = normalize(vec3<f32>(0.2, 1.0, -0.7));
        let l1 = normalize(vec3<f32>(-0.2, 1.0, 0.7));
        let baked = min(1.0, 0.4 + 0.6 * (max(dot(n_geom, l0), 0.0) + max(dot(n_geom, l1), 0.0)));
        surface = min(surface / baked, vec3<f32>(1.0));
    }
    if (is_solid_terrain) {
        surface = rolloff_saturated_terrain_albedo(surface);
    }
    // Physical matte dielectric floor (~1.6% linear) keeps black concrete / coal roofs legible in
    // daylight instead of crushing to #000000 void, while unlit interiors still go dark via irradiance.
    let raw_albedo = srgb_to_linear(surface);
    let base_albedo = select(raw_albedo, raw_albedo * 0.985 + vec3<f32>(0.016), light_gb.a > 0.5);
    let filtered_light = filter_voxel_light(px, dims, rev_depth, n_geom, light_gb, is_foliage);
    let block_light = filtered_light.x;
    let sky_light = filtered_light.y;

    let cam_pos = u.camera_offset_time.xyz;
    let to_cam = cam_pos - world_pos;
    let dist_cam = length(to_cam);
    let view_dir = to_cam / max(dist_cam, 1e-4);

    let luminance = dot(albedo_ao.rgb, vec3<f32>(0.299, 0.587, 0.114));
    let micro = eval_terrain_micro_surface(
        px,
        dims,
        rev_depth,
        world_pos,
        wp_dx,
        wp_dy,
        n_geom,
        luminance,
        dist_cam,
        is_solid_terrain && !strategic_map,
    );
    let n = micro.n_shade;

    let macro_var = eval_macro_variation(world_pos, n_geom, base_albedo, light_gb.a > 0.5, is_foliage);
    let albedo = base_albedo * macro_var.x;

    // Interleaved gradient noise for smooth rotated Poisson PCF and SSCS jitter without banding.
    let ign = fract(52.9829189 * fract(dot(in.pos.xy, vec2<f32>(0.06711056, 0.00583715))));
    let rot_angle = ign * 6.2831853;

    let sun_dir = normalize(shadow_u.sun_dir_enabled.xyz);
    let day_factor = clamp(u.sun_color_day.w, 0.0, 1.0);
    // Sheltered surfaces receive much less sky light. The accumulated film
    // dries more slowly than the overcast fades after a shower.
    let rain = clamp(u.fog_params.z, 0.0, 1.0);
    let wetness = clamp(u.sky_ambient.w, 0.0, 1.0) * smoothstep(0.77, 0.99, sky_light);
    // A fixed filter orientation keeps a stationary shadow edge stable while panning.
    // Skip per-pixel IGN contact shadows on thin swaying foliage so grass blades never speckle or shimmer.
    let shadow_dist = distance(world_pos, shadow_u.focus_relative.xyz);
    let csm_shadow = eval_sun_shadow(world_pos, n_geom, shadow_dist, rot_angle, is_foliage);
    let contact_shadow = select(
        eval_contact_shadow(world_pos, n_geom, sun_dir, dist_cam, ign),
        1.0,
        is_foliage,
    );
    let sun_shadow = min(csm_shadow, contact_shadow) * eval_cloud_shadow(world_pos, sun_dir, dist_cam);

    let ndotl_geom = dot(n_geom, sun_dir);
    let ndotl_raw = dot(n, sun_dir);
    let ndotl = max(ndotl_raw, 0.0);
    // Zero lower edge on the geometric normal prevents grazing/back-facing walls from leaking sunlit seams.
    let sun_lit_gate = smoothstep(0.0, 0.18, ndotl_geom);
    let sky_exposure = pow(smoothstep(0.03, 0.95, sky_light), 2.0);
    let sun_sky_exposure = smoothstep(0.58, 0.94, sky_light);
    let sun_wrap_floor = mix(0.22, 0.08, day_factor);
    let sun_cavity = mix(1.0, micro.cavity, 0.45);
    let sun_ao = select(1.0, mix(0.84, 1.0, ao), is_solid_terrain);
    let sun_direct = u.sun_color_day.rgb
        * mix(sun_wrap_floor, 1.0, ndotl)
        * sun_lit_gate
        * sun_shadow
        * sun_sky_exposure
        * sun_cavity
        * sun_ao;

    // Hemisphere ambient: calibrated sky zenith + horizon ring + ground bounce.
    // Strictly zero sky bounce when sky_light == 0 so indoor_fill + GTAO govern dark rooms.
    let ground_bounce = vec3<f32>(0.16, 0.17, 0.16) * mix(0.14, 1.0, day_factor);
    let horizon_ring = (1.0 - abs(n.y)) * (1.0 - abs(n.y));
    let sky_bounce = mix(
        mix(ground_bounce, u.sky_ambient.rgb, n.y * 0.5 + 0.5),
        u.sky_horizon_tint.rgb,
        horizon_ring * (0.22 + 0.35 * clamp(u.mist_layers.w, 0.0, 1.0)),
    );
    let shadow_cool = mix(vec3<f32>(0.90, 0.94, 1.05), vec3<f32>(1.0), sun_shadow);
    // Skin and native entity surfaces get diffuse daylight even when turned
    // away from the sun. Keep terrain, equipment, indoor and night contrast.
    let character = light_gb.a < 0.5 && light_gb.r < 0.5;
    let skin_fill = select(0.0, 0.14 * sky_light * day_factor * (1.0 - sun_lit_gate * sun_shadow), character);
    let indoor_fill = (1.0 - sky_light) * mix(0.011, 0.028, day_factor);
    let sky_hemi_weight = select(0.0, pow(sky_light, 1.35), sky_light > 0.0);
    let ambient = (sky_bounce * shadow_cool * sky_hemi_weight + vec3<f32>(indoor_fill)) * ao * micro.cavity
        + vec3<f32>(skin_fill);

    // Warm voxel block lighting (torches, lamps, fires).
    let block_glow = vec3<f32>(1.15, 0.84, 0.52) * pow(block_light, 1.7) * 0.95;

    // Apply dry glints to light materials only, as in s0_atmosphere.fsh.
    // Dark matte paint should keep its color at grazing angles.
    let half_sun = normalize(sun_dir + view_dir);
    let up_wet = wetness * smoothstep(0.35, 0.85, n_geom.y);
    // Keep near-vertical views of damp ground matte even at solar noon.
    let grazing = 1.0 - clamp(dot(n, view_dir), 0.0, 1.0);
    let wet_lobe = up_wet * (0.025 + 0.14 * grazing * grazing) * (1.0 - 0.72 * rain);
    // Soft snow headroom protection so midday sun preserves texture detail without harsh dark clipping.
    let bright_albedo = smoothstep(0.82, 0.99, luminance);
    let surface_rough = macro_var.y + micro.rough_delta;
    let rough_mod = clamp(1.0 + surface_rough * 2.5, 0.68, 1.35);
    let dry_glint = smoothstep(0.30, 0.85, luminance)
        * 0.075
        * (1.0 - wetness)
        * (1.0 - 0.65 * bright_albedo)
        * clamp(1.0 - surface_rough * 1.4, 0.65, 1.35);
    let sun_spec = select(
        pow(max(dot(n, half_sun), 0.0), mix(42.0, 18.0, up_wet) / rough_mod)
            * (dry_glint + wet_lobe * 0.65)
            * (1.0 - smoothstep(150.0, 200.0, dist_cam))
            * sun_lit_gate
            * sun_shadow
            * sun_sky_exposure
            * day_factor,
        0.0,
        strategic_map,
    );

    // Keep vehicle paint below the filmic rolloff. Character pixels already
    // receive the directional sky fill above and must only be lit once.
    let equipment = light_gb.a < 0.5 && !character;
    // At night the sky still contributes diffuse light. Without it, vehicle
    // silhouettes merge with the night sky even when standing in open terrain.
    let night = select(0.0, 1.0 - smoothstep(0.0, 0.36, day_factor), field);
    let paint_bounce = vec3<f32>(0.15, 0.145, 0.135) * day_factor
        + vec3<f32>(0.014, 0.018, 0.028) * night;
    let equipment_fill = select(vec3<f32>(0.0), paint_bounce * sky_exposure * ao, equipment);
    // Let sky bounce carry matte paint in the shade. Reduce its sun-facing
    // response before bloom, with a separate allowance for rain reflections.
    let paint = field && equipment;
    let direct = sun_direct * select(1.0, select(0.45, 0.34, field), equipment)
        * (1.0 - 0.12 * bright_albedo);
    let gloss = select(1.0, mix(0.18, 0.46, up_wet), paint);
    // Multi-bounce colored GTAO modulates indirect/ambient bounce on solid surfaces only;
    // thin cutout foliage skips half-res AO so wind sway never creates 2x2 dark pixel shimmer.
    let gtao_mb = select(eval_gtao_multibounce(in.uv, albedo), vec3<f32>(1.0), is_foliage);
    let indirect = (ambient + equipment_fill) * gtao_mb;
    let damp = select(1.0, 1.0 - 0.18 * up_wet, field && !character);
    let sss = eval_foliage_sss(
        albedo,
        light_gb,
        is_diag_foliage,
        view_dir,
        sun_dir,
        sun_shadow,
        sky_exposure,
        day_factor,
    );
    var hdr = albedo * damp * (indirect + direct + block_glow)
        + sss
        + u.sun_color_day.rgb * sun_spec * gloss;

    // Electric sky-exposed terrain illumination during lightning strikes (strongest at night & outdoors).
    if (u.storm_fx.y > 0.001 && !strategic_map) {
        let bolt_dir = 0.42 + 0.58 * max(n.y, 0.0);
        let bolt_spec = pow(max(n.y, 0.0), 12.0) * up_wet * 0.24;
        let bolt_scale = u.storm_fx.y * sky_exposure * mix(1.65, 0.68, day_factor);
        hdr += (albedo * bolt_dir + vec3<f32>(bolt_spec)) * vec3<f32>(0.58, 0.72, 1.05) * bolt_scale;
    }

    // Restrict the localized fill to the seated hull and nearby avatars.
    if (u.cab_eye.w > 0.5 && dist_cam < 2.8 && light_gb.a < 0.5
        && light_gb.r > 0.125 && light_gb.r < 0.90) {
        hdr = cabin_lighting(hdr, albedo, n, to_cam, sun_dir, sky_light, day_factor, rain, character);
    }

    // Accumulate dynamic lights (tiled compute list on MEDIUM/HIGH, direct loop on LOW).
    let total_lights = u.light_flags.x;
    var vol_hdr = vec3<f32>(0.0);
    if (total_lights > 0u) {
        let ray_dir = -view_dir;
        let spot_ambient_bright = clamp(day_factor * sky_light + block_light * 0.55, 0.0, 1.0);
        if (u.light_flags.y > 0u) {
            let tx = min(u32(px.x) / 16u, max(u.viewport_tiles.z, 1u) - 1u);
            let ty = min(u32(px.y) / 16u, max(u.viewport_tiles.w, 1u) - 1u);
            let max_per_tile = u.light_flags.z;
            let tile_idx = ty * u.viewport_tiles.z + tx;
            let count = min(tile_counts[tile_idx], max_per_tile);
            let base = tile_idx * max_per_tile;
            for (var i = 0u; i < count; i = i + 1u) {
                let l_idx = tile_indices[base + i];
                if (l_idx < total_lights) {
                    let l = lights[l_idx];
                    hdr = hdr + eval_single_light_surface(
                        l,
                        world_pos,
                        n,
                        view_dir,
                        albedo,
                        wetness,
                        rot_angle,
                    );
                    if (!strategic_map && l.dir_cos_outer.w > -1.5 && l.extra.z > 0.01) {
                        vol_hdr = vol_hdr + eval_spot_volumetric(l, cam_pos, ray_dir, dist_cam, ign, spot_ambient_bright);
                    }
                }
            }
        } else {
            let count = min(total_lights, 32u);
            for (var i = 0u; i < count; i = i + 1u) {
                let l = lights[i];
                hdr = hdr + eval_single_light_surface(
                    l,
                    world_pos,
                    n,
                    view_dir,
                    albedo,
                    wetness,
                    rot_angle,
                );
                if (!strategic_map && l.dir_cos_outer.w > -1.5 && l.extra.z > 0.01) {
                    vol_hdr = vol_hdr + eval_spot_volumetric(l, cam_pos, ray_dir, dist_cam, ign, spot_ambient_bright);
                }
            }
        }
    }

    hdr = max(hdr, vec3<f32>(0.0));

    hdr = eval_rain_puddles(
        hdr,
        albedo,
        world_pos,
        n_geom,
        view_dir,
        sun_dir,
        sun_shadow,
        sky_light,
        sky_exposure,
        day_factor,
        wetness,
        rain,
        dist_cam,
        light_gb,
        is_diag_foliage,
    );

    // Apply atmospheric distance + 2-layer height fog + aerial horizon strictly to opaque geometry
    // BEFORE translucent water/smoke VFX so smoke plumes never get cut at the horizon or ghosted.
    if (u.fog_color_density.w > 0.00001 && dist_cam > 1.25) {
        hdr = eval_atmosphere_fog(hdr, world_pos, cam_pos, to_cam, dist_cam);
    }

    hdr = hdr + max(vol_hdr, vec3<f32>(0.0));

    return vec4<f32>(hdr, 1.0);
}
