// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Group, type Color, type Vector3 } from "three";
import type { ArrowHandle, ArrowStyle, BurstKind, CardObject, ManaColor, Sound, StageContext, Vfx } from "../contracts";
import { Arrow } from "./arrows";
import { Kit } from "./kit";
import { Numbers, type Tone } from "./numbers";
import { arrive, banish, destroy } from "./passage";
import { signature } from "./signatures";
import { sweep, victory } from "./spectacle";
import { bolt, burst, impact, mana } from "./strikes";
import { hdr } from "./util";

/** All effects of the table. The caller adds it to the stage clock with `ctx.add`. */
class LumenVfx implements Vfx {
  private kit: Kit;
  private numbers: Numbers;
  private arrows = new Set<Arrow>();
  private overlay = new Group();

  constructor(private ctx: StageContext, sound: Sound) {
    this.kit = new Kit(ctx, sound);
    this.overlay.name = "vfx-overlay";
    ctx.scene.add(this.overlay);
    this.numbers = new Numbers(this.overlay, this.kit.uniforms, this.kit.rand);
  }
  burst(kind: BurstKind, at: Vector3, options?: { count?: number; power?: number; color?: Color; direction?: Vector3 }) {
    burst(this.kit, kind, at, options);
  }
  shockwave(at: Vector3, o: { radius?: number; color?: Color; duration?: number } = {}) {
    this.kit.shock(at, o.radius ?? 2.5, o.color ?? hdr(0xffe2b0, 1.2), o.duration ?? 0.6);
  }
  bolt(from: Vector3, to: Vector3, options?: { colors?: ManaColor[]; power?: number }) {
    return bolt(this.kit, from, to, options);
  }
  impact(at: Vector3, direction: Vector3, power: number) {
    impact(this.kit, at, direction, power);
  }
  number(at: Vector3, text: string, tone: Tone) {
    this.numbers.show(at, text, tone);
  }
  arrow(style: ArrowStyle): ArrowHandle {
    const arrow = new Arrow(this.overlay, this.kit.uniforms, style, () => this.ctx.reducedMotion, (a) => this.arrows.delete(a));
    this.arrows.add(arrow);
    return arrow;
  }
  arrive(card: CardObject, at: Vector3, colors: ManaColor[], big: boolean) {
    return arrive(this.kit, card, at, colors, big);
  }
  signature(id: string, card: CardObject, at: Vector3, mine: boolean) {
    return signature(this.kit, id, card, at, mine);
  }
  sweep(id: string | undefined, at: Vector3) {
    return sweep(this.kit, id, at);
  }
  destroy(card: CardObject, colors: ManaColor[]) {
    return destroy(this.kit, card, colors);
  }
  banish(card: CardObject) {
    return banish(this.kit, card);
  }
  mana(from: Vector3, to: Vector3, color: ManaColor | "C") {
    mana(this.kit, from, to, color);
  }
  victory(won: boolean | null) {
    victory(this.kit, won);
  }
  update(dt: number) {
    this.kit.update(dt);
    this.numbers.update(dt, this.ctx.reducedMotion);
    // Handles are clocked here; callers only set and release them.
    for (const a of [...this.arrows]) a.update(dt);
  }
  dispose() {
    for (const a of [...this.arrows]) a.dispose();
    this.numbers.dispose();
    this.kit.dispose();
    this.overlay.removeFromParent();
  }
}

export function createVfx(ctx: StageContext, sound: Sound): Vfx {
  return new LumenVfx(ctx, sound);
}
