// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { MusicId } from "../contracts";
import { between, type Rng } from "./dsp";
import type { InstrumentId } from "./instruments";
import { chord, degree, KEYS, ladder, midi, MOTIF, voicing, type Chord } from "./theory";

export interface Part {
  inst: InstrumentId;
  gain: number;
  pan?: number;
  room?: number;
  hall?: number;
  echo?: number;
  /** Layer: silent below the first intensity, full above the second. Absent = always on. */
  on?: [number, number];
  /** Layer that steps back when things get heated: full below, quiet above. */
  off?: [number, number];
  attack?: number;
  release?: number;
  /** Low-pass at full velocity. Softer notes are darker. */
  cut?: number;
  vibrato?: number;
  /** Follows the kick drum. */
  pump?: number;
  /** Timing looseness in seconds. */
  loose?: number;
}
export interface Note { part: string; beat: number; midi: number; dur: number; vel: number }

/** A section of a piece: bars of notes that belong together. */
export class Page {
  readonly notes: Note[] = [];
  /** Slows down gently at the end. */
  rit = false;
  constructor(readonly bars: number, readonly bpb: number) {}
  add(part: string, beat: number, pitch: number, dur: number, vel: number) {
    if (beat < this.bars * this.bpb - 1e-6) this.notes.push({ part, beat, midi: pitch, dur, vel });
  }
  /**
   * "A4/1 D5/1.5 r/.5 | F#5/3": notes with lengths in beats, bars checked. Velocity
   * follows the line: higher and longer notes lead, phrases breathe over four bars.
   */
  melody(part: string, text: string, o: { bar?: number; up?: number; vel?: number; legato?: number; grace?: Rng; delay?: number; keep?: (i: number) => boolean } = {}) {
    let index = 0;
    text.split("|").forEach((bar, b) => {
      let at = 0;
      for (const token of bar.trim().split(/\s+/)) {
        const [name, len] = token.split("/");
        const dur = Number(len);
        const beat = ((o.bar ?? 0) + b) * this.bpb + at + (o.delay ?? 0);
        at += dur;
        if (name === "r" || (o.keep && !o.keep(index++))) continue;
        const m = midi(name) + (o.up ?? 0);
        const arch = 0.86 + 0.14 * Math.sin((Math.PI * ((b % 4) + at / this.bpb)) / 4);
        const vel = (o.vel ?? 0.7) * arch * (dur >= 1.5 ? 1.04 : 0.95);
        if (o.grace && dur >= 1 && o.grace() < 0.3) this.add(part, beat - 0.12, m + (o.grace() < 0.6 ? 2 : -1), 0.12, vel * 0.55);
        this.add(part, beat, m, dur * (o.legato ?? 1), vel);
      }
      if (Math.abs(at - this.bpb) > 1e-6) throw new Error(`Bar ${b + 1} of ${part} has ${at} beats: ${bar}`);
    });
    return this;
  }
  /**
   * Held chords with voice leading. `avoid` takes the voicings of another part, so that two
   * choirs never rub a semitone against each other.
   * Repeated voices are tied over instead of struck again.
   */
  chords(part: string, list: Chord[], o: { n?: number; lo?: number; hi?: number; vel?: number; bars?: number; avoid?: number[][] } = {}): number[][] {
    let prev: number[] | null = null;
    const all: number[][] = [];
    const span = (o.bars ?? this.bars / list.length) * this.bpb;
    const open: (Note | undefined)[] = [];
    list.forEach((c, i) => {
      const v = voicing(c, prev, o.n ?? 4, o.lo ?? 52, o.hi ?? 74, o.avoid?.[i]);
      const beat = i * span;
      all.push(v);
      v.forEach((m, k) => {
        const held = open[k];
        if (held?.midi === m) held.dur += span;
        else {
          // Phrases rise toward their third bar and settle.
          const arch = 0.84 + 0.16 * Math.sin((Math.PI * (((i * span) / this.bpb) % 4 + 0.6)) / 4);
          this.add(part, beat, m, span, (o.vel ?? 0.5) * arch);
          open[k] = this.notes.at(-1);
        }
      });
      prev = v;
      // Everybody takes a breath at the end of a phrase.
      if (((i + 1) * span) % (this.bpb * 4) < 1e-6) {
        for (const n of open) if (n) n.dur -= Math.min(0.75, span * 0.25);
        open.length = 0;
      }
    });
    return all;
  }
  bass(part: string, list: Chord[], o: { lo?: number; vel?: number; bars?: number; pattern?: [number, number, number][] } = {}) {
    const span = (o.bars ?? this.bars / list.length) * this.bpb;
    list.forEach((c, i) => {
      const lo = o.lo ?? 31, root = lo + ((c.bass - lo) % 12 + 12) % 12;
      for (const [at, step, dur] of o.pattern ?? [[0, 0, span]]) if (at < span) this.add(part, i * span + at, root + step, dur, (o.vel ?? 0.6) * (at ? 0.85 : 1));
    });
  }
  /** Broken chords. `pattern` indexes the chord climbing from `lo`; null rests. */
  arp(part: string, list: Chord[], pattern: (number | null)[], step: number, o: { lo: number; vel?: number; dur?: number; bars?: number; skipBass?: boolean; r?: Rng; drop?: number }) {
    const span = (o.bars ?? this.bars / list.length) * this.bpb;
    const size = Math.max(...pattern.map((p) => p ?? 0)) + 1;
    list.forEach((c, i) => {
      const notes = ladder(c, o.lo, size, o.skipBass);
      for (let k = 0; k * step < span - 1e-6; k++) {
        const p = pattern[(k + Math.round((i * span) / step)) % pattern.length];
        if (p === null || (o.drop && o.r && k && o.r() < o.drop)) continue;
        const beat = i * span + k * step;
        const strong = Math.abs(beat % this.bpb) < 1e-6 ? 1.12 : Math.abs(beat % 1) < 1e-6 ? 1 : 0.88;
        this.add(part, beat, notes[p], o.dur ?? step * 2, (o.vel ?? 0.5) * strong);
      }
    });
  }
  /** "x..o" drum grid: x strong, o soft, . rest, * accent. */
  drum(part: string, grid: string, step: number, vel: number, o: { bars?: number[]; r?: Rng } = {}) {
    const cells = grid.replace(/[\s|]/g, "");
    const steps = Math.round((this.bars * this.bpb) / step);
    for (let k = 0; k < steps; k++) {
      const bar = Math.floor((k * step) / this.bpb + 1e-6);
      if (o.bars && !o.bars.includes(bar)) continue;
      const c = cells[k % cells.length];
      if (c === ".") continue;
      const v = vel * (c === "*" ? 1.2 : c === "x" ? 1 : 0.5);
      this.add(part, k * step, o.r ? Math.floor(o.r() * 4) : k % 4, step, o.r ? v * between(o.r, 0.86, 1.08) : v);
    }
  }
  /** The Lumen motif in this key. */
  motif(part: string, k: MusicId, beat: number, base: number, rhythm: number[], vel: number) {
    let at = beat;
    MOTIF.forEach((d, i) => {
      this.add(part, at, degree(KEYS[k], d, base), rhythm[i] * 1.05, vel * (i === 3 ? 1.08 : i === 4 ? 0.95 : 0.88));
      at += rhythm[i];
    });
  }
}

