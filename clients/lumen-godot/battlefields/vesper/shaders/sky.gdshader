// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, cull_front, shadows_disabled, fog_disabled;
// Dusk, stars, long bars of cloud and a low, enormous, scarred moon on the inside of a dome.
#include "wrapped_noise.gdshaderinc"
uniform float moon : hint_range(0.0, 2.0) = 1.0; // Brightness of the moon and of what it lights.
varying vec3 direction;

vec3 sky(vec3 d) {
	vec3 at = normalize(vec3(0.375, 0.172, -1.0));
	float up = max(d.y, 0.0);
	vec3 c = mix(vec3(0.46, 0.145, 0.175), vec3(0.150, 0.090, 0.225), smoothstep(0.0, 0.17, up));
	c = mix(c, vec3(0.020, 0.028, 0.085), smoothstep(0.12, 0.62, up));
	vec2 g = d.xz / (0.35 + abs(d.y)) * 60.0, h = hash2(floor(g) + 300.0);
	c += vec3(0.8, 0.85, 1.0) * smoothstep(0.10, 0.0, length(fract(g) - 0.2 - 0.6 * h)) * step(0.955, hash1(floor(g) + 77.0)) * smoothstep(0.22, 0.5, up) * 1.4;
	float r = acos(clamp(dot(d, at), -1.0, 1.0)) / 0.118;
	vec3 x = normalize(cross(vec3(0.0, 1.0, 0.0), at)), y = cross(at, x);
	vec2 q = vec2(dot(d, x), dot(d, y)) / 0.118;
	c += vec3(0.62, 0.50, 0.68) * exp(-max(r - 1.0, 0.0) * 1.55) * 0.55 * moon + vec3(0.30, 0.20, 0.36) * exp(-max(r - 1.0, 0.0) * 0.36) * 0.45 * moon;
	if (r < 1.0) {
		float seas = smoothstep(0.45, 0.66, wrapped_fbm(q * 1.5 + 12.0, 5)), pits = smoothstep(0.30, 0.05, cells(q * 2.3 + 40.0 + wrapped_fbm(q * 4.0 + 9.0, 3) * 0.5)) * 0.13;
		vec3 face = vec3(0.50, 0.44, 0.42) * (1.0 - 0.52 * seas - pits) * (0.72 + 0.28 * sqrt(max(0.0, 1.0 - r * r)));
		c = mix(c, face * moon, smoothstep(1.0, 0.985, r));
	}
	vec2 k = vec2(atan(d.x, -d.z) * 2.6, d.y * 15.0);
	float cloud = smoothstep(0.50, 0.74, wrapped_fbm(k + vec2(5.0, 40.0), 5)) * smoothstep(0.015, 0.06, up) * smoothstep(0.62, 0.22, up);
	vec3 lit = mix(vec3(0.075, 0.045, 0.105), vec3(0.62, 0.36, 0.42), exp(-max(r - 0.6, 0.0) * 0.75) * moon);
	c = mix(c, lit, cloud * 0.82);
	return mix(c, vec3(0.030, 0.026, 0.045), smoothstep(0.01, -0.2, d.y));
}

void vertex() { direction = VERTEX; }
void fragment() { ALBEDO = sky(normalize(direction)); }
