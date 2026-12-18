// Volumetric Minecraft pixel-art tactical smoke:
// - Half-res MRT output: premultiplied smoke color + 3D occlusion buffer (front_t, transmittance, rear_t, half_depth)
// - Checkerboard min/max depth downsample paired with full-res depth-aware bilateral bilinear upsample
// - 16x8 screen-tile cloud binning (max 6 clouds/tile) + distance LOD steps (16/10/6)
// - Precomputed 32^3 tileable 3D Worley/FBM texture (1 hardware trilinear lookup per step)
// - Dense Beer-powder volumetric core (3.7 extinction, 1 - exp(-2*tau) self-shadowing, natural night tint)
// - Hoisted per-cloud top-4 dynamic light scattering evaluated once at the ray's optical-density centroid
// - Instant 0 ms CS2 GPU bullet/explosion carving with smooth closing, +15% rim, and self-blowout protection

struct Layer {
    sphere: vec4<f32>,
    shape: vec4<f32>,
    ray_mask_lo: u32,
    ray_mask_hi: u32,
    sphere_mask: u32,
    flags_lights: u32, // bit 0 = blast_smoke, bits 16..31 = per-cloud top-4 light bitmask
}

struct SmokeLight {
    pos_radius: vec4<f32>,      // .xyz = camera-section-relative pos, .w = radius (m)
    color_intensity: vec4<f32>, // .rgb = linear HDR color, .w = intensity
}

struct Scene {
    inverse: mat4x4<f32>,
    eye: vec4<f32>,      // .xyz = camera offset, .w = wind phase
    info: vec4<f32>,     // .x = cloud_count, .y = day, .z = use_hdr, .w = detail (0..1)
    sun_dir: vec4<f32>,  // .xyz = world sun direction, .w = time_sec
    sun_col: vec4<f32>,  // .xyz = lit smoke color, .w = sky ambient
    fog_col: vec4<f32>,  // .xyz = horizon fog color, .w = fog density
    viewport: vec4<f32>, // .xy = smoke RT size, .zw = full-res depth size
    counts: vec4<u32>,   // .x = ray_count, .y = sphere_count, .z = light_count, .w = pad
    clouds: array<Layer, 48>,
    lights: array<SmokeLight, 16>,
    tiles: array<vec4<u32>, 128>, // 16x8 screen tiles: .x = cloud_mask_lo, .y = cloud_mask_hi
}

struct SmokeCarveRay {
    p0_radius: vec4<f32>, // .xyz = p0_rel, .w = radius_m
    p1_age: vec4<f32>,    // .xyz = p1_rel, .w = age_s
    params: vec4<f32>,    // .x = max_age_s, .y = flash_strength, .z = seed, .w = flags
}

struct SmokeCarveSphere {
    center_radius: vec4<f32>, // .xyz = center_rel, .w = radius_m
    timing: vec4<f32>,        // .x = age_s, .y = max_age_s, .z = flash_glow, .w = seed
}

struct CarveData {
    rays: array<SmokeCarveRay, 64>,
    spheres: array<SmokeCarveSphere, 16>,
}

struct FsOut {
    @location(0) smoke_color: vec4<f32>,
    @location(1) smoke_occl: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: Scene;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var volumes: texture_3d<f32>;
@group(0) @binding(3) var lattice: sampler;
@group(0) @binding(4) var<uniform> carve: CarveData;
@group(0) @binding(5) var worley_tex: texture_3d<f32>;
@group(0) @binding(6) var worley_samp: sampler;

// Interleaved Gradient Noise for banding-free ray jitter without temporal swimming.
fn ign(px: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(px, vec2<f32>(0.06711056, 0.00583715))));
}

