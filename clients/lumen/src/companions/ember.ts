// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { CatmullRomCurve3, Color, Vector3 } from "three";
import type { CompanionInfo, Sound, StageContext } from "../contracts";
import { hop, hops, mix, SCRIPT, span, type Performance, type Pose } from "./acting";
import { eyeGeometry, eyeMaterial, flameMaterial, toyMaterial } from "./materials";
import { Performer } from "./performer";
import { Rig, Spring, Whip } from "./rig";
import { Assembly, baked, Blaze, random, Sculpt, type Baked, type Paint, type V3 } from "./sculpt";

const TAIL: V3[] = [[0.02, 0.17, -0.27], [0.24, 0.15, -0.42], [0.47, 0.26, -0.42], [0.6, 0.48, -0.36], [0.62, 0.74, -0.3], [0.53, 0.98, -0.28], [0.55, 1.22, -0.3]];

// The head is modelled around (0, 0.97, 0.03) and placed bigger and lower.
const HEAD = 1.17, HEAD_AT: V3 = [0, 0.885, 0.03];
const h = (x: number, y: number, z: number): V3 => [x * HEAD, HEAD_AT[1] + (y - 0.97) * HEAD, HEAD_AT[2] + (z - 0.03) * HEAD];
const hr = (...r: number[]) => r.map((v) => v * HEAD) as unknown as V3;

function skeleton(): Rig {
  const r = new Rig().add("root", null, [0, 0, 0]).add("hips", "root", [0, 0.2, -0.06]).add("chest", "hips", [0, 0.42, 0]).add("head", "chest", [0, 0.64, 0.02]);
  for (const [s, n] of [[1, "L"], [-1, "R"]] as const) {
    r.add("ear" + n, "head", [s * 0.25, 1.1, 0]).add("tip" + n, "ear" + n, [s * 0.38, 1.36, -0.03])
      .add("arm" + n, "chest", [s * 0.12, 0.42, 0.16]).add("paw" + n, "root", [s * 0.115, 0.16, 0.27])
      .add("foot" + n, "root", [s * 0.25, 0.07, 0.14]);
  }
  r.add("crest0", "head", [0, 1.17, 0.1]).add("crest1", "crest0", [0, 1.36, 0.04]);
  return r.chain("tail", "hips", TAIL);
}

// Masks: x cream, y charcoal, z inside of the ear, w clumped fur.
const FUR: Omit<Paint, "bone"> = { color: 0xe0561c, rough: 0.72, mask: [0, 0, 0, 1] };
const CREAM: Omit<Paint, "bone"> = { color: 0xffdfb4, rough: 0.78, mask: [1, 0, 0, 1] };
const COAL: Omit<Paint, "bone"> = { color: 0x2c1a1b, rough: 0.55, mask: [0, 1, 0, 0.4] };

const NOSE: Omit<Paint, "bone"> = { color: 0x1a0d0f, rough: 0.16, mask: [0, 0, -1, 0] };

