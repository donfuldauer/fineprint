# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name DeckRow
extends MarginContainer
## One line of a deck list: number, name and cost. The tools appear under the pointer or the focus. The
## deck builder and the pause between two games share it.

signal inspected

const HEIGHT := 31.0
const SYMBOL := 15.0

var id := ""
var face: CardFace
var button := UiButton.new()
var _count := 0
var _title := ""
## [icon, color, words] between the name and the cost.
var _marks: Array[Array] = []
## A short remark in front of the cost, for example "+1".
var _note := ""
## The list of drawing orders does not keep a picture alive.
var _pictures: Array[Texture2D] = []
var _tools: PanelContainer
var _make_tools: Callable

## `label` says what a click does. `tools` is func() -> Array[UiButton].
func fill(card_id: String, card: CardFace, count: int, label: String, run: Callable, tools := Callable(), marks: Array[Array] = [], note := "") -> DeckRow:
	id = card_id
	face = card
	_count = count
	_title = DeckCatalog.front_name(card.name) if card else card_id.left(80)
	_marks = marks
	_note = note
	_make_tools = tools
	button.named(label)
	button.pressed.connect(run)
	return self

func _init() -> void:
	mouse_filter = MOUSE_FILTER_PASS
	button.theme_type_variation = &"Flat"
	button.mouse_filter = MOUSE_FILTER_PASS
	button.least = Vector2(0, HEIGHT)
	button.hover_sfx = ""
	button.draw.connect(_paint)
	button.focus_entered.connect(_offer)
	add_child(button)
	mouse_entered.connect(_offer)
	mouse_exited.connect(_withdraw)

func _gui_input(event: InputEvent) -> void:
	var click := event as InputEventMouseButton
	if click and click.pressed and click.button_index == MOUSE_BUTTON_RIGHT and face:
		accept_event()
		inspected.emit()

func _ready() -> void: if UiKit.touch: _offer()

func _offer() -> void:
	button.queue_redraw()
	if not _make_tools.is_valid(): return
	if _tools == null:
		_tools = PanelContainer.new()
		_tools.theme_type_variation = &"BuilderTools"
		_tools.size_flags_horizontal = SIZE_SHRINK_END
		var line := HBoxContainer.new()
		line.add_theme_constant_override(&"separation", 3)
		_tools.add_child(line)
		for tool: UiButton in _make_tools.call():
			tool.symbol_size = 14
			tool.least = Vector2(26, 26)
			tool.mouse_filter = MOUSE_FILTER_PASS
			tool.focus_exited.connect(_withdraw)
			line.add_child(tool)
		button.focus_exited.connect(_withdraw)
		add_child(_tools)
	_tools.show()

func _withdraw() -> void:
	button.queue_redraw()
	if _tools == null or UiKit.touch: return
	# The focus may be on its way to one of the tools.
	await get_tree().process_frame
	if not is_inside_tree(): return
	var focus := get_viewport().gui_get_focus_owner()
	var inside := focus != null and is_ancestor_of(focus) and UiKit.by_keyboard
	if not inside and not Rect2(Vector2.ZERO, size).has_point(get_local_mouse_position()): _tools.hide()

func _paint() -> void:
	var colors := face.shown_colors() if face else PackedStringArray()
	var hue := UiKit.hue(PackedStringArray(Array(colors).filter(func(c: String) -> bool: return c != "C")))
	var lit := button.is_hovered() or button.has_focus()
	var box := StyleBoxFlat.new()
	box.bg_color = Color(hue, 0.26 if lit else 0.13)
	box.set_corner_radius_all(5)
	box.border_width_left = 3
	box.border_color = Color(hue, 0.9)
	button.draw_style_box(box, Rect2(Vector2.ZERO, button.size))
	var right := button.size.x - 8.0
	_pictures.clear()
	if face and face.cost:
		var symbols := DeckCatalog.symbols(DeckCatalog.front_name(face.cost))
		for i in range(symbols.size() - 1, -1, -1):
			right -= SYMBOL
			var picture := UiKit.symbol(symbols[i], int(SYMBOL), button)
			if picture: _pictures.append(picture)
			if picture: button.draw_texture_rect(picture, Rect2(right, (button.size.y - SYMBOL) * 0.5, SYMBOL, SYMBOL), false)
			else: right = _word(symbols[i], right + SYMBOL, UiKit.color(&"dim"), true)
			right -= 1.5
		right -= 5.0
	if _note: right = _word(_note, right, UiKit.color(&"note"), true) - 6.0
	for mark in _marks:
		right -= 15.0
		button.draw_texture_rect(UiKit.icon(mark[0], 15), Rect2(right, (button.size.y - 15.0) * 0.5, 15, 15), false, mark[1])
		right -= 5.0
	_word(str(_count), 29.0, UiKit.color(&"gold_hi"), true)
	_word(_title, 38.0, UiKit.color(&"ink"), false, right - 38.0)

## Writes one line, with its left or its right end at `x`. Answers the other end.
func _word(text: String, x: float, color: Color, at_end: bool, room := 0.0) -> float:
	var line := TextLine.new()
	line.add_string(text, get_theme_font(&"font", &"Strong" if at_end else &"Label"), 14)
	if room > 0:
		line.width = room
		line.text_overrun_behavior = TextServer.OVERRUN_TRIM_ELLIPSIS
	var extent := line.get_size()
	var left := x - extent.x if at_end else x
	line.draw(button.get_canvas_item(), Vector2(left, (button.size.y - extent.y) * 0.5), color)
	return left if at_end else x + extent.x
