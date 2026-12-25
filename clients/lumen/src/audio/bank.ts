// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { SR } from "./dsp";
import { render, taskKey, type Rendered, type Task } from "./render";

interface Job { task: Task; key: string; rank: number; done: Promise<void>; resolve(): void }
export interface Sound { buffer: AudioBuffer; root: number; loop: boolean }

/**
 * Every sample Lumen plays, synthesised on demand and kept until the scene that needs it is
 * gone. Works in a worker; if the browser refuses one, on the main thread in small slices.
 */
export class Bank {
  private readonly ready = new Map<string, Rendered & { buffer?: AudioBuffer }>();
  private readonly jobs = new Map<string, Job>();
  private worker: Worker | null = null;
  private busy: Job | null = null;
  private serial = 0;
  private closed = false;

  constructor(threaded: boolean) {
    if (!threaded || typeof Worker === "undefined") return;
    try {
      const worker = new Worker(new URL("./worker.ts", import.meta.url), { type: "module", name: "lumen-sound" });
      worker.onmessage = (e: MessageEvent<{ id: number; out: Rendered }>) => { if (e.data.id === this.serial && this.busy) this.finish(this.busy, e.data.out); };
      // No module workers, a strict policy, or a crash: carry on without it.
      worker.onerror = (e) => {
        e.preventDefault();
        worker.terminate();
        this.worker = null;
        const job = this.busy;
        this.busy = null;
        if (job) this.jobs.set(job.key, job);
        this.next();
      };
      this.worker = worker;
    } catch {
      this.worker = null;
    }
  }

  /** Asks for a sample. Higher ranks are made first; asking again can raise the rank. */
  want(task: Task, rank = 0): Promise<void> {
    const key = taskKey(task);
    if (this.ready.has(key) || this.closed) return Promise.resolve();
    if (this.busy?.key === key) return this.busy.done;
    let job = this.jobs.get(key);
    if (job) job.rank = Math.max(job.rank, rank);
    else {
      let resolve = () => {};
      const done = new Promise<void>((r) => { resolve = r; });
      job = { task, key, rank, done, resolve };
      this.jobs.set(key, job);
      this.next();
    }
    return job.done;
  }
  get(task: Task): Sound | null {
    const e = this.ready.get(taskKey(task));
    if (!e) return null;
    if (!e.buffer) {
      e.buffer = new AudioBuffer({ length: e.channels[0].length, numberOfChannels: e.channels.length, sampleRate: SR });
      e.channels.forEach((c, i) => e.buffer!.copyToChannel(c as Float32Array<ArrayBuffer>, i));
      e.channels = [];
    }
    return e as Sound;
  }
  /** Forgets samples and pending work that `keep` does not claim. */
  prune(keep: (key: string) => boolean) {
    for (const k of this.ready.keys()) if (!keep(k)) this.ready.delete(k);
    for (const [k, job] of this.jobs) if (!keep(k)) { this.jobs.delete(k); job.resolve(); }
  }
  dispose() {
    this.closed = true;
    this.worker?.terminate();
    this.prune(() => false);
  }

  private next() {
    if (this.busy || !this.jobs.size) return;
    let best: Job | null = null;
    for (const j of this.jobs.values()) if (!best || j.rank > best.rank) best = j;
    if (!best) return;
    const job = best;
    this.jobs.delete(job.key);
    this.busy = job;
    if (this.worker) this.worker.postMessage({ id: ++this.serial, task: job.task });
    else setTimeout(() => {
      if (this.busy !== job) return;
      let out: Rendered | null = null;
      try { out = render(job.task); } catch (error) { console.warn("Lumen sound: cannot make " + job.key, error); }
      this.finish(job, out);
    }, 4);
  }
  private finish(job: Job, out: Rendered | null) {
    this.busy = null;
    if (out && !this.closed) this.ready.set(job.key, out);
    job.resolve();
    this.next();
  }
}
