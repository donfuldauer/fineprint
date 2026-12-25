// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Color, TorusGeometry, Vector3 } from "three";
import type { CompanionInfo, Sound, StageContext } from "../contracts";
import { hop, hops, mix, SCRIPT, span, type Performance, type Pose } from "./acting";
import { eyeGeometry, eyeMaterial, flameMaterial, toyMaterial } from "./materials";
import { Performer } from "./performer";
import { Rig, Whip } from "./rig";
import { Assembly, baked, Blaze, leaf, pillow, random, Sculpt, type Baked, type Paint, type V3 } from "./sculpt";

const TAIL: V3[] = [[0, 0.5, -0.02], [0, 0.36, -0.04], [0.03, 0.23, -0.1], [0.1, 0.13, -0.2], [0.22, 0.09, -0.3]];

function skeleton(): Rig {
  const r = new Rig().add("root", null, [0, 0, 0]).add("body", "root", [0, 0.55, 0]).add("head", "body", [0, 0.82, 0])
    .add("hood0", "head", [0, 1.26, -0.1]).add("hood1", "hood0", [0.02, 1.46, -0.14]).add("hood2", "hood1", [0.13, 1.56, -0.24]);
  for (const [s, n] of [[1, "L"], [-1, "R"]] as const) {
    r.chain("ant" + n, "head", [[s * 0.15, 1.24, 0.12], [s * 0.26, 1.38, 0.14], [s * 0.4, 1.48, 0.13]])
      .add("paw" + n, "body", [s * 0.12, 0.6, 0.2])
      .chain("wing" + n, "body", [[s * 0.07, 0.7, -0.13], [s * 0.32, 0.8, -0.15], [s * 0.58, 0.88, -0.16]])
      .chain("hind" + n, "body", [[s * 0.06, 0.58, -0.13], [s * 0.26, 0.42, -0.14]]);
  }
  return r.chain("tail", "body", TAIL);
}

// Masks: x starry glass, y fluff, z hood trim, w face. Wings: z 2 fore or 3 hind, x across, y along.
const GLASS: Omit<Paint, "bone"> = { color: 0x1c1240, rough: 0.14, mask: [1, 0, 0, 0] };
const FLUFF: Omit<Paint, "bone"> = { color: 0xcdbdf2, rough: 0.95, mask: [0, 1, 0, 0] };
const FACE: Omit<Paint, "bone"> = { color: 0x05030c, rough: 0.35, mask: [0, 0, 0, 1] };
const TRIM: Omit<Paint, "bone"> = { color: 0xd8c08a, rough: 0.3, metal: 1, mask: [0, 0, 1, 0] };

