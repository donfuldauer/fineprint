// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { ManaColor, MusicId, SfxName } from "../contracts";
import {
  between, Clip, fades, filter, glide, grains, hz, level, modal, peak, perc, pink, samples, shape,
  smooth, Spectrum, SR, swell, tone, warm, white, type Curve, type Mode, type Rng,
} from "./dsp";
import { hold, renderNote, skin, type InstrumentId } from "./instruments";
import { degree, KEYS, MOTIF, type Key } from "./theory";

/** How an effect is mixed. Levels are the peak of the rendered clip in dBFS. */
export interface Recipe {
  peak: number;
  /** Rendered takes. They rotate, so a repeated action never sounds copied. */
  takes: number;
  /** Follows the key of the scene. */
  tonal?: boolean;
  room?: number;
  hall?: number;
  /** Music steps back: [gain, seconds]. */
  duck?: [number, number];
  /** Random detune in cents. Default 70, tonal 5. */
  loose?: number;
  /** Higher survives when voices run out. Default 1. */
  rank?: number;
  make(c: Kit): Clip;
}

/** Building blocks shared by the recipes, all driven by one seeded generator. */
class Kit {
  constructor(readonly r: Rng, readonly key: Key) {}
  /** Random value around `x`, ± `amount` as a fraction. */
  about(x: number, amount = 0.12) { return x * between(this.r, 1 - amount, 1 + amount); }
  deg(n: number, base = 72) { return degree(this.key, n, base); }
  note(id: InstrumentId, m: number, seconds?: number): Float32Array {
    const x = renderNote(id, m, this.r).x;
    return seconds ? fades(x.slice(0, samples(seconds)), 0, seconds * 0.5) : x;
  }
  hold(id: InstrumentId, m: number, seconds: number, env: (t: number) => number) { return hold(id, m, seconds, env, this.r); }
  /** Filtered air with a moving centre. */
  air(seconds: number, freq: Curve, q: number, env: (t: number) => number) {
    return shape(filter(filter(pink(seconds, this.r), "bp", freq, q), "hp", 90), env);
  }
  /** Heavy card stock sliding over cloth: fibres above, a soft body below. */
  slide(seconds: number, tilt = 1) {
    const { r } = this;
    const env = swell(seconds * between(r, 0.3, 0.42), seconds, 1.2);
    const fibre = grains(seconds, r, (t) => 2600 + 5200 * env(t), 0.0011, 2);
    filter(filter(fibre, "bp", glide(1500 * tilt, 2900 * tilt, seconds), 0.5), "lp", 6200);
    const cloth = filter(filter(pink(seconds, r), "bp", glide(420, 760, seconds), 0.6), "lp", 2400);
    filter(cloth, "hp", 150);
    level(fibre, 0.14);
    level(cloth, 0.14);
    for (let i = 0; i < fibre.length; i++) fibre[i] = (fibre[i] * 0.62 + cloth[i] * 0.8) * env(i / SR);
    return fibre;
  }
  /** The corner of a stiff card let go: a quick bend, then a snap of fibres. */
  flick(weight = 1) {
    const { r } = this;
    const x = modal(0.09, this.about(310 / weight), [[1, 1, 0.035], [2.3, 0.6, 0.022], [4.4, 0.3, 0.012]], 0.0016, r);
    const n = filter(shape(white(0.09, r), perc(0.0012, 0.022 * weight)), "bp", this.about(2300 / weight), 0.6);
    for (let i = 0; i < x.length; i++) x[i] = x[i] * 0.42 + n[i] * 0.9;
    return level(x, 0.2);
  }
  /** Card meets a felted wooden table. */
  thump(weight = 1) {
    const { r } = this;
    const f = this.about(112 / weight, 0.05);
    const x = modal(0.36 * weight, f, [[1, 1, 0.17 * weight], [1.83, 0.55, 0.1], [2.71, 0.4, 0.075], [4.3, 0.22, 0.045], [6.1, 0.1, 0.03]], 0.002, r);
    const felt = filter(shape(pink(0.36 * weight, r), perc(0.0015, 0.055)), "lp", 1300 / weight);
    for (let i = 0; i < x.length; i++) x[i] = x[i] * 0.7 + felt[i] * 1.3;
    return level(x, 0.22);
  }
  /** The bright front edge of a blow. Without it a hit is only felt, not heard. */
  crack(freq: number, t60: number, q = 0.45) {
    const x = shape(filter(white(t60 * 1.5, this.r), "bp", glide(this.about(freq) * 1.5, freq * 0.6, t60 * 0.7), q), perc(0.0009, t60));
    return level(warm(level(x, 0.3), 1.8), 0.24);
  }
  /** Air pushed out from under the card. */
  puff(seconds = 0.28) { return level(this.air(seconds, glide(900, 260, seconds), 0.5, perc(0.012, seconds)), 0.12); }
  boom(f = 42, t60 = 1.6) {
    const x = shape(tone(t60 * 1.1, (t) => f * (1 + 1.5 * Math.exp(-t * 16)), [1, 0.22, 0.06]), perc(0.004, t60));
    const n = filter(shape(pink(t60 * 1.1, this.r), perc(0.003, t60 * 0.32)), "lp", glide(1900, 140, 0.3));
    for (let i = 0; i < x.length; i++) x[i] += n[i] * 1.6;
    return fades(warm(level(x, 0.3), 1.5), 0.001, t60 * 0.3);
  }
  /** Loose bits of stone, ember or crystal raining down. */
  debris(seconds: number, freq: number, density: number, ring = 0.05) {
    const { r } = this;
    const out = new Float32Array(samples(seconds));
    const count = Math.round(density * seconds);
    for (let i = 0; i < count; i++) {
      const at = r() ** 1.8 * seconds * 0.85;
      const x = modal(ring * 2.5, freq * 2 ** between(r, -1, 1), [[1, 1, ring], [2.7, 0.5, ring * 0.6], [4.9, 0.2, ring * 0.3]], 0.001, r);
      const g = r() ** 2 * (1 - at / seconds) ** 1.2, o = samples(at);
      for (let j = 0; j < x.length && o + j < out.length; j++) out[o + j] += x[j] * g;
    }
    return level(out, 0.1);
  }
  /** Fine shimmer: many tiny chimes drawn from the scale. */
  glitter(seconds: number, base: number, count: number, rise = 0) {
    const { r } = this;
    const out = new Float32Array(samples(seconds));
    const steps = [1, 2, 3, 5, 6];
    for (let i = 0; i < count; i++) {
      const at = ((i + r()) / count) * seconds * 0.7;
      const m = this.deg(steps[Math.floor(r() * 5)] + 7 * Math.floor(r() * 2), base) + Math.round((rise * i) / count / 12) * 12;
      const x = modal(0.7, hz(m), [[1, 1, 0.55], [2.76, 0.16, 0.2]], 0.004, r);
      const g = between(r, 0.3, 1) * Math.sin(Math.PI * ((i + 1) / (count + 1))) ** 0.6, o = samples(at);
      for (let j = 0; j < x.length && o + j < out.length; j++) out[o + j] += x[j] * g;
    }
    return level(out, 0.09);
  }
  /** Tremendous low roll under a rise. */
  roll(seconds: number, f: number, env: (t: number) => number) {
    const { r } = this;
    const out = new Float32Array(samples(seconds + 0.6));
    const hits = [0, 1, 2].map(() => skin(r, f, 0.5, 0.05));
    for (let t = 0, i = 0; t < seconds; t += between(r, 0.052, 0.068), i++) {
      const x = hits[i % 3], o = samples(t), g = env(t) * between(r, 0.75, 1);
      for (let j = 0; j < x.length && o + j < out.length; j++) out[o + j] += x[j] * g;
    }
    return level(out, 0.2);
  }
  chord(id: InstrumentId, notes: number[], seconds: number, env: (t: number) => number) {
    const out = new Float32Array(samples(seconds));
    for (const m of notes) { const x = this.hold(id, m, seconds, env); for (let i = 0; i < out.length; i++) out[i] += x[i] / Math.sqrt(notes.length); }
    return out;
  }
  /** Struck metal plates, kept dark. */
  metal(f: number, t60: number) {
    const modes: Mode[] = [[1, 1, t60], [1.47, 0.8, t60 * 0.8], [2.09, 0.6, t60 * 0.6], [2.56, 0.5, t60 * 0.5], [3.39, 0.3, t60 * 0.35], [4.08, 0.2, t60 * 0.25], [5.3, 0.1, t60 * 0.18]];
    return level(modal(t60 * 1.3, this.about(f, 0.04), modes, 0.0015, this.r), 0.16);
  }
  drop(f: number, at = 0.05) { return shape(tone(at * 4, (t) => f * (0.75 + 0.9 * smooth(t / (at * 3))), [1, 0.08]), perc(0.004, at * 2.4)); }
}

