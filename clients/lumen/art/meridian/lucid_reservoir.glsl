// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Lucid Reservoir: a silver basin of water that has never rained, one drop always about to fall upward.
//@ focus 0.5 0.40 0.40
//@ exposure 1.0
//@ contrast 0.4
#define STEPS 190
#define STEPK 0.8
#define BOUNCES 2
void scene() {
  S.ro = vec3(0.0, 2.55, 4.9); S.ta = vec3(0.0, 1.38, 0.0); S.focal = 2.30; S.far = 70.0; S.keyDir = dirAz(-150.0, 38.0); S.keyCol = vec3(3.0, 1.9, 1.5); S.rimDir = dirAz(60.0, 40.0); S.rimCol = vec3(0.6, 1.3, 2.2);
  S.skyCol = vec3(0.16, 0.22, 0.40); S.groundCol = vec3(0.18, 0.12, 0.16); S.ao = 0.25; S.fogCol = vec3(0.17, 0.12, 0.22); S.fog = 0.009; S.lp[0] = vec3(0.0, 1.95, 0.0); S.lc[0] = vec3(1.0, 3.4, 4.2); S.lr[0] = 0.40; S.lp[1] = vec3(0.0, 0.35, 0.7); S.lc[1] = vec3(0.5, 1.8, 2.3); S.lr[1] = 0.4;
}
vec3 sky(vec3 rd) { vec3 c = skyGrad(rd, vec3(0.035, 0.050, 0.17), vec3(0.55, 0.22, 0.24), vec3(0.03, 0.05, 0.12), 0.16); vec4 k = cumulus(rd, S.keyDir, 2.6, 0.50, vec3(0.85, 0.48, 0.42), vec3(0.055, 0.045, 0.15), 5.0); c = mix(c, k.rgb, k.a * 0.85 * smoothstep(-0.02, 0.1, rd.y)); vec3 d = normalize(vec3(0.0, 2.22, 0.0) - S.ro); d = normalize(vec3(0.0, d.y + 0.03, d.z)); float r = acos(clamp(dot(rd, d), -1.0, 1.0)); c = mix(c, mix(vec3(1.15, 0.62, 0.42), vec3(0.95, 0.30, 0.30), smoothstep(0.05, -0.09, rd.y - d.y)), smoothstep(0.150, 0.147, r)); c += vec3(0.8, 0.35, 0.28) * 0.40 * exp(-max(r - 0.148, 0.0) * 11.0) * step(0.148, r); return c + stars(rd, 0.8) * smoothstep(0.12, 0.6, rd.y); }
// 0 sea, 1 silver, 2 water, 3 drop, 4 stone, 5 crystal, 6 inlay
vec4 map(vec3 p) {
  float R = length(p.xz), a = atan(p.x, p.z); vec4 r = O(p.y + 0.30 + 0.012 * sin(R * 9.0) * exp(-R * 0.4), 0.0); 
  // round dais, three steps
  float d = 1e3; for (int i = 0; i < 3; i++) { float k = float(i); d = min(d, cyl(p - vec3(0, -0.28 + 0.13 * k, 0), 1.95 - 0.36 * k, 0.075, 0.02)); } r = U(r, O(d, 4.0)); r = U(r, O(max(abs(R - 1.42) - 0.018, abs(p.y - 0.055) - 0.012), 6.0));
  // stem of entwined ribbons
  if (R < 1.7 && p.y < 3.0) {
    for (int i = 0; i < 5; i++) { vec3 q = p; q.xz = rot(TAU / 5.0 * float(i) + 2.6 * p.y) * q.xz; float w = 0.13 + 0.17 * sq((p.y - 0.62) * 1.55); d = length(vec2(length(q.xz - vec2(w, 0)), 0.0)) - 0.046; r = U(r, O(max(d, abs(p.y - 0.58) - 0.52) * 0.62, 1.0)); } r = U(r, O(cyl(p - vec3(0, 0.12, 0), 0.50, 0.045, 0.02), 1.0)); r = U(r, O(ball(p - vec3(0, 0.62, 0), 0.105), 6.0));
    // basin: twelve petals
    float pt = 0.06 * cos(a * 12.0), rim = 1.02 + pt * 0.7, y = p.y - 1.50; float bowl = length(vec3(p.x, y * 1.75 - 0.10, p.z)) - rim; bowl = max(abs(bowl) - 0.022, y - 0.02 - pt * 0.6 - 0.05 * smoothstep(0.8, 1.1, R)) * 0.52; r = U(r, O(bowl, 1.0)); r = U(r, O((length(vec2(R - rim * 0.985, y - 0.015 - pt * 0.6 - 0.05 * smoothstep(0.8, 1.1, R))) - 0.024) * 0.7, 1.0));
    float rip = 0.016 * sin(R * 34.0) * exp(-R * 2.6) + 0.22 * exp(-sq(R / 0.10)) ; r = U(r, O(max(max(y + 0.10 - rip, length(vec3(p.x, y * 1.75 - 0.10, p.z)) - 0.99), -y - 0.5) * 0.55, 2.0));
    // the rising thread and its drop
    float th = 0.030 * exp(-4.5 * (p.y - 1.55)) + 0.006; r = U(r, O(max(R - th, max(1.42 - p.y, p.y - 1.80)) * 0.6, 3.0)); vec3 q = p - vec3(0, 2.14, 0); float t = sat((0.17 - q.y) / 0.36); r = U(r, O((length(q.xz) - 0.150 * sqrt(max(t, 0.0)) * smoothstep(1.05, 0.55, t)) * 0.5 + max(abs(q.y + 0.01) - 0.185, 0.0) * 0.9, 3.0)); for (int i = 0; i < 6; i++) { float f = float(i), an = f * 1.05 + 0.4; r = U(r, O(ball(p - vec3(cos(an) * (0.32 + 0.12 * sin(f * 3.0)), 1.72 + 0.10 * f, sin(an) * 0.30), 0.024 + 0.010 * sin(f * 5.0)), 3.0)); }
  }
  // ring of leaning monoliths
  for (int i = 0; i < 7; i++) { float f = float(i), an = -1.32 + 0.44 * f; vec3 q = p - vec3(sin(an) * 4.3, -0.3, -cos(an) * 4.3 + 0.2); q.xz = rot(-an) * q.xz; float H = 3.4 + 1.0 * hash1(f + 3.0) - 2.6 * step(abs(f - 3.0), 0.5); q.xy = rot(0.05 * sin(f * 4.0)) * q.xy; float m = gem(q - vec3(0, H * 0.45, 0), vec3(0.42, H * 0.62, 0.30), f + 2.0); m = max(m, -max(length(vec2(q.x, q.y - H * 0.78)) - 0.13, abs(q.z) - 1.0)); r = U(r, O(m, 5.0)); } return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.010 * fbm2(p.xz * vec2(1.6, 4.0), 4); if (id == 2.0) return 0.0; if (id == 1.0) return 0.004 * sin(atan(p.x, p.z) * 48.0) * smoothstep(1.55, 1.2, p.y) + 0.003 * fbm(p * 20.0, 3); return 0.010 * fbm(p * 10.0, 4); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = mWater(vec3(0.030, 0.040, 0.085)); m.mirror = 0.9; return m; } if (id == 1.0) { Mat m = mSteel(p, vec3(0.80, 0.83, 0.92)); m.rough = 0.24; m.metal = 0.85; return m; } if (id == 2.0) { float R = length(p.xz); Mat m = mWater(vec3(0.02, 0.10, 0.15)); m.mirror = 0.75; vec3 q = vec3(p.x, 0.0, p.z) * 9.0, c = floor(q), h = hash33(c + 0.5); m.emi = vec3(0.05, 0.50, 0.66) * (0.35 + 0.8 * exp(-R * 3.0) + 0.45 * smoothstep(0.2, 1.0, sin(R * 34.0)) * exp(-R * 2.0)) + vec3(0.8, 1.0, 1.1) * 1.6 * step(0.82, h.x) * smoothstep(0.14, 0.05, length(fract(q.xz) - 0.3 - 0.4 * h.yz)); return m; }
  if (id == 3.0) { vec3 v = normalize(S.ro - p); float fr = pow(1.0 - sat(dot(n, v)), 2.0); Mat m = mat(vec3(0.05, 0.2, 0.25), 0.05); m.emi = mix(vec3(0.08, 0.55, 0.72), vec3(0.9, 1.4, 1.5), fr) * (0.8 + 1.2 * fr); m.bump = 0.0; return m; } if (id == 4.0) { Mat m = mStone(p, vec3(0.30, 0.28, 0.36), 2.0); return m; } if (id == 6.0) return mNeon(vec3(0.30, 0.85, 1.0), 2.4); return mCrystal(vec3(0.06, 0.07, 0.18), vec3(0.46, 0.36, 0.56));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) { col += halo(ro, rd, t, vec3(0, 2.05, 0), 0.24, vec3(0.16, 0.60, 0.75)); col += vec3(1.0, 0.60, 0.42) * 0.16 * rays(uv, vec2(-0.85, 1.35), 0.55, 0.75, 4.0); embers(uv, 5.0, 5.0, 0.0030, vec2(0.0, 1.0), vec3(0.7, 1.5, 1.8), 3.0, col, z); }
