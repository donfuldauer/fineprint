// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode ambient_light_disabled;
// Starry glass, down, wings and an empty hood. Masks: x glass, y down, z hood trim, w face. Wings: z 2 fore or
// 3 hind, x across, y along. Antennae: z 4.
#define PLAIN
#define COAT
#include "res://companions/shared/pets2/shaders/toy.gdshaderinc"

/// Space inside the glass: three depths of stars and a slow nebula.
vec3 cosmos(vec3 p, vec3 view) {
	vec3 sky = vec3(0.0);
	for (int i = 0; i < 3; i++) {
		float depth = 0.05 + float(i) * 0.09;
		vec3 q = (p - view * depth) * (15.0 + float(i) * 6.0) + float(i) * 13.0;
		vec3 id = floor(q) + 57.0, c = vec3(hash1(id), hash1(id + 19.7), hash1(id + 41.3));
		float star = length(fract(q) - 0.25 - c * 0.5);
		float twinkle = 0.6 + 0.4 * sin(clock * (1.4 + c.z * 3.0) + c.z * 60.0);
		sky += mix(vec3(0.75, 0.7, 1.0), vec3(1.0, 0.72, 0.95), c.z) * smoothstep(0.21, 0.03, star) * step(0.45, c.x) * twinkle * (1.7 - float(i) * 0.35);
	}
	vec3 q = (p - view * 0.16) * 3.2 + vec3(0.0, clock * 0.05, clock * 0.03);
	float cloud = fbm(q + fbm(q * 1.7) * 1.4);
	sky += mix(vec3(0.02, 0.03, 0.26), vec3(0.26, 0.045, 0.34), smoothstep(0.45, 0.8, cloud)) * smoothstep(0.46, 0.85, cloud) * 0.8;
	return sky;
}

