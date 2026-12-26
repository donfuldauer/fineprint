// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, shadows_disabled, fog_disabled;
// Halo, vapour, light and shadow around and below a card, in one premultiplied quad.
#include "common.gdshaderinc"

// Cuts every halo into its own dash pattern, for players who cannot rely on hue.
global uniform bool card_halo_patterns;
// Same meaning as in front.gdshaderinc.
uniform vec4 state_a = vec4(0.0);
uniform vec4 state_b = vec4(0.0);
uniform vec4 state_c = vec4(0.0);
// Linear colors at both ends of the outline. A of the first is the strength.
uniform vec4 halo_a = vec4(0.0);
uniform vec4 halo_b = vec4(0.0);
// 1 playable, 2 target, 3 selected, 4 attacking, 5 blocking, 6 source, 7 danger.
uniform float halo_kind = 0.0;
// Height above the table.
uniform float hover = 0.0;

const float MARGIN = 0.62;
varying vec2 spot;
varying vec3 eye;

void vertex() {
	VERTEX = vec3(VERTEX.xy * 2.0 * (half_size + MARGIN), VERTEX.z);
	spot = VERTEX.xy;
	eye = (inverse(MODEL_MATRIX) * vec4(CAMERA_POSITION_WORLD, 1.0)).xyz - VERTEX;
}

