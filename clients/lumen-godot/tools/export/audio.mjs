// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Renders the sound of the web version into files, with the web version's own code.
//   node tools/export/audio.mjs                      everything, then build the resources with
//   godot --headless --path . --import && godot --headless --path . --script tools/export/audio_build.gd
//   node tools/export/audio.mjs music/neon effects/card      only files whose path starts like this
//   node tools/export/audio.mjs --masters <dir>      also lossless files, for someone who wants to edit them
//   node tools/export/audio.mjs --encode <dir>       makes the files from such edited lossless files
//   node tools/export/audio.mjs --reference <dir>    what the web version sounds like, for audio_check.py
// Needs ffmpeg with libvorbis and the installed packages of ../lumen. Encoding is lossy: replace a
// file by a better recording at any time, with the same length for the layers of one scene.
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url)), project = join(here, "../.."), web = join(project, "../lumen");
const from = createRequire(join(web, "package.json"));
const { createServer } = await import(pathToFileURL(join(dirname(from.resolve("vite/package.json")), "dist/node/index.js")));
const { chromium } = from("@playwright/test");

/**
 * Sample rate and Vorbis quality by path, first match wins. All sound together stays below 25 MB,
 * so the rate follows the content: what is cut off lies at least 50 dB below the rest of the file.
 * Loops need a rate of 48000 divided by 1, 2 or 4, or their ends don't fall on a sample.
 */
