// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// The half of the exporter that runs in the browser. It builds a place or a companion with the web
// version's own code, turns every mesh into plain glTF data and reads the baked textures back.
import {
  BufferAttribute, BufferGeometry, Color, DataTexture, FloatType, GLSL3, HalfFloatType, InstancedMesh, Material, Matrix4, Mesh,
  MeshStandardMaterial, NearestFilter, Object3D, Quaternion, RGBAFormat, Scene, ShaderChunk, ShaderMaterial, SkinnedMesh, SRGBColorSpace,
  UnsignedByteType, Vector3, WebGLRenderTarget, type InterleavedBufferAttribute, type IUniform, type Texture, type WebGLRenderer,
} from "three";
import { EXRExporter } from "three/addons/exporters/EXRExporter.js";
import { GLTFExporter } from "three/addons/exporters/GLTFExporter.js";
import { FullScreenQuad } from "three/addons/postprocessing/Pass.js";
import { mergeVertices } from "three/addons/utils/BufferGeometryUtils.js";
import type { Battlefield, Companion, Sound } from "@lumen/contracts";
import type { Lab } from "@lumen/lab/main";

declare global {
  function save(path: string, base64: string): Promise<void>;
  function savePng(path: string, width: number, height: number, channels: number, base64: string): Promise<void>;
}
type Drawable = Mesh & { isInstancedMesh?: boolean; isSkinnedMesh?: boolean; count?: number };

export interface Model {
  /** File below the output folder, without the extension. */
  file: string;
  /** Names of the objects to include, with everything below them. */
  nodes: string[];
  /** The first node becomes the origin of the file. Where it stood is reported in the manifest. */
  centre?: boolean;
}
export interface Picture {
  file: string;
  texture: Texture;
  /** How the picture is stored. PNG keeps the numbers, "webp" is lossy and opaque. */
  format?: "png" | "webp";
  quality?: number;
  /** GLSL that picks what is written from `vec4 t`, the texel at `vec2 uv`. Default "t". */
  swizzle?: string;
  /** More textures for the swizzle: more0, more1, ... */
  more?: Texture[];
  channels?: 1 | 3 | 4;
  scale?: number;
}
export interface Recipe {
  /** Brings what was built into the state to export, for example a broken urn. */
  prepare?(made: Battlefield | Companion): void;
  /** Gives names to objects and materials. Objects without a name are called after their material. */
  name?(root: Object3D, drawables: Drawable[]): void;
  /** Moves one component (0..1) of an attribute into the alpha of the vertex color, to save space. */
  alpha?: Record<string, number>;
  /** Extra attributes that take the first texture coordinates. Default: uv, aSurf, aMask. */
  order?: string[];
  /** Default: one file with everything. */
  models?: Model[];
  /** Picks among the textures that the materials use. Default: all of them as PNG. */
  pictures?(found: Map<string, Texture>, uniforms: (material: string) => Record<string, IUniform>): Picture[];
  /** More files to write, as text by path below the output folder. */
  files?(made: Battlefield | Companion): Record<string, string>;
}