function sculptBody(rig: Rig): Baked {
  const a = new Assembly(rig);
  const s = new Sculpt();
  s.blob([0, 0.24, -0.08], [0.26, 0.24, 0.25], { ...FUR, bone: "hips" });
  s.blob([0, 0.45, 0.02], [0.185, 0.23, 0.18], { ...FUR, bone: "chest" }, { k: 0.14 });
  s.blob([0, 0.42, 0.11], [0.135, 0.19, 0.12], { ...CREAM, bone: "chest" }, { k: 0.05 });
  for (const [x, n] of [[1, "L"], [-1, "R"]] as const) {
    s.blob([x * 0.225, 0.185, -0.03], [0.14, 0.18, 0.2], { ...FUR, bone: "hips" }, { k: 0.04, rot: [0.15, 0, x * -0.12] });
    s.limb([x * 0.27, 0.07, 0.02], [x * 0.3, 0.062, 0.18], 0.066, 0.07, { ...COAL, bone: "foot" + n }, { k: 0.04 });
    s.limb([x * 0.12, 0.42, 0.13], [x * 0.115, 0.2, 0.255], 0.086, 0.06, { ...FUR, bone: "arm" + n }, { k: 0.045 });
    s.limb([x * 0.115, 0.215, 0.25], [x * 0.115, 0.08, 0.275], 0.064, 0.062, { ...COAL, bone: "paw" + n }, { k: 0.016 });
    s.blob([x * 0.118, 0.064, 0.32], [0.084, 0.064, 0.1], { ...COAL, bone: "paw" + n }, { k: 0.045 });
    // Toes.
    for (const t of [-1, 0, 1]) {
      s.blob([x * 0.118 + t * 0.047, 0.05, 0.395 - Math.abs(t) * 0.014], [0.031, 0.042, 0.037], { ...COAL, bone: "paw" + n }, { k: 0.014 });
      s.blob([x * 0.306 + t * 0.042, 0.047, 0.232 - Math.abs(t) * 0.012], [0.028, 0.037, 0.034], { ...COAL, bone: "foot" + n }, { k: 0.014 });
    }
    // Ruff, side by side.
    s.limb([x * 0.07, 0.58, 0.14], [x * 0.09, 0.4, 0.27], 0.085, 0.02, { ...CREAM, bone: "chest" }, { k: 0.03 });
    s.limb([x * 0.15, 0.58, 0.08], [x * 0.26, 0.4, 0.16], 0.085, 0.02, { ...CREAM, bone: "chest" }, { k: 0.03 });
    s.limb([x * 0.15, 0.56, -0.04], [x * 0.29, 0.45, -0.05], 0.08, 0.02, { ...FUR, bone: "chest" }, { k: 0.035 });
  }
  s.limb([0, 0.58, 0.16], [0, 0.315, 0.29], 0.09, 0.02, { ...CREAM, bone: "chest" }, { k: 0.035 });

  // Head: wide and low, with big cheeks.
  s.blob(h(0, 0.97, 0.03), hr(0.365, 0.285, 0.3), { ...FUR, bone: "head" }, { k: 0.03 });
  for (const x of [1, -1]) {
    s.blob(h(x * 0.195, 0.865, 0.12), hr(0.17, 0.125, 0.165), { ...CREAM, bone: "head" }, { k: 0.05 });
    s.limb(h(x * 0.27, 0.93, 0.05), h(x * 0.535, 0.95, -0.06), 0.13, 0.019, { ...FUR, bone: "head" }, { k: 0.05, flat: 1.5 });
    s.limb(h(x * 0.27, 0.86, 0.07), h(x * 0.5, 0.79, -0.01), 0.12, 0.019, { ...CREAM, bone: "head" }, { k: 0.04, flat: 1.5 });
    s.limb(h(x * 0.2, 0.8, 0.08), h(x * 0.37, 0.67, 0.03), 0.095, 0.019, { ...CREAM, bone: "head" }, { k: 0.035, flat: 1.4 });
  }
  s.blob(h(0, 0.845, 0.29), hr(0.135, 0.088, 0.15), { ...CREAM, bone: "head" }, { k: 0.07 });
  a.sculpt(s, 0.0305, 0.045);

  const e = new Sculpt();
  for (const [x, n] of [[1, "L"], [-1, "R"]] as const) {
    const base: V3 = [x * 0.245, 1.08, -0.01], mid: V3 = [x * 0.36, 1.345, -0.03], top: V3 = [x * 0.445, 1.585, -0.06];
    e.limb(base, mid, 0.165, 0.125, { ...FUR, bone: "ear" + n, mask: [0, 0, 1, 1] }, { k: 0.02, flat: 2.4 });
    e.limb(mid, top, 0.125, 0.026, { ...COAL, bone: "tip" + n, mask: [0, 1, 1, 0.4] }, { k: 0.09, flat: 2.4 });
    e.limb([x * 0.25, 1.1, 0.085], [x * 0.425, 1.53, 0.035], 0.12, 0.006, { ...FUR, bone: "ear" + n }, { k: 0.012, flat: 1.5, carve: true });
  }
  a.sculpt(e, 0.025, 0.06);

  const nose = new Sculpt();
  nose.blob(h(0, 0.893, 0.422), hr(0.052, 0.034, 0.034), { ...NOSE, bone: "head" }, { k: 0.02 });
  nose.blob(h(0, 0.875, 0.425), hr(0.026, 0.027, 0.026), { ...NOSE, bone: "head" }, { k: 0.03 });
  a.sculpt(nose, 0.0125);
  return a.finish();
}

