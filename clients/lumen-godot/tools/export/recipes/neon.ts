// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  HalfFloatType, InstancedBufferAttribute, InstancedMesh, Matrix4, Mesh, NearestFilter, PlaneGeometry, Quaternion, RGBAFormat,
  ShaderMaterial, Vector3, WebGLRenderTarget, type Object3D, type Texture, type WebGLRenderer,
} from "three";
import { FullScreenQuad } from "three/addons/postprocessing/Pass.js";
import type { Battlefield } from "@lumen/contracts";
import type { Recipe } from "../page";

// After `export.mjs neon`:
// 1. godot --headless --path . --import, then node tools/export/link.mjs battlefields/neon.
// 2. In the import settings: skyline.exr is a Cubemap (6x1, mipmaps); deck_relief, deck_lines and glyphs are
//    lossless; deck_albedo has high quality. `git diff` shows what link.mjs reset. Import again.
// 3. xvfb-run -a godot --path . --audio-driver Dummy --script res://tools/export/instances.gd --
//    res://battlefields/neon/models/city.glb Towers=_ASEED Signs=_ALOOK,_ATINT Halos=_ALOOK
//    This writes the .multimesh files. Delete city.glb and city.glb.import afterwards.

// In the order in which the web version builds them. A material keeps the first name it gets.
const CANS = Array.from({ length: 6 }, (_, i) => "Can" + i), LANTERNS = Array.from({ length: 5 }, (_, i) => "Lantern" + i);
const ORDER: [string, string?][] = [
  ["Sky"], ["Streets"], ["Towers", "towers"], ["Traffic"], ["Signs", "signs"], ["Fish", "fish"], ["GiantFish", "fish"],
  ["Sign0", "paint"], ["Sign1"], ["Sign2"], ["Body"], ["Head"], ["Eyes"], ...CANS.map((n): [string] => [n]),
  ["Drone"], ["Rotor0"], ["Rotor1"], ["Rotor2"], ["Rotor3"], ["Cone", "cone"], ["Lid"], ["Blades"], ["Tank"], ...LANTERNS.map((n): [string] => [n]),
  ["Deck", "deck"], ["Hull"], ["Halos", "halos"], ["Particles"], ["Rain"], ["Bolt"],
];

/** The quads that a shader places become ordinary instances with one or two sets of four numbers. */
function instances(quads: Mesh, place: (get: Get, m: Matrix4) => void, extra: Record<string, (get: Get) => number[]>) {
  const a = quads.geometry.attributes, count = (quads.geometry as unknown as { instanceCount: number }).instanceCount;
  const many = new InstancedMesh(new PlaneGeometry(1, 1), quads.material as ShaderMaterial, count), m = new Matrix4();
  const at = (i: number): Get => (name, k) => a[name].getComponent(i, k);
  for (let i = 0; i < count; i++) { place(at(i), m); many.setMatrixAt(i, m); }
  for (const [name, values] of Object.entries(extra))
    many.geometry.setAttribute(name, new InstancedBufferAttribute(new Float32Array(Array.from({ length: count }, (_, i) => values(at(i))).flat()), 4));
  const parent = quads.parent!;
  parent.children[parent.children.indexOf(quads)] = many;
  many.parent = parent;
}
type Get = (name: string, k: number) => number;

/** Seven bits of precision are plenty for blurred lights, and make a small file. */
const SHORT = "vec4(floor(t.rgb * exp2(6.0 - floor(log2(max(t.rgb, 1e-4)))) + 0.5) / exp2(6.0 - floor(log2(max(t.rgb, 1e-4)))), 1.0)";

/** The six sides of the baked skyline in a row, in Godot's order. Its shader never reads the sharpest level of the web version. */
function sides(cube: Texture): Texture {
  const renderer = (window as unknown as { lab: { stage: { renderer: WebGLRenderer } } }).lab.stage.renderer, size = 256;
  const target = new WebGLRenderTarget(size * 6, size, { type: HalfFloatType, format: RGBAFormat, minFilter: NearestFilter, magFilter: NearestFilter, depthBuffer: false });
  const quad = new FullScreenQuad(new ShaderMaterial({
    depthTest: false, depthWrite: false, toneMapped: false, uniforms: { map: { value: cube } },
    vertexShader: "varying vec2 at; void main() { at = uv; gl_Position = vec4(position.xy, 0.0, 1.0); }",
    fragmentShader: `varying vec2 at; uniform samplerCube map;
      void main() {
        float side = floor(at.x * 6.0), s = fract(at.x * 6.0) * 2.0 - 1.0, v = at.y * 2.0 - 1.0;
        vec3 d = side < 0.5 ? vec3(1.0, -v, -s) : side < 1.5 ? vec3(-1.0, -v, s) : side < 2.5 ? vec3(s, 1.0, v)
          : side < 3.5 ? vec3(s, -1.0, -v) : side < 4.5 ? vec3(s, -v, 1.0) : vec3(-s, -v, -1.0);
        vec4 t = textureLod(map, d, 1.0);
        gl_FragColor = ${SHORT};
      }`,
  }));
  renderer.setRenderTarget(target);
  quad.render(renderer);
  renderer.setRenderTarget(null);
  return target.texture;
}

