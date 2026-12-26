// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// The sleeve side of a card. A sleeve defines trim_color() and sleeve(), then includes
// back_main.gdshaderinc.
#include "common.gdshaderinc"

uniform vec4 flash = vec4(1.0, 1.0, 1.0, 0.0);
uniform vec4 halo_tint = vec4(1.0, 1.0, 1.0, 0.0);
uniform vec3 pointer = vec3(0.0);

#include "emblem.gdshaderinc"
