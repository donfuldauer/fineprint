# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## Something may be played, cast or activated, or the moment passes.

var _actions: Array = []
var _by_key: Dictionary[String, Array] = {}
var _open := false
var _only := ""

func _build() -> void:
	_actions = (payload.actions as Array).filter(func(a: Variant) -> bool: return not (a is String and a == "passPriority"))
	var named := names(_actions.map(_key).filter(func(k: String) -> bool: return k != ""))
	var box := list("Actions")
	var rows: Array[OptionRow] = []
	for a: Variant in _actions:
		var key := _key(a)
		if key: _by_key.get_or_add(key, []).append(a)
		var words := _describe(a, named.get(key, ""), key)
		var o := option(words[0], submit.bind(a), key, "activated")
		o.sub = words[1]
		o.glyph_size = 13
		if a is Dictionary and "initiateCast" in a and o.face: o.end = o.face.cost
		rows.append(row(o))
		box.add_child(rows[-1])
	var more := UiButton.make("", func() -> void: _show(not _open, ""), &"Button", "log")
	more.add_theme_font_size_override(&"font_size", 13)
	more.size_flags_horizontal = SIZE_SHRINK_END
	more.visible = not _actions.is_empty()
	part("Foot").add_child(more)
	part("Foot").move_child(more, 0)
	if ctx.pass_turn.is_valid():
		var rest := UiButton.make("Pass until end of turn", ctx.pass_turn, &"Button", "skip")
		rest.add_theme_font_size_override(&"font_size", 13)
		rest.size_flags_horizontal = SIZE_SHRINK_END
		rest.tooltip_text = "Stops earlier when an opponent acts or you have a choice to make"
		part("Foot").add_child(rest)
		part("Foot").move_child(rest, 0)
	extra("Close", _show.bind(false, ""), "ui.back")
	_open = not payload.canPass
	watch(func() -> void:
		part("Sheet").visible = _open or _only != ""
		title(named.get(_only, "Choose an action") if _only else "Your move")
		for i in rows.size(): rows[i].visible = _only == "" or _key(_actions[i]) == _only
		more.text = UiKit.plural(_actions.size(), "action")
		more.accessibility_description = "Shown" if _open else "Hidden")

func _show(open: bool, only: String) -> void:
	_open = open
	_only = only
	refresh()

func _key(a: Variant) -> String:
	if a is Dictionary: for type: String in ["playLand", "initiateCast", "activate", "specialAction"]: if type in a: return object_key(a[type].object)
	return ""

## The table can hold two cards of one name, so only a card with two sides leaves out the number.
func _side(key: String, named: String, index: int) -> String:
	var name: String = ctx.side.call(key, index) if ctx.side.is_valid() else ""
	return name if name else named + " (side %d)" % (index + 1) if index else named

func _describe(a: Variant, named: String, key: String) -> PackedStringArray:
	if a is String: return [UiKit.words(a), ""]
	if "playLand" in a: return ["Play " + _side(key, named, a.playLand.get("face_index", 0)), "Land for the turn"]
	if "initiateCast" in a:
		var c: Dictionary = a.initiateCast
		var way := str(c.get("cast_mode", "NORMAL")).to_upper()
		return ["Cast " + _side(key, named, c.get("face_index", 0)), UiWords.WAYS[way] if way in UiWords.WAYS else cost_lines(way, key)[0]]
	if "activate" in a: return [named, ctx.ability.call(object_key(a.activate.object), a.activate.ability_id)]
	# Its object is the permission, not a card.
	if "specialAction" in a and a.specialAction.kind == "PLAY_FROM_OUTSIDE": return ["Play a card from outside the game", ""]
	if "specialAction" in a and a.specialAction.kind in ["UNLOCK_LEFT", "UNLOCK_RIGHT"]: return ["Unlock " + _side(key, named, int(a.specialAction.kind == "UNLOCK_RIGHT")), ""]
	if "specialAction" in a: return [UiKit.words(a.specialAction.kind), named]
	return [UiKit.words(a.keys()[0]), ""]

func _main() -> Dictionary:
	if _only: return {"text": "Choose one", "ready": false}
	if not payload.canPass: return {"text": "Choose an action", "ready": false}
	if ctx.stack > 0: return {"text": "Resolve", "hint": "Top of %d on the stack" % ctx.stack if ctx.stack > 1 else "Let it happen", "ready": true}
	var words := UiWords.pass_label(ctx.step, ctx.mine)
	return {"text": words[0], "hint": words[1], "ready": true}
func _submit() -> void: submit("passPriority")

func _on_pick(key: String) -> bool:
	if key not in _by_key: return false
	if _by_key[key].size() == 1: submit(_by_key[key][0])
	else: _show(_open, "" if _only == key else key)
	return true

func _halos() -> Dictionary:
	var out := {}
	for k in _by_key: out[k] = "selected" if k == _only else "playable"
	return out
