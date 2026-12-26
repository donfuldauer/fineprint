// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Curved arrow, bent in the vertex shader. The mesh is a strip: x -1..1 across, UV.y 0..1 along.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, depth_test_disabled, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform;
#include "res://vfx/common.gdshaderinc"

/// The four points of the curve in the world.
instance uniform vec3 point_a;
instance uniform vec3 point_b;
instance uniform vec3 point_c;
instance uniform vec3 point_d;
instance uniform vec3 color_a = vec3(1.5, 1.0, 0.4);
instance uniform vec3 color_b = vec3(1.2, 0.4, 0.05);
/// 0 target, 1 attack, 2 block, 3 stack.
instance uniform int pattern = 0;
instance uniform float width = 0.36;
instance uniform float total = 1.0;
instance uniform float fade = 1.0;
/// Length that has been drawn, 0..1.
instance uniform float grow = 1.0;

/// Across -1..1, distance from the start.
varying vec2 place;

void vertex() {
	float k = UV.y, q = 1.0 - k;
	vec3 p = point_a * q * q * q + point_b * 3.0 * q * q * k + point_c * 3.0 * q * k * k + point_d * k * k * k;
	vec3 tangent = normalize(q * q * (point_b - point_a) + 2.0 * q * k * (point_c - point_b) + k * k * (point_d - point_c) + vec3(1e-6));
	vec3 side = cross(tangent, normalize(CAMERA_POSITION_WORLD - p));
	side /= max(length(side), 0.2);
	place = vec2(VERTEX.x, k * total);
	POSITION = PROJECTION_MATRIX * (VIEW_MATRIX * vec4(p + side * VERTEX.x * width, 1.0));
}

void fragment() {
	float x = abs(place.x) * width, y = place.y, tip = total * grow - y, head_length = width * 1.9;
	// Barbed head: triangle minus a notch at its back.
	float head = max(x - tip * 0.5, tip - head_length - x * 0.55);
	float shaft_width = width * (pattern == 3 ? 0.24 : 0.36) * (0.45 + 0.55 * smoothstep(0.0, total * 0.7, y));
	float d = tip < 0.0 ? 1.0 : min(head, max(x - shaft_width, head_length * 0.86 - tip));
	float fill = smoothstep(0.012, -0.012, d), line = smoothstep(0.032, 0.014, abs(d + 0.012));
	float run = y - TIME * (pattern == 1 ? 3.6 : 2.2), cell = pattern == 3 ? 0.3 : 0.46;
	float f = fract((run + x * 0.95) / cell), chevron = smoothstep(0.0, 0.1, f) * smoothstep(0.62, 0.5, f);
	if (pattern == 3) chevron = smoothstep(0.075, 0.05, length(vec2(x, (fract(run / cell) - 0.5) * cell)));
	if (pattern == 2) {
		f = fract(run / cell);
		chevron = smoothstep(0.0, 0.08, f) * smoothstep(0.7, 0.62, f) * smoothstep(shaft_width * 0.72, shaft_width * 0.6, x);
	}
	if (pattern == 1) chevron *= 0.6 + 0.8 * nz(vec2(run * 0.4, place.x * 0.2)).r;
	float in_head = step(tip, head_length), start = smoothstep(0.0, total * 0.22 + 0.1, y), gloss = 0.35 + 0.65 * (y / total);
	vec3 c = color_b * fill * 0.3 * gloss + mix(color_b, color_a, 0.55) * fill * chevron * (1.0 - in_head) * gloss + color_a * line * (0.55 + 0.45 * gloss);
	c += in_head * fill * mix(color_b, color_a, smoothstep(head_length, 0.0, tip)) * 0.85;
	float glow = exp(-max(d, 0.0) * 15.0) * (1.0 - fill) * smoothstep(width, width * 0.75, x);
	ALBEDO = (c + color_b * glow * 0.4) * fade * start;
	ALPHA = max(fill * 0.62, glow * 0.38) * fade * start;
}
