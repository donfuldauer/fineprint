// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Frame of the large shapes. VfxPiece sets the instance uniforms.
#include "res://vfx/common.gdshaderinc"

/// Drives the shape, usually 0..1.
instance uniform float progress = 0.5;
instance uniform float fade = 1.0;
instance uniform float seed = 0.0;
/// Primary and secondary color, linear HDR.
instance uniform vec3 color_a = vec3(2.0, 1.4, 0.6);
instance uniform vec3 color_b = vec3(0.8, 0.3, 0.1);
/// Meaning depends on the shape.
instance uniform vec4 params = vec4(0.0);

/// -1..1, y up.
varying vec2 at;
varying vec3 world;

vec2 centred(vec2 uv) { return upright(uv) * 2.0 - 1.0; }

/// Lies in its own frame.
#define FLAT_VERTEX \
	at = centred(UV); \
	world = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz; \
	POSITION = PROJECTION_MATRIX * (VIEW_MATRIX * vec4(world, 1.0));

/// Always faces the camera. params.w turns it.
#define BOARD_VERTEX \
	at = centred(UV); \
	world = MODEL_MATRIX[3].xyz; \
	vec4 center = VIEW_MATRIX * vec4(world, 1.0); \
	center.xy += rot(params.w) * (at * vec2(length(MODEL_MATRIX[0].xyz), length(MODEL_MATRIX[1].xyz))); \
	POSITION = PROJECTION_MATRIX * center;

#define PAINT(o) \
	ALBEDO = (o).rgb * fade; \
	ALPHA = (o).a * fade;