export interface Score {
  /** Quarter notes per minute, and quarter notes per bar. */
  bpm: number;
  bpb: number;
  trim: number;
  /** Echo time in beats. */
  echo: number;
  swing?: number;
  parts: Record<string, Part>;
  /** Writes section `n`. The piece never ends and never repeats exactly. */
  compose(n: number, r: Rng): Page;
}
const cs = (text: string) => text.trim().split(/\s+/).map(chord);
const maybe = (r: Rng, p: number) => r() < p;

/* ===================================================================== menu ==
   D major, 4/4, unhurried. Felt piano states the theme, a cello answers, strings and
   horns lift it, a harp interlude lets the room ring.                              */

const MENU_A = cs("Dadd9 Bm7 Gmaj7 A7sus4 D/F# Gmaj9 Em7 Dadd9");
const MENU_A_TUNE =
  "A4/1 D5/1.5 E5/.5 A5/1 | F#5/2.5 E5/.5 D5/1 | B4/1 D5/1.5 E5/.5 F#5/1 | E5/3 r/1 |" +
  "A4/1 D5/1.5 E5/.5 A5/1 | B5/2 A5/1 F#5/1 | G5/1.5 F#5/.5 E5/1 B4/1 | D5/3 r/1";
const MENU_A_VARIED =
  "A4/1 D5/1.5 E5/.5 A5/1 | F#5/1.5 G5/.5 F#5/.5 E5/.5 D5/1 | B4/1 D5/1.5 E5/.5 F#5/.5 G5/.5 | E5/3 r/1 |" +
  "A4/1 D5/1.5 E5/.5 A5/1 | D6/1.5 B5/.5 A5/1 F#5/1 | G5/1 B5/1 E5/1 F#5/1 | D5/3 r/1";
