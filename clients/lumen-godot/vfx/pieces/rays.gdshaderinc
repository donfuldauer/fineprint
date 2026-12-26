// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Rays that turn behind a disc.
#include "res://vfx/pieces/piece.gdshaderinc"

void vertex() {
	FLAT_VERTEX
}

void fragment() {
	float r = length(at), a = atan(at.y, at.x) / TAU;
	float n = nz(vec2(a * 3.0 + TIME * 0.02, seed)).r * nz(vec2(a * 5.0 - TIME * 0.03, seed + 0.4)).r;
	float f = smoothstep(0.12, 0.55, n) * pow(sat(1.0 - r), 1.5) + exp(-r * 5.0) * 0.5;
	PAINT(vec4(color_b * f + color_a * f * f, 0.0))
}
