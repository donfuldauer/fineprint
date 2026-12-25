// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { PlaneGeometry, Vector3, type BufferGeometry } from "three";
import { bar, plate, pointedArch, Sculpt, turned, worn } from "../ziggurat/kit/geo";
import { around, INNER, PADS, RIM } from "../ziggurat/table";

export const SIZE: [number, number] = [21, 17];

/** Height, iron, enamel, glow. Worn flags, a wrought rose window and a border of briars. */
export const CARVE = /* glsl */ `
  float vesica(vec2 p, float w, float h) {
    p = abs(p);
    float d = (h * h - w * w) / (2.0 * w), r = d + w;
    return (p.y * d > p.x * h + d * h) ? length(p - vec2(0.0, h)) : length(p + vec2(d, 0.0)) - r;
  }
  float foil(vec2 p, float n, float r, float q) {
    float a = atan(p.y, p.x), s = 6.28318 / n;
    a = mod(a + s * 0.5, s) - s * 0.5;
    return length(vec2(cos(a), sin(a)) * length(p) - vec2(r, 0.0)) - q;
  }
  /** A rose seen from above: five rings of cupped petals, each over the one outside it. 0..1 height. */
  float rose(vec2 p) {
    float h = 0.0;
    for (int k = 0; k < 5; k++) {
      float f = float(k), size = 1.0 - 0.185 * f, n = k == 4 ? 3.0 : 5.0, s = 6.28318 / n;
      float a = atan(p.y, p.x) + f * 2.0 + 0.3, b = mod(a + s * 0.5, s) - s * 0.5;
      vec2 q = vec2(cos(b), sin(b)) * length(p) - vec2(size * 0.50, 0.0);
      float d = length(q * vec2(1.0, 0.80 + 0.03 * f)) - size * 0.49;
      float body = smoothstep(0.02, -0.03, d);
      // Lips curl up at the rim and the throat falls away.
      float lip = smoothstep(-0.30 * size, -0.02, d);
      h = mix(h, 0.16 + 0.12 * f + 0.20 * lip - 0.08 * smoothstep(0.05, 0.0, abs(b) - 0.02) * (1.0 - lip), body);
      h -= 0.16 * smoothstep(0.075, 0.0, d) * (1.0 - body);
    }
    return max(h, 0.0);
  }
  vec2 slabs(vec2 p) {
    vec2 w = p + (vec2(fbm(p * 0.8, 3), fbm(p * 0.8 + 30.0, 3)) - 0.5) * 0.35;
    float j = floor(w.y / 1.18), fy = fract(w.y / 1.18);
    float x = w.x / 1.75 + hash1(vec2(j, 5.0)) * 3.0, i = floor(x), id = i;
    float a = i + (hash1(vec2(i, j)) - 0.5) * 0.5, b = i + 1.0 + (hash1(vec2(i + 1.0, j)) - 0.5) * 0.5;
    if (x < a) { b = a; a = i - 1.0 + (hash1(vec2(i - 1.0, j)) - 0.5) * 0.5; id = i - 1.0; }
    else if (x > b) { a = b; b = i + 2.0 + (hash1(vec2(i + 2.0, j)) - 0.5) * 0.5; id = i + 1.0; }
    return vec2(min(min(x - a, b - x) * 1.75, min(fy, 1.0 - fy) * 1.18), hash1(vec2(id, j) + 31.0));
  }
  /** Rain stands where the floor has sunk. */
  float flood(vec2 p) { return -0.115 + 0.150 * smoothstep(0.44, 0.74, fbm(p * 0.36 + vec2(61.0, 17.0), 4)); }

  void wire(inout float iron, inout float h, float d, float w) {
    float k = raised(abs(d) - w, 0.020);
    if (k > iron) iron = k;
    h = max(h, mix(h, 0.012 + 0.030 * sqrt(max(0.0, 1.0 - d * d / (w * w + 1e-4))), k));
  }

  vec4 carve(vec2 p) {
    float iron = 0.0, enamel = 0.0, glow = 0.0, h = 0.0;
    vec2 q = p + (vec2(fbm(p * 2.1, 3), fbm(p * 2.1 + 50.0, 3)) - 0.5) * 0.02;
    float r = length(q), a = atan(q.y, q.x), d = box(q, vec2(8.6, 6.5));
    vec2 pad = vec2(abs(q.x) - 8.9, q.y > -0.6 ? q.y - 3.4 : q.y + 4.6);
    float pr = length(pad);

    // Flags with rounded, foot-worn shoulders.
    vec2 s = slabs(q);
    float field = smoothstep(4.90, 4.94, r) * step(d, -1.06);
    h += field * ((s.y - 0.5) * 0.030 - 0.075 * (1.0 - smoothstep(0.0, 0.16, s.x)) - 0.04 * (1.0 - smoothstep(0.015, 0.04, s.x)));

    if (r < 4.92) {
      // The disc is laid from radial stones between the iron.
      float n = 24.0, c = (a / 6.28318 + 0.5) * n, f = abs(fract(c) - 0.5);
      float rad = (0.5 - f) * 6.28318 / n * r;
      float ringJoint = min(min(abs(r - 1.50), abs(r - 2.60)), abs(r - 3.70));
      h -= 0.040 * (1.0 - smoothstep(0.012, 0.05, min(rad, ringJoint)));
      h += (hash1(vec2(floor(c), floor(r / 1.1))) - 0.5) * 0.02;
      // Twelve lancets.
      float t = 6.28318 / 12.0, b = mod(a + t * 0.5, t) - t * 0.5, idx = mod(floor((a + t * 0.5) / t), 12.0);
      vec2 l = r * vec2(sin(b), cos(b));
      float lance = vesica(l - vec2(0.0, 2.72), 0.56, 1.24);
      float inner = vesica(l - vec2(0.0, 2.76), 0.27, 0.86);
      float pane = raised(lance + 0.09, 0.02);
      enamel = max(enamel, pane); h -= pane * 0.020;
      glow = max(glow, pane * (0.55 + 0.45 * raised(inner, 0.02)));
      wire(iron, h, lance, 0.060);
      wire(iron, h, max(inner, -pane + 0.5), 0.026);
      wire(iron, h, max(abs(l.x) - 0.004, -min(1.0, -lance * 8.0)) , 0.020 * step(lance, 0.0));
      // Trefoils in the shoulders between lancets.
      float b2 = mod(a, t) - t * 0.5; vec2 l2 = r * vec2(sin(b2), cos(b2)) - vec2(0.0, 3.98);
      float tre = foil(l2.yx, 3.0, 0.125, 0.135);
      float jewel = raised(tre + 0.035, 0.02);
      enamel = max(enamel, jewel); glow = max(glow, jewel); h -= jewel * 0.02;
      wire(iron, h, tre, 0.036);
      wire(iron, h, length(l2) - 0.40, 0.030);
      wire(iron, h, r - 4.46, 0.040);
      wire(iron, h, r - 4.84, 0.070);
      wire(iron, h, r - 1.46, 0.050);
      // Studs between the outer rings.
      float sb = (fract(c * 2.0) - 0.5) * 6.28318 / (n * 2.0) * 4.65;
      float stud = length(vec2(sb, r - 4.65)) - 0.075;
      float k = raised(stud, 0.02); iron = max(iron, k); h = max(h, mix(h, 0.035, k));
      // The heart is a carved stone rose.
      if (r < 1.38) { float ro = rose(q / 1.30); h = max(h, -0.03 + ro * 0.20); }
    }
    // Moons to the left and right of the rose.
    vec2 m = vec2(abs(q.x) - 6.35, q.y);
    float mr = length(m);
    if (mr < 1.05) {
      float quad = foil(m, 4.0, 0.42, 0.50);
      wire(iron, h, quad, 0.045);
      wire(iron, h, mr - 0.60, 0.026);
      float crescent = max(length(m) - 0.44, 0.40 - length(m - vec2(0.20, -0.06)));
      float k = raised(crescent, 0.02); enamel = max(enamel, k); glow = max(glow, k); h -= k * 0.018;
      wire(iron, h, crescent, 0.022);
    }
    // Corner quatrefoils with roses.
    vec2 cq = abs(q) - vec2(6.55, 4.45); float cr = length(cq);
    if (cr < 1.0) {
      wire(iron, h, foil(cq, 4.0, 0.32, 0.36), 0.040);
      h = max(h, -0.05 + rose(cq / 0.42) * 0.12 + step(0.42, cr) * -1.0);
    }

    // Briar border: two stems that cross, thorns, leaves and buds.
    if (d > -1.06 && d < 0.0 && pr > 1.02) {
      h -= 0.012;
      wire(iron, h, d + 1.02, 0.035);
      wire(iron, h, d + 0.12, 0.045);
      bool side = abs(q.x) - 8.6 > abs(q.y) - 6.5;
      float u = side ? q.y : q.x, v = d + 0.57, wave = sin(u * 3.30);
      float s1 = (v - 0.21 * wave) * 0.82, s2 = (v + 0.21 * wave) * 0.82;
      wire(iron, h, s1, 0.030);
      wire(iron, h, s2, 0.030);
      float cell = 3.14159 / 3.30, cu = mod(u, cell) - cell * 0.5;
      float sgn = mod(floor(u / cell), 2.0) * 2.0 - 1.0;
      vec2 lp = vec2(cu, v);
      float bud = length(lp) - 0.125;
      float ro = rose(lp / 0.13); h = max(h, mix(h, -0.01 + ro * 0.06, raised(bud, 0.02)));
      enamel = max(enamel, raised(bud, 0.02) * 0.999); glow = max(glow, raised(bud, 0.02) * 0.7);
      for (int i = 0; i < 2; i++) {
        float e = i == 0 ? 1.0 : -1.0;
        vec2 t = lp - vec2(0.30 * e, 0.29 * e * sgn * e); t = turn(0.9 * e * sgn) * t;
        float leaf = vesica(t.yx, 0.045, 0.125); float k = raised(leaf, 0.015);
        iron = max(iron, k); h = max(h, mix(h, 0.028 - 0.02 * smoothstep(0.012, 0.0, abs(t.y)), k));
      }
    }
    if (pr < 0.98) {
      h += 0.01; wire(iron, h, pr - 0.86, 0.045);
      wire(iron, h, foil(pad, 6.0, 0.40, 0.21), 0.030); wire(iron, h, pr - 0.17, 0.028);
      float jewel = raised(pr - 0.12, 0.02); enamel = max(enamel, jewel); glow = max(glow, jewel);
    }
    // Kerb: blind arcade on top, folded over the front.
    if (d >= 0.0 && pr > 0.98) {
      bool side = abs(q.x) - 8.6 > abs(q.y) - 6.5;
      float pitch = side ? 1.45 : 18.44 / 14.0, u = side ? (q.y + 3.5) / pitch : (q.x + 9.22) / pitch;
      float x = (fract(u) - 0.5) * pitch;
      if (d < ${RIM.toFixed(2)}) {
        float sx = mod(x + pitch * 0.5, pitch / 3.0) - pitch / 6.0;
        float arch = vesica(vec2(sx, d - 0.31), 0.13, 0.20); h -= raised(arch, 0.03) * 0.040;
        h += raised(abs(arch) - 0.018, 0.015) * 0.016;
      } else {
        float y = (side ? abs(q.x) - 8.6 : abs(q.y) - 6.5) - ${RIM.toFixed(2)};
        float arch = vesica(vec2(x, max(y, 0.36) - 0.36), 0.36, 0.30); if (y > 0.36) arch = abs(x) - 0.36;
        arch = max(arch, y - 0.78);
        h -= raised(arch, 0.03) * 0.06; float f = foil(vec2(x, y - 0.42), 3.0, 0.10, 0.10); h += raised(abs(f) - 0.02, 0.02) * 0.04;
      }
    }

    // Age.
    vec3 c = cells(p * 0.5 + (fbm(p * 1.3, 4) - 0.5) * 0.8, 512.0);
    float crack = (1.0 - smoothstep(0.004, 0.020, c.y)) * smoothstep(0.54, 0.66, fbm(p * 0.5 + 20.0, 3));
    h -= crack * 0.040 * (1.0 - iron);
    float chip = smoothstep(0.66, 0.80, fbm(p * 1.9 + 70.0, 5)) * (1.0 - iron) * (1.0 - enamel);
    h -= chip * 0.030;
    h += ((fbm(p * 4.6, 5) - 0.5) * 0.030 + (fbm(p * 24.0, 3) - 0.5) * 0.008) * (1.0 - 0.7 * max(iron, enamel));
    float level = flood(p);
    h = d < -0.02 ? max(h, level + (fbm(p * 1.1, 2) - 0.5) * 0.0015) : h;
    return vec4(h, iron, enamel, glow);
  }`;

