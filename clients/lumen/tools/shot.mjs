// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Photograph the lab or the app.
//   node tools/shot.mjs "<lab query>" out.png [--at 0.5,1.2] [--size 1280x720] [--scale 1]
// With several times the files are out-0.png, out-1.png, ... Prints page errors.
import { createServer } from "vite";
import { existsSync } from "node:fs";
import { chromium } from "@playwright/test";

const args = process.argv.slice(2);
const option = (name, value) => {
  const i = args.indexOf("--" + name);
  return i < 0 ? value : args.splice(i, 2)[1];
};
const at = option("at", "1").split(",").map(Number);
const [width, height] = option("size", "1280x720").split("x").map(Number);
const scale = Number(option("scale", "1"));
const [query, out = "shot.png"] = args;

const server = await createServer({
  root: new URL("..", import.meta.url).pathname,
  logLevel: "error", server: { port: 0, host: "127.0.0.1", hmr: false, watch: null },
  // Parallel runs must not fight over one optimizer cache.
  cacheDir: "/tmp/lumen-vite-" + process.pid,
});
await server.listen();
const { port } = server.httpServer.address();
const browser = await chromium.launch({
  // A container may ship one Chromium that does not match the pinned Playwright.
  executablePath: existsSync("/opt/pw-browsers/chromium") ? "/opt/pw-browsers/chromium" : undefined,
  args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"],
});
let failed = false;
try {
  const page = await browser.newPage({ viewport: { width, height }, deviceScaleFactor: scale });
  page.on("console", (m) => ["error", "warning"].includes(m.type()) && !/GPU stall|swiftshader/i.test(m.text()) && console.log(m.type() + ": " + m.text().slice(0, 1500)));
  page.on("pageerror", (e) => { failed = true; console.log("pageerror: " + e.stack); });
  await page.goto(`http://127.0.0.1:${port}/lab.html?manual&${query}`);
  await page.waitForFunction(() => window.lab?.ready || window.lab?.error, null, { timeout: 240_000 });
  const error = await page.evaluate(() => window.lab.error);
  if (error) throw new Error(error);
  for (const [i, t] of at.entries()) {
    await page.evaluate((t) => window.lab.seek(t), t);
    const path = at.length > 1 ? out.replace(/\.png$/, `-${i}.png`) : out;
    await page.screenshot({ path, timeout: 240_000 });
    console.log("wrote " + path);
  }
} catch (e) {
  failed = true;
  console.log(String(e));
} finally {
  await browser.close();
  await server.close();
}
process.exit(failed ? 1 : 0);
