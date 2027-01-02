// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Cuts the faces that players can wear out of the paintings: src/portraits.json to public/art/face_<id>.webp.
//   node tools/portraits.mjs [id]...     all of them without an id
import { chromium } from "@playwright/test";
import { existsSync, readFileSync, writeFileSync } from "node:fs";

const at = (path) => new URL("../" + path, import.meta.url);
const SIZE = 320, ids = process.argv.slice(2);
const wanted = JSON.parse(readFileSync(at("src/portraits.json"), "utf8")).filter((p) => !ids.length || ids.includes(p.id));
if (!wanted.length) { console.error("no such portrait"); process.exit(2); }
const browser = await chromium.launch({ executablePath: existsSync("/opt/pw-browsers/chromium") ? "/opt/pw-browsers/chromium" : undefined });
try {
  const page = await browser.newPage();
  for (const { id, focus = [0.5, 0.3], zoom = 1.25 } of wanted) {
    const own = at(`art/portraits/${id}.webp`), source = readFileSync(existsSync(own) ? own : at(`public/art/${id}.webp`), "base64");
    const face = await page.evaluate(async ([source, [x, y], zoom, size]) => {
      const i = new Image();
      i.src = "data:image/webp;base64," + source;
      await i.decode();
      const side = Math.min(i.width, i.height) / zoom, c = document.createElement("canvas"), g = c.getContext("2d");
      c.width = c.height = size;
      g.imageSmoothingQuality = "high";
      g.drawImage(i, (i.width - side) * x, (i.height - side) * y, side, side, 0, 0, size, size);
      return c.toDataURL("image/webp", 0.92).split(",")[1];
    }, [source, focus, zoom, SIZE]);
    writeFileSync(at(`public/art/face_${id}.webp`), Buffer.from(face, "base64"));
  }
  console.log(`${wanted.length} portraits`);
} finally {
  await browser.close();
}