export const PAINT = /* glsl */ `
  void paint(vec2 p, vec4 m, float cavity, float edge, float ao, out vec3 albedo, out float metal, out float rough, out vec3 glow) {
    float big = fbm(p * 0.45 + 2.0, 5), mid = fbm(p * 2.3 + 12.0, 5), fine = fbm(p * 17.0, 4), r = length(p);
    vec3 cool = vec3(0.066, 0.070, 0.092), warm = vec3(0.118, 0.100, 0.104), pale = vec3(0.205, 0.190, 0.205);
    albedo = mix(cool, warm, smoothstep(0.32, 0.66, big));
    albedo = mix(albedo, pale, smoothstep(0.50, 0.80, mid) * 0.38);
    vec2 s = slabs(p);
    albedo *= mix(0.72 + 0.56 * s.y, 1.0, 1.0 - smoothstep(4.85, 4.95, r));
    albedo *= 0.78 + 0.44 * fine;
    albedo = mix(albedo, albedo * vec3(0.42, 0.38, 0.40), cavity * 0.8);
    albedo = mix(albedo, pale * 1.3, edge * 0.5);
    // Moss and rust in the joints.
    float moss = smoothstep(0.55, 0.75, fbm(p * 0.8 + 90.0, 5) * 0.7 + cavity * 0.3) * (1.0 - m.g) * (1.0 - m.b);
    albedo = mix(albedo, vec3(0.040, 0.052, 0.022) * (0.5 + 1.2 * fine), moss * 0.75);
    rough = 0.68 - 0.18 * smoothstep(0.4, 0.8, big) - edge * 0.12 + moss * 0.25;
    // Standing rain.
    float level = flood(p), wet = (1.0 - smoothstep(0.0006, 0.0060, m.r - level)) * step(box(p, vec2(8.6, 6.5)), -0.02);
    float damp = 1.0 - smoothstep(0.004, 0.050, m.r - level);
    albedo *= 1.0 - 0.42 * damp;
    rough = mix(rough, 0.34, damp * 0.7);
    rough = mix(rough, 0.055, wet);
    metal = 0.0;
    // Enamel: garnet and violet glass, crazed with age.
    float en = m.b * smoothstep(0.18, 0.34, fbm(p * 1.9 + 60.0, 4));
    float alt = mod(floor((atan(p.y, p.x) + 0.2618) / 0.5236), 2.0);
    vec3 garnet = vec3(0.095, 0.009, 0.018), violet = vec3(0.036, 0.022, 0.085), blue = vec3(0.016, 0.036, 0.085);
    vec3 glass = r > 1.4 && r < 4.9 ? mix(garnet, violet, alt) : garnet;
    if (r > 3.72 && r < 4.44) glass = blue;
    if (r > 5.0 && abs(p.y) < 1.1 && abs(p.x) < 7.5) glass = vec3(0.17, 0.17, 0.24);
    glass *= 0.45 + 1.0 * mid; glass = mix(glass, vec3(dot(glass, vec3(0.33))), 0.18);
    albedo = mix(albedo, glass, en);
    rough = mix(rough, 0.13 + 0.16 * fine, en * (1.0 - wet));
    // Iron: nearly black, rubbed bright on its back.
    float ir = smoothstep(0.35, 0.7, m.g) * (1.0 - wet);
    metal = ir;
    vec3 steel = mix(vec3(0.120, 0.105, 0.110), vec3(0.36, 0.33, 0.33), smoothstep(0.35, 0.8, mid) * 0.6 + edge * 0.5);
    steel = mix(steel, vec3(0.24, 0.095, 0.045), smoothstep(0.60, 0.78, fbm(p * 5.0 + 8.0, 4)) * 0.7);
    albedo = mix(albedo, steel, ir);
    rough = mix(rough, 0.33 + 0.30 * fine, ir);
    // Rose heart keeps a breath of red.
    if (r < 1.38) albedo = mix(albedo, vec3(0.135, 0.034, 0.044) * (0.6 + 0.9 * mid), 0.75 * (1.0 - wet));
    glow = vec3(m.a * mix(0.35, 1.0, en), glass.r > glass.b ? 0.1 : (glass.g > 0.05 ? 0.9 : 0.5), wet);
  }`;

