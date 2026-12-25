# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name PrimaryButton
extends UiButton
## The one thing to do next: lit brass with a title and a small second line.

@export var title := "": set = _set_title
@export var hint := "": set = _set_hint
@export var title_size := 18: set = _set_title_size

func _ready() -> void:
	super()
	_set_title(title)
	_set_hint(hint)
	_set_title_size(title_size)
	resized.connect(_shape)
	_shape()

func say(title_: String, hint_: String, ready_: bool) -> void:
	title = title_
	hint = hint_
	disabled = not ready_

func _shape() -> void:
	(%Sheen as Control).set_instance_shader_parameter(&"size", (%Sheen as Control).size)
	_fit_title()

## A long title gets smaller instead of making the button wider.
func _fit_title() -> void:
	if not is_inside_tree(): return
	var text := %Text as Label
	var room := size.x - 50.0
	var wide := text.get_theme_font(&"font").get_string_size(title, HORIZONTAL_ALIGNMENT_LEFT, -1, title_size).x
	text.add_theme_font_size_override(&"font_size", clampi(floori(title_size * minf(1.0, room / maxf(wide, 1.0))), 11, title_size))

func _notification(what: int) -> void:
	if what != NOTIFICATION_DRAW or not has_node(^"%Text"): return
	_content.modulate.a = 1.0
	(%Sheen as Control).visible = not disabled and not UiKit.still
	var ink := get_theme_color(&"font_disabled_color" if disabled else &"font_color")
	(%Text as Label).add_theme_color_override(&"font_color", ink)
	(%Hint as Label).add_theme_color_override(&"font_color", Color(ink, 0.78))

func _set_title(v: String) -> void:
	title = v
	accessibility_name = v
	if has_node(^"%Text"):
		(%Text as Label).text = v
		_fit_title()
func _set_hint(v: String) -> void:
	hint = v
	accessibility_description = v
	if has_node(^"%Hint"):
		(%Hint as Label).text = v
		(%Hint as Label).visible = v != ""
func _set_title_size(v: int) -> void:
	title_size = v
	if has_node(^"%Text"): _fit_title()
