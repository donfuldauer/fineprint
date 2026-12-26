// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode cull_disabled;
// Every hard surface: painted vertices, brushed grime, rain on top faces and glow by channel.
// COLOR: paint. UV: metal, roughness. UV2 and CUSTOM0.x: linear color of the glow / 8. CUSTOM0.y: channel / 32.
#include "res://battlefields/shared/shaders/place.gdshaderinc"
#include "noise.gdshaderinc"
#include "power.gdshaderinc"
uniform float wet : hint_range(0.0, 1.0) = 0.35;
instance uniform float color_gain = 1.0; // For meshes whose vertex colors were scaled to fit 0..1.
varying vec3 paint;
varying flat vec3 glow;
varying vec3 local;
varying float up;

void vertex() {
	paint = to_linear(COLOR.rgb) * color_gain;
	glow = vec3(UV2, CUSTOM0.x) * 8.0 * power[int(CUSTOM0.y * 32.0 + 0.5)];
	local = VERTEX;
	up = NORMAL.y;
}

void fragment() {
	float grime = vnoise3(local * 2.3) * 0.5 + vnoise3(local * 7.0) * 0.3 + vnoise3(local * vec3(38.0, 5.0, 38.0)) * 0.2;
	float rough = clamp(UV.y + (grime - 0.5) * 0.45 - wet * smoothstep(0.6, 1.0, up) * smoothstep(0.42, 0.6, grime), 0.08, 1.0);
	vec3 n = normalize((INV_VIEW_MATRIX * vec4(NORMAL, 0.0)).xyz), eye = normalize((INV_VIEW_MATRIX * vec4(VIEW, 0.0)).xyz);
	ALBEDO = paint * (0.62 + grime * 0.72);
	METALLIC = UV.x;
	ROUGHNESS = softened(rough, n);
	IRRADIANCE = vec4(ambient_light(n), 1.0);
	RADIANCE = vec4(0.0, 0.0, 0.0, 1.0);
	EMISSION = glow + mirrored_light(n, eye, ROUGHNESS, ALBEDO, METALLIC);
}
