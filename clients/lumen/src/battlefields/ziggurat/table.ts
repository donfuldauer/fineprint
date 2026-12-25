// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { BufferGeometry, PlaneGeometry, Vector3 } from "three";
import { Sculpt, turned, worn } from "./kit/geo";

/** Table layout shared by the carving and the geometry, in world units. */
export const INNER = [8.6, 6.5] as const;
export const RIM = 0.62;
export const SIZE: [number, number] = [21, 17];
export const PADS: [number, number][] = [[-8.9, 3.4], [8.9, 3.4], [-8.9, -4.6], [8.9, -4.6]];

/** Height and masks: gold, faded paint, glow. */
export const CARVE = /* glsl */ `
  const int KEY[7] = int[7](255, 1, 125, 69, 93, 65, 127);
  float keyBit(vec2 q) {
    if (q.y < 0.0 || q.y > 6.0) return 0.0;
    int x = 7 - int(mod(q.x, 8.0));
    return float((KEY[int(q.y)] >> x) & 1);
  }
  float smoothBits4(float a, float b, float c, float d, vec2 f) { return mix(mix(a, b, f.x), mix(c, d, f.x), f.y); }
  /** Stepped key pattern. u runs along the band in key units, v is 0..7 across. */
  float key(vec2 u) {
    vec2 g = u - 0.5, i = floor(g), f = fract(g);
    return smoothstep(0.32, 0.68, smoothBits4(keyBit(i), keyBit(i + vec2(1, 0)), keyBit(i + vec2(0, 1)), keyBit(i + vec2(1, 1)), f));
  }
  float glyphBit(vec2 q, float seed) {
    if (q.x < 0.0 || q.x > 5.0 || q.y < 0.0 || q.y > 5.0) return 0.0;
    q.x = min(q.x, 5.0 - q.x);
    return step(0.42, hash1(q + seed * 13.0 + 200.0));
  }
  /** An invented, mirrored glyph in the unit square. */
  float glyph(vec2 c, float seed) {
    vec2 g = c * 6.0 - 0.5, i = floor(g), f = fract(g);
    return smoothstep(0.35, 0.65, smoothBits4(glyphBit(i, seed), glyphBit(i + vec2(1, 0), seed), glyphBit(i + vec2(0, 1), seed), glyphBit(i + vec2(1, 1), seed), f));
  }
  float ringLine(float r, float at, float w) { return line(r - at, w); }

  /** The sleeping sun: a face in relief, p in units of the boss radius. */
  float face(vec2 p) {
    float h = 0.55 * sqrt(max(0.0, 1.0 - dot(p, p) * 0.85));
    vec2 q = vec2(abs(p.x), p.y);
    float brow = seg(q, vec2(0.10, -0.26), vec2(0.46, -0.34)); brow = min(brow, seg(q, vec2(0.46, -0.34), vec2(0.66, -0.16)));
    h += 0.20 * smoothstep(0.10, 0.03, brow);
    float nose = seg(q, vec2(0.0, -0.30), vec2(0.0, 0.12)) - 0.055 - 0.05 * smoothstep(-0.2, 0.15, p.y);
    nose = min(nose, length(q - vec2(0.09, 0.13)) - 0.055);
    h += 0.30 * smoothstep(0.05, -0.03, nose);
    vec2 e = q - vec2(0.36, -0.08);
    float lid = length(e * vec2(1.0, 1.75)) - 0.21;
    h += 0.20 * smoothstep(0.05, -0.05, lid);
    h -= 0.22 * smoothstep(0.035, 0.01, abs(e.y - 0.035 + e.x * e.x * 1.4)) * step(abs(e.x), 0.19);
    float mouth = box(p - vec2(0.0, 0.42), vec2(0.24, 0.085)) - 0.05;
    h += 0.24 * smoothstep(0.05, -0.03, mouth);
    h -= 0.24 * smoothstep(0.03, 0.008, abs(p.y - 0.42 - 0.05 * cos(p.x * 9.0))) * step(abs(p.x), 0.25);
    float cheek = length(q - vec2(0.50, 0.26)) - 0.11;
    h += 0.12 * smoothstep(0.04, -0.04, cheek) - 0.10 * smoothstep(0.03, 0.0, abs(cheek + 0.055));
    float gem = max(abs(p.x) * 1.2 + abs(p.y + 0.60) - 0.17, 0.0);
    h += 0.22 * smoothstep(0.05, 0.0, gem);
    return h;
  }

  /** Slab joints: x distance to the joint, y slab id. */
  vec2 slabs(vec2 p) {
    float row = p.y / 1.62 + 0.18 * sin(p.x * 0.35 + 1.0), j = floor(row), fy = fract(row);
    float w = 2.6, x = p.x / w + hash1(vec2(j, 5.0)) * 3.0 + 0.05 * sin(p.y * 1.3), i = floor(x);
    float a = i + (hash1(vec2(i, j)) - 0.5) * 0.44, b = i + 1.0 + (hash1(vec2(i + 1.0, j)) - 0.5) * 0.44;
    float id = i;
    if (x < a) { b = a; a = i - 1.0 + (hash1(vec2(i - 1.0, j)) - 0.5) * 0.44; id = i - 1.0; }
    else if (x > b) { a = b; b = i + 2.0 + (hash1(vec2(i + 2.0, j)) - 0.5) * 0.44; id = i + 1.0; }
    float d = min(min(x - a, b - x) * w, min(fy, 1.0 - fy) * 1.62);
    return vec2(d, hash1(vec2(id, j) + 31.0));
  }

  vec4 carve(vec2 p) {
    float gold = 0.0, paint = 0.0, glow = 0.0, h = 0.0;
    vec2 wob = (vec2(fbm(p * 2.1, 3), fbm(p * 2.1 + 50.0, 3)) - 0.5) * 0.05;
    vec2 q = p + wob;
    float r = length(q), a = atan(q.y, q.x);
    float d = box(q, vec2(${INNER[0].toFixed(2)}, ${INNER[1].toFixed(2)}));
    vec2 pad = vec2(abs(q.x) - 8.9, q.y > -0.6 ? q.y - 3.4 : q.y + 4.6);
    float pr = length(pad), worn = smoothstep(0.30, 0.62, fbm(p * 0.55 + 4.0, 4));
    float keep = mix(0.45, 1.0, worn);

    // Flagstones under everything outside the disc.
    vec2 s = slabs(q);
    float field = smoothstep(4.98, 5.02, r) * step(d, -1.08);
    float joint = 1.0 - smoothstep(0.0, 0.05, s.x - 0.030 * fbm(p * 3.1 + 5.0, 3));
    h += field * ((s.y - 0.5) * 0.022 - joint * 0.048);

    // Feathered wings carved to both sides of the disc.
    float wing = abs(atan(q.y, abs(q.x)));
    float reach = 7.45 - 5.0 * wing * wing;
    if (r > 5.15 && r < reach && wing < 0.62) {
      float row = (r - 5.15) / 0.58, j = floor(row), v = fract(row);
      float c = wing * sign(q.y * q.x) * (9.0 + j) + 0.5 * mod(j, 2.0), f = fract(c) - 0.5;
      float tip = 1.0 - 1.9 * f * f - v;
      float feather = smoothstep(0.0, 0.16, tip) * (1.0 - 0.6 * v);
      float rib = line(f, 0.09) * smoothstep(0.02, 0.2, tip);
      h += (feather * 0.055 - rib * 0.030) * keep * smoothstep(0.62, 0.55, wing);
      paint = max(paint, (1.0 - feather) * 0.8 * smoothstep(0.62, 0.50, wing));
    }
    // Four small sun wheels fill the corners.
    vec2 cq = abs(q) - vec2(6.62, 4.52);
    float cr = length(cq), ca = atan(cq.y, cq.x);
    if (cr < 0.72) {
      h += raised(cr - 0.66, 0.05) * 0.03;
      h -= ringLine(cr, 0.55, 0.05) * 0.04 * keep;
      float spiral = sin(ca * 3.0 + cr * 17.0);
      h += smoothstep(-0.2, 0.3, spiral) * 0.035 * keep * raised(cr - 0.47, 0.03) * smoothstep(0.10, 0.16, cr);
      float dot_ = raised(cr - 0.11, 0.04); h += dot_ * 0.035; gold = max(gold, dot_);
      paint = max(paint, raised(cr - 0.47, 0.03) * smoothstep(0.2, -0.3, spiral) * 0.8);
    }

    // The great disc.
    if (r < 5.0) {
      float disc = raised(r - 4.94, 0.05);
      h += disc * 0.03;
      // Outer moulding, then the key ring.
      h -= ringLine(r, 4.72, 0.07) * 0.055;
      float kr = (4.62 - r) / 0.60;
      if (kr > 0.0 && kr < 1.0) {
        float k = key(vec2((a + 3.14159) / 6.28318 * 8.0 * 28.0, kr * 7.0));
        h += (k - 0.55) * 0.050 * keep; paint = max(paint, (1.0 - k) * 0.9);
      }
      h -= ringLine(r, 3.95, 0.06) * 0.05;
      gold = max(gold, ringLine(r, 3.83, 0.055)); h += ringLine(r, 3.83, 0.06) * 0.018;
      // Glyph ring: twenty invented signs.
      if (r > 2.92 && r < 3.72) {
        float n = 20.0, c = (a + 3.14159) / 6.28318 * n, i = floor(c), f = fract(c);
        vec2 cell = vec2((f - 0.5) * 6.28318 / n * r / 0.72 + 0.5, (r - 2.96) / 0.72);
        float plate_ = raised(box(cell - 0.5, vec2(0.50, 0.50)) - 0.02, 0.05);
        float g = glyph((cell - 0.5) / 0.86 + 0.5, i + 3.0) * plate_;
        h += plate_ * 0.020 - g * 0.050 * keep; paint = max(paint, g * 0.55); glow = max(glow, g);
        h -= (1.0 - plate_) * 0.02;
      }
      gold = max(gold, ringLine(r, 2.84, 0.05)); h += ringLine(r, 2.84, 0.055) * 0.018;
      // Rays, straight and waving in turn.
      if (r > 1.40 && r < 2.78) {
        float n = 16.0, c = (a + 3.14159) / 6.28318 * n, i = floor(c), t = (r - 1.40) / 1.32;
        float f = (fract(c) - 0.5) * 6.28318 / n * r;
        float wave = mod(i, 2.0) > 0.5 ? 0.085 * sin(t * 7.5) * t : 0.0;
        float w = mod(i, 2.0) > 0.5 ? 0.15 * (1.0 - t * 0.92) : 0.27 * (1.0 - t);
        float e = abs(f - wave) - w, ray = raised(e, 0.035);
        h += ray * 0.055 * keep - 0.012;
        float core = raised(e + 0.075, 0.02);
        h -= core * 0.022; gold = max(gold, core * step(0.5, 1.0 - mod(i, 2.0)));
        paint = max(paint, (1.0 - ray) * 0.95);
      }
      // Bead ring and the sleeping face.
      float bn = 40.0, bc = (fract((a + 3.14159) / 6.28318 * bn) - 0.5) * 6.28318 / bn * 1.31;
      h += raised(length(vec2(bc, r - 1.31)) - 0.062, 0.04) * 0.035;
      h -= ringLine(r, 1.18, 0.05) * 0.05;
      if (r < 1.14) { h += face(q / 1.14) * 0.16; }
      vec2 jewel = q / 1.14; float gem = abs(jewel.x) * 1.2 + abs(jewel.y + 0.60) - 0.15;
      gold = max(gold, raised(gem, 0.03));
    }

    // Border band with the stepped key.
    float across = abs(q.x) / ${INNER[0].toFixed(2)} > 0.0 && (abs(q.x) - ${INNER[0].toFixed(2)}) > (abs(q.y) - ${INNER[1].toFixed(2)}) ? q.y : q.x;
    if (d > -1.08 && d < 0.0 && pr > 1.02) {
      h -= line(d + 1.02, 0.07) * 0.05;
      float v = (-0.24 - d) / 0.66;
      vec2 corner = abs(q) - vec2(${INNER[0].toFixed(2)}, ${INNER[1].toFixed(2)}) + 0.57;
      if (v > 0.0 && v < 1.0) {
        if (max(-corner.x, -corner.y) < 0.36 && min(corner.x, corner.y) > -0.36) {
          float g = glyph(corner / 0.66 + 0.5, 91.0); h -= g * 0.045 * keep; glow = max(glow, g * 0.9); paint = max(paint, g * 0.5);
        } else {
          float k = key(vec2(across / 0.0943, v * 7.0));
          h += (k - 0.5) * 0.046 * keep; paint = max(paint, (1.0 - k) * 0.9);
        }
      }
      float g = line(d + 0.13, 0.055); gold = max(gold, g); h += g * 0.014;
    }
    // Stands for companions: spiral stones.
    if (pr < 0.98) {
      h += 0.02;
      h -= ringLine(pr, 0.70, 0.06) * 0.05; gold = max(gold, ringLine(pr, 0.80, 0.05));
      float sp = sin(atan(pad.y, pad.x) * 8.0); float petal = raised(abs(pr - 0.45) - 0.18 + 0.05 * sp, 0.04);
      h += petal * 0.02 * keep; paint = max(paint, (1.0 - petal) * raised(pr - 0.66, 0.02) * 0.7);
    }
    // Rim tops: one sign per block, framed.
    if (d >= 0.0 && pr > 0.98) {
      bool side = abs(q.x) - ${INNER[0].toFixed(2)} > abs(q.y) - ${INNER[1].toFixed(2)};
      float v = d / ${RIM.toFixed(2)};
      float pitch = side ? 1.45 : 18.44 / 14.0;
      float u = side ? (q.y + 3.5) / pitch : (q.x + 9.22) / pitch, i = floor(u);
      vec2 c = vec2((fract(u) - 0.5) * pitch, (v - 0.5) * ${RIM.toFixed(2)});
      if (v < 1.0) {
        float frame = box(c, vec2(pitch * 0.5 - 0.15, 0.20)); h -= raised(frame, 0.03) * 0.030;
        float g = glyph(vec2(c.x / 0.40 + 0.5, c.y / 0.40 + 0.5), i * 3.0 + (side ? 40.0 : 60.0) + sign(q.x + q.y) * 7.0);
        float bars = raised(abs(abs(c.x) - 0.36) - 0.035, 0.02) * raised(abs(c.y) - 0.13, 0.02);
        h += max(g, bars) * 0.042 * keep; glow = max(glow, g * 0.6);
        paint = max(paint, raised(frame, 0.03) * (1.0 - max(g, bars)) * 0.8);
      } else {
        // The folded front face carries a larger frieze.
        float y = abs(q.y) - ${(INNER[1] + RIM).toFixed(2)};
        float g = glyph(vec2(c.x / 0.62 + 0.5, (y - 0.12) / 0.5), i + 17.0) ; h -= g * 0.05; paint = max(paint, g * 0.6);
      }
    }

    // Age: broad undulation, cracks, pocks, moss cushions in the joints.
    vec3 c = cells(p * 0.42 + (fbm(p * 1.3, 4) - 0.5) * 0.8, 512.0);
    float crack = (1.0 - smoothstep(0.004, 0.022, c.y)) * smoothstep(0.52, 0.66, fbm(p * 0.5 + 20.0, 3));
    h -= crack * 0.045;
    float chip = smoothstep(0.64, 0.80, fbm(p * 1.7 + 70.0, 5)) * smoothstep(0.35, 0.65, fbm(p * 0.6 + 9.0, 3));
    h = mix(h, h * 0.35 - 0.028, chip);
    gold *= 1.0 - chip; glow *= 1.0 - chip;
    gold *= smoothstep(0.24, 0.42, fbm(p * 2.6 + 33.0, 4));
    h += (fbm(p * 5.0, 5) - 0.5) * 0.026 + (fbm(p * 22.0, 3) - 0.5) * 0.007;
    return vec4(h, gold, paint * (1.0 - chip), glow);
  }`;

