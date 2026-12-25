// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

/** Curiosities around the glass table that answer when touched. */
import {
  CatmullRomCurve3, Color, CustomBlending, DoubleSide, Group, InstancedMesh, Matrix4, Mesh, OneFactor,
  OneMinusSrcAlphaFactor, PlaneGeometry, Quaternion, ShaderMaterial, Vector3, type BufferGeometry, type IUniform,
  type Material, type MeshStandardMaterial,
} from "three";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import type { Prop, Sound, StageContext } from "../../contracts";
import {
  crystal, damp, NOISE, panOf, prop, rng, Sculpt, Spring, target, turned, V, type Halo, type Particles,
  type Physics, type Timeline,
} from "../neon/kit";
import { ICE, PEACH, ROSE, tinted, VIOLET, type VoidUniforms } from "./sky";
import { ISLES } from "./table";

export interface Observatory {
  ctx: StageContext;
  sound: Sound;
  group: Group;
  paint: Material;
  gem: MeshStandardMaterial;
  particles: Particles;
  physics: Physics;
  timeline: Timeline;
  power: IUniform<number[]>;
  uniforms: VoidUniforms;
  halos: Halo[];
  solid: Sculpt;
  pulse(x: number, z: number, color: Color, strength: number): void;
}
type Part = { props: Prop[]; update(dt: number, t: number): void };
const hue = (c: string, gain = 1) => new Color(c).multiplyScalar(gain);
const merge = (parts: BufferGeometry[]) => { const g = mergeGeometries(parts)!; for (const p of parts) p.dispose(); return g; };
export const POWER = { base: 0, rim: 1, orrery: 2, hole: 3, comet: 4 } as const;

/* --------------------------------------------------------- breaking crystals */

/** Loose pieces shared by every crystal that can break. */
export function shardPool(o: Observatory, count = 72) {
  const mesh = new InstancedMesh(tinted(crystal(rng(21), 0.42, 1, 5, 0.25).translate(0, -0.45, 0), "#9ab4ff", "#ffffff", 9), o.gem, count);
  const zero = new Matrix4().makeScale(0, 0, 0), M = new Matrix4(), S = V();
  for (let i = 0; i < count; i++) { mesh.setMatrixAt(i, zero); mesh.setColorAt(i, new Color(ICE)); }
  mesh.frustumCulled = false;
  mesh.castShadow = true;
  o.group.add(mesh);
  const r = rng(5), owner = new Array<object | null>(count).fill(null);
  let next = 0, quiet = 0;
  return {
    mesh,
    /** Throws `n` pieces from a column of the given height. */
    burst(at: Vector3, height: number, n: number, power: number, color: string, life = 6) {
      for (let k = 0; k < n; k++) {
        const i = (next = (next + 1) % count), a = r() * Math.PI * 2, y = r() * height, s = r.range(0.09, 0.26) * (0.7 + height * 0.25);
        const long = r.range(1.1, 2.1), token = {};
        owner[i] = token;
        mesh.setColorAt(i, new Color(color).lerp(new Color("#ffffff"), r() * 0.4));
        mesh.instanceColor!.needsUpdate = true;
        o.physics.add({
          at: at.clone().add(V(Math.cos(a) * 0.15, y, Math.sin(a) * 0.15)),
          v: V(Math.cos(a) * power * r.range(0.4, 1), power * r.range(0.7, 1.5), Math.sin(a) * power * r.range(0.4, 1)),
          spin: V(r.range(-9, 9), r.range(-9, 9), r.range(-9, 9)), radius: 0.4, size: s, bounce: 0.46, life: life * r.range(0.6, 1),
          hit(v) {
            if (v < 1.4 || quiet > 0) return;
            quiet = 0.05;
            o.sound.sfx("prop.crystal", { pan: panOf(at.x), gain: Math.min(0.35, v * 0.06), pitch: 1.6 + r() * 0.9 });
          },
          sync(b) {
            if (owner[i] !== token) return;
            const q = b.size * Math.min(1, Math.max(0, b.life * 1.6));
            mesh.setMatrixAt(i, b.life <= 0 || b.at.y < -38 ? zero : M.compose(b.at, b.turn, S.set(q, q * long, q)));
            mesh.instanceMatrix.needsUpdate = true;
          },
        });
      }
    },
    update(dt: number) { quiet -= dt; },
  };
}
export type Shards = ReturnType<typeof shardPool>;

