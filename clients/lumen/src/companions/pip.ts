// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Color, Vector3 } from "three";
import type { CompanionInfo, Sound, StageContext } from "../contracts";
import { hop, hops, mix, SCRIPT, span, type Performance, type Pose } from "./acting";
import { eyeGeometry, eyeMaterial, toyMaterial } from "./materials";
import { Performer } from "./performer";
import { Rig, Spring, Whip } from "./rig";
import { Assembly, baked, leaf, pillow, Sculpt, smin, type Baked, type Paint, type V3 } from "./sculpt";

const PETALS = 7;
const BLOOM: V3 = [0.015, 1.36, 0.0];

function skeleton(): Rig {
  const r = new Rig().add("root", null, [0, 0, 0]).add("body", "root", [0, 0.2, 0]).add("head", "body", [0, 0.6, 0.0]);
  for (const [s, n] of [[1, "L"], [-1, "R"]] as const) {
    r.add("foot" + n, "root", [s * 0.17, 0.08, 0.05]).add("shoulder" + n, "body", [s * 0.3, 0.52, 0.02]).add("hand" + n, "root", [s * 0.43, 0.27, 0.1])
      .add("leaf" + n + "0", "head", [s * 0.06, 1.17, -0.02]).add("leaf" + n + "1", "leaf" + n + "0", [s * 0.28, 1.31, -0.04]).add("leaf" + n + "2", "leaf" + n + "1", [s * 0.48, 1.33, -0.05]);
  }
  r.add("stem0", "head", [0, 1.14, -0.01]).add("stem1", "stem0", [0.02, 1.26, -0.02]).add("bloom", "stem1", BLOOM);
  for (let i = 0; i < PETALS; i++) {
    const a = petal(i);
    r.add("petal" + i, "bloom", [BLOOM[0] + Math.cos(a) * 0.052, BLOOM[1] - 0.012, BLOOM[2] + Math.sin(a) * 0.052]);
  }
  return r;
}
const petal = (i: number) => (i / PETALS) * Math.PI * 2 + Math.PI / 2;

// Masks: x moss, y petal or leaf (2 petal, 1 leaf, 3 heart of the flower), z across, w along.
const STONE: Omit<Paint, "bone"> = { color: 0x8b8375, rough: 0.82 };
const MOSS: Omit<Paint, "bone"> = { color: 0x4f7d22, rough: 0.95, mask: [1, 0, 0, 0] };
const STEM: Omit<Paint, "bone"> = { color: 0x5b8f2c, rough: 0.6, mask: [0, 0.4, 0, 0] };

