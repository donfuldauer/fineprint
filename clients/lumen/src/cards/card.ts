// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  CanvasTexture, Color, Group, MathUtils, Mesh, MeshBasicMaterial, PlaneGeometry, Quaternion, SRGBColorSpace, Vector3, Vector4,
  type MeshStandardMaterial, type ShaderMaterial,
} from "three";
import type { CardFace, CardObject, CardStatus, Halo, SleeveId } from "../contracts";
import { cardUniforms, type Kit } from "./kit";
import { hues, MANA, METAL } from "./palette";
import { paintBadge } from "./tile";

const HALOS: Record<Exclude<Halo, "none" | "playable">, [string, number]> = {
  target: ["#1fd8ff", 1], selected: ["#ffb01f", 0.95], attacking: ["#ff3a1f", 1.35], blocking: ["#3a7bff", 1.4],
  source: ["#c78bff", 1.1], danger: ["#ff1f4a", 1.35],
};
const KIND: Record<Halo, number> = { none: 0, playable: 1, target: 2, selected: 3, attacking: 4, blocking: 5, source: 6, danger: 7 };
let patterns = false;
/** Cuts every halo into its own dash pattern, for players who cannot rely on hue. */
export function setHaloPatterns(on: boolean) { patterns = on; }

const badgeQuad = new PlaneGeometry(0.3, 0.3);
const badgeTextures = new Map<number, CanvasTexture>();
const v = new Vector3(), white = new Color(1, 1, 1);
let serial = 0;

const quiet: CardStatus = {
  tapped: false, summoningSick: false, damage: 0, counters: {}, keywords: [], halo: "none", badge: 0, faceDown: false, flipped: false, phasedOut: false,
};

export class Card implements CardObject {
  readonly group = new Group();
  readonly hit: Mesh;
  face: CardFace | null = null;
  private readonly inner = new Group();
  private readonly front: Mesh;
  private readonly back: Mesh;
  private readonly aura: Mesh;
  private badge?: Mesh;
  private readonly u;
  private readonly glow = {
    uHaloA: { value: new Vector4() }, uHaloB: { value: new Vector4() },
    uHover: { value: 0 }, uPattern: { value: 0 }, uHaloKind: { value: 0 }, uFade: { value: 1 },
  };
  private status: CardStatus = { ...quiet };
  private sleeve: SleeveId = "gilded";
  private style?: string;
  private mode: "card" | "tile" = "card";
  private morph = 0;
  private hover = 0;
  private pointer: { x: number; y: number } | null = null;
  private readonly s0 = new Vector4();
  private readonly s1 = new Vector4();
  private readonly s2 = new Vector4();
  private haloAlpha = 0;
  private flash = 0;
  private readonly keys: { art?: string; ink?: string; tile?: string } = {};
  private ticket = 0;
  private last = -1;
  private age = 0;
  private readonly phase: number;
  private gone = false;

  constructor(private readonly kit: Kit, private readonly leave: (c: Card) => void) {
    this.u = cardUniforms(kit);
    this.phase = (serial++ * 0.6180339) % 1;
    this.u.uSeed.value = this.phase;
    const all = { ...this.u, ...this.glow };
    this.front = new Mesh(kit.card, undefined);
    this.back = new Mesh(kit.card, kit.back(this.sleeve, this.u));
    this.aura = new Mesh(kit.quad, kit.aura(all));
    this.aura.position.z = -0.03;
    this.aura.frustumCulled = false;
    this.aura.renderOrder = -1;
    this.front.visible = false;
    for (const m of [this.front, this.back]) { m.castShadow = true; m.receiveShadow = true; }
    // Never drawn. The ray test ignores visibility.
    this.hit = new Mesh(kit.card, badgeless);
    this.hit.visible = false;
    this.hit.userData.card = this;
    this.inner.add(this.front, this.back, this.aura);
    this.group.add(this.inner, this.hit);
    this.setMode("card", true);
  }

