// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
// A thin ring whose upper quarter is bright and runs around.

uniform float seconds = 1.1;
uniform vec4 tint : source_color = vec4(1.0, 0.824, 0.541, 1.0);

void fragment() {
	vec2 at = (UV - 0.5) * 72.0;
	float line = clamp(1.5 - abs(length(at) - 35.0), 0.0, 1.0);
	float angle = atan(at.x, -at.y) - TIME * TAU / seconds;
	angle = abs(mod(angle + PI, TAU) - PI);
	float soft = 1.0 / 35.0;
	COLOR = vec4(tint.rgb, line * mix(1.0, 0.13, smoothstep(PI / 4.0 - soft, PI / 4.0 + soft, angle)));
}
