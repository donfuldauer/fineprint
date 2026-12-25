# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name KeywordPip
extends Control
## Round keyword mark on a tile, centred on its origin.

@onready var ring: TextureRect = $Ring
@onready var mark: TextureRect = $Mark

func show_mark(drawing: Texture2D, tint: Color, radius: float) -> void:
	scale = Vector2.ONE * radius / 36
	mark.texture = drawing
	mark.modulate = tint
	ring.modulate = tint
