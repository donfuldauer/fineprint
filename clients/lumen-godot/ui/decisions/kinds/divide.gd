# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## Splits a number, such as damage or counters, among several recipients.

var _keys: Array[String] = []
var _fields: Array[Stepper] = []
var _total := 0

func _build() -> void:
	_total = payload.total
	title("Divide %d" % _total)
	origin()
	for r: Array in payload.recipients: _keys.append(target_key(r[0]))
	var named := names(_keys)
	var box := list("Recipients")
	for i in _keys.size():
		var least: int = payload.recipients[i][1]
		var share := preload("res://ui/decisions/share_row.tscn").instantiate() as ShareRow
		box.add_child(share)
		share.fill(named[_keys[i]], face_of(_keys[i]), least, avatar_of(_keys[i]))
		var s := share.get_node(^"%Stepper") as Stepper
		s.setup(named[_keys[i]], least, _total, _total if _keys.size() == 1 else least)
		s.changed.connect(func(_v: Variant) -> void: refresh())
		_fields.append(s)
	watch(func() -> void:
		var left: Variant = _left()
		for f in _fields: f.more.disabled = left == null or left <= 0)

## What is still to assign, or null while a field holds no number.
func _left() -> Variant:
	var left := _total
	for f in _fields:
		if f.value == null: return null
		left -= f.value
	return left

func _on_pick(key: String) -> bool:
	var i := _keys.find(key)
	if i < 0: return false
	var left: Variant = _left()
	if left != null and left > 0:
		_fields[i].put(_fields[i].value + 1)
		UiKit.sfx("target", {"gain": 0.6})
	else: fail("Nothing left to assign. Lower another number first.")
	return true

func _share(i: int) -> int: return _fields[i].value if _fields[i].value != null else 0
func _halos() -> Dictionary:
	var out := {}
	for i in _keys.size(): out[_keys[i]] = "selected" if _share(i) > 0 else "target"
	return out
func badges() -> Dictionary:
	var out := {}
	for i in _keys.size(): out[_keys[i]] = _share(i)
	return out
func links() -> Array[Dictionary]:
	var out: Array[Dictionary] = []
	if source: for i in _keys.size(): if _share(i) > 0: out.append({"from": source, "to": _keys[i], "style": "target"})
	return out

func _main() -> Dictionary:
	var left: Variant = _left()
	if left == null: return {"text": "Check the numbers", "ready": false}
	if left > 0: return {"text": "%d left to assign" % left, "ready": false}
	if left < 0: return {"text": "%d too many" % -left, "ready": false}
	return {"text": "Assign %d" % _total, "ready": true}
func _submit() -> void: submit({"submitDivision": {"assignments": range(_keys.size()).map(func(i: int) -> Array: return [payload.recipients[i][0], _fields[i].value])}})
