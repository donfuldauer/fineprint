# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name Halo
extends MeshInstance3D
## A fixed glow, flame or ring that can be dimmed. The mesh is one of shared/particles/*.tres.

## Linear, may exceed 1.
@export var color := Color.WHITE:
	set(value):
		color = value
		_show()
## Half of the width, in units.
@export var size := 1.0:
	set(value):
		size = value
		_show()
@export var level := 1.0:
	set(value):
		if value == level: return
		level = value
		_show()

func _init() -> void:
	cast_shadow = SHADOW_CASTING_SETTING_OFF

func _ready() -> void: _show()

func _show() -> void:
	visible = level > 0.002
	if not visible: return
	scale = Vector3.ONE * size * (0.75 + 0.25 * minf(1.5, level))
	set_instance_shader_parameter(&"tint", Vector4(color.r * level, color.g * level, color.b * level, minf(1.0, level * 1.5)))
