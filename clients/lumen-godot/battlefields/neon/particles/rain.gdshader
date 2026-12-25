// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type particles;
render_mode disable_velocity;
// Drops that wrap around in a box over the deck. Their place follows from the clock alone.
#include "res://battlefields/shared/particles/random.gdshaderinc"
global uniform float place_time;
uniform vec3 box = vec3(30.0, 16.0, 30.0);
uniform float slant = 0.09;

void process() {
	uint state = hash(NUMBER + 91u);
	float heavy = rand(state);
	vec3 at = vec3(rand(state), fract(rand(state) - place_time * (1.05 + heavy * 0.4)), rand(state)) * box;
	at.x -= (at.y - 1.2) * slant;
	TRANSFORM = EMISSION_TRANSFORM;
	TRANSFORM[3].xyz += at;
	CUSTOM = vec4(heavy, 0.0, 0.0, 0.0);
}
