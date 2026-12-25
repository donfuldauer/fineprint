// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

/** The skyline around the rooftop: towers, invented signage, streets, sky traffic, rain. */
import {
  AdditiveBlending, BackSide, BoxGeometry, CanvasTexture, Color, DoubleSide, Euler, InstancedBufferAttribute,
  InstancedBufferGeometry, InstancedMesh, Matrix4, Mesh, PlaneGeometry, Quaternion, ShaderMaterial,
  SphereGeometry, Vector3, type IUniform, type Texture,
} from "three";
import { canvas2d, CHANNELS, NOISE, rng, V, type Bin } from "./kit";

export const PINK = "#ff2f92", CYAN = "#22d8ff", AMBER = "#ffa53a", VIOLET = "#8a5cff", LIME = "#a8ff5a", RED = "#ff4438";

/** Haze shared by everything beyond the deck, so towers sink into one glowing fog. */
export const HAZE = /* glsl */ `
  uniform float uSurge, uWarm;
  vec3 hazeColor(float y) {
    vec3 low = mix(vec3(0.34, 0.075, 0.26), vec3(0.42, 0.13, 0.12), uWarm);
    vec3 c = mix(low, vec3(0.03, 0.085, 0.19), smoothstep(-55.0, 6.0, y));
    c = mix(c, vec3(0.012, 0.022, 0.06), smoothstep(4.0, 60.0, y));
    return c * (0.75 + 0.55 * uSurge);
  }
  vec3 haze(vec3 c, vec3 p) {
    float d = distance(p, cameraPosition);
    float f = 1.0 - exp(-pow(d * 0.0158, 1.6));
    f = max(f, smoothstep(-22.0, -62.0, p.y) * 0.62);
    return mix(c, hazeColor(p.y), clamp(f, 0.0, 0.94));
  }`;
export interface CityUniforms {
  [name: string]: IUniform;
  uTime: IUniform<number>;
  uSurge: IUniform<number>;
  uWarm: IUniform<number>;
  /** 0..1 share of the city that has lost power. */
  uDark: IUniform<number>;
  uPower: IUniform<number[]>;
  uRush: IUniform<number>;
}

/* ---------------------------------------------------------------- glyphs -- */

// Invented signs on a 100 x 100 field: pictures, never letters.
const GLYPHS = [
  "M50 16A34 34 0 1 0 84 50M66 34L84 50L66 62M50 50h.1",
  "M20 42L50 18L80 42M20 62L50 38L80 62M20 82L50 58L80 82",
  "M18 76V52A32 32 0 0 1 82 52V76M34 76V56A16 16 0 0 1 66 56V76M12 86H88",
  "M12 50Q50 12 88 50Q50 88 12 50M50 38A12 12 0 1 0 50.1 38",
  "M50 12A38 38 0 1 0 50.1 12M56 26L38 52H60L44 76",
  "M14 50Q40 20 68 50L88 32V68L68 50Q40 80 14 50M32 46h.1",
  "M10 78L38 34L54 60L66 44L90 78M74 14A9 9 0 1 0 74.1 14",
  "M12 30Q31 14 50 30T88 30M12 52Q31 36 50 52T88 52M12 74Q31 58 50 74T88 74",
  "M50 88V44M50 44A16 16 0 1 0 49.9 44M22 88V60M78 88V60M22 60A14 14 0 0 1 50 60A14 14 0 0 1 78 60",
  "M50 52A6 6 0 0 1 58 48A14 14 0 0 1 48 70A24 24 0 0 1 30 40A32 32 0 0 1 84 44A40 40 0 0 1 60 86",
  "M50 10L88 50L50 90L12 50ZM50 32L68 50L50 68L32 50Z",
  "M50 12Q80 50 72 66A24 24 0 0 1 28 66Q20 50 50 12M42 68A10 10 0 0 0 54 74",
  "M14 54H86Q82 84 50 84Q18 84 14 54M34 42Q26 32 34 22T34 8M50 42Q42 32 50 22T50 8M66 42Q58 32 66 22T66 8",
  "M50 14A36 36 0 0 1 50 86A18 18 0 0 1 50 50A18 18 0 0 0 50 14M50 32h.1M50 68h.1M24 24A36 36 0 0 0 24 76",
  "M50 14V40M50 60V86M14 50H40M60 50H86M26 26L42 42M74 26L58 42M26 74L42 58M74 74L58 58",
  "M20 30Q20 14 36 14Q50 14 50 34Q50 14 64 14Q80 14 80 30Q80 56 50 86Q20 56 20 30",
];