void paint(inout Toy s) {
	vec3 p = s.p;
	float n = fbm(p * 9.0), strength = 1.0 + power * 0.8;
	if (s.mask.z > 3.5) {
		// Antenna: comb of down on a dark quill, lit at the tips.
		float across = s.mask.x, v = s.mask.y;
		float barb = abs(fract(v * 15.0 - abs(across) * 1.8) - 0.5) * 2.0;
		float gap = smoothstep(0.42 + fwidth(barb), 0.30, barb) * smoothstep(0.12, 0.3, abs(across));
		s.color = mix(vec3(0.30, 0.19, 0.62), vec3(0.72, 0.62, 0.95), abs(across) * 0.7 + v * 0.3) * mix(1.0, 0.22, gap);
		s.glow = vec3(0.22, 0.14, 0.62) * smoothstep(0.35, 1.0, v) * (1.0 - gap) * strength;
		s.rough = 0.9; s.coat = 0.0;
		return;
	}
	if (s.mask.z > 1.5) {
		// Wings: night sky, pale veins, a band of moons and one great eye.
		bool fore = s.mask.z < 2.5;
		vec2 q = s.mask.xy, eye = fore ? vec2(0.47, 0.13) : vec2(0.23, -0.2);
		float size = fore ? 0.118 : 0.075, r = length((q - eye) * vec2(1.0, 1.12)) / size;
		float w = atan(q.y + (fore ? 0.0 : 0.05), q.x), reach = length(q);
		float vein = abs(fract(w * 4.2 + reach * 0.5) - 0.5) * reach;
		float e = fwidth(reach) * 0.8 + 0.001;
		float line = smoothstep(0.012 + e, 0.006, vein) * smoothstep(0.05, 0.16, reach) * smoothstep(0.95, 1.15, r);
		vec3 base = mix(vec3(0.014, 0.008, 0.062), vec3(0.075, 0.035, 0.27), smoothstep(0.1, 0.75, reach + (n - 0.5) * 0.3));
		base = mix(base, vec3(0.36, 0.17, 0.56), smoothstep(fore ? 0.56 : 0.30, fore ? 0.86 : 0.48, reach + (n - 0.5) * 0.12) * 0.75);
		s.color = mix(base, vec3(0.66, 0.52, 0.95), line * 0.7);
		s.glow = cosmos(p, s.view) * 0.42 + vec3(0.16, 0.09, 0.42) * line * strength;
		float ring = smoothstep(0.10, 0.0, abs(r - 0.92)) + smoothstep(0.08, 0.0, abs(r - 0.62)) * 0.8;
		float inside = smoothstep(1.02, 0.94, r);
		s.color = mix(s.color, vec3(0.012, 0.006, 0.03), inside);
		s.glow *= 1.0 - inside;
		s.glow += (vec3(0.95, 0.72, 0.36) * ring * 1.15 + vec3(0.25, 0.85, 1.5) * smoothstep(0.42, 0.12, r)) * max(strength, 0.12);
		s.rough = 0.35; s.coat = 0.5;
		s.height = line * 0.003;
		return;
	}
	if (s.mask.y > 0.5) {
		float down = fbm(vec3(p.x * 34.0, p.y * 15.0, p.z * 34.0));
		s.color = mix(vec3(0.24, 0.15, 0.46), vec3(0.74, 0.65, 0.92), smoothstep(0.25, 0.75, down * 0.7 + s.ao * 0.35)) * 0.92;
		s.height = down * 0.014; s.rough = 0.95; s.coat = 0.0;
		s.glow = vec3(0.03, 0.015, 0.09);
		return;
	}
	if (s.mask.w > 0.5) {
		// Nothing in the hood but two eyes and, sometimes, a grin.
		s.color = vec3(0.005, 0.003, 0.012); s.coat = 0.0; s.rough = 0.8;
		s.glow = vec3(0.045, 0.02, 0.12) * smoothstep(0.7, 0.2, s.facing);
		s.glow += vec3(0.05, 0.05, 0.16) * exp(-dot(vec2(abs(p.x) - 0.12, p.y - 1.0), vec2(abs(p.x) - 0.12, p.y - 1.0)) * 60.0) * max(strength, 0.0);
		vec2 q = vec2(p.x / 0.088, (p.y - 0.872) / 0.075);
		float grin = max(smoothstep(0.45, 0.85, abs(mouth_shape.x)), smoothstep(0.1, 0.4, mouth_shape.y));
		float w = max(1.0 - q.x * q.x, 0.0), top = mouth_shape.x * (q.x * q.x * 0.7 - 0.25), low = top - (0.16 + mouth_shape.y * 0.9) * sqrt(w);
		float e = fwidth(q.y);
		float m = smoothstep(-e, e, top + 0.04 * w - q.y) * smoothstep(-e, e, q.y - low) * step(abs(q.x), 1.0) * step(0.1, p.z);
		s.glow += vec3(0.55, 0.75, 1.7) * m * grin;
		return;
	}
	if (s.mask.z > 0.5) { s.color = vec3(0.686, 0.527, 0.254); s.rough = 0.3; s.metal = 1.0; s.coat = 0.0; return; }
	// Glass.
	vec3 sky = cosmos(p, s.view);
	float rim = pow(1.0 - s.facing, 2.4);
	s.color = mix(vec3(0.010, 0.007, 0.040), vec3(0.030, 0.016, 0.115), n);
	s.glow = sky * (0.75 + 0.35 * power) * smoothstep(0.05, 0.5, s.facing);
	s.glow += mix(vec3(0.10, 0.10, 0.80), vec3(0.42, 0.16, 0.85), smoothstep(0.3, 1.3, p.y)) * rim * 0.42 * strength;
	s.rough = 0.10;
	// Embroidered hem around the face and a crescent on the brow.
	if (p.y > 0.7) {
		float hem = length(vec2(p.x / 0.285, (p.y - 1.0) / 0.232));
		float front = smoothstep(0.12, 0.2, p.z), e = fwidth(hem);
		float band = smoothstep(0.045 + e, 0.045 - e, abs(hem - 1.10)) + smoothstep(0.02 + e, 0.02 - e, abs(hem - 1.23));
		float turn = atan(p.x, p.y - 1.0);
		float bead = smoothstep(0.075, 0.05, length(vec2((fract(turn * 26.0 / 6.2831853) - 0.5) * 0.30, hem - 1.335)));
		band = clamp(band + bead, 0.0, 1.0) * front;
		s.color = mix(s.color, vec3(0.80, 0.55, 0.24), band);
		s.metal = band; s.rough = mix(s.rough, 0.3, band); s.glow = mix(s.glow, vec3(0.16, 0.09, 0.03), band);
		s.height = band * 0.006;
		vec2 q = (p.xy - vec2(0.0, 1.292)) / 0.05;
		float moon = max(length(q) - 1.0, 0.86 - length(q - vec2(0.0, 0.46)));
		float em = fwidth(q.x);
		s.glow = mix(s.glow, vec3(1.5, 1.35, 2.3) * max(strength, 0.15), smoothstep(em, -em, moon) * front);
	}
}
#include "res://companions/shared/pets2/shaders/toy_surface.gdshaderinc"
