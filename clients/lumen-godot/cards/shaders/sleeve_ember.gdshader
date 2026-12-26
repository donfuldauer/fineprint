// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode cull_back;
#include "back.gdshaderinc"

vec3 trim_color() { return vec3(0.34, 0.15, 0.07); }
void sleeve(vec2 p, vec2 slope, vec3 vw, View view, inout Surface made) {
	BEGIN(p)
	float t = card_time, d = mark(p), m = cover(d);
	vec4 a = noise(p * 0.9 + seed), b = noise(p * 2.7);
	float crack = noise(p * 0.62 + 0.21).b;
	// Leather: pebbled, scorched toward the edges.
	vec3 n = normalize(vec3((a.g - noise(p * 0.9 + seed + vec2(0.004, 0.0)).g) * 6.0 + (b.g - 0.5) * 0.3, (a.g - noise(p * 0.9 + seed + vec2(0.0, 0.004)).g) * 6.0 + (b.r - 0.5) * 0.3, 1.0));
	float ed = edge(p);
	vec3 hide = mix(vec3(0.045, 0.016, 0.011), vec3(0.13, 0.042, 0.022), a.r) * (0.55 + 0.7 * b.g);
	hide *= mix(0.35, 1.0, smoothstep(0.0, 0.22, ed)) * (1.0 + 0.5 * exp(-length(p) * 4.0));
	hide += vec3(0.5, 0.26, 0.14) * pow(studio(world(n), vw), 2.0) * 0.045;
	float heat = 0.45 + 0.55 * noise(p * 0.35 - vec2(0.0, t * 0.03)).r;
	heat = smoothstep(0.42, 0.95, heat + 0.12 * sin(t * 1.3 + p.y * 5.0));
	made.albedo = hide * (1.0 - 0.75 * smoothstep(0.32, 0.08, crack));
	made.glow = (vec3(1.0, 0.2, 0.03) * smoothstep(0.13, 0.0, crack) * 1.9 + vec3(0.6, 0.07, 0.0) * smoothstep(0.55, 0.0, crack) * 0.3) * heat * smoothstep(0.05, 0.12, ed);
	// Branded emblem, still hot.
	float temp = 0.62 + 0.38 * noise(p * 0.7 + vec2(0.0, -t * 0.05)).r + 0.12 * sin(t * 1.7);
	made.albedo = mix(made.albedo, vec3(0.05, 0.015, 0.005), smoothstep(0.02, 0.0, d) * 0.8);
	made.glow += vec3(1.0, 0.24, 0.04) * exp(-max(d, 0.0) * 60.0) * 0.3 * temp;
	made.glow = mix(made.glow, mix(vec3(1.0, 0.16, 0.015), vec3(1.0, 0.5, 0.1), smoothstep(0.55, 1.05, temp)) * 1.5 * temp, m);
	// Rising embers at three depths.
	for (int i = 0; i < 3; i++) {
		float f = float(i), scale = 5.0 + f * 3.5;
		vec2 q = (p + slope * (0.03 + 0.03 * f)) * scale + vec2(sin(t * 0.6 + p.y * 4.0 + f) * 0.3, -t * (0.5 + 0.32 * f));
		vec2 id = floor(q);
		float h = hash(id + f * 17.0);
		vec2 c = fract(q) - 0.5 - vec2(h - 0.5, fract(h * 7.3) - 0.5) * 0.7;
		float on = step(0.64, fract(h * 13.7)), blink = 0.6 + 0.4 * sin(t * 7.0 + h * 40.0);
		made.glow += mix(vec3(1.0, 0.3, 0.05), vec3(1.0, 0.75, 0.3), h) * on * blink * (smoothstep(0.075, 0.0, length(c)) * 3.4 + exp(-length(c) * 9.0) * 0.25);
	}
	made.normal = n;
}
#include "back_main.gdshaderinc"
