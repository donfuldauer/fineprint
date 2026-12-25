// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// The acting vocabulary. Performances move these channels; each character decides what a
// raised arm or a drooping ear means for its own body.
import type { Emote } from "../contracts";

export interface Pose {
  x: number; y: number; z: number;
  /** Positive is short and wide, negative tall and thin. */
  squash: number;
  /** Body: forward, to its left, around. */
  lean: number; sway: number; spin: number;
  /** Head: down, to its left shoulder, around. */
  nod: number; tilt: number; turn: number;
  /** Arms 0 rest, 1 raised. */
  armL: number; armR: number; waveL: number; waveR: number;
  /** Ears, tufts, antennae, leaves: 1 perked, -1 drooping. */
  ears: number; earL: number; earR: number;
  tail: number; wag: number;
  /** Eyes. lid 0 open, 1 closed, negative wide. */
  lid: number; low: number; anger: number; happy: number; pupil: number; eyeX: number; eyeY: number;
  smile: number; open: number;
  /** Inner light: 0 normal, 1 blazing, -1 almost out. */
  glow: number;
  /** Bloom of a flower, spread of wings, speed of gears. */
  special: number;
  /** 1 hides the body (melting into a shadow, ducking into a shell). */
  hide: number;
  /** 0..1 how far a performance takes over the gaze. */
  hold: number;
}
export const CHANNELS = [
  "x", "y", "z", "squash", "lean", "sway", "spin", "nod", "tilt", "turn", "armL", "armR", "waveL", "waveR", "ears", "earL", "earR",
  "tail", "wag", "lid", "low", "anger", "happy", "pupil", "eyeX", "eyeY", "smile", "open", "glow", "special", "hide", "hold",
] as const satisfies readonly (keyof Pose)[];

export const rest = (): Pose => Object.fromEntries(CHANNELS.map((c) => [c, 0])) as unknown as Pose;

/** Curves into a key: s smooth, i accelerate, o decelerate, b overshoot, l linear. */
export type Ease = "s" | "i" | "o" | "b" | "l";
export type Key = [time: number, value: number, ease?: Ease];
export type Tracks = Partial<Record<keyof Pose, Key[]>>;

export interface Performance {
  seconds: number;
  tracks: Tracks;
  /** Oscillations and noise on top. t is seconds into the performance. */
  extra?(p: Pose, t: number): void;
  /** One-shot moments. The name goes to the character's `cue`. */
  cues?: [time: number, name: string][];
}

function ease(k: number, e: Ease): number {
  switch (e) {
    case "i": return k * k * k;
    case "o": return 1 - (1 - k) ** 3;
    case "b": { const q = k - 1; return 1 + 2.4 * q * q * q + 1.4 * q * q; }
    case "l": return k;
    default: return k * k * (3 - 2 * k);
  }
}

export function sample(keys: Key[], t: number): number {
  if (t <= keys[0][0]) return keys[0][1];
  for (let i = 1; i < keys.length; i++) {
    const [b, v, e] = keys[i];
    if (t < b) {
      const [a, u] = keys[i - 1];
      return u + (v - u) * ease((t - a) / (b - a), e ?? "s");
    }
  }
  return keys[keys.length - 1][1];
}

export function perform(perf: Performance, t: number, into: Pose, weight: number) {
  const p = rest();
  for (const c in perf.tracks) p[c as keyof Pose] = sample(perf.tracks[c as keyof Pose]!, t);
  perf.extra?.(p, t);
  for (const c of CHANNELS) if (p[c]) into[c] += p[c] * weight;
}

/** 0 outside [a, b], 1 inside, with soft shoulders. */
export const span = (t: number, a: number, b: number, soft = 0.15) =>
  Math.max(0, Math.min(1, (t - a) / soft, (b - t) / soft));

export function mix(base: Performance, more: Partial<Performance>): Performance {
  return {
    seconds: more.seconds ?? base.seconds,
    tracks: { ...base.tracks, ...more.tracks },
    cues: more.cues ?? base.cues,
    extra: base.extra && more.extra ? (p, t) => { base.extra!(p, t); more.extra!(p, t); } : (more.extra ?? base.extra),
  };
}

