// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

/** Development only (tools/listen.mjs): renders sound offline, measures it and draws it. */
import type { MusicId, SfxName } from "../../contracts";
import { Bank } from "../bank";
import { filter, hash, hz, ifft, rng, SR } from "../dsp";
import { INSTRUMENTS, renderNote, type InstrumentId } from "../instruments";
import { Mixer } from "../mixer";
import { Player } from "../player";
import { render } from "../render";
import { SCORES } from "../scores";
import { RECIPES } from "../sfx";
import { chord, KEYS, voicing } from "../theory";

export interface Take { name: string; l: Float32Array; r: Float32Array }
const names = Object.keys(RECIPES) as SfxName[];
const bank = new Bank(false);
/** How many times faster than real time the last piece was mixed. */
let speed = 0;

/** "music:vesper", "bed:neon", "scene:neon" (both), "sfx:card.play", "note:piano/60", "raw:sfx". */
export async function make(what: string, seconds: number, intensity: number, scene: MusicId): Promise<Take> {
  const [kind, name] = what.split(":");
  if (kind === "note") {
    const [inst, m] = name.split("/");
    const { x } = renderNote(inst as InstrumentId, Number(m), rng(hash(name)));
    return { name: what, l: x, r: x };
  }
  const recipe = RECIPES[name as SfxName];
  if (kind === "raw") {
    const { channels: [l, r] } = render({ kind: "sfx", name: name as SfxName, take: 0, scene });
    return { name: what, l, r };
  }
  const long = kind === "sfx" ? render({ kind: "sfx", name: name as SfxName, take: 0, scene }).channels[0].length / SR + (recipe.hall ? 2.9 : 1.1) : seconds;
  const ctx = new OfflineAudioContext(2, Math.round(long * SR), SR);
  const mixer = new Mixer(ctx, bank);
  mixer.volumes({ master: 1, music: kind === "bed" ? 0 : 1, effects: 1, ambience: kind === "music" ? 0 : 1 }, 0.0001);
  await mixer.furnish();
  if (kind === "sfx") {
    for (let take = 0; take < recipe.takes; take++) await bank.want({ kind: "sfx", name: name as SfxName, take, scene: recipe.tonal ? scene : "menu" });
    mixer.play(name as SfxName, scene, 0.3);
  } else if (kind === "crowd") {
    // Worst case: a storm of effects over loud music.
    for (const n of ["hit.heavy", "hit.light", "death", "sweep", "signature.hit", "enter.big", "block", "life.loss"] as SfxName[]) {
      for (let take = 0; take < RECIPES[n].takes; take++) await bank.want({ kind: "sfx", name: n, take, scene: RECIPES[n].tonal ? scene : "menu" });
      for (let i = 0; i < 6; i++) mixer.play(n, scene, 1 + i * 0.12 + n.length * 0.013, { pan: i / 3 - 1 });
    }
  }
  if (kind === "music" || kind === "bed" || kind === "scene" || kind === "crowd") {
    const p = new Player(ctx, mixer, bank, (kind === "crowd" ? scene : name) as MusicId, 0, intensity);
    await p.start(0.6);
    await p.prepare(seconds);
    p.pump(seconds);
  }
  const t0 = performance.now();
  const out = await ctx.startRendering();
  speed = Math.round((long * 10000) / (performance.now() - t0)) / 10;
  if (kind !== "sfx") bank.prune((k) => k.startsWith("space/"));
  return { name: what, l: out.getChannelData(0), r: out.getChannelData(1) };
}

/** ITU-R BS.1770 style loudness, gated. Good to a few tenths of a LU. */
export function lufs(l: Float32Array, r: Float32Array): number {
  const weigh = (x: Float32Array) => {
    // Shelf of +4 dB above 1.7 kHz, then a high-pass at 38 Hz.
    const y = filter(x.slice(), "hp", 38, 0.5), h = filter(x.slice(), "hp", 1500, 0.7);
    for (let i = 0; i < y.length; i++) y[i] += 0.585 * h[i];
    return y;
  };
  const a = weigh(l), b = weigh(r), win = Math.min(a.length, Math.round(0.4 * SR)), hop = Math.round(0.1 * SR);
  const blocks: number[] = [];
  for (let o = 0; o + win <= a.length; o += hop) {
    let s = 0;
    for (let i = o; i < o + win; i++) s += a[i] * a[i] + b[i] * b[i];
    blocks.push(s / win);
  }
  const mean = (xs: number[]) => xs.reduce((p, q) => p + q, 0) / Math.max(1, xs.length);
  const to = (e: number) => -0.691 + 10 * Math.log10(e + 1e-12);
  const loud = blocks.filter((e) => to(e) > -70);
  const gate = to(mean(loud)) - 10;
  return to(mean(loud.filter((e) => to(e) > gate)));
}