const FORMATS = [
  [/^music.*(kick|drive|taiko|timpani|heart|horn)/, 12000, 0],
  [/^music.*(brush|hat)/, 48000, 0],
  [/^music/, 24000, 0],
  [/^effects\/\w+\//, 32000, 0],
  [/^effects/, 48000, 4],
  [/^ambience.*hall/, 24000, 0],
  [/^ambience.*(bed|pop|drip|bird)/, 48000, 1],
  [/^ambience/, 24000, 1],
];
const args = process.argv.slice(2);
const option = (name) => { const i = args.indexOf(name); return i >= 0 && args.splice(i, 2)[1]; };
const compare = option("--reference"), masters = option("--masters"), edited = option("--encode");

function ffmpeg(...how) {
  const p = spawn("ffmpeg", ["-hide_banner", "-loglevel", "error", "-y", ...how], { stdio: ["pipe", "inherit", "inherit"] });
  return { p, done: new Promise((ok, fail) => { p.on("error", fail); p.on("close", (code) => (code ? fail(new Error("ffmpeg " + code)) : ok())); }) };
}
function file(path, ...how) {
  mkdirSync(dirname(path), { recursive: true });
  return ["-map_metadata", "-1", "-fflags", "+bitexact", "-flags:a", "+bitexact", ...how, path];
}
function vorbis(path) {
  const [, rate, quality] = FORMATS.find(([pattern]) => pattern.test(path));
  return file(join(project, "audio", path), "-ar", String(rate), "-c:a", "libvorbis", "-q:a", String(quality));
}
const running = new Map();
/** Feeds one more piece of 32 bit floats to the encoder of a file, and waits for it after the last. */
async function encode(path, piece, last) {
  let job = running.get(path);
  if (!job) {
    const outputs = [];
    if (compare) outputs.push(...file(join(compare, path), "-c:a", "pcm_f32le"));
    else outputs.push(...vorbis(path));
    if (masters) outputs.push(...file(join(masters, path.replace(".ogg", ".flac")), "-c:a", "flac", "-sample_fmt", "s32"));
    job = ffmpeg("-f", "f32le", "-ar", "48000", "-ac", "2", "-i", "-", ...outputs);
    running.set(path, job);
  }
  if (!last) return new Promise((ok) => job.p.stdin.write(piece, ok));
  job.p.stdin.end(piece);
  running.delete(path);
  return job.done;
}
/** Tells the editor to import a file as a loop. A hair later, as the engine rounds down. */
function loop(path, offset) {
  const file = join(project, "audio", path + ".import");
  const old = existsSync(file) ? readFileSync(file, "utf8") : '[remap]\n\nimporter="oggvorbisstr"\ntype="AudioStreamOggVorbis"\n\n[params]\n\nloop=true\nloop_offset=0.0\n';
  writeFileSync(file, old.replace(/^loop=.*$/m, "loop=true").replace(/^loop_offset=.*$/m, "loop_offset=" + offset));
}

const server = await createServer({
  root: web, configFile: join(web, "vite.config.mjs"), logLevel: "error", cacheDir: "/tmp/lumen-vite-" + process.pid,
  server: { port: 0, host: "127.0.0.1", hmr: false, watch: null, fs: { strict: false } },
  plugins: [{
    name: "audio-files",
    configureServer(s) {
      s.middlewares.use("/__audio", (req, res) => {
        const { searchParams } = new URL(req.url, "http://x"), pieces = [];
        req.on("data", (d) => pieces.push(d)).on("end", () => {
          encode(searchParams.get("path"), Buffer.concat(pieces), searchParams.has("last")).then(() => res.end("ok"), (e) => { res.statusCode = 500; res.end(String(e)); });
        });
      });
    },
  }],
});
await server.listen();
const browser = await chromium.launch({ executablePath: existsSync("/opt/pw-browsers/chromium") ? "/opt/pw-browsers/chromium" : undefined });
let failed = false;
try {
  const page = await browser.newPage();
  page.setDefaultTimeout(0);
  page.on("pageerror", (e) => console.log("pageerror: " + e.stack));
  await page.route("**/export", (route) => route.fulfill({ contentType: "text/html", body: "<!doctype html><title>export</title>" }));
  await page.goto(`http://127.0.0.1:${server.httpServer.address().port}/export`);
  const all = await page.evaluate(async (url) => (window.audio = await import(url)).catalogue(), "/@fs" + join(here, "audio_page.mjs"));
  const wanted = (path) => !args.length || args.some((a) => path.startsWith(a));
  const make = async (path, what, ...rest) => {
    if (!wanted(path)) return null;
    if (edited) {
      await ffmpeg("-i", join(edited, path.replace(".ogg", ".flac")), ...vorbis(path)).done;
      return null;
    }
    const info = await page.evaluate(([what, rest, path]) => window.audio.deliver(window.audio[what], rest, path), [what, rest, path]);
    console.log(path.padEnd(44), info.seconds.toFixed(2).padStart(7), "s  peak", (20 * Math.log10(info.peak)).toFixed(1).padStart(6), "dB ", String(info.ms).padStart(6), "ms", info.loopFrom ?? "", info.loopTo ?? "");
    return info;
  };
  if (compare) {
    const list = JSON.parse(readFileSync(join(here, "audio_check.json"), "utf8"));
    for (const { path, what, args: rest } of list) await make(path, what, ...rest);
  } else {
    const catalogue = join(here, "audio_catalogue.json");
    for (const e of all.effects) {
      for (const scene of e.tonal ? all.scenes.map((s) => s.id) : [null])
        for (let take = 0; take < e.takes; take++) {
          const path = `effects/${scene ? scene + "/" : ""}${e.name.toLowerCase().replaceAll(".", "_")}_${take + 1}.ogg`;
          await make(path, "effect", e.name, take, scene ?? "menu");
        }
    }
    for (const { name, scene, takes } of all.specks)
      for (let take = 0; take < takes; take++) for (const part of ["dry", "hall"]) await make(`ambience/${name}_${take + 1}${part === "hall" ? "_hall" : ""}.ogg`, "speck", name, take, scene, part);
    for (const { id, layers } of all.scenes) {
      for (const [path, ...how] of [[`ambience/${id}_bed.ogg`, "bed", id], ...layers.map((l) => [`music/${id}/${l.name}.ogg`, "layer", id, l.name])]) {
        const info = await make(path, ...how);
        if (info) loop(path, info.loopFrom / 48000 + 2e-6);
      }
    }
    writeFileSync(catalogue, JSON.stringify(all, null, "\t") + "\n");
  }
} catch (e) {
  failed = true;
  console.log(String(e.stack ?? e));
} finally {
  await browser.close();
  await server.close();
}
process.exit(failed ? 1 : 0);