export function growths(o: Observatory, shards: Shards): Part {
  const defs = [
    { at: V(-10.85, -0.1, -5.7), h: 2.1, tint: ["#8248ff", "#cfa4ff"], seed: 3, name: "Violet crystal" },
    { at: V(10.95, -0.1, -5.75), h: 2.2, tint: ["#2f7dff", "#8fdcff"], seed: 8, name: "Blue crystal" },
    { at: V(-ISLES.x, ISLES.y, ISLES.z[1] + 0.05), h: 1.25, tint: ["#ff4a9e", "#ffb4dc"], seed: 14, name: "Rose crystal" },
  ];
  const props: Prop[] = [];
  const list = defs.map((d, i) => {
    const r = rng(d.seed), parts: BufferGeometry[] = [];
    parts.push(tinted(crystal(r, d.h * 0.2, d.h, 6), d.tint[0], d.tint[1], i + 1));
    for (let k = 0; k < 6; k++) {
      const a = (k / 6) * Math.PI * 2 + r(), h = d.h * r.range(0.28, 0.62), out = d.h * r.range(0.12, 0.2);
      parts.push(tinted(crystal(r, h * 0.2, h, 5).rotateZ(-Math.cos(a) * r.range(0.25, 0.7)).rotateX(Math.sin(a) * r.range(0.25, 0.7)).translate(Math.cos(a) * out, 0, Math.sin(a) * out), d.tint[0], d.tint[1], i + 1));
    }
    const g = new Group(), body = new Mesh(merge(parts), o.gem);
    body.castShadow = body.receiveShadow = true;
    g.position.copy(d.at);
    g.add(body);
    o.group.add(g);
    // A seat of cut stone so it does not simply hover.
    if (i < 2) {
      const foot = tinted(crystal(rng(d.seed + 50), 0.8, 1.7, 7, 0.9).rotateX(Math.PI).translate(d.at.x, 0.02, d.at.z), "#8fa8ff", "#1a2258");
      const m = new Mesh(foot, o.gem);
      m.receiveShadow = true;
      o.group.add(m);
    }
    o.halos.push({ at: d.at.clone().add(V(0, d.h * 0.35, 0)), color: hue(d.tint[0], 0.2), size: d.h * 2, channel: 0 });
    const s = { g, d, stage: 0, scale: new Spring(110, 9), shake: new Spring(420, 9), heal: 0, id: i + 1, gone: false };
    s.scale.x = s.scale.target = 1;
    props.push(prop(target(g, [d.h * 0.75, d.h, d.h * 0.75], [0, d.h * 0.5, 0]), d.name, (p) => {
      const pan = panOf(d.at.x), glow = o.uniforms.uGlow.value;
      if (s.gone) {
        // Coax it back early.
        o.sound.sfx("prop.crystal", { pan, pitch: 0.7, gain: 0.5 });
        s.heal = Math.min(s.heal, 0.15);
        return;
      }
      s.stage++;
      s.heal = 7;
      s.shake.v += 9;
      glow[s.id] = 0.55;
      o.sound.sfx("prop.crystal", { pan, pitch: 1.25 - s.stage * 0.17 });
      if (s.stage < 3) {
        shards.burst(p.clone(), 0.2, 3, 2.2, d.tint[1], 4);
        o.particles.emit({ at: p.clone(), velocity: V(0, 1.6, 0.6), spread: 2, color: hue(d.tint[1], 3.4), life: 0.9, size: 0.045, gravity: 6, floor: 0.02 }, 18);
        return;
      }
      s.gone = true;
      s.stage = 0;
      s.heal = 4;
      s.scale.x = s.scale.target = s.scale.v = 0;
      g.visible = false;
      o.sound.sfx("prop.crystal", { pan, pitch: 0.55 });
      o.sound.sfx("prop.stone", { pan, pitch: 0.8, gain: 0.7 });
      shards.burst(d.at, d.h * 0.8, 20, 3.1, d.tint[1]);
      const mid = d.at.clone().add(V(0, d.h * 0.4, 0));
      o.particles.emit({ at: mid, velocity: V(0, 2, 0), spread: 5, color: hue(d.tint[1], 5), life: 1.1, size: 0.055, gravity: 5, floor: 0.02 }, 70);
      o.particles.emit({ at: mid, velocity: V(0, 0.6, 0), spread: 0.8, color: hue(d.tint[0], 0.5), life: 1.8, size: 0.9, grow: 2.4, style: "puff" }, 6);
      o.particles.emit({ at: mid, velocity: V(), color: hue(d.tint[0], 2.2), life: 0.32, size: 2.6, grow: 1.5, style: "glow" });
      o.pulse(d.at.x * 0.9, d.at.z, hue(d.tint[0]), 1.4);
      o.ctx.shake(0.16);
    }));
    return s;
  });
  return {
    props,
    update(dt, t) {
      for (const s of list) {
        const crack = o.uniforms.uCrack.value, glow = o.uniforms.uGlow.value;
        crack[s.id] = damp(crack[s.id], s.gone ? 0 : s.stage * 0.5, 14, dt);
        glow[s.id] = damp(glow[s.id], 0.1 + 0.05 * Math.sin(t * 0.8 + s.id), 2.2, dt);
        if (s.heal > 0) {
          s.heal -= dt;
          if (s.heal <= 0) {
            s.stage = 0;
            if (s.gone) {
              s.gone = false;
              s.g.visible = true;
              s.scale.target = 1;
              glow[s.id] = 1.4;
              o.sound.sfx("prop.crystal", { pan: panOf(s.d.at.x), pitch: 1.5, gain: 0.6 });
              o.particles.emit({ at: s.d.at.clone(), velocity: V(0, 1.4, 0), spread: 1.1, color: hue(s.d.tint[1], 2.6), life: 1.4, size: 0.09, gravity: -0.5, drag: 1, style: "glow" }, 22);
            }
          }
        }
        const k = Math.max(0.001, s.scale.update(dt)), w = s.shake.update(dt);
        s.g.scale.set(k ** 1.4, k, k ** 1.4);
        s.g.rotation.set(w * 0.02, 0, -w * 0.03);
      }
    },
  };
}

