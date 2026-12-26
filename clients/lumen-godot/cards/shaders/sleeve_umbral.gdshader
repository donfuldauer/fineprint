// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode cull_back;
#include "back.gdshaderinc"

vec3 trim_color() { return vec3(0.42, 0.36, 0.56); }
float side(vec2 p, vec2 a, vec2 b) { vec2 e = normalize(b - a), q = p - a; return q.x * e.y - q.y * e.x; }
float convex(vec2 p, vec2 a, vec2 b, vec2 c, vec2 d) { return max(max(side(p, a, b), side(p, b, c)), max(side(p, c, d), side(p, d, a))); }
float moth(vec2 p, float size, float beat, out float dust) {
	p /= size;
	float body = length(p * vec2(4.5, 1.25)) - 0.36;
	p.x = abs(p.x) / (0.35 + 0.65 * abs(beat));
	// Fore wing with a swept tip, then a rounder hind wing.
	float upper = convex(p, vec2(0.02, 0.1), vec2(0.1, -0.03), vec2(0.8, 0.06), vec2(0.93, 0.5)) - 0.055 - 0.018 * sin(p.y * 34.0) * step(0.6, p.x);
	float lower = convex(p, vec2(0.06, 0.0), vec2(0.2, -0.56), vec2(0.46, -0.52), vec2(0.62, -0.12)) - 0.075 - 0.02 * sin(p.x * 26.0) * step(p.y, -0.3);
	float antenna = abs(p.x - 0.05 - 0.9 * (p.y - 0.3) * (p.y - 0.3) * 1.6) - 0.012 + max(0.0, abs(p.y - 0.46) - 0.18);
	float eye = abs(length((p - vec2(0.66, 0.24)) * vec2(1.0, 1.15)) - 0.075) - 0.022;
	float eye2 = length(p - vec2(0.4, -0.34)) - 0.06;
	dust = smoothstep(0.03, -0.01, eye) + 0.6 * smoothstep(0.04, -0.02, eye2) + 0.22 * smoothstep(0.03, 0.0, abs(min(upper, lower) + 0.06));
	body = min(body, antenna);
	return min(min(upper, lower), body) * size;
}
void sleeve(vec2 p, vec2 slope, vec3 vw, View view, inout Surface made) {
	BEGIN(p)
	float t = card_time, d = mark(p), m = cover(d), ed = edge(p);
	vec2 w = p + slope * 0.06;
	float a = noise(w * 0.4 + vec2(t * 0.011, -t * 0.007)).r;
	vec2 warp = vec2(a, noise(w * 0.4 + 0.37 - vec2(t * 0.008, 0.0)).r) - 0.5;
	float s = noise(w * 0.55 + warp * 0.5 + vec2(-t * 0.012, t * 0.016)).r, s2 = noise(w * 1.1 - warp * 0.6 - vec2(0.0, t * 0.02)).r;
	float veil = smoothstep(0.3, 0.85, s * 0.7 + s2 * 0.35);
	vec3 night = mix(vec3(0.008, 0.005, 0.02), vec3(0.115, 0.058, 0.24), veil);
	float moon = exp(-length(p) * 3.6);
	night += vec3(0.2, 0.19, 0.42) * moon * (0.35 + 0.9 * veil);
	night *= mix(0.3, 1.0, smoothstep(0.0, 0.3, ed));
	made.albedo = night;
	made.glow = vec3(0.23, 0.14, 0.5) * moon * veil * 0.55;
	vec3 n = mark_normal(p, 1.4);
	float gleam = studio(world(n), vw);
	made.albedo *= 1.0 - 0.7 * smoothstep(0.02, 0.0, d);
	made.albedo = mix(made.albedo, vec3(0.5, 0.47, 0.7) * (0.08 + 0.8 * gleam), m);
	made.glow *= 1.0 - m;
	for (int i = 0; i < 4; i++) {
		float f = float(i), u = t * (0.13 + 0.025 * f) + f * 1.9 + seed * 3.0;
		vec2 c = vec2(sin(u * 1.3 + f) * 0.33, cos(u + f * 2.1) * (half_size.y - 0.2)) + slope * (0.05 + 0.03 * f);
		float ang = 0.5 * sin(u * 2.0) + f, dust, beat = sin(t * (7.0 + f) + f * 2.0) * 0.5 + 0.5;
		float size = 0.1 + 0.045 * fract(f * 0.61);
		float k = moth(turn(ang) * (p - c), size, beat, dust);
		float shadow = moth(turn(ang) * (p - c + vec2(-0.014, 0.022)), size, beat, dust);
		made.albedo *= 1.0 - 0.6 * smoothstep(0.02, -0.01, shadow);
		moth(turn(ang) * (p - c), size, beat, dust);
		float on = cover(k);
		made.albedo = mix(made.albedo, vec3(0.27, 0.22, 0.38) * (0.45 + 0.8 * beat) * (0.75 + 0.5 * noise(p * 3.0).r), on);
		made.glow = mix(made.glow, vec3(0.75, 0.6, 1.3) * dust * 0.8, on);
	}
	made.rough = mix(0.7, 0.35, m);
	made.normal = n;
}
#include "back_main.gdshaderinc"
