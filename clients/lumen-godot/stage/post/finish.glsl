#[compute]
// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Adds the bloom, then lift, gain, saturation, vignette, impact fringe and a trace of grain.
// Runs in linear HDR, before Godot's tone mapping.
#version 450
layout(local_size_x = 8, local_size_y = 8) in;
layout(set = 0, binding = 0) uniform sampler2D picture;
layout(set = 0, binding = 1, rgba16f) uniform restrict writeonly image2D result;
layout(set = 0, binding = 2) uniform sampler2D bloom[5];
layout(push_constant, std430) uniform Params {
	vec3 lift;
	float saturation;
	vec3 gain;
	float vignette;
	vec3 flash_color;
	float flash;
	ivec2 size;
	float strength;
	float radius;
	float time;
	float pad[3];
} p;

float share(float factor) { return mix(factor, 1.2 - factor, p.radius) * 3.0 * p.strength; }
vec3 light(vec2 uv) {
	vec3 color = textureLod(picture, uv, 0.0).rgb;
	if (p.strength <= 0.0) return color;
	return color + share(1.0) * textureLod(bloom[0], uv, 0.0).rgb + share(0.8) * textureLod(bloom[1], uv, 0.0).rgb
		+ share(0.6) * textureLod(bloom[2], uv, 0.0).rgb + share(0.4) * textureLod(bloom[3], uv, 0.0).rgb
		+ share(0.2) * textureLod(bloom[4], uv, 0.0).rgb;
}
float hash(vec2 v) { return fract(sin(dot(v, vec2(12.9898, 78.233))) * 43758.5453); }

void main() {
	ivec2 at = ivec2(gl_GlobalInvocationID.xy);
	if (any(greaterThanEqual(at, p.size))) return;
	vec2 uv = (vec2(at) + 0.5) / vec2(p.size), c = uv - 0.5;
	float r = dot(c, c);
	vec3 color = light(uv);
	if (p.flash > 0.002) {
		vec2 o = c * p.flash * 0.02 * (0.3 + r * 3.0);
		color.r = light(uv - o).r;
		color.b = light(uv + o).b;
	}
	float luma = dot(color, vec3(0.2126, 0.7152, 0.0722));
	color = mix(vec3(luma), color, p.saturation);
	color = color * p.gain + p.lift * (1.0 - clamp(luma, 0.0, 1.0));
	color *= 1.0 - p.vignette * smoothstep(0.12, 0.62, r * 1.25);
	color += p.flash_color * p.flash * 0.22 * (1.0 - r);
	color += (hash(vec2(at) + fract(p.time) * 61.0) - 0.5) * 0.006 * (0.4 + luma);
	imageStore(result, at, vec4(max(color, 0.0), 1.0));
}
