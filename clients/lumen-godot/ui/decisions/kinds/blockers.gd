# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## Who blocks which attacker. Blocker and attacker can be picked in either order.

var _list: Array
var _keys: Array[String] = []
var _foes: Array[String] = []
var _names: Dictionary
## Ids of the blocked attackers for each creature.
var _chosen: Array[Array] = []
var _history: Array = []
var _held := ""

func _build() -> void:
	title("Block")
	_list = payload.blockers
	for b: Array in _list:
		_keys.append(object_key(b[0]))
		_chosen.append([])
		for foe: int in b[1]: if object_key(foe) not in _foes: _foes.append(object_key(foe))
	_names = names(_keys + _foes)
	var hint := note("")
	watch(func() -> void: UiKit.write(hint, _hint(), 15))
	var box := list("Blockers")
	for i in _list.size(): _pair(box, i)
	if _list:
		var undo := extra("Undo", func() -> void:
			if _history.is_empty(): return
			_chosen = _history.pop_back()
			_held = ""
			refresh())
		var clear := extra("Clear", func() -> void:
			var none: Array[Array] = []
			for b: Variant in _list: none.append([])
			_edit(none))
		watch(func() -> void:
			undo.disabled = _history.is_empty()
			clear.disabled = _chosen.all(func(c: Array) -> bool: return c.is_empty()))
		foldable(maxi(6, _list.size()))
	check(_answer, "These blocks break a rule. Some attackers need two blockers.")

func _hint() -> String:
	if _list.is_empty(): return "None of your creatures can block."
	if _held: return _names[_held] + (" blocks which attacker?" if _held in _keys else " is blocked by which creature?")
	return "Choose a blocker and an attacker, in either order."

func _pair(box: Container, i: int) -> void:
	var most: int = _list[i][2]
	var foes: Array = _list[i][1]
	var pair := VBoxContainer.new()
	pair.add_theme_constant_override(&"separation", 5)
	var who := HBoxContainer.new()
	who.add_theme_constant_override(&"separation", 10)
	var lead := PanelContainer.new()
	lead.custom_minimum_size = Vector2(37.6, 37.6)
	OptionRow.lead(lead, face_of(_keys[i]), "")
	who.add_child(lead)
	var words := VBoxContainer.new()
	words.add_theme_constant_override(&"separation", 0)
	words.size_flags_horizontal = SIZE_EXPAND_FILL
	words.size_flags_vertical = SIZE_SHRINK_CENTER
	words.add_child(UiKit.label(_names[_keys[i]], &"Strong", true))
	if most > 1: words.add_child(UiKit.label("Up to %d" % most, &"Small"))
	who.add_child(words)
	pair.add_child(who)
	var flow := HFlowContainer.new()
	flow.add_theme_constant_override(&"h_separation", 5)
	flow.add_theme_constant_override(&"v_separation", 5)
	flow.accessibility_name = _names[_keys[i]] + " blocks"
	var chips: Array[UiButton] = []
	for foe: int in foes:
		var named: String = _names[object_key(foe)]
		chips.append(chip(named, _match.bind(i, foe)).named("Block %s with %s" % [named, _names[_keys[i]]]))
		flow.add_child(chips[-1])
	pair.add_child(flow)
	box.add_child(pair)
	watch(func() -> void: for k in chips.size():
		var on: bool = foes[k] in _chosen[i]
		chips[k].set_pressed_no_signal(on)
		chips[k].disabled = not on and most != 1 and _chosen[i].size() >= most)

func _edit(next: Array[Array]) -> void:
	_history.append(_chosen)
	if _history.size() > 80: _history.pop_front()
	_chosen = next
	_held = ""
	refresh()

func _match(i: int, foe: int) -> void:
	var now: Array = _chosen[i]
	var next := _chosen.duplicate()
	var most: int = _list[i][2]
	if foe in now: next[i] = now.filter(func(x: int) -> bool: return x != foe)
	elif most == 1: next[i] = [foe]
	elif now.size() < most: next[i] = now + [foe]
	else: return fail(_names[_keys[i]] + " cannot block another creature.")
	UiKit.sfx("block" if foe in next[i] else "ui.toggle", {"gain": 0.7})
	_edit(next)

## The pair as [blocker index, attacker id], or empty.
func _can(blocker: String, foe: String) -> Array:
	var i := _keys.find(blocker)
	if i >= 0: for id: int in _list[i][1]: if object_key(id) == foe: return [i, id]
	return []

func _on_pick(key: String) -> bool:
	if _held == key and key:
		_held = ""
		refresh()
		return true
	if _held:
		var match_ := _can(_held, key)
		if match_.is_empty(): match_ = _can(key, _held)
		if match_:
			_match(match_[0], match_[1])
			return true
	if key not in _keys and key not in _foes: return false
	_held = key
	UiKit.sfx("card.lift", {"gain": 0.6})
	refresh()
	return true

func _halos() -> Dictionary:
	var out := {}
	for i in _keys.size():
		if _chosen[i]: out[_keys[i]] = "blocking"
		elif _list[i][1]: out[_keys[i]] = "playable"
	for f in _foes: out[f] = "danger"
	if _held:
		for k: String in _keys + _foes: if _can(_held, k) or _can(k, _held): out[k] = "target"
		out[_held] = "selected"
	return out
func badges() -> Dictionary:
	var out := {}
	var n := 0
	for f in _foes:
		var by := range(_keys.size()).filter(func(i: int) -> bool: return _chosen[i].any(func(id: int) -> bool: return object_key(id) == f))
		if by.is_empty(): continue
		n += 1
		out[f] = n
		for i: int in by: out[_keys[i]] = n
	return out
func links() -> Array[Dictionary]:
	var out: Array[Dictionary] = []
	for i in _keys.size(): for id: int in _chosen[i]: out.append({"from": _keys[i], "to": object_key(id), "style": "block"})
	return out

func _answer() -> Dictionary:
	var blocks := []
	for i in _list.size(): if _chosen[i]: blocks.append([_list[i][0], _chosen[i].duplicate()])
	return {"submitBlockers": {"blocks": blocks}}
func _main() -> Dictionary:
	var n := _chosen.filter(func(c: Array) -> bool: return not c.is_empty()).size()
	return {"text": "Block with %d" % n, "ready": true} if n else {"text": "No blocks", "hint": "Take the damage", "ready": true}
func _submit() -> void: submit(_answer())