/* -------------------------------------------------------- elemental colours -- */

type Hue = ManaColor | "C";
/** What each colour of mana is made of, about two seconds of it. */
const ELEMENT: Record<Hue, (k: Kit, c: Clip, at: number, g: number) => void> = {
  W(k, c, at, g) {
    // Sunlight: open voices and small bells.
    const notes = [1, 5, 8, 10].map((d) => k.deg(d, 60));
    c.wide(() => k.chord("choir", notes, 1.7, swell(0.28, 1.7)), g * 0.8, at);
    c.add(k.note("chime", k.deg(12, 72)), g * 0.34, at + 0.03, -0.3).add(k.note("chime", k.deg(15, 72)), g * 0.26, at + 0.12, 0.3);
    c.wide(() => k.glitter(1.2, 84, 9), g * 0.3, at + 0.1);
  },
  U(k, c, at, g) {
    // Water: a wave that folds over, drops, a wet glass ring.
    c.sweep(level(k.air(1.5, (t) => 380 + 900 * Math.sin(Math.PI * Math.min(1, t / 1.3)) ** 2, 0.7, swell(0.4, 1.5)), 0.16), g * 0.9, at, -0.6, 0.6);
    for (let i = 0; i < 6; i++) c.add(k.drop(k.about(620 + i * 90, 0.25), between(k.r, 0.022, 0.045)), g * between(k.r, 0.08, 0.2), at + 0.05 + i * between(k.r, 0.07, 0.13), between(k.r, -0.7, 0.7));
    c.wide(() => k.chord("glass", [k.deg(5, 72), k.deg(9, 72)], 1.6, swell(0.2, 1.6)), g * 0.5, at);
  },
  B(k, c, at, g) {
    // Dusk: a low breath, a toll under water, whispers without words.
    c.wide(() => level(k.air(1.8, glide(260, 130, 1.4), 0.8, swell(0.35, 1.8)), 0.18), g * 0.8, at);
    c.add(filter(k.note("bell", k.deg(1, 48)), "lp", 1300), g * 0.62, at + 0.02);
    c.wide(() => { const x = grains(1.3, k.r, 260, 0.03, 2); return level(shape(filter(filter(x, "bp", glide(1500, 800, 1.3), 1.4), "lp", 2600), swell(0.4, 1.3)), 0.12); }, g * 0.3, at);
    c.add(k.chord("choir", [k.deg(1, 48), k.deg(5, 48)], 1.7, swell(0.4, 1.7)), g * 0.4, at);
  },
  R(k, c, at, g) {
    // Fire: ignition, roar, cinders.
    c.wide(() => level(filter(k.air(1.5, (t) => 170 + 700 * Math.exp(-t * 3.4), 0.5, (t) => smooth(t / 0.07) * Math.exp(-t * 2.8) * (0.8 + 0.2 * Math.sin(t * 57 + 3 * Math.sin(t * 23)))), "lp", 2600), 0.24), g, at);
    c.wide(() => level(shape(filter(grains(1.5, k.r, (t) => 24 + 90 * Math.exp(-t * 2), 0.0035, 2), "bp", 1700, 0.5), swell(0.1, 1.5, 1)), 0.09), g * 0.55, at + 0.03);
    c.add(k.boom(52, 0.7), g * 0.5, at);
    c.add(k.chord("horn", [k.deg(1, 48), k.deg(5, 48)], 1.1, swell(0.09, 1.1, 1)), g * 0.4, at);
  },
  G(k, c, at, g) {
    // Growth: leaves, creaking wood, a run of marimba.
    c.wide(() => level(shape(filter(filter(grains(1.3, k.r, (t) => 300 + 1500 * Math.exp(-((t - 0.28) ** 2) * 22), 0.004, 2), "bp", 2100, 0.45), "lp", 5200), swell(0.26, 1.3, 1)), 0.13), g * 0.62, at);
    [1, 5, 8, 10].forEach((d, i) => c.add(k.note("marimba", k.deg(d, 60)), g * (0.5 - i * 0.05), at + i * 0.062, -0.3 + i * 0.2));
    c.add(shape(tone(0.5, (t) => 96 + 34 * smooth(t / 0.4) + 3 * Math.sin(t * 130), [1, 0.5, 0.3, 0.16]), swell(0.2, 0.5)), g * 0.1, at);
  },
  C(k, c, at, g) {
    // Old stone and a facet of light.
    c.add(k.metal(196, 0.8), g * 0.34, at, -0.15).add(k.note("chime", k.deg(8, 72)), g * 0.38, at + 0.04, 0.25);
    c.wide(() => k.debris(0.9, 1300, 16, 0.07), g * 0.3, at + 0.03);
    c.wide(() => k.chord("glass", [k.deg(1, 72), k.deg(5, 72)], 1.4, swell(0.15, 1.4)), g * 0.3, at);
  },
};
const land = (hue: Hue): Recipe => ({
  peak: -9, takes: 1, tonal: true, room: 0.18, hall: 0.24,
  make(k) {
    const c = new Clip(2.4);
    c.add(k.slide(0.12), 0.35).add(k.thump(1.25), 0.95, 0.075).add(k.flick(1.3), 0.4, 0.075).add(k.puff(), 0.5, 0.08);
    ELEMENT[hue](k, c, 0.1, 0.62);
    return c;
  },
});
const cast = (hue: Hue): Recipe => ({
  peak: -8, takes: 1, tonal: true, room: 0.12, hall: 0.3,
  make(k) {
    // A drawn breath, then the colour opens.
    const c = new Clip(2.7);
    c.sweep(level(k.air(0.5, glide(280, 1700, 0.42, 1.6), 0.9, (t) => smooth(t / 0.4) ** 2 * (1 - smooth((t - 0.38) / 0.12))), 0.16), 0.75, 0, -0.5, 0.1);
    [1, 5, 9].forEach((d, i) => c.add(k.note("harp", k.deg(d, hue === "B" || hue === "R" ? 48 : 60), 1.2), 0.32, 0.12 + i * 0.075, -0.3 + i * 0.3));
    c.add(k.boom(58, 0.5), 0.5, 0.36);
    ELEMENT[hue](k, c, 0.34, 0.85);
    return c;
  },
});

