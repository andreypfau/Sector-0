#version 330
#extension GL_ARB_separate_shader_objects : require

uniform sampler2D InSampler;
uniform sampler2D BloomSampler;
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
    vec4 LPosR[16];
    vec4 LDirC[16];
    vec4 LColI[16];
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

// Crisp military ACES-fitted filmic tonemap: preserves saturated fire/explosion cores without washing out camos.
vec3 acesFilmic(vec3 x) {
    const float a = 2.51;
    const float b = 0.03;
    const float c = 2.43;
    const float d = 0.59;
    const float e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), 0.0, 1.0);
}

void main() {
    vec4 scene = texture(InSampler, texCoord);
    vec3 col = scene.rgb;

    float bloomStr = Params1.y;
    float hazeStr = Params1.z;
    float tonemapStr = Params1.w;
    float aoStr = Params2.y;

    float rawD = texture(MainDepthSampler, texCoord).r;
    bool sky = isSkyDepth(rawD);

    if (!sky && (hazeStr > 0.01 || aoStr > 0.01)) {
        mat4 invVp = mat4(InvVp0, InvVp1, InvVp2, InvVp3);
        vec3 posRel = reconstructPosRel(texCoord, rawD, invVp);
        float dist = length(posRel);
        bool isHeldHand = (Params2.z > 0.5) && (dist < 0.55);

        // 1) High-tier Reverse-Z contact darkening (4-tap SSAO-lite grounding tracks, wheels & craters).
        if (aoStr > 0.01 && !isHeldHand && dist < 48.0) {
            vec2 px = (2.2 / max(InSize, vec2(1.0)));
            float occ = 0.0;
            vec2 offsets[4] = vec2[4](
                vec2( px.x,  0.0),
                vec2(-px.x,  0.0),
                vec2( 0.0,  px.y),
                vec2( 0.0, -px.y)
            );
            for (int i = 0; i < 4; i++) {
                float sd = texture(MainDepthSampler, texCoord + offsets[i]).r;
                if (!isSkyDepth(sd)) {
                    float sDist = length(reconstructPosRel(texCoord + offsets[i], sd, invVp));
                    float diff = dist - sDist;
                    // Nearby occluder slightly closer to camera darkens contact crevices cleanly.
                    if (diff > 0.04 && diff < 1.35) {
                        occ += (1.0 - diff / 1.35);
                    }
                }
            }
            float ao = 1.0 - clamp(occ * 0.25 * aoStr, 0.0, 0.34);
            col *= ao;
        }

        // 2) Subtle exponential atmospheric perspective haze (gives long-range tank duels real depth).
        if (hazeStr > 0.01 && !isHeldHand && dist > 22.0) {
            float nightFactor = Params0.x;
            float rainLevel = Params0.y;
            float density = (0.0024 + 0.0038 * rainLevel) * hazeStr;
            float haze = 1.0 - exp(-(dist - 22.0) * density);
            haze = clamp(haze, 0.0, 0.42);
            vec3 dayHaze = mix(SkyColor.rgb, vec3(0.74, 0.82, 0.92), 0.35);
            vec3 nightHaze = vec3(0.035, 0.045, 0.068);
            vec3 fogCol = mix(dayHaze, nightHaze, nightFactor);
            col = mix(col, fogCol, haze);
        }
    }

    // 3) Composite Dual-Kawase HDR bloom (explosions, muzzle blasts, tracers, molten rims, hot barrels).
    if (bloomStr > 0.01) {
        vec3 bloom = texture(BloomSampler, texCoord).rgb;
        col += bloom * bloomStr;
    }

    // 4) Crisp tactical color grading + ACES filmic tonemap (never washes out vanilla UI/HUD which draws after).
    if (tonemapStr > 0.01) {
        // Gentle S-curve contrast + warm daylight / cool moonlight atmospheric color grade.
        float nightFactor = Params0.x;
        vec3 linearCol = pow(max(col, vec3(1e-5)), vec3(1.12));
        vec3 graded = linearCol * mix(vec3(1.03, 1.01, 0.98), vec3(0.95, 0.99, 1.08), nightFactor);
        vec3 mapped = acesFilmic(graded * 1.18);
        // Subtle tactical vibrance & shadow readability lift at night.
        float luma = dot(mapped, vec3(0.299, 0.587, 0.114));
        mapped = mix(vec3(luma), mapped, 1.08);
        mapped += vec3(0.006, 0.008, 0.012) * nightFactor;
        // Subtle cinematic vignette (keeps center crisp and draws eye to battlefield).
        vec2 v = texCoord - 0.5;
        float vig = 1.0 - dot(v, v) * 0.22;
        mapped *= vig;
        col = mix(col, clamp(mapped, 0.0, 1.0), tonemapStr);
    }

    fragColor = vec4(clamp(col, 0.0, 1.0), scene.a);
}
