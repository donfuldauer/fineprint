// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { MathUtils, Raycaster, Vector2, Vector3 } from "three";
import { BATTLEFIELDS } from "../battlefields/index";
import { COMPANIONS } from "../companions/index";
import type { Battlefield, BattlefieldId, Companion, CompanionId, Prop, Sound, StageEvent } from "../contracts";
import { TABLE_POSE, type Stage } from "../stage/stage";
import type { Pose } from "../stage/rig";
import { isTall } from "./layout";

type Side = "mine" | "theirs";
const SPOT = {
  menu: { at: new Vector3(-3.0, 0, 5.6), yaw: -0.2 },
  mine: { at: new Vector3(-8.05, 0, 3.5), yaw: 0.55 },
  theirs: { at: new Vector3(8.4, 0, -4.6), yaw: -0.35 },
};

/** Table view for any window shape. Narrow windows step back and widen, tall ones also give up the margins. */
export function tablePose(aspect: number, hand: boolean): Pose {
  const tall = isTall(aspect), k = Math.sqrt(Math.max(1, (tall ? 0.94 : 1.72) / aspect));
  const reach = TABLE_POSE.position.clone().sub(TABLE_POSE.target).multiplyScalar(k);
  const target = TABLE_POSE.target.clone();
  // A tall window has room to spare below, where the hand is.
  target.z += (k - 1) * 1.6 + (tall ? (hand ? 0.9 : -1.5) : 0);
  return {
    position: target.clone().add(reach), target,
    fov: MathUtils.radToDeg(2 * Math.atan(Math.tan(MathUtils.degToRad(TABLE_POSE.fov / 2)) * k)),
  };
}
export const menuPose = (aspect: number): Pose => {
  const k = Math.max(1, 1.3 / aspect);
  return { position: new Vector3(-6.4, 4.3, 12.2).multiplyScalar(Math.sqrt(k)), target: new Vector3(aspect < 1 ? 0 : -1.6, 1.5, -1.5), fov: 40 };
};

/** The place and the two animals of a match. Swaps them without blocking play. */
export class World {
  battlefield: Battlefield | null = null;
  private readonly companions = new Map<Side, Companion>();
  private wanted: BattlefieldId | null = null;
  private readonly invited = new Map<Side, CompanionId | null>();
  private readonly ray = new Raycaster();
  private lounging = true;

  constructor(private readonly stage: Stage, private readonly sound: Sound) {}

  async enter(id: BattlefieldId) {
    if (this.wanted === id) return;
    this.wanted = id;
    const info = BATTLEFIELDS.find((b) => b.id === id)!;
    const next = await info.load(this.stage, this.sound);
    // The visitor may have moved on while this one was built.
    if (this.wanted !== id) return next.dispose();
    const old = this.battlefield;
    this.battlefield = next;
    this.stage.scene.add(next.group);
    this.stage.add(next);
    this.stage.setMood(next.mood);
    this.stage.flash(0.25);
    if (old) {
      old.group.removeFromParent();
      this.stage.remove(old);
      old.dispose();
    }
    const [a, b] = next.mood.accent;
    document.documentElement.style.setProperty("--lx-accent", a);
    document.documentElement.style.setProperty("--lx-accent-2", b);
  }
  async invite(side: Side, id: CompanionId | null) {
    if (this.invited.get(side) === id) return;
    this.invited.set(side, id);
    const next = id ? await COMPANIONS.find((c) => c.id === id)!.load(this.stage, this.sound) : null;
    if (this.invited.get(side) !== id) return next?.dispose();
    const old = this.companions.get(side);
    if (old) {
      old.group.removeFromParent();
      this.stage.remove(old);
      old.dispose();
      this.companions.delete(side);
    }
    if (!next) return;
    this.stage.scene.add(next.group);
    this.stage.add(next);
    this.companions.set(side, next);
    this.seat(this.lounging);
    next.emote("hello");
  }
  /** In the menu my companion sits in front of the camera, in a match at its corner. */
  seat(lounging: boolean) {
    this.lounging = lounging;
    for (const [side, c] of this.companions) {
      const { at, yaw } = SPOT[side === "mine" && lounging ? "menu" : side];
      c.group.position.copy(at);
      c.group.rotation.y = yaw;
    }
  }
  companion(side: Side) {
    return this.companions.get(side);
  }
  look(at: Vector3 | null) {
    for (const c of this.companions.values()) c.lookAt(at);
  }
  react(event: StageEvent) {
    this.battlefield?.react(event);
    // Each animal knows from its place whose side it is on.
    for (const c of this.companions.values()) c.react(event);
  }

  /** What a click on the scenery would touch. */
  at(x: number, y: number): { label: string; poke(): void } | null {
    this.ray.setFromCamera(new Vector2(x, y), this.stage.rig.camera);
    let best: { label: string; poke(): void } | null = null, near = Infinity;
    for (const c of this.companions.values()) {
      const [h] = this.ray.intersectObject(c.group, true);
      if (h && h.distance < near) {
        near = h.distance;
        best = { label: COMPANIONS.find((i) => i.id === c.id)!.name, poke: () => c.poke() };
      }
    }
    for (const p of this.battlefield?.props ?? ([] as Prop[])) {
      const [h] = this.ray.intersectObject(p.object, true);
      if (h && h.distance < near) {
        near = h.distance;
        best = { label: p.label, poke: () => p.poke(h.point) };
      }
    }
    return best;
  }
}