/** Friendly creature voice: a hummed vowel that slides, never a beep. */
function voice(k: Kit, seconds: number, pitch: (t: number) => number, vowel: [number, number], breath = 0.05) {
  const n = samples(seconds), x = new Float32Array(n);
  let p = 0;
  for (let i = 0; i < n; i++) {
    const t = i / SR, f = pitch(t) * (1 + 0.012 * Math.sin(t * 38));
    p += f / SR;
    let s = 0;
    for (let h = 1; h < 12 && h * f < 6000; h++) s += Math.sin(2 * Math.PI * h * p) * h ** -1.1 * (0.14 + peak(h * f, vowel[0], 0.4) + 0.55 * peak(h * f, vowel[1], 0.3));
    x[i] = s;
  }
  const air = filter(pink(seconds, k.r), "bp", vowel[1], 1.2);
  for (let i = 0; i < n; i++) x[i] += air[i] * breath * 4;
  return level(shape(x, swell(seconds * 0.3, seconds, 1)), 0.2);
}
/** Theme played by a small orchestra, for the end of a match. */
function finale(k: Kit, kind: "victory" | "defeat" | "draw"): Clip {
  const major = kind === "victory";
  const key: Key = { tonic: k.key.tonic, scale: major ? [0, 2, 4, 5, 7, 9, 11] : [0, 2, 3, 5, 7, 8, 10] };
  const deg = (n: number, base: number) => degree(key, n, base);
  const c = new Clip(major ? 7.5 : 6.5);
  const line = (id: InstrumentId, base: number, times: number[], gain: number, pan: number, long = 2.6, notes = MOTIF) =>
    notes.forEach((d, i) => {
      const len = i + 1 < times.length ? times[i + 1] - times[i] + 0.14 : long;
      c.add(k.hold(id, deg(d, base), len, (t) => smooth(t / 0.05) * (0.85 + 0.15 * smooth(t / 0.4)) * (1 - smooth((t - len * 0.55) / (len * 0.45))) ** 1.5), gain, times[i], pan);
    });
  const chord = (degs: number[], base: number, at: number, len: number, gain: number, id: InstrumentId = "strings", rise = 0.15) =>
    c.wide(() => k.chord(id, degs.map((d) => deg(d, base)), len, swell(rise, len, 1)), gain, at);
  if (major) {
    const T = [0.1, 0.42, 0.74, 0.9, 1.55];
    c.add(k.roll(0.5, 60, (t) => t * 2), 0.25, 0);
    line("horn", 60, T, 0.62, -0.25, 3.6);
    line("strings", 72, T, 0.4, 0.25, 3.4);
    line("choir", 60, T, 0.26, 0, 3.8);
    chord([1, 5, 8], 48, 0.1, 0.9, 0.4);
    chord([4, 8, 11], 48, 0.88, 0.85, 0.44);
    chord([1, 5, 8, 10], 48, 1.55, 4.6, 0.56, "strings", 0.08);
    chord([5, 8, 10, 15], 60, 1.55, 4.8, 0.4, "choir", 0.3);
    for (const [t, d] of [[0.1, 1], [0.9, 5], [1.55, 1]] as const) c.add(k.note("timpani", deg(d, 40)), t > 1 ? 0.7 : 0.45, t, 0.05);
    c.wide(() => shape(filter(white(2.4, k.r), "bp", 4200, 0.4), perc(0.004, 2)), 0.035, 1.55);
    c.add(k.note("bell", deg(8, 60)), 0.3, 1.55, 0.35).add(k.note("bell", deg(12, 60)), 0.2, 2.2, -0.35);
    [1, 3, 5, 8, 10, 12, 15, 17].forEach((d, i) => c.add(k.note("harp", deg(d, 60), 2), 0.25, 1.62 + i * 0.075, -0.5 + i * 0.14));
    c.wide(() => k.glitter(2.4, 84, 16), 0.24, 1.9);
  } else {
    const T = [0.15, 0.85, 1.35, 1.6, 2.35];
    // The motif turned upside down: it falls and does not get up again.
    const fall = kind === "defeat" ? [12, 9, 8, 5, 3] : [5, 8, 9, 12, 11];
    line("cello", 48, T, 0.62, 0.12, 3.4, fall);
    line("horn", 48, T, 0.2, -0.3, 3, fall);
    chord([1, 5, 10], 48, 0.1, 1.6, 0.34, "choir", 0.3);
    chord(kind === "defeat" ? [6, 10, 13] : [4, 8, 12], 48, 1.4, 1.4, 0.36, "choir", 0.3);
    chord(kind === "defeat" ? [1, 5, 10] : [5, 8, 9], 48, 2.3, 3.9, 0.42, "choir", 0.35);
    chord([1, 5], 36, 2.3, 3.9, 0.3, "strings", 0.4);
    c.add(k.note("timpani", deg(1, 38)), 0.55, 0.12).add(k.note("timpani", deg(1, 38)), 0.45, 2.35);
    c.add(k.note("bell", deg(1, 48)), 0.3, 2.4, -0.3);
    [8, 5, 3, 1].forEach((d, i) => c.add(k.note("harp", deg(d, 60), 2), 0.2, 3.1 + i * 0.27, 0.3 - i * 0.15));
  }
  return c;
}