/* --------------------------------------------------------- tuning crystals */

export function forks(o: Observatory, onAll: () => void): Part {
  // A pentatonic row, long and low to short and high.
  const notes = [0, 2, 4, 7, 9].map((n) => 2 ** (n / 12)), tints = ["#6f8cff", "#5fb8ff", "#6fe8f0", "#a8a0ff", "#ff9fdc"];
  const heard = new Set<number>(), props: Prop[] = [];
  const list = notes.map((note, i) => {
    const h = 0.98 - i * 0.105, r = rng(70 + i), g = new Group(), parts: BufferGeometry[] = [];
    g.position.set(-7.55 + i * 1.02, -0.02, -6.78 + i * 0.03);
    const tine = (side: number) => tinted(crystal(r, 0.085, h * 0.78, 5, 0.9).translate(side * 0.13, h * 0.24, 0), tints[i], "#d4e4ff", i + 4);
    parts.push(tine(-1), tine(1));
    parts.push(tinted(crystal(r, 0.1, h * 0.32, 6, 0.6).translate(0, 0.02, 0), tints[i], tints[i], i + 4));
    parts.push(tinted(crystal(r, 0.075, 0.36, 5, 0.9).rotateZ(Math.PI / 2).translate(0.17, h * 0.27, 0), tints[i], tints[i], i + 4));
    const body = new Mesh(merge(parts), o.gem);
    body.castShadow = true;
    g.add(body);
    g.rotation.x = -0.16;
    o.group.add(g);
    o.solid.add(turned([[0.2, 0], [0.22, 0.02], [0.2, 0.07], [0.12, 0.09], [0.09, 0.15], [0.06, 0.16]], 8), { at: [g.position.x, 0.0, g.position.z], color: "#8a93ad", edge: "#e2e8f8", metal: 0.9, rough: 0.25 });
    o.solid.add(turned([[0, -0.4], [0.15, -0.2], [0.24, 0]], 6), { at: [g.position.x, 0.0, g.position.z], color: "#2b3048", metal: 0.8, rough: 0.3 });
    const s = { g, body, i, note, ring: 0 };
    const strike = (gain = 1) => {
      s.ring = 1;
      o.uniforms.uGlow.value[i + 4] = 0.85 * gain;
      o.sound.sfx("prop.bell", { pan: panOf(g.position.x), pitch: note, gain: gain * 0.8 });
      o.sound.sfx("prop.crystal", { pan: panOf(g.position.x), pitch: note * 1.5, gain: 0.3 * gain });
      const top = g.position.clone().add(V(0, h * 0.75, 0));
      for (let k = 0; k < 3; k++) o.particles.emit({ at: g.position.clone().add(V(0, 0.09, 0)), velocity: V(), color: hue(tints[i], 1.8), life: 1.2, size: 0.4, grow: 6.5, style: "ring", delay: k * 0.16 });
      o.particles.emit({ at: top, velocity: V(0, 1.1, 0.2), spread: 0.7, color: hue(tints[i], 3), life: 1.5, size: 0.09, gravity: -0.3, drag: 1.4, style: "glow" }, 9);
      o.pulse(g.position.x, -6.6, hue(tints[i]), 0.55 * gain);
    };
    props.push(prop(target(g, [0.62, h + 0.25, 0.5], [0, h * 0.5, 0]), "Tuning crystal " + (i + 1), () => {
      strike();
      heard.add(i);
      if (heard.size < notes.length) return;
      heard.clear();
      // The whole row answers as a chord, then the chart lights.
      list.forEach((q, n) => o.timeline.after(0.55 + n * 0.09, () => q.strike(0.7)));
      o.timeline.after(1.1, onAll);
    }));
    return { ...s, s, strike };
  });
  return {
    props,
    update(dt, t) {
      for (const { s, g, body } of list) {
        s.ring = damp(s.ring, 0, 1.5, dt);
        const glow = o.uniforms.uGlow.value;
        glow[s.i + 4] = damp(glow[s.i + 4], 0.12 + 0.06 * Math.sin(t * 1.1 + s.i), 1.8, dt);
        body.scale.x = 1 + Math.sin(t * 70 * s.note) * 0.13 * s.ring;
        g.position.y = -0.02 + Math.abs(Math.sin(t * 9)) * s.ring * 0.03;
      }
    },
  };
}

