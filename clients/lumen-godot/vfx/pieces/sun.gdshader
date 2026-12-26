// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// The carved sun. progress is the heat of its inlay.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform;
#include "res://vfx/pieces/piece.gdshaderinc"

/// R height, G inlay that glows, B its halo, A mask.
uniform sampler2D map : filter_linear_mipmap;

float height(vec2 q) { return texture(map, upright(q)).r; }

void vertex() {
	FLAT_VERTEX
}

void fragment() {
	vec2 q = at * 0.5 + 0.5, e = vec2(1.0 / 512.0, 0.0);
	vec4 t = texture(map, upright(q));
	float hx = height(q + e.xy) - height(q - e.xy), hy = height(q + e.yx) - height(q - e.yx);
	float wear = nz(at * 0.7 + seed).r, fine = nz(at * 1.9).a;
	vec3 n = normalize(vec3(-hx * 5.0 - (wear - 0.5) * 0.3, -hy * 5.0 - (fine - 0.5) * 0.35, 1.0));
	vec3 l = normalize(vec3(-0.5, 0.65, 0.55)), h = normalize(l + vec3(0.0, 0.0, 1.0));
	vec3 gold = mix(vec3(0.42, 0.18, 0.05), vec3(1.0, 0.6, 0.2), smoothstep(0.2, 0.75, wear) * 0.6 + t.r * 0.4);
	vec3 c = gold * (0.16 + max(dot(n, l), 0.0) * 0.85) + vec3(1.0, 0.75, 0.42) * pow(max(dot(n, h), 0.0), 26.0) * 0.9;
	c *= 0.55 + t.r * 0.6;
	c += color_a * t.g * progress * 1.2 + color_b * t.b * progress * 0.55;
	c += color_b * pow(sat(1.0 - length(at) * 1.25), 2.0) * progress * 0.7;
	PAINT(vec4(c * t.a, t.a))
}
