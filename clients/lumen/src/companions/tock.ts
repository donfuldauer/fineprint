// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Color, ExtrudeGeometry, LatheGeometry, Path, Shape, TorusGeometry, Vector2, Vector3, type BufferGeometry } from "three";
import type { CompanionInfo, Sound, StageContext } from "../contracts";
import { hop, hops, mix, SCRIPT, span, type Performance, type Pose } from "./acting";
import { eyeGeometry, eyeMaterial, toyMaterial } from "./materials";
import { Performer } from "./performer";
import { Rig, Spring, Whip } from "./rig";
import { Assembly, baked, leaf, pillow, Sculpt, type Baked, type Paint, type V3 } from "./sculpt";

const EYE_AT: V3 = [0.2, 1.035, 0.362];

function skeleton(): Rig {
  const r = new Rig().add("root", null, [0, 0, 0]).add("body", "root", [0, 0.16, 0]).add("head", "body", [0, 0.86, 0]);
  for (const [s, n] of [[1, "L"], [-1, "R"]] as const) {
    r.add("foot" + n, "root", [s * 0.17, 0.05, 0.08])
      .add("wing" + n, "body", [s * 0.44, 0.72, 0.02]).add("feather" + n, "wing" + n, [s * 0.5, 0.56, 0.02]).add("quill" + n, "feather" + n, [s * 0.52, 0.44, 0.0])
      .add("brow" + n, "head", [s * 0.09, 1.22, 0.34]).add("tuft" + n, "head", [s * 0.27, 1.28, 0.12]);
  }
  return r.add("beak", "head", [0, 0.93, 0.44]).add("gearA", "body", [-0.045, 0.51, 0.35]).add("gearB", "body", [0.1, 0.585, 0.34]).add("gearC", "body", [0.075, 0.42, 0.33])
    .add("key", "body", [0, 0.6, -0.46]).add("bell", "head", [0, 1.4, -0.02]).add("tailfan", "body", [0, 0.26, -0.4]);
}

/** Feather coordinates for the shader: across, along, and the flag. */
const barbs = (w: number, len: number) => (x: number, y: number): [number, number, number, number] => [x / (w * 0.5), Math.min(1, Math.abs(y / len)), 2, 0];

// Masks: x engraved shell, y enamel, z feather (along), w dial.
const BRASS: Omit<Paint, "bone"> = { color: 0xe0a83e, rough: 0.3, metal: 1 };
const COPPER: Omit<Paint, "bone"> = { color: 0xc9693a, rough: 0.32, metal: 1 };
const STEEL: Omit<Paint, "bone"> = { color: 0x8d8494, rough: 0.34, metal: 1 };
const DARK: Omit<Paint, "bone"> = { color: 0x3a2c2a, rough: 0.5, metal: 0.8 };
const TEAL: Omit<Paint, "bone"> = { color: 0x0f7f80, rough: 0.2, metal: 0, mask: [0, 1, 0, 0] };

function gear(teeth: number, radius: number, depth: number, spokes: number): BufferGeometry {
  const s = new Shape(), n = teeth * 4;
  for (let i = 0; i <= n; i++) {
    const a = ((i - 0.5) / n) * Math.PI * 2, r = i % 4 < 2 ? radius : radius * 0.8;
    s[i ? "lineTo" : "moveTo"](Math.cos(a) * r, Math.sin(a) * r);
  }
  for (let i = 0; i < spokes; i++) {
    const a = (i / spokes) * Math.PI * 2, w = Math.PI / spokes - 0.25, p = new Path();
    p.absarc(0, 0, radius * 0.62, a - w, a + w, false);
    p.absarc(0, 0, radius * 0.28, a + w * 0.7, a - w * 0.7, true);
    s.holes.push(p);
  }
  const g = new ExtrudeGeometry(s, { depth, bevelEnabled: true, bevelThickness: 0.006, bevelSize: 0.005, bevelSegments: 1, curveSegments: 4 });
  g.translate(0, 0, -depth / 2);
  return g;
}

/** Turned ring with a rounded, stepped profile, axis along z. */
function bezel(r: number, w: number, h: number): BufferGeometry {
  const pts = [[r - w, -h], [r - w, h * 0.3], [r - w * 0.8, h * 0.62], [r - w * 0.45, h * 0.72], [r - w * 0.3, h], [r + w * 0.3, h * 1.08], [r + w * 0.75, h * 0.8], [r + w, h * 0.2], [r + w, -h]];
  return new LatheGeometry(pts.reverse().map(([x, y]) => new Vector2(x, y)), 32).rotateX(Math.PI / 2);
}

