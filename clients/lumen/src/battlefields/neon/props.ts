// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

/** Things on the roof that answer when you touch them. */
import {
  AdditiveBlending, BufferAttribute, BufferGeometry, CatmullRomCurve3, Color, DoubleSide, Group, Mesh,
  ShaderMaterial, type IUniform, type Material,
} from "three";
import type { Prop, Sound, StageContext } from "../../contracts";
import { AMBER, CYAN, LIME, PINK, RED, type CityUniforms, type Sign, type Signs } from "./city";
import { CH, LEDGE, type Lamp } from "./deck";
import {
  block, damp, NOISE, panOf, prop, rng, Sculpt, smooth, Spring, target, turned, V,
  type Halo, type Particles, type Physics, type Timeline,
} from "./kit";

export interface Yard {
  ctx: StageContext;
  sound: Sound;
  group: Group;
  paint: Material;
  particles: Particles;
  physics: Physics;
  timeline: Timeline;
  power: IUniform<number[]>;
  /** Steady level each channel returns to. */
  level: number[];
  uniforms: CityUniforms;
  halos: Halo[];
  lamps: Lamp[];
  solid: Sculpt;
  pulse(x: number, z: number, color: Color, strength: number): void;
}
type Part = { props: Prop[]; update(dt: number, t: number): void };
const hue = (c: string, gain = 1) => new Color(c).multiplyScalar(gain);
const UP = V(0, 1, 0);

/* ------------------------------------------------------------------ signs */

/** The three signs you can reach. Their entries come first in the shared sign mesh. */
export const NEAR_SIGNS: Sign[] = [
  { at: V(-11.0, 0.78, -5.3), size: [1.5, 2.55], yaw: 0.42, pitch: -0.42, color: PINK, style: 0, rows: 2, seed: 5, gain: 1.35, channel: CH.signL },
  { at: V(11.0, 0.78, -5.3), size: [1.5, 2.55], yaw: -0.42, pitch: -0.42, color: CYAN, style: 0, rows: 2, seed: 12, gain: 1.25, channel: CH.signR },
  { at: V(6.4, 0.22, -6.98), size: [1.5, 0.74], yaw: 0, pitch: -0.62, color: AMBER, style: 0, rows: 1, seed: 7, gain: 1.35, channel: CH.signB },
];

export function signs(y: Yard, mesh: Signs, onAll: () => void): Part {
  const poked = new Set<number>(), props: Prop[] = [];
  const bodies: { sway: Spring; holder: Group; pitch: number }[] = [];
  const names = ["Pink rooftop sign", "Blue rooftop sign", "Little amber sign"];
  NEAR_SIGNS.forEach((s, i) => {
    const holder = new Group();
    holder.position.copy(s.at);
    holder.rotation.set(s.pitch!, s.yaw, 0, "YXZ");
    y.group.add(holder);
    const [w, h] = s.size, box = new Sculpt();
    box.add(block(w + 0.16, h + 0.16, 0.16, 0.05), { at: [0, 0, -0.14], color: "#161b28", edge: "#465470", metal: 0.6, rough: 0.35, foot: 0.8 });
    box.add(block(w - 0.06, h - 0.06, 0.04, 0.02), { at: [0, 0, -0.055], color: "#0a0c14", metal: 0.2, rough: 0.25, foot: 1 });
    for (const a of [-1, 1]) for (const b of [-1, 1]) box.add(block(0.13, 0.13, 0.06, 0.02), { at: [a * w / 2, b * h / 2, -0.05], color: "#56627c", metal: 0.8, rough: 0.3 });
    const body = box.mesh(y.paint);
    holder.add(body);
    // Post and struts back to the deck.
    const k = Math.sign(s.at.x), low = i === 2;
    if (!low) {
      y.solid.add(block(0.2, 2.6, 0.2, 0.05), { at: [s.at.x - k * 0.05, -0.75, s.at.z - 0.42], turn: [-0.25, 0, 0], color: "#1c2230", metal: 0.6 });
      y.solid.pipe([[s.at.x, -0.6, s.at.z - 0.3], [k * 10.3, -0.62, -5.0], [k * 9.7, -0.5, -4.8]], 0.075, { color: "#1c2230", metal: 0.6 });
      y.solid.pipe([[s.at.x, 0.2, s.at.z - 0.35], [k * 10.5, -0.15, -5.3], [k * 9.9, -0.35, -5.4]], 0.045, { color: "#2a3346", metal: 0.6 });
    } else for (const o of [-0.5, 0.5]) y.solid.add(block(0.08, 0.5, 0.08, 0.02), { at: [s.at.x + o, -0.05, s.at.z - 0.12], color: "#1c2230", metal: 0.6 });
    y.halos.push({ at: s.at.clone().add(V(0, 0, 0.3)), color: hue(s.color, 0.34), size: low ? 2.6 : 5.2, channel: s.channel });
    y.lamps.push({ at: s.at.clone().add(V(-k * 0.2, 0.1, 0.35)), color: hue(s.color, low ? 0.7 : 1.25), radius: low ? 0.35 : 0.62, channel: s.channel! });
    const sway = new Spring(260, 9);
    props.push(prop(target(holder, [w + 0.3, h + 0.3, 0.4]), names[i], (p) => {
      const c = s.channel!, pan = panOf(s.at.x), pow = y.power.value;
      y.sound.sfx("prop.neon", { pan, pitch: 1 - i * 0.08 });
      sway.v += 2.6;
      y.particles.emit({ at: p.clone(), velocity: V(-k * 1.2, 2.6, 1.6), spread: 2.6, color: hue(s.color, 5), life: 0.8, size: 0.05, gravity: 11, floor: 0.02 }, 34);
      y.particles.emit({ at: p.clone(), velocity: V(0, 0.4, 0.3), spread: 0.4, color: V3c(0.16, 0.17, 0.22), life: 1.2, size: 0.5, grow: 2.6, style: "puff" }, 4);
      // Dies, stutters, comes back as something else.
      const beats = y.ctx.reducedMotion ? [0.05, 1] : [0, 1.7, 0.1, 0, 1.3, 0.2, 0, 0, 2.4, 1];
      beats.forEach((v, n) => y.timeline.after(n * 0.055, () => {
        pow[c] = v;
        if (n === 4 || beats.length === 2) mesh.glyph(i, (s.seed = (s.seed + 3 + i) % 16));
        if (n === beats.length - 2) y.pulse(k * 9 * (low ? 0.6 : 1), low ? -6.6 : -5, hue(s.color), 0.8);
      }));
      poked.add(i);
      if (poked.size === NEAR_SIGNS.length) {
        poked.clear();
        y.timeline.after(0.7, () => { NEAR_SIGNS.forEach((q, n) => mesh.glyph(n, (q.seed = 5))); onAll(); });
      }
    }));
    bodies.push({ sway, holder, pitch: s.pitch! });
  });
  return {
    props,
    update(dt) {
      for (const b of bodies) b.holder.rotation.x = b.pitch + b.sway.update(dt) * 0.05;
    },
  };
}
const V3c = (r: number, g: number, b: number) => new Color(r, g, b);

