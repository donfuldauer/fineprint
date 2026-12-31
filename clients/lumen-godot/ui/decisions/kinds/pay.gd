# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## Pays a locked cost: by itself, or with chosen sources and methods.

var _mana: Selection
var _mana_keys: Array[String] = []
var _methods: Array[Selection] = []
## A price without mana, such as "Discard a card", or "".
var _deed := ""

func _build() -> void:
	var declinable: bool = payload.get("optional", false)
	var total: String = payload.lockedTotal
	var price := cost_text(total.trim_prefix("{0}, "))
	if total.begins_with("{0}, "): _deed = CardReading.upper(price)
	if price.begins_with("{"):
		title("Pay")
		part("TitleRow").add_child(UiKit.rich(price + ("?" if declinable else ""), &"RichTitle", 22, true))
	else: title(CardReading.upper(price) + ("?" if declinable else ""))
	origin(declinable)
	for m: Array in payload.methods: _methods.append(Selection.new(m[1], 0, m[1].size()))
	var sources: Array = [] if _deed else payload.manaAbilities
	_mana = Selection.new(sources, 0, sources.size())
	for m: Array in sources: _mana_keys.append(object_key(m[0]))
	var all := _mana_keys.duplicate()
	for m in _methods: all.append_array(keys_of(m.items))
	var named := names(all)
	for m in _methods.size():
		heading(cost_text(payload.methods[m][0]))
		var keys := keys_of(_methods[m].items)
		_rows(list(cost_text(payload.methods[m][0])), keys.map(func(k: String) -> Option: return option(named[k], Callable(), k)), _methods[m], false)
	if _mana_keys:
		heading("Mana sources, in order")
		var options := []
		for i in _mana_keys.size():
			options.append(option(named[_mana_keys[i]], Callable(), _mana_keys[i]))
			options[i].sub = ctx.ability.call(_mana_keys[i], payload.manaAbilities[i][1])
		_rows(list("Mana sources"), options, _mana, true)
		var clear := extra("Clear", func() -> void:
			_mana.chosen.clear()
			refresh())
		watch(func() -> void: clear.visible = not _mana.chosen.is_empty())
	# The shown taps are the main button. Without them the engine finds its own.
	if (payload.autoPay or ctx.preview) and not _deed:
		var other := extra("", func() -> void: submit(_manual() if _uses_preview() or _uses_auto() else ctx.preview.answer if ctx.preview else _auto()))
		watch(func() -> void: other.text = "Use mana pool only" if _uses_preview() or _uses_auto() else "Pay for me")
	if ctx.preview and ctx.preview.sources:
		var taps := names(ctx.preview.sources)
		var words := note("Taps " + ", ".join(ctx.preview.sources.map(func(k: String) -> String: return taps[k])) + ".")
		watch(func() -> void: words.visible = _picked() == 0)
	if declinable: extra("Decline", submit.bind("declineOptionalPayment"), "ui.back")
	if payload.get("cancellable", false) and not ctx.cancel.is_valid(): extra("Cancel", submit.bind("cancelAndRollback"), "ui.back")
	foldable(all.size())

func _rows(box: Container, options: Array, sel: Selection, mana: bool) -> void:
	var rows: Array[OptionRow] = []
	for i in options.size():
		(options[i] as Option).press = func() -> void:
			sel.toggle(i)
			if mana: UiKit.sfx("card.tap", {"gain": 0.6})
			refresh()
		rows.append(row(options[i]))
		box.add_child(rows[-1])
	watch(func() -> void: for i in rows.size(): rows[i].mark(sel.order(i), mana))

func _picked() -> int: return _methods.reduce(func(n: int, s: Selection) -> int: return n + s.chosen.size(), _mana.chosen.size())
func _uses_preview() -> bool: return not ctx.preview.is_empty() and _picked() == 0
func _uses_auto() -> bool: return payload.autoPay and _picked() == 0
func _auto() -> Dictionary: return {"payCosts": {"auto_pay": true, "methods": [], "mana_abilities": []}}
func _manual() -> Dictionary:
	var used := []
	for m in _methods.size(): if _methods[m].chosen: used.append([m, _methods[m].values()])
	return {"payCosts": {"auto_pay": false, "methods": used, "mana_abilities": _mana.values()}}

func _on_pick(key: String) -> bool:
	var at := range(_mana_keys.size()).filter(func(i: int) -> bool: return _mana_keys[i] == key)
	if at:
		# Repeated clicks walk through the abilities of one source, then let go of it.
		var now := at.find_custom(func(i: int) -> bool: return _mana.order(i) > 0)
		if now >= 0: _mana.toggle(at[now])
		if now + 1 < at.size(): _mana.toggle(at[now + 1])
		UiKit.sfx("card.tap", {"gain": 0.6})
		refresh()
		return true
	for m in _methods:
		var i := keys_of(m.items).find(key)
		if i < 0: continue
		m.toggle(i)
		refresh()
		return true
	return false

func _halos() -> Dictionary:
	var out := {}
	if ctx.preview and _picked() == 0: for key: String in ctx.preview.sources: out[key] = "target"
	for sel: Selection in [_mana] + _methods:
		var keys := _mana_keys if sel == _mana else keys_of(sel.items)
		for i in keys.size():
			if sel.order(i): out[keys[i]] = "selected"
			else: out.get_or_add(keys[i], "playable")
	return out
func badges() -> Dictionary:
	var out := {}
	for n in _mana.chosen.size(): out[_mana_keys[_mana.chosen[n]]] = n + 1
	return out

func _main() -> Dictionary:
	if _deed and (_uses_preview() or _uses_auto()): return {"text": _deed, "ready": true}
	if _uses_preview(): return {"text": "Pay", "hint": "Taps " + UiKit.plural(ctx.preview.sources.size(), "source") if ctx.preview.sources else "", "ready": true}
	if _uses_auto(): return {"text": "Pay for me", "hint": "Taps the sources for you", "ready": true}
	return {"text": "Pay", "hint": UiKit.plural(_picked(), "source") + " chosen" if _picked() else "From your mana pool", "ready": true}
func _submit() -> void: submit(ctx.preview.answer if _uses_preview() else _auto() if _uses_auto() else _manual())
