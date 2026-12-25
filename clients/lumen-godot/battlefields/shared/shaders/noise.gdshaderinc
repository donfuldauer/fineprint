// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Noise and shapes with integer hashes, so that every GPU paints the same picture.
uint hash_bits(uvec2 q) { q = q * uvec2(1597334677u, 3812015801u); uint n = (q.x ^ q.y) * 1597334677u; return n ^ (n >> 15u); }
float hash1(vec2 p) { return float(hash_bits(uvec2(ivec2(floor(p)) + 32768)) & 16777215u) / 16777215.0; }
float vnoise(vec2 p) {
	vec2 i = floor(p), f = fract(p);
	f = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
	return mix(mix(hash1(i), hash1(i + vec2(1.0, 0.0)), f.x), mix(hash1(i + vec2(0.0, 1.0)), hash1(i + 1.0), f.x), f.y);
}
float fbm(vec2 p, int octaves) {
	float s = 0.0, a = 0.5, n = 0.0;
	for (int i = 0; i < octaves; i++) {
		s += a * vnoise(p);
		n += a;
		p = p * 2.0 + vec2(17.0, 9.0);
		a *= 0.5;
	}
	return s / n;
}
float line(float d, float w) { return 1.0 - smoothstep(w * 0.45, w, abs(d)); }