function sculptOwl(rig: Rig): Baked {
  const a = new Assembly(rig);
  // Lower shell with a porthole cut into the belly.
  const s = new Sculpt();
  s.blob([0, 0.5, 0], [0.455, 0.42, 0.41], { ...BRASS, bone: "body", mask: [1, 0, 0, 0] });
  s.blob([0, 0.17, 0.02], [0.24, 0.1, 0.22], { ...COPPER, bone: "body" }, { k: 0.04 });
  s.limb([0, 0.51, 0.31], [0, 0.51, 0.7], 0.213, 0.213, { ...DARK, bone: "body" }, { k: 0.012, carve: true });
  a.sculpt(s, 0.047, 0.02);
  // Head: a flattened dome that dips into a heart-shaped face.
  const d = new Sculpt();
  d.blob([0, 1.08, -0.01], [0.455, 0.32, 0.39], { ...TEAL, bone: "head" });
  d.blob([0, 0.99, 0.02], [0.44, 0.2, 0.37], { ...TEAL, bone: "head" }, { k: 0.08 });
  for (const x of [1, -1]) d.blob([x * 0.2, 1.035, 0.235], [0.24, 0.235, 0.125], { ...BRASS, color: 0xf0d6a0, rough: 0.5, metal: 0.15, bone: "head", mask: [0, 0, 0, 1] }, { k: 0.03 });
  a.sculpt(d, 0.044, 0.02);

  // Seams.
  a.part(new TorusGeometry(0.445, 0.036, 10, 36).rotateX(Math.PI / 2), { ...BRASS, rough: 0.2, bone: "head" }, { at: [0, 0.855, 0], scale: [1, 0.8, 0.9] });
  a.part(new TorusGeometry(0.405, 0.024, 7, 36).rotateX(Math.PI / 2), { ...COPPER, bone: "body" }, { at: [0, 0.808, 0], scale: [1, 1, 0.9] });
  a.part(new LatheGeometry([[0.36, 0.76], [0.385, 0.8], [0.385, 0.92], [0.3, 0.96]].map(([x, y]) => new Vector2(x, y)), 32), { ...DARK, bone: "body" }, { scale: [1, 1, 0.9] });
  // Belly window and the works behind it.
  a.part(bezel(0.213, 0.033, 0.04), { ...COPPER, rough: 0.22, bone: "body" }, { at: [0, 0.51, 0.385], rot: [-0.02, 0, 0] });
  const lens = new Sculpt();
  lens.blob([0, 0.51, 0.2], [0.18, 0.18, 0.045], { bone: "body", color: 0xff9a2e, rough: 0.5, glow: 1, mask: [0, 0, 0, -1] });
  a.sculpt(lens, 0.04);
  a.part(gear(12, 0.115, 0.03, 5), { ...BRASS, rough: 0.25, bone: "gearA" }, { at: rig.at("gearA") });
  a.part(gear(9, 0.078, 0.026, 4), { ...STEEL, bone: "gearB" }, { at: rig.at("gearB") });
  a.part(gear(8, 0.066, 0.026, 3), { ...COPPER, bone: "gearC" }, { at: rig.at("gearC") });
  for (const g of ["gearA", "gearB", "gearC"]) {
    a.part(new LatheGeometry([[0.022, -0.02], [0.022, 0.026], [0.014, 0.034], [0, 0.036]].map(([x, y]) => new Vector2(x, y)), 10).rotateX(Math.PI / 2), { ...BRASS, bone: g }, { at: rig.at(g) });
  }

  for (const [x, n] of [[1, "L"], [-1, "R"]] as const) {
    a.part(bezel(0.166, 0.021, 0.036), { ...BRASS, rough: 0.2, bone: "head" }, { at: [x * EYE_AT[0], EYE_AT[1], EYE_AT[2] + 0.004], rot: [-0.03, x * 0.3, 0] });
    // Brow: a long blade that ends in the ear tuft.
    a.part(pillow(leaf(0.125, 0.4, 0.35, 0.8), { depth: 0.034, rings: 4, around: 20, bend: (v) => { v.z -= (v.y + 0.2) * (v.y + 0.2) * 0.75; } }), { ...BRASS, rough: 0.22, bone: "brow" + n }, { local: (u, v) => [u / 0.0625, (v + 0.2) / 0.4, 2, 0], at: [x * 0.235, 1.285, 0.365], rot: [-0.25, x * 0.32, x * -1.36] });
    for (const [i, [len, w, tilt, back]] of ([[0.36, 0.13, 0.5, 0.0], [0.28, 0.11, 0.86, -0.02], [0.24, 0.1, 0.2, -0.06]] as const).entries()) {
      const g = pillow(leaf(w, len, 0.4, 0.85), { depth: 0.026, rings: 4, around: 18 }).translate(0, len / 2, 0);
      a.part(g, { ...(i ? COPPER : BRASS), bone: "tuft" + n }, { local: barbs(w, len), at: [x * 0.27, 1.24, 0.1 + back], rot: [-0.25, 0, x * -tilt] });
    }
    // Wing: a cap and three rows of plates.
    a.part(pillow((w) => [Math.cos(w) * 0.165, Math.sin(w) * 0.17], { depth: 0.06, rings: 4, around: 20 }), { ...TEAL, bone: "wing" + n }, { at: [x * 0.478, 0.7, 0.0], rot: [0, x * 1.5, x * 0.16] });
    a.part(new LatheGeometry([[0.05, 0], [0.05, 0.014], [0.032, 0.03], [0, 0.034]].map(([u, v]) => new Vector2(u, v)), 14).rotateZ(-Math.PI / 2), { ...BRASS, rough: 0.2, bone: "wing" + n }, { at: [x * 0.53, 0.72, 0.0], scale: [x, 1, 1] });
    const fold = (y: number): [string, number][] => {
      const k = Math.max(0, Math.min(2, (0.6 - y) / 0.13));
      return [["wing" + n, Math.max(0, 1 - k)], ["feather" + n, 1 - Math.abs(k - 1)], ["quill" + n, Math.max(0, k - 1)]];
    };
    a.part(pillow(leaf(0.4, 0.62, 0.36, 0.72), { depth: 0.035, rings: 5, around: 20 }).rotateZ(Math.PI).translate(0, -0.31, 0), { ...TEAL, bone: "wing" + n }, { at: [x * 0.487, 0.82, 0.0], rot: [0.1, x * 1.52, x * 0.03], weights: (_x, y) => fold(y) });
    const rows: [string, number, number, number, Omit<Paint, "bone">][] = [["wing", 4, 0.65, 0.27, BRASS], ["feather", 3, 0.53, 0.28, COPPER], ["quill", 2, 0.41, 0.3, BRASS]];
    rows.forEach(([bone, count, y, len, paint], row) => {
      for (let i = 0; i < count; i++) {
        const u = i / (count - 1) - 0.5, w = 0.17;
        const g = pillow(leaf(w, len, 0.5, 0.5), { depth: 0.02, rings: 3, around: 16 }).rotateZ(Math.PI).translate(0, -len / 2, 0);
        a.part(g, { ...paint, bone: bone + n }, { local: barbs(w, len), at: [x * (0.528 - row * 0.006 + (i % 2) * 0.012 - Math.abs(u) * 0.03), y - Math.abs(u) * 0.02, -0.01 + u * (0.3 - row * 0.055)], rot: [-u * 0.42, x * (Math.PI / 2 - u * 0.5), x * (0.02 - row * 0.1)] });
      }
    });
    // Leg, ankle and three toes.
    const f = new Sculpt(), foot = "foot" + n;
    f.limb([x * 0.16, 0.18, 0.02], [x * 0.17, 0.07, 0.06], 0.045, 0.04, { ...STEEL, bone: foot });
    f.blob([x * 0.17, 0.066, 0.07], [0.075, 0.056, 0.075], { ...COPPER, bone: foot }, { k: 0.02 });
    for (const t of [-1, 0, 1]) {
      f.limb([x * 0.17 + t * 0.04, 0.056, 0.1], [x * 0.17 + t * 0.09, 0.04, 0.22 - Math.abs(t) * 0.03], 0.042, 0.034, { ...COPPER, bone: foot }, { k: 0.02 });
      f.limb([x * 0.17 + t * 0.092, 0.036, 0.225 - Math.abs(t) * 0.03], [x * 0.17 + t * 0.106, 0.012, 0.272 - Math.abs(t) * 0.03], 0.024, 0.006, { ...DARK, bone: foot }, { k: 0.01 });
    }
    a.sculpt(f, 0.029);
  }
  // Beak in two halves.
  a.part(pillow(leaf(0.13, 0.2, 0.4, 0.75), { depth: 0.07, rings: 5, around: 20 }).rotateZ(Math.PI).translate(0, -0.1, 0), { ...COPPER, rough: 0.24, bone: "head" }, { at: [0, 1.035, 0.44], rot: [0.26, 0, 0], scale: [1.15, 1.1, 1.1] });
  a.part(pillow(leaf(0.085, 0.11, 0.4, 0.8), { depth: 0.035, rings: 4, around: 16 }).rotateZ(Math.PI).translate(0, -0.055, 0), { ...DARK, bone: "beak" }, { at: [0, 0.905, 0.43], rot: [0.12, 0, 0] });

  // Winding key.
  const [, ky, kz] = rig.at("key");
  a.part(new LatheGeometry([[0.05, 0], [0.05, 0.03], [0.026, 0.04], [0.024, 0.14], [0.034, 0.15], [0.03, 0.17], [0, 0.174]].map(([x, y]) => new Vector2(x, y)), 14).rotateX(-Math.PI / 2), { ...STEEL, bone: "key" }, { at: [0, ky, kz + 0.06] });
  for (const x of [1, -1]) a.part(new TorusGeometry(0.075, 0.021, 8, 20), { ...BRASS, rough: 0.2, bone: "key" }, { at: [x * 0.082, ky, kz - 0.1], scale: [1, 0.86, 1] });
  // Tail plates.
  for (const i of [-1, 1, 0]) {
    a.part(pillow(leaf(0.16, 0.3, 0.62, 0.5), { depth: 0.02, rings: 4, around: 18 }).rotateZ(Math.PI).translate(0, -0.15, 0), { ...(i ? COPPER : BRASS), bone: "tailfan" }, { local: barbs(0.16, 0.3), at: [i * 0.05, 0.33, -0.36 - (i ? 0 : 0.02)], rot: [0.95, 0, i * 0.42] });
  }
  // The bell on top.
  a.part(new LatheGeometry([[0.03, -0.05], [0.03, -0.02], [0.016, 0], [0.016, 0.03]].map(([x, y]) => new Vector2(x, y)), 12), { ...BRASS, bone: "head" }, { at: [0, 1.4, -0.02] });
  a.part(new LatheGeometry([[0.0, 0.0], [0.074, 0.0], [0.094, 0.012], [0.086, 0.03], [0.068, 0.055], [0.06, 0.1], [0.036, 0.13], [0.016, 0.138], [0.022, 0.156], [0.016, 0.176], [0, 0.18]].map(([x, y]) => new Vector2(x, y)), 24), { ...BRASS, rough: 0.16, bone: "bell" }, { at: [0, 1.42, -0.02] });
  return a.finish();
}

