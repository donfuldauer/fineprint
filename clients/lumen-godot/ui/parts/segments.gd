# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name Segments
extends PanelContainer
## A choice of one, as a pill with parts. Left and right change it, up and down leave it.

signal chosen(value: Variant)

@export var label := ""
@export var texts := PackedStringArray()
## Icon names, or empty.
@export var symbols := PackedStringArray()
## What `chosen` reports for each text. The text itself when empty.
@export var values: Array = []
## Lets the parts wrap into several lines on a narrow screen.
@export var wrap := false

var value: Variant: set = _set_value
var buttons: Array[UiButton] = []
var _group := ButtonGroup.new()

func _init() -> void: theme_type_variation = &"SegmentsBox"
func _ready() -> void:
	if texts and buttons.is_empty(): build()
	(get_parent() as Control).resized.connect(_fit)
	_fit()

## A row that may wrap is as wide as its parts, or as its parent. An expanding one gets its width anyway.
func _fit() -> void:
	if not wrap or size_flags_horizontal & SIZE_EXPAND or buttons.is_empty() or not is_inside_tree(): return
	var wide := buttons.reduce(func(sum: float, b: UiButton) -> float: return sum + b.get_combined_minimum_size().x + 3.0, 0.0) as float
	var box := get_theme_stylebox(&"panel")
	custom_minimum_size.x = clampf((get_parent() as Control).size.x, 0.0, ceilf(wide) + box.get_minimum_size().x)

## Fills it from code. `images` may hold textures, for example mana symbols.
func setup(name_: String, texts_: PackedStringArray, values_: Array, now: Variant, symbols_ := PackedStringArray(), images: Array[Texture2D] = []) -> Segments:
	label = name_
	texts = texts_
	values = values_
	symbols = symbols_
	build(images)
	value = now
	return self

func build(images: Array[Texture2D] = []) -> void:
	for child in get_children(): child.free()
	buttons.clear()
	accessibility_name = label
	var row: Container = HFlowContainer.new() if wrap else HBoxContainer.new()
	row.add_theme_constant_override(&"separation", 3)
	row.add_theme_constant_override(&"h_separation", 3)
	row.add_theme_constant_override(&"v_separation", 3)
	add_child(row, false, INTERNAL_MODE_FRONT if Engine.is_editor_hint() else INTERNAL_MODE_DISABLED)
	for i in texts.size():
		var b := UiButton.new()
		b.theme_type_variation = &"Segment"
		b.toggle_mode = true
		b.button_group = _group
		b.text = texts[i]
		b.sfx = "ui.toggle"
		b.symbol_size = 17
		if i < symbols.size() and symbols[i]: _beside(b, UiIcon.new(symbols[i], 17), true)
		elif i < images.size() and images[i]:
			var image := TextureRect.new()
			image.texture = images[i]
			image.expand_mode = TextureRect.EXPAND_IGNORE_SIZE
			image.stretch_mode = TextureRect.STRETCH_KEEP_ASPECT_CENTERED
			image.custom_minimum_size = images[i].get_size().min(Vector2(20, 20))
			_beside(b, image, false)
		b.size_flags_horizontal = SIZE_EXPAND_FILL
		b.least = Vector2(0, 30)
		b.accessibility_name = label + ": " + texts[i]
		b.pressed.connect(_choose.bind(i))
		b.gui_input.connect(_keys.bind(i))
		buttons.append(b)
		row.add_child(b)
	if is_inside_tree(): _fit()

## An icon that stays beside its word in a wide button, where Godot would put it at the edge.
func _beside(b: UiButton, picture: Control, tinted: bool) -> void:
	var row := HBoxContainer.new()
	row.alignment = BoxContainer.ALIGNMENT_CENTER
	row.add_theme_constant_override(&"separation", 6)
	row.add_child(picture)
	var word := UiKit.label(b.text, &"SegmentText")
	word.visible = b.text != ""
	row.add_child(word)
	b.text = ""
	b.add_child(row)
	b.draw.connect(func() -> void:
		word.modulate = b.get_theme_color(&"font_hover_pressed_color" if b.button_pressed else &"font_hover_color" if b.is_hovered() else &"font_color")
		if tinted: picture.modulate = word.modulate)

func _choose(i: int) -> void:
	value = _value_of(i)
	chosen.emit(value)

func _keys(event: InputEvent, i: int) -> void:
	var step := 1 if event.is_action_pressed(&"ui_right", true) else -1 if event.is_action_pressed(&"ui_left", true) else 0
	if step == 0 or i + step < 0 or i + step >= buttons.size() or buttons[i + step].disabled: return
	accept_event()
	buttons[i + step].grab_focus()
	UiKit.sfx("ui.toggle")
	_choose(i + step)

func _value_of(i: int) -> Variant: return values[i] if i < values.size() else texts[i]

func _set_value(v: Variant) -> void:
	value = v
	for i in buttons.size():
		var on: bool = typeof(_value_of(i)) == typeof(v) and _value_of(i) == v
		buttons[i].set_pressed_no_signal(on)
		buttons[i].focus_mode = FOCUS_ALL if on or v == null else FOCUS_CLICK
	if not buttons.is_empty() and not buttons.any(func(b: UiButton) -> bool: return b.focus_mode == FOCUS_ALL): buttons[0].focus_mode = FOCUS_ALL

func enable(on: bool) -> void:
	modulate.a = 1.0 if on else 0.3
	for b in buttons: b.disabled = not on
