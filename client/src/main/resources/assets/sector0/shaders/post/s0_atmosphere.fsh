#version 330
#extension GL_ARB_separate_shader_objects : require

uniform sampler2D InSampler;
uniform sampler2D BloomSampler;
uniform sampler2D GodraysSampler;
uniform sampler2D MainDepthSampler;
uniform sampler2D ShadowAtlasSampler;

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
    vec4 Params0;   // x=nightFactor, y=rainLevel, z=lightCount, w=timeSec
    vec4 Params1;   // x=dynLightStr, y=bloomStr, z=hazeStr, w=tonemapStr
    vec4 Params2;   // x=volSteps, y=aoStr, z=firstPersonOnFoot, w=reserved
    vec4 SkyColor;  // rgb=real sky tint, w=dayFactor
    vec4 LPosR[16];
    vec4 LDirC[16];
    vec4 LColI[16];
    vec4 ConcussionParams;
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
    vec4 ShockRing[4];   // xy=screenUV, z=screenRadius, w=strength
    vec4 ShockDepth[4];  // x=ringViewZ, y=ringThickness, z=sunWeatherFlag, w=tierCode
};

layout(std140) uniform Sector0ShadowData {
    vec4 SunVp0;
    vec4 SunVp1;
    vec4 SunVp2;
    vec4 SunVp3;
    vec4 Dyn0Vp0;
    vec4 Dyn0Vp1;
    vec4 Dyn0Vp2;
    vec4 Dyn0Vp3;
    vec4 Dyn1Vp0;
    vec4 Dyn1Vp1;
    vec4 Dyn1Vp2;
    vec4 Dyn1Vp3;
    vec4 ShadowMeta0; // x=sunShadowStrength, y=sunSoftnessPx, z=sunCasterFadeDistM, w=pcfMode
    vec4 ShadowMeta1; // x=dyn0Slot, y=dyn1Slot, z=dyn0FarM, w=dyn1FarM
    vec4 ShadowMeta2; // x=invAtlasW, y=invAtlasH, z=sunHalfExtentM, w=sunDepthSpanM
    vec4 ShadowMeta3; // xyz=sunShadowLightDir, w=moonWeight01
};

layout(location = 0) out vec4 fragColor;

vec3 reconstructPosRel(vec2 uv, float rawDepth, mat4 invVp) {
    #ifdef RENDERPEARL_DEPTH_IS_ZERO_TO_ONE
    float zNdc = rawDepth;
    #else
    float zNdc = rawDepth * 2.0 - 1.0;
    #endif
    vec4 clip = vec4(uv * 2.0 - 1.0, zNdc, 1.0);
    vec4 rel = invVp * clip;
    return rel.xyz / max(abs(rel.w), 1e-6) * sign(rel.w);
}

bool isSkyDepth(float rawDepth) {
    #ifdef RENDERPEARL_DEPTH_IS_ZERO_TO_ONE
    return rawDepth <= 1e-5;
    #else
    return rawDepth <= 1e-5 || rawDepth >= 0.99999;
    #endif
}

