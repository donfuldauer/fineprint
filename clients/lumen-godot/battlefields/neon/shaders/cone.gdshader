// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_add, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled;
// Scan cone under the lens of the drone, 0.75 long.
#include "power.gdshaderinc"
global uniform float place_time;
uniform int channel = 5;
uniform vec3 color = vec3(0.1, 0.8, 1.0); // Linear.
varying float down;

void vertex() { down = -VERTEX.y / 0.75; }
void fragment() { ALBEDO = color * (0.6 + 0.4 * sin(down * 40.0 - place_time * 9.0)) * (1.0 - down) * (1.0 - down) * 0.35 * power[channel]; }
