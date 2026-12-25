// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

/**
 * Signal kernel. Pure functions on Float32Array with no WebAudio, so everything can be
 * rendered in a worker, on the main thread or in a test, with the same result.
 */
export const SR = 48000;
const TAU = Math.PI * 2;

export type Rng = () => number;
export type Curve = number | ((t: number) => number);

/** Small seeded generator (mulberry32). */
export function rng(seed: number): Rng {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
export function hash(text: string): number {
  let h = 2166136261;
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 16777619);
  return h >>> 0;
}
export const between = (r: Rng, a: number, b: number) => a + (b - a) * r();
export const hz = (midi: number) => 440 * 2 ** ((midi - 69) / 12);
export const db = (x: number) => 10 ** (x / 20);
export const smooth = (x: number) => {
  const k = x < 0 ? 0 : x > 1 ? 1 : x;
  return k * k * (3 - 2 * k);
};
export const samples = (seconds: number) => Math.max(1, Math.round(seconds * SR));

/* --------------------------------------------------------------- envelopes -- */

/** Rounded attack, then a decay that has fallen 60 dB after `t60` seconds. */
export const perc = (attack: number, t60: number) => (t: number) =>
  t < attack ? smooth(t / attack) : Math.exp((-6.9078 * (t - attack)) / t60);
/** Swell up to `peak` seconds and away until `end`. `bend` above 1 makes the rise late. */
export const swell = (peak: number, end: number, bend = 1.6) => (t: number) =>
  t < peak ? smooth((t / peak) ** bend) : t < end ? (1 - smooth((t - peak) / (end - peak))) ** 1.4 : 0;
/** Exponential glide between two frequencies. */
export const glide = (from: number, to: number, seconds: number, bend = 1) => (t: number) =>
  from * (to / from) ** (Math.min(1, t / seconds) ** bend);

export function shape(x: Float32Array, env: (t: number) => number): Float32Array {
  for (let i = 0; i < x.length; i++) x[i] *= env(i / SR);
  return x;
}

/* ------------------------------------------------------------------ sources -- */

export function white(seconds: number, r: Rng): Float32Array {
  const x = new Float32Array(samples(seconds));
  for (let i = 0; i < x.length; i++) x[i] = r() * 2 - 1;
  return x;
}
/** Pink noise (Kellet), about the same level as `white` after normalising. */
export function pink(seconds: number, r: Rng): Float32Array {
  const x = new Float32Array(samples(seconds));
  let a = 0, b = 0, c = 0;
  for (let i = 0; i < x.length; i++) {
    const w = r() * 2 - 1;
    a = 0.99765 * a + w * 0.099046;
    b = 0.963 * b + w * 0.2965164;
    c = 0.57 * c + w * 1.0526913;
    x[i] = (a + b + c + w * 0.1848) * 0.28;
  }
  return x;
}
/**
 * Fibre noise: many tiny irregular grains, the sound of paper, leaves, embers and gravel.
 * `density` is grains per second, `grain` their length in seconds.
 */
