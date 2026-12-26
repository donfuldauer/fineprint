// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled, skip_vertex_transform;
// A flat disk seen at a slant, and its far side bent up over the shadow. The mesh is a quad of 2.6 x 2.6.
#include "noise.gdshaderinc"
global uniform float place_time;
uniform float feed = 0.0; // What it swallowed lately.
uniform float power = 1.0;
varying vec2 at;

void vertex() {
	at = VERTEX.xy / 1.3;
	VERTEX = MODELVIEW_MATRIX[3].xyz + vec3(VERTEX.xy, 0.35);
}

float disk(vec2 p, float inner, float outer) {
	float r = length(p), a = atan(p.y, p.x), band = smoothstep(inner, inner + 0.05, r) * smoothstep(outer, inner + 0.1, r);
	float turn = place_time * (1.6 + feed * 3.0) / (0.3 + r * 2.0);
	vec2 q = vec2(cos(a + turn), sin(a + turn)) * r;
	return band * (0.35 + 1.3 * pow(fbm(q * 5.5 + vec2(0.0, r * 9.0)), 1.6) * 1.8);
}

void fragment() {
	vec2 p = mat2(vec2(0.94, -0.34), vec2(0.34, 0.94)) * at;
	float r = length(p), lying = disk(vec2(p.x, p.y * 2.7), 0.36, 0.95), bent = disk(p * vec2(1.0, 0.94), 0.33, 0.56) * 0.75;
	float front = step(p.y, 0.0), hole = smoothstep(0.335, 0.315, r), beam = 0.85 + 0.45 * p.x / max(r, 0.2);
	vec3 hot = vec3(1.0, 0.56, 0.3), cool = vec3(0.62, 0.3, 1.0);
	vec3 c = mix(hot, cool, smoothstep(0.35, 0.85, length(vec2(p.x, p.y * 2.7)))) * lying * beam * 1.15 * (hole > 0.5 ? front : 1.0);
	c += mix(hot, cool, 0.35) * bent * beam * 0.45 * (1.0 - hole);
	c += vec3(1.0, 0.86, 0.72) * exp(-abs(r - 0.335) * 70.0) * 1.1;
	c += cool * exp(-r * 3.4) * 0.2 * (1.0 - hole);
	ALBEDO = c * power * (1.0 + feed * 0.3) * smoothstep(1.0, 0.75, r);
	ALPHA = max(hole, smoothstep(0.55, 0.3, r) * 0.5);
}