/* ------------------------------------------------------------ vending robot */

export function robot(y: Yard): Part {
  const home = V(9.72, LEDGE.y, -1.95), g = new Group();
  g.position.copy(home);
  g.rotation.y = -0.62;
  y.group.add(g);
  const s = new Sculpt(), shell = "#b8402e", cream = "#8f7d5c";
  s.add(block(0.98, 0.2, 0.8, 0.07), { at: [0, 0.16, 0], color: "#1a1f2b", metal: 0.6 });
  for (const k of [-1, 1]) {
    s.add(turned([[0, -0.1], [0.15, -0.1], [0.18, -0.06], [0.18, 0.06], [0.15, 0.1], [0, 0.1]], 12), { at: [k * 0.45, 0.17, 0.2], turn: [0, 0, Math.PI / 2], color: "#0d0f15", edge: "#3c465a" });
    s.add(turned([[0, -0.1], [0.15, -0.1], [0.18, -0.06], [0.18, 0.06], [0.15, 0.1], [0, 0.1]], 12), { at: [k * 0.45, 0.17, -0.22], turn: [0, 0, Math.PI / 2], color: "#0d0f15", edge: "#3c465a" });
  }
  s.add(block(0.92, 0.98, 0.7, 0.1), { at: [0, 0.74, 0], color: shell, edge: "#ff8a63", metal: 0.25, rough: 0.35 });
  s.add(block(0.96, 0.07, 0.74, 0.03), { at: [0, 0.36, 0], color: cream, metal: 0.2 });
  s.add(block(0.76, 0.5, 0.06, 0.03), { at: [0, 0.76, 0.345], color: "#0a0d14", edge: "#4c5a74" });
  // Lit shelves with tiny cans.
  s.add(block(0.68, 0.42, 0.02, 0.005), { at: [0, 0.76, 0.366], color: "#10141c", glow: "#ffb070", gain: 0.34, channel: CH.robot });
  const cans = [CYAN, PINK, AMBER, LIME, "#ffffff", RED];
  for (let i = 0; i < 10; i++) {
    const x = -0.27 + (i % 5) * 0.135, py = i < 5 ? 0.66 : 0.87;
    s.add(turned([[0, 0], [0.04, 0], [0.044, 0.01], [0.044, 0.1], [0.034, 0.115], [0, 0.115]], 8), { at: [x, py - 0.05, 0.4], color: cans[(i * 5 + 1) % 6], glow: cans[(i * 5 + 1) % 6], gain: 0.5, channel: CH.robot, metal: 0.5 });
  }
  s.add(block(0.46, 0.14, 0.07, 0.03), { at: [0, 0.44, 0.36], color: "#07090d", edge: cream });
  const body = s.mesh(y.paint);
  g.add(body);
  // Head: a visor with two eyes on a neck spring.
  const head = new Group(), h = new Sculpt();
  head.position.set(0, 1.25, 0);
  h.add(turned([[0, 0], [0.16, 0], [0.18, 0.03], [0.14, 0.07], [0, 0.08]], 10), { color: "#39445a", metal: 0.8 });
  h.add(block(0.72, 0.36, 0.52, 0.1), { at: [0, 0.27, 0], color: cream, edge: "#cdb88a", metal: 0.2, rough: 0.4 });
  h.add(block(0.58, 0.22, 0.05, 0.03), { at: [0, 0.27, 0.25], color: "#06080d", edge: "#39445a", rough: 0.15 });
  for (const k of [-1, 1]) {
    h.add(turned([[0, -0.03], [0.09, -0.03], [0.11, 0], [0.09, 0.03], [0, 0.03]], 10), { at: [k * 0.38, 0.27, 0], turn: [0, 0, Math.PI / 2], color: shell, metal: 0.4 });
  }
  h.pipe([[0.2, 0.44, -0.1], [0.24, 0.6, -0.12], [0.22, 0.74, -0.12]], 0.014, { color: "#39445a" });
  h.add(turned([[0, -0.035], [0.035, 0], [0, 0.035]], 8, true), { at: [0.22, 0.76, -0.12], glow: RED, gain: 4, channel: CH.robot });
  head.add(h.mesh(y.paint));
  const eyes = new Group(), e = new Sculpt();
  for (const k of [-1, 1]) e.add(block(0.09, 0.11, 0.02, 0.02), { at: [k * 0.13, 0, 0], glow: CYAN, gain: 3.4, channel: CH.robot });
  eyes.position.set(0, 0.27, 0.285);
  eyes.add(e.mesh(y.paint, false));
  head.add(eyes);
  g.add(head);
  y.lamps.push({ at: V(9.35, -0.1, -1.4), color: hue("#ff9a5c", 0.5), radius: 0.3, channel: CH.robot });
  y.halos.push({ at: V(9.45, -0.25, -1.55), color: hue("#ff9a5c", 0.3), size: 1.9, channel: CH.robot });

  const lean = new Spring(170, 7), hop = new Spring(260, 10), look = new Spring(60, 8);
  let blink = 2, shocked = 0;
  const canMesh = (color: string) => {
    const c = new Sculpt();
    c.add(turned([[0, -0.11], [0.06, -0.11], [0.072, -0.095], [0.072, 0.085], [0.055, 0.11], [0, 0.105]], 12), { color, edge: "#dfe6f2", metal: 0.75, rough: 0.25, glow: color, gain: 0.25, foot: 0.9 });
    c.add(turned([[0.0735, -0.02], [0.0745, -0.01], [0.0745, 0.02], [0.0735, 0.03]], 12), { color: "#f2f2f2", metal: 0.1 });
    return c.mesh(y.paint);
  };
  const pool = [CYAN, PINK, AMBER, LIME, RED, "#d8dce8"].map((c) => { const m = canMesh(c); m.visible = false; y.group.add(m); return m; });
  const r = rng(6);
  let served = 0;
  const drop = (power: number) => {
    const m = pool[served++ % pool.length];
    y.physics.bodies = y.physics.bodies.filter((b) => { if (b.radius !== 0.073 || m.userData.body !== b) return true; return false; });
    m.visible = true;
    const from = V(0, 0.46, 0.46).applyAxisAngle(UP, g.rotation.y).add(home);
    const dir = V(r.range(-0.4, 0.4), 0, 1).applyAxisAngle(UP, g.rotation.y).multiplyScalar(power);
    m.userData.body = y.physics.add({
      at: from, v: dir.setY(2.6 + r() * 1.2), spin: V(r.range(-14, 14), r.range(-6, 6), r.range(-14, 14)), radius: 0.073, bounce: 0.5, life: 9,
      hit: (v) => v > 1.2 && y.sound.sfx("prop.lantern", { pan: 0.6, gain: Math.min(0.6, v * 0.12), pitch: 1.7 + r() * 0.3 }),
      sync(b) {
        m.position.copy(b.at);
        m.quaternion.copy(b.turn);
        m.scale.setScalar(Math.min(1, Math.max(0.001, b.life * 3)));
        if (b.life <= 0) m.visible = false;
      },
    });
  };
  return {
    props: [prop(target(g, [1.1, 1.9, 0.95], [0, 0.95, 0]), "Vending robot", () => {
      y.sound.sfx("prop.robot", { pan: 0.6, pitch: 0.95 + r() * 0.15 });
      lean.v += r.sign() * 3.4;
      hop.v += 3.6;
      shocked = 0.9;
      y.power.value[CH.robot] = 2.4;
      const jackpot = served % 7 === 6;
      for (let i = 0; i < (jackpot ? 6 : 1); i++) y.timeline.after(0.12 + i * 0.1, () => drop(r.range(0.9, 1.6)));
      if (jackpot) y.particles.emit({ at: V(9.4, 0.4, -1.5), velocity: V(0, 3, 0.5), spread: 2.2, color: hue(LIME, 3.5), life: 1.1, size: 0.06, gravity: 7, floor: -0.98 }, 50);
    })],
    update(dt, t) {
      const l = lean.update(dt), k = Math.max(0, hop.update(dt));
      g.position.y = home.y + k * 0.3 + Math.sin(t * 2.2) * 0.006;
      g.rotation.z = l * 0.09;
      head.rotation.z = -l * 0.13;
      look.target = Math.sin(t * 0.43) + Math.sin(t * 0.91) * 0.6;
      head.rotation.y = look.update(dt) * 0.34;
      head.position.y = 1.25 + k * 0.12 + Math.sin(t * 2.2 + 0.7) * 0.008;
      blink -= dt; shocked -= dt;
      if (blink < 0) blink = 2.4 + Math.abs(Math.sin(t * 9)) * 2.6;
      const wide = shocked > 0 ? 1.5 : blink < 0.12 ? 0.12 : 1;
      eyes.scale.y = damp(eyes.scale.y, wide, 30, dt);
      eyes.scale.x = damp(eyes.scale.x, shocked > 0 ? 1.15 : 1, 20, dt);
    },
  };
}

