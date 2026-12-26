// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Shows the painted text of a floating number, facing the camera and over everything.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, depth_test_disabled, cull_disabled, fog_disabled, shadows_disabled, skip_vertex_transform;

uniform sampler2D text : filter_linear, repeat_disable;
/// Color of the halo, sRGB like the painted text.
uniform vec3 glow = vec3(1.0);
instance uniform float turn = 0.0;
instance uniform float fade = 1.0;
/// White-hot at the start.
instance uniform float heat = 0.0;

void vertex() {
	vec4 center = VIEW_MATRIX * vec4(MODEL_MATRIX[3].xyz, 1.0);
	float c = cos(turn), s = sin(turn);
	center.xy += mat2(vec2(c, s), vec2(-s, c)) * (VERTEX.xy * vec2(length(MODEL_MATRIX[0].xyz), length(MODEL_MATRIX[1].xyz)));
	POSITION = PROJECTION_MATRIX * center;
}

/// Premultiplied sRGB to premultiplied linear.
vec4 linear(vec4 c) { return vec4(pow(c.rgb / max(c.a, 0.004), vec3(2.2)) * c.a, c.a); }
/// The picture of a viewport has no smaller copies, so average what one pixel covers.
vec4 sharp(vec2 uv) {
	vec2 x = dFdx(uv), y = dFdy(uv);
	vec4 sum = vec4(0.0);
	for (int i = 0; i < 16; i++) sum += linear(texture(text, uv + (float(i % 4) / 4.0 - 0.375) * x + (float(i / 4) / 4.0 - 0.375) * y));
	return sum / 16.0;
}
/// Coverage of the text around a place, softened by `sigma` pixels.
float blurred(vec2 uv, float sigma) {
	vec2 texel = sigma / vec2(textureSize(text, 0));
	float sum = texture(text, uv).a * 0.4, total = 0.4;
	for (int i = 0; i < 40; i++) {
		// Sunflower pattern: even cover, and no visible rings.
		float r = 2.4 * sqrt((float(i) + 0.5) / 40.0), a = float(i) * 2.39996, w = exp(-r * r * 0.5);
		sum += texture(text, uv + vec2(cos(a), sin(a)) * r * texel).a * w;
		total += w;
	}
	return sum / total;
}

void fragment() {
	// Under the text lie a colored halo and a dark shadow.
	vec4 t = sharp(UV), under = vec4(glow, 1.0) * blurred(UV, 15.0);
	float shadow = 0.75 * blurred(UV - vec2(0.0, 7.0 / 256.0), 4.0);
	under = under * (1.0 - shadow) + vec4(0.0, 0.0, 0.0, shadow);
	t += linear(under) * (1.0 - t.a);
	ALBEDO = mix(t.rgb, vec3(1.3) * t.a, heat) * fade;
	ALPHA = t.a * fade;
}