/** Fire along the tail and a crest on the brow, plus licks that let go. */
function sculptFlame(rig: Rig): Baked {
  const f = new Blaze(rig);
  f.tube([...TAIL, [0.66, 1.46, -0.32]], (u) => 0.05 + 0.185 * Math.pow(Math.sin(Math.PI * Math.pow(u, 0.85)), 0.9) * (1 - u * 0.25) - 0.05 * u, "tail", TAIL.length, 38, 24, 1, 0);
  for (const [x, tall, z, w] of [[0, 0.4, 0.12, 0.058], [0.075, 0.25, 0.14, 0.042], [-0.08, 0.28, 0.1, 0.044]] as const) {
    f.tube([[x * 0.6, 1.15, z + 0.02], [x * 1.15, 1.15 + tall * 0.42, z + 0.035], [x * 1.7 + 0.02, 1.15 + tall, z - 0.08]], (u) => w * Math.pow(Math.sin(Math.PI * Math.pow(0.1 + 0.9 * u, 0.62)), 1.35) + 0.001, "crest", 2, 10, 10, 0.3, 0.3 + x);
  }
  const r = random(5), curve = new CatmullRomCurve3(TAIL.map((p) => new Vector3(...p)));
  for (let i = 0; i < 12; i++) {
    const u = 0.6 + r() * 0.4, c = curve.getPointAt(u), w = r() * 6.28;
    f.lick([c.x + Math.cos(w) * 0.11, c.y, c.z + Math.sin(w) * 0.09], u, r(), "tail" + Math.round(u * (TAIL.length - 1)), 1);
  }
  return f.finish();
}

const PAINT = /* glsl */ `
  vec3 p = s.p;
  if (s.mask.z < -0.5) { s.color = vec3(0.016, 0.007, 0.009); return; }
  vec3 h = (p - vec3(0.0, 0.885, 0.03)) / 1.17 + vec3(0.0, 0.97, 0.03);
  float n = noise3(p * 13.0), fine = fbm(vec3(p.x * 30.0, p.y * 11.0 + p.z * 8.0, p.z * 30.0));
  float cream = smoothstep(0.38, 0.6, s.mask.x + (n - 0.5) * 0.35);
  float coal = smoothstep(0.36, 0.6, s.mask.y + (n - 0.5) * 0.5);
  vec3 fur = mix(vec3(0.74, 0.135, 0.014), vec3(0.34, 0.028, 0.014), smoothstep(0.12, -0.3, p.z));
  fur = mix(fur, vec3(0.95, 0.25, 0.022), smoothstep(0.85, 1.15, p.y) * 0.45 * smoothstep(-0.1, 0.2, p.z));
  vec3 milk = mix(vec3(0.82, 0.50, 0.25), vec3(0.88, 0.67, 0.44), smoothstep(0.3, 0.9, p.y));
  s.color = mix(fur, milk, cream);
  /* A light blaze up the brow, two brow spots, warm cheeks. */
  if (p.y > 0.58 && s.mask.z < 0.5 && h.z > 0.0) {
    float blaze = smoothstep(0.055, 0.03, abs(h.x) - 0.055 * smoothstep(1.2, 0.9, h.y) + (n - 0.5) * 0.02) * smoothstep(1.2, 1.08, h.y);
    vec2 b = (vec2(abs(h.x), h.y) - vec2(0.135, 1.135)) * mat2(0.94, 0.34, -0.34, 0.94);
    float brow = smoothstep(1.15, 0.85, length(b / vec2(0.042, 0.022)));
    s.color = mix(s.color, milk, max(blaze, brow) * step(0.12, h.z));
    float blush = smoothstep(1.0, 0.2, length((vec2(abs(h.x), h.y) - vec2(0.262, 0.872)) / vec2(0.075, 0.05)));
    s.color = mix(s.color, vec3(0.98, 0.26, 0.15), blush * 0.6 * smoothstep(0.05, 0.16, h.z));
  }
  s.color = mix(s.color, vec3(0.040, 0.018, 0.020), coal);
  s.color *= 0.86 + 0.28 * fine;
  s.height = (fine - 0.5) * 0.010 * s.mask.w * (1.0 - coal * 0.6);
  s.rough = mix(0.74, 0.5, coal);
  /* Heat cracks in the socks and the ear tips. */
  float beat = 0.72 + 0.28 * sin(uTime * 2.3 + p.y * 9.0 + p.x * 5.0) + uPower * 0.7;
  if (coal > 0.01) {
    vec3 c = cells(p * vec3(15.0, 12.0, 15.0) + 3.0);
    float crack = smoothstep(0.075, 0.01, c.y) * step(p.y, 0.6) * smoothstep(0.35, 0.62, noise3(p * 7.0 + 4.0));
    s.height -= crack * 0.006;
    s.glow = vec3(1.9, 0.30, 0.02) * crack * coal * max(beat, 0.08);
  }
  /* The hollow of the ear glows like a lantern. */
  if (s.mask.z > 0.3) {
    vec2 q = vec2(abs(p.x), p.y) - vec2(0.25, 1.10);
    float along = dot(q, vec2(0.377, 0.926)) / 0.464, off = abs(q.x * 0.926 - q.y * 0.377);
    float hollow = smoothstep(0.014, -0.010, off - 0.128 * (1.0 - along) - 0.004) * smoothstep(0.0, 0.3, s.n.z) * step(-0.3, along);
    vec3 inner = mix(vec3(0.60, 0.085, 0.02), vec3(0.16, 0.012, 0.012), smoothstep(0.0, 0.75, along));
    s.color = mix(s.color, inner, hollow);
    s.glow = mix(s.glow, vec3(1.5, 0.30, 0.03) * smoothstep(0.55, -0.1, along) * (0.35 + 0.4 * beat) * (0.4 + fine), hollow);
  }
  if (h.z > 0.24 && h.y < 0.88 && h.y > 0.7) {
    vec4 m = mouth(vec2(h.x / 0.092, (h.y - 0.834) / 0.088), uMouth.x, uMouth.y, vec3(0.045, 0.014, 0.012));
    s.color = mix(s.color, m.rgb, m.a);
    float philtrum = smoothstep(0.009, 0.004, abs(h.x)) * smoothstep(0.868, 0.86, h.y) * smoothstep(0.826, 0.834, h.y);
    s.color = mix(s.color, vec3(0.05, 0.016, 0.014), philtrum);
  }
  /* Light of the tail on the back and flank, of the crest on the brow. */
  vec3 toTail = vec3(0.56, 0.72, -0.3) - p, toCrest = vec3(0.0, 1.36, 0.14) - p;
  float warm = max(dot(s.n, normalize(toTail)) * 0.8 + 0.2, 0.0) / (1.0 + dot(toTail, toTail) * 9.0);
  warm += max(dot(s.n, normalize(toCrest)) * 0.7 + 0.3, 0.0) * 0.55 / (1.0 + dot(toCrest, toCrest) * 22.0);
  s.glow += (s.color + 0.02) * vec3(1.1, 0.42, 0.10) * warm * s.ao * (1.0 + uPower * 0.4);`;

