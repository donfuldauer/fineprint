// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
#include "lean.gdshaderinc"
// For labels and rims on a leaning tile. Their children share it with "use parent material".

uniform vec2 center;
uniform vec2 lean;

void vertex() {
	vec2 world = (MODEL_MATRIX * vec4(VERTEX, 0.0, 1.0)).xy;
	VERTEX += lean_point(world - center, lean) + center - world;
}
