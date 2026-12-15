# Fine Print terminal

Run from the repository root. The local presets have no external tournament ban list.

```
cargo xtask demo-db
cargo run --release -p fineprint-cli -- --list
cargo run --release -p fineprint-cli -- --seed 42 --save game.replay
cargo run --release -p fineprint-cli -- --load game.replay
cargo run --release -p fineprint-cli -- --format open-duel --human 2
cargo run --release -p fineprint-cli -- --human all
```

Pass `--db path/to/cards.fpdb --decks path/to/decks.json` for a custom database and deck pack.
The pack has a `formatId` and a `decks` array. Each entry's `deck` is a Rust DeckSubmission
as in `target/demo/decks.json`. The order determines seat numbers starting at 1.

Bots share a DemoBot decision stream seeded from the bitwise complement of the match seed.
Use `--human 1,2` to select human seats. Multiple humans need an interactive terminal supporting
ANSI scrollback clearing and trusted local players. Pass the keyboard before acknowledging each
handoff. Keep replay files private. They contain hidden information for all seats.
The host writes the replay when play finishes. Loading verifies recorded checkpoints and prints
the result. A partial recording resumes from the last checkpoint with a fresh bot stream.

The terminal shows the board, stack, your hand, the request and its constraints. Press Enter for
option zero, choose another displayed number, or enter a ChoiceResponse JSON value matching
the request. Examples include `"passPriority"`, `"yes"` and `{"keepHand":{"bottom":[]}}`.
Use the displayed default as a template when submitting more complex answers.
Try `view` for the full redacted state, `inspect OBJ_121` for a visible object,
`explain-legality 0` or `explain-legality "passPriority"` to check without committing,
and `concede` to leave. Events always use the spectator projection.

Run with `--list` to see the registered modes. For a shared four-player table,
use `--format multiplayer --players 4 --human all` in an interactive terminal.
For mixed play try `--format leader --players 4 --human 1,3`. The packaged
Leader, Short Leader and Spell Leader decks include their command-zone selections.
A deck pack may provide `byFormat` entries keyed by format ID. The client
cycles through the matching array of named decks to fill the selected seats,
falling back to the top-level `decks` array when no override is present.
