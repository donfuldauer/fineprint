// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// State of the eyes, written by the scene, and what an iris is painted with.
/// Where the pupils are, -0.36..0.36.
instance uniform vec2 gaze = vec2(0.0);
/// x upper lid, y lower lid, z anger, w happy arc.
instance uniform vec4 lids = vec4(0.0);
/// Wider than 0, narrower below.
instance uniform float pupil = 0.0;

/// Two painted catchlights, the thing that makes an eye look alive.
float sparkle(vec2 p) {
	vec2 a = (p - vec2(-0.30, 0.40)) / vec2(0.23, 0.27), b = (p - vec2(0.32, -0.34)) / 0.12;
	return smoothstep(1.12, 0.8, length(a)) + 0.6 * smoothstep(1.2, 0.7, length(b));
}