const EYE: Parameters<typeof eyeGeometry>[0] = { at: h(0.163, 0.972, 0.258), size: [0.122, 0.148], depth: 0.08, yaw: 0.44, pitch: -0.06 };
const IRIS = /* glsl */ `
  float r = length(q / vec2(0.80, 0.80)), a = atan(q.y, q.x);
  s.color = vec3(0.92, 0.80, 0.66);
  float ring = smoothstep(1.03, 0.97, r);
  float ray = 0.75 + 0.35 * noise3(vec3(cos(a) * 5.0, sin(a) * 5.0, r * 1.5));
  vec3 amber = mix(vec3(0.42, 0.055, 0.01), vec3(1.0, 0.46, 0.05), smoothstep(0.25, -0.75, q.y)) * ray;
  s.color = mix(s.color, amber, ring);
  s.glow = amber * vec3(1.2, 0.75, 0.3) * ring * smoothstep(0.5, -0.7, q.y) * (0.95 + uPower * 0.5);
  s.color = mix(s.color, vec3(0.05, 0.008, 0.005), smoothstep(0.80, 0.98, r) * ring);
  float hole = smoothstep(0.05, -0.05, r - 0.56 - uPupil * 0.4);
  s.color = mix(s.color, vec3(0.012, 0.004, 0.006), hole);
  s.glow *= 1.0 - hole;
  float shine = sparkle(q);
  s.color = mix(s.color, vec3(1.0), shine);
  s.glow = mix(s.glow, vec3(1.0, 0.95, 0.88), shine * 0.9);`;

