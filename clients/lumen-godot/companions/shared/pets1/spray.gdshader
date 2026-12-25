// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// One layer of a companion's sparks, smoke or signs. For a burst use one_shot and explosiveness 1. The
// lifetime of the node is the longest life. Speeds and places are in the frame of the node, lift and
// the ground are in the world.
shader_type particles;
render_mode disable_velocity, keep_data;

/// 0 glow, 1 star, 2 puff, 3 petal, 4 heart, 5 bang, 6 query, 7 note, 8 drop, 9 gearwheel, 10 spiral.
uniform int kind : hint_range(0, 10) = 0;
group_uniforms look;
/// Linear HDR.
uniform vec3 color_a = vec3(1.0);
uniform vec3 color_b = vec3(1.0);
uniform float share_b : hint_range(0.0, 1.0) = 0.0;
uniform vec2 size = vec2(0.1);
uniform vec2 life = vec2(1.0);
group_uniforms start;
/// Half the size of the box in which they start.
uniform vec3 box = vec3(0.0);
uniform vec3 velocity = vec3(0.0);
/// Added at random, plus or minus.
uniform vec3 velocity_spread = vec3(0.0);
/// Every other one starts and flies to the other side. `side` is how far from the middle.
uniform bool mirrored = false;
/// Like mirrored, but at random.
uniform bool either_side = false;
uniform float side = 0.0;
group_uniforms ring;
/// Radians between one particle and the next. 0 puts every particle at a random angle.
uniform float step_angle = 0.0;
uniform float radius = 0.0;
/// Height between one particle and the next.
uniform float climb = 0.0;
uniform vec2 speed_out = vec2(0.0);
uniform float speed_around = 0.0;
group_uniforms flight;
/// Upward pull per second squared, negative falls.
uniform float lift = 0.0;
uniform float drag = 0.0;
uniform float spin = 0.0;
uniform float sway = 0.0;
/// Pops in with an overshoot and holds still.
uniform bool is_sign = false;
group_uniforms spots;
/// Streams start at one of these places, if there are any.
uniform vec3 spots[8];
uniform int spot_count = 0;
/// How many are really born. The amount_ratio of the node would let them come in waves.
uniform float share : hint_range(0.0, 1.0) = 1.0;

uint hash(uint x) {
	x = (x ^ (x >> 16u)) * 0x45d9f3bu;
	x = (x ^ (x >> 16u)) * 0x45d9f3bu;
	return x ^ (x >> 16u);
}
float rand(inout uint state) {
	state = hash(state + 0x9e3779b9u);
	return float(state >> 8u) / 16777216.0;
}
vec3 rand3(inout uint state) { return vec3(rand(state), rand(state), rand(state)) * 2.0 - 1.0; }

void start() {
	uint state = hash(NUMBER * 7919u + INDEX * 31u + 1u) + RANDOM_SEED;
	if (rand(state) >= share) ACTIVE = false;
	float a = rand(state) * TAU;
	vec3 at = rand3(state) * box, v = velocity + rand3(state) * velocity_spread;
	if (step_angle > 0.0) {
		a = float(INDEX) * step_angle;
		at.y += float(INDEX) * climb;
	}
	vec3 outward = vec3(cos(a), 0.0, sin(a));
	at += outward * radius;
	v += outward * mix(speed_out.x, speed_out.y, rand(state)) + vec3(-outward.z, 0.0, outward.x) * speed_around;
	at.x += side;
	if (mirrored && INDEX % 2u == 1u || either_side && rand(state) < 0.5) {
		at.x = -at.x;
		v.x = -v.x;
	}
	if (spot_count > 0) at += spots[int(rand(state) * float(spot_count)) % spot_count];
	TRANSFORM = mat4(1.0);
	USERDATA1 = vec4((EMISSION_TRANSFORM * vec4(at, 1.0)).xyz, 0.0);
	VELOCITY = mat3(EMISSION_TRANSFORM) * v;
	COLOR = vec4(rand(state) < share_b ? color_b : color_a, 0.0);
	USERDATA2 = vec4(mix(life.x, life.y, rand(state)), mix(size.x, size.y, rand(state)), rand(state), 0.0);
}

void process() {
	float age = USERDATA1.w + DELTA, lives = USERDATA2.x, now = USERDATA2.y, seed = USERDATA2.z, k = age / lives, alpha;
	vec3 at = USERDATA1.xyz;
	if (k >= 1.0) ACTIVE = false;
	VELOCITY *= exp(-drag * DELTA);
	VELOCITY.y += lift * DELTA;
	at += VELOCITY * DELTA;
	if (at.y < 0.03) {
		at.y = 0.03;
		VELOCITY.y *= -0.3;
	}
	USERDATA1 = vec4(at, age);
	if (is_sign) {
		float q = min(1.0, age / 0.28) - 1.0;
		now *= max(0.0, 1.0 + 3.2 * q * q * q + 2.2 * q * q);
		alpha = min(1.0, (1.0 - k) * 5.0);
	} else {
		now *= kind == 2 ? 0.5 + k * 1.4 : (kind == 3 ? 1.0 : 1.0 - k * 0.55);
		alpha = min(1.0, k * 8.0) * min(1.0, (1.0 - k) * 2.2);
	}
	TRANSFORM[3].xyz = at + vec3(1.0, 0.0, 0.6) * sway * sin(TIME * 3.0 + seed * 40.0);
	COLOR.a = max(alpha, 0.0);
	CUSTOM = vec4(float(kind), is_sign ? sin(age * 7.0) * 0.12 : (spin != 0.0 ? seed * TAU : 0.0) + age * spin, now, is_sign ? 1.0 : 0.0);
}
