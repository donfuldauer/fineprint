// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { MusicId } from "../contracts";
import type { Bank } from "./bank";
import { between, hash, hz, rng, smooth, type Rng } from "./dsp";
import { anchor, instrument } from "./instruments";
import { ease, Fader, panner, type Mixer } from "./mixer";
import type { Task } from "./render";
import { SCORES, type Note, type Part, type Score } from "./scores";
import { BEDS, speckTakes } from "./sfx";

interface Channel { part: Part; in: GainNode; layer: GainNode; pump?: GainNode; level: number; lfo?: OscillatorNode }
interface Cue extends Note { at: number; secs: number }

/** Samples that a scene needs for its first page, so they can be made before it is entered. */
export function opening(id: MusicId): Task[] {
  const { parts, compose } = SCORES[id];
  const all = new Map(compose(0, rng(hash(id))).notes.map((n) => {
    const { inst } = parts[n.part], midi = anchor(inst, n.midi);
    return [inst + midi, { kind: "note", inst, midi } as Task];
  }));
  return [...all.values()];
}
/** Plays one score for ever: writes sections ahead, schedules notes just before they sound. */
export class Player {
  private readonly score: Score;
  private readonly fader: Fader;
  private readonly ambience: Fader;
  private readonly channels = new Map<string, Channel>();
  private readonly r: Rng;
  private queue: Cue[] = [];
  private section = 0;
  /** Context time at which the written music ends. */
  private written = 0;
  private started = false;
  private stopped = false;
  private readonly sources: AudioScheduledSourceNode[] = [];
  private bedOn = false;
  private specks: { at: number; index: number }[] = [];
  readonly used = new Set<string>();

  constructor(private readonly ctx: BaseAudioContext, private readonly mixer: Mixer, private readonly bank: Bank, readonly id: MusicId, seed: number, private intensity: number) {
    this.score = SCORES[id];
    this.r = rng(hash(id) + seed);
    this.fader = new Fader(ctx, mixer.music.sends, 0);
    this.ambience = new Fader(ctx, mixer.ambience.sends, 0);
    const { sends } = this.fader;
    const echo = this.echo(this.score.echo * (60 / this.score.bpm));
    for (const [name, part] of Object.entries(this.score.parts)) {
      const input = ctx.createGain(), layer = ctx.createGain();
      input.gain.value = part.gain * this.score.trim;
      const level = this.levelOf(part);
      layer.gain.value = level;
      let tail: AudioNode = input.connect(layer);
      const ch: Channel = { part, in: input, layer, level };
      if (part.pump) tail = tail.connect(ch.pump = ctx.createGain());
      if (part.pan) tail = tail.connect(panner(ctx, part.pan));
      tail.connect(sends.dry);
      for (const [amount, to] of [[part.room, sends.room], [part.hall, sends.hall], [part.echo, echo]] as const) {
        if (!amount) continue;
        const g = ctx.createGain();
        g.gain.value = amount;
        tail.connect(g).connect(to);
      }
      if (part.vibrato) {
        ch.lfo = ctx.createOscillator();
        ch.lfo.frequency.value = 4.7 + (hash(name) % 10) / 14;
        ch.lfo.start();
      }
      this.channels.set(name, ch);
    }
  }

  /** Soft ping-pong echo that darkens as it repeats. */
  private echo(time: number): AudioNode {
    const { ctx } = this;
    const input = ctx.createGain();
    const l = ctx.createDelay(2), r = ctx.createDelay(2), dark = ctx.createBiquadFilter(), thin = ctx.createBiquadFilter(), back = ctx.createGain();
    l.delayTime.value = r.delayTime.value = Math.min(1.9, time);
    dark.type = "lowpass";
    dark.frequency.value = 2400;
    thin.type = "highpass";
    thin.frequency.value = 260;
    back.gain.value = 0.42;
    const cross = ctx.createGain();
    cross.gain.value = 0.65;
    input.connect(thin).connect(dark).connect(l);
    l.connect(cross).connect(r);
    r.connect(back).connect(l);
    const pl = panner(ctx, -0.7), pr = panner(ctx, 0.7);
    l.connect(pl).connect(this.fader.sends.dry);
    r.connect(pr).connect(this.fader.sends.dry);
    return input;
  }
  private levelOf(p: Part, x = this.intensity): number {
    let g = 1;
    if (p.on) g *= smooth((x - p.on[0]) / (p.on[1] - p.on[0]));
    if (p.off) g *= 1 - 0.7 * smooth((x - p.off[0]) / (p.off[1] - p.off[0]));
    return g;
  }
  /** The whole orchestra leans in a little as well: about 3 dB from calm to climax. */
  private swell() { return 0.84 + 0.32 * this.intensity; }
  setIntensity(x: number, at = this.ctx.currentTime) {
    this.intensity = x;
    for (const ch of this.channels.values()) {
      ch.level = this.levelOf(ch.part);
      ease(ch.layer.gain, ch.level, at, 1.1);
    }
    if (this.started && !this.stopped) this.fader.ease(this.swell(), at, 1.6);
  }

