// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Entropy Lance: a spear of twisted void enters a colossal marble head, and the far side of it stops existing.
//@ focus 0.5 0.38 0.42
//@ exposure 1.0
//@ contrast 0.5
#define STEPS 210
#define STEPK 0.75
const vec3 HIT = vec3(-0.34, 0.52, 0.92), LD = normalize(vec3(0.66, -0.50, -0.56));
void scene() {
  S.ro = vec3(-0.4, -0.55, 7.2); S.ta = vec3(0.10, 0.02, 0.0); S.focal = 2.45; S.roll = -0.05; S.far = 60.0; S.keyDir = dirAz(-62.0, 40.0); S.keyCol = vec3(2.6, 2.3, 2.6); S.keySoft = 0.05; S.rimDir = dirAz(140.0, 15.0); S.rimCol = vec3(1.4, 0.7, 3.6);
  S.skyCol = vec3(0.06, 0.07, 0.19); S.groundCol = vec3(0.09, 0.04, 0.17); S.ao = 0.40; S.fogCol = vec3(0.02, 0.012, 0.06); S.lp[0] = HIT + vec3(-0.10, 0.12, 0.35); S.lc[0] = vec3(2.4, 0.6, 5.2); S.lr[0] = 0.35; S.lp[1] = vec3(0.45, 0.0, -0.05); S.lc[1] = vec3(1.6, 0.35, 4.6); S.lr[1] = 0.40;
}
vec3 sky(vec3 rd) { vec3 c = vec3(0.005, 0.005, 0.024) + nebula(rd, vec3(0.035, 0.02, 0.13), vec3(0.01, 0.04, 0.13), vec3(0.20, 0.10, 0.32), 61.0) * 0.45 + stars(rd, 0.8); float r = length(rd - normalize(vec3(-0.02, 0.10, -1.0))); return c + vec3(0.10, 0.12, 0.36) * exp(-r * 5.0); }
vec3 loc(vec3 p) { p.xz = rot(0.34) * p.xz; p.yz = rot(-0.10) * p.yz; p.xy = rot(0.08) * p.xy; return p; }
float eat(vec3 p) { float x = dot(p - vec3(0.25, 0.1, 0.0), normalize(vec3(0.95, -0.12, 0.10))); return 0.30 - x - 0.95 * (fbm(p * 2.1 + 2.0, 5) - 0.5); }
// 0 marble, 1 gold, 2 lance, 3 light, 4 crumbs, 5 far
float head(vec3 h) {
  float d = face(h); d = smin(d, limb(h, vec3(0, -0.7, -0.25), vec3(0, -2.1, -0.35), 0.52, 0.66), 0.2); vec3 q = vec3(abs(h.x), h.yz); d = smin(d, ellipsoid(q - vec3(0.88, -0.02, -0.12), vec3(0.10, 0.24, 0.17)), 0.06); d = smin(d, limb(q, vec3(0.13, 0.03, 0.87), vec3(0.50, 0.05, 0.74), 0.085, 0.070), 0.05);
  float r = ellipsoid(h - vec3(0, 0.42, -0.25), vec3(0.92, 0.80, 0.98)); r = smax(r, h.z * 0.7 + 0.5 * h.y - 0.93, 0.05); for (int i = 0; i < 9; i++) { float k = float(i) - 4.0, s = sin(k * 2.7); vec3 A = vec3(0.10 * k, 1.12 - 0.02 * k * k, 0.18); r = min(r, lock_(h, A, vec3(0.30 * k, 1.22 - 0.05 * k * k, 0.80 - 0.05 * k * k), vec3(0.265 * k + 0.06 * s, 0.50 - 0.075 * abs(k) + 0.05 * s, 0.92 - 0.055 * k * k), 0.20, k)); } for (int i = 0; i < 5; i++) { float k = float(i); r = min(r, lock_(q, vec3(0.70, 0.70 - 0.10 * k, 0.05 - 0.18 * k), vec3(1.12, 0.35 - 0.14 * k, 0.05 - 0.18 * k), vec3(0.90 + 0.05 * sin(k * 3.0), -0.55 - 0.14 * k, -0.10 - 0.16 * k), 0.21, k + 4.0)); } return min(d, r);
}
vec4 map(vec3 p) {
  vec4 r = O(1e3, 0.0); vec3 g0 = loc(p); float bd = length(g0 - vec3(0.15, -0.2, 0.0)) - 2.25; if (bd > 0.35) r = O(bd, 0.0); else {
    vec3 h = g0 / 1.12; float d = head(h) * 1.12, e = eat(g0); d = max(d, -(d + 0.13)); r = O(max(d, -e * 0.5), 0.0);
    // laurel of beaten gold
    vec3 w = h - vec3(0, 0.60, -0.10); w.yz = rot(-0.16) * w.yz; float lf = 1e3; float an = atan(w.x, w.z), id = round(an / 0.27); for (int j = -1; j <= 1; j++) for (int s = 0; s < 2; s++) { float a = (id + float(j)) * 0.27; if (abs(a) > 2.7) continue; vec3 c = vec3(sin(a) * 1.10, (s == 0 ? 0.05 : -0.04), cos(a) * 1.18); float sg = a >= 0.0 ? -1.0 : 1.0; vec3 dr = normalize(vec3(cos(a) * sg, (s == 0 ? 0.85 : -0.50), -sin(a) * sg)); vec3 q = toLocal(w, c, dr, normalize(vec3(sin(a), 0.1, cos(a)))); float t = sat(q.z / 0.40); lf = min(lf, max(abs(q.x) - 0.085 * sin(PI * pow(t, 0.8)) - 0.002, max(abs(q.y - 0.05 * t + 0.9 * q.x * q.x) - 0.014, max(-q.z, q.z - 0.40))) * 0.6); } lf = min(lf, length(vec2(length(w.xz / vec2(1.08, 1.16)) - 1.0, w.y)) - 0.030); r = U(r, O(max(lf * 1.12, -e * 0.5), 1.0));
    // crumbs
    float c = 0.15; vec3 g = floor(g0 / c), o = (g + 0.5) * c, hh = hash33(g + 0.5); float E = eat(o); if (E < 0.10 && E > -1.5) { vec3 src = o - vec3(0.35, 0.10, 0.0) * sat(-E * 0.9); float inb = ellipsoid(src / 1.12 - vec3(0, 0.05, -0.05), vec3(1.02, 1.25, 1.15)); float fd = sat(1.0 + E * 0.72); if (abs(inb) < 0.20 && hh.x < 0.62 * fd) r = U(r, O(gem(g0 - o - (hh - 0.5) * 0.04, vec3(c * 0.46) * vec3(0.5 + 0.5 * hh.y, 0.5 + 0.5 * hh.z, 0.6) * (0.35 + 0.65 * fd), 1.0 + floor(hh.z * 6.0)) * 0.9, 4.0)); r.x = min(r.x, c * 0.42); }
  }
  // the lance
  vec3 q = toLocal(p, HIT, LD, vec3(0, 1, 0)); float bl = max(length(q.xy) - 0.42, abs(q.z) - 5.0); if (bl > 0.2) r.x = min(r.x, bl); else {
    vec3 t = q; t.xy = rot(q.z * 2.6) * t.xy; float w = q.z > -0.9 ? 0.17 * (1.0 - (q.z + 0.9) / 1.75) : 0.115 + 0.055 * exp(-sq((q.z + 0.9) * 2.6)); w = max(w, 0.003); float d = (abs(t.x) * 1.7 + abs(t.y) - w * 1.25) * 0.42; d = max(d, q.z - 0.85); r = U(r, O(d, 2.0)); float hx = 1e3; for (int i = 0; i < 2; i++) { float an = q.z * 4.2 + PI * float(i); hx = min(hx, length(q.xy - 0.25 * (1.0 - 0.8 * smoothstep(-1.4, -0.1, q.z)) * vec2(cos(an), sin(an))) - 0.020); } r = U(r, O(max(hx * 0.6, q.z + 0.05), 3.0)); }
  for (int i = 0; i < 6; i++) { float f = float(i); vec3 h = hash33(vec3(f, 12, 3) + 0.5), o = vec3((h.x - 0.5) * 14.0, -3.0 + 6.5 * h.y, -7.0 - 6.0 * h.z), e = p - o; e.xy = rot(f) * e.xy; r = U(r, O(gem(e, vec3(0.25, 0.9, 0.25) * (0.5 + h.z), f), 5.0)); } return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.007 * fbm(p * 7.0, 5); return 0.008 * fbm(p * 9.0, 4); }
Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 g = loc(p); float e = eat(g); vec3 ed = mix(vec3(0.40, 0.06, 1.0), vec3(1.0, 0.6, 1.4), smoothstep(0.02, 0.0, e)) * 2.0 * smoothstep(0.035, 0.0, e);
  if (id == 0.0) { float v = smoothstep(0.030, 0.0, abs(fbm(warp(g, 1.6, 0.35) * 1.7, 5) - 0.5)); Mat m = mat(mix(vec3(0.50, 0.48, 0.50), vec3(0.17, 0.16, 0.25), v * 0.75), 0.42); m.sss = 0.25; m.wear = 0.5; m.col = mix(m.col, vec3(0.03, 0.02, 0.07), smoothstep(0.40, 0.0, e) * 0.9); m.emi = ed; return m; } if (id == 1.0) { Mat m = mGold(p); m.emi = ed; return m; } if (id == 2.0) { Mat m = mat(vec3(0.045, 0.028, 0.10), 0.12); m.metal = 0.75; m.wear = 1.0; return m; } if (id == 3.0) return mNeon(vec3(0.55, 0.18, 1.0), 3.0);
  if (id == 4.0) { Mat m = mat(mix(vec3(0.30, 0.28, 0.34), vec3(0.05, 0.035, 0.12), sat(-e * 1.3)), 0.6); m.wear = 0.6; m.emi = vec3(0.32, 0.07, 0.9) * 0.35 * sat(-e * 1.5); return m; } return mCrystal(vec3(0.02, 0.012, 0.06), vec3(0.16, 0.12, 0.36));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) { col += haloLine(ro, rd, t, HIT - LD * 5.0, HIT - LD * 0.1, 0.13, vec3(0.22, 0.05, 0.62)); col += halo(ro, rd, t, HIT + vec3(-0.06, 0.06, 0.1), 0.16, vec3(0.8, 0.4, 1.6)); embers(uv, 9.0, 6.0, 0.0034, vec2(1.0, 0.15), vec3(1.0, 0.35, 2.4), 3.0, col, z); }
