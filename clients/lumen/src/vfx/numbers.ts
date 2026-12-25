// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  CanvasTexture, CustomBlending, GLSL3, Mesh, OneFactor, OneMinusSrcAlphaFactor, PlaneGeometry, RawShaderMaterial,
  SRGBColorSpace, Vector3, type IUniform, type Object3D,
} from "three";
import { clamp01, GLSL, outBack, outCubic, part, type Rand } from "./util";

export type Tone = "damage" | "heal" | "buff" | "neutral";
/** Top, middle, bottom of the fill, then rim and glow. */
const INK: Record<Tone, [string, string, string, string, string]> = {
  damage: ["#fff2dd", "#ff7a4a", "#d3161c", "#2a0507", "#ff3b1f"],
  heal: ["#fffbe8", "#ffe08a", "#8fd45a", "#1c2a0c", "#ffd76a"],
  buff: ["#ffffff", "#bff7a8", "#33b56a", "#04241a", "#5dffa0"],
  neutral: ["#ffffff", "#e6edf7", "#93a6c4", "#0c1424", "#9cc2ff"],
};
const VERTEX = /* glsl */ `${GLSL}
in vec3 position; in vec2 uv; out vec2 vP; uniform vec4 uP;
void main() {
  vP = uv; vec4 v = viewMatrix * vec4(modelMatrix[3].xyz, 1.0);
  v.xy += rot(uP.x) * (position.xy * vec2(length(modelMatrix[0].xyz), length(modelMatrix[1].xyz)));
  gl_Position = projectionMatrix * v;
}`;
const FRAGMENT = /* glsl */ `${GLSL}
in vec2 vP; uniform vec4 uP; uniform sampler2D uMap; out vec4 o;
void main() { vec4 t = texture(uMap, vP); o = vec4(mix(t.rgb, vec3(1.3), uP.z) * t.a, t.a) * uP.y; }`;
const W = 512, H = 256;

interface Pop { mesh: Mesh<PlaneGeometry, RawShaderMaterial>; u: Record<string, IUniform>; t: number; from: Vector3; side: number; heavy: number }

/** Floating numbers: painted once per text, always readable, drawn over everything. */
export class Numbers {
  private geo = new PlaneGeometry(2, 1);
  private cache = new Map<string, CanvasTexture>();
  private pops: Pop[] = [];