const PAINT = /* glsl */ `
  vec3 p = s.p;
  float wear = fbm(p * 9.0), grain = noise3(vec3(p.x * 40.0, p.y * 160.0, p.z * 40.0));
  if (s.mask.w < -0.5) {
    float r = length(p.xy - vec2(0.0, 0.51));
    s.glow = mix(vec3(2.4, 1.1, 0.22), vec3(0.9, 0.2, 0.02), smoothstep(0.02, 0.17, r)) * (0.75 + 0.25 * sin(uTime * 3.1) + uPower * 0.6);
    s.color = vec3(0.1, 0.03, 0.01);
    return;
  }
  float around = atan(p.x, p.z);
  bool plate = s.mask.z > 1.5;
  if (s.mask.x > 0.5 && !plate) {
    /* Beaten shell with engraved meridians, a scroll band and rivets. */
    s.height = noise3(p * 11.0) * 0.003;
    float e = max(fwidth(p.y), 0.0015);
    float m = abs(fract(around * 8.0 / 6.2831853 + 0.5) - 0.5) / 8.0 * 6.2831853 * length(p.xz);
    float line = smoothstep(0.007 + e, 0.007 - e, m) * smoothstep(0.16, 0.21, length((p.xy - vec2(0.0, 0.51)))) ;
    float band = smoothstep(0.005 + e, 0.005 - e, abs(abs(p.y - 0.735) - 0.036));
    float wave = abs(p.y - 0.735 - 0.019 * sin(around * 18.0));
    band = max(band, smoothstep(0.007 + e * 1.4, 0.007 - e, wave) * step(abs(p.y - 0.735), 0.03));
    float cut = max(line, band);
    s.height -= cut * 0.003;
    vec2 q = vec2((fract(around * 24.0 / 6.2831853) - 0.5) / 24.0 * 6.2831853 * length(p.xz), p.y - 0.665);
    float rivet = length(q);
    float dome = max(0.0, 1.0 - rivet * rivet / 0.0003);
    s.height += dome * dome * 0.004;
    s.color = mix(s.color, vec3(0.10, 0.045, 0.016), cut * 0.85);
    s.color = mix(s.color, vec3(1.0, 0.72, 0.30), smoothstep(0.0165, 0.012, rivet) * 0.7);
  }
  if (s.mask.y > 0.5 && !plate) {
    /* Enamel cap: star map inlaid in brass wire. */
    float wire = 0.0;
    float sector = abs(fract(around * 6.0 / 6.2831853) - 0.5) / 6.0 * 6.2831853 * length(p.xz);
    wire = smoothstep(0.0085, 0.004, sector) * step(1.0, p.y);
    float rr = length(p.xz);
    wire = max(wire, smoothstep(0.0075, 0.0035, abs(rr - 0.27)) * step(1.1, p.y));
    wire = max(wire, smoothstep(0.0075, 0.0035, abs(rr - 0.30)) * step(1.1, p.y));
    vec3 st = cells(vec3(around * 3.4, p.y * 11.0, 2.5));
    float star = smoothstep(0.13, 0.06, st.x) * step(0.45, st.z);
    vec3 enamel = mix(vec3(0.006, 0.105, 0.135), vec3(0.012, 0.27, 0.25), smoothstep(0.85, 1.35, p.y + (wear - 0.5) * 0.35));
    s.color = mix(enamel, vec3(0.95, 0.62, 0.22), max(wire, star));
    s.metal = max(wire, star);
    s.rough = mix(0.16, 0.25, s.metal);
    s.height = max(wire, star) * 0.004;
    s.coat = 1.0;
  } else {
    s.coat = 0.0;
  }
  if (s.mask.w > 0.3) {
    /* Ivory dials with minute marks around each eye. */
    vec2 q = vec2(abs(p.x), p.y) - vec2(0.2, 1.035);
    float r = length(q), w = atan(q.x, q.y);
    float tick = smoothstep(0.006, 0.003, abs(fract(w * 24.0 / 6.2831853 + 0.5) - 0.5) / 24.0 * 6.2831853 * r) * step(0.207, r) * step(r, 0.232);
    vec3 ivory = vec3(0.78, 0.60, 0.36) * (0.8 + 0.4 * wear);
    s.color = mix(s.color, ivory, smoothstep(0.35, 0.6, s.mask.w));
    s.color = mix(s.color, vec3(0.09, 0.035, 0.015), tick * smoothstep(0.35, 0.6, s.mask.w));
    s.metal *= 0.4; s.rough = 0.42; s.coat = 0.6;
  }
  if (plate) {
    /* A quill down the middle of every plate, barbs swept to the tip, a polished rim. */
    float x = s.mask.x, v = s.mask.y;
    float quill = smoothstep(0.10 + fwidth(x), 0.05, abs(x) + v * 0.03);
    float barb = abs(fract(v * 6.0 + abs(x) * 0.9) - 0.5) * 2.0;
    float cut = smoothstep(0.30, 0.30 - 2.0 * fwidth(barb) - 0.1, barb) * smoothstep(0.12, 0.2, abs(x)) * smoothstep(0.98, 0.7, abs(x) + v * 0.15);
    s.color = mix(s.color, s.color * 1.5, quill);
    s.color = mix(s.color, s.color * 0.3, cut * 0.7);
    s.color *= mix(0.72, 1.12, v);
  }
  if (s.metal > 0.5) {
    /* Handled metal: tarnish in the hollows, bright where it is touched. */
    float hollow = 1.0 - s.ao;
    float grime = smoothstep(0.25, 0.75, hollow + (wear - 0.5) * 0.7);
    s.color = mix(s.color, s.color * vec3(0.30, 0.24, 0.22), grime * 0.8);
    s.color = mix(s.color, vec3(0.03, 0.17, 0.14), smoothstep(0.55, 0.9, hollow + (wear - 0.45) * 0.9) * 0.45);
    s.rough = clamp(s.rough + (wear - 0.5) * 0.3 + grime * 0.25 + (grain - 0.5) * 0.08, 0.12, 0.8);
  }
  /* Warm light leaks from the belly. */
  vec3 b = vec3(0.0, 0.51, 0.27) - p;
  s.glow += s.color * vec3(2.6, 0.95, 0.18) * max(0.0, dot(s.n, normalize(b)) * 0.7 + 0.3) * 0.45 / (1.0 + dot(b, b) * 60.0) * step(length(p.xy - vec2(0.0, 0.51)), 0.2) * (1.0 + uPower * 0.6);`;