/* ------------------------------------------------------------------- drone */

export function drone(y: Yard): Part {
  const g = new Group(), s = new Sculpt();
  s.add(turned([[0, -0.13], [0.12, -0.13], [0.22, -0.06], [0.24, 0], [0.2, 0.07], [0.1, 0.11], [0, 0.12]], 10), { color: "#d5a12c", edge: "#ffe08a", metal: 0.4, rough: 0.35 });
  s.add(block(0.2, 0.05, 0.3, 0.02), { at: [0, 0.12, 0], color: "#1a1f2b" });
  s.add(turned([[0, -0.03], [0.09, -0.03], [0.1, 0], [0.08, 0.04], [0, 0.05]], 12, true), { at: [0, -0.02, 0.22], turn: [Math.PI / 2, 0, 0], color: "#0b0e14", glow: CYAN, gain: 2.6, channel: CH.drone });
  const hubs: [number, number][] = [[0.36, 0.3], [-0.36, 0.3], [0.36, -0.3], [-0.36, -0.3]];
  for (const [x, z] of hubs) {
    s.pipe([[0, 0.02, 0], [x * 0.6, 0.05, z * 0.6], [x, 0.03, z]], 0.032, { color: "#2a3346", metal: 0.7 });
    s.add(turned([[0.19, -0.05], [0.215, -0.045], [0.22, 0.04], [0.2, 0.06], [0.185, 0.04], [0.19, -0.05]], 16), { at: [x, 0.05, z], color: "#1c2230", edge: "#56627c", metal: 0.6 });
    s.add(block(0.05, 0.02, 0.02, 0.005), { at: [x * 1.42, 0.05, z * 1.42], glow: x > 0 ? "#3cff7a" : RED, gain: 4, channel: CH.drone });
  }
  g.add(s.mesh(y.paint));
  const blades = hubs.map(([x, z], i) => {
    const b = new Sculpt();
    for (const a of [0, 1, 2]) b.add(block(0.17, 0.008, 0.035, 0.003), { matrix: undefined, turn: [0.25, (a * Math.PI * 2) / 3, 0], at: [Math.cos((a * Math.PI * 2) / 3) * 0.09, 0, -Math.sin((a * Math.PI * 2) / 3) * 0.09], color: "#8d99b0" });
    const m = b.mesh(y.paint, false);
    m.position.set(x, 0.065, z);
    m.userData.way = i % 2 ? 1 : -1;
    g.add(m);
    return m;
  });
  // Scan cone under the lens.
  const cone = new Mesh(turned([[0.03, 0], [0.34, -0.75]], 20, true), new ShaderMaterial({
    uniforms: { uTime: y.uniforms.uTime, uPower: y.power }, transparent: true, depthWrite: false, side: DoubleSide, blending: AdditiveBlending,
    vertexShader: "varying float vY; varying vec3 vP; void main(){ vY = -position.y / 0.75; vP = position; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }",
    fragmentShader: `uniform float uTime, uPower[24]; varying float vY; varying vec3 vP; void main(){ float r = 0.6 + 0.4 * sin(vY * 40.0 - uTime * 9.0); gl_FragColor = vec4(vec3(0.1, 0.8, 1.0) * r * (1.0 - vY) * (1.0 - vY) * 0.35 * uPower[${CH.drone}], 1.0); }`,
  }));
  cone.position.set(0, -0.1, 0.06);
  g.add(cone);
  y.group.add(g);
  const anchor = V(0.6, 0.36, -7.1), at = anchor.clone(), wobble = new Spring(90, 3.2), pitch = new Spring(90, 3.4), lift = new Spring(40, 4);
  let flip = 0, spin = 0;
  const lamp: Lamp = { at: anchor.clone(), color: hue(CYAN, 0.4), radius: 0.2, channel: CH.drone };
  y.lamps.push(lamp);
  return {
    props: [prop(target(g, 0.62), "Courier drone", () => {
      y.sound.sfx("prop.robot", { pan: panOf(at.x), pitch: 1.5 });
      wobble.v += 9; pitch.v -= 5; lift.v += 5;
      flip += Math.PI * 2;
      y.power.value[CH.drone] = 3;
      y.particles.emit({ at: at.clone(), velocity: V(0, -1, 0), spread: 2.2, color: hue(CYAN, 4), life: 0.5, size: 0.04, gravity: 8, floor: 0.02 }, 22);
    })],
    update(dt, t) {
      // Patrols the back rail and peeks at the table.
      const goal = V(anchor.x + Math.sin(t * 0.23) * 2.3, anchor.y + Math.sin(t * 1.9) * 0.05, anchor.z + Math.sin(t * 0.37) * 0.2);
      const before = at.x;
      at.x = damp(at.x, goal.x, 1.6, dt); at.y = goal.y + lift.update(dt) * 0.35; at.z = goal.z;
      const spent = Math.min(flip, dt * (6 + flip * 2.2));
      flip -= spent; spin += spent;
      const roll = dt > 0 ? (at.x - before) / dt : 0;
      g.position.copy(at);
      g.rotation.set(0.24 + pitch.update(dt) * 0.12, Math.sin(t * 0.3) * 0.5, -roll * 0.22 + wobble.update(dt) * 0.08 + spin);
      lamp.at.copy(at);
      for (const b of blades) b.rotation.y += dt * 38 * b.userData.way;
    },
  };
}

