// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, cull_front, depth_draw_never, shadows_disabled, fog_disabled;
// Low cloud lit from below. Drawn on the inside of a sphere, always behind everything else.
#include "haze.gdshaderinc"
varying vec3 way;

void vertex() {
	way = VERTEX;
	POSITION = PROJECTION_MATRIX * MODELVIEW_MATRIX * vec4(VERTEX, 1.0);
	POSITION.z = 1e-7 * POSITION.w;
}

void fragment() {
	vec3 d = normalize(way), c = haze_color(d.y * 130.0);
	vec2 q = d.xz / (abs(d.y) + 0.22) * 1.3 + place_time * 0.006;
	float n = fbm(q + fbm(q * 1.7)), lift = smoothstep(0.38, 0.78, n) * smoothstep(-0.05, 0.15, d.y);
	c += lift * mix(vec3(0.16, 0.05, 0.17), vec3(0.03, 0.09, 0.15), smoothstep(-0.5, 0.6, d.x)) * exp(-max(d.y, 0.0) * 1.6) * (0.8 + surge);
	ALBEDO = c;
}