export default {
  prepare(made) {
    const quads: Mesh[] = [];
    (made as Battlefield).group.traverse((o) => {
      const { aAt, glow } = (o as Mesh).geometry?.attributes ?? {};
      if (aAt) quads.push(o as Mesh);
      // Glow up to 8 and channels up to 32 fit into 0..1, which takes half the space.
      if (glow) for (let i = 0; i < glow.count; i++) glow.setXYZW(i, glow.getX(i) / 8, glow.getY(i) / 8, glow.getZ(i) / 8, glow.getW(i) / 32);
    });
    const [signs, halos] = quads, p = new Vector3(), q = new Quaternion(), s = new Vector3();
    instances(signs, (g, m) => m.compose(p.set(g("aAt", 0), g("aAt", 1), g("aAt", 2)), q.set(g("aTurn", 0), g("aTurn", 1), g("aTurn", 2), g("aTurn", 3)), s.set(g("aShape", 0), g("aShape", 1), 1)), {
      aLook: (g) => [g("aShape", 2), g("aShape", 3), g("aSeed", 0), g("aColor", 3)],
      aTint: (g) => [g("aColor", 0), g("aColor", 1), g("aColor", 2), 1],
    });
    instances(halos, (g, m) => m.makeScale(g("aAt", 3), g("aAt", 3), g("aAt", 3)).setPosition(g("aAt", 0), g("aAt", 1), g("aAt", 2)), {
      aLook: (g) => [0, 1, 2, 3].map((k) => g("aColor", k)),
    });
  },
  name(_root: Object3D, drawables: Mesh[]) {
    if (drawables.length !== ORDER.length) throw new Error(`Expected ${ORDER.length} meshes, found ${drawables.length}. Update recipes/neon.ts.`);
    drawables.forEach((d, i) => {
      const [name, material] = ORDER[i];
      d.name = name;
      if (material && !Array.isArray(d.material)) d.material.name = material;
    });
    const parent = (name: string, group: string) => { drawables.find((d) => d.name === name)!.parent!.name = group; };
    parent("Sign0", "SignLeft");
    parent("Sign1", "SignRight");
    parent("Sign2", "SignSmall");
    parent("Body", "Robot");
    parent("Head", "Neck");
    parent("Eyes", "Gaze");
    parent("Drone", "Courier");
    parent("Lid", "Hinge");
    parent("Tank", "Sway");
    LANTERNS.forEach((n, i) => parent(n, "Hang" + i));
  },
  // Metal and roughness, then the color of the glow and its channel.
  order: ["surf", "glow", "uv"],
  models: [
    { file: "models/deck", nodes: ["Deck", "Hull"] },
    { file: "models/city", nodes: ["Towers", "Signs", "Halos"] },
    { file: "models/fish", nodes: ["Fish"], centre: true },
    { file: "models/sign_left", nodes: ["SignLeft"], centre: true },
    { file: "models/sign_right", nodes: ["SignRight"], centre: true },
    { file: "models/sign_small", nodes: ["SignSmall"], centre: true },
    { file: "models/robot", nodes: ["Robot"], centre: true },
    { file: "models/cans", nodes: CANS },
    { file: "models/drone", nodes: ["Courier"], centre: true },
    { file: "models/lid", nodes: ["Hinge"], centre: true },
    { file: "models/blades", nodes: ["Blades"], centre: true },
    { file: "models/tank", nodes: ["Sway"], centre: true },
    ...LANTERNS.map((_, i) => ({ file: "models/lantern" + i, nodes: ["Hang" + i], centre: true })),
  ],
  pictures(found, uniforms) {
    const u = uniforms("deck");
    return [
      { file: "textures/environment", texture: found.get("environment")!, swizzle: SHORT },
      { file: "textures/skyline", texture: sides(u.uCity.value) },
      { file: "textures/glyphs", texture: uniforms("signs").uAtlas.value, swizzle: "vec4(t.rg, 0.0, 1.0)", channels: 3 },
      // Square roots of the color, as the web version stores them.
      { file: "textures/deck_albedo", texture: u.uAlbedo.value, format: "webp", quality: 0.86 },
      // Slope x, slope y, standing water, rounded to 3 and 8 of 255. Quality 1 loses nothing more.
      { file: "textures/deck_relief", texture: u.uRelief.value, format: "webp", quality: 1, swizzle: "vec4((floor((t.rg * 255.0 - 128.0) / 3.0 + 0.5) * 3.0 + 128.0) / 255.0, floor(t.b * 255.0 / 8.0 + 0.5) * 8.0 / 255.0, 1.0)" },
      { file: "textures/deck_lines", texture: u.uRelief.value, swizzle: "vec4(t.aaa, 1.0)", channels: 1 },
      { file: "textures/deck_rough", texture: u.uAlbedo.value, format: "webp", quality: 0.6, swizzle: "vec4(t.aaa, 1.0)" },
    ];
  },
} satisfies Recipe;