const MENU_B = cs("Bm7 F#m7 G6 D/F# Em9 Gm6 D/A A7sus4");
const MENU_B_TUNE =
  "F#5/2 D5/1 C#5/1 | C#5/1.5 B4/.5 A4/2 | B4/1 D5/1 G5/1.5 F#5/.5 | F#5/2 E5/1 D5/1 |" +
  "G5/1.5 F#5/.5 E5/1 B4/1 | Bb4/1 D5/1 E5/2 | F#5/2 A5/1 F#5/1 | E5/3 r/1";
const MENU_C = cs("Dmaj9 Gmaj9 Dmaj9 Gmaj9 Bm9 Em9 Gmaj9 A7sus4");

const menu: Score = {
  bpm: 69, bpb: 4, trim: 5, echo: 1.5,
  parts: {
    piano: { inst: "piano", gain: 0.5, pan: -0.08, room: 0.3, hall: 0.22, cut: 8000, release: 0.5, loose: 0.012 },
    left: { inst: "piano", gain: 0.36, pan: -0.16, room: 0.3, hall: 0.16, cut: 2600, release: 0.6, loose: 0.012 },
    cello: { inst: "cello", gain: 0.3, pan: 0.2, room: 0.2, hall: 0.36, attack: 0.16, release: 0.28, cut: 3600, vibrato: 0.0042 },
    pad: { inst: "pad", gain: 0.13, hall: 0.3, attack: 1.6, release: 2.2, cut: 1700 },
    strings: { inst: "strings", gain: 0.13, hall: 0.4, attack: 0.9, release: 1.4, cut: 2800, on: [0, 0.25] },
    horn: { inst: "horn", gain: 0.2, pan: -0.25, hall: 0.45, attack: 0.18, release: 0.4, cut: 1500, on: [0.1, 0.4] },
    harp: { inst: "harp", gain: 0.26, pan: 0.34, room: 0.22, hall: 0.36, echo: 0.1, cut: 6500, loose: 0.01 },
    chime: { inst: "chime", gain: 0.1, pan: -0.4, hall: 0.6, echo: 0.2, cut: 5200 },
    sub: { inst: "sub", gain: 0.12, attack: 0.25, release: 0.6 },
    timpani: { inst: "timpani", gain: 0.3, pan: 0.1, hall: 0.4, on: [0.4, 0.75] },
  },
  compose(n, r) {
    const at = n % 7, later = n >= 7;
    if (n === 0 || at === 4) {
      const long = at === 4;
      const p = new Page(long ? 8 : 4, 4), list = long ? MENU_C : MENU_C.slice(0, 4);
      p.arp("harp", list, long ? [0, 1, 2, 3, 4, 3, 5, null] : [0, 1, 2, 3, 4, null, 3, null], 0.5, { lo: 50, vel: 0.5, dur: 3 });
      p.chords("pad", list, { vel: 0.5 });
      p.bass("sub", list, { vel: 0.45, lo: 33 });
      if (long) {
        p.motif("chime", "menu", 4, 74, [1, 1.5, 0.5, 1, 4], 0.6);
        p.motif("chime", "menu", 20, 74, [1, 1.5, 0.5, 1, 3], 0.5);
        p.melody("cello", "r/4 | D4/3 E4/1 | F#4/4 | B3/2 D4/2 | F#4/3 E4/1 | G4/2 F#4/1 E4/1 | D4/4 | E4/4", { vel: 0.5 });
      }
      p.rit = long;
      return p;
    }
    const p = new Page(8, 4);
    const second = at === 3 || at === 6;
    const list = second ? MENU_B : MENU_A, tune = second ? MENU_B_TUNE : later || at === 5 ? MENU_A_VARIED : MENU_A_TUNE;
    const full = at === 5 || at === 6;
    // The hands of the pianist.
    p.arp("left", list, full ? [0, 1, 2, 3, 4, 3, 2, 1] : [0, 1, 2, 3, 2, null, 1, null], 0.5, { lo: 38, vel: full ? 0.5 : 0.42, dur: 1.8, r, drop: 0.06 });
    if (at === 2) {
      p.melody("cello", tune, { up: -12, vel: 0.72, legato: 1.02 });
      p.melody("piano", "r/4 | r/2 A5/.5 B5/.5 r/1 | r/4 | r/1 A5/.5 B5/.5 D6/2 | r/4 | r/4 | r/2 D6/1 B5/1 | A5/4", { vel: 0.4 });
    } else {
      p.melody("piano", tune, { vel: full ? 0.8 : 0.66, legato: 1.3 });
      if (full) p.melody(at === 5 ? "horn" : "cello", tune, { up: -12, vel: 0.62 });
      else if (at === 3) p.melody("cello", "B3/4 | A3/4 | G3/2 B3/2 | A3/4 | B3/2 G3/2 | G3/3 Bb3/1 | A3/4 | A3/2 G3/2", { vel: 0.5 });
    }
    const bed = p.chords("pad", list, { vel: 0.45 });
    if (at !== 1 || later) p.chords("strings", list, { vel: full ? 0.7 : 0.5, lo: 55, hi: 78, avoid: bed });
    p.bass("sub", list, { vel: 0.5, lo: 33 });
    if (full) {
      p.arp("harp", list, [2, 3, 4, 5, 6, 5, 4, 3], 0.5, { lo: 50, vel: 0.36, dur: 2 });
      p.drum("timpani", "x...", 1, 0.5, { bars: [3, 7] });
    }
    if (second || maybe(r, 0.5)) p.add("chime", 28, midi("A5"), 3, 0.5), p.add("chime", 29.5, midi("E6"), 3, 0.36);
    p.rit = second;
    return p;
  },
};

