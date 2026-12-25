// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, cull_front, shadows_disabled, fog_disabled;
// Low sun, haze and slow clouds on the inside of a dome.
#include "../../shared/shaders/noise.gdshaderinc"
varying vec3 direction;

vec3 sky(vec3 d) {
	vec3 sun = normalize(vec3(-0.385, 0.205, -0.90));
	float up = max(d.y, 0.0), s = max(dot(d, sun), 0.0);
	vec3 c = mix(vec3(0.98, 0.52, 0.20), vec3(0.50, 0.54, 0.42), smoothstep(0.0, 0.26, up));
	c = mix(c, vec3(0.07, 0.22, 0.30), smoothstep(0.10, 0.62, up));
	c += vec3(1.5, 0.75, 0.22) * pow(s, 6.0) * 0.45 + vec3(1.0, 0.6, 0.27) * pow(s, 70.0) + vec3(2.4, 1.7, 0.8) * smoothstep(0.9988, 0.9994, s);
	vec2 q = d.xz / (up + 0.22);
	float cloud = smoothstep(0.50, 0.78, fbm(q * 1.3 + vec2(30.0, 60.0), 5)) * smoothstep(0.02, 0.18, up) * smoothstep(1.0, 0.5, up);
	c = mix(c, vec3(1.35, 0.92, 0.55) * (0.65 + 0.9 * pow(s, 3.0)), cloud * 0.55);
	// Below the horizon: warm bounce from leaves and limestone.
	return mix(c, vec3(0.13, 0.12, 0.05), smoothstep(0.02, -0.25, d.y));
}

void vertex() { direction = VERTEX; }
void fragment() { ALBEDO = sky(normalize(direction)); }