function sculptMoth(rig: Rig): Baked {
  const a = new Assembly(rig);
  a.shade = 0.8;
  const s = new Sculpt();
  s.blob([0, 0.55, 0], [0.225, 0.22, 0.2], { ...GLASS, bone: "body" });
  s.limb(TAIL[0], TAIL[1], 0.2, 0.15, { ...GLASS, bone: "tail0" }, { k: 0.08 });
  s.limb(TAIL[1], TAIL[2], 0.15, 0.095, { ...GLASS, bone: "tail1" }, { k: 0.06 });
  s.limb(TAIL[2], TAIL[3], 0.095, 0.045, { ...GLASS, bone: "tail2" }, { k: 0.05 });
  s.limb(TAIL[3], TAIL[4], 0.045, 0.006, { ...GLASS, bone: "tail3" }, { k: 0.04 });
  for (const [x, n] of [[1, "L"], [-1, "R"]] as const) {
    s.limb([x * 0.14, 0.6, 0.12], [x * 0.12, 0.5, 0.23], 0.05, 0.046, { ...GLASS, bone: "paw" + n }, { k: 0.03 });
    s.blob([x * 0.115, 0.485, 0.24], [0.052, 0.045, 0.05], { ...FLUFF, bone: "paw" + n }, { k: 0.012 });
  }
  a.sculpt(s, 0.029, 0.05);

  // Hood: a big soft egg with a long tip that falls back, hollowed for the face.
  const h = new Sculpt();
  h.blob([0, 1.04, -0.01], [0.4, 0.345, 0.36], { ...GLASS, bone: "head" });
  h.limb([0, 1.12, -0.04], [0.02, 1.47, -0.14], 0.31, 0.105, { ...GLASS, bone: "hood0" }, { k: 0.14 });
  h.limb([0.02, 1.47, -0.14], [0.13, 1.56, -0.24], 0.105, 0.058, { ...GLASS, bone: "hood1" }, { k: 0.08 });
  h.limb([0.13, 1.56, -0.24], [0.27, 1.47, -0.3], 0.058, 0.01, { ...GLASS, bone: "hood2" }, { k: 0.05 });
  h.blob([0, 1.0, 0.36], [0.285, 0.232, 0.2], { ...GLASS, bone: "head" }, { k: 0.05, carve: true });
  a.sculpt(h, 0.0335, 0.05);
  const face = new Sculpt().blob([0, 1.0, 0.03], [0.31, 0.255, 0.25], { ...FACE, bone: "head" });
  a.sculpt(face, 0.045);
  // A moon charm at the tip.
  a.part(new TorusGeometry(0.034, 0.011, 6, 18), { ...TRIM, bone: "hood2" }, { at: [0.262, 1.452, -0.295] });

  // Ruff of down, two rows of tufts.
  const f = new Sculpt(), rand = random(3);
  f.ring([0, 0.755, -0.005], 0.2, 0.085, { ...FLUFF, bone: "body" }, { rot: [Math.PI / 2, 0, 0], squash: [1, 0.95, 1] });
  for (let row = 0; row < 2; row++) for (let i = 0; i < 13; i++) {
    const w = ((i + row * 0.5) / 13) * Math.PI * 2, c = Math.sin(w), q = Math.cos(w), out = row ? 0.36 : 0.41, y = row ? 0.63 : 0.72;
    const drop = 0.03 * rand() + (q > 0 ? 0.03 * q : 0);
    f.limb([c * 0.2, 0.77 - row * 0.03, q * 0.19], [c * out, y - drop, q * out * 0.93], 0.078, 0.02, { ...FLUFF, bone: "body" }, { k: 0.025 });
  }
  a.sculpt(f, 0.031);

  for (const [x, n] of [[1, "L"], [-1, "R"]] as const) {
    // Feathered antennae: a quill and a comb of barbs in one blade.
    const len = 0.44, w = 0.17;
    const blade = pillow(leaf(w, len, 0.42, 0.7), { depth: 0.012, rings: 5, around: 26, bend: (v) => { v.z -= Math.abs(v.x) * 0.35; } }).translate(0, len / 2, 0);
    a.part(blade, { ...FLUFF, bone: "ant" + n + "0" }, {
      at: [x * 0.15, 1.225, 0.13], rot: [0.08, 0, x * -0.72], local: (u, v) => [u / (w / 2), v / len, 4, 0],
      weights: (_x, y) => { const t = Math.max(0, Math.min(2, (y - 1.29) / 0.12)); return [["ant" + n + "0", Math.max(0, 1 - t)], ["ant" + n + "1", 1 - Math.abs(t - 1)], ["ant" + n + "2", Math.max(0, t - 1)]]; },
    });
    // Wings, modelled open and folded into a cloak by the pose.
    const fore = (q: number): [number, number] => {
      const c = Math.cos(q), d = Math.sin(q);
      const r = 0.36 + 0.11 * Math.pow(Math.max(0, Math.cos(q - 0.62)), 3) + 0.05 * Math.pow(Math.max(0, Math.cos(q + 0.75)), 6) + 0.012 * Math.cos(q * 9) * (c > 0 ? 1 : 0);
      return [c * r * 1.06, d * r * 0.78];
    };
    const hind = (q: number): [number, number] => {
      const c = Math.cos(q), d = Math.sin(q);
      const r = 0.24 + 0.1 * Math.pow(Math.max(0, Math.cos(q + 0.95)), 4) + 0.01 * Math.cos(q * 9);
      return [c * r, d * r * 1.05];
    };
    const curl = (v: Vector3) => { v.z -= 0.22 * v.x * v.x + 0.1 * v.y * v.y; };
    const g = pillow(fore, { depth: 0.014, rings: 6, around: 60, edge: 8, bend: curl }).translate(0.35, 0.05, 0).rotateZ(0.22);
    if (x < 0) g.scale(-1, 1, 1), flip(g);
    a.part(g, { ...GLASS, bone: "wing" + n + "0" }, {
      at: [x * 0.07, 0.7, -0.14], local: (u, v) => [Math.abs(u), v, 2, 0],
      weights: (px) => { const t = Math.max(0, Math.min(2, (Math.abs(px) - 0.18) / 0.2)); return [["wing" + n + "0", Math.max(0, 1 - t)], ["wing" + n + "1", 1 - Math.abs(t - 1)], ["wing" + n + "2", Math.max(0, t - 1)]]; },
    });
    const k = pillow(hind, { depth: 0.012, rings: 5, around: 44, edge: 8, bend: curl }).translate(0.2, -0.16, 0);
    if (x < 0) k.scale(-1, 1, 1), flip(k);
    a.part(k, { ...GLASS, bone: "hind" + n + "0" }, {
      at: [x * 0.06, 0.58, -0.155], local: (u, v) => [Math.abs(u), v, 3, 0],
      weights: (px, py) => { const t = Math.max(0, Math.min(1, (Math.hypot(px, py - 0.58) - 0.14) / 0.24)); return [["hind" + n + "0", 1 - t], ["hind" + n + "1", t]]; },
    });
  }
  return a.finish();
}
/** A mirrored geometry needs its triangles turned round again. */
function flip(g: { index: { array: ArrayLike<number> } | null }) {
  const v = g.index!.array as Uint16Array;
  for (let i = 0; i < v.length; i += 3) [v[i + 1], v[i + 2]] = [v[i + 2], v[i + 1]];
}

