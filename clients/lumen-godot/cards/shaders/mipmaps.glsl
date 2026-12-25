#[compute]
// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
#version 450
// Shrinks one level of a picture into the next.

layout(local_size_x = 8, local_size_y = 8) in;
layout(set = 0, binding = 0) uniform sampler2D source;
layout(rgba8, set = 0, binding = 1) uniform restrict writeonly image2D target;
layout(push_constant, std430) uniform Params {
	ivec2 size;
	int color;
	int unused;
};

vec3 linear(vec3 c) { return mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(0.04045, c)); }
vec3 srgb(vec3 c) { return mix(c * 12.92, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, step(0.0031308, c)); }

void main() {
	ivec2 at = ivec2(gl_GlobalInvocationID.xy);
	if (any(greaterThanEqual(at, size))) return;
	vec2 uv = (vec2(at) + 0.5) / vec2(size);
	if (color == 0) {
		imageStore(target, at, textureLod(source, uv, 0.0));
		return;
	}
	vec2 d = 0.25 / vec2(size);
	vec4 a = textureLod(source, uv + vec2(-d.x, -d.y), 0.0), b = textureLod(source, uv + vec2(d.x, -d.y), 0.0);
	vec4 e = textureLod(source, uv + vec2(-d.x, d.y), 0.0), f = textureLod(source, uv + vec2(d.x, d.y), 0.0);
	imageStore(target, at, vec4(srgb((linear(a.rgb) + linear(b.rgb) + linear(e.rgb) + linear(f.rgb)) / 4.0), (a.a + b.a + e.a + f.a) / 4.0));
}
