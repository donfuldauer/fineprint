// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Water rings with caustic light. progress is the outer ring.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform;
#include "res://vfx/pieces/piece.gdshaderinc"

void vertex() {
	FLAT_VERTEX
}

void fragment() {
	float r = length(at);
	vec2 q = at * 0.55;
	float n = nz(q + vec2(TIME * 0.05, seed)).b * nz(q * 1.3 - vec2(TIME * 0.06, 0.0)).b, w = 0.0;
	for (int i = 0; i < 3; i++) {
		float R = progress - float(i) * 0.17;
		w += R > 0.0 ? exp(-squared((r - R) / 0.028)) * (1.0 - float(i) * 0.28) : 0.0;
	}
	float inside = smoothstep(progress, progress - 0.3, r), f = 1.0 - progress * progress;
	PAINT(vec4(color_a * (w * 0.8 + pow(n, 1.5) * inside * 1.8) + color_b * inside * 0.25, inside * 0.15) * f)
}
