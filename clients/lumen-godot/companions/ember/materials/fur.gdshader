// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Ember's coat: fox fur with a cream belly, a painted face and socks of cooling coal.
// Masks: x cream, y charcoal, z inside of the ear (-1 nose), w clumped fur.
shader_type spatial;
#include "res://companions/shared/pets1/toy.gdshaderinc"

/// x smile -1.2..1.2, y how far it is open 0..1.1.
instance uniform vec2 mouth = vec2(0.35, 0.0);

/// Mouth on a plane. q is -1..1 across. Returns rgb and coverage.
vec4 paint_mouth(vec2 q, float smile, float open, vec3 line) {
	float w = 1.0 - q.x * q.x;
	float curve = smile * (q.x * q.x * 0.62 - 0.22);
	float top = curve + open * 0.12 * w, low = curve - open * 0.78 * sqrt(max(w, 0.0));
	float e = fwidth(q.y) + 0.02;
	float inside = smoothstep(-e, e, top - q.y) * smoothstep(-e, e, q.y - low) * step(abs(q.x), 1.0) * step(0.03, open);
	float lip = min(abs(q.y - top), open > 0.03 ? abs(q.y - low) : 9.0);
	float stroke = (1.0 - smoothstep(0.07, 0.07 + e * 1.5, lip)) * smoothstep(1.06, 0.94, abs(q.x));
	vec3 deep = mix(vec3(0.10, 0.012, 0.014), vec3(0.62, 0.09, 0.08), smoothstep(-0.05, 0.1, low + 0.42 * open - q.y - q.x * q.x * 0.35));
	return vec4(mix(deep, line, stroke), max(inside, stroke));
}

void paint(inout Toy s) {
	vec3 p = s.p;
	if (s.mask.z < -0.5) {
		s.color = vec3(0.016, 0.007, 0.009);
		return;
	}
	// The head was modelled around (0, 0.97, 0.03) and placed bigger and lower.
	vec3 h = (p - vec3(0.0, 0.885, 0.03)) / 1.17 + vec3(0.0, 0.97, 0.03);
	float n = noise3(p * 13.0), fine = fbm(vec3(p.x * 30.0, p.y * 11.0 + p.z * 8.0, p.z * 30.0));
	float cream = smoothstep(0.38, 0.6, s.mask.x + (n - 0.5) * 0.35);
	float coal = smoothstep(0.36, 0.6, s.mask.y + (n - 0.5) * 0.5);
	vec3 fur = mix(vec3(0.74, 0.135, 0.014), vec3(0.34, 0.028, 0.014), smoothstep(0.12, -0.3, p.z));
	fur = mix(fur, vec3(0.95, 0.25, 0.022), smoothstep(0.85, 1.15, p.y) * 0.45 * smoothstep(-0.1, 0.2, p.z));
	vec3 milk = mix(vec3(0.82, 0.50, 0.25), vec3(0.88, 0.67, 0.44), smoothstep(0.3, 0.9, p.y));
	s.color = mix(fur, milk, cream);
	// A light blaze up the brow, two brow spots, warm cheeks.
	if (p.y > 0.58 && s.mask.z < 0.5 && h.z > 0.0) {
		float blaze = smoothstep(0.055, 0.03, abs(h.x) - 0.055 * smoothstep(1.2, 0.9, h.y) + (n - 0.5) * 0.02) * smoothstep(1.2, 1.08, h.y);
		vec2 b = (vec2(abs(h.x), h.y) - vec2(0.135, 1.135)) * mat2(vec2(0.94, 0.34), vec2(-0.34, 0.94));
		float brow = smoothstep(1.15, 0.85, length(b / vec2(0.042, 0.022)));
		s.color = mix(s.color, milk, max(blaze, brow) * step(0.12, h.z));
		float blush = smoothstep(1.0, 0.2, length((vec2(abs(h.x), h.y) - vec2(0.262, 0.872)) / vec2(0.075, 0.05)));
		s.color = mix(s.color, vec3(0.98, 0.26, 0.15), blush * 0.6 * smoothstep(0.05, 0.16, h.z));
	}
	s.color = mix(s.color, vec3(0.040, 0.018, 0.020), coal);
	s.color *= 0.86 + 0.28 * fine;
	s.height = (fine - 0.5) * 0.010 * s.mask.w * (1.0 - coal * 0.6);
	s.rough = mix(0.74, 0.5, coal);
	// Heat cracks in the socks and the ear tips.
	float beat = 0.72 + 0.28 * sin(clock * 2.3 + p.y * 9.0 + p.x * 5.0) + power * 0.7;
	if (coal > 0.01) {
		vec3 c = cells(p * vec3(15.0, 12.0, 15.0) + 3.0);
		float crack = smoothstep(0.075, 0.01, c.y) * step(p.y, 0.6) * smoothstep(0.35, 0.62, noise3(p * 7.0 + 4.0));
		s.height -= crack * 0.006;
		s.glow = vec3(1.9, 0.30, 0.02) * crack * coal * max(beat, 0.08);
	}
	// The hollow of the ear glows like a lantern.
	if (s.mask.z > 0.3) {
		vec2 q = vec2(abs(p.x), p.y) - vec2(0.25, 1.10);
		float along = dot(q, vec2(0.377, 0.926)) / 0.464, off = abs(q.x * 0.926 - q.y * 0.377);
		float hollow = smoothstep(0.014, -0.010, off - 0.128 * (1.0 - along) - 0.004) * smoothstep(0.0, 0.3, s.n.z) * step(-0.3, along);
		vec3 inner = mix(vec3(0.60, 0.085, 0.02), vec3(0.16, 0.012, 0.012), smoothstep(0.0, 0.75, along));
		s.color = mix(s.color, inner, hollow);
		s.glow = mix(s.glow, vec3(1.5, 0.30, 0.03) * smoothstep(0.55, -0.1, along) * (0.35 + 0.4 * beat) * (0.4 + fine), hollow);
	}
	if (h.z > 0.24 && h.y < 0.88 && h.y > 0.7) {
		vec4 m = paint_mouth(vec2(h.x / 0.092, (h.y - 0.834) / 0.088), mouth.x, mouth.y, vec3(0.045, 0.014, 0.012));
		s.color = mix(s.color, m.rgb, m.a);
		float philtrum = smoothstep(0.009, 0.004, abs(h.x)) * smoothstep(0.868, 0.86, h.y) * smoothstep(0.826, 0.834, h.y);
		s.color = mix(s.color, vec3(0.05, 0.016, 0.014), philtrum);
	}
	// Light of the tail on the back and flank, of the crest on the brow.
	vec3 to_tail = vec3(0.56, 0.72, -0.3) - p, to_crest = vec3(0.0, 1.36, 0.14) - p;
	float warm = max(dot(s.n, normalize(to_tail)) * 0.8 + 0.2, 0.0) / (1.0 + dot(to_tail, to_tail) * 9.0);
	warm += max(dot(s.n, normalize(to_crest)) * 0.7 + 0.3, 0.0) * 0.55 / (1.0 + dot(to_crest, to_crest) * 22.0);
	s.glow += (s.color + 0.02) * vec3(1.1, 0.42, 0.10) * warm * s.ao * (1.0 + power * 0.4);
}
#include "res://companions/shared/pets1/toy_surface.gdshaderinc"