function sculptShadow(rig: Rig): Baked {
  const f = new Blaze(rig), r = random(9);
  const down: V3[] = [[0, 0.42, -0.02], [0, 0.3, -0.05], [0.03, 0.18, -0.11], [0.12, 0.08, -0.22], [0.3, 0.05, -0.36]];
  f.tube(down, (u) => 0.03 + 0.2 * Math.pow(Math.sin(Math.PI * Math.pow(0.18 + u * 0.82, 0.8)), 0.8) * (1 - u * 0.35), "tail", 5, 22, 16, 1, 0);
  for (let i = 0; i < 14; i++) {
    const w = r() * 6.28, q = 0.12 + r() * 0.16;
    f.lick([Math.cos(w) * q, 0.24 + r() * 0.2, Math.sin(w) * q - 0.05], 0.8, r(), "tail" + (i % 3), -1, 0.85);
  }
  return f.finish();
}

/* Space inside the glass: three depths of stars and a slow nebula. */
const HEAD = /* glsl */ `
  uniform float uPower; uniform vec2 uMouth;
  vec3 cosmos(vec3 p, vec3 view) {
    vec3 sky = vec3(0.0);
    for (int i = 0; i < 3; i++) {
      float depth = 0.05 + float(i) * 0.09;
      vec3 q = (p - view * depth) * (15.0 + float(i) * 6.0) + float(i) * 13.0;
      vec3 id = floor(q) + 57.0, c = vec3(hash1(id), hash1(id + 19.7), hash1(id + 41.3));
      float star = length(fract(q) - 0.25 - c * 0.5);
      float twinkle = 0.6 + 0.4 * sin(uTime * (1.4 + c.z * 3.0) + c.z * 60.0);
      sky += mix(vec3(0.75, 0.7, 1.0), vec3(1.0, 0.72, 0.95), c.z) * smoothstep(0.21, 0.03, star) * step(0.45, c.x) * twinkle * (1.7 - float(i) * 0.35);
    }
    vec3 q = (p - view * 0.16) * 3.2 + vec3(0.0, uTime * 0.05, uTime * 0.03);
    float cloud = fbm(q + fbm(q * 1.7) * 1.4);
    sky += mix(vec3(0.02, 0.03, 0.26), vec3(0.26, 0.045, 0.34), smoothstep(0.45, 0.8, cloud)) * smoothstep(0.46, 0.85, cloud) * 0.8;
    return sky;
  }`;
