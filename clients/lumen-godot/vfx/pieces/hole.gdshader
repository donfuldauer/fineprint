// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Bent light around an unlit star. params: tilt of the disc x and y, veil, turn. progress is the heat of the disc.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform, depth_test_disabled;
#include "res://vfx/pieces/piece.gdshaderinc"

void vertex() {
	BOARD_VERTEX
}

void fragment() {
	vec2 q = at * 6.4;
	float R = length(q), edge = smoothstep(6.4, 5.0, R);
	vec3 axis = normalize(vec3(params.xy, 1.0));
	vec3 p = vec3(q, 9.0), v = vec3(0.0, 0.0, -1.0), h = cross(p, v), col = vec3(0.0);
	float h2 = dot(h, h), trans = 1.0, hole = 0.0, seen = 0.0;
	vec3 e1 = normalize(cross(axis, vec3(0.0, 1.0, 0.0))), e2 = cross(axis, e1);
	for (int i = 0; i < 54; i++) {
		float r = length(p);
		if (r < 1.0) { hole = 1.0; break; }
		if (r > 14.0) break;
		float ds = clamp((r - 0.7) * 0.22, 0.05, 1.1);
		v -= 1.5 * h2 * p / (r * r * r * r * r) * ds;
		vec3 np = p + v * ds;
		float d0 = dot(p, axis), d1 = dot(np, axis);
		if (d0 * d1 < 0.0 && seen < 2.0) {
			seen += 1.0;
			vec3 c = mix(p, np, d0 / (d0 - d1));
			float rr = length(c);
			if (rr > 1.7 && rr < 5.6) {
				float x = dot(c, e1), y = dot(c, e2), a = atan(y, x) / TAU, spin = TIME * 1.5 / pow(rr, 1.5);
				float n = nz(vec2(a * 2.0 + spin, rr * 0.22 + seed)).r * 0.65 + nz(vec2(a * 5.0 + spin * 2.0, rr * 0.7)).a * 0.35;
				float dens = smoothstep(1.7, 2.1, rr) * smoothstep(5.6, 2.8, rr) * smoothstep(0.18, 0.75, n + 0.25 * smoothstep(3.6, 2.0, rr));
				float hot = smoothstep(4.6, 1.8, rr), beam = 1.0 + 0.55 * dot(normalize(cross(axis, c)), vec3(-1.0, 0.0, 0.0));
				vec3 em = mix(color_b, color_a, hot * hot) * (0.1 + hot * hot * 0.42) * beam;
				col += trans * em * dens * progress;
				trans *= 1.0 - dens * 0.55 * min(progress, 1.0);
			}
		}
		p = np;
	}
	float veil = exp(-max(R - 1.6, 0.0) * 0.75) * 0.8;
	PAINT(vec4(col, max(hole, max(1.0 - trans, veil * params.z))) * edge)
}
