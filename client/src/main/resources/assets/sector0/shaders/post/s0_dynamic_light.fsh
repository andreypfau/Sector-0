#version 330
#extension GL_ARB_separate_shader_objects : require

uniform sampler2D InSampler;
uniform sampler2D MainDepthSampler;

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

    // Reconstruct camera-relative world position and true unit view ray (normalize by actual posRel length on sky too).
    vec3 posRel = sky
        ? reconstructPosRel(texCoord, 0.01, invVp)
        : reconstructPosRel(texCoord, rawD, invVp);
    float posLen = length(posRel);
    float surfDist = sky ? 48.0 : posLen;
    vec3 viewDir = posRel / max(posLen, 1e-4);

    // Mask out first-person held item pixels on foot (drawn very close to near plane).
    bool isHeldHand = (Params2.z > 0.5) && !sky && (surfDist < 0.55);

    // Geometric surface normal from screen-space derivatives (zero extra G-buffer needed).
    vec3 dpdx = dFdx(posRel);
    vec3 dpdy = dFdy(posRel);
    vec3 surfN = cross(dpdx, dpdy);
    float nLen = length(surfN);
    surfN = (nLen > 1e-6) ? (surfN / nLen) : -viewDir;
    if (dot(surfN, -viewDir) < 0.0) {
        surfN = -surfN;
    }

    // Approximate linear albedo so dark night terrain picks up warm headlight color naturally.
    vec3 baseCol = max(scene.rgb, vec3(0.035));
    vec3 directAccum = vec3(0.0);
    vec3 volAccum = vec3(0.0);

    float nightFactor = Params0.x;
    float rainLevel = Params0.y;
    int volSteps = int(Params2.x + 0.5);
    float jitter = interleavedGradientNoise(gl_FragCoord.xy + vec2(fract(Params0.w) * 19.0));
    float airScatterGain = (0.018 + 0.045 * nightFactor + 0.045 * rainLevel);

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

        // 1) Continuous 3D surface illumination (smooth inverse-square from lamp to rangeM, zero far-oval artifact).
        if (!sky && !isHeldHand && surfDist < 420.0) {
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
                    // Broad smooth Gaussian-like diffusion: bright central throw + wide soft peripheral spill.
                    float core = smoothstep(cosOuter, cosInner, cosAng);
                    float spill = smoothstep(cosOuter - 0.18, cosOuter + 0.10, cosAng) * 0.28;
                    angular = max(core, spill);
                    // Prevent lighting surfaces behind the lamp housing itself.
                    angular *= smoothstep(-0.02, 0.08, cosAng);
                }

                if (angular > 0.002) {
                    // Wrapped Lambertian normal so flat grass/roads ahead of headlights illuminate continuously.
                    float ndotl = clamp(dot(surfN, -L) * 0.78 + 0.28, 0.10, 1.0);
                    directAccum += ci.rgb * (intensity * att * angular * ndotl);
                }
            }
        }

        // 2) Soft jittered atmospheric volumetric scattering along view ray for spotlights (MEDIUM / HIGH).
        if (isSpot && volSteps > 0 && !isHeldHand) {
            float maxRay = min(surfDist, 32.0);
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
                            float dn = d / (rangeM * 0.78);
                            float fall = (1.0 - dn) * (1.0 - dn) / (1.0 + 0.11 * d * d);
                            spotVol += cone * fall * stepLen;
                        }
                    }
                }
                volAccum += ci.rgb * (spotVol * intensity * airScatterGain);
            }
        }
    }

    // Soft-compress direct illumination so bright nearby surfaces stay natural and never clip to flat yellow.
    vec3 litBoost = directAccum / (vec3(1.0) + directAccum * 0.55);
    vec3 surfaceColor = scene.rgb + (baseCol * 0.85 + vec3(0.06)) * litBoost * dynStr;
    vec3 finalRgb = surfaceColor + volAccum * dynStr;
    fragColor = vec4(finalRgb, scene.a);
}
