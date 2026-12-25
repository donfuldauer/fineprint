// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Color, PlaneGeometry, PointLight, Vector3, type Texture } from "three";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import type { BattlefieldInfo, ManaColor, Mood, Sound, StageContext } from "../contracts";
import { bakeEnvironment, bakeGobo, bakeStone } from "./ziggurat/kit/bake";
import { foliage, surface } from "./ziggurat/kit/material";
import { Drift } from "./ziggurat/kit/particles";
import { cascade, channel, dome, scatter, shafts, Water } from "./ziggurat/kit/scene";
import { bakeTable } from "./ziggurat/kit/table";
import { World } from "./ziggurat/kit/world";
import { flower, gong, idol, lilies, runes, urn, GOLD, type Shared } from "./ziggurat/props";
import { planting, plants, ruins, SKY, vineList, vines, WATER } from "./ziggurat/scenery";
import { CARVE, PAINT, SIZE, tableGeometry } from "./ziggurat/table";

export const MANA: Record<ManaColor, Color> = {
  W: new Color(1.0, 0.86, 0.5), U: new Color(0.2, 0.55, 1.0), B: new Color(0.52, 0.28, 0.9), R: new Color(1.0, 0.3, 0.12), G: new Color(0.25, 0.95, 0.35),
};

const mood = (): Mood => ({
  background: new Color(0.62, 0.42, 0.2),
  fog: { color: new Color(0.66, 0.44, 0.215), near: 30, far: 150 },
  key: { color: new Color(1.0, 0.80, 0.52), intensity: 5.0, position: new Vector3(-11, 13.5, -8.5) },
  fill: { sky: new Color(0.74, 0.74, 0.62), ground: new Color(0.30, 0.22, 0.10), intensity: 0.95 },
  rim: { color: new Color(0.45, 0.85, 0.80), intensity: 0.7, position: new Vector3(11, 7, 9) },
  exposure: 1.0,
  bloom: { strength: 0.42, radius: 0.7, threshold: 1 },
  grade: { lift: new Color(0.004, 0.006, 0.008), gain: new Color(1.03, 1.0, 0.95), saturation: 1.08, vignette: 0.34 },
  accent: ["#f0b45a", "#57c79a"],
});

const TABLE_GLOW = /* glsl */ `
  uniform float uWake, uPulse; uniform vec3 uPulseAt, uPulseColor;
  vec3 tableGlow(vec4 g, vec3 p, vec3 a) {
    float chase = pow(1.0 - fract(g.y * 2.0 - uTime * 0.16), 6.0);
    float r = length(p.xz - uPulseAt.xz), front = uPulse * 13.0;
    float wave = exp(-0.81 * (r - front) * (r - front)) * (1.0 - uPulse) + 0.35 * exp(-max(front - r, 0.0) * 0.5) * step(r, front) * (1.0 - uPulse);
    vec3 warm = vec3(1.0, 0.52, 0.13);
    vec3 c = warm * g.x * (0.05 + uWake * (1.1 + 2.6 * chase));
    c += uPulseColor * wave * step(uPulse, 0.999) * (g.x * 2.6 + g.z * 0.55);
    return c;
  }`;

