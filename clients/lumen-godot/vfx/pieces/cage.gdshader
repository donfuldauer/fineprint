// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Drum of current around a card. params.x: bars.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform;
#include "res://vfx/pieces/piece.gdshaderinc"

void vertex() {
	FLAT_VERTEX
}

void fragment() {
	float y = at.y * 0.5 + 0.5, a = at.x * 0.5 + 0.5;
	vec4 n = nz(vec2(a * 3.0, y * 0.5 + TIME * 0.6)), m = nz(vec2(a * 2.0 + TIME * 0.13, y * 0.7 - TIME * 0.4));
	float arc = smoothstep(0.08, 0.0, abs(n.r - m.g)) + smoothstep(0.03, 0.0, abs(n.g - m.r)) * 0.8;
	float bars = smoothstep(0.06, 0.02, abs(fract(a * params.x) - 0.5)) * 0.4;
	float rim = exp(-y * 14.0) + exp(-(1.0 - y) * 18.0), scan = 0.5 + 0.5 * sin(y * 90.0 - TIME * 24.0);
	float h = smoothstep(0.0, 0.05, y) * smoothstep(1.0, 0.9, y);
	PAINT(vec4(color_a * (arc * h + rim * 0.7 + bars * h * scan) + color_b * (0.1 + 0.12 * scan) * h, 0.0))
}
