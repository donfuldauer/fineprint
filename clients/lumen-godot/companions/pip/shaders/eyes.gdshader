// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode ambient_light_disabled, shadows_disabled;
#include "res://companions/shared/pets2/shaders/eye.gdshaderinc"

void iris(vec2 q, vec2 p, inout Toy s) {
	float r = length(q);
	// Dark pebbles with a pool of green light.
	s.color = mix(vec3(0.030, 0.018, 0.012), vec3(0.012, 0.010, 0.010), smoothstep(1.0, 0.3, r));
	float ring = smoothstep(0.86, 0.74, r) * smoothstep(0.40 + pupil * 0.35, 0.56 + pupil * 0.35, r);
	vec3 pool = mix(vec3(0.07, 0.24, 0.03), vec3(0.62, 0.95, 0.12), smoothstep(0.35, -0.75, q.y));
	s.color = mix(s.color, pool * 0.6, ring);
	s.glow = pool * ring * (0.62 + 0.5 * power) * smoothstep(0.7, -0.6, q.y);
	float shine = sparkle(q * 0.95);
	s.color = mix(s.color, vec3(1.0), shine);
	s.glow = mix(s.glow, vec3(0.98, 1.0, 0.92), shine * 0.9);
}
void lid(vec2 p, inout Toy s) {
	float g = fbm(s.p * 8.0 + 3.0);
	s.color = mix(vec3(0.25, 0.20, 0.165), vec3(0.54, 0.46, 0.36), g) * 0.9;
}
#include "res://companions/shared/pets2/shaders/eye_surface.gdshaderinc"