/* A jump: crouch, launch, hang, land, settle. Returns tracks from time `a`. */
export function hop(a: number, height: number, air = 0.42): { y: Key[]; squash: Key[] } {
  return {
    y: [[a, 0], [a + 0.13, 0], [a + 0.13 + air / 2, height, "o"], [a + 0.13 + air, 0, "i"]],
    squash: [[a, 0], [a + 0.11, 0.2, "o"], [a + 0.2, -0.17, "o"], [a + 0.13 + air * 0.55, -0.02], [a + 0.12 + air, -0.12], [a + 0.2 + air, 0.24, "o"], [a + 0.34 + air, -0.06], [a + 0.48 + air, 0]],
  };
}
export function hops(...list: ReturnType<typeof hop>[]): Pick<Tracks, "y" | "squash"> {
  // A following jump starts while the previous one settles.
  const join = (keys: Key[][]) => keys.reduce((all, next) => [...all.filter((k) => k[0] < next[0][0]), ...next], [] as Key[]);
  return { y: join(list.map((h) => h.y)), squash: join(list.map((h) => h.squash)) };
}

const TAU = Math.PI * 2;

/** The shared script. Characters bend it to their own temper. */
export const SCRIPT: Record<Emote, Performance> = {
  hello: {
    seconds: 2.3,
    tracks: {
      ...hops(hop(0.05, 0.16, 0.34)),
      armR: [[0.2, 0], [0.55, 1, "b"], [1.85, 1], [2.2, 0]],
      tilt: [[0.3, 0], [0.7, 0.2, "b"], [1.8, 0.16], [2.2, 0]],
      nod: [[0.3, 0], [0.6, -0.14], [1.9, -0.1], [2.2, 0]],
      ears: [[0, 0], [0.25, 1, "b"], [1.9, 0.6], [2.3, 0]],
      wag: [[0.2, 0], [0.5, 1], [1.9, 1], [2.3, 0]],
      smile: [[0.1, 0], [0.35, 1, "o"], [2, 1], [2.3, 0]],
      open: [[0.35, 0], [0.55, 0.75, "b"], [1.2, 0.6], [1.5, 0]],
      happy: [[0.9, 0], [1.05, 1], [1.65, 1], [1.8, 0]],
      hold: [[0, 0.4], [2, 0.4], [2.3, 0]],
    },
    extra(p, t) { p.waveR += Math.sin(t * 15) * span(t, 0.5, 1.9); },
    cues: [[0.2, "voice.chirp"], [0.62, "sign.hello"]],
  },
  cheer: {
    seconds: 2.4,
    tracks: {
      ...hops(hop(0.02, 0.42, 0.44), hop(0.68, 0.55, 0.5)),
      spin: [[0.78, 0], [1.34, TAU]],
      armL: [[0.05, 0], [0.3, 1, "b"], [1.9, 1], [2.3, 0]],
      armR: [[0.05, 0], [0.3, 1, "b"], [1.9, 1], [2.3, 0]],
      nod: [[0.05, 0], [0.3, -0.3], [1.9, -0.22], [2.3, 0]],
      ears: [[0, 0], [0.2, 1], [2, 0.8], [2.4, 0]],
      wag: [[0, 0], [0.2, 1.3], [2, 1.3], [2.4, 0]],
      happy: [[0.12, 0], [0.24, 1], [1.95, 1], [2.1, 0]],
      smile: [[0, 0], [0.15, 1], [2.1, 1], [2.4, 0]],
      open: [[0.1, 0], [0.25, 1, "b"], [1.7, 0.9], [2.05, 0]],
      glow: [[0, 0], [0.25, 0.7], [1.6, 0.9], [2.4, 0]],
      special: [[0.05, 0], [0.45, 1, "b"], [1.8, 1], [2.4, 0]],
      hold: [[0, 1], [2, 1], [2.4, 0]],
    },
    extra(p, t) {
      p.waveL += Math.sin(t * 17) * 0.7 * span(t, 0.3, 2);
      p.waveR += Math.sin(t * 17 + 1) * 0.7 * span(t, 0.3, 2);
    },
    cues: [[0.12, "voice.happy"], [0.34, "burst"], [1.35, "burst"], [1.36, "voice.happy"]],
  },
  gasp: {
    seconds: 1.9,
    tracks: {
      y: [[0, 0], [0.06, 0], [0.17, 0.15, "o"], [0.32, 0, "i"]],
      squash: [[0, 0], [0.06, 0.1], [0.16, -0.24, "o"], [0.34, 0.1], [0.5, -0.09], [1.3, -0.07], [1.75, 0]],
      z: [[0.05, 0], [0.2, -0.12, "o"], [1.3, -0.1], [1.8, 0]],
      lean: [[0.05, 0], [0.2, -0.24, "o"], [1.2, -0.14], [1.75, 0]],
      nod: [[0.05, 0], [0.2, -0.12, "o"], [1.2, 0], [1.75, 0]],
      armL: [[0.05, 0], [0.22, 0.62, "b"], [1.2, 0.55], [1.7, 0]],
      armR: [[0.05, 0], [0.22, 0.62, "b"], [1.2, 0.55], [1.7, 0]],
      ears: [[0.02, 0], [0.14, 1.3, "o"], [1.2, 0.8], [1.8, 0]],
      lid: [[0, 0], [0.08, -0.35, "o"], [1.25, -0.3], [1.45, 0]],
      pupil: [[0, 0], [0.1, -0.5, "o"], [1.2, -0.4], [1.6, 0]],
      open: [[0.02, 0], [0.13, 0.85, "o"], [1.1, 0.6], [1.5, 0]],
      smile: [[0, 0], [0.1, -0.5], [1.4, -0.4], [1.8, 0]],
      tail: [[0, 0], [0.15, 1, "o"], [1.2, 0.6], [1.8, 0]],
      glow: [[0, 0], [0.1, 0.5], [0.6, -0.1], [1.8, 0]],
      hold: [[0, 0], [1.9, 0]],
    },
    extra(p, t) { p.x += Math.sin(t * 62) * 0.007 * span(t, 0.2, 1.2); },
    cues: [[0.06, "voice.surprise"], [0.1, "sign.bang"]],
  },
  taunt: {
    seconds: 2.5,
    tracks: {
      z: [[0, 0], [0.35, 0.1], [2, 0.1], [2.4, 0]],
      lean: [[0, 0], [0.18, -0.12], [0.42, 0.2, "b"], [1.95, 0.16], [2.4, 0]],
      sway: [[0.4, 0], [0.75, 0.13], [1.1, -0.13], [1.45, 0.13], [1.8, -0.06], [2.3, 0]],
      nod: [[0, 0], [0.18, 0.12], [0.45, -0.24, "b"], [1.95, -0.2], [2.4, 0]],
      tilt: [[0.4, 0], [0.75, -0.2], [1.1, 0.2], [1.45, -0.2], [1.8, 0.1], [2.3, 0]],
      armL: [[0.2, 0], [0.5, 0.35, "b"], [1.9, 0.35], [2.4, 0]],
      armR: [[0.55, 0], [0.8, 0.75, "b"], [1.9, 0.7], [2.3, 0]],
      ears: [[0, 0], [0.3, -0.5], [2, -0.4], [2.4, 0]],
      tail: [[0, 0], [0.4, 0.7], [2, 0.7], [2.4, 0]],
      wag: [[0.3, 0], [0.6, 0.6], [2, 0.6], [2.4, 0]],
      lid: [[0.1, 0], [0.35, 0.42], [2, 0.42], [2.3, 0]],
      anger: [[0.1, 0], [0.35, 0.75], [2, 0.75], [2.3, 0]],
      smile: [[0.2, 0], [0.45, 0.9], [2, 0.9], [2.4, 0]],
      hold: [[0, 0], [2.5, 0]],
    },
    extra(p, t) { p.waveR += Math.sin(t * 11) * span(t, 0.8, 1.9) * 0.8; },
    cues: [[0.35, "voice.chirp"], [0.8, "sign.note"], [1.1, "voice.chirp"]],
  },
  sad: {
    seconds: 3.1,
    tracks: {
      squash: [[0, 0], [0.35, -0.05], [0.95, 0.14], [2.5, 0.12], [3, 0]],
      lean: [[0.2, 0], [0.95, 0.12], [2.5, 0.12], [3, 0]],
      nod: [[0, 0], [0.3, -0.08], [1, 0.42], [2.4, 0.38], [3, 0]],
      ears: [[0.1, 0], [0.8, -1.1], [2.5, -1], [3.1, 0]],
      tail: [[0, 0], [0.8, -1], [2.5, -1], [3.1, 0]],
      lid: [[0.2, 0], [0.8, 0.5], [2.4, 0.5], [2.8, 0]],
      anger: [[0.1, 0], [0.5, -1], [2.5, -1], [2.9, 0]],
      eyeY: [[0.3, 0], [0.8, -0.28], [2.4, -0.25], [2.8, 0]],
      smile: [[0, 0], [0.4, -1], [2.5, -1], [3, 0]],
      glow: [[0, 0], [0.9, -0.7], [2.3, -0.7], [3.1, 0]],
      special: [[0, 0], [0.8, -0.8], [2.4, -0.8], [3.1, 0]],
      hold: [[0, 0], [0.6, 1], [2.4, 1], [3, 0]],
    },
    extra(p, t) {
      p.turn += Math.sin(t * 3.4) * 0.14 * span(t, 0.9, 2.5, 0.3);
      p.squash += Math.abs(Math.sin(t * 4.6)) * -0.035 * span(t, 0.9, 2.4);
    },
    cues: [[0.35, "voice.sad"], [1.2, "tear"], [1.75, "tear"]],
  },
  think: {
    seconds: 3.2,
    tracks: {
      tilt: [[0, 0], [0.4, 0.26], [1.3, 0.24], [1.6, -0.16], [2.35, -0.16], [2.5, 0]],
      nod: [[0, 0], [0.4, -0.18], [2.35, -0.16], [2.5, -0.28], [3.1, 0]],
      turn: [[0, 0], [0.4, -0.3], [1.3, -0.3], [1.6, 0.3], [2.35, 0.3], [2.5, 0]],
      eyeX: [[0, 0], [0.3, -0.24], [1.3, -0.24], [1.45, 0.24], [2.3, 0.24], [2.45, 0]],
      eyeY: [[0, 0], [0.3, 0.26], [2.3, 0.26], [2.45, 0]],
      armR: [[0.1, 0], [0.5, 0.5], [2.35, 0.5], [2.5, 1, "b"], [2.9, 0.9], [3.2, 0]],
      lid: [[0.1, 0], [0.4, 0.28], [2.3, 0.28], [2.42, -0.25], [2.8, 0]],
      earL: [[0, 0], [0.4, 0.6], [2.3, 0.6], [2.6, 0]],
      earR: [[0, 0], [0.4, -0.5], [2.3, -0.5], [2.6, 0]],
      ears: [[2.35, 0], [2.48, 1.2, "o"], [2.9, 0.5], [3.2, 0]],
      y: [[2.35, 0], [2.47, 0.1, "o"], [2.62, 0, "i"]],
      squash: [[2.3, 0], [2.36, 0.08], [2.46, -0.12], [2.66, 0.1], [2.9, 0]],
      smile: [[0, 0], [0.4, -0.25], [2.3, -0.2], [2.5, 1], [3, 0.8], [3.2, 0]],
      open: [[2.4, 0], [2.5, 0.7, "b"], [2.9, 0]],
      glow: [[2.35, 0], [2.48, 0.9], [3.1, 0]],
      hold: [[0, 0], [0.3, 1], [2.4, 1], [2.7, 0]],
    },
    extra(p, t) { p.waveR += Math.sin(t * 9) * 0.35 * span(t, 0.6, 2.2); },
    cues: [[0.25, "sign.query"], [2.42, "sign.bang"], [2.42, "voice.chirp"]],
  },
  win: {
    seconds: 4.2,
    tracks: {
      ...hops(hop(0.25, 0.75, 0.62), hop(1.25, 0.35, 0.4), hop(1.8, 0.35, 0.4), hop(2.35, 0.5, 0.5)),
      spin: [[0.42, 0], [1, TAU, "o"], [2.45, TAU], [3, TAU * 2, "o"]],
      armL: [[0.2, 0], [0.3, -0.2], [0.5, 1.1, "b"], [3.7, 1], [4.2, 0]],
      armR: [[0.2, 0], [0.3, -0.2], [0.5, 1.1, "b"], [3.7, 1], [4.2, 0]],
      nod: [[0, 0], [0.3, 0.16], [0.55, -0.34, "o"], [3.7, -0.26], [4.2, 0]],
      ears: [[0, 0], [0.4, 1.2], [3.7, 0.9], [4.2, 0]],
      wag: [[0, 0], [0.3, 1.6], [3.7, 1.6], [4.2, 0]],
      happy: [[0.25, 0], [0.4, 1], [3.7, 1], [3.85, 0]],
      smile: [[0, 0], [0.3, 1], [3.8, 1], [4.2, 0]],
      open: [[0.25, 0], [0.5, 1, "b"], [3.2, 1], [3.8, 0]],
      glow: [[0.1, 0], [0.55, 1.4], [3.3, 1.2], [4.2, 0]],
      special: [[0.2, 0], [0.7, 1.15, "b"], [3.6, 1], [4.2, 0]],
      tail: [[0.2, 0], [0.5, 1], [3.6, 1], [4.2, 0]],
      hold: [[0, 1], [3.8, 1], [4.2, 0]],
    },
    extra(p, t) {
      p.waveL += Math.sin(t * 16) * 0.8 * span(t, 0.8, 3.7);
      p.waveR += Math.sin(t * 16 + 1.4) * 0.8 * span(t, 0.8, 3.7);
      p.sway += Math.sin(t * 8) * 0.08 * span(t, 1.3, 3.6);
    },
    cues: [[0.3, "voice.happy"], [0.62, "burst"], [1.02, "land"], [1.4, "voice.happy"], [1.78, "burst"], [2.6, "burst"], [2.7, "voice.happy"], [3, "land"]],
  },
  lose: {
    seconds: 4.4,
    tracks: {
      squash: [[0, 0], [0.3, -0.08], [0.95, 0.28, "i"], [1.1, 0.2], [3.7, 0.2], [4.3, 0]],
      lean: [[0, 0], [0.3, -0.14], [0.95, 0.16, "i"], [3.7, 0.14], [4.3, 0]],
      sway: [[0, 0], [0.3, 0.1], [0.6, -0.12], [1, 0.1], [3.7, 0.1], [4.3, 0]],
      nod: [[0, 0], [0.3, -0.18], [1, 0.52, "i"], [1.2, 0.44], [3.7, 0.44], [4.3, 0]],
      tilt: [[0.7, 0], [1.05, 0.16], [3.7, 0.16], [4.3, 0]],
      ears: [[0, 0], [0.8, -1.35], [3.7, -1.3], [4.4, 0]],
      tail: [[0, 0], [0.8, -1.3], [3.7, -1.3], [4.4, 0]],
      lid: [[0.3, 0], [1, 0.62], [2.2, 0.62], [2.35, 1], [2.9, 1], [3.05, 0.55], [3.7, 0.5], [4.2, 0]],
      anger: [[0, 0], [0.5, -1.1], [3.8, -1], [4.3, 0]],
      eyeY: [[0.4, 0], [1, -0.25], [3.7, -0.2], [4.2, 0]],
      smile: [[0, 0], [0.4, -1.1], [3.8, -1.1], [4.3, 0]],
      open: [[0.2, 0], [0.4, 0.4], [0.9, 0], [2.3, 0], [2.5, 0.3], [2.9, 0]],
      glow: [[0, 0], [1, -0.95], [3.6, -0.9], [4.4, 0]],
      special: [[0, 0], [1, -1], [3.6, -1], [4.4, 0]],
      hold: [[0, 0.5], [0.8, 1], [3.7, 1], [4.3, 0]],
    },
    extra(p, t) { p.squash += Math.sin(t * 2.6) * 0.02 * span(t, 1.2, 3.7, 0.4); },
    cues: [[0.3, "voice.sad"], [0.98, "land"], [1.1, "sign.spiral"], [1.7, "tear"], [2.3, "voice.sad"], [2.7, "tear"]],
  },
};
