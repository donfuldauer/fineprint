# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name ZigguratTable
extends Node3D
## The sun disc. A wave of light answers moments of the match, and the runes can wake it.

## How awake the disc is, 0..1.
var wake := 0.0

var _wave := 1.0
var _heat := 0.0
var _fading: Tween
@onready var _spark: OmniLight3D = $Spark
@onready var _material := ($Model/Table as MeshInstance3D).get_active_material(0) as ShaderMaterial

## Sends a ring of light over the carving. The color is linear.
func pulse(at: Vector3, color: Color, strength := 1.0) -> void:
	_material.set_shader_parameter(&"pulse_at", at)
	_material.set_shader_parameter(&"pulse_color", Vector3(color.r, color.g, color.b) * strength)
	_wave = 0.0
	_heat = strength
	_spark.position = Vector3(at.x, 1.9, at.z)
	_spark.light_color = (color / maxf(color.r, maxf(color.g, color.b))).linear_to_srgb()

## Lights every sign for some seconds, then they fade.
func awaken(seconds: float) -> void:
	wake = 1.0
	if _fading: _fading.kill()
	_fading = create_tween()
	_fading.tween_property(self, ^"wake", 0.0, 3.0).set_delay(seconds)

func _process(delta: float) -> void:
	_wave = minf(1.0, _wave + delta * 0.85)
	_heat = maxf(0.0, _heat - delta * 1.3)
	_material.set_shader_parameter(&"pulse", _wave)
	_material.set_shader_parameter(&"wake", wake)
	_spark.light_energy = (_heat * _heat * 26.0 + wake * 9.0) / PI
	_spark.visible = _spark.light_energy > 0.0
	if wake > 0.0 and _heat <= 0.0: _spark.position = Vector3(0, 2.2, 0)
