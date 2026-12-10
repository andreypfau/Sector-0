#version 330
#extension GL_ARB_separate_shader_objects : require

uniform sampler2D InSampler;

layout(location = 0) in vec2 texCoord;

layout(std140) uniform SamplerInfo {
    vec2 OutSize;
    vec2 InSize;
};

layout(std140) uniform Sector0ShaderData {
    vec4 InvVp0;
    vec4 InvVp1;
    vec4 InvVp2;
    vec4 InvVp3;
    vec4 Params0;          // x=nightFactor, y=rainLevel, z=lightCount, w=timeSec
    vec4 Params1;          // x=dynLightStr, y=bloomStr, z=hazeStr, w=tonemapStr
    vec4 Params2;          // x=volSteps, y=aoStr, z=firstPersonOnFoot, w=packedGlareUv (<0 = full-screen flash)
    vec4 SkyColor;         // rgb=sky/fog tint, w=dayFactor
    vec4 LPosR[16];
    vec4 LDirC[16];
    vec4 LColI[16];
    vec4 ConcussionParams; // x=intensity [0..1], y=flash/glare [0..1], z=elapsedS, w=wobbleStrength
};

layout(std140) uniform Sector0AtmosphereData {
    vec4 SunDirElev;
    vec4 SunScreen;
    vec4 SunColor;
    vec4 SkyHorizon;
    vec4 Weather0;
    vec4 Weather1;         // x=arid01
    vec4 Combat0;          // x=combatHaze01, y=blastDustVeil01
    vec4 Optics0;
    vec4 ShockRing[4];
    vec4 ShockDepth[4];
};

layout(location = 0) out vec4 fragColor;

