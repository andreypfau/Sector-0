struct PostFinalUniforms {
    relative_from_clip: mat4x4<f32>,
    camera_world_y_time: vec4<f32>, // x = cam_world_y, y = ground_mist_base_y, z = time_sec, w = day_factor
    camera_offset_pad: vec4<f32>,   // xyz = camera_offset, w = input_is_hdr (1.0 or 0.0)
    sun_screen_dir: vec4<f32>,      // xy = sun_screen_uv, z = sun_vis (0..1), w = godrays_strength
    feed_horizon: vec4<f32>,        // xy = horizontal fade interval in blocks
    weather_combat: vec4<f32>,      // x = rain, y = combat_haze, z = blast_dust_veil, w = bloom_strength
    status_fx: vec4<f32>,           // x = concussion, y = medical_desat, z = uav_signal, w = scope_dof
    optics_flags: vec4<u32>,        // x = optics_mode (0=none,1=flir_w,2=flir_b,3=nvg), y = bit0:enable_atm | bit1:strategic_map, z = vp_w, w = vp_h
    shock_rings: array<vec4<f32>, 4>, // xy = screen_uv, z = radius_uv, w = strength
    feed: vec4<f32>, // x = camera profile, y = loss, z = interference, w = clean fiber
    medical: vec4<f32>, // low health, effective pain, tunnel, analgesic
    stimulant: vec4<f32>, // adrenaline, nausea
    scope: vec4<f32>, // aperture radius in screen heights, signed XY lag, lag magnitude
};

@group(0) @binding(0) var<uniform> u: PostFinalUniforms;
@group(0) @binding(1) var scene_tex: texture_2d<f32>;
@group(0) @binding(2) var bloom_tex: texture_2d<f32>;
@group(0) @binding(3) var depth_tex: texture_depth_2d;
@group(0) @binding(4) var light_gb_tex: texture_2d<f32>;
@group(0) @binding(5) var heat_tex: texture_2d<f32>;
@group(0) @binding(6) var linear_sampler: sampler;
@group(0) @binding(7) var capillary_tex: texture_2d<f32>;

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

fn unproject_relative(uv: vec2<f32>, rev_depth: f32) -> vec3<f32> {
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0);
    let p = u.relative_from_clip * vec4<f32>(ndc, rev_depth, 1.0);
    return p.xyz / max(abs(p.w), 1e-5) * sign(p.w);
}

fn hash21(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(12.9898, 78.233))) * 43758.5453);
}

