// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  CanvasTexture, Color, CustomBlending, DataTexture, LinearFilter, LinearMipmapLinearFilter, MeshStandardMaterial, NoBlending, NoColorSpace,
  OneFactor, OneMinusSrcAlphaFactor, PlaneGeometry, RGBAFormat, ShaderMaterial, UnsignedByteType, Vector2, Vector3, Vector4,
  type BufferGeometry, type IUniform, type Texture,
} from "three";
import type { CardFace, CardStyle, SleeveId, StageContext } from "../contracts";
import { artKey, cutGlass, dropArt, loadArt, placeholderArt, placeholderKey, Pool, type Art } from "./art";
import { fontsReady } from "./fonts";
import { layoutOf, paintInk, paintRelief, type Layout } from "./frame";
import { bodyGeometry, noiseTexture } from "./geometry";
import { AURA_FRAGMENT, AURA_VERTEX, backShader, frontShader, STYLE_INDEX, VERTEX_BODY, VERTEX_NORMAL, VERTEX_PARS } from "./shader";
import { SLEEVES, sleeveShader } from "./sleeves";
import { paintTile, tileKey, type TilePrint } from "./tile";

export type Uniforms = Record<string, IUniform>;

/** Per-card shader state. Textures and time are shared references. */
export function cardUniforms(kit: Kit) {
  return {
    uNoise: kit.noise, uTime: kit.time,
    uArt: { value: kit.blank as Texture }, uDepth: { value: kit.blank as Texture }, uCells: { value: kit.blank as Texture },
    uInk: { value: null as Texture | null }, uTile: { value: null as Texture | null }, uRelief: { value: kit.blank as Texture },
    uScale: { value: new Vector3(1, 1, 1) }, uHalf: { value: new Vector2(0.5, 0.7) },
    uMorph: { value: 0 }, uToken: { value: 0 }, uSeed: { value: 0 }, uHues: { value: 1 },
    uCol: { value: [new Color(1, 1, 1), new Color(1, 1, 1), new Color(1, 1, 1)] },
    uFoil: { value: 0 }, uTap: { value: 0 }, uLand: { value: 0 }, uReady: { value: new Vector2(0, 0) },
    uS0: { value: new Vector4() }, uS1: { value: new Vector4() }, uS2: { value: new Vector4() },
    uFlash: { value: new Vector4(1, 1, 1, 0) }, uHaloTint: { value: new Vector4(1, 1, 1, 0) }, uPointer: { value: new Vector3() },
    uDissolve: { value: 0 }, uBurn: { value: new Color(1, 0.35, 0.08) },
  };
}
export type CardUniforms = ReturnType<typeof cardUniforms>;

/** Shared geometry, programs and caches. One per stage. */
export class Kit {
  readonly time = { value: 0 };
  readonly noise = { value: noiseTexture() as Texture };
  readonly blank: DataTexture;
  readonly card: BufferGeometry = bodyGeometry(false);
  readonly token: BufferGeometry = bodyGeometry(true);
  readonly quad = new PlaneGeometry(1, 1);
  private readonly arts = new Pool<Art>(40, dropArt);
  private readonly inks = new Pool<CanvasTexture>(14, (t) => t.dispose());
  private readonly tiles = new Pool<CanvasTexture>(40, (t) => t.dispose());
  private readonly reliefs = new Map<string, DataTexture>();
  private readonly loading = new Map<string, Promise<Art | null>>();
  /** Deferred work, a little each frame, so drawing seven cards never stalls. */
  private readonly jobs = new Map<object, () => void>();
  private readonly anisotropy: number;
  readonly inkWidth: number;
  readonly tileWidth: number;
  readonly steps: number;
  fonts = false;
  dead = false;

  constructor(readonly ctx: StageContext) {
    const { tier } = ctx.quality;
    this.anisotropy = Math.min(tier === "low" ? 2 : tier === "medium" ? 4 : 8, ctx.renderer.capabilities.getMaxAnisotropy());
    this.inkWidth = { low: 640, medium: 768, high: 896, ultra: 1024 }[tier];
    this.tileWidth = { low: 256, medium: 384, high: 512, ultra: 512 }[tier];
    this.steps = { low: 1, medium: 6, high: 10, ultra: 16 }[tier];
    // Neutral normal, no metal, no glass, a dark picture at middle depth.
    this.blank = new DataTexture(new Uint8Array([128, 128, 0, 0]), 1, 1, RGBAFormat, UnsignedByteType);
    this.blank.needsUpdate = true;
    void fontsReady().then(() => { this.fonts = true; });
  }