const joy: Partial<Performance> = { cues: [...(SCRIPT.win.cues ?? []), [0.7, "whirl"], [2.5, "whirl"]] };
const FIDGETS: Performance[] = [
  { // Admires its tail.
    seconds: 2.8,
    tracks: {
      turn: [[0, 0], [0.4, 0.85], [2.1, 0.8], [2.6, 0]], tilt: [[0.3, 0], [0.7, 0.2], [2, 0.16], [2.5, 0]], wag: [[0.2, 0], [0.6, 1.4], [2.1, 1.4], [2.7, 0]],
      happy: [[0.8, 0], [0.95, 1], [1.7, 1], [1.85, 0]], smile: [[0.2, 0], [0.5, 0.7], [2.2, 0.6], [2.7, 0]], ears: [[0, 0], [0.3, 0.7], [2.3, 0]], hold: [[0, 0], [0.3, 1], [2.1, 1], [2.6, 0]], glow: [[0, 0], [0.8, 0.5], [2.6, 0]],
    },
  },
  { // A sneeze full of sparks.
    seconds: 2.3,
    tracks: {
      nod: [[0, 0], [0.5, -0.12], [0.62, -0.08], [1.0, -0.34], [1.12, 0.38, "o"], [1.5, 0.1], [2, 0]], lid: [[0, 0], [0.5, 0.5], [0.65, 0.3], [1, 0.85], [1.4, 1], [1.6, 0.1], [2, 0]],
      squash: [[0.6, 0], [1, -0.12], [1.13, 0.2, "o"], [1.35, -0.05], [1.6, 0]], open: [[0.3, 0], [1, 0.6], [1.12, 0.1], [1.3, 0]], ears: [[0.3, 0], [1, 0.8], [1.12, -1.1, "o"], [1.6, 0.4], [2.2, 0]], anger: [[0.2, 0], [0.8, -0.8], [1.6, 0]],
      glow: [[0.9, 0], [1.12, 1.3, "o"], [2, 0]], hold: [[0.2, 0], [0.5, 1], [1.5, 1], [2, 0]],
    },
    cues: [[1.1, "sneeze"]],
  },
  { // One ear hears something.
    seconds: 1.6,
    tracks: { earL: [[0, 0], [0.1, 0.9, "o"], [0.22, -0.2], [0.34, 0.8], [0.9, 0.7], [1.3, 0]], tilt: [[0.1, 0], [0.4, 0.24, "b"], [1.1, 0.2], [1.5, 0]], turn: [[0.1, 0], [0.4, 0.35], [1.1, 0.35], [1.5, 0]], eyeX: [[0, 0], [0.12, 0.26], [1, 0.2], [1.3, 0]], hold: [[0, 0], [0.2, 1], [1.1, 1], [1.5, 0]] },
  },
];
const POKES: Performance[] = [
  { // A tickle.
    seconds: 1.3,
    tracks: { squash: [[0, 0], [0.09, 0.16, "o"], [0.24, -0.1], [0.42, 0.06], [0.7, 0]], happy: [[0, 0], [0.08, 1], [0.8, 1], [0.95, 0]], smile: [[0, 0], [0.1, 1], [1, 0.8], [1.3, 0]], open: [[0.05, 0], [0.15, 0.7], [0.7, 0.4], [0.9, 0]], tilt: [[0, 0], [0.15, 0.24, "b"], [0.8, 0.12], [1.2, 0]], wag: [[0, 0], [0.1, 1.4], [1, 1], [1.3, 0]], ears: [[0, 0], [0.1, -0.5], [0.35, 0.8], [1.2, 0]] },
    extra(p, t) { p.sway += Math.sin(t * 24) * 0.05 * span(t, 0.1, 0.8); },
    cues: [[0.03, "voice.chirp"]],
  },
  { // Catches the paw, delighted.
    seconds: 1.7,
    tracks: { ...hops(hop(0, 0.3, 0.36)), happy: [[0.05, 0], [0.15, 1], [1.2, 1], [1.35, 0]], smile: [[0, 0], [0.1, 1], [1.4, 0.8], [1.7, 0]], open: [[0.05, 0], [0.2, 1], [1, 0.6], [1.2, 0]], armR: [[0.05, 0], [0.25, 1, "b"], [1.1, 0.9], [1.5, 0]], wag: [[0, 0], [0.1, 1.6], [1.4, 1.4], [1.7, 0]], ears: [[0, 0], [0.2, 1], [1.6, 0]], glow: [[0, 0], [0.3, 0.8], [1.7, 0]] },
    cues: [[0.04, "voice.happy"], [0.25, "sign.heart"], [0.5, "land"]],
  },
  { // Enough now.
    seconds: 1.6,
    tracks: { anger: [[0, 0], [0.1, 1.1], [1.3, 1], [1.6, 0]], lid: [[0, 0], [0.1, 0.4], [1.3, 0.35], [1.6, 0]], smile: [[0, 0], [0.1, -1.1], [1.4, -1], [1.6, 0]], ears: [[0, 0], [0.12, -1.1, "o"], [1.2, -0.9], [1.6, 0]], squash: [[0, 0], [0.1, 0.14], [1.2, 0.08], [1.6, 0]], glow: [[0, 0], [0.4, 0.9], [1.6, 0]], tail: [[0, 0], [0.2, 0.9], [1.6, 0]], nod: [[0, 0], [0.15, 0.14], [1.4, 0.1], [1.6, 0]] },
    extra(p, t) { p.turn += Math.sin(t * 13) * 0.16 * span(t, 0.2, 0.9); },
    cues: [[0.05, "voice.surprise"], [0.3, "puff"], [0.7, "puff"]],
  },
  { // Goes up like a torch and has to cool down.
    seconds: 3.6,
    tracks: {
      squash: [[0, 0], [0.7, 0.26], [0.85, -0.28, "o"], [1.6, -0.12], [1.85, 0.2], [2.1, 0], [3.4, 0]], y: [[0.75, 0], [1.05, 0.5, "o"], [1.55, 0.45], [1.8, 0, "i"]], spin: [[0.8, 0], [1.75, Math.PI * 6]],
      glow: [[0, 0], [0.7, 0.8], [0.9, 1.6], [1.7, 1.6], [2, -0.9], [3, -0.6], [3.6, 0]], anger: [[0, 0], [0.2, 1.2], [1.7, 1.2], [2, -0.5], [3.4, 0]], lid: [[0, 0], [0.2, 0.3], [0.8, -0.2], [1.8, 0.2], [2.1, 0.45], [2.9, 0.4], [3.4, 0]],
      ears: [[0, 0], [0.3, -1.2], [0.9, 1.2], [1.8, -0.9], [3, -0.6], [3.6, 0]], open: [[0.7, 0], [0.85, 1], [1.7, 0.8], [2, 0.3], [2.8, 0.3], [3, 0]], smile: [[0, 0], [0.2, -1], [0.85, 0.6], [1.8, -0.6], [3, -0.2], [3.6, 0]],
      armL: [[0.7, 0], [0.9, 1], [1.6, 1], [1.85, 0]], armR: [[0.7, 0], [0.9, 1], [1.6, 1], [1.85, 0]], tail: [[0, 0], [0.8, 1.2], [1.8, -0.8], [3, -0.6], [3.6, 0]], hold: [[0, 0], [0.7, 0.7], [1.8, 0.7], [2.2, 0]],
    },
    extra(p, t) { p.x += Math.sin(t * 60) * 0.012 * span(t, 0.1, 0.8); p.squash += Math.sin(t * 13) * 0.03 * span(t, 2, 3.1); },
    cues: [[0.05, "voice.surprise"], [0.86, "whirl"], [0.9, "burst"], [1.2, "whirl"], [1.5, "whirl"], [1.8, "land"], [2, "smoke"], [2.4, "smoke"], [2.2, "voice.sad"]],
  },
];

