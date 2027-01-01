# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends GameTest
## A person plays with the mouse and by touch on the table itself.

func test() -> void:
	haste = 3.0
	await open_game()
	await game.start(setup("core-duel", 5, [0, 1], [0]))
	await until(has_choice, "the first choice")
	await push("Keep")
	if not await play_until(func() -> bool: return kind() == "PRIORITY_ACTION" and lit("LAND") != "", "a land to play"): return
	await wait(1.0)
	var land := lit("LAND")
	_read(land)
	await click(over(land))
	await until(func() -> bool: return land not in table().hand, "the land on the table")
	check(land not in table().hand, "a click on a glowing card plays it")
	await _inspect()
	await _refuse()
	if await play_until(func() -> bool: return mine() and kind() == "PRIORITY_ACTION" and lit("LAND") != "", "the next land"): await _drag_and_tap()
	if await play_until(func() -> bool: return mine() and kind() == "PRIORITY_ACTION" and lit("LAND") != "", "a land for the graveyard"): await _open_pile()
	if await play_until(func() -> bool: return mine() and kind() == "PRIORITY_ACTION" and lit("CREATURE") != "", "a creature to cast"): await _take_back()

func mine() -> bool: return flow().state.is_mine(flow().state.view.turn.activePlayerId)

## A card of the hand of some type that can be played now, or "".
func lit(type: String) -> String:
	if not has_choice(): return ""
	var halos := flow().decision.halos()
	for id in table().hand: if halos.get(id, "none") != "none" and TableView.is_type(flow().state.view.card(id), type): return id
	return ""

## A point of the viewport where the pointer finds a card of the hand.
func over(id: String) -> Vector2:
	var y := root_size().y - 12.0
	for x in range(0, int(root_size().x), 8): if table().fan.hit(table().camera(), table().hand.size(), -1, Vector2(x, y)) == table().hand.find(id): return Vector2(x + 8, y)
	return Vector2.INF
## A raised card can be read down to its last line.
func _read(id: String) -> void:
	var eye := table().camera()
	var count := table().hand.size()
	for i: int in [0, table().hand.find(id), count - 1]:
		var pose := table().fan.poses(eye, count, i)[i]
		var low := eye.unproject_position(pose.position + pose.rotation * Vector3(0, -0.7 * pose.scale, 0)).y
		var high := eye.unproject_position(pose.position + pose.rotation * Vector3(0, 0.7 * pose.scale, 0)).y
		var right := eye.unproject_position(pose.position + pose.rotation * Vector3(0.5 * pose.scale, 0, 0)).x
		check(right <= root_size().x * 0.765 and right - (low - high) / 1.4 >= root_size().x * 0.235, "and clear of the panels: until %.0f of %.0f" % [right, root_size().x])
		check(low <= root_size().y and high > 0.0, "all of the raised card %d is in the window: %.0f to %.0f of %.0f" % [i, high, low, root_size().y])
func root_size() -> Vector2: return get_tree().root.get_visible_rect().size

func _inspect() -> void:
	await until(has_choice, "a choice")
	var id: String = flow().state.view.battlefield[0].objectId
	await wait(1.5)
	point_at(table().screen(id))
	await wait(1.5)
	check(table().hovered == id, "the pointer finds a card on the table")
	check(flow().state.face_of(id).name in words(game.hud.get_node("%Inspect")) or (game.hud.get_node("%Inspect") as Control).visible, "a resting pointer enlarges it")
	press(table().screen(id), true, MOUSE_BUTTON_RIGHT)
	press(table().screen(id), false, MOUSE_BUTTON_RIGHT)
	await wait(0.6)
	check(game.hud.get_children().any(func(n: Node) -> bool: return n is DetailSheet), "the right button opens it")
	await key(KEY_ESCAPE)
	await wait(0.6)
	check(not game.hud.get_children().any(func(n: Node) -> bool: return n is DetailSheet and not n.is_queued_for_deletion()), "Escape closes it")

## A card that glows for nothing says why.
func _refuse() -> void:
	await until(has_choice, "a choice")
	var decisions: int = flow().state.frame.decisions
	for id in table().hand:
		if flow().decision.halos().get(id, "none") != "none": continue
		await click(over(id))
		# The reason comes from the engine, a moment later.
		var reasons := UiWords.REASONS.values() + UiWords.TIMINGS.values()
		var told := func() -> bool: return reasons.any(func(why: String) -> bool: return why in words(game.hud))
		check(await until(told, "a reason") and flow().state.frame.decisions == decisions, "a card that cannot be played says why")
		return

func _drag_and_tap() -> void:
	await wait(0.8)
	var land := lit("LAND")
	var lands := flow().state.view.battlefield.size()
	await drag(over(land), over(land) - Vector2(0, 90))
	await wait(0.6)
	check(land in table().hand, "a card that is dropped too low goes back")
	point_at(Vector2(4, 300))
	await wait(0.3)
	await click(over(land), InputEvent.DEVICE_ID_EMULATION)
	check(land in table().hand and table().hovered == land, "the first tap raises a card")
	point_at(Vector2(4, 300))
	await wait(0.5)
	await drag(over(land), root_size() * Vector2(0.5, 0.5))
	await until(func() -> bool: return flow().state.view.battlefield.size() > lands, "the dragged land on the table")
	check(land not in table().hand, "a card that is dropped on the table is played")

## REQ-NFR-003. A graveyard opens even when its top card can be played, and a card below it can be played
## from there. No card of the set does that, so the view shows a land of the hand under another card.
func _open_pile() -> void:
	await wait(0.8)
	var view := flow().state.view
	var land := lit("LAND")
	var card := view.card(land)
	var other: Dictionary = {}
	for id in table().hand: if id != land: other = view.card(id)
	if other.is_empty(): return check(false, "a second card in the hand")
	view.graveyards[flow().state.viewer] = [other, card]
	flow().click(other.objectId)
	await wait(0.6)
	var sheets := game.hud.get_children().filter(func(n: Node) -> bool: return n is ZoneSheet)
	check(sheets.size() == 1, "a click on a graveyard opens it")
	if sheets.is_empty(): return
	var cards: Array = (sheets[0] as Node).get_node(^"%Grid").get_children()
	check(cards.size() == 2 and cards[1].accessibility_description == "Can be played", "the land under the top card can be played")
	(cards[1] as UiButton).pressed.emit()
	await until(func() -> bool: return flow().state.view.battlefield.any(func(c: Dictionary) -> bool: return c.cardId == card.cardId), "the land from the open graveyard on the table")

func _take_back() -> void:
	# Payment by hand leaves a moment to change one's mind.
	var settings: UiTypes.Settings = game.save.settings.duplicate()
	settings.auto_tap = false
	game.menus.settings_changed.emit(settings)
	await wait(0.5)
	var id := lit("CREATURE")
	if id == "": return check(false, "a creature that can be cast")
	var name := flow().state.label(id)
	await click(over(id))
	if not await until(func() -> bool: return has_choice() and flow().state.frame.canCancel, "a choice that can be taken back"): return
	await key(KEY_ESCAPE)
	await until(func() -> bool: return has_choice() and not flow().state.frame.canCancel, "the spell taken back")
	check(flow().state.view.own_hand(flow().state.viewer).any(func(c: Dictionary) -> bool: return flow().state.pack.printed(c.cardDefId).name == name), "Escape takes the spell back into the hand")
