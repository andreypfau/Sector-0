#version 330
#extension GL_ARB_separate_shader_objects : require

#include <minecraft:fog.glsl>
#include <minecraft:dynamictransforms.glsl>
#include <minecraft:globals.glsl>
#include <minecraft:oit.glsl>

uniform sampler2D Sampler0;

layout(location = 0) in vec3 posRel;
layout(location = 1) in vec2 worldXZ;
layout(location = 2) in vec4 waterAttr; // rg=flowDir*0.5+0.5, b=skyExposure01, a=distanceFade
layout(location = 3) in float sphericalDist;
layout(location = 4) in float cylindricalDist;

#ifndef OIT_ALPHA_ONLY
layout(location = 0) out vec4 fragColor;
#endif

float hash21(vec2 p) {
    p = fract(p * vec2(127.1, 311.7));
    p += dot(p, p + 34.53);
    return fract(p.x * p.y);
}

float waveHeight(vec2 p, vec2 flowDir, vec2 wind, float t, float chop) {
    // Blend 1/16-block pixel-quantized grid with smooth advection for crisp Vanilla+ flowing ripples.
    vec2 pSnap = mix(p, (floor(p * 16.0) + 0.5) / 16.0, 0.55);
    vec2 driftA = (flowDir * 1.15 + wind * 0.45 + vec2(0.16, 0.08)) * t;
    vec2 driftB = (flowDir * 0.85 - wind.yx * 0.35 + vec2(-0.11, 0.14)) * t;
    vec2 uvA = pSnap + driftA;
    vec2 uvB = pSnap * 1.65 + driftB;

    float h1 = sin(uvA.x * 4.2 + sin(uvA.y * 3.1 + t * 0.9) * 0.7);
    float h2 = cos(uvB.y * 5.6 - uvB.x * 2.4 + t * 1.35);
    float h3 = sin((uvA.x - uvA.y) * 7.8 + t * 2.1) * 0.42;
    return (h1 * 0.45 + h2 * 0.35 + h3 * 0.25) * chop;
}

float rainRipples(vec2 p, float t, float rainAmt) {
    if (rainAmt <= 0.04) {
        return 0.0;
    }
    vec2 cell = floor(p * 1.25);
    vec2 f = fract(p * 1.25) - 0.5;
    float seed = hash21(cell);
    float phase = fract(t * (0.85 + seed * 0.45) + seed * 11.3);
    vec2 center = (vec2(hash21(cell + 3.1), hash21(cell + 7.7)) - 0.5) * 0.45;
    float d = length(f - center);
    float r = phase * 0.42;
    float ring = sin((d - r) * 42.0) * exp(-abs(d - r) * 26.0) * (1.0 - phase);
    return ring * rainAmt;
}

