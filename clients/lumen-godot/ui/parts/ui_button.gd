# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name UiButton
extends Button
## A button that answers with sound and a little movement. With a container as its first child it
## takes the size of that content, so whole rows and cards can be buttons.

## Icon by name from ui/icons.
@export var symbol := "": set = _set_symbol
@export var symbol_size := 18: set = _set_symbol_size
@export var sfx := "ui.click"
@export var hover_sfx := "ui.hover"
## Scale under the pointer.
@export var grow := 1.0
## Smallest size when content decides.
@export var least := Vector2.ZERO: set = _set_least

var _tween: Tween
var _content: Container

func _init() -> void:
	mouse_default_cursor_shape = CURSOR_POINTING_HAND

func _ready() -> void:
	_set_symbol(symbol)
	for child in get_children():
		if child is GlassPanel: continue
		_content = child as Container
		break
	if _content:
		_content.set_anchors_preset(PRESET_FULL_RECT)
		_content.minimum_size_changed.connect(_fit)
		_through(_content)
	_fit()
	if Engine.is_editor_hint(): return
	mouse_entered.connect(_hover.bind(true))
	mouse_exited.connect(_hover.bind(false))
	button_down.connect(_move.bind(0.97))
	button_up.connect(func() -> void: _move(grow if is_hovered() else 1.0))
	focus_entered.connect(func() -> void: if UiKit.by_keyboard: UiKit.sfx(hover_sfx, {"gain": 0.5}))

func _pressed() -> void:
	if sfx: UiKit.sfx(sfx)
	# After a mouse click Space should confirm, not press the same button again.
	if not UiKit.by_keyboard and has_focus(): release_focus.call_deferred()

## Name for screen readers, and the tooltip of a button without text.
func named(label: String, tip := false) -> UiButton:
	accessibility_name = label
	if tip: tooltip_text = label
	return self

func _hover(on: bool) -> void:
	if on and not disabled: UiKit.sfx(hover_sfx, {"gain": 0.5})
	if not button_pressed or toggle_mode: _move(grow if on and not disabled else 1.0)

func _move(to: float) -> void:
	if UiKit.still or (grow == 1.0 and to == 1.0 and not offset_transform_enabled): return
	offset_transform_enabled = true
	offset_transform_pivot_ratio = Vector2(0.5, 0.5)
	if _tween: _tween.kill()
	_tween = create_tween().set_trans(Tween.TRANS_BACK).set_ease(Tween.EASE_OUT)
	_tween.tween_property(self, ^"offset_transform_scale", Vector2.ONE * to, 0.22)

## Content never takes the pointer from the button. Buttons inside keep theirs.
func _through(node: Node) -> void:
	if node is Control and not node is BaseButton: (node as Control).mouse_filter = MOUSE_FILTER_IGNORE
	if not node is BaseButton: for child in node.get_children(): _through(child)

func _fit() -> void:
	var finger := UiKit.finger(self)
	var small := least.max(Vector2(finger if least.x > 0 else 0.0, finger))
	if _content == null:
		custom_minimum_size = small
		return
	var box := get_theme_stylebox(&"normal")
	var at := Vector2(box.get_margin(SIDE_LEFT), box.get_margin(SIDE_TOP))
	var end := Vector2(box.get_margin(SIDE_RIGHT), box.get_margin(SIDE_BOTTOM))
	_content.offset_left = at.x
	_content.offset_top = at.y
	_content.offset_right = -end.x
	_content.offset_bottom = -end.y
	custom_minimum_size = (_content.get_combined_minimum_size() + at + end).max(small)

func _notification(what: int) -> void:
	if what == NOTIFICATION_THEME_CHANGED: _fit()
	elif what == NOTIFICATION_DRAW and _content: _content.modulate.a = 0.45 if disabled else 1.0

func _set_symbol(v: String) -> void:
	symbol = v
	if v: icon = UiKit.icon(v, symbol_size)
func _set_symbol_size(v: int) -> void:
	symbol_size = v
	_set_symbol(symbol)
func _set_least(v: Vector2) -> void:
	least = v
	_fit()

## A finished button in one line.
static func make(label: String, run: Callable, style: StringName = &"Button", icon_name := "") -> UiButton:
	var b := UiButton.new()
	b.theme_type_variation = style
	b.text = label
	b.symbol = icon_name
	b.least = Vector2(0, 36)
	b.accessibility_name = label
	b.pressed.connect(run)
	return b

## A round button with an icon, a name for screen readers and a tooltip.
static func tool(icon_name: String, label: String, run: Callable, small := false) -> UiButton:
	var b := UiButton.new()
	b.theme_type_variation = &"RoundButton"
	b.symbol_size = 16 if small else 19
	b.symbol = icon_name
	b.icon_alignment = HORIZONTAL_ALIGNMENT_CENTER
	b.grow = 1.06
	b.least = Vector2.ONE * (36 if small else 38.4)
	b.size_flags_horizontal = SIZE_SHRINK_CENTER
	b.size_flags_vertical = SIZE_SHRINK_CENTER
	b.pressed.connect(run)
	return b.named(label, true)