const PAINT = /* glsl */ `
  vec3 p = s.p;
  float n = fbm(p * 9.0), power = 1.0 + uPower * 0.8;
  if (s.mask.z > 3.5) {
    /* Antenna: comb of down on a dark quill, lit at the tips. */
    float across = s.mask.x, v = s.mask.y;
    float barb = abs(fract(v * 15.0 - abs(across) * 1.8) - 0.5) * 2.0;
    float gap = smoothstep(0.42 + fwidth(barb), 0.30, barb) * smoothstep(0.12, 0.3, abs(across));
    s.color = mix(vec3(0.30, 0.19, 0.62), vec3(0.72, 0.62, 0.95), abs(across) * 0.7 + v * 0.3) * mix(1.0, 0.22, gap);
    s.glow = vec3(0.22, 0.14, 0.62) * smoothstep(0.35, 1.0, v) * (1.0 - gap) * power;
    s.rough = 0.9; s.coat = 0.0;
    return;
  }
  if (s.mask.z > 1.5) {
    /* Wings: night sky, pale veins, a band of moons and one great eye. */
    bool fore = s.mask.z < 2.5;
    vec2 q = s.mask.xy, eye = fore ? vec2(0.47, 0.13) : vec2(0.23, -0.2);
    float size = fore ? 0.118 : 0.075, r = length((q - eye) * vec2(1.0, 1.12)) / size;
    float w = atan(q.y + (fore ? 0.0 : 0.05), q.x), reach = length(q);
    float vein = abs(fract(w * 4.2 + reach * 0.5) - 0.5) * reach;
    float e = fwidth(reach) * 0.8 + 0.001;
    float line = smoothstep(0.012 + e, 0.006, vein) * smoothstep(0.05, 0.16, reach) * smoothstep(0.95, 1.15, r);
    vec3 base = mix(vec3(0.014, 0.008, 0.062), vec3(0.075, 0.035, 0.27), smoothstep(0.1, 0.75, reach + (n - 0.5) * 0.3));
    base = mix(base, vec3(0.36, 0.17, 0.56), smoothstep(fore ? 0.56 : 0.30, fore ? 0.86 : 0.48, reach + (n - 0.5) * 0.12) * 0.75);
    s.color = mix(base, vec3(0.66, 0.52, 0.95), line * 0.7);
    s.glow = cosmos(p, s.view) * 0.42 + vec3(0.16, 0.09, 0.42) * line * power;
    float ring = smoothstep(0.10, 0.0, abs(r - 0.92)) + smoothstep(0.08, 0.0, abs(r - 0.62)) * 0.8;
    float inside = smoothstep(1.02, 0.94, r);
    s.color = mix(s.color, vec3(0.012, 0.006, 0.03), inside);
    s.glow *= 1.0 - inside;
    s.glow += (vec3(0.95, 0.72, 0.36) * ring * 1.15 + vec3(0.25, 0.85, 1.5) * smoothstep(0.42, 0.12, r)) * max(power, 0.12);
    s.rough = 0.35; s.coat = 0.5;
    s.height = line * 0.003;
    return;
  }
  if (s.mask.y > 0.5) {
    float down = fbm(vec3(p.x * 34.0, p.y * 15.0, p.z * 34.0));
    s.color = mix(vec3(0.24, 0.15, 0.46), vec3(0.74, 0.65, 0.92), smoothstep(0.25, 0.75, down * 0.7 + s.ao * 0.35)) * 0.92;
    s.height = down * 0.014; s.rough = 0.95; s.coat = 0.0;
    s.glow = vec3(0.03, 0.015, 0.09);
    return;
  }
  if (s.mask.w > 0.5) {
    /* Nothing in the hood but two eyes and, sometimes, a grin. */
    s.color = vec3(0.005, 0.003, 0.012); s.coat = 0.0; s.rough = 0.8;
    s.glow = vec3(0.045, 0.02, 0.12) * smoothstep(0.7, 0.2, s.facing);
    s.glow += vec3(0.05, 0.05, 0.16) * exp(-dot(vec2(abs(p.x) - 0.12, p.y - 1.0), vec2(abs(p.x) - 0.12, p.y - 1.0)) * 60.0) * max(power, 0.0);
    vec2 q = vec2(p.x / 0.088, (p.y - 0.872) / 0.075);
    float grin = max(smoothstep(0.45, 0.85, abs(uMouth.x)), smoothstep(0.1, 0.4, uMouth.y));
    float w = max(1.0 - q.x * q.x, 0.0), top = uMouth.x * (q.x * q.x * 0.7 - 0.25), low = top - (0.16 + uMouth.y * 0.9) * sqrt(w);
    float e = fwidth(q.y);
    float m = smoothstep(-e, e, top + 0.04 * w - q.y) * smoothstep(-e, e, q.y - low) * step(abs(q.x), 1.0) * step(0.1, p.z);
    s.glow += vec3(0.55, 0.75, 1.7) * m * grin;
    return;
  }
  if (s.mask.z > 0.5) { s.coat = 0.0; return; }
  /* Glass. */
  vec3 sky = cosmos(p, s.view);
  float rim = pow(1.0 - s.facing, 2.4);
  s.color = mix(vec3(0.010, 0.007, 0.040), vec3(0.030, 0.016, 0.115), n);
  s.glow = sky * (0.75 + 0.35 * uPower) * smoothstep(0.05, 0.5, s.facing);
  s.glow += mix(vec3(0.10, 0.10, 0.80), vec3(0.42, 0.16, 0.85), smoothstep(0.3, 1.3, p.y)) * rim * 0.42 * power;
  s.rough = 0.10;
  /* Embroidered hem around the face and a crescent on the brow. */
  if (p.y > 0.7) {
    float hem = length(vec2(p.x / 0.285, (p.y - 1.0) / 0.232));
    float front = smoothstep(0.12, 0.2, p.z), e = fwidth(hem);
    float band = smoothstep(0.045 + e, 0.045 - e, abs(hem - 1.10)) + smoothstep(0.02 + e, 0.02 - e, abs(hem - 1.23));
    float turn = atan(p.x, p.y - 1.0);
    float bead = smoothstep(0.075, 0.05, length(vec2((fract(turn * 26.0 / 6.2831853) - 0.5) * 0.30, hem - 1.335)));
    band = clamp(band + bead, 0.0, 1.0) * front;
    s.color = mix(s.color, vec3(0.80, 0.55, 0.24), band);
    s.metal = band; s.rough = mix(s.rough, 0.3, band); s.glow = mix(s.glow, vec3(0.16, 0.09, 0.03), band);
    s.height = band * 0.006;
    vec2 q = (p.xy - vec2(0.0, 1.292)) / 0.05;
    float moon = max(length(q) - 1.0, 0.86 - length(q - vec2(0.0, 0.46)));
    float em = fwidth(q.x);
    s.glow = mix(s.glow, vec3(1.5, 1.35, 2.3) * max(power, 0.15), smoothstep(em, -em, moon) * front);
  }`;

