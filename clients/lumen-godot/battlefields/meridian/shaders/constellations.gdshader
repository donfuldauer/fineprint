// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_add, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled, skip_vertex_transform;
// Invented constellations: stars, and links as thin ribbons of constant width on the screen.
// VERTEX first end, UV corner, UV2 and CUSTOM0.x second end, CUSTOM0.y 1 for a star, CUSTOM0.z seed.
#include "void.gdshaderinc"
varying vec2 at;
varying float kind;
varying float seed;

void vertex() {
	at = UV;
	kind = CUSTOM0.y;
	seed = CUSTOM0.z;
	vec3 a = (MODELVIEW_MATRIX * vec4(VERTEX, 1.0)).xyz, b = (MODELVIEW_MATRIX * vec4(UV2, CUSTOM0.x, 1.0)).xyz;
	float px = -a.z * 0.0011;
	if (kind > 0.5) VERTEX = a + vec3((UV - 0.5) * px * 26.0, 0.0);
	else {
		vec2 d = normalize(b.xy - a.xy);
		VERTEX = mix(a, b, 0.06 + UV.x * 0.88);
		VERTEX.xy += vec2(-d.y, d.x) * (UV.y - 0.5) * px * 4.0;
	}
}

void fragment() {
	float a;
	vec3 c = mix(vec3(0.5, 0.78, 1.0), vec3(1.0, 0.85, 0.6), chart * 0.6);
	if (kind > 0.5) {
		float r = length(at * 2.0 - 1.0);
		a = (exp(-r * r * 40.0) * 2.4 + exp(-r * 6.0) * 0.4 * smoothstep(1.0, 0.5, r)) * (0.8 + 0.2 * sin(place_time * 1.3 + seed));
	} else {
		float run = fract(at.x - place_time * 0.18 + seed * 0.21);
		a = max(0.0, 1.0 - abs(at.y * 2.0 - 1.0)) * (0.2 + 0.5 * pow(run, 8.0));
	}
	ALBEDO = c * a * (0.75 + chart * 3.2);
}
