// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// The reflection model of the web version for the lamps of the stage.
#include "res://battlefields/shared/shaders/place.gdshaderinc"

/// Diffuse light of a lamp, and its highlight.
vec3 lamp(vec3 n, vec3 v, vec3 l, float rough, vec3 f0, vec3 color, bool sun, out vec3 highlight) {
	vec3 fresnel;
	// The stage dims its two suns for the materials of Godot, see DIFFUSE_SHARE in stage.gd.
	vec3 ray = clamp(dot(n, l), 0.0, 1.0) * color * (sun ? 1.0 / 0.96 : 1.0);
	highlight = ray * glint(n, v, l, rough, f0, fresnel);
	return ray * (1.0 - fresnel) / PI;
}
