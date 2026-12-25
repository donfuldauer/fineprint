// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { render, type Task } from "./render";

/** Synthesis happens here so that filling the sound bank never costs a frame. */
const port = self as unknown as { onmessage: (e: MessageEvent) => void; postMessage(data: unknown, transfer: Transferable[]): void };
port.onmessage = (e) => {
  const { id, task } = e.data as { id: number; task: Task };
  const out = render(task);
  port.postMessage({ id, out }, out.channels.map((c) => c.buffer as ArrayBuffer));
};
