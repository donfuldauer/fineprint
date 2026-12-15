# Spell Leader command-zone scenarios

REQ-FMT-005 and REQ-TEST-001 exercise the community extension in a four-seat
game. The community extension uses
sections 906.4a and 906.9–906.12. The scenarios leave the CR list empty because
the Signature Spell restrictions come from the community rules.

Each case runs with P1 and P2 as active player. The two synthetic command
cards are a legendary luminary and a zero-cost instant that gains one
life. The initial states are midgame snapshots. No deck construction is
required.

- `waiting` leaves the luminary on the stack. Only passing is available,
  even though the instant would otherwise be free.
- `cast` resolves the luminary, then casts the instant without mana.
  The first leader cast has not increased the spell's cost. The owner gains
  one life and the spell returns directly to command without a choice.
- `short` adds one colorless mana after that return. The only action is pass.
- `tax` adds two colorless mana and pays for the second cast. The second life
  gain and second return are both required.

Run `cargo xtask pzl tests/scenarios/multiplayer/spell_leader129_*.pzl`.