const IRIS = /* glsl */ `
  /* A camera eye: glowing glass behind eight sliding blades. */
  float r = length(q), a = atan(q.y, q.x);
  vec3 glass = mix(vec3(2.6, 1.25, 0.18), vec3(1.5, 0.30, 0.02), smoothstep(0.25, 0.65, r));
  float rings = smoothstep(0.035, 0.0, abs(r - 0.50)) + smoothstep(0.03, 0.0, abs(r - 0.38)) * 0.5;
  s.glow = glass * (0.48 + 0.25 * uPower) * (1.0 - rings * 0.35);
  s.color = vec3(0.12, 0.04, 0.01);
  float dot0 = smoothstep(0.03, -0.03, r - 0.29 - uPupil * 0.2);
  s.glow *= 1.0 - dot0 * 0.985;
  s.color *= 1.0 - dot0 * 0.8;
  float hole = clamp(0.68 + uPupil * 0.25 - uLids.x * 0.7, 0.0, 0.88);
  float turn = a + hole * 1.6 + 0.3;
  float k = floor(turn / 0.7853982 + 0.5) * 0.7853982;
  float edge = cos(turn - k) * r - hole;
  /* Every blade overlaps the next one. */
  float leafEdge = dot(q, vec2(cos(k - hole * 1.6 - 0.3 + 0.62), sin(k - hole * 1.6 - 0.3 + 0.62)));
  float e = fwidth(r) + 0.008;
  float blade = smoothstep(-e, e, edge);
  float seam = smoothstep(0.03, 0.0, abs(sin((turn - k) * 1.0 + 0.3927)) * r) ;
  vec3 steel = mix(vec3(0.36, 0.20, 0.09), vec3(0.72, 0.45, 0.20), smoothstep(-0.4, 0.4, sin((turn - k) * 4.0) + leafEdge * 0.3));
  s.color = mix(s.color, steel * (0.55 + 0.45 * smoothstep(0.0, 0.12, edge)), blade);
  s.color *= 1.0 - seam * blade * 0.8;
  s.glow *= 1.0 - blade;
  s.glow += vec3(1.6, 0.5, 0.05) * blade * smoothstep(0.10, 0.0, edge) * 0.35 * step(0.02, hole);
  s.metal = blade; s.rough = mix(0.1, 0.34, blade);
  float shine = sparkle(p * 1.05);
  s.color = mix(s.color, vec3(1.0), shine * 0.9);
  s.glow = mix(s.glow, vec3(1.0, 0.97, 0.9), shine * 0.85);`;

