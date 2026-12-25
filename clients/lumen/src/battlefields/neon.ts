// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  AdditiveBlending, CatmullRomCurve3, Color, CubeCamera, DoubleSide, Group, HalfFloatType, LinearFilter, LinearMipmapLinearFilter,
  Mesh, PlaneGeometry, PMREMGenerator, PointLight, Scene, ShaderMaterial, Vector3, WebGLCubeRenderTarget,
} from "three";
import type { Battlefield, BattlefieldInfo, Mood, StageContext, StageEvent, Sound } from "../contracts";
import { AMBER, buildCity, buildRain, CYAN, glyphAtlas, PINK, RED, Signs, VIOLET, type CityUniforms, type Sign } from "./neon/city";
import { buildFloor, buildFrame, CH, inside, LEDGE, OUTLINE, type Lamp } from "./neon/deck";
import { Bin, damp, halos, manaColor, NOISE, paintMaterial, Particles, Physics, powers, rng, Sculpt, Timeline, V, type Halo } from "./neon/kit";
import { drone, fan, koi, lanterns, NEAR_SIGNS, robot, signs, tank, vent, type Yard } from "./neon/props";

const mood = (): Mood => ({
  background: new Color(0x0a1022),
  fog: { color: new Color(0x1a1030), near: 45, far: 170 },
  key: { color: new Color(0xbfd6ff), intensity: 2.5, position: new Vector3(-6, 15, 3) },
  fill: { sky: new Color(0x6f8fd0), ground: new Color(0x5a2050), intensity: 0.95 },
  rim: { color: new Color(0xff4fa0), intensity: 1.7, position: new Vector3(9, 5, -11) },
  exposure: 1.06,
  bloom: { strength: 0.42, radius: 0.55, threshold: 1 },
  grade: { lift: new Color(0.004, 0.003, 0.011), gain: new Color(1, 0.99, 1.04), saturation: 1.1, vignette: 0.34 },
  accent: [CYAN, PINK],
});