void main() {
    float c = clamp(ConcussionParams.x, 0.0, 1.0);
    float flash = clamp(ConcussionParams.y, 0.0, 1.0);
    if (c < 0.002 && flash < 0.002) {
        fragColor = texture(InSampler, texCoord);
        return;
    }

    vec4 centerSample;
    vec3 col;

    if (c < 0.002) {
        centerSample = texture(InSampler, texCoord);
        col = centerSample.rgb;
    } else {
        float t = ConcussionParams.z;
        float wobble = max(ConcussionParams.w, c);

        // 1) Subtle low-frequency UV shock / vestibular heat-wave ripple.
        vec2 wave = vec2(
            sin(texCoord.y * 5.2 + t * 2.4) * 0.65 + cos(texCoord.x * 3.1 - t * 1.7) * 0.35,
            cos(texCoord.x * 4.4 + t * 2.0) * 0.65 + sin(texCoord.y * 2.8 + t * 1.4) * 0.35
        );
        vec2 baseUv = clamp(texCoord + wave * (0.010 * c * wobble), 0.002, 0.998);

        // 2) Horizontal RGB split + diplopia double-vision ghosting.
        float chr = 0.0045 * c;
        centerSample = texture(InSampler, baseUv);
        vec3 mainCol = vec3(
            texture(InSampler, clamp(baseUv + vec2(chr, 0.0), 0.002, 0.998)).r,
            centerSample.g,
            texture(InSampler, clamp(baseUv - vec2(chr, 0.0), 0.002, 0.998)).b
        );
        float splitPx = (0.013 + 0.006 * sin(t * 2.7)) * c;
        vec2 ghostOff = vec2(splitPx, splitPx * 0.25 * cos(t * 1.5));
        vec3 ghostA = texture(InSampler, clamp(baseUv + ghostOff, 0.002, 0.998)).rgb;
        vec3 ghostB = texture(InSampler, clamp(baseUv - ghostOff * 0.85, 0.002, 0.998)).rgb;
        float ghostMix = smoothstep(0.10, 0.95, c) * 0.42;
        col = mix(mainCol, 0.52 * mainCol + 0.28 * ghostA + 0.20 * ghostB, ghostMix);

        // 3) 8-tap peripheral radial blur (clearer center, blurred outer vision).
        vec2 fromCenter = baseUv - vec2(0.5);
        float rad = length(fromCenter);
        float blurWeight = smoothstep(0.16, 0.72, rad) * c * 0.58;
        if (blurWeight > 0.005) {
            vec2 stepUv = fromCenter * (0.022 * c);
            vec3 acc = vec3(0.0);
            acc += texture(InSampler, clamp(baseUv - stepUv * 0.15, 0.002, 0.998)).rgb * 0.17;
            acc += texture(InSampler, clamp(baseUv - stepUv * 0.35, 0.002, 0.998)).rgb * 0.15;
            acc += texture(InSampler, clamp(baseUv - stepUv * 0.60, 0.002, 0.998)).rgb * 0.13;
            acc += texture(InSampler, clamp(baseUv - stepUv * 0.90, 0.002, 0.998)).rgb * 0.11;
            acc += texture(InSampler, clamp(baseUv - stepUv * 1.25, 0.002, 0.998)).rgb * 0.09;
            acc += texture(InSampler, clamp(baseUv + stepUv * 0.20, 0.002, 0.998)).rgb * 0.15;
            acc += texture(InSampler, clamp(baseUv + stepUv * 0.48, 0.002, 0.998)).rgb * 0.11;
            acc += texture(InSampler, clamp(baseUv + stepUv * 0.80, 0.002, 0.998)).rgb * 0.09;
            col = mix(col, acc, blurWeight);
        }

        // 4) Peripheral suspended blast-dust veil coupled to concussion & nearby detonations.
        float dustVeil = clamp(Combat0.y, 0.0, 1.0);
        if (dustVeil > 0.01) {
            float dustEdge = smoothstep(0.18, 0.76, rad) * dustVeil * c * 0.34;
            vec3 dustTone = mix(vec3(0.56, 0.52, 0.46), vec3(0.76, 0.66, 0.50), Weather1.x);
            dustTone = mix(dustTone, vec3(0.18, 0.18, 0.20), Params0.x);
            // Active flash illuminates the kicked-up dust veil warmly.
            dustTone += vec3(0.95, 0.72, 0.38) * (flash * 0.45);
            col = mix(col, dustTone, clamp(dustEdge, 0.0, 0.42));
        }

        // 5) Muted desaturation and dark peripheral tunnel vignette.
        float luma = dot(col, vec3(0.299, 0.587, 0.114));
        col = mix(col, vec3(luma), c * 0.55);
        float tunnel = 1.0 - smoothstep(0.26, 0.82, rad) * (0.62 * c);
        col *= tunnel;
    }

    // 6) Blast flash: localized two-tone directional glare when Params2.w >= 0, or full-screen wash when < 0.
    if (flash >= 0.002) {
        if (Params2.w >= 0.0) {
            float iu = floor(Params2.w);
            float ivFrac = fract(Params2.w);
            float glareU = clamp(iu / 999.0, 0.0, 1.0) * 2.0 - 0.5;
            float glareV = clamp((ivFrac * 1000.0 - 0.5) / 999.0, 0.0, 1.0) * 2.0 - 0.5;
            float aspect = OutSize.x / max(OutSize.y, 1.0);
            vec2 delta = (texCoord - vec2(glareU, glareV)) * vec2(aspect, 1.0);
            float d = length(delta);
            float core = exp(-d * d * 5.5);
            float halo = exp(-d * 2.2) * 0.45;
            float mask = clamp(core + halo, 0.0, 1.0);
            vec3 glareTint = mix(
                vec3(1.0, 0.70, 0.34),
                vec3(1.0, 0.97, 0.86),
                clamp(core / max(core + halo, 0.001), 0.0, 1.0)
            );
            col += glareTint * (flash * mask * 0.72) * (1.0 - col * 0.45);
        } else {
            col = mix(col, vec3(1.0, 0.96, 0.88), clamp(flash * 0.65, 0.0, 0.65));
        }
    }

    fragColor = vec4(clamp(col, 0.0, 1.0), centerSample.a);
}