/* ================================================================= ziggurat ==
   G major with a sunlit flat seventh, 6/8. Thumb piano, wooden flute, hand drums.  */

const ZIG_A = cs("Gadd9 Gadd9 Cmaj7 Cmaj7 Em7 D Cadd9 Dsus4");
const ZIG_A_TUNE =
  "D5/.5 G5/1 A5/.5 D6/1 | B5/2.5 r/.5 | G5/.5 A5/1 B5/.5 C6/.5 B5/.5 | G5/2 r/1 |" +
  "E5/.5 G5/1 A5/.5 B5/1 | A5/1.5 F#5/1 D5/.5 | E5/1 G5/.5 D5/1.5 | A4/2 r/1";
const ZIG_B = cs("Fmaj7 C/E Gadd9 G/B Fmaj7 Cadd9 Am7 D7sus4");
const ZIG_B_TUNE =
  "A5/1 C6/.5 A5/.5 F5/1 | E5/1 G5/.5 C6/1.5 | B5/1 A5/.5 G5/1.5 | D5/1.5 r/1.5 |" +
  "A5/.5 G5/.5 F5/.5 A5/1.5 | G5/1 E5/.5 C5/1.5 | E5/1 G5/.5 A5/1.5 | G5/1 D5/2";
const ZIG_C = cs("Gadd9 Fmaj7 Cadd9 Gadd9 Gadd9 Fmaj7 Cadd9 D7sus4");

