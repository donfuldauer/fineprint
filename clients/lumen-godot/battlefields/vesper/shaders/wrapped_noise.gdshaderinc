// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// The noise of shared/shaders/noise.gdshaderinc, but it repeats, so it also holds for negative places. Plus cells.
#include "../../shared/shaders/noise.gdshaderinc"
vec2 hash2(vec2 p) { return vec2(hash1(p), hash1(p + vec2(127.0, 311.0))); }
float wrapped_noise(vec2 p, float period) {
	vec2 i = floor(p), f = fract(p);
	f = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
	vec2 a = mod(i, period), b = mod(i + 1.0, period);
	return mix(mix(hash1(a), hash1(vec2(b.x, a.y)), f.x), mix(hash1(vec2(a.x, b.y)), hash1(b), f.x), f.y);
}
float wrapped_fbm(vec2 p, int octaves) {
	float s = 0.0, a = 0.5, n = 0.0, period = 4096.0;
	for (int i = 0; i < octaves; i++) {
		s += a * wrapped_noise(p, period);
		n += a;
		p = p * 2.0 + vec2(17.0, 9.0);
		period *= 2.0;
		a *= 0.5;
	}
	return s / n;
}
/// Distance to the nearest of scattered points.
float cells(vec2 p) {
	vec2 n = floor(p), f = fract(p);
	float d = 8.0;
	for (int j = -1; j <= 1; j++) for (int i = -1; i <= 1; i++) {
		vec2 g = vec2(float(i), float(j)), r = g + hash2(n + g) * 0.86 + 0.07 - f;
		d = min(d, dot(r, r));
	}
	return sqrt(d);
}