function spectrum(x: Float32Array, at: number, n: number): Float64Array {
  const re = new Float64Array(n), im = new Float64Array(n);
  for (let i = 0; i < n; i++) re[i] = (x[at + i] ?? 0) * (0.5 - 0.5 * Math.cos((2 * Math.PI * i) / n));
  ifft(re, im);
  const out = new Float64Array(n / 2);
  for (let i = 0; i < n / 2; i++) out[i] = (re[i] ** 2 + im[i] ** 2) / (n * n / 16);
  return out;
}
const BANDS: [string, number, number][] = [["sub", 20, 60], ["bass", 60, 200], ["lomid", 200, 500], ["mid", 500, 2000], ["pres", 2000, 5000], ["air", 5000, 20000]];

export function measure({ name, l, r }: Take) {
  let peak = 0, sum = 0, dcl = 0, clipped = 0, cross = 0, el = 0, er = 0, jump = 0;
  for (let i = 0; i < l.length; i++) {
    const a = Math.max(Math.abs(l[i]), Math.abs(r[i]));
    if (a > peak) peak = a;
    if (a >= 0.999) clipped++;
    sum += l[i] ** 2 + r[i] ** 2;
    dcl += l[i] + r[i];
    cross += l[i] * r[i];
    el += l[i] ** 2;
    er += r[i] ** 2;
    if (i) jump = Math.max(jump, Math.abs(l[i] - l[i - 1]));
  }
  const rms = Math.sqrt(sum / (2 * l.length));
  const n = 8192, avg = new Float64Array(n / 2);
  for (let o = 0; o < l.length; o += n / 2) spectrum(l, o, n).forEach((v, i) => { avg[i] += v; });
  let total = 0, centre = 0;
  avg.forEach((v, i) => { total += v; centre += v * i; });
  const bands = Object.fromEntries(BANDS.map(([b, lo, hi]) => {
    let e = 0;
    for (let i = Math.ceil((lo * n) / SR); i < (hi * n) / SR; i++) e += avg[i] ?? 0;
    return [b, +(10 * Math.log10(e / total + 1e-12)).toFixed(1)];
  }));
  // Silence inside the piece, and what is left at the very end.
  let run = 0, gap = 0;
  for (let i = 0; i < l.length; i++) { run = Math.abs(l[i]) < 1e-4 ? run + 1 : 0; if (run > gap) gap = run; }
  let tail = 0;
  for (let i = l.length - 240; i < l.length; i++) tail = Math.max(tail, Math.abs(l[i] ?? 0));
  const d = (x: number) => +(20 * Math.log10(x + 1e-9)).toFixed(1);
  return {
    name, sec: +(l.length / SR).toFixed(2), peak: d(peak), rms: d(rms), lufs: +lufs(l, r).toFixed(1), crest: +(d(peak) - d(rms)).toFixed(1),
    centroid: Math.round(((centre / total) * SR) / n), ...bands, corr: +(cross / Math.sqrt(el * er + 1e-20)).toFixed(2),
    clip: clipped, dc: +(dcl / (2 * l.length)).toFixed(5), first: d(Math.abs(l[0])), tail: d(tail), jump: +jump.toFixed(3), gap: +(gap / SR).toFixed(2), speed,
  };
}

/** Waveform above a log-frequency spectrogram, −84 to 0 dB. */
export function draw(takes: Take[], width: number, height: number): string {
  const c = document.createElement("canvas"), cols = Math.ceil(Math.sqrt(takes.length)), rows = Math.ceil(takes.length / cols);
  c.width = width;
  c.height = height;
  const g = c.getContext("2d")!;
  g.fillStyle = "#0b0d12";
  g.fillRect(0, 0, width, height);
  const w = Math.floor(width / cols), h = Math.floor(height / rows);
  takes.forEach(({ name, l, r }, k) => {
    const x0 = (k % cols) * w, y0 = Math.floor(k / cols) * h, W = w - 6, wave = Math.round(h * 0.2), H = h - wave - 16;
    const image = g.createImageData(W, H), n = 4096;
    const mid = l.map((v, i) => (v + r[i]) / 2);
    for (let x = 0; x < W; x++) {
      const at = Math.floor((x / W) * l.length), s = spectrum(mid, at - n / 2, n);
      for (let y = 0; y < H; y++) {
        const f = 30 * (16000 / 30) ** (1 - y / H), i = (f * n) / SR, j = Math.floor(i);
        const span = Math.max(1, Math.floor(i * 0.012));
        let e = s[j] * (1 - (i - j)) + (s[j + 1] ?? 0) * (i - j);
        for (let q = 1; q < span; q++) e = Math.max(e, s[j + q] ?? 0);
        const v = Math.min(1, Math.max(0, (10 * Math.log10(e + 1e-12) + 84) / 78));
        const p = (y * W + x) * 4;
        image.data[p] = 255 * Math.min(1, v * 1.9 - 0.25);
        image.data[p + 1] = 255 * Math.max(0, v * 1.7 - 0.7);
        image.data[p + 2] = 255 * (v < 0.45 ? v * 1.3 : Math.max(0, 0.95 - v) + (v > 0.85 ? (v - 0.85) * 5 : 0));
        image.data[p + 3] = 255;
      }
    }
    g.putImageData(image, x0 + 2, y0 + wave + 14);
    g.fillStyle = "#e8c98a";
    for (let x = 0; x < W; x++) {
      const a = Math.floor((x / W) * l.length), b = Math.floor(((x + 1) / W) * l.length);
      let m = 0;
      for (let i = a; i < b; i++) m = Math.max(m, Math.abs(l[i]));
      g.fillRect(x0 + 2 + x, y0 + 14 + (wave / 2) * (1 - m), 1, Math.max(1, wave * m));
    }
    g.font = "11px sans-serif";
    g.fillText(`${name}  ${(l.length / SR).toFixed(2)}s`, x0 + 4, y0 + 10);
    g.fillStyle = "#8fa3c0";
    for (const f of [100, 1000, 5000]) g.fillText(f < 1000 ? "100" : f / 1000 + "k", x0 + 3, y0 + wave + 14 + H * (1 - Math.log(f / 30) / Math.log(16000 / 30)));
  });
  return c.toDataURL("image/png");
}