function sculptGolem(rig: Rig): Baked {
  const a = new Assembly(rig);
  a.shade = 0.95;
  const s = new Sculpt();
  s.boulder([0, 0.36, 0], [0.31, 0.27, 0.265], 11, { ...STONE, bone: "body" }, { soft: 0.05 });
  // Moss creeping up from the hips and over the shoulders.
  for (const [x, n] of [[1, "L"], [-1, "R"]] as const) {
    s.boulder([x * 0.17, 0.1, 0.05], [0.135, 0.11, 0.17], 20 + x, { ...STONE, bone: "foot" + n }, { k: 0.012 });
    s.blob([x * 0.27, 0.52, 0.0], [0.115, 0.085, 0.12], { ...MOSS, bone: "shoulder" + n }, { k: 0.04 });
    s.limb([x * 0.3, 0.5, 0.02], [x * 0.4, 0.36, 0.07], 0.062, 0.05, { ...MOSS, bone: "shoulder" + n }, { k: 0.05 });
    s.boulder([x * 0.43, 0.25, 0.1], [0.115, 0.12, 0.115], 31 + x, { ...STONE, bone: "hand" + n }, { k: 0.015 });
    s.boulder([x * 0.35, 0.245, 0.185], [0.045, 0.055, 0.05], 41, { ...STONE, bone: "hand" + n }, { k: 0.012 });
    for (const f of [-1, 1]) s.boulder([x * (0.45 + f * 0.045), 0.17, 0.165], [0.045, 0.05, 0.055], 43 + f, { ...STONE, bone: "hand" + n }, { k: 0.012 });
  }
  a.sculpt(s, 0.0285, 0.04);

  // Head: one wide boulder under a cap of moss with a fringe.
  const rock = new Sculpt().boulder([0, 0.86, 0], [0.445, 0.315, 0.355], 7, { ...STONE, bone: "head" }, { soft: 0.06, cut: 0.86 });
  const h = new Sculpt();
  h.prims.push(...rock.prims);
  h.custom([0, 1.0, -0.02], 0.52, (x, y, z) => {
    const w = Math.atan2(x, z), front = Math.max(0, Math.cos(w));
    const fringe = 0.045 * Math.sin(w * 7 + 0.6) + 0.03 * Math.sin(w * 13 + 2);
    const line = 0.86 + 0.165 * front * front + fringe * (0.6 + 0.4 * front) - y;
    const tuft = 0.012 * Math.sin(x * 31 + 1) * Math.sin(y * 27) * Math.sin(z * 29 + 2) + 0.01 * Math.sin(x * 17) * Math.sin(z * 19 + 1);
    return -smin(-(rock.at(x, y, z) - 0.042 - tuft), -line * 0.9, 0.07);
  }, { ...MOSS, bone: "head" }, { k: 0.008 });
  h.blob([0, 1.145, -0.01], [0.1, 0.055, 0.1], { ...MOSS, bone: "head" }, { k: 0.05 });
  // A small brow of rock keeps the eyes in the shade.
  a.sculpt(h, 0.0295, 0.03);

  // Mushrooms on the left shoulder.
  const m = new Sculpt();
  for (const [x, y, z, q] of [[0.27, 0.59, 0.07, 1], [0.35, 0.57, 0.02, 0.72], [0.3, 0.57, 0.125, 0.55]] as const) {
    m.limb([x, y - 0.02, z], [x + 0.01, y + 0.075 * q, z], 0.02 * q, 0.016 * q, { bone: "shoulderL", color: 0xf0dcb4, rough: 0.7, mask: [0, 0.4, 0, 0] }, { k: 0.005 });
    m.blob([x + 0.01, y + 0.09 * q, z], [0.052 * q, 0.034 * q, 0.052 * q], { bone: "shoulderL", color: 0xe9682f, rough: 0.35, mask: [0, 0.6, 0, 0] }, { k: 0.004 });
  }
  a.sculpt(m, 0.016, 0.01);

  const st = new Sculpt();
  st.limb([0, 1.12, -0.01], [0.022, 1.25, -0.02], 0.034, 0.024, { ...STEM, bone: "stem0" });
  st.limb([0.022, 1.25, -0.02], [BLOOM[0], BLOOM[1] - 0.02, BLOOM[2]], 0.024, 0.026, { ...STEM, bone: "stem1" }, { k: 0.02 });
  st.blob([BLOOM[0], BLOOM[1] - 0.012, BLOOM[2]], [0.055, 0.035, 0.055], { ...STEM, bone: "bloom" }, { k: 0.02 });
  a.sculpt(st, 0.02, 0.03);
  a.part(pillow((w) => [Math.cos(w) * 0.056, Math.sin(w) * 0.056], { depth: 0.04, rings: 5, around: 18, edge: 2 }).rotateX(-Math.PI / 2), { bone: "bloom", color: 0xffc23c, rough: 0.6, mask: [0, 3, 0, 0] }, { at: [BLOOM[0], BLOOM[1] + 0.025, BLOOM[2]] });
  for (let i = 0; i < PETALS; i++) {
    const w = 0.165, len = 0.235;
    const g = pillow(leaf(w, len, 0.64, 0.42), {
      depth: 0.013, rings: 5, around: 20,
      // Cupped across, curling back at the tip.
      bend: (v) => { const t = v.y / len + 0.5; v.z += v.x * v.x * 4.5 - 0.05 * Math.sin(t * Math.PI) + Math.max(0, t - 0.7) * -0.12; },
    }).translate(0, len / 2, 0).rotateX(Math.PI / 2 - 0.32 + (i % 2) * 0.1).rotateY(Math.PI / 2 - petal(i));
    const p = rig.at("petal" + i);
    a.part(g, { bone: "petal" + i, color: 0xff6f7d, rough: 0.5, mask: [0, 2, 0, 0] }, { at: p, local: (x, y, z) => [0, 2, i % 2, Math.min(1, Math.hypot(x, y, z) / len)] });
  }
  // Two big leaves, the ears of this creature.
  for (const [x, n] of [[1, "L"], [-1, "R"]] as const) {
    const len = 0.56, w = 0.27;
    const g = pillow(leaf(w, len, 0.52, 0.85), {
      depth: 0.016, rings: 7, around: 30,
      bend: (v) => { const t = v.y / len + 0.5; v.z += Math.abs(v.x) * 0.42 + 0.012 * Math.sin(t * 22) * Math.abs(v.x) * 8; v.z -= 0.3 * Math.pow(Math.max(0, t - 0.35), 2); },
    }).translate(0, len / 2 + 0.02, 0).rotateX(-0.12).rotateZ(x * -1.08);
    a.part(g, { bone: "leaf" + n + "0", color: 0x6fb52f, rough: 0.45 }, {
      at: rig.at("leaf" + n + "0"), local: (px, py) => leafMask(px, py, x, w, len),
      weights: (px) => { const t = Math.max(0, Math.min(2, (Math.abs(px) - 0.12) / 0.17)); return [["leaf" + n + "0", Math.max(0, 1 - t)], ["leaf" + n + "1", 1 - Math.abs(t - 1)], ["leaf" + n + "2", Math.max(0, t - 1)]]; },
    });
  }
  return a.finish();
}
/** Undoes the roll of the leaf to find where a vertex lies on the blade. */
function leafMask(px: number, py: number, side: number, w: number, len: number): [number, number, number, number] {
  const c = Math.cos(side * 1.08), s = Math.sin(side * 1.08);
  return [0, 1, (px * c - py * s) / (w / 2), (px * s + py * c) / len];
}

