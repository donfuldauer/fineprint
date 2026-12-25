// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { MusicId } from "../contracts";

/** Notes, scales, chords and voice leading. No sound in here. */
export const PITCH: Record<string, number> = { C: 0, D: 2, E: 4, F: 5, G: 7, A: 9, B: 11 };
const pc = (name: string) => {
  let p = PITCH[name[0]];
  for (const c of name.slice(1)) p += c === "#" ? 1 : c === "b" ? -1 : 0;
  return (p + 12) % 12;
};
/** "F#4" to a MIDI number. */
export function midi(note: string): number {
  const m = /^([A-G])([#b]*)(-?\d)$/.exec(note);
  if (!m) throw new Error("Bad note " + note);
  let p = PITCH[m[1]] + (Number(m[3]) + 1) * 12;
  for (const c of m[2]) p += c === "#" ? 1 : -1;
  return p;
}

export interface Key { tonic: number; scale: number[] }
const MODES = {
  major: [0, 2, 4, 5, 7, 9, 11],
  minor: [0, 2, 3, 5, 7, 8, 10],
  dorian: [0, 2, 3, 5, 7, 9, 10],
  lydian: [0, 2, 4, 6, 7, 9, 11],
};
const key = (tonic: string, mode: keyof typeof MODES): Key => ({ tonic: pc(tonic), scale: MODES[mode] });
/** Home key of every scene. Tonal effects follow it. */
export const KEYS: Record<MusicId, Key> = {
  menu: key("D", "major"),
  ziggurat: key("G", "major"),
  vesper: key("G", "minor"),
  neon: key("E", "dorian"),
  meridian: key("Db", "lydian"),
};
/**
 * The Lumen motif as scale degrees: 5 1 2 5 3. A rising fourth, a step, a leap of a fourth,
 * and a last note that tells you which world you are in: major, minor or lydian light.
 */
export const MOTIF = [5, 8, 9, 12, 10];

/** Scale degree (1 = tonic, 8 = the tonic above) in the octave around `base`. */
export function degree(k: Key, n: number, base = 60): number {
  const root = base + ((k.tonic - base) % 12 + 18) % 12 - 6;
  const i = n - 1, oct = Math.floor(i / 7);
  return root + oct * 12 + k.scale[i - oct * 7];
}

const QUALITY: Record<string, number[]> = {
  "": [0, 4, 7], m: [0, 3, 7], "7": [0, 4, 7, 10], maj7: [0, 4, 7, 11], m7: [0, 3, 7, 10], "6": [0, 4, 7, 9], m6: [0, 3, 7, 9],
  add9: [0, 4, 7, 2], madd9: [0, 3, 7, 2], maj9: [0, 4, 7, 11, 2], m9: [0, 3, 7, 10, 2], sus4: [0, 5, 7], sus2: [0, 2, 7],
  "7sus4": [0, 5, 7, 10], m7b5: [0, 3, 6, 10], "maj7#11": [0, 4, 11, 6], "69": [0, 4, 7, 9, 2], "5": [0, 7], "7b9": [0, 4, 7, 10, 1],
};
export interface Chord { name: string; bass: number; pcs: number[] }
/** "Gmaj7/B" to pitch classes. */
export function chord(name: string): Chord {
  const m = /^([A-G][#b]?)([^/]*)(?:\/([A-G][#b]?))?$/.exec(name);
  const q = m && QUALITY[m[2]];
  if (!m || !q) throw new Error("Bad chord " + name);
  const root = pc(m[1]);
  return { name, bass: m[3] ? pc(m[3]) : root, pcs: q.map((i) => (root + i) % 12) };
}
/** The pitch of class `p` at or above `floor`. */
export const above = (p: number, floor: number) => floor + ((p - floor) % 12 + 12) % 12;

/**
 * Picks `n` chord notes between lo and hi: every colour of the chord if it fits, no mud,
 * and the shortest way from the previous voicing.
 */
export function voicing(c: Chord, prev: number[] | null, n: number, lo: number, hi: number, avoid?: number[]): number[] {
  const pool: number[] = [];
  for (let p = lo; p <= hi; p++) if (c.pcs.includes(p % 12)) pool.push(p);
  let best: number[] = [], cost = Infinity;
  const pick: number[] = [];
  const walk = (from: number) => {
    if (pick.length === n) {
      let s = 0;
      const have = new Set(pick.map((p) => p % 12));
      // Thirds and sevenths say more than roots and fifths.
      c.pcs.forEach((p, i) => { if (!have.has(p)) s += i === 0 ? 2 : i === 2 ? 3 : 9; });
      s += (n - have.size) * 1.5;
      if (avoid) for (const p of pick) if (avoid.some((q) => Math.abs(p - q) === 1)) s += 12;
      for (let i = 1; i < n; i++) {
        const gap = pick[i] - pick[i - 1];
        if (gap === 1) s += 9;
        if (gap === 2) s += 1.5;
        if (pick[i - 1] < 52 && gap < 5) s += 6;
        if (gap > 9) s += (gap - 9) * 1.5;
      }
      if (prev && prev.length === n) for (let i = 0; i < n; i++) s += Math.abs(pick[i] - prev[i]) ** 1.3;
      else s += Math.abs(pick.reduce((a, b) => a + b, 0) / n - (lo + hi) / 2);
      if (s < cost) { cost = s; best = [...pick]; }
      return;
    }
    for (let i = from; i < pool.length; i++) {
      pick.push(pool[i]);
      walk(i + 1);
      pick.pop();
    }
  };
  walk(0);
  return best.length ? best : pool.slice(0, n);
}
/** Chord notes climbing from the bass, for arpeggios. */
export function ladder(c: Chord, floor: number, count: number, skipBass = false): number[] {
  const out = skipBass ? [] : [above(c.bass, floor)];
  let p = (out[0] ?? floor - 1) + 1;
  while (out.length < count) {
    if (c.pcs.includes(((p % 12) + 12) % 12) && (!out.length || p - out[out.length - 1] > 1) && !(p < 50 && p - (out.at(-1) ?? 0) < 7)) out.push(p);
    p++;
  }
  return out;
}
