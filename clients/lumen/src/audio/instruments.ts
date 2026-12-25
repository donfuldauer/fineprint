// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { between, boost, fades, filter, glide, grains, hash, hz, level, modal, peak, perc, pink, pluck, rng, samples, shape, smooth, Spectrum, SR, swell, tone, warm, white, type Mode, type Rng } from "./dsp";

export interface Sample {
  x: Float32Array;
  /** Frequency the sample really has. Playback rate is wanted / root. */
  root: number;
  loop: boolean;
}
export interface Instrument {
  /** Semitones between rendered notes. Others are repitched from the nearest one. */
  step: number;
  /** Drums ignore pitch: the note number selects a take. */
  drum?: boolean;
  /** Loops play twice from different places, left and right, as an ensemble does. */
  ensemble?: boolean;
  loop?: boolean;
  render(f: number, r: Rng): { x: Float32Array; root?: number };
}
const BIG = 2 ** 18, MID = 2 ** 17;
const snap = (f: number, size: number) => Math.round(f / (SR / size)) * (SR / size);

/** Harmonic stack smeared into an ensemble. */
function ensemble(f: number, r: Rng, size: number, cents: number, amp: (n: number, f: number) => number, air?: (f: number) => number) {
  const s = new Spectrum(size, r);
  for (let n = 1; n * f < 14000 && n < 90; n++) {
    const a = amp(n, n * f);
    if (a > 1e-5) s.band(n * f, (2 ** (cents / 1200) - 1) * f * n ** 0.85, a);
  }
  if (air) s.noise(air);
  return { x: level(s.render(), 0.16), root: f };
}
/** One player: firm harmonics with a narrow haze around them. */
function solo(f: number, r: Rng, haze: number, amp: (n: number, f: number) => number, air: (f: number) => number, coherent: boolean) {
  const root = snap(f, MID);
  const s = new Spectrum(MID, r);
  for (let n = 1; n * root < 13000 && n < 70; n++) {
    const a = amp(n, n * root);
    if (a < 1e-5) continue;
    s.line(n * root, a, coherent ? 0 : r());
    s.band(n * root, 1.2 + n * 0.35, a * haze);
  }
  s.noise(air);
  return { x: level(s.render(), 0.16), root };
}
const lowpass = (f: number, cut: number, slope = 2) => 1 / Math.sqrt(1 + (f / cut) ** (2 * slope));