class Ember extends Performer {
  private ears = [new Whip(2, 170, 9), new Whip(2, 170, 9)];
  private tail = new Whip(7, 70, 7);
  private lift = new Whip(7, 60, 8);
  private crest = [new Spring(0, 90, 6), new Spring(0, 90, 6)];
  private due = 0;

  constructor(ctx: StageContext, sound: Sound) {
    super("ember", ctx, sound, skeleton(), { pitch: 1.12, signY: 1.72, glow: new Color(1, 0.36, 0.08), glowAmount: 0.3, patience: 6, breath: 2.4 });
    this.acts = { ...SCRIPT, win: mix(SCRIPT.win, joy) };
    this.fidgets = FIDGETS;
    this.pokes = POKES;
    this.shared.uRim.value.setRGB(0.75, 0.3, 0.1);
    this.mount(baked("ember", () => sculptBody(this.rig)), toyMaterial({
      key: "ember", uniforms: this.shared, paint: PAINT, head: "uniform float uPower; uniform vec2 uMouth;",
    }), { skin: true, env: 0.34 });
    const { material, eyes } = eyeMaterial({
      key: "ember", uniforms: this.shared, lid: "s.color = mix(vec3(0.80, 0.52, 0.30), vec3(0.84, 0.19, 0.018), smoothstep(-0.55, 0.0, p.y)) * (0.86 + 0.28 * fbm(s.p * vec3(30.0, 11.0, 30.0)));",
      iris: IRIS,
    });
    this.eyes = eyes;
    this.mount(eyeGeometry(EYE, this.rig.at("head")), material, { on: this.rig.get("head"), shadow: false, env: 0.22 });
    const flame = this.mount(baked("ember-flame", () => sculptFlame(this.rig)), flameMaterial({
      uniforms: { uTime: this.time, uPower: this.shared.uPower }, solid: 0.9,
      ramp: [[0.55, 0.022, 0.006], [1.25, 0.13, 0.008], [2.1, 0.55, 0.03], [2.7, 1.6, 0.35]],
    }), { skin: true, shadow: false });
    flame.renderOrder = 3;
  }