const PAINT = /* glsl */ `
  vec3 p = s.p;
  float n = fbm(p * 8.0), fine = noise3(p * 46.0);
  if (s.mask.y > 1.5) {
    float along = s.mask.w;
    if (s.mask.y > 2.5) {
      vec3 c = cells(p * 62.0);
      s.height = (0.5 - c.x) * 0.006;
      s.color = mix(vec3(0.95, 0.40, 0.03), vec3(1.0, 0.72, 0.16), smoothstep(0.5, 0.1, c.x));
      s.glow = s.color * (0.55 + 0.9 * max(uPower, 0.0));
    } else {
      /* Petals: sunny throat, coral blade, pale lip, fine veins. */
      vec3 blade = mix(vec3(0.98, 0.50, 0.10), vec3(0.88, 0.075, 0.12), smoothstep(0.08, 0.42, along));
      blade = mix(blade, vec3(1.0, 0.40, 0.36), smoothstep(0.55, 1.0, along + (n - 0.5) * 0.2));
      s.color = blade * (0.88 + 0.24 * noise3(vec3(p.x * 60.0, p.z * 60.0, along * 3.0))) * mix(0.86, 1.0, s.mask.z);
      s.color = mix(s.color, s.color * vec3(0.55, 0.45, 0.4), clamp(-uPower, 0.0, 1.0) * 0.7);
      s.glow = s.color * (0.22 + 0.35 * max(uPower, 0.0));
      s.rough = 0.45;
    }
    return;
  }
  if (s.mask.y > 0.8) {
    /* Leaf: midrib, side veins, sun through the blade. */
    float across = s.mask.z, along = s.mask.w;
    float rib = smoothstep(0.09, 0.03, abs(across) * (1.0 + along));
    float vein = abs(fract(along * 8.0 - abs(across) * 1.6) - 0.5) * 2.0;
    float side = smoothstep(0.10 + 1.5 * fwidth(vein), 0.04, vein) * smoothstep(1.0, 0.6, abs(across));
    vec3 green = mix(vec3(0.060, 0.20, 0.018), vec3(0.24, 0.46, 0.045), smoothstep(0.1, 0.95, along * 0.7 + abs(across) * 0.35 + (n - 0.5) * 0.4));
    s.color = mix(green, vec3(0.55, 0.72, 0.18), max(rib, side * 0.55));
    s.height = rib * 0.006 + side * 0.002;
    s.glow = green * vec3(0.5, 0.6, 0.2) * 0.35;
    s.rough = 0.42;
    return;
  }
  if (s.mask.y > 0.2) {
    /* Stems and mushrooms keep their colour. */
    s.color *= 0.8 + 0.4 * n;
    if (s.mask.y > 0.5) { vec3 c = cells(p * 34.0); s.color = mix(s.color, vec3(1.0, 0.86, 0.66), smoothstep(0.32, 0.24, c.x) * step(0.35, c.z)); s.glow = vec3(0.35, 0.08, 0.02); }
    return;
  }
  float moss = smoothstep(0.35, 0.62, s.mask.x + (fine - 0.5) * 0.55);
  /* Moss also settles on every ledge. */
  moss = max(moss, smoothstep(0.62, 0.86, s.n.y + (n - 0.5) * 1.1) * smoothstep(0.06, 0.12, p.y) * 0.95);
  /* Stone: layered greys, chips, lichen and hairline cracks. */
  vec3 stone = mix(vec3(0.22, 0.175, 0.145), vec3(0.54, 0.46, 0.36), smoothstep(0.25, 0.75, n + p.y * 0.14));
  stone *= 0.82 + 0.34 * fine;
  stone = mix(stone, vec3(0.52, 0.47, 0.33), smoothstep(0.63, 0.70, noise3(p * 15.0 + 11.0)) * 0.6);
  vec3 c = cells(p * 4.6 + 1.7);
  float crack = smoothstep(0.035, 0.008, c.y) * smoothstep(0.42, 0.6, noise3(p * 5.0));
  crack *= 1.0 - smoothstep(0.10, 0.2, p.z) * smoothstep(0.62, 0.68, p.y);
  stone *= 1.0 - crack * 0.75;
  s.height = (n * 0.55 + fine * 0.12) * 0.012 - crack * 0.008;
  vec3 deep = vec3(0.030, 0.085, 0.010), lit = vec3(0.24, 0.40, 0.035);
  float clump = fbm(p * 26.0);
  vec3 green = mix(deep, lit, smoothstep(0.28, 0.72, clump * 0.75 + s.n.y * 0.22 + 0.08));
  green = mix(green, vec3(0.50, 0.55, 0.09), smoothstep(0.66, 0.8, clump) * 0.6);
  s.color = mix(stone, green, moss);
  s.height = mix(s.height, clump * 0.026, moss);
  s.rough = mix(0.8, 0.95, moss);
  /* Tiny blossoms in the moss. */
  vec3 dots = cells(p * 11.0 + 5.0);
  float dotty = smoothstep(0.17, 0.12, dots.x) * step(0.72, dots.z) * moss * step(0.95, p.y);
  s.color = mix(s.color, vec3(1.0, 0.82, 0.72), dotty);
  /* The rune on the belly: a seed inside a sun. */
  if (p.z > 0.1 && p.y < 0.56) {
    vec2 q = (p.xy - vec2(0.0, 0.355)) / 0.12;
    float r = length(q), w = atan(q.x, q.y);
    float glyph = min(abs(r - 0.58) - 0.055, max(abs(abs(fract(w * 8.0 / 6.2831853) - 0.5) / 8.0 * 6.2831853 * r - 0.0) - 0.05, abs(r - 0.92) - 0.13));
    vec2 l = vec2(abs(q.x) - 0.02, q.y + 0.02);
    glyph = min(glyph, max(length(l - vec2(-0.16, 0.0)) - 0.33, -0.3));
    float lit2 = smoothstep(0.045, -0.02, glyph) * smoothstep(0.1, 0.2, p.z), pulse = 0.65 + 0.25 * sin(uTime * 1.9) + uPower * 0.8;
    s.color = mix(s.color, vec3(0.05, 0.08, 0.02), lit2);
    s.height -= lit2 * 0.01;
    s.glow += vec3(1.05, 1.75, 0.25) * lit2 * max(pulse, 0.05);
    s.glow += vec3(0.16, 0.26, 0.03) * exp(-r * r * 1.2) * max(pulse, 0.0) * 0.6;
  }
  /* Face: rosy lichen and a mouth. */
  if (p.z > 0.15 && p.y > 0.6 && p.y < 1.0) {
    float blush = smoothstep(1.0, 0.25, length((vec2(abs(p.x), p.y) - vec2(0.292, 0.765)) / vec2(0.07, 0.045)));
    s.color = mix(s.color, vec3(0.80, 0.22, 0.14) * (0.8 + 0.4 * fine), blush * 0.75);
    vec4 m = mouth(vec2(p.x / 0.085, (p.y - 0.755) / 0.085), uMouth.x, uMouth.y, vec3(0.035, 0.018, 0.014));
    s.color = mix(s.color, m.rgb, m.a);
    s.height *= 1.0 - m.a;
  }`;

