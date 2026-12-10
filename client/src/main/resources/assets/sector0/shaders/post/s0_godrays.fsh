#version 330
#extension GL_ARB_separate_shader_objects : require

uniform sampler2D InSampler;
uniform sampler2D MainDepthSampler;

layout(location = 0) in vec2 texCoord;

layout(std140) uniform SamplerInfo {
    vec2 OutSize;
    vec2 InSize;
};

layout(std140) uniform Sector0AtmosphereData {
    vec4 SunDirElev;     // xyz=dom celestial dir, w=sunElevation
    vec4 SunScreen;      // xy=projected sun UV, z=sunForwardDot, w=godrayStrength
    vec4 SunColor;       // rgb=celestial tint, w=goldenHour01
    vec4 SkyHorizon;     // rgb=horizon/sunset tint, w=skyExposure01
    vec4 Weather0;       // x=liquidRain01, y=thunder01, z=snow01, w=wetness01
    vec4 Weather1;       // x=arid01, y=lightningFlash01, z=windX, w=windZ
    vec4 Combat0;        // x=combatHaze01, y=blastDustVeil01, z=cameraWorldY, w=groundMistBaseY
    vec4 Optics0;        // x=scopeAtten01, y=vignetteScale, z=glareScale, w=rainBeadsScale
    vec4 ShockRing[4];
    vec4 ShockDepth[4];  // w=tierCode (1=low, 2=med, 3=high)
};

layout(location = 0) out vec4 fragColor;

bool isSkyDepth(float rawDepth) {
    #ifdef RENDERPEARL_DEPTH_IS_ZERO_TO_ONE
    return rawDepth <= 2.5e-5;
    #else
    return rawDepth <= 2.5e-5 || rawDepth >= 0.99998;
    #endif
}

float skyTransmit(float rawDepth) {
    #ifdef RENDERPEARL_DEPTH_IS_ZERO_TO_ONE
    return 1.0 - smoothstep(0.00002, 0.00045, rawDepth);
    #else
    return isSkyDepth(rawDepth) ? 1.0 : 0.0;
    #endif
}

float interleavedGradientNoise(vec2 pixel) {
    vec3 magic = vec3(0.06711056, 0.00583715, 52.9829189);
    return fract(magic.z * fract(dot(pixel, magic.xy)));
}

void main() {
    float godrayStr = SunScreen.w;
    if (godrayStr <= 0.005) {
        fragColor = vec4(0.0, 0.0, 0.0, 1.0);
        return;
    }

    vec2 sunUv = SunScreen.xy;
    float aspect = OutSize.x / max(OutSize.y, 1.0);
    vec2 toSun = sunUv - texCoord;
    vec2 toSunAspect = toSun * vec2(aspect, 1.0);
    float sunDist = length(toSunAspect);

    // Distinct dawn (+X East) vs evening (-X West) shaft character:
    // Dawn = crisper, tighter champagne-rose shafts without smearing the distant morning horizon.
    // Evening = lush, warm burnt-amber sunset rays staying rich until the solar disc fully sets.
    float isDawn = smoothstep(-0.15, 0.15, SunDirElev.x);
    float golden = SunColor.w;
    float radialFalloff = mix(1.90, 2.55, isDawn);
    float radialMask = exp(-sunDist * radialFalloff);
    if (radialMask <= 0.004) {
        fragColor = vec4(0.0, 0.0, 0.0, 1.0);
        return;
    }

    int tapCount = (ShockDepth[0].w > 2.5) ? 16 : 10;
    vec2 stepUv = toSun * (0.90 / float(tapCount));
    float stepLen = length(stepUv);
    if (stepLen > 0.044) {
        stepUv *= (0.044 / stepLen);
    }

    float dither = interleavedGradientNoise(gl_FragCoord.xy);
    vec2 sampleUv = texCoord + stepUv * dither;

    // Distinct spectral palette: evening burnt gold-amber vs dawn fresh champagne-rose gold.
    vec3 eveningTint = mix(SunColor.rgb, vec3(1.0, 0.68, 0.30), 0.35 + 0.50 * golden);
    vec3 dawnLowTint = mix(vec3(1.0, 0.86, 0.72), vec3(1.0, 0.74, 0.76), smoothstep(0.18, -0.14, SunDirElev.w));
    vec3 dawnTint = mix(vec3(1.0, 0.94, 0.84), dawnLowTint, 0.30 + 0.62 * golden);
    vec3 rayTint = mix(eveningTint, dawnTint, isDawn);

    // Subtle angular ray modulation gives crisp readable crepuscular shafts even across open sky.
    float ang = atan(toSunAspect.y, toSunAspect.x);
    float streakMod = mix(0.84, 1.16, 0.5 + 0.30 * sin(ang * 9.0) + 0.20 * cos(ang * 15.0 + 1.2));

    vec3 accum = vec3(0.0);
    float decay = 1.0;
    float totalW = 0.0;
    for (int i = 0; i < 16; i++) {
        if (i >= tapCount) {
            break;
        }
        vec2 uv = clamp(sampleUv, vec2(0.002), vec2(0.998));
        float d = texture(MainDepthSampler, uv).r;
        float skyMask = skyTransmit(d);
        if (skyMask > 0.01) {
            vec3 sc = texture(InSampler, uv).rgb;
            float luma = dot(sc, vec3(0.299, 0.587, 0.114));
            float sampleToSun = length((sunUv - uv) * vec2(aspect, 1.0));
            // Concentrate radiance on the solar disc & bright glowing horizon rather than uniform pale morning blue sky.
            float solarCore = exp(-sampleToSun * mix(4.6, 5.8, isDawn));
            float lumaThresh = mix(0.32, 0.58, isDawn * smoothstep(-0.08, 0.22, SunDirElev.w));
            float skyBright = smoothstep(lumaThresh, 1.05, luma);
            float sunEnergy = max(skyBright * 0.82, solarCore * (0.65 + 0.75 * clamp(luma * 1.4, 0.2, 1.2)));
            accum += rayTint * (skyMask * sunEnergy * decay);
        }
        totalW += decay;
        decay *= 0.89;
        sampleUv += stepUv;
    }

    vec3 rays = (accum / max(totalW, 1e-4)) * radialMask * streakMod;
    // Evening glows lusher & warmer; dawn stays clean, crisp, and crystalline without washing out the horizon.
    float twilightBoost = golden * mix(0.82, 0.52, isDawn);
    float beamBoost = 1.05 + twilightBoost + Combat0.x * 0.45 + Weather1.x * 0.22;
    fragColor = vec4(clamp(rays * beamBoost, 0.0, 1.35), 1.0);
}
