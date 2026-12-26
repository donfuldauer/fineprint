// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Stone, wood and metal in one material: triplanar relief for everything the sculpting tools of the
// web version build, plus the baked carving of a table (define TABLE and `table_glow`).
// Vertices: COLOR rgb tint, a moss. UV metal and glow. Tables: UV2 place on the carving, CUSTOM0.x its weight.
#include "place.gdshaderinc"

// Tileable stone: slope x, slope y, height, tone.
uniform sampler2D grain : filter_linear_mipmap_anisotropic, repeat_enable, hint_default_white;
uniform float grain_scale = 0.42; // Repeats per unit.
uniform float relief = 1.0;
uniform float roughness : hint_range(0.0, 1.0) = 0.85;
uniform vec3 moss : source_color = vec3(0.32, 0.39, 0.16);
uniform float wet : hint_range(0.0, 1.0) = 0.0; // Rain on upward faces.
uniform float highlight = 1.6; // Upper limit of a highlight.
#include "dapple.gdshaderinc"
#ifdef TABLE
group_uniforms table;
uniform sampler2D table_albedo : source_color, filter_linear_mipmap_anisotropic;
uniform sampler2D table_relief : filter_linear_mipmap_anisotropic; // Slope x, slope y, roughness.
uniform sampler2D table_masks : filter_linear_mipmap_anisotropic; // Occlusion, metal, glow.
uniform vec2 table_size = vec2(21.0, 17.0);
group_uniforms;
varying vec3 carving;
#endif
instance uniform float color_gain = 1.0; // For meshes whose vertex colors were scaled to fit 0..1.

varying vec3 local;
varying vec3 local_normal;
varying vec3 world;
varying vec3 tint;
varying float moss_share;
varying vec3 daylight; // Sun and leaves above, for light().
varying float open; // Occlusion, for light().

void vertex() {
	local = VERTEX;
	local_normal = NORMAL;
	world = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz;
	tint = to_linear(COLOR.rgb) * color_gain;
	moss_share = COLOR.a;
#ifdef TABLE
	carving = vec3(UV2, CUSTOM0.x);
#endif
}

