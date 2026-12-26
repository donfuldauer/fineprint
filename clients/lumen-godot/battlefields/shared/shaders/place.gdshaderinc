// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
#ifndef PLACE
#define PLACE
// What every material of a battlefield shares: weather, sun, reflections and the way light falls.
// The globals are declared in the project settings. The Place script writes them.
global uniform float place_time;
global uniform float place_drift; // Accumulated wind travel, so that gusts never make leaves jump.
global uniform float place_wind;
global uniform vec3 place_sun; // Multiplies direct light.
global uniform vec3 place_key; // Direction toward the key light.
global uniform vec3 place_fill_sky;
global uniform vec3 place_fill_ground;

group_uniforms reflections;
// Rows of panoramas, twice as wide as high. The first is a mirror, the last is roughness 1 and diffuse light.
uniform sampler2D environment : filter_linear, repeat_enable, hint_default_black;
uniform float reflection : hint_range(0.0, 2.0) = 0.6;
group_uniforms;

vec3 to_linear(vec3 c) { return mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(0.04045, c)); }
vec2 unpack_slope(vec2 v) { v = v * 2.0 - 1.0; return sign(v) * v * v * 2.5; }

/// The surroundings as a surface of some roughness sees them, 0 to 1.
vec3 panorama(vec3 d, float rough) {
	vec2 size = vec2(textureSize(environment, 0));
	float rows = 2.0 * size.y / size.x, level = (rows - 1.0) * rough * (2.0 - rough);
	vec2 at = vec2(atan(d.x, -d.z) / TAU + 0.5, clamp(0.5 - asin(clamp(d.y, -1.0, 1.0)) / PI, 0.004, 0.996));
	float low = floor(level), high = min(low + 1.0, rows - 1.0);
	return mix(textureLod(environment, vec2(at.x, (low + at.y) / rows), 0.0).rgb, textureLod(environment, vec2(at.x, (high + at.y) / rows), 0.0).rgb, level - low);
}
/// Light from the sky and the ground. n in world space.
vec3 fill_light(vec3 n) { return mix(place_fill_ground, place_fill_sky, n.y * 0.5 + 0.5); }
vec3 ambient_light(vec3 n) { return (panorama(n, 1.0) * reflection + fill_light(n)) * 0.96; }
/// How much of a mirror's light a rough surface sends to the eye: all of it for f0 = 1, and the part for f0 = 0.
/// Cubic fits of three's lookup table, mean errors 0.013 and 0.002.
vec2 mirror_share(float r, float c) {
	float all = 0.973 + c * (0.009 + c * (0.352 - 0.411 * c)) + r * (-0.071 + c * (-0.285 + 0.991 * c) + r * (-0.128 - 1.338 * c + 0.177 * r));
	float grazing = 0.017 + c * (-6.178 + c * (-10.532 + 0.504 * c)) + r * (-1.608 + c * (16.35 + 5.207 * c) + r * (-11.213 - 17.49 * c + 8.662 * r));
	return vec2(clamp(all, 0.3, 1.0), min(exp2(grazing), 1.0));
}
/// The horizon between sky and ground light, as a surface of some roughness reflects it.
vec3 mirrored_fill(float up, float rough) {
	float a = rough * rough, t = 2.0 * a / (1.0 + a), pixel = 0.5 * length(vec2(dFdx(up), dFdy(up))), lobe = t * t * (1.0 - up * up);
	float wide = sqrt((up + pixel) * (up + pixel) + lobe) + sqrt((up - pixel) * (up - pixel) + lobe);
	return mix(place_fill_ground, place_fill_sky, clamp(up / max(wide, 2e-4) + 0.5, 0.0, 1.0));
}
/// Reflection of the surroundings, to be added to EMISSION: Godot ignores RADIANCE where the environment
/// has no sky of its own. n and v in world space, v points to the camera.
vec3 mirrored_light(vec3 n, vec3 v, float rough, vec3 albedo, float metal) {
	vec3 r = normalize(mix(reflect(-v, n), n, pow(rough, 4.0)));
	vec2 share = mirror_share(rough, clamp(dot(n, v), 0.0, 1.0));
	vec3 f0 = mix(vec3(0.04), albedo, metal), once = f0 * (share.x - share.y) + share.y, average = f0 + (1.0 - f0) * 0.047619;
	float lost = 1.0 - share.x;
	return (panorama(r, rough) * reflection + mirrored_fill(r.y, rough)) * (once + once * average / (1.0 - lost * average) * lost);
}
/// Widens highlights where the surface turns faster than the pixels.
float softened(float rough, vec3 vertex_normal) {
	vec3 d = max(abs(dFdx(vertex_normal)), abs(dFdy(vertex_normal)));
	return min(max(rough, 0.0525) + max(max(d.x, d.y), d.z), 1.0);
}

/// The reflection model of the web version (GGX, Smith, Schlick), without the light's own color.
vec3 glint(vec3 n, vec3 v, vec3 l, float rough, vec3 f0, out vec3 fresnel) {
	vec3 h = normalize(l + v);
	float nl = clamp(dot(n, l), 0.0, 1.0), nv = clamp(dot(n, v), 0.0, 1.0), nh = clamp(dot(n, h), 0.0, 1.0), vh = clamp(dot(v, h), 0.0, 1.0);
	float a = rough * rough, a2 = a * a, d = nh * nh * (a2 - 1.0) + 1.0;
	fresnel = f0 + (1.0 - f0) * exp2((-5.55473 * vh - 6.98316) * vh);
	float shade = 0.5 / max(nl * sqrt(a2 + (1.0 - a2) * nv * nv) + nv * sqrt(a2 + (1.0 - a2) * nl * nl), 1e-6);
	// Rough metal loses light between its facets. This puts it back.
	return fresnel * shade * a2 / (PI * d * d) * (1.0 + f0 * (1.0 / mirror_share(rough, nv).x - 1.0));
}
#endif
