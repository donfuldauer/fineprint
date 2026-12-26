# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends GameTest
## A person plays whole turns with the keyboard alone, pauses, comes back, concedes and plays again.

func test() -> void:
	haste = 4.0
	await open_game()
	check(game.menus.visible and game.menus.screen == "home", "the game opens with the menu")
	await key(KEY_ENTER)
	await wait(0.5)
	check(game.menus.screen == "play", "Enter opens the first entry, which is Play")
	await key(KEY_ESCAPE)
	check(game.menus.screen == "home", "Escape goes back")
	await key(KEY_ENTER)
	await wait(0.5)
	game.menus.plan.seed = 5
	game.menus.plan.seats[1].difficulty = "apprentice"
	await key(KEY_ENTER)
	if not await until(has_choice, "the first choice"): return
	check(kind() == "MULLIGAN_DECISION" and not game.menus.visible, "the match opens with the question for the hand")
	check(table().hand.size() == 7 and flow().state.view.hands.keys().all(func(seat: String) -> bool: return seat == flow().state.viewer or flow().state.view.own_hand(seat).is_empty()), "seven own cards, and nothing of the other hand")
	if not await play_until(func() -> bool: return flow().state.view.turn.turnNumber >= 3 and has_choice(), "turn 3"): return
	check(flow().state.view.battlefield.size() > 0, "cards were played with Space")
	var decisions: int = flow().state.frame.decisions
	await key(KEY_ESCAPE)
	if flow().state.frame.decisions != decisions or button("Main menu") == null: await key(KEY_ESCAPE)
	await wait(0.5)
	check(button("Main menu") != null, "Escape opens the match menu")
	await push("Main menu")
	await wait(0.5)
	check(game.menus.visible and not game.hud.visible and flow().state.paused, "the main menu pauses the match")
	await push("Resume")
	await wait(0.5)
	check(not game.menus.visible and game.hud.visible and not flow().state.paused, "the match goes on")
	await until(has_choice, "a choice after the break")
	game.hud.open_menu()
	await push("Concede")
	await push("Concede")
	if not await until(func() -> bool: return flow().state.over, "the end"): return
	await wait(1.0)
	check("Defeat" in words(game.hud), "giving up is a defeat")
	var seed := flow().state.setup.seed
	await push("Play again")
	await until(func() -> bool: return flow() != null and not flow().state.over and has_choice(), "the rematch")
	check(flow().state.setup.seed == seed + 1, "a rematch has the next seed")
	game.leave()
	await wait(1.0)
	check(game.menus.visible and game.menus.screen == "home" and flow() == null, "leaving opens the menu")
	check(not game.get_children().any(func(n: Node) -> bool: return n is MatchFlow), "nothing of the match is left")