float hash21(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

float valueNoise2D(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    vec2 u = f * f * (3.0 - 2.0 * f);
    float a = hash21(i);
    float b = hash21(i + vec2(1.0, 0.0));
    float c = hash21(i + vec2(0.0, 1.0));
    float d = hash21(i + vec2(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// Filmic highlight rolloff preserving saturated fire/explosions while keeping vanilla greenery & blues vibrant.
vec3 acesFilmic(vec3 x) {
    const float a = 2.51;
    const float b = 0.03;
    const float c = 2.43;
    const float d = 0.59;
    const float e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), 0.0, 1.0);
}

const vec2 SUN_POISSON_9[9] = vec2[9](
    vec2( 0.000,  0.000),
    vec2( 0.720,  0.240),
    vec2(-0.680,  0.340),
    vec2( 0.280, -0.740),
    vec2(-0.340, -0.680),
    vec2( 0.940, -0.320),
    vec2(-0.920, -0.360),
    vec2( 0.360,  0.920),
    vec2(-0.320,  0.940)
);

float shadowNoise(vec2 pixel) {
    vec3 magic = vec3(0.06711056, 0.00583715, 52.9829189);
    return fract(magic.z * fract(dot(pixel, magic.xy)));
}

float sampleSunShadow(vec3 posRel, vec3 surfN, float dist) {
    if (ShadowMeta0.x <= 0.01 || ShadowMeta0.w <= 0.5 || dist > ShadowMeta2.z * 1.18) {
        return 0.0;
    }
    vec3 sunShadowDir = normalize(ShadowMeta3.xyz);
    float slope = clamp(1.0 - max(dot(surfN, sunShadowDir), 0.0), 0.0, 1.0);
    vec3 biasedPos = posRel + surfN * (0.045 + 0.055 * slope) + sunShadowDir * 0.035;
    mat4 sunVp = mat4(SunVp0, SunVp1, SunVp2, SunVp3);
    vec4 lc = sunVp * vec4(biasedPos, 1.0);
    vec2 ndc = lc.xy;
    float edge = max(abs(ndc.x), abs(ndc.y));
    if (edge >= 0.995) {
        return 0.0;
    }
    float refDepth = lc.z;
    if (refDepth <= 0.001 || refDepth >= 0.998) {
        return 0.0;
    }
    float edgeFade = 1.0 - smoothstep(0.84, 0.99, edge);
    vec2 tileUv = ndc * 0.5 + 0.5;
    vec2 invAtlas = ShadowMeta2.xy;
    vec2 uvMin = vec2(1.5, 1.5) * invAtlas;
    vec2 uvMax = vec2(1022.5, 1022.5) * invAtlas;
    vec2 centerUv = vec2(tileUv.x * 1024.0 * invAtlas.x, tileUv.y);

    float depthBias = (0.085 + 0.12 * slope) / max(ShadowMeta2.w, 16.0);
    float pcfMode = ShadowMeta0.w;
    int taps = (pcfMode >= 2.5) ? 9 : ((pcfMode >= 1.5) ? 5 : 4);
    float ang = shadowNoise(gl_FragCoord.xy) * 6.2831853;
    float cs = cos(ang);
    float sn = sin(ang);
    mat2 rot = mat2(cs, -sn, sn, cs);
    vec2 rad = invAtlas * ShadowMeta0.y;

    float occ = 0.0;
    for (int t = 0; t < 9; t++) {
        if (t >= taps) {
            break;
        }
        vec2 off = (rot * SUN_POISSON_9[t]) * rad;
        vec2 uv = clamp(centerUv + off, uvMin, uvMax);
        float stored = texture(ShadowAtlasSampler, uv).r;
        occ += (stored < refDepth - depthBias) ? 1.0 : 0.0;
    }
    float shadow = (occ / float(taps)) * edgeFade;
    // Protect 1P viewmodel gun/hands near camera from self-shadowing against 1P shadow head/rifle while keeping feet shadow crisp.
    float fpNearFade = (Params2.z > 0.5) ? smoothstep(0.42, 0.78, dist) : 1.0;
    return shadow * fpNearFade;
}

void main() {
    float aspect = OutSize.x / max(OutSize.y, 1.0);
    mat4 invVp = mat4(InvVp0, InvVp1, InvVp2, InvVp3);
    float rawD = texture(MainDepthSampler, texCoord).r;
    bool sky = isSkyDepth(rawD);

    vec3 posRel = sky
        ? reconstructPosRel(texCoord, 0.01, invVp)
        : reconstructPosRel(texCoord, rawD, invVp);
    float dist = sky ? 256.0 : length(posRel);
    vec3 viewDir = posRel / max(length(posRel), 1e-4);

    // Smooth foreground fade protects 1P weapons/hands from shockwave UV warp without projecting a hard sphere ring onto nearby walls.
    float shockNearFade = (Params2.z > 0.5 && !sky) ? smoothstep(0.65, 1.15, dist) : 1.0;

    // 0) Depth-guarded expanding blast air-refraction shockwave rings (up to 4 simultaneous rings).
    vec2 sampleUv = texCoord;
    if (shockNearFade > 0.001) {
        vec2 shockOffset = vec2(0.0);
        for (int i = 0; i < 4; i++) {
            float strength = ShockRing[i].w;
            if (strength <= 0.005) {
                continue;
            }
            float ringZ = max(ShockDepth[i].x, 0.8);
            if (!sky && dist < ringZ - 0.85) {
                continue;
            }
            vec2 delta = (texCoord - ShockRing[i].xy) * vec2(aspect, 1.0);
            float r = length(delta);
            float ringR = max(ShockRing[i].z, 0.02);
            float thick = max(ShockDepth[i].y, 0.012);
            float band = exp(-pow((r - ringR) / thick, 2.0));
            if (band > 0.01 && r > 1e-4) {
                float ripple = sin((r - ringR) / thick * 3.14159);
                vec2 dirUv = (delta / r) * vec2(1.0 / max(aspect, 1.0), 1.0);
                shockOffset += dirUv * (band * ripple * strength * 0.0085 * shockNearFade);
            }
        }
        if (dot(shockOffset, shockOffset) > 1e-9) {
            vec2 candUv = clamp(texCoord + clamp(shockOffset, vec2(-0.010), vec2(0.010)), 0.002, 0.998);
            float candRawD = texture(MainDepthSampler, candUv).r;
            float candDist = isSkyDepth(candRawD) ? 256.0 : length(reconstructPosRel(candUv, candRawD, invVp));
            // Post-sample depth rejection prevents foreground weapons/turrets bleeding into refracted air.
            if (candDist >= dist - 0.85) {
                sampleUv = candUv;
            }
        }
    }

    vec4 scene = texture(InSampler, sampleUv);
    vec3 col = scene.rgb;

    float nightFactor = Params0.x;
    float timeSec = Params0.w;
    float bloomStr = Params1.y;
    float hazeStr = Params1.z;
    float tonemapStr = Params1.w;
    float aoStr = Params2.y;

    bool sunWeatherOn = ShockDepth[0].z > 0.5;
    float goldenHour = SunColor.w;
    float isDawn = smoothstep(-0.15, 0.15, SunDirElev.x);
    float skyExposure = SkyHorizon.w;
    float liquidRain = Weather0.x;
    float thunder = Weather0.y;
    float snow = Weather0.z;
    float wetness = Weather0.w * skyExposure;
    float arid = Weather1.x;
    float lightningFlash = Weather1.y;
    vec2 windXZ = Weather1.zw;
    float combatHaze = Combat0.x;
    float blastVeil = Combat0.y;
    float camWorldY = Combat0.z;
    float groundMistBaseY = Combat0.w;

    // 1) Directional warm-sun / cool-sky shading, wetness sheen, specular glints & contact micro-shadows.
    // Applied continuously across all non-sky distances so nearby walls never get a hard depth-sphere seam.
    if (!sky) {
        vec3 dpdx = dFdx(posRel);
        vec3 dpdy = dFdy(posRel);
        vec3 surfN = cross(dpdx, dpdy);
        float nLen = length(surfN);
        surfN = (nLen > 1e-6) ? (surfN / nLen) : -viewDir;
        if (dot(surfN, -viewDir) < 0.0) {
            surfN = -surfN;
        }

        // Entity Sun/Moon silhouette shadow factor [0=lit .. 1=shadowed] (works independently of sunWeatherOn!).
        float sunShadow = sampleSunShadow(posRel, surfN, dist);

        if (sunWeatherOn) {
            vec3 sunDir = normalize(SunDirElev.xyz);
            float clearFactor = clamp(1.0 - liquidRain * 0.78 - snow * 0.45, 0.08, 1.0);
            float dayVis = smoothstep(-0.24, 0.06, SunDirElev.w);
            float ndotl = dot(surfN, sunDir);
            float sunSide = clamp(ndotl, 0.0, 1.0) * (1.0 - sunShadow * 0.90);
            float shadeSide = clamp(-ndotl * 0.75 + 0.25, 0.0, 1.0);

            // Split-tone sun warmth vs cool sky shadow bounce: warm amber evening vs crisp rose-champagne morning.
            vec3 duskWarm = SunColor.rgb * vec3(1.22, 1.06, 0.86);
            vec3 dawnWarm = SunColor.rgb * vec3(1.12, 1.06, 1.00);
            vec3 warmLift = mix(vec3(1.06, 1.02, 0.95), mix(duskWarm, dawnWarm, isDawn), goldenHour);
            vec3 coolBounce = mix(vec3(0.89, 0.95, 1.06), mix(SkyColor.rgb, vec3(0.72, 0.84, 1.06), 0.55), 0.42);
            vec3 splitTint = mix(coolBounce, warmLift, sunSide);
            float splitAmt = (0.34 + 0.28 * goldenHour) * clearFactor * skyExposure * (0.35 + 0.65 * dayVis);
            col *= mix(vec3(1.0), splitTint, splitAmt);
            col *= 1.0 - shadeSide * (0.09 + 0.06 * goldenHour) * clearFactor * skyExposure * dayVis;

            // Wetness darkening & sky/sun Fresnel specular sheen on outdoor rain-wet surfaces.
            float upMask = smoothstep(0.35, 0.85, surfN.y);
            if (wetness > 0.02 && dist < 96.0) {
                float wetDistFade = 1.0 - smoothstep(48.0, 96.0, dist);
                float wetSurface = wetness * upMask * wetDistFade;
                col *= 1.0 - 0.15 * wetSurface;
                float fresnel = pow(1.0 - max(dot(surfN, -viewDir), 0.0), 4.0);
                vec3 wetSkyRefl = mix(SkyHorizon.rgb, vec3(0.75, 0.82, 0.92), 0.35) * (0.30 + 0.65 * (1.0 - nightFactor));
                col += wetSkyRefl * (fresnel * wetSurface * 0.26);
            }

            // Crisp solar/moon specular glints (muted inside cast entity shadows).
            if (dist < 110.0) {
                vec3 halfV = normalize(sunDir - viewDir);
                float roughExp = mix(42.0, 18.0, wetness * upMask);
                float spec = pow(max(dot(surfN, halfV), 0.0), roughExp);
                float luma = dot(col, vec3(0.299, 0.587, 0.114));
                float dryGlint = smoothstep(0.30, 0.85, luma) * 0.12 * clearFactor;
                float wetGlint = wetness * upMask * 0.32;
                float specGain = (dryGlint + wetGlint) * skyExposure * Optics0.z * (0.25 + 0.75 * dayVis) * (1.0 - sunShadow);
                col += SunColor.rgb * (spec * specGain);
            }

            // Brief cold-white thunderstorm lightning sky bounce.
            if (lightningFlash > 0.01) {
                float flashLit = lightningFlash * skyExposure * (0.35 + 0.65 * upMask);
                col += vec3(0.68, 0.80, 1.0) * (flashLit * (0.24 + 0.22 * wetness));
            }
        }

        // Grounded ambient-preserving entity shadow darkening with cool sky bounce (sun & moon).
        if (sunShadow > 0.005) {
            float facingSun = smoothstep(-0.18, 0.22, dot(surfN, normalize(ShadowMeta3.xyz)));
            float effShadow = sunShadow * facingSun;
            float shadowDarken = mix(0.42, 0.24, ShadowMeta3.w) * ShadowMeta0.x;
            vec3 skyBounceTint = mix(vec3(0.90, 0.94, 1.04), vec3(0.84, 0.90, 1.06), ShadowMeta3.w);
            col *= mix(vec3(1.0), skyBounceTint * (1.0 - shadowDarken), effShadow);
        }

        // 2) High-tier 6-tap Reverse-Z contact darkening + sun-biased micro-shadow grounding.
        float aoNearFade = (Params2.z > 0.5) ? smoothstep(0.38, 0.72, dist) : 1.0;
        if (aoStr > 0.01 && aoNearFade > 0.01 && dist < 52.0) {
            vec2 px = 2.2 / max(InSize, vec2(1.0));
            vec2 sunBias = normalize(SunScreen.xy - texCoord + vec2(1e-4)) * px * 1.4;
            float occ = 0.0;
            vec2 offsets[6] = vec2[6](
                vec2( px.x,  0.0),
                vec2(-px.x,  0.0),
                vec2( 0.0,  px.y),
                vec2( 0.0, -px.y),
                sunBias,
                sunBias * 2.1
            );
            for (int i = 0; i < 6; i++) {
                float sd = texture(MainDepthSampler, texCoord + offsets[i]).r;
                if (!isSkyDepth(sd)) {
                    float sDist = length(reconstructPosRel(texCoord + offsets[i], sd, invVp));
                    float diff = dist - sDist;
                    if (diff > 0.04 && diff < 1.45) {
                        float w = (i >= 4) ? 0.85 : 1.0;
                        occ += (1.0 - diff / 1.45) * w;
                    }
                }
            }
            float ao = 1.0 - clamp(occ * 0.19 * aoStr * aoNearFade, 0.0, 0.36);
            col *= ao;
        }

        // 3) 3-component layered atmospheric, weather, height-mist & battlefield dust fog.
        float activeFogGain = max(hazeStr, sunWeatherOn ? 0.75 : 0.0);
        if (activeFogGain > 0.01 && Optics0.x > 0.01) {
            float weatherDense = max(liquidRain * 0.85 + thunder * 0.45, snow * 0.75);
            float fogStart = mix(28.0, 9.0, clamp(weatherDense + combatHaze * 0.55, 0.0, 1.0));

            // 3a) Distance aerial perspective
            float baseDensity = (0.0014 + 0.0044 * liquidRain + 0.0036 * snow + 0.0036 * thunder + 0.0014 * arid)
                * activeFogGain * (0.20 + 0.80 * skyExposure);
            float distFog = 1.0 - exp(-max(dist - fogStart, 0.0) * baseDensity);

            // 3b) Low-lying height/valley mist anchored cleanly to groundMistBaseY (crisp air at dawn, softer golden mist at evening)
            float worldY = camWorldY + posRel.y;
            float heightAboveBase = max(worldY - groundMistBaseY, 0.0);
            float mistBand = exp(-heightAboveBase * 0.16);
            float mistNoise = 0.72 + 0.28 * valueNoise2D((posRel.xz * 0.045) + windXZ * (timeSec * 0.18));
            float ghMist = goldenHour * mix(0.14, 0.06, isDawn);
            float mistStrength = (0.06 + ghMist + 0.24 * liquidRain + 0.16 * thunder + 0.13 * nightFactor + 0.16 * snow)
                * skyExposure * activeFogGain;
            float heightFog = (1.0 - exp(-max(dist - 20.0, 0.0) * 0.0075 * mistBand * mistNoise)) * mistStrength;

            // 3c) Local lingering battlefield dust/smoke fog
            float combatFog = (1.0 - exp(-max(dist - 5.0, 0.0) * (0.014 * combatHaze))) * (0.52 * combatHaze);

            float totalFog = clamp(max(distFog, heightFog) + combatFog * 0.85, 0.0, 0.72);
            // Attenuate slightly inside magnified scopes so targets remain crisp.
            totalFog *= mix(0.78, 1.0, Optics0.x);

            vec3 dayFog = mix(SkyHorizon.rgb, vec3(0.76, 0.84, 0.94), 0.22);
            vec3 dawnFog = mix(dayFog, vec3(0.78, 0.82, 0.92), 0.42 * goldenHour);
            vec3 rainFog = mix(SkyHorizon.rgb * 0.72, vec3(0.46, 0.52, 0.58), 0.45);
            vec3 snowFog = vec3(0.78, 0.84, 0.91);
            vec3 desertFog = mix(mix(dayFog, dawnFog, isDawn), vec3(0.86, 0.76, 0.58), arid * 0.48);
            vec3 nightFog = vec3(0.032, 0.044, 0.070);

            vec3 fogCol = desertFog;
            fogCol = mix(fogCol, rainFog, clamp(liquidRain + thunder * 0.35, 0.0, 1.0));
            fogCol = mix(fogCol, snowFog, snow * 0.75);
            fogCol = mix(fogCol, nightFog, nightFactor);

            // Mie forward scattering glow in fog: restrained & crisp at dawn (prevents white horizon smear), richer amber at sunset.
            float sunScatter = pow(max(dot(viewDir, normalize(SunDirElev.xyz)), 0.0), mix(6.5, 9.0, isDawn));
            float mieBase = mix(0.20 + 0.36 * goldenHour, 0.09 + 0.16 * goldenHour, isDawn);
            float mieAmt = sunScatter * mieBase * (1.0 - nightFactor * 0.85) * (1.0 - liquidRain * 0.75) * skyExposure;
            vec3 mieTint = mix(SunColor.rgb, vec3(1.0, 0.82, 0.76), isDawn * goldenHour * 0.55);
            fogCol = min(fogCol + mieTint * mieAmt, vec3(0.96, 0.93, 0.90));

            // Blend dusty combat smoke color when battlefield haze is active.
            vec3 dustCol = mix(vec3(0.48, 0.45, 0.41), vec3(0.72, 0.62, 0.46), arid);
            dustCol = mix(dustCol, vec3(0.11, 0.11, 0.13), nightFactor);
            float combatShare = clamp(combatFog / max(totalFog, 1e-4), 0.0, 0.85);
            fogCol = mix(fogCol, dustCol, combatShare);

            // Lightning briefly brightens storm mist.
            fogCol += vec3(0.55, 0.65, 0.82) * (lightningFlash * 0.32 * skyExposure);

            col = mix(col, fogCol, totalFog);
        }
    }

    // 4) Composite quarter/half-res screen-space sun godrays.
    if (SunScreen.w > 0.005) {
        vec3 rays = texture(GodraysSampler, sampleUv).rgb;
        float rayGain = SunScreen.w * (0.34 + goldenHour * mix(0.28, 0.20, isDawn) + 0.18 * combatHaze);
        // Soft highlight-preserving blend keeps beams luminous through arches without washing sky into white haze.
        col += rays * rayGain * (1.0 - col * 0.48);
    }

    // 5) Composite Dual-Kawase HDR bloom (explosions, muzzle blasts, tracers, molten armor, hot barrels).
    if (bloomStr > 0.01) {
        vec3 bloom = texture(BloomSampler, sampleUv).rgb;
        col += bloom * bloomStr;
    }

    // 6) Subtle peripheral rain lens beads outdoors (strictly disabled indoors, in enclosed vehicles, and in optics).
    if (Optics0.w > 0.5 && liquidRain > 0.25 && skyExposure > 0.40) {
        vec2 centered = texCoord - vec2(0.5);
        float edgeMask = smoothstep(0.34, 0.66, length(centered * vec2(aspect, 1.0)));
        if (edgeMask > 0.01) {
            vec2 gridUv = texCoord * vec2(18.0 * aspect, 18.0);
            vec2 cell = floor(gridUv);
            vec2 f = fract(gridUv) - 0.5;
            float seed = hash21(cell);
            float dropPhase = fract(timeSec * (0.28 + seed * 0.25) + seed * 7.1);
            vec2 dropPos = vec2((seed - 0.5) * 0.45, 0.42 - dropPhase * 0.84);
            float dDrop = length(f - dropPos);
            float bead = smoothstep(0.12, 0.03, dDrop) * smoothstep(0.0, 0.15, dropPhase) * (1.0 - smoothstep(0.75, 1.0, dropPhase));
            float beadAmt = bead * edgeMask * (liquidRain - 0.25) * 0.22 * skyExposure;
            col = mix(col, col * 1.18 + SkyHorizon.rgb * 0.14, clamp(beadAmt, 0.0, 0.25));
        }
    }

    // 7) Living Vanilla+ dynamic color grading + combat reaction + optic-safe vignette.
    if (tonemapStr > 0.01) {
        // Convert sRGB scene into true linear light before grading and ACES rolloff to avoid milky midtone lift.
        vec3 linearCol = pow(max(col, vec3(1e-5)), vec3(2.2));

        // Base Living Vanilla+ temperature harmony: warm golden-amber sunset vs crisp cool-rose morning.
        vec3 duskGrade = vec3(1.14, 1.00, 0.84);
        vec3 dawnGrade = vec3(1.06, 1.01, 0.97);
        vec3 clearDayGrade = mix(vec3(1.04, 1.01, 0.97), mix(duskGrade, dawnGrade, isDawn), goldenHour * 0.78);
        vec3 rainGrade = vec3(0.88, 0.96, 1.08);
        vec3 snowGrade = vec3(0.96, 1.01, 1.08);
        vec3 desertGrade = vec3(1.10, 1.01, 0.88);
        vec3 nightGrade = vec3(0.82, 0.92, 1.04);

        vec3 envGrade = mix(clearDayGrade, desertGrade, arid * 0.65);
        envGrade = mix(envGrade, rainGrade, clamp(liquidRain * 0.85 + thunder * 0.25, 0.0, 1.0));
        envGrade = mix(envGrade, snowGrade, snow * 0.75);
        envGrade = mix(envGrade, nightGrade, nightFactor);

        // Combat intensity dynamically shifts towards punchier, slightly grittier contrast near blasts/firefights.
        float combatReact = clamp(combatHaze * 0.85 + blastVeil * 0.55, 0.0, 1.0);
        vec3 graded = linearCol * mix(envGrade, envGrade * vec3(1.05, 0.98, 0.91), combatReact * 0.48);
        float exposure = mix(0.90, 0.82, liquidRain * 0.55) + 0.14 * lightningFlash * skyExposure;
        vec3 mapped = pow(max(acesFilmic(graded * exposure), vec3(1e-5)), vec3(1.0 / 2.2));

        // Vibrant Living Vanilla+ at peace (1.10), natural Purkinje desaturation at night, grittier tension in combat.
        float luma = dot(mapped, vec3(0.299, 0.587, 0.114));
        float peaceSat = mix(1.10, 0.74, nightFactor * 0.82);
        float satBoost = mix(peaceSat, 0.90, combatReact * 0.72) - liquidRain * 0.06;
        mapped = mix(vec3(luma), mapped, satBoost);

        // Subtle split-tone shadows (deeper cool morning dew tint at dawn, warm dusk shadows at sunset).
        float shadowMask = 1.0 - smoothstep(0.05, 0.38, luma);
        vec3 duskShadow = vec3(0.010, 0.005, 0.000);
        vec3 dawnShadow = vec3(0.002, 0.007, 0.016);
        vec3 shadowTint = mix(vec3(0.0, 0.005, 0.014), mix(duskShadow, dawnShadow, isDawn), goldenHour * 0.65);
        mapped += shadowTint * shadowMask * (1.0 - combatReact * 0.5) * (1.0 - nightFactor * 0.6);
        mapped += vec3(0.010, 0.014, 0.020) * nightFactor;

        // Optic-safe vignette (0.0 inside 3D scopes, tank optics, and strategic map!).
        vec2 v = texCoord - 0.5;
        float vigStrength = (0.18 + 0.12 * combatReact) * Optics0.y;
        float vig = 1.0 - dot(v, v) * vigStrength;
        mapped *= vig;

        col = mix(col, clamp(mapped, 0.0, 1.0), tonemapStr);
    }

    fragColor = vec4(clamp(col, 0.0, 1.0), scene.a);
}
