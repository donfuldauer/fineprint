// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Belfry Keeper: the old bell ringer hauls the rope and the tower's bats pour out into the night.
//@ focus 0.5 0.40 0.44
//@ exposure 1.0
//@ contrast 0.5
//@ inkCol 0.06 0.04 0.10
#define STEPS 200
#define STEPK 0.8

const vec3 BL = vec3(0.12, 2.18, 0.0), LN = vec3(-0.92, 1.02, 0.55);
void scene() {
  S.ro = vec3(-0.25, 0.42, 6.0); S.ta = vec3(0.0, 1.92, 0.0); S.focal = 2.50; S.far = 60.0;
  S.keyDir = normalize(vec3(-0.55, 0.30, 0.75)); S.keyCol = vec3(1.5, 0.85, 0.42); S.keySoft = 0.14; S.rimDir = normalize(vec3(0.55, 0.55, -0.8)); S.rimCol = vec3(1.2, 1.7, 3.6);
  S.skyCol = vec3(0.065, 0.075, 0.14); S.groundCol = vec3(0.08, 0.040, 0.020); S.ao = 0.28; S.fogCol = vec3(0.025, 0.040, 0.085); S.fog = 0.030;
  S.lp[0] = LN + vec3(0.0, 0.0, 0.1); S.lc[0] = vec3(5.2, 2.5, 0.65); S.lr[0] = 0.55; S.lp[1] = BL + vec3(0, 0.15, 0); S.lc[1] = vec3(3.6, 1.7, 0.45); S.lr[1] = 0.55; S.lp[2] = vec3(1.2, 0.3, 1.6); S.lc[2] = vec3(2.4, 1.15, 0.35); S.lr[2] = 0.5;
}
vec3 sky(vec3 rd) { vec3 d = normalize(vec3(0.24, 0.48, -1.0)); vec3 c = skyGrad(rd, vec3(0.010, 0.022, 0.075), vec3(0.10, 0.13, 0.26), vec3(0.03, 0.04, 0.08), 0.5) + stars(rd, 0.4); vec4 k = cumulus(rd, d, 2.4, 0.48, vec3(0.42, 0.50, 0.72), vec3(0.018, 0.026, 0.070), 8.2); c = mix(c, k.rgb, k.a * 0.85); return c + vec3(0.22, 0.28, 0.42) * exp(-5.0 * acos(clamp(dot(rd, d), -1.0, 1.0))); }
vec3 BQ(vec3 p) { vec3 q = p - BL - vec3(0, 1.32, 0); q.xy = rot(-0.20) * q.xy; q.y += 1.32; return q; }
// profile of a bell: lip at y = 0, crown at 1.3
float bell(vec3 q) { float y = q.y, l = length(q.xz); float R = 0.55 + 0.035 * (1.0 - y) + 0.42 * exp(-max(y, -0.05) * 4.2); float o = (l - R) * 0.82; o = smax(o, y - 1.18, 0.34); o = max(o, -y); float R2 = R - 0.07 - 0.02 * exp(-y * 6.0); float i = max((l - R2) * 0.82, y - 1.04); o = max(o, -i); o = min(o, length(vec2(l - 0.985, y - 0.035)) - 0.040); for (int k = 0; k < 3; k++) { float h = k == 0 ? 0.26 : k == 1 ? 0.33 : 0.98; float RR = 0.55 + 0.035 * (1.0 - h) + 0.42 * exp(-h * 4.2); o = min(o, length(vec2(l - RR, y - h)) - 0.018); } return o * 0.85; }
// 0 stone, 1 bronze, 2 iron, 3 light, 4 robe, 5 wood, 6 rope, 7 beard, 8 bat, 9 skin
vec4 map(vec3 p) {
  vec4 r = O(p.y - 0.02 * bricks(p.xz * vec2(1.2, 2.4)).x, 5.0); vec3 m = vec3(abs(p.x), p.yz);
  // tower wall with twin lancets
  { float w = max(box(p - vec3(0, 2.6, -2.0), vec3(3.2, 3.6, 0.32), 0.0), -min(lancet2(vec2(m.x - 0.92, p.y - 0.95), 0.66, 1.95), length(p.xy - vec2(0, 4.05)) - 0.32)); r = U(r, O(w, 0.0)); vec3 q = p - vec3(sign(p.x) * 0.92, 0.95, -1.66); float a = lancet2(q.xy, 0.66, 1.95); r = U(r, O(length(vec2(a - 0.05, q.z)) - 0.055, 0.0)); r = U(r, O(max(length(m - vec3(2.35, p.y, -0.8)) - 0.32, 0.0 - 1.0), 0.0)); r = U(r, O(box(m - vec3(2.75, 2.5, 0), vec3(0.3, 4.0, 3.0), 0.0), 0.0)); }
  // frame
  { float d = box(p - vec3(0, 3.72, 0.0), vec3(2.6, 0.16, 0.18), 0.02); d = min(d, box(m - vec3(1.62, 1.9, 0.0), vec3(0.13, 1.9, 0.15), 0.02)); vec3 q = m - vec3(1.22, 3.30, 0); q.xy = rot(0.78) * q.xy; d = min(d, box(q, vec3(0.09, 0.62, 0.10), 0.02)); r = U(r, O(d, 5.0)); d = box(BQ(p) - vec3(0, 1.36, 0), vec3(0.52, 0.12, 0.13), 0.02); r = U(r, O(d, 5.0)); r = U(r, O(min(box(vec3(abs(BQ(p).x) - 0.34, BQ(p).y - 1.28, p.z), vec3(0.05, 0.26, 0.16), 0.01), box(m - vec3(1.62, 3.55, 0), vec3(0.15, 0.05, 0.17), 0.01)), 2.0)); }
  { vec3 q = BQ(p); float b = length(q - vec3(0, 0.6, 0)) - 1.25; if (b > 0.3) r = U(r, O(b, 1.0)); else { r = U(r, O(bell(q), 1.0)); vec3 e = q; e.xy = rot(0.14) * (e.xy - vec2(0, 1.0)); r = U(r, O(min(limb(e, vec3(0), vec3(0, -0.95, 0), 0.035, 0.045), ellipsoid(e - vec3(0, -1.02, 0), vec3(0.15, 0.17, 0.15))), 2.0)); } }
  // the keeper leans his whole weight on the rope
  vec3 k = p - vec3(-0.52, 0, 0.62); k.xz = rot(0.45) * k.xz; k /= 1.02; float bd = box(k - vec3(0.0, 1.05, 0.1), vec3(0.75, 1.1, 0.65), 0.0); if (bd > 0.2) r = U(r, O(bd, 4.0)); else {
    vec3 hd = vec3(0.12, 1.47, 0.26); float d = robe(k, vec3(0.04, 1.36, 0.05), vec3(-0.10, 0.0, -0.05), 0.17, 0.43, 1.0, 0.0, 6.0); d = min(d, robe(k, vec3(0.06, 1.42, 0.08), vec3(0.0, 0.98, 0.04), 0.13, 0.34, 0.8, 0.0, 2.0)); vec3 hA = vec3(0.46, 1.62, 0.30), hB = vec3(0.44, 1.32, 0.36); d = min(d, smin(limb(k, vec3(0.20, 1.30, 0.0), vec3(0.40, 1.28, 0.10), 0.09, 0.08), limb(k, vec3(0.40, 1.28, 0.10), mix(vec3(0.40, 1.28, 0.10), hA, 0.75), 0.08, 0.085), 0.03)); d = min(d, smin(limb(k, vec3(-0.12, 1.30, 0.14), vec3(0.10, 1.12, 0.36), 0.09, 0.08), limb(k, vec3(0.10, 1.12, 0.36), mix(vec3(0.10, 1.12, 0.36), hB, 0.75), 0.08, 0.085), 0.03)); r = U(r, O(d * 0.88, 4.0));
    vec3 h = toLocal(k, hd, vec3(0.45, 0.42, 1), vec3(-0.1, 1, 0)) / 0.135; r = U(r, O(hood(h) * 0.135, 4.0)); r = U(r, O(face(h) * 0.135, 9.0)); d = 1e3; for (int i = 0; i < 7; i++) { float f = float(i) - 3.0; d = min(d, lock_(h, vec3(0.13 * f, -0.55 + 0.03 * f * f, 0.80), vec3(0.17 * f, -1.2, 1.15), vec3(0.15 * f + 0.1 * sin(f * 4.0), -2.4 + 0.10 * f * f, 0.55), 0.20, f)); } r = U(r, O(d * 0.135, 7.0)); r = U(r, O(min(ball(k - hA, 0.055), ball(k - hB, 0.055)) * 0.88, 9.0)); r = U(r, O(torus(k - vec3(-0.02, 0.94, 0.03), 0.235, 0.022) * 0.88, 6.0));
  }
  // rope through his hands up to the headstock
  { vec3 a = vec3(-0.42, 3.62, 0.20), b = vec3(-0.21, 1.42, 1.17); float d = tube(p, a, mix(a, b, 0.5) + vec3(-0.06, 0, 0.05), b, 0.024, 0.026); d = min(d, tube(p, b, vec3(-0.24, 0.8, 1.22), vec3(-0.10, 0.06, 1.25), 0.026, 0.026)); d = min(d, torus(p - vec3(0.05, 0.06, 1.0), 0.17, 0.026)); d = min(d, torus(p - vec3(0.08, 0.10, 1.02), 0.14, 0.026)); r = U(r, O(d - 0.004 * sin(p.y * 90.0 + atan(p.x + 0.17, p.z)), 6.0)); }
  { vec2 l = lantern(p - LN - vec3(-0.35, 0.18, 0.25), 0.24); r = U(r, O(l.x, l.y > 0.5 ? 3.0 : 2.0)); r = U(r, O(box(p - LN - vec3(-0.35, -0.62, 0.25), vec3(0.22, 0.40, 0.22), 0.02), 5.0)); l = lantern(p - vec3(1.22, 0.45, 1.25), 0.22); r = U(r, O(l.x, l.y > 0.5 ? 3.0 : 2.0)); }
  // bats
  for (int i = 0; i < 8; i++) { float k2 = float(i); vec3 o = i == 0 ? vec3(-0.98, 2.62, 1.2) : i == 1 ? vec3(1.02, 1.42, 1.2) : i == 2 ? vec3(-0.72, 2.45, -1.2) : i == 3 ? vec3(0.98, 1.85, -1.5) : i == 4 ? vec3(1.36, 2.42, -2.8) : i == 5 ? vec3(-1.22, 1.95, -3.0) : i == 6 ? vec3(-0.75, 1.55, -3.6) : vec3(0.55, 2.7, -3.5); float s = i < 2 ? 0.30 : 0.23; vec3 q = p - o; float b = length(q) - s * 2.2; if (b > 0.2) { r.x = min(r.x, b); continue; } q.xy = rot(0.35 * sin(k2 * 4.0)) * q.xy; q.yz = rot(0.5 * sin(k2 * 7.0)) * q.yz; q.z = -q.z; float fl = 0.5 + 0.5 * sin(k2 * 3.0); vec3 w = vec3(abs(q.x) - 0.03 * s, q.yz); w.xy = rot(-0.3 + 0.6 * fl) * w.xy; float d = wingBat(w, s, 0.0).x; d = min(d, ellipsoid(q, vec3(0.13, 0.25, 0.14) * s)); d = min(d, ball(q - vec3(0, 0.26, 0.04) * s, 0.13 * s)); d = min(d, limb(vec3(abs(q.x), q.yz), vec3(0.06, 0.33, 0.04) * s, vec3(0.13, 0.52, 0.02) * s, 0.055 * s, 0.01 * s)); r = U(r, O(d, 8.0)); }
  return r;
}
float detail(vec3 p, float id, vec3 n) {
  if (id == 0.0) return 0.025 * fbm(p * 6.0, 5) + 0.022 * bricks(vec2(p.x + p.z, p.y * 1.0) * 2.6).x; if (id == 5.0) return 0.02 * ridged(p * (p.y < 0.2 ? vec3(3, 9, 12) : vec3(8, 3, 8)), 4);
  if (id == 1.0) { vec3 q = BQ(p); float a = atan(q.x, q.z); float g = smoothstep(0.03, 0.0, abs(abs(rep(a, TAU / 8.0)) * 0.6 - 0.16 * sqrt(sat(1.0 - sq((q.y - 0.66) / 0.24)))) - 0.012); g += smoothstep(0.02, 0.0, abs(length(vec2(rep(a, TAU / 8.0) * 0.6, q.y - 0.66)) - 0.06) - 0.012); return 0.010 * fbm(q * 9.0, 5) + 0.015 * g; } if (id == 4.0) return 0.007 * strands(p, vec3(0, 1, 0), 40.0); return 0.003 * fbm(p * 30.0, 3);
}
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) return mStone(p, vec3(0.19, 0.175, 0.20), 2.0); if (id == 1.0) { vec3 q = BQ(p); Mat m = mGold(p); float v = smoothstep(0.45, 0.70, fbm(q * vec3(4.0, 1.5, 4.0) + 3.0, 4)); m.col = mix(m.col * vec3(0.85, 0.72, 0.62), vec3(0.10, 0.28, 0.24), v * 0.65); m.metal = mix(1.0, 0.3, v * 0.7); m.rough = mix(0.34, 0.7, v); m.bump = 1.0; return m; } if (id == 2.0) return mSteel(p, vec3(0.20, 0.17, 0.17)); if (id == 3.0) return mNeon(vec3(1.0, 0.60, 0.20), 4.0);
  if (id == 4.0) { Mat m = mCloth(p, vec3(0.20, 0.10, 0.15)); return m; } if (id == 5.0) return mBark(p, vec3(0.17, 0.105, 0.070)); if (id == 6.0) return mBark(p * 3.0, vec3(0.42, 0.31, 0.19)); if (id == 7.0) return mFur(p, vec3(0.45, 0.42, 0.42), vec3(0.85, 0.80, 0.76)); if (id == 8.0) { Mat m = mSkin(vec3(0.060, 0.030, 0.055)); m.sss = 1.0; return m; } return mSkin(vec3(0.46, 0.28, 0.20));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, LN + vec3(-0.35, -0.05, 0.25), 0.32, vec3(0.50, 0.22, 0.05)) + halo(ro, rd, t, vec3(1.22, 0.24, 1.25), 0.28, vec3(0.50, 0.22, 0.05)); col += vec3(0.10, 0.14, 0.26) * rays(uv, vec2(0.65, 1.35), -0.42, 0.55, 8.0) * smoothstep(-0.9, 0.2, uv.y) * smoothstep(5.0, 7.0, t);
  // the note, drawn as faint rings
  vec3 fw = normalize(S.ta - S.ro), rt = normalize(cross(fw, vec3(0, 1, 0))), up = cross(rt, fw), q = BL + vec3(0.1, 0.1, 0) - ro; vec2 e = uv - vec2(dot(q, rt), dot(q, up)) * S.focal / dot(q, fw); e.y *= 1.35; float l = length(e); for (int i = 0; i < 3; i++) { float R = 0.56 + 0.17 * float(i); col += vec3(0.42, 0.24, 0.08) * smoothstep(0.012, 0.0, abs(l - R)) * (0.28 - 0.15 * float(i)) * (0.4 + 0.8 * noise2(vec2(atan(e.y, e.x) * 3.0, float(i)))); }
  embers(uv, 8.0, 4.0, 0.0035, vec2(0.1, 1.0), vec3(1.5, 0.8, 0.3), 3.0, col, z);
}
