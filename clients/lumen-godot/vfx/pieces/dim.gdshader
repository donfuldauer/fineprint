// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Darkens the picture toward color_b except around the node. params.x: clear radius, half the picture height is 1.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform, depth_test_disabled;
#include "res://vfx/pieces/piece.gdshaderinc"

varying flat vec2 focus;
varying flat float aspect;

void vertex() {
	vec4 clip = PROJECTION_MATRIX * (VIEW_MATRIX * vec4(MODEL_MATRIX[3].xyz, 1.0));
	focus = clip.xy / clip.w;
	aspect = abs(PROJECTION_MATRIX[1][1] / PROJECTION_MATRIX[0][0]);
	at = centred(UV);
	POSITION = vec4(at, 0.5, 1.0);
}

void fragment() {
	float r = length((at - focus) * vec2(aspect, 1.0));
	PAINT(vec4(color_b, 1.0) * mix(1.0, smoothstep(params.x * 0.35, params.x * 1.5, r), step(0.001, params.x)))
}
