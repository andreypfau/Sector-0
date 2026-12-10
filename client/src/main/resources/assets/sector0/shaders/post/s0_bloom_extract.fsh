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
    vec4 Params0;
    vec4 Params1;   // y=bloomStr
    vec4 Params2;
    vec4 SkyColor;
    vec4 LPosR[16];
    vec4 LDirC[16];
    vec4 LColI[16];
    vec4 ConcussionParams;
};

layout(location = 0) out vec4 fragColor;

void main() {
    float bloomStr = Params1.y;
    if (bloomStr <= 0.01) {
        fragColor = vec4(0.0, 0.0, 0.0, 1.0);
        return;
    }
    vec2 px = 1.0 / max(InSize, vec2(1.0));
    // 4-tap box prefilter kills single-pixel specular aliasing.
    vec3 c = 0.25 * (
        texture(InSampler, texCoord + vec2(-px.x, -px.y)).rgb +
        texture(InSampler, texCoord + vec2( px.x, -px.y)).rgb +
        texture(InSampler, texCoord + vec2(-px.x,  px.y)).rgb +
        texture(InSampler, texCoord + vec2( px.x,  px.y)).rgb
    );

    float maxC = max(c.r, max(c.g, c.b));
    float minC = min(c.r, min(c.g, c.b));
    float sat = (maxC > 1e-4) ? ((maxC - minC) / maxC) : 0.0;
    // Emissive-aware threshold: HDR explosions/muzzle/tracers/molten steel bloom strongly while daytime & sunset skies stay crisp.
    float warmth = clamp((c.r - c.b) * 1.35, 0.0, 1.0);
    float threshold = mix(0.99, 0.84, clamp(sat * 0.35 + warmth * 0.50, 0.0, 1.0));
    float knee = 0.16;
    float soft = clamp(maxC - threshold + knee, 0.0, 2.0 * knee);
    soft = (soft * soft) / max(4.0 * knee, 1e-4);
    float contrib = max(soft, maxC - threshold) / max(maxC, 1e-4);

    vec3 extracted = c * max(contrib, 0.0) * (1.0 + warmth * 0.45);
    fragColor = vec4(min(extracted, vec3(3.5)), 1.0);
}
