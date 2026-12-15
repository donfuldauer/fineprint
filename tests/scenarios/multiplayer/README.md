# Multiplayer regressions

Run `cargo xtask pzl tests/scenarios/multiplayer` from the workspace root.
The scripts use the live priority loop with four seats, except for the two-seat Brawl cast.
Each file pins the definitions it uses. The command return cases deliberately split control
and ownership, so only the owner may answer. The unmarked 21-power creature provides a
control for the commander damage case.

## Departures

The matrix below distinguishes live scripts from focused Rust probes and identifies cases
that need an additional interruption or variant setup. A row names the probe to run, and
does not imply that it passed. Rust test names refer to `fineprint-core`.

| Rule | What to check | Probe |
| --- | --- | --- |
| 800.4a | Remove owned objects from multiple zones regardless of controller. Exile a borrowed permanent that remains under the departed seat's control. | `exit_objects_*`, `exit_exile` |
| 800.4b | Refuse a new controller or token creation for the absent seat. | Needs a pending transfer with a departed recipient. |
| 800.4c | A temporary controller loses control after the default controller leaves. | Needs a duration boundary after an earlier departure. |
| 800.4d | A simultaneous death can trigger for a surviving controller only. | `death_departed`, `death_survivor` |
| 800.4e | Omit damage to a defender leaving after declaration. | Requires interruption during combat. |
| 800.4f | Do not pay an absent player's costs. | Requires interruption at payment. |
| 800.4g | The source controller selects a substitute. | `req_fmt_003_departure_substitute_chooser` |
| 800.4h | A rule-directed decision passes to the next survivor. | `req_fmt_003_departure_substitute_chooser` |
| 800.4i | Use a departed player's last information. | Needs a delayed query after loss. |
| 800.4j | Priority skips the departed active seat, including simultaneous departures. | `exit_objects_1`, `skip_lost_successor` |
| 800.4k | Skip a departed player's next turn. | `skip_lost_turn`, `req_fmt_003_departure_turn_boundary` |
| 800.4m | Expire effects at the skipped turn boundary. | `req_fmt_003_departure_turn_boundary` |
| 800.4n | Preserve ante objects on loss. | Requires the ante variant. |
| 800.4p | Transfer the planar controller role before departure. | Requires the planar variant. |

## Other probes

- `priority_from_*` rotates the active seat through the table.
- `monarch_exit_*`, `initiative_exit_*` and `skip_lost_successor` check role succession.
- `combat_goad` attacks another opponent while the goading player remains in the game.
- `commander_cast` and `brawl_cast` play from the command zone.
- `return_graveyard_*` and `return_hand_*` exercise both answers for each return procedure.
- `combat_leader` and `combat_ordinary` compare marked and unmarked physical cards.
- `team_*` checks each team's life and poison boundaries. `combat_team` checks shared life.
