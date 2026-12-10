#version 330
#extension GL_ARB_separate_shader_objects : require

#include <minecraft:fog.glsl>
#include <minecraft:dynamictransforms.glsl>
#include <minecraft:projection.glsl>
#include <minecraft:globals.glsl>

layout(location = 0) in vec3 Position;
layout(location = 1) in vec2 UV0;
layout(location = 2) in vec4 Color;

layout(location = 0) out vec3 posRel;
layout(location = 1) out vec2 worldXZ;
layout(location = 2) out vec4 waterAttr;
layout(location = 3) out float sphericalDist;
layout(location = 4) out float cylindricalDist;

void main() {
    gl_Position = ProjMat * ModelViewMat * vec4(Position, 1.0);
    posRel = Position;
    worldXZ = UV0;
    waterAttr = Color;
    sphericalDist = fog_spherical_distance(Position);
    cylindricalDist = fog_cylindrical_distance(Position);
}
