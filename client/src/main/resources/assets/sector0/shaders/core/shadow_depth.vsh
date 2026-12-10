#version 330
#extension GL_ARB_separate_shader_objects : require

layout(location = 0) in vec3 Position;
layout(location = 1) in float CasterId;

layout(std140) uniform ShadowPassData {
    vec4 LightVp0;
    vec4 LightVp1;
    vec4 LightVp2;
    vec4 LightVp3;
    vec4 DepthParams;   // x=isPerspective, y=invFarM, z=orthoZScale, w=orthoZBias
    vec4 ExcludeParams; // x=excludeCasterId (0 => none)
};

layout(location = 0) out float vLinearDepth;

void main() {
    if (abs(ExcludeParams.x) > 0.5 && abs(CasterId - ExcludeParams.x) < 0.5) {
        gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
        vLinearDepth = 1.0;
        return;
    }
    mat4 lightVp = mat4(LightVp0, LightVp1, LightVp2, LightVp3);
    vec4 clip = lightVp * vec4(Position, 1.0);
    gl_Position = clip;
    vLinearDepth = (DepthParams.x > 0.5)
        ? clamp(clip.w * DepthParams.y, 0.0, 1.0)
        : clamp(clip.z * DepthParams.z + DepthParams.w, 0.0, 1.0);
}
