// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { MusicId, SfxName, Volumes } from "../contracts";
import type { Bank } from "./bank";
import { db, hash, rng, type Rng } from "./dsp";
import { RECIPES } from "./sfx";

/** Three ways into the mix: straight, through a small room, through the great hall. */
export interface Sends { dry: AudioNode; room: AudioNode; hall: AudioNode }

/** Moves a parameter without a click, from wherever it is now. */
export function ease(p: AudioParam, value: number, at: number, tau: number) {
  p.cancelScheduledValues(at);
  p.setTargetAtTime(value, at, tau);
}
export function panner(ctx: BaseAudioContext, pan: number): AudioNode {
  const p = Math.max(-1, Math.min(1, pan));
  if (typeof ctx.createStereoPanner === "function") {
    const n = ctx.createStereoPanner();
    n.pan.value = p;
    return n;
  }
  const n = ctx.createPanner();
  n.panningModel = "equalpower";
  n.positionX ? (n.positionX.value = p, n.positionZ.value = -Math.sqrt(1 - p * p)) : n.setPosition(p, 0, -Math.sqrt(1 - p * p));
  return n;
}

/** Three faders that move as one. */
class Fader {
  readonly nodes: [GainNode, GainNode, GainNode];
  readonly sends: Sends;
  constructor(ctx: BaseAudioContext, to: Sends, value: number) {
    const make = (dest: AudioNode) => {
      const g = ctx.createGain();
      g.gain.value = value;
      g.connect(dest);
      return g;
    };
    this.nodes = [make(to.dry), make(to.room), make(to.hall)];
    const [dry, room, hall] = this.nodes;
    this.sends = { dry, room, hall };
  }
  ease(value: number, at: number, tau: number) { for (const g of this.nodes) ease(g.gain, value, at, tau); }
}
export { Fader };

interface Voice { name: SfxName; start: number; end: number; rank: number; gain: GainNode; src: AudioBufferSourceNode }
const MAX_VOICES = 26;
/** Buses, rooms, master chain and effect voices. */
export class Mixer {
  readonly music: Fader;
  readonly effects: Fader;
  readonly ambience: Fader;
  readonly master: GainNode;
  private readonly duck: Fader;
  private readonly convolvers: Record<"room" | "hall", ConvolverNode>;
  private ducked = { amount: 1, until: 0 };
  private voices: Voice[] = [];
  private readonly turn = new Map<string, number>();
  private readonly r: Rng = rng(hash("mixer"));

  constructor(readonly ctx: BaseAudioContext, readonly bank: Bank) {
    const { destination } = ctx;
    // Safety net: linear up to −3 dBFS, then a soft knee that never reaches full scale.
    const clip = ctx.createWaveShaper();
    const curve = new Float32Array(4097);
    for (let i = 0; i < curve.length; i++) {
      const x = (i / 2048 - 1) * 1.5, a = Math.abs(x), k = 0.708;
      curve[i] = Math.sign(x) * (a < k ? a : k + (0.985 - k) * Math.tanh((a - k) / (0.985 - k)));
    }
    clip.curve = curve;
    const preClip = ctx.createGain();
    preClip.gain.value = 1 / 1.5;
    preClip.connect(clip).connect(destination);
    // Browsers add make-up gain to compressors. It is known, so take it off again.
    const squeeze = (threshold: number, ratio: number, knee: number, attack: number, release: number, trim: number) => {
      const c = ctx.createDynamicsCompressor();
      c.threshold.value = threshold;
      c.ratio.value = ratio;
      c.knee.value = knee;
      c.attack.value = attack;
      c.release.value = release;
      const g = ctx.createGain();
      g.gain.value = db(trim);
      c.connect(g);
      return { in: c, out: g };
    };
    const limiter = squeeze(-5, 16, 3, 0.002, 0.16, -2.5);
    limiter.out.connect(preClip);
    this.master = ctx.createGain();
    this.master.connect(limiter.in);
    const glue = squeeze(-18, 1.7, 14, 0.025, 0.28, -4.2);
    glue.out.connect(this.master);
    const rooms = { room: ctx.createConvolver(), hall: ctx.createConvolver() };
    this.convolvers = rooms;
    for (const [n, g] of [["room", 0.9], ["hall", 0.95]] as const) {
      const back = ctx.createGain();
      back.gain.value = g;
      rooms[n].connect(back).connect(glue.in);
    }
    const sum: Sends = { dry: glue.in, ...rooms };
    this.duck = new Fader(ctx, sum, 1);
    this.music = new Fader(ctx, this.duck.sends, 1);
    this.effects = new Fader(ctx, sum, 1);
    this.ambience = new Fader(ctx, sum, 1);
  }
  /** The rooms are synthesised too. Until they arrive the mix is simply dry. */
  async furnish() {
    await Promise.all((["room", "hall"] as const).map(async (name) => {
      await this.bank.want({ kind: "space", name }, 90);
      const s = this.bank.get({ kind: "space", name });
      if (s) this.convolvers[name].buffer = this.fit(s.buffer);
    }));
  }
  /** Convolvers, unlike sources, insist on the rate of the context. */
  private fit(b: AudioBuffer): AudioBuffer {
    const { ctx } = this, ratio = b.sampleRate / ctx.sampleRate;
    if (ratio === 1) return b;
    const out = ctx.createBuffer(b.numberOfChannels, Math.floor(b.length / ratio), ctx.sampleRate);
    for (let c = 0; c < b.numberOfChannels; c++) {
      const x = b.getChannelData(c), y = out.getChannelData(c);
      for (let i = 0; i < y.length; i++) { const p = i * ratio, j = Math.floor(p); y[i] = x[j] + ((x[j + 1] ?? 0) - x[j]) * (p - j); }
    }
    return out;
  }
  volumes(v: Volumes, tau = 0.06) {
    const t = this.ctx.currentTime;
    // Squared, so that the middle of a slider sounds like half.
    const law = (x: number) => { const k = Number.isFinite(x) ? Math.min(1, Math.max(0, x)) : 1; return k * k; };
    ease(this.master.gain, law(v.master), t, tau);
    this.music.ease(law(v.music), t, tau);
    this.effects.ease(law(v.effects), t, tau);
    this.ambience.ease(law(v.ambience), t, tau);
  }

