# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends GameTest
## A match of three games. Between them the players change cards, and the loser chooses who starts.

func test() -> void:
	haste = 4.0
	await open_game()
	var match_setup := setup("core-duel", 5, [0, 1], [0])
	match_setup.best_of = 3
	await game.start(match_setup)
	var names := flow().state.seats.map(func(s: MatchState.Seat) -> String: return s.name)
	if not await _lose(): return
	check("%s leads 1–0" % names[1] in words(game.hud), "the score")
	await push("Next game")
	if not await until(func() -> bool: return _sheet() != null, "the sideboard"): return
	var start := _sheet().get_node(^"%Start") as BaseButton
	check(not start.disabled and "Before game 2" in words(_sheet()), "the deck is ready as it is")
	await _move("to the sideboard")
	await until(func() -> bool: return "Ready" not in words(_sheet()) and "Checking" not in words(_sheet()), "an answer of the engine")
	check(start.disabled and "Sideboard · 1" in words(_sheet()), "a main deck that is one card short cannot start")
	await _move("to the main deck")
	await until(func() -> bool: return not start.disabled, "a legal deck")
	await push("%s goes first" % names[1])
	await push("Start game 2")
	if not await until(func() -> bool: return flow() and not flow().state.over and flow().state.view and has_choice(), "game 2"): return
	check(flow().state.series.game == 2 and flow().state.setup.seed == 6, "another game with another seed")
	check(names == flow().state.seats.map(func(s: MatchState.Seat) -> String: return s.name), "against the same player")
	await play_until(func() -> bool: return flow().state.view.turn.activePlayerId != null, "the first turn")
	check(flow().state.view.turn.activePlayerId == flow().state.seats[1].id, "the chosen player starts")
	check("Games won 1" in words(game.hud), "games won at the plate")
	if not await _lose(): return
	check("%s wins the match 2–0" % names[1] in words(game.hud), "the match is over")
	await push("Play again")
	if not await until(func() -> bool: return flow() and not flow().state.over and has_choice(), "a new match"): return
	check(flow().state.series.game == 1 and flow().state.series.wins == PackedInt32Array([0, 0]), "a new match starts from nothing")
	game.leave()
	await wait(4.0)

	# Two people share the device, so each deck stays covered until its owner has it.
	match_setup = setup("core-duel", 9, [0, 1], [0, 1])
	match_setup.best_of = 3
	await game.start(match_setup)
	if not await until(func() -> bool: return flow().state.frame.mode == "handoff", "a handoff"): return
	await push("Show my cards")
	if not await _lose(): return
	await push("Next game")
	for label: String in ["Done", "Start game 2"]:
		if not await until(func() -> bool: return button("Show my deck") != null, "the cover"): return
		check(_sheet() == null, "no deck under the cover")
		await push("Show my deck")
		if not await until(func() -> bool: return _sheet() != null, "the sideboard"): return
		await push(label)
	await until(func() -> bool: return flow() and not flow().state.over and flow().state.series.game == 2 and flow().state.view != null, "game 2")
	game.leave()
	await wait(4.0)

## await. Gives the game up.
func _lose() -> bool:
	if not await until(has_choice, "a choice"): return false
	game.hud.concede_requested.emit()
	if not await until(func() -> bool: return button("Next game") != null or button("Play again") != null, "the end of the game"): return false
	return true

## await. A click on the first arrow that moves a card there. Later ones may be scrolled out of sight.
func _move(where: String) -> void:
	await wait(0.6)
	for b: BaseButton in UiKit.buttons(_sheet()):
		if where in b.accessibility_name and not b.disabled:
			await click(b.get_global_rect().get_center())
			return
	check(false, "an arrow " + where)

func _sheet() -> SideboardSheet:
	for sheet in game.hud.get_children(): if sheet is SideboardSheet: return sheet
	return null
