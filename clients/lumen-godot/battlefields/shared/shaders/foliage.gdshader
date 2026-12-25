// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode cull_disabled;
// Leaves that sway and let sunlight through.
// Vertices: COLOR rgb tint, a place along the blade. UV how far it bends, place across the blade (-1..1).
// A plant in a MultiMesh carries its tint in the custom data, with alpha 1.
#include "place.gdshaderinc"

uniform float sway = 0.13;
uniform float sway_rate = 0.9;
uniform float roughness : hint_range(0.0, 1.0) = 0.48;
uniform vec3 through : source_color = vec3(1.0, 1.04, 0.63); // Color of light that shines through a leaf.
#include "dapple.gdshaderinc"

varying vec3 world;
varying vec3 tint;
varying vec2 blade;
varying vec3 daylight;

void vertex() {
	bool crowd = INSTANCE_CUSTOM.a > 0.0;
	vec3 root = MODEL_MATRIX[3].xyz + (crowd ? vec3(0.0) : VERTEX * 0.4);
	float size = crowd ? length(MODEL_MATRIX[1].xyz) : 1.0, phase = root.x * 0.8 + root.z * 0.6;
	float slow = sin(place_drift * sway_rate + phase) + 0.5 * sin(place_drift * sway_rate * 1.73 + phase * 2.3);
	float flutter = sin(place_drift * sway_rate * 5.1 + VERTEX.x * 7.0 + VERTEX.y * 5.0 + phase * 9.0);
	VERTEX += vec3(slow * 0.8 + 0.35, flutter * 0.22 - 0.12 * abs(slow), slow * 0.45) * UV.x * sway * place_wind / max(size, 0.2);
	blade = vec2(UV.y, COLOR.a);
	tint = to_linear(COLOR.rgb) * (crowd ? INSTANCE_CUSTOM.rgb : vec3(1.0));
	world = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz;
}

void fragment() {
	float side = abs(blade.x), rib = 1.0 - smoothstep(0.02, 0.10, side);
	float vein = abs(fract(blade.y * 8.0 - side * 1.3) - 0.5) * 2.0;
	float veins = smoothstep(0.80, 0.98, vein) * smoothstep(1.0, 0.7, side);
	vec3 color = tint * (0.78 + 0.34 * vein * (1.0 - side * 0.5));
	color += color * (rib * 0.9 + veins * 0.45);
	ALBEDO = color * mix(1.0, 0.72, smoothstep(0.86, 1.0, side));
	ROUGHNESS = softened(roughness, NORMAL);
	vec3 n = (INV_VIEW_MATRIX * vec4(NORMAL, 0.0)).xyz;
	IRRADIANCE = vec4(ambient_light(n), 1.0);
	RADIANCE = vec4(0.0, 0.0, 0.0, 1.0);
	EMISSION = mirrored_light(n, normalize(CAMERA_POSITION_WORLD - world), ROUGHNESS, ALBEDO, 0.0);
	daylight = place_sun * dapple(world);
}

void light() {
	vec3 fresnel, spec = glint(NORMAL, VIEW, LIGHT, ROUGHNESS, vec3(0.04), fresnel);
	vec3 ray = clamp(dot(NORMAL, LIGHT), 0.0, 1.0) * ATTENUATION * LIGHT_COLOR * shaded(daylight, LIGHT_IS_DIRECTIONAL);
	DIFFUSE_LIGHT += ray * (1.0 - fresnel) / PI;
	SPECULAR_LIGHT += ray * spec;
	// Only the key light is strong enough to glow through, and it does so in the shade as well.
	if (dot(LIGHT, (VIEW_MATRIX * vec4(place_key, 0.0)).xyz) > 0.999) DIFFUSE_LIGHT += through * LIGHT_COLOR * daylight * (0.10 + 0.32 * clamp(dot(-NORMAL, LIGHT), 0.0, 1.0));
}