const IRIS = /* glsl */ `
  float r = length(q);
  /* Dark pebbles with a pool of green light. */
  s.color = mix(vec3(0.030, 0.018, 0.012), vec3(0.012, 0.010, 0.010), smoothstep(1.0, 0.3, r));
  float ring = smoothstep(0.86, 0.74, r) * smoothstep(0.40 + uPupil * 0.35, 0.56 + uPupil * 0.35, r);
  vec3 pool = mix(vec3(0.07, 0.24, 0.03), vec3(0.62, 0.95, 0.12), smoothstep(0.35, -0.75, q.y));
  s.color = mix(s.color, pool * 0.6, ring);
  s.glow = pool * ring * (0.62 + 0.5 * uPower) * smoothstep(0.7, -0.6, q.y);
  float shine = sparkle(q * 0.95);
  s.color = mix(s.color, vec3(1.0), shine);
  s.glow = mix(s.glow, vec3(0.98, 1.0, 0.92), shine * 0.9);`;

const FIDGETS: Performance[] = [
  { // Smells its own flower and is very pleased with it.
    seconds: 3,
    tracks: { nod: [[0, 0], [0.5, -0.36], [2, -0.32], [2.5, 0]], eyeY: [[0, 0], [0.3, 0.3], [0.9, 0.3], [1.2, 0]], special: [[0.3, 0], [1, 1, "b"], [2.2, 0.9], [3, 0]], happy: [[1, 0], [1.15, 1], [2, 1], [2.15, 0]], smile: [[0.6, 0], [1, 0.8], [2.4, 0.6], [3, 0]], tilt: [[0.5, 0], [1.1, 0.14], [1.7, -0.1], [2.5, 0]], glow: [[0.5, 0], [1.1, 0.7], [2.8, 0]], hold: [[0, 0], [0.4, 1], [2, 1], [2.5, 0]] },
    cues: [[1, "pollen"]],
  },
  { // Drums on its belly.
    seconds: 2.2,
    tracks: { armL: [[0, 0], [0.3, 0.34], [1.7, 0.34], [2.1, 0]], armR: [[0, 0], [0.3, 0.34], [1.7, 0.34], [2.1, 0]], happy: [[0.4, 0], [0.55, 1], [1.5, 1], [1.65, 0]], smile: [[0, 0], [0.4, 0.8], [1.8, 0.8], [2.2, 0]] },
    extra(p, t) { const k = span(t, 0.35, 1.7); p.waveL -= Math.max(0, Math.sin(t * 13)) * k; p.waveR -= Math.max(0, -Math.sin(t * 13)) * k; p.tilt += Math.sin(t * 6.5) * 0.1 * k; p.squash += Math.abs(Math.sin(t * 13)) * 0.035 * k; },
    cues: [[0.4, "knock"], [0.65, "knock"], [0.9, "knock"], [1.15, "knock"], [1.4, "knock"]],
  },
  { // Dozes off standing up.
    seconds: 3.4,
    tracks: { nod: [[0, 0], [1.6, 0.34], [2.2, 0.36], [2.32, -0.14, "o"], [2.9, 0]], lid: [[0, 0], [0.8, 0.55], [1.1, 0.35], [1.7, 0.98], [2.2, 1], [2.32, -0.3], [2.9, 0]], ears: [[0, 0], [1.8, -0.7], [2.2, -0.7], [2.34, 1.1, "o"], [3.2, 0]], sway: [[0.4, 0], [1.9, 0.13], [2.2, 0.14], [2.4, -0.05], [2.8, 0]], special: [[0, 0], [1.8, -0.7], [2.3, 0.4], [3.2, 0]], hold: [[0, 0], [1, 1], [2.3, 1], [2.8, 0]], smile: [[0, 0], [1.6, -0.2], [2.4, 0.3], [3.2, 0]] },
  },
];
const POKES: Performance[] = [
  { // Rocks like a pebble.
    seconds: 1.4,
    tracks: { squash: [[0, 0], [0.09, 0.12, "o"], [0.25, -0.08], [0.45, 0]], happy: [[0.05, 0], [0.12, 1], [0.8, 1], [0.95, 0]], smile: [[0, 0], [0.1, 1], [1.1, 0.8], [1.4, 0]], open: [[0.05, 0], [0.15, 0.6], [0.7, 0.4], [0.9, 0]], special: [[0, 0], [0.25, 0.6, "b"], [1.4, 0]] },
    extra(p, t) { p.sway += Math.sin(t * 12) * 0.2 * Math.exp(-t * 3) * span(t, 0, 1.3, 0.05); },
    cues: [[0.02, "voice.chirp"], [0.04, "knock"]],
  },
  { // Leaf-flapping hop.
    seconds: 1.7,
    tracks: { ...hops(hop(0, 0.26, 0.36), hop(0.52, 0.2, 0.32)), armL: [[0, 0], [0.2, 0.9, "b"], [1, 0.9], [1.4, 0]], armR: [[0, 0], [0.2, 0.9, "b"], [1, 0.9], [1.4, 0]], happy: [[0.05, 0], [0.15, 1], [1.2, 1], [1.35, 0]], smile: [[0, 0], [0.1, 1], [1.7, 0]], open: [[0.05, 0], [0.18, 1], [1, 0.7], [1.2, 0]], special: [[0, 0], [0.3, 1, "b"], [1.7, 0]], ears: [[0, 0], [0.2, 1], [1.7, 0]] },
    cues: [[0.04, "voice.happy"], [0.2, "sign.heart"], [0.5, "land"], [1, "land"]],
  },
  { // A pebble frown.
    seconds: 1.7,
    tracks: { anger: [[0, 0], [0.12, 1.1], [1.3, 1], [1.7, 0]], lid: [[0, 0], [0.12, 0.35], [1.3, 0.35], [1.6, 0]], smile: [[0, 0], [0.12, -1.2], [1.4, -1], [1.7, 0]], armL: [[0, 0], [0.25, 0.3], [1.3, 0.3], [1.6, 0]], armR: [[0, 0], [0.25, 0.3], [1.3, 0.3], [1.6, 0]], ears: [[0, 0], [0.12, -0.9, "o"], [1.3, -0.7], [1.7, 0]], special: [[0, 0], [0.15, -1, "o"], [1.2, -0.9], [1.7, 0]], squash: [[0, 0], [0.12, 0.12], [1.3, 0.06], [1.7, 0]] },
    extra(p, t) { p.y += Math.max(0, Math.sin((t - 0.35) * 14)) * 0.045 * span(t, 0.35, 1.25, 0.05); },
    cues: [[0.05, "voice.surprise"], [0.55, "stomp"], [1, "stomp"]],
  },
  { // The flower goes off.
    seconds: 3.7,
    tracks: {
      squash: [[0, 0], [0.9, -0.1], [1.05, -0.14], [1.17, 0.26, "o"], [1.45, -0.1], [1.75, 0.05], [2.1, 0]], nod: [[0, 0], [0.9, -0.36], [1.06, -0.4], [1.17, 0.42, "o"], [1.6, 0.1], [2.2, 0]], lid: [[0, 0], [0.5, 0.5], [1, 0.8], [1.15, 1], [1.4, 1], [1.7, 0.2], [2, 0.35], [3, 0.35], [3.5, 0]],
      special: [[0, 0], [0.4, -1], [1.05, -1.1], [1.18, 1.6, "o"], [2, 1.2], [3.2, 0.6], [3.7, 0]], ears: [[0, 0], [1, 1.2], [1.18, -1.3, "o"], [1.7, 0.8], [2.4, -0.3], [3.4, 0]], open: [[0.2, 0], [1, 0.8], [1.15, 1], [1.3, 0.3], [1.6, 0]], anger: [[0, 0], [0.5, -0.9], [1.5, -0.5], [3, -0.4], [3.6, 0]], smile: [[0, 0], [0.4, -0.6], [1.6, -0.3], [2.4, 0.4], [3.6, 0]],
      glow: [[0, 0], [1, 0.6], [1.18, 1.6, "o"], [2.4, 0.3], [3.7, 0]], armL: [[0.3, 0], [0.9, 0.5], [1.17, -0.2], [1.4, 0.7, "b"], [2.4, 0]], armR: [[0.3, 0], [0.9, 0.5], [1.17, -0.2], [1.4, 0.7, "b"], [2.4, 0]], z: [[1.1, 0], [1.25, -0.16, "o"], [2.2, 0]], hold: [[0, 0], [0.3, 1], [1.8, 1], [2.4, 0]],
    },
    extra(p, t) { p.x += Math.sin(t * 50) * 0.007 * span(t, 0.4, 1.1); p.sway += Math.sin(t * 5) * 0.09 * span(t, 1.8, 3.3, 0.3); },
    cues: [[0.3, "voice.surprise"], [1.16, "blast"], [1.2, "land"], [2.1, "sign.spiral"], [2.2, "voice.chirp"]],
  },
];

