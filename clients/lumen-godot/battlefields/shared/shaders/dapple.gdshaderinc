// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Shade that the sun's way leaves on everything: a canopy of leaves, or moonlight through windows.
group_uniforms shade;
uniform sampler2D canopy : filter_linear_mipmap, repeat_enable, hint_default_white;
uniform float canopy_amount : hint_range(0.0, 1.0) = 0.0;
uniform int canopy_kind : hint_enum("Leaves", "Windows") = 0;
uniform float lamp_shade : hint_range(0.0, 1.0) = 1.0; // How much of the shade and the sun's color falls on lamps too.
group_uniforms;

/// What dims a light: the sun is dimmed by all of the daylight, lamps as `lamp_shade` says.
vec3 shaded(vec3 daylight, bool sun) { return sun ? daylight : mix(vec3(1.0), daylight, lamp_shade); }

float dapple(vec3 p) {
	vec2 q = p.xz - place_key.xz / max(place_key.y, 0.2) * p.y;
	vec2 swing = vec2(sin(place_drift * 0.7 + q.y * 0.15), cos(place_drift * 0.53 + q.x * 0.12));
	if (canopy_kind == 1) {
		// Clouds pass the moon behind the tracery.
		float pane = texture(canopy, clamp(q / vec2(26.0, 20.0) + 0.5, 0.002, 0.998), 1.0).r;
		float cloud = 0.88 + 0.12 * sin(place_time * 0.21 + q.x * 0.08) * sin(place_time * 0.13 + 1.0 + q.y * 0.05);
		return mix(1.0, (0.30 + 1.05 * pane) * cloud, canopy_amount);
	}
	// Two leaf layers at different heights around a clearing that lets a broad pool of light in.
	float a = texture(canopy, q * 0.034 + swing * 0.012, 1.5).r;
	float b = texture(canopy, q.yx * 0.019 + 0.37 - swing.yx * 0.007, 3.0).r;
	vec2 pool = (q - vec2(-1.5, -0.8)) * vec2(0.115, 0.15);
	float gap = smoothstep(0.0, 0.62, a) * smoothstep(-0.05, 0.42, b + 0.42 * exp(-dot(pool, pool)));
	return mix(1.0, 0.16 + 1.25 * gap, canopy_amount);
}
