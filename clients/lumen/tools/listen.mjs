// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Hear with your eyes: renders Lumen's sound offline, prints measurements, draws spectrograms.
//   node tools/listen.mjs music:vesper sfx:card.play --seconds 60 --intensity 0.5 --out /tmp/x --wav
//   node tools/listen.mjs sfx            every effect, a table and contact sheets
//   node tools/listen.mjs theory         keys, voice leading, ranges, tuning
// Sources: music:<id> bed:<id> scene:<id> crowd:<any> sfx:<name> raw:<name> note:<instrument>/<midi>
import { createServer } from "vite";
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { chromium } from "@playwright/test";

const args = process.argv.slice(2);
const option = (name, value) => {
  const i = args.indexOf("--" + name);
  return i < 0 ? value : args.splice(i, 2)[1];
};
const flag = (name) => {
  const i = args.indexOf("--" + name);
  return i >= 0 && !!args.splice(i, 1);
};
const seconds = Number(option("seconds", "60")), intensity = Number(option("intensity", "0.4"));
const out = option("out", "/tmp/lumen-listen"), key = option("scene", "menu");
const [width, height] = option("size", "1400x620").split("x").map(Number);
const wav = flag("wav"), quiet = flag("no-pictures");
mkdirSync(out, { recursive: true });

function riff(pcm) {
  const head = Buffer.alloc(44);
  head.write("RIFF", 0); head.writeUInt32LE(36 + pcm.length, 4); head.write("WAVEfmt ", 8);
  head.writeUInt32LE(16, 16); head.writeUInt16LE(1, 20); head.writeUInt16LE(2, 22);
  head.writeUInt32LE(48000, 24); head.writeUInt32LE(192000, 28); head.writeUInt16LE(4, 32); head.writeUInt16LE(16, 34);
  head.write("data", 36); head.writeUInt32LE(pcm.length, 40);
  return Buffer.concat([head, pcm]);
}

const server = await createServer({
  root: new URL("..", import.meta.url).pathname,
  logLevel: "error", server: { port: 0, host: "127.0.0.1", hmr: false, watch: null },
  cacheDir: "/tmp/lumen-vite-" + process.pid,
});
await server.listen();
const { port } = server.httpServer.address();
const browser = await chromium.launch({ executablePath: existsSync("/opt/pw-browsers/chromium") ? "/opt/pw-browsers/chromium" : undefined });
let failed = false;
try {
  const page = await browser.newPage();
  page.setDefaultTimeout(600_000);
  page.on("console", (m) => m.type() === "error" && console.log("error: " + m.text()));
  page.on("pageerror", (e) => { failed = true; console.log("pageerror: " + e.stack); });
  await page.route("**/listen", (r) => r.fulfill({ contentType: "text/html", body: "<!doctype html><title>listen</title>" }));
  await page.goto(`http://127.0.0.1:${port}/listen`);
  await page.evaluate(async () => { window.dev = await import("/src/audio/dev/listen.ts"); window.takes = []; });
  if (args[0] === "theory") console.log((await page.evaluate(() => window.dev.theory())).join("\n"));
  else {
    const sheet = args[0] === "sfx";
    const list = sheet ? (await page.evaluate(() => window.dev.allSfx())).map((n) => "sfx:" + n) : args;
    const rows = [];
    for (const what of list) {
      const row = await page.evaluate(async ([what, seconds, intensity, key]) => {
        const t0 = performance.now(), take = await window.dev.make(what, seconds, intensity, key);
        window.takes.push(take);
        return { ...window.dev.measure(take), ms: Math.round(performance.now() - t0) };
      }, [what, seconds, intensity, key]);
      const line = (xs) => xs.map((x, i) => String(x).padStart(i ? 8 : 24)).join("");
      if (!rows.length) console.log(line(Object.keys(row)));
      console.log(line(Object.values(row)));
      rows.push(row);
      const file = `${out}/${what.replace(/[^\w.]+/g, "-")}`;
      if (wav) {
        const data = await page.evaluate(() => {
          const { l, r } = window.takes.at(-1), pcm = new Int16Array(l.length * 2);
          for (let i = 0; i < l.length; i++) { pcm[i * 2] = Math.max(-1, Math.min(1, l[i])) * 32767; pcm[i * 2 + 1] = Math.max(-1, Math.min(1, r[i])) * 32767; }
          const b = new Uint8Array(pcm.buffer);
          let s = "";
          for (let i = 0; i < b.length; i += 32768) s += String.fromCharCode(...b.subarray(i, i + 32768));
          return btoa(s);
        });
        writeFileSync(file + ".wav", riff(Buffer.from(data, "base64")));
      }
      const full = sheet ? 16 : 1;
      if (!quiet && (rows.length % full === 0 || rows.length === list.length)) {
        const url = await page.evaluate(([w, h]) => { const u = window.dev.draw(window.takes, w, h); window.takes = []; return u; }, [width, sheet ? Math.max(height, 1000) : height]);
        const path = sheet ? `${out}/sfx-${Math.ceil(rows.length / full)}.png` : file + ".png";
        writeFileSync(path, Buffer.from(url.split(",")[1], "base64"));
      } else if (quiet) await page.evaluate(() => { window.takes = []; });
    }
  }
} catch (e) {
  failed = true;
  console.log(String(e.stack ?? e));
} finally {
  await browser.close();
  await server.close();
}
process.exit(failed ? 1 : 0);