/* -------------------------------------------------------------- steam vent */

export function vent(y: Yard): Part {
  const at = V(-9.7, LEDGE.y, 0.72), s = y.solid;
  s.add(block(1.15, 0.5, 1.2, 0.07), { at: [at.x, at.y + 0.25, at.z], color: "#2b3444", metal: 0.6, rough: 0.4 });
  s.add(block(1.0, 0.2, 1.02, 0.06), { at: [at.x, at.y + 0.58, at.z], color: "#39445a", metal: 0.7, rough: 0.35 });
  for (let i = 0; i < 5; i++) s.add(block(0.04, 0.3, 0.15, 0.015), { at: [at.x + 0.58, at.y + 0.26, at.z - 0.42 + i * 0.21], turn: [0, 0, 0.4], color: "#10131a" });
  s.add(turned([[0.27, 0], [0.4, 0], [0.42, 0.05], [0.38, 0.1], [0.36, 0.22], [0.4, 0.26], [0.38, 0.32], [0.3, 0.33], [0.29, 0.02]], 14), { at: [at.x, at.y + 0.66, at.z], color: "#8a4a24", edge: "#e09a55", metal: 0.7, rough: 0.4 });
  s.add(turned([[0, 0], [0.29, 0]], 14), { at: [at.x, at.y + 0.72, at.z], glow: "#ff5a1c", gain: 1.6, channel: CH.vent });
  s.pipe([[at.x - 0.3, at.y + 0.3, at.z + 0.55], [at.x - 0.3, at.y + 0.3, at.z + 0.85], [at.x - 0.25, at.y + 0.1, at.z + 1.0], [at.x - 0.2, at.y - 0.5, at.z + 1.05]], 0.09, { color: "#8a4a24", metal: 0.7 }, 8);
  s.pipe([[at.x + 0.2, at.y + 0.3, at.z + 0.55], [at.x + 0.2, at.y + 0.3, at.z + 1.0], [at.x + 0.2, at.y - 0.2, at.z + 1.15]], 0.06, { color: "#39445a", metal: 0.7 }, 8);
  // Dial.
  s.add(turned([[0, 0], [0.12, 0], [0.13, 0.03], [0.1, 0.05], [0, 0.05]], 14), { at: [at.x + 0.3, at.y + 0.72, at.z + 0.5], turn: [0.9, 0, 0], color: "#0a0c12", edge: "#c08a28", metal: 0.6 });
  for (let i = 0; i < 7; i++) s.add(block(0.012, 0.012, 0.03, 0.003), { at: [at.x + 0.3 + Math.sin(i * 0.7 - 2.1) * 0.085, at.y + 0.76 + Math.cos(i * 0.7 - 2.1) * 0.053, at.z + 0.535 - Math.cos(i * 0.7 - 2.1) * 0.067], turn: [0.9, 0, 0], glow: i > 4 ? RED : AMBER, gain: 2.6, channel: CH.vent });
  const lid = new Group(), l = new Sculpt();
  lid.position.set(at.x - 0.36, at.y + 1.0, at.z);
  l.add(turned([[0, 0.08], [0.16, 0.07], [0.36, 0.02], [0.4, 0], [0.38, -0.03], [0, -0.02]].reverse() as [number, number][], 14), { at: [0.36, 0, 0], color: "#a35a2c", edge: "#f0b070", metal: 0.7, rough: 0.35 });
  l.add(turned([[0, 0], [0.05, 0], [0.05, 0.06], [0.08, 0.08], [0.06, 0.12], [0, 0.13]], 8), { at: [0.36, 0.06, 0], color: "#39445a", metal: 0.7 });
  lid.add(l.mesh(y.paint));
  y.group.add(lid);
  y.halos.push({ at: V(at.x, at.y + 1, at.z), color: hue("#ff6a2a", 0.3), size: 1.8, channel: CH.vent });
  const hinge = new Spring(210, 6), grey = new Color(0.3, 0.34, 0.42), warm = new Color(0.55, 0.32, 0.3);
  let puff = 0, blast = 0;
  const mouth = V(at.x, at.y + 1.0, at.z);
  return {
    props: [prop(target(y.group, [1.3, 1.4, 1.35], [at.x, at.y + 0.6, at.z]), "Steam vent", () => {
      y.sound.sfx("prop.water", { pan: -0.6, pitch: 0.6 });
      y.sound.sfx("prop.stone", { pan: -0.6, pitch: 1.5, gain: 0.5 });
      blast = 0.9;
      hinge.v += 26;
      y.power.value[CH.vent] = 4;
      y.particles.emit({ at: mouth.clone(), velocity: V(0.5, 4.5, 0.3), spread: 1.8, color: hue("#ff8a3c", 4), life: 0.9, size: 0.045, gravity: 9, floor: 0.02 }, 26);
    })],
    update(dt, t) {
      blast = Math.max(0, blast - dt);
      hinge.target = blast > 0 ? 1.5 : 0.12 + 0.05 * Math.max(0, Math.sin(t * 7.3) * Math.sin(t * 1.9));
      let a = hinge.update(dt);
      if (a < 0) { if (hinge.v < -2.5) y.sound.sfx("prop.stone", { pan: -0.6, pitch: 1.8, gain: 0.35 }); a = hinge.x = 0; hinge.v *= -0.35; }
      lid.rotation.z = Math.min(a, 2.2);
      puff -= dt;
      if (puff > 0) return;
      puff = blast > 0 ? 0.016 : 0.2;
      y.particles.emit(blast > 0
        ? { at: mouth, velocity: V(0.5, 6.5, 0.4), spread: 1.3, color: warm, life: 1.7, size: 0.5, grow: 4.4, drag: 2.2, gravity: -0.5, style: "puff" }
        : { at: mouth, velocity: V(0.12, 0.62, 0.05), spread: 0.16, color: grey, life: 2.8, size: 0.34, grow: 3.4, drag: 0.4, style: "puff" });
    },
  };
}

