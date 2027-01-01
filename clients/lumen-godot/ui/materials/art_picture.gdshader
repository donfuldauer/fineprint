// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
#include "lean.gdshaderinc"
#include "blend.gdshaderinc"
// A cropped illustration in a rounded shape, over a painted ground while it is missing.

instance uniform vec2 size = vec2(100.0);
/// The part of the texture that is seen: position and size.
instance uniform vec4 region = vec4(0.0, 0.0, 1.0, 1.0);
instance uniform float radius = 6.0;
instance uniform float has_art = 0.0;
/// Multiplies saturation and brightness.
instance uniform vec2 grade = vec2(1.0);
/// 1: darkens the lower part for text. 2: darkens the rim, for a portrait in a ring.
instance uniform float shade = 0.0;
instance uniform vec2 lean = vec2(0.0);
// Without source_color: Godot would turn it into linear light, and the interface blends in sRGB.
instance uniform vec4 hue = vec4(0.79, 0.82, 0.86, 1.0);
/// 0..1 red flash of a portrait that was hurt.
instance uniform float hurt = 0.0;
/// 1: a band of light wanders over the picture now and then.
instance uniform float sheen = 0.0;
/// Pointer on the picture, -1..1 each, and how much light follows it.
instance uniform vec3 glare = vec3(0.0);

// In a fragment COLOR already holds the texture, so the tint of the node comes from here.
varying vec4 tint;

void vertex() { tint = COLOR; VERTEX = lean_point(VERTEX - size * 0.5, lean) + size * 0.5; }

/// The picture without the grain that a small copy of a large one has: the average over the whole screen pixel.
vec3 painting(sampler2D from, vec2 uv, vec2 pixel) {
	vec2 wide = pixel * region.zw, texels = wide * vec2(textureSize(from, 0));
	int n = int(clamp(ceil(max(texels.x, texels.y) * 0.5), 1.0, 4.0));
	vec3 sum = vec3(0.0);
	for (int i = 0; i < n * n; i++) sum += textureLod(from, region.xy + uv * region.zw + ((vec2(ivec2(i % n, i / n)) + 0.5) / float(n) - 0.5) * wide, 0.0).rgb;
	return sum / float(n * n);
}

void fragment() {
	vec2 p = UV * size, q = abs(p - size * 0.5) - size * 0.5 + radius;
	float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - radius, px = fwidth(p.y);
	vec3 ground = mix(mix(vec3(0.106, 0.09, 0.133), hue.rgb, 0.55), vec3(0.055, 0.043, 0.075), UV.y);
	ground = mix(mix(hue.rgb, vec3(1.0), 0.3), ground, clamp(length((UV - vec2(0.5, 0.34)) / vec2(0.9, 0.6)) / 0.7, 0.0, 1.0));
	vec3 c = mix(ground, painting(TEXTURE, UV, fwidth(UV)), has_art);
	c = mix(vec3(dot(c, vec3(0.213, 0.715, 0.072))), c, grade.x) * grade.y;
	if (shade == 1.0) {
		float a = UV.y < 0.58 ? mix(0.0, 0.55, clamp((UV.y - 0.34) / 0.24, 0.0, 1.0)) : mix(0.55, 0.95, (UV.y - 0.58) / 0.42);
		c = mix(c, vec3(0.039, 0.027, 0.051), a);
	} else if (shade == 2.0) {
		c *= 1.0 - 0.8 * smoothstep(-7.0, 0.0, d);
		c = mix(c, vec3(0.03, 0.024, 0.043), 0.85 * smoothstep(0.62, 1.0, UV.y));
	}
	if (sheen > 0.0) {
		float at = mix(-1.1, 2.3, smoothstep(0.3, 0.75, fract(TIME / 4.5)));
		float band = abs(dot(p / size.x - vec2(at, 0.7), vec2(0.906, 0.423))) / 0.4;
		c = mix(c, overlay(c, vec3(1.0)), sheen * 0.75 * max(1.0 - band, 0.0));
	}
	c = mix(c, soft_light(c, vec3(1.0)), glare.z * 0.42 * clamp(1.0 - length((UV - 0.5 - glare.xy * 0.5) * vec2(1.0, size.y / size.x)) / 0.62, 0.0, 1.0));
	c = mix(c, vec3(dot(c, vec3(0.6, 0.6, 0.2))) * vec3(1.6, 0.25, 0.2), hurt);
	COLOR = vec4(c, 1.0 - smoothstep(-0.5 * px, 0.5 * px, d)) * tint;
}
