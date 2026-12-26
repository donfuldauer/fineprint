// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Soft pool of light on the table.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform;
#include "res://vfx/pieces/piece.gdshaderinc"

void vertex() {
	FLAT_VERTEX
}

void fragment() {
	float r = length(at), a = atan(at.y, at.x) / TAU;
	float n = nz(vec2(a * 2.0, r * 0.35 - TIME * 0.12) + seed).g;
	float f = pow(sat(1.0 - r), 2.2) * (0.75 + n * 0.6);
	PAINT(vec4(mix(color_b, color_a, sat(f * 1.4)) * f, 0.0))
}
