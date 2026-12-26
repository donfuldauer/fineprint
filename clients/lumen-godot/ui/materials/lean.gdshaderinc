// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Turns a flat picture toward the pointer, with the perspective of the web version.
// `p` is relative to the centre. `lean` is the pointer (-1..1 each) times the angle in radians.
vec2 lean_point(vec2 p, vec2 lean) {
	float a = -lean.y, b = lean.x;
	float z = p.y * sin(a) - p.x * sin(b) * cos(a);
	vec2 q = vec2(p.x * cos(b), p.y * cos(a) + p.x * sin(b) * sin(a));
	return q * (896.0 / (896.0 - z));
}
