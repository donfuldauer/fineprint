// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Eyes with lids drawn on a dome. The shader of a character defines `void iris(vec2 q, vec2 p, inout Toy s)`,
// where q is centred on the gaze and p on the eye, and `void lid(vec2 p, inout Toy s)`, between eye.gdshaderinc and this.
uniform vec3 lash = vec3(0.03, 0.014, 0.012);
uniform float lid_roughness : hint_range(0.0, 1.0) = 0.6;
uniform float lid_metal : hint_range(0.0, 1.0) = 0.0;
/// How far closed lids sink in.
uniform float sink = 0.012;


void paint(inout Toy s) {
	vec2 p = s.mask.xy;
	float side = s.mask.z;
	vec2 slide = clamp(s.view.xy / max(s.view.z, 0.35), -1.2, 1.2) * 0.07;
	iris((p - gaze) + slide * (1.0 - dot(p, p)), p, s);
	Toy skin = s;
	s.color *= mix(0.45, 1.0, smoothstep(1.02, 0.7, length(p)));
	float inner = -p.x * side;
	float top = mix(1.25, -0.12, lids.x) - lids.z * inner * 0.55 * (0.55 + 0.45 * lids.x) - (1.0 - lids.x) * 0.25 * p.x * p.x - lids.x * 0.12 * (1.0 - p.x * p.x);
	float low = mix(-1.25, 0.1, lids.y);
	// A happy eye is a rounded arch: both lids close onto it.
	float arch = 0.30 - 0.72 * p.x * p.x;
	top = mix(top, arch, lids.w);
	low = min(mix(low, arch, lids.w), top);
	float e = fwidth(p.y) * 1.2 + 0.01;
	float open = smoothstep(-e, e, top - p.y) * smoothstep(-e, e, p.y - low);
	float thick = mix(0.075, 0.14 * sqrt(max(1.0 - p.x * p.x, 0.0)), max(lids.w, smoothstep(0.7, 1.0, lids.x)));
	float line = 1.0 - smoothstep(thick, thick + e * 2.0, min(abs(p.y - top), mix(9.0, abs(p.y - low), smoothstep(0.35, 0.0, top - low))));
	skin.glow = vec3(0.0);
	skin.rough = lid_roughness;
	skin.metal = lid_metal;
	skin.coat = 0.15;
	lid(p, skin);
	skin.color *= mix(0.72, 1.0, smoothstep(0.0, 0.3, max(p.y - top, low - p.y)));
	// Lids cast a soft shadow on the eye.
	float under = smoothstep(0.0, 0.5, top - p.y);
	s.color = mix(skin.color, s.color * mix(0.45, 1.0, under), open);
	s.glow *= mix(0.6, 1.0, under) * open;
	s.rough = mix(skin.rough, s.rough, open);
	s.metal = mix(skin.metal, s.metal, open);
	s.coat = mix(skin.coat, s.coat, open);
	s.color = mix(s.color, lash, line);
	s.glow *= 1.0 - line;
}
#define COAT
#define LIDS
#include "toy_surface.gdshaderinc"
