// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Tock's eyes: camera lenses. Eight blades slide over glowing glass.
shader_type spatial;
#include "res://companions/shared/pets1/toy.gdshaderinc"
#include "res://companions/shared/pets1/eye.gdshaderinc"

void iris(vec2 q, vec2 p, inout Toy s) {
	// A camera eye: glowing glass behind eight sliding blades.
	float r = length(q), a = atan(q.y, q.x);
	vec3 glass = mix(vec3(2.6, 1.25, 0.18), vec3(1.5, 0.30, 0.02), smoothstep(0.25, 0.65, r));
	float rings = smoothstep(0.035, 0.0, abs(r - 0.50)) + smoothstep(0.03, 0.0, abs(r - 0.38)) * 0.5;
	s.glow = glass * (0.48 + 0.25 * power) * (1.0 - rings * 0.35);
	s.color = vec3(0.12, 0.04, 0.01);
	float dot0 = smoothstep(0.03, -0.03, r - 0.29 - pupil * 0.2);
	s.glow *= 1.0 - dot0 * 0.985;
	s.color *= 1.0 - dot0 * 0.8;
	float hole = clamp(0.68 + pupil * 0.25 - lids.x * 0.7, 0.0, 0.88);
	float turn = a + hole * 1.6 + 0.3;
	float k = floor(turn / 0.7853982 + 0.5) * 0.7853982;
	float edge = cos(turn - k) * r - hole;
	// Every blade overlaps the next one.
	float overlap = dot(q, vec2(cos(k - hole * 1.6 - 0.3 + 0.62), sin(k - hole * 1.6 - 0.3 + 0.62)));
	float e = fwidth(r) + 0.008;
	float blade = smoothstep(-e, e, edge);
	float seam = smoothstep(0.03, 0.0, abs(sin(turn - k + 0.3927)) * r);
	vec3 steel = mix(vec3(0.36, 0.20, 0.09), vec3(0.72, 0.45, 0.20), smoothstep(-0.4, 0.4, sin((turn - k) * 4.0) + overlap * 0.3));
	s.color = mix(s.color, steel * (0.55 + 0.45 * smoothstep(0.0, 0.12, edge)), blade);
	s.color *= 1.0 - seam * blade * 0.8;
	s.glow *= 1.0 - blade;
	s.glow += vec3(1.6, 0.5, 0.05) * blade * smoothstep(0.10, 0.0, edge) * 0.35 * step(0.02, hole);
	s.metal = blade;
	s.rough = mix(0.1, 0.34, blade);
	float shine = sparkle(p * 1.05);
	s.color = mix(s.color, vec3(1.0), shine * 0.9);
	s.glow = mix(s.glow, vec3(1.0, 0.97, 0.9), shine * 0.85);
}
void lid(vec2 p, inout Toy s) {
	s.color = vec3(0.78, 0.40, 0.13) * (0.75 + 0.4 * noise3(vec3(p * vec2(3.0, 40.0), 1.0)));
}
#include "res://companions/shared/pets1/eye_surface.gdshaderinc"
