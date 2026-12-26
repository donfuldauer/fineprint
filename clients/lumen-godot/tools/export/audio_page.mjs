// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Runs in the browser, served by audio.mjs: drives the web version's own synthesis offline.
import { Bank } from "/src/audio/bank.ts";
import { impulse, SR } from "/src/audio/dsp.ts";
import { Mixer } from "/src/audio/mixer.ts";
import { Player } from "/src/audio/player.ts";
import { render } from "/src/audio/render.ts";
import { SCORES } from "/src/audio/scores.ts";
import { BEDS, RECIPES, speckTakes } from "/src/audio/sfx.ts";

const bank = new Bank(false);
const SCENES = Object.keys(SCORES);
/** Lengths are whole render quanta, so every pass of a loop is computed the same way. */
const QUANTUM = 128 / SR;

/**
 * The written music of a scene: sections before the loop (heard once), sections of the loop, and
 * for how many seconds the end of the loop still rings over its beginning.
 */
const FORMS = {
  menu: { intro: 1, loop: 7, ring: 13 },
  ziggurat: { intro: 1, loop: 11, ring: 10 },
  vesper: { intro: 0, loop: 9, ring: 13 },
  neon: { intro: 1, loop: 8, ring: 11 },
  meridian: { intro: 0, loop: 4, ring: 16 },
};
/** Quiet layers that share the file, and with it the ramp, of a louder one close by. */
const SHARED = { ziggurat: { marimba: ["shaker", "wood"] } };

/** Everything that audio_build.gd and audio.mjs need to know. */
export function catalogue() {
  const seconds = (name) => +(render({ kind: "sfx", name, take: 0, scene: "menu" }).channels[0].length / SR).toFixed(3);
  const effects = Object.entries(RECIPES).map(([name, { make, peak, ...rest }]) => ({ name, body: seconds(name), ...rest }));
  const scenes = SCENES.map((id) => ({
    id, layers: layers(id).map(({ name, on }) => ({ name, on: on ?? null })),
    bed: BEDS[id].gain,
    specks: BEDS[id].specks.map(([name, every, gain, hall]) => ({ name, every, gain, hall })),
  }));
  const specks = Object.fromEntries(scenes.flatMap((s) => s.specks.map((k) => [k.name, s.id])).reverse());
  return { effects, scenes, specks: Object.entries(specks).map(([name, scene]) => ({ name, scene, takes: speckTakes(name) })) };
}

/** Parts that fade in together form a layer. Parts without a ramp form "base". */
function layers(id) {
  const { parts } = SCORES[id], found = new Map([["base", { name: "base", parts: [] }]]);
  const guest = new Map(Object.entries(SHARED[id] ?? {}).flatMap(([host, list]) => list.map((p) => [p, host])));
  for (const [name, part] of Object.entries(parts)) {
    if (!part.on) found.get("base").parts.push(name);
    else if (!guest.has(name)) found.set(name, { name, on: part.on, parts: [name] });
  }
  for (const [name, host] of guest) found.get(host).parts.push(name);
  return [...found.values()];
}

const SPACE = { room: impulse("room"), hall: impulse("hall") };
/** Room and hall as in mixer.ts, without its compressors. */
function rooms(ctx) {
  const wet = (kind, level) => {
    const c = ctx.createConvolver(), g = ctx.createGain(), b = ctx.createBuffer(2, SPACE[kind][0].length, SR);
    SPACE[kind].forEach((x, i) => b.copyToChannel(x, i));
    c.buffer = b;
    g.gain.value = level;
    c.connect(g).connect(ctx.destination);
    return c;
  };
  return { dry: ctx.destination, room: wet("room", 0.9), hall: wet("hall", 0.95) };
}
const stereo = (b) => [b.getChannelData(0), b.getChannelData(1)];

/** One sound with its own share of room and hall, cut where nothing is left to hear. */
async function wetten(channels, { dry = 1, room = 0, hall = 0 }) {
  const tail = hall ? 4.4 : room ? 1.25 : 0;
  const ctx = new OfflineAudioContext(2, channels[0].length + Math.round(tail * SR), SR);
  const to = rooms(ctx), src = ctx.createBufferSource(), b = ctx.createBuffer(2, channels[0].length, SR);
  channels.forEach((x, i) => b.copyToChannel(x, i));
  src.buffer = b;
  for (const [amount, send] of [[dry, to.dry], [room, to.room], [hall, to.hall]]) {
    if (!amount) continue;
    const g = ctx.createGain();
    g.gain.value = amount;
    src.connect(g).connect(send);
  }
  src.start();
  return trim(stereo(await ctx.startRendering()), tail ? 58 : 90);
}
function trim([l, r], range) {
  let peak = 0;
  for (let i = 0; i < l.length; i++) peak = Math.max(peak, Math.abs(l[i]), Math.abs(r[i]));
  const floor = peak * 10 ** (-range / 20), fade = Math.round(0.2 * SR);
  let end = l.length;
  while (end > 1 && Math.abs(l[end - 1]) < floor && Math.abs(r[end - 1]) < floor) end--;
  const n = Math.min(l.length, end + fade), out = [l.slice(0, n), r.slice(0, n)];
  if (n < l.length) for (const x of out) for (let i = 0; i < fade; i++) x[n - 1 - i] *= i / fade;
  return out;
}

