# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name UiIcon
extends TextureRect
## An icon from ui/icons, drawn sharp at its size and in the color of `modulate`.

@export var symbol := "diamond": set = _set_symbol
@export var pixels := 20: set = _set_pixels

func _init(name := "diamond", size_in_pixels := 20, tint := Color.WHITE) -> void:
	symbol = name
	pixels = size_in_pixels
	# A scene saved by the editor sets these before the script.
	if tint != Color.WHITE: modulate = tint
	mouse_filter = MOUSE_FILTER_IGNORE
	stretch_mode = STRETCH_KEEP_CENTERED
	if size_flags_vertical == SIZE_FILL: size_flags_vertical = SIZE_SHRINK_CENTER

func _set_symbol(v: String) -> void:
	symbol = v
	texture = UiKit.icon(v, pixels)
func _set_pixels(v: int) -> void:
	pixels = v
	texture = UiKit.icon(symbol, v)
