# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Control
## The frame of a wide choice: cards float over a darkened table, without a box.

func _ready() -> void:
	(%Peek as UiButton).toggled.connect(peek)
	resized.connect(_fit)
	_fit()

func _fit() -> void:
	var low := UiKit.low(self)
	UiKit.tight(%Title, roundi(clampf(size.y * 0.046, 22.0, 37.6)), 1.15)
	# A low screen has no room to waste above the cards.
	(%Center as BoxContainer).alignment = BoxContainer.ALIGNMENT_BEGIN if low else BoxContainer.ALIGNMENT_CENTER
	(%Center as Control).add_theme_constant_override(&"separation", 3 if low else 8)
	(%Head as Control).add_theme_constant_override(&"separation", 1 if low else 5)
	(%Body as Control).add_theme_constant_override(&"separation", 4 if low else 10)
	(%Page as Control).add_theme_constant_override(&"margin_top", 58 if UiKit.phone(self) else 8 if low else 22)
	(%Page as Control).add_theme_constant_override(&"margin_bottom", 8 if low else 18)
	(%Primary as UiButton).least = Vector2(minf(320.0, size.x * 0.86), 46.0 if low else 54.4)

## Puts the choice away for a look at the table.
func peek(on: bool) -> void:
	(%Shade as Control).visible = not on
	(%Page as Control).visible = not on
	mouse_filter = MOUSE_FILTER_IGNORE if on else MOUSE_FILTER_STOP
	(get_parent() as Control).mouse_filter = mouse_filter
	var button := %Peek as UiButton
	button.text = "Back to the choice" if on else "View table"
	var top := 1.0 if on else 0.0
	button.anchor_top = top
	button.anchor_bottom = top
	button.offset_top = -52.0 if on else 16.0
	button.offset_bottom = -16.0 if on else 52.0
	button.offset_left = button.offset_right - button.get_combined_minimum_size().x