  private noteTask(n: Note): Task {
    const { inst } = this.score.parts[n.part];
    return { kind: "note", inst, midi: anchor(inst, n.midi) };
  }
  /** Writes the next section and orders its samples. */
  private write(rank: number): Promise<unknown> {
    const { score } = this;
    const page = score.compose(this.section++, this.r);
    const beat = 60 / score.bpm, length = page.bars * page.bpb, last = length - page.bpb, bar = page.bpb;
    // The last bar of some sections leans back by up to a sixth.
    const slow = page.rit ? 0.17 : 0;
    const time = (b: number) => (b + (b > last ? (slow * (b - last) ** 2) / bar : 0)) * beat;
    const wants = new Map<string, Task>();
    for (const n of page.notes) {
      const { loose = 0.004 } = score.parts[n.part];
      let b = n.beat;
      if (score.swing && Math.abs((b * 4) % 2 - 1) < 0.01) b += score.swing * 0.5;
      const at = this.written + time(b) + (this.r() - 0.4) * loose;
      this.queue.push({ ...n, vel: n.vel * between(this.r, 0.93, 1.05), at: Math.max(this.written, at), secs: time(b + n.dur) - time(b) });
      const task = this.noteTask(n);
      wants.set(JSON.stringify(task), task);
    }
    this.queue.sort((a, b) => a.at - b.at);
    this.written += time(length);
    return Promise.all([...wants.values()].map((t) => {
      if (t.kind === "note") this.used.add(`note/${t.inst}/${t.midi}`);
      return this.bank.want(t, rank);
    }));
  }
  /** Fades in when the first page of music is ready. */
  async start(fade = 2.4) {
    this.written = this.ctx.currentTime;
    const bed = this.bank.want({ kind: "bed", scene: this.id }, 60);
    const scene = this.id;
    this.place = Promise.all([bed.then(() => this.startBed(fade)), ...BEDS[scene].specks.flatMap(([name]) =>
      Array.from({ length: speckTakes(name) }, (_, take) => this.bank.want({ kind: "speck", name, take, scene }, 20)))]);
    await this.write(75);
    if (this.stopped) return;
    const now = this.ctx.currentTime + 0.12;
    const shift = now - (this.queue[0]?.at ?? now);
    this.shift(shift);
    this.started = true;
    this.fader.ease(this.swell(), this.ctx.currentTime, fade / 4);
  }
  private place: Promise<unknown> = Promise.resolve();
  private startBed(fade: number) {
    const s = !this.stopped && !this.bedOn && this.bank.get({ kind: "bed", scene: this.id });
    if (!s) return;
    this.bedOn = true;
    const { ctx } = this;
    const src = ctx.createBufferSource(), g = ctx.createGain();
    src.buffer = s.buffer;
    src.loop = true;
    g.gain.value = BEDS[this.id].gain;
    src.connect(g).connect(this.ambience.sends.dry);
    src.start(ctx.currentTime, this.r() * s.buffer.duration);
    this.sources.push(src);
    this.ambience.ease(1, ctx.currentTime, fade / 2);
    this.specks = BEDS[this.id].specks.map(([, every], index) => ({ index, at: ctx.currentTime + between(this.r, 0.3, every) }));
  }
  private shift(by: number) {
    for (const q of this.queue) q.at += by;
    this.written += by;
  }
  stop(fade = 3) {
    if (this.stopped) return;
    this.stopped = true;
    const { currentTime } = this.ctx;
    this.fader.ease(0, currentTime, fade / 3);
    this.ambience.ease(0, currentTime, fade / 3);
    this.queue = [];
    for (const s of this.sources) s.stop(currentTime + fade * 1.8);
    for (const ch of this.channels.values()) ch.lfo?.stop(currentTime + fade * 1.8 + 4);
    setTimeout(() => { for (const g of [...this.fader.nodes, ...this.ambience.nodes]) g.disconnect(); }, fade * 1800 + 500);
  }

  /** Schedules everything up to `until`. Call often; being late only makes the music wait. */
  pump(until: number) {
    if (this.stopped) return;
    if (this.started) {
      const { currentTime } = this.ctx;
      const first = this.queue[0];
      if (first && first.at < currentTime - 0.03) this.shift(currentTime + 0.06 - first.at);
      while (this.written < until + 9) void this.write(10);
      let i = 0;
      while (i < this.queue.length && this.queue[i].at < until) this.voice(this.queue[i++]);
      this.queue.splice(0, i);
    }
    for (const s of this.specks) {
      if (s.at < this.ctx.currentTime) s.at = this.ctx.currentTime + between(this.r, 0.05, 0.6);
      while (s.at < until) {
        this.speck(s.index, s.at);
        s.at += -Math.log(1 - this.r() * 0.95) * BEDS[this.id].specks[s.index][1] + 0.1;
      }
    }
  }
  /** Offline only: makes sure that everything up to `seconds` is written and rendered. */
  async prepare(seconds: number) {
    await this.place;
    while (this.written < seconds + 9) await this.write(10);
  }