export function grains(seconds: number, r: Rng, density: Curve, grain: number, spread = 3): Float32Array {
  const x = new Float32Array(samples(seconds));
  const rate = typeof density === "number" ? () => density : density;
  let t = 0;
  for (;;) {
    t += -Math.log(1 - r() * 0.9999) / Math.max(1, rate(t));
    const at = Math.floor(t * SR);
    if (at >= x.length) break;
    const n = Math.max(4, Math.floor(grain * SR * (0.4 + r() * 1.2)));
    const g = (r() < 0.5 ? -1 : 1) * r() ** spread;
    for (let i = 0; i < n && at + i < x.length; i++) {
      const k = i / n;
      x[at + i] += g * (r() * 2 - 1) * k ** 0.2 * (1 - k) ** 3;
    }
  }
  return x;
}
/** Sum of sines on a moving fundamental. `partials` holds amplitudes of harmonics 1, 2, 3... */
export function tone(seconds: number, freq: Curve, partials: number[] = [1], phase = 0): Float32Array {
  const x = new Float32Array(samples(seconds));
  let p = phase;
  const at = typeof freq === "number" ? null : freq;
  let f = at ? 0 : (freq as number);
  for (let i = 0; i < x.length; i++) {
    if (at) f = at(i / SR);
    p += f / SR;
    let s = 0;
    for (let k = 0; k < partials.length; k++) if (f * (k + 1) < 18000) s += partials[k] * Math.sin(TAU * p * (k + 1));
    x[i] = s;
  }
  return x;
}
/** Damped resonators struck at once: ratio to the fundamental, amplitude, seconds to −60 dB. */
export type Mode = [ratio: number, amp: number, t60: number];
export function modal(seconds: number, f0: number, modes: Mode[], strike = 0.0015, r?: Rng): Float32Array {
  const n = samples(seconds);
  const x = new Float32Array(n);
  for (const [ratio, amp, t60] of modes) {
    const f = f0 * ratio;
    if (f > 17000 || f < 12) continue;
    const rho = Math.exp(-6.9078 / (t60 * SR));
    const c = 2 * rho * Math.cos((TAU * f) / SR);
    const d = rho * rho;
    // Start every mode at a zero crossing so that the strike cannot click.
    const w = (TAU * f) / SR;
    const p = r && f > 400 ? (r() - 0.5) * 0.6 : 0;
    let y1 = amp * Math.sin(p - w) / rho, y2 = amp * Math.sin(p - 2 * w) / d;
    const end = Math.min(n, samples(t60 * 1.35));
    for (let i = 0; i < end; i++) {
      const y = c * y1 - d * y2;
      y2 = y1;
      y1 = y;
      x[i] += y;
    }
  }
  const a = samples(strike);
  for (let i = 0; i < a && i < n; i++) x[i] *= smooth(i / a);
  return x;
}
/** Extended Karplus-Strong string. `bright` 0..1 is the pick, `damp` 0..1 the string. */
export function pluck(seconds: number, f: number, r: Rng, o: { t60: number; bright: number; damp: number; pick?: number }): Float32Array {
  const n = samples(seconds);
  const x = new Float32Array(n);
  const s = o.damp * 0.5; // one-zero-ish loop filter: y = (1-s)·x + s·x[-1]
  const w = (TAU * f) / SR;
  // Phase delay and loss of the loop filter at the fundamental, compensated below.
  const hr = 1 - s + s * Math.cos(w), hi = -s * Math.sin(w);
  const delay = SR / f - Math.atan2(-hi, hr) / w;
  let whole = Math.floor(delay);
  let frac = delay - whole;
  if (frac < 0.2) { frac += 1; whole -= 1; }
  const ap = (1 - frac) / (1 + frac);
  const loss = Math.min(0.99995, Math.exp(-6.9078 / (o.t60 * f)) / Math.hypot(hr, hi));
  const line = new Float32Array(whole);
  let lp = 0, mean = 0;
  const k = 0.06 + 0.9 * o.bright;
  for (let i = 0; i < whole; i++) mean += line[i] = lp += k * (r() * 2 - 1 - lp);
  for (let i = 0; i < whole; i++) line[i] -= mean / whole;
  const pick = Math.max(1, Math.round(whole * (o.pick ?? 0.17)));
  const comb = line.slice();
  for (let i = 0; i < whole; i++) line[i] = comb[i] - 0.92 * comb[(i + whole - pick) % whole];
  let last = 0, apx = 0, apy = 0;
  for (let i = 0, j = 0; i < n; i++) {
    const v = line[j];
    x[i] = v;
    const y = loss * ((1 - s) * v + s * last);
    last = v;
    const z = ap * y + apx - ap * apy;
    apx = y;
    apy = z;
    line[j] = z;
    if (++j === whole) j = 0;
  }
  return x;
}

/* ------------------------------------------------------------------ filters -- */

type FilterKind = "lp" | "hp" | "bp" | "notch";
/** State-variable filter, in place. The cutoff may move without zipper noise. */
export function filter(x: Float32Array, kind: FilterKind, freq: Curve, q = 0.7071): Float32Array {
  let s1 = 0, s2 = 0, g = 0, a1 = 0, a2 = 0, a3 = 0;
  const k = 1 / q;
  const at = typeof freq === "number" ? null : freq;
  const set = (f: number) => {
    g = Math.tan((Math.PI * Math.min(Math.max(f, 8), SR * 0.45)) / SR);
    a1 = 1 / (1 + g * (g + k));
    a2 = g * a1;
    a3 = g * a2;
  };
  if (!at) set(freq as number);
  for (let i = 0; i < x.length; i++) {
    if (at && (i & 15) === 0) set(at(i / SR));
    const v3 = x[i] - s2;
    const v1 = a1 * s1 + a2 * v3;
    const v2 = s2 + a2 * s1 + a3 * v3;
    s1 = 2 * v1 - s1;
    s2 = 2 * v2 - s2;
    x[i] = kind === "lp" ? v2 : kind === "bp" ? k * v1 : kind === "hp" ? x[i] - k * v1 - v2 : x[i] - k * v1;
  }
  return x;
}
/** Peaking or shelving-like boost: adds a resonant band. */
export function boost(x: Float32Array, f: number, q: number, gain: number): Float32Array {
  const y = filter(x.slice(), "bp", f, q);
  for (let i = 0; i < x.length; i++) x[i] += gain * y[i];
  return x;
}
/** Gentle analogue-style saturation that keeps small signals untouched. */
export function warm(x: Float32Array, drive = 1): Float32Array {
  const g = 1 / Math.tanh(drive);
  for (let i = 0; i < x.length; i++) x[i] = Math.tanh(x[i] * drive) * g;
  return x;
}

