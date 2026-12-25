// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { MathUtils, PerspectiveCamera, Vector3 } from "three";

export interface Pose {
  position: Vector3;
  target: Vector3;
  fov: number;
}

const wave = (t: number, seed: number) =>
  Math.sin(t * 1.7 + seed * 12.9) * 0.5 + Math.sin(t * 3.1 + seed * 4.7) * 0.3 + Math.sin(t * 7.3 + seed) * 0.2;

/** Owns the camera: base pose, eased moves, pointer sway, idle breathing and shake. */
export class CameraRig {
  readonly camera = new PerspectiveCamera(36, 16 / 9, 0.1, 400);
  private from: Pose;
  private to: Pose;
  private now: Pose;
  private progress = 1;
  private duration = 1;
  private trauma = 0;
  private swayX = 0;
  private swayY = 0;
  private pointerX = 0;
  private pointerY = 0;
  /** 0 disables sway and breathing. */
  drift = 1;
  still = false;

  constructor(pose: Pose) {
    this.from = this.copy(pose);
    this.to = this.copy(pose);
    this.now = this.copy(pose);
    this.update(0, 0);
  }

  private copy(p: Pose): Pose {
    return { position: p.position.clone(), target: p.target.clone(), fov: p.fov };
  }

  move(pose: Pose, seconds: number) {
    this.from = this.copy(this.now);
    this.to = this.copy(pose);
    this.duration = Math.max(seconds, 0.001);
    this.progress = seconds > 0 && !this.still ? 0 : 1;
  }

  pointer(x: number, y: number) {
    this.pointerX = x;
    this.pointerY = y;
  }

  shake(amount: number) {
    if (!this.still) this.trauma = Math.min(1, this.trauma + amount);
  }

  update(dt: number, t: number) {
    this.progress = Math.min(1, this.progress + dt / this.duration);
    const k = this.progress < 0.5 ? 4 * this.progress ** 3 : 1 - (-2 * this.progress + 2) ** 3 / 2;
    this.now.position.lerpVectors(this.from.position, this.to.position, k);
    this.now.target.lerpVectors(this.from.target, this.to.target, k);
    this.now.fov = MathUtils.lerp(this.from.fov, this.to.fov, k);
    const amount = this.still ? 0 : this.drift;
    this.swayX = MathUtils.damp(this.swayX, this.pointerX * amount, 3, dt);
    this.swayY = MathUtils.damp(this.swayY, this.pointerY * amount, 3, dt);
    const { camera } = this;
    camera.position.copy(this.now.position);
    camera.position.x += this.swayX * 0.35 + Math.sin(t * 0.21) * 0.05 * amount;
    camera.position.y += this.swayY * 0.18 + Math.sin(t * 0.17 + 1) * 0.05 * amount;
    camera.lookAt(this.now.target);
    this.trauma = Math.max(0, this.trauma - dt * 1.5);
    const s = this.trauma ** 2;
    if (s > 0) {
      camera.position.x += wave(t * 9, 1) * s * 0.28;
      camera.position.y += wave(t * 9, 2) * s * 0.22;
      camera.rotateZ(wave(t * 8, 3) * s * 0.028);
    }
    if (camera.fov !== this.now.fov) {
      camera.fov = this.now.fov;
      camera.updateProjectionMatrix();
    }
    camera.updateMatrixWorld();
  }
}
