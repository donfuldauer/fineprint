// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Second half of every companion material: the vertex stage and the light of the web version. Light of
// the surroundings and the studio reflections are worked out here, so the stage only adds key and rim.

varying vec2 rough_ao;
varying vec4 masks;
varying vec3 rest;
varying vec3 rest_normal;
varying vec3 rest_view;
varying vec3 tint;
varying float open; // Occlusion, for light().
varying float coated; // Clear coat here, for light().
varying vec3 smooth_normal;

vec3 to_linear(vec3 c) { return mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(0.04045, c)); }

/// The studio as a surface of some roughness sees it. Rows of panoramas, the first is a mirror.
vec3 panorama(vec3 d, float rough) {
	vec2 size = vec2(textureSize(studio, 0));
	float rows = 2.0 * size.y / size.x, level = (rows - 1.0) * rough * (2.0 - rough), edge = rows * 0.5 / size.y;
	vec2 at = vec2(atan(d.x, -d.z) / TAU + 0.5, clamp(0.5 - asin(clamp(d.y, -1.0, 1.0)) / PI, edge, 1.0 - edge));
	float low = floor(level), high = min(low + 1.0, rows - 1.0);
	return mix(textureLod(studio, vec2(at.x, (low + at.y) / rows), 0.0).rgb, textureLod(studio, vec2(at.x, (high + at.y) / rows), 0.0).rgb, level - low);
}
/// How much of a mirror's light a rough surface sends to the eye: all of it for f0 = 1, and the part for f0 = 0.
/// Cubic fits of the lookup table of Three.js.
vec2 mirror_share(float r, float c) {
	float all = 0.973 + c * (0.009 + c * (0.352 - 0.411 * c)) + r * (-0.071 + c * (-0.285 + 0.991 * c) + r * (-0.128 - 1.338 * c + 0.177 * r));
	float grazing = 0.017 + c * (-6.178 + c * (-10.532 + 0.504 * c)) + r * (-1.608 + c * (16.35 + 5.207 * c) + r * (-11.213 - 17.49 * c + 8.662 * r));
	return vec2(clamp(all, 0.3, 1.0), min(exp2(grazing), 1.0));
}
/// The horizon between sky and ground light, as a surface of some roughness reflects it.
vec3 mirrored_fill(float up, float rough) {
	float a = rough * rough, t = 2.0 * a / (1.0 + a), pixel = 0.5 * length(vec2(dFdx(up), dFdy(up))), lobe = t * t * (1.0 - up * up);
	float wide = sqrt((up + pixel) * (up + pixel) + lobe) + sqrt((up - pixel) * (up - pixel) + lobe);
	return mix(fill_ground, fill_sky, clamp(up / max(wide, 2e-4) + 0.5, 0.0, 1.0));
}
/// What arrives from the direction of reflection. n and v in world space, v points to the camera.
vec3 mirrored(vec3 n, vec3 v, float rough) {
	vec3 r = normalize(mix(reflect(-v, n), n, pow(rough, 4.0)));
	return panorama(r, rough) * reflection * ambience + mirrored_fill(r.y, rough);
}
vec3 schlick(vec3 f0, float f90, float vh) { return f0 + (f90 - f0) * exp2((-5.55473 * vh - 6.98316) * vh); }
/// GGX with the height-correlated Smith term, without Fresnel.
float lobe(vec3 n, vec3 v, vec3 l, float rough) {
	float nl = clamp(dot(n, l), 0.0, 1.0), nv = clamp(dot(n, v), 0.0, 1.0), nh = clamp(dot(n, normalize(l + v)), 0.0, 1.0);
	float a = rough * rough, a2 = a * a, d = nh * nh * (a2 - 1.0) + 1.0;
	return 0.5 / max(nl * sqrt(a2 + (1.0 - a2) * nv * nv) + nv * sqrt(a2 + (1.0 - a2) * nl * nl), 1e-6) * a2 / (PI * d * d);
}

void vertex() {
	rough_ao = UV;
	masks = unpack_mask(vec4(UV2, CUSTOM0.xy));
	vec3 eye = (inverse(MODELVIEW_MATRIX) * vec4(0.0, 0.0, 0.0, 1.0)).xyz;
#ifdef RIGID
	rest = VERTEX;
	rest_normal = NORMAL;
	tint = vec3(1.0);
	VERTEX -= NORMAL * sink * max(lids.w, smoothstep(0.4, 1.0, lids.x));
	rest_view = eye - VERTEX;
#else
	rest_normal = unpack_normal(CUSTOM1.xy);
#ifdef PLAIN
	rest = unpack_place(vec3(CUSTOM0.zw, UV.x));
	tint = vec3(1.0);
#else
	rest = unpack_place(vec3(CUSTOM0.zw, CUSTOM1.z));
	tint = to_linear(COLOR.rgb);
#endif
	rest_view = transpose(bone_turn(rest_normal, NORMAL, TANGENT)) * (eye - VERTEX);
#endif
}