void fragment() {	vec2 p = spot;
	float fine = 0.0;
	float d = -edge(p), t = card_time + seed * 20.0, m = morph;
	vec3 V = normalize(eye);
	vec3 light = vec3(0.0);
	// Shadow on the table below, seen through this quad.
	vec2 drop = p - V.xy / max(V.z, 0.35) * hover;
	float s = -edge(drop), soft = 0.05 + hover * 0.62;
	float shade = pow(smoothstep(soft, -soft * 0.9, s), 1.4) * mix(0.62, 0.55, sat(hover * 3.0));
	float outer = 0.6 - max(max(abs(p.x) - half_size.x, abs(p.y) - half_size.y), 0.0);
	shade *= smoothstep(0.0, 0.12, outer);
	float dd = max(d, 0.0);
	float n1 = noise(p * 0.55 + vec2(0.0, -t * 0.06)).r, n2 = noise(p * 1.3 + vec2(t * 0.03, -t * 0.13)).r;

	if (halo_a.a > 0.004) {
		vec2 q = p / half_size;
		float circle = atan(q.y, q.x) / 6.2831853 + 0.5;
		vec3 c = mix(halo_a.rgb, halo_b.rgb, smoothstep(0.3, 0.7, 0.5 + 0.5 * dot(normalize(p + 1e-5), vec2(cos(t * 0.5), sin(t * 0.5)))));
		float flick = 0.04 + mix(0.11, 0.17, m) * smoothstep(0.25, 0.85, n1 * 0.65 + n2 * 0.45);
		float line = smoothstep(0.03, 0.012, abs(d - 0.012)), tongue = exp(-dd / flick * 2.2);
		float beat = 0.85 + 0.15 * sin(t * 3.2);
		if (card_halo_patterns) {
			// A second cue besides hue: the outline is cut differently for every meaning.
			float cut = 1.0, turnk = circle * 40.0;
			line = smoothstep(0.044, 0.03, abs(d - 0.03));
			if (halo_kind < 1.5) cut = 1.0;
			else if (halo_kind < 2.5) cut = step(0.42, fract(turnk * 0.5 + t * 0.5));
			else if (halo_kind < 3.5) { cut = step(0.3, abs(d - 0.032) * 40.0); }
			else if (halo_kind < 4.5) cut = step(d * 14.0, abs(fract(turnk) - 0.5) * 1.9);
			else if (halo_kind < 5.5) cut = step(0.7, fract(turnk * 0.8)) + step(fract(turnk * 0.8), 0.16);
			else if (halo_kind < 6.5) cut = step(0.6, fract(turnk * 1.5));
			else cut = step(0.18, abs(fract(turnk * 0.7) - 0.5) - 0.02);
			line *= sat(cut);
			tongue *= 0.45;
		}
		light += c * halo_a.a * beat * (line * 1.7 + tongue * 0.62);
	}
	if (m > 0.01) {
		if (state_a.x > 0.004) {
			float rise = noise(vec2(p.x * 0.9, p.y * 0.7 - t * 0.11)).r * 0.65 + noise(vec2(p.x * 2.1 + 0.4, p.y * 1.5 - t * 0.21)).g * 0.35;
			float v = smoothstep(0.24, 0.0, dd - (rise - 0.52) * 0.36 - 0.05 * smoothstep(-0.3, 0.6, p.y)) * smoothstep(0.36, 0.72, rise + 0.06);
			light += mix(vec3(0.015, 0.13, 0.03), vec3(0.16, 0.8, 0.07), v * v) * v * state_a.x * 0.7;
			shade = max(shade, v * 0.62 * state_a.x);
		}
		if (state_a.y > 0.004) {
			float w = fract(t * 0.38), ring = smoothstep(0.075, 0.0, abs(d - w * 0.34)) * (1.0 - w);
			light += vec3(1.0, 0.56, 0.13) * state_a.y * (exp(-dd * 11.0) * (0.42 + 0.2 * sin(t * 2.4)) + ring * 0.34);
		}
		if (state_a.z > 0.004) {
			float seg = 0.6 + 0.4 * sin(atan(p.y, p.x) * 3.0 - t * 1.4);
			light += vec3(1.0, 0.68, 0.28) * state_a.z * (smoothstep(0.012, 0.003, abs(d - 0.05)) * seg * 0.6 + exp(-dd * 16.0) * 0.1);
		}
		if (state_a.w > 0.004) light += vec3(0.22, 0.55, 1.0) * state_a.w * exp(-dd * 13.0) * (0.22 + 0.12 * n1);
		if (state_b.y > 0.004) {
			float crack = noise(p * 0.5 + seed).b;
			float ground = smoothstep(0.17, 0.0, dd) * state_b.y;
			shade = max(shade, smoothstep(0.2, 0.05, crack) * ground * 0.85);
			light += vec3(1.0, 0.32, 0.06) * smoothstep(0.09, 0.0, crack) * ground * ground * 0.8;
		}
		if (state_b.z > 0.004) {
			float tail = smoothstep(0.0, 0.05, -p.y - half_size.y + 0.05) * smoothstep(0.56, 0.0, -p.y - half_size.y) * smoothstep(half_size.x + 0.03, half_size.x - 0.08, abs(p.x));
			float st = noise(vec2(p.x * 2.6, p.y * 0.1 + t * 0.7)).g * noise(vec2(p.x * 4.4 + 0.4, p.y * 0.14 + t * 1.1)).r;
			light += mix(vec3(1.0, 0.17, 0.02), vec3(1.0, 0.36, 0.07), st) * smoothstep(0.28, 0.6, st) * tail * state_b.z * 1.15;
		}
		if (state_b.w > 0.004) {
			// Horns curl off the upper corners, with low flame between them.
			vec2 h = vec2(abs(p.x), p.y - half_size.y);
			float horn = max(length(h - vec2(0.255, 0.115)) - 0.2, 0.175 - length(h - vec2(0.2, 0.185)));
			horn = max(horn, -h.y - 0.09);
			float solid = smoothstep(0.006, -0.004, horn) * state_b.w;
			float fl = noise(vec2(p.x * 1.1, p.y * 0.55 - t * 0.33)).r, hi = smoothstep(0.24 * fl + 0.03, 0.0, h.y) * step(-0.05, h.y) * smoothstep(0.42, 0.2, h.x);
			light += vec3(1.0, 0.13, 0.05) * hi * smoothstep(0.35, 0.7, fl + 0.12) * state_b.w * 1.3;
			light = mix(light, vec3(0.05, 0.02, 0.025) + vec3(1.0, 0.16, 0.05) * smoothstep(-0.016, 0.0, horn) * 0.6 + vec3(0.12, 0.05, 0.05) * smoothstep(-0.06, -0.02, horn), solid);
			light += vec3(1.0, 0.12, 0.04) * exp(-max(horn, 0.0) * 34.0) * 0.16 * state_b.w;
			shade = max(shade, solid);
		}
		if (state_c.x > 0.004) {
			float a = atan(p.y, p.x), w = noise(turn(t * 0.1 + dd) * p * 0.6).r;
			float wisp = smoothstep(0.26, 0.0, dd) * smoothstep(0.42, 0.8, w) * state_c.x * 0.5;
			light += vec3(0.42, 0.52, 0.68) * wisp;
			shade = max(shade, wisp * 0.6);
		}
	}
	float keep = (1.0 - smoothstep(0.1, 0.75, dissolve)) * smoothstep(0.0, 0.1, outer);
	if (shade * keep + luma(light * keep) < 0.002) discard;
	ALBEDO = light * keep;
	ALPHA = shade * keep;
}
