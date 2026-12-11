#version 330
#extension GL_ARB_separate_shader_objects : require

uniform sampler2D InSampler;
uniform sampler2D MainDepthSampler;

layout(location = 0) in vec2 texCoord;

layout(std140) uniform SamplerInfo {
    vec2 OutSize;
    vec2 InSize;
};

layout(std140) uniform WeaponFxData {
    vec4 Glare0;      // x=glareIntensity, y=glareScreenX, z=glareScreenY, w=nvgActive
    vec4 Glare1;      // x=suppression01, y=heatShimmer01, z=scopePeripheralDof01, w=timeSec
    vec4 SpotPosR;    // xyz=spotPosViewSpace, w=spotRangeM
    vec4 SpotDirC;    // xyz=spotDirViewSpace, w=spotCosOuter
    vec4 SpotColI;    // rgb=spotColor, w=spotIntensity
    vec4 ScopeParams; // x=lensScreenU, y=lensScreenV, z=lensScreenRadiusY (0 if inactive), w=chromaticEdge
    vec4 HeatPlume0;  // x=screenU, y=screenV, z=viewZ_m, w=intensity01
    vec4 HeatPlume1;
    vec4 HeatPlume2;
    vec4 HeatPlume3;
    vec4 HeatPlume4;
    vec4 HeatPlume5;
};

layout(location = 0) out vec4 fragColor;

bool isSkyDepth(float rawDepth) {
    #ifdef RENDERPEARL_DEPTH_IS_ZERO_TO_ONE
    return rawDepth <= 1e-5;
    #else
    return rawDepth <= 1e-5 || rawDepth >= 0.99999;
    #endif
}

float linearizeViewZ(float rawDepth) {
    #ifdef RENDERPEARL_DEPTH_IS_ZERO_TO_ONE
    return clamp(0.05 / max(rawDepth, 1e-5), 0.05, 256.0);
    #else
    float zNdc = rawDepth * 2.0 - 1.0;
    float nearP = 0.05;
    float farP = 256.0;
    return clamp((2.0 * nearP * farP) / max(farP + nearP - zNdc * (farP - nearP), 1e-4), nearP, farP);
    #endif
}

vec2 evalHeatPlume(vec4 plume, vec2 tc, float aspect, float sceneViewZ, float timeSec, float phaseSeed) {
    float intensity = clamp(plume.w, 0.0, 1.5);
    if (intensity <= 0.005) {
        return vec2(0.0);
    }
    float plumeZ = max(plume.z, 0.45);
    // Depth-aware guard: never warp foreground blocks/weapons strictly in front of a distant fire!
    if (sceneViewZ < plumeZ - 0.65) {
        return vec2(0.0);
    }
    float halfW = clamp(0.50 / plumeZ, 0.020, 0.20);
    float height = clamp(2.10 / plumeZ, 0.06, 0.55);
    float dy = tc.y - plume.y;
    if (dy < 0.0 || dy > height) {
        return vec2(0.0);
    }
    float riseT = clamp(dy / height, 0.0, 1.0);
    // Smooth rising thermal convection widens gently and sways upward strictly above the flames
    float swayX = sin(riseT * 6.5 - timeSec * 4.4 + phaseSeed) * (halfW * 0.16 * riseT);
    float dx = ((tc.x - plume.x) * aspect - swayX) / max(halfW * (0.68 + 0.95 * riseT), 0.01);
    float horizMask = exp(-dx * dx * 2.4);
    float vertMask = smoothstep(0.0, 0.22, riseT) * (1.0 - smoothstep(0.45, 1.0, riseT));
    float mask = horizMask * vertMask;
    if (mask <= 0.002) {
        return vec2(0.0);
    }
    float w1 = sin(tc.y * 56.0 - timeSec * 14.5 + tc.x * 20.0 + phaseSeed);
    float w2 = cos(tc.y * 92.0 - timeSec * 21.0 - tc.x * 32.0 + phaseSeed * 1.7);
    float w3 = sin(tc.x * 48.0 + tc.y * 30.0 - timeSec * 12.0 + phaseSeed * 2.3);
    float distScale = clamp(1.20 / sqrt(plumeZ), 0.35, 1.10);
    return vec2(w1 * 0.65 + w2 * 0.35, w3 * 0.40) * (0.0038 * intensity * mask * distScale);
}

