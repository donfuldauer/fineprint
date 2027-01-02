# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## A number, a color, a creature type or another word from a list.

const SYMBOL: Dictionary[String, String] = {"WHITE": "W", "BLUE": "U", "BLACK": "B", "RED": "R", "GREEN": "G", "COLORLESS": "C", "W": "W", "U": "U", "B": "B", "R": "R", "G": "G", "C": "C"}

var _number := false
var _value: Variant

func _build() -> void:
	var type: String = payload.optionType
	title("Choose a number" if type.to_lower() in ["number", "value"] else "Choose " + ("an " if type.left(1).to_lower() in ["a", "e", "i", "o", "u"] else "a ") + UiKit.words(type).to_lower())
	origin()
	if payload.get("allowed") == null: return _numbers()
	var allowed: Array = payload.allowed
	var colors := not allowed.is_empty() and allowed.all(func(t: String) -> bool: return t.to_upper() in SYMBOL)
	var box: Container = list(UiKit.words(type))
	if colors:
		var line := HBoxContainer.new()
		line.add_theme_constant_override(&"separation", 0)
		box.add_child(line)
		box = line
	# No loaded card has a kind without a word of its own. It stays out of the list.
	var nameless := RegEx.create_from_string("^[A-Z][a-z]+\\d{3}$")
	var named := allowed.filter(func(t: String) -> bool: return t in ctx.kinds or nameless.search(t) == null)
	if named: allowed = named
	var spoken := func(t: String) -> String: return ctx.kinds.get(t, t)
	# Words of the cards stand where the alphabet puts them.
	if allowed.any(func(t: String) -> bool: return t in ctx.kinds):
		allowed = allowed.duplicate()
		allowed.sort_custom(func(a: String, b: String) -> bool: return (spoken.call(a) as String).naturalnocasecmp_to(spoken.call(b)) < 0)
	var nodes: Array[Control] = []
	var engine_word := RegEx.create_from_string("^[A-Z_]+$")
	for text: String in allowed:
		var run := submit.bind({"submitChoiceValue": {"value": {"text": text}}})
		var listed := CardReading.card_option(text)
		var shown: CardFace = ctx.card.call(listed.id) if listed and ctx.card.is_valid() else null
		if shown:
			var o := option(listed.name, run)
			o.sub = listed.about
			o.face = shown
			nodes.append(row(o))
		elif colors: nodes.append(_swatch(text, run))
		else: nodes.append(row(option(UiKit.words(text) if engine_word.search(text) else spoken.call(text), run, "", "diamond")))
		box.add_child(nodes[-1])
	if nodes.size() > 8: search("Search options", "Search %d options" % nodes.size(), nodes, allowed.map(spoken))

func _numbers() -> void:
	_number = true
	_value = low
	note("From %d to %d" % [low, high])
	var s := preload("res://ui/parts/stepper.tscn").instantiate() as Stepper
	s.size_flags_horizontal = SIZE_SHRINK_CENTER
	body.add_child(s)
	s.setup("Value", low, high, low)
	s.large()
	s.changed.connect(func(v: Variant) -> void:
		_value = v
		refresh())

func _swatch(text: String, run: Callable) -> UiButton:
	var b := UiButton.make("", run, &"Flat")
	b.size_flags_horizontal = SIZE_EXPAND_FILL
	b.grow = 1.1
	b.named(UiKit.words(text))
	var column := VBoxContainer.new()
	var gem := TextureRect.new()
	gem.expand_mode = TextureRect.EXPAND_IGNORE_SIZE
	gem.stretch_mode = TextureRect.STRETCH_KEEP_ASPECT_CENTERED
	gem.custom_minimum_size = Vector2(30, 40)
	gem.texture = UiKit.symbol(SYMBOL[text.to_upper()], 40, frame)
	column.add_child(gem)
	var words := UiKit.label(UiKit.words(text), &"Caption")
	words.horizontal_alignment = HORIZONTAL_ALIGNMENT_CENTER
	column.add_child(words)
	b.add_child(column)
	return b

func _main() -> Dictionary: return {"text": "Enter a value" if _value == null else "Choose %d" % _value, "ready": _value != null} if _number else {}
func _submit() -> void: submit({"submitChoiceValue": {"value": {"number": _value}}})
