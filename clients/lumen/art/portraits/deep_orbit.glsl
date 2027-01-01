// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Deep Orbit: a calm astronaut in a round glass helmet, with a ringed planet behind.
//@ focus 0.5 0.41 0.36
//@ exposure 1.0
//@ contrast 0.45
//@ vignette 0.65
//@ ink 0.6
//@ brush 0.7
#define STEPS 180
#define STEPK 0.8

const vec3 HC = vec3(0.0, 0.05, 0.0);   // head
const float HS = 1.08;
const vec3 BC = vec3(0.0, 0.18, 0.05);  // glass bubble
const float BR = 1.72;

void scene() {
  S.ro = vec3(0.0, -0.55, 12.0); S.ta = vec3(0.0, -0.55, 0.0); S.focal = 3.25; S.far = 40.0;
  S.keyDir = normalize(vec3(-0.65, 0.45, 0.62)); S.keyCol = vec3(2.5, 1.85, 1.45); S.keySoft = 0.14;
  S.rimDir = normalize(vec3(0.80, 0.25, -0.50)); S.rimCol = vec3(0.6, 1.4, 3.0);
  S.skyCol = vec3(0.12, 0.14, 0.28); S.groundCol = vec3(0.14, 0.07, 0.04); S.ao = 0.28; S.fog = 0.0;
  S.lp[0] = vec3(1.4, -0.7, 2.0); S.lc[0] = vec3(1.0, 0.55, 0.25); S.lr[0] = 0.8;
}

vec3 sky(vec3 rd) {
  vec2 u = rd.xy / max(-rd.z, 0.2) * 3.25;
  vec3 c = mix(vec3(0.006, 0.010, 0.040), vec3(0.020, 0.012, 0.070), smoothstep(0.8, -0.6, u.y));
  c += nebula(rd, vec3(0.006, 0.030, 0.090), vec3(0.040, 0.008, 0.070), vec3(0.03, 0.07, 0.12), 4.0) * 0.7;
  c += stars(rd, 0.9) * 1.3;
  // ringed planet, high on the right
  vec2 e = u - vec2(0.36, 0.52); float R = 0.26, l = length(e);
  vec2 q = rot(0.38) * e; float rr = length(vec2(q.x, q.y / 0.27));
  float ring = smoothstep(0.31, 0.32, rr) * smoothstep(0.53, 0.52, rr);
  vec3 rc = mix(vec3(0.75, 0.45, 0.22), vec3(0.95, 0.80, 0.55), noise2(vec2(rr * 70.0, 1.0))) * (0.55 + 0.45 * step(0.035, abs(rr - 0.42)));
  if (l < R) {
    vec3 n = vec3(e / R, sqrt(max(0.0, 1.0 - l * l / (R * R))));
    float band = fbm2(vec2(q.y * 22.0 + 1.2 * fbm2(q * 9.0, 3), 3.0), 4);
    vec3 pc = mix(vec3(0.55, 0.16, 0.08), vec3(0.95, 0.58, 0.26), smoothstep(0.35, 0.65, band));
    float li = smoothstep(-0.25, 0.85, dot(n, normalize(vec3(-0.65, 0.35, 0.65))));
    c = pc * (0.05 + 0.85 * li) + vec3(0.25, 0.4, 0.9) * pow(1.0 - n.z, 3.0) * 0.5;
  }
  if (ring > 0.0 && (l > R || q.y < 0.0)) c = mix(c, rc * 0.75, ring * 0.85);
  c += vec3(0.16, 0.07, 0.03) * exp(-sq(l - R) * 60.0) * step(R, l);
  return c;
}

vec3 headSpace(vec3 p) { vec3 q = p - HC; q.xz = rot(0.12) * q.xz; q.xy = rot(0.04) * q.xy; return q / HS; }

