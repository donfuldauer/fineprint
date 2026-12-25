// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, cull_disabled, shadows_disabled, fog_disabled;
// Tracery and jewel glass of the great window. It glows from inside.
#include "wrapped_noise.gdshaderinc"
global uniform float place_time;
uniform float surge = 0.0; // Extra light, 0 calm.

float ring(float r, float at, float w) { return smoothstep(w, w * 0.6, abs(r - at)); }

void fragment() {
	vec2 p = UV * 2.0 - 1.0;
	float r = length(p), a = atan(p.x, p.y);
	if (r > 1.0) discard;
	float t = TAU / 12.0, b = mod(a + t * 0.5, t) - t * 0.5, i = mod(floor((a + t * 0.5) / t), 12.0);
	vec2 l = r * vec2(sin(b), cos(b));
	float half_width = 0.135 * smoothstep(0.22, 0.62, l.y), top = max(l.y - 0.62, 0.0) / 0.16;
	float petal = max(abs(l.x) - half_width * sqrt(max(0.0, 1.0 - top * top)), l.y - 0.78);
	float b2 = mod(a, t) - t * 0.5, eye = length(r * vec2(sin(b2), cos(b2)) - vec2(0.0, 0.83)) - 0.095;
	// Lead between the panes.
	float lead = max(max(ring(r, 0.96, 0.05), ring(r, 0.235, 0.028)), max(smoothstep(0.022, 0.008, abs(petal)) * step(0.22, r), smoothstep(0.020, 0.008, abs(eye))));
	if (r < 0.235) lead = max(lead, smoothstep(0.012, 0.004, abs(mod(a, TAU / 8.0) - TAU / 16.0) * r));
	lead = max(lead, smoothstep(0.010, 0.004, abs(l.x)) * step(petal, 0.0) * step(0.24, r));
	lead = max(lead, smoothstep(0.012, 0.005, abs(fract(r * 9.0) - 0.5) / 9.0) * step(petal, 0.0) * step(0.3, r));
	const vec3 RUBY = vec3(1.0, 0.07, 0.07), GOLD = vec3(1.0, 0.52, 0.12), VIOLET = vec3(0.42, 0.14, 0.95), BLUE = vec3(0.12, 0.30, 1.0);
	float n = hash1(floor(vec2(i * 7.0 + sign(l.x) * 2.0, r * 9.0 + 0.5)) + 9.0);
	vec3 c = petal < 0.0 ? mix(mod(i, 2.0) > 0.5 ? RUBY : VIOLET, GOLD, step(0.72, n)) : (eye < 0.0 ? GOLD : mix(BLUE, VIOLET, 0.35));
	if (r < 0.235) c = mix(GOLD, RUBY, step(0.5, fract(a / TAU * 4.0)));
	float inner = 0.62 + 0.55 * wrapped_fbm(p * 5.0 + vec2(place_time * 0.05, 0.0), 3) + 0.35 * (1.0 - r);
	c *= inner * (0.75 + 0.55 * n) * (0.92 + 0.07 * sin(place_time * 1.7) + surge * 1.8);
	ALBEDO = mix(c, vec3(0.030, 0.024, 0.036), lead);
}
