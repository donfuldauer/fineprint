// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode skip_vertex_transform, shadows_disabled;
// The broken ring of giant crystals, which rise and sink slowly. Custom data: color, phase.
#define MANY
#define TONE INSTANCE_CUSTOM.rgb
#define PLACED(model) mat4(model[0], model[1], model[2], model[3] + vec4(0.0, sin(place_time * 0.3 + INSTANCE_CUSTOM.a) * 0.28, 0.0, 0.0))
#include "crystal.gdshaderinc"