float headShape(vec3 h) {
  vec3 a = vec3(abs(h.x), h.yz);
  float d = ellipsoid(h - vec3(0, 0.12, -0.06), vec3(0.80, 0.94, 0.90));
  d = smin(d, ellipsoid(h - vec3(0, -0.34, 0.13), vec3(0.60, 0.66, 0.68)), 0.30);
  d = smin(d, ball(a - vec3(0.38, -0.24, 0.46), 0.25), 0.22);
  d = smin(d, ball(h - vec3(0, -0.83, 0.56), 0.15), 0.18);
  d = smax(d, -ellipsoid(a - vec3(0.32, 0.01, 0.88), vec3(0.25, 0.17, 0.22)), 0.10);
  // nose and lips
  d = smin(d, limb(h, vec3(0, 0.05, 0.75), vec3(0, -0.24, 0.93), 0.052, 0.085), 0.11);
  d = smin(d, ball(a - vec3(0.085, -0.28, 0.84), 0.065), 0.07);
  d = smin(d, limb(a, vec3(0.0, -0.488, 0.815), vec3(0.21, -0.452, 0.72), 0.050, 0.018), 0.045);
  d = smin(d, limb(a, vec3(0.0, -0.572, 0.785), vec3(0.14, -0.540, 0.725), 0.052, 0.020), 0.06);
  // ears
  return smin(d, ellipsoid(a - vec3(0.80, -0.08, -0.05), vec3(0.10, 0.22, 0.14)), 0.06);
}

// 0 white suit, 1 orange, 2 metal, 3 skin, 4 eye, 6 hair, 7 cap, 8 lamp cyan, 9 lamp amber, 10 dark
vec4 map(vec3 p) {
  vec4 r = O(1e3, 0.0); float d;
  vec3 h = headSpace(p), a = vec3(abs(h.x), h.yz);
  float bd = ball(h, 1.3);
  if (bd > 0.15) r = O(bd * HS, 3.0);
  else {
    // lids: a shell over each eye with an almond opening, the upper one a little low for calm
    vec3 e = a - vec3(0.32, 0.015, 0.615);
    float open_ = 0.092 * (1.0 - sq(e.x / 0.185));
    float lid = max(ball(e, 0.205), min(open_ - e.y - 0.004, e.y + open_ * 0.86));
    r = O(smin(headShape(h), lid, 0.07) * HS * 0.85, 3.0);
    r = U(r, O(limb(h, vec3(0, -0.4, -0.1), vec3(0, -1.35, -0.18), 0.36, 0.40) * HS, 3.0));
    r = U(r, O(ball(e, 0.185) * HS, 4.0));
    // short dark hair showing under the cap
    d = ellipsoid(h - vec3(0, 0.17, -0.10), vec3(0.855, 0.975, 0.92));
    d = max(d, -(h.y - 0.64 + 0.30 * sq(h.x) + 0.55 * sat(-h.z + 0.25)));
    r = U(r, O(d * HS, 6.0));
    // comms cap
    d = ellipsoid(h - vec3(0, 0.22, -0.14), vec3(0.92, 1.00, 0.98));
    d = max(d, -(h.y - 0.76 + 0.22 * sq(h.x) + 0.95 * sat(0.55 - h.z)));
    r = U(r, O(d * HS, 7.0));
    r = U(r, O(cyl((a - vec3(0.86, -0.05, -0.08)).yxz, 0.30, 0.09, 0.07) * HS, 0.0));
    r = U(r, O(cyl((a - vec3(0.96, -0.05, -0.08)).yxz, 0.16, 0.05, 0.04) * HS, 1.0));
    r = U(r, O(tube(h, vec3(-0.92, -0.18, 0.05), vec3(-1.00, -0.82, 0.50), vec3(-0.62, -0.74, 0.76), 0.030, 0.026) * HS, 2.0));
    r = U(r, O(ellipsoid(h - vec3(-0.62, -0.74, 0.76), vec3(0.085, 0.060, 0.060)) * HS, 10.0));
  }
  // the helmet seat behind the neck and the locking ring
  vec3 c = p - vec3(0, -1.46, 0.0); c.yz = rot(-0.20) * c.yz;
  r = U(r, O(torus(c, 1.08, 0.17), 2.0));
  r = U(r, O(torus(c - vec3(0, -0.20, 0), 1.17, 0.13), 1.0));
  { float id; vec2 k = polar(c.xz, 20.0, id); r = U(r, O(ball(vec3(k.x - 1.25, c.y - 0.005, k.y), 0.060), mod(id, 2.0) < 0.5 ? 9.0 : 10.0)); }
  r = U(r, O(cyl(c - vec3(0, -0.18, 0), 0.95, 0.08, 0.03), 10.0));
  // suit
  vec3 b = vec3(abs(p.x), p.y, p.z);
  d = ellipsoid(p - vec3(0, -3.30, -0.25), vec3(1.75, 1.75, 1.05));
  d = smin(d, limb(b, vec3(0.9, -2.25, -0.3), vec3(2.05, -2.90, -0.35), 0.52, 0.68), 0.35);
  d = smin(d, limb(b, vec3(2.05, -2.90, -0.35), vec3(2.35, -4.4, -0.3), 0.68, 0.55), 0.2);
  r = U(r, O(d, 0.0));
  r = U(r, O(max(d - 0.035, abs(b.x - 1.72 - 0.25 * (p.y + 3.0)) - 0.15), 1.0));
  r = U(r, O(box(p - vec3(0, -2.62, 0.75), vec3(0.62, 0.36, 0.16), 0.12), 1.0));
  for (int i = 0; i < 3; i++) r = U(r, O(ball(p - vec3(-0.30 + 0.30 * float(i), -2.60, 0.90), 0.085), i == 1 ? 9.0 : 8.0));
  r = U(r, O(tube(p, vec3(-0.6, -2.7, 0.78), vec3(-1.5, -2.9, 1.15), vec3(-1.25, -4.2, 0.75), 0.13, 0.13), 2.0));
  return r;
}

