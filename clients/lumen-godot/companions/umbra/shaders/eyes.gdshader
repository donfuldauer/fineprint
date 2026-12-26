// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode ambient_light_disabled, shadows_disabled;
#include "res://companions/shared/pets2/shaders/eye.gdshaderinc"

void iris(vec2 q, vec2 p, inout Toy s) {
	float r = length(q);
	float up = smoothstep(0.9, -0.9, q.y);
	vec3 c = mix(vec3(0.42, 0.28, 1.9), vec3(0.42, 1.25, 1.95), up);
	c = mix(c, vec3(1.5, 1.8, 2.2), smoothstep(0.75, 0.15, length(q - vec2(0.0, -0.25))) * 0.7);
	float slit = length(q * vec2(1.0 / (0.30 + pupil * 0.22), 1.0 / (0.52 + pupil * 0.22)));
	float hole = smoothstep(1.08, 0.92, slit);
	c = mix(c, vec3(0.02, 0.01, 0.10), hole);
	float shine = sparkle(q * 1.05);
	c = mix(c, vec3(2.0, 2.1, 2.3), shine);
	s.glow = c * 0.78 * (1.0 + power * 0.35) * smoothstep(1.06, 0.92, length(p));
	s.color = vec3(0.01);
}
void lid(vec2 p, inout Toy s) {
	s.color = vec3(0.006, 0.003, 0.014);
	s.coat = 0.0;
}
#include "res://companions/shared/pets2/shaders/eye_surface.gdshaderinc"
