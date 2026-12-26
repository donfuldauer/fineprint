// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled;
// Everything that flies: glowing and solid sprites in one shader. The mesh is a quad of 2 x 2.
// INSTANCE_CUSTOM: roll, stretch, seed.
global uniform float place_time;
global uniform vec3 place_key;
uniform int kind : hint_enum("Glow", "Petal", "Leaf", "Smoke", "Spark", "Drop", "Chip", "Flame", "Halo", "Bat", "Bird", "Ring") = 0;
instance uniform vec4 tint = vec4(1.0); // Linear, may exceed 1.
instance uniform float seed_offset = 0.0;
varying vec2 at;
varying vec4 color;
varying float lit;
varying float seed;

float n1(vec2 p) { return fract(52.9829189 * fract(dot(floor(p), vec2(0.06711056, 0.00583715)))); }
float n2(vec2 p) {
	vec2 f = fract(p);
	f = f * f * (3.0 - 2.0 * f);
	return mix(mix(n1(p), n1(p + vec2(1.0, 0.0)), f.x), mix(n1(p + vec2(0.0, 1.0)), n1(p + 1.0), f.x), f.y);
}

void vertex() {
	at = VERTEX.xy;
	color = COLOR * tint;
	seed = fract(INSTANCE_CUSTOM.z + seed_offset);
	lit = 1.0;
	if (kind == 1 || kind == 2 || kind == 6) {
		// A gentle curl keeps petals from reading as cards.
		VERTEX.z += (at.x * at.x + at.y * at.y * 0.6) * 0.32;
		vec3 n = normalize(mat3(MODEL_MATRIX) * normalize(vec3(-at.x * 0.5, -at.y * 0.3, 1.0)));
		lit = 0.42 + 0.85 * abs(dot(n, place_key)) + 0.25 * max(n.y, 0.0);
	} else {
		float size = length(MODEL_MATRIX[0].xyz), s = sin(INSTANCE_CUSTOM.x), c = cos(INSTANCE_CUSTOM.x);
		if (kind == 4) VERTEX.xy *= vec2(0.14, INSTANCE_CUSTOM.y);
		else VERTEX.y *= length(MODEL_MATRIX[1].xyz) / max(size, 1e-6);
		MODELVIEW_MATRIX = mat4(vec4(c * size, s * size, 0.0, 0.0), vec4(-s * size, c * size, 0.0, 0.0), vec4(0.0, 0.0, size, 0.0), VIEW_MATRIX * vec4(MODEL_MATRIX[3].xyz, 1.0));
	}
}

