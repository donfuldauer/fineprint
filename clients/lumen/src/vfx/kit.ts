// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Color, DirectionalLight, Group, HalfFloatType, HemisphereLight, PointLight, Quaternion, Vector3, WebGLRenderTarget, type IUniform, type Scene } from "three";
import type { CardObject, Sound, StageContext } from "../contracts";
import { Act } from "./act";
import { Particles } from "./particles";
import { Pieces, type Piece, type PieceKind } from "./pieces";
import { Ribbons } from "./ribbons";
import { Rocks } from "./rocks";
import { createTextures, type Textures } from "./textures";
import { clamp01, outCubic, outExpo, Rand, type Hue } from "./util";

/** Where a card stood when an effect borrowed it. */
export class Rest {
  readonly turn: Quaternion;
  readonly scale: Vector3;
  readonly from: Vector3;
  private over = false;
  constructor(readonly card: CardObject, readonly at: Vector3 = card.group.position.clone()) {
    this.at = at.clone();
    this.from = card.group.position.clone();
    this.turn = card.group.quaternion.clone();
    this.scale = card.group.scale.clone();
  }
  /** Puts the card back exactly, whatever happened in between. */
  settle(visible = true) {
    // Once only: by the time an afterglow ends, the game may use the card again.
    if (this.over) return;
    this.over = true;
    const { group } = this.card;
    group.position.copy(this.at);
    group.quaternion.copy(this.turn);
    group.scale.copy(this.scale);
    this.card.setFlash(0);
    this.card.setDissolve(visible ? 0 : 1);
  }
}

interface Glow { light: PointLight; at: Vector3; color: Color; power: number; t: number; seconds: number; hold: number }

/** What every effect draws with. One group in the scene, everything pooled. */
export class Kit {
  readonly root = new Group();
  readonly rand = new Rand();
  readonly tex: Textures = createTextures();
  readonly uniforms: Record<string, IUniform>;
  readonly particles: Particles;
  readonly ribbons: Ribbons;
  readonly pieces: Pieces;
  readonly rocks: Rocks;
  time = 0;
  private acts = new Set<Act>();
  private lights: Glow[] = [];
  private shade: Piece;
  private dark = 0;
  private darkAt = new Vector3();
  private darkRadius = 0;
  private darkTint = new Color();
  private warmed = false;
  private view = new Vector3();
  private tint = new Color();
  private key?: DirectionalLight;
  private sky?: HemisphereLight;

  constructor(readonly ctx: StageContext, readonly sound: Sound) {
    const v = () => ({ value: new Vector3() }), c = () => ({ value: new Color() });
    this.uniforms = {
      uTime: { value: 0 }, uNoise: { value: this.tex.noise }, uAtlas: { value: this.tex.atlas }, uGlyphs: { value: this.tex.glyphs },
      uKeyDir: v(), uKey: c(), uSky: c(), uGround: c(), uGlowPos: v(), uGlow: c(),
    };
    this.uniforms.uKeyDir.value.set(-0.4, 0.8, 0.4).normalize();
    this.root.name = "vfx";
    this.root.matrixAutoUpdate = false;
    const scale = ctx.quality.tier === "low" ? 0.4 : ctx.quality.tier === "medium" ? 0.75 : 1;
    this.particles = new Particles(this.uniforms, this.rand, scale);
    this.ribbons = new Ribbons(this.uniforms);
    this.rocks = new Rocks(this.uniforms, this.rand);
    this.pieces = new Pieces(this.root, this.uniforms, {
      crack: { value: this.tex.crack }, sun: { value: this.tex.sun }, wraith: { value: this.tex.wraith },
    }, this.rand.next);
    this.root.add(...this.particles.meshes, this.ribbons.mesh, this.rocks.mesh);
    // The lights always exist: adding one later would recompile every lit material on the stage.
    for (let i = 0; i < (scale > 0.5 ? 2 : 1); i++) {
      const light = new PointLight(0xffffff, 0, 11, 1.8);
      this.root.add(light);
      this.lights.push({ light, at: new Vector3(), color: new Color(), power: 0, t: 1, seconds: 1, hold: 0 });
    }
    this.shade = this.pieces.take("dim");
    ctx.scene.add(this.root);
  }
  /** Reduced motion was asked for. */
  get calm() {
    return this.ctx.reducedMotion;
  }
  play(act: Act) {
    this.acts.add(act);
    return act.done;
  }
  /** A piece that is given back when the act ends. */
  own(act: Act, kind: PieceKind) {
    const piece = this.pieces.take(kind);
    act.finally(() => piece.free());
    return piece;
  }
  /** A real light that jumps to `power`, holds, and falls. */
  light(at: Vector3, color: Color, power: number, seconds: number, hold = 0) {
    const strength = (g: Glow) => (g.t >= g.seconds ? 0 : g.power * (1 - g.t / g.seconds));
    const g = this.lights.reduce((a, b) => (strength(b) < strength(a) ? b : a));
    g.at.copy(at);
    g.color.copy(color).multiplyScalar(1 / Math.max(color.r, color.g, color.b, 0.001));
    Object.assign(g, { power: power * (this.calm ? 0.2 : 0.42), seconds, hold, t: 0 });
  }
  /** Darkens the table for this frame. Call every step while it should last. */
  dim(amount: number, focus?: Vector3, radius = 0, tint?: Color) {
    if (amount <= this.dark) return;
    this.dark = amount;
    this.darkRadius = radius;
    if (focus) this.darkAt.copy(focus);
    if (tint) this.darkTint.copy(tint);
    else this.darkTint.setRGB(0, 0, 0);
  }

