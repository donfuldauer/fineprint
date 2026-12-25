// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_add, cull_disabled, depth_draw_never, shadows_disabled, fog_disabled;
// A koi of light that swims where it stands. It looks along +x. UV.x above 2 marks the fins.
#include "noise.gdshaderinc"
global uniform float place_time;
uniform vec4 color : source_color = vec4(0.133, 0.847, 1.0, 1.0);
uniform vec3 patches = vec3(1.0, 0.42, 0.16); // Linear.
instance uniform float fade = 0.85;
varying vec3 at;

void vertex() {
	float k = clamp((0.7 - VERTEX.x) / 2.3, 0.0, 1.0);
	VERTEX.z += sin(place_time * 3.2 + VERTEX.x * 2.6) * k * k * 0.42;
	if (UV.x >= 2.0) VERTEX.z += sin(place_time * 4.0 + VERTEX.x * 5.0 + VERTEX.y * 4.0) * 0.06 * (UV.x - 2.0);
	at = VERTEX;
}

void fragment() {
	float rim = pow(1.0 - abs(dot(normalize(NORMAL), VIEW)), 1.7), c;
	vec3 tint = color.rgb;
	if (UV.x < 1.5) {
		vec2 q = UV * vec2(24.0, 14.0);
		q.y += mod(floor(q.x), 2.0) * 0.5;
		vec2 f = fract(q) - vec2(0.0, 0.5);
		float scale = smoothstep(0.1, 0.0, abs(length(f) - 0.52));
		tint = mix(tint, patches, smoothstep(0.52, 0.55, fbm(at.xy * 3.1 + 6.0)));
		float eye = smoothstep(0.04, 0.025, distance(vec3(at.x, abs(at.z), at.y), vec3(0.8, 0.085, 0.035)));
		c = 0.1 + rim * 0.9 + scale * 0.28 * smoothstep(0.1, 0.3, UV.x) + eye * 3.0;
	} else {
		float ray = 0.5 + 0.5 * sin(UV.y * 34.0);
		c = 0.12 + ray * 0.3 * (1.0 - (UV.x - 2.0) * 0.5) + smoothstep(0.12, 0.0, 3.0 - UV.x) * 0.5;
	}
	ALBEDO = tint * c * (0.72 + 0.28 * sin(place_time * 6.0 - FRAGCOORD.y * 1.3)) * fade;
}
