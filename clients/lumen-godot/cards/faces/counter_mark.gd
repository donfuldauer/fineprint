# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name CounterMark
extends Control
## Hexagon with the amount of one kind of counter, centred on its origin.

@export var up: Texture2D
@export var down: Texture2D
@export var other: Texture2D

@onready var hexagon: TextureRect = $Hexagon
@onready var amount: Label = $Amount

func show_counter(counter: String, count: int) -> void:
	var raised := "+1/+1" in counter
	var lowered := "-1/-1" in counter
	hexagon.texture = up if raised else down if lowered else other
	amount.text = "+%d" % count if raised else "-%d" % count if lowered else str(count)
	amount.add_theme_font_size_override(&"font_size", 34 if amount.text.length() > 2 else 42)
