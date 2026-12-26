// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Camera-facing polylines in six styles. VfxRibbons builds the mesh every frame.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform;
#include "res://vfx/common.gdshaderinc"
#include "res://vfx/surroundings.gdshaderinc"

uniform sampler2D glyphs : filter_linear;

/// Side -1..1, progress 0..1, length so far, width.
varying vec4 strip;
varying vec4 color;
varying vec3 tint;
varying float kind;
varying vec3 facing;
varying vec3 across;

void vertex() {
	facing = normalize(CAMERA_POSITION_WORLD - VERTEX);
	across = cross(NORMAL, facing);
	across /= max(length(across), 0.05);
	strip = CUSTOM0;
	color = CUSTOM1;
	tint = CUSTOM2.rgb;
	kind = CUSTOM2.a;
	POSITION = PROJECTION_MATRIX * (VIEW_MATRIX * vec4(VERTEX + across * strip.x * strip.w, 1.0));
}

void fragment() {
	float s = strip.x, d = min(abs(s), 1.0), u = clamp(strip.y, 0.0, 1.0), len = strip.z, style = floor(kind + 0.001), seed = fract(kind) * 7.0;
	vec3 c = color.rgb;
	float a = color.a;
	vec4 n = nz(vec2(len * 0.22 - TIME * 0.9 + seed, s * 0.16 + seed)), o;
	if (style < 0.5) { // energy: hot core and glow
		float core = smoothstep(0.24, 0.04, d), glow = pow(1.0 - d, 2.6);
		o = vec4((mix(c, vec3(top(c)), 0.65) * core * 1.3 + c * glow * 0.6) * a, 0.0);
	} else if (style < 1.5) { // fire: eroding tail
		float body = (1.0 - d * d) * 1.25 - (1.0 - u) * 1.05 + (n.r - 0.5) * 1.3;
		float f = smoothstep(0.05, 0.55, body - smoothstep(0.95, 1.0, u) * 1.2);
		vec3 fire = mix(tint, c, smoothstep(0.1, 0.8, body));
		fire = mix(fire, top(c) * vec3(1.0, 0.85, 0.5), smoothstep(0.75, 1.5, body));
		o = vec4(fire * f * a, f * a * 0.15);
	} else if (style < 2.5) { // shade: covering smoke with a rim
		float body = 1.0 - d + (n.r - 0.5) * 1.1 - pow(1.0 - u, 2.0) * 0.8;
		float f = smoothstep(0.1, 0.5, body), rim = f * (1.0 - smoothstep(0.3, 0.75, body));
		o = vec4((c * 0.6 + tint * rim * 1.6 + tint * 0.25 * n.b) * f * a, f * a * 0.9);
	} else if (style < 3.5) { // water: glassy
		float edge = smoothstep(1.0, 0.86, d);
		float line = smoothstep(0.45, 0.95, d) * edge + smoothstep(0.62, 0.95, n.b) * 0.9 * edge + smoothstep(0.12, 0.0, abs(s + 0.35)) * 0.8;
		o = vec4((c * 0.3 * edge + c * line + vec3(1.6) * pow(line, 3.0) * 0.3) * a, edge * a * 0.35);
	} else if (style > 4.5) { // glyph: falling signs
		float w = max(strip.w, 0.01), cell = floor(len / (w * 2.2)), beat = floor(TIME * (5.0 + 9.0 * hash1(cell + seed)));
		vec2 q = vec2(s * 0.5 + 0.5, 1.0 - fract(len / (w * 2.2)));
		float id = floor(hash2(vec2(cell + seed * 9.0, beat)) * 64.0);
		vec2 t = textureLod(glyphs, upright((vec2(mod(id, 8.0), floor(id / 8.0)) + clamp(q, 0.03, 0.97)) / 8.0), 0.0).rg;
		float lead = smoothstep(0.86, 1.0, u), tail = pow(u, 1.6);
		vec3 rgb = mix(tint, c, tail) * (t.r * 1.1 + t.g * 0.7) * (0.25 + tail);
		rgb += vec3(1.4, 1.9, 2.2) * t.r * lead + c * pow(1.0 - d, 2.0) * 0.12 * tail;
		o = vec4(rgb * a, t.r * 0.3 * a);
	} else { // vine: lit, solid
		float cover = smoothstep(1.0, 0.9, d);
		vec4 bark = nz(vec2(s * 0.14 + seed, len * 0.35));
		vec3 normal = normalize(facing * sqrt(max(0.02, 1.0 - d * d)) + across * s + (bark.rgb - 0.5) * 0.7);
		vec3 rgb = c * (0.45 + bark.r * 0.9) * (key_light * max(dot(normal, key_direction), 0.0) + ambient(normal));
		rgb += tint * smoothstep(0.72, 0.95, bark.b) * (0.6 + 0.4 * sin(TIME * 5.0 + len * 3.0));
		o = vec4(rgb * cover * a, cover * a);
	}
	if (o.a + top(o.rgb) < 0.003) discard;
	ALBEDO = o.rgb;
	ALPHA = o.a;
}
