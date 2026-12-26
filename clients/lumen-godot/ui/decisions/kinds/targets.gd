# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## What a spell or ability is aimed at. The table and the list work together.

class Slot:
	var sel: Selection
	var keys: Array[String] = []

var _slots: Array[Slot] = []
var _names: Dictionary
var _several := false

func _build() -> void:
	var keep: bool = payload.get("mayKeepIllegal", false)
	for s: Dictionary in payload.slots:
		var slot := Slot.new()
		var items := []
		for t: Dictionary in (s.legal + s.current if keep else s.legal):
			if target_key(t) in slot.keys: continue
			slot.keys.append(target_key(t))
			items.append(t)
		slot.sel = Selection.new(items, s.min, s.max)
		# A copied or redirected spell starts from the targets it already has.
		for t: Dictionary in s.current:
			var i := slot.keys.find(target_key(t))
			if i >= 0 and i not in slot.sel.chosen and slot.sel.chosen.size() < slot.sel.high: slot.sel.chosen.append(i)
		_slots.append(slot)
	_several = _slots.size() > 1 or _slots.any(func(s: Slot) -> bool: return s.sel.high > 1)
	title("Choose targets" if _several else "Choose a target")
	origin()
	var all: Array[String] = []
	for s in _slots: all.append_array(s.keys)
	_names = names(all)
	for n in _slots.size(): _list(n)
	foldable(all.size())

func _list(n: int) -> void:
	var s := _slots[n]
	if _several: heading(("Target %d · " % (n + 1) if _slots.size() > 1 else "") + span(s.sel.low, s.sel.high).to_lower())
	var box := list("Target %d" % (n + 1))
	var rows: Array[OptionRow] = []
	for i in s.keys.size():
		rows.append(row(option(_names[s.keys[i]], _toggle.bind(n, i), s.keys[i], "person" if s.keys[i].begins_with("PLAYER") else "diamond")))
		box.add_child(rows[-1])
	if rows.is_empty(): box.add_child(UiKit.label("Nothing can be targeted here.", &"Hint", true))
	watch(func() -> void: for i in rows.size(): rows[i].mark(s.sel.order(i), _several))

func _toggle(n: int, i: int) -> void:
	var did := _slots[n].sel.toggle(i)
	if did == "full": return fail("That is already the most targets you can choose.")
	say(("Targeting " if did == "added" else "No longer targeting ") + _names[_slots[n].keys[i]])
	UiKit.sfx("target", {"gain": 0.7})
	refresh()

func _on_pick(key: String) -> bool:
	# Undo first, then the first slot with room, then a single-target slot that can switch.
	var hit := -1
	for rank in 3:
		for n in _slots.size():
			var s := _slots[n]
			var i := s.keys.find(key)
			if i < 0 or hit >= 0: continue
			if rank == 2 or (s.sel.order(i) > 0 if rank == 0 else s.sel.chosen.size() < s.sel.high): hit = n
	if hit < 0: return false
	_toggle(hit, _slots[hit].keys.find(key))
	return true

func _chosen() -> Array[String]:
	var out: Array[String] = []
	for s in _slots: for i in s.sel.chosen: out.append(s.keys[i])
	return out

func _halos() -> Dictionary:
	var out := {}
	for s in _slots: for i in s.keys.size():
		if s.sel.order(i): out[s.keys[i]] = "selected"
		else: out.get_or_add(s.keys[i], "target")
	return out
func badges() -> Dictionary:
	var out := {}
	if _several: for k in _chosen(): out[k] = out.size() + 1
	return out
func links() -> Array[Dictionary]:
	var out: Array[Dictionary] = []
	if source: for k in _chosen(): out.append({"from": source, "to": k, "style": "target"})
	return out

func _main() -> Dictionary:
	var all := _chosen()
	if not _slots.all(func(s: Slot) -> bool: return s.sel.complete()): return {"text": "Choose targets" if _several else "Choose a target", "hint": "On the table or in the list", "ready": false}
	if all.is_empty(): return {"text": "No targets", "ready": true}
	return {"text": "Confirm", "hint": _names[all[0]] if all.size() == 1 else "%d targets" % all.size(), "ready": true}
func _submit() -> void: submit({"selectTargets": {"targets": _slots.map(func(s: Slot) -> Array: return s.sel.values())}})
