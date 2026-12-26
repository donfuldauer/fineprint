// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_add, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled;
// Every sign of the city in one draw call. The mesh is a unit quad, the instance gives place and size.
// INSTANCE_CUSTOM: style (0 bent tube, 1 lit panel, 2 hologram, 3 level bars), rows, seed, channel. The seed
// picks the pictures. COLOR is linear and may exceed 1.
#include "haze.gdshaderinc"
#include "power.gdshaderinc"
uniform sampler2D glyphs : filter_linear_mipmap_anisotropic; // 4 x 4 pictures. Red: core of the tube, green: glow.
varying vec3 world;
varying flat vec4 look;
varying flat vec2 size;
varying flat vec3 color;

void vertex() {
	look = INSTANCE_CUSTOM;
	size = vec2(length(MODEL_MATRIX[0].xyz), length(MODEL_MATRIX[1].xyz));
	color = COLOR.rgb * (look.w > 0.5 ? power[int(look.w + 0.5)] : step(dark, fract(look.z * 0.37 + MODEL_MATRIX[3].x * 0.13)));
	world = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz;
}

vec2 glyph(float id, vec2 q) {
	id = mod(id, 16.0);
	return texture(glyphs, (vec2(mod(id, 4.0), 3.0 - floor(id / 4.0)) + clamp(q, 0.01, 0.99)) / 4.0).rg;
}

void fragment() {
	float style = look.x, rows = look.y, seed = look.z, glitch = step(0.985, hash21(vec2(floor(place_time * 11.0), seed)));
	vec2 uv = UV;
	if (style > 1.5 && style < 2.5) uv.x += (hash21(vec2(floor(uv.y * 40.0), floor(place_time * 13.0))) - 0.5) * (0.012 + glitch * 0.14);
	float y = uv.y * rows, row = floor(y);
	vec2 q = vec2(uv.x, fract(y));
	// Keep pictures square whatever the sign's proportions.
	float ratio = size.x / (size.y / rows);
	if (ratio > 1.0) q.x = (q.x - 0.5) * ratio + 0.5;
	else q.y = (q.y - 0.5) / ratio + 0.5;
	vec2 g = glyph(floor(seed + 0.5) + row * 5.0, q);
	if (q.x < 0.0 || q.x > 1.0 || q.y < 0.0 || q.y > 1.0) g = vec2(0.0);
	vec2 e = min(uv, 1.0 - uv) * size;
	float edge = min(e.x, e.y), m = min(size.x, size.y);
	vec3 c;
	if (style < 0.5) {
		float frame = smoothstep(0.035 * m, 0.012 * m, abs(edge - 0.06 * m)) * 0.55, hum = 0.93 + 0.07 * sin(place_time * 31.0 + seed * 9.0);
		c = (color * (g.g * 1.15 + g.r * 1.9 + frame) + vec3(1.0) * g.r * 0.9 * dot(color, vec3(0.33))) * hum + color * 0.05;
	} else if (style < 1.5) {
		float wipe = fract(place_time * 0.13 + seed * 0.31), band = smoothstep(0.08, 0.0, abs(uv.y - wipe * 1.3));
		float lines = 0.8 + 0.2 * sin(uv.y * size.y * 60.0), sheet = 0.16 + 0.22 * vnoise(uv * vec2(2.0, 3.0) + vec2(0.0, place_time * 0.25) + seed);
		c = color * (sheet * lines + (g.r * 1.7 + g.g * 0.5) + band * 0.35) * smoothstep(0.0, 0.05 * m, edge);
	} else if (style < 2.5) {
		float lines = 0.55 + 0.45 * sin((uv.y * size.y * 24.0) - place_time * 5.0), rise = smoothstep(0.0, 0.2, uv.y) * smoothstep(1.0, 0.8, uv.y);
		c = color * (g.r * 1.5 + g.g * 0.8 + 0.05) * lines * rise;
	} else {
		vec2 cell = uv * vec2(6.0, size.y / size.x * 12.0), k = fract(cell);
		float level = 0.25 + 0.7 * vnoise(vec2(floor(cell.x) * 3.1 + seed, place_time * 1.7));
		c = color * step(uv.y, level) * step(0.18, k.x) * step(0.3, k.y) * (0.5 + uv.y);
	}
	c *= 1.0 - glitch * 0.6;
	ALBEDO = c * exp(-pow(distance(world, CAMERA_POSITION_WORLD) * 0.0105, 1.6));
}
