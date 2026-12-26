// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_add, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled;
// One slanted streak. The mesh is a unit quad. INSTANCE_CUSTOM.x: 0 light drop, 1 heavy drop.
uniform vec3 slant = vec3(-0.09, 1.0, 0.02);
uniform vec3 color = vec3(0.36, 0.52, 0.72); // Linear.
uniform float amount = 0.3;
varying float strength;

void vertex() {
	vec3 at = MODEL_MATRIX[3].xyz, way = normalize(slant), side = normalize(cross(way, CAMERA_POSITION_WORLD - at));
	strength = smoothstep(3.0, 7.0, distance(at, CAMERA_POSITION_WORLD)) * (0.35 + 0.65 * INSTANCE_CUSTOM.x);
	at += way * VERTEX.y * (0.55 + INSTANCE_CUSTOM.x * 0.6) + side * VERTEX.x * 0.016;
	POSITION = PROJECTION_MATRIX * VIEW_MATRIX * vec4(at, 1.0);
}

void fragment() {
	float x = max(0.0, 1.0 - abs(UV.x - 0.5) * 2.0);
	ALBEDO = color * x * smoothstep(0.0, 0.7, UV.y) * smoothstep(1.0, 0.9, UV.y) * strength * amount;
}
