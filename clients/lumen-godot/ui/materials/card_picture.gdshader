// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type canvas_item;
#include "lean.gdshaderinc"
// A flat card: round corners, a sheen while it is painted, a glare that follows the pointer, foil,
// a soft shadow and the ring of a chosen card. The quad reaches `PAD` beyond the card.

uniform vec4 gold : source_color = vec4(1.0, 0.941, 0.804, 1.0);
uniform vec4 line : source_color = vec4(0.894, 0.765, 0.525, 0.26);
instance uniform vec2 size = vec2(100.0, 140.0);
/// Pointer on the card, -1..1 each.
instance uniform vec2 pointer = vec2(0.0);
instance uniform vec2 lean = vec2(0.0);
/// 0 waiting .. 1 painted.
instance uniform float ready = 0.0;
/// 1 for a card back or a picture that failed.
instance uniform float blank = 0.0;
instance uniform float foil = 0.0;
/// 0..1 for each: pointer over the card, card chosen.
instance uniform float glare = 0.0;
instance uniform float chosen = 0.0;
instance uniform float hover = 0.0;
instance uniform float shadow = 0.55;
// Without source_color: Godot would turn it into linear light, and the interface blends in sRGB.
instance uniform vec4 hue = vec4(0.894, 0.765, 0.525, 1.0);
/// Crops the picture for thumbnails: position and size within the texture.
instance uniform vec4 region = vec4(0.0, 0.0, 1.0, 1.0);

const float PAD = 32.0;

// In a fragment COLOR already holds the texture, so the tint of the node comes from here.
varying vec4 tint;

void vertex() { tint = COLOR; VERTEX = lean_point(VERTEX - size * 0.5, lean) + size * 0.5; }

float rounded(vec2 p, vec2 half_size, float r) {
	vec2 q = abs(p) - half_size + r;
	return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}
vec3 soft_light(vec3 a, vec3 b) { return mix(a - (1.0 - 2.0 * b) * a * (1.0 - a), a + (2.0 * b - 1.0) * (sqrt(a) - a), step(0.5, b)); }
vec3 overlay(vec3 a, vec3 b) { return mix(2.0 * a * b, 1.0 - 2.0 * (1.0 - a) * (1.0 - b), step(0.5, a)); }
vec4 rainbow(float t) {
	const vec4 stops[7] = vec4[7](vec4(1.0, 0.373, 0.635, 0.22), vec4(1.0, 0.839, 0.373, 0.34), vec4(0.42, 1.0, 0.612, 0.46), vec4(0.373, 0.816, 1.0, 0.58), vec4(0.714, 0.471, 1.0, 0.70), vec4(0.0), vec4(0.0));
	float a = smoothstep(0.08, 0.22, t) * (1.0 - smoothstep(0.70, 0.88, t));
	vec3 c = stops[0].rgb;
	for (int i = 0; i < 4; i++) c = mix(c, stops[i + 1].rgb, clamp((t - stops[i].a) / 0.12, 0.0, 1.0));
	return vec4(c, a);
}

void fragment() {
	vec2 p = UV * (size + PAD * 2.0) - PAD, uv = p / size;
	float px = fwidth(p.y), r = size.x * 0.046 * step(region.z, 1.5) * step(0.999, region.z);
	float d = rounded(p - size * 0.5, size * 0.5, r);
	float inside = 1.0 - smoothstep(-0.5 * px, 0.5 * px, d);
	vec3 waiting = mix(vec3(0.11, 0.094, 0.129), vec3(0.216, 0.188, 0.227), smoothstep(0.55, 0.0, abs(fract(uv.x * 0.36 + uv.y * 0.12 - TIME / 1.6) - 0.5) * 2.0));
	vec3 back = mix(mix(vec3(0.133, 0.11, 0.165), hue.rgb, 0.45), vec3(0.063, 0.051, 0.082), clamp(length((uv - vec2(0.5, 0.4)) * vec2(1.0, 1.0)) / 0.78, 0.0, 1.0));
	float rim = max(1.0 - smoothstep(0.5, 1.2, abs(d + 0.6)), 1.0 - smoothstep(0.5, 1.2, abs(d + 5.5)));
	back = mix(back, line.rgb, rim * line.a * 2.0);
	vec4 painted = texture(TEXTURE, region.xy + clamp(uv, 0.0, 1.0) * region.zw);
	vec3 c = mix(waiting, mix(painted.rgb, back, blank), ready);
	if (foil > 0.5 && blank < 0.5) {
		float turn = radians(25.0 + pointer.x * 18.0);
		vec4 f = rainbow(0.5 + (dot(uv - 0.5, vec2(cos(turn), sin(turn))) - dot(pointer, vec2(0.35, 0.3))) * 0.5);
		c = mix(c, overlay(c, f.rgb), f.a * mix(0.24, 0.8, glare) * ready);
	}
	float light = clamp(1.0 - length((uv - 0.5 - pointer * 0.5) * vec2(1.0, 1.4)) / 0.62, 0.0, 1.0);
	c = mix(c, soft_light(c, vec3(1.0)), light * 0.42 * glare * ready);
	float soft = rounded(p - size * 0.5 - vec2(0.0, mix(8.0, 14.0, hover)), size * 0.5, 10.0);
	float dark = shadow * (1.0 - smoothstep(-14.0, 18.0 + hover * 8.0, soft));
	float warm = max(0.45 * hover, 0.8 * chosen) * exp(-max(d, 0.0) * max(d, 0.0) / 260.0) * step(0.0, d);
	float ring = chosen * (1.0 - smoothstep(3.0 - px * 0.5, 3.0 + px * 0.5, d));
	vec4 around = vec4(mix(vec3(0.0), vec3(1.0, 0.76, 0.4), warm / max(warm + dark * (1.0 - warm), 0.001)), warm + dark * (1.0 - warm));
	around = mix(around, vec4(gold.rgb, 1.0), ring);
	float a = mix(painted.a, 1.0, max(blank, 1.0 - ready));
	COLOR = mix(around, vec4(c, 1.0), inside * a) * tint;
}
