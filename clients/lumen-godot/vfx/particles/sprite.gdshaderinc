// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Turns the packed result of spray.gdshader into a quad. Its mesh is a 2 x 2 quad.
uniform sampler2D atlas : filter_linear_mipmap;

varying flat vec4 tint;
/// Age 0..1, seed, size, mode.
varying flat vec4 state;
varying vec3 world;
varying flat vec3 right_axis;
varying flat vec3 up_axis;

const float ATLAS = 8.0;

/// Places one corner. Returns the uv in the atlas.
vec2 place(vec2 corner, mat4 packed, vec4 custom, mat4 camera, out vec3 at, out vec3 right, out vec3 up) {
	vec3 p = packed[3].xyz, v = packed[0].xyz;
	float age = packed[1].x, spin = packed[2].x, seed = custom.y, size = custom.z;
	bool rest = packed[1].y > 0.5;
	float mode = floor(custom.w / 64.0), cell = custom.w - mode * 64.0;
	float turn = seed * TAU + spin * age * (seed > 0.5 ? 1.0 : -1.0), s = sin(turn), c = cos(turn);
	vec3 side = camera[0].xyz, high = camera[1].xyz, look = normalize(camera[3].xyz - p);
	if (mode < 0.5) {
		right = side * c + high * s;
		up = high * c - side * s;
	} else if (mode < 1.5) {
		float speed = length(v), len = max(speed * packed[1].z, size);
		up = speed > 0.001 ? v / speed : high;
		right = normalize(cross(up, look) + side * 0.0001);
		p -= up * (len - size) * 0.8;
		up *= len / max(size, 0.0001);
	} else if (mode < 2.5) {
		right = vec3(c, 0.0, s);
		up = vec3(s, 0.0, -c);
	} else if (mode > 3.5) {
		// Wings: flies head first along its path and beats by drawing the span in.
		v *= 0.02;
		v -= look * dot(v, look);
		up = normalize(v + high * 0.0004);
		right = cross(up, look) * (0.66 + 0.4 * sin(age * spin + seed * 30.0));
	} else {
		float t1 = rest ? 0.0 : spin * age * (0.6 + seed) + seed * 40.0, t2 = seed * TAU + (rest ? 0.0 : age * 1.3);
		right = vec3(cos(t2), 0.0, sin(t2));
		up = vec3(-sin(t2), 0.0, cos(t2)) * cos(t1) + vec3(0.0, sin(t1), 0.0);
	}
	at = p + (right * corner.x + up * corner.y) * size;
	return upright((vec2(mod(cell, ATLAS), floor(cell / ATLAS)) + corner * 0.5 + 0.5) / ATLAS);
}
