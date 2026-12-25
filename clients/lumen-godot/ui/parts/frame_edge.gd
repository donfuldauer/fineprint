# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name FrameEdge
extends Control
## The engraved frame alone, over a picture.

@export var lit := false: set = _set_lit
var lean := Vector2.ZERO: set = _set_lean

func _init() -> void:
	mouse_filter = MOUSE_FILTER_IGNORE
	material = preload("res://ui/materials/frame.tres")

func _set_lit(v: bool) -> void:
	lit = v
	set_instance_shader_parameter(&"lit", 1.0 if v else 0.0)
func _set_lean(v: Vector2) -> void:
	lean = v
	set_instance_shader_parameter(&"lean", v)
func _notification(what: int) -> void:
	if what == NOTIFICATION_RESIZED or what == NOTIFICATION_READY: set_instance_shader_parameter(&"size", size)
func _draw() -> void: draw_texture_rect(preload("res://ui/shapes/white.tres"), Rect2(Vector2.ZERO, size), false)
