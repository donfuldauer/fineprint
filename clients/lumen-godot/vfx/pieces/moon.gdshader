// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Blood moon: a mottled disc with a wide corona. Drawn over the table.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform, depth_test_disabled;
#include "res://vfx/pieces/piece.gdshaderinc"

void vertex() {
	BOARD_VERTEX
}

void fragment() {
	float r = length(at) / 0.42;
	vec2 q = at / 0.42;
	float z = sqrt(max(0.0, 1.0 - r * r)), disc = smoothstep(1.0, 0.975, r);
	vec2 s = q / (0.55 + z * 0.65);
	float m = nz(s * 0.32 + 0.2).g * 0.6 + nz(s * 0.8 + 0.5).r * 0.4, pits = nz(s * 0.45 + 0.7).b;
	float lit = smoothstep(-0.7, 0.9, dot(vec3(q, z), normalize(vec3(-0.5, 0.6, 0.7))));
	vec3 c = mix(color_b * 0.35, color_a, smoothstep(0.25, 0.8, m)) * (0.35 + lit * 0.9) - color_b * pits * 0.12;
	c += color_a * pow(1.0 - z, 3.0) * 0.5;
	float halo = exp(-max(r - 1.0, 0.0) * 2.6) * 0.75 * smoothstep(1.0, 0.55, length(at));
	halo *= 0.75 + 0.4 * nz(vec2(atan(q.y, q.x) / TAU * 2.0, r * 0.2 - TIME * 0.05)).r;
	PAINT(vec4(max(c, 0.0) * disc + color_b * halo * (1.0 - disc), disc * 0.92))
}