export const INSTRUMENTS = {
  /** Felt piano: soft hammer, three strings that drift apart, a little key noise. */
  piano: {
    step: 3,
    render(f, r) {
      const modes: Mode[] = [];
      const B = 0.00032 * (f / 261) ** 1.3;
      const life = 8.5 * (261 / f) ** 0.62;
      for (let n = 1; n <= 22 && n * f < 7000; n++) {
        const ratio = n * Math.sqrt(1 + B * n * n);
        const a = (Math.abs(Math.sin((Math.PI * n) / 7.3)) + 0.06) * n ** -0.95 * Math.exp((-n * f) / 1500 - n * 0.09);
        const t = Math.max(0.25, life / (1 + 0.32 * n));
        const d = 0.00028 * (1 + r() * 0.5);
        modes.push([ratio * (1 - d), a * 0.62, t * 0.34], [ratio * (1 + d), a * 0.3, t], [ratio, a * 0.2, t * 0.8]);
      }
      const dur = Math.min(6, Math.max(1.6, life * 0.72));
      const x = level(modal(dur, f, modes, 0.004, r));
      const felt = filter(shape(pink(0.12, r), perc(0.003, 0.07)), "lp", 700);
      const wood = modal(0.2, 92, [[1, 1, 0.12], [2.3, 0.4, 0.07]], 0.003);
      for (let i = 0; i < felt.length; i++) x[i] += felt[i] * 0.11 + wood[i] * 0.022;
      return { x: fades(x, 0.001, dur * 0.35) };
    },
  },
  harp: {
    step: 3,
    render(f, r) {
      const dur = Math.min(4.2, 1.5 + 420 / f);
      const x = pluck(dur, f, r, { t60: Math.min(5.5, 2.2 + 560 / f), bright: Math.min(0.62, 0.2 + f / 2600), damp: 0.62, pick: 0.37 });
      boost(boost(x, 190, 1.4, 0.35), 420, 1.2, 0.25);
      return { x: fades(level(filter(x, "lp", 5200)), 0.0012, dur * 0.4) };
    },
  },
  /** Two choirs of strings and a quill, voiced darker than the real thing. */
  harpsichord: {
    step: 3,
    render(f, r) {
      const dur = Math.min(3.2, 1.3 + 300 / f);
      const x = pluck(dur, f, r, { t60: 2.4 + 180 / f, bright: 0.72, damp: 0.3, pick: 0.11 });
      const y = pluck(dur, f * 2.0008, r, { t60: 1.7, bright: 0.55, damp: 0.36, pick: 0.15 });
      for (let i = 0; i < x.length; i++) x[i] = x[i] + y[i] * 0.34;
      boost(x, 240, 1.2, 0.5);
      filter(x, "lp", (t) => 2300 + 3600 * Math.exp(-t * 7), 0.6);
      return { x: fades(level(x), 0.0012, dur * 0.4) };
    },
  },
  kalimba: {
    step: 3,
    render(f, r) {
      const long = 2.1 * (520 / f) ** 0.5;
      const x = level(modal(2.2, f, [[1, 1, long], [1.0035, 0.22, long * 0.7], [2.01, 0.1, 0.5], [5.42, 0.13, 0.16], [6.3, 0.06, 0.1], [11.1, 0.02, 0.04]], 0.0022, r));
      const box = modal(0.25, 178, [[1, 1, 0.16], [1.9, 0.5, 0.09], [3.1, 0.25, 0.05]], 0.002);
      const nail = filter(shape(white(0.02, r), perc(0.001, 0.012)), "bp", 1900, 0.8);
      for (let i = 0; i < box.length; i++) x[i] += box[i] * 0.05 + (nail[i] ?? 0) * 0.1;
      return { x: fades(x, 0.001, 0.8) };
    },
  },
  marimba: {
    step: 3,
    render(f, r) {
      const long = 1.5 * (262 / f) ** 0.75;
      const x = level(modal(1.9, f, [[1, 1, long], [3.93, 0.2, long * 0.32], [9.6, 0.05, 0.08]], 0.003, r));
      const mallet = filter(shape(pink(0.05, r), perc(0.002, 0.03)), "lp", 900);
      for (let i = 0; i < mallet.length; i++) x[i] += mallet[i] * 0.16;
      return { x: fades(x, 0.001, 0.6) };
    },
  },
  /** Cast bell with hum, minor third and nominal, heard from across a square. */
  bell: {
    step: 4,
    render(f, r) {
      const x = modal(5.5, f, [[0.5, 0.42, 7], [0.5012, 0.2, 6], [1, 0.75, 4.6], [1.002, 0.3, 4], [1.19, 0.34, 3.1], [1.5, 0.2, 2.2], [2, 0.6, 2.5], [2.006, 0.22, 2.2], [2.52, 0.12, 1.3], [3.01, 0.14, 1], [4.1, 0.09, 0.7], [5.43, 0.04, 0.4]], 0.003, r);
      return { x: fades(level(filter(x, "lp", 4200)), 0.001, 2.4) };
    },
  },
  /** Celesta and music box in one: pure, small, soft. */
  chime: {
    step: 3,
    render(f, r) {
      const t = 2.6 * (1046 / f) ** 0.5;
      const x = modal(3.2, f, [[1, 1, t], [1.0025, 0.3, t * 0.85], [2.004, 0.17, t * 0.4], [3.01, 0.06, t * 0.25], [4.07, 0.09, 0.24], [6.6, 0.03, 0.08]], 0.0025, r);
      return { x: fades(level(filter(x, "lp", 6500)), 0.001, 1.2) };
    },
  },
  /** Finger on the rim of a wet glass. */
  glass: {
    step: 4, loop: true, ensemble: true,
    render: (f, r) => ensemble(f, r, BIG, 5, (n, h) => [0, 1, 0.13, 0.05, 0.022, 0.01][n] * lowpass(h, 3800) || 0, (h) => 0.012 * peak(h, f * 1.02, 0.12) + 0.0012 * peak(h, 2600, 0.7)),
  },
  pad: {
    step: 5, loop: true, ensemble: true,
    render: (f, r) => ensemble(f, r, BIG, 16, (n, h) => n ** -1.25 * lowpass(h, 1500) * (n % 2 ? 1 : 0.75)),
  },
  strings: {
    step: 5, loop: true, ensemble: true,
    render: (f, r) => ensemble(f, r, BIG, 13, (n, h) => n ** -0.95 * (0.35 + 0.7 * peak(h, 480, 0.8) + 0.35 * peak(h, 1700, 0.8)) * lowpass(h, 3000), (h) => 0.004 * peak(h, 2600, 1)),
  },
  /** Mixed voices on a round "oh". */
  choir: {
    step: 5, loop: true, ensemble: true,
    render: (f, r) => ensemble(f, r, BIG, 21, (n, h) => n ** -0.75 * (peak(h, 440, 0.42) + 0.5 * peak(h, 820, 0.28) + 0.1 * peak(h, 2650, 0.22) + 0.12 * lowpass(h, 700)), (h) => 0.006 * (peak(h, 900, 0.8) + 0.4 * peak(h, 3000, 0.5))),
  },
  cello: {
    step: 3, loop: true,
    render: (f, r) => solo(f, r, 0.32, (n, h) => n ** -0.85 * (0.3 + 0.9 * peak(h, 230, 0.55) + 0.75 * peak(h, 480, 0.4) + 0.4 * peak(h, 980, 0.4) + 0.28 * peak(h, 2100, 0.45)) * lowpass(h, 2900), (h) => 0.006 * peak(h, 700, 1.4) + 0.003 * peak(h, 2600, 0.9), true),
  },
  /** Wooden flute: mostly breath and fundamental. */
  flute: {
    step: 3, loop: true,
    render: (f, r) => solo(f, r, 0.22, (n, h) => ([0, 1, 0.34, 0.2, 0.05, 0.03, 0.012][n] ?? 0) * lowpass(h, 3600), (h) => 0.03 * peak(h, f, 0.22) + 0.016 * peak(h, f * 2, 0.2) + 0.01 * peak(h, 2300, 1.1), false),
  },
  /** Soft horns for noble moments. */
  horn: {
    step: 4, loop: true, ensemble: true,
    render: (f, r) => ensemble(f, r, MID, 7, (n, h) => n ** -0.7 * (0.25 + peak(h, 420, 0.75)) * lowpass(h, 1100, 1.6), (h) => 0.002 * peak(h, 1200, 1)),
  },
  sub: {
    step: 6, loop: true,
    render(f, r) {
      const root = snap(f, MID / 2);
      const s = new Spectrum(MID / 2, r);
      [1, 0.2, 0.075, 0.02].forEach((a, i) => s.line(root * (i + 1), a, 0));
      return { x: level(s.render(), 0.2), root };
    },
  },
  /** Rounded analogue bass, two oscillators a hair apart. */
  bass: {
    step: 4, loop: true,
    render(f, r) {
      const root = snap(f, MID);
      const s = new Spectrum(MID, r);
      const beat = SR / MID;
      for (let n = 1; n * root < 2400; n++) {
        const a = n ** -1 * lowpass(n * root, 420, 1.5);
        s.line(n * root, a * 0.8, 0);
        s.line(n * root + n * beat, a * (n === 1 ? 0.12 : 0.4), 0);
      }
      return { x: warm(level(s.render(), 0.2), 1.2), root };
    },
  },
  /** Analogue pluck: every harmonic closes at its own speed, as a filter would. */
  arp: {
    step: 3,
    render(f, r) {
      const modes: Mode[] = [];
      for (let n = 1; n * f < 6500 && n < 26; n++) {
        const a = n ** -1.05 * (n % 2 ? 1 : 0.55) * lowpass(n * f, 3000);
        const t = 0.95 / (1 + (n - 1) * 0.42);
        modes.push([n * 1.0018, a, t], [n * 0.9984, a * 0.85, t]);
      }
      return { x: fades(level(modal(1.1, f, modes, 0.004, r)), 0.002, 0.4) };
    },
  },
  /** Slow neon lead: hollow, sung more than played. */
  lead: {
    step: 3, loop: true, ensemble: true,
    render: (f, r) => ensemble(f, r, BIG, 8, (n, h) => n ** -1.15 * (n % 2 ? 1 : 0.35) * lowpass(h, 1900)),
  },

  /* ---- percussion: the note number picks one of the takes ---- */
  frame: { step: 1, drum: true, render: (_, r) => ({ x: skin(r, 82, 0.55, 0.16) }) },
  taiko: { step: 1, drum: true, render: (_, r) => ({ x: skin(r, 55, 1.15, 0.1) }) },
  timpani: {
    step: 3,
    render(f, r) {
      const x = level(modal(2.6, f, [[1, 1, 2.1], [1.5, 0.62, 1.6], [1.99, 0.34, 1.1], [2.44, 0.2, 0.7], [0.62, 0.3, 0.2]], 0.004, r), 0.2);
      const hit = filter(shape(pink(0.08, r), perc(0.002, 0.05)), "lp", 500);
      for (let i = 0; i < hit.length; i++) x[i] += hit[i] * 0.35;
      return { x: fades(x, 0.001, 0.9) };
    },
  },
  slap: {
    step: 1, drum: true,
    render(_, r) {
      const x = modal(0.3, between(r, 205, 220), [[1, 1, 0.16], [1.7, 0.6, 0.11], [2.6, 0.45, 0.08], [3.9, 0.25, 0.05]], 0.0015, r);
      const n = filter(shape(white(0.3, r), perc(0.001, 0.06)), "bp", 1500, 0.7);
      for (let i = 0; i < x.length; i++) x[i] = x[i] * 0.5 + n[i] * 0.5;
      return { x: fades(level(x), 0.001, 0.1) };
    },
  },
  shaker: {
    step: 1, drum: true,
    render(_, r) {
      const x = filter(filter(grains(0.16, r, 5200, 0.0016, 1.5), "bp", between(r, 4600, 5400), 0.7), "lp", 8000);
      return { x: fades(level(shape(x, swell(0.045, 0.15))), 0.004, 0.05) };
    },
  },
  wood: {
    step: 1, drum: true,
    render: (_, r) => ({ x: fades(level(modal(0.22, between(r, 590, 640), [[1, 1, 0.09], [2.55, 0.4, 0.05], [0.34, 0.35, 0.08]], 0.0015, r)), 0.001, 0.08) }),
  },
  kick: {
    step: 1, drum: true,
    render(_, r) {
      const x = shape(tone(0.42, (t) => 47 + 78 * Math.exp(-t * 42), [1, 0.08]), perc(0.003, 0.4));
      const n = filter(shape(pink(0.03, r), perc(0.001, 0.02)), "lp", 1600);
      for (let i = 0; i < n.length; i++) x[i] += n[i] * 0.2;
      return { x: fades(level(warm(x, 1.3), 0.25), 0.001, 0.12) };
    },
  },
  /** Wire brush dragged into a snare. */
  brush: {
    step: 1, drum: true,
    render(_, r) {
      const x = filter(filter(grains(0.34, r, 9000, 0.0014, 1.2), "bp", 2300, 0.45), "lp", 6500);
      shape(x, (t) => 0.35 * smooth(t / 0.03) * Math.exp(-t * 9) + Math.exp(-((t - 0.035) ** 2) / 0.0001) * 0.7 + 0.6 * smooth((t - 0.03) / 0.01) * Math.exp(-(t - 0.03) * 22));
      const body = modal(0.2, 188, [[1, 1, 0.13], [1.62, 0.5, 0.09]], 0.004);
      level(x);
      for (let i = 0; i < body.length; i++) x[i] += body[i] * 0.16;
      return { x: fades(level(x), 0.002, 0.12) };
    },
  },
  hat: {
    step: 1, drum: true,
    render: (_, r) => ({ x: fades(level(shape(filter(filter(white(0.09, r), "hp", 5200), "lp", 9500), perc(0.0015, between(r, 0.05, 0.075)))), 0.001, 0.03) }),
  },
  /** Long roll on a dark cymbal that arrives on its peak. */
  cymbal: {
    step: 1, drum: true,
    render(_, r) {
      const s = new Spectrum(MID, r);
      s.noise((f) => 0.5 * peak(f, 3200, 0.9) + 0.35 * peak(f, 900, 0.8));
      for (let i = 0; i < 60; i++) s.band(between(r, 300, 5200), 1.5, 0.05);
      const x = s.render().slice(0, samples(2.7));
      return { x: fades(level(shape(x, swell(1.9, 2.7, 2.2)), 0.12), 0.05, 0.3) };
    },
  },
} satisfies Record<string, Instrument>;

