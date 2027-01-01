# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name SideboardSheet
extends UiSheet
## Between two games: the main deck and the sideboard side by side. A card moves with one click.

const PILES: PackedStringArray = ["main", "sideboard"]

## { deck, first } once the player goes on, and empty when they leave the match.
var answer := {}

var _ask: UiTypes.SideboardRequest
## Card id to number, for each pile.
var _piles: Array[Dictionary] = [{}, {}]
var _original := {}
## Every card of the deck, in the order of the lists.
var _ids: Array[String] = []
var _faces: Dictionary[String, CardFace] = {}
var _first := true
var _version := 0
var _peek := CardPeek.new()

func fill(ask: UiTypes.SideboardRequest) -> void:
	_ask = ask
	accessibility_name = ask.title
	(%Title as Label).text = ask.title
	(%Score as Label).text = ask.score
	(%Start as PrimaryButton).title = ask.action
	(%Starts as Label).text = "You lost last, so you choose who starts." if ask.opponent else ask.starts
	(%Who as Control).visible = ask.opponent != ""
	if ask.opponent:
		(%Who as Segments).setup("Who starts", ["I go first", ask.opponent + " goes first"], [true, false], true).chosen.connect(func(v: Variant) -> void: _first = v)
	(%Start as BaseButton).pressed.connect(func() -> void:
		answer = {"deck": _deck(), "first": _first}
		dismiss())
	(%Leave as BaseButton).pressed.connect(dismiss)
	(%Reset as BaseButton).pressed.connect(func() -> void:
		_take(ask.original)
		_changed())
	_original = _count(ask.original.main)
	_take(ask.deck)
	for pile in _piles: for id: String in pile: if id not in _faces:
		_faces[id] = ask.face.call(id)
		_ids.append(id)
	_ids.sort_custom(func(a: String, b: String) -> bool:
		if _kind(a) != _kind(b): return _kind(a) < _kind(b)
		return _faces[a].name.naturalnocasecmp_to(_faces[b].name) < 0)
	_draw_piles()

func _ready() -> void:
	add_child(_peek)
	for i in 2:
		var pile: Control = [%Piles.get_node(^"Main"), %Piles.get_node(^"Side")][i]
		pile.set_drag_forwarding(Callable(), func(_at: Vector2, data: Variant) -> bool: return data is Dictionary and data.has("deck_card") and data.from == 1 - i,
			func(_at: Vector2, data: Variant) -> void: _move.call_deferred(data.deck_card, 1 - i))
	resized.connect(_fit)
	_fit()

func _fit() -> void:
	var narrow := UiKit.narrow(self)
	(%Piles as BoxContainer).vertical = narrow
	(%Page as Control).custom_minimum_size.y = 720.0 if narrow else 330.0 if UiKit.low(self) else 0.0
	(%Start as UiButton).least.x = minf(240.0, size.x - 64.0)

static func _count(rows: Array) -> Dictionary:
	var out := {}
	for row: Dictionary in rows: out[row.cardDefId] = out.get(row.cardDefId, 0) + int(row.count)
	return out

func _take(deck: Dictionary) -> void:
	for i in 2: _piles[i] = _count(deck.get(PILES[i], []))

## Creatures, then other spells, then lands.
func _kind(id: String) -> int: return 2 if "LAND" in _faces[id].types else 0 if "CREATURE" in _faces[id].types else 1

func _deck() -> Dictionary:
	var out := _ask.deck.duplicate(true)
	for i in 2:
		out[PILES[i]] = []
		for id in _ids: if _piles[i].get(id, 0) > 0: out[PILES[i]].append({"cardDefId": id, "count": _piles[i][id]})
	return out

func _move(id: String, from: int) -> void:
	_piles[from][id] -= 1
	_piles[1 - from][id] = _piles[1 - from].get(id, 0) + 1
	_changed()

func _draw_piles() -> void:
	_peek.close()
	for i in 2:
		var rows: Control = [%MainRows, %SideRows][i]
		var focus := get_viewport().gui_get_focus_owner() if is_inside_tree() else null
		var name_of_focus := focus.accessibility_name if focus and rows.is_ancestor_of(focus) else ""
		UiKit.clear(rows)
		var total := 0
		for id in _ids:
			var n: int = _piles[i].get(id, 0)
			if n == 0: continue
			total += n
			rows.add_child(_row(id, n, i))
		var title: String = ["Main deck", "Sideboard"][i]
		([%MainTitle, %SideTitle][i] as Label).text = "%s · %d" % [title, total]
		if total == 0: rows.add_child(UiKit.label("Your %s is empty." % title.to_lower(), &"Hint", true))
		if name_of_focus: _focus_again(rows, name_of_focus)

func _focus_again(rows: Control, label: String) -> void:
	for b in UiKit.buttons(rows): if b.accessibility_name == label and not b.disabled:
		b.grab_focus()
		return
	(%Reset as Control).grab_focus()

func _row(id: String, n: int, pile: int) -> Control:
	var face := _faces[id]
	# How many copies have changed places since the match began.
	var by: int = _piles[0].get(id, 0) - _original.get(id, 0)
	var inspect := func() -> void: DetailSheet.show_card(get_parent(), face)
	var row := DeckRow.new().fill(id, face, n, "Move one %s to the %s" % [face.name, "sideboard" if pile == 0 else "main deck"], func() -> void: _move.call_deferred(id, pile),
		func() -> Array[UiButton]: return [UiButton.tool("search", "Inspect " + face.name, inspect, true)] as Array[UiButton], [], "+%d" % absi(by) if (by > 0) == (pile == 0) and by != 0 else "")
	row.inspected.connect(inspect)
	# A leader stays in the main deck.
	row.button.disabled = pile == 0 and n <= (_ask.deck.get("commandZone", []) as Array).count(id)
	row.button.set_drag_forwarding(func(_at: Vector2) -> Variant:
		if row.button.disabled: return null
		var ghost := PanelContainer.new()
		ghost.theme = UiKit.THEME
		ghost.theme_type_variation = &"BuilderTag"
		ghost.add_child(UiKit.label(DeckCatalog.front_name(face.name), &"Gold"))
		row.set_drag_preview(ghost)
		return {"deck_card": id, "from": pile}, Callable(), Callable())
	_peek.watch(row, face)
	return row

## await. The engine decides whether the deck is legal.
func _changed() -> void:
	_version += 1
	var mine := _version
	_draw_piles()
	(%Start as BaseButton).disabled = true
	_say("Checking deck…")
	var report: Dictionary = await _ask.check.call(_deck())
	if not is_inside_tree() or mine != _version: return
	var problem := ""
	if report.has("error"): problem = str(report.error).left(300)
	elif not report.get("valid", false):
		var issues: Array = report.get("errors", [])
		problem = "This deck is not legal here." if issues.is_empty() else "%s: %s" % [UiWords.issue_rule(str(issues[0].get("code"))), _plain(issues[0])]
	(%Start as BaseButton).disabled = problem != ""
	_say(problem if problem else "Ready to play", problem != "")

func _plain(issue: Dictionary) -> String:
	var id: String = issue.cardDefId if issue.get("cardDefId") is String else ""
	var text := str(issue.get("message", "")).left(400)
	return text.replace(id, _faces[id].name) if id in _faces else text

func _say(text: String, bad := false) -> void:
	(%Report as Label).text = text
	(%Report as Label).theme_type_variation = &"Warn" if bad else &"Hint"
