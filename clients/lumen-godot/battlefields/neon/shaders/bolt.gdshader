// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_add, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled;
// Lightning far behind the towers. The mesh is a unit quad with 60 steps in height.
#include "noise.gdshaderinc"
uniform float force = 0.0;
uniform float shape = 0.0; // Another number, another bolt.
varying float side;

void vertex() {
	side = VERTEX.x * 2.0;
	float y = VERTEX.y + 0.5, jag = (vnoise(vec2(y * 9.0, shape)) - 0.5) * 9.0 + (vnoise(vec2(y * 40.0, shape + 5.0)) - 0.5) * 2.2;
	VERTEX = vec3(jag * (1.0 - y * 0.3) + VERTEX.x * 1.5, y * 70.0 - 28.0, 0.0);
}
void fragment() {
	float x = abs(side);
	ALBEDO = vec3(0.6, 0.75, 1.0) * (exp(-x * x * 160.0) * 7.0 + exp(-x * 6.0) * 0.6) * force;
}
