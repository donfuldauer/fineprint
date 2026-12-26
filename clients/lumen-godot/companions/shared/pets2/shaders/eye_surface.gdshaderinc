// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
void paint(inout Toy s) {
	vec2 p = s.mask.xy;
	float side = s.mask.z;
	vec2 slide = clamp(s.view.xy / max(s.view.z, 0.35), -1.2, 1.2) * 0.07;
	iris((p - look) + slide * (1.0 - dot(p, p)), p, s);
	Toy skin = s;
	s.color *= mix(0.45, 1.0, smoothstep(1.02, 0.7, length(p)));
	float inner = -p.x * side, glowing = step(0.001, lash_glow.r + lash_glow.g + lash_glow.b);
	float top = mix(1.25, -0.12, lids.x) - lids.z * inner * 0.55 * (0.55 + 0.45 * lids.x) - (1.0 - lids.x) * 0.25 * p.x * p.x - lids.x * 0.12 * (1.0 - p.x * p.x);
	float low = mix(-1.25, 0.1, lids.y);
	// A happy eye is a rounded arch: both lids close onto it.
	float arch = 0.30 - 0.72 * p.x * p.x;
	top = mix(top, arch, lids.w);
	low = min(mix(low, arch, lids.w), top);
	float e = fwidth(p.y) * 1.2 + 0.01;
	float seen = smoothstep(-e, e, top - p.y) * smoothstep(-e, e, p.y - low);
	float thick = mix(mix(0.075, 0.03, glowing), mix(0.14, 0.10, glowing) * sqrt(max(1.0 - p.x * p.x, 0.0)), max(lids.w, smoothstep(0.7, 1.0, lids.x)));
	float line = 1.0 - smoothstep(thick, thick + e * 2.0, min(abs(p.y - top), mix(9.0, abs(p.y - low), smoothstep(0.35, 0.0, top - low))));
	skin.glow = vec3(0.0); skin.rough = lid_roughness; skin.metal = 0.0; skin.coat = 0.15;
	lid(p, skin);
	skin.color *= mix(0.72, 1.0, smoothstep(0.0, 0.3, max(p.y - top, low - p.y)));
	// Lids cast a soft shadow on the eye.
	float under = smoothstep(0.0, 0.5, top - p.y);
	s.color *= mix(0.45, 1.0, under);
	s.glow *= mix(0.6, 1.0, under);
	s.color = mix(skin.color, s.color, seen);
	s.glow = mix(skin.glow, s.glow, seen);
	s.rough = mix(skin.rough, s.rough, seen);
	s.metal = mix(skin.metal, s.metal, seen);
	s.coat = mix(skin.coat, s.coat, seen);
	s.color = mix(s.color, lash, line);
	s.glow = mix(s.glow, lash_glow * smoothstep(0.35, 0.9, max(lids.x, lids.w)), line);
}
#include "toy_surface.gdshaderinc"