/* ------------------------------------------------------- air mover and tank */

export function fan(y: Yard): Part {
  const at = V(9.7, LEDGE.y, 0.72), s = y.solid;
  s.add(block(1.2, 0.62, 1.5, 0.08), { at: [at.x, at.y + 0.33, at.z], color: "#4b5870", edge: "#a8b8d0", metal: 0.5, rough: 0.4 });
  s.add(turned([[0.44, 0], [0.56, 0], [0.58, 0.05], [0.54, 0.1], [0.46, 0.1], [0.44, 0.02]], 20), { at: [at.x, at.y + 0.63, at.z], color: "#1a1f2b", edge: "#7687a5", metal: 0.7 });
  s.add(turned([[0, 0], [0.45, 0]], 20), { at: [at.x, at.y + 0.645, at.z], color: "#07090e", glow: "#2a8cff", gain: 0.2, channel: CH.fan });
  for (let i = 0; i < 6; i++) s.add(block(1.24, 0.03, 0.03, 0.01), { at: [at.x, at.y + 0.16 + i * 0.07, at.z + 0.74], color: "#1a1f2b" });
  for (const a of [0, 1, 2]) s.add(block(0.98, 0.018, 0.022, 0.006), { at: [at.x, at.y + 0.745, at.z], turn: [0, (a * Math.PI) / 3, 0], color: "#8a98b2", metal: 0.8 });
  for (const q of [0.18, 0.33]) s.add(turned([[q, 0], [q + 0.018, 0], [q + 0.018, 0.016], [q, 0.016], [q, 0]], 20), { at: [at.x, at.y + 0.74, at.z], color: "#8a98b2", metal: 0.8 });
  s.add(block(0.2, 0.1, 0.03, 0.01), { at: [at.x - 0.42, at.y + 0.655, at.z + 0.62], color: "#c08a28" });
  s.pipe([[at.x + 0.5, at.y + 0.3, at.z - 0.7], [at.x + 0.5, at.y + 0.25, at.z - 1.1], [at.x + 0.6, at.y - 0.3, at.z - 1.3]], 0.06, { color: "#c0ccdf", metal: 0.4 }, 8);
  const rotor = new Sculpt();
  rotor.add(turned([[0, 0], [0.1, 0], [0.11, 0.03], [0.06, 0.07], [0, 0.08]], 10), { color: "#c08a28", edge: "#ffd080" });
  for (let i = 0; i < 5; i++) {
    const a = (i / 5) * Math.PI * 2;
    rotor.add(block(0.34, 0.012, 0.19, 0.005), { at: [Math.cos(a) * 0.25, 0.025, -Math.sin(a) * 0.25], turn: [0.35, a, 0, ] as [number, number, number], color: "#8fa4c8", metal: 0.6, rough: 0.3 });
  }
  const blades = rotor.mesh(y.paint);
  blades.position.set(at.x, at.y + 0.665, at.z);
  y.group.add(blades);
  const mouth = V(at.x, at.y + 0.8, at.z), r = rng(33);
  let speed = 2.2, tick = 0;
  return {
    props: [prop(target(y.group, [1.35, 0.95, 1.65], [at.x, at.y + 0.45, at.z]), "Air mover", () => {
      y.sound.sfx("prop.robot", { pan: 0.65, pitch: 0.55 });
      speed = Math.min(60, speed + 26);
      y.power.value[CH.fan] = 7;
      // Old handbills blow out of the housing.
      for (let i = 0; i < 16; i++) y.particles.emit({
        at: mouth.clone().add(V(r.range(-0.3, 0.3), 0, r.range(-0.3, 0.3))), velocity: V(r.range(-0.6, 0.6), r.range(3, 6), r.range(-0.8, 0.8)), spread: 0.8,
        color: hue(r.pick([CYAN, PINK, AMBER]), 1.4), life: 2.4, size: 0.1, grow: 0.5, gravity: 2.4, drag: 1.2, floor: -0.96, style: "glow",
      });
      y.particles.emit({ at: mouth, velocity: V(0, 3.6, 0), spread: 0.9, color: V3c(0.2, 0.26, 0.36), life: 1, size: 0.5, grow: 3, drag: 1.6, style: "puff" }, 12);
    })],
    update(dt) {
      speed = damp(speed, 2.2, 0.7, dt);
      blades.rotation.y -= speed * dt;
      blades.position.y = at.y + 0.665 + (speed > 12 ? Math.sin((tick += dt) * 90) * 0.004 : 0);
    },
  };
}

