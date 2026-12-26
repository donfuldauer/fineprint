# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name GlassPanel
extends PanelContainer
## A panel of smoked glass. The look is materials/glass.tres, the margins come from the theme.

const PAD := 60.0

func _init() -> void:
	# A scene saved by the editor sets it before the script.
	if theme_type_variation.is_empty(): theme_type_variation = &"Glass"
	material = preload("res://ui/materials/glass.tres")

func _notification(what: int) -> void:
	if what == NOTIFICATION_RESIZED or what == NOTIFICATION_READY: set_instance_shader_parameter(&"size", size)

func _draw() -> void: draw_texture_rect(preload("res://ui/shapes/white.tres"), Rect2(Vector2.ZERO, size).grow(PAD), false)