export const effect = async (name, take, scene) => {
  const { room, hall } = RECIPES[name];
  return { pcm: await wetten(render({ kind: "sfx", name, take, scene }).channels, { room, hall }) };
};
export const speck = async (name, take, scene, part) =>
  ({ pcm: await wetten(render({ kind: "speck", name, take, scene }).channels, part === "hall" ? { dry: 0, hall: 1 } : {}) });
/** The bed repeats without a seam. One more second in front gives the decoder a run-up. */
export function bed(scene) {
  const run = SR;
  const pcm = render({ kind: "bed", scene }).channels.map((x) => {
    const y = new Float32Array(x.length + run);
    y.set(x.subarray(x.length - run));
    y.set(x, run);
    return y;
  });
  return { pcm, loopFrom: run, loopTo: pcm[0].length };
}

/** Writes the arrangement of a scene with the web player: notes with their exact times. */
async function write(player, id) {
  const form = FORMS[id];
  const snap = () => { player.written = Math.ceil(player.written / QUANTUM - 1e-6) * QUANTUM; };
  player.written = 4 * QUANTUM;
  const start = player.written;
  for (let i = 0; i < form.intro; i++) await player.write(0);
  snap();
  const from = player.written, before = player.queue.length;
  for (let i = 0; i < form.loop; i++) await player.write(0);
  snap();
  const to = player.written, period = to - from;
  // write() sorts, so take the notes of the loop by time: a section never starts early.
  const again = player.queue.slice(before).filter((q) => q.at < from + form.ring + 1).map((q) => ({ ...q, at: q.at + period }));
  player.queue.push(...again);
  // The hand of the player trembles in step with the loop. An oscillator drifts too much for that.
  for (const ch of player.channels.values()) {
    if (!ch.lfo) continue;
    const { ctx } = player, n = Math.round(period * SR), turns = Math.round(ch.lfo.frequency.value * period);
    const wave = ctx.createBuffer(1, n, SR), x = wave.getChannelData(0);
    for (let i = 0; i < n; i++) x[i] = Math.sin((2 * Math.PI * turns * i) / n);
    ch.lfo = ctx.createBufferSource();
    ch.lfo.buffer = wave;
    ch.lfo.loop = true;
    // A source that is connected to nothing stands still, so keep it running between the notes.
    const mute = ctx.createGain();
    mute.gain.value = 0;
    ch.lfo.connect(mute).connect(ctx.destination);
    ch.lfo.start();
  }
  const ring = Math.round(form.ring * SR);
  return { start, loopFrom: Math.round(from * SR) + ring, loopTo: Math.round(to * SR) + ring };
}
/** Starts notes a little ahead, so that the graph stays small. */
async function run(ctx, player, begin) {
  const step = 2, end = ctx.length / SR;
  const feed = (until) => {
    let i = 0;
    while (i < player.queue.length && player.queue[i].at < until) begin(player.queue[i++]);
    player.queue.splice(0, i);
  };
  feed(step + 1);
  for (let t = step; t < end; t += step) void ctx.suspend(t).then(() => { feed(t + step + 1); return ctx.resume(); });
  return stereo(await ctx.startRendering());
}

async function stem(id, parts, pumped) {
  // The length is only known after writing, so write twice.
  const compose = async (ctx) => {
    const sends = rooms(ctx), player = new Player(ctx, { music: { sends }, ambience: { sends } }, bank, id, 0, 1);
    for (const g of player.fader.nodes) g.gain.value = 1;
    return { player, ...(await write(player, id)) };
  };
  const { loopFrom, loopTo } = await compose(new OfflineAudioContext(2, 128, SR));
  const ctx = new OfflineAudioContext(2, loopTo, SR), { player } = await compose(ctx);
  const breathe = player.sidechain.bind(player);
  player.sidechain = () => {};
  const pcm = await run(ctx, player, (q) => {
    if (pumped && q.part === "kick") breathe(q);
    if (parts.includes(q.part)) player.voice(q);
  });
  return { pcm, loopFrom, loopTo };
}
export async function layer(id, name) {
  const { parts } = SCORES[id], { parts: own } = layers(id).find((l) => l.name === name);
  if (name === "base") return stem(id, own, false);
  const out = await stem(id, own, true);
  if (name !== "kick") return out;
  // The base breathes with the drum as far as the drum is heard. That share is part of the drum's
  // layer: what the base sounds like with breathing, minus without.
  const followers = Object.keys(parts).filter((p) => parts[p].pump && !parts[p].on);
  const [wet, dry] = [await stem(id, followers, true), await stem(id, followers, false)];
  out.pcm.forEach((x, c) => { for (let i = 0; i < x.length; i++) x[i] += wet.pcm[c][i] - dry.pcm[c][i]; });
  return out;
}

