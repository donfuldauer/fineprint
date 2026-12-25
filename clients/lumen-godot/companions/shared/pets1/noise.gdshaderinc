// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// The same noise as in the web version, so that every freckle is where it was.
float hash1(vec3 p) {
	p = fract(p * vec3(0.1031, 0.1030, 0.0973));
	p += dot(p, p.yxz + 33.33);
	return fract((p.x + p.y) * p.z);
}
float noise3(vec3 p) {
	vec3 i = floor(p), f = fract(p);
	f = f * f * (3.0 - 2.0 * f);
	i += 57.0;
	vec2 o = vec2(0.0, 1.0);
	return mix(mix(mix(hash1(i), hash1(i + o.yxx), f.x), mix(hash1(i + o.xyx), hash1(i + o.yyx), f.x), f.y),
			mix(mix(hash1(i + o.xxy), hash1(i + o.yxy), f.x), mix(hash1(i + o.xyy), hash1(i + o.yyy), f.x), f.y), f.z);
}
float fbm(vec3 p) { return noise3(p) * 0.55 + noise3(p * 2.03 + 7.1) * 0.29 + noise3(p * 4.1 + 3.7) * 0.16; }
/// Voronoi: x distance to the nearest point, y to the border, z a number of the cell.
vec3 cells(vec3 p) {
	vec3 i = floor(p), f = fract(p);
	float a = 9.0, b = 9.0, id = 0.0;
	for (int z = -1; z <= 1; z++) for (int y = -1; y <= 1; y++) for (int x = -1; x <= 1; x++) {
		vec3 g = vec3(float(x), float(y), float(z)), c = i + g + 57.0;
		vec3 o = vec3(hash1(c), hash1(c + 19.7), hash1(c + 41.3));
		float d = length(g + o - f);
		if (d < a) {
			b = a;
			a = d;
			id = o.x;
		} else if (d < b) b = d;
	}
	return vec3(a, b - a, id);
}