const ziggurat: Score = {
  bpm: 102, bpb: 3, trim: 3.8, echo: 0.75,
  parts: {
    kalimba: { inst: "kalimba", gain: 0.34, pan: -0.28, room: 0.34, hall: 0.08, echo: 0.16, cut: 8000, loose: 0.008 },
    marimba: { inst: "marimba", gain: 0.3, pan: 0.3, room: 0.34, hall: 0.06, cut: 5000, on: [0.12, 0.4], loose: 0.008 },
    flute: { inst: "flute", gain: 0.21, pan: 0.08, room: 0.3, hall: 0.3, echo: 0.1, attack: 0.07, release: 0.16, cut: 6500, vibrato: 0.0045, loose: 0.014 },
    pad: { inst: "pad", gain: 0.13, hall: 0.3, attack: 1.1, release: 1.6, cut: 1500 },
    strings: { inst: "strings", gain: 0.19, hall: 0.35, attack: 0.5, release: 0.9, cut: 2700, on: [0.45, 0.75] },
    sub: { inst: "sub", gain: 0.13, attack: 0.05, release: 0.2 },
    frame: { inst: "frame", gain: 0.34, pan: -0.06, room: 0.32, hall: 0.05, on: [0, 0.15], loose: 0.007 },
    slap: { inst: "slap", gain: 0.13, pan: 0.16, room: 0.36, cut: 3800, on: [0.05, 0.3], loose: 0.007 },
    shaker: { inst: "shaker", gain: 0.1, pan: 0.42, room: 0.25, on: [0.1, 0.35], loose: 0.006 },
    wood: { inst: "wood", gain: 0.08, pan: -0.5, room: 0.4, echo: 0.12, on: [0.25, 0.5], loose: 0.006 },
    taiko: { inst: "taiko", gain: 0.33, room: 0.2, hall: 0.2, on: [0.55, 0.85], loose: 0.006 },
  },
  compose(n, r) {
    const form = ["C", "A", "B", "A", "D", "B", "A", "C", "E"][n % 9];
    const p = new Page(8, 3);
    const list = form === "A" ? ZIG_A : form === "B" ? ZIG_B : ZIG_C;
    const calm = form === "E" || n === 0;
    const patterns = [[0, 2, 3, 1, 4, 3], [0, 3, 2, 4, 3, 1], [2, 0, 3, 4, 1, 3]];
    p.arp("kalimba", list, patterns[(n + (form === "B" ? 1 : 0)) % 3], 0.5, { lo: 55, vel: 0.56, dur: 1.4, r, drop: calm ? 0.3 : 0.1 });
    const bed = p.chords("pad", list, { vel: 0.5, lo: 50, hi: 71 });
    if (!calm) p.arp("marimba", list, [0, null, 2, 1, null, 2], 0.5, { lo: 43, vel: 0.55, dur: 1 });
    p.bass("sub", list, { lo: 31, vel: 0.55, pattern: calm ? [[0, 0, 2.8]] : [[0, 0, 1.4], [1.5, 7, 0.6], [2.5, 0, 0.45]] });
    if (form === "A") p.melody("flute", ZIG_A_TUNE, { vel: 0.72, grace: n > 1 ? r : undefined });
    if (form === "B") p.melody("flute", ZIG_B_TUNE, { vel: 0.72, grace: r });
    if (form === "D") {
      // The drummers answer each other while the marimba carries the tune.
      p.melody("marimba", ZIG_A_TUNE, { up: -12, vel: 0.7, keep: () => !maybe(r, 0.1) });
      p.melody("flute", "r/3 | r/3 | r/3 | D6/1.5 B5/.5 A5/.5 G5/.5 | r/3 | r/3 | r/3 | A5/.5 B5/.5 A5/2", { vel: 0.6 });
    }
    if (form === "E") {
      p.motif("flute", "ziggurat", 3, 62, [0.5, 1, 0.5, 1, 4], 0.6);
      p.motif("kalimba", "ziggurat", 15, 62, [0.5, 1, 0.5, 1, 3], 0.6);
    }
    p.chords("strings", list, { vel: 0.6, lo: 55, hi: 76, avoid: bed });
    if (!calm) {
      p.drum("frame", maybe(r, 0.5) ? "x..o.o | x..x.o" : "x..x.o | x.o.oo", 0.5, 0.75, { r });
      p.drum("slap", form === "D" ? "..o x.o | .o. x.x" : "... x.. | ..o x.o", 0.5, 0.6, { r });
      p.drum("wood", "..o..o | .o...o", 0.5, 0.6, { r });
    } else p.drum("frame", "x.....|....o.", 0.5, 0.55, { r });
    if (n) p.drum("shaker", "xooxoo", 0.5, 0.7, { r });
    p.drum("taiko", form === "D" ? "*..x.x | *.x.x." : "*..... | x..o..", 0.5, 0.75, { r });
    p.rit = form === "E";
    return p;
  },
};

/* =================================================================== vesper ==
   G minor, a slow 3/4. Quilled strings, a cello, voices under the vault.           */

const VES_A = cs("Gm Gm/F Ebmaj7 D Cm Gm/Bb Am7b5 D7");
const VES_A_TUNE =
  "D3/1 G3/1.5 A3/.5 | D4/1 Bb3/2 | G3/1 Bb3/1 D4/1 | A3/2 F#3/1 |" +
  "Eb4/1.5 D4/.5 C4/1 | D4/2 Bb3/1 | C4/1 Bb3/1 A3/1 | F#3/1 A3/2";
const VES_B = cs("Ebmaj7 Bb/D Cm7 Gm Ab Eb/G D7 Gm");
const VES_B_TUNE =
  "Bb3/1 Eb4/1.5 F4/.5 | F4/1 D4/2 | Eb4/1 C4/1 G3/1 | Bb3/2 A3/.5 G3/.5 |" +
  "C4/1 Eb4/1 Ab4/1 | G4/2 F4/.5 Eb4/.5 | D4/1 C4/1 A3/1 | G3/3";
const VES_C = cs("Gm Ebmaj7 Cm7 Dsus4 Gm Ebmaj7 Am7b5 D");

