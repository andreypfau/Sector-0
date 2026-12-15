// Sector-0 native 2D HUD, military optics reticle & 3D X-Ray / Own-Tank PiP composite shader.

struct HudUniforms {
    viewport: vec4<f32>, // (width, height, inv_w, inv_h)
    aperture: vec4<f32>, // (center_x, center_y, radius_px, scanline_strength)
}

struct HudVertex {
    @location(0) pos_px: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>, // perceptual sRGB RGBA
    @location(3) mode: f32,        // 0=solid, 1=font, 2=optics aperture, 3=own-tank 3D PiP, 4=X-Ray hitcam 3D PiP
}

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) mode: f32,
    @location(3) px: vec2<f32>,
}

@group(0) @binding(0) var<uniform> u: HudUniforms;
@group(0) @binding(1) var font_tex: texture_2d<f32>;
@group(0) @binding(2) var font_samp: sampler;
@group(0) @binding(3) var own_pip_tex: texture_2d<f32>;
@group(0) @binding(4) var hit_pip_tex: texture_2d<f32>;
@group(0) @binding(5) var pip_samp: sampler;
@group(0) @binding(6) var med_pip_tex: texture_2d<f32>;
@group(0) @binding(7) var med_icons_tex: texture_2d<f32>;
@group(0) @binding(8) var title_tex: texture_2d<f32>;
@group(0) @binding(9) var item_tex: texture_2d<f32>;

@vertex
fn vs_main(v: HudVertex) -> VsOut {
    var out: VsOut;
    let ndc_x = (v.pos_px.x * u.viewport.z) * 2.0 - 1.0;
    let ndc_y = 1.0 - (v.pos_px.y * u.viewport.w) * 2.0;
    out.clip_pos = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.uv = v.uv;
    out.color = v.color;
    out.mode = v.mode;
    out.px = v.pos_px;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    if (in.mode > 8.5) {
        let pixel = textureSampleLevel(item_tex, font_samp, in.uv, 0.0);
        if (pixel.a < 0.02) { discard; }
        // Cabinet material already carries directional light and a contact shadow.
        if (in.mode > 9.5) {
            return vec4<f32>(pixel.rgb, pixel.a * in.color.a);
        }
        // Lift dark outlines just enough to read against the olive tray.
        return vec4<f32>(pixel.rgb * 1.15 + vec3<f32>(0.034), pixel.a * in.color.a);
    }
    if (in.mode > 7.5) {
        // Cover the viewport, preserving the silhouette of the tower on narrow screens.
        let size = vec2<f32>(textureDimensions(title_tex));
        let ratio = (u.viewport.x * size.y) / (u.viewport.y * size.x);
        let scale = min(vec2<f32>(1.0), vec2<f32>(ratio, 1.0 / ratio));
        let uv = in.uv * scale + (1.0 - scale) * vec2<f32>(0.76, 0.50);
        let scene = textureSampleLevel(title_tex, pip_samp, uv, 0.0).rgb;
        let shade = mix(0.25, 1.0, smoothstep(0.14, 0.58, in.uv.x));
        let vignette = 1.0 - 0.34 * smoothstep(0.30, 0.70, distance(in.uv, vec2<f32>(0.5)));
        return vec4<f32>(scene * shade * vignette * in.color.a, 1.0);
    }
    if (in.mode > 6.5) {
        // Mode 7: Soft-feathered dark semi-transparent backing behind bottom-left own-tank X-Ray.
        let p = (in.uv - vec2<f32>(0.48, 0.58)) * vec2<f32>(2.05, 2.05);
        let d = length(p);
        let falloff = 1.0 - smoothstep(0.40, 1.0, d);
        let a = in.color.a * pow(falloff, 1.25);
        if (a <= 0.003) {
            discard;
        }
        let lin_rgb = pow(max(in.color.rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
        return vec4<f32>(lin_rgb, a);
    }

    if (in.mode > 5.5) {
        // Mode 6: Original Java pixel-art medical status icons (`med_icons.png`, nearest sampled).
        let s = textureSampleLevel(med_icons_tex, font_samp, in.uv, 0.0);
        let a = s.a * in.color.a;
        if (a <= 0.01) {
            discard;
        }
        return vec4<f32>(s.rgb * pow(max(in.color.rgb, vec3<f32>(0.0)), vec3<f32>(2.2)), a);
    }

    if (in.mode > 4.5) {
        // Mode 5: Original Java 3D Player Medical X-Ray offscreen PiP (un-premultiply Fresnel alpha).
        let s = textureSampleLevel(med_pip_tex, pip_samp, in.uv, 0.0);
        let a = s.a * in.color.a;
        if (a <= 0.004) {
            discard;
        }
        return vec4<f32>(s.rgb / max(s.a, 0.001), a);
    }

    if (in.mode > 3.5) {
        // Mode 4: 3D X-Ray Hitcam offscreen PiP (already linear via Rgba8UnormSrgb).
        let s = textureSampleLevel(hit_pip_tex, pip_samp, in.uv, 0.0);
        let a = s.a * in.color.a;
        if (a <= 0.004) {
            discard;
        }
        return vec4<f32>(s.rgb, a);
    }

    if (in.mode > 2.5) {
        // Mode 3: 3D Own-Tank Module Status Hologram offscreen PiP (un-premultiply cleanly).
        let s = textureSampleLevel(own_pip_tex, pip_samp, in.uv, 0.0);
        let a = s.a * in.color.a;
        if (a <= 0.004) {
            discard;
        }
        let rgb = clamp(s.rgb / max(s.a, 0.001), vec3<f32>(0.0), vec3<f32>(1.0));
        return vec4<f32>(rgb, a);
    }

    let lin_rgb = pow(max(in.color.rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
    var alpha = in.color.a;

    if (in.mode > 1.5) {
        // Mode 2: 100% opaque jet-black circular optics aperture + 2-tone metallic eyepiece bevel + inner optical vignette + scanlines.
        let d = length(in.px - u.aperture.xy);
        let r = u.aperture.z;
        let outer_mask = smoothstep(r - 1.2, r + 1.4, d);
        let inner_vig = smoothstep(r * 0.72, r - 1.5, d) * 0.34 * (1.0 - outer_mask);
        let outer_ring = exp(-pow((d - (r + 1.8)) * 0.55, 2.0));
        let inner_rim = exp(-pow((d - (r - 2.2)) * 0.85, 2.0));
        let scan = select(0.0, (sin(in.px.y * 1.57) * 0.5 + 0.5) * u.aperture.w, d < r - 1.5);
        let a = clamp(max(max(outer_mask, max(outer_ring * 0.94, inner_rim * 0.72)), max(inner_vig, scan)), 0.0, 1.0) * alpha;
        if (a <= 0.002) {
            discard;
        }
        let bevel_hi = vec3<f32>(0.055, 0.072, 0.090);
        let bevel_lo = vec3<f32>(0.016, 0.022, 0.030);
        let rim_rgb = mix(bevel_lo, bevel_hi, inner_rim);
        let rgb = mix(lin_rgb, rim_rgb, max(outer_ring * 0.65, inner_rim * 0.85) * (1.0 - outer_mask * 0.75));
        return vec4<f32>(rgb, a);
    }

    if (in.mode > 0.5) {
        let cov = textureSampleLevel(font_tex, font_samp, in.uv, 0.0).r;
        alpha = alpha * cov;
        if (alpha <= 0.01) {
            discard;
        }
    }

    return vec4<f32>(lin_rgb, alpha);
}
