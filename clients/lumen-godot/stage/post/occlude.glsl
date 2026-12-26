#[compute]
// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Copies the picture and grounds it with ambient occlusion computed from depth alone.
#version 450
layout(local_size_x = 8, local_size_y = 8) in;
layout(set = 0, binding = 0) uniform sampler2D picture;
layout(set = 0, binding = 1) uniform sampler2D depth;
layout(set = 0, binding = 2, rgba16f) uniform restrict writeonly image2D result;
layout(push_constant, std430) uniform Params {
	vec4 lens; // Projection [0][0], [1][1], [2][2], [3][2]. Its Y points down and its depth is reversed.
	ivec2 size;
	float amount; // 0 only copies.
	float pad;
} p;

vec3 place(vec2 uv) {
	float z = -p.lens.w / (texelFetch(depth, clamp(ivec2(uv * vec2(p.size)), ivec2(0), p.size - 1), 0).x + p.lens.z);
	return vec3((uv * 2.0 - 1.0) * -z / p.lens.xy, z);
}
float noise(vec2 v) { return fract(52.9829189 * fract(dot(v, vec2(0.06711056, 0.00583715)))); }

void main() {
	ivec2 at = ivec2(gl_GlobalInvocationID.xy);
	if (any(greaterThanEqual(at, p.size))) return;
	vec4 color = texelFetch(picture, at, 0);
	if (p.amount <= 0.0 || texelFetch(depth, at, 0).x <= 0.0) {
		imageStore(result, at, color);
		return;
	}
	vec2 texel = 1.0 / vec2(p.size), uv = (vec2(at) + 0.5) * texel;
	vec3 c = place(uv);
	vec3 r = place(uv + vec2(texel.x, 0.0)) - c, l = c - place(uv - vec2(texel.x, 0.0));
	vec3 u = place(uv - vec2(0.0, texel.y)) - c, b = c - place(uv + vec2(0.0, texel.y));
	vec3 n = normalize(cross(abs(r.z) < abs(l.z) ? r : l, abs(u.z) < abs(b.z) ? u : b));
	float reach = 0.42;
	float radius = clamp(reach * abs(p.lens.y) * 0.5 / -c.z, 0.002, 0.08);
	float turn = noise(vec2(at.x, p.size.y - 1 - at.y) + 0.5) * 6.2831853, sum = 0.0;
	for (int i = 0; i < 14; i++) {
		float k = (float(i) + 0.5) / 14.0, a = turn + float(i) * 2.3999632;
		vec2 o = vec2(cos(a) * texel.x / texel.y, -sin(a)) * sqrt(k) * radius;
		vec3 v = place(uv + o) - c;
		float len = length(v);
		sum += max(dot(n, v / max(len, 1e-4)) - 0.12, 0.0) * (1.0 - smoothstep(reach * 0.2, reach * 1.6, len));
	}
	float ao = 1.0 - clamp(sum / 14.0 * 2.2, 0.0, 1.0) * p.amount;
	// Light sources and glowing particles stay clean.
	float glow = smoothstep(0.7, 1.4, max(color.r, max(color.g, color.b)));
	imageStore(result, at, vec4(color.rgb * mix(ao, 1.0, glow), color.a));
}