async function load(ctx: StageContext, sound: Sound) {
  const world = new World("ziggurat", mood(), ctx, sound, { burst: 420, glows: 24 }), { uniforms: u, group } = world;
  const { renderer, quality: q } = ctx;
  const rest = () => new Promise<void>((done) => setTimeout(done));

  const detail = world.keep(bakeStone(renderer, 512, { pits: 0.22, cracks: 0.2, grain: 0.36 }));
  const gobo = world.keep(bakeGobo(renderer, 512));
  u.uDetail.value = detail.texture;
  u.uGobo.value = gobo.texture;
  u.uGoboAmount.value = 0.85;
  const env: Texture = world.keep(bakeEnvironment(renderer, SKY)).texture;
  await rest();
  const baked = world.keep(bakeTable(renderer, q.tier, SIZE, CARVE, PAINT));
  await rest();

  const glow = { uWake: { value: 0 }, uPulse: { value: 1 }, uPulseAt: { value: new Vector3() }, uPulseColor: { value: new Color() } };
  const moss = new Color(0.085, 0.125, 0.022);
  const stone = world.keep(surface(u, { env, moss, scale: 0.42, relief: 1.0, envIntensity: 0.55 }));
  const table = world.keep(surface(u, { env, moss, scale: 0.42, relief: 1.0, envIntensity: 0.62, table: baked.maps, uniforms: glow, glow: TABLE_GLOW }));
  world.mesh(tableGeometry(), table);
  const fine = world.keep(surface(u, { env, moss, scale: 0.95, relief: 0.6, envIntensity: 0.8 }));
  const built = ruins();
  world.mesh(built.near, stone);
  world.mesh(built.wood, stone, { cast: false });
  const distant = world.keep(surface(u, { env, moss: new Color(0.095, 0.13, 0.03), scale: 0.13, relief: 1.5, envIntensity: 0.4 }));
  world.mesh(built.far, distant, { cast: false, receive: false });
  await rest();

  const leaf = foliage(u, { env, sway: 0.13, rate: 0.9 }), far = foliage(u, { env, sway: 0.10, rate: 0.7, roughness: 0.8, envIntensity: 0.25 });
  for (const f of [leaf, far]) { world.keep(f.material); world.keep(f.depth); }
  const kinds = plants(), spots = planting();
  scatter(world, kinds.broad, leaf, spots.broad);
  scatter(world, kinds.banana, leaf, spots.banana);
  scatter(world, kinds.fern, leaf, spots.fern);
  scatter(world, kinds.grass, leaf, spots.grass, false);
  scatter(world, kinds.crown, far, spots.trees.filter((s) => s.at[2] > -41), false).receiveShadow = false;
  scatter(world, kinds.tuft, far, spots.trees.filter((s) => s.at[2] <= -41), false).receiveShadow = false;
  scatter(world, kinds.canopy, far, spots.canopies, false).receiveShadow = false;
  world.mesh(vines(vineList()), far.material, { cast: false, receive: false });
  await rest();

  dome(world, SKY);
  const water = world.keep(new Water(u, env, { deep: new Color(0.012, 0.062, 0.050), shallow: new Color(0.065, 0.19, 0.115) }));
  const side = channel(9.15, 11.05, -7.0, 8.5, WATER, [0, 1], { x0: true, x1: true }), back = channel(-14, 11.05, -8.4, -7.0, WATER, [1, 0], { z0: true, z1: true });
  world.mesh(mergeGeometries([side, back]), water.material, { cast: false });
  side.dispose();
  back.dispose();
  // The fall, its veil and the mist at its foot.
  const curtain = new PlaneGeometry(6.2, 21, 1, 1).translate(27, 3.2, -40.5), second = new PlaneGeometry(2.4, 14, 1, 1).translate(22.6, -0.5, -37.6);
  cascade(world, mergeGeometries([curtain, second]), new Color(0.72, 0.66, 0.52));
  curtain.dispose();
  second.dispose();

  const n = (count: number) => Math.max(4, Math.round(count * q.particles));
  const drifts = [
    new Drift(u, { kind: "smoke", count: n(14), center: [26, -4, -37], size: [22, 8, 6], velocity: [0.2, 0.25, 0], scale: [2.6, 5], colors: [new Color(1.0, 0.78, 0.48)], alpha: 0.34, seed: 3, tumble: 0.1 }),
    new Drift(u, { kind: "smoke", count: n(20), center: [0, -4.2, -28], size: [80, 5, 20], velocity: [0.35, 0, 0], scale: [5, 10], colors: [new Color(0.95, 0.66, 0.34)], alpha: 0.16, seed: 4, tumble: 0.05 }),
    new Drift(u, { kind: "glow", count: n(110), center: [0, 3.2, -1.5], size: [27, 7.5, 18], velocity: [0.12, 0.05, 0.05], scale: [0.018, 0.045], colors: [new Color(2.2, 1.5, 0.6), new Color(1.6, 1.35, 0.7)], alpha: 0.75, twinkle: 0.8, wander: 0.5, seed: 5 }),
    new Drift(u, { kind: "petal", count: n(34), center: [0, 4.5, -2], size: [28, 12, 18], velocity: [0.25, -0.42, 0.15], scale: [0.07, 0.12], colors: [new Color(0.95, 0.20, 0.12), new Color(1.0, 0.45, 0.22), new Color(1.0, 0.72, 0.40)], wander: 0.6, tumble: 1.6, seed: 6 }),
    new Drift(u, { kind: "bird", count: n(9), center: [2, 15, -44], size: [70, 9, 16], velocity: [1.5, 0.05, 0], scale: [0.55, 0.9], colors: [new Color(0.16, 0.10, 0.07)], wander: 1.2, tumble: 0, seed: 8 }),
  ];
  for (const d of drifts) { world.keep(d); group.add(d.mesh); }
  const key = world.mood.key.position.clone().normalize();
  const rays = shafts(world, key, [
    { at: [-7, -1.4, -9], width: 1.5, length: 19, strength: 0.10 }, { at: [-2.5, -1.4, -10.5], width: 2.2, length: 21, strength: 0.09 }, { at: [3.5, -1.4, -9.5], width: 1.2, length: 21, strength: 0.10 },
    { at: [8.5, -1.4, -11], width: 2, length: 21, strength: 0.08 }, { at: [-6.5, 0, 0.5], width: 1.1, length: 13, strength: 0.055 }, { at: [6.6, 0, -2.5], width: 1.4, length: 14, strength: 0.05 },
    { at: [-4, -6, -26], width: 4, length: 34, strength: 0.13 }, { at: [12, -6, -30], width: 5, length: 36, strength: 0.12 },
  ], new Color(1.0, 0.68, 0.32));

  // One light follows moments on the table, the other belongs to the guardian.
  const spark = world.light(new PointLight(0xffa040, 0, 13, 1.7)), jade = world.light(new PointLight(0x46ff9e, 0, 9, 1.8));
  spark.position.set(0, 2.2, 0);
  jade.position.set(-9.9, 1.3, -4.7);
  let pulseTime = 1, pulseSpeed = 0.8, heat = 0;
  const shared: Shared = {
    stone: fine, env, water, light: jade, table: glow,
    pulse(at, color, strength = 1) {
      glow.uPulseAt.value.copy(at);
      glow.uPulseColor.value.copy(color).multiplyScalar(strength);
      pulseTime = 0;
      pulseSpeed = 0.85;
      heat = strength;
      spark.position.set(at.x, 1.9, at.z);
      spark.color.copy(color).multiplyScalar(1 / Math.max(color.r, color.g, color.b));
    },
  };
  const rune = runes(world, shared), guardian = idol(world, shared), bloom = flower(world, shared, leaf), sunGong = gong(world, shared), pot = urn(world, shared), lily = lilies(world, shared, leaf);
  rune.onSecret((s) => guardian.wake(s));

  world.each((dt) => {
    pulseTime = Math.min(1, pulseTime + dt * pulseSpeed);
    glow.uPulse.value = pulseTime;
    heat = Math.max(0, heat - dt * 1.3);
    spark.intensity = heat * heat * 26 + glow.uWake.value * 9;
    if (glow.uWake.value > 0 && heat <= 0) spark.position.set(0, 2.2, 0);
    jade.intensity = (jade.userData.idol ?? 0) * 9;
    rays.amount.value = 0.85 + 0.25 * Math.sin(world.t * 0.23) + world.surge * 0.8 + glow.uWake.value * 0.6;
  });

  // Parrots burst from the canopy and cross the clearing.
  const scatterBirds = (count: number) => {
    const from = new Vector3(-11.5, 1.5, -6.6);
    world.burst.emit("bird", from, { count, from: 1.6, dir: new Vector3(1, 0.16, 0.30), spread: 0.26, speed: [5, 8.5], size: [0.30, 0.44], life: [3, 4.2], drag: 0.05, gravity: -0.4, color: [new Color(0.95, 0.16, 0.08), new Color(0.08, 0.42, 0.85), new Color(0.98, 0.72, 0.10), new Color(0.12, 0.6, 0.25)] });
    world.burst.emit("leaf", from, { count: 14, from: 1.4, speed: [0.5, 2], size: [0.08, 0.14], life: [2, 3.6], color: new Color(0.16, 0.30, 0.05) });
  };
  const rain = (count: number, colors: Color[]) => world.burst.emit("petal", new Vector3(-4, 4.5, -4), { count, from: 7, dir: new Vector3(1, -0.1, 0.35), spread: 0.4, speed: [1.5, 4], size: [0.07, 0.13], life: [2.5, 4.5], color: colors, floor: 0.02, gravity: 0.9 });
  const warm = new Color(1.0, 1.0, 1.0), shade = new Color(0.72, 0.80, 0.92), coral = [new Color(0.95, 0.2, 0.12), new Color(1, 0.5, 0.24)];
  let mine = true;
  const settle = () => world.sun.copy(mine ? warm : shade);
  world.on((e) => {
    switch (e.type) {
      case "turn":
        mine = e.mine;
        settle();
        shared.pulse(new Vector3(0, 0, e.mine ? 6 : -6), e.mine ? GOLD : new Color(0.2, 0.8, 0.65), 0.4);
        rune.flicker();
        world.gust = Math.max(world.gust, 0.25);
        break;
      case "cast":
        shared.pulse(new Vector3(0, 0, e.mine ? 2 : -2), e.colors.length ? MANA[e.colors[0]] : GOLD, 0.45);
        world.surge = Math.max(world.surge, 0.25);
        break;
      case "enter":
        shared.pulse(e.at, e.colors.length ? MANA[e.colors[0]] : GOLD, e.signature ? 1.5 : 0.6);
        if (e.signature) {
          world.gust = Math.max(world.gust, 1.3);
          world.surge = 1;
          scatterBirds(16);
          rain(40, coral);
          guardian.startle();
          sunGong.strike(0.6);
          pot.rattle();
        } else if (e.colors.includes("G")) bloom.flutter();
        break;
      case "attack":
        world.gust = Math.max(world.gust, 0.3 + e.count * 0.12);
        break;
      case "impact":
        world.gust = Math.max(world.gust, Math.min(1, e.power * 0.13));
        if (e.power >= 4) { scatterBirds(7); pot.rattle(); rain(12, coral); }
        if (e.power >= 6) sunGong.strike(0.35);
        break;
      case "death":
        world.burst.emit("leaf", e.at.clone().setY(0.2), { count: 10, dir: new Vector3(0, 1, 0), spread: 0.8, speed: [0.6, 1.8], size: [0.06, 0.11], life: [1.4, 2.6], color: [new Color(0.34, 0.20, 0.05), new Color(0.22, 0.14, 0.05)], floor: 0.02 });
        break;
      case "life":
        if (e.delta < 0 && e.mine) { world.sun.setRGB(1.05, 0.62, 0.45); world.after(1.6, settle); }
        else if (e.delta > 0) { world.surge = Math.max(world.surge, 0.5); world.sun.setRGB(1.18, 1.1, 0.95); world.after(1.4, settle); }
        break;
      case "sweep":
        world.gust = 2.2;
        world.surge = 1;
        scatterBirds(22);
        rain(90, coral);
        guardian.startle();
        lily.splash(10, -0.6, 1.2);
        world.sun.setRGB(0.5, 0.48, 0.5);
        world.after(1.4, settle);
        shared.pulse(e.at, new Color(1, 0.5, 0.16), 1.6);
        break;
      case "gameover":
        if (e.won) { glow.uWake.value = 1; world.after(16, () => world.tween(3, (k) => { glow.uWake.value = Math.min(glow.uWake.value, 1 - k); })); world.sun.setRGB(1.25, 1.15, 0.95); rain(110, [new Color(1.5, 0.9, 0.25), ...coral]); scatterBirds(18); guardian.wake(12); }
        else { world.sun.setRGB(0.42, 0.45, 0.58); world.gust = 1; }
        break;
    }
  });
  return world;
}

export const info: BattlefieldInfo = {
  id: "ziggurat",
  name: "The Drowsing Sun",
  tagline: "Golden haze, wet leaves and a temple that never quite fell asleep.",
  load,
};
