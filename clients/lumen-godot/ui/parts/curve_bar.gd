# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CurveBar
extends UiButton
## The cards of one mana value as a bar. Pressed, it filters the collection.

var value := 0
var _creatures := 0
var _others := 0
var _most := 4

func _init(mana := 0) -> void:
	super()
	value = mana
	theme_type_variation = &"Flat"
	toggle_mode = true
	sfx = "ui.toggle"
	least = Vector2(24, 0)
	size_flags_horizontal = SIZE_EXPAND_FILL

func say(creatures: int, others: int, most: int, on: bool) -> void:
	_creatures = creatures
	_others = others
	_most = most
	set_pressed_no_signal(on)
	named("Mana value %s: %s" % ["7 or more" if value == 7 else str(value), UiKit.plural(creatures + others, "card")])
	tooltip_text = "%s, %s. Click to see more cards like these." % [UiKit.plural(creatures, "creature"), UiKit.plural(others, "other card")]
	queue_redraw()

func _draw() -> void:
	var small := get_theme_font(&"font", &"Tiny")
	var foot := size.y - 15.0
	var room := foot - 16.0
	var high := room * (_creatures + _others) / _most
	var solid := room * _creatures / _most
	var slim := Rect2(3, foot - maxf(high, 2.0), size.x - 6.0, maxf(high, 2.0))
	if button_pressed or is_hovered(): draw_rect(Rect2(0, 0, size.x, size.y), Color(UiKit.color(&"gold"), 0.18 if button_pressed else 0.08))
	draw_rect(slim, Color(UiKit.color(&"gold"), 0.55 if high > 0 else 0.2))
	if solid > 0: draw_rect(Rect2(3, foot - solid, size.x - 6.0, solid), UiKit.color(&"accent"))
	if _creatures + _others: draw_string(small, Vector2(0, foot - high - 3.0), str(_creatures + _others), HORIZONTAL_ALIGNMENT_CENTER, size.x, 12, UiKit.color(&"gold_hi"))
	draw_string(small, Vector2(0, size.y - 2.0), "7+" if value == 7 else str(value), HORIZONTAL_ALIGNMENT_CENTER, size.x, 12, UiKit.color(&"gold_hi" if button_pressed else &"dim"))
