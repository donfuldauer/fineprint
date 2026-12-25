# Fine Print

Fine Print is a deterministic card game engine written in Rust. Play a match in a
browser or terminal, embed the engine in your own client, or use it to test card
interactions. The included demo uses original synthetic cards and decks. You can
run it locally without an account or a downloaded card collection.

The engine manages turns, priority, spells, abilities, combat and hidden information.
It pauses whenever a player needs to decide. The host chooses who controls each seat,
presents the available choices and sends the answers back to the engine.

## Play in a terminal

Install Rust with [rustup](https://rustup.rs/). The repository pins its
[toolchain](rust-toolchain.toml). From the repository root, generate the demo
collection and play the first seat against a bot.

```sh
cargo xtask demo-db
cargo run --release -p fineprint-cli -- --seed 42 --human 1
```

Enter a listed number to choose an action. Press **Enter** for the displayed default.
Use `view` to see your seat's state, `explain-legality 0` to check the first option,
or `concede` to leave.

Try a four-player game with two humans, or let bots play a whole match and replay it.

```sh
cargo run --release -p fineprint-cli -- --list
cargo run --release -p fineprint-cli -- --format multiplayer --players 4 --human 1,3
cargo run --release -p fineprint-cli -- --seed 42 --save target/demo/game.fpreplay
cargo run --release -p fineprint-cli -- --load target/demo/game.fpreplay
```

Use a trusted interactive terminal for shared play. Pass the keyboard at each handoff
and disable logging. The [terminal guide](clients/cli/README.md) covers custom
decks, structured answers and replay files.

## Play in a browser

Use Node.js 24, npm and the Rust toolchain. Run these commands from the repository
root, then open the local URL printed by the preview server.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --locked --version 0.2.130
npm ci --ignore-scripts --prefix bindings/wasm-js
npm run build --prefix bindings/wasm-js
cargo xtask demo-db
cd clients/web
npm ci --ignore-scripts
npm run demo
npm run build
npm run preview
```

Choose a format, player count and controller for each seat. Try a duel, a
multiplayer free-for-all, paired teams or a leader format. Assign everyone to bots
for a spectator view. For shared play, hand over the device before the next player
selects **Show my hand**.

### Your first turn

Keep the default decks and seed 42. Choose **Start game**, then **Keep hand**.
With one human against bots, **Streamlined play** takes you to your first land play.

1. Click **Red Source** in your hand or drag it onto your battlefield.
2. Click **Heat Arc**, select **Player 2**, then choose **Confirm targets**.
   To change your mind, use **Cancel cast** before confirming. At payment,
   cancellation depends on the current request.
3. The table taps an available source when the engine offers a safe payment.
   For manual payment, turn off **Auto-tap on click** before clicking the spell.
   Choose sources and **Pay selected**, then **Auto-pay** when offered.
   Dragging a spell onto your battlefield always requests automatic payment.

**Hold priority** disables automatic passing for your seat. The first auto-pass
setting skips decisions with only a pass or basic mana taps. The second also
covers windows with only activated abilities, including nonmana abilities.

Hover over a card or focus it with **Tab** to inspect it. Arrows connect spells
and abilities to their visible targets. To block, drag a blocker onto an attacker
or tap the two in either order. Review the pairings, then press **Declare blockers**.
The [web guide](clients/web/README.md) covers keyboard controls, attachments,
combat pauses, custom collections and browser tests.

## Play the showcase client

[Lumen](clients/lumen/README.md) is a 3D reference client with painted cards, four
battlefields, animated companions, spell effects and synthesized music. It runs in
the browser and as a desktop app on Linux, Windows and macOS, with an original set
of synthetic cards.

## Embed the engine

| Host | Interface and examples |
| --- | --- |
| Rust | [`fineprint_core::api`](crates/fineprint-core/src/api/mod.rs) exports `RulesEngine` and the `IRulesEngine` trait. The [terminal client](clients/cli/src/main.rs) demonstrates the match loop. |
| C | [`fineprint.h`](include/fineprint.h) exposes opaque engine handles and owned result buffers. The [C client](clients/c-demo/README.md) shows how to link the native library. |
| .NET 10 | [FinePrint.Core](bindings/dotnet/README.md) wraps the native engine. See the [console client](clients/dotnet-demo/README.md) for local package setup. |
| Browser or Node.js | [`@fineprint/wasm`](bindings/wasm-js/README.md) provides a WebAssembly engine and [TypeScript types](bindings/wasm-js/src/index.ts). |

After the browser build, save this example as `clients/web/example.mts` and
run `node example.mts` from that directory with Node.js 24. It uses the demo
collection, answers the first request with its default and prints public counts.

```ts
import { readFileSync } from "node:fs";
import init, { RulesEngine, type Deck, type PlayerAction } from "@fineprint/wasm";

await init();
const engine = new RulesEngine();
try {
  const db = readFileSync("public/demo/demo.fpdb");
  const report = engine.registerCardDatabase(db);
  if (report.rejected.length) throw new Error("Database rejected");

  const pack: { formatId: string; decks: { deck: Deck }[] } =
    JSON.parse(readFileSync("public/demo/decks.json", "utf8"));
  const format = engine.getFormats().find(f => f.formatId === pack.formatId);
  if (!format) throw new Error("Unknown format");
  format.banlistRef = null; // The local demo uses no external ban list.
  const decks = pack.decks.map(entry => entry.deck);
  const session = engine.createMatch({ format, decks }, 42n);
  const choice = engine.getPendingChoice(session);
  if (choice) {
    const action: PlayerAction = {
      requestId: choice.requestId,
      response: choice.defaultOnTimeout,
    };
    engine.submitAction(session, choice.chooser, action);
  }
  const view = engine.getPlayerView(session, "SPECTATOR");
  for (const player of view.players) {
    console.log(player.playerId, player.life, player.handCount);
  }
} finally {
  engine.free();
}
```

For an interactive host, give the pending choice only to its chooser. Submit the
chosen response with the same request ID. Each accepted answer advances play to
the next choice or game over. The host can check a proposed answer with
`explainLegality` before committing it. Use `bigint` for 64-bit seeds and IDs
outside JavaScript's safe integer range.

**Keep the engine on a trusted host.** Send each participant only their own
`getPlayerView` and projected `getDomainEvents`. Collect those events before the
next action. Use `"SPECTATOR"` for public displays. Full step results, saves and
replays can reveal private information. Local handoff screens protect the display,
but anyone with developer access to the device can inspect its memory.

### Reproduce a match

- **Seed** the same engine revision, configuration and definitions to reproduce
  the opening deal. Later decisions also affect the result.
- **Save** a session with `serializeState` and restore it with `deserializeState`.
  A separate bot's decision stream is outside the snapshot.
- **Replay** accepted answers with `exportReplayLog` and `loadReplayLog`.
  Check for drift against the recorded checkpoints.
- **Fork** a session with `forkMatch` to explore a different decision without
  advancing the original match.

## Supply a collection

The [card DSL](crates/fineprint-dsl) describes costs, abilities and effects as
data. The [ingestion tool](crates/fineprint-ingest) imports and compiles local
data into a `.fpdb` database. Use sources you have permission to use. Keep
third-party datasets, overrides and generated databases out of version control.

The [development guide](docs/DEVELOPMENT.md) explains the import pipeline and
coverage reports. Pair your compiled database with a deck manifest shaped like
`target/demo/decks.json`. The terminal accepts `--db` and `--decks`. In the browser,
choose **Import a collection** and select an unsigned database and matching JSON.

Rules coverage and card support are separate. The engine implements a subset of
card interactions. Check `getEngineInfo()` and `getCardSupportReport()` for your
build and collection. `AUTO_PARSED` records successful parsing and smoke tests.
`VERIFIED` requires passing behavioral evidence. Review `PARTIAL` and
`UNSUPPORTED` entries before building decks. Local presets omit external ban lists.

## Test and contribute

From the repository root, run the workspace tests and the
[scenario suite](tests/scenarios). Each `.pzl` file describes a setup, actions
and expected results. Pass a single file or directory for a focused run.

```sh
cargo test --workspace --locked
cargo xtask pzl tests/scenarios
cargo xtask guard all
```

The [shared replay corpus](tests/golden/README.md) checks determinism across
bindings. The [web verification steps](clients/web/README.md#verification)
compare seeded matches with native results in Chromium, Firefox and WebKit.

Engine crates live under [crates](crates), language packages under
[bindings](bindings), playable examples under [clients](clients) and developer
commands under [xtask](xtask). See the [requirements](docs/SRS.md),
[contribution workflow](docs/PROCESS.md) and [agent instructions](AGENTS.md).
Use [synthetic fixtures](tests/fixtures/cards) for contributions.

## License

Fine Print is licensed under the [Mozilla Public License 2.0](LICENSE).
You may embed it in applications under other licenses. When distributing modified
Fine Print files, retain the original notices and make the covered source
available under MPL-2.0.
