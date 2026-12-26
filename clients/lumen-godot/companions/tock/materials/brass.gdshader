// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Tock's shell: engraved brass, an enamel cap with a star map, dials around the eyes, feathers of metal.
// Masks: x engraved shell, y enamel, z feather, w dial (-1 the lit belly). A feather has z = 2, x runs
// across it and y along it.
shader_type spatial;
#include "res://companions/shared/pets1/toy.gdshaderinc"

void paint(inout Toy s) {
	vec3 p = s.p;
	float wear = fbm(p * 9.0), grain = noise3(vec3(p.x * 40.0, p.y * 160.0, p.z * 40.0));
	if (s.mask.w < -0.5) {
		float r = length(p.xy - vec2(0.0, 0.51));
		s.glow = mix(vec3(2.4, 1.1, 0.22), vec3(0.9, 0.2, 0.02), smoothstep(0.02, 0.17, r)) * (0.75 + 0.25 * sin(clock * 3.1) + power * 0.6);
		s.color = vec3(0.1, 0.03, 0.01);
		return;
	}
	float around = atan(p.x, p.z);
	bool plate = s.mask.z > 1.5;
	if (s.mask.x > 0.5 && !plate) {
		// Beaten shell with engraved meridians, a scroll band and rivets.
		s.height = noise3(p * 11.0) * 0.003;
		float e = max(fwidth(p.y), 0.0015);
		float m = abs(fract(around * 8.0 / TAU + 0.5) - 0.5) / 8.0 * TAU * length(p.xz);
		float line = smoothstep(0.007 + e, 0.007 - e, m) * smoothstep(0.16, 0.21, length(p.xy - vec2(0.0, 0.51)));
		float band = smoothstep(0.005 + e, 0.005 - e, abs(abs(p.y - 0.735) - 0.036));
		float wave = abs(p.y - 0.735 - 0.019 * sin(around * 18.0));
		band = max(band, smoothstep(0.007 + e * 1.4, 0.007 - e, wave) * step(abs(p.y - 0.735), 0.03));
		float cut = max(line, band);
		s.height -= cut * 0.003;
		vec2 q = vec2((fract(around * 24.0 / TAU) - 0.5) / 24.0 * TAU * length(p.xz), p.y - 0.665);
		float rivet = length(q);
		float dome = max(0.0, 1.0 - rivet * rivet / 0.0003);
		s.height += dome * dome * 0.004;
		s.color = mix(s.color, vec3(0.10, 0.045, 0.016), cut * 0.85);
		s.color = mix(s.color, vec3(1.0, 0.72, 0.30), smoothstep(0.0165, 0.012, rivet) * 0.7);
	}
	if (s.mask.y > 0.5 && !plate) {
		// Enamel cap: star map inlaid in brass wire.
		float wire = 0.0;
		float sector = abs(fract(around * 6.0 / TAU) - 0.5) / 6.0 * TAU * length(p.xz);
		wire = smoothstep(0.0085, 0.004, sector) * step(1.0, p.y);
		float rr = length(p.xz);
		wire = max(wire, smoothstep(0.0075, 0.0035, abs(rr - 0.27)) * step(1.1, p.y));
		wire = max(wire, smoothstep(0.0075, 0.0035, abs(rr - 0.30)) * step(1.1, p.y));
		vec3 st = cells(vec3(around * 3.4, p.y * 11.0, 2.5));
		float star = smoothstep(0.13, 0.06, st.x) * step(0.45, st.z);
		vec3 enamel = mix(vec3(0.006, 0.105, 0.135), vec3(0.012, 0.27, 0.25), smoothstep(0.85, 1.35, p.y + (wear - 0.5) * 0.35));
		s.color = mix(enamel, vec3(0.95, 0.62, 0.22), max(wire, star));
		s.metal = max(wire, star);
		s.rough = mix(0.16, 0.25, s.metal);
		s.height = max(wire, star) * 0.004;
		s.coat = 1.0;
	} else {
		s.coat = 0.0;
	}
	if (s.mask.w > 0.3) {
		// Ivory dials with minute marks around each eye.
		vec2 q = vec2(abs(p.x), p.y) - vec2(0.2, 1.035);
		float r = length(q), w = atan(q.x, q.y);
		float tick = smoothstep(0.006, 0.003, abs(fract(w * 24.0 / TAU + 0.5) - 0.5) / 24.0 * TAU * r) * step(0.207, r) * step(r, 0.232);
		vec3 ivory = vec3(0.78, 0.60, 0.36) * (0.8 + 0.4 * wear);
		s.color = mix(s.color, ivory, smoothstep(0.35, 0.6, s.mask.w));
		s.color = mix(s.color, vec3(0.09, 0.035, 0.015), tick * smoothstep(0.35, 0.6, s.mask.w));
		s.metal *= 0.4;
		s.rough = 0.42;
		s.coat = 0.6;
	}
	if (plate) {
		// A quill down the middle of every plate, barbs swept to the tip, a polished rim.
		float x = s.mask.x, v = s.mask.y;
		float quill = smoothstep(0.10 + fwidth(x), 0.05, abs(x) + v * 0.03);
		float barb = abs(fract(v * 6.0 + abs(x) * 0.9) - 0.5) * 2.0;
		float cut = smoothstep(0.30, 0.30 - 2.0 * fwidth(barb) - 0.1, barb) * smoothstep(0.12, 0.2, abs(x)) * smoothstep(0.98, 0.7, abs(x) + v * 0.15);
		s.color = mix(s.color, s.color * 1.5, quill);
		s.color = mix(s.color, s.color * 0.3, cut * 0.7);
		s.color *= mix(0.72, 1.12, v);
	}
	if (s.metal > 0.5) {
		// Handled metal: tarnish in the hollows, bright where it is touched.
		float hollow = 1.0 - s.ao;
		float grime = smoothstep(0.25, 0.75, hollow + (wear - 0.5) * 0.7);
		s.color = mix(s.color, s.color * vec3(0.30, 0.24, 0.22), grime * 0.8);
		s.color = mix(s.color, vec3(0.03, 0.17, 0.14), smoothstep(0.55, 0.9, hollow + (wear - 0.45) * 0.9) * 0.45);
		s.rough = clamp(s.rough + (wear - 0.5) * 0.3 + grime * 0.25 + (grain - 0.5) * 0.08, 0.12, 0.8);
	}
	// Warm light leaks from the belly.
	vec3 b = vec3(0.0, 0.51, 0.27) - p;
	s.glow += s.color * vec3(2.6, 0.95, 0.18) * max(0.0, dot(s.n, normalize(b)) * 0.7 + 0.3) * 0.45 / (1.0 + dot(b, b) * 60.0) * step(length(p.xy - vec2(0.0, 0.51)), 0.2) * (1.0 + power * 0.6);
}
#define COAT
#include "res://companions/shared/pets1/toy_surface.gdshaderinc"
