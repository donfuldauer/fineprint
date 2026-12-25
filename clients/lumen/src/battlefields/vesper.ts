// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Color, DoubleSide, type Matrix4, PlaneGeometry, PointLight, ShaderMaterial, Vector3, type InstancedMesh, type Texture } from "three";
import type { BattlefieldInfo, ManaColor, Mood, Sound, StageContext } from "../contracts";
import { bake, bakeEnvironment, bakeStone, GLSL_NOISE } from "./ziggurat/kit/bake";
import { foliage, surface } from "./ziggurat/kit/material";
import { Drift } from "./ziggurat/kit/particles";
import { dome, scatter, shafts } from "./ziggurat/kit/scene";
import { bakeTable } from "./ziggurat/kit/table";
import { World } from "./ziggurat/kit/world";
import { bell, candles, gargoyle, lanterns, raven, rosebush, type Shared } from "./vesper/props";
import { court, deadTrees, ivy, planting, plants, SKY, WINDOW_LIGHT } from "./vesper/scenery";
import { CARVE, PAINT, SIZE, tableGeometry } from "./vesper/table";

const MANA: Record<ManaColor, Color> = {
  W: new Color(1.0, 0.82, 0.55), U: new Color(0.25, 0.55, 1.0), B: new Color(0.62, 0.22, 0.95), R: new Color(1.0, 0.22, 0.10), G: new Color(0.30, 0.85, 0.40),
};
const ROSE = new Color(1.0, 0.16, 0.22);

const mood = (): Mood => ({
  background: new Color(0.075, 0.045, 0.10),
  fog: { color: new Color(0.088, 0.052, 0.112), near: 30, far: 135 },
  key: { color: new Color(0.58, 0.74, 1.0), intensity: 3.5, position: new Vector3(8.5, 13, -10) },
  fill: { sky: new Color(0.30, 0.36, 0.62), ground: new Color(0.24, 0.13, 0.15), intensity: 0.85 },
  rim: { color: new Color(1.0, 0.42, 0.34), intensity: 0.5, position: new Vector3(-9, 5, 8) },
  exposure: 1.12,
  bloom: { strength: 0.55, radius: 0.72, threshold: 1 },
  grade: { lift: new Color(0.006, 0.004, 0.012), gain: new Color(1.0, 0.98, 1.05), saturation: 1.1, vignette: 0.4 },
  accent: ["#e0566b", "#b9a2e8"],
});

const TABLE_GLOW = /* glsl */ `
  uniform float uVigil, uPulse; uniform vec3 uPulseAt, uPulseColor;
  vec3 tableGlow(vec4 g, vec3 p, vec3 a) {
    float r = length(p.xz - uPulseAt.xz), front = uPulse * 13.0;
    float wave = (exp(-0.81 * (r - front) * (r - front)) + 0.35 * exp(-max(front - r, 0.0) * 0.5) * step(r, front)) * (1.0 - uPulse) * step(uPulse, 0.999);
    float breathe = 0.5 + 0.5 * sin(uTime * 0.9 + length(p.xz) * 1.2);
    vec3 jewel = g.y < 0.3 ? vec3(1.0, 0.07, 0.10) : (g.y < 0.7 ? vec3(0.42, 0.14, 1.0) : vec3(0.35, 0.55, 1.0));
    // Glass holds a coal of light. In the vigil it burns cold.
    vec3 c = jewel * g.x * (0.007 + 0.007 * breathe);
    c += mix(jewel, vec3(0.03, 0.32, 1.0), 0.75) * g.x * uVigil * (0.16 + 0.55 * pow(g.x, 3.0)) * (0.55 + 0.45 * breathe);
    c += uPulseColor * wave * (g.x * 2.2 + 0.05);
    // The great window throws faint color across the far flags.
    vec2 q = p.xz - vec2(-1.0, -4.6); float d = length(q * vec2(0.42, 0.95)); float s = atan(q.y * 0.95, q.x * 0.42);
    float petals = smoothstep(0.25, 0.6, abs(cos(s * 6.0))) * smoothstep(1.9, 1.5, d) * smoothstep(0.35, 0.5, d);
    c += a * mix(vec3(1.0, 0.16, 0.12), vec3(0.45, 0.2, 1.0), step(0.0, cos(s * 3.0))) * petals * 0.38;
    return c;
  }`;

