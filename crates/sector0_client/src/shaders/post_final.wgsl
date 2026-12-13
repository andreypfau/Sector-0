struct PostFinalUniforms {
    relative_from_clip: mat4x4<f32>,
    camera_world_y_time: vec4<f32>, // x = cam_world_y, y = ground_mist_base_y, z = time_sec, w = day_factor
    camera_offset_pad: vec4<f32>,   // xyz = camera_offset, w = input_is_hdr (1.0 or 0.0)
    sun_screen_dir: vec4<f32>,      // xy = sun_screen_uv, z = sun_vis (0..1), w = godrays_strength
    fog_color_density: vec4<f32>,   // rgb = linear fog horizon tint, w = fog_strength
    weather_combat: vec4<f32>,      // x = rain, y = combat_haze, z = blast_dust_veil, w = bloom_strength
    status_fx: vec4<f32>,           // x = concussion, y = medical_desat, z = uav_signal, w = scope_dof
    optics_flags: vec4<u32>,        // x = optics_mode (0=none,1=flir_w,2=flir_b,3=nvg), y = bit0:enable_atm | bit1:strategic_map, z = vp_w, w = vp_h
    shock_rings: array<vec4<f32>, 4>, // xy = screen_uv, z = radius_uv, w = strength
};

@group(0) @binding(0) var<uniform> u: PostFinalUniforms;
@group(0) @binding(1) var scene_tex: texture_2d<f32>;
@group(0) @binding(2) var bloom_tex: texture_2d<f32>;
@group(0) @binding(3) var depth_tex: texture_depth_2d;
@group(0) @binding(4) var light_gb_tex: texture_2d<f32>;
@group(0) @binding(5) var heat_tex: texture_2d<f32>;
@group(0) @binding(6) var linear_sampler: sampler;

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

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let dims = vec2<i32>(i32(u.optics_flags.z), i32(u.optics_flags.w));
    let px = clamp(vec2<i32>(in.pos.xy), vec2<i32>(0), dims - vec2<i32>(1));
    let rev_depth = textureLoad(depth_tex, px, 0);

    var dist_m = 2048.0;
    var world_y = u.camera_world_y_time.x;
    if (rev_depth > 0.000001) {
        let wp = unproject_relative(in.uv, rev_depth);
        dist_m = length(wp - u.camera_offset_pad.xyz);
        world_y = u.camera_world_y_time.x + (wp.y - u.camera_offset_pad.y);
    }
    // 1.25 m foreground weapon/scope guard + HDR alpha tag (>2.0) written by 1P viewmodel pass.
    let raw_scene_a = textureLoad(scene_tex, px, 0).a;
    let fg_guard = select(0.0, 1.0, dist_m > 1.25 && raw_scene_a < 2.0);

    // 1. Depth-guarded shockwave air refraction (up to 4 rings).
    var sample_uv = in.uv;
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

    var color = textureSampleLevel(scene_tex, linear_sampler, sample_uv, 0.0).rgb;
    let optics = u.optics_flags.x;

    // 2. Volumetric sun shafts (attenuated by smoke transmittance in scene_tex.a; opaque fog already
    // ran in hdr_lighting.wgsl BEFORE vfx_pass so smoke never clips at the horizon or ghosts tanks).
    let enable_atm = (u.optics_flags.y & 1u) != 0u;
    let strategic_map = (u.optics_flags.y & 2u) != 0u;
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
        let bloom = textureSampleLevel(bloom_tex, linear_sampler, in.uv, 0.0).rgb;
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

    // Peripheral magnified-scope bokeh DoF (`status_fx.w`, depth-guarded outside ocular circle, day optics only).
    let scope_dof = u.status_fx.w;
    if (optics == 0u && scope_dof > 0.001 && fg_guard > 0.5) {
        let rad = length((in.uv - vec2<f32>(0.5)) * vec2<f32>(1.65, 1.0));
        let blur_w = smoothstep(0.30, 0.62, rad) * scope_dof;
        if (blur_w > 0.01) {
            let px_step = (1.0 / max(vec2<f32>(u.optics_flags.zw), vec2<f32>(1.0))) * (3.5 * blur_w);
            let b0 = textureSampleLevel(scene_tex, linear_sampler, clamp(sample_uv + vec2<f32>(px_step.x, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;
            let b1 = textureSampleLevel(scene_tex, linear_sampler, clamp(sample_uv - vec2<f32>(px_step.x, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;
            let b2 = textureSampleLevel(scene_tex, linear_sampler, clamp(sample_uv + vec2<f32>(0.0, px_step.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;
            let b3 = textureSampleLevel(scene_tex, linear_sampler, clamp(sample_uv - vec2<f32>(0.0, px_step.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;
            color = mix(color, (b0 + b1 + b2 + b3) * 0.25, blur_w * 0.72);
        }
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
    if (uav > 0.001) {
        let static_n = hash21(vec2<f32>(floor(in.pos.x * 0.5), floor(in.pos.y * 0.5)) + vec2<f32>(u.camera_world_y_time.z * 120.0, 7.0));
        let bar = step(0.92 - uav * 0.25, fract(in.uv.y * 6.0 + u.camera_world_y_time.z * 1.3));
        color = mix(color, vec3<f32>(static_n), clamp(uav * (0.28 + bar * 0.45), 0.0, 0.85));
    }

    // 6. Tactical vignette + ACES Filmic Tonemap (only when HDR or optics == 0).
    // In strategic M/G/P views, match Java's OpticsProfile.SUPPRESSED (zero vignette) and
    // calibrate linear exposure (0.62) so overhead grass & bright vehicles match Java s0_atmosphere
    // without blowing out highlights or dimming HUD overlays (drawn after this pass).
    if (optics == 0u && u.camera_offset_pad.w > 0.5) {
        if (strategic_map) {
            color = aces_tonemap(color * 0.58);
        } else {
            let centered = (in.uv - vec2<f32>(0.5)) * vec2<f32>(1.5, 1.0);
            let vig = clamp(1.0 - dot(centered, centered) * 0.16, 0.65, 1.0);
            color = aces_tonemap(color * vig);
        }
    } else {
        color = clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    return vec4<f32>(color, 1.0);
}