const FIDGETS: Performance[] = [
  { // The head goes all the way round, because it can.
    seconds: 2.6,
    tracks: { turn: [[0, 0], [0.3, -0.25], [1.5, Math.PI * 2, "b"], [2.6, Math.PI * 2, "l"]], lid: [[0.2, 0], [0.4, 0.5], [1.3, 0.5], [1.5, -0.15], [2, 0]], ears: [[0.3, 0], [0.6, -0.6], [1.5, 0.8], [2.4, 0]], hold: [[0, 0], [0.2, 1], [1.8, 1], [2.4, 0]], special: [[0, 0], [0.5, 1.2], [1.5, 0.4], [2.4, 0]] },
    cues: [[0.3, "ratchet"], [0.7, "ratchet"], [1.1, "ratchet"], [1.45, "ding"]],
  },
  { // Runs down, shakes itself, ticks on.
    seconds: 3,
    tracks: { nod: [[0, 0], [1.2, 0.4], [1.45, 0.4], [1.55, -0.12], [1.9, 0]], lid: [[0, 0], [1.2, 0.95], [1.5, 1], [1.6, -0.25], [2, 0]], glow: [[0, 0], [1.2, -0.8], [1.6, 0.6], [2.6, 0]], special: [[0, 0], [1.2, -1], [1.6, 1.5], [2.8, 0]], ears: [[0, 0], [1.2, -0.9], [1.6, 1], [2.4, 0]], squash: [[0, 0], [1.2, 0.09], [1.55, -0.1], [1.8, 0.04], [2.1, 0]], hold: [[0, 0], [0.6, 1], [1.7, 1], [2.2, 0]] },
    extra(p, t) { p.sway += Math.sin(t * 42) * 0.05 * span(t, 1.5, 2); },
    cues: [[1.5, "ratchet"], [1.6, "steam"]],
  },
  { // Preens one wing.
    seconds: 2.2,
    tracks: { turn: [[0, 0], [0.4, 0.95], [1.6, 0.95], [2.1, 0]], nod: [[0.2, 0], [0.5, 0.3], [1.6, 0.3], [2.1, 0]], armL: [[0, 0], [0.4, 0.45, "b"], [1.6, 0.4], [2, 0]], lid: [[0.2, 0], [0.4, 0.45], [1.6, 0.45], [1.9, 0]], hold: [[0, 0], [0.3, 1], [1.6, 1], [2.1, 0]] },
    extra(p, t) { p.open += Math.max(0, Math.sin(t * 22)) * 0.6 * span(t, 0.6, 1.5); p.waveL += Math.sin(t * 22) * 0.2 * span(t, 0.6, 1.5); },
  },
];
const POKES: Performance[] = [
  { // Tock?
    seconds: 1.2,
    tracks: { squash: [[0, 0], [0.08, 0.1, "o"], [0.22, -0.07], [0.4, 0.03], [0.6, 0]], tilt: [[0, 0], [0.16, 0.42, "b"], [0.85, 0.38], [1.15, 0]], lid: [[0, 0], [0.08, 0.8], [0.25, -0.2], [0.9, 0]], pupil: [[0, 0], [0.25, 0.5], [0.9, 0]], ears: [[0, 0], [0.12, 0.9, "o"], [1.2, 0]], open: [[0.1, 0], [0.18, 0.8], [0.3, 0], [0.42, 0.7], [0.55, 0]] },
    cues: [[0.02, "voice.chirp"], [0.02, "ding"]],
  },
  { // A flutter off the ground.
    seconds: 1.8,
    tracks: { ...hops(hop(0, 0.34, 0.7)), happy: [[0.1, 0], [0.2, 1], [1.2, 1], [1.35, 0]], ears: [[0, 0], [0.2, 1], [1.5, 0]], armL: [[0, 0], [0.18, 0.9], [0.85, 0.9], [1.2, 0]], armR: [[0, 0], [0.18, 0.9], [0.85, 0.9], [1.2, 0]], open: [[0.1, 0], [0.2, 0.9], [0.9, 0.6], [1.1, 0]], special: [[0, 0], [0.2, 1.5], [1.4, 0]] },
    extra(p, t) { const f = Math.sin(t * 40) * 0.9 * span(t, 0.15, 0.95); p.waveL += f; p.waveR += f; },
    cues: [[0.05, "voice.happy"], [0.3, "sign.note"], [0.85, "land"]],
  },
  { // Winds itself up, in the bad sense.
    seconds: 1.7,
    tracks: { anger: [[0, 0], [0.1, 1], [1.3, 1], [1.7, 0]], lid: [[0, 0], [0.12, 0.45], [1.3, 0.45], [1.6, 0]], ears: [[0, 0], [0.12, 1.2, "o"], [1.4, 0.8], [1.7, 0]], squash: [[0, 0], [0.12, 0.12], [1.3, 0.05], [1.6, 0]], glow: [[0, 0], [0.4, 0.8], [1.7, 0]], armL: [[0, 0], [0.2, 0.4, "b"], [1.3, 0.35], [1.6, 0]], armR: [[0, 0], [0.2, 0.4, "b"], [1.3, 0.35], [1.6, 0]], special: [[0, 0], [0.5, 2], [1.7, 0]] },
    extra(p, t) { p.x += Math.sin(t * 52) * 0.008 * span(t, 0.2, 1.2); p.open += Math.max(0, Math.sin(t * 26)) * 0.7 * span(t, 0.2, 0.9); },
    cues: [[0.05, "voice.surprise"], [0.35, "steam"], [0.8, "steam"]],
  },
  { // The full alarm.
    seconds: 3.8,
    tracks: {
      turn: [[0.5, 0], [2.1, Math.PI * 8, "s"], [3.8, Math.PI * 8, "l"]], y: [[0.5, 0], [0.8, 0.12], [2, 0.12], [2.2, 0, "i"]], squash: [[0, 0], [0.45, 0.2], [0.7, -0.16, "o"], [2, -0.1], [2.25, 0.2], [2.5, 0]],
      ears: [[0, 0], [0.4, -0.8], [0.7, 1.4], [2, 1.2], [2.3, -0.9], [3.2, -0.5], [3.8, 0]], armL: [[0.4, 0], [0.7, 1, "b"], [2, 1], [2.3, 0]], armR: [[0.4, 0], [0.7, 1, "b"], [2, 1], [2.3, 0]], lid: [[0, 0], [0.4, 0.6], [0.6, -0.3], [2, -0.3], [2.3, 0.6], [3.2, 0.5], [3.6, 0]],
      glow: [[0, 0], [0.6, 1.6], [2, 1.6], [2.4, -0.7], [3.2, -0.5], [3.8, 0]], special: [[0, 0], [0.6, 5], [2, 5], [2.4, -1], [3.2, -0.6], [3.8, 0]], open: [[0.5, 0], [0.65, 1], [2, 1], [2.2, 0.2], [3, 0.2], [3.2, 0]], anger: [[0, 0], [0.2, 1], [0.6, -0.2], [2.4, -0.7], [3.4, 0]], hold: [[0, 0], [0.4, 1], [2.4, 1], [3, 0]],
    },
    extra(p, t) { p.x += Math.sin(t * 70) * 0.014 * span(t, 0.4, 2.1); const f = Math.sin(t * 34) * 0.6 * span(t, 0.7, 2); p.waveL += f; p.waveR -= f; p.sway += Math.sin(t * 5) * 0.1 * span(t, 2.3, 3.4, 0.3); },
    cues: [[0.5, "ding"], [0.6, "steam"], [0.72, "ding"], [0.94, "ding"], [1.1, "steam"], [1.16, "ding"], [1.38, "ding"], [1.6, "steam"], [1.6, "ding"], [1.82, "ding"], [2.2, "land"], [2.35, "sign.spiral"], [2.4, "voice.sad"]],
  },
];