export function tank(y: Yard): Part {
  const at = V(-9.7, LEDGE.y, -2.05), g = new Group(), s = new Sculpt();
  g.position.copy(at);
  for (const a of [0, 1, 2, 3]) {
    const q = a * Math.PI / 2 + Math.PI / 4;
    y.solid.add(block(0.09, 0.32, 0.09, 0.02), { at: [at.x + Math.cos(q) * 0.44, at.y + 0.14, at.z + Math.sin(q) * 0.44], color: "#1c2230", metal: 0.6 });
  }
  const wood = "#6b3b26", R = 0.62;
  for (let i = 0; i < 18; i++) {
    const a = (i / 18) * Math.PI * 2;
    s.add(block(0.215, 0.98, 0.06, 0.02), { at: [Math.sin(a) * R, 0.78, Math.cos(a) * R], turn: [0, a, 0], color: i % 3 ? wood : "#7d4a2e", edge: "#b8764a", metal: 0.05, rough: 0.6, foot: 0.45 });
  }
  for (const h of [0.42, 0.78, 1.14]) s.add(turned([[R + 0.03, -0.03], [R + 0.055, -0.025], [R + 0.055, 0.025], [R + 0.03, 0.03]], 24), { at: [0, h, 0], color: "#39445a", edge: "#8a98b2", metal: 0.8, rough: 0.3 });
  s.add(turned([[0.72, 0], [0.74, 0.03], [0.4, 0.2], [0.1, 0.31], [0.08, 0.36], [0, 0.38]], 18), { at: [0, 1.27, 0], color: "#2b4a58", edge: "#7fb4c4", metal: 0.4, rough: 0.35 });
  s.add(turned([[0, 0], [0.1, 0], [0.12, 0.03], [0.08, 0.08], [0, 0.09]], 10), { at: [0.24, 1.42, 0.3], turn: [0.4, 0, -0.3], color: "#c08a28", metal: 0.6 });
  s.add(block(0.09, 0.5, 0.03, 0.01), { at: [0.36, 0.78, 0.58], turn: [0, 0.55, 0], glow: "#35c8ff", gain: 1.7, channel: CH.tank });
  g.add(s.mesh(y.paint));
  y.group.add(g);
  y.lamps.push({ at: V(at.x + 0.55, at.y + 0.9, at.z + 0.7), color: hue("#35c8ff", 0.3), radius: 0.2, channel: CH.tank });
  const rx = new Spring(130, 4), rz = new Spring(130, 4), r = rng(8);
  let leak = 0, tick = 0;
  const water = new Color(0.5, 0.85, 1.25);
  return {
    props: [prop(target(y.group, [1.5, 1.9, 1.5], [at.x, at.y + 0.9, at.z]), "Rain tank", (p) => {
      y.sound.sfx("prop.water", { pan: -0.65 });
      y.sound.sfx("prop.bell", { pan: -0.65, pitch: 0.45, gain: 0.4 });
      rx.v += r.range(-1, 1) * 4 + 3; rz.v += p.x > at.x ? 5 : -5;
      leak = 1.5;
      y.power.value[CH.tank] = 3.5;
      y.particles.emit({ at: V(at.x, at.y + 1.45, at.z), velocity: V(0.6, 3.4, 0.5), spread: 1.6, color: water, life: 1.2, size: 0.055, gravity: 10, floor: 0.02 }, 46);
    })],
    update(dt) {
      g.rotation.set(rx.update(dt) * 0.035, 0, -rz.update(dt) * 0.035);
      leak -= dt; tick -= dt;
      if (tick > 0) return;
      tick = leak > 0 ? 0.02 : 0.5;
      // Staves weep, jets when shaken.
      y.particles.emit({ at: V(at.x + 0.42, at.y + 0.72, at.z + 0.5), velocity: leak > 0 ? V(1.3 * leak, 0.8, 1.5 * leak) : V(0.05, 0, 0.05), spread: leak > 0 ? 0.25 : 0.02, color: water, life: 0.9, size: 0.035, gravity: 9, floor: LEDGE.y + 0.02 }, leak > 0 ? 3 : 1);
    },
  };
}