  setFace(face: CardFace | null) {
    const { kit, u } = this, before = this.face;
    if (before && face && JSON.stringify(before) === JSON.stringify(face)) return;
    this.face = face;
    const ticket = ++this.ticket;
    if (!face) { this.release(); return; }
    if (this.style !== face.style) {
      (this.front.material as MeshStandardMaterial | undefined)?.dispose?.();
      this.front.material = kit.front(face.style, u);
      this.style = face.style;
    }
    const set = hues(face);
    u.uHues.value = Math.min(3, set.length);
    const table = set.length > 3 ? (["M"] as const) : set;
    if (set.length > 3) u.uHues.value = 1;
    u.uCol.value.forEach((c, i) => c.set(METAL[table[Math.min(i, table.length - 1)]]));
    u.uToken.value = face.token ? 1 : 0;
    u.uLand.value = face.types.includes("LAND") ? 1 : 0;
    u.uFoil.value = face.foil ? 1 : 0;
    const geometry = face.token ? kit.token : kit.card;
    this.front.geometry = this.back.geometry = this.hit.geometry = geometry;
    const glass = face.style === "glass";
    const show = ({ key, art }: { key: string; art: import("./art").Art }) => {
      if (ticket !== this.ticket || this.gone) { kit.giveArt(key); return; }
      if (this.keys.art) kit.giveArt(this.keys.art);
      this.keys.art = key;
      u.uArt.value = art.art;
      u.uDepth.value = art.depth;
      if (art.cells) u.uCells.value = art.cells;
    };
    if (before?.art !== face.art || before.style !== face.style || !this.keys.art || !face.art || this.keys.art.startsWith("~")) {
      const now = kit.artNow(face, glass);
      if (now) show(now); else void kit.art(face, glass).then(show);
    }
    this.print();
  }

  /** Queues whatever printed layer the current shape needs. */
  private print() {
    this.kit.later(this, () => {
      const { face, kit, u, keys } = this;
      if (!face || this.gone) return;
      if (this.mode === "card" || this.morph < 0.98) {
        const { key, texture } = kit.ink(face);
        if (keys.ink) kit.giveInk(keys.ink);
        keys.ink = key;
        u.uInk.value = texture;
        u.uRelief.value = kit.reliefFor(face);
        u.uReady.value.x = 1;
      }
      if (this.mode === "tile" || this.morph > 0.02) {
        const { damage, keywords, counters, flipped, phasedOut } = this.status;
        const { key, texture } = kit.tile(face, { damage, keywords, counters, flipped, phasedOut });
        if (keys.tile) kit.giveTile(keys.tile);
        keys.tile = key;
        u.uTile.value = texture;
        u.uReady.value.y = 1;
      }
    });
  }
  private release() {
    const { kit, keys, u } = this;
    kit.cancel(this);
    if (keys.art) kit.giveArt(keys.art);
    if (keys.ink) kit.giveInk(keys.ink);
    if (keys.tile) kit.giveTile(keys.tile);
    keys.art = keys.ink = keys.tile = undefined;
    u.uArt.value = u.uDepth.value = u.uCells.value = kit.blank;
    u.uInk.value = u.uTile.value = null;
    u.uReady.value.set(0, 0);
  }

