// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  ACESFilmicToneMapping, Color, DirectionalLight, Fog, HalfFloatType, HemisphereLight, PCFShadowMap,
  Scene, SRGBColorSpace, Vector2, Vector3, WebGLRenderer, WebGLRenderTarget, type Camera,
} from "three";
import { EffectComposer } from "three/addons/postprocessing/EffectComposer.js";
import { FXAAPass } from "three/addons/postprocessing/FXAAPass.js";
import { OutputPass } from "three/addons/postprocessing/OutputPass.js";
import { RenderPass } from "three/addons/postprocessing/RenderPass.js";
import { ShaderPass } from "three/addons/postprocessing/ShaderPass.js";
import { UnrealBloomPass } from "three/addons/postprocessing/UnrealBloomPass.js";
import type { Mood, Quality, QualityTier, StageContext, Updatable } from "../contracts";
import { OccludedRenderPass } from "./ao";
import { GradeShader } from "./grade";
import { guessTier, quality, TIER_ORDER } from "./quality";
import { CameraRig, type Pose } from "./rig";

export const TABLE_POSE: Pose = {
  position: new Vector3(0, 14.2, 10.6),
  target: new Vector3(0, 0, 0.9),
  fov: 36,
};

/** Renderer, lights, camera, post-processing and the clock. One per page. */
export class Stage implements StageContext {
  readonly renderer: WebGLRenderer;
  readonly scene = new Scene();
  readonly rig = new CameraRig(TABLE_POSE);
  readonly camera: Camera = this.rig.camera;
  quality: Quality;
  reducedMotion = false;
  time = 0;
  /** Lowers the tier when frames are slow. */
  adaptive = false;
  /** Extra limit on the pixel ratio, for tests on software renderers. */
  maxRatio = Infinity;
  onTier?: (tier: QualityTier) => void;

  readonly key = new DirectionalLight(0xffffff, 3);
  readonly rim = new DirectionalLight(0xffffff, 1);
  readonly fill = new HemisphereLight(0xffffff, 0x222222, 1);
  private readonly items = new Set<Updatable>();
  private composer?: EffectComposer;
  private bloom?: UnrealBloomPass;
  private grade?: ShaderPass;
  private mood?: Mood;
  private flashing = 0;
  private slow = 0;
  private frames = 0;
  private width = 1;
  private height = 1;

  constructor(readonly canvas: HTMLCanvasElement, tier?: QualityTier) {
    this.renderer = new WebGLRenderer({
      canvas, antialias: false, powerPreference: "high-performance", preserveDrawingBuffer: false,
    });
    const gl = this.renderer.getContext() as WebGL2RenderingContext;
    this.quality = quality(tier ?? guessTier(gl));
    this.renderer.outputColorSpace = SRGBColorSpace;
    this.renderer.toneMapping = ACESFilmicToneMapping;
    this.renderer.shadowMap.type = PCFShadowMap;
    this.renderer.info.autoReset = false;
    const { shadow } = this.key;
    Object.assign(shadow.camera, { left: -13, right: 13, top: 11, bottom: -11, near: 1, far: 60 });
    shadow.bias = -0.0004;
    shadow.normalBias = 0.02;
    shadow.radius = 3;
    this.scene.fog = new Fog(0x000000, 40, 120);
    this.scene.add(this.key, this.key.target, this.rim, this.rim.target, this.fill, this.rig.camera);
    this.setTier(this.quality.tier);
  }

  setTier(tier: QualityTier) {
    this.quality = quality(tier);
    const { shadows } = this.quality;
    this.renderer.shadowMap.enabled = shadows > 0;
    this.key.castShadow = shadows > 0;
    if (shadows) {
      this.key.shadow.mapSize.set(shadows, shadows);
      this.key.shadow.map?.dispose();
      this.key.shadow.map = null;
    }
    this.scene.traverse((o) => {
      const m = (o as { material?: { needsUpdate: boolean } | { needsUpdate: boolean }[] }).material;
      if (m) for (const x of Array.isArray(m) ? m : [m]) x.needsUpdate = true;
    });
    this.compose();
    this.resize(this.width, this.height);
    this.onTier?.(tier);
  }

