// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Star-shaped burst of light. params.x: ray count.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform;
#include "res://vfx/pieces/piece.gdshaderinc"

void vertex() {
	BOARD_VERTEX
}

void fragment() {
	float r = length(at), a = atan(at.y, at.x);
	float ray = pow(nz(vec2(a / TAU * floor(params.x * 0.25), seed)).r, 3.0) * 2.2;
	float k = (1.0 - progress) * (1.0 - progress);
	float f = exp(-r * (7.0 + progress * 8.0)) + ray * pow(sat(1.0 - r / (0.35 + 0.65 * sqrt(progress))), 2.0) * k;
	f += exp(-abs(at.y) * 60.0) * pow(sat(1.0 - abs(at.x)), 3.0) * 0.9;
	PAINT(vec4((color_b * f + color_a * f * f * 0.8) * k * smoothstep(1.0, 0.7, r), 0.0))
}
