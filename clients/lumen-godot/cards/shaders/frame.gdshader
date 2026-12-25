// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
render_mode unshaded, blend_premul_alpha;
// A printed frame in the colors of a card. The texture is the neutral part, premultiplied. The four
// channels of tint_map say how much of each tint is added: two bands that run across the card in its
// colors, then two single colors.

uniform sampler2D tint_map : hint_default_transparent, filter_linear, repeat_disable;
uniform int count : hint_range(1, 3) = 1;
// Display space.
uniform vec3 band_r[3];
uniform vec3 band_g[3];
uniform vec3 tint_b = vec3(0.0);
uniform vec3 tint_a = vec3(0.0);

vec3 band(vec3 colors[3], float x) {
	vec3 c = colors[0];
	for (int i = 1; i < count; i++) {
		float n = float(count);
		c = mix(c, colors[i], clamp((x - (float(i) - 0.28) / n) / (0.56 / n), 0.0, 1.0));
	}
	return c;
}

void fragment() {
	vec4 frame = texture(TEXTURE, UV), weight = texture(tint_map, UV);
	float x = (UV.x * 640.0 - 40.0) / 560.0;
	COLOR = frame;
	COLOR.rgb += weight.r * band(band_r, x) + weight.g * band(band_g, x) + weight.b * tint_b + weight.a * tint_a;
}
