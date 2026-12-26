// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Broken table with light from below. progress opens it, params.x: heat.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform;
#include "res://vfx/pieces/piece.gdshaderinc"

/// R crack, G wide glow, B plate shade, A narrow glow.
uniform sampler2D map : filter_linear_mipmap;

void vertex() {
	FLAT_VERTEX
}

void fragment() {
	vec2 q = upright(at * 0.5 + 0.5);
	float r = length(at);
	vec4 t = texture(map, q), deep = texture(map, q - vec2(0.0, 0.009));
	float edge = progress * 1.15 + (t.b - 0.5) * 0.3, on = smoothstep(edge, edge - 0.14, r);
	float line = smoothstep(0.35, 0.7, t.r) * on, wall = line * (1.0 - smoothstep(0.35, 0.7, deep.r));
	float pulse = 0.8 + 0.3 * nz(at * 0.4 - TIME * 0.25).r, heat = params.x * pulse;
	float cool = smoothstep(0.05, 0.9, heat);
	vec3 c = mix(color_b, color_a, smoothstep(0.0, 0.5, deep.r * (1.0 - r * 0.5)) * cool) * line * heat * (0.3 + 0.7 * cool);
	c = mix(c, color_b * 0.25 * heat, wall * 0.7);
	float spill = (t.a * 0.35 + t.g * 0.4) * on * (1.0 - line);
	c += color_b * spill * heat * 0.42;
	float dark = line * 0.95 + (t.a * 0.5 + t.g * 0.25) * on * (1.0 - heat * 0.35);
	PAINT(vec4(c, sat(dark)) * smoothstep(1.0, 0.8, r))
}