void fragment() {
	vec2 q = at;
	float r = length(q), a = 0.0, add = 0.0, y = q.y * 0.5 + 0.5;
	vec3 c = color.rgb;
	if (kind == 0) {
		a = pow(max(0.0, 1.0 - r), 2.2) + smoothstep(0.3, 0.05, r);
		add = 1.0;
	} else if (kind == 1) {
		// Heart-shaped with a darker claw and soft veins.
		float w = 0.72 * pow(max(sin(PI * pow(y, 0.72)), 0.0), 0.6), notch = smoothstep(0.16, 0.0, abs(q.x)) * 0.12;
		a = smoothstep(0.0, 0.06, w - abs(q.x)) * smoothstep(1.0, 0.95, y + notch);
		c *= mix(0.45, 1.15, y) * (0.88 + 0.12 * cos(q.x * 22.0 / (0.3 + y))) * lit;
	} else if (kind == 2) {
		float w = 0.42 * pow(max(sin(PI * pow(y, 0.8)), 0.0), 0.8);
		a = smoothstep(0.0, 0.05, w - abs(q.x));
		c *= (0.7 + 0.5 * smoothstep(0.0, 0.05, abs(q.x))) * mix(0.7, 1.2, y) * lit;
	} else if (kind == 3) {
		float n = n2(q * 2.2 + seed * 40.0 + place_time * 0.25) * 0.6 + n2(q * 5.0 - seed * 17.0) * 0.4;
		a = smoothstep(1.0, 0.1, r + (n - 0.5) * 0.9) * 0.55;
		c *= 0.7 + 0.5 * n;
	} else if (kind == 4) {
		a = smoothstep(1.0, 0.0, abs(q.x)) * smoothstep(1.0, 0.0, abs(q.y));
		a *= a;
		add = 1.0;
	} else if (kind == 5) {
		a = smoothstep(1.0, 0.75, r) * (0.25 + 0.75 * smoothstep(0.35, 1.0, r)) + 1.6 * smoothstep(0.35, 0.1, length(q - vec2(-0.3, 0.35)));
		add = 0.4;
		a = min(a, 1.0);
	} else if (kind == 6) {
		float e = max(abs(q.x + q.y * 0.35), abs(q.y - q.x * 0.2));
		a = smoothstep(0.78, 0.7, e + 0.2 * n1(vec2(atan(q.y, q.x) * 3.0 + 9.0, seed * 99.0)));
		c *= lit * (0.8 + 0.4 * step(0.0, q.x + q.y));
	} else if (kind == 7) {
		// Candle flame: blue root, white heart, orange tip, licking upward.
		float lean = (n2(vec2(place_time * 2.3 + seed * 50.0, y * 1.6 - place_time * 1.7)) - 0.5) * 0.55 * y * y;
		float x = q.x - lean, tall = 0.80 + 0.13 * n2(vec2(place_time * 5.0 + seed * 90.0, 1.0));
		float k = y / tall, w = 0.40 * pow(max(k, 0.0), 0.45) * pow(max(1.0 - k, 0.0), 0.72) * 1.7;
		float d = w - abs(x), body = smoothstep(0.0, 0.16, d), heart = smoothstep(0.05, 0.30, d) * smoothstep(0.02, 0.3, k);
		c = mix(vec3(1.0, 0.30, 0.05), vec3(1.0, 0.82, 0.42), heart) * color.rgb * (1.0 + 1.6 * heart);
		c = mix(vec3(0.12, 0.25, 1.0) * color.b * 2.0, c, smoothstep(0.0, 0.26, k));
		a = body * smoothstep(0.0, 0.06, k);
		add = 1.0;
	} else if (kind == 8) {
		a = max(exp(-r * r * 5.5) - 0.004, 0.0) * smoothstep(1.0, 0.7, r);
		add = 1.0;
	} else if (kind == 9) {
		// Scalloped wings that flap.
		float f = 0.55 + 0.45 * sin(place_time * 13.0 + seed * 40.0), x = abs(q.x) / mix(0.45, 1.0, f), v = q.y + x * x * (0.45 - f * 0.9) * 0.8;
		float top = 0.24 * (1.0 - x) + 0.08 * smoothstep(0.35, 0.5, x), low = -0.02 - 0.24 * (1.0 - x) - 0.10 * abs(sin(x * 9.5));
		a = max(smoothstep(0.0, 0.05, min(top - v, v - low)) * step(x, 1.0), smoothstep(0.03, 0.0, length(q * vec2(1.6, 0.8)) - 0.13));
	} else if (kind == 10) {
		float f = sin(place_time * 9.0 + seed * 40.0), x = abs(q.x), v = q.y - x * f * 0.5 + x * x * (0.35 + 0.3 * f);
		a = smoothstep(0.0, 0.04, 0.17 * pow(max(1.0 - x, 0.0), 0.7) - abs(v - 0.02));
		a = max(a, smoothstep(0.02, 0.0, length(q * vec2(1.5, 0.5) + vec2(0.0, 0.05)) - 0.12));
		c *= 0.7 + 0.8 * smoothstep(0.2, 0.9, x);
	} else {
		a = smoothstep(0.13, 0.0, abs(r - 0.86));
		a *= a;
		add = 1.0;
	}
	a *= color.a;
	if (a < 0.003) discard;
	ALBEDO = c * a;
	ALPHA = a * (1.0 - add);
}