float detail(vec3 p, float id, vec3 n) {
  if (id == 0.0) return 0.016 * fbm(p * 5.0, 4) - 0.014 * smoothstep(0.035, 0.005, abs(rep(p.y + 0.25 * abs(p.x), 0.52)));
  if (id == 6.0) return 0.035 * fbm(p * 22.0, 3);
  if (id == 7.0) return -0.012 * smoothstep(0.03, 0.005, abs(abs(headSpace(p).x) - 0.30));
  return 0.0;
}

Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 h = headSpace(p), a = vec3(abs(h.x), h.yz);
  vec3 skin = vec3(0.24, 0.120, 0.072);
  if (id == 0.0) { Mat m = mCloth(p, vec3(0.62, 0.60, 0.62)); m.rough = 0.6; return m; }
  if (id == 1.0) { Mat m = mat(vec3(0.85, 0.20, 0.015), 0.42); return m; }
  if (id == 2.0) return mSteel(p, vec3(0.55, 0.52, 0.55));
  if (id == 3.0) {
    Mat m = mSkin(skin); m.ink = 0.25;
    float lip = smoothstep(1.15, 0.85, length((h.xy - vec2(0, -0.528)) / vec2(0.235, 0.092))) * step(0.5, h.z);
    m.col = mix(m.col, vec3(0.24, 0.062, 0.050), lip * 0.65);
    m.col = mix(m.col, vec3(0.06, 0.015, 0.012), smoothstep(0.022, 0.006, abs(h.y + 0.530 - 1.5 * sq(h.x))) * step(a.x, 0.19) * step(0.6, h.z));
    // brows
    float brow = abs(h.y - 0.255 - 0.09 * a.x + 0.30 * sq(a.x - 0.36)) - 0.038 * (1.0 - sat((a.x - 0.36) * 2.2));
    m.col = mix(m.col, vec3(0.022, 0.010, 0.008), smoothstep(0.016, -0.008, brow) * step(0.10, a.x) * step(a.x, 0.60) * step(0.5, h.z));
    m.col = mix(m.col, vec3(0.40, 0.11, 0.06), 0.35 * exp(-sq(length(a.xy - vec2(0.42, -0.27)) / 0.17)));
    { vec3 e = a - vec3(0.32, 0.015, 0.615); float open_ = 0.092 * (1.0 - sq(e.x / 0.185)); m.col = mix(m.col, vec3(0.018, 0.007, 0.005), smoothstep(0.034, 0.014, abs(e.y - open_ - 0.006)) * smoothstep(0.20, 0.16, abs(e.x)) * step(0.5, h.z)); }
    return m;
  }
  if (id == 4.0) {
    vec2 e = vec2(a.x - 0.32, h.y - 0.012);
    e.x *= sign(h.x);
    float l = length(e);
    vec3 c = vec3(0.62, 0.55, 0.52);
    c = mix(c, vec3(0.13, 0.050, 0.012), smoothstep(0.098, 0.088, l));
    c = mix(c, vec3(0.006, 0.003, 0.003), smoothstep(0.052, 0.042, l));
    Mat m = mat(c, 0.3); m.emi = vec3(1.5) * smoothstep(0.030, 0.016, length(e - vec2(-0.035, 0.035))) + c * 0.10; m.ink = 0.2; m.bump = 0.0; return m;
  }
  if (id == 6.0) { Mat m = mat(vec3(0.016, 0.008, 0.006), 0.6); m.sheen = 0.5; return m; }
  if (id == 7.0) { Mat m = mCloth(p, vec3(0.70, 0.67, 0.66)); m.col = mix(m.col, vec3(0.80, 0.19, 0.015), step(a.x, 0.17)); return m; }
  if (id == 8.0) return mNeon(vec3(0.10, 0.80, 1.0), 2.2);
  if (id == 9.0) return mNeon(vec3(1.0, 0.45, 0.06), 2.5);
  return mat(vec3(0.035, 0.035, 0.055), 0.45);
}

