// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Pressure ring with split colors at its lips, so that it reads as bent light. params.x: thickness.
#include "res://vfx/pieces/piece.gdshaderinc"

void vertex() {
	FLAT_VERTEX
}

void fragment() {
	float r = length(at), a = atan(at.y, at.x) / TAU;
	float n = nz(vec2(a * 3.0, seed)).r - 0.5, wide = params.x * (1.0 - progress * 0.55);
	float R = 0.94 - wide * 0.4 + n * 0.01, x = (r - R) / wide;
	float lip = exp(-squared(x * 5.0)), red = exp(-squared((x - 0.13) * 6.0)), blue = exp(-squared((x + 0.13) * 6.0));
	float tail = smoothstep(-1.0, 0.0, x) * smoothstep(0.12, 0.0, x);
	float streak = pow(nz(vec2(a * 12.0, r * 0.4 - progress * 0.6 + seed)).r, 2.0);
	float broken = 0.25 + 1.15 * smoothstep(0.25, 0.8, nz(vec2(a * 4.0, seed + progress * 0.12)).r);
	vec3 c = color_a * lip * 0.8 + color_a * vec3(1.3, 0.35, 0.2) * red * 0.55 + color_a * vec3(0.2, 0.5, 1.4) * blue * 0.55;
	c += color_b * tail * tail * (0.35 + streak * 1.8);
	float dark = smoothstep(-0.9, -0.15, x) * smoothstep(0.02, -0.12, x) * 0.38;
	PAINT(vec4(c, dark) * broken * pow(1.0 - progress, 1.25) * smoothstep(1.0, 0.98, r))
}
