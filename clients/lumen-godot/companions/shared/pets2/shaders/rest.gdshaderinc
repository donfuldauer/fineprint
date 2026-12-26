// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Godot skins a mesh before the vertex shader runs. The export stores place and normal at rest beside
// the skinned ones, and a tangent that is a fixed function of the normal at rest. Comparing the
// tangent frame now with the one at rest gives the turn of the bones. See tools/export/recipes/pets2.ts.
vec3 unpack_place(vec3 v) { return v * 3.0 - 1.0; }
vec4 unpack_mask(vec4 v) { return v * 5.0 - 1.0; }
vec3 unpack_normal(vec2 v) {
	vec3 n = vec3(v * 2.0 - 1.0, 0.0);
	n.z = 1.0 - abs(n.x) - abs(n.y);
	float t = max(-n.z, 0.0);
	n.xy += vec2(n.x >= 0.0 ? -t : t, n.y >= 0.0 ? -t : t);
	return normalize(n);
}
/// Tangent, bitangent and normal at rest.
mat3 rest_frame(vec3 n) {
	float lean = 1.0 / (1.0 + n.y + 1e-4);
	vec3 t = normalize(vec3(1.0 - n.x * n.x * lean, -n.x, -n.x * n.z * lean));
	return mat3(t, cross(n, t), n);
}
/// Turns a direction from the rest pose to the current one. Its transpose goes the other way.
mat3 bone_turn(vec3 rest_normal, vec3 normal, vec3 tangent) {
	return mat3(tangent, cross(normal, tangent), normal) * transpose(rest_frame(rest_normal));
}
