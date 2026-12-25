// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, shadows_disabled, fog_disabled;
// Towers: windows, roofs and light tubes from one number per tower (INSTANCE_CUSTOM.x). The mesh is a
// unit box that stands on y = 0.
#include "haze.gdshaderinc"
varying vec3 world;
varying vec3 facing;
varying vec3 local;
varying flat vec3 size;
varying flat float seed;

void vertex() {
	seed = INSTANCE_CUSTOM.x;
	local = VERTEX;
	facing = NORMAL;
	size = vec3(MODEL_MATRIX[0][0], MODEL_MATRIX[1][1], MODEL_MATRIX[2][2]);
	world = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz;
}

vec3 lamp(float h) {
	return h < 0.42 ? vec3(1.0, 0.55, 0.2) : (h < 0.62 ? vec3(1.0, 0.8, 0.5) : (h < 0.84 ? vec3(0.25, 0.75, 1.0) : vec3(1.0, 0.25, 0.6)));
}

void fragment() {
	float top = world.y + (1.0 - local.y) * size.y, alive = step(dark, fract(seed * 0.731));
	vec3 body = mix(vec3(0.022, 0.03, 0.055), vec3(0.05, 0.035, 0.06), fract(seed * 3.7)), c;
	if (facing.y > 0.5) {
		// Roof: tar, wet patches, parapet and small plant.
		vec2 q = local.xz * size.xz, e = size.xz * 0.5 - abs(q);
		float rim = min(e.x, e.y), n = fbm(world.xz * 0.7);
		c = body * (0.8 + n) + vec3(0.02, 0.045, 0.07) * smoothstep(0.5, 0.62, n);
		c += smoothstep(0.05, 0.0, abs(rim - 0.2)) * lamp(fract(seed * 5.3)) * 0.9 * alive * step(0.35, fract(seed * 1.9));
		c *= 0.6 + 0.4 * smoothstep(0.0, 0.35, rim);
		vec2 g = q / 1.7, id = floor(g), f = fract(g) - 0.5;
		float h = hash21(id + seed);
		vec2 s = vec2(0.2 + 0.18 * h, 0.16 + 0.2 * fract(h * 7.0));
		float box = max(abs(f.x) - s.x, abs(f.y) - s.y);
		if (h > 0.62 && rim > 1.0) {
			c = mix(c, body * 2.6, smoothstep(0.02, 0.0, box));
			c += vec3(0.9, 0.14, 0.1) * smoothstep(0.09, 0.0, length(f)) * step(0.5, sin(place_time * 2.0 + h * 40.0)) * 2.0 * alive;
		}
	} else {
		bool sideways = abs(facing.x) > 0.5;
		float side = sideways ? world.z : world.x, across = sideways ? size.z : size.x, pick = fract(seed * 2.3);
		vec2 cell = pick < 0.4 ? vec2(0.62, 0.86) : (pick < 0.72 ? vec2(1.3, 0.7) : vec2(0.42, 1.25));
		vec2 g = vec2(side, top - world.y) / cell, id = floor(g), f = fract(g), w = fwidth(g);
		float h = hash21(id + floor(seed * 50.0)), floor_on = hash21(vec2(id.y, seed)), beat = floor(place_time * 0.16 + h * 20.0);
		float share = 0.2 + 0.36 * fract(seed * 9.1) + step(0.86, floor_on) * 0.5;
		float on = step(hash21(id * 1.7 + beat + seed), share) * alive;
		float pane = smoothstep(0.0, 0.05 + w.x, f.x - 0.16) * smoothstep(0.0, 0.05 + w.x, 0.86 - f.x) * smoothstep(0.0, 0.05 + w.y, f.y - 0.2) * smoothstep(0.0, 0.05 + w.y, 0.84 - f.y);
		float blur = smoothstep(0.35, 0.9, max(w.x, w.y));
		vec3 glow = lamp(mix(fract(seed * 4.4), h, 0.45)) * (0.35 + 1.1 * h * h) * (0.55 + 0.5 * f.y);
		c = body * (0.55 + 0.7 * fbm(vec2(side, world.y) * 0.4)) * (0.7 + 0.3 * smoothstep(0.0, 0.1, f.y));
		float mull = smoothstep(0.03 + w.x, 0.0, abs(f.x - 0.51)) * step(0.45, cell.x) * (1.0 - blur);
		float slab = smoothstep(0.1, 0.02, f.y) * (1.0 - blur), unit = step(0.9, h) * step(0.3, f.x) * step(f.x, 0.7) * step(0.86, f.y) * (1.0 - blur);
		c += body * (slab * 1.1 + unit * 2.2);
		// Blinds and lamps inside, so no two windows match.
		float blind = step(f.y, 0.2 + 0.55 * fract(h * 13.0)) * step(0.5, fract(h * 29.0));
		glow *= (1.0 - 0.85 * mull) * (1.0 - 0.5 * blind) * (1.0 + 1.3 * smoothstep(0.3, 0.0, distance(f, vec2(0.3 + 0.4 * fract(h * 57.0), 0.4))) * step(0.6, fract(h * 17.0)));
		c += glow * mix(on * pane, share * 0.42 * alive, blur) * step(0.45, top - world.y);
		// Corner tubes and crown lines on a few towers.
		float corner = (0.5 - abs(sideways ? local.z : local.x)) * across, style = fract(seed * 6.7), cw = fwidth(corner);
		float far = clamp(0.1 / max(cw, 0.001), 0.0, 1.0);
		vec3 tube = lamp(fract(seed * 8.9) * 0.4 + 0.55);
		c += tube * smoothstep(0.12 + cw, 0.03, corner) * far * step(style, 0.3) * 1.5 * alive;
		c += tube * smoothstep(0.1, 0.02, abs(top - world.y - 0.28)) * step(0.3, style) * step(style, 0.66) * 1.6 * alive;
		c *= 0.35 + 0.65 * smoothstep(0.0, 0.9, corner + 0.35);
	}
	ALBEDO = haze(c, world, CAMERA_POSITION_WORLD);
}
