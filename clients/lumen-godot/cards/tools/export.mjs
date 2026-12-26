// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Takes the printed frames, relief maps, glyphs, noise and cut glass out of the web version.
//   node cards/tools/export.mjs        (needs npm install in clients/lumen)
// Run it again when the frames of the web version or the illustrations change.
//
// The web client paints a frame per card, in the colors of that card. All of those colors are mixed
// linearly, so a frame splits without loss into one neutral picture and four weights that say how
// much of a tint each pixel takes. cards/shaders/frame.gdshader puts them together again.
import { createRequire } from "node:module";
import { existsSync, mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import { deflateSync } from "node:zlib";

const out = fileURLToPath(new URL("..", import.meta.url)), web = fileURLToPath(new URL("../../../lumen/", import.meta.url));
const from = createRequire(web + "package.json");
const { createServer } = await import(pathToFileURL(from.resolve("vite")).href);
const { chromium } = from("@playwright/test");

/** Sources of color: table and part. Bands run across the card, first and last are single colors. */
const CHANNELS = {
  standard: ["METAL band", "GLASS band", "GLASS first", "GLASS last"],
  borderless: ["METAL band"],
  comic: ["MANA band", "RARITY", "MANA first", "MANA last"],
  glass: ["MANA first,MANA last", "GLASS band", "GLASS first", "GLASS last"],
  retro: ["PAPER band,PAPER last", "RARITY", "DARK first"],
};
const TILE = ["METAL last", "METAL first", "GLASS first", "GLASS last"];

const swap = (code, ...pairs) => pairs.reduce((c, [a, b]) => {
  if (!c.includes(a)) throw new Error("The web source changed: " + a);
  return c.replaceAll(a, b);
}, code);
/** Leaves out what Godot draws itself, and asks window.tone for colors. */
const patch = {
  name: "patch", enforce: "pre",
  transform(code, id) {
    if (id.endsWith("cards/frame.ts")) return swap(code,
      [`if (set.length === 1) return f(table[set[0]]);`, `return f(window.tone(table, "band"));`],
      ["function gemstone(s: Sheet, x: number, y: number, r: number, rarity: Rarity) {", "export function gemstone(s: Sheet, x: number, y: number, r: number, rarity: Rarity, own = false) {\n  if (s.ink && !own) return;"],
      ["tones: Record<\"even\" | \"up\" | \"down\", string> = TONES, outline = \"rgba(0,0,0,.85)\", family = TITLE,\n) {", "tones: any = TONES, outline = \"\", family = TITLE,\n) {\n  return;"],
      ["{ ...MANA, ...Object.fromEntries(Object.entries(PAPER).map(([k, v]) => [k, v[0]])) } as Record<Hue, string>", "PAPER as any"],
      ["PAPER[set[0]][1]", `window.tone("DARK", "first")`], ["PAPER[set[set.length - 1]][0]", `window.tone(PAPER, "last")`],
      ["mix(RARITY[face.rarity], \"#3a2010\", face.rarity === \"common\" ? 0.65 : 0.12)", "RARITY[face.rarity]"],
      ["function wire(", "export function wire("], ["const PAPER", "export const PAPER"],
      ["const PAINT:", "export const PAINT:"], ["drawGlyph(c, ", "(() => {})(c as any, "], ["drawMark(c, ", "(() => {})(c as any, "],
      ["cost(c, face, 588, 65, 19.5)", "588"]);
    if (id.endsWith("cards/tile.ts")) return swap(code, ["drawStats(c, ", "(() => {})(c as any, "], ["drawGlyph(c, ", "(() => {})(c as any, "], ["drawMark(c, ", "(() => {})(c as any, "]);
    // With window.centres, panes hold their place instead of their color.
    if (id.endsWith("cards/art.ts")) return swap(code, ["data[o] = s.r; data[o + 1] = s.g; data[o + 2] = s.b;",
      "if (window.centres) { data[o] = (s.x / W) * 255; data[o + 1] = (s.y / H) * 255; } else { data[o] = s.r; data[o + 1] = s.g; data[o + 2] = s.b; }"]);
    if (id.endsWith("cards/glyphs.ts")) return swap(code, ["function gem(", "export function gem("]);
  },
};

const server = await createServer({
  root: web, logLevel: "error", plugins: [patch], cacheDir: "/tmp/lumen-export-" + process.pid,
  server: { port: 0, host: "127.0.0.1", hmr: false, watch: null },
});
await server.listen();
const browser = await chromium.launch({ executablePath: existsSync("/opt/pw-browsers/chromium") ? "/opt/pw-browsers/chromium" : undefined });
const page = await browser.newPage();
page.on("pageerror", (e) => console.log(String(e.stack)));
await page.route("**/blank.html", (r) => r.fulfill({ contentType: "text/html", body: "<!doctype html><canvas></canvas>" }));
await page.goto(`http://127.0.0.1:${server.httpServer.address().port}/blank.html`);
const slugs = readdirSync(web + "public/art").filter((f) => /^[^.]+\.webp$/.test(f)).map((f) => f.slice(0, -5));
const { pictures, vectors } = await page.evaluate(async ({ CHANNELS, TILE, slugs }) => {
  window.tone = () => "#000000";
  const frame = await import("/src/cards/frame.ts"), tile = await import("/src/cards/tile.ts"), glyphs = await import("/src/cards/glyphs.ts");
  const palette = await import("/src/cards/palette.ts"), geometry = await import("/src/cards/geometry.ts");
  const pictures = [], vectors = {};
  const keep = (name, width, height, data) => {
    let s = "";
    for (let i = 0; i < data.length; i += 32768) s += String.fromCharCode(...data.subarray(i, i + 32768));
    pictures.push({ name, width, height, data: btoa(s) });
  };
  /** Row 0 of web data is the bottom. */
  const upright = ({ data, width, height }) => {
    const up = new Uint8Array(data.length), row = width * 4;
    for (let y = 0; y < height; y++) up.set(data.subarray((height - 1 - y) * row, (height - y) * row), y * row);
    return up;
  };
  const tables = { METAL: palette.METAL, GLASS: palette.GLASS, MANA: palette.MANA, RARITY: frame.RARITY };
  const saved = Object.fromEntries(Object.entries(tables).map(([k, t]) => [k, { ...t }]));
  /** White for the sources in `on`, black for every other one. */
  const light = (on) => {
    const white = (key) => (on.split(",").includes(key) ? "#ffffff" : "#000000");
    for (const [k, t] of Object.entries(tables)) for (const h of Object.keys(t)) t[h] = k === "RARITY" ? white(k) : white(`${k} ${h === "W" ? "first" : "last"}`);
    window.tone = (t, part) => white(`${t === "DARK" ? t : Object.keys(tables).find((k) => tables[k] === t) ?? "PAPER"} ${part}`);
  };
  const face = (more) => ({ id: "", name: "", cost: "", colors: ["W", "U"], types: [], typeLine: "", text: "", power: null, toughness: null, rarity: "common", art: "", style: "standard", foil: false, ...more });
  const split = (name, channels, paint) => {
    const shoot = (on) => {
      light(on);
      const c = paint(), { data } = c.getContext("2d").getImageData(0, 0, c.width, c.height), p = new Float32Array(data.length);
      for (let i = 0; i < p.length; i += 4) { const a = data[i + 3] / 255; p[i] = data[i] * a; p[i + 1] = data[i + 1] * a; p[i + 2] = data[i + 2] * a; p[i + 3] = data[i + 3]; }
      return { p, w: c.width, h: c.height };
    };
    const base = shoot(""), n = base.p.length, tint = new Uint8Array(n);
    keep("frames/" + name, base.w, base.h, Uint8Array.from(base.p, (v) => Math.round(v)));
    channels.forEach((on, k) => {
      const { p } = shoot(on);
      for (let i = 0; i < n; i += 4) tint[i + k] = Math.max(0, Math.min(255, Math.round(((p[i] - base.p[i]) + (p[i + 1] - base.p[i + 1]) + (p[i + 2] - base.p[i + 2])) / 3)));
    });
    keep("frames/" + name + "_tint", base.w, base.h, tint);
  };
  for (const [style, channels] of Object.entries(CHANNELS)) for (const layout of ["unit", "spell", "land"]) {
    split(`${style}_${layout}`, channels, () => {
      const [c, x] = palette.canvas(896, 896 * 1.4);
      x.scale(1.4, 1.4);
      frame.PAINT[style]({ ink: x }, face({ style }), layout);
      return c;
    });
    const relief = frame.paintRelief(style, layout);
    keep(`relief/${style}_${layout}`, relief.width, relief.height, upright(relief));
  }
  const kinds = { unit: { power: 1, toughness: 1 }, loyalty: { loyalty: 1 }, land: { types: ["LAND"] }, spell: {} };
  for (const [kind, more] of Object.entries(kinds)) for (const token of [false, true])
    split(`tile_${kind}${token ? "_token" : ""}`, TILE, () => tile.paintTile(face({ ...more, token }), { damage: 0, keywords: [], counters: {} }, 512));

  // Small pictures in their own colors.
  for (const [k, t] of Object.entries(tables)) Object.assign(t, saved[k]);
  const small = (name, size, scale, paint) => {
    const [c, x] = palette.canvas(size, size);
    x.translate(size / 2, size / 2);
    x.scale(scale, scale);
    paint(x);
    keep("textures/" + name, size, size, x.getImageData(0, 0, size, size).data);
  };
  // Shadow blur ignores the scale of a canvas, so it is given here in pixels of the picture.
  for (const rarity of ["common", "uncommon", "rare", "mythic"]) small("gem_" + rarity, 128, 2.4, (x) => {
    const blur = Object.getOwnPropertyDescriptor(CanvasRenderingContext2D.prototype, "shadowBlur");
    Object.defineProperty(x, "shadowBlur", { set(v) { blur.set.call(x, (v / 1.4) * 2.4); }, get() { return blur.get.call(x); } });
    frame.gemstone({ ink: x }, 0, 0, 14, rarity, true);
  });
  small("pip", 128, 1.2, (x) => {
    const g = x.createLinearGradient(0, -36, 0, 36);
    g.addColorStop(0, "#2a2a38"); g.addColorStop(1, "#0a0a12");
    x.shadowColor = "rgba(0,0,0,.9)"; x.shadowBlur = 12; x.fillStyle = g;
    x.beginPath(); x.arc(0, 0, 36, 0, 7); x.fill();
  });
  small("pip_ring", 128, 1.2, (x) => { x.strokeStyle = "#fff"; x.lineWidth = 3.4; x.beginPath(); x.arc(0, 0, 36, 0, 7); x.stroke(); });
  for (const [name, color] of [["up", "#6fe08a"], ["down", "#c98bff"], ["other", "#ffd27a"]]) small("counter_" + name, 128, 1.2, (x) => {
    const hex = new Path2D("M0 -38L40 -18V18L0 38L-40 18V-18Z"), g = x.createLinearGradient(0, -38, 0, 38);
    g.addColorStop(0, palette.mix(color, "#ffffff", 0.35)); g.addColorStop(1, palette.mix(color, "#101018", 0.4));
    x.save(); x.shadowColor = "rgba(0,0,0,.9)"; x.shadowBlur = 14; x.fillStyle = g; x.fill(hex); x.restore();
    x.strokeStyle = "#0c0c12"; x.lineWidth = 3; x.stroke(hex);
  });
  small("badge", 128, 1, (x) => {
    const g = x.createLinearGradient(0, -56, 0, 56);
    g.addColorStop(0, "#fff0c4"); g.addColorStop(0.5, "#d9a441"); g.addColorStop(1, "#7a4d14");
    x.fillStyle = g; x.beginPath(); x.arc(0, 0, 58, 0, 7); x.fill();
    x.fillStyle = "#17131f"; x.beginPath(); x.arc(0, 0, 47, 0, 7); x.fill();
  });
  const noise = geometry.noiseTexture().image;
  keep("textures/noise", noise.width, noise.height, noise.data);

  // Stained glass is cut along the shapes of each picture. "generic" serves pictures that have none.
  const { cutGlass } = await import("/src/cards/art.ts");
  for (const slug of [...slugs, "generic"]) {
    let source = new Image();
    if (slug === "generic") { source = palette.canvas(8, 8)[0]; window.centres = true; }
    else { source.src = `/art/${slug}.webp`; await source.decode(); }
    const { image } = cutGlass({ source });
    // Finer steps of the distance cannot be seen and pack badly.
    keep("cells/" + slug, image.width, image.height, upright(image).map((v, i) => (i % 4 === 3 ? v & 0xfc : v)));
  }

  const NS = 'xmlns="http://www.w3.org/2000/svg"';
  const gem = (s) => glyphs.manaGlyph(s, 100).outerHTML.replace(/<svg [^>]*>/, `<svg ${NS} width="100" height="100" viewBox="0 0 100 100">`)
    .replace(/lumen-gem-\d+(e?)/g, "gem$1").replace(/<text.*<\/text>/, "");
  for (const s of ["W", "U", "B", "R", "G", "C", "T"]) vectors["gem_" + s.toLowerCase()] = gem(s);
  for (const a of "WUBRG") for (const b of "WUBRG") if (a !== b) vectors[`gem_${a}${b}`.toLowerCase()] = gem(`${a}/${b}`);
  vectors.gem_blank = gem("0");
  const mark = (d) => `<svg ${NS} width="100" height="100" viewBox="0 0 100 100"><path fill="#fff" fill-rule="evenodd" d="${d}"/></svg>`;
  for (const [k, d] of Object.entries(glyphs.SYMBOLS)) vectors["mark_" + k.toLowerCase()] = mark(d);
  for (const [k, d] of Object.entries(glyphs.MARKS)) vectors["mark_" + k.toLowerCase()] = mark(d);
  return { pictures, vectors };
}, { CHANNELS, TILE, slugs });
await browser.close();
await server.close();

const crcs = Array.from({ length: 256 }, (_, n) => { for (let k = 0; k < 8; k++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1; return n >>> 0; });
const chunk = (type, data) => {
  const body = Buffer.concat([Buffer.from(type), data]), head = Buffer.alloc(4), tail = Buffer.alloc(4);
  let crc = 0xffffffff;
  for (const b of body) crc = crcs[(crc ^ b) & 255] ^ (crc >>> 8);
  head.writeUInt32BE(data.length);
  tail.writeUInt32BE((crc ^ 0xffffffff) >>> 0);
  return Buffer.concat([head, body, tail]);
};
/** An RGBA picture that keeps the color of transparent pixels, which a canvas would lose. */
function png(width, height, data) {
  const row = width * 4, head = Buffer.alloc(13);
  const pack = (filter) => {
    const raw = Buffer.alloc((row + 1) * height);
    for (let y = 0; y < height; y++) {
      raw[y * (row + 1)] = filter;
      for (let x = 0; x < row; x++) {
        const at = y * row + x, up = y ? data[at - row] : 0, left = x > 3 ? data[at - 4] : 0;
        raw[y * (row + 1) + 1 + x] = data[at] - [0, left, up][filter];
      }
    }
    return deflateSync(raw, { level: 9 });
  };
  head.writeUInt32BE(width, 0);
  head.writeUInt32BE(height, 4);
  head.set([8, 6, 0, 0, 0], 8);
  const body = [0, 1, 2].map(pack).reduce((a, b) => (b.length < a.length ? b : a));
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", head), chunk("IDAT", body), chunk("IEND", Buffer.alloc(0))]);
}
for (const folder of ["frames", "relief", "textures", "glyphs", "cells"]) mkdirSync(out + folder, { recursive: true });
let written = 0;
for (const p of pictures) {
  const data = Buffer.from(p.data, "base64");
  // Styles that take no tint need no second picture.
  if (p.name.endsWith("_tint") && data.every((v) => v === 0)) continue;
  writeFileSync(`${out}${p.name}.png`, png(p.width, p.height, data));
  written++;
}
for (const [name, svg] of Object.entries(vectors)) writeFileSync(`${out}glyphs/${name}.svg`, svg + "\n");
console.log(`${written} pictures, ${Object.keys(vectors).length} glyphs`);