export const RECIPES: Record<SfxName, Recipe> = {
  /* ------------------------------------------------------------- interface -- */
  "ui.hover": { peak: -20, takes: 3, make: (k) => new Clip(0.1).add(modal(0.1, k.about(520, 0.04), [[1, 1, 0.05], [2.4, 0.25, 0.02]], 0.004), 1).add(level(k.air(0.06, 1500, 0.6, swell(0.015, 0.05, 1)), 0.1), 0.6) },
  "ui.click": {
    peak: -15, takes: 3, tonal: true, room: 0.1,
    make: (k) => new Clip(0.5).add(k.flick(1.2), 0.42).add(modal(0.16, k.about(205, 0.03), [[1, 1, 0.08], [2.2, 0.4, 0.04]], 0.002), 0.4).add(k.note("kalimba", k.deg(5, 72), 0.45), 0.3, 0.004),
  },
  "ui.back": {
    peak: -17, takes: 2, tonal: true, room: 0.12,
    make: (k) => new Clip(0.6).add(k.flick(1.4), 0.3).add(k.note("kalimba", k.deg(5, 60), 0.4), 0.34, 0).add(k.note("kalimba", k.deg(1, 60), 0.5), 0.36, 0.075),
  },
  "ui.open": {
    peak: -16, takes: 2, tonal: true, room: 0.12, hall: 0.12,
    make: (k) => new Clip(0.9).sweep(level(k.air(0.42, glide(420, 1500, 0.4), 0.7, swell(0.2, 0.42)), 0.12), 0.6, 0, -0.4, 0.4).add(k.slide(0.26), 0.3, 0.02)
      .add(k.note("kalimba", k.deg(1, 72), 0.6), 0.24, 0.06, -0.2).add(k.note("kalimba", k.deg(5, 72), 0.7), 0.26, 0.135, 0.2),
  },
  "ui.error": {
    peak: -16, takes: 1, tonal: true, room: 0.1,
    make: (k) => new Clip(0.6).add(filter(k.note("marimba", k.deg(2, 60), 0.3), "lp", 1100), 0.5).add(filter(k.note("marimba", k.deg(1, 60), 0.4), "lp", 1000), 0.6, 0.11).add(k.thump(1.1), 0.3),
  },
  "ui.toggle": { peak: -18, takes: 3, room: 0.08, make: (k) => new Clip(0.2).add(k.flick(1), 0.35).add(modal(0.12, k.about(380, 0.03), [[1, 1, 0.06], [2.7, 0.35, 0.03]], 0.0018), 0.5, 0.034) },

  /* ----------------------------------------------------------------- cards -- */
  "card.hover": { peak: -20, takes: 4, make: (k) => new Clip(0.16).add(k.slide(k.about(0.13), 0.8), 1) },
  "card.lift": { peak: -15.5, takes: 4, room: 0.06, make: (k) => new Clip(0.32).add(k.flick(1.1), 0.34, 0.01).add(k.slide(0.2, 0.9), 0.75).add(k.puff(0.2), 0.5, 0.05) },
  "card.draw": {
    peak: -14, takes: 4, room: 0.08,
    make: (k) => new Clip(0.45).sweep(k.slide(k.about(0.24), 1.05), 1, 0, 0.35, -0.05).add(k.flick(0.95), 0.6, k.about(0.215, 0.05)).add(k.puff(0.18), 0.4, 0.2),
  },
  "card.play": {
    peak: -9, takes: 4, room: 0.14,
    make: (k) => new Clip(0.7).sweep(level(k.air(0.17, glide(500, 1300, 0.15), 0.6, swell(0.12, 0.17)), 0.1), 0.6, 0, 0.2, 0).add(k.thump(1.1), 1, 0.13).add(k.flick(1.15), 0.72, 0.13)
      .add(k.puff(0.32), 0.6, 0.135).add(k.slide(0.2, 0.7), 0.25, 0.17),
  },
  "card.shuffle": {
    peak: -13, takes: 2, room: 0.1,
    make(k) {
      const c = new Clip(1.5);
      let t = 0;
      for (let i = 0; i < 30; i++) {
        const p = i / 29;
        c.add(k.flick(k.about(1.05, 0.18)), (0.24 + 0.3 * Math.sin(Math.PI * p)) * between(k.r, 0.7, 1.1), t, i % 2 ? 0.28 : -0.28);
        t += (0.031 - 0.017 * Math.sin(Math.PI * p)) * between(k.r, 0.75, 1.25);
      }
      c.add(k.slide(0.34, 0.9), 0.6, t - 0.02).add(k.puff(0.3), 0.6, t + 0.05).add(k.thump(0.9), 0.55, t + 0.34).add(k.flick(1.4), 0.5, t + 0.34).add(k.thump(0.8), 0.32, t + 0.47);
      return c;
    },
  },
  "card.flip": { peak: -14, takes: 3, room: 0.1, make: (k) => new Clip(0.42).add(k.flick(0.9), 0.45).sweep(level(k.air(0.14, glide(700, 1700, 0.13), 0.8, swell(0.08, 0.14)), 0.12), 0.7, 0.015, -0.3, 0.3).add(k.flick(1.25), 0.75, 0.135).add(k.thump(0.85), 0.42, 0.137) },
  "card.tap": { peak: -15, takes: 4, room: 0.08, make: (k) => new Clip(0.34).sweep(k.slide(0.13, 0.85), 0.8, 0, -0.1, 0.2).add(k.thump(0.8), 0.5, 0.1, 0.15).add(k.flick(1.3), 0.36, 0.1, 0.15) },
  "card.untap": { peak: -15.5, takes: 4, room: 0.08, make: (k) => new Clip(0.32).sweep(k.slide(0.15, 1), 0.8, 0, 0.2, -0.1).add(k.flick(1.05), 0.4, 0.11).add(k.thump(0.7), 0.24, 0.115) },

  "land.W": land("W"), "land.U": land("U"), "land.B": land("B"), "land.R": land("R"), "land.G": land("G"), "land.C": land("C"),
  "cast.W": cast("W"), "cast.U": cast("U"), "cast.B": cast("B"), "cast.R": cast("R"), "cast.G": cast("G"), "cast.C": cast("C"),

  /* ----------------------------------------------------------------- stack -- */
  resolve: {
    peak: -13, takes: 2, tonal: true, room: 0.1, hall: 0.3,
    make: (k) => new Clip(1.7).wide(() => k.chord("glass", [1, 5, 9].map((d) => k.deg(d, 72)), 1.4, swell(0.06, 1.4, 1)), 0.42).add(k.note("chime", k.deg(8, 72)), 0.34, 0.01, -0.2).add(k.note("chime", k.deg(12, 72)), 0.26, 0.07, 0.25)
      .wide(() => level(k.air(0.8, glide(1500, 500, 0.7), 0.5, perc(0.03, 0.7)), 0.12), 0.45),
  },
  counter: {
    peak: -9, takes: 2, tonal: true, room: 0.2, hall: 0.2, duck: [0.55, 0.5],
    make: (k) => new Clip(1.6).wide(() => level(k.air(0.34, glide(300, 2400, 0.32, 1.7), 1, (t) => smooth(t / 0.31) ** 3 * (1 - smooth((t - 0.31) / 0.025))), 0.2), 0.75)
      .add(k.boom(64, 0.4), 0.62, 0.325).add(k.metal(330, 0.34), 0.4, 0.325, -0.2).wide(() => k.debris(1, 1500, 30, 0.09), 0.5, 0.33)
      .add(k.chord("choir", [k.deg(1, 48), k.deg(2, 48)], 0.6, perc(0.02, 0.6)), 0.3, 0.33),
  },
  token: {
    peak: -13, takes: 3, tonal: true, room: 0.18, hall: 0.1,
    make: (k) => new Clip(0.8).add(k.puff(0.24), 0.8).add(k.thump(0.75), 0.4, 0.02).add(k.note("marimba", k.deg(5, 60), 0.6), 0.5, 0.02, -0.12).add(k.note("marimba", k.deg(8, 60), 0.7), 0.5, 0.09, 0.12),
  },
  buff: {
    peak: -12, takes: 2, tonal: true, room: 0.1, hall: 0.28,
    make(k) {
      const c = new Clip(1.7);
      [1, 3, 5, 8].forEach((d, i) => c.add(k.note("harp", k.deg(d, 60), 1.2), 0.42, i * 0.066, -0.3 + i * 0.2));
      return c.wide(() => k.chord("choir", [k.deg(5, 60), k.deg(8, 60)], 1.2, swell(0.3, 1.2)), 0.42, 0.05).wide(() => k.glitter(1.1, 84, 9, 12), 0.35, 0.18)
        .sweep(level(k.air(0.5, glide(400, 1500, 0.45), 0.8, swell(0.32, 0.5)), 0.12), 0.4, 0, -0.3, 0.3);
    },
  },
  target: { peak: -17, takes: 2, tonal: true, room: 0.12, hall: 0.12, make: (k) => new Clip(0.8).add(k.note("chime", k.deg(5, 72), 0.7), 0.4).add(modal(0.12, 320, [[1, 1, 0.06]], 0.003), 0.28).add(level(k.air(0.16, glide(1600, 900, 0.14), 0.8, perc(0.008, 0.14)), 0.1), 0.5) },

  /* -------------------------------------------------------------- arrivals -- */
  "enter.small": {
    peak: -10, takes: 3, room: 0.18,
    make: (k) => new Clip(0.8).add(k.thump(1.35), 1).add(k.flick(1.4), 0.42).add(k.puff(0.4), 0.8, 0.005).add(k.boom(70, 0.3), 0.36).add(k.crack(1000, 0.08), 0.5).wide(() => k.debris(0.45, 620, 14, 0.03), 0.22, 0.02),
  },
  "enter.big": {
    peak: -5.5, takes: 2, tonal: true, room: 0.2, hall: 0.24, duck: [0.55, 0.7], rank: 2,
    make: (k) => new Clip(2.4).add(k.boom(44, 1.4), 1).add(skin(k.r, 58, 0.9, 0.16), 0.8, 0.004).add(k.thump(1.7), 0.8).add(k.crack(900, 0.2), 1.1).wide(() => k.debris(1.2, 560, 38, 0.05), 0.75, 0.03)
      .wide(() => k.chord("horn", [k.deg(1, 48), k.deg(5, 48), k.deg(8, 48), k.deg(12, 48)], 1.7, swell(0.14, 1.7, 1)), 0.9, 0.03).wide(() => level(k.air(1.3, glide(900, 170, 1), 0.5, perc(0.012, 1.2)), 0.18), 0.6),
  },
  "signature.rise": {
    peak: -8, takes: 1, tonal: true, room: 0.08, hall: 0.4, duck: [0.32, 1.9], rank: 3,
    make(k) {
      const c = new Clip(2.3), up = (t: number) => smooth(t / 1.9) ** 2.2 * (1 - smooth((t - 1.94) / 0.3));
      c.wide(() => k.chord("choir", [1, 5, 8, 9].map((d) => k.deg(d, 60)), 2.3, up), 0.7);
      c.wide(() => k.chord("strings", [1, 5].map((d) => k.deg(d, 48)), 2.3, (t) => up(t) * (0.72 + 0.28 * Math.sin(t * 74))), 0.62);
      c.add(k.roll(1.9, 52, (t) => (t / 1.9) ** 2), 0.55);
      c.wide(() => level(k.air(2, glide(170, 2100, 1.95, 1.8), 0.8, (t) => smooth(t / 1.93) ** 3 * (1 - smooth((t - 1.93) / 0.05))), 0.2), 0.55);
      [1, 2, 3, 5, 8, 9, 10, 12].forEach((d, i) => c.add(k.note("harp", k.deg(d, 60), 1), 0.12 + i * 0.022, 0.8 + 1.05 * (i / 7) ** 0.75, -0.6 + i * 0.17));
      return c;
    },
  },
  "signature.hit": {
    peak: -3, takes: 1, tonal: true, room: 0.12, hall: 0.34, duck: [0.25, 1.7], rank: 4,
    make(k) {
      const c = new Clip(4.4);
      c.add(k.boom(36, 2.6), 1.15).add(skin(k.r, 46, 1.6, 0.2), 0.9, 0.002).add(skin(k.r, 74, 0.8, 0.3), 0.5, 0.012, -0.2);
      c.wide(() => level(shape(filter(pink(1.6, k.r), "lp", glide(5200, 260, 0.7)), perc(0.002, 1.1)), 0.2), 0.85);
      c.add(k.crack(1400, 0.4), 1.3).wide(() => k.metal(176, 2.2), 0.4, 0.004).wide(() => k.debris(2.2, 700, 40, 0.07), 0.7, 0.06);
      c.wide(() => k.chord("horn", [1, 5, 8, 12].map((d) => k.deg(d, 48)), 3.2, swell(0.05, 3.2, 1)), 0.95);
      c.wide(() => k.chord("choir", [1, 5, 9, 10].map((d) => k.deg(d, 60)), 4, swell(0.22, 4, 1)), 0.9);
      return c.add(k.note("bell", k.deg(1, 48)), 0.3, 0.01, 0.2);
    },
  },

  /* ---------------------------------------------------------------- combat -- */
  "attack.declare": {
    peak: -11, takes: 2, tonal: true, room: 0.2, hall: 0.12,
    make: (k) => new Clip(1.1).add(skin(k.r, 78, 0.55, 0.2), 0.7).add(skin(k.r, 96, 0.4, 0.2), 0.42, 0.13).wide(() => k.chord("horn", [k.deg(1, 48), k.deg(5, 48)], 0.8, swell(0.07, 0.8, 1)), 0.5, 0.02)
      .sweep(level(k.air(0.36, glide(500, 1900, 0.3), 1, swell(0.2, 0.36)), 0.12), 0.4, 0.02, -0.4, 0.4),
  },
  "attack.whoosh": {
    peak: -13, takes: 4, room: 0.08,
    make: (k) => new Clip(0.42).sweep(level(k.air(0.36, (t) => 330 + 1150 * Math.exp(-(((t - 0.17) / 0.09) ** 2)), 0.8, swell(0.17, 0.36)), 0.2), 1, 0, -0.35, 0.35).add(level(k.air(0.3, 210, 0.8, swell(0.16, 0.3)), 0.16), 0.7),
  },
  "hit.light": {
    peak: -8, takes: 4, room: 0.14,
    make: (k) => new Clip(0.5).add(k.thump(1.15), 0.9).add(skin(k.r, k.about(104, 0.06), 0.28, 0.3), 0.7).add(k.crack(1300, 0.09), 1.25).add(modal(0.2, k.about(330), [[1, 1, 0.1], [1.9, 0.7, 0.07], [3.2, 0.4, 0.04]], 0.0015), 0.22).wide(() => k.debris(0.35, 900, 14, 0.03), 0.4, 0.02),
  },
  "hit.heavy": {
    peak: -3.5, takes: 3, room: 0.18, hall: 0.1, duck: [0.6, 0.35], rank: 3,
    make: (k) => new Clip(1.5).add(k.boom(46, 0.95), 1.1).add(skin(k.r, 72, 0.6, 0.35), 0.8, 0.002).add(k.thump(1.6), 0.7)
      .add(warm(level(shape(filter(pink(0.4, k.r), "bp", glide(1700, 320, 0.16), 0.5), perc(0.001, 0.22)), 0.3), 1.6), 1).add(k.crack(1500, 0.16), 1.5).add(k.metal(k.about(240), 0.4), 0.34, 0.003).wide(() => k.debris(0.9, 640, 34, 0.04), 0.8, 0.04),
  },
  block: {
    peak: -8, takes: 3, room: 0.22, hall: 0.06,
    make: (k) => new Clip(0.9).add(k.thump(1.3), 0.9).add(k.metal(k.about(372, 0.05), 0.42), 0.8, 0.001, -0.08).add(k.metal(k.about(611, 0.05), 0.24), 0.5, 0.012, 0.12)
      .add(modal(0.3, k.about(164), [[1, 1, 0.14], [2.4, 0.6, 0.08], [3.7, 0.3, 0.05]], 0.0015), 0.3).add(k.crack(1900, 0.06), 1),
  },
  death: {
    peak: -10, takes: 3, tonal: true, room: 0.12, hall: 0.26,
    make: (k) => new Clip(1.7).add(k.thump(1.5), 0.6).wide(() => level(shape(filter(filter(grains(1.3, k.r, (t) => 3800 * Math.exp(-t * 2.6) + 60, 0.003, 2), "bp", glide(2300, 650, 1.1), 0.5), "lp", 5200), swell(0.16, 1.3, 1)), 0.13), 0.75, 0.03)
      .wide(() => level(k.air(1.4, glide(520, 120, 1.1), 0.7, swell(0.12, 1.4, 1)), 0.18), 0.7).add(k.hold("choir", k.deg(5, 48), 1.4, swell(0.15, 1.4, 1)), 0.26, 0.02, -0.2).add(k.hold("choir", k.deg(1, 48), 1.4, swell(0.4, 1.4, 1)), 0.3, 0.15, 0.2),
  },
  exile: {
    peak: -10, takes: 2, tonal: true, hall: 0.4,
    make: (k) => new Clip(1.9).wide(() => k.chord("glass", [5, 9, 12].map((d) => k.deg(d, 72)), 1.3, (t) => smooth(t / 0.72) ** 2 * (1 - smooth((t - 0.72) / 0.5))), 0.5)
      .wide(() => level(k.air(0.85, glide(260, 2300, 0.75, 1.5), 0.9, (t) => smooth(t / 0.72) ** 2.2 * (1 - smooth((t - 0.72) / 0.09))), 0.18), 0.6).wide(() => k.glitter(1.2, 84, 11, 12), 0.35, 0.5).add(k.boom(54, 0.6), 0.45, 0.74),
  },
  sweep: {
    peak: -3, takes: 1, tonal: true, room: 0.12, hall: 0.4, duck: [0.22, 2.2], rank: 4,
    make: (k) => new Clip(4.6).wide(() => level(k.air(0.7, glide(180, 1500, 0.62, 1.6), 0.8, (t) => smooth(t / 0.62) ** 2.4 * (1 - smooth((t - 0.62) / 0.06))), 0.2), 0.7)
      .add(k.boom(34, 2.8), 1.15, 0.62).add(skin(k.r, 48, 1.5, 0.2), 0.8, 0.622).wide(() => level(shape(filter(pink(2.8, k.r), "bp", (t) => 900 * Math.exp(-t * 1.3) + 130, 0.45), (t) => smooth(t / 0.03) * Math.exp(-t * 1.9)), 0.26), 1, 0.62)
      .add(k.note("bell", k.deg(1, 36)), 0.62, 0.62, 0.05).wide(() => k.debris(2.6, 560, 46, 0.06), 0.4, 0.72).wide(() => k.chord("choir", [1, 5, 10].map((d) => k.deg(d, 48)), 3.4, swell(0.3, 3.4, 1)), 0.46, 0.7),
  },

  /* ------------------------------------------------------------ life, time -- */
  "life.gain": {
    peak: -12, takes: 2, tonal: true, room: 0.1, hall: 0.3,
    make(k) {
      const c = new Clip(1.9);
      [5, 8, 10].forEach((d, i) => c.add(k.note("harp", k.deg(d, 60), 1.4), 0.42, i * 0.085, -0.25 + i * 0.25).add(k.note("chime", k.deg(d, 72), 1.4), 0.15, i * 0.085, 0.25 - i * 0.25));
      return c.wide(() => k.chord("choir", [1, 5, 10].map((d) => k.deg(d, 60)), 1.5, swell(0.35, 1.5)), 0.46, 0.05);
    },
  },
  "life.loss": {
    peak: -7, takes: 2, tonal: true, room: 0.14, hall: 0.12, duck: [0.65, 0.4], rank: 2,
    make: (k) => new Clip(1.2).add(skin(k.r, 60, 0.5, 0.12), 1).add(skin(k.r, 54, 0.6, 0.08), 0.6, 0.19).add(k.thump(1.6), 0.6).add(k.crack(700, 0.1), 0.8).wide(() => k.chord("strings", [k.deg(3, 60), k.deg(5, 60)], 0.55, swell(0.05, 0.55, 1)), 0.6, 0.01).wide(() => k.chord("strings", [k.deg(1, 60), k.deg(5, 48)], 1, swell(0.08, 1, 1)), 0.6, 0.19),
  },
  "turn.mine": {
    // First two notes of the motif. Your move.
    peak: -11, takes: 1, tonal: true, room: 0.12, hall: 0.34, duck: [0.7, 0.6], rank: 2,
    make: (k) => new Clip(2.6).add(k.note("bell", k.deg(5, 60)), 0.34, 0, -0.15).add(k.note("harp", k.deg(5, 60), 1.8), 0.44, 0, -0.15).add(k.note("bell", k.deg(8, 60)), 0.42, 0.19, 0.12).add(k.note("harp", k.deg(8, 60), 2), 0.5, 0.19, 0.12)
      .wide(() => k.chord("strings", [1, 5, 8].map((d) => k.deg(d, 60)), 1.8, swell(0.3, 1.8, 1)), 0.32, 0.12).wide(() => k.glitter(1, 84, 7), 0.18, 0.24),
  },
  "turn.theirs": {
    peak: -13, takes: 1, tonal: true, room: 0.14, hall: 0.26,
    make: (k) => new Clip(1.7).add(filter(k.note("marimba", k.deg(5, 60)), "lp", 1500), 0.5, 0, 0.1).add(filter(k.note("marimba", k.deg(1, 60)), "lp", 1400), 0.55, 0.19, -0.1).wide(() => k.chord("pad", [k.deg(1, 48), k.deg(5, 48)], 1.4, swell(0.3, 1.4, 1)), 0.34, 0.05),
  },
  timer: { peak: -16, takes: 2, room: 0.2, loose: 15, make: (k) => new Clip(0.3).add(modal(0.24, 470, [[1, 1, 0.1], [2.62, 0.35, 0.05], [0.41, 0.5, 0.12]], 0.0018, k.r), 0.8).add(k.flick(1.4), 0.2) },

  victory: { peak: -4, takes: 1, tonal: true, room: 0.1, hall: 0.34, duck: [0.1, 6], rank: 5, make: (k) => finale(k, "victory") },
  defeat: { peak: -6, takes: 1, tonal: true, room: 0.1, hall: 0.36, duck: [0.1, 5.4], rank: 5, make: (k) => finale(k, "defeat") },
  "draw.game": { peak: -7, takes: 1, tonal: true, room: 0.1, hall: 0.36, duck: [0.12, 5], rank: 5, make: (k) => finale(k, "draw") },

  /* ----------------------------------------------------------------- props -- */
  "prop.stone": { peak: -10, takes: 3, room: 0.26, make: (k) => new Clip(1.2).add(modal(0.5, k.about(148), [[1, 1, 0.2], [1.73, 0.8, 0.15], [2.9, 0.5, 0.09], [4.6, 0.3, 0.05]], 0.0015, k.r), 0.35).add(level(shape(filter(grains(0.7, k.r, 900, 0.004, 2), "bp", glide(1100, 520, 0.6), 0.6), swell(0.12, 0.7, 1)), 0.16), 0.6, 0.02).wide(() => k.debris(0.9, 640, 22, 0.035), 0.42, 0.08) },
  "prop.crystal": {
    peak: -12, takes: 3, tonal: true, room: 0.1, hall: 0.4,
    make(k) {
      const c = new Clip(2.6), run = [1, 5, 8, 9, 12];
      const from = Math.floor(k.r() * 3);
      for (let i = 0; i < 3; i++) c.add(modal(2.4, hz(k.deg(run[(from + i) % 5], 76)), [[1, 1, 1.9], [1.003, 0.4, 1.6], [2.32, 0.18, 0.7], [4.25, 0.07, 0.3]], 0.002, k.r), 0.3 - i * 0.06, i * between(k.r, 0.05, 0.1), -0.4 + i * 0.4);
      return c.wide(() => k.debris(0.7, 1900, 12, 0.12), 0.2, 0.02);
    },
  },
  "prop.bell": { peak: -10, takes: 2, tonal: true, room: 0.08, hall: 0.4, make: (k) => new Clip(4.6).add(k.note("bell", k.deg(k.r() < 0.5 ? 1 : 5, 60)), 1).add(k.thump(0.8), 0.14) },
  "prop.lantern": {
    peak: -13, takes: 3, room: 0.2, hall: 0.08,
    make: (k) => new Clip(1.4).add(k.metal(k.about(610), 0.5), 0.26, 0, -0.1).add(shape(tone(0.5, (t) => 340 + 22 * Math.sin(t * 60 + 6 * t * t), [1, 0.5, 0.3, 0.15]), swell(0.1, 0.5)), 0.035, 0.05)
      .wide(() => level(filter(k.air(1.1, glide(700, 260, 0.8), 0.5, (t) => smooth(t / 0.05) * Math.exp(-t * 4)), "lp", 2200), 0.2), 0.8, 0.09).wide(() => level(shape(filter(grains(1, k.r, 40, 0.004, 2), "bp", 1800, 0.6), swell(0.1, 1, 1)), 0.08), 0.3, 0.14),
  },
  "prop.petal": {
    peak: -17, takes: 3, tonal: true, hall: 0.3,
    make: (k) => new Clip(1.5).wide(() => level(shape(filter(filter(grains(0.9, k.r, (t) => 200 + 900 * Math.exp(-t * 4), 0.005, 2), "bp", 1700, 0.5), "lp", 4200), swell(0.16, 0.9, 1)), 0.13), 0.7).sweep(level(k.air(0.8, glide(500, 900, 0.6), 0.6, swell(0.3, 0.8)), 0.12), 0.5, 0, -0.6, 0.6)
      .add(k.note("harp", k.deg(9, 60), 1), 0.16, 0.05, -0.2).add(k.note("harp", k.deg(12, 60), 1.2), 0.14, 0.15, 0.25),
  },
  "prop.neon": {
    peak: -14, takes: 3, room: 0.2,
    make(k) {
      const c = new Clip(1.3), at = [0, 0.09, 0.15, 0.31];
      const buzz = shape(tone(1.2, 120, [0.7, 1, 0.5, 0.4, 0.24, 0.2, 0.1, 0.08]), (t) => (at.some((a, i) => t >= a && t < a + [0.045, 0.03, 0.06, 9][i]) ? 1 : 0) * (t > 0.31 ? 0.75 * Math.exp(-(t - 0.31) * 3) : 1));
      filter(filter(buzz, "lp", 1500), "lp", 2600);
      for (const a of at) c.add(level(shape(filter(white(0.05, k.r), "bp", k.about(2100), 0.8), perc(0.0012, 0.02)), 0.15), 0.4, a, between(k.r, -0.3, 0.3));
      return c.add(level(buzz, 0.12), 0.6).add(modal(0.5, k.about(840, 0.04), [[1, 1, 0.3], [2.1, 0.4, 0.15]], 0.002), 0.1, 0.31);
    },
  },
  "prop.water": {
    peak: -12, takes: 3, room: 0.18, hall: 0.12,
    make(k) {
      const c = new Clip(1.4).wide(() => level(filter(k.air(0.9, glide(1500, 480, 0.6), 0.5, perc(0.012, 0.75)), "lp", 4200), 0.18), 0.75);
      for (let i = 0; i < 11; i++) c.add(k.drop(k.about(430 + 60 * i, 0.4), between(k.r, 0.018, 0.045)), between(k.r, 0.1, 0.3) * (1 - i / 14), 0.02 + i * between(k.r, 0.035, 0.085), between(k.r, -0.7, 0.7));
      return c;
    },
  },
  "prop.robot": {
    peak: -14, takes: 3, tonal: true, room: 0.18,
    make(k) {
      const c = new Clip(1).add(k.metal(k.about(420), 0.18), 0.22), steps = [[1, 5, 8], [8, 5, 9], [5, 9, 8]][Math.floor(k.r() * 3)];
      steps.forEach((d, i) => { const f = hz(k.deg(d, 60)); c.add(voice(k, 0.13, glide(f * 0.92, f, 0.05), [900, 1500], 0.02), 0.7, 0.06 + i * 0.125, -0.15 + i * 0.15); });
      return c.add(level(shape(tone(0.4, (t) => 150 + 260 * smooth(t / 0.3), [1, 0.4, 0.3, 0.15]), swell(0.18, 0.4)), 0.1), 0.24, 0.36);
    },
  },

  /* ------------------------------------------------------------ companions -- */
  "companion.chirp": { peak: -16, takes: 4, room: 0.14, make: (k) => { const f = k.about(520, 0.08); return new Clip(0.4).add(voice(k, 0.13, glide(f * 0.85, f * 1.2, 0.1), [800, 1700]), 0.8).add(voice(k, 0.17, glide(f * 1.05, f * 1.45, 0.13), [900, 1900]), 1, 0.14); } },
  "companion.happy": {
    peak: -14, takes: 3, room: 0.16,
    make(k) { const f = k.about(500, 0.06), c = new Clip(0.8); [1, 1.25, 1.5, 2].forEach((m, i) => c.add(voice(k, i === 3 ? 0.3 : 0.11, (t) => f * m * (0.93 + 0.1 * smooth(t / 0.07) - (i === 3 ? 0.08 * smooth(t / 0.3) : 0)), [850, 1800]), 0.8 + i * 0.07, i * 0.105)); return c; },
  },
  "companion.sad": { peak: -16, takes: 3, room: 0.2, hall: 0.08, make: (k) => { const f = k.about(430, 0.06); return new Clip(1.1).add(voice(k, 0.34, glide(f * 1.12, f * 0.95, 0.3), [520, 1000]), 0.8).add(voice(k, 0.6, glide(f, f * 0.62, 0.55), [430, 850]), 1, 0.38); } },
  "companion.surprise": { peak: -14, takes: 3, room: 0.16, make: (k) => { const f = k.about(440, 0.08); return new Clip(0.6).add(voice(k, 0.36, (t) => f * (1 + 0.95 * smooth(t / 0.13) - 0.22 * smooth((t - 0.15) / 0.2)), [700, 1250], 0.08), 1).add(k.puff(0.14), 0.3); } },
};

