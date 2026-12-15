# Synthetic client decks

Run `cargo xtask demo-db` from the workspace root. It builds the database from
the shared test-card library, runs the generated smoke scenarios, loads the
result through the public engine, and creates a match to validate both decks.

* `target/demo/demo.fpdb` contains only the sealed synthetic definitions and
  their local metadata. Keep it in the build output directory.
* `target/demo/decks.json` holds the two deck lists, a format ID, and a
  dictionary of display labels keyed by card definition ID. Labels are
  presentation data. Clients send the inner `deck` value to the engine and
  use the named format preset with `banlistRef` cleared. The fixture list has
  no external ban list.

**Ember Rush** pairs red and white attackers with direct damage and combat
bonuses. **Tide Watch** pairs blue card draw and disruption with larger green
creatures. Each main deck has 24 basic lands and nine playsets of four other
cards. The Drone token is an auxiliary definition outside the deck lists.
Deck order selects seats. Both seats use the same game rules.

For the acceptance sweep, use
`cargo run --release -p xtask -- demo-db --games 1000`. Each match takes the
next seed starting at zero and a bot seeded from its bitwise complement.
`--jobs 4` distributes those seeds over four independent workers. The default
`--policy demo` plays lands, casts spells and attacks with eligible creatures.
`--policy random` exercises the original random legal-response bot. Both
policies use the same two decks, engine procedures and choice validators.
To repeat a failure, specify `--seed N --games 1` with the same policy.
The sweep fails on engine errors, incomplete games and unexpected end reasons.
Only a completed sweep writes its output files.

For an independent check of the in-process simulation, run
`cargo test --release -p xtask full_demo_matches_interactive_engine -- --ignored --nocapture`.
This plays both 60-card decks at seeds 0 and 1 and compares each pending
request and answer with a second game driven through `submit_action`, then
compares winners, losers and game-over reason. A shorter combat match runs in
the ordinary test suite.

New cards must follow the shared synthetic library conventions. Smoke checks
establish basic layout and resolution support. The database does not claim
behavioral verification for these fixtures.
