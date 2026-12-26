// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type particles;
render_mode disable_velocity;
// One answer of a prop: petals, dust, sparks. For a one-shot emitter with explosiveness 1 whose lifetime
// is the longest life. Directions and the floor are in world space.
#include "random.gdshaderinc"
global uniform vec3 place_breeze; // Pushes petals, leaves and smoke.

uniform vec3 direction = vec3(0.0); // Zero flies apart in all directions.
uniform float spread = 1.0; // Around the direction. 1 is wide.
uniform vec2 speed = vec2(0.5, 2.0);
uniform float from = 0.05; // Radius of the ball in which they start.
uniform vec2 size = vec2(0.05, 0.1);
uniform vec2 life = vec2(0.6, 1.4);
uniform float grow = 0.0;
uniform float gravity = 0.0;
uniform float drag = 0.8;
uniform float bounce = 0.0;
uniform float floor_height = -99.0;
uniform float fade_in = 0.03;
uniform bool tumbles = false; // Petals, leaves and chips turn in space. Others face the camera.
uniform float breeze = 0.0; // 0.8 for petals and leaves, 0.4 for smoke.
uniform float roll = 1.0;
uniform bool streaks = false; // Sparks follow their direction of travel.
group_uniforms colors;
uniform vec4 color_a : source_color = vec4(1.0);
uniform vec4 color_b : source_color = vec4(1.0);
uniform vec4 color_c : source_color = vec4(1.0);
uniform vec4 color_d : source_color = vec4(1.0);
uniform int color_count : hint_range(1, 4) = 1;
uniform float brightness = 1.0;

void start() {
	uint state = hash(NUMBER + 1u + RANDOM_SEED);
	float y = rand(state) * 2.0 - 1.0, a = rand(state) * TAU, k = sqrt(1.0 - y * y);
	vec3 v = vec3(cos(a) * k, y, sin(a) * k);
	TRANSFORM = mat4(1.0);
	TRANSFORM[3].xyz = EMISSION_TRANSFORM[3].xyz + v * from * pow(rand(state), 1.0 / 3.0);
	if (dot(direction, direction) > 0.0) v = normalize(v * spread + direction);
	VELOCITY = v * between(state, speed);
	USERDATA1 = vec4(rand(state) * TAU, rand(state) * TAU, rand(state) * TAU, between(state, size));
	USERDATA2 = vec4(vec3(between(state, vec2(-5.0, 5.0)), between(state, vec2(-5.0, 5.0)), between(state, vec2(-4.0, 4.0))) * roll, 0.0);
	int pick = int(floor(rand(state) * float(color_count)));
	vec4 c = pick == 0 ? color_a : (pick == 1 ? color_b : (pick == 2 ? color_c : color_d));
	c.rgb *= brightness * (tumbles ? between(state, vec2(0.75, 1.15)) : 1.0);
	USERDATA3 = c;
	USERDATA4.x = between(state, life);
	CUSTOM = vec4(0.0, 1.0, rand(state) * 0.98, 0.0);
}

void process() {
	float age = USERDATA2.w + DELTA, seed = CUSTOM.z, scale = USERDATA1.w;
	vec3 at = TRANSFORM[3].xyz, euler = USERDATA1.xyz, spin = USERDATA2.xyz;
	if (age >= USERDATA4.x) ACTIVE = false;
	VELOCITY *= exp(-drag * DELTA);
	VELOCITY.y -= gravity * DELTA;
	VELOCITY += place_breeze * breeze * DELTA;
	at += VELOCITY * DELTA;
	if (at.y < floor_height + scale * 0.3) {
		at.y = floor_height + scale * 0.3;
		if (VELOCITY.y < 0.0) VELOCITY.y *= -bounce;
		VELOCITY.xz *= exp(-6.0 * DELTA);
		spin *= exp(-8.0 * DELTA);
		if (tumbles) {
			euler.x += (PI / 2.0 - mod(euler.x, PI)) * min(1.0, DELTA * 8.0);
			euler.y *= exp(-6.0 * DELTA);
		}
	} else if (tumbles) {
		at.x += sin(age * 3.0 + seed * 20.0) * DELTA * 0.25;
		at.z += cos(age * 2.3 + seed * 9.0) * DELTA * 0.2;
	}
	euler += spin * DELTA;
	float k = age / USERDATA4.x, fade = min(1.0, age / fade_in) * (1.0 - pow(max(0.0, (k - 0.6) / 0.4), 1.5));
	float now = scale * (1.0 + grow * k) * (tumbles ? min(1.0, age * 9.0) : 1.0);
	mat3 basis = (tumbles ? turned(euler) : mat3(1.0)) * max(now, 1e-5);
	TRANSFORM = mat4(vec4(basis[0], 0.0), vec4(basis[1], 0.0), vec4(basis[2], 0.0), vec4(at, 1.0));
	COLOR = vec4(USERDATA3.rgb, USERDATA3.a * fade);
	CUSTOM.x = streaks ? atan(-VELOCITY.x, VELOCITY.y * 0.62 - VELOCITY.z * 0.78) : euler.z;
	CUSTOM.y = streaks ? 0.6 + min(5.0, length(VELOCITY) * 0.5) : 1.0;
	USERDATA1.xyz = euler;
	USERDATA2 = vec4(spin, age);
}
