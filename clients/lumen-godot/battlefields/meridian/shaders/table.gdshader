// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
// The slab of voidglass: the abyss seen through its facets, lights frozen at three depths, and a chart
// of starlight that carries waves of light. Works in world space.
#include "lamps.gdshaderinc"
#include "void.gdshaderinc"
#include "nebula.gdshaderinc"
#include "noise.gdshaderinc"
#include "res://stage/fog.gdshaderinc"
uniform sampler2D chart_map : filter_linear_mipmap_anisotropic, repeat_disable, hint_default_black; // White: full light. Grey: hairlines.
uniform sampler2D cut_map : filter_linear_mipmap_anisotropic, repeat_disable, hint_default_black; // Tilt of the facet x, z, seam, tone.
uniform vec2 map_size = vec2(20.48, 15.36);
uniform float map_middle = 0.1;
uniform vec3 mine : source_color = vec3(0.498, 0.863, 1.0);
uniform vec3 theirs : source_color = vec3(0.753, 0.541, 1.0);
uniform float turn : hint_range(-1.0, 1.0) = 0.0; // 1: my side is brighter.
uniform vec4 pulse[4]; // x, z, start, strength.
uniform vec3 pulse_color[4];
varying vec3 world;

void vertex() { world = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz; }

vec3 sunk(vec2 p, float scale, float keep, float size) {
	vec2 q = p * scale, id = floor(q), f = fract(q) - 0.5, h = hash22(id), k = hash22(id + 77.0);
	float d = length(f - (h - 0.5) * 0.7), twinkle = 0.6 + 0.4 * sin(place_time * (0.5 + h.x * 2.0) + h.y * 50.0), h3 = h.x * h.x * h.x;
	return mix(vec3(0.5, 0.75, 1.0), vec3(0.95, 0.7, 1.0), k.y) * exp(-d * d / (size * size * (0.25 + 1.6 * h3))) * step(keep, k.x) * twinkle * (0.12 + 1.5 * h3);
}

void fragment() {
	vec2 uv = vec2(world.x / map_size.x + 0.5, 0.5 - (world.z - map_middle) / map_size.y);
	vec4 cut = texture(cut_map, uv);
	vec2 tilt = cut.xy - 0.5;
	vec3 n = normalize(vec3(tilt.x, 1.0, -tilt.y)), eye = normalize(world - CAMERA_POSITION_WORLD);
	float outer = smoothstep(0.5, 1.02, max(abs(world.x) / 9.2, abs(world.z) / 6.9));
	float fresnel = 0.05 + 0.95 * pow(1.0 - max(0.0, dot(-eye, n)), 4.5);
	vec3 up = reflect(eye, n);
	up.y = abs(up.y);
	vec3 glow = void_light(up, 1.5) * fresnel * 1.5;
	// Look down into the glass.
	vec3 deep = refract(eye, n, 0.69);
	vec3 below = vec3(void_light(refract(eye, n, 0.72), 2.6).r, void_light(deep, 2.6).g, void_light(refract(eye, n, 0.66), 2.6).b);
	glow += below * mix(0.14, 0.95, outer) * (0.7 + 0.6 * cut.a);
	vec2 slide = deep.xz / max(0.25, -deep.y);
	vec2 p1 = world.xz + slide * 0.55, p2 = world.xz + slide * 1.7, p3 = world.xz + slide * 3.6;
	float mist = fbm(p2 * 0.34 + vec2(place_time * 0.012, 0.0)), wisp = smoothstep(0.42, 0.8, mist);
	float ridge = smoothstep(0.06, 0.0, abs(fbm(p1 * 0.62 + 4.0 - place_time * 0.008) - 0.5));
	vec3 hue = mix(vec3(0.05, 0.22, 0.42), vec3(0.28, 0.1, 0.5), smoothstep(0.35, 0.65, fbm(p3 * 0.24 + 8.0)));
	glow += hue * (wisp * 0.32 + ridge * 0.1) * mix(0.24, 1.0, outer) * (1.0 + swell * 1.6);
	glow += (sunk(p1, 1.6, 0.6, 0.045) + sunk(p2, 1.25, 0.5, 0.04) * 0.8 + sunk(p3, 2.1, 0.45, 0.06) * 0.45) * mix(0.35, 1.0, outer) * (1.0 + swell);
	// The seams between the facets glow as if lit from inside.
	float seam = cut.b;
	glow += seam * mix(vec3(0.05, 0.13, 0.24), vec3(0.14, 0.2, 0.42), outer) * (0.55 + 0.9 * swell);
	float shine = max(0.0, dot(up, normalize(vec3(-0.3, 0.8, -0.52))));
	glow += (pow(shine, 900.0) * 0.14 + pow(shine, 60.0) * 0.035) * vec3(0.5, 0.7, 1.1) * (0.3 + outer);
	// The chart, and the waves that run over it.
	float ink = texture(chart_map, uv).r, halo = textureLod(chart_map, uv, 3.4).r * 0.7 + textureLod(chart_map, uv, 5.0).r;
	float side = smoothstep(-0.4, 0.4, world.z), middle = length(world.xz);
	vec3 light = mix(theirs, mine, side) * (1.0 + 0.4 * turn * (side * 2.0 - 1.0));
	light = mix(light, vec3(1.0, 0.84, 0.62), 0.35 * chart + 0.55 * smoothstep(2.6, 2.0, middle));
	float run = 0.8 + 0.2 * sin(middle * 1.5 - place_time * 0.9);
	vec3 wave = vec3(0.0);
	for (int i = 0; i < 4; i++) {
		float age = place_time - pulse[i].z, d = distance(world.xz, pulse[i].xy);
		wave += pulse_color[i] * pulse[i].w * exp(-pow((d - age * 10.0) * 0.85, 2.0)) * exp(-age * 1.3) * step(0.0, age);
	}
	glow += (light * run * (1.0 + chart * 0.5) + wave * 2.4) * (ink * 1.3 + halo * halo * 1.7);
	glow += wave * (seam * 0.9 + 0.035 + 0.3 * wisp + 1.2 * length(tilt));

	NORMAL = normalize((VIEW_MATRIX * vec4(n, 0.0)).xyz);
	ALBEDO = mix(vec3(0.010, 0.014, 0.034), vec3(0.022, 0.018, 0.05), cut.a);
	ROUGHNESS = 0.72;
	// Glass this dark barely answers lamps. Its light comes from the void around it.
	IRRADIANCE = vec4(fill_light(n) * 0.96 * 0.6, 1.0);
	RADIANCE = vec4(0.0, 0.0, 0.0, 1.0);
	EMISSION = glow * (1.0 - 0.55 * eclipse);
	FOG = web_fog(VERTEX);
}

void light() {
	vec3 spec;
	DIFFUSE_LIGHT += lamp(NORMAL, VIEW, LIGHT, ROUGHNESS, vec3(0.04), LIGHT_COLOR * ATTENUATION, LIGHT_IS_DIRECTIONAL, spec);
	SPECULAR_LIGHT += spec * 0.16;
}
