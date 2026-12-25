// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Bone, Skeleton, Vector3 } from "three";
import type { V3 } from "./sculpt";

/** Named bones. Every bone rests with the axes of the character, so rotations are easy to read. */
export class Rig {
  readonly bones: Bone[] = [];
  readonly rest: Vector3[] = [];
  private names = new Map<string, number>();
  private world: V3[] = [];

  add(name: string, parent: string | null, at: V3): this {
    const bone = new Bone();
    bone.name = name;
    const up = parent === null ? undefined : this.index(parent);
    const base: V3 = up === undefined ? [0, 0, 0] : this.world[up];
    bone.position.set(at[0] - base[0], at[1] - base[1], at[2] - base[2]);
    if (up !== undefined) this.bones[up].add(bone);
    this.names.set(name, this.bones.length);
    this.bones.push(bone);
    this.rest.push(bone.position.clone());
    this.world.push(at);
    return this;
  }

  /** A chain name0, name1, ... through the points. */
  chain(name: string, parent: string, points: V3[]): this {
    points.forEach((p, i) => this.add(name + i, i ? name + (i - 1) : parent, p));
    return this;
  }

  index(name: string): number {
    const i = this.names.get(name);
    if (i === undefined) throw new Error("No bone " + name);
    return i;
  }

  get(name: string): Bone {
    return this.bones[this.index(name)];
  }

  at(name: string): V3 {
    return this.world[this.index(name)];
  }

  reset() {
    this.bones.forEach((b, i) => {
      b.position.copy(this.rest[i]);
      b.rotation.set(0, 0, 0);
      b.scale.set(1, 1, 1);
    });
  }

  skeleton(): Skeleton {
    this.bones[0].updateMatrixWorld(true);
    return new Skeleton(this.bones);
  }
}

/** A damped spring that follows a target and overshoots. */
export class Spring {
  v = 0;
  constructor(public x = 0, private stiffness = 160, private damping = 11) {}
  step(target: number, dt: number): number {
    const n = dt > 0.018 ? 3 : 1, h = dt / n;
    for (let i = 0; i < n; i++) {
      this.v += ((target - this.x) * this.stiffness - this.v * this.damping) * h;
      this.x += this.v * h;
    }
    return this.x;
  }
}

/** Springs down a chain: each one follows the one before it, later and softer. */
export class Whip {
  readonly links: Spring[];
  constructor(count: number, stiffness = 130, damping = 9) {
    this.links = Array.from({ length: count }, (_, i) => new Spring(0, stiffness * Math.pow(0.8, i), damping * Math.pow(0.92, i)));
  }
  step(target: number, dt: number) {
    let t = target;
    for (const l of this.links) t = l.step(t, dt);
  }
  get(i: number): number {
    return this.links[i].x;
  }
}
