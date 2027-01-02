# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## What a spell or ability is aimed at. The table and the list work together.

class Slot:
	var sel: Selection
	var keys: Array[String] = []
	var groups: Array[Dictionary] = []
	var distinct := false
	var joint := ""
	var metric := ""
	var cap := 0
	var amounts := {}

	func total() -> int:
		var sum := 0
		for i in sel.chosen: sum += int(amounts.get(keys[i], 0))
		return sum
	var previous := ""
	var anchor: Slot

	func hint() -> String:
		match joint:
			"SHARED_CARD_TYPE": return "Choose targets that share a card type."
			"SHARED_PERMANENT_TYPE": return "Choose targets that share a permanent type."
			"SHARED_CREATURE_TYPE": return "Choose targets that share a creature type."
			"SHARED_COLOR": return "Choose targets that share a color."
			"SHARED_NAME": return "Choose targets that share a name."
			"EQUAL_POWER": return "Choose creatures with equal power."
			"EQUAL_TOUGHNESS": return "Choose creatures with equal toughness."
			"EQUAL_MANA_VALUE": return "Choose targets with equal mana value."
			"DIFFERENT_MANA_VALUES": return "Choose targets with different mana values."
		if previous == "DIFFERENT": return "Choose a different target."
		if previous == "OWNED_BY": return "Choose cards owned by the selected player."
		if previous == "CONTROLLED_BY": return "Choose objects controlled by the selected player."
		return "Choose at most one target per opponent." if distinct else "Choose cards from one graveyard."

	func fits(i: int) -> bool:
		if not previous.is_empty():
			if sel.order(i) > 0: return true
			if anchor == null or anchor.sel.chosen.is_empty(): return false
			var first := anchor.keys[anchor.sel.chosen[0]]
			if previous == "DIFFERENT": return first != keys[i]
			for group in groups:
				if group.has(first) and group.has(keys[i]): return true
			return false
		if groups.is_empty() or sel.high == 1 or sel.order(i) > 0: return true
		for group in groups:
			if group.has(keys[i]) and sel.chosen.all(func(j: int) -> bool: return group.has(keys[j]) != distinct): return true
		return false

var _slots: Array[Slot] = []
var _names: Dictionary
var _asked: Array[Slot] = []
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
		slot.distinct = s.get("distinctGroups", false)
		slot.joint = s.get("group", "")
		if s.has("total"):
			slot.metric = str(s.total.metric).replace("_", " ").to_lower()
			slot.cap = int(s.total.max)
			for item: Dictionary in s.total.values:
				slot.amounts[target_key(item.target)] = int(item.value)
		slot.previous = s.get("previous", "")
		if not slot.previous.is_empty() and not _slots.is_empty(): slot.anchor = _slots[-1]
		for targets: Array in s.get("groups", []):
			var group := {}
			for t: Dictionary in targets: group[target_key(t)] = true
			slot.groups.append(group)
		slot.sel = Selection.new(items, s.min, s.max)
		# A copied or redirected spell starts from the targets it already has.
		for t: Dictionary in s.current:
			var i := slot.keys.find(target_key(t))
			if i >= 0 and i not in slot.sel.chosen and slot.sel.chosen.size() < slot.sel.high: slot.sel.chosen.append(i)
		_slots.append(slot)
	# A part of the spell that takes no target this time isn't shown.
	_asked = _slots.filter(func(s: Slot) -> bool: return not s.keys.is_empty() or s.sel.high > 0)
	if _asked.is_empty(): _asked = _slots
	_several = _asked.size() > 1 or _asked.any(func(s: Slot) -> bool: return s.sel.high > 1)
	title("Choose targets" if _several else "Choose a target")
	origin()
	var all: Array[String] = []
	for s in _slots: all.append_array(s.keys)
	_names = names(all)
	for n in _slots.size(): if _slots[n] in _asked: _list(n)
	foldable(all.size())

func _list(n: int) -> void:
	var s := _slots[n]
	var at := _asked.find(s) + 1
	if _several: heading(("Target %d · " % at if _asked.size() > 1 else "") + span(s.sel.low, s.sel.high).to_lower())
	if not s.previous.is_empty() or (not s.groups.is_empty() and s.sel.high > 1): heading(s.hint())
	if not s.metric.is_empty():
		var tally := UiKit.label("", &"Hint", true)
		body.add_child(tally)
		watch(func() -> void:
			tally.text = "Total %s %d of %d" % [s.metric, s.total(), s.cap]
			if s.total() > s.cap: tally.text += " · Over the limit"
		)
	var box := list("Target %d" % at)
	var rows: Array[OptionRow] = []
	for i in s.keys.size():
		var text := str(_names[s.keys[i]])
		if s.amounts.has(s.keys[i]): text += " · " + str(s.amounts[s.keys[i]])
		rows.append(row(option(text, _toggle.bind(n, i), s.keys[i], "person" if s.keys[i].begins_with("PLAYER") else "diamond")))
		box.add_child(rows[-1])
	if rows.is_empty(): box.add_child(UiKit.label("Nothing can be targeted here.", &"Hint", true))
	watch(func() -> void:
		for i in rows.size():
			rows[i].mark(s.sel.order(i), _several)
			rows[i].disabled = not s.fits(i)
	)

func _toggle(n: int, i: int) -> void:
	if not _slots[n].fits(i): return fail(_slots[n].hint())
	var did := _slots[n].sel.toggle(i)
	if did == "full": return fail("That is already the most targets you can choose.")
	if n + 1 < _slots.size() and not _slots[n + 1].previous.is_empty(): _slots[n + 1].sel.chosen.clear()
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
			if i < 0 or hit >= 0 or not s.fits(i): continue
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
		elif s.fits(i): out.get_or_add(s.keys[i], "target")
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
	for s in _slots:
		if not s.metric.is_empty() and s.total() > s.cap:
			return {"text": "Adjust targets", "hint": "The selected total exceeds the limit", "ready": false}
	var all := _chosen()
	if not _slots.all(func(s: Slot) -> bool: return s.sel.complete()): return {"text": "Choose targets" if _several else "Choose a target", "hint": "On the table or in the list", "ready": false}
	if all.is_empty(): return {"text": "No targets", "ready": true}
	return {"text": "Confirm", "hint": _names[all[0]] if all.size() == 1 else "%d targets" % all.size(), "ready": true}
func _submit() -> void: submit({"selectTargets": {"targets": _slots.map(func(s: Slot) -> Array: return s.sel.values())}})
