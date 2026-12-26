// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_add, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled;
// A light trail on the streets or in a lane of the sky. The mesh is a unit quad.
// INSTANCE_CUSTOM: 1 along x and 0 along z, length, direction of travel, choice of color.
varying vec3 world;
varying flat vec3 color;
varying float tail;

void vertex() {
	vec3 at = MODEL_MATRIX[3].xyz, way = INSTANCE_CUSTOM.x > 0.5 ? vec3(1.0, 0.0, 0.0) : vec3(0.0, 0.0, 1.0);
	bool coming = INSTANCE_CUSTOM.z > 0.0;
	tail = coming ? UV.x : 1.0 - UV.x;
	world = at + way * VERTEX.x * INSTANCE_CUSTOM.y * 2.2 + normalize(cross(way, CAMERA_POSITION_WORLD - at)) * VERTEX.y * 0.42;
	// Head lights come toward you, tail lights leave.
	color = coming ? vec3(1.0, 0.82, 0.55) : (INSTANCE_CUSTOM.w < 0.75 ? vec3(1.0, 0.16, 0.12) : vec3(0.2, 0.8, 1.0));
	POSITION = PROJECTION_MATRIX * VIEW_MATRIX * vec4(world, 1.0);
}

void fragment() {
	float y = abs(UV.y - 0.5) * 2.0, head = exp(-pow((tail - 0.92) * 14.0, 2.0)) * exp(-y * y * 5.0);
	float trail = pow(max(tail, 0.0), 2.2) * exp(-y * y * 26.0) * step(tail, 0.95);
	ALBEDO = color * (head * 2.6 + trail * 1.5) * exp(-pow(distance(world, CAMERA_POSITION_WORLD) * 0.0085, 1.6));
}