void main() {
    float dist = length(posRel);
    vec3 viewDir = posRel / max(dist, 1e-4);

    // Unpack 16x1 live atmosphere/weather/light/ripple state texture.
    vec4 px0 = texelFetch(Sampler0, ivec2(0, 0), 0); // sunDir*0.5+0.5, sunElev*0.5+0.5
    vec4 px1 = texelFetch(Sampler0, ivec2(1, 0), 0); // sunColor.rgb, goldenHour
    vec4 px2 = texelFetch(Sampler0, ivec2(2, 0), 0); // skyColor.rgb, nightFactor
    vec4 px3 = texelFetch(Sampler0, ivec2(3, 0), 0); // horizonColor.rgb, globalSkyExp
    vec4 px4 = texelFetch(Sampler0, ivec2(4, 0), 0); // liquidRain, thunder, snow, lightningFlash
    vec4 px5 = texelFetch(Sampler0, ivec2(5, 0), 0); // windX*0.5+0.5, windZ*0.5+0.5, timePhase, tierNorm

    vec3 sunDir = normalize(px0.xyz * 2.0 - 1.0);
    float sunElev = px0.w * 2.0 - 1.0;
    vec3 sunColor = px1.rgb;
    float goldenHour = px1.w;
    vec3 skyColor = px2.rgb;
    float nightFactor = px2.w;
    vec3 horizonColor = px3.rgb;
    float liquidRain = px4.x;
    float thunder = px4.y;
    float snow = px4.z;
    float lightningFlash = px4.w;
    vec2 wind = (px5.xy * 2.0 - 1.0) * 1.4;
    float tierNorm = px5.w;

    float cellSkyExp = waterAttr.b;
    vec2 flowDir = (waterAttr.rg * 2.0 - 1.0);
    float distFade = waterAttr.a * (1.0 - total_fog_value(
        sphericalDist, cylindricalDist,
        FogEnvironmentalStart, FogEnvironmentalEnd,
        FogRenderDistanceStart, FogRenderDistanceEnd
    ));
    if (distFade <= 0.004) {
        discard;
    }

    // Continuous smooth time from MC Globals.GameTime (cycles 0..1 per 1200s).
    float t = GameTime * 1200.0;
    float chop = 0.065 + 0.055 * liquidRain + 0.045 * thunder + 0.04 * length(flowDir);

    // Finite-difference wave normal (pixel-art crisp fluid facets).
    float eps = 0.085;
    float hC = waveHeight(worldXZ, flowDir, wind, t, chop);
    float hX = waveHeight(worldXZ + vec2(eps, 0.0), flowDir, wind, t, chop);
    float hZ = waveHeight(worldXZ + vec2(0.0, eps), flowDir, wind, t, chop);

    float rainRingAmt = liquidRain * cellSkyExp * (1.0 - smoothstep(18.0, 42.0, dist));
    if (rainRingAmt > 0.04 && tierNorm > 0.4) {
        float rC = rainRipples(worldXZ, t, rainRingAmt) * 0.06;
        float rX = rainRipples(worldXZ + vec2(0.06, 0.0), t, rainRingAmt) * 0.06;
        float rZ = rainRipples(worldXZ + vec2(0.0, 0.06), t, rainRingAmt) * 0.06;
        hC += rC;
        hX += rX;
        hZ += rZ;
    }

    // Combat / vehicle water impact ripple rings (slots px 13..15).
    if (tierNorm > 0.4) {
        for (int i = 0; i < 3; i++) {
            vec4 rp = texelFetch(Sampler0, ivec2(13 + i, 0), 0);
            float str = rp.w;
            if (str <= 0.02) {
                continue;
            }
            vec2 rRel = (rp.xy * 2.0 - 1.0) * 48.0;
            float rRad = rp.z * 12.0;
            vec2 toP = posRel.xz - rRel;
            float d = length(toP);
            float diff = d - rRad;
            float env = exp(-diff * diff * 3.8) * str;
            if (env > 0.005 && d > 0.02) {
                float grad = cos(diff * 10.0) * env * 0.14;
                vec2 dir = toP / d;
                hX += dir.x * grad;
                hZ += dir.y * grad;
            }
        }
    }

    vec3 waveN = normalize(vec3((hC - hX) * 2.4, 1.0, (hC - hZ) * 2.4));
    float ndotv = max(dot(waveN, -viewDir), 0.02);
    float fresnel = clamp(0.05 + 0.56 * pow(1.0 - ndotv, 3.6), 0.05, 0.62);

    // Subtle sky, sunset, and cloud reflection along reflected view vector.
    vec3 reflDir = reflect(viewDir, waveN);
    float upT = clamp(reflDir.y * 1.4, 0.0, 1.0);
    vec3 reflSky = mix(horizonColor, skyColor, smoothstep(0.0, 0.72, upT));
    // Soft moving pixel cloud bands reflected on clear/partly-cloudy water.
    float duskWarm = goldenHour * smoothstep(-0.16, 0.02, sunElev);
    float nightCrush = nightFactor * (1.0 - duskWarm * 0.72);
    float cloudBand = smoothstep(0.54, 0.80, sin(reflDir.x * 5.0 + t * 0.05) * cos(reflDir.z * 4.2 - t * 0.04) * 0.5 + 0.5);
    reflSky = mix(reflSky, mix(vec3(0.92, 0.95, 1.0), sunColor, goldenHour * 0.65), cloudBand * 0.18 * (1.0 - nightCrush) * (1.0 - liquidRain * 0.7));
    reflSky = mix(reflSky, mix(horizonColor, sunColor, 0.45) * 1.15, duskWarm * 0.55);
    reflSky = mix(reflSky, vec3(0.18, 0.24, 0.30), liquidRain * 0.48);
    reflSky = mix(reflSky, vec3(0.024, 0.036, 0.062), nightCrush * 0.90);
    reflSky += vec3(0.65, 0.78, 1.0) * (lightningFlash * 0.55);

    // Crisp sun & moon specular sparkle glints across wave crests.
    vec3 halfSun = normalize(sunDir - viewDir);
    float clearSun = clamp(1.0 - liquidRain * 0.80 - snow * 0.45, 0.10, 1.0);
    float sunSpec = pow(max(dot(waveN, halfSun), 0.0), mix(128.0, 52.0, goldenHour)) * clearSun;
    float sunWide = pow(max(dot(waveN, halfSun), 0.0), 14.0) * (0.16 + 0.28 * goldenHour) * clearSun;
    float celestialVis = smoothstep(-0.18, 0.06, sunElev) * (1.0 - nightCrush * 0.85) + nightCrush * 0.38;
    vec3 specCol = sunColor * ((sunSpec * 1.55 + sunWide) * celestialVis * cellSkyExp);

    // Dynamic combat light reflections (explosions, cannon flashes, burning wrecks, headlights — slots px 6..11).
    vec3 dynRefl = vec3(0.0);
    for (int i = 0; i < 3; i++) {
        vec4 lp = texelFetch(Sampler0, ivec2(6 + i * 2, 0), 0);
        vec4 lc = texelFetch(Sampler0, ivec2(7 + i * 2, 0), 0);
        float intensity = lc.w * 4.0;
        if (intensity <= 0.04) {
            continue;
        }
        vec3 lRel = (lp.xyz * 2.0 - 1.0) * 64.0;
        float rangeM = max(lp.w * 48.0, 2.0);
        vec3 toL = lRel - posRel;
        float lDist = length(toL);
        if (lDist < rangeM && lDist > 0.1) {
            vec3 L = toL / lDist;
            float att = clamp(1.0 - lDist / rangeM, 0.0, 1.0);
            att = att * att / (1.0 + 0.025 * lDist * lDist);
            vec3 hL = normalize(L - viewDir);
            float lSpec = pow(max(dot(waveN, hL), 0.0), 22.0) * 1.35 + 0.20;
            dynRefl += lc.rgb * (intensity * att * lSpec);
        }
    }

    // Subtle crest foam/shimmer + wave-trough facet contrast so flowing water reads as living fluid.
    float crestShimmer = smoothstep(0.032, 0.092, hC) * (0.14 + 0.12 * length(flowDir)) * (0.25 + 0.75 * cellSkyExp) * (1.0 - nightCrush * 0.65);
    float troughShade = mix(0.86, 1.06, clamp(hC * 4.5 + 0.5, 0.0, 1.0));
    vec3 surfCol = reflSky * troughShade * (0.68 + 0.32 * cellSkyExp) + specCol + dynRefl + vec3(0.86, 0.94, 1.0) * crestShimmer;

    // Gentle alpha: transparent straight down, soft Fresnel reflection at grazing angles, darker glassy sheen at night.
    float reflAlpha = fresnel * (0.38 + 0.44 * cellSkyExp) + nightCrush * 0.16 * cellSkyExp + clamp(dot(specCol + dynRefl, vec3(0.35)), 0.0, 0.48) + crestShimmer * 0.45;
    float finalAlpha = clamp(reflAlpha * distFade, 0.0, 0.78);
    if (finalAlpha <= 0.004) {
        discard;
    }

    vec4 color = vec4(clamp(surfCol, 0.0, 2.2), finalAlpha) * ColorModulator;
    #ifdef OIT_ALPHA_ONLY
    executeAlphaOnlyPhase(gl_FragCoord.z, color.a);
    #else
    #ifdef OIT_ACCUMULATE
    color = sampleColorForAccumulation(color);
    #endif
    fragColor = color;
    #endif
}
