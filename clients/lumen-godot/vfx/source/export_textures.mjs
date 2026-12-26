// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
//
// Writes vfx/textures/*.png from the painters of the web version (clients/lumen/src/vfx/textures.ts).
//   node vfx/source/export_textures.mjs        (needs `npm ci` in clients/lumen)
// The pictures are committed, so this only runs again when a painter changes.
import { createRequire } from "node:module";
import { existsSync, writeFileSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import { crc32, deflateSync } from "node:zlib";

const lumen = new URL("../../../lumen/", import.meta.url), out = new URL("../textures/", import.meta.url);
const need = createRequire(new URL("package.json", lumen));
const { chromium } = need("@playwright/test"), { createServer } = await import(pathToFileURL(need.resolve("vite")).href);

/** Data is stored top row first. The noise tiles, so it keeps the row order of the painter. */
function png(pixels, width, height, flip) {
  const chunk = (type, data) => {
    const body = Buffer.concat([Buffer.from(type), data]), frame = Buffer.alloc(8);
    frame.writeUInt32BE(data.length);
    frame.writeUInt32BE(crc32(body), 4);
    return Buffer.concat([frame.subarray(0, 4), body, frame.subarray(4)]);
  };
  const head = Buffer.alloc(13), rows = [];
  head.writeUInt32BE(width);
  head.writeUInt32BE(height, 4);
  head.set([8, 6, 0, 0, 0], 8);
  for (let y = 0; y < height; y++) {
    const row = flip ? height - 1 - y : y;
    rows.push(Buffer.from([0]), pixels.subarray(row * width * 4, (row + 1) * width * 4));
  }
  const magic = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  return Buffer.concat([magic, chunk("IHDR", head), chunk("IDAT", deflateSync(Buffer.concat(rows), { level: 9 })), chunk("IEND", Buffer.alloc(0))]);
}

const server = await createServer({
  root: fileURLToPath(lumen), logLevel: "error", server: { port: 0, host: "127.0.0.1", hmr: false, watch: null },
  cacheDir: "/tmp/lumen-vite-" + process.pid,
});
await server.listen();
const browser = await chromium.launch({ executablePath: existsSync("/opt/pw-browsers/chromium") ? "/opt/pw-browsers/chromium" : undefined });
try {
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${server.httpServer.address().port}/lab.html?manual&m=hello`);
  const textures = await page.evaluate(async () => {
    const { createTextures } = await import("/src/vfx/textures.ts");
    return Object.entries(createTextures()).map(([name, { image }]) => {
      let text = "";
      for (let i = 0; i < image.data.length; i += 0x8000) text += String.fromCharCode(...image.data.subarray(i, i + 0x8000));
      return { name, width: image.width, height: image.height, data: btoa(text) };
    });
  });
  for (const { name, width, height, data } of textures) {
    writeFileSync(new URL(name + ".png", out), png(Buffer.from(data, "base64"), width, height, name !== "noise"));
    console.log(`${name}.png ${width} x ${height}`);
  }
} finally {
  await browser.close();
  await server.close();
}
