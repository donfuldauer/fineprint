// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Shared by every effect shader. Colors are linear HDR and premultiplied: alpha 0 glows, alpha 1 covers.

/// R soft clouds, G coarse clouds, B ridged veins, A fine grain. Tiles.
uniform sampler2D noise_map : repeat_enable, filter_linear;

float hash1(float n) { return fract(sin(n * 127.1) * 43758.5453); }
float hash2(vec2 p) { return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453); }
/// pow() of a negative number is undefined.
float squared(float x) { return x * x; }
float sat(float x) { return clamp(x, 0.0, 1.0); }
float top(vec3 c) { return max(c.r, max(c.g, c.b)); }
vec4 nz(vec2 p) { return textureLod(noise_map, p, 0.0); }
mat2 rot(float a) { float c = cos(a), s = sin(a); return mat2(vec2(c, s), vec2(-s, c)); }
/// Effect shaders count v upward, picture files start at the top.
vec2 upright(vec2 uv) { return vec2(uv.x, 1.0 - uv.y); }
