// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Holo Courier: a messenger made of light rising between towers, ninety floors above the traffic.
//@ focus 0.5 0.38 0.40
//@ exposure 1.0
//@ contrast 0.45
#define STEPS 200
#define STEPK 0.8
const vec3 UPW = normalize(vec3(0.10, 0.62, 0.95));
vec3 loc(vec3 p) { p -= vec3(-0.05, -0.12, 0); p.xy = rot(0.16) * p.xy; p.yz = rot(-0.52) * p.yz; p.xz = rot(0.18) * p.xz; float b = floor(p.y * 16.0); p.x += step(0.86, hash1(b + 40.0)) * 0.05 * (hash1(b + 9.0) - 0.5) * 2.0; return p + vec3(0, 1.28, 0); }
vec3 unloc(vec3 q) { q -= vec3(0, 1.28, 0); q.xz = rot(-0.18) * q.xz; q.yz = rot(0.52) * q.yz; q.xy = rot(-0.16) * q.xy; return q + vec3(-0.05, -0.12, 0); }
void scene() {
  S.ro = vec3(0, 0, 4.7); S.ta = vec3(0, 0, 0); S.focal = 2.65; S.roll = 0.12; S.far = 70.0; S.keyDir = dirAz(-60.0, 50.0); S.keyCol = vec3(0.5, 0.9, 1.6); S.rimDir = dirAz(150.0, -30.0); S.rimCol = vec3(1.8, 0.35, 1.3);
  S.skyCol = vec3(0.02, 0.05, 0.10); S.groundCol = vec3(0.10, 0.03, 0.12); S.ao = 0.4; S.fogCol = vec3(0.20, 0.030, 0.17); S.fog = 0.030; S.lp[0] = vec3(0, 0.3, 0.4); S.lc[0] = vec3(0.1, 0.8, 1.1); S.lr[0] = 1.0; S.lp[1] = unloc(vec3(0.22, 1.98, 0.42)); S.lc[1] = vec3(4.0, 2.2, 0.6); S.lr[1] = 0.4;
}
vec3 sky(vec3 rd) { return mix(vec3(0.22, 0.035, 0.20), vec3(0.02, 0.02, 0.09), smoothstep(-0.1, 0.45, rd.y)); }
Fig pose() {
  Fig f = figStand(); f.chest = vec3(0, 1.31, 0.03); f.head = vec3(0.01, 1.68, 0.06); f.face = normalize(vec3(0.12, 0.55, 1.0)); f.shL = vec3(0.19, 1.47, 0.03); f.elL = vec3(0.30, 1.72, 0.12); f.haL = vec3(0.32, 1.99, 0.18); f.shR = vec3(-0.20, 1.41, 0.0); f.elR = vec3(-0.36, 1.18, -0.08); f.haR = vec3(-0.42, 0.93, -0.12);
  f.knL = vec3(0.12, 0.56, 0.20); f.ftL = vec3(0.14, 0.22, -0.10); f.knR = vec3(-0.10, 0.50, -0.02); f.ftR = vec3(-0.12, 0.06, -0.16); f.w = 0.88; return f;
}
// 1 light body, 2 visor, 3 parcel, 4 parcel bands, 5 tower, 6 street, 7 coat, 8 fragments
vec4 map(vec3 p) {
  vec3 c = toLocal(p, vec3(0, 0, 0), UPW, vec3(0, 1, 0)); vec4 r = O(c.z + 34.0, 6.0);
  for (int i = 0; i < 8; i++) { float f = float(i); vec2 o = i == 0 ? vec2(-4.1, 2.8) : i == 1 ? vec2(4.2, 3.2) : i == 2 ? vec2(-4.4, -2.0) : i == 3 ? vec2(4.0, -2.3) : i == 4 ? vec2(-0.4, 6.8) : i == 5 ? vec2(-3.2, -6.4) : i == 6 ? vec2(3.5, 8.4) : vec2(3.2, -7.2); float H = -1.0 - 9.0 * hash1(f + 3.0); vec3 q = vec3(c.xy - o, c.z); float d = box(q - vec3(0, 0, H - 20.0), vec3(1.55 + 0.5 * hash1(f), 1.45, 20.0), 0.05); d = min(d, box(q - vec3(0, 0, H - 21.6), vec3(1.85 + 0.5 * hash1(f), 1.75, 20.0), 0.05)); d = min(d, box(q - vec3(0.5, 0.2, H + 0.5), vec3(0.6, 0.7, 0.6), 0.03)); r = U(r, O(d, 5.0)); }
  vec3 q = loc(p); float bd = box(q - vec3(0, 1.0, 0.0), vec3(0.95, 1.45, 0.75), 0.0); if (bd > 0.3) return U(r, O(bd, 1.0)); Fig f = pose(); float cutY = 0.52 + 0.22 * hash2(floor(q.xz * 18.0)); float b = figBody(q, f); vec3 h = toLocal(q, f.head, f.face, vec3(0, 1, 0)) / 0.12; b = min(b, face(h) * 0.12);
  float d = ellipsoid(h - vec3(0, 0.32, -0.12), vec3(1.02, 1.0, 1.12)); d = smax(d, h.z * 0.8 - 0.55 + 0.4 * h.y - 0.4, 0.05); d = smin(d, lock_(h, vec3(0, 0.6, -0.7), vec3(0.3, 0.3, -1.8), vec3(0.8, -1.8, -2.0), 0.4, 1.0), 0.1); b = min(b, d * 0.12);
  b = min(b, ellipsoid(h - vec3(1.0, 0.0, 0.0), vec3(0.22, 0.40, 0.40)) * 0.12); { vec3 e = vec3(abs(h.x), h.yz); for (int i = 0; i < 4; i++) { float k = float(i); vec3 a = vec3(0.95, 0.30 - 0.12 * k, -0.05), z = a + vec3(1.15 - 0.22 * k, 1.25 - 0.42 * k, -0.85); vec3 g = toLocal(e, a, z - a, vec3(1, 0, 0.4)); float L = length(z - a), t = sat(g.z / L); b = min(b, max(max(abs(g.x) - 0.26 * sqrt(max(0.0, t * (1.0 - t))) * 2.0 - 0.02, abs(g.y) - 0.035), abs(g.z - L * 0.5) - L * 0.5) * 0.12 * 0.8); } }
  r = U(r, O(max(b, cutY - q.y), 1.0)); r = U(r, O(max(ellipsoid(h - vec3(0, 0.08, 0.10), vec3(0.96, 1.0, 1.06)), max(abs(h.y - 0.08) - 0.16, 0.3 - h.z)) * 0.12, 2.0));
  float co = limb(q, f.chest, vec3(0, 1.02, 0), 0.150, 0.118); co = smin(co, limb(q, f.shL, f.shR, 0.085, 0.085), 0.06); r = U(r, O(co, 7.0)); { vec2 e = vec2(0); float s = cape(q, vec3(0, 1.44, -0.14), 0.18, 0.40, 1.0, vec3(-0.35, 0, -0.45), 1.3, 2.0); r = U(r, O(max(s, 0.62 + 0.3 * hash2(floor(q.xy * 16.0)) - q.y), 7.0)); }
  // body breaking into pixels below the knee
  if (q.y < 1.15) { float s = 0.075; vec3 g = floor(q / s), e = (g + 0.5) * s, hh = hash33(g + 0.5); float t = sat((1.0 - e.y) / 1.35), inB = figBody(vec3(e.x * (1.0 - 0.3 * t), max(e.y * 0.85 + 0.08, 0.05), e.z), f); float on = step(inB, 0.035 + 0.05 * t) * step(t * 0.95, hh.x) * step(e.y, 0.72); float w = s * 0.40 * (1.0 - 0.6 * t); r = U(r, O(max(on > 0.5 ? box(q - e, vec3(w), 0.004) : s * 0.35, 0.0 - 1.0), 8.0)); if (on < 0.5) r.x = min(r.x, s * 0.45); }
  vec3 k = q - f.haL - vec3(-0.02, 0.17, 0.02); k.xy = rot(0.3) * k.xy; k.xz = rot(0.5) * k.xz; r = U(r, O(box(k, vec3(0.15, 0.12, 0.12), 0.012), 3.0)); r = U(r, O(min(box(k, vec3(0.026, 0.126, 0.126), 0.004), box(k, vec3(0.156, 0.126, 0.022), 0.004)), 4.0)); return r;
}
Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 v = normalize(S.ro - p); float fr = pow(1.0 - sat(dot(n, v)), 1.6); vec3 q = loc(p); float sc = 0.55 + 0.45 * smoothstep(-0.3, 0.3, sin(q.y * 260.0));
  if (id == 1.0 || id == 7.0 || id == 8.0) { Mat m = mat(vec3(0.02, 0.12, 0.20), 0.3); vec3 a = id == 7.0 ? vec3(0.03, 0.26, 0.95) : vec3(0.05, 0.62, 0.95); m.emi = (a * (0.03 + 0.17 * sat(dot(n, normalize(vec3(-0.5, 0.6, 0.5))))) + mix(a, vec3(0.5, 1.0, 1.0), fr) * fr * 1.7) * sc; m.ink = 0.4; if (id == 8.0) m.emi = vec3(0.10, 0.75, 1.0) * (0.5 + 1.2 * hash33(floor(q / 0.075) + 0.5).y); return m; }
  if (id == 2.0) return mNeon(vec3(0.75, 1.0, 1.0), 2.6); if (id == 3.0) { Mat m = mat(vec3(0.62, 0.38, 0.16), 0.7); m.emi = vec3(0.50, 0.22, 0.05); return m; } if (id == 4.0) return mNeon(vec3(1.0, 0.62, 0.16), 2.8);
  vec3 c = toLocal(p, vec3(0), UPW, vec3(0, 1, 0)); if (id == 6.0) { Mat m = mat(vec3(0.02), 0.5); vec2 g = c.xy; float road = exp(-abs(g.x) * 1.4) + exp(-abs(g.y) * 1.4); m.emi = vec3(1.0, 0.45, 0.15) * road * (0.5 + 2.6 * step(0.55, noise2(g * vec2(7.0, 3.0)))) ; return m; }
  Mat m = mat(vec3(0.022, 0.026, 0.05), 0.35); vec3 cn = vec3(dot(n, normalize(cross(vec3(0, 1, 0), UPW))), 0, dot(n, UPW)); float u = abs(cn.x) > 0.5 ? c.y : c.x; if (abs(cn.z) < 0.5) { vec2 w = vec2(u * 3.4, c.z * 2.6); float cl = smoothstep(0.42, 0.62, noise2(floor(w) * vec2(0.4, 0.15) + 7.0)); m.emi = mix(vec3(1.0, 0.42, 0.14), vec3(0.12, 0.62, 1.0), step(0.55, hash2(floor(w * vec2(0.34, 0.2)) + 0.5))) * windows(w, 0.12 + 0.5 * cl, 4.0) * 0.75; float s = smoothstep(0.05, 0.02, abs(rep(c.z, 6.0))); m.emi += vec3(1.0, 0.10, 0.45) * s * 1.2; } else m.emi = vec3(0.9, 0.08, 0.10) * 2.0 * step(abs(rep(u, 1.2)), 0.03); return m;
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, vec3(0.0, 0.15, 0.2), 0.75, vec3(0.012, 0.10, 0.15)); col += halo(ro, rd, t, unloc(vec3(0.30, 2.16, 0.20)), 0.20, vec3(0.65, 0.30, 0.06));
  // light trail and traffic streaks
  vec2 e = uv - vec2(0.06, -0.35); float x = e.x + e.y * 0.18; col += vec3(0.03, 0.34, 0.55) * exp(-abs(x) * 9.0) * smoothstep(0.0, -0.5, e.y) * 0.6; rain(uv, 6.0, 0.20, 0.0, vec3(0.08, 0.14, 0.20), col);
}