  setMode(mode: "card" | "tile", instant = false) {
    const changed = mode !== this.mode;
    this.mode = mode;
    if (instant) this.morph = mode === "tile" ? 1 : 0;
    if (changed && this.face) this.print();
    this.hit.scale.set(1, mode === "tile" ? 1 / 1.4 : 1, mode === "tile" ? 1.9 : 1);
    if (instant) this.shape();
  }
  setSleeve(sleeve: SleeveId) {
    if (sleeve === this.sleeve) return;
    this.sleeve = sleeve;
    (this.back.material as MeshStandardMaterial).dispose();
    this.back.material = this.kit.back(sleeve, this.u);
  }
  setStatus(change: Partial<CardStatus>) {
    const before = this.status, next = { ...before, ...change };
    this.status = next;
    const same = before.damage === next.damage && before.flipped === next.flipped && before.phasedOut === next.phasedOut && String(before.keywords) === String(next.keywords)
      && JSON.stringify(before.counters) === JSON.stringify(next.counters);
    if (!same && this.face) this.print();
    if (before.badge !== next.badge) this.number(next.badge);
  }
  private number(n: number) {
    if (n <= 0) { if (this.badge) this.badge.visible = false; return; }
    let map = badgeTextures.get(n);
    if (!map) {
      map = new CanvasTexture(paintBadge(n));
      map.colorSpace = SRGBColorSpace;
      map.anisotropy = 4;
      badgeTextures.set(n, map);
    }
    if (!this.badge) {
      this.badge = new Mesh(badgeQuad, new MeshBasicMaterial({ transparent: true, depthWrite: false }));
      this.badge.renderOrder = 3;
      this.inner.add(this.badge);
    }
    const material = this.badge.material as MeshBasicMaterial;
    material.map = map;
    material.needsUpdate = true;
    this.badge.visible = true;
  }
  setPointer(x: number | null, y = 0) {
    this.pointer = x === null ? null : { x: MathUtils.clamp(x, -1, 1), y: MathUtils.clamp(y, -1, 1) };
  }
  setDissolve(amount: number, color?: Color) {
    this.u.uDissolve.value = MathUtils.clamp(amount, 0, 1);
    if (color) this.u.uBurn.value.copy(color);
    this.front.castShadow = this.back.castShadow = amount < 0.4;
  }
  setFlash(amount: number, color?: Color) {
    this.flash = amount;
    const c = color ?? white;
    this.u.uFlash.value.set(c.r, c.g, c.b, MathUtils.clamp(amount, 0, 1) * (this.kit.ctx.reducedMotion ? 0.35 : 1));
  }

  private shape() {
    const { u } = this, p = this.morph, m = p * p * (3 - 2 * p);
    const half = 0.7 - 0.2 * m, z = 1 + m * (u.uLand.value ? 0.25 : 0.9);
    u.uMorph.value = m;
    u.uHalf.value.set(0.5, half);
    u.uScale.value.set(1, half / 0.7, z);
    this.front.scale.set(1, half / 0.7, z);
    this.back.scale.copy(this.front.scale);
    return m;
  }