class Pip extends Performer {
  private leaves = [new Whip(3, 120, 8), new Whip(3, 120, 8)];
  private bloom = new Spring(0.3, 90, 8);
  private stem = [new Whip(2, 110, 6), new Whip(2, 110, 6)];
  private due = 0;
  private readonly axis = new Vector3();

  constructor(ctx: StageContext, sound: Sound) {
    super("pip", ctx, sound, skeleton(), { pitch: 0.98, signY: 1.72, glow: new Color(0.55, 1, 0.18), glowAmount: 0.06, patience: 5.5, breath: 1.7 });
    this.acts = {
      ...SCRIPT,
      hello: mix(SCRIPT.hello, { tracks: { special: [[0.2, 0], [0.7, 1, "b"], [1.8, 0.9], [2.3, 0]] }, cues: [...SCRIPT.hello.cues!, [0.6, "pollen"]] }),
      taunt: mix(SCRIPT.taunt, { cues: [...SCRIPT.taunt.cues!, [1.2, "stomp"], [1.6, "stomp"]] }),
      think: mix(SCRIPT.think, { tracks: { special: [[0, 0], [0.4, -0.6], [2.35, -0.5], [2.52, 1.2, "b"], [2.9, 0.9], [3.2, 0]] }, cues: [...SCRIPT.think.cues!, [0.7, "knock"], [1.2, "knock"], [1.7, "knock"], [2.45, "pollen"]] }),
      gasp: mix(SCRIPT.gasp, { tracks: { special: [[0, 0], [0.12, -1.1, "o"], [1.2, -0.9], [1.7, 0]] } }),
      lose: mix(SCRIPT.lose, { cues: [...SCRIPT.lose.cues!, [1.4, "shed"], [2.2, "shed"], [3, "shed"]] }),
    };
    this.fidgets = FIDGETS;
    this.pokes = POKES;
    this.shared.uRim.value.setRGB(0.22, 0.24, 0.12);
    this.mount(baked("pip", () => sculptGolem(this.rig)), toyMaterial({
      key: "pip", uniforms: this.shared, paint: PAINT, head: "uniform float uPower; uniform vec2 uMouth;",
    }), { skin: true, env: 0.42 });
    const { material, eyes } = eyeMaterial({
      key: "pip", uniforms: this.shared, iris: IRIS, lash: [0.02, 0.012, 0.01], lidRough: 0.8,
      lid: "float g = fbm(s.p * 8.0 + 3.0); s.color = mix(vec3(0.25, 0.20, 0.165), vec3(0.54, 0.46, 0.36), g) * 0.9;",
    });
    this.eyes = eyes;
    this.mount(eyeGeometry({ at: [0.172, 0.868, 0.3], size: [0.114, 0.138], depth: 0.07, yaw: 0.36, pitch: -0.04 }, this.rig.at("head")), material, { on: this.rig.get("head"), shadow: false, env: 0.3 });
  }

