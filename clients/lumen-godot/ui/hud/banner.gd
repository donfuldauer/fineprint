# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name HudBanner
extends Control
## A moment for the whole table, such as the start of a turn. The movement is in the scene.

func play(title: String, subtitle: String, tone: String) -> void:
	(%Title as Label).text = title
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

func _done(_name: StringName) -> void: hide()