/** Red holds the tube core, green the glow around it. */
export function glyphAtlas(bin: Bin): Texture {
  const g = canvas2d(1024, 1024);
  const draw = (color: string, width: number, blur: number) => {
    GLYPHS.forEach((d, i) => {
      g.save();
      g.beginPath();
      g.rect((i % 4) * 256, (i >> 2) * 256, 256, 256);
      g.clip();
      g.translate((i % 4) * 256 + 40, (i >> 2) * 256 + 40);
      g.scale(1.76, 1.76);
      g.lineCap = g.lineJoin = "round";
      g.strokeStyle = g.shadowColor = color;
      g.shadowBlur = blur;
      g.lineWidth = width;
      g.stroke(new Path2D(d));
      g.restore();
    });
  };
  g.globalCompositeOperation = "lighter";
  draw("#004800", 9, 38);
  draw("#006800", 7, 16);
  draw("#ff0000", 4.6, 2);
  const t = bin.keep(new CanvasTexture(g.canvas));
  t.anisotropy = 4;
  return t;
}

export interface Sign {
  at: Vector3;
  size: [number, number];
  yaw: number;
  pitch?: number;
  color: string;
  /** 0 bent tube, 1 lit panel, 2 hologram, 3 level bars. */
  style: 0 | 1 | 2 | 3;
  rows: number;
  seed: number;
  gain?: number;
  channel?: number;
}