/* ---------------------------------------------------------------- lanterns */

export function lanterns(y: Yard): Part {
  const a = V(-10.2, 1.5, -5.75), b = V(-3.2, 0.95, -6.85), props: Prop[] = [];
  const N = 5, curve = new CatmullRomCurve3([a, a.clone().lerp(b, 0.33).add(V(0, -0.34, 0)), a.clone().lerp(b, 0.66).add(V(0, -0.36, 0)), b]);
  y.solid.pipe(curve.getPoints(6).map((p) => p.toArray() as [number, number, number]), 0.014, { color: "#0c0e14" }, 5, 4);
  y.solid.add(block(0.09, 1.6, 0.09, 0.025), { at: [b.x, 0.16, b.z], color: "#1c2230", metal: 0.6 });
  y.solid.add(turned([[0, 0], [0.07, 0.02], [0.05, 0.07], [0, 0.1]], 8), { at: [b.x, 0.96, b.z], color: "#c08a28", metal: 0.7 });
  const colors = ["#ff5a3c", "#ff9a3c", "#ff4a78", "#ff9a3c", "#ff5a3c"];
  const list = Array.from({ length: N }, (_, i) => {
    const g = new Group(), s = new Sculpt(), ch = CH.lantern + i, p = curve.getPoint((i + 0.8) / (N + 0.6));
    g.position.copy(p);
    const drop = 0.1;
    s.pipe([[0, 0, 0], [0, -drop / 2, 0], [0, -drop, 0]], 0.008, { color: "#0c0e14" }, 4, 2);
    s.add(turned([[0, 0], [0.085, 0], [0.09, -0.02], [0.09, -0.04]].reverse() as [number, number][], 10), { at: [0, -drop, 0], color: "#1a1410", edge: "#c08a28", metal: 0.5 });
    // Paper in ribs, brighter at the belly.
    const ribs = 7, h = 0.36, prof = (k: number) => 0.09 + 0.12 * Math.sin(Math.PI * k) ** 0.7;
    for (let q = 0; q < ribs; q++) {
      const k0 = q / ribs, k1 = (q + 1) / ribs, m = (k0 + k1) / 2;
      s.add(turned([[prof(k1), -drop - 0.03 - k1 * h], [prof(m) + 0.012, -drop - 0.03 - m * h], [prof(k0), -drop - 0.03 - k0 * h]], 12, true), {
        color: colors[i], glow: colors[i], gain: 0.75 + 0.95 * Math.sin(Math.PI * m), channel: ch, metal: 0, rough: 0.8,
      });
    }
    s.add(turned([[0.06, -0.05], [0.09, -0.04], [0.09, 0], [0, 0]], 10), { at: [0, -drop - 0.03 - h, 0], color: "#1a1410", edge: "#c08a28", metal: 0.5 });
    s.pipe([[0, -drop - h - 0.05, 0], [0.004, -drop - h - 0.13, 0], [0, -drop - h - 0.22, 0]], 0.013, { color: "#c08a28" }, 5, 2);
    g.add(s.mesh(y.paint));
    y.group.add(g);
    y.halos.push({ at: p.clone().add(V(0, -0.32, 0.1)), color: hue(colors[i], 0.4), size: 1.5, channel: ch });
    return { g, sx: new Spring(34, 1.1), sz: new Spring(34, 1.1), p, ch };
  });
  for (const i of [0, 2, 4]) y.lamps.push({ at: list[i].p.clone().add(V(0, -0.32, 0)), color: hue(colors[i], 0.55), radius: 0.24, channel: list[i].ch });
  list.forEach((l, i) => props.push(prop(target(l.g, 0.34, [0, -0.32, 0]), "Paper lantern", (hit) => {
    y.sound.sfx("prop.lantern", { pan: panOf(l.p.x), pitch: 0.85 + i * 0.12 });
    l.sz.v += hit.x > l.p.x ? -7 : 7;
    l.sx.v -= 5;
    y.power.value[l.ch] = 3.6;
    y.particles.emit({ at: l.p.clone().add(V(0, -0.35, 0)), velocity: V(0, 0.9, 0.2), spread: 0.8, color: hue("#ffb060", 3), life: 1.5, size: 0.08, gravity: -0.4, drag: 1.4, style: "glow" }, 16);
    // The string carries the knock along.
    list.forEach((o, n) => n !== i && y.timeline.after(Math.abs(n - i) * 0.09, () => { o.sz.v += (n > i ? 3.2 : -3.2) / Math.abs(n - i); y.power.value[o.ch] = Math.max(y.power.value[o.ch], 1.7); }));
  })));
  return {
    props,
    update(dt, t) {
      list.forEach((l, i) => {
        l.sz.target = Math.sin(t * 1.1 + i * 0.9) * 0.09; l.sx.target = Math.sin(t * 0.8 + i * 1.7) * 0.06;
        l.g.rotation.set(l.sx.update(dt), 0, l.sz.update(dt));
      });
    },
  };
}

/* --------------------------------------------------------- hologram fish -- */

