// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
// Light that the letters of the title give off: a box as large as they are, blurred.

uniform vec4 light : source_color = vec4(1.0, 0.718, 0.353, 0.11);
/// Size of this rectangle. All sizes are in the pixels of the layout, of which a dense screen has more.
uniform vec2 room = vec2(400.0, 200.0);
/// Pixels from the edge of this rectangle to the letters.
uniform float margin = 76.0;
uniform float blur = 30.0;

/// Share of a blurred stretch from -a to a that is left at x.
float stretch(float x, float a) { return 0.5 * (tanh((x + a) * 1.2 / blur) - tanh((x - a) * 1.2 / blur)); }

void fragment() {
	vec2 at = (UV - 0.5) * room, a = max(room * 0.5 - margin, 1.0);
	COLOR = vec4(light.rgb, light.a * stretch(at.x, a.x) * stretch(at.y, a.y));
}
