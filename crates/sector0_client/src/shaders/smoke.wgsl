// Volumetric Minecraft pixel-art tactical smoke:
// - Half-res MRT output: premultiplied smoke color + 3D occlusion buffer (front_t, transmittance, rear_t, half_depth)
// - All 4 full-res depth taps sampled per 2x2 quad (closest occluder) for zero edge bleed
// - 0.22 m voxel quantization BEFORE silhouette & Worley voxel-billow evaluation
// - High-opacity volumetric core (16/12 steps, 2.15 extinction, <0.02 tail cutoff)
// - 5-step Bayer tonal lighting + 4-step warm amber-orange dynamic light scattering (top-16 lights)
// - Instant 0 ms CS2 GPU bullet/explosion carving with compressed outer rims, inner wall glow, and 2x step density near rays

struct Layer {
    sphere: vec4<f32>,
    shape: vec4<f32>,
    ray_mask_lo: u32,
    ray_mask_hi: u32,
    sphere_mask: u32,
    _pad: u32,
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
}

struct SmokeCarveRay {
    p0_radius: vec4<f32>, // .xyz = p0_rel, .w = radius_m
    p1_age: vec4<f32>,    // .xyz = p1_rel, .w = age_s
    params: vec4<f32>,      // .x = max_age_s, .y = flash_strength, .z = seed, .w = flags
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

fn hash3u(p: vec3<f32>, seed: f32) -> u32 {
    let c = vec3<u32>(vec3<i32>(floor(p)));
    var h = (c.x * 295075153u) ^ (c.y * 536870909u) ^ (c.z * 668265263u) ^ u32(max(seed, 0.0));
    h = (h ^ (h >> 16u)) * 2246822519u;
    h = (h ^ (h >> 13u)) * 3266489917u;
    return h ^ (h >> 16u);
}

fn hash3(p: vec3<f32>, seed: f32) -> f32 {
    return f32(hash3u(p, seed) & 255u) / 255.0;
}

fn hash3v(cell: vec3<f32>, seed: f32) -> vec3<f32> {
    let h = hash3u(cell, seed);
    return vec3<f32>(
        f32(h & 255u),
        f32((h >> 8u) & 255u),
        f32((h >> 16u) & 255u),
    ) / 255.0;
}

// Quantized 2x2x2 Worley cellular billow field evaluated on voxel-snapped coordinates.
// Feature points stay inside [0.25, 0.75] of each cell so the nearest lobe is always in the 2x2x2 block.
fn worley_billow(x: vec3<f32>, seed: f32) -> f32 {
    let base = floor(x - vec3<f32>(0.5));
    var min_d2 = 4.0;
    for (var dz = 0; dz <= 1; dz++) {
        for (var dy = 0; dy <= 1; dy++) {
            for (var dx = 0; dx <= 1; dx++) {
                let cell = base + vec3<f32>(f32(dx), f32(dy), f32(dz));
                let feat = cell + vec3<f32>(0.25) + 0.5 * hash3v(cell, seed);
                let diff = x - feat;
                min_d2 = min(min_d2, dot(diff, diff));
            }
        }
    }
    return 1.0 - clamp(sqrt(min_d2) * 1.15, 0.0, 1.0);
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

    // Sample ALL 4 full-res depth pixels of the 2x2 quad; max() in reverse-Z picks the
    // nearest foreground occluder (minimum linear depth) to eliminate 2x2 edge leaks.
    let max_px = vec2<i32>(dims) - vec2<i32>(1);
    let scale = dims / out_dims;
    let base_px = vec2<i32>(floor((pixel.xy - vec2<f32>(0.5)) * scale));
    let d00 = textureLoad(depth_tex, clamp(base_px + vec2<i32>(0, 0), vec2<i32>(0), max_px), 0);
    let d10 = textureLoad(depth_tex, clamp(base_px + vec2<i32>(1, 0), vec2<i32>(0), max_px), 0);
    let d01 = textureLoad(depth_tex, clamp(base_px + vec2<i32>(0, 1), vec2<i32>(0), max_px), 0);
    let d11 = textureLoad(depth_tex, clamp(base_px + vec2<i32>(1, 1), vec2<i32>(0), max_px), 0);
    let z = max(max(d00, d10), max(d01, d11));

    let h = u.inverse * vec4<f32>(ndc, max(z, 0.00001), 1.0);
    let ray = h.xyz / h.w - u.eye.xyz;
    let limit = select(min(length(ray), 10000.0), 10000.0, z <= 0.000001);
    let half_depth_m = limit;
    let dir = normalize(ray);

    let jitter = ign(pixel.xy);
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
    let base_steps = select(12u, 16u, u.info.w > 0.75);
    let light_count = min(u.counts.z, 16u);

    for (var i = 0u; i < count; i++) {
        if transmittance <= 0.0 { break; }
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

        // 2x step density when the view ray passes within 1.5 m of an active bullet carve ray
        // so narrow 0.55-0.68 m CS2 tunnels are never stepped over.
        var steps = base_steps;
        let has_rays = (c.ray_mask_lo | c.ray_mask_hi) != 0u;
        if has_rays {
            let span_a = u.eye.xyz + dir * first;
            let span_b = u.eye.xyz + dir * last;
            var near_ray = false;
            var m_lo = c.ray_mask_lo;
            while m_lo != 0u {
                let bit = countTrailingZeros(m_lo);
                m_lo = m_lo & (m_lo - 1u);
                let cr = carve.rays[bit];
                if dist_segment_segment(span_a, span_b, cr.p0_radius.xyz, cr.p1_age.xyz) <= 1.5 {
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
                    if dist_segment_segment(span_a, span_b, cr.p0_radius.xyz, cr.p1_age.xyz) <= 1.5 {
                        near_ray = true;
                        break;
                    }
                }
            }
            if near_ray {
                steps = base_steps * 2u;
            }
        }

        let step_len = (last - first) / f32(steps);
        let growth = 1.0 - 0.65 * exp(-1.6 * c.shape.z);
        let age = c.shape.z;
        let phase = c.shape.y + age * 0.65;
        let wind_phase = u.eye.w + dot(c.sphere.xz, vec2<f32>(4.0, 3.0)) * (6.2831853 / 128.0);
        let gust = 0.48 + 0.40 * sin(wind_phase);
        let lean = vec2<f32>(0.8, 0.6) * (0.075 + 0.145 * gust);
        let drift_vec = vec3<f32>(lean.x, 0.22, lean.y) * (age * 0.42);
        let has_spheres = c.sphere_mask != 0u;

        for (var j = 0u; j < steps; j++) {
            let at = first + (f32(j) + jitter) * step_len;
            if at >= limit { break; }
            let world_p = u.eye.xyz + dir * at;
            let local_m = world_p - c.sphere.xyz;

            // Voxel-quantize sample point to 0.22 m grid BEFORE silhouette & billow evaluation
            // so smoke reads as chunky Minecraft voxel billows instead of a smooth sphere.
            let q_local = (floor((local_m - drift_vec) / 0.22) + vec3<f32>(0.5)) * 0.22;
            let q_p = q_local / r;

            let billow_worley = worley_billow(q_p * 2.5 + vec3<f32>(0.0, -age * 0.14, 0.0), c.shape.y);
            let cell_grain = hash3(floor(q_local / 0.22), c.shape.y + 17.0);
            let billow = billow_worley * 0.78 + cell_grain * 0.22;

            let curl_a = sin(dot(q_p, vec3<f32>(4.2, 2.6, -3.4)) - phase);
            let curl_b = cos(dot(q_p, vec3<f32>(-3.6, 4.8, 2.7)) + phase * 0.72);
            let curl_c = sin(dot(q_p, vec3<f32>(2.9, -3.5, 4.4)) + phase * 0.48);
            let warp = vec3<f32>(curl_a, curl_b, curl_c);

            // Angular voxel-billow contour with wide opaque core (>=0.55) and crisp 0.14 edge.
            let shift = lean * max(q_p.y + 0.15, 0.0);
            let puffy = vec3<f32>(q_p.x - shift.x, q_p.y * 1.03, q_p.z - shift.y)
                + warp * (0.06 + 0.045 * billow);
            let edge = clamp(0.76 + (billow_worley - 0.35) * 0.36, 0.62, 0.98);
            let radial = length(puffy);
            let core_falloff = 1.0 - smoothstep(0.55, edge, radial);
            let edge_falloff = 1.0 - smoothstep(max(edge - 0.14, 0.55), edge, radial);
            let falloff = mix(core_falloff, edge_falloff, 0.7);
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
                    let cr = carve.rays[bit];
                    let r_age = cr.p1_age.w;
                    let r_max = max(cr.params.x, 0.001);
                    let shrink = 1.0 - smoothstep(0.65, 1.0, clamp(r_age / r_max, 0.0, 1.0));
                    let r_cut = cr.p0_radius.w * shrink;
                    if r_cut > 0.01 {
                        let d = dist_point_segment(world_p, cr.p0_radius.xyz, cr.p1_age.xyz);
                        if d < r_cut {
                            carved_out = true;
                            break;
                        } else if d < r_cut * 1.65 {
                            let rim_t = 1.0 - smoothstep(1.0, 1.65, d / r_cut);
                            density_mult = max(density_mult, 1.0 + 0.38 * rim_t);
                            if r_age < 0.24 {
                                let flash_t = (1.0 - r_age / 0.24) * max(cr.params.y, 0.5);
                                carve_glow += flash_t * rim_t * 1.4;
                            }
                        }
                    }
                }
                if !carved_out {
                    var r_hi = c.ray_mask_hi;
                    while r_hi != 0u {
                        let bit = countTrailingZeros(r_hi);
                        r_hi = r_hi & (r_hi - 1u);
                        let cr = carve.rays[bit + 32u];
                        let r_age = cr.p1_age.w;
                        let r_max = max(cr.params.x, 0.001);
                        let shrink = 1.0 - smoothstep(0.65, 1.0, clamp(r_age / r_max, 0.0, 1.0));
                        let r_cut = cr.p0_radius.w * shrink;
                        if r_cut > 0.01 {
                            let d = dist_point_segment(world_p, cr.p0_radius.xyz, cr.p1_age.xyz);
                            if d < r_cut {
                                carved_out = true;
                                break;
                            } else if d < r_cut * 1.65 {
                                let rim_t = 1.0 - smoothstep(1.0, 1.65, d / r_cut);
                                density_mult = max(density_mult, 1.0 + 0.38 * rim_t);
                                if r_age < 0.24 {
                                    let flash_t = (1.0 - r_age / 0.24) * max(cr.params.y, 0.5);
                                    carve_glow += flash_t * rim_t * 1.4;
                                }
                            }
                        }
                    }
                }
            }
            if !carved_out && has_spheres {
                var s_mask = c.sphere_mask;
                while s_mask != 0u {
                    let bit = countTrailingZeros(s_mask);
                    s_mask = s_mask & (s_mask - 1u);
                    let cs = carve.spheres[bit];
                    let s_age = cs.timing.x;
                    let s_max = max(cs.timing.y, 0.001);
                    let shrink = 1.0 - smoothstep(0.65, 1.0, clamp(s_age / s_max, 0.0, 1.0));
                    let r_cut = cs.center_radius.w * shrink;
                    if r_cut > 0.01 {
                        let d = length(world_p - cs.center_radius.xyz);
                        if d < r_cut {
                            carved_out = true;
                            break;
                        } else if d < r_cut * 1.65 {
                            let rim_t = 1.0 - smoothstep(1.0, 1.65, d / r_cut);
                            density_mult = max(density_mult, 1.0 + 0.50 * rim_t);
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
            let seg_tau = c.shape.x * density * step_len * 2.15;
            if seg_tau <= 0.0005 { continue; }

            // 5-step Bayer tonal lighting: cool shadow -> warm sun highlight.
            let sun_side = clamp(dot(q_p, sun) * 0.55 + 0.52, 0.0, 1.0);
            let top_hemi = clamp(q_p.y * 0.5 + 0.55, 0.0, 1.0);
            let core_ao = mix(0.56, 1.0, smoothstep(0.0, 0.85, radial));
            let lit = clamp(
                (sun_side * 0.62 + top_hemi * 0.28 + mie * 0.50) * core_ao * (0.84 + 0.28 * billow),
                0.0,
                1.0,
            );
            let band = floor(clamp(lit * 5.0 + (bayer - 0.5) * 0.35, 0.0, 5.0)) / 5.0;
            let cool_shadow = vec3<f32>(0.42, 0.46, 0.52) * mix(0.18, 0.72, u.info.y) * u.sun_col.w;
            let warm_sun = u.sun_col.rgb * mix(0.24, 1.18, u.info.y);
            var sample_col = mix(cool_shadow, warm_sun, band);
            // Heavy explosion blast-smoke lobes (`_pad != 0`) shade as dark charcoal soot with
            // warm early fireball underglow instead of bright white smoke-grenade clouds.
            if c._pad != 0u {
                let soot_dark = vec3<f32>(0.24, 0.22, 0.20);
                let soot_lit = vec3<f32>(0.40, 0.36, 0.32);
                sample_col *= mix(soot_dark, soot_lit, band);
                let early_glow = max(1.0 - c.shape.z / 2.2, 0.0);
                let base_glow = early_glow * early_glow * clamp(1.0 - top_hemi * 0.75, 0.0, 1.0);
                sample_col += vec3<f32>(1.35, 0.48, 0.12) * (base_glow * 0.55);
            }

            // 4-step warm amber-orange dynamic light scattering (muzzle flashes, fires, burning vehicles).
            if light_count > 0u {
                var dyn_glow = vec3<f32>(0.0);
                for (var li = 0u; li < light_count; li++) {
                    let l = u.lights[li];
                    let l_vec = l.pos_radius.xyz - world_p;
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
                sample_col += dyn_glow;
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
            accum_rgb += transmittance * seg_alpha * sample_col;
            transmittance *= (1.0 - seg_alpha);
            if transmittance < 0.02 {
                transmittance = 0.0;
            }
            if front_t_m >= 9999.0 && transmittance < 0.35 {
                front_t_m = at;
            }
            if transmittance <= 0.0 {
                break;
            }
        }
    }

    let alpha = 1.0 - transmittance;
    let rear_t_m = select(10000.0, rear_t_max, has_rear);
    var out: FsOut;
    out.smoke_color = select(vec4<f32>(0.0), vec4<f32>(accum_rgb, alpha), alpha >= 0.002);
    out.smoke_occl = vec4<f32>(front_t_m, transmittance, rear_t_m, half_depth_m);
    return out;
}