/** All signs in one draw call. `seed` picks the glyphs and may be changed later. */
export class Signs extends Mesh<InstancedBufferGeometry, ShaderMaterial> {
  private seeds: InstancedBufferAttribute;
  constructor(list: Sign[], atlas: Texture, u: CityUniforms) {
    const plane = new PlaneGeometry(1, 1), g = new InstancedBufferGeometry();
    g.index = plane.index;
    g.setAttribute("position", plane.getAttribute("position"));
    g.instanceCount = list.length;
    const put = (name: string, size: number, fn: (s: Sign) => number[]) => {
      const a = new InstancedBufferAttribute(new Float32Array(list.flatMap(fn)), size);
      g.setAttribute(name, a);
      return a;
    };
    const e = new Euler(0, 0, 0, "YXZ"), q = new Quaternion();
    put("aAt", 3, (s) => s.at.toArray());
    put("aTurn", 4, (s) => q.setFromEuler(e.set(s.pitch ?? 0, s.yaw, 0)).toArray());
    put("aShape", 4, (s) => [s.size[0], s.size[1], s.style, s.rows]);
    put("aColor", 4, (s) => { const c = new Color(s.color).multiplyScalar(s.gain ?? 1); return [c.r, c.g, c.b, s.channel ?? 0]; });
    const seeds = put("aSeed", 1, (s) => [s.seed]);
    super(g, new ShaderMaterial({
      uniforms: { ...u, uAtlas: { value: atlas } },
      transparent: true, depthWrite: false, side: DoubleSide, blending: AdditiveBlending,
      vertexShader: /* glsl */ `
        attribute vec3 aAt; attribute vec4 aTurn, aShape, aColor; attribute float aSeed;
        uniform float uPower[${CHANNELS}]; uniform float uDark;
        varying vec2 vUv; flat varying vec4 vShape; varying vec3 vWorld; flat varying vec3 vColor; flat varying float vSeed;
        void main() {
          vUv = uv2(position.xy); vShape = aShape; vSeed = aSeed;
          float alive = aColor.a > 0.5 ? uPower[int(aColor.a + 0.5)] : step(uDark, fract(aSeed * 0.37 + aAt.x * 0.13));
          vColor = aColor.rgb * alive;
          vec3 p = vec3(position.xy * aShape.xy, 0.0);
          p += 2.0 * cross(aTurn.xyz, cross(aTurn.xyz, p) + aTurn.w * p);
          vec4 w = modelMatrix * vec4(p + aAt, 1.0); vWorld = w.xyz;
          gl_Position = projectionMatrix * viewMatrix * w;
        }`.replace("uv2(position.xy)", "position.xy + 0.5"),
      fragmentShader: /* glsl */ `
        uniform sampler2D uAtlas; uniform float uTime;
        varying vec2 vUv; flat varying vec4 vShape; varying vec3 vWorld; flat varying vec3 vColor; flat varying float vSeed;
        ${NOISE}${HAZE}
        vec2 glyph(float id, vec2 q) {
          id = mod(id, 16.0);
          vec2 cell = vec2(mod(id, 4.0), 3.0 - floor(id / 4.0));
          return texture2D(uAtlas, (cell + clamp(q, 0.01, 0.99)) / 4.0).rg;
        }
        void main() {
          float rows = vShape.w, style = vShape.z;
          float glitch = step(0.985, hash21(vec2(floor(uTime * 11.0), vSeed)));
          vec2 uv = vUv;
          if (style > 1.5 && style < 2.5) uv.x += (hash21(vec2(floor(uv.y * 40.0), floor(uTime * 13.0))) - 0.5) * (0.012 + glitch * 0.14);
          float y = uv.y * rows, row = floor(y);
          vec2 q = vec2(uv.x, fract(y));
          // Keep glyphs square whatever the sign's proportions.
          float ratio = vShape.x / (vShape.y / rows);
          if (ratio > 1.0) q.x = (q.x - 0.5) * ratio + 0.5; else q.y = (q.y - 0.5) / ratio + 0.5;
          vec2 g = q.x < 0.0 || q.x > 1.0 || q.y < 0.0 || q.y > 1.0 ? vec2(0.0) : glyph(floor(vSeed + 0.5) + row * 5.0, q);
          vec2 e = min(uv, 1.0 - uv) * vShape.xy;
          float edge = min(e.x, e.y), m = min(vShape.x, vShape.y);
          vec3 c;
          if (style < 0.5) {
            float frame = smoothstep(0.035 * m, 0.012 * m, abs(edge - 0.06 * m)) * 0.55;
            float hum = 0.93 + 0.07 * sin(uTime * 31.0 + vSeed * 9.0);
            c = (vColor * (g.g * 1.15 + g.r * 1.9 + frame) + vec3(1.0) * g.r * 0.9 * dot(vColor, vec3(0.33))) * hum + vColor * 0.05;
          } else if (style < 1.5) {
            float wipe = fract(uTime * 0.13 + vSeed * 0.31), band = smoothstep(0.08, 0.0, abs(uv.y - wipe * 1.3));
            float lines = 0.8 + 0.2 * sin(uv.y * vShape.y * 60.0);
            float sheet = 0.16 + 0.22 * vnoise(uv * vec2(2.0, 3.0) + vec2(0.0, uTime * 0.25) + vSeed);
            c = vColor * (sheet * lines + (g.r * 1.7 + g.g * 0.5) + band * 0.35) * smoothstep(0.0, 0.05 * m, edge);
          } else if (style < 2.5) {
            float lines = 0.55 + 0.45 * sin((uv.y * vShape.y * 24.0) - uTime * 5.0);
            float rise = smoothstep(0.0, 0.2, uv.y) * smoothstep(1.0, 0.8, uv.y);
            c = vColor * (g.r * 1.5 + g.g * 0.8 + 0.05) * lines * rise;
          } else {
            vec2 cell = uv * vec2(6.0, vShape.y / vShape.x * 12.0), k = fract(cell);
            float level = 0.25 + 0.7 * vnoise(vec2(floor(cell.x) * 3.1 + vSeed, uTime * 1.7));
            c = vColor * step(uv.y, level) * step(0.18, k.x) * step(0.3, k.y) * (0.5 + uv.y);
          }
          c *= 1.0 - glitch * 0.6;
          float d = distance(vWorld, cameraPosition);
          gl_FragColor = vec4(c * exp(-pow(d * 0.0105, 1.6)), 1.0);
        }`,
    }));
    this.seeds = seeds;
    this.frustumCulled = false;
    this.renderOrder = 5;
  }
  glyph(index: number, seed: number) {
    this.seeds.setX(index, seed);
    this.seeds.needsUpdate = true;
  }
}

/* ---------------------------------------------------------------- towers -- */

