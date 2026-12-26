// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, shadows_disabled, fog_disabled;
// Living shadow: a tail of dark flame and drops that let go of it. The mesh carries along, liveliness,
// seed and drop (UV, UV2), the root of a drop, and its place and normal at rest.
#include "res://companions/shared/pets2/shaders/noise.gdshaderinc"
#include "res://companions/shared/pets2/shaders/rest.gdshaderinc"
uniform float speed = 1.0;
uniform float wild = 1.0;
uniform float rise = 1.0;
uniform float solid : hint_range(0.0, 1.0) = 0.85;
group_uniforms ramp; // From the edge to the heart, linear.
uniform vec3 ramp_a = vec3(0.16, 0.05, 0.42);
uniform vec3 ramp_b = vec3(0.05, 0.016, 0.16);
uniform vec3 ramp_c = vec3(0.02, 0.008, 0.075);
uniform vec3 ramp_d = vec3(0.012, 0.005, 0.045);
group_uniforms;
instance uniform float clock = 0.0;
instance uniform float power = 0.0;
varying vec4 flame;
varying vec3 rest;

void vertex() {
	vec4 kind = vec4(UV, UV2);
	vec3 root = unpack_place(vec3(CUSTOM0.xyz)), n = unpack_normal(CUSTOM1.zw);
	rest = unpack_place(vec3(CUSTOM0.w, CUSTOM1.xy));
	vec3 to = rest;
	float t = clock * speed, life = 1.0;
	if (kind.w > 0.5) {
		// A drop: grows, travels, lets go and burns out.
		float c = fract(abs(t) * (0.55 + kind.z * 0.35) + kind.z * 7.31);
		life = c;
		float size = smoothstep(0.0, 0.3, c) * (1.0 - c) * 1.5 * (0.75 + 0.45 * power);
		to = root + (to - root) * vec3(size, size * (1.0 + c * 0.7), size);
		to += vec3(sin(c * 9.0 + kind.z * 40.0) * 0.045 * c, c * c * 0.34 * rise, 0.0);
	} else {
		float free = smoothstep(0.05, 0.75, kind.x) * smoothstep(1.02, 0.72, kind.x) * kind.y;
		vec3 q = rest * vec3(7.0, 4.2, 7.0) - vec3(0.0, t * 3.4, 0.0);
		float a = noise3(q) - 0.42, b = noise3(q * 2.1 + 9.0) - 0.5;
		to += n * (a * 0.17 + b * 0.06) * free * wild * (0.7 + 0.5 * power);
		to.y += max(a, 0.0) * 0.16 * free * wild;
		to.xz += vec2(sin(t * 5.1 + rest.y * 6.0), cos(t * 4.3 + rest.y * 5.0)) * 0.03 * kind.x * kind.x * (0.4 + 0.6 * kind.y);
		to += n * power * 0.02 * free;
	}
	VERTEX += bone_turn(n, NORMAL, TANGENT) * (to - rest);
	flame = vec4(kind.xyz, kind.w > 0.5 ? life : -1.0);
}

void fragment() {
	float t = clock * speed, facing = abs(dot(normalize(NORMAL), normalize(VIEW)));
	float n = fbm(rest * vec3(8.0, 4.6, 8.0) - vec3(0.0, t * 3.0, 0.0));
	float fade = flame.w >= 0.0 ? 1.0 - flame.w * 0.8 : 1.0 - flame.x * 0.5;
	float heat = facing * facing * 0.72 * fade + (n - 0.5) * 1.15 + 0.06 + power * mix(0.12, 0.02, step(0.0, power));
	vec3 c = mix(ramp_a, ramp_b, smoothstep(0.02, 0.3, heat));
	c = mix(c, ramp_c, smoothstep(0.32, 0.58, heat));
	c = mix(c, ramp_d, smoothstep(0.62, 0.92, heat));
	float rag = flame.w >= 0.0 ? flame.w * 0.5 : smoothstep(0.35, 1.0, flame.x) * 0.55;
	float a = smoothstep(0.03, flame.w >= 0.0 ? 0.75 : 0.32, facing - (0.62 - n) * rag * 1.5);
	a *= smoothstep(0.0, 0.12, flame.x + step(0.0, flame.w));
	ALBEDO = c * a;
	ALPHA = a * solid;
}
