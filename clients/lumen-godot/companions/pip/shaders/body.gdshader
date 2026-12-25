// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode ambient_light_disabled;
// Stone, moss, leaves and petals. Masks: x moss, y petal or leaf (2 petal, 1 leaf, 3 heart of the flower),
// z across, w along.
#include "res://companions/shared/pets2/shaders/toy.gdshaderinc"

void paint(inout Toy s) {
	vec3 p = s.p;
	float n = fbm(p * 8.0), fine = noise3(p * 46.0);
	if (s.mask.y > 1.5) {
		float along = s.mask.w;
		if (s.mask.y > 2.5) {
			vec3 c = cells(p * 62.0);
			s.height = (0.5 - c.x) * 0.006;
			s.color = mix(vec3(0.95, 0.40, 0.03), vec3(1.0, 0.72, 0.16), smoothstep(0.5, 0.1, c.x));
			s.glow = s.color * (0.55 + 0.9 * max(power, 0.0));
		} else {
			// Petals: sunny throat, coral blade, pale lip, fine veins.
			vec3 blade = mix(vec3(0.98, 0.50, 0.10), vec3(0.88, 0.075, 0.12), smoothstep(0.08, 0.42, along));
			blade = mix(blade, vec3(1.0, 0.40, 0.36), smoothstep(0.55, 1.0, along + (n - 0.5) * 0.2));
			s.color = blade * (0.88 + 0.24 * noise3(vec3(p.x * 60.0, p.z * 60.0, along * 3.0))) * mix(0.86, 1.0, s.mask.z);
			s.color = mix(s.color, s.color * vec3(0.55, 0.45, 0.4), clamp(-power, 0.0, 1.0) * 0.7);
			s.glow = s.color * (0.22 + 0.35 * max(power, 0.0));
			s.rough = 0.45;
		}
		return;
	}
	if (s.mask.y > 0.8) {
		// Leaf: midrib, side veins, sun through the blade.
		float across = s.mask.z, along = s.mask.w;
		float rib = smoothstep(0.09, 0.03, abs(across) * (1.0 + along));
		float vein = abs(fract(along * 8.0 - abs(across) * 1.6) - 0.5) * 2.0;
		float side = smoothstep(0.10 + 1.5 * fwidth(vein), 0.04, vein) * smoothstep(1.0, 0.6, abs(across));
		vec3 green = mix(vec3(0.060, 0.20, 0.018), vec3(0.24, 0.46, 0.045), smoothstep(0.1, 0.95, along * 0.7 + abs(across) * 0.35 + (n - 0.5) * 0.4));
		s.color = mix(green, vec3(0.55, 0.72, 0.18), max(rib, side * 0.55));
		s.height = rib * 0.006 + side * 0.002;
		s.glow = green * vec3(0.5, 0.6, 0.2) * 0.35;
		s.rough = 0.42;
		return;
	}
	if (s.mask.y > 0.2) {
		// Stems and mushrooms keep their colour.
		s.color *= 0.8 + 0.4 * n;
		if (s.mask.y > 0.5) { vec3 c = cells(p * 34.0); s.color = mix(s.color, vec3(1.0, 0.86, 0.66), smoothstep(0.32, 0.24, c.x) * step(0.35, c.z)); s.glow = vec3(0.35, 0.08, 0.02); }
		return;
	}
	float moss = smoothstep(0.35, 0.62, s.mask.x + (fine - 0.5) * 0.55);
	// Moss also settles on every ledge.
	moss = max(moss, smoothstep(0.62, 0.86, s.n.y + (n - 0.5) * 1.1) * smoothstep(0.06, 0.12, p.y) * 0.95);
	// Stone: layered greys, chips, lichen and hairline cracks.
	vec3 stone = mix(vec3(0.22, 0.175, 0.145), vec3(0.54, 0.46, 0.36), smoothstep(0.25, 0.75, n + p.y * 0.14));
	stone *= 0.82 + 0.34 * fine;
	stone = mix(stone, vec3(0.52, 0.47, 0.33), smoothstep(0.63, 0.70, noise3(p * 15.0 + 11.0)) * 0.6);
	vec3 c = cells(p * 4.6 + 1.7);
	float crack = smoothstep(0.035, 0.008, c.y) * smoothstep(0.42, 0.6, noise3(p * 5.0));
	crack *= 1.0 - smoothstep(0.10, 0.2, p.z) * smoothstep(0.62, 0.68, p.y);
	stone *= 1.0 - crack * 0.75;
	s.height = (n * 0.55 + fine * 0.12) * 0.012 - crack * 0.008;
	vec3 deep = vec3(0.030, 0.085, 0.010), lit = vec3(0.24, 0.40, 0.035);
	float clump = fbm(p * 26.0);
	vec3 green = mix(deep, lit, smoothstep(0.28, 0.72, clump * 0.75 + s.n.y * 0.22 + 0.08));
	green = mix(green, vec3(0.50, 0.55, 0.09), smoothstep(0.66, 0.8, clump) * 0.6);
	s.color = mix(stone, green, moss);
	s.height = mix(s.height, clump * 0.026, moss);
	s.rough = mix(0.8, 0.95, moss);
	// Tiny blossoms in the moss.
	vec3 dots = cells(p * 11.0 + 5.0);
	float dotty = smoothstep(0.17, 0.12, dots.x) * step(0.72, dots.z) * moss * step(0.95, p.y);
	s.color = mix(s.color, vec3(1.0, 0.82, 0.72), dotty);
	// The rune on the belly: a seed inside a sun.
	if (p.z > 0.1 && p.y < 0.56) {
		vec2 q = (p.xy - vec2(0.0, 0.355)) / 0.12;
		float r = length(q), w = atan(q.x, q.y);
		float glyph = min(abs(r - 0.58) - 0.055, max(abs(abs(fract(w * 8.0 / 6.2831853) - 0.5) / 8.0 * 6.2831853 * r - 0.0) - 0.05, abs(r - 0.92) - 0.13));
		vec2 l = vec2(abs(q.x) - 0.02, q.y + 0.02);
		glyph = min(glyph, max(length(l - vec2(-0.16, 0.0)) - 0.33, -0.3));
		float lit2 = smoothstep(0.045, -0.02, glyph) * smoothstep(0.1, 0.2, p.z), pulse = 0.65 + 0.25 * sin(clock * 1.9) + power * 0.8;
		s.color = mix(s.color, vec3(0.05, 0.08, 0.02), lit2);
		s.height -= lit2 * 0.01;
		s.glow += vec3(1.05, 1.75, 0.25) * lit2 * max(pulse, 0.05);
		s.glow += vec3(0.16, 0.26, 0.03) * exp(-r * r * 1.2) * max(pulse, 0.0) * 0.6;
	}
	// Face: rosy lichen and a mouth.
	if (p.z > 0.15 && p.y > 0.6 && p.y < 1.0) {
		float blush = smoothstep(1.0, 0.25, length((vec2(abs(p.x), p.y) - vec2(0.292, 0.765)) / vec2(0.07, 0.045)));
		s.color = mix(s.color, vec3(0.80, 0.22, 0.14) * (0.8 + 0.4 * fine), blush * 0.75);
		vec4 m = mouth(vec2(p.x / 0.085, (p.y - 0.755) / 0.085), mouth_shape.x, mouth_shape.y, vec3(0.035, 0.018, 0.014));
		s.color = mix(s.color, m.rgb, m.a);
		s.height *= 1.0 - m.a;
	}
}
#include "res://companions/shared/pets2/shaders/toy_surface.gdshaderinc"
