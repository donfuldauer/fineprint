// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Ember's eyes: amber with a glow from below.
shader_type spatial;
#include "res://companions/shared/pets1/toy.gdshaderinc"
#include "res://companions/shared/pets1/eye.gdshaderinc"

void iris(vec2 q, vec2 p, inout Toy s) {
	float r = length(q / 0.80), a = atan(q.y, q.x);
	s.color = vec3(0.92, 0.80, 0.66);
	float ring = smoothstep(1.03, 0.97, r);
	float ray = 0.75 + 0.35 * noise3(vec3(cos(a) * 5.0, sin(a) * 5.0, r * 1.5));
	vec3 amber = mix(vec3(0.42, 0.055, 0.01), vec3(1.0, 0.46, 0.05), smoothstep(0.25, -0.75, q.y)) * ray;
	s.color = mix(s.color, amber, ring);
	s.glow = amber * vec3(1.2, 0.75, 0.3) * ring * smoothstep(0.5, -0.7, q.y) * (0.95 + power * 0.5);
	s.color = mix(s.color, vec3(0.05, 0.008, 0.005), smoothstep(0.80, 0.98, r) * ring);
	float hole = smoothstep(0.05, -0.05, r - 0.56 - pupil * 0.4);
	s.color = mix(s.color, vec3(0.012, 0.004, 0.006), hole);
	s.glow *= 1.0 - hole;
	float shine = sparkle(q);
	s.color = mix(s.color, vec3(1.0), shine);
	s.glow = mix(s.glow, vec3(1.0, 0.95, 0.88), shine * 0.9);
}
void lid(vec2 p, inout Toy s) {
	s.color = mix(vec3(0.80, 0.52, 0.30), vec3(0.84, 0.19, 0.018), smoothstep(-0.55, 0.0, p.y)) * (0.86 + 0.28 * fbm(s.p * vec3(30.0, 11.0, 30.0)));
}
#include "res://companions/shared/pets1/eye_surface.gdshaderinc"