/* ----------------------------------------------------------------- orrery */

export function orrery(o: Observatory): Part {
  const at = V(ISLES.x - 0.05, ISLES.y, ISLES.z[1] + 0.05), brass = "#b98a4a", bright = "#ffdca0", g = new Group();
  o.solid.add(turned([[0.5, 0], [0.54, 0.03], [0.5, 0.09], [0.3, 0.13], [0.24, 0.2], [0.1, 0.26], [0.07, 0.36], [0.11, 0.4], [0.07, 0.44], [0.05, 0.5]], 16), { at: [at.x, at.y, at.z], color: brass, edge: bright, metal: 0.95, rough: 0.28 });
  g.position.copy(at).add(V(0, 0.95, 0));
  o.group.add(g);
  const hoop = (rad: number, w: number, color: string, marks: number) => {
    const s = new Sculpt();
    s.add(turned([[rad, -w], [rad + 0.035, -w * 0.8], [rad + 0.035, w * 0.8], [rad, w], [rad - 0.012, w * 0.6], [rad - 0.012, -w * 0.6], [rad, -w]], 40), { color, edge: bright, metal: 0.95, rough: 0.22, foot: 0.9 });
    for (let i = 0; i < marks; i++) {
      const a = (i / marks) * Math.PI * 2;
      s.add(turned([[0.02, 0], [0.018, 0.012], [0, 0.016]], 5), { at: [Math.cos(a) * (rad + 0.03), 0, Math.sin(a) * (rad + 0.03)], turn: [0, -a, -Math.PI / 2], color: bright, glow: i % 3 ? "#000" : ICE, gain: 2, channel: POWER.orrery, metal: 0.8 });
    }
    return s;
  };
  // Each ring carries a world and turns on its own axis.
  const spec = [
    { rad: 0.56, tilt: V(0.5, 0, 0.35), rate: 0.35, planet: 0.085, color: "#5f8cff", glow: "#2040a0" },
    { rad: 0.42, tilt: V(-0.7, 0, 0.5), rate: -0.6, planet: 0.06, color: "#ff9a6a", glow: "#a04020" },
    { rad: 0.29, tilt: V(0.9, 0, -0.6), rate: 1.0, planet: 0.045, color: "#8ff0d0", glow: "#208060" },
  ];
  const rings = spec.map((c, i) => {
    const frame = new Group(), s = hoop(c.rad, 0.028 - i * 0.004, i === 1 ? "#8a93ad" : brass, 12);
    s.add(turned([[0, -1], [0.38, -0.92], [0.71, -0.71], [0.92, -0.38], [1, 0], [0.92, 0.38], [0.71, 0.71], [0.38, 0.92], [0, 1]], 14, true), { at: [c.rad + 0.02, 0, 0], scale: c.planet, color: c.color, glow: c.glow, gain: 0.7, channel: POWER.orrery, metal: 0.1, rough: 0.5 });
    if (!i) s.add(turned([[1.35, 0], [1.9, 0.03], [1.9, -0.03], [1.35, 0]], 18), { at: [c.rad + 0.02, 0, 0], turn: [0.5, 0, 0.3], scale: c.planet, color: "#c8d4ff", metal: 0.6, rough: 0.3 });
    const m = s.mesh(o.paint);
    frame.rotation.set(c.tilt.x, 0, c.tilt.z);
    frame.add(m);
    g.add(frame);
    return { frame, m, c };
  });
  const sun = new Sculpt();
  sun.add(turned([[0, -0.1], [0.07, -0.07], [0.1, 0], [0.07, 0.07], [0, 0.1]], 10, true), { color: "#402010", glow: PEACH, gain: 2.6, channel: POWER.orrery });
  g.add(sun.mesh(o.paint, false));
  o.halos.push({ at: g.position.clone(), color: hue(PEACH, 0.5), size: 1.7, channel: POWER.orrery });
  let speed = 1, spent = 0;
  return {
    props: [prop(target(g, 0.72), "Orrery", (p) => {
      o.sound.sfx("prop.bell", { pan: 0.65, pitch: 0.75 + Math.min(1, speed / 24) * 0.6, gain: 0.7 });
      speed = Math.min(26, speed + 9);
      spent = 0;
      o.power.value[POWER.orrery] = 2.6;
      o.particles.emit({ at: p.clone(), velocity: V(0, 1.6, 0.5), spread: 1.9, color: hue(PEACH, 3.6), life: 0.9, size: 0.045, gravity: 5, floor: ISLES.y + 0.02 }, 24);
      if (speed > 24) o.pulse(at.x * 0.9, at.z, hue(PEACH), 1.2);
    })],
    update(dt, t) {
      speed = damp(speed, 1, 0.42, dt);
      for (const { frame, m, c } of rings) {
        m.rotation.y += c.rate * speed * dt;
        frame.rotation.y += c.rate * 0.24 * speed * dt;
      }
      g.position.y = at.y + 0.95 + Math.sin(t * 0.9) * 0.02;
      // Fast spin throws light off the rings.
      if (speed > 6 && (spent -= dt) < 0) {
        spent = 0.03;
        const a = t * 17;
        o.particles.emit({ at: g.position.clone().add(V(Math.cos(a) * 0.55, Math.sin(a * 0.7) * 0.3, Math.sin(a) * 0.55)), velocity: V(-Math.sin(a) * 2, 0.6, Math.cos(a) * 2), spread: 0.4, color: hue(PEACH, 2.6), life: 0.6, size: 0.035, gravity: 1 });
      }
    },
  };
}

