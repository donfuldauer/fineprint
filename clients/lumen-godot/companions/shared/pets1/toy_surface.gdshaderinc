// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Vertex, light and reflections of a painted toy, with the reflection model of the web version (GGX,
// Smith, Schlick). The sky and ground light of the stage comes from the engine, the studio from here.
//   COLOR rgb tint in sRGB, a occlusion. UV roughness and metal. UV2 and CUSTOM0.xy the masks.
// Defines: COAT glazed, with coat_roughness. LIDS moves closed eyelids with `sink`.
#include "res://stage/fog.gdshaderinc"

#ifdef COAT
uniform float coat_roughness : hint_range(0.0, 1.0) = 0.08;
#endif
/// Reflectance of anything but metal, 1 is glass.
uniform float specular_intensity : hint_range(0.0, 1.0) = 1.0;

varying vec4 rest_mask;
varying vec3 rest_place;
varying vec3 rest_normal;
varying vec3 rest_view;
varying vec3 smooth_normal; // Without relief, for the coat.
varying vec3 coat; // Share, what it leaves for the layer below, occlusion.

vec3 to_linear(vec3 c) { return mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(0.04045, c)); }
/// The studio as a surface of some roughness sees it, 0 to 1.
vec3 studio_light(vec3 d, float rough) {
	vec2 size = vec2(textureSize(studio, 0));
	float rows = 2.0 * size.y / size.x, level = (rows - 1.0) * rough * (2.0 - rough);
	vec2 at = vec2(atan(d.x, -d.z) / TAU + 0.5, clamp(0.5 - asin(clamp(d.y, -1.0, 1.0)) / PI, 0.004, 0.996));
	float low = floor(level), high = min(low + 1.0, rows - 1.0);
	return mix(textureLod(studio, vec2(at.x, (low + at.y) / rows), 0.0).rgb, textureLod(studio, vec2(at.x, (high + at.y) / rows), 0.0).rgb, level - low) * reflection * ambience;
}
/// Cubic fits of the lookup table of Three.js: x all of a mirror's light, y the share for f0 = 0.
vec2 mirror_share(float r, float c) {
	float all = 0.973 + c * (0.009 + c * (0.352 - 0.411 * c)) + r * (-0.071 + c * (-0.285 + 0.991 * c) + r * (-0.128 - 1.338 * c + 0.177 * r));
	float grazing = 0.017 + c * (-6.178 + c * (-10.532 + 0.504 * c)) + r * (-1.608 + c * (16.35 + 5.207 * c) + r * (-11.213 - 17.49 * c + 8.662 * r));
	return vec2(clamp(all, 0.3, 1.0), min(exp2(grazing), 1.0));
}
/// Light that a surface sends on, with what bounces between its facets.
vec3 mirrored(vec2 share, vec3 f0, float f90) {
	vec3 once = f0 * (share.x - share.y) + f90 * share.y, average = f0 + (1.0 - f0) * 0.047619;
	float lost = 1.0 - share.x;
	return once + once * average / (1.0 - lost * average) * lost;
}
float schlick(float c) { return exp2((-5.55473 * c - 6.98316) * c); }
float facets(float nl, float nv, float nh, float rough) {
	float a = rough * rough, a2 = a * a, d = nh * nh * (a2 - 1.0) + 1.0;
	return 0.5 / max(nl * sqrt(a2 + (1.0 - a2) * nv * nv) + nv * sqrt(a2 + (1.0 - a2) * nl * nl), 1e-6) * a2 / (PI * d * d);
}

void vertex() {
	rest_mask = vec4(UV2, CUSTOM0.xy) * 3.0 - 1.0;
	rest_place = CUSTOM1.xyz;
	rest_normal = CUSTOM2.xyz;
#ifdef LIDS
	// Closed lids lie flat instead of bulging.
	VERTEX -= NORMAL * sink * max(lids.w, smoothstep(0.4, 1.0, lids.x));
#endif
	rest_view = transpose(mat3(MODELVIEW_MATRIX)) * -(MODELVIEW_MATRIX * vec4(VERTEX, 1.0)).xyz;
}

