// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type particles;
render_mode disable_velocity;
// Sparks, dust, motes and rings of the observatory. Where a particle is follows from its age alone:
// drag, gravity and one bounce on a floor. Works for bursts and for streams from a moving emitter.
// The place goes to sprite.gdshader in the last column, the way it came in the first.
#include "res://battlefields/shared/particles/random.gdshaderinc"

uniform vec3 velocity = vec3(0.0); // In the space of the emitter.
uniform float spread = 0.0; // Added in every direction.
uniform float life = 1.0;
uniform float size = 0.1;
uniform float grow = 0.3; // Size at the end of life.
uniform float gravity = 0.0;
uniform float drag = 0.4;
uniform float floor_height = -60.0;
uniform float stagger = 0.0; // Seconds between one particle and the next in a burst.
uniform vec2 disc = vec2(0.0); // They start between these radii, the outer ones later.
uniform float disc_delay = 0.09;
group_uniforms colors;
uniform vec3 color_a : source_color = vec3(1.0);
uniform vec3 color_b : source_color = vec3(1.0);
uniform vec3 color_c : source_color = vec3(1.0);
uniform vec2 shares = vec2(1.0, 0.0); // Of the first and the second color.
uniform float brightness = 1.0;

vec3 place(vec3 from, vec3 speed, float age) {
	vec3 p = from + speed * (1.0 - exp(-drag * age)) / drag;
	if (gravity <= 0.0) p.y -= 0.5 * gravity * age * age;
	else {
		float fall = sqrt(speed.y * speed.y + 2.0 * gravity * max(from.y - floor_height, 0.0)), after = age - (speed.y + fall) / gravity;
		p.y = after < 0.0 ? from.y + speed.y * age - 0.5 * gravity * age * age : floor_height + max(0.0, 0.42 * fall * after - 0.5 * gravity * after * after);
	}
	return p;
}

void start() {
	uint state = hash(NUMBER + 1u + RANDOM_SEED);
	float turn = rand(state) * TAU, u = rand(state) * 2.0 - 1.0, k = spread * pow(rand(state), 1.0 / 3.0), s = sqrt(1.0 - u * u);
	vec3 from = EMISSION_TRANSFORM[3].xyz;
	float delay = stagger * float(INDEX);
	if (disc.y > 0.0) {
		float around = rand(state) * TAU, away = between(state, disc);
		from += vec3(cos(around), 0.0, sin(around) * 0.72) * away;
		delay += away * disc_delay;
	}
	USERDATA1 = vec4(from, -delay);
	USERDATA2 = vec4(mat3(EMISSION_TRANSFORM) * velocity + vec3(cos(turn) * s, u, sin(turn) * s) * k, life * between(state, vec2(0.7, 1.15)));
	float pick = rand(state);
	COLOR = vec4((pick < shares.x ? color_a : (pick < shares.x + shares.y ? color_b : color_c)) * brightness * between(state, vec2(0.7, 1.15)), 1.0);
	CUSTOM = vec4(0.0, rand(state), size * between(state, vec2(0.75, 1.2)), grow);
	TRANSFORM = mat4(vec4(0.0), vec4(0.0), vec4(0.0), vec4(from, 1.0));
}

void process() {
	USERDATA1.w += DELTA;
	float age = USERDATA1.w;
	CUSTOM.x = age / USERDATA2.w;
	if (CUSTOM.x > 1.0) ACTIVE = false;
	vec3 p = place(USERDATA1.xyz, USERDATA2.xyz, max(age, 0.0)), before = place(USERDATA1.xyz, USERDATA2.xyz, max(age - 0.055, 0.0));
	TRANSFORM = mat4(vec4(p - before, 0.0), vec4(0.0), vec4(0.0), vec4(p, 1.0));
}
