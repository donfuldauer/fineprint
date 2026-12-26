// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
// Lift, gain, saturation, vignette and the filmic curve of the web version. Reads linear light.
uniform float exposure = 1.0;
uniform float saturation = 1.0;
uniform float vignette = 0.3;
uniform vec3 lift = vec3(0.0);
uniform vec3 gain = vec3(1.0);

vec3 filmic(vec3 c) {
	const mat3 IN = mat3(vec3(0.59719, 0.07600, 0.02840), vec3(0.35458, 0.90834, 0.13383), vec3(0.04823, 0.01566, 0.83777));
	const mat3 OUT = mat3(vec3(1.60475, -0.10208, -0.00327), vec3(-0.53108, 1.10813, -0.07276), vec3(-0.07367, -0.00605, 1.07602));
	c = IN * (c * exposure / 0.6);
	c = (c * (c + 0.0245786) - 0.000090537) / (c * (0.983729 * c + 0.4329510) + 0.238081);
	return clamp(OUT * c, 0.0, 1.0);
}

void fragment() {
	vec2 q = UV - 0.5;
	vec3 c = textureLod(TEXTURE, UV, 0.0).rgb;
	float luma = dot(c, vec3(0.2126, 0.7152, 0.0722));
	c = mix(vec3(luma), c, saturation) * gain + lift * (1.0 - clamp(luma, 0.0, 1.0));
	c = filmic(max(c * (1.0 - vignette * smoothstep(0.12, 0.62, dot(q, q) * 1.25)), 0.0));
	COLOR = vec4(mix(c * 12.92, 1.055 * pow(c, vec3(0.41666)) - 0.055, step(0.0031308, c)), 1.0);
}