const IRIS = /* glsl */ `
  float r = length(q);
  float up = smoothstep(0.9, -0.9, q.y);
  vec3 c = mix(vec3(0.42, 0.28, 1.9), vec3(0.42, 1.25, 1.95), up);
  c = mix(c, vec3(1.5, 1.8, 2.2), smoothstep(0.75, 0.15, length(q - vec2(0.0, -0.25))) * 0.7);
  float slit = length(q * vec2(1.0 / (0.30 + uPupil * 0.22), 1.0 / (0.52 + uPupil * 0.22)));
  float hole = smoothstep(1.08, 0.92, slit);
  c = mix(c, vec3(0.02, 0.01, 0.10), hole);
  float shine = sparkle(q * 1.05);
  c = mix(c, vec3(2.0, 2.1, 2.3), shine);
  s.glow = c * 0.78 * (1.0 + uPower * 0.35) * smoothstep(1.06, 0.92, length(p));
  s.color = vec3(0.01);`;

const FIDGETS: Performance[] = [
  { // A slow roll in the air, wings out.
    seconds: 2.8,
    tracks: { spin: [[0.2, 0], [2.3, Math.PI * 2]], y: [[0, 0], [0.8, 0.22], [1.7, 0.2], [2.6, 0]], special: [[0, 0], [0.6, 1.1, "b"], [2, 1], [2.8, 0]], sway: [[0.2, 0], [0.8, 0.22], [1.8, 0.18], [2.5, 0]], happy: [[0.7, 0], [0.85, 1], [1.8, 1], [1.95, 0]], smile: [[0.3, 0], [0.7, 0.6], [2.2, 0.5], [2.7, 0]], ears: [[0, 0], [0.5, 0.6], [2.5, 0]], glow: [[0.2, 0], [1, 0.6], [2.7, 0]] },
  },
  { // Sees something nobody else can see.
    seconds: 3,
    tracks: { eyeX: [[0, 0], [0.1, 0.3], [1, 0.3], [1.1, -0.3], [2, -0.3], [2.1, 0]], turn: [[0.1, 0], [0.7, 0.4], [1, 0.4], [1.7, -0.45], [2, -0.45], [2.6, 0]], lid: [[0, 0], [0.1, -0.2], [1.8, 0.3], [2.6, 0]], earL: [[0, 0], [0.2, 1, "o"], [1, 0.8], [1.4, 0]], earR: [[0.9, 0], [1.1, 1, "o"], [2, 0.8], [2.5, 0]], tilt: [[1, 0], [1.7, 0.2], [2.1, 0.2], [2.7, 0]], hold: [[0, 0], [0.1, 1], [2.2, 1], [2.8, 0]] },
  },
  { // Winks out for a heartbeat.
    seconds: 2.4,
    tracks: { hide: [[0.3, 0], [0.7, 1, "i"], [1.1, 1], [1.4, 0, "b"]], lid: [[0.1, 0], [0.4, 0.8], [1.2, 0.8], [1.5, -0.2], [2, 0]], glow: [[0, 0], [0.6, -0.8], [1.35, 1.2], [2.2, 0]], special: [[1.1, 0], [1.4, 1, "b"], [1.9, 0.6], [2.4, 0]], smile: [[1.2, 0], [1.5, 0.7], [2.1, 0.6], [2.4, 0]] },
    cues: [[0.5, "melt"], [1.15, "rise"]],
  },
];
const POKES: Performance[] = [
  { // The finger goes a little too far in.
    seconds: 1.3,
    tracks: { squash: [[0, 0], [0.1, 0.17, "o"], [0.28, -0.12], [0.5, 0.05], [0.8, 0]], lid: [[0, 0], [0.08, 1], [0.2, 1], [0.32, -0.25], [0.9, 0]], ears: [[0, 0], [0.1, -0.9, "o"], [0.35, 0.8], [1.3, 0]], special: [[0, 0], [0.12, -0.2], [0.3, 0.6, "b"], [1.3, 0]], smile: [[0, 0], [0.4, 0.5], [1, 0.4], [1.3, 0]], tilt: [[0.1, 0], [0.4, 0.2, "b"], [1.2, 0]], glow: [[0, 0], [0.2, 0.7], [1.3, 0]] },
    cues: [[0.02, "voice.chirp"], [0.03, "chime"]],
  },
  { // Somersault.
    seconds: 1.7,
    tracks: { ...hops(hop(0, 0.35, 0.6)), spin: [[0.1, 0], [0.8, Math.PI * 2]], special: [[0, 0], [0.25, 1.2, "b"], [1.1, 0.8], [1.7, 0]], happy: [[0.1, 0], [0.2, 1], [1.2, 1], [1.35, 0]], smile: [[0, 0], [0.2, 0.7], [1.4, 0.6], [1.7, 0]], ears: [[0, 0], [0.2, 1], [1.7, 0]], armL: [[0, 0], [0.3, 1], [1.1, 0.8], [1.5, 0]], armR: [[0, 0], [0.3, 1], [1.1, 0.8], [1.5, 0]] },
    cues: [[0.05, "voice.happy"], [0.3, "sign.heart"], [0.35, "chime"]],
  },
  { // Wraps itself up and glares.
    seconds: 1.8,
    tracks: { special: [[0, 0], [0.15, -1, "o"], [1.4, -0.9], [1.8, 0]], anger: [[0, 0], [0.12, 1.2], [1.4, 1.1], [1.8, 0]], lid: [[0, 0], [0.12, 0.45], [1.4, 0.45], [1.7, 0]], ears: [[0, 0], [0.15, -1, "o"], [1.4, -0.8], [1.8, 0]], glow: [[0, 0], [0.2, -0.3], [0.5, 0.8], [1.8, 0]], nod: [[0, 0], [0.2, 0.16], [1.4, 0.14], [1.8, 0]], y: [[0, 0], [0.2, -0.06], [1.4, -0.05], [1.8, 0]], smile: [[0, 0], [0.12, -0.9], [1.5, -0.8], [1.8, 0]] },
    extra(p, t) { p.turn += Math.sin(t * 9) * 0.08 * span(t, 0.3, 1.3); },
    cues: [[0.05, "voice.surprise"], [0.4, "smoke"], [0.9, "smoke"]],
  },
  { // Melts into the table and comes back enormous.
    seconds: 3.9,
    tracks: {
      hide: [[0, 0], [0.45, 1, "i"], [1.35, 1], [1.62, 0, "o"]], squash: [[1.4, 0], [1.62, -0.35, "o"], [1.95, 0.12], [2.2, -0.05], [2.5, 0]], special: [[0, 0], [0.4, -1], [1.35, -1], [1.65, 1.6, "o"], [2.5, 1.4], [3, 0]], anger: [[1.3, 0], [1.5, 1.2], [2.4, 1.1], [2.75, 0]], lid: [[0, 0], [0.3, 1], [1.4, 1], [1.55, -0.2], [2.4, 0.1], [2.8, 0]],
      y: [[1.35, 0], [1.65, 0.36, "o"], [2.4, 0.3], [2.9, 0]], glow: [[0, 0], [0.4, -0.9], [1.35, -0.9], [1.6, 1.6, "o"], [2.4, 1.1], [3.2, 0]], ears: [[0, 0], [0.4, -1.2], [1.35, -1.2], [1.6, 1.4, "o"], [2.5, 1], [3.3, 0]], armL: [[1.4, 0], [1.65, 1.1, "b"], [2.4, 1], [2.8, 0]], armR: [[1.4, 0], [1.65, 1.1, "b"], [2.4, 1], [2.8, 0]], open: [[1.45, 0], [1.6, 1, "o"], [2.3, 0.8], [2.6, 0]], smile: [[1.3, 0], [1.6, 0.9], [3.4, 0.7], [3.9, 0]], happy: [[2.7, 0], [2.85, 1], [3.5, 1], [3.65, 0]], hold: [[0, 0], [0.3, 1], [1.5, 1], [1.9, 0]],
    },
    extra(p, t) { p.x += Math.sin(t * 48) * 0.012 * span(t, 1.65, 2.3); },
    cues: [[0.02, "voice.surprise"], [0.3, "melt"], [0.9, "eyes"], [1.4, "rise"], [1.5, "boo"], [2.9, "voice.happy"]],
  },
];

