# Fine Print console demo

Install the .NET 10 SDK. Build the local NuGet package as described in
[the binding guide](../../bindings/dotnet/README.md). Run these commands at the repository root.

```sh
cargo xtask demo-db
dotnet restore clients/dotnet-demo --source bindings/dotnet/packages
dotnet run --project clients/dotnet-demo --no-restore -- --seed 42
dotnet run --project clients/dotnet-demo --no-restore -- --human 2
```

The default match plays both seats automatically and prints the public event stream followed by the outcome, decision count, seed and final spectator hash. Every automated decision uses the shared demo bot and the original match seed. CI compares the result to the browser client’s native Rust reference and checks private decisions in both seats of all five two-player presets.

Use `--list` for presets. Supply `--format ID`, `--db FILE.fpdb` and `--decks FILE.json` for a local collection. The deck file uses the generated manifest shape with a formatId and one entry containing a deck per seat. The local demo clears the external ban list reference. It does not validate tournament eligibility.

Choose human seats using one-based numbers such as `--human 1,3` or `--human all`. Each human receives only their player view and request. On a shared terminal, pass control at the prompt and avoid session recording and scrollback. This local console relies on trusted participants. Enter a listed number for an offered action or use Enter for the displayed default. For structured decisions supply the response alone, for example `{"selectModes":{"modes":[0]}}` or `{"selectTargets":{"targets":[[{"player":2}]]}}`. The [portable schema](../../bindings/wasm-js/src/index.ts) lists response variants. Use `view` to inspect the seat projection, `bot` for one automated decision, or `concede` to leave the game.

Run with `--list` to see the registered modes. For a shared four-player table,
use `--format multiplayer --players 4 --human all` in an interactive terminal.
For mixed play try `--format leader --players 4 --human 1,3`. The packaged
Leader, Short Leader and Spell Leader decks include their command-zone selections.
A deck pack may provide `byFormat` entries keyed by format ID. The client
cycles through the matching array of named decks to fill the selected seats,
falling back to the top-level `decks` array when no override is present.
