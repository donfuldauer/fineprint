// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

/** One running effect: cues, spans and clean-up on the stage clock. */
export class Act {
  t = 0;
  dead = false;
  readonly done: Promise<void>;
  private resolve!: () => void;
  private resolved = false;
  private cues: { at: number; fn: () => void }[] = [];
  private spans: { a: number; b: number; fn: (k: number, dt: number, t: number) => void; over: boolean }[] = [];
  private last: (() => void)[] = [];

  /** Play may continue at `ready`. Afterglow runs until `end`. */
  constructor(private ready: number, private end = ready) {
    this.end = Math.max(ready, end);
    this.done = new Promise((r) => (this.resolve = r));
  }
  /** Runs once when the clock reaches `time`. */
  at(time: number, fn: () => void) {
    this.cues.push({ at: time, fn });
    return this;
  }
  /** Runs every step from a to b with 0..1 progress. The last call always has k = 1. */
  span(a: number, b: number, fn: (k: number, dt: number, t: number) => void) {
    this.spans.push({ a, b, fn, over: false });
    return this;
  }
  /** Runs when the act is over or cancelled. */
  finally(fn: () => void) {
    this.last.push(fn);
    return this;
  }
  step(dt: number) {
    if (this.dead) return;
    this.t += dt;
    const { t } = this;
    const due = this.cues.filter((c) => c.at <= t).sort((x, y) => x.at - y.at);
    if (due.length) this.cues = this.cues.filter((c) => c.at > t);
    for (const c of due) c.fn();
    for (const s of this.spans) {
      if (s.over || t < s.a) continue;
      const k = s.b > s.a ? Math.min(1, (t - s.a) / (s.b - s.a)) : 1;
      s.over = k >= 1;
      s.fn(k, dt, t);
    }
    if (t >= this.ready) this.settle();
    if (t >= this.end) this.stop();
  }
  private settle() {
    if (!this.resolved) {
      this.resolved = true;
      this.resolve();
    }
  }
  stop() {
    if (this.dead) return;
    this.dead = true;
    for (const fn of this.last) fn();
    this.settle();
  }
}
