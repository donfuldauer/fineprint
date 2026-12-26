// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, cull_front, shadows_disabled, fog_disabled;
// The nebula on a dome around everything.
#include "void.gdshaderinc"
#include "nebula.gdshaderinc"
varying vec3 direction;

void vertex() { direction = VERTEX; }

void fragment() {
	vec3 d = normalize(direction);
	// A slow breath bends the clouds a little.
	d += 0.018 * sin(d.yzx * 5.0 + place_time * 0.12);
	vec3 c = void_light(d, 0.0);
	float l = dot(c, vec3(0.3, 0.5, 0.2));
	c *= 1.0 + swell * smoothstep(0.02, 0.4, l) * 1.4;
	ALBEDO = c * mix(1.0, 0.25, eclipse);
}
