#version 330
#extension GL_ARB_separate_shader_objects : require

uniform sampler2D InSampler;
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
    vec4 SkyColor;  // rgb=sky/fog tint, w=dayFactor
    vec4 LPosR[16]; // xyz=cam-relative pos, w=rangeM
    vec4 LDirC[16]; // xyz=spot dir, w=cosOuter (<= -1.5 => point light)
    vec4 LColI[16]; // rgb=color, w=intensity
    vec4 ConcussionParams;
};

layout(std140) uniform Sector0AtmosphereData {
    vec4 SunDirElev;
    vec4 SunScreen;
    vec4 SunColor;
    vec4 SkyHorizon;
    vec4 Weather0;       // x=liquidRain01, y=thunder01, z=snow01, w=wetness01
    vec4 Weather1;       // x=arid01, y=lightningFlash01, z=windX, w=windZ
    vec4 Combat0;        // x=combatHaze01, y=blastDustVeil01, z=cameraWorldY, w=groundMistBaseY
    vec4 Optics0;        // x=scopeAtten01, y=vignetteScale, z=glareScale, w=rainBeadsScale
    vec4 ShockRing[4];
    vec4 ShockDepth[4];  // z=sunWeatherFlag, w=tierCode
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

float interleavedGradientNoise(vec2 pixel) {
    vec3 magic = vec3(0.06711056, 0.00583715, 52.9829189);
    return fract(magic.z * fract(dot(pixel, magic.xy)));
}

const vec2 POISSON_9[9] = vec2[9](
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

float sampleDynShadowSurface(vec3 posRel, vec3 surfN, mat4 dynVp, float farM, int tileIdx, float ndotl, float pcfMode, float rotAngle) {
    vec3 biasedPos = posRel + surfN * 0.045;
    vec4 lc = dynVp * vec4(biasedPos, 1.0);
    if (lc.w <= 0.25) {
        return 1.0;
    }
    vec2 ndc = lc.xy / lc.w;
    if (abs(ndc.x) >= 0.99 || abs(ndc.y) >= 0.99) {
        return 1.0;
    }
    float refDepth = lc.w / max(farM, 1.0);
    if (refDepth >= 0.995) {
        return 1.0;
    }
    vec2 tileUv = ndc * 0.5 + 0.5;
    vec2 invAtlas = ShadowMeta2.xy;
    float yBasePx = (tileIdx == 0) ? 0.0 : 512.0;
    vec2 uvMin = vec2(1025.5, yBasePx + 1.5) * invAtlas;
    vec2 uvMax = vec2(1534.5, yBasePx + 510.5) * invAtlas;
    vec2 centerUv = vec2((1024.0 + tileUv.x * 512.0) * invAtlas.x, (yBasePx + tileUv.y * 512.0) * invAtlas.y);

    float depthBias = (0.09 + 0.14 * (1.0 - clamp(ndotl, 0.0, 1.0))) / max(farM, 2.0);
    int taps = (pcfMode >= 2.5) ? 9 : ((pcfMode >= 1.5) ? 4 : 1);
    float c = cos(rotAngle);
    float s = sin(rotAngle);
    mat2 rot = mat2(c, -s, s, c);
    vec2 rad = invAtlas * 1.45;

    float lit = 0.0;
    for (int t = 0; t < 9; t++) {
        if (t >= taps) {
            break;
        }
        vec2 off = (t == 0 && taps == 1) ? vec2(0.0) : (rot * POISSON_9[t]) * rad;
        vec2 uv = clamp(centerUv + off, uvMin, uvMax);
        float stored = texture(ShadowAtlasSampler, uv).r;
        lit += (stored < refDepth - depthBias) ? 0.0 : 1.0;
    }
    return lit / float(taps);
}

float sampleDynShadowVol(vec3 samplePos, mat4 dynVp, float farM, int tileIdx) {
    vec4 lc = dynVp * vec4(samplePos, 1.0);
    if (lc.w <= 0.25) {
        return 1.0;
    }
    vec2 ndc = lc.xy / lc.w;
    if (abs(ndc.x) >= 0.99 || abs(ndc.y) >= 0.99) {
        return 1.0;
    }
    float refDepth = lc.w / max(farM, 1.0);
    if (refDepth >= 0.995) {
        return 1.0;
    }
    vec2 tileUv = ndc * 0.5 + 0.5;
    vec2 invAtlas = ShadowMeta2.xy;
    float yBasePx = (tileIdx == 0) ? 0.0 : 512.0;
    vec2 uvMin = vec2(1025.5, yBasePx + 1.5) * invAtlas;
    vec2 uvMax = vec2(1534.5, yBasePx + 510.5) * invAtlas;
    vec2 uv = clamp(
        vec2((1024.0 + tileUv.x * 512.0) * invAtlas.x, (yBasePx + tileUv.y * 512.0) * invAtlas.y),
        uvMin, uvMax
    );
    float depthBias = 0.14 / max(farM, 2.0);
    float stored = texture(ShadowAtlasSampler, uv).r;
    return (stored < refDepth - depthBias) ? 0.0 : 1.0;
}

void main() {
    vec4 scene = texture(InSampler, texCoord);
    float dynStr = Params1.x;
    int lightCount = int(Params0.z + 0.5);
    if (dynStr <= 0.01 || lightCount <= 0) {
        fragColor = scene;
        return;
    }

    mat4 invVp = mat4(InvVp0, InvVp1, InvVp2, InvVp3);
    float rawD = texture(MainDepthSampler, texCoord).r;
    bool sky = isSkyDepth(rawD);

    vec3 posRel = sky
        ? reconstructPosRel(texCoord, 0.01, invVp)
        : reconstructPosRel(texCoord, rawD, invVp);
    float posLen = length(posRel);
    float surfDist = sky ? 64.0 : posLen;
    vec3 viewDir = posRel / max(posLen, 1e-4);

    // Smooth near-plane fade keeps MC first-person hand geometry clean without cutting a hard sphere ring into nearby walls.
    float nearFade = (Params2.z > 0.5 && !sky) ? smoothstep(0.26, 0.52, surfDist) : 1.0;

    vec3 dpdx = dFdx(posRel);
    vec3 dpdy = dFdy(posRel);
    vec3 surfN = cross(dpdx, dpdy);
    float nLen = length(surfN);
    surfN = (nLen > 1e-6) ? (surfN / nLen) : -viewDir;
    if (dot(surfN, -viewDir) < 0.0) {
        surfN = -surfN;
    }

    vec3 baseCol = max(scene.rgb, vec3(0.035));
    vec3 directAccum = vec3(0.0);
    vec3 specAccum = vec3(0.0);
    vec3 volAccum = vec3(0.0);

    float nightFactor = Params0.x;
    float rainLevel = Params0.y;
    float wetness = Weather0.w * SkyHorizon.w;
    float combatHaze = Combat0.x;
    float upWetMask = smoothstep(0.35, 0.85, surfN.y) * wetness;
    int volSteps = int(Params2.x + 0.5);
    float jitter = interleavedGradientNoise(gl_FragCoord.xy + vec2(fract(Params0.w) * 19.0));
    float airScatterGain = (0.018 + 0.045 * nightFactor + 0.045 * rainLevel + 0.040 * combatHaze);
    float pointScatterGain = (0.018 + 0.024 * nightFactor + 0.036 * Weather0.x + 0.068 * combatHaze);
    bool highTier = ShockDepth[0].w > 2.5;

    float pcfMode = ShadowMeta0.w;
    int dyn0Slot = int(floor(ShadowMeta1.x + 0.5));
    int dyn1Slot = int(floor(ShadowMeta1.y + 0.5));
    mat4 dyn0Vp = mat4(Dyn0Vp0, Dyn0Vp1, Dyn0Vp2, Dyn0Vp3);
    mat4 dyn1Vp = mat4(Dyn1Vp0, Dyn1Vp1, Dyn1Vp2, Dyn1Vp3);
    float pcfRot = interleavedGradientNoise(gl_FragCoord.xy) * 6.2831853;

    for (int i = 0; i < 16; i++) {
        if (i >= lightCount) {
            break;
        }
        vec4 pr = LPosR[i];
        vec4 dc = LDirC[i];
        vec4 ci = LColI[i];
        float rangeM = pr.w;
        float intensity = ci.w;
        if (rangeM <= 0.1 || intensity <= 0.002) {
            continue;
        }
        bool isSpot = dc.w > -1.5;
        int shadowTile = (pcfMode > 0.5) ? ((i == dyn0Slot) ? 0 : ((i == dyn1Slot) ? 1 : -1)) : -1;

        // 1) Continuous 3D surface illumination + wet-ground specular reflection of headlights & explosions.
        if (!sky && nearFade > 0.001 && surfDist < 420.0) {
            vec3 toFrag = posRel - pr.xyz;
            float dist = length(toFrag);
            if (dist < rangeM && dist > 0.05) {
                vec3 L = toFrag / dist;
                float dNorm = clamp(dist / rangeM, 0.0, 1.0);
                float win = 1.0 - dNorm * dNorm;
                float att = (win * win) / (1.0 + 0.042 * dist * dist);

                float angular = 1.0;
                if (isSpot) {
                    float cosAng = dot(L, dc.xyz);
                    float cosOuter = dc.w;
                    float cosInner = mix(cosOuter, 1.0, 0.62);
                    float core = smoothstep(cosOuter, cosInner, cosAng);
                    float spill = smoothstep(cosOuter - 0.18, cosOuter + 0.10, cosAng) * 0.28;
                    angular = max(core, spill);
                    angular *= smoothstep(-0.02, 0.08, cosAng);
                }

                if (angular > 0.002) {
                    float rawNdotL = dot(surfN, -L);
                    float vis = 1.0;
                    if (shadowTile == 0) {
                        vis = sampleDynShadowSurface(posRel, surfN, dyn0Vp, ShadowMeta1.z, 0, rawNdotL, pcfMode, pcfRot);
                    } else if (shadowTile == 1) {
                        vis = sampleDynShadowSurface(posRel, surfN, dyn1Vp, ShadowMeta1.w, 1, rawNdotL, pcfMode, pcfRot);
                    }
                    if (vis > 0.002) {
                        float ndotl = clamp(rawNdotL * 0.78 + 0.28, 0.10, 1.0);
                        float energy = intensity * att * angular * vis;
                        directAccum += ci.rgb * (energy * ndotl);

                        if (upWetMask > 0.02) {
                            vec3 halfV = normalize(-L - viewDir);
                            float spec = pow(max(dot(surfN, halfV), 0.0), 22.0);
                            specAccum += ci.rgb * (energy * spec * upWetMask * 0.55);
                        }
                    }
                }
            }
        }

        // 2) Soft jittered atmospheric volumetric scattering along view ray for spotlights (MEDIUM / HIGH).
        if (isSpot && volSteps > 0 && nearFade > 0.001) {
            float maxRay = min(surfDist, 34.0);
            float tStart = 0.45;
            if (maxRay > tStart + 0.4) {
                float span = maxRay - tStart;
                float stepLen = span / float(volSteps);
                float spotVol = 0.0;
                for (int s = 0; s < 8; s++) {
                    if (s >= volSteps) {
                        break;
                    }
                    float t = tStart + (float(s) + jitter) * stepLen;
                    vec3 samplePos = viewDir * t;
                    vec3 toSample = samplePos - pr.xyz;
                    float d = length(toSample);
                    if (d < rangeM * 0.78 && d > 0.18) {
                        vec3 L = toSample / d;
                        float cosAng = dot(L, dc.xyz);
                        float cosOuter = dc.w;
                        float cosInner = mix(cosOuter, 1.0, 0.55);
                        float cone = smoothstep(cosOuter, cosInner, cosAng);
                        if (cone > 0.002) {
                            float stepVis = 1.0;
                            if (shadowTile == 0) {
                                stepVis = sampleDynShadowVol(samplePos, dyn0Vp, ShadowMeta1.z, 0);
                            } else if (shadowTile == 1) {
                                stepVis = sampleDynShadowVol(samplePos, dyn1Vp, ShadowMeta1.w, 1);
                            }
                            if (stepVis > 0.001) {
                                float dn = d / (rangeM * 0.78);
                                float fall = (1.0 - dn) * (1.0 - dn) / (1.0 + 0.11 * d * d);
                                spotVol += cone * fall * stepLen * stepVis;
                            }
                        }
                    }
                }
                volAccum += ci.rgb * (spotVol * intensity * airScatterGain);
            }
        }

        // 3) Volumetric fog/dust/smoke illumination for point lights (explosions, cannon blasts, burning wrecks).
        if (!isSpot && nearFade > 0.001 && rangeM >= 4.0) {
            float tProj = dot(pr.xyz, viewDir);
            float maxRay = min(surfDist, 140.0);
            if (tProj > 0.25 && tProj < maxRay + rangeM * 0.55) {
                if (highTier) {
                    float tMin = max(0.4, tProj - rangeM * 0.55);
                    float tMax = min(maxRay, tProj + rangeM * 0.55);
                    if (tMax > tMin + 0.2) {
                        float stepL = (tMax - tMin) * 0.25;
                        float ptVol = 0.0;
                        for (int s = 0; s < 4; s++) {
                            float t = tMin + (float(s) + jitter) * stepL;
                            float d = length(viewDir * t - pr.xyz);
                            if (d < rangeM) {
                                float dn = d / rangeM;
                                float w = (1.0 - dn * dn);
                                ptVol += (w * w) / (1.0 + 0.14 * d * d) * stepL;
                            }
                        }
                        volAccum += ci.rgb * (ptVol * intensity * pointScatterGain * 0.85);
                    }
                } else {
                    float tClamped = clamp(tProj, 0.4, maxRay);
                    float perpD = length(viewDir * tClamped - pr.xyz);
                    if (perpD < rangeM * 0.85) {
                        float dn = perpD / (rangeM * 0.85);
                        float w = (1.0 - dn * dn);
                        float glow = (w * w) / (1.0 + 0.12 * perpD * perpD);
                        float depthFade = smoothstep(0.0, 2.5, maxRay - tClamped + 1.8);
                        volAccum += ci.rgb * (glow * depthFade * intensity * pointScatterGain * 2.2);
                    }
                }
            }
        }
    }

    vec3 litBoost = directAccum / (vec3(1.0) + directAccum * 0.55);
    vec3 surfaceColor = scene.rgb + ((baseCol * 0.85 + vec3(0.06)) * litBoost + specAccum) * (dynStr * nearFade);
    vec3 finalRgb = surfaceColor + volAccum * (dynStr * nearFade);
    fragColor = vec4(finalRgb, scene.a);
}