const vesper: Score = {
  bpm: 78, bpb: 3, trim: 3.6, echo: 1,
  parts: {
    quill: { inst: "harpsichord", gain: 0.3, pan: -0.24, room: 0.24, hall: 0.26, cut: 4200, release: 0.3, loose: 0.01 },
    cello: { inst: "cello", gain: 0.31, pan: 0.16, room: 0.14, hall: 0.36, attack: 0.13, release: 0.24, cut: 3400, vibrato: 0.0046 },
    choir: { inst: "choir", gain: 0.17, hall: 0.5, attack: 1.1, release: 1.7, cut: 2600 },
    high: { inst: "choir", gain: 0.16, pan: -0.12, hall: 0.6, attack: 0.5, release: 1.2, cut: 3200, on: [0.4, 0.75] },
    strings: { inst: "strings", gain: 0.25, hall: 0.3, attack: 0.05, release: 0.14, cut: 2500, on: [0.35, 0.65] },
    chime: { inst: "chime", gain: 0.1, pan: 0.42, hall: 0.6, echo: 0.12, cut: 4200 },
    bell: { inst: "bell", gain: 0.13, pan: -0.45, hall: 0.6, cut: 2600 },
    sub: { inst: "sub", gain: 0.12, attack: 0.12, release: 0.4 },
    timpani: { inst: "timpani", gain: 0.42, pan: 0.08, hall: 0.34, on: [0.5, 0.8] },
    cymbal: { inst: "cymbal", gain: 0.09, pan: 0.2, hall: 0.4, on: [0.6, 0.9] },
  },
  compose(n, r) {
    const form = ["C", "A", "A2", "B", "C", "A", "B", "A2", "D"][n % 9];
    const p = new Page(8, 3);
    const list = form === "B" ? VES_B : form === "C" || form === "D" ? VES_C : VES_A;
    const quiet = form === "C" || form === "D";
    p.chords("choir", list, { vel: quiet ? 0.6 : 0.5, lo: 50, hi: 71 });
    p.bass("sub", list, { lo: 31, vel: 0.55 });
    if (form !== "D") p.arp("quill", list, quiet ? [0, 2, 3, 4, null, null] : [0, 2, 3, 4, 3, 2], 0.5, { lo: 43, vel: quiet ? 0.46 : 0.56, dur: 1.6, r, drop: 0.05 });
    if (form === "A" || form === "B") p.melody("cello", form === "A" ? VES_A_TUNE : VES_B_TUNE, { vel: 0.74, legato: 1.02 });
    if (form === "A2") {
      p.melody("quill", VES_A_TUNE, { up: 24, vel: 0.62, legato: 1.4, grace: r });
      p.melody("cello", "G2/3 | F3/3 | Eb3/2 G3/1 | F#3/3 | G3/2 Eb3/1 | D3/3 | Eb3/2 C3/1 | D3/3", { vel: 0.6 });
    }
    if (quiet) {
      p.motif("chime", "vesper", 6, 67, [1, 1.5, 0.5, 1, 4], 0.5);
      if (form === "D") p.motif("cello", "vesper", 14, 50, [1, 1.5, 0.5, 2, 3], 0.55);
      p.add("bell", 0, midi("G3"), 6, 0.6);
      if (form === "D") p.add("bell", 12, midi("D4"), 6, 0.45);
    } else p.add("chime", 21.5, midi("D6"), 2, 0.4), p.add("chime", 22, midi("A5"), 2, 0.34);
    if (form === "B" || form === "A2") p.melody("high", form === "B" ? VES_B_TUNE : VES_A_TUNE, { up: 12, vel: 0.6, legato: 1.1 });
    // Low strings mark the pulse when blades are drawn.
    p.arp("strings", list, [0, 0, 1, 0, 1, 0], 0.5, { lo: 43, vel: 0.62, dur: 0.32 });
    list.forEach((c, i) => {
      const root = 38 + ((c.bass - 38) % 12 + 12) % 12;
      p.add("timpani", i * 3, root, 2, 0.6);
      if (i % 4 === 3) p.add("timpani", i * 3 + 2, root, 1, 0.45), p.add("timpani", i * 3 + 2.5, root, 1, 0.55);
    });
    p.add("cymbal", 21 - 0.5, 1, 3, 0.6);
    p.rit = form === "D" || form === "B";
    return p;
  },
};

/* ===================================================================== neon ==
   E dorian, 96 bpm. Analogue arpeggios in the rain, brushes on a drum machine.     */

const NEO_A = cs("Em9 Em9 Cmaj9 Cmaj9 Gadd9 D/F# Am9 Bm7");
const NEO_A_TUNE =
  "B4/1 E5/1.5 F#5/1.5 | B5/1 G5/3 | E5/1 G5/1.5 B5/1.5 | G5/1 E5/3 |" +
  "D5/1 G5/1.5 A5/1.5 | A5/2 F#5/2 | E5/1.5 G5/1.5 B5/1 | A5/1 F#5/3";
const NEO_B = cs("Cmaj7 D6 Em7 G/B Cmaj7 D6 Bm7 Em9");
const NEO_B_TUNE =
  "G5/1.5 F#5/.5 E5/2 | F#5/1.5 E5/.5 D5/2 | B4/1 E5/1 G5/2 | D5/4 |" +
  "E5/1.5 F#5/.5 G5/2 | A5/1.5 G5/.5 F#5/2 | D5/1 F#5/1 A5/2 | G5/1 F#5/1 E5/2";
