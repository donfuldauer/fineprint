// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
// The sun disc: stone with inlaid gold and signs that can wake.
#define TABLE
#include "../../shared/shaders/place.gdshaderinc"
uniform float wake : hint_range(0.0, 1.0) = 0.0;
uniform float pulse : hint_range(0.0, 1.0) = 1.0; // A wave of light, 1 when it has passed.
uniform vec3 pulse_at = vec3(0.0);
uniform vec3 pulse_color = vec3(1.0, 0.62, 0.18); // Linear.

/// g: glow, phase around the ring, metal.
vec3 table_glow(vec3 g, vec3 p, vec3 color) {
	float chase = pow(1.0 - fract(g.y * 2.0 - place_time * 0.16), 6.0);
	float r = length(p.xz - pulse_at.xz), front = pulse * 13.0;
	float wave = exp(-0.81 * (r - front) * (r - front)) * (1.0 - pulse) + 0.35 * exp(-max(front - r, 0.0) * 0.5) * step(r, front) * (1.0 - pulse);
	vec3 c = vec3(1.0, 0.52, 0.13) * g.x * (0.05 + wake * (1.1 + 2.6 * chase));
	return c + pulse_color * wave * step(pulse, 0.999) * (g.x * 2.6 + g.z * 0.55);
}
#include "../../shared/shaders/surface.gdshaderinc"
