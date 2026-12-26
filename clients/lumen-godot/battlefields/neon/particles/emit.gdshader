// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type particles;
render_mode disable_velocity;
// Sparks, drops, steam and motes whose flight is worked out from their age, with one bounce. For
// one-shot sprays (shared/burst.gd) and for sources that never stop. Lifetime: life x 1.15 + stagger.
#include "res://battlefields/shared/particles/random.gdshaderinc"
uniform vec3 velocity = vec3(0.0, 1.0, 0.0);
uniform vec3 variation = vec3(0.0); // Of the velocity, for each axis.
uniform float spread = 1.0; // Added in all directions.
uniform vec3 scatter = vec3(0.0); // Of the start, for each axis.
uniform float life = 1.0;
uniform float size = 0.05;
uniform float grow = 0.3; // Size at the end of life. Sparks shrink to it evenly, others jump up.
uniform bool even_growth = true;
uniform float gravity = 0.0;
uniform float drag = 0.4;
uniform float ground = -60.0;
uniform float stagger = 0.0; // Seconds over which a spray is let go.
uniform bool weakens = false; // Later ones of a staggered spray fly less far.
group_uniforms colors;
uniform vec4 color_a : source_color = vec4(1.0);
uniform vec4 color_b : source_color = vec4(1.0);
uniform vec4 color_c : source_color = vec4(1.0);
uniform int color_count : hint_range(1, 3) = 1;
uniform float brightness = 1.0;

vec3 place(vec3 from, vec3 v, float age) {
	float d = max(drag, 0.001);
	vec3 p = from + v * (1.0 - exp(-d * age)) / d;
	if (gravity > 0.0) {
		float h = max(from.y - ground, 0.0), hit = sqrt(v.y * v.y + 2.0 * gravity * h), b = age - (v.y + hit) / gravity;
		p.y = b < 0.0 ? from.y + v.y * age - 0.5 * gravity * age * age : ground + max(0.0, 0.42 * hit * b - 0.5 * gravity * b * b);
	} else p.y -= 0.5 * gravity * age * age;
	return p;
}

void start() {
	uint state = hash(NUMBER + 1u + RANDOM_SEED);
	float a = rand(state) * TAU, u = between(state, vec2(-1.0, 1.0)), k = spread * pow(rand(state), 1.0 / 3.0), s = sqrt(1.0 - u * u), late = rand(state);
	vec3 v = velocity + variation * vec3(between(state, vec2(-1.0, 1.0)), between(state, vec2(-1.0, 1.0)), between(state, vec2(-1.0, 1.0)));
	if (weakens) v.xz *= 1.0 - late;
	v += vec3(cos(a) * s, u, sin(a) * s) * k;
	vec3 from = EMISSION_TRANSFORM[3].xyz + scatter * vec3(between(state, vec2(-1.0, 1.0)), between(state, vec2(-1.0, 1.0)), between(state, vec2(-1.0, 1.0)));
	int pick = int(floor(rand(state) * float(color_count)));
	USERDATA1 = vec4(from, size * between(state, vec2(0.75, 1.2)));
	USERDATA2 = vec4(v, life * between(state, vec2(0.7, 1.15)));
	USERDATA3 = vec4((pick == 0 ? color_a : (pick == 1 ? color_b : color_c)).rgb * brightness * between(state, vec2(0.7, 1.15)), rand(state));
	USERDATA4.x = -late * stagger;
}

void process() {
	float age = USERDATA4.x + DELTA, k = age / USERDATA2.w;
	USERDATA4.x = age;
	if (k > 1.0) ACTIVE = false;
	vec3 at = place(USERDATA1.xyz, USERDATA2.xyz, max(age, 0.0));
	float now = age < 0.0 ? 0.0 : USERDATA1.w * mix(1.0, grow, even_growth ? k : 1.0 - (1.0 - k) * (1.0 - k));
	TRANSFORM = mat4(vec4(now, 0.0, 0.0, 0.0), vec4(0.0, now, 0.0, 0.0), vec4(0.0, 0.0, now, 0.0), vec4(at, 1.0));
	COLOR = USERDATA3;
	CUSTOM = vec4(at - place(USERDATA1.xyz, USERDATA2.xyz, max(age - 0.055, 0.0)), k);
}
