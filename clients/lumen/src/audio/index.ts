// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { MusicId, SfxName, Sound, Volumes } from "../contracts";
import { Bank } from "./bank";
import { Mixer } from "./mixer";
import { opening, Player } from "./player";
import { RECIPES } from "./sfx";

const NAMES = Object.keys(RECIPES) as SfxName[];
/** Effects that must be ready first. */
const EARLY = /^(ui|card)\./;

/** Asks the bank for every effect of a scene, in the order in which a match needs them. */
function stock(bank: Bank, scene: MusicId) {
  for (const name of NAMES) {
    const { takes, tonal } = RECIPES[name];
    const base = EARLY.test(name) ? 70 : /^(signature|victory|defeat|draw|sweep)/.test(name) ? 26 : 34;
    for (let take = 0; take < takes; take++) void bank.want({ kind: "sfx", name, take, scene: tonal ? scene : "menu" }, take ? base - 14 - take : base);
  }
}

type Context = AudioContext & { state: AudioContextState | "interrupted" };

class LumenSound implements Sound {
  private ctx: Context | null = null;
  private mixer: Mixer | null = null;
  private player: Player | null = null;
  private readonly fading = new Map<Player, number>();
  private readonly waiting = new Set<Player>();
  private readonly bank = new Bank(true);
  private current: MusicId | null = null;
  private level = 0.2;
  private mix: Volumes = { master: 0.9, music: 0.8, effects: 0.9, ambience: 0.7 };
  private paused = false;
  private plays = 0;
  private timer = 0;

  constructor() {
    // Interface sounds are synthesised right away, so the first click already answers.
    for (const name of NAMES) if (name.startsWith("ui.")) void this.bank.want({ kind: "sfx", name, take: 0, scene: "menu" }, 80);
    for (const name of ["room", "hall"] as const) void this.bank.want({ kind: "space", name }, 60);
  }

  async unlock(): Promise<void> {
    if (!this.ctx) {
      const Ctor = globalThis.AudioContext ?? (globalThis as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
      if (!Ctor) return;
      try {
        this.ctx = new Ctor({ latencyHint: "interactive" }) as Context;
        this.mixer = new Mixer(this.ctx, this.bank);
      } catch {
        this.ctx = null;
        return;
      }
      this.mixer.volumes(this.mix, 0.001);
      void this.mixer.furnish();
      stock(this.bank, this.current ?? "menu");
      this.timer = setInterval(() => this.tick(), 120) as unknown as number;
      if (this.current) this.enter(this.current);
    }
    if (this.paused) void this.ctx.suspend().catch(() => {});
    await this.resume();
  }
  private async resume() {
    const { ctx } = this;
    if (!ctx || this.paused || ctx.state === "running" || ctx.state === "closed") return;
    // Outside a gesture some browsers leave this promise pending for ever.
    await Promise.race([ctx.resume().catch(() => {}), new Promise((r) => setTimeout(r, 400))]);
  }
  private get live() { return this.ctx?.state === "running" && !this.paused; }

  scene(id: MusicId | null) {
    if (id === this.current) return;
    this.current = id;
    if (!this.ctx) {
      if (id) for (const task of opening(id)) void this.bank.want(task, 50);
      return;
    }
    if (id) {
      this.enter(id);
      stock(this.bank, id);
    } else {
      this.leave(this.player);
      this.player = null;
    }
  }
  /** The old scene plays on until the new one has its first page ready, then they cross. */
  private enter(id: MusicId) {
    const old = this.player;
    const next = this.player = new Player(this.ctx!, this.mixer!, this.bank, id, this.plays++, this.level);
    if (old) this.waiting.add(old);
    const go = () => { if (old && this.waiting.delete(old)) this.leave(old); };
    void next.start().then(go);
    setTimeout(go, 5000);
  }
  private leave(player: Player | null) {
    if (!player) return;
    player.stop();
    this.fading.set(player, this.ctx!.currentTime + 7);
  }
  intensity(value: number) {
    const x = Number.isFinite(value) ? Math.min(1, Math.max(0, value)) : 0;
    if (Math.abs(x - this.level) < 0.005) return;
    this.level = x;
    this.player?.setIntensity(x);
  }
  sfx(name: SfxName, options: { pan?: number; gain?: number; pitch?: number; delay?: number } = {}) {
    if (!this.live || !this.mixer || !RECIPES[name]) return;
    const scene = this.current ?? "menu";
    const { ctx, mixer } = this, due = ctx!.currentTime + Math.max(0, options.delay ?? 0) + 0.004;
    if (mixer.play(name, scene, due, options)) return;
    // Not synthesised yet: jump the queue, and play it if it can still be on time.
    void this.bank.want({ kind: "sfx", name, take: 0, scene: RECIPES[name].tonal ? scene : "menu" }, 100).then(() => {
      if (this.live && ctx!.currentTime < due + 0.12) mixer.play(name, scene, Math.max(due, ctx!.currentTime + 0.002), options);
    });
  }
  volumes(v: Volumes) {
    this.mix = { ...v };
    this.mixer?.volumes(v);
  }
  pause(paused: boolean) {
    if (paused === this.paused) return;
    this.paused = paused;
    const { ctx, mixer } = this;
    if (!ctx || !mixer) return;
    if (paused) {
      // A blink of a fade, then the clock stops and nothing uses the processor.
      mixer.master.gain.setTargetAtTime(0, ctx.currentTime, 0.02);
      setTimeout(() => { if (this.paused) void ctx.suspend().catch(() => {}); }, 110);
    } else {
      void this.resume().then(() => { if (!this.paused) mixer.volumes(this.mix, 0.08); });
    }
  }

  private tick() {
    const { ctx } = this;
    if (!ctx || !this.live) return;
    // Hidden pages get one timer call a second at best, so look further ahead there.
    const until = ctx.currentTime + (typeof document !== "undefined" && document.hidden ? 3.2 : 1.3);
    this.player?.pump(until);
    for (const p of this.waiting) p.pump(until);
    for (const [p, gone] of this.fading) {
      if (ctx.currentTime < gone) continue;
      this.fading.delete(p);
      this.tidy();
    }
  }
  /** Only the current scene stays in memory. */
  private tidy() {
    const keep = this.current ?? "menu";
    const players = [this.player, ...this.fading.keys(), ...this.waiting];
    this.bank.prune((k) => {
      if (k.startsWith("space/") || k.endsWith("/" + keep)) return true;
      if (k.startsWith("note/")) return players.some((p) => p?.used.has(k));
      // Effects without pitch are shared by all scenes.
      return k.startsWith("sfx/") && !RECIPES[k.split("/")[1] as SfxName].tonal;
    });
  }
}

/** The whole soundscape of Lumen: music, places and effects, all synthesised. */
export function createSound(): Sound {
  return new LumenSound();
}
