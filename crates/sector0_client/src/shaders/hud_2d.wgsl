// Sector-0 native 2D HUD, SDF/frosted-glass UI engine, military optics reticle & 3D X-Ray / Own-Tank PiP composite shader.

struct HudUniforms {
    viewport: vec4<f32>, // (width, height, inv_w, inv_h)
    aperture: vec4<f32>, // (center_x, center_y, radius_px, scanline_strength)
}

struct HudVertex {
    @location(0) pos_px: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,  // perceptual sRGB RGBA
    @location(3) mode: f32,         // 0=solid, 1/1.25=font, 2=optics, 3..10=PiP/icons, 11=SDF fill, 12=SDF border, 13=SDF shadow, 14=SDF frosted glass
    @location(4) params: vec4<f32>, // SDF: (half_w, half_h, corner_or_neg_chamfer, extra_px)
}

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) mode: f32,
    @location(3) px: vec2<f32>,
    @location(4) params: vec4<f32>,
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
@group(0) @binding(10) var blur_tex: texture_2d<f32>;

fn sd_ui_shape(p: vec2<f32>, half_size: vec2<f32>, corner: f32) -> f32 {
    let b = max(half_size, vec2<f32>(0.0));
    let min_b = min(b.x, b.y);
    if (corner >= 0.0) {
        let r = clamp(corner, 0.0, min_b);
        let q = abs(p) - (b - vec2<f32>(r));
        return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
    }
    let c = clamp(-corner, 0.0, min_b);
    let q = abs(p) - b;
    return max(max(q.x, q.y), (q.x + q.y + c) * 0.70710678);
}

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
    out.params = v.params;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // Compute derivatives in uniform control flow before branching on `in.mode`.
    let sdf_d = sd_ui_shape(in.uv, in.params.xy, in.params.z);
    let sdf_aa = max(fwidth(sdf_d), 0.75);
    let font_size = vec2<f32>(textureDimensions(font_tex));
    let font_texel = in.uv * font_size;
    let font_fw = max(fwidth(font_texel), vec2<f32>(1e-4));

    if (in.mode > 13.5) {
        // Mode 14: Frosted-Glass Blur (quarter-res Kawase backdrop + light desat + tint under SDF mask).
        let cov = 1.0 - smoothstep(-sdf_aa, sdf_aa, sdf_d);
        if (cov <= 0.002) {
            discard;
        }
        let tint_a = clamp(in.color.a, 0.0, 1.0);
        let out_a = cov * clamp(tint_a / 0.35, 0.0, 1.0);
        if (out_a <= 0.002) {
            discard;
        }
        let screen_uv = clamp(in.clip_pos.xy * u.viewport.zw, vec2<f32>(0.0), vec2<f32>(1.0));
        let bg = textureSampleLevel(blur_tex, pip_samp, screen_uv, 0.0).rgb;
        let luma = dot(bg, vec3<f32>(0.2126, 0.7152, 0.0722));
        let frosted = mix(bg, vec3<f32>(luma), 0.25);
        let tint_lin = pow(max(in.color.rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
        let top_t = clamp(0.5 - in.uv.y / max(in.params.y * 2.0, 1.0), 0.0, 1.0);
        let rgb = mix(frosted, tint_lin, clamp(tint_a * 0.78, 0.0, 0.92)) + vec3<f32>(0.012 * top_t);
        return vec4<f32>(rgb, out_a);
    }

    if (in.mode > 12.5) {
        // Mode 13: Soft SDF drop shadow (Gaussian falloff fading cleanly to zero at quad boundary).
        let blur = max(in.params.w, 1.0);
        let d_out = max(sdf_d, 0.0);
        let gauss = exp(-(d_out * d_out) / max(2.0 * blur * blur, 1.0));
        let edge_fade = 1.0 - smoothstep(blur * 1.15, blur * 1.5, d_out);
        let a = in.color.a * gauss * edge_fade;
        if (a <= 0.002) {
            discard;
        }
        let lin_rgb = pow(max(in.color.rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
        return vec4<f32>(lin_rgb, a);
    }

    if (in.mode > 11.5) {
        // Mode 12: AA SDF border + subtle 1px top-edge specular sheen.
        let bw = max(in.params.w, 1.0);
        let outer = 1.0 - smoothstep(-sdf_aa, sdf_aa, sdf_d);
        let inner = 1.0 - smoothstep(-sdf_aa, sdf_aa, sdf_d + bw);
        let cov = clamp(outer - inner, 0.0, 1.0);
        let a = in.color.a * cov;
        if (a <= 0.002) {
            discard;
        }
        var lin_rgb = pow(max(in.color.rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
        let top_band = 1.0 - smoothstep(0.0, 2.5, in.uv.y - (-in.params.y + bw + 1.0));
        lin_rgb = mix(lin_rgb, vec3<f32>(1.0), top_band * 0.25);
        return vec4<f32>(lin_rgb, a);
    }

    if (in.mode > 10.5) {
        // Mode 11: AA SDF fill + vertical gradient (top/bottom vertex colors interpolated via `in.color`).
        let cov = 1.0 - smoothstep(-sdf_aa, sdf_aa, sdf_d);
        let a = in.color.a * cov;
        if (a <= 0.002) {
            discard;
        }
        let lin_rgb = pow(max(in.color.rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
        return vec4<f32>(lin_rgb, a);
    }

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

    if (abs(in.mode - 1.0) < 0.35) {
        // Modes 1.0 (foreground glyph) & 1.25 (drop shadow): sharp-bilinear AA via pip_samp.
        let p = font_texel - vec2<f32>(0.5);
        let base = floor(p);
        let f = fract(p);
        let f_sharp = clamp(
            (f - vec2<f32>(0.5)) / min(font_fw, vec2<f32>(1.0)) + vec2<f32>(0.5),
            vec2<f32>(0.0),
            vec2<f32>(1.0),
        );
        let sharp_uv = (base + f_sharp + vec2<f32>(0.5)) / font_size;
        let cov = textureSampleLevel(font_tex, pip_samp, sharp_uv, 0.0).r;
        alpha = alpha * cov;
        if (alpha <= 0.01) {
            discard;
        }
    }

    return vec4<f32>(lin_rgb, alpha);
}
