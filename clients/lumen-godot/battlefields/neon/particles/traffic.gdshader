// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type particles;
render_mode disable_velocity;
// Places every vehicle in its lane from the distance travelled alone.
#include "res://battlefields/shared/particles/random.gdshaderinc"
uniform float travelled = 0.0; // The script of the city adds to it, faster when the match heats up.
uniform float block = 19.0; // Distance between two streets.
uniform float reach = 300.0; // Length of a lane.

void process() {
	uint state = hash(NUMBER + 4108u);
	bool along_x = rand(state) < 0.45;
	float way = rand(state) < 0.5 ? -1.0 : 1.0, across = (floor(between(state, vec2(-6.0, 6.0))) + 0.5) * block + (along_x ? 2.0 : 0.0) + way * between(state, vec2(0.6, 1.7));
	// Most of them fly in four stacked lanes.
	vec4 lanes = vec4(-10.0, -17.0, -26.0, -36.0);
	float y = rand(state) < 0.6 ? lanes[int(rand(state) * 3.999)] + between(state, vec2(-0.5, 0.5)) : -61.0;
	float s = mod(rand(state) * reach + travelled * way * between(state, vec2(9.0, 17.0)), reach) - 170.0;
	TRANSFORM = mat4(1.0);
	TRANSFORM[3].xyz = along_x ? vec3(s + 20.0, y, across) : vec3(across, y, s - 20.0);
	CUSTOM = vec4(along_x ? 1.0 : 0.0, between(state, vec2(0.7, 2.6)), way, rand(state));
}
