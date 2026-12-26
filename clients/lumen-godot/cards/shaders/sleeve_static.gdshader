// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode cull_back;
#include "back.gdshaderinc"

vec3 trim_color() { return vec3(0.16, 0.2, 0.3); }
// Circuit traces on a grid that turn at hashed corners. x: distance, y: phase along the trace.
vec2 traces(vec2 q) {
	vec2 id = floor(q), f = fract(q) - 0.5;
	float h = hash(id);
	if (h > 0.5) f.x = -f.x;
	float s = f.x + f.y > 0.0 ? 1.0 : -1.0;
	vec2 g = abs(f - 0.5 * s);
	float corner = max(g.x, g.y) - 0.5, cut = (g.x + g.y - 0.72) * 0.7071;
	float d = abs(max(corner, cut));
	if (fract(h * 11.0) > 0.72) d = min(abs(f.x), abs(f.y));
	return vec2(d, fract(h * 5.0) + (f.x + f.y) * 0.4 + dot(id, vec2(0.37, 0.61)));
}
void sleeve(vec2 p, vec2 slope, vec3 vw, View view, inout Surface made) {
	BEGIN(p)
	float t = card_time, ed = edge(p);
	// Now and then a few scan bands slip sideways.
	float tick = floor(t * 9.0), burst = step(0.72, hash(vec2(floor(t * 0.8), 3.0)));
	float bandy = floor(p.y * 26.0), slip = (hash(vec2(bandy, tick)) - 0.5) * step(0.82, hash(vec2(bandy * 1.7, tick + 4.0))) * 0.09 * burst;
	vec2 s = p + vec2(slip, 0.0);
	vec2 near = traces((s + slope * 0.02) * 11.0), deep = traces((s + slope * -0.05) * 19.0 + 5.3);
	float w1 = 0.05 + pixel * 8.0, w2 = 0.05 + pixel * 14.0;
	vec3 cyan = vec3(0.05, 0.85, 1.0), hot = vec3(1.0, 0.1, 0.55);
	vec3 tone = mix(cyan, hot, smoothstep(-0.55, 0.6, p.y + p.x * 0.6 + 0.15 * sin(t * 0.4)));
	vec3 board = mix(vec3(0.012, 0.014, 0.034), vec3(0.03, 0.028, 0.075), noise(p * 0.7).r) * (0.75 + 0.5 * step(0.5, fract(p.y * 90.0)) * smoothstep(0.004, 0.002, pixel));
	made.albedo = board + tone * 0.05 * smoothstep(w2, 0.0, deep.x);
	float run = pow(0.5 + 0.5 * sin(near.y * 6.2831 - t * 2.6), 14.0), run2 = pow(0.5 + 0.5 * sin(deep.y * 6.2831 - t * 1.7), 20.0);
	made.glow = tone * (smoothstep(w1, w1 * 0.35, near.x) * (0.13 + 1.6 * run) + exp(-near.x * 16.0) * run * 0.55 + smoothstep(w2, 0.0, deep.x) * run2 * 0.5);
	// A quiet well around the emblem.
	float well = smoothstep(0.2, 0.3, length(p));
	made.glow *= mix(0.06, 1.0, well) * smoothstep(0.05, 0.075, ed);
	made.albedo *= mix(0.6, 1.0, well);
	float split = 0.004 + 0.012 * burst * hash(vec2(tick, 1.0));
	float r = mark(s + vec2(split, 0.0)), g = mark(s), b = mark(s - vec2(split, 0.0));
	float flick = 0.9 + 0.1 * sin(t * 31.0) * burst;
	vec3 tube = vec3(cover(r) * 1.0, cover(g) * 0.92, cover(b) * 1.0);
	made.albedo = mix(made.albedo, vec3(0.02), smoothstep(0.03, 0.0, g) * 0.85);
	made.glow *= 1.0 - cover(g);
	made.glow += (tube * vec3(1.0, 0.95, 1.15) * 0.85 + tone * exp(-max(g, 0.0) * 46.0) * 0.42) * flick;
	made.rough = 0.3;
}
#include "back_main.gdshaderinc"
