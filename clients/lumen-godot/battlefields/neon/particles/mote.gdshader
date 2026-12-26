// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled;
// How a particle of emit.gdshader looks. The mesh is a unit quad. COLOR: linear color, seed.
// INSTANCE_CUSTOM: travel during the last moment, share of its life.
#include "res://battlefields/neon/shaders/noise.gdshaderinc"
uniform int style : hint_enum("Spark", "Puff", "Glow") = 0;
varying flat vec4 look;
varying flat float k;

void vertex() {
	look = COLOR;
	k = INSTANCE_CUSTOM.w;
	vec3 at = MODEL_MATRIX[3].xyz;
	float size = length(MODEL_MATRIX[0].xyz);
	vec4 seen = VIEW_MATRIX * vec4(at, 1.0);
	if (style == 0) {
		vec2 way = seen.xy - (VIEW_MATRIX * vec4(at - INSTANCE_CUSTOM.xyz, 1.0)).xy;
		float travel = length(way);
		way = travel > 1e-5 ? way / travel : vec2(1.0, 0.0);
		seen.xy += way * VERTEX.x * (travel + size) * step(1e-6, size) + vec2(-way.y, way.x) * VERTEX.y * size;
	} else seen.xy += VERTEX.xy * size;
	POSITION = PROJECTION_MATRIX * seen;
}

void fragment() {
	vec2 at = UV * 2.0 - 1.0;
	float r = length(at), fade = clamp(1.0 - k, 0.0, 1.0), a = 0.0, seed = look.a;
	vec3 c = look.rgb;
	if (style == 0) c *= exp(-r * r * 4.0) * fade * smoothstep(1.0, 0.7, r);
	else if (style == 1) {
		float n = vnoise(at * 2.2 + seed * 40.0 + k) * 0.6 + vnoise(at * 5.0 - seed * 30.0 - k) * 0.4;
		a = smoothstep(1.0, 0.15, r + (n - 0.5) * 0.9) * smoothstep(0.0, 0.12, k) * fade * fade * 0.34;
		c *= a * (0.75 + 0.25 * at.y + n * 0.3);
	} else c *= (exp(-r * r * 9.0) + 0.25 * exp(-r * r * 2.5)) * smoothstep(1.0, 0.6, r) * fade * smoothstep(0.0, 0.06, k);
	ALBEDO = c;
	ALPHA = a;
}
