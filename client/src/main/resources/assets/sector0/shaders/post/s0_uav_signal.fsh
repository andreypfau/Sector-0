#version 330
#extension GL_ARB_separate_shader_objects : require

uniform sampler2D InSampler;

layout(location = 0) in vec2 texCoord;

layout(std140) uniform SamplerInfo {
    vec2 OutSize;
    vec2 InSize;
};

layout(std140) uniform UavSignalData {
    vec4 U0; // x=signalMode (0=off,1=analogFpv,2=digitalHd,3=lancetCam), y=linkQ [0..1], z=jammerInt [0..1], w=fiberFlag [0|1]
    vec4 U1; // x=vSyncRollPhase, y=freezeHold01 [0..1], z=flirFeed01 [0..1], w=scanlineStrength [0..1]
    vec4 U2; // x=timeSec, y=vignetteStr, z=thermalGain, w=reserved
};

layout(location = 0) out vec4 fragColor;

float hash12(vec2 p) {
    vec3 p3 = fract(vec3(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

float hash11(float p) {
    p = fract(p * 0.1031);
    p *= p + 33.33;
    p *= p + p;
    return fract(p);
}

void main() {
    float mode = U0.x;
    if (mode < 0.5) {
        fragColor = texture(InSampler, texCoord);
        return;
    }

    float linkQ = clamp(U0.y, 0.0, 1.0);
    float jammerInt = clamp(U0.z, 0.0, 1.0);
    bool fiberIntact = U0.w > 0.5;
    float rollPhase = U1.x;
    float freezeHold = clamp(U1.y, 0.0, 1.0);
    float scanStr = clamp(U1.w, 0.0, 1.0);
    float t = U2.x;
    float vigStr = clamp(U2.y, 0.0, 1.0);

    vec2 centered = texCoord - vec2(0.5);
    float rad = length(centered);

    // Mode 1: Analog FPV (NTSC/PAL RF video link or crystal-clear fiber-optic tether).
    if (mode < 1.5) {
        if (fiberIntact) {
            vec4 clean = texture(InSampler, texCoord);
            float scan = 1.0 - step(0.5, fract(gl_FragCoord.y * 0.5)) * clamp(scanStr, 0.0, 0.08);
            float vig = 1.0 - smoothstep(0.42, 0.90, rad) * clamp(vigStr, 0.0, 0.25);
            fragColor = vec4(clamp(clean.rgb * scan * vig, 0.0, 1.0), clean.a);
            return;
        }

        float bad = clamp(1.0 - linkQ, 0.0, 1.0);
        float bandCenter = fract(rollPhase);
        float dBand = abs(texCoord.y - bandCenter);
        dBand = min(dBand, 1.0 - dBand);
        float bandMask = 1.0 - smoothstep(0.015, 0.075 + bad * 0.085, dBand);

        float rowCell = floor(gl_FragCoord.y / 2.0);
        float tickFast = floor(t * 36.0);
        float lineJitter = (hash12(vec2(rowCell, tickFast)) - 0.5) * (0.010 * bad + 0.068 * bad * bandMask);
        float vRoll = bad > 0.65 ? fract(rollPhase * 0.75) * (bad - 0.65) * 0.36 : 0.0;
        vec2 baseUv = vec2(clamp(texCoord.x + lineJitter, 0.002, 0.998), fract(texCoord.y + vRoll));

        // PAL/NTSC R/B chromatic shift + progressive desaturation into B&W at bad > 0.55.
        float chr = (0.0012 + 0.0090 * bad) * (1.0 + bandMask * 1.35);
        vec4 centerSample = texture(InSampler, baseUv);
        float rChan = texture(InSampler, clamp(baseUv + vec2(chr, 0.0), 0.002, 0.998)).r;
        float bChan = texture(InSampler, clamp(baseUv - vec2(chr, 0.0), 0.002, 0.998)).b;
        vec3 col = vec3(rChan, centerSample.g, bChan);

        float luma = dot(col, vec3(0.299, 0.587, 0.114));
        float desat = smoothstep(0.25, 0.55, bad);
        col = mix(col, vec3(luma), desat);

        // Coarse 2x2 pixel-block RF snow snapped to floor(gl_FragCoord.xy / 2.0) for Minecraft coherence.
        vec2 snowCell = floor(gl_FragCoord.xy / 2.0);
        float snowSeed = floor(t * 48.0);
        float snowNoise = hash12(snowCell + vec2(snowSeed * 13.7, snowSeed * 7.3));
        float snowSpark = step(0.5, snowNoise) * 0.88 + 0.06;
        float snowAmt = clamp(bad * bad * (0.68 + 0.25 * jammerInt) * (1.0 + bandMask * 1.15), 0.0, 0.95);
        col = mix(col, vec3(snowSpark), snowAmt * (0.35 + 0.65 * abs(snowNoise - 0.5) * 2.0));

        // Horizontal RF tear streaks across 2px scan rows at medium-to-heavy jamming.
        float streakCell = floor(gl_FragCoord.x / 10.0);
        float streakRng = hash12(vec2(streakCell, rowCell + snowSeed * 19.1));
        if (bad > 0.28 && streakRng > (1.0 - 0.24 * bad - 0.22 * bandMask * bad)) {
            float brightStreak = step(0.45, hash11(rowCell * 3.1 + snowSeed));
            col = mix(col, vec3(brightStreak * 0.92 + 0.04), 0.55 + 0.35 * bad);
        }

        // Complete signal loss darken + heavy snow veil below 5% link quality.
        float lossMask = max(freezeHold, 1.0 - smoothstep(0.02, 0.08, linkQ));
        if (lossMask > 0.01) {
            float lossSnow = hash12(snowCell + vec2(floor(t * 24.0) * 5.3, 17.9));
            vec3 staticVeil = vec3(0.08 + 0.36 * step(0.62, lossSnow));
            col = mix(col, staticVeil, lossMask * 0.84);
        }

        float scan = 1.0 - step(0.5, fract(gl_FragCoord.y * 0.5)) * clamp(scanStr * (1.0 + bad * 0.45), 0.0, 0.34);
        float vig = 1.0 - smoothstep(0.38, 0.88, rad) * vigStr;
        fragColor = vec4(clamp(col * scan * vig, 0.0, 1.0), centerSample.a);
        return;
    }

    // Mode 2/3: Digital HD stream (Mavic 3T / RQ-20 Puma / Lancet-3).
    float bad = clamp(1.0 - linkQ, 0.0, 1.0);
    vec2 uv = texCoord;
    vec2 cell16 = floor(gl_FragCoord.xy / 16.0);
    vec2 cell32 = floor(gl_FragCoord.xy / 32.0);
    float frameBucket = floor(t * 14.0);

    float rng16 = hash12(cell16 + vec2(frameBucket * 19.3, frameBucket * 7.1));
    float rng32 = hash12(cell32 + vec2(frameBucket * 11.7, frameBucket * 23.9));

    if (bad > 0.14) {
        float thresh16 = 1.0 - clamp((bad - 0.12) * 0.72, 0.0, 0.76);
        if (rng16 > thresh16) {
            vec2 tileDisp = vec2(
                (hash12(cell16 + vec2(3.1, frameBucket)) - 0.5) * 0.085 * bad,
                (hash12(cell16 + vec2(9.7, frameBucket)) - 0.5) * 0.055 * bad
            );
            uv += tileDisp;
        }
        float thresh32 = 1.0 - clamp((bad - 0.25) * 0.52, 0.0, 0.62);
        if (rng32 > thresh32) {
            vec2 blockSnap = (cell32 * 32.0 + vec2(16.0)) / max(OutSize, vec2(1.0));
            uv = mix(uv, blockSnap, 0.55 * bad);
        }
    }

    // Stretched torn horizontal scan strips below 25% link quality.
    if (linkQ < 0.25) {
        float tearSeverity = clamp((0.25 - linkQ) / 0.25, 0.0, 1.0);
        float stripRow = floor(gl_FragCoord.y / 8.0);
        float stripRng = hash12(vec2(stripRow, floor(t * 18.0)));
        if (stripRng > (0.72 - 0.42 * tearSeverity)) {
            float smearX = floor(uv.x * 8.0) / 8.0 + 0.04 * (hash11(stripRow + frameBucket) - 0.5);
            uv.x = mix(uv.x, smearX, 0.72 + 0.25 * tearSeverity);
            uv.y += (hash11(stripRow * 2.7 + frameBucket) - 0.5) * 0.04 * tearSeverity;
        }
    }

    vec2 clampedUv = clamp(uv, 0.002, 0.998);
    vec4 baseSample = texture(InSampler, clampedUv);
    vec3 col = baseSample.rgb;

    // Green/magenta corrupted YUV macroblocks at bad > 0.55.
    if (bad > 0.55) {
        float yuvProb = clamp((bad - 0.55) * 1.15, 0.0, 0.68);
        float yuvRng = hash12(cell16 + vec2(frameBucket * 31.1, 5.7));
        if (yuvRng > (1.0 - yuvProb)) {
            float isGreen = step(0.5, hash12(cell16 + vec2(17.3, frameBucket * 3.7)));
            vec3 yuvTint = mix(vec3(0.86, 0.14, 0.78), vec3(0.08, 0.78, 0.22), isGreen);
            vec3 quantCol = floor(col * 4.0) / 4.0;
            col = mix(quantCol, yuvTint, 0.52 + 0.30 * bad);
        }
    }

    // Darkened freeze / signal-loss veil below 5% link quality (freezeHold01).
    float lostMask = max(freezeHold, 1.0 - smoothstep(0.02, 0.08, linkQ));
    if (lostMask > 0.01) {
        vec2 freezeUv = clamp((cell32 * 32.0 + vec2(16.0)) / max(OutSize, vec2(1.0)), 0.002, 0.998);
        vec3 frozenBlock = texture(InSampler, freezeUv).rgb;
        col = mix(col, frozenBlock * 0.28 + vec3(0.03, 0.04, 0.05), lostMask * 0.85);
        float stuckRng = hash12(cell32 + vec2(71.3, floor(t * 4.0)));
        if (stuckRng > 0.84) {
            vec3 stuckTint = stuckRng > 0.92 ? vec3(0.08, 0.55, 0.16) : vec3(0.55, 0.10, 0.50);
            col = mix(col, stuckTint, lostMask * 0.55);
        }
    }

    float scan = 1.0 - step(0.5, fract(gl_FragCoord.y * 0.5)) * clamp(scanStr, 0.0, 0.18);
    float vig = 1.0 - smoothstep(0.45, 0.92, rad) * vigStr;
    fragColor = vec4(clamp(col * scan * vig, 0.0, 1.0), baseSample.a);
}
