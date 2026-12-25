// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type particles;
render_mode disable_velocity;
// One kind of emission of a companion: a burst (explosiveness 1) or a steady trickle. Directions are
// those of the node. Lengths are in units, colors linear and above 1 where they glow.
uniform int kind : hint_enum("Glow", "Star", "Puff", "Petal", "Heart", "Bang", "Query", "Note", "Drop", "Spiral") = 0;
uniform int other_kind : hint_enum("Glow", "Star", "Puff", "Petal", "Heart", "Bang", "Query", "Note", "Drop", "Spiral") = 0;
uniform float other_share : hint_range(0.0, 1.0) = 0.0; // How many are of the other kind.
uniform vec2 size = vec2(0.05, 0.05); // Smallest and largest diameter.
uniform vec2 other_size = vec2(0.05, 0.05);
uniform vec2 life = vec2(1.0, 1.0);
uniform vec3 color = vec3(1.0);
uniform vec3 other_color = vec3(1.0);
uniform float other_color_share : hint_range(0.0, 1.0) = 0.0;
group_uniforms place;
uniform vec3 offset = vec3(0.0);
uniform vec3 box = vec3(0.0); // Scatter, full width.
uniform vec2 ring = vec2(0.0); // Radii along x and z.
uniform int around = 0; // Particles in a full ring, evenly spread. 0 is random.
uniform bool mirrored = false; // Half of them on the other side.
group_uniforms motion;
uniform vec3 velocity = vec3(0.0);
uniform vec3 velocity_box = vec3(0.0); // Scatter, full width.
uniform vec2 outward = vec2(0.0); // Speed away from the middle of the ring.
uniform float circling = 0.0;
uniform float lift = 0.0; // Per second squared, negative falls.
uniform float drag = 0.0;
uniform vec2 spin = vec2(0.0);
uniform float sway = 0.0;
uniform float floor_height = 0.03;
group_uniforms;

uint next_bits(inout uint state) {
	state = state * 747796405u + 2891336453u;
	uint word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
	return (word >> 22u) ^ word;
}
float rand(inout uint state) { return float(next_bits(state) >> 8u) / 16777216.0; }
vec3 rand3(inout uint state) { return vec3(rand(state), rand(state), rand(state)); }
float between(inout uint state, vec2 range) { return mix(range.x, range.y, rand(state)); }

void start() {
	uint state = NUMBER * 1973u + INDEX * 9277u + RANDOM_SEED;
	next_bits(state);
	if (rand(state) > AMOUNT_RATIO) ACTIVE = false;
	float a = around > 0 ? (float(INDEX) / float(around)) * TAU + rand(state) : rand(state) * TAU;
	vec3 out_dir = vec3(cos(a), 0.0, sin(a));
	vec3 at = offset + out_dir * vec3(ring.x, 0.0, ring.y) + (rand3(state) - 0.5) * box;
	vec3 v = velocity + (rand3(state) - 0.5) * velocity_box + out_dir * between(state, outward) + vec3(-out_dir.z, 0.0, out_dir.x) * circling;
	if (mirrored && rand(state) < 0.5) { at.x = -at.x; v.x = -v.x; }
	bool other = rand(state) < other_share;
	USERDATA1 = vec4((EMISSION_TRANSFORM * vec4(at, 1.0)).xyz, 0.0);
	VELOCITY = mat3(EMISSION_TRANSFORM) * v;
	USERDATA2 = vec4(between(state, other ? other_size : size), between(state, life), rand(state), between(state, spin));
	COLOR = vec4(rand(state) < other_color_share ? other_color : color, 0.0);
	CUSTOM = vec4(0.0, float(other ? other_kind : kind), 0.0, 0.0);
	TRANSFORM = mat4(vec4(0.0), vec4(0.0), vec4(0.0), vec4(USERDATA1.xyz, 1.0));
}

void process() {
	float age = USERDATA1.w + DELTA, seed = USERDATA2.z, k = age / USERDATA2.y, now = USERDATA2.x, what = CUSTOM.y;
	vec3 at = USERDATA1.xyz;
	if (k >= 1.0) ACTIVE = false;
	VELOCITY *= exp(-drag * DELTA);
	VELOCITY.y += lift * DELTA;
	at += VELOCITY * DELTA;
	if (at.y < floor_height) { at.y = floor_height; VELOCITY.y *= -0.3; }
	USERDATA1 = vec4(at, age);
	if (what > 3.5 && what != 8.0) {
		// A sign pops in with an overshoot and holds still.
		float q = min(1.0, age / 0.28) - 1.0;
		now *= max(0.0, 1.0 + 3.2 * q * q * q + 2.2 * q * q);
		COLOR.a = min(1.0, (1.0 - k) * 5.0);
		CUSTOM.x = sin(age * 7.0) * 0.12;
	} else {
		COLOR.a = min(1.0, k * 8.0) * clamp((1.0 - k) * 2.2, 0.0, 1.0);
		now *= what == 2.0 ? 0.5 + k * 1.4 : (what == 3.0 ? 1.0 : 1.0 - k * 0.55);
		CUSTOM.x = USERDATA2.w > 0.0 ? seed * TAU + age * USERDATA2.w : 0.0;
	}
	at += vec3(1.0, 0.0, 0.6) * sway * sin(age * 3.0 + seed * 40.0);
	now *= 0.5;
	TRANSFORM = mat4(vec4(now, 0.0, 0.0, 0.0), vec4(0.0, now, 0.0, 0.0), vec4(0.0, 0.0, now, 0.0), vec4(at, 1.0));
}