void fragment() {
	Toy toy;
	toy.color = to_linear(COLOR.rgb);
	toy.rough = UV.x;
	toy.metal = UV.y;
	toy.ao = COLOR.a;
	toy.glow = vec3(0.0);
	toy.height = 0.0;
	toy.coat = 1.0;
	toy.mask = rest_mask;
	toy.p = rest_place;
	toy.n = normalize(rest_normal);
	toy.view = normalize(rest_view);
	paint(toy);
	// Relief finer than a pixel only shimmers.
	toy.height *= smoothstep(0.014, 0.004, length(fwidth(rest_place)));
	vec3 flat_normal = normalize(NORMAL), n = flat_normal;
	{
		vec3 sx = dFdx(-VERTEX), sy = dFdy(-VERTEX), r1 = cross(sy, n), r2 = cross(n, sx);
		float det = dot(sx, r1);
		vec3 slope = sign(det) * (dFdx(toy.height) * r1 + dFdy(toy.height) * r2);
		slope *= min(1.0, abs(det) * 1.2 / max(length(slope), 1e-9)) * smoothstep(0.08, 0.5, abs(dot(n, VIEW)));
		n = normalize(abs(det) * n - slope + n * 1e-9);
	}
	// Highlights widen where the surface turns faster than the pixels.
	vec3 turn = max(abs(dFdx(flat_normal)), abs(dFdy(flat_normal)));
	float metal = clamp(toy.metal, 0.0, 1.0), rough = min(max(toy.rough, 0.05) + max(max(turn.x, turn.y), turn.z), 1.0);
	NORMAL = n;
	ALBEDO = toy.color;
	METALLIC = metal;
	ROUGHNESS = rough;
	SPECULAR = 0.5 * sqrt(specular_intensity);
	AO = toy.ao;
	smooth_normal = flat_normal;

	mat3 to_world = mat3(INV_VIEW_MATRIX);
	vec3 up = normalize(to_world * n), eye = normalize(to_world * VIEW), ray = normalize(mix(reflect(-eye, up), up, pow(rough, 4.0)));
	float nv = clamp(dot(n, VIEW), 0.0, 1.0);
	vec2 share = mirror_share(rough, nv);
	vec3 plain = mirrored(share, vec3(0.04 * specular_intensity), specular_intensity);
	vec3 light = studio_light(up, 1.0) * toy.color * (1.0 - metal) * (1.0 - plain) * toy.ao;
	light += studio_light(ray, rough) * mix(plain, mirrored(share, toy.color, 1.0), metal) * mix(1.0, toy.ao, 0.85);
	light += toy.glow + rim_light * pow(1.0 - nv, 3.0) * toy.ao * ambience * smoothstep(-0.55, 0.35, toy.n.y);
	coat = vec3(0.0, 1.0, toy.ao);
#ifdef COAT
	float facing = clamp(dot(flat_normal, VIEW), 0.0, 1.0);
	vec2 gloss = mirror_share(coat_roughness, facing);
	coat.x = toy.coat;
	coat.y = 1.0 - toy.coat * (0.04 + 0.96 * schlick(facing));
	light *= coat.y;
	light += studio_light(reflect(-eye, normalize(to_world * flat_normal)), coat_roughness) * mix(gloss.y, gloss.x, 0.04) * smoothstep(0.1, 0.8, toy.ao) * toy.coat;
	// This is only for the sky and ground light of the stage.
	CLEARCOAT = toy.coat * smoothstep(0.1, 0.8, toy.ao);
	CLEARCOAT_ROUGHNESS = coat_roughness;
#endif
	EMISSION = light;
	FOG = web_fog(VERTEX);
}

void light() {
	// Stage lowers its lights by this share, which surfaces like this one work out themselves.
	vec3 ray = LIGHT_COLOR * ATTENUATION / 0.96, h = normalize(LIGHT + VIEW);
	float nl = clamp(dot(NORMAL, LIGHT), 0.0, 1.0), nv = clamp(dot(NORMAL, VIEW), 0.0, 1.0), vh = clamp(dot(VIEW, h), 0.0, 1.0), f = schlick(vh);
	vec3 plain = vec3(0.04 * specular_intensity), f0 = mix(plain, ALBEDO, METALLIC);
	float f90 = mix(specular_intensity, 1.0, METALLIC);
	DIFFUSE_LIGHT += ray * nl * (1.0 - mix(plain, vec3(specular_intensity), f)) / PI * mix(1.0, coat.z, 0.55) * coat.y;
	vec3 shine = mix(f0, vec3(f90), f) * facets(nl, nv, clamp(dot(NORMAL, h), 0.0, 1.0), ROUGHNESS) * nl;
	shine *= (1.0 + f0 * (1.0 / mirror_share(ROUGHNESS, nv).x - 1.0)) * smoothstep(0.0, 0.6, coat.z) * coat.y;
#ifdef COAT
	float cl = clamp(dot(smooth_normal, LIGHT), 0.0, 1.0);
	shine += (0.04 + 0.96 * f) * facets(cl, clamp(dot(smooth_normal, VIEW), 0.0, 1.0), clamp(dot(smooth_normal, h), 0.0, 1.0), max(coat_roughness, 0.045)) * cl * coat.x;
#endif
	SPECULAR_LIGHT += ray * shine;
}
