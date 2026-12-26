# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Control
## A plain stand-in for the finished card painter. Only for the lab.

func paint(face: CardFace, width: int) -> void:
	size = Vector2(200, 280)
	scale = Vector2.ONE * width / 200.0
	var tint := UiKit.hue(face.colors if face.colors else PackedStringArray([face.land_color] if face.land_color else []))
	(%Tint as CanvasItem).modulate = tint
	(%Art as TextureRect).texture = UiKit.art.call(face.art)
	(%Name as Label).text = face.name
	(%Type as Label).text = face.type_line
	UiKit.write(%Text, face.text, 10)
	(%Stats as Label).text = "%d/%d" % [face.power, face.toughness]
	(%Stats as Label).visible = face.has_stats
	var at := 0
	for m in RegEx.create_from_string("\\{(\\w)\\}").search_all(face.cost):
		var g := TextureRect.new()
		g.texture = UiKit.glyph.call(m.get_string(1), 48)
		g.expand_mode = TextureRect.EXPAND_IGNORE_SIZE
		g.custom_minimum_size = Vector2(12, 12)
		%Cost.add_child(g)
		at += 1
