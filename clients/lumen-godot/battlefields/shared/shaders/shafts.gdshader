// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_add, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled;
// Soft shafts of light through haze. UV across (-1..1) and along. UV2 strength and seed.
#include "noise.gdshaderinc"
global uniform float place_time;
global uniform vec3 place_sun;
uniform vec3 color : source_color = vec3(1.0, 0.84, 0.6);
uniform float amount = 1.0;

void fragment() {
	float soft = pow(max(0.0, 1.0 - UV.x * UV.x), 2.0) * smoothstep(0.0, 0.45, UV.y) * smoothstep(1.0, 0.7, UV.y);
	float streak = 0.45 + 0.55 * vnoise(vec2(UV.x * 4.0 + UV2.y * 9.0, place_time * 0.12 + UV2.y));
	float dust = 0.75 + 0.5 * vnoise(vec2(UV.x * 6.0 + 20.0, UV.y * 5.0 + place_time * 0.09) + 40.0);
	ALBEDO = color * place_sun * soft * streak * dust * UV2.x * amount;
}
