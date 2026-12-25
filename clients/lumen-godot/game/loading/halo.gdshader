// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
// Light that the letters of the title give off: a box as large as they are, blurred.

uniform vec4 light : source_color = vec4(1.0, 0.718, 0.353, 0.11);
/// Pixels from the edge of this rectangle to the letters.
uniform float margin = 76.0;
uniform float blur = 30.0;

/// Share of a blurred stretch from -a to a that is left at x.
float stretch(float x, float a) { return 0.5 * (tanh((x + a) * 1.2 / blur) - tanh((x - a) * 1.2 / blur)); }

void fragment() {
	vec2 size = 1.0 / vec2(dFdx(UV.x), dFdy(UV.y));
	vec2 at = (UV - 0.5) * size, a = max(size * 0.5 - margin, 1.0);
	COLOR = vec4(light.rgb, light.a * stretch(at.x, a.x) * stretch(at.y, a.y));
}