  private speck(index: number, at: number) {
    const [name, , gain, hall] = BEDS[this.id].specks[index];
    const s = this.bank.get({ kind: "speck", name, take: Math.floor(this.r() * speckTakes(name)), scene: this.id });
    if (!s) return;
    const { ctx } = this;
    const src = ctx.createBufferSource(), g = ctx.createGain(), wet = ctx.createGain(), pan = panner(ctx, between(this.r, -0.85, 0.85));
    src.buffer = s.buffer;
    src.playbackRate.value = name === "tolling" || name === "ping" ? 1 : between(this.r, 0.92, 1.09);
    // Quiet ones are far away: less direct sound, the same room.
    const near = between(this.r, 0.3, 1);
    g.gain.value = gain * near;
    wet.gain.value = gain * hall * Math.sqrt(near);
    src.connect(g).connect(pan).connect(this.ambience.sends.dry);
    src.connect(wet).connect(this.ambience.sends.hall);
    src.start(at);
  }

  private voice(q: Cue) {
    const ch = this.channels.get(q.part);
    if (!ch) return;
    const { ctx } = this, { part } = ch;
    if (q.part === "kick") this.sidechain(q);
    if (ch.level < 0.015) return;
    const task = this.noteTask(q), s = this.bank.get(task);
    if (!s) return;
    const ins = instrument(part.inst);
    const at = Math.max(q.at, ctx.currentTime + 0.002);
    const rate = ins.drum ? 2 ** (((q.vel * 97) % 1 - 0.5) * 0.05) : hz(q.midi) / s.root;
    const src = ctx.createBufferSource(), env = ctx.createGain();
    src.buffer = s.buffer;
    src.playbackRate.value = rate;
    let head: AudioNode = src;
    let twin: AudioBufferSourceNode | null = null;
    if (ins.ensemble) {
      twin = ctx.createBufferSource();
      twin.buffer = s.buffer;
      twin.loop = true;
      twin.playbackRate.value = rate * 1.0006;
      const both = ctx.createChannelMerger(2);
      src.connect(both, 0, 0);
      twin.connect(both, 0, 1);
      head = both;
    }
    if (part.cut) {
      const f = ctx.createBiquadFilter();
      f.type = "lowpass";
      f.Q.value = -1;
      // Louder is brighter, and high notes need a higher ceiling than low ones.
      f.frequency.value = Math.min(16000, part.cut * 2 ** ((q.vel - 0.7) * 2.4 + (q.midi - 66) / 40));
      head = head.connect(f);
    }
    head.connect(env).connect(ch.in);
    const peak = q.vel ** 1.4;
    const { gain } = env;
    if (s.loop) {
      const attack = Math.min(part.attack ?? 0.05, q.secs * 0.7), release = part.release ?? 0.3;
      const off = at + Math.max(q.secs, attack + 0.02);
      gain.setValueAtTime(0, at);
      gain.linearRampToValueAtTime(peak * 0.8, at + attack * 0.6);
      gain.linearRampToValueAtTime(peak, at + attack);
      if (part.vibrato && q.secs > 0.9) gain.linearRampToValueAtTime(peak * 0.8, off);
      else gain.setValueAtTime(peak, off);
      gain.setTargetAtTime(0, off, release / 3);
      const end = off + release * 2.4;
      src.loop = true;
      const offset = (((q.vel * 1000) % 1) * 0.5) * s.buffer.duration;
      src.start(at, offset);
      twin?.start(at, offset + s.buffer.duration * 0.41);
      src.stop(end);
      twin?.stop(end);
      if (ch.lfo && part.vibrato && q.secs > 0.35) {
        // Vibrato grows into the note, as a player's hand does.
        const depth = ctx.createGain();
        depth.gain.setValueAtTime(0, at);
        depth.gain.setValueAtTime(0, at + 0.16);
        depth.gain.linearRampToValueAtTime(part.vibrato * rate, at + 0.65);
        ch.lfo.connect(depth);
        depth.connect(src.playbackRate);
        if (twin) depth.connect(twin.playbackRate);
        src.onended = () => { depth.disconnect(); };
      }
      if (part.inst === "cello" || part.inst === "flute") {
        src.playbackRate.setValueAtTime(rate * 0.988, at);
        src.playbackRate.linearRampToValueAtTime(rate, at + 0.07);
      }
    } else {
      gain.setValueAtTime(peak, at);
      const ring = ins.drum ? 0 : Math.max(q.secs, 0.12);
      if (ring && part.release) {
        gain.setValueAtTime(peak, at + ring);
        gain.setTargetAtTime(0, at + ring, part.release / 2);
        src.start(at);
        src.stop(at + ring + part.release * 3.6);
      } else src.start(at);
    }
  }
  /** Pads and bass breathe with the drum, as far as the drum is there at all. */
  private sidechain(q: Cue) {
    const amount = this.channels.get(q.part)?.level ?? 0;
    if (amount < 0.05) return;
    for (const ch of this.channels.values()) {
      if (!ch.pump || !ch.part.pump) continue;
      const g = ch.pump.gain;
      g.setTargetAtTime(1 - ch.part.pump * amount * 0.8, q.at, 0.014);
      g.setTargetAtTime(1, q.at + 0.07, 0.13);
    }
  }
}
