// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Umbral Refractor: a shade bends one clean beam through a black gem and keeps the warmth for itself.
//@ focus 0.5 0.38 0.40
//@ exposure 1.0
//@ contrast 0.5
#define STEPS 190
#define STEPK 0.78
const vec3 GEM0 = vec3(0.02, 1.22, 0.62);
void scene() {
  S.ro = vec3(-0.12, 1.02, 3.9); S.ta = vec3(0.0, 1.38, 0.0); S.focal = 2.55; S.far = 60.0; S.keyDir = dirAz(-75.0, 38.0); S.keyCol = vec3(1.0, 1.2, 2.0); S.rimDir = dirAz(140.0, 30.0); S.rimCol = vec3(3.6, 0.5, 1.9);
  S.skyCol = vec3(0.05, 0.05, 0.15); S.groundCol = vec3(0.11, 0.02, 0.06); S.ao = 0.15; S.fogCol = vec3(0.02, 0.01, 0.05); S.lp[0] = GEM0 + vec3(-0.18, 0.05, 0.12); S.lc[0] = vec3(2.8, 3.2, 4.0); S.lr[0] = 0.22; S.lp[1] = GEM0 + vec3(0.25, 0.0, 0.10); S.lc[1] = vec3(5.5, 0.8, 1.6); S.lr[1] = 0.26;
}
vec3 sky(vec3 rd) { vec3 c = vec3(0.007, 0.005, 0.022) + nebula(rd, vec3(0.05, 0.02, 0.14), vec3(0.09, 0.015, 0.07), vec3(0.14, 0.09, 0.32), 31.0) * 0.5 + stars(rd, 0.6);
  // a cracked rose window of dark glass behind the head
  vec3 d = normalize(vec3(0.0, 1.95, -3.0) - S.ro), q = toLocal(rd, vec3(0), d, vec3(0, 1, 0)); float r = length(q.xy), id; if (q.z < 0.0) return c; vec2 k = polar(q.xy, 12.0, id); float ln = min(min(abs(r - 0.245), abs(r - 0.135)), min(abs(r - 0.06), abs(abs(k.y) - 0.0) + step(r, 0.06) + step(0.245, r))); ln = min(ln, abs(length(k - vec2(0.19, 0)) - 0.034)); float h = hash1(id + 20.0 + floor(r * 9.0) * 13.0); vec3 g = mix(vec3(0.20, 0.03, 0.22), vec3(0.05, 0.07, 0.34), h) * (0.35 + 0.8 * h); c = mix(c, g * (0.6 + 0.8 * fbm(vec3(q.xy * 30.0, 2.0), 4)), step(r, 0.245)); c = mix(c, vec3(0.006, 0.004, 0.014), smoothstep(0.0055, 0.0035, ln) * step(r, 0.25)); c += vec3(0.40, 0.10, 0.42) * exp(-abs(r - 0.25) * 60.0) * 0.5; return c; }
