// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode cull_back;
#include "back.gdshaderinc"

vec3 trim_color() { return vec3(0.95, 0.68, 0.28); }
float groove(vec2 p) {
	float r = length(p), a = atan(p.y, p.x), rays = 32.0;
	float k = abs(fract(a / 6.2831853 * rays) - 0.5) * 2.0;
	float sun = smoothstep(0.1, 0.9, k) * smoothstep(0.22, 0.27, r);
	float guilloche = 0.5 + 0.5 * sin(r * 190.0 + 5.0 * sin(a * 16.0));
	sun += 0.16 * sin(r * 150.0 + abs(k) * 5.0) * smoothstep(0.3, 0.7, k) * smoothstep(0.24, 0.3, r);
	return mix(sun, guilloche * 0.5, smoothstep(0.235, 0.205, r)) ;
}
void sleeve(vec2 p, vec2 slope, vec3 vw, View view, inout Surface made) {
	BEGIN(p)
	float d = mark(p), m = cover(d), ed = edge(p), r = length(p), t = card_time;
	float e = 0.0024, o = groove(p);
	vec3 n = normalize(vec3((o - groove(p + vec2(e, 0.0))) * 1.3, (o - groove(p + vec2(0.0, e))) * 1.3, 1.0));
	float a = atan(p.y, p.x) / 6.2831853 * 32.0;
	float odd = step(0.5, fract(floor(a + 0.0) * 0.5));
	// Alternating rays: burnished gold and night-blue enamel.
	float enamel = odd * smoothstep(0.25, 0.262, r) * smoothstep(0.066, 0.072, ed);
	vec2 brush = vec2(atan(p.y, p.x) * 2.0, r * 0.25);
	float hair = noise(brush).g;
	vec3 nw = world(n);
	float gleam = studio(nw, vw), sweep = pow(0.5 + 0.5 * sin(atan(p.y, p.x) * 2.0 + slope.x * 5.0 - slope.y * 4.0 + t * 0.35), 5.0);
	vec3 gold = mix(vec3(0.3, 0.12, 0.022), vec3(1.0, 0.62, 0.17), sat(gleam * 0.42 + hair * 0.26 + sweep * 0.6 - 0.1));
	vec3 blue = mix(vec3(0.012, 0.022, 0.07), vec3(0.05, 0.1, 0.24), sat(gleam * 0.4 + sweep * 0.5)) + 0.05 * sweep;
	made.albedo = mix(gold * (0.5 + 0.3 * gleam), blue, enamel);
	made.albedo *= mix(0.45, 1.0, smoothstep(0.0, 0.1, ed)) * (0.62 + 0.45 * o);
	made.glow = vec3(1.0, 0.7, 0.3) * pow(sweep, 3.0) * (1.0 - enamel) * 0.28 * smoothstep(0.75, 0.2, r);
	vec3 k = mark_normal(p, 1.8);
	made.albedo *= 1.0 - 0.8 * smoothstep(0.022, 0.0, d);
	made.glow *= smoothstep(0.0, 0.02, d);
	made.albedo = mix(made.albedo, vec3(1.0, 0.76, 0.38) * (0.12 + 0.8 * studio(world(k), vw)), m);
	made.glow += vec3(1.0, 0.72, 0.3) * smoothstep(0.034, 0.0, r) * (1.2 + 0.5 * sin(t * 1.6));
	made.rough = 0.3; made.metal = 0.35;
	made.normal = normalize(mix(n, k, m));
}
#include "back_main.gdshaderinc"