  /** Starts an effect at `at`. Returns false when its samples are not there yet. */
  play(name: SfxName, scene: MusicId, at: number, o: { pan?: number; gain?: number; pitch?: number } = {}): boolean {
    const recipe = RECIPES[name];
    const key = recipe.tonal ? scene : "menu";
    const first = this.turn.get(name) ?? Math.floor(this.r() * recipe.takes);
    let sound = null;
    for (let i = 0; i < recipe.takes && !sound; i++) {
      const take = (first + i) % recipe.takes;
      sound = this.bank.get({ kind: "sfx", name, take, scene: key });
      if (sound) this.turn.set(name, take + 1);
    }
    if (!sound) return false;
    const { ctx } = this;
    // Crowd control: copies in the same instant get quieter, and a full stage lets the oldest go.
    this.voices = this.voices.filter((v) => v.end > ctx.currentTime);
    const twins = this.voices.filter((v) => v.name === name && Math.abs(v.start - at) < 0.09).length;
    if (twins >= 4) return true;
    const rank = recipe.rank ?? 1;
    if (this.voices.length >= MAX_VOICES) {
      const victim = this.voices.reduce((a, b) => (b.rank < a.rank || (b.rank === a.rank && b.start < a.start) ? b : a));
      if (victim.rank > rank) return true;
      ease(victim.gain.gain, 0, ctx.currentTime, 0.012);
      victim.src.stop(ctx.currentTime + 0.08);
      this.voices.splice(this.voices.indexOf(victim), 1);
    }
    const crowd = this.voices.filter((v) => v.start > at - 0.25).length;
    const level = (o.gain ?? 1) * 0.72 ** twins * (1 / (1 + 0.05 * crowd)) * db((this.r() - 0.5) * 2);
    const cents = (this.r() - 0.5) * 2 * (recipe.loose ?? (recipe.tonal ? 5 : 70));
    const rate = Math.min(4, Math.max(0.25, o.pitch || 1)) * 2 ** (cents / 1200);
    const src = ctx.createBufferSource();
    src.buffer = sound.buffer;
    src.playbackRate.value = rate;
    const gain = ctx.createGain();
    gain.gain.value = Math.min(2, Math.max(0, level));
    const pan = panner(ctx, (o.pan ?? 0) * 0.85);
    src.connect(gain).connect(pan).connect(this.effects.sends.dry);
    for (const [amount, send] of [[recipe.room, this.effects.sends.room], [recipe.hall, this.effects.sends.hall]] as const) {
      if (!amount) continue;
      const g = ctx.createGain();
      g.gain.value = amount;
      pan.connect(g).connect(send);
    }
    src.start(at);
    this.voices.push({ name, start: at, end: at + sound.buffer.duration / rate, rank, gain, src });
    if (recipe.duck) {
      const [depth, hold] = recipe.duck;
      const amount = 1 - (1 - depth) * Math.min(1, o.gain ?? 1);
      // A small hit inside a big moment must not bring the music back early.
      const inside = at < this.ducked.until;
      const deep = inside ? Math.min(amount, this.ducked.amount) : amount;
      const until = inside ? Math.max(at + hold, this.ducked.until) : at + hold;
      this.ducked = { amount: deep, until };
      this.duck.ease(deep, at, 0.035);
      for (const g of this.duck.nodes) g.gain.setTargetAtTime(1, until, 0.55);
    }
    return true;
  }
}