/** A big soft drum: falling pitch, uneven membrane modes, a palm of noise. */
export function skin(r: Rng, f: number, t60: number, slap: number): Float32Array {
  const dur = t60 * 1.25;
  const x = shape(tone(dur, (t) => f * (1 + 0.55 * Math.exp(-t * 34)), [1, 0.1]), perc(0.003, t60));
  const m = modal(dur, f * between(r, 0.98, 1.02), [[1.59, 0.42, t60 * 0.55], [2.14, 0.3, t60 * 0.4], [2.65, 0.18, t60 * 0.3], [3.6, 0.1, t60 * 0.18]], 0.003, r);
  const n = filter(shape(pink(dur, r), perc(0.002, 0.07)), "lp", glide(2600, 420, 0.06));
  for (let i = 0; i < x.length; i++) x[i] += m[i] * 0.55 + n[i] * slap * 3;
  return fades(level(x, 0.24), 0.001, dur * 0.35);
}

export type InstrumentId = keyof typeof INSTRUMENTS;
export const instrument = (id: InstrumentId): Instrument => INSTRUMENTS[id];
/** The rendered note that serves `midi`. */
export function anchor(id: InstrumentId, midi: number): number {
  const { step, drum } = instrument(id);
  return drum ? ((Math.round(midi) % 4) + 4) % 4 : Math.round(midi / step) * step;
}
/** Renders a note at its exact pitch, mono. Shared by music and effects. */
export function renderNote(id: InstrumentId, midi: number, r: Rng): Sample {
  const ins = instrument(id);
  const f = hz(midi);
  const { x, root } = ins.render(f, r);
  return { x, root: root ?? f, loop: ins.loop ?? false };
}
/** Loops recently used by effects. A chord swell needs the same few notes again and again. */
const loops = new Map<string, Float32Array>();
/** A held note with its own swell, for effects. */
export function hold(id: InstrumentId, midi: number, seconds: number, env: (t: number) => number, r: Rng): Float32Array {
  const key = id + midi;
  const x = loops.get(key) ?? renderNote(id, midi, rng(hash(key))).x;
  loops.delete(key);
  loops.set(key, x);
  if (loops.size > 24) loops.delete(loops.keys().next().value!);
  const out = new Float32Array(samples(seconds));
  const o = Math.floor(r() * x.length);
  for (let i = 0; i < out.length; i++) out[i] = x[(i + o) % x.length] * env(i / SR);
  return out;
}
