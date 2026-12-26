# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name MeridianTable
extends Node3D
## The slab of voidglass and its chart. Waves of light answer moments of the match, four at a time.

## Edge of the slab, x and z.
@export var outline: PackedVector2Array
@export var glass: ShaderMaterial

## 1 brightens my side of the chart, -1 the other one.
var turn := 0.0:
	set(value):
		turn = value
		glass.set_shader_parameter(&"turn", turn)

var _waves := PackedVector4Array()
var _colors := PackedVector3Array()
var _next := 0

func _ready() -> void:
	for i in 4:
		_waves.append(Vector4(0, 0, -99, 0))
		_colors.append(Vector3.ZERO)
	_show()

## Sends a ring of light over the glass. The color is linear.
func pulse(at: Vector3, color: Color, strength := 1.0) -> void:
	_waves[_next] = Vector4(at.x, at.z, Place.of(self).time, strength)
	_colors[_next] = Vector3(color.r, color.g, color.b)
	_next = (_next + 1) % 4
	_show()

func covers(x: float, z: float) -> bool: return Geometry2D.is_point_in_polygon(Vector2(x, z), outline)

func _show() -> void:
	glass.set_shader_parameter(&"pulse", _waves)
	glass.set_shader_parameter(&"pulse_color", _colors)
