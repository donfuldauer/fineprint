// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode shadows_disabled;
// A sign cut into the stone that fills with light.
#include "../../shared/shaders/noise.gdshaderinc"
global uniform vec3 place_fill_sky;
global uniform vec3 place_fill_ground;
instance uniform float sign_seed = 4.0;
instance uniform float level = 0.0;

float glyph_bit(vec2 q, float seed) {
	if (q.x < 0.0 || q.x > 5.0 || q.y < 0.0 || q.y > 5.0) return 0.0;
	q.x = min(q.x, 5.0 - q.x);
	return step(0.42, hash1(q + seed * 13.0 + 200.0));
}
/// An invented, mirrored sign in the unit square.
float glyph(vec2 c, float seed) {
	vec2 g = c * 6.0 - 0.5, i = floor(g), f = fract(g);
	return smoothstep(0.35, 0.65, mix(mix(glyph_bit(i, seed), glyph_bit(i + vec2(1.0, 0.0), seed), f.x), mix(glyph_bit(i + vec2(0.0, 1.0), seed), glyph_bit(i + vec2(1.0, 1.0), seed), f.x), f.y));
}

void fragment() {
	vec2 q = (vec2(UV.x, 1.0 - UV.y) - 0.5) * 2.0;
	float g = max(glyph((q / 0.62) * 0.5 + 0.5, sign_seed), line(length(q) - 0.88, 0.09));
	ALBEDO = vec3(0.01033, 0.00605, 0.00304);
	ROUGHNESS = 0.9;
	SPECULAR = 0.0;
	IRRADIANCE = vec4(place_fill_sky, 1.0);
	RADIANCE = vec4(0.0, 0.0, 0.0, 1.0);
	ALPHA = g * 0.85;
	EMISSION = vec3(1.0, 0.55, 0.14) * level * 2.2 * g;
}