const NEO_C = cs("Em9 A6 Cmaj9 Em9 Em9 A6 Cmaj9 Bm7");

const neon: Score = {
  bpm: 96, bpb: 4, trim: 3.7, echo: 0.75, swing: 0.07,
  parts: {
    arp: { inst: "arp", gain: 0.27, pan: -0.22, room: 0.14, hall: 0.12, echo: 0.3, cut: 4400, pump: 0.35, loose: 0.003 },
    arp2: { inst: "arp", gain: 0.24, pan: 0.4, room: 0.14, hall: 0.12, echo: 0.3, cut: 3800, pump: 0.35, on: [0.4, 0.7], loose: 0.003 },
    lead: { inst: "lead", gain: 0.27, pan: 0.06, room: 0.1, hall: 0.3, echo: 0.24, attack: 0.09, release: 0.35, cut: 3600, vibrato: 0.003 },
    pad: { inst: "pad", gain: 0.2, hall: 0.3, attack: 0.9, release: 1.6, cut: 2600, pump: 0.6 },
    bass: { inst: "bass", gain: 0.14, attack: 0.012, release: 0.09, cut: 1300, pump: 0.75 },
    kick: { inst: "kick", gain: 0.3, room: 0.05, on: [0.02, 0.2] },
    brush: { inst: "brush", gain: 0.2, pan: 0.08, room: 0.3, hall: 0.06, on: [0.08, 0.3], loose: 0.006 },
    hat: { inst: "hat", gain: 0.055, pan: 0.36, room: 0.2, on: [0.15, 0.45], loose: 0.004 },
    chime: { inst: "chime", gain: 0.07, pan: -0.5, hall: 0.5, echo: 0.4, cut: 4600 },
    drive: { inst: "taiko", gain: 0.26, room: 0.2, hall: 0.12, on: [0.65, 0.9] },
  },
  compose(n, r) {
    const form = ["C", "A", "A2", "B", "A", "C", "B", "D"][n % 8];
    const p = new Page(8, 4);
    const list = form === "B" ? NEO_B : form === "C" || form === "D" ? NEO_C : NEO_A;
    const patterns = [[0, 2, 3, 4, 2, 3, 5, 3], [0, 3, 2, 5, 4, 2, 3, 1], [0, 2, 4, 3, 5, 4, 2, 3]];
    const breath = form === "D" || n === 0;
    p.arp("arp", list, patterns[n % 3], breath ? 0.5 : 0.25, { lo: 52, vel: 0.52, dur: 0.6, r, drop: breath ? 0.12 : 0.18 });
    p.arp("arp2", list, [4, null, 3, 5, null, 2, 4, null], 0.25, { lo: 64, vel: 0.5, dur: 0.5, r, drop: 0.1, skipBass: true });
    p.chords("pad", list, { vel: 0.55, lo: 52, hi: 74, n: 4 });
    p.bass("bass", list, { lo: 33, vel: 0.6, pattern: breath ? [[0, 0, 3.8]] : [[0, 0, 1.4], [1.5, 0, 0.4], [2.5, 0, 0.9], [3.5, 7, 0.4]] });
    if (form === "A" || form === "B") p.melody("lead", form === "A" ? NEO_A_TUNE : NEO_B_TUNE, { vel: 0.68, legato: 1.02 });
    if (form === "A2") p.melody("lead", NEO_A_TUNE, { up: -12, vel: 0.6, keep: () => !maybe(r, 0.15) });
    if (form === "C" || form === "D") p.motif("chime", "neon", 8, 76, [1, 1.5, 0.5, 1, 3], 0.55);
    if (form === "D") p.motif("lead", "neon", 20, 64, [1, 1.5, 1.5, 1, 3], 0.5);
    if (!breath) {
      p.drum("kick", "x... .... x.o. .... | x... ..o. x... ....", 0.25, 0.8);
      p.drum("brush", ".... x... .... x..o", 0.25, 0.75, { r });
      p.drum("hat", "o.x. o.x. o.x. o.xo", 0.25, 0.75, { r });
    } else p.drum("kick", "x... .... .... ....", 0.25, 0.6);
    p.drum("drive", "x..x ..x. .... .... | x..x ..x. x... o.o.", 0.25, 0.7, { r });
    return p;
  },
};

/* ================================================================= meridian ==
   D flat lydian, almost no pulse. Wet glass, deep air, bells a long way off.       */