// The glass bubble, painted over the scene so that the face shows through it.
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  vec3 o = ro - BC; float b = dot(o, rd), c = dot(o, o) - BR * BR, D = b * b - c;
  float miss = length(cross(o, rd)) - BR;
  col += vec3(0.08, 0.22, 0.50) * exp(-sq(miss / 0.05)) * 0.35 * step(0.0, miss) * step(-b - 1.0, t);
  if (D < 0.0) return;
  float th = -b - sqrt(D); if (th > t) return;
  vec3 n = (o + rd * th) / BR;
  float f = 1.0 - sat(dot(n, -rd));
  vec3 tint = mix(vec3(0.20, 0.55, 1.0), vec3(1.0, 0.55, 0.12), smoothstep(0.35, -0.45, n.x - n.y * 0.4));
  col = col * mix(vec3(1.0), vec3(1.04, 0.98, 0.90), 0.5) + tint * (0.65 * pow(f, 2.6));
  col += vec3(0.6, 0.8, 1.0) * 0.55 * smoothstep(0.90, 0.985, f);
  // gold-tinted reflection sweeping over the top left, clear of the eyes
  float arc = length(n.xy - vec2(0.12, -0.14));
  float sweep = smoothstep(0.75, 0.80, arc) * smoothstep(0.98, 0.90, arc) * smoothstep(0.0, 0.35, -n.x * 0.5 + n.y - 0.18) * step(n.x, 0.25);
  col = mix(col, col * vec3(1.15, 0.90, 0.45) + vec3(0.75, 0.42, 0.06), sweep * 0.55);
  col += vec3(1.4, 1.25, 0.95) * smoothstep(1.0, 0.75, length((rot(-0.75) * (n.xy - vec2(-0.52, 0.56))) / vec2(0.17, 0.055)));
  col += vec3(1.2, 1.1, 0.9) * smoothstep(0.035, 0.022, length(n.xy - vec2(-0.69, 0.33)));
  col += vec3(0.25, 0.55, 1.0) * 0.30 * smoothstep(0.05, 0.0, abs(length(n.xy) - 0.86)) * smoothstep(0.15, 0.7, n.x * 0.8 - n.y * 0.6);
}
