// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Living fire along the tail and on the brow. Moves in the rest pose, then turns with the bones.
// UV and UV2: along the flame, liveliness, seed, 1 for a lick. CUSTOM0 where a lick is rooted.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, fog_disabled, shadows_disabled;
#include "res://companions/shared/pets1/noise.gdshaderinc"
#include "res://companions/shared/pets1/rest_pose.gdshaderinc"

/// Colors from the edge to the heart, linear HDR.
uniform vec3 ramp_edge = vec3(0.55, 0.022, 0.006);
uniform vec3 ramp_outer = vec3(1.25, 0.13, 0.008);
uniform vec3 ramp_inner = vec3(2.1, 0.55, 0.03);
uniform vec3 ramp_heart = vec3(2.7, 1.6, 0.35);
uniform float solid : hint_range(0.0, 1.0) = 0.9;
uniform float speed = 1.0;
uniform float wild = 1.0;
/// How high a lick climbs.
uniform float rise = 1.0;
instance uniform float clock = 0.0;
instance uniform float power : hint_range(-1.0, 1.6) = 0.0;

varying vec3 place;
varying vec4 flame;

void vertex() {
	vec3 rest = CUSTOM1.xyz, normal = CUSTOM2.xyz, moved = rest;
	vec4 f = vec4(UV, UV2);
	float t = clock * speed, life = -1.0;
	if (f.w > 0.5) {
		// A lick: grows, climbs, lets go and burns out.
		float c = fract(abs(t) * (0.55 + f.z * 0.35) + f.z * 7.31);
		life = c;
		float size = smoothstep(0.0, 0.3, c) * (1.0 - c) * 1.5 * (0.75 + 0.45 * power);
		vec3 root = CUSTOM0.xyz;
		moved = root + (rest - root) * vec3(size, size * (1.0 + c * 0.7), size);
		moved += vec3(sin(c * 9.0 + f.z * 40.0) * 0.045 * c, c * c * 0.34 * rise, 0.0);
	} else {
		float free = smoothstep(0.05, 0.75, f.x) * smoothstep(1.02, 0.72, f.x) * f.y;
		vec3 q = rest * vec3(7.0, 4.2, 7.0) - vec3(0.0, t * 3.4, 0.0);
		float n = noise3(q) - 0.42, m = noise3(q * 2.1 + 9.0) - 0.5;
		moved += normal * (n * 0.17 + m * 0.06) * free * wild * (0.7 + 0.5 * power);
		moved.y += max(n, 0.0) * 0.16 * free * wild;
		moved.xz += vec2(sin(t * 5.1 + rest.y * 6.0), cos(t * 4.3 + rest.y * 5.0)) * 0.03 * f.x * f.x * (0.4 + 0.6 * f.y);
		moved += normal * power * 0.02 * free;
	}
	VERTEX += bone_turn(normal, NORMAL, TANGENT) * (moved - rest);
	place = rest;
	flame = vec4(f.xyz, life);
}

void fragment() {
	float facing = abs(dot(normalize(NORMAL), VIEW)), t = clock * speed;
	float n = fbm(place * vec3(8.0, 4.6, 8.0) - vec3(0.0, t * 3.0, 0.0));
	bool lick = flame.w >= 0.0;
	float fade = lick ? 1.0 - flame.w * 0.8 : 1.0 - flame.x * 0.5;
	float heat = facing * facing * 0.72 * fade + (n - 0.5) * 1.15 + 0.06 + power * mix(0.12, 0.02, step(0.0, power));
	vec3 c = mix(ramp_edge, ramp_outer, smoothstep(0.02, 0.3, heat));
	c = mix(c, ramp_inner, smoothstep(0.32, 0.58, heat));
	c = mix(c, ramp_heart, smoothstep(0.62, 0.92, heat));
	float rag = lick ? flame.w * 0.5 : smoothstep(0.35, 1.0, flame.x) * 0.55;
	float a = smoothstep(0.03, lick ? 0.75 : 0.32, facing - (0.62 - n) * rag * 1.5);
	a *= smoothstep(0.0, 0.12, flame.x + (lick ? 1.0 : 0.0));
	ALBEDO = c * a;
	ALPHA = a * solid;
}