/* ----------------------------------------------------------------- spectral -- */

const circles = new Map<number, { cos: Float64Array; sin: Float64Array }>();
function circle(n: number) {
  let c = circles.get(n);
  if (!c) {
    c = { cos: new Float64Array(n / 2), sin: new Float64Array(n / 2) };
    for (let i = 0; i < n / 2; i++) {
      c.cos[i] = Math.cos((TAU * i) / n);
      c.sin[i] = Math.sin((TAU * i) / n);
    }
    circles.set(n, c);
  }
  return c;
}
export function ifft(re: Float64Array, im: Float64Array): void {
  const n = re.length;
  for (let i = 1, j = 0; i < n; i++) {
    let bit = n >> 1;
    for (; j & bit; bit >>= 1) j ^= bit;
    j ^= bit;
    if (i < j) {
      let t = re[i]; re[i] = re[j]; re[j] = t;
      t = im[i]; im[i] = im[j]; im[j] = t;
    }
  }
  const { cos, sin } = circle(n);
  for (let len = 2; len <= n; len <<= 1) {
    const half = len >> 1, step = n / len;
    for (let i = 0; i < n; i += len)
      for (let j = 0, k = 0; j < half; j++, k += step) {
        const a = i + j, b = a + half;
        const x = re[b] * cos[k] - im[b] * sin[k];
        const y = re[b] * sin[k] + im[b] * cos[k];
        re[b] = re[a] - x; im[b] = im[a] - y;
        re[a] += x; im[a] += y;
      }
  }
}
/**
 * Builds a sound from its spectrum. The result repeats without a seam, which makes ideal
 * loops for pads, choirs, bowed strings, wind and rain.
 */
export class Spectrum {
  private readonly re: Float64Array;
  private readonly im: Float64Array;
  readonly bin: number;
  constructor(readonly size: number, private readonly r: Rng) {
    this.re = new Float64Array(size);
    this.im = new Float64Array(size);
    this.bin = SR / size;
  }
  /** One steady partial snapped to the grid. */
  line(f: number, amp: number, phase = this.r()) {
    const k = Math.round(f / this.bin);
    if (k < 1 || k >= this.size / 2) return;
    this.re[k] += amp * Math.sin(TAU * phase);
    this.im[k] -= amp * Math.cos(TAU * phase);
  }
  /** A partial smeared over `width` Hz: an ensemble of slightly different players. */
  band(f: number, width: number, amp: number) {
    const w = Math.max(width / this.bin, 0.6);
    const c = f / this.bin;
    const from = Math.max(1, Math.floor(c - w * 2.2)), to = Math.min(this.size / 2 - 1, Math.ceil(c + w * 2.2));
    const g = amp / Math.sqrt(w * 1.2533);
    for (let k = from; k <= to; k++) {
      const a = g * Math.exp(-(((k - c) / w) ** 2)), p = TAU * this.r();
      this.re[k] += a * Math.cos(p);
      this.im[k] += a * Math.sin(p);
    }
  }
  /** Noise with the given magnitude at each frequency. */
  noise(mag: (f: number) => number) {
    const scale = Math.sqrt(this.bin / 1000);
    for (let k = 1; k < this.size / 2; k++) {
      const a = mag(k * this.bin) * scale;
      if (a < 1e-7) continue;
      const p = TAU * this.r();
      this.re[k] += a * Math.cos(p);
      this.im[k] += a * Math.sin(p);
    }
  }
  render(): Float32Array {
    ifft(this.re, this.im);
    return Float32Array.from(this.re);
  }
}
/** Bell curve on a logarithmic frequency axis, for formants and noise colours. */
export const peak = (f: number, centre: number, octaves: number) => Math.exp(-((Math.log2(f / centre) / octaves) ** 2));

/* ------------------------------------------------------------------- mixing -- */

export function peakOf(...ch: Float32Array[]): number {
  let m = 0;
  for (const x of ch) for (let i = 0; i < x.length; i++) { const a = Math.abs(x[i]); if (a > m) m = a; }
  return m;
}
export function scale(x: Float32Array, g: number): Float32Array {
  for (let i = 0; i < x.length; i++) x[i] *= g;
  return x;
}
/** Loudest 150 ms, as RMS. */
export function loudness(x: Float32Array): number {
  const n = Math.min(x.length, samples(0.15));
  let s = 0, m = 0;
  for (let i = 0; i < x.length; i++) {
    s += x[i] * x[i];
    if (i >= n) s -= x[i - n] * x[i - n];
    if (s > m) m = s;
  }
  return Math.sqrt(m / n);
}
/** Same loudness for every note of an instrument, never above full scale. */
export function level(x: Float32Array, rms = 0.16): Float32Array {
  const p = peakOf(x), l = loudness(x);
  return p > 0 ? scale(x, Math.min(rms / l, 0.9 / p)) : x;
}
export function fades(x: Float32Array, head: number, tail: number): Float32Array {
  const a = Math.min(samples(head), x.length), b = Math.min(samples(tail), x.length);
  for (let i = 0; i < a; i++) x[i] *= smooth(i / a);
  for (let i = 0; i < b; i++) x[x.length - 1 - i] *= smooth(i / b);
  return x;
}

