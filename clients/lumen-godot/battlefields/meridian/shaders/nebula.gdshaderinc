// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
uniform samplerCube nebula : filter_linear_mipmap, repeat_disable, hint_default_black; // Logarithm of the light, eleven stops from 0.002.

vec3 void_light(vec3 d, float level) { return 0.002 * exp2(textureLod(nebula, d, level).rgb * 11.0); }
