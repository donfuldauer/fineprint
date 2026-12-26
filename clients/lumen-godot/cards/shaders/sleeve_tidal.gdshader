// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode cull_back;
#include "back.gdshaderinc"

vec3 trim_color() { return vec3(0.42, 0.78, 0.8); }
float caustic(vec2 p, float t) {
	vec2 q = p * 7.4 - 250.0, i = q;
	float c = 1.0;
	for (int n = 0; n < 4; n++) {
		float u = t * (1.0 - 3.5 / float(n + 1));
		i = q + vec2(cos(u - i.x) + sin(u + i.y), sin(u - i.y) + cos(u + i.x));
		c += 1.0 / length(vec2(q.x / (sin(i.x + u) / 0.005), q.y / (cos(i.y + u) / 0.005)));
	}
	c = 1.17 - pow(c / 4.0, 1.4);
	return pow(abs(c), 7.0);
}
void sleeve(vec2 p, vec2 slope, vec3 vw, View view, inout Surface made) {
	BEGIN(p)
	float t = card_time * 0.32, d = mark(p), m = cover(d), ed = edge(p);
	vec2 w = p + slope * 0.05 + (vec2(noise(p * 0.4 + t * 0.04).r, noise(p * 0.4 + 0.5 - t * 0.03).r) - 0.5) * 0.12;
	float c = clamp(caustic(w, t), 0.0, 1.6), c2 = clamp(caustic(w * 0.62 + 1.7, t * 0.8), 0.0, 1.4);
	float deep = smoothstep(-0.75, 0.75, p.y);
	vec3 sea = mix(vec3(0.002, 0.02, 0.05), vec3(0.008, 0.19, 0.25), deep);
	sea += vec3(0.1, 0.42, 0.4) * c2 * 0.26 * (0.35 + deep);
	// Shafts from the surface.
	float shaft = noise(vec2(p.x * 0.55 + p.y * 0.18 + t * 0.03, 0.31)).r;
	sea += vec3(0.1, 0.36, 0.38) * smoothstep(0.5, 0.9, shaft) * deep * 0.5;
	made.albedo = sea * mix(0.4, 1.0, smoothstep(0.0, 0.2, ed));
	made.glow = vec3(0.4, 1.0, 0.9) * pow(c, 1.5) * (0.12 + 0.36 * deep);
	for (int i = 0; i < 2; i++) {
		float f = float(i), s = 6.0 + f * 5.0;
		vec2 q = (p + slope * (0.04 + 0.04 * f)) * s + vec2(sin(card_time * 0.8 + p.y * 9.0) * 0.15, -card_time * (0.42 + 0.2 * f)), id = floor(q);
		float h = hash(id + f * 9.0);
		float b = length(fract(q) - 0.5 - (vec2(h, fract(h * 9.1)) - 0.5) * 0.6), rr = 0.05 + 0.09 * fract(h * 5.7);
		float on = step(0.72, fract(h * 17.3));
		made.glow += vec3(0.6, 1.0, 1.0) * on * (smoothstep(0.03, 0.0, abs(b - rr)) * 0.4 + smoothstep(0.03, 0.0, length(fract(q) - 0.5 - (vec2(h, fract(h * 9.1)) - 0.5) * 0.6 - rr * 0.4)) * 0.9);
	}
	vec3 n = mark_normal(p, 1.6);
	float gleam = studio(world(n), vw);
	vec3 pearl = mix(vec3(0.86, 0.92, 0.9), rainbow(slope.x * 0.6 + p.y * 0.8 + p.x * 0.5 + 0.35), 0.22);
	made.albedo *= 1.0 - 0.72 * smoothstep(0.024, 0.0, d);
	made.glow *= smoothstep(-0.002, 0.02, d);
	made.albedo = mix(made.albedo, pearl * (0.1 + 0.75 * gleam) + 0.1 * c, m);
	made.rough = 0.25;
	made.normal = n;
}
#include "back_main.gdshaderinc"
