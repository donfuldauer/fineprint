// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Winged apparition from the painted sheet. progress is the wing beat, params.x: erosion.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform;
#include "res://vfx/pieces/piece.gdshaderinc"

/// R body, G bright lines, B soft glow, A inner shade.
uniform sampler2D map : filter_linear_mipmap;

void vertex() {
	at = upright(UV);
	vec3 p = VERTEX;
	float x = abs(p.x), beat = sin(progress - x * 1.5);
	p.z += (beat * 0.42 + 0.12) * pow(x, 1.6) + sin(progress * 0.7 + p.y * 5.0) * 0.05 * max(0.0, -p.y);
	p.x *= 1.0 - 0.1 * beat * x;
	p.x += sin(progress * 0.6 + p.y * 3.0) * 0.06 * max(0.0, -p.y - 0.2);
	world = (MODEL_MATRIX * vec4(p, 1.0)).xyz;
	POSITION = PROJECTION_MATRIX * (VIEW_MATRIX * vec4(world, 1.0));
}

void fragment() {
	vec4 t = texture(map, upright(at));
	float n = nz(at * vec2(1.1, 0.8) + vec2(0.0, TIME * 0.22)).r, veil = nz(at * vec2(0.5, 1.4) - vec2(0.0, TIME * 0.12)).b;
	float keep = smoothstep(params.x - 0.2, params.x + 0.15, n * 0.85 + 0.15 - (1.0 - smoothstep(0.0, 0.32, at.y)) * 0.35 + 0.2);
	float body = t.r, rim = body * smoothstep(1.0, 0.45, t.b), drift = 0.45 + 0.75 * n;
	vec3 c = color_b * body * (0.1 + veil * veil * 0.55) + color_a * rim * 0.42 * drift + color_a * t.g * 0.34 * drift;
	c += color_b * (t.b * 0.5 + t.a * 0.25) * (1.0 - body);
	PAINT(vec4(c, body * 0.72) * keep)
}
