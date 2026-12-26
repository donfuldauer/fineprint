// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// The printed side of a card. A shader sets STYLE first: 0 standard, 1 borderless, 2 comic, 3 glass,
// 4 retro. FLAT is set for pictures in the interface, which are drawn without linear 2D.
#include "common.gdshaderinc"

#ifdef FLAT
uniform sampler2D art_map : filter_linear_mipmap_anisotropic, repeat_disable;
vec3 art_lod(vec2 uv, float lod) { return to_linear(textureLod(art_map, uv, lod).rgb); }
vec3 art_grad(vec2 uv, vec2 dx, vec2 dy) { return to_linear(textureGrad(art_map, uv, dx, dy).rgb); }
#else
uniform sampler2D art_map : source_color, filter_linear_mipmap_anisotropic, repeat_disable;
vec3 art_lod(vec2 uv, float lod) { return textureLod(art_map, uv, lod).rgb; }
vec3 art_grad(vec2 uv, vec2 dx, vec2 dy) { return textureGrad(art_map, uv, dx, dy).rgb; }
#endif
// White is near.
uniform sampler2D depth_map : filter_linear_mipmap, repeat_disable;
// Printed layers of the card and of the tile, premultiplied and in display space, so that small text
// keeps its weight and has no fringe.
uniform sampler2D ink_map : hint_default_transparent, filter_linear_mipmap_anisotropic, repeat_disable;
uniform sampler2D tile_map : hint_default_transparent, filter_linear_mipmap_anisotropic, repeat_disable;
// RG normal, B metal, A frosted glass.
uniform sampler2D relief_map : filter_linear_mipmap_anisotropic, repeat_disable;
#if STYLE == 3
// Stained glass. RGB color of the pane in display space, A distance to the lead.
uniform sampler2D cells_map : filter_linear_mipmap, repeat_disable;
// For pictures without cut glass: RG of cells_map is the centre of each pane instead.
uniform bool cells_generic = false;
#endif
// Samples along the view ray through the picture.
uniform int depth_steps = 10;
uniform float foil = 0.0;
uniform float tap = 0.0;
uniform float land = 0.0;
// Whether the ink and the tile have been printed.
uniform vec2 printed = vec2(0.0);
// Deathtouch, lifelink, indestructible, hexproof.
uniform vec4 state_a = vec4(0.0);
// First strike (2 for double strike), trample, haste, menace.
uniform vec4 state_b = vec4(0.0);
// Summoning sick, hurt, unused, vigilance.
uniform vec4 state_c = vec4(0.0);
uniform vec4 flash = vec4(1.0, 1.0, 1.0, 0.0);
uniform vec4 halo_tint = vec4(1.0, 1.0, 1.0, 0.0);
// XY place, Z strength.
uniform vec3 pointer = vec3(0.0);

const float PIVOT = 0.55;
vec2 art_uv(vec2 q) { return vec2(q.x, q.y / -1.4) / 1.05 + 0.5; }
vec4 hexa(vec2 p) {
	const vec2 s = vec2(1.0, 1.7320508);
	vec4 c = floor(vec4(p, p - vec2(0.5, 1.0)) / s.xyxy) + 0.5;
	vec4 h = vec4(p - c.xy * s, p - (c.zw + 0.5) * s);
	vec4 r = dot(h.xy, h.xy) < dot(h.zw, h.zw) ? vec4(h.xy, c.xy) : vec4(h.zw, c.zw + 0.5);
	vec2 a = abs(r.xy);
	return vec4(0.5 - max(dot(a, s * 0.5), a.x), r.zw, 0.0);
}
// Looks through the card into the picture. Returns the place that is seen and its nearness.
vec2 look(vec2 q, vec2 S, float lod, out float h) {
if (depth_steps < 2) {
		h = textureLod(depth_map, art_uv(q), lod).r;
		vec2 r = q + S * (h - PIVOT);
		h = textureLod(depth_map, art_uv(r), lod).r;
		return r;
	}
	float dz = 1.0 / float(depth_steps), z = 1.0, before = 0.0, under = 0.0;
	h = 1.0;
	for (int i = 0; i < depth_steps; i++) {
		float d = textureLod(depth_map, art_uv(q + S * (z - PIVOT)), lod).r;
		under = d - z;
		if (under >= 0.0) break;
		before = under;
		z -= dz;
	}
	if (z < 0.999) z += dz * sat(under / max(under - before, 1e-4));
	h = z;
	return q + S * (z - PIVOT);
}
vec3 frosted(vec2 uv) {
	return 0.25 * (art_lod(uv + vec2(0.021, 0.008), 4.3) + art_lod(uv + vec2(-0.008, 0.019), 4.3)
		+ art_lod(uv + vec2(-0.021, -0.008), 4.3) + art_lod(uv + vec2(0.008, -0.019), 4.3));
}

