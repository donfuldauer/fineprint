// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Call, Frame, HostApi, Reply } from "./protocol";

const text = (e: unknown) => String(e instanceof Error ? e.message : e);

/** These calls change nothing in the match. */
const QUIET = new Set<keyof HostApi>(["legal", "preferences", "checkDeck", "gaps", "kinds", "catalog", "valid", "replay"]);

/**
 * Answers the page's calls. While the page animates one moment, the next one is already played,
 * unless a person has to answer. The page still receives every moment once and in order.
 */
export class Ahead {
  private held: { frame: Frame } | { error: string } | null = null;
  private stop: (() => void) | null = null;

  /** `later` runs a task when no call is waiting and returns a function that takes it back. */
  constructor(private readonly host: HostApi, private readonly post: (reply: Reply) => void, private readonly later: (task: () => void) => () => void) {}

  handle({ id, method, args }: Call) {
    let value: unknown;
    try {
      value = this.run(method, args);
    } catch (e) {
      return this.post({ id, error: text(e) });
    }
    this.post({ id, value });
    if (value && typeof value === "object" && "mode" in value && value.mode === "auto") this.stop = this.later(() => this.play());
  }
  private run(method: keyof HostApi, args: unknown[]): unknown {
    if (!QUIET.has(method)) {
      // This call moves the match itself. A moment planned before it would repeat an old one.
      this.stop?.();
      this.stop = null;
      const { held } = this;
      this.held = null;
      if (method === "next" && held) {
        if ("error" in held) throw new Error(held.error);
        return held.frame;
      }
    }
    return (this.host[method] as (...a: unknown[]) => unknown)(...args);
  }
  private play() {
    this.stop = null;
    try {
      this.held = { frame: this.host.next() };
    } catch (e) {
      this.held = { error: text(e) };
    }
  }
}
