// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Translucent bell. params.x: erosion.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform;
#include "res://vfx/pieces/piece.gdshaderinc"

varying vec3 normal;

float line(float y, float height, float outer, float inner) { return smoothstep(outer, inner, abs(y - height)); }

void vertex() {
	at = vec2(UV.x, VERTEX.y / 1.7);
	world = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz;
	normal = normalize(mat3(MODEL_MATRIX) * NORMAL);
	POSITION = PROJECTION_MATRIX * (VIEW_MATRIX * vec4(world, 1.0));
}

void fragment() {
	vec3 look = normalize(CAMERA_POSITION_WORLD - world), n = normalize(normal);
	float face = min(abs(dot(n, look)), 1.0), rim = pow(1.0 - face, 2.4), y = at.y, a = at.x;
	float band = line(y, 0.12, 0.012, 0.004) + line(y, 0.17, 0.012, 0.004) + line(y, 0.62, 0.012, 0.004) + line(y, 0.72, 0.01, 0.003);
	float cell = fract(a * 16.0) - 0.5, arch = length(vec2(cell * 0.9, (y - 0.32) * 4.2 * (y > 0.32 ? 1.0 : 0.45)));
	band += smoothstep(0.05, 0.015, abs(arch - 0.36)) * step(0.19, y) * step(y, 0.6) * 0.8;
	band += smoothstep(0.24, 0.12, length(vec2(cell, (y - 0.67) * 9.0))) * 0.8;
	float mist = nz(vec2(a * 2.0, y * 0.7 - TIME * 0.1)).r, keep = smoothstep(params.x - 0.15, params.x + 0.15, mist * 0.8 + 0.2);
	float spec = pow(max(dot(n, normalize(normalize(vec3(-0.5, 0.8, 0.4)) + look)), 0.0), 30.0);
	float flute = 0.75 + 0.25 * sin(a * TAU * 32.0) * smoothstep(0.78, 0.7, y);
	vec3 c = color_b * (0.05 + mist * mist * 0.42) * flute + color_a * rim * 0.55 * (0.5 + mist) + color_a * band * 0.42 + vec3(1.0, 0.95, 0.85) * spec * 0.6;
	PAINT(vec4(c, 0.42 + rim * 0.3) * keep * (FRONT_FACING ? 1.0 : 0.4))
}
