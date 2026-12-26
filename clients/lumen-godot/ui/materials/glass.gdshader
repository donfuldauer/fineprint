// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
#include "frame.gdshaderinc"
// Smoked glass: the picture behind it blurred, warm light from above, the accent from below, grain,
// an engraved frame and a soft shadow. The quad reaches `PAD` beyond the panel for the shadow.

uniform sampler2D behind : hint_screen_texture, repeat_disable, filter_linear_mipmap;
uniform sampler2D grain : repeat_enable, filter_linear;
uniform vec4 accent : source_color = vec4(0.498, 0.714, 1.0, 1.0);
uniform vec4 gold_top : source_color = vec4(0.941, 0.824, 0.6, 1.0);
uniform vec4 gold_bottom : source_color = vec4(0.541, 0.416, 0.235, 1.0);
/// Blur of the picture behind, in layout pixels.
uniform float blur = 14.0;
uniform float shadow = 0.42;
/// Off at low quality.
uniform bool clear = true;
instance uniform vec2 size = vec2(200.0);

const float PAD = 60.0;

float cdf(float x) { return 0.5 + 0.5 * tanh(x * 1.2 * (1.0 + 0.04 * x * x)); }

void fragment() {
	vec2 p = UV * (size + PAD * 2.0) - PAD;
	float px = fwidth(p.y);
	vec2 q = min(p, size - p);
	float inside = smoothstep(-0.5 * px, 0.5 * px, min(min(q.x, q.y), length(max(q, 0.0)) - 12.35));
	vec2 s = p - vec2(0.0, 10.0);
	float dark = shadow * (cdf(s.x / 22.0) - cdf((s.x - size.x) / 22.0)) * (cdf(s.y / 22.0) - cdf((s.y - size.y) / 22.0));
	vec4 back = vec4(0.0, 0.0, 0.0, dark);
	vec4 plate = vec4(0.063, 0.055, 0.078, 0.94);
	vec2 uv = p / size;
	if (clear) {
		vec3 seen = vec3(0.0);
		float reach = blur * 1.5 / px, lod = max(log2(blur / px) - 0.8, 0.0);
		for (int i = 0; i < 12; i++) {
			float turn = float(i) * 2.39996;
			seen += textureLod(behind, SCREEN_UV + vec2(cos(turn), sin(turn)) * sqrt((float(i) + 0.5) / 12.0) * reach * SCREEN_PIXEL_SIZE, lod).rgb;
		}
		seen /= 12.0;
		seen = clamp(mix(vec3(dot(seen, vec3(0.213, 0.715, 0.072))), seen, 1.35), 0.0, 1.0);
		seen *= 1.0 - dark;
		vec4 smoke = uv.y < 0.42 ? mix(vec4(0.188, 0.161, 0.204, 0.74), vec4(0.078, 0.067, 0.094, 0.84), uv.y / 0.42)
			: mix(vec4(0.078, 0.067, 0.094, 0.84), vec4(0.039, 0.035, 0.059, 0.9), (uv.y - 0.42) / 0.58);
		plate = vec4(mix(seen, smoke.rgb, smoke.a), 1.0);
	}
	float speck = texture(grain, p / 160.0).r;
	plate.rgb = mix(plate.rgb, vec3(1.0, 0.95, 0.85), clamp(speck * 0.55 - 0.24, 0.0, 1.0) * 0.32);
	float low = clamp(length((uv - vec2(0.5, 1.12)) / vec2(0.9, 0.6)) / 0.7, 0.0, 1.0);
	plate.rgb = mix(accent.rgb, plate.rgb, 1.0 - 0.13 * (1.0 - low));
	float high = clamp(length((uv - vec2(0.5, -0.12)) / vec2(1.2, 0.7)) / 0.62, 0.0, 1.0);
	plate.rgb = mix(plate.rgb, vec3(1.0, 0.886, 0.667), 0.17 * (1.0 - high));
	vec4 gold = mix(gold_top, gold_bottom, uv.y);
	float line = frame_line(p, size, px) * step(-1.0, min(q.x, q.y));
	vec4 c = mix(back, plate, inside);
	c.a = back.a + (plate.a - back.a) * inside;
	COLOR = vec4(mix(c.rgb, gold.rgb, line), max(c.a, line)) * COLOR;
}
