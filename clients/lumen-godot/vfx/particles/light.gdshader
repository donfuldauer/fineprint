// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Glowing sprites: sparks, embers, glints, streaks.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform;
#include "res://vfx/common.gdshaderinc"
#include "res://vfx/particles/sprite.gdshaderinc"

void vertex() {
	tint = COLOR;
	vec3 at, right, up;
	UV = place(VERTEX.xy, MODEL_MATRIX, INSTANCE_CUSTOM, INV_VIEW_MATRIX, at, right, up);
	world = at;
	right_axis = normalize(right);
	up_axis = normalize(up);
	state = vec4(INSTANCE_CUSTOM.xyz, floor(INSTANCE_CUSTOM.w / 64.0));
	POSITION = INSTANCE_CUSTOM.z > 0.0 ? PROJECTION_MATRIX * (VIEW_MATRIX * vec4(world, 1.0)) : vec4(2.0, 2.0, 2.0, 1.0);
}

void fragment() {
	vec4 t = texture(atlas, UV);
	float a = t.a * tint.a;
	// Nothing glowing is cut off by the table.
	if (state.w < 0.5) a *= smoothstep(0.0, 0.25 + state.z * 0.35, world.y);
	if (a < 0.003) discard;
	ALBEDO = mix(tint.rgb, vec3(top(tint.rgb)), pow(t.a, 5.0) * 0.45) * t.r * 2.0 * a;
	ALPHA = 0.0;
}
