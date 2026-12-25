// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Where a vertex was before the skeleton moved it. dress_model.gd stores the rest pose in CUSTOM1 and
// CUSTOM2, and a tangent that follows from the normal, so the turn of the bones can be worked out.
vec3 rest_side(vec3 n) { return normalize(cross(n, abs(n.y) > 0.7 ? vec3(1.0, 0.0, 0.0) : vec3(0.0, 1.0, 0.0))); }
/// Rotation from the rest pose into the pose of the frame.
mat3 bone_turn(vec3 rest_normal, vec3 normal, vec3 tangent) {
	vec3 side = rest_side(rest_normal);
	mat3 before = mat3(side, cross(rest_normal, side), rest_normal);
	return mat3(tangent, cross(normal, tangent), normal) * transpose(before);
}
