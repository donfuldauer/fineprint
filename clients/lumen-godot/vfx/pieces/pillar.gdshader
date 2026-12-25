// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Shaft of light that turns around its upright axis. The origin is the base, scale x is half the width.
// params: base width, top width, dust.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform;
#include "res://vfx/pieces/piece.gdshaderinc"

void vertex() {
	at = vec2(UV.x * 2.0 - 1.0, 1.0 - UV.y);
	vec3 base = MODEL_MATRIX[3].xyz, axis = MODEL_MATRIX[1].xyz;
	vec3 side = normalize(cross(axis, CAMERA_POSITION_WORLD - base) + vec3(1e-4, 0.0, 0.0)) * length(MODEL_MATRIX[0].xyz);
	world = base + axis * at.y + side * at.x * mix(params.x, params.y, at.y);
	POSITION = PROJECTION_MATRIX * (VIEW_MATRIX * vec4(world, 1.0));
}

void fragment() {
	float d = abs(at.x), y = at.y;
	float beam = pow(sat(1.0 - d), 1.8), core = exp(-d * d * 22.0);
	float n = nz(vec2(at.x * 0.35 + seed, y * 0.4 - TIME * 0.22)).r, rays = nz(vec2(at.x * 0.6 + seed + TIME * 0.025, 0.3)).r;
	float f = beam * (0.4 + rays * 0.9) * mix(1.0, n * 1.6, params.z);
	float h = smoothstep(1.0, 0.15, y) * smoothstep(0.0, 0.16, y - (1.0 - sqrt(max(0.0, 1.0 - d * d))) * 0.05);
	PAINT(vec4((color_b * f * 0.7 + color_a * (f * f * 0.35 + core * 0.16)) * h, 0.0))
}
