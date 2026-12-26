// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled, skip_vertex_transform;
// Draws what spray.gdshader moves. The mesh is a quad of 1 x 1.
// INSTANCE_CUSTOM: share of its life, seed, size, size at the end of life.
#include "../shaders/noise.gdshaderinc"
uniform int kind : hint_enum("Spark", "Puff", "Glow", "Ring") = 0; // Streak, soft cloud, round mote, circle on the ground.
instance uniform vec3 tint = vec3(1.0); // Linear, may exceed 1.
varying vec2 at;
varying vec3 color;
varying float aged;
varying float seed;

void vertex() {
	vec2 corner = VERTEX.xy;
	at = corner * 2.0;
	color = COLOR.rgb * tint;
	aged = INSTANCE_CUSTOM.x;
	seed = INSTANCE_CUSTOM.y;
	float size = INSTANCE_CUSTOM.z * mix(1.0, INSTANCE_CUSTOM.w, kind == 0 ? aged : 1.0 - (1.0 - aged) * (1.0 - aged));
	vec3 middle = MODEL_MATRIX[3].xyz;
	if (aged < 0.0 || aged > 1.0) size = 0.0;
	if (kind == 3) VERTEX = (VIEW_MATRIX * vec4(middle + vec3(corner.x, 0.0, corner.y) * size, 1.0)).xyz;
	else {
		VERTEX = (VIEW_MATRIX * vec4(middle, 1.0)).xyz;
		if (kind == 0 && size > 0.0) {
			vec2 way = (VIEW_MATRIX * vec4(MODEL_MATRIX[0].xyz, 0.0)).xy;
			float far = length(way);
			way = far > 1e-5 ? way / far : vec2(1.0, 0.0);
			VERTEX.xy += way * corner.x * (far + size) + vec2(-way.y, way.x) * corner.y * size;
		} else VERTEX.xy += corner * size;
	}
}

void fragment() {
	float r = length(at), fade = 1.0 - aged, a = 0.0;
	vec3 c;
	if (kind == 0) c = color * exp(-r * r * 4.0) * fade * smoothstep(1.0, 0.7, r);
	else if (kind == 1) {
		float n = vnoise(at * 2.2 + seed * 40.0 + aged) * 0.6 + vnoise(at * 5.0 - seed * 30.0 - aged) * 0.4;
		a = smoothstep(1.0, 0.15, r + (n - 0.5) * 0.9) * smoothstep(0.0, 0.12, aged) * fade * fade * 0.34;
		c = color * a * (0.75 + 0.25 * at.y + n * 0.3);
	} else if (kind == 2) c = color * (exp(-r * r * 9.0) + 0.25 * exp(-r * r * 2.5)) * smoothstep(1.0, 0.6, r) * fade * smoothstep(0.0, 0.06, aged);
	else {
		float w = mix(0.16, 0.03, aged);
		c = color * smoothstep(w, 0.0, abs(r - 0.94 + w)) * fade * fade;
	}
	ALBEDO = c;
	ALPHA = a;
}
