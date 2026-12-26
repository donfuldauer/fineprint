// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
// The roof deck: worn plate, light seams and standing water. The water mirrors a baked skyline and the
// lamps near the deck, which are spheres with a place, a color and a size (lamp.gd).
#include "noise.gdshaderinc"
global uniform float place_time;
const int LAMPS = 12;
const int WAVES = 4;

uniform vec2 extent = vec2(20.48, 15.36); // World size of the textures.
uniform float centre = 0.1; // Their middle on the z axis.
uniform bool rain = true;
group_uniforms textures;
uniform sampler2D plate_albedo : filter_linear_mipmap_anisotropic; // Square root of the color.
uniform sampler2D plate_rough : filter_linear_mipmap_anisotropic;
uniform sampler2D plate_relief : filter_linear_mipmap_anisotropic; // Slope x, slope y, standing water.
uniform sampler2D plate_lines : filter_linear_mipmap_anisotropic; // Light seams.
uniform samplerCube skyline : filter_linear_mipmap, hint_default_black;
group_uniforms seams;
uniform vec4 mine : source_color = vec4(0.133, 0.847, 1.0, 1.0);
uniform vec4 theirs : source_color = vec4(1.0, 0.184, 0.573, 1.0);
uniform float turn : hint_range(-1.0, 1.0) = 0.0; // 1 my turn, -1 theirs.
uniform float seam_light = 0.8;
group_uniforms lights;
uniform vec4 lamp_at[LAMPS]; // Place and radius.
uniform vec3 lamp_color[LAMPS]; // Linear.
uniform vec4 wave_at[WAVES]; // x, z, time of birth, strength.
uniform vec3 wave_color[WAVES];
group_uniforms;
varying vec3 world;

/// Slope of rain rings on standing water.
vec2 rings(vec2 p, float t) {
	vec2 sum = vec2(0.0);
	for (int k = 0; k < 2; k++) {
		vec2 q = p * (0.8 + float(k) * 0.45) + float(k) * 17.3, id = floor(q), f = fract(q) - 0.5;
		float h = hash21(id), beat = t * (0.7 + 0.5 * h) + h * 9.0, a = fract(beat);
		vec2 v = f - (hash22(id + floor(beat) * 7.0) - 0.5) * 0.55;
		float d = length(v), front = a * 0.42;
		float w = sin((d - front) * 62.0) * smoothstep(0.085, 0.0, abs(d - front)) * (1.0 - a) * smoothstep(0.5, 0.36, max(abs(f.x), abs(f.y)));
		sum += v / max(d, 1e-3) * w;
	}
	return sum;
}
/// The skyline is baked at half the resolution of the web version, whose sharpest level nobody sees.
vec3 sky_at(vec3 way, float lod) { return textureLod(skyline, way, max(lod - 1.0, 0.0)).rgb; }

void vertex() { world = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz; }

void fragment() {
	vec2 at = vec2(world.x / extent.x + 0.5, 0.5 - (world.z - centre) / extent.y);
	vec3 plate = texture(plate_albedo, at).rgb, relief = texture(plate_relief, at).rgb;
	float dull = texture(plate_rough, at).r, line = texture(plate_lines, at).r, water = relief.z;
	vec3 color = plate * plate * mix(0.72, 0.35, water);
	vec2 slope = (relief.xy - 0.5) * 1.5 * (1.0 - water * 0.94);
	slope += water * (vec2(vnoise(world.xz * 2.2 + place_time * 0.5), vnoise(world.zx * 2.2 - place_time * 0.45)) - 0.5) * 0.018;
	if (rain) slope += rings(world.xz, place_time) * (0.012 + water * 0.055);
	vec3 n = normalize(vec3(slope.x, 1.0, -slope.y));

	vec3 eye = normalize(world - CAMERA_POSITION_WORLD), ray = reflect(eye, n);
	ray.y = abs(ray.y);
	// The skyline is a sphere of finite size, so reflections slide as the camera moves.
	float b = dot(world, ray), k = -b + sqrt(max(0.0, b * b + 34.0 * 34.0 - dot(world, world)));
	float fresnel = 0.28 + 0.72 * pow(1.0 - max(0.0, dot(-eye, n)), 4.0), lod = mix(2.0 + dull * 4.6, 1.6, water);
	vec3 hit = world + ray * k, tall = vec3(0.0, 3.2, 0.0);
	// Three taps along the vertical draw signs out into streaks, as ruffled water does.
	vec3 sky = sky_at(hit, lod) * 0.5 + sky_at(hit + tall, lod + 0.6) * 0.25 + sky_at(hit - tall, lod + 0.6) * 0.25;
	sky /= 1.0 + 0.45 * max(sky.r, max(sky.g, sky.b));
	// Quieter in the middle, where cards lie.
	float hush = 0.42 + 0.58 * smoothstep(0.55, 1.0, max(abs(world.x) / 8.8, abs(world.z) / 6.6));
	vec3 glow = hush * sky * mix(plate * 0.95, vec3(1.0), water) * fresnel * mix(0.42, 1.3, water);
	for (int i = 0; i < LAMPS; i++) {
		vec3 to = lamp_at[i].xyz - world;
		float along = max(0.0, dot(to, ray)), size = lamp_at[i].w;
		vec3 miss = to - ray * along;
		// Taller than wide: small waves drag lights toward the eye.
		miss.yz *= 0.55;
		float wide = size * mix(1.0 + dull * 2.6, 1.0, water) + along * mix(dull * 0.13, 0.012, water);
		float mirror = exp(-dot(miss, miss) / (wide * wide) * 1.5) * size / wide * mix(0.16, 1.15, water) * fresnel * step(0.0, dot(to, ray));
		float spill = 0.8 / (1.0 + dot(to, to) * 1.1) * (0.35 + 0.65 * max(0.0, dot(normalize(to), n)));
		glow += lamp_color[i] * (mirror * hush + spill * color * 7.0);
	}

	float side = smoothstep(-0.5, 0.5, world.z);
	vec3 seam = mix(theirs.rgb, mine.rgb, side) * (1.0 + 0.4 * turn * (side * 2.0 - 1.0));
	float run = 0.82 + 0.18 * sin(world.x * 1.4 - place_time * 1.3) * sin(world.z * 1.1 + place_time * 0.9);
	float spread = textureLod(plate_lines, at, 3.6).r * 0.8 + textureLod(plate_lines, at, 5.2).r * 1.1;
	vec3 wave = vec3(0.0);
	for (int i = 0; i < WAVES; i++) {
		float age = place_time - wave_at[i].z, d = distance(world.xz, wave_at[i].xy);
		wave += wave_color[i] * wave_at[i].w * exp(-pow((d - age * 13.0) * 0.8, 2.0)) * exp(-age * 1.5) * step(0.0, age);
	}
	glow += (seam * seam_light * run + wave * 2.2) * (line * 1.35 + spread * spread * 2.0 * (0.3 + dull));
	glow += wave * (0.02 + 0.09 * water + 0.1 * smoothstep(0.02, 0.2, length(relief.xy - 0.5)));

	NORMAL = normalize((VIEW_MATRIX * vec4(n, 0.0)).xyz);
	ALBEDO = color;
	METALLIC = mix(0.4, 0.0, water);
	ROUGHNESS = max(0.52, dull);
	EMISSION = glow;
}
