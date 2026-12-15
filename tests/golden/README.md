# Shared replay corpus

REQ-CORE-006, REQ-NFR-003 and REQ-TEST-001 use one Linux Rust recording per CI run.
Run from the repository root in a fresh output directory.

```sh
cargo xtask golden corpus --out target/golden
cargo xtask golden check --cards target/golden/cards target/golden
```

Two RandomLegal games include a maximum-width seed. The two regression scripts
exercise timeout followed by concession and timeout until deck exhaustion.
Each log records the starting state hash and every subsequent checkpoint.
Rust checks each log ten times. C, .NET, Node, Chromium, Firefox and WebKit load
the same files through public APIs. Loading checks every checkpoint. Each
caller also verifies the final hash, action count, successful registration,
session and absence of drift.

The CI workflow builds the C caller with CMake and the .NET caller with
.NET 10. Run `python tests/golden/check.py target/golden <C executable> <Golden.dll>`
with the native library beside the assembly. For Node and all browsers copy
`check.mjs` into the built `bindings/wasm-js` package directory and run
`node check.mjs ../../target/golden` there with Playwright browsers installed.

The golden job requires successful replay jobs and matching manifests for
all three native platforms and WASM. The corpus tests determinism within
a revision. Expected hashes are regenerated when the engine changes.

## Full games by format

Generate this second corpus in a separate directory named `matrix`. The two
corpora have separate definition hashes, so check each with its own cards.

```sh
cargo run --release --locked -p xtask -- golden matrix --out target/matrix
cargo run --release --locked -p xtask -- golden check --cards target/matrix/cards target/matrix
```

The matrix uses every registered client preset, full deck sizes, starting life,
command cards, sideboards and team setup. To keep ten replays tractable, vanilla
creatures in this synthetic library are resealed with power 50. The demo packs
and original four replay fixtures remain unchanged. The chooser's public
decision request drives each answer. Every seat must act before the match
finishes. Four additional multiplayer runs remove different seats, restore the
resulting checkpoint and require responses by all survivors. The matrix checks
terminal reasons, winners and losers through C, .NET, Node and all browsers.
Run both binding drivers again with the matrix directory as their corpus path.