  protected pose(p: Pose, dt: number, t: number) {
    const b = (n: string) => this.rig.get(n);
    const root = b("root"), sq = p.squash;
    root.position.set(p.x, p.y, p.z);
    root.rotation.y = p.spin;
    root.scale.set(1 + sq * 0.5, 1 - sq, 1 + sq * 0.5);
    b("hips").rotation.set(p.lean * 0.35, 0, -p.sway * 0.5);
    b("chest").rotation.set(p.lean * 0.65, p.turn * 0.12, -p.sway * 0.6);
    // A deep bow must not push the chin into the ruff.
    const head = b("head");
    head.rotation.set(p.nod - p.lean * 0.55, p.turn * 0.88, -p.tilt + p.sway * 0.4, "YXZ");
    head.position.y += p.nod < 0 ? -p.nod * 0.03 : -p.nod * 0.05;
    head.position.z += Math.max(0, p.nod) * 0.1;
    const { rate } = this;
    (["L", "R"] as const).forEach((n, i) => {
      const s = i ? -1 : 1, up = p.ears + (i ? p.earR : p.earL), arm = i ? p.armR : p.armL, wave = i ? p.waveR : p.waveL;
      const w = this.ears[i];
      const flick = Math.max(0, Math.sin(t * 0.9 + i * 2.1) - 0.985) * 40 * Math.sin(t * 38);
      w.step(-up * 0.42 + flick * 0.3 + (rate.y * -0.09) + s * rate.turn * 0.05 + s * rate.sway * 0.12, dt);
      const e = w.get(0), f = w.get(1);
      b("ear" + n).rotation.set(e > 0 ? -e * 0.5 : e * 0.25, s * Math.max(0, e) * 0.5, -s * (e > 0 ? e * 1.25 : e * 0.32));
      b("tip" + n).rotation.set(-f * 0.3, 0, -s * f * 0.8);
      const a = Math.max(-0.3, arm), paw = b("paw" + n), upper = b("arm" + n);
      upper.position.y += a * 0.05;
      upper.rotation.x = -a * 0.5;
      paw.position.x += s * a * (0.11 + wave * 0.08);
      paw.position.y += a * 0.4 - Math.abs(wave) * a * 0.02;
      paw.position.z += a * 0.13 + Math.max(0, a) * p.lean * 0.4;
      paw.rotation.set(-a * 1.35, 0, -s * a * 0.25 - s * wave * a * 0.4);
    });
    const wag = Math.sin(t * (3 + p.wag * 8)) * (0.07 + p.wag * 0.17);
    this.tail.step(wag - rate.turn * 0.02 - p.sway * 0.4 - rate.x * 0.25, dt);
    this.lift.step(-p.tail * 0.22 + rate.y * 0.05 + Math.sin(t * 1.7) * 0.04, dt);
    for (let i = 0; i < TAIL.length; i++) {
      const bone = b("tail" + i), droop = Math.max(0, -p.tail);
      bone.rotation.set(this.lift.get(i) * (i ? 0.25 : 0.5), -this.tail.get(i) * 0.4, -this.tail.get(i) * 0.55 - (i > 1 ? droop * 0.24 : 0));
      const g = 1 + p.glow * (i < 2 ? 0.02 : 0.05) + Math.sin(t * 5 - i) * 0.015;
      bone.scale.setScalar(g);
    }
    const [cx, cz] = this.crest;
    cx.step(rate.turn * -0.05 + p.sway - rate.x * 0.2 + Math.sin(t * 3.1) * 0.05, dt);
    cz.step(rate.y * 0.12 - 0.05, dt);
    for (const n of ["crest0", "crest1"]) b(n).rotation.set(-cz.x * 0.4, 0, cx.x * 0.6);
    const k = Math.max(0.35, 1 + p.glow * 0.45);
    b("crest0").scale.set(0.5 + k * 0.5, k - rate.y * 0.05, 0.5 + k * 0.5);
  }

