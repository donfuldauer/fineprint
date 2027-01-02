// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Call, HostApi, Reply } from "./protocol";

type Remote = { [K in keyof HostApi]: (...args: Parameters<HostApi[K]>) => Promise<ReturnType<HostApi[K]>> };

/** Promise wrapper around the engine worker. A crash and close() reject every open call and every later one. */
export function connect(): Remote & { close(): void; readonly dead: boolean } {
  const worker = new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
  const open = new Map<number, { resolve(v: unknown): void; reject(e: Error): void }>();
  let last = 0, stopped: Error | null = null;
  worker.onmessage = ({ data }: MessageEvent<Reply>) => {
    const call = open.get(data.id);
    open.delete(data.id);
    if ("error" in data) call?.reject(new Error(data.error));
    else call?.resolve(data.value);
  };
  const stop = (why: string) => {
    stopped ??= new Error(why);
    for (const call of open.values()) call.reject(stopped);
    open.clear();
  };
  worker.onerror = (e) => stop(e.message || "The rules engine stopped.");
  const call = (method: keyof HostApi, args: unknown[]) =>
    new Promise((resolve, reject) => {
      // Nobody would answer any more.
      if (stopped) return reject(stopped);
      open.set(++last, { resolve, reject });
      worker.postMessage({ id: last, method, args } as Call);
    });
  const methods: (keyof HostApi)[] = [
    "begin", "work", "load", "gaps", "kinds", "catalog", "valid", "checkDeck", "create", "next", "answer", "cancel", "passTurn", "reveal", "concede", "legal", "preferences", "replay",
  ];
  const remote = Object.fromEntries(methods.map((m) => [m, (...args: unknown[]) => call(m, args)]));
  const link = { close: () => { worker.terminate(); stop("The rules engine was closed."); }, get dead() { return stopped !== null; } };
  // Copies the methods onto the link, because a copied getter would keep its first value.
  return Object.assign(link, remote as unknown as Remote);
}
export type Host = ReturnType<typeof connect>;