/** Renders one take. Same arguments, same samples. */
export function renderSfx(name: SfxName, scene: MusicId, r: Rng): Float32Array[] {
  const recipe = RECIPES[name];
  const c = recipe.make(new Kit(r, KEYS[scene])).finish(recipe.peak);
  return [c.l, c.r];
}

/* ---------------------------------------------------------------- ambience -- */

export type Speck = "bird" | "bird2" | "drip" | "tolling" | "pop" | "owl" | "thunder" | "train" | "ice" | "ping" | "gust" | "frog";
export interface Bed {
  gain: number;
  /** Small events: [what, mean seconds between, gain, hall send]. */
  specks: [Speck, number, number, number][];
}
export const BEDS: Record<MusicId, Bed> = {
  menu: { gain: 0.17, specks: [["pop", 0.8, 0.075, 0.05], ["gust", 19, 0.06, 0.2]] },
  ziggurat: { gain: 0.22, specks: [["bird", 6, 0.05, 0.4], ["bird2", 11, 0.045, 0.5], ["drip", 3.4, 0.06, 0.25], ["frog", 17, 0.03, 0.25]] },
  vesper: { gain: 0.2, specks: [["pop", 0.7, 0.08, 0.06], ["tolling", 41, 0.07, 0.8], ["owl", 34, 0.04, 0.8], ["gust", 13, 0.1, 0.3]] },
  neon: { gain: 0.22, specks: [["drip", 1.2, 0.06, 0.15], ["thunder", 47, 0.14, 0.4], ["train", 38, 0.08, 0.35]] },
  meridian: { gain: 0.2, specks: [["ping", 6, 0.045, 1], ["ice", 13, 0.07, 0.6], ["gust", 21, 0.07, 0.4]] },
};
const TAKES: Record<Speck, number> = { bird: 4, bird2: 4, drip: 5, tolling: 1, pop: 6, owl: 2, thunder: 2, train: 1, ice: 4, ping: 5, gust: 3, frog: 2 };
export const speckTakes = (s: Speck) => TAKES[s];