  protected pose(p: Pose, dt: number, t: number) {
    const b = (n: string) => this.rig.get(n), { rate } = this;
    const sq = p.squash, root = b("root"), body = b("body"), head = b("head");
    root.position.set(p.x, p.y, p.z);
    root.rotation.y = p.spin;
    root.scale.set(1 + sq * 0.35, 1 - sq * 0.6, 1 + sq * 0.35);
    body.position.y -= sq * 0.05;
    body.rotation.set(p.lean * 0.7, 0, -p.sway * 0.8);
    head.position.y -= sq * 0.07;
    head.rotation.set(p.nod * 0.85 - p.lean * 0.3, p.turn * 0.9, -p.tilt + p.sway * 0.3, "YXZ");
    (["L", "R"] as const).forEach((n, i) => {
      const s = i ? -1 : 1, up = p.ears + (i ? p.earR : p.earL), arm = i ? p.armR : p.armL, wave = i ? p.waveR : p.waveL;
      const w = this.leaves[i];
      w.step(up * 0.42 - rate.y * 0.09 + s * rate.sway * 0.05 + s * rate.turn * 0.03 + Math.sin(t * 1.3 + i * 2) * 0.05, dt);
      for (let k = 0; k < 3; k++) {
        const e = w.get(k) * (k ? 0.75 : 0.8);
        b("leaf" + n + k).rotation.set(0, s * (k ? 0.1 : 0) * -e, s * (e - (k === 1 ? 0.08 : 0)));
      }
      const hand = b("hand" + n), shoulder = b("shoulder" + n), a = arm;
      // Down and out, then up: the hand travels on an arc.
      hand.position.x += s * (a * 0.09 + Math.sin(Math.min(1, Math.max(0, a)) * Math.PI) * 0.06 + wave * a * 0.09) + p.sway * 0.12;
      hand.position.y += a * 0.6 - sq * 0.05;
      hand.position.z += a * 0.1 + Math.sin(Math.min(1, Math.max(0, a)) * Math.PI) * 0.1 + p.lean * 0.25;
      hand.rotation.set(-a * 2.4, 0, -s * wave * a * 0.5 + s * Math.sin(t * 1.7) * 0.03);
      shoulder.position.y += Math.max(0, a) * 0.05;
      shoulder.rotation.z = s * a * 0.6;
      const foot = b("foot" + n), air = Math.min(1, Math.max(0, p.y) * 5);
      foot.rotation.x = air * 0.5;
      foot.position.y -= air * 0.03;
      foot.position.y += Math.max(0, s * p.sway) * 0.12;
    });
    const [sx, sz] = this.stem;
    sx.step(rate.turn * 0.05 - p.sway * 0.5 + Math.sin(t * 1.1) * 0.06, dt);
    sz.step(rate.y * 0.05 - p.lean * 0.4 + Math.min(0, p.special) * -0.75, dt);
    b("stem0").rotation.set(sz.get(0) * 0.5, 0, sx.get(0) * 0.7);
    b("stem1").rotation.set(sz.get(1) * 0.8 + 0.12, 0, sx.get(1) * 0.8);
    const open = this.bloom.step(0.42 + p.special * 0.62 + Math.sin(t * 1.7) * 0.04, dt);
    const bloom = b("bloom");
    bloom.rotation.set(0.26, Math.sin(t * 0.7) * 0.15, 0);
    bloom.scale.setScalar(0.92 + Math.max(0, open) * 0.24);
    for (let i = 0; i < PETALS; i++) {
      const a = petal(i);
      const close = (1 - Math.min(1.25, open)) * 1.12 + Math.sin(t * 2.1 + i * 1.7) * 0.03 + (i % 2) * 0.05;
      b("petal" + i).quaternion.setFromAxisAngle(this.axis.set(-Math.sin(a), 0, Math.cos(a)), close);
    }
  }

