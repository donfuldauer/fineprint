# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends GameTest
## A person who plays everything that glows and attacks with everything, against the computer.
##   godot --headless --path . --script res://tests/game/run.gd -- autopilot [seed] [decks] [turns]

func test() -> void:
	var args := OS.get_cmdline_user_args()
	var seed := int(args[1]) if args.size() > 1 else 5
	var decks: Array[int] = [1, 0]
	if args.size() > 2: decks.assign(Array(args[2].split(",")).map(func(d: String) -> int: return int(d)))
	var turns := int(args[3]) if args.size() > 3 else 8
	haste = 6.0
	await open_game()
	await game.start(setup("core-duel", seed, decks, [0], "adept"))
	var attacks := 0
	var left := 300
	while left > 0 and not flow().state.over and (flow().state.view == null or flow().state.view.turn.turnNumber < turns):
		if not await until(func() -> bool: return flow().state.over or flow().decision != null, "a choice for the person"): break
		if flow().state.over: break
		attacks += int(kind() == "DECLARE_ATTACKERS")
		left -= 1
		choose()
		await wait(0.2)
	check(flow().state.over or flow().state.view.turn.turnNumber >= turns, "played to turn %d" % turns)
	check(attacks > 0, "attacked in %d combats" % attacks)

func choose() -> void:
	var panel := flow().decision
	var halos := panel.halos()
	var glows := func(id: String) -> bool: return halos.get(id, "none") in ["playable", "target"]
	var lively := panel.kind in ["DECLARE_ATTACKERS", "PRIORITY_ACTION"]
	var ids: Array = table().hand if panel.kind == "PRIORITY_ACTION" else halos.keys()
	var at := ids.find_custom(glows)
	if lively and at >= 0 and panel.pick(ids[at]): return
	if panel.confirm(): return
	# No suggestion: the first legal target, or the first card to discard.
	panel.pick(ids[at] if at >= 0 else table().hand[0])