// 0 cloak, 1 collar lining, 2 void, 3 eyes, 4 claw, 5 gem, 6 silver
vec4 map(vec3 p) {
  float bd = box(p - vec3(0, 1.0, 0.1), vec3(0.95, 1.35, 0.95), 0.0); if (bd > 0.3) return O(bd, 0.0); vec3 m = vec3(abs(p.x), p.yz), H = vec3(0.0, 1.74, 0.05), h = toLocal(p, H, vec3(0.0, -0.16, 1), vec3(0, 1, 0)) / 0.13; vec4 r; float d;
  d = robe(p, vec3(0, 1.58, -0.02), vec3(0, -0.2, 0), 0.15, 0.62, 1.1, 0.0, 4.0); d = smin(d, limb(m, vec3(0.06, 1.44, -0.02), vec3(0.27, 1.40, -0.02), 0.13, 0.115), 0.10); r = O(d, 0.0); d = hood(h * vec3(1.0, 0.90, 0.95)) * 0.13; r = SU(r, O(d, 0.0), 0.03); r = U(r, O(ellipsoid(h - vec3(0, -0.05, -0.02), vec3(0.86, 1.05, 0.90)) * 0.13, 2.0));
  { vec3 e = vec3(abs(h.x), h.yz) - vec3(0.34, 0.06, 0.86); e.xy = rot(-0.35) * e.xy; r = U(r, O(ellipsoid(e, vec3(0.20, 0.050, 0.08)) * 0.13, 3.0)); }
  // tall collar of glass blades
  for (int i = 0; i < 6; i++) { float k = float(i), an = 0.55 + 0.42 * k; vec3 a = vec3(sin(an) * 0.17, 1.46, -cos(an) * -0.12 - 0.04), t = vec3(sin(an) * 0.52, 2.16 - 0.10 * k, cos(an) * 0.22 - 0.16); vec3 q = toLocal(m, a, t - a, vec3(-sin(an), 0.3, -cos(an))); float L = length(t - a), s = q.z / L; r = U(r, O(max(max(abs(q.x) - 0.085 * min(1.0, (1.0 - s) * 1.7), abs(q.y) - 0.012), max(-q.z, q.z - L)) * 0.7, 1.0)); }
  r = U(r, O(torus(p - vec3(0, 1.505, 0.01), 0.175, 0.020), 6.0)); r = U(r, O(octa((p - vec3(0, 1.47, 0.19)) * vec3(1.4, 1, 1), 0.055) * 0.7, 5.0));
  // sleeves and claws around the gem: one above, one below
  for (int s = 0; s < 2; s++) { float x = s == 0 ? -1.0 : 1.0; vec3 sh = vec3(x * 0.30, 1.40, 0.0), el = vec3(x * 0.56, 1.10, 0.18), ha = s == 0 ? vec3(-0.27, 1.03, 0.60) : vec3(0.27, 1.42, 0.58); d = limb(p, sh, el, 0.115, 0.12); d = smin(d, robe(p, el - (ha - el) * 0.12, mix(el, ha, 0.80), 0.11, 0.17, 0.9, 0.0, 2.0 + x), 0.05); r = SU(r, O(d, 0.0), 0.03);
    vec3 T = normalize(GEM0 - ha), sd = normalize(cross(T, vec3(0, 0, 1))); d = limb(p, mix(el, ha, 0.65), ha, 0.034, 0.030); d = smin(d, ellipsoid(toLocal(p, ha + T * 0.02, T, sd), vec3(0.026, 0.050, 0.050)), 0.02); for (int i = 0; i < 4; i++) { float k = float(i) - 1.5; vec3 a = ha + T * 0.045 + sd * k * 0.026, b = a + T * 0.070 + sd * k * 0.045 + vec3(0, 0, 0.045), c = a + T * 0.150 + sd * k * 0.040 + vec3(0, 0, 0.02 + 0.03 * abs(k)); d = smin(d, tube(p, a, b, c, 0.0135, 0.0035), 0.008); } d = smin(d, tube(p, ha - sd * 0.0 + vec3(0, 0, -0.02), ha + T * 0.07 + vec3(0, 0, -0.08), ha + T * 0.14 + vec3(0, 0, -0.07), 0.014, 0.004), 0.01); r = U(r, O(d, 4.0)); }
  vec3 g = p - GEM0; g.xz = rot(0.5) * g.xz; g.xy = rot(0.2) * g.xy; float o = octa(g * vec3(1.0, 0.72, 1.0), 0.165); o = max(o, box(g, vec3(0.105, 0.17, 0.105), 0.0)); r = U(r, O(o * 0.9, 5.0)); return r;
}
float detail(vec3 p, float id, vec3 n) { return id == 5.0 ? 0.004 * voronoi(p * 16.0).z : 0.007 * fbm(p * 13.0, 4); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = mCloth(p, vec3(0.040, 0.026, 0.085)); m.sheen = 1.0; float s = smoothstep(0.75, 0.0, p.y); m.col *= 1.0 - 0.6 * s; return m; } if (id == 1.0) return mCrystal(vec3(0.06, 0.012, 0.10), vec3(0.42, 0.12, 0.46)); if (id == 2.0) { Mat m = mat(vec3(0.001), 1.0); m.bump = 0.0; m.ink = 0.0; return m; } if (id == 3.0) return mNeon(vec3(1.0, 0.30, 0.55), 4.0); if (id == 4.0) { Mat m = mat(vec3(0.045, 0.035, 0.075), 0.35); m.sss = 0.2; return m; } if (id == 5.0) { Mat m = mCrystal(vec3(0.05, 0.02, 0.10), vec3(0.75, 0.55, 1.0)); m.wear = 1.0; return m; } return mSteel(p, vec3(0.6, 0.6, 0.72));
}
vec2 toUv(vec3 p) { vec3 fw = normalize(S.ta - S.ro), rt = normalize(cross(fw, vec3(sin(S.roll), cos(S.roll), 0))), up = cross(rt, fw); p -= S.ro; return vec2(dot(p, rt), dot(p, up)) / dot(p, fw) * S.focal; }
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  vec2 g = toUv(GEM0), a = vec2(-0.90, 0.62), d = normalize(g - a); vec2 e = uv - g; float x = dot(e, d), y = dot(e, vec2(-d.y, d.x)); float in1 = smoothstep(0.02, -0.05, x), w = abs(y); col += vec3(0.80, 0.92, 1.25) * in1 * (2.6 * smoothstep(0.013, 0.004, w) + 0.30 * exp(-w * 26.0));
  // the fan: five hot bands that spread away from the gem
  float an = atan(e.y, e.x) + 0.10, r = length(e), o = smoothstep(0.07, 0.16, r), b = (an + 0.34) / 0.68; if (b > -0.2 && b < 1.2 && e.x > 0.0) { float n = floor(b * 5.0), f = abs(fract(b * 5.0) - 0.5); vec3 c = n < 0.5 ? vec3(0.42, 0.10, 1.0) : n < 1.5 ? vec3(0.80, 0.10, 0.95) : n < 2.5 ? vec3(1.0, 0.09, 0.45) : n < 3.5 ? vec3(1.0, 0.20, 0.12) : vec3(1.0, 0.52, 0.14); float in2 = step(0.0, b) * step(b, 1.0); col += c * o * (in2 * smoothstep(0.46, 0.34, f) * 1.05 * exp(-r * 0.55) * (0.72 + 0.5 * noise2(vec2(an * 60.0, 1.0))) + 0.15 * exp(-abs(b - 0.5) * 2.0)); }
  col += halo(ro, rd, t, GEM0, 0.10, vec3(0.9, 0.65, 1.2)); embers(uv, 7.0, 4.0, 0.0030, vec2(1.0, 0.1), vec3(2.0, 0.4, 0.9), 2.2, col, z);
}