class Tock extends Performer {
  private tufts = [new Spring(0, 260, 11), new Spring(0, 260, 11)];
  private wings = [new Whip(3, 240, 15), new Whip(3, 240, 15)];
  private bell = new Spring(0, 190, 3.2);
  private gears = 0;


  constructor(ctx: StageContext, sound: Sound) {
    super("tock", ctx, sound, skeleton(), { pitch: 0.86, signY: 1.7, glow: new Color(1, 0.55, 0.16), glowAmount: 0.12, patience: 6.5, breath: 1.9 });
    // The head turns like a dial: in small steps, with overshoot.
    this.acts = {
      ...SCRIPT,
      hello: mix(SCRIPT.hello, { cues: [...SCRIPT.hello.cues!, [0.55, "ding"]] }),
      cheer: mix(SCRIPT.cheer, { extra(p, t) { const f = Math.sin(t * 34) * 0.7 * span(t, 0.25, 1.4); p.waveL += f; p.waveR += f; }, cues: [...SCRIPT.cheer.cues!, [0.34, "ding"], [0.9, "ding"]] }),
      think: mix(SCRIPT.think, { tracks: { special: [[0, 0], [0.5, 2.4], [2.3, 2.4], [2.6, 0]], glow: [[0, 0], [0.5, 0.3], [2.3, 0.4], [2.48, 1.2], [3.1, 0]] }, cues: [...SCRIPT.think.cues!, [0.6, "ratchet"], [1.1, "ratchet"], [1.6, "ratchet"], [2.45, "ding"]] }),
      win: mix(SCRIPT.win, { tracks: { turn: [[1.2, 0], [2.2, Math.PI * 2], [4.2, Math.PI * 2, "l"]] }, cues: [...SCRIPT.win.cues!, [0.6, "ding"], [1.5, "ding"], [2, "ding"], [2.6, "ding"]] }),
      lose: mix(SCRIPT.lose, { cues: [...SCRIPT.lose.cues!, [0.5, "ratchet"], [1, "steam"]] }),
    };
    this.fidgets = FIDGETS;
    this.pokes = POKES;
    this.headReach.set(1.1, 0.42);
    this.shared.uRim.value.setRGB(0.2, 0.12, 0.06);
    this.mount(baked("tock", () => sculptOwl(this.rig)), toyMaterial({
      key: "tock", uniforms: this.shared, paint: PAINT, head: "uniform float uPower;", physical: true, params: { clearcoat: 1, clearcoatRoughness: 0.08 },
    }), { skin: true, env: 0.62 });
    const { material, eyes } = eyeMaterial({
      key: "tock", uniforms: this.shared, iris: IRIS, sink: 0, lidRough: 0.3, lidMetal: 1, lash: [0.05, 0.02, 0.01],
      lid: "s.color = vec3(0.78, 0.40, 0.13) * (0.75 + 0.4 * noise3(vec3(p * vec2(3.0, 40.0), 1.0)));",
    });
    this.eyes = eyes;
    this.mount(eyeGeometry({ at: EYE_AT, size: [0.152, 0.152], depth: 0.05, yaw: 0.3, pitch: -0.03 }, this.rig.at("head")), material, { on: this.rig.get("head"), shadow: false, env: 0.4 });
  }

