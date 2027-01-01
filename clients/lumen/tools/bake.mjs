// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Paint illustrations from art/<plane>/<slug>.glsl. See art/README.md.
//   node tools/bake.mjs <slug|plane|all>... [--preview dir] [--size 320] [--sheet sheet.png] [--cols 4]
//   node tools/bake.mjs <slug|plane|all>... --only-sheet sheet.png      (no painting)
// Without --preview it writes public/art/<slug>.webp and <slug>.d.webp. Portraits stay beside their scene,
// without a depth map, and `node tools/portraits.mjs` cuts the circles out of them.
import { chromium } from "@playwright/test";
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { installPainter } from "../art/lib/painter.mjs";
import { PASSES, POST_HEAD } from "../art/lib/post.mjs";

const root = new URL("..", import.meta.url).pathname, art = join(root, "art");
const args = process.argv.slice(2);
const option = (name, value) => { const i = args.indexOf("--" + name); return i < 0 ? value : args.splice(i, 2)[1]; };
const preview = option("preview"), onlySheet = option("only-sheet"), sheet = option("sheet") ?? onlySheet, cols = Number(option("cols", "4"));
const previewWidth = Math.round(Number(option("size", "320")) / 4) * 4;
const out = preview ?? join(root, "public/art");
const folder = (f) => (f.plane === "portraits" && !preview ? join(art, "portraits") : out);

// Defaults per folder. A scene overrides any of them with a line such as  //@ exposure 1.2
const BASE = { exposure: 1, contrast: 0.35, saturation: 1.12, vignette: 0.55, bloom: 1, ink: 0.8, brush: 1, lift: [0.018, 0.014, 0.026], gain: [1, 0.985, 0.95], inkCol: [0.10, 0.06, 0.12], focus: [0.5, 0.4, 0.42, 0], maxBytes: 110_000 };
const PLANES = {
  ziggurat: { lift: [0.020, 0.022, 0.012], gain: [1.0, 0.985, 0.90], inkCol: [0.12, 0.09, 0.04] },
  vesper: { lift: [0.026, 0.014, 0.030], gain: [1.0, 0.95, 0.93], inkCol: [0.10, 0.04, 0.10] },
  neon: { lift: [0.012, 0.016, 0.040], gain: [1.0, 0.97, 1.0], inkCol: [0.04, 0.04, 0.12], saturation: 1.18 },
  meridian: { lift: [0.016, 0.014, 0.038], gain: [0.96, 0.98, 1.0], inkCol: [0.05, 0.04, 0.13] },
  lands: {}, portraits: {}, gallery: {},
};

const files = readdirSync(art, { withFileTypes: true }).filter((d) => d.isDirectory() && d.name !== "lib")
  .flatMap((d) => readdirSync(join(art, d.name)).filter((f) => f.endsWith(".glsl")).map((f) => ({ plane: d.name, slug: basename(f, ".glsl"), path: join(art, d.name, f) })));
// Test pictures of the kits. "all" leaves them out, and they never go to public/art.
for (const f of readdirSync(join(art, "lib/gallery"))) files.push({ plane: "gallery", slug: basename(f, ".glsl"), path: join(art, "lib/gallery", f) });
const wanted = files.filter((f) => args.some((a) => (a === "all" && f.plane !== "gallery") || a === f.plane || a === f.slug));
const unknown = args.filter((a) => a !== "all" && !files.some((f) => f.plane === a || f.slug === a));
if (unknown.length || !wanted.length) { console.error("nothing to paint: " + (unknown.join(" ") || "name a slug, a plane or all")); process.exit(2); }

if (!preview && wanted.some((f) => f.plane === "gallery")) { console.error("gallery pictures need --preview <dir>"); process.exit(2); }

