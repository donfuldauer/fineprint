# Multiplayer regressions

Run `cargo xtask pzl tests/scenarios/multiplayer` from the workspace root.
The scripts use the live priority loop with four seats, except for the two-seat Short Leader cast.
Each file pins the definitions it uses. The command return cases deliberately split control
and ownership, so only the owner may answer. The unmarked 21-power creature provides a
control for the leader damage case.

## Departures

Run `cargo test --locked -p fineprint-core --test spec_api_multiplayer_departures`
to exercise departures through the public API. All seven tests passed in the focused
run. They compare uninterrupted play with sessions restored around departures,
including the next decision, the surviving viewer's state and its hash.

The matrix also lists separate live scripts and Rust tests outside this seven-test run.

| Rule | What to check | Probe |
| --- | --- | --- |
| 800.4a | Remove owned objects from multiple zones regardless of controller. Exile a borrowed permanent that remains under the departed seat's control. | `exit_objects_*`, `exit_exile` |
| 800.4b | Skip token creation when the intended recipient leaves during resolution. | `req_fmt_003_absent_payer_and_token_recipient` |
| 800.4c | Exile the borrowed permanent when temporary control expires after the default controller leaves. | `req_fmt_003_default_controller_gone` |
| 800.4d | A simultaneous death can trigger for a surviving controller only. | `death_departed`, `death_survivor` |
| 800.4e | Omit combat damage to a defender who leaves after attackers are declared. | `req_fmt_003_departing_defender` |
| 800.4f | Treat the cost as unpaid when the payer leaves at the payment prompt. | `req_fmt_003_absent_payer_and_token_recipient` |
| 800.4g | The source controller selects a substitute. | `req_fmt_003_departure_substitute_chooser` |
| 800.4h | A rule-directed decision passes to the next survivor. | `req_fmt_003_departure_substitute_chooser` |
| 800.4i | Use the departed player’s last hand size after their cards leave the game. | `req_fmt_003_last_known_hand_size` |
| 800.4j | Skip departed seats when passing priority, including after simultaneous losses. | `exit_objects_1`, `skip_lost_successor`, `req_fmt_003_simultaneous_losses` |
| 800.4k | Skip a departed player's next turn. | `skip_lost_turn`, `req_fmt_003_departure_turn_boundary` |
| 800.4m | Expire effects at the skipped turn boundary. | `req_fmt_003_departure_turn_boundary` |
| 800.4n | Keep the same physical ante cards when an owner leaves. | `req_fmt_003_ante_retains_physical_card` |
| 800.4p | Transfer planar control to the next surviving seat when the controller leaves. | `req_fmt_003_planar_controller_successor` |

## Other probes

- `priority_from_*` rotates the active seat through the table.
- `monarch_exit_*`, `initiative_exit_*` and `skip_lost_successor` check role succession.
- `combat_goad` attacks another opponent while the goading player remains in the game.
- `leader_cast` and `short_leader_cast` play from the command zone.
- `return_graveyard_*` and `return_hand_*` exercise both answers for each return procedure.
- `combat_leader` and `combat_ordinary` compare marked and unmarked physical cards.
- `team_*` checks each team's life and poison boundaries. `combat_team` checks shared life.
