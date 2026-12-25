// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
// Slow rays of light behind a moment of triumph, or behind the wordmark.

uniform vec4 warm : source_color = vec4(1.0, 0.776, 0.42, 0.55);
uniform vec4 warm_thin : source_color = vec4(1.0, 0.886, 0.667, 0.3);
uniform vec4 blue : source_color = vec4(0.47, 0.51, 0.863, 0.5);
uniform vec4 blue_thin : source_color = vec4(0.706, 0.745, 1.0, 0.25);
uniform float reach = 0.62;
uniform float period = 80.0;
/// Degrees: width of the wide ray, start and end of the thin one.
uniform vec3 rays = vec3(1.2, 9.0, 9.5);
/// Where the rays begin, as a part of the radius.
uniform float hole = 0.0;
instance uniform float cold = 0.0;
instance uniform float moving = 1.0;

void fragment() {
	vec2 p = (UV - 0.5) * 2.0;
	float r = length(p);
	float a = degrees(atan(p.x, -p.y)) - TIME * moving * 360.0 / period, px = max(fwidth(p.y) / max(r, 0.02) * 57.3, 0.02);
	float t = mod(a, 15.0);
	float wide = smoothstep(-px, px, min(t, rays.x - t)) + smoothstep(-px, px, min(t - 15.0, 15.0 + rays.x - t));
	float thin = smoothstep(-px, px, min(t - rays.y, rays.z - t));
	vec4 w = mix(warm, blue, cold), n = mix(warm_thin, blue_thin, cold);
	float alpha = wide * w.a + thin * n.a;
	COLOR = vec4(mix(n.rgb, w.rgb, clamp(wide, 0.0, 1.0)), alpha * (hole > 0.0 ? clamp((r - hole) / 0.12, 0.0, 1.0) * clamp((1.0 - r) / 0.7, 0.0, 1.0) : 1.0 - smoothstep(0.0, reach, r))) * COLOR;
}
