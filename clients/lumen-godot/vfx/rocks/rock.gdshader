// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Broken stone. COLOR.a is the heat that still glows in its seams, UV and UV2.x the place on the face.
shader_type spatial;
render_mode unshaded, fog_disabled;
#include "res://vfx/common.gdshaderinc"
#include "res://vfx/surroundings.gdshaderinc"

varying vec3 local;
varying vec3 world;
varying vec3 normal;
varying vec3 face;

void vertex() {
	local = VERTEX;
	world = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz;
	normal = normalize(mat3(MODEL_MATRIX) * NORMAL);
	face = vec3(UV, UV2.x);
}

void fragment() {
	vec4 t = nz(local.xy * 0.35 + local.z * 0.27), g = nz(local.zx * 0.8 + local.y * 0.6);
	vec3 n = normalize(normal + (g.rgb - 0.5) * 0.45), look = normalize(CAMERA_POSITION_WORLD - world);
	float edge = smoothstep(0.16, 0.0, min(face.x, min(face.y, face.z)));
	vec3 base = COLOR.rgb * (0.45 + t.r * 0.75) * (0.8 + g.a * 0.4) + COLOR.rgb * edge * 0.12;
	vec3 light = key_light * max(dot(n, key_direction), 0.0) + ambient(n);
	vec3 q = glow_position - world;
	float d = dot(q, q);
	light += glow_light * sat(dot(n, q) / sqrt(d + 0.01) + 0.25) / (1.0 + d * 0.5);
	vec3 c = base * light + sky_light * pow(1.0 - max(dot(n, look), 0.0), 3.0) * 0.25;
	// Heat from below: undersides and seams glow while the stone is fresh.
	ALBEDO = c + glow_light * 0.06 * COLOR.a * (smoothstep(0.55, 0.9, t.b) + sat(-n.y));
}
