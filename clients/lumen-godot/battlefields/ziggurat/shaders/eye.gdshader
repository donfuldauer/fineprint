// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
// Dark jade that fills with light when the guardian wakes.
#include "../../shared/shaders/place.gdshaderinc"
uniform vec3 color : source_color = vec3(0.024, 0.078, 0.055);
uniform vec3 glow : source_color = vec3(0.54, 1.0, 0.81);
uniform float power = 0.0;
varying vec3 world;

void vertex() { world = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz; }
void fragment() {
	vec3 n = (INV_VIEW_MATRIX * vec4(NORMAL, 0.0)).xyz;
	ALBEDO = color;
	ROUGHNESS = softened(0.15, NORMAL);
	IRRADIANCE = vec4(ambient_light(n), 1.0);
	RADIANCE = vec4(0.0, 0.0, 0.0, 1.0);
	EMISSION = glow * power + mirrored_light(n, normalize(CAMERA_POSITION_WORLD - world), ROUGHNESS, ALBEDO, 0.0);
}
