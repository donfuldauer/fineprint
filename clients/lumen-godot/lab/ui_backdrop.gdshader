// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
uniform sampler2D picture : filter_linear_mipmap, source_color;
uniform float blur = 9.0;
uniform vec2 grade = vec2(0.8, 0.42);
void fragment() {
	vec3 c = vec3(0.0);
	vec2 texel = 1.0 / vec2(1280.0, 720.0);
	// Covers the window without changing the proportions of the picture.
	float wide = SCREEN_PIXEL_SIZE.y / SCREEN_PIXEL_SIZE.x / (16.0 / 9.0);
	vec2 cover = vec2(min(wide, 1.0), min(1.0 / wide, 1.0));
	for (int i = 0; i < 48; i++) {
		float a = float(i) * 2.39996;
		c += texture(picture, (UV - 0.5) * cover * 0.91 + 0.5 + vec2(cos(a), sin(a)) * sqrt(float(i) / 48.0) * blur * 2.0 * texel).rgb;
	}
	c /= 48.0;
	c = mix(vec3(dot(c, vec3(0.213, 0.715, 0.072))), c, grade.x) * grade.y;
	COLOR = vec4(c, 1.0);
}