/** A stereo sketch pad on which effects are layered. */
export class Clip {
  readonly l: Float32Array;
  readonly r: Float32Array;
  constructor(readonly seconds: number) {
    this.l = new Float32Array(samples(seconds));
    this.r = new Float32Array(samples(seconds));
  }
  /** Equal-power placement. Times are in seconds, pan is −1..1. */
  add(x: Float32Array, gain = 1, at = 0, pan = 0): this {
    const o = Math.round(at * SR);
    const a = ((pan + 1) * Math.PI) / 4;
    const gl = gain * Math.cos(a) * Math.SQRT2, gr = gain * Math.sin(a) * Math.SQRT2;
    const n = Math.min(x.length, this.l.length - o);
    for (let i = Math.max(0, -o); i < n; i++) {
      this.l[o + i] += x[i] * gl;
      this.r[o + i] += x[i] * gr;
    }
    return this;
  }
  /** Two different takes hard left and right give a wide image without phase tricks. */
  wide(make: () => Float32Array, gain = 1, at = 0, width = 0.85): this {
    return this.add(make(), gain * 0.7071, at, -width).add(make(), gain * 0.7071, at, width);
  }
  /** Moves across the image while it sounds. */
  sweep(x: Float32Array, gain: number, at: number, from: number, to: number): this {
    const o = Math.round(at * SR);
    const n = Math.min(x.length, this.l.length - o);
    for (let i = 0; i < n; i++) {
      const a = ((from + (to - from) * (i / x.length) + 1) * Math.PI) / 4;
      this.l[o + i] += x[i] * gain * Math.cos(a) * Math.SQRT2;
      this.r[o + i] += x[i] * gain * Math.sin(a) * Math.SQRT2;
    }
    return this;
  }
  /** Removes rumble and DC, rounds both ends, and sets the peak. */
  finish(peakDb: number, highpass = 28): this {
    for (const x of [this.l, this.r]) fades(filter(x, "hp", highpass), 0.0012, Math.min(0.7, this.seconds * 0.22));
    const g = db(peakDb) / Math.max(1e-6, peakOf(this.l, this.r));
    scale(this.l, g);
    scale(this.r, g);
    return this;
  }
}

/* -------------------------------------------------------------------- rooms -- */

/**
 * Stereo impulse response. Bands decay at their own speed, as in a real room, so the
 * tail grows darker and never hisses.
 */
export function impulse(kind: "room" | "hall"): Float32Array[] {
  const hall = kind === "hall";
  const seconds = hall ? 4.4 : 1.25;
  const bands: [number, number, number][] = hall
    ? [[180, 3.6, 0.6], [360, 4.2, 0.9], [720, 3.9, 1], [1440, 3.1, 0.85], [2880, 2.1, 0.55], [5760, 1.15, 0.26], [10000, 0.55, 0.1]]
    : [[180, 0.8, 0.5], [360, 1.05, 0.8], [720, 1.0, 1], [1440, 0.85, 0.9], [2880, 0.62, 0.62], [5760, 0.4, 0.34], [10000, 0.22, 0.14]];
  return [0, 1].map((side) => {
    const r = rng(hash(kind) + side * 977);
    const out = new Float32Array(samples(seconds));
    for (const [f, t60, gain] of bands) {
      const x = filter(filter(white(seconds, r), "bp", f, 1.1), "bp", f, 0.8);
      const build = hall ? 0.045 : 0.009;
      shape(x, (t) => gain * Math.exp((-6.9078 * t) / t60) * smooth(t / build));
      for (let i = 0; i < x.length; i++) out[i] += x[i];
    }
    // A few early reflections put walls around the sound.
    const count = hall ? 9 : 12, span = hall ? 0.09 : 0.034, body = loudness(out);
    for (let i = 0; i < count; i++) {
      const at = samples(0.004 + span * ((i + r()) / count) ** 1.3);
      const tap = filter(filter(white(0.004, r), "lp", 4200), "hp", 250);
      const g = (body * (hall ? 3.2 : 5) * (1 - i / count / 1.4)) / Math.max(1e-6, peakOf(tap));
      for (let j = 0; j < tap.length; j++) if (at + j < out.length) out[at + j] += tap[j] * g * (1 - j / tap.length);
    }
    return fades(filter(out, "hp", hall ? 160 : 130), 0, 0.2);
  });
}
