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
    // 5-tap Dual-Kawase downsample (fast bilinear pyramid).
    vec3 sum = texture(InSampler, texCoord).rgb * 4.0;
    sum += texture(InSampler, texCoord + vec2(-hp.x, -hp.y)).rgb;
    sum += texture(InSampler, texCoord + vec2( hp.x, -hp.y)).rgb;
    sum += texture(InSampler, texCoord + vec2(-hp.x,  hp.y)).rgb;
    sum += texture(InSampler, texCoord + vec2( hp.x,  hp.y)).rgb;
    fragColor = vec4(sum * 0.125, 1.0);
}
