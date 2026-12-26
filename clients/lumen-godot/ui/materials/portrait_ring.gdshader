// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
// Everything around a player's portrait: the metal ring, the turning light of the active player,
// the pulse of who may act, and the ring of a target. The quad is 1.4 times the portrait.

uniform vec4 accent : source_color = vec4(1.0, 0.776, 0.42, 1.0);
instance uniform float mine = 1.0;
instance uniform float active = 0.0;
instance uniform float priority = 0.0;
/// 0 none, 1 target, 2 selected, 3 danger.
instance uniform int mark = 0;
/// 0 stops all movement.
instance uniform float moving = 1.0;

float metal(float t, float a, float b, float c, float d, float e, float f, float g) {
	float v = a;
	v = mix(v, b, clamp(t / 0.14, 0.0, 1.0)); v = mix(v, c, clamp((t - 0.14) / 0.14, 0.0, 1.0)); v = mix(v, d, clamp((t - 0.28) / 0.17, 0.0, 1.0));
	v = mix(v, e, clamp((t - 0.45) / 0.17, 0.0, 1.0)); v = mix(v, f, clamp((t - 0.62) / 0.16, 0.0, 1.0)); v = mix(v, g, clamp((t - 0.78) / 0.12, 0.0, 1.0));
	return mix(v, a, clamp((t - 0.9) / 0.1, 0.0, 1.0));
}
float band(float r, float from, float to, float px) { return smoothstep(from - px, from + px, r) * (1.0 - smoothstep(to - px, to + px, r)); }
void over(inout vec4 base, vec4 c) {
	float a = c.a + base.a * (1.0 - c.a);
	base.rgb = a > 0.0 ? (c.rgb * c.a + base.rgb * base.a * (1.0 - c.a)) / a : c.rgb;
	base.a = a;
}

void fragment() {
	vec2 p = (UV - 0.5) * 2.8;
	float r = length(p), px = fwidth(p.y) * 0.6;
	float angle = fract(atan(p.x, -p.y) / TAU + 1.0);
	vec4 c = vec4(0.0);
	float t = fract(angle - TIME * moving / 7.0);
	float beam = max(1.0 - abs(t - 0.22) / 0.21, 1.0 - abs(t - 0.74) / 0.185);
	over(c, vec4(accent.rgb, clamp(beam, 0.0, 1.0) * smoothstep(0.835, 0.893, r) * (1.0 - smoothstep(0.893, 1.16, r)) * 0.75 * active));
	float breath = mix(0.7, 0.675 + 0.325 * cos(TIME * TAU / 2.2), moving);
	over(c, vec4(accent.rgb, step(1.0, r) * exp(-pow(max(r - 1.03, 0.0) / 0.17, 2.0)) * 0.75 * priority * breath));
	over(c, vec4(1.0, 0.94, 0.8, band(r, 1.085, 1.115, px) * 0.85 * priority * breath));
	float m = fract(angle - 210.0 / 360.0 + 1.0);
	vec3 gold = vec3(metal(m, 0.43, 1.0, 0.725, 0.365, 0.965, 0.553, 1.0), metal(m, 0.318, 0.914, 0.541, 0.263, 0.843, 0.4, 0.933), metal(m, 0.157, 0.714, 0.27, 0.122, 0.592, 0.188, 0.769));
	vec3 steel = vec3(metal(m, 0.302, 0.875, 0.545, 0.231, 0.788, 0.4, 0.91), metal(m, 0.29, 0.886, 0.541, 0.224, 0.8, 0.392, 0.922), metal(m, 0.345, 0.933, 0.612, 0.278, 0.855, 0.478, 0.961));
	float body = band(r, 0.855, 0.985, px), groove = band(r, 0.885, 0.915, px) * 0.45;
	over(c, vec4(mix(steel, gold, mine), body * (1.0 - groove)));
	if (mark > 0) {
		vec3 tone = mark == 1 ? vec3(1.0, 0.84, 0.373) : mark == 2 ? vec3(1.0, 0.945, 0.769) : vec3(1.0, 0.416, 0.302);
		float dash = mark == 2 ? 1.0 : smoothstep(0.30, 0.34, abs(fract((angle + TIME * moving / 14.0) * 26.0) - 0.5) * 2.0 + 0.0);
		over(c, vec4(tone, 0.5 * exp(-pow((r - 1.19) / 0.09, 2.0))));
		over(c, vec4(tone, band(r, 1.155, 1.22, px) * dash));
	}
	COLOR = c * COLOR;
}