/** Tracery and jewel glass of the great window. */
function roseWindow(world: World, place: Matrix4) {
  const surge = { value: 0 }, m = world.keep(new ShaderMaterial({
    fog: false, side: DoubleSide, transparent: true, uniforms: { uTime: world.uniforms.uTime, uSurge: surge },
    vertexShader: "varying vec2 vP; void main() { vP = uv * 2.0 - 1.0; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }",
    fragmentShader: /* glsl */ `varying vec2 vP; uniform float uTime, uSurge; ${GLSL_NOISE}
      float ring(float r, float at, float w) { return smoothstep(w, w * 0.6, abs(r - at)); }
      void main() {
        float r = length(vP), a = atan(vP.x, vP.y); if (r > 1.0) discard;
        float t = 6.28318 / 12.0, b = mod(a + t * 0.5, t) - t * 0.5, i = mod(floor((a + t * 0.5) / t), 12.0);
        vec2 l = r * vec2(sin(b), cos(b));
        float half_ = 0.135 * smoothstep(0.22, 0.62, l.y); float petal = max(abs(l.x) - half_ * sqrt(max(0.0, 1.0 - pow(max(l.y - 0.62, 0.0) / 0.16, 2.0))), l.y - 0.78);
        float b2 = mod(a, t) - t * 0.5; float eye = length(r * vec2(sin(b2), cos(b2)) - vec2(0.0, 0.83)) - 0.095;
        float lead = max(max(ring(r, 0.96, 0.05), ring(r, 0.235, 0.028)), max(smoothstep(0.022, 0.008, abs(petal)) * step(0.22, r), smoothstep(0.020, 0.008, abs(eye))));
        float sp = abs(mod(a, 6.28318 / 8.0) - 6.28318 / 16.0) * r; if (r < 0.235) lead = max(lead, smoothstep(0.012, 0.004, sp));
        lead = max(lead, smoothstep(0.010, 0.004, abs(l.x)) * step(petal, 0.0) * step(0.24, r));
        lead = max(lead, smoothstep(0.012, 0.005, abs(fract(r * 9.0) - 0.5) / 9.0) * step(petal, 0.0) * step(0.3, r));
        vec3 ruby = vec3(1.0, 0.07, 0.07), gold = vec3(1.0, 0.52, 0.12), violet = vec3(0.42, 0.14, 0.95), blue = vec3(0.12, 0.30, 1.0);
        float n = hash1(floor(vec2(i * 7.0 + sign(l.x) * 2.0, r * 9.0 + 0.5)) + 9.0);
        vec3 c = petal < 0.0 ? mix(mod(i, 2.0) > 0.5 ? ruby : violet, gold, step(0.72, n)) : (eye < 0.0 ? gold : mix(blue, violet, 0.35));
        if (r < 0.235) c = mix(gold, ruby, step(0.5, fract(a / 6.28318 * 4.0)));
        float inner = 0.62 + 0.55 * fbm(vP * 5.0 + vec2(uTime * 0.05, 0.0), 3) + 0.35 * (1.0 - r);
        c *= inner * (0.75 + 0.55 * n) * (0.92 + 0.07 * sin(uTime * 1.7) + uSurge * 1.8);
        c = mix(c, vec3(0.030, 0.024, 0.036), lead);
        gl_FragColor = vec4(c, 1.0);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }`,
  }));
  world.mesh(new PlaneGeometry(7.9, 7.9).translate(0, 12.4, -39.5).applyMatrix4(place), m, { cast: false, receive: false });
  return surge;
}

