// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Call, HostApi, Reply } from "./protocol";

type Remote = { [K in keyof HostApi]: (...args: Parameters<HostApi[K]>) => Promise<ReturnType<HostApi[K]>> };

/** Promise wrapper around the engine worker. A crash rejects every open call. */
export function connect(): Remote & { close(): void } {
  const worker = new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
  const open = new Map<number, { resolve(v: unknown): void; reject(e: Error): void }>();
  let last = 0;
  worker.onmessage = ({ data }: MessageEvent<Reply>) => {
    const call = open.get(data.id);
    open.delete(data.id);
    if ("error" in data) call?.reject(new Error(data.error));
    else call?.resolve(data.value);
  };
  worker.onerror = (e) => {
    const error = new Error(e.message || "The rules engine stopped.");
    for (const call of open.values()) call.reject(error);
    open.clear();
  };
  const call = (method: keyof HostApi, args: unknown[]) =>
    new Promise((resolve, reject) => {
      open.set(++last, { resolve, reject });
      worker.postMessage({ id: last, method, args } as Call);
    });
  const methods: (keyof HostApi)[] = [
    "load", "valid", "checkDeck", "create", "next", "answer", "cancel", "reveal", "concede", "legal", "preferences", "replay",
  ];
  const remote = Object.fromEntries(methods.map((m) => [m, (...args: unknown[]) => call(m, args)]));
  return Object.assign(remote as unknown as Remote, { close: () => worker.terminate() });
}
export type Host = ReturnType<typeof connect>;
