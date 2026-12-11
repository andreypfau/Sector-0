// Sector-0 native 2D HUD & military optics reticle shader (1-draw-call batched quads + 5x7 font atlas + aperture).

struct HudUniforms {
    viewport: vec4<f32>, // (width, height, inv_w, inv_h)
    aperture: vec4<f32>, // (center_x, center_y, radius_px, scanline_strength)
}

struct HudVertex {
    @location(0) pos_px: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>, // perceptual sRGB RGBA
    @location(3) mode: f32,        // 0.0 = solid, 1.0 = glyph atlas, 2.0 = circular aperture mask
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
    let lin_rgb = pow(max(in.color.rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
    var alpha = in.color.a;

    if (in.mode > 1.5) {
        // Mode 2: Circular 1P optics black aperture + subtle sensor scanlines inside circle.
        let d = length(in.px - u.aperture.xy);
        let r = u.aperture.z;
        let edge = smoothstep(r - 2.0, r + 1.5, d);
        let scan = select(0.0, (sin(in.px.y * 1.57) * 0.5 + 0.5) * u.aperture.w, d < r);
        let a = clamp(max(edge, scan), 0.0, 1.0) * alpha;
        if (a <= 0.002) {
            discard;
        }
        return vec4<f32>(lin_rgb, a);
    }

    if (in.mode > 0.5) {
        let cov = textureSample(font_tex, font_samp, in.uv).r;
        alpha = alpha * cov;
        if (alpha <= 0.01) {
            discard;
        }
    }

    return vec4<f32>(lin_rgb, alpha);
}
