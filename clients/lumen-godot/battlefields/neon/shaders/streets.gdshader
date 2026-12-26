// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, shadows_disabled, fog_disabled;
// The glow of the street grid, sixty units below the deck.
#include "haze.gdshaderinc"
uniform float block = 19.0; // Distance between two streets.
varying vec3 world;

void vertex() { world = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz; }

void fragment() {
	vec2 q = (world.xz - vec2(0.0, 2.0)) / block, f = abs(fract(q) - 0.5);
	float street = max(smoothstep(0.36, 0.42, f.x), smoothstep(0.36, 0.42, f.y));
	vec3 c = mix(vec3(0.03, 0.02, 0.05), vec3(0.9, 0.34, 0.3) * (0.4 + fbm(world.xz * 0.5)), street) * (1.0 - 0.7 * dark);
	ALBEDO = haze(c, world, CAMERA_POSITION_WORLD);
}
