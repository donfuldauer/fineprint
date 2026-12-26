// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_add, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled, skip_vertex_transform;
// Soft light painted around everything that glows. It carries the glow when bloom is off.
// VERTEX middle, UV corner, UV2 and CUSTOM0.x color (linear), CUSTOM0.y the entry of `power`, CUSTOM0.z size.
uniform float power[5]; // Table, rim, orrery, black hole, comet. Meridian writes them.
varying vec2 at;
varying vec3 light;

void vertex() {
	at = UV * 2.0 - 1.0;
	light = vec3(UV2, CUSTOM0.x) * power[int(CUSTOM0.y + 0.5)];
	VERTEX = (MODELVIEW_MATRIX * vec4(VERTEX, 1.0)).xyz + vec3((UV - 0.5) * CUSTOM0.z, min(CUSTOM0.z * 0.3, 0.5));
}

void fragment() {
	float r = length(at), k = max(0.0, 1.0 - r);
	ALBEDO = light * (k * k * k * 0.8 + 0.5 * exp(-r * r * 30.0));
}
