# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## Who attacks, and whom.

var _list: Array
var _keys: Array[String] = []
var _goals: Array[String] = []
var _names: Dictionary
## Index of the attacked player or permanent for each creature, or -1 to hold back.
var _at: Array[int] = []
var _aim := ""
var _last := -1

func _build() -> void:
	title("Attack")
	_list = payload.attackers
	for a: Array in _list:
		_keys.append(object_key(a[0]))
		_at.append(-1)
		for t: Dictionary in a[1]: if target_key(t) not in _goals: _goals.append(target_key(t))
	_names = names(_keys + _goals)
	if _goals.size() == 1: _aim = _goals[0]
	note("Choose a creature, then whom it attacks." if _goals.size() > 1 else "Choose creatures on the table or in the list." if _list else "None of your creatures can attack.")
	var box := list("Attackers")
	for i in _list.size(): _pair(box, i)
	if _list.size() > 1:
		var all := extra("All attack", func() -> void:
			for i in _at.size(): if _at[i] < 0: _at[i] = _best(i)
			UiKit.sfx("attack.declare")
			refresh())
		var none := extra("Hold back", func() -> void:
			_at.fill(-1)
			_last = -1
			refresh())
		watch(func() -> void:
			all.disabled = _at.all(func(a: int) -> bool: return a >= 0)
			none.disabled = _at.all(func(a: int) -> bool: return a < 0))
	if _list: foldable(maxi(6, _list.size()))
	check(_answer, "This attack breaks a rule. Another creature may have to attack.")

func _pair(box: Container, i: int) -> void:
	var pair := VBoxContainer.new()
	pair.add_theme_constant_override(&"separation", 5)
	var line := row(option(_names[_keys[i]], _toggle.bind(i), _keys[i]))
	pair.add_child(line)
	var goals: Array = _list[i][1]
	var chips: Array[UiButton] = []
	if goals.size() > 1:
		var flow := HFlowContainer.new()
		flow.add_theme_constant_override(&"h_separation", 5)
		flow.accessibility_name = "Whom %s attacks" % _names[_keys[i]]
		for k in goals.size():
			chips.append(chip(_names[target_key(goals[k])], func() -> void:
				_at[i] = -1 if _at[i] == k else k
				_aim = target_key(goals[k])
				_last = i
				refresh()))
			flow.add_child(chips[-1])
		pair.add_child(flow)
	box.add_child(pair)
	watch(func() -> void:
		line.mark(1 if _at[i] >= 0 else 0, false)
		for k in chips.size(): chips[k].set_pressed_no_signal(_at[i] == k))

func _best(i: int) -> int:
	var goals: Array = _list[i][1]
	var wanted := goals.find_custom(func(t: Dictionary) -> bool: return target_key(t) == _aim)
	return wanted if wanted >= 0 else 0 if goals else -1

func _toggle(i: int) -> void:
	_at[i] = -1 if _at[i] >= 0 else _best(i)
	_last = i if _at[i] >= 0 else -1
	UiKit.sfx("attack.declare" if _at[i] >= 0 else "ui.toggle", {"gain": 0.7})
	say(_names[_keys[i]] + (" attacks " + _names[target_key(_list[i][1][_at[i]])] if _at[i] >= 0 else " holds back"))
	refresh()

func _on_pick(key: String) -> bool:
	var i := _keys.find(key)
	if i >= 0 and _list[i][1]:
		_toggle(i)
		return true
	if key not in _goals: return false
	_aim = key
	if _last >= 0:
		var k: int = (_list[_last][1] as Array).find_custom(func(t: Dictionary) -> bool: return target_key(t) == key)
		if k >= 0: _at[_last] = k
	refresh()
	return true

func _halos() -> Dictionary:
	var out := {}
	if _goals.size() > 1: for g in _goals: out[g] = "selected" if g == _aim else "target"
	for i in _keys.size(): if _list[i][1]: out[_keys[i]] = "attacking" if _at[i] >= 0 else "playable"
	return out
func links() -> Array[Dictionary]:
	var out: Array[Dictionary] = []
	for i in _keys.size(): if _at[i] >= 0: out.append({"from": _keys[i], "to": target_key(_list[i][1][_at[i]]), "style": "attack"})
	return out

func _answer() -> Dictionary:
	var attacks := []
	for i in _list.size(): if _at[i] >= 0: attacks.append([_list[i][0], _list[i][1][_at[i]]])
	return {"submitAttackers": {"attacks": attacks}}
func _main() -> Dictionary:
	var n := _at.size() - _at.count(-1)
	if n == 0: return {"text": "No attack", "hint": "Skip combat", "ready": true}
	return {"text": "Attack with %d" % n, "hint": _names[_goals[0]] if _goals.size() == 1 else "", "ready": true}
func _submit() -> void: submit(_answer())
