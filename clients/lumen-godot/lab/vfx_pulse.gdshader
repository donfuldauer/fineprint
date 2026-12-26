// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Light added to the whole picture. In the game the grade of the stage does this.
shader_type spatial;
render_mode unshaded, blend_add, depth_draw_never, depth_test_disabled, cull_disabled, fog_disabled, shadows_disabled;

instance uniform vec3 light = vec3(0.0);

void vertex() { POSITION = vec4(VERTEX.xy, 0.5, 1.0); }
void fragment() { ALBEDO = light * (1.0 - dot(UV - 0.5, UV - 0.5)); }
