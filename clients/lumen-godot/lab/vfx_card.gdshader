// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Square tile with a frame. Burns away from noise, as cards do.
shader_type spatial;

uniform sampler2D art : source_color, filter_linear_mipmap;
uniform sampler2D noise : repeat_enable, filter_linear;
instance uniform float dissolve = 0.0;
instance uniform vec3 ember = vec3(1.0);
instance uniform vec4 flash = vec4(0.0);

varying vec3 place;

void vertex() { place = VERTEX; }
void fragment() {
	vec2 uv = place.xy + 0.5;
	float edge = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
	float n = texture(noise, place.xy * 0.42).r * 0.62 + texture(noise, place.xy * 1.3).g * 0.26 + uv.y * 0.3;
	float d = n - mix(0.26, 1.16, dissolve);
	if (dissolve > 0.001 && d < 0.0) discard;
	vec3 c = mix(vec3(0.62, 0.55, 0.38), texture(art, vec2(uv.x, 1.0 - uv.y)).rgb, step(0.045, edge));
	ALBEDO = mix(c, flash.rgb, flash.a * 0.7);
	ROUGHNESS = 0.6;
	EMISSION = flash.rgb * flash.a * flash.a + (dissolve > 0.001 ? ember * (1.0 - smoothstep(0.0, 0.055, d)) * 2.0 : vec3(0.0));
}
