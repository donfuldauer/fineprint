// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
// The dark glow behind the title.

uniform vec2 room = vec2(1280.0, 720.0);
uniform vec3 near : source_color = vec3(0.165, 0.11, 0.239);
uniform vec3 far : source_color = vec3(0.039, 0.031, 0.071);
uniform vec3 edge : source_color = vec3(0.02, 0.016, 0.035);

void fragment() {
	// As large as the farthest corner is away.
	vec2 at = (UV - vec2(0.5, 0.42)) * room;
	float t = length(at) / length(vec2(0.5, 0.58) * room);
	COLOR.rgb = t < 0.62 ? mix(near, far, t / 0.62) : mix(far, edge, (t - 0.62) / 0.38);
}