/** A koi of light. One circles the skyline, a small one is the secret of the three signs. */
export function koi(u: CityUniforms, color: string, fade: IUniform<number>): Mesh<BufferGeometry, ShaderMaterial> {
  const pos: number[] = [], uv: number[] = [], RINGS = 26, SEG = 14;
  // Blunt nose, deep shoulder, long taper to the root of the tail.
  const outline = [0.012, 0.075, 0.112, 0.138, 0.155, 0.165, 0.168, 0.163, 0.152, 0.136, 0.118, 0.098, 0.08, 0.064, 0.052, 0.046, 0.05];
  const girth = (k: number) => {
    const x = k * (outline.length - 1), i = Math.min(outline.length - 2, Math.floor(x));
    return outline[i] + (outline[i + 1] - outline[i]) * smooth(x - i, 0, 1);
  };
  const at = (i: number, j: number) => {
    const k = i / RINGS, a = (j / SEG) * Math.PI * 2, r = girth(k);
    return [1 - k * 1.8, Math.sin(a) * r * 1.16, Math.cos(a) * r * 0.86];
  };
  for (let i = 0; i < RINGS; i++) for (let j = 0; j < SEG; j++) {
    const q = [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j), at(i + 1, j + 1), at(i, j + 1)];
    const w = [[i, j], [i + 1, j], [i + 1, j + 1], [i, j], [i + 1, j + 1], [i, j + 1]];
    q.forEach((p, n) => { pos.push(...p); uv.push(w[n][0] / RINGS, w[n][1] / SEG); });
  }
  // Fins are sheets subdivided along their length; uv.x above 2 marks them.
  const fin = (a: number[], b: number[], c: number[], d: number[]) => {
    const S = 6, mix = (p: number[], q: number[], k: number) => p.map((v, i) => v + (q[i] - v) * k);
    for (let i = 0; i < S; i++) {
      const k0 = i / S, k1 = (i + 1) / S;
      const A = mix(a, b, k0), B = mix(a, b, k1), C = mix(d, c, k1), E = mix(d, c, k0);
      for (const [p, x, z] of [[A, k0, 0], [B, k1, 0], [C, k1, 1], [A, k0, 0], [C, k1, 1], [E, k0, 1]] as [number[], number, number][]) { pos.push(...p); uv.push(2 + x, z); }
    }
  };
  fin([-0.72, 0, 0], [-1.65, 0.52, 0], [-1.35, 0.06, 0], [-0.78, -0.02, 0]);
  fin([-0.72, 0, 0], [-1.65, -0.52, 0], [-1.35, -0.06, 0], [-0.78, 0.02, 0]);
  // Second, softer veil behind the tail, and whiskers.
  fin([-0.76, 0.02, 0.01], [-2.05, 0.3, 0.05], [-1.9, -0.02, 0.05], [-0.78, 0, 0.01]);
  fin([-0.76, -0.02, -0.01], [-2.05, -0.3, -0.05], [-1.9, 0.02, -0.05], [-0.78, 0, -0.01]);
  for (const s of [-1, 1]) fin([0.95, -0.05, s * 0.05], [0.86, -0.2, s * 0.13], [0.84, -0.2, s * 0.13], [0.92, -0.06, s * 0.05]);
  fin([0.35, 0.18, 0], [-0.35, 0.42, 0], [-0.5, 0.1, 0], [0.1, 0.18, 0]);
  for (const s of [-1, 1]) {
    fin([0.5, -0.07, s * 0.12], [0.02, -0.26, s * 0.72], [-0.1, -0.2, s * 0.42], [0.32, -0.1, s * 0.13]);
    fin([-0.15, -0.14, s * 0.1], [-0.55, -0.32, s * 0.34], [-0.6, -0.24, s * 0.16], [-0.3, -0.12, s * 0.08]);
  }
  const g = new BufferGeometry();
  g.setAttribute("position", new BufferAttribute(new Float32Array(pos), 3));
  g.setAttribute("uv", new BufferAttribute(new Float32Array(uv), 2));
  g.computeVertexNormals();
  const mesh = new Mesh(g, new ShaderMaterial({
    uniforms: { ...u, uColor: { value: new Color(color) }, uFade: fade }, transparent: true, depthWrite: false, side: DoubleSide, blending: AdditiveBlending,
    vertexShader: /* glsl */ `
      uniform float uTime; varying vec2 vUv; varying vec3 vN, vV, vP;
      void main() {
        vUv = uv; vec3 p = position;
        float k = clamp((0.7 - p.x) / 2.3, 0.0, 1.0);
        float a = sin(uTime * 3.2 + p.x * 2.6) * k * k * 0.42;
        p.z += a; if (uv.x >= 2.0) p.z += sin(uTime * 4.0 + p.x * 5.0 + p.y * 4.0) * 0.06 * (uv.x - 2.0);
        vP = p; vec4 mv = modelViewMatrix * vec4(p, 1.0);
        vN = normalize(normalMatrix * normal); vV = normalize(-mv.xyz);
        gl_Position = projectionMatrix * mv;
      }`,
    fragmentShader: /* glsl */ `
      uniform float uTime, uFade; uniform vec3 uColor; varying vec2 vUv; varying vec3 vN, vV, vP; ${NOISE}
      void main() {
        float rim = pow(1.0 - abs(dot(normalize(vN), normalize(vV))), 1.7), c;
        vec3 tint = uColor;
        if (vUv.x < 1.5) {
          vec2 q = vUv * vec2(24.0, 14.0); q.y += mod(floor(q.x), 2.0) * 0.5;
          vec2 f = fract(q) - vec2(0.0, 0.5); float scale = smoothstep(0.1, 0.0, abs(length(f) - 0.52));
          float patch_ = smoothstep(0.52, 0.55, fbm(vP.xy * 3.1 + 6.0));
          tint = mix(uColor, vec3(1.0, 0.42, 0.16), patch_);
          float eye = smoothstep(0.04, 0.025, distance(vec3(vP.x, abs(vP.z), vP.y), vec3(0.8, 0.085, 0.035)));
          c = 0.1 + rim * 0.9 + scale * 0.28 * smoothstep(0.1, 0.3, vUv.x) + eye * 3.0;
        } else {
          float ray = 0.5 + 0.5 * sin(vUv.y * 34.0);
          c = 0.12 + ray * 0.3 * (1.0 - (vUv.x - 2.0) * 0.5) + smoothstep(0.12, 0.0, 3.0 - vUv.x) * 0.5;
        }
        float scan = 0.72 + 0.28 * sin(gl_FragCoord.y * 1.3 + uTime * 6.0);
        gl_FragColor = vec4(tint * c * scan * uFade, 1.0);
      }`,
  }));
  mesh.frustumCulled = false;
  mesh.renderOrder = 8;
  return mesh;
}
