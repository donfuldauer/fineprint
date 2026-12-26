// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// The hemisphere light of the web version, as a surrounding of two half spaces. Godot integrates it
// for diffuse light and filters it for reflections, which gives what Three.js computes per pixel.
// Never visible itself: the background is a plain color.
shader_type sky;
// Linear radiance: color x intensity / pi. Stage sets both.
uniform vec3 sky_radiance = vec3(0.3);
uniform vec3 ground_radiance = vec3(0.05);

void sky() {
	COLOR = mix(ground_radiance, sky_radiance, step(0.0, EYEDIR.y));
}
