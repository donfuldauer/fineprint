// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
// A round token with a colored rim, for companions.

// Without source_color: Godot would turn it into linear light, and the interface blends in sRGB.
instance uniform vec4 hue = vec4(0.545, 0.533, 0.588, 1.0);

void fragment() {
	vec2 p = UV - 0.5;
	float r = length(p) / fwidth(UV.y), edge = 0.5 / fwidth(UV.y), one = edge / 40.0;
	vec3 core = mix(vec3(0.165, 0.133, 0.188), hue.rgb, 0.6);
	vec3 c = mix(core, vec3(0.071, 0.059, 0.09), clamp(length(UV - vec2(0.5, 0.28)) / 0.68, 0.0, 1.0));
	float d = edge - r;
	c = mix(c, c * 0.55, smoothstep(4.5 * one, 3.5 * one, d));
	c = mix(c, hue.rgb, 0.35 * smoothstep(3.5 * one, 4.0 * one, d) * smoothstep(5.5 * one, 5.0 * one, d));
	c = mix(c, mix(hue.rgb, vec3(1.0), 0.1), 0.85 * smoothstep(1.5 * one, 0.7 * one, d));
	COLOR = vec4(c, smoothstep(0.0, 1.0, d)) * COLOR;
}
