// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
render_mode unshaded, blend_premul_alpha;
// Canvas tooth over a placeholder painting.
uniform sampler2D noise_map : filter_nearest, repeat_enable;

void fragment() {
	float n = (texelFetch(noise_map, ivec2(FRAGCOORD.xy) % 512, 0).a - 0.5) * 13.0 / 255.0;
	COLOR = vec4(vec3(max(n, 0.0)), max(-n, 0.0) * 2.0);
}
