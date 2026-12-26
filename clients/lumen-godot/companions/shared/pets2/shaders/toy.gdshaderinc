// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// First half of every companion material: a standard surface that a function paints per pixel in the
// space of the rest pose. A shader includes this, defines `void paint(inout Toy s)`, and then
// includes toy_surface.gdshaderinc. Options before the first include:
//   PLAIN  the model has no colors and no roughness of its own (umbra)
//   RIGID  the mesh hangs on a bone and isn't skinned (eyes)
//   COAT   has a clear coat
#include "noise.gdshaderinc"
#include "rest.gdshaderinc"

uniform vec3 rim_color = vec3(0.3, 0.3, 0.4); // Linear.
uniform float reflection = 0.6; // Strength of the studio reflections.
uniform sampler2D studio : filter_linear, repeat_enable, hint_default_black;
uniform float specular = 1.0;
#ifdef COAT
uniform float coat : hint_range(0.0, 1.0) = 1.0;
uniform float coat_roughness : hint_range(0.0, 1.0) = 0.04;
#endif
group_uniforms live; // The scripts write these for each companion.
instance uniform float clock = 0.0;
instance uniform float power = 0.0; // -1 almost out, 0 normal, 1 blazing.
instance uniform float ambience = 0.87; // How bright the place is.
instance uniform vec2 mouth_shape = vec2(0.35, 0.0); // Smile and opening.
instance uniform vec3 fill_sky = vec3(0.121, 0.164, 0.24);
instance uniform vec3 fill_ground = vec3(0.0081, 0.0059, 0.0051);
group_uniforms;

struct Toy { vec3 color; float rough; float metal; vec3 glow; float ao; float height; float coat; vec4 mask; vec3 p; vec3 n; vec3 view; float facing; };

/// Mouth on a plane. q is -1..1 across. Returns rgb and coverage.
vec4 mouth(vec2 q, float smile, float open, vec3 line) {
	float w = 1.0 - q.x * q.x;
	float curve = smile * (q.x * q.x * 0.62 - 0.22);
	float top = curve + open * 0.12 * w, low = curve - open * 0.78 * sqrt(max(w, 0.0));
	float e = fwidth(q.y) + 0.02;
	float inside = smoothstep(-e, e, top - q.y) * smoothstep(-e, e, q.y - low) * step(abs(q.x), 1.0) * step(0.03, open);
	float lip = min(abs(q.y - top), open > 0.03 ? abs(q.y - low) : 9.0);
	float stroke = (1.0 - smoothstep(0.07, 0.07 + e * 1.5, lip)) * smoothstep(1.06, 0.94, abs(q.x));
	vec3 deep = mix(vec3(0.10, 0.012, 0.014), vec3(0.62, 0.09, 0.08), smoothstep(-0.05, 0.1, low + 0.42 * open - q.y - q.x * q.x * 0.35));
	return vec4(mix(deep, line, stroke), max(inside, stroke));
}
