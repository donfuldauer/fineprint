# FinePrint.Core

The .NET 10 binding uses the native Fine Print engine and preserves unsigned 64-bit identifiers and seeds. Each instance owns its sessions. Calls on that instance are serialized. Dispose it when the match host shuts down.

```csharp
using FinePrint;

using IRulesEngine engine = new RulesEngine();
Console.WriteLine(engine.GetEngineInfo().RulesBaseline);
```

Use `RegisterCardDatabase` with bytes from a compiled database. Choose a format from `GetFormats`, supply the matching ban list where required, and validate each deck before `CreateMatch`. Pass only the corresponding `GetPlayerView` to a player. Omniscient snapshots, serialized state, logs and the engine instance belong to the trusted host. Give the pending choice only to its chooser. For responses use `choice.Answer(response)` with the exact discriminated response object in the portable binding schema. A failed call throws `EngineException` with the numeric ABI code and a UTF-8 message.

Use `DemoBotStep(session, matchSeed)` for the same seeded decisions as the demo clients. Pass the original match seed unchanged on each call. Use `BotStep` to choose random legal actions. Switching policies resets the bot stream.

`ProposeShortcut`, `ExecuteSandboxCommand` and `ForkMatch` take JSON objects using the shared wire schema. Check `canProposeShortcut` before proposing a sequence. To pass priority until the end of the turn, propose only passes and add `"until": "END_OF_TURN"`: play stops when the turn ends, however many passes are left. The responder receives a new request, which can be answered with `choice.Answer("accept")`. A sandbox command includes both `command` and `runSbaAndTriggersAfter`. For a closed-list determinized fork supply the opponent deck estimate in `unknownCardPrior.lists`, keyed by player ID. Determinized snapshots can only be restored in the engine that created them.

## Build and test

Run `cargo build --locked --release -p fineprint-ffi` at the repository root. Stage the native library in the directory matching the installed SDK.

| Directory under bindings/dotnet/native | Library |
|---|---|
| linux-x64 | libfineprint_ffi.so |
| win-x64 | fineprint_ffi.dll |
| osx-arm64 | libfineprint_ffi.dylib |

From this directory run

```sh
dotnet test FinePrint.Tests -c Release --collect "XPlat Code Coverage" --results-directory ../../target/dotnet-coverage
python ../../scripts/dotnet_coverage.py ../../target/dotnet-coverage FinePrint.Core 75
dotnet pack FinePrint.Core -c Release -o packages
```

The script requires 75% line coverage. Empty the results directory before another run, because it accepts only one report.

The release package requires all three libraries. For local testing with a single architecture use `-p:LocalNativeOnly=true` on a clean staging directory. CI installs the package into a fresh console project and calls the engine on every target.
