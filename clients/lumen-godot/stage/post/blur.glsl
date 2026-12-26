#[compute]
// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Bloom, step 2: one direction of a Gaussian blur. Two samples share one filtered fetch.
#version 450
layout(local_size_x = 8, local_size_y = 8) in;
layout(set = 0, binding = 0) uniform sampler2D picture;
layout(set = 0, binding = 1, rgba16f) uniform restrict writeonly image2D result;
layout(push_constant, std430) uniform Params {
	ivec2 size;
	vec2 direction;
	float center;
	int pairs;
	vec2 taps[11]; // Offset in pixels and weight.
} p;

void main() {
	ivec2 at = ivec2(gl_GlobalInvocationID.xy);
	if (any(greaterThanEqual(at, p.size))) return;
	vec2 texel = 1.0 / vec2(p.size), uv = (vec2(at) + 0.5) * texel;
	vec3 sum = textureLod(picture, uv, 0.0).rgb * p.center;
	for (int i = 0; i < p.pairs; i++) {
		vec2 o = p.direction * texel * p.taps[i].x;
		sum += (textureLod(picture, uv + o, 0.0).rgb + textureLod(picture, uv - o, 0.0).rgb) * p.taps[i].y;
	}
	imageStore(result, at, vec4(sum, 1.0));
}