void fragment() {
	Toy toy;
	toy.color = tint;
#ifdef PLAIN
	toy.rough = 0.5;
#else
	toy.rough = rough_ao.x;
#endif
	toy.metal = 0.0; toy.ao = rough_ao.y; toy.glow = vec3(0.0);
	toy.height = 0.0; toy.coat = 1.0; toy.mask = masks; toy.p = rest; toy.n = normalize(rest_normal); toy.view = normalize(rest_view);
	toy.facing = clamp(dot(toy.n, toy.view), 0.0, 1.0);
	paint(toy);
	// Relief finer than a pixel only shimmers.
	toy.height *= smoothstep(0.014, 0.004, length(fwidth(rest)));

	vec3 n = normalize(NORMAL), v = normalize(VIEW);
	vec3 turn = max(abs(dFdx(n)), abs(dFdy(n)));
	float curved = max(max(turn.x, turn.y), turn.z);
	smooth_normal = n;
	{
		vec3 sx = dFdx(-VERTEX), sy = dFdy(-VERTEX);
		float hx = dFdx(toy.height), hy = dFdy(toy.height);
		vec3 r1 = cross(sy, n), r2 = cross(n, sx);
		float det = dot(sx, r1);
		vec3 slope = sign(det) * (hx * r1 + hy * r2);
		float len = max(length(slope), 1e-9);
		slope *= min(1.0, abs(det) * 1.2 / len) * smoothstep(0.08, 0.5, abs(dot(n, v)));
		n = normalize(abs(det) * n - slope + n * 1e-9);
	}
	NORMAL = n;
	ALBEDO = toy.color;
	METALLIC = clamp(toy.metal, 0.0, 1.0);
	ROUGHNESS = min(max(clamp(toy.rough, 0.05, 1.0), 0.045) + curved, 1.0);
	open = toy.ao;

	mat3 to_world = mat3(INV_VIEW_MATRIX);
	vec3 up = to_world * n, eye = to_world * v;
	vec3 f0 = mix(vec3(0.04 * specular), ALBEDO, METALLIC);
	vec2 share = mirror_share(ROUGHNESS, clamp(dot(n, v), 0.0, 1.0));
	vec3 once = f0 * (share.x - share.y) + share.y * mix(specular, 1.0, METALLIC), average = f0 + (1.0 - f0) * 0.047619;
	float lost = 1.0 - share.x;
	vec3 mirror = mirrored(up, eye, ROUGHNESS) * (once + once * average / (1.0 - lost * average) * lost);
	vec3 around = panorama(up, 1.0) * reflection * ambience + mix(fill_ground, fill_sky, up.y * 0.5 + 0.5);
	vec3 light = ALBEDO * (1.0 - METALLIC) * around * (1.0 - 0.04 * specular) * open + mirror * mix(1.0, open, 0.85);
	float edge = pow(1.0 - clamp(dot(n, v), 0.0, 1.0), 3.0);
	light += toy.glow + rim_color * edge * open * ambience * smoothstep(-0.55, 0.35, toy.n.y);
	coated = 0.0;
#ifdef COAT
	coated = coat * toy.coat;
	float facing = clamp(dot(smooth_normal, v), 0.0, 1.0), glaze = min(max(coat_roughness, 0.045) + curved, 1.0);
	vec2 film = mirror_share(glaze, facing);
	light = light * (1.0 - coated * schlick(vec3(0.04), 1.0, facing).x)
		+ mirrored(to_world * smooth_normal, eye, glaze) * (0.04 * (film.x - film.y) + film.y) * smoothstep(0.1, 0.8, open) * coated;
#endif
	EMISSION = light;
}

void light() {
	// Stage lowers lights by the mirrored share that is worked out here.
	vec3 ray = ATTENUATION * LIGHT_COLOR / 0.96, half_way = normalize(LIGHT + VIEW);
	float vh = clamp(dot(VIEW, half_way), 0.0, 1.0), under = 1.0;
#ifdef COAT
	vec3 turn = max(abs(dFdx(smooth_normal)), abs(dFdy(smooth_normal)));
	float glaze = min(max(coat_roughness, 0.045) + max(max(turn.x, turn.y), turn.z), 1.0);
	under = 1.0 - coated * schlick(vec3(0.04), 1.0, clamp(dot(smooth_normal, VIEW), 0.0, 1.0)).x;
	SPECULAR_LIGHT += ray * clamp(dot(smooth_normal, LIGHT), 0.0, 1.0) * schlick(vec3(0.04), 1.0, vh) * lobe(smooth_normal, VIEW, LIGHT, glaze) * coated;
#endif
	ray *= clamp(dot(NORMAL, LIGHT), 0.0, 1.0) * under;
	vec3 f0 = mix(vec3(0.04 * specular), ALBEDO, METALLIC);
	float f90 = mix(specular, 1.0, METALLIC);
	DIFFUSE_LIGHT += ray * (1.0 - schlick(vec3(0.04 * specular), specular, vh)) / PI * mix(1.0, open, 0.55);
	// Rough metal loses light between its facets. The last factor puts it back.
	SPECULAR_LIGHT += ray * schlick(f0, f90, vh) * lobe(NORMAL, VIEW, LIGHT, ROUGHNESS) * smoothstep(0.0, 0.6, open)
		* (1.0 + f0 * (1.0 / mirror_share(ROUGHNESS, clamp(dot(NORMAL, VIEW), 0.0, 1.0)).x - 1.0));
}