async function load(ctx: StageContext, sound: Sound) {
  const world = new World("vesper", mood(), ctx, sound, { burst: 420, glows: 48 }), { uniforms: u, group } = world;
  const { renderer, quality: q } = ctx;
  const rest = () => new Promise<void>((done) => setTimeout(done));

  const detail = world.keep(bakeStone(renderer, 512, { pits: 0.10, cracks: 0.22, grain: 0.34 }));
  u.uDetail.value = detail.texture;
  const panes = world.keep(bake(renderer, { width: 832, height: 640, fragment: WINDOW_LIGHT }));
  u.uGobo.value = panes.texture;
  u.uGoboKind.value = 1;
  u.uGoboAmount.value = 0.9;
  const moon = { value: 1 };
  // Reflections include the candles on both sides, so wet stone and iron pick them up.
  const env: Texture = world.keep(bakeEnvironment(renderer, SKY.replace("return mix(c, vec3(0.030", `
    for (int i = 0; i < 6; i++) { float k = float(i); vec3 l = normalize(vec3(i < 3 ? -1.0 : 1.0, 0.16 + 0.10 * mod(k, 3.0), -0.55 + 0.42 * mod(k, 3.0))); c += vec3(5.0, 2.0, 0.55) * pow(max(dot(d, l), 0.0), 420.0); }
    c += vec3(2.4, 0.5, 0.35) * pow(max(dot(d, normalize(vec3(0.0, 0.34, -1.0))), 0.0), 160.0);
    return mix(c, vec3(0.030`), { uMoon: { value: 1.5 } })).texture;
  await rest();
  const baked = world.keep(bakeTable(renderer, q.tier, SIZE, CARVE, PAINT));
  await rest();

  const glow = { uVigil: { value: 0 }, uPulse: { value: 1 }, uPulseAt: { value: new Vector3() }, uPulseColor: { value: new Color() } };
  const moss = new Color(0.040, 0.055, 0.028);
  const stone = world.keep(surface(u, { env, moss, scale: 0.42, relief: 0.95, envIntensity: 0.8, wet: 0.55 }));
  const fine = world.keep(surface(u, { env, moss, scale: 0.95, relief: 0.6, envIntensity: 1.0, wet: 0 }));
  const table = world.keep(surface(u, { env, moss, scale: 0.42, relief: 0.95, envIntensity: 1.15, wet: 0.35, table: baked.maps, uniforms: glow, glow: TABLE_GLOW }));
  const distant = world.keep(surface(u, { env, moss, scale: 0.13, relief: 1.3, envIntensity: 0.4 }));
  world.mesh(tableGeometry(), table);
  const built = court();
  world.mesh(built.near, stone);
  world.mesh(built.far, distant, { cast: false, receive: false });
  world.mesh(built.glass, distant, { cast: false, receive: false });
  world.mesh(deadTrees(), stone, { cast: false, receive: false });
  const window_ = roseWindow(world, built.place);
  await rest();

  const leaf = foliage(u, { env, sway: 0.07, rate: 0.7, through: new Color(0.7, 0.8, 0.9), roughness: 0.42, envIntensity: 0.9 });
  world.keep(leaf.material);
  world.keep(leaf.depth);
  const kinds = plants(), spots = planting();
  scatter(world, kinds.hedge, leaf, spots.hedge);
  scatter(world, kinds.dark, leaf, spots.dark, false).receiveShadow = false;
  scatter(world, kinds.grass, leaf, spots.grass, false);
  scatter(world, kinds.fern, leaf, spots.fern, false);
  const roses: InstancedMesh = scatter(world, kinds.rose, leaf, spots.roses, false);
  world.mesh(ivy([
    { at: [-16.9, -1.5, -8], yaw: Math.PI / 2, height: 5.6, width: 5, count: 170 }, { at: [16.9, -1.5, -7], yaw: -Math.PI / 2, height: 5.4, width: 5, count: 150 },
    { at: [-8.4, -1.5, -11.95], yaw: 0, height: 5.5, width: 2.6, count: 150 }, { at: [13.6, -1.5, -11.95], yaw: 0, height: 5.3, width: 3.4, count: 170 }, { at: [4.6, -1.5, -11.65], yaw: 0, height: 6.6, width: 1.3, count: 90 },
  ]), leaf.material, { cast: false }).customDepthMaterial = leaf.depth;
  dome(world, SKY, { uMoon: moon });
  await rest();

  const n = (count: number) => Math.max(4, Math.round(count * q.particles)), fog: [number, number] = [40, 130], haze = new Color(0.088, 0.052, 0.112);
  const drifts = [
    new Drift(u, { kind: "smoke", count: n(18), center: [0, -0.9, -10.5], size: [34, 1.8, 6], velocity: [0.22, 0, 0], scale: [1.6, 3.2], colors: [new Color(0.34, 0.27, 0.46)], alpha: 0.13, seed: 3, tumble: 0.05 }),
    new Drift(u, { kind: "smoke", count: n(22), center: [0, -0.6, -26], size: [70, 5, 18], velocity: [0.3, 0, 0], scale: [4, 8.5], colors: [new Color(0.36, 0.22, 0.38)], alpha: 0.12, seed: 4, tumble: 0.05 }),
    new Drift(u, { kind: "smoke", count: n(10), center: [-12.2, -0.7, -1], size: [4, 1.4, 15], velocity: [0.05, 0, 0.18], scale: [0.9, 1.7], colors: [new Color(0.30, 0.26, 0.44)], alpha: 0.075, seed: 14, tumble: 0.05 }),
    new Drift(u, { kind: "smoke", count: n(10), center: [12.2, -0.7, -1], size: [4, 1.4, 15], velocity: [0.05, 0, 0.15], scale: [0.9, 1.7], colors: [new Color(0.30, 0.26, 0.44)], alpha: 0.075, seed: 15, tumble: 0.05 }),
    new Drift(u, { kind: "petal", count: n(40), center: [0, 4.6, -2], size: [28, 12, 18], velocity: [-0.16, -0.36, 0.12], scale: [0.055, 0.10], colors: [new Color(0.50, 0.022, 0.055), new Color(0.27, 0.24, 0.28), new Color(0.36, 0.05, 0.08)], wander: 0.7, tumble: 1.3, seed: 6 }),
    new Drift(u, { kind: "glow", count: n(46), center: [0, 1.7, -1.5], size: [25, 4.6, 16], velocity: [0.05, 0.10, 0.02], scale: [0.014, 0.034], colors: [new Color(2.6, 1.0, 0.3), new Color(0.7, 0.75, 1.5)], alpha: 0.7, twinkle: 0.9, wander: 0.6, seed: 5 }),
    new Drift(u, { kind: "bat", count: n(16), center: [3, 15.5, -34], size: [46, 13, 10], velocity: [-1.1, 0.08, 0], scale: [0.5, 1.0], colors: [new Color(0.020, 0.014, 0.030)], wander: 2.2, tumble: 0, seed: 8, fog }, haze),
  ];
  for (const d of drifts) { world.keep(d); group.add(d.mesh); }
  const key = world.mood.key.position.clone().normalize();
  const rays = shafts(world, key, [
    { at: [3.5, -1.3, -8.5], width: 1.6, length: 17, strength: 0.075 }, { at: [-2.5, -1.3, -9], width: 1.6, length: 18, strength: 0.075 }, { at: [8.6, -1.3, -9.5], width: 1.6, length: 17, strength: 0.07 }, { at: [-7.5, 0, -2], width: 1.3, length: 14, strength: 0.040 }, { at: [1, 0, 0.5], width: 1.4, length: 14, strength: 0.030 },
  ], new Color(0.42, 0.48, 0.95));

  // Two real lights, so cards near the edge are touched by candlelight as well.
  const left = world.light(new PointLight(0xff8030, 0, 10, 1.7)), right = world.light(new PointLight(0xff8030, 0, 10, 1.7));
  left.position.set(-9.1, 1.5, -1.1);
  right.position.set(9.1, 1.5, -0.6);
  let pulseTime = 1, heat = 0;
  const heatColor = new Color();
  world.lamp(7, new Vector3(0, 1.8, 0), 9);
  const shared: Shared = {
    stone: fine, env, left, right, uVigil: glow.uVigil,
    pulse(at, color, strength = 1) {
      glow.uPulseAt.value.copy(at);
      glow.uPulseColor.value.copy(color).multiplyScalar(strength);
      pulseTime = 0;
      heat = strength;
      heatColor.copy(color);
      world.lamp(7, new Vector3(at.x, 1.8, at.z), 9);
    },
    bats(count, from) {
      world.burst.emit("bat", from, { count, from: 1.3, dir: new Vector3(from.x > 2 ? -1 : 0.35, 0.10, 0.5), spread: 0.5, speed: [2.6, 6], size: [0.24, 0.42], life: [2.4, 3.8], drag: 0.05, gravity: -0.35, floor: 0.3, color: new Color(0.010, 0.006, 0.016), fadeIn: 0.25 });
      world.sfx("companion.chirp", from, { pitch: 1.8, gain: 0.25 });
    },
  };
  const flames = candles(world, shared), lamps = lanterns(world, shared), passing = bell(world, shared), beast = gargoyle(world, shared), bird = raven(world, shared, leaf), bush = rosebush(world, leaf, roses.geometry);

  let moonTo = 1, bolt = 0;
  world.each((dt) => {
    pulseTime = Math.min(1, pulseTime + dt * 0.8);
    glow.uPulse.value = pulseTime;
    heat = Math.max(0, heat - dt * 1.2);
    world.lampColor(7, heatColor, heat * heat * 7);
    moon.value += (moonTo + glow.uVigil.value * 0.45 - moon.value) * Math.min(1, dt * 1.6);
    bolt = Math.max(0, bolt - dt * 2.4);
    // Lightning lifts the direct light for a blink, twice.
    if (bolt > 0) { const k = (bolt > 0.75 || (bolt < 0.55 && bolt > 0.3) ? 1 : 0.25) * bolt; u.uSun.value.r += k * 2.2; u.uSun.value.g += k * 2.2; u.uSun.value.b += k * 2.8; }
    window_.value = world.surge + glow.uVigil.value * 0.4 + bolt * 0.5;
    rays.amount.value = 0.9 + 0.2 * Math.sin(world.t * 0.21) + bolt * 1.5 + glow.uVigil.value * 0.8;
  });
  const thunder = (gain = 1) => {
    if (!ctx.reducedMotion) bolt = 1;
    world.sfx("sweep", new Vector3(3, 0, -9), { pitch: 0.5, gain: 0.5 * gain, delay: 0.25 });
  };
  const petals = (count: number, colors = [new Color(0.62, 0.02, 0.06), new Color(0.30, 0.26, 0.28), new Color(0.42, 0.012, 0.05)]) => world.burst.emit("petal", new Vector3(3, 4.5, -4), { count, from: 7, dir: new Vector3(-1, -0.1, 0.35), spread: 0.4, speed: [1.5, 4], size: [0.055, 0.11], life: [2.5, 4.6], color: colors, floor: 0.02, gravity: 0.8 });

  const mineLight = new Color(1, 1, 1), theirLight = new Color(0.72, 0.66, 0.92);
  let mine = true;
  const settle = () => { world.sun.copy(mine ? mineLight : theirLight); moonTo = mine ? 1 : 0.78; };
  world.on((e) => {
    switch (e.type) {
      case "turn":
        mine = e.mine;
        settle();
        shared.pulse(new Vector3(0, 0, e.mine ? 6 : -6), e.mine ? new Color(1, 0.55, 0.3) : new Color(0.5, 0.25, 0.9), 0.4);
        if (e.mine) flames.flare();
        else world.gust = Math.max(world.gust, 0.45);
        break;
      case "cast":
        shared.pulse(new Vector3(0, 0, e.mine ? 2 : -2), e.colors.length ? MANA[e.colors[0]] : ROSE, 0.45);
        world.surge = Math.max(world.surge, 0.3);
        break;
      case "enter":
        shared.pulse(e.at, e.colors.length ? MANA[e.colors[0]] : ROSE, e.signature ? 1.5 : 0.55);
        if (e.signature) {
          world.gust = Math.max(world.gust, 1.3);
          world.surge = 1;
          thunder();
          passing.toll(1);
          lamps.swing(4);
          shared.bats(18, new Vector3(-8, 0.6, -7.8));
          petals(46);
          beast.startle();
          bird.fly();
        }
        break;
      case "attack":
        world.gust = Math.max(world.gust, 0.25 + e.count * 0.1);
        lamps.swing(1.2);
        break;
      case "impact":
        world.gust = Math.max(world.gust, Math.min(0.9, e.power * 0.12));
        lamps.swing(Math.min(3.5, e.power * 0.6));
        if (e.power >= 4) { bird.fly(); shared.bats(6, new Vector3(6, 0.6, -7.8)); }
        if (e.power >= 6) thunder(0.7);
        break;
      case "death":
        world.burst.emit("petal", e.at.clone().setY(0.2), { count: 9, dir: new Vector3(0, 1, 0), spread: 0.8, speed: [0.6, 1.9], size: [0.05, 0.09], life: [1.6, 3], color: [new Color(0.24, 0.21, 0.25), new Color(0.40, 0.03, 0.06)], floor: 0.02 });
        world.surge = Math.max(world.surge, 0.2);
        break;
      case "life":
        if (e.delta < 0 && e.mine) { world.sun.setRGB(1.0, 0.42, 0.50); moonTo = 0.8; world.after(1.6, settle); if (e.delta <= -4) flames.blow(1); }
        else if (e.delta > 0) { flames.flare(); world.surge = Math.max(world.surge, 0.4); }
        break;
      case "sweep":
        world.gust = 2.2;
        world.surge = 1;
        thunder();
        passing.toll(1.5);
        lamps.swing(5);
        flames.blow(4);
        shared.bats(24, new Vector3(0, 0.6, -8));
        petals(90);
        bush.shed();
        bird.fly();
        shared.pulse(e.at, ROSE, 1.6);
        world.sun.setRGB(0.45, 0.42, 0.62);
        world.after(1.8, settle);
        break;
      case "gameover":
        if (e.won) { moonTo = 1.35; world.sun.setRGB(1.3, 1.25, 1.2); flames.flare(); passing.toll(1.5); petals(110, [new Color(0.75, 0.03, 0.08), new Color(0.9, 0.12, 0.16)]); shared.bats(12, new Vector3(0, 0.6, -8)); }
        else { moonTo = 0.5; world.sun.setRGB(0.38, 0.36, 0.55); world.gust = 1.2; flames.blow(4); passing.toll(0.8); }
        break;
    }
  });
  return world;
}

export const info: BattlefieldInfo = {
  id: "vesper",
  name: "Vesper Court",
  tagline: "Candle smoke, wet slate and a moon that leans in to listen.",
  load,
};