/* ------------------------------------------------- the web version, to compare -- */

/** The same notes through the unchanged web player and mixer. Moves are [time, new intensity]. */
export async function reference(id, intensity, seconds, moves = []) {
  const ctx = new OfflineAudioContext(2, Math.round(seconds * SR), SR), mixer = new Mixer(ctx, bank);
  mixer.volumes({ master: 1, music: 1, effects: 1, ambience: 0 }, 0.0001);
  await mixer.furnish();
  const player = new Player(ctx, mixer, bank, id, 0, intensity);
  for (const g of player.fader.nodes) g.gain.value = player.swell();
  await write(player, id);
  player.started = true;
  for (const [at, x] of moves) void ctx.suspend(at).then(() => { player.setIntensity(x); return ctx.resume(); });
  // The live player leaves out notes that nobody would hear. After a move they would be missing.
  const always = (q) => { const ch = player.channels.get(q.part), { level } = ch; ch.level = 1; player.voice(q); ch.level = level; };
  return { pcm: await run(ctx, player, moves.length ? always : (q) => player.voice(q)) };
}
/** The place without its music. Specks come at random, so only levels and colour compare. */
export async function ambience(id, seconds) {
  const ctx = new OfflineAudioContext(2, Math.round(seconds * SR), SR), mixer = new Mixer(ctx, bank);
  mixer.volumes({ master: 1, music: 0, effects: 1, ambience: 1 }, 0.0001);
  await mixer.furnish();
  const player = new Player(ctx, mixer, bank, id, 0, 0);
  await player.start(0.6);
  await player.prepare(0);
  player.queue = [];
  player.written = Infinity;
  player.pump(seconds);
  return { pcm: stereo(await ctx.startRendering()) };
}
/** Effects through the web mixer: [[name, at, options], ...]. */
export async function effects(list, scene, seconds) {
  const ctx = new OfflineAudioContext(2, Math.round(seconds * SR), SR), mixer = new Mixer(ctx, bank);
  mixer.volumes({ master: 1, music: 1, effects: 1, ambience: 1 }, 0.0001);
  await mixer.furnish();
  for (const [name] of list) {
    const { takes, tonal } = RECIPES[name];
    for (let take = 0; take < takes; take++) await bank.want({ kind: "sfx", name, take, scene: tonal ? scene : "menu" });
  }
  // Always the first take, no random gain or pitch, so that both versions play the same.
  mixer.turn.set = () => mixer.turn;
  for (const [name, at, options] of list) {
    let calls = 0;
    mixer.r = () => (calls++ ? 0.5 : 0);
    mixer.voices = mixer.voices.filter((v) => v.end > at);
    mixer.play(name, scene, at, options);
  }
  return { pcm: stereo(await ctx.startRendering()) };
}
/** A plain signal through the web master chain, to match the compressors. */
export async function chain(levels, seconds) {
  const ctx = new OfflineAudioContext(2, Math.round(levels.length * seconds * SR), SR), mixer = new Mixer(ctx, bank);
  mixer.volumes({ master: 1, music: 1, effects: 1, ambience: 1 }, 0.0001);
  const o = ctx.createOscillator(), g = ctx.createGain();
  o.frequency.value = 1000;
  levels.forEach((l, i) => g.gain.setValueAtTime(10 ** (l / 20), i * seconds));
  o.connect(g).connect(mixer.effects.sends.dry);
  o.start();
  return { pcm: stereo(await ctx.startRendering()) };
}

/** Sends the samples of a result to audio.mjs as interleaved 32 bit floats. */
export async function deliver(what, args, path) {
  const t = performance.now(), { pcm: [l, r], ...info } = await what(...args);
  const x = new Float32Array(l.length * 2);
  let peak = 0;
  for (let i = 0; i < l.length; i++) {
    x[i * 2] = l[i];
    x[i * 2 + 1] = r[i];
    peak = Math.max(peak, Math.abs(l[i]), Math.abs(r[i]));
  }
  // In pieces, because the browser driver keeps a copy of every request.
  const piece = 2 ** 21;
  for (let at = 0; at < x.length; at += piece) {
    const last = at + piece >= x.length ? "&last" : "";
    const answer = await fetch(`/__audio?path=${encodeURIComponent(path)}${last}`, { method: "POST", body: x.slice(at, at + piece) });
    if (!answer.ok) throw new Error(await answer.text());
  }
  bank.prune((k) => k.startsWith("space/") || k.startsWith("note/") && what === layer);
  return { ...info, seconds: l.length / SR, peak, ms: Math.round(performance.now() - t) };
}
