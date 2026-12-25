// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// What everything beyond the deck shares: the clock, the state of the mains, and a glowing fog that
// towers sink into. The script of the city writes surge, warm and dark.
#include "noise.gdshaderinc"
global uniform float place_time;
group_uniforms city;
uniform float surge = 0.0; // Lights flare up.
uniform float warm : hint_range(0.0, 1.0) = 0.0; // The fog turns red.
uniform float dark : hint_range(0.0, 1.0) = 0.04; // Share of the city that has lost power.
group_uniforms;

vec3 haze_color(float y) {
	vec3 low = mix(vec3(0.34, 0.075, 0.26), vec3(0.42, 0.13, 0.12), warm);
	vec3 c = mix(low, vec3(0.03, 0.085, 0.19), smoothstep(-55.0, 6.0, y));
	c = mix(c, vec3(0.012, 0.022, 0.06), smoothstep(4.0, 60.0, y));
	return c * (0.75 + 0.55 * surge);
}
vec3 haze(vec3 c, vec3 at, vec3 eye) {
	float d = distance(at, eye), f = 1.0 - exp(-pow(d * 0.0158, 1.6));
	f = max(f, smoothstep(-22.0, -62.0, at.y) * 0.62);
	return mix(c, haze_color(at.y), clamp(f, 0.0, 0.94));
}
