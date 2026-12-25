// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Color, CubeCamera, Group, HalfFloatType, Mesh, PMREMGenerator, PointLight, Scene, Vector3, WebGLCubeRenderTarget } from "three";
import type { Battlefield, BattlefieldInfo, Mood, Sound, StageContext, StageEvent } from "../contracts";
import { blackHole, comet, forks, growths, orrery, POWER, shardPool, type Observatory } from "./meridian/props";
import {
  aurora, bakeNebula, brokenRing, constellations, crystalMaterial, darkStar, DEEP, ICE, IDS, PEACH, ROSE, skyDome,
  starfield, VIOLET, type VoidUniforms,
} from "./meridian/sky";
import { buildFloor, buildSetting, buildSlab, ISLES, OUTLINE } from "./meridian/table";
import { inside } from "./neon/deck";
import { Bin, damp, halos, manaColor, paintMaterial, Particles, Physics, powers, rng, Sculpt, Timeline, V, type Halo } from "./neon/kit";

const mood = (): Mood => ({
  background: new Color(0x05061a),
  fog: { color: new Color(0x120c30), near: 34, far: 190 },
  key: { color: new Color(0xd6e4ff), intensity: 2.7, position: new Vector3(-7, 15, 2) },
  fill: { sky: new Color(0x7f8fe0), ground: new Color(0x2a1a5a), intensity: 0.85 },
  rim: { color: new Color(0xffb080), intensity: 1.9, position: new Vector3(5, 6, -14) },
  exposure: 1.05,
  bloom: { strength: 0.42, radius: 0.62, threshold: 1 },
  grade: { lift: new Color(0.002, 0.002, 0.01), gain: new Color(1, 0.99, 1.03), saturation: 1.08, vignette: 0.36 },
  accent: [ICE, "#c79bff"],
});

