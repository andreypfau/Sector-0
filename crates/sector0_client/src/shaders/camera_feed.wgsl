// Sector-0 camera screen effects, following s0_uav_signal.fsh. Distort all
// scene attachments together, then process display-space color before the HUD.
fn feed_hash(p: vec2<f32>) -> f32 {
    var q = fract(p.xyx * 0.1031);
    q += vec3<f32>(dot(q, q.yzx + vec3<f32>(33.33)));
    return fract((q.x + q.y) * q.z);
}

fn feed_grid() -> vec2<f32> {
    let native = select(vec2<f32>(600.0, 338.0), vec2<f32>(480.0, 270.0), u.feed.x < 1.5);
    return mix(native, vec2<f32>(240.0, 135.0), u.feed.y);
}

fn feed_uv(uv: vec2<f32>, px: vec2<f32>) -> vec2<f32> {
    if (u.feed.x < 0.5 || u.feed.w > 0.5) { return uv; }
    let t = u.camera_world_y_time.z;
    let loss = u.feed.y;
    let grid = feed_grid();
    let analog = u.feed.x < 1.5;
    var p = uv;
    if (analog) {
        let row = floor(px.y * 0.5);
        let band = abs(fract(uv.y - t * 0.75 + 0.5) - 0.5);
        let tear = 1.0 - smoothstep(0.015, 0.075 + loss * 0.085, band);
        p.x += (feed_hash(vec2<f32>(row, floor(t * 36.0))) - 0.5) * loss * (0.010 + 0.068 * tear);
        p.y = fract(p.y + fract(t * 0.75) * max(loss - 0.65, 0.0) * 0.36);
    }
    // At full digital signal use native UVs. Coarse snapping aliases moving
    // shadow edges even with a perfectly stable world-space shadow atlas.
    let digital = select(0.64 + 0.24 * loss, 0.88 * smoothstep(0.03, 0.90, loss), u.optics_flags.x == 0u);
    let strength = select(digital, 0.52 + 0.36 * loss, analog);
    p = mix(p, (floor(p * grid) + 0.5) / grid, strength);
    if (!analog && loss > 0.14) {
        let tick = floor(t * 14.0);
        let cell = floor(px / 16.0);
        if (feed_hash(cell + vec2<f32>(19.3, 7.1) * tick) > 1.0 - (loss - 0.12) * 0.72) {
            let shift = vec2<f32>(feed_hash(cell + vec2<f32>(3.1, tick)), feed_hash(cell + vec2<f32>(9.7, tick)));
            p += (shift - 0.5) * vec2<f32>(0.085, 0.055) * loss;
        }
        let cell32 = floor(px / 32.0);
        if (feed_hash(cell32 + vec2<f32>(11.7, 23.9) * tick) > 1.0 - (loss - 0.25) * 0.52) {
            p = mix(p, (cell32 * 32.0 + 16.0) / vec2<f32>(u.optics_flags.zw), 0.55 * loss);
        }
    }
    return clamp(p, vec2<f32>(0.002), vec2<f32>(0.998));
}

fn feed_lens(center: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    let loss = u.feed.y;
    let radial = uv - 0.5;
    let radius = length(radial);
    let edge = smoothstep(0.18, 0.78, radius);
    let analog = u.feed.x < 1.5;
    let fringe = select(radial / max(radius, 0.001) * edge * (0.0008 + 0.0006 * edge + 0.0012 * loss),
                        vec2<f32>(0.0018 + 0.009 * loss, 0.0), analog);
    let r = textureSampleLevel(scene_tex, linear_sampler, uv + fringe, 0.0).r;
    let b = textureSampleLevel(scene_tex, linear_sampler, uv - fringe, 0.0).b;
    let rgb = mix(center, vec3<f32>(r, center.g, b), select(0.32 + 0.68 * loss, 1.0, analog));
    let grid = feed_grid();
    if (analog) {
        let tap = textureSampleLevel(scene_tex, linear_sampler, uv + vec2<f32>((0.85 + loss * 0.65) / grid.x, 0.0), 0.0);
        return mix(rgb, tap.rgb, 0.22 + 0.18 * loss);
    }
    let chroma_uv = (floor(uv * grid * 0.5) + 0.5) / (grid * 0.5);
    let c = textureSampleLevel(scene_tex, linear_sampler, chroma_uv, 0.0).rgb;
    let y = dot(rgb - c, vec3<f32>(0.299, 0.587, 0.114));
    return mix(rgb, max(c + y, vec3<f32>(0.0)), 0.14 + 0.74 * loss);
}

