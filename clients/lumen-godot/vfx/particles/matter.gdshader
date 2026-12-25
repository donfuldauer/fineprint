// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Sprites that cover and take light: smoke, petals, leaves, stone, feathers.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform;
#include "res://vfx/common.gdshaderinc"
#include "res://vfx/surroundings.gdshaderinc"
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
	bool faces = state.w < 0.5;
	float a = t.a;
	// Smoke is burned away from its thin parts instead of fading like a decal.
	if (faces) a = smoothstep(state.x * 0.7, state.x * 0.7 + 0.85, a) * a * 1.15 * smoothstep(0.0, 0.25 + state.z * 0.35, world.y);
	a *= tint.a;
	if (a < 0.003) discard;
	vec2 n2 = t.gb * 2.0 - 1.0;
	vec3 f = normalize(cross(right_axis, up_axis)), look = normalize(CAMERA_POSITION_WORLD - world);
	if (dot(f, look) < 0.0) f = -f;
	vec3 n = normalize(right_axis * n2.x + up_axis * n2.y + f * sqrt(max(0.05, 1.0 - dot(n2, n2))));
	float d = dot(n, key_direction);
	float wrap = faces ? sat(d * 0.6 + 0.4) : max(d, 0.0) * 0.75 + max(-dot(f, key_direction), 0.0) * 0.5 + 0.15;
	vec3 g = glow_position - world;
	float gd = dot(g, g);
	vec3 light = key_light * wrap + ambient(n) + glow_light * sat(dot(n, g) / sqrt(gd + 0.01) * 0.5 + 0.5) / (1.0 + gd * 0.7);
	float spec = faces || state.w > 3.5 ? 0.0 : pow(max(dot(n, normalize(key_direction + look)), 0.0), 24.0) * 0.5;
	ALBEDO = (tint.rgb * t.r * 2.0 * light + key_light * spec) * a;
	ALPHA = a;
}
