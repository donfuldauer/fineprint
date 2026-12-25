// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// What everything in the void shares: its clock, its moods and the nebula. Meridian writes the moods.
// Include it after the parts of battlefields/shared.
#ifndef PLACE
global uniform float place_time;
#endif
group_uniforms moods;
uniform float swell = 0.0; // Swell of the whole sky, 0 at rest.
uniform float chart : hint_range(0.0, 1.0) = 0.0; // The constellations are fully lit.
uniform float eclipse : hint_range(0.0, 1.0) = 0.0; // The star goes dark and the light drains.
group_uniforms;
