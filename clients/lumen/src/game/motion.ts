// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Euler, MathUtils, Quaternion, Vector3 } from "three";
import type { CardObject, Updatable } from "../contracts";

export type Ease = (t: number) => number;
export const ease = {
  linear: (t: number) => t,
  out: (t: number) => 1 - (1 - t) ** 3,
  in: (t: number) => t ** 3,
  inOut: (t: number) => (t < 0.5 ? 4 * t ** 3 : 1 - (-2 * t + 2) ** 3 / 2),
  back: (t: number) => 1 + 2.4 * (t - 1) ** 3 + 1.4 * (t - 1) ** 2,
} satisfies Record<string, Ease>;

export interface Pose {
  position: Vector3;
  rotation: Quaternion;
  scale: number;
}
export const pose = (x: number, y: number, z: number, scale = 1, rotation = FLAT): Pose =>
  ({ position: new Vector3(x, y, z), rotation: rotation.clone(), scale });
const turn = (x: number, y: number, z: number) => new Quaternion().setFromEuler(new Euler(x, y, z, "YXZ"));
/** Face up on the table, top away from the local player, spun by `spin` radians. */
export const flat = (spin = 0) => turn(-Math.PI / 2, spin, 0);
export const FLAT = flat();
/** Face down on the table. */
export const HIDDEN = turn(Math.PI / 2, 0, Math.PI);

/** Runs timed callbacks on the stage clock. */
export class Timeline implements Updatable {
  /** 0.6 .. 1.6. Scales every scripted move. */
  speed = 1;
  private readonly running = new Set<{ age: number; length: number; step(t: number): void; done(): void }>();
  private stopped = false;

  run(seconds: number, step: (t: number) => void = () => {}): Promise<void> {
    if (this.stopped) return Promise.resolve();
    return new Promise((done) => {
      this.running.add({ age: 0, length: Math.max(seconds, 1e-4), step, done });
      step(0);
    });
  }
  wait(seconds: number) {
    return this.run(seconds);
  }
  update(dt: number) {
    for (const item of [...this.running]) {
      item.age += dt * this.speed;
      const t = Math.min(1, item.age / item.length);
      item.step(t);
      if (t < 1) continue;
      this.running.delete(item);
      item.done();
    }
  }
  /** Ends everything at once, for example when the match is left. */
  dispose() {
    this.stopped = true;
    for (const item of this.running) item.done();
    this.running.clear();
  }
}

/** A card with somewhere to be. It springs home unless a scripted move holds it. */
export class Actor {
  readonly home = pose(0, 0, 0);
  /** Higher follows its home faster. */
  stiffness = 11;
  private held = 0;
  shadows = true;

  constructor(readonly card: CardObject, private readonly timeline: Timeline) {}

  get position() {
    return this.card.group.position;
  }
  get scripted() {
    return this.held > 0;
  }
  setHome(p: Pose, jump = false) {
    this.home.position.copy(p.position);
    this.home.rotation.copy(p.rotation);
    this.home.scale = p.scale;
    if (jump) this.snap();
  }
  snap() {
    this.apply(this.home);
  }
  private apply(p: Pose) {
    this.card.group.position.copy(p.position);
    this.card.group.quaternion.copy(p.rotation);
    this.card.group.scale.setScalar(p.scale);
  }
  castShadows(on: boolean) {
    if (this.shadows === on) return;
    this.shadows = on;
    this.card.group.traverse((o) => {
      o.castShadow = on;
    });
  }
  current(): Pose {
    const g = this.card.group;
    return { position: g.position.clone(), rotation: g.quaternion.clone(), scale: g.scale.x };
  }

  /** Scripted move. `lift` raises the middle of the path. */
  async move(to: Pose | (() => Pose), seconds: number, curve: Ease = ease.inOut, lift = 0) {
    const from = this.current();
    const g = this.card.group;
    this.held++;
    await this.timeline.run(seconds, (t) => {
      const end = typeof to === "function" ? to() : to;
      const k = curve(t);
      g.position.lerpVectors(from.position, end.position, k);
      g.position.y += Math.sin(Math.min(1, Math.max(0, k)) * Math.PI) * lift;
      g.quaternion.slerpQuaternions(from.rotation, end.rotation, MathUtils.clamp(k, 0, 1));
      g.scale.setScalar(MathUtils.lerp(from.scale, end.scale, k));
    });
    this.held--;
  }
  /** Keeps the spring away while something else drives the card. */
  async hold<T>(work: Promise<T>): Promise<T> {
    this.held++;
    try {
      return await work;
    } finally {
      this.held--;
    }
  }
  update(dt: number) {
    if (this.held) return;
    const g = this.card.group;
    const k = 1 - Math.exp(-this.stiffness * dt);
    g.position.lerp(this.home.position, k);
    g.quaternion.slerp(this.home.rotation, k);
    g.scale.setScalar(MathUtils.lerp(g.scale.x, this.home.scale, k));
  }
}
