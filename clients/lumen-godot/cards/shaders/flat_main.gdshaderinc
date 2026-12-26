// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// A card straight on, evenly lit and encoded for the screen. Used for pictures in the interface.
void fragment() {
	vec2 p = vec2(UV.x - 0.5, 0.5 - UV.y) * 2.0 * half_size;
	View view = View(vec3(p, 0.0), vec3(-0.12, 0.16, 1.0), vec3(0.0, 0.0, 1.0), vec3(1.0, 0.0, 0.0), vec3(0.0, 0.8, 0.6), vec3(0.0, 0.6, 0.8));
	Surface made = paint(view, vec3(0.0));
	// The film curve of the table deepens shadows. Match it, so both pictures feel alike.
	vec3 c = pow(max(made.albedo, 0.0), vec3(1.2)) * 1.16 + made.glow * 0.6;
	c = min(c, 0.7 + (1.0 - exp(-max(c - 0.7, 0.0) * 1.6)) * 0.3);
	COLOR = vec4(mix(c * 12.92, 1.055 * pow(max(c, 0.0), vec3(1.0 / 2.4)) - 0.055, step(vec3(0.0031308), c)), smoothstep(-0.0005, 0.004, edge(p)));
}
