// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Eyes with lids drawn on a dome. A shader sets the options of toy.gdshaderinc, includes this, defines
// `void iris(vec2 q, vec2 p, inout Toy s)` (q is centred on the gaze, p on the eye) and
// `void lid(vec2 p, inout Toy s)`, and then includes eye_surface.gdshaderinc.
#define RIGID
#define COAT
#include "toy.gdshaderinc"
instance uniform vec2 look = vec2(0.0);
instance uniform vec4 lids = vec4(0.0); // Upper, lower, anger, happy arc.
instance uniform float pupil = 0.0;
uniform float sink = 0.012; // Closed lids lie flat instead of bulging.
uniform vec3 lash = vec3(0.03, 0.014, 0.012); // Linear.
uniform vec3 lash_glow = vec3(0.0); // Of a closed eye. Glowing lashes are thinner.
uniform float lid_roughness = 0.6;

/// Two painted catchlights, the thing that makes an eye look alive.
float sparkle(vec2 p) {
	vec2 a = (p - vec2(-0.30, 0.40)) / vec2(0.23, 0.27), b = (p - vec2(0.32, -0.34)) / 0.12;
	return smoothstep(1.12, 0.8, length(a)) + 0.6 * smoothstep(1.2, 0.7, length(b));
}