export const PAINT = /* glsl */ `
  void paint(vec2 p, vec4 m, float cavity, float edge, float ao, out vec3 albedo, out float metal, out float rough, out vec3 glow) {
    float big = fbm(p * 0.45 + 2.0, 5), mid = fbm(p * 2.3 + 12.0, 5), fine = fbm(p * 17.0, 4);
    vec3 cool = vec3(0.108, 0.104, 0.090), warm = vec3(0.200, 0.156, 0.098), pale = vec3(0.30, 0.245, 0.165);
    albedo = mix(cool, warm, smoothstep(0.30, 0.68, big));
    albedo = mix(albedo, pale, smoothstep(0.52, 0.78, mid) * 0.42);
    vec2 s = slabs(p);
    float disc = 1.0 - smoothstep(4.9, 5.05, length(p));
    albedo *= mix(0.86 + 0.26 * s.y, 1.02, disc);
    albedo *= 0.80 + 0.40 * fine;
    // Paint survives in the recesses: brick red inside, verdigris outside.
    float r = length(p);
    vec3 red = vec3(0.235, 0.072, 0.036), teal = vec3(0.036, 0.120, 0.098);
    vec3 pigment = mix(red, teal, smoothstep(2.6, 3.0, r) * (1.0 - smoothstep(5.05, 5.1, r) * 0.45));
    albedo = mix(albedo, pigment, m.b * 0.72 * smoothstep(0.30, 0.55, fbm(p * 1.6 + 60.0, 4)));
    // Hand-painted wear: pale edges, warm dirt in the hollows.
    albedo = mix(albedo, albedo * vec3(0.40, 0.33, 0.25), cavity * 0.7);
    albedo = mix(albedo, pale * 1.25, edge * 0.55);
    float rim = max(abs(p.x) / 8.6, abs(p.y) / 6.5);
    vec2 pad = vec2(abs(p.x) - 8.9, p.y > -0.6 ? p.y - 3.4 : p.y + 4.6); if (length(pad) < 0.98) rim = 0.6;
    float moss = smoothstep(0.50, 0.70, fbm(p * 0.62 + 90.0, 5) * 0.62 + cavity * 0.24 + smoothstep(0.62, 1.05, rim) * 0.20 + (fine - 0.5) * 0.18 - edge * 0.2 - 0.02);
    vec3 green = mix(vec3(0.028, 0.050, 0.010), vec3(0.150, 0.190, 0.035), smoothstep(0.25, 0.8, fbm(p * 30.0, 3)) * (0.5 + mid));
    albedo = mix(albedo, green, moss * 0.88);
    metal = m.g * (1.0 - moss) * smoothstep(0.2, 0.6, m.g);
    vec3 gold = mix(vec3(0.62, 0.34, 0.09), vec3(0.86, 0.58, 0.20), mid) * (0.65 + 0.5 * fine);
    albedo = mix(albedo, gold, metal);
    rough = mix(mix(0.80, 0.60, smoothstep(0.4, 0.8, big)) - edge * 0.10, 0.97, moss);
    rough = mix(rough, 0.27 + 0.35 * fine, metal);
    // Phase runs around the ring, so light can chase through the signs.
    glow = vec3(m.a * (1.0 - moss * 0.8), fract(atan(p.y, p.x) / 6.28318 + 0.5), metal);
  }`;

