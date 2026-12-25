// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Ziggurat Warden: a jaguar-helmed guardian bars the temple gate with a sun-faced shield.
//@ focus 0.5 0.36 0.42
//@ exposure 0.95
//@ contrast 0.5
#define STEPS 190
#define STEPK 0.8

const vec3 B0 = vec3(-1.42, 1.32, -0.35), B1 = vec3(1.42, 1.32, -0.35);
void scene() {
  S.ro = vec3(-0.45, 0.62, 5.2); S.ta = vec3(0.0, 1.30, 0.0); S.focal = 2.90; S.far = 60.0;
  S.keyDir = normalize(vec3(-0.80, 0.55, 0.62)); S.keyCol = vec3(3.5, 1.95, 0.85); S.keySoft = 0.06; S.rimDir = normalize(vec3(0.75, 0.55, -0.55)); S.rimCol = vec3(0.45, 1.7, 1.75);
  S.skyCol = vec3(0.075, 0.13, 0.17); S.groundCol = vec3(0.10, 0.055, 0.025); S.ao = 0.2; S.fogCol = vec3(0.05, 0.06, 0.05); S.fog = 0.012;
  S.lp[0] = B0 + vec3(0, 0.22, 0.05); S.lc[0] = vec3(5.0, 2.0, 0.45); S.lr[0] = 0.42; S.lp[1] = B1 + vec3(0, 0.22, 0.05); S.lc[1] = S.lc[0]; S.lr[1] = 0.42; S.lp[2] = vec3(0, 1.7, -1.8); S.lc[2] = vec3(0.4, 1.9, 1.6); S.lr[2] = 0.6;
}
vec3 sky(vec3 rd) { return skyGrad(rd, vec3(0.012, 0.055, 0.085), vec3(0.06, 0.16, 0.16), vec3(0.03, 0.06, 0.06), 0.35); }
float jaguar(vec3 h) {
  vec3 a = vec3(abs(h.x), h.yz); float d = ellipsoid(h - vec3(0, 0.22, -0.05), vec3(1.10, 0.98, 1.10)); d = smin(d, ellipsoid(a - vec3(0.36, -0.02, 0.98), vec3(0.42, 0.36, 0.55)), 0.18); d = smin(d, limb(a, vec3(0.16, 0.52, 0.85), vec3(0.92, 0.72, 0.45), 0.17, 0.14), 0.14); d = smin(d, limb(h, vec3(0, 0.5, 0.75), vec3(0, 0.26, 1.42), 0.24, 0.19), 0.12);
  d = smax(d, -ellipsoid(h - vec3(0, -0.72, 0.75), vec3(0.62, 0.62, 0.95)), 0.08); d = min(d, limb(a, vec3(0.36, -0.22, 1.25), vec3(0.33, -0.66, 1.33), 0.11, 0.02)); d = min(d, limb(a, vec3(0.13, -0.26, 1.42), vec3(0.13, -0.40, 1.42), 0.06, 0.04)); d = smin(d, limb(a, vec3(0.75, -0.2, 0.4), vec3(0.42, -1.05, 0.72), 0.26, 0.20), 0.15); d = smin(d, limb(a, vec3(0.42, -1.05, 0.72), vec3(0, -1.08, 0.98), 0.17, 0.17), 0.1);
  vec3 e = a - vec3(0.80, 1.05, -0.05); float er = smax(ellipsoid(e, vec3(0.36, 0.42, 0.20)), -ellipsoid(e - vec3(0, -0.02, 0.18), vec3(0.23, 0.28, 0.14)), 0.05); return smin(d, er, 0.08);
}
Fig pose() { Fig f = figStand(); f.w = 1.32; f.shL = vec3(0.27, 1.45, 0.0); f.shR = vec3(-0.27, 1.45, 0.02); f.haL = vec3(0.24, 1.02, 0.34); f.elL = vec3(0.43, 1.12, 0.06); f.haR = vec3(-0.46, 1.02, 0.34); f.elR = vec3(-0.46, 1.10, -0.04); f.head = vec3(0, 1.70, 0.10); f.neck = vec3(0, 1.55, 0.03); f.face = vec3(-0.12, -0.10, 1); f.hpL.x = 0.13; f.hpR.x = -0.13; f.knL = vec3(0.23, 0.50, 0.08); f.ftL = vec3(0.30, 0.05, 0.02); f.knR = vec3(-0.23, 0.50, 0.14); f.ftR = vec3(-0.31, 0.05, 0.16); return f; }
// 0 stone, 1 armour stone, 2 gold, 3 cloth, 4 skin, 5 light, 6 feather, 7 dark, 8 wood, 9 obsidian, 10 fire
vec4 map(vec3 p) {
  vec3 m = vec3(abs(p.x), p.yz); vec4 r = O(p.y + 0.02 * bricks(p.xz * 1.6).x - 0.02, 0.0); r.x = max(r.x, p.z - 0.85); for (int i = 0; i < 5; i++) { float k = float(i); r = U(r, O(box(p - vec3(0, -0.17 * k - 0.62, 0.55 + 0.36 * k), vec3(3.2, 0.60, 0.42), 0.03), 0.0)); }
  // gate: stacked jambs, lintel, sun
  { vec3 q = m - vec3(1.42, 0.0, -1.35); float lean = 0.10 * p.y; float row = floor(p.y / 0.42), yy = (fract(p.y / 0.42) - 0.5) * 0.42; float h = hash1(row + 20.0 * step(0.0, p.x) + 3.0); float d = box(vec3(q.x + lean - 0.04 * h, yy, q.z), vec3(0.52, 0.205, 0.52), 0.035); d = max(d, p.y - 2.75); d = min(d, box(p - vec3(0, 3.0, -1.35), vec3(2.2, 0.26, 0.66), 0.05)); d = min(d, box(p - vec3(0, 3.42, -1.45), vec3(1.7, 0.18, 0.6), 0.04)); d = min(d, box(m - vec3(2.6, 1.2, -2.0), vec3(1.0, 2.6, 0.3), 0.05)); r = U(r, O(d * 0.85, 0.0));
    vec3 s = p - vec3(0, 2.98, -0.70); float id; vec2 k = polar(s.xy, 12.0, id); float R = length(s.xy); d = min(max(abs(R - 0.24) - 0.035, abs(s.z) - 0.05), max(max(abs(k.y) - 0.045 * (1.0 - (k.x - 0.28) / 0.17), abs(s.z) - 0.04), max(0.26 - k.x, k.x - 0.45))); d = min(d, ellipsoid(s, vec3(0.15, 0.15, 0.07))); r = U(r, O(d * 0.9, 2.0)); }
  // braziers
  { vec3 q = m - vec3(1.42, 0, -0.35); float d = min(frustum(q, 0.17, 0.09, 0.95), frustum(q - vec3(0, 0.95, 0), 0.10, 0.27, 0.22)); d = max(d, -ball(q - vec3(0, 1.30, 0), 0.20)); r = U(r, O(d * 0.9, 2.0)); }
  float bd = box(p - vec3(0, 1.32, 0.05), vec3(1.05, 1.45, 0.80), 0.0); if (bd > 0.25) r = U(r, O(bd, 1.0)); else {
    Fig f = pose(); vec3 h = toLocal(p, f.head, f.face, vec3(0, 1, 0)) / 0.165; float d = figBody(p, f); r = U(r, O(d, 4.0));
    d = jaguar(h) * 0.165 * 0.9; r = U(r, O(d, 2.0)); vec3 ha = vec3(abs(h.x), h.yz); r = U(r, O(face((h - vec3(0, -0.42, -0.10)) / 0.80) * 0.8 * 0.165, 7.0)); r = U(r, O(eyes((h - vec3(0, -0.42, -0.10)) / 0.80) * 0.8 * 0.165, 5.0)); r = U(r, O(ellipsoid(ha - vec3(0.50, 0.36, 0.92), vec3(0.17, 0.09, 0.12)) * 0.165, 5.0));
    // stone-plate armour
    d = gem(m - vec3(0.13, 1.33, 0.10), vec3(0.21, 0.19, 0.17), 3.0); d = min(d, gem(m - vec3(0.36, 1.51, 0.0), vec3(0.20, 0.13, 0.20), 7.0)); d = min(d, gem(m - vec3(0.40, 1.40, 0.02), vec3(0.17, 0.11, 0.17), 9.0)); d = min(d, gem(p - vec3(-0.46, 1.06, 0.17), vec3(0.095, 0.10, 0.17), 5.0)); d = min(d, gem(p - vec3(-0.28, 0.33, 0.13), vec3(0.11, 0.21, 0.13), 2.0)); d = min(d, gem(p - vec3(0.28, 0.33, 0.07), vec3(0.11, 0.21, 0.13), 4.0)); r = U(r, O(d, 1.0));
    d = torus(p - vec3(0, 0.96, 0.0), 0.185, 0.035); d = min(d, cyl((p - vec3(0, 0.96, 0.19)).xzy, 0.085, 0.025, 0.01)); d = min(d, torus(p - vec3(0, 1.545, 0.05), 0.17, 0.030)); d = min(d, torus(toLocal(p, vec3(-0.46, 1.03, 0.27), vec3(0, 1, 0), vec3(0, 0.15, 1)).xzy, 0.085, 0.016)); r = U(r, O(d, 2.0)); d = robe(p, vec3(0, 0.98, 0.0), vec3(0, 0.42, 0.02), 0.19, 0.31, 1.0, 0.0, 5.0); r = U(r, O(d, 3.0));
    // fan of feathers
    { vec3 q = p - f.head - vec3(0, 0.02, -0.16); q.z += 0.10 * dot(q.xy, q.xy); float an = atan(q.x, q.y), sec = 0.185, id = clamp(round(an / sec), -9.0, 9.0); d = 1e3; for (int i = -1; i <= 1; i++) { float w = clamp(id + float(i), -9.0, 9.0); vec2 k = rot(-w * sec) * q.xy; k.x = -k.x; k = vec2(q.x * cos(w * sec) - q.y * sin(w * sec), q.x * sin(w * sec) + q.y * cos(w * sec)); float L = 0.98 - 0.0045 * w * w + 0.03 * mod(w, 2.0), t = sat((k.y - 0.15) / (L - 0.15)); float W = 0.018 + 0.080 * pow(t, 0.8) * sqrt(max(0.0, 1.0 - pow(t, 7.0))); d = min(d, max(max(abs(k.x) - W, k.y - L), max(0.12 - k.y, abs(q.z + 0.012 * mod(w, 2.0) + 0.5 * abs(k.x) * W) - 0.008)) * 0.65); } r = U(r, O(d, 6.0)); d = max(abs(length(q.xy) - 0.33) - 0.035, max(abs(q.z - 0.02) - 0.025, -q.y - 0.18)); r = U(r, O(d * 0.8, 2.0)); }
    // sun shield
    { vec3 q = p - vec3(0.30, 0.86, 0.50); q.xz = rot(-0.30) * q.xz; q.z += 0.25 * q.x * q.x; vec2 b = abs(q.xy) - vec2(0.36, 0.60); float e = max(max(b.x, b.y), (b.x + b.y + 0.14) * 0.7071); d = max(e, abs(q.z) - 0.045); float R = length(q.xy - vec2(0, 0.10)); d = max(d, -max(abs(R - 0.31) - 0.010, 0.03 - q.z)); r = U(r, O(d * 0.8, 1.0)); d = max(abs(e + 0.02) - 0.028, abs(q.z) - 0.065); float id; vec2 k = polar(q.xy - vec2(0, 0.10), 16.0, id); float L = mod(id + 16.0, 2.0) < 0.5 ? 0.14 : 0.08; d = min(d, max(max(abs(k.y) - 0.036 * (1.0 - (k.x - 0.15) / L), k.x - 0.15 - L), max(0.13 - k.x, abs(q.z) - 0.07))); d = min(d, max(face((q - vec3(0, 0.10, 0.02)) / vec3(0.145)) * 0.145, -q.z)); r = U(r, O(d * 0.8, 2.0)); }
    // obsidian-toothed war club over the shoulder
    { vec3 q = toLocal(p, f.haR, normalize(vec3(-0.30, 1.0, 0.06)), vec3(1, 0, 0)); d = max(box(q - vec3(0, 0, 0.55), vec3(0.028, 0.055 + 0.03 * smoothstep(0.1, 0.9, q.z), 0.36), 0.01), 0.0 - 1.0); d = min(d, limb(q, vec3(0, 0, -0.26), vec3(0, 0, 0.22), 0.022, 0.024)); r = U(r, O(d, 8.0)); float z = repN(q.z - 0.55, 0.11, -3.0, 3.0); d = octa(vec3(q.x * 1.6, abs(q.y) - 0.085, z) , 0.066) * 0.7; r = U(r, O(d, 9.0)); r = U(r, O(min(ball(q - vec3(0, 0, -0.28), 0.045), torus(vec3(q.x, q.z - 0.20, q.y), 0.03, 0.014)), 2.0)); }
  }
  return r;
}
float detail(vec3 p, float id, vec3 n) {
  if (id == 0.0) { float g = 0.0; if (p.z < -0.6 && p.z > -1.0 && p.y < 3.0) { vec2 u = fract(p.xy * vec2(2.4, 2.38)) - 0.5; g = smoothstep(0.03, 0.0, abs(max(abs(u.x), abs(u.y)) - 0.32)) + smoothstep(0.03, 0.0, abs(max(abs(u.x), abs(u.y)) - 0.15)); } return 0.03 * fbm(p * 5.0, 5) - 0.014 * g; }
  if (id == 1.0) return 0.012 * fbm(p * 16.0, 4) + 0.008 * voronoi(p * 9.0).y; if (id == 6.0) return 0.0; if (id == 2.0) return 0.006 * fbm(p * 18.0, 4); return 0.005 * fbm(p * 26.0, 4);
}
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) return coat(mStone(p, vec3(0.34, 0.28, 0.20), 2.2), p, n, vec3(0.10, 0.17, 0.05), 0.32); if (id == 1.0) { Mat m = mStone(p, vec3(0.10, 0.25, 0.21), 5.0); m.rough = 0.35; m.wear = 0.9; return m; } if (id == 2.0) return mGold(p);
  if (id == 3.0) { Mat m = mCloth(p, vec3(0.46, 0.085, 0.035)); float b = step(0.5, fract(p.y * 7.0 + 0.5 * abs(fract(atan(p.x, p.z) * 3.0) - 0.5))) * step(p.y, 0.62) * step(0.46, p.y); m.col = mix(m.col, vec3(0.75, 0.52, 0.16), b); return m; } if (id == 4.0) return mSkin(vec3(0.24, 0.115, 0.06)); if (id == 5.0) return mNeon(vec3(0.35, 1.0, 0.80), 3.4); if (id == 7.0) return mat(vec3(0.03, 0.025, 0.02), 0.8);
  if (id == 6.0) { vec3 q = p - vec3(0, 1.72, -0.06); float R = length(q.xy), an = atan(q.x, q.y), w = round(an / 0.185); vec3 c = mod(w, 2.0) == 0.0 ? vec3(0.02, 0.33, 0.30) : vec3(0.05, 0.38, 0.13); c = mix(c, vec3(0.85, 0.50, 0.10), smoothstep(0.80, 0.86, R)); c = mix(c, vec3(0.62, 0.07, 0.03), smoothstep(0.90, 0.92, R)); c = mix(c, vec3(0.65, 0.09, 0.03), smoothstep(0.52, 0.48, R)); c *= 0.7 + 0.5 * step(0.0, sin((R * 60.0 + abs(an - w * 0.185) * 60.0))); Mat m = mat(c, 0.55); m.sss = 0.8; m.sheen = 0.5; return m; }
  if (id == 8.0) return mBark(p * 3.0, vec3(0.22, 0.11, 0.05)); Mat m = mat(vec3(0.03, 0.03, 0.045), 0.10); m.wear = 1.0; return m;
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  for (int j = 0; j < 2; j++) { vec3 b = j == 0 ? B0 : B1; vec3 q = b - ro; float s = -(ro.z - b.z) / rd.z; if (s < t + 0.3) { vec2 e = (ro + rd * s - b).xy; e.y += 0.12; e.x += 0.05 * sin(e.y * 11.0 + float(j) * 2.0) * e.y * 2.0; float n = fbm2(e * vec2(7.0, 3.0) - vec2(0, float(j) * 5.0 + 1.0), 4), h = sat(e.y / 0.62), w = 0.19 * sqrt(sat(h * 6.0)) * (1.0 - h) + 0.004; float d = abs(e.x) - w * (0.55 + 0.9 * n); float f = smoothstep(0.04, -0.07, d) * step(0.0, e.y) * smoothstep(1.0, 0.6, h); col = mix(col, mix(vec3(2.2, 0.50, 0.06), vec3(4.0, 2.3, 0.7), smoothstep(-0.02, -0.12, d)), f); } col += halo(ro, rd, t + 0.4, b + vec3(0, 0.15, 0), 0.38, vec3(0.42, 0.15, 0.03)); }
  col += halo(ro, rd, t, vec3(0, 1.75, -1.9), 1.0, vec3(0.02, 0.12, 0.10)); embers(uv, 5.0, 4.0, 0.004, vec2(0.2, 1.0), vec3(2.0, 0.8, 0.2), 3.0, col, z);
}