async function load(ctx: StageContext, sound: Sound): Promise<Battlefield> {
  const { renderer, quality } = ctx, bin = new Bin(), group = new Group(), low = quality.tier === "low";
  group.name = "meridian";
  const uniforms: VoidUniforms = {
    uTime: { value: 0 }, uSwell: { value: 0 }, uChart: { value: 0 }, uEclipse: { value: 0 }, uSky: { value: null },
    uGlow: { value: new Array<number>(IDS).fill(0) }, uCrack: { value: new Array<number>(IDS).fill(0) },
  };
  uniforms.uGlow.value[9] = 0.35;
  uniforms.uSky.value = bakeNebula(renderer, bin, low ? 512 : 1024);
  const pmrem = new PMREMGenerator(renderer);
  // Metal reflects a small softened copy; that is all a rough reflection needs.
  const small = bin.keep(new WebGLCubeRenderTarget(128, { type: HalfFloatType })), studio = new Scene(), dome = skyDome(uniforms);
  studio.add(dome);
  new CubeCamera(0.1, 400, small).update(renderer, studio);
  const env = bin.keep(pmrem.fromCubemap(small.texture));
  pmrem.dispose();

  const power = powers(), gem = bin.keep(crystalMaterial(uniforms)), hull = bin.keep(crystalMaterial(uniforms, 1));
  const paint = bin.keep(paintMaterial(power, 0, env.texture, 3.2));
  const flare = { value: 0 }, ring = brokenRing(gem, low ? 60 : 130), star = darkStar(uniforms, flare);
  group.add(dome, starfield(uniforms, low ? 500 : 1300), star, aurora(uniforms), constellations(uniforms), ring.ring, ring.chips);

  const glow: Halo[] = [], solid = new Sculpt(), timeline = new Timeline();
  const particles = new Particles(Math.round(1500 * Math.max(0.35, quality.particles)));
  const physics = new Physics(
    (x, z) => {
      if (inside(OUTLINE, x, z)) return 0;
      for (const k of [-1, 1]) for (const c of ISLES.z) if (Math.hypot((x - k * ISLES.x) / 0.82, z - c) < ISLES.r * 0.92) return ISLES.y;
      return -Infinity;
    },
    // A soft wall keeps rubble off the cards.
    (b) => { if (b.at.y > -0.2 && Math.abs(b.at.x) < 9.1 && Math.abs(b.at.z) < 6.4) b.v.x += Math.sign(b.at.x) * 0.5; },
    8,
  );
  let floor: ReturnType<typeof buildFloor> | undefined;
  const o: Observatory = {
    ctx, sound, group, paint, gem, particles, physics, timeline, power, uniforms, halos: glow, solid,
    pulse: (x, z, c, s) => floor?.pulse(x, z, c, s),
  };
  floor = buildFloor(renderer, bin, uniforms);
  buildSetting(solid, glow);
  const slab = new Mesh(buildSlab(), hull);
  slab.castShadow = slab.receiveShadow = true;

  /* Secret: play all five tuning crystals and the chart of the sky wakes. */
  let chart = 0;
  const r = rng(29);
  const awaken = () => {
    chart = 14;
    sound.sfx("signature.rise", { gain: 0.6, pitch: 1.2 });
    flare.value = 1.4;
    o.pulse(0, 0, new Color(PEACH), 1.8);
    wanderer.launch();
    for (let i = 0; i < 60; i++) {
      const a = r() * Math.PI * 2, d = r.range(2.4, 8.4);
      particles.emit({ at: V(Math.cos(a) * d, 0.05, Math.sin(a) * d * 0.72), velocity: V(0, r.range(0.4, 1.1), 0), spread: 0.1, color: new Color(r.pick([ICE, PEACH, "#ffffff"])).multiplyScalar(1.6), life: 2.6, size: 0.1, drag: 0.6, style: "glow", delay: d * 0.09 });
    }
  };
  const shards = shardPool(o), wanderer = comet(o);
  const parts = [growths(o, shards), forks(o, awaken), orrery(o), blackHole(o), wanderer];
  const setting = solid.mesh(paint);
  group.add(slab, floor.mesh, setting, halos(glow, power), particles);
  const left = new PointLight(VIOLET, 0, 9, 1.8), right = new PointLight(ICE, 0, 9, 1.8);
  left.position.set(-9.6, 1.8, -5);
  right.position.set(9.6, 1.8, -5);
  group.add(left, right);

  /* The void answers the match. */
  let align = 0, alignGoal = 0, rush = 0, tide = 0, tideGoal = 0, dusk = 0, over: "won" | "lost" | null = null;
  const swell = (v: number) => { uniforms.uSwell.value = Math.max(uniforms.uSwell.value, ctx.reducedMotion ? v * 0.5 : v); };
  const hold = (seconds: number) => { alignGoal = 1; timeline.after(seconds, () => { alignGoal = 0; }); };
  function react(e: StageEvent) {
    switch (e.type) {
      case "turn":
        tideGoal = e.mine ? 1 : -1;
        o.pulse(0, 0, new Color(e.mine ? ICE : VIOLET), 0.9);
        swell(0.35);
        break;
      case "cast":
        o.pulse(0, e.mine ? 2 : -2, manaColor(e.colors), 0.7);
        rush += 2;
        break;
      case "enter": {
        const c = manaColor(e.colors);
        o.pulse(e.at.x, e.at.z, c, e.signature ? 1.9 : 0.7);
        if (e.signature) {
          swell(1.3);
          hold(2.6);
          flare.value = 1.3;
          if (e.signature === "eclipse") dusk = 1.4;
          for (const k of [1, 2, 3]) uniforms.uGlow.value[k] = 1.3;
        }
        break;
      }
      case "attack":
        rush += 5;
        o.pulse(0, 0, new Color(e.mine ? ICE : VIOLET), 0.5 + Math.min(0.8, e.count * 0.15));
        break;
      case "impact":
        o.pulse(e.at.x, e.at.z, new Color("#dff2ff"), Math.min(1.7, 0.3 + e.power * 0.17));
        if (e.power >= 5) {
          swell(0.8); rush += 9; flare.value = 1;
          // Loose chips jump off the rim crystals.
          for (const k of [-1, 1]) shards.burst(V(k * 10.6, 0.3, -5.2), 0.5, 5, 2.4, k < 0 ? VIOLET : ICE, 4);
        }
        break;
      case "death":
        o.pulse(e.at.x, e.at.z, new Color(VIOLET), 0.8);
        dusk = Math.max(dusk, 0.25);
        break;
      case "life":
        o.pulse(e.at.x, e.at.z, new Color(e.delta < 0 ? ROSE : "#9dffd8"), Math.min(1.5, 0.5 + Math.abs(e.delta) * 0.12));
        if (e.delta < 0 && e.mine) dusk = Math.max(dusk, Math.min(0.9, 0.25 - e.delta * 0.08));
        if (e.delta > 0) swell(0.3);
        break;
      case "sweep":
        // Everything holds still in the dark, then the sky rushes back.
        dusk = 1.5;
        hold(1.6);
        o.pulse(e.at.x, e.at.z, new Color("#f0e8ff"), 2.4);
        timeline.after(1.25, () => { swell(1.7); flare.value = 1.8; o.pulse(0, 0, new Color(PEACH), 1.8); });
        break;
      case "gameover":
        over = e.won ? "won" : "lost";
        if (e.won) { awaken(); swell(1.4); alignGoal = 1; tideGoal = 1; } else dusk = 1.5;
        break;
    }
  }
  const deep = new Color(DEEP), glowGoal = (t: number) => 0.92 + 0.08 * Math.sin(t * 0.7);
  const field: Battlefield = {
    id: "meridian", group, mood: mood(), props: parts.flatMap((p) => p.props), react,
    update(dt, t) {
      uniforms.uTime.value = t;
      timeline.update(t);
      chart = Math.max(0, chart - dt);
      dusk = Math.max(over === "lost" ? 0.55 : 0, dusk - dt * 0.75);
      uniforms.uSwell.value = damp(uniforms.uSwell.value, 0.06 + 0.06 * Math.sin(t * 0.33), 1.5, dt);
      uniforms.uChart.value = damp(uniforms.uChart.value, chart > 0 || over === "won" ? 1 : 0, 1.8, dt);
      uniforms.uEclipse.value = damp(uniforms.uEclipse.value, Math.min(1, dusk), dusk > 0.9 ? 8 : 2.5, dt);
      flare.value = damp(flare.value, 0.12 + 0.1 * Math.sin(t * 0.47) + uniforms.uChart.value * 0.4, 1.3, dt);
      align = damp(align, alignGoal, alignGoal ? 3.2 : 1, dt);
      rush = damp(rush, 0, 1.2, dt);
      tide = damp(tide, tideGoal, 1.6, dt);
      for (let c = 0; c < power.value.length; c++) power.value[c] = damp(power.value[c], glowGoal(t + c) * (c === POWER.rim ? 1 + uniforms.uSwell.value * 0.8 - uniforms.uEclipse.value * 0.6 : 1), 2.4, dt);
      physics.update(dt);
      shards.update(dt);
      for (const p of parts) p.update(dt, t);
      ring.update(dt, t, align, rush);
      floor!.uniforms.uTurn.value = tide;
      const lit = 1 + uniforms.uSwell.value * 0.6 - uniforms.uEclipse.value * 0.6;
      left.intensity = (9 + 12 * uniforms.uGlow.value[1]) * lit * (1 - 0.2 * tide);
      right.intensity = (8 + 12 * uniforms.uGlow.value[2]) * lit * (1 + 0.2 * tide);
      left.color.set(VIOLET).lerp(deep, 0.2 + 0.2 * Math.sin(t * 0.2));
      particles.update(t);
    },
    dispose() {
      group.removeFromParent();
      bin.dispose(group);
    },
  };
  return field;
}

export const info: BattlefieldInfo = {
  id: "meridian",
  name: "Crystalline Void",
  tagline: "A chart of dead stars, still keeping time.",
  load,
};
