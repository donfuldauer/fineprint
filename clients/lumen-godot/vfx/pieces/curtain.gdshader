// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Upright sheet of aurora light with slow folds.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform;
#include "res://vfx/pieces/piece.gdshaderinc"

void vertex() {
	at = centred(UV);
	world = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz;
	world.z += sin(at.x * 7.0 + TIME * 5.0) * 0.28 + sin(at.x * 17.0 - TIME * 7.0 + seed * 9.0) * 0.13 + at.x * at.x * 1.1;
	POSITION = PROJECTION_MATRIX * (VIEW_MATRIX * vec4(world, 1.0));
}

void fragment() {
	float y = at.y * 0.5 + 0.5, x = at.x;
	float folds = nz(vec2(x * 1.6 + seed, TIME * 0.05)).r, fine = nz(vec2(x * 5.0, y * 0.25 - TIME * 0.5)).r, vein = nz(vec2(x * 2.0, y * 0.5 - TIME * 0.35)).b;
	float h = pow(sat(1.0 - y), 1.4) * (0.4 + folds * 1.1);
	float f = h * (0.35 + fine * 0.8) + vein * h * 0.5, foot = exp(-y * 26.0);
	PAINT(vec4(color_b * f * 0.7 + color_a * (f * f * f * 0.35 + foot * 0.75 * (0.4 + fine)), f * 0.12) * smoothstep(1.0, 0.75, abs(x)))
}
