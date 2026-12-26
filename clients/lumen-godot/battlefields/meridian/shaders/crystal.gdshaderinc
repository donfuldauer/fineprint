// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Cut crystal without transparency: refraction is read from the nebula with a little dispersion, plus
// inner veils, bright edges and cracks. Vertices: COLOR tint, UV and UV2.x distance to the edges of the
// facet, UV2.y and CUSTOM0.xy its normal.
// Define MANY for instances. PLACED(model) may move an instance, TONE is the color of an instance.
#include "void.gdshaderinc"
#include "nebula.gdshaderinc"
#include "noise.gdshaderinc"
#include "res://stage/fog.gdshaderinc"
uniform float body = 0.07; // Share of the tint that light from lamps sees.
uniform float glitter = 0.3;
uniform float brightness = 1.0;
instance uniform float glow = 0.0;
instance uniform float crack : hint_range(0.0, 1.0) = 0.0;

varying vec3 tint;
varying vec3 edges;
varying vec3 local;
varying vec3 world;
varying vec3 world_normal;

vec3 to_linear(vec3 c) { return mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(0.04045, c)); }
#ifndef PLACED
#define PLACED(model) model
#endif
#ifndef TONE
#define TONE vec3(1.0)
#endif

void vertex() {
	mat4 model = PLACED(MODEL_MATRIX);
	vec3 facet = vec3(UV2.y, CUSTOM0.xy);
	tint = to_linear(COLOR.rgb) * TONE;
	edges = vec3(UV, UV2.x);
	local = VERTEX;
#ifdef MANY
	local += model[3].xzy * 0.37;
#endif
	world = (model * vec4(VERTEX, 1.0)).xyz;
	world_normal = normalize(mat3(model) * facet);
	VERTEX = (VIEW_MATRIX * vec4(world, 1.0)).xyz;
	vec3 size = max(vec3(dot(model[0], model[0]), dot(model[1], model[1]), dot(model[2], model[2])), 1e-12);
	NORMAL = normalize(mat3(VIEW_MATRIX) * (mat3(model) * (facet / size)));
}

void fragment() {
	vec3 n = normalize(world_normal), eye = normalize(world - CAMERA_POSITION_WORLD);
	if (dot(n, eye) > 0.0) n = -n;
	float face = max(0.0, -dot(n, eye)), fresnel = pow(1.0 - face, 3.0);
	// Each facet looks through to a different back facet.
	vec3 kink = hash33(floor(n * 7.0 + 0.5) + 3.0) - 0.5, inward = normalize(n + kink * 0.7);
	vec3 through = vec3(void_light(refract(eye, inward, 0.80), 1.2).r, void_light(refract(eye, inward, 0.755), 1.2).g, void_light(refract(eye, inward, 0.71), 1.2).b);
	vec3 mirror = void_light(reflect(eye, n), 1.0);
	float veil = vnoise3(local * 3.1 + eye * 1.7), vein = smoothstep(0.05, 0.0, abs(vnoise3(local * vec3(4.0, 1.6, 4.0) + eye * 0.8 + 5.0) - 0.5));
	float spark = pow(max(0.0, sin(dot(n + eye, vec3(31.0, 17.0, 23.0)) + place_time * 0.25)), 24.0);
	vec3 rim = max(edges, 0.0), wide = max(fwidth(edges), 1e-4), lines = 1.0 - smoothstep(wide * 0.3, wide * 1.7, rim);
	float cut = max(lines.x, max(lines.y, lines.z)) * smoothstep(0.35, 0.08, max(wide.x, max(wide.y, wide.z)));
	float bevel = exp(-min(rim.x, min(rim.y, rim.z)) * 9.0);
	// Fracture planes inside the stone: flat steps that shift against the surface as you move.
	float inner = 0.0;
	vec3 q = local * 1.7 + eye * 0.5;
	for (int i = 0; i < 4; i++) {
		float k = float(i), at = dot(q, normalize(hash33(vec3(k * 3.7, 1.3, 8.1)) - 0.5)) * (1.5 + k * 0.6) + k * 0.37;
		inner += (hash1(floor(at) + k * 17.0) - 0.5) + smoothstep(0.93, 1.0, fract(at)) * 0.8;
	}
	// Deep saturated heart, light gathered along the cuts.
	vec3 rich = tint * tint;
	vec3 gem = rich * (through * 3.0 + 0.035 + 0.2 * veil * veil + 0.1 * vein) * (0.4 + 0.9 * face * face) * max(0.25, 1.0 + inner * 0.55);
	gem += rich * max(0.0, inner) * 0.05;
	gem += (mirror * 1.5 + tint * 0.2) * fresnel + mirror * 0.14;
	gem += tint * (bevel * 0.16 + cut * 0.5 * smoothstep(0.35, 0.95, kink.x + 0.5)) * (0.6 + kink.y);
	gem += mix(tint, vec3(1.0), 0.45) * spark * glitter;
	gem *= brightness * (1.0 + 0.7 * swell) * (1.0 - 0.45 * eclipse);
	gem += tint * glow * (0.55 + 0.9 * veil + 1.4 * fresnel + vein);
	if (crack > 0.001) {
		vec3 p = local * 4.2;
		p += (vnoise3(p * 1.7) - 0.5) * 1.3;
		float a = abs(vnoise3(p) - 0.5), b = abs(vnoise3(p * 1.9 + 11.0) - 0.5);
		float gap = max(smoothstep(0.035 * crack + 0.004, 0.0, a), 0.7 * smoothstep(0.03 * crack, 0.0, b) * step(0.5, crack));
		gem = mix(gem, vec3(1.7, 2.0, 2.4) * (0.7 + 0.5 * sin(place_time * 9.0 + a * 40.0) * crack), gap * min(1.0, crack * 1.6));
	}
	ALBEDO = tint * body;
	ROUGHNESS = 0.16;
	EMISSION = gem;
	FOG = web_fog(VERTEX);
}