const MER_A = cs("Dbmaj9 Eb/Db Bbm9 Fm7 Dbmaj7#11 Ebsus2");
const MER_A_TUNE =
  "Ab4/1 Db5/2 Eb5/1 | Ab5/1 F5/3 | G5/2 Eb5/2 | Bb4/3 r/1 | Db5/1 F5/2 G5/1 | C6/1 Bb5/3 |" +
  "Ab5/2 Eb5/2 | C5/3 r/1 | F5/2 G5/1 Ab5/1 | C6/4 | Bb5/2 F5/2 | Eb5/4";
const MER_B = cs("Abmaj7/C Ebadd9 Fm9 Dbmaj7#11 Bbm9 Ebsus4");
const MER_B_TUNE =
  "Eb5/2 G5/2 | C6/3 Bb5/1 | G5/4 | F5/2 Eb5/2 | C5/2 Eb5/1 G5/1 | Ab5/4 |" +
  "G5/2 F5/2 | C5/4 | Db5/2 F5/2 | C6/2 Ab5/2 | Bb5/4 | Ab5/4";

const meridian: Score = {
  bpm: 60, bpb: 4, trim: 4.6, echo: 1.5,
  parts: {
    glass: { inst: "glass", gain: 0.24, pan: -0.06, hall: 0.5, echo: 0.16, attack: 0.38, release: 0.9, cut: 4200, vibrato: 0.0022 },
    pad: { inst: "pad", gain: 0.14, hall: 0.4, attack: 2.4, release: 3, cut: 2300 },
    choir: { inst: "choir", gain: 0.12, hall: 0.6, attack: 2, release: 2.6, cut: 2400, on: [0.2, 0.6] },
    sub: { inst: "sub", gain: 0.13, attack: 1, release: 1.6 },
    bell: { inst: "chime", gain: 0.17, pan: 0.4, hall: 0.65, echo: 0.36, cut: 7000 },
    harp: { inst: "harp", gain: 0.2, pan: -0.38, hall: 0.4, echo: 0.3, cut: 5000, on: [0.1, 0.4], loose: 0.014 },
    strings: { inst: "strings", gain: 0.22, hall: 0.4, attack: 0.09, release: 0.3, cut: 1800, on: [0.5, 0.8] },
    heart: { inst: "taiko", gain: 0.52, hall: 0.3, cut: 700, on: [0.35, 0.7] },
    toll: { inst: "bell", gain: 0.1, pan: -0.5, hall: 0.7, cut: 1700 },
  },
  compose(n, r) {
    const form = ["C", "A", "B", "D", "A", "C", "B", "D"][n % 8];
    const list = form === "B" ? MER_B : MER_A;
    const p = new Page(12, 4);
    const bed = p.chords("pad", list, { vel: 0.55, lo: 53, hi: 74, bars: 2 });
    p.chords("choir", list, { vel: 0.55, lo: 56, hi: 77, bars: 2, avoid: bed });
    p.bass("sub", list, { lo: 32, vel: 0.6, bars: 2, pattern: [[0, 0, 5.5]] });
    const tune = form === "B" ? MER_B_TUNE : MER_A_TUNE;
    if (form === "A" || form === "B") p.melody("glass", tune, { vel: 0.7, legato: 1.08 });
    if (form === "D") {
      // Canon: the bells answer the glass a bar later, an octave up.
      p.melody("glass", MER_A_TUNE, { vel: 0.6, up: -12, legato: 1.08 });
      p.melody("bell", MER_A_TUNE, { vel: 0.5, delay: 4, keep: (i) => i < 26 && i % 7 !== 5 });
    }
    if (form === "C") {
      p.motif("bell", "meridian", 8, 73, [2, 2, 1, 1, 4], 0.6);
      p.motif("glass", "meridian", 26, 61, [2, 3, 1, 2, 8], 0.55);
    }
    for (let i = 0; i < 4; i++) {
      const c = Math.floor(r() * 6), notes = ladder(list[c], 72, 5, true);
      if (form !== "D") p.add("bell", c * 8 + 2 + Math.floor(r() * 10) / 2, notes[Math.floor(r() * 5)], 4, between(r, 0.28, 0.5));
    }
    p.arp("harp", list, [0, 1, 2, 3, 4, 5, null, null, null, 4, null, 3, null, null, null, null], 0.5, { lo: 49, vel: 0.5, dur: 4, bars: 2 });
    p.arp("strings", list, [0, 0, 0, 0], 0.5, { lo: 44, vel: 0.5, dur: 0.42, bars: 2 });
    p.drum("heart", "xo...... xo...... x....... ........", 0.5, 0.6, { r });
    if (form !== "A") p.add("toll", 0, midi("Db4"), 8, 0.5);
    return p;
  },
};

export const SCORES: Record<MusicId, Score> = { menu, ziggurat, vesper, neon, meridian };
