// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// One spray of particles. Everything is chosen at birth, the path is a closed formula of the age.
// The sprite shaders read the packed result: COLOR, CUSTOM = (age 0..1, seed, size, cell + 64 * mode),
// TRANSFORM = (velocity), (age, at rest, stretch), (spin), (position).
shader_type particles;
render_mode disable_force, disable_velocity;

group_uniforms sprite;
/// One of up to four pictures of textures/atlas.png, chosen at birth.
uniform int sprite_a : hint_enum("None", "Glow", "Ember", "Streak", "Glint", "Ring", "Bubble", "Drop", "Flake", "Smoke 0", "Smoke 1", "Smoke 2", "Smoke 3", "Petal", "Petal 2", "Leaf", "Leaf 2", "Feather", "Shard 0", "Shard 1", "Shard 2", "Chip 0", "Chip 1", "Coin", "Paper", "Moth", "Bat", "Thorn", "Ash", "Wisp 0", "Wisp 1", "Star", "Square", "Any rune") = 1;
uniform int sprite_b : hint_enum("None", "Glow", "Ember", "Streak", "Glint", "Ring", "Bubble", "Drop", "Flake", "Smoke 0", "Smoke 1", "Smoke 2", "Smoke 3", "Petal", "Petal 2", "Leaf", "Leaf 2", "Feather", "Shard 0", "Shard 1", "Shard 2", "Chip 0", "Chip 1", "Coin", "Paper", "Moth", "Bat", "Thorn", "Ash", "Wisp 0", "Wisp 1", "Star", "Square", "Any rune") = 0;
uniform int sprite_c : hint_enum("None", "Glow", "Ember", "Streak", "Glint", "Ring", "Bubble", "Drop", "Flake", "Smoke 0", "Smoke 1", "Smoke 2", "Smoke 3", "Petal", "Petal 2", "Leaf", "Leaf 2", "Feather", "Shard 0", "Shard 1", "Shard 2", "Chip 0", "Chip 1", "Coin", "Paper", "Moth", "Bat", "Thorn", "Ash", "Wisp 0", "Wisp 1", "Star", "Square", "Any rune") = 0;
uniform int sprite_d : hint_enum("None", "Glow", "Ember", "Streak", "Glint", "Ring", "Bubble", "Drop", "Flake", "Smoke 0", "Smoke 1", "Smoke 2", "Smoke 3", "Petal", "Petal 2", "Leaf", "Leaf 2", "Feather", "Shard 0", "Shard 1", "Shard 2", "Chip 0", "Chip 1", "Coin", "Paper", "Moth", "Bat", "Thorn", "Ash", "Wisp 0", "Wisp 1", "Star", "Square", "Any rune") = 0;
uniform int mode : hint_enum("Face", "Streak", "Flat", "Tumble", "Flap") = 0;
uniform vec3 color_a : source_color = vec3(1.0);
uniform vec3 color_b : source_color = vec3(1.0);
/// More than zero: each particle keeps one of these instead.
uniform int palette_size : hint_range(0, 6) = 0;
uniform vec3 palette[6] : source_color;
uniform float alpha : hint_range(0.0, 1.0) = 1.0;
/// Glowing sprites flicker. Set it together with the draw pass (light or matter).
uniform bool glows = true;
uniform vec2 size = vec2(0.05, 0.1);
/// Final size as a factor.
uniform float grow = 1.0;
/// Seconds of travel that a streak is long.
uniform float stretch = 0.05;
/// Turn, tumble or wing beat, radians per second.
uniform float spin = 0.0;
uniform float fade_in = 0.04;

group_uniforms birth;
uniform vec2 life = vec2(0.5, 1.0);
uniform vec2 delay = vec2(0.0);
uniform vec3 half_extents = vec3(0.0);
/// Flat disc around the emitter.
uniform float radius = 0.0;
/// Hole in the disc, 0..1. 1 is only the rim.
uniform float inner : hint_range(0.0, 1.0) = 0.0;
/// 0.5 fills the disc evenly, more favors the middle.
uniform float bias = 0.5;
/// Delays birth as if a ring ran out to wave.x units in wave.y seconds.
uniform vec2 wave = vec2(0.0);
/// More than zero: particles are shared out among these offsets, w is a delay.
uniform int spot_count : hint_range(0, 64) = 0;
uniform vec4 spots[64];

group_uniforms motion;
uniform vec3 direction = vec3(0.0, 1.0, 0.0);
/// 0 a needle, 1 a wide cone, 3 nearly a sphere.
uniform float cone = 0.5;
uniform vec2 speed = vec2(0.0);
/// Speed away from the emitter along the table.
uniform vec2 outward = vec2(0.0);
/// Sideways speed around the emitter.
uniform float around = 0.0;
uniform vec2 rise = vec2(0.0);
uniform float drag = 0.0;
uniform float gravity = 0.0;
uniform float turbulence = 0.0;
uniform int floor_mode : hint_enum("Pass", "Bounce", "Rest") = 0;

group_uniforms destination;
/// Offset from the emitter that is reached at the end of life. Pull 0 is none, more leaves later.
uniform vec3 to = vec3(0.0);
uniform float pull = 0.0;
uniform float swirl = 0.0;

group_uniforms scale;
uniform float reach = 1.0;
uniform float push = 1.0;
uniform float spread = 1.0;

const float FLOOR_HEIGHT = 0.035;

float hash1(float n) { return fract(sin(n * 127.1) * 43758.5453); }
float next(inout uint state) {
	state = state * 747796405u + 2891336453u;
	uint word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
	return float((word >> 22u) ^ word) / 4294967296.0;
}
float between(inout uint state, vec2 range) { return mix(range.x, range.y, next(state)); }

