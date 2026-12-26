// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
// Flowing water with ripples, foam at the banks and sky reflections.
// Vertices: UV2 direction of the flow, CUSTOM0 distance to the bank and turbulence.
#include "place.gdshaderinc"

uniform sampler2D grain : filter_linear_mipmap_anisotropic, repeat_enable;
uniform vec3 deep : source_color = vec3(0.11, 0.28, 0.25);
uniform vec3 shallow : source_color = vec3(0.28, 0.47, 0.37);
uniform float speed = 0.12;
uniform vec4 ripples[4]; // x, z, start time, strength.

varying vec4 flow;
varying vec3 world;

void vertex() {
	flow = vec4(UV2, CUSTOM0.xy);
	world = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz;
}

void fragment() {
	vec2 q = world.xz * 0.36;
	float a = fract(place_time * speed), b = fract(place_time * speed + 0.5), k = abs(a * 2.0 - 1.0);
	vec4 s0 = texture(grain, q - flow.xy * a * 0.7), s1 = texture(grain, q - flow.xy * b * 0.7 + 0.41);
	vec4 s2 = texture(grain, q * 2.7 - flow.xy * place_time * speed * 2.0), w = mix(s0, s1, k);
	vec2 slope = unpack_slope(w.xy) * 0.35 + unpack_slope(s2.xy) * 0.10;
	float crest = 0.0;
	for (int i = 0; i < 4; i++) {
		vec2 d = world.xz - ripples[i].xy;
		float r = length(d), t = place_time - ripples[i].z;
		if (t < 0.0 || t > 4.0) continue;
		float off = (r - t * 1.5) * 2.4, e = exp(-t * 1.3 - off * off) * ripples[i].w * smoothstep(0.0, 0.25, r), p = sin((r - t * 1.5) * 17.0);
		slope += d / max(r, 0.05) * p * e * 1.3;
		crest += p * e;
	}
	float bank = smoothstep(0.30, 0.02, flow.z);
	float foam = smoothstep(0.74, 0.98, w.z * 0.55 + s2.z * 0.35 + bank * 0.26 + flow.w * 0.35 + crest * 0.25);
	vec3 color = mix(deep, shallow, smoothstep(0.3, 0.75, w.w * 0.6 + bank * 0.5 + crest * 0.3));
	// Caustic net on the bed.
	color += shallow * pow(clamp(1.0 - abs(s2.z - 0.52) * 2.0, 0.0, 1.0), 14.0) * 0.5;
	ALBEDO = mix(color, vec3(0.42, 0.50, 0.42), foam * 0.7);
	ROUGHNESS = 0.09;
	vec3 n = normalize(vec3(-slope.x, 1.0, -slope.y));
	NORMAL = normalize((VIEW_MATRIX * vec4(n, 0.0)).xyz);
	IRRADIANCE = vec4(ambient_light(n), 1.0);
	RADIANCE = vec4(0.0, 0.0, 0.0, 1.0);
	EMISSION = mirrored_light(n, normalize(CAMERA_POSITION_WORLD - world), ROUGHNESS, ALBEDO, 0.0);
}

void light() {
	vec3 fresnel, spec = glint(NORMAL, VIEW, LIGHT, ROUGHNESS, vec3(0.04), fresnel);
	vec3 ray = clamp(dot(NORMAL, LIGHT), 0.0, 1.0) * ATTENUATION * LIGHT_COLOR;
	DIFFUSE_LIGHT += ray * (1.0 - fresnel) / PI;
	SPECULAR_LIGHT += ray * spec;
}
