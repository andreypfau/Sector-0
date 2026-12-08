#version 330
#extension GL_ARB_separate_shader_objects : require

uniform sampler2D InSampler;
uniform sampler2D CapillarySampler;

layout(location = 0) in vec2 texCoord;

layout(std140) uniform SamplerInfo {
    vec2 OutSize;
    vec2 InSize;
};

layout(std140) uniform MedicalFxData {
    vec4 MedFx0; // x=lowHp01, y=tunnel01, z=pain01, w=painkiller01
    vec4 MedFx1; // x=nausea01, y=adrenaline01, z=tintScale, w=timeSec
};

layout(location = 0) out vec4 fragColor;

void main() {
    float lowHp = clamp(MedFx0.x, 0.0, 1.0);
    float tunnel = clamp(MedFx0.y, 0.0, 1.0);
    float pain = clamp(MedFx0.z, 0.0, 1.0);
    float pk = clamp(MedFx0.w, 0.0, 1.0);
    float nausea = clamp(MedFx1.x, 0.0, 1.0);
    float adren = clamp(MedFx1.y, 0.0, 1.0);
    float tintScale = clamp(MedFx1.z, 0.0, 1.0);
    float t = MedFx1.w;

    vec2 centered = texCoord - vec2(0.5);
    float aspect = OutSize.x / max(OutSize.y, 1.0);
    float rad = length(centered * vec2(min(aspect, 1.45), 1.0));
    // Analgin sits at pk ~= 0.78 (morph == 0.0); Morphine ramps 0.78 -> 0.95 (morph -> 1.0).
    float morph = smoothstep(0.84, 0.94, pk);

    // 1) Vestibular nausea UV sway & hypnotic Morphine slow screen swim.
    vec2 uv = texCoord;
    if (nausea > 0.01) {
        vec2 sway = vec2(
            sin(texCoord.y * 6.0 + t * 2.2) * 0.006,
            cos(texCoord.x * 5.0 - t * 1.9) * 0.005
        ) * nausea;
        uv = clamp(uv + sway, 0.002, 0.998);
    }
    if (morph > 0.005) {
        // Gentle multi-frequency UV wave attenuated near dead-center so crosshair stays usable.
        float centerAtten = mix(0.28, 1.0, smoothstep(0.04, 0.34, rad));
        vec2 morphSwim = vec2(
            sin(uv.y * 5.2 + t * 1.15) * 0.0028 + cos(uv.x * 3.1 - t * 0.72) * 0.0018,
            cos(uv.x * 4.7 + t * 0.92) * 0.0024 + sin(uv.y * 2.9 + t * 0.65) * 0.0016
        ) * morph * centerAtten;
        uv = clamp(uv + morphSwim, 0.002, 0.998);
    }

    vec4 baseSample = texture(InSampler, uv);
    vec3 col = baseSample.rgb;

    // 2) Tarkov painkiller / adrenaline unsharp-mask clarity + faint micro-grain.
    float sharpStrength = clamp(pk * 0.42 * (1.0 - 0.55 * morph) + adren * 0.42, 0.0, 0.62);
    if (sharpStrength > 0.01) {
        vec2 px = 1.0 / max(InSize, vec2(1.0));
        vec3 blur = (
            texture(InSampler, clamp(uv + vec2(px.x, 0.0), 0.002, 0.998)).rgb +
            texture(InSampler, clamp(uv - vec2(px.x, 0.0), 0.002, 0.998)).rgb +
            texture(InSampler, clamp(uv + vec2(0.0, px.y), 0.002, 0.998)).rgb +
            texture(InSampler, clamp(uv - vec2(0.0, px.y), 0.002, 0.998)).rgb
        ) * 0.25;
        col = clamp(col + (col - blur) * sharpStrength, 0.0, 1.0);
        float grainWeight = 0.025 * pk * (1.0 - 0.85 * morph) * tintScale;
        if (grainWeight > 0.001) {
            float grain = fract(sin(dot(texCoord * InSize + vec2(t * 37.0, t * 17.0), vec2(12.9898, 78.233))) * 43758.5453);
            col += (grain - 0.5) * grainWeight;
        }
    }

    // 3) Visceral unsuppressed pain peripheral throb, edge blur & chromatic ache (suppressed by Analgin/Morphine!).
    if (pain > 0.02) {
        float painPulse = 0.58 + 0.42 * pow(0.5 + 0.5 * sin(t * (4.8 + pain * 4.5)), 2.0);
        float edgeAche = smoothstep(0.18, 0.78, rad) * pain * painPulse;
        vec2 radDir = rad > 0.001 ? normalize(centered) : vec2(0.0);
        float blurOff = edgeAche * 0.011;
        vec3 pBlur = (
            texture(InSampler, clamp(uv + radDir * blurOff, 0.002, 0.998)).rgb +
            texture(InSampler, clamp(uv - radDir * blurOff * 0.7, 0.002, 0.998)).rgb
        ) * 0.5;
        col = mix(col, pBlur, clamp(edgeAche * 0.72, 0.0, 0.65));
        float caOff = edgeAche * 0.0065 * tintScale;
        float rCh = texture(InSampler, clamp(uv + radDir * caOff, 0.002, 0.998)).r;
        float bCh = texture(InSampler, clamp(uv - radDir * caOff, 0.002, 0.998)).b;
        col = mix(col, vec3(rCh, col.g, bCh), clamp(edgeAche * 0.65 * tintScale, 0.0, 0.55));
        float painTint = smoothstep(0.22, 0.84, rad) * pain * painPulse * 0.46 * tintScale;
        col = mix(col, vec3(0.42, 0.04, 0.05), painTint);
    }

    // 4) Desaturation & pain shock dulling.
    float desat = clamp((lowHp * 0.52 + pain * 0.36) * tintScale, 0.0, 0.76);
    if (desat > 0.005) {
        float luma = dot(col, vec3(0.299, 0.587, 0.114));
        col = mix(col, vec3(luma), desat);
    }

    // 5) Corner capillaries web mask (scales strongly as HP drops or pain throbs, beats with pulse).
    if (lowHp > 0.01 || pain > 0.04) {
        vec4 capTex = texture(CapillarySampler, texCoord);
        float pulse = 0.82 + 0.18 * sin(t * (5.6 + max(lowHp, pain) * 6.0));
        float capWeight = clamp((lowHp * 0.92 + pain * 0.54) * capTex.a * pulse * tintScale, 0.0, 0.95);
        vec3 capCol = mix(vec3(0.46, 0.03, 0.04), vec3(0.78, 0.07, 0.08), capTex.r);
        col = mix(col, capCol, capWeight);
    }

    // 5) Nausea bile-green peripheral haze.
    if (nausea > 0.01) {
        float edgeMask = smoothstep(0.24, 0.78, rad) * nausea * 0.42 * tintScale;
        col = mix(col, vec3(0.24, 0.34, 0.12), edgeMask);
    }

    // 6) Morphine dreamy radial chromatic aberration, golden-amber narcotic haze & soft warm edge bloom.
    if (morph > 0.005) {
        vec2 radDir = rad > 0.001 ? normalize(centered) : vec2(0.0);
        float caAmt = morph * smoothstep(0.06, 0.75, rad) * 0.0042 * tintScale;
        float rM = texture(InSampler, clamp(uv + radDir * caAmt, 0.002, 0.998)).r;
        float bM = texture(InSampler, clamp(uv - radDir * caAmt, 0.002, 0.998)).b;
        col = mix(col, vec3(rM, col.g, bM), clamp(morph * 0.68 * tintScale, 0.0, 0.68));

        vec2 haloOff = vec2(0.0045, 0.0045 * aspect) * (0.65 + 0.35 * sin(t * 0.85));
        vec3 haze = (
            texture(InSampler, clamp(uv + vec2(haloOff.x, 0.0), 0.002, 0.998)).rgb +
            texture(InSampler, clamp(uv - vec2(haloOff.x, 0.0), 0.002, 0.998)).rgb +
            texture(InSampler, clamp(uv + vec2(0.0, haloOff.y), 0.002, 0.998)).rgb +
            texture(InSampler, clamp(uv - vec2(0.0, haloOff.y), 0.002, 0.998)).rgb
        ) * 0.25;
        float edgeBloom = smoothstep(0.18, 0.85, rad);
        vec3 warmHaze = haze * vec3(1.10, 1.01, 0.86) + vec3(0.035, 0.022, 0.006);
        col = mix(col, warmHaze, morph * (0.14 + 0.22 * edgeBloom) * tintScale);

        vec3 amberGrade = col * vec3(1.06, 1.01, 0.90) + vec3(0.024, 0.015, 0.003);
        col = mix(col, amberGrade, morph * 0.42 * tintScale);

        float warmRim = smoothstep(0.30, 0.86, rad) * morph * 0.22 * tintScale;
        col = mix(col, max(col, vec3(0.32, 0.22, 0.09)) + vec3(0.06, 0.04, 0.012), warmRim);
    }

    // 7) Adrenaline hyper-alert cool-steel color grade + rhythmic ~116 BPM lub-dub heartbeat edge vignette.
    if (adren > 0.01) {
        // Double-thump heartbeat (s1^6 + 0.55 * s2^8) without pow(0.0, ...) driver edge cases.
        float s1 = max(0.0, sin(t * 6.07));
        float s2 = max(0.0, sin(t * 6.07 - 0.55));
        float s1_2 = s1 * s1;
        float s2_2 = s2 * s2;
        float s2_4 = s2_2 * s2_2;
        float beat = clamp(s1_2 * s1_2 * s1_2 + 0.55 * s2_4 * s2_4, 0.0, 1.0);

        // ~28% desaturation + crisp contrast S-curve + cool steel-cyan/teal shadows.
        float aLuma = dot(col, vec3(0.299, 0.587, 0.114));
        vec3 steelCol = mix(col, vec3(aLuma), 0.28 * adren * tintScale);
        vec3 sCurve = steelCol * steelCol * (3.0 - 2.0 * steelCol);
        steelCol = mix(steelCol, sCurve, 0.32 * adren * tintScale);
        float shadowW = clamp(1.0 - aLuma * 1.15, 0.0, 1.0);
        vec3 coolGrade = steelCol * vec3(0.84, 1.00, 1.15) + vec3(0.00, 0.028, 0.052) * shadowW;
        col = mix(col, coolGrade, adren * (0.82 + 0.14 * beat) * tintScale);

        // Rhythmic cold-tinted tunnel focus vignette breathing with each heartbeat.
        float pulseInner = mix(0.45, 0.32, adren * (0.55 + 0.45 * beat));
        float pulseOuter = mix(0.90, 0.75, adren * (0.50 + 0.50 * beat));
        float edgeMask = smoothstep(pulseInner, pulseOuter, rad) * adren;
        col *= 1.0 - edgeMask * (0.34 + 0.20 * beat);
        col = mix(col, vec3(0.05, 0.16, 0.24), edgeMask * (0.28 + 0.20 * beat) * tintScale);
    }

    // 8) Progressive FOV tunnel vision vignette (persists under FLIR/NVG for clear trauma readability).
    if (tunnel > 0.01) {
        float innerR = mix(0.48, 0.20, tunnel);
        float outerR = mix(0.92, 0.66, tunnel);
        float vig = 1.0 - smoothstep(innerR, outerR, rad) * clamp(tunnel * 0.84, 0.0, 0.88);
        col *= vig;
    }

    fragColor = vec4(clamp(col, 0.0, 1.0), baseSample.a);
}