vec3 path(float t, vec3 origin, vec3 velocity, float lifetime, float seed, vec3 goal) {
	float e = drag > 0.01 ? (1.0 - exp(-drag * t)) / drag : t;
	float f = drag > 0.01 ? (t - e) / drag : 0.5 * t * t;
	vec3 p = origin + velocity * e;
	p.y -= gravity * f;
	float w = seed * TAU;
	vec3 sway = vec3(sin(t * 2.3 + w) + 0.5 * sin(t * 5.1 + w * 3.0), 0.6 * sin(t * 2.9 + w * 2.0), cos(t * 1.9 + w * 1.7) + 0.5 * sin(t * 4.3 + w));
	p += sway * turbulence * min(t, 1.0);
	if (pull > 0.0) {
		float k = pow(clamp(t / lifetime, 0.0, 1.0), pull), a = swirl * k * (0.7 + 0.6 * hash1(seed));
		vec3 o = p - goal;
		o.xz = mat2(vec2(cos(a), sin(a)), vec2(-sin(a), cos(a))) * o.xz;
		p = goal + o * (1.0 - k);
	}
	if (floor_mode > 0 && p.y < FLOOR_HEIGHT)
		p.y = floor_mode > 1 ? FLOOR_HEIGHT + 0.01 * seed : FLOOR_HEIGHT + abs(p.y - FLOOR_HEIGHT) * 0.32 * exp(-t * 0.6);
	return p;
}

void start() {
	uint state = NUMBER * 1664525u + INDEX * 22695477u + RANDOM_SEED;
	next(state);
	float turn = acos(1.0 - 2.0 * next(state)), a = next(state) * TAU;
	vec3 ball = vec3(cos(a) * sin(turn), cos(turn), sin(a) * sin(turn));
	vec3 velocity = normalize(direction + ball * cone * spread + vec3(0.0, 1e-5, 0.0)) * between(state, speed) * push;
	float angle = next(state) * TAU, wait = between(state, delay);
	vec3 away = vec3(cos(angle), 0.0, sin(angle)), p = vec3(0.0);
	if (radius > 0.0) {
		float r = radius * reach * (inner >= 1.0 ? between(state, vec2(0.96, 1.04)) : mix(inner, 1.0, pow(next(state), bias)));
		p += away * r;
		if (wave.x > 0.0) wait += 0.05 - log2(max(1.0 - r / wave.x, 0.001)) / 10.0 * wave.y;
	}
	p += (vec3(next(state), next(state), next(state)) * 2.0 - 1.0) * half_extents;
	if (spot_count > 0) {
		vec4 spot = spots[int(INDEX) % spot_count];
		p += spot.xyz;
		wait += spot.w;
	}
	velocity += away * between(state, outward) + vec3(-away.z, 0.0, away.x) * around;
	velocity.y += between(state, rise);

	int choices[4] = { sprite_a, sprite_b, sprite_c, sprite_d };
	int count = sprite_b == 0 ? 1 : sprite_c == 0 ? 2 : sprite_d == 0 ? 3 : 4;
	int cell = choices[min(int(next(state) * float(count)), count - 1)] - 1;
	if (cell > 31) cell = 32 + int(next(state) * 5.99);
	float tint = glows ? mix(0.75, 1.2, next(state)) : mix(0.8, 1.15, next(state));
	USERDATA1 = vec4((EMISSION_TRANSFORM * vec4(p, 1.0)).xyz, wait);
	USERDATA2 = vec4(mat3(EMISSION_TRANSFORM) * velocity, between(state, life));
	USERDATA3 = vec4(EMISSION_TRANSFORM[3].xyz + to, tint);
	USERDATA4 = vec4(0.0, between(state, size), next(state), float(cell + mode * 64) + next(state) * 0.99);
}

void process() {
	USERDATA4.x += DELTA;
	float age = USERDATA4.x - USERDATA1.w, lifetime = USERDATA2.w, seed = USERDATA4.z;
	if (age >= lifetime) ACTIVE = false;
	if (age < 0.0 || age >= lifetime) {
		TRANSFORM = mat4(vec4(0.0), vec4(0.0), vec4(0.0), vec4(USERDATA1.xyz, 1.0));
		COLOR = vec4(0.0);
		CUSTOM = vec4(0.0);
	} else {
		vec3 origin = USERDATA1.xyz, velocity = USERDATA2.xyz, goal = USERDATA3.xyz;
		vec3 p = path(age, origin, velocity, lifetime, seed, goal);
		vec3 v = (path(age + 0.008, origin, velocity, lifetime, seed, goal) - path(max(age - 0.008, 0.0), origin, velocity, lifetime, seed, goal)) * 62.5;
		float k = age / lifetime, resting = floor_mode > 1 && p.y < 0.05 ? 1.0 : 0.0;
		TRANSFORM = mat4(vec4(v, 0.0), vec4(age, resting, stretch, 0.0), vec4(spin, 0.0, 0.0, 0.0), vec4(p, 1.0));
		vec3 color = mix(color_a, color_b, smoothstep(0.05, 0.85, k));
		if (palette_size > 0) color = palette[int(fract(USERDATA4.w) * float(palette_size))];
		float flicker = glows ? 0.75 + 0.35 * sin(age * (14.0 + seed * 17.0) + seed * 60.0) : 1.0;
		COLOR = vec4(color * USERDATA3.w * flicker, alpha * smoothstep(0.0, max(fade_in, 0.001), k) * (1.0 - smoothstep(0.55, 1.0, k)));
		CUSTOM = vec4(k, seed, USERDATA4.y * mix(1.0, grow, 1.0 - (1.0 - k) * (1.0 - k)), floor(USERDATA4.w));
	}
}
