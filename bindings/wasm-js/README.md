# @fineprint/wasm

Use the same in-process rules engine from an ES module in Node.js or a browser. A host
owns the engine and all sessions. Only send a seat the result of its own `getPlayerView`, `getDomainEvents`
and pending choices for that seat. The complete pending choice, step result, replay,
session and omniscient state may contain private information. The acting seat can
receive the step’s `domainEvents`. For other seats and spectators, call
`getDomainEvents(session, viewer)` before submitting the next action.

```ts
import init, { RulesEngine } from "@fineprint/wasm";

await init();
const engine = new RulesEngine();
try {
  console.log(engine.getEngineInfo());
  const formats = engine.getFormats();
  console.log(formats.map(f => f.formatId));
} finally {
  engine.free();
}
```

For a custom asset path call `await init(url)`, or pass the bytes directly. The package
exports `@fineprint/wasm/fineprint.wasm`. Register a client-built unsigned database with
`registerCardDatabase(bytes)` or load sealed synthetic definitions with
`registerCardDefinitions(cards)`. Submit overrides and behavioral evidence before creating a match.
`getCardCatalog()` tells for each printed card whether it is legal in each format of its database and
whether the engine reads all of its lines.
Pass a complete format, a list of decks and an optional starting player to `createMatch`.
A large database can be imported in parts, so that a page stays responsive and shows progress:
`beginCardDatabase(bytes, { receipt })`, then `continueCardDatabase(budget)` until the step is
`DONE`. Keep the bytes and the returned receipt in the browser's own storage: with both, the next
import of the same file is much shorter. Never use a receipt that came with a file.
To bring a kept database up to date, call `updateCardDatabase(update)` right after
`beginCardDatabase` and store what `pendingCardDatabase()` returns in place of the old bytes. Its
result counts the changed cards in `update`. The `DONE` step lists in `setAside` the cards that
this engine can't use as they are in the file.
Use `bigint` for seeds and ids outside JavaScript's safe integer range. The library refuses
unsafe numeric inputs. Binary files use `Uint8Array`.

`getPendingChoice(session)` returns a discriminated union covering all 20 choices. Send
`{ requestId, response }` to `submitAction` with the chooser. The answer encoding matches
the replay protocol, including its snake_case fields inside camelCase variant names.
`botStep(session, seed)` advances a seeded legal player by one decision. Use a stable seed
to continue the stream. Each engine instance owns independent bot state. A saved game
does not include the client bot's stream. Replay files contain the actual accepted answers.

The currently integrated host supports exact forks. Requests for determinized forks,
shortcut proposals and sandbox commands return the host's unsupported-operation error
until their engine adapters are connected.

## Build and test

From the package directory with the repository Rust toolchain and a current Node.js release:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
npm ci --ignore-scripts
npm run build
npm run golden
npm test
npx playwright install --with-deps chromium firefox webkit
npm run test:browser
npm pack --dry-run
```

`npm run golden` records a synthetic native game using the maximum 64-bit seed.
Every JavaScript runtime checks replay drift and all checkpoints, restores a session,
plays both seats, verifies spectator redaction and replays the completed game.
Generated fixtures remain under `target/`. Only `dist/` and package metadata ship.
