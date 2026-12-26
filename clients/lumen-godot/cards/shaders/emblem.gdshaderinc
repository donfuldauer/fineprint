// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.


// The Lumen emblem and an inlaid border as one signed distance. Every sleeve wears it.
float mark(vec2 p) {
	float r = length(p), tall = smoothstep(0.55, 0.68, half_size.y);
	float d = min(abs(r - 0.205) - 0.0075, abs(r - 0.181) - 0.002);
	vec2 a = abs(p);
	float s = sqrt(a.x + 1e-5) + sqrt(a.y + 1e-5);
	float star = (s * s - 0.172) * 0.42;
	vec2 b = abs(vec2(p.x + p.y, p.x - p.y)) * 0.70710678;
	s = sqrt(b.x + 1e-5) + sqrt(b.y + 1e-5);
	star = min(star, (s * s - 0.118) * 0.42);
	d = min(d, max(star, 0.036 - r));
	d = min(d, r - 0.02);
	float w = atan(p.y, p.x) / 0.7853982;
	float k = (fract(w + 0.5) - 0.5) * 0.7853982 * r;
	d = min(d, length(vec2(k, r - 0.232)) - 0.0065);
	float ed = edge(p);
	d = min(d, min(abs(ed - 0.05) - 0.0036, abs(ed - 0.064) - 0.0013));
	vec2 c = abs(p) - (half_size - 0.098);
	d = min(d, (abs(c.x) + abs(c.y) - 0.026) * 0.7071);
	d = min(d, abs((abs(c.x) + abs(c.y) - 0.038) * 0.7071) - 0.0014);
	vec2 f = vec2(a.x, abs(a.y - 0.39));
	d = min(d, mix(1.0, max((f.x * 7.0 + f.y - 0.125) * 0.14, f.y - 0.125), tall));
	d = min(d, mix(1.0, length(vec2(a.x - 0.036, a.y - 0.39)) - 0.006, tall));
	vec2 g = vec2(abs(a.x - 0.325), a.y);
	d = min(d, max((g.y * 7.0 + g.x - 0.07) * 0.14, g.x - 0.07));
	return d;
}
#define cover(d) smoothstep(pixel * 0.8, -pixel * 0.8, d)
float raise(vec2 p) { return smoothstep(0.0065, -0.0065, mark(p)); }
vec3 mark_normal(vec2 p, float k) {
	float o = raise(p);
	return normalize(vec3((o - raise(p + vec2(0.0022, 0.0))) * k, (o - raise(p + vec2(0.0, 0.0022))) * k, 1.0));
}
// Size of a screen pixel on the card, and the noise level that goes with it.
#define BEGIN(p) float pixel = max(length(dFdx(p)), length(dFdy(p))), fine = max(log2(pixel * 380.0), 0.0);
float hash(vec2 p) { return fract(sin(dot(p, vec2(12.9898, 78.233))) * 43758.5453); }