// The printed side.
Surface paint(View view, vec3 fire) {
	Surface made;
	vec2 p = view.p.xy;
	float ed = edge(p), m = morph, card = 1.0 - m;
	vec3 V = normalize(view.eye);
	vec2 slope = V.xy / max(V.z, 0.3);
	slope /= 1.0 + 0.32 * length(slope);
	vec2 q = p + vec2(0.0, 0.119 * m);
	vec2 ink_uv = vec2(q.x, q.y / -1.4) + 0.5;
	vec2 dx = dFdx(q), dy = dFdy(q);
	float pixel = max(length(dx), length(dy));
	float lod = max(log2(pixel * 330.0), 1.7);
	float fine = max(log2(pixel * 380.0), 0.0);
	vec2 light = normalize(vec2(-0.55, 0.8) + pointer.xy * pointer.z * 2.0);

	// ---- the picture ----
#if STYLE == 1
	float reach = 0.13;
#elif STYLE == 4
	float reach = 0.04;
#else
	float reach = 0.1;
#endif
	float h;
	vec2 at = look(q, slope * reach, lod, h);
	vec2 uv = art_uv(at), tx = vec2(dx.x, dx.y / 1.4), ty = vec2(dy.x, dy.y / 1.4);
	vec3 art = art_grad(uv, tx, ty);
	vec2 px = vec2(1.0, -0.714) * max(pixel, 0.0022);
	vec4 dn = vec4(textureLod(depth_map, uv + vec2(px.x, 0.0), lod).r, textureLod(depth_map, uv - vec2(px.x, 0.0), lod).r,
								textureLod(depth_map, uv + vec2(0.0, px.y), lod).r, textureLod(depth_map, uv - vec2(0.0, px.y), lod).r);
	vec2 lean = vec2(dn.y - dn.x, dn.w - dn.z);
	float relight = clamp(dot(lean, light) * 3.2, -0.35, 0.8);
	made.glow = vec3(0.0);
	vec2 bump = vec2(0.0);
	made.rough = 0.5;
	made.metal = 0.0;
	float grey = luma(art);

#if STYLE == 0 || STYLE == 1
	art *= 1.0 + relight * 0.7;
	// Room for the film curve: a touch darker and richer than the painting.
	art = max(mix(vec3(luma(art)), art, 1.14), 0.0) * 0.86;
	// The far picture sits in the shade of the frame.
	float well = min(ed, 0.2);
	art *= mix(1.0, smoothstep(0.0, 0.16, well), 0.4 * (1.0 - h));
#endif
#if STYLE == 1
	{
		float sweep = fract(dot(p, vec2(0.34, 0.2)) + slope.x * 0.55 - slope.y * 0.25 + pointer.x * 0.2 + card_time * 0.045 + seed);
		float bandy = smoothstep(0.32, 0.5, sweep) * smoothstep(0.68, 0.5, sweep);
		art += rainbow(sweep * 1.4 + h * 0.6) * bandy * (0.05 + 0.28 * h * grey + 0.12 * abs(lean.x + lean.y) * 8.0);
	}
#endif
#if STYLE == 2
	{
		vec2 o = vec2(1.0, 0.714) * max(0.0032, pixel * 1.1);
		float l0 = luma(art_lod(uv + vec2(o.x, 0.0), lod)), l1 = luma(art_lod(uv - vec2(o.x, 0.0), lod));
		float l2 = luma(art_lod(uv + vec2(0.0, o.y), lod)), l3 = luma(art_lod(uv - vec2(0.0, o.y), lod));
		vec2 g = sqrt(max(vec2(l0, l2), 0.0)) - sqrt(max(vec2(l1, l3), 0.0));
		float rim = length(lean);
		float ink = max(smoothstep(0.055, 0.16, rim), smoothstep(0.13, 0.3, length(g)));
		float tone = pow(sat(grey), 0.4545);
		vec3 flatly = art_lod(uv, max(lod, 2.0));
		float ft = pow(sat(luma(flatly)), 0.4545);
		float steps = floor(ft * 4.0 + 0.5) / 4.0;
		vec3 body = flatly / max(luma(flatly), 0.02);
		body = max(mix(vec3(1.0), body, 1.45), 0.0);
		vec3 pop = body * pow(max(steps * 0.86 + 0.17, 0.0), 2.2);
		float freq = 74.0, blur = pixel * freq * 1.4;
		vec2 cell = turn(0.62) * at * freq;
		float dotty = length(fract(cell) - 0.5);
		float size = clamp((0.62 - tone) * 0.95, 0.0, 0.62);
		float shade = smoothstep(size + 0.06 + blur, size - 0.06 - blur, dotty) * step(0.02, size);
		pop = mix(pop, pop * 0.26, shade * (1.0 - smoothstep(0.4, 1.2, blur) * 0.6));
		float gleam = smoothstep(0.3 + blur, 0.2 - blur, dotty) * smoothstep(0.74, 0.86, tone);
		pop = mix(pop, vec3(1.0, 0.98, 0.9), gleam * 0.7);
		art = mix(pop, vec3(0.012, 0.008, 0.014), ink);
	}
#elif STYLE == 3
	{
		vec4 pane = texture(cells_map, uv);
		vec3 cell = cells_generic ? art_lod(pane.rg, 5.0) : to_linear(pane.rgb);
		float far = pane.a * 10.6;
		float line = 1.05 + 0.6 * smoothstep(0.004, 0.011, pixel);
		vec3 soft = art_lod(uv, max(lod, 1.6));
		vec3 body = mix(cell, soft, 0.42);
		float lb = luma(body);
		body = max(mix(vec3(lb), body, 1.55), 0.0);
		// Hand-blown: seeds, streaks and a brighter middle.
		vec4 grain = noise(at * 1.7 + cell.rg);
		body *= 0.72 + 0.62 * grain.r + 0.2 * smoothstep(1.0, 8.0, far);
		float beam = smoothstep(0.55, 0.0, abs(dot(at, vec2(0.86, 0.5)) - 0.42 * sin(card_time * 0.23 + seed) - slope.x * 0.5));
		float lamp = 0.85 + 0.75 * beam;
		float lead = smoothstep(line + 0.75, line - 0.35, far);
		art = body * lamp * 1.2 / (1.0 + 0.9 * lb);
		made.glow += body * lb * (0.35 + 1.1 * beam) / (1.0 + 7.0 * lb) * (1.0 - lead);
		float circle = sat(far / line);
		vec3 came = vec3(0.045, 0.045, 0.058) + vec3(0.2, 0.21, 0.26) * smoothstep(0.55, 0.05, circle) * (0.6 + 0.8 * beam);
		art = mix(art, came, lead);
		made.glow *= 1.0 - lead;
		h = mix(h, 0.5, lead);
	}
#elif STYLE == 4
	{
		float tone = pow(sat(grey * 0.78), 0.4545);
		// Four inks on cream stock, with an engraver's line in the shadows.
		vec3 paper = vec3(0.86, 0.74, 0.53), dark = vec3(0.045, 0.026, 0.022);
		vec3 mid = mix(vec3(0.33, 0.16, 0.085), tints[0] * 0.55, 0.42), wash = mix(vec3(0.62, 0.42, 0.22), hue(q.x + 0.5) * 0.8, 0.4);
		float grain = (noise(at * 2.6).a - 0.5) * 0.13;
		float t = tone + grain;
		vec3 press = mix(dark, mid, smoothstep(0.17, 0.33, t));
		press = mix(press, wash, smoothstep(0.42, 0.52, t));
		press = mix(press, paper, smoothstep(0.66, 0.8, t));
		vec3 own = art / max(grey, 0.03) * luma(press);
		art = mix(press, own * vec3(1.05, 0.96, 0.8), 0.46);
		float freq = 105.0, blur = pixel * freq;
		float hatch = abs(fract((at.x * 0.55 + at.y + lean.x * 0.12) * freq) - 0.5) * 2.0;
		float weight = sat((0.52 - t) * 1.7);
		art = mix(art, dark, smoothstep(1.0 - weight - 0.2 - blur, 1.0 - weight + 0.2 + blur, hatch) * 0.55 * step(0.01, weight) * (1.0 - sat(blur - 0.6)));
		art *= 0.9 + 0.22 * noise(p * 1.9).g;
	}
#endif

	// ---- foil ----
	if (foil > 0.01) {
		float film = slope.x * 1.15 + slope.y * 0.85 + dot(p, vec2(0.5, 0.36)) + h * 0.55 + noise(p * 0.5 + seed).r * 0.55 + pointer.x * 0.35;
		vec3 iris = rainbow(film * 1.5);
		float crest = 0.35 + 0.65 * pow(0.5 + 0.5 * cos(film * 6.2831 * 0.75), 2.0);
		float gl = luma(art);
		art = mix(art, art * (0.55 + 1.15 * iris) + iris * 0.09, foil * 0.62 * crest);
		vec2 grid = p * 58.0;
		vec2 id = floor(grid);
		vec4 rnd = textureLod(noise_map, (id * 7.0 + 0.5) / 512.0, 0.0);
		vec2 facet = vec2(textureLod(noise_map, (id.yx * 5.0 + 3.5) / 512.0, 0.0).a, rnd.a) * 2.0 - 1.0;
		float tw = pow(sat(1.0 - length(facet - slope * 1.3 - vec2(sin(card_time * 0.5 + rnd.a * 40.0), cos(card_time * 0.41 + rnd.a * 30.0)) * 0.35)), 6.0);
		vec2 star = abs(fract(grid) - 0.5);
		float spark = tw * smoothstep(0.42, 0.0, length(star)) * smoothstep(0.55, 0.0, star.x * star.y * 30.0) * smoothstep(0.016, 0.006, pixel);
		made.glow += (iris * 0.4 + 0.8) * spark * 4.0 * foil * (0.25 + gl);
	}

	// ---- printed layer ----
	float inked = 0.0, face = card * printed.x;
	vec3 col = art;
#if STYLE == 2 || STYLE == 4
	made.glow *= 0.6;
#endif
	if (face > 0.004) {
		vec4 rel = texture(relief_map, ink_uv);
		vec4 ink = texture(ink_map, ink_uv, -0.7) * face;
		// The nearest parts of the picture reach over the metal, never over a plate.
		float over = 0.0;
#if STYLE == 0
		float window = smoothstep(0.64, 0.60, ink_uv.y) * smoothstep(0.115, 0.13, ink_uv.y);
		over = smoothstep(0.76, 0.86, h) * window;
#endif
		float pane = rel.a * face * (1.0 - over);
		if (pane > 0.004) {
			vec3 blurred = frosted(art_uv(q + slope * -0.05));
			col = mix(col, blurred * 1.1 + 0.004, pane);
			made.glow *= 1.0 - pane;
			made.rough = mix(made.rough, 0.22, pane);
		}
		ink *= 1.0 - over;
		vec3 tint = to_linear(ink.rgb / max(ink.a, 1e-3));
		bump = (rel.rg - 0.5019) * 2.0 * face * (1.0 - over);
		float metal = rel.b * face * (1.0 - over) * step(0.2, ink.a);
		vec3 n = normalize(vec3(bump * 1.5, 1.0));
		vec3 nw = world(n), vw = world(V);
		float gleam = studio(nw, vw);
#if STYLE == 3
		tint *= mix(1.0, 0.55 + gleam * 0.8, metal);
#else
		tint *= mix(1.0, 0.42 + gleam * 0.95, metal);
#endif
#if STYLE == 2 || STYLE == 4
		tint *= 1.18;
#endif
		made.glow *= 1.0 - ink.a;
		col = mix(col, tint, ink.a);
		made.metal = metal * 0.3;
		inked = ink.a;
		// Clear coat over the glass plates.
		float coat = smoothstep(0.06, 0.0, abs(dot(p, vec2(0.8, -0.6)) - slope.x * 0.9 + 0.2)) + 0.4 * smoothstep(0.02, 0.0, abs(dot(p, vec2(0.8, -0.6)) - slope.x * 0.9 + 0.1));
		col += coat * pane * 0.035;
	}

	// ---- live state, only on the table ----
	float trample = state_b.y * m;
	if (m > 0.01) {
		vec2 c = p;
		float lum = luma(col);
		col = mix(col, vec3(lum) * vec3(0.86, 0.92, 1.05), tap * 0.5 * m) * (1.0 - tap * 0.28 * m);
		float t = card_time + seed * 20.0;
		if (state_c.x > 0.004) {
			float r = length(c), a = 1.5 * (1.0 - r) + t * 0.13;
			vec2 w = turn(a) * c;
			float n1 = noise(w * 0.42 + vec2(t * 0.012, 0.0)).r, n2 = noise(turn(-a * 0.6) * c * 0.9 - vec2(0.0, t * 0.03)).r;
			float mist = smoothstep(0.78, 1.45, n1 + n2 * 0.75 + r * 0.32) * state_c.x * m;
			col = mix(col, vec3(luma(col)) * vec3(0.72, 0.82, 1.0), 0.55 * state_c.x * m);
			col = mix(col, vec3(0.62, 0.73, 0.9), mist * 0.6);
			made.glow *= 1.0 - 0.6 * state_c.x;
		}
		if (state_b.w > 0.004) col = mix(col, col * vec3(0.95, 0.4, 0.36), state_b.w * smoothstep(0.1, 0.5, p.y) * 0.75);
		if (state_a.x > 0.004) {
			vec2 f = vec2(p.x, p.y - t * 0.05);
			float n = noise(f * 0.8).r * 0.7 + noise(f * 1.9 + 0.3).g * 0.3;
			float v = smoothstep(0.24, 0.0, ed - (n - 0.42) * 0.3) * state_a.x * m;
			col = mix(col, col * vec3(0.32, 0.62, 0.2), v * 0.8);
			made.glow += vec3(0.16, 1.0, 0.1) * v * (0.18 + 1.0 * smoothstep(0.09, 0.02, ed) * n);
		}
		if (state_a.y > 0.004) {
			float beat = 0.55 + 0.45 * sin(t * 2.4);
			float ring = smoothstep(0.045, 0.0, abs(ed - 0.34 * (1.0 - fract(t * 0.38))));
			made.glow += vec3(1.0, 0.6, 0.16) * state_a.y * m * (smoothstep(0.2, 0.0, ed) * 0.42 * beat + ring * 0.2 * smoothstep(0.34, 0.1, ed));
		}
		if (state_b.z > 0.004) {
			float s = noise(vec2(p.x * 2.3, p.y * 0.11 + t * 0.55)).g * noise(vec2(p.x * 4.1 + 0.4, p.y * 0.17 + t * 0.8)).r;
			made.glow += vec3(1.0, 0.3, 0.05) * smoothstep(0.4, 0.62, s) * state_b.z * m * (0.25 + 0.95 * smoothstep(0.1, 0.5, abs(p.x)));
		}
		if (state_a.w > 0.004) {
			vec2 g = (p + slope * 0.07) * 4.2;
			vec3 bary = vec3(g.y, g.x * 0.866 - g.y * 0.5, -g.x * 0.866 - g.y * 0.5) * 1.15;
			vec3 id = floor(bary), fr = abs(fract(bary) - 0.5);
			float line = smoothstep(0.045 + pixel * 5.0, 0.0, 0.5 - max(fr.x, max(fr.y, fr.z)));
			float rnd = fract(sin(dot(id, vec3(12.9, 78.2, 37.7))) * 4375.5);
			float glint = pow(0.5 + 0.5 * cos(6.2831 * (rnd + slope.x * 0.9 + t * 0.09)), 6.0);
			float veil = smoothstep(0.62, 0.05, ed + 0.12);
			col = mix(col, col * vec3(0.66, 0.9, 1.25), 0.4 * state_a.w * m);
			made.glow += vec3(0.2, 0.55, 1.0) * state_a.w * m * (line * 0.42 * veil + glint * 0.24 * veil);
		}
		if (state_a.z > 0.004) {
			vec4 hx = hexa((p + slope * 0.09) * 7.0);
			float line = smoothstep(0.07 + pixel * 8.0, 0.0, hx.x);
			float wave = pow(0.5 + 0.5 * sin(dot(hx.yz, vec2(0.7, 0.45)) - t * 1.6), 10.0);
			float rnd = fract(sin(dot(hx.yz, vec2(12.9898, 78.233))) * 43758.5453);
			float veil = 0.3 + 0.7 * smoothstep(0.34, 0.02, ed);
			made.glow += vec3(1.0, 0.7, 0.3) * state_a.z * m * (line * (0.3 + 1.5 * wave) * veil + wave * 0.16 * rnd + smoothstep(0.02, 0.0, abs(ed - 0.07)) * 0.3);
		}
		if (state_b.x > 0.004) {
			float cyc = fract(t * 0.36);
			for (int i = 0; i < 2; i++) {
				float on = sat(state_b.x - float(i)), go = (cyc - float(i) * 0.11) * 3.4;
				float along = dot(p, vec2(0.7071, 0.7071)), across = dot(p, vec2(-0.7071, 0.7071)) * (i == 0 ? 1.0 : -1.0);
				if (i == 1) { along = dot(p, vec2(-0.7071, 0.7071)); across = dot(p, vec2(0.7071, 0.7071)); }
				float head = mix(-0.9, 0.95, sat(go));
				float trail = smoothstep(head - 0.95, head, along) * step(along, head) * smoothstep(1.25, 0.8, go);
				float wide = 0.028 * trail + 0.001;
				made.glow += vec3(0.86, 0.93, 1.0) * on * m * (smoothstep(wide, 0.0, abs(across - 0.05)) * trail * 2.2 + exp(-abs(across - 0.05) * 22.0) * trail * 0.3);
			}
		}
		if (state_c.y > 0.004) {
			float w = state_c.y, d = noise(p * 0.36 + seed * 0.7 + 0.13).b, patchy = noise(p * 0.7 + seed).r + (0.35 - length(p - vec2(0.12, 0.05))) * 0.6;
			float mask = smoothstep(0.92 - w * 0.75, 1.08 - w * 0.75, patchy + 0.12) * m;
			float width = 0.07 + 0.13 * w;
			col = mix(col, vec3(0.02, 0.005, 0.005), smoothstep(width * 2.3, width, d) * mask * 0.92);
			made.glow += vec3(1.0, 0.13, 0.03) * smoothstep(width, 0.0, d) * mask * (2.0 + 0.7 * sin(t * 3.0)) + vec3(0.5, 0.02, 0.0) * smoothstep(width * 5.0, 0.0, d) * mask * 0.35;
		}
		// Printed tile layer on top, so numbers stay readable.
		vec4 label = texture(tile_map, vec2(p.x + 0.5, 0.5 - p.y), -0.7) * smoothstep(0.35, 1.0, m) * printed.y;
		col = mix(col, to_linear(label.rgb / max(label.a, 1e-3)) * (1.0 - tap * 0.25), label.a);
		made.glow *= 1.0 - label.a * 0.92;
		inked = max(inked, label.a);
	}

	// ---- the rim ----
	vec3 n = vec3(bump * 1.5, 1.0);
	vec2 g = vec2(edge(p + vec2(0.003, 0.0)) - edge(p - vec2(0.003, 0.0)), edge(p + vec2(0.0, 0.003)) - edge(p - vec2(0.0, 0.003)));
	vec2 outward = -g / max(length(g), 1e-4);
	float wide = mix(0.021, 0.046, m) + trample * 0.03 + token * m * 0.012 - land * m * 0.014;
#if STYLE == 1
	wide *= 0.62;
#endif
	float k = sat(ed / wide), body = smoothstep(wide + pixel, wide - pixel * 0.5, ed);
	if (abs(view.n.z) < 0.9) body = 1.0;
	if (body > 0.0) {
		// A chunky half-round moulding with an inner step.
		float tip = view.n.z > 0.9 ? mix(0.95, -0.55, smoothstep(0.1, 1.0, k)) * mix(1.0, 0.0, smoothstep(0.28, 0.42, k) * smoothstep(0.72, 0.58, k)) : 0.0;
		vec3 nr = view.n.z > 0.9 ? normalize(vec3(outward * tip, 1.0)) : normalize(view.n);
		vec3 nw = world(nr), vw = world(V);
		vec3 base = hue(p.x + 0.5);
		float gleam = studio(nw, vw), brushed = 0.86 + 0.28 * noise(p * vec2(0.6, 2.6)).g;
		vec3 rim = base * brushed * (0.16 + 0.8 * gleam);
#if STYLE == 0
		rim = mix(rim, base * 0.05, smoothstep(0.74, 0.92, k) * step(0.9, view.n.z));
#elif STYLE == 1
		rim = mix(base, vec3(0.9), 0.6) * (0.25 + 0.9 * gleam);
#elif STYLE == 2
		rim = mix(vec3(0.012, 0.009, 0.014), vec3(0.9, 0.85, 0.72), step(0.42, k) * step(k, 0.99) * m) + 0.05 * gleam;
		rim = mix(rim, vec3(0.012), card);
#elif STYLE == 3
		rim = vec3(0.1, 0.1, 0.13) * (0.3 + 1.3 * gleam) + base * 0.12 * smoothstep(0.5, 1.0, k);
#elif STYLE == 4
		rim = mix(vec3(0.17, 0.09, 0.045), tints[0] * 0.24, 0.35) * brushed * (0.55 + 0.6 * gleam);
		rim = mix(rim, vec3(0.62, 0.5, 0.3), smoothstep(0.08, 0.0, abs(k - 0.62)) * 0.7 * m);
#endif
		if (trample > 0.01) {
			float d = noise(p * 0.55 + seed).b, rough = noise(p * 2.3).g;
			vec3 stone = mix(vec3(0.2, 0.16, 0.13), base * 0.4, 0.35) * (0.35 + 0.9 * rough) * (0.4 + gleam);
			stone *= smoothstep(0.06, 0.3, d) * 0.85 + 0.15;
			rim = mix(rim, stone, trample * 0.88);
			made.glow += vec3(1.0, 0.36, 0.08) * smoothstep(0.14, 0.0, d) * trample * body * 0.9;
		}
		if (token > 0.5) rim *= 0.75 + 0.5 * step(0.5, fract((p.x + p.y) * 14.0)) * step(0.35, k) * step(k, 0.8);
		rim *= 1.0 - 0.3 * tap * m;
		rim = mix(rim, rim * vec3(0.3, 0.85, 0.28), state_a.x * m * 0.75);
		float mist = state_c.x * m;
		rim = mix(rim, vec3(luma(rim)) * vec3(0.8, 0.9, 1.1), mist * 0.5);
		col = mix(col, rim, body);
		made.glow *= 1.0 - body * (trample > 0.01 ? 0.0 : 0.85);
		made.glow += (vec3(0.04, 0.6, 0.02) * state_a.x * 0.3 + vec3(1.0, 0.6, 0.15) * state_a.y * (0.5 + 0.35 * sin(card_time * 2.4 + seed * 48.0)) * 0.6 + vec3(1.0, 0.85, 0.55) * state_a.z * gleam * 0.12) * body * m;
		made.glow += halo_tint.rgb * halo_tint.a * body * (0.2 + 0.45 * smoothstep(0.8, 0.1, k));
		n = nr;
		made.rough = mix(made.rough, 0.34, body);
		made.metal = mix(made.metal, 0.35, body);
	}
	col *= 1.0 - 0.5 * (1.0 - body) * smoothstep(wide + 0.028, wide, ed) * mix(0.35, 1.0, m);
	// A watchful eye set into the upper rim.
	if (state_c.w * m > 0.01) {
		vec2 e = p - vec2(0.0, half_size.y - 0.03);
		float lid = 0.026 * (1.0 - smoothstep(0.96, 0.985, sin(card_time * 0.9 + seed * 30.0)) * 0.9);
		float almond = lid * (1.0 - pow(abs(e.x) / 0.068, 2.0)) - abs(e.y);
		float in_ = smoothstep(-0.002, 0.003, almond), rimmed = smoothstep(-0.013, -0.008, almond + 0.0);
		vec2 iris = e - vec2(0.02 * sin(card_time * 0.7 + seed * 9.0), 0.0);
		float pupil = length(iris);
		vec3 eye = mix(vec3(1.0, 0.82, 0.35) * 1.5, vec3(0.03, 0.015, 0.0), smoothstep(0.012, 0.009, pupil));
		col = mix(col, vec3(0.03, 0.02, 0.015), rimmed * state_c.w * m);
		made.glow = mix(made.glow, eye * 0.9, in_ * state_c.w * m);
	}
	// A glass bead of light follows the pointer.
	if (pointer.z > 0.004) {
		vec2 to = p - pointer.xy * half_size;
		made.glow += (0.05 + 0.1 * foil) * exp(-dot(to, to) * 9.0) * pointer.z * (0.4 + col) * (1.0 - inked * 0.6);
	}

	col *= 1.0 - fire.z * 0.92;
	made.glow = made.glow * (1.0 - fire.z) + (burn_color * 5.0 + vec3(1.2, 0.8, 0.4)) * pow(fire.y, 1.6);
	made.glow += flash.rgb * flash.a * flash.a * (0.9 + 1.5 * smoothstep(0.2, 0.0, ed));
	col = mix(col, flash.rgb, flash.a * 0.7);
	made.albedo = col;
	made.normal = normalize(n);
	return made;
}
