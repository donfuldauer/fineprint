# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends GameTest
## Two people share a device. Neither ever sees the hand of the other.

var seen: Array[String] = []

func test() -> void:
	haste = 4.0
	await open_game()
	await game.start(setup("core-duel", 9, [0, 1], [0, 1]))
	for i in 4:
		if not await until(func() -> bool: return flow().state.frame.mode == "handoff", "a handoff"): return
		var next: String = flow().state.frame.chooser
		check(flow().state.viewer == "" and _hides_hands(), "nobody's cards are visible while the device changes hands")
		check(flow().state.name_of(next) in words(game.hud), "the cover names %s" % flow().state.name_of(next))
		await wait(0.8)
		await click(_cover_button())
		if not await until(has_choice, "a choice"): return
		check(flow().state.viewer == next and table().hand.size() >= 7, "the next player sees the own hand")
		for id in table().hand: check(flow().state.view.card(id).ownerId == next, "an own card") if flow().state.view.card(id).ownerId != next else null
		check(_hides_others(next), "and only backs of the other")
		await play_until(func() -> bool: return flow().state.frame.mode == "handoff", "the other player's turn to choose")

func _cover_button() -> Vector2:
	for sheet in game.hud.get_children():
		if sheet is HandoffSheet: for b: BaseButton in sheet.find_children("*", "BaseButton", true, false): if b.is_visible_in_tree(): return b.get_global_rect().get_center()
	return Vector2.ZERO
func _hides_hands() -> bool: return table().hand.is_empty() and flow().state.view.hands.values().all(func(h: Array) -> bool: return h.all(func(c: Dictionary) -> bool: return "objectId" not in c))
func _hides_others(viewer: String) -> bool:
	for seat: String in flow().state.view.hands: if seat != viewer and flow().state.view.own_hand(seat): return false
	return true