  /* -- work queue -- */
  later(key: object, job: () => void) { this.jobs.set(key, job); }
  cancel(key: object) { this.jobs.delete(key); }
  work(budget: number) {
    if (!this.fonts) return;
    const end = performance.now() + budget;
    for (const [key, job] of this.jobs) {
      this.jobs.delete(key);
      job();
      if (performance.now() > end) break;
    }
  }

  /* -- pictures -- */
  private load(slug: string) {
    let p = this.loading.get(slug);
    if (!p) this.loading.set(slug, (p = loadArt(slug, this.anisotropy).then((art) => {
      if (this.dead) { if (art) dropArt(art); return null; }
      if (art && !this.arts.has(slug)) { this.arts.take(slug, () => art); this.arts.give(slug); }
      this.loading.delete(slug);
      return art;
    })));
    return p;
  }
  async preload(slugs: string[]) {
    await Promise.all([fontsReady(), ...[...new Set(slugs)].map((s) => this.arts.has(s) || this.load(s))]);
  }
  /** Takes the picture for a face and calls back at once or when it is there. Returns the key to give back. */
  async art(face: CardFace, glass: boolean): Promise<{ key: string; art: Art }> {
    let key = artKey(face);
    if (key === face.art && !this.arts.has(key)) {
      if (!(await this.load(key))) key = placeholderKey(face);
    }
    const art = this.arts.take(key, () => placeholderArt(face, this.anisotropy));
    if (glass) cutGlass(art);
    return { key, art };
  }
  /** Same, when the picture is already in memory. */
  artNow(face: CardFace, glass: boolean): { key: string; art: Art } | null {
    const key = artKey(face);
    if (!this.arts.has(key)) return null;
    const art = this.arts.take(key, () => placeholderArt(face, this.anisotropy));
    if (glass && !art.cells) cutGlass(art);
    return { key, art };
  }
  giveArt(key: string) { this.arts.give(key); }

  private sheet(c: HTMLCanvasElement) {
    const t = new CanvasTexture(c);
    // Premultiplied and in display space, so minified text keeps its weight and has no fringe.
    t.colorSpace = NoColorSpace;
    t.premultiplyAlpha = true;
    t.minFilter = LinearMipmapLinearFilter;
    t.magFilter = LinearFilter;
    t.generateMipmaps = true;
    t.anisotropy = this.anisotropy;
    return t;
  }
  ink(face: CardFace, width = this.inkWidth): { key: string; texture: Texture } {
    const { style, foil: _, id: __, art: ___, ...rest } = face;
    const key = JSON.stringify([width, style, rest]);
    return { key, texture: this.inks.take(key, () => this.sheet(paintInk(face, width))) };
  }
  giveInk(key: string) { this.inks.give(key); }
  tile(face: CardFace, print: TilePrint): { key: string; texture: Texture } {
    const key = tileKey(face, print);
    return { key, texture: this.tiles.take(key, () => this.sheet(paintTile(face, print, this.tileWidth))) };
  }
  giveTile(key: string) { this.tiles.give(key); }

  relief(style: CardStyle, layout: Layout): Texture {
    const key = style + layout;
    let t = this.reliefs.get(key);
    if (!t) {
      const { data, width, height } = paintRelief(style, layout);
      t = new DataTexture(data, width, height, RGBAFormat, UnsignedByteType);
      t.minFilter = LinearMipmapLinearFilter;
      t.magFilter = LinearFilter;
      t.generateMipmaps = true;
      t.anisotropy = this.anisotropy;
      t.needsUpdate = true;
      this.reliefs.set(key, t);
    }
    return t;
  }
  reliefFor(face: CardFace) { return this.relief(face.style, layoutOf(face)); }

