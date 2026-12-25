// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode skip_vertex_transform, shadows_disabled;
// Shards that orbit in the broken ring. The rest pose of an instance says where its orbit starts and, by
// its long axis, what it spins about. Custom data: hue, spin, speed on the orbit, phase.
uniform vec3 hues[6] : source_color;
uniform float shown = 130.0; // How many there are.
uniform float turned = 0.0; // Travel of the ring so far.
uniform float align : hint_range(0.0, 1.0) = 0.0; // Pulls every shard upright into one clean circle.

mat3 about(vec3 axis, float angle) {
	float s = sin(angle), c = cos(angle);
	vec3 a = axis * (1.0 - c);
	return mat3(a.x * axis + vec3(c, axis.z * s, -axis.y * s), a.y * axis + vec3(-axis.z * s, c, axis.x * s), a.z * axis + vec3(axis.y * s, -axis.x * s, c));
}
mat4 orbit(mat4 rest, vec4 tone, float index, float time) {
	vec3 size = vec3(length(rest[0].xyz), length(rest[1].xyz), length(rest[2].xyz));
	float x = rest[3].x, z = -(rest[3].z + 1.0) / 0.9, from = atan(x, z) + turned * tone.z, away = length(vec2(x, z));
	// Blend along the shorter way round.
	float gap = index / shown * TAU + turned * 0.05 - from, at = from + atan(sin(gap), cos(gap)) * align, d = mix(away, 15.2, align);
	float spin = time * tone.y + tone.w;
	mat3 turn = about(rest[1].xyz / size.y, atan(sin(spin), cos(spin)) * (1.0 - align));
	vec3 place = vec3(sin(at) * d, mix(rest[3].y, -1.6, align) + sin(time * 0.5 + tone.w) * 0.25, -cos(at) * d * 0.9 - 1.0);
	return mat4(vec4(turn[0] * size.x, 0.0), vec4(turn[1] * size.y, 0.0), vec4(turn[2] * size.z, 0.0), vec4(place, 1.0));
}
#define MANY
#define TONE hues[int(INSTANCE_CUSTOM.r + 0.5)]
#define PLACED(model) orbit(model, INSTANCE_CUSTOM, float(INSTANCE_ID), place_time)
#include "crystal.gdshaderinc"
