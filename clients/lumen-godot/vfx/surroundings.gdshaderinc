// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Light of the current battlefield for matter that is lit without shadows. VfxKit keeps it current.

group_uniforms surroundings;
uniform vec3 key_direction = vec3(-0.41, 0.82, 0.41);
uniform vec3 key_light = vec3(1.0, 0.88, 0.7);
uniform vec3 sky_light = vec3(0.12, 0.16, 0.24);
uniform vec3 ground_light = vec3(0.01, 0.006, 0.005);
/// The brightest running effect.
uniform vec3 glow_position;
uniform vec3 glow_light;
group_uniforms;

vec3 ambient(vec3 normal) { return mix(ground_light, sky_light, normal.y * 0.5 + 0.5); }
