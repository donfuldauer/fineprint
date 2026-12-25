// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import init from "@fineprint/wasm";
import { MatchHost } from "./host";
import type { Call, Frame, Reply } from "./protocol";

const ready = init();
const host = new MatchHost();
let ahead: { frame: Frame } | { error: string } | null = null;
let queue = Promise.resolve();

// While the page animates one moment the worker already plays the next, unless a
// person has to answer. The page still receives every moment in order.
function lookahead(frame: Frame) {
  if (frame.mode !== "auto") return;
  setTimeout(() => {
    if (ahead) return;
    try {
      ahead = { frame: host.next() };
    } catch (e) {
      ahead = { error: String(e instanceof Error ? e.message : e) };
    }
  });
}
async function handle({ id, method, args }: Call) {
  await ready;
  let reply: Reply;
  try {
    let value: unknown;
    if (method === "next" && ahead) {
      const held = ahead;
      ahead = null;
      if ("error" in held) throw new Error(held.error);
      value = held.frame;
    } else {
      // Only a concession or a new match may overtake a moment that is already computed.
      if (method === "create" || method === "load" || method === "concede") ahead = null;
      value = (host[method] as (...a: unknown[]) => unknown)(...args);
    }
    reply = { id, value };
    postMessage(reply);
    if (value && typeof value === "object" && "mode" in value) lookahead(value as Frame);
    return;
  } catch (e) {
    reply = { id, error: String(e instanceof Error ? e.message : e) };
  }
  postMessage(reply);
}
self.onmessage = ({ data }: MessageEvent<Call>) => {
  queue = queue.then(() => handle(data));
};