fn aces_tonemap(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

// Linear HDR input. The first-person pass marks opaque pixels with alpha 4.
// Keep them out of the landscape exposure and the corner darkening.
fn field_tonemap(rgb: vec3<f32>, uv: vec2<f32>, foreground: bool) -> vec3<f32> {
    let luma_weights = vec3<f32>(0.2126, 0.7152, 0.0722);
    let day = smoothstep(0.0, 0.78, u.camera_world_y_time.w);
    let rain = clamp(u.weather_combat.x, 0.0, 1.0);
    if (foreground) {
        let lit = aces_tonemap(rgb);
        let neutral = 1.0 - smoothstep(0.03, 0.14, max(lit.r, max(lit.g, lit.b)) - min(lit.r, min(lit.g, lit.b)));
        return mix(vec3<f32>(dot(lit, luma_weights)), lit, 0.86 - 0.23 * neutral * day);
    }

    let centered = (uv - vec2<f32>(0.5)) * vec2<f32>(1.5, 1.0);
    let vig = 1.0 - 0.14 * dot(centered, centered);
    let y = dot(rgb, luma_weights);
    // Restrain vivid yellow-green biome tints without flattening stone or skin.
    let green = smoothstep(0.02, 0.31, (rgb.g - max(rgb.r, rgb.b)) / (y + 0.04));
    let blue = smoothstep(0.02, 0.27, rgb.b - max(rgb.g, rgb.r));
    let sat = mix(0.70, 0.79, day) - 0.16 * green - 0.15 * blue - 0.09 * rain;
    let muted = mix(vec3<f32>(y), rgb, sat);
    let tint = mix(vec3<f32>(0.86, 0.96, 1.07), vec3<f32>(1.02, 1.0, 0.94), day);
    let shade = 1.0 - smoothstep(0.015, 0.16, y);
    let balance = mix(tint, vec3<f32>(0.90, 1.0, 1.08), max(rain * 0.54, shade));
    let exposure = mix(0.55, 0.61, day) + 0.28 * shade - 0.055 * rain * day;
    let mapped = aces_tonemap(muted * balance * (exposure * vig));
    // Very slight cool lift in shadows keeps pixel detail at the foot of the curve.
    return mapped + vec3<f32>(0.0016, 0.0026, 0.0038) * (1.0 - mapped);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let dims = vec2<i32>(i32(u.optics_flags.z), i32(u.optics_flags.w));
    let sensor_uv = feed_uv(in.uv, in.pos.xy);
    let px = clamp(vec2<i32>(sensor_uv * vec2<f32>(dims)), vec2<i32>(0), dims - vec2<i32>(1));
    let rev_depth = textureLoad(depth_tex, px, 0);

    var dist_m = 2048.0;
    var horizontal_m = 2048.0;
    var world_y = u.camera_world_y_time.x;
    if (rev_depth > 0.000001) {
        let wp = unproject_relative(sensor_uv, rev_depth);
        dist_m = length(wp - u.camera_offset_pad.xyz);
        horizontal_m = length(wp.xz - u.camera_offset_pad.xz);
        world_y = u.camera_world_y_time.x + (wp.y - u.camera_offset_pad.y);
    }
    // 1.25 m foreground weapon/scope guard + HDR alpha tag (>2.0) written by 1P viewmodel pass.
    let raw_scene_a = textureLoad(scene_tex, px, 0).a;
    let fg_guard = select(0.0, 1.0, dist_m > 1.25 && raw_scene_a < 2.0);

    // 1. Depth-guarded shockwave air refraction (up to 4 rings).
    var sample_uv = sensor_uv;
    if (fg_guard > 0.5) {
        for (var i = 0u; i < 4u; i = i + 1u) {
            let ring = u.shock_rings[i];
            if (ring.w > 0.001) {
                let delta = in.uv - ring.xy;
                let r = length(delta);
                let band = exp(-pow((r - ring.z) * 18.0, 2.0)) * ring.w;
                sample_uv = clamp(sample_uv + normalize(delta + vec2<f32>(1e-5)) * (band * 0.015), vec2<f32>(0.0), vec2<f32>(1.0));
            }
        }
    }

    let t_med = u.camera_world_y_time.z;
    let aspect = min(f32(dims.x) / max(1.0, f32(dims.y)), 1.45);
    let centered = in.uv - vec2<f32>(0.5);
    let rad_med = length(centered * vec2<f32>(aspect, 1.0));
    let pk = u.medical.w;
    let morph = smoothstep(0.84, 0.94, pk);
    let boost = u.stimulant.x;
    let nausea = u.stimulant.y;
    if (nausea > 0.01 || morph > 0.005) {
        let sway = vec2<f32>(sin(in.uv.y*6.0+t_med*2.2)*0.006, cos(in.uv.x*5.0-t_med*1.9)*0.005);
        let swim = vec2<f32>(
            sin(sample_uv.y*5.2+t_med*1.15)*0.0028 + cos(sample_uv.x*3.1-t_med*0.72)*0.0018,
            cos(sample_uv.x*4.7+t_med*0.92)*0.0024 + sin(sample_uv.y*2.9+t_med*0.65)*0.0016);
        sample_uv = clamp(sample_uv + nausea*sway + morph*swim*mix(0.28,1.0,smoothstep(0.04,0.34,rad_med)),
            vec2<f32>(0.002),vec2<f32>(0.998));
    }
    var color = textureSampleLevel(scene_tex, linear_sampler, sample_uv, 0.0).rgb;
    let optics = u.optics_flags.x;
    let tint_med = select(0.25, 1.0, optics == 0u);
    let sharp = min(0.62, 0.42 * (pk * (1.0 - 0.55*morph) + boost));
    if (sharp > 0.01) {
        let dx = vec2<f32>(1.0/f32(dims.x),0.0);
        let dy = vec2<f32>(0.0,1.0/f32(dims.y));
        let neighbors = (textureSampleLevel(scene_tex,linear_sampler,sample_uv+dx,0.0).rgb +
            textureSampleLevel(scene_tex,linear_sampler,sample_uv-dx,0.0).rgb +
            textureSampleLevel(scene_tex,linear_sampler,sample_uv+dy,0.0).rgb +
            textureSampleLevel(scene_tex,linear_sampler,sample_uv-dy,0.0).rgb) * 0.25;
        color = max(vec3<f32>(0.0), color + (color-neighbors)*sharp);
    }
    if (morph > 0.005) {
        let offset = centered / max(0.001, length(centered)) * morph * smoothstep(0.06,0.75,rad_med)*0.0042*tint_med;
        let red = textureSampleLevel(scene_tex,linear_sampler,sample_uv+offset,0.0).r;
        let blue = textureSampleLevel(scene_tex,linear_sampler,sample_uv-offset,0.0).b;
        let halo = vec2<f32>(0.0045,0.0045*aspect)*(0.65+0.35*sin(t_med*0.85));
        let haze = (textureSampleLevel(scene_tex,linear_sampler,sample_uv+halo,0.0).rgb +
            textureSampleLevel(scene_tex,linear_sampler,sample_uv-halo,0.0).rgb +
            textureSampleLevel(scene_tex,linear_sampler,sample_uv+vec2<f32>(halo.x,-halo.y),0.0).rgb +
            textureSampleLevel(scene_tex,linear_sampler,sample_uv+vec2<f32>(-halo.x,halo.y),0.0).rgb)*0.25;
        color = mix(color,vec3<f32>(red,color.g,blue),morph*0.68*tint_med);
        color = mix(color,haze * vec3<f32>(1.10,1.01,0.86)+vec3<f32>(0.035,0.022,0.006),
            morph*(0.14+0.22*smoothstep(0.18,0.85,rad_med))*tint_med);
    }
    let visible_feed = u.feed.x > 0.5 && optics == 0u && u.feed.w < 0.5;

    // 2. Volumetric sun shafts (attenuated by smoke transmittance in scene_tex.a; opaque fog already
    // ran in hdr_lighting.wgsl BEFORE vfx_pass so smoke never clips at the horizon or ghosts tanks).
    let enable_atm = (u.optics_flags.y & 1u) != 0u;
    let strategic_map = (u.optics_flags.y & 2u) != 0u;
    // Soften sub-pixel terrain detail in elevated views. Keep silhouettes,
    // entity textures, near geometry and overlays at their native resolution.
    if ((strategic_map || visible_feed) && rev_depth > 0.000001 && dist_m > 20.0 && textureLoad(light_gb_tex, px, 0).a > 0.5) {
        let step_uv = vec2<f32>(0.55) / vec2<f32>(dims);
        let other = vec2<f32>(step_uv.x, -step_uv.y);
        let a = textureSampleLevel(scene_tex, linear_sampler, sample_uv - step_uv, 0.0).rgb;
        let b = textureSampleLevel(scene_tex, linear_sampler, sample_uv + step_uv, 0.0).rgb;
        let c = textureSampleLevel(scene_tex, linear_sampler, sample_uv - other, 0.0).rgb;
        let d = textureSampleLevel(scene_tex, linear_sampler, sample_uv + other, 0.0).rgb;
        let spread = max(max(abs(color - a), abs(color - b)), max(abs(color - c), abs(color - d)));
        let weight = 1.0 - smoothstep(0.05, 0.16, max(spread.r, max(spread.g, spread.b)));
        color = mix(color, (a + b + c + d) * 0.25, 0.62 * weight * smoothstep(20.0, 44.0, dist_m));
    }
    if (visible_feed) {
        color = feed_lens(color, sample_uv);
    }
    let smoke_trans = select(clamp(raw_scene_a, 0.0, 1.0), 1.0, raw_scene_a >= 2.0);
    if (enable_atm && !strategic_map && optics == 0u && u.camera_offset_pad.w > 0.5) {
        // Volumetric sun shafts (12-tap radial sky-occlusion march).
        let god_str = u.sun_screen_dir.w * u.sun_screen_dir.z * fg_guard * smoke_trans;
        if (god_str > 0.005) {
            let ray_step = (u.sun_screen_dir.xy - in.uv) / 12.0;
            var march_uv = in.uv;
            var shaft = 0.0;
            var decay = 1.0;
            for (var s = 0u; s < 12u; s = s + 1u) {
                march_uv = march_uv + ray_step;
                if (march_uv.x >= 0.0 && march_uv.x <= 1.0 && march_uv.y >= 0.0 && march_uv.y <= 1.0) {
                    let spx = clamp(vec2<i32>(march_uv * vec2<f32>(dims)), vec2<i32>(0), dims - vec2<i32>(1));
                    let sd = textureLoad(depth_tex, spx, 0);
                    shaft = shaft + select(0.0, 1.0, sd <= 0.000001) * decay;
                }
                decay = decay * 0.88;
            }
            let sun_tint = vec3<f32>(1.15, 0.96, 0.72) * u.camera_world_y_time.w;
            color = color + sun_tint * (shaft / 12.0) * god_str * 0.36;
        }
    }

    // 3. True HDR Dual-Kawase bloom composite.
    if (u.weather_combat.w > 0.001 && optics == 0u && u.camera_offset_pad.w > 0.5) {
        let bloom = textureSampleLevel(bloom_tex, linear_sampler, sensor_uv, 0.0).rgb;
        color = color + bloom * u.weather_combat.w;
    }

    // 4. Optics: FLIR (White-Hot / Black-Hot) or P43 NVG (encode perceptual -> linear for sRGB ViewTarget).
    if (optics == 1u || optics == 2u) {
        let luma = dot(aces_tonemap(color), vec3<f32>(0.299, 0.587, 0.114));
        let geo_heat = textureLoad(heat_tex, px, 0).r * smoke_trans;
        let gb_light = textureLoad(light_gb_tex, px, 0);
        // Vanilla mcrs entities have light.a == 0.0 while opaque terrain has 1.0.
        let vanilla_entity_heat = select(0.0, 0.82 * smoke_trans, rev_depth > 0.000001 && gb_light.a < 0.5 && geo_heat < 0.01);
        let sky_cold = select(0.03, 0.12 + luma * 0.20, rev_depth > 0.000001);
        let emissive_heat = clamp((dot(color, vec3<f32>(0.33)) - 1.1) * 0.5, 0.0, 1.0);
        var thermal = max(max(geo_heat, vanilla_entity_heat), max(mix(0.45, sky_cold, smoke_trans), emissive_heat));
        // Visible-light fog is bypassed in this palette. Match its horizontal
        // footprint without dimming a high camera looking straight down.
        if (u.feed.x > 0.5) {
            let fade = smoothstep(u.feed_horizon.x, u.feed_horizon.y, horizontal_m);
            thermal = mix(thermal, 0.03, fade);
        }
        let noise = (hash21(in.pos.xy + vec2<f32>(u.camera_world_y_time.z * 60.0, 1.0)) - 0.5) * 0.022;
        let scan = sin(in.pos.y * 1.5) * 0.012;
        thermal = clamp(thermal + noise + scan, 0.0, 1.0);
        if (optics == 2u) {
            thermal = 1.0 - thermal;
        }
        // Convert perceptual thermal gray to linear so hardware sRGB output preserves crisp black sky & bright hot spots.
        let perc = vec3<f32>(thermal * 0.96, thermal * 0.98, thermal);
        color = pow(perc, vec3<f32>(2.2));
    } else if (optics == 3u) {
        // P43 phosphor green NVG with low-light amplification + grain + tube vignette.
        let luma = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
        let amp = clamp(pow(luma * 2.4 + 0.03, 0.75), 0.0, 1.25);
        let grain = (hash21(in.pos.xy + vec2<f32>(u.camera_world_y_time.z * 90.0, 3.0)) - 0.5) * 0.08;
        let g = clamp(amp + grain, 0.0, 1.0);
        let rad = length((in.uv - vec2<f32>(0.5)) * vec2<f32>(1.55, 1.0));
        let tube = 1.0 - smoothstep(0.70, 1.02, rad);
        let perc = clamp(vec3<f32>(g * 0.16, g * 0.98, g * 0.34) * tube, vec3<f32>(0.0), vec3<f32>(1.0));
        color = pow(perc, vec3<f32>(2.2));
    }

    // 5. Status FX chain: concussion -> weapon_fx -> medical_fx -> uav_signal (strict order).
    let conc = u.status_fx.x;
    if (conc > 0.001) {
        let dir = in.uv - vec2<f32>(0.5, 0.5);
        let r = textureSampleLevel(scene_tex, linear_sampler, clamp(sample_uv + dir * (0.014 * conc), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).r;
        let g = textureSampleLevel(scene_tex, linear_sampler, sample_uv, 0.0).g;
        let b = textureSampleLevel(scene_tex, linear_sampler, clamp(sample_uv - dir * (0.014 * conc), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).b;
        if (optics == 0u) {
            let ca_delta = vec3<f32>(r - g, 0.0, b - g) * clamp(conc * 0.55, 0.0, 0.75);
            color = max(color + ca_delta, vec3<f32>(0.0));
        }
        color = mix(color, vec3<f32>(0.22, 0.20, 0.17), u.weather_combat.z * 0.35);
    }

    // Measure against the same physical aperture as the HUD and viewmodel.
    // Only the shadow shifts with the eye. The image stays fixed at center.
    let scope_dof = u.status_fx.w;
    if (optics == 0u && !strategic_map && u.feed.x < 0.5 && scope_dof > 0.001 && u.scope.x > 0.0) {
        let size = vec2<f32>(dims);
        let lens = centered * size / max(u.scope.x * size.y, 1.);
        let rad = length(lens);
        let outside = smoothstep(1.025, 1.22, rad);
        let blur_w = outside * scope_dof;
        if (blur_w > 0.01) {
            let px_step = clamp(size.y * 0.0048, 2., 7.) * blur_w / size;
            let offsets = array<vec2<f32>, 8>(
                vec2<f32>(1.,0.), vec2<f32>(-1.,0.), vec2<f32>(0.,1.), vec2<f32>(0.,-1.),
                vec2<f32>(0.4,0.4), vec2<f32>(-0.4,0.4), vec2<f32>(0.4,-0.4), vec2<f32>(-0.4,-0.4)
            );
            var sum = vec3<f32>(0.);
            for (var i = 0u; i < 8u; i++) {
                let uv = clamp(sample_uv + offsets[i] * px_step, vec2<f32>(0.), vec2<f32>(1.));
                sum += textureSampleLevel(scene_tex, linear_sampler, uv, 0.).rgb;
            }
            color = mix(color, sum * 0.125, blur_w * 0.91);
        }
        let crescent = smoothstep(0.79, 1.01, length(lens + u.scope.yz * 0.30));
        let shade = mix((0.42 + 0.49 * u.scope.w) * crescent, 0.51, outside);
        color *= 1. - shade * scope_dof;
    }

    // Medical FX: blood-loss desaturation + subtle crimson edge pulse.
    let med = u.status_fx.y;
    if (med > 0.001) {
        let gray = vec3<f32>(dot(color, vec3<f32>(0.299, 0.587, 0.114)));
        color = mix(color, gray, med * 0.65);
        let edge = smoothstep(0.35, 0.95, length((in.uv - vec2<f32>(0.5)) * vec2<f32>(1.4, 1.0)));
        let pulse = 0.7 + 0.3 * sin(u.camera_world_y_time.z * 5.2);
        color = mix(color, vec3<f32>(0.45, 0.02, 0.02), edge * med * 0.45 * pulse);
    }

    // UAV Signal static & EW jamming bars (strictly last before tonemap).
    let uav = u.status_fx.z;
    if (uav > 0.001 && u.feed.x < 0.5) {
        let static_n = hash21(vec2<f32>(floor(in.pos.x * 0.5), floor(in.pos.y * 0.5)) + vec2<f32>(u.camera_world_y_time.z * 120.0, 7.0));
        let bar = step(0.92 - uav * 0.25, fract(in.uv.y * 6.0 + u.camera_world_y_time.z * 1.3));
        color = mix(color, vec3<f32>(static_n), clamp(uav * (0.28 + bar * 0.45), 0.0, 0.85));
    }

    // 6. Tone map before sensor grain. The HUD is drawn separately.
    if (optics == 0u && u.camera_offset_pad.w > 0.5) {
        // The map stays evenly lit. The camera has its own lens falloff below.
        let aerial = strategic_map || u.feed.x > 0.5;
        let grade_uv = select(in.uv, vec2<f32>(0.5), aerial);
        color = field_tonemap(max(color, vec3<f32>(0.0)), grade_uv, !aerial && raw_scene_a >= 2.0);
    } else {
        color = clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    if (u.feed.x > 0.5) {
        color = feed_finish(color, in.uv, in.pos.xy);
    }
    // Java medical colors and falloff operate in display space. Keep the
    // capillary pattern independent of lens filtering and camera motion.
    let low_hp = u.medical.x;
    let pain = u.medical.y;
    let tunnel = u.medical.z;
    if (any(u.medical > vec4<f32>(0.0)) || boost > 0.0 || nausea > 0.0) {
        color = sqrt(clamp(color,vec3<f32>(0.0),vec3<f32>(1.0)));
        if (pk > 0.01) {
            let grain = fract(sin(dot(in.pos.xy + vec2<f32>(37.0,17.0)*t_med,vec2<f32>(12.9898,78.233)))*43758.5453);
            color += vec3<f32>((grain-0.5)*0.025*pk*(1.0-0.85*morph)*tint_med);
        }
        let throb = 0.5+0.5*sin(t_med*(4.8+pain*4.5));
        color = mix(color,vec3<f32>(0.42,0.04,0.05),smoothstep(0.22,0.84,rad_med)*pain*(0.58+0.42*throb*throb)*0.46*tint_med);
        let gray = dot(color,vec3<f32>(0.299,0.587,0.114));
        color = mix(color,vec3<f32>(gray),min(0.76,(low_hp*0.52+pain*0.36)*tint_med));
        if (low_hp > 0.01 || pain > 0.04) {
            let size = vec2<i32>(textureDimensions(capillary_tex));
            let coord = clamp(vec2<i32>(in.uv * vec2<f32>(size)),vec2<i32>(0),size-vec2<i32>(1));
            let cap = textureLoad(capillary_tex, coord, 0);
            let pulse = 0.82 + 0.18 * sin(u.camera_world_y_time.z * (5.6 + max(low_hp, pain) * 6.0));
            let alpha = clamp((low_hp * 0.92 + pain * 0.54) * smoothstep(0.055,0.93,cap.a) * pulse * tint_med, 0.0, 0.95);
            let red = mix(vec3<f32>(0.46, 0.03, 0.04), vec3<f32>(0.78, 0.07, 0.08), cap.r);
            color = mix(color, red, alpha);
        }
        color = mix(color,vec3<f32>(0.24,0.34,0.12),smoothstep(0.24,0.78,rad_med)*nausea*0.42*tint_med);
        if (morph > 0.005) {
            color = mix(color,color*vec3<f32>(1.06,1.01,0.90)+vec3<f32>(0.024,0.015,0.003),morph*0.42*tint_med);
            color = mix(color,max(color,vec3<f32>(0.32,0.22,0.09))+vec3<f32>(0.06,0.04,0.012),
                smoothstep(0.30,0.86,rad_med)*morph*0.22*tint_med);
        }
        if (boost>0.01) {
            let s1 = max(0.0,sin(t_med*6.07));
            let s2 = max(0.0,sin(t_med*6.07-0.55));
            let beat = min(1.0,pow(s1,6.0)+0.55*pow(s2,8.0));
            let luma = dot(color,vec3<f32>(0.299,0.587,0.114));
            var steel = mix(color,vec3<f32>(luma),0.28*boost*tint_med);
            steel = mix(steel,steel*steel*(3.0-2.0*steel),0.32*boost*tint_med);
            let cool = steel*vec3<f32>(0.84,1.0,1.15)+vec3<f32>(0.0,0.028,0.052)*max(0.0,1.0-luma*1.15);
            color = mix(color,cool,boost*(0.82+0.14*beat)*tint_med);
            let edge = smoothstep(mix(0.45,0.32,boost*(0.55+0.45*beat)),mix(0.90,0.75,boost*(0.50+0.50*beat)),rad_med)*boost;
            color *= 1.0-edge*(0.34+0.20*beat);
            color = mix(color,vec3<f32>(0.05,0.16,0.24),edge*(0.28+0.20*beat)*tint_med);
        }
        let vig = smoothstep(mix(0.48,0.20,tunnel),mix(0.92,0.66,tunnel),rad_med);
        color *= 1.0-vig*min(tunnel*0.84,0.88);
        color = clamp(color,vec3<f32>(0.0),vec3<f32>(1.0));
        color *= color;
    }
    return vec4<f32>(color, 1.0);
}
