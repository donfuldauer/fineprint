# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name ZoneSheet
extends UiSheet
## All cards of a zone side by side. `unread` is for the enlarged card, see DetailSheet. A card with a
## valid entry in `plays` glows, and a click runs it.

static func show_zone(host: Control, title: String, faces: Array[CardFace], unread := Callable(), plays: Array[Callable] = []) -> ZoneSheet:
	var sheet := (load("res://ui/sheets/zone.tscn") as PackedScene).instantiate() as ZoneSheet
	(sheet.get_node(^"%Title") as Label).text = title
	(sheet.get_node(^"%Count") as Label).text = UiKit.plural(faces.size(), "card") + (". Click a glowing card to play it, right click to read it." if plays.any(func(p: Callable) -> bool: return p.is_valid()) else "")
	(sheet.get_node(^"%Close") as UiButton).pressed.connect(sheet.dismiss)
	sheet.accessibility_name = title
	var width := floorf(minf(168.0, host.get_viewport_rect().size.x * 0.28))
	var grid := sheet.get_node(^"%Grid")
	for i in faces.size():
		var read := func() -> void: DetailSheet.show_card(host, faces[i], [], faces, i, false, unread)
		var play := plays[i] if i < plays.size() else Callable()
		var b := UiButton.make("", sheet._play.bind(play) if play.is_valid() else read, &"Flat")
		b.named(faces[i].name)
		b.least = Vector2(width, roundf(width * 1.4))
		var picture := CardPicture.new(faces[i], width)
		b.add_child(picture)
		if play.is_valid():
			picture.chosen = true
			b.accessibility_description = "Can be played"
			b.gui_input.connect(func(event: InputEvent) -> void:
				var press := event as InputEventMouseButton
				if press and press.pressed and press.button_index == MOUSE_BUTTON_RIGHT: read.call())
		picture.follow_pointer(b, 8.0)
		grid.add_child(b)
	if faces.is_empty():
		var none := UiKit.label("No cards here yet.", &"Empty")
		none.custom_minimum_size.y = 124
		none.vertical_alignment = VERTICAL_ALIGNMENT_CENTER
		grid.add_child(none)
	sheet.open(host)
	return sheet

func _play(play: Callable) -> void:
	dismiss()
	play.call()