  /* -- materials: one program per style and per sleeve -- */
  private lit(name: string, shader: string, uniforms: Uniforms): MeshStandardMaterial {
    const m = new MeshStandardMaterial();
    m.name = name;
    m.customProgramCacheKey = () => name;
    m.onBeforeCompile = (s) => {
      Object.assign(s.uniforms, uniforms);
      s.vertexShader = s.vertexShader
        .replace("#include <common>", "#include <common>\n" + VERTEX_PARS)
        .replace("#include <beginnormal_vertex>", VERTEX_NORMAL)
        .replace("#include <begin_vertex>", VERTEX_BODY);
      s.fragmentShader = s.fragmentShader
        .replace("#include <common>", "#include <common>\n" + shader)
        .replace("#include <map_fragment>", "paintFront();\ndiffuseColor.rgb = gAlbedo * 0.42;")
        .replace("#include <roughnessmap_fragment>", "float roughnessFactor = gRough;")
        .replace("#include <metalnessmap_fragment>", "float metalnessFactor = gMetal;")
        .replace("#include <normal_fragment_maps>", "normal = normalize(mat3(viewMatrix) * (vX * gNormal.x + vY * gNormal.y + vZ * gNormal.z));")
        // Cards carry most of their own light: they stay readable under any mood.
        .replace("#include <emissivemap_fragment>", "totalEmissiveRadiance += gAlbedo * 0.6 + gGlow;")
        // Metal and glass draw their own reflections. A raw key-light hot spot would hide the text.
        .replace("#include <aomap_fragment>", "reflectedLight.directSpecular = min(reflectedLight.directSpecular * 0.12, vec3(0.3)); reflectedLight.indirectSpecular *= 0.2;")
        // White paper under a strong key must stay below the bloom threshold: only gGlow may bloom.
        .replace("#include <opaque_fragment>", `
          vec3 paint = max(outgoingLight - gGlow, 0.0);
          float peak = max(paint.r, max(paint.g, paint.b));
          if (peak > 0.66) paint *= (0.66 + 0.29 * (1.0 - exp(-(peak - 0.66) / 0.29))) / peak;
          outgoingLight = paint + gGlow;
          #include <opaque_fragment>`);
    };
    return m;
  }
  front(style: CardStyle, uniforms: Uniforms): MeshStandardMaterial {
    const index = STYLE_INDEX[style] ?? 0;
    return this.lit(`lumen-front-${index}-${this.steps}`, frontShader(index, this.steps), uniforms);
  }
  back(sleeve: SleeveId, uniforms: Uniforms): MeshStandardMaterial {
    const index = Math.max(0, SLEEVES.findIndex((s) => s.id === sleeve));
    return this.lit(`lumen-back-${index}`, backShader(index, sleeveShader(SLEEVES[index].id)), uniforms);
  }
  aura(uniforms: Uniforms): ShaderMaterial {
    return new ShaderMaterial({
      name: "lumen-aura", uniforms, vertexShader: AURA_VERTEX, fragmentShader: AURA_FRAGMENT,
      transparent: true, depthWrite: false, blending: CustomBlending, blendSrc: OneFactor, blendDst: OneMinusSrcAlphaFactor,
      blendSrcAlpha: OneFactor, blendDstAlpha: OneMinusSrcAlphaFactor,
    });
  }
  /** Straight-on, evenly lit, encoded for the screen. Used for pictures in the interface. */
  flat(style: CardStyle, uniforms: Uniforms): ShaderMaterial {
    return new ShaderMaterial({
      name: "lumen-flat-" + style, uniforms, blending: NoBlending, depthTest: false, depthWrite: false,
      vertexShader: /* glsl */ `
        uniform vec2 uHalf;
        varying vec3 vP, vV, vN, vX, vY, vZ;
        void main() {
          vP = vec3(position.xy * 2.0 * uHalf, 0.0);
          vN = vec3(0.0, 0.0, 1.0); vV = vec3(-0.12, 0.16, 1.0);
          vX = vec3(1.0, 0.0, 0.0); vY = vec3(0.0, 0.8, 0.6); vZ = vec3(0.0, 0.6, 0.8) * vec3(1.0, 1.0, 1.0);
          gl_Position = vec4(position.xy * 2.0, 0.0, 1.0);
        }`,
      fragmentShader: frontShader(STYLE_INDEX[style] ?? 0, this.steps) + /* glsl */ `
        void main() {
          paintFront();
          // The table's film curve deepens shadows. Match it, so both pictures feel alike.
          vec3 c = pow(max(gAlbedo, 0.0), vec3(1.2)) * 1.16 + gGlow * 0.6;
          c = min(c, 0.7 + (1.0 - exp(-max(c - 0.7, 0.0) * 1.6)) * 0.3);
          float a = smoothstep(-0.0005, 0.004, edge(vP.xy));
          gl_FragColor = vec4(mix(c * 12.92, 1.055 * pow(max(c, 0.0), vec3(1.0 / 2.4)) - 0.055, step(vec3(0.0031308), c)), a);
        }`,
    });
  }

  dispose() {
    this.dead = true;
    this.jobs.clear();
    this.arts.clear();
    this.inks.clear();
    this.tiles.clear();
    for (const t of this.reliefs.values()) t.dispose();
    this.blank.dispose();
    this.noise.value.dispose();
    this.card.dispose();
    this.token.dispose();
    this.quad.dispose();
  }
}