  protected shed(p: Pose, dt: number) {
    this.due += dt * (13 + Math.max(0, p.glow) * 34) * (1 + p.glow * 0.5);
    while (this.due > 1) {
      this.due--;
      const i = 3 + Math.floor(this.rand() * 4), hot = this.rand();
      this.emit({
        kind: "glow", at: this.spot("tail" + i, (this.rand() - 0.5) * 0.22, this.rand() * 0.15, (this.rand() - 0.5) * 0.2, this.v),
        color: hot > 0.6 ? HOT : WARM, size: 0.045 + this.rand() * 0.06, life: 0.9 + this.rand() * 1.2,
        velocity: new Vector3((this.rand() - 0.5) * 0.25, 0.35 + this.rand() * 0.4, (this.rand() - 0.5) * 0.2), lift: 0.3, drag: 0.5, sway: 0.03,
      });
    }
  }

  protected burst(power: number) {
    const at = this.spot("head", 0, 0.5, 0, new Vector3());
    for (let i = 0; i < 26 * power; i++) {
      const a = this.rand() * 6.28, s = 0.7 + this.rand() * 1.5;
      this.emit({ kind: i % 4 ? "glow" : "star", at, color: i % 3 ? WARM : HOT, size: i % 4 ? 0.09 : 0.2, life: 0.7 + this.rand() * 0.7, velocity: new Vector3(Math.cos(a) * s, 0.9 + this.rand() * 1.6, Math.sin(a) * s), lift: -1.6, drag: 1.6 });
    }
  }

  protected override cue(name: string) {
    if (name === "sneeze") {
      const at = this.spot("head", 0, 0.12, 0.45, new Vector3());
      const dir = this.spot("head", 0, 0, 1.6, new Vector3()).sub(at).normalize();
      for (let i = 0; i < 18; i++) {
        this.emit({ kind: i % 5 ? "glow" : "puff", at, color: i % 5 ? HOT : SMOKE, size: i % 5 ? 0.09 : 0.22, life: 0.5 + this.rand() * 0.6, velocity: dir.clone().multiplyScalar(1 + this.rand() * 1.6).add(new Vector3(this.rand() - 0.5, this.rand() * 0.6, this.rand() - 0.5)), drag: 2.4, lift: -0.5 });
      }
      this.say("companion.surprise", 0.7, 1.3);
    } else if (name === "whirl") {
      for (let i = 0; i < 22; i++) {
        const a = (i / 22) * 6.28 * 2;
        this.emit({ kind: "glow", at: this.v.set(Math.cos(a) * 0.62, 0.1 + (i / 22) * 1.2, Math.sin(a) * 0.62), color: i % 2 ? HOT : WARM, size: 0.12, life: 0.6 + this.rand() * 0.3, velocity: new Vector3(-Math.sin(a) * 1.5, 0.9, Math.cos(a) * 1.5), drag: 1 });
      }
      this.say("prop.lantern", 0.5, 0.9);
    } else if (name === "puff" || name === "smoke") {
      const big = name === "smoke";
      for (const s of [1, -1]) for (let i = 0; i < (big ? 4 : 2); i++) {
        const at = big ? this.spot("crest0", s * 0.05, 0.1, 0, new Vector3()) : this.spot("head", s * 0.06, 0.13, 0.46, new Vector3());
        this.emit({ kind: "puff", at, color: SMOKE, size: big ? 0.24 : 0.14, life: 0.9, velocity: new Vector3(s * (big ? 0.15 : 0.6), big ? 0.7 : 0.05, big ? 0 : 0.5), drag: 2, lift: 0.4 });
      }
    }
  }
}
const WARM = new Color(3, 0.62, 0.06), HOT = new Color(3.4, 1.8, 0.4), SMOKE = new Color(0.16, 0.13, 0.14);

export const info: CompanionInfo = {
  id: "ember", name: "Ember", tagline: "Kindled from the last spark of a campfire",
  async load(ctx, sound) {
    // Sculpting takes a moment. Let the page draw its loading screen first.
    await new Promise((done) => setTimeout(done));
    return new Ember(ctx, sound);
  },
};
