// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
const paths = new Map([
  ["/tests/exercise.mjs", "text/javascript"],
  ["/dist/index.js", "text/javascript"],
  ["/dist/fineprint.js", "text/javascript"],
  ["/dist/fineprint.wasm", "application/wasm"],
]);
createServer(async (request, reply) => {
  const path = request.url;
  if (path === "/")
    return reply
      .writeHead(200, { "Content-Type": "text/html" })
      .end("<!doctype html><title>WASM tests</title>");
  if (!paths.has(path)) return reply.writeHead(404).end();
  try {
    const contents = await readFile("." + path);
    reply.writeHead(200, { "Content-Type": paths.get(path) }).end(contents);
  } catch {
    reply.writeHead(500).end();
  }
}).listen(38713, "127.0.0.1");
