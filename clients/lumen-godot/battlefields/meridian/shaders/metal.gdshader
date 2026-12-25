// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode cull_disabled;
// The one hard surface: vertex paint, brushed grime and glow. Vertices: COLOR paint, UV and UV2.x glow
// (linear), UV2.y the entry of `power` that drives it, CUSTOM0.xy metal and roughness.
#include "noise.gdshaderinc"
#include "lamps.gdshaderinc"
#include "res://stage/fog.gdshaderinc"
uniform float power[5]; // Table, rim, orrery, black hole, comet. Meridian writes them.
// On the narrow bevels of the setting, the web version loses part of the sun to the grain of its shadow map.
instance uniform float sun_highlight : hint_range(0.0, 1.0) = 1.0;
instance uniform float color_gain = 1.0; // For meshes whose vertex colors were scaled to fit 0..1.
varying vec3 paint;
varying vec3 glow;
varying vec2 surface;
varying vec3 local;
varying vec3 world;
varying vec3 world_normal;

void vertex() {
	paint = to_linear(COLOR.rgb) * color_gain;
	glow = vec3(UV, UV2.x) * power[int(UV2.y + 0.5)];
	surface = CUSTOM0.xy;
	local = VERTEX;
	world = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz;
	world_normal = MODEL_NORMAL_MATRIX * NORMAL;
}

void fragment() {
	vec3 n = normalize(world_normal) * (FRONT_FACING ? 1.0 : -1.0), eye = normalize(CAMERA_POSITION_WORLD - world);
	float grime = vnoise3(local * 2.3) * 0.5 + vnoise3(local * 7.0) * 0.3 + vnoise3(local * vec3(38.0, 5.0, 38.0)) * 0.2;
	ALBEDO = paint * (0.62 + grime * 0.72);
	METALLIC = surface.x;
	ROUGHNESS = softened(clamp(surface.y + (grime - 0.5) * 0.45, 0.08, 1.0), world_normal);
	IRRADIANCE = vec4(ambient_light(n), 1.0);
	RADIANCE = vec4(0.0, 0.0, 0.0, 1.0);
	EMISSION = glow + mirrored_light(n, eye, ROUGHNESS, ALBEDO, METALLIC);
	FOG = web_fog(VERTEX);
}

void light() {
	vec3 spec;
	DIFFUSE_LIGHT += lamp(NORMAL, VIEW, LIGHT, ROUGHNESS, mix(vec3(0.04), ALBEDO, METALLIC), LIGHT_COLOR * ATTENUATION, LIGHT_IS_DIRECTIONAL, spec);
	SPECULAR_LIGHT += spec * (LIGHT_IS_DIRECTIONAL && dot((INV_VIEW_MATRIX * vec4(LIGHT, 0.0)).xyz, place_key) > 0.99 ? sun_highlight : 1.0);
}
