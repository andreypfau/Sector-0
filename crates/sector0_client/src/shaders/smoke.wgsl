// Integrate only the part of each volume in front of opaque geometry.
// Accumulate optical thickness, so overlapping clouds need no centre sorting.
struct Layer { sphere: vec4<f32>, shape: vec4<f32> }
struct Scene {
    inverse: mat4x4<f32>,
    eye: vec4<f32>,
    info: vec4<f32>,
    clouds: array<Layer, 48>,
}
@group(0) @binding(0) var<uniform> u: Scene;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var volumes: texture_3d<f32>;
@group(0) @binding(3) var lattice: sampler;

// Each slot owns exactly eight slices. Filtering can reach the centre of
// the last texel, never the first value of another cloud.
fn multiplier(p: vec3<f32>, slot: f32, growth: f32) -> f32 {
    if slot <= 0.0 { return 1.0; }
    let texel = clamp(p * (4.0 * growth) + 4.0, vec3<f32>(0.5), vec3<f32>(7.5));
    let coord = (texel + vec3<f32>(0.,0.,8.*(slot-1.))) / vec3<f32>(textureDimensions(volumes));
    return textureSampleLevel(volumes, lattice, coord, 0.).r;
}

@vertex
fn vs(@builtin(vertex_index) n: u32) -> @builtin(position) vec4<f32> {
    let v = vec2<f32>(f32((n << 1u) & 2u), f32(n & 2u));
    return vec4<f32>(v * 2.0 - 1.0, 0.0, 1.0);
}

fn grain(cell: vec3<f32>, seed: f32) -> f32 {
    let c = vec3<u32>(vec3<i32>(cell));
    var h = (c.x * 295075153u) ^ (c.y * 536870909u) ^ (c.z * 668265263u) ^ u32(seed);
    h = (h ^ (h >> 16u)) * 2246822519u;
    return f32((h ^ (h >> 13u)) & 255u) / 255.0;
}

@fragment
fn fs(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = pixel.xy / vec2<f32>(textureDimensions(depth_tex));
    let ndc = vec2<f32>(uv.x*2.0-1.0, 1.0-uv.y*2.0);
    let z = textureLoad(depth_tex, vec2<i32>(pixel.xy), 0);
    let h = u.inverse * vec4<f32>(ndc, max(z, 0.00001), 1.0);
    let ray = h.xyz / h.w - u.eye.xyz;
    let limit = select(length(ray), 10000.0, z <= 0.000001);
    let dir = normalize(ray);
    var tau = 0.0;
    var light = 0.0;
    for (var i=0u; i<u32(u.info.x); i++) {
        let c = u.clouds[i];
        let to = c.sphere.xyz - u.eye.xyz;
        let r = c.sphere.w;
        let mid = dot(to,dir);
        let lateral = to - dir * mid;
        let chord = r*r - dot(lateral,lateral);
        if chord <= 0.0 { continue; }
        let half_len = sqrt(chord);
        let first = max(mid - half_len, 0.0);
        let last = min(mid + half_len, limit);
        if last <= first { continue; }
        let step_len = (last-first)/8.0;
        let growth = 1.0 - 0.65 * exp(-1.6*c.shape.z);
        let phase = c.shape.y + c.shape.z * 0.61;
        let wind_phase = u.eye.w + dot(c.sphere.xz, vec2<f32>(4., 3.)) * (6.2831853 / 128.);
        let gust = 0.48 + 0.40 * sin(wind_phase);
        let lean = vec2<f32>(0.8, 0.6) * (0.075 + 0.135 * gust);
        // Pixels remain anchored to the cloud, including when the camera is inside.
        for (var j=0u; j<8u; j++) {
            let at = first + (f32(j)+0.5)*step_len;
            let p = (dir * at - to)/r;
            let cell = floor(p * 7.0);
            let variation = grain(cell, c.shape.y);
            let curl = sin(dot(p,vec3<f32>(4.5,2.4,-3.6)) - phase);
            let roll = sin(dot(p,vec3<f32>(-3.8,5.1,2.9)) + phase*0.64);
            // Shared silhouette. Presets affect lighting detail only.
            let edge = 0.82 + (variation-0.5)*0.20 + 0.102*curl + 0.068*roll;
            // Bend only the upper fringe. Voxel coordinates, the base and
            // the central density stay fixed in the replicated volume.
            let shift = lean * max(p.y, 0.);
            let puffy = vec3<f32>(p.x - shift.x, p.y * 1.04, p.z - shift.y);
            let falloff = 1.0-smoothstep(0.37,edge,length(puffy));
            let density = falloff * multiplier(p, c.shape.w, growth);
            let amount = c.shape.x * density * (0.62+0.38*variation) * step_len;
            let rim = u.info.w * (0.08*roll + 0.07*curl + 0.10*(0.5-falloff));
            tau += amount;
            light += amount * (0.74 + 0.21*p.y + 0.16*variation + rim);
        }
    }
    if tau < 0.001 { discard; }
    let tone = (0.10+0.90*u.info.y) * light/tau;
    let color = mix(vec3<f32>(0.31,0.32,0.33),vec3<f32>(0.38,0.39,0.40),u.info.z);
    return vec4<f32>(color*tone, 1.0-exp(-tau*0.82));
}