// Standard 4x4 Bayer ordered dither in (0, 1) computed bit-wise (zero dynamic array indexing).
fn bayer4(px: vec2<f32>) -> f32 {
    let p = vec2<u32>(max(floor(px), vec2<f32>(0.0))) & vec2<u32>(3u);
    let x = p.x;
    let y = p.y;
    let b0 = ((x ^ y) & 1u) << 3u;
    let b1 = (y & 1u) << 2u;
    let b2 = (((x ^ y) >> 1u) & 1u) << 1u;
    let b3 = (y >> 1u) & 1u;
    return (f32(b0 | b1 | b2 | b3) + 0.5) / 16.0;
}

fn dist_point_segment(p: vec3<f32>, a: vec3<f32>, b: vec3<f32>) -> f32 {
    let ab = b - a;
    let len_sq = dot(ab, ab);
    if len_sq <= 1e-6 {
        return length(p - a);
    }
    let t = clamp(dot(p - a, ab) / len_sq, 0.0, 1.0);
    return length(p - (a + ab * t));
}

fn dist_segment_segment(p1: vec3<f32>, q1: vec3<f32>, p2: vec3<f32>, q2: vec3<f32>) -> f32 {
    let d1 = q1 - p1;
    let d2 = q2 - p2;
    let r = p1 - p2;
    let a = dot(d1, d1);
    let e = dot(d2, d2);
    let f = dot(d2, r);
    var s = 0.0;
    var t = 0.0;
    if a <= 1e-6 && e <= 1e-6 {
        return length(r);
    }
    if a <= 1e-6 {
        t = clamp(f / e, 0.0, 1.0);
    } else {
        let c = dot(d1, r);
        if e <= 1e-6 {
            s = clamp(-c / a, 0.0, 1.0);
        } else {
            let b = dot(d1, d2);
            let denom = a * e - b * b;
            if denom > 1e-6 {
                s = clamp((b * f - c * e) / denom, 0.0, 1.0);
            } else {
                s = 0.0;
            }
            t = (b * s + f) / e;
            if t < 0.0 {
                t = 0.0;
                s = clamp(-c / a, 0.0, 1.0);
            } else if t > 1.0 {
                t = 1.0;
                s = clamp((b - c) / a, 0.0, 1.0);
            }
        }
    }
    let c1 = p1 + d1 * s;
    let c2 = p2 + d2 * t;
    return length(c1 - c2);
}

// Each slot owns exactly eight slices. Filtering reaches texel centers, never another cloud.
// Domain-warping the lookup breaks up the coarse 8x8x8 cell grid at wall/blast boundaries.
fn multiplier(p: vec3<f32>, slot: f32, growth: f32, warp: vec3<f32>) -> f32 {
    if slot <= 0.0 { return 1.0; }
    let pw = p + warp * 0.075;
    let texel = clamp(pw * (4.0 * growth) + 4.0, vec3<f32>(0.5), vec3<f32>(7.5));
    let coord = (texel + vec3<f32>(0.0, 0.0, 8.0 * (slot - 1.0))) / vec3<f32>(textureDimensions(volumes));
    let raw = textureSampleLevel(volumes, lattice, coord, 0.0).r;
    return smoothstep(0.08, 0.86, raw);
}

// Evaluates one CS2 bullet carve ray at `world_p`.
// Returns vec3(carved_out_flag, density_mult, carve_glow_add) with +15% oblique-legible rim boost.
fn eval_carve_ray(ray_idx: u32, world_p: vec3<f32>) -> vec3<f32> {
    let cr = carve.rays[ray_idx];
    let r_age = cr.p1_age.w;
    let r_max = max(cr.params.x, 0.001);
    let shrink = 1.0 - smoothstep(0.45, 1.0, clamp(r_age / r_max, 0.0, 1.0));
    let r_cut = cr.p0_radius.w * shrink;
    if r_cut <= 0.01 {
        return vec3<f32>(0.0, 1.0, 0.0);
    }
    let d = dist_point_segment(world_p, cr.p0_radius.xyz, cr.p1_age.xyz);
    if d < r_cut {
        return vec3<f32>(1.0, 1.0, 0.0);
    }
    if d < r_cut * 1.55 {
        let rim_t = 1.0 - smoothstep(1.0, 1.55, d / r_cut);
        let d_mult = 1.0 + 0.15 * rim_t;
        var glow = 0.0;
        if r_age < 0.24 {
            let flash_t = (1.0 - r_age / 0.24) * max(cr.params.y, 0.5);
            glow = flash_t * rim_t * 1.35;
        }
        return vec3<f32>(0.0, d_mult, glow);
    }
    return vec3<f32>(0.0, 1.0, 0.0);
}