export function buildCity(u: CityUniforms, detail: number) {
  const r = rng(4108);
  const towers: { x: number; z: number; w: number; d: number; top: number; seed: number }[] = [];
  const signs: Sign[] = [];
  const PITCH = 19;
  const reach = 7;
  for (let i = -reach; i <= reach; i++) for (let j = -9; j <= 1; j++) {
    const bx = i * PITCH, bz = j * PITCH + 2;
    if (i === 0 && j === 0) continue;
    const far = Math.hypot(bx, bz);
    const split = r() < 0.55;
    for (const side of split ? [-1, 1] : [0]) {
      const w = split ? 6.1 : 13.4, x = bx + side * 3.55, z = bz + r.range(-0.6, 0.6), d = r.range(9.5, 13.4);
      // The ring next to the deck stays below it, so its roofs read from above.
      const near = Math.abs(i) <= 1 && j >= -1;
      const top = near ? r.range(-22, -7.5) : j < -1 ? r.range(-14, 6) + Math.max(0, far - 45) * 0.26 + (r() < 0.24 ? 14 : 0)
        : r.range(-6, 13) + Math.abs(i) * 1.5;
      towers.push({ x, z, w, d, top, seed: r() * 100 });
      let h = top;
      if (r() < 0.62) {
        h += r.range(1.2, near ? 3.2 : 8);
        towers.push({ x: x + r.range(-0.6, 0.6), z: z + r.range(-1.4, 1.4), w: w * r.range(0.45, 0.72), d: d * r.range(0.45, 0.7), top: h, seed: r() * 100 });
      }
      for (let n = near ? 3 : 2; n--;) {
        const low = r() < 0.5, sw = r.range(1, 2.6), rows = low ? 1 : Math.floor(r.range(2, 5));
        const color = r.pick([PINK, CYAN, AMBER, VIOLET, PINK, CYAN, LIME, RED]);
        const face = Math.floor(r() * (j < 0 ? 1.6 : 3));
        const yaw = face === 0 ? 0 : x > 0 ? -Math.PI / 2 : Math.PI / 2;
        const out = (face === 0 ? d : w) / 2 + 0.16, along = r.range(-0.3, 0.3) * (face === 0 ? w : d);
        const size: [number, number] = [low ? sw * 1.8 : sw, low ? sw * 1.8 : sw * rows];
        const y = Math.min(top - size[1] / 2 - r.range(0.3, 9), top - 0.4 - size[1] / 2);
        signs.push({
          at: face === 0 ? V(x + along, y, z + out) : V(x + (x > 0 ? -out : out), y, z + along),
          size, yaw, color, rows, style: r() < 0.55 ? 0 : r() < 0.65 ? 1 : 3, seed: Math.floor(r() * 999), gain: r.range(1.1, 2),
        });
      }
      if (near || (j > -4 && r() < 0.4)) signs.push({
        at: V(x + r.range(-1, 1), h + 1.7, z), size: [2.6, 2.6], yaw: r.range(-0.5, 0.5), color: r.pick([CYAN, PINK, LIME]),
        rows: 1, style: 2, seed: Math.floor(r() * 999), gain: 1.3,
      });
    }
  }
  const base = -70;
  const mesh = new InstancedMesh(new BoxGeometry(1, 1, 1).translate(0, 0.5, 0), new ShaderMaterial({
    uniforms: u,
    vertexShader: /* glsl */ `
      attribute float aSeed; varying vec3 vWorld, vNormalW, vLocal; flat varying vec3 vSize; flat varying float vSeed;
      void main() {
        vSeed = aSeed; vLocal = position; vNormalW = normal;
        vSize = vec3(instanceMatrix[0][0], instanceMatrix[1][1], instanceMatrix[2][2]);
        vec4 w = modelMatrix * instanceMatrix * vec4(position, 1.0); vWorld = w.xyz;
        gl_Position = projectionMatrix * viewMatrix * w;
      }`,
    fragmentShader: /* glsl */ `
      uniform float uTime, uDark; varying vec3 vWorld, vNormalW, vLocal; flat varying vec3 vSize; flat varying float vSeed;
      ${NOISE}${HAZE}
      vec3 tint(float h) {
        return h < 0.42 ? vec3(1.0, 0.55, 0.2) : h < 0.62 ? vec3(1.0, 0.8, 0.5) : h < 0.84 ? vec3(0.25, 0.75, 1.0) : vec3(1.0, 0.25, 0.6);
      }
      void main() {
        float top = vWorld.y + (1.0 - vLocal.y) * vSize.y;
        float alive = step(uDark, fract(vSeed * 0.731));
        vec3 body = mix(vec3(0.022, 0.03, 0.055), vec3(0.05, 0.035, 0.06), fract(vSeed * 3.7));
        vec3 c;
        if (vNormalW.y > 0.5) {
          // Roof: tar, wet patches, parapet and small plant.
          vec2 q = (vLocal.xz - 0.0) * vSize.xz, e = vSize.xz * 0.5 - abs(q);
          float rim = min(e.x, e.y), n = fbm(vWorld.xz * 0.7);
          c = body * (0.8 + n) + vec3(0.02, 0.045, 0.07) * smoothstep(0.5, 0.62, n);
          c += smoothstep(0.05, 0.0, abs(rim - 0.2)) * tint(fract(vSeed * 5.3)) * 0.9 * alive * step(0.35, fract(vSeed * 1.9));
          c *= 0.6 + 0.4 * smoothstep(0.0, 0.35, rim);
          vec2 g = q / 1.7, id = floor(g), f = fract(g) - 0.5; float h = hash21(id + vSeed);
          vec2 s = vec2(0.2 + 0.18 * h, 0.16 + 0.2 * fract(h * 7.0));
          float box = max(abs(f.x) - s.x, abs(f.y) - s.y);
          if (h > 0.62 && rim > 1.0) {
            c = mix(c, body * 2.6, smoothstep(0.02, 0.0, box));
            c += vec3(0.9, 0.14, 0.1) * smoothstep(0.09, 0.0, length(f)) * step(0.5, sin(uTime * 2.0 + h * 40.0)) * 2.0 * alive;
          }
        } else {
          float side = abs(vNormalW.x) > 0.5 ? vWorld.z : vWorld.x, across = abs(vNormalW.x) > 0.5 ? vSize.z : vSize.x;
          float pick = fract(vSeed * 2.3);
          vec2 size = pick < 0.4 ? vec2(0.62, 0.86) : pick < 0.72 ? vec2(1.3, 0.7) : vec2(0.42, 1.25);
          vec2 g = vec2(side, top - vWorld.y) / size, id = floor(g), f = fract(g), w = fwidth(g);
          float h = hash21(id + floor(vSeed * 50.0)), floorOn = hash21(vec2(id.y, vSeed));
          float beat = floor(uTime * 0.16 + h * 20.0);
          float share = 0.2 + 0.36 * fract(vSeed * 9.1) + step(0.86, floorOn) * 0.5;
          float on = step(hash21(id * 1.7 + beat + vSeed), share) * alive;
          float pane = smoothstep(0.0, 0.05 + w.x, f.x - 0.16) * smoothstep(0.0, 0.05 + w.x, 0.86 - f.x) * smoothstep(0.0, 0.05 + w.y, f.y - 0.2) * smoothstep(0.0, 0.05 + w.y, 0.84 - f.y);
          float blur = smoothstep(0.35, 0.9, max(w.x, w.y));
          vec3 glow = tint(mix(fract(vSeed * 4.4), h, 0.45)) * (0.35 + 1.1 * h * h) * (0.55 + 0.5 * f.y);
          c = body * (0.55 + 0.7 * fbm(vec2(side, vWorld.y) * 0.4)) * (0.7 + 0.3 * smoothstep(0.0, 0.1, f.y));
          float mull = smoothstep(0.03 + w.x, 0.0, abs(f.x - 0.51)) * step(0.45, size.x) * (1.0 - blur);
          float slab = smoothstep(0.1, 0.02, f.y) * (1.0 - blur), unit = step(0.9, h) * step(0.3, f.x) * step(f.x, 0.7) * step(0.86, f.y) * (1.0 - blur);
          c += body * (slab * 1.1 + unit * 2.2);
          // Blinds and lamps inside, so no two windows match.
          float blind = step(f.y, 0.2 + 0.55 * fract(h * 13.0)) * step(0.5, fract(h * 29.0));
          glow *= (1.0 - 0.85 * mull) * (1.0 - 0.5 * blind) * (1.0 + 1.3 * smoothstep(0.3, 0.0, distance(f, vec2(0.3 + 0.4 * fract(h * 57.0), 0.4))) * step(0.6, fract(h * 17.0)));
          c += glow * mix(on * pane, share * 0.42 * alive, blur) * step(0.45, top - vWorld.y);
          // Corner tubes and crown lines on a few towers.
          float corner = (0.5 - abs(abs(vNormalW.x) > 0.5 ? vLocal.z : vLocal.x)) * across;
          float style = fract(vSeed * 6.7), cw = fwidth(corner), far = clamp(0.1 / max(cw, 0.001), 0.0, 1.0);
          vec3 tube = tint(fract(vSeed * 8.9) * 0.4 + 0.55);
          c += tube * smoothstep(0.12 + cw, 0.03, corner) * far * step(style, 0.3) * 1.5 * alive;
          c += tube * smoothstep(0.1, 0.02, abs(top - vWorld.y - 0.28)) * step(0.3, style) * step(style, 0.66) * 1.6 * alive;
          c *= 0.35 + 0.65 * smoothstep(0.0, 0.9, corner + 0.35);
        }
        gl_FragColor = vec4(haze(c, vWorld), 1.0);
      }`,
  }), towers.length);
  mesh.geometry.setAttribute("aSeed", new InstancedBufferAttribute(new Float32Array(towers.map((t) => t.seed)), 1));
  const m = new Matrix4();
  towers.forEach((t, i) => mesh.setMatrixAt(i, m.makeScale(t.w, t.top - base, t.d).setPosition(t.x, base, t.z)));
  mesh.frustumCulled = false;

  /* Sky dome with lit cloud, and the streets far below. */
  const sky = new Mesh(new SphereGeometry(260, 32, 20), new ShaderMaterial({
    uniforms: u, side: BackSide, depthWrite: false,
    vertexShader: "varying vec3 vDir; void main(){ vDir = position; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }",
    fragmentShader: /* glsl */ `
      varying vec3 vDir; uniform float uTime; ${NOISE}${HAZE}
      void main() {
        vec3 d = normalize(vDir);
        vec3 c = hazeColor(d.y * 130.0);
        vec2 q = d.xz / (abs(d.y) + 0.22) * 1.3 + uTime * 0.006;
        float n = fbm(q + fbm(q * 1.7));
        float lift = smoothstep(0.38, 0.78, n) * smoothstep(-0.05, 0.15, d.y);
        c += lift * mix(vec3(0.16, 0.05, 0.17), vec3(0.03, 0.09, 0.15), smoothstep(-0.5, 0.6, d.x)) * exp(-max(d.y, 0.0) * 1.6) * (0.8 + uSurge);
        gl_FragColor = vec4(c, 1.0);
      }`,
  }));
  sky.renderOrder = -10;
  const streets = new Mesh(new PlaneGeometry(420, 420).rotateX(-Math.PI / 2).translate(0, -64, -60), new ShaderMaterial({
    uniforms: u,
    vertexShader: "varying vec3 vWorld; void main(){ vec4 w = modelMatrix * vec4(position, 1.0); vWorld = w.xyz; gl_Position = projectionMatrix * viewMatrix * w; }",
    fragmentShader: /* glsl */ `
      varying vec3 vWorld; uniform float uTime, uDark; ${NOISE}${HAZE}
      void main() {
        vec2 q = (vWorld.xz - vec2(0.0, 2.0)) / ${PITCH.toFixed(1)}, f = abs(fract(q) - 0.5);
        float street = max(smoothstep(0.36, 0.42, f.x), smoothstep(0.36, 0.42, f.y));
        vec3 c = mix(vec3(0.03, 0.02, 0.05), vec3(0.9, 0.34, 0.3) * (0.4 + fbm(vWorld.xz * 0.5)), street) * (1.0 - 0.7 * uDark);
        gl_FragColor = vec4(haze(c, vWorld), 1.0);
      }`,
  }));

  /* Traffic: light trails on the street grid and in stacked sky lanes. */
  const count = Math.round(620 * detail), lane = new PlaneGeometry(1, 1), tg = new InstancedBufferGeometry();
  tg.index = lane.index;
  tg.setAttribute("position", lane.getAttribute("position"));
  tg.instanceCount = count;
  const a: number[] = [], b: number[] = [];
  for (let i = 0; i < count; i++) {
    const alongX = r() < 0.45, way = r.sign(), high = r() < 0.6;
    const cross = (Math.floor(r.range(-6, 6)) + 0.5) * PITCH + (alongX ? 2 : 0) + way * r.range(0.6, 1.7);
    const y = high ? r.pick([-10, -17, -26, -36]) + r.range(-0.5, 0.5) : -61;
    a.push(cross, y, r() * 300, way * r.range(9, 17));
    b.push(alongX ? 1 : 0, r.range(0.7, 2.6), way, r());
  }
  tg.setAttribute("aLane", new InstancedBufferAttribute(new Float32Array(a), 4));
  tg.setAttribute("aWay", new InstancedBufferAttribute(new Float32Array(b), 4));
  const traffic = new Mesh(tg, new ShaderMaterial({
    uniforms: u, transparent: true, depthWrite: false, blending: AdditiveBlending, side: DoubleSide,
    vertexShader: /* glsl */ `
      attribute vec4 aLane, aWay; uniform float uRush; varying vec2 vUv; varying vec3 vColor, vWorld; varying float vTail;
      void main() {
        vUv = position.xy + 0.5; vTail = aWay.z > 0.0 ? vUv.x : 1.0 - vUv.x;
        float s = mod(aLane.z + uRush * aLane.w, 300.0) - 170.0;
        vec3 p = aWay.x > 0.5 ? vec3(s + 20.0, aLane.y, aLane.x) : vec3(aLane.x, aLane.y, s - 20.0);
        vec3 dir = aWay.x > 0.5 ? vec3(1.0, 0.0, 0.0) : vec3(0.0, 0.0, 1.0);
        vec4 w = vec4(p, 1.0);
        vec3 side = normalize(cross(dir, cameraPosition - p));
        w.xyz += dir * position.x * (aWay.y * 2.2) + side * position.y * 0.42;
        vWorld = w.xyz;
        // Head lights come toward you, tail lights leave.
        vColor = aWay.z > 0.0 ? vec3(1.0, 0.82, 0.55) : (aWay.w < 0.75 ? vec3(1.0, 0.16, 0.12) : vec3(0.2, 0.8, 1.0));
        gl_Position = projectionMatrix * viewMatrix * w;
      }`,
    fragmentShader: /* glsl */ `
      varying vec2 vUv; varying vec3 vColor, vWorld; varying float vTail;
      void main() {
        float y = abs(vUv.y - 0.5) * 2.0;
        float head = exp(-pow((vTail - 0.92) * 14.0, 2.0)) * exp(-y * y * 5.0);
        float tail = pow(vTail, 2.2) * exp(-y * y * 26.0) * step(vTail, 0.95);
        float d = distance(vWorld, cameraPosition);
        gl_FragColor = vec4(vColor * (head * 2.6 + tail * 1.5) * exp(-pow(d * 0.0085, 1.6)), 1.0);
      }`,
  }));
  traffic.frustumCulled = false;
  traffic.renderOrder = 4;
  return { mesh, sky, streets, traffic, signs };
}