  private compose() {
    for (const pass of this.composer?.passes ?? []) pass.dispose();
    this.composer?.dispose();
    const { quality: q, scene } = this;
    const camera = this.rig.camera;
    const target = new WebGLRenderTarget(this.width, this.height, { type: HalfFloatType, samples: q.ao ? 0 : q.msaa });
    const composer = new EffectComposer(this.renderer, target);
    composer.addPass(q.ao ? new OccludedRenderPass(scene, camera, q.msaa) : new RenderPass(scene, camera));
    this.bloom = undefined;
    if (q.bloom) {
      const m = this.mood?.bloom ?? { strength: 0.5, radius: 0.6, threshold: 1 };
      this.bloom = new UnrealBloomPass(new Vector2(this.width, this.height), m.strength, m.radius, m.threshold);
      composer.addPass(this.bloom);
    }
    this.grade = new ShaderPass(GradeShader);
    composer.addPass(this.grade);
    composer.addPass(new OutputPass());
    // Tiers without multisampling smooth their edges in the finished picture. The composer keeps its size.
    if (!q.msaa) composer.addPass(new FXAAPass());
    this.composer = composer;
    if (this.mood) this.setMood(this.mood);
  }

  setMood(mood: Mood) {
    this.mood = mood;
    this.scene.background = mood.background;
    const fog = this.scene.fog as Fog;
    fog.color.copy(mood.fog.color);
    fog.near = mood.fog.near;
    fog.far = mood.fog.far;
    this.key.color.copy(mood.key.color);
    this.key.intensity = mood.key.intensity;
    this.key.position.copy(mood.key.position);
    this.rim.color.copy(mood.rim.color);
    this.rim.intensity = mood.rim.intensity;
    this.rim.position.copy(mood.rim.position);
    this.fill.color.copy(mood.fill.sky);
    this.fill.groundColor.copy(mood.fill.ground);
    this.fill.intensity = mood.fill.intensity;
    this.renderer.toneMappingExposure = mood.exposure;
    if (this.bloom) Object.assign(this.bloom, mood.bloom);
    const u = this.grade?.uniforms;
    if (u) {
      u.lift.value.copy(mood.grade.lift);
      u.gain.value.copy(mood.grade.gain);
      u.saturation.value = mood.grade.saturation;
      u.vignette.value = mood.grade.vignette;
    }
  }

  resize(width: number, height: number) {
    this.width = Math.max(1, width);
    this.height = Math.max(1, height);
    const ratio = Math.min(devicePixelRatio || 1, this.quality.dpr, this.maxRatio);
    this.renderer.setPixelRatio(ratio);
    this.renderer.setSize(this.width, this.height, false);
    this.composer?.setPixelRatio(ratio);
    this.composer?.setSize(this.width, this.height);
    this.grade?.uniforms.resolution.value.set(this.width * ratio, this.height * ratio);
    this.rig.camera.aspect = this.width / this.height;
    this.rig.camera.updateProjectionMatrix();
  }

  add<T extends Updatable>(item: T): T {
    this.items.add(item);
    return item;
  }
  remove(item: Updatable) {
    this.items.delete(item);
  }
  shake(trauma: number) {
    if (!this.reducedMotion) this.rig.shake(trauma);
  }
  flash(amount: number, color?: Color) {
    if (this.reducedMotion) amount *= 0.15;
    this.flashing = Math.max(this.flashing, amount);
    this.grade?.uniforms.flashColor.value.copy(color ?? new Color(1, 1, 1));
  }

  /** Advances the world without drawing. */
  advance(dt: number) {
    this.time += dt;
    this.rig.still = this.reducedMotion;
    this.rig.update(dt, this.time);
    for (const item of [...this.items]) item.update(dt, this.time);
    this.flashing = Math.max(0, this.flashing - dt * 3.2);
  }

  draw() {
    const u = this.grade?.uniforms;
    if (u) {
      u.flash.value = this.flashing;
      u.time.value = this.time;
    }
    this.renderer.info.reset();
    this.composer?.render();
  }

  /** One animation frame. */
  frame(dt: number) {
    this.advance(Math.min(dt, 0.05));
    this.draw();
    if (!this.adaptive) return;
    this.frames++;
    if (this.frames < 90) return;
    this.slow = dt > 1 / 38 ? this.slow + 1 : Math.max(0, this.slow - 1);
    const at = TIER_ORDER.indexOf(this.quality.tier);
    if (this.slow > 70 && at > 0) {
      this.slow = 0;
      this.frames = 0;
      this.setTier(TIER_ORDER[at - 1]);
    }
  }

  dispose() {
    for (const item of [...this.items]) item.dispose();
    this.items.clear();
    this.composer?.dispose();
    this.renderer.dispose();
  }
}