type V3 = [number, number, number];
const flat = (p: Vector3): V3 => [p.x, p.z, 1];
const fold = (top: number) => (p: Vector3, n: Vector3): V3 =>
  n.z > 0.8 ? [p.x, INNER[1] + RIM + (top - p.y), 1] : [p.x, p.z, Math.max(0, Math.min(1, (n.y - 0.45) * 4))];

const STONE = 0x6d6a7c, IRON = 0x4b474d;

export function tableGeometry(): BufferGeometry {
  const s = new Sculpt(), [ix, iz] = INNER;
  s.add(new PlaneGeometry(ix * 2 + 0.2, iz * 2 + 0.2, 12, 8), { rot: [-Math.PI / 2, 0, 0], carve: flat, vary: 0 });
  for (const [x, z] of PADS) s.add(turned([[0, 0.006], [0.93, 0.006], [0.97, -0.02], [1.0, -0.5]], 40), { at: [x, 0, z], carve: flat, vary: 0 });
  let seed = 900;
  const top = 0.2, h = 0.92, y = top - h / 2, w = 18.44 / 14;
  const block = (bw: number, d: number, at: V3) => s.add(worn(bw - 0.028, h, d, { r: 0.055, seed: seed++, chip: 0.45, seg: 2 }), { at, color: STONE, carve: fold(at[1] + h / 2), vary: 0.08 });
  for (const z of [-1, 1]) for (let i = 1; i < 13; i++) block(w, RIM, [-9.22 + w * (i + 0.5), y + Math.sin(seed * 7.1) * 0.008, z * (iz + RIM / 2)]);
  for (const x of [-1, 1]) {
    for (let i = 0; i < 4; i++) block(RIM, 1.45, [x * (ix + RIM / 2), y + Math.sin(seed * 5.3) * 0.008, -3.5 + 1.45 * (i + 0.5)]);
    block(RIM, 1.5, [x * (ix + RIM / 2), y, 5.35]);
    for (const [px, pz] of PADS) if (px * x > 0) {
      for (let i = 0; i < 7; i++) s.add(around(worn(0.5, h + 0.02, 0.34, { r: 0.05, seed: seed++, chip: 0.5, seg: 2 }), 1.13, (i - 3) * 0.445 + (x * Math.PI) / 2), { at: [px, y, pz], color: STONE, carve: fold(top), vary: 0.1 });
      // A little iron fence crowns each stand.
      for (let i = 0; i < 9; i++) {
        const a = (i - 4) * 0.35 + (x * Math.PI) / 2, r = 1.13, at: V3 = [px + Math.sin(a) * r, top, pz + Math.cos(a) * r];
        s.add(turned([[0.016, 0], [0.016, 0.24], [0.045, 0.27], [0.02, 0.30], [0.05, 0.35], [0.001, 0.47]], 6), { at, color: IRON, metal: 1 });
      }
      const rail: V3[] = [];
      for (let i = 0; i <= 12; i++) { const a = -1.42 + (i / 12) * 2.84 + (x * Math.PI) / 2; rail.push([px + Math.sin(a) * 1.13, top + 0.17, pz + Math.cos(a) * 1.13]); }
      s.add(tube(rail, 0.018), { color: IRON, metal: 1 });
    }
    // Corner piers with a gabled cap and a pinnacle.
    for (const z of [-1, 1]) {
      const cx = x * (ix + 0.22), cz = z * (iz + 0.26);
      s.add(worn(1.12, 1.2, 1.12, { r: 0.06, seed: seed++, seg: 2 }), { at: [cx, -0.36, cz], color: STONE });
      s.add(worn(0.96, 0.12, 0.96, { r: 0.04, seed: seed++ }), { at: [cx, 0.3, cz], color: 0x837f92 });
      for (let i = 0; i < 4; i++) {
        const g = plate(pointedArch(0.5, 0.12), 0.08, 0.015, 5);
        s.add(g, { at: [cx + Math.sin((i * Math.PI) / 2) * 0.3, 0.34, cz + Math.cos((i * Math.PI) / 2) * 0.3], rot: [0, (i * Math.PI) / 2, 0], color: 0x7a7688 });
      }
      s.add(turned([[0.36, 0], [0.24, 0.3], [0.10, 0.66], [0.13, 0.70], [0.05, 0.76], [0.09, 0.84], [0.001, 0.98]], 8), { at: [cx, 0.34, cz], rot: [0, Math.PI / 8, 0], color: STONE });
    }
  }
  for (let c = 0; c < 2; c++) for (let i = 0; i < 10; i++) for (const z of [-1, 1])
    s.add(worn(1.9, 0.5, 0.7, { r: 0.05, seed: seed++, seg: 0 }), { at: [-8.7 + 1.94 * i + (c ? 0.4 : 0), -0.95 - c * 0.46, z * (7.0 + c * 0.3)], color: 0x55525f, ground: [-1.8, -0.5] });
  for (const x of [-1, 1]) for (let i = 0; i < 8; i++) s.add(worn(0.8, 0.95, 1.72, { r: 0.05, seed: seed++, seg: 0 }), { at: [x * 9.25, -1.15, -6.1 + i * 1.74], color: 0x55525f, ground: [-1.8, -0.4] });
  return s.build();
}
const tube = (points: V3[], radius: number) => bar(points, radius, 24, 5);
