// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
// The light that runs over the primary button now and then. Clipped to the hexagon.

uniform float period = 5.5;
instance uniform vec2 size = vec2(280.0, 50.0);

void fragment() {
	vec2 p = UV * size;
	float edge = min(p.x, size.x - p.x) - 16.0 * abs(UV.y - 0.5) * 2.0;
	float t = fract(TIME / period);
	float at = mix(-0.6, 1.8, smoothstep(0.62, 0.88, t));
	float band = 1.0 - smoothstep(0.0, 0.13, abs(UV.x + (UV.y - 0.5) * 0.12 - at));
	COLOR = vec4(1.0, 1.0, 1.0, band * 0.55 * step(0.0, edge));
}
