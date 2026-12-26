// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Reticle where an arrow lands. One figure for each pattern.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, depth_test_disabled, cull_disabled, fog_disabled, shadows_disabled;
#include "res://vfx/common.gdshaderinc"

instance uniform vec3 color_a = vec3(1.5, 1.0, 0.4);
instance uniform vec3 color_b = vec3(1.2, 0.4, 0.05);
instance uniform int pattern = 0;
instance uniform float fade = 1.0;

float ring(float r, float at, float w) { return smoothstep(w + 0.014, w, abs(r - at)); }
/// Turns the angle a into one of n equal wedges, centred on its axis.
vec2 wedge(float a, float r, float n) {
	float w = (fract(a / TAU * n) - 0.5) * TAU / n;
	return vec2(r * cos(w), r * sin(w));
}

void fragment() {
	float t = TIME, f = 0.0;
	vec2 p = (upright(UV) * 2.0 - 1.0) * (1.0 + 0.045 * sin(t * 5.0));
	float r = length(p), a = atan(p.y, p.x);
	if (pattern == 0) {
		f += ring(r, 0.74, 0.022) * smoothstep(0.09, 0.12, abs(fract((a + t * 0.9) / TAU * 3.0) - 0.5));
		vec2 h = wedge(a - t * 0.6, r, 4.0);
		f += smoothstep(0.012, -0.012, max(abs(h.y) - (h.x - 0.5) * 0.42, h.x - 0.66)) + ring(r, 0.36, 0.008) * 0.6;
	} else if (pattern == 1) {
		vec2 h = wedge(a + t * 0.35, r, 4.0);
		h.y = abs(h.y);
		f += smoothstep(0.012, -0.012, max(h.y - (0.88 - h.x) * 0.32, 0.5 - h.x + h.y * 0.9));
		f += ring(r, 0.8, 0.02) * smoothstep(0.16, 0.2, h.y) + ring(r, 0.42, 0.01) * 0.6;
	} else if (pattern == 2) {
		vec2 q = abs(p);
		float hex = max(q.x * 0.866 + q.y * 0.5, q.y);
		f += ring(hex, 0.72, 0.03) + ring(hex, 0.58, 0.008) * 0.7;
		f *= 0.65 + 0.7 * smoothstep(0.35, 0.0, abs(fract(a / TAU * 6.0 + t * 0.4) - 0.5));
	} else {
		f += ring(r, 0.7, 0.02) * step(0.3, fract((a + t) / TAU * 8.0)) + ring(r, 0.45, 0.01);
	}
	float halo = exp(-abs(r - 0.7) * 9.0) * 0.3 * smoothstep(1.0, 0.85, r), wave = fract(t * 0.8);
	halo += ring(r, 0.35 + wave * 0.6, 0.012) * (1.0 - wave) * 0.4;
	ALBEDO = (color_a * f * 0.95 + color_b * halo) * fade;
	ALPHA = max(f * 0.75, halo * 0.35) * fade;
}