  protected shed(p: Pose, dt: number) {
    this.due += dt * (2.6 + Math.max(0, p.special) * 7);
    while (this.due > 1) {
      this.due--;
      if (this.rand() < 0.6) {
        this.emit({ kind: "glow", at: this.spot("bloom", (this.rand() - 0.5) * 0.12, 0.06, (this.rand() - 0.5) * 0.12, this.v), color: POLLEN, size: 0.035 + this.rand() * 0.03, life: 2 + this.rand(), velocity: new Vector3((this.rand() - 0.5) * 0.25, 0.22, (this.rand() - 0.5) * 0.25), drag: 0.6, sway: 0.05 });
      } else {
        // Fireflies that live in the moss.
        const a = this.rand() * 6.28;
        this.emit({ kind: "glow", at: this.v.set(Math.cos(a) * 0.6, 0.3 + this.rand() * 0.8, Math.sin(a) * 0.5), color: FIREFLY, size: 0.05, life: 1.8 + this.rand(), velocity: new Vector3(-Math.sin(a) * 0.2, 0.08, Math.cos(a) * 0.2), sway: 0.09 });
      }
    }
  }

  protected burst(power: number) {
    const at = this.spot("bloom", 0, 0.1, 0, new Vector3());
    for (let i = 0; i < 28 * power; i++) {
      const a = this.rand() * 6.28, r = 0.5 + this.rand() * 1.4, leafy = i % 3;
      this.emit({
        kind: leafy === 0 ? "glow" : "petal", at, color: leafy === 0 ? POLLEN : leafy === 1 ? CORAL : LEAF, size: leafy ? 0.11 + this.rand() * 0.05 : 0.08, life: 1.1 + this.rand() * 0.8,
        velocity: new Vector3(Math.cos(a) * r, 1.3 + this.rand() * 1.5, Math.sin(a) * r), lift: leafy ? -2.2 : -0.8, drag: 1.5, spin: 3 + this.rand() * 4, sway: 0.04,
      });
    }
    this.say("prop.petal", 0.45, 1.1);
  }

