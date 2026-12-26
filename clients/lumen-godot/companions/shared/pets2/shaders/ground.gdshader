// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, shadows_disabled, fog_disabled;
// Contact shadow and spill light in one quad of 2 x 2. Works on every quality tier.
instance uniform vec3 glow = vec3(0.0); // Linear.
instance uniform float dark = 0.62;
instance uniform float core = 0.3;
varying vec2 at;

void vertex() { at = VERTEX.xz; }

void fragment() {
	float r = length(at);
	float shade = smoothstep(core + 0.28, core * 0.4, r) * dark;
	ALBEDO = glow * pow(clamp(1.0 - r, 0.0, 1.0), 2.4) * (1.0 - shade);
	ALPHA = shade;
}
