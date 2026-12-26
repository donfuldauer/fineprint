// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// What the painted surfaces of Ember and Tock work with. A character's shader includes this, defines
// `void paint(inout Toy s)` and then includes toy_surface.gdshaderinc, which does the rest.
#include "noise.gdshaderinc"
#include "rest_pose.gdshaderinc"

group_uniforms reflections;
/// The little photo studio that brass and glass mirror: rows of panoramas, sharp to diffuse.
uniform sampler2D studio : filter_linear, repeat_enable, hint_default_black;
uniform float reflection : hint_range(0.0, 2.0) = 0.6;
group_uniforms;
/// Light along the outline, linear.
uniform vec3 rim_light = vec3(0.3, 0.3, 0.4);

// The scene writes these for every animal.
instance uniform float clock = 0.0;
/// Inner light: 0 normal, 1 blazing, -1 almost out.
instance uniform float power : hint_range(-1.0, 1.6) = 0.0;
/// How bright the place is.
instance uniform float ambience : hint_range(0.0, 1.25) = 1.0;

struct Toy {
	vec3 color;
	float rough;
	float metal;
	vec3 glow;
	float ao;
	float height; // Relief.
	float coat; // Share of the clear coat.
	vec4 mask; // Free channels of the vertices.
	vec3 p; // Place, normal and view in the rest pose.
	vec3 n;
	vec3 view;
};
