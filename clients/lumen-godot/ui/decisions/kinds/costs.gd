# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## How a spell is paid for, before its cost is locked in: alternatives, additions, X and symbols.

var _alternative: Variant = null
var _harmonize: Variant = null
var _x: Variant = null
var _added: Selection
var _symbols: Array[int] = []
var _helpers: Array[String] = []
## There is nothing to decide but one extra cost.
var _only := false

func _build() -> void:
	var range_x: Variant = payload.get("xRange")
	_only = not range_x and payload.alternativeCosts.is_empty() and payload.symbolSlots.is_empty() and payload.harmonizeCandidates.is_empty() and payload.additionalCosts.size() == 1
	# The panel starts from the engine's own answer: some casts need one of the other costs.
	var own: Variant = q.get("defaultOnTimeout")
	var start: Dictionary = own.get("configureCosts", {}) if own is Dictionary else {}
	_alternative = start.get("alternative")
	# A cast that was started for another cost has no way back to the regular one.
	var regular := ["Regular cost"] if _alternative == null else []
	var skip := regular.size()
	var ways: int = payload.alternativeCosts.size() + skip if payload.alternativeCosts else 0
	title("Choose X" if range_x and ways < 2 and payload.additionalCosts.is_empty()
		else "Pay the extra cost?" if _only else "How do you want to pay?" if ways > 1 else "Set the cost")
	origin()
	_harmonize = start.get("harmonize")
	_added = Selection.new(range(payload.additionalCosts.size()), 0, payload.additionalCosts.size())
	_added.chosen.assign(start.get("additional", []))
	if ways > 1: _single("Pay with", regular + payload.alternativeCosts.map(func(c: String) -> String: return cost_lines(c)[0]), [], 0 if _alternative == null else _alternative, func(i: int) -> void: _alternative = null if i < skip else i - skip)
	var plain: Array[int] = []
	for i: int in payload.additionalCosts.size():
		var both := cost_lines(payload.additionalCosts[i])
		if both.size() < 2: plain.append(i)
		# "This, or else that" is one choice out of two.
		else:
			_only = false
			_single("Pay with", Array(both), [], 0 if _added.order(i) else 1, func(at: int) -> void: if (at == 0) != (_added.order(i) > 0): _added.toggle(i))
	if plain:
		heading("Add")
		var box := list("Additional costs")
		var rows: Array[OptionRow] = []
		for i in plain:
			var o := option(cost_lines(payload.additionalCosts[i])[0], func() -> void:
				_added.toggle(i)
				refresh())
			o.rich = cost_text(o.label)
			rows.append(row(o))
			box.add_child(rows[-1])
		watch(func() -> void: for n in rows.size(): rows[n].mark(_added.order(plain[n]), false))
	if range_x:
		_x = start.get("x")
		_x_row(range_x[0], range_x[1])
	_symbols.assign(start.get("symbol_options", []))
	_symbols.resize(payload.symbolSlots.size())
	for i: int in payload.symbolSlots.size(): _symbol_row(i, payload.symbolSlots[i])
	if payload.harmonizeCandidates:
		_helpers = keys_of(payload.harmonizeCandidates)
		var named := names(_helpers)
		_single("Help from", ["None"] + _helpers.map(func(k: String) -> String: return named[k]), [""] + _helpers, payload.harmonizeCandidates.find(_harmonize) + 1,
			func(i: int) -> void: _harmonize = payload.harmonizeCandidates[i - 1] if i else null)

## One out of several, as rows that work like a radio group.
func _single(label: String, texts: Array, keys: Array, now: int, take: Callable) -> void:
	heading(label)
	var box := list(label)
	var rows: Array[OptionRow] = []
	var at := [now]
	for i in texts.size():
		var o := option(texts[i], func() -> void:
			at[0] = i
			take.call(i)
			refresh(), keys[i] if keys else "")
		o.rich = cost_text(texts[i]) if keys.is_empty() else texts[i]
		rows.append(row(o))
		box.add_child(rows[-1])
	watch(func() -> void: for i in rows.size(): rows[i].mark(1 if i == at[0] else 0, false))

func _x_row(least: int, most: int) -> void:
	if _x == null: _x = least
	var line := HBoxContainer.new()
	line.alignment = BoxContainer.ALIGNMENT_CENTER
	line.add_theme_constant_override(&"separation", 16)
	line.add_child(UiKit.label("X", &"BigGold"))
	var s := preload("res://ui/parts/stepper.tscn").instantiate() as Stepper
	s.setup("Value of X", least, most, _x)
	s.changed.connect(func(v: Variant) -> void:
		_x = v
		refresh())
	line.add_child(s)
	body.add_child(line)
	s.large()
	line.tree_entered.connect(func() -> void:
		if UiKit.room(line).x > 1000: return
		line.add_theme_constant_override(&"separation", 6)
		s.small())
	if most <= least or most - least > 60 or most - least < 0: return note("From %d to %d" % [least, most]).queue_redraw()
	var slider := HSlider.new()
	slider.max_value = most - least
	slider.step = 1
	slider.custom_minimum_size.y = 36
	slider.accessibility_name = "Value of X"
	slider.value_changed.connect(func(v: float) -> void: s.put(least + int(v)))
	body.add_child(slider)
	watch(func() -> void: if _x != null: slider.set_value_no_signal(_x - least))

func _symbol_row(i: int, choices: Array) -> void:
	var texts := PackedStringArray()
	var images: Array[Texture2D] = []
	var plain := RegEx.create_from_string("^\\{?([^{}\\s]{1,3})\\}?$")
	for c: String in choices:
		var m := plain.search(c)
		texts.append("" if m and UiKit.glyph.is_valid() else cost_text(c))
		images.append(UiKit.symbol(m.get_string(1), 40, frame) if m else null)
	var label := "Symbol %d" % (i + 1)
	var line := HBoxContainer.new()
	var words := UiKit.label(label if payload.symbolSlots.size() > 1 else "Pay with")
	words.size_flags_horizontal = SIZE_EXPAND_FILL
	line.add_child(words)
	var pick := Segments.new().setup(label, texts, range(choices.size()), _symbols[i], [], images)
	for k in choices.size(): pick.buttons[k].accessibility_name = label + ": " + cost_text(choices[k])
	pick.chosen.connect(func(v: int) -> void:
		_symbols[i] = v
		refresh())
	line.add_child(pick)
	body.add_child(line)

func _halos() -> Dictionary:
	var out := {}
	for i in _helpers.size(): out[_helpers[i]] = "selected" if _harmonize != null and _harmonize == payload.harmonizeCandidates[i] else "target"
	return out

func _main() -> Dictionary:
	if not payload.get("xRange"): return {"text": "Confirm cost" if not _only else "Cast with it" if _added.chosen else "Cast without it", "ready": true}
	return {"text": "Enter a value" if _x == null else "X is %d" % _x, "ready": _x != null}
func _submit() -> void:
	submit({"configureCosts": {"alternative": _alternative, "additional": _added.values(), "x": _x, "symbol_options": _symbols, "harmonize": _harmonize}})
