# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name HudBanner
extends Control
## A moment for the whole table, such as the start of a turn. The movement is in the scene.

func play(title: String, subtitle: String, tone: String) -> void:
	_fit(title)
	(%Subtitle as Label).text = subtitle
	(%Subtitle as Label).visible = subtitle != ""
	var color := UiKit.color(tone if tone in ["mine", "theirs"] else "neutral")
	for streak: Control in [%Top, %Bottom]: streak.self_modulate = color
	(%Title as Label).add_theme_color_override(&"font_shadow_color", Color(color, 0.5))
	accessibility_name = title + ". " + subtitle
	show()
	var player := %Motion as AnimationPlayer
	player.stop()
	player.play(&"still" if UiKit.still else &"show")
	if not player.animation_finished.is_connected(_done): player.animation_finished.connect(_done)

## The letters follow the height of the screen, and a long name wraps on a narrow one.
func _fit(title: String) -> void:
	const LETTERS := preload("res://ui/type/title.tres")
	var letter := clampf(size.y * 0.066, 32.0, 59.2)
	var room := size.x - 32.0
	for word in title.split(" "): letter = minf(letter, room / (LETTERS.get_string_size(word, HORIZONTAL_ALIGNMENT_LEFT, -1, 100).x / 100.0 + word.length() * 0.07))
	var label := %Title as Label
	UiKit.tight(label, int(letter), 1.05, LETTERS, 0.07)
	label.autowrap_mode = TextServer.AUTOWRAP_OFF
	label.text = title
	var lines := ceilf(label.get_minimum_size().x / room)
	if lines > 1.0: label.autowrap_mode = TextServer.AUTOWRAP_WORD
	var tall := 72.0 + lines * letter * 1.05
	var card := %Title.get_parent().get_parent() as Control
	card.offset_top = -tall * 0.5
	card.offset_bottom = tall * 0.5

func _done(_name: StringName) -> void: hide()
