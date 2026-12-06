#version 330
#extension GL_ARB_separate_shader_objects : require

uniform sampler2D InSampler;

layout(location = 0) in vec2 texCoord;

layout(std140) uniform SamplerInfo {
    vec2 OutSize;
    vec2 InSize;
};

layout(location = 0) out vec4 fragColor;

void main() {
    vec2 hp = 1.0 / max(InSize, vec2(1.0));
    // 8-tap Dual-Kawase tent upsample (silky wide bloom halo).
    vec3 sum = vec3(0.0);
    sum += texture(InSampler, texCoord + vec2(-hp.x * 2.0, 0.0)).rgb;
    sum += texture(InSampler, texCoord + vec2( hp.x * 2.0, 0.0)).rgb;
    sum += texture(InSampler, texCoord + vec2(0.0, -hp.y * 2.0)).rgb;
    sum += texture(InSampler, texCoord + vec2(0.0,  hp.y * 2.0)).rgb;
    sum += texture(InSampler, texCoord + vec2(-hp.x, -hp.y)).rgb * 2.0;
    sum += texture(InSampler, texCoord + vec2( hp.x, -hp.y)).rgb * 2.0;
    sum += texture(InSampler, texCoord + vec2(-hp.x,  hp.y)).rgb * 2.0;
    sum += texture(InSampler, texCoord + vec2( hp.x,  hp.y)).rgb * 2.0;
    fragColor = vec4(sum / 12.0, 1.0);
}
