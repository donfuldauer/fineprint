// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// The linear fog of the web version, exactly. Godot's own fog measures the distance to the camera,
// Three.js the depth along the view, which differs towards the corners. In a spatial shader:
//   #include "res://stage/fog.gdshaderinc"
//   void fragment() { ... FOG = web_fog(VERTEX); }
global uniform vec3 stage_fog_color;
global uniform vec2 stage_fog_range;

vec4 web_fog(vec3 vertex) {
	return vec4(stage_fog_color, smoothstep(stage_fog_range.x, stage_fog_range.y, -vertex.z));
}