  protected pose(p: Pose, dt: number, t: number) {
    const b = (n: string) => this.rig.get(n), { rate } = this;
    // Metal squashes less, and compresses between head and body instead.
    const sq = p.squash, root = b("root"), body = b("body"), head = b("head");
    root.position.set(p.x, p.y, p.z);
    root.rotation.y = p.spin;
    root.scale.set(1 + sq * 0.2, 1 - sq * 0.35, 1 + sq * 0.2);
    body.position.y -= sq * 0.13;
    body.rotation.set(p.lean * 0.8, 0, -p.sway);
    head.position.y -= sq * 0.12;
    head.rotation.set(p.nod * 0.8 - p.lean * 0.35, p.turn, -p.tilt * 0.9 + p.sway * 0.3, "YXZ");
    for (const n of ["L", "R"]) {
      const s = n === "L" ? 1 : -1;
      const f = b("foot" + n), air = Math.min(1, Math.max(0, p.y) * 5);
      f.rotation.x = air * 0.7;
      f.position.y += sq * 0.02;
      f.rotation.z = -s * air * 0.15;
    }
    // A clockwork tick runs through everything once a second.
    const beat = t % 1, tick = Math.exp(-beat * 14) * Math.sin(beat * 60);

    (["L", "R"] as const).forEach((n, i) => {
      const s = i ? -1 : 1, up = p.ears + (i ? p.earR : p.earL);
      const e = this.tufts[i].step(up * 0.32 - rate.y * 0.07 + tick * 0.08, dt);
      b("tuft" + n).rotation.set(-Math.min(0, e) * -0.9, 0, s * e * 0.9);
      const brow = b("brow" + n);
      brow.rotation.z = s * (e * 0.35 + p.anger * 0.34);
      brow.position.y += Math.max(-0.045, -p.lid * 0.02 - Math.max(0, p.anger) * 0.035 + e * 0.05 + (p.lid < 0 ? 0.03 : 0));
      const arm = i ? p.armR : p.armL, wave = i ? p.waveR : p.waveL, w = this.wings[i];
      w.step(Math.max(-0.1, arm) * 1.9 + wave * 0.45 * (0.2 + arm) - rate.y * 0.1 + 0.05, dt);
      b("wing" + n).rotation.set(0, 0, s * w.get(0));
      b("feather" + n).rotation.set(0, 0, s * (w.get(1) - w.get(0)) * 0.9 + s * w.get(1) * 0.12);
      b("quill" + n).rotation.set(0, 0, s * (w.get(2) - w.get(1)) * 1.1 + s * w.get(2) * 0.1);
    });
    b("beak").rotation.x = p.open * 0.55;
    b("beak").position.y -= p.open * 0.02;
    // Gears turn in ticks when calm and spin when excited.
    this.gears += dt * Math.max(0.08, 0.9 + p.special * 3 + p.glow * 1.2) + Math.max(0, tick) * 0.02;
    b("gearA").rotation.z = this.gears;
    b("gearB").rotation.z = (-this.gears * 12) / 9 + 0.2;
    b("gearC").rotation.z = (-this.gears * 12) / 8 + 0.35;
    b("key").rotation.z = this.gears * 0.5;
    b("tailfan").rotation.x = p.tail * 0.2 - rate.y * 0.05 + Math.sin(t * (4 + p.wag * 10)) * p.wag * 0.08;
    b("tailfan").rotation.y = Math.sin(t * (4 + p.wag * 9)) * (0.02 + p.wag * 0.2);
    const ring = this.bell.step(p.sway * 0.4 + rate.turn * -0.04 - rate.x * 0.2, dt);
    b("bell").rotation.set(rate.y * 0.06, 0, ring);
  }