  protected override cue(name: string) {
    if (name === "pollen") {
      const at = this.spot("bloom", 0, 0.08, 0, new Vector3());
      for (let i = 0; i < 14; i++) this.emit({ kind: i % 4 ? "glow" : "star", at, color: POLLEN, size: i % 4 ? 0.06 : 0.16, life: 1 + this.rand() * 0.8, velocity: new Vector3((this.rand() - 0.5) * 1.2, 0.5 + this.rand() * 0.8, (this.rand() - 0.5) * 1.2), drag: 1.8, sway: 0.03 });
      this.say("prop.petal", 0.4, 1.3);
    } else if (name === "blast") {
      this.burst(1.6);
      const at = this.spot("bloom", 0, 0.1, 0.05, new Vector3());
      for (let i = 0; i < 9; i++) this.emit({ kind: "puff", at, color: new Color(0.85, 0.62, 0.2), size: 0.34, life: 0.9 + this.rand() * 0.5, velocity: new Vector3((this.rand() - 0.5) * 1.8, 0.7 + this.rand(), 0.6 + this.rand()), drag: 2.6 });
      this.say("companion.surprise", 0.8, 0.8);
      this.ctx.shake(0.06);
    } else if (name === "stomp") {
      this.dust(6);
      this.say("prop.stone", 0.35, 0.8);
    } else if (name === "knock") this.say("prop.stone", 0.2, 1.7);
    else if (name === "shed") {
      this.emit({ kind: "petal", at: this.spot("bloom", 0.05, 0, 0.1, new Vector3()), color: CORAL, size: 0.14, life: 2.2, velocity: new Vector3((this.rand() - 0.5) * 0.4, 0.1, 0.35), lift: -0.55, drag: 1, spin: 2.2, sway: 0.08 });
      this.say("prop.petal", 0.25, 0.7);
    }
  }
}
const POLLEN = new Color(2.6, 1.7, 0.35), FIREFLY = new Color(1.3, 2.6, 0.35), CORAL = new Color(0.95, 0.2, 0.2), LEAF = new Color(0.22, 0.5, 0.06);

export const info: CompanionInfo = {
  id: "pip", name: "Pip", tagline: "A very small mountain with a very big flower",
  async load(ctx, sound) {
    // Sculpting takes a moment. Let the page draw its loading screen first.
    await new Promise((done) => setTimeout(done));
    return new Pip(ctx, sound);
  },
};
