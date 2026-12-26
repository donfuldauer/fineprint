# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VesperTable
extends Node3D
## The flagged floor with its wrought rose. A wave of light answers moments of the match.

## 1 while the dead keep vigil: the glass burns cold.
var vigil := 0.0:
	set(value):
		vigil = value
		_material.set_shader_parameter(&"vigil", value)

var _wave := 1.0
var _heat := 0.0
@onready var _spark: OmniLight3D = $Spark
@onready var _material := ($Stone as MeshInstance3D).get_active_material(0) as ShaderMaterial

func _ready() -> void: vigil = 0.0

## Sends a ring of light over the floor. The color is linear.
func pulse(at: Vector3, color: Color, strength := 1.0) -> void:
	_material.set_shader_parameter(&"pulse_at", at)
	_material.set_shader_parameter(&"pulse_color", Vector3(color.r, color.g, color.b) * strength)
	_wave = 0.0
	_heat = strength
	_spark.position = Vector3(at.x, 1.8, at.z)
	_spark.light_color = color.linear_to_srgb()

func _process(delta: float) -> void:
	_wave = minf(1.0, _wave + delta * 0.8)
	_heat = maxf(0.0, _heat - delta * 1.2)
	_material.set_shader_parameter(&"pulse", _wave)
	_spark.light_energy = _heat * _heat * 5.7 / PI
	_spark.visible = _heat > 0.0
