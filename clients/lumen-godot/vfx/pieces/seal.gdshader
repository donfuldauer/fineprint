// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Turning seal of light. progress draws it, params.x: symmetry, params.y: line width.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform;
#include "res://vfx/pieces/piece.gdshaderinc"

float ring(float r, float at_radius, float w) { return exp(-squared((r - at_radius) / w)); }

void vertex() {
	FLAT_VERTEX
}

void fragment() {
	float r = length(at), a = atan(at.y, at.x), w = params.y > 0.0 ? params.y : 0.012, n = max(params.x, 3.0);
	float draw = smoothstep(0.0, 0.03, progress * 1.05 - fract((a + seed) / TAU));
	float f = ring(r, 0.9, w) + ring(r, 0.84, w * 0.6) * 0.8 + ring(r, 0.52, w * 0.8);
	float a1 = a + TIME * 0.7, k1 = fract(a1 * n * 2.0 / TAU);
	f += smoothstep(0.42, 0.46, k1) * smoothstep(0.58, 0.54, k1) * smoothstep(0.855, 0.865, r) * smoothstep(0.885, 0.875, r);
	float a2 = a - TIME * 0.5, best = 9.0;
	for (int i = 0; i < 2; i++) {
		float q = TAU / n, b = mod(a2 + float(i) * q * 0.5, q) - q * 0.5;
		best = min(best, abs(r * cos(b) - 0.82 * cos(q * 0.5)));
	}
	f += exp(-squared(best / (w * 0.7))) * step(r, 0.83) * step(0.5, r);
	float dots = length(vec2((fract(a2 * n / TAU) - 0.5) * TAU / n * r, r - 0.67));
	f += smoothstep(w * 2.6, w * 1.8, dots) + exp(-dots * 26.0) * 0.25;
	float haze = pow(sat(1.0 - abs(r - 0.7) * 3.0), 2.0) * 0.12;
	PAINT(vec4((color_a * f + color_b * (haze + f * 0.3)) * draw, 0.0))
}