/* ------------------------------------------------------------- black hole */

export function blackHole(o: Observatory): Part {
  const at = V(ISLES.x, ISLES.y + 0.95, ISLES.z[0] - 0.05), feed: IUniform<number> = { value: 0 };
  // Three claws hold it over the islet.
  for (let i = 0; i < 3; i++) {
    const a = (i / 3) * Math.PI * 2 + 0.5, c = Math.cos(a), s = Math.sin(a);
    o.solid.pipe([[at.x + c * 0.3, ISLES.y, at.z + s * 0.3], [at.x + c * 0.62, ISLES.y + 0.3, at.z + s * 0.62], [at.x + c * 0.6, ISLES.y + 0.62, at.z + s * 0.6], [at.x + c * 0.45, ISLES.y + 0.84, at.z + s * 0.45]], 0.036, { color: "#8a93ad", metal: 0.95, rough: 0.25 }, 6, 5);
    o.solid.add(turned([[0, -0.07], [0.05, 0], [0, 0.07]], 6), { at: [at.x + c * 0.44, ISLES.y + 0.86, at.z + s * 0.44], glow: VIOLET, gain: 2.4, channel: POWER.hole });
  }
  o.solid.add(turned([[0.42, 0], [0.45, 0.03], [0.4, 0.07], [0.2, 0.09], [0, 0.09]], 12), { at: [at.x, ISLES.y, at.z], color: "#2b3048", edge: "#aab4d0", metal: 0.9, rough: 0.3 });
  const mesh = new Mesh(new PlaneGeometry(2.6, 2.6), new ShaderMaterial({
    uniforms: { ...o.uniforms, uFeed: feed, uPower: o.power }, transparent: true, depthWrite: false, side: DoubleSide,
    blending: CustomBlending, blendSrc: OneFactor, blendDst: OneMinusSrcAlphaFactor,
    vertexShader: "varying vec2 vUv; void main(){ vUv = position.xy / 1.3; vec4 mv = modelViewMatrix * vec4(0.0, 0.0, 0.0, 1.0); mv.xy += position.xy; mv.z += 0.35; gl_Position = projectionMatrix * mv; }",
    fragmentShader: /* glsl */ `
      uniform float uTime, uFeed, uPower[24]; varying vec2 vUv; ${NOISE}
      float disk(vec2 p, float inner, float outer) {
        float r = length(p), a = atan(p.y, p.x), band = smoothstep(inner, inner + 0.05, r) * smoothstep(outer, inner + 0.1, r);
        float turn = uTime * (1.6 + uFeed * 3.0) / (0.3 + r * 2.0);
        vec2 q = vec2(cos(a + turn), sin(a + turn)) * r;
        return band * (0.35 + 1.3 * pow(fbm(q * 5.5 + vec2(0.0, r * 9.0)), 1.6) * 1.8);
      }
      void main() {
        vec2 p = mat2(0.94, -0.34, 0.34, 0.94) * vUv; float r = length(p);
        // Flat disk seen at a slant, and its far side bent up over the shadow.
        float flat_ = disk(vec2(p.x, p.y * 2.7), 0.36, 0.95);
        float bent = disk(p * vec2(1.0, 0.94), 0.33, 0.56) * 0.75;
        float front = step(p.y, 0.0), hole = smoothstep(0.335, 0.315, r);
        float beam = 0.85 + 0.45 * p.x / max(r, 0.2);
        vec3 hot = vec3(1.0, 0.56, 0.3), cool = vec3(0.62, 0.3, 1.0);
        vec3 c = mix(hot, cool, smoothstep(0.35, 0.85, length(vec2(p.x, p.y * 2.7)))) * flat_ * beam * 1.15 * (hole > 0.5 ? front : 1.0);
        c += mix(hot, cool, 0.35) * bent * beam * 0.45 * (1.0 - hole);
        c += vec3(1.0, 0.86, 0.72) * exp(-abs(r - 0.335) * 70.0) * 1.1;
        c += cool * exp(-r * 3.4) * 0.2 * (1.0 - hole);
        c *= uPower[${POWER.hole}] * (1.0 + uFeed * 0.3) * smoothstep(1.0, 0.75, r);
        gl_FragColor = vec4(c, max(hole, smoothstep(0.55, 0.3, r) * 0.5));
      }`,
  }));
  mesh.position.copy(at);
  mesh.renderOrder = 6;
  o.group.add(mesh);
  // Motes that spiral in and stretch before they vanish.
  const N = 30, swarm = new InstancedMesh(tinted(crystal(rng(3), 0.3, 1, 4, 0.3).translate(0, -0.45, 0), "#ffd8b8", "#ffffff", 9), o.gem, N);
  const r = rng(12), zero = new Matrix4().makeScale(0, 0, 0), M = new Matrix4(), Q = new Quaternion(), S = V(), P = V(), T = V(), UP = V(0, 1, 0);
  const motes = Array.from({ length: N }, () => ({ d: 0, a: 0, tilt: 0, s: 0 }));
  for (let i = 0; i < N; i++) { swarm.setMatrixAt(i, zero); swarm.setColorAt(i, new Color(r.pick([PEACH, VIOLET, ICE]))); }
  swarm.frustumCulled = false;
  o.group.add(swarm);
  const size = new Spring(120, 7);
  let cursor = 0, trickle = 0;
  const toss = (n: number, far: number) => { for (let k = 0; k < n; k++) motes[cursor++ % N] = { d: r.range(far * 0.7, far), a: r() * Math.PI * 2, tilt: r.range(-0.5, 0.5), s: r.range(0.05, 0.12) }; };
  return {
    props: [prop(target(o.group, 0.72, [at.x, at.y, at.z]), "Pocket black hole", () => {
      o.sound.sfx("prop.crystal", { pan: 0.65, pitch: 0.4 });
      o.sound.sfx("exile", { pan: 0.65, pitch: 1.4, gain: 0.35 });
      toss(16, 1.5);
      feed.value = Math.min(2.2, feed.value + 1.3);
      size.v += 6;
      o.power.value[POWER.hole] = 1.35;
      o.pulse(at.x * 0.88, at.z, hue(VIOLET), 1);
    })],
    /** Swallows whatever is thrown at it. */
    update(dt, t) {
      feed.value = damp(feed.value, 0, 1.1, dt);
      mesh.scale.setScalar(1 + size.update(dt) * 0.1);
      mesh.position.y = at.y + Math.sin(t * 0.7) * 0.03;
      if ((trickle -= dt) < 0) { trickle = 1.7; toss(1, 1.0); }
      motes.forEach((m, i) => {
        if (m.d <= 0) return;
        m.d -= dt * (0.16 + 0.22 / Math.max(0.12, m.d));
        m.a += dt * (1.3 / Math.max(0.1, m.d) ** 1.1);
        if (m.d < 0.2) {
          m.d = 0;
          feed.value = Math.min(2.2, feed.value + 0.12);
          swarm.setMatrixAt(i, zero);
        } else {
          P.set(Math.cos(m.a) * m.d, Math.sin(m.a + m.tilt) * m.d * 0.35 * (1 + m.tilt), Math.sin(m.a) * m.d);
          T.set(-Math.sin(m.a), 0, Math.cos(m.a));
          Q.setFromUnitVectors(UP, T);
          const pull = Math.min(3, 0.5 / m.d), k = m.s * Math.min(1, (m.d - 0.18) * 6);
          swarm.setMatrixAt(i, M.compose(P.add(at), Q, S.set(k / Math.sqrt(pull + 1), k * (1.2 + pull), k / Math.sqrt(pull + 1))));
        }
        swarm.instanceMatrix.needsUpdate = true;
      });
    },
  };
}

