# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name WallTile
extends UiButton
## A card in the deck builder's collection. The wall moves a few of them around instead of making one for
## each card, and lets the card be painted once the scrolling rests.

signal inspected

var entry: DeckCatalog.Entry
## Place in the results.
var index := -1
var _name: Label
var _picture: CardPicture
var _badge: PanelContainer
var _rule: PanelContainer
var _unread: UiIcon
var _look: UiButton

func _init() -> void:
	super()
	theme_type_variation = &"Flat"
	mouse_filter = MOUSE_FILTER_PASS
	hover_sfx = ""
	_name = UiKit.label("", &"Hint", true)
	_name.set_anchors_and_offsets_preset(PRESET_FULL_RECT, PRESET_MODE_MINSIZE, 10)
	_name.horizontal_alignment = HORIZONTAL_ALIGNMENT_CENTER
	_name.vertical_alignment = VERTICAL_ALIGNMENT_CENTER
	_name.clip_text = true
	add_child(_name)
	_badge = _tag(&"Gold", PRESET_TOP_RIGHT, Vector2(6, -8))
	_rule = _tag(&"Loss", PRESET_CENTER_BOTTOM, Vector2(0, -10))
	_unread = UiIcon.new("warning", 18)
	_unread.modulate = UiKit.color(&"note")
	_unread.tooltip_text = "Some lines of this card do nothing yet"
	_unread.mouse_filter = MOUSE_FILTER_PASS
	_unread.set_anchors_and_offsets_preset(PRESET_BOTTOM_LEFT, PRESET_MODE_MINSIZE, 8)
	add_child(_unread)
	_look = UiButton.tool("search", "View", func() -> void: inspected.emit(), true)
	_look.focus_mode = FOCUS_NONE
	_look.mouse_filter = MOUSE_FILTER_PASS
	_look.set_anchors_and_offsets_preset(PRESET_BOTTOM_RIGHT, PRESET_MODE_MINSIZE, 6)
	_look.grow_horizontal = GROW_DIRECTION_BEGIN
	_look.grow_vertical = GROW_DIRECTION_BEGIN
	add_child(_look)
	mouse_entered.connect(func() -> void: _look.show())
	mouse_exited.connect(func() -> void: _look.visible = UiKit.touch)

func _tag(style: StringName, corner: LayoutPreset, offset: Vector2) -> PanelContainer:
	var out := PanelContainer.new()
	out.theme_type_variation = &"BuilderTag"
	out.mouse_filter = MOUSE_FILTER_IGNORE
	out.add_child(UiKit.label("", style))
	out.set_anchors_preset(corner)
	out.grow_horizontal = GROW_DIRECTION_BEGIN if corner == PRESET_TOP_RIGHT else GROW_DIRECTION_BOTH
	out.grow_vertical = GROW_DIRECTION_END if corner == PRESET_TOP_RIGHT else GROW_DIRECTION_BEGIN
	out.position = offset
	out.offset_left = offset.x
	out.offset_right = offset.x
	out.offset_top = offset.y
	out.offset_bottom = offset.y
	add_child(out)
	return out

## The wall decides about the size.
func _fit() -> void: pass

func show_entry(card: DeckCatalog.Entry, place: int) -> void:
	index = place
	if card == entry: return
	entry = card
	_name.text = DeckCatalog.front_name(card.face.name)
	_look.named("View " + card.face.name, true)
	_look.visible = UiKit.touch
	if _picture:
		_picture.queue_free()
		_picture = null

func wake() -> void:
	if _picture: return
	_picture = CardPicture.new(entry.face)
	_picture.set_anchors_preset(PRESET_FULL_RECT)
	add_child(_picture)
	move_child(_picture, 1)

## `count` in words, or "". `rule` says why the format refuses the card.
func mark(label: String, count: String, rule: String, unread: bool) -> void:
	named(label)
	(_badge.get_child(0) as Label).text = count
	_badge.visible = count != ""
	(_rule.get_child(0) as Label).text = rule
	_rule.visible = rule != ""
	_unread.visible = unread
	accessibility_description = ", ".join(Array([count + " in the deck" if count else "", rule, "Not fully read" if unread else ""]).filter(func(s: String) -> bool: return s != ""))

func _gui_input(event: InputEvent) -> void:
	var click := event as InputEventMouseButton
	if click and click.pressed and click.button_index == MOUSE_BUTTON_RIGHT:
		accept_event()
		inspected.emit()
