// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  Color, Group, Mesh, MeshBasicMaterial, Object3D, SphereGeometry, Vector3, type BufferGeometry, type Material,
  type PointLight,
} from "three";
import type { Battlefield, BattlefieldId, Mood, Prop, SfxName, Sound, StageContext, StageEvent } from "../../../contracts";
import { worldUniforms } from "./material";
import { Burst, Glows } from "./particles";
import { clamp01 } from "./random";

type Tween = { t: number; d: number; fn: (k: number) => void; done?: () => void };

/** Shared bookkeeping of a battlefield: clock, weather, lamps, props, tweens and disposal. */
export class World implements Battlefield {
  readonly group = new Group();
  readonly props: Prop[] = [];
  readonly uniforms = worldUniforms();
  readonly burst: Burst;
  readonly glows: Glows;
  t = 0;
  /** Gust strength above the ordinary breeze. */
  gust = 0;
  /** Momentary light surge of the practicals. */
  surge = 0;
  /** Direct light eases to this. */
  readonly sun = new Color(1, 1, 1);
  private readonly shown = new Color(1, 1, 1);
  private readonly tweens: Tween[] = [];
  private readonly timers: { t: number; fn: () => void }[] = [];
  private readonly steps: ((dt: number, t: number) => void)[] = [];
  private readonly trash: { dispose(): void }[] = [];
  private readonly hitGeometry = new SphereGeometry(1, 12, 8);
  private readonly hitMaterial = new MeshBasicMaterial({ visible: false });
  private readonly reactions: ((e: StageEvent) => void)[] = [];

  constructor(readonly id: BattlefieldId, readonly mood: Mood, readonly ctx: StageContext, readonly sound: Sound, sizes: { burst: number; glows: number }) {
    this.group.name = "battlefield." + id;
    this.uniforms.uKeyDir.value.copy(mood.key.position).normalize();
    this.burst = this.keep(new Burst(Math.round(sizes.burst * Math.max(0.4, ctx.quality.particles)), this.uniforms));
    this.glows = this.keep(new Glows(this.uniforms, sizes.glows));
    this.group.add(this.burst.mesh, this.glows.mesh);
    this.keep(this.hitGeometry);
    this.keep(this.hitMaterial);
  }

  keep<T extends { dispose(): void }>(item: T): T { this.trash.push(item); return item; }
  mesh<G extends BufferGeometry, M extends Material>(geometry: G, material: M, o: { cast?: boolean; receive?: boolean; parent?: Object3D } = {}): Mesh<G, M> {
    const m = new Mesh(geometry, material);
    m.castShadow = o.cast ?? true;
    m.receiveShadow = o.receive ?? true;
    this.keep(geometry);
    (o.parent ?? this.group).add(m);
    return m;
  }
  each(fn: (dt: number, t: number) => void) { this.steps.push(fn); }
  on(fn: (e: StageEvent) => void) { this.reactions.push(fn); }
  after(seconds: number, fn: () => void) { this.timers.push({ t: this.t + seconds, fn }); }
  tween(seconds: number, fn: (k: number) => void, done?: () => void) { this.tweens.push({ t: 0, d: seconds, fn, done }); }

  /** Clickable volume around a prop. `follow` keeps it attached to a moving part. */
  prop(label: string, at: [number, number, number], size: number | [number, number, number], poke: (point: Vector3) => void, follow?: Object3D): Prop {
    const hit = new Mesh(this.hitGeometry, this.hitMaterial);
    hit.position.set(...at);
    if (typeof size === "number") hit.scale.setScalar(size);
    else hit.scale.set(...size);
    (follow ?? this.group).add(hit);
    const prop: Prop = { object: hit, label, poke };
    this.props.push(prop);
    return prop;
  }
  sfx(name: SfxName, at: Vector3, o: { gain?: number; pitch?: number; delay?: number } = {}) {
    this.sound.sfx(name, { ...o, pan: Math.max(-0.8, Math.min(0.8, at.x / 12)) });
  }

  lamp(i: number, at: Vector3, radius: number) { this.uniforms.uLampPos.value[i].set(at.x, at.y, at.z, radius); }
  lampColor(i: number, color: Color, level: number) { this.uniforms.uLampCol.value[i].copy(color).multiplyScalar(level); }
  light<L extends PointLight>(light: L): L { this.group.add(light); return this.keep(light); }

  react(event: StageEvent) { for (const fn of this.reactions) fn(event); }

  update(dt: number) {
    this.t += dt;
    const u = this.uniforms;
    this.gust = Math.max(0, this.gust - dt * (0.35 + this.gust * 0.5));
    this.surge = Math.max(0, this.surge - dt * (0.5 + this.surge));
    const calm = this.ctx.reducedMotion ? 0.4 : 1;
    const breeze = 0.75 + 0.35 * Math.sin(this.t * 0.37) + 0.2 * Math.sin(this.t * 0.91 + 2);
    u.uTime.value = this.t;
    u.uWind.value = (breeze + this.gust * 1.6) * calm;
    u.uDrift.value += dt * (1 + this.gust * 2.4) * calm;
    this.burst.wind.set(0.35 + this.gust * 5, this.gust * 0.6, 0.12 + this.gust * 1.4);
    this.shown.lerp(this.sun, 1 - Math.exp(-dt * 1.6));
    u.uSun.value.copy(this.shown);
    for (let i = this.timers.length - 1; i >= 0; i--) if (this.timers[i].t <= this.t) this.timers.splice(i, 1)[0].fn();
    for (let i = this.tweens.length - 1; i >= 0; i--) {
      const w = this.tweens[i];
      w.t += dt;
      const k = clamp01(w.t / w.d);
      w.fn(k);
      if (k >= 1) { this.tweens.splice(this.tweens.indexOf(w), 1); w.done?.(); }
    }
    for (const fn of this.steps) fn(dt, this.t);
    this.burst.update(dt);
    this.glows.update(this.t);
  }

  dispose() {
    this.group.removeFromParent();
    for (const item of this.trash) item.dispose();
    this.trash.length = 0;
  }
}