class Umbra extends Performer {
  private wings = [new Whip(3, 90, 8), new Whip(3, 90, 8)];
  private ants = [new Whip(3, 150, 7), new Whip(3, 150, 7)];
  private tail = [new Whip(5, 60, 7), new Whip(5, 60, 7)];
  private hood = [new Whip(3, 80, 7), new Whip(3, 80, 7)];

  private due = 0;

  constructor(ctx: StageContext, sound: Sound) {
    super("umbra", ctx, sound, skeleton(), { pitch: 1.3, signY: 1.72, glow: new Color(0.42, 0.24, 1), glowAmount: 0.2, patience: 6, breath: 1.5 });
    this.acts = {
      ...SCRIPT,
      hello: mix(SCRIPT.hello, { tracks: { special: [[0.2, 0], [0.6, 0.8, "b"], [1.8, 0.7], [2.3, 0]] }, cues: [...SCRIPT.hello.cues!, [0.5, "chime"]] }),
      gasp: mix(SCRIPT.gasp, { tracks: { special: [[0, 0], [0.12, 1.2, "o"], [0.5, -0.8], [1.3, -0.8], [1.8, 0]] } }),
      taunt: mix(SCRIPT.taunt, { tracks: { special: [[0.2, 0], [0.5, 1.1, "b"], [1.9, 1], [2.4, 0]], glow: [[0.2, 0], [0.5, 0.8], [2, 0.7], [2.5, 0]] } }),
      win: mix(SCRIPT.win, { tracks: { y: [[0.1, 0], [0.3, -0.08], [0.8, 0.5, "o"], [3.4, 0.42], [4.2, 0]] }, cues: [[0.3, "voice.happy"], [0.6, "burst"], [1.4, "chime"], [1.8, "burst"], [2.4, "voice.happy"], [2.6, "burst"]] }),
      lose: mix(SCRIPT.lose, { tracks: { y: [[0.3, 0], [1.1, -0.1, "i"], [3.7, -0.1], [4.3, 0]], hide: [[0.4, 0], [1.2, 0.14], [3.6, 0.14], [4.2, 0]] } }),
    };
    this.fidgets = FIDGETS;
    this.pokes = POKES;
    this.hover = 0.35;
    this.shared.uRim.value.setRGB(0.10, 0.07, 0.4);
    this.mount(baked("umbra", () => sculptMoth(this.rig)), toyMaterial({
      key: "umbra", uniforms: this.shared, paint: PAINT, head: HEAD, physical: true, params: { clearcoat: 0.8, clearcoatRoughness: 0.06 },
    }), { skin: true, env: 0.24 });
    const { material, eyes } = eyeMaterial({
      key: "umbra", uniforms: this.shared, iris: IRIS, lid: "s.color = vec3(0.006, 0.003, 0.014); s.coat = 0.0;", lash: [0.004, 0.002, 0.01], lashGlow: [0.45, 1.25, 1.9], lidRough: 0.9, sink: 0,
    });
    this.eyes = eyes;
    this.mount(eyeGeometry({ at: [0.122, 1.0, 0.238], size: [0.088, 0.122], depth: 0.045, yaw: 0.3, roll: 0.12 }, this.rig.at("head")), material, { on: this.rig.get("head"), shadow: false, env: 0.2 });
    const mist = this.mount(baked("umbra-shadow", () => sculptShadow(this.rig)), flameMaterial({
      uniforms: { uTime: this.time, uPower: this.shared.uPower }, solid: 0.94, speed: -0.55, rise: -0.62, wild: 0.8,
      ramp: [[0.16, 0.05, 0.42], [0.05, 0.016, 0.16], [0.02, 0.008, 0.075], [0.012, 0.005, 0.045]],
    }), { skin: true, shadow: false });
    mist.renderOrder = 3;
  }

