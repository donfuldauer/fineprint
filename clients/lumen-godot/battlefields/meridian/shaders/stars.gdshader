// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_add, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled, skip_vertex_transform;
// Stars at many depths, so the abyss slides when the camera sways. Every vertex sits at the middle of its star.
// UV corner. UV2 size and first number, CUSTOM0 second number, 1 for a big one, rank.
#include "void.gdshaderinc"
uniform float shown = 1300.0; // How many there are.
varying vec2 at;
varying vec3 light;
varying float big;

void vertex() {
	vec2 corner = UV - 0.5;
	at = corner * 2.0;
	big = CUSTOM0.y;
	float twinkle = 0.62 + 0.38 * sin(place_time * (0.6 + UV2.y * 2.2) + CUSTOM0.x * 40.0);
	light = mix(mix(vec3(0.55, 0.8, 1.0), vec3(0.8, 0.65, 1.0), step(0.5, UV2.y)), vec3(1.0, 0.75, 0.55), step(0.82, CUSTOM0.x)) * twinkle * (1.5 + swell * 2.0);
	VERTEX = (MODELVIEW_MATRIX * vec4(VERTEX, 1.0)).xyz;
	VERTEX.xy += corner * max(UV2.x, -VERTEX.z * 0.0035) * (1.0 + big) * step(CUSTOM0.z + 0.5, shown);
}

void fragment() {
	float r = length(at), c = exp(-r * r * 14.0) + 0.12 * exp(-r * 4.0) * smoothstep(1.0, 0.5, r);
	vec2 a = abs(at);
	c += big * (exp(-a.x * 30.0) * exp(-a.y * 4.5) + exp(-a.y * 30.0) * exp(-a.x * 4.5)) * 0.8 * smoothstep(1.0, 0.6, r);
	ALBEDO = light * c;
}
