# C demo

Run from the repository root with Rust, CMake 3.24+, and a C11 compiler.

```
cargo run --locked --release -p xtask -- demo-db
cargo build --locked --release -p fineprint-ffi -p fineprint-cli
cmake -S clients/c-demo -B target/c-demo -DCMAKE_BUILD_TYPE=Release
cmake --build target/c-demo --config Release
target/c-demo/fp-demo --seed 42
python clients/c-demo/check.py target/c-demo/fp-demo target/release/fineprint-cli
```

With Visual Studio, use `target/c-demo/Release/fp-demo.exe` and append
`.exe` to the Rust CLI path. For an offline build, set
`-DFETCHCONTENT_SOURCE_DIR_YYJSON=/path/to/yyjson-0.12.0`. The default
build downloads the hash-pinned release. Set `-DFP_LIB_DIR=...` to link
a different Rust build.

The default bots use the CLI's seeded demo strategy through the ABI.
`--random` switches to the independent C agent. It samples priority
actions and uses legal defaults for other decisions. Both policies print
the public events, result, and spectator state hash.

Use `--list` and `--format open-duel` to choose a local preset. No external
ban list is applied. Use `--db my.fpdb --decks my.json` for custom games.
The JSON pack follows target/demo/decks.json. Provide a formatId and a
decks array with one deck object in each entry.

Use `--human 1`, `--human 2`, or `--human all` to take seats. The host
displays the chooser's redacted JSON view and prompt. Enter accepts
defaultOnTimeout. Paste a JSON response from payload.actions to play it,
or enter `concede`. Multiple humans require a private terminal with ANSI
clear-screen and clear-scrollback support. Disable terminal logging, and
hand off the device only at the seat prompt.

Run with `--list` to see the registered modes. For a shared four-player table,
use `--format multiplayer --players 4 --human all` in an interactive terminal.
For mixed play try `--format leader --players 4 --human 1,3`. The packaged
Leader, Short Leader and Spell Leader decks include their command-zone selections.
A deck pack may provide `byFormat` entries keyed by format ID. The client
cycles through the matching array of named decks to fill the selected seats,
falling back to the top-level `decks` array when no override is present.