  protected pose(p: Pose, dt: number, t: number) {
    const b = (n: string) => this.rig.get(n), { rate } = this;
    const float = 0.06 + Math.sin(t * 1.5) * 0.035;
    const sq = p.squash, root = b("root"), hide = Math.min(1, Math.max(0, p.hide));
    root.position.set(p.x + Math.sin(t * 0.8) * 0.02, (p.y + float) * (1 - hide), p.z);
    root.rotation.y = p.spin;
    root.scale.set((1 + sq * 0.5) * (1 + hide * 0.25), Math.max(0.012, (1 - sq) * (1 - hide)), (1 + sq * 0.5) * (1 + hide * 0.25));
    b("body").rotation.set(p.lean * 0.9, 0, -p.sway);
    const head = b("head");
    head.rotation.set(p.nod * 0.9 - p.lean * 0.4, p.turn * 0.9, -p.tilt + p.sway * 0.3, "YXZ");
    head.position.y += Math.sin(t * 1.5 - 0.8) * 0.01;
    const [hx, hz] = this.hood;
    hx.step(rate.turn * 0.07 - p.sway * 0.5 + Math.sin(t * 0.9) * 0.08, dt);
    hz.step(rate.y * -0.1 + p.nod * 0.3 + Math.min(0, p.ears) * -0.3, dt);
    for (let i = 0; i < 3; i++) b("hood" + i).rotation.set(hz.get(i) * (i ? 0.5 : 0.25), hx.get(i) * (i ? 0.7 : 0.25), hx.get(i) * 0.3);

    (["L", "R"] as const).forEach((n, i) => {
      const s = i ? -1 : 1, up = p.ears + (i ? p.earR : p.earL), arm = i ? p.armR : p.armL, wave = i ? p.waveR : p.waveL;
      const ant = this.ants[i];
      ant.step(up * 0.42 - rate.y * 0.06 + s * rate.turn * 0.04 + Math.sin(t * 1.9 + i * 1.3) * 0.06, dt);
      for (let k = 0; k < 3; k++) b("ant" + n + k).rotation.set(-ant.get(k) * 0.12, 0, s * ant.get(k) * (k ? 0.5 : 0.55));
      // Folded, the wings hang as a cloak around the shoulders. Open, they beat.
      const spread = Math.min(1.25, Math.max(0, 0.13 + p.special * 1.05 + Math.max(0, p.y) * 0.35));
      const beat = Math.sin(t * (2.2 + spread * 9) - 0.3) * (0.05 + spread * 0.26);
      const w = this.wings[i];
      w.step(spread, dt);
      for (let k = 0; k < 3; k++) {
        const o = w.get(k), fold = 1 - Math.min(1.1, o), flap = Math.sin(t * (2.2 + spread * 9) - 0.3 - k * 0.55) * (0.05 + spread * 0.22);
        b("wing" + n + k).rotation.set(0, -s * (fold * (k ? 0.62 : 0.05) + flap * (k ? 0.55 : 1) - o * 0.05), s * (k ? -fold * 0.06 : -fold * 1.02 + o * 0.12), "ZYX");
        if (k < 2) b("hind" + n + k).rotation.set(0, -s * (fold * (k ? 0.75 : 0.15) + beat * 0.8), s * (k ? 0 : -fold * 0.38 + o * 0.05), "ZYX");
      }
      const paw = b("paw" + n), a = Math.max(-0.2, arm);
      paw.position.x += s * (a * 0.17 + wave * a * 0.05);
      paw.position.y += a * 0.2 + Math.sin(t * 1.5 + i) * 0.006;
      paw.position.z += a * 0.13;
      paw.rotation.set(-a * 2.1, 0, -s * wave * a * 0.5 + s * a * 0.4);
    });
    const [tx, tz] = this.tail;
    tx.step(-p.sway * 0.8 - rate.x * 0.35 - rate.turn * 0.04 + Math.sin(t * 1.3) * 0.12 + Math.sin(t * (3 + p.wag * 6)) * p.wag * 0.2, dt);
    tz.step(rate.y * 0.07 + Math.sin(t * 1.1 + 1) * 0.08 + p.tail * 0.12, dt);
    for (let i = 0; i < TAIL.length; i++) b("tail" + i).rotation.set(tz.get(i) * 0.5, 0, tx.get(i) * 0.55);
    this.hover = 0.35 * (1 - hide) - hide * 0.45;

  }

