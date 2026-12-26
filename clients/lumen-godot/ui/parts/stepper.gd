# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Stepper
extends HBoxContainer
## A whole number with buttons. All values are integers, so large ones stay exact.

## Null while the text is no valid number.
signal changed(value: Variant)

var value: Variant = 0
var low := 0
var high := 0

var less: UiButton:
	get: return %Less
var more: UiButton:
	get: return %More
var field: LineEdit:
	get: return %Field

func setup(label: String, min_value: int, max_value: int, start: int) -> Stepper:
	low = min_value
	high = max_value
	field.accessibility_name = label
	field.accessibility_description = "From %d to %d" % [low, high]
	less.named("Less: " + label)
	more.named("More: " + label)
	put(start, true)
	return self

func _fit() -> void: field.custom_minimum_size.y = maxf(field.custom_minimum_size.y, UiKit.finger(self))
func _notification(what: int) -> void: if what == NOTIFICATION_THEME_CHANGED and is_node_ready(): _fit()

func _ready() -> void:
	_fit()
	less.pressed.connect(nudge.bind(-1))
	more.pressed.connect(nudge.bind(1))
	field.text_changed.connect(_typed)
	field.gui_input.connect(func(event: InputEvent) -> void:
		var by := 1 if event.is_action_pressed(&"ui_up", true) else -1 if event.is_action_pressed(&"ui_down", true) else 0
		if by and event is InputEventKey:
			nudge(by)
			field.accept_event())

func put(v: int, quiet := false) -> void:
	value = v
	field.text = str(v)
	_paint()
	if not quiet: changed.emit(value)

func nudge(by: int) -> void:
	var now: int = value if value != null else low
	# Compared before adding, so the largest integers cannot wrap around.
	put(clampi(now + by, low, high) if (now < high if by > 0 else now > low) else now)

## Fits the narrow panels of small windows.
func small() -> void:
	field.custom_minimum_size.x = 36
	add_theme_constant_override(&"separation", 4)

static func parse(text: String) -> Variant:
	var t := text.strip_edges()
	if not t.is_valid_int(): return null
	var v := t.to_int()
	# Text that does not survive the trip was too large for an integer.
	return v if str(v) == str(t.trim_prefix("+")) or t.trim_prefix("-").lstrip("0") == str(v).trim_prefix("-") or v == 0 and t.trim_prefix("-").lstrip("0") == "" else null

func _typed(text: String) -> void:
	var v: Variant = parse(text)
	value = v if v != null and v >= low and v <= high else null
	_paint()
	changed.emit(value)

func _paint() -> void:
	less.disabled = value != null and value <= low
	more.disabled = value != null and value >= high
	field.modulate = Color.WHITE if value != null else Color(1.4, 0.75, 0.65)

## For a number that is the whole choice.
func large() -> void:
	field.custom_minimum_size = Vector2(80, 46)
	field.add_theme_font_size_override(&"font_size", 26)
