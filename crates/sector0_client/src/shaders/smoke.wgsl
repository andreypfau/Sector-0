// Volumetric pixel-styled tactical smoke: depth-clipped against world geometry,
// domain-warped 8x8x8 server density lattice, fine ~0.22 m world-space pixel billow-fBM
// with swirling curl edges, IGN ray jitter, soft block depth fade, and directional sun/sky/fog lighting.
struct Layer { sphere: vec4<f32>, shape: vec4<f32> }
struct Scene {
    inverse: mat4x4<f32>,
    eye: vec4<f32>,      // .xyz = camera offset, .w = wind phase
    info: vec4<f32>,     // .x = count, .y = day, .z = use_hdr, .w = detail (0..1)
    sun_dir: vec4<f32>,  // .xyz = world sun direction, .w = time_sec
    sun_col: vec4<f32>,  // .xyz = lit smoke color, .w = sky ambient
    fog_col: vec4<f32>,  // .xyz = horizon fog color, .w = fog density
    viewport: vec4<f32>, // .xy = smoke RT size, .zw = full-res depth size
    clouds: array<Layer, 48>,
}
@group(0) @binding(0) var<uniform> u: Scene;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var volumes: texture_3d<f32>;
@group(0) @binding(3) var lattice: sampler;

// Interleaved Gradient Noise for banding-free ray jitter without temporal swimming.
fn ign(px: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(px, vec2<f32>(0.06711056, 0.00583715))));
}

fn hash3(p: vec3<f32>, seed: f32) -> f32 {
    let c = vec3<u32>(vec3<i32>(p));
    var h = (c.x * 295075153u) ^ (c.y * 536870909u) ^ (c.z * 668265263u) ^ u32(seed);
    h = (h ^ (h >> 16u)) * 2246822519u;
    return f32((h ^ (h >> 13u)) & 255u) / 255.0;
}

// Smooth value noise over a fine quantized lattice so smoke billows organically
// while keeping crisp Minecraft/Sector-0 pixel edges (~0.22 m world texels).
fn vnoise(x: vec3<f32>, seed: f32) -> f32 {
    let i = floor(x);
    let f = fract(x);
    let s = f * f * (3.0 - 2.0 * f);
    let n000 = hash3(i + vec3<f32>(0., 0., 0.), seed);
    let n100 = hash3(i + vec3<f32>(1., 0., 0.), seed);
    let n010 = hash3(i + vec3<f32>(0., 1., 0.), seed);
    let n110 = hash3(i + vec3<f32>(1., 1., 0.), seed);
    let n001 = hash3(i + vec3<f32>(0., 0., 1.), seed);
    let n101 = hash3(i + vec3<f32>(1., 0., 1.), seed);
    let n011 = hash3(i + vec3<f32>(0., 1., 1.), seed);
    let n111 = hash3(i + vec3<f32>(1., 1., 1.), seed);
    let nx00 = mix(n000, n100, s.x);
    let nx10 = mix(n010, n110, s.x);
    let nx01 = mix(n001, n101, s.x);
    let nx11 = mix(n011, n111, s.x);
    return mix(mix(nx00, nx10, s.y), mix(nx01, nx11, s.y), s.z);
}

// Each slot owns exactly eight slices. Filtering reaches texel centers, never another cloud.
// Domain-warping the lookup breaks up the coarse 8x8x8 cell grid at wall/blast boundaries.
fn multiplier(p: vec3<f32>, slot: f32, growth: f32, warp: vec3<f32>) -> f32 {
    if slot <= 0.0 { return 1.0; }
    let pw = p + warp * 0.075;
    let texel = clamp(pw * (4.0 * growth) + 4.0, vec3<f32>(0.5), vec3<f32>(7.5));
    let coord = (texel + vec3<f32>(0., 0., 8. * (slot - 1.))) / vec3<f32>(textureDimensions(volumes));
    let raw = textureSampleLevel(volumes, lattice, coord, 0.).r;
    // Shape density contrast so trilinear neighbor bleed does not wash out CS2-style bullet tunnels.
    return smoothstep(0.08, 0.86, raw);
}