fn feed_finish(linear: vec3<f32>, uv: vec2<f32>, px: vec2<f32>) -> vec3<f32> {
    let loss = u.feed.y;
    let t = u.camera_world_y_time.z;
    let analog = u.feed.x < 1.5;
    var rgb = pow(clamp(linear, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2));
    // Compensate for the second loss of contrast under tree canopies in
    // daylight video. Keep black at zero and roll off before the sky and HUD.
    // A fixed curve avoids pumping when sunlit roofs cross the frame.
    if (u.optics_flags.x == 0u && u.camera_offset_pad.w > 0.5) {
        let day = smoothstep(0.08, 0.82, u.camera_world_y_time.w);
        let luma = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        let x = luma / 0.175;
        let toe = mix(0.30, 1.0, smoothstep(0.038, 0.118, luma));
        let fill = day * toe * select(1.0, 0.69, analog) / (1.0 + x * x * x * x);
        rgb *= vec3<f32>(1.0) + fill * vec3<f32>(1.66, 1.50, 1.18);
    }
    let lum = dot(rgb, vec3<f32>(0.299, 0.587, 0.114));
    var scan = 0.05;
    var vignette = 0.12;
    if (u.feed.w < 0.5) {
        if (analog) {
            let cell = floor(px * 0.5);
            let tick = floor(t * 48.0);
            let grain = feed_hash(cell + vec2<f32>(5.1, 11.9) * tick) * 2.0 - 1.0;
            rgb = mix(rgb, vec3<f32>(lum), smoothstep(0.25, 0.55, loss)) + grain * (0.032 + 0.045 * loss);
            let snow = step(0.5, feed_hash(cell + vec2<f32>(13.7, 7.3) * tick));
            rgb = mix(rgb, vec3<f32>(snow), loss * loss * (0.68 + 0.25 * u.feed.z));
            scan = 0.11 + 0.21 * loss;
            vignette = 0.18 + 0.24 * loss;
        } else {
            let compression = 0.28 + 0.72 * loss;
            let bucket = floor(t * 14.0);
            let jitter = feed_hash(floor(px / 8.0) + vec2<f32>(5.3, 13.1) * bucket) - 0.5;
            let levels = mix(42.0, 12.0, loss);
            rgb = mix(rgb, floor(rgb * levels + 0.5) / levels, 0.26 * compression + 0.52 * loss);
            rgb += vec3<f32>(jitter * (0.014 * compression + 0.032 * loss));
            let grain = feed_hash(floor(px) + vec2<f32>(17.3, 9.1) * floor(t * 30.0)) * 2.0 - 1.0;
            let visible = u.optics_flags.x == 0u;
            let noise = select(0.028 + 0.042 * loss, 0.008 + 0.062 * loss, visible);
            rgb += vec3<f32>(grain * noise * (1.65 - lum * 0.65));
            let tint = select(vec3<f32>(1.0), vec3<f32>(0.97, 0.99, 1.02), u.optics_flags.x == 0u);
            rgb = mix(rgb, tint * lum, select(0.23 + 0.12 * loss, 0.055 + 0.295 * loss, visible));
            rgb /= vec3<f32>(1.0) + max(rgb - 0.75, vec3<f32>(0.0)) * 0.35;
            rgb *= 1.0 - 0.75 * smoothstep(0.92, 1.0, loss);
            scan = 0.055 + 0.125 * loss;
            vignette = 0.20 + 0.16 * loss;
        }
    }
    let lines = 1.0 - step(0.5, fract(px.y * 0.5)) * scan;
    let lens = 1.0 - smoothstep(0.45, 0.92, length(uv - 0.5)) * vignette;
    return pow(clamp(rgb * lines * lens, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(2.2));
}
