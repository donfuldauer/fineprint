// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
shader_type particles;
render_mode disable_velocity;
// Endless motes, petals, haze and birds that wrap around in a box. The place of each follows from the
// clock alone, so a layer looks right from its first frame.
#include "random.gdshaderinc"
global uniform float place_time;
global uniform float place_drift;

uniform vec3 box = vec3(10.0);
uniform vec3 velocity = vec3(0.1, 0.0, 0.0);
uniform vec2 size = vec2(0.02, 0.05);
uniform float wander = 0.3; // Sideways, in units.
uniform float twinkle : hint_range(0.0, 1.0) = 0.0;
uniform float tumble = 1.0;
uniform bool tumbles = false; // Petals and leaves turn in space. Others face the camera.
uniform int variant = 1; // Another number, another arrangement.
group_uniforms colors;
uniform vec4 color_a : source_color = vec4(1.0);
uniform vec4 color_b : source_color = vec4(1.0);
uniform vec4 color_c : source_color = vec4(1.0);
uniform int color_count : hint_range(1, 3) = 1;
uniform float brightness = 1.0;

void process() {
	uint state = hash(NUMBER * 97u + uint(variant) * 7919u);
	vec3 home = vec3(rand(state), rand(state), rand(state)), r = vec3(rand(state), rand(state), rand(state) * 0.98);
	float scale = between(state, size);
	int pick = int(floor(rand(state) * float(color_count)));
	vec4 c = pick == 0 ? color_a : (pick == 1 ? color_b : color_c);
	c.rgb *= brightness * between(state, vec2(0.75, 1.2));
	vec3 at = home * box + velocity * place_time * (0.6 + 0.8 * r.x) + vec3(1.0, 0.0, 0.3) * (place_drift - place_time) * (0.5 + r.y) * step(1e-4, wander);
	vec3 k = mod(at, box) / box, edge = smoothstep(vec3(0.0), vec3(0.12), k) * smoothstep(vec3(1.0), vec3(0.88), k);
	float t = place_time * (0.4 + r.y);
	vec3 p = (k - 0.5) * box + wander * vec3(sin(t * 1.3 + r.x * 40.0), 0.35 * sin(t * 2.1 + r.z * 30.0), cos(t + r.y * 50.0));
	c.a *= edge.x * edge.y * edge.z * mix(1.0, 0.5 + 0.5 * sin(place_time * (1.0 + 2.0 * r.x) + r.z * 60.0), twinkle);
	vec3 euler = r * 6.283 + vec3(place_time * (0.6 + r.y), place_time * (r.x - 0.5) * 2.0, place_time * (r.z - 0.5)) * tumble;
	mat3 basis = (tumbles ? turned(euler) : mat3(1.0)) * scale;
	TRANSFORM = EMISSION_TRANSFORM * mat4(vec4(basis[0], 0.0), vec4(basis[1], 0.0), vec4(basis[2], 0.0), vec4(p, 1.0));
	COLOR = c;
	CUSTOM = vec4(euler.z, 1.0, r.z, 0.0);
}
