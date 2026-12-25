# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends GameTest
## Computer players finish matches in several formats, with everything on the table shown.
##   ... -- [format seed deck,deck,...]    another match instead

const MATCHES := [["core-duel", 7, [0, 1]]]

func test() -> void:
	haste = 12.0
	await open_game()
	var args := OS.get_cmdline_user_args().slice(1)
	if args.size() == 3: await play(args[0], int(args[1]), Array(args[2].split_floats(",")).map(func(f: float) -> int: return int(f)))
	else: for m: Array in MATCHES: await play(m[0], m[1], m[2])

func play(format: String, seed: int, decks: Array) -> void:
	var since := Time.get_ticks_msec()
	await game.start(setup(format, seed, Array(decks, TYPE_INT, "", null)))
	table().timeline.speed = 8.0
	if not await until(func() -> bool: return flow().state.over, format + " to end"): return
	var state := flow().state
	check(state.frame.get("over") != null, "%s ends after %d decisions on turn %d in %.0f s: %s" % [format, state.frame.decisions, state.view.turn.turnNumber, (Time.get_ticks_msec() - since) / 1000.0, str(state.frame.over)])
	check(state.seats.all(func(s: MatchState.Seat) -> bool: return s.life == state.view.player(s.id).life), "life totals on display are those of the engine")
	check(table().keys.size() == table().actors.size() and state.view.battlefield.all(func(c: Dictionary) -> bool: return table().actor_of(c.objectId) != null), "every permanent has one card on the table")
	check(state.log.size() > 20 and not state.log.any(func(l: Dictionary) -> bool: return "OBJ_" in l.text or "PLAYER_" in l.text), "the log has names, not ids")
	game.leave()
	await wait(1.0)
