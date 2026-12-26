// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Shape and light of the card body. Expects paint().

// The body is thicker as a tile.
uniform float thickness = 1.0;

varying vec3 spot;
varying vec3 eye;
varying vec3 facing;
varying vec3 axis_x;
varying vec3 axis_y;
varying vec3 axis_z;
varying vec3 base;
varying vec3 paper;
varying vec3 gloss;
varying float rough;

void vertex() {
	// Corners keep their radius while the body goes from card to tile, so one mesh serves both.
	spot = vec3(VERTEX.x, VERTEX.y + sign(VERTEX.y) * (half_size.y - 0.7), VERTEX.z * thickness);
	if (token > 0.5) {
		// The cut corners are small on the printed card and bold on the tile.
		float grow = 0.065 * (1.0 - morph);
		if (abs(spot.x) > 0.45) spot.y += sign(spot.y) * grow; else spot.x += sign(spot.x) * grow;
	}
	VERTEX = spot;
	facing = NORMAL;
	eye = (inverse(MODEL_MATRIX) * vec4(CAMERA_POSITION_WORLD, 1.0)).xyz - spot;
	axis_x = normalize(MODEL_MATRIX[0].xyz);
	axis_y = normalize(MODEL_MATRIX[1].xyz);
	axis_z = normalize(MODEL_MATRIX[2].xyz);
}

// White paper under a strong key must stay below the bloom threshold: only glow may bloom.
vec3 knee(vec3 c) {
	float peak = max(c.r, max(c.g, c.b));
	return peak > 0.66 ? c * (0.66 + 0.29 * (1.0 - exp(-(peak - 0.66) / 0.29))) / peak : c;
}
vec3 unknee(vec3 c) {
	float peak = max(c.r, max(c.g, c.b));
	return peak > 0.66 ? c * (0.66 - 0.29 * log(max(1.0 - (peak - 0.66) / 0.29, 0.002))) / peak : c;
}

void fragment() {
	float fine = max(log2(max(length(dFdx(spot.xy)), length(dFdy(spot.xy))) * 380.0), 0.0);
	vec3 fire = burning(spot.xy, fine);
	if (fire.x > 0.5) discard;
	Surface made = paint(View(spot, eye, facing, axis_x, axis_y, axis_z), fire);
	// Cards carry most of their own light: they stay readable under any mood.
	paper = made.albedo * 0.42 * (1.0 - made.metal);
	gloss = mix(vec3(0.04), made.albedo * 0.42, made.metal);
	rough = max(made.rough, 0.0525);
	// About what the fill light adds later, so that the knee sees it.
	base = made.albedo * 0.6 + paper * 0.1;
	ALBEDO = paper;
	EMISSION = max(knee(base) - paper * 0.1, 0.0) + made.glow;
	NORMAL = normalize(mat3(VIEW_MATRIX) * mat3(axis_x, axis_y, axis_z) * made.normal);
	ROUGHNESS = 1.0;
	SPECULAR = 0.0;
	// Metal and glass draw their own reflections.
	RADIANCE = vec4(0.0, 0.0, 0.0, 1.0);
}

void light() {
	vec3 irradiance = LIGHT_COLOR / PI * max(dot(NORMAL, LIGHT), 0.0) * ATTENUATION;
	// The reflection of the lamp itself is kept faint. A raw hot spot would hide the text.
	vec3 between = normalize(LIGHT + VIEW);
	float nh = max(dot(NORMAL, between), 0.0), nl = max(dot(NORMAL, LIGHT), 0.0), nv = max(dot(NORMAL, VIEW), 0.0);
	float a2 = pow(rough, 4.0), lobe = nh * nh * (a2 - 1.0) + 1.0;
	float reach = 0.5 / max(nl * sqrt(a2 + (1.0 - a2) * nv * nv) + nv * sqrt(a2 + (1.0 - a2) * nl * nl), 1e-6);
	vec3 fresnel = gloss + (1.0 - gloss) * exp2((-5.55473 * dot(VIEW, between) - 6.98316) * dot(VIEW, between));
	vec3 lamp = min(irradiance * PI * fresnel * reach * a2 / (PI * lobe * lobe) * 0.12, vec3(0.3));
	// The knee works on the sum of all lights, so take what is there out of it first.
	vec3 dark = knee(base);
	SPECULAR_LIGHT = knee(unknee(dark + SPECULAR_LIGHT) + irradiance * paper + lamp) - dark;
}
