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

    // 1) Vestibular nausea UV sway when overdosed/sick.
    vec2 uv = texCoord;
    if (nausea > 0.01) {
        vec2 sway = vec2(
            sin(texCoord.y * 6.0 + t * 2.2) * 0.006,
            cos(texCoord.x * 5.0 - t * 1.9) * 0.005
        ) * nausea;
        uv = clamp(uv + sway, 0.002, 0.998);
    }

    vec4 baseSample = texture(InSampler, uv);
    vec3 col = baseSample.rgb;

    // 2) Tarkov painkiller / adrenaline unsharp-mask clarity + faint micro-grain.
    float sharpStrength = clamp(pk * 0.42 + adren * 0.25, 0.0, 0.55);
    if (sharpStrength > 0.01) {
        vec2 px = 1.0 / max(InSize, vec2(1.0));
        vec3 blur = (
            texture(InSampler, clamp(uv + vec2(px.x, 0.0), 0.002, 0.998)).rgb +
            texture(InSampler, clamp(uv - vec2(px.x, 0.0), 0.002, 0.998)).rgb +
            texture(InSampler, clamp(uv + vec2(0.0, px.y), 0.002, 0.998)).rgb +
            texture(InSampler, clamp(uv - vec2(0.0, px.y), 0.002, 0.998)).rgb
        ) * 0.25;
        col = clamp(col + (col - blur) * sharpStrength, 0.0, 1.0);
        float grain = fract(sin(dot(texCoord * InSize + vec2(t * 37.0, t * 17.0), vec2(12.9898, 78.233))) * 43758.5453);
        col += (grain - 0.5) * (0.025 * pk * tintScale);
    }

    vec2 centered = texCoord - vec2(0.5);
    float aspect = OutSize.x / max(OutSize.y, 1.0);
    float rad = length(centered * vec2(min(aspect, 1.45), 1.0));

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

    // 6) Adrenaline cool cyan-white micro-edge focus.
    if (adren > 0.01) {
        float edgeMask = smoothstep(0.35, 0.82, rad) * adren * 0.16 * tintScale;
        col = mix(col, col * vec3(0.92, 0.98, 1.06) + vec3(0.03, 0.06, 0.08), edgeMask);
    }

    // 7) Progressive FOV tunnel vision vignette (persists under FLIR/NVG for clear trauma readability).
    if (tunnel > 0.01) {
        float innerR = mix(0.48, 0.20, tunnel);
        float outerR = mix(0.92, 0.66, tunnel);
        float vig = 1.0 - smoothstep(innerR, outerR, rad) * clamp(tunnel * 0.84, 0.0, 0.88);
        col *= vig;
    }

    fragColor = vec4(clamp(col, 0.0, 1.0), baseSample.a);
}
