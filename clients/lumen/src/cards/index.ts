// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  HalfFloatType, Mesh, OrthographicCamera, RGBAFormat, Scene, UnsignedByteType, WebGLRenderTarget, type ShaderMaterial,
} from "three";
import type { CardFace, CardObject, Cards, CardStyle, StageContext } from "../contracts";
import { Card } from "./card";
import { cardUniforms, Kit } from "./kit";
import { canvas, hues, METAL } from "./palette";
import { SLEEVES } from "./sleeves";

export { setHaloPatterns } from "./card";
export { manaGlyph } from "./glyphs";
export { SLEEVES };

const STYLES: CardStyle[] = ["standard", "borderless", "comic", "glass", "retro"];

/** Squared widths that the printer keeps, about 190 MB of pictures. */
const KEPT = 34e6;

/** Prints whole cards to flat pictures with the same shader the table uses. */
class Printer {
  private readonly scene = new Scene();
  private readonly camera = new OrthographicCamera();
  private readonly mesh: Mesh;
  private readonly u;
  private readonly materials = new Map<string, ShaderMaterial>();
  private readonly done = new Map<string, Promise<HTMLCanvasElement>>();
  /** Squared widths of the pictures in `done`. */
  private kept = 0;
  private tail: Promise<unknown> = Promise.resolve();

  constructor(private readonly kit: Kit) {
    this.u = cardUniforms(kit);
    // Pictures do not move, so they must not depend on when they were taken.
    this.u.uTime = { value: 3 };
    this.u.uSeed.value = 0.37;
    this.mesh = new Mesh(kit.quad);
    this.mesh.frustumCulled = false;
    this.scene.add(this.mesh);
  }
  async get(face: CardFace, width: number): Promise<HTMLCanvasElement> {
    const w = Math.min(1024, Math.max(32, Math.round(width))), key = w + JSON.stringify(face);
    let made = this.done.get(key);
    if (made) { this.done.delete(key); this.kept -= w * w; }
    else {
      made = this.tail.then(() => this.print(face, w));
      this.tail = made.catch(() => {});
      made.catch(() => { if (this.done.delete(key)) this.kept -= w * w; });
    }
    this.done.set(key, made);
    // Large pictures take more memory, so fewer of them stay.
    for (this.kept += w * w; this.done.size > 260 || (this.kept > KEPT && this.done.size > 24);) {
      const oldest = this.done.keys().next().value!;
      this.done.delete(oldest);
      this.kept -= parseInt(oldest) ** 2;
    }
    const master = await made;
    // A canvas can only be in one place, so every caller gets a copy.
    const [copy, c] = canvas(master.width, master.height);
    c.drawImage(master, 0, 0);
    return copy;
  }
  private async print(face: CardFace, w: number): Promise<HTMLCanvasElement> {
    const { kit, u } = this, { renderer } = kit.ctx, h = Math.round(w * 1.4);
    const [out, c] = canvas(w, h);
    await kit.preload([]);
    const { key, art } = await kit.art(face, face.style === "glass");
    if (kit.dead) return out;
    // Painted near its final size, so small pictures are sharp too.
    const ink = kit.ink(face, w > 720 ? 1024 : w > 440 ? 896 : 640);
    const set = hues(face), table = set.length > 3 ? (["M"] as const) : set;
    u.uHues.value = Math.min(3, table.length);
    u.uCol.value.forEach((x, i) => x.set(METAL[table[Math.min(i, table.length - 1)]]));
    u.uToken.value = face.token ? 1 : 0;
    u.uLand.value = face.types.includes("LAND") ? 1 : 0;
    u.uFoil.value = face.foil ? 1 : 0;
    u.uArt.value = art.art;
    u.uDepth.value = art.depth;
    u.uCells.value = art.cells ?? kit.blank;
    u.uInk.value = ink.texture;
    u.uRelief.value = kit.reliefFor(face);
    u.uReady.value.set(1, 0);
    let material = this.materials.get(face.style);
    if (!material) this.materials.set(face.style, (material = kit.flat(face.style, u)));
    this.mesh.material = material;
    const target = new WebGLRenderTarget(w, h, { type: UnsignedByteType, format: RGBAFormat, depthBuffer: false });
    const before = renderer.getRenderTarget();
    renderer.setRenderTarget(target);
    renderer.render(this.scene, this.camera);
    renderer.setRenderTarget(before);
    const px = new Uint8Array(w * h * 4);
    await renderer.readRenderTargetPixelsAsync(target, 0, 0, w, h, px);
    target.dispose();
    kit.giveArt(key);
    kit.giveInk(ink.key);
    const image = c.createImageData(w, h);
    for (let y = 0; y < h; y++) image.data.set(px.subarray((h - 1 - y) * w * 4, (h - y) * w * 4), y * w * 4);
    c.putImageData(image, 0, 0);
    return out;
  }
  dispose() {
    for (const m of this.materials.values()) m.dispose();
    this.done.clear();
  }
}

/** Factory for everything card shaped. It drives its cards from the stage clock by itself. */
export function createCards(ctx: StageContext): Cards {
  const kit = new Kit(ctx), printer = new Printer(kit), live = new Set<Card>();
  let clock = 0, warmed = false;
  const driver = ctx.add({
    update(dt: number, t: number) {
      clock += dt * (ctx.reducedMotion ? 0.3 : 1);
      kit.time.value = clock;
      kit.work(6);
      for (const c of live) c.update(dt, t);
    },
    dispose() { cards.dispose(); },
  });
  /** Compiles every style and sleeve in the background, for the lights that are on now. */
  const warm = () => {
    if (warmed) return;
    warmed = true;
    const { renderer } = ctx, group = new Scene(), u = cardUniforms(kit), target = new WebGLRenderTarget(4, 4, { type: HalfFloatType });
    const made = [...STYLES.map((s) => kit.front(s, u)), ...SLEEVES.map((s) => kit.back(s.id, u))];
    for (const m of made) {
      const mesh = new Mesh(kit.card, m);
      mesh.receiveShadow = true;
      group.add(mesh);
    }
    const before = renderer.getRenderTarget();
    renderer.setRenderTarget(target);
    const compiled = renderer.compileAsync(group, ctx.camera, ctx.scene);
    renderer.setRenderTarget(before);
    // Keep the materials until something else holds the programs.
    void compiled.finally(() => { target.dispose(); keep.push(...made); });
  };
  const keep: { dispose(): void }[] = [];
  let over = false;
  const cards: Cards = {
    create(): CardObject {
      const c = new Card(kit, (x) => live.delete(x));
      live.add(c);
      return c;
    },
    async preload(slugs) {
      await kit.preload(slugs);
      if (ctx.quality.tier !== "low") warm();
    },
    portrait: (face, width) => printer.get(face, width),
    dispose() {
      if (over) return;
      over = true;
      ctx.remove(driver);
      for (const c of [...live]) c.dispose();
      for (const m of keep) m.dispose();
      printer.dispose();
      kit.dispose();
    },
  };
  return cards;
}
