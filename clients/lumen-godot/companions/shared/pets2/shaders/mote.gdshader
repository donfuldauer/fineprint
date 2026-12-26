// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled;
// Every speck a companion can shed, including the little signs that pop out over its head. For a quad
// of 2 x 2 and particles of motes.gdshader. INSTANCE_CUSTOM: angle, kind.
varying vec2 at;
varying vec4 color;
varying flat float kind;

float seg(vec2 p, vec2 a, vec2 b) { vec2 v = b - a; return length(p - a - v * clamp(dot(p - a, v) / dot(v, v), 0.0, 1.0)); }

void vertex() {
	kind = floor(INSTANCE_CUSTOM.y + 0.5);
	color = COLOR;
	float s = sin(INSTANCE_CUSTOM.x), c = cos(INSTANCE_CUSTOM.x);
	at = vec2(c * VERTEX.x + s * VERTEX.y, -s * VERTEX.x + c * VERTEX.y);
	float size = length(MODEL_MATRIX[0].xyz);
	vec4 centre = VIEW_MATRIX * vec4(MODEL_MATRIX[3].xyz, 1.0);
	// Signs come forward so that ears and horns never hide them.
	if (kind > 3.5) centre.xyz *= 0.93;
	MODELVIEW_MATRIX = mat4(vec4(size, 0.0, 0.0, 0.0), vec4(0.0, size, 0.0, 0.0), vec4(0.0, 0.0, size, 0.0), centre);
}

void fragment() {
	vec2 p = at;
	float r = length(p), a = 0.0, d = 1.0;
	vec3 c = color.rgb;
	if (kind < 1.5) {
		if (kind < 0.5) a = pow(max(1.0 - r, 0.0), 2.2) * 0.75 + smoothstep(0.32, 0.12, r);
		else {
			a = pow(max(1.0 - r, 0.0), 2.0) * (0.035 / (abs(p.x * p.y) * 6.0 + 0.03)) + smoothstep(0.2, 0.05, r);
			a = min(a, 1.4) * smoothstep(1.0, 0.5, r);
		}
		ALBEDO = c * a * color.a;
		ALPHA = a * color.a * (kind < 0.5 ? 0.15 : 0.1);
	} else {
		if (kind < 2.5) {
			a = smoothstep(0.95, 0.15, length(p + 0.1 * sin(p.yx * 5.0))) * 0.6;
			c *= 0.75 + 0.35 * p.y;
		} else {
			if (kind < 3.5) { d = length(p * vec2(1.75 + 0.5 * p.y, 1.05)) - 0.85; c *= 0.72 + 0.4 * smoothstep(-0.8, 0.8, p.y + p.x); }
			else if (kind < 4.5) { vec2 q = vec2(abs(p.x), p.y + 0.12) * 1.18; q.y -= 0.62 * sqrt(q.x) * 0.9; d = (length(q * vec2(1.0, 1.05)) - 0.72) * 0.7; }
			else if (kind < 5.5) d = min(seg(p, vec2(0.0, 0.62), vec2(0.0, -0.08)) - mix(0.1, 0.2, smoothstep(-0.1, 0.6, p.y)), length(p - vec2(0.0, -0.62)) - 0.17);
			else if (kind < 6.5) {
				vec2 q = p - vec2(0.0, 0.3);
				float arc = abs(length(q) - 0.36) - 0.13;
				if (q.x < 0.0 && q.y < 0.05) arc = length(q - vec2(-0.36, 0.05)) - 0.13;
				d = min(min(arc, seg(p, vec2(0.02, -0.06), vec2(0.0, -0.24)) - 0.13), length(p - vec2(0.0, -0.66)) - 0.16);
			}
			else if (kind < 7.5) d = min(min(length((p - vec2(-0.22, -0.52)) * vec2(0.85, 1.1)) - 0.24, seg(p, vec2(-0.02, -0.5), vec2(-0.02, 0.6)) - 0.07), seg(p, vec2(-0.02, 0.6), vec2(0.42, 0.28)) - 0.11);
			else if (kind < 8.5) { d = length(p - vec2(0.0, -0.25)) - 0.48; d = min(d, max(abs(p.x) - 0.42 * (0.9 - p.y) * 0.62, max(-p.y - 0.25, p.y - 0.85))); }
			else { d = max(abs(fract(r * 2.2 - atan(p.y, p.x) / TAU) - 0.5) / 2.2 - 0.12, r - 0.86); }
			float e = fwidth(d) + 0.01;
			a = smoothstep(e, -e, d);
			if (kind > 3.5) {
				// Signs wear a dark outline to read on any table.
				c = mix(vec3(0.02, 0.012, 0.02), c * (0.85 + 0.35 * p.y), a);
				a = smoothstep(e, -e, d - 0.11);
			}
		}
		ALBEDO = c * a * color.a;
		ALPHA = a * color.a;
	}
}
