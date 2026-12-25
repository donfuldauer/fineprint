// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled;
// Falling water as a curtain. UV.y runs up, as in the web version.
#include "noise.gdshaderinc"
global uniform float place_time;
global uniform vec3 place_sun;
uniform vec3 tint : source_color = vec3(0.87, 0.83, 0.75);

void fragment() {
	float y = 1.0 - UV.y, fall = y - place_time * 0.42;
	float n = vnoise(vec2(UV.x * 16.0, fall * 5.0) + 90.0) * 0.5 + vnoise(vec2(UV.x * 44.0, fall * 9.0 - place_time * 0.2) + 200.0) * 0.32 + vnoise(vec2(UV.x * 5.0, fall * 2.2) + 300.0) * 0.3;
	float edge = smoothstep(0.0, 0.14 + 0.05 * n, UV.x) * smoothstep(1.0, 0.86 - 0.05 * n, UV.x);
	ALBEDO = tint * mix(0.55, 1.35, smoothstep(0.35, 0.85, n)) * place_sun;
	ALPHA = (edge * smoothstep(0.30, 0.72, n + y * 0.12) * 0.85 + edge * 0.30) * smoothstep(1.0, 0.86, y);
}
