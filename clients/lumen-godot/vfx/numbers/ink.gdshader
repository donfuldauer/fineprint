// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Fills the letters of a floating number with three colors from top to bottom.
shader_type canvas_item;

uniform vec4 top : source_color = vec4(1.0);
uniform vec4 middle : source_color = vec4(0.8, 0.8, 0.8, 1.0);
uniform vec4 bottom : source_color = vec4(0.5, 0.5, 0.5, 1.0);
/// Upper and lower end of the capitals in pixels of the label.
uniform vec2 span = vec2(40.0, 190.0);

varying float height;
/// The label draws its outline in black, which marks where the first color goes.
varying float inside;

void vertex() {
	height = VERTEX.y;
	inside = COLOR.r;
}

void fragment() {
	float k = clamp((height - span.x) / (span.y - span.x), 0.0, 1.0);
	vec3 c = k < 0.42 ? mix(top.rgb, middle.rgb, k / 0.42) : mix(middle.rgb, bottom.rgb, (k - 0.42) / 0.58);
	COLOR = vec4(mix(top.rgb, c, inside), texture(TEXTURE, UV).a * COLOR.a);
}
