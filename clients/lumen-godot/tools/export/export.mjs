// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Runs the builders of the web version and writes their models and textures as standard files.
//   node tools/export/export.mjs ziggurat                    into battlefields/ziggurat
//   node tools/export/export.mjs ember --out /tmp/ember      somewhere else
//   node tools/export/export.mjs vesper --list               only prints what a recipe can name
// See README.md in this folder.
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { deflateSync } from "node:zlib";

const PLACES = ["ziggurat", "vesper", "neon", "meridian"], COMPANIONS = ["ember", "tock", "pip", "umbra"];
const here = dirname(fileURLToPath(import.meta.url)), project = resolve(here, "../.."), web = resolve(project, "../lumen");
const args = process.argv.slice(2);
const flag = (name) => { const i = args.indexOf("--" + name); return i >= 0 && !!args.splice(i, 1); };
const option = (name, value) => { const i = args.indexOf("--" + name); return i < 0 ? value : args.splice(i, 2)[1]; };
const list = flag("list"), quality = option("quality", "high"), chosen = option("out", "");
const [id] = args;
if (![...PLACES, ...COMPANIONS].includes(id)) {
  console.error("usage: export.mjs <" + [...PLACES, ...COMPANIONS].join("|") + "> [--out dir] [--quality high] [--list]");
  process.exit(2);
}
const kind = PLACES.includes(id) ? "battlefields" : "companions", out = resolve(chosen || join(project, kind, id));

// The web version's packages do the work, so this project needs none of its own.
const modules = join(web, "node_modules"), need = createRequire(join(web, "package.json"));
const load = async (name) => { const m = await import(pathToFileURL(need.resolve(name)).href); return { ...m.default, ...m }; };
const { createServer } = await load("vite"), { chromium } = await load("@playwright/test");

const server = await createServer({
  root: web, configFile: false, logLevel: "error", cacheDir: "/tmp/lumen-export-" + process.pid,
  server: { port: 0, host: "127.0.0.1", hmr: false, watch: null, fs: { strict: false } },
  resolve: { alias: [
    { find: /^three\/addons\//, replacement: join(modules, "three/examples/jsm") + "/" },
    { find: /^three$/, replacement: join(modules, "three/build/three.module.js") },
    { find: /^@lumen\//, replacement: join(web, "src") + "/" },
  ] },
  optimizeDeps: { noDiscovery: true, include: [] },
});
await server.listen();
const browser = await chromium.launch({
  executablePath: existsSync("/opt/pw-browsers/chromium") ? "/opt/pw-browsers/chromium" : undefined,
  args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"],
});

let failed = false;
try {
  const page = await browser.newPage({ viewport: { width: 64, height: 64 } });
  page.on("console", (m) => m.type() === "error" && !/404/.test(m.text()) && console.log(m.text().slice(0, 1500)));
  page.on("pageerror", (e) => { failed = true; console.log("pageerror: " + e.stack); });
  await page.exposeFunction("save", (path, base64) => write(path, Buffer.from(base64, "base64")));
  await page.exposeFunction("savePng", (path, width, height, channels, base64) => write(path, png(width, height, channels, Buffer.from(base64, "base64"))));
  await page.goto(`http://127.0.0.1:${server.httpServer.address().port}/lab.html?manual&m=hello&q=${quality}`);
  await page.waitForFunction(() => window.lab?.ready || window.lab?.error, null, { timeout: 60_000 });
  const recipe = existsSync(join(here, "recipes", id + ".ts")) ? "/@fs" + join(here, "recipes", id + ".ts") : null;
  const lines = await page.evaluate(async ([entry, kind, id, recipe, list]) => (await import(entry)).run(kind, id, recipe, list), ["/@fs" + join(here, "page.ts"), kind, id, recipe, list]);
  console.log(lines.join("\n"));
} catch (e) {
  failed = true;
  console.log(String(e?.stack ?? e));
} finally {
  await browser.close();
  await server.close();
}
process.exit(failed ? 1 : 0);

function write(path, data) {
  const file = join(out, path);
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, path.endsWith(".glb") ? relax(data) : data);
  console.log(`${file}  ${(data.length / 1024).toFixed(0)} KB`);
}

/** Godot reads quantized attributes, but refuses a file that marks the extensions as required. */
function relax(glb) {
  const size = glb.readUInt32LE(12), json = JSON.parse(glb.toString("utf8", 20, 20 + size));
  delete json.extensionsRequired;
  let text = JSON.stringify(json);
  text += " ".repeat((4 - (Buffer.byteLength(text) % 4)) % 4);
  const body = Buffer.from(text), head = Buffer.from(glb.subarray(0, 20));
  head.writeUInt32LE(20 + body.length + glb.length - 20 - size, 8);
  head.writeUInt32LE(body.length, 12);
  return Buffer.concat([head, body, glb.subarray(20 + size)]);
}

/** A PNG with untouched numbers. A canvas would multiply the colors by alpha. */
function png(width, height, channels, pixels) {
  const stride = width * channels, raw = Buffer.alloc((stride + 1) * height), row = Buffer.alloc(stride);
  for (let y = 0; y < height; y++) {
    let best = Infinity;
    for (const type of [1, 2, 4]) {
      let cost = 0;
      for (let i = 0; i < stride; i++) {
        const at = y * stride + i, a = i < channels ? 0 : pixels[at - channels], b = y ? pixels[at - stride] : 0, c = y && i >= channels ? pixels[at - stride - channels] : 0;
        const p = a + b - c, pa = Math.abs(p - a), pb = Math.abs(p - b), pc = Math.abs(p - c);
        row[i] = pixels[at] - (type === 1 ? a : type === 2 ? b : pa <= pb && pa <= pc ? a : pb <= pc ? b : c);
        cost += row[i] < 128 ? row[i] : 256 - row[i];
      }
      if (cost < best) { best = cost; raw[y * (stride + 1)] = type; row.copy(raw, y * (stride + 1) + 1); }
    }
  }
  const chunk = (name, data) => {
    const b = Buffer.alloc(12 + data.length);
    b.writeUInt32BE(data.length, 0);
    b.write(name, 4, "latin1");
    data.copy(b, 8);
    b.writeUInt32BE(crc(b.subarray(4, 8 + data.length)), 8 + data.length);
    return b;
  };
  const head = Buffer.alloc(13);
  head.writeUInt32BE(width, 0);
  head.writeUInt32BE(height, 4);
  head.set([8, { 1: 0, 3: 2, 4: 6 }[channels]], 8);
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", head), chunk("IDAT", deflateSync(raw, { level: 9 })), chunk("IEND", Buffer.alloc(0))]);
}
function crc(data) {
  let c = ~0;
  for (const byte of data) { c ^= byte; for (let k = 0; k < 8; k++) c = (c >>> 1) ^ (0xedb88320 & -(c & 1)); }
  return ~c >>> 0;
}