/** Slanted streaks that wrap around the camera's view. */
export function buildRain(u: CityUniforms, count: number) {
  const r = rng(91), line = new PlaneGeometry(1, 1), g = new InstancedBufferGeometry();
  g.index = line.index;
  g.setAttribute("position", line.getAttribute("position"));
  g.instanceCount = count;
  g.setAttribute("aDrop", new InstancedBufferAttribute(new Float32Array(Array.from({ length: count }, () => [r(), r(), r(), r()]).flat()), 4));
  const m = new Mesh(g, new ShaderMaterial({
    uniforms: u, transparent: true, depthWrite: false, blending: AdditiveBlending, side: DoubleSide,
    vertexShader: /* glsl */ `
      attribute vec4 aDrop; uniform float uTime; varying vec2 vUv; varying float vA;
      void main() {
        vUv = position.xy + 0.5;
        vec3 box = vec3(30.0, 16.0, 30.0);
        vec3 p = vec3(aDrop.x, fract(aDrop.y - uTime * (1.05 + aDrop.w * 0.4)), aDrop.z) * box - vec3(15.0, 1.2, 19.0);
        p.x -= p.y * 0.09;
        vec3 dir = normalize(vec3(-0.09, 1.0, 0.02));
        vec3 side = normalize(cross(dir, cameraPosition - p));
        float d = distance(p, cameraPosition);
        vA = smoothstep(3.0, 7.0, d) * (0.35 + 0.65 * aDrop.w);
        p += dir * position.y * (0.55 + aDrop.w * 0.6) + side * position.x * 0.016;
        gl_Position = projectionMatrix * viewMatrix * vec4(p, 1.0);
      }`,
    fragmentShader: "varying vec2 vUv; varying float vA; void main(){ float x = max(0.0, 1.0 - abs(vUv.x - 0.5) * 2.0); gl_FragColor = vec4(vec3(0.36, 0.52, 0.72) * x * smoothstep(0.0, 0.7, vUv.y) * smoothstep(1.0, 0.9, vUv.y) * vA * 0.3, 1.0); }",
  }));
  m.frustumCulled = false;
  m.renderOrder = 22;
  return m;
}