  protected shed(p: Pose, dt: number) {
    this.due += dt * (8 + Math.max(0, p.glow) * 22);
    while (this.due > 1) {
      this.due--;
      const a = this.rand() * 6.28, smoky = this.rand() < 0.3;
      if (smoky) {
        this.emit({ kind: "puff", at: this.v.set(Math.cos(a) * 0.28 + p.x, 0.12, Math.sin(a) * 0.28 + p.z), color: SHADE, size: 0.34, life: 1.4, velocity: new Vector3(Math.cos(a) * 0.22, 0.05, Math.sin(a) * 0.22), drag: 0.6 });
      } else {
        this.emit({ kind: this.rand() < 0.25 ? "star" : "glow", at: this.v.set(Math.cos(a) * 0.5, 0.25 + this.rand() * 1.0, Math.sin(a) * 0.45), color: this.rand() < 0.5 ? LILAC : AZURE, size: 0.04 + this.rand() * 0.05, life: 1.4 + this.rand() * 1.2, velocity: new Vector3((this.rand() - 0.5) * 0.12, -0.12, (this.rand() - 0.5) * 0.12), sway: 0.05 });
      }
    }
  }

  protected burst(power: number) {
    const at = this.spot("body", 0, 0.3, 0, new Vector3());
    for (let i = 0; i < 28 * power; i++) {
      const a = this.rand() * 6.28, r = 0.9 + this.rand() * 1.5;
      this.emit({ kind: i % 2 ? "star" : "glow", at, color: i % 3 ? LILAC : AZURE, size: i % 2 ? 0.2 : 0.07, life: 0.9 + this.rand() * 0.8, velocity: new Vector3(Math.cos(a) * r, 0.3 + this.rand() * 1.5, Math.sin(a) * r), drag: 1.7, lift: -0.3 });
    }
    this.say("prop.crystal", 0.35, 1.2);
  }

  private smoke(n: number, speed: number, y = 0.15) {
    for (let i = 0; i < n; i++) {
      const a = (i / n) * 6.28 + this.rand() * 0.4;
      this.emit({ kind: "puff", at: this.v.set(Math.cos(a) * 0.2, y, Math.sin(a) * 0.2), color: SHADE, size: 0.42 + this.rand() * 0.2, life: 0.7 + this.rand() * 0.5, velocity: new Vector3(Math.cos(a) * speed, 0.25 + this.rand() * 0.4, Math.sin(a) * speed), drag: 2.6 });
    }
  }

  protected override cue(name: string) {
    if (name === "chime") this.say("prop.crystal", 0.3, 1.5);
    else if (name === "smoke") this.smoke(5, 0.6);
    else if (name === "melt") {
      this.smoke(12, 1);
      this.say("companion.sad", 0.4, 0.7);
    } else if (name === "eyes") {
      // Two glints in the puddle.
      for (const s of [1, -1]) this.emit({ kind: "glow", at: this.v.set(s * 0.13, 0.08, 0.2), color: AZURE, size: 0.16, life: 0.55 });
    } else if (name === "rise") {
      this.smoke(12, 1.4);
      this.burst(0.6);
    } else if (name === "boo") {
      this.burst(1);
      this.say("companion.surprise", 0.9, 0.6);
      this.ctx.shake(0.08);
    }
  }
}
const LILAC = new Color(1.6, 0.9, 2.8), AZURE = new Color(0.5, 1.6, 2.8), SHADE = new Color(0.045, 0.02, 0.11);

export const info: CompanionInfo = {
  id: "umbra", name: "Umbra", tagline: "Fell out of the night sky and liked the snacks",
  async load(ctx, sound) {
    // Sculpting takes a moment. Let the page draw its loading screen first.
    await new Promise((done) => setTimeout(done));
    return new Umbra(ctx, sound);
  },
};