  /** Warms a card without washing out its picture. */
  heat(card: CardObject, amount: number, color?: Color) {
    if (color) this.tint.copy(color).multiplyScalar(1 / Math.max(color.r, color.g, color.b, 0.001));
    card.setFlash(clamp01(amount * 0.26), color && this.tint);
  }

  /* ---- shapes used by many effects ---- */

  shock(at: Vector3, radius: number, color: Color, seconds = 0.6, thick = 0.24, tail = color) {
    const act = new Act(0, seconds), p = this.own(act, "shock");
    p.colors(color, tail, 0.62);
    p.p.x = thick * 0.62;
    p.mesh.position.set(at.x, Math.max(0.04, at.y), at.z);
    act.span(0, seconds, (k) => {
      p.k = k;
      p.fade = this.calm ? 0.5 : 1;
      p.mesh.scale.setScalar(0.15 + radius * outExpo(k));
    });
    void this.play(act);
  }
  flare(at: Vector3, hue: { core: Color; main: Color }, size: number, seconds = 0.35) {
    const act = new Act(0, seconds), p = this.own(act, "flare");
    p.colors(hue.core, hue.main);
    p.p.set(64, 0, 0, this.rand.range(0, 6));
    p.mesh.position.copy(at);
    act.span(0, seconds, (k) => {
      p.k = k;
      p.fade = this.calm ? 0.4 : 1;
      p.mesh.scale.setScalar(size * (0.6 + 0.4 * outCubic(k)));
    });
    void this.play(act);
  }
  /** Pool of light under something, swelling and fading. */
  pool(at: Vector3, hue: Hue, radius: number, seconds: number, strength = 0.8) {
    const act = new Act(0, seconds), p = this.own(act, "glow");
    p.colors(hue.main, hue.deep, strength);
    p.mesh.position.set(at.x, 0.03, at.z);
    act.span(0, seconds, (k) => {
      p.fade = clamp01(k * 6) * (1 - k) ** 1.4;
      p.mesh.scale.setScalar(radius * (0.5 + 0.5 * outExpo(k)));
    });
    void this.play(act);
  }

  /* ---- clock ---- */

  update(dt: number) {
    this.time = (this.time + dt) % 1024;
    this.uniforms.uTime.value = this.time;
    if (!this.warmed) this.warm();
    this.sample();
    this.particles.density = this.ctx.quality.particles * (this.calm ? 0.45 : 1);
    this.dark = 0;
    this.ribbons.begin();
    for (const act of [...this.acts]) {
      act.step(dt);
      if (act.dead) this.acts.delete(act);
    }
    this.ribbons.finish();
    this.particles.update(dt);
    this.rocks.update(dt);
    this.glows(dt);
    this.shade.fade = this.dark;
    if (this.dark > 0) {
      this.shade.b.copy(this.darkTint);
      const p = this.view.copy(this.darkAt).project(this.ctx.camera), m = this.ctx.camera.projectionMatrix.elements;
      this.shade.p.set(p.x, p.y, this.darkRadius, m[5] / m[0]);
    }
  }
  private glows(dt: number) {
    let best = 0;
    this.uniforms.uGlow.value.setRGB(0, 0, 0);
    for (const g of this.lights) {
      g.t += dt;
      const f = g.t < g.hold ? clamp01(g.t / 0.05) : clamp01(1 - (g.t - g.hold) / Math.max(0.01, g.seconds - g.hold)) ** 2;
      const power = g.power * f;
      g.light.intensity = power;
      g.light.position.copy(g.at);
      g.light.color.copy(g.color);
      if (power > best) {
        best = power;
        this.uniforms.uGlowPos.value.copy(g.at);
        this.uniforms.uGlow.value.copy(g.color).multiplyScalar(Math.min(power * 0.22, 5));
      }
    }
  }
  /** Smoke and petals take the light of the current battlefield. */
  private sample() {
    const u = this.uniforms, { children } = this.ctx.scene;
    // The key is the first directional light of the stage.
    this.key ??= children.find((o) => o instanceof DirectionalLight);
    this.sky ??= children.find((o) => o instanceof HemisphereLight);
    if (this.key) {
      u.uKeyDir.value.copy(this.key.position).sub(this.key.target.position).normalize();
      u.uKey.value.copy(this.key.color).multiplyScalar(this.key.intensity / Math.PI);
    }
    if (this.sky) {
      u.uSky.value.copy(this.sky.color).multiplyScalar(this.sky.intensity / Math.PI);
      u.uGround.value.copy(this.sky.groundColor).multiplyScalar(this.sky.intensity / Math.PI);
    }
  }
  /** Compiles every shader once so that the first strike does not stutter. */
  private warm() {
    this.warmed = true;
    const { renderer, camera } = this.ctx, hidden = [...this.pieces.meshes, ...this.particles.meshes, this.ribbons.mesh, this.rocks.mesh];
    const seen = hidden.map((m) => m.visible), target = new WebGLRenderTarget(1, 1, { type: HalfFloatType }), before = renderer.getRenderTarget();
    for (const m of hidden) m.visible = true;
    renderer.setRenderTarget(target);
    renderer.compile(this.root as unknown as Scene, camera, this.ctx.scene);
    for (const t of Object.values(this.tex)) renderer.initTexture(t);
    renderer.setRenderTarget(before);
    target.dispose();
    hidden.forEach((m, i) => (m.visible = seen[i]));
  }
  dispose() {
    for (const act of [...this.acts]) act.stop();
    this.acts.clear();
    this.particles.dispose();
    this.ribbons.dispose();
    this.pieces.dispose();
    this.rocks.dispose();
    for (const g of this.lights) g.light.dispose();
    for (const t of Object.values(this.tex)) t.dispose();
    this.root.removeFromParent();
  }
}