  constructor(private root: Object3D, private shared: Record<string, IUniform>, private rand: Rand) {
    // Canvas text needs the face in memory. Without it the fallback serif is used.
    void document.fonts?.load('900 100px "Cinzel Variable"').catch(() => []);
  }
  /** A new pop-up mesh, public so that it can be compiled ahead of time. */
  private make(map: CanvasTexture | null): Pop {
    const u = { ...this.shared, uMap: { value: map }, uP: { value: { x: 0, y: 0, z: 0, w: 0 } } };
    const mesh = new Mesh(this.geo, new RawShaderMaterial({
      glslVersion: GLSL3, vertexShader: VERTEX, fragmentShader: FRAGMENT, uniforms: u, transparent: true, depthTest: false, depthWrite: false,
      blending: CustomBlending, blendSrc: OneFactor, blendDst: OneMinusSrcAlphaFactor,
    }));
    mesh.frustumCulled = false;
    mesh.renderOrder = 70;
    return { mesh, u, t: 0, from: new Vector3(), side: 0, heavy: 0 };
  }
  private paint(text: string, tone: Tone) {
    const loaded = document.fonts?.check('900 100px "Cinzel Variable"') ?? true, key = tone + "|" + loaded + "|" + text;
    let map = this.cache.get(key);
    if (map) {
      this.cache.delete(key);
      this.cache.set(key, map);
      return map;
    }
    const c = document.createElement("canvas");
    c.width = W;
    c.height = H;
    const g = c.getContext("2d")!, [top, mid, low, rim, glow] = INK[tone];
    // ASCII hyphens are too short next to capitals.
    const shown = text.replace(/-/g, "\u2212").slice(0, 14);
    let px = 172;
    const font = () => (g.font = `900 ${px}px "Cinzel Variable", Cinzel, "Times New Roman", serif`);
    font();
    const wide = g.measureText(shown).width;
    if (wide > W - 84) {
      px = Math.floor((px * (W - 84)) / wide);
      font();
    }
    g.textAlign = "center";
    g.textBaseline = "alphabetic";
    g.lineJoin = "round";
    const x = W / 2, y = H / 2 + px * 0.35;
    g.shadowColor = glow;
    g.shadowBlur = 30;
    g.strokeStyle = rim;
    g.lineWidth = px * 0.13;
    g.strokeText(shown, x, y);
    g.shadowColor = "rgba(0,0,0,0.75)";
    g.shadowBlur = 8;
    g.shadowOffsetY = 7;
    g.strokeText(shown, x, y);
    g.shadowColor = "transparent";
    const fill = g.createLinearGradient(0, y - px * 0.72, 0, y + px * 0.04);
    fill.addColorStop(0, top);
    fill.addColorStop(0.42, mid);
    fill.addColorStop(1, low);
    g.strokeStyle = top;
    g.lineWidth = px * 0.035;
    g.strokeText(shown, x, y);
    g.fillStyle = fill;
    g.fillText(shown, x, y);
    map = new CanvasTexture(c);
    map.colorSpace = SRGBColorSpace;
    map.anisotropy = 4;
    this.cache.set(key, map);
    if (this.cache.size > 40) {
      const [old, texture] = this.cache.entries().next().value!;
      if (!this.pops.some((p) => p.u.uMap.value === texture)) {
        texture.dispose();
        this.cache.delete(old);
      }
    }
    return map;
  }
  show(at: Vector3, text: string, tone: Tone) {
    const pop = this.make(this.paint(text, tone));
    pop.from.copy(at);
    // Simultaneous numbers on one spot step aside.
    const near = this.pops.filter((p) => p.t < 0.6 && p.from.distanceToSquared(at) < 0.8).length;
    pop.from.x += near ? (near % 2 ? 0.55 : -0.55) * Math.ceil(near / 2) : 0;
    pop.side = this.rand.range(-1, 1);
    pop.heavy = clamp01((Math.abs(parseFloat(text)) || 1) / 7);
    this.pops.push(pop);
    this.root.add(pop.mesh);
    this.place(pop, false);
  }
  private place(p: Pop, calm: boolean) {
    const { t } = p, end = 1.25 + p.heavy * 0.35, size = 0.95 + p.heavy * 0.55;
    const punch = calm ? outCubic(part(t, 0, 0.15)) : t < 0.1 ? 0.4 + 1.25 * outCubic(t / 0.1) : 1.65 - 0.65 * outBack(part(t, 0.1, 0.34), 2.2);
    const leave = part(t, end - 0.32, end);
    p.mesh.scale.setScalar(size * punch * (1 - leave * 0.25));
    p.mesh.position.set(p.from.x + p.side * 0.12 * outCubic(part(t, 0, end)), p.from.y + 0.55 + (0.5 * outCubic(part(t, 0, 0.5)) + 0.45 * leave), p.from.z);
    const u = p.u.uP.value;
    u.x = calm ? 0 : p.side * 0.1 * (1 - outCubic(part(t, 0, 0.4)));
    u.y = part(t, 0, 0.05) * (1 - leave);
    u.z = calm ? 0 : 0.7 * (1 - part(t, 0.02, 0.12));
    return t < end;
  }
  update(dt: number, calm: boolean) {
    this.pops = this.pops.filter((p) => {
      p.t += dt;
      if (this.place(p, calm)) return true;
      p.mesh.removeFromParent();
      p.mesh.material.dispose();
      return false;
    });
  }
  dispose() {
    for (const p of this.pops) {
      p.mesh.removeFromParent();
      p.mesh.material.dispose();
    }
    this.pops = [];
    for (const t of this.cache.values()) t.dispose();
    this.cache.clear();
    this.geo.dispose();
  }
}
