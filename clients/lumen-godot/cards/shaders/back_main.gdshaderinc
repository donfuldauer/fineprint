// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

Surface paint(View view, vec3 fire) {
	Surface made = Surface(vec3(0.0), vec3(0.0), vec3(0.0, 0.0, 1.0), 0.5, 0.0);
	vec2 p = view.p.xy;
	vec3 V = normalize(view.eye);
	vec2 slope = V.xy / max(V.z, 0.3);
	slope /= 1.0 + 0.32 * length(slope);
	slope += pointer.xy * pointer.z * 0.25;
	vec3 vw = world(V);
	sleeve(p, slope, vw, view, made);
	float ed = edge(p);
	if (view.n.z < 0.9) {
		made.normal = normalize(view.n);
		made.albedo = trim_color() * (0.2 + studio(world(view.n), vw));
		made.glow = vec3(0.0);
	}
	made.glow += halo_tint.rgb * halo_tint.a * smoothstep(0.03, 0.0, ed) * 0.7;
	made.albedo *= 1.0 - fire.z * 0.92;
	made.glow = made.glow * (1.0 - fire.z) + (burn_color * 5.0 + vec3(1.2, 0.8, 0.4)) * pow(fire.y, 1.6);
	made.glow += flash.rgb * flash.a * 1.6;
	made.albedo = mix(made.albedo, flash.rgb, flash.a * 0.7);
	return made;
}

#include "body.gdshaderinc"
