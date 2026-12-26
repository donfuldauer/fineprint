// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
render_mode unshaded;
// Vignette of the web version, for comparisons in the lab. The game has its own lens.
uniform float vignette = 0.3;

void fragment() {
	COLOR = vec4(vec3(0.0), 0.45 * vignette * smoothstep(0.12, 0.62, dot(SCREEN_UV - 0.5, SCREEN_UV - 0.5) * 1.25));
}