export async function run(kind: string, id: string, recipePath: string | null, list: boolean): Promise<string[]> {
  const { stage } = (window as unknown as { lab: { stage: Lab["stage"] } }).lab;
  const sound = { unlock: async () => {}, scene() {}, intensity() {}, volumes() {}, pause() {}, sfx() {} };
  const lines: string[] = [], recipe: Recipe = recipePath ? (await import(/* @vite-ignore */ recipePath)).default : {};
  // A literal prefix lets the server find the module.
  const made: Battlefield | Companion = await (await import(/* @vite-ignore */ `/src/${kind}/${id}.ts`)).info.load(stage, sound as Sound), root = made.group;
  root.name ||= id;
  // One frame of its own clock puts everything in its place.
  made.update(1 / 60, 1 / 60);
  recipe.prepare?.(made);
  alpha = recipe.alpha ?? {};
  order = recipe.order ?? ["uv", "aSurf", "aMask"];
  root.updateMatrixWorld(true);
  const drawables: Drawable[] = [];
  root.traverse((o) => { if ((o as Mesh).geometry && !hidden(o as Mesh)) drawables.push(o as Drawable); });
  recipe.name?.(root, drawables);
  nameMaterials(drawables);
  nameObjects(root, drawables);
  if (list) {
    root.traverse((o) => {
      const i = drawables.indexOf(o as Drawable), depth = path(o).length - path(root).length;
      if (i >= 0 || o.children.length) lines.push(`${"  ".repeat(depth)}${i >= 0 ? "#" + i : "group"} ${o.name}${i >= 0 ? "  " + describe(o as Drawable) : ""}`);
    });
    return lines;
  }

  const manifest: Record<string, unknown> = { id, kind };
  const shaders = new Map<string, Record<string, IUniform>>();
  for (const d of drawables) for (const m of materials(d)) if (isCustom(m)) shaders.set(m.name, uniformsOf(m));
  const models: Model[] = recipe.models ?? [{ file: "models/" + id, nodes: [root.name] }];
  manifest.models = Object.fromEntries(await Promise.all(models.map(async (m) => [m.file, await exportModel(root, m)])));

  const found = new Map<string, Texture>();
  for (const [name, uniforms] of shaders) for (const [key, u] of Object.entries(uniforms)) if ((u.value as Texture)?.isTexture && ![...found.values()].includes(u.value)) found.set(`${name}.${key}`, u.value);
  for (const d of drawables) for (const m of materials(d)) { const env = (m as MeshStandardMaterial).envMap; if (env && ![...found.values()].includes(env)) found.set("environment", env); }
  const pictures = recipe.pictures?.(found, (m) => shaders.get(m) ?? {}) ?? [...found].map(([name, texture]): Picture => ({ file: "textures/" + name.replace(".", "_"), texture }));
  manifest.textures = [];
  for (const p of pictures) (manifest.textures as unknown[]).push(await savePicture(stage.renderer, p));

  manifest.shaderMaterials = Object.fromEntries([...shaders].map(([name, uniforms]) => [name, Object.fromEntries(Object.entries(uniforms).map(([k, u]) => [k, plain(u.value)]))]));
  await save(`${id}.export.json`, base64(new TextEncoder().encode(JSON.stringify(manifest, null, 1))));
  for (const [path, text] of Object.entries(recipe.files?.(made) ?? {})) await save(path, base64(new TextEncoder().encode(text)));
  for (const m of shaders.keys()) lines.push("needs a hand-ported shader: " + m);
  return lines;
}

/* ------------------------------------------------------------- naming --- */

const materials = (m: Mesh): Material[] => (Array.isArray(m.material) ? m.material : [m.material]);
/** Click targets are invisible spheres, and clouds of points are rebuilt as particles in Godot. */
const hidden = (m: Mesh) => (m as { isPoints?: boolean }).isPoints || materials(m).every((x) => x.visible === false);
const path = (o: Object3D | null): Object3D[] => (o ? [...path(o.parent), o] : []);
const isCustom = (m: Material) => (m as ShaderMaterial).isShaderMaterial || m.onBeforeCompile !== Material.prototype.onBeforeCompile;