@vertex
fn vs(@builtin(vertex_index) n: u32) -> @builtin(position) vec4<f32> {
    let v = vec2<f32>(f32((n << 1u) & 2u), f32(n & 2u));
    return vec4<f32>(v * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) pixel: vec4<f32>) -> FsOut {
    let dims = vec2<f32>(textureDimensions(depth_tex));
    let out_dims = max(u.viewport.xy, vec2<f32>(1.0));
    let uv = pixel.xy / out_dims;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);

    // Checkerboard min/max depth downsample across the 2x2 full-res quad: even half-res pixels
    // capture the nearest foreground occluder (max in reverse-Z) and odd pixels capture the
    // farthest background (min in reverse-Z) so thin leaves, twigs, grass, and window frames
    // never dilate holes through smoke while still preventing foreground bleed in bilateral upsample.
    let max_px = vec2<i32>(dims) - vec2<i32>(1);
    let scale = dims / out_dims;
    let base_px = vec2<i32>(floor((pixel.xy - vec2<f32>(0.5)) * scale));
    let d00 = textureLoad(depth_tex, clamp(base_px + vec2<i32>(0, 0), vec2<i32>(0), max_px), 0);
    let d10 = textureLoad(depth_tex, clamp(base_px + vec2<i32>(1, 0), vec2<i32>(0), max_px), 0);
    let d01 = textureLoad(depth_tex, clamp(base_px + vec2<i32>(0, 1), vec2<i32>(0), max_px), 0);
    let d11 = textureLoad(depth_tex, clamp(base_px + vec2<i32>(1, 1), vec2<i32>(0), max_px), 0);
    let z_near = max(max(d00, d10), max(d01, d11));
    let z_far = min(min(d00, d10), min(d01, d11));
    let half_i = vec2<u32>(max(floor(pixel.xy), vec2<f32>(0.0)));
    let use_far = ((half_i.x ^ half_i.y) & 1u) != 0u;
    let z = select(z_near, z_far, use_far);

    let h = u.inverse * vec4<f32>(ndc, max(z, 0.00001), 1.0);
    let ray = h.xyz / h.w - u.eye.xyz;
    let limit = select(min(length(ray), 10000.0), 10000.0, z <= 0.000001);
    let half_depth_m = limit;
    let dir = normalize(ray);

    // Deterministic centered step (no random per-pixel IGN smear) so 0.42 m voxel blocks stay crisp.
    let jitter = 0.5;
    let bayer = bayer4(pixel.xy);
    let sun = normalize(u.sun_dir.xyz);
    let cos_sun = dot(dir, sun);
    let mie = 0.08 + 0.24 * pow(clamp(cos_sun * 0.5 + 0.5, 0.0, 1.0), 3.0);

    var transmittance = 1.0;
    var accum_rgb = vec3<f32>(0.0);
    var front_t_m = 10000.0;
    var rear_t_max = 0.0;
    var has_rear = false;

    let count = min(u32(u.info.x), 48u);
    let light_count = min(u.counts.z, 16u);
    let day_f = clamp(u.info.y, 0.0, 1.0);
    let night_shadow = u.fog_col.rgb * 1.8;
    let day_shadow = vec3<f32>(0.42, 0.46, 0.52) * 0.72 * u.sun_col.w;
    let cool_shadow = mix(night_shadow, day_shadow, day_f);
    let night_moon = (u.fog_col.rgb * 3.2 + vec3<f32>(0.014, 0.018, 0.026)) * u.sun_col.w;
    let day_sun = u.sun_col.rgb * 1.18;
    let warm_sun = mix(night_moon, day_sun, day_f);

    let tx = min(u32(max(uv.x, 0.0) * 16.0), 15u);
    let ty = min(u32(max(uv.y, 0.0) * 8.0), 7u);
    let tile = u.tiles[ty * 16u + tx];
    var cm_lo = tile.x;
    var cm_hi = tile.y;

    for (var slot = 0u; slot < 16u; slot++) {
        if transmittance <= 0.0 { break; }
        var i = 0u;
        if cm_lo != 0u {
            i = countTrailingZeros(cm_lo);
            cm_lo = cm_lo & (cm_lo - 1u);
        } else if cm_hi != 0u {
            i = countTrailingZeros(cm_hi) + 32u;
            cm_hi = cm_hi & (cm_hi - 1u);
        } else {
            break;
        }
        if i >= count { break; }

        let c = u.clouds[i];
        let to = c.sphere.xyz - u.eye.xyz;
        let r = c.sphere.w;
        let mid = dot(to, dir);
        let lateral = to - dir * mid;
        let chord = r * r - dot(lateral, lateral);
        if chord <= 0.0 { continue; }
        let half_len = sqrt(chord);
        let first = max(mid - half_len, 0.0);
        let last = min(mid + half_len, limit);
        if last <= first { continue; }

        // Distance-based LOD raymarch steps (16 < 40 m, 10 in 40..100 m, 6 > 100 m),
        // with only a modest local +4 step bump when this pixel's ray directly intersects a close carve tunnel.
        var steps = 6u;
        if first < 40.0 {
            steps = select(12u, 16u, u.info.w > 0.5);
        } else if first <= 100.0 {
            steps = 10u;
        }
        let has_rays = (c.ray_mask_lo | c.ray_mask_hi) != 0u;
        if has_rays && first < 45.0 {
            let span_a = u.eye.xyz + dir * first;
            let span_b = u.eye.xyz + dir * last;
            var near_ray = false;
            var m_lo = c.ray_mask_lo;
            while m_lo != 0u {
                let bit = countTrailingZeros(m_lo);
                m_lo = m_lo & (m_lo - 1u);
                let cr = carve.rays[bit];
                if dist_segment_segment(span_a, span_b, cr.p0_radius.xyz, cr.p1_age.xyz) <= cr.p0_radius.w * 1.35 {
                    near_ray = true;
                    break;
                }
            }
            if !near_ray {
                var m_hi = c.ray_mask_hi;
                while m_hi != 0u {
                    let bit = countTrailingZeros(m_hi);
                    m_hi = m_hi & (m_hi - 1u);
                    let cr = carve.rays[bit + 32u];
                    if dist_segment_segment(span_a, span_b, cr.p0_radius.xyz, cr.p1_age.xyz) <= cr.p0_radius.w * 1.35 {
                        near_ray = true;
                        break;
                    }
                }
            }
            if near_ray {
                steps = min(steps + 4u, 20u);
            }
        }

        let step_len = (last - first) / f32(steps);
        let age = max(c.shape.z, 0.0);
        let growth = 0.50 + 0.50 * (1.0 - exp(-2.8 * age));
        let phase = c.shape.y + age * 0.65;
        let wind_phase = u.eye.w + dot(c.sphere.xz, vec2<f32>(4.0, 3.0)) * (6.2831853 / 128.0);
        let gust = 0.48 + 0.40 * sin(wind_phase);
        let lean = vec2<f32>(0.8, 0.6) * (0.075 + 0.145 * gust);
        let drift_vec = vec3<f32>(lean.x, 0.22, lean.y) * (age * 0.42);
        let has_spheres = c.sphere_mask != 0u;
        let is_blast = (c.flags_lights & 1u) != 0u;
        let seed_off = vec3<f32>(
            fract(c.shape.y * 0.3183099),
            fract(c.shape.y * 0.6180340),
            fract(c.shape.y * 0.4142136),
        );

        var cloud_weight_sum = 0.0;
        var cloud_centroid = vec3<f32>(0.0);

        for (var j = 0u; j < steps; j++) {
            let at = first + (f32(j) + jitter) * step_len;
            if at >= limit { break; }
            let world_p = u.eye.xyz + dir * at;
            let local_m = world_p - c.sphere.xyz;

            // Voxel-quantize sample point to 0.42 m grid BEFORE silhouette & billow evaluation
            // so smoke reads as chunky Minecraft voxel billows instead of smooth fog.
            let q_local = (floor((local_m - drift_vec) / 0.42) + vec3<f32>(0.5)) * 0.42;
            let q_p = q_local / r;

            // 1 hardware lookup in the precomputed 32^3 tileable Worley/FBM 3D texture.
            let noise_uvw = q_p * 0.625 + vec3<f32>(0.0, -age * 0.035, 0.0) + seed_off;
            let worley_s = textureSampleLevel(worley_tex, worley_samp, noise_uvw, 0.0);
            let billow_worley = worley_s.r;
            let billow = worley_s.a * 0.80 + worley_s.g * 0.20;

            let curl_a = sin(dot(q_p, vec3<f32>(4.2, 2.6, -3.4)) - phase);
            let curl_b = cos(dot(q_p, vec3<f32>(-3.6, 4.8, 2.7)) + phase * 0.72);
            let curl_c = sin(dot(q_p, vec3<f32>(2.9, -3.5, 4.4)) + phase * 0.48);
            let warp = vec3<f32>(curl_a, curl_b, curl_c);

            // Crisp voxel-billow contour with wide opaque core and sharp stepped outer edge.
            let shift = lean * max(q_p.y + 0.15, 0.0);
            let puffy = vec3<f32>(q_p.x - shift.x, q_p.y * 1.03, q_p.z - shift.y)
                + warp * (0.06 + 0.045 * billow);
            let edge = clamp(0.76 + (billow_worley - 0.35) * 0.36, 0.62, 0.98);
            let radial = length(puffy);
            let core_falloff = 1.0 - smoothstep(0.55, edge, radial);
            let edge_falloff = 1.0 - smoothstep(max(edge - 0.06, 0.52), edge, radial);
            let falloff = mix(core_falloff, edge_falloff, 0.85);
            if falloff <= 0.002 { continue; }

            // Instant CS2 GPU bullet & explosion carving (only active bits in cloud's mask).
            var carved_out = false;
            var density_mult = 1.0;
            var carve_glow = 0.0;

            if has_rays {
                var r_lo = c.ray_mask_lo;
                while r_lo != 0u {
                    let bit = countTrailingZeros(r_lo);
                    r_lo = r_lo & (r_lo - 1u);
                    let res = eval_carve_ray(bit, world_p);
                    if res.x > 0.5 {
                        carved_out = true;
                        break;
                    }
                    density_mult = max(density_mult, res.y);
                    carve_glow += res.z;
                }
                if !carved_out {
                    var r_hi = c.ray_mask_hi;
                    while r_hi != 0u {
                        let bit = countTrailingZeros(r_hi);
                        r_hi = r_hi & (r_hi - 1u);
                        let res = eval_carve_ray(bit + 32u, world_p);
                        if res.x > 0.5 {
                            carved_out = true;
                            break;
                        }
                        density_mult = max(density_mult, res.y);
                        carve_glow += res.z;
                    }
                }
            }
            if !carved_out && has_spheres {
                var s_mask = c.sphere_mask;
                while s_mask != 0u {
                    let bit = countTrailingZeros(s_mask);
                    s_mask = s_mask & (s_mask - 1u);
                    let cs = carve.spheres[bit];
                    // Client self-blowout protection: never carve freshly spawned blast smoke
                    // out of the same detonation's carve sphere.
                    if is_blast && c.shape.z <= cs.timing.x + 0.35 {
                        continue;
                    }
                    let s_age = cs.timing.x;
                    let s_max = max(cs.timing.y, 0.001);
                    let shrink = 1.0 - smoothstep(0.55, 1.0, clamp(s_age / s_max, 0.0, 1.0));
                    let r_cut = cs.center_radius.w * shrink;
                    if r_cut > 0.01 {
                        let d = length(world_p - cs.center_radius.xyz);
                        if d < r_cut {
                            carved_out = true;
                            break;
                        } else if d < r_cut * 1.65 {
                            let rim_t = 1.0 - smoothstep(1.0, 1.65, d / r_cut);
                            density_mult = max(density_mult, 1.0 + 0.45 * rim_t);
                            if s_age < 0.45 {
                                let flash_t = (1.0 - s_age / 0.45) * max(cs.timing.z, 0.6);
                                carve_glow += flash_t * rim_t * 2.1;
                            }
                        }
                    }
                }
            }
            if carved_out { continue; }

            // Soft depth fade against walls, ground, and vehicles (kills hard polygon cuts).
            let soft_geom = smoothstep(0.0, 0.48, limit - at);
            let mask = multiplier(q_p, c.shape.w, growth, warp);
            let density = falloff * mask * soft_geom * (0.68 + 0.48 * billow) * density_mult;
            if density > 0.01 {
                has_rear = true;
                rear_t_max = max(rear_t_max, at);
            }
            let seg_tau = c.shape.x * density * step_len * 3.7;
            if seg_tau <= 0.0005 { continue; }

            // 5-step Bayer tonal lighting with Beer-powder self-shadowing (1 - exp(-2*tau)).
            let sun_side = clamp(dot(q_p, sun) * 0.55 + 0.52, 0.0, 1.0);
            let top_hemi = clamp(q_p.y * 0.5 + 0.55, 0.0, 1.0);
            let core_ao = mix(0.46, 1.0, smoothstep(0.0, 0.88, radial));
            let sun_depth = max(edge - dot(puffy, sun), 0.0);
            let tau_sun = sun_depth * c.shape.x * (0.55 + 0.90 * density) * clamp(r * 0.36, 0.6, 2.2);
            let beer = exp(-tau_sun * 0.85);
            let powder = 1.0 - exp(-2.0 * max(tau_sun, seg_tau * 1.4));
            let self_shadow = mix(0.24, 1.0, beer) * (0.65 + 0.50 * powder);
            let lit = clamp(
                (sun_side * 0.58 + top_hemi * 0.24 + mie * 0.45) * core_ao * self_shadow * (0.82 + 0.30 * billow),
                0.0,
                1.0,
            );
            let band = floor(clamp(lit * 5.0 + (bayer - 0.5) * 0.35, 0.0, 5.0)) / 5.0;
            var sample_col = mix(cool_shadow, warm_sun, band);
            // Heavy explosion blast-smoke lobes (`flags_lights & 1`) shade as dark charcoal soot
            // with warm early fireball underglow instead of bright white smoke-grenade clouds.
            if is_blast {
                let soot_dark = vec3<f32>(0.24, 0.22, 0.20);
                let soot_lit = vec3<f32>(0.40, 0.36, 0.32);
                sample_col *= mix(soot_dark, soot_lit, band);
                let early_glow = max(1.0 - c.shape.z / 2.2, 0.0);
                let base_glow = early_glow * early_glow * clamp(1.0 - top_hemi * 0.75, 0.0, 1.0);
                sample_col += vec3<f32>(1.35, 0.48, 0.12) * (base_glow * 0.55);
            }

            // Warm orange-amber inner tunnel wall glow along fresh bullet/blast carve rims.
            if carve_glow > 0.001 {
                let q_glow = floor(clamp(carve_glow * 4.0 + (bayer - 0.5) * 0.25, 0.0, 6.0)) / 4.0;
                sample_col += vec3<f32>(1.35, 0.62, 0.16) * q_glow;
            }

            // Distance fog integration so far smoke melts smoothly into horizon haze.
            let fog_f = 1.0 - exp(-at * u.fog_col.w);
            sample_col = mix(sample_col, u.fog_col.rgb, clamp(fog_f, 0.0, 0.72));

            let seg_alpha = 1.0 - exp(-seg_tau);
            let step_w = transmittance * seg_alpha;
            accum_rgb += step_w * sample_col;
            cloud_weight_sum += step_w;
            cloud_centroid += world_p * step_w;
            transmittance *= (1.0 - seg_alpha);
            if transmittance < 0.02 {
                transmittance = 0.0;
            }
            // Record front depth smoothly on initial smoke entry (< 0.84) rather than snapping at a
            // harsh 0.35 cliff that causes fire sprites inside Shahed smoke to flicker on/off.
            if front_t_m >= 9999.0 && transmittance < 0.84 {
                front_t_m = at;
            }
            if transmittance <= 0.0 {
                break;
            }
        }

        // Hoisted dynamic light scattering: evaluate ONLY this cloud's top-4 CPU-selected lights
        // ONCE at the ray's optical-density centroid instead of 16 lights * N steps.
        let cloud_lmask = c.flags_lights >> 16u;
        if cloud_weight_sum > 0.001 && cloud_lmask != 0u && light_count > 0u {
            let lit_p = cloud_centroid / cloud_weight_sum;
            var dyn_glow = vec3<f32>(0.0);
            var lm = cloud_lmask;
            while lm != 0u {
                let li = countTrailingZeros(lm);
                lm = lm & (lm - 1u);
                if li >= light_count { break; }
                let l = u.lights[li];
                let l_vec = l.pos_radius.xyz - lit_p;
                let l_dist2 = dot(l_vec, l_vec);
                let l_r = l.pos_radius.w;
                if l_dist2 >= l_r * l_r { continue; }
                let l_dist = sqrt(l_dist2);
                let att = pow(max(1.0 - l_dist / max(l_r, 0.001), 0.0), 1.8);
                let raw_e = att * l.color_intensity.w * 0.42;
                let q_e = floor(clamp(raw_e * 4.0 + (bayer - 0.5) * 0.25, 0.0, 4.0)) / 4.0;
                if q_e > 0.0 {
                    let warm_tint = mix(
                        vec3<f32>(1.0, 0.58, 0.20),
                        l.color_intensity.rgb * vec3<f32>(1.0, 0.72, 0.38),
                        0.45,
                    );
                    dyn_glow += warm_tint * (q_e * 1.35);
                }
            }
            let cent_dist = length(lit_p - u.eye.xyz);
            let cent_fog = clamp(1.0 - exp(-cent_dist * u.fog_col.w), 0.0, 0.72);
            accum_rgb += cloud_weight_sum * dyn_glow * (1.0 - cent_fog);
        }
    }

    let raw_alpha = 1.0 - transmittance;
    // Post-accumulation perceptual luminance & alpha quantization so clouds keep crisp Minecraft
    // pixel-art shading bands instead of airbrushed gradients at both noon and night.
    let alpha = select(0.0, clamp(floor(raw_alpha * 6.0 + 0.38) / 6.0, 0.0, 1.0), raw_alpha >= 0.06);
    var out_rgb = vec3<f32>(0.0);
    if alpha >= 0.002 {
        let unpremul = accum_rgb / max(raw_alpha, 0.001);
        let luma = max(dot(unpremul, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0001);
        let p_luma = sqrt(luma);
        let q_p = max(floor(p_luma * 8.0 + (bayer - 0.5) * 0.25) / 8.0, 0.04);
        out_rgb = unpremul * ((q_p * q_p) / luma) * alpha;
    }
    let rear_t_m = select(10000.0, rear_t_max, has_rear);
    var out: FsOut;
    out.smoke_color = select(vec4<f32>(0.0), vec4<f32>(out_rgb, alpha), alpha >= 0.002);
    out.smoke_occl = vec4<f32>(front_t_m, 1.0 - alpha, rear_t_m, half_depth_m);
    return out;
}
