# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PlaceCard
extends VBoxContainer
## A card that is put into an order, or into one of several places.

signal sent(lane: int)

var picture: CardPicture
var _go: Array[UiButton] = []

func fill(label: String, face: CardFace, places: PackedStringArray, full_names: PackedStringArray) -> PlaceCard:
	accessibility_name = label
	picture = CardPicture.new(face, 140)
	picture.shadow = 0.4
	(%Slot as Control).add_child(picture)
	(%Slot as Control).move_child(picture, 0)
	(%Left as UiButton).named("Move earlier: " + label)
	(%Right as UiButton).named("Move later: " + label)
	if places.size() > 1:
		for i in places.size():
			var b := UiButton.make(places[i], sent.emit.bind(i), &"ChipSmall")
			b.least = Vector2(0, 26.4)
			b.size_flags_horizontal = SIZE_EXPAND_FILL
			b.named("Put " + label + " in: " + full_names[i])
			_go.append(b)
			(%Tools as Control).add_child(b)
			(%Tools as Control).move_child(b, -2)
	return self

func set_width(width: float) -> void:
	picture.card_width = width
	(%Slot as Control).custom_minimum_size = Vector2(width, roundf(width * 1.4))
	(%Tools as Control).custom_minimum_size.x = width
	# Two arrows for fingers just fit below a small card.
	if UiKit.touch: (%Tools as Control).add_theme_constant_override(&"h_separation", 0)

func place(at: int, count: int, lane: int) -> void:
	(%Number as Label).text = str(at + 1)
	accessibility_description = "Position %d of %d" % [at + 1, count]
	(%Left as UiButton).disabled = at == 0
	(%Right as UiButton).disabled = at == count - 1
	for i in _go.size(): _go[i].visible = i != lane

func _draw() -> void: if has_focus() and UiKit.by_keyboard: draw_style_box(get_theme_stylebox(&"focus", &"OptionRow"), Rect2(Vector2.ZERO, size))
func _notification(what: int) -> void: if what == NOTIFICATION_FOCUS_ENTER or what == NOTIFICATION_FOCUS_EXIT: queue_redraw()
