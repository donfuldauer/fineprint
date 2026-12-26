// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_add, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled;
// Curtains of light, all in one mesh. UV: along the curtain (each starts at a multiple of ten), and up.
#include "void.gdshaderinc"
#include "noise.gdshaderinc"

void vertex() {
	float k = UV.x * 9.0;
	VERTEX += vec3(sin(place_time * 0.23 + k) * 1.4 * (0.4 + UV.y), sin(place_time * 0.31 + k * 0.7) * 0.8, cos(place_time * 0.19 + k * 1.3) * 1.8);
}

void fragment() {
	float k = fract(UV.x), y = UV.y;
	float rays = fbm(vec2(UV.x * 46.0 + place_time * 0.16, y * 0.8 - place_time * 0.05)) * 0.65 + vnoise(vec2(UV.x * 170.0 - place_time * 0.3, y * 0.6)) * 0.35;
	float drift = 0.45 + 0.75 * vnoise(vec2(UV.x * 7.0 - place_time * 0.14, 3.0));
	float body = smoothstep(0.0, 0.16, y + 0.05 * rays) * pow(max(1.0 - y, 0.0), 1.9) * smoothstep(0.0, 0.16, k) * smoothstep(1.0, 0.84, k);
	vec3 c = mix(vec3(0.1, 0.95, 0.78), vec3(0.5, 0.22, 1.0), smoothstep(0.03, 0.55, y));
	c = mix(c, vec3(1.0, 0.3, 0.65), smoothstep(0.5, 1.0, y) * 0.6);
	c += vec3(0.3, 1.0, 0.9) * exp(-abs(y - 0.12) * 20.0) * 0.4;
	ALBEDO = c * body * pow(rays, 1.7) * drift * 0.8 * (1.0 + swell * 1.8) * (1.0 - eclipse * 0.7);
}
