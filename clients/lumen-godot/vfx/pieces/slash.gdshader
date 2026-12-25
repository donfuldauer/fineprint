// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Curved cut of light for heavy blows.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform;
#include "res://vfx/pieces/piece.gdshaderinc"

void vertex() {
	BOARD_VERTEX
}

void fragment() {
	vec2 q = at;
	q.y += q.x * q.x * 0.28;
	float w = 0.16 * (1.0 - q.x * q.x) * (1.0 - progress), head = progress * 3.2 - 1.2;
	float on = smoothstep(head + 0.1, head - 0.2, q.x) * smoothstep(head - 2.4, head - 0.9, q.x);
	float d = abs(q.y) / max(w, 0.002), f = exp(-d * d * 3.0), g = exp(-abs(q.y) * 13.0) * 0.4;
	PAINT(vec4((color_a * f + color_b * g) * on * smoothstep(1.0, 0.7, abs(q.x)), 0.0))
}
