// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
// The engraved frame: a hairline with corners cut inward, a fainter line inside, a gem in each corner.
float corner_cut(vec2 p, vec2 size, float inset, vec2 middle, float radius) {
	vec2 q = min(p, size - p);
	return max(max(inset - q.x, inset - q.y), radius - length(q - middle));
}
float frame_line(vec2 p, vec2 size, float px) {
	vec2 q = min(p, size - p);
	float outer = 1.0 - smoothstep(0.55 - px * 0.5, 0.55 + px * 0.5, abs(corner_cut(p, size, 0.6, vec2(0.6), 13.4)));
	float inner = 1.0 - smoothstep(0.35 - px * 0.5, 0.35 + px * 0.5, abs(corner_cut(p, size, 4.5, vec2(3.07), 15.0)));
	float gem = 1.0 - smoothstep(-px * 0.7, px * 0.7, abs(q.x - 6.0) + abs(q.y - 6.0) - 2.8);
	return max(max(outer, inner * 0.42), gem);
}