const LIB = ["core", "sky", "figure", "creature", "world"].map((n) => [n, readFileSync(join(art, "lib", n + ".glsl"), "utf8")]);
const RENDER = readFileSync(join(art, "lib/render.glsl"), "utf8");
const strip = (s) => s.replace(/\/\*[\s\S]*?\*\/|\/\/[^\n]*/g, (m) => m.replace(/[^\n]/g, ""));
const optional = {  // functions a scene may leave out
  detail: "float detail(vec3 p, float id, vec3 n) { return 0.0; }",
  media: "vec4 media(vec3 p) { return vec4(0); }",
  sky: "vec3 sky(vec3 rd) { return skyGrad(rd, S.skyCol, S.fogCol, S.groundCol, 0.25); }",
  fx: "void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {}",
};
function load({ plane, path }) {
  const raw = readFileSync(path, "utf8"), code = strip(raw), o = { ...BASE, ...PLANES[plane] }, focus = [];
  for (const [, key, rest] of raw.matchAll(/^\/\/@\s+(\w+)\s+([^\n]+)/gm)) {
    const v = rest.trim().split(/\s+/).map(Number);
    if (v.some(Number.isNaN)) throw new Error(`${path}: bad //@ ${key}`);
    // Focus is given as x y radius with y from the top.
    if (key === "focus") focus.push([v[0], v[1], v[2]]); else if (key in o || key === "near" || key === "far") o[key] = v.length > 1 ? v : v[0]; else throw new Error(`${path}: unknown //@ ${key}`);
  }
  o.focus = [0, 1, 2].flatMap((i) => { const f = focus[i] ?? (i ? [0, 0, 0] : BASE.focus); return [f[0], 1 - f[1], f[2], 0]; });
  const names = ["header", ...LIB.map(([n]) => n), "scene", "defaults", "render"], defs = [];
  for (const [n, text] of Object.entries(optional)) if (!new RegExp(`\\b${n}\\s*\\([^;)]*\\)\\s*\\{`).test(code)) defs.push(text);
  // Every part has its own source number, so compiler messages point at the right file. sky() is used by the library.
  const parts = ["precision highp float; precision highp int;\n", ...LIB.map(([, t]) => strip(t)), "vec3 sky(vec3 rd);\n" + "#line 1 6\n" + code, defs.join("\n"), strip(RENDER)];
  return { frag: "#version 300 es\n" + parts.map((t, i) => `#line 1 ${i}\n${t}\n`).join(""), o, names };
}

const browser = await chromium.launch({
  executablePath: existsSync("/opt/pw-browsers/chromium") ? "/opt/pw-browsers/chromium" : undefined,
  args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist", "--disable-gpu-watchdog"],
});
let failed = 0;
try {
  const page = await browser.newPage();
  await page.goto("about:blank");
  await page.evaluate(`(${installPainter})(${JSON.stringify({ PASSES, POST_HEAD })})`);
  mkdirSync(out, { recursive: true });
  const ext = preview ? "png" : "webp";
  for (const f of onlySheet ? [] : wanted) {
    const { frag, o, names } = load(f);
    Object.assign(o, preview ? { width: previewWidth, height: previewWidth * 1.4, ss: 1, tile: 128, preview: true } : { width: 640, height: 896, ss: 2, tile: 160 });
    try {
      const r = await page.evaluate(([a, b]) => window.paint(a, b), [frag, o]);
      writeFileSync(join(folder(f), `${f.slug}.${ext}`), Buffer.from(r.picture, "base64"));
      if (folder(f) === out) writeFileSync(join(out, `${f.slug}.d.${ext}`), Buffer.from(r.depth, "base64"));
      const s = (x) => (x / 1000).toFixed(1) + "s";
      console.log(`${f.slug}: compile ${s(r.times.compile)}, march ${s(r.times.march)}, post ${s(r.times.post)}, ${Math.round(r.picture.length * 0.75 / 1000)} KB${r.times.quality ? " q" + r.times.quality.toFixed(2) : ""}, depth ${r.range.map((x) => x.toFixed(2)).join("..")}${r.bad ? `, ${r.bad} BAD PIXELS` : ""}`);
    } catch (e) {
      failed++;
      console.log(`${f.slug}: ` + String(e.message ?? e).replace(/(ERROR|WARNING): (\d+):(\d+)/g, (_, a, n, l) => `${a}: ${names[n]}.glsl:${l}`).split("\n").slice(0, 24).join("\n"));
    }
  }
  if (sheet) {
    const items = wanted.map((f) => [`${f.slug}.${ext}`, `${f.slug}.d.${ext}`].map((n) => join(out, n))).filter((p) => p.every(existsSync))
      .map(([a, b]) => { const u = (p) => `data:image/${ext};base64,` + readFileSync(p, "base64"); return { picture: u(a), depth: u(b) }; });
    writeFileSync(sheet, Buffer.from(await page.evaluate(([a, c, w]) => window.sheet(a, c, w), [items, Math.min(cols, items.length), cols > 2 ? 320 : 640]), "base64"));
    console.log("wrote " + sheet);
  }
} finally {
  await browser.close();
}
process.exit(failed ? 1 : 0);
