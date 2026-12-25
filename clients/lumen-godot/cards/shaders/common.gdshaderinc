// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Shape, color and noise helpers shared by the body, the back and the aura of a card. "Up" is +Y in
// card space. Colors are linear.

// Seconds of the card clock. CardFactory advances it, so pictures of a moment are repeatable.
#ifdef FLAT
// Pictures stand still.
const float card_time = 3.0;
#else
global uniform float card_time;
#endif
// R soft and G ridged noise, B distance to a network of cracks, A white noise.
uniform sampler2D noise_map : filter_linear_mipmap, repeat_enable;
uniform float morph : hint_range(0.0, 1.0) = 0.0;
uniform float token = 0.0;
uniform float seed = 0.0;
uniform float hues = 1.0;
uniform vec3 tints[3];
uniform vec2 half_size = vec2(0.5, 0.7);
uniform float dissolve : hint_range(0.0, 1.0) = 0.0;
uniform vec3 burn_color = vec3(1.0, 0.35, 0.08);

// Where a point of the card is seen from. Everything is in card space, except the axes of the card.
struct View {
	vec3 p;
	vec3 eye;
	vec3 n;
	vec3 x;
	vec3 y;
	vec3 z;
};
struct Surface {
	vec3 albedo;
	vec3 glow;
	// Card space.
	vec3 normal;
	float rough;
	float metal;
};

// Explicit level in the variable "fine", so it is safe inside any branch.
#define noise(at) textureLod(noise_map, at, fine)
#define world(normal) normalize(view.x * (normal).x + view.y * (normal).y + view.z * (normal).z)
float sat(float x) { return clamp(x, 0.0, 1.0); }

vec3 to_linear(vec3 c) { return mix(c / 12.92, pow((max(c, 0.0) + 0.055) / 1.055, vec3(2.4)), step(vec3(0.04045), c)); }
float luma(vec3 c) { return dot(c, vec3(0.2126, 0.7152, 0.0722)); }
mat2 turn(float a) { float s = sin(a), c = cos(a); return mat2(vec2(c, -s), vec2(s, c)); }
// Distance to the outline, positive inside.
float edge(vec2 p) {
	vec2 a = abs(p);
	if (token > 0.5) return min(min(half_size.x - a.x, half_size.y - a.y), (half_size.x + half_size.y - mix(0.085, 0.15, morph) - a.x - a.y) * 0.70710678);
	vec2 q = a - half_size + 0.055;
	return 0.055 - length(max(q, 0.0)) - min(max(q.x, q.y), 0.0);
}
vec3 hue(float x) {
	if (hues < 1.5) return tints[0];
	if (hues < 2.5) return mix(tints[0], tints[1], smoothstep(0.32, 0.68, x));
	return mix(mix(tints[0], tints[1], smoothstep(0.15, 0.42, x)), tints[2], smoothstep(0.58, 0.85, x));
}
vec3 rainbow(float t) { return 0.5 + 0.5 * cos(6.2831853 * (t + vec3(0.0, 0.33, 0.67))); }
// What polished metal sees: a dark room, a soft box above and a narrow strip light.
float studio(vec3 n, vec3 v) {
	vec3 r = reflect(-v, n);
	float up = r.y * 0.5 + 0.5;
	return 0.16 + 0.95 * smoothstep(0.45, 0.98, up) + 0.9 * smoothstep(0.16, 0.0, abs(r.x * 0.9 + r.z * 0.25 - 0.22)) * smoothstep(0.2, 0.7, up)
		+ 0.35 * smoothstep(0.35, 0.0, up);
}
// Burning away. x: burned, y: glowing front, z: char.
vec3 burning(vec2 p, float fine) {
	if (dissolve <= 0.001) return vec3(0.0);
	float n = noise(p * 0.42 + seed).r * 0.62 + noise(p * 1.3 - seed).g * 0.26 + (p.y / half_size.y * 0.5 + 0.5) * 0.3;
	float d = n - mix(0.26, 1.16, dissolve);
	return vec3(step(d, 0.0), smoothstep(0.055, 0.0, d), smoothstep(0.2, 0.02, d));
}
