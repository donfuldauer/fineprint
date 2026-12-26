#[compute]
// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Bloom, step 1: keeps what is brighter than the threshold, at half size.
#version 450
layout(local_size_x = 8, local_size_y = 8) in;
layout(set = 0, binding = 0) uniform sampler2D picture;
layout(set = 0, binding = 1, rgba16f) uniform restrict writeonly image2D result;
layout(push_constant, std430) uniform Params {
	ivec2 size;
	float threshold;
	float pad;
} p;

void main() {
	ivec2 at = ivec2(gl_GlobalInvocationID.xy);
	if (any(greaterThanEqual(at, p.size))) return;
	vec3 color = clamp(textureLod(picture, (vec2(at) + 0.5) / vec2(p.size), 0.0).rgb, 0.0, 65504.0);
	float luma = dot(color, vec3(0.2126, 0.7152, 0.0722));
	imageStore(result, at, vec4(color * smoothstep(p.threshold, p.threshold + 0.01, luma), 1.0));
}