void fragment() {
	vec3 n = normalize(local_normal), w = pow(abs(n), vec3(5.0));
	w /= w.x + w.y + w.z;
	vec3 q = local * grain_scale;
	vec4 a = texture(grain, q.zy + 0.31), b = texture(grain, q.xz), c = texture(grain, q.xy + 0.67);
	vec2 ga = unpack_slope(a.xy), gb = unpack_slope(b.xy), gc = unpack_slope(c.xy);
	vec2 hv = a.zw * w.x + b.zw * w.y + c.zw * w.z;
	vec3 color = tint, glow = color * UV.y, carve = vec3(0.0);
	float metal = UV.x, rough = roughness, ao = 1.0, plain = 1.0, still = 1.0;
#ifdef TABLE
	{
		float on = carving.z;
		vec2 uv = carving.xy / table_size + 0.5;
		vec3 paint = texture(table_albedo, uv).rgb, form = texture(table_relief, uv).rgb, mask = texture(table_masks, uv).rgb;
		vec2 slope = unpack_slope(form.xy);
		vec3 down = mix(vec3(0.0, 0.0, 1.0), vec3(0.0, -1.0, 0.0), smoothstep(0.6, 0.9, n.z));
		plain = 1.0 - on;
		carve = (vec3(1.0, 0.0, 0.0) * slope.x + down * slope.y) * on;
		color = mix(color, paint * mix(0.86, 1.12, hv.x), on);
		metal = mix(metal, mask.g, on);
		rough = mix(rough, form.z + (hv.x - 0.5) * 0.16, on);
		ao = mix(1.0, mask.r, on);
		still = mix(1.0, smoothstep(0.08, 0.42, form.z), on);
		glow += table_glow(vec3(mask.b, fract(atan(carving.y, carving.x) / TAU + 0.5), mask.g), world, color) * on;
	}
#endif
	vec3 slope = (vec3(0.0, ga.y, ga.x) * w.x + vec3(gb.x, 0.0, gb.y) * w.y + vec3(gc.x, gc.y, 0.0) * w.z) * relief;
	float is_metal = step(0.5, UV.x);
	slope *= mix(1.0, 0.13, is_metal) * mix(0.42, 1.0, plain) * still;
	vec3 stone = color * mix(0.52, 1.28, hv.x) * mix(0.8, 1.18, hv.y);
	// Dirt settles low in the grain, and rust and wear break up metal.
	stone = mix(stone, stone * vec3(0.72, 0.62, 0.5), smoothstep(0.55, 0.3, hv.x) * 0.6);
	color = mix(color, stone, plain * mix(1.0, 0.55, is_metal));
	rough = mix(rough, mix(roughness + (0.5 - hv.x) * 0.25, 0.3 + hv.y * 0.35, is_metal), plain);
	ao *= mix(1.0, smoothstep(0.15, 0.6, hv.x) * 0.45 + 0.55, plain);
	float green = moss_share * smoothstep(0.35, 0.62, n.y * 0.42 + (hv.y - 0.5) * 1.5 + (0.55 - hv.x) * 0.5 + moss_share * 0.18);
	vec4 f = texture(grain, (abs(n.y) > 0.5 ? q.xz : q.xy + q.zy) * 5.3);
	color = mix(color, moss * mix(0.45, 1.9, f.z) * mix(0.75, 1.3, hv.y), green);
	rough = mix(rough, 0.98, green);
	slope = mix(slope, vec3(unpack_slope(f.xy), 0.0).xzy * 1.6, green);
	metal *= 1.0 - green;
	float soaked = wet * smoothstep(0.55, 0.95, n.y) * plain * (1.0 - is_metal) * (0.35 + 0.65 * smoothstep(0.62, 0.38, hv.x));
	rough = mix(rough, 0.14, soaked);
	slope = mix(slope, slope * 0.25, soaked) + carve;
	color *= 1.0 - 0.45 * soaked;

	vec3 bumped = normalize(MODEL_NORMAL_MATRIX * normalize(n - (slope - n * dot(slope, n))));
	NORMAL = normalize((VIEW_MATRIX * vec4(bumped, 0.0)).xyz);
	rough = clamp(rough, 0.05, 1.0);
	// Widen highlights where relief changes faster than the pixels, so carved stone never sparkles.
	vec3 dx = dFdx(NORMAL), dy = dFdy(NORMAL);
	rough = sqrt(sqrt(min(1.0, pow(rough, 4.0) + min(0.55, (dot(dx, dx) + dot(dy, dy)) * 0.7))));
	ALBEDO = color;
	METALLIC = clamp(metal, 0.0, 1.0);
	ROUGHNESS = softened(rough, n);
	vec3 eye = normalize(CAMERA_POSITION_WORLD - world);
	IRRADIANCE = vec4(ambient_light(bumped) * ao, 1.0);
	RADIANCE = vec4(0.0, 0.0, 0.0, 1.0);
	EMISSION = glow + mirrored_light(bumped, eye, ROUGHNESS, ALBEDO, METALLIC) * ao * ao;
	daylight = place_sun * dapple(world);
	open = ao;
}

void light() {
	vec3 fresnel, spec = glint(NORMAL, VIEW, LIGHT, ROUGHNESS, mix(vec3(0.04), ALBEDO, METALLIC), fresnel);
	vec3 ray = clamp(dot(NORMAL, LIGHT), 0.0, 1.0) * ATTENUATION * LIGHT_COLOR * shaded(daylight, LIGHT_IS_DIRECTIONAL);
	DIFFUSE_LIGHT += ray * (1.0 - fresnel) / PI * mix(1.0, open, 0.55);
	SPECULAR_LIGHT += min(ray * spec * open, vec3(highlight));
}