/* ------------------------------------------------------------------ comet */

export function comet(o: Observatory): Part & { launch(): void } {
  const home = V(5.9, 0.42, -6.72);
  o.solid.add(turned([[0.26, 0], [0.28, 0.02], [0.24, 0.08], [0.1, 0.11], [0.07, 0.15], [0, 0.16]], 10), { at: [home.x, 0, home.z], color: "#8a93ad", edge: "#e2e8f8", metal: 0.9, rough: 0.25 });
  for (let i = 0; i < 4; i++) {
    const a = (i / 4) * Math.PI * 2 + 0.4, c = Math.cos(a), s = Math.sin(a);
    o.solid.pipe([[home.x + c * 0.06, 0.12, home.z + s * 0.06], [home.x + c * 0.25, 0.22, home.z + s * 0.25], [home.x + c * 0.23, 0.42, home.z + s * 0.23]], 0.018, { color: "#b98a4a", metal: 0.95, rough: 0.25 }, 5, 4);
  }
  o.solid.add(turned([[0, -0.4], [0.18, -0.2], [0.27, 0]], 6), { at: [home.x, 0, home.z], color: "#2b3048", metal: 0.8 });
  const g = new Group(), s = new Sculpt(), r = rng(44);
  s.add(crystal(r, 0.13, 0.26, 6).translate(0, -0.12, 0), { color: "#ffffff", glow: "#bfe8ff", gain: 1.8, channel: POWER.comet });
  for (let i = 0; i < 5; i++) s.add(crystal(r, 0.05, 0.2, 4), { turn: [r() * 6, r() * 6, 0], color: "#ffffff", glow: ICE, gain: 2.4, channel: POWER.comet });
  g.add(s.mesh(o.paint, false));
  g.position.copy(home);
  o.group.add(g);
  const flare = V(), path = new CatmullRomCurve3([
    home, V(8.6, 2.0, -8.2), V(12.6, 1.4, -4), V(12.4, -1.5, 3), V(8, -3.4, 9.5), V(-8, -3.4, 9.5), V(-12.4, -1.5, 3), V(-12.4, 1.6, -4.5), V(-6, 1.4, -8.8), V(2, 0.9, -8.3), home,
  ]);
  const drop = new Spring(190, 7);
  let flying = false, drip = 0;
  const launch = () => {
    if (flying) return;
    flying = true;
    o.sound.sfx("attack.whoosh", { pan: 0.4, pitch: 1.4, gain: 0.6 });
    o.sound.sfx("prop.crystal", { pan: 0.4, pitch: 1.9 });
    o.power.value[POWER.comet] = 3;
    if (o.ctx.reducedMotion) {
      // No long flight: it hops in its cradle.
      flying = false;
      drop.v = 6;
      return;
    }
    let lap = 0;
    o.timeline.play(3.6, (k) => {
      const e = k < 0.12 ? (k / 0.12) ** 2 * 0.07 : 0.07 + (k - 0.12) / 0.88 * 0.93;
      path.getPointAt(Math.min(1, e), g.position);
      const n = Math.floor(k * 400);
      if (n === lap) return;
      lap = n;
      o.particles.emit({ at: g.position.clone(), velocity: V(0, -0.1, 0), spread: 0.25, color: hue(n % 4 ? "#9fdcff" : PEACH, 1.7), life: 1.1, size: 0.36, grow: 0.15, drag: 1, style: "glow" }, 2);
      if (n % 48 === 0) o.pulse(g.position.x * 0.82, g.position.z * 0.8, hue(ICE), 0.35);
    }, 0, () => {
      flying = false;
      drop.v = -7;
      o.sound.sfx("prop.crystal", { pan: 0.4, pitch: 1.3 });
      o.particles.emit({ at: home, velocity: V(0, 1.8, 0), spread: 2.4, color: hue(ICE, 4), life: 0.8, size: 0.05, gravity: 7, floor: 0.02 }, 36);
    });
  };
  return {
    launch,
    props: [prop(target(g, 0.42), "Captive comet", launch)],
    update(dt, t) {
      g.rotation.y += dt * (flying ? 9 : 0.7);
      g.rotation.x = Math.sin(t * 0.6) * 0.3;
      const y = drop.update(dt);
      if (!flying) g.position.copy(home).add(flare.set(0, y * 0.12 + Math.sin(t * 1.3) * 0.03, 0));
      if (!flying && (drip -= dt) < 0) { drip = 0.16; o.particles.emit({ at: g.position.clone(), velocity: V(0, 0.35, -0.1), spread: 0.2, color: hue(ICE, 1.1), life: 1.2, size: 0.1, drag: 0.6, style: "glow" }); }
    },
  };
}
