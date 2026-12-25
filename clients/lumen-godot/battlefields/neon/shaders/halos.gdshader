// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_add, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled;
// Soft blooms around lamps, which carry the glow when bloom is off. INSTANCE_CUSTOM: linear color, channel.
#include "power.gdshaderinc"
varying flat vec3 color;

void vertex() {
	float size = length(MODEL_MATRIX[0].xyz);
	color = INSTANCE_CUSTOM.rgb * power[int(INSTANCE_CUSTOM.a + 0.5)];
	vec4 at = VIEW_MATRIX * vec4(MODEL_MATRIX[3].xyz, 1.0);
	at.xyz += vec3(VERTEX.xy * size, min(size * 0.3, 0.5));
	POSITION = PROJECTION_MATRIX * at;
}

void fragment() {
	float r = length(UV * 2.0 - 1.0), k = max(0.0, 1.0 - r);
	ALBEDO = color * (k * k * k * 0.8 + 0.5 * exp(-r * r * 30.0));
}