  private due = 0;
  protected shed(p: Pose, dt: number) {
    this.due += dt * (1.6 + Math.max(0, p.glow) * 7);
    while (this.due > 1) {
      this.due--;
      // Motes of light drift out of the belly.
      this.emit({ kind: "glow", at: this.spot("body", (this.rand() - 0.5) * 0.24, 0.35 + (this.rand() - 0.5) * 0.24, 0.4, this.v), color: GLOW, size: 0.04 + this.rand() * 0.03, life: 1.6 + this.rand(), velocity: new Vector3((this.rand() - 0.5) * 0.2, 0.16, 0.2), lift: 0.05, drag: 0.8, sway: 0.03 });
    }
  }

  protected burst(power: number) {
    const at = this.spot("head", 0, 0.5, 0, new Vector3());
    for (let i = 0; i < 24 * power; i++) {
      const a = this.rand() * 6.28, r = 0.7 + this.rand() * 1.3;
      const kind = i % 3 === 0 ? "gearwheel" : i % 3 === 1 ? "star" : "glow";
      this.emit({ kind, at, color: kind === "gearwheel" ? (i % 2 ? GOLD : ROSE) : GLOW, size: kind === "gearwheel" ? 0.13 + this.rand() * 0.07 : kind === "star" ? 0.2 : 0.07, life: 0.9 + this.rand() * 0.6, velocity: new Vector3(Math.cos(a) * r, 1.2 + this.rand() * 1.5, Math.sin(a) * r), lift: -3.2, drag: 0.9, spin: 5 });
    }
  }

  protected override cue(name: string) {
    if (name === "ding") {
      this.bell.v += 14;
      this.say("prop.bell", 0.35, 1.9);
      const at = this.spot("bell", 0, 0.1, 0, new Vector3());
      for (let i = 0; i < 5; i++) this.emit({ kind: "star", at, color: GLOW, size: 0.16, life: 0.45, velocity: new Vector3(Math.cos(i * 1.26) * 0.9, 0.5, Math.sin(i * 1.26) * 0.9), drag: 3 });
    } else if (name === "ratchet") this.say("prop.robot", 0.25, 1.5);
    else if (name === "steam") {
      for (const s of [1, -1]) for (let i = 0; i < 5; i++) {
        this.emit({ kind: "puff", at: this.spot("head", s * 0.44, 0.2, 0, this.v), color: STEAM, size: 0.2 + this.rand() * 0.08, life: 0.7 + this.rand() * 0.4, velocity: this.spot("head", s * (2.2 + i * 0.3), 0.7 + this.rand() * 0.4, 0, new Vector3()).sub(this.v).multiplyScalar(0.85), drag: 3.4, lift: 0.7 });
      }
      this.say("companion.surprise", 0.3, 0.7);
    }
  }
}
const GLOW = new Color(2.8, 1.35, 0.3), GOLD = new Color(0.9, 0.58, 0.16), ROSE = new Color(0.75, 0.3, 0.13), STEAM = new Color(0.62, 0.66, 0.7);

export const info: CompanionInfo = {
  id: "tock", name: "Tock", tagline: "Keeps perfect time and very poor secrets",
  async load(ctx, sound) {
    // Sculpting takes a moment. Let the page draw its loading screen first.
    await new Promise((done) => setTimeout(done));
    return new Tock(ctx, sound);
  },
};
