// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Verdant Surge: a small cub roars, and the great green beast of the forest roars with it.
//@ focus 0.5 0.34 0.42
//@ focus 0.5 0.70 0.20
//@ exposure 0.95
//@ contrast 0.55
#define STEPS 190
#define STEPK 0.8

const vec3 GH = vec3(0.0, 3.35, -2.6);
void scene() {
  S.ro = vec3(0.0, 0.75, 6.8); S.ta = vec3(0.0, 1.95, 0.0); S.focal = 2.35; S.far = 50.0;
  S.keyDir = normalize(vec3(-0.35, 0.75, 0.55)); S.keyCol = vec3(0.75, 1.1, 0.55); S.keySoft = 0.12; S.rimDir = normalize(vec3(0.15, 0.55, -0.85)); S.rimCol = vec3(2.2, 6.0, 1.2);
  S.skyCol = vec3(0.035, 0.11, 0.07); S.groundCol = vec3(0.03, 0.09, 0.02); S.ao = 0.22; S.fogCol = vec3(0.008, 0.045, 0.032); S.fog = 0.050; S.lp[0] = vec3(0, 1.0, -1.1); S.lc[0] = vec3(2.0, 5.5, 0.9); S.lr[0] = 0.7;
}
vec3 sky(vec3 rd) {
  vec2 e = rd.xy / -rd.z - vec2(0.0, 0.26); float l = length(e), a = atan(e.y, e.x); vec3 c = mix(vec3(0.035, 0.17, 0.05), vec3(0.003, 0.022, 0.020), smoothstep(0.0, 0.5, l)); float s = noise2(vec2(a * 7.0 + 30.0, 1.0)) * 0.6 + noise2(vec2(a * 19.0 + 90.0, 4.0)) * 0.4; return c + vec3(0.16, 0.44, 0.07) * smoothstep(0.42, 0.74, s) * exp(-l * 2.4);
}
float cub(vec3 p) {  // facing the viewer, head thrown back
  float d = ellipsoid(p - vec3(0, 0.42, -0.22), vec3(0.24, 0.24, 0.42)); d = smin(d, ellipsoid(p - vec3(0, 0.45, 0.12), vec3(0.23, 0.25, 0.22)), 0.12); vec3 a = vec3(abs(p.x), p.yz); d = smin(d, limb(a, vec3(0.13, 0.40, 0.16), vec3(0.17, 0.07, 0.26), 0.105, 0.072), 0.06); d = smin(d, ellipsoid(a - vec3(0.17, 0.055, 0.31), vec3(0.085, 0.055, 0.105)), 0.03); d = min(d, limb(a, vec3(0.20, 0.30, -0.45), vec3(0.23, 0.06, -0.32), 0.13, 0.075));
  vec3 h = p - vec3(0, 0.72, 0.24); h.yz = rot(-0.42) * h.yz; h /= 0.20; a = vec3(abs(h.x), h.yz); float f = ellipsoid(h, vec3(1.05, 0.92, 0.95)); f = smin(f, ellipsoid(h - vec3(0, -0.16, 0.95), vec3(0.42, 0.28, 0.52)), 0.25); f = smin(f, ellipsoid(h - vec3(0, -0.78, 0.60), vec3(0.32, 0.15, 0.50)), 0.12); f = smax(f, -ellipsoid(h - vec3(0, -0.50, 1.0), vec3(0.27, 0.20, 0.55)), 0.05); vec3 e = a - vec3(0.82, 0.74, -0.1); f = smin(f, smax(ellipsoid(e, vec3(0.38, 0.40, 0.18)), -ellipsoid(e - vec3(0, 0, 0.18), vec3(0.25, 0.27, 0.13)), 0.05), 0.1); return smin(d, f * 0.20, 0.06) - 0.022 * (strands(p, vec3(p.x, -0.8, -0.4), 34.0) - 0.5);
}
// 0 ground, 1 fur, 2 thorn, 3 eye, 4 trees, 5 ferns, 6 stones, 7 leaves
vec4 map(vec3 p) {
  float g = p.y - 0.42 * smoothstep(2.0, 0.6, length((p.xz - vec2(0, 0.2)) * vec2(0.8, 1.0))) - 0.14 * fbm2(p.xz * 1.4, 4) + 0.06; vec4 r = O(g * 0.75, 0.0); vec3 q = p - vec3(0, 0.44, 0.35); q /= 1.12;
  float bd = length(q - vec3(0, 0.45, 0)) - 0.85; if (bd > 0.2) r = U(r, O(bd * 1.1, 1.0)); else { r = U(r, O(cub(q) * 0.95, 1.0)); vec3 h = q - vec3(0, 0.72, 0.24); h.yz = rot(-0.42) * h.yz; h /= 0.20; vec3 a = vec3(abs(h.x), h.yz); r = U(r, O(ellipsoid(a - vec3(0.40, 0.14, 0.86), vec3(0.17, 0.12, 0.12)) * 0.22, 3.0)); r = U(r, O(ellipsoid(h - vec3(0, -0.02, 1.44), vec3(0.17, 0.11, 0.10)) * 0.22, 8.0)); float d = 1e3; for (int i = 0; i < 9; i++) { float k = float(i), c = mod(k, 3.0) - 1.0, ro = floor(k / 3.0); vec3 o = vec3(0.13 * c, 0.60 - 0.03 * abs(c), 0.02 - 0.22 * ro), dr = normalize(vec3(0.6 * c, 1.0, -0.4)); d = min(d, horn(q, o, o + dr * 0.18, o + dr * 0.24 + vec3(0, 0.05, -0.10), 0.036, 4.0)); } r = U(r, O(d, 2.0)); }
  for (int i = 0; i < 6; i++) { float k = float(i), s = i % 2 == 0 ? -1.0 : 1.0; r = U(r, O(rock(p - vec3(s * (0.95 + 0.42 * k * 0.5), 0.02, 0.9 - 0.35 * k), vec3(0.34, 0.26, 0.30), k + 1.0), 6.0)); }
  for (int i = 0; i < 2; i++) { vec3 o = i == 0 ? vec3(-1.55, 0.0, 2.0) : vec3(1.60, 0.0, 1.9); vec3 e = p - o; if (length(e - vec3(0, 0.35, 0)) < 1.15) { float id; vec2 k = polar(rot(0.4 * float(i)) * e.xz, 9.0, id); float L = 0.75 + 0.3 * hash1(id + 5.0 * float(i)); r = U(r, vec4(frond(vec3(k.x, e.y, k.y), vec3(0.03, 0, 0), vec3(0.36 * L, 0.95 * L, 0), vec3(1.0 * L, 0.5 * L, 0), 0.16, 22.0).x, 5, 5, 0)); } else r.x = min(r.x, length(e - vec3(0, 0.35, 0)) - 0.9); }
  { vec3 w = warp(p, 0.8, 0.14); float d = 1e3; for (int i = 0; i < 2; i++) { float k = float(i); d = min(d, length(vec2(abs(w.x) - 2.35 - 0.5 * k, w.z + 1.4 + 2.6 * k)) - 0.36 - 0.5 * exp(-p.y * 1.6)); } r = U(r, O(d * 0.75, 4.0)); }
  return r;
}
// the spirit: a horned bear, drawn as light. Head space, radius 1.
float jaw(vec3 h) { vec3 a = vec3(abs(h.x), h.yz); float f = limb(a, vec3(0.62, -0.25, 0.1), vec3(0.18, -1.12, 0.95), 0.20, 0.17); f = smin(f, limb(a, vec3(0.18, -1.12, 0.95), vec3(0, -1.14, 1.05), 0.17, 0.17), 0.1); return min(f, limb(a, vec3(0.21, -1.02, 1.10), vec3(0.23, -0.72, 1.18), 0.055, 0.008)); }
float beast(vec3 h) {
  vec3 a = vec3(abs(h.x), h.yz); float f = ellipsoid(h - vec3(0, 0.10, 0), vec3(1.02, 0.88, 0.95)); f = smin(f, ellipsoid(a - vec3(0.66, -0.28, 0.15), vec3(0.45, 0.48, 0.48)), 0.25); f = smin(f, ellipsoid(h - vec3(0, -0.12, 0.95), vec3(0.46, 0.30, 0.66)), 0.22); f = smin(f, limb(a, vec3(0.12, 0.26, 1.02), vec3(0.88, 0.70, 0.50), 0.17, 0.12), 0.12); f = smax(f, -ellipsoid(a - vec3(0.42, 0.14, 0.98), vec3(0.24, 0.13, 0.25)), 0.08); f = min(f, limb(a, vec3(0.24, -0.26, 1.28), vec3(0.24, -0.66, 1.30), 0.085, 0.012));
  f = smin(f, jaw(h), 0.05); vec3 e = a - vec3(0.86, 0.80, -0.1); f = smin(f, smax(ellipsoid(e, vec3(0.32, 0.38, 0.18)), -ellipsoid(e - vec3(0, 0, 0.18), vec3(0.21, 0.26, 0.13)), 0.05), 0.1); f = smin(f, ellipsoid(h - vec3(0, -1.35, -1.0), vec3(1.7, 1.25, 0.8)), 0.4);
  f -= 0.20 * (strands(h, vec3(h.x * 0.9, -0.8, -0.35), 5.5) - 0.5) * smoothstep(0.5, 1.4, length(h - vec3(0, -0.1, 1.2)));
  f = min(f, horn(a, vec3(0.42, 0.72, 0.15), vec3(1.45, 1.15, 0.0), vec3(1.05, 2.05, 0.55), 0.22, 9.0)); return f;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.06 * fbm(p * 7.0, 5); if (id == 1.0) return 0.012 * strands(p, vec3(p.x, -0.8, -0.4), 60.0); if (id == 4.0) return 0.06 * ridged(p * vec3(4, 1.2, 4), 5); if (id == 6.0) return 0.03 * fbm(p * 7.0, 4); return 0.0; }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = mat(mix(vec3(0.045, 0.040, 0.022), vec3(0.055, 0.12, 0.030), fbm(p * 3.0, 4)), 0.95); m.sheen = 0.5; return m; } if (id == 1.0) { Mat m = mFur(p, vec3(0.20, 0.10, 0.035), vec3(0.42, 0.22, 0.075)); return m; } if (id == 2.0) { Mat m = mat(vec3(0.40, 0.38, 0.17), 0.5); m.sss = 0.6; return m; } if (id == 3.0) return mNeon(vec3(0.60, 1.0, 0.25), 3.0); if (id == 8.0) return mat(vec3(0.03), 0.2);
  if (id == 4.0) return coat(mBark(p, vec3(0.06, 0.055, 0.04)), p, n, vec3(0.05, 0.12, 0.03), 0.4); if (id == 5.0) { Mat m = mLeaf(p, vec3(0.015, 0.07, 0.025), vec3(0.06, 0.18, 0.04)); m.bump = 0.0; return m; } return coat(mStone(p, vec3(0.13, 0.15, 0.13), 2.5), p, n, vec3(0.06, 0.15, 0.03), 0.4);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  const float s = 1.28; vec3 o = (ro - GH) / s; float yaw = 0.0; float T = max(0.0, length(ro - GH) - 4.2) / s, e = 1e3, m = 1e3; bool hit = false; vec3 gl = vec3(0.10, 0.42, 0.06);
  for (int i = 0; i < 90; i++) { float d = beast(o + rd * T); m = min(m, d); if (d < 0.004) { hit = true; break; } T += d * 0.65; if (T * s > t || T > 12.0) break; }
  float fade = smoothstep(-0.36, 0.12, uv.y); if (hit) { vec3 p = o + rd * T; vec2 h = vec2(0.012, 0); vec3 n = normalize(vec3(beast(p + h.xyy) - beast(p - h.xyy), beast(p + h.yxy) - beast(p - h.yxy), beast(p + h.yyx) - beast(p - h.yyx))); float f = 1.0 - sat(dot(n, -rd)); float up = sat(n.y * 0.5 + 0.5); vec2 dk = p.xy - vec2(0.0, -0.66); float mo = smoothstep(1.15, 0.85, length(dk / vec2(0.27, 0.36))) * step(p.z, 1.12); f *= 1.0 - 0.9 * mo; float no = smoothstep(1.2, 0.7, length((p.xy - vec2(0.0, 0.02)) / vec2(0.21, 0.13))) * step(0.9, p.z); f *= 1.0 - no; float fl = ridged(p * vec3(2.2, 1.2, 2.2) + 3.0, 4); vec3 c = vec3(0.012, 0.085, 0.030) + vec3(0.09, 0.42, 0.06) * pow(f, 1.6) * 1.2 + vec3(0.75, 1.9, 0.30) * pow(f, 4.5) + vec3(0.03, 0.16, 0.03) * up + vec3(0.14, 0.46, 0.06) * smoothstep(0.55, 0.9, fl) * 0.7 + vec3(0.05, 0.22, 0.03) * sat(-n.y); col = mix(col, c, 0.92 * fade); z = min(z, T * s); }
  else col += gl * exp(-m * 7.0) * fade * 0.9;
  for (int i = 0; i < 2; i++) { vec3 c = GH + s * vec3((i == 0 ? -1.0 : 1.0) * 0.41, 0.17, 0.92); col += halo(ro, rd, t, c, 0.12, vec3(1.7, 3.2, 0.6)); }
  col += halo(ro, rd, t, GH + s * vec3(0, -0.70, 0.5), 0.30, vec3(0.10, 0.34, 0.04)); col += halo(ro, rd, t, vec3(0, 0.7, -0.8), 0.7, vec3(0.10, 0.36, 0.05));
  flakes(uv, 5.0, 2.6, 0.026, 1, vec3(0.62, 0.90, 0.16), vec3(0.20, 0.46, 0.06), 2.8, col, z); embers(uv, 9.0, 4.0, 0.0050, vec2(0.05, 1.0), vec3(0.8, 1.9, 0.35), 2.8, col, z);
}
