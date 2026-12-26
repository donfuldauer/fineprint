// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
#include "frame.gdshaderinc"
#include "lean.gdshaderinc"

uniform vec4 top : source_color = vec4(0.541, 0.478, 0.384, 1.0);
uniform vec4 bottom : source_color = vec4(0.298, 0.263, 0.22, 1.0);
uniform vec4 lit_top : source_color = vec4(0.941, 0.824, 0.6, 1.0);
uniform vec4 lit_bottom : source_color = vec4(0.541, 0.416, 0.235, 1.0);
instance uniform vec2 size = vec2(200.0);
instance uniform float lit = 0.0;
instance uniform vec2 lean = vec2(0.0);

void vertex() { VERTEX = lean_point(VERTEX - size * 0.5, lean) + size * 0.5; }

void fragment() {
	vec2 p = UV * size;
	vec4 c = mix(mix(top, bottom, UV.y), mix(lit_top, lit_bottom, UV.y), lit);
	COLOR = vec4(c.rgb, frame_line(p, size, fwidth(p.y)));
}