/** Everything about the notes that can be proved without ears. */
export function theory(): string[] {
  const out: string[] = [];
  for (const [id, score] of Object.entries(SCORES) as [MusicId, (typeof SCORES)[MusicId]][]) {
    const r = rng(7), scale = new Set(KEYS[id].scale.map((s) => (s + KEYS[id].tonic) % 12));
    let notes = 0, off = 0, secs = 0, busiest = 0, clash = 0;
    const range = new Map<string, [number, number]>();
    const rubs = new Map<string, number>();
    const strangers = new Map<string, number>();
    for (let n = 0; n < 40; n++) {
      const page = score.compose(n, r);
      secs += (page.bars * page.bpb * 60) / score.bpm;
      const pitched = page.notes.filter((x) => !(INSTRUMENTS[score.parts[x.part].inst] as { drum?: boolean }).drum);
      for (const x of pitched) {
        notes++;
        if (!scale.has(x.midi % 12)) { off++; const k = `${page.bars}b:${x.midi % 12}`; strangers.set(k, (strangers.get(k) ?? 0) + 1); }
        const q = range.get(x.part) ?? [200, 0];
        range.set(x.part, [Math.min(q[0], x.midi), Math.max(q[1], x.midi)]);
      }
      for (let b = 0; b < page.bars * page.bpb; b += 0.5) {
        const now = pitched.filter((x) => x.beat <= b + 1e-6 && x.beat + Math.max(x.dur, 0.5) > b + 1e-6).sort((p, q) => p.midi - q.midi);
        busiest = Math.max(busiest, now.length);
        for (let i = 1; i < now.length; i++) if (now[i].midi - now[i - 1].midi === 1) {
          clash++;
          const k = [now[i - 1].part, now[i].part].sort().join("+");
          rubs.set(k, (rubs.get(k) ?? 0) + 1);
        }
      }
    }
    out.push(`${id}: ${notes} notes in ${(secs / 60).toFixed(1)} min, outside the key ${((100 * off) / notes).toFixed(1)}% ${JSON.stringify([...strangers])}, semitone rubs per minute ${(clash / (secs / 60)).toFixed(1)}, most notes at once ${busiest}`);
    out.push("   rubs " + [...rubs].sort((a, b) => b[1] - a[1]).slice(0, 8).map(([k, v]) => `${k} ${v}`).join(", "));
    out.push("   " + [...range].map(([p, [a, b]]) => `${p} ${a}-${b}`).join(", "));
  }
  // Voice leading: how far the hands travel.
  let prev: number[] | null = null;
  for (const c of "Dadd9 Bm7 Gmaj7 A7sus4 D/F# Gmaj9 Em7 Dadd9".split(" ")) {
    const v: number[] = voicing(chord(c), prev, 4, 52, 74);
    out.push(`   ${c}: ${v.join(" ")}${prev ? "  moves " + v.map((x, i) => x - prev![i]).join(" ") : ""}`);
    prev = v;
  }
  // Tuning of every pitched instrument, in cents.
  for (const id of Object.keys(INSTRUMENTS) as InstrumentId[]) {
    if ((INSTRUMENTS[id] as { drum?: boolean }).drum) continue;
    const bad = [40, 55, 67, 79].map((m) => {
      const { x, root } = renderNote(id, m, rng(m)), n = 2 ** 16, s = spectrum(x, 2400, n), f0 = hz(m);
      let best = 0, k = 0;
      for (let i = Math.floor((f0 * 0.97 * n) / SR); i <= (f0 * 1.03 * n) / SR; i++) if (s[i] > best) { best = s[i]; k = i; }
      const [a, b, c] = [s[k - 1], s[k], s[k + 1]].map((v) => Math.log(v + 1e-20));
      return Math.round(1200 * Math.log2((((k + (a - c) / (2 * (a - 2 * b + c))) * SR) / n) / root) * 10) / 10;
    });
    out.push(`   tuning ${id}: ${bad.join(" ")}`);
  }
  return out;
}
export const allSfx = () => names;
