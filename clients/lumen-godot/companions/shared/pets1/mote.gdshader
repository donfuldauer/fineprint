// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Draws every speck that a companion can shed, and the little signs over its head.
// spray.gdshader sends kind, angle, size and "is a sign" in the custom data.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform;

varying flat vec4 tint;
varying flat vec2 look; // Kind and angle.

void vertex() {
	tint = COLOR;
	look = INSTANCE_CUSTOM.xy;
	vec4 at = VIEW_MATRIX * vec4(MODEL_MATRIX[3].xyz, 1.0);
	// Signs come forward so that ears and horns never hide them.
	if (INSTANCE_CUSTOM.w > 0.5) at.xyz *= 0.93;
	UV = VERTEX.xy;
	at.xy += VERTEX.xy * INSTANCE_CUSTOM.z * 0.5;
	VERTEX = at.xyz;
	NORMAL = vec3(0.0, 0.0, 1.0);
}

float seg(vec2 p, vec2 a, vec2 b) {
	vec2 v = b - a;
	return length(p - a - v * clamp(dot(p - a, v) / dot(v, v), 0.0, 1.0));
}
/// Distance to the outline of a drawn thing.
float outline(vec2 p, int kind) {
	float r = length(p), w = atan(p.y, p.x), d;
	if (kind == 3) return length(p * vec2(1.75 + 0.5 * p.y, 1.05)) - 0.85;
	if (kind == 4) {
		vec2 q = vec2(abs(p.x), p.y + 0.12) * 1.18;
		q.y -= 0.62 * sqrt(q.x) * 0.9;
		return (length(q * vec2(1.0, 1.05)) - 0.72) * 0.7;
	}
	if (kind == 5) return min(seg(p, vec2(0.0, 0.62), vec2(0.0, -0.08)) - mix(0.1, 0.2, smoothstep(-0.1, 0.6, p.y)), length(p - vec2(0.0, -0.62)) - 0.17);
	if (kind == 6) {
		vec2 q = p - vec2(0.0, 0.3);
		float arc = abs(length(q) - 0.36) - 0.13;
		if (q.x < 0.0 && q.y < 0.05) arc = length(q - vec2(-0.36, 0.05)) - 0.13;
		return min(min(arc, seg(p, vec2(0.02, -0.06), vec2(0.0, -0.24)) - 0.13), length(p - vec2(0.0, -0.66)) - 0.16);
	}
	if (kind == 7) return min(min(length((p - vec2(-0.22, -0.52)) * vec2(0.85, 1.1)) - 0.24, seg(p, vec2(-0.02, -0.5), vec2(-0.02, 0.6)) - 0.07), seg(p, vec2(-0.02, 0.6), vec2(0.42, 0.28)) - 0.11);
	if (kind == 8) return min(length(p - vec2(0.0, -0.25)) - 0.48, max(abs(p.x) - 0.42 * (0.9 - p.y) * 0.62, max(-p.y - 0.25, p.y - 0.85)));
	if (kind == 9) return max(r - 0.66 - 0.14 * smoothstep(-0.2, 0.2, cos(w * 8.0)), 0.3 - r);
	return max(abs(fract(r * 2.2 - w / TAU) - 0.5) / 2.2 - 0.12, r - 0.86);
}

void fragment() {
	int kind = int(look.x + 0.5);
	float c = cos(look.y), s = sin(look.y), r, a;
	vec2 p = mat2(vec2(c, -s), vec2(s, c)) * UV;
	vec3 color = tint.rgb;
	r = length(p);
	if (kind == 0) {
		a = pow(max(1.0 - r, 0.0), 2.2) * 0.75 + smoothstep(0.32, 0.12, r);
		ALBEDO = color * a * tint.a;
		ALPHA = a * tint.a * 0.15;
	} else if (kind == 1) {
		a = pow(max(1.0 - r, 0.0), 2.0) * (0.035 / (abs(p.x * p.y) * 6.0 + 0.03)) + smoothstep(0.2, 0.05, r);
		a = min(a, 1.4) * smoothstep(1.0, 0.5, r);
		ALBEDO = color * a * tint.a;
		ALPHA = a * tint.a * 0.1;
	} else {
		if (kind == 2) {
			r = length(p + 0.1 * sin(p.yx * 5.0 + look.y * 3.0));
			a = smoothstep(0.95, 0.15, r) * 0.6;
			color *= 0.75 + 0.35 * p.y;
		} else {
			float d = outline(p, kind), e = fwidth(d) + 0.01;
			a = smoothstep(e, -e, d);
			if (kind == 3) color *= 0.72 + 0.4 * smoothstep(-0.8, 0.8, p.y + p.x);
			else {
				// Signs wear a dark outline to read on any table.
				color = mix(vec3(0.02, 0.012, 0.02), color * (0.85 + 0.35 * p.y), a);
				a = smoothstep(e, -e, d - 0.11);
			}
		}
		ALBEDO = color * a * tint.a;
		ALPHA = a * tint.a;
	}
}