async function load(ctx: StageContext, sound: Sound): Promise<Battlefield> {
  const { renderer, quality } = ctx, bin = new Bin(), group = new Group();
  group.name = "neon";
  const power = powers(), level = [...power.value];
  const uniforms: CityUniforms = {
    uTime: { value: 0 }, uSurge: { value: 0 }, uWarm: { value: 0 }, uDark: { value: 0 }, uPower: power, uRush: { value: 0 },
  };
  const low = quality.tier === "low";

  /* Backdrop, and one bake of it for every reflection. */
  const city = buildCity(uniforms, low ? 0.4 : quality.tier === "medium" ? 0.7 : 1);
  const atlas = glyphAtlas(bin);
  const world = new Group();
  const board = new Signs([...NEAR_SIGNS, ...city.signs], atlas, uniforms);
  world.add(city.sky, city.streets, city.mesh, city.traffic);
  const target = bin.keep(new WebGLCubeRenderTarget(512, { type: HalfFloatType, generateMipmaps: true, minFilter: LinearMipmapLinearFilter, magFilter: LinearFilter }));
  const studio = new Scene(), r = rng(17);
  studio.add(world);
  // Billboards that only the water can see: they hang above the frame, where wet metal mirrors them.
  const overhead: Sign[] = [];
  for (let i = 0; i < 26; i++) {
    const a = r.range(-1.15, 1.15), d = r.range(16, 27), h = r.range(10, 40), s = r.range(1.6, 4.2);
    overhead.push({
      at: V(Math.sin(a) * d, h, -Math.cos(a) * d), size: [s, s * r.pick([1, 2, 3, 4])], yaw: -a, pitch: Math.atan2(h, d) * 0.8,
      color: r.pick([PINK, CYAN, PINK, CYAN, AMBER, VIOLET]), style: r() < 0.5 ? 1 : 0, rows: 3, seed: Math.floor(r() * 999), gain: r.range(1.6, 3),
    });
  }
  const mirage = new Signs(overhead, atlas, uniforms);
  const skySigns = new Signs(city.signs, atlas, uniforms);
  studio.add(mirage, skySigns);
  const eye = new CubeCamera(0.5, 400, target);
  eye.position.set(0, 0.6, -1);
  eye.update(renderer, studio);
  const pmrem = new PMREMGenerator(renderer), env = bin.keep(pmrem.fromCubemap(target.texture));
  pmrem.dispose();
  for (const m of [mirage, skySigns]) { m.geometry.dispose(); m.material.dispose(); }
  studio.clear();
  group.add(world, board);

  /* Table, machines and light. */
  const paint = bin.keep(paintMaterial(power, 0.35, env.texture, 1.5));
  const glow: Halo[] = [], lamps: Lamp[] = [], solid = new Sculpt();
  const particles = new Particles(Math.round(1500 * Math.max(0.35, quality.particles)));
  const ledge = (x: number, z: number) => Math.abs(x) > LEDGE.x0 && Math.abs(x) < LEDGE.x1 && z > LEDGE.z0 && z < LEDGE.z1;
  const physics = new Physics(
    (x, z) => (inside(OUTLINE, x, z) ? 0 : ledge(x, z) ? LEDGE.y : -Infinity),
    (b) => {
      // Loose things stay on the machine bay, off the play area.
      if (b.at.y < 0 && Math.abs(b.at.x) < 9.3 && b.at.y > LEDGE.y - 0.2) { b.at.x = 9.3 * Math.sign(b.at.x); b.v.x *= -0.5; }
      if (b.at.y < LEDGE.y + 0.4 && b.at.y > LEDGE.y - 0.1 && Math.abs(b.at.x) > 10.3 && Math.abs(b.at.x) < 10.6) { b.at.x = 10.3 * Math.sign(b.at.x); b.v.x *= -0.5; }
    },
  );
  const timeline = new Timeline();
  let floor: ReturnType<typeof buildFloor> | undefined;
  const pulse = (x: number, z: number, c: Color, s: number) => floor?.pulse(x, z, c, s);
  const yard: Yard = { ctx, sound, group, paint, particles, physics, timeline, power, level, uniforms, halos: glow, lamps, solid, pulse };
  buildFrame(solid, glow);

  /* Secret: the three signs agree on one picture and a fish made of light swims by. */
  const fishFade = { value: 0 }, fish = koi(uniforms, CYAN, fishFade), track = [
    V(13.5, -3.5, 4), V(11.4, -0.4, 0.5), V(11.3, 0.7, -4), V(8.4, 0.5, -6.5), V(4, 0.3, -6.6), V(0, 0.45, -6.8), V(-4, 0.3, -6.6),
    V(-8.4, 0.6, -6.5), V(-11.3, 0.6, -4), V(-11.4, -0.4, 0.5), V(-14, -4, 4),
  ];
  fish.visible = false;
  fish.scale.setScalar(1.15);
  const path = new CatmullRomCurve3(track);
  const swim = () => {
    sound.sfx("signature.rise", { gain: 0.6, pitch: 1.3 });
    fish.visible = true;
    const next = V();
    let trail = 0;
    timeline.play(9, (k) => {
      fishFade.value = 1.5 * Math.min(1, k * 8, (1 - k) * 8);
      path.getPointAt(k, fish.position);
      path.getPointAt(Math.min(1, k + 0.012), next);
      const d = next.sub(fish.position);
      if (d.lengthSq() > 1e-6) fish.rotation.set(0, Math.atan2(-d.z, d.x), Math.atan2(d.y, Math.hypot(d.x, d.z)), "YXZ");
      const beat = Math.floor(k * 110);
      if (beat !== trail) {
        trail = beat;
        particles.emit({ at: fish.position.clone(), velocity: V(0, 0.2, 0), spread: 0.5, color: new Color(CYAN).multiplyScalar(2.4), life: 1.4, size: 0.12, gravity: -0.3, style: "glow" }, 3);
        if (beat % 11 === 0) pulse(fish.position.x * 0.85, fish.position.z, new Color(CYAN), 0.5);
      }
    }, 0, () => { fish.visible = false; });
  };
  group.add(fish);
  const giant = koi(uniforms, "#35b8ff", { value: 0.85 });
  giant.scale.setScalar(8);
  group.add(giant);

  const parts = [signs(yard, board, swim), robot(yard), drone(yard), vent(yard), fan(yard), tank(yard), lanterns(yard)];
  // Unseen giants whose light lies long across the puddles, and the lightning.
  lamps.push(
    { at: V(-9.5, 15, -15), color: new Color(PINK).multiplyScalar(1.0), radius: 1.5, channel: 15 },
    { at: V(8.5, 19, -17), color: new Color(CYAN).multiplyScalar(0.9), radius: 1.7, channel: 16 },
    { at: V(3, 22, -18), color: new Color("#a8c8ff"), radius: 6, channel: 17 },
  );
  level[17] = power.value[17] = 0;
  floor = buildFloor(renderer, bin, uniforms, target.texture, lamps, !low);
  const hull = solid.mesh(paint);
  const light = halos(glow, power);
  group.add(floor.mesh, hull, light, particles);
  if (!ctx.reducedMotion) group.add(buildRain(uniforms, Math.round(900 * quality.particles)));
  const left = new PointLight(PINK, 0, 9, 1.8), right = new PointLight(CYAN, 0, 9, 1.8);
  left.position.set(-9.4, 2.2, -5.6);
  right.position.set(9.4, 2.2, -5.6);
  group.add(left, right);

  const strike = { value: new Vector3(0, 0, 0) };
  const bolt = new Mesh(new PlaneGeometry(1, 1, 2, 60), new ShaderMaterial({
    uniforms: { uBolt: strike }, transparent: true, depthWrite: false, side: DoubleSide, blending: AdditiveBlending,
    vertexShader: `uniform vec3 uBolt; varying float vX; ${NOISE}
      void main() { vX = position.x * 2.0; float y = position.y + 0.5;
        float j = (vnoise(vec2(y * 9.0, uBolt.y)) - 0.5) * 9.0 + (vnoise(vec2(y * 40.0, uBolt.y + 5.0)) - 0.5) * 2.2;
        gl_Position = projectionMatrix * modelViewMatrix * vec4(j * (1.0 - y * 0.3) + position.x * 1.5, y * 70.0 - 28.0, 0.0, 1.0); }`,
    fragmentShader: "uniform vec3 uBolt; varying float vX; void main(){ float x = abs(vX); gl_FragColor = vec4(vec3(0.6, 0.75, 1.0) * (exp(-x * x * 160.0) * 7.0 + exp(-x * 6.0) * 0.6) * uBolt.x, 1.0); }",
  }));
  bolt.frustumCulled = false;
  bolt.visible = false;
  group.add(bolt);
  const lightning = (force: number) => {
    if (ctx.reducedMotion) force *= 0.2;
    strike.value.y = r() * 100;
    bolt.position.set(r.range(-22, 22), 0, -48);
    bolt.visible = true;
    const flicker = [1, 0.15, 0.8, 0.4, 0.2, 0];
    flicker.forEach((f, i) => timeline.after(i * 0.05, () => { strike.value.x = f * force; bolt.visible = f > 0; power.value[17] = f * force * 2.2; uniforms.uSurge.value = Math.max(uniforms.uSurge.value, f * force * 0.8); }));
    ctx.flash(0.35 * force, new Color(0.6, 0.75, 1));
  };

  /* The city answers the match. */
  let dark = 0, tide = 0, tideGoal = 0, warm = 0, rush = 1, rushKick = 0, over: "won" | "lost" | null = null, storm = 14;
  const blackout = (span: number) => {
    // Lights die outward, then come back block by block.
    if (ctx.reducedMotion) span *= 0.6;
    dark = 1;
    for (let c = 1; c < 17; c++) { power.value[c] = 0.02; level[c] = 0.02; }
    for (let c = 1; c < 17; c++) timeline.after(span + (c % 7) * 0.09, () => { level[c] = 1; power.value[c] = 2.6; });
    timeline.after(span, () => { dark = 0; sound.sfx("prop.neon", { gain: 0.5, pitch: 0.7 }); });
  };
  const surge = (amount: number) => {
    uniforms.uSurge.value = Math.max(uniforms.uSurge.value, amount);
    for (let c = 1; c < 17; c++) power.value[c] = Math.max(power.value[c], 1 + amount * 1.8);
  };
  const sparksAlong = (n: number, c: Color) => {
    for (let i = 0; i < n; i++) {
      const p = OUTLINE[Math.floor(r() * OUTLINE.length)];
      particles.emit({ at: V(p.x * 1.02, 0.15, p.y * 1.02), velocity: V(-Math.sign(p.x) * 0.4, 3.4, 0), spread: 2.2, color: c, life: 0.9, size: 0.045, gravity: 10, floor: 0.02 }, 10);
    }
  };
  function react(e: StageEvent) {
    switch (e.type) {
      case "turn":
        tideGoal = e.mine ? 1 : -1;
        pulse(0, e.mine ? 7 : -7, new Color(e.mine ? CYAN : PINK), 0.9);
        rushKick += 3;
        break;
      case "cast":
        pulse(0, e.mine ? 2 : -2, manaColor(e.colors), 0.7);
        uniforms.uSurge.value = Math.max(uniforms.uSurge.value, 0.25);
        break;
      case "enter": {
        const c = manaColor(e.colors);
        pulse(e.at.x, e.at.z, c, e.signature ? 1.8 : 0.7);
        if (e.signature) { surge(1); rushKick += 30; lightning(1); sparksAlong(7, c.clone().multiplyScalar(5)); }
        break;
      }
      case "attack":
        rushKick += 8;
        pulse(0, 0, new Color(e.mine ? CYAN : PINK), 0.5 + Math.min(0.8, e.count * 0.15));
        break;
      case "impact":
        pulse(e.at.x, e.at.z, new Color("#ffd0a0"), Math.min(1.6, 0.3 + e.power * 0.16));
        if (e.power >= 5) { surge(0.6); sparksAlong(4, new Color(AMBER).multiplyScalar(5)); lightning(0.6); }
        break;
      case "death":
        pulse(e.at.x, e.at.z, new Color(VIOLET), 0.6);
        power.value[1 + Math.floor(r() * 3)] = 0.1;
        break;
      case "life":
        warm = Math.max(-1, Math.min(1, warm + (e.delta < 0 && e.mine ? 1 : e.delta > 0 && e.mine ? -0.4 : 0)));
        pulse(e.at.x, e.at.z, new Color(e.delta < 0 ? RED : "#7dffb0"), Math.min(1.5, 0.5 + Math.abs(e.delta) * 0.12));
        if (e.delta <= -5) for (const c of [1, 2, 3]) power.value[c] = 0.05;
        break;
      case "sweep":
        pulse(e.at.x, e.at.z, new Color("#e8f2ff"), 2.4);
        lightning(1.2);
        timeline.after(0.16, () => blackout(1.1));
        break;
      case "gameover":
        over = e.won ? "won" : "lost";
        if (e.won) { surge(1.2); swim(); tideGoal = 1; }
        else { blackout(1.6); warm = 1; }
        break;
    }
  }

  let last = 0;
  const field: Battlefield = {
    id: "neon", group, mood: mood(), props: parts.flatMap((p) => p.props), react,
    update(dt, t) {
      uniforms.uTime.value = t;
      rushKick = damp(rushKick, 0, 1.4, dt);
      rush = damp(rush, 1 + rushKick, 3, dt);
      uniforms.uRush.value += dt * rush;
      uniforms.uSurge.value = damp(uniforms.uSurge.value, over === "won" ? 0.35 : 0, 1.7, dt);
      uniforms.uDark.value = damp(uniforms.uDark.value, dark ? 0.94 : 0.04, dark ? 9 : 1.6, dt);
      warm = damp(warm, over === "lost" ? 0.8 : 0, 0.25, dt);
      uniforms.uWarm.value = damp(uniforms.uWarm.value, Math.max(0, warm), 2, dt);
      tide = damp(tide, tideGoal, 1.6, dt);
      timeline.update(t);
      for (let c = 0; c < power.value.length; c++) power.value[c] = damp(power.value[c], level[c], c === 17 ? 30 : 3.2, dt);
      // Mains hum: now and then one tube stutters.
      if (Math.floor(t * 1.7) !== last) {
        last = Math.floor(t * 1.7);
        if (!ctx.reducedMotion && r() < 0.2 && !dark) power.value[r.pick([CH.signL, CH.signB, CH.signR])] = 0.35;
      }
      if (t > storm && !ctx.reducedMotion) { storm = t + r.range(22, 40); lightning(0.35); }
      physics.update(dt);
      for (const p of parts) p.update(dt, t);
      const f = floor!;
      f.uniforms.uTurn.value = tide;
      f.uniforms.uLine.value = dark ? damp(f.uniforms.uLine.value, 0.05, 12, dt) : damp(f.uniforms.uLine.value, 0.8 + uniforms.uSurge.value * 0.9, 4, dt);
      f.lamps(power.value);
      left.intensity = 15 * power.value[CH.signL] * (1 - 0.25 * tide);
      right.intensity = 13 * power.value[CH.signR] * (1 + 0.25 * tide);
      const g = t * 0.045 + 0.9;
      giant.position.set(Math.cos(g) * 40, 9 + Math.sin(t * 0.2) * 1.5, -66 + Math.sin(g) * 22);
      giant.rotation.set(0, -g - Math.PI / 2, 0);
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
  id: "neon",
  name: "Rain-slick Rooftops",
  tagline: "Forty floors up, the storm runs on borrowed current.",
  load,
};
