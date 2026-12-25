// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode cull_back;
#include "back.gdshaderinc"

vec3 trim_color() { return vec3(0.75, 0.8, 0.9); }
void sleeve(vec2 p, vec2 slope, vec3 vw, View view, inout Surface made) {
	BEGIN(p)
	float t = card_time, d = mark(p), m = cover(d), ed = edge(p);
	// Kaleidoscope of folded triangles.
	vec2 q = p;
	float r = length(q), a = atan(q.y, q.x);
	a = abs(mod(a + 0.3926991, 0.7853982) - 0.3926991);
	q = vec2(cos(a), sin(a)) * r * 4.6;
	vec2 g = vec2(q.x - q.y * 0.57735, q.y * 1.1547), id = floor(g), f = fract(g);
	float up = step(f.x + f.y, 1.0);
	vec3 bary = up > 0.5 ? vec3(f, 1.0 - f.x - f.y) : vec3(1.0 - f, f.x + f.y - 1.0);
	float line = min(bary.x, min(bary.y, bary.z));
	float h = hash(id + up * 7.0), h2 = hash(id.yx + 3.0 + up);
	vec2 tilt = vec2(h - 0.5, h2 - 0.5);
	tilt = turn(floor((atan(p.y, p.x) + 0.3926991) / 0.7853982) * 0.7853982) * tilt;
	float film = dot(slope, tilt) * 4.2 + h * 0.75 + r * 0.6 + t * 0.045;
	vec3 iris = rainbow(film);
	float face = 0.32 + 0.95 * pow(0.5 + 0.5 * cos((film * 1.3 + h2) * 6.2831), 3.0);
	made.albedo = mix(vec3(0.16, 0.2, 0.32), iris * iris, 0.72) * face * (0.6 + 0.35 * line * 3.0);
	made.albedo = mix(made.albedo, vec3(0.9), smoothstep(0.02 + pixel * 4.0, 0.0, line) * 0.4);
	float flare = pow(0.5 + 0.5 * cos((film * 1.3 + h2) * 6.2831), 40.0);
	made.glow = (iris * 0.5 + 0.5) * flare * 0.9;
	made.albedo *= mix(0.4, 1.0, smoothstep(0.0, 0.12, ed));
	vec3 n = mark_normal(p, 1.6);
	made.albedo *= 1.0 - 0.88 * smoothstep(0.03, 0.002, d);
	made.glow *= smoothstep(0.0, 0.03, d);
	made.albedo = mix(made.albedo, vec3(0.96, 0.98, 1.0) * (0.25 + 0.85 * studio(world(n), vw)), m);
	made.rough = 0.25;
	made.normal = normalize(vec3(tilt * 0.5 * (1.0 - m), 1.0) + vec3(n.xy, 0.0) * m);
}
#include "back_main.gdshaderinc"