  update(dt: number, t: number) {
    // The factory drives every card, and the game may too: one step per tick of the clock.
    if (t === this.last || this.gone) return;
    this.last = t;
    this.age += dt;
    const { u, status, inner, kit, face } = this, still = kit.ctx.reducedMotion;
    const ease = (from: number, to: number, speed: number) => MathUtils.damp(from, to, speed, dt);

    const goal = this.mode === "tile" ? 1 : 0;
    if (this.morph !== goal) {
      this.morph = MathUtils.clamp(this.morph + Math.sign(goal - this.morph) * (dt / 0.36), 0, 1);
      if (this.morph === 1 && this.keys.ink) {
        kit.giveInk(this.keys.ink);
        this.keys.ink = undefined;
        u.uInk.value = null;
        u.uReady.value.x = 0;
      }
    }
    const m = this.shape();

    const has = (k: string) => (status.keywords.includes(k) ? 1 : 0);
    const step = this.age < 0.05 ? 1e4 : 7;
    const aim = (v4: Vector4, x: number, y: number, z: number, w: number) => {
      v4.set(ease(v4.x, x, step), ease(v4.y, y, step), ease(v4.z, z, step), ease(v4.w, w, step));
    };
    aim(this.s0, has("DEATHTOUCH"), has("LIFELINK"), has("INDESTRUCTIBLE"), Math.max(has("HEXPROOF"), has("SHROUD")));
    aim(this.s1, has("DOUBLE_STRIKE") ? 2 : has("FIRST_STRIKE"), has("TRAMPLE"), has("HASTE"), has("MENACE"));
    const hurt = status.damage > 0 ? MathUtils.clamp(status.damage / Math.max(1, face?.toughness ?? 1), 0.3, 1) : 0;
    aim(this.s2, status.summoningSick ? 1 : 0, hurt, 0, has("VIGILANCE"));
    u.uS0.value.copy(this.s0);
    u.uS1.value.copy(this.s1);
    u.uS2.value.copy(this.s2);
    u.uTap.value = ease(u.uTap.value, status.tapped ? 1 : 0, step);

    // Height, bob and tilt.
    const fly = has("FLYING") * m;
    this.hover = ease(this.hover, fly * 0.3, this.age < 0.05 ? 1e4 : 5);
    const bob = still ? 0 : Math.sin(t * 1.6 + this.phase * 20) * 0.035 * (this.hover / 0.3);
    const lift = this.hover + bob + Math.sin(this.morph * Math.PI) * 0.16;
    inner.position.z = lift;
    this.glow.uHover.value = lift + 0.02;
    const { pointer } = this, w = u.uPointer.value;
    w.x = ease(w.x, pointer?.x ?? 0, 11);
    w.y = ease(w.y, pointer?.y ?? 0, 11);
    w.z = ease(w.z, pointer ? 1 : 0, 9);
    const idle = still ? 0 : 1, tilt = (1 - 0.45 * m) * (still ? 0.3 : 1);
    inner.rotation.set(
      -w.y * w.z * 0.24 * tilt + Math.sin(t * 0.8 + this.phase * 13) * 0.014 * idle * (1 - m) + bob * 0.5,
      w.x * w.z * 0.27 * tilt + Math.sin(t * 0.63 + this.phase * 7) * 0.018 * idle * (1 - m) + (this.hover > 0.01 ? Math.sin(t * 1.1 + this.phase * 9) * 0.035 * idle * fly : 0),
      0,
    );

    // Halo.
    const { halo } = status, a = this.glow.uHaloA.value, b = this.glow.uHaloB.value;
    if (halo !== "none") {
      let one: string, two: string, power = 1;
      if (halo === "playable") {
        const set = face ? hues(face) : (["C"] as const);
        // White reads as sunlight, or its halo would only look overexposed.
        const tone = (h: (typeof set)[number]) => (h === "W" ? "#ffd27a" : MANA[h]);
        one = tone(set[0]);
        two = tone(set[set.length - 1]);
      } else [one, power] = HALOS[halo], (two = one);
      // Pale hues carry more light, so level them: a halo colors the edge and never fogs the card.
      const level = (c: Color) => c.multiplyScalar(power / (0.7 + 0.9 * (0.21 * c.r + 0.72 * c.g + 0.07 * c.b)));
      const c = level(color.set(one));
      a.set(c.r, c.g, c.b, a.w);
      level(color.set(two));
      b.set(c.r, c.g, c.b, 1);
      this.glow.uHaloKind.value = KIND[halo];
    }
    this.haloAlpha = ease(this.haloAlpha, halo === "none" ? 0 : 1, 14);
    a.w = this.haloAlpha;
    this.glow.uPattern.value = patterns ? 1 : 0;
    u.uHaloTint.value.set(a.x, a.y, a.z, this.haloAlpha * 0.75);

    // Only the side that faces the camera is drawn.
    this.group.updateWorldMatrix(true, false);
    this.inner.updateMatrix();
    v.setFromMatrixPosition(kit.ctx.camera.matrixWorld);
    this.group.worldToLocal(v).sub(inner.position).applyQuaternion(quaternionOf(inner));
    const above = v.z >= 0, hidden = !face || status.faceDown;
    this.front.visible = above && !hidden;
    this.back.visible = !this.front.visible;
    this.back.rotation.y = above ? 0 : Math.PI;
    this.aura.position.z = above ? -0.026 * u.uScale.value.z : 0.026 * u.uScale.value.z;
    this.aura.rotation.y = above ? 0 : Math.PI;
    this.aura.visible = u.uDissolve.value < 0.8;
    if (this.badge?.visible) {
      this.badge.position.set(0, u.uHalf.value.y + 0.06, (above ? 1 : -1) * (0.045 * u.uScale.value.z + 0.02));
      this.badge.rotation.y = above ? 0 : Math.PI;
    }
  }

  dispose() {
    if (this.gone) return;
    this.gone = true;
    this.ticket++;
    this.release();
    (this.front.material as MeshStandardMaterial | undefined)?.dispose?.();
    (this.back.material as MeshStandardMaterial).dispose();
    (this.aura.material as ShaderMaterial).dispose();
    (this.badge?.material as MeshBasicMaterial | undefined)?.dispose();
    this.group.removeFromParent();
    this.leave(this);
  }
}
const badgeless = new MeshBasicMaterial();
const color = new Color();
const quaternionOf = (g: Group) => q.copy(g.quaternion).invert();
const q = new Quaternion();
