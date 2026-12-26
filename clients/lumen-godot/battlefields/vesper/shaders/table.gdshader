// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
// The flagged floor with its wrought rose: stone, iron, rain and glass that holds a coal of light.
#define TABLE
#include "../../shared/shaders/place.gdshaderinc"
uniform float vigil : hint_range(0.0, 1.0) = 0.0; // The glass burns cold.
uniform float pulse : hint_range(0.0, 1.0) = 1.0; // A wave of light, 1 when it has passed.
uniform vec3 pulse_at = vec3(0.0);
uniform vec3 pulse_color = vec3(1.0, 0.16, 0.22); // Linear.

/// Light of the glass at a place: garnet, violet, or pale blue in the two moons.
vec3 jewel(vec2 p) {
	float r = length(p);
	if (r > 5.0 && abs(p.y) < 1.1 && abs(p.x) < 7.5) return vec3(0.35, 0.55, 1.0);
	bool violet = r > 1.4 && r < 4.9 && ((r > 3.72 && r < 4.44) || mod(floor((atan(p.y, p.x) + 0.2618) / 0.5236), 2.0) > 0.5);
	return violet ? vec3(0.42, 0.14, 1.0) : vec3(1.0, 0.07, 0.10);
}

/// g: glow, phase around the ring, metal.
vec3 table_glow(vec3 g, vec3 p, vec3 color) {
	float r = length(p.xz - pulse_at.xz), front = pulse * 13.0;
	float wave = (exp(-0.81 * (r - front) * (r - front)) + 0.35 * exp(-max(front - r, 0.0) * 0.5) * step(r, front)) * (1.0 - pulse) * step(pulse, 0.999);
	float breathe = 0.5 + 0.5 * sin(place_time * 0.9 + length(p.xz) * 1.2);
	vec3 glass = jewel(p.xz), c = glass * g.x * (0.007 + 0.007 * breathe);
	c += mix(glass, vec3(0.03, 0.32, 1.0), 0.75) * g.x * vigil * (0.16 + 0.55 * g.x * g.x * g.x) * (0.55 + 0.45 * breathe);
	c += pulse_color * wave * (g.x * 2.2 + 0.05);
	// The great window throws faint color across the far flags.
	vec2 q = (p.xz - vec2(-1.0, -4.6)) * vec2(0.42, 0.95);
	float d = length(q), s = atan(q.y, q.x);
	float petals = smoothstep(0.25, 0.6, abs(cos(s * 6.0))) * smoothstep(1.9, 1.5, d) * smoothstep(0.35, 0.5, d);
	return c + color * mix(vec3(1.0, 0.16, 0.12), vec3(0.45, 0.2, 1.0), step(0.0, cos(s * 3.0))) * petals * 0.38;
}
#include "../../shared/shaders/surface.gdshaderinc"
