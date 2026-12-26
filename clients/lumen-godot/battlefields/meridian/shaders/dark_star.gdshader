// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_mix, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled, skip_vertex_transform;
// A black sun: a hole in the sky with a ragged crown of light.
#include "void.gdshaderinc"
#include "noise.gdshaderinc"
uniform float flare = 0.12;
varying vec2 at;

void vertex() {
	at = VERTEX.xy / 10.0;
	VERTEX = MODELVIEW_MATRIX[3].xyz + vec3(VERTEX.xy, 0.0);
}

void fragment() {
	float r = length(at);
	vec2 d = at / max(r, 0.001);
	float t = place_time * 0.05;
	float rays = fbm(d * 2.6 + vec2(t, -t) + 4.0) * 0.6 + fbm(d * 7.5 - t * 1.4) * 0.4;
	float reach = 0.35 + 1.5 * pow(rays, 2.2) * 2.2;
	float beyond = max(0.0, r - 0.98);
	float crown = exp(-beyond / (0.24 * reach + 0.02)) * (0.35 + 1.4 * rays);
	float silk = exp(-beyond * 1.35) * smoothstep(0.3, 0.85, fbm(vec2(atan(d.y, d.x) * 5.0, r * 1.1 - place_time * 0.09)));
	// The strands fade where the angle wraps, which hides the seam.
	silk *= smoothstep(-1.0, -0.8, d.x);
	float edge = exp(-abs(r - 1.0) * 34.0);
	float open = 1.0 - eclipse * 0.85;
	vec3 c = mix(vec3(1.0, 0.62, 0.36), vec3(0.5, 0.26, 0.95), smoothstep(0.0, 1.3, beyond)) * crown * 0.95;
	c += vec3(0.55, 0.35, 1.0) * silk * 0.42 + vec3(1.0, 0.86, 0.72) * edge * 1.25;
	// The diamond: one point of the rim lets light through.
	vec2 g = at - vec2(0.74, 0.67);
	float gd = length(g);
	float star = exp(-gd * 9.0) * 4.0 + exp(-gd * 2.6) * 0.28 + (exp(-abs(g.x) * 24.0) * exp(-abs(g.y) * 2.2) + exp(-abs(g.y) * 24.0) * exp(-abs(g.x) * 1.5)) * 1.2;
	c += vec3(1.0, 0.9, 0.82) * star * (0.55 + flare * 1.8);
	c *= open * (1.0 + swell * 0.8 + flare * 0.4) * smoothstep(3.7, 2.2, r);
	float disc = smoothstep(1.005, 0.985, r);
	vec3 dark = vec3(0.004, 0.004, 0.012) + vec3(0.05, 0.02, 0.09) * pow(r, 6.0);
	c = mix(c, dark + vec3(1.0, 0.9, 0.82) * star * 0.05 * open, disc);
	ALBEDO = c;
	ALPHA = max(disc, clamp(max(c.r, c.b) * 0.5, 0.0, 0.9));
}