void main() {
    float glare = clamp(Glare0.x, 0.0, 1.0);
    float rawNvg = Glare0.w;
    float nvgActive = clamp(rawNvg, 0.0, 1.0);
    bool infantryNvgOcular = rawNvg > 1.5;
    float suppression = clamp(Glare1.x, 0.0, 1.0);
    float heatShimmer = clamp(Glare1.y, 0.0, 1.0);
    float scopeDof = clamp(Glare1.z, 0.0, 0.45);
    float scopeChrom = clamp(ScopeParams.w, 0.0, 0.015);
    float timeSec = Glare1.w;
    float spotIntensity = max(SpotColI.w, 0.0);
    float maxPlume = max(
        max(max(HeatPlume0.w, HeatPlume1.w), max(HeatPlume2.w, HeatPlume3.w)),
        max(HeatPlume4.w, HeatPlume5.w)
    );

    if (glare <= 0.002 && !infantryNvgOcular && suppression <= 0.002 && heatShimmer <= 0.002 && scopeDof <= 0.002
        && scopeChrom <= 0.0004 && spotIntensity <= 0.002 && maxPlume <= 0.005) {
        fragColor = texture(InSampler, texCoord);
        return;
    }

    float aspect = OutSize.x / max(OutSize.y, 1.0);
    vec2 uv = texCoord;

    // 1a) World fire / campfire / lava / burning-wreck thermal convection air refraction plumes.
    if (maxPlume > 0.005) {
        float rawPlumeD = texture(MainDepthSampler, texCoord).r;
        float sceneZ = isSkyDepth(rawPlumeD) ? 256.0 : linearizeViewZ(rawPlumeD);
        vec2 heatOff = vec2(0.0);
        heatOff += evalHeatPlume(HeatPlume0, texCoord, aspect, sceneZ, timeSec, 0.7);
        heatOff += evalHeatPlume(HeatPlume1, texCoord, aspect, sceneZ, timeSec, 2.3);
        heatOff += evalHeatPlume(HeatPlume2, texCoord, aspect, sceneZ, timeSec, 4.1);
        heatOff += evalHeatPlume(HeatPlume3, texCoord, aspect, sceneZ, timeSec, 5.9);
        heatOff += evalHeatPlume(HeatPlume4, texCoord, aspect, sceneZ, timeSec, 7.4);
        heatOff += evalHeatPlume(HeatPlume5, texCoord, aspect, sceneZ, timeSec, 9.2);
        vec2 candUv = clamp(uv + clamp(heatOff, vec2(-0.0055), vec2(0.0055)), 0.002, 0.998);
        // Post-sample depth rejection: never pull foreground gun/blocks into the refracted background!
        float candRawD = texture(MainDepthSampler, candUv).r;
        float candZ = isSkyDepth(candRawD) ? 256.0 : linearizeViewZ(candRawD);
        if (candZ >= sceneZ - 0.85) {
            uv = candUv;
        }
    }

    // 1b) Barrel heat shimmer distortion above barrel center when hot in ADS.
    if (heatShimmer > 0.002) {
        vec2 fromBarrel = (texCoord - vec2(0.5, 0.44)) * vec2(aspect, 1.0);
        float plumeMask = exp(-dot(fromBarrel * vec2(2.6, 1.6), fromBarrel * vec2(2.6, 1.6)));
        vec2 shimmerOff = vec2(
            sin(texCoord.y * 54.0 - timeSec * 14.0) * 0.65 + cos(texCoord.x * 38.0 + timeSec * 10.5) * 0.35,
            cos(texCoord.x * 46.0 - timeSec * 12.0) * 0.50
        ) * (0.0038 * heatShimmer * plumeMask);
        uv = clamp(uv + shimmerOff, 0.002, 0.998);
    }

    vec4 baseSample = texture(InSampler, uv);
    vec3 col = baseSample.rgb;

    // 2) Depth-reconstructed tactical flashlight / NVG IR flood illumination.
    if (spotIntensity > 0.002 && SpotPosR.w > 0.25) {
        float rawD = texture(MainDepthSampler, texCoord).r;
        if (!isSkyDepth(rawD)) {
            float viewZ = linearizeViewZ(rawD);
            if (viewZ > 0.42 && viewZ < SpotPosR.w + 8.0) {
                vec2 ndc = texCoord * 2.0 - 1.0;
                float tanHalfY = mix(0.7002, 0.26, step(0.04, ScopeParams.z));
                vec3 posView = vec3(ndc.x * aspect * tanHalfY * viewZ, ndc.y * tanHalfY * viewZ, -viewZ);
                vec3 toSurf = posView - SpotPosR.xyz;
                float dist = length(toSurf);
                if (dist > 0.05 && dist < SpotPosR.w) {
                    vec3 lDir = toSurf / dist;
                    vec3 sDir = normalize(SpotDirC.xyz);
                    float cosAng = dot(lDir, sDir);
                    float cosOuter = SpotDirC.w;
                    float cosInner = min(0.999, cosOuter + 0.14);
                    float cone = smoothstep(cosOuter, cosInner, cosAng);
                    if (cone > 0.001) {
                        vec3 dpdx = dFdx(posView);
                        vec3 dpdy = dFdy(posView);
                        vec3 surfN = cross(dpdx, dpdy);
                        float nLen = length(surfN);
                        vec3 viewDir = normalize(-posView);
                        surfN = (nLen > 1e-6) ? (surfN / nLen) : viewDir;
                        if (dot(surfN, viewDir) < 0.0) {
                            surfN = -surfN;
                        }
                        float ndl = 0.35 + 0.65 * max(dot(surfN, -lDir), 0.0);
                        float rangeFade = clamp(1.0 - dist / SpotPosR.w, 0.0, 1.0);
                        float atten = (rangeFade * rangeFade) / (1.0 + 0.035 * dist * dist);
                        vec3 albedo = max(col, vec3(0.05));
                        vec3 lightCol = mix(SpotColI.rgb, vec3(0.32, 0.96, 0.42), nvgActive);
                        col += albedo * lightCol * (spotIntensity * cone * atten * ndl * 0.95);
                    }
                }
            }
        }
    }

    // 3) Tarkov-style suppression heavy peripheral/full-field blur + dark vignette + adrenaline desaturation.
    vec2 centered = texCoord - vec2(0.5);
    float rad = length(centered * vec2(min(aspect, 1.45), 1.0));
    if (suppression > 0.002) {
        float innerStart = mix(0.24, 0.04, suppression);
        float edgeMask = smoothstep(innerStart, 0.72, rad) * suppression;
        float globalBlur = suppression * suppression * 0.42;
        float blurMix = clamp(max(edgeMask * 0.92, globalBlur), 0.0, 0.92);
        if (blurMix > 0.005) {
            float radAmt = (0.014 + 0.020 * suppression) * (0.35 + 0.65 * clamp(rad, 0.0, 1.0));
            vec2 rDir = rad > 1e-4 ? (centered / rad) : vec2(1.0, 0.0);
            vec2 tDir = vec2(-rDir.y, rDir.x);
            vec2 pxScale = vec2(1.0 / max(aspect, 1.0), 1.0);
            vec2 stepR = rDir * radAmt * pxScale;
            vec2 stepT = tDir * (radAmt * 0.58) * pxScale;
            vec3 blur = (
                texture(InSampler, clamp(uv - stepR * 0.50, 0.002, 0.998)).rgb +
                texture(InSampler, clamp(uv + stepR * 0.50, 0.002, 0.998)).rgb +
                texture(InSampler, clamp(uv - stepR * 1.00, 0.002, 0.998)).rgb +
                texture(InSampler, clamp(uv + stepR * 1.00, 0.002, 0.998)).rgb +
                texture(InSampler, clamp(uv - stepT * 0.85, 0.002, 0.998)).rgb +
                texture(InSampler, clamp(uv + stepT * 0.85, 0.002, 0.998)).rgb +
                texture(InSampler, clamp(uv + (stepR + stepT) * 0.62, 0.002, 0.998)).rgb +
                texture(InSampler, clamp(uv - (stepR + stepT) * 0.62, 0.002, 0.998)).rgb
            ) * 0.125;
            col = mix(col, blur, blurMix);
            float luma = dot(col, vec3(0.299, 0.587, 0.114));
            col = mix(col, vec3(luma), clamp(edgeMask * 0.48 + globalBlur * 0.30, 0.0, 0.58));
            col *= (1.0 - smoothstep(0.18, 0.84, rad) * (0.56 * suppression));
        }
    }

    // 4) Non-fullscreen 3D ocular lens rim chromatic aberration + depth-guarded peripheral DoF.
    if (ScopeParams.z > 0.04 && (scopeDof > 0.002 || scopeChrom > 0.0004)) {
        vec2 lensCenter = clamp(ScopeParams.xy, vec2(0.05), vec2(0.95));
        float lensR = clamp(ScopeParams.z, 0.05, 0.45);
        vec2 deltaLens = (texCoord - lensCenter) * vec2(aspect, 1.0);
        float rScope = length(deltaLens);

        if (rScope <= lensR && scopeChrom > 0.0004) {
            float bevelMask = smoothstep(lensR * 0.78, lensR, rScope);
            float chromAmt = scopeChrom * bevelMask;
            if (chromAmt > 0.00025) {
                vec2 dirOut = rScope > 1e-4 ? (deltaLens / rScope) * vec2(1.0 / max(aspect, 1.0), 1.0) : vec2(1.0, 0.0);
                col.r = texture(InSampler, clamp(uv + dirOut * chromAmt, 0.002, 0.998)).r;
                col.b = texture(InSampler, clamp(uv - dirOut * chromAmt, 0.002, 0.998)).b;
            }
        } else if (rScope > lensR * 1.03 && scopeDof > 0.002) {
            // Foreground depth guard: NEVER blur the 3D scope housing, receiver, or 1P hands (viewZ <= 1.25 m)!
            float rawCenterD = texture(MainDepthSampler, texCoord).r;
            float centerZ = isSkyDepth(rawCenterD) ? 256.0 : linearizeViewZ(rawCenterD);
            if (centerZ > 1.25) {
                float outerMask = smoothstep(lensR * 1.03, lensR * 1.32, rScope);
                float blurMix = clamp(scopeDof * 1.35, 0.0, 0.78) * outerMask;
                if (blurMix > 0.004) {
                    vec2 pxScale = vec2(1.0 / max(aspect, 1.0), 1.0);
                    float bokehR = (0.0072 + 0.0118 * outerMask) * (0.72 + 0.92 * scopeDof);
                    // 12-tap dual-ring optical bokeh (4 inner + 8 outer) for smooth stronger out-of-scope defocus.
                    vec2 taps[12] = vec2[12](
                        vec2( 0.520,  0.000), vec2( 0.000,  0.520),
                        vec2(-0.520,  0.000), vec2( 0.000, -0.520),
                        vec2( 1.000,  0.000), vec2( 0.707,  0.707),
                        vec2( 0.000,  1.000), vec2(-0.707,  0.707),
                        vec2(-1.000,  0.000), vec2(-0.707, -0.707),
                        vec2( 0.000, -1.000), vec2( 0.707, -0.707)
                    );
                    vec3 accum = col * 0.75;
                    float totalW = 0.75;
                    for (int k = 0; k < 12; k++) {
                        vec2 tapUv = clamp(uv + taps[k] * bokehR * pxScale, 0.002, 0.998);
                        float tapRawD = texture(MainDepthSampler, tapUv).r;
                        float tapZ = isSkyDepth(tapRawD) ? 256.0 : linearizeViewZ(tapRawD);
                        // Reject foreground gun/scope taps so dark scope silhouettes never bleed halos onto background!
                        if (tapZ > 1.25) {
                            float w = (k < 4) ? 1.15 : 0.92;
                            accum += texture(InSampler, tapUv).rgb * w;
                            totalW += w;
                        }
                    }
                    col = mix(col, accum / totalW, blurMix);
                }
            }
        }
    }

    // 5) Tarkov-style transient ~1 s blinding flashlight flash -> adapted steady localized emitter glare.
    //    glare <= 0.36 renders only a realistic bright flashlight diode + tight halo (zero screen whiteout);
    //    glare  > 0.36 adds the sharp first-second retina flash bloom + veiling wash that fades as pupils adapt.
    if (glare > 0.002) {
        vec2 glareCenter = vec2(Glare0.y, Glare0.z);
        vec2 delta = (texCoord - glareCenter) * vec2(aspect, 1.0);
        float d = length(delta);
        float angle = atan(delta.y, delta.x);

        float steady = clamp(glare / 0.36, 0.0, 1.0);
        float flash = smoothstep(0.36, 0.92, glare);

        // Steady adapted flashlight: crisp bright LED core + tight local halo around enemy muzzle.
        float steadyCore = exp(-d * d * 42.0);
        float steadyHalo = exp(-d * 4.4) * 0.36;
        float steadyStreaks = pow(abs(cos(angle * 3.0 + 0.35)), 24.0) * exp(-d * 5.2) * 0.22;
        float steadyMask = clamp(steadyCore + steadyHalo + steadyStreaks, 0.0, 1.15);

        // Transient ~1 s initial blinding flash: wide radial flare + screen-wide veiling whiteout.
        float flashCore = exp(-d * d * 7.2);
        float flashHalo = exp(-d * 1.55) * 0.86;
        float flashStreaks = pow(abs(cos(angle * 3.0 + 0.35)), 14.0) * exp(-d * 2.4) * 0.52;
        float flashRadial = clamp(flashCore + flashHalo + flashStreaks, 0.0, 1.35);

        vec3 glareTint = mix(vec3(0.957, 0.980, 1.000), vec3(0.847, 1.000, 0.878), nvgActive);

        // Brief retina exposure crush during the initial flash spike only.
        col *= (1.0 - flash * 0.24);
        float steadyVeil = clamp(steady * steadyMask * 0.72, 0.0, 0.92);
        float flashVeil = clamp(flash * flashRadial * 0.92 + flash * flash * 0.52, 0.0, 0.97);
        float totalVeil = clamp(max(steadyVeil, flashVeil), 0.0, 0.98);
        vec3 washed = mix(col, glareTint, totalVeil);
        float hotCore = steadyCore * steady * 0.42 + flashCore * flash * 0.55;
        col = clamp(washed + glareTint * hotCore, 0.0, 1.0);
    }

    // 6) Block 5 Infantry Binocular P43 Green-Phosphor Ocular Tube NVG (runs unconditionally even at ShaderTier.OFF
    //    and preserves crisp Block 1 3D ocular scopes in the unobstructed central binocular overlap!).
    if (infantryNvgOcular) {
        vec2 p = (texCoord - vec2(0.5)) * vec2(aspect, 1.0);
        float tubeSep = min(0.275, aspect * 0.165);
        float tubeR = 0.485;
        float dL = length(p - vec2(-tubeSep, 0.0));
        float dR = length(p - vec2(tubeSep, 0.0));
        float dMin = min(dL, dR);

        // Subtle optical tube vignette & crisp dark binocular goggle housing boundary
        float tubeEdge = 1.0 - smoothstep(tubeR - 0.022, tubeR + 0.008, dMin);
        float rimGlow = exp(-pow((dMin - (tubeR - 0.010)) / 0.016, 2.0)) * 0.10;
        float opticalFalloff = 1.0 - smoothstep(tubeR * 0.62, tubeR * 0.99, dMin) * 0.42;

        // Guarantee full brightness inside an active Block 1 3D ocular scope lens
        if (ScopeParams.z > 0.04) {
            vec2 lensCenter = clamp(ScopeParams.xy, vec2(0.05), vec2(0.95));
            float lensR = clamp(ScopeParams.z, 0.05, 0.45);
            float rScope = length((texCoord - lensCenter) * vec2(aspect, 1.0));
            if (rScope <= lensR * 1.03) {
                tubeEdge = 1.0;
                opticalFalloff = max(opticalFalloff, 0.94);
            }
        }

        // Gen3 P43 light amplification + soft highlight phosphor bloom (4-tap cross)
        vec2 px = vec2(2.2 / max(OutSize.x, 1.0), 2.2 / max(OutSize.y, 1.0));
        vec3 bloomTap = (
            texture(InSampler, clamp(uv + vec2(px.x, 0.0), 0.002, 0.998)).rgb +
            texture(InSampler, clamp(uv - vec2(px.x, 0.0), 0.002, 0.998)).rgb +
            texture(InSampler, clamp(uv + vec2(0.0, px.y), 0.002, 0.998)).rgb +
            texture(InSampler, clamp(uv - vec2(0.0, px.y), 0.002, 0.998)).rgb
        ) * 0.25;
        float luma = dot(col, vec3(0.26, 0.64, 0.10));
        float bloomLuma = max(dot(bloomTap, vec3(0.26, 0.64, 0.10)) - 0.42, 0.0);
        float amp = pow(clamp(luma * 2.35 + bloomLuma * 0.55 + 0.036, 0.0, 1.0), 0.70);

        // Dynamic high-ISO photon scintillation grain (stronger in dark shadows, crisp at 60+ fps)
        vec2 gCell = floor(texCoord * OutSize * 0.65);
        float gPhase = floor(timeSec * 30.0);
        float h = fract(sin(dot(gCell + vec2(gPhase * 17.3, gPhase * 31.7), vec2(12.9898, 78.233))) * 43758.5453);
        float grainAmp = mix(0.072, 0.024, clamp(amp, 0.0, 1.0));
        float scin = (h - 0.5) * grainAmp;
        float scanline = 1.0 - 0.030 * (0.5 + 0.5 * sin(texCoord.y * OutSize.y * 1.55));
        float val = clamp((amp + scin) * scanline * opticalFalloff, 0.0, 1.0);

        // Authentic P43 green phosphor color ramp with hot bright-source white-green saturation
        vec3 p43Low = vec3(0.015, 0.11, 0.032);
        vec3 p43Mid = vec3(0.11, 0.95, 0.26);
        vec3 p43Hot = vec3(0.76, 1.00, 0.80);
        vec3 phosphor = mix(p43Low, p43Mid, clamp(val * 1.12, 0.0, 1.0));
        phosphor = mix(phosphor, p43Hot, smoothstep(0.74, 1.0, val));
        phosphor += vec3(0.08, 0.34, 0.12) * rimGlow;

        vec3 housing = vec3(0.008, 0.013, 0.010);
        col = mix(housing, phosphor, tubeEdge);
    }

    fragColor = vec4(clamp(col, 0.0, 1.0), baseSample.a);
}
