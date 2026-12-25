// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode skip_vertex_transform;
// Loose pieces that a script moves. The custom data of an instance is its color.
#define MANY
#define TONE INSTANCE_CUSTOM.rgb
#include "crystal.gdshaderinc"