function nameMaterials(drawables: Drawable[]) {
  const taken = new Set<string>();
  for (const d of drawables) for (const m of materials(d)) {
    if (taken.has(m.name)) continue;
    // Many of the web version's materials already say what they are in their cache key.
    const key = isCustom(m) && !(m as ShaderMaterial).isShaderMaterial ? m.customProgramCacheKey().split(/[\s#(]/)[0] : "";
    const base = m.name || key.replace(/[^\w-]/g, "").slice(0, 40) || ((m as ShaderMaterial).isShaderMaterial ? "shader" : "plain");
    let name = base;
    for (let i = 2; taken.has(name); i++) name = `${base}_${i}`;
    taken.add((m.name = name));
  }
}
function nameObjects(root: Object3D, drawables: Drawable[]) {
  const taken = new Set<string>();
  root.traverse((o) => {
    const base = o.name || (drawables.includes(o as Drawable) ? materials(o as Mesh)[0].name : "group");
    let name = base;
    for (let i = 2; taken.has(name); i++) name = `${base}_${i}`;
    taken.add((o.name = name));
  });
}
function describe(d: Drawable) {
  const g = d.geometry, count = (g.index?.count ?? g.attributes.position.count) / 3;
  const extra = Object.entries(g.attributes).map(([k, a]) => `${k}${a.itemSize}${(a as { isInstancedBufferAttribute?: boolean }).isInstancedBufferAttribute ? "*" : ""}`).join(" ");
  return `[${materials(d).map((m) => m.name + (isCustom(m) ? "!" : "")).join(",")}] ${Math.round(count)} triangles${d.isInstancedMesh ? " x" + d.count : ""}${d.isSkinnedMesh ? " skinned" : ""}  ${extra}`;
}

/* ------------------------------------------------------------- models --- */

type Channels = Record<string, string>;
interface Report { place?: object; nodes: Record<string, unknown>[]; triangles: number }

async function exportModel(root: Object3D, model: Model): Promise<Report> {
  const holder = new Scene(), report: Report = { nodes: [], triangles: 0 }, twins = new Map<Object3D, Object3D>(), origin = new Matrix4();
  holder.name = model.file.split("/").pop()!;
  model.nodes.forEach((name, i) => {
    const from = root.name === name ? root : root.getObjectByName(name);
    if (!from) throw new Error(`No object "${name}". Run with --list.`);
    const copy = twin(from, report, twins);
    if (model.centre) {
      if (i === 0) {
        origin.copy(from.matrixWorld).invert();
        report.place = { position: from.position.toArray(), quaternion: from.quaternion.toArray(), scale: from.scale.toArray() };
      }
      origin.clone().multiply(from.matrixWorld).decompose(copy.position, copy.quaternion, copy.scale);
    }
    holder.add(copy);
  });
  // Skins point to the copies of their bones.
  for (const [from, to] of twins) if ((from as SkinnedMesh).isSkinnedMesh) {
    const a = from as SkinnedMesh, b = to as SkinnedMesh, skeleton = a.skeleton.clone();
    skeleton.bones = a.skeleton.bones.map((bone) => twins.get(bone) as typeof bone);
    if (skeleton.bones.includes(undefined!)) throw new Error(a.name + ": include the bones in the same file");
    b.bind(skeleton, a.bindMatrix.clone());
  }
  holder.updateMatrixWorld(true);
  const exporter = new GLTFExporter();
  exporter.register((writer) => new Instances(writer as unknown as Writer));
  const glb = (await exporter.parseAsync(holder, { binary: true, onlyVisible: false })) as ArrayBuffer;
  await save(model.file + ".glb", base64(new Uint8Array(glb)));
  return report;
}

/** A copy that holds only what glTF can say. */
function twin(from: Object3D, report: Report, twins: Map<Object3D, Object3D>): Object3D {
  const source = from as Drawable;
  let to: Object3D;
  if (source.geometry && hidden(source)) to = new Object3D();
  else if (source.geometry) {
    const { geometry, channels, instanced } = flatten(source.geometry), material = materials(source).map(plainMaterial);
    const one = Array.isArray(source.material) ? material : material[0];
    if (source.isInstancedMesh || instanced) {
      const many = source as unknown as InstancedMesh, count = source.isInstancedMesh ? many.count : (source.geometry as BufferGeometry & { instanceCount: number }).instanceCount;
      const mesh = new Mesh(geometry, one);
      mesh.userData = {};
      crowds.set(mesh, { matrices: source.isInstancedMesh ? many : null, extra: instanced ?? {}, count });
      to = mesh;
    } else if (source.isSkinnedMesh) to = new SkinnedMesh(geometry, one);
    else to = new Mesh(geometry, one);
    const triangles = (geometry.index?.count ?? geometry.attributes.position.count) / 3;
    report.triangles += triangles * (crowds.get(to)?.count ?? 1);
    report.nodes.push({ name: from.name, materials: material.map((m) => m.name), vertices: geometry.attributes.position.count, triangles, instances: crowds.get(to)?.count, channels, castShadow: from.castShadow, receiveShadow: from.receiveShadow, renderOrder: from.renderOrder || undefined });
  } else {
    // Bones stay bones, everything else is a plain node. Lights are set up in the scene by hand.
    to = (from as { isBone?: boolean }).isBone ? from.clone(false) : new Object3D();
    report.nodes.push({ name: from.name });
  }
  to.name = from.name;
  to.position.copy(from.position);
  to.quaternion.copy(from.quaternion);
  to.scale.copy(from.scale);
  twins.set(from, to);
  for (const child of from.children) if (!(child as Mesh).geometry || !hidden(child as Mesh) || child.children.length) to.add(twin(child, report, twins));
  return to;
}

const plains = new Map<Material, Material>();
function plainMaterial(m: Material): Material {
  let p = plains.get(m);
  if (p) return p;
  const s = m as MeshStandardMaterial;
  if (isCustom(m) || !s.isMeshStandardMaterial) {
    p = new MeshStandardMaterial({ side: m.side, transparent: m.transparent, roughness: s.roughness ?? 1, metalness: s.metalness ?? 0 });
    if (s.color) (p as MeshStandardMaterial).color.copy(s.color);
  } else {
    p = s.clone();
    (p as MeshStandardMaterial).envMap = null;
  }
  p.name = m.name;
  // glTF multiplies by vertex colors when they are there. Godot decides in the material.
  plains.set(m, p);
  return p;
}

let alpha: Record<string, number> = {}, order: string[] = [];
/**
 * Positions as floats, normals and colors in few bytes, and every attribute that glTF has no name
 * for as texture coordinates: each starts at the next free pair. Vertex colors are stored sRGB
 * encoded, because Godot keeps 8 bits per channel and dark colors would show steps.
 */
function flatten(source: BufferGeometry): { geometry: BufferGeometry; channels: Channels; instanced?: Record<string, BufferAttribute> } {
  let g = new BufferGeometry();
  const channels: Channels = {}, instanced: Record<string, BufferAttribute> = {};
  if (source.index) g.setIndex(source.index.clone());
  const count = source.attributes.position.count, c = new Color();
  let pair = 0;
  const texcoord = (name: string, values: (i: number, k: number) => number, size: number) => {
    const from = pair;
    for (let k = 0; k < size; k += 2) {
      const data = new Float32Array(count * 2);
      for (let i = 0; i < count; i++) { data[i * 2] = values(i, k); data[i * 2 + 1] = k + 1 < size ? values(i, k + 1) : 0; }
      const unit = data.every((v) => v >= 0 && v <= 1);
      g.setAttribute("TEXCOORD_" + pair++, unit ? new BufferAttribute(new Uint16Array(data.map((v) => Math.round(v * 65535))), 2, true) : new BufferAttribute(data, 2));
    }
    channels[name] = `TEXCOORD_${from}` + (pair - 1 > from ? `..${pair - 1}` : "");
  };
  const packed = Object.keys(alpha).find((name) => source.attributes[name] && source.attributes.color);
  // The same attributes land in the same channels in every mesh of one material.
  const rank = (name: string) => (order.indexOf(name) + 1 || 99);
  const names = Object.keys(source.attributes).sort((a, b) => rank(a) - rank(b));
  for (const name of names) {
    const a = source.attributes[name] as BufferAttribute | InterleavedBufferAttribute, get = (i: number, k: number) => a.getComponent(i, k);
    if ((a as { isInstancedBufferAttribute?: boolean }).isInstancedBufferAttribute) instanced[name] = a as BufferAttribute;
    else if (name === "position") g.setAttribute(name, new BufferAttribute(Float32Array.from({ length: count * 3 }, (_, i) => get(Math.floor(i / 3), i % 3)), 3));
    else if (name === "normal" || name === "tangent") {
      // One byte is enough for rough scenery. Skinned characters are smooth and seen up close.
      const n = a.itemSize, fine = name === "normal" && source.attributes.skinIndex, Type = fine ? Int16Array : Int8Array, top = fine ? 32767 : 127;
      g.setAttribute(name, new BufferAttribute(Type.from({ length: count * n }, (_, i) => Math.round(Math.max(-1, Math.min(1, get(Math.floor(i / n), i % n))) * top)), n, true));
    } else if (name === "color") {
      const data = new Uint8Array(count * 4).fill(255);
      let top = 1;
      for (let i = 0; i < count; i++) top = Math.max(top, get(i, 0), get(i, 1), get(i, 2));
      for (let i = 0; i < count; i++) {
        c.setRGB(get(i, 0) / top, get(i, 1) / top, get(i, 2) / top).convertLinearToSRGB();
        data.set([c.r * 255 + 0.5, c.g * 255 + 0.5, c.b * 255 + 0.5], i * 4);
        if (packed) data[i * 4 + 3] = Math.min(1, source.attributes[packed].getComponent(i, alpha[packed])) * 255 + 0.5;
        else if (a.itemSize > 3) data[i * 4 + 3] = get(i, 3) * 255 + 0.5;
      }
      if (packed) channels[`${packed}.${"xyzw"[alpha[packed]]}`] = "COLOR_0 alpha";
      g.setAttribute(name, new BufferAttribute(data, 4, true));
      channels[name] = "COLOR_0, sRGB encoded" + (top > 1.004 ? `, divided by ${top.toFixed(4)}` : "");
    } else if (name === "skinIndex" || name === "skinWeight") g.setAttribute(name, (a as BufferAttribute).clone());
    else if (name === packed) {
      const rest = [0, 1, 2, 3].filter((k) => k < a.itemSize && k !== alpha[name]);
      texcoord(name + "." + rest.map((k) => "xyzw"[k]).join(""), (i, k) => get(i, rest[k]), rest.length);
    } else texcoord(name, get, a.itemSize);
  }
  if (pair > 8) throw new Error("More than 16 extra numbers per vertex: " + names.join(" "));
  // Trailing channels that are zero everywhere cost nothing: Godot reads a missing one as zero.
  while (pair > 0 && (g.attributes["TEXCOORD_" + (pair - 1)].array as Float32Array).every((v) => v === 0)) g.deleteAttribute("TEXCOORD_" + --pair);
  for (const [name, m] of Object.entries(source.morphAttributes)) g.morphAttributes[name as "position"] = m.map((x) => x.clone()) as BufferAttribute[];
  g.morphTargetsRelative = source.morphTargetsRelative;
  if (!Object.keys(source.morphAttributes).length) g = mergeVertices(g, 1e-5);
  if (g.index && g.attributes.position.count < 65535) g.setIndex(new BufferAttribute(Uint16Array.from(g.index.array), 1));
  return { geometry: g, channels, instanced: Object.keys(instanced).length ? instanced : undefined };
}

/* ---------------------------------------------------------- instances --- */

interface Writer { processAccessor(a: BufferAttribute): number; extensionsUsed: Record<string, boolean> }
const crowds = new WeakMap<Object3D, { matrices: InstancedMesh | null; extra: Record<string, BufferAttribute>; count: number }>();

/** EXT_mesh_gpu_instancing, with the instanced attributes of the web version as _NAME. */
class Instances {
  readonly name = "EXT_mesh_gpu_instancing";
  constructor(private writer: Writer) {}
  writeNode(object: Object3D, node: { extensions?: Record<string, unknown> }) {
    const crowd = crowds.get(object);
    if (!crowd) return;
    const { count, matrices, extra } = crowd, attributes: Record<string, number> = {};
    const add = (name: string, size: number, fill: (i: number) => ArrayLike<number>) => {
      const data = new Float32Array(count * size);
      for (let i = 0; i < count; i++) data.set(fill(i), i * size);
      attributes[name] = this.writer.processAccessor(new BufferAttribute(data, size));
    };
    if (matrices) {
      const m = matrices.matrixWorld.clone(), p = new Vector3(), q = new Quaternion(), s = new Vector3(), c = new Color();
      const read = (i: number) => { matrices.getMatrixAt(i, m); m.decompose(p, q, s); };
      add("TRANSLATION", 3, (i) => (read(i), p.toArray()));
      add("ROTATION", 4, (i) => (read(i), q.toArray()));
      add("SCALE", 3, (i) => (read(i), s.toArray()));
      if (matrices.instanceColor) add("_COLOR_0", 3, (i) => (matrices.getColorAt(i, c), c.toArray()));
    }
    for (const [name, a] of Object.entries(extra)) add("_" + name.toUpperCase(), a.itemSize, (i) => Array.from({ length: a.itemSize }, (_, k) => a.getComponent(i, k)));
    (node.extensions ??= {})[this.name] = { attributes };
    this.writer.extensionsUsed[this.name] = true;
  }
}

/* ----------------------------------------------- materials and textures --- */

/** The uniforms of a patched or hand-written material. */
function uniformsOf(m: Material): Record<string, IUniform> {
  if ((m as ShaderMaterial).isShaderMaterial) return (m as ShaderMaterial).uniforms;
  // A patch replaces includes in these two strings, so hand it the originals' names.
  const chunks = Object.keys(ShaderChunk).map((k) => `#include <${k}>`).join("\n"), shader = { uniforms: {}, vertexShader: chunks, fragmentShader: chunks, defines: {} };
  m.onBeforeCompile(shader as never, null as never);
  return shader.uniforms;
}
function plain(v: unknown): unknown {
  if (Array.isArray(v)) return v.map(plain);
  const t = v as Texture;
  if (t?.isTexture) return { texture: t.name || t.uuid.slice(0, 8), size: [t.image?.width, t.image?.height], cube: !!(t as { isCubeTexture?: boolean }).isCubeTexture };
  if (v instanceof Color) return { linear: v.toArray(), srgb: "#" + v.getHexString() };
  return (v as { toArray?(): number[] })?.toArray?.() ?? v;
}

async function savePicture(renderer: WebGLRenderer, p: Picture): Promise<Record<string, unknown>> {
  const { texture: t } = p, cube = (t as { isCubeTexture?: boolean }).isCubeTexture, size = t.image as { width: number; height: number };
  const hdr = cube || t.type === HalfFloatType || t.type === FloatType, scale = p.scale ?? 1;
  // Prefiltered reflections become rows of a panorama, one per mip level, sharpest at the top.
  // The generator of reflections stops at the level for roughness 1.
  const LEVELS = cube ? t.mipmaps!.length : 1;
  const width = Math.round((cube ? 256 : size.width) * scale), height = Math.round((cube ? 128 * LEVELS : size.height) * scale);
  const target = new WebGLRenderTarget(width, height, { type: hdr ? FloatType : UnsignedByteType, minFilter: NearestFilter, magFilter: NearestFilter, depthBuffer: false });
  const quad = new FullScreenQuad(new ShaderMaterial({
    glslVersion: GLSL3, depthTest: false, depthWrite: false, toneMapped: false, uniforms: { map: { value: t }, ...Object.fromEntries((p.more ?? []).map((m, i) => ["more" + i, { value: m }])) },
    vertexShader: "out vec2 at; void main() { at = uv; gl_Position = vec4(position.xy, 0.0, 1.0); }",
    // The first row is v = 0, so coordinates of the web version work unchanged in Godot. Skies start at the top.
    fragmentShader: `precision highp float; in vec2 at; out vec4 color; uniform highp ${cube ? "samplerCube" : "sampler2D"} map; ${(p.more ?? []).map((_, i) => `uniform sampler2D more${i};`).join(" ")}
      vec3 encode(vec3 c) { return mix(c * 12.92, 1.055 * pow(max(c, 0.0), vec3(1.0 / 2.4)) - 0.055, step(0.0031308, c)); }
      void main() {
        vec2 uv = at;
        ${cube ? `float row = uv.y * ${LEVELS}.0, level = floor(row), a = (uv.x - 0.5) * 6.28318531, b = (0.5 - fract(row)) * 3.14159265;
        vec4 t = textureLod(map, vec3(sin(a) * cos(b), sin(b), -cos(a) * cos(b)), level);` : "vec4 t = textureLod(map, uv, 0.0);"}
        ${t.colorSpace === SRGBColorSpace ? "t.rgb = encode(t.rgb);" : ""}
        color = ${p.swizzle ?? "t"};
      }`,
  }));
  const before = renderer.getRenderTarget();
  renderer.setRenderTarget(target);
  quad.render(renderer);
  renderer.setRenderTarget(before);
  const pixels = hdr ? new Float32Array(width * height * 4) : new Uint8Array(width * height * 4);
  await renderer.readRenderTargetPixelsAsync(target, 0, 0, width, height, pixels);
  target.dispose();
  quad.dispose();
  const report = { file: p.file, width, height, srgb: t.colorSpace === SRGBColorSpace, levels: cube ? LEVELS : undefined };
  if (hdr) {
    // The first row is the bottom one for this writer.
    const flipped = new Float32Array(pixels.length);
    for (let y = 0; y < height; y++) flipped.set((pixels as Float32Array).subarray(y * width * 4, (y + 1) * width * 4), (height - 1 - y) * width * 4);
    const data = new DataTexture(flipped, width, height, RGBAFormat, FloatType);
    await save(p.file + ".exr", base64(await new EXRExporter().parse(data, { type: HalfFloatType })));
  } else if (p.format === "webp") {
    const canvas = new OffscreenCanvas(width, height), rgba = new Uint8ClampedArray(pixels);
    for (let i = 3; i < rgba.length; i += 4) rgba[i] = 255;
    canvas.getContext("2d")!.putImageData(new ImageData(rgba, width, height), 0, 0);
    await save(p.file + ".webp", base64(new Uint8Array(await (await canvas.convertToBlob({ type: "image/webp", quality: p.quality ?? 0.9 })).arrayBuffer())));
  } else {
    let channels = p.channels ?? 4;
    if (!p.channels && (pixels as Uint8Array).every((v, i) => i % 4 !== 3 || v === 255)) channels = 3;
    const kept = new Uint8Array(width * height * channels);
    for (let i = 0; i < width * height; i++) for (let k = 0; k < channels; k++) kept[i * channels + k] = pixels[i * 4 + k];
    await savePng(p.file + ".png", width, height, channels, base64(kept));
  }
  return report;
}

function base64(data: Uint8Array): string {
  let s = "";
  for (let i = 0; i < data.length; i += 0x8000) s += String.fromCharCode(...data.subarray(i, i + 0x8000));
  return btoa(s);
}