type V3 = [number, number, number];
const flat = (p: Vector3): V3 => [p.x, p.z, 1];
/** Tops use the carving directly. Outer faces fold it over the edge. */
const fold = (top: number) => (p: Vector3, n: Vector3): V3 => {
  if (n.z > 0.8) return [p.x, INNER[1] + RIM + (top - p.y), 1];
  return [p.x, p.z, Math.max(0, Math.min(1, (n.y - 0.45) * 4))];
};

/** Bends a block around a vertical axis: x becomes the angle, z the radius. */
export function around(g: BufferGeometry, radius: number, angle: number): BufferGeometry {
  const pos = g.attributes.position, nor = g.attributes.normal;
  for (let i = 0; i < pos.count; i++) {
    const a = angle + pos.getX(i) / radius, r = radius + pos.getZ(i), nx = nor.getX(i), nz = nor.getZ(i);
    pos.setXYZ(i, Math.sin(a) * r, pos.getY(i), Math.cos(a) * r);
    nor.setXYZ(i, Math.cos(a) * nx + Math.sin(a) * nz, nor.getY(i), -Math.sin(a) * nx + Math.cos(a) * nz);
  }
  return g;
}

export function tableGeometry(): BufferGeometry {
  const s = new Sculpt(), white = 0xffffff, stone = 0x8d7a5b;
  const [ix, iz] = INNER;
  s.add(new PlaneGeometry(ix * 2 + 0.2, iz * 2 + 0.2, 12, 8), { rot: [-Math.PI / 2, 0, 0], color: white, carve: flat, vary: 0 });
  for (const [x, z] of PADS) s.add(turned([[0, 0.006], [0.5, 0.006], [0.93, 0.006], [0.97, -0.02], [1.0, -0.5]], 40), { at: [x, 0, z], color: white, carve: flat, vary: 0 });
  let seed = 1;
  const block = (w: number, h: number, d: number, at: V3, turnY = 0) => {
    const jitter = Math.sin(seed * 12.9) * 0.02;
    s.add(worn(w - 0.035, h, d, { r: 0.075, seed: seed++, chip: 0.55, seg: 2 }), {
      at, rot: [jitter * 0.6, turnY + jitter * 0.4, jitter * 0.8], color: stone, moss: 0.35, carve: fold(at[1] + h / 2), vary: 0.06,
    });
  };
  const top = 0.24, h = 0.95, y = top - h / 2;
  for (const z of [-1, 1]) for (let i = 0; i < 14; i++) {
    const w = 18.44 / 14;
    if (i === 0 || i === 13) continue;
    block(w, h, RIM, [-9.22 + w * (i + 0.5), y + Math.sin(seed * 7.1) * 0.012, z * (iz + RIM / 2)]);
  }
  for (const x of [-1, 1]) {
    for (let i = 0; i < 4; i++) block(RIM, h, 1.45, [x * (ix + RIM / 2), y + Math.sin(seed * 5.3) * 0.012, -3.5 + 1.45 * (i + 0.5)]);
    block(RIM, h, 1.5, [x * (ix + RIM / 2), y, 5.35]);
    for (const [px, pz] of PADS) if (px * x > 0) for (let i = 0; i < 7; i++) {
      const a = (i - 3) * 0.445 + (x * Math.PI) / 2;
      s.add(around(worn(0.5, h + 0.02, 0.34, { r: 0.07, seed: seed++, chip: 0.6, seg: 2 }), 1.13, a), {
        at: [px, y + Math.sin(seed * 3.7) * 0.015, pz], color: stone, carve: fold(top), moss: 0.4, vary: 0.08,
      });
    }
    // Corner stones stand proud, stepped like small shrines.
    for (const z of [-1, 1]) {
      const cx = x * (ix + 0.22), cz = z * (iz + 0.26);
      s.add(worn(1.16, 1.3, 1.16, { r: 0.09, seed: seed++, chip: 0.7, seg: 2 }), { at: [cx, -0.42 + 0.16, cz], color: stone, moss: 0.7 });
      s.add(worn(0.84, 0.24, 0.84, { r: 0.06, seed: seed++, chip: 0.7 }), { at: [cx, 0.48, cz], color: 0x9a8560, moss: 0.5 });
      s.add(worn(0.5, 0.2, 0.5, { r: 0.05, seed: seed++, chip: 0.7 }), { at: [cx, 0.68, cz], color: 0xa68f66, moss: 0.35 });
    }
  }
  // Foundation courses, seen from the low camera.
  for (let c = 0; c < 2; c++) for (let i = 0; i < 11; i++) for (const z of [-1, 1]) {
    const w = 19.4 / 11, grow = c * 0.3;
    s.add(worn(w - 0.03, 0.5, 0.7, { r: 0.07, seed: seed++, chip: 0.8, seg: 0 }), {
      at: [-9.7 + w * (i + 0.5) + (c ? 0.3 : 0), -0.95 - c * 0.46, z * (7.0 + grow)], color: 0x6f6148, moss: 0.8, ground: [-1.7, -0.5],
    });
  }
  for (const x of [-1, 1]) for (let i = 0; i < 8; i++)
    s.add(worn(0.8, 0.95, 1.72, { r: 0.08, seed: seed++, chip: 0.8, seg: 0 }), { at: [x * 9.3, -1.15, -6.1 + i * 1.74], color: 0x6f6148, moss: 0.9, ground: [-1.7, -0.4] });
  return s.build();
}
