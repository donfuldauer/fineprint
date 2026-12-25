// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
// Letters of polished gold, with an optional gleam that crosses them.

uniform float gleam = 0.0;
uniform float top = 0.0;
instance uniform float height = 90.0;
instance uniform float width = 300.0;
instance uniform float cold = 0.0;
varying vec2 at;

void vertex() { at = VERTEX; }

vec3 ramp(float t, vec3 a, vec3 b, vec3 c, vec3 d) {
	return t < 0.42 ? mix(a, b, clamp((t - 0.08) / 0.34, 0.0, 1.0)) : t < 0.62 ? mix(b, c, (t - 0.42) / 0.2) : mix(c, d, clamp((t - 0.62) / 0.28, 0.0, 1.0));
}
void fragment() {
	float t = at.y / height;
	vec3 gold = ramp(t, vec3(1.0, 0.98, 0.922), vec3(1.0, 0.875, 0.624), vec3(0.788, 0.541, 0.227), vec3(1.0, 0.886, 0.635));
	vec3 steel = ramp(t, vec3(1.0), vec3(0.725, 0.749, 0.886), vec3(0.416, 0.435, 0.659), vec3(0.8, 0.831, 0.949));
	vec3 c = mix(gold, steel, cold);
	float sweep = fract(TIME / 7.0) * 2.4 - 0.5;
	c = mix(c, vec3(1.0), gleam * (1.0 - smoothstep(0.0, 0.09, abs(at.x / width + t * 0.12 - sweep))));
	// The shadow of a label is drawn dark, only the letters are white.
	COLOR = COLOR.r > 0.5 ? vec4(c, COLOR.a) : COLOR;
}