@vertex
fn vs(@builtin(vertex_index) n: u32) -> @builtin(position) vec4<f32> {
    let v = vec2<f32>(f32((n << 1u) & 2u), f32(n & 2u));
    return vec4<f32>(v * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let dims = vec2<f32>(textureDimensions(depth_tex));
    let out_dims = max(u.viewport.xy, vec2<f32>(1.0));
    let uv = pixel.xy / out_dims;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    // Sample two opposite corners of the 2x2 full-res depth footprint; max() in reverse-Z
    // selects the nearest foreground occluder so half-res smoke never bleeds over wall edges.
    let max_px = vec2<i32>(dims) - vec2<i32>(1);
    let base_px = vec2<i32>(uv * dims);
    let dp0 = clamp(base_px, vec2<i32>(0), max_px);
    let dp1 = clamp(base_px + vec2<i32>(1, 1), vec2<i32>(0), max_px);
    let z = max(textureLoad(depth_tex, dp0, 0), textureLoad(depth_tex, dp1, 0));
    let h = u.inverse * vec4<f32>(ndc, max(z, 0.00001), 1.0);
    let ray = h.xyz / h.w - u.eye.xyz;
    let limit = select(length(ray), 10000.0, z <= 0.000001);
    let dir = normalize(ray);

    let jitter = ign(pixel.xy);
    let sun = normalize(u.sun_dir.xyz);
    let cos_sun = dot(dir, sun);
    let mie = 0.08 + 0.24 * pow(clamp(cos_sun * 0.5 + 0.5, 0.0, 1.0), 3.0);

    var transmittance = 1.0;
    var accum_rgb = vec3<f32>(0.0);
    let count = u32(u.info.x);
    let steps = select(8u, 10u, u.info.w > 0.75);

    for (var i = 0u; i < count; i++) {
        if transmittance < 0.025 { break; }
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

        let step_len = (last - first) / f32(steps);
        let growth = 1.0 - 0.65 * exp(-1.6 * c.shape.z);
        let age = c.shape.z;
        let phase = c.shape.y + age * 0.65;
        let wind_phase = u.eye.w + dot(c.sphere.xz, vec2<f32>(4., 3.)) * (6.2831853 / 128.);
        let gust = 0.48 + 0.40 * sin(wind_phase);
        let lean = vec2<f32>(0.8, 0.6) * (0.075 + 0.145 * gust);
        let drift_vec = vec3<f32>(lean.x, 0.22, lean.y) * (age * 0.42);

        for (var j = 0u; j < steps; j++) {
            let at = first + (f32(j) + jitter) * step_len;
            if at >= limit { break; }
            let local_m = dir * at - to;
            let p = local_m / r;

            // Pixel-quantized world-scale coordinates (~0.24 m voxel grain) eliminate giant cubes
            // while keeping crisp Sector-0 pixel-art billow texture.
            let q_m = floor((local_m - drift_vec) * 4.2) * 0.238;
            let n_coarse = vnoise(q_m * 0.62 + vec3<f32>(0.0, -age * 0.28, 0.0), c.shape.y);
            let n_fine = vnoise(q_m * 1.45 + vec3<f32>(phase * 0.22, -age * 0.55, -phase * 0.18), c.shape.y + 17.0);
            let billow = abs(n_coarse * 2.0 - 1.0) * 0.65 + n_fine * 0.35;

            let curl_a = sin(dot(p, vec3<f32>(4.2, 2.6, -3.4)) - phase);
            let curl_b = cos(dot(p, vec3<f32>(-3.6, 4.8, 2.7)) + phase * 0.72);
            let curl_c = sin(dot(p, vec3<f32>(2.9, -3.5, 4.4)) + phase * 0.48);
            let warp = vec3<f32>(curl_a, curl_b, curl_c);

            // Organic swirling silhouette + soft upper plume lean.
            let shift = lean * max(p.y + 0.15, 0.0);
            let puffy = vec3<f32>(p.x - shift.x, p.y * 1.03, p.z - shift.y) + warp * (0.075 + 0.055 * billow);
            let edge = 0.86 + (billow - 0.45) * 0.24;
            let radial = length(puffy);
            let falloff = 1.0 - smoothstep(0.32, edge, radial);
            if falloff <= 0.002 { continue; }

            // Soft depth fade against walls, ground, and vehicles (kills hard polygon cuts).
            let soft_geom = smoothstep(0.0, 0.48, limit - at);
            let mask = multiplier(p, c.shape.w, growth, warp);
            let density = falloff * mask * soft_geom * (0.64 + 0.52 * billow);
            let seg_tau = c.shape.x * density * step_len * 0.92;
            if seg_tau <= 0.0005 { continue; }

            // Directional sun scattering + vertical sky gradient + dense core self-shadowing.
            let sun_side = clamp(dot(p, sun) * 0.55 + 0.55, 0.0, 1.0);
            let top_hemi = clamp(p.y * 0.5 + 0.55, 0.0, 1.0);
            let core_ao = mix(0.62, 1.0, smoothstep(0.0, 0.85, radial));
            let rim = u.info.w * (0.09 * (1.0 - falloff) + 0.07 * curl_a);
            let direct = u.sun_col.rgb * (0.48 + 0.52 * sun_side + mie) * u.info.y;
            let ambient = mix(vec3<f32>(0.11, 0.13, 0.16), vec3<f32>(0.42, 0.45, 0.49), u.info.y)
                * (0.72 + 0.38 * top_hemi) * u.sun_col.w;
            var sample_col = (direct * 0.58 + ambient) * core_ao * (0.86 + 0.24 * billow + rim);
            // Distance fog integration so far smoke melts smoothly into horizon haze.
            let fog_f = 1.0 - exp(-at * u.fog_col.w);
            sample_col = mix(sample_col, u.fog_col.rgb, clamp(fog_f, 0.0, 0.72));

            let seg_alpha = 1.0 - exp(-seg_tau);
            accum_rgb += transmittance * seg_alpha * sample_col;
            transmittance *= (1.0 - seg_alpha);
        }
    }

    let alpha = 1.0 - transmittance;
    if alpha < 0.002 {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    // Premultiplied alpha keeps bilinear half-res upsampling free of dark halo seams.
    return vec4<f32>(accum_rgb, alpha);
}