/** One strand of a place: its colour, how fast and how far it stirs, its level. */
interface Strand { colour(f: number): number; tones?: [hz: number, width: number, amp: number][]; stir: [slow: number, fast: number, depth: number]; gain: number }
const drone = (base: number, notes: [number, number][]): [number, number, number][] => notes.map(([d, a]) => { const f = hz(degree(KEYS.meridian, d, base)); return [f, f * 0.004, a]; });
const PLACES: Record<MusicId, Strand[]> = {
  // A hearth in a quiet hall.
  menu: [
    { colour: (f) => peak(f, 170, 0.9), stir: [0.09, 0.6, 0.5], gain: 1 },
    { colour: (f) => peak(f, 900, 0.8), stir: [1, 7, 0.8], gain: 0.16 },
  ],
  // A stream between stones, leaves above it.
  ziggurat: [
    { colour: (f) => peak(f, 430, 0.5), stir: [1.5, 6, 0.8], gain: 0.55 },
    { colour: (f) => peak(f, 1150, 0.55), stir: [3, 13, 1], gain: 0.42 },
    { colour: (f) => peak(f, 3100, 0.6), stir: [0.09, 0.5, 1], gain: 0.13 },
    { colour: (f) => peak(f, 150, 0.8), stir: [0.09, 0.3, 0.4], gain: 0.28 },
  ],
  // Wind that finds the gaps in the tracery.
  vesper: [
    { colour: (f) => peak(f, 210, 0.7), stir: [0.09, 0.4, 0.8], gain: 1 },
    { colour: (f) => peak(f, 590, 0.16) + 0.5 * peak(f, 790, 0.12), stir: [0.09, 0.5, 1.1], gain: 0.2 },
    { colour: (f) => peak(f, 1700, 0.7), stir: [0.09, 0.7, 1], gain: 0.05 },
  ],
  // Rain on tin, transformers, a road far below.
  neon: [
    { colour: (f) => peak(f, 2300, 0.9), stir: [0.09, 0.5, 0.35], gain: 0.24 },
    { colour: (f) => peak(f, 700, 0.8), stir: [2, 10, 0.4], gain: 0.3 },
    { colour: (f) => peak(f, 100, 0.7), tones: [[82.4, 0.6, 0.5], [164.8, 0.6, 0.24], [246.9, 0.7, 0.08]], stir: [0.09, 0.3, 0.5], gain: 0.8 },
  ],
  // The hum of something very large, and cold dust.
  meridian: [
    { colour: (f) => 0.3 * peak(f, 90, 0.6), tones: drone(36, [[1, 0.7], [5, 0.6], [8, 0.4], [12, 0.16], [16, 0.07]]), stir: [0.09, 0.25, 0.5], gain: 1 },
    { colour: (f) => peak(f, 2500, 0.5), stir: [0.09, 0.35, 1.2], gain: 0.07 },
  ],
};
/** Eleven seconds of a place, without a seam. */
export function renderBed(id: MusicId, r: Rng): Float32Array[] {
  const size = 2 ** 19, len = size / SR, coarse = 2 ** 13;
  return [0, 1].map(() => {
    const x = new Float32Array(size);
    for (const p of PLACES[id]) {
      const s = new Spectrum(size, r);
      s.noise(p.colour);
      const base = level(s.render(), 0.1);
      if (p.tones) {
        const t = new Spectrum(size, r);
        for (const [f, w, a] of p.tones) t.band(f, w, a);
        const y = level(t.render(), 0.1);
        for (let i = 0; i < size; i++) base[i] = base[i] * 0.5 + y[i];
      }
      // A stirring that closes on itself: random harmonics of the loop length.
      const [slow, fast, depth] = p.stir, waves: [number, number, number][] = [];
      for (let i = 0; i < 14; i++) waves.push([Math.max(1, Math.round(len * slow * (fast / slow) ** r())), r() * 6.283, between(r, 0.5, 1)]);
      const env = new Float32Array(coarse + 1);
      for (let i = 0; i <= coarse; i++) {
        let g = 0;
        for (const [n, ph, a] of waves) g += a * Math.sin((2 * Math.PI * n * i) / coarse + ph);
        env[i] = p.gain * Math.exp((g / 2.8) * depth - depth * depth * 0.4);
      }
      const step = size / coarse;
      for (let i = 0; i < size; i++) { const q = i / step, j = Math.floor(q); x[i] += base[i] * (env[j] + (env[j + 1] - env[j]) * (q - j)); }
    }
    const wrap = (y: Float32Array, g: number, at: number) => { const o = Math.floor(at * SR); for (let i = 0; i < y.length; i++) x[(o + i) % size] += y[i] * g; };
    const k = new Kit(r, KEYS[id]);
    if (id === "neon") for (let i = 0; i < 420; i++) wrap(k.drop(between(r, 900, 2400), between(r, 0.004, 0.009)), 0.09 * r() ** 2.5, r() * len);
    if (id === "ziggurat") for (let i = 0; i < 240; i++) wrap(k.drop(between(r, 320, 1000), between(r, 0.012, 0.035)), 0.13 * r() ** 2, r() * len);
    return x;
  });
}
export function renderSpeck(id: Speck, take: number, scene: MusicId, r: Rng): Float32Array[] {
  const k = new Kit(r, KEYS[scene]);
  const c = new Clip({ bird: 1.5, bird2: 1.6, drip: 0.5, tolling: 5.4, pop: 0.12, owl: 1.8, thunder: 5.5, train: 7, ice: 1.8, ping: 3, gust: 5, frog: 0.9 }[id]);
  const whistle = (seconds: number, f: (t: number) => number) => shape(tone(seconds, f, [1, 0.06]), swell(seconds * 0.35, seconds, 1));
  if (id === "bird") {
    const f = between(r, 1700, 2500), n = 3 + Math.floor(r() * 4);
    for (let i = 0; i < n; i++) { const g = f * between(r, 0.88, 1.16), bend = between(r, 0.8, 1.25); c.add(whistle(between(r, 0.07, 0.16), glide(g, g * bend, 0.12)), between(r, 0.5, 1), 0.02 + i * between(r, 0.13, 0.19)); }
  } else if (id === "bird2") {
    // A long two-note call that asks a question.
    const f = between(r, 1150, 1500);
    c.add(whistle(0.42, (t) => f * (1 + 0.012 * Math.sin(t * 90))), 0.8, 0.02).add(whistle(0.6, (t) => f * (1.19 + 0.16 * smooth(t / 0.5)) * (1 + 0.016 * Math.sin(t * 80))), 1, 0.5);
  } else if (id === "drip") c.add(k.drop(between(r, 500, 1500), between(r, 0.014, 0.034)), 1, 0.01);
  else if (id === "tolling") c.add(filter(k.note("bell", k.deg(1, 55)), "lp", 1100), 1);
  else if (id === "pop") c.add(modal(0.08, between(r, 500, 1500), [[1, 1, 0.012], [2.3, 0.5, 0.007]], 0.0008, r), 1).add(filter(shape(white(0.05, r), perc(0.0008, 0.012)), "bp", 2200, 0.7), 0.6);
  else if (id === "owl") for (const [t, d, g] of [[0.02, 0.3, 0.8], [0.62, 0.7, 1]]) c.add(whistle(d, (x) => 349 * (1 + 0.03 * smooth(x / 0.1) - 0.05 * smooth((x - d * 0.6) / 0.3)) * (1 + 0.006 * Math.sin(x * 44))), g, t);
  else if (id === "thunder") c.wide(() => level(shape(filter(filter(pink(5.4, r), "lp", glide(420, 110, 3)), "lp", 500), (t) => smooth(t / 0.5) * Math.exp(-t * 0.8) * (0.7 + 0.3 * Math.sin(t * 5.1 + 2 * Math.sin(t * 2.3)))), 0.2));
  else if (id === "train") c.sweep(level(shape(filter(pink(7, r), "bp", glide(240, 170, 7), 0.8), swell(3.2, 7, 1)), 0.2), 1, 0, -0.8, 0.8);
  else if (id === "ice") c.wide(() => { const f = between(r, 170, 320); return level(shape(filter(tone(1.6, (t) => f * (1 - 0.35 * smooth(t / 1.1)) * (1 + 0.05 * Math.sin(t * 31)), [1, 0.5, 0.3, 0.18]), "lp", 900), swell(0.25, 1.6, 1)), 0.1); }).wide(() => k.debris(0.8, 1700, 9, 0.08), 0.5);
  else if (id === "ping") c.add(modal(3, hz(k.deg([1, 2, 5, 9, 12][take % 5], 84)), [[1, 1, 2.6], [1.0016, 0.6, 2.2], [2.32, 0.08, 0.6]], 0.01), 1);
  else if (id === "frog") for (let i = 0; i < 3; i++) c.add(shape(tone(0.12, (t) => 420 + 160 * smooth(t / 0.1), [1, 0.5, 0.2]), swell(0.04, 0.12)), 0.8, 0.02 + i * 0.21);
  else c.wide(() => { const f = between(r, 260, 420), peakAt = between(r, 1.6, 2.6); return level(k.air(5, (t) => f * (1 + 0.8 * Math.exp(-(((t - peakAt) / 1.1) ** 2))), 1.6, swell(peakAt, 5, 1)), 0.18); });
  c.finish(-3);
  return [c.l, c.r];
}
