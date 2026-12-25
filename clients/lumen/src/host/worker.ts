// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import init from "@fineprint/wasm";
import { Ahead } from "./ahead";
import { MatchHost } from "./host";
import type { Call, Reply } from "./protocol";

const ahead = new Ahead(new MatchHost(), (reply: Reply) => postMessage(reply), (task) => {
  const timer = setTimeout(task);
  return () => clearTimeout(timer);
});
let queue: Promise<unknown> = init();
self.onmessage = ({ data }: MessageEvent<Call>) => {
  queue = queue.then(() => ahead.handle(data));
};
