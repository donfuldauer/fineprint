// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// Contact shadow and spill light in one quad. Works on every quality tier.
shader_type spatial;
render_mode unshaded, blend_premul_alpha, depth_draw_never, fog_disabled, shadows_disabled;

/// Spill light, linear.
uniform vec3 glow = vec3(1.0, 0.36, 0.08);
uniform float amount = 0.3;
instance uniform float brightness = 1.0;
/// Height of the body above the ground softens the shadow.
instance uniform float height = 0.0;

void fragment() {
	float r = length(UV * 2.0 - 1.0), core = 0.3 + height * 0.06;
	float shade = smoothstep(core + 0.28, core * 0.4, r) * min(0.85, 0.66 / (1.0 + height * 1.4));
	ALBEDO = glow * amount * brightness * pow(clamp(1.0 - r, 0.0, 1.0), 2.4) * (1.0 - shade);
	ALPHA = shade;
}
