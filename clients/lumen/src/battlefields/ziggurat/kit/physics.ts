// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Quaternion, Vector3, type Object3D } from "three";

/** A hanging thing: two damped angles with a little cross-coupling. */
export class Pendulum {
  x = 0; z = 0; vx = 0; vz = 0;
  constructor(public stiffness = 14, public damping = 0.7, public limit = 1) {}
  kick(x: number, z: number) { this.vx += x; this.vz += z; }
  step(dt: number, windX = 0, windZ = 0) {
    const n = Math.max(1, Math.ceil(dt / 0.012)), h = dt / n;
    for (let i = 0; i < n; i++) {
      this.vx += (-this.stiffness * Math.sin(this.x) - this.damping * this.vx + windX) * h;
      this.vz += (-this.stiffness * Math.sin(this.z) - this.damping * this.vz + windZ) * h;
      this.x += this.vx * h;
      this.z += this.vz * h;
      if (Math.abs(this.x) > this.limit) { this.x = Math.sign(this.x) * this.limit; this.vx *= -0.4; }
      if (Math.abs(this.z) > this.limit) { this.z = Math.sign(this.z) * this.limit; this.vz *= -0.4; }
    }
  }
}

/** Critically soft spring for squash, tilt and glow. */
export class Spring {
  v = 0;
  constructor(public x = 0, public target = 0, public stiffness = 160, public damping = 12) {}
  step(dt: number) {
    const n = Math.max(1, Math.ceil(dt / 0.01)), h = dt / n;
    for (let i = 0; i < n; i++) {
      this.v += ((this.target - this.x) * this.stiffness - this.v * this.damping) * h;
      this.x += this.v * h;
    }
    return this.x;
  }
}

const axis = new Vector3(), dq = new Quaternion();

/** A tumbling piece: gravity, spin, bounce and friction against a height field. */
export class Body {
  v = new Vector3();
  w = new Vector3();
  asleep = true;
  bounces = 0;
  constructor(public object: Object3D, public radius: number, public restitution = 0.42) {}
  launch(v: Vector3, w: Vector3) {
    this.v.copy(v);
    this.w.copy(w);
    this.asleep = false;
    this.bounces = 0;
  }
  /** Returns the impact speed when it hits the ground this step, else 0. */
  step(dt: number, floor: (x: number, z: number) => number): number {
    if (this.asleep) return 0;
    const { position: p, quaternion: q } = this.object;
    this.v.y -= 11 * dt;
    p.addScaledVector(this.v, dt);
    const speed = this.w.length();
    if (speed > 1e-4) q.premultiply(dq.setFromAxisAngle(axis.copy(this.w).divideScalar(speed), speed * dt)).normalize();
    const ground = floor(p.x, p.z) + this.radius;
    if (p.y >= ground) return 0;
    p.y = ground;
    const hit = Math.max(0, -this.v.y);
    this.v.y = hit > 0.35 ? hit * this.restitution : 0;
    this.v.x *= hit > 0.35 ? 0.72 : Math.exp(-7 * dt);
    this.v.z *= hit > 0.35 ? 0.72 : Math.exp(-7 * dt);
    // Rolling couples spin to travel, so pieces settle instead of sliding.
    this.w.x += (this.v.z / this.radius - this.w.x) * 0.35;
    this.w.z += (-this.v.x / this.radius - this.w.z) * 0.35;
    this.w.multiplyScalar(hit > 0.35 ? 0.8 : Math.exp(-6 * dt));
    this.bounces++;
    if (hit < 0.35 && this.v.lengthSq() < 0.004) this.asleep = true;
    return hit;
  }
}
